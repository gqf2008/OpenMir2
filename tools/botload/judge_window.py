#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""judge_window.py — 窗口 A（map-handoff F8 双客户端 + ack 次序）判据。

来源（2026-12-10 入仓，卡 `openmir2-map-handoff-failure-arm-injection`）：
  E:/UserTemp/windowA-package/scripts/judge_window.py（f2 槽 A 窗口包基线，
  sha256 4ee3d61eeb9db01bb3195a875b501db126a2a6dce126485664c5de4ebfeb8309）。
  入仓时唯一改动 = fail 模式升级（`--injection route` 注入判据 + `--expect-pos` 位置核对
  + `--logs` 五段阶段归因 + selftest 牙）；open / default-off 两模式逐字未动。

输入：一次 run 的 capture.jsonl（GoldenExport 产物，每行一帧：
      dir/port/conn/ident/recog/param/tag/series/body_len/body_sha256/ts_ms/raw_hex）。

三种模式（与 EXEC-SHEET 的三臂一一对应）：
  open         开臂（MIR2_MAP_HANDOFF=1）
               A0 场景锚：since 之后出现 633 簇起点（否则 PREREQ「0 offer/未跨界」）
               A1 帧序：触发 CM_WALK(3011/3013) 之后、簇之前**不得有 +GD**；
                        簇（633→634[→766→54→11029][→801]）之后必须有 +GD，
                        且该 +GD 必须早于**下一条**走位命令（否则可能是下一命令的 ack，不能作证）
               A2 观察者收 post_moves：非 mover 的 16320 s2c 连接在簇之后收到
                        mover actor 的 SM_WALK(11)/SM_RUN(13)，格 = --land
               A3 本人不收（include_self=false）：mover 自己的连接上不得出现该 actor 在 --land 的移动帧
               A4 +GD 时延：簇末帧 → 簇后首条 +GD，≤ --ack-max-ms（默认 600ms=3 tick 容一格回塞；2 tick=400ms 另记 delay_le_2tick）
               A5 服务端五段日志：offer/prepared/released/committed/submitted 各 ≥1，失败行 0
                    （--logs 由 run_arm.ps1 抽面；缺 ⇒ A5 UNJUDGEABLE，不冒充 PASS）
  default-off  默认关臂（MIR2_MAP_HANDOFF 未设，区/切片/镜像照开）
               D1 窗口内无 633/634（关臂不换图）
               D2 触发步被拒：触发 CM_WALK 之后收到 SM_MOVEFAIL(28)，该命令窗口内无 +GD
               D3 与 4l 基线逐帧等价（--baseline-capture）：触发前 1s~触发后 4s 的
                    (dir,ident,param,tag,series,body_sha256) 序列完全相同（recog 归一为 <actor>）。
                    基线缺 ⇒ D3 UNJUDGEABLE（不冒充 PASS）。
  fail         失败臂观测（卡面明确不预设「冻结期重发 ⇒ 28 可能让客户端回滚本步」）
               F1 冻结期（触发命令 → 簇/+GD）内是否出现 CM_WALK 重发；
                  有重发 ⇒ 要求其后 1s 内出现 28，并记录 28 载荷与重发目标；
                  无重发 ⇒ UNJUDGEABLE（自然窗口不可达，见 SCENARIO.md「失败臂可达性」）。
               `--injection route`（卡 openmir2-map-handoff-failure-arm-injection）：
                  服务端置 MIR2_MAP_HANDOFF_TEST_FAIL=route 后，失败臂必达 ⇒ 判据升级为
                  F1 必见 28 / F2 28 的 (param,tag) == --expect-pos（走前格）/ F3 命令窗内无 +GD /
                  F4 触发后无换图簇（commit 前失败）/ F5 五段日志（offer≥1、failure≥1，
                  prepared/released/committed/submitted 全 0 ⇒ 注入点在 offer 之后、prepared 之前）。
                  缺任一 ⇒ RED；缺 --expect-pos 或 --logs ⇒ UNJUDGEABLE（不冒充 PASS）。
                  未给 --injection ⇒ 保持上面「无重发 ⇒ UNJUDGEABLE」的自然口径。

