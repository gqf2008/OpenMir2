#!/usr/bin/env python3
"""gate_stats.ndjson 复算器（卡 `openmir2-gate-noncritical-flood`）。

读 game-svr 在 `MIR2_GATE_STATS_OUT=<dir>` 下写出的 `gate_stats.ndjson`（每行 = 一条 gate 线的
**累计快照**，5s 一条），做两件事：

1. **账本复算**：按首尾两行差分出窗口增量（`drop_noncritical_frames` / `noncritical_sent_frames`
   / `coalesce_*`），给出每个 gate 的丢弃率与 top 丢弃 ident，并判定「turn 洪泛」
   （丢弃率 > 50% 且 top2 ident 都在 {10 SM_TURN, 41 SM_FEATURECHANGED}）。
2. **合并开关判据**：`--expect-coalesce on|off` 校验槽活动；`--before/--after` 两跑对照
   （开启合并的 run 必须有槽活动；drop 下降只是**读数**，不是墙钟判据）。

字段名写死（与服务端口径同源）；**不写死任何 2k/具体档位数字**——判据只依赖结构：
占比、ident 集合、槽上限（4096，协议常量）。

退出码：0 = 全部 PASS/INFO；1 = 有 RED（缺字段、槽上限被破、开关与计数矛盾、
`--expect-coalesce on` 却零活动、`off` 却有活动）。

用法：
    python -I -B tools/botload/gate_stats_recompute.py <gate_stats.ndjson> [--expect-coalesce on|off] [--json]
    python -I -B tools/botload/gate_stats_recompute.py --before A.ndjson --after B.ndjson
    python -I -B tools/botload/gate_stats_recompute.py --selftest
"""

from __future__ import annotations

import argparse
import json
import sys
import tempfile
from pathlib import Path

# ---- 口径常量（钉死；与服务端 gate_backpressure.rs 同源） --------------------------------

# 合并槽承载的 ident：SM_TURN(10) + SM_FEATURECHANGED(41)。
TURN_IDENTS = (10, 41)
# 每条 gate 线的合并槽帧数上限（gate_backpressure::COALESCE_GATE_MAX_FRAMES）。
GATE_SLOT_CAP = 4096
# 「洪泛」判定：非关键丢弃占非关键通道收到总数的比例。
FLOOD_DROP_RATIO = 0.5

REQUIRED_FIELDS = (
    "drop_noncritical_frames",
    "noncritical_sent_frames",
    "coalesce_slots_current",
    "coalesce_slots_max",
    "coalesce_sent_frames",
    "coalesce_overwritten_frames",
    "coalesce_overflow_frames",
    "coalesce_purged_frames",
)

COALESCE_COUNTERS = (
    "coalesce_sent_frames",
    "coalesce_overwritten_frames",
    "coalesce_overflow_frames",
    "coalesce_purged_frames",
)


class InputError(Exception):
    pass


def load_rows(path: str) -> list[dict]:
    rows: list[dict] = []
    text = Path(path).read_text(encoding="utf-8", errors="strict")
    for lineno, line in enumerate(text.splitlines(), 1):
        line = line.strip()
        if not line:
            continue
        try:
            obj = json.loads(line)
        except json.JSONDecodeError as exc:
            raise InputError(f"{path}:{lineno}: 非法 JSON：{exc}") from exc
        if not isinstance(obj, dict):
            raise InputError(f"{path}:{lineno}: 每行必须是 JSON 对象")
        rows.append(obj)
    if not rows:
        raise InputError(f"{path}: 没有任何行")
    return rows


def per_gate(rows: list[dict]) -> dict[int, tuple[dict, dict, int]]:
    """gate -> (首行, 末行, 行数)。差分口径：末行-首行；单行文件视首行为全零基线。"""
    first: dict[int, dict] = {}
    last: dict[int, dict] = {}
    count: dict[int, int] = {}
    for obj in rows:
        gate = obj.get("gate")
        if not isinstance(gate, int):
            raise InputError(f"行缺整数 gate：{obj}")
        first.setdefault(gate, obj)
        last[gate] = obj
        count[gate] = count.get(gate, 0) + 1
    return {g: (first[g], last[g], count[g]) for g in last}


def counter_delta(first: dict, last: dict, field: str) -> int | None:
    a = first.get(field, 0)
    b = last.get(field, 0)
    if not isinstance(a, int) or not isinstance(b, int):
        return None
    return b - a


