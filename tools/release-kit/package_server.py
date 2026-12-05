#!/usr/bin/env python3
"""package_server.py — 服务器端发布包装配（确定性；幂等）。

用法（仓库根 = card/release-server worktree）：
    python tools/release-kit/package_server.py --deploy-root E:/MirServer \
        --release-bin mir2-rs/target/release \
        --out <输出目录> [--name mir2-server-20261130-0cbab429]

产出：
    <out>/<name>/
        mir2-rs/target/release/*.exe        （start 脚本的原生解析路径）
        tools/m2-acceptance/*.ps1           （start/stop/preflight，未修改副本）
        tools/release-kit/start_server.ps1  （启动包装：固定传 -NameTemplateFormat delphi）
        tools/release-kit/verify_deploy.ps1 （部署自检：game-svr 生效值不是 delphi 即失败）
        tools/client/account_provision.ps1
        M2GameSvr/   Server.conf + Envir/（整目录）+ Map/（MapInfo 引用的最小集）+ Castle/
        DBServer/dbsvr.conf
        LoginSrv/    config.conf + AddrTable.txt
        LoginGate/   config.conf
        SelGate/     config.conf
        RunGate/     config.conf
        sql/         mir2_account.sql + mir2_data.sql + mir2_db.sql + migrations/
        MANIFEST.sha256                      （每文件一行，含自身；生成于终写）
        README.md

MANIFEST 自指：先写全部内容文件，再生成 MANIFEST（含 MANIFEST.sha256 自身行），
最后写 README。sha256 用 hashlib，行格式 `<sha256>  <相对路径>`（与 sha256sum -c 兼容）。

部署默认（卡 openmir2-launcher-name-format）
--------------------------------------------
引擎默认仍是 dotnet（参考服务端口径）；「部署默认 = 原版语义（delphi）」由本包承担：
README 的首条启动命令是启动包装 `tools/release-kit/start_server.ps1`，包装起栈后自动跑部署自检。
启动器本身是仓库件的原样副本，缺省 dotnet 不变（它是对拍 / 窗口脚本的公共入口）。

自测（已登记进 tools/hygiene/tool_selftest_gate.py 的 REGISTRY）
---------------------------------------------------------------
    python -I -B tools/release-kit/package_server.py --selftest

离线合成夹具（假部署根 + 假 release 二进制 + 临时包），对**生成物**断言，每条都有反例：
    A 包内启动包装缺省 delphi：静态（参数行）+ 行为（`-WhatIf` 输出 `NAME_TEMPLATE_FORMAT delphi`）两层；
      反例：显式 `-NameTemplateFormat dotnet` ⇒ 输出 dotnet；`DELPHI` ⇒ 退出 2。
    B README 的首条启动命令是启动包装（不是裸启动器）。
    C MANIFEST 含两个新脚本、逐行哈希可验、自指约定成立。
    D 启动器是仓库件的原样副本，且带 `-NameTemplateFormat`；裸启动器 `-WhatIf` ⇒ dotnet。
    E 部署自检对合成日志：delphi ⇒ 0；dotnet ⇒ 1；没有那一行（旧二进制）⇒ 1；缺目录 / 缺文件 ⇒ 2。
    F 幂等保护：对已存在的输出目录再装配 ⇒ 拒绝。
    G 写句柄仍被一个存活的子进程持有时（与启动器留给 game-svr 的 stdout 句柄同形）：部署自检与启动器的
      读回函数（从源码原样抠出）都必须读得出来；同一行按另一个期望判 ⇒ 不符即红。
      （ReadAllText 在这种状态下必抛共享冲突——用已关闭的文件测不出来。）
找不到 PowerShell（pwsh / powershell 都不在 PATH）⇒ A/D/E 的行为层跑不了 ⇒ 打印 NEED 并退出 2
（判不了，不是证伪）。退出码：0 全过 / 1 有 FAIL / 2 判不了。
"""
import argparse
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROLES = ["DBServer", "LoginSrv", "LoginGate", "SelGate", "RunGate"]
# 每角色目录的全部文本资产（conf/txt/ini；C# 旧栈的 dll/exe/deps/json 不带）。
# LoginSrv 的 ServerAddr.txt/UserLimit.txt 缺失会启动失败（M1④ 失败要响）。
TEXT_EXTS = {".conf", ".txt", ".ini"}
BIN_NAMES = [
    "mir2-server.exe", "game-svr.exe", "db-srv.exe", "login-srv.exe",
    "login-gate.exe", "sel-gate.exe", "game-gate.exe",
]
SCRIPTS = [
    ("tools/m2-acceptance/start_mir2_server.ps1", "tools/m2-acceptance/start_mir2_server.ps1"),
    ("tools/m2-acceptance/stop_mir2_server.ps1", "tools/m2-acceptance/stop_mir2_server.ps1"),
    ("tools/m2-acceptance/preflight.ps1", "tools/m2-acceptance/preflight.ps1"),
    ("tools/client/account_provision.ps1", "tools/client/account_provision.ps1"),
    # 卡 openmir2-launcher-name-format：启动包装（固定传 -NameTemplateFormat delphi）+ 部署自检。
    ("tools/release-kit/start_server.ps1", "tools/release-kit/start_server.ps1"),
    ("tools/release-kit/verify_deploy.ps1", "tools/release-kit/verify_deploy.ps1"),
]
SQL_FILES = [
    "sql/mir2_account.sql",
    "sql/mir2_data.sql",
    "sql/mir2_db.sql",
]
LAUNCHER_REL = "tools/m2-acceptance/start_mir2_server.ps1"
WRAPPER_REL = "tools/release-kit/start_server.ps1"
VERIFY_REL = "tools/release-kit/verify_deploy.ps1"

