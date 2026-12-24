#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""T-232 落点几何与帧/库坐标差闭集离线判据工具（design v3 `eb06b506` 实现规格）。

只证明「两侧落点几何不变量与帧/库坐标差闭集一致」，**不能证明两栈消费 RNG 的抽数次数/轮数相等**。
绝不修改任何输入文件，也绝不改写历史 `report.json` 的 FAIL。

退出码：
  0 = INVARIANT_PASS（landing_invariant_ok=True）
  1 = INVARIANT_FAIL（landing_invariant_ok=False）
  3 = INVARIANT_UNDECIDABLE（landing_invariant_ok=False：HomeMap 回退，或 frame_index 无法唯一定位）
  2 = 参数/输入/防覆盖保护错误（不写 --out；--out 已存在或与输入 realpath/samefile 冲突时绝不动原文件）

`--map-walk` JSON 支持两种格式（都带 width/height，可选 `"home": [hx, hy]` 给 HomeMap 目标坐标）：
  * 显式点集：`{"width": W, "height": H, "walkable": [[x, y], ...], "home": [hx, hy]}`（可选）
  * 行区间压缩：`{"width": W, "height": H, "rows": {"y": [[x0, x1], ...]}, "home": [hx, hy]}`
    （x0/x1 闭区间；区间表示适合真实 map0 全图，避免几十万点列表。）
