#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""db6000_summary — DB6000 探针日志只读聚合与采样口径机判（DB 阶段 2 A/B）。

输入：
  --log db-srv.out.log（含 `[DB6000]` / `[DB6000_SUM]` / `[DB6000_SQL]` / `[DB6000_TOT]`）
  --game-log game-svr.out.log（默认取 --log 同目录的 `game-svr.out.log`）
  --json 输出路径
  --save-ident 101（DB_SAVEHUMANRCD）、--load-ident 100、--every 100、--slow-ms 200
  --selftest

口径（`dbsrv-stage2-ab-run-draft-20261216.md` r3 §3 工具 2 / §4.5，master 658 源码实查）：
  * `[DB6000]` 明细只在「第 n%EVERY==0 条 或 service_ms>=SLOW_MS」打印；
  * `[DB6000_SUM]` 是每 ident 最近 <=1024 条滚动环的 p50_ms≈/p90_ms≈/max_ms
    （`count` = 环长，不是累计总数）；
  * `[DB6000_SQL]` 与明细同采样频率（n%EVERY==0 或慢），字段 sql_exec/commit_ms；
  * `[DB6000_TOT]` 每 EVERY 条全局打印一次。
  因此**不把抽样冒充 2000 全量分布**：
  1) p95<=500ms：慢行对 service_ms>=SLOW_MS 全量必打 ⇒ 首轮所有 >500ms 都在慢行。
     N = game-svr 首轮周期存档实际发送请求数（按 chr 首次出现归首轮、排除区断线/关服）；
     C500 = 首轮归属（chr/时间窗）慢行中 service_ms>500 的计数；无法唯一归属的慢行
     保守计入 C500。判定 `C500*100 <= 5*N`。
  2) p50<=150ms：取首轮窗口内 save ident 的 `[DB6000_SUM]` 快照，至少一条
     `count >= min(1024,N)` 且**最坏快照 p50_ms≈ <=150**；标注为滚动窗口近似分位。
  3) T_save mean/p50/p95：加权经验分布（慢行 weight=1；fast 抽样=service_ms<SLOW_MS 且全局
     n%EVERY==0，其权重按实际观测抽样率 (N-S)/M 估计，不硬乘 EVERY，混合 ident 负载下权重≈N）；
     总权重 <0.8*N / 缺 fast 样本 / 坏行 / 重复 n ⇒ rc=2 fail-closed。标注「采样加权估计」。
  4) `[DB6000_SQL]` 输出样本数/sql_exec/commit_ms；`detail_metric_summary` 另列 per-ident
     明细样本的 sql_n/queue_ms/service_ms 与 sample_source 来源；缺 `[DB6000_TOT]` ⇒ rc=2。
  P1-2：game-svr 普通格式关服请求由同日志 `关服存档触发/关服存档应答` qid 两遍排除出周期 waves。

退出码：0 = p95 与 p50 判据均通过；1 = 任一判据不通过；2 = 输入缺失/无 game-log/无首轮/坏行/
        重复 n/缺 SUMMARY/样本不足/缺 TOT（fail-closed）。
自测：python -I -B tools/analysis/db6000_summary.py --selftest
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys
from datetime import datetime

DEFAULT_SAVE_IDENT = 101
DEFAULT_LOAD_IDENT = 100
DEFAULT_EVERY = 100
DEFAULT_SLOW_MS = 200
P50_LIMIT_MS = 150.0
P95_LIMIT_MS = 500.0
P95_SLOW_FRACTION = 0.05
MIN_WEIGHT_FACTOR = 0.8

SOD_RE = re.compile(r"^(\d{1,2}):(\d{2}):(\d{2})(?:\.(\d{1,6}))?")
ISO_RE = re.compile(r"^(\d{4})-(\d{2})-(\d{2})[T ](\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,6}))?")


def parse_ts_prefix(line: str):
    """返回行首时间戳：('abs', epoch_seconds) 或 ('sod', seconds_in_day) 或 (None, None)。"""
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


def _kv_int(text: str, key: str):
    m = re.search(r"(?<![A-Za-z0-9_])" + re.escape(key) + r"=(-?\d+)(?=\s|$|,)", text)
    return int(m.group(1)) if m else None


def _kv_str(text: str, key: str):
    # chr= 允许空串（非 save/load ident 可能无 chr）；key 缺失返回 None
    m = re.search(r"(?<![A-Za-z0-9_])" + re.escape(key) + r"=([^\s]*)", text)
    return m.group(1) if m else None


