#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""rng_align_step — 把 RNG 跨侧对齐比较器接进窗口对拍流程的薄适配器。

卡：`openmir2-rng-crossside-alignment`（接线阶段）。比较器本体在
`mir2-rs/tests/parity/m3/rng-trace-probe/rng_crossside_align.py`（原型 head `cbda88d82`，
approve `41c9ae16`）；本文件只做三件事：

  1. 在场景产物目录里定位两侧流水：`<out>/csharp/rng-stream.tsv` 与
     `<out>/rust/rng-stream.tsv`（`card_window.py:1311` 的 `side_dir` 口径）；
  2. 调比较器（structure 模式），落 `<out>/rng-align.json` + `<out>/rng-align.txt`；
  3. 给出**受控退出码** —— `report` 只记录、不判批；`judge` 才把非 ALIGNED 判红。

入口（由 `tools/window/run_batch.sh` 调用）：

```sh
python -I -B tools/conformance/rng_align_step.py --scenario-out <out> --mode report|judge [--json]
python -I -B tools/conformance/rng_align_step.py --selftest [--verbose]
```

模式与退出码（与 run_batch 的 `--rng-align` 一一对应，默认 `off` 时 run_batch 根本不调本文件）：

| mode   | 两侧流水齐 | 退出码 | 落盘 |
| ------ | ---------- | ------ | ---- |
| off    | -          | 0      | 无 |
| report | 是         | 0（ALIGNED / NOT_ALIGNED 都 0） | rng-align.json/.txt |
| report | 否         | 0（status=missing） | rng-align.json |
| report | 比较器判不了 | 2（status=incomparable） | rng-align.json |
| judge  | 是         | 0=ALIGNED / 1=NOT_ALIGNED | rng-align.json/.txt |
| judge  | 否         | 2 | rng-align.json |
| judge  | 比较器判不了 | 2 | rng-align.json |
| 两种 | **锚漂移**（报告含 `anchor_unresolved`） | 2（status=incomparable） | rng-align.json |

**默认行为不变**：run_batch 的 `--rng-align` 缺省 `off`，本文件不会被调用；场景 verdict /
compare_rc / 批次 rc 一字不动。`report` 也**不改**场景 verdict，只多一份证据和一行日志。
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import os
import sys
import tempfile

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
ALIGN_TOOL = os.path.join(REPO_ROOT, "mir2-rs", "tests", "parity", "m3",
                          "rng-trace-probe", "rng_crossside_align.py")
MODES = ("off", "report", "judge")
STATUS_ALIGNED = "aligned"
STATUS_NOT_ALIGNED = "not_aligned"
STATUS_MISSING = "missing"
STATUS_INCOMPARABLE = "incomparable"
STATUS_OFF = "off"
STATUS_ERROR = "error"


