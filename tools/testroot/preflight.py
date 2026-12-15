#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Fail-closed preflight: verify a test root against its out-of-root manifest.

Usage:
  preflight.py --root <M2GameSvr dir> [--root-id ID] [--store DIR] [--repo-manifests DIR]
               [--strict-extras] [--json]
Exit: 0 clean; 1 missing/mismatch(/extras with --strict-extras); 2 manifest/store/error.
Read-only: never writes to the root.
"""
import argparse
import json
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
    ap.add_argument("--root-id", default=None)
    ap.add_argument("--store", default=default_store())
    ap.add_argument("--repo-manifests", default=default_repo_manifests())
    ap.add_argument("--strict-extras", action="store_true")
    ap.add_argument("--json", action="store_true")
    args = ap.parse_args(argv)
    try:
        root = L.normalize_path(args.root)
        root_id = args.root_id or L.root_id_for(root)
        rep = L.preflight(root, root_id, args.store, args.repo_manifests, strict_extras=args.strict_extras)
        report = {"ok": bool(rep["ok"]), "root": rep["root"], "root_id": rep["root_id"],
                  "manifest_status": rep["manifest_status"], "missing": len(rep["missing"]),
                  "mismatch": len(rep["mismatch"]), "extras": len(rep["extras"]),
                  "missing_sample": rep["missing"][:10], "mismatch_sample": rep["mismatch"][:10]}
    except L.TestRootError as e:
        print(f"PREFLIGHT ERROR: {e}", file=sys.stderr)
        return 2
    if args.json:
        print(json.dumps(report, ensure_ascii=False))
    else:
        print(
            f"PREFLIGHT {'OK' if report['ok'] else 'FAIL'} root_id={report['root_id']} "
            f"status={report['manifest_status']} missing={report['missing']} "
            f"mismatch={report['mismatch']} extras={report['extras']}"
        )
        if report["missing_sample"]:
            print("  missing: " + ", ".join(report["missing_sample"]))
        if report["mismatch_sample"]:
            print("  mismatch: " + ", ".join(report["mismatch_sample"]))
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
