#!/usr/bin/env python3
"""parse_entry_telemetry — game-svr `ENTRY_TELEMETRY` 守恒解析器（T-342 / B-14；只读日志）。

取日志里**最后一条** `ENTRY_TELEMETRY svc=game-svr ...` 行（项目口径：最后一条 = 终值），
校验守衡式与字段齐全。缺任一字段/非整数 ⇒ rc=2（fail-closed 并点名）。

守恒式（R3 §3.1；`fail_count_kick` 分类按 1d 勘误 `R3-ERRATA-FAILKICK-DEFINITION`
终态配对、事件序无关）：
  I1 load_admission_enqueued_total = queued_current + cancelled_total + failed_total + dispatched_total
  I2 load_admission_dispatched_total = in_flight_current + reply_taken_total + given_up
  I3 load_admission_failed_total = disconnected_kicks_total + send_fail_total + timeout_total
  I4 fail_count_kick = fail_count_kick_inflight + abandoned_fail_kick
  I5 reply_taken_total = opened_total + same_tick_kick + orphan_reply
  I6 opens_added_total = opened_total + fail_count_kick + opens_remaining_current
     （阶段 4 on N>=2 追加 + multiconn_link_reset_removed_opens_total：LinkReset 的
     opens.remove_by_qids 按 R3 Q7(d) 不进 fail_count_kick/KickBook，单列 removed_opens 桶；
     off/旧行无该字段按 0 保持基线）

档位口径（7c R3 / 1d 勘误 §3）：
  - **容量档**（默认）：I1–I6 全部校验（D 窗口径不变）。
  - **faithful 档**：判定条件 `load_admission_dispatched_total==0 and loaddb_request_sent>0`
    （faithful 不进 admission 且不累计 T-342 计数：reply_taken_total/given_up/fail_count_kick 等
    保持 0）。I2/I5/I6 是容量档恒等式 ⇒ faithful 档跳过（`skipped` 列名），只校验 I1/I3/I4。
    注意：阶段 4 on+faithful 仍按 `mode_of(rec)` 判档（`skipped` 先按 faithful 计算，`doc["mode"]`
    仅输出标签 `"multiconn"`），不会因 on 标签把 CAPACITY_ONLY 当作容量档校验。
    **DS4-4 消费方提示**：`doc["mode"]=="multiconn"` 只表示 on 行，不表示 capacity 档；判断
    faithful/capacity 请读 `doc["skipped"]`（含 CAPACITY_ONLY 即 faithful）或原始字段
    `load_admission_dispatched_total`/`loaddb_request_sent`。另加 `multiconn`/`underlying_mode`
    字段属输出 schema 变更（消费契约），保留登记、不在文档清理批内改动。
  - **I5/I6 适用前提（容量档正常窗）**：每个 `take_reply==Some` 的提升应答要么进世界
    （opened_total，= `enter_ok`）、要么同 tick FailCount kick、要么 orphan。边缘异常分支
    （recog!=1 / 空包 / 非 DBR ident / 落区拒绝 / 进世界失败）只增 reply_taken_total 而
    不进三分桶 ⇒ I5/I6 会红，属 fail-closed 信号（D 5000 正常路径不触发）。

退出码：0 = 字段齐且适用守恒全部成立；1 = 守恒不成立；2 = 无 ENTRY_TELEMETRY / 字段缺 / 用法错。
自测：python -I -B tools/botload/parse_entry_telemetry.py --selftest
"""
from __future__ import annotations
import argparse
import json
import re
import sys

BASE_FIELDS = [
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

# T-346（Q15）：阶段 4 on-only additive 尾部 schema（off/N=1 行无这些字段；N<=8 未用 link 填 0）。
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
FIELDS = BASE_FIELDS + MULTICONN_FIELDS


def parse_line(line: str) -> dict:
    out = {}
    for key in FIELDS:
        m = re.search(r"(?:^|\s)" + re.escape(key) + r"=(-?\d+)(?=\s|$)", line)
        if m:
            out[key] = int(m.group(1))
    return out


CAPACITY_ONLY = [
    "I2_dispatched_eq_inflight_replytaken_givenup",
    "I5_replytaken_eq_opened_sametick_orphan",
    "I6_opensadded_eq_opened_failkick_remaining",
]


def mode_of(r: dict) -> str:
    """判定日志档位：无 admission dispatch 但确有取档请求发出 ⇒ faithful。"""
    if r["load_admission_dispatched_total"] == 0 and r["loaddb_request_sent"] > 0:
        return "faithful"
    return "capacity"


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
            + r["opens_remaining_current"]
            + r.get("multiconn_link_reset_removed_opens_total", 0)),
    }
    return checks


