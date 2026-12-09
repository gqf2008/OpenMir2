#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""zone_mapframe_rig.py — 两区换图帧窗口装置（离线组装 + 窗口实跑）。

卡 `openmir2-zonek-mapframe-window-rig`。目标：为卡 `zonek-map-change-frame-degraded`
（R）产出可复跑的窗口证据——**同一张源图 S 分别归区 0 / 区 1**，同一角色、同一落点、
同一条 MapRoute 触发换图；抓两臂 S2C 换图簇（633→634→766→54），归一 `recog`
（634 的 ActorId）后逐字节/逐字段 diff；并从 `MIR2_TICK_PROFILE` TSV 读
`move_map_change_unsupported` 判「窗口内恒 0」。

子命令：
  pick     — 离线：解析 MapInfo 路线 + .map 可走格，选出 S/落点/路线，经
             `zone_slice_layout.py` 生成两臂 `MIR2_ZONES` 布局串（缺工具时 fail-closed，
             除非显式 `--allow-layout-fallback` 并留下标记）。
  scenario — 离线：由 pick 结果生成 probe 场景 JSON（走一格 + 原地转身触发换图）。
  diff     — 离线：两臂 frames.ndjson 的换图簇归一 recog 后逐字节/逐字段比对。
  counters — 离线：读 TICKPROF/PERF TSV，判定窗口内 `move_map_change_unsupported` 恒 0。
  capture  — **WINDOW-ONLY**：组装/执行起栈→摆位→probe→收栈命令；默认只打印计划，
             `--apply` 才实跑（独占窗口、标准端口口径见 runbook）。
  --selftest — 全部离线自检（合成 MapInfo/.map/frames/TSV + stub layout 工具）。

不变量（fail-closed）：
  * 不起栈的路径（pick/scenario/diff/counters）绝不读网络、绝不占端口；
  * capture 无 `--apply` 时零副作用；
  * 任何缺失输入/形状不符 ⇒ rc=2 + 明确原因，不猜、不静默跳过。
