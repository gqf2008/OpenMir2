#!/usr/bin/env python3
"""golden_compare — `MIR2_SHARDS=1` 逐字节等价判据（卡 openmir2-shard-mapid-ownership，B5 窗口）。

口径（`docs/shard-runtime-20261116.md` §5/§6.4）：同一构建、同一脚本化负载跑两臂
（未设 `MIR2_SHARDS` vs `MIR2_SHARDS=1`），把每行开头的 12 位墙钟时间戳
`HH:MM:SS.mmm` 剥掉后比对：

  * **顺序敏感逐字节**：剥戳后的全文按字节相等（第一处差异定位到行号并给上下文）；
  * **行多重集**：两侧行集合（含重复计数）相等 —— 顺序抖动时用它区分「内容相同、交错不同」。

退出码：0 两臂等价；2 不等价（差异摘要）；3 读文件失败；4 用法错误。
自测：`python -I -B tools/window/shard/golden_compare.py --selftest`（无需真日志）。
"""

from __future__ import annotations

import argparse
import re
import sys
from collections import Counter

TS_PREFIX = re.compile(r"^\d\d:\d\d:\d\d\.\d{3}")


def strip_ts(line: str) -> str:
    m = TS_PREFIX.match(line)
    return line[m.end():] if m else line


def load(path: str) -> list[str]:
    with open(path, "r", encoding="utf-8", errors="replace") as fh:
        return [strip_ts(ln.rstrip("\r\n")) for ln in fh]


def compare(a: list[str], b: list[str]) -> tuple[bool, dict[str, object]]:
    joined_a = "\n".join(a)
    joined_b = "\n".join(b)
    byte_equal = joined_a.encode("utf-8") == joined_b.encode("utf-8")
    first_diff = None
    if not byte_equal:
        for i in range(min(len(a), len(b))):
            if a[i] != b[i]:
                first_diff = i
                break
        if first_diff is None and len(a) != len(b):
            first_diff = min(len(a), len(b))
    ms_a, ms_b = Counter(a), Counter(b)
    multiset_equal = ms_a == ms_b
    report: dict[str, object] = {
        "lines_a": len(a),
        "lines_b": len(b),
        "byte_equal": byte_equal,
        "multiset_equal": multiset_equal,
        "first_diff_line": first_diff,
    }
    if first_diff is not None:
        lo = max(0, first_diff - 2)
        report["context_a"] = a[lo:first_diff + 3]
        report["context_b"] = b[lo:first_diff + 3]
    if not multiset_equal:
        only_a = [ln for ln, n in (ms_a - ms_b).items() for _ in range(n)]
        only_b = [ln for ln, n in (ms_b - ms_a).items() for _ in range(n)]
        report["only_in_a"] = only_a[:10]
        report["only_in_b"] = only_b[:10]
        report["only_a_total"] = len(only_a)
        report["only_b_total"] = len(only_b)
    return (byte_equal and multiset_equal), report


def selftest() -> int:
    ok = True

    def chk(cond: bool, name: str) -> bool:
        print(f"[selftest] {'PASS' if cond else 'FAIL'} {name}")
        return cond

    def comp(x: list[str], y: list[str]) -> tuple[bool, dict[str, object]]:
        return compare([strip_ts(ln) for ln in x], [strip_ts(ln) for ln in y])

    a = ["12:00:00.001 hello", "12:00:00.002 world"]
    b = ["12:00:01.999 hello", "12:00:02.000 world"]
    eq, rep = comp(a, b)
    ok &= chk(eq and rep["byte_equal"], "仅时间戳不同 ⇒ 等价")
    c = ["12:00:00.001 hello", "12:00:00.002 worlD"]
    eq, rep = comp(a, c)
    ok &= chk(not eq and rep["first_diff_line"] == 1, "一行一字节差异 ⇒ 不等价并定位行")
    d = ["12:00:00.002 world", "12:00:00.001 hello"]
    eq, rep = comp(a, d)
    ok &= chk(not eq and not rep["byte_equal"] and rep["multiset_equal"], "顺序对调 ⇒ 字节不等但多重集相等")
    e = ["12:00:00.001 hello"]
    eq, rep = comp(a, e)
    ok &= chk(not eq and not rep["multiset_equal"], "少一行 ⇒ 多重集不等")
    ok &= chk(strip_ts("12:34:56.789 X") == " X", "剥戳后保留行尾空格")
    ok &= chk(strip_ts("no ts") == "no ts", "无戳行原样")
    print(f"[selftest] {'ALL PASS' if ok else 'FAILED'}")
    return 0 if ok else 1


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="MIR2_SHARDS=1 逐字节等价比对（剥 12 位时间戳）")
    ap.add_argument("--a", help="臂 A 日志（未设 MIR2_SHARDS）")
    ap.add_argument("--b", help="臂 B 日志（MIR2_SHARDS=1）")
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv)
    if args.selftest:
        return selftest()
    if not (args.a and args.b):
        print("golden_compare: --a 与 --b 必填（或 --selftest）", file=sys.stderr)
        return 4
    try:
        a, b = load(args.a), load(args.b)
    except OSError as e:
        print(f"golden_compare: 读文件失败：{e}", file=sys.stderr)
        return 3
    eq, rep = compare(a, b)
    if args.json:
        import json
        print(json.dumps(rep, ensure_ascii=False, indent=1))
    else:
        print(f"byte_equal={rep['byte_equal']} multiset_equal={rep['multiset_equal']} "
              f"lines_a={rep['lines_a']} lines_b={rep['lines_b']} first_diff={rep['first_diff_line']}")
        for key in ("context_a", "context_b", "only_in_a", "only_in_b"):
            if key in rep:
                print(f"  {key}:")
                for line in rep[key][:5]:
                    print(f"    {line!r}")
    return 0 if eq else 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