def parse_top(raw: object) -> list[tuple[int, int]]:
    """`"41:123,10:456"` -> [(41,123),(10,456)]；坏格式的项跳过（top 列表只是归因提示）。"""
    if not isinstance(raw, str) or not raw:
        return []
    out: list[tuple[int, int]] = []
    for item in raw.split(","):
        ident, sep, value = item.partition(":")
        if not sep:
            continue
        try:
            out.append((int(ident), int(value)))
        except ValueError:
            continue
    return out


def gate_report(gate: int, first: dict, last: dict, rows_per_gate: int) -> dict:
    missing = [f for f in REQUIRED_FIELDS if f not in last]
    drop = counter_delta(first, last, "drop_noncritical_frames")
    sent = counter_delta(first, last, "noncritical_sent_frames")
    total = None if drop is None or sent is None else drop + sent
    ratio = None if not total else drop / total
    top = parse_top(last.get("top_idents"))
    flood = (
        ratio is not None
        and ratio > FLOOD_DROP_RATIO
        and len(top) >= 2
        and all(ident in TURN_IDENTS for ident, _ in top[:2])
    )
    return {
        "gate": gate,
        "rows": rows_per_gate,
        "missing": missing,
        "drop": drop,
        "sent": sent,
        "total": total,
        "drop_ratio": ratio,
        "top_idents": top,
        "flood": flood,
        "coalesce": {f: counter_delta(first, last, f) for f in COALESCE_COUNTERS},
        "coalesce_current": last.get("coalesce_slots_current"),
        "coalesce_max": last.get("coalesce_slots_max"),
        "drop_bytes": counter_delta(first, last, "drop_noncritical_bytes"),
    }


def coalesce_active(rep: dict) -> bool:
    counts = rep["coalesce"]
    return (counts.get("coalesce_sent_frames") or 0) + (
        counts.get("coalesce_overwritten_frames") or 0
    ) > 0


def evaluate(rep: dict, expect_coalesce: str) -> list[str]:
    fails: list[str] = []
    if rep["missing"]:
        fails.append("缺字段（可能跑的是旧二进制/未设 MIR2_GATE_STATS_OUT）：" + ",".join(rep["missing"]))
    if rep["drop"] is None or rep["sent"] is None:
        fails.append("drop_noncritical_frames / noncritical_sent_frames 不是整数")
    cap = rep["coalesce_max"]
    if isinstance(cap, int) and cap > GATE_SLOT_CAP:
        fails.append(f"合并槽高水位 {cap} > 上限 {GATE_SLOT_CAP}（有界性被破坏）")
    active = coalesce_active(rep)
    if expect_coalesce == "on" and not active:
        fails.append("--expect-coalesce on 但槽活动为 0（合并未生效或 env 未传进 game-svr）")
    if expect_coalesce == "off":
        moved = [k for k, v in rep["coalesce"].items() if (v or 0) > 0]
        if moved:
            fails.append("--expect-coalesce off 但计数非 0：" + ",".join(moved))
    return fails


def fmt_report(rep: dict) -> str:
    ratio = "n/a" if rep["drop_ratio"] is None else f"{rep['drop_ratio']:.3f}"
    top = ",".join(f"{i}:{n}" for i, n in rep["top_idents"]) or "n/a"
    counts = rep["coalesce"]
    return (
        f"gate {rep['gate']}: rows={rep['rows']} drop={rep['drop']} sent={rep['sent']} "
        f"total={rep['total']} ratio={ratio} flood={'yes' if rep['flood'] else 'no'} top={top}\n"
        f"  coalesce: sent={counts.get('coalesce_sent_frames')} "
        f"overwritten={counts.get('coalesce_overwritten_frames')} "
        f"overflow={counts.get('coalesce_overflow_frames')} "
        f"purged={counts.get('coalesce_purged_frames')} "
        f"current={rep['coalesce_current']} max={rep['coalesce_max']}"
    )


def run_single(path: str, expect_coalesce: str, as_json: bool) -> int:
    rows = load_rows(path)
    gates = per_gate(rows)
    reports = [gate_report(g, f, l, n) for g, (f, l, n) in sorted(gates.items())]
    fails: list[str] = []
    for rep in reports:
        fails.extend(f"gate {rep['gate']}: {msg}" for msg in evaluate(rep, expect_coalesce))
    verdict = "RED" if fails else "PASS"
    if as_json:
        print(json.dumps({"verdict": verdict, "fails": fails, "gates": reports}, ensure_ascii=False))
    else:
        for rep in reports:
            print(fmt_report(rep))
        for msg in fails:
            print(f"RED: {msg}")
        print(f"VERDICT: {verdict}")
    return 1 if fails else 0


