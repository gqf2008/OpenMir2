#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""parse_multiconn_ab_metrics — DB 阶段 4（T-346, MIR2_DB_LINK_CONNS=N）A/B 只读指标与判据汇总。

按 `dbsrv-stage2-ab-run-draft-20261216.md` r3 §3 工具 4 / §4.5 / §1.1-§1.2：
  * load_gate 原判：verdict 必须 GREEN 且 exit=0（否则 FAIL/停窗；不得事后替换口径）；
  * load 指标：稳态/突发 rate >=6.0/s、最大无回包间隔 <10s、load p95<=2s、tick p99<=200ms、
    错误计数与预算式 `λ_load*T_load + λ_save*T_save <= 1`；
  * save 首轮/第二波：按 game-svr 日志「存档请求已发（DB_SAVEHUMANRCD）... queryId={qid}」
    与「存档应答 queryId={qid} ...」逐 qid 对账；首轮 2000 到期逐角色终态归因（发送并有应答 /
    无链路跳过（每角色日志）/ 合并净增量 / 直接覆盖（后两者由 pacing 计数器聚合归因））；
    首轮 `save_burst_duration <600s`；第二波单列且自 T0_second 起 <600s；
  * `pre_stop_final` 组合判据：停栈前最新 ENTRY_TELEMETRY 行（可早于 load_gate 退出，
    仅变化时打印也可）+ 提取时刻/行号/sha + 字段收尾 0（reply_in_flight/db_write_pending/
    pacing_pending_*=0；不读不存在的 save_outstanding）+ 最近 5s 无 save 活动（请求/应答/
    触发/no_db 日志）+ 逐 qid 无未终态；停栈后行仅 shutdown 披露；
  * MySQL 饱和布尔式：`mysql_saturated = (mysqld_cpu_avg_steady>=85.0) OR
    (arm==on AND lock_wait_rising AND no_throughput_gain)`（缺 CPU 样本 fail-closed）；
  * 净收益门（L77/L78）：on/n2/n4 臂（arm != off）相对同负载 off 基线 `throughput_gain=false` 时
    追加 violation `throughput_gain_false:B=...,A=...,burst_B=...,burst_A=...`；`gain is None`
    （baseline 缺失/坏）仍由 input_errors fail-closed；off 臂不判；`load_burst_na` 退化公式不变；
  * watchdog：external_compile 最大=0、low_1536_sec<30、trigger 文件不存在。

输入：--arm off|n2|n4（或 --n 1|2|4；off=N1）--arm-dir <dir> --game-log --db-log
      --telemetry-json --dbmulti-json --load-report --load-stats --db6000-json
      --mysql-ndjson --watch-ndjson --json <out>
阶段 4 专项：全行扫描 game-svr 日志全部 ENTRY_TELEMETRY 行（不只末行）：on 臂（n2/n4）
      每行校验 Q15 55 字段/整数、db_write_pending==Σ db_pending_link_0..7、chr_gate 守恒、
      M4_unused_link_fields_zero、M1、multiconn_links_configured==N（N=2/4）；off 臂全部行
      无阶段 4 尾字段；终值/pre_stop 对账 connected==N、pending/gate 收尾 0、link
      error/discard/reconnect/reset 全 0；中间行破坏而末行好仍 rc1。
      阶段 2/3 固定 off：pre_stop 行 pacing_pending_*=0；中间 ENTRY_TELEMETRY 的
      pacing_pending_tokens_current 可 >0 作为 stage4 token gauge 披露，不作全窗零判。
