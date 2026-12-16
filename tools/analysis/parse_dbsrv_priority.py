#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""parse_dbsrv_priority — DBSrv 阶段 3（T-345）`[DBPRIO]` 只读解析/机判。

输入：`--log db-srv.out.log`（含 `[DBPRIO] scope=<start|periodic|conn_close> ...`
行）；`--arm off|on`；`--json out.json`；`--selftest`。
只读：不连栈、不连/写 DB、不写除 `--json` 外的任何文件。

行格式（`mir2-rs/bins/db-srv/src/sched.rs` / `data.rs`，master 55ed7b0e 实查）：
  `[DBPRIO] scope=<start|periodic|conn_close> priority_enqueued_total=<n>
   priority_high_dispatched_total=<n> priority_low_dispatched_total=<n>
   priority_dispatched_total=<n> priority_completed_total=<n>
   priority_process_err_total=<n> priority_aborted_total=<n>
   priority_writer_aborted_total=<n> priority_queued_current=<n>
   priority_queued_bytes_current=<n> priority_in_flight_current=<n>
   priority_queue_wait_ms_max=<n> conserved=<0|1>`
（12 个 priority_* + scope + conserved = 14 token）。

机判（阶段 3 草案 §1.1/§3 工具 1）：
  * off 臂：`[DBPRIO]` 行数必须为 0；出现任何 `[DBPRIO]` 行 rc1。
  * on 臂：至少一条 scope=start 与 >=1 条 scope=periodic；每条行 14 token 字段齐全、
    非负整数、`conserved=1`（输入 `conserved=0`/缺字段/坏行/负值 rc2）；
    三条守恒：
      C1 priority_dispatched_total == high_dispatched_total + low_dispatched_total
      C2 priority_dispatched_total == completed_total + process_err_total
      C3 priority_enqueued_total == dispatched_total + aborted_total + queued_current + in_flight_current
    任一破 rc1；`priority_aborted_total==0`、`priority_writer_aborted_total==0`、
    `priority_process_err_total==0`、`priority_low_dispatched_total>0`（低队列不饿死），
    非 0/为 0 违规 rc1；
  * 窗口容量门：每条行 `priority_queued_current + priority_in_flight_current <= 1024`，
    `priority_queued_bytes_current <= 8*1024*1024`（8388608）；超限 rc1；
    **in-flight 字节上限 `not_verifiable_from_DBPRIO`**（`[DBPRIO]` 无 in-flight bytes 字段；
    `sched.rs::can_enqueue` 完整含 in-flight 字节门由离线 3-R6/代码容量门保证）；
  * 停栈前 pre_stop 候选 = 最后一条 scope=periodic 行：须 conserved=1 且
    `priority_queued_current=0`、`priority_queued_bytes_current=0`、`priority_in_flight_current=0`；
  * `scope=conn_close` 仅作为 shutdown_disclosure 记录/披露，不替代 pre_stop periodic。

退出码：0 = 通过；1 = 守恒/生命周期/收尾/容量/公平/abort/process_err 违规；
        2 = 输入缺失/无行/坏行/缺字段/负值/`conserved=0`（fail-closed）。
自测：python -I -B tools/analysis/parse_dbsrv_priority.py --selftest
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys

PRIORITY_FIELDS = [
    "priority_enqueued_total",
    "priority_high_dispatched_total",
    "priority_low_dispatched_total",
    "priority_dispatched_total",
    "priority_completed_total",
    "priority_process_err_total",
    "priority_aborted_total",
    "priority_writer_aborted_total",
    "priority_queued_current",
    "priority_queued_bytes_current",
    "priority_in_flight_current",
    "priority_queue_wait_ms_max",
]
MAX_FRAMES = 1024
MAX_BYTES = 8 * 1024 * 1024
SCOPES = {"start", "periodic", "conn_close"}
MARK = "[DBPRIO]"


def _int_field(body: str, key: str):
    m = re.search(r"(?<![A-Za-z0-9_])" + re.escape(key) + r"=(-?\d+)(?=\s|$)", body)
    return int(m.group(1)) if m else None


