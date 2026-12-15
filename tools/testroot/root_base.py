#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Single fail-closed test-root base helper (R2 design A/§4).

Usage:
  root_base.py                     # print resolved base (E:/Mir2TestRoots or $MIR2_TEST_ROOT_BASE)
  root_base.py --join SUBDIR       # print normalized base/SUBDIR (refuses TEMP/escape)
  root_base.py --check PATH        # validate PATH is outside TEMP; print resolved path
Exit: 0 ok, 3 refused (TEMP/escape), 2 usage/error.
"""
import argparse
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import testroot_lib as L  # noqa: E402


def main(argv=None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", default=None)
    ap.add_argument("--join", default=None)
    ap.add_argument("--check", default=None)
    args = ap.parse_args(argv)
    try:
        base = L.resolve_root_base(args.base)
    except L.TempRootRefused as e:
        print(f"REFUSED: {e}", file=sys.stderr)
        return 3
    except L.TestRootError as e:
        print(f"ERROR: {e}", file=sys.stderr)
        return 2
    if args.check is not None:
        try:
            L.validate_rel_path(args.check)
            target = base
        except L.TestRootError:
            try:
                target = L.normalize_path(args.check)
            except L.TestRootError as e:
                print(f"ERROR: {e}", file=sys.stderr)
                return 2
            # absolute/relative arbitrary path: validate it is outside TEMP
        resolved, matched, _ = L.temp_root_match(target)
        if matched:
            print(f"REFUSED: {args.check!r} resolves to {resolved!r} inside TEMP root {matched!r}", file=sys.stderr)
            return 3
        print(resolved)
        return 0
    if args.join is not None:
        try:
            L.validate_rel_path(args.join)
        except L.TestRootError as e:
            print(f"REFUSED: invalid relative subpath: {e}", file=sys.stderr)
            return 3
        target = os.path.join(base, *args.join.split("/"))
        resolved, matched, _ = L.temp_root_match(target)
        if matched:
            print(f"REFUSED: joined path resolves inside TEMP root {matched!r}", file=sys.stderr)
            return 3
        print(resolved)
        return 0
    print(base)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
