#!/usr/bin/env python3
"""parse_admission — D 批 5000 档 admission 计数器机读解析（只读日志，不连栈/库）。

入仓：卡 `rf5-adopt`（RF-5 收编，2026-12-15）；源 `E:/OPC/tools/d-batch/parse_admission.py` sha256
`678ccc26c99c71def3aff727663006d47c35d62210b18a33a47745d82961b6d2`（行为不变，仅加本头注）。

输入：game-svr 日志（含 `event=gate_backpressure_summary ...` 行；每 gate 取最后一条）。
输出（stdout 或 --json）：每 gate 的 admission 字段 + 不变量判定。
字段（卡 openmir2-admission-queue-not-reject）：
  gate, rejected_sessions, rejected_by_age, rejected_by_capacity, rejected_immediate,
  close_inworld_sessions, queued_admission_sessions, queued_admission_current,
  released_admission_sessions, admission_wait_ms_max, deferred_admission_max,
  admission_frame_dropped, overflow_sessions
不变量：rejected_sessions == rejected_by_age + rejected_by_capacity + rejected_immediate
       close_inworld_sessions == 0
退出码：0 = 至少一条 summary、字段齐、不变量成立、close_inworld_sessions=0；
       1 = 不变量或 close_inworld 不成立；2 = 无 summary / 字段缺 / 用法错。
自测：python -I -B parse_admission.py --selftest
"""
from __future__ import annotations
import argparse
import json
import re
import sys

FIELDS = [
    "gate", "rejected_sessions", "rejected_by_age", "rejected_by_capacity",
    "rejected_immediate", "close_inworld_sessions", "queued_admission_sessions",
    "queued_admission_current", "released_admission_sessions", "admission_wait_ms_max",
    "deferred_admission_max", "admission_frame_dropped", "overflow_sessions",
]
OPTIONAL = ["uptime_ms", "close_failures", "defer_login_frames"]


def parse_line(line: str) -> dict:
    out = {}
    for key in FIELDS + OPTIONAL:
        m = re.search(r"(?:^|\s)" + re.escape(key) + r"=(-?\d+)(?=\s|$)", line)
        if m:
            out[key] = int(m.group(1))
    return out


def analyze(text: str) -> tuple[dict, int]:
    last = {}
    for line in text.splitlines():
        if "event=gate_backpressure_summary" not in line:
            continue
        rec = parse_line(line)
        if "gate" in rec:
            last[rec["gate"]] = rec
    if not last:
        return {"error": "no gate_backpressure_summary line"}, 2
    gates = {}
    ok = True
    any_missing = False
    for gate in sorted(last):
        rec = last[gate]
        missing = [f for f in FIELDS if f not in rec]
        if missing:
            gates[str(gate)] = {"missing": missing, "raw": rec}
            ok = False
            any_missing = True
            continue
        inv = (rec["rejected_sessions"] ==
               rec["rejected_by_age"] + rec["rejected_by_capacity"] + rec["rejected_immediate"])
        close0 = rec["close_inworld_sessions"] == 0
        gates[str(gate)] = {
            **rec,
            "invariant_rejected_eq_sum": inv,
            "close_inworld_zero": close0,
            "ok": inv and close0,
        }
        ok = ok and inv and close0
    if any_missing:
        return {"gates": gates, "ok": False}, 2
    return {"gates": gates, "ok": ok}, (0 if ok else 1)


def selftest() -> int:
    good = ("2026-12-15 [INF] event=gate_backpressure_summary gate=0 queue_enabled=1 "
            "overflow_sessions=3 rejected_sessions=2 rejected_by_age=1 rejected_by_capacity=1 "
            "rejected_immediate=0 close_inworld_sessions=0 queued_admission_sessions=120 "
            "queued_admission_current=0 released_admission_sessions=118 admission_wait_ms_max=1200 "
            "deferred_admission_max=3 admission_frame_dropped=0 uptime_ms=100000")
    bad_inv = good.replace("rejected_sessions=2", "rejected_sessions=5")
    bad_close = good.replace("close_inworld_sessions=0", "close_inworld_sessions=1")
    missing = good.replace(" rejected_by_age=1", "")
    checks = []
    doc, rc = analyze("noise\n" + good + "\n" + good.replace("gate=0", "gate=1"))
    checks.append(("good two gates rc=0", rc == 0 and doc["ok"] and len(doc["gates"]) == 2))
    doc, rc = analyze("\n".join([good, good.replace("rejected_sessions=2", "rejected_sessions=9")]))
    checks.append(("last line wins + invariant bad rc=1", rc == 1 and not doc["gates"]["0"]["invariant_rejected_eq_sum"]))
    doc, rc = analyze(bad_inv)
    checks.append(("bad invariant rc=1", rc == 1))
    doc, rc = analyze(bad_close)
    checks.append(("close_inworld nonzero rc=1", rc == 1 and not doc["gates"]["0"]["close_inworld_zero"]))
    doc, rc = analyze(missing)
    checks.append(("missing field rc=2", rc == 2))
    doc, rc = analyze("nothing here")
    checks.append(("no summary rc=2", rc == 2))
    for name, ok in checks:
        print(("PASS " if ok else "FAIL ") + name)
    ok = all(ok for _, ok in checks)
    print("parse_admission selftest: " + ("GREEN %d/%d" % (sum(1 for _, o in checks if o), len(checks)) if ok else "RED"))
    return 0 if ok else 1


def main(argv) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("log", nargs="?")
    ap.add_argument("--json")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv)
    if args.selftest:
        return selftest()
    if not args.log:
        ap.print_usage()
        return 2
    try:
        with open(args.log, encoding="utf-8", errors="replace") as fh:
            text = fh.read()
    except OSError as ex:
        print("parse_admission: 读日志失败：%s" % ex, file=sys.stderr)
        return 2
    doc, rc = analyze(text)
    if args.json:
        with open(args.json, "w", encoding="utf-8", newline="\n") as fh:
            json.dump(doc, fh, ensure_ascii=False, indent=2)
            fh.write("\n")
    if "error" in doc:
        print("parse_admission: " + doc["error"], file=sys.stderr)
        return rc
    for g, rec in doc["gates"].items():
        if "missing" in rec:
            print("gate=%s MISSING=%s" % (g, ",".join(rec["missing"])))
            continue
        print("gate=%s rejected_sessions=%d age=%d capacity=%d immediate=%d close_inworld=%d "
              "queued=%d released=%d wait_max_ms=%d deferred_max=%d ok=%s" % (
                  g, rec["rejected_sessions"], rec["rejected_by_age"], rec["rejected_by_capacity"],
                  rec["rejected_immediate"], rec["close_inworld_sessions"],
                  rec["queued_admission_sessions"], rec["released_admission_sessions"],
                  rec["admission_wait_ms_max"], rec["deferred_admission_max"], rec["ok"]))
    return rc


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