def parse_line(line: str):
    """返回 (parsed dict | None, error string | None)。"""
    idx = line.find(MARK)
    body = line[idx + len(MARK):]
    m = re.search(r"(?<![A-Za-z0-9_])scope=([A-Za-z0-9_]+)(?=\s|$)", body)
    if not m:
        return None, "missing scope"
    scope = m.group(1)
    if scope not in SCOPES:
        return None, "invalid scope: %s" % scope
    fields = {}
    missing = []
    for k in PRIORITY_FIELDS:
        v = _int_field(body, k)
        if v is None:
            missing.append(k)
        else:
            fields[k] = v
    cons = _int_field(body, "conserved")
    if cons is None:
        missing.append("conserved")
    if missing:
        return None, "missing/invalid fields: " + ",".join(missing)
    fields["conserved"] = cons
    return {"scope": scope, "fields": fields}, None


def conservation(f: dict) -> dict:
    c1_l = f["priority_dispatched_total"]
    c1_r = f["priority_high_dispatched_total"] + f["priority_low_dispatched_total"]
    c2_l = f["priority_dispatched_total"]
    c2_r = f["priority_completed_total"] + f["priority_process_err_total"]
    c3_l = f["priority_enqueued_total"]
    c3_terms = ["priority_dispatched_total", "priority_aborted_total",
                "priority_queued_current", "priority_in_flight_current"]
    c3_r = sum(f[k] for k in c3_terms)
    return {
        "C1_dispatched_eq_high_plus_low": {
            "left": c1_l, "right": c1_r, "ok": c1_l == c1_r},
        "C2_dispatched_eq_completed_plus_process_err": {
            "left": c2_l, "right": c2_r, "ok": c2_l == c2_r},
        "C3_enqueued_eq_dispatched_aborted_queued_inflight": {
            "left": c3_l, "right": c3_r,
            "terms": {k: f[k] for k in c3_terms}, "ok": c3_l == c3_r},
    }