退出码：0 = 全部判据 PASS；1 = 有判据 RED；2 = PREREQ/UNJUDGEABLE（场景未发生或证据缺行，不是通过）。
自测：python -I -B judge_window.py --selftest（合成正例+反例，逐条按期望红/绿）。
"""
import argparse
import json
import sys

PORT = 16320
CLUSTER_HEAD = (633, 634)
CLUSTER_TAIL = (766, 54, 11029)
MOVE_ACTS = (11, 13)          # SM_WALK / SM_RUN（s2c）
CM_WALK = 3011                # CM_WALK（s2c 侧 CM_RUN=3013）
CM_RUN = 3013
SM_MOVEFAIL = 28
SM_SPACEMOVE_SHOW = 801
GD = "+GD"


def _int(v, d=0):
    try:
        if v is None:
            return d
        return int(v)
    except (TypeError, ValueError):
        return d


def _raw(r):
    h = str(r.get("raw_hex") or "")
    if not h:
        return b""
    try:
        return bytes.fromhex(h)
    except ValueError:
        return b""


def _ascii(r):
    return _raw(r).decode("ascii", "ignore")


def is_gd(r):
    return GD in _ascii(r) or GD in str(r.get("ascii", ""))


def load_rows(path):
    out = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if line:
                out.append(json.loads(line))
    return out


def _ts(r):
    return _int(r.get("ts_ms"), 0)


def _seq(r):
    return _int(r.get("seq"), 0)


def s2c(rows):
    return [r for r in rows if _int(r.get("port"), -1) == PORT and r.get("dir") == "s2c"]


def c2s(rows):
    return [r for r in rows if _int(r.get("port"), -1) == PORT and r.get("dir") == "c2s"]


def after(rows, since_ms):
    return [r for r in rows if _ts(r) >= since_ms]


def _ordered(rows, idents):
    """rows 中按出现序依次包含 idents；返回命中的行或 None。"""
    hit, j = [], 0
    for r in rows:
        if j < len(idents) and _int(r.get("ident"), -1) == idents[j]:
            hit.append(r)
            j += 1
    return hit if j == len(idents) else None


def _fmt_ts(ts):
    return None if not ts else ts


def _crit(criteria, name, ok, **detail):
    d = {"ok": ok}
    d.update(detail)
    criteria[name] = d
    return ok


def _find_cluster(mover_rows):
    """在 mover 行序列里找 633→634（同簇尽量紧邻），返回 (cluster_rows, actor_id, error)。"""
    idx = None
    for i, r in enumerate(mover_rows):
        if _int(r.get("ident"), -1) == 633:
            idx = i
            break
    if idx is None:
        return None, None, "since 之后 mover 连接无 633 ⇒ 未换图"
    head = [mover_rows[idx]]
    j = idx + 1
    while j < len(mover_rows) and _int(mover_rows[j].get("ident"), -1) != 634:
        if _int(mover_rows[j].get("ident"), -1) == 633:
            return None, None, "633 之后未紧跟 634（出现第二个 633）"
        j += 1
    if j >= len(mover_rows):
        return None, None, "633 之后无 634"
    head.append(mover_rows[j])
    actor = _int(mover_rows[j].get("recog"), -1)
    # 可选尾帧 766/54/11029（有序，不要求紧邻）与 801（任意位置，记录）
    tail = _ordered(mover_rows[j + 1:], list(CLUSTER_TAIL))
    cluster = list(head) + (tail if tail else [])
    show = next((r for r in mover_rows[j + 1:] if _int(r.get("ident"), -1) == SM_SPACEMOVE_SHOW), None)
    return cluster, actor, show


def _trigger_group(gate, commands, conn, cluster_ts):
    """簇前最后一条「命令组」：组 = 相邻 CM_WALK 间隔 ≤1500ms 且两者之间无 +GD/28。
    冻结期重发会形成同一组；返回 (触发命令行, 重发行列表)。"""
    cmds = [r for r in commands
            if r.get("conn") == conn and _int(r.get("ident"), -1) in (CM_WALK, CM_RUN)
            and (cluster_ts is None or _ts(r) <= cluster_ts)]
    cmds.sort(key=lambda r: (_ts(r), _seq(r)))
    if not cmds:
        return None, []
    groups = [[cmds[0]]]
    for r in cmds[1:]:
        prev = groups[-1][-1]
        ack_between = any(
            x.get("conn") == conn
            and (_int(x.get("ident"), -1) == SM_MOVEFAIL or is_gd(x))
            and _ts(prev) < _ts(x) <= _ts(r)
            for x in gate)
        if _ts(r) - _ts(prev) > 1500 or ack_between:
            groups.append([r])
        else:
            groups[-1].append(r)
    return groups[-1][0], groups[-1][1:]


def judge_open(rows, since, land, logs=None, ack_max_ms=600):
    res = {"mode": "open", "since_ts": since, "land": list(land), "criteria": {}, "evidence": {}}
    gate = sorted(after(s2c(rows), since), key=lambda r: (_ts(r), _seq(r)))
    commands = sorted(after(c2s(rows), since), key=lambda r: (_ts(r), _seq(r)))
    if not gate:
        return 2, dict(res, error="捕获缺 16320 s2c 行（空/截断）")
    hits = [r for r in gate if _int(r.get("ident"), -1) == 633]
    if not hits:
        return 2, dict(res, error="窗口内无 633 ⇒ 场景未发生（0 offer / mover 未跨界）；不得按 PASS 记账")
    mover_conn = hits[0].get("conn")
    mover_rows = [r for r in gate if r.get("conn") == mover_conn]
    cluster, actor, show_or_err = _find_cluster(mover_rows)
    if cluster is None:
        return 1, dict(res, error="A0 簇不完整：" + str(show_or_err), mover_conn=mover_conn)
    cluster_ts = _ts(cluster[0])
    cluster_end = max(_ts(r) for r in cluster)
    res["mover_conn"] = mover_conn
    res["actor"] = actor
    _crit(res["criteria"], "A0_cluster", True,
          idents=[_int(r.get("ident")) for r in cluster],
          ts_ms=[_ts(r) for r in cluster],
          show_801=(_int(show_or_err.get("ident")) == SM_SPACEMOVE_SHOW) if show_or_err else False,
          show_801_ts_ms=_fmt_ts(_ts(show_or_err)) if show_or_err else None)
    if show_or_err is None:
        res["evidence"]["801_absent_by_design"] = (
            "route 触发（MapHandoffTrigger::Route）的 intent.space_move_show = None"
            "（world.rs note_map_handoff_intent_for 调用点传 None）⇒ commit 换图事件不带 801；"
            "801 只在 space_move_show=Some(false) 的 switch_map_space 路径出现。")
    # 触发命令：簇前最后一个「命令组」的首条 CM_WALK（组内的后续 = 冻结期重发）
    trig, resends_during_freeze = _trigger_group(gate, commands, mover_conn, cluster_ts)
    if trig is None:
        return 2, dict(res, error="簇前找不到触发 CM_WALK/CM_RUN（捕获截断，无法锚定 ack 窗口）")
    trig_ts = _ts(trig)
    res["evidence"]["trigger_cm_walk"] = {"ts_ms": trig_ts, "ident": _int(trig.get("ident")),
                                          "conn": trig.get("conn")}
    res["evidence"]["resends_before_cluster"] = [
        {"ts_ms": _ts(r), "ident": _int(r.get("ident")), "param": _int(r.get("param")),
         "tag": _int(r.get("tag"))} for r in resends_during_freeze]
    # A1：簇前不得有 +GD；簇后必须有 +GD 且早于下一条走位命令。
    # 同 tick 合帧（簇帧与 +GD 同一 TCP 段、ts 相同）必须按 seq 定序，不能按 ts 判先后。
    def _key(r):
        return (_ts(r), _seq(r))
    trig_key = _key(trig)
    head_key = _key(cluster[0])
    cluster_key = max(_key(r) for r in cluster)
    ack_before = [r for r in mover_rows
                  if is_gd(r) and trig_key < _key(r) < head_key]
    next_cmd = None
    for r in commands:
        if (r.get("conn") == mover_conn and _int(r.get("ident"), -1) in (CM_WALK, CM_RUN)
                and _key(r) > cluster_key):
            next_cmd = r
            break
    ack_after = [r for r in mover_rows
                 if is_gd(r) and _key(r) >= cluster_key
                 and (next_cmd is None or _key(r) < _key(next_cmd))]
    delay_ms = (min(_ts(r) for r in ack_after) - cluster_end) if ack_after else None
    a1_ok = (not ack_before) and bool(ack_after)
    _crit(res["criteria"], "A1_ack_order", a1_ok,
          gd_before_cluster=[{"ts_ms": _ts(r), "plain": _ascii(r)[:40]} for r in ack_before],
          gd_after_cluster=[{"ts_ms": _ts(r), "plain": _ascii(r)[:40]} for r in ack_after],
          next_move_cmd_ts=_fmt_ts(_ts(next_cmd)) if next_cmd else None,
          rule="触发命令之后、簇之前无 +GD；簇之后有 +GD 且早于下一条走位命令")
    _crit(res["criteria"], "A4_ack_delay", (delay_ms is not None and delay_ms <= ack_max_ms),
          delay_ms=delay_ms, max_ms=ack_max_ms, delay_le_2tick=(delay_ms is not None and delay_ms <= 400),
          cluster_end_ts=cluster_end)
    # A2：观察者收 post_moves
    observed = []
    for r in gate:
        if r.get("conn") == mover_conn:
            continue
        if _int(r.get("ident"), -1) not in MOVE_ACTS:
            continue
        if _int(r.get("recog"), -1) != actor:
            continue
        if _int(r.get("param"), -1) != land[0] or _int(r.get("tag"), -1) != land[1]:
            continue
        if _ts(r) >= cluster_ts:
            observed.append(r)
    # 观察者缺席（窗口内除 mover 外无任何 s2c 连接）⇒ UNJUDGEABLE；连上但无落点帧 ⇒ RED。
    obs_present = sorted({r.get("conn") for r in gate if r.get("conn") != mover_conn})
    a2_ok = True if observed else (None if not obs_present else False)
    _crit(res["criteria"], "A2_observer_post_move", a2_ok,
          hits=len(observed),
          observer_conns=sorted({r.get("conn") for r in observed}),
          observer_conns_present=obs_present,
          land_expect=list(land),
          rule="present=[] ⇒ UNJUDGEABLE（观察者未连上）；present 非空但无该 actor 落点帧 ⇒ RED")
    if observed:
        r = observed[0]
        res["evidence"]["post_move_frame"] = {
            "conn": r.get("conn"), "seq": r.get("seq"), "ts_ms": _ts(r),
            "ident": _int(r.get("ident")), "recog": actor,
            "param": _int(r.get("param")), "tag": _int(r.get("tag")),
            "raw_hex": r.get("raw_hex"), "body_segments": r.get("body_segments"),
        }
    # A3：本人不收（该 actor 在落点的移动帧不得出现在 mover 自己的连接上）
    self_hits = [r for r in mover_rows
                 if _int(r.get("ident"), -1) in MOVE_ACTS
                 and _int(r.get("recog"), -1) == actor
                 and _int(r.get("param"), -1) == land[0]
                 and _int(r.get("tag"), -1) == land[1]
                 and _ts(r) >= since]
    _crit(res["criteria"], "A3_mover_self_excluded", not self_hits, self_hits=len(self_hits))
    # A5：服务端日志九段
    if logs is None:
        _crit(res["criteria"], "A5_server_logs", None, detail="缺 --logs（run_arm 未抽面）⇒ UNJUDGEABLE")
    else:
        want = ["offer", "prepared", "released", "committed", "submitted"]
        counts = {k: _int(logs.get(k), 0) for k in want}
        fail = _int(logs.get("failure"), 0)
        ok = all(v >= 1 for v in counts.values()) and fail == 0
        _crit(res["criteria"], "A5_server_logs", ok, counts=counts, failure=fail)
    # 位置一致性（信息项）：簇后 mover 的第一条移动命令目标
    res["evidence"]["client_next_move_after_cluster"] = (
        None if next_cmd is None
        else {"ts_ms": _ts(next_cmd), "ident": _int(next_cmd.get("ident")),
              "param": _int(next_cmd.get("param")), "tag": _int(next_cmd.get("tag"))})
    if logs is not None:
        res["evidence"]["server_log_samples"] = logs.get("samples")
    return _verdict_rc(res)


def judge_default_off(rows, since, land, baseline_rows=None, baseline_since=None):
    res = {"mode": "default-off", "since_ts": since, "criteria": {}, "evidence": {}}
    gate = sorted(after(s2c(rows), since), key=lambda r: (_ts(r), _seq(r)))
    commands = sorted(after(c2s(rows), since), key=lambda r: (_ts(r), _seq(r)))
    if not gate:
        return 2, dict(res, error="捕获缺 16320 s2c 行（空/截断）")
    trig = None
    for r in commands:
        if _int(r.get("ident"), -1) in (CM_WALK, CM_RUN):
            trig = r
    if trig is None:
        return 2, dict(res, error="窗口内无 CM_WALK/CM_RUN（mover 未驱动）")
    mover_conn = trig.get("conn")
    trig_ts = _ts(trig)
    res["mover_conn"] = mover_conn
    # D1：关臂不换图
    clusters = [r for r in gate if _int(r.get("ident"), -1) in (633, 634)]
    _crit(res["criteria"], "D1_no_cluster", not clusters,
          cluster_rows=len(clusters))
    # D2：触发步被拒 ⇒ 同连接 28，且该命令窗口内无 +GD
    fail_rows = [r for r in gate if r.get("conn") == mover_conn
                 and _int(r.get("ident"), -1) == SM_MOVEFAIL
                 and trig_ts <= _ts(r) <= trig_ts + 5000]
    mrows = [r for r in gate if r.get("conn") == mover_conn]
    cmd_end = None
    for r in mrows:
        if is_gd(r) and _ts(r) > trig_ts:
            cmd_end = _ts(r)
            break
    ack_in_cmd = [r for r in mrows if is_gd(r) and trig_ts < _ts(r) <= trig_ts + 2000]
    _crit(res["criteria"], "D2_movefail", bool(fail_rows) and not ack_in_cmd,
          movefail=[{"ts_ms": _ts(r), "recog": _int(r.get("recog")),
                     "param": _int(r.get("param")), "tag": _int(r.get("tag"))} for r in fail_rows],
          gd_in_cmd_window=len(ack_in_cmd),
          trig_ts=trig_ts)
    # D3：与 4l 基线逐帧等价
    if baseline_rows is None or baseline_since is None:
        _crit(res["criteria"], "D3_baseline_equal", None,
              detail="缺 --baseline-capture/--baseline-since ⇒ UNJUDGEABLE（不冒充 PASS）")
    else:
        actor_cur = _actor_hint(gate, mover_conn, trig_ts)
        cur = _stream_slice(rows, since, trig_ts, mover_conn, actor_hint=actor_cur)
        base_trig = None
        for r in baseline_rows:
            if (r.get("dir") == "c2s" and _int(r.get("port"), -1) == PORT
                    and _int(r.get("ident"), -1) in (CM_WALK, CM_RUN)
                    and _ts(r) >= baseline_since):
                base_trig = r
        if base_trig is None:
            _crit(res["criteria"], "D3_baseline_equal", None, detail="基线捕获无触发命令 ⇒ UNJUDGEABLE")
        else:
            base_conn = base_trig.get("conn")
            actor_base = _actor_hint([r for r in s2c(baseline_rows)], base_conn, _ts(base_trig))
            base = _stream_slice(baseline_rows, baseline_since, _ts(base_trig), base_conn,
                                 actor_hint=actor_base)
            same = cur == base
            first = None
            if not same:
                for k in range(min(len(cur), len(base))):
                    if cur[k] != base[k]:
                        first = {"index": k, "current": cur[k], "baseline": base[k]}
                        break
                if first is None:
                    first = {"index": min(len(cur), len(base)), "len_current": len(cur), "len_baseline": len(base)}
            _crit(res["criteria"], "D3_baseline_equal", same,
                  frames_current=len(cur), frames_baseline=len(base),
                  baseline_rows=len(baseline_rows), baseline_since=baseline_since,
                  first_diff=first,
                  rule="(dir,ident,param,tag,series,body_sha256) 有序相等；recog 归一 <actor>；ts 不比较")
    return _verdict_rc(res)


def _actor_hint(gate, conn, trig_ts):
    """从 28 的 recog 或自身 SM_WALK(11) 的 recog 推角色 ActorId（跨运行不同，比较前要归一）。"""
    rows = [r for r in gate if r.get("conn") == conn and _ts(r) >= trig_ts - 1]
    for ident in (SM_MOVEFAIL, 11):
        for r in rows:
            if _int(r.get("ident"), -1) == ident and _int(r.get("recog"), -1) > 0:
                return _int(r.get("recog"), -1)
    return None


def _stream_slice(rows, since, trig_ts, conn, actor_hint=None):
    """触发前 1s ~ 触发后 4s 的帧序列（含 c2s/s2c），recog 归一化。"""
    lo, hi = trig_ts - 1000, trig_ts + 4000
    sel = [r for r in rows
           if _int(r.get("port"), -1) == PORT and r.get("conn") == conn
           and lo <= _ts(r) <= hi]
    sel.sort(key=lambda r: (_ts(r), _seq(r)))
    out = []
    for r in sel:
        if is_gd(r):
            # `+GD/<tick>` 的 tick = 开机毫秒（clock::good_tick_i32）⇒ 跨运行必不同；
            # 只比较「这里有一条 +GD」，不比载荷。
            out.append((r.get("dir"), "+GD", 0, 0, 0, "-", "<gd>"))
            continue
        recog = _int(r.get("recog"), -1)
        rec = "<actor>" if recog == actor_hint else str(recog)
        out.append((r.get("dir"), _int(r.get("ident"), -1), _int(r.get("param"), 0),
                    _int(r.get("tag"), 0), _int(r.get("series"), 0), rec,
                    str(r.get("body_sha256") or "")))
    return out


def judge_fail(rows, since, land, logs=None, injection=None, expect_pos=None, fail_window_ms=3000):
    res = {"mode": "fail", "since_ts": since, "criteria": {}, "evidence": {}}
    if injection == "route":
        return _judge_fail_route(rows, since, land, logs, expect_pos, fail_window_ms, res)
    gate = sorted(after(s2c(rows), since), key=lambda r: (_ts(r), _seq(r)))
    commands = sorted(after(c2s(rows), since), key=lambda r: (_ts(r), _seq(r)))
    if not gate:
        return 2, dict(res, error="捕获缺 16320 s2c 行")
    hits = [r for r in gate if _int(r.get("ident"), -1) == 633]
    cluster_conn = hits[0].get("conn") if hits else None
    cluster_ts = _ts(hits[0]) if hits else None
    mover_conn = cluster_conn
    if mover_conn is None:
        walks = [r for r in commands if _int(r.get("ident"), -1) in (CM_WALK, CM_RUN)]
        if not walks:
            return 2, dict(res, error="窗口内无 CM_WALK/CM_RUN")
        mover_conn = walks[-1].get("conn")
        cluster_ts = None
    trig, group_resends = _trigger_group(gate, commands, mover_conn, cluster_ts)
    if trig is None:
        return 2, dict(res, error="窗口内无 CM_WALK/CM_RUN")
    trig_ts = _ts(trig)
    ack_after = [r for r in gate if r.get("conn") == mover_conn and is_gd(r) and _ts(r) > trig_ts]
    ack_ts = _ts(ack_after[0]) if ack_after else None
    frozen_until = cluster_ts if cluster_ts else (ack_ts if ack_ts else trig_ts + 3000)
    res["mover_conn"] = mover_conn
    res["evidence"]["frozen_window"] = {"trigger_ts": trig_ts, "cluster_ts": cluster_ts, "ack_ts": ack_ts}
    resends = [r for r in group_resends
               if trig_ts < _ts(r) <= frozen_until]
    res["evidence"]["resends_during_freeze"] = [
        {"ts_ms": _ts(r), "ident": _int(r.get("ident")), "param": _int(r.get("param")), "tag": _int(r.get("tag"))}
        for r in resends]
    if not resends:
        _crit(res["criteria"], "F1_resend_28", None,
              detail="冻结期无 CM_WALK 重发 ⇒ 自然窗口观测不到「重发⇒28」；失败臂按 UNJUDGEABLE（卡面不预设）")
        return 2, res
    first = resends[0]
    fts = _ts(first)
    fails = [r for r in gate if r.get("conn") == mover_conn
             and _int(r.get("ident"), -1) == SM_MOVEFAIL and fts <= _ts(r) <= fts + 1000]
    _crit(res["criteria"], "F1_resend_28", bool(fails),
          resend={"ts_ms": fts, "ident": _int(first.get("ident")),
                  "param": _int(first.get("param")), "tag": _int(first.get("tag"))},
          movefail=[{"ts_ms": _ts(r), "recog": _int(r.get("recog")),
                     "param": _int(r.get("param")), "tag": _int(r.get("tag"))} for r in fails],
          note="位置一致性：28 载荷 (param,tag) 与服务端回滚格对比；客户端侧以 mir_flow 截图/stages 旁证")
    return _verdict_rc(res)


def _judge_fail_route(rows, since, land, logs, expect_pos, fail_window_ms, res):
    """注入失败臂（卡 openmir2-map-handoff-failure-arm-injection；`--injection route`）。

    注入给定 ⇒ 失败臂必达，判据从「无重发⇒UNJUDGEABLE」升级为：
      F1_movefail_28 触发命令后 fail_window 内、mover 连接上有 SM_MOVEFAIL(28)；
      F2_fail_pos    首个 28 的 (param,tag) == --expect-pos（走前格；缺参数 ⇒ UNJUDGEABLE）；
      F3_no_gd       触发命令 → 首个 28 之间无 +GD（失败臂不回 +GD）；
      F4_no_cluster  commit 前失败 ⇒ 触发后不得出现换图簇 633/634；
      F5_stage_logs  五段日志：offer≥1、failure≥1，prepared/released/committed/submitted 全 0
                     （注入点 = offer 之后、prepared/commit 之前；缺 --logs ⇒ UNJUDGEABLE）。
    """
    # 注入臂不看「有没有 s2c 行」：缺 28 正是要判红的情形（F1），不能早退成 UNJUDGEABLE。
    gate = sorted(after(s2c(rows), since), key=lambda r: (_ts(r), _seq(r)))
    commands = sorted(after(c2s(rows), since), key=lambda r: (_ts(r), _seq(r)))
    walks = [r for r in commands if _int(r.get("ident"), -1) in (CM_WALK, CM_RUN)]
    if not walks:
        return 2, dict(res, error="窗口内无 CM_WALK/CM_RUN（mover 未驱动）")
    trig = walks[-1]
    mover_conn = trig.get("conn")
    trig_ts = _ts(trig)
    mrows = [r for r in gate if r.get("conn") == mover_conn]
    fails = [r for r in mrows
             if _int(r.get("ident"), -1) == SM_MOVEFAIL
             and trig_ts <= _ts(r) <= trig_ts + fail_window_ms]
    res["mover_conn"] = mover_conn
    res["evidence"]["injection"] = {"env": "MIR2_MAP_HANDOFF_TEST_FAIL=route",
                                    "trigger_ts": trig_ts, "window_ms": fail_window_ms,
                                    "land": list(land)}
    _crit(res["criteria"], "F1_movefail_28", bool(fails),
          movefail=[{"ts_ms": _ts(r), "recog": _int(r.get("recog")),
                     "param": _int(r.get("param")), "tag": _int(r.get("tag"))} for r in fails],
          rule="注入=route ⇒ 触发命令后 fail_window 内必见 SM_MOVEFAIL(28)")
    first = fails[0] if fails else None
    if expect_pos is None:
        _crit(res["criteria"], "F2_fail_pos", None,
              detail="缺 --expect-pos ⇒ 28 位置无法核对（UNJUDGEABLE，不冒充 PASS）")
    else:
        got = (_int(first.get("param"), -1), _int(first.get("tag"), -1)) if first else None
        _crit(res["criteria"], "F2_fail_pos", got == tuple(expect_pos),
              expect=list(expect_pos), got=list(got) if got else None,
              rule="首个 28 的 (param,tag) == --expect-pos（走前格）")
    # 命令窗：触发命令 → 同连接下一条走位命令（没有则 fail_window 截止）；窗内不得有 +GD。
    next_cmd = next((r for r in commands
                     if r.get("conn") == mover_conn
                     and _int(r.get("ident"), -1) in (CM_WALK, CM_RUN)
                     and _ts(r) > trig_ts), None)
    win_end = _ts(next_cmd) if next_cmd else trig_ts + fail_window_ms
    gd = [r for r in mrows if is_gd(r) and trig_ts <= _ts(r) <= win_end]
    _crit(res["criteria"], "F3_no_gd", not gd,
          gd=[{"ts_ms": _ts(r), "plain": _ascii(r)[:40]} for r in gd],
          window={"from": trig_ts, "to": win_end,
                  "next_move_cmd_ts": _fmt_ts(_ts(next_cmd)) if next_cmd else None},
          rule="触发命令 → 下一条走位命令（或 fail_window 截止）之间不得有 +GD（失败臂不回 +GD）")
    clusters = [r for r in mrows
                if _int(r.get("ident"), -1) in (633, 634) and _ts(r) >= trig_ts]
    _crit(res["criteria"], "F4_no_cluster", not clusters, cluster_rows=len(clusters),
          rule="commit 前失败 ⇒ 触发后不得出现换图簇 633/634")
    if logs is None:
        _crit(res["criteria"], "F5_stage_logs", None,
              detail="缺 --logs ⇒ 注入阶段无法归因（UNJUDGEABLE）")
    else:
        zero_keys = ["prepared", "released", "committed", "submitted"]
        counts = {k: _int(logs.get(k), 0) for k in (["offer", "failure"] + zero_keys)}
        ok = (counts["offer"] >= 1 and counts["failure"] >= 1
              and all(counts[k] == 0 for k in zero_keys))
        _crit(res["criteria"], "F5_stage_logs", ok, counts=counts,
              rule="offer≥1、failure≥1 且 prepared/released/committed/submitted==0"
                   " ⇒ 注入点在 offer 之后、prepared/commit 之前")
        res["evidence"]["server_log_samples"] = logs.get("samples")
    return _verdict_rc(res)


def _verdict_rc(res):
    vals = [v.get("ok") for v in res["criteria"].values()]
    if any(v is False for v in vals):
        return 1, res
    if any(v is None for v in vals):
        return 2, res
    return 0, res


# ---------------- selftest ----------------
def _row(conn, ident, recog=0, param=0, tag=0, ts=1000, raw_hex="00", port=PORT, direction="s2c", seq=0):
    return {"kind": "frame", "dir": direction, "port": port, "conn": conn, "seq": seq,
            "ts_ms": ts, "ident": ident, "recog": recog, "param": param, "tag": tag,
            "series": 0, "body_len": 0, "body_sha256": "sha-%s-%s" % (ident, direction),
            "raw_hex": raw_hex}


def _gd(conn, ts, seq=0):
    return _row(conn, None, ts=ts, raw_hex=GD.encode().hex() + "2f", seq=seq)


def selftest():
    land = (287, 282)
    act = 278
    # open 正例
    rows = [
        _row(3, CM_WALK, ts=900, direction="c2s", param=29, tag=81, seq=1),
        _row(3, 633, ts=1000, seq=2), _row(3, 634, recog=act, param=287, tag=282, ts=1000, seq=3),
        _row(3, 766, ts=1000, seq=4), _row(3, 54, ts=1000, seq=5), _row(3, 11029, ts=1000, seq=6),
        _row(5, 11, recog=act, param=287, tag=282, ts=1001, seq=7),
        _gd(3, 1002, seq=8),
        _row(3, CM_WALK, ts=4500, direction="c2s", param=287, tag=281, seq=9),
        _row(3, 11, recog=act, param=287, tag=281, ts=4501, seq=10),
    ]
    logs = {"offer": 1, "prepared": 1, "released": 1, "committed": 1, "submitted": 1, "failure": 0}
    rc, res = judge_open(rows, 0, land, logs)
    assert rc == 0, ("open 正例应绿", rc, res)
    print("SELFTEST_CASE open_green rc=%d A1_ok=%s A4_delay=%s" % (rc, res["criteria"]["A1_ack_order"]["ok"], res["criteria"]["A4_ack_delay"].get("delay_ms")))
    # 反例：+GD 在簇前
    bad = [dict(r) for r in rows] + [_gd(3, 950, seq=11)]
    rc, res = judge_open(bad, 0, land, logs)
    assert rc == 1 and not res["criteria"]["A1_ack_order"]["ok"], ("ack 前移应红", rc)
    # 反例：观察者没连上（present=[]）⇒ UNJUDGEABLE
    bad = [r for r in rows if not (r.get("conn") == 5)]
    rc, res = judge_open(bad, 0, land, logs)
    assert rc == 2 and res["criteria"]["A2_observer_post_move"]["ok"] is None, ("观察者未连上应 UNJUDGEABLE", rc)
    print("SELFTEST_CASE open_observer_absent rc=%d A2_ok=%s" % (rc, res["criteria"]["A2_observer_post_move"]["ok"]))
    # 反例：观察者连上但无落点帧 ⇒ RED
    bad = [r for r in rows if not (r.get("conn") == 5)]
    bad += [_row(5, 11, recog=act, param=287, tag=281, ts=1001, seq=20)]
    rc, res = judge_open(bad, 0, land, logs)
    assert rc == 1 and not res["criteria"]["A2_observer_post_move"]["ok"], ("观察者缺帧应红", rc)
    print("SELFTEST_CASE open_observer_present_no_frame rc=%d A2_ok=%s present=%s" % (rc, res["criteria"]["A2_observer_post_move"]["ok"], res["criteria"]["A2_observer_post_move"].get("observer_conns_present")))
    # 反向牙：+GD 与簇同 ts，但导出 seq 在簇头之前 ⇒ A1 必须红（防换口径把真红洗绿）
    tooth = [
        _row(3, CM_WALK, ts=900, direction="c2s", param=29, tag=81, seq=1),
        _row(3, 633, ts=1000, seq=3), _row(3, 634, recog=act, param=287, tag=282, ts=1000, seq=4),
        _row(3, 766, ts=1000, seq=5), _row(3, 54, ts=1000, seq=6), _row(3, 11029, ts=1000, seq=7),
        _gd(3, 1000, seq=2),
        _row(5, 11, recog=act, param=287, tag=282, ts=1001, seq=8),
    ]
    rc, res = judge_open(tooth, 0, land, logs)
    assert rc == 1 and not res["criteria"]["A1_ack_order"]["ok"], ("同 tick 簇前 +GD 应红", rc)
    print("SELFTEST_CASE open_gd_seq_before_cluster rc=%d A1_ok=%s gd_before=%s" % (rc, res["criteria"]["A1_ack_order"]["ok"], res["criteria"]["A1_ack_order"].get("gd_before_cluster")))
    # 反例：本人收到落点移动帧
    bad = list(rows) + [_row(3, 11, recog=act, param=287, tag=282, ts=1003, seq=12)]
    rc, res = judge_open(bad, 0, land, logs)
    assert rc == 1 and not res["criteria"]["A3_mover_self_excluded"]["ok"], ("本人收帧应红", rc)
    # 反例：+GD 晚于下一条走位命令（不能证明是触发步 ack）
    bad = [_row(3, CM_WALK, ts=900, direction="c2s", param=29, tag=81, seq=1)]
    bad += [_row(3, i, recog=act, param=(287 if i == 634 else 0), tag=(282 if i == 634 else 0), ts=1000, seq=2 + k)
            for k, i in enumerate([633, 634, 766, 54, 11029])]
    bad += [_row(3, CM_WALK, ts=1100, direction="c2s", param=287, tag=281, seq=8), _gd(3, 1200, seq=9)]
    rc, res = judge_open(bad, 0, land, logs)
    assert rc == 1 and not res["criteria"]["A1_ack_order"]["ok"], ("晚 ack 应红", rc)
    # 反例：0 offer（无簇）
    rc, res = judge_open([_row(3, CM_WALK, ts=900, direction="c2s")], 0, land, logs)
    assert rc == 2, ("0 offer 应 PREREQ", rc)
    # default-off 正例
    d_rows = [
        _row(3, CM_WALK, ts=800, direction="c2s", param=29, tag=82, seq=1),
        _row(3, 11, recog=act, param=29, tag=82, ts=801, seq=2), _gd(3, 802, seq=3),
        _row(3, CM_WALK, ts=4300, direction="c2s", param=29, tag=81, seq=4),
        _row(3, 28, recog=act, param=29, tag=82, ts=4301, seq=5),
    ]
    rc, res = judge_default_off(d_rows, 0, land, d_rows, 0)
    assert rc == 0, ("default-off 正例应绿", rc, res)
    # 反例：基线漂移
    base = [dict(r) for r in d_rows]
    base[4]["body_sha256"] = "drift"
    rc, res = judge_default_off(d_rows, 0, land, base, 0)
    assert rc == 1 and not res["criteria"]["D3_baseline_equal"]["ok"], ("基线漂移应红", rc)
    # 反例：关臂出现簇
    bad = list(d_rows) + [_row(3, 633, ts=4400, seq=6)]
    rc, res = judge_default_off(bad, 0, land, d_rows, 0)
    assert rc == 1 and not res["criteria"]["D1_no_cluster"]["ok"], ("关臂出簇应红", rc)
    # fail：无重发 ⇒ UNJUDGEABLE
    f_rows = [_row(3, CM_WALK, ts=900, direction="c2s", param=29, tag=81, seq=1)]
    f_rows += [_row(3, i, recog=act, param=(287 if i == 634 else 0), tag=(282 if i == 634 else 0), ts=1000, seq=2 + k)
               for k, i in enumerate([633, 634])]
    f_rows += [_gd(3, 1001, seq=9)]
    rc, res = judge_fail(f_rows, 0, land)
    assert rc == 2, ("fail 无重发应 UNJUDGEABLE", rc)
    # fail：重发 ⇒ 28 ⇒ 绿
    f2 = [dict(r) for r in f_rows]
    f2 += [_row(3, CM_WALK, ts=950, direction="c2s", param=29, tag=81, seq=10),
           _row(3, 28, recog=act, param=29, tag=81, ts=951, seq=11)]
    rc, res = judge_fail(f2, 0, land)
    assert rc == 0, ("fail 重发 28 应绿", rc, res)
    # ---- 注入失败臂（卡 openmir2-map-handoff-failure-arm-injection）----
    inj_land = (287, 282)
    inj_pos = (29, 83)
    logs_fail = {"offer": 1, "prepared": 0, "released": 0, "committed": 0,
                 "submitted": 0, "failure": 1}

    def inj_rows(pos=(29, 83), gd=False, cluster=False, movefail=True):
        rr = [_row(3, CM_WALK, ts=900, direction="c2s", param=29, tag=83, seq=1)]
        if cluster:
            rr += [_row(3, 633, ts=950, seq=2),
                   _row(3, 634, recog=act, param=287, tag=282, ts=950, seq=3)]
        if movefail:
            rr += [_row(3, 28, recog=act, param=pos[0], tag=pos[1], ts=1000, seq=4)]
        if gd:
            rr += [_gd(3, 1010, seq=5)]
        return rr

    rc, res = judge_fail(inj_rows(), 0, inj_land, logs_fail, "route", inj_pos)
    assert rc == 0, ("注入失败臂正例应绿", rc, res)
    print("SELFTEST_CASE inj_route_green rc=%d F1=%s F2=%s"
          % (rc, res["criteria"]["F1_movefail_28"]["ok"], res["criteria"]["F2_fail_pos"]["ok"]))
    rc, res = judge_fail(inj_rows(movefail=False), 0, inj_land, logs_fail, "route", inj_pos)
    assert rc == 1 and not res["criteria"]["F1_movefail_28"]["ok"], ("缺 28 应红", rc)
    rc, res = judge_fail(inj_rows(pos=(30, 83)), 0, inj_land, logs_fail, "route", inj_pos)
    assert rc == 1 and not res["criteria"]["F2_fail_pos"]["ok"], ("位置不一致应红", rc)
    rc, res = judge_fail(inj_rows(gd=True), 0, inj_land, logs_fail, "route", inj_pos)
    assert rc == 1 and not res["criteria"]["F3_no_gd"]["ok"], ("命令窗 +GD 应红", rc)
    rc, res = judge_fail(inj_rows(cluster=True), 0, inj_land, logs_fail, "route", inj_pos)
    assert rc == 1 and not res["criteria"]["F4_no_cluster"]["ok"], ("commit 前失败却出簇应红", rc)
    # 注入给定但帧证据是成功臂 ⇒ 必须 RED（证明 F1 不是恒真；也钉「失败在 commit 前」）
    succ = [_row(3, CM_WALK, ts=900, direction="c2s", param=29, tag=83, seq=1),
            _row(3, 633, ts=1000, seq=2),
            _row(3, 634, recog=act, param=287, tag=282, ts=1000, seq=3),
            _gd(3, 1001, seq=4)]
    rc, res = judge_fail(succ, 0, inj_land, logs_fail, "route", inj_pos)
    assert rc == 1, ("注入给定 + 成功臂帧证据 ⇒ 必须 RED", rc)
    # 五段日志显示已 commit（prepared/released/committed 非 0）⇒ 阶段归因 RED
    logs_post = dict(logs_fail, prepared=1, released=1, committed=1, submitted=1)
    rc, res = judge_fail(inj_rows(), 0, inj_land, logs_post, "route", inj_pos)
    assert rc == 1 and not res["criteria"]["F5_stage_logs"]["ok"], ("commit 后失败形状应红", rc)
    # 缺 --expect-pos / 缺 --logs ⇒ UNJUDGEABLE（不是 PASS）
    rc, res = judge_fail(inj_rows(), 0, inj_land, logs_fail, "route", None)
    assert rc == 2 and res["criteria"]["F2_fail_pos"]["ok"] is None
    rc, res = judge_fail(inj_rows(), 0, inj_land, None, "route", inj_pos)
    assert rc == 2 and res["criteria"]["F5_stage_logs"]["ok"] is None
    # 去掉注入 ⇒ 回到自然口径：同一帧证据（有 28 但无冻结期重发）仍 UNJUDGEABLE
    rc, res = judge_fail(inj_rows(), 0, inj_land, None, None, None)
    assert rc == 2, ("无注入必须回到 UNJUDGEABLE", rc)
    print("SELFTEST_CASE inj_route_teeth rc=ok (5 red/2 unjudgeable/no-injection)")
    print("SELFTEST ok: open 8 (1 green/5 red/2 rc=2) + default-off 3 (1 green/2 red)"
          " + fail 2 (unjudgeable/green) + inject 10 (1 green/6 red/3 rc=2)")
    return 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--mode", choices=["open", "default-off", "fail"], default="open")
    ap.add_argument("--capture", default="")
    ap.add_argument("--since-ts", type=int, default=0)
    ap.add_argument("--land", default="287,282")
    ap.add_argument("--logs", default="")
    ap.add_argument("--ack-max-ms", type=int, default=600)
    ap.add_argument("--baseline-capture", default="")
    ap.add_argument("--baseline-since-ts", type=int, default=0)
    ap.add_argument("--injection", choices=["none", "route"], default="none",
                    help="fail 模式：route = 服务端已置 MIR2_MAP_HANDOFF_TEST_FAIL=route")
    ap.add_argument("--expect-pos", default="", help="注入失败臂的走前格 x,y（28 的 param,tag）")
    ap.add_argument("--fail-window-ms", type=int, default=3000, help="触发命令后等 28 的窗口")
    ap.add_argument("--out", default="")
    ap.add_argument("--selftest", action="store_true")
    a = ap.parse_args()
    if a.selftest:
        return selftest()
    if not a.capture:
        print("缺 --capture")
        return 2
    land = tuple(int(x) for x in a.land.split(","))
    expect_pos = tuple(int(x) for x in a.expect_pos.split(",")) if a.expect_pos else None
    rows = load_rows(a.capture)
    logs = json.load(open(a.logs, encoding="utf-8")) if a.logs else None
    if a.mode == "open":
        rc, res = judge_open(rows, a.since_ts, land, logs, a.ack_max_ms)
    elif a.mode == "default-off":
        base = load_rows(a.baseline_capture) if a.baseline_capture else None
        rc, res = judge_default_off(rows, a.since_ts, land, base, a.baseline_since_ts)
    else:
        rc, res = judge_fail(rows, a.since_ts, land, logs,
                             None if a.injection == "none" else a.injection,
                             expect_pos, a.fail_window_ms)
    res["rc"] = rc
    text = json.dumps(res, ensure_ascii=False, indent=2)
    if a.out:
        with open(a.out, "w", encoding="utf-8", newline=chr(10)) as f:
            f.write(text + chr(10))
    print(text)
    print("GREEN" if rc == 0 else ("RED" if rc == 1 else "UNJUDGEABLE_PREREQ"))
    return rc


if __name__ == "__main__":
    sys.exit(main())
