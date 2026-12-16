#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""parse_save_ab_metrics — DB 阶段 2（T-344）A/B 只读指标与判据汇总。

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
  * watchdog：external_compile 最大=0、low_1536_sec<30、trigger 文件不存在。

输入：--arm off|on --arm-dir <dir> --game-log --db-log --load-report --pacing-json
      --db6000-json --mysql-ndjson --watch-ndjson --json <out>
可选：--load-exit <int> --load-verdict <GREEN|RED|...> --extract-time <ISO>
      --tier-n <int> (默认 2000) --baseline-metrics <path>（arm=on 时可自动找 ../arm-off/arm-metrics.json）
      --selftest
报告指标别名：load_steady_rate/steady_rate/db_rate_load_steady；burst_load_rate/burst_rate；
max_no_reply_gap_s/max_gap_s；load_p95_ms/p95_load_ms；tick_p99_ms；T_load_s/load_mean_ms；
fail_count_kick/given_up/loaddb_write_error/internal_errors/conn_lost_steady/oom_hits
（前 3 个错误计数也可从 pre_stop_final 行读取）。

退出码：0 = 全部机判通过；1 = 任一硬门/判据 FAIL；2 = 输入缺失/坏/缺样本/selftest 失败（fail-closed）。
自测：python -I -B tools/analysis/parse_save_ab_metrics.py --selftest
"""
from __future__ import annotations

import argparse
import hashlib
import json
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
                   "pacing_deferred_to_waiting_total", "pacing_dispatch_delay_ms_max",
                   "pacing_warn_30s_total"]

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


def parse_game_ledger(text: str) -> dict:
    """解析 game-svr 日志中的周期存档事件；返回 waves/replies/events。"""
    req_re = re.compile(r"存档请求已发（DB_SAVEHUMANRCD）ChrName:(\S+)\s+queryId=(\d+)")
    rep_re = re.compile(r"存档应答 queryId=(\d+)\s+ChrName[:=](\S+)\s+Ident=(\d+)\s+Recog=(\d+)")
    trig_re = re.compile(r"周期存档触发（SaveHumanRcdTime=\d+）ChrName=(\S+)")
    nodb_re = re.compile(r"周期存档节流：DB 链路未装配 ⇒ 跳过 ChrName:(\S+)")
    shutdown_re = re.compile(r"(?:关服存档触发 ChrName:(\S+) queryId=(\d+)|关服存档应答 queryId=(\d+))")
    events = []
    last_ts = None
    ts_kind_seen = None
    for lineno, line in enumerate(text.splitlines(), 1):
        kind, ts = parse_ts_prefix(line)
        if ts is not None:
            if kind == "sod" and last_ts is not None and ts < last_ts - 43200:
                ts += 86400.0
            last_ts = ts
            ts_kind_seen = kind
        if "关服存档应答" in line or "关服存档触发" in line:
            m = shutdown_re.search(line)
            if m:
                qid = int(m.group(2) or m.group(3))
                events.append({"kind": "shutdown", "seq": lineno, "ts": ts, "qid": qid,
                               "chr": m.group(1), "ts_kind": kind, "line": lineno})
            continue
        if "存档应答 queryId=" in line:
            m = rep_re.search(line)
            if m:
                events.append({"kind": "reply", "seq": lineno, "ts": ts, "qid": int(m.group(1)),
                               "chr": m.group(2), "ident": int(m.group(3)), "recog": int(m.group(4)),
                               "ts_kind": kind, "line": lineno})
            continue
        if "存档请求已发（DB_SAVEHUMANRCD）" in line:
            if "区断线" in line or "关服绕过 gate" in line:
                continue
            m = req_re.search(line)
            if m:
                events.append({"kind": "request", "seq": lineno, "ts": ts, "chr": m.group(1),
                               "qid": int(m.group(2)), "ts_kind": kind, "line": lineno})
            continue
        m = trig_re.search(line)
        if m:
            events.append({"kind": "trigger", "seq": lineno, "ts": ts, "chr": m.group(1),
                           "ts_kind": kind, "line": lineno})
            continue
        m = nodb_re.search(line)
        if m:
            events.append({"kind": "no_db", "seq": lineno, "ts": ts, "chr": m.group(1),
                           "ts_kind": kind, "line": lineno})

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

    def build_wave(rs):
        qids = [r["qid"] for r in rs]
        qid_set = set(qids)
        req_ts = [r["ts"] for r in rs if r["ts"] is not None]
        acked = [reply_by_qid[q] for q in qids if q in reply_by_qid]
        ack_ts = [a["ts"] for a in acked if a["ts"] is not None]
        unacked = [q for q in qids if q not in reply_by_qid]
        recog0 = [q for q in qids if q in reply_by_qid and reply_by_qid[q]["recog"] == 0]
        return {
            "requests": len(rs),
            "chars": sorted({r["chr"] for r in rs}),
            "qids": qids,
            "acked": len(acked),
            "unacked_qids": unacked,
            "recog0_qids": recog0,
            "duplicate_reply_qids": sorted(set(q for q in duplicate_reply_qids if q in qid_set)),
            "t0": min(req_ts) if req_ts else None,
            "t_end": max(ack_ts) if ack_ts else None,
            "last_request_ts": max(req_ts) if req_ts else None,
            "request_times": {r["qid"]: r["ts"] for r in rs},
            "reply_times": {q: reply_by_qid[q]["ts"] for q in qids if q in reply_by_qid},
        }

    waves_out = {1: build_wave(waves[1]), 2: build_wave(waves[2])}
    no_db = [e for e in events if e["kind"] == "no_db"]
    activity = [e for e in events if e["kind"] in ("request", "reply", "trigger", "no_db")]
    return {
        "waves": waves_out,
        "no_db_events": no_db,
        "activity_events": activity,
        "ts_kind": ts_kind_seen,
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


def extract_load_metrics(report: dict):
    """返回 (metrics, missing_aliases列表)。"""
    aliases = {
        "load_steady_rate": ["load_steady_rate", "steady_rate", "steady_rate_per_s",
                             "db_rate_load_steady", "load_rate_steady", "load_rate_per_s"],
        "burst_load_rate": ["burst_load_rate", "burst_rate", "db_rate_load_burst",
                            "burst_rate_per_s"],
        "max_no_reply_gap_s": ["max_no_reply_gap_s", "max_gap_s", "max_reply_gap_s",
                               "load_max_gap_s", "max_no_reply_gap"],
        "load_p95_ms": ["load_p95_ms", "p95_load_ms", "load_latency_p95_ms", "load_p95"],
        "tick_p99_ms": ["tick_p99_ms", "tick_p99"],
        "T_load_s": ["T_load_s"],
        "T_load_ms": ["T_load_ms", "load_mean_ms", "load_avg_ms"],
        "max_in_flight": ["max_in_flight", "in_flight_max", "load_in_flight_max"],
    }
    out = {}
    missing = []
    for canon, names in aliases.items():
        ok, val = _find_key(report, names)
        if ok:
            try:
                out[canon] = float(val)
            except (TypeError, ValueError):
                pass
    ok, val = _find_key(report, ["T_load_s"])
    if ok and out.get("T_load_s") is not None:
        out["T_load_s"] = out["T_load_s"]
    elif out.get("T_load_ms") is not None:
        out["T_load_s"] = out["T_load_ms"] / 1000.0
    for canon in ("load_steady_rate", "burst_load_rate", "max_no_reply_gap_s",
                  "load_p95_ms", "tick_p99_ms", "T_load_s"):
        if canon not in out:
            missing.append(canon)
    if "max_in_flight" not in out:
        out["max_in_flight"] = None
    return out, missing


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


def analyze_mysql(rows: list, arm: str, baseline: dict | None, steady_start=None,
                  steady_end=None):
    """分析 NDJSON 采样；返回 (doc, violations, input_errors)。"""
    vr = []
    if not rows:
        return {"cpu_samples": 0, "fail_closed": True, "mysql_saturated": None,
                "reason": "no mysql sample rows"}, ["mysql_cpu_samples_missing_fail_closed"], []
    filtered = []
    for r in rows:
        t = parse_iso_time(r.get("t"))
        if steady_start is not None and steady_end is not None and t is not None:
            if not (steady_start <= t <= steady_end):
                continue
        filtered.append((t, r))
    used = filtered if filtered else [(parse_iso_time(r.get("t")), r) for r in rows]
    cpu_vals = []
    lock_waits, lock_current, pl_wait = [], [], []
    for _, r in used:
        cpu = r.get("cpu_pct")
        if isinstance(cpu, (int, float)):
            cpu_vals.append(float(cpu))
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
    cpu_avg = (sum(cpu_vals) / len(cpu_vals)) if cpu_vals else None
    lock_delta = (lock_waits[-1] - lock_waits[0]) if len(lock_waits) >= 2 else 0.0
    current_any = any(x > 0 for x in lock_current)
    pl_rising = (len(pl_wait) >= 2 and pl_wait[-1] > pl_wait[0])
    lock_rising = bool(lock_delta > 0 or current_any or pl_rising)
    throughput_gain = None
    if arm == "on" and baseline is None:
        return (
            {"cpu_samples": len(cpu_vals), "fail_closed": True,
             "mysql_saturated": None, "reason": "missing baseline metrics for arm=on"},
            ["mysql_baseline_missing"],
            ["missing baseline metrics for arm=on"],
        )
    sat = compute_mysql_saturation(arm, cpu_avg, lock_rising, throughput_gain)
    doc = {
        "sample_rows": len(used),
        "cpu_samples": len(cpu_vals),
        "window": ("all_samples" if not (steady_start is not None and steady_end is not None)
                   else "steady"),
        "lock_wait_rising": lock_rising,
        "lock_evidence": {
            "innodb_row_lock_waits_first": lock_waits[0] if lock_waits else None,
            "innodb_row_lock_waits_last": lock_waits[-1] if lock_waits else None,
            "innodb_row_lock_waits_delta": lock_delta,
            "innodb_row_lock_current_waits_any_positive": current_any,
            "processlist_lock_wait_rows_first": pl_wait[0] if pl_wait else None,
            "processlist_lock_wait_rows_last": pl_wait[-1] if pl_wait else None,
        },
        "cpu_avg_steady": None if cpu_avg is None else round(cpu_avg, 6),
        "saturation": sat,
    }
    if sat.get("fail_closed"):
        vr.append("mysql_cpu_samples_missing_fail_closed")
    elif sat.get("mysql_saturated"):
        vr.append("mysql_saturated")
    return doc, vr, []


def full_analyze(args) -> tuple[dict, int]:
    input_errors = []
    violations = []
    doc = {"tool": "parse_save_ab_metrics", "arm": args.arm}

    # 读取各输入
    texts = {}
    for label, path in (("game_log", args.game_log), ("db_log", args.db_log)):
        try:
            with open(path, encoding="utf-8", errors="replace") as fh:
                texts[label] = fh.read()
        except OSError as ex:
            input_errors.append("%s read failed: %s" % (label, ex))
    reports = {}
    for label, path in (("load_report", args.load_report), ("pacing_json", args.pacing_json),
                        ("db6000_json", args.db6000_json)):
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
    if args.db_log:
        doc["db_log_sha256"] = (hashlib.sha256(texts.get("db_log", "").encode("utf-8", "replace")).hexdigest()
                                if "db_log" in texts else None)
    if input_errors:
        doc.update({"ok": False, "input_errors": input_errors, "violations": violations,
                    "rc": 2})
        return doc, 2

    # load_gate 原判
    verdict, exit_code = extract_verdict_exit(
        reports["load_report"], args.arm_dir, args.load_verdict, args.load_exit)
    doc["load_gate"] = {"verdict": verdict, "exit_code": exit_code}
    if verdict is None:
        input_errors.append("load_gate verdict missing in report/args")
    if exit_code is None:
        input_errors.append("load_gate exit code missing (report exit_code/arm-dir sidecar/--load-exit)")
    load_metrics, missing_metrics = extract_load_metrics(reports["load_report"])
    doc["load_metrics_raw"] = load_metrics
    if missing_metrics:
        input_errors.append("missing load metrics: " + ",".join(missing_metrics))
    if input_errors:
        doc.update({"ok": False, "input_errors": input_errors, "violations": violations,
                    "rc": 2})
        return doc, 2

    # 错误计数补充（报告优先，其次 pre_stop_final 行）
    pre_path = args.pre_stop_final or (os.path.join(args.arm_dir, "stack-logs", "pre_stop_final.txt")
                                       if args.arm_dir else "")
    raw_line, fields, line_sha, extract_epoch, line_no, meta_sha, pre_err = parse_pre_stop_file(
        pre_path, args.extract_time)
    if pre_err:
        input_errors.extend(pre_err)
    doc["pre_stop_input"] = {
        "path": pre_path, "line_no": line_no, "line_sha256": line_sha,
        "extract_epoch": extract_epoch, "meta_sha256": meta_sha,
        "line": raw_line,
    }
    if input_errors:
        doc.update({"ok": False, "input_errors": input_errors, "violations": violations,
                    "rc": 2})
        return doc, 2

    for k in ("fail_count_kick", "given_up", "loaddb_write_error"):
        ok, val = _find_key(reports["load_report"], [k])
        if ok:
            try:
                load_metrics[k] = float(val)
            except (TypeError, ValueError):
                pass
        if load_metrics.get(k) is None and k in fields:
            load_metrics[k] = float(fields[k])
    for k in ("internal_errors", "conn_lost_steady", "oom_hits"):
        ok, val = _find_key(reports["load_report"], [k])
        if ok:
            try:
                load_metrics[k] = float(val)
            except (TypeError, ValueError):
                pass
        else:
            load_metrics[k] = None
    if load_metrics.get("oom_hits") is None:
        ok, val = _find_key(reports["load_report"], ["oom_hits", "oom"])
        if ok:
            try:
                load_metrics["oom_hits"] = float(val)
            except (TypeError, ValueError):
                pass
    for k in ("fail_count_kick", "given_up", "loaddb_write_error", "internal_errors",
              "conn_lost_steady", "oom_hits"):
        if load_metrics.get(k) is None:
            input_errors.append("missing error count: " + k)
    if input_errors:
        doc.update({"ok": False, "input_errors": input_errors, "violations": violations, "rc": 2})
        return doc, 2

    # 逐 qid 台账 + 首轮/第二波
    ledger = parse_game_ledger(texts["game_log"])
    w1, w2 = ledger["waves"][1], ledger["waves"][2]
    pacing_fields = reports["pacing_json"].get("fields") or {}
    tier_n = args.tier_n
    terminal = classify_first_wave_terminal(w1, ledger["no_db_events"], tier_n, pacing_fields)
    if w1["requests"] == 0:
        input_errors.append("no first-wave periodic save requests in game log")
    if w1["t0"] is None or w1["t_end"] is None:
        if w1["requests"] > 0:
            input_errors.append("first-wave timestamps missing (request/reply prefix required)")
    first_duration = None
    if w1["t0"] is not None and w1["t_end"] is not None:
        first_duration = round(w1["t_end"] - w1["t0"], 6)
    second_duration = None
    if w2["requests"] > 0 and w2["t0"] is not None and w2["t_end"] is not None:
        second_duration = round(w2["t_end"] - w2["t0"], 6)
    if w2["requests"] > 0 and (w2["t0"] is None or w2["t_end"] is None):
        input_errors.append("second-wave timestamps missing")
    second_wave_missing = (w2["requests"] == 0)

    doc["qid_ledger"] = {
        "first_wave": {
            "requests": w1["requests"], "chars": len(w1["chars"]), "acked": w1["acked"],
            "unacked_qids": w1["unacked_qids"], "duplicate_reply_qids": w1["duplicate_reply_qids"],
            "recog0_qids": w1["recog0_qids"], "t0": w1["t0"], "t_end": w1["t_end"],
        },
        "second_wave": {
            "present": w2["requests"] > 0,
            "requests": w2["requests"], "chars": len(w2["chars"]), "acked": w2["acked"],
            "unacked_qids": w2["unacked_qids"], "duplicate_reply_qids": w2["duplicate_reply_qids"],
            "recog0_qids": w2["recog0_qids"], "t0_second": w2["t0"], "t_end_second": w2["t_end"],
            "duration_s": second_duration,
        },
        "first_wave_terminal": terminal,
        "save_burst_duration_s": first_duration,
        "shutdown_events": len([e for e in ledger["events"] if e["kind"] == "shutdown"]),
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

    # pacing/db6000 json 判据
    pacing_ok = bool(reports["pacing_json"].get("ok"))
    pace_mode = reports["pacing_json"].get("mode")
    doc["pacing_json"] = {"ok": pacing_ok, "mode": pace_mode,
                          "line_sha256": (reports["pacing_json"].get("input") or {}).get("line_sha256")}
    if not pacing_ok:
        violations.append("pacing_json_not_ok")
    if pace_mode and pace_mode != args.arm:
        violations.append("pacing_json_mode_mismatch:%s!=%s" % (pace_mode, args.arm))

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
        fields, reports["pacing_json"], line_sha, ledger["activity_events"], extract_epoch,
        ledger_unterminal)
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

    # 基线/MySQL 饱和
    baseline = None
    if args.arm == "on":
        base_path = args.baseline_metrics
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
            input_errors.append("baseline metrics missing for arm=on")
    steady_start = parse_iso_time(getattr(args, "steady_start", None))
    steady_end = parse_iso_time(getattr(args, "steady_end", None))
    mysql_doc, mysql_viol, mysql_inerr = analyze_mysql(
        mysql_rows, args.arm, baseline, steady_start, steady_end)
    input_errors.extend(mysql_inerr)
    # 完成 throughput_gain（需当前 first_duration/burst_load）
    if args.arm == "on" and baseline is not None and not mysql_inerr:
        base_dur = baseline.get("save_burst_duration_s",
                                baseline.get("first_wave_save_burst_duration_s",
                                             (baseline.get("qid_ledger") or {}).get("save_burst_duration_s")))
        base_burst = (baseline.get("metrics") or {}).get("burst_load_rate",
                                                           baseline.get("burst_load_rate"))
        cur_burst = load_metrics.get("burst_load_rate")
        if base_dur is None or base_burst is None or first_duration is None or cur_burst is None:
            input_errors.append("baseline/current metrics missing save_burst_duration_s or burst_load_rate")
        else:
            gain = (first_duration < float(base_dur)) and (float(cur_burst) >= float(base_burst))
            sat = compute_mysql_saturation(args.arm, mysql_doc.get("cpu_avg_steady"),
                                           mysql_doc.get("lock_wait_rising"), bool(gain))
            mysql_doc["throughput_gain"] = bool(gain)
            mysql_doc["no_throughput_gain"] = not bool(gain)
            mysql_doc["saturation"] = sat
            mysql_doc["baseline"] = {"save_burst_duration_s": float(base_dur),
                                     "burst_load_rate": float(base_burst)}
            # 重建 mysql 违规项
            mysql_viol = [x for x in mysql_viol if x not in ("mysql_saturated", "mysql_cpu_samples_missing_fail_closed")]
            if sat.get("fail_closed"):
                mysql_viol.append("mysql_cpu_samples_missing_fail_closed")
            elif sat.get("mysql_saturated"):
                mysql_viol.append("mysql_saturated")
    doc["mysql"] = mysql_doc
    violations.extend(mysql_viol)

    if input_errors:
        doc.update({"ok": False, "input_errors": input_errors, "violations": sorted(set(violations)),
                    "rc": 2})
        return doc, 2
    if t_save_ms is not None:
        violations.extend(judge_metrics(
            verdict, exit_code, load_metrics, t_save_ms, first_duration, second_duration,
            mysql_doc["saturation"]))
    doc["budget_check"] = {
        "lambda_load": LAMBDA_LOAD, "lambda_save": round(LAMBDA_SAVE, 6),
        "T_load_s": load_metrics.get("T_load_s"),
        "T_save_ms": t_save_ms,
        "budget": round(LAMBDA_LOAD * float(load_metrics["T_load_s"]) +
                        LAMBDA_SAVE * (t_save_ms / 1000.0), 6) if t_save_ms is not None else None,
        "limit": BUDGET_LIMIT,
    }
    violations = sorted(set(violations))
    doc.update({
        "ok": not violations,
        "violations": violations,
        "rc": 0 if not violations else 1,
    })
    return doc, doc["rc"]


def _make_telemetry_line(pacing_overrides=None, extra=None):
    base = {
        "pacing_enqueued_total": 4, "pacing_new_total": 4, "pacing_coalesced_total": 0,
        "pacing_sends_total": 4, "pacing_bypass_sends_total": 0, "pacing_send_fail_total": 0,
        "pacing_disconnected_total": 0, "pacing_discarded_no_db_total": 0,
        "pacing_superseded_total": 0, "pacing_deferred_to_waiting_total": 0,
        "pacing_shutdown_drained_total": 0, "pacing_pending_current": 0,
        "pacing_pending_bytes_current": 0, "pacing_pending_tokens_current": 0,
        "pacing_dispatch_delay_ms_max": 100, "pacing_warn_30s_total": 0,
        "reply_in_flight": 0, "db_write_pending": 0,
        "fail_count_kick": 0, "given_up": 0, "loaddb_write_error": 0,
    }
    if pacing_overrides:
        base.update(pacing_overrides)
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
    bad = dict(good_m, load_steady_rate=5.999)
    chk("judge: steady 5.999 fail", any("load_steady_rate" in x for x in judge_metrics("GREEN", 0, bad, 100.0, 1.0, 1.0, good_sat)))
    bad = dict(good_m, max_no_reply_gap_s=10.0)
    chk("judge: gap 10.0 fail", any("max_no_reply_gap" in x for x in judge_metrics("GREEN", 0, bad, 100.0, 1.0, 1.0, good_sat)))
    bad = dict(good_m, load_p95_ms=2000.1)
    chk("judge: load p95 2000.1 fail", any("load_p95" in x for x in judge_metrics("GREEN", 0, bad, 100.0, 1.0, 1.0, good_sat)))
    bad = dict(good_m, tick_p99_ms=200.1)
    chk("judge: tick p99 200.1 fail", any("tick_p99" in x for x in judge_metrics("GREEN", 0, bad, 100.0, 1.0, 1.0, good_sat)))
    chk("judge: first duration 600.0 fail (must <600)",
        any("first_wave" in x for x in judge_metrics("GREEN", 0, good_m, 100.0, 600.0, 1.0, good_sat)))
    chk("judge: second duration 600.0 fail",
        any("second_wave" in x for x in judge_metrics("GREEN", 0, good_m, 100.0, 1.0, 600.0, good_sat)))
    # budget = 6*0.001 + 3.3333*(t_save_ms/1000); solve near 1
    chk("judge: budget >1 fail", any("budget_gt_1" in x for x in judge_metrics("GREEN", 0, good_m, 300000.0, 1.0, 1.0, good_sat)))
    chk("judge: verdict RED fail", any("verdict" in x for x in judge_metrics("RED", 0, good_m, 100.0, 1.0, 1.0, good_sat)))
    chk("judge: exit=1 fail", any("exit" in x for x in judge_metrics("GREEN", 1, good_m, 100.0, 1.0, 1.0, good_sat)))

    # ---- 台账：首轮/第二波、逐 qid、终态分类 ----
    def game_log_for(requests, replies, extra=""):
        ls = []
        for t, chr_, qid in requests:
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

    # 缺应答
    led_miss = parse_game_ledger(game_log_for(reqs, [r for r in reps if r[1] != 4]))
    t_miss = classify_first_wave_terminal(led_miss["waves"][1], [], 4, {})
    chk("ledger: missing reply -> unterminal=1",
        t_miss["unterminal"] == 1 and t_miss["counts"]["sent_unacked"] == 1)
    # 重复应答
    dup_game = game_log_for(reqs[:4], reps[:4] + [("12:00:00.900", 1, "dbot0", 1)])
    led_dup = parse_game_ledger(dup_game)
    chk("ledger: duplicate reply qid detected",
        led_dup["waves"][1]["duplicate_reply_qids"] == [1])
    # 合并/覆盖/无链路终态（tier=4：1 发送+应答，1 无链路跳过，1 合并，1 覆盖）
    few_reqs = [("12:00:00.000", "dbot0", 21)]
    few_reps = [("12:00:00.500", 21, "dbot0", 1)]
    extra_nodb = "12:00:00.100 [INF] 周期存档节流：DB 链路未装配 ⇒ 跳过 ChrName:dbot1（未落库）"
    led_few = parse_game_ledger(game_log_for(few_reqs, few_reps, extra_nodb))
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

    # ---- pre_stop_final 组合判据（仅变化打印；末行可早于退出）----
    line = _make_telemetry_line()
    sha = hashlib.sha256(line.encode("utf-8")).hexdigest()
    pj = {"ok": True, "mode": "on", "input": {"line_sha256": sha}, "fields": {}}
    act = [e for e in led["activity_events"]]
    # extract at 12:10:10 local; log last event 12:10:00.8 (replies) => gap 9.2s
    ext_epoch = datetime(2026, 12, 16, 12, 10, 10).timestamp()
    pre_doc, pre_v = build_pre_stop_verdict(parse_telemetry_line(line), pj, sha, act, ext_epoch, 0)
    chk("pre_stop combo: latest line older than exit + gap>=5s + unterminal=0 => pass",
        pre_doc["ok"] and not pre_v and pre_doc["recent_activity_ok"])
    act_recent = act + [{"ts": datetime(2026, 12, 16, 12, 10, 8).timestamp(), "ts_kind": "sod",
                         "kind": "reply"}]
    # 上面的 ts 与 sod 混合会 unjudgeable；换成 sod 值：12:10:08 = 43808
    act_recent = act + [{"ts": 12 * 3600 + 10 * 60 + 8, "ts_kind": "sod", "kind": "reply"}]
    pre_doc2, pre_v2 = build_pre_stop_verdict(parse_telemetry_line(line), pj, sha, act_recent, ext_epoch, 0)
    chk("pre_stop combo: save activity within 5s => reject",
        not pre_doc2["ok"] and any("recent_save_activity_within_5s" in x for x in pre_v2))
    pre_doc3, pre_v3 = build_pre_stop_verdict(parse_telemetry_line(line), pj, sha, act, ext_epoch, 1)
    chk("pre_stop combo: unterminal>0 => reject",
        not pre_doc3["ok"] and any("qid_ledger_unterminal" in x for x in pre_v3))
    bad_line = _make_telemetry_line({"pacing_pending_current": 1})
    bad_sha = hashlib.sha256(bad_line.encode("utf-8")).hexdigest()
    pre_doc4, pre_v4 = build_pre_stop_verdict(
        parse_telemetry_line(bad_line), {"ok": True, "mode": "on", "input": {"line_sha256": bad_sha}},
        bad_sha, act, ext_epoch, 0)
    chk("pre_stop combo: pending nonzero => reject", not pre_doc4["ok"])
    pre_doc5, pre_v5 = build_pre_stop_verdict(
        parse_telemetry_line(line), {"ok": True, "mode": "on", "input": {"line_sha256": "0" * 64}},
        sha, act, ext_epoch, 0)
    chk("pre_stop combo: pacing json sha mismatch => reject",
        not pre_doc5["ok"] and any("sha_mismatch" in x for x in pre_v5))

    # ---- 端到端 CLI ----
    with tempfile.TemporaryDirectory(prefix="dbsrv_ab_metrics_") as td:
        arm_on = os.path.join(td, "arm-on")
        arm_off = os.path.join(td, "arm-off")
        stack = os.path.join(arm_on, "stack-logs")
        os.makedirs(stack)
        os.makedirs(arm_off)
        game_path = os.path.join(stack, "game-svr.out.log")
        db_path = os.path.join(stack, "db-svr.out.log")
        _write_text(game_path, good_game)
        _write_text(db_path, "12:00:00.000 [INF] [DB6000_TOT] n=4 conns=1\n")
        # pre_stop_final: 行时间 12:09:00（早于 load exit/后段），extract 12:10:10
        pre_path = os.path.join(stack, "pre_stop_final.txt")
        _write_text(pre_path, "# extract_time=2026-12-16T12:10:10+08:00\n" + line + "\n")
        pacing_path = os.path.join(arm_on, "pacing-check.json")
        _write_json(pacing_path, {"ok": True, "mode": "on", "input": {"line_sha256": sha}, "fields": {}})
        db6_path = os.path.join(arm_on, "db6000-summary.json")
        _write_json(db6_path, {
            "ok": True,
            "save_p95": {"pass": True, "C500_gt_500ms": 0, "N_first_sends": 4},
            "save_p50": {"pass": True, "worst_p50_ms": 50.0},
            "weighted_estimate": {"mean_ms": 100.0, "p50_ms": 80.0, "p95_ms": 180.0,
                                  "total_weight": 400.0, "p50": 80.0, "p95": 180.0},
        })
        report_path = os.path.join(arm_on, "out-t2000", "report.json")
        os.makedirs(os.path.dirname(report_path))
        _write_json(report_path, {
            "verdict": "GREEN", "exit_code": 0,
            "metrics": {
                "load_steady_rate": 6.5, "burst_load_rate": 6.5,
                "max_no_reply_gap_s": 5.0, "load_p95_ms": 1000.0, "tick_p99_ms": 100.0,
                "T_load_s": 0.01, "max_in_flight": 100,
                "fail_count_kick": 0, "given_up": 0, "loaddb_write_error": 0,
                "internal_errors": 0, "conn_lost_steady": 0, "oom_hits": 0,
            },
        })
        mysql_path = os.path.join(arm_on, "mysql-sample.ndjson")
        mysql_rows = [
            {"t": "2026-12-16T12:01:00+08:00", "cpu_pct": 50.0,
             "global_status": {"Innodb_row_lock_waits": 0, "Innodb_row_lock_current_waits": 0},
             "processlist": {"lock_wait_state_rows": 0}},
            {"t": "2026-12-16T12:02:00+08:00", "cpu_pct": 55.0,
             "global_status": {"Innodb_row_lock_waits": 0, "Innodb_row_lock_current_waits": 0},
             "processlist": {"lock_wait_state_rows": 0}},
        ]
        _write_text(mysql_path, "\n".join(json.dumps(r) for r in mysql_rows) + "\n")
        watch_path = os.path.join(arm_on, "watch.ndjson")
        _write_text(watch_path, json.dumps({"t": "2026-12-16T12:00:00+08:00", "freeMB": 8000,
                                            "external_compile": 0, "warn": False,
                                            "low_1536_sec": 0}) + "\n")
        _write_json(os.path.join(arm_off, "arm-metrics.json"), {
            "save_burst_duration_s": 10.0, "burst_load_rate": 6.0,
            "metrics": {"burst_load_rate": 6.0},
        })
        out_json = os.path.join(arm_on, "arm-metrics.json")
        args = argparse.Namespace(
            arm="on", arm_dir=arm_on, game_log=game_path, db_log=db_path,
            load_report=report_path, pacing_json=pacing_path, db6000_json=db6_path,
            mysql_ndjson=mysql_path, watch_ndjson=watch_path, json=out_json,
            load_exit=None, load_verdict=None, extract_time=None, tier_n=4,
            baseline_metrics=None, pre_stop_final=None, steady_start=None, steady_end=None)
        doc, rc = full_analyze(args)
        chk("CLI good case rc=0", rc == 0 and doc["ok"] and not doc["violations"])
        chk("CLI good: load verdict GREEN/exit 0 recorded",
            doc.get("load_gate") == {"verdict": "GREEN", "exit_code": 0})
        chk("CLI good: first/second wave metrics + terminal 4/4",
            doc["qid_ledger"]["first_wave_terminal"]["terminal_total"] == 4
            and doc["qid_ledger"]["second_wave"]["requests"] == 4
            and doc["qid_ledger"]["save_burst_duration_s"] < 600)
        # RED verdict / exit !=0 -> rc=1
        bad_report = json.loads(open(report_path, encoding="utf-8").read())
        bad_report["verdict"] = "RED"
        bad_report_path = os.path.join(arm_on, "bad-report.json")
        _write_json(bad_report_path, bad_report)
        args2 = argparse.Namespace(**{**vars(args), "load_report": bad_report_path})
        doc2, rc2 = full_analyze(args2)
        chk("CLI RED verdict => rc=1", rc2 == 1 and any("verdict" in v for v in doc2["violations"]))
        args3 = argparse.Namespace(**{**vars(args), "load_exit": 1})
        doc3, rc3 = full_analyze(args3)
        chk("CLI exit!=0 => rc=1", rc3 == 1 and any("exit" in v for v in doc3["violations"]))
        # missing input -> rc=2
        args4 = argparse.Namespace(**{**vars(args), "mysql_ndjson": os.path.join(arm_on, "nope.ndjson")})
        doc4, rc4 = full_analyze(args4)
        chk("CLI missing mysql ndjson => rc=2", rc4 == 2 and doc4.get("input_errors"))
        args5 = argparse.Namespace(**{**vars(args), "load_exit": None,
                                     "load_report": os.path.join(arm_on, "no-report.json")})
        doc5, rc5 = full_analyze(args5)
        chk("CLI missing load report => rc=2", rc5 == 2)

    for name, ok in checks:
        print(("PASS " if ok else "FAIL ") + name)
    n = sum(1 for _, ok in checks if ok)
    all_ok = n == len(checks)
    print("parse_save_ab_metrics selftest: " + ("GREEN %d/%d" % (n, len(checks)) if all_ok else "RED"))
    return 0 if all_ok else 1


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="Stage 2 A/B metrics parser (read-only)")
    ap.add_argument("--arm", choices=["off", "on"])
    ap.add_argument("--arm-dir")
    ap.add_argument("--game-log")
    ap.add_argument("--db-log")
    ap.add_argument("--load-report")
    ap.add_argument("--pacing-json")
    ap.add_argument("--db6000-json")
    ap.add_argument("--mysql-ndjson")
    ap.add_argument("--watch-ndjson")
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
    required = ("arm", "game_log", "db_log", "load_report", "pacing_json",
                "db6000_json", "mysql_ndjson", "watch_ndjson", "json")
    missing = [k for k in required if not getattr(args, k)]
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
        print("parse_save_ab_metrics: INPUT_ERROR rc=2")
        return 2
    for v in doc.get("violations", []):
        print("VIOLATION " + v)
    print("parse_save_ab_metrics: %s rc=%d" % ("PASS" if rc == 0 else "FAIL", rc))
    return rc


if __name__ == "__main__":
    raise SystemExit(main())
