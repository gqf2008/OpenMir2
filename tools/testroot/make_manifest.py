#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Generate a test-root manifest (read-only scan of the root) and optionally publish it.

Usage:
  make_manifest.py --root <M2GameSvr dir> --root-id ID [--source-id conformance]
                   [--status confirmed|unconfirmed] [--store DIR] [--repo-manifests DIR]
                   [--write] [--print]
Without --write: prints manifest text only (root is only read).
With --write: writes <root-id>.manifest.sha256 to both copies and rebuilds
MANIFESTS.sha256 over all manifests listed in the repo manifests dir.
"""
import argparse
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import testroot_lib as L  # noqa: E402


def default_store() -> str:
    return os.environ.get("MIR2_TEST_ROOT_MANIFESTS") or os.path.join(L.DEFAULT_ROOT_BASE, "_manifests")


def default_repo_manifests() -> str:
    return os.path.join(L.repo_root_from_script(__file__), "tools", "testroot", "manifests")


def main(argv=None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", required=True)
    ap.add_argument("--root-id", required=True)
    ap.add_argument("--source-id", default="conformance")
    ap.add_argument("--status", default="confirmed", choices=["confirmed", "unconfirmed"])
    ap.add_argument("--store", default=default_store())
    ap.add_argument("--repo-manifests", default=default_repo_manifests())
    ap.add_argument("--write", action="store_true")
    ap.add_argument("--print", dest="do_print", action="store_true")
    args = ap.parse_args(argv)
    try:
        text = L.build_manifest_text(args.root, args.root_id, source_id=args.source_id, status=args.status)
        L.parse_manifest_text(text)  # self-validate
        if args.write:
            manifests = {}
            repo = L.normalize_path(args.repo_manifests)
            if os.path.isdir(repo):
                for fn in sorted(os.listdir(repo)):
                    if fn.endswith(L.MANIFEST_SUFFIX):
                        rid = fn[: -len(L.MANIFEST_SUFFIX)]
                        if rid == args.root_id:
                            continue
                        with open(os.path.join(repo, fn), "rb") as f:
                            manifests[rid] = f.read().decode("utf-8")
            manifests[args.root_id] = text
            L.write_manifest_set(args.store, repo, manifests)
            print(f"wrote {args.root_id}{L.MANIFEST_SUFFIX} ({len(manifests)} manifests in set)")
        if args.do_print or not args.write:
            sys.stdout.write(text)
    except L.TestRootError as e:
        print(f"MAKE_MANIFEST ERROR: {e}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
