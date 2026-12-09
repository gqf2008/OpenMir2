#!/usr/bin/env python3
"""工具链身份头 + 漂移 fail-closed 门（卡 `openmir2-rust-toolchain-drift-gate-pin`）。

背景（2026-12-10 00:57 实发）：本机 rustup 把 detached 门禁的 cargo/rustc 从 1.99.0 漂到
默认 stable-gnu（1.98.1），1.98.1 的 clippy 对**已写 `const {}` 初值**的 thread_local 报
`missing_const_for_thread_local` 假阳性 ⇒ 6l 批门禁假红。门禁结论必须能归因到工具链身份。

用法（批树/门禁日志**开头**打一行，rc 恒定 0）：
    python -I -B tools/hygiene/toolchain_identity.py >> gate.log
硬门（版本不符 ⇒ rc=2，并打 `TOOLCHAIN_MISMATCH`）：
    python -I -B tools/hygiene/toolchain_identity.py --require 1.99.0 --require-pin 1.99.0
自检（无栈、离线、确定性）：
    python -I -B tools/hygiene/toolchain_identity.py --selftest

输出格式（单行，字段固定，便于 grep/比对）：
    TOOLCHAIN cargo=<path> [<cargo --version>] rustc=<path> [<rustc --version>] clippy=[<clippy --version>] RUSTUP_TOOLCHAIN=<pin|unset>

本卡取 **scoped allow**（`crates/shared/src/itemnum_trace.rs` / `rng_trace.rs` 两处
thread_local 的 static 上）而非全仓钉 `rust-toolchain.toml`：不让宿主工具链版本锁死仓库；
`--selftest` 的 T5/T6 钉住「allow 存在且初值确为 const」——初值一旦不再是 const，allow 就会
吞掉真 lint，自检必须红。
"""

import argparse
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
ALLOW = "#[allow(clippy::missing_const_for_thread_local)]"
SITES = (
    ("mir2-rs/crates/shared/src/itemnum_trace.rs", "static ZONE: Cell<i32> = const {"),
    ("mir2-rs/crates/shared/src/rng_trace.rs", "static SUPPRESSED: Cell<bool> = const {"),
)


def _which(name):
    path = shutil.which(name)
    return path if path else "?"


def _ver(argv):
    try:
        out = subprocess.run(argv, capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.SubprocessError):
        return "?"
    text = (out.stdout or out.stderr or "").strip().splitlines()
    return text[0] if text and out.returncode == 0 else "?"


def probe():
    cargo = _which("cargo")
    rustc = _which("rustc")
    pin = os.environ.get("RUSTUP_TOOLCHAIN") or "unset"
    return {
        "cargo": cargo, "cargo_ver": _ver([cargo, "--version"]) if cargo != "?" else "?",
        "rustc": rustc, "rustc_ver": _ver([rustc, "--version"]) if rustc != "?" else "?",
        "clippy_ver": _ver([cargo, "clippy", "--version"]) if cargo != "?" else "?",
        "pin": pin,
    }


def format_line(p):
    return ("TOOLCHAIN cargo={cargo} [{cargo_ver}] rustc={rustc} [{rustc_ver}] "
            "clippy=[{clippy_ver}] RUSTUP_TOOLCHAIN={pin}").format(**p)


def version_of(ver_line):
    """`rustc 1.99.0 (b940084d7 2026-09-28)` ⇒ `1.99.0`；解析不了 ⇒ None。"""
    m = re.match(r"^[A-Za-z0-9_-]+ (\S+)", ver_line)
    return m.group(1) if m else None


def check_allow(text, static_sig):
    """allow 存在，且其后紧跟的代码行就是 static_sig 的 const 初值。

    两者缺一都 False：没有 allow ⇒ 1.98.1 漂移假红；初值不再是 `const {` ⇒ allow 会吞掉
    真 lint（fail-closed，宁可让自检红）。
    """
    lines = text.splitlines()
    for i, line in enumerate(lines):
        if line.strip() != ALLOW:
            continue
        for nxt in lines[i + 1:]:
            stripped = nxt.strip()
            if not stripped or stripped.startswith("//"):
                continue
            return stripped.startswith(static_sig)
    return False


