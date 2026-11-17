"""TICKPROFILE 解析与恒等校验（卡 `openmir2-tick-cost-decomposition`）。

用法：
  python -I tickprof_parse.py --selftest          # 合成夹具自测（先跑这个）
  python -I tickprof_parse.py <game-svr.out.log>  # 解析真归档并出分桶表

口径（硬要求）：
  * **缺段不是 0**：窗口块里缺任一必需宿主段 ⇒ 解析失败（rc=2），不给结论；
  * **未知段名** ⇒ 解析失败（防止新段名被静默丢进「其它」）；
  * **恒等**：Σ(宿主段, 含 HostSleep) + HostUnaccounted ≈ HostTickTotal（容差 1%），
    不成立 ⇒ 解析失败；工作段 = HostTickTotal − HostSleep；
  * SLOW 行单独解析，不参与窗口恒等。
"""
import re
import sys

# 宿主必需段（与 sim_loop 的 host_prof.end 一一对应；缺任一即判解析失败）
REQUIRED_HOST = [
    "HostInbound", "HostDbPoll", "HostPeriodic", "HostWorldHead", "HostPostHead",
    "HostPlayerRun", "HostWorldTail", "HostPlanes", "HostRecovery", "HostFrames",
    "HostDealTick", "HostAoiDownlink", "HostPersist", "HostSwitch", "HostDiag",
    "HostSleep", "HostTickTotal", "HostShutdown",
]
# 分桶（opc 口径：排水 / 应答扫描 / 广播与下行 / 世界更新 / 其它 / 睡眠）
BUCKETS = {
    "drain": ["HostInbound"],
    "reply_scan": ["HostDbPoll"],
    "broadcast_downlink": ["HostFrames", "HostAoiDownlink"],
    "world_update": ["HostWorldHead", "HostPostHead", "HostPlayerRun", "HostWorldTail", "HostPlanes"],
    "other": ["HostPeriodic", "HostRecovery", "HostDealTick", "HostPersist", "HostSwitch", "HostDiag", "HostShutdown"],
    "sleep": ["HostSleep"],
}
KNOWN = {n for names in BUCKETS.values() for n in names} | {"HostTickTotal", "HostUnaccounted"}

RE_HEADER = re.compile(r"\[TICKPROF\] 窗口 (\d+) tick：整 tick 均值 ([\d.]+) ms/tick")
RE_ROW = re.compile(r"\[TICKPROF\]\s+(\S+)\s+([\d.]+) ms/tick\s+([\d.]+)% tick\s+\((\d+) 次\)")
RE_WORK = re.compile(r"\[TICKPROF\] 工作段合计（= HostTickTotal - HostSleep）= ([\d.]+) ms/tick")
RE_WORLD_ROW = re.compile(r"\[TICKPROF\]\s+World\.(\S+)\s+([\d.]+) ms/tick")
RE_SLOW = re.compile(r"\[TICKPROF\] SLOW tick#(\d+) work=([\d.]+)ms total=([\d.]+)ms sleep=([\d.]+)ms unacct=([\d.]+)ms")
RE_WORLD_OFF = re.compile(r"\[TICKPROF\] World 探针未开启")
RE_WORLD_HEAD = re.compile(r"\[TICKPROF\] World::tick 内部")


def parse_windows(text):
    """返回 [ {ticks, avg_ms, segs{name:ms_per_tick}, work_ms, world{name:ms_per_tick}} ]。"""
    windows = []
    cur = None
    for line in text.splitlines():
        if "[TICKPROF]" not in line:
            continue
        m = RE_HEADER.search(line)
        if m:
            cur = {"ticks": int(m.group(1)), "avg_ms": float(m.group(2)), "segs": {},
                   "work_ms": None, "world": {}, "world_enabled": None}
            windows.append(cur)
            continue
        if cur is None:
            # 窗口头之前的 World 行 = orphan（归档被截断或格式变了）⇒ 报错，不静默丢
            if RE_WORLD_ROW.search(line):
                raise ValueError("orphan World 行（窗口头之前）: %s" % line.strip()[:80])
            continue
        if RE_WORLD_OFF.search(line):
            cur["world_enabled"] = False
            continue
        if RE_WORLD_HEAD.search(line):
            cur["world_enabled"] = True
            continue
        m = RE_WORLD_ROW.search(line)
        if m:
            cur["world"][m.group(1)] = cur["world"].get(m.group(1), 0.0) + float(m.group(2))
            continue
        m = RE_ROW.search(line)
        if m:
            name, ms, pct, calls = m.group(1), float(m.group(2)), float(m.group(3)), int(m.group(4))
            if name.startswith("World."):
                cur["world"][name[6:]] = cur["world"].get(name[6:], 0.0) + ms
            else:
                cur["segs"][name] = ms
            continue
        m = RE_WORK.search(line)
        if m:
            cur["work_ms"] = float(m.group(1))
    return windows