def analyze(text: str, arm: str) -> tuple[dict, int]:
    if arm not in ("off", "on"):
        return {"tool": "parse_dbsrv_priority", "arm": arm, "ok": False,
                "error": "invalid arm", "rc": 2}, 2
    raw_lines = [ln for ln in text.splitlines() if MARK in ln]
    doc = {
        "tool": "parse_dbsrv_priority",
        "arm": arm,
        "input": {
            "raw_line_count": len(raw_lines),
            "sha256": hashlib.sha256(text.encode("utf-8", errors="replace")).hexdigest(),
        },
        "in_flight_bytes_gate": "not_verifiable_from_DBPRIO",
        "in_flight_bytes_note": (
            "sched.rs::can_enqueue full byte gate includes in_flight_bytes; [DBPRIO] has no "
            "priority_in_flight_bytes_current field, so window can verify queued_bytes<=8MiB only; "
            "full in-flight byte bound is covered by offline 3-R6/code capacity gate"),
        "lines": [],
        "errors": [],
        "violations": [],
    }
    if arm == "off":
        if raw_lines:
            doc["violations"].append("off_arm_has_dbpio_lines:%d" % len(raw_lines))
            doc["ok"] = False
            doc["rc"] = 1
            return doc, 1
        doc.update({"ok": True, "rc": 0})
        return doc, 0

    if not raw_lines:
        doc["errors"].append("no [DBPRIO] lines for arm=on")
        doc.update({"ok": False, "rc": 2})
        return doc, 2

    parsed_lines = []
    for lineno, line in enumerate(raw_lines, 1):
        rec, err = parse_line(line)
        if err:
            doc["errors"].append("line %d: %s" % (lineno, err))
            doc["lines"].append({"index": lineno, "raw": line[:300], "error": err})
            continue
        f = rec["fields"]
        neg = sorted(k for k, v in f.items() if v < 0)
        if neg:
            doc["errors"].append("line %d: negative fields: %s" % (lineno, ",".join(neg)))
            doc["lines"].append({"index": lineno, "scope": rec["scope"], "fields": f,
                                 "error": "negative fields"})
            continue
        if f["conserved"] != 1:
            doc["errors"].append("line %d: conserved=%d (expected 1)" % (lineno, f["conserved"]))
            doc["lines"].append({"index": lineno, "scope": rec["scope"], "fields": f,
                                 "error": "conserved!=1"})
            continue
        cons = conservation(f)
        parsed_lines.append({"index": lineno, "scope": rec["scope"], "fields": f,
                             "conservation": cons})
    if doc["errors"]:
        doc.update({"ok": False, "rc": 2})
        return doc, 2

    # all lines parsed cleanly
    violations = []
    scope_counts = {}
    peak_frames = 0
    peak_bytes = 0
    peak_wait = 0
    for rec in parsed_lines:
        scope = rec["scope"]
        scope_counts[scope] = scope_counts.get(scope, 0) + 1
        f = rec["fields"]
        for name, item in rec["conservation"].items():
            if not item["ok"]:
                violations.append("line %d: %s left=%s right=%s" % (
                    rec["index"], name, item["left"], item["right"]))
        for k in ("priority_aborted_total", "priority_writer_aborted_total",
                  "priority_process_err_total"):
            if f[k] != 0:
                violations.append("line %d: %s=%d != 0" % (rec["index"], k, f[k]))
        q_plus_if = f["priority_queued_current"] + f["priority_in_flight_current"]
        peak_frames = max(peak_frames, q_plus_if)
        peak_bytes = max(peak_bytes, f["priority_queued_bytes_current"])
        peak_wait = max(peak_wait, f["priority_queue_wait_ms_max"])
        if q_plus_if > MAX_FRAMES:
            violations.append("line %d: queued_current+in_flight_current=%d > %d" % (
                rec["index"], q_plus_if, MAX_FRAMES))
        if f["priority_queued_bytes_current"] > MAX_BYTES:
            violations.append("line %d: queued_bytes_current=%d > %d" % (
                rec["index"], f["priority_queued_bytes_current"], MAX_BYTES))

    if scope_counts.get("start", 0) < 1:
        violations.append("missing scope=start")
    if scope_counts.get("periodic", 0) < 1:
        violations.append("missing scope=periodic")
    last_periodic = None
    for rec in parsed_lines:
        if rec["scope"] == "periodic":
            last_periodic = rec
    pre_stop = None
    if last_periodic is not None:
        pf = last_periodic["fields"]
        pre_stop = {
            "line_index": last_periodic["index"],
            "scope": "periodic",
            "priority_queued_current": pf["priority_queued_current"],
            "priority_queued_bytes_current": pf["priority_queued_bytes_current"],
            "priority_in_flight_current": pf["priority_in_flight_current"],
            "priority_enqueued_total": pf["priority_enqueued_total"],
            "priority_dispatched_total": pf["priority_dispatched_total"],
            "priority_low_dispatched_total": pf["priority_low_dispatched_total"],
            "conserved": pf["conserved"],
        }
        for k in ("priority_queued_current", "priority_queued_bytes_current",
                  "priority_in_flight_current"):
            if pf[k] != 0:
                violations.append("pre_stop last periodic %s=%d != 0" % (k, pf[k]))

    last = parsed_lines[-1]
    if last["fields"]["priority_low_dispatched_total"] <= 0:
        violations.append("last line priority_low_dispatched_total==0 (low queue starvation)")
    doc.update({
        "lines": parsed_lines,
        "line_count": len(parsed_lines),
        "scopes": scope_counts,
        "last": {"index": last["index"], "scope": last["scope"], "fields": last["fields"]},
        "pre_stop_periodic": pre_stop,
        "peaks": {
            "queued_plus_in_flight_max": peak_frames,
            "queued_bytes_current_max": peak_bytes,
            "queue_wait_ms_max": peak_wait,
        },
        "limits": {"frames_queued_plus_in_flight": MAX_FRAMES,
                   "queued_bytes": MAX_BYTES,
                   "queued_bytes_formula": "8*1024*1024=8388608"},
        "violations": violations,
        "ok": not violations,
        "rc": 0 if not violations else 1,
    })
    return doc, doc["rc"]


def _line(scope="periodic", **over):
    f = {k: 0 for k in PRIORITY_FIELDS}
    f.update(over)
    if "priority_dispatched_total" not in over:
        f["priority_dispatched_total"] = (
            f["priority_high_dispatched_total"] + f["priority_low_dispatched_total"])
    if "priority_completed_total" not in over:
        f["priority_completed_total"] = (
            f["priority_dispatched_total"] - f["priority_process_err_total"])
    if "priority_enqueued_total" not in over:
        f["priority_enqueued_total"] = (
            f["priority_dispatched_total"] + f["priority_aborted_total"]
            + f["priority_queued_current"] + f["priority_in_flight_current"])
    tokens = " ".join("%s=%d" % (k, f[k]) for k in PRIORITY_FIELDS)
    return "12:00:00.000 [INF] [DBPRIO] scope=%s %s conserved=1" % (scope, tokens)


