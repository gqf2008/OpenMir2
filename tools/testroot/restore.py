#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Restore missing/mismatched files of a test root from a verified conformance source.

Usage:
  restore.py --root <M2GameSvr dir> [--root-id ID] [--source <conformance M2GameSvr dir>]
             [--source-manifest-id conformance] [--apply]
             [--store DIR] [--repo-manifests DIR] [--json]
Default = DRY-RUN (prints plan, writes nothing). --apply:
  - verifies manifest store (both copies + MANIFESTS.sha256) first;
  - verifies source against source manifest (1-byte change => fails closed);
  - refuses if root manifest status != confirmed;
  - only copies missing files and repairs mismatched files; NEVER deletes extra files;
  - re-verifies the whole tree after apply.
Exit: 0 success; 1 target verify failed (dry-run would restore); 2 error; 3 unconfirmed apply refused.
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
    ap.add_argument("--source", default=os.environ.get("MIR2_CONFORMANCE_SOURCE") or L.DEFAULT_CONFORMANCE_SOURCE)
    ap.add_argument("--source-manifest-id", default=None)
    ap.add_argument("--apply", action="store_true")
    ap.add_argument("--store", default=default_store())
    ap.add_argument("--repo-manifests", default=default_repo_manifests())
    ap.add_argument("--json", action="store_true")
    args = ap.parse_args(argv)
    try:
        root = L.normalize_path(args.root)
        root_id = args.root_id or L.root_id_for(root)
        rep = L.restore(root, root_id, args.source, args.store, args.repo_manifests,
                        apply=args.apply, source_manifest_id=args.source_manifest_id)
    except L.UnconfirmedRoot as e:
        print(f"RESTORE REFUSED: {e}", file=sys.stderr)
        return 3
    except L.TestRootError as e:
        print(f"RESTORE ERROR: {e}", file=sys.stderr)
        return 2
    out = {
        "root_id": rep["root_id"],
        "dry_run": rep["dry_run"],
        "missing": len(rep["missing"]),
        "mismatch": len(rep["mismatch"]),
        "extras_preserved": len(rep["extras"]),
        "missing_sample": rep["missing"][:10],
        "mismatch_sample": rep["mismatch"][:10],
        "extras_sample": rep["extras"][:10],
        "manifest_status": rep["manifest_status"],
        "post_ok": rep.get("ok"),
    }
    if args.json:
        print(json.dumps(out, ensure_ascii=False))
    else:
        action = "APPLIED" if args.apply else "DRY-RUN"
        print(f"RESTORE {action} root_id={out['root_id']} status={out['manifest_status']} "
              f"missing={out['missing']} mismatch={out['mismatch']} extras_preserved={out['extras_preserved']}")
        if args.apply:
            print(f"  post_verify_ok={out['post_ok']}")
    if args.apply:
        return 0
    return 0 if (out["missing"] == 0 and out["mismatch"] == 0) else 1


if __name__ == "__main__":
    raise SystemExit(main())