def analyze(text: str) -> tuple[dict, int]:
    last = None
    for line in text.splitlines():
        if "ENTRY_TELEMETRY svc=game-svr " in line:
            last = line
    if last is None:
        return {"error": "no ENTRY_TELEMETRY svc=game-svr line"}, 2
    rec_all = parse_line(last)
    multiconn_on = rec_all.get("multiconn_links_configured", 0) > 0
    required = BASE_FIELDS + (MULTICONN_FIELDS if multiconn_on else [])
    rec = {k: rec_all[k] for k in required if k in rec_all}
    missing = [f for f in required if f not in rec_all]
    if missing:
        return {"missing": missing, "ok": False}, 2
    inv = check_invariants(rec)
    if multiconn_on:
        n = rec["multiconn_links_configured"]
        per_link_fields = (
            ["multiconn_link_write_errors_total_%d" % i for i in range(8)]
            + ["multiconn_link_discarded_frames_total_%d" % i for i in range(8)]
            + ["multiconn_link_reconnects_total_%d" % i for i in range(8)]
            + ["db_pending_link_%d" % i for i in range(8)]
        )
        inv["M1_multiconn_connected_le_configured"] = (
            0 <= rec["multiconn_links_connected_current"] <= n <= 8)
        inv["M2_db_pending_eq_sum_link"] = (
            rec["db_write_pending"] == sum(rec["db_pending_link_%d" % i] for i in range(8)))
        inv["M3_chr_gate_conserved"] = (
            rec["chr_gate_entered_total"]
            == rec["chr_gate_released_reply_total"]
            + rec["chr_gate_released_send_fail_total"]
            + rec["chr_gate_released_give_up_total"]
            + rec["chr_gate_released_queue_drop_total"]
            + rec["chr_gate_released_abandon_total"]
            + rec["chr_gate_released_link_reset_total"]
            + rec["chr_gate_released_timeout_total"]
            + rec["chr_gate_inflight_current"])
        inv["M4_unused_link_fields_zero"] = all(
            rec[k] == 0
            for k in per_link_fields
            if int(k.rsplit("_", 1)[1]) >= n)
    else:
        for k in MULTICONN_FIELDS:
            rec.pop(k, None)
    mode = mode_of(rec)
    skipped = list(CAPACITY_ONLY) if mode == "faithful" else []
    ok = all(v for k, v in inv.items() if k not in skipped)
    doc = {
        "fields": rec,
        "invariants": inv,
        "mode": "multiconn" if multiconn_on else mode,
        "skipped": skipped,
        "ok": ok,
        "rc": 0 if ok else 1,
    }
    return doc, (0 if ok else 1)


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
    # faithful 档（7c R3）：无 admission（dispatched=0）但确有请求发出 ⇒ 只查 I1/I3/I4，
    # 跳 I2/I5/I6（faithful 不喂 T-342 累计），rc=0 且 skipped 列名。
    faithful = _good_line({
        "load_admission_enqueued_total": 0, "load_admission_dispatched_total": 0,
        "loaddb_request_sent": 5000, "reply_taken_total": 0, "given_up": 0,
        "opens_added_total": 5000, "opened_total": 5000, "enter_ok": 5000,
        "opens_remaining_current": 0, "fail_count_kick": 0,
        "fail_count_kick_inflight": 0, "abandoned_fail_kick": 0,
        "logon_frames_seen": 5000, "enter_attempt": 5000, "loaddb_reply_seen": 5000,
        "logon_handler_enter": 5000, "logon_handler_exit_total": 5000,
        "reply_stored": 5000, "reply_consumed": 5000, "reply_matched": 5000,
        "load_admission_in_flight_max": 0, "load_admission_wait_ms_max": 0,
        "reply_in_flight_max": 0, "reply_table_max": 0,
    })
    doc, rc = analyze(faithful)
    checks.append(("faithful mode skips I2/I5/I6 rc=0",
                   rc == 0 and doc["ok"] and doc["mode"] == "faithful"
                   and len(doc["skipped"]) == 3))
    # faithful 档仍查 I3：failed 不守恒 ⇒ rc=1
    doc, rc = analyze(faithful.replace("load_admission_failed_total=0",
                                       "load_admission_failed_total=1", 1))
    checks.append(("faithful mode still checks I3 rc=1", rc == 1))
    # T-346 Q15：off 行无阶段 4 字段仍 rc=0（不要求新字段）；on 行缺字段 rc=2；on 守恒
    off_no_multi = "ENTRY_TELEMETRY svc=game-svr " + " ".join(
        "%s=%d" % (k, int(dict(
            logon_frames_seen=5000, enter_attempt=5000, enter_ok=5000,
            loaddb_request_sent=5000, loaddb_reply_seen=5000,
            logon_handler_enter=5000, logon_handler_exit_total=5000,
            reply_stored=5000, reply_consumed=5000, reply_matched=5000,
            load_admission_enqueued_total=5000, load_admission_dispatched_total=5000,
            load_admission_in_flight_max=8, load_admission_wait_ms_max=590000,
            reply_taken_total=5000, reply_in_flight_max=8, reply_table_max=8,
            opens_added_total=5000, opened_total=5000,
        ).get(k, 0))) for k in BASE_FIELDS)
    doc, rc = analyze(off_no_multi)
    checks.append(("off line without multiconn fields rc=0", rc == 0 and doc["ok"]))
    multi_ok = _good_line({
        "load_admission_enqueued_total": 0, "load_admission_dispatched_total": 0,
        "loaddb_request_sent": 0, "reply_taken_total": 0, "given_up": 0,
        "opens_added_total": 0, "opened_total": 0, "enter_ok": 0,
        "reply_stored": 0, "reply_consumed": 0, "reply_matched": 0,
        "logon_frames_seen": 0, "enter_attempt": 0, "loaddb_reply_seen": 0,
        "logon_handler_enter": 0, "logon_handler_exit_total": 0,
        "load_admission_in_flight_max": 0, "load_admission_wait_ms_max": 0,
        "reply_in_flight_max": 0, "reply_table_max": 0,
        "multiconn_links_configured": 2, "multiconn_links_connected_current": 2,
    })
    doc, rc = analyze(multi_ok)
    checks.append(("multiconn on line rc=0", rc == 0 and doc["ok"] and doc["mode"] == "multiconn"))
    doc, rc = analyze(multi_ok.replace(" chr_gate_inflight_current=0", "", 1))
    checks.append(("multiconn on missing field rc=2",
                   rc == 2 and doc.get("missing") == ["chr_gate_inflight_current"]))
    doc, rc = analyze(multi_ok.replace(" chr_gate_entered_total=0",
                                       " chr_gate_entered_total=1", 1))
    checks.append(("multiconn chr_gate conservation rc=1", rc == 1))
    doc, rc = analyze(multi_ok.replace(" db_write_pending=0",
                                       " db_write_pending=1", 1))
    checks.append(("multiconn pending sum conservation rc=1", rc == 1))
    # 阶段 4 on+faithful：doc["mode"] 标签为 multiconn，但 skipped 仍按 mode_of 计算，
    # 不得把 CAPACITY_ONLY 当容量档校验（I6 故意破但 faithful 跳过 ⇒ rc=0）。
    multi_faithful = _good_line({
        "load_admission_enqueued_total": 0, "load_admission_dispatched_total": 0,
        "loaddb_request_sent": 5000, "reply_taken_total": 0, "given_up": 0,
        "opens_added_total": 5000, "opened_total": 0, "enter_ok": 0,
        "opens_remaining_current": 0, "fail_count_kick": 0,
        "fail_count_kick_inflight": 0, "abandoned_fail_kick": 0,
        "load_admission_in_flight_max": 0, "load_admission_wait_ms_max": 0,
        "reply_in_flight_max": 0, "reply_table_max": 0,
        "multiconn_links_configured": 2, "multiconn_links_connected_current": 2,
    })
    doc, rc = analyze(multi_faithful)
    checks.append((
        "multiconn on+faithful skips CAPACITY_ONLY (doc mode label multiconn)",
        rc == 0 and doc["ok"] and doc["mode"] == "multiconn"
        and len(doc["skipped"]) == 3
        and not doc["invariants"]["I6_opensadded_eq_opened_failkick_remaining"]))
    # 阶段 4 on：LinkReset removed opens 单列桶计入 I6（不污染 fail_count_kick）
    multi_removed = _good_line({
        "load_admission_enqueued_total": 6, "load_admission_dispatched_total": 6,
        "load_admission_in_flight_current": 0, "reply_taken_total": 6, "given_up": 0,
        "opens_added_total": 10, "opened_total": 6, "fail_count_kick": 1,
        "fail_count_kick_inflight": 1, "abandoned_fail_kick": 0,
        "opens_remaining_current": 1,
        "multiconn_links_configured": 2, "multiconn_links_connected_current": 2,
        "multiconn_link_reset_removed_opens_total": 2,
    })
    doc, rc = analyze(multi_removed)
    checks.append(("multiconn LinkReset removed opens accounted in I6 rc=0",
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
        if not v and k not in doc.get("skipped", []):
            print("INVARIANT_FAIL " + k)
    if doc.get("skipped"):
        print("SKIPPED_CAPACITY_ONLY mode=%s %s" % (doc["mode"], ",".join(doc["skipped"])))
    print("parse_entry_telemetry: %s rc=%d" % ("OK" if doc["ok"] else "INVARIANT_MISMATCH", rc))
    return rc


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