def parse_game_waves(text: str):
    r"""解析 game-svr 日志中的周期存档发送/应答，按 chr 出现序归首轮/第二波。

    P1-2：正常关服请求（无「关服」字样的普通 `存档请求已发`）的 qid 由同日志的
    `关服存档触发 ... queryId=` / `关服存档应答 queryId=` / `关服绕过 gate` 两遍收集后
    从周期 request/waves 排除；`区断线` 请求同样不计周期 wave。
    P2-1：trigger 生产格式 `SaveHumanRcdTime={n}ms）`；no_db 捕获 `([^\s（]+)`。
    T0 取首轮首个 trigger/request 的最早时刻（附列两者）。
    """
    lines = text.splitlines()
    lines_info = []
    last_ts = None
    for line in lines:
        kind, ts = parse_ts_prefix(line)
        if kind == "sod" and last_ts is not None and ts < last_ts - 43200:
            ts += 86400.0
        if ts is not None:
            last_ts = ts
        lines_info.append((kind, ts))

    req_re = re.compile(r"存档请求已发（DB_SAVEHUMANRCD）ChrName:([^\s（]+)\s+queryId=(\d+)")
    rep_re = re.compile(r"(?<!关服)存档应答 queryId=(\d+)\s+ChrName[:=]([^\s（]+)\s+Ident=(\d+)\s+Recog=(\d+)")
    trig_re = re.compile(r"周期存档触发（SaveHumanRcdTime=\d+(?:ms)?）ChrName=([^\s（]+)")
    nodb_re = re.compile(r"周期存档节流：DB 链路未装配 ⇒ 跳过 ChrName:([^\s（]+)")
    shut_trig_re = re.compile(r"关服存档触发 ChrName:([^\s（]+)\s+queryId=(\d+)")
    shut_rep_re = re.compile(r"关服存档应答 queryId=(\d+)")

    # 两遍：先收集 shutdown qids（修复 P1-2：正常格式关服请求本身无「关服」字样）
    shutdown_qids = set()
    for line in lines:
        m = shut_trig_re.search(line) or shut_rep_re.search(line)
        if m:
            shutdown_qids.add(int(m.group(m.lastindex)))
        if "存档请求已发（DB_SAVEHUMANRCD）" in line and "关服绕过 gate" in line:
            m = req_re.search(line)
            if m:
                shutdown_qids.add(int(m.group(2)))

    events = []
    for lineno, line in enumerate(lines, 1):
        seq = lineno
        _kind_ts, ts = lines_info[lineno - 1]
        m = shut_trig_re.search(line)
        if m:
            events.append({"kind": "shutdown_trigger", "seq": seq, "ts": ts, "chr": m.group(1),
                           "qid": int(m.group(2)), "line": lineno})
            continue
        m = shut_rep_re.search(line)
        if m:
            events.append({"kind": "shutdown_reply", "seq": seq, "ts": ts, "qid": int(m.group(1)),
                           "line": lineno})
            continue
        if "存档应答 queryId=" in line and "关服存档应答" not in line:
            m = rep_re.search(line)
            if m:
                events.append({"kind": "reply", "seq": seq, "ts": ts, "qid": int(m.group(1)),
                               "chr": m.group(2), "ident": int(m.group(3)), "recog": int(m.group(4)),
                               "line": lineno})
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
                events.append({"kind": kind_ev, "seq": seq, "ts": ts, "chr": m.group(1),
                               "qid": qid, "line": lineno})
            continue
        m = trig_re.search(line)
        if m:
            events.append({"kind": "trigger", "seq": seq, "ts": ts, "chr": m.group(1), "line": lineno})
            continue
        m = nodb_re.search(line)
        if m:
            events.append({"kind": "no_db", "seq": seq, "ts": ts, "chr": m.group(1), "line": lineno})

    reqs = [e for e in events if e["kind"] == "request"]
    occ = {}
    waves = {1: [], 2: []}
    for e in reqs:
        c = e["chr"]
        occ[c] = occ.get(c, 0) + 1
        if occ[c] in waves:
            waves[occ[c]].append(e)
    replies = {e["qid"]: e for e in events if e["kind"] == "reply"}
    # trigger 事件按 chr 出现序归 wave（用于 T0 附列/对齐）
    trig_by_chr = {}
    for e in events:
        if e["kind"] == "trigger":
            trig_by_chr.setdefault(e["chr"], []).append(e["ts"])
    out = {}
    for w in (1, 2):
        rs = waves[w]
        qids = [r["qid"] for r in rs]
        acked = [replies[q] for q in qids if q in replies]
        times = [r["ts"] for r in rs if r["ts"] is not None]
        ack_times = [a["ts"] for a in acked if a["ts"] is not None]
        t0_req = min(times) if times else None
        wave_chars = sorted({r["chr"] for r in rs})
        trig_times = []
        for c in wave_chars:
            ts_list = trig_by_chr.get(c, [])
            if len(ts_list) >= w and ts_list[w - 1] is not None:
                trig_times.append(ts_list[w - 1])
        t0_trig = min(trig_times) if trig_times else None
        t0_vals = [x for x in (t0_req, t0_trig) if x is not None]
        out[w] = {
            "requests": len(rs),
            "chars": wave_chars,
            "acks": len(acked),
            "unacked_qids": [q for q in qids if q not in replies],
            "duplicate_reply_qids": [],
            "t0": min(t0_vals) if t0_vals else None,
            "t0_request": t0_req,
            "t0_trigger": t0_trig,
            "t_end": max(ack_times) if ack_times else None,
            "last_request_ts": max(times) if times else None,
        }
    # duplicate reply qid（只看周期存档请求对应的应答）
    all_qids = set(e["qid"] for e in reqs)
    seen = {}
    for e in events:
        if e["kind"] == "reply" and e["qid"] in all_qids:
            seen.setdefault(e["qid"], 0)
            seen[e["qid"]] += 1
    dups = sorted(q for q, n in seen.items() if n > 1)
    for w in (1, 2):
        out[w]["duplicate_reply_qids"] = [q for q in dups if q in {r["qid"] for r in waves[w]}]
    return out, events
