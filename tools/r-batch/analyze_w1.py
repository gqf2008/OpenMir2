#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""analyze_w1 — W1（D-13 正面样本）frames/rng-stream 只读分析器（卡 rf5-adopt / RF-5）。

来源：`E:/OPC/docs/w1-batch-run-20261215.md` §6.1 内嵌 Python（2026-12-15 收编），
并补齐 P13-1 / P13-2 / P13-4 判定与 `--selftest` 正/负夹具。

输入布局（每跑一个目录，默认 1r/2r/3r）：
  <root>/w1-csharp-<run>/csharp/frames.ndjson
  <root>/w1-csharp-<run>/csharp/rng-stream.tsv   # 5 列 seq/kind/max/result/site；头两行 INJECT_OK/SEED_PROBE

输出：每跑写 `<root>/w1-analysis-<run>.json`（只读输入，不连栈/库/端口）；stdout 打印汇总。
判定（照 W1 执行单 §6）：
  * P13-1：池化 ident14 >= 1 且每条可归因 `GuildOfficial.Run` 的 `Random(40)` → `Random(30)==0` 命中支
           （每跑 `hit_branch_30_zero >= ident14`）；ident14=0 且 rng 正常 ⇒ FALSIFIED；
           rng 缺失/缺 site/坏列/无头 ⇒ UNDECIDABLE（装置红，不洗绿）。
  * P13-2：所有 ident14 帧 100% 满足 12B 头形：param==29、tag==32、series∈0..7、body_len==0、
           tail∈("",None)，且 recog 在 ident10/41 的 NPC 上下文里；任一例外 ⇒ FALSIFIED。
  * P13-4：单客户端窗口只作旁证（非 Play 收件人集合以代码锚 BaseObject.Message.cs:429-443 /
           PlayObject.Message.cs:1433-1437 为准）；无 14 / 形错时不给 PASS。
退出码：0 = 分析完成且 P13-1/2/4 均 PASS（P13-4 可为旁证）；
        1 = 任一 P13 证伪/FAIL；2 = 用法错或装置红（frames/rng 缺失/坏、不可判）。
用法：
  python -I -B tools/r-batch/analyze_w1.py --root <W1 evidence root> [--runs 1r,2r,3r] [--json] [--no-write]
  python -I -B tools/r-batch/analyze_w1.py --selftest
