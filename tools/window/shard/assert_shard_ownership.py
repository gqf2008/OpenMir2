#!/usr/bin/env python3
"""assert_shard_ownership — B5 窗口的 N>1 归属 fail-closed 断言（卡 openmir2-shard-mapid-ownership）。

两种模式，对同一冻结构建的两条臂：

* `--mode n1`：`MIR2_SHARDS` 未设（或 =1）⇒ 日志里**不得**出现分片启动行，
  且被测角色必须正常 `进世界 ChrName:<chr> `（证明下面的拒绝是归属特有，不是登录坏了）；
* `--mode n2`：`MIR2_SHARDS=2 MIR2_SHARD_MAP_GROUPS="1:<角色所在图>;0:*"` ⇒
  ① 启动行「世界分片：MIR2_SHARDS=2」与「shard 1 已划分 …」在场；
  ② 该角色的进图被 fail-closed：出现「进世界失败 ChrName:<chr>…MapNotInShard」；
  ③ **不得**出现该角色的「进世界 ChrName:<chr> CurMap:…」成功行（stub 上禁止实体）。

退出码：0 全过；2 有断言失败；3 读日志失败；4 用法错误。
自测：`python -I -B tools/window/shard/assert_shard_ownership.py --selftest`。
"""

from __future__ import annotations

import argparse
import json
import re
import sys

REFUSAL = "MapNotInShard"
# 运行期实际观测到的两种 fail-closed 形态（共同点：都点名被拒角色且「属其它片/MapNotInShard」）：
REFUSAL_PATTERNS = (
    "进世界失败 ChrName:{}[^\\n]*" + REFUSAL,
    "拒绝进图（跨片 fail-closed，P2-2）：ChrName:{}[^\\n]*属其它片",
)
REFUSAL_COUNTER = "累计跨片进图拒绝 ([1-9][0-9]*)"


def checks_n1(lines: list[str], chr_name: str) -> list[tuple[bool, str]]:
    has_shard_line = any("世界分片：" in ln for ln in lines)
    enter = re.compile("进世界 ChrName:" + re.escape(chr_name) + " ")
    entered = any(enter.search(ln) for ln in lines)
    return [
        (not has_shard_line, "n1：不得出现分片启动行（单片零新增日志）"),
        (entered, f"n1：角色 {chr_name} 必须正常进世界"),
    ]


def checks_n2(lines: list[str], chr_name: str) -> list[tuple[bool, str]]:
    has_banner = any("世界分片：MIR2_SHARDS=2" in ln for ln in lines)
    has_shard1 = any("shard 1 已划分" in ln for ln in lines)
    refused = any(re.search(pat.format(re.escape(chr_name)), ln)
                  for ln in lines for pat in REFUSAL_PATTERNS)
    counter_hit = any(re.search(REFUSAL_COUNTER, ln) for ln in lines)
    enter = re.compile("进世界 ChrName:" + re.escape(chr_name) + " ")
    entered = any(enter.search(ln) for ln in lines)
    return [
        (has_banner, "n2：启动行「世界分片：MIR2_SHARDS=2」在场"),
        (has_shard1, "n2：启动行「shard 1 已划分 …」在场"),
        (refused, f"n2：角色 {chr_name} 进图必须 fail-closed（进世界失败 …{REFUSAL} 或 拒绝进图（跨片）…属其它片）"),
        (counter_hit, "n2：跨片进图拒绝计数 ≥1（累计跨片进图拒绝 N）"),
        (not entered, f"n2：角色 {chr_name} 不得出现进世界成功行（stub 上禁止实体）"),
    ]


def run(lines: list[str], mode: str, chr_name: str) -> tuple[int, list[tuple[bool, str]]]:
    checks = checks_n1(lines, chr_name) if mode == "n1" else checks_n2(lines, chr_name)
    return (0 if all(ok for ok, _ in checks) else 2), checks