def parse_db_log(text: str):
    """解析 DB6000 日志；返回 (data, errors)。坏行/重复 n 记入 errors。"""
    data = {
        "detail": [], "summaries": [], "sql": [], "tot": [],
        "bad_lines": [],
    }
    detail_n = set()
    sql_n = set()
    for lineno, line in enumerate(text.splitlines(), 1):
        if "[DB6000]" in line:
            body = line.split("[DB6000]", 1)[1]
            vals = {
                "n": _kv_int(body, "n"), "conn": _kv_int(body, "conn"),
                "ident": _kv_int(body, "ident"), "queue_ms": _kv_int(body, "queue_ms"),
                "service_ms": _kv_int(body, "service_ms"), "sql_n": _kv_int(body, "sql_n"),
                "chr": _kv_str(body, "chr"), "ok": _kv_int(body, "ok"),
            }
            if any(v is None for v in vals.values()):
                data["bad_lines"].append({"line": lineno, "kind": "DB6000", "why": "missing/invalid field",
                                          "raw": line[:240]})
                continue
            if vals["ident"] in (DEFAULT_SAVE_IDENT, DEFAULT_LOAD_IDENT) and not vals["chr"]:
                data["bad_lines"].append({"line": lineno, "kind": "DB6000",
                                          "why": "empty chr for save/load ident",
                                          "raw": line[:240]})
                continue
            if vals["n"] in detail_n:
                data["bad_lines"].append({"line": lineno, "kind": "DB6000", "why": "duplicate n=%d" % vals["n"],
                                          "raw": line[:240]})
                continue
            detail_n.add(vals["n"])
            _, ts = parse_ts_prefix(line)
            vals.update({"ts": ts, "line": lineno})
            data["detail"].append(vals)
        elif "[DB6000_SUM]" in line:
            m = re.search(
                r"\[DB6000_SUM\]\s+ident=(\d+)\s+count=(\d+)\s+p50_ms[≈=]([0-9.]+)\s+"
                r"p90_ms[≈=]([0-9.]+)\s+max_ms=([0-9.]+)", line)
            if not m:
                data["bad_lines"].append({"line": lineno, "kind": "DB6000_SUM", "why": "malformed",
                                          "raw": line[:240]})
                continue
            _, ts = parse_ts_prefix(line)
            data["summaries"].append({
                "ident": int(m.group(1)), "count": int(m.group(2)),
                "p50_ms": float(m.group(3)), "p90_ms": float(m.group(4)),
                "max_ms": float(m.group(5)), "ts": ts, "line": lineno,
            })
        elif "[DB6000_TOT]" in line:
            m = re.search(r"\[DB6000_TOT\]\s+n=(\d+)\s+conns=(\d+)", line)
            if not m:
                data["bad_lines"].append({"line": lineno, "kind": "DB6000_TOT", "why": "malformed",
                                          "raw": line[:240]})
                continue
            _, ts = parse_ts_prefix(line)
            data["tot"].append({"n": int(m.group(1)), "conns": int(m.group(2)), "ts": ts, "line": lineno})
        elif "[DB6000_SQL]" in line:
            body = line.split("[DB6000_SQL]", 1)[1]
            vals = {
                "n": _kv_int(body, "n"), "conn": _kv_int(body, "conn"),
                "ident": _kv_int(body, "ident"), "sql_exec": _kv_int(body, "sql_exec"),
                "commit_ms": _kv_int(body, "commit_ms"), "chr": _kv_str(body, "chr"),
                "ok": _kv_int(body, "ok"),
            }
            if any(v is None for v in vals.values()):
                data["bad_lines"].append({"line": lineno, "kind": "DB6000_SQL", "why": "missing/invalid field",
                                          "raw": line[:240]})
                continue
            if vals["n"] in sql_n:
                data["bad_lines"].append({"line": lineno, "kind": "DB6000_SQL", "why": "duplicate n=%d" % vals["n"],
                                          "raw": line[:240]})
                continue
            sql_n.add(vals["n"])
            _, ts = parse_ts_prefix(line)
            vals.update({"ts": ts, "line": lineno})
            data["sql"].append(vals)
    return data, data["bad_lines"]


def weighted_stats(pairs):
    """pairs = [(value, weight), ...] -> dict（加权经验分布；距离分位为 nearest-rank）。"""
    pairs = sorted((float(v), float(w)) for v, w in pairs if w > 0)
    total = sum(w for _, w in pairs)
    if not pairs or total <= 0:
        return None

    def pick(p):
        target = p * total
        cum = 0.0
        for v, w in pairs:
            cum += w
            if cum >= target:
                return v
        return pairs[-1][0]

    mean = sum(v * w for v, w in pairs) / total
    return {
        "total_weight": total,
        "sample_count": len(pairs),
        "mean_ms": round(mean, 6),
        "p50_ms": round(pick(0.50), 6),
        "p90_ms": round(pick(0.90), 6),
        "p95_ms": round(pick(0.95), 6),
        "max_ms": round(pairs[-1][0], 6),
    }


