#!/usr/bin/env python3
"""Independent NDJSON verifier for T-237 formal A1 HP-pace adjudication tool.

Pure read-only input verification + pure in-memory --selftest (writes ZERO files).
Does NOT delete, rename or overwrite anything.

Exit codes:
  0 = PASS (all checks of the selected profile pass)
  1 = FAIL or UNDECIDABLE (JSON stdout `verdict` distinguishes FAIL vs UNDECIDABLE)
  2 = malformed NDJSON input / bad CLI arguments (never a valid cross-red outcome)

Oracle source anchors (base 5c923ba9, byte-identical to master):
  src/M2Server/Actor/BaseObject.Base.cs:38-80
    recoveryTick = (GetTickCount() - AutoRecoveryTick) / 20   (C# int division trunc toward 0; delta>=0 here)
    AutoRecoveryTick = GetTickCount()                          (line 40 second clock read t2)
    HealthTick += recoveryTick; SpellTick += recoveryTick
    if (HP < MaxHP && HealthTick >= HealthFillTime) HP += MaxHP/75+1 (capped at MaxHP)
    if (MP < MaxMP && SpellTick >= SpellFillTime) MP += MaxMP/18+1
    if (HealthTick >= HealthFillTime) HealthTick = 0           (reset to 0, NOT -= HealthFillTime)
    if (SpellTick >= SpellFillTime) SpellTick = 0
  src/GameSrv/Word/WorldServer.cs:774,776  gate: (dwCurTick - RunTick) > RunTime (strict >); RunTick = dwCurTick
  src/GameSrv/Word/WorldServer.cs:1009     RunTick -= 100 on action CM_* messages (simulated test-side only)
"""
import argparse
import json
import math
import statistics
import sys

# Pre-registered closed intervals (inclusive bounds). Do NOT edit after seeing formal results.
BANDS = {
    'full_50s_reset_ms': (5800.0, 6600.0),
    'nonfull_50s_step_ms': (5800.0, 6600.0),
    'full_40s_reset_ms': (6700.0, 8200.0),
    'nonfull_40s_step_ms': (6700.0, 8200.0),
}
DELTA_50S_BAND_MS = (250.0, 350.0)
P90_MAX_MS = 400.0
DELTA_40S_BAND_MS = (40.0, 60.0)
GATED_MIN_RATIO = 0.80
FORMAL_MIN_INTERVAL_SAMPLES = 10

PROFILES = (
    'smoke_integrity',
    'oracle250_full',
    'oracle250_nonfull',
    'hp40_full',
    'hp40_nonfull',
)


def percentile(sorted_vals, p):
    if not sorted_vals:
        return 0.0
    pos = (len(sorted_vals) - 1) * p
    lo = math.floor(pos)
    hi = math.ceil(pos)
    if lo == hi:
        return float(sorted_vals[lo])
    return sorted_vals[lo] + (sorted_vals[hi] - sorted_vals[lo]) * (pos - lo)


def find_band_overlaps(bands):
    overlaps = []
    keys = sorted(bands.keys())
    for i, a in enumerate(keys):
        lo_a, hi_a = bands[a]
        for b in keys[i + 1:]:
            # Only cross-hypothesis pairs (50s vs 40s) need disjointness; same-hypothesis
            # full vs nonfull bands measure the same physical event and may coincide.
            if ('50s' in a) == ('50s' in b):
                continue
            lo_b, hi_b = bands[b]
            inter_lo = max(lo_a, lo_b)
            inter_hi = min(hi_a, hi_b)
            if inter_lo <= inter_hi:
                overlaps.append('%s&%s:[%g,%g]' % (a, b, inter_lo, inter_hi))
    return overlaps