def load_align_module(path=None):
    path = path or ALIGN_TOOL
    spec = importlib.util.spec_from_file_location("_rng_crossside_align", path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def stream_paths(scenario_out):
    return (os.path.join(scenario_out, "csharp", "rng-stream.tsv"),
            os.path.join(scenario_out, "rust", "rng-stream.tsv"))


def _write_payload(scenario_out, payload, text=None):
    os.makedirs(scenario_out, exist_ok=True)
    jpath = os.path.join(scenario_out, "rng-align.json")
    with open(jpath, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(payload, fh, ensure_ascii=False, indent=1)
        fh.write("\n")
    if text is not None:
        with open(os.path.join(scenario_out, "rng-align.txt"), "w",
                  encoding="utf-8", newline="\n") as fh:
            fh.write(text)
    return jpath


def run(mode, scenario_out, tool_path=None):
    """返回 `{mode,status,rc,report_path,report}`（report 是内嵌的比较器报告或 None）。"""
    scenario_out = os.path.normpath(scenario_out)
    if mode not in MODES:
        raise ValueError("未知 mode %r（合法：%s）" % (mode, "/".join(MODES)))
    if mode == "off":
        return {"mode": mode, "status": STATUS_OFF, "rc": 0,
                "report_path": None, "report": None}

    cs_path, rs_path = stream_paths(scenario_out)
    missing = [p for p in (cs_path, rs_path) if not os.path.isfile(p)]
    if missing:
        payload = {
            "format": "rng-align-step/1",
            "mode": mode,
            "scenario_out": scenario_out,
            "status": STATUS_MISSING,
            "missing": missing,
            "note": "两侧 rng-stream.tsv 未齐（场景是否带 --rng-log？）",
        }
        jpath = _write_payload(scenario_out, payload)
        return {"mode": mode, "status": STATUS_MISSING,
                "rc": 0 if mode == "report" else 2,
                "report_path": jpath, "report": None}

    try:
        mod = load_align_module(tool_path)
        cs = mod.Trace(cs_path)
        rs = mod.Trace(rs_path)
        report = mod.compare_traces(cs, rs, mode="structure")
    except Exception as exc:  # noqa: BLE001 —— 判不了统一落 incomparable（fail-closed）
        payload = {
            "format": "rng-align-step/1",
            "mode": mode,
            "scenario_out": scenario_out,
            "status": STATUS_INCOMPARABLE,
            "error": "%s: %s" % (type(exc).__name__, exc),
        }
        jpath = _write_payload(scenario_out, payload)
        return {"mode": mode, "status": STATUS_INCOMPARABLE, "rc": 2,
                "report_path": jpath, "report": None}

    verdict = report["verdict"]
    anchor_red = bool(report.get("anchor_unresolved"))
    if anchor_red:
        # 装置红：配对锚可能漂移（一侧有行、对侧 0 行）。此时「缺失」结论不可信，
        # 一律 incomparable/rc=2，不能落成 not_aligned。
        status = STATUS_INCOMPARABLE
    else:
        status = STATUS_ALIGNED if verdict == "ALIGNED" else STATUS_NOT_ALIGNED
    payload = {
        "format": "rng-align-step/1",
        "mode": mode,
        "scenario_out": scenario_out,
        "status": status,
        "tool": os.path.abspath(tool_path or ALIGN_TOOL),
        "inputs": {"csharp": cs_path, "rust": rs_path},
        "anchor_unresolved": report.get("anchor_unresolved", []),
        "report": report,
    }
    import io
    buf = io.StringIO()
    buf.write("== rng_align_step（mode=%s，status=%s）==\n" % (mode, status))
    if anchor_red:
        buf.write("装置红 anchor_unresolved=%d：改锚后重跑，不许当产品缺失。\n"
                  % len(report["anchor_unresolved"]))
    mod.render_text(report, samples=10, out=buf)
    jpath = _write_payload(scenario_out, payload, text=buf.getvalue())
    rc = 0
    if anchor_red:
        rc = 2
    elif mode == "judge" and status != STATUS_ALIGNED:
        rc = 1
    return {"mode": mode, "status": status, "rc": rc,
            "report_path": jpath, "report": report}


# ---------------------------------------------------------------------------
# selftest：合成场景目录，覆盖 off/report/judge × 齐/缺/不可比
# ---------------------------------------------------------------------------
def _trace_text(rows, seed=42, probe=(1434747710, 302596119, 269548474, 1122627734,
                                      361709742, 563913476, 1555655117, 1101493307)):
    lines = ["1\tINJECT_OK\t%d\t0" % seed]
    if probe is not None:
        lines.append("SEED_PROBE " + " ".join(str(x) for x in probe))
    for r in rows:
        lines.append("\t".join(str(x) for x in r))
    return "\n".join(lines) + "\n"


DIR_SITE_CS = "GameSrv.Word.WorldServer.CreateMonster@WorldServer.MonGen.cs:740"
DIR_SITE_RS = "bins/game-svr/src/mongen.rs:498"


def _make_scenario(base, name, with_cs=True, with_rs=True, rust_site=DIR_SITE_RS):
    out = os.path.join(base, name)
    os.makedirs(os.path.join(out, "csharp"), exist_ok=True)
    os.makedirs(os.path.join(out, "rust"), exist_ok=True)
    if with_cs:
        with open(os.path.join(out, "csharp", "rng-stream.tsv"), "w",
                  encoding="utf-8", newline="\n") as fh:
            fh.write(_trace_text([(1, "Next(max)", 8, 3, DIR_SITE_CS),
                                  (2, "Next(max)", 8, 5, DIR_SITE_CS)]))
    if with_rs:
        with open(os.path.join(out, "rust", "rng-stream.tsv"), "w",
                  encoding="utf-8", newline="\n") as fh:
            fh.write(_trace_text([(1, "Next(max)", 8, 3, rust_site),
                                  (2, "Next(max)", 8, 5, rust_site)]))
    return out


def selftest(verbose=False, out=sys.stdout):
    cases = []
    _tmp = tempfile.TemporaryDirectory(prefix="rng-align-step-selftest-")
    base = _tmp.name

    def expect(name, mode, out_dir, want_rc, want_status, want_file=None):
        try:
            res = run(mode, out_dir)
            ok = res["rc"] == want_rc and res["status"] == want_status
            if want_file is not None:
                ok = ok and os.path.isfile(want_file)
            cases.append((name, ok, "rc=%s status=%s" % (res["rc"], res["status"])))
        except Exception as exc:  # noqa: BLE001
            cases.append((name, False, "%s: %s" % (type(exc).__name__, exc)))

    aligned = _make_scenario(base, "aligned")
    expect("S1_report_aligned", "report", aligned, 0, STATUS_ALIGNED,
           os.path.join(aligned, "rng-align.json"))

    bad = _make_scenario(base, "not_aligned")
    with open(os.path.join(bad, "rust", "rng-stream.tsv"), "w",
              encoding="utf-8", newline="\n") as fh:
        fh.write(_trace_text([(1, "Next(max)", 8, 3, DIR_SITE_RS),
                              (2, "Next(max)", 9, 5, DIR_SITE_RS)]))
    expect("S2_report_not_aligned_is_record_only", "report", bad, 0, STATUS_NOT_ALIGNED,
           os.path.join(bad, "rng-align.json"))

    half = _make_scenario(base, "missing", with_rs=False)
    expect("S3_report_missing_stream", "report", half, 0, STATUS_MISSING,
           os.path.join(half, "rng-align.json"))

    expect("S4_judge_aligned", "judge", aligned, 0, STATUS_ALIGNED)
    expect("S5_judge_not_aligned", "judge", bad, 1, STATUS_NOT_ALIGNED)
    expect("S6_judge_missing", "judge", half, 2, STATUS_MISSING)
    expect("S7_off_skips", "off", os.path.join(base, "never-created"), 0, STATUS_OFF)

    # S8 未知 mode 由 run() 抛 ValueError（CLI 层 argparse 也会 rc=2）。
    try:
        run("bogus", aligned)
        cases.append(("S8_unknown_mode", False, "no exception"))
    except ValueError:
        cases.append(("S8_unknown_mode", True, "ValueError as expected"))

    # S9 不可比（未知标记行）⇒ report 记 incomparable、rc=2。
    incomparable = _make_scenario(base, "incomparable")
    with open(os.path.join(incomparable, "csharp", "rng-stream.tsv"), "a",
              encoding="utf-8", newline="\n") as fh:
        fh.write("BOGUS_MARKER x\n")
    expect("S9_report_incomparable", "report", incomparable, 2, STATUS_INCOMPARABLE,
           os.path.join(incomparable, "rng-align.json"))

    # S10/S11 装置红：Rust 侧站点行号漂移（一侧有行、对侧 0 行）⇒ incomparable/rc=2，
    # 两种 mode 都不许落成 not_aligned。
    drifted = _make_scenario(base, "anchor_drift", rust_site="crates/acme/src/foo.rs:1")
    expect("S10_report_anchor_drift_incomparable", "report", drifted, 2, STATUS_INCOMPARABLE,
           os.path.join(drifted, "rng-align.json"))
    expect("S11_judge_anchor_drift_incomparable", "judge", drifted, 2, STATUS_INCOMPARABLE)

    w = out.write
    w("rng_align_step --selftest\n")
    failed = 0
    for name, ok, detail in cases:
        if not ok:
            failed += 1
        w("  %-4s %-38s %s\n" % ("PASS" if ok else "FAIL", name, detail))
    w("res: %d/%d passed, %d failed\n" % (len(cases) - failed, len(cases), failed))
    return 0 if failed == 0 else 1


def main(argv=None):
    ap = argparse.ArgumentParser(prog="rng_align_step.py",
                                 description="RNG 跨侧对齐进对拍流程的适配器")
    ap.add_argument("--scenario-out", help="场景产物目录（含 csharp/ 与 rust/）")
    ap.add_argument("--mode", choices=MODES, default="off",
                    help="off=不跑（默认）；report=只记录；judge=非 ALIGNED 判红")
    ap.add_argument("--tool", help="比较器路径覆盖（默认仓库内 rng_crossside_align.py）")
    ap.add_argument("--json", action="store_true", help="stdout 打一行状态 JSON")
    ap.add_argument("--selftest", action="store_true")
    ap.add_argument("--verbose", action="store_true")
    args = ap.parse_args(argv)

    if args.selftest:
        return selftest(verbose=args.verbose)
    if not args.scenario_out:
        ap.print_usage(sys.stderr)
        sys.stderr.write("需要 --scenario-out（或 --selftest）\n")
        return 2
    try:
        res = run(args.mode, args.scenario_out, tool_path=args.tool)
    except ValueError as exc:
        sys.stderr.write("rng_align_step: %s\n" % exc)
        return 2
    if args.json:
        sys.stdout.write(json.dumps({
            "mode": res["mode"], "status": res["status"], "rc": res["rc"],
            "report": res["report_path"],
        }, ensure_ascii=False) + "\n")
    else:
        sys.stdout.write("rng_align_step: mode=%s status=%s rc=%d%s\n" % (
            res["mode"], res["status"], res["rc"],
            (" report=%s" % res["report_path"]) if res["report_path"] else ""))
    return res["rc"]


if __name__ == "__main__":
    sys.exit(main())