def summarize(db_text: str, game_text: str, save_ident: int = DEFAULT_SAVE_IDENT,
              load_ident: int = DEFAULT_LOAD_IDENT, every: int = DEFAULT_EVERY,
              slow_ms: int = DEFAULT_SLOW_MS) -> tuple[dict, int]:
    waves, game_events = parse_game_waves(game_text)
    data, bad = parse_db_log(db_text)
    doc = {
        "tool": "db6000_summary",
        "params": {"save_ident": save_ident, "load_ident": load_ident,
                   "every": every, "slow_ms": slow_ms,
                   "p50_limit_ms": P50_LIMIT_MS, "p95_limit_ms": P95_LIMIT_MS,
                   "p95_slow_fraction": P95_SLOW_FRACTION,
                   "min_weight_factor": MIN_WEIGHT_FACTOR},
        "errors": [],
        "bad_lines": bad,
    }
    if bad:
        doc["errors"].append("bad/malformed/duplicate DB6000 log lines: %d" % len(bad))
    if not data["tot"]:
        doc["errors"].append("missing [DB6000_TOT] lines")
    first = waves[1]
    N = first["requests"]
    doc["game_first_wave"] = {
        "requests": N,
        "chars": len(first["chars"]),
        "acks": first["acks"],
        "unacked_qids": first["unacked_qids"],
        "duplicate_reply_qids": first["duplicate_reply_qids"],
        "t0": first["t0"],
        "t_end": first["t_end"],
    }
    if N <= 0:
        doc["errors"].append("no first-wave periodic save request in game log")
    if doc["errors"]:
        doc.update({"ok": False, "rc": 2})
        return doc, 2

    t0, t_end = first["t0"], first["t_end"]
    first_chars = set(first["chars"])

    def ts_in_first(ts, chr_name=None):
        """True=明确首轮；False=明确非首轮；None=归属歧义（保守计入）。"""
        if ts is None:
            # 无时间戳无法唯一归属首轮/第二波 ⇒ 保守计入（不得据此排除）
            return None
        if t0 is None or t_end is None:
            return None
        # 请求到应答期间完成；允许 1ms 时钟截断
        return (t0 - 0.001) <= ts <= (t_end + 0.001)

    save_detail = [d for d in data["detail"] if d["ident"] == save_ident]
    slow_save = [d for d in save_detail if d["service_ms"] >= slow_ms]
    ambiguous_slow = 0
    c500 = 0
    attributed_slow = 0
    for d in slow_save:
        in_first = ts_in_first(d["ts"], d["chr"])
        if in_first is False:
            continue
        if in_first is None:
            ambiguous_slow += 1
        attributed_slow += 1
        if d["service_ms"] > P95_LIMIT_MS:
            c500 += 1
    p95_pass = (c500 * 100) <= (5 * N)
    p95 = {
        "criterion": "save_p95<=500ms slow-census: C500*100 <= 5*N",
        "N_first_sends": N,
        "C500_gt_500ms": c500,
        "ambiguous_slow_counted_as_C500": ambiguous_slow,
        "attributed_slow_total": attributed_slow,
        "pass": p95_pass,
        "decision": "p95<=500ms (proven by slow census)" if p95_pass else "p95>500ms (slow census)",
    }

    save_sums = [s for s in data["summaries"] if s["ident"] == save_ident]
    attributed_sums = []
    for s in save_sums:
        in_first = ts_in_first(s["ts"])
        if in_first is False:
            continue
        attributed_sums.append(s)
    min_count = min(1024, N)
    valid_sums = [s for s in attributed_sums if s["count"] >= min_count]
    if not valid_sums:
        doc["errors"].append(
            "no save-ident [DB6000_SUM] snapshot in first-wave window with count>=%d (have %d snapshots)"
            % (min_count, len(attributed_sums)))
        doc.update({"save_p95": p95, "ok": False, "rc": 2})
        return doc, 2
    worst_p50 = max(s["p50_ms"] for s in valid_sums)
    p50_pass = worst_p50 <= P50_LIMIT_MS
    p50 = {
        "criterion": "save_p50<=150ms worst rolling [DB6000_SUM] p50_ms≈ snapshot",
        "approximation": "rolling ring <=1024 per ident; NOT exact full-wave percentile",
        "snapshots_attributed": len(attributed_sums),
        "snapshots_valid_count_ge_min": len(valid_sums),
        "min_required_count": min_count,
        "worst_p50_ms": worst_p50,
        "pass": p50_pass,
    }

    # 加权采样分布（只含首轮归属的 save 明细；P2-4 权重按实际抽样率估计，不按全局 n 的 every 硬乘）
    slow_first_vals = []
    fast_first_vals = []
    weighted_ambiguous = 0
    for d in save_detail:
        in_first = ts_in_first(d["ts"], d["chr"])
        if in_first is False:
            continue
        if d["service_ms"] >= slow_ms:
            if in_first is None:
                weighted_ambiguous += 1
            slow_first_vals.append(d["service_ms"])
        elif d["n"] % every == 0:
            if in_first is None:
                weighted_ambiguous += 1
            fast_first_vals.append(d["service_ms"])
    S = len(slow_first_vals)
    M = len(fast_first_vals)
    if S > N:
        doc["errors"].append("slow detail lines exceed first-wave sends: S=%d > N=%d" % (S, N))
        doc.update({"save_p95": p95, "save_p50": p50, "ok": False, "rc": 2})
        return doc, 2
    non_slow = max(0, N - S)
    if non_slow > 0 and M == 0:
        doc["errors"].append(
            "insufficient weighted detail sample: N=%d S=%d non_slow=%d M_fast=0" % (N, S, non_slow))
        doc.update({"save_p95": p95, "save_p50": p50, "ok": False, "rc": 2})
        return doc, 2
    w_fast = (float(non_slow) / M) if (M > 0 and non_slow > 0) else 0.0
    pairs = [(v, 1.0) for v in slow_first_vals] + [(v, w_fast) for v in fast_first_vals]
    est = weighted_stats(pairs)
    weight_total = est["total_weight"] if est else 0.0
    min_weight = MIN_WEIGHT_FACTOR * N
    if est is None or weight_total < min_weight:
        doc["errors"].append(
            "insufficient weighted detail sample: total_weight=%.1f < %.1f (0.8*N); slow=%d, fast=%d"
            % (weight_total, min_weight, S, M))
        doc.update({"save_p95": p95, "save_p50": p50, "ok": False, "rc": 2})
        return doc, 2

    sql_save = [s for s in data["sql"] if s["ident"] == save_ident]
    if not sql_save:
        doc["errors"].append("no save-ident [DB6000_SQL] lines")
        doc.update({"save_p95": p95, "save_p50": p50, "ok": False, "rc": 2})
        return doc, 2
    sql_vals = sorted(s["sql_exec"] for s in sql_save)
    commit_vals = sorted(s["commit_ms"] for s in sql_save)

    def simple_quantile(vals, p):
        if not vals:
            return None
        idx = min(len(vals) - 1, max(0, int(round((len(vals) - 1) * p))))
        return vals[idx]

    load_detail = [d for d in data["detail"] if d["ident"] == load_ident]
    load_sums = [s for s in data["summaries"] if s["ident"] == load_ident]

    def source_of(detail_row):
        ts = detail_row.get("ts")
        if ts is None:
            return "unattributed_no_timestamp"
        if t0 is not None and t_end is not None and (t0 - 0.001) <= ts <= (t_end + 0.001):
            return "first_wave_periodic"
        w2 = waves[2]
        if (w2["requests"] > 0 and w2["t0"] is not None and w2["t_end"] is not None
                and (w2["t0"] - 0.001) <= ts <= (w2["t_end"] + 0.001)):
            return "second_wave_periodic"
        disc_ts = [e["ts"] for e in game_events
                   if e["kind"] in ("disconnect_request", "shutdown_request", "shutdown_reply")
                   and e.get("ts") is not None]
        if disc_ts and ts >= min(disc_ts) - 0.001:
            return "disconnect_or_shutdown"
        return "other"

    def source_counts(rows):
        out = {}
        for r in rows:
            k = source_of(r)
            out[k] = out.get(k, 0) + 1
        return out

    def metric_block(rows):
        if not rows:
            return {"sample_count": 0}
        def q(vals, p):
            if not vals:
                return None
            vs = sorted(vals)
            return vs[min(len(vs) - 1, max(0, int(round((len(vs) - 1) * p))))]
        out = {"sample_count": len(rows)}
        for key in ("sql_n", "queue_ms", "service_ms"):
            vals = [r[key] for r in rows]
            out[key] = {
                "sum": sum(vals),
                "mean": round(sum(vals) / len(vals), 6),
                "p50": q(vals, 0.5),
                "p95": q(vals, 0.95),
                "max": max(vals),
            }
        return out

    doc.update({
        "db_totals": {"tot_lines": len(data["tot"]), "last_tot": data["tot"][-1]},
        "save_p95": p95,
        "save_p50": p50,
        "weighted_estimate": {
            "method": ("slow lines weight=1; fast sampled lines (service<slow_ms and global n%every==0) "
                       "weight=(N-S)/M from actual observed sampling rate (not every hard-coded; safe under mixed ident load)"),
            "label": "sampled weighted estimate (NOT exact full-wave distribution)",
            "N_first_sends": N,
            "slow_lines_in_first": S,
            "fast_sampled_lines_in_first": M,
            "fast_weight_per_sample": round(w_fast, 6),
            "ambiguous_lines_included": weighted_ambiguous,
            "total_weight": weight_total,
            "min_weight_required": min_weight,
            **est,
        },
        "save_detail_counts": {
            "detail_lines": len(save_detail),
            "slow_lines": len(slow_save),
            "fast_sampled_lines": len([d for d in save_detail if d["service_ms"] < slow_ms]),
        },
        "sample_source": {
            "detail_lines": source_counts(save_detail),
            "slow_lines": source_counts(slow_save),
            "note": ("first_wave_periodic/second_wave_periodic 按 game-svr 周期发送/应答时间窗归属；"
                     "disconnect_or_shutdown 按区断线/关服日志时间；unattributed_no_timestamp 单列"),
        },
        "sql_summary": {
            "sample_count": len(sql_save),
            "sql_exec_sum": sum(sql_vals),
            "sql_exec_mean": round(sum(sql_vals) / len(sql_vals), 6),
            "sql_exec_p50": simple_quantile(sql_vals, 0.5),
            "sql_exec_p95": simple_quantile(sql_vals, 0.95),
            "commit_ms_p50": simple_quantile(commit_vals, 0.5),
            "commit_ms_p95": simple_quantile(commit_vals, 0.95),
            "commit_ms_max": max(commit_vals),
            "source": "[DB6000_SQL] same sampling cadence (every/slow); sampled, not full-wave",
        },
        "load_summary": {
            "detail_lines": len(load_detail),
            "summary_snapshots": len(load_sums),
        },
        "detail_metric_summary": {
            "note": ("per-ident [DB6000] detail samples (sampled: every/slow, not full-wave); "
                     "sql_n/queue_ms/service_ms come from detail lines (DB6000_SQL only has sql_exec/commit_ms)"),
            "save": metric_block(save_detail),
            "load": metric_block(load_detail),
        },
        "ok": bool(p95_pass and p50_pass),
        "rc": 0 if (p95_pass and p50_pass) else 1,
    })
    return doc, doc["rc"]