def run_compare(before: str, after: str, as_json: bool) -> int:
    b_gates = per_gate(load_rows(before))
    a_gates = per_gate(load_rows(after))
    fails: list[str] = []
    rows_out: list[dict] = []
    for gate in sorted(set(b_gates) | set(a_gates)):
        if gate not in a_gates:
            fails.append(f"gate {gate}: after 文件缺该 gate")
            continue
        if gate not in b_gates:
            fails.append(f"gate {gate}: before 文件缺该 gate")
            continue
        bf, bl, bn = b_gates[gate]
        af, al, an = a_gates[gate]
        brep = gate_report(gate, bf, bl, bn)
        arep = gate_report(gate, af, al, an)
        # 结构判据：开启合并的一跑必须有槽活动。
        fails.extend(f"gate {gate}: {msg}" for msg in evaluate(arep, "on"))
        drop_delta = None
        if brep["drop"] is not None and arep["drop"] is not None:
            drop_delta = arep["drop"] - brep["drop"]
        rows_out.append(
            {
                "gate": gate,
                "before_drop": brep["drop"],
                "after_drop": arep["drop"],
                "drop_delta": drop_delta,
                "before_ratio": brep["drop_ratio"],
                "after_ratio": arep["drop_ratio"],
                "after_coalesce": arep["coalesce"],
            }
        )
    verdict = "RED" if fails else "PASS"
    if as_json:
        print(json.dumps({"verdict": verdict, "fails": fails, "gates": rows_out}, ensure_ascii=False))
    else:
        for row in rows_out:
            print(
                f"gate {row['gate']}: drop {row['before_drop']} -> {row['after_drop']} "
                f"(Δ={row['drop_delta']}) ratio {row['before_ratio']} -> {row['after_ratio']} "
                f"coalesce_sent={row['after_coalesce'].get('coalesce_sent_frames')}"
            )
        print("注：drop 下降只是读数（负载需一致），不是墙钟判据；RED 只源于结构检查。")
        for msg in fails:
            print(f"RED: {msg}")
        print(f"VERDICT: {verdict}")
    return 1 if fails else 0


# ---- selftest ---------------------------------------------------------------------------


def _fixture(lines: list[dict]) -> str:
    fd = tempfile.NamedTemporaryFile(  # noqa: SIM115 - selftest 生命周期内保留
        mode="w", suffix=".ndjson", encoding="utf-8", delete=False
    )
    try:
        for obj in lines:
            fd.write(json.dumps(obj, ensure_ascii=False) + "\n")
    finally:
        fd.close()
    return fd.name


def _row(gate: int, t: int, drop: int, delivered: int, top: str, **coalesce: int) -> dict:
    row = {
        "wall_ms": 1_000 + t,
        "t_ms": t,
        "gate": gate,
        "drop_noncritical_frames": drop,
        "drop_noncritical_bytes": drop * 40,
        "noncritical_sent_frames": delivered,
        "coalesce_slots_current": coalesce.get("current", 0),
        "coalesce_slots_max": coalesce.get("max", 0),
        "coalesce_sent_frames": coalesce.get("sent", 0),
        "coalesce_overwritten_frames": coalesce.get("overwritten", 0),
        "coalesce_overflow_frames": coalesce.get("overflow", 0),
        "coalesce_purged_frames": coalesce.get("purged", 0),
        "top_idents": top,
    }
    return row


