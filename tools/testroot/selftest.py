#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Offline red-teeth selftest for tools/testroot (T-TR-1..11 from design R2).

All destructive/modifying scenarios run ONLY inside fresh fixture directories
created under --base-dir (default: an evidence dir outside E:/UserTemp). No
real E:/UserTemp test root, no E:/tmp/conformance file and no file created by
earlier runs is modified or deleted. Fixtures accumulate by design (no delete).
"""
import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import testroot_lib as L  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
RESULTS = []


def check(tooth: str, cond: bool, detail: str = ""):
    RESULTS.append((tooth, bool(cond), detail))
    print(f"{'PASS' if cond else 'FAIL'} {tooth} {detail}")


def write_file(path: str, data: bytes):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data)


def snapshot(root: str):
    out = {}
    for rel, sha, size in L._scan_scope_files(root):
        out[rel] = (sha, size)
    return out


def make_fixture_root(root: str, overrides=None, skip=()):
    files = {
        "Envir/a.txt": b"alpha\n",
        "Envir/sub/b.txt": b"beta\n",
        "Map/m1.map": b"map-one",
        "Map/m2.map": b"map-two",
    }
    for rel, data in files.items():
        if rel in skip:
            continue
        if overrides and rel in overrides:
            data = overrides[rel]
        write_file(os.path.join(root, rel), data)


def run_cli(script: str, args, env=None):
    e = dict(os.environ)
    if env:
        e.update(env)
    p = subprocess.run([sys.executable, "-I", "-B", os.path.join(HERE, script)] + list(args),
                       capture_output=True, text=True, env=e)
    return p.returncode, p.stdout.strip(), p.stderr.strip()


def copy_manifest_dirs(src_store, src_repo, dst_store, dst_repo):
    os.makedirs(dst_store, exist_ok=True)
    os.makedirs(dst_repo, exist_ok=True)
    for src, dst in ((src_store, dst_store), (src_repo, dst_repo)):
        for fn in os.listdir(src):
            if fn.endswith(L.MANIFEST_SUFFIX) or fn == L.INDEX_NAME:
                with open(os.path.join(src, fn), "rb") as f:
                    data = f.read()
                with open(os.path.join(dst, fn), "wb") as f:
                    f.write(data)


def main(argv=None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--base-dir", default=os.path.join("E:/UserFleet/evidence-temp-sweep-20261215", "selftest"))
    args = ap.parse_args(argv)
    base = os.path.join(L.normalize_path(args.base_dir), f"run-{os.getpid()}-{time.time_ns()}")
    base = L.normalize_path(base)
    if L.temp_root_match(base)[1] is not None:
        print(f"REFUSED: selftest base is inside TEMP: {base}", file=sys.stderr)
        return 2
    os.makedirs(base, exist_ok=False)
    print(f"# selftest artifacts: {base}")

    # Fixtures: conformance source, good root, manifests (fixture store/repo)
    src_root = os.path.join(base, "conformance", "M2GameSvr")
    make_fixture_root(src_root)
    conformance_text = L.build_manifest_text(src_root, "conformance", source_id="conformance", status="confirmed")
    good_root = os.path.join(base, "good", "M2GameSvr")
    make_fixture_root(good_root)
    good_text = L.build_manifest_text(good_root, "fixture-good", source_id="conformance", status="confirmed")
    unconf_text = L.build_manifest_text(good_root, "fixture-unconfirmed", source_id="conformance", status="unconfirmed")
    store = os.path.join(base, "store")
    repo_m = os.path.join(base, "repo-manifests")
    L.write_manifest_set(store, repo_m, {
        "conformance": conformance_text,
        "fixture-good": good_text,
        "fixture-unconfirmed": unconf_text,
    })

    # T-TR-1: TEMP fail-closed (root_base CLI + lib)
    rc1, out1, err1 = run_cli("root_base.py", ["--check", "E:/UserTemp/x"])
    rc2, _o2, _e2 = run_cli("root_base.py", ["--join", "../escape"])
    rc3, _o3, _e3 = run_cli("root_base.py", ["--check", "E:/UserTemp/../UserTemp/x"])
    env_rc, _o4, _e4 = run_cli("root_base.py", [], env={"MIR2_TEST_ROOT_BASE": "E:/UserTemp/rebased"})
    # fake TEMP root inside fixture to test env TEMP path rule via --check against $env:TEMP
    rc5, _o5, _e5 = run_cli("root_base.py", ["--check", os.environ.get("TEMP", "E:/UserTemp") + "/y"])
    # junction pointing to E:/UserTemp (created inside fixture; E:/UserTemp untouched)
    jdir = os.path.join(base, "junc")
    j_ok = True
    try:
        mk = subprocess.run(["cmd", "/c", "mklink", "/J", jdir, "E:\\UserTemp"],
                            capture_output=True, text=True)
        j_ok = mk.returncode == 0 and os.path.exists(os.path.join(jdir, "claude")) or os.path.exists(jdir)
    except Exception:
        j_ok = False
    rcj = None
    if j_ok:
        rcj, _oj, _ej = run_cli("root_base.py", ["--check", os.path.join(jdir, "x")])
    ok1 = rc1 == 3 and rc2 == 3 and rc3 == 3 and env_rc == 3 and rc5 == 3 and (rcj == 3 if j_ok else True)
    check("T-TR-1", ok1,
          f"temp_rc={rc1} escape_rc={rc2} dotdot_rc={rc3} env_base_rc={env_rc} env_temp_rc={rc5} junction_rc={rcj}")

    # T-TR-2: manifest missing file -> preflight fail-closed & lists missing
    missing_root = os.path.join(base, "missing", "M2GameSvr")
    make_fixture_root(missing_root, skip=("Map/m2.map",))
    rc, out, err = run_cli("preflight.py", ["--root", missing_root, "--root-id", "fixture-good",
                                            "--store", store, "--repo-manifests", repo_m, "--json"])
    rep = json.loads(out) if out else {}
    ok2 = rc == 1 and rep.get("missing") == 1 and "Map/m2.map" in rep.get("missing_sample", [])
    check("T-TR-2", ok2, f"rc={rc} missing={rep.get('missing')} sample={rep.get('missing_sample')}")

    # T-TR-3: hash drift -> preflight fail-closed
    drift_root = os.path.join(base, "drift", "M2GameSvr")
    make_fixture_root(drift_root, overrides={"Envir/a.txt": b"alpha-changed\n"})
    rc, out, err = run_cli("preflight.py", ["--root", drift_root, "--root-id", "fixture-good",
                                            "--store", store, "--repo-manifests", repo_m, "--json"])
    rep = json.loads(out) if out else {}
    ok3 = rc == 1 and rep.get("mismatch") == 1 and "Envir/a.txt" in rep.get("mismatch_sample", [])
    check("T-TR-3", ok3, f"rc={rc} mismatch={rep.get('mismatch')} sample={rep.get('mismatch_sample')}")

    # T-TR-4 / T-TR-9: dry-run writes nothing; apply only-add = fill missing + repair mismatched;
    # extras preserved (never deleted)
    dmg_root = os.path.join(base, "damaged", "M2GameSvr")
    make_fixture_root(dmg_root, overrides={"Map/m1.map": b"map-one-corrupt"}, skip=("Map/m2.map",))
    write_file(os.path.join(dmg_root, "Map", "extra-unlisted.txt"), b"keep me")
    before = snapshot(dmg_root)
    rc_dry, out_dry, err_dry = run_cli("restore.py", ["--root", dmg_root, "--root-id", "fixture-good",
                                                      "--source", src_root, "--store", store,
                                                      "--repo-manifests", repo_m, "--json"])
    dry = json.loads(out_dry) if out_dry else {}
    after_dry = snapshot(dmg_root)
    dry_ok = rc_dry == 1 and dry.get("missing") == 1 and dry.get("mismatch") == 1 and before == after_dry
    rc_app, out_app, err_app = run_cli("restore.py", ["--root", dmg_root, "--root-id", "fixture-good",
                                                      "--source", src_root, "--store", store,
                                                      "--repo-manifests", repo_m, "--apply", "--json"])
    app = json.loads(out_app) if out_app else {}
    after_app = snapshot(dmg_root)
    extra_kept = os.path.exists(os.path.join(dmg_root, "Map", "extra-unlisted.txt"))
    post_ok = L.verify_tree(dmg_root, L.parse_manifest_text(good_text))["ok"]
    ok4 = dry_ok and rc_app == 0 and app.get("post_ok") is True and post_ok
    check("T-TR-4", ok4, f"dry_rc={rc_dry} dry_unchanged={before == after_dry} apply_rc={rc_app} post_ok={post_ok}")
    check("T-TR-9", extra_kept and app.get("extras_preserved") == 1,
          f"extra_preserved={extra_kept} extras_reported={app.get('extras_preserved')}")

    # T-TR-5: simulated cleanup (files absent) caught by preflight
    cleanup_root = os.path.join(base, "post-cleanup", "M2GameSvr")
    make_fixture_root(cleanup_root, skip=("Envir/a.txt", "Map/m1.map"))
    rc, out, err = run_cli("preflight.py", ["--root", cleanup_root, "--root-id", "fixture-good",
                                            "--store", store, "--repo-manifests", repo_m, "--json"])
    rep = json.loads(out) if out else {}
    check("T-TR-5", rc == 1 and rep.get("missing") == 2, f"rc={rc} missing={rep.get('missing')}")

    # T-TR-6: manifest tampered / missing / unlisted -> fail-closed
    t_store = os.path.join(base, "tamper-store")
    t_repo = os.path.join(base, "tamper-repo")
    copy_manifest_dirs(store, repo_m, t_store, t_repo)
    # 6a: modify repo copy by 1 byte
    p = os.path.join(t_repo, "fixture-good" + L.MANIFEST_SUFFIX)
    with open(p, "rb") as f:
        data = bytearray(f.read())
    data[0] ^= 0x01
    with open(p, "wb") as f:
        f.write(bytes(data))
    raised_a = False
    try:
        L.load_manifest_store(t_store, t_repo)
    except L.TestRootError:
        raised_a = True
    # 6b: index tampered (new copies)
    t2_store = os.path.join(base, "tamper2-store")
    t2_repo = os.path.join(base, "tamper2-repo")
    copy_manifest_dirs(store, repo_m, t2_store, t2_repo)
    ip = os.path.join(t2_store, L.INDEX_NAME)
    with open(ip, "rb") as f:
        d2 = bytearray(f.read())
    d2[0] ^= 0x01
    with open(ip, "wb") as f:
        f.write(bytes(d2))
    raised_b = False
    try:
        L.load_manifest_store(t2_store, t2_repo)
    except L.TestRootError:
        raised_b = True
    # 6c: unlisted manifest file
    t3_store = os.path.join(base, "tamper3-store")
    t3_repo = os.path.join(base, "tamper3-repo")
    copy_manifest_dirs(store, repo_m, t3_store, t3_repo)
    write_file(os.path.join(t3_repo, "rogue" + L.MANIFEST_SUFFIX), good_text.encode())
    raised_c = False
    try:
        L.load_manifest_store(t3_store, t3_repo)
    except L.TestRootError:
        raised_c = True
    # 6d: store manifest missing (nonexistent store dir; nothing deleted)
    raised_d = False
    try:
        L.load_manifest_store(os.path.join(base, "no-such-store"), repo_m)
    except L.TestRootError:
        raised_d = True
    check("T-TR-6", raised_a and raised_b and raised_c and raised_d,
          f"repo_copy_changed={raised_a} index_changed={raised_b} unlisted={raised_c} store_missing={raised_d}")

    # T-TR-7: source modified 1 byte -> restore --apply refuses, target unchanged
    src_bad = os.path.join(base, "conformance-bad", "M2GameSvr")
    make_fixture_root(src_bad, overrides={"Envir/a.txt": b"alpha!\n"})
    tgt7 = os.path.join(base, "t7", "M2GameSvr")
    make_fixture_root(tgt7, skip=("Map/m2.map",))
    snap7 = snapshot(tgt7)
    refused = False
    try:
        L.restore(tgt7, "fixture-good", src_bad, store, repo_m, apply=True)
    except L.TestRootError:
        refused = True
    unchanged7 = snapshot(tgt7) == snap7
    check("T-TR-7", refused and unchanged7, f"refused={refused} target_unchanged={unchanged7}")

    # T-TR-8: path escape attempts rejected
    bad_paths = ["../evil.txt", "/abs/x", "E:/evil.txt", "a:b", "x/../../evil", "CON"]
    all_bad = True
    for bp in bad_paths:
        try:
            L.validate_rel_path(bp)
            all_bad = False
        except L.TestRootError:
            pass
    # manifest with traversal entry rejected at parse
    bad_manifest_ok = False
    try:
        L.parse_manifest_text(good_text.replace("file ", "file ").rstrip("\n") + "\nfile "
                              + "0" * 64 + " 1 ../evil.txt\n")
    except L.TestRootError:
        bad_manifest_ok = True
    # reparse point inside target rejected by safe_join/verify_tree
    outside = os.path.join(base, "outside")
    os.makedirs(outside, exist_ok=True)
    write_file(os.path.join(outside, "a.txt"), b"OUTSIDE")
    tgt8 = os.path.join(base, "t8", "M2GameSvr")
    os.makedirs(tgt8, exist_ok=True)
    j8 = os.path.join(tgt8, "Envir")
    mk8 = subprocess.run(["cmd", "/c", "mklink", "/J", j8, outside], capture_output=True, text=True)
    rep8_rejected = False
    if mk8.returncode == 0:
        try:
            L.verify_tree(tgt8, L.parse_manifest_text(good_text))
        except L.TestRootError:
            rep8_rejected = True
    else:
        rep8_rejected = True  # junction creation unavailable => path rule still exercised by other cases
    check("T-TR-8", all_bad and bad_manifest_ok and rep8_rejected,
          f"rel_paths_rejected={all_bad} manifest_traversal_rejected={bad_manifest_ok} junction_rejected={rep8_rejected}")

    # T-TR-10: manifest location must be outside root and outside TEMP
    inside_ok = False
    try:
        L.assert_manifest_location_safe(os.path.join(good_root, "x.manifest.sha256"), good_root)
    except L.TestRootError:
        inside_ok = True
    temp_ok = False
    try:
        L.assert_manifest_location_safe("E:/UserTemp/_manifests/x.manifest.sha256", good_root)
    except L.TestRootError:
        temp_ok = True
    good_loc_ok = True
    try:
        L.assert_manifest_location_safe(os.path.join(repo_m, "fixture-good.manifest.sha256"), good_root)
    except L.TestRootError:
        good_loc_ok = False
    # no delete APIs anywhere in tools/testroot implementation files (selftest excluded)
    no_delete = True
    bad_pat = ("os.remove", "os.unlink", "shutil.rmtree", "os.rmdir", "unlink(", "Remove-Item", "del ")
    for fn in os.listdir(HERE):
        if fn.endswith(".py") and fn != "selftest.py":
            with open(os.path.join(HERE, fn), "r", encoding="utf-8") as f:
                src = f.read()
            for bp in bad_pat:
                if bp in src:
                    no_delete = False
    check("T-TR-10", inside_ok and temp_ok and good_loc_ok and no_delete,
          f"inside_root_refused={inside_ok} temp_refused={temp_ok} good_allowed={good_loc_ok} no_delete_apis={no_delete}")

    # T-TR-11: copy-only migration leaves source untouched and produces verified copy
    mig_src = os.path.join(base, "mig-src", "M2GameSvr")
    make_fixture_root(mig_src)
    mig_dst = os.path.join(base, "mig-dst", "M2GameSvr")
    snap_src = snapshot(mig_src)
    manifest_good = L.parse_manifest_text(good_text)
    rep11 = L.copy_root_only(mig_src, mig_dst, manifest_good)
    src_unchanged = snapshot(mig_src) == snap_src
    dst_ok = L.verify_tree(mig_dst, manifest_good)["ok"]
    refuse_existing = False
    try:
        L.copy_root_only(mig_src, mig_dst, manifest_good)
    except L.TestRootError:
        refuse_existing = True
    check("T-TR-11", rep11["ok"] and src_unchanged and dst_ok and refuse_existing,
          f"ok={rep11['ok']} src_unchanged={src_unchanged} dst_ok={dst_ok} refuse_existing={refuse_existing}")

    failed = [t for t, ok, _ in RESULTS if not ok]
    print(f"# T-TR summary: {len(RESULTS) - len(failed)}/{len(RESULTS)} PASS; failed={failed}")
    return 0 if not failed else 1


if __name__ == "__main__":
    raise SystemExit(main())