"""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tempfile
from typing import Any, Dict, List, Optional, Set, Tuple

FORMAT = "t232-landing-invariant/1"
SCOPE_DISCLAIMER = (
    "本结果仅核落点可达几何与坐标差闭集，不证明两侧抽数次数或循环轮数相等；不修改原 report.json 的 FAIL。"
)
RULING_COMMIT = "7106ed82a3d3ec35f0c9689d3cea001a6a45ccba"
HOMEMAP_UNDECIDABLE_REASON = "homemap_fallback_requires_manual_review"
EXPECTED_DIFFS_LEN = 6
# shift_enter_position 每轮 dx = random_below(6) 后 x - 3 + dx ⇒ {-3..2}（mapwire.rs:373-376）
OFFSETS: List[Tuple[int, int]] = [(dx, dy) for dx in range(-3, 3) for dy in range(-3, 3)]

HERE = os.path.dirname(os.path.abspath(__file__))
REPO_ROOT = os.path.dirname(os.path.dirname(HERE))
COMPARE_RUNS_PY = os.path.join(HERE, "compare_runs.py")
DBSNAP_PAIR_PY = os.path.join(os.path.dirname(os.path.dirname(HERE)), "tools", "db-parity", "dbsnap_pair.py")

RC_PASS = 0
RC_FAIL = 1
RC_INPUT = 2
RC_UNDECIDABLE = 3


class InputProblem(Exception):
    """输入文件缺失/损坏/格式非法 ⇒ 退出码 2（不产 --out）。"""


def _sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def _read_json(path: str) -> Any:
    try:
        with open(path, "r", encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError) as e:
        raise InputProblem("无法读取 JSON %s: %s" % (path, e))


def _load_dbsnap_pair():
    spec = importlib.util.spec_from_file_location("t232_dbsnap_pair", DBSNAP_PAIR_PY)
    if spec is None or spec.loader is None:
        raise InputProblem("无法加载 dbsnap_pair: %s" % DBSNAP_PAIR_PY)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class DbSnapshotView:
    """只读访问一份 dbsnap 快照（目录 / db_snapshot.json 指针 / manifest json）。"""

    def __init__(self, path: str, dp, label: str):
        self.input_path = os.path.abspath(path)
        self.dp = dp
        self.label = label
        self.extra_files: List[str] = []  # 纳入 sha 只读校验的额外文件（manifest / tsv）
        self.manifest: Dict[str, Any] = {}
        self.base_dir = ""
        if os.path.isdir(self.input_path):
            self.base_dir = os.path.abspath(self.input_path)
            mpath = os.path.join(self.base_dir, "manifest.json")
            self.manifest = _read_json(mpath)
            self.manifest_path = mpath
        else:
            if not os.path.isfile(self.input_path):
                raise InputProblem("%s 不存在: %s" % (label, self.input_path))
            data = _read_json(self.input_path)
            if not isinstance(data, dict):
                raise InputProblem("%s 顶层不是对象" % label)
            self.manifest_path = self.input_path
            if "snapshot_dir" in data:
                target = data["snapshot_dir"]
                if not isinstance(target, str) or not target:
                    raise InputProblem("%s snapshot_dir 非法" % label)
                base = self.input_path if os.path.isabs(target) else os.path.normpath(
                    os.path.join(os.path.dirname(self.input_path), target)
                )
                self.base_dir = os.path.abspath(base)
                self.manifest_path = os.path.join(self.base_dir, "manifest.json")
                self.manifest = _read_json(self.manifest_path)
                self.extra_files.append(self.input_path)
            elif isinstance(data.get("tables"), list):
                self.base_dir = os.path.dirname(os.path.abspath(self.input_path))
                self.manifest = data
            else:
                raise InputProblem("%s 既非目录也不含 snapshot_dir/tables: %s" % (label, self.input_path))
        if not isinstance(self.manifest.get("tables"), list):
            raise InputProblem("%s manifest 缺 tables" % label)
        self.extra_files.append(os.path.abspath(self.manifest_path))
        tables = [t for t in self.manifest["tables"]
                  if isinstance(t, dict) and dp.canonical_table_name(str(t.get("table", ""))) == "mir2_db.characters"]
        if len(tables) != 1:
            raise InputProblem("%s 快照中 mir2_db.characters 表条目数=%d（须恰 1）" % (label, len(tables)))
        entry = tables[0]
        raw_fq = str(entry["table"])
        cols = [(c.get("name") if isinstance(c, dict) else c) for c in (entry.get("columns") or [])]
        if not cols:
            cols = list(dp.TABLE_SPECS["mir2_db.characters"]["columns"])
        fname = entry.get("file") or (raw_fq + ".tsv")
        tsv = fname if os.path.isabs(fname) else os.path.join(self.base_dir, fname)
        tsv = os.path.abspath(tsv)
        if not os.path.isfile(tsv):
            raise InputProblem("%s characters tsv 不存在: %s" % (label, tsv))
        self.entry = {"file": tsv}
        self.columns = list(cols)
        self.tsv_path = tsv
        self.extra_files.append(tsv)

    def read_rows(self):
        rows, errors = self.dp.read_rows(self.entry, self.columns)
        return rows, errors

    def files_for_sha(self) -> List[str]:
        return sorted({p for p in [self.input_path] + self.extra_files if os.path.isfile(p)})


def load_protocol_frames(path: str) -> List[Dict[str, Any]]:
    """读 frames.ndjson 的协议帧序列。

    `report.diffs[*].frame_index` 的口径 = `compare_runs.load_stream` 赋给 `fr["index"]` 的序号
    （`compare_runs.py:846`：`fr = {"index": len(frames), ...}`），即**按文件行序剔除 `ident` 为
    None 的控制帧后，0-based 协议帧下标**。本函数用同一过滤口径并同时保留文件行号 `line` 交叉验证。
    """
    if not os.path.isfile(path):
        raise InputProblem("frames.ndjson 不存在: %s" % path)
    out: List[Dict[str, Any]] = []
    with open(path, "r", encoding="utf-8") as f:
        for lineno, line in enumerate(f, 1):
            line = line.strip()
            if not line:
                continue
            try:
                rec = json.loads(line)
            except ValueError as e:
                raise InputProblem("frames.ndjson 第 %d 行非法 JSON: %s" % (lineno, e))
            if not isinstance(rec, dict):
                raise InputProblem("frames.ndjson 第 %d 行不是对象" % lineno)
            if rec.get("ident") is None:
                continue
            out.append({
                "index": len(out),
                "line": lineno,
                "ident": rec.get("ident"),
                "param": rec.get("param"),
                "tag": rec.get("tag"),
                "series": rec.get("series"),
                "recog": rec.get("recog"),
                "conn": rec.get("conn"),
            })
    return out


class WalkTable:
    def __init__(self, data: Dict[str, Any]):
        if not isinstance(data, dict):
            raise InputProblem("--map-walk JSON 顶层必须是对象")
        w, h = data.get("width"), data.get("height")
        if not (isinstance(w, int) and not isinstance(w, bool) and w > 0
                and isinstance(h, int) and not isinstance(h, bool) and h > 0):
            raise InputProblem("--map-walk width/height 必须是正整数")
        self.width, self.height = w, h
        self._pts: Optional[Set[Tuple[int, int]]] = None
        self._rows: Optional[Dict[int, List[Tuple[int, int]]]] = None
        if isinstance(data.get("walkable"), list):
            pts = set()
            for item in data["walkable"]:
                if not (isinstance(item, list) and len(item) == 2
                        and all(isinstance(v, int) and not isinstance(v, bool) for v in item)):
                    raise InputProblem("map-walk walkable 元素必须是 [x, y] 整数对")
                x, y = item
                if not (0 <= x < w and 0 <= y < h):
                    raise InputProblem("map-walk walkable 点越界: %r" % (item,))
                pts.add((x, y))
            self._pts = pts
        elif isinstance(data.get("rows"), dict):
            rows: Dict[int, List[Tuple[int, int]]] = {}
            for k, intervals in data["rows"].items():
                try:
                    y = int(k)
                except (TypeError, ValueError):
                    raise InputProblem("map-walk rows 键非整数 y: %r" % (k,))
                if not (isinstance(intervals, list)):
                    raise InputProblem("map-walk rows[%s] 必须是区间数组" % k)
                lst: List[Tuple[int, int]] = []
                for iv in intervals:
                    if not (isinstance(iv, list) and len(iv) == 2
                            and all(isinstance(v, int) and not isinstance(v, bool) for v in iv)):
                        raise InputProblem("map-walk 区间必须是 [x0, x1]")
                    x0, x1 = iv
                    if x0 > x1 or x0 < 0 or x1 >= w or y < 0 or y >= h:
                        raise InputProblem("map-walk 区间越界或颠倒: y=%d iv=%r" % (y, iv))
                    lst.append((x0, x1))
                if lst:
                    rows[y] = sorted(lst)
            self._rows = rows
        else:
            raise InputProblem("--map-walk 缺 walkable 数组或 rows 对象")
        home = data.get("home")
        self.home: Optional[Tuple[int, int]] = None
        if home is not None:
            if not (isinstance(home, list) and len(home) == 2
                    and all(isinstance(v, int) and not isinstance(v, bool) for v in home)):
                raise InputProblem("map-walk home 必须是 [hx, hy] 整数对")
            self.home = (home[0], home[1])

    def in_bounds(self, x: int, y: int) -> bool:
        return 0 <= x < self.width and 0 <= y < self.height

    def is_walk(self, x: int, y: int) -> bool:
        if not self.in_bounds(x, y):
            return False
        if self._pts is not None:
            return (x, y) in self._pts
        for x0, x1 in self._rows.get(y, ()):  # type: ignore[union-attr]
            if x0 <= x <= x1:
                return True
        return False


def natural_stop_sets(start: Tuple[int, int], wt: WalkTable):
    """k 轮可达集 S_0..S_5 与自然停止落点集 L_nat。

    循环判据（mapwire.rs:371 `while !map.get_cell_info(x, y).1`，与 C# CanWalk 同口径）：
    仅当当前落脚点**不可走**时才进入下一轮扩展，因此扩展 S_k 时只从 S_k 内不可走格出发，
    保证到达 q ∈ S_k 的路径前 k 个中间落点全部不可走。
    偏移 dx/dy ∈ [-3..2] 共 36 格（`Random(6)` 含 0 ⇒ 允许原地偏移 0,0）。

    自然停止集（按 design v3 §3.4 修正 + Leader/16 确认的 L_nat walkable 口径）：
      L_nat = (∪_{k=1..4} { q ∈ S_k : q 可走 }) ∪ { q ∈ S_5 : q 可走 }
    第 5 轮后循环无论可走与否 break，但「落点不可走且非 HomeMap 分支」属 FAIL（v3 §4 红牙），
    HomeMap 回退由调用方在 L_nat 判定之前单列判 INVARIANT_UNDECIDABLE。
    """
    s0 = {start}
    levels = [s0]
    prev = s0
    first_seen: Dict[Tuple[int, int], int] = {start: 0}
    for k in range(1, 6):
        cur: Set[Tuple[int, int]] = set()
        for p in prev:
            if not wt.is_walk(p[0], p[1]):
                for dx, dy in OFFSETS:
                    cur.add((p[0] + dx, p[1] + dy))
        levels.append(cur)
        for q in cur:
            if q not in first_seen:
                first_seen[q] = k
        prev = cur
    l_nat: Set[Tuple[int, int]] = set()
    for k in range(1, 5):
        for q in levels[k]:
            if wt.is_walk(q[0], q[1]):
                l_nat.add(q)
    for q in levels[5]:
        if wt.is_walk(q[0], q[1]):
            l_nat.add(q)
    return levels, l_nat, first_seen


def _canon(obj: Any) -> str:
    return json.dumps(obj, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


def _diffs_multiset(diffs: List[Dict[str, Any]]) -> List[str]:
    return sorted(_canon(d) for d in diffs)


def _is_int(v: Any) -> bool:
    return isinstance(v, int) and not isinstance(v, bool)


def run_recompare(
    csharp_frames: str,
    rust_frames: str,
    csharp_db: str,
    rust_db: str,
    rules: str,
    timeout_s: float,
    td: str,
) -> Tuple[Optional[Dict[str, Any]], Dict[str, Any]]:
    """在隔离临时目录调用真实 compare_runs.py 独立重比，不读原 report.diffs 当真值。

    原始帧通过复制到临时 side 目录提供（run.json 若与 frames 同目录则一并复制供时间见证），
    库快照经 `--db-oracle`/`--db-rust` 显式指向只读快照（compare_db 覆盖入口，compare_runs.py:2883-2884），
    输出 report 写入临时目录。原输入目录不建/不改任何文件。
    """
    info: Dict[str, Any] = {}
    o_dir = os.path.join(td, "o-side")
    r_dir = os.path.join(td, "r-side")
    os.makedirs(o_dir)
    os.makedirs(r_dir)
    for src_frames, dst_dir in ((csharp_frames, o_dir), (rust_frames, r_dir)):
        shutil.copy2(src_frames, os.path.join(dst_dir, "frames.ndjson"))
        run_src = os.path.join(os.path.dirname(os.path.abspath(src_frames)), "run.json")
        if os.path.isfile(run_src):
            shutil.copy2(run_src, os.path.join(dst_dir, "run.json"))
    out_path = os.path.join(td, "recompare-report.json")
    cmd = [
        sys.executable, "-I", "-B", COMPARE_RUNS_PY,
        "--oracle", o_dir, "--rust", r_dir,
        "--db-oracle", csharp_db, "--db-rust", rust_db,
        "--out", out_path, "--rules", rules,
    ]
    try:
        proc = subprocess.run(cmd, capture_output=True, timeout=timeout_s, cwd=td)
    except subprocess.TimeoutExpired:
        info["recompare_error"] = "timeout"
        return None, info
    info["recompare_rc"] = proc.returncode
    # 将临时目录前缀替换为固定占位符，保证相同输入两次运行的输出 JSON 字节可重复
    info["recompare_cmd"] = [str(a).replace(td, "<recompare-tmp>") for a in cmd]
    if not os.path.isfile(out_path):
        info["recompare_error"] = "no_report"
        info["stderr_tail"] = proc.stderr.decode("utf-8", "replace")[-600:]
        return None, info
    try:
        re = json.loads(open(out_path, "r", encoding="utf-8").read())
    except ValueError as e:
        info["recompare_error"] = "bad_report_json: %s" % e
        return None, info
    if not isinstance(re, dict) or not isinstance(re.get("diffs"), list):
        info["recompare_error"] = "report_shape"
        return None, info
    return re, info


def evaluate(args) -> Tuple[Dict[str, Any], int]:
    """计算判定（不写 --out，不修改任何输入）。"""
    dp = _load_dbsnap_pair()
    db_c = DbSnapshotView(args.csharp_db, dp, "--csharp-db")
    db_r = DbSnapshotView(args.rust_db, dp, "--rust-db")

    pre_shas: Dict[str, str] = {}
    file_paths: Dict[str, str] = {
        "report": os.path.abspath(args.report),
        "csharp_frames": os.path.abspath(args.csharp_frames),
        "rust_frames": os.path.abspath(args.rust_frames),
        "map_walk": os.path.abspath(args.map_walk),
        "rules": os.path.abspath(args.rules),
        "compare_runs_py": os.path.abspath(COMPARE_RUNS_PY),
    }
    for i, f in enumerate(db_c.files_for_sha()):
        file_paths["csharp_db_%d" % i] = f
    for i, f in enumerate(db_r.files_for_sha()):
        file_paths["rust_db_%d" % i] = f
    # run.json 若被重比读取也纳入只读 sha 见证
    for key, frames in (("csharp_run_json", args.csharp_frames), ("rust_run_json", args.rust_frames)):
        rj = os.path.join(os.path.dirname(os.path.abspath(frames)), "run.json")
        if os.path.isfile(rj):
            file_paths[key] = rj
    for k, p in file_paths.items():
        if not os.path.isfile(p):
            raise InputProblem("输入文件不存在: %s" % p)
        pre_shas[k] = _sha256_file(p)


    report = _read_json(args.report)
    if not isinstance(report, dict) or not isinstance(report.get("diffs"), list):
        raise InputProblem("report.json 顶层非对象或缺 diffs 数组")
    wt = WalkTable(_read_json(args.map_walk))
    o_frames = load_protocol_frames(args.csharp_frames)
    r_frames = load_protocol_frames(args.rust_frames)

    non_geo_fails: List[str] = []
    geo_fails: List[str] = []
    undecidable_reason: Optional[str] = None

    # 判据 1：独立重比与差集闭集（6 条）
    with tempfile.TemporaryDirectory(prefix="t232-recompare-") as td:
        re, re_info = run_recompare(
            args.csharp_frames, args.rust_frames, args.csharp_db, args.rust_db,
            args.rules, args.recompare_timeout_s, td,
        )
    re_summary = dict(re_info)
    if re is None:
        non_geo_fails.append("recompare_failed:" + str(re_info.get("recompare_error")))
        re_diffs: List[Dict[str, Any]] = []
        re_undec: List[Any] = ["<recompare failed>"]
    else:
        re_diffs = re["diffs"]
        re_undec = re.get("undecidable") or []
        re_summary["recomputed_diffs_count"] = len(re_diffs)
        re_summary["recomputed_undecidable_count"] = len(re_undec)

    orig_undec = report.get("undecidable") or []
    if re_undec or orig_undec:
        non_geo_fails.append("undecidable_nonempty")
        re_summary["orig_undecidable_count"] = len(orig_undec)
    if not isinstance(re_diffs, list):
        non_geo_fails.append("recompare_diffs_not_list")
        re_diffs = []
    if _diffs_multiset(re_diffs) != _diffs_multiset(report["diffs"]):
        non_geo_fails.append("recomputed_diffs_mismatch_report_diffs")
    re_summary["orig_report_diffs_count"] = len(report["diffs"])
    if len(re_diffs) != EXPECTED_DIFFS_LEN:
        non_geo_fails.append("diffs_count_%d_not_%d" % (len(re_diffs), EXPECTED_DIFFS_LEN))

    # 判据 1 闭集结构（在重算 diffs 上核，因其与原报告集合一致）
    closed_ok = True
    i51 = i50 = None
    key_list = None
    cx_diff = cy_diff = None
    f_by_key: Dict[Tuple[int, str], Dict[str, Any]] = {}
    if len(re_diffs) == EXPECTED_DIFFS_LEN:
        f_diffs = [d for d in re_diffs if isinstance(d, dict) and d.get("source") == "frame"]
        d_diffs = [d for d in re_diffs if isinstance(d, dict) and d.get("source") == "db"]
        if len(f_diffs) != 4 or len(d_diffs) != 2:
            closed_ok = False
            non_geo_fails.append("closed_set_source_counts_invalid")
        else:
            for d in f_diffs:
                if d.get("kind") != "head" or d.get("field") not in ("param", "tag") or d.get("ident") not in (50, 51):
                    closed_ok = False
                    non_geo_fails.append("closed_set_frame_diff_shape_invalid")
                    break
                k = (d["ident"], d["field"])
                if k in f_by_key:
                    closed_ok = False
                    non_geo_fails.append("closed_set_frame_diff_duplicate_field")
                f_by_key[k] = d
            if closed_ok and len(f_by_key) != 4:
                closed_ok = False
                non_geo_fails.append("closed_set_frame_diff_fields_missing")
            if closed_ok:
                if not (f_by_key[(51, "param")].get("frame_index") == f_by_key[(51, "tag")].get("frame_index")):
                    closed_ok = False
                    non_geo_fails.append("ident51_param_tag_frame_index_differ")
                if not (f_by_key[(50, "param")].get("frame_index") == f_by_key[(50, "tag")].get("frame_index")):
                    closed_ok = False
                    non_geo_fails.append("ident50_param_tag_frame_index_differ")
                if closed_ok:
                    i51 = f_by_key[(51, "param")].get("frame_index")
                    i50 = f_by_key[(50, "param")].get("frame_index")
                    if not (_is_int(i51) and _is_int(i50)) or i51 == i50:
                        closed_ok = False
                        non_geo_fails.append("frame_index_invalid")
            for d in d_diffs:
                rec = d.get("record") or {}
                if (d.get("kind") != "value" or rec.get("table") != "mir2_db.characters"
                        or rec.get("column") not in ("CX", "CY") or not isinstance(rec.get("key"), list)
                        or not rec.get("key")):
                    closed_ok = False
                    non_geo_fails.append("closed_set_db_diff_shape_invalid")
                    break
            if closed_ok:
                cx_list = [d for d in d_diffs if d["record"]["column"] == "CX"]
                cy_list = [d for d in d_diffs if d["record"]["column"] == "CY"]
                if len(cx_list) != 1 or len(cy_list) != 1:
                    closed_ok = False
                    non_geo_fails.append("db_diff_CX_CY_not_one_each")
                elif cx_list[0]["record"]["key"] != cy_list[0]["record"]["key"]:
                    closed_ok = False
                    non_geo_fails.append("db_diff_CX_CY_key_differ")
                else:
                    cx_diff, cy_diff = cx_list[0], cy_list[0]
                    key_list = cx_diff["record"]["key"]
    else:
        closed_ok = False

    # 判据 2：原始帧交叉核对（frame_index 歧义单列 INVARIANT_UNDECIDABLE）
    o_land = r_land = None
    side_detail: Dict[str, Any] = {}
    frame_index_unlocatable = False
    if i51 is not None and i50 is not None:
        for side_frames in (o_frames, r_frames):
            if not (0 <= i51 < len(side_frames) and 0 <= i50 < len(side_frames)):
                frame_index_unlocatable = True
            elif side_frames[i51]["ident"] != 51 or side_frames[i50]["ident"] != 50:
                frame_index_unlocatable = True

    n50_o = sum(1 for f in o_frames if f["ident"] == 50)
    n50_r = sum(1 for f in r_frames if f["ident"] == 50)
    n51_o = sum(1 for f in o_frames if f["ident"] == 51)
    n51_r = sum(1 for f in r_frames if f["ident"] == 51)
    if n50_o != n50_r or n51_o != n51_r:
        non_geo_fails.append("ident_50_or_51_count_unequal_across_sides")

    o51 = o50 = r51 = r50 = None
    if frame_index_unlocatable:
        # design v3 §3.2：frame_index 无法唯一定位 ⇒ INVARIANT_UNDECIDABLE 不猜
        undecidable_reason = "frame_index_ambiguous_or_unmapped"
    elif closed_ok and i51 is not None and i50 is not None:
        o51, o50 = o_frames[i51], o_frames[i50]
        r51, r50 = r_frames[i51], r_frames[i50]
        if not (i50 == i51 + 1):
            non_geo_fails.append("pair_51_50_not_adjacent_in_protocol_stream")
        if not (o51["conn"] == o50["conn"] and r51["conn"] == r50["conn"] and o51["conn"] == r51["conn"]):
            non_geo_fails.append("conn_mismatch_between_pair_or_sides")
        if not (o51["param"] == o50["param"] and o51["tag"] == o50["tag"]):
            non_geo_fails.append("oracle_51_50_xy_mismatch")
        if not (r51["param"] == r50["param"] and r51["tag"] == r50["tag"]):
            non_geo_fails.append("rust_51_50_xy_mismatch")
        if o51["series"] != r51["series"] or o50["series"] != r50["series"]:
            non_geo_fails.append("series_mismatch_across_sides")
        # SM_NEWMAP / SM_LOGON 的 recog 都是玩家自身 ActorId（C# PlayObject.Message.cs:1681、
        # PlayObject.cs:1131 MakeMessage(..., ActorId, CurrX, CurrY, ...)），两侧各自 51 与 50 的 recog 必须相等。
        if o51["recog"] is None or o51["recog"] != o50["recog"]:
            non_geo_fails.append("oracle_recog_not_same_player_between_51_50")
        if r51["recog"] is None or r51["recog"] != r50["recog"]:
            non_geo_fails.append("rust_recog_not_same_player_between_51_50")
        o_land = (o51["param"], o51["tag"])
        r_land = (r51["param"], r51["tag"])
        if not (all(_is_int(v) for v in o_land) and all(_is_int(v) for v in r_land)):
            non_geo_fails.append("landing_xy_not_int")
            o_land = r_land = None
        else:
            # report 4 条帧差 oracle/rust 值必须一一对应原始帧（颠倒 a/b 也抓）
            for ident, f_o, f_r, fi in ((51, o51, r51, i51), (50, o50, r50, i50)):
                dp_p = f_by_key[(ident, "param")]
                dt_p = f_by_key[(ident, "tag")]
                if dp_p["frame_index"] != fi or dt_p["frame_index"] != fi:
                    non_geo_fails.append("diff_frame_index_mismatch_ident_%d" % ident)
                if dp_p.get("oracle") != f_o["param"] or dp_p.get("rust") != f_r["param"]:
                    non_geo_fails.append("report_param_diff_values_not_match_raw_frame_%d" % ident)
                if dt_p.get("oracle") != f_o["tag"] or dt_p.get("rust") != f_r["tag"]:
                    non_geo_fails.append("report_tag_diff_values_not_match_raw_frame_%d" % ident)
    elif closed_ok is False and (i51 is None or i50 is None):
        # 闭集本身坏已进 FAIL；若无法定位原始目标帧则登记说明但不覆盖 FAIL
        pass

    # 每侧 ident 50/51 总帧数还须等于预期登录对数（默认 1）⇒ 两侧同步多一对同坐标帧也被硬拒
    if n50_o != args.expected_pairs or n51_o != args.expected_pairs:
        non_geo_fails.append("per_side_50_51_total_count_not_expected_%d" % args.expected_pairs)

    # 判据 3：DB 坐标交叉核对（a=oracle、b=rust：compare_runs.py:2906-2907 run_pair(o_snap, r_snap)、
    # dbsnap_pair.py:988 a_dir/b_dir、:647 "a": va, "b": vb、compare_runs.py:2953 包成 source=db 的 record）
    db_check_detail: Dict[str, Any] = {}
    if o_land is not None and r_land is not None and key_list is not None and cx_diff is not None:
        pk_cols = list(dp.TABLE_SPECS["mir2_db.characters"].get("pk") or ["Id"])
        vals = {}
        for label, view in (("csharp", db_c), ("rust", db_r)):
            rows, errs = view.read_rows()
            if errs:
                non_geo_fails.append("%s_db_tsv_structural_errors" % label)
                continue
            ci = {c: i for i, c in enumerate(view.columns)}
            if not all(c in ci for c in ("CX", "CY")) or not all(c in ci for c in pk_cols):
                non_geo_fails.append("%s_db_missing_cx_cy_pk_cols" % label)
                continue
            matched = [r for r in rows if dp.key_json(dp.row_key(r, ci, pk_cols)) == key_list]
            if len(matched) != 1:
                non_geo_fails.append("%s_db_key_row_count_%d" % (label, len(matched)))
                continue
            r0 = matched[0]
            try:
                cx_v = int(r0[ci["CX"]])
                cy_v = int(r0[ci["CY"]])
            except (TypeError, ValueError):
                non_geo_fails.append("%s_db_cx_cy_non_int" % label)
                continue
            vals[label] = (cx_v, cy_v, str(r0[ci["CX"]]), str(r0[ci["CY"]]))
        if "csharp" in vals and "rust" in vals:
            cx_s, cy_s, cx_str_o, cy_str_o = vals["csharp"]
            rx_s, ry_s, cx_str_r, ry_str_r = vals["rust"]
            db_check_detail = {
                "key": key_list,
                "oracle_db_cx_cy": [cx_s, cy_s],
                "rust_db_cx_cy": [rx_s, ry_s],
                "record_a_b_source": "a=oracle,b=rust (compare_runs.py:2906-2907 -> dbsnap_pair.py:647)",
            }
            if (cx_s, cy_s) != o_land or (rx_s, ry_s) != r_land:
                non_geo_fails.append("db_cx_cy_not_equal_frame_landing")
            if not (cx_diff["record"].get("a") == cx_str_o and cx_diff["record"].get("b") == cx_str_r
                    and cy_diff["record"].get("a") == cy_str_o and cy_diff["record"].get("b") == ry_str_r):
                non_geo_fails.append("report_db_record_ab_values_mismatch_db_tsv")

    # 判据 4/5：起点不可走前提、HomeMap 回退（先判）与自然停止落点集 L_nat（后判）
    start = (args.start_x, args.start_y)
    home_target: Optional[Tuple[int, int]] = None
    if args.home_x is not None and args.home_y is not None:
        home_target = (args.home_x, args.home_y)
    elif wt.home is not None:
        home_target = wt.home

    levels, l_nat, first_seen = natural_stop_sets(start, wt)
    start_walkable = wt.is_walk(start[0], start[1])
    if start_walkable:
        geo_fails.append("start_position_is_walkable_precondition_failed")

    home_fallback_hit = False
    if home_target is not None and o_land is not None and r_land is not None:
        if tuple(o_land) == home_target or tuple(r_land) == home_target:
            home_fallback_hit = True

    # 若 frame_index 无法定位（undecidable_reason 非空）且尚无闭集/重比硬篡改，按 §3.2 判 UNDECIDABLE
    for label, land in (("oracle", o_land), ("rust", r_land)):
        sd: Dict[str, Any] = {
            "start": [start[0], start[1]],
            "landing": list(land) if land is not None else None,
            "home_target": list(home_target) if home_target is not None else None,
        }
        if land is not None:
            dx = land[0] - start[0]
            dy = land[1] - start[1]
            sd["offset_from_start"] = [dx, dy]
            sd["landing_in_bounds"] = wt.in_bounds(land[0], land[1])
            sd["landing_walkable"] = wt.is_walk(land[0], land[1])
            sd["landing_in_L_nat"] = (land[0], land[1]) in l_nat
            sd["min_k_reached_dp"] = first_seen.get((land[0], land[1]))
            if not home_fallback_hit and not start_walkable:
                if not sd["landing_walkable"] or not sd["landing_in_L_nat"]:
                    geo_fails.append("%s_landing_not_walkable_or_not_in_L_nat" % label)
        side_detail[label] = sd
    side_detail["per_side_ident_counts"] = {
        "oracle_50": n50_o, "rust_50": n50_r, "oracle_51": n51_o, "rust_51": n51_r,
        "expected_pairs": args.expected_pairs,
    }
    side_detail["map_size"] = [wt.width, wt.height]
    side_detail["dp_level_sizes_S0_to_S5"] = [len(s) for s in levels]

    # 输入只读见证：后算 sha 必须与预算完全一致
    post_shas = {k: _sha256_file(p) for k, p in file_paths.items()}
    input_shas_unchanged = (post_shas == pre_shas)

    # verdict 优先级：非几何硬失败(FAIL) > frame_index 歧义(UNDECIDABLE) > HomeMap(UNDECIDABLE)
    #              > 几何 L_nat FAIL > PASS
    # （HomeMap 先于 L_nat 几何判定的顺序按 16/Leader 要求落在：home_fallback_hit 时不走 L_nat 几何拒绝分支，
    #   但 report/DB 篡改类非几何失败不会被吞成 UNDECIDABLE。）
    if non_geo_fails:
        verdict = "INVARIANT_FAIL"
        landing_ok = False
        rc = RC_FAIL
        reason = non_geo_fails[0]
    elif undecidable_reason is not None:
        verdict = "INVARIANT_UNDECIDABLE"
        landing_ok = False
        rc = RC_UNDECIDABLE
        reason = undecidable_reason
    elif home_fallback_hit:
        verdict = "INVARIANT_UNDECIDABLE"
        landing_ok = False
        rc = RC_UNDECIDABLE
        reason = HOMEMAP_UNDECIDABLE_REASON
    elif geo_fails:
        verdict = "INVARIANT_FAIL"
        landing_ok = False
        rc = RC_FAIL
        reason = geo_fails[0]
    else:
        verdict = "INVARIANT_PASS"
        landing_ok = True
        rc = RC_PASS
        reason = None

    out_doc: Dict[str, Any] = {
        "format": FORMAT,
        "landing_invariant_ok": landing_ok,
        "verdict": verdict,
        "scope_disclaimer": SCOPE_DISCLAIMER,
        "historical_verdict": report.get("verdict"),
        "ruling_commit": RULING_COMMIT,
        "reason": reason,
        "fail_reasons": non_geo_fails + geo_fails,
        "input_shas": pre_shas,
        "input_shas_unchanged": input_shas_unchanged,
        "inputs": {k: os.path.abspath(p) for k, p in file_paths.items()},
        "start": [start[0], start[1]],
        "home_target": list(home_target) if home_target is not None else None,
        "side_diff_detail": side_detail,
        "recompare": re_summary,
        "db_crosscheck": db_check_detail,
        "tool": os.path.abspath(__file__),
    }
    return out_doc, rc


def _guard_out_path(out_path: str, input_files: List[str]) -> Optional[str]:
    """返回错误消息（有错误 ⇒ 调用方 rc=2 不写文件）；None = 通过保护检查。"""
    out_abs = os.path.abspath(out_path)
    out_real = os.path.realpath(out_abs)
    in_reals = {os.path.realpath(os.path.abspath(p)) for p in input_files}
    if out_real in in_reals:
        return "--out realpath 与某输入 realpath 相同（拒绝覆盖输入）"
    if os.path.lexists(out_abs):
        same_hits = []
        if os.path.isfile(out_abs):
            for p in input_files:
                if os.path.isfile(p):
                    try:
                        if os.path.samefile(out_abs, p):
                            same_hits.append(p)
                    except OSError:
                        pass
        return "--out 路径已存在（含硬链接/符号链接），拒绝覆盖；samefile 命中输入=%r" % same_hits
    parent = os.path.dirname(out_abs) or "."
    if not os.path.isdir(parent):
        return "--out 父目录不存在（工具不乱建目录树）: %s" % parent
    return None


def main(argv: Optional[List[str]] = None) -> int:
    ap = argparse.ArgumentParser(description="T-232 落点几何与帧/库坐标差闭集判据（只读，不修改原报告）")
    ap.add_argument("--report", required=True)
    ap.add_argument("--csharp-frames", required=True)
    ap.add_argument("--rust-frames", required=True)
    ap.add_argument("--csharp-db", required=True)
    ap.add_argument("--rust-db", required=True)
    ap.add_argument("--map-walk", required=True)
    ap.add_argument("--start-x", type=int, required=True)
    ap.add_argument("--start-y", type=int, required=True)
    ap.add_argument("--rules", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--home-x", type=int, default=None,
                    help="HomeMap 回退目标 X（不给则取 map-walk JSON 的 home 字段）")
    ap.add_argument("--home-y", type=int, default=None,
                    help="HomeMap 回退目标 Y（与 --home-x 同给或都不给）")
    ap.add_argument("--expected-pairs", type=int, default=1,
                    help="每侧期望的 SM_NEWMAP(51)/SM_LOGON(50) 对数（默认 1，防两侧同步多塞一对）")
    ap.add_argument("--recompare-timeout-s", type=float, default=120.0)
    args = ap.parse_args(argv)

    if (args.home_x is None) != (args.home_y is None):
        ap.error("--home-x 与 --home-y 必须同时给出")
    if args.expected_pairs <= 0:
        ap.error("--expected-pairs 必须是正整数")
    if args.recompare_timeout_s <= 0:
        ap.error("--recompare-timeout-s 必须为正数")

    # 预收集输入路径做前置 --out 防覆盖检查（realpath + lexists + samefile + 原子 O_EXCL 四重）
    pre_inputs = [
        args.report, args.csharp_frames, args.rust_frames,
        args.csharp_db, args.rust_db, args.map_walk, args.rules,
    ]
    err = _guard_out_path(args.out, pre_inputs)
    if err:
        sys.stderr.write("OUT_PROTECTION: " + err + "\n")
        return RC_INPUT

    try:
        doc, rc = evaluate(args)
    except InputProblem as e:
        sys.stderr.write("INPUT_ERROR: %s\n" % e)
        return RC_INPUT

    # 落盘前再做一次完整输入文件 realpath 比对 + 原子排他创建（绝不覆盖已有文件）
    all_input_files = list(doc["inputs"].values()) + pre_inputs
    err2 = _guard_out_path(args.out, all_input_files)
    if err2:
        sys.stderr.write("OUT_PROTECTION: " + err2 + "\n")
        return RC_INPUT
    payload = (json.dumps(doc, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    try:
        fd = os.open(os.path.abspath(args.out), os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644)
    except FileExistsError:
        sys.stderr.write("OUT_PROTECTION: --out 在写入瞬间被创建（O_EXCL 拒绝）\n")
        return RC_INPUT
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(payload)
    except OSError as e:
        sys.stderr.write("OUT_WRITE_ERROR: %s\n" % e)
        return RC_INPUT

    print(json.dumps({"verdict": doc["verdict"], "landing_invariant_ok": doc["landing_invariant_ok"],
                      "reason": doc["reason"]}, ensure_ascii=False))
    return rc


if __name__ == "__main__":
    sys.exit(main())