NEED_RC = 2  # 「判不了」：与 tools/hygiene/tool_selftest_gate.py 的 NEED_RC 同值。


def referenced_maps(mapinfo_path: Path, map_dir: Path) -> list[str]:
    """MapInfo.txt 引用的 .map 文件名（小写去重）；格式 [name|file] / [name]。"""
    refs = set()
    text = mapinfo_path.read_bytes().decode("gbk", errors="replace")
    for line in text.splitlines():
        for m in re.finditer(r"\[([^\[\]]+)\]", line):
            content = m.group(1)
            if "|" in content:
                _, rest = content.split("|", 1)
                toks = rest.strip().split()
                f = toks[0] if toks else content.split("|")[0].strip()
            else:
                toks = content.split()
                f = toks[0] if toks else ""
            if f:
                refs.add(f.lower())
    out = []
    for f in sorted(map_dir.glob("*.map")):
        if f.stem.lower() in refs:
            out.append(f)
    return out


def sha256_line(path: Path, rel: str) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return f"{h.hexdigest()}  {rel.as_posix()}"


def write_manifest(pkg: Path) -> None:
    """MANIFEST.sha256（每文件一行，含自身；在全部内容文件写完之后调用）。

    自指约定：自行哈希 = 整文件字节内容中把自行哈希位替换为 64 个 '0' 后的 sha256
    （自哈希无不动点，零占位约定可验证；README 校验段同口径）。
    """
    manifest = pkg / "MANIFEST.sha256"
    self_name = "MANIFEST.sha256"
    zero = "0" * 64
    lines = []
    for path in sorted(p for p in pkg.rglob("*") if p.is_file()):
        rel = path.relative_to(pkg)
        lines.append(sha256_line(path, rel))
    lines.append(f"{zero}  {self_name}")
    body = ("\n".join(lines) + "\n").encode("utf-8")
    self_sha = hashlib.sha256(body).hexdigest()
    body = body.replace(
        f"{zero}  {self_name}".encode("utf-8"),
        f"{self_sha}  {self_name}".encode("utf-8"),
    )
    manifest.write_bytes(body)


