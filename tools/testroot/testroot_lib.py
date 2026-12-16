#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""openmir2-t342 / openmir2-temp-sweep: test-root guard core library.

R2 design (E:/UserFleet/evidence-temp-sweep-20261215/DESIGN-R2.md):
- single fail-closed root-base helper: roots must live outside TEMP;
- manifests stored OUTSIDE protected roots, in two copies (runtime store +
  repo `tools/testroot/manifests`) with a self-describing `MANIFESTS.sha256`;
- conformance source verified against its own manifest before any restore;
- restore: dry-run default, only-add = fill missing + repair mismatched from
  verified source, never deletes extra files, path
  whitelist (manifest relative paths only, refuses traversal/absolute/ADS/
  reparse points), post-apply re-verification;
- per-root manifests: `status unconfirmed` refuses --apply (report only).

This library performs NO delete/remove/unlink/rmtree calls at all.
"""

import ctypes
import hashlib
import json
import os
import re
import stat
import sys
import tempfile
import time

SCHEMA = "testroot-manifest/1"
MANIFEST_SUFFIX = ".manifest.sha256"
INDEX_NAME = "MANIFESTS.sha256"
DEFAULT_ROOT_BASE = "E:/Mir2TestRoots"
DEFAULT_USER_TEMP = "E:/UserTemp"
DEFAULT_CONFORMANCE_SOURCE = "E:/tmp/conformance/rust-root/M2GameSvr"
SCOPE_SUBDIRS = ("Envir", "Map")
FILE_ATTRIBUTE_REPARSE_POINT = 0x400


class TestRootError(Exception):
    """Any fail-closed refusal (manifest/source/path/root policy)."""


class TempRootRefused(TestRootError):
    """A path resolves inside a TEMP root."""


class UnconfirmedRoot(TestRootError):
    """Root manifest is marked unconfirmed; --apply is refused."""


# ---------------------------------------------------------------------------
# Path normalization (Win32-aware; resolves short names / junctions / symlinks)
# ---------------------------------------------------------------------------

if os.name == "nt":
    import ctypes.wintypes as _wt

    _k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    _k32.GetFullPathNameW.argtypes = [_wt.LPCWSTR, _wt.DWORD, _wt.LPWSTR, ctypes.c_void_p]
    _k32.GetFullPathNameW.restype = _wt.DWORD
    _k32.GetLongPathNameW.argtypes = [_wt.LPCWSTR, _wt.LPWSTR, _wt.DWORD]
    _k32.GetLongPathNameW.restype = _wt.DWORD
    _k32.GetTempPathW.argtypes = [_wt.DWORD, _wt.LPWSTR]
    _k32.GetTempPathW.restype = _wt.DWORD
    _k32.CreateFileW.argtypes = [
        _wt.LPCWSTR, _wt.DWORD, _wt.DWORD, ctypes.c_void_p, _wt.DWORD, _wt.DWORD, ctypes.c_void_p,
    ]
    _k32.CreateFileW.restype = _wt.HANDLE
    _k32.GetFinalPathNameByHandleW.argtypes = [_wt.HANDLE, _wt.LPWSTR, _wt.DWORD, _wt.DWORD]
    _k32.GetFinalPathNameByHandleW.restype = _wt.DWORD
    _k32.CloseHandle.argtypes = [_wt.HANDLE]
    _k32.CloseHandle.restype = _wt.BOOL

    _INVALID_HANDLE = ctypes.c_void_p(-1).value
    _FILE_SHARE = 0x1 | 0x2 | 0x4
    _OPEN_EXISTING = 3
    _FILE_FLAG_BACKUP_SEMANTICS = 0x02000000
    _VOLUME_NAME_DOS = 0x0


def _win_full(p: str) -> str:
    buf = ctypes.create_unicode_buffer(32768)
    n = _k32.GetFullPathNameW(p, len(buf), buf, None)
    if n == 0 or n >= len(buf):
        raise TestRootError(f"GetFullPathNameW failed for {p!r}")
    return buf.value


def _win_long(p: str) -> str:
    buf = ctypes.create_unicode_buffer(32768)
    n = _k32.GetLongPathNameW(p, buf, len(buf))
    if n == 0:
        return p
    return buf.value


def _strip_nt_prefix(p: str) -> str:
    if p.startswith("\\\\?\\UNC\\"):
        return "\\\\" + p[8:]
    if p.startswith("\\\\?\\"):
        return p[4:]
    return p


def _win_final_existing(p: str) -> str:
    """Resolve an existing path (follows reparse points) via a handle."""
    h = _k32.CreateFileW(p, 0, _FILE_SHARE, None, _OPEN_EXISTING, _FILE_FLAG_BACKUP_SEMANTICS, None)
    if h in (None, 0, _INVALID_HANDLE):
        return p
    try:
        buf = ctypes.create_unicode_buffer(32768)
        n = _k32.GetFinalPathNameByHandleW(h, buf, len(buf), _VOLUME_NAME_DOS)
        if n == 0 or n >= len(buf):
            return p
        return _strip_nt_prefix(buf.value)
    finally:
        _k32.CloseHandle(h)


def normalize_path(p: str) -> str:
    """Absolute Win32 path (long names, reparse-resolved existing ancestors)."""
    if not p or not isinstance(p, str):
        raise TestRootError(f"empty/invalid path: {p!r}")
    if "\x00" in p:
        raise TestRootError("NUL in path")
    if os.name == "nt":
        full = _win_full(p)
        # strip \\?\ prefix for uniform handling
        full = _strip_nt_prefix(full)
        # find longest existing ancestor and resolve reparse points on it
        cur = full
        suffix = []
        while cur and not os.path.exists(cur):
            parent = os.path.dirname(cur)
            if parent == cur or not parent:
                break
            suffix.append(os.path.basename(cur))
            cur = parent
        if os.path.exists(cur):
            cur = _win_final_existing(cur)
            try:
                cur = _win_long(cur)
            except Exception:
                pass
        for part in reversed(suffix):
            cur = os.path.join(cur, part)
        cur = _win_full(cur)
        cur = _strip_nt_prefix(cur)
        out = os.path.normpath(cur)
        drive, rest = os.path.splitdrive(out)
        if drive:
            out = drive.upper() + rest
        if len(out) > 3 and out.endswith("\\"):
            out = out.rstrip("\\")
        return out
    return os.path.normpath(os.path.realpath(os.path.abspath(p)))


def _key(p: str) -> str:
    return normalize_path(p).replace("/", "\\").rstrip("\\").casefold()


def is_under(path: str, root: str) -> bool:
    p = _key(path)
    r = _key(root)
    return p == r or p.startswith(r + "\\")


def _win_temp_path_from_api() -> str:
    if os.name != "nt":
        return ""
    try:
        buf = ctypes.create_unicode_buffer(32768)
        n = _k32.GetTempPathW(len(buf), buf)
        if n and n < len(buf):
            return buf.value
    except Exception:
        pass
    return ""


def temp_roots():
    """All roots considered TEMP (normalized)."""
    raw = []
    for var in ("TEMP", "TMP"):
        v = os.environ.get(var)
        if v:
            raw.append(v)
    try:
        raw.append(tempfile.gettempdir())
    except Exception:
        pass
    api = _win_temp_path_from_api()
    if api:
        raw.append(api)
    raw.extend([DEFAULT_USER_TEMP, "C:/Windows/Temp"])
    roots = []
    for r in raw:
        try:
            n = normalize_path(r)
        except Exception:
            continue
        if n and n not in roots:
            roots.append(n)
    return roots


def temp_root_match(path: str):
    """Return (resolved_path, matched_temp_root_or_None, raw_under_temp_bool)."""
    resolved = normalize_path(path)
    for r in temp_roots():
        if is_under(resolved, r):
            return resolved, r, True
    # raw lexical check catches non-existing paths whose ancestor string is TEMP
    raw_key = os.path.normpath(os.path.abspath(path)).replace("/", "\\").casefold()
    for r in temp_roots():
        rk = r.replace("/", "\\").rstrip("\\").casefold()
        if raw_key == rk or raw_key.startswith(rk + "\\"):
            return resolved, r, True
    return resolved, None, False


def resolve_root_base(base=None) -> str:
    """Single fail-closed root-base helper.

    Default `E:/Mir2TestRoots`; env `MIR2_TEST_ROOT_BASE` may override.
    Raises TempRootRefused if the resolved base is (or resolves) inside TEMP.
    """
    if base is None:
        base = os.environ.get("MIR2_TEST_ROOT_BASE") or DEFAULT_ROOT_BASE
    if not base or ":" not in base:
        raise TestRootError(f"root base must be an absolute drive path: {base!r}")
    resolved, matched, _ = temp_root_match(base)
    if matched:
        raise TempRootRefused(
            f"test-root base {base!r} resolves to {resolved!r} inside TEMP root {matched!r}; "
            f"refusing (fail-closed)"
        )
    return resolved


def safe_join(root: str, rel: str) -> str:
    """Join manifest relative path under root, rejecting escapes/reparse points."""
    validate_rel_path(rel)
    root_abs = normalize_path(root)
    cur = root_abs
    parts = rel.split("/")
    for i, part in enumerate(parts):
        cur = os.path.join(cur, part)
        if os.path.lexists(cur):
            st = os.lstat(cur)
            if stat.S_ISLNK(st.st_mode) or (
                hasattr(st, "st_file_attributes") and st.st_file_attributes & FILE_ATTRIBUTE_REPARSE_POINT
            ):
                raise TestRootError(f"refusing path with reparse point component: {rel!r}")
    if not is_under(normalize_path(cur), root_abs):
        raise TestRootError(f"path escapes root: {rel!r}")
    return cur


_REL_FORBIDDEN_CHARS = set('<>:"|?*\\')
_RESERVED = {
    "CON", "PRN", "AUX", "NUL",
    *(f"COM{i}" for i in range(1, 10)),
    *(f"LPT{i}" for i in range(1, 10)),
}


def validate_rel_path(rel: str) -> None:
    if not isinstance(rel, str) or not rel:
        raise TestRootError("empty manifest relative path")
    if "\\" in rel or rel.startswith("/") or rel.endswith("/"):
        raise TestRootError(f"invalid relative path (separator/absolute): {rel!r}")
    if any(ord(c) < 0x20 for c in rel):
        raise TestRootError(f"control character in relative path: {rel!r}")
    parts = rel.split("/")
    for part in parts:
        if part in ("", ".", ".."):
            raise TestRootError(f"path traversal segment in {rel!r}")
        if any(ch in _REL_FORBIDDEN_CHARS for ch in part):
            raise TestRootError(f"forbidden character in relative path: {rel!r}")
        if part.rstrip(" .") != part or part.endswith(" "):
            raise TestRootError(f"trailing dot/space in relative path: {rel!r}")
        if part.split(".")[0].upper() in _RESERVED:
            raise TestRootError(f"reserved device name in relative path: {rel!r}")


# ---------------------------------------------------------------------------
# Hashing & manifest text
# ---------------------------------------------------------------------------

def hash_file(path: str):
    h = hashlib.sha256()
    size = 0
    with open(path, "rb") as f:
        while True:
            b = f.read(1 << 20)
            if not b:
                break
            h.update(b)
            size += len(b)
    return h.hexdigest(), size


def _scan_scope_files(root: str):
    """Walk SCOPE_SUBDIRS under root; returns sorted [(rel_posix, abs_path, size, sha)]."""
    root_abs = normalize_path(root)
    if not os.path.isdir(root_abs):
        raise TestRootError(f"root directory missing: {root_abs}")
    out = []
    for sub in SCOPE_SUBDIRS:
        base = os.path.join(root_abs, sub)
        if not os.path.exists(base):
            continue
        if os.path.islink(base) or (
            hasattr(os.lstat(base), "st_file_attributes")
            and os.lstat(base).st_file_attributes & FILE_ATTRIBUTE_REPARSE_POINT
        ):
            raise TestRootError(f"scope subdir is a reparse point: {base}")
        for dp, dns, fns in os.walk(base, followlinks=False):
            for d in list(dns):
                p = os.path.join(dp, d)
                st = os.lstat(p)
                if stat.S_ISLNK(st.st_mode) or (
                    hasattr(st, "st_file_attributes") and st.st_file_attributes & FILE_ATTRIBUTE_REPARSE_POINT
                ):
                    raise TestRootError(f"reparse point inside scope: {p}")
            for fn in fns:
                p = os.path.join(dp, fn)
                st = os.lstat(p)
                if stat.S_ISLNK(st.st_mode) or (
                    hasattr(st, "st_file_attributes") and st.st_file_attributes & FILE_ATTRIBUTE_REPARSE_POINT
                ):
                    raise TestRootError(f"reparse point inside scope: {p}")
                rel = os.path.relpath(p, root_abs).replace(os.sep, "/")
                validate_rel_path(rel)
                sha, size = hash_file(p)
                out.append((rel, sha, size))
    out.sort(key=lambda t: t[0])
    return out


def build_manifest_text(root: str, root_id: str, source_id: str = "conformance",
                        status: str = "confirmed") -> str:
    if status not in ("confirmed", "unconfirmed"):
        raise TestRootError(f"bad status: {status!r}")
    if not re.fullmatch(r"[A-Za-z0-9._-]+", root_id):
        raise TestRootError(f"bad root_id: {root_id!r}")
    if not re.fullmatch(r"[A-Za-z0-9._-]+", source_id):
        raise TestRootError(f"bad source_id: {source_id!r}")
    files = _scan_scope_files(root)
    envir_dir = os.path.join(normalize_path(root), "Envir")
    envir_top = len(os.listdir(envir_dir)) if os.path.isdir(envir_dir) else 0
    envir_files = sum(1 for r, _, _ in files if r.startswith("Envir/"))
    map_files = sum(1 for r, _, _ in files if r.startswith("Map/"))
    lines = [
        f"# {SCHEMA}",
        f"root_id {root_id}",
        f"source_id {source_id}",
        f"status {status}",
        f"expected_envir_top_items {envir_top}",
        f"expected_envir_files {envir_files}",
        f"expected_map_files {map_files}",
    ]
    for rel, sha, size in files:
        lines.append(f"file {sha} {size} {rel}")
    return "\n".join(lines) + "\n"


_META_KEYS = {
    "root_id", "source_id", "status",
    "expected_envir_top_items", "expected_envir_files", "expected_map_files",
}


def parse_manifest_text(text: str) -> dict:
    lines = text.splitlines()
    if not lines or lines[0].strip() != f"# {SCHEMA}":
        raise TestRootError("manifest: bad or missing schema header")
    meta = {}
    files = {}
    for ln in lines[1:]:
        if not ln.strip():
            continue
        if ln.startswith("file "):
            parts = ln.split(" ", 3)
            if len(parts) != 4:
                raise TestRootError(f"manifest: bad file line: {ln!r}")
            _, sha, size_s, rel = parts
            if not re.fullmatch(r"[0-9a-f]{64}", sha):
                raise TestRootError(f"manifest: bad sha: {sha!r}")
            try:
                size = int(size_s)
            except ValueError:
                raise TestRootError(f"manifest: bad size: {size_s!r}")
            validate_rel_path(rel)
            if rel in files:
                raise TestRootError(f"manifest: duplicate path: {rel!r}")
            files[rel] = (sha, size)
        else:
            k, _, v = ln.partition(" ")
            if k not in _META_KEYS:
                raise TestRootError(f"manifest: unknown metadata key {k!r}")
            if k in meta:
                raise TestRootError(f"manifest: duplicate metadata {k!r}")
            meta[k] = v.strip()
    for k in _META_KEYS:
        if k not in meta:
            raise TestRootError(f"manifest: missing metadata {k!r}")
    if meta["status"] not in ("confirmed", "unconfirmed"):
        raise TestRootError(f"manifest: bad status {meta['status']!r}")
    envir_files = sum(1 for r in files if r.startswith("Envir/"))
    map_files = sum(1 for r in files if r.startswith("Map/"))
    if int(meta["expected_envir_files"]) != envir_files:
        raise TestRootError("manifest: expected_envir_files mismatch with entries")
    if int(meta["expected_map_files"]) != map_files:
        raise TestRootError("manifest: expected_map_files mismatch with entries")
    return {
        "schema": SCHEMA,
        "root_id": meta["root_id"],
        "source_id": meta["source_id"],
        "status": meta["status"],
        "expected_envir_top_items": int(meta["expected_envir_top_items"]),
        "expected_envir_files": envir_files,
        "expected_map_files": map_files,
        "files": files,
    }


def manifest_filename(root_id: str) -> str:
    if not re.fullmatch(r"[A-Za-z0-9._-]+", root_id):
        raise TestRootError(f"bad root_id: {root_id!r}")
    return root_id + MANIFEST_SUFFIX


# ---------------------------------------------------------------------------
# Manifest store: two copies + MANIFESTS.sha256
# ---------------------------------------------------------------------------

def _sha256_bytes(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()


def _atomic_write(path: str, data: bytes) -> None:
    os.makedirs(os.path.dirname(path), exist_ok=True)
    tmp = f"{path}.tmp-{os.getpid()}-{time.time_ns()}"
    with open(tmp, "wb") as f:
        f.write(data)
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)


def write_manifest_set(store: str, repo_manifests: str, manifests: dict) -> None:
    """Write manifests + MANIFESTS.sha256 to both copies (generator/test-fixture API)."""
    os.makedirs(store, exist_ok=True)
    os.makedirs(repo_manifests, exist_ok=True)
    for root_id, text in manifests.items():
        fn = manifest_filename(root_id)
        data = text.encode("utf-8")
        _atomic_write(os.path.join(store, fn), data)
        _atomic_write(os.path.join(repo_manifests, fn), data)
    index_lines = []
    for root_id in sorted(manifests):
        fn = manifest_filename(root_id)
        h = _sha256_bytes(manifests[root_id].encode("utf-8"))
        index_lines.append(f"{h}  {fn}")
    index = ("\n".join(index_lines) + "\n").encode("utf-8")
    _atomic_write(os.path.join(store, INDEX_NAME), index)
    _atomic_write(os.path.join(repo_manifests, INDEX_NAME), index)


def load_manifest_store(store: str, repo_manifests: str):
    """Load & verify both manifest copies + MANIFESTS.sha256; returns {root_id: parsed}."""
    store_abs = normalize_path(store)
    repo_abs = normalize_path(repo_manifests)
    idx_paths = [os.path.join(store_abs, INDEX_NAME), os.path.join(repo_abs, INDEX_NAME)]
    idx_raw = []
    for p in idx_paths:
        try:
            with open(p, "rb") as f:
                idx_raw.append(f.read())
        except OSError as e:
            raise TestRootError(f"manifest index missing/unreadable: {p}: {e}")
    if idx_raw[0] != idx_raw[1]:
        raise TestRootError("MANIFESTS.sha256 differs between runtime store and repo copy")
    try:
        idx_lines = idx_raw[0].decode("utf-8").splitlines()
    except UnicodeDecodeError as e:
        raise TestRootError(f"manifest index not utf-8: {e}")
    listed = {}
    for ln in idx_lines:
        if not ln.strip():
            continue
        m = re.fullmatch(r"([0-9a-f]{64})  (\S+)", ln)
        if not m:
            raise TestRootError(f"bad MANIFESTS line: {ln!r}")
        sha, fn = m.group(1), m.group(2)
        if fn in listed:
            raise TestRootError(f"duplicate MANIFESTS entry: {fn}")
        listed[fn] = sha
    # Every manifest file must be listed and listed hashes must match both copies.
    for d in (store_abs, repo_abs):
        if not os.path.isdir(d):
            raise TestRootError(f"manifest dir missing: {d}")
        present = {fn for fn in os.listdir(d) if fn.endswith(MANIFEST_SUFFIX)}
        extra = present - set(listed)
        if extra:
            raise TestRootError(f"unlisted manifest file(s) in {d}: {sorted(extra)}")
        for fn, sha in listed.items():
            p = os.path.join(d, fn)
            if not os.path.isfile(p):
                raise TestRootError(f"listed manifest missing: {p}")
            with open(p, "rb") as f:
                data = f.read()
            if _sha256_bytes(data) != sha:
                raise TestRootError(f"manifest hash mismatch: {p}")
    out = {}
    for fn, sha in listed.items():
        if not fn.endswith(MANIFEST_SUFFIX):
            raise TestRootError(f"bad manifest filename in index: {fn}")
        root_id = fn[: -len(MANIFEST_SUFFIX)]
        with open(os.path.join(store_abs, fn), "rb") as f:
            a = f.read()
        with open(os.path.join(repo_abs, fn), "rb") as f:
            b = f.read()
        if a != b:
            raise TestRootError(f"manifest copies differ: {fn}")
        parsed = parse_manifest_text(a.decode("utf-8"))
        if parsed["root_id"] != root_id:
            raise TestRootError(f"manifest root_id {parsed['root_id']!r} != filename {fn}")
        out[root_id] = parsed
    return out


# ---------------------------------------------------------------------------
# Tree verification / preflight
# ---------------------------------------------------------------------------

def verify_tree(root: str, manifest: dict):
    """Verify manifest entries under root. Returns report dict; never writes."""
    root_abs = normalize_path(root)
    if not os.path.isdir(root_abs):
        raise TestRootError(f"root directory missing: {root_abs}")
    missing, mismatch = [], []
    for rel, (sha, size) in sorted(manifest["files"].items()):
        p = safe_join(root_abs, rel)
        if not os.path.isfile(p):
            missing.append(rel)
            continue
        try:
            got_sha, got_size = hash_file(p)
        except OSError as e:
            mismatch.append(f"{rel} (unreadable: {e})")
            continue
        if got_sha != sha or got_size != size:
            mismatch.append(rel)
    manifest_paths = set(manifest["files"])
    extras = []
    for rel, _sha, _size in _scan_scope_files(root_abs):
        if rel not in manifest_paths:
            extras.append(rel)
    envir_dir = os.path.join(root_abs, "Envir")
    envir_top_now = len(os.listdir(envir_dir)) if os.path.isdir(envir_dir) else 0
    return {
        "root": root_abs,
        "root_id": manifest["root_id"],
        "missing": missing,
        "mismatch": mismatch,
        "extras": extras,
        "envir_top_items_now": envir_top_now,
        "envir_top_items_expected": manifest["expected_envir_top_items"],
        "ok": not missing and not mismatch,
    }


def preflight(root: str, root_id: str, store: str, repo_manifests: str, strict_extras: bool = False):
    manifests = load_manifest_store(store, repo_manifests)
    if root_id not in manifests:
        raise TestRootError(f"manifest not found for root_id={root_id!r}")
    manifest = manifests[root_id]
    report = verify_tree(root, manifest)
    if strict_extras and report["extras"]:
        report["ok"] = False
    report["manifest_status"] = manifest["status"]
    report["source_id"] = manifest["source_id"]
    return report


# ---------------------------------------------------------------------------
# Restore (dry-run default; only-add = fill missing + repair mismatched, never delete extras;
# path whitelist; post-apply re-verify)
# ---------------------------------------------------------------------------

def _verify_source(source_root: str, source_manifest: dict):
    rep = verify_tree(source_root, source_manifest)
    if rep["missing"] or rep["mismatch"] or rep["extras"]:
        raise TestRootError(
            "conformance source failed manifest verification: "
            f"missing={rep['missing'][:5]} mismatch={rep['mismatch'][:5]} extras={rep['extras'][:5]}"
        )
    return rep


def restore(root: str, root_id: str, source_root: str, store: str, repo_manifests: str,
            apply: bool = False, source_manifest_id: str = None):
    """Restore missing/mismatched files from verified source; never deletes.

    Dry-run unless apply=True. Refuses apply when manifest status != confirmed.
    """
    manifests = load_manifest_store(store, repo_manifests)
    if root_id not in manifests:
        raise TestRootError(f"manifest not found for root_id={root_id!r}")
    manifest = manifests[root_id]
    src_id = source_manifest_id or manifest["source_id"]
    if src_id not in manifests:
        raise TestRootError(f"source manifest missing: {src_id!r}")
    source_manifest = manifests[src_id]
    # Path whitelist pre-check for every manifest entry (before any write).
    root_abs = normalize_path(root)
    for rel in manifest["files"]:
        safe_join(root_abs, rel)
    if apply and manifest["status"] != "confirmed":
        raise UnconfirmedRoot(
            f"root_id={root_id!r} manifest status is {manifest['status']!r}; --apply refused (report only)"
        )
    # Source integrity must be verified before touching the target.
    _verify_source(source_root, source_manifest)
    # Source must contain every manifest entry with the same hash/size.
    for rel, (sha, size) in manifest["files"].items():
        if rel not in source_manifest["files"]:
            raise TestRootError(f"root manifest entry not in source manifest: {rel!r}")
        if source_manifest["files"][rel] != (sha, size):
            raise TestRootError(f"root manifest entry hash/size differs from source: {rel!r}")
    target_report = verify_tree(root_abs, manifest)
    to_copy = sorted(target_report["missing"])
    to_overwrite = sorted(target_report["mismatch"])
    report = {
        "root": root_abs,
        "root_id": root_id,
        "apply": bool(apply),
        "dry_run": not apply,
        "missing": to_copy,
        "mismatch": to_overwrite,
        "extras": target_report["extras"],
        "manifest_status": manifest["status"],
        "source": normalize_path(source_root),
    }
    if not apply:
        return report
    # Apply: copy missing + overwrite mismatched only; extra files are never touched.
    for rel in to_copy + to_overwrite:
        src = safe_join(normalize_path(source_root), rel)
        dst = safe_join(root_abs, rel)
        parent = os.path.dirname(dst)
        # create missing parent directories component-wise (safe_join already
        # rejected reparse points on existing components)
        os.makedirs(parent, exist_ok=True)
        # re-check dst path now that parents exist
        dst = safe_join(root_abs, rel)
        with open(src, "rb") as f:
            data = f.read()
        _atomic_write(dst, data)
    post = verify_tree(root_abs, manifest)
    report["post_verify"] = post
    if not post["ok"]:
        raise TestRootError(f"post-apply verification failed: missing={post['missing'][:5]} mismatch={post['mismatch'][:5]}")
    report["ok"] = True
    return report


# ---------------------------------------------------------------------------
# Copy-only migration (never deletes; source root stays untouched)
# ---------------------------------------------------------------------------

def copy_root_only(src_root: str, dst_root: str, manifest: dict, source_manifest: dict = None):
    """Copy scope files from src_root to a NEW dst_root; never deletes/modifies src."""
    src_abs = normalize_path(src_root)
    dst_abs = normalize_path(dst_root)
    if os.path.exists(dst_abs):
        raise TestRootError(f"destination already exists (refusing to touch): {dst_abs}")
    rep = verify_tree(src_abs, manifest)
    if not rep["ok"]:
        raise TestRootError("source root does not match manifest; refusing copy")
    if source_manifest is not None:
        _verify_source(src_abs, source_manifest)
    for rel, (sha, size) in sorted(manifest["files"].items()):
        sp = safe_join(src_abs, rel)
        dp = safe_join(dst_abs, rel)
        os.makedirs(os.path.dirname(dp), exist_ok=True)
        dp = safe_join(dst_abs, rel)
        with open(sp, "rb") as f:
            data = f.read()
        _atomic_write(dp, data)
    post = verify_tree(dst_abs, manifest)
    if not post["ok"]:
        raise TestRootError("copied root failed post-verify")
    return {"src": src_abs, "dst": dst_abs, "files": len(manifest["files"]), "ok": True}


# ---------------------------------------------------------------------------
# Root id / manifest location safety
# ---------------------------------------------------------------------------

def root_id_for(path: str) -> str:
    """Stable root-id = slug + '-' + sha256(normalized absolute path, casefold)[:8]."""
    norm = normalize_path(path).replace("\\", "/").casefold()
    slug_src = norm
    for prefix in (DEFAULT_USER_TEMP.replace("\\", "/").casefold() + "/",):
        if slug_src.startswith(prefix):
            slug_src = slug_src[len(prefix):]
            break
    slug = re.sub(r"[^a-z0-9._-]+", "-", slug_src)
    slug = re.sub(r"-+", "-", slug).strip("-.")
    if len(slug) > 40:
        slug = slug[-40:].strip("-.")
    if not slug:
        slug = "root"
    h = hashlib.sha256(norm.encode("utf-8")).hexdigest()[:8]
    return f"{slug}-{h}"


def assert_manifest_location_safe(manifest_path: str, protected_root: str):
    """Manifests must be outside any protected test root and outside TEMP."""
    mp = normalize_path(manifest_path)
    if is_under(mp, protected_root):
        raise TestRootError(f"manifest path {mp!r} is inside protected root {protected_root!r}")
    resolved, matched, _ = temp_root_match(mp)
    if matched:
        raise TestRootError(f"manifest path {mp!r} resolves inside TEMP root {matched!r}")


def repo_root_from_script(script_file: str) -> str:
    return normalize_path(os.path.join(os.path.dirname(os.path.abspath(script_file)), "..", ".."))