def load_ndjson(path):
    meta = None
    summary = None
    rows = []
    with open(path, 'r', encoding='utf-8-sig') as f:
        for lineno, line in enumerate(f, 1):
            line = line.strip()
            if not line:
                continue
            obj = json.loads(line)
            if not isinstance(obj, dict):
                raise ValueError('line %d is not a JSON object' % lineno)
            k = obj.get('kind')
            if k == 'meta':
                if meta is not None:
                    raise ValueError('duplicate meta line')
                meta = obj
            elif k == 'summary':
                if summary is not None:
                    raise ValueError('duplicate summary line')
                summary = obj
            else:
                rows.append(obj)
    if meta is None or summary is None or not rows:
        raise ValueError('missing meta/summary/rows')
    required_meta = [
        'health_fill_time', 'spell_fill_time', 'max_hp', 'hp_heal_step', 'duration_sec',
        'timer_ms', 'run_time', 'initial_hp', 'initial_run_tick', 'hp_group', 'method', 'mode',
    ]
    for k in required_meta:
        if k not in meta:
            raise ValueError('meta missing key ' + k)
    meta.setdefault('max_mp', 15)
    meta.setdefault('action_interval_ms', 0)
    meta.setdefault('action_simulation', False)
    meta.setdefault('bypass_note', '')
    required_row = [
        't_ms', 'delta_ms', 'run_tick_before', 'health_tick_before', 'health_tick_after',
        'spell_tick_before', 'spell_tick_after', 'hp_before', 'hp_after', 'mp_before', 'mp_after',
        'gated', 'health_reset', 'auto_recovery_before', 'auto_recovery_after',
    ]
    for i, r in enumerate(rows):
        for k in required_row:
            if k not in r:
                raise ValueError('row %d missing key %s' % (i, k))
        r.setdefault('run_tick_after', r['run_tick_before'])
        r.setdefault('action_offset_ms', 0)
        r.setdefault('action_inject_count', 0)
        r.setdefault('hp_gain', r['hp_after'] - r['hp_before'])
    return meta, summary, rows


def intervals_from_times(times, drop_first=True):
    diffs = [times[i + 1] - times[i] for i in range(len(times) - 1)]
    if drop_first and len(diffs) >= 2:
        return diffs[1:]
    return diffs


