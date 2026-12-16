#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""parse_save_pacing — DB 阶段 2（T-344 `MIR2_SAVE_PACING`）`ENTRY_TELEMETRY` 只读机判。

输入：`--line-file <path>` 内的 `ENTRY_TELEMETRY` 行（取文件中最后一条；窗口侧应传入
停栈前提取的 `pre_stop_final.txt`）；`--mode on|off` 指定本臂模式；`--json` 可选输出。

判据（`dbsrv-stage2-ab-run-draft-20261216.md` r3 §1.1/§4.5 与 `parse_entry_telemetry.py`：
`ENTRY_TELEMETRY` 当前不含 `pacing_*` / `reply_in_flight` / `db_write_pending` 的校验）：
  C1 enqueued_total == new_total + coalesced_total
  C2 new_total == pending_current + sends_total + bypass_sends_total + superseded_total
                  + discarded_no_db_total + deferred_to_waiting_total
  C3 send_fail_total <= sends_total + bypass_sends_total
  收尾：pacing_pending_current/bytes/tokens == 0，reply_in_flight == 0，db_write_pending == 0
  延迟：pacing_dispatch_delay_ms_max < 30000，pacing_warn_30s_total == 0
  阶段 2 单独窗：pacing_deferred_to_waiting_total == 0（非 0 须停窗解释/判装置异常）
  off 臂：全部 `pacing_*` 字段恒为 0，且收尾字段为 0
  on 臂：C1/C2/C3 + 收尾 + 延迟 + deferred==0
  所有字段必须为非负整数；不读取/不要求 `save_outstanding`（该字段不存在）。

退出码：0 = 全部通过；1 = 守恒/收尾/延迟/字段值违规；2 = 输入缺失/无行/缺字段/坏值（fail-closed）。
自测：python -I -B tools/botload/parse_save_pacing.py --selftest
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys

PACING_FIELDS = [
    "pacing_enqueued_total",
    "pacing_new_total",
    "pacing_coalesced_total",
    "pacing_sends_total",
    "pacing_bypass_sends_total",
    "pacing_send_fail_total",
    "pacing_disconnected_total",
    "pacing_discarded_no_db_total",
    "pacing_superseded_total",
    "pacing_deferred_to_waiting_total",
    "pacing_shutdown_drained_total",
    "pacing_pending_current",
    "pacing_pending_bytes_current",
    "pacing_pending_tokens_current",
    "pacing_dispatch_delay_ms_max",
    "pacing_warn_30s_total",
]
EXTRA_FIELDS = ["reply_in_flight", "db_write_pending"]
REQUIRED = PACING_FIELDS + EXTRA_FIELDS
TELEMETRY_MARK = "ENTRY_TELEMETRY "


def _find_int(line: str, key: str):
    m = re.search(
        r"(?<![A-Za-z0-9_])" + re.escape(key) + r"=(-?\d+)(?=\s|$|,)",
        line,
    )
    return int(m.group(1)) if m else None


def parse_fields(line: str) -> tuple[dict, list]:
    """提取必需字段；返回 (fields, missing)。值非整数视为缺失（由调用端判 rc=2）。"""
    out = {}
    missing = []
    for key in REQUIRED:
        val = _find_int(line, key)
        if val is None:
            missing.append(key)
        else:
            out[key] = val
    return out, missing


def _conservation(f: dict) -> dict:
    c1_left = f["pacing_enqueued_total"]
    c1_right = f["pacing_new_total"] + f["pacing_coalesced_total"]
    c2_left = f["pacing_new_total"]
    c2_terms = [
        "pacing_pending_current",
        "pacing_sends_total",
        "pacing_bypass_sends_total",
        "pacing_superseded_total",
        "pacing_discarded_no_db_total",
        "pacing_deferred_to_waiting_total",
    ]
    c2_right = sum(f[k] for k in c2_terms)
    c3_left = f["pacing_send_fail_total"]
    c3_right = f["pacing_sends_total"] + f["pacing_bypass_sends_total"]
    return {
        "C1_enqueued_eq_new_plus_coalesced": {
            "expr": "pacing_enqueued_total == pacing_new_total + pacing_coalesced_total",
            "left": c1_left,
            "right": c1_right,
            "ok": c1_left == c1_right,
        },
        "C2_new_eq_pending_plus_terminal_buckets": {
            "expr": (
                "pacing_new_total == pacing_pending_current + pacing_sends_total + "
                "pacing_bypass_sends_total + pacing_superseded_total + "
                "pacing_discarded_no_db_total + pacing_deferred_to_waiting_total"
            ),
            "left": c2_left,
            "right": c2_right,
            "terms": {k: f[k] for k in c2_terms},
            "ok": c2_left == c2_right,
        },
        "C3_send_fail_le_send_attempts": {
            "expr": "pacing_send_fail_total <= pacing_sends_total + pacing_bypass_sends_total",
            "left": c3_left,
            "right": c3_right,
            "ok": c3_left <= c3_right,
        },
    }


