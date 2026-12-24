#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""selftest_host_clock_context.py — host_clock_context.py 独立离线自测（design v2 §4）。

运行：
  python -I -B tools/conformance/selftest_host_clock_context.py

自测全程在临时目录写副本与 `--out`，不碰历史 05-T261 / 16 等归档原件（并在末尾核原件 sha）。
mock PowerShell 超时 / rc=1 / 非整数输出通过真实子进程脚本驱动工具的 Popen+communicate(timeout) 代码路径。
"""
from __future__ import annotations

import ctypes
import hashlib
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from typing import List, Optional, Tuple

HERE = os.path.dirname(os.path.abspath(__file__))
TOOL = os.path.join(HERE, "host_clock_context.py")
COMPARE_RUNS = os.path.join(HERE, "compare_runs.py")

DEFAULT_T232_EVIDENCE = r"E:\OPC\evidence\w-a-window-20261222\wa1\out\16-T232-wall-spawn"
DEFAULT_T232_RULES = r"E:\OPC\evidence\w-a-window-20261222\rules-w-a-r16.json"
W_A_OUT_ROOT = r"E:\OPC\evidence\w-a-window-20261222\wa1\out"

TICK32_FORBIDDEN_IN_NOTE = ("必须重启", "字段值差 1")


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def sha256_bytes(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()


def load_tool_module():
    spec = importlib.util.spec_from_file_location("host_clock_context_for_selftest", TOOL)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def run_cli(args: List[str], timeout: float = 60.0) -> subprocess.CompletedProcess:
    return subprocess.run([sys.executable, "-I", "-B", TOOL] + args,
                          capture_output=True, text=True, timeout=timeout)


def ps_reference_tick32() -> int:
    p = subprocess.run(
        ["powershell.exe", "-NoProfile", "-Command", "[Console]::Out.Write([Environment]::TickCount)"],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=15,
    )
    if p.returncode != 0:
        raise RuntimeError("reference PowerShell failed rc=%r" % p.returncode)
    return int(p.stdout.decode("ascii").strip(), 10)


def expected_sign(v: int) -> str:
    return "negative" if v < 0 else ("positive" if v > 0 else "zero")


def main(argv: Optional[List[str]] = None) -> int:
    results: List[Tuple[str, bool, str]] = []

    def record(name: str, ok: bool, detail: str = "") -> None:
        results.append((name, ok, detail))
        print(("PASS " if ok else "FAIL ") + name + ((" -- " + detail) if (detail and not ok) else ""), flush=True)

    # 可选：若本机有历史 05-T261 报告，开跑前记 sha，结束后核对未改
    hist_05_reports = []
    if os.path.isdir(W_A_OUT_ROOT):
        for name in os.listdir(W_A_OUT_ROOT):
            if name.startswith("05-T261"):
                rp = os.path.join(W_A_OUT_ROOT, name, "report.json")
                if os.path.isfile(rp):
                    hist_05_reports.append((rp, sha256_file(rp)))

    tool_mod = load_tool_module()
    src_text = open(TOOL, "r", encoding="utf-8").read()
    record("tool_source_and_fixed_note_no_wrong_reboot_claim",
           "必须重启才回正" not in src_text and "必须重启" not in tool_mod.CONTEXT_NOTE_NEGATIVE
           and "49.7103" in src_text and "occupied_a/b" in tool_mod.CONTEXT_NOTE_NEGATIVE)

    with tempfile.TemporaryDirectory(prefix="t261-selftest-") as root:
        # ---------------- 牙 1：--tick32 -404453821 → negative ----------------
        out1 = os.path.join(root, "neg.json")
        p = run_cli(["--out", out1, "--tick32", "-404453821"])
        doc1 = json.load(open(out1, encoding="utf-8")) if os.path.isfile(out1) else {}
        note1 = doc1.get("context_note", "")
        ok = (p.returncode == 0 and doc1.get("format") == "host-clock-context/1"
              and doc1.get("tick32_value") == -404453821 and doc1.get("tick32_sign") == "negative"
              and isinstance(note1, str) and len(note1) > 0
              and "masked_column_violation" in note1 and "occupied" in note1
              and all(w not in note1 for w in TICK32_FORBIDDEN_IN_NOTE)
              and isinstance(doc1.get("captured_at"), str) and ("+" in doc1["captured_at"][10:] or doc1["captured_at"][10:].endswith("Z"))
              and doc1.get("context_note") == tool_mod.CONTEXT_NOTE_NEGATIVE)
        record("tooth1_tick32_negative_fixed_note_and_rc0", ok, "rc=%r doc=%r" % (p.returncode, doc1))

        # 额外：符号与 context_note 绝不依赖 uptime_days（monkeypatch 参考 uptime 变化不影响）
        orig_uptime_fn = tool_mod.read_uptime_days_best_effort
        signs_for_same_tick = set()
        try:
            for fake_u in (None, 1.0, 30.0, 47.9, 60.0):
                tool_mod.read_uptime_days_best_effort = lambda u=fake_u: u  # type: ignore
                r_neg = tool_mod.build_record(ok=True, value=-404453821, source="selftest_inject")
                r_pos = tool_mod.build_record(ok=True, value=12345, source="selftest_inject")
                signs_for_same_tick.add((r_neg["tick32_sign"], r_neg["context_note"] == tool_mod.CONTEXT_NOTE_NEGATIVE,
                                        r_pos["tick32_sign"], r_pos["context_note"], r_neg.get("uptime_days")))
        finally:
            tool_mod.read_uptime_days_best_effort = orig_uptime_fn  # type: ignore
        # 每个 fake_u 只影响 uptime_days 字段，前 4 元组应各只有 1 种组合
        uniq_core = {(a, b, c, d) for (a, b, c, d, _u) in signs_for_same_tick}
        record("uptime_days_never_affects_sign_or_context_note",
               uniq_core == {("negative", True, "positive", "")} and len(signs_for_same_tick) == 5)

        # ---------------- 牙 2：--tick32 0 → zero、context_note=="" ----------------
        out2 = os.path.join(root, "zero.json")
        p = run_cli(["--out", out2, "--tick32", "0"])
        doc2 = json.load(open(out2, encoding="utf-8")) if os.path.isfile(out2) else {}
        ok = p.returncode == 0 and doc2.get("tick32_sign") == "zero" and doc2.get("context_note") == "" and doc2.get("tick32_value") == 0
        record("tooth2_tick32_zero_boundary_rc0_empty_note", ok, "rc=%r doc=%r" % (p.returncode, doc2))

        # ---------------- 牙 3：int32 上下界合法、越界值非 0 退出且不写文件 ----------------
        for val_s, exp_sign, label in (("2147483647", "positive", "max"), ("-2147483648", "negative", "min")):
            op = os.path.join(root, "bound-%s.json" % label)
            p = run_cli(["--out", op, "--tick32", val_s])
            d = json.load(open(op, encoding="utf-8")) if os.path.isfile(op) else {}
            ok = p.returncode == 0 and d.get("tick32_sign") == exp_sign and (
                (d.get("context_note") != "") == (exp_sign == "negative"))
            record("tooth3_boundary_%s_%s" % (label, exp_sign), ok, "rc=%r" % p.returncode)
        for bad in ("2147483648", "-2147483649", "99999999999999999999", "abc", "1.5"):
            op = os.path.join(root, "bad-%s.json" % hashlib.md5(bad.encode()).hexdigest()[:8])
            p = run_cli(["--out", op, "--tick32", bad])
            record("tooth3_out_of_range_or_bad_%s_rc_nonzero_no_file" % bad,
                   p.returncode != 0 and not os.path.exists(op), "rc=%r" % p.returncode)

        # ---------------- 牙 4：mock PowerShell 超时 / rc=1 / 非整数 → rc=2 + error + 非 positive ----------------
        fake_ps = os.path.join(root, "fake_ps.py")
        with open(fake_ps, "w", encoding="utf-8", newline="\n") as f:
            f.write(
                "import sys, time\n"
                "mode = sys.argv[1]\n"
                "if mode == 'timeout':\n"
                "    time.sleep(60)\n"
                "elif mode == 'rc1':\n"
                "    sys.exit(1)\n"
                "elif mode == 'nonint':\n"
                "    sys.stdout.write('not-an-int')\n"
                "elif mode == 'overflow':\n"
                "    sys.stdout.write('2147483648')\n"
            )
        for mode in ("timeout", "rc1", "nonint", "overflow"):
            op = os.path.join(root, "mock-fail-%s.json" % mode)
            t0 = time.monotonic()
            rc = tool_mod.main(["--out", op, "--timeout-s", "1"], probe_cmd=[sys.executable, fake_ps, mode])
            dt = time.monotonic() - t0
            d = json.load(open(op, encoding="utf-8")) if os.path.isfile(op) else {}
            ok = (rc == 2 and os.path.isfile(op) and "error" in d and d.get("error") == "tick32_probe_failed"
                  and d.get("tick32_sign") != "positive" and d.get("powershell_probe_ok") is False
                  and d.get("context_note") == "" and d.get("tick32_value") is None)
            if mode == "timeout" and dt > 15:
                ok = False
            record("tooth4_mock_powershell_%s_rc2_error_json_fail_closed" % mode, ok,
                   "rc=%r dt=%.2fs d=%r" % (rc, dt, d))
            # 失败 JSON 落盘后再次运行同一路径亦因 --out 已存在拒覆盖
            before_sha = sha256_file(op)
            rc_again = tool_mod.main(["--out", op, "--timeout-s", "1"], probe_cmd=[sys.executable, fake_ps, mode])
            record("tooth4_failure_json_also_protected_by_exclusive_out_%s" % mode,
                   rc_again != 0 and sha256_file(op) == before_sha)

        # ---------------- 牙 5：真实 PowerShell 只读调用一次，符号与实测值一致（不写死正负） ----------------
        out_real = os.path.join(root, "real-ps.json")
        ref_before = ps_reference_tick32()
        p = run_cli(["--out", out_real, "--timeout-s", "10"])
        ref_after = ps_reference_tick32()
        dr = json.load(open(out_real, encoding="utf-8")) if os.path.isfile(out_real) else {}
        v_tool = dr.get("tick32_value")
        ok = (p.returncode == 0 and dr.get("powershell_probe_ok") is True and dr.get("tick32_source") == "powershell"
              and isinstance(v_tool, int) and -2147483648 <= v_tool <= 2147483647)
        if ok:
            # 三次读数按时间先后相差仅毫秒级：v_tool 应在 ref_before..ref_after 之间（模 2^32 处理回绕）
            span = (ref_after - ref_before) % (2 ** 32)
            rel = (v_tool - ref_before) % (2 ** 32)
            between = (span < 60000 and rel <= span)
            ok = (between and dr.get("tick32_sign") == expected_sign(v_tool)
                  and ((dr.get("context_note") != "") == (v_tool < 0)))
            if expected_sign(ref_before) == expected_sign(ref_after):
                ok = ok and (dr.get("tick32_sign") == expected_sign(ref_before))
        record("tooth5_real_powershell_read_only_matches_measured_tickcount",
               ok, "rc=%r ref_before=%r v_tool=%r ref_after=%r" % (p.returncode, ref_before, v_tool, ref_after))

        # ---------------- 附加回归牙（P3 restype 卡）：GetTickCount64 显式 c_ulonglong restype，不被默认 c_int 截断 ----------------
        class _FakeGetTickCount64:
            """模拟 ctypes 函数对象 restype 转换语义：未设 restype 时与 ctypes 默认一致按 c_int 截断。"""

            def __init__(self, raw_u64_ms: int):
                self.raw_u64_ms = raw_u64_ms
                self.restype = None

            def __call__(self) -> int:
                if self.restype is None or self.restype is ctypes.c_int:
                    v = self.raw_u64_ms & 0xFFFFFFFF
                    return v - (1 << 32) if v >= (1 << 31) else v
                if self.restype is ctypes.c_ulonglong:
                    return self.raw_u64_ms & 0xFFFFFFFFFFFFFFFF
                return self.raw_u64_ms

        class _FakeKernel32:
            def __init__(self, raw_u64_ms: int):
                self.GetTickCount64 = _FakeGetTickCount64(raw_u64_ms)

        orig_k32_handle = tool_mod._kernel32_handle
        raw_cases = [
            ("2^31+12345ms_负半周期边界", (1 << 31) + 12345),      # c_int 默认会截成负整数
            ("5_000_000_000ms_约57.87天", 5_000_000_000),           # 超 2^32 ms，c_int 截低 32 位会回绕成较小值
            ("2^63+987654321ms_超2^63", (1 << 63) + 987654321),     # 超 2^63，c_ulonglong 仍为正确正整数
        ]
        restype_results = []
        try:
            for label, raw_ms in raw_cases:
                fake_k32 = _FakeKernel32(raw_ms)
                tool_mod._kernel32_handle = lambda k=fake_k32: k
                days = tool_mod.read_uptime_days_best_effort()
                exp_days = float(raw_ms) / 86400000.0
                tol = max(1e-9, abs(exp_days) * 1e-15)
                ok_case = (isinstance(days, float) and days > 0 and abs(days - exp_days) <= tol
                           and fake_k32.GetTickCount64.restype is ctypes.c_ulonglong)
                # 用同一 mock 同时核对 build_record 的 tick32_sign / context_note 不受超大 uptime_days 影响
                r_neg = tool_mod.build_record(ok=True, value=-404453821, source="selftest_inject")
                r_pos = tool_mod.build_record(ok=True, value=2147483647, source="selftest_inject")
                ok_case = ok_case and (
                    r_neg.get("tick32_sign") == "negative" and r_neg.get("context_note") == tool_mod.CONTEXT_NOTE_NEGATIVE
                    and r_pos.get("tick32_sign") == "positive" and r_pos.get("context_note") == ""
                )
                restype_results.append(ok_case)
                record("restype_regression_%s_positive_exact_days" % label, ok_case,
                       "raw_ms=%r days=%r expected=%r" % (raw_ms, days, exp_days))
        finally:
            tool_mod._kernel32_handle = orig_k32_handle

        # 真实调用 read_uptime_days_best_effort：不依赖本机 uptime 具体值，且断言不污染共享 ctypes.windll.kernel32 的 restype
        shared_restype_before = ctypes.windll.kernel32.GetTickCount64.restype if os.name == "nt" else None
        real_days = tool_mod.read_uptime_days_best_effort()
        shared_restype_after = ctypes.windll.kernel32.GetTickCount64.restype if os.name == "nt" else None
        record("restype_real_call_nonnegative_and_no_shared_handle_pollution",
               (real_days is None or (isinstance(real_days, float) and real_days >= 0))
               and shared_restype_before == shared_restype_after,
               "real_days=%r before=%r after=%r" % (real_days, shared_restype_before, shared_restype_after))

        # ---------------- 牙 6a：非干扰集成测试（带 DB diff 夹具，旁放 vs 不旁放 report 字节 sha 相同且仍 FAIL） ----------------
        ev = DEFAULT_T232_EVIDENCE if os.path.isfile(os.path.join(DEFAULT_T232_EVIDENCE, "report.json")) else None
        rules = DEFAULT_T232_RULES if os.path.isfile(DEFAULT_T232_RULES) else None
        if ev is not None and rules is not None:
            batch = os.path.join(root, "batch")
            for side, short in (("csharp", "o"), ("rust", "r")):
                sd = os.path.join(batch, short)
                os.makedirs(sd)
                for fn in ("frames.ndjson", "run.json"):
                    shutil.copy2(os.path.join(ev, side, fn), os.path.join(sd, fn))
            rep_path = os.path.join(batch, "report.json")
            cmp_cmd = [
                sys.executable, "-I", "-B", COMPARE_RUNS,
                "--oracle", os.path.join(batch, "o"), "--rust", os.path.join(batch, "r"),
                "--db-oracle", os.path.join(ev, "csharp", "db"), "--db-rust", os.path.join(ev, "rust", "db"),
                "--out", rep_path, "--rules", rules,
            ]
            p_c1 = subprocess.run(cmp_cmd, capture_output=True, timeout=120)
            b1 = open(rep_path, "rb").read() if os.path.isfile(rep_path) else b""
            v1 = json.loads(b1.decode("utf-8")).get("verdict") if b1 else None

            # 通过工具 CLI 把 host-clock-context.json 旁放进批次根目录（正是 design §3 指定落点）
            ctx_path = os.path.join(batch, "host-clock-context.json")
            p_ctx = run_cli(["--out", ctx_path, "--tick32", "-404453821"])
            p_c2 = subprocess.run(cmp_cmd, capture_output=True, timeout=120)
            b2 = open(rep_path, "rb").read() if os.path.isfile(rep_path) else b""
            v2 = json.loads(b2.decode("utf-8")).get("verdict") if b2 else None

            ok = (p_c1.returncode != 0 and p_c2.returncode != 0 and p_ctx.returncode == 0
                  and v1 == "FAIL" and v2 == "FAIL" and b1 != b"" and b1 == b2
                  and sha256_bytes(b1) == sha256_bytes(b2))
            record("tooth6_noninterference_beside_context_same_report_bytes_and_FAIL",
                   ok, "sha1=%s sha2=%s v1=%r v2=%r" % (sha256_bytes(b1)[:16], sha256_bytes(b2)[:16], v1, v2))

            # ---------------- 牙 6b：--out 重复已存在拒绝且不覆盖原内容 ----------------
            ctx_sha_before = sha256_file(ctx_path)
            p_dup = run_cli(["--out", ctx_path, "--tick32", "777"])
            ok_dup = p_dup.returncode != 0 and sha256_file(ctx_path) == ctx_sha_before
            # 对已存在 report.json 作为 --out 亦拒绝且不覆盖
            rep_sha_before = sha256_file(rep_path)
            p_dup2 = run_cli(["--out", rep_path, "--tick32", "-5"])
            ok_dup = ok_dup and p_dup2.returncode != 0 and sha256_file(rep_path) == rep_sha_before
            record("tooth6_duplicate_out_existing_rejected_and_content_untouched", ok_dup,
                   "rc1=%r rc2=%r" % (p_dup.returncode, p_dup2.returncode))
        else:
            record("tooth6_noninterference_evidence_available", False, "missing 16 evidence for synthetic diff fixture")

        # ---------------- 附加：父目录不存在时不建目录树 ----------------
        nested = os.path.join(root, "no-such-parent-xyz", "sub", "ctx.json")
        p_nest = run_cli(["--out", nested, "--tick32", "-1"])
        record("out_parent_dir_missing_not_created_rc_nonzero",
               p_nest.returncode != 0 and not os.path.exists(os.path.join(root, "no-such-parent-xyz")))

    # 原件 sha 终检
    hist_ok = all(sha256_file(rp) == sha for rp, sha in hist_05_reports)
    record("historical_05_T261_report_sha_unchanged_if_present", hist_ok)

    failed = [r for r in results if not r[1]]
    total = len(results)
    print("selftest_host_clock_context: %s (%d/%d passed)" % ("OK" if not failed else "FAILED", total - len(failed), total))
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())
