#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""p01_guard_postprocess.py — P0-1 主门只读后处理（不改 load_report.py / load_gate.ps1）。

输入：load_stats.ndjson + mem_gc_dump.ndjson + gc_ready_*.json（校验）+ dump_markers.ndjson /
      dump_<idx>.json（同 idx 以每点原子文件为准）+ count。
输出：p01_guard_postprocess.json（原子 temp+move）。
判定：相邻 row 差分 [u_i,u_{i+1})；区间与任一 diag_guard 半开 [g0,g1) 相交（start<g1 且
      end>g0）=> 整区间排除（保守）。guard 起点 = snapshot_start_uptime_ms - guard_pre_ms(2s)
      （不用 gc_done/哨兵结束时刻）；终点 = effective_dump_end + grace_ms(20s)；
      effective_dump_end = min(实际 dump_done, dump_timeout, dump_start+120s)；缺 dump_done/start
      按 fallback：dump_missing=true 且 effective=snapshot_start_uptime_ms+120s；多点 guard 并集。
主门：included tick P50<=100ms、P99<=200ms、tick_samples_included>0、无 no_ack、
      conn_lost_included==0、internal_errors_included==0、login 阈值同 R5；全过 rc=0，否则 rc=1。
用法：
  p01_guard_postprocess.py --load-stats ... --gc-dump ... --gc-ready-dir ... \
      --dump-markers ... --count 1000 --out ...
  p01_guard_postprocess.py --selftest
