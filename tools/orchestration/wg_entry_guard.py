#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""wg_entry_guard — 在 `wg collab entry` 前核身份：冻结共享身份拒签（卡 `openmir2-collab-sign-shared-identity-guard`）。

背景：主检出 `<repo>/.git/walgit/identity` 指向**冻结的共享身份** `openmir2-orchestrator`。
任何会话在主检出用 `wg collab entry --repo .` 签条目，都会**静默**以该身份落库，事后无法区分
是谁签的（案例：review 先落 `bd0e09c9`（actor=openmir2-orchestrator），发现后以自有 principal
重签 `bbc4123a`）。

本包装层**只做签前检查 + 原样转交 `wg`**，不修改/删除 identity 与密钥文件，也不生成密钥：
  1. 解析目标仓库（wg 参数里的 `--repo`，缺省 `.`）→ `git -C <repo> rev-parse --absolute-git-dir`
     → `<git-dir>/walgit/identity`；
  2. identity 缺失/不可解析/缺 principal ⇒ **rc=2**（判不了，fail-closed）；
  3. identity principal 或显式 `--actor` 命中冻结名单（默认 `openmir2-orchestrator`，可用
     `--deny-shared` 追加）⇒ 拒绝 **rc=3** 并给可读提示；`--allow-shared-identity` 只有在
     **stdin 是 TTY** 且逐字输入该 principal 名称时才放行（非 TTY 一律 fail-closed）；
  4. 显式 `--actor` 与 identity principal 不一致 ⇒ **rc=3**（签前核 actor==自己）；
  5. 放行时向 stderr 打一行 `SIGN_IDENTITY ...`，然后把**原样参数**交给 `wg`
     （`--wg-cmd` 或环境变量 `WALGIT_COLLAB_BIN`，缺省 `wg`），退出码原样透传。

用法：
  python -I -B tools/orchestration/wg_entry_guard.py collab entry --kind review --id <card> …
  python -I -B tools/orchestration/wg_entry_guard.py --deny-shared <p> collab entry …
  python -I -B tools/orchestration/wg_entry_guard.py selftest

