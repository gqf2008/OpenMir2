#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""parse_dbmutil — DBSrv 阶段 4（T-346）`[DBMULTI]` 只读解析/机判。

命名说明：`parse_dbmutil.py` 对应日志前缀 `[DBMULTI]`（阶段 4 Q15 可选观测；
`MIR2_DB_MULTI_STATS=1` 且 on N>=2 时每 5s 一条 `scope=periodic`；off/N=1 零输出）。

行格式（`mir2-rs/bins/game-svr/src/telemetry.rs::multiconn_schema_fragment`）：
  `[DBMULTI] scope=periodic` + 55 个阶段 4 尾部字段（与 ENTRY_TELEMETRY on N>=2 相同；
  该行**无独立 `conserved` 字段**，按同守恒式机判；无 `db_write_pending` 字段；全局
  `db_write_pending == Σ db_pending_link` 与 `reply_in_flight` 等由
  `parse_multiconn_ab_metrics.py` 对 ENTRY_TELEMETRY 全行扫描核对）。

机判：
  * `--arm off`：`[DBMULTI]` 行数必须为 0；出现任意行 rc1。
  * `--arm on`：至少 1 行；每行 55 字段齐全、非负整数、`scope=periodic`（缺字段/坏行/
    错型/负值 rc2；非 periodic scope/间隔异常 rc1）；至少 1 条间隔 >=4.0s（5s 节流约
    束，过密 rc1；相邻行时间戳来自日志 HH:MM:SS.fff 前缀，缺时间戳时只记录不判间隔）。
  * 不变量（任一破 rc1）：
      G1 chr_gate_entered_total == Σ chr_gate_released_{reply,send_fail,give_up,
         queue_drop,abandon,link_reset,timeout} + chr_gate_inflight_current
      G2 未用 link（i >= multiconn_links_configured）的
         multiconn_link_write_errors_total_i / discarded_frames_total_i /
         reconnects_total_i / db_pending_link_i 必须为 0（M4 unused-link 同口径）
      G3 2 <= multiconn_links_configured <= 8 且 0 <= multiconn_links_connected_current
         <= multiconn_links_configured
退出码：0 = 通过；1 = 不变量/scope/间隔/off 出现行违规；2 = 输入缺失/无行/坏行/缺字段/负值。
自测：python -I -B tools/analysis/parse_dbmutil.py --selftest
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys

MULTICONN_FIELDS = (
    ["multiconn_links_configured", "multiconn_links_connected_current"]
    + ["multiconn_link_write_errors_total_%d" % i for i in range(8)]
    + ["multiconn_link_discarded_frames_total_%d" % i for i in range(8)]
    + ["multiconn_link_reconnects_total_%d" % i for i in range(8)]
    + [
        "multiconn_link_reset_abandoned_total",
        "multiconn_link_reset_removed_loads_total",
        "multiconn_link_reset_retired_kicked_total",
        "multiconn_link_reset_swept_load_replies_total",
        "multiconn_link_reset_removed_opens_total",
        "multiconn_link_reset_kicked_opens_total",
        "multiconn_empty_key_routed_total",
        "multiconn_load_requeued_busy_total",
    ]
    + ["db_pending_link_%d" % i for i in range(8)]
    + [
        "chr_gate_entered_total",
        "chr_gate_released_reply_total",
        "chr_gate_released_send_fail_total",
        "chr_gate_released_give_up_total",
        "chr_gate_released_queue_drop_total",
        "chr_gate_released_abandon_total",
        "chr_gate_released_link_reset_total",
        "chr_gate_released_timeout_total",
        "chr_gate_inflight_current",
        "chr_gate_waiting_current",
        "chr_gate_save_coalesced_total",
        "chr_gate_save_superseded_total",
        "chr_gate_wait_discarded_on_link_reset_total",
    ]
)
MARK = "[DBMULTI]"
TS_RE = re.compile(r"^(\d{1,2}):(\d{2}):(\d{2})(?:\.(\d{1,6}))?")


def parse_ts(line: str):
    m = TS_RE.match(line)
    if not m:
        return None
    hh, mm, ss, frac = m.groups()
    return int(hh) * 3600 + int(mm) * 60 + int(ss) + int((frac or "0").ljust(6, "0")[:6]) / 1e6


def parse_line(line: str):
    body = line.split(MARK, 1)[1]
    m = re.search(r"(?<![A-Za-z0-9_])scope=([A-Za-z0-9_]+)(?=\s|$)", body)
    if not m:
        return None, "missing scope"
    scope = m.group(1)
    fields = {}
    missing = []
    for k in MULTICONN_FIELDS:
        mm = re.search(r"(?<![A-Za-z0-9_])" + re.escape(k) + r"=(-?\d+)(?=\s|$)", body)
        if mm is None:
            missing.append(k)
        else:
            fields[k] = int(mm.group(1))
    if missing:
        return None, "missing/invalid fields: " + ",".join(missing)
    return {"scope": scope, "fields": fields}, None