def build_package(deploy: Path, bins: Path, repo: Path, pkg: Path, readme: Path) -> int:
    """装配一个发布包到 `pkg`（不得已存在）；返回包内文件数。"""
    if pkg.exists():
        raise SystemExit(f"输出目录已存在（幂等保护）：{pkg}")

    # ---- 角色配置（全部文本资产；LoginSrv 账号面改指本机 mir2_account——自包含口径）----
    for role in ROLES:
        role_dir = deploy / role
        if not role_dir.is_dir():
            raise SystemExit(f"缺部署角色目录：{role_dir}")
        dst_role = pkg / role
        dst_role.mkdir(parents=True, exist_ok=True)
        for f in sorted(role_dir.iterdir()):
            if f.is_file() and f.suffix.lower() in TEXT_EXTS:
                shutil.copy2(f, dst_role / f.name)
    # 自包含口径：login-srv 的账号面指向本机 mir2_account（部署件原指 10.10.0.199 远端
    # C# 账号库=部署环境 artifact）；分布式部署时改回共享账号库并在 README 登记。
    login_conf = pkg / "LoginSrv" / "config.conf"
    text = login_conf.read_bytes().decode("gbk", errors="replace")
    fixed = re.sub(
        r"ConnctionString=server=[^;]+;uid=root;pwd=[^;]*;database=[^;]+;",
        "ConnctionString=server=127.0.0.1;uid=root;pwd=;database=mir2_account;",
        text,
    )
    if fixed == text:
        raise SystemExit("LoginSrv/config.conf 未找到 ConnctionString 行——模板口径漂移，停")
    login_conf.write_bytes(fixed.encode("gbk"))

    # ---- M2GameSvr：Server.conf + Envir 整目录 + Map 最小集 + Castle ----
    m2 = deploy / "M2GameSvr"
    dst_m2 = pkg / "M2GameSvr"
    dst_m2.mkdir(parents=True)
    shutil.copy2(m2 / "Server.conf", dst_m2 / "Server.conf")
    shutil.copytree(m2 / "Envir", dst_m2 / "Envir")
    dst_map = dst_m2 / "Map"
    dst_map.mkdir()
    for mf in referenced_maps(m2 / "Envir" / "MapInfo.txt", m2 / "Map"):
        shutil.copy2(mf, dst_map / mf.name)
    if (m2 / "Castle").is_dir():
        shutil.copytree(m2 / "Castle", dst_m2 / "Castle")

    # ---- 二进制（原生解析路径 mir2-rs/target/release/）----
    dst_bin = pkg / "mir2-rs" / "target" / "release"
    dst_bin.mkdir(parents=True)
    for b in BIN_NAMES:
        src = bins / b
        if not src.is_file():
            raise SystemExit(f"缺 release 二进制：{src}")
        shutil.copy2(src, dst_bin / b)

    # ---- 起停脚本 + 供给脚本 + 发布套件的启动包装 / 部署自检（未修改副本，保持原生解析路径）----
    for src_rel, dst_rel in SCRIPTS:
        src = repo / src_rel
        if not src.is_file():
            raise SystemExit(f"缺脚本：{src}")
        dst = pkg / dst_rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dst)

    # ---- SQL ----
    dst_sql = pkg / "sql"
    dst_sql.mkdir()
    for f in SQL_FILES:
        shutil.copy2(repo / f, dst_sql / Path(f).name)
    mig = repo / "sql" / "migrations"
    if mig.is_dir():
        shutil.copytree(mig, dst_sql / "migrations")

    write_manifest(pkg)

    # ---- README（MANIFEST 之后写，不在清单内——与首版口径一致）----
    (pkg / "README.md").write_bytes(readme.read_bytes())

    return sum(1 for p in pkg.rglob("*") if p.is_file())


# ==== selftest（离线合成夹具；对生成物断言）====

SELFTEST_PREFIX = "release-kit-selftest-"
EFFECTIVE_LINE_DELPHI = (
    "01:33:59.178 [INF] 头顶名字模板占位符语义：delphi（MIR2_NAME_TEMPLATE_FORMAT=delphi）；"
    "覆盖：头顶名字五模板、喊话两道门提示\n"
)
EFFECTIVE_LINE_DOTNET = EFFECTIVE_LINE_DELPHI.replace("delphi", "dotnet")