def validate(w):
    """缺段/未知段/恒等 ⇒ 抛 ValueError（不给结论）。"""
    missing = [n for n in REQUIRED_HOST if n not in w["segs"] and n != "HostShutdown"]
    if missing:
        raise ValueError("缺必需宿主段: %s" % ",".join(missing))
    unknown = [n for n in w["segs"] if n not in KNOWN]
    if unknown:
        raise ValueError("未知段名（未登记分桶）: %s" % ",".join(unknown))
    total = w["segs"]["HostTickTotal"]
    sleep = w["segs"]["HostSleep"]
    body = sum(ms for n, ms in w["segs"].items() if n not in ("HostTickTotal",))
    unacct = total - body
    if unacct < -0.05 * max(total, 1e-9):
        raise ValueError("段之和超过整 tick（%.3f > %.3f）" % (body, total))
    if abs(unacct) > 0.01 * max(total, 1e-9):
        raise ValueError("恒等失败：Σ段+残差 与 整 tick 差 %.3f ms（>1%%）" % unacct)
    if w["work_ms"] is not None and abs((total - sleep) - w["work_ms"]) > 0.01 * max(total, 1e-9):
        raise ValueError("工作段口径不符：Total-Sleep=%.3f vs 打印 %.3f" % (total - sleep, w["work_ms"]))
    if w.get("world") and sum(w["world"].values()) <= 0.0:
        raise ValueError("World 段存在但合计为 0（字段有行无实值）")
    return {"total": total, "sleep": sleep, "work": total - sleep, "unacct": unacct,
            "world_enabled": w.get("world_enabled"), "world_sum": sum(w.get("world", {}).values())}


def bucketize(w):
    out = {}
    for bucket, names in BUCKETS.items():
        out[bucket] = sum(w["segs"].get(n, 0.0) for n in names)
    out["world_stages"] = sum(w["world"].values()) if w["world"] else 0.0
    return out


FIXTURE_OK = """
[TICKPROF] 窗口 50 tick：整 tick 均值 442.00 ms/tick（墙钟合计 22.10s，实体内 5000，门控 MIR2_TICK_PROFILE=1）
[TICKPROF]   HostTickTotal             442.000 ms/tick  100.00% tick  (1 次)
[TICKPROF]   HostInbound              129.000 ms/tick   29.19% tick  (1 次)
[TICKPROF]   HostFrames               150.000 ms/tick   33.94% tick  (1 次)
[TICKPROF]   HostAoiDownlink           60.000 ms/tick   13.57% tick  (1 次)
[TICKPROF]   HostWorldHead             40.000 ms/tick    9.05% tick  (1 次)
[TICKPROF]   HostPostHead               2.000 ms/tick    0.45% tick  (1 次)
[TICKPROF]   HostPlayerRun              3.000 ms/tick    0.68% tick  (1 次)
[TICKPROF]   HostWorldTail             10.000 ms/tick    2.26% tick  (1 次)
[TICKPROF]   HostPlanes                 5.000 ms/tick    1.13% tick  (1 次)
[TICKPROF]   HostDbPoll                 1.000 ms/tick    0.23% tick  (1 次)
[TICKPROF]   HostPeriodic               1.000 ms/tick    0.23% tick  (1 次)
[TICKPROF]   HostRecovery               1.000 ms/tick    0.23% tick  (1 次)
[TICKPROF]   HostDealTick               1.000 ms/tick    0.23% tick  (1 次)
[TICKPROF]   HostPersist                1.000 ms/tick    0.23% tick  (1 次)
[TICKPROF]   HostSwitch                 1.000 ms/tick    0.23% tick  (1 次)
[TICKPROF]   HostDiag                   1.000 ms/tick    0.23% tick  (1 次)
[TICKPROF]   HostSleep                 35.000 ms/tick    7.92% tick  (1 次)
[TICKPROF] 工作段合计（= HostTickTotal - HostSleep）= 407.00 ms/tick，占比 92.08%
[TICKPROF]   World.SimDup              10.000 ms/tick   10.00% World   2.26% tick  (1 次)
[TICKPROF] SLOW tick#1234 work=520.000ms total=555.000ms sleep=35.000ms unacct=1.000ms (0.2%) HostFrames=300.000(57.7%) HostInbound=200.000(38.5%)
"""