def analyze(line_text: str, mode: str) -> tuple[dict, int]:
    """分析一段文本（取最后一条 ENTRY_TELEMETRY 行）。返回 (doc, rc)。"""
    if mode not in ("on", "off"):
        return {"ok": False, "error": "invalid mode: %s" % mode, "rc": 2}, 2
    candidates = [ln for ln in line_text.splitlines() if TELEMETRY_MARK in ln]
    if not candidates:
        return {
            "tool": "parse_save_pacing",
            "mode": mode,
            "ok": False,
            "error": "no ENTRY_TELEMETRY line",
            "rc": 2,
        }, 2
    raw_line = candidates[-1].rstrip("\r\n")
    line_sha = hashlib.sha256(raw_line.encode("utf-8")).hexdigest()
    fields, missing = parse_fields(raw_line)
    doc = {
        "tool": "parse_save_pacing",
        "mode": mode,
        "input": {
            "line_sha256": line_sha,
            "line_len": len(raw_line),
            "line_count": len(candidates),
            "raw_line": raw_line,
        },
        "fields": fields,
    }
    if missing:
        doc.update(
            {
                "ok": False,
                "missing": missing,
                "error": "missing fields: " + ",".join(missing),
                "rc": 2,
            }
        )
        return doc, 2

    violations = []
    negative = sorted(k for k, v in fields.items() if v < 0)
    if negative:
        violations.append("negative_fields:" + ",".join(negative))

    cons = _conservation(fields)
    doc["conservation"] = cons
    for name, item in cons.items():
        if not item["ok"]:
            violations.append(name)

    tail_checks = {
        "pacing_pending_current_zero": fields["pacing_pending_current"] == 0,
        "pacing_pending_bytes_current_zero": fields["pacing_pending_bytes_current"] == 0,
        "pacing_pending_tokens_current_zero": fields["pacing_pending_tokens_current"] == 0,
        "reply_in_flight_zero": fields["reply_in_flight"] == 0,
        "db_write_pending_zero": fields["db_write_pending"] == 0,
    }
    doc["tail"] = tail_checks
    for name, ok in tail_checks.items():
        if not ok:
            violations.append(name)

    delay = {
        "pacing_dispatch_delay_ms_max_lt_30000": fields["pacing_dispatch_delay_ms_max"] < 30000,
        "pacing_warn_30s_total_zero": fields["pacing_warn_30s_total"] == 0,
    }
    doc["delay"] = delay
    for name, ok in delay.items():
        if not ok:
            violations.append(name)

    deferred_ok = fields["pacing_deferred_to_waiting_total"] == 0
    doc["stage2_deferred_to_waiting_zero"] = {
        "expr": "pacing_deferred_to_waiting_total == 0（阶段 2 单独窗；非 0 停窗解释）",
        "value": fields["pacing_deferred_to_waiting_total"],
        "ok": deferred_ok,
    }
    if not deferred_ok:
        violations.append("pacing_deferred_to_waiting_total_nonzero")

    error_checks = {
        "pacing_send_fail_total_zero": fields["pacing_send_fail_total"] == 0,
        "pacing_discarded_no_db_total_zero": fields["pacing_discarded_no_db_total"] == 0,
    }
    doc["error_count_gates"] = error_checks
    for name, ok in error_checks.items():
        if not ok:
            violations.append(name + "_violated")

    if mode == "off":
        nonzero = {k: fields[k] for k in PACING_FIELDS if fields[k] != 0}
        off_ok = not nonzero
        doc["mode_off_zero"] = {
            "expr": "off 臂全部 pacing_* == 0",
            "nonzero": nonzero,
            "ok": off_ok,
        }
        if not off_ok:
            violations.append("off_mode_pacing_nonzero:" + ",".join(sorted(nonzero)))

    doc["violations"] = violations
    doc["ok"] = not violations
    doc["rc"] = 0 if doc["ok"] else 1
    return doc, doc["rc"]


