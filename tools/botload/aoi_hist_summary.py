#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""aoi_hist_summary.py — P0-1-AOI-HIST 只读汇总（卡 openmir2-aoi-hist）。

输入：`mem_gauge.ndjson`（每行 additive 字段：`actors_min` / `actors_hist_width`=32 /
      `actors_hist_overflow_bucket`=160 / `actors_hist[161]` / `aoi_maps_max`=8 / `aoi_maps`）。
规则（与 design R1/实现一致）：
  * bucket i<160 覆盖 [32i, 32i+31]；bucket 160 = c>=5120 溢出桶（只给下界 5120，不外推上界）。
  * 分位：hist 累计占比首次 >= q*total 的桶；非溢出桶内线性插值：
      value = i*W + (need - cum_before)/h_i * W，clamp 到 i*W+W-1；
    落 bucket 160 时报告字符串 `>=5120`（不做 5119 内插值/不伪造精确值）。
  * 逐行 fail-closed 校验：hist len/sum==actors_bots_sampled、actors_total 在
    [Σ_{i<160} 32i*h_i + 5120*h160, Σ_{i<160}(32i+31)*h_i + actors_max*h160]、
    actors_min<=mean<=actors_max、Σaoi_maps.bots==bots、Σaoi_maps.sum==actors_total、
    maps<=9 且仅末项可为 __other__、字段齐；任一失败 rc=2。
  * 5000 敏感性按 P0-1 R2 §3 固定系数（actor 3386.9 MiB/2,001,935 actors，非 actor
    1,007.08 MiB/2000 bots，committed/live=4997.45/4393.98）；仅作为量级表，不替代实测。

用法：
  python -I -B tools/botload/aoi_hist_summary.py --gauge <mem_gauge.ndjson> [--out <json>]
  python -I -B tools/botload/aoi_hist_summary.py --selftest