"""
from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import tempfile

DEFAULT_RUNS = "1r,2r,3r"
NPC_CTX_IDENTS = (10, 41)
HIT_IDENT = 14
KING_POS = (29, 32)  # 比奇国王 (0122 29,32)
PLACEMENT = {"map": "0122", "x": 29, "y": 33}  # W1 玩家位（南邻格，Chebyshev=1）


def _read_jsonl(path):
    rows = []
    with open(path, encoding="utf-8") as fh:
        for lineno, line in enumerate(fh, 1):
            if not line.strip():
                continue
            try:
                rows.append(json.loads(line))
            except ValueError as ex:
                raise ValueError("frames.ndjson:%d 不是合法 JSON：%s" % (lineno, ex))
    return rows


def _read_rng(path):
    """读 rng-stream.tsv；返回 (state, guild_rows)。"""
    st = {"present": False, "head_ok": False, "bad_lines": 0, "reason": "", "ok": False}
    if not os.path.isfile(path):
        st["reason"] = "rng-stream.tsv missing"
        return st, []
    st["present"] = True
    try:
        with open(path, encoding="utf-8", errors="replace") as fh:
            lines = [ln.rstrip("\r\n") for ln in fh if ln.strip()]
    except OSError as ex:
        st["reason"] = "rng-stream.tsv unreadable: %s" % ex
        return st, []
    head = "\n".join(lines[:4])
    st["head_ok"] = ("INJECT_OK" in head) and ("SEED_PROBE" in head)
    if not st["head_ok"]:
        st["reason"] = "rng-stream.tsv missing INJECT_OK/SEED_PROBE header"
    guild = []
    for idx, ln in enumerate(lines[2:], start=3):
        cols = ln.split("\t")
        if len(cols) < 5 or not cols[4].strip():
            st["bad_lines"] += 1
            if not st["reason"]:
                st["reason"] = "rng-stream.tsv line %d malformed (need 5 cols + site): %r" % (idx, ln[:120])
            continue
        if "GuildOfficial.Run@GuildOfficial.cs" in cols[4]:
            guild.append(cols)
    st["ok"] = st["present"] and st["head_ok"] and st["bad_lines"] == 0
    if st["present"] and st["bad_lines"] and not st["head_ok"]:
        st["reason"] = "rng-stream.tsv bad header and %d malformed line(s)" % st["bad_lines"]
    return st, guild


def analyze_run(root, run):
    """分析一跑；返回 (rec, meta)。"""
    side = os.path.join(root, "w1-csharp-%s" % run, "csharp")
    fp = os.path.join(side, "frames.ndjson")
    rp = os.path.join(side, "rng-stream.tsv")
    meta = {"run": run, "frames_missing": False, "rng": None, "shape_bad": 0,
            "ident14": 0, "hit_branch": 0, "turns": 0, "guild_rng": 0,
            "device_errors": []}
    if not os.path.isfile(fp):
        meta["frames_missing"] = True
        meta["device_errors"].append("run%s: MISSING %s" % (run, fp))
        rec = {"run": run, "error": "MISSING frames.ndjson", "frames": 0, "ident14": 0,
               "shape_bad": [], "npc_10_41": [], "guild_rng_lines": 0,
               "hit_branch_30_zero": 0, "hits": [], "rng_present": os.path.isfile(rp),
               "rng_invalid": True, "rng_head_ok": False, "turn_branch_40_zero": 0,
               "placement": PLACEMENT}
        return rec, meta
    try:
        frames = _read_jsonl(fp)
    except (OSError, ValueError) as ex:
        meta["device_errors"].append("run%s: frames unreadable/bad: %s" % (run, ex))
        rec = {"run": run, "error": str(ex), "frames": 0, "ident14": 0,
               "shape_bad": [], "npc_10_41": [], "guild_rng_lines": 0,
               "hit_branch_30_zero": 0, "hits": [], "rng_present": os.path.isfile(rp),
               "rng_invalid": True, "rng_head_ok": False, "turn_branch_40_zero": 0,
               "placement": PLACEMENT}
        return rec, meta

    hits = [f for f in frames if f.get("ident") == HIT_IDENT]
    ctx = [(f.get("recog"), f.get("param"), f.get("tag"))
           for f in frames if f.get("ident") in NPC_CTX_IDENTS]
    npc = sorted({(r, p, t) for (r, p, t) in ctx})
    ctx_recogs = {r for (r, _p, _t) in ctx if r is not None}

    shape_bad = []
    for f in hits:
        reasons = []
        if f.get("param") != KING_POS[0]:
            reasons.append("param!=%d" % KING_POS[0])
        if f.get("tag") != KING_POS[1]:
            reasons.append("tag!=%d" % KING_POS[1])
        s = f.get("series")
        if isinstance(s, bool) or not isinstance(s, int) or not (0 <= s <= 7):
            reasons.append("series not in 0..7")
        if f.get("body_len") != 0:
            reasons.append("body_len!=0")
        if f.get("tail") not in ("", None):
            reasons.append("tail not empty")
        if f.get("recog") not in ctx_recogs:
            reasons.append("recog not in ident10/41 NPC context")
        if reasons:
            item = {k: f.get(k) for k in ("t_ms", "ident", "recog", "param", "tag",
                                          "series", "body_len", "tail")}
            item["reasons"] = reasons
            shape_bad.append(item)

    rng_st, guild = _read_rng(rp)
    meta["rng"] = rng_st
    meta["shape_bad"] = len(shape_bad)
    meta["ident14"] = len(hits)
    branch = []
    turns = 0
    for a in guild:
        if a[2] == "40" and a[3] == "0":
            turns += 1
    for a, b in zip(guild, guild[1:]):
        if a[2] == "40" and b[2] == "30" and b[3] == "0":
            branch.append({"seq40": a[0], "seq30": b[0]})
    meta["hit_branch"] = len(branch)
    meta["turns"] = turns
    meta["guild_rng"] = len(guild)
    if not rng_st["ok"]:
        meta["device_errors"].append("run%s: rng %s" % (run, rng_st["reason"] or "invalid"))

    rec = {
        "run": run,
        "frames": len(frames),
        "ident14": len(hits),
        "shape_bad": shape_bad,
        "npc_10_41": npc[:20],
        "guild_rng_lines": len(guild),
        "hit_branch_30_zero": len(branch),
        "turn_branch_40_zero": turns,
        "rng_present": rng_st["present"],
        "rng_head_ok": rng_st["head_ok"],
        "rng_invalid": not rng_st["ok"],
        "rng_reason": rng_st["reason"],
        "hits": [{k: f.get(k) for k in ("t_ms", "recog", "param", "tag", "series",
                                        "body_len", "body_sha256", "tail")} for f in hits],
        "placement": PLACEMENT,
    }
    return rec, meta


def _verdicts(recs, metas):
    device_errors = []
    for m in metas:
        device_errors.extend(m["device_errors"])
    pooled14 = sum(r.get("ident14", 0) for r in recs)
    total_bad = sum(m["shape_bad"] for m in metas)
    if device_errors:
        p131 = p132 = p134 = "UNDECIDABLE"
        why = "; ".join(device_errors)
    else:
        if pooled14 == 0:
            p131 = "FALSIFIED"
        else:
            unattributed = any(m["ident14"] > 0 and m["hit_branch"] < m["ident14"] for m in metas)
            p131 = "FAIL" if unattributed else "PASS"
        if pooled14 == 0:
            p132 = "UNDECIDABLE"
        else:
            p132 = "FALSIFIED" if total_bad > 0 else "PASS"
        if pooled14 == 0:
            p134 = "UNDECIDABLE"
        elif total_bad > 0:
            p134 = "FAIL"
        else:
            p134 = "PASS(ancillary-only; non-Play recipients per code anchors)"
        why = ""
    return {
        "pooled_ident14": pooled14,
        "shape_bad_total": total_bad,
        "device_errors": device_errors,
        "p13_1": p131,
        "p13_2": p132,
        "p13_4": p134,
        "notes": {
            "p13_1": why,
            "p13_4": "single-client window is ancillary only; non-Play recipient set per "
                     "BaseObject.Message.cs:429-443 & PlayObject.Message.cs:1433-1437; "
                     "player 0122(29,33) vs king(29,32) Chebyshev=1; T-154 residual4 11/12 boundary",
        },
    }


def analyze_root(root, runs=DEFAULT_RUNS, write=True):
    run_list = [x.strip() for x in runs.split(",") if x.strip()]
    recs, metas = [], []
    for run in run_list:
        rec, meta = analyze_run(root, run)
        recs.append(rec)
        metas.append(meta)
        if write:
            out = os.path.join(root, "w1-analysis-%s.json" % run)
            with open(out, "w", encoding="utf-8", newline="\n") as fh:
                json.dump(rec, fh, ensure_ascii=False, indent=2)
                fh.write("\n")
    verdicts = _verdicts(recs, metas)
    doc = {"root": root, "runs": run_list, "per_run": recs, "verdicts": verdicts}
    if verdicts["device_errors"]:
        rc = 2
    elif (verdicts["p13_1"] == "PASS" and verdicts["p13_2"] == "PASS"
          and verdicts["p13_4"].startswith("PASS")):
        rc = 0
    else:
        rc = 1
    return doc, rc


def _print_doc(doc):
    for rec in doc["per_run"]:
        if "error" in rec:
            print("run%s: ERROR %s" % (rec.get("run"), rec["error"]))
            continue
        print("run%s: frames=%d ident14=%d shape_bad=%d guild_rng=%d hit_branch=%d turns=%d rng_ok=%s"
              % (rec["run"], rec["frames"], rec["ident14"], len(rec["shape_bad"]),
                 rec["guild_rng_lines"], rec["hit_branch_30_zero"],
                 rec["turn_branch_40_zero"], not rec["rng_invalid"]))
    v = doc["verdicts"]
    print("POOLED ident14 =", v["pooled_ident14"])
    print("P13-1 = %s | P13-2 = %s | P13-4 = %s" % (v["p13_1"], v["p13_2"], v["p13_4"]))
    if v["device_errors"]:
        print("DEVICE_RED: " + "; ".join(v["device_errors"]))


def _selftest_fixture(root, runs, hits=1, shape_override=None, rng_mode="ok"):
    """在临时 root 下合成 W1 夹具；rng_mode: ok/no_rng/bad_cols/no_hit/no_head。"""
    shape_override = shape_override or {}
    for run in runs:
        side = os.path.join(root, "w1-csharp-%s" % run, "csharp")
        os.makedirs(side, exist_ok=True)
        frames = [
            {"seq": 1, "t_ms": 100, "ident": 10, "recog": 9001, "param": 29, "tag": 32,
             "series": 0, "body_len": 0, "tail": ""},
            {"seq": 2, "t_ms": 200, "ident": 41, "recog": 9001, "param": 29, "tag": 32,
             "series": 0, "body_len": 0, "tail": ""},
        ]
        for i in range(hits):
            f = {"seq": 10 + i, "t_ms": 1000 + i, "ident": 14, "recog": 9001, "param": 29,
                 "tag": 32, "series": 3, "body_len": 0, "body_sha256": "0" * 64, "tail": ""}
            f.update(shape_override)
            frames.append(f)
        with open(os.path.join(side, "frames.ndjson"), "w", encoding="utf-8", newline="\n") as fh:
            for f in frames:
                fh.write(json.dumps(f, ensure_ascii=False) + "\n")
        rp = os.path.join(side, "rng-stream.tsv")
        if rng_mode == "no_rng":
            continue
        lines = ["INJECT_OK\tseed=1", "SEED_PROBE\tseed=1\tvalue=7"]
        if rng_mode == "no_head":
            lines = []
        if rng_mode == "bad_cols":
            lines.append("1\tNext\t40\t17")
        elif rng_mode == "no_hit":
            lines.append("1\tNext\t40\t17\tGameSrv.Npc.GuildOfficial.Run@GuildOfficial.cs:41")
            lines.append("2\tNext\t30\t1\tGameSrv.Npc.GuildOfficial.Run@GuildOfficial.cs:47")
        else:
            lines.append("1\tNext\t40\t17\tGameSrv.Npc.GuildOfficial.Run@GuildOfficial.cs:41")
            lines.append("2\tNext\t30\t0\tGameSrv.Npc.GuildOfficial.Run@GuildOfficial.cs:47")
        with open(rp, "w", encoding="utf-8", newline="\n") as fh:
            fh.write("\n".join(lines) + ("\n" if lines else ""))


def selftest():
    checks = []

    def chk(name, cond):
        checks.append((name, bool(cond)))

    with tempfile.TemporaryDirectory(prefix="analyze_w1_selftest_") as td:
        pos = os.path.join(td, "pos")
        _selftest_fixture(pos, ("1r", "2r", "3r"), hits=1)
        doc, rc = analyze_root(pos, "1r,2r,3r")
        v = doc["verdicts"]
        chk("positive rc=0", rc == 0)
        chk("positive P13-1 PASS", v["p13_1"] == "PASS")
        chk("positive P13-2 PASS", v["p13_2"] == "PASS")
        chk("positive P13-4 PASS ancillary", v["p13_4"].startswith("PASS"))
        chk("positive pooled ident14=3", v["pooled_ident14"] == 3)
        chk("positive writes per-run json",
            os.path.isfile(os.path.join(pos, "w1-analysis-1r.json")))

        no14 = os.path.join(td, "no14")
        _selftest_fixture(no14, ("1r",), hits=0)
        doc, rc = analyze_root(no14, "1r")
        chk("no-ident14 rc=1", rc == 1)
        chk("no-ident14 P13-1 FALSIFIED", doc["verdicts"]["p13_1"] == "FALSIFIED")
        chk("no-ident14 P13-2 UNDECIDABLE", doc["verdicts"]["p13_2"] == "UNDECIDABLE")

        bads = {
            "param": {"param": 30},
            "tail": {"tail": "x"},
            "body": {"body_len": 1},
            "series": {"series": 8},
            "recog": {"recog": 1234},
        }
        for tag, ov in bads.items():
            d = os.path.join(td, "shape_" + tag)
            _selftest_fixture(d, ("1r",), hits=1, shape_override=ov)
            doc, rc = analyze_root(d, "1r")
            chk("shape-%s rc=1" % tag, rc == 1)
            chk("shape-%s P13-2 FALSIFIED" % tag,
                doc["verdicts"]["p13_2"] == "FALSIFIED")
            chk("shape-%s shape_bad=1" % tag, doc["verdicts"]["shape_bad_total"] == 1)

        norg = os.path.join(td, "no_rng")
        _selftest_fixture(norg, ("1r",), hits=1, rng_mode="no_rng")
        doc, rc = analyze_root(norg, "1r")
        chk("no-rng rc=2", rc == 2)
        chk("no-rng P13-1 UNDECIDABLE", doc["verdicts"]["p13_1"] == "UNDECIDABLE")
        chk("no-rng device error", bool(doc["verdicts"]["device_errors"]))

        for tag in ("bad_cols", "no_head"):
            d = os.path.join(td, "rng_" + tag)
            _selftest_fixture(d, ("1r",), hits=1, rng_mode=tag)
            doc, rc = analyze_root(d, "1r")
            chk("rng-%s rc=2" % tag, rc == 2)
            chk("rng-%s device error" % tag, bool(doc["verdicts"]["device_errors"]))

        nohit = os.path.join(td, "no_hit")
        _selftest_fixture(nohit, ("1r",), hits=1, rng_mode="no_hit")
        doc, rc = analyze_root(nohit, "1r")
        chk("unattributed rc=1", rc == 1)
        chk("unattributed P13-1 FAIL", doc["verdicts"]["p13_1"] == "FAIL")

        root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
        scen = os.path.join(root, "tools", "probe", "scenarios", "w1_idle_0122.json")
        probe = os.path.join(root, "tools", "probe", "mir2_probe.py")
        if os.path.isfile(scen) and os.path.isfile(probe):
            p = subprocess.run([sys.executable, "-I", "-B", probe, "--check-scenario",
                                "--scenario", scen], capture_output=True, text=True,
                               timeout=60)
            chk("scenario w1_idle_0122 --check-scenario rc=0",
                p.returncode == 0 and "scenario OK" in p.stdout)
        else:
            chk("scenario anchor files exist", False)

    ok = sum(1 for _n, c in checks if c)
    for name, cond in checks:
        print(("PASS " if cond else "FAIL ") + name)
    print("analyze_w1 selftest: %s %d/%d" % ("GREEN" if ok == len(checks) else "RED",
                                             ok, len(checks)))
    return 0 if ok == len(checks) else 1


def main(argv=None):
    ap = argparse.ArgumentParser(description="W1 frames/rng-stream analyzer (P13-1/2/4)")
    ap.add_argument("--root", help="W1 evidence root (contains w1-csharp-<run>/csharp)")
    ap.add_argument("--runs", default=DEFAULT_RUNS, help="comma list of run labels (default 1r,2r,3r)")
    ap.add_argument("--json", action="store_true", help="print full pooled JSON to stdout")
    ap.add_argument("--no-write", action="store_true", help="do not write w1-analysis-<run>.json")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv)
    if args.selftest:
        return selftest()
    if not args.root:
        ap.print_usage(sys.stderr)
        return 2
    if not os.path.isdir(args.root):
        print("analyze_w1: root 不存在：%s" % args.root, file=sys.stderr)
        return 2
    doc, rc = analyze_root(args.root, args.runs, write=not args.no_write)
    if args.json:
        print(json.dumps(doc, ensure_ascii=False, indent=2))
    else:
        _print_doc(doc)
    return rc


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
