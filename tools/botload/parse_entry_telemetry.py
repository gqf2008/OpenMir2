#!/usr/bin/env python3
"""parse_entry_telemetry — game-svr `ENTRY_TELEMETRY` 守恒解析器（T-342 / B-14；只读日志）。

取日志里**最后一条** `ENTRY_TELEMETRY svc=game-svr ...` 行（项目口径：最后一条 = 终值），
校验守衡式与字段齐全。缺任一字段/非整数 ⇒ rc=2（fail-closed 并点名）。

守恒式（R3 §3.1）：
  I1 load_admission_enqueued_total = queued_current + cancelled_total + failed_total + dispatched_total
  I2 load_admission_dispatched_total = in_flight_current + reply_taken_total + given_up
  I3 load_admission_failed_total = disconnected_kicks_total + send_fail_total + timeout_total
  I4 fail_count_kick = fail_count_kick_inflight + abandoned_fail_kick
  I5 reply_taken_total = opened_total + same_tick_kick + orphan_reply
  I6 opens_added_total = opened_total + fail_count_kick + opens_remaining_current
退出码：0 = 字段齐且全部守恒成立；1 = 守恒不成立；2 = 无 ENTRY_TELEMETRY / 字段缺 / 用法错。
自测：python -I -B tools/botload/parse_entry_telemetry.py --selftest
"""
from __future__ import annotations
import argparse
import json
import re
import sys

FIELDS = [
    "logon_frames_seen", "enter_attempt", "enter_ok", "loaddb_request_sent",
    "loaddb_reply_seen", "loaddb_write_error", "logon_handler_enter",
    "logon_handler_exit_total", "logon_exit_uncounted", "reply_in_flight",
    "reply_dropped_at_shutdown", "reply_stored", "reply_consumed", "reply_matched",
    "reply_table_max", "db_write_pending",
    "load_admission_enqueued_total", "load_admission_queued_current",
    "load_admission_dispatched_total", "load_admission_cancelled_total",
    "load_admission_failed_total", "load_admission_disconnected_kicks_total",
    "load_admission_send_fail_total", "load_admission_timeout_total",
    "load_admission_in_flight_current", "load_admission_in_flight_max",
    "load_admission_wait_ms_max", "reply_taken_total", "given_up", "orphan_reply",
    "same_tick_kick", "fail_count_kick", "fail_count_kick_inflight",
    "abandoned_fail_kick", "reply_in_flight_max", "opens_added_total",
    "opened_total", "opens_remaining_current",
]


def parse_line(line: str) -> dict:
    out = {}
    for key in FIELDS:
        m = re.search(r"(?:^|\s)" + re.escape(key) + r"=(-?\d+)(?=\s|$)", line)
        if m:
            out[key] = int(m.group(1))
    return out


def check_invariants(r: dict) -> dict:
    checks = {
        "I1_enqueued_eq_queued_cancelled_failed_dispatched": (
            r["load_admission_enqueued_total"]
            == r["load_admission_queued_current"] + r["load_admission_cancelled_total"]
            + r["load_admission_failed_total"] + r["load_admission_dispatched_total"]),
        "I2_dispatched_eq_inflight_replytaken_givenup": (
            r["load_admission_dispatched_total"]
            == r["load_admission_in_flight_current"] + r["reply_taken_total"] + r["given_up"]),
        "I3_failed_eq_disconnected_sendfail_timeout": (
            r["load_admission_failed_total"]
            == r["load_admission_disconnected_kicks_total"]
            + r["load_admission_send_fail_total"] + r["load_admission_timeout_total"]),
        "I4_failcountkick_eq_inflight_abandoned": (
            r["fail_count_kick"] == r["fail_count_kick_inflight"] + r["abandoned_fail_kick"]),
        "I5_replytaken_eq_opened_sametick_orphan": (
            r["reply_taken_total"] == r["opened_total"] + r["same_tick_kick"] + r["orphan_reply"]),
        "I6_opensadded_eq_opened_failkick_remaining": (
            r["opens_added_total"] == r["opened_total"] + r["fail_count_kick"]
            + r["opens_remaining_current"]),
    }
    return checks


def analyze(text: str) -> tuple[dict, int]:
    last = None
    for line in text.splitlines():
        if "ENTRY_TELEMETRY svc=game-svr " in line:
            last = line
    if last is None:
        return {"error": "no ENTRY_TELEMETRY svc=game-svr line"}, 2
    rec = parse_line(last)
    missing = [f for f in FIELDS if f not in rec]
    if missing:
        return {"missing": missing, "ok": False}, 2
    inv = check_invariants(rec)
    ok = all(inv.values())
    return {"fields": rec, "invariants": inv, "ok": ok, "rc": 0 if ok else 1}, (0 if ok else 1)