"""
import argparse
import json
import os
import sys
import tempfile

BUDGET_MS = 120000
GUARD_PRE_MS = 2000
GRACE_MS = 20000
SLOW_WARN_MS = 100
SLOW_FAIL_MS = 200

REQUIRED_COUNTERS = (
    "tick_samples", "probe_sent", "good_tick_frames",
    "conn_lost", "internal_errors",
    "login_conn_no_resp", "login_conn_no_resp_rx0", "conn_err_timeout", "conn_err_reset",
)


def _read_json_lines(path):
    rows = []
    with open(path, "r", encoding="utf-8-sig") as f:
        for ln, raw in enumerate(f, 1):
            s = raw.strip()
            if not s:
                continue
            try:
                obj = json.loads(s)
            except Exception as e:
                raise ValueError("bad JSON %s:%d: %s" % (path, ln, e))
            if isinstance(obj, list):
                rows.extend(obj)
            else:
                rows.append(obj)
    return rows


def _read_marker_file(path):
    objs = []
    with open(path, "r", encoding="utf-8-sig") as f:
        raw = f.read().strip()
    if not raw:
        return objs
    try:
        v = json.loads(raw)
        if isinstance(v, dict):
            return [v]
        if isinstance(v, list):
            return [x for x in v if isinstance(x, dict)]
    except Exception:
        pass
    for ln, line in enumerate(raw.splitlines(), 1):
        s = line.strip()
        if not s:
            continue
        try:
            v = json.loads(s)
        except Exception as e:
            raise ValueError("bad marker line %s:%d: %s" % (path, ln, e))
        if isinstance(v, dict):
            objs.append(v)
    return objs


def _load_markers(gc_ready_dir, markers_path):
    by_idx = {}
    sources = {}
    errors = []
    if markers_path and os.path.isfile(markers_path):
        for ln, m in enumerate(_read_marker_file(markers_path), 1):
            idx = m.get("trigger_index")
            if not isinstance(idx, int):
                errors.append("aggregate marker %d missing int trigger_index" % ln)
                continue
            if m.get("schema") != "p01-dump-marker/1":
                errors.append("aggregate marker idx %d bad schema %r" % (idx, m.get("schema")))
                continue
            by_idx[idx] = m
            sources[idx] = "aggregate"
    if gc_ready_dir and os.path.isdir(gc_ready_dir):
        for name in sorted(os.listdir(gc_ready_dir)):
            if not (name.startswith("dump_") and name.endswith(".json")):
                continue
            stem = name[len("dump_"):-len(".json")]
            if not stem.isdigit():
                continue
            stem_idx = int(stem)
            p = os.path.join(gc_ready_dir, name)
            for m in _read_marker_file(p):
                idx = m.get("trigger_index")
                if not isinstance(idx, int):
                    errors.append("marker %s missing int trigger_index" % name)
                    continue
                if idx != stem_idx:
                    errors.append("marker %s trigger_index %d mismatch filename idx %d" % (name, idx, stem_idx))
                    continue
                if m.get("schema") != "p01-dump-marker/1":
                    errors.append("marker %s bad schema %r" % (name, m.get("schema")))
                    continue
                by_idx[idx] = m
                sources[idx] = "per_point"
    return by_idx, sources, errors


def _num(m, key):
    v = m.get(key)
    return v if isinstance(v, (int, float)) and not isinstance(v, bool) else None


def _compute_guards(snapshots, markers, marker_sources,
                    budget_ms=BUDGET_MS, guard_pre_ms=GUARD_PRE_MS, grace_ms=GRACE_MS):
    guards = []
    errors = []
    for idx in sorted(snapshots):
        s = snapshots[idx]
        start_up = _num(s, "snapshot_start_uptime_ms")
        start_wall = _num(s, "snapshot_start_t_ms")
        gc_done_up = _num(s, "gc_done_uptime_ms")
        if start_up is None or start_wall is None or gc_done_up is None:
            errors.append("snapshot %s missing snapshot_start/gc_done uptime/wall" % idx)
            continue
        if gc_done_up < start_up:
            errors.append("snapshot %s gc_done_uptime < snapshot_start_uptime" % idx)
        anchor = start_up - start_wall
        m = markers.get(idx)
        msource = marker_sources.get(idx, "missing")
        dump_start_up = dump_done_up = dump_timeout_up = None
        missing = True
        reason = "no_marker"
        if m is not None:
            ds = _num(m, "dump_start_t_ms")
            dd = _num(m, "dump_done_t_ms")
            dt = _num(m, "dump_timeout_t_ms")
            if ds is not None:
                dump_start_up = ds + anchor
            if dd is not None:
                dump_done_up = dd + anchor
            if dt is not None:
                dump_timeout_up = dt + anchor
            reason = str(m.get("reason") or "")
            missing = bool(m.get("dump_missing"))
            if reason == "driver_timeout":
                missing = True
                effective = start_up + budget_ms
            elif dump_start_up is None:
                missing = True
                if not reason:
                    reason = "missing_start"
                effective = start_up + budget_ms
            else:
                limit = dump_start_up + budget_ms
                if dump_done_up is not None:
                    eff_candidates = [dump_done_up, limit]
                    if dump_timeout_up is not None:
                        eff_candidates.append(dump_timeout_up)
                    effective = min(eff_candidates)
                    if dump_done_up > limit or (dump_timeout_up is not None and dump_done_up > dump_timeout_up):
                        missing = True
                        if not reason:
                            reason = "over_budget"
                elif dump_timeout_up is not None:
                    effective = min(dump_timeout_up, limit)
                    missing = True
                    if not reason:
                        reason = "timeout"
                else:
                    effective = limit
                    missing = True
                    if not reason:
                        reason = "missing_done"
        else:
            effective = start_up + budget_ms
        g0 = start_up - guard_pre_ms
        g1 = effective + grace_ms
        if g1 <= g0:
            errors.append("snapshot %s non-positive guard interval" % idx)
        guards.append({
            "trigger_index": idx,
            "snapshot_start_uptime_ms": int(start_up),
            "gc_done_uptime_ms": int(gc_done_up),
            "gc_duration_ms": int(gc_done_up - start_up),
            "anchor_offset_ms": int(anchor),
            "guard_start_uptime_ms": int(g0),
            "guard_end_uptime_ms": int(g1),
            "effective_dump_end_uptime_ms": int(effective),
            "dump_start_uptime_ms": None if dump_start_up is None else int(dump_start_up),
            "dump_done_uptime_ms": None if dump_done_up is None else int(dump_done_up),
            "dump_timeout_uptime_ms": None if dump_timeout_up is None else int(dump_timeout_up),
            "dump_missing": bool(missing),
            "reason": reason,
            "marker_source": msource,
        })
    return guards, errors


def _merge_union(guards):
    ivs = sorted([(g["guard_start_uptime_ms"], g["guard_end_uptime_ms"]) for g in guards])
    merged = []
    for a, b in ivs:
        if not merged or a > merged[-1][1]:
            merged.append([a, b])
        else:
            if b > merged[-1][1]:
                merged[-1][1] = b
    return [(a, b) for a, b in merged]


def _overlaps(intervals, a, b):
    return [g["trigger_index"] for g in intervals
            if a < g["guard_end_uptime_ms"] and b > g["guard_start_uptime_ms"]]


def _quantile_from_hist(hist, q, bucket_ms=1):
    total = sum(hist)
    if total <= 0:
        return None
    need = q * total
    cum = 0
    for i, c in enumerate(hist):
        cum += c
        if cum >= need:
            return i * bucket_ms
    return (len(hist) - 1) * bucket_ms


def _slow_count(hist, threshold_ms, bucket_ms=1):
    if not hist:
        return 0
    return sum(c for i, c in enumerate(hist) if i * bucket_ms > threshold_ms)


def _scalar_delta(prev, nxt, key):
    a = prev.get(key)
    b = nxt.get(key)
    if isinstance(a, bool) or isinstance(b, bool):
        return None
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        d = b - a
        if isinstance(a, int) and isinstance(b, int):
            return int(d)
        return d
    return None


def process(load_stats, gc_dump, gc_ready_dir, dump_markers, count,
            budget_ms=BUDGET_MS, guard_pre_ms=GUARD_PRE_MS, grace_ms=GRACE_MS,
            slow_warn_ms=SLOW_WARN_MS, slow_fail_ms=SLOW_FAIL_MS):
    result = {
        "schema": "p01-guard-postprocess/1",
        "inputs": {
            "load_stats": load_stats, "gc_dump": gc_dump, "gc_ready_dir": gc_ready_dir,
            "dump_markers": dump_markers, "count": count,
            "budget_ms": budget_ms, "guard_pre_ms": guard_pre_ms, "grace_ms": grace_ms,
        },
        "errors": [],
        "warnings": [],
    }
    errors = result["errors"]
    warnings = result["warnings"]

    rows = _read_json_lines(load_stats)
    if not rows:
        errors.append("empty load_stats")
        return _finish(result)
    needed_row = ("uptime_ms", "hist", "hist_bucket_ms", "login_ok") + REQUIRED_COUNTERS
    for i, r in enumerate(rows):
        missing = [k for k in needed_row if k not in r]
        if missing:
            errors.append("load_stats row %d missing keys: %s" % (i, ",".join(missing)))
            return _finish(result)
    bucket_ms = int(rows[-1].get("hist_bucket_ms") or 1)
    if bucket_ms <= 0:
        bucket_ms = 1

    gc_rows = _read_json_lines(gc_dump) if gc_dump and os.path.isfile(gc_dump) else []
    snapshots = {}
    meta = None
    for r in gc_rows:
        ev = r.get("event")
        if ev == "meta" and meta is None:
            meta = r
        elif ev == "snapshot":
            idx = r.get("trigger_index")
            if isinstance(idx, int):
                snapshots[idx] = r
    if not snapshots:
        errors.append("no_gc_snapshots")
    result["gc_meta"] = meta
    result["gc_snapshot_count"] = len(snapshots)
    if meta is None:
        errors.append("missing_gc_meta")
    else:
        off = meta.get("uptime_offset_ms")
        if off is None:
            off = meta.get("anchor_offset_ms")
        off2 = meta.get("anchor_offset_ms")
        if off is None and off2 is None:
            errors.append("gc meta missing uptime_offset_ms/anchor_offset_ms")
        if off not in (0, None) or (off2 is not None and off2 != 0):
            errors.append("gc meta uptime_offset/anchor_offset != 0: %r/%r" % (off, off2))
        if not meta.get("uptime_anchor"):
            errors.append("gc meta missing uptime_anchor")
        marks = meta.get("marks_ms")
        active = meta.get("active_marks_ms")
        skipped = meta.get("skipped_ms")
        expected = None
        if active is not None:
            expected = len(active)
        elif marks is not None:
            expected = len(marks) - (len(skipped) if skipped is not None else 0)
        else:
            errors.append("gc meta missing marks_ms/active_marks_ms")
        result["gc_expected_snapshots"] = expected
        if expected is not None and expected != len(snapshots):
            errors.append("snapshot count %d != meta expected %d" % (len(snapshots), expected))
        result["gc_anchor"] = {
            "uptime_anchor": meta.get("uptime_anchor"),
            "uptime_offset_ms": off,
            "anchor_offset_ms": off2 if off2 is not None else off,
            "marks_ms": marks,
            "skipped_ms": skipped,
            "active_marks_ms": active,
        }

    ready_checked = 0
    seen_ready = set()
    if gc_ready_dir and os.path.isdir(gc_ready_dir):
        for name in sorted(os.listdir(gc_ready_dir)):
            if not (name.startswith("gc_ready_") and name.endswith(".json")):
                continue
            p = os.path.join(gc_ready_dir, name)
            try:
                with open(p, "r", encoding="utf-8-sig") as f:
                    sent = json.load(f)
            except Exception as e:
                errors.append("bad sentinel %s: %s" % (name, e))
                continue
            idx = sent.get("trigger_index")
            if idx not in snapshots:
                errors.append("sentinel %s trigger_index %r has no snapshot" % (name, idx))
                continue
            seen_ready.add(idx)
            ready_checked += 1
            for key in ("snapshot_start_t_ms", "snapshot_start_uptime_ms",
                        "gc_done_t_ms", "gc_done_uptime_ms"):
                if sent.get(key) != snapshots[idx].get(key):
                    errors.append("sentinel %s %s mismatch snapshot" % (name, key))
    for idx in sorted(snapshots):
        if idx not in seen_ready:
            errors.append("missing sentinel gc_ready_%d.json" % idx)
    result["gc_ready_checked"] = ready_checked

    markers, marker_sources, merrs = _load_markers(gc_ready_dir, dump_markers)
    errors.extend(merrs)
    guards, gerrs = _compute_guards(snapshots, markers, marker_sources,
                                    budget_ms=budget_ms, guard_pre_ms=guard_pre_ms, grace_ms=grace_ms)
    errors.extend(gerrs)
    result["guards"] = guards
    result["guard_union"] = [{"start": a, "end": b} for a, b in _merge_union(guards)]
    result["dump_missing_indices"] = [g["trigger_index"] for g in guards if g["dump_missing"]]
    if guards and any(g["dump_missing"] for g in guards):
        warnings.append("dump_missing:" + ",".join(str(g["trigger_index"]) for g in guards if g["dump_missing"]))

    base_idx = None
    for i, r in enumerate(rows):
        if isinstance(r.get("login_ok"), (int, float)) and r["login_ok"] >= count:
            base_idx = i
            break
    steady_base_found = base_idx is not None
    if base_idx is None:
        base_idx = 0
    result["steady_base_found"] = steady_base_found
    result["steady_base_row"] = base_idx
    if not steady_base_found:
        warnings.append("steady_base_not_reached")

    uptimes = [r.get("uptime_ms") for r in rows]
    if any(not isinstance(u, (int, float)) for u in uptimes):
        errors.append("non-numeric uptime_ms")
        return _finish(result)
    if any(uptimes[i + 1] <= uptimes[i] for i in range(len(uptimes) - 1)):
        errors.append("non-increasing uptime_ms")
        return _finish(result)

    intervals = []
    counter_total = {k: 0 for k in REQUIRED_COUNTERS}
    counter_included = {k: 0 for k in REQUIRED_COUNTERS}
    counter_excluded = {k: 0 for k in REQUIRED_COUNTERS}
    hist_len = len(rows[base_idx].get("hist", []))
    hist_total = [0] * hist_len
    hist_included = [0] * hist_len
    hist_excluded = [0] * hist_len
    included_intervals = []
    excluded_intervals = []
    all_delta_ok = True
    for i in range(base_idx, len(rows) - 1):
        a = rows[i]
        b = rows[i + 1]
        ha, hb = a.get("hist", []), b.get("hist", [])
        if len(ha) != hist_len or len(hb) != hist_len:
            errors.append("hist length mismatch at row %d" % i)
            all_delta_ok = False
            break
        hd = []
        for j in range(hist_len):
            d = hb[j] - ha[j]
            if d < 0:
                errors.append("negative hist delta row %d bucket %d: %s" % (i, j, d))
                all_delta_ok = False
            hd.append(d)
        deltas = {}
        for k in REQUIRED_COUNTERS:
            d = _scalar_delta(a, b, k)
            if d is None:
                errors.append("missing/non-numeric delta row %d key %s" % (i, k))
                all_delta_ok = False
                d = 0
            elif d < 0:
                errors.append("negative delta row %d key %s: %s" % (i, k, d))
                all_delta_ok = False
            deltas[k] = int(d)
            counter_total[k] += int(d)
        if sum(hd) != deltas["tick_samples"]:
            errors.append("row %d hist sum delta %d != tick_samples delta %d" % (i, sum(hd), deltas["tick_samples"]))
            all_delta_ok = False
        start, end = uptimes[i], uptimes[i + 1]
        overlap_ids = _overlaps(guards, start, end)
        excluded = bool(overlap_ids)
        iv = {
            "row_index": i,
            "start_uptime_ms": start,
            "end_uptime_ms": end,
            "tick_samples_delta": deltas["tick_samples"],
            "probe_sent_delta": deltas["probe_sent"],
            "good_tick_frames_delta": deltas["good_tick_frames"],
            "included": not excluded,
            "excluded_reason": "guard_intersect" if excluded else None,
            "overlap_guard_indices": overlap_ids if excluded else [],
            "deltas": deltas,
            "hist_delta": hd,
        }
        intervals.append(iv)
        for j in range(hist_len):
            hist_total[j] += hd[j]
        if excluded:
            excluded_intervals.append(i)
            for k in REQUIRED_COUNTERS:
                counter_excluded[k] += deltas[k]
            for j in range(hist_len):
                hist_excluded[j] += hd[j]
        else:
            included_intervals.append(i)
            for k in REQUIRED_COUNTERS:
                counter_included[k] += deltas[k]
            for j in range(hist_len):
                hist_included[j] += hd[j]

    conservation = {
        "all_delta_ok": all_delta_ok,
        "intervals_total": len(intervals),
        "intervals_included": len(included_intervals),
        "intervals_excluded": len(excluded_intervals),
        "samples_total_interval_sum": sum(hist_total),
        "samples_total_last_minus_base": rows[-1].get("tick_samples", 0) - rows[base_idx].get("tick_samples", 0),
        "samples_included": sum(hist_included),
        "samples_excluded": sum(hist_excluded),
    }
    conservation["included_plus_excluded_eq_total"] = (
        sum(hist_included) + sum(hist_excluded) == sum(hist_total))
    conservation["hist_sum_eq_tick_samples_total"] = (
        sum(hist_total) == counter_total["tick_samples"])
    conservation["last_minus_base_eq_interval_sum"] = (
        conservation["samples_total_last_minus_base"] == conservation["samples_total_interval_sum"])
    for k in REQUIRED_COUNTERS:
        base_v = rows[base_idx].get(k)
        last_v = rows[-1].get(k)
        conservation[k] = {
            "total": counter_total[k],
            "included": counter_included[k],
            "excluded": counter_excluded[k],
            "last_minus_base": (last_v - base_v) if isinstance(base_v, (int, float)) and isinstance(last_v, (int, float)) else None,
            "conserved": counter_included[k] + counter_excluded[k] == counter_total[k],
        }
    if not conservation["included_plus_excluded_eq_total"]:
        errors.append("included+excluded samples != total")
    if not conservation["last_minus_base_eq_interval_sum"]:
        errors.append("interval sample sum != last-base")
    for k in REQUIRED_COUNTERS:
        if not conservation[k]["conserved"]:
            errors.append("counter conservation failed: " + k)
        if conservation[k]["last_minus_base"] is not None and conservation[k]["last_minus_base"] != counter_total[k]:
            errors.append("counter interval sum != last-base: " + k)

    total_samples = sum(hist_total)
    included_samples = sum(hist_included)
    coverage_pct = round(100.0 * included_samples / total_samples, 4) if total_samples > 0 else 0.0
    p50 = _quantile_from_hist(hist_included, 0.50, bucket_ms)
    p90 = _quantile_from_hist(hist_included, 0.90, bucket_ms)
    p99 = _quantile_from_hist(hist_included, 0.99, bucket_ms)
    slow_incl_100 = _slow_count(hist_included, slow_warn_ms, bucket_ms)
    slow_incl_200 = _slow_count(hist_included, slow_fail_ms, bucket_ms)
    slow_excl_100 = _slow_count(hist_excluded, slow_warn_ms, bucket_ms)
    slow_excl_200 = _slow_count(hist_excluded, slow_fail_ms, bucket_ms)

    no_ack_intervals = [iv["row_index"] for iv in intervals
                        if iv["included"] and iv["probe_sent_delta"] > 0 and iv["good_tick_frames_delta"] == 0]
    zero_sample_intervals = [iv["row_index"] for iv in intervals
                             if iv["included"] and iv["tick_samples_delta"] == 0]
    zero_sample_no_ack_intervals = [iv["row_index"] for iv in intervals
                                    if iv["included"] and iv["tick_samples_delta"] == 0
                                    and iv["probe_sent_delta"] > 0 and iv["good_tick_frames_delta"] == 0]
    zero_sample_non_ack_intervals = [iv["row_index"] for iv in intervals
                                     if iv["included"] and iv["tick_samples_delta"] == 0
                                     and not (iv["probe_sent_delta"] > 0 and iv["good_tick_frames_delta"] == 0)]
    probe_incl = counter_included["probe_sent"]
    good_incl = counter_included["good_tick_frames"]
    tick_incl = counter_included["tick_samples"]
    if tick_incl == 0:
        if good_incl > 0:
            tick_missing_cause = "ack_without_valid_rtime"
        elif probe_incl == 0 and good_incl == 0:
            tick_missing_cause = "probe_not_armed_or_not_in_world"
        elif probe_incl > 0 and good_incl == 0:
            tick_missing_cause = "no_ack"
        else:
            tick_missing_cause = "no_samples"
    else:
        tick_missing_cause = None
    no_ack = bool((probe_incl > 0 and good_incl == 0) or no_ack_intervals or tick_missing_cause == "no_ack")
    ack = {
        "tick_samples_included": tick_incl,
        "probe_sent_included": probe_incl,
        "good_tick_frames_included": good_incl,
        "tick_missing_cause": tick_missing_cause,
        "no_ack_interval_count": len(no_ack_intervals),
        "no_ack_intervals": no_ack_intervals,
        "no_ack": no_ack,
        "zero_sample_interval_count": len(zero_sample_intervals),
        "zero_sample_intervals": zero_sample_intervals,
        "zero_sample_no_ack_intervals": zero_sample_no_ack_intervals,
        "zero_sample_non_ack_intervals": zero_sample_non_ack_intervals,
        "login_conn_no_resp_included": counter_included["login_conn_no_resp"],
        "login_conn_no_resp_rx0_included": counter_included["login_conn_no_resp_rx0"],
        "conn_err_timeout_included": counter_included["conn_err_timeout"],
        "login_conn_no_resp_excluded": counter_excluded["login_conn_no_resp"],
        "conn_err_timeout_excluded": counter_excluded["conn_err_timeout"],
    }

    peak_login = max((r.get("login_ok", 0) or 0) for r in rows)
    login_pct = round(100.0 * peak_login / count, 4) if count > 0 else 0.0
    login_thr = 95.0 if count >= 1000 else 100.0
    reasons = []
    if not steady_base_found:
        reasons.append("no_steady_base")
    if len(included_intervals) == 0:
        reasons.append("no_included_intervals")
    if included_samples <= 0:
        reasons.append("no_samples")
    if zero_sample_intervals:
        reasons.append("zero_sample_intervals")
        if zero_sample_non_ack_intervals and "no_samples" not in reasons:
            reasons.append("no_samples")
    if no_ack:
        reasons.append("no_ack")
    if p50 is None or p50 > 100:
        reasons.append("tick_p50_fail")
    if p99 is None or p99 > 200:
        reasons.append("tick_p99_fail")
    if counter_included["conn_lost"] != 0:
        reasons.append("conn_lost_nonzero")
    if counter_included["internal_errors"] != 0:
        reasons.append("internal_errors_nonzero")
    if login_pct < login_thr:
        reasons.append("login_fail")
    if p99 is not None and 100 < p99 <= 200:
        warnings.append("tick_p99_warn_gt_100")
    if counter_included["login_conn_no_resp"] > 0:
        warnings.append("login_conn_no_resp_included_nonzero")
    if counter_included["conn_err_timeout"] > 0:
        warnings.append("conn_err_timeout_included_nonzero")

    result["intervals"] = intervals
    result["hist"] = {
        "bucket_ms": bucket_ms,
        "included": hist_included,
        "excluded": hist_excluded,
        "total": hist_total,
    }
    result["conservation"] = conservation
    result["coverage_pct"] = coverage_pct
    result["counters"] = {
        "included": counter_included,
        "excluded": counter_excluded,
        "total": counter_total,
    }
    result["tick"] = {
        "samples_total": total_samples,
        "samples_included": included_samples,
        "samples_excluded": sum(hist_excluded),
        "p50_ms": p50,
        "p90_ms": p90,
        "p99_ms": p99,
        "slow_gt_100ms_included": slow_incl_100,
        "slow_gt_200ms_included": slow_incl_200,
        "slow_gt_100ms_excluded": slow_excl_100,
        "slow_gt_200ms_excluded": slow_excl_200,
    }
    result["ack"] = ack
    result["login"] = {
        "peak_login_ok": peak_login,
        "count": count,
        "success_pct": login_pct,
        "threshold_pct": login_thr,
        "ok": login_pct >= login_thr,
    }
    result["gate"] = {
        "reasons": reasons,
        "tick_p50_ok": p50 is not None and p50 <= 100,
        "tick_p99_ok": p99 is not None and p99 <= 200,
        "tick_samples_ok": tick_incl > 0,
        "zero_sample_intervals_ok": len(zero_sample_intervals) == 0,
        "no_ack_ok": not no_ack,
        "included_intervals_ok": len(included_intervals) > 0,
        "conn_lost_ok": counter_included["conn_lost"] == 0,
        "internal_errors_ok": counter_included["internal_errors"] == 0,
        "login_ok": login_pct >= login_thr,
        "all_green": (not errors) and all_delta_ok and not reasons,
    }
    result["verdict"] = "pass" if result["gate"]["all_green"] else "fail"
    return _finish(result)


def _finish(result):
    if "gate" not in result:
        result["gate"] = {"all_green": False, "reasons": list(result.get("errors", []))}
        result["verdict"] = "fail"
    if result.get("errors") and "reasons" in result.get("gate", {}):
        # errors are fail-closed: all_green must be False
        if not result["gate"].get("all_green"):
            pass
    result["exit_code"] = 0 if result.get("gate", {}).get("all_green") else 1
    return result


def _atomic_write_json(path, obj):
    d = os.path.dirname(os.path.abspath(path))
    if d and not os.path.isdir(d):
        os.makedirs(d, exist_ok=True)
    fd, tmp = tempfile.mkstemp(prefix=".p01_post_", suffix=".tmp", dir=d)
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as f:
            json.dump(obj, f, ensure_ascii=False, indent=2, sort_keys=True)
            f.write("\n")
            f.flush()
            try:
                os.fsync(f.fileno())
            except Exception:
                pass
        os.replace(tmp, path)
    finally:
        try:
            if os.path.exists(tmp):
                os.unlink(tmp)
        except Exception:
            pass


def selftest():
    passed = 0
    failed = 0

    def check(name, cond, detail=""):
        nonlocal passed, failed
        if cond:
            passed += 1
            print("P01_POST PASS %s %s" % (name, detail))
        else:
            failed += 1
            print("P01_POST FAIL %s %s" % (name, detail))

    def hist(n=202):
        return [0] * n

    def build_rows(times, login_fn, specs):
        """specs[i] = dict(buckets=[(idx,count)], probe=delta, ack=delta, conn_lost=delta...)
        applied as delta ending at times[i] (i>=1). good_tick delta must equal hist sum (ack)."""
        rows = []
        hcur = hist()
        acc = {k: 0 for k in REQUIRED_COUNTERS}
        for i, u in enumerate(times):
            if i > 0:
                spec = specs[i]
                for b, c in spec.get("buckets", []):
                    hcur = list(hcur)
                    hcur[b] += c
                ack_delta = sum(c for _, c in spec.get("buckets", []))
                acc["tick_samples"] += ack_delta
                acc["good_tick_frames"] += ack_delta
                acc["probe_sent"] += spec.get("probe", 0)
                acc["conn_lost"] += spec.get("conn_lost", 0)
                acc["internal_errors"] += spec.get("internal_errors", 0)
                acc["login_conn_no_resp"] += spec.get("no_resp", 0)
                acc["login_conn_no_resp_rx0"] += spec.get("no_resp_rx0", 0)
                acc["conn_err_timeout"] += spec.get("timeout", 0)
                acc["conn_err_reset"] += spec.get("reset", 0)
            rows.append({
                "t_ms": u, "uptime_ms": u, "login_ok": login_fn(i, u),
                "tick_samples": acc["tick_samples"],
                "tick_sum_ms": sum(j * c for j, c in enumerate(hcur)),
                "tick_max_ms": 0, "hist_bucket_ms": 1, "hist": list(hcur),
                "probe_sent": acc["probe_sent"], "good_tick_frames": acc["good_tick_frames"],
                "act_frames": 0, "conn_lost": acc["conn_lost"],
                "internal_errors": acc["internal_errors"],
                "login_conn_no_resp": acc["login_conn_no_resp"],
                "login_conn_no_resp_rx0": acc["login_conn_no_resp_rx0"],
                "conn_err_timeout": acc["conn_err_timeout"],
                "conn_err_reset": acc["conn_err_reset"],
            })
        return rows

    def write_stats(dirpath, rows):
        os.makedirs(dirpath, exist_ok=True)
        sp = os.path.join(dirpath, "load_stats.ndjson")
        with open(sp, "w", encoding="utf-8") as f:
            for r in rows:
                f.write(json.dumps(r) + "\n")
        return sp

    def snap(idx, start_up, start_wall, done_up, done_wall):
        return {"event": "snapshot", "trigger_index": idx, "at_ms": start_up,
                "snapshot_start_t_ms": start_wall, "snapshot_start_uptime_ms": start_up,
                "gc_done_t_ms": done_wall, "gc_done_uptime_ms": done_up,
                "duration_ms": done_up - start_up}

    def marker(idx, start_t=None, done_t=None, timeout_t=None, missing=False, reason="",
               schema="p01-dump-marker/1", **extra):
        m = {"schema": schema, "trigger_index": idx, "dump_start_t_ms": start_t,
             "dump_done_t_ms": done_t, "dump_timeout_t_ms": timeout_t,
             "dump_missing": missing, "reason": reason, "file": None, "bytes": 0}
        m.update(extra)
        return m

    def write_gc(gc_dir, snaps, meta=True):
        os.makedirs(gc_dir, exist_ok=True)
        p = os.path.join(gc_dir, "mem_gc_dump.ndjson")
        with open(p, "w", encoding="utf-8") as f:
            if meta:
                marks = [s["at_ms"] for s in snaps]
                f.write(json.dumps({"event": "meta", "uptime_ms": 0, "t_ms": 0,
                                    "marks_ms": marks, "skipped_ms": [],
                                    "active_marks_ms": marks,
                                    "uptime_anchor": "load_metrics.TickCount-_startTickMs",
                                    "uptime_offset_ms": 0, "anchor_offset_ms": 0}) + "\n")
            for s in snaps:
                f.write(json.dumps(s) + "\n")
        for s in snaps:
            idx = s["trigger_index"]
            with open(os.path.join(gc_dir, "gc_ready_%d.json" % idx), "w", encoding="utf-8") as f:
                json.dump({"trigger_index": idx, "idx": idx, "at_ms": s["at_ms"],
                           "snapshot_start_t_ms": s["snapshot_start_t_ms"],
                           "snapshot_start_uptime_ms": s["snapshot_start_uptime_ms"],
                           "gc_done_t_ms": s["gc_done_t_ms"],
                           "gc_done_uptime_ms": s["gc_done_uptime_ms"],
                           "duration_ms": s["duration_ms"]}, f)
        return p

    tmp = tempfile.mkdtemp(prefix="p01-post-selftest-")
    try:
        # --- F1: long-duration guard start uses snapshot_start (not gc_done); all excluded ---
        d1 = os.path.join(tmp, "f1"); g1 = os.path.join(d1, "gc")
        times = [0, 5000, 10000, 15000, 20000, 25000]
        specs = [{}] + [{"buckets": [(5, 1)], "probe": 1} for _ in range(5)]
        rows = build_rows(times, lambda i, u: 10 if u >= 10000 else 5, specs)
        sp = write_stats(d1, rows)
        # snapshot_start up=12000 wall=1,000,000; gc_done up=24000 (>2s) wall=1,012,000
        # anchor=-988000; marker start 1,030,000 -> up 42000; done 1,035,000 -> up 47000;
        # guard=[12000-2000=10000, min(47000,42000+120000)+20000=67000)
        gd = write_gc(g1, [snap(0, 12000, 1000000, 24000, 1012000)])
        mk = os.path.join(g1, "dump_markers.ndjson")
        with open(mk, "w", encoding="utf-8") as f:
            f.write(json.dumps({"schema": "p01-dump-marker/1", "trigger_index": 0,
                                "dump_start_t_ms": 1030000, "dump_done_t_ms": 1035000,
                                "dump_timeout_t_ms": None, "dump_missing": False,
                                "reason": "", "file": "x.gcdump", "bytes": 1}) + "\n")
        r1 = process(sp, gd, g1, mk, 10)
        g = r1["guards"][0]
        check("long-duration-guard-start-uses-snapshot-start",
              g["guard_start_uptime_ms"] == 10000 and g["guard_end_uptime_ms"] == 67000
              and g["gc_duration_ms"] == 12000, str(g))
        exc = [iv["start_uptime_ms"] for iv in r1["intervals"] if not iv["included"]]
        check("whole-interval-exclusion-all-excluded",
              exc == [10000, 15000, 20000]
              and r1["conservation"]["included_plus_excluded_eq_total"]
              and r1["conservation"]["last_minus_base_eq_interval_sum"]
              and r1["conservation"]["samples_total_interval_sum"] == 3
              and "no_included_intervals" in r1["gate"]["reasons"]
              and "no_samples" in r1["gate"]["reasons"]
              and r1["verdict"] == "fail",
              "exc=%s cons=%s reasons=%s" % (exc, r1["conservation"], r1["gate"]["reasons"]))

        # --- F2: half-open boundary equality + steady base row login_ok==count + included samples ---
        d2 = os.path.join(tmp, "f2"); g2 = os.path.join(d2, "gc")
        times2 = [0, 5000, 10000, 15000, 20000, 25000, 30000]
        specs2 = [{}]
        for i in range(1, 7):
            specs2.append({"buckets": [(2, 1)], "probe": 1} if i >= 3 else {})
        rows2 = build_rows(times2, lambda i, u: 10 if u >= 10000 else 5, specs2)
        sp2 = write_stats(d2, rows2)
        # snapshot_start up=12000 wall=1,000,000; anchor=-988000; per-point marker wall=993000 -> up=5000;
        # effective=min(5000, 5000+120000)=5000; guard=[10000, 25000)
        gd2 = write_gc(g2, [snap(0, 12000, 1000000, 13000, 1001000)])
        with open(os.path.join(g2, "dump_0.json"), "w", encoding="utf-8") as f:
            json.dump({"schema": "p01-dump-marker/1", "trigger_index": 0,
                       "dump_start_t_ms": 993000, "dump_done_t_ms": 993000,
                       "dump_timeout_t_ms": None, "dump_missing": False,
                       "reason": "", "file": "x.gcdump", "bytes": 1}, f)
        r2 = process(sp2, gd2, g2, os.path.join(g2, "no_markers.ndjson"), 10)
        check("boundary-equality-half-open",
              [iv["included"] for iv in r2["intervals"]] == [False, False, False, True]
              and r2["guard_union"] == [{"start": 10000, "end": 25000}],
              str([(iv["start_uptime_ms"], iv["end_uptime_ms"], iv["included"]) for iv in r2["intervals"]]))
        check("steady-base-equals-count-row-and-pass",
              r2["steady_base_found"] and r2["steady_base_row"] == 2
              and r2["tick"]["samples_included"] == 1 and r2["coverage_pct"] == 25.0
              and r2["verdict"] == "pass" and r2["gate"]["all_green"] is True,
              "base=%s tick=%s cov=%s gate=%s" % (r2["steady_base_row"], r2["tick"], r2["coverage_pct"], r2["gate"]))
        # direct boundary check on half-open overlap
        gg = [{"trigger_index": 7, "guard_start_uptime_ms": 10000, "guard_end_uptime_ms": 20000}]
        check("overlap-boundary-half-open",
              _overlaps(gg, 5000, 10000) == [] and _overlaps(gg, 20000, 25000) == []
              and _overlaps(gg, 9999, 10001) == [7] and _overlaps(gg, 19999, 20001) == [7],
              "end==g0 and start==g1 are non-overlapping")

        # --- F3: missing marker fallback = snapshot_start+120s, dump_missing=true ---
        d3 = os.path.join(tmp, "f3"); g3 = os.path.join(d3, "gc")
        sp3 = write_stats(d3, rows2)
        gd3 = write_gc(g3, [snap(0, 12000, 1000000, 13000, 1001000)])
        r3 = process(sp3, gd3, g3, os.path.join(g3, "absent.ndjson"), 10)
        gg3 = r3["guards"][0]
        check("missing-marker-fallback-120s",
              gg3["dump_missing"] is True and gg3["reason"] == "no_marker"
              and gg3["effective_dump_end_uptime_ms"] == 132000
              and gg3["guard_end_uptime_ms"] == 152000,
              str(gg3))

        # --- F4: timeout min(done, start+120s), dump_missing ---
        d4 = os.path.join(tmp, "f4"); g4 = os.path.join(d4, "gc")
        sp4 = write_stats(d4, rows2)
        gd4 = write_gc(g4, [snap(0, 12000, 1000000, 13000, 1001000)])
        with open(os.path.join(g4, "dump_0.json"), "w", encoding="utf-8") as f:
            json.dump(marker(0, 1010000, 1200000, 1130000, True, "timeout"), f)
        r4 = process(sp4, gd4, g4, os.path.join(g4, "absent.ndjson"), 10)
        gg4 = r4["guards"][0]
        # anchor=-988000; start up=22000; limit=142000; done up=212000; timeout up=142000
        check("timeout-min-done-timeout-budget",
              gg4["dump_missing"] is True and gg4["reason"] == "timeout"
              and gg4["effective_dump_end_uptime_ms"] == 142000
              and gg4["guard_end_uptime_ms"] == 162000,
              str(gg4))

        # --- F5: per-point marker overrides aggregate ---
        d5 = os.path.join(tmp, "f5"); g5 = os.path.join(d5, "gc")
        sp5 = write_stats(d5, rows2)
        gd5 = write_gc(g5, [snap(0, 12000, 1000000, 13000, 1001000)])
        agg5 = os.path.join(g5, "dump_markers.ndjson")
        with open(agg5, "w", encoding="utf-8") as f:
            f.write(json.dumps(marker(0, 1010000, 1011000, None, False, "")) + "\n")
        with open(os.path.join(g5, "dump_0.json"), "w", encoding="utf-8") as f:
            json.dump(marker(0, 1020000, 1025000, None, True, "per_point_wins"), f)
        r5 = process(sp5, gd5, g5, agg5, 10)
        gg5 = r5["guards"][0]
        check("per-point-marker-overrides-aggregate",
              gg5["marker_source"] == "per_point" and gg5["dump_missing"] is True
              and gg5["reason"] == "per_point_wins"
              and gg5["effective_dump_end_uptime_ms"] == 37000,
              str(gg5))

        # --- F6: P99 > 200 fail + slow split + excluded guard samples ---
        d6 = os.path.join(tmp, "f6"); g6 = os.path.join(d6, "gc")
        times6 = [0, 5000, 10000, 15000, 20000, 25000]
        specs6 = [{}, {}, {"buckets": [(2, 1)], "probe": 1},
                  {"buckets": [(150, 1)], "probe": 1},
                  {"buckets": [(201, 1)], "probe": 1},
                  {"buckets": [(2, 1)], "probe": 1}]
        rows6 = build_rows(times6, lambda i, u: 10 if u >= 10000 else 5, specs6)
        sp6 = write_stats(d6, rows6)
        # snapshot_start up=1000 wall=1,000,000; anchor=-999000; marker start/done wall=994000 -> up=-5000;
        # effective=-5000; guard=[-1000, 15000): excludes [10000,15000) (bucket150); includes [15000,20000)
        # (bucket201) and [20000,25000) (bucket2).
        gd6 = write_gc(g6, [snap(0, 1000, 1000000, 2000, 1001000)])
        mk6 = os.path.join(g6, "dump_markers.ndjson")
        with open(mk6, "w", encoding="utf-8") as f:
            f.write(json.dumps(marker(0, 994000, 994000, None, False, "")) + "\n")
        r6 = process(sp6, gd6, g6, mk6, 10)
        t6 = r6["tick"]
        check("p99-over-200-fail-and-slow-split",
              r6["guard_union"] == [{"start": -1000, "end": 15000}]
              and t6["p50_ms"] == 2 and t6["p99_ms"] == 201
              and t6["samples_included"] == 2 and t6["samples_excluded"] == 1
              and t6["slow_gt_100ms_included"] == 1 and t6["slow_gt_200ms_included"] == 1
              and t6["slow_gt_100ms_excluded"] == 1 and t6["slow_gt_200ms_excluded"] == 0
              and "tick_p99_fail" in r6["gate"]["reasons"] and r6["verdict"] == "fail",
              str(t6) + " " + str(r6["gate"]["reasons"]))

        # --- F7: no_ack interval + no samples fail-closed ---
        d7 = os.path.join(tmp, "f7"); g7 = os.path.join(d7, "gc")
        times7 = [0, 5000, 10000, 15000, 20000]
        # base at row 2 (10000); guard end 6000 -> snapshot_start up=1000 wall=1,000,000 anchor=-999000;
        # marker start/done wall=985000 -> up=-14000; effective=-14000; guard=[-1000, 6000)
        rows7 = build_rows(times7, lambda i, u: 10 if u >= 10000 else 5,
                           [{}, {}, {}, {"probe": 1}, {"probe": 1}])
        sp7 = write_stats(d7, rows7)
        gd7 = write_gc(g7, [snap(0, 1000, 1000000, 2000, 1001000)])
        mk7 = os.path.join(g7, "dump_markers.ndjson")
        with open(mk7, "w", encoding="utf-8") as f:
            f.write(json.dumps(marker(0, 985000, 985000, None, False, "")) + "\n")
        r7 = process(sp7, gd7, g7, mk7, 10)
        check("no-ack-and-no-samples-fail-closed",
              r7["ack"]["no_ack"] is True and r7["ack"]["tick_missing_cause"] == "no_ack"
              and r7["ack"]["no_ack_interval_count"] == 2
              and "no_ack" in r7["gate"]["reasons"] and "no_samples" in r7["gate"]["reasons"]
              and r7["verdict"] == "fail",
              str(r7["ack"]) + " reasons=" + str(r7["gate"]["reasons"]))

        # --- F8: zero intervals (base is last row) fail-closed ---
        d8 = os.path.join(tmp, "f8"); g8 = os.path.join(d8, "gc")
        rows8 = build_rows([0, 5000, 10000], lambda i, u: 10 if u == 10000 else 0, [{}, {}, {}])
        sp8 = write_stats(d8, rows8)
        gd8 = write_gc(g8, [snap(0, 1000, 1000000, 2000, 1001000)])
        with open(os.path.join(g8, "dump_0.json"), "w", encoding="utf-8") as f:
            json.dump(marker(0, 985000, 985000, None, False, ""), f)
        r8 = process(sp8, gd8, g8, os.path.join(g8, "absent.ndjson"), 10)
        check("zero-intervals-fail-closed",
              r8["conservation"]["intervals_total"] == 0
              and "no_included_intervals" in r8["gate"]["reasons"] and r8["verdict"] == "fail",
              str(r8["gate"]["reasons"]))

        # --- F9: sentinel mismatch is fail-closed error ---
        with open(os.path.join(g2, "gc_ready_0.json"), "w", encoding="utf-8") as f:
            json.dump({"trigger_index": 0, "snapshot_start_t_ms": 1000000,
                       "snapshot_start_uptime_ms": 9999,
                       "gc_done_t_ms": 1001000, "gc_done_uptime_ms": 13000}, f)
        r9 = process(sp2, gd2, g2, os.path.join(g2, "no_markers.ndjson"), 10)
        check("sentinel-mismatch-error",
              r9["verdict"] == "fail" and any("mismatch snapshot" in e for e in r9["errors"]),
              str(r9["errors"]))

        # --- F10: included zero-sample interval (probe=0) must fail (v1 zero-sample gate) ---
        d10 = os.path.join(tmp, "f10"); g10 = os.path.join(d10, "gc")
        times10 = [0, 5000, 10000, 15000, 20000, 25000]
        specs10 = [{}, {}, {}, {"buckets": [(3, 1)], "probe": 1}, {}, {"buckets": [(3, 1)], "probe": 1}]
        rows10 = build_rows(times10, lambda i, u: 10 if u >= 10000 else 5, specs10)
        sp10 = write_stats(d10, rows10)
        gd10 = write_gc(g10, [snap(0, 1000, 1000000, 2000, 1001000)])
        with open(os.path.join(g10, "dump_0.json"), "w", encoding="utf-8") as f:
            json.dump(marker(0, 985000, 985000, None, False, ""), f)
        r10 = process(sp10, gd10, g10, os.path.join(g10, "absent.ndjson"), 10)
        check("included-zero-sample-interval-fails-v1-gate",
              r10["conservation"]["intervals_included"] == 3
              and r10["conservation"]["samples_included"] == 2
              and r10["conservation"]["included_plus_excluded_eq_total"] is True
              and r10["ack"]["zero_sample_intervals"] == [3]
              and "zero_sample_intervals" in r10["gate"]["reasons"]
              and "no_samples" in r10["gate"]["reasons"]
              and r10["gate"]["all_green"] is False and r10["verdict"] == "fail",
              str(r10["ack"]) + " " + str(r10["gate"]) + " iv=" + str(r10["conservation"]))

        # --- F11: zero-sample interval intersecting guard is excluded (guard_intersect), not zero-sample ---
        d11 = os.path.join(tmp, "f11"); g11 = os.path.join(d11, "gc")
        times11 = [0, 5000, 10000, 15000, 20000]
        specs11 = [{}, {}, {}, {}, {"buckets": [(2, 1)], "probe": 1}]
        rows11 = build_rows(times11, lambda i, u: 10 if u >= 10000 else 5, specs11)
        sp11 = write_stats(d11, rows11)
        # snapshot_start up=12000 wall=1,000,000 anchor=-988000; marker wall=983000 -> up=-5000;
        # effective=-5000; guard=[10000,15000) excludes [10000,15000); [15000,20000) included good sample
        gd11 = write_gc(g11, [snap(0, 12000, 1000000, 13000, 1001000)])
        with open(os.path.join(g11, "dump_0.json"), "w", encoding="utf-8") as f:
            json.dump(marker(0, 983000, 983000, None, False, ""), f)
        r11 = process(sp11, gd11, g11, os.path.join(g11, "absent.ndjson"), 10)
        iv11 = r11["intervals"]
        check("zero-sample-guard-intersect-excluded-guard_intersect",
              len(iv11) == 2 and iv11[0]["included"] is False
              and iv11[0]["excluded_reason"] == "guard_intersect"
              and iv11[0]["tick_samples_delta"] == 0 and iv11[1]["included"] is True
              and r11["ack"]["zero_sample_intervals"] == []
              and r11["gate"]["all_green"] is True and r11["verdict"] == "pass",
              str([(x["start_uptime_ms"], x["included"], x["excluded_reason"]) for x in iv11]) + " " + str(r11["gate"]))

        # --- F12: driver_timeout marker forces snapshot_start+120s fallback (not start=now) ---
        d12 = os.path.join(tmp, "f12"); g12 = os.path.join(d12, "gc")
        sp12 = write_stats(d12, rows2)
        gd12 = write_gc(g12, [snap(0, 12000, 1000000, 13000, 1001000)])
        with open(os.path.join(g12, "dump_0.json"), "w", encoding="utf-8") as f:
            json.dump(marker(0, 1100000, None, 1100000, True, "driver_timeout"), f)
        r12 = process(sp12, gd12, g12, os.path.join(g12, "absent.ndjson"), 10)
        gg12 = r12["guards"][0]
        check("driver-timeout-marker-fallback-snapshot+120s",
              gg12["dump_missing"] is True and gg12["reason"] == "driver_timeout"
              and gg12["effective_dump_end_uptime_ms"] == 132000
              and gg12["guard_end_uptime_ms"] == 152000,
              str(gg12))

        # --- F13: bad marker schema / missing sentinel fail-closed ---
        d13 = os.path.join(tmp, "f13"); g13 = os.path.join(d13, "gc")
        sp13 = write_stats(d13, rows2)
        gd13 = write_gc(g13, [snap(0, 12000, 1000000, 13000, 1001000)])
        with open(os.path.join(g13, "dump_0.json"), "w", encoding="utf-8") as f:
            json.dump(marker(0, 993000, 993000, None, False, "", schema="bogus/1"), f)
        r13 = process(sp13, gd13, g13, os.path.join(g13, "absent.ndjson"), 10)
        os.remove(os.path.join(g13, "gc_ready_0.json"))
        with open(os.path.join(g13, "dump_0.json"), "w", encoding="utf-8") as f:
            json.dump(marker(0, 993000, 993000, None, False, ""), f)
        r13b = process(sp13, gd13, g13, os.path.join(g13, "absent.ndjson"), 10)
        check("bad-marker-schema-and-missing-sentinel-fail-closed",
              r13["verdict"] == "fail" and any("bad schema" in e for e in r13["errors"])
              and r13b["verdict"] == "fail" and any("missing sentinel" in e for e in r13b["errors"]),
              "schema=%s sentinel=%s" % (r13["errors"], r13b["errors"]))
    finally:
        try:
            import shutil
            shutil.rmtree(tmp, ignore_errors=True)
        except Exception:
            pass
    print("P01_POST SELFTEST %s: passed=%d failed=%d" % ("PASS" if failed == 0 else "FAIL", passed, failed))
    return 0 if failed == 0 else 1


def main(argv=None):
    ap = argparse.ArgumentParser(description="P0-1 guard postprocess (read-only)")
    ap.add_argument("--selftest", action="store_true")
    ap.add_argument("--load-stats")
    ap.add_argument("--gc-dump")
    ap.add_argument("--gc-ready-dir")
    ap.add_argument("--dump-markers")
    ap.add_argument("--count", type=int)
    ap.add_argument("--out")
    ap.add_argument("--budget-ms", type=int, default=BUDGET_MS)
    ap.add_argument("--guard-pre-ms", type=int, default=GUARD_PRE_MS)
    ap.add_argument("--grace-ms", type=int, default=GRACE_MS)
    args = ap.parse_args(argv)
    if args.selftest:
        return selftest()
    if not args.load_stats or not args.gc_dump or not args.count or not args.out:
        print("usage: --load-stats ... --gc-dump ... --gc-ready-dir ... --dump-markers ... --count N --out ... | --selftest", file=sys.stderr)
        return 2
    try:
        res = process(args.load_stats, args.gc_dump, args.gc_ready_dir, args.dump_markers, args.count,
                      budget_ms=args.budget_ms, guard_pre_ms=args.guard_pre_ms, grace_ms=args.grace_ms)
        _atomic_write_json(args.out, res)
        print(json.dumps({"verdict": res.get("verdict"), "exit_code": res.get("exit_code"),
                          "gate": res.get("gate"), "errors": res.get("errors")[:10]},
                         ensure_ascii=False))
        return int(res.get("exit_code", 1))
    except Exception as e:
        print("P01_POST ERROR: %s" % e, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
