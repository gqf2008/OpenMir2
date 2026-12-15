#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Read-only scan for TEMP/test-root creation call points (write-set inventory).

Usage:
  scan_temp_roots.py [--repo DIR] [--extra-dir DIR ...] [--json]
No writes; prints matching file:line rows.
"""
import argparse
import json
import os
import re
import sys

PATTERN = re.compile(
    r"(TEMP\b|\$env:TEMP|GetTempPath|tempfile\.mkdtemp|mkdtemp|TemporaryDirectory|UserTemp|MIR2_TEST_ROOT_BASE)"
)
FILTER = re.compile(r"(root|mkdtemp|tempfile|TEMP|UserTemp|New-Item|Join-Path|Path\.Combine)", re.I)
EXTS = {".py", ".ps1", ".sh", ".rs", ".cs", ".cmd", ".bat"}
SKIP_DIRS = {".git", "target", "node_modules", ".worktrees", "bin", "obj"}


def scan_dir(base: str):
    rows = []
    for dp, dns, fns in os.walk(base):
        dns[:] = [d for d in dns if d not in SKIP_DIRS]
        for fn in sorted(fns):
            ext = os.path.splitext(fn)[1].lower()
            if ext not in EXTS:
                continue
            p = os.path.join(dp, fn)
            try:
                with open(p, "r", encoding="utf-8", errors="ignore") as f:
                    for i, ln in enumerate(f, 1):
                        if PATTERN.search(ln) and FILTER.search(ln):
                            rows.append({"file": os.path.relpath(p, base).replace(os.sep, "/"), "line": i,
                                         "text": ln.strip()[:200]})
            except OSError:
                pass
    return rows


def main(argv=None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--repo", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
    ap.add_argument("--extra-dir", action="append", default=[])
    ap.add_argument("--json", action="store_true")
    args = ap.parse_args(argv)
    rows = []
    for d in [args.repo] + args.extra_dir:
        if os.path.isdir(d):
            rows.extend(scan_dir(d))
    if args.json:
        print(json.dumps(rows, ensure_ascii=False, indent=1))
    else:
        for r in rows:
            print(f"{r['file']}:{r['line']}: {r['text']}")
        print(f"# total {len(rows)} rows")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