def _make_line(overrides: dict) -> str:
    base = {
        "pacing_enqueued_total": 2000,
        "pacing_new_total": 2000,
        "pacing_coalesced_total": 0,
        "pacing_sends_total": 2000,
        "pacing_bypass_sends_total": 0,
        "pacing_send_fail_total": 0,
        "pacing_disconnected_total": 0,
        "pacing_discarded_no_db_total": 0,
        "pacing_superseded_total": 0,
        "pacing_deferred_to_waiting_total": 0,
        "pacing_shutdown_drained_total": 0,
        "pacing_pending_current": 0,
        "pacing_pending_bytes_current": 0,
        "pacing_pending_tokens_current": 0,
        "pacing_dispatch_delay_ms_max": 123,
        "pacing_warn_30s_total": 0,
        "reply_in_flight": 0,
        "db_write_pending": 0,
    }
    base.update(overrides)
    kv = " ".join("%s=%d" % (k, base[k]) for k in REQUIRED)
    return "2026-12-16 12:00:00.000 [INF] ENTRY_TELEMETRY svc=game-svr enter_ok=2000 " + kv


def selftest() -> int:
    checks = []

    def chk(name, cond):
        checks.append((name, bool(cond)))

    good = _make_line({})
    doc, rc = analyze(good, "on")
    chk("on good rc=0 + all conservation ok",
        rc == 0 and doc["ok"] and all(v["ok"] for v in doc["conservation"].values()))
    chk("line sha256 recorded",
        len(doc["input"]["line_sha256"]) == 64)

    # 守恒式合法组合（合并/覆盖/丢弃/直发）且收尾 0
    mix = _make_line({
        "pacing_enqueued_total": 1000,
        "pacing_new_total": 800,
        "pacing_coalesced_total": 200,
        "pacing_sends_total": 600,
        "pacing_bypass_sends_total": 100,
        "pacing_superseded_total": 100,
        "pacing_discarded_no_db_total": 0,
    })
    doc, rc = analyze(mix, "on")
    chk("on mixed buckets conservation rc=0", rc == 0 and doc["ok"])

    doc, rc = analyze(_make_line({"pacing_enqueued_total": 1999}), "on")
    chk("C1 broken rc=1", rc == 1 and not doc["conservation"]["C1_enqueued_eq_new_plus_coalesced"]["ok"])
    doc, rc = analyze(_make_line({"pacing_sends_total": 1999}), "on")
    chk("C2 broken rc=1", rc == 1 and not doc["conservation"]["C2_new_eq_pending_plus_terminal_buckets"]["ok"])
    doc, rc = analyze(_make_line({"pacing_send_fail_total": 1, "pacing_sends_total": 0,
                                  "pacing_bypass_sends_total": 0, "pacing_new_total": 2000}), "on")
    chk("C3 broken rc=1", rc == 1 and not doc["conservation"]["C3_send_fail_le_send_attempts"]["ok"])

    for field in ("pacing_pending_current", "pacing_pending_bytes_current",
                  "pacing_pending_tokens_current"):
        # 同步 C2 让守恒成立，确保红因是收尾非 0（pending_current 参与 C2）
        if field == "pacing_pending_current":
            line = _make_line({field: 5, "pacing_sends_total": 1995})
        else:
            line = _make_line({field: 5})
        doc, rc = analyze(line, "on")
        if field == "pacing_pending_current":
            ok = (rc == 1 and not doc["tail"]["pacing_pending_current_zero"]
                  and all(v["ok"] for v in doc["conservation"].values()))
        else:
            ok = rc == 1 and not doc["tail"][field + "_zero"]
        chk("%s nonzero rc=1" % field, ok)

    for field in ("reply_in_flight", "db_write_pending"):
        doc, rc = analyze(_make_line({field: 1}), "on")
        chk("%s nonzero rc=1" % field, rc == 1 and not doc["tail"][field + "_zero"])

    doc, rc = analyze(_make_line({"pacing_warn_30s_total": 1}), "on")
    chk("warn_30s_total>0 rc=1", rc == 1 and not doc["delay"]["pacing_warn_30s_total_zero"])
    doc, rc = analyze(_make_line({"pacing_dispatch_delay_ms_max": 30000}), "on")
    chk("delay_ms_max>=30000 rc=1",
        rc == 1 and not doc["delay"]["pacing_dispatch_delay_ms_max_lt_30000"])
    doc, rc = analyze(_make_line({"pacing_dispatch_delay_ms_max": 29999}), "on")
    chk("delay_ms_max=29999 rc=0", rc == 0)

    deferred = _make_line({
        "pacing_enqueued_total": 2000,
        "pacing_new_total": 2000,
        "pacing_sends_total": 1999,
        "pacing_deferred_to_waiting_total": 1,
    })
    doc, rc = analyze(deferred, "on")
    chk("deferred_to_waiting nonzero rc=1",
        rc == 1 and not doc["stage2_deferred_to_waiting_zero"]["ok"])

    sf = _make_line({"pacing_send_fail_total": 1})
    doc, rc = analyze(sf, "on")
    chk("send_fail_total=1 rc=1 (error gate; C3 still holds)",
        rc == 1 and doc["conservation"]["C3_send_fail_le_send_attempts"]["ok"]
        and not doc["error_count_gates"]["pacing_send_fail_total_zero"])
    nd = _make_line({
        "pacing_sends_total": 1999,
        "pacing_discarded_no_db_total": 1,
    })
    doc, rc = analyze(nd, "on")
    chk("discarded_no_db_total=1 rc=1 (error gate; C2 still holds)",
        rc == 1 and doc["conservation"]["C2_new_eq_pending_plus_terminal_buckets"]["ok"]
        and not doc["error_count_gates"]["pacing_discarded_no_db_total_zero"])

    off_good = _make_line({
        "pacing_sends_total": 0,
        "pacing_enqueued_total": 0,
        "pacing_new_total": 0,
        "pacing_dispatch_delay_ms_max": 0,
    })
    doc, rc = analyze(off_good, "off")
    chk("off all-zero pacing rc=0", rc == 0 and doc["mode_off_zero"]["ok"])
    off_bad = _make_line({
        "pacing_enqueued_total": 1,
        "pacing_new_total": 1,
        "pacing_sends_total": 1,
    })
    doc, rc = analyze(off_bad, "off")
    chk("off nonzero pacing rc=1", rc == 1 and not doc["mode_off_zero"]["ok"])

    missing = good.replace(" pacing_send_fail_total=0", "")
    doc, rc = analyze(missing, "on")
    chk("missing field rc=2 names it",
        rc == 2 and doc.get("missing") == ["pacing_send_fail_total"])
    doc, rc = analyze("no telemetry here\n", "on")
    chk("no ENTRY_TELEMETRY rc=2", rc == 2 and doc["rc"] == 2)
    doc, rc = analyze(good.replace("pacing_sends_total=2000", "pacing_sends_total=abc"), "on")
    chk("non-integer field rc=2", rc == 2)
    doc, rc = analyze(_make_line({"pacing_enqueued_total": -1}), "on")
    chk("negative field rc=1", rc == 1 and any("negative_fields" in v for v in doc["violations"]))

    # 多行：取最后一条 ENTRY_TELEMETRY
    doc, rc = analyze(_make_line({"pacing_pending_current": 1}) + "\n" + good + "\n", "on")
    chk("last ENTRY_TELEMETRY line wins", rc == 0 and doc["input"]["line_count"] == 2)

    for name, ok in checks:
        print(("PASS " if ok else "FAIL ") + name)
    n = sum(1 for _, ok in checks if ok)
    all_ok = n == len(checks)
    print("parse_save_pacing selftest: " + ("GREEN %d/%d" % (n, len(checks)) if all_ok else "RED"))
    return 0 if all_ok else 1


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="parse ENTRY_TELEMETRY pacing_* (read-only)")
    ap.add_argument("--mode", choices=["on", "off"], help="arm mode (on/off)")
    ap.add_argument("--line-file", help="file containing ENTRY_TELEMETRY line (last one wins)")
    ap.add_argument("--json", help="write JSON result to this path")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv)
    if args.selftest:
        return selftest()
    if not args.mode or not args.line_file:
        ap.print_usage(sys.stderr)
        return 2
    try:
        with open(args.line_file, encoding="utf-8", errors="replace") as fh:
            text = fh.read()
    except OSError as ex:
        doc = {
            "tool": "parse_save_pacing",
            "mode": args.mode,
            "ok": False,
            "error": "read failed: %s" % ex,
            "rc": 2,
        }
        if args.json:
            _write_json(args.json, doc)
        print("parse_save_pacing: %s" % doc["error"], file=sys.stderr)
        return 2
    doc, rc = analyze(text, args.mode)
    doc["input"]["line_file"] = args.line_file
    if args.json:
        _write_json(args.json, doc)
    if rc == 2:
        print("parse_save_pacing: " + str(doc.get("error", "input error")), file=sys.stderr)
        if doc.get("missing"):
            print("MISSING=" + ",".join(doc["missing"]), file=sys.stderr)
        return rc
    for name, item in doc.get("conservation", {}).items():
        if not item["ok"]:
            print("CONSERVATION_FAIL %s left=%s right=%s" % (name, item["left"], item["right"]))
    for v in doc.get("violations", []):
        print("VIOLATION " + v)
    print("parse_save_pacing: %s rc=%d" % ("OK" if doc["ok"] else "FAIL", rc))
    return rc


def _write_json(path: str, doc: dict) -> None:
    with open(path, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(doc, fh, ensure_ascii=False, indent=2)
        fh.write("\n")


if __name__ == "__main__":
    raise SystemExit(main())