def run_selftest():
    failed = 0

    def check(ok, name, detail=""):
        nonlocal failed
        print(("TOOLCHAIN PASS " if ok else "TOOLCHAIN FAIL ") + name + ("" if not detail else f" [{detail}]"))
        if not ok:
            failed += 1

    # T1 真环境头行格式可识别（字段齐全、单行）。
    p = probe()
    line = format_line(p)
    ok = re.match(r"^TOOLCHAIN cargo=\S+ \[.+\] rustc=\S+ \[.+\] clippy=\[.+\] RUSTUP_TOOLCHAIN=\S+$", line)
    check(bool(ok), "T1 header format", line[:120])

    # T2 版本解析：从 rustc --version 行取版本号（漂移对照的判据源）。
    check(version_of("rustc 1.99.0 (b940084d7 2026-09-28)") == "1.99.0",
          "T2 parse rustc version", str(version_of("rustc 1.99.0 (b940084d7 2026-09-28)")))

    # T3 --require 版本不符 ⇒ rc=2 + TOOLCHAIN_MISMATCH（漂移不静默）。
    cur = version_of(p["rustc_ver"])
    rc, out = _run_self(["--require", "0.0.0-drift-selftest"])
    check(rc == 2 and "TOOLCHAIN_MISMATCH" in out and "0.0.0-drift-selftest" in out,
          "T3 mismatch is fail-closed", f"rc={rc}")
    # T4 --require 当前版本 ⇒ rc=0（放行路径可用，避免硬门永远红）。
    if cur:
        rc, out = _run_self(["--require", cur])
        check(rc == 0, "T4 matching version passes", f"rc={rc} want {cur}")
    else:
        check(False, "T4 matching version passes", f"cannot parse rustc ver: {p['rustc_ver']}")

    # T5 --require-pin 指到不存在的 pin ⇒ rc=2（RUSTUP_TOOLCHAIN 未钉/钉错都要可见）。
    rc, out = _run_self(["--require-pin", "9.9.9-nowhere-selftest"])
    check(rc == 2 and "TOOLCHAIN_UNPINNED" in out, "T5 pin gate fail-closed", f"rc={rc}")

    # T6 allow 静态检查：两处存在且紧跟 const 初值。
    for rel, sig in SITES:
        try:
            text = (REPO_ROOT / rel).read_text(encoding="utf-8")
        except OSError as exc:
            check(False, f"T6 {rel}", str(exc))
            continue
        check(check_allow(text, sig), f"T6 {rel} allow+const{{}}", "")

    # T7 变异（负臂）：allow 被删 ⇒ False；初值非 const ⇒ False（allow 不得吞真 lint）。
    sample = "thread_local! {\n    /// doc\n    " + ALLOW + "\n    static X: Cell<i32> = const { Cell::new(1) };\n}\n"
    sig = "static X: Cell<i32> = const {"
    check(check_allow(sample, sig), "T7 positive sample", "")
    check(not check_allow(sample.replace(ALLOW + "\n", ""), sig), "T7 allow removed ⇒ red", "")
    check(not check_allow(sample.replace("const { Cell::new(1) }", "Cell::new(1)"), sig),
          "T7 non-const initializer ⇒ red", "")

    print("TOOLCHAIN SELFTEST " + ("PASS" if failed == 0 else f"FAIL ({failed})"))
    return 0 if failed == 0 else 1


def _run_self(args):
    """跑本工具的另一个进程（自检 T3–T5 用），返回 (rc, 合并输出)。"""
    try:
        out = subprocess.run(
            [sys.executable, "-I", "-B", str(__file__)] + args,
            capture_output=True, text=True, timeout=120)
    except (OSError, subprocess.SubprocessError) as exc:
        return 1, f"<cannot spawn: {exc}>"
    return out.returncode, (out.stdout or "") + (out.stderr or "")


def main(argv):
    ap = argparse.ArgumentParser(add_help=True)
    ap.add_argument("--require", default="", help="硬要求 rustc 版本（如 1.99.0）；不符 ⇒ rc=2")
    ap.add_argument("--require-pin", default="", help="硬要求 RUSTUP_TOOLCHAIN 以该值开头；不符 ⇒ rc=2")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv)

    if args.selftest:
        return run_selftest()

    p = probe()
    print(format_line(p))
    rc = 0
    if args.require:
        got = version_of(p["rustc_ver"]) or "?"
        if got != args.require:
            print(f"TOOLCHAIN_MISMATCH want rustc {args.require} got {got} "
                  f"(cargo=[{p['cargo_ver']}] rustc=[{p['rustc_ver']}] pin={p['pin']})", file=sys.stderr)
            rc = 2
    if args.require_pin:
        if not (p["pin"] != "unset" and p["pin"].startswith(args.require_pin)):
            print(f"TOOLCHAIN_UNPINNED want RUSTUP_TOOLCHAIN={args.require_pin}* got {p['pin']} "
                  f"(rustc=[{p['rustc_ver']}])", file=sys.stderr)
            rc = 2
    return rc


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