def _ps(script: Path, *args: str) -> tuple[int, str]:
    """用 Windows PowerShell（找不到再退 pwsh）跑一个 .ps1，返回 (rc, stdout+stderr)。"""
    shell = shutil.which("powershell") or shutil.which("pwsh")
    argv = [shell, "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(script), *args]
    proc = subprocess.run(
        argv, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=180,
    )
    return proc.returncode, (proc.stdout or "") + (proc.stderr or "")


def _make_fixture(tmp: Path) -> tuple[Path, Path]:
    """假部署根 + 假 release 二进制目录（都是几字节的小文件；只为装配与 -WhatIf）。"""
    deploy = tmp / "deploy-root"
    files = {
        "DBServer/dbsvr.conf": "[Setup]\nServerPort=6000\n",
        "LoginSrv/config.conf": (
            "[Server]\nGatePort=5500\n"
            "ConnctionString=server=10.10.0.199;uid=root;pwd=fixture;database=Mir2;\n"
        ),
        "LoginSrv/AddrTable.txt": "ServerName Title Remote Public Gate\n",
        "LoginGate/config.conf": "[LoginGate]\nServerPort0=5500\n",
        "SelGate/config.conf": "[SelGate]\nServerPort0=5100\n",
        "RunGate/config.conf": "[GameGate]\nCount=3\n",
        "M2GameSvr/Server.conf": "[Server]\nGatePort=5000\n",
        "M2GameSvr/Envir/MapInfo.txt": "[fixture|0]\n",
        "M2GameSvr/Map/0.map": "MAP-FIXTURE\n",
    }
    for rel, body in files.items():
        p = deploy / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(body.encode("gbk"))
    bins = tmp / "release-bin"
    bins.mkdir()
    for b in BIN_NAMES:
        (bins / b).write_bytes(b"EXE-FIXTURE " + b.encode("ascii") + b"\n")
    return deploy, bins


def _check_manifest(pkg: Path) -> list[str]:
    """逐行复算 MANIFEST（含自指约定）；返回问题清单（空 = 全过）。"""
    problems = []
    raw = (pkg / "MANIFEST.sha256").read_bytes()
    zero = ("0" * 64 + "  MANIFEST.sha256").encode()
    lines = raw.decode("utf-8").splitlines()
    self_line = [ln for ln in lines if ln.endswith("  MANIFEST.sha256")]
    if len(self_line) != 1:
        return [f"MANIFEST 自身行应有 1 行，实际 {len(self_line)}"]
    self_sha = self_line[0].split()[0]
    probe = raw.replace(self_sha.encode() + b"  MANIFEST.sha256", zero)
    if hashlib.sha256(probe).hexdigest() != self_sha:
        problems.append("MANIFEST 自指约定不成立")
    for ln in lines:
        if not ln.strip() or ln == self_line[0]:
            continue
        digest, rel = ln.split("  ", 1)
        p = pkg / rel
        if not p.is_file():
            problems.append(f"MANIFEST 列了不存在的文件：{rel}")
        elif sha256_line(p, Path(rel)).split()[0] != digest:
            problems.append(f"MANIFEST 哈希不符：{rel}")
    listed = {ln.split("  ", 1)[1] for ln in lines}
    for p in sorted(q for q in pkg.rglob("*") if q.is_file()):
        rel = p.relative_to(pkg).as_posix()
        if rel != "README.md" and rel not in listed:
            problems.append(f"包内文件不在 MANIFEST：{rel}")
    return problems


def _first_start_command(readme_text: str) -> str:
    """README「起栈」小节里第一个代码块的第一条命令（空 = 找不到）。"""
    m = re.search(r"(?m)^## 起栈.*$", readme_text)
    if not m:
        return ""
    block = re.search(r"```[a-zA-Z]*\n(.*?)```", readme_text[m.end():], re.S)
    if not block:
        return ""
    for line in block.group(1).splitlines():
        if line.strip():
            return line.strip()
    return ""


def _extract_ps_function(src: str, name: str) -> str:
    """从 PowerShell 脚本源码里按花括号配平抠出 `function <name> { … }` 的**原文**（不改一字）。"""
    m = re.search(r"(?m)^function %s \{" % re.escape(name), src)
    if not m:
        return ""
    depth = 0
    for j in range(m.end() - 1, len(src)):
        if src[j] == "{":
            depth += 1
        elif src[j] == "}":
            depth -= 1
            if depth == 0:
                return src[m.start():j + 1] + "\n"
    return ""


# 「写句柄仍被子进程持有」的夹具：holder 用 Start-Process -RedirectStandardOutput 把 writer 的 stdout 落到
# <dir>/game-svr.out.log（与启动器留给 game-svr 的句柄同形），writer 写完那一行后睡 60 秒不退出。
# writer 只用 ASCII 源码：非 ASCII 字符用 [char] 码位拼，不依赖脚本 / 控制台编码。
HOLDER_PS1 = (
    "param([string]$Log, [string]$Writer)\n"
    "$p = Start-Process -FilePath 'powershell.exe' -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', "
    "'-File', ('\"' + $Writer + '\"')) -RedirectStandardOutput $Log -WindowStyle Hidden -PassThru\n"
    "Write-Output $p.Id\n"
    "$p.WaitForExit()\n"
)
WRITER_PS1 = (
    "Write-Output ('01:33:59.178 [INF] x' + [char]0xFF1A + 'delphi' + [char]0xFF08 + "
    "'MIR2_NAME_TEMPLATE_FORMAT=delphi' + [char]0xFF09 + [char]0xFF1B + 'tail')\n"
    "Start-Sleep -Seconds 60\n"
)
EXTRACTED_DRIVER = (
    "param([string]$Path, [string]$Expected)\n"
    "%s\n"
    "$r = Get-NameTemplateEffective -Path $Path -Expected $Expected\n"
    "if ($null -eq $r) { Write-Output 'EXTRACTED_READ null'; exit 1 }\n"
    "Write-Output ('EXTRACTED_READ mode={0} shown={1} ok={2}' -f $r.mode, $r.shown, $r.ok)\n"
    "if (-not $r.ok) { exit 1 }\n"
    "exit 0\n"
)


def _selftest_shared_read(tmp: Path, repo: Path, verify: Path, chk) -> None:
    """正例：日志句柄仍被一个存活子进程持有时，部署自检与启动器的读回都必须成功。

    ReadAllText（FileShare.Read）在这种状态下必抛共享冲突（总监 2026-12-05 对现网日志实测）——
    用已关闭的文件测不出来，所以必须起一个真的持有写句柄的子进程。
    """
    import time

    holder_dir = tmp / "shared-read"
    holder_dir.mkdir()
    (holder_dir / "holder.ps1").write_bytes(HOLDER_PS1.encode("ascii"))
    (holder_dir / "writer.ps1").write_bytes(WRITER_PS1.encode("ascii"))
    log_dir = holder_dir / "logdir"
    log_dir.mkdir()
    log = log_dir / "game-svr.out.log"
    shell = shutil.which("powershell") or shutil.which("pwsh")
    holder = subprocess.Popen(
        [shell, "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(holder_dir / "holder.ps1"),
         "-Log", str(log), "-Writer", str(holder_dir / "writer.ps1")],
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
    )
    try:
        writer_pid = (holder.stdout.readline() or "").strip()
        deadline = time.time() + 30
        seen = False
        while time.time() < deadline and not seen:
            # Python 的 open 在 Windows 上不排斥已有的写句柄，只用来等那一行落盘。
            try:
                seen = log.is_file() and b"MIR2_NAME_TEMPLATE_FORMAT=delphi" in log.read_bytes()
            except OSError:
                seen = False
            if not seen:
                time.sleep(0.25)
        alive = holder.poll() is None
        chk(seen and alive and writer_pid.isdigit(), "G0 夹具：子进程持有写句柄且那一行已落盘",
            f"seen={seen} holder_alive={alive} writer_pid={writer_pid!r}")
        if seen and alive:
            rc, out = _ps(verify, "-LogDir", str(log_dir))
            chk(rc == 0 and "DEPLOY_CHECK OK" in out,
                "G1 正例：写句柄仍被子进程持有时，部署自检读得出来 ⇒ rc=0", f"rc={rc}")
            # 启动器的读回函数：从车道里的启动器源码原样抠出三个函数，喂同一个正被写的日志。
            src = (repo / LAUNCHER_REL).read_text(encoding="utf-8")
            funcs = [_extract_ps_function(src, n) for n in
                     ("Read-SharedText", "Test-NameTemplateLine", "Get-NameTemplateEffective")]
            chk(all(funcs), "G2a 启动器源码里有 Read-SharedText / Test-NameTemplateLine / Get-NameTemplateEffective")
            if all(funcs):
                drv = holder_dir / "extracted.ps1"
                drv.write_bytes((EXTRACTED_DRIVER % "\n".join(funcs)).encode("utf-8-sig"))
                rc, out = _ps(drv, "-Path", str(log), "-Expected", "delphi")
                chk(rc == 0 and "EXTRACTED_READ mode=delphi shown=delphi ok=True" in out,
                    "G2b 正例：启动器的读回函数（原文）在写句柄被持有时读得出来 ⇒ ok=True", f"rc={rc}")
                rc, out = _ps(drv, "-Path", str(log), "-Expected", "dotnet")
                chk(rc == 1 and "ok=False" in out,
                    "G3 反例：同一行按 -Expected dotnet 判 ⇒ ok=False、rc=1（不符即红）", f"rc={rc}")
    finally:
        if holder.poll() is None:
            # 只终止本次自己起的那棵进程树（pid 来自 Popen）；归属明确。
            subprocess.run(["taskkill", "/PID", str(holder.pid), "/T", "/F"], capture_output=True)
        try:
            holder.wait(timeout=15)
        except subprocess.TimeoutExpired:
            pass
        print(f"CLEANUP shared-read fixture holder_pid={holder.pid} alive_after={holder.poll() is None}")


def selftest() -> int:
    here = Path(__file__).resolve()
    repo = here.parents[2]
    readme = here.with_name("release_readme.md")
    total = failed = 0

    def chk(ok: bool, name: str, detail: str = "") -> None:
        nonlocal total, failed
        total += 1
        if not ok:
            failed += 1
        print(("OK   " if ok else "FAIL ") + name + (f"  <- {detail}" if (detail and not ok) else ""))

    if not (shutil.which("powershell") or shutil.which("pwsh")):
        print("NEED: 找不到 PowerShell（powershell / pwsh 都不在 PATH）—— 包装与自检的行为断言跑不了")
        return NEED_RC

    tmp = Path(tempfile.mkdtemp(prefix=SELFTEST_PREFIX))
    try:
        deploy, bins = _make_fixture(tmp)
        pkg = tmp / "out" / "pkg-selftest"
        n_files = build_package(deploy, bins, repo, pkg, readme)

        wrapper = pkg / WRAPPER_REL
        verify = pkg / VERIFY_REL
        launcher = pkg / LAUNCHER_REL
        chk(wrapper.is_file() and verify.is_file() and launcher.is_file(),
            "A0 包内有启动包装、部署自检与启动器（都在 SCRIPTS 清单里）")
        if not (wrapper.is_file() and verify.is_file() and launcher.is_file()):
            print("RELEASE_KIT_SELFTEST FAIL（包不完整，后面的断言无从谈起）")
            return 1
        # ---- A 启动包装缺省 delphi（静态）----
        wtext = wrapper.read_text(encoding="utf-8")
        chk(re.search(r"(?m)^\s*\[string\]\$NameTemplateFormat\s*=\s*'delphi'", wtext) is not None,
            "A1 包内启动包装的 -NameTemplateFormat 缺省是 delphi")
        chk(re.search(r"(?m)^\s*\[string\]\$NameTemplateFormat\s*=\s*'dotnet'", wtext) is None,
            "A2 包内启动包装的缺省不是 dotnet")
        # ---- A 行为层 + 反例 ----
        rc, out = _ps(wrapper, "-WhatIf")
        chk(rc == 0 and re.search(r"(?m)^NAME_TEMPLATE_FORMAT delphi\s*$", out) is not None,
            "A3 start_server.ps1 -WhatIf ⇒ rc=0 且打印 NAME_TEMPLATE_FORMAT delphi", f"rc={rc}")
        chk("WHATIF_NAME_TEMPLATE_FORMAT game-svr 将注入 MIR2_NAME_TEMPLATE_FORMAT=delphi" in out,
            "A4 -WhatIf 计划行写明向 game-svr 注入 delphi")
        rc, out = _ps(wrapper, "-WhatIf", "-NameTemplateFormat", "dotnet")
        chk(rc == 0 and re.search(r"(?m)^NAME_TEMPLATE_FORMAT dotnet\s*$", out) is not None,
            "A5 反例：显式 -NameTemplateFormat dotnet ⇒ 输出 dotnet（可被显式参数覆盖）", f"rc={rc}")
        rc, out = _ps(wrapper, "-WhatIf", "-NameTemplateFormat", "DELPHI")
        chk(rc == 2 and "RED: -NameTemplateFormat" in out,
            "A6 反例：-NameTemplateFormat DELPHI（大小写不同）⇒ 退出 2 并点名，不猜", f"rc={rc}")
        # ---- B README 首条启动命令是启动包装 ----
        rtext = (pkg / "README.md").read_text(encoding="utf-8")
        first = _first_start_command(rtext)
        chk("release-kit\\start_server.ps1" in first, "B1 README「起栈」的首条启动命令是启动包装",
            f"first={first!r}")
        chk("m2-acceptance\\start_mir2_server.ps1" not in first,
            "B2 README「起栈」的首条启动命令不是裸启动器", f"first={first!r}")
        chk((pkg / "README.md").read_bytes() == readme.read_bytes(), "B3 包内 README 与模板逐字节相同")
        # ---- C MANIFEST ----
        problems = _check_manifest(pkg)
        chk(not problems, "C1 MANIFEST 逐行哈希可验 + 自指约定成立 + 无漏列", "; ".join(problems))
        listed = (pkg / "MANIFEST.sha256").read_text(encoding="utf-8")
        chk(f"  {WRAPPER_REL}\n" in listed and f"  {VERIFY_REL}\n" in listed,
            "C2 MANIFEST 收录了启动包装与部署自检")
        # ---- D 启动器：原样副本、带参数、缺省 dotnet ----
        chk(launcher.read_bytes() == (repo / LAUNCHER_REL).read_bytes(),
            "D1 包内启动器是仓库件的原样副本（未修改）")
        chk("[string]$NameTemplateFormat = 'dotnet'" in launcher.read_text(encoding="utf-8"),
            "D2 包内启动器带 -NameTemplateFormat，缺省 dotnet（参考服务端口径不变）")
        rc, out = _ps(launcher, "-WhatIf", "-Root", str(pkg))
        chk(rc == 0 and re.search(r"(?m)^NAME_TEMPLATE_FORMAT dotnet\s*$", out) is not None,
            "D3 裸启动器 -WhatIf（不传参）⇒ NAME_TEMPLATE_FORMAT dotnet", f"rc={rc}")
        # ---- E 部署自检的三态 ----
        logs = tmp / "logs"
        (logs / "delphi").mkdir(parents=True)
        (logs / "delphi" / "game-svr.out.log").write_bytes(EFFECTIVE_LINE_DELPHI.encode("utf-8"))
        (logs / "dotnet").mkdir()
        (logs / "dotnet" / "game-svr.out.log").write_bytes(EFFECTIVE_LINE_DOTNET.encode("utf-8"))
        # 旧二进制（早于头顶名字卡）的启动日志里没有那一行：给一行别的 INF（UTF-8 的中文提示）。
        (logs / "old-binary").mkdir()
        (logs / "old-binary" / "game-svr.out.log").write_bytes(
            b"01:30:43.000 [INF] \xe6\x97\xa0\xe5\x9c\xb0\xe5\x9b\xbe\xef\xbc\x8c\xe6\x8b\x92\xe7\xbb\x9d"
            b"\xe4\xbb\xa5\xe5\x8d\xa0\xe4\xbd\x8d\xe5\x9b\xbe\xe5\x90\xaf\xe5\x8a\xa8\n")
        (logs / "no-file").mkdir()
        rc, out = _ps(verify, "-LogDir", str(logs / "delphi"))
        chk(rc == 0 and "DEPLOY_CHECK OK" in out, "E1 部署自检：日志为 delphi ⇒ rc=0", f"rc={rc}")
        rc, out = _ps(verify, "-LogDir", str(logs / "dotnet"))
        chk(rc == 1 and "DEPLOY_CHECK FAILED" in out, "E2 反例：日志为 dotnet ⇒ rc=1", f"rc={rc}")
        rc, out = _ps(verify, "-LogDir", str(logs / "old-binary"))
        chk(rc == 1 and "DEPLOY_CHECK FAILED" in out, "E3 反例：日志里没有那一行（旧二进制）⇒ rc=1", f"rc={rc}")
        rc, out = _ps(verify, "-LogDir", str(logs / "no-file"))
        chk(rc == 2 and "RED:" in out, "E4 反例：目录里没有 game-svr.out.log ⇒ rc=2（判不了）", f"rc={rc}")
        rc, out = _ps(verify, "-LogDir", str(logs / "does-not-exist"))
        chk(rc == 2 and "RED:" in out, "E5 反例：LogDir 不存在 ⇒ rc=2", f"rc={rc}")
        # ---- G 写句柄仍被子进程持有时的读取（正例 + 不符反例）----
        _selftest_shared_read(tmp, repo, verify, chk)
        # ---- F 幂等保护 ----
        try:
            build_package(deploy, bins, repo, pkg, readme)
            chk(False, "F1 对已存在的输出目录再装配 ⇒ 拒绝")
        except SystemExit as exc:
            chk("幂等保护" in str(exc), "F1 对已存在的输出目录再装配 ⇒ 拒绝", str(exc))
        chk(n_files > 0, "F2 包内文件数 > 0", f"n_files={n_files}")
    finally:
        # 创建方清理：只删本次 mkdtemp 出来的目录；先核对它确实是系统临时目录下自己建的那一个。
        n = sum(1 for p in tmp.rglob("*") if p.is_file())
        owned = (tmp.parent == Path(tempfile.gettempdir())) and tmp.name.startswith(SELFTEST_PREFIX)
        if owned:
            shutil.rmtree(tmp, ignore_errors=True)
        print(f"CLEANUP {tmp} files={n} owned={owned} removed={not tmp.exists()}")

    if failed:
        print(f"RELEASE_KIT_SELFTEST FAIL {failed}/{total}")
        return 1
    print(f"RELEASE_KIT_SELFTEST PASS {total}/{total}")
    return 0


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--deploy-root")
    ap.add_argument("--release-bin")
    ap.add_argument("--repo-root", default=".")
    ap.add_argument("--out")
    ap.add_argument("--name")
    ap.add_argument("--selftest", action="store_true",
                    help="离线自测：合成夹具装配一个包，对生成物断言（见模块文档）")
    args = ap.parse_args()
    if args.selftest:
        sys.exit(selftest())
    missing = [k for k in ("deploy_root", "release_bin", "out", "name") if not getattr(args, k)]
    if missing:
        ap.error("缺参数：" + ", ".join("--" + k.replace("_", "-") for k in missing))
    pkg = Path(args.out) / args.name
    n_files = build_package(Path(args.deploy_root), Path(args.release_bin),
                            Path(args.repo_root), pkg, Path(__file__).resolve().with_name("release_readme.md"))
    print(f"PKG_DONE {pkg} files={n_files}")


if __name__ == "__main__":
    main()
