#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""make_ports_b5 — 按 tools/window/shard/ports_b5.json 生成 B5 窗口六份影子 conf（覆盖层）。

为什么不直接用 tools/window/alt_port_profile.py：那是**固定** 15xxx/17xxx 剖面；
B5 窗口按总监给的端口段（db 4000-6000 / game 2000-4000 / 6000-9000 三网关 / login-srv 9000-10000）
重新分配，写值不同。本工具复用它的字节级 INI 改写/校验/连接串改写机械（同一模块，不复制逻辑），
只替换「目标端口表」这一层。

口径：
* 只读源 conf，只写 --out-dir；`-WhatIf/--what-if` 只打印映射不落盘。
* `--db-mode test`（窗口默认）把三条连接串行级改到 mir2_test_* 并 fail-closed 扫描生产库名。
* 端口检查：ports_by_role 每个端口必须落在该角色自己的段内，否则 RED（退出 2）；
  影子 conf 写完后按 ports_b5.json 的 conf_map 逐键复核，不符即 RED。

退出码：0 = OK；1 = 文件/源缺失；2 = 断链/端口越段/写后复核不符；4 = 用法。

自测：python -I -B tools/window/shard/make_ports_b5.py --selftest
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ALT = HERE.parent / "alt_port_profile.py"
PROFILE = HERE / "ports_b5.json"


def _load_alt():
    spec = importlib.util.spec_from_file_location("alt_port_profile_b5", ALT)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


def load_profile(path: Path = PROFILE) -> dict:
    with open(path, "r", encoding="utf-8") as fh:
        return json.load(fh)


def check_bands(doc: dict) -> list[str]:
    errs = []
    bands = doc["bands"]
    for role, ports in doc["ports_by_role"].items():
        if role not in bands:
            errs.append(f"角色 {role} 无端口段")
            continue
        lo, hi = bands[role]
        for p in ports:
            if not (lo <= p < hi):
                errs.append(f"{role} 端口 {p} 越段 [{lo},{hi})")
    return errs


def build_specs(cl, doc: dict):
    cm = doc["conf_map"]

    def e(role: str, section: str, key: str, new, old: tuple[str, ...]):
        return cl.Edit(section, key, str(new), tuple(str(x) for x in old))

    return (
        cl.RoleSpec("db-srv", "DBSrv", "DBServer", "dbsvr.conf", edits=(
            e("db-srv", "Setup", "ServerPort", cm["db-srv"]["Setup.ServerPort"], ("6000", "16000")),
            e("db-srv", "Setup", "GatePort", cm["db-srv"]["Setup.GatePort"], ("5100", "15100")),
            e("db-srv", "Server", "MarketPort", cm["db-srv"]["Server.MarketPort"], ("5700", "15700")),
            e("db-srv", "Server", "IDSPort", cm["db-srv"]["Server.IDSPort"], ("5600", "15600")),
        )),
        cl.RoleSpec("login-srv", "LoginSrv", "LoginSrv", "logsrv.conf", edits=(
            e("login-srv", "Server", "GatePort", cm["login-srv"]["Server.GatePort"], ("5500", "15500")),
            e("login-srv", "Server", "ServerPort", cm["login-srv"]["Server.ServerPort"], ("5600", "15600")),
            e("login-srv", "Server", "RunPort", cm["login-srv"]["Server.RunPort"], ("7200", "16005")),
            e("login-srv", "Server", "DBSPort", cm["login-srv"]["Server.DBSPort"], ("6000", "16000")),
        )),
        cl.RoleSpec("game-svr", "M2GameSvr", "M2GameSvr", "Server.conf", edits=(
            e("game-svr", "Server", "GatePort", cm["game-svr"]["Server.GatePort"], ("5000", "15000")),
            e("game-svr", "Server", "DBPort", cm["game-svr"]["Server.DBPort"], ("6000", "16000")),
            e("game-svr", "Server", "IDSPort", cm["game-svr"]["Server.IDSPort"], ("5600", "15600")),
        )),
        cl.RoleSpec("login-gate", "LoginGate", "LoginGate", "config.conf", edits=(
            e("login-gate", "LoginGate", "ServerPort0", cm["login-gate"]["LoginGate.ServerPort0"], ("5500", "15500")),
            e("login-gate", "LoginGate", "GatePort0", cm["login-gate"]["LoginGate.GatePort0"], ("7000", "17000")),
        )),
        cl.RoleSpec("sel-gate", "SelGate", "SelGate", "config.conf", edits=(
            e("sel-gate", "SelGate", "ServerPort0", cm["sel-gate"]["SelGate.ServerPort0"], ("5100", "15100")),
            e("sel-gate", "SelGate", "GatePort0", cm["sel-gate"]["SelGate.GatePort0"], ("7100", "17100")),
        )),
        B5GameGate("game-gate", "RunGate", "RunGate", "config.conf"),
    )