def selftest() -> int:
    ok = True

    def chk(cond: bool, name: str) -> bool:
        print(f"[selftest] {'PASS' if cond else 'FAIL'} {name}")
        return cond

    n1_good = ["进世界 ChrName:hero CurMap:3 (330,330) Dir:0 entity=7"]
    n1_bad_line = n1_good + ["世界分片：MIR2_SHARDS=2 MIR2_SHARD_MAP_GROUPS=<unset>"]
    n2_good_alt = [
        "世界分片：MIR2_SHARDS=2 MIR2_SHARD_MAP_GROUPS=1:0;0:*",
        "shard 1 已划分 1 张地图并起独立 World/sim 线程",
        "拒绝进图（跨片 fail-closed，P2-2）：ChrName:hero CurMap:0 map_id=26 属其它片（handoff 在 P2-5）；累计跨片进图拒绝 1",
    ]
    n2_good = [
        "世界分片：MIR2_SHARDS=2 MIR2_SHARD_MAP_GROUPS=1:3;0:*（每片一个固定 sim 线程；…）",
        "地图组覆盖校验：shards=2 maps=10 assigned=10 unassigned=0 per_shard=[9,1]",
        "shard 1 已划分 1 张地图并起独立 World/sim 线程，但登录仍只落片 0（无全局会话键）⇒ 该片当前 0 会话；跨片进入按 fail-closed 拒绝",
        "进世界失败 ChrName:hero：MapNotInShard",
        "累计跨片进图拒绝 1",
    ]
    n2_entered = n2_good + ["进世界 ChrName:hero CurMap:3 (330,330) Dir:0 entity=7"]
    n2_no_refusal = n2_good[:3]

    rc, _ = run(n1_good, "n1", "hero")
    ok &= chk(rc == 0, "n1 正常进世界 ⇒ rc=0")
    rc, _ = run(n1_bad_line, "n1", "hero")
    ok &= chk(rc == 2, "n1 出现分片行 ⇒ rc=2")
    rc, _ = run(n2_good_alt, "n2", "hero")
    ok &= chk(rc == 0, "n2 运行期形态（拒绝进图（跨片））⇒ rc=0")
    rc, _ = run(n2_good, "n2", "hero")
    ok &= chk(rc == 0, "n2 拒绝+未进世界 ⇒ rc=0")
    rc, _ = run(n2_entered, "n2", "hero")
    ok &= chk(rc == 2, "n2 既拒绝又进世界 ⇒ rc=2（stub 上禁止实体）")
    rc, _ = run(n2_no_refusal, "n2", "hero")
    ok &= chk(rc == 2, "n2 无拒绝行 ⇒ rc=2")
    print(f"[selftest] {'ALL PASS' if ok else 'FAILED'}")
    return 0 if ok else 1


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="B5 N>1 归属 fail-closed 断言（game-svr 日志）")
    ap.add_argument("--log", help="game-svr.out.log")
    ap.add_argument("--mode", choices=["n1", "n2"])
    ap.add_argument("--chr", required=False, help="被测角色名")
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv)
    if args.selftest:
        return selftest()
    if not (args.log and args.mode and args.chr):
        print("assert_shard_ownership: --log/--mode/--chr 必填（或 --selftest）", file=sys.stderr)
        return 4
    try:
        with open(args.log, "r", encoding="utf-8", errors="replace") as fh:
            lines = [ln.rstrip("\r\n") for ln in fh]
    except OSError as e:
        print(f"assert_shard_ownership: 读日志失败：{e}", file=sys.stderr)
        return 3
    rc, checks = run(lines, args.mode, args.chr)
    if args.json:
        print(json.dumps({"mode": args.mode, "chr": args.chr, "ok": rc == 0,
                          "checks": [{"ok": ok, "name": name} for ok, name in checks]},
                         ensure_ascii=False, indent=1))
    else:
        print(f"mode={args.mode} chr={args.chr} ok={rc == 0}")
        for ok, name in checks:
            print(f"  [{'PASS' if ok else 'FAIL'}] {name}")
    return rc


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