def evaluate(meta, summary, rows, profile, bands_override=None):
    if profile not in PROFILES:
        raise ValueError('unknown profile ' + profile)
    bands = BANDS if bands_override is None else bands_override
    overlaps = find_band_overlaps(bands)

    hft = meta['health_fill_time']
    sft = meta['spell_fill_time']
    max_hp = meta['max_hp']
    max_mp = meta.get('max_mp', 15)
    n18_hp = max_hp // 75 + 1
    n18_mp = max_mp // 18 + 1

    gated_rows = [r for r in rows if r['gated']]
    nonfirst_deltas = sorted(r['delta_ms'] for r in gated_rows if r['delta_ms'] > 0)
    median_delta = statistics.median(nonfirst_deltas) if nonfirst_deltas else 0.0
    p90_delta = percentile(nonfirst_deltas, 0.90) if nonfirst_deltas else 0.0
    recomputed_rate = (
        sum(math.floor(d / 20.0) for d in nonfirst_deltas) / (sum(nonfirst_deltas) / 1000.0)
        if nonfirst_deltas and sum(nonfirst_deltas) > 0 else 0.0
    )

    tick_anomalies = 0
    nongated_mutations = 0
    gate_formula_errors = 0
    run_tick_after_errors = 0
    run_tick_chain_errors = 0
    auto_chain_errors = 0
    auto_range_errors = 0
    hp_chain_errors = 0
    hp_gain_field_errors = 0
    action_count_errors = 0
    t_ms_monotonic_errors = 0
    delta_consistency_errors = 0
    recomputed_non276_steps = 0
    computed_hp_step_count = 0
    summary_mismatch_errors = 0

    prev_gated_t = None
    prev_gated_auto_after = None
    prev_row = None
    prev_action_count = 0

    for r in rows:
        rtb = r['run_tick_before']
        rta = r['run_tick_after']
        t_ms = r['t_ms']
        gated = bool(r['gated'])
        off = r['action_offset_ms']
        if off not in (0, 100):
            action_count_errors += 1
        expected_action_inc = 1 if off == 100 else 0
        if r['action_inject_count'] - prev_action_count != expected_action_inc:
            action_count_errors += 1
        prev_action_count = r['action_inject_count']

        if prev_row is not None and t_ms < prev_row['t_ms']:
            t_ms_monotonic_errors += 1
        prev_run_tick_after = meta['initial_run_tick'] if prev_row is None else prev_row['run_tick_after']
        if rtb != prev_run_tick_after - off:
            run_tick_chain_errors += 1

        if gated != ((t_ms - rtb) > meta['run_time']):
            gate_formula_errors += 1
        expected_rta = t_ms if gated else rtb
        if rta != expected_rta:
            run_tick_after_errors += 1

        hb, ha = r['health_tick_before'], r['health_tick_after']
        sb, sa = r['spell_tick_before'], r['spell_tick_after']
        hpb, hpa = r['hp_before'], r['hp_after']
        mpb, mpa = r['mp_before'], r['mp_after']
        ab, aa = r['auto_recovery_before'], r['auto_recovery_after']
        if r['hp_gain'] != hpa - hpb:
            hp_gain_field_errors += 1

        hp_gain = hpa - hpb
        if 0 < hp_gain != n18_hp and hpa != max_hp:
            recomputed_non276_steps += 1
        if hp_gain > 0:
            computed_hp_step_count += 1

        if not gated:
            if not (hb == ha and sb == sa and ab == aa and hpb == hpa and mpb == mpb and r['health_reset'] is False):
                nongated_mutations += 1
        else:
            if prev_gated_auto_after is not None and ab != prev_gated_auto_after:
                auto_chain_errors += 1
            prev_gated_auto_after = aa
            if not (ab <= t_ms <= aa):
                auto_range_errors += 1
                tick_anomalies += 1
            else:
                # Exact search over possible oracle clock read t1 at line 39 in [t_ms, aa]:
                # recoveryTick = (t1 - ab)//20 is non-decreasing in t1 so it spans [rec_lo, rec_hi].
                rec_lo = (t_ms - ab) // 20
                rec_hi = (aa - ab) // 20
                found = False
                for rec in range(rec_lo, rec_hi + 1):
                    sum_h = hb + rec
                    new_h = 0 if sum_h >= hft else sum_h
                    sum_s = sb + rec
                    new_s = 0 if sum_s >= sft else sum_s
                    new_hp = min(hpb + n18_hp, max_hp) if (hpb < max_hp and sum_h >= hft) else hpb
                    new_mp = min(mpb + n18_mp, max_mp) if (mpb < max_mp and sum_s >= sft) else mpb
                    exp_reset = (new_h != sum_h)
                    if (new_h == ha and new_s == sa and new_hp == hpa and new_mp == mpa
                            and exp_reset == bool(r['health_reset'])):
                        found = True
                        break
                if not found:
                    tick_anomalies += 1
            expected_delta = 0 if prev_gated_t is None else (t_ms - prev_gated_t)
            if r['delta_ms'] != expected_delta:
                delta_consistency_errors += 1
            prev_gated_t = t_ms

        prev_hp_after = hpa  # tracked via prev_row below
        if prev_row is not None and r['hp_before'] != prev_row['hp_after']:
            hp_chain_errors += 1
        prev_row = r

    if summary.get('tick_count') != len(rows):
        summary_mismatch_errors += 1
    if summary.get('gated_count') != len(gated_rows):
        summary_mismatch_errors += 1
    if summary.get('health_reset_count') != sum(1 for r in rows if r['health_reset']):
        summary_mismatch_errors += 1
    if summary.get('hp_step_count') != computed_hp_step_count:
        summary_mismatch_errors += 1

    reset_times = [r['t_ms'] for r in rows if r['health_reset']]
    reset_intervals = intervals_from_times(reset_times, drop_first=True)
    reset_steady_median = statistics.median(reset_intervals) if reset_intervals else 0.0

    hp276_times = [r['t_ms'] for r in rows if r['hp_gain'] == n18_hp]
    step_intervals = intervals_from_times(hp276_times, drop_first=True)
    step_steady_median = statistics.median(step_intervals) if step_intervals else 0.0

    run_time = meta['run_time']
    nominal_gated = (meta['duration_sec'] * 1000.0 / run_time) if run_time > 0 else None
    gated_ratio = (len(gated_rows) / nominal_gated) if nominal_gated else None
    expected_timer_ticks = meta['duration_sec'] * 1000.0 / meta['timer_ms']
    bypass_explained = (
        run_time < 50
        or bool(meta.get('action_simulation'))
        or bool(str(meta.get('bypass_note', '')).strip())
    )

    # checks: list of (id, ok, detail)
    checks = [
        ('fatal_null', summary.get('fatal') is None, summary.get('fatal')),
        ('meta_mode_valid', meta.get('mode') in ('smoke', 'formal'), meta.get('mode')),
        ('smoke_duration_le_20s', meta.get('mode') != 'smoke' or meta['duration_sec'] <= 20, meta['duration_sec']),
        ('il_nonvirtual_meta', meta.get('il_nonvirtual_verified') is True, meta.get('il_nonvirtual_verified')),
        ('il_decoder_catches_callvirt_mutation_meta', meta.get('il_decoder_catches_callvirt_mutation') is True, meta.get('il_decoder_catches_callvirt_mutation')),
        ('base_run_is_virtual_meta', meta.get('is_base_run_virtual') is True, meta.get('is_base_run_virtual')),
        ('tick_override_untouched_meta', meta.get('tick_override_touched') is False, meta.get('tick_override_touched')),
        ('oracle_clock_diff_le_50ms', meta.get('oracle_vs_env_tick_diff_ms', 0) <= 50, meta.get('oracle_vs_env_tick_diff_ms')),
        ('owned_tcp_listen_ports_zero', summary.get('owned_listening_ports_at_end') == [], summary.get('owned_listening_ports_at_end')),
        ('owned_udp_endpoints_zero', summary.get('owned_udp_endpoints_at_end') == [], summary.get('owned_udp_endpoints_at_end')),
        ('timer_ticks_ge_80pct_expected', len(rows) >= GATED_MIN_RATIO * expected_timer_ticks, 'rows=%d min=%.1f' % (len(rows), GATED_MIN_RATIO * expected_timer_ticks)),
        ('per_line_formula_exact_zero_anomaly', tick_anomalies == 0, tick_anomalies),
        ('nongated_zero_state_change', nongated_mutations == 0, nongated_mutations),
        ('gate_strict_gt_exact', gate_formula_errors == 0, gate_formula_errors),
        ('run_tick_after_update_exact', run_tick_after_errors == 0, run_tick_after_errors),
        ('run_tick_chain_exact', run_tick_chain_errors == 0, run_tick_chain_errors),
        ('auto_recovery_chain_and_range_exact', auto_chain_errors == 0 and auto_range_errors == 0, 'chain=%d range=%d' % (auto_chain_errors, auto_range_errors)),
        ('hp_chain_and_gain_fields_exact', hp_chain_errors == 0 and hp_gain_field_errors == 0, 'hpchain=%d gain=%d' % (hp_chain_errors, hp_gain_field_errors)),
        ('action_offset_and_count_exact', action_count_errors == 0, action_count_errors),
        ('t_ms_monotonic', t_ms_monotonic_errors == 0, t_ms_monotonic_errors),
        ('delta_ms_consistent_on_gated_rows', delta_consistency_errors == 0, delta_consistency_errors),
        ('summary_counts_match_rows', summary_mismatch_errors == 0, summary_mismatch_errors),
        ('summary_median_matches_recomputed', abs(summary.get('median_delta_ms_nonfirst', -1) - median_delta) <= 1.0, 'summary=%r recomputed=%r' % (summary.get('median_delta_ms_nonfirst'), median_delta)),
        ('threshold_bands_nonoverlap', len(overlaps) == 0, overlaps),
    ]

    is_full = meta['hp_group'] == 'full'
    initial_ok = meta['initial_hp'] == (max_hp if is_full else max_hp - 6000)
    checks.append(('hp_initial_group_consistent', initial_ok, meta['initial_hp']))

    if profile == 'smoke_integrity':
        checks.append(('hp_heal_step_matches_maxhp_formula', meta['hp_heal_step'] == n18_hp, meta['hp_heal_step']))
        checks.append(('recomputed_hp_steps_276_or_cap_only', recomputed_non276_steps == 0, recomputed_non276_steps))
        checks.append(('hp_gain_non_negative', all(r['hp_gain'] >= 0 for r in rows), min(r['hp_gain'] for r in rows)))
        if is_full:
            checks.append(('full_group_hp_unchanged', all(r['hp_before'] == max_hp and r['hp_after'] == max_hp for r in rows), summary.get('hp_final')))
    elif profile == 'oracle250_full':
        lo, hi = bands['full_50s_reset_ms']
        checks.append(('hp_group_is_full', is_full, meta['hp_group']))
        checks.append(('median_in_250_350', DELTA_50S_BAND_MS[0] <= median_delta <= DELTA_50S_BAND_MS[1], median_delta))
        checks.append(('p90_le_400', p90_delta <= P90_MAX_MS, p90_delta))
        checks.append(('gated_runs_ge_80pct_nominal', gated_ratio is not None and gated_ratio >= GATED_MIN_RATIO, gated_ratio))
        checks.append(('full_health_reset_steady_median_in_5800_6600', len(reset_intervals) >= 1 and lo <= reset_steady_median <= hi, 'median=%r n=%d' % (reset_steady_median, len(reset_intervals))))
        if meta.get('mode') == 'formal':
            checks.append(('formal_interval_samples_ge_10', len(reset_intervals) >= FORMAL_MIN_INTERVAL_SAMPLES, len(reset_intervals)))
    elif profile == 'oracle250_nonfull':
        lo, hi = bands['nonfull_50s_step_ms']
        checks.append(('hp_group_is_nonfull_6000_deficit', (not is_full) and meta['initial_hp'] == max_hp - 6000, meta['hp_group']))
        checks.append(('median_in_250_350', DELTA_50S_BAND_MS[0] <= median_delta <= DELTA_50S_BAND_MS[1], median_delta))
        checks.append(('p90_le_400', p90_delta <= P90_MAX_MS, p90_delta))
        checks.append(('gated_runs_ge_80pct_nominal', gated_ratio is not None and gated_ratio >= GATED_MIN_RATIO, gated_ratio))
        checks.append(('nonfull_hp_step_steady_median_in_5800_6600', len(step_intervals) >= 1 and lo <= step_steady_median <= hi, 'median=%r n=%d' % (step_steady_median, len(step_intervals))))
        checks.append(('nonfull_hp_step_sizes_exact_276', recomputed_non276_steps == 0 and computed_hp_step_count >= 1, 'non276=%d steps=%d' % (recomputed_non276_steps, computed_hp_step_count)))
        if meta.get('mode') == 'formal':
            checks.append(('formal_interval_samples_ge_10', len(step_intervals) >= FORMAL_MIN_INTERVAL_SAMPLES, len(step_intervals)))
    elif profile == 'hp40_full':
        lo, hi = bands['full_40s_reset_ms']
        checks.append(('hp_group_is_full', is_full, meta['hp_group']))
        checks.append(('hp40_full_interval_or_delta_signature', (DELTA_40S_BAND_MS[0] <= median_delta <= DELTA_40S_BAND_MS[1]) or (len(reset_intervals) >= 1 and lo <= reset_steady_median <= hi), 'delta_med=%r reset_med=%r' % (median_delta, reset_steady_median)))
        checks.append(('hp40_bypass_explained', bypass_explained, 'run_time=%r action_sim=%r note=%r' % (run_time, meta.get('action_simulation'), meta.get('bypass_note'))))
    elif profile == 'hp40_nonfull':
        lo, hi = bands['nonfull_40s_step_ms']
        checks.append(('hp_group_is_nonfull_6000_deficit', (not is_full) and meta['initial_hp'] == max_hp - 6000, meta['hp_group']))
        checks.append(('hp40_nonfull_interval_or_delta_signature', (DELTA_40S_BAND_MS[0] <= median_delta <= DELTA_40S_BAND_MS[1]) or (len(step_intervals) >= 1 and lo <= step_steady_median <= hi), 'delta_med=%r step_med=%r' % (median_delta, step_steady_median)))
        checks.append(('hp40_bypass_explained', bypass_explained, 'run_time=%r action_sim=%r note=%r' % (run_time, meta.get('action_simulation'), meta.get('bypass_note'))))

    all_ok = all(c[1] for c in checks)
    undecidable_reasons = []
    if overlaps:
        undecidable_reasons.extend(overlaps)
    if tick_anomalies > 0:
        undecidable_reasons.append('per_line_formula_anomaly:%d' % tick_anomalies)
    if p90_delta > P90_MAX_MS:
        undecidable_reasons.append('p90_gt_400:%.1f' % p90_delta)
    if profile in ('oracle250_full', 'oracle250_nonfull') and (gated_ratio is None or gated_ratio < GATED_MIN_RATIO):
        undecidable_reasons.append('gated_lt_80pct_nominal:%s' % (None if gated_ratio is None else round(gated_ratio, 4)))

    verdict = 'PASS' if all_ok else ('UNDECIDABLE' if undecidable_reasons else 'FAIL')
    out = {
        'verdict': verdict,
        'profile': profile,
        'method': meta.get('method'),
        'hp_group': meta.get('hp_group'),
        'mode': meta.get('mode'),
        'run_time': run_time,
        'timer_ms': meta.get('timer_ms'),
        'duration_sec': meta.get('duration_sec'),
        'label': meta.get('label'),
        'recomputed_rows': len(rows),
        'recomputed_gated_count': len(gated_rows),
        'gated_ratio_of_nominal': round(gated_ratio, 4) if gated_ratio is not None else None,
        'recomputed_median_delta_ms': median_delta,
        'recomputed_p90_delta_ms': p90_delta,
        'model_recovery_rate_per_sec': round(recomputed_rate, 3),
        'health_reset_count': len(reset_times),
        'reset_intervals_all_ms': intervals_from_times(reset_times, drop_first=False),
        'reset_steady_intervals_ms': reset_intervals,
        'reset_steady_median_ms': reset_steady_median,
        'hp276_step_count': len(hp276_times),
        'hp_step_intervals_all_ms': intervals_from_times(hp276_times, drop_first=False),
        'hp_step_steady_intervals_ms': step_intervals,
        'hp_step_steady_median_ms': step_steady_median,
        'hp_final': summary.get('hp_final'),
        'action_inject_count': summary.get('action_inject_count'),
        'owned_listening_ports_at_end': summary.get('owned_listening_ports_at_end'),
        'owned_udp_endpoints_at_end': summary.get('owned_udp_endpoints_at_end'),
        'tick_anomalies': tick_anomalies,
        'all_pass': all_ok,
        'undecidable_reasons': undecidable_reasons,
        'failed_checks': [
            {'check': cid, 'detail': detail} for cid, ok, detail in checks if not ok
        ],
    }
    rc = 0 if all_ok else 1
    return out, rc