退出码：wg 的退出码原样；拒绝 rc=3（策略）；判不了/用法 rc=2（与仓内 rc 语义一致）。
"""
import json
import os
import shlex
import subprocess
import sys

#: 冻结的共享身份：所有会话都能读到它，签出来无法归因。
DEFAULT_DENY = ("openmir2-orchestrator",)
USAGE = (
    "用法：wg_entry_guard.py [--deny-shared P]... [--allow-shared-identity] [--wg-cmd CMD] "
    "collab entry <wg 参数...> | selftest"
)


def _err(msg):
    print(msg, file=sys.stderr)


def _refuse(detail):
    """拒绝签名（策略性 rc=3）。提示必须可读：目标、身份、原因、改法。"""
    print(
        "wg_entry_guard 拒绝签名：\n"
        + detail
        + "\n"
        "为什么：主检出 identity 是**冻结的共享身份**，签出的条目 actor 无法归因"
        "（案例 bd0e09c9 → 以自有 principal 重签 bbc4123a）。\n"
        "改法：cd 到**你自己 worktree**（一个 worktree = 一个身份 = 一把私钥）再签；"
        "还没身份就先 `wg collab join --repo <你的 worktree> --principal <你的 principal> --push walgit`。\n"
        "确需使用共享身份（不建议）时加 --allow-shared-identity，且必须在 TTY 上逐字输入 principal 名称；"
        "非交互环境不会放行。\n"
        "本防护只拦截签名路径，**未修改/未删除** identity 与任何密钥文件（删除类不在本工具职责内）。",
        file=sys.stderr,
    )
    return 3


def _parse_guard_opts(argv):
    """解析 guard 自己的选项（必须写在 `collab` 之前），返回 (opts, rest)。"""
    opts = {"deny": [], "allow": False, "wg": os.environ.get("WALGIT_COLLAB_BIN") or "wg"}
    i = 0
    while i < len(argv):
        a = argv[i]
        if a in ("-h", "--help"):
            print(USAGE)
            return None, None
        if a == "--deny-shared":
            i += 1
            if i >= len(argv):
                _err("wg_entry_guard: --deny-shared 缺值\n" + USAGE)
                return None, None
            opts["deny"].append(argv[i])
            i += 1
            continue
        if a.startswith("--deny-shared="):
            opts["deny"].append(a.split("=", 1)[1])
            i += 1
            continue
        if a == "--allow-shared-identity":
            opts["allow"] = True
            i += 1
            continue
        if a == "--wg-cmd":
            i += 1
            if i >= len(argv):
                _err("wg_entry_guard: --wg-cmd 缺值\n" + USAGE)
                return None, None
            opts["wg"] = argv[i]
            i += 1
            continue
        if a.startswith("--wg-cmd="):
            opts["wg"] = a.split("=", 1)[1]
            i += 1
            continue
        if a in ("selftest",):
            return opts, argv[i:]
        break
    return opts, argv[i:]


def _arg_value(args, flag):
    """取 wg 参数里的 `--flag V` / `--flag=V`（后出现者为准）；缺省 None。"""
    value = None
    for i, a in enumerate(args):
        if a == flag:
            if i + 1 < len(args):
                value = args[i + 1]
        elif a.startswith(flag + "="):
            value = a.split("=", 1)[1]
    return value


def _git_dir(repo):
    try:
        proc = subprocess.run(
            ["git", "-C", repo, "rev-parse", "--absolute-git-dir"],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
    except FileNotFoundError:
        return None, "找不到 git 可执行文件"
    if proc.returncode != 0:
        return None, "git rev-parse 失败（repo=%s）：%s" % (
            repo,
            (proc.stderr or "").strip() or "rc=%d" % proc.returncode,
        )
    return proc.stdout.strip(), None


def _read_identity(git_dir):
    path = os.path.join(git_dir, "walgit", "identity")
    if not os.path.isfile(path):
        return None, None, "找不到 identity 文件：%s" % path
    try:
        with open(path, "r", encoding="utf-8") as f:
            data = json.load(f)
    except (OSError, ValueError) as e:
        return None, path, "identity 不可解析（fail-closed）：%s（%s）" % (path, e)
    principal = str(data.get("principal") or "").strip()
    if not principal:
        return None, path, "identity 缺 principal 字段（fail-closed）：%s" % path
    return principal, path, None


def run(opts, rest):
    if not rest or rest[0] != "collab" or len(rest) < 2 or rest[1] != "entry":
        _err("wg_entry_guard 只防护 `collab entry`（签名）路径。\n" + USAGE)
        return 2
    repo = _arg_value(rest, "--repo") or "."
    actor = _arg_value(rest, "--actor")
    git_dir, err = _git_dir(repo)
    if git_dir is None:
        _err("wg_entry_guard 判不了（rc=2，不代签）：" + err)
        return 2
    principal, id_path, err = _read_identity(git_dir)
    if principal is None:
        _err("wg_entry_guard 判不了（rc=2，不代签）：" + err)
        return 2
    deny = set(DEFAULT_DENY) | set(opts["deny"])
    hit = [p for p in (principal, actor) if p and p in deny]
    if hit:
        who = hit[0]
        if opts["allow"] and sys.stdin.isatty():
            _err("警告：%s 是冻结的共享身份（签出条目不可归因）。" % who)
            _err("如确要在本仓库使用该身份，请逐字输入 principal 名称确认：")
            typed = sys.stdin.readline().strip()
            if typed != who:
                return _refuse(
                    "  repo=%s\n  identity=%s\n  principal=%s\n  确认失败（输入不等于 principal 名称）。"
                    % (os.path.abspath(repo), id_path, who)
                )
        else:
            return _refuse(
                "  repo=%s\n  identity=%s\n  principal=%s（冻结共享身份；非交互不弹确认）"
                % (os.path.abspath(repo), id_path, who)
            )
    if actor and actor != principal:
        return _refuse(
            "  repo=%s\n  identity=%s\n  identity principal=%s\n  显式 --actor=%s 与 identity 不一致"
            "（签前必核 actor==自己）。" % (os.path.abspath(repo), id_path, principal, actor)
        )
    _err(
        "SIGN_IDENTITY principal=%s identity=%s repo=%s"
        % (principal, id_path, os.path.abspath(repo))
    )
    cmd = shlex.split(opts["wg"]) + rest
    try:
        return subprocess.call(cmd)
    except FileNotFoundError:
        _err("wg_entry_guard 判不了（rc=2）：找不到 wg 可执行文件 %r（PATH / WALGIT_COLLAB_BIN）" % cmd[0])
        return 2


# ==== 自测：离线、不签任何真条目（假 wg 只记录 argv）====

def _gt_selftest():
    import tempfile

    root = tempfile.mkdtemp(prefix="wg-entry-guard-selftest-")
    fails = []

    def expect(name, cond, detail=""):
        print(("PASS " if cond else "FAIL ") + name + ((" " + detail) if detail else ""))
        if not cond:
            fails.append(name)

    def make_repo(name, principal):
        d = os.path.join(root, name)
        os.makedirs(d)
        subprocess.run(["git", "init", "-q", d], check=True)
        wd = os.path.join(d, ".git", "walgit")
        os.makedirs(wd, exist_ok=True)
        if principal is not None:
            with open(os.path.join(wd, "identity"), "w", encoding="utf-8") as f:
                json.dump({"principal": principal, "key": "keys/%s.ed25519" % principal}, f)
        return d

    fake = os.path.join(root, "fake_wg.py")
    with open(fake, "w", encoding="utf-8") as f:
        f.write(
            "import json, os, sys\n"
            "rec = os.environ.get('FAKE_WG_RECORD')\n"
            "if rec:\n"
            "    with open(rec, 'a', encoding='utf-8') as h:\n"
            "        h.write(json.dumps(sys.argv[1:]) + '\\n')\n"
            "sys.exit(int(os.environ.get('FAKE_WG_RC', '0')))\n"
        )
    wg_cmd = shlex.join([sys.executable, "-I", "-B", fake])
    here = os.path.abspath(__file__)

    def run_guard(args, record, fake_rc="0"):
        env = dict(os.environ)
        env["FAKE_WG_RECORD"] = record
        env["FAKE_WG_RC"] = fake_rc
        return subprocess.run(
            [sys.executable, "-I", "-B", here, "--wg-cmd", wg_cmd] + args,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env=env,
        )

    orch = make_repo("main-like", "openmir2-orchestrator")
    mine = make_repo("own-worktree", "openmir2-csg")
    bare = make_repo("no-identity", None)
    broken = make_repo("broken-identity", None)
    with open(os.path.join(broken, ".git", "walgit", "identity"), "w", encoding="utf-8") as f:
        f.write("{not-json")

    rec1 = os.path.join(root, "rec1.jsonl")
    p = run_guard(["collab", "entry", "--repo", orch, "--kind", "review", "--id", "x"], rec1)
    expect(
        "shared-identity-refused",
        p.returncode == 3 and not os.path.exists(rec1)
        and "openmir2-orchestrator" in p.stderr and "拒绝" in p.stderr
        and "identity=" in p.stderr and "walgit" in p.stderr and "main-like" in p.stderr,
        "rc=%d" % p.returncode,
    )

    rec2 = os.path.join(root, "rec2.jsonl")
    argv = ["collab", "entry", "--repo", mine, "--kind", "patch", "--id", "y", "--body", "{}"]
    p = run_guard(argv, rec2)
    rec_line = open(rec2, encoding="utf-8").read().splitlines() if os.path.exists(rec2) else []
    expect(
        "own-principal-passthrough",
        p.returncode == 0 and rec_line == [json.dumps(argv)] and "SIGN_IDENTITY principal=openmir2-csg" in p.stderr,
        "rc=%d rec=%d" % (p.returncode, len(rec_line)),
    )

    rec3 = os.path.join(root, "rec3.jsonl")
    p = run_guard(["collab", "entry", "--repo", mine, "--kind", "status", "--id", "y"], rec3, fake_rc="7")
    expect("wg-rc-passthrough", p.returncode == 7, "rc=%d" % p.returncode)

    rec4 = os.path.join(root, "rec4.jsonl")
    p = run_guard(["collab", "entry", "--repo", bare, "--kind", "status", "--id", "y"], rec4)
    expect(
        "missing-identity-fail-closed",
        p.returncode == 2 and not os.path.exists(rec4) and "identity" in p.stderr,
        "rc=%d" % p.returncode,
    )

    rec5 = os.path.join(root, "rec5.jsonl")
    p = run_guard(
        ["--allow-shared-identity", "collab", "entry", "--repo", orch, "--kind", "status", "--id", "y"], rec5
    )
    expect("non-tty-confirm-fail-closed", p.returncode == 3 and not os.path.exists(rec5), "rc=%d" % p.returncode)

    # 案例回归：bd0e09c9 的原始命令形态（主检出头 + actor=orchestrator）必须被拒。
    rec6 = os.path.join(root, "rec6.jsonl")
    bd_cmd = [
        "collab", "entry", "--repo", orch, "--kind", "review",
        "--id", "openmir2-tool-gate-selftest-timeout-arms", "--actor", "openmir2-orchestrator",
        "--parent", "x", "--base", "a", "--head", "b", "--body", "{}", "--push", "walgit",
    ]
    p = run_guard(bd_cmd, rec6)
    expect(
        "case-bd0e09c9-regression",
        p.returncode == 3 and not os.path.exists(rec6) and "bd0e09c9" in p.stderr,
        "rc=%d" % p.returncode,
    )

    rec7 = os.path.join(root, "rec7.jsonl")
    p = run_guard(
        ["collab", "entry", "--repo", mine, "--kind", "status", "--id", "y",
         "--actor", "openmir2-orchestrator"], rec7
    )
    expect("explicit-shared-actor-refused", p.returncode == 3 and not os.path.exists(rec7), "rc=%d" % p.returncode)

    rec8 = os.path.join(root, "rec8.jsonl")
    p = run_guard(
        ["collab", "entry", "--repo", mine, "--kind", "status", "--id", "y", "--actor", "openmir2-other"], rec8
    )
    expect(
        "actor-mismatch-refused",
        p.returncode == 3 and not os.path.exists(rec8) and "不一致" in p.stderr,
        "rc=%d" % p.returncode,
    )

    rec9 = os.path.join(root, "rec9.jsonl")
    p = run_guard(["collab", "board"], rec9)
    expect("non-entry-usage-error", p.returncode == 2 and not os.path.exists(rec9), "rc=%d" % p.returncode)

    rec10 = os.path.join(root, "rec10.jsonl")
    p = run_guard(["collab", "entry", "--repo", broken, "--kind", "status", "--id", "y"], rec10)
    expect("broken-identity-fail-closed", p.returncode == 2 and not os.path.exists(rec10), "rc=%d" % p.returncode)

    rec11 = os.path.join(root, "rec11.jsonl")
    argv11 = ["collab", "entry", "--repo=" + mine, "--kind", "comment", "--id", "z"]
    p = run_guard(argv11, rec11)
    rec_line11 = open(rec11, encoding="utf-8").read().splitlines() if os.path.exists(rec11) else []
    expect("repo-equals-form", p.returncode == 0 and rec_line11 == [json.dumps(argv11)], "rc=%d" % p.returncode)

    rec13 = os.path.join(root, "rec13.jsonl")
    p = run_guard(
        ["--deny-shared", "openmir2-csg", "collab", "entry", "--repo", mine, "--kind", "status", "--id", "y"], rec13
    )
    expect(
        "custom-deny-list",
        p.returncode == 3 and not os.path.exists(rec13) and "openmir2-csg" in p.stderr,
        "rc=%d" % p.returncode,
    )

    ident_path = os.path.join(orch, ".git", "walgit", "identity")
    before = open(ident_path, "rb").read()
    _ = run_guard(["collab", "entry", "--repo", orch, "--kind", "status", "--id", "y"], os.path.join(root, "rec12.jsonl"))
    expect("identity-file-untouched", open(ident_path, "rb").read() == before)

    print("selftest 现场（不删，供取证）：" + root)
    if fails:
        print("RED: wg_entry_guard selftest 未通过 %d 项：%s" % (len(fails), ", ".join(fails)))
        return 1
    print("GREEN: wg_entry_guard selftest 全过（13 项：冻结身份/透传/rc/缺身份/非 TTY/案例回归/actor 核/坏 json/未改 identity）")
    return 0


def main(argv):
    opts, rest = _parse_guard_opts(argv)
    if opts is None:
        return 0 if "-h" in argv or "--help" in argv else 2
    if rest and rest[0] == "selftest":
        return _gt_selftest()
    return run(opts, rest)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