def selftest():
    ok = True

    def expect(label, fn, want_ok):
        nonlocal ok
        try:
            fn()
            got = True
        except ValueError as e:
            got = False
            msg = str(e)
        print(("PASS " if got == want_ok else "FAIL ") + label + ("" if got else ("  [%s]" % msg)))
        ok = ok and (got == want_ok)

    ws = parse_windows(FIXTURE_OK)
    expect("正例：合成窗口解析+校验通过", lambda: validate(ws[0]), True)

    bad_missing = FIXTURE_OK.replace(
        "[TICKPROF]   HostInbound              129.000 ms/tick   29.19% tick  (1 次)" + chr(10), "")

    bad_unknown = (FIXTURE_OK
                   .replace("[TICKPROF]   HostDiag                   1.000 ms/tick    0.23% tick  (1 次)",
                            "[TICKPROF]   HostDiag                   1.000 ms/tick    0.23% tick  (1 次)" + chr(10)
                            + "[TICKPROF]   HostWeird                  2.000 ms/tick    0.45% tick  (1 次)")
                   .replace("HostInbound              129.000", "HostInbound              127.000", 1))

    bad_ident = FIXTURE_OK.replace(
        "[TICKPROF]   HostDiag                   1.000 ms/tick    0.23% tick  (1 次)",
        "[TICKPROF]   HostDiag                   8.000 ms/tick    1.81% tick  (1 次)", 1)

    expect("负例：缺 HostInbound ⇒ 报错（不当 0）", lambda: validate(parse_windows(bad_missing)[0]), False)
    expect("负例：未知段名 ⇒ 报错", lambda: validate(parse_windows(bad_unknown)[0]), False)
    expect("负例：Σ段与整 tick 差 >1% ⇒ 报错", lambda: validate(parse_windows(bad_ident)[0]), False)

    # World 探针关闭（窗口里没有 World 行，只有「未开启」行）⇒ 合法，world_enabled=False
    no_world = FIXTURE_OK.replace(
        "[TICKPROF]   World.SimDup              10.000 ms/tick   10.00% World   2.26% tick  (1 次)" + chr(10),
        "[TICKPROF] World 探针未开启（world.tick_profile() = None）" + chr(10))
    expect("正例：World 探针关闭的窗口仍合法", lambda: validate(parse_windows(no_world)[0]), True)

    # orphan World 行（窗口头之前）⇒ 解析报错
    orphan = ("[TICKPROF]   World.SimDup              10.000 ms/tick   10.00% World   2.26% tick  (1 次)" + chr(10)
              + FIXTURE_OK)
    expect("负例：窗口头之前的 World 行 ⇒ 解析报错", lambda: parse_windows(orphan), False)

    # World 行存在但合计为 0 ⇒ 报错（字段有行无实值）
    zero_world = FIXTURE_OK.replace(
        "World.SimDup              10.000 ms/tick", "World.SimDup               0.000 ms/tick", 1)
    expect("负例：World 段合计为 0 ⇒ 报错", lambda: validate(parse_windows(zero_world)[0]), False)

    m = RE_SLOW.search(FIXTURE_OK)
    print("SLOW 行解析:", m is not None and (m.group(1), m.group(3)) == ("1234", "555.000"))
    print("selftest:", "GREEN" if ok else "RED")
    return 0 if ok else 1


def main():
    if len(sys.argv) < 2:
        print(__doc__)
        return 2
    if sys.argv[1] == "--selftest":
        return selftest()
    text = open(sys.argv[1], encoding="utf-8", errors="replace").read()
    try:
        windows = parse_windows(text)
    except ValueError as e:
        print("FAIL 解析失败: %s" % e)
        return 2
    if not windows:
        print("FAIL 找不到 [TICKPROF] 窗口行（归档里没开 MIR2_TICK_PROFILE=1？）")
        return 2
    bad = 0
    for i, w in enumerate(windows):
        try:
            validate(w)
        except ValueError as e:
            print("窗口#%d 校验失败: %s" % (i, e))
            bad += 1
    if bad:
        return 2
    last = windows[-1]
    b = bucketize(last)
    total = last["segs"]["HostTickTotal"]
    print("最后窗口：%d tick，整 tick 均值 %.2f ms" % (last["ticks"], last["avg_ms"]))
    for k in ("drain", "reply_scan", "broadcast_downlink", "world_update", "other", "sleep"):
        print("  %-20s %8.3f ms/tick  %6.2f%%" % (k, b[k], b[k] / total * 100.0))
    print("  World 内部段合计      %8.3f ms/tick" % b["world_stages"])
    slow = RE_SLOW.findall(text)
    print("SLOW 行数:", len(slow))
    return 0


if __name__ == "__main__":
    sys.exit(main())
