#!/usr/bin/env python3
"""Independent NDJSON checker for T-237 A1 run-cadence-probe spike.

Reads probe NDJSON (recomputes median/P90 from raw rows instead of trusting summary),
checks non-virtual meta flags, zero owned listening ports, gate profile expectations.

Exit codes: 0 = profile check PASS; 1 = profile check FAIL (teeth RED); 2 = malformed input.
"""
import argparse
import json
import math
import statistics
import sys


def percentile(sorted_vals, p):
    if not sorted_vals:
        return 0.0
    pos = (len(sorted_vals) - 1) * p
    lo = math.floor(pos)
    hi = math.ceil(pos)
    if lo == hi:
        return float(sorted_vals[lo])
    return sorted_vals[lo] + (sorted_vals[hi] - sorted_vals[lo]) * (pos - lo)


def load_ndjson(path):
    meta = None
    summary = None
    rows = []
    with open(path, 'r', encoding='utf-8-sig') as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            obj = json.loads(line)
            if obj.get('kind') == 'meta':
                meta = obj
            elif obj.get('kind') == 'summary':
                summary = obj
            else:
                rows.append(obj)
    if meta is None or summary is None or not rows:
        raise ValueError('missing meta/summary/rows in ' + path)
    return meta, summary, rows


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('ndjson')
    ap.add_argument('--profile', choices=['oracle250', 'rt300', 'run0_red', 'timer200_red'], required=True)
    args = ap.parse_args()

    meta, summary, rows = load_ndjson(args.ndjson)
    gated = [r for r in rows if r['gated']]
    nonfirst_deltas = sorted(r['delta_ms'] for r in gated if r['delta_ms'] > 0)
    median = statistics.median(nonfirst_deltas) if nonfirst_deltas else 0.0
    p90 = percentile(nonfirst_deltas, 0.90) if nonfirst_deltas else 0.0

    # Exact algebraic oracle invariant from BaseObject.Base.cs:39-42,74-80:
    # r = floor((t_oracle - auto_before)/20); auto_after == t_oracle (when both reads share tick quantum,
    # or t2-t1 <= timer quantum); verify exact HealthTick/SpellTick update including >=FillTime -> 0 reset.
    # To tolerate a 1-tick boundary between line 39 and line 40 of GetTickCount(), accept r derived from
    # t_ms - auto_before (gate tick time) and allow auto_after within [auto_before, t_ms] range.
    hft = meta['health_fill_time']
    sft = meta['spell_fill_time']
    tick_anomalies = 0
    nongated_state_mutations = 0
    delta_consistency_errors = 0
    prev_gated_t = None
    for r in rows:
        if not r['gated']:
            if not (r['health_tick_before'] == r['health_tick_after'] and r['spell_tick_before'] == r['spell_tick_after']
                    and r['auto_recovery_before'] == r['auto_recovery_after'] and r['hp_before'] == r['hp_after'] and r['mp_before'] == r['mp_after']):
                nongated_state_mutations += 1
            continue
        # t_oracle at line 39 lies between t_ms and auto_recovery_after (oracle Run called right after t_ms read)
        found_exact = False
        for t_or in range(r['t_ms'], r['auto_recovery_after'] + 1):
            rec = (t_or - r['auto_recovery_before']) // 20
            exp_h = 0 if (r['health_tick_before'] + rec) >= hft else (r['health_tick_before'] + rec)
            exp_s = 0 if (r['spell_tick_before'] + rec) >= sft else (r['spell_tick_before'] + rec)
            if exp_h == r['health_tick_after'] and exp_s == r['spell_tick_after'] and r['health_reset'] == (exp_h != r['health_tick_before'] + rec):
                found_exact = True
                break
        if not found_exact:
            tick_anomalies += 1
        if prev_gated_t is not None and (r['t_ms'] - prev_gated_t) != r['delta_ms']:
            delta_consistency_errors += 1
        prev_gated_t = r['t_ms']

    expected_ticks_min = int(meta['duration_sec'] * 1000 / meta['timer_ms'] * 0.80)
    checks = []
    checks.append(('fatal_null', summary['fatal'] is None, summary['fatal']))
    checks.append(('il_nonvirtual_meta', meta['il_nonvirtual_verified'] is True, meta['il_nonvirtual_verified']))
    checks.append(('base_run_is_virtual', meta['is_base_run_virtual'] is True, meta['is_base_run_virtual']))
    checks.append(('owned_listen_ports_zero', summary['owned_listening_ports_at_end'] == [], summary['owned_listening_ports_at_end']))
    checks.append(('ticks_not_stalled', len(rows) >= expected_ticks_min, 'rows=%d min=%d' % (len(rows), expected_ticks_min)))
    checks.append(('health_tick_oracle_arithmetic_no_anomaly', tick_anomalies == 0, 'anomalies=%d' % tick_anomalies))
    checks.append(('nongated_rows_zero_state_change', nongated_state_mutations == 0, nongated_state_mutations))
    checks.append(('delta_ms_equals_t_ms_diff_on_gated_rows', delta_consistency_errors == 0, delta_consistency_errors))
    checks.append(('summary_matches_recomputed_median', abs(summary['median_delta_ms_nonfirst'] - median) < 1.0, 'summary=%r recomputed=%r' % (summary['median_delta_ms_nonfirst'], median)))

    if args.profile == 'oracle250':
        # 50/s hypothesis signature on default RunTime=250 with 50ms PeriodicTimer
        checks.append(('median_in_250_350', 250.0 <= median <= 350.0, median))
        checks.append(('p90_le_400', p90 <= 400.0, p90))
        rate = summary['model_recovery_points_per_sec']
        checks.append(('model_rate_in_46_50p5_band', 46.0 <= rate <= 50.5, rate))
    elif args.profile == 'rt300':
        # Strict (now - RunTick) > 300 on 50ms grid: theoretical minimum crossing >300 is 350ms
        # (6 ticks=300 fails strict >). Allow timer jitter band [300, 380].
        checks.append(('median_in_300_380', 300.0 <= median <= 380.0, median))
    elif args.profile == 'run0_red':
        # RunTime=0 (<=49): strict (now - RunTick) > 0 passes on the NEXT 50ms timer tick -> ~50ms interval,
        # recovery ~2 per 50ms -> ~40/s signature (NOT 300ms).
        checks.append(('median_in_40_65', 40.0 <= median <= 65.0, median))
        rate = summary['model_recovery_points_per_sec']
        checks.append(('model_rate_in_35_45_band_40s_signature', 35.0 <= rate <= 45.0, rate))
        checks.append(('distinct_from_oracle250_band_anti_vacuity', not (250.0 <= median <= 350.0), median))
    elif args.profile == 'timer200_red':
        # timer=200ms with RunTime=250: 1 tick=200 not >250, 2 ticks=400 > 250 -> ~400ms period
        checks.append(('median_in_360_440', 360.0 <= median <= 440.0, median))

    all_ok = all(c[1] for c in checks)
    out = {
        'ndjson': args.ndjson,
        'profile': args.profile,
        'method': meta['method'],
        'run_time': meta['run_time'],
        'timer_ms': meta['timer_ms'],
        'recomputed_gated_count': len(gated),
        'recomputed_median_ms': median,
        'recomputed_p90_ms': p90,
        'model_rate_per_sec': round(summary['model_recovery_points_per_sec'], 3),
        'health_reset_count': summary['health_reset_count'],
        'hp_final': summary['hp_final'],
        'all_pass': all_ok,
        'failed_checks': [c for c in checks if not c[1]],
    }
    print(json.dumps(out, ensure_ascii=False))
    sys.exit(0 if all_ok else 1)


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, KeyError, json.JSONDecodeError) as exc:
        print(json.dumps({'all_pass': False, 'input_error': str(exc)[:300]}, ensure_ascii=False), file=sys.stderr)
        sys.exit(2)
