# 两区换图帧窗口装置（`zone_mapframe_rig.py`）runbook

卡：`openmir2-zonek-mapframe-window-rig`（工具/夹具，写集仅 `tools/`）。
证据服务的 R 卡：`zonek-map-change-frame-degraded`（窗口判据见该卡）。

## 装置在判什么

**同一张源图 S 分别归区 0 / 区 1**，同一角色、同一落点、同一条 MapInfo `MapRoute`
触发换图：

| 臂 | `MIR2_ZONES` | 角色落区 |
|---|---|---|
| `zone0_arm`（对照） | `0:S=…;1:<filler>=…` | 区 0 |
| `zone1_arm`（区 k） | `0:<filler>=…;1:S=…` | 区 1 |

判据（两条都 PASS 才算窗口项过）：

1. **帧内容**：两臂各自抓到完整换图簇 `633→634→766→54`；把 634 的 `recog`
   （ActorId）归一为 `<actor>` 后，逐帧逐字段（`ident/recog/param/tag/series/body_hex/body_len`）
   **完全一致**——同一源图同一路线，区 0 与区 1 的 S2C 必须字节级同源。
2. **计数**：`zone1_arm` 的 `MIR2_PERF_COUNTERS` TSV 中 `move_map_change_unsupported`
   在窗口内**恒 0**（卡 `zonek-map-change-frame-degraded` 接线后不再走降级支）。

前置自证（缺失 ⇒ 判据不成立，不是 PASS）：`zone1_arm` 的 game-svr 日志必须出现
`登录落区 ChrName:<角色> Account:<账号> → 区 1（gate=… socket=…）`，且不得出现
`登录落区偏移 … 计入 zone_login_offzone`。

## 组成件（全部仓内/既有）

| 用途 | 件 |
|---|---|
| 选图 + 路线 + 两臂布局 | `tools/window/zone_mapframe_rig.py pick`（布局经 `zone_slice_layout.py`） |
| probe 场景 | `zone_mapframe_rig.py scenario`（原地 `CM_TURN` 一步 + `wait_idents` 等换图簇四帧） |
| 落点预置 | `tools/loginfixture/prepare_safe_login.py`（改 `characters.MapName/CX/CY`，只允许 `mir2_test_*`） |
| 起栈 | `tools/window/start-stack-wmi.ps1` + `tools/window/start-rust.ps1`（env 全量转发） |
| 采集 | `tools/probe/mir2_probe.py`（`frames.ndjson` 含 `body_hex`） |
| 帧 diff | `zone_mapframe_rig.py diff` |
| 计数 | `zone_mapframe_rig.py counters`（读 `MIR2_PERF_COUNTERS` 写出的 TSV，按列名取值；`MIR2_TICK_PROFILE` 只出计时，不写计数器） |

`zone_slice_layout.py` 不在本仓：缺省取 `MIR2_SLICE_LAYOUT` 或
`E:/OPC/tools/zone_slice_layout.py`；两者都没有时 `pick` **fail-closed**，
不收自造布局串（只有显式 `--allow-layout-fallback` 才降级并在 `pick.json` 里标 `fallback`——
窗口证据不应使用 fallback）。布局意义：`<k>:<MAP>=x0,y0-x1,y1;…`，未列出的图默认归区 0。

## 离线（不需要窗口/端口）

```bash
python -I -B tools/window/zone_mapframe_rig.py --selftest          # 53 项，应 GREEN
python -I -B tools/window/zone_mapframe_rig.py pick \
  --envir <rust-root>/M2GameSvr/Envir --mapdir <rust-root>/M2GameSvr/Map \
  --prefer 0,3 --out out/pick.json
python -I -B tools/window/zone_mapframe_rig.py scenario --pick out/pick.json --out out/scenario.json
```

`pick.json` 给出：`source`（S 图、路线源格/目标格、图尺寸）、`placement`（=路线格）、
两臂 `layouts.zone{0,1}_arm.mir2_zones`、`filler_map`、`scenario_steps`。
选图规则：非自环、源/目标图与格都可走、MapInfo 段齐全；**落点=路线格本身**
（触发形态 (a)：角色已站在路线格，原地 `CM_TURN` ⇒ `walk_route_check` 命中路线 ⇒ 换图簇）。
多候选时按 `--prefer` 与名字/坐标稳定排序（同一输入恒同一结果）。

## 窗口实跑（独占窗口、标准端口）

窗口口径：15xxx 标准端口独占，其它栈不起；先 `preflight` 端口全空。
`capture` 默认**只打印计划**，`--apply` 才实跑；两臂顺序 起栈→摆位→probe→收栈。

```bash
python -I -B tools/window/zone_mapframe_rig.py capture \
  --pick out/pick.json --scenario out/scenario.json --out out/run \
  --db mir2_test_xxx --char <角色> --account <账号> --login-gate 127.0.0.1:17000
# 核对打印的计划（两臂 MIR2_ZONES、MIR2_PERF_COUNTERS 路径、start/stop 命令）后再：
python -I -B tools/window/zone_mapframe_rig.py capture ... --apply
```

`--apply` 需要显式覆盖 `--start-cmd/--stop-cmd/--db/--char/--account` 时按现场部署填；
缺省 start 命令假定 `<rust-root>` 由部署给出（`-InnerArgs "-Root <rust-root>"`）。