def conservation(f: dict) -> dict:
    released_keys = [
        "chr_gate_released_reply_total", "chr_gate_released_send_fail_total",
        "chr_gate_released_give_up_total", "chr_gate_released_queue_drop_total",
        "chr_gate_released_abandon_total", "chr_gate_released_link_reset_total",
        "chr_gate_released_timeout_total",
    ]
    g1_l = f["chr_gate_entered_total"]
    g1_r = sum(f[k] for k in released_keys) + f["chr_gate_inflight_current"]
    n = f["multiconn_links_configured"]
    unused_nonzero = {}
    if 0 <= n <= 8:
        for i in range(n, 8):
            for k in ("multiconn_link_write_errors_total_%d" % i,
                      "multiconn_link_discarded_frames_total_%d" % i,
                      "multiconn_link_reconnects_total_%d" % i,
                      "db_pending_link_%d" % i):
                if f[k] != 0:
                    unused_nonzero[k] = f[k]
    g2_ok = (0 <= n <= 8) and not unused_nonzero
    g3_ok = (2 <= n <= 8) and (f["multiconn_links_connected_current"] <= n)
    return {
        "G1_chr_gate_entered_eq_released_plus_inflight": {
            "left": g1_l, "right": g1_r, "ok": g1_l == g1_r,
            "terms": {k: f[k] for k in released_keys + ["chr_gate_inflight_current"]}},
        "G2_unused_link_fields_zero": {
            "configured": n, "unused_nonzero": unused_nonzero, "ok": g2_ok},
        "G3_configured_2_8_and_connected_le_configured": {
            "configured": n, "connected": f["multiconn_links_connected_current"], "ok": g3_ok},
    }


def analyze(text: str, arm: str) -> tuple[dict, int]:
    if arm not in ("off", "on"):
        return {"tool": "parse_dbmutil", "arm": arm, "ok": False, "error": "invalid arm", "rc": 2}, 2
    raw_lines = text.splitlines()
    marked = [(i + 1, ln) for i, ln in enumerate(raw_lines) if MARK in ln]
    doc = {
        "tool": "parse_dbmutil",
        "arm": arm,
        "prefix": "[DBMULTI]",
        "input": {"marked_line_count": len(marked),
                  "sha256": hashlib.sha256(text.encode("utf-8", errors="replace")).hexdigest()},
        "schema_fields": len(MULTICONN_FIELDS),
        "note": ("[DBMULTI] has no conserved field and no db_write_pending field; "
                 "same-schema conservation here = G1 chr_gate + G2 unused-link + G3 M1; "
                 "db_write_pending==Σ db_pending_link checked on ENTRY_TELEMETRY by "
                 "parse_multiconn_ab_metrics.py"),
        "lines": [], "errors": [], "violations": [],
    }
    if arm == "off":
        if marked:
            doc["violations"].append("off_arm_has_dbmutil_lines:%d" % len(marked))
            doc.update({"ok": False, "rc": 1})
            return doc, 1
        doc.update({"ok": True, "rc": 0})
        return doc, 0
    if not marked:
        doc["errors"].append("no [DBMULTI] lines for arm=on")
        doc.update({"ok": False, "rc": 2})
        return doc, 2

    parsed = []
    for lineno, line in marked:
        rec, err = parse_line(line)
        if err:
            doc["errors"].append("line %d: %s" % (lineno, err))
            doc["lines"].append({"line": lineno, "raw": line[:300], "error": err})
            continue
        f = rec["fields"]
        neg = sorted(k for k, v in f.items() if v < 0)
        if neg:
            doc["errors"].append("line %d: negative fields: %s" % (lineno, ",".join(neg)))
            continue
        parsed.append({"line": lineno, "ts": parse_ts(line), "scope": rec["scope"],
                       "fields": f, "conservation": conservation(f)})
    if doc["errors"]:
        doc.update({"ok": False, "rc": 2})
        return doc, 2

    violations = []
    for rec in parsed:
        if rec["scope"] != "periodic":
            violations.append("line %d: scope=%s != periodic" % (rec["line"], rec["scope"]))
        for name, item in rec["conservation"].items():
            if not item["ok"]:
                violations.append("line %d: %s broken %s" % (rec["line"], name, item))
    intervals = []
    for a, b in zip(parsed, parsed[1:]):
        if a["ts"] is not None and b["ts"] is not None:
            d = b["ts"] - a["ts"]
            if d < 0:
                d += 86400.0
            intervals.append(round(d, 6))
            if d < 4.0:
                violations.append("interval_between_line_%d_and_%d=%.3fs < 4.0s" % (
                    a["line"], b["line"], d))
    doc.update({
        "lines": parsed,
        "line_count": len(parsed),
        "intervals_s": intervals,
        "min_interval_s": min(intervals) if intervals else None,
        "violations": violations,
        "ok": not violations,
        "rc": 0 if not violations else 1,
    })
    return doc, doc["rc"]


