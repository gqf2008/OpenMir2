#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""selftest_t232_shift_invariant.py — T-232 落点不变量工具的独立离线自测（design v3 §4）。

运行：
  python -I -B tools/conformance/selftest_t232_shift_invariant.py
可选覆盖路径参数（默认指向本机 W-A `16` 真实归档与私有根 map0，只读）：
  --evidence-dir / --map0 / --rules

每个用例把输入复制到独立临时目录后调用真实 CLI 子进程 `t232_shift_invariant.py`，
绝不修改原始归档证据原件；结束前核对全部原始证据 sha256 与开跑前一致。
"""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
from typing import Any, Callable, Dict, List, Optional, Tuple

HERE = os.path.dirname(os.path.abspath(__file__))
TOOL = os.path.join(HERE, "t232_shift_invariant.py")
COMPARE_RUNS = os.path.join(HERE, "compare_runs.py")

DEFAULT_EVIDENCE = r"E:\OPC\evidence\w-a-window-20261222\wa1\out\16-T232-wall-spawn"
DEFAULT_MAP0 = r"E:\UserFleet\w-a-conf-20261222\csharp-root\M2GameSvr\Map\0.map"
DEFAULT_RULES = r"E:\OPC\evidence\w-a-window-20261222\rules-w-a-r16.json"
HISTORICAL_16_REPORT_SHA = "8b952717a1a38f99be8015da1bb7741bfffaf7bc4ac533971f0ff56bb866ba71"

# map0 二进制布局（card_window.py:280-282 同口径）
MAP_HEADER_BYTES = 52
MAP_CELL_BYTES = 12
MAP_WALL_MASK_HIGH = 0x80


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def _load_tool_module():
    spec = importlib.util.spec_from_file_location("t232_tool_for_selftest", TOOL)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def build_map0_walk_json(map0_path: str, out_json: str, home: List[int]) -> None:
    """从真实 map0 二进制生成行区间压缩 walkable 表（与 card_window.read_map_cell 同判据）。"""
    with open(map0_path, "rb") as f:
        hdr = f.read(MAP_HEADER_BYTES)
        w, h = struct.unpack("<hh", hdr[:4])
        f.seek(MAP_HEADER_BYTES)
        raw = f.read()
    rows: Dict[str, List[List[int]]] = {}
    for y in range(h):
        walk_x: List[int] = []
        for x in range(w):
            off = (x * h + y) * MAP_CELL_BYTES
            bk_hi = raw[off + 1]
            fr_hi = raw[off + 5]
            if not ((bk_hi & MAP_WALL_MASK_HIGH) or (fr_hi & MAP_WALL_MASK_HIGH)):
                walk_x.append(x)
        if walk_x:
            ivs: List[List[int]] = []
            s = prev = walk_x[0]
            for x in walk_x[1:]:
                if x == prev + 1:
                    prev = x
                else:
                    ivs.append([s, prev])
                    s = prev = x
            ivs.append([s, prev])
            rows[str(y)] = ivs
    with open(out_json, "wb") as f:
        f.write((json.dumps({"width": w, "height": h, "rows": rows, "home": home}) + "\n").encode("utf-8"))


def read_manifest(db_dir: str) -> Dict[str, Any]:
    with open(os.path.join(db_dir, "manifest.json"), "r", encoding="utf-8") as f:
        return json.load(f)


def edit_characters(db_dir: str, key_id: str, new_cx: Optional[str] = None, new_cy: Optional[str] = None) -> None:
    """改 db 副本 characters TSV 中 Id==key_id 行的 CX/CY，并同步更新 manifest.json 的 sha256。

    （dbsnap_pair.py:529/:685 会核 TSV sha256，所以自测改副本必须同步 manifest sha。）
    """
    man = read_manifest(db_dir)
    entry = next(t for t in man["tables"] if t["table"].endswith(".characters"))
    cols = [c["name"] if isinstance(c, dict) else c for c in entry["columns"]]
    ci = {c: i for i, c in enumerate(cols)}
    tsv = os.path.join(db_dir, entry["file"])
    raw = open(tsv, "rb").read().split(b"\n")
    hit = 0
    for idx, line in enumerate(raw):
        if not line:
            continue
        fields = line.split(b"\t")
        if fields[ci["Id"]].decode("latin-1") == key_id:
            hit += 1
            if new_cx is not None:
                fields[ci["CX"]] = new_cx.encode("ascii")
            if new_cy is not None:
                fields[ci["CY"]] = new_cy.encode("ascii")
            raw[idx] = b"\t".join(fields)
    assert hit == 1, "edit_characters expected 1 row for Id=%s got %d" % (key_id, hit)
    with open(tsv, "wb") as f:
        f.write(b"\n".join(raw))
    entry["sha256"] = sha256_file(tsv)
    with open(os.path.join(db_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(man, f, ensure_ascii=False, indent=2)
        f.write("\n")


def load_frame_objs(path: str) -> Tuple[List[Dict[str, Any]], List[int]]:
    """返回全部非空行对象列表，以及协议帧在 objs 列表中的下标数组（与 load_stream 过滤一致）。"""
    objs: List[Dict[str, Any]] = []
    proto_pos: List[int] = []
    with open(path, "r", encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            o = json.loads(line)
            if o.get("ident") is not None:
                proto_pos.append(len(objs))
            objs.append(o)
    return objs, proto_pos


def write_frame_objs(path: str, objs: List[Dict[str, Any]]) -> None:
    with open(path, "wb") as f:
        for o in objs:
            f.write((json.dumps(o, ensure_ascii=False, separators=(",", ":")) + "\n").encode("utf-8"))


def set_pair_landing(objs: List[Dict[str, Any]], proto_pos: List[int], i51: int, i50: int,
                     x: int, y: int) -> None:
    for pi in (i51, i50):
        o = objs[proto_pos[pi]]
        o["param"] = x
        o["tag"] = y


def assert_six_closed_set(diffs: List[Dict[str, Any]]) -> None:
    """自测夹具自检：合成/修改后生成的报告本身确为合法 6 条闭集（避免红牙误测错因）。"""
    assert len(diffs) == 6, "fixture expected 6 diffs got %d: %r" % (len(diffs), diffs)
    fd = [d for d in diffs if d.get("source") == "frame"]
    dd = [d for d in diffs if d.get("source") == "db"]
    assert len(fd) == 4 and len(dd) == 2, "fixture frame/db diff split wrong: %r" % (diffs,)


class CaseRunner:
    def __init__(self, root: str, evidence: str, map0_json: str, rules: str):
        self.root = root
        self.evidence = evidence
        self.map0_json = map0_json
        self.rules = rules
        # 基准帧下标（原始 16 实测 51 在协议 index 5，50 在 6；动态取不硬编码）
        self.base_proto = self._proto_idents()
        self.i51 = next(i for i, (ident, _) in enumerate(self.base_proto) if ident == 51)
        self.i50 = next(i for i, (ident, _) in enumerate(self.base_proto) if ident == 50)
        assert self.i50 == self.i51 + 1
        self.tool_mod = _load_tool_module()

    def _proto_idents(self):
        p = os.path.join(self.evidence, "csharp", "frames.ndjson")
        _, proto_pos = load_frame_objs(p)
        objs, _ = load_frame_objs(p)
        return [(objs[pos]["ident"], pos) for pos in proto_pos]

    def run_case(
        self,
        name: str,
        *,
        frame_mod: Optional[Callable] = None,   # fn(objs, proto_pos) 原地改帧对象（两侧分别调）
        db_mod: Optional[Callable] = None,      # fn(db_dir, key_id)
        report_mod: Optional[Callable] = None,  # fn(report_dict) -> report_dict
        regenerate_report: bool = False,
        map_obj: Optional[Dict[str, Any]] = None,
        extra_cli: Optional[List[str]] = None,
        extra_pair_count_mode: bool = False,
        use_original_report: bool = False,
    ) -> Tuple[int, Optional[Dict[str, Any]], str, Dict[str, str]]:
        cdir = os.path.join(self.root, name)
        os.makedirs(cdir)
        paths: Dict[str, str] = {}
        for side in ("csharp", "rust"):
            sdir = os.path.join(cdir, side)
            os.makedirs(sdir)
            sobj, spos = load_frame_objs(os.path.join(self.evidence, side, "frames.ndjson"))
            if frame_mod is not None:
                frame_mod(side, sobj, spos)
            write_frame_objs(os.path.join(sdir, "frames.ndjson"), sobj)
            # run.json 供时间见证读取（复制到临时副本）
            if os.path.isfile(os.path.join(self.evidence, side, "run.json")):
                shutil.copy2(os.path.join(self.evidence, side, "run.json"), os.path.join(sdir, "run.json"))
            db_dst = os.path.join(sdir, "db")
            shutil.copytree(os.path.join(self.evidence, side, "db"), db_dst)
            if db_mod is not None:
                db_mod(side, db_dst, "6228")
        if use_original_report:
            shutil.copy2(os.path.join(self.evidence, "report.json"), os.path.join(cdir, "report.json"))
        if regenerate_report:
            rep = self._run_recompare_for_report(cdir)
            with open(os.path.join(cdir, "report.json"), "w", encoding="utf-8", newline="\n") as f:
                json.dump(rep, f, ensure_ascii=False, indent=2)
                f.write("\n")
        if report_mod is not None:
            rp = os.path.join(cdir, "report.json")
            cur = json.load(open(rp, encoding="utf-8"))
            new = report_mod(cur)
            with open(rp, "w", encoding="utf-8", newline="\n") as f:
                json.dump(new, f, ensure_ascii=False, indent=2)
                f.write("\n")
        map_path = os.path.join(cdir, "map-walk.json")
        with open(map_path, "w", encoding="utf-8") as f:
            json.dump(map_obj if map_obj is not None else json.load(open(self.map0_json, encoding="utf-8")), f)
        out_path = os.path.join(cdir, "verdict.json")
        cmd = [
            sys.executable, "-I", "-B", TOOL,
            "--report", os.path.join(cdir, "report.json"),
            "--csharp-frames", os.path.join(cdir, "csharp", "frames.ndjson"),
            "--rust-frames", os.path.join(cdir, "rust", "frames.ndjson"),
            "--csharp-db", os.path.join(cdir, "csharp", "db"),
            "--rust-db", os.path.join(cdir, "rust", "db"),
            "--map-walk", map_path,
            "--start-x", "292", "--start-y", "666",
            "--rules", self.rules,
            "--out", out_path,
            "--home-x", "839", "--home-y", "668",
        ]
        if extra_cli:
            cmd.extend(extra_cli)
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=180)
        doc = None
        if os.path.isfile(out_path):
            doc = json.load(open(out_path, encoding="utf-8"))
        input_shas = self._input_shas(cdir)
        return proc.returncode, doc, proc.stdout + proc.stderr, input_shas

    def _run_recompare_for_report(self, cdir: str) -> Dict[str, Any]:
        out = os.path.join(cdir, "generated-report.json")
        cmd = [
            sys.executable, "-I", "-B", COMPARE_RUNS,
            "--oracle", os.path.join(cdir, "csharp"), "--rust", os.path.join(cdir, "rust"),
            "--db-oracle", os.path.join(cdir, "csharp", "db"),
            "--db-rust", os.path.join(cdir, "rust", "db"),
            "--out", out, "--rules", self.rules,
        ]
        subprocess.run(cmd, capture_output=True, timeout=120)
        return json.load(open(out, encoding="utf-8"))

    @staticmethod
    def _input_shas(cdir: str) -> Dict[str, str]:
        out = {}
        for rel in ("report.json", "csharp/frames.ndjson", "rust/frames.ndjson"):
            out[rel] = sha256_file(os.path.join(cdir, rel))
        return out


def main(argv: Optional[List[str]] = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--evidence-dir", default=os.environ.get("T232_SELFTEST_EVIDENCE_DIR", DEFAULT_EVIDENCE))
    ap.add_argument("--map0", default=os.environ.get("T232_SELFTEST_MAP0", DEFAULT_MAP0))
    ap.add_argument("--rules", default=os.environ.get("T232_SELFTEST_RULES", DEFAULT_RULES))
    args = ap.parse_args(argv)
    for p in (args.evidence_dir, args.map0, args.rules):
        if not os.path.exists(p):
            print("SELFTEST INPUT MISSING: %s" % p)
            return 2

    # 原件 sha 前快照（含历史 16 report 固定 sha 断言）
    orig_report_sha_before = sha256_file(os.path.join(args.evidence_dir, "report.json"))
    assert orig_report_sha_before == HISTORICAL_16_REPORT_SHA, (
        "历史 16 report sha 不符：%s" % orig_report_sha_before)
    evidence_files = [os.path.join(args.evidence_dir, "report.json")]
    for side in ("csharp", "rust"):
        evidence_files.append(os.path.join(args.evidence_dir, side, "frames.ndjson"))
        db_dir = os.path.join(args.evidence_dir, side, "db")
        for fn in os.listdir(db_dir):
            if fn.endswith(".tsv") or fn == "manifest.json":
                evidence_files.append(os.path.join(db_dir, fn))
    orig_shas_before = {p: sha256_file(p) for p in evidence_files}
    map0_sha_before = sha256_file(args.map0)
    rules_sha_before = sha256_file(args.rules)

    results: List[Tuple[str, bool, str]] = []

    def record(name: str, ok: bool, detail: str = "") -> None:
        results.append((name, ok, detail))
        print(("PASS " if ok else "FAIL ") + name + ((" -- " + detail) if (detail and not ok) else ""), flush=True)

    def check_red(name: str, rc: int, doc: Optional[Dict[str, Any]], out: str,
                  expect_verdict: str = "INVARIANT_FAIL", must_reason: Optional[str] = None) -> None:
        ok = rc != 0 and doc is not None and doc.get("landing_invariant_ok") is False
        why = "" if ok else ("rc=%r doc=%r" % (rc, doc))
        if ok and expect_verdict is not None and doc.get("verdict") != expect_verdict:
            ok, why = False, "verdict=%r expected=%r" % (doc.get("verdict"), expect_verdict)
        if ok and must_reason is not None:
            blob = json.dumps(doc.get("fail_reasons", [])) + str(doc.get("reason"))
            if must_reason not in blob:
                ok, why = False, "must_reason %r not in %s" % (must_reason, blob[:300])
        record(name, ok, why or out[-200:])

    with tempfile.TemporaryDirectory(prefix="t232-selftest-") as root:
        map0_json = os.path.join(root, "map0-walk.json")
        build_map0_walk_json(args.map0, map0_json, [839, 668])
        cr = CaseRunner(root, args.evidence_dir, map0_json, args.rules)

        # ---------- 正例 A：真实 16 副本原样 → PASS 且原输入 sha 不变 ----------
        rc, doc, out, before_shas = cr.run_case("pos_A", use_original_report=True)
        after_shas = cr._input_shas(os.path.join(root, "pos_A"))
        ok = (rc == 0 and doc is not None and doc.get("verdict") == "INVARIANT_PASS"
              and doc.get("landing_invariant_ok") is True and doc.get("historical_verdict") == "FAIL"
              and doc.get("ruling_commit") == "7106ed82a3d3ec35f0c9689d3cea001a6a45ccba"
              and isinstance(doc.get("scope_disclaimer"), str) and "不证明两侧抽数次数" in doc["scope_disclaimer"]
              and before_shas == after_shas and doc.get("input_shas_unchanged") is True)
        record("pos_A_real_16_INVARIANT_PASS_and_inputs_unchanged", ok, "rc=%r doc=%r" % (rc, str(doc)[:200]))

        # ---------- 正例 B：2 轮合法落点（dx=-6,dy=+1 第 2 步才可达）→ PASS ----------
        # 合成小地图：起点 (292,666) 不可走；q_o=(286,667) 与 q_r=(287,668) 是局部唯二可走点。
        # 路径 o：(292,666) -> (289,666)[不可走, dx=-3] -> (286,667)[可走, dx=-3,dy=+1]，偏移 (-6,+1)；
        # 路径 r：(292,666) -> (290,667)[不可走] -> (287,668)[可走]，偏移 (-5,+2)。
        mw_b = {"width": 700, "height": 700, "walkable": [[286, 667], [287, 668]], "home": [839, 668]}
        wt_b = cr.tool_mod.WalkTable(mw_b)
        levels_b, lnat_b, _ = cr.tool_mod.natural_stop_sets((292, 666), wt_b)
        assert (286, 667) not in levels_b[1], "fixture: q_o 必须不是单步可达（防 v1 包络误拒牙）"
        assert (286, 667) in lnat_b and (287, 668) in lnat_b, "fixture: 两点须在 L_nat"

        def fm_both_b(side, objs, proto_pos):
            xy = (286, 667) if side == "csharp" else (287, 668)
            set_pair_landing(objs, proto_pos, cr.i51, cr.i50, *xy)

        def dbm_both_b(side, db_dir, key):
            xy = (286, 667) if side == "csharp" else (287, 668)
            edit_characters(db_dir, key, str(xy[0]), str(xy[1]))

        rc, doc, out, _ = cr.run_case("pos_B", frame_mod=fm_both_b, db_mod=dbm_both_b,
                                      regenerate_report=True, map_obj=mw_b)
        ok = rc == 0 and doc is not None and doc.get("verdict") == "INVARIANT_PASS" and doc.get("landing_invariant_ok") is True
        record("pos_B_two_round_landing_minus6_plus1_PASS", ok, "rc=%r reasons=%r" % (rc, (doc or {}).get("fail_reasons")))

        # ---------- 红牙：提前停步（第 1 步落点已可走，之后又走一步）→ FAIL ----------
        # q_step1=(294,663)（偏移 +2,-3 可走）；q_after=(296,660)（从 q_step1 再走 +2,-3）。
        # 全图只让 q_step1 与 q_after 可走（且另加一个合法对照落点），搜索一个 q_after 不在 L_nat 的组合。
        found = None
        q1 = (293, 665)  # 偏移 (+1,-1)，一步可达
        for ex, ey in ((2, 2), (2, -3), (-3, 2), (2, 1), (1, 2), (-2, -3), (2, -2), (-3, -2)):
            q2c = (q1[0] + ex, q1[1] + ey)
            if q2c[0] == q1[0] or q2c[1] == q1[1]:
                continue
            walk = {q1, q2c}
            for _ in range(80):
                wtab = {"width": 700, "height": 700, "walkable": [list(pt) for pt in sorted(walk)], "home": [839, 668]}
                lv, ln, _ = cr.tool_mod.natural_stop_sets((292, 666), cr.tool_mod.WalkTable(wtab))
                if q2c not in ln and q1 in ln and q2c not in lv[1]:
                    found = (q1, q2c, wtab, ln)
                    break
                # 把 S_1..S_4 中能直接跳到 q2c 的不可走格（除 q1 外）全部标可走 ⇒ 所有自然路径的末步前驱不可走
                added = 0
                for p_c in set().union(*lv[1:5]):
                    if p_c == (292, 666) or p_c == q1:
                        continue
                    if -3 <= q2c[0] - p_c[0] <= 2 and -3 <= q2c[1] - p_c[1] <= 2 and p_c not in walk:
                        walk.add(p_c)
                        added += 1
                if not added:
                    break
            if found:
                break
        q_step1, q_after, mw_early, ln_early = found
        assert q_step1 in ln_early and q_after not in ln_early and q_after != (839, 668)

        def fm_early(side, objs, proto_pos):
            xy = q_after if side == "csharp" else q_step1
            set_pair_landing(objs, proto_pos, cr.i51, cr.i50, *xy)

        def dbm_early(side, db_dir, key):
            xy = q_after if side == "csharp" else q_step1
            edit_characters(db_dir, key, str(xy[0]), str(xy[1]))

        rc, doc, out, _ = cr.run_case("red_early", frame_mod=fm_early, db_mod=dbm_early,
                                      regenerate_report=True, map_obj=mw_early)
        check_red("red_early_stop_walkable_first_step_then_more_steps_FAIL", rc, doc, out,
                  expect_verdict="INVARIANT_FAIL", must_reason="oracle_landing_not_walkable_or_not_in_L_nat")

        # ---------- 红牙：超 5 轮/超包络偏移 (-18,0) → FAIL ----------
        # 把 (-18,0) 点标可走，仍不在 L_nat（超出 ±15 包络）；另侧落点用合法点保证 6 差集。
        mw_neg18 = {"width": 700, "height": 700, "walkable": [[292 - 18, 666], [293, 664]], "home": [839, 668]}

        def fm_neg18(side, objs, proto_pos):
            set_pair_landing(objs, proto_pos, cr.i51, cr.i50, *( (292 - 18, 666) if side == "csharp" else (293, 664) ))

        def dbm_neg18(side, db_dir, key):
            xy = (292 - 18, 666) if side == "csharp" else (293, 664)
            edit_characters(db_dir, key, str(xy[0]), str(xy[1]))

        rc, doc, out, _ = cr.run_case("red_neg18", frame_mod=fm_neg18, db_mod=dbm_neg18,
                                      regenerate_report=True, map_obj=mw_neg18)
        check_red("red_envelope_offset_minus18_FAIL", rc, doc, out, must_reason="not_in_L_nat")

        # ---------- 红牙：单轮超步长 (-4,0) 且非多轮合法路径 → FAIL ----------
        # 让起点所有 36 个一步邻格全部可走 ⇒ S_1 全可走、S_2 空；再把 (-4,0) 点也标可走（它不在 S_1，也不在 L_nat）。
        walk_all_s1 = [list(pt) for pt in sorted({(292 + dx, 666 + dy) for dx in range(-3, 3) for dy in range(-3, 3) if (dx, dy) != (0, 0)} | {(288, 666)})]
        mw_over = {"width": 700, "height": 700, "walkable": walk_all_s1, "home": [839, 668]}
        _, ln_over, _ = cr.tool_mod.natural_stop_sets((292, 666), cr.tool_mod.WalkTable(mw_over))
        assert (288, 666) not in ln_over and (293, 664) in ln_over

        def fm_over(side, objs, proto_pos):
            set_pair_landing(objs, proto_pos, cr.i51, cr.i50, *((288, 666) if side == "csharp" else (293, 664)))

        def dbm_over(side, db_dir, key):
            xy = (288, 666) if side == "csharp" else (293, 664)
            edit_characters(db_dir, key, str(xy[0]), str(xy[1]))

        rc, doc, out, _ = cr.run_case("red_overstep", frame_mod=fm_over, db_mod=dbm_over,
                                      regenerate_report=True, map_obj=mw_over)
        check_red("red_single_step_overstep_minus4_outside_L_FAIL", rc, doc, out, must_reason="not_in_L_nat")

        # ---------- 红牙：起点本身可走 → FAIL ----------
        mw_start_walk = dict(mw_b, walkable=[[286, 667], [287, 668], [292, 666]])
        # start 可走 ⇒ S_2.. 仍可能从不可走格扩展？S_1 全是从 start 出发，而 start 在 S_0 不可走检查这里：
        # 工具的 start_walkable 前提先判 FAIL（独立断言特定 reason 确为起点可走）
        rc, doc, out, _ = cr.run_case(
            "red_start_walk", regenerate_report=True, map_obj=mw_start_walk,
            frame_mod=fm_both_b, db_mod=dbm_both_b)
        check_red("red_start_itself_walkable_FAIL", rc, doc, out, must_reason="start_position_is_walkable")

        # ---------- 红牙：落点不可走（非 HomeMap 分支）→ FAIL ----------
        # q_o 选 (292,663) 但在 map 里标不可走（且不等于 home (839,668)）；q_r 用合法点保证 6 差集。
        mw_unw = {"width": 700, "height": 700, "walkable": [[293, 664]], "home": [839, 668]}

        def fm_unw(side, objs, proto_pos):
            set_pair_landing(objs, proto_pos, cr.i51, cr.i50, *((292, 663) if side == "csharp" else (293, 664)))

        def dbm_unw(side, db_dir, key):
            xy = (292, 663) if side == "csharp" else (293, 664)
            edit_characters(db_dir, key, str(xy[0]), str(xy[1]))

        rc, doc, out, _ = cr.run_case("red_unwalk_land", frame_mod=fm_unw, db_mod=dbm_unw,
                                      regenerate_report=True, map_obj=mw_unw)
        check_red("red_landing_unwalkable_non_home_FAIL", rc, doc, out,
                  must_reason="landing_not_walkable_or_not_in_L_nat")

        # ---------- 红牙：HomeMap 回退点 → INVARIANT_UNDECIDABLE（rc=3）而非 PASS ----------
        def fm_home(side, objs, proto_pos):
            xy = (839, 668) if side == "csharp" else (293, 664)
            set_pair_landing(objs, proto_pos, cr.i51, cr.i50, *xy)

        def dbm_home(side, db_dir, key):
            xy = (839, 668) if side == "csharp" else (293, 664)
            edit_characters(db_dir, key, str(xy[0]), str(xy[1]))

        rc, doc, out, _ = cr.run_case("red_home", frame_mod=fm_home, db_mod=dbm_home,
                                      regenerate_report=True)
        ok = (rc == 3 and doc is not None and doc.get("verdict") == "INVARIANT_UNDECIDABLE"
              and doc.get("landing_invariant_ok") is False
              and doc.get("reason") == "homemap_fallback_requires_manual_review")
        record("red_home_map_fallback_INVARIANT_UNDECIDABLE_rc3", ok, "rc=%r reason=%r" % (rc, (doc or {}).get("reason")))

        # ---------- 红牙：两侧各多一对同坐标帧（重比无新 diff）→ 必须被帧数/配对硬断言拒 ----------
        def fm_extra_both_same(side, objs, proto_pos):
            # 在末尾追加一对完全相同的 51/50（param/tag/series/recog 与主落点一致）
            extra51 = dict(objs[proto_pos[cr.i51]])
            extra50 = dict(objs[proto_pos[cr.i50]])
            objs.extend([extra51, extra50])

        rc, doc, out, _ = cr.run_case("red_extra_same", frame_mod=fm_extra_both_same,
                                      regenerate_report=True, use_original_report=False)
        # regenerate_report=True 会用扩展后的帧重算报告；两侧同步多一对相同帧不产生新 diff ⇒ 报告仍是原 6 条
        check_red("red_extra_pair_both_sides_same_coords_rejected_by_count_tooth",
                  rc, doc, out, must_reason="per_side_50_51_total_count_not_expected_1")
        # 附带核实独立重比确实没有因这对帧产生新 diff（证明拒绝来自我们的帧数/配对牙，不是巧合）
        re_cmp_count_ok = (doc is not None and "recomputed_diffs_mismatch_report_diffs" not in doc.get("fail_reasons", []))
        record("red_extra_pair_same_coords_actually_recompare_no_new_diff", re_cmp_count_ok,
               "fail_reasons=%r" % (doc or {}).get("fail_reasons"))

        # ---------- 红牙：两侧各多一对不同坐标帧 → 也拒 ----------
        def fm_extra_both_diff(side, objs, proto_pos):
            extra51 = dict(objs[proto_pos[cr.i51]], param=295, tag=660)
            extra50 = dict(objs[proto_pos[cr.i50]], param=295, tag=660)
            objs.extend([extra51, extra50])

        rc, doc, out, _ = cr.run_case("red_extra_diffpos", frame_mod=fm_extra_both_diff,
                                      use_original_report=True)
        check_red("red_extra_pair_both_sides_diff_pos_FAIL", rc, doc, out)

        # ---------- 红牙：只在一侧多一条 ident=50 → 两侧帧总数不等 FAIL ----------
        def fm_extra_one_side(side, objs, proto_pos):
            if side == "csharp":
                objs.append(dict(objs[proto_pos[cr.i50]]))

        rc, doc, out, _ = cr.run_case("red_extra_one", frame_mod=fm_extra_one_side,
                                      use_original_report=True)
        check_red("red_one_side_extra_50_count_mismatch_FAIL", rc, doc, out,
                  must_reason="ident_50_or_51_count_unequal_across_sides")

        # ---------- 红牙：改 series/Dir 使两侧 50 帧 series 不同 → FAIL ----------
        def fm_series(side, objs, proto_pos):
            if side == "csharp":
                objs[proto_pos[cr.i50]]["series"] = 7

        rc, doc, out, _ = cr.run_case("red_series", frame_mod=fm_series, use_original_report=True)
        check_red("red_series_dir_mismatch_FAIL", rc, doc, out)

        # ---------- 红牙：DB 某侧 CX 改 1 但保留 report 原样 → FAIL ----------
        def dbm_cx_plus1(side, db_dir, key):
            if side == "csharp":
                edit_characters(db_dir, key, new_cx="291")

        rc, doc, out, _ = cr.run_case("red_db_cx_1", db_mod=dbm_cx_plus1, use_original_report=True)
        check_red("red_db_cx_changed_report_untouched_FAIL", rc, doc, out,
                  must_reason="recomputed_diffs_mismatch_report_diffs")

        # ---------- 红牙：DB 某侧 CX 改且 report 也重算（闭集仍过）→ 交叉核对 DB!=帧落点拒 ----------
        rc, doc, out, _ = cr.run_case("red_db_cx_re", db_mod=dbm_cx_plus1, regenerate_report=True)
        check_red("red_db_cx_mismatch_frame_landing_even_if_report_regenerated",
                  rc, doc, out, must_reason="db_cx_cy_not_equal_frame_landing")

        # ---------- 红牙：report diffs 删 1 条 / 加 1 条 → FAIL ----------
        rc, doc, out, _ = cr.run_case("red_rep_minus", report_mod=lambda r: (dict(r, diffs=r["diffs"][:5])),
                                      use_original_report=True)
        check_red("red_report_remove_one_diff_FAIL", rc, doc, out)

        rc, doc, out, _ = cr.run_case(
            "red_rep_plus",
            report_mod=lambda r: (dict(r, diffs=r["diffs"] + [dict(r["diffs"][0])])),
            use_original_report=True)
        check_red("red_report_add_one_diff_FAIL", rc, doc, out)

        # ---------- 红牙：report 帧差 oracle/rust 值对调（手改报告）→ FAIL ----------
        def mod_swap(r):
            r2 = dict(r)
            ds = [dict(d) for d in r["diffs"]]
            d0 = ds[0]
            ds[0] = dict(d0, oracle=d0["rust"], rust=d0["oracle"])
            r2["diffs"] = ds
            return r2

        rc, doc, out, _ = cr.run_case("red_swap", report_mod=mod_swap, use_original_report=True)
        check_red("red_report_frame_oracle_rust_swapped_FAIL", rc, doc, out)

        # ---------- 红牙：undecidable 非空 → FAIL ----------
        rc, doc, out, _ = cr.run_case(
            "red_undec",
            report_mod=lambda r: dict(r, undecidable=[{"source": "frame", "kind": "injected"}]),
            use_original_report=True)
        check_red("red_report_undecidable_nonempty_FAIL", rc, doc, out, must_reason="undecidable_nonempty")

        # ---------- 保护牙 1：--out 指向已存在文件 → rc=2 且原内容不变 ----------
        exist_out = os.path.join(root, "existing-out.json")
        open(exist_out, "wb").write(b'{"sentinel": true}\n')
        exist_sha = sha256_file(exist_out)
        # 复用 pos_A 的输入路径直接起 CLI
        base_a = os.path.join(root, "pos_A")
        mw_p = os.path.join(base_a, "map-walk.json")
        rc_ex = subprocess.run([
            sys.executable, "-I", "-B", TOOL,
            "--report", os.path.join(base_a, "report.json"),
            "--csharp-frames", os.path.join(base_a, "csharp", "frames.ndjson"),
            "--rust-frames", os.path.join(base_a, "rust", "frames.ndjson"),
            "--csharp-db", os.path.join(base_a, "csharp", "db"),
            "--rust-db", os.path.join(base_a, "rust", "db"),
            "--map-walk", mw_p, "--start-x", "292", "--start-y", "666",
            "--rules", args.rules, "--out", exist_out, "--home-x", "839", "--home-y", "668",
        ], capture_output=True, text=True).returncode
        record("protect_out_already_exists_rc2_untouched",
               rc_ex == 2 and sha256_file(exist_out) == exist_sha, "rc=%r" % rc_ex)

        # ---------- 保护牙 2：--out 路径是指向输入 report 副本的硬链接 → rc=2 且原 sha 不变 ----------
        hardlink_path = os.path.join(root, "hardlink-to-report.json")
        rep_copy_a = os.path.join(base_a, "report.json")
        sha_rep_before = sha256_file(rep_copy_a)
        os.link(rep_copy_a, hardlink_path)
        hl_sha_before = sha256_file(hardlink_path)
        rc_hl = subprocess.run([
            sys.executable, "-I", "-B", TOOL,
            "--report", rep_copy_a,
            "--csharp-frames", os.path.join(base_a, "csharp", "frames.ndjson"),
            "--rust-frames", os.path.join(base_a, "rust", "frames.ndjson"),
            "--csharp-db", os.path.join(base_a, "csharp", "db"),
            "--rust-db", os.path.join(base_a, "rust", "db"),
            "--map-walk", mw_p, "--start-x", "292", "--start-y", "666",
            "--rules", args.rules, "--out", hardlink_path, "--home-x", "839", "--home-y", "668",
        ], capture_output=True, text=True).returncode
        record("protect_out_hardlink_to_input_rc2_unchanged",
               rc_hl == 2 and sha256_file(rep_copy_a) == sha_rep_before and sha256_file(hardlink_path) == hl_sha_before,
               "rc=%r" % rc_hl)

        # ---------- 保护牙 3：--out 与 --report realpath 相同（含 .. 别名路径）→ rc=2 且 sha 不变 ----------
        realpath_alias = os.path.join(base_a, "csharp", "..", "report.json")
        rc_rp = subprocess.run([
            sys.executable, "-I", "-B", TOOL,
            "--report", rep_copy_a,
            "--csharp-frames", os.path.join(base_a, "csharp", "frames.ndjson"),
            "--rust-frames", os.path.join(base_a, "rust", "frames.ndjson"),
            "--csharp-db", os.path.join(base_a, "csharp", "db"),
            "--rust-db", os.path.join(base_a, "rust", "db"),
            "--map-walk", mw_p, "--start-x", "292", "--start-y", "666",
            "--rules", args.rules, "--out", realpath_alias, "--home-x", "839", "--home-y", "668",
        ], capture_output=True, text=True).returncode
        record("protect_out_same_realpath_as_report_rc2_unchanged",
               rc_rp == 2 and sha256_file(rep_copy_a) == sha_rep_before, "rc=%r" % rc_rp)

        # ---------- 保护牙 4：--out 原本不存在但 realpath 等于某个输入（如符号链接指向输入）→ rc=2 ----------
        symlink_out = os.path.join(root, "symlink-to-mapwalk.json")
        os.symlink(mw_p, symlink_out)
        mw_sha_before = sha256_file(mw_p)
        rc_sl = subprocess.run([
            sys.executable, "-I", "-B", TOOL,
            "--report", rep_copy_a,
            "--csharp-frames", os.path.join(base_a, "csharp", "frames.ndjson"),
            "--rust-frames", os.path.join(base_a, "rust", "frames.ndjson"),
            "--csharp-db", os.path.join(base_a, "csharp", "db"),
            "--rust-db", os.path.join(base_a, "rust", "db"),
            "--map-walk", mw_p, "--start-x", "292", "--start-y", "666",
            "--rules", args.rules, "--out", symlink_out, "--home-x", "839", "--home-y", "668",
        ], capture_output=True, text=True).returncode
        record("protect_out_symlink_to_input_rc2_unchanged",
               rc_sl == 2 and sha256_file(mw_p) == mw_sha_before, "rc=%r" % rc_sl)

        # ---------- 重跑确定性牙：相同参数换两个新 --out 路径 → 输出字节完全一致 ----------
        outs = []
        for k in (1, 2):
            op = os.path.join(root, "repeat-out-%d.json" % k)
            r = subprocess.run([
                sys.executable, "-I", "-B", TOOL,
                "--report", rep_copy_a,
                "--csharp-frames", os.path.join(base_a, "csharp", "frames.ndjson"),
                "--rust-frames", os.path.join(base_a, "rust", "frames.ndjson"),
                "--csharp-db", os.path.join(base_a, "csharp", "db"),
                "--rust-db", os.path.join(base_a, "rust", "db"),
                "--map-walk", mw_p, "--start-x", "292", "--start-y", "666",
                "--rules", args.rules, "--out", op, "--home-x", "839", "--home-y", "668",
            ], capture_output=True, text=True)
            outs.append((r.returncode, open(op, "rb").read() if os.path.isfile(op) else b""))
        record("rerun_two_distinct_out_paths_identical_bytes",
               outs[0][0] == 0 and outs[1][0] == 0 and outs[0][1] == outs[1][1] and len(outs[0][1]) > 0)

    # 原始证据零改动终检
    orig_shas_after = {p: sha256_file(p) for p in evidence_files}
    ok_orig = (orig_shas_before == orig_shas_after
               and sha256_file(args.map0) == map0_sha_before
               and sha256_file(args.rules) == rules_sha_before)
    record("all_original_evidence_and_map0_rules_sha_unchanged", ok_orig)

    failed = [r for r in results if not r[1]]
    total = len(results)
    print("selftest_t232_shift_invariant: %s (%d/%d passed)" % ("OK" if not failed else "FAILED", total - len(failed), total))
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())