**摆位三参数（卡 `openmir2-zonek-rig-capture-placement-failure-stop`）**：
`prepare_safe_login.py` 强制 `--level/--hp/--max-hp`，装置必须用 `capture --level <n>
--hp <n> --max-hp <n>` 显式给出；缺省写成 `<level>/<hp>/<max-hp>` 占位符，`--apply` 前由
占位符扫描 **fail-closed rc=2**（不猜默认值）。`--hp` 必须 >0 才保证登录落记录格精确。

**失败路径**：任一臂的 start/placement/probe 步骤 rc≠0 ⇒ 立即进统一收尾——跑 `stop`
（起过栈就一定停）→ 跑可选的 `--cleanup-cmd`（窗口临时物清理钩子）→ `--ports a,b,c`
端口复核（能连上即判 RED）——然后以 `RIG_FAIL` rc=2 结束；后一臂不会在坏状态下开跑。
成功路径同样一臂一次收栈。

判红口径（47 复核 P3-2）：收尾链按「首要错误 → stop 非 0 → 端口仍 UP → cleanup 非 0」顺序，
**cleanup 失败不掩盖首要错误**；没有首要错误时 cleanup rc≠0 自身判红。`--ports` 只收
1..65535 的整数，坏值 `RIG_FAIL` rc=2（不是 traceback）。

## 判定与落证

```bash
python -I -B tools/window/zone_mapframe_rig.py diff \
  --zone0 out/run/zone0_arm/frames.ndjson --zone1 out/run/zone1_arm/frames.ndjson \
  --out out/run/diff.json
python -I -B tools/window/zone_mapframe_rig.py counters \
  --tsv out/run/perf-zone1_arm.tsv --out out/run/counters.json
```

- `diff` rc=0 且 `"verdict":"PASS"`；rc=2 时 `diffs[]` 逐条给 `frame_index/field/zone0/zone1`。
- `counters` rc=0 且 `"max":0`。
- 另：`grep -F "登录落区" <zone1_arm>/game-svr.out.log` 应命中 `→ 区 1`；未命中 ⇒ 该臂没有落到区 1，
  判据不成立（装置会照常 diff，但结论无效）。
- 证据目录建议：`out/run/{pick.json,scenario.json,zone0_arm/,zone1_arm/,diff.json,counters.json}`，
  两臂各自 `frames.ndjson` 与 server 日志同目录留存。

## 已知边界

- `diff` 只比换图簇；对照臂之后的 `SM_TURN`/`SM_MOVEFAIL(28)` 已登记偏差不在判据内。
- 角色 ActorId 每次登录可能不同 ⇒ 634 `recog` 归一为 `<actor>`；其余字段一律不归一。
- 走位触发（`CM_WALK` 进路线格）**不采用**：会先换图并回 `SM_MOVEFAIL(28)`，且走位后再转身与簇已到达互斥；
  装置固定用原地转身形态 (a)。`wait_idents` 是累计口径（登录批自带 766/54），簇完整性只由 `diff` 判，
  `extract_cluster` **以 633 为锚**向后取紧邻的 634→766→54，登录批前缀不干扰（P1-2）。
- 自环路线（`Q012→Q012`）与目标格不可走的路线在 `pick` 阶段被排除。
- `capture` 为 WINDOW-ONLY：本装置自测不覆盖起栈/摆位/probe 真跑，只覆盖计划形状。
- 若窗口内 `counters` 因窗口截取（`--tick-from/--tick-to`）选错段，先修窗口再判，不该放宽判据。

## 自检覆盖（`--selftest`，35 项）

路线分词（三组分隔符、`->` 不进食目标图名）3 项；可走格位语义与选图 8 项（不可走路线跳过、
落点=路线格、起点可走、边界路线格 x=0（P2-1 回归）、填充图、自动填充）；两臂布局 3 项
（含 `zone_slice_layout.py` 注入与来源断言）；场景形状 3 项（2 步：`CM_TURN` 单发 +
`wait_idents` 簇四帧）；帧 diff 4 项（归一后 PASS / body 变异 FAIL / 缺簇 FAIL /
登录批 766/54 前缀不干扰（P1-2 回归，633 锚））；输入与占位符 5 项（缺 pick/frames/diff
输入 ⇒ `RigError` rc=2，不是 traceback；`--apply` 前占位符扫描）；CLI 错误路径与标签 4 项
（`scenario`/`capture --pick` 缺件/坏 JSON ⇒ rc=2、stderr 可读、无 traceback；`PICK_OK` 行标签 `pick=`）；计数 2 项（零 PASS /
非零 FAIL）；capture 计划形状 2 项；缺 slice 工具 fail-closed 1 项。
红检（实测，六变异各一或多项红）：`SEP_DST_MAP` 去掉 `-`/`>` ⇒ `routes.*` 2 项 + pick 2 项红；
可走位恒 True ⇒ `walk.at_honors_bank_bit` 红；`normalize` 不归一 634 ⇒ diff PASS 用例红；
`counters` 吞非零 ⇒ `counters.fail_nonzero` 红；`extract_cluster` 退回首现口径 ⇒
`diff.login_prefix_766_54_normalized` 红；`find_placeholders` 失效 ⇒ `placeholder.find` 红。