"""
import argparse
import json
import os
import shlex
import socket
import struct
import subprocess
import sys
import tempfile

MAP_HEADER_BYTES = 52
CELL_BYTES = 12
# 与 Rust `mir2_envir::mapinfo::parse_map_routes` 三组分隔符逐字对齐：
SEP_SRC = " ,\t"
SEP_DST_MAP = " ,->\t"
SEP_DST_Y = " ,;\t"
TRANS_MAP_CLUSTER = (633, 634, 766, 54)  # SM_CLEAROBJECTS/CHANGEMAP/AREASTATE/MAPDESCRIPTION
CM_WALK = 3011
CM_TURN = 3010
DEFAULT_SLICE_TOOL = os.environ.get("MIR2_SLICE_LAYOUT") or r"E:/OPC/tools/zone_slice_layout.py"
COUNTER_COLUMN = "move_map_change_unsupported"


class RigError(Exception):
    """输入/形状错误 ⇒ rc=2（不是 FAIL 证据）。"""


def fail(msg):
    raise RigError(msg)


# ---------------------------------------------------------------- MapInfo 解析

def _get_valid_str3(line, seps):
    """HUtil32.GetValidStr3 的最小等价：跳前导分隔符，取到下一个分隔符。"""
    i = 0
    n = len(line)
    while i < n and line[i] in seps:
        i += 1
    j = i
    while j < n and line[j] not in seps:
        j += 1
    return line[i:j], line[j:]


def _atoi(s):
    s = s.strip()
    if not s:
        return 0
    try:
        return int(s, 10)
    except ValueError:
        return 0


def parse_map_routes(lines):
    """1:1 复刻 Rust `parse_map_routes`（三组不同分隔符；空行/`[`/`;` 跳过）。"""
    out = []
    for line in lines:
        if not line or line.startswith("[") or line.startswith(";"):
            continue
        src, rest = _get_valid_str3(line, SEP_SRC)
        tok, rest = _get_valid_str3(rest, SEP_SRC)
        sx = _atoi(tok)
        tok, rest = _get_valid_str3(rest, SEP_SRC)
        sy = _atoi(tok)
        dst, rest = _get_valid_str3(rest, SEP_DST_MAP)
        tok, rest = _get_valid_str3(rest, SEP_SRC)
        dx = _atoi(tok)
        tok, _ = _get_valid_str3(rest, SEP_DST_Y)
        dy = _atoi(tok)
        out.append({
            "src_map": src, "src_x": sx, "src_y": sy,
            "dst_map": dst, "dst_x": dx, "dst_y": dy,
        })
    return out


def parse_mapinfo_sections(lines):
    """`[NAME ...]` 段的图名集合（与 `mapinfo_line` 的精确名规则同口径）。"""
    names = set()
    for ln in lines:
        s = ln.strip()
        if not s.startswith("["):
            continue
        i = 1
        while i < len(s) and s[i] not in " \t]":
            i += 1
        if i > 1:
            names.add(s[1:i])
    return names


def read_text_gbk(path):
    with open(path, "rb") as f:
        return f.read().decode("gbk", "replace").splitlines()


# ---------------------------------------------------------------- .map 读取

def map_dims(path):
    size = os.path.getsize(path)
    if size < MAP_HEADER_BYTES:
        fail("Map 文件过小：%s size=%d" % (path, size))
    with open(path, "rb") as f:
        head = f.read(4)
    w = struct.unpack_from("<H", head, 0)[0]
    h = struct.unpack_from("<H", head, 2)[0]
    if w == 0 or h == 0:
        fail("Map 头宽高为 0：%s w=%d h=%d" % (path, w, h))
    want = MAP_HEADER_BYTES + w * h * CELL_BYTES
    if size < want:
        fail("Map 尺寸不足：%s size=%d want>=%d（%dx%d）" % (path, size, want, w, h))
    return w, h


def read_map_cell(path, w, h, x, y):
    if not (0 <= x < w and 0 <= y < h):
        return None
    with open(path, "rb") as f:
        f.seek(MAP_HEADER_BYTES + (x * h + y) * CELL_BYTES)
        raw = f.read(CELL_BYTES)
    if len(raw) < CELL_BYTES:
        return None
    bk, _mid, fr = struct.unpack_from("<HHH", raw, 0)
    return {"bank": bk, "mid": _mid, "fr": fr,
            "walkable": not (bk & 0x8000) and not (fr & 0x8000)}


# ---------------------------------------------------------------- pick

def pick_source(args):
    envir = args.envir
    mapdir = args.mapdir
    info_path = os.path.join(envir, "MapInfo.txt")
    if not os.path.isfile(info_path):
        fail("缺 MapInfo.txt：%s" % info_path)
    lines = read_text_gbk(info_path)
    sections = parse_mapinfo_sections(lines)
    routes = parse_map_routes(lines)
    if not routes:
        fail("MapInfo.txt 没有路线行（`SRC x,y -> DST x,y`）")

    candidates = []
    for r in routes:
        src, dst = r["src_map"], r["dst_map"]
        if src == dst:
            continue  # 自环在游戏内是原地传送，帧面不等价于 EnterAnotherMap，跳过
        if src not in sections or dst not in sections:
            continue
        src_map_file = os.path.join(mapdir, src + ".map")
        dst_map_file = os.path.join(mapdir, dst + ".map")
        if not (os.path.isfile(src_map_file) and os.path.isfile(dst_map_file)):
            continue
        if args.map and src != args.map:
            continue
        w, h = map_dims(src_map_file)
        if not (0 <= r["src_x"] < w and 0 <= r["src_y"] < h):
            continue
        cell = read_map_cell(src_map_file, w, h, r["src_x"], r["src_y"])
        if not cell or not cell["walkable"]:
            continue
        dw, dh = map_dims(dst_map_file)
        dcell = read_map_cell(dst_map_file, dw, dh, r["dst_x"], r["dst_y"])
        if not dcell or not dcell["walkable"]:
            continue
        # 触发形态 (a)：placement 直接放路线格本身，只发 CM_TURN（转身→walk_route_check）。
        # 走位触发会先换图并回 SM_MOVEFAIL(28)（旧图请求格 vs 新图落点），且 walk-then-turn
        # 互斥（簇在走位步已到）⇒ 不采用。
        candidates.append({
            "src_map": src, "src_w": w, "src_h": h,
            "route": r,
            "dst_w": dw, "dst_h": dh,
        })
    if not candidates:
        fail("没有可用路线候选（源/目标图与格都可走、非自环、MapInfo 段齐全）")
    if args.prefer:
        prefer = [p.strip() for p in args.prefer.split(",") if p.strip()]
        ordered = sorted(candidates, key=lambda c: (
            prefer.index(c["src_map"]) if c["src_map"] in prefer else len(prefer),
            c["src_map"], c["route"]["src_x"], c["route"]["src_y"]))
        cand = ordered[0]
    else:
        cand = candidates[0]

    filler = args.filler or _pick_filler(mapdir, sections, cand["src_map"],
                                         cand["route"]["dst_map"])
    layouts = _make_layouts(args, cand, filler)
    out = {
        "format": "zone-mapframe-rig/1",
        "source": cand,
        "filler_map": filler,
        "layouts": layouts,
        "placement": {"map": cand["src_map"],
                      "x": cand["route"]["src_x"], "y": cand["route"]["src_y"]},
        "scenario_steps": _scenario_steps(cand),
        "env": {
            "MIR2_ZONES_zone0_arm": layouts["zone0_arm"]["mir2_zones"],
            "MIR2_ZONES_zone1_arm": layouts["zone1_arm"]["mir2_zones"],
            "MIR2_ZONE_SLICING": "1",
            "MIR2_ZONE_MIRROR": "1",
            "MIR2_TICK_PROFILE": "1",
        },
    }
    return out


def _pick_filler(mapdir, sections, src, dst):
    preferred = ["0", "GA0", dst, "3"]
    tried = []
    for name in preferred + sorted(sections):
        if name in tried or name == src:
            continue
        tried.append(name)
        if name in sections and os.path.isfile(os.path.join(mapdir, name + ".map")):
            return name
    fail("找不到可与 %s 组两区的填充图（MapInfo 段 + .map 文件）" % src)


def _run_slice_tool(tool, envir, mapdir, maps, out_json_path):
    if not os.path.isfile(tool):
        fail("缺 zone_slice_layout.py：%s（用 --slice-layout 指定，或 --allow-layout-fallback）" % tool)
    argv = [sys.executable, "-I", "-B", tool,
            "--envir", envir, "--mapdir", mapdir,
            "--maps", maps, "--zones", "2", "--spots-per-zone", "1",
            "--out", out_json_path]
    p = subprocess.run(argv, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                       text=True, encoding="utf-8", errors="replace")
    if p.returncode != 0:
        fail("zone_slice_layout.py rc=%d：%s%s" % (p.returncode, p.stdout.strip(), p.stderr.strip()))
    data = json.load(open(out_json_path, encoding="utf-8"))
    layout = data.get("mir2_zones")
    if not isinstance(layout, str) or not layout:
        fail("zone_slice_layout.py 输出缺 mir2_zones：%s" % out_json_path)
    return layout


def _fallback_layout(zone0_map, zone0_dims, zone1_map, zone1_dims):
    return "0:%s=0,0-%d,%d;1:%s=0,0-%d,%d" % (
        zone0_map, zone0_dims[0] - 1, zone0_dims[1] - 1,
        zone1_map, zone1_dims[0] - 1, zone1_dims[1] - 1)


def _make_layouts(args, cand, filler):
    src = cand["src_map"]
    dims = {src: (cand["src_w"], cand["src_h"]),
            filler: map_dims(os.path.join(args.mapdir, filler + ".map"))}
    tool = args.slice_layout or DEFAULT_SLICE_TOOL
    tmpdir = tempfile.mkdtemp(prefix="zone_mapframe_layout_")
    try:
        if os.path.isfile(tool):
            l0 = _run_slice_tool(tool, args.envir, args.mapdir, "%s,%s" % (src, filler),
                                 os.path.join(tmpdir, "arm_a.json"))
            l1 = _run_slice_tool(tool, args.envir, args.mapdir, "%s,%s" % (filler, src),
                                 os.path.join(tmpdir, "arm_b.json"))
            source = "zone_slice_layout.py"
        elif args.allow_layout_fallback:
            l0 = _fallback_layout(src, dims[src], filler, dims[filler])
            l1 = _fallback_layout(filler, dims[filler], src, dims[src])
            source = "fallback（调用方显式 --allow-layout-fallback）"
        else:
            fail("缺 zone_slice_layout.py（%s）；拒绝自造布局串（--allow-layout-fallback 才降级）" % tool)
    finally:
        for name in ("arm_a.json", "arm_b.json"):
            try:
                os.remove(os.path.join(tmpdir, name))
            except OSError:
                pass
        try:
            os.rmdir(tmpdir)
        except OSError:
            pass
    return {
        "source": source,
        "zone0_arm": {"mir2_zones": l0, "zone_of_S": 0,
                      "note": "S 归区 0（对照臂）"},
        "zone1_arm": {"mir2_zones": l1, "zone_of_S": 1,
                      "note": "S 归区 1（区 k 臂）"},
    }


def _scenario_steps(cand):
    r = cand["route"]
    packed = (r["src_y"] << 16) | r["src_x"]
    # 触发形态 (a)：角色**已站在路线格**（placement=路线格），只发一次原地 CM_TURN：
    # ClientChangeDir 在 Walk(RM_TURN) 前做 walk_route_check ⇒ 命中 MapRoute ⇒ 换图簇。
    # 不用 wait_for（只认步起始之后的单帧）：登录批自带 766/54，且簇与 SM_TURN/+GD 顺序
    # 不应作为触发判据；wait_idents 是累计口径（全到即可），簇的完整性交给 diff。
    return [
        {"send": {"ident": CM_TURN, "recog": packed, "param": 0, "tag": 0},
         "note": "原地转身触发 walk_route_check（placement=路线格 (%d,%d)；tag=0 为方向）"
                 % (r["src_x"], r["src_y"])},
        {"wait_idents": {"idents": [633, 634, 766, 54]},
         "timeout_ms": 8000,
         "note": "累计等换图簇四帧（633/634 只来自换图；766/54 登录批也会出现，不影响全到判据）"},
    ]


# ---------------------------------------------------------------- scenario

def gen_scenario(pick_doc, out_path):
    steps = []
    for s in pick_doc["scenario_steps"]:
        step = {}
        for k, v in s.items():
            step[k] = dict(v) if isinstance(v, dict) else v
        steps.append(step)
    doc = {
        "name": "zone_mapframe_%s" % pick_doc["source"]["src_map"],
        "description": "两区换图帧装置：源图 %s 路线 (%d,%d)->%s(%d,%d)" % (
            pick_doc["source"]["src_map"],
            pick_doc["source"]["route"]["src_x"], pick_doc["source"]["route"]["src_y"],
            pick_doc["source"]["route"]["dst_map"],
            pick_doc["source"]["route"]["dst_x"], pick_doc["source"]["route"]["dst_y"]),
        "placement": dict(pick_doc["placement"]),
        "steps": steps,
    }
    os.makedirs(os.path.dirname(os.path.abspath(out_path)), exist_ok=True)
    with open(out_path, "w", encoding="utf-8", newline="") as f:
        json.dump(doc, f, ensure_ascii=False, indent=2)
        f.write("\n")
    return doc


# ---------------------------------------------------------------- frames diff

def load_json_input(path, what):
    if not os.path.isfile(path):
        fail("缺输入文件（%s）：%s" % (what, path))
    try:
        with open(path, encoding="utf-8") as f:
            return json.load(f)
    except ValueError:
        fail("输入不是合法 JSON（%s）：%s" % (what, path))


def load_frames(path):
    if not os.path.isfile(path):
        fail("缺 frames.ndjson：%s" % path)
    rows = []
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                rows.append(json.loads(line))
            except ValueError:
                fail("frames.ndjson 有坏行：%s" % path)
    return rows


def extract_cluster(rows):
    """**以 633 为锚**向后取紧邻的 634→766→54（缺任一 ⇒ 换下一个 633；全无 ⇒ None）。

    不能按「每个 ident 首现」取：登录批（enter::apply）自带 766/54，实测在簇之前
    （真实采集第 11/12 帧），首现口径会把完美簇判成「不完整」（review 860b4c45 P1-2）。
    """
    want_tail = list(TRANS_MAP_CLUSTER[1:])
    for i, r in enumerate(rows):
        if r.get("ident") != TRANS_MAP_CLUSTER[0]:
            continue
        picked = [i]
        j = i + 1
        ok = True
        for ident in want_tail:
            k = j
            while k < len(rows) and rows[k].get("ident") != ident:
                k += 1
            if k >= len(rows):
                ok = False
                break
            picked.append(k)
            j = k + 1
        if ok:
            return [rows[k] for k in picked]
    return None


def normalize(frame):
    f = dict(frame)
    if f.get("ident") == 634:
        f["recog"] = "<actor>"
    return f


def compare_clusters(a, b):
    diffs = []
    for i, (fa, fb) in enumerate(zip(a, b)):
        na, nb = normalize(fa), normalize(fb)
        for key in ("ident", "recog", "param", "tag", "series", "body_hex", "body_len"):
            if na.get(key) != nb.get(key):
                diffs.append({"frame_index": i, "ident": na.get("ident"),
                              "field": key, "zone0": na.get(key), "zone1": nb.get(key)})
    return diffs


def diff_arms(arm0_path, arm1_path, out_path=None):
    c0 = extract_cluster(load_frames(arm0_path))
    c1 = extract_cluster(load_frames(arm1_path))
    report = {"format": "zone-mapframe-diff/1", "arm0": arm0_path, "arm1": arm1_path}
    if c0 is None or c1 is None:
        report["verdict"] = "FAIL"
        report["reason"] = "换图簇不完整：zone0=%s zone1=%s" % (
            "缺" if c0 is None else "齐", "缺" if c1 is None else "齐")
        diffs = []
    else:
        diffs = compare_clusters(c0, c1)
        report["verdict"] = "PASS" if not diffs else "FAIL"
        report["cluster_len"] = [len(c0), len(c1)]
        report["idents"] = [r["ident"] for r in c1]
    report["diffs"] = diffs
    if out_path:
        with open(out_path, "w", encoding="utf-8", newline="") as f:
            json.dump(report, f, ensure_ascii=False, indent=2)
            f.write("\n")
    return report


# ---------------------------------------------------------------- counters

def read_tsv_counter(path, column=COUNTER_COLUMN, tick_from=None, tick_to=None):
    with open(path, encoding="utf-8", errors="replace") as f:
        lines = [ln.rstrip("\n") for ln in f if ln.strip()]
    if not lines:
        fail("TSV 为空：%s" % path)
    header = lines[0].split("\t")
    if column not in header:
        fail("TSV 缺列 %s：%s" % (column, path))
    col = header.index(column)
    if "tick" not in header:
        fail("TSV 缺 tick 列：%s" % path)
    tick_col = header.index("tick")
    rows = []
    for ln in lines[1:]:
        parts = ln.split("\t")
        if len(parts) <= max(col, tick_col):
            fail("TSV 行列数不足：%s" % ln[:120])
        try:
            tick = int(parts[tick_col])
            val = int(parts[col])
        except ValueError:
            fail("TSV 非整数行：%s" % ln[:120])
        if tick_from is not None and tick < tick_from:
            continue
        if tick_to is not None and tick > tick_to:
            continue
        rows.append({"tick": tick, column: val})
    if not rows:
        fail("窗口内没有 tick 行（from=%s to=%s）：%s" % (tick_from, tick_to, path))
    return rows


def counters_verdict(rows, column=COUNTER_COLUMN):
    bad = [r for r in rows if r[column] != 0]
    return {
        "format": "zone-mapframe-counters/1",
        "column": column,
        "ticks": len(rows),
        "max": max(r[column] for r in rows),
        "nonzero": bad[:20],
        "verdict": "PASS" if not bad else "FAIL",
    }


# ---------------------------------------------------------------- capture plan

def capture_plan(args, pick_doc, scenario_path):
    d = os.path.abspath(args.out or "zone_mapframe_run")
    return {
        "env": {
            "MIR2_ZONE_SLICING": "1",
            "MIR2_ZONE_MIRROR": "1",
            "MIR2_TICK_PROFILE": "1",
            "MIR2_PERF_COUNTERS": os.path.join(d, "perf-{arm}.tsv"),
        },
        "placement": {
            # 卡 openmir2-zonek-rig-capture-placement-failure-stop：prepare_safe_login.py
            # 强制 --level/--hp/--max-hp（缺 ⇒ PREREQ_MISSING rc=2）。三参数必须有**显式来源**
            # （CLI --level/--hp/--max-hp）；缺省写成占位符，由 find_placeholders 在 --apply 前
            # fail-closed，绝不猜默认值。
            "cmd": [sys.executable, "-I", "-B", "tools/loginfixture/prepare_safe_login.py",
                    "--db", args.db or "<mir2_test_db>", "--char", args.char or "<char>",
                    "--map", pick_doc["placement"]["map"],
                    "--x", str(pick_doc["placement"]["x"]),
                    "--y", str(pick_doc["placement"]["y"]),
                    "--level", str(args.level or "<level>"),
                    "--hp", str(args.hp or "<hp>"),
                    "--max-hp", str(args.max_hp or "<max-hp>"),
                    "--yes-apply"],
        },
        "probe": {
            "cmd": [sys.executable, "-I", "-B", "tools/probe/mir2_probe.py",
                    "--login-gate", args.login_gate or "127.0.0.1:17000",
                    "--account", args.account or "<account>",
                    "--char-name", args.char or "<char>",
                    "--scenario", scenario_path,
                    "--out", os.path.join(d, "{arm}")],
        },
        "start": [args.start_cmd or
                  ("powershell -NoProfile -ExecutionPolicy Bypass -File "
                   "tools/window/start-stack-wmi.ps1 -Script tools/window/start-rust.ps1 "
                   "-ReadyPorts 15000,17000,17100,17200 -InnerArgs \"-Root <rust-root>\"")],
        "stop": [args.stop_cmd or
                 "powershell -NoProfile -ExecutionPolicy Bypass -File tools/window/stop-rust.ps1"],
        # 失败/成功统一收栈后的清理钩子（窗口临时物）；缺省空。
        "cleanup": [args.cleanup_cmd] if getattr(args, "cleanup_cmd", None) else [],
        # 收栈后端口复核清单（逗号分隔；空 = 不查）。
        "ports": _parse_ports(getattr(args, "ports", None)),
        "arms": {
            "zone0_arm": {"MIR2_ZONES": pick_doc["layouts"]["zone0_arm"]["mir2_zones"],
                          "out": os.path.join(d, "zone0_arm")},
            "zone1_arm": {"MIR2_ZONES": pick_doc["layouts"]["zone1_arm"]["mir2_zones"],
                          "out": os.path.join(d, "zone1_arm")},
        },
        "diff": {"cmd": [sys.executable, "-I", "-B", "tools/window/zone_mapframe_rig.py", "diff",
                         "--zone0", os.path.join(d, "zone0_arm", "frames.ndjson"),
                         "--zone1", os.path.join(d, "zone1_arm", "frames.ndjson"),
                         "--out", os.path.join(d, "diff.json")]},
        "counters": {"cmd": [sys.executable, "-I", "-B", "tools/window/zone_mapframe_rig.py",
                             "counters", "--tsv", os.path.join(d, "perf-zone1_arm.tsv"),
                             "--out", os.path.join(d, "counters.json")]},
    }


PLACEHOLDER_RE = __import__("re").compile(r"<[^<>]+>")


def find_placeholders(argv):
    """--apply 前扫残留占位符（<rust-root>/<mir2_test_db>/<char>/<account> 等）。"""
    leftovers = []
    for tok in argv:
        leftovers.extend(PLACEHOLDER_RE.findall(str(tok)))
    return leftovers


def _parse_ports(spec):
    """`--ports` 逗号分隔端口清单；坏值 ⇒ RigError（rc=2 + 可读报错），不是 traceback。"""
    out = []
    for tok in (spec or "").replace("，", ",").split(","):
        tok = tok.strip()
        if not tok:
            continue
        try:
            n = int(tok)
        except ValueError:
            fail("--ports 不是整数：%r（逗号分隔端口号）" % tok)
        if not 0 < n < 65536:
            fail("--ports 越界：%s（1..65535）" % tok)
        out.append(n)
    return out


def _split_step(step, arm):
    """步骤 → argv。列表里单个字符串按 shell 规则再拆（兼容 --start-cmd 字符串）。"""
    if isinstance(step, str):
        return shlex.split(step)
    argv = [str(x).replace("{arm}", arm) for x in step]
    if len(argv) == 1 and len(step) == 1 and isinstance(step[0], str):
        return shlex.split(argv[0])
    return argv


def _ports_still_up(ports):
    """收栈后复核：能连上 127.0.0.1:port 的视为仍 UP（连接探测，不 bind）。"""
    left = []
    for port in ports:
        try:
            with socket.create_connection(("127.0.0.1", int(port)), timeout=0.3):
                left.append(int(port))
        except OSError:
            pass
    return left


def run_capture(args, plan):
    """WINDOW-ONLY：两臂顺序 起栈→摆位→probe→收栈。

    失败路径（卡 openmir2-zonek-rig-capture-placement-failure-stop）：**任何**步骤 rc≠0
    ⇒ 先统一收栈（stop）+ 清理钩子（cleanup）+ 端口复核，再以 RigError 结束（rc=2）；
    绝不把栈留在窗口里，也不让两臂里的后一臂在坏状态下开跑。
    """
    # 占位符未替换 ⇒ 装置自己的 fail-closed（错误不留给 PowerShell 侧）
    probe_argv = [str(x) for x in plan["placement"]["cmd"]]
    leftovers = find_placeholders(probe_argv)
    leftovers.extend(find_placeholders([str(x) for x in plan["probe"]["cmd"]]))
    for step in list(plan["start"]) + list(plan["stop"]) + list(plan.get("cleanup") or []):
        leftovers.extend(find_placeholders([str(step)]))
    if leftovers:
        fail("--apply 前仍有占位符未替换：%s（先给 --db/--char/--account/--level/--hp/--max-hp/"
             "--start-cmd/--stop-cmd 实值）" % sorted(set(leftovers)))
    ports = list(plan.get("ports") or [])
    for arm, spec in plan["arms"].items():
        env = dict(os.environ)
        env.update({k: v for k, v in plan["env"].items()})
        env["MIR2_ZONES"] = spec["MIR2_ZONES"]
        env["MIR2_PERF_COUNTERS"] = plan["env"]["MIR2_PERF_COUNTERS"].replace("{arm}", arm)
        started = False
        primary = None
        stop_rc = None
        cleanup_rcs = []
        left = []
        try:
            steps = (("start", plan["start"]),
                     ("placement", plan["placement"]["cmd"]),
                     ("probe", plan["probe"]["cmd"]))
            for name, step in steps:
                argv = _split_step(step, arm)
                print("RUN[%s:%s]: %s" % (arm, name, " ".join(argv)))
                if name == "start":
                    started = True
                rc = subprocess.run(argv, env=env).returncode
                if rc != 0:
                    primary = RigError("capture[%s] %s 步骤 rc=%d：%s"
                                       % (arm, name, rc, " ".join(argv)))
                    break
        finally:
            # 统一收栈：成功路径也走这里（一臂一栈），失败路径绝不留栈
            if started:
                argv = _split_step(plan["stop"], arm)
                print("RUN[%s:stop]: %s" % (arm, " ".join(argv)))
                stop_rc = subprocess.run(argv, env=env).returncode
                print("STOP_RC[%s]=%d" % (arm, stop_rc))
                for step in plan.get("cleanup") or []:
                    argv = _split_step(step, arm)
                    print("RUN[%s:cleanup]: %s" % (arm, " ".join(argv)))
                    rc = subprocess.run(argv, env=env).returncode
                    cleanup_rcs.append(rc)
                    print("CLEANUP_RC[%s]=%d" % (arm, rc))
                left = _ports_still_up(ports)
                if left:
                    print("RED ports still up after stop[%s]: %s"
                          % (arm, ",".join(str(x) for x in left)))
                else:
                    print("PORTS_FREED[%s]" % arm)
        if primary is not None:
            raise primary
        if stop_rc not in (0, None):
            raise RigError("capture[%s] stop 步骤 rc=%d（栈可能未停净）" % (arm, stop_rc))
        if left:
            raise RigError("capture[%s] 收栈后端口仍 UP：%s" % (arm, ",".join(str(x) for x in left)))
        bad_cleanup = [rc for rc in cleanup_rcs if rc != 0]
        if bad_cleanup:
            # 口径：cleanup 失败不掩盖首要错误（上面 primary/stop/ports 已先判）；
            # 没有首要错误时，cleanup 非 0 自身判红。
            raise RigError("capture[%s] cleanup 步骤 rc=%s（临时物未清净）"
                           % (arm, ",".join(str(x) for x in bad_cleanup)))
    return 0


# ---------------------------------------------------------------- selftest

def _write_map(path, w, h, walkable=None):
    buf = bytearray(MAP_HEADER_BYTES + w * h * CELL_BYTES)
    struct.pack_into("<HH", buf, 0, w, h)
    for x in range(w):
        for y in range(h):
            off = MAP_HEADER_BYTES + (x * h + y) * CELL_BYTES
            bk = 0 if (walkable is None or walkable(x, y)) else 0x8000
            struct.pack_into("<HHH", buf, off, bk, 0, 0)
    with open(path, "wb") as f:
        f.write(buf)


def _stub_slice_tool(path):
    script = '''#!/usr/bin/env python3
import argparse, json
ap = argparse.ArgumentParser()
for k in ("--envir", "--mapdir", "--maps"):
    ap.add_argument(k)
ap.add_argument("--zones", type=int)
ap.add_argument("--spots-per-zone", type=int, default=1)
ap.add_argument("--out", required=True)
a = ap.parse_args()
maps = [m.strip() for m in a.maps.split(",")]
layout = ";".join("%d:%s=0,0-15,15" % (i, m) for i, m in enumerate(maps))
json.dump({"mir2_zones": layout, "zones": list(range(len(maps)))}, open(a.out, "w"))
print("STUB_OK", layout)
'''
    with open(path, "w", encoding="utf-8", newline="") as f:
        f.write(script)
    return path


def selftest():
    checks = []

    def chk(cond, name, detail=""):
        checks.append((bool(cond), name, detail))
        print("%s %s%s" % ("PASS" if cond else "FAIL", name,
                            ("（%s）" % detail) if detail and not cond else ""))

    # 1) 路线解析：三组分隔符（`->` 不能被当成目标图名）/ 注释与段行跳过
    routes = parse_map_routes([
        "[M100A 测试] SOME_FLAG",
        "; 注释",
        "",
        "M100A\t29,81\t->\tM100B\t287,282",
        "M100B 5,6 -> F002 7,8",
    ])
    chk(len(routes) == 2, "routes.count", routes)
    chk(routes[0]["dst_map"] == "M100B" and routes[0]["dst_x"] == 287 and routes[0]["dst_y"] == 282,
        "routes.tokenize_tab_arrow", routes[0])
    chk(routes[1]["src_x"] == 5 and routes[1]["dst_map"] == "F002" and routes[1]["dst_y"] == 8,
        "routes.tokenize_space", routes[1])

    tmp = tempfile.mkdtemp(prefix="zone_mapframe_selftest_")
    try:
        mapdir = os.path.join(tmp, "Map")
        envir = os.path.join(tmp, "Envir")
        os.makedirs(mapdir)
        os.makedirs(envir)
        # 16x16；S 图：只把 (5,5) 标成不可走，route 落 (6,6)，其邻格可走
        _write_map(os.path.join(mapdir, "S.map"), 16, 16,
                   walkable=lambda x, y: not (x == 5 and y == 5))
        _write_map(os.path.join(mapdir, "D.map"), 16, 16)
        _write_map(os.path.join(mapdir, "0.map"), 16, 16)
        _write_map(os.path.join(mapdir, "E.map"), 16, 16)
        with open(os.path.join(envir, "MapInfo.txt"), "w", encoding="gbk", newline="") as f:
            f.write("[S 测试图] DAY\n"
                    "[D 目标图] DAY\n"
                    "[0 填充图] DAY\n"
                    "[E 边界图] DAY\n"
                    "S	6,6	->	D	3,4\n"
                    "S	5,5	->	D	1,1\n"
                    "E	0,5	->	D	3,4\n")  # 第二条源格不可走 ⇒ 跳过；E 在边界（P2-1 回归）
        stub = _stub_slice_tool(os.path.join(tmp, "stub_slice.py"))

        import types
        A = types.SimpleNamespace(envir=envir, mapdir=mapdir, map=None, prefer=None,
                                  filler="0", slice_layout=stub,
                                  allow_layout_fallback=False)

        # 自动填充图路径（args.filler=None）也必须可跑
        A2 = types.SimpleNamespace(envir=envir, mapdir=mapdir, map=None, prefer=None,
                                   filler=None, slice_layout=stub,
                                   allow_layout_fallback=False)
        try:
            doc2 = pick_source(A2)
        except RigError as e:
            chk(False, "pick.auto_filler", str(e))
            doc2 = None
        if doc2 is not None:
            chk(doc2["filler_map"] in ("0", "D"), "pick.auto_filler", doc2["filler_map"])

        # 可走格语义直检（0x8000 位）：(5,5) 人为设障 ⇒ 不可走；(6,6) ⇒ 可走
        w0, h0 = map_dims(os.path.join(mapdir, "S.map"))
        chk(read_map_cell(os.path.join(mapdir, "S.map"), w0, h0, 5, 5)["walkable"] is False,
            "walk.at_honors_bank_bit")
        chk(read_map_cell(os.path.join(mapdir, "S.map"), w0, h0, 6, 6)["walkable"] is True,
            "walk.open_cell")

        try:
            doc = pick_source(A)
        except RigError as e:
            chk(False, "pick.main_path", str(e))
            doc = None
        if doc is None:
            raise SystemExit(2)
        chk(doc["source"]["route"]["src_x"] == 6 and doc["source"]["route"]["src_y"] == 6,
            "pick.skips_unwalkable_route", doc["source"]["route"])
        chk(doc["placement"]["map"] == "S", "pick.placement_map", doc["placement"])
        st = doc["placement"]
        # P1-1：placement 就是路线格本身（触发形态 (a)），不是邻格
        chk(st["x"] == 6 and st["y"] == 6, "pick.placement_is_route_cell", st)
        cell = read_map_cell(os.path.join(mapdir, "S.map"), 16, 16, st["x"], st["y"])
        chk(cell["walkable"], "pick.start_walkable", st)

        # P2-1 回归：源格在边界（x=0）且无需求邻格 ⇒ 仍须选得出，不得空指针
        Bnd = types.SimpleNamespace(**vars(A))
        Bnd.map = "E"
        docb = pick_source(Bnd)
        chk(docb["placement"] == {"map": "E", "x": 0, "y": 5}, "pick.boundary_route_cell",
            docb["placement"])
        chk(doc["layouts"]["zone0_arm"]["mir2_zones"].startswith("0:S="), "layout.zone0_arm",
            doc["layouts"]["zone0_arm"]["mir2_zones"])
        chk(doc["layouts"]["zone1_arm"]["mir2_zones"].startswith("0:0="), "layout.zone1_arm",
            doc["layouts"]["zone1_arm"]["mir2_zones"])
        chk(doc["layouts"]["source"] == "zone_slice_layout.py", "layout.source_via_tool")

        scen_path = os.path.join(tmp, "scen.json")
        gen_scenario(doc, scen_path)
        scen = json.load(open(scen_path, encoding="utf-8"))
        steps = scen["steps"]
        chk(scen["placement"] == doc["placement"] and len(steps) == 2,
            "scenario.shape", scen)
        chk("send" in steps[0] and steps[0]["send"]["ident"] == CM_TURN
            and "wait_for" not in steps[0], "scenario.turn_only", steps[0])
        chk("wait_idents" in steps[1]
            and steps[1]["wait_idents"]["idents"] == list(TRANS_MAP_CLUSTER)
            and steps[1].get("timeout_ms") == 8000, "scenario.wait_cluster_idents", steps[1])

        # 2) frames diff：同簇不同 ActorId ⇒ PASS；改 body ⇒ FAIL；缺簇 ⇒ FAIL
        def frame(ident, recog, body, seq):
            return {"seq": seq, "t_ms": seq, "ident": ident, "recog": recog, "param": 0,
                    "tag": 0, "series": 0, "body_len": len(body) // 2,
                    "body_hex": body, "body_sha256": "x", "frame_class": "s2c",
                    "tail": "", "raw_len": 0, "body_text": ""}

        f0 = [frame(633, 0, "", 1), frame(634, 111, "0102", 2),
              frame(766, 2, "", 3), frame(54, -1, "aabb", 4)]
        f1 = [frame(633, 0, "", 1), frame(634, 222, "0102", 2),
              frame(766, 2, "", 3), frame(54, -1, "aabb", 4)]
        p0 = os.path.join(tmp, "f0.ndjson")
        p1 = os.path.join(tmp, "f1.ndjson")
        for path, rows in ((p0, f0), (p1, f1)):
            with open(path, "w", encoding="utf-8", newline="") as f:
                for r in rows:
                    f.write(json.dumps(r) + "\n")
        rep = diff_arms(p0, p1)
        chk(rep["verdict"] == "PASS", "diff.pass_after_recog_normalize", rep)
        f1[3]["body_hex"] = "aabc"
        with open(p1, "w", encoding="utf-8", newline="") as f:
            for r in f1:
                f.write(json.dumps(r) + "\n")
        rep = diff_arms(p0, p1)
        chk(rep["verdict"] == "FAIL" and rep["diffs"], "diff.fail_on_body_mismatch", rep)
        with open(p1, "w", encoding="utf-8", newline="") as f:
            f.write(json.dumps(f1[0]) + "\n")
        rep = diff_arms(p0, p1)
        chk(rep["verdict"] == "FAIL" and "簇不完整" in rep["reason"],
            "diff.fail_incomplete_cluster", rep)

        # P1-2 回归：登录批先到 766/54（真实采集第 11/12 帧），簇按 633 锚仍须判齐
        login = [frame(766, 9, "", 1), frame(54, -2, "cc", 2)]
        pf = os.path.join(tmp, "login_prefix.ndjson")
        with open(pf, "w", encoding="utf-8", newline="") as f:
            for r in login + f0:
                f.write(json.dumps(r) + chr(10))
        # 两臂只差"登录前缀在不在"：正确实现两边都从 633 锚取同一簇 ⇒ PASS；
        # 首现口径会把登录批的 766/54 当簇头 ⇒ recog 不同 ⇒ FAIL（牙）
        rep = diff_arms(pf, p0)
        chk(rep["verdict"] == "PASS" and rep["idents"] == list(TRANS_MAP_CLUSTER),
            "diff.login_prefix_766_54_normalized", rep)

        # P2-2 回归：缺输入文件 ⇒ RigError（rc=2），不是 traceback rc=1
        missing = os.path.join(tmp, "no_such.ndjson")
        for name, fn in (("input.missing_json", lambda: load_json_input(missing, "pick")),
                         ("input.missing_frames", lambda: load_frames(missing)),
                         ("input.missing_diff_arm", lambda: diff_arms(missing, missing))):
            try:
                fn()
                chk(False, name)
            except RigError:
                chk(True, name)

        # P2-3：--apply 前占位符扫描
        left = find_placeholders(["python", "probe.py", "--db", "<mir2_test_db>",
                                  "--char", "x", "--start", "<rust-root>/target/x.exe"])
        chk("<mir2_test_db>" in left and "<rust-root>" in left, "placeholder.find", left)
        chk(find_placeholders(["python", "--db", "mir2_test_data", "--char", "x"]) == [],
            "placeholder.none")

        # 3b) CLI 错误路径（残留卡 openmir2-zonek-mapframe-rig-cli-residuals）：
        # scenario/capture 的 --pick 缺件/坏 JSON ⇒ rc=2 + 可读报错（stderr），不得 traceback
        cli = [sys.executable, "-I", "-B", os.path.abspath(__file__)]
        badjson = os.path.join(tmp, "bad_pick.json")
        with open(badjson, "w", encoding="utf-8", newline="") as f:
            f.write("{not json")
        scen_out = os.path.join(tmp, "scen_from_cli.json")
        cli_cases = [
            ("cli.scenario_missing_pick_rc2",
             cli + ["scenario", "--pick", missing, "--out", scen_out], "缺输入文件"),
            ("cli.scenario_bad_pick_json_rc2",
             cli + ["scenario", "--pick", badjson, "--out", scen_out], "不是合法 JSON"),
            ("cli.capture_missing_pick_rc2",
             cli + ["capture", "--pick", missing, "--scenario", scen_path,
                    "--out", os.path.join(tmp, "cap")], "缺输入文件"),
        ]
        for name, argv, needle in cli_cases:
            pr = subprocess.run(argv, capture_output=True, text=True)
            err = pr.stderr or ""
            chk(pr.returncode == 2 and needle in err and "Traceback" not in err,
                name, {"rc": pr.returncode, "stderr": err[-160:]})
        # PICK_OK 行标签为 pick=（旧 start= 会误读为起点/终点对）
        src_text = open(os.path.abspath(__file__), encoding="utf-8").read()
        old_needle = " start=" + "(%d,%d)"  # 拼出来，免得断言自己命中自己
        chk("pick=(%d,%d)" in src_text and old_needle not in src_text,
            "cli.pick_ok_label")

        # 3) counters
        header = "tick\tinbound_enqueued\t%s" % COUNTER_COLUMN
        ok = os.path.join(tmp, "ok.tsv")
        bad = os.path.join(tmp, "bad.tsv")
        with open(ok, "w", encoding="utf-8", newline="") as f:
            f.write(header + "\n1\t0\t0\n2\t0\t0\n")
        with open(bad, "w", encoding="utf-8", newline="") as f:
            f.write(header + "\n1\t0\t0\n2\t0\t1\n")
        r = counters_verdict(read_tsv_counter(ok))
        chk(r["verdict"] == "PASS" and r["max"] == 0, "counters.pass_zero", r)
        r = counters_verdict(read_tsv_counter(bad))
        chk(r["verdict"] == "FAIL" and r["max"] == 1, "counters.fail_nonzero", r)

        # 4) capture 计划：形状可检（不执行任何命令）
        C = types.SimpleNamespace(out=os.path.join(tmp, "run"), db=None, char=None,
                                  login_gate=None, account=None,
                                  start_cmd=None, stop_cmd=None,
                                  level=None, hp=None, max_hp=None,
                                  cleanup_cmd=None, ports=None)
        plan = capture_plan(C, doc, scen_path)
        chk(plan["arms"]["zone0_arm"]["MIR2_ZONES"].startswith("0:S="), "capture.plan_zone0")
        chk("--yes-apply" in plan["placement"]["cmd"], "capture.plan_placement")

        # 4b) 残留卡 openmir2-zonek-rig-capture-placement-failure-stop：
        # placement 三参数必须有显式来源；缺省 ⇒ 占位符 ⇒ --apply 前 fail-closed rc=2
        pc = plan["placement"]["cmd"]
        chk(all(k in pc for k in ("--level", "--hp", "--max-hp")), "capture.plan_hp_args", pc[-6:])
        left = find_placeholders(pc)
        chk("<level>" in left and "<hp>" in left and "<max-hp>" in left,
            "capture.plan_hp_placeholders", left)
        C2 = types.SimpleNamespace(**vars(C))
        C2.level, C2.hp, C2.max_hp = "1", "19", "19"
        plan2 = capture_plan(C2, doc, scen_path)
        chk(not {"<level>", "<hp>", "<max-hp>"} & set(find_placeholders(plan2["placement"]["cmd"])),
            "capture.plan_hp_explicit", plan2["placement"]["cmd"][-8:])
        chk(plan2["placement"]["cmd"][-8:][-1] == "--yes-apply"
            and "19" in plan2["placement"]["cmd"], "capture.plan_hp_values",
            plan2["placement"]["cmd"][-8:])

        # 4c) 失败路径：任一臂步骤 rc≠0 ⇒ 统一收栈（stop）/清理钩子（cleanup）/端口复核，
        # 再以 RigError 结束；后一臂不得在坏状态下开跑（停栈可观测 = marker 文件）
        def stub(rc, marker):
            return [sys.executable, "-I", "-B", "-c",
                    "import sys;open(%r,'a').write('x');sys.exit(%d)" % (marker, rc)]
        m_start = os.path.join(tmp, "m_start")
        m_place_ok = os.path.join(tmp, "m_place_ok")
        m_place_bad = os.path.join(tmp, "m_place_bad")
        m_probe = os.path.join(tmp, "m_probe")
        m_stop = os.path.join(tmp, "m_stop")
        m_clean = os.path.join(tmp, "m_clean")
        base_plan = {
            "env": {"MIR2_PERF_COUNTERS": os.path.join(tmp, "perf-{arm}.tsv")},
            "placement": {"cmd": stub(0, m_place_ok)},
            "probe": {"cmd": stub(0, m_probe)},
            "start": stub(0, m_start),
            "stop": stub(0, m_stop),
            "cleanup": [stub(0, m_clean)],
            "ports": [],
            "arms": {"a": {"MIR2_ZONES": "0:S=0,0-15,15", "out": os.path.join(tmp, "a")}},
        }
        bad_plan = json.loads(json.dumps(base_plan))
        bad_plan["placement"]["cmd"] = stub(3, m_place_bad)
        os.remove(m_stop) if os.path.exists(m_stop) else None
        try:
            run_capture(None, bad_plan)
            chk(False, "capture.fail_stops_stack")
        except RigError as e:
            chk("placement 步骤 rc=3" in str(e), "capture.fail_raises", str(e))
        chk(os.path.exists(m_stop) and os.path.exists(m_clean),
            "capture.fail_stops_stack", {"stop": os.path.exists(m_stop),
                                         "cleanup": os.path.exists(m_clean)})
        chk(not os.path.exists(m_probe), "capture.fail_skips_probe")
        ok_plan = json.loads(json.dumps(base_plan))
        if os.path.exists(m_stop):
            os.remove(m_stop)
        chk(run_capture(None, ok_plan) == 0 and os.path.exists(m_stop),
            "capture.ok_still_stops", os.path.exists(m_stop))

        # 4d) CLI：--apply 缺 level/hp/max-hp ⇒ rc=2 + 可读报错（stderr），零命令副作用
        pick_path = os.path.join(tmp, "pick_for_cli.json")
        with open(pick_path, "w", encoding="utf-8", newline="") as f:
            json.dump(doc, f, ensure_ascii=False)
        pr = subprocess.run(cli + ["capture", "--pick", pick_path, "--scenario", scen_path,
                                   "--apply"], capture_output=True, text=True)
        err = pr.stderr or ""
        chk(pr.returncode == 2 and "<level>" in err and "<hp>" in err
            and "--max-hp" in err and "Traceback" not in err,
            "cli.capture_missing_hp_args_rc2", {"rc": pr.returncode, "stderr": err[-200:]})

        # P2-1（47 复核退回）：端口复核支必须有牙——本地 ephemeral 监听 socket 让端口真 UP，
        # run_capture 必须抛 RigError 且 stdout 出现 RED 行；ports=[] 对照仍 0。
        import contextlib
        import io
        srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        srv.bind(("127.0.0.1", 0))
        srv.listen(1)
        live_port = srv.getsockname()[1]
        try:
            port_plan = json.loads(json.dumps(base_plan))
            port_plan["ports"] = [live_port]
            buf = io.StringIO()
            try:
                with contextlib.redirect_stdout(buf):
                    run_capture(None, port_plan)
                chk(False, "capture.fail_ports_left_up")
            except RigError as e:
                chk("端口仍 UP" in str(e)
                    and "RED ports still up after stop" in buf.getvalue(),
                    "capture.fail_ports_left_up", {"err": str(e), "out": buf.getvalue()[-240:]})
            ctl_plan = json.loads(json.dumps(base_plan))
            ctl_plan["ports"] = []
            with contextlib.redirect_stdout(io.StringIO()):
                ctl_rc = run_capture(None, ctl_plan)
            chk(ctl_rc == 0, "capture.ports_empty_ok")
        finally:
            srv.close()

        # P2-1 附：臂 1 失败 ⇒ 臂 2 不开跑（结构保证，但要测）
        two = json.loads(json.dumps(base_plan))
        two["start"] = stub(0, os.path.join(tmp, "m2_start_{arm}"))
        two["placement"]["cmd"] = stub(3, os.path.join(tmp, "m2_place_bad_{arm}"))
        two["arms"] = {"a": {"MIR2_ZONES": "0:S=0,0-15,15", "out": os.path.join(tmp, "ra")},
                       "b": {"MIR2_ZONES": "0:S=0,0-15,15", "out": os.path.join(tmp, "rb")}}
        try:
            with contextlib.redirect_stdout(io.StringIO()):
                run_capture(None, two)
            chk(False, "capture.fail_first_arm_stops_second")
        except RigError:
            pass
        chk(os.path.exists(os.path.join(tmp, "m2_start_a"))
            and not os.path.exists(os.path.join(tmp, "m2_start_b")),
            "capture.fail_first_arm_stops_second",
            {"a": os.path.exists(os.path.join(tmp, "m2_start_a")),
             "b": os.path.exists(os.path.join(tmp, "m2_start_b"))})

        # P3-2：cleanup rc≠0 —— 无首要错误时判红；有首要错误时保留首要错误
        cl_plan = json.loads(json.dumps(base_plan))
        cl_plan["cleanup"] = [stub(5, os.path.join(tmp, "m_clean_bad"))]
        try:
            with contextlib.redirect_stdout(io.StringIO()):
                run_capture(None, cl_plan)
            chk(False, "capture.cleanup_fail_red")
        except RigError as e:
            chk("cleanup 步骤 rc=5" in str(e), "capture.cleanup_fail_red", str(e))
        mix = json.loads(json.dumps(bad_plan))
        mix["cleanup"] = [stub(5, os.path.join(tmp, "m_clean_bad2"))]
        try:
            with contextlib.redirect_stdout(io.StringIO()):
                run_capture(None, mix)
            chk(False, "capture.primary_error_wins")
        except RigError as e:
            chk("placement 步骤 rc=3" in str(e) and "cleanup" not in str(e),
                "capture.primary_error_wins", str(e))

        # P3-1：--ports 坏值 ⇒ RIG_FAIL rc=2（不是 ValueError traceback rc=1）
        pr = subprocess.run(cli + ["capture", "--pick", pick_path, "--scenario", scen_path,
                                   "--ports", "x"], capture_output=True, text=True)
        err = pr.stderr or ""
        chk(pr.returncode == 2 and "--ports 不是整数" in err and "Traceback" not in err,
            "cli.capture_bad_ports_rc2", {"rc": pr.returncode, "stderr": err[-200:]})
        # P3-2（47 复核 survivor M7）：越界支必须有牙——--ports 65536 ⇒ rc=2「越界」
        pr = subprocess.run(cli + ["capture", "--pick", pick_path, "--scenario", scen_path,
                                   "--ports", "65536"], capture_output=True, text=True)
        err = pr.stderr or ""
        chk(pr.returncode == 2 and "--ports 越界" in err and "Traceback" not in err,
            "cli.capture_ports_out_of_range_rc2", {"rc": pr.returncode, "stderr": err[-200:]})
        chk(_parse_ports("17000,17100") == [17000, 17100], "ports.parse_ok")
        try:
            _parse_ports("0")
            chk(False, "ports.parse_reject_zero")
        except RigError as e:
            chk("越界" in str(e), "ports.parse_reject_zero", str(e))

        # 5) fail-closed：缺 slice 工具且未允许 fallback ⇒ 抛 RigError
        B = types.SimpleNamespace(**vars(A))
        B.slice_layout = os.path.join(tmp, "no_such_tool.py")
        B.allow_layout_fallback = False

        try:
            pick_source(B)
            chk(False, "pick.fail_closed_missing_tool")
        except RigError:
            chk(True, "pick.fail_closed_missing_tool")
    finally:
        for root, dirs, files in os.walk(tmp, topdown=False):
            for n in files:
                try:
                    os.remove(os.path.join(root, n))
                except OSError:
                    pass
            for n in dirs:
                try:
                    os.rmdir(os.path.join(root, n))
                except OSError:
                    pass
        try:
            os.rmdir(tmp)
        except OSError:
            pass

    failed = [c for c in checks if not c[0]]
    print("SELFTEST %s：%d 项，红 %d" % ("GREEN" if not failed else "RED", len(checks), len(failed)))
    return 0 if not failed else 2


# ---------------------------------------------------------------- CLI

def main(argv=None):
    ap = argparse.ArgumentParser(description="两区换图帧窗口装置（卡 openmir2-zonek-mapframe-window-rig）")
    ap.add_argument("--selftest", action="store_true", help="离线自检（不起栈、不连网）")
    sub = ap.add_subparsers(dest="cmd")

    p = sub.add_parser("pick", help="离线：选源图/落点/路线并生成两臂布局")
    p.add_argument("--envir", required=True)
    p.add_argument("--mapdir", required=True)
    p.add_argument("--map", help="只考虑该源图")
    p.add_argument("--prefer", help="优先源图，逗号分隔")
    p.add_argument("--filler", help="填充图（缺省自动选）")
    p.add_argument("--slice-layout", default=None,
                   help="zone_slice_layout.py 路径（缺省 MIR2_SLICE_LAYOUT 或 E:/OPC/tools/zone_slice_layout.py）")
    p.add_argument("--allow-layout-fallback", action="store_true",
                   help="缺工具时允许自造布局串（标记 fallback，窗口前应避免）")
    p.add_argument("--out", required=True)

    s = sub.add_parser("scenario", help="离线：由 pick 结果生成 probe 场景")
    s.add_argument("--pick", required=True)
    s.add_argument("--out", required=True)

    d = sub.add_parser("diff", help="离线：两臂换图簇 diff")
    d.add_argument("--zone0", required=True)
    d.add_argument("--zone1", required=True)
    d.add_argument("--out", default=None)

    c = sub.add_parser("counters", help="离线：TICKPROF TSV 计数判定")
    c.add_argument("--tsv", required=True)
    c.add_argument("--column", default=COUNTER_COLUMN)
    c.add_argument("--tick-from", type=int, default=None)
    c.add_argument("--tick-to", type=int, default=None)
    c.add_argument("--out", default=None)

    cap = sub.add_parser("capture", help="WINDOW-ONLY：组装/执行起栈→摆位→probe→收栈")
    cap.add_argument("--pick", required=True)
    cap.add_argument("--scenario", required=True)
    cap.add_argument("--out", default=None)
    cap.add_argument("--db", default=None)
    cap.add_argument("--char", default=None)
    cap.add_argument("--account", default=None)
    cap.add_argument("--login-gate", default=None)
    cap.add_argument("--start-cmd", default=None)
    cap.add_argument("--stop-cmd", default=None)
    cap.add_argument("--cleanup-cmd", default=None,
                     help="收栈后清理钩子（失败/成功都跑；窗口临时物）")
    cap.add_argument("--ports", default=None,
                     help="收栈后端口复核清单（逗号分隔；空 = 不查）")
    cap.add_argument("--level", default=None,
                     help="摆位角色等级（prepare_safe_login 强制；缺 ⇒ 占位符 rc=2）")
    cap.add_argument("--hp", default=None,
                     help="摆位角色 HP（>0 ⇒ 登录落记录格精确；缺 ⇒ 占位符 rc=2）")
    cap.add_argument("--max-hp", default=None,
                     help="摆位角色 MaxHP（缺 ⇒ 占位符 rc=2）")
    cap.add_argument("--apply", action="store_true", help="真正执行（缺省只打印计划）")

    args = ap.parse_args(argv)
    if args.selftest:
        return selftest()
    if not args.cmd:
        ap.print_help()
        return 2
    try:
        if args.cmd == "pick":
            doc = pick_source(args)
            with open(args.out, "w", encoding="utf-8", newline="") as f:
                json.dump(doc, f, ensure_ascii=False, indent=2)
                f.write("\n")
            print("PICK_OK src=%s route=(%d,%d)->%s(%d,%d) pick=(%d,%d) layout_source=%s" % (
                doc["source"]["src_map"],
                doc["source"]["route"]["src_x"], doc["source"]["route"]["src_y"],
                doc["source"]["route"]["dst_map"],
                doc["source"]["route"]["dst_x"], doc["source"]["route"]["dst_y"],
                doc["placement"]["x"], doc["placement"]["y"],
                doc["layouts"]["source"]))
            return 0
        if args.cmd == "scenario":
            doc = load_json_input(args.pick, "--pick")
            gen_scenario(doc, args.out)
            print("SCENARIO_OK %s" % os.path.abspath(args.out))
            return 0
        if args.cmd == "diff":
            rep = diff_arms(args.zone0, args.zone1, args.out)
            print("DIFF_%s diffs=%d" % (rep["verdict"], len(rep.get("diffs", []))))
            if rep.get("reason"):
                print("REASON: %s" % rep["reason"])
            return 0 if rep["verdict"] == "PASS" else 2
        if args.cmd == "counters":
            rows = read_tsv_counter(args.tsv, args.column, args.tick_from, args.tick_to)
            rep = counters_verdict(rows, args.column)
            if args.out:
                with open(args.out, "w", encoding="utf-8", newline="") as f:
                    json.dump(rep, f, ensure_ascii=False, indent=2)
                    f.write("\n")
            print("COUNTERS_%s ticks=%d max=%d" % (rep["verdict"], rep["ticks"], rep["max"]))
            return 0 if rep["verdict"] == "PASS" else 2
        if args.cmd == "capture":
            doc = load_json_input(args.pick, "--pick")
            plan = capture_plan(args, doc, os.path.abspath(args.scenario))
            if not args.apply:
                print(json.dumps(plan, ensure_ascii=False, indent=2))
                print("CAPTURE_PLAN_ONLY（未加 --apply，零副作用）")
                return 0
            return run_capture(args, plan)
    except RigError as e:
        print("RIG_FAIL: %s" % e, file=sys.stderr)
        return 2
    return 2


if __name__ == "__main__":
    sys.exit(main())