def _good_line(overrides=None) -> str:
    f = {k: 0 for k in FIELDS}
    f.update({
        "logon_frames_seen": 5000, "enter_attempt": 5000, "enter_ok": 5000,
        "loaddb_request_sent": 5000, "loaddb_reply_seen": 5000,
        "logon_handler_enter": 5000, "logon_handler_exit_total": 5000,
        "reply_stored": 5000, "reply_consumed": 5000, "reply_matched": 5000,
        "load_admission_enqueued_total": 5000, "load_admission_dispatched_total": 5000,
        "load_admission_in_flight_max": 8, "load_admission_wait_ms_max": 590000,
        "reply_taken_total": 5000, "reply_in_flight_max": 8, "reply_table_max": 8,
        "opens_added_total": 5000, "opened_total": 5000,
    })
    if overrides:
        f.update(overrides)
    return "ENTRY_TELEMETRY svc=game-svr " + " ".join("%s=%d" % (k, f[k]) for k in FIELDS)


def selftest() -> int:
    good = _good_line()
    checks = []

    def bad(repl):
        return good.replace(repl[0], repl[1], 1)

    doc, rc = analyze("noise\n" + good + "\nmore noise\n")
    checks.append(("good line rc=0 and invariants ok", rc == 0 and doc["ok"]))
    # last line wins
    doc, rc = analyze(good + "\n" + bad(("reply_taken_total=5000", "reply_taken_total=4999")))
    checks.append(("last line wins (bad last rc=1)", rc == 1))
    doc, rc = analyze(bad(("load_admission_dispatched_total=5000", "load_admission_dispatched_total=5001")))
    checks.append(("I2 bad rc=1", rc == 1 and not doc["invariants"]["I2_dispatched_eq_inflight_replytaken_givenup"]))
    doc, rc = analyze(bad(("load_admission_enqueued_total=5000", "load_admission_enqueued_total=5001")))
    checks.append(("I1 bad rc=1", rc == 1))
    doc, rc = analyze(bad(("fail_count_kick=0", "fail_count_kick=1")))
    checks.append(("I4 bad rc=1", rc == 1))
    doc, rc = analyze(bad(("opens_added_total=5000", "opens_added_total=5001")))
    checks.append(("I6 bad rc=1", rc == 1))
    # R3 实测口径：104/105 归 same_tick_kick；orphan=212；reply_taken 317=103+2+212；
    # fail_count_kick 4897=214(inflight)+4683(abandoned)；dispatched 5000=0+317+4683
    r3 = _good_line({
        "opened_total": 103, "enter_ok": 103, "reply_taken_total": 317,
        "given_up": 4683, "same_tick_kick": 2, "orphan_reply": 212,
        "fail_count_kick": 4897, "fail_count_kick_inflight": 214,
        "abandoned_fail_kick": 4683, "load_admission_in_flight_current": 0,
    })
    doc, rc = analyze(r3)
    checks.append(("r3 reconciliation (orphan 212/same_tick 2/abandoned 4683) rc=0",
                   rc == 0 and doc["ok"]))
    missing = good.replace(" reply_taken_total=5000", "")
    doc, rc = analyze(missing)
    checks.append(("missing field rc=2 and names it", rc == 2 and doc.get("missing") == ["reply_taken_total"]))
    doc, rc = analyze("no telemetry here")
    checks.append(("no ENTRY_TELEMETRY rc=2", rc == 2))
    for name, ok in checks:
        print(("PASS " if ok else "FAIL ") + name)
    n = sum(1 for _, ok in checks if ok)
    print("parse_entry_telemetry selftest: " + ("GREEN %d/%d" % (n, len(checks)) if n == len(checks) else "RED"))
    return 0 if n == len(checks) else 1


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
        print("parse_entry_telemetry: read failed: %s" % ex, file=sys.stderr)
        return 2
    doc, rc = analyze(text)
    if args.json:
        with open(args.json, "w", encoding="utf-8", newline="\n") as fh:
            json.dump(doc, fh, ensure_ascii=False, indent=2)
            fh.write("\n")
    if "error" in doc:
        print("parse_entry_telemetry: " + doc["error"], file=sys.stderr)
        return rc
    if "missing" in doc:
        print("MISSING=" + ",".join(doc["missing"]), file=sys.stderr)
        return rc
    for k, v in doc["invariants"].items():
        if not v:
            print("INVARIANT_FAIL " + k)
    print("parse_entry_telemetry: %s rc=%d" % ("OK" if doc["ok"] else "INVARIANT_MISMATCH", rc))
    return rc


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