def _synth_log(values, every=100, slow_ms=200, p50_override=None, with_sum=True,
               with_tot=True, with_sql=True, drop_all_detail=False,
               extra_lines=None, duplicate_detail=False, malformed=False):
    """合成 game/db 日志：values = 2000 个 save service_ms；n=1..N，时间 600..800s。"""
    n_total = len(values)
    game_lines = []
    db_lines = []
    base = 600.0
    replies = []
    for i, v in enumerate(values):
        t = base + i * 0.1
        ts = _fmt_sod(t)
        game_lines.append("%s [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot%d queryId=%d 记录 100 字节 link=0"
                          % (ts, i, 1000 + i))
        replies.append((t + 0.05, i, v))
    for t, i, _v in replies:
        ts = _fmt_sod(t)
        game_lines.append("%s [INF] 存档应答 queryId=%d ChrName=dbot%d Ident=1102 Recog=1" % (ts, 1000 + i, i))

    ring = []
    for i, v in enumerate(values):
        n = i + 1
        ts = _fmt_sod(base + i * 0.1 + 0.05)
        is_slow = v >= slow_ms
        emit = (n % every == 0) or is_slow
        if emit and not drop_all_detail:
            db_lines.append("%s [INF] [DB6000] n=%d conn=1 ident=101 queue_ms=0 service_ms=%d sql_n=10 chr=dbot%d ok=1"
                            % (ts, n, v, i))
        if emit and with_sql:
            db_lines.append("%s [INF] [DB6000_SQL] n=%d conn=1 ident=101 sql_exec=10 commit_ms=5 chr=dbot%d ok=1"
                            % (ts, n, i))
        ring.append(v)
        if len(ring) > 1024:
            ring.pop(0)
        if n % every == 0:
            if with_sum:
                s = sorted(ring)
                p50 = s[int(round((len(s) - 1) * 0.5))]
                p90 = s[int(round((len(s) - 1) * 0.9))]
                if p50_override is not None:
                    p50 = p50_override
                db_lines.append("%s [INF] [DB6000_SUM] ident=101 count=%d p50_ms≈%s p90_ms≈%s max_ms=%s"
                                % (ts, len(ring), p50, p90, s[-1]))
            if with_tot:
                db_lines.append("%s [INF] [DB6000_TOT] n=%d conns=1" % (ts, n))
    if duplicate_detail and not drop_all_detail:
        # 重复第一条可打印明细的 n
        for ln in db_lines:
            if "[DB6000] " in ln:
                db_lines.append(ln.replace("n=", "n=", 1))
                break
    if malformed:
        db_lines.append("bad ts [INF] [DB6000] n=x conn=1 ident=101")
    if extra_lines:
        db_lines.extend(extra_lines)
    return "\n".join(game_lines) + "\n", "\n".join(db_lines) + "\n"