"""
from __future__ import annotations

import argparse
import json
import os
import sys
import tempfile

HIST_WIDTH = 32
HIST_OVERFLOW_BUCKET = 160
HIST_LEN = 161
OVERFLOW_MIN = 5120
MAPS_MAX = 8

# P0-1 R2 实测系数（tier2000 late snapshot）——仅用于 5000 敏感性量级表。
_P01_ACTOR_MIB = 3386.9
_P01_ACTORS = 2001935
_P01_LIVE_MIB = 4393.98
_P01_COMMITTED_MIB = 4997.45
_P01_BOTS = 2000
_P01_NONACTOR_PER_BOT_MIB = (_P01_LIVE_MIB - _P01_ACTOR_MIB) / _P01_BOTS
_P01_COMMITTED_RATIO = _P01_COMMITTED_MIB / _P01_LIVE_MIB


def _int(v):
    return v if isinstance(v, int) and not isinstance(v, bool) else None


def validate_row(row):
    """返回该行校验错误列表（空=通过）。

    AOI-3 口径：溢出桶上界用全局 `actors_max`（安全但偏松；逐行更紧边界需另设计）；
    已有 min/mean/max 与 sum/sum-hash fail-closed 保底，维持现状。
    """
    errs = []
    if not isinstance(row, dict):
        return ["row is not an object: %r" % (type(row).__name__,)]
    bots = _int(row.get("actor_bots_sampled"))
    total = _int(row.get("actors_total"))
    amin = _int(row.get("actors_min"))
    amax = _int(row.get("actors_max"))
    width = _int(row.get("actors_hist_width"))
    overflow = _int(row.get("actors_hist_overflow_bucket"))
    maps_max = _int(row.get("aoi_maps_max"))
    hist = row.get("actors_hist")
    maps = row.get("aoi_maps")
    for name, val in (("actor_bots_sampled", bots), ("actors_total", total), ("actors_min", amin),
                      ("actors_max", amax), ("actors_hist_width", width),
                      ("actors_hist_overflow_bucket", overflow), ("aoi_maps_max", maps_max)):
        if val is None:
            errs.append("missing/non-int %s" % name)
    if width is not None and width != HIST_WIDTH:
        errs.append("actors_hist_width=%r expected %d" % (width, HIST_WIDTH))
    if overflow is not None and overflow != HIST_OVERFLOW_BUCKET:
        errs.append("actors_hist_overflow_bucket=%r expected %d" % (overflow, HIST_OVERFLOW_BUCKET))
    if maps_max is not None and maps_max != MAPS_MAX:
        errs.append("aoi_maps_max=%r expected %d" % (maps_max, MAPS_MAX))
    if not isinstance(hist, list) or len(hist) != HIST_LEN:
        errs.append("actors_hist must be list length %d" % HIST_LEN)
        hist = None
    elif any(_int(x) is None or x < 0 for x in hist):
        errs.append("actors_hist has non-int/negative entry")
        hist = None
    if hist is not None and bots is not None:
        if sum(hist) != bots:
            errs.append("sum(actors_hist)=%d != actor_bots_sampled=%d" % (sum(hist), bots))
    if bots is not None and total is not None and amin is not None and amax is not None:
        if bots > 0:
            if not (amin <= total / bots <= amax):
                errs.append("actors_min<=mean<=actors_max violated: min=%d mean=%.3f max=%d" % (amin, total / bots, amax))
            if amin < 0 or amax < amin:
                errs.append("bad actors_min/actors_max %d/%d" % (amin, amax))
        elif total != 0 or amin != 0 or amax != 0:
            errs.append("bots=0 but total/min/max nonzero: %r/%r/%r" % (total, amin, amax))
        if hist is not None and bots > 0:
            lower = sum(32 * i * hist[i] for i in range(160)) + OVERFLOW_MIN * hist[160]
            upper = sum((32 * i + 31) * hist[i] for i in range(160)) + amax * hist[160]
            if not (lower <= total <= upper):
                errs.append("actors_total=%d outside hist bounds [%d,%d]" % (total, lower, upper))
    if not isinstance(maps, list):
        errs.append("aoi_maps must be list")
        maps = None
    elif len(maps) > MAPS_MAX + 1:
        errs.append("aoi_maps len %d > %d" % (len(maps), MAPS_MAX + 1))
    if maps is not None and bots is not None and total is not None:
        seen = set()
        mb = ms = 0
        for j, m in enumerate(maps):
            if not isinstance(m, dict):
                errs.append("aoi_maps[%d] not object" % j)
                continue
            name = m.get("map")
            b = _int(m.get("bots"))
            s = _int(m.get("sum"))
            mn = _int(m.get("min"))
            mx = _int(m.get("max"))
            if not isinstance(name, str) or not name:
                errs.append("aoi_maps[%d].map invalid" % j)
            elif name in seen:
                errs.append("aoi_maps duplicate map %r" % name)
            else:
                seen.add(name)
            if name == "__other__" and j != len(maps) - 1:
                errs.append("aoi_maps __other__ must be last")
            if None in (b, s, mn, mx) or b <= 0 or mn < 0 or mx < mn or s < mn * b or s > mx * b:
                errs.append("aoi_maps[%d] bad numeric fields" % j)
                continue
            if not (mn <= s / b <= mx):
                errs.append("aoi_maps[%d] min<=mean<=max violated" % j)
            mb += b
            ms += s
        if mb != bots:
            errs.append("sum(aoi_maps.bots)=%d != actor_bots_sampled=%d" % (mb, bots))
        if ms != total:
            errs.append("sum(aoi_maps.sum)=%d != actors_total=%d" % (ms, total))
    return errs


def quantile_from_hist(hist, q, width=HIST_WIDTH, overflow=HIST_OVERFLOW_BUCKET):
    """hist 分位；落溢出桶返回 '>=5120'（不内插）。"""
    if not hist:
        return None
    total = sum(hist)
    if total <= 0:
        return None
    need = q * total
    cum = 0
    for i, c in enumerate(hist):
        if c <= 0:
            continue
        prev = cum
        cum += c
        if cum >= need:
            if i >= overflow:
                return ">=%d" % (overflow * width)
            frac = (need - prev) / c
            val = i * width + frac * width
            upper = i * width + width - 1
            if val > upper:
                val = upper
            if val < i * width:
                val = i * width
            return round(val, 2)
    return None


def sensitivity_table(m5_values=(500, 750, 1001, 1500, 2000, 2500)):
    """使用 P0-1 R2 固定系数的 5000 量级表（GiB）。"""
    out = []
    for m5 in m5_values:
        actor_gib = _P01_ACTOR_MIB * (5000.0 * m5 / _P01_ACTORS) / 1024.0
        live_gib = _P01_NONACTOR_PER_BOT_MIB * 5000.0 / 1024.0 + actor_gib
        committed_gib = live_gib * _P01_COMMITTED_RATIO
        out.append({
            "m5": m5,
            "actor_gib": round(actor_gib, 2),
            "live_gib": round(live_gib, 2),
            "committed_est_gib": round(committed_gib, 2),
        })
    return out


def summarize_row(row):
    errs = validate_row(row)
    if errs:
        return None, errs
    hist = row["actors_hist"]
    bots = row["actor_bots_sampled"]
    total = row["actors_total"]
    return {
        "uptime_ms": row.get("uptime_ms"),
        "bots": bots,
        "total": total,
        "min": row["actors_min"],
        "max": row["actors_max"],
        "mean": round(total / bots, 3) if bots else 0.0,
        "p50": quantile_from_hist(hist, 0.50),
        "p95": quantile_from_hist(hist, 0.95),
        "p99": quantile_from_hist(hist, 0.99),
        "maps": [{"map": m["map"], "bots": m["bots"], "sum": m["sum"], "min": m["min"], "max": m["max"]}
                 for m in row["aoi_maps"]],
    }, []


def summarize_rows(rows):
    out_rows = []
    errors = []
    for i, row in enumerate(rows):
        res, errs = summarize_row(row)
        if errs:
            errors.append({"row": i, "errors": errs})
        else:
            out_rows.append(res)
    result = {
        "schema": "aoi-hist-summary/1",
        "rows_total": len(rows),
        "rows_valid": len(out_rows),
        "errors": errors,
        "rows": out_rows,
        "last": out_rows[-1] if out_rows else None,
        "sensitivity_5000": sensitivity_table(),
    }
    return result, errors


def _atomic_write(path, text):
    d = os.path.dirname(os.path.abspath(path)) or "."
    os.makedirs(d, exist_ok=True)
    fd, tmp = tempfile.mkstemp(prefix=".aoi_hist_", suffix=".tmp", dir=d)
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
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
            print("AOI_HIST PASS %s %s" % (name, detail))
        else:
            failed += 1
            print("AOI_HIST FAIL %s %s" % (name, detail))

    def row(hist, bots, total, amin, amax, maps, uptime=1000):
        return {
            "uptime_ms": uptime, "actors_hist_width": 32, "actors_hist_overflow_bucket": 160,
            "actors_hist": hist, "actor_bots_sampled": bots, "actors_total": total,
            "actors_min": amin, "actors_max": amax, "aoi_maps_max": 8, "aoi_maps": maps,
        }

    def h(n=161, **kw):
        v = [0] * n
        for k, c in kw.items():
            v[int(k[1:])] = c
        return v

    # quantile: single bucket 0 (c=0..31), interpolation
    h1 = h(h0=10)
    check("quantile-single-bucket0", quantile_from_hist(h1, 0.5) == 16.0 and quantile_from_hist(h1, 0.99) == 31,
          "%r %r" % (quantile_from_hist(h1, 0.5), quantile_from_hist(h1, 0.99)))
    h2 = h(h31=100)
    check("quantile-bucket31", abs(quantile_from_hist(h2, 0.5) - 1008.0) < 0.01)
    h3 = h(h1=1)
    check("quantile-bucket1", abs(quantile_from_hist(h3, 0.5) - 48.0) < 0.01
          and quantile_from_hist(h3, 1.0) == 63.0)
    h4 = h(h160=5)
    check("quantile-overflow-marker", quantile_from_hist(h4, 0.5) == ">=5120"
          and quantile_from_hist(h4, 0.99) == ">=5120")
    h5 = h(h159=10, h160=1)
    check("quantile-p99-overflow-p50-not", quantile_from_hist(h5, 0.5) != ">=5120"
          and quantile_from_hist(h5, 0.99) == ">=5120",
          "%r %r" % (quantile_from_hist(h5, 0.5), quantile_from_hist(h5, 0.99)))

    # validate ok row
    good = row(h(h0=1), 1, 1, 1, 1, [{"map": "m0", "bots": 1, "sum": 1, "min": 1, "max": 1}])
    res, errs = summarize_row(good)
    check("validate-good-row", res is not None and not errs and res["p50"] == 16.0, str(errs))
    # sum mismatch
    r_sum = dict(good); r_sum["actors_hist"] = h(h0=2)
    check("validate-sum-mismatch-fail", bool(validate_row(r_sum)))
    # maps sum mismatch
    r_map = dict(good); r_map["aoi_maps"] = [{"map": "m0", "bots": 1, "sum": 2, "min": 1, "max": 1}]
    check("validate-map-sum-mismatch-fail", bool(validate_row(r_map)))
    # min/mean/max violation
    r_mm = dict(good); r_mm["actors_min"] = 2
    check("validate-min-mean-fail", bool(validate_row(r_mm)))
    # overflow upper bound uses actors_max (not 32*160+31)
    h_ov = h(h160=1)
    r_ov_ok = row(h_ov, 1, 6000, 6000, 6000, [{"map": "m0", "bots": 1, "sum": 6000, "min": 6000, "max": 6000}])
    # 2 bots overflow: total 12001 > sum(max)=12000 => upper bound/mean violation must fail
    r_ov_bad = row(h(h160=2), 2, 12001, 5120, 6000,
                   [{"map": "m0", "bots": 2, "sum": 12001, "min": 5120, "max": 6000}])
    check("validate-overflow-upper-bound-actors_max", not validate_row(r_ov_ok) and bool(validate_row(r_ov_bad)),
          str(validate_row(r_ov_bad)))
    # empty bots
    r_zero = row(h(), 0, 0, 0, 0, [])
    check("validate-zero-bots-ok", not validate_row(r_zero))
    r_zero_bad = row(h(), 0, 0, 0, 0, [])
    r_zero_bad["actors_hist"] = h(h0=1)
    check("validate-zero-bots-hist-fail", bool(validate_row(r_zero_bad)))
    # maps >9 / __other__ position
    many = [{"map": "m%d" % i, "bots": 1, "sum": 1, "min": 1, "max": 1} for i in range(9)]
    # build a row with bots=9 total=9 hist h0=9 maps 9 entries (8+other)
    many[-1]["map"] = "__other__"
    r_many = row(h(h0=9), 9, 9, 1, 1, many)
    check("validate-maps-9-ok", not validate_row(r_many))
    many_bad = [dict(m) for m in many]
    many_bad[0]["map"] = "__other__"
    r_many_bad = row(h(h0=9), 9, 9, 1, 1, many_bad)
    check("validate-other-not-last-fail", bool(validate_row(r_many_bad)))

    # summary + sensitivity
    tbl = {x["m5"]: x for x in sensitivity_table()}
    check("sensitivity-m5-2500", tbl[2500]["actor_gib"] == 20.65 and tbl[2500]["live_gib"] == 23.11
          and tbl[2500]["committed_est_gib"] == 26.28, str(tbl[2500]))
    check("sensitivity-m5-1001", tbl[1001]["actor_gib"] == 8.27 and tbl[1001]["live_gib"] == 10.73
          and tbl[1001]["committed_est_gib"] == 12.2, str(tbl[1001]))
    result, errors = summarize_rows([good, r_zero])
    check("summarize-rows", result["rows_valid"] == 2 and not errors and result["last"]["bots"] == 0,
          str(errors))
    # temp file roundtrip (own temp dir only)
    td = tempfile.mkdtemp(prefix="aoi-hist-selftest-")
    try:
        gp = os.path.join(td, "mem_gauge.ndjson")
        with open(gp, "w", encoding="utf-8") as f:
            f.write(json.dumps(good) + "\n")
            f.write(json.dumps(r_ov_ok) + "\n")
        rows = [json.loads(l) for l in open(gp, encoding="utf-8") if l.strip()]
        res2, err2 = summarize_rows(rows)
        check("file-roundtrip", res2["rows_valid"] == 2 and not err2 and res2["rows"][1]["p99"] == ">=5120")
    finally:
        try:
            import shutil
            shutil.rmtree(td, ignore_errors=True)
        except Exception:
            pass

    print("AOI_HIST SELFTEST %s: passed=%d failed=%d" % ("PASS" if failed == 0 else "FAIL", passed, failed))
    return 0 if failed == 0 else 1


def main(argv=None):
    ap = argparse.ArgumentParser(description="aoi_hist_summary (read-only)")
    ap.add_argument("--gauge", help="mem_gauge.ndjson path")
    ap.add_argument("--out", help="write summary JSON atomically to this path")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv)
    if args.selftest:
        return selftest()
    if not args.gauge:
        print("usage: --gauge <mem_gauge.ndjson> [--out <json>] | --selftest", file=sys.stderr)
        return 2
    try:
        rows = []
        with open(args.gauge, "r", encoding="utf-8-sig") as f:
            for ln, raw in enumerate(f, 1):
                s = raw.strip()
                if not s:
                    continue
                try:
                    rows.append(json.loads(s))
                except Exception as e:
                    print("aoi_hist_summary: bad JSON line %d: %s" % (ln, e), file=sys.stderr)
                    return 2
        if not rows:
            print("aoi_hist_summary: empty gauge file", file=sys.stderr)
            return 2
        result, errors = summarize_rows(rows)
        text = json.dumps(result, ensure_ascii=False, indent=2, sort_keys=True) + "\n"
        if errors:
            print("aoi_hist_summary: validation errors: %s" % json.dumps(errors[:5], ensure_ascii=False), file=sys.stderr)
            return 2
        if args.out:
            _atomic_write(args.out, text)
        else:
            sys.stdout.write(text)
        return 0
    except Exception as e:
        print("aoi_hist_summary: ERROR: %s" % e, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
