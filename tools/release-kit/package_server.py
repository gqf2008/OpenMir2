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
"""
import argparse
import hashlib
import os
import re
import shutil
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
]
SQL_FILES = [
    "sql/mir2_account.sql",
    "sql/mir2_data.sql",
    "sql/mir2_db.sql",
]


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


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--deploy-root", required=True)
    ap.add_argument("--release-bin", required=True)
    ap.add_argument("--repo-root", default=".")
    ap.add_argument("--out", required=True)
    ap.add_argument("--name", required=True)
    args = ap.parse_args()

    deploy = Path(args.deploy_root)
    bins = Path(args.release_bin)
    repo = Path(args.repo_root)
    pkg = Path(args.out) / args.name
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

    # ---- 起停脚本 + 供给脚本（未修改副本，保持原生解析路径）----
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

    # ---- MANIFEST.sha256（每文件一行，含自身；最后写）----
    # 自指约定：自行哈希 = 整文件字节内容中把自行哈希位替换为 64 个 '0' 后的 sha256
    # （自哈希无不动点，零占位约定可验证；README 校验段同口径）。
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

    # ---- README ----
    readme = (Path(__file__).parent / "release_readme.md").read_bytes()
    (pkg / "README.md").write_bytes(readme)

    n_files = sum(1 for p in pkg.rglob("*") if p.is_file())
    print(f"PKG_DONE {pkg} files={n_files}")


if __name__ == "__main__":
    main()