def _fmt_sod(sec: float) -> str:
    hh = int(sec // 3600) % 24
    mm = int((sec % 3600) // 60)
    ss = int(sec % 60)
    ms = int(round((sec - int(sec)) * 1000))
    if ms >= 1000:
        ss += 1
        ms -= 1000
    return "%02d:%02d:%02d.%03d" % (hh, mm, ss, ms)


def _synth_mixed_log(values, stride=3, every=100, slow_ms=200):
    """混合 ident 合成日志：每 stride 个全局 6000 请求中恰有 1 个 save(ident=101)，其余 load(ident=100)。

    用于 P2-4：save fast 抽样按全局 n%every==0 命中，数量受混合比影响；验证实际抽样率权重
    恢复 total_weight≈N 而不是因权重<0.8N 误 rc2。
    """
    n_total = len(values)
    game_lines = []
    base = 600.0
    for i, _v in enumerate(values):
        t = base + i * 0.1
        game_lines.append("%s [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot%d queryId=%d 记录 100 字节 link=0"
                          % (_fmt_sod(t), i, 1000 + i))
        game_lines.append("%s [INF] 存档应答 queryId=%d ChrName=dbot%d Ident=1102 Recog=1"
                          % (_fmt_sod(t + 0.05), 1000 + i, i))
    db_lines = []
    ring = []
    save_idx = -1
    last_ts = None
    max_g = n_total * stride
    for g in range(1, max_g + 1):
        is_save = (g % stride == 0)
        if is_save:
            save_idx += 1
            v = values[save_idx]
            ident = 101
            chr_name = "dbot%d" % save_idx
            ts = base + save_idx * 0.1 + 0.05
        else:
            v = 50
            ident = 100
            chr_name = "dbot0"
            ts = base + (g // stride) * 0.1 + 0.02
        last_ts = ts
        emit = (g % every == 0) or (is_save and v >= slow_ms)
        if emit:
            db_lines.append("%s [INF] [DB6000] n=%d conn=1 ident=%d queue_ms=0 service_ms=%d sql_n=10 chr=%s ok=1"
                            % (_fmt_sod(ts), g, ident, v, chr_name))
        if emit and is_save:
            db_lines.append("%s [INF] [DB6000_SQL] n=%d conn=1 ident=101 sql_exec=10 commit_ms=5 chr=%s ok=1"
                            % (_fmt_sod(ts), g, chr_name))
        if is_save:
            ring.append(v)
            if len(ring) > 1024:
                ring.pop(0)
        if g % every == 0:
            if ring:
                s = sorted(ring)
                p50 = s[int(round((len(s) - 1) * 0.5))]
                p90 = s[int(round((len(s) - 1) * 0.9))]
                db_lines.append("%s [INF] [DB6000_SUM] ident=101 count=%d p50_ms≈%s p90_ms≈%s max_ms=%s"
                                % (_fmt_sod(ts), len(ring), p50, p90, s[-1]))
            db_lines.append("%s [INF] [DB6000_TOT] n=%d conns=1" % (_fmt_sod(ts), g))
    return "\n".join(game_lines) + "\n", "\n".join(db_lines) + "\n"


def selftest() -> int:
    checks = []

    def chk(name, cond):
        checks.append((name, bool(cond)))

    # 2000 分布：1900 x 50ms + 100 x 250ms（无 >500；C500=0）
    good_vals = [50] * 1900 + [250] * 100
    g, d = _synth_log(good_vals)
    doc, rc = summarize(d, g)
    chk("2000 synthetic good distribution rc=0",
        rc == 0 and doc["ok"] and doc["save_p95"]["pass"] and doc["save_p50"]["pass"])
    chk("p95 slow-census exact pass (C500=0,N=2000)",
        doc["save_p95"]["C500_gt_500ms"] == 0 and doc["save_p95"]["N_first_sends"] == 2000)
    chk("p50 rolling snapshot worst<=150",
        doc["save_p50"]["worst_p50_ms"] <= 150 and doc["save_p50"]["snapshots_valid_count_ge_min"] >= 1)
    w = doc["weighted_estimate"]
    chk("weighted estimate weight>=0.8*N and p50≈50",
        w["total_weight"] >= 1600 and 45 <= w["p50_ms"] <= 55 and w["mean_ms"] > 0)
    chk("sql summary parsed", doc["sql_summary"]["sample_count"] > 0 and doc["sql_summary"]["commit_ms_max"] == 5)
    chk("bad_lines empty", doc["bad_lines"] == [])
    expected_detail = len([i for i, x in enumerate(good_vals)
                           if x >= 200 or ((i + 1) % 100 == 0)])
    chk("sample_source separates first-wave periodic vs others",
        doc["sample_source"]["slow_lines"].get("first_wave_periodic", 0) == 100
        and doc["sample_source"]["detail_lines"].get("first_wave_periodic", 0) == expected_detail)
    chk("detail_metric_summary has sql_n/queue_ms/service_ms",
        doc["detail_metric_summary"]["save"]["sample_count"] > 0
        and "service_ms" in doc["detail_metric_summary"]["save"]
        and "sql_n" in doc["detail_metric_summary"]["save"]
        and "queue_ms" in doc["detail_metric_summary"]["save"])

    # P2-4 混合 ident: 每 stride 个全局请求 1 个 save；fast 抽样数受混合比影响，按实际抽样率权重仍≈N
    gm, dm = _synth_mixed_log(good_vals, stride=3, every=100, slow_ms=200)
    doc_mix, rc_mix = summarize(dm, gm)
    chk("mixed ident load+save weighting uses observed sampling rate (rc=0, weight≈N)",
        rc_mix == 0 and doc_mix["weighted_estimate"]["fast_sampled_lines_in_first"] < 100
        and abs(doc_mix["weighted_estimate"]["total_weight"] - 2000.0) < 0.01)

    # P2-1 生产 trigger（带 ms）与 no_db（捕获不含 （未落库））真实格式解析
    prod_game = "\n".join([
        "12:00:00.000 [INF] 周期存档触发（SaveHumanRcdTime=600000ms）ChrName=dbot0",
        "12:00:00.100 [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot0 queryId=1 记录 1 字节 link=0",
        "12:00:00.500 [INF] 存档应答 queryId=1 ChrName=dbot0 Ident=1102 Recog=1",
        "12:00:00.600 [INF] 周期存档节流：DB 链路未装配 ⇒ 跳过 ChrName:dbot2（未落库）",
    ]) + "\n"
    wv_prod, ev_prod = parse_game_waves(prod_game)
    chk("production trigger format (ms) parsed and T0 uses earliest trigger/request",
        any(e["kind"] == "trigger" for e in ev_prod)
        and wv_prod[1]["t0_trigger"] == 12 * 3600
        and wv_prod[1]["t0_request"] == 12 * 3600 + 0.1
        and wv_prod[1]["t0"] == 12 * 3600)
    chk("production no_db regex captures chr without （未落库）",
        any(e["kind"] == "no_db" and e["chr"] == "dbot2" for e in ev_prod))

    # P1-2 正常格式关服请求须由后续关服触发 qid 两遍排除（不进 waves/activity）
    shut_game = "\n".join([
        "12:00:00.000 [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot0 queryId=1 记录 1 字节 link=0",
        "12:00:00.500 [INF] 存档应答 queryId=1 ChrName=dbot0 Ident=1102 Recog=1",
        "12:20:00.000 [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot1 queryId=2 记录 1 字节 link=0",
        "12:20:00.001 [INF] 关服存档触发 ChrName:dbot1 queryId=2",
        "12:20:00.100 [INF] 关服存档应答 queryId=2 ChrName=dbot1 Ident=1102 Recog=1",
    ]) + "\n"
    wv_s, ev_s = parse_game_waves(shut_game)
    chk("shutdown normal-format request excluded from periodic waves/activity",
        wv_s[1]["requests"] == 1 and wv_s[2]["requests"] == 0
        and any(e["kind"] == "shutdown_request" and e["qid"] == 2 for e in ev_s)
        and not any(e["kind"] == "request" and e["qid"] == 2 for e in ev_s))

    # p95 边界：正好 5% >500 (100/2000) PASS；101/2000 FAIL rc=1
    vals_5pct = [50] * 1900 + [600] * 100
    g, d = _synth_log(vals_5pct)
    doc, rc = summarize(d, g)
    chk("p95 boundary exactly 5% >500 => PASS",
        rc == 0 and doc["save_p95"]["C500_gt_500ms"] == 100 and doc["save_p95"]["pass"])
    vals_gt5 = [50] * 1899 + [600] * 101
    g, d = _synth_log(vals_gt5)
    doc, rc = summarize(d, g)
    chk("p95 boundary >5% >500 => FAIL rc=1",
        rc == 1 and not doc["save_p95"]["pass"] and doc["save_p95"]["C500_gt_500ms"] == 101)

    # p50 boundary: 150 PASS / 151 FAIL
    g, d = _synth_log(good_vals, p50_override=150)
    doc, rc = summarize(d, g)
    chk("p50 boundary 150ms => PASS", rc == 0 and doc["save_p50"]["worst_p50_ms"] == 150)
    g, d = _synth_log(good_vals, p50_override=151)
    doc, rc = summarize(d, g)
    chk("p50 boundary 151ms => FAIL rc=1",
        rc == 1 and not doc["save_p50"]["pass"] and doc["save_p50"]["worst_p50_ms"] == 151)

    # 慢行归属歧义：无时间戳的 >500 慢行保守计入 C500 导致边界失败
    g, d = _synth_log(vals_5pct)
    amb = " [INF] [DB6000] n=9999 conn=1 ident=101 queue_ms=0 service_ms=600 sql_n=0 chr=dbot9999 ok=1"
    doc, rc = summarize(d + amb + "\n", g)
    chk("ambiguous slow line counted conservatively => rc=1",
        rc == 1 and doc["save_p95"]["ambiguous_slow_counted_as_C500"] >= 1
        and not doc["save_p95"]["pass"])

    # 缺 SUMMARY / 缺 TOT / 权重不足 / 坏行 / 重复 n => rc=2
    g, d = _synth_log(good_vals, with_sum=False)
    doc, rc = summarize(d, g)
    chk("missing SUMMARY => rc=2", rc == 2 and any("DB6000_SUM" in e for e in doc["errors"]))
    g, d = _synth_log(good_vals, with_tot=False)
    doc, rc = summarize(d, g)
    chk("missing TOT => rc=2", rc == 2 and any("DB6000_TOT" in e for e in doc["errors"]))
    g, d = _synth_log(good_vals, drop_all_detail=True)
    doc, rc = summarize(d, g)
    chk("insufficient detail weight => rc=2",
        rc == 2 and any("insufficient weighted detail sample" in e for e in doc["errors"]))
    g, d = _synth_log(good_vals, malformed=True)
    doc, rc = summarize(d, g)
    chk("malformed DB6000 line => rc=2", rc == 2 and len(doc["bad_lines"]) >= 1)
    g, d = _synth_log(good_vals, duplicate_detail=True)
    doc, rc = summarize(d, g)
    chk("duplicate n => rc=2", rc == 2 and any("duplicate n" in b["why"] for b in doc["bad_lines"]))
    g, d = _synth_log(good_vals, with_sql=False)
    doc, rc = summarize(d, g)
    chk("no DB6000_SQL => rc=2", rc == 2 and any("DB6000_SQL" in e for e in doc["errors"]))

    # 首轮/第二波归属：第二波慢行/快速行不污染首轮（小规模 N 会因权重不足 fail-closed，
    # 这里只验证 game wave 解析与归属 helper 经 summarize 的 window 计算）
    g2 = "\n".join([
        "12:00:00.000 [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot0 queryId=1 记录 1 字节 link=0",
        "12:00:01.000 [INF] 存档应答 queryId=1 ChrName=dbot0 Ident=1102 Recog=1",
        "12:10:00.000 [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot0 queryId=2 记录 1 字节 link=0",
        "12:10:01.000 [INF] 存档应答 queryId=2 ChrName:dbot0 Ident=1102 Recog=1",
        "12:00:00.500 [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot1 queryId=3 记录 1 字节（区断线）",
        "12:20:00.000 [INF] 存档请求已发（DB_SAVEHUMANRCD）ChrName:dbot0 queryId=4 记录 1 字节（关服绕过 gate）",
    ]) + "\n"
    wv, _ = parse_game_waves(g2)
    chk("first/second wave split + disconnect/shutdown excluded",
        wv[1]["requests"] == 1 and wv[1]["acks"] == 1 and wv[1]["t0"] == 12 * 3600
        and wv[2]["requests"] == 1 and wv[2]["acks"] == 1)

    # P3: 非 save/load ident 允许空 chr；save/load 空 chr 判坏行
    d_other, bad_other = parse_db_log(
        "12:00:00.000 [INF] [DB6000] n=1 conn=1 ident=999 queue_ms=0 service_ms=10 sql_n=0 chr= ok=1\n")
    d_save, bad_save = parse_db_log(
        "12:00:00.000 [INF] [DB6000] n=2 conn=1 ident=101 queue_ms=0 service_ms=10 sql_n=0 chr= ok=1\n")
    chk("empty chr allowed for other ident, rejected for save/load ident",
        len(d_other["detail"]) == 1 and d_other["detail"][0]["chr"] == "" and bad_other == []
        and len(d_save["detail"]) == 0 and any("empty chr" in b["why"] for b in bad_save))

    for name, ok in checks:
        print(("PASS " if ok else "FAIL ") + name)
    n = sum(1 for _, ok in checks if ok)
    all_ok = n == len(checks)
    print("db6000_summary selftest: " + ("GREEN %d/%d" % (n, len(checks)) if all_ok else "RED"))
    return 0 if all_ok else 1


def _write_json(path: str, doc: dict) -> None:
    with open(path, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(doc, fh, ensure_ascii=False, indent=2)
        fh.write("\n")


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="DB6000 probe log summary (read-only)")
    ap.add_argument("--log", help="db-srv.out.log path")
    ap.add_argument("--game-log", help="game-svr.out.log path (default sibling game-svr.out.log)")
    ap.add_argument("--json", help="output JSON path")
    ap.add_argument("--save-ident", type=int, default=DEFAULT_SAVE_IDENT)
    ap.add_argument("--load-ident", type=int, default=DEFAULT_LOAD_IDENT)
    ap.add_argument("--every", type=int, default=DEFAULT_EVERY)
    ap.add_argument("--slow-ms", type=int, default=DEFAULT_SLOW_MS)
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv)
    if args.selftest:
        return selftest()
    if not args.log:
        ap.print_usage(sys.stderr)
        return 2
    game_log = args.game_log or os.path.join(os.path.dirname(os.path.abspath(args.log)), "game-svr.out.log")
    try:
        with open(args.log, encoding="utf-8", errors="replace") as fh:
            db_text = fh.read()
    except OSError as ex:
        doc = {"tool": "db6000_summary", "ok": False, "error": "read db log failed: %s" % ex, "rc": 2}
        if args.json:
            _write_json(args.json, doc)
        print("db6000_summary: " + doc["error"], file=sys.stderr)
        return 2
    try:
        with open(game_log, encoding="utf-8", errors="replace") as fh:
            game_text = fh.read()
    except OSError as ex:
        doc = {"tool": "db6000_summary", "ok": False, "error": "read game log failed: %s" % ex, "rc": 2}
        if args.json:
            _write_json(args.json, doc)
        print("db6000_summary: " + doc["error"], file=sys.stderr)
        return 2
    doc, rc = summarize(db_text, game_text, args.save_ident, args.load_ident, args.every, args.slow_ms)
    doc["inputs"] = {
        "log": args.log,
        "log_sha256": hashlib.sha256(db_text.encode("utf-8", errors="replace")).hexdigest(),
        "game_log": game_log,
        "game_log_sha256": hashlib.sha256(game_text.encode("utf-8", errors="replace")).hexdigest(),
    }
    if args.json:
        _write_json(args.json, doc)
    if rc == 2:
        for e in doc.get("errors", []):
            print("ERROR " + e, file=sys.stderr)
        print("db6000_summary: INPUT_ERROR rc=2")
        return 2
    for e in doc.get("errors", []):
        print("ERROR " + e, file=sys.stderr)
    print("DB6000 p95_pass=%s C500=%d N=%d | p50_pass=%s worst_p50=%s | weighted p50=%s p95=%s mean=%s" % (
        doc["save_p95"]["pass"], doc["save_p95"]["C500_gt_500ms"], doc["save_p95"]["N_first_sends"],
        doc["save_p50"]["pass"], doc["save_p50"]["worst_p50_ms"],
        doc["weighted_estimate"]["p50_ms"], doc["weighted_estimate"]["p95_ms"],
        doc["weighted_estimate"]["mean_ms"]))
    print("db6000_summary: %s rc=%d" % ("PASS" if rc == 0 else "FAIL", rc))
    return rc


if __name__ == "__main__":
    raise SystemExit(main())