def _line(scope="periodic", ts="12:00:00.000", **over):
    f = {k: 0 for k in MULTICONN_FIELDS}
    f["multiconn_links_configured"] = 2
    f["multiconn_links_connected_current"] = 2
    f.update(over)
    tokens = " ".join("%s=%d" % (k, f[k]) for k in MULTICONN_FIELDS)
    return "%s [INF] [DBMULTI] scope=%s %s" % (ts, scope, tokens)


def selftest() -> int:
    checks = []

    def chk(name, cond):
        checks.append((name, bool(cond)))

    l1 = _line(ts="12:00:00.000")
    l2 = _line(ts="12:00:05.000")
    good = l1 + "\n" + l2 + "\n"
    doc, rc = analyze(good, "on")
    chk("on good periodic lines rc=0", rc == 0 and doc["ok"] and doc["line_count"] == 2)
    chk("interval ~5s recorded", doc["min_interval_s"] == 5.0)
    doc, rc = analyze("nothing\n", "off")
    chk("off zero lines rc=0", rc == 0 and doc["ok"])
    doc, rc = analyze(l1 + "\n", "off")
    chk("off arm with [DBMULTI] line rc=1", rc == 1 and doc["violations"])
    doc, rc = analyze("nothing\n", "on")
    chk("on no lines rc=2", rc == 2)

    doc, rc = analyze(l1.replace(" chr_gate_entered_total=0", "") + "\n" + l2 + "\n", "on")
    chk("missing field rc=2", rc == 2 and doc["errors"])
    doc, rc = analyze(l1.replace("chr_gate_entered_total=0", "chr_gate_entered_total=x") + "\n", "on")
    chk("bad/non-integer line rc=2", rc == 2)
    doc, rc = analyze(l1.replace("chr_gate_entered_total=0", "chr_gate_entered_total=-1") + "\n", "on")
    chk("negative field rc=2", rc == 2)

    g1 = _line(chr_gate_entered_total=5, chr_gate_released_reply_total=2,
               chr_gate_inflight_current=1)
    doc, rc = analyze(g1 + "\n" + _line(ts="12:00:05.000") + "\n", "on")
    chk("G1 chr_gate conservation break rc=1",
        rc == 1 and any("G1" in v for v in doc["violations"]))
    g2 = _line(multiconn_link_write_errors_total_2=1)
    doc, rc = analyze(g2 + "\n" + _line(ts="12:00:05.000") + "\n", "on")
    chk("G2 unused link field nonzero rc=1",
        rc == 1 and any("G2" in v for v in doc["violations"]))
    g3 = _line(multiconn_links_configured=1, multiconn_links_connected_current=1)
    doc, rc = analyze(g3 + "\n" + _line(ts="12:00:05.000") + "\n", "on")
    chk("G3 configured outside 2..8 rc=1",
        rc == 1 and any("G3" in v for v in doc["violations"]))
    g3b = _line(multiconn_links_configured=2, multiconn_links_connected_current=3)
    doc, rc = analyze(g3b + "\n" + _line(ts="12:00:05.000") + "\n", "on")
    chk("G3 connected>configured rc=1",
        rc == 1 and any("G3" in v for v in doc["violations"]))
    nonp = _line(scope="start")
    doc, rc = analyze(nonp + "\n" + _line(ts="12:00:05.000") + "\n", "on")
    chk("non-periodic scope rc=1", rc == 1 and any("scope=" in v for v in doc["violations"]))
    dense = _line(ts="12:00:00.000") + "\n" + _line(ts="12:00:02.000") + "\n"
    doc, rc = analyze(dense, "on")
    chk("interval <4s rc=1", rc == 1 and any("interval_" in v for v in doc["violations"]))

    for name, ok in checks:
        print(("PASS " if ok else "FAIL ") + name)
    n = sum(1 for _, ok in checks if ok)
    all_ok = n == len(checks)
    print("parse_dbmutil selftest: " + ("GREEN %d/%d" % (n, len(checks)) if all_ok else "RED"))
    return 0 if all_ok else 1


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="parse [DBMULTI] lines (read-only)")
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
        doc = {"tool": "parse_dbmutil", "arm": args.arm, "ok": False,
               "error": "read failed: %s" % ex, "rc": 2}
        if args.json:
            _write_json(args.json, doc)
        print("parse_dbmutil: " + doc["error"], file=sys.stderr)
        return 2
    doc, rc = analyze(text, args.arm)
    doc["input"]["log"] = args.log
    if args.json:
        _write_json(args.json, doc)
    if rc == 2:
        for e in doc.get("errors", []):
            print("ERROR " + e, file=sys.stderr)
        print("parse_dbmutil: INPUT_ERROR rc=2")
        return 2
    for v in doc.get("violations", []):
        print("VIOLATION " + v)
    print("parse_dbmutil: %s rc=%d" % ("PASS" if rc == 0 else "FAIL", rc))
    return rc


def _write_json(path: str, doc: dict) -> None:
    with open(path, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(doc, fh, ensure_ascii=False, indent=2)
        fh.write("\n")


if __name__ == "__main__":
    raise SystemExit(main())