def selftest() -> int:
    paths: list[str] = []
    try:
        # 1) turn 洪泛识别：drop 60 / sent 40 ⇒ ratio 0.6；top2 = 41,10。
        flood = _fixture(
            [
                _row(0, 0, 0, 0, "", sent=0),
                _row(0, 5000, 60, 40, "41:5,10:4,sentinel:1", sent=10, overwritten=20),
            ]
        )
        paths.append(flood)
        rows = per_gate(load_rows(flood))
        rep = gate_report(0, *rows[0])
        assert rep["flood"] is True, rep
        assert rep["drop"] == 60 and rep["sent"] == 40 and rep["total"] == 100, rep
        assert abs(rep["drop_ratio"] - 0.6) < 1e-9
        assert evaluate(rep, "on") == [], evaluate(rep, "on")

        # 2) 占比不到一半 ⇒ 不是洪泛。
        calm = _fixture(
            [
                _row(1, 0, 0, 0, ""),
                _row(1, 5000, 30, 70, "41:5,10:4"),
            ]
        )
        paths.append(calm)
        rows = per_gate(load_rows(calm))
        assert gate_report(1, *rows[1])["flood"] is False

        # 3) top2 不在 turn 集合 ⇒ 不是洪泛（即使丢弃率高）。
        other = _fixture(
            [
                _row(2, 0, 0, 0, ""),
                _row(2, 5000, 90, 10, "657:5,11:4"),
            ]
        )
        paths.append(other)
        rows = per_gate(load_rows(other))
        assert gate_report(2, *rows[2])["flood"] is False

        # 4) 缺字段 ⇒ RED（fail-closed）。
        broken = _fixture([{"gate": 3, "drop_noncritical_frames": 1, "noncritical_sent_frames": 0}])
        paths.append(broken)
        rows = per_gate(load_rows(broken))
        rep = gate_report(3, *rows[3])
        assert evaluate(rep, "any"), "缺字段必须 RED"

        # 5) 槽上限被破 ⇒ RED。
        over = _fixture(
            [
                _row(4, 0, 0, 0, "", max=GATE_SLOT_CAP + 1),
                _row(4, 5000, 1, 9, "", max=GATE_SLOT_CAP + 1, sent=1),
            ]
        )
        paths.append(over)
        rows = per_gate(load_rows(over))
        assert evaluate(gate_report(4, *rows[4]), "on"), "超上限必须 RED"

        # 6) expect off 但计数非 0 ⇒ RED；expect on 但零活动 ⇒ RED。
        rows = per_gate(load_rows(flood))
        assert evaluate(gate_report(0, *rows[0]), "off"), "off 却有活动必须 RED"
        zero = _fixture([_row(5, 0, 0, 0, ""), _row(5, 5000, 10, 10, "")])
        paths.append(zero)
        rows = per_gate(load_rows(zero))
        assert evaluate(gate_report(5, *rows[5]), "on"), "on 却零活动必须 RED"

        # 7) 对照模式：after 有槽活动 ⇒ PASS；after 零活动 ⇒ RED。
        rc_ok = run_compare(flood, flood, as_json=True)
        # flood 文件作为 after 时 gate 0 有活动 ⇒ PASS（同文件也满足 before/after 同 gate）。
        assert rc_ok == 0, "after 有槽活动必须 PASS"
        rc_bad = run_compare(flood, zero, as_json=False)
        assert rc_bad == 1, "gate 集合不一致/零活动必须 RED"

        # 8) 坏 JSON ⇒ InputError。
        bad = _fixture([{"gate": 0}])
        Path(bad).write_text("{not json}\n", encoding="utf-8")
        paths.append(bad)
        try:
            load_rows(bad)
        except InputError:
            pass
        else:
            raise AssertionError("坏 JSON 必须报 InputError")
    finally:
        for p in paths:
            try:
                Path(p).unlink()
            except OSError:
                pass
    print("SELFTEST PASS")
    return 0


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("files", nargs="*", help="gate_stats.ndjson（可多个）")
    ap.add_argument("--before", help="对照模式：合并关闭的一跑")
    ap.add_argument("--after", help="对照模式：合并开启的一跑")
    ap.add_argument(
        "--expect-coalesce",
        choices=("on", "off", "any"),
        default="any",
        help="校验合并槽活动（默认 any = 只做账本复算）",
    )
    ap.add_argument("--json", action="store_true", help="输出 JSON")
    ap.add_argument("--selftest", action="store_true", help="内置自测")
    args = ap.parse_args(argv)
    try:
        if args.selftest:
            return selftest()
        if args.before or args.after:
            if not (args.before and args.after):
                print("RED: --before 与 --after 必须同时给", file=sys.stderr)
                return 1
            return run_compare(args.before, args.after, args.json)
        if not args.files:
            print("RED: 至少给一个 gate_stats.ndjson（或 --selftest）", file=sys.stderr)
            return 1
        rc = 0
        for path in args.files:
            rc = max(rc, run_single(path, args.expect_coalesce, args.json))
        return rc
    except InputError as exc:
        print(f"RED: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