def _make_gamegate_class(cl):
    class B5GameGate(cl.RoleSpec):
        def planned_edits(self, data):
            count = cl._read_count(data, "GameGate") or 1
            out = []
            for n in range(1, count + 1):
                out.append(cl.Edit("GameGate", f"ServerPort{n}", "2500",
                                   ("5000", "15000")))
                out.append(cl.Edit("GameGate", f"GatePort{n}", str(7200 + n - 1),
                                   (str(7200 + n - 1), str(17200 + n - 1))))
            return tuple(out)
    return B5GameGate


def main_check(out_dir: Path, doc: dict, repo_root: Path, mir_root: Path,
               db_mode: str, what_if: bool) -> int:
    errs = check_bands(doc)
    if errs:
        print("RED: " + "；".join(errs), file=sys.stderr)
        return 2
    cl = _load_alt()
    global B5GameGate
    B5GameGate = _make_gamegate_class(cl)
    specs = build_specs(cl, doc)
    cl.ROLE_SPECS = specs  # 进程内替换（不写文件、不影响 alt_port_profile 自身）
    try:
        res = cl.generate_confs(out_dir, repo_root, mir_root, {},
                                what_if=what_if, db_mode=db_mode)
    except cl.ProfileError as exc:
        print(f"RED: {exc}", file=sys.stderr)
        return 2
    for role, info in res["outputs"].items():
        tag = "WHATIF" if what_if else "WRITE"
        print(f"{tag} {role} -> {info['output']}")
        for c in info["changed"]:
            print(f"  [{c['section']}] {c['key']}: {c['old']} -> {c['new']}")
        for n in info["noops"]:
            print(f"  [{n['section']}] {n['key']}: 已是 {n['new']}（no-op）")
    for role, info in res.get("db_targets", {}).items():
        print(f"DB_TARGET {role}: database={info['new']} (mode={db_mode})")
    print("PORTS_B5_OK")
    return 0


def selftest() -> int:
    ok = True

    def chk(cond: bool, name: str) -> bool:
        print(f"[selftest] {'PASS' if cond else 'FAIL'} {name}")
        return cond

    doc = load_profile()
    ok &= chk(not check_bands(doc), "端口剖面无越段")
    bad = json.loads(json.dumps(doc))
    bad["ports_by_role"]["game-svr"] = [5000]
    ok &= chk(bool(check_bands(bad)), "game-svr=5000 越段必红")
    bad2 = json.loads(json.dumps(doc))
    bad2["ports_by_role"]["login-srv"] = [5600]
    ok &= chk(bool(check_bands(bad2)), "login-srv=5600 越段必红")

    cl = _load_alt()
    global B5GameGate
    B5GameGate = _make_gamegate_class(cl)
    fake = b"[GameGate]\r\nCount=3\r\nServerPort1=5000\r\nGatePort1=7200\r\nServerPort2=5000\r\nGatePort2=7201\r\nServerPort3=5000\r\nGatePort3=7202\r\n"
    gg = [s for s in build_specs(cl, doc) if s.role == "game-gate"][0]
    edits = gg.planned_edits(fake)
    new_vals = sorted((x.section, x.key, x.new) for x in edits)
    ok &= chk(("GameGate", "ServerPort1", "2500") in new_vals, "game-gate ServerPort1 -> 2500")
    ok &= chk(("GameGate", "GatePort3", "7202") in new_vals, "game-gate GatePort3 -> 7202")
    ok &= chk(len(edits) == 6, "Count=3 展开 6 条编辑")
    print(f"[selftest] {'ALL PASS' if ok else 'FAILED'}")
    return 0 if ok else 1


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="B5 窗口端口段影子 conf 生成器（覆盖层）")
    ap.add_argument("--out-dir", default="", help="输出根（含六个角色子目录）；--what-if 可省")
    ap.add_argument("--repo-root", default="", help="主检出根（取 C# DBSrv/LoginSrv 的 Rust 口径 conf）")
    ap.add_argument("-MirServerRoot", "--mir-server-root", default="E:/MirServer")
    ap.add_argument("--db-mode", choices=("test", "prod"), default="test")
    ap.add_argument("--what-if", "-WhatIf", dest="what_if", action="store_true")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv)
    if args.selftest:
        return selftest()
    doc = load_profile()
    if not args.what_if and not args.out_dir:
        print("make_ports_b5: --out-dir 必填（或 --what-if/--selftest）", file=sys.stderr)
        return 4
    repo_root = Path(args.repo_root) if args.repo_root else _default_repo_root()
    out_dir = Path(args.out_dir) if args.out_dir else Path(".")
    if not repo_root.is_dir():
        print(f"RED: --repo-root 不存在：{repo_root}", file=sys.stderr)
        return 1
    if not Path(args.mir_server_root).is_dir():
        print(f"RED: -MirServerRoot 不存在：{args.mir_server_root}", file=sys.stderr)
        return 1
    return main_check(out_dir, doc, repo_root, Path(args.mir_server_root),
                      args.db_mode, args.what_if)


def _default_repo_root() -> Path:
    """工作树里跑时指向主检出（C# bin/Release 的 dbsvr.conf 只在主检出）。"""
    import subprocess
    try:
        r = subprocess.run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"],
                           capture_output=True, text=True, check=True)
        common = Path(r.stdout.strip())
        if common.name == ".git":
            return common.parent
    except Exception:
        pass
    return HERE.parents[2]


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