def _log(lines):
    return "noise line\n" + "\n".join(lines) + "\n"


def selftest() -> int:
    checks = []

    def chk(name, cond):
        checks.append((name, bool(cond)))

    start = _line("start")
    good_periodic = _line("periodic", priority_high_dispatched_total=4,
                          priority_low_dispatched_total=6,
                          priority_dispatched_total=10,
                          priority_completed_total=10)
    close = _line("conn_close", priority_high_dispatched_total=4,
                  priority_low_dispatched_total=6,
                  priority_dispatched_total=10,
                  priority_completed_total=10)
    good = _log([start, good_periodic, close])

    doc, rc = analyze(good, "on")
    chk("on good life-cycle start+periodic+conn_close rc=0",
        rc == 0 and doc["ok"] and doc["scopes"] == {"start": 1, "periodic": 1, "conn_close": 1})
    chk("in-flight bytes gate marked not_verifiable_from_DBPRIO",
        doc["in_flight_bytes_gate"] == "not_verifiable_from_DBPRIO")
    chk("pre_stop periodic fields recorded",
        doc["pre_stop_periodic"]["priority_queued_current"] == 0
        and doc["pre_stop_periodic"]["priority_in_flight_current"] == 0)

    doc, rc = analyze("no dbprio\n", "off")
    chk("off zero [DBPRIO] lines rc=0", rc == 0 and doc["ok"])
    doc, rc = analyze(_log([start]), "off")
    chk("off arm with [DBPRIO] line rc=1", rc == 1 and doc["violations"])

    # input bad -> rc2
    doc, rc = analyze("no [DBPRIO] here\n", "on")
    chk("on empty log rc=2", rc == 2)
    doc, rc = analyze(good.replace("conserved=1", "conserved=0"), "on")
    chk("conserved=0 rc=2", rc == 2 and doc["errors"])
    doc, rc = analyze(good.replace(" priority_queue_wait_ms_max=0", ""), "on")
    chk("missing field rc=2", rc == 2 and any("missing" in e for e in doc["errors"]))
    doc, rc = analyze(good.replace("priority_completed_total=10", "priority_completed_total=x"), "on")
    chk("non-integer/bad line rc=2", rc == 2)
    doc, rc = analyze(good.replace("priority_queue_wait_ms_max=0", "priority_queue_wait_ms_max=-1"), "on")
    chk("negative field rc=2", rc == 2)

    # three conservation breaks -> rc1 (conserved=1 field still 1)
    for label, old, new in (
        ("C1", "priority_high_dispatched_total=4", "priority_high_dispatched_total=5"),
        ("C2", "priority_completed_total=10", "priority_completed_total=9"),
        ("C3", "priority_enqueued_total=10", "priority_enqueued_total=11"),
    ):
        doc, rc = analyze(good.replace(old, new), "on")
        chk("%s conservation break rc=1" % label,
            rc == 1 and any(label in v for v in doc["violations"]))

    # abort / writer_abort / process_err / low==0
    ab = _line("periodic", priority_high_dispatched_total=4, priority_low_dispatched_total=6,
               priority_dispatched_total=10, priority_completed_total=10,
               priority_aborted_total=1, priority_enqueued_total=11)
    doc, rc = analyze(_log([start, ab]), "on")
    chk("priority_aborted_total>0 rc=1", rc == 1 and any("priority_aborted_total" in v for v in doc["violations"]))
    wb = _line("periodic", priority_high_dispatched_total=4, priority_low_dispatched_total=6,
               priority_dispatched_total=10, priority_completed_total=10,
               priority_writer_aborted_total=1)
    doc, rc = analyze(_log([start, wb]), "on")
    chk("priority_writer_aborted_total>0 rc=1",
        rc == 1 and any("priority_writer_aborted_total" in v for v in doc["violations"]))
    pe = _line("periodic", priority_high_dispatched_total=4, priority_low_dispatched_total=6,
               priority_dispatched_total=10, priority_completed_total=9,
               priority_process_err_total=1)
    doc, rc = analyze(_log([start, pe]), "on")
    chk("priority_process_err_total>0 rc=1",
        rc == 1 and any("priority_process_err_total" in v for v in doc["violations"]))
    low0 = _line("periodic", priority_high_dispatched_total=10, priority_low_dispatched_total=0,
                 priority_dispatched_total=10, priority_completed_total=10)
    doc, rc = analyze(_log([start, low0]), "on")
    chk("priority_low_dispatched_total==0 rc=1",
        rc == 1 and any("priority_low_dispatched_total" in v for v in doc["violations"]))

    # capacity windows
    q = _line("periodic", priority_high_dispatched_total=4, priority_low_dispatched_total=6,
              priority_dispatched_total=10, priority_completed_total=10,
              priority_queued_current=1000, priority_in_flight_current=25,
              priority_enqueued_total=1035)
    doc, rc = analyze(_log([start, q]), "on")
    chk("queued_current+in_flight_current>1024 rc=1",
        rc == 1 and any("queued_current+in_flight_current" in v for v in doc["violations"]))
    qb = _line("periodic", priority_high_dispatched_total=4, priority_low_dispatched_total=6,
               priority_dispatched_total=10, priority_completed_total=10,
               priority_queued_current=1, priority_queued_bytes_current=8388609,
               priority_enqueued_total=11)
    doc, rc = analyze(_log([start, qb]), "on")
    chk("queued_bytes_current>8388608 rc=1",
        rc == 1 and any("queued_bytes_current" in v for v in doc["violations"]))
    qok = _line("periodic", priority_high_dispatched_total=4, priority_low_dispatched_total=6,
                priority_dispatched_total=10, priority_completed_total=10,
                priority_queued_current=1024, priority_enqueued_total=1034)
    # last periodic queue !=0 also rc1; first check capacity peak allows 1024 with intermediate line
    stream_ok = _log([start, qok, good_periodic])
    doc, rc = analyze(stream_ok, "on")
    chk("intermediate queued+in_flight==1024 boundary allowed; last periodic zero rc=0",
        rc == 0 and doc["peaks"]["queued_plus_in_flight_max"] == 1024)

    doc, rc = analyze(_log([start, qok]), "on")
    chk("last periodic queued/in_flight nonzero rc=1",
        rc == 1 and any("pre_stop last periodic" in v for v in doc["violations"]))

    doc, rc = analyze(_log([good_periodic, close]), "on")
    chk("missing scope=start rc=1", rc == 1 and any("missing scope=start" in v for v in doc["violations"]))
    doc, rc = analyze(_log([start, close]), "on")
    chk("missing scope=periodic rc=1", rc == 1 and any("missing scope=periodic" in v for v in doc["violations"]))

    for name, ok in checks:
        print(("PASS " if ok else "FAIL ") + name)
    n = sum(1 for _, ok in checks if ok)
    all_ok = n == len(checks)
    print("parse_dbsrv_priority selftest: " + ("GREEN %d/%d" % (n, len(checks)) if all_ok else "RED"))
    return 0 if all_ok else 1


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="parse [DBPRIO] lines (read-only)")
    ap.add_argument("--log")
    ap.add_argument("--arm", choices=["off", "on"])
    ap.add_argument("--json")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv)
    if args.selftest:
        return selftest()
    if not args.log or not args.arm:
        ap.print_usage(sys.stderr)
        return 2
    try:
        with open(args.log, encoding="utf-8", errors="replace") as fh:
            text = fh.read()
    except OSError as ex:
        doc = {"tool": "parse_dbsrv_priority", "arm": args.arm, "ok": False,
               "error": "read failed: %s" % ex, "rc": 2}
        if args.json:
            _write_json(args.json, doc)
        print("parse_dbsrv_priority: " + doc["error"], file=sys.stderr)
        return 2
    doc, rc = analyze(text, args.arm)
    doc["input"]["log"] = args.log
    if args.json:
        _write_json(args.json, doc)
    if rc == 2:
        for e in doc.get("errors", []):
            print("ERROR " + e, file=sys.stderr)
        print("parse_dbsrv_priority: INPUT_ERROR rc=2")
        return 2
    for v in doc.get("violations", []):
        print("VIOLATION " + v)
    print("parse_dbsrv_priority: %s rc=%d" % ("PASS" if rc == 0 else "FAIL", rc))
    return rc


def _write_json(path: str, doc: dict) -> None:
    with open(path, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(doc, fh, ensure_ascii=False, indent=2)
        fh.write("\n")


if __name__ == "__main__":
    raise SystemExit(main())