def _synth_ndjson(hp_group='full', run_time=250, timer_ms=10, duration_s=60, action_interval_ms=0):
    """Deterministic exact-oracle simulator for in-memory selftests (no wall clock)."""
    max_hp = 20669
    max_mp = 15
    n18_hp = max_hp // 75 + 1
    hft = 300
    sft = 800
    hp = max_hp if hp_group == 'full' else max_hp - 6000
    hb = sb = ab = rt = 0
    last_gated_t = None
    rows = []
    resets = gated_cnt = hp_steps = act_cnt = 0
    last_act_t = 0
    for seq in range(0, duration_s * 1000 // timer_ms):
        t = (seq + 1) * timer_ms
        off = 0
        if action_interval_ms and (t - last_act_t) >= action_interval_ms:
            rt -= 100
            last_act_t = t
            off = 100
            act_cnt += 1
        rtb = rt
        gated = (t - rtb) > run_time
        hpb, mpb, hbb, sbb, abb = hp, 15, hb, sb, ab
        rta = rtb
        delta = 0
        rec = 0
        if gated:
            rt = t
            t_or1 = t
            t_or2 = t + (1 if seq % 7 == 0 else 0)  # exercise line 39 vs line 40 clock tick skew
            rec = (t_or1 - abb) // 20
            ab = t_or2
            hb += rec
            sb += rec
            if hp < max_hp and hb >= hft:
                hp = min(hp + n18_hp, max_hp)
            if hp != hpb:
                hp_steps += 1
            if sb >= sft:
                sb = 0
            if hb >= hft:
                hb = 0
                resets += 1
            delta = 0 if last_gated_t is None else t - last_gated_t
            last_gated_t = t
            gated_cnt += 1
            rta = t
        rows.append({
            'seq': seq, 't_ms': t, 'delta_ms': delta, 'run_tick_before': rtb, 'run_tick_after': rta,
            'action_offset_ms': off, 'action_inject_count': act_cnt, 'recovery_tick': rec,
            'health_tick_before': hbb, 'health_tick_after': hb, 'spell_tick_before': sbb, 'spell_tick_after': sb,
            'hp_before': hpb, 'hp_after': hp, 'hp_gain': hp - hpb, 'mp_before': mpb, 'mp_after': 15,
            'gated': gated, 'health_reset': (gated and hb < hbb), 'auto_recovery_before': abb, 'auto_recovery_after': ab,
        })
    meta = {
        'kind': 'meta', 'mode': ('formal' if duration_s > 20 else 'smoke'), 'label': 'synth', 'method': 'probe_call', 'hp_group': hp_group,
        'initial_hp': max_hp if hp_group == 'full' else max_hp - 6000, 'max_hp': max_hp, 'max_mp': max_mp,
        'hp_heal_step': n18_hp, 'timer_ms': timer_ms, 'run_time': run_time, 'duration_sec': duration_s,
        'action_interval_ms': action_interval_ms, 'action_simulation': action_interval_ms > 0,
        'bypass_note': '', 'initial_run_tick': 0, 'health_fill_time': hft, 'spell_fill_time': sft,
        'is_base_run_virtual': True, 'il_nonvirtual_verified': True,
        'il_decoder_catches_callvirt_mutation': True, 'tick_override_touched': False,
        'oracle_vs_env_tick_diff_ms': 0,
    }
    deltas = sorted(r['delta_ms'] for r in rows if r['gated'] and r['delta_ms'] > 0)
    summary = {
        'kind': 'summary', 'fatal': None, 'tick_count': len(rows), 'gated_count': gated_cnt,
        'health_reset_count': resets, 'hp_step_count': hp_steps,
        'median_delta_ms_nonfirst': statistics.median(deltas) if deltas else 0.0,
        'hp_final': hp, 'action_inject_count': act_cnt,
        'owned_listening_ports_at_end': [], 'owned_udp_endpoints_at_end': [],
        'duration_ms_wall': duration_s * 1000, 'run_time': run_time, 'timer_ms': timer_ms,
    }
    return meta, summary, rows


def run_selftest():
    results = []

    def check(name, cond, detail=''):
        results.append((name, bool(cond), detail))
        if not cond:
            print(json.dumps({'selftest_fail': name, 'detail': detail}, ensure_ascii=False), file=sys.stderr)

    # Synthetic 50/s-like oracle: RunTime=250 strict > on 10ms grid -> every 260ms pass -> 6240ms threshold interval
    m_full, s_full, r_full = _synth_ndjson('full', 250, 10, 120)
    out, rc = evaluate(m_full, s_full, r_full, 'oracle250_full')
    check('synth_oracle250_full_passes_oracle250_full', rc == 0 and out['verdict'] == 'PASS', out.get('failed_checks'))
    out_h40, rc_h40 = evaluate(m_full, s_full, r_full, 'hp40_full')
    check('synth_full_vs_hp40_full_red_rc1', rc_h40 == 1 and not out_h40['all_pass'], rc_h40)
    check('synth_full_vs_hp40_full_failed_signature', any(f['check'] == 'hp40_full_interval_or_delta_signature' for f in out_h40['failed_checks']), out_h40['failed_checks'])

    m_nf, s_nf, r_nf = _synth_ndjson('nonfull', 250, 10, 120)
    out_nf, rc_nf = evaluate(m_nf, s_nf, r_nf, 'oracle250_nonfull')
    check('synth_oracle250_nonfull_passes_oracle250_nonfull', rc_nf == 0 and out_nf['verdict'] == 'PASS', out_nf.get('failed_checks'))
    out_nf_h40, rc_nf_h40 = evaluate(m_nf, s_nf, r_nf, 'hp40_nonfull')
    check('synth_nonfull_vs_hp40_nonfull_red_rc1', rc_nf_h40 == 1 and any(f['check'] == 'hp40_nonfull_interval_or_delta_signature' for f in out_nf_h40['failed_checks']), out_nf_h40.get('failed_checks'))

    # Synthetic exact 40/s: RunTime=0 strict > on 25ms grid -> 25ms period -> rec=1 per 25ms -> 300/40=7500ms
    m_40f, s_40f, r_40f = _synth_ndjson('full', 0, 25, 120)
    out_40f, rc_40f = evaluate(m_40f, s_40f, r_40f, 'hp40_full')
    check('synth_40s_full_passes_hp40_full_at_7500ms', rc_40f == 0 and abs(out_40f['reset_steady_median_ms'] - 7500.0) < 1.0, out_40f.get('failed_checks'))
    m_40nf, s_40nf, r_40nf = _synth_ndjson('nonfull', 0, 25, 120)
    out_40nf, rc_40nf = evaluate(m_40nf, s_40nf, r_40nf, 'hp40_nonfull')
    check('synth_40s_nonfull_passes_hp40_nonfull_at_7500ms', rc_40nf == 0 and abs(out_40nf['hp_step_steady_median_ms'] - 7500.0) < 1.0, out_40nf.get('failed_checks'))
    out_40_vs_50, rc_40_vs_50 = evaluate(m_40nf, s_40nf, r_40nf, 'oracle250_nonfull')
    check('synth_40s_vs_oracle250_nonfull_red_rc1', rc_40_vs_50 == 1 and any(f['check'] == 'median_in_250_350' for f in out_40_vs_50['failed_checks']), out_40_vs_50.get('failed_checks'))

    # 1-row HealthTick mutation must trigger formula anomaly + UNDECIDABLE
    import copy
    m_mut, s_mut, r_mut = copy.deepcopy((m_nf, s_nf, r_nf))
    for r in r_mut:
        if r['gated'] and r['health_tick_after'] != 0:
            r['health_tick_after'] += 1
            break
    out_mut, rc_mut = evaluate(m_mut, s_mut, r_mut, 'oracle250_nonfull')
    check('mutated_health_tick_caught_undecidable', rc_mut == 1 and out_mut['verdict'] == 'UNDECIDABLE' and any(f['check'] == 'per_line_formula_exact_zero_anomaly' for f in out_mut['failed_checks']), out_mut.get('failed_checks'))

    # Non-gated row state mutation
    m_ng, s_ng, r_ng = copy.deepcopy((m_full, s_full, r_full))
    for r in r_ng:
        if not r['gated']:
            r['health_tick_after'] += 1
            break
    out_ng, rc_ng = evaluate(m_ng, s_ng, r_ng, 'oracle250_full')
    check('nongated_mutation_caught', rc_ng == 1 and any(f['check'] == 'nongated_zero_state_change' for f in out_ng['failed_checks']), out_ng.get('failed_checks'))

    # RunTick chain mutation
    m_rt, s_rt, r_rt = copy.deepcopy((m_full, s_full, r_full))
    r_rt[5]['run_tick_before'] -= 50
    out_rt, rc_rt = evaluate(m_rt, s_rt, r_rt, 'oracle250_full')
    check('run_tick_chain_mutation_caught', rc_rt == 1 and any(f['check'] == 'run_tick_chain_exact' for f in out_rt['failed_checks']), out_rt.get('failed_checks'))

    # Band overlap injection -> UNDECIDABLE + rc=1
    bad_bands = dict(BANDS)
    bad_bands['nonfull_40s_step_ms'] = (6500.0, 8200.0)  # overlaps [5800, 6600]
    out_bo, rc_bo = evaluate(m_nf, s_nf, r_nf, 'oracle250_nonfull', bands_override=bad_bands)
    check('band_overlap_forces_undecidable_rc1', rc_bo == 1 and out_bo['verdict'] == 'UNDECIDABLE' and any(f['check'] == 'threshold_bands_nonoverlap' for f in out_bo['failed_checks']), out_bo.get('failed_checks'))
    check('default_bands_nonoverlap_clean', find_band_overlaps(BANDS) == [], find_band_overlaps(BANDS))

    # Port leak injection
    m_p, s_p, r_p = copy.deepcopy((m_full, s_full, r_full))
    s_p['owned_udp_endpoints_at_end'] = [43210]
    out_p, rc_p = evaluate(m_p, s_p, r_p, 'oracle250_full')
    check('udp_port_leak_caught', rc_p == 1 and any(f['check'] == 'owned_udp_endpoints_zero' for f in out_p['failed_checks']), out_p.get('failed_checks'))

    # Action simulation chain works
    m_a, s_a, r_a = _synth_ndjson('nonfull', 250, 50, 20, action_interval_ms=2000)
    out_a, rc_a = evaluate(m_a, s_a, r_a, 'smoke_integrity')
    check('synth_action_sim_integrity_passes', rc_a == 0 and out_a['action_inject_count'] >= 8, out_a.get('failed_checks'))

    passed = sum(1 for _, ok, _ in results if ok)
    total = len(results)
    summary_out = {'selftest_passed': passed, 'selftest_total': total, 'all_pass': passed == total}
    print(json.dumps(summary_out, ensure_ascii=False))
    return 0 if passed == total else 1


def main():
    ap = argparse.ArgumentParser(description='Verify T-237 A1 HP-pace NDJSON (exit 0 pass, 1 fail/undecidable, 2 malformed).')
    ap.add_argument('ndjson', nargs='?', help='Path to NDJSON file produced by RunCadenceHp')
    ap.add_argument('--profile', choices=PROFILES, help='Pre-registered check profile')
    ap.add_argument('--selftest', action='store_true', help='Run pure in-memory unit tests and exit (zero file I/O)')
    args = ap.parse_args()
    if args.selftest:
        sys.exit(run_selftest())
    if not args.ndjson or not args.profile:
        ap.error('ndjson positional and --profile are required unless --selftest')
    try:
        meta, summary, rows = load_ndjson(args.ndjson)
        out, rc = evaluate(meta, summary, rows, args.profile)
    except (OSError, ValueError, KeyError, TypeError, json.JSONDecodeError) as exc:
        print(json.dumps({'all_pass': False, 'verdict': 'MALFORMED_INPUT', 'input_error': str(exc)[:400]}, ensure_ascii=False), file=sys.stderr)
        sys.exit(2)
    out['ndjson'] = args.ndjson
    print(json.dumps(out, ensure_ascii=False))
    sys.exit(rc)


if __name__ == '__main__':
    main()
