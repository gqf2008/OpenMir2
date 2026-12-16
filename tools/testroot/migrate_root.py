#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Copy-only migration helper for test roots (never deletes/moves; source stays intact).
TS-1: design R2 "复制/移动" wording is clarified as copy-only — old root is preserved read-only.

Usage:
  migrate_root.py --src <M2GameSvr dir> --dst <new empty M2GameSvr dir>
                   [--root-id SRC_ID] [--store DIR] [--repo-manifests DIR]
Refuses to touch an existing destination. Real old-root migration is executed
only under separate Owner authorization; this tool performs no deletion.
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
    ap.add_argument("--src", required=True)
    ap.add_argument("--dst", required=True)
    ap.add_argument("--root-id", default=None)
    ap.add_argument("--store", default=default_store())
    ap.add_argument("--repo-manifests", default=default_repo_manifests())
    args = ap.parse_args(argv)
    try:
        src = L.normalize_path(args.src)
        dst = L.normalize_path(args.dst)
        # Fail-closed: destination must also be outside TEMP (migration target).
        dst_res, matched, _ = L.temp_root_match(dst)
        if matched:
            raise L.TempRootRefused(f"destination {dst!r} is inside TEMP root {matched!r}")
        rid = args.root_id or L.root_id_for(src)
        manifests = L.load_manifest_store(args.store, args.repo_manifests)
        if rid not in manifests:
            raise L.TestRootError(f"manifest not found for root_id={rid!r}")
        manifest = manifests[rid]
        src_manifest = manifests.get(manifest["source_id"])
        rep = L.copy_root_only(src, dst, manifest, source_manifest=src_manifest)
        print(f"MIGRATED copy-only src={rep['src']} dst={rep['dst']} files={rep['files']} ok={rep['ok']}")
    except L.TestRootError as e:
        print(f"MIGRATE ERROR: {e}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