退出码：0 = 全部机判通过；1 = 任一硬门/判据 FAIL；2 = 输入缺失/坏/缺样本/selftest 失败（fail-closed）。
自测：python -I -B tools/analysis/parse_multiconn_ab_metrics.py --selftest
"""
from __future__ import annotations

import argparse
import glob
import hashlib
import json
import math
import os
import re
import sys
from datetime import datetime

LAMBDA_LOAD = 6.0
LAMBDA_SAVE = 2000.0 / 600.0
MIN_RATE = 6.0
MAX_GAP_S = 10.0
MAX_LOAD_P95_MS = 2000.0
MAX_TICK_P99_MS = 200.0
MAX_DRAIN_S = 600.0
MYSQL_CPU_SAT = 85.0
RECENT_ACTIVITY_SEC = 5.0
BUDGET_LIMIT = 1.0
STEADY_MIN_SEC = 180.0
DB6000_SLOW_MS = 200
MIN_CPU_COVERAGE = 0.8

TELEMETRY_PACING_FIELDS = [
    "pacing_enqueued_total", "pacing_new_total", "pacing_coalesced_total",
    "pacing_sends_total", "pacing_bypass_sends_total", "pacing_send_fail_total",
    "pacing_disconnected_total", "pacing_discarded_no_db_total", "pacing_superseded_total",
    "pacing_deferred_to_waiting_total", "pacing_shutdown_drained_total",
    "pacing_pending_current", "pacing_pending_bytes_current", "pacing_pending_tokens_current",
    "pacing_dispatch_delay_ms_max", "pacing_warn_30s_total",
]
TELEMETRY_TAIL_FIELDS = ["reply_in_flight", "db_write_pending"] + TELEMETRY_PACING_FIELDS
TELEMETRY_EXTRA = ["fail_count_kick", "given_up", "loaddb_write_error",
                   "load_admission_in_flight_max", "load_admission_in_flight_current",
                   "load_admission_wait_ms_max", "reply_dropped_at_shutdown",
                   "load_admission_disconnected_kicks_total",
                   "pacing_deferred_to_waiting_total", "pacing_dispatch_delay_ms_max",
                   "pacing_warn_30s_total"]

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
CHR_GATE_RELEASED = [
    "chr_gate_released_reply_total", "chr_gate_released_send_fail_total",
    "chr_gate_released_give_up_total", "chr_gate_released_queue_drop_total",
    "chr_gate_released_abandon_total", "chr_gate_released_link_reset_total",
    "chr_gate_released_timeout_total",
]
HARD_ZERO_KEYS = (
    ["multiconn_link_write_errors_total_%d" % i for i in range(8)]
    + ["multiconn_link_discarded_frames_total_%d" % i for i in range(8)]
    + ["multiconn_link_reconnects_total_%d" % i for i in range(8)]
    + ["multiconn_link_reset_abandoned_total", "multiconn_link_reset_removed_loads_total",
       "multiconn_link_reset_retired_kicked_total", "multiconn_link_reset_swept_load_replies_total",
       "multiconn_link_reset_removed_opens_total", "multiconn_link_reset_kicked_opens_total",
       "multiconn_empty_key_routed_total", "chr_gate_released_link_reset_total",
       "chr_gate_wait_discarded_on_link_reset_total"]
)


SOD_RE = re.compile(r"^(\d{1,2}):(\d{2}):(\d{2})(?:\.(\d{1,6}))?")
ISO_RE = re.compile(r"^(\d{4})-(\d{2})-(\d{2})[T ](\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,6}))?")


def parse_ts_prefix(line: str):
    """返回 (kind, seconds)：kind='abs'（epoch）或 'sod'（当日秒）；无时间戳 (None,None)。"""
    m = ISO_RE.match(line)
    if m:
        y, mo, d, hh, mm, ss, frac = m.groups()
        try:
            dt = datetime(int(y), int(mo), int(d), int(hh), int(mm), int(ss),
                          int((frac or "0").ljust(6, "0")[:6]))
            return "abs", dt.timestamp()
        except ValueError:
            return None, None
    m = SOD_RE.match(line)
    if m:
        hh, mm, ss, frac = m.groups()
        try:
            return "sod", int(hh) * 3600 + int(mm) * 60 + int(ss) + int((frac or "0").ljust(6, "0")[:6]) / 1e6
        except ValueError:
            return None, None
    return None, None


def parse_iso_time(text: str):
    if text is None:
        return None
    t = str(text).strip()
    if not t:
        return None
    try:
        if re.fullmatch(r"\d+(?:\.\d+)?", t):
            return float(t)
        return datetime.fromisoformat(t.replace("Z", "+00:00")).timestamp()
    except ValueError:
        return None


def _kv_int(text: str, key: str):
    m = re.search(r"(?<![A-Za-z0-9_])" + re.escape(key) + r"=(-?\d+)(?=\s|$|,)", text)
    return int(m.group(1)) if m else None


def parse_telemetry_line(line: str) -> dict:
    out = {}
    for key in TELEMETRY_TAIL_FIELDS + TELEMETRY_EXTRA:
        val = _kv_int(line, key)
        if val is not None:
            out[key] = val
    return out


def parse_game_ledger(text: str, extract_epoch=None) -> dict:
    r"""解析 game-svr 日志：周期存档 waves / 逐 qid replies / load replies / shutdown 排除。

    P1-2：先两遍收集关服 qid（`关服存档触发 ... queryId` / `关服存档应答 queryId` /
    `关服绕过 gate`），把同 qid 的普通格式 `存档请求已发` 归 shutdown_request，不进 waves/activity；
    `区断线` 归 disconnect_request 同样不进周期 waves/activity。
    P2-1：trigger 生产格式 `SaveHumanRcdTime={n}ms）ChrName=`；no_db 捕获 `([^\s（]+)`。
    T0 取首轮 trigger/request 最早时刻，两者附列。
    """
    lines = text.splitlines()
    info = []
    last_ts = None
    for line in lines:
        kind, ts = parse_ts_prefix(line)
        if kind == "sod" and last_ts is not None and ts < last_ts - 43200:
            ts += 86400.0
        if ts is not None:
            last_ts = ts
        info.append((kind, ts))

    req_re = re.compile(r"存档请求已发（DB_SAVEHUMANRCD）ChrName:([^\s（]+)\s+queryId=(\d+)")
    rep_re = re.compile(r"(?<!关服)存档应答 queryId=(\d+)\s+ChrName[:=]([^\s（]+)\s+Ident=(\d+)\s+Recog=(\d+)")
    trig_re = re.compile(r"周期存档触发（SaveHumanRcdTime=\d+(?:ms)?）ChrName=([^\s（]+)")
    nodb_re = re.compile(r"周期存档节流：DB 链路未装配 ⇒ 跳过 ChrName:([^\s（]+)")
    load_re = re.compile(r"收到角色数据 queryId=(\d+)\s+Ident=(\d+)\s+Recog=(\d+)")
    shut_trig_re = re.compile(r"关服存档触发 ChrName:([^\s（]+)\s+queryId=(\d+)")
    shut_rep_re = re.compile(r"关服存档应答 queryId=(\d+)")

    shutdown_qids = set()
    for line in lines:
        m = shut_trig_re.search(line)
        if m:
            shutdown_qids.add(int(m.group(2)))
        m = shut_rep_re.search(line)
        if m:
            shutdown_qids.add(int(m.group(1)))
        if "存档请求已发（DB_SAVEHUMANRCD）" in line and "关服绕过 gate" in line:
            m = req_re.search(line)
            if m:
                shutdown_qids.add(int(m.group(2)))

    events = []
    for lineno, line in enumerate(lines, 1):
        kind_ts, ts = info[lineno - 1]
        m = shut_trig_re.search(line)
        if m:
            events.append({"kind": "shutdown_trigger", "seq": lineno, "ts": ts, "chr": m.group(1),
                           "qid": int(m.group(2)), "ts_kind": kind_ts, "line": lineno})
            continue
        m = shut_rep_re.search(line)
        if m:
            events.append({"kind": "shutdown_reply", "seq": lineno, "ts": ts,
                           "qid": int(m.group(1)), "ts_kind": kind_ts, "line": lineno})
            continue
        if "关服存档应答" in line:
            continue
        if "存档应答 queryId=" in line:
            m = rep_re.search(line)
            if m:
                events.append({"kind": "reply", "seq": lineno, "ts": ts, "qid": int(m.group(1)),
                               "chr": m.group(2), "ident": int(m.group(3)), "recog": int(m.group(4)),
                               "ts_kind": kind_ts, "line": lineno})
            continue
        if "收到角色数据 queryId=" in line:
            m = load_re.search(line)
            if m:
                events.append({"kind": "load_reply", "seq": lineno, "ts": ts,
                               "qid": int(m.group(1)), "ident": int(m.group(2)),
                               "recog": int(m.group(3)), "ts_kind": kind_ts, "line": lineno})
            continue
        if "存档请求已发（DB_SAVEHUMANRCD）" in line:
            m = req_re.search(line)
            if m:
                qid = int(m.group(2))
                if "区断线" in line:
                    kind_ev = "disconnect_request"
                elif "关服绕过 gate" in line or qid in shutdown_qids:
                    kind_ev = "shutdown_request"
                else:
                    kind_ev = "request"
                events.append({"kind": kind_ev, "seq": lineno, "ts": ts, "chr": m.group(1),
                               "qid": qid, "ts_kind": kind_ts, "line": lineno})
            continue
        m = trig_re.search(line)
        if m:
            events.append({"kind": "trigger", "seq": lineno, "ts": ts, "chr": m.group(1),
                           "ts_kind": kind_ts, "line": lineno})
            continue
        m = nodb_re.search(line)
        if m:
            events.append({"kind": "no_db", "seq": lineno, "ts": ts, "chr": m.group(1),
                           "ts_kind": kind_ts, "line": lineno})

    # 双保险（P1-2）：提取时刻之后的普通存档请求/应答/触发/无链路事件统一归 post_extract_save
    # （关服段），不进周期 waves 与 pre_stop activity。
    if extract_epoch is not None:
        for e in events:
            if e["kind"] in ("request", "reply", "trigger", "no_db"):
                ep = align_ts_to_epoch(e.get("ts"), e.get("ts_kind"), extract_epoch)
                if ep is not None and ep > extract_epoch + 0.001:
                    e["pre_extract_kind"] = e["kind"]
                    e["kind"] = "post_extract_save"

    reqs = [e for e in events if e["kind"] == "request"]
    replies_all = [e for e in events if e["kind"] == "reply"]
    reply_by_qid = {}
    reply_counts = {}
    for e in replies_all:
        reply_by_qid.setdefault(e["qid"], e)
        reply_counts[e["qid"]] = reply_counts.get(e["qid"], 0) + 1
    duplicate_reply_qids = sorted(q for q, n in reply_counts.items() if n > 1)

    occ = {}
    waves = {1: [], 2: []}
    for e in reqs:
        c = e["chr"]
        occ[c] = occ.get(c, 0) + 1
        if occ[c] in waves:
            waves[occ[c]].append(e)
    trig_by_chr = {}
    for e in events:
        if e["kind"] == "trigger":
            trig_by_chr.setdefault(e["chr"], []).append(e["ts"])

    def build_wave(rs, wave_no):
        qids = [r["qid"] for r in rs]
        qid_set = set(qids)
        req_ts = [r["ts"] for r in rs if r["ts"] is not None]
        acked = [reply_by_qid[q] for q in qids if q in reply_by_qid]
        ack_ts = [a["ts"] for a in acked if a["ts"] is not None]
        unacked = [q for q in qids if q not in reply_by_qid]
        recog0 = [q for q in qids if q in reply_by_qid and reply_by_qid[q]["recog"] == 0]
        wave_chars = sorted({r["chr"] for r in rs})
        trig_ts = []
        for c in wave_chars:
            lst = trig_by_chr.get(c, [])
            if len(lst) >= wave_no and lst[wave_no - 1] is not None:
                trig_ts.append(lst[wave_no - 1])
        t0_req = min(req_ts) if req_ts else None
        t0_trig = min(trig_ts) if trig_ts else None
        t0_vals = [x for x in (t0_req, t0_trig) if x is not None]
        return {
            "requests": len(rs),
            "chars": wave_chars,
            "qids": qids,
            "acked": len(acked),
            "unacked_qids": unacked,
            "recog0_qids": recog0,
            "duplicate_reply_qids": sorted(set(q for q in duplicate_reply_qids if q in qid_set)),
            "t0": min(t0_vals) if t0_vals else None,
            "t0_request": t0_req,
            "t0_trigger": t0_trig,
            "t_end": max(ack_ts) if ack_ts else None,
            "last_request_ts": max(req_ts) if req_ts else None,
            "request_times": {r["qid"]: r["ts"] for r in rs},
            "reply_times": {q: reply_by_qid[q]["ts"] for q in qids if q in reply_by_qid},
        }

    waves_out = {1: build_wave(waves[1], 1), 2: build_wave(waves[2], 2)}
    no_db = [e for e in events if e["kind"] == "no_db"]
    # activity 只含周期存档相关事件（load_reply / shutdown / disconnect 不进）
    activity = [e for e in events if e["kind"] in ("request", "reply", "trigger", "no_db")]
    load_replies = [e for e in events if e["kind"] == "load_reply"]
    shutdown_events = [e for e in events
                       if e["kind"] in ("shutdown_request", "shutdown_trigger", "shutdown_reply",
                                        "post_extract_save")]
    return {
        "waves": waves_out,
        "no_db_events": no_db,
        "activity_events": activity,
        "load_replies": load_replies,
        "shutdown_events": shutdown_events,
        "ts_kind": next((k for k, _ in info if k is not None), None),
        "events": events,
    }
def classify_first_wave_terminal(wave1: dict, no_db_events: list, tier_n: int,
                                 pacing_fields: dict | None) -> dict:
    """首轮 2000 到期终态归因（只读台账 + 日志 + pacing 聚合计数器）。

    - sent_acked：有 request qid 且 qid 有 response；
    - sent_unacked：有 request qid 无 response（未终态）；
    - no_db_skipped：无 request 但日志有「DB 链路未装配 ⇒ 跳过 ChrName」；
    - coalesced / superseded / discarded_no_db（aggregate）：无 request 且无每角色日志，按
      pacing 计数器（累计值，仅作聚合归因；不伪造 per-char 映射）补足；
    - unattributed：仍无法归因的缺失发送角色（未终态）。
    """
    req_chars = set(wave1["chars"])
    no_db_chars = sorted({e["chr"] for e in no_db_events} - req_chars)
    missing_send = max(0, int(tier_n) - len(req_chars))
    unacked = list(wave1["unacked_qids"])
    sent_acked = wave1["requests"] - len(unacked)
    counts = {
        "sent_acked": sent_acked,
        "sent_unacked": len(unacked),
        "no_db_skipped": len(no_db_chars),
        "coalesced_aggregate": 0,
        "superseded_aggregate": 0,
        "discarded_no_db_aggregate": 0,
        "unattributed_missing_send": 0,
    }
    remaining = missing_send - len(no_db_chars)
    if remaining > 0:
        fields = pacing_fields or {}
        for name, key in (("coalesced_aggregate", "pacing_coalesced_total"),
                          ("superseded_aggregate", "pacing_superseded_total"),
                          ("discarded_no_db_aggregate", "pacing_discarded_no_db_total")):
            avail = int(fields.get(key, 0) or 0)
            take = min(remaining, max(0, avail))
            counts[name] = take
            remaining -= take
        if remaining > 0:
            counts["unattributed_missing_send"] = remaining
    terminal_total = (counts["sent_acked"] + counts["no_db_skipped"]
                      + counts["coalesced_aggregate"] + counts["superseded_aggregate"]
                      + counts["discarded_no_db_aggregate"])
    unterminal = (counts["sent_unacked"] + counts["unattributed_missing_send"])
    return {
        "tier_n": int(tier_n),
        "first_wave_request_chars": len(req_chars),
        "first_wave_requests": wave1["requests"],
        "missing_send_chars": missing_send,
        "no_db_skipped_chars": no_db_chars,
        "counts": counts,
        "terminal_total": terminal_total,
        "unterminal": unterminal,
        "sent_unacked_qids": unacked,
        "duplicate_reply_qids": wave1["duplicate_reply_qids"],
        "recog0_qids": wave1["recog0_qids"],
        "all_first_wave_terminal": (terminal_total == int(tier_n) and unterminal == 0),
        "aggregate_attribution_note": (
            "coalesced/superseded/discarded_no_db 为 pacing 累计计数器聚合归因（无每角色日志）；"
            "sent_acked/no_db_skipped 为每角色/逐 qid 台账"),
    }


def compute_mysql_saturation(arm: str, cpu_avg, lock_wait_rising: bool,
                             throughput_gain) -> dict:
    """MySQL 饱和布尔式真值表（§1.2）：
    saturated = (cpu_avg >= 85.0) OR (arm=='on' AND lock_wait_rising AND NOT throughput_gain)
    cpu 缺失 => fail-closed（saturated=NULL, fail_closed=True）。"""
    if cpu_avg is None:
        return {
            "mysqld_cpu_avg_steady": None,
            "lock_wait_rising": bool(lock_wait_rising),
            "throughput_gain": throughput_gain,
            "no_throughput_gain": (None if throughput_gain is None else (not throughput_gain)),
            "cpu_saturated": None,
            "lock_saturated": (arm == "on" and bool(lock_wait_rising)
                               and throughput_gain is False),
            "mysql_saturated": None,
            "fail_closed": True,
            "formula": "(cpu_avg_steady>=85.0) OR (arm=='on' AND lock_wait_rising AND no_throughput_gain)",
        }
    lock_sat = bool(arm == "on" and lock_wait_rising and throughput_gain is False)
    sat = (float(cpu_avg) >= MYSQL_CPU_SAT) or lock_sat
    return {
        "mysqld_cpu_avg_steady": round(float(cpu_avg), 6),
        "lock_wait_rising": bool(lock_wait_rising),
        "throughput_gain": throughput_gain,
        "no_throughput_gain": (None if throughput_gain is None else (not throughput_gain)),
        "cpu_saturated": float(cpu_avg) >= MYSQL_CPU_SAT,
        "lock_saturated": lock_sat,
        "mysql_saturated": bool(sat),
        "fail_closed": False,
        "formula": "(cpu_avg_steady>=85.0) OR (arm=='on' AND lock_wait_rising AND no_throughput_gain)",
    }


def judge_metrics(verdict: str, exit_code: int, m: dict, t_save_ms: float,
                  first_duration_s: float, second_duration_s,
                  mysql: dict) -> list:
    """纯函数机判；返回 violations 列表。m 为规范化的 load 指标 dict。"""
    v = []
    if verdict != "GREEN":
        v.append("load_gate_verdict_not_GREEN:%s" % verdict)
    if exit_code != 0:
        v.append("load_gate_exit_nonzero:%s" % exit_code)
    if m["load_steady_rate"] < MIN_RATE:
        v.append("load_steady_rate_lt_6.0")
    if m["burst_load_rate"] < MIN_RATE:
        v.append("burst_load_rate_lt_6.0")
    if m["max_no_reply_gap_s"] >= MAX_GAP_S:
        v.append("max_no_reply_gap_ge_10s")
    if m["load_p95_ms"] > MAX_LOAD_P95_MS:
        v.append("load_p95_gt_2000ms")
    if m["tick_p99_ms"] > MAX_TICK_P99_MS:
        v.append("tick_p99_gt_200ms")
    for k in ("fail_count_kick", "given_up", "loaddb_write_error", "internal_errors",
              "conn_lost_steady", "oom_hits"):
        if m.get(k) is None:
            v.append("missing_error_count:%s" % k)
        elif m[k] != 0:
            v.append("error_count_nonzero:%s=%s" % (k, m[k]))
    if m.get("max_in_flight") is not None and m["max_in_flight"] > 2000:
        v.append("in_flight_gt_2000")
    if first_duration_s is None or first_duration_s >= MAX_DRAIN_S:
        v.append("first_wave_save_burst_duration_ge_600s")
    if second_duration_s is not None and second_duration_s >= MAX_DRAIN_S:
        v.append("second_wave_duration_ge_600s")
    t_load_s = m["T_load_s"]
    budget = LAMBDA_LOAD * t_load_s + LAMBDA_SAVE * (t_save_ms / 1000.0)
    if budget > BUDGET_LIMIT:
        v.append("budget_gt_1:%.6f" % budget)
    if mysql.get("fail_closed"):
        v.append("mysql_cpu_samples_missing_fail_closed")
    elif mysql.get("mysql_saturated"):
        v.append("mysql_saturated")
    return v


def _load_json(path: str):
    with open(path, encoding="utf-8") as fh:
        return json.load(fh)


def _find_key(obj, aliases):
    """在 dict 中递归按别名找标量；返回 (found, value)。"""
    if not isinstance(obj, dict):
        return False, None
    for a in aliases:
        if a in obj and not isinstance(obj[a], (dict, list)):
            return True, obj[a]
    for a in ("metrics", "summary", "window", "required_fields", "load"):
        if a in obj and isinstance(obj[a], dict):
            ok, val = _find_key(obj[a], aliases)
            if ok:
                return True, val
    for val in obj.values():
        if isinstance(val, dict):
            ok, found = _find_key(val, aliases)
            if ok:
                return True, found
    return False, None


def extract_verdict_exit(report: dict, arm_dir: str, cli_verdict, cli_exit):
    verdict = cli_verdict
    if verdict is None:
        for k in ("verdict", "load_gate_verdict", "gate_verdict"):
            if isinstance(report.get(k), str):
                verdict = report[k].upper()
                break
        if verdict is None and isinstance(report.get("worst_by_tier"), dict) and report["worst_by_tier"]:
            vals = []
            for e in report["worst_by_tier"].values():
                if isinstance(e, dict) and "verdict" in e:
                    vals.append(str(e["verdict"]).upper())
            if vals:
                verdict = "GREEN" if all(x == "GREEN" for x in vals) else "RED"
        if verdict is None:
            ok, val = _find_key(report, ["verdict", "load_gate_verdict", "gate_verdict"])
            if ok:
                verdict = str(val).upper()
    exit_code = cli_exit
    if exit_code is None:
        for k in ("exit_code", "load_gate_exit", "gate_exit", "exit", "rc"):
            if k in report and not isinstance(report[k], (dict, list)):
                try:
                    exit_code = int(report[k])
                    break
                except (TypeError, ValueError):
                    pass
    if exit_code is None:
        ok, val = _find_key(report, ["exit_code", "exit", "rc", "load_gate_exit", "gate_exit"])
        if ok:
            try:
                exit_code = int(val)
            except (TypeError, ValueError):
                exit_code = None
    if exit_code is None and arm_dir:
        for rel in ("load_gate.exit", "load_gate.rc", "out-t2000/load_gate.exit",
                    "out-t2000/load_gate.rc", "load_gate.exit.txt"):
            p = os.path.join(arm_dir, rel)
            if os.path.isfile(p):
                try:
                    txt = open(p, encoding="utf-8").read().strip().split()[0]
                    exit_code = int(txt)
                    break
                except (OSError, ValueError, IndexError):
                    pass
    return verdict, exit_code


def parse_pre_stop_file(path: str, cli_extract_time):
    """解析 pre_stop_final.txt：最后一条 ENTRY_TELEMETRY + 可选元数据行。
    返回 (line, fields, line_sha, extract_epoch, line_no, meta_sha, errors)。"""
    errors = []
    try:
        with open(path, encoding="utf-8", errors="replace") as fh:
            lines = fh.read().splitlines()
    except OSError as ex:
        return None, {}, None, None, None, None, ["read pre_stop_final failed: %s" % ex]
    line_candidates = [(i + 1, ln) for i, ln in enumerate(lines) if "ENTRY_TELEMETRY " in ln]
    if not line_candidates:
        return None, {}, None, None, None, None, ["no ENTRY_TELEMETRY line in pre_stop_final"]
    line_no, raw_line = line_candidates[-1]
    raw_line = raw_line.rstrip("\r\n")
    line_sha = hashlib.sha256(raw_line.encode("utf-8")).hexdigest()
    fields = parse_telemetry_line(raw_line)
    extract_epoch = parse_iso_time(cli_extract_time) if cli_extract_time else None
    meta_sha = None
    for ln in lines:
        s = ln.strip().lstrip("#").strip()
        if s.startswith("{") and s.endswith("}"):
            try:
                obj = json.loads(s)
                if extract_epoch is None and obj.get("extract_time"):
                    extract_epoch = parse_iso_time(obj["extract_time"])
                if obj.get("sha256") or obj.get("line_sha256"):
                    meta_sha = obj.get("sha256") or obj.get("line_sha256")
            except json.JSONDecodeError:
                pass
        for pat in (r"extract_time\s*[=:]\s*(\S+)", r"extracted_at\s*[=:]\s*(\S+)"):
            m = re.search(pat, s, re.IGNORECASE)
            if m and extract_epoch is None:
                extract_epoch = parse_iso_time(m.group(1).strip('"\''))
        m = re.search(r"(?:line_)?sha256\s*[=:]\s*([0-9a-fA-F]{64})", s, re.IGNORECASE)
        if m:
            meta_sha = m.group(1).lower()
    if extract_epoch is None:
        try:
            extract_epoch = os.path.getmtime(path)
        except OSError:
            errors.append("cannot determine pre_stop_final extract time")
    return raw_line, fields, line_sha, extract_epoch, line_no, meta_sha, errors


def activity_gap_seconds(activity_events: list, extract_epoch: float):
    """计算 extract 时刻 - 最后 save 事件的间隔（秒；负值=事件在提取之后）。"""
    ts_vals = [(e["ts"], e.get("ts_kind")) for e in activity_events if e.get("ts") is not None]
    if not ts_vals:
        return None
    kinds = {k for _, k in ts_vals}
    if kinds == {"abs"}:
        return extract_epoch - max(v for v, _ in ts_vals)
    if kinds == {"sod"}:
        dt = datetime.fromtimestamp(extract_epoch)
        extract_sod = dt.hour * 3600 + dt.minute * 60 + dt.second + dt.microsecond / 1e6
        diff = extract_sod - max(v for v, _ in ts_vals)
        while diff > 43200:
            diff -= 86400
        while diff <= -43200:
            diff += 86400
        return diff
    return None


def build_pre_stop_verdict(fields: dict, pacing_json: dict, line_sha: str,
                           activity_events: list, extract_epoch,
                           ledger_unterminal: int) -> tuple[dict, list]:
    v = []
    missing = [k for k in TELEMETRY_TAIL_FIELDS if k not in fields]
    if missing:
        v.append("pre_stop_final_missing_fields:" + ",".join(missing))
        return {
            "ok": False,
            "missing_fields": missing,
            "line_sha256": line_sha,
            "extract_epoch": extract_epoch,
            "recent_activity_gap_s": None if extract_epoch is None else activity_gap_seconds(activity_events, extract_epoch),
        }, v
    zero_checks = {
        "reply_in_flight_zero": fields["reply_in_flight"] == 0,
        "db_write_pending_zero": fields["db_write_pending"] == 0,
        "pacing_pending_current_zero": fields["pacing_pending_current"] == 0,
        "pacing_pending_bytes_current_zero": fields["pacing_pending_bytes_current"] == 0,
        "pacing_pending_tokens_current_zero": fields["pacing_pending_tokens_current"] == 0,
    }
    for k, ok in zero_checks.items():
        if not ok:
            v.append("pre_stop_final_" + k)
    if fields["pacing_dispatch_delay_ms_max"] >= 30000:
        v.append("pre_stop_final_delay_ge_30000")
    if fields["pacing_warn_30s_total"] != 0:
        v.append("pre_stop_final_warn_30s_nonzero")
    if fields["pacing_deferred_to_waiting_total"] != 0:
        v.append("pre_stop_final_deferred_to_waiting_nonzero")
    pj_ok = bool(pacing_json.get("ok"))
    if not pj_ok:
        v.append("pacing_json_not_ok")
    pj_sha = (pacing_json.get("input") or {}).get("line_sha256")
    if pj_sha and pj_sha != line_sha:
        v.append("pre_stop_final_sha_mismatch_with_pacing_json")
    gap = activity_gap_seconds(activity_events, extract_epoch) if extract_epoch is not None else None
    if gap is None:
        v.append("recent_save_activity_unjudgeable")
    elif gap < 0:
        v.append("save_activity_after_pre_stop_extract")
    elif gap < RECENT_ACTIVITY_SEC:
        v.append("recent_save_activity_within_5s")
    if ledger_unterminal != 0:
        v.append("qid_ledger_unterminal_nonzero:%d" % ledger_unterminal)
    ok = not v
    return {
        "ok": ok,
        "line_sha256": line_sha,
        "extract_epoch": extract_epoch,
        "field_values": {k: fields.get(k) for k in TELEMETRY_TAIL_FIELDS},
        "tail_zero_checks": zero_checks,
        "pacing_json_ok": pj_ok,
        "recent_activity_gap_s": gap,
        "recent_activity_ok": (gap is not None and gap >= RECENT_ACTIVITY_SEC),
        "ledger_unterminal": ledger_unterminal,
        "note": ("ENTRY_TELEMETRY 仅变化时打印；候选行可为停栈前最新一条（可早于 load_gate 退出），"
                 "时间条件由提取时刻/最近5s无活动/逐qid无未终态组合判定；不读取 save_outstanding"),
    }, v


def summarize_ndjson(path: str, label: str):
    rows = []
    errors = []
    try:
        with open(path, encoding="utf-8", errors="replace") as fh:
            for i, line in enumerate(fh, 1):
                line = line.strip()
                if not line:
                    continue
                try:
                    obj = json.loads(line)
                    if isinstance(obj, dict):
                        rows.append(obj)
                    else:
                        errors.append("%s line %d not object" % (label, i))
                except json.JSONDecodeError as ex:
                    errors.append("%s line %d bad JSON: %s" % (label, i, ex))
    except OSError as ex:
        return None, ["%s read failed: %s" % (label, ex)]
    return rows, errors


def align_ts_to_epoch(ts, ts_kind, extract_epoch):
    if ts is None or extract_epoch is None:
        return ts
    if ts_kind == "abs":
        return ts
    if ts_kind == "sod":
        dt = datetime.fromtimestamp(extract_epoch)
        midnight = datetime(dt.year, dt.month, dt.day).timestamp()
        cand = midnight + float(ts)
        k = round((extract_epoch - cand) / 86400.0)
        return cand + k * 86400.0
    return ts


def parse_db_details(text: str):
    """解析 db-srv 日志中的 `[DB6000]` 明细（供 load ident=100 service_ms/queue_ms/sql_n）。"""
    details = []
    errors = []
    seen_n = set()
    for lineno, line in enumerate(text.splitlines(), 1):
        if "[DB6000]" not in line:
            continue
        body = line.split("[DB6000]", 1)[1]
        n = _kv_int(body, "n")
        ident = _kv_int(body, "ident")
        queue_ms = _kv_int(body, "queue_ms")
        service_ms = _kv_int(body, "service_ms")
        sql_n = _kv_int(body, "sql_n")
        ok = _kv_int(body, "ok")
        m = re.search(r"(?<![A-Za-z0-9_])chr=([^\s]*)", body)
        chr_name = m.group(1) if m else None
        if any(v is None for v in (n, ident, queue_ms, service_ms, sql_n, ok, chr_name)):
            errors.append("db log line %d malformed [DB6000]" % lineno)
            continue
        if n in seen_n:
            errors.append("db log line %d duplicate [DB6000] n=%d" % (lineno, n))
            continue
        seen_n.add(n)
        kind, ts = parse_ts_prefix(line)
        details.append({"n": n, "ident": ident, "queue_ms": queue_ms,
                        "service_ms": service_ms, "sql_n": sql_n, "chr": chr_name,
                        "ok": ok, "ts": ts, "ts_kind": kind, "line": lineno})
    return details, errors


def resolve_artifact(args, attr: str, filename: str):
    """解析 --load-stats/--login-conns：显式 > report 同目录 > tier-* > arm-dir。"""
    explicit = getattr(args, attr, None)
    if explicit:
        return explicit
    candidates = []
    if args.load_report:
        rd = os.path.dirname(os.path.abspath(args.load_report))
        candidates.append(os.path.join(rd, filename))
        candidates.extend(sorted(glob.glob(os.path.join(rd, "tier-*", filename))))
        parent = os.path.dirname(rd)
        candidates.append(os.path.join(parent, filename))
        candidates.extend(sorted(glob.glob(os.path.join(parent, "tier-*", filename))))
    if args.arm_dir:
        out = os.path.join(args.arm_dir, "out-t2000")
        candidates.append(os.path.join(out, filename))
        candidates.extend(sorted(glob.glob(os.path.join(out, "tier-*", filename))))
        candidates.extend(sorted(glob.glob(os.path.join(args.arm_dir, "**", filename), recursive=True)))
    for c in candidates:
        if c and os.path.isfile(c):
            return c
    return None


def derive_load_metrics(ledger: dict, report: dict, load_stats_rows, db_details: list,
                        first_t0, first_t_end, extract_epoch):
    """从真实输入计算 load 指标（R-F1/P3-4）：

    - load 事件 = game-svr 日志 `收到角色数据 queryId=... Ident=... Recog=...`（被消费取档应答）；
    - ramp_target = report.ramp_target（否则 count*login_threshold_pct/100）；
    - load_stats.ndjson 校验 ramp（首个 login_ok/in_world >= ramp_target 行）与样本；
    - 墙钟 ramp 完成 = 第 ramp_target 条 `收到角色数据` 的时间；steady 窗 = [该时刻, T0_first)；
      `flow_rate = (N-1)/(t_last - t_first)`（N>=2；否则 0）—— 与 R7 §6.1 / d-batch db-rate 口径一致；
    - burst 窗 = [T0_first, T_end_first+60s]；最大无回包间隔含窗边界（[start]+replies+[end] 相邻最大差）；
    - DB6000 ident=100 明细算 load p50/p95/mean service_ms；T_load_s = mean/1000；
      慢行 census（service_ms>2000）对 burst N 检查 `C*100<=5*N`（N>0 时）。
    """
    violations = []
    input_errors = []
    detail = {}
    ts_kind = ledger.get("ts_kind")

    def conv(ts):
        return align_ts_to_epoch(ts, ts_kind, extract_epoch)

    ok, count_val = _find_key(report, ["count"])
    try:
        count = int(count_val) if ok else 2000
    except (TypeError, ValueError):
        count = 2000
        input_errors.append("report count invalid")
    ok, rt_val = _find_key(report, ["ramp_target"])
    if ok:
        try:
            ramp_target = int(rt_val)
        except (TypeError, ValueError):
            ramp_target = 0
            input_errors.append("report ramp_target invalid")
    else:
        ok, pct_val = _find_key(report, ["login_threshold_pct"])
        try:
            pct = float(pct_val) if ok else 95.0
        except (TypeError, ValueError):
            pct = 95.0
        ramp_target = int(math.ceil(count * pct / 100.0))
    detail["ramp_target"] = ramp_target

    # --- load_stats real schema validation / ramp anchor ---
    if not load_stats_rows:
        input_errors.append("load_stats missing or empty")
    else:
        req_keys = ("t_ms", "uptime_ms", "login_ok", "in_world")
        missing_key_rows = [i for i, r in enumerate(load_stats_rows)
                            if not isinstance(r, dict) or any(k not in r for k in req_keys)]
        if missing_key_rows:
            input_errors.append("load_stats rows missing real-schema keys %s (rows %s)"
                                % (list(req_keys), missing_key_rows[:5]))
        ramp_row = None
        for i, r in enumerate(load_stats_rows):
            if not isinstance(r, dict):
                continue
            try:
                lok = int(r.get("login_ok", -1))
                iw = int(r.get("in_world", -1))
            except (TypeError, ValueError):
                continue
            if lok >= ramp_target or iw >= ramp_target:
                # 以 login_ok 为主锚点（load_gate ramp 判据）
                if lok >= ramp_target or ramp_row is None:
                    ramp_row = i
                if lok >= ramp_target:
                    break
        if ramp_row is None:
            input_errors.append("load_stats ramp_target=%d not reached" % ramp_target)
        else:
            rr = load_stats_rows[ramp_row]
            detail["load_stats"] = {
                "samples": len(load_stats_rows),
                "ramp_row_index": ramp_row,
                "ramp_row_uptime_ms": rr.get("uptime_ms"),
                "ramp_row_login_ok": rr.get("login_ok"),
                "ramp_row_in_world": rr.get("in_world"),
                "last_uptime_ms": load_stats_rows[-1].get("uptime_ms"),
                "first_t_ms": load_stats_rows[0].get("t_ms"),
                "last_t_ms": load_stats_rows[-1].get("t_ms"),
            }

    replies = [e for e in ledger.get("load_replies", []) if e.get("ts") is not None]
    def reply_epoch(e):
        return align_ts_to_epoch(e["ts"], e.get("ts_kind", ts_kind), extract_epoch)
    replies.sort(key=lambda e: (reply_epoch(e), e.get("seq", 0)))
    reply_ts = [reply_epoch(e) for e in replies]
    detail["load_replies_total"] = len(reply_ts)
    if not reply_ts:
        input_errors.append("no 收到角色数据 (load reply) events in game log")
    if len(reply_ts) < ramp_target:
        input_errors.append("load replies %d < ramp_target %d" % (len(reply_ts), ramp_target))

    steady_rate = 0.0
    burst_rate = 0.0
    max_gap = None
    burst_reply_times = []
    if first_t0 is None:
        input_errors.append("first-wave T0 missing for load steady/burst windows")
    if first_t_end is None:
        input_errors.append("first-wave T_end missing for burst load window")
    if reply_ts and len(reply_ts) >= ramp_target and ramp_target > 0 and first_t0 is not None:
        steady_start = reply_ts[ramp_target - 1]
        steady_end = first_t0
        steady_dur = steady_end - steady_start
        steady_window = [t for t in reply_ts if steady_start <= t < steady_end]
        if len(steady_window) >= 2 and steady_window[-1] > steady_window[0]:
            steady_rate = (len(steady_window) - 1) / (steady_window[-1] - steady_window[0])
        if steady_dur < STEADY_MIN_SEC:
            violations.append("steady_window_lt_180s")
        detail["steady_window"] = {
            "start_epoch": steady_start, "end_epoch": steady_end,
            "duration_s": round(steady_dur, 6),
            "load_replies": len(steady_window),
            "first_reply_epoch": steady_window[0] if steady_window else None,
            "last_reply_epoch": steady_window[-1] if steady_window else None,
            "rate_per_s": round(steady_rate, 6),
            "formula": "(N_steady-1)/(t_last-t_first); N<2 => 0",
        }
        if first_t_end is not None:
            burst_start = first_t0
            burst_end = first_t_end + 60.0
            burst_reply_times = [t for t in reply_ts if burst_start <= t <= burst_end]
            if len(burst_reply_times) >= 2 and burst_reply_times[-1] > burst_reply_times[0]:
                burst_rate = ((len(burst_reply_times) - 1)
                              / (burst_reply_times[-1] - burst_reply_times[0]))
            pts = sorted([burst_start] + burst_reply_times + [burst_end])
            max_gap = max((b - a) for a, b in zip(pts, pts[1:])) if len(pts) >= 2 else 0.0
            detail["burst_window"] = {
                "start_epoch": burst_start, "end_epoch": burst_end,
                "duration_s": round(burst_end - burst_start, 6),
                "load_replies": len(burst_reply_times),
                "first_reply_epoch": burst_reply_times[0] if burst_reply_times else None,
                "last_reply_epoch": burst_reply_times[-1] if burst_reply_times else None,
                "rate_per_s": round(burst_rate, 6),
                "max_no_reply_gap_s": round(max_gap, 6),
                "max_gap_basis": "max adjacent diff over [burst_start]+load_replies+[burst_end]",
            }

    # --- DB6000 ident=100 detail latency/T_load ---
    load_details = [d for d in db_details if d.get("ident") == 100]
    load_p95 = None
    t_load_s = None
    detail["load_db6000"] = {}
    if not load_details:
        input_errors.append("no load ident=100 [DB6000] detail samples in db log")
    else:
        def d_epoch(d):
            return align_ts_to_epoch(d.get("ts"), d.get("ts_kind"), extract_epoch)
        if first_t0 is not None and first_t_end is not None:
            bs = first_t0
            be = first_t_end + 60.0
            burst_d = [d for d in load_details
                       if d.get("ts") is not None and bs <= d_epoch(d) <= be]
        else:
            burst_d = []
        if burst_d:
            selected = burst_d
            source = "burst_window_ident100"
            census_denom = len(burst_reply_times)
        else:
            selected = load_details
            source = "all_ident100_fallback"
            census_denom = None
        vals = sorted(float(d["service_ms"]) for d in selected)
        mean_ms = sum(vals) / len(vals)
        idx50 = min(len(vals) - 1, max(0, int(round((len(vals) - 1) * 0.5))))
        idx95 = min(len(vals) - 1, max(0, int(round((len(vals) - 1) * 0.95))))
        load_p95 = vals[idx95]
        t_load_s = mean_ms / 1000.0
        c2000 = sum(1 for d in selected if d["service_ms"] > 2000)
        census_pass = (c2000 * 100 <= 5 * census_denom) if census_denom else None
        p95_gate = (load_p95 <= MAX_LOAD_P95_MS) and (census_pass is not False)
        if not p95_gate:
            violations.append("load_p95_gt_2000ms")
        detail["load_db6000"] = {
            "source": source,
            "sample_count": len(selected),
            "burst_detail_count": len(burst_d),
            "burst_reply_denom": census_denom,
            "service_ms_mean": round(mean_ms, 6),
            "load_p95_ms": round(load_p95, 6),
            "load_p50_ms": vals[idx50],
            "c2000_gt_2000ms": c2000,
            "c2000_census_pass": census_pass,
            "p95_gate_pass": p95_gate,
            "sampling_note": "sampled [DB6000] ident=100 detail (every/slow); T_load is sampled estimate",
        }
    metrics = {
        "load_steady_rate": round(steady_rate, 6),
        "burst_load_rate": round(burst_rate, 6),
        "max_no_reply_gap_s": (round(max_gap, 6) if max_gap is not None else None),
        "load_p95_ms": (round(load_p95, 6) if load_p95 is not None else None),
        "T_load_s": (round(t_load_s, 6) if t_load_s is not None else None),
        "max_in_flight": None,
    }
    return metrics, detail, violations, input_errors


def summarize_login_conns(rows: list) -> dict:
    if not rows:
        return {"rows": 0}
    no_resp = 0
    missing_529 = 0
    lat = []
    for r in rows:
        if not isinstance(r, dict):
            continue
        saw = r.get("saw_529")
        if saw is False:
            missing_529 += 1
        fr = r.get("first_resp_tick")
        lt = r.get("login_tick")
        if not saw or fr in (None, 0):
            no_resp += 1
        if isinstance(fr, (int, float)) and isinstance(lt, (int, float)) and fr > lt:
            lat.append(fr - lt)
    return {"rows": len(rows), "no_resp": no_resp, "missing_529": missing_529,
            "resp_latency_ms_max": max(lat) if lat else None}


def analyze_mysql(rows: list, arm: str, baseline: dict | None, steady_start=None,
                  steady_end=None):
    """稳态段 MySQL 分析（R-F3）：
    - 必须由调用方给定稳态窗（自动派生自 load_stats/game log；或显式 --steady-start/--steady-end）；
    - 稳态窗内 0 样本 / t 缺失 / 有效 cpu_pct 覆盖率 < MIN_CPU_COVERAGE(0.8) ⇒ input_errors（rc2 fail-closed），
      不回退全窗；
    - current_waits 用“连续两采样 >0”判持续；processlist lock/wait 用任一步上升判 rising。
    饱和布尔式由调用端结合 throughput_gain 计算（compute_mysql_saturation）。
    """
    input_errors = []
    if steady_start is None or steady_end is None:
        return ({"cpu_samples": 0, "steady_window": None, "fail_closed": True,
                 "mysql_saturated": None, "reason": "steady window not derived"},
                ["steady window not derived for mysql steady analysis"])
    used = []
    t_invalid = 0
    for r in rows:
        if not isinstance(r, dict):
            continue
        t = parse_iso_time(r.get("t"))
        if t is None:
            t_invalid += 1
            continue
        if steady_start <= t <= steady_end:
            used.append((t, r))
    used.sort(key=lambda x: x[0])
    if t_invalid:
        input_errors.append("mysql samples missing/invalid t: %d" % t_invalid)
    if not used:
        input_errors.append("no mysql samples in steady window [%s, %s]" % (steady_start, steady_end))
        return ({"cpu_samples": 0, "steady_rows": 0, "steady_window": {"start": steady_start, "end": steady_end},
                 "fail_closed": True, "mysql_saturated": None, "reason": "no steady samples"},
                input_errors)
    cpu_vals = []
    cpu_missing = 0
    lock_waits, lock_current, pl_wait = [], [], []
    for _, r in used:
        cpu = r.get("cpu_pct")
        if isinstance(cpu, (int, float)) and not isinstance(cpu, bool):
            cpu_vals.append(float(cpu))
        else:
            cpu_missing += 1
        gs = r.get("global_status") or {}
        lw = gs.get("Innodb_row_lock_waits")
        lc = gs.get("Innodb_row_lock_current_waits")
        if isinstance(lw, (int, float)):
            lock_waits.append(float(lw))
        if isinstance(lc, (int, float)):
            lock_current.append(float(lc))
        pl = r.get("processlist") or {}
        if isinstance(pl.get("lock_wait_state_rows"), (int, float)):
            pl_wait.append(float(pl["lock_wait_state_rows"]))
    total = len(used)
    coverage = len(cpu_vals) / float(total)
    if coverage < MIN_CPU_COVERAGE:
        input_errors.append(
            "mysql cpu coverage %.3f < %.2f in steady window (valid=%d rows=%d missing=%d)"
            % (coverage, MIN_CPU_COVERAGE, len(cpu_vals), total, cpu_missing))
    cpu_avg = (sum(cpu_vals) / len(cpu_vals)) if cpu_vals else None
    lock_delta = (lock_waits[-1] - lock_waits[0]) if len(lock_waits) >= 2 else 0.0
    # “持续>0”：至少连续两个采样点都 >0（字面收紧，不再 any>0）
    current_sustained = any(a > 0 and b > 0 for a, b in zip(lock_current, lock_current[1:]))
    pl_rising = any(b > a for a, b in zip(pl_wait, pl_wait[1:]))
    lock_rising = bool(lock_delta > 0 or current_sustained or pl_rising)
    doc = {
        "sample_rows_total": len(rows),
        "steady_rows": total,
        "cpu_samples": len(cpu_vals),
        "cpu_missing": cpu_missing,
        "cpu_coverage": round(coverage, 6),
        "min_cpu_coverage": MIN_CPU_COVERAGE,
        "window": "steady",
        "steady_window": {"start_epoch": steady_start, "end_epoch": steady_end},
        "cpu_avg_steady": None if cpu_avg is None else round(cpu_avg, 6),
        "lock_wait_rising": lock_rising,
        "lock_evidence": {
            "innodb_row_lock_waits_first": lock_waits[0] if lock_waits else None,
            "innodb_row_lock_waits_last": lock_waits[-1] if lock_waits else None,
            "innodb_row_lock_waits_delta": lock_delta,
            "innodb_row_lock_current_waits_sustained_positive": current_sustained,
            "processlist_lock_wait_rows_first": pl_wait[0] if pl_wait else None,
            "processlist_lock_wait_rows_last": pl_wait[-1] if pl_wait else None,
            "processlist_lock_wait_rows_rising_any_step": pl_rising,
            "current_positive_rule": "consecutive two samples >0",
        },
        "fail_closed": bool(input_errors),
        "saturation": None,
    }
    return doc, input_errors

def parse_multiconn_fields(line: str) -> dict:
    out = {}
    for key in ["db_write_pending"] + MULTICONN_FIELDS:
        m = re.search(r"(?:^|\s)" + re.escape(key) + r"=(-?\d+)(?=\s|$)", line)
        if m:
            out[key] = int(m.group(1))
    return out


def _key_present(line: str, key: str) -> bool:
    return re.search(r"(?:^|\s)" + re.escape(key) + r"=", line) is not None


def resolve_arm_n(args):
    arm = getattr(args, "arm", None)
    n = getattr(args, "n", None)
    if arm is None and n in (1, 2, 4):
        arm = "off" if n == 1 else "n%d" % n
    if arm not in ("off", "n2", "n4"):
        return None, None, "arm must be off|n2|n4 (or --n 1|2|4)"
    expect_n = 1 if arm == "off" else int(arm[1:])
    if n is not None and int(n) != expect_n:
        return None, None, "arm=%s inconsistent with n=%s" % (arm, n)
    return arm, expect_n, None


def stage4_scan_entries(text: str, arm: str, N: int):
    """全行扫描 ENTRY_TELEMETRY（P2）：不接受只看末行。返回 (summary, violations, errors)。"""
    errors = []
    lines = [ln for ln in text.splitlines() if "ENTRY_TELEMETRY " in ln]
    if not lines:
        return {"entry_telemetry_lines": 0}, ["no ENTRY_TELEMETRY lines in game log"]
    violations = []
    bootstrap = 0
    on_lines = 0
    on_started = False
    last_vals = None
    for idx, line in enumerate(lines, 1):
        present = [k for k in MULTICONN_FIELDS if _key_present(line, k)]
        if arm == "off":
            if present:
                violations.append("off_entry_line_%d_has_stage4_fields:%s" % (
                    idx, ",".join(present[:4])))
            continue
        if not present:
            if not on_started:
                bootstrap += 1
            else:
                violations.append("on_entry_line_%d_missing_stage4_fields_after_start" % idx)
            continue
        vals = parse_multiconn_fields(line)
        missing = [k for k in ["db_write_pending"] + MULTICONN_FIELDS if k not in vals]
        if missing:
            violations.append("on_entry_line_%d_missing_or_bad_fields:%s" % (
                idx, ",".join(missing[:8])))
            continue
        neg = sorted(k for k, v in vals.items() if v < 0)
        if neg:
            violations.append("on_entry_line_%d_negative_fields:%s" % (idx, ",".join(neg[:8])))
            continue
        cfg = vals["multiconn_links_configured"]
        conn = vals["multiconn_links_connected_current"]
        if cfg != N:
            violations.append("on_entry_line_%d_configured=%d!=N=%d" % (idx, cfg, N))
        if not (0 <= conn <= cfg <= 8):
            violations.append("on_entry_line_%d_M1_invalid(connected=%d,configured=%d)" % (
                idx, conn, cfg))
        sum_pending = sum(vals["db_pending_link_%d" % i] for i in range(8))
        if vals["db_write_pending"] != sum_pending:
            violations.append("on_entry_line_%d_db_write_pending=%d!=sum(db_pending_link)=%d" % (
                idx, vals["db_write_pending"], sum_pending))
        entered = vals["chr_gate_entered_total"]
        released = sum(vals[k] for k in CHR_GATE_RELEASED)
        if entered != released + vals["chr_gate_inflight_current"]:
            violations.append("on_entry_line_%d_chr_gate_entered=%d!=released+inflight=%d" % (
                idx, entered, released + vals["chr_gate_inflight_current"]))
        for i in range(N, 8):
            for k in ("multiconn_link_write_errors_total_%d" % i,
                      "multiconn_link_discarded_frames_total_%d" % i,
                      "multiconn_link_reconnects_total_%d" % i,
                      "db_pending_link_%d" % i):
                if vals[k] != 0:
                    violations.append("on_entry_line_%d_M4_unused_link_nonzero:%s=%d" % (
                        idx, k, vals[k]))
        for k in HARD_ZERO_KEYS:
            if vals[k] != 0:
                violations.append("on_entry_line_%d_%s=%d!=0" % (idx, k, vals[k]))
        on_lines += 1
        on_started = True
        last_vals = vals
    if arm != "off" and on_lines == 0:
        violations.append("on_no_stage4_schema_lines")
    summary = {
        "entry_telemetry_lines": len(lines),
        "bootstrap_lines": bootstrap,
        "on_schema_lines": on_lines,
        "configured_target": N if arm != "off" else None,
        "last_on_fields": last_vals,
        "note": ("full-line scan: on arm each stage4 line checks Q15 55 fields/ints, "
                 "db_write_pending==Σ db_pending_link_0..7, chr_gate conservation, "
                 "M4 unused-link zero, M1, configured==N; off arm each line must have no "
                 "stage4 fields; mid-line bad with good last line still rc1"),
    }
    return summary, violations, errors


def validate_stage4_pre_stop(fields: dict, raw_line: str, arm: str, N: int):
    """pre_stop_final 行阶段 4 收尾硬门（返回 doc, violations）。"""
    v = []
    rdi = fields.get("reply_in_flight")
    rds = fields.get("reply_dropped_at_shutdown")
    if rds is None:
        v.append("pre_stop_missing_reply_dropped_at_shutdown")
    elif rdi is not None and rds != rdi:
        v.append("pre_stop_reply_dropped_at_shutdown=%s!=reply_in_flight=%s" % (rds, rdi))
    disc = fields.get("load_admission_disconnected_kicks_total")
    if disc is None:
        v.append("pre_stop_missing_load_admission_disconnected_kicks_total")
    elif disc != 0:
        v.append("pre_stop_load_admission_disconnected_kicks_total=%d!=0" % disc)
    doc = {
        "arm": arm, "N": N,
        "reply_dropped_at_shutdown": rds, "reply_in_flight": rdi,
        "load_admission_disconnected_kicks_total": disc,
        "note": ("reply_dropped_at_shutdown base field terminal equals reply_in_flight "
                 "(normal both 0); not conflated with qid unterminal"),
    }
    if arm == "off":
        present = [k for k in MULTICONN_FIELDS if _key_present(raw_line, k)]
        if present:
            v.append("off_pre_stop_has_stage4_fields:%s" % ",".join(present[:4]))
        doc["stage4_fields_present"] = bool(present)
        return doc, v
    vals = parse_multiconn_fields(raw_line)
    missing = [k for k in ["db_write_pending"] + MULTICONN_FIELDS if k not in vals]
    if missing:
        v.append("on_pre_stop_missing_stage4_fields:%s" % ",".join(missing[:8]))
        doc["missing_fields"] = missing
        return doc, v
    neg = sorted(k for k, x in vals.items() if x < 0)
    if neg:
        v.append("on_pre_stop_negative_fields:%s" % ",".join(neg[:8]))
    cfg = vals["multiconn_links_configured"]
    conn = vals["multiconn_links_connected_current"]
    if cfg != N:
        v.append("on_pre_stop_configured=%d!=N=%d" % (cfg, N))
    if conn != N:
        v.append("on_pre_stop_connected=%d!=N=%d" % (conn, N))
    if not (0 <= conn <= cfg <= 8):
        v.append("on_pre_stop_M1_invalid(connected=%d,configured=%d)" % (conn, cfg))
    sum_pending = sum(vals["db_pending_link_%d" % i] for i in range(8))
    if vals["db_write_pending"] != sum_pending:
        v.append("on_pre_stop_db_write_pending=%d!=sum(db_pending_link)=%d" % (
            vals["db_write_pending"], sum_pending))
    if sum_pending != 0:
        v.append("on_pre_stop_sum_db_pending_link=%d!=0" % sum_pending)
    if vals["chr_gate_inflight_current"] != 0:
        v.append("on_pre_stop_chr_gate_inflight_current=%d!=0" % vals["chr_gate_inflight_current"])
    if vals["chr_gate_waiting_current"] != 0:
        v.append("on_pre_stop_chr_gate_waiting_current=%d!=0" % vals["chr_gate_waiting_current"])
    entered = vals["chr_gate_entered_total"]
    released = sum(vals[k] for k in CHR_GATE_RELEASED)
    if entered != released + vals["chr_gate_inflight_current"]:
        v.append("on_pre_stop_chr_gate_entered!=released+inflight")
    for i in range(N, 8):
        for k in ("multiconn_link_write_errors_total_%d" % i,
                  "multiconn_link_discarded_frames_total_%d" % i,
                  "multiconn_link_reconnects_total_%d" % i,
                  "db_pending_link_%d" % i):
            if vals[k] != 0:
                v.append("on_pre_stop_M4_unused_link_nonzero:%s=%d" % (k, vals[k]))
    for k in HARD_ZERO_KEYS:
        if vals[k] != 0:
            v.append("on_pre_stop_%s=%d!=0" % (k, vals[k]))
    doc.update({
        "multiconn_links_configured": cfg,
        "multiconn_links_connected_current": conn,
        "db_write_pending": vals["db_write_pending"],
        "sum_db_pending_link": sum_pending,
        "chr_gate_inflight_current": vals["chr_gate_inflight_current"],
        "chr_gate_waiting_current": vals["chr_gate_waiting_current"],
        "multiconn_load_requeued_busy_total": vals["multiconn_load_requeued_busy_total"],
    })
    return doc, v


def full_analyze(args) -> tuple[dict, int]:
    input_errors = []
    violations = []
    arm, N, arm_err = resolve_arm_n(args)
    doc = {"tool": "parse_multiconn_ab_metrics", "arm": arm or getattr(args, "arm", None),
           "n": N}
    if arm_err:
        input_errors.append(arm_err)

    texts = {}
    for label, path in (("game_log", args.game_log), ("db_log", args.db_log)):
        try:
            with open(path, encoding="utf-8", errors="replace") as fh:
                texts[label] = fh.read()
        except OSError as ex:
            input_errors.append("%s read failed: %s" % (label, ex))
    reports = {}
    for label, path in (("load_report", args.load_report), ("db6000_json", args.db6000_json),
                        ("telemetry_json", args.telemetry_json),
                        ("dbmulti_json", args.dbmulti_json)):
        try:
            reports[label] = _load_json(path)
        except (OSError, json.JSONDecodeError) as ex:
            input_errors.append("%s load failed: %s" % (label, ex))
    mysql_rows, mysql_err = summarize_ndjson(args.mysql_ndjson, "mysql_ndjson")
    if mysql_err:
        input_errors.extend(mysql_err)
    watch_rows, watch_err = summarize_ndjson(args.watch_ndjson, "watch_ndjson")
    if watch_err:
        input_errors.extend(watch_err)

    load_stats_path = resolve_artifact(args, "load_stats", "load_stats.ndjson")
    load_stats_rows = []
    if not load_stats_path:
        input_errors.append("load_stats.ndjson not found (use --load-stats or report-dir sibling)")
    else:
        rows_ls, ls_err = summarize_ndjson(load_stats_path, "load_stats")
        if ls_err:
            input_errors.extend(ls_err)
        load_stats_rows = rows_ls or []
    login_conns_path = resolve_artifact(args, "login_conns", "login_conns.ndjson")
    if getattr(args, "login_conns", None) and not (login_conns_path and os.path.isfile(login_conns_path)):
        input_errors.append("login_conns path not found: %s" % args.login_conns)
    login_conns_rows = []
    if login_conns_path and os.path.isfile(login_conns_path):
        lc_rows, lc_err = summarize_ndjson(login_conns_path, "login_conns")
        if lc_err:
            input_errors.extend(lc_err)
        login_conns_rows = lc_rows or []

    if input_errors:
        doc.update({"ok": False, "input_errors": input_errors, "violations": violations, "rc": 2})
        return doc, 2
    doc["inputs"] = {
        "load_stats": load_stats_path,
        "login_conns": login_conns_path,
        "mysql_ndjson": args.mysql_ndjson,
        "watch_ndjson": args.watch_ndjson,
        "load_report": args.load_report,
        "game_log": args.game_log,
        "db_log": args.db_log,
        "game_log_sha256": hashlib.sha256(texts["game_log"].encode("utf-8", "replace")).hexdigest(),
        "db_log_sha256": hashlib.sha256(texts["db_log"].encode("utf-8", "replace")).hexdigest(),
    }
    if login_conns_path:
        doc["login_conns"] = summarize_login_conns(login_conns_rows)

    # load_gate 原判
    verdict, exit_code = extract_verdict_exit(
        reports["load_report"], args.arm_dir, args.load_verdict, args.load_exit)
    doc["load_gate"] = {"verdict": verdict, "exit_code": exit_code}
    if verdict is None:
        input_errors.append("load_gate verdict missing in report/args")
    if exit_code is None:
        input_errors.append("load_gate exit code missing (report exit_code / arm-dir sidecar / --load-exit)")

    report = reports["load_report"]
    ok, tick_val = _find_key(report, ["tick_p99_ms", "tick_p99"])
    tick_p99 = None
    if ok:
        try:
            tick_p99 = float(tick_val)
        except (TypeError, ValueError):
            pass
    if tick_p99 is None:
        input_errors.append("missing tick_p99_ms in load report")

    # pre_stop_final (before derive: extract_epoch is needed for wall-clock alignment)
    pre_path = args.pre_stop_final or (os.path.join(args.arm_dir, "stack-logs", "pre_stop_final.txt")
                                       if args.arm_dir else "")
    raw_line, fields, line_sha, extract_epoch, line_no, meta_sha, pre_err = parse_pre_stop_file(
        pre_path, args.extract_time)
    if pre_err:
        input_errors.extend(pre_err)
    doc["pre_stop_input"] = {
        "path": pre_path, "line_no": line_no, "line_sha256": line_sha,
        "extract_epoch": extract_epoch, "meta_sha256": meta_sha, "line": raw_line,
    }
    if input_errors:
        doc.update({"ok": False, "input_errors": input_errors, "violations": violations, "rc": 2})
        return doc, 2

    # 错误计数（报告真实字段优先，其次 pre_stop_final ENTRY_TELEMETRY）
    error_counts = {}
    for k in ("fail_count_kick", "given_up", "loaddb_write_error"):
        ok, val = _find_key(report, [k])
        if not ok and k in fields:
            ok, val = True, fields[k]
        if ok:
            try:
                error_counts[k] = float(val)
            except (TypeError, ValueError):
                pass
    for k in ("internal_errors", "conn_lost_steady", "oom_hits"):
        ok, val = _find_key(report, [k])
        if not ok and k == "oom_hits":
            ok, val = _find_key(report, ["oom_hits", "oom"])
        if ok:
            try:
                error_counts[k] = float(val)
            except (TypeError, ValueError):
                pass
    for k in ("fail_count_kick", "given_up", "loaddb_write_error", "internal_errors",
              "conn_lost_steady", "oom_hits"):
        if error_counts.get(k) is None:
            input_errors.append("missing error count: " + k)
    if input_errors:
        doc.update({"ok": False, "input_errors": input_errors, "violations": violations, "rc": 2})
        return doc, 2

    db_details, db_errs = parse_db_details(texts["db_log"])
    if db_errs:
        input_errors.extend(db_errs)
    if arm and N is not None:
        scan_summary, scan_viol, scan_err = stage4_scan_entries(texts["game_log"], arm, N)
        doc["entry_scan"] = scan_summary
        input_errors.extend(scan_err)
        violations.extend(scan_viol)

    # 逐 qid 台账 + 首轮/第二波
    ledger = parse_game_ledger(texts["game_log"], extract_epoch=extract_epoch)
    w1, w2 = ledger["waves"][1], ledger["waves"][2]
    pacing_fields = fields
    tier_n = args.tier_n
    terminal = classify_first_wave_terminal(w1, ledger["no_db_events"], tier_n, pacing_fields)
    if w1["requests"] == 0:
        input_errors.append("no first-wave periodic save requests in game log")
    if w1["t0"] is None or w1["t_end"] is None:
        if w1["requests"] > 0:
            input_errors.append("first-wave timestamps missing (request/reply prefix required)")
    if w2["requests"] > 0 and (w2["t0"] is None or w2["t_end"] is None):
        input_errors.append("second-wave timestamps missing")
    second_wave_missing = (w2["requests"] == 0)

    ts_kind = ledger.get("ts_kind")

    def conv(ts):
        return align_ts_to_epoch(ts, ts_kind, extract_epoch)

    t0_vals = [conv(x) for x in (w1["t0_trigger"], w1["t0_request"]) if x is not None]
    save_details = [d for d in db_details if d.get("ident") == 101 and d.get("ts") is not None]
    t0_db = min((align_ts_to_epoch(d["ts"], d.get("ts_kind"), extract_epoch)
                 for d in save_details), default=None)
    if t0_db is not None:
        t0_vals.append(t0_db)
    first_t0 = min(t0_vals) if t0_vals else None
    first_t_end = conv(w1["t_end"]) if w1["t_end"] is not None else None
    first_duration = (round(first_t_end - first_t0, 6)
                      if first_t0 is not None and first_t_end is not None else None)
    second_t0 = conv(w2["t0"]) if w2["t0"] is not None else None
    second_t_end = conv(w2["t_end"]) if w2["t_end"] is not None else None
    second_duration = (round(second_t_end - second_t0, 6)
                       if second_t0 is not None and second_t_end is not None else None)

    load_metrics, load_detail, load_viol, load_ierr = derive_load_metrics(
        ledger, report, load_stats_rows, db_details, first_t0, first_t_end, extract_epoch)
    input_errors.extend(load_ierr)
    violations.extend(load_viol)
    load_metrics["tick_p99_ms"] = tick_p99
    load_metrics.update(error_counts)
    mif = fields.get("load_admission_in_flight_max")
    if mif is None:
        input_errors.append("missing load_admission_in_flight_max in pre_stop_final ENTRY_TELEMETRY")
    else:
        load_metrics["max_in_flight"] = float(mif)
    doc["load_detail"] = load_detail
    doc["load_metrics_raw"] = dict(load_metrics)

    doc["qid_ledger"] = {
        "first_wave": {
            "requests": w1["requests"], "chars": len(w1["chars"]), "acked": w1["acked"],
            "unacked_qids": w1["unacked_qids"], "duplicate_reply_qids": w1["duplicate_reply_qids"],
            "recog0_qids": w1["recog0_qids"],
            "t0": first_t0, "t0_request": conv(w1["t0_request"]) if w1["t0_request"] is not None else None,
            "t0_trigger": conv(w1["t0_trigger"]) if w1["t0_trigger"] is not None else None,
            "t0_db_earliest_save_sample": t0_db,
            "t_end": first_t_end,
        },
        "second_wave": {
            "present": w2["requests"] > 0,
            "requests": w2["requests"], "chars": len(w2["chars"]), "acked": w2["acked"],
            "unacked_qids": w2["unacked_qids"], "duplicate_reply_qids": w2["duplicate_reply_qids"],
            "recog0_qids": w2["recog0_qids"],
            "t0_second": second_t0, "t_end_second": second_t_end,
            "duration_s": second_duration,
        },
        "first_wave_terminal": terminal,
        "save_burst_duration_s": first_duration,
        "shutdown_events": len(ledger["shutdown_events"]),
        "shutdown_disclosure": {
            "note": "关服请求/触发/应答关系统一归 shutdown，不计入周期 waves 或 pre_stop activity",
            "event_count": len(ledger["shutdown_events"]),
            "kinds": sorted({e["kind"] for e in ledger["shutdown_events"]}),
        },
    }
    if terminal["unterminal"] != 0 or not terminal["all_first_wave_terminal"]:
        violations.append("first_wave_not_all_terminal:unterminal=%d" % terminal["unterminal"])
    if w1["duplicate_reply_qids"]:
        violations.append("first_wave_duplicate_reply_qids")
    if w1["recog0_qids"]:
        violations.append("first_wave_reply_recog0")
    if w2["unacked_qids"]:
        violations.append("second_wave_unacked_qids")
    if w2["duplicate_reply_qids"]:
        violations.append("second_wave_duplicate_reply_qids")
    if w2["recog0_qids"]:
        violations.append("second_wave_reply_recog0")
    if second_wave_missing:
        violations.append("second_wave_missing")

    # 阶段 2/3 固定 off + stage4 telemetry/dbmutil json 判据
    doc["stage2_fixed_off"] = True
    doc["stage3_fixed_off"] = True
    tj = reports["telemetry_json"]
    doc["telemetry_json"] = {"ok": tj.get("ok"), "mode": tj.get("mode"),
                             "input": tj.get("input")}
    if tj.get("ok") is not True:
        violations.append("telemetry_json_not_ok")
    dm = reports["dbmulti_json"]
    dm_ok = bool(dm.get("ok"))
    dm_arm = dm.get("arm")
    expected_dm_arm = "off" if arm == "off" else "on"
    doc["dbmulti_json"] = {"ok": dm_ok, "arm": dm_arm, "line_count": dm.get("line_count"),
                           "min_interval_s": dm.get("min_interval_s"),
                           "violations": dm.get("violations", [])}
    if not dm_ok:
        violations.append("dbmulti_json_not_ok")
    if dm_arm and dm_arm != expected_dm_arm:
        violations.append("dbmulti_json_arm_mismatch:%s!=%s" % (dm_arm, expected_dm_arm))
    if arm == "off" and (dm.get("line_count") or 0) != 0:
        violations.append("dbmulti_off_nonzero_lines")
    if arm != "off" and (dm.get("line_count") or 0) < 1:
        violations.append("dbmulti_on_no_periodic_lines")

    db6 = reports["db6000_json"]
    doc["db6000"] = {
        "ok": db6.get("ok"),
        "save_p95": db6.get("save_p95"),
        "save_p50": db6.get("save_p50"),
        "weighted_estimate": db6.get("weighted_estimate"),
    }
    t_save_ms = None
    we = db6.get("weighted_estimate") or {}
    if isinstance(we.get("mean_ms"), (int, float)):
        t_save_ms = float(we["mean_ms"])
    if db6.get("ok") is not True:
        violations.append("db6000_json_not_ok")
    if not ((db6.get("save_p95") or {}).get("pass") is True):
        violations.append("db6000_p95_gate_fail")
    if not ((db6.get("save_p50") or {}).get("pass") is True):
        violations.append("db6000_p50_gate_fail")
    if t_save_ms is None:
        input_errors.append("db6000_json missing weighted_estimate.mean_ms")

    # pre_stop_final 组合判据
    ledger_unterminal = terminal["unterminal"]
    if w2["unacked_qids"]:
        ledger_unterminal += len(w2["unacked_qids"])
    pre_doc, pre_viol = build_pre_stop_verdict(
        fields, {"ok": True, "input": {}}, line_sha, ledger["activity_events"], extract_epoch,
        ledger_unterminal)
    if arm and N is not None:
        st_doc, st_viol = validate_stage4_pre_stop(fields, raw_line, arm, N)
        doc["stage4_pre_stop"] = st_doc
        pre_viol.extend(st_viol)
    if meta_sha and meta_sha != line_sha:
        pre_viol.append("pre_stop_final_meta_sha_mismatch")
        pre_doc["ok"] = False
    doc["pre_stop_final"] = pre_doc
    violations.extend(pre_viol)

    # watchdog
    watch_doc = {"samples": len(watch_rows)}
    if not watch_rows:
        input_errors.append("watch_ndjson has no samples")
    else:
        free_vals = [r.get("freeMB") for r in watch_rows if isinstance(r.get("freeMB"), (int, float))]
        ext_vals = [r.get("external_compile") for r in watch_rows
                    if isinstance(r.get("external_compile"), (int, float))]
        low_vals = [r.get("low_1536_sec") for r in watch_rows
                    if isinstance(r.get("low_1536_sec"), (int, float))]
        watch_doc.update({
            "min_freeMB": min(free_vals) if free_vals else None,
            "warn_lt_2500_samples": sum(1 for x in free_vals if x < 2500),
            "low_1536_max_sec": max(low_vals) if low_vals else None,
            "external_compile_max": max(ext_vals) if ext_vals else None,
        })
        trigger = None
        if args.watch_ndjson:
            trigger = os.path.join(os.path.dirname(os.path.abspath(args.watch_ndjson)),
                                   "watch.trigger.json")
        watch_doc["trigger_present"] = bool(trigger and os.path.exists(trigger))
        if watch_doc["external_compile_max"] is None:
            input_errors.append("watch_ndjson missing external_compile")
        elif watch_doc["external_compile_max"] > 0:
            violations.append("watchdog_external_compile_gt0")
        if watch_doc["low_1536_max_sec"] is not None and watch_doc["low_1536_max_sec"] >= 30:
            violations.append("watchdog_free_lt1536_ge30s")
        if watch_doc["trigger_present"]:
            violations.append("watchdog_trigger_present")
    doc["watchdog"] = watch_doc

    # MySQL 稳态分析：稳态窗自动派生（ramp 完成→T0_first），或显式 --steady-start/--steady-end
    steady_start = parse_iso_time(args.steady_start) if getattr(args, "steady_start", None) else None
    steady_end = parse_iso_time(args.steady_end) if getattr(args, "steady_end", None) else None
    sw = (load_detail.get("steady_window") or {})
    if steady_start is None and sw.get("start_epoch") is not None:
        steady_start = sw["start_epoch"]
    if steady_end is None and sw.get("end_epoch") is not None:
        steady_end = sw["end_epoch"]
    mysql_doc, mysql_inerr = analyze_mysql(mysql_rows, arm or "off", None, steady_start, steady_end)
    input_errors.extend(mysql_inerr)

    # on 臂基线（off 臂实际 arm-metrics.json 输出形状：metrics.burst_load_rate / top-level save_burst_duration_s）
    baseline = None
    if arm != "off":
        base_path = getattr(args, "baseline_metrics", None)
        if not base_path and args.arm_dir:
            cand = os.path.abspath(os.path.join(args.arm_dir, "..", "arm-off", "arm-metrics.json"))
            if os.path.isfile(cand):
                base_path = cand
        if base_path:
            try:
                baseline = _load_json(base_path)
            except (OSError, json.JSONDecodeError) as ex:
                input_errors.append("baseline metrics load failed: %s" % ex)
        else:
            input_errors.append("baseline metrics missing for on arm (%s)" % arm)
    gain = None
    gain_inputs = None
    if arm != "off" and baseline is not None and not input_errors:
        base_metrics = baseline.get("metrics") if isinstance(baseline.get("metrics"), dict) else {}
        base_burst = base_metrics.get("burst_load_rate", baseline.get("burst_load_rate"))
        base_dur = baseline.get("save_burst_duration_s", base_metrics.get("save_burst_duration_s"))
        if base_dur is None and isinstance(baseline.get("qid_ledger"), dict):
            base_dur = baseline["qid_ledger"].get("save_burst_duration_s")
        cur_burst = load_metrics.get("burst_load_rate")
        if base_dur is None or base_burst is None or first_duration is None or cur_burst is None:
            input_errors.append("baseline/current metrics missing save_burst_duration_s or burst_load_rate")
        else:
            gain = (first_duration < float(base_dur)) and (float(cur_burst) >= float(base_burst))
            mysql_doc["baseline"] = {"save_burst_duration_s": float(base_dur),
                                     "burst_load_rate": float(base_burst)}
            gain_inputs = (float(first_duration), float(base_dur),
                           float(cur_burst), float(base_burst))
    sat_arm = "off" if arm == "off" else "on"
    sat = compute_mysql_saturation(sat_arm, mysql_doc.get("cpu_avg_steady"),
                                   mysql_doc.get("lock_wait_rising"), gain)
    mysql_doc["throughput_gain"] = gain
    mysql_doc["no_throughput_gain"] = None if gain is None else (not gain)
    mysql_doc["saturation"] = sat
    if sat.get("fail_closed"):
        violations.append("mysql_cpu_samples_missing_fail_closed")
    elif sat.get("mysql_saturated"):
        violations.append("mysql_saturated")
    if arm != "off" and gain is False and gain_inputs is not None:
        _b, _a, _bb, _ab = gain_inputs
        violations.append(
            "throughput_gain_false:B=%.6f,A=%.6f,burst_B=%.6f,burst_A=%.6f"
            % (_b, _a, _bb, _ab))
    doc["mysql"] = mysql_doc

    # 规范化输出 metrics（供 on 臂基线读取；P1-3）
    canonical_metrics = {
        "load_steady_rate": load_metrics.get("load_steady_rate"),
        "burst_load_rate": load_metrics.get("burst_load_rate"),
        "max_no_reply_gap_s": load_metrics.get("max_no_reply_gap_s"),
        "load_p95_ms": load_metrics.get("load_p95_ms"),
        "T_load_s": load_metrics.get("T_load_s"),
        "max_in_flight": load_metrics.get("max_in_flight"),
        "tick_p99_ms": load_metrics.get("tick_p99_ms"),
        "fail_count_kick": load_metrics.get("fail_count_kick"),
        "given_up": load_metrics.get("given_up"),
        "loaddb_write_error": load_metrics.get("loaddb_write_error"),
        "internal_errors": load_metrics.get("internal_errors"),
        "conn_lost_steady": load_metrics.get("conn_lost_steady"),
        "oom_hits": load_metrics.get("oom_hits"),
        "save_burst_duration_s": first_duration,
        "second_wave_duration_s": second_duration,
    }
    doc["metrics"] = canonical_metrics
    doc["save_burst_duration_s"] = first_duration
    doc["burst_load_rate"] = load_metrics.get("burst_load_rate")

    if input_errors:
        doc.update({"ok": False, "input_errors": input_errors,
                    "violations": sorted(set(violations)), "rc": 2})
        return doc, 2
    if t_save_ms is not None:
        violations.extend(judge_metrics(
            verdict, exit_code, load_metrics, t_save_ms, first_duration, second_duration, sat))
    doc["budget_check"] = {
        "lambda_load": LAMBDA_LOAD, "lambda_save": round(LAMBDA_SAVE, 6),
        "T_load_s": load_metrics.get("T_load_s"),
        "T_save_ms": t_save_ms,
        "budget": round(LAMBDA_LOAD * float(load_metrics["T_load_s"]) +
                        LAMBDA_SAVE * (t_save_ms / 1000.0), 6)
        if t_save_ms is not None and load_metrics.get("T_load_s") is not None else None,
        "limit": BUDGET_LIMIT,
    }
    violations = sorted(set(violations))
    doc.update({
        "ok": not violations,
        "violations": violations,
        "rc": 0 if not violations else 1,
    })
    return doc, doc["rc"]

def _make_telemetry_line(pacing_overrides=None, extra=None, mc=False):
    base = {
        "pacing_enqueued_total": 0, "pacing_new_total": 0, "pacing_coalesced_total": 0,
        "pacing_sends_total": 0, "pacing_bypass_sends_total": 0, "pacing_send_fail_total": 0,
        "pacing_disconnected_total": 0, "pacing_discarded_no_db_total": 0,
        "pacing_superseded_total": 0, "pacing_deferred_to_waiting_total": 0,
        "pacing_shutdown_drained_total": 0, "pacing_pending_current": 0,
        "pacing_pending_bytes_current": 0, "pacing_pending_tokens_current": 0,
        "pacing_dispatch_delay_ms_max": 100, "pacing_warn_30s_total": 0,
        "reply_in_flight": 0, "db_write_pending": 0,
        "fail_count_kick": 0, "given_up": 0, "loaddb_write_error": 0,
        "load_admission_in_flight_max": 8, "load_admission_in_flight_current": 0,
        "load_admission_wait_ms_max": 0, "reply_dropped_at_shutdown": 0,
        "load_admission_disconnected_kicks_total": 0,
    }
    if mc:
        for k in MULTICONN_FIELDS:
            base[k] = 0
        base["multiconn_links_configured"] = 2
        base["multiconn_links_connected_current"] = 2
    if pacing_overrides:
        base.update(pacing_overrides)
    if extra:
        base.update(extra)
    kv = " ".join("%s=%d" % (k, base[k]) for k in base)
    return "12:09:00.000 [INF] ENTRY_TELEMETRY svc=game-svr enter_ok=4 " + kv


def _write_json(path, obj):
    with open(path, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(obj, fh, ensure_ascii=False, indent=2)
        fh.write("\n")


def _write_text(path, text):
    with open(path, "w", encoding="utf-8", newline="\n") as fh:
        fh.write(text)


def selftest() -> int:
    import tempfile
    checks = []

    def chk(name, cond):
        checks.append((name, bool(cond)))

    # ---- arm/n CLI mapping ----
    for n_val, arm_exp, n_exp in ((1, "off", 1), (2, "n2", 2), (4, "n4", 4)):
        _, _, err = resolve_arm_n(argparse.Namespace(arm=None, n=n_val))
        a, n, err2 = resolve_arm_n(argparse.Namespace(arm=None, n=n_val))
        chk("resolve --n %d => arm %s" % (n_val, arm_exp), err is None and a == arm_exp and n == n_exp)
    _, _, err_mm = resolve_arm_n(argparse.Namespace(arm="n2", n=4))
    chk("resolve arm/n mismatch => input error", bool(err_mm))
    a2, n2v, err_a = resolve_arm_n(argparse.Namespace(arm="n4", n=None))
    chk("resolve --arm n4 => N=4", err_a is None and n2v == 4)

    # ---- 纯函数：MySQL 饱和真值表 ----
    s1 = compute_mysql_saturation("on", 85.0, False, True)
    chk("mysql sat: cpu=85 alone => saturated", s1["mysql_saturated"] is True and s1["cpu_saturated"])
    s2 = compute_mysql_saturation("on", 84.9, True, False)
    chk("mysql sat: cpu=84.9 + lock rising + no gain => saturated", s2["mysql_saturated"] is True)
    s3 = compute_mysql_saturation("on", 84.9, True, True)
    chk("mysql sat: lock rising + gain => not saturated", s3["mysql_saturated"] is False)
    s4 = compute_mysql_saturation("on", 50.0, False, None)
    chk("mysql sat: low cpu + no lock => not saturated", s4["mysql_saturated"] is False)
    s5 = compute_mysql_saturation("on", None, True, False)
    chk("mysql sat: missing cpu => fail_closed", s5["fail_closed"] is True and s5["mysql_saturated"] is None)
    s6 = compute_mysql_saturation("off", 84.9, True, True)
    chk("mysql sat: off arm lock alone not saturated", s6["mysql_saturated"] is False)
    table_ok = True
    for cpu in (85.0, 84.9):
        for lock in (True, False):
            for gain in (True, False):
                got = compute_mysql_saturation("on", cpu, lock, gain)["mysql_saturated"]
                want = (cpu >= 85.0) or (lock and not gain)
                if bool(got) != bool(want):
                    table_ok = False
    chk("mysql sat: exhaustive 2x2x2 truth table matches boolean formula", table_ok)

    # ---- 纯函数：硬门边界 ----
    good_m = {
        "load_steady_rate": 6.0, "burst_load_rate": 6.0, "max_no_reply_gap_s": 9.999,
        "load_p95_ms": 2000.0, "tick_p99_ms": 200.0, "T_load_s": 0.001,
        "max_in_flight": 2000.0, "fail_count_kick": 0, "given_up": 0,
        "loaddb_write_error": 0, "internal_errors": 0, "conn_lost_steady": 0, "oom_hits": 0,
    }
    good_sat = compute_mysql_saturation("on", 50.0, False, True)
    chk("judge: exact boundaries pass", judge_metrics("GREEN", 0, good_m, 100.0, 599.999, 599.999, good_sat) == [])
    for label, mut in (
        ("steady 5.999", {"load_steady_rate": 5.999}),
        ("gap 10.0", {"max_no_reply_gap_s": 10.0}),
        ("load p95 2000.1", {"load_p95_ms": 2000.1}),
        ("tick p99 200.1", {"tick_p99_ms": 200.1}),
        ("in_flight 2001", {"max_in_flight": 2001}),
    ):
        bad = dict(good_m, **mut)
        chk("judge: %s fail" % label, judge_metrics("GREEN", 0, bad, 100.0, 1.0, 1.0, good_sat) != [])
    chk("judge: first duration 600.0 fail (must <600)",
        judge_metrics("GREEN", 0, good_m, 100.0, 600.0, 1.0, good_sat) != [])
    chk("judge: second duration 600.0 fail",
        judge_metrics("GREEN", 0, good_m, 100.0, 1.0, 600.0, good_sat) != [])
    chk("judge: budget >1 fail",
        judge_metrics("GREEN", 0, good_m, 300000.0, 1.0, 1.0, good_sat) != [])
    chk("judge: verdict RED fail", judge_metrics("RED", 0, good_m, 100.0, 1.0, 1.0, good_sat) != [])
    chk("judge: exit=1 fail", judge_metrics("GREEN", 1, good_m, 100.0, 1.0, 1.0, good_sat) != [])

    # ---- 台账：首轮/第二波、逐 qid、终态分类、生产 trigger/no_db、shutdown 两遍排除 ----
    def game_log_for(requests, replies, extra=""):
        ls = []
        for item in requests:
            t, chr_, qid = item[:3]
            ls.append("%s [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:%s queryId=%d 记录 10 字节 link=0"
                      % (t, chr_, qid))
        for t, qid, chr_, recog in replies:
            ls.append("%s [INF] 存档应答 queryId=%d ChrName=%s Ident=1102 Recog=%d" % (t, qid, chr_, recog))
        if extra:
            ls.append(extra)
        return "\n".join(ls) + "\n"

    reqs = [
        ("12:00:00.000", "dbot0", 1), ("12:00:00.100", "dbot1", 2),
        ("12:00:00.200", "dbot2", 3), ("12:00:00.300", "dbot3", 4),
        ("12:10:00.000", "dbot0", 11), ("12:10:00.100", "dbot1", 12),
        ("12:10:00.200", "dbot2", 13), ("12:10:00.300", "dbot3", 14),
    ]
    reps = [
        ("12:00:00.500", 1, "dbot0", 1), ("12:00:00.600", 2, "dbot1", 1),
        ("12:00:00.700", 3, "dbot2", 1), ("12:00:00.800", 4, "dbot3", 1),
        ("12:10:00.500", 11, "dbot0", 1), ("12:10:00.600", 12, "dbot1", 1),
        ("12:10:00.700", 13, "dbot2", 1), ("12:10:00.800", 14, "dbot3", 1),
    ]
    good_game = game_log_for(reqs, reps)
    led = parse_game_ledger(good_game)
    w1, w2 = led["waves"][1], led["waves"][2]
    chk("ledger: first/second wave split + T0/T0_second",
        w1["requests"] == 4 and w1["acked"] == 4 and w2["requests"] == 4 and w2["acked"] == 4
        and w1["t0"] == 12 * 3600 and w2["t0"] == 12 * 3600 + 600
        and abs((w1["t_end"] - w1["t0"]) - 0.8) < 1e-6
        and abs((w2["t_end"] - w2["t0"]) - 0.8) < 1e-6)
    term = classify_first_wave_terminal(w1, [], 4, {})
    chk("ledger: 4/4 sent+acked terminal", term["all_first_wave_terminal"] and term["terminal_total"] == 4)

    led_miss = parse_game_ledger(game_log_for(reqs, [r for r in reps if r[1] != 4]))
    t_miss = classify_first_wave_terminal(led_miss["waves"][1], [], 4, {})
    chk("ledger: missing reply -> unterminal=1",
        t_miss["unterminal"] == 1 and t_miss["counts"]["sent_unacked"] == 1)
    dup_game = game_log_for(reqs[:4], reps[:4] + [("12:00:00.900", 1, "dbot0", 1)])
    led_dup = parse_game_ledger(dup_game)
    chk("ledger: duplicate reply qid detected",
        led_dup["waves"][1]["duplicate_reply_qids"] == [1])
    few_reqs = [("12:00:00.000", "dbot0", 21)]
    few_reps = [("12:00:00.500", 21, "dbot0", 1)]
    extra_nodb = "12:00:00.100 [INF] 周期存档节流：DB 链路未装配 ⇒ 跳过 ChrName:dbot1（未落库）"
    led_few = parse_game_ledger(game_log_for(few_reqs, few_reps, extra_nodb))
    chk("ledger: production no_db regex captures chr without （未落库）",
        [e["chr"] for e in led_few["no_db_events"]] == ["dbot1"])
    term_few = classify_first_wave_terminal(
        led_few["waves"][1], led_few["no_db_events"], 4,
        {"pacing_coalesced_total": 1, "pacing_superseded_total": 1,
         "pacing_discarded_no_db_total": 1})
    chk("ledger: coalesced/superseded/no_db terminal categories",
        term_few["counts"]["sent_acked"] == 1 and term_few["counts"]["no_db_skipped"] == 1
        and term_few["counts"]["coalesced_aggregate"] == 1
        and term_few["counts"]["superseded_aggregate"] == 1
        and term_few["terminal_total"] == 4 and term_few["unterminal"] == 0
        and term_few["all_first_wave_terminal"])
    term_un = classify_first_wave_terminal(led_few["waves"][1], led_few["no_db_events"], 4, {})
    chk("ledger: missing terminal evidence -> unterminal>0",
        term_un["unterminal"] == 2 and not term_un["all_first_wave_terminal"])

    # P2-1 生产 trigger 带 ms，且 T0=最早 trigger/request
    prod_game = "\n".join([
        "12:00:00.000 [INF] 周期存档触发（SaveHumanRcdTime=600000ms）ChrName=dbot0",
        "12:00:00.100 [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot0 queryId=1 记录 1 字节 link=0",
        "12:00:00.500 [INF] 存档应答 queryId=1 ChrName=dbot0 Ident=1102 Recog=1",
        "12:00:00.600 [INF] 周期存档节流：DB 链路未装配 ⇒ 跳过 ChrName:dbot2（未落库）",
    ]) + "\n"
    led_prod = parse_game_ledger(prod_game)
    pw = led_prod["waves"][1]
    chk("production trigger(ms) parsed; no_db chr clean; T0 uses trigger/request earliest",
        any(e["kind"] == "trigger" for e in led_prod["events"])
        and pw["t0_trigger"] == 12 * 3600 and pw["t0_request"] == 12 * 3600 + 0.1
        and pw["t0"] == 12 * 3600
        and [e["chr"] for e in led_prod["no_db_events"]] == ["dbot2"])

    # P1-2 正常格式关服请求须由后续关服触发 qid 两遍排除
    shut_game = "\n".join([
        "12:00:00.000 [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot0 queryId=1 记录 1 字节 link=0",
        "12:00:00.500 [INF] 存档应答 queryId=1 ChrName=dbot0 Ident=1102 Recog=1",
        "12:20:00.000 [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot1 queryId=2 记录 1 字节 link=0",
        "12:20:00.001 [INF] 关服存档触发 ChrName:dbot1 queryId=2",
        "12:20:00.100 [INF] 关服存档应答 queryId=2 ChrName=dbot1 Ident=1102 Recog=1",
    ]) + "\n"
    led_shut = parse_game_ledger(shut_game)
    chk("shutdown normal-format request excluded from waves/activity",
        led_shut["waves"][1]["requests"] == 1 and led_shut["waves"][2]["requests"] == 0
        and any(e["kind"] == "shutdown_request" and e["qid"] == 2 for e in led_shut["events"])
        and not any(e["kind"] == "request" and e["qid"] == 2 for e in led_shut["events"])
        and all(e["qid"] != 2 for e in led_shut["activity_events"] if e.get("qid") is not None))

    # 提取时刻之后的普通存档段（无配对关服触发）亦统一归 post_extract_save（P1-2 双保险）
    post_game = "\n".join([
        "12:00:00.000 [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot0 queryId=1 记录 1 字节 link=0",
        "12:00:00.500 [INF] 存档应答 queryId=1 ChrName=dbot0 Ident=1102 Recog=1",
        "12:20:00.000 [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot1 queryId=9 记录 1 字节 link=0",
    ]) + "\n"
    led_pe = parse_game_ledger(post_game, extract_epoch=datetime(2026, 12, 16, 12, 10).timestamp())
    chk("post-extract normal save segment -> post_extract_save, excluded from waves/activity",
        led_pe["waves"][1]["requests"] == 1 and led_pe["waves"][2]["requests"] == 0
        and any(e["kind"] == "post_extract_save" and e["qid"] == 9 for e in led_pe["events"])
        and all(e.get("qid") != 9 for e in led_pe["activity_events"]))

    # ---- pre_stop_final 组合判据（含仅变化打印/末行早于退出/最近5s仅trigger）----
    line = _make_telemetry_line()
    sha = hashlib.sha256(line.encode("utf-8")).hexdigest()
    pj = {"ok": True, "mode": "on", "input": {"line_sha256": sha}, "fields": {}}
    act = [e for e in led["activity_events"]]
    ext_epoch = datetime(2026, 12, 16, 12, 10, 10).timestamp()
    pre_doc, pre_v = build_pre_stop_verdict(parse_telemetry_line(line), pj, sha, act, ext_epoch, 0)
    chk("pre_stop combo: line older than exit + gap>=5s + unterminal=0 => pass",
        pre_doc["ok"] and not pre_v and pre_doc["recent_activity_ok"])
    act_recent = act + [{"ts": 12 * 3600 + 10 * 60 + 8, "ts_kind": "sod", "kind": "reply"}]
    pre_doc2, pre_v2 = build_pre_stop_verdict(parse_telemetry_line(line), pj, sha, act_recent, ext_epoch, 0)
    chk("pre_stop combo: save activity within 5s => reject",
        not pre_doc2["ok"] and any("recent_save_activity_within_5s" in x for x in pre_v2))
    act_trig = act + [{"ts": 12 * 3600 + 10 * 60 + 6, "ts_kind": "sod", "kind": "trigger"}]
    pre_doc_t, pre_v_t = build_pre_stop_verdict(parse_telemetry_line(line), pj, sha, act_trig, ext_epoch, 0)
    chk("pre_stop combo: recent activity trigger-only within 5s => reject",
        not pre_doc_t["ok"] and any("recent_save_activity_within_5s" in x for x in pre_v_t))
    # shutdown request after extract must not be activity
    shut_ext = datetime(2026, 12, 16, 12, 15, 10).timestamp()  # shutdown at 12:20 > extract => gap negative if counted
    pre_doc_s, pre_v_s = build_pre_stop_verdict(
        parse_telemetry_line(line), pj, sha, led_shut["activity_events"], shut_ext, 0)
    chk("pre_stop combo: post-extract normal-format shutdown request excluded from activity",
        pre_doc_s["recent_activity_gap_s"] is not None and pre_doc_s["recent_activity_gap_s"] > 5
        and not any("after_pre_stop" in x or "within_5s" in x for x in pre_v_s))
    pre_doc3, pre_v3 = build_pre_stop_verdict(parse_telemetry_line(line), pj, sha, act, ext_epoch, 1)
    chk("pre_stop combo: unterminal>0 => reject",
        not pre_doc3["ok"] and any("qid_ledger_unterminal" in x for x in pre_v3))
    bad_line = _make_telemetry_line({"pacing_pending_current": 1})
    bad_sha = hashlib.sha256(bad_line.encode("utf-8")).hexdigest()
    pre_doc4, _ = build_pre_stop_verdict(
        parse_telemetry_line(bad_line), {"ok": True, "mode": "on", "input": {"line_sha256": bad_sha}},
        bad_sha, act, ext_epoch, 0)
    chk("pre_stop combo: pending nonzero => reject", not pre_doc4["ok"])
    pre_doc5, pre_v5 = build_pre_stop_verdict(
        parse_telemetry_line(line), {"ok": True, "mode": "on", "input": {"line_sha256": "0" * 64}},
        sha, act, ext_epoch, 0)
    chk("pre_stop combo: pacing json sha mismatch => reject",
        not pre_doc5["ok"] and any("sha_mismatch" in x for x in pre_v5))

    # ---- R-F3 MySQL 稳态窗/覆盖率/稀释单测 ----
    def mk_mysql_rows(specs):
        out = []
        for t, cpu, lw, lc, pl in specs:
            out.append({"t": t, "cpu_pct": cpu,
                        "global_status": {"Innodb_row_lock_waits": lw,
                                          "Innodb_row_lock_current_waits": lc},
                        "processlist": {"lock_wait_state_rows": pl}})
        return out

    st0 = datetime(2026, 12, 16, 12, 0, 1).timestamp()
    en0 = datetime(2026, 12, 16, 12, 5, 0).timestamp()
    rows_dil = mk_mysql_rows([
        ("2026-12-16T11:59:00+08:00", 10.0, 0, 0, 0),   # pre-steady low CPU must be excluded
        ("2026-12-16T12:01:00+08:00", 90.0, 0, 0, 0),
        ("2026-12-16T12:02:00+08:00", 90.0, 0, 0, 0),
    ])
    doc_m, err_m = analyze_mysql(rows_dil, "on", None, st0, en0)
    chk("mysql steady: pre-steady low CPU not diluting steady avg (avg=90)",
        not err_m and doc_m["cpu_avg_steady"] == 90.0 and doc_m["steady_rows"] == 2
        and compute_mysql_saturation("on", doc_m["cpu_avg_steady"], doc_m["lock_wait_rising"], True)["mysql_saturated"])
    rows_empty = mk_mysql_rows([("2026-12-16T11:59:00+08:00", 10.0, 0, 0, 0)])
    doc_e, err_e = analyze_mysql(rows_empty, "on", None, st0, en0)
    chk("mysql steady: empty steady window => fail-closed input error",
        bool(err_e) and doc_e["steady_rows"] == 0 and doc_e["fail_closed"])
    rows_cov = mk_mysql_rows([
        ("2026-12-16T12:01:00+08:00", 90.0, 0, 0, 0),
        ("2026-12-16T12:02:00+08:00", None, 0, 0, 0),
        ("2026-12-16T12:03:00+08:00", None, 0, 0, 0),
        ("2026-12-16T12:04:00+08:00", None, 0, 0, 0),
    ])
    doc_c, err_c = analyze_mysql(rows_cov, "on", None, st0, en0)
    chk("mysql steady: cpu coverage <0.8 => fail-closed input error",
        bool(err_c) and any("cpu coverage" in e for e in err_c) and doc_c["fail_closed"])
    rows_lock = mk_mysql_rows([
        ("2026-12-16T12:01:00+08:00", 50.0, 5, 1, 0),
        ("2026-12-16T12:02:00+08:00", 50.0, 5, 0, 2),
        ("2026-12-16T12:03:00+08:00", 50.0, 5, 1, 2),
    ])
    doc_l, err_l = analyze_mysql(rows_lock, "on", None, st0, en0)
    chk("mysql lock: current_waits not sustained (no consecutive two >0) + pl rising any-step",
        not err_l and not doc_l["lock_evidence"]["innodb_row_lock_current_waits_sustained_positive"]
        and doc_l["lock_wait_rising"] is True)

    # ---- 端到端 CLI：真实 report.json 形状 + load_stats.ndjson + 真实触发/no_db/load 日志 ----
    with tempfile.TemporaryDirectory(prefix="dbsrv_ab_metrics_") as td:
        arm_on = os.path.join(td, "arm-on")
        arm_off = os.path.join(td, "arm-off")
        stack = os.path.join(arm_on, "stack-logs")
        tier = os.path.join(arm_on, "out-t2000", "tier-2000")
        os.makedirs(stack)
        os.makedirs(tier)
        os.makedirs(arm_off)

        # game log: ramp load replies (2), steady load replies ~6.25/s, first save wave 4 chars,
        # burst load replies ~6.25/s, second save wave 4 chars; extract at 12:15:10.
        def sod(sec):
            hh = int(sec // 3600) % 24
            mm = int((sec % 3600) // 60)
            ss = int(sec % 60)
            ms = int(round((sec - int(sec)) * 1000))
            if ms >= 1000:
                ss += 1
                ms -= 1000
            return "%02d:%02d:%02d.%03d" % (hh, mm, ss, ms)

        base = 12 * 3600
        gl = []
        load_qid = 10000
        # ramp replies at 12:00:00.000 and 12:00:00.100 (ramp_target=2)
        for off in (0.0, 0.1):
            gl.append("%s [INF] 收到角色数据 queryId=%d Ident=1100 Recog=1" % (sod(base + off), load_qid))
            load_qid += 1
        # steady load replies 12:00:01.000 .. 12:04:59.x @0.16s
        t = base + 1.0
        while t < base + 300.0:
            gl.append("%s [INF] 收到角色数据 queryId=%d Ident=1100 Recog=1" % (sod(t), load_qid))
            load_qid += 1
            t += 0.16
        # first wave save: triggers at 12:05:00.000..0.003 (characters), requests +0.1, replies +0.5
        for i in range(4):
            gl.append("%s [INF] 周期存档触发（SaveHumanRcdTime=600000ms）ChrName=dbot%d"
                      % (sod(base + 300.0 + i * 0.001), i))
            gl.append("%s [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot%d queryId=%d 记录 100 字节 link=0"
                      % (sod(base + 300.1 + i * 0.1), i, 2000 + i))
        for i in range(4):
            gl.append("%s [INF] 存档应答 queryId=%d ChrName=dbot%d Ident=1102 Recog=1"
                      % (sod(base + 300.5 + i * 0.1), 2000 + i, i))
        # burst load replies 12:05:00.2 .. 12:06:00.0 @0.16s
        t = base + 300.2
        while t <= base + 360.0:
            gl.append("%s [INF] 收到角色数据 queryId=%d Ident=1100 Recog=1" % (sod(t), load_qid))
            load_qid += 1
            t += 0.16
        # second wave save at 12:15:00.000.. (extract 12:15:10 -> gap 9.2s)
        for i in range(4):
            gl.append("%s [INF] 周期存档触发（SaveHumanRcdTime=600000ms）ChrName=dbot%d"
                      % (sod(base + 900.0 + i * 0.001), i))
            gl.append("%s [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot%d queryId=%d 记录 100 字节 link=0"
                      % (sod(base + 900.1 + i * 0.1), i, 2100 + i))
        for i in range(4):
            gl.append("%s [INF] 存档应答 queryId=%d ChrName:dbot%d Ident=1102 Recog=1"
                      % (sod(base + 900.5 + i * 0.1), 2100 + i, i))
        game_path_on = os.path.join(stack, "game-svr.out.log")
        game_path_off = os.path.join(stack, "game-svr-off.out.log")
        mc_mid = _make_telemetry_line({"pacing_pending_tokens_current": 3}, mc=True)
        mc_final = _make_telemetry_line(mc=True)
        off_entry = ("12:09:00.000 [INF] ENTRY_TELEMETRY svc=game-svr enter_ok=4 "
                     "reply_in_flight=0 db_write_pending=0 pacing_pending_current=0 "
                     "pacing_pending_bytes_current=0 pacing_pending_tokens_current=0 "
                     "pacing_dispatch_delay_ms_max=100 pacing_warn_30s_total=0 "
                     "pacing_deferred_to_waiting_total=0 reply_dropped_at_shutdown=0 "
                     "load_admission_disconnected_kicks_total=0")
        _write_text(game_path_on, "\n".join(gl + [mc_mid, mc_final]) + "\n")
        _write_text(game_path_off, "\n".join(gl + [off_entry]) + "\n")
        game_path = game_path_on

        # db log: load ident=100 detail samples in burst window (service_ms 50..95)
        dl = []
        for i in range(10):
            dl.append("%s [INF] [DB6000] n=%d conn=1 ident=100 queue_ms=0 service_ms=%d sql_n=10 chr=dbot0 ok=1"
                      % (sod(base + 300.5 + i * 0.2), i + 1, 50 + i * 5))
        db_path = os.path.join(stack, "db-svr.out.log")
        _write_text(db_path, "\n".join(dl) + "\n")

        # pre_stop_final: on arm carries stage4 55 fields; off arm has no stage4 fields
        pre_line = _make_telemetry_line(mc=True)
        pre_line_off = _make_telemetry_line(mc=False)
        line_sha = hashlib.sha256(pre_line.encode("utf-8")).hexdigest()
        pre_path = os.path.join(stack, "pre_stop_final.txt")
        _write_text(pre_path, "# extract_time=2026-12-16T12:15:10+08:00 sha256=%s\n%s\n"
                    % (line_sha, pre_line))
        pre_path_off = os.path.join(stack, "pre_stop_final_off.txt")
        line_sha_off = hashlib.sha256(pre_line_off.encode("utf-8")).hexdigest()
        _write_text(pre_path_off, "# extract_time=2026-12-16T12:15:10+08:00 sha256=%s\n%s\n"
                    % (line_sha_off, pre_line_off))
        # stage4 Q15 telemetry/dbmutil parser outputs
        telemetry_path = os.path.join(arm_on, "telemetry-check.json")
        _write_json(telemetry_path, {"ok": True, "mode": "multiconn",
                                     "input": {"line_sha256": line_sha}, "violations": []})
        telemetry_off_path = os.path.join(arm_off, "telemetry-check.json")
        _write_json(telemetry_off_path, {"ok": True, "mode": "serial",
                                         "input": {"line_sha256": line_sha_off}, "violations": []})
        dbmulti_path = os.path.join(arm_on, "dbmulti-check.json")
        _write_json(dbmulti_path, {"ok": True, "arm": "on", "line_count": 1,
                                   "min_interval_s": None, "violations": []})
        dbmulti_off_path = os.path.join(arm_off, "dbmulti-check.json")
        _write_json(dbmulti_off_path, {"ok": True, "arm": "off", "line_count": 0,
                                       "min_interval_s": None, "violations": []})
        db6_path = os.path.join(arm_on, "db6000-summary.json")
        _write_json(db6_path, {
            "ok": True,
            "save_p95": {"pass": True, "C500_gt_500ms": 0, "N_first_sends": 4},
            "save_p50": {"pass": True, "worst_p50_ms": 50.0},
            "weighted_estimate": {"mean_ms": 100.0, "p50_ms": 80.0, "p95_ms": 180.0,
                                  "total_weight": 400.0, "p50": 80.0, "p95": 180.0},
        })
        # real report.json shape (NO synthetic load metric keys)
        report_path = os.path.join(tier, "report.json")
        _write_json(report_path, {
            "samples": 413965, "samples_total": 423854, "max_ms": 3797, "mean_ms": 77.24,
            "ramp_complete": True, "steady_window_ms": 300000, "peak_login_ok": 4,
            "login_success_pct": 100.0, "conn_refused": 0, "conn_lost": 0,
            "conn_lost_ramp": 0, "conn_lost_steady": 0, "hist_bucket_ms": 1,
            "world_ok": 4, "world_ok_pct": 100.0, "probe_sent": 100,
            "internal_errors": 0, "internal_errors_steady": 0,
            "tick_p50_ms": 63, "tick_p90_ms": 109, "tick_p99_ms": 141,
            "count": 4, "stagger_ms": 20, "hold_sec": 1200,
            "ramp_ms": 45234, "ramp_target": 2, "login_threshold_pct": 95.0,
            "required_fields": {"login_success_pct": 100.0, "internal_errors": 0,
                                "oom_hits": 0},
            "verdict": "GREEN", "fails": [],
        })
        # real load_stats.ndjson shape (with real keys)
        ls_path = os.path.join(tier, "load_stats.ndjson")
        ls_rows = [
            {"t_ms": 1000, "uptime_ms": 0, "spawned": 0, "login_ok": 0, "in_world": 0,
             "act_frames": 0, "good_tick_frames": 0, "probe_sent": 0, "tick_samples": 0,
             "tick_sum_ms": 0, "tick_max_ms": 0, "hist_bucket_ms": 1, "hist": [0] * 202},
            {"t_ms": 6000, "uptime_ms": 5000, "spawned": 4, "login_ok": 2, "in_world": 2,
             "act_frames": 10, "good_tick_frames": 10, "probe_sent": 10, "tick_samples": 10,
             "tick_sum_ms": 100, "tick_max_ms": 20, "hist_bucket_ms": 1, "hist": [0] * 202},
            {"t_ms": 11000, "uptime_ms": 10000, "spawned": 4, "login_ok": 4, "in_world": 4,
             "act_frames": 20, "good_tick_frames": 20, "probe_sent": 20, "tick_samples": 20,
             "tick_sum_ms": 200, "tick_max_ms": 20, "hist_bucket_ms": 1, "hist": [0] * 202},
        ]
        _write_text(ls_path, "\n".join(json.dumps(r) for r in ls_rows) + "\n")
        # real exit sidecar (report.json has no exit_code)
        _write_text(os.path.join(arm_on, "load_gate.exit"), "0\n")
        # optional login_conns real shape
        lc_path = os.path.join(tier, "login_conns.ndjson")
        _write_text(lc_path, json.dumps({"key": "k1", "conn_seq": 1, "login_tick": 100,
                                         "sends": 1, "saw_529": True, "first_resp_ident": 529,
                                         "first_resp_tick": 120}) + "\n")
        # mysql samples: pre-steady low CPU + steady CPU 50 (coverage 100%)
        mysql_path = os.path.join(arm_on, "mysql-sample.ndjson")
        mysql_rows = [
            {"t": "2026-12-16T11:59:00+08:00", "cpu_pct": 10.0,
             "global_status": {"Innodb_row_lock_waits": 0, "Innodb_row_lock_current_waits": 0},
             "processlist": {"lock_wait_state_rows": 0}},
            {"t": "2026-12-16T12:01:00+08:00", "cpu_pct": 50.0,
             "global_status": {"Innodb_row_lock_waits": 0, "Innodb_row_lock_current_waits": 0},
             "processlist": {"lock_wait_state_rows": 0}},
            {"t": "2026-12-16T12:02:00+08:00", "cpu_pct": 50.0,
             "global_status": {"Innodb_row_lock_waits": 0, "Innodb_row_lock_current_waits": 0},
             "processlist": {"lock_wait_state_rows": 0}},
            {"t": "2026-12-16T12:03:00+08:00", "cpu_pct": 50.0,
             "global_status": {"Innodb_row_lock_waits": 0, "Innodb_row_lock_current_waits": 0},
             "processlist": {"lock_wait_state_rows": 0}},
        ]
        _write_text(mysql_path, "\n".join(json.dumps(r) for r in mysql_rows) + "\n")
        watch_path = os.path.join(arm_on, "watch.ndjson")
        _write_text(watch_path, json.dumps({"t": "2026-12-16T12:00:00+08:00", "freeMB": 8000,
                                            "external_compile": 0, "warn": False,
                                            "low_1536_sec": 0}) + "\n")
        out_json = os.path.join(arm_on, "arm-metrics.json")
        args_on = argparse.Namespace(
            arm="n2", n=2, arm_dir=arm_on, game_log=game_path_on, db_log=db_path,
            load_report=report_path, telemetry_json=telemetry_path, dbmulti_json=dbmulti_path,
            db6000_json=db6_path, mysql_ndjson=mysql_path, watch_ndjson=watch_path, json=out_json,
            load_exit=None, load_verdict=None, extract_time=None, tier_n=4,
            baseline_metrics=None, pre_stop_final=pre_path, steady_start=None, steady_end=None,
            load_stats=None, login_conns=None)
        # off baseline: run off arm with real same inputs and save actual output (P1-3)
        args_off = argparse.Namespace(**{**vars(args_on), "arm": "off", "n": 1,
                                         "arm_dir": arm_off, "game_log": game_path_off,
                                         "telemetry_json": telemetry_off_path,
                                         "dbmulti_json": dbmulti_off_path,
                                         "pre_stop_final": pre_path_off, "load_exit": 0,
                                         "json": os.path.join(arm_off, "arm-metrics.json")})
        doc_off, rc_off = full_analyze(args_off)
        _write_json(os.path.join(arm_off, "arm-metrics.json"), doc_off)
        # 让 good on 臂相对 off baseline 有净收益（B=0.8<A=1.2, burst_B>=burst_A），避免
        # 新 L77 净收益 violation 误伤既有 good case；独立 gain=false 正例见下。
        _off_base = _load_json(os.path.join(arm_off, "arm-metrics.json"))
        _off_base["save_burst_duration_s"] = 1.2
        if isinstance(_off_base.get("metrics"), dict):
            _off_base["metrics"]["save_burst_duration_s"] = 1.2
        _write_json(os.path.join(arm_off, "arm-metrics.json"), _off_base)
        chk("CLI off baseline actual output rc=0 (metrics canonical)", rc_off == 0 and doc_off["ok"]
            and doc_off["metrics"]["burst_load_rate"] >= 6.0)

        doc, rc = full_analyze(args_on)
        chk("CLI on good case (real report shape + load_stats auto sibling) rc=0",
            rc == 0 and doc["ok"] and not doc["violations"])
        chk("CLI on: real report shape verdict GREEN/exit=0 sidecar",
            doc.get("load_gate") == {"verdict": "GREEN", "exit_code": 0})
        m = doc["metrics"]
        chk("CLI on: independently computed load metrics present",
            m["load_steady_rate"] >= 6.0 and m["burst_load_rate"] >= 6.0
            and 0 <= m["max_no_reply_gap_s"] < 10.0
            and 0 < m["load_p95_ms"] <= 2000.0 and m["T_load_s"] > 0
            and m["max_in_flight"] == 8.0 and m["tick_p99_ms"] == 141.0)
        chk("CLI on: first/second wave + terminal + shutdown exclusion",
            doc["qid_ledger"]["first_wave_terminal"]["terminal_total"] == 4
            and doc["qid_ledger"]["second_wave"]["requests"] == 4
            and abs(doc["qid_ledger"]["save_burst_duration_s"] - 0.8) < 1e-6)
        chk("CLI on: load_stats ramp anchor + real report shape",
            doc["load_detail"]["load_stats"]["ramp_row_login_ok"] == 2
            and doc["load_detail"]["steady_window"]["load_replies"] > 0)
        chk("CLI on: baseline read from actual off arm-metrics.json",
            doc["mysql"]["throughput_gain"] is not None and "baseline" in doc["mysql"])
        chk("CLI on: gain=true no throughput_gain_false violation",
            doc["mysql"]["throughput_gain"] is True
            and not any(v.startswith("throughput_gain_false") for v in doc["violations"]))
        chk("CLI off arm: baseline/net-gain not judged",
            doc_off["mysql"]["throughput_gain"] is None
            and not any(v.startswith("throughput_gain_false") for v in doc_off["violations"]))
        # gain=false on arm (save_B >= save_A, low CPU/no lock) => independent violation + rc1
        bad_base = _load_json(os.path.join(arm_off, "arm-metrics.json"))
        bad_base["save_burst_duration_s"] = 0.000001
        if isinstance(bad_base.get("metrics"), dict):
            bad_base["metrics"]["save_burst_duration_s"] = 0.000001
        bad_base["burst_load_rate"] = 0.0
        if isinstance(bad_base.get("metrics"), dict):
            bad_base["metrics"]["burst_load_rate"] = 0.0
        bad_base_path = os.path.join(arm_on, "bad-baseline.json")
        _write_json(bad_base_path, bad_base)
        args_bad = argparse.Namespace(**{**vars(args_on), "baseline_metrics": bad_base_path})
        doc_bad, rc_bad = full_analyze(args_bad)
        chk("CLI on gain=false => throughput_gain_false violation + rc1",
            rc_bad == 1 and doc_bad["ok"] is False
            and doc_bad["mysql"]["throughput_gain"] is False
            and any(v.startswith("throughput_gain_false:") for v in doc_bad["violations"]))
        chk("CLI on gain=false violation independent of mysql_saturated (low CPU/no lock)",
            "mysql_saturated" not in doc_bad["violations"]
            and doc_bad["mysql"]["saturation"]["mysql_saturated"] is False)
        # gain is None (missing baseline) => input_errors fail-closed rc2, no gain-false violation
        args_nb = argparse.Namespace(**{**vars(args_on),
                                        "baseline_metrics": os.path.join(arm_on, "nope-baseline.json")})
        doc_nb, rc_nb = full_analyze(args_nb)
        chk("CLI on missing baseline => gain None input_errors rc2 (fail-closed)",
            rc_nb == 2 and doc_nb["mysql"]["throughput_gain"] is None
            and any("baseline" in str(e) for e in doc_nb["input_errors"])
            and not any(v.startswith("throughput_gain_false") for v in doc_nb["violations"]))

        # RED verdict / exit !=0 -> rc=1
        bad_report = _load_json(report_path)
        bad_report["verdict"] = "RED"
        bad_report_path = os.path.join(tier, "bad-report.json")
        _write_json(bad_report_path, bad_report)
        args2 = argparse.Namespace(**{**vars(args_on), "load_report": bad_report_path})
        doc2, rc2 = full_analyze(args2)
        chk("CLI RED verdict => rc=1", rc2 == 1 and any("verdict" in v for v in doc2["violations"]))
        args3 = argparse.Namespace(**{**vars(args_on), "load_exit": 1})
        doc3, rc3 = full_analyze(args3)
        chk("CLI exit!=0 => rc=1", rc3 == 1 and any("exit" in v for v in doc3["violations"]))
        # Missing inputs -> rc=2
        args4 = argparse.Namespace(**{**vars(args_on), "mysql_ndjson": os.path.join(arm_on, "nope.ndjson")})
        _, rc4 = full_analyze(args4)
        chk("CLI missing mysql ndjson => rc=2", rc4 == 2)
        args5 = argparse.Namespace(**{**vars(args_on), "load_report": os.path.join(arm_on, "no-report.json")})
        _, rc5 = full_analyze(args5)
        chk("CLI missing load report => rc=2", rc5 == 2)
        args6 = argparse.Namespace(**{**vars(args_on), "load_stats": os.path.join(arm_on, "nope-load-stats.ndjson")})
        doc6, rc6 = full_analyze(args6)
        chk("CLI explicit missing load_stats => rc=2", rc6 == 2 and doc6.get("input_errors"))
        # missing load_admission_in_flight_max -> fail-closed rc2 (keep mc fields on pre line)
        bad_pre = _make_telemetry_line(mc=True).replace("load_admission_in_flight_max=8 ", "")
        bad_pre_sha = hashlib.sha256(bad_pre.encode("utf-8")).hexdigest()
        pre_bad = os.path.join(stack, "pre_stop_final_no_if.txt")
        _write_text(pre_bad, "# extract_time=2026-12-16T12:15:10+08:00 sha256=%s\n%s\n"
                    % (bad_pre_sha, bad_pre))
        args7 = argparse.Namespace(**{**vars(args_on), "pre_stop_final": pre_bad})
        doc7, rc7 = full_analyze(args7)
        chk("CLI missing in_flight field => rc=2 fail-closed",
            rc7 == 2 and any("load_admission_in_flight_max" in e for e in doc7.get("input_errors", [])))
        # telemetry_json / dbmulti_json negative -> rc1 / rc2
        bad_tj = os.path.join(arm_on, "telemetry-bad.json")
        _write_json(bad_tj, {"ok": False, "mode": "multiconn"})
        args_t = argparse.Namespace(**{**vars(args_on), "telemetry_json": bad_tj})
        doc_t, rc_t = full_analyze(args_t)
        chk("CLI telemetry_json ok=false => rc=1",
            rc_t == 1 and any("telemetry_json_not_ok" in v for v in doc_t.get("violations", [])))
        bad_dm = os.path.join(arm_on, "dbmulti-bad.json")
        _write_json(bad_dm, {"ok": False, "arm": "on", "line_count": 0})
        args_dm = argparse.Namespace(**{**vars(args_on), "dbmulti_json": bad_dm})
        doc_dm, rc_dm = full_analyze(args_dm)
        chk("CLI dbmulti_json ok=false => rc=1",
            rc_dm == 1 and any("dbmulti_json_not_ok" in v for v in doc_dm.get("violations", [])))
        args_dm_missing = argparse.Namespace(**{**vars(args_on),
                                                "dbmulti_json": os.path.join(arm_on, "no-dbmulti.json")})
        _, rc_dmm = full_analyze(args_dm_missing)
        chk("CLI missing dbmulti_json => rc=2", rc_dmm == 2)

        # stage4 full-line scan / unit checks
        good_entry = _make_telemetry_line(mc=True)
        mid_bad_cons = _make_telemetry_line(
            {"db_write_pending": 1, "db_pending_link_0": 0}, mc=True)
        sum_bad, viol_bad, err_bad = stage4_scan_entries(
            good_entry + "\n" + mid_bad_cons + "\n" + good_entry + "\n", "n2", 2)
        chk("stage4 scan: mid-line db_write_pending!=sum broken but last good => rc1 violation",
            not err_bad and any("db_write_pending" in v for v in viol_bad)
            and sum_bad["entry_telemetry_lines"] == 3)
        cfg_bad = _make_telemetry_line({"multiconn_links_configured": 1,
                                        "multiconn_links_connected_current": 1}, mc=True)
        _, viol_cfg, _ = stage4_scan_entries(good_entry + "\n" + cfg_bad + "\n" + good_entry + "\n", "n2", 2)
        chk("stage4 scan: middle configured=1 != N=2 => violation",
            any("configured=" in v for v in viol_cfg))
        m4_bad = _make_telemetry_line({"multiconn_link_write_errors_total_2": 1}, mc=True)
        _, viol_m4, _ = stage4_scan_entries(good_entry + "\n" + m4_bad + "\n", "n2", 2)
        chk("stage4 scan: M4 unused link (i>=N) nonzero => violation",
            any("M4_unused_link_nonzero" in v for v in viol_m4))
        plain_entry = ("12:09:00.000 [INF] ENTRY_TELEMETRY svc=game-svr enter_ok=4 "
                       "reply_in_flight=0 db_write_pending=0")
        _, viol_boot, err_boot = stage4_scan_entries(
            plain_entry + "\n" + good_entry + "\n", "n2", 2)
        chk("stage4 scan: bootstrap plain line before first configured==N allowed",
            not err_boot and not viol_boot)
        _, viol_after, _ = stage4_scan_entries(
            good_entry + "\n" + plain_entry + "\n", "n2", 2)
        chk("stage4 scan: plain line after on start => violation",
            any("missing_stage4_fields_after_start" in v for v in viol_after))
        _, viol_off, _ = stage4_scan_entries(good_entry + "\n", "off", 1)
        chk("stage4 scan: off arm with stage4 fields => violation",
            any("off_entry_line" in v for v in viol_off))
        # pre_stop terminal validation
        pe_on = parse_telemetry_line(_make_telemetry_line(mc=True))
        _, v_pe_ok = validate_stage4_pre_stop(pe_on, _make_telemetry_line(mc=True), "n2", 2)
        chk("stage4 pre_stop: good on line passes", not v_pe_ok)
        bad_conn_line = _make_telemetry_line({"multiconn_links_connected_current": 1}, mc=True)
        _, v_pe_conn = validate_stage4_pre_stop(
            parse_telemetry_line(bad_conn_line), bad_conn_line, "n2", 2)
        chk("stage4 pre_stop: connected!=N => violation",
            any("connected=" in v for v in v_pe_conn))
        bad_pend_line = _make_telemetry_line({"db_pending_link_0": 1, "db_write_pending": 0}, mc=True)
        _, v_pe_pend = validate_stage4_pre_stop(
            parse_telemetry_line(bad_pend_line), bad_pend_line, "n2", 2)
        chk("stage4 pre_stop: db_write_pending!=sum/all-zero => violation",
            any("db_write_pending" in v or "sum_db_pending_link" in v for v in v_pe_pend))
        pe_off_line = _make_telemetry_line(mc=False)
        _, v_pe_off_good = validate_stage4_pre_stop(
            parse_telemetry_line(pe_off_line), pe_off_line, "off", 1)
        chk("stage4 pre_stop: good off line passes", not v_pe_off_good)
        _, v_pe_off_bad = validate_stage4_pre_stop(
            parse_telemetry_line(pre_line), pre_line, "off", 1)
        chk("stage4 pre_stop: off arm with stage4 fields => violation",
            any("off_pre_stop_has_stage4_fields" in v for v in v_pe_off_bad))

    for name, ok in checks:
        print(("PASS " if ok else "FAIL ") + name)
    n = sum(1 for _, ok in checks if ok)
    all_ok = n == len(checks)
    print("parse_multiconn_ab_metrics selftest: " + ("GREEN %d/%d" % (n, len(checks)) if all_ok else "RED"))
    return 0 if all_ok else 1


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="Stage 4 multiconn A/B metrics parser (read-only)")
    ap.add_argument("--arm", choices=["off", "n2", "n4"])
    ap.add_argument("--n", type=int, choices=[1, 2, 4])
    ap.add_argument("--arm-dir")
    ap.add_argument("--game-log")
    ap.add_argument("--db-log")
    ap.add_argument("--load-report")
    ap.add_argument("--telemetry-json")
    ap.add_argument("--dbmulti-json")
    ap.add_argument("--db6000-json")
    ap.add_argument("--mysql-ndjson")
    ap.add_argument("--watch-ndjson")
    ap.add_argument("--load-stats")
    ap.add_argument("--login-conns")
    ap.add_argument("--json")
    ap.add_argument("--load-exit", type=int)
    ap.add_argument("--load-verdict")
    ap.add_argument("--extract-time")
    ap.add_argument("--pre-stop-final")
    ap.add_argument("--tier-n", type=int, default=2000)
    ap.add_argument("--baseline-metrics")
    ap.add_argument("--steady-start")
    ap.add_argument("--steady-end")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv)
    if args.selftest:
        return selftest()
    required = ("game_log", "db_log", "load_report", "telemetry_json", "dbmulti_json",
                "db6000_json", "mysql_ndjson", "watch_ndjson", "json")
    missing = [k for k in required if not getattr(args, k)]
    if args.arm is None and args.n is None:
        missing.append("arm_or_n")
    if missing:
        ap.print_usage(sys.stderr)
        print("missing args: " + ",".join(missing), file=sys.stderr)
        return 2
    doc, rc = full_analyze(args)
    if args.json:
        try:
            _write_json(args.json, doc)
        except OSError as ex:
            print("write json failed: %s" % ex, file=sys.stderr)
            return 2
    if rc == 2:
        for e in doc.get("input_errors", []):
            print("INPUT_ERROR " + e, file=sys.stderr)
        print("parse_multiconn_ab_metrics: INPUT_ERROR rc=2")
        return 2
    for v in doc.get("violations", []):
        print("VIOLATION " + v)
    print("parse_multiconn_ab_metrics: %s rc=%d" % ("PASS" if rc == 0 else "FAIL", rc))
    return rc


if __name__ == "__main__":
    raise SystemExit(main())
