# OutputAoi 104.73 ms 路径级分解设计（卡 `aoi-output-breakdown`）

- 日期：2026-12-14；作者：`openmir2-csr`；卡：`aoi-output-breakdown`（tier L，纯设计，不落产品代码）
- 基线代码：master `bd5996663`（`git show bd5996663:<path>` 可复现；本文行号均为该树快照）
- 输入事实：[实测] W-4k-true 稳态 31 窗（`E:/UserFleet/evidence-tick-decomp-4k-20261212/`）：work 312.11 ms、
  world 桶 192.31（60.4%）、`World.OutputAoi` **104.73 ms**、`HostAoiDownlink` 30.80 ms；
  [实测] 代码边界：`World.OutputAoi` 是以 `output_aoi_system` 为主体的 `run_tail_stage`（`world.rs` 的
  `tick_tail_aoi` 计时；另含 MapsRes/AoiParams 搬入、AoiOut 取出与 `record.*.extend`，见 §3.2 的
  out_take/out_return/out_append），
  wire 构造/入队在宿主 `HostAoiDownlink`，不在这 104.73 内（DESIGN §1.1 同结论）。
- 标记：**[实测]** = 归档/代码直接可证；**[估计]** = 代码成本模型推断，实现/窗口前必须由测量替换；
  **[待测]** = 需窗口或新探针才能取得。
- 锚约定：高 churn 路径（`crates/world-bevy/**`、`bins/game-svr/**`）按策略**不写 `path:line`**
  （写行号锚会被 prose 门判 `HIGH_CHURN_LINE_ANCHOR` 红），只写「文件 + 符号」两个反引号 token；
  「行」为 master `bd5996663` 阅读用快照，**不是**契约，漂移不追。prose 门因此对本稿预期
  `检查 0`（没有 path:line 锚），这是策略结果，**不等于**「所有锚都干净」的声明。

---

## 0. 结论摘要

1. **104.73 ms 的性质**：world 侧纯可见集扫描 + 逐实体分桶/门控 + 事件扫描 + 元组装填；
   **不含**包构造、序列化、路由与入队（那些在 `HostAoiDownlink` 30.80 ms 内，wire 构造/入队合计
   [实测] ≈0.13 ms/tick，见 DESIGN §1.1 子探针表）。⇒ 优化对象是 CPU 扫描，不是 I/O。
2. **现有探针的盲区**：`[AOI_STATS]` 的 `ns_*` 只覆盖「扫描体 + 差集收尾」（legacy 从标记 Hidden 后到
   record；incremental 只含 gate 本体），**不含** `sweep_departure_marks`、`begin_tick`（后者由
   `[AOI_IDX]` 分相）、外层逐实体门控、`by_map`、玩家事件扫描（第二趟窗遍历）与 `aoi_order` 装填；
   W-4k-true 两臂都没开 `MIR2_AOI_STATS` ⇒ 上述各项目前**全部 [待测]**。
3. **先零改码、再新探针**：window 第一步用现有 `MIR2_AOI_STATS=1` 取 `ns_avg × searches` 与
   `[AOI_IDX]`，先给出「扫描体」占 104.73 的上界；余量再按本文 `[AOI_OUT]`/`[AOI_SCAN]` 细分。
4. **假设排序（详见 §4）**：最可能的大头是 ①增量 gate 本体（每趟全量枚举可见集 + 排序）与
   ②玩家事件扫描（每趟玩家搜索再走一遍 625 格）；其后是 ③外层逐实体门控/快照、④`begin_tick`
   快照与 feed、⑤`by_map`（C2 已单独立规格）、⑥`departure` 到期扫（均值≈0、P99 尖峰）、⑦`aoi_order` 装填。

---

## 1. 调用链（入口 → 扫描 → 事件 → 装填 → 出帧边界）

### 1.1 计时边界与入口

| 层 | 符号锚 | 行 | 说明 |
|---|---|---|---|
| World 段注册 | `mir2-rs/crates/world-bevy/src/world.rs` `add` | 2603 | `TickStage::OutputAoi` → `output_aoi_stage_system` |
| 段薄壳 | `mir2-rs/crates/world-bevy/src/world.rs` `output_aoi_stage_system` | 2659 | `StageTrace::record` 后委派 `aoi::output_aoi_system` |
| 段计时 | `mir2-rs/crates/world-bevy/src/world.rs` `tick_tail_aoi` | 10864；`prof_end(TickStage::OutputAoi)` 在 10914 | 104.73 ms = 这里包的 `run_tail_stage`（以 `output_aoi_system` 为主体，含资源搬移与 `record.extend`） |
| 系统入口 | `mir2-rs/crates/world-bevy/src/aoi.rs` `output_aoi_system` | 2587 | 本文分析主体 |
| 宿主段 | `mir2-rs/bins/game-svr/src/lib.rs` `HostWorldTail` | 49693-49694（`world.tick_tail`） | N=1 非切片路径；切片路径 `OutputAoi` 在 phase2 |

`output_aoi_system` 内部顺序（行号为快照）：

1. 取资源 `AoiParams` / `MapsRes` / `AoiScratch` / `SlotTable`，刷新两个 `QueryState`（2591-2622）。
2. `by_map` 重建：`mem::take` + `clear` + `resize_with` + 逐桶 `clear`（2628-2638）；逐实体
   `table.order_iter()` + `map_view.get_manual` 取 `Transform.map_id` 后 `push`（2639-2647）。
3. 逐图 × 逐实体主体循环（2653-2761）。
4. 窗口边界遥测（2764-2772），资源放回（2773-2779）。

### 1.2 `by_map`（分桶）

- 符号锚：`mir2-rs/crates/world-bevy/src/aoi.rs` `order_iter`、`get_manual`；行 2639-2647。
- 成本模型 [估计]：O(全部实体) 次 `Transform` 单组件查询 + O(#maps) 桶 push；W-4k-true 峰值实体
  10242（DESIGN §1.1）⇒ 每 tick 1 万级查询；DESIGN [估计] 1–3 ms。
- 已有设计：C2 `SPEC-C2-BYMAPPROBE-20261214.md` 已给 `[AOI_MAP]` 的 R（reset）/F（fill）探针规格
  （复用 `MIR2_AOI_STATS`，不新增环境变量）。**本稿不重复定义**；`[AOI_OUT]` 只留一个 `out_bymap`
  总段做分区对账，落 C2 时可与 `[AOI_MAP]` 的 R+F 交叉核。

### 1.3 外层逐实体门控（每 tick 对全部实体）

- 符号锚：`mir2-rs/crates/world-bevy/src/aoi.rs` `BevyAoiStore`、`monster_self_scans`；行 2653-2719。
- 每个实体：`store.get(*id)` 一次组合视图（24 组件，`get_manual`）→ 取
  `death/race/ghost/search_tick/search_time/is_clone/mirror/monster_self_scans`（2660-2678）。
- 分支：镜像只进 `aoi_order` 不扫（2684-2687）；死亡走 `search_view_range_death`（2688-2695）；
  存活按观察者类别与 `SearchTime` 门决定是否扫（2697-2719）。
- 成本模型 [估计]：O(N) 次 24 组件 `get_manual` + 每实体 `monster_self_scans`；N≈1 万 ⇒ 5–15 ms
  [推断]；没有任何现有探针单列这一段。

### 1.4 扫描体（默认增量；kill switch 为 legacy）

- 分派：`mir2-rs/crates/world-bevy/src/aoi.rs` `aoi_search_mode`；行 2721-2732
  （`MIR2_AOI_INCREMENTAL` 只有字面 `"0"` 回退 legacy）。
- **legacy**：`mir2-rs/crates/world-bevy/src/aoi.rs` `search_view_range_with_updates`（423）：
  - `sweep_departure_marks`（430）——**在 `stats_start` 之前，不计入 `ns_*`**；
  - 观察者读 + 标记 Hidden（431-456）；`stats_start`（459）；
  - 双层窗格遍历（474-568）：`MapGrid::get_cell_info`、`actor_object`、非玩家 60 s 过期摘除、
    逐格对象 `store.get`、可见性谓词 `aoi_visible_predicate`/`guard_visible_predicate`、
    候选收集与玩家 `RM_UPDATEVIEWRANGE` 距离门；
  - `update_visible_gay` 循环（572-582）；差集收尾 + `departure_mark` 过滤（584-609）；
  - `aoi_stats_record_search`（611）——`ns_*` 的终点。
  - 玩家窗口 `view_range=12` ⇒ 625 格/趟；怪 `5` ⇒ 121 格/趟。
- **incremental**：`mir2-rs/crates/world-bevy/src/aoi.rs` `search_view_range_incremental`（2168）：
  - `sweep_departure_marks`（2178，同样不计时）→ `begin_tick`（2179，按 `[AOI_IDX]` 的
    Snapshot/Feed 两相计时）；
  - 回退分支（首扫 / 观察者状态变 / 窗移超阈 / 非玩家）整趟走 legacy，`ns_*` 随之；
  - 增量路径：`stats_start`（2206/2253）→ `incremental_gate`（2207/2255）→ record；
  - `incremental_gate`（`mir2-rs/crates/world-bevy/src/aoi.rs` `incremental_gate`，2312）内部六相：
    ① 陈旧成员核对（2330）、② pending 复评（2339）、③ 移除 + 幸存者标 Invisible（2355）、
    ④ 新进按扫描键排序 + `update_visible_gay`（2386）、⑤ 全量枚举 `visible_actors` 生成
    `view_updates` 并排序（2392）、⑥ `is_visible_active` 重算 + 可见集回存（2422）。
  - 成本模型 [估计]：每趟 O(touched + visible log visible)；4k 档可见集可能达数十到数百 ⇒
    ⑤ 的枚举与排序是扫描体里最可疑的常数项；`ns_*` 目前只能给出扫描体**总**时间，给不出六相分布。
- `begin_tick`（`mir2-rs/crates/world-bevy/src/aoi.rs` `begin_tick`，1866）：每 tick 一次（`tick_ms` 门），
  对全部 `ids` 做 `store.get` + `get_cell_info` + 格内 `obj_list.iter().position(...)`
  （O(N×格内对象数)），再 `derive_feed_fast` 与 touched 派发；`[AOI_IDX]` 只给 Snapshot/Feed/Wdiff
  的总相，**不含**外层门控/`by_map`/事件。

### 1.5 玩家事件扫描（第二趟窗遍历）

- 符号锚：`mir2-rs/crates/world-bevy/src/aoi.rs` `search_view_range_events`；行 699-763，
  调用点 2749-2757。
- 代码事实：每个**当 tick 扫过的玩家**在 actors 扫描之后，再以同一窗口遍历 625 格，
  对 `CellType::Event` 格执行 `events.iter().enumerate().find(registered)`（每事件格一次线性查找）
  并 `update_visible_event`；收尾对 `visible_events` 做差集。
- 成本模型 [估计]：无事件地图上这是纯遍历；4k 档 ≈667 个玩家搜索/tick × 625 格 ≈ 0.42M 格访问/tick
  ⇒ 5–15 ms [推断]，且**不在** `ns_*` 内。若地图大多无事件，这段可被「地图有无事件」标志短路
  （但那是 O3 改动，不在本卡）。

### 1.6 元组装填与出帧边界（不在 104.73 内）

| 环节 | 符号锚 | 行 | 说明 |
|---|---|---|---|
| `aoi_order` 装填 | `mir2-rs/crates/world-bevy/src/aoi.rs` `AoiOut` | 2685 / 2715 / 2760 | 每 tick 对**全部**实体 push 一次 |
| `hides`/观察者类别 | 同上 | 2734-2737 | 与 `outcome.removed` 同序成对 push |
| `view_updates`→pending | 同上 | 2738-2747 | 仅怪物且 `consumes_view_range_update` |
| `event_hides` | 同上 | 2749-2757 | 事件差集 |
| 出现帧（wire） | `mir2-rs/bins/game-svr/src/lib.rs` `drain_aoi_downlink` | 27215 | `aoi_show_targets` → `appearance_order` → `appear_frames` → `route_to_gate` → `tx.send` |
| 消失帧（wire） | `mir2-rs/bins/game-svr/src/lib.rs` `drain_aoi_disappear_with_counts` | 26862 | `disappear_kind_at` → `find_by_actor` → `route_to_gate` → `disappear_frame` → `tx.send` |
| 事件帧（wire） | `mir2-rs/bins/game-svr/src/lib.rs` `drain_aoi_events` | 27368 | 804/805 |
| 宿主段计时 | `mir2-rs/bins/game-svr/src/lib.rs` `HostAoiDownlink` | 50228-50298 | [实测] 30.80 ms；子探针 AppearSelect/Build/Enqueue、LeaveKind/Build/Enqueue、Event 等 |

结论：wire 构造/入队合计 [实测] ≈0.13 ms/tick（DESIGN §1.1），**不是**本卡目标；本卡只设计 world 侧分解。

---

## 2. 现有探针能力与盲区

| 探针 | 覆盖 | 数据格式 | 盲区 |
|---|---|---|---|
| `MIR2_TICK_PROFILE`（World 段） | `TickStage::OutputAoi` 整段墙钟 | `[TICKPROF]` 窗口行 | 段内无子相 |
| `MIR2_AOI_STATS` | 每趟搜索起止、cells/cand/vis/removed、ns 直方图、same_map、回退计数 | `[AOI_STATS]` | 不含 sweep/begin_tick/外层门控/by_map/事件；W-4k-true 未开 |
| `[AOI_IDX]` | begin_tick 的 Snapshot/Feed + 窗口差分 | `[AOI_IDX]` | 不含扫描体六相；W-4k-true 未开 |
| `MIR2_AOI_DL_PROBE`（宿主） | 消失帧 kind/online/route/build/send | `[AOI_DL]` | 只在出帧侧 |
| `HostAoi*` 子探针 | 宿主出帧/出现/事件/走位 | `[TICKPROF]` nested | 只在出帧侧 |
| C2 `[AOI_MAP]`（规格，未实现） | by_map R/F | `[AOI_MAP]`（拟） | 仅 by_map |

代码事实（由计时起止点直接可证）：
- legacy `ns_*` 起点在 `stats_start`（459），**晚于** `sweep_departure_marks`（430）；
- incremental `ns_*` 起点在 gate 之前（2206/2253），**晚于** `sweep`（2178）与 `begin_tick`（2179）；
- 外层逐实体门控（2660-2719）与 `by_map`（2639-2647）在任何搜索计时之外；
- 事件扫描（2749）不在 `ns_*` 内，也没有独立计时。
⇒ 104.73 −（`ns_sum` + `idx_sum`）的余量 = 上述未计段之和 + facade/资源开销，**必须**用新探针拆开。

---

## 3. 细分探针设计（对齐 `MIR2_TICK_PROFILE` / `MIR2_AOI_STATS`）

### 3.1 门与行

- **复用** `MIR2_AOI_STATS=1`（唯一开关；不新增独立开关），窗口边界沿用 `aoi_stats_tick`
  （`mir2-rs/crates/world-bevy/src/aoi.rs` `aoi_stats_tick`，1395）与 `MIR2_AOI_STATS_TICKS`。
- 新增两行，均由 `AoiStatsState::report_line`（1085）在既有 `[AOI_STATS]`→`[AOI_IDX]` 之后追加，
  同一 `clock_ms/window_seq/tick_seq/final`：
  - `[AOI_OUT]`：tick 级段（每 tick 采样，窗口聚合）；
  - `[AOI_SCAN]`：每趟搜索子相（窗口聚合；与 `[AOI_STATS]` 同窗口）。
- 与 C2 的 `[AOI_MAP]`（by_map R/F）**不重复**：若 C2 先落，行序为
  `[AOI_STATS]`→`[AOI_IDX]`→`[AOI_MAP]`→`[AOI_OUT]`→`[AOI_SCAN]`；`[AOI_OUT]` 的 `out_bymap` 只留总计，
  供分区对账与 `[AOI_MAP]` 交叉核。若 C2 未落，`out_bymap` 即 by_map 唯一读数。

### 3.2 `[AOI_OUT]` 字段（tick 级）

| 字段 | 含义 | 采样点（行快照） |
|---|---|---|
| `out_count` | 本窗口 tick 样本数（= 同窗 `ticks`） | 每次 `output_aoi_system` 入口 |
| `out_total_avg/p50/p90/max` | 整个系统墙钟 | 2587 → 2779 |
| `out_take_avg` | 取资源 + QueryState 刷新 | 2591-2622 |
| `out_bymap_avg` | by_map R+F 总计 | 2628-2647 |
| `out_iter_avg` | 外层逐实体门控 + 快照 + 扫描资格判定（**不含**分派调用） | 2653-2720 |
| `out_scan_avg` | 全部分派扫描调用之和（legacy/incremental/death） | 2721-2732 |
| `out_events_avg` | 玩家事件扫描之和 | 2749-2757 |
| `out_append_avg` | `aoi_order`/`hides`/`pending`/`event_hides` 装填 | 2684-2685、2734-2747、2760 |
| `out_stats_avg` | 窗口统计与打印 | 2764-2772 |
| `out_return_avg` | 资源放回 | 2773-2779 |
| `out_residual_avg` | `total − Σ(以上段)`（显示用；应 ≥0 且在噪声级） | 派生 |
| 计数 | `out_entities_avg/max`、`out_scans_avg`、`out_mirror_avg`、`out_death_avg`、`out_event_players_avg`、`out_hides_avg`、`out_event_hides_avg` | 门内累加 |

分区不变量：`out_total ≈ out_take+out_bymap+out_iter+out_scan+out_events+out_append+out_stats+out_return+residual`；
首 tick 的 archetype 刷新允许一次性偏高，窗口均值里应回落 [估计]。

### 3.3 `[AOI_SCAN]` 字段（每趟搜索子相）

| 字段 | 含义 | 采样点（行快照） |
|---|---|---|
| `scan_count` | 本窗口进入扫描体的趟数（legacy+inc+death） | 2721-2732 分派处 |
| `scan_sampled` | 实际计时采样趟数（默认 = `scan_count`；可选抽样） | 门内 |
| `sweep_avg` | `sweep_departure_marks` | legacy 430 / inc 2178 |
| `legacy_cells_avg` | 双层窗格遍历 | 474-568 |
| `legacy_tail_avg` | 标记 Hidden + `update_visible_gay` + 差集 | 431-456、572-609 |
| `gate_cache_avg` | ① 可见集缓存/陈旧核对 | 2312-2354（①/② 之间的缓存准备） |
| `gate_touched_avg` | ② pending 复评 | 2339-2354 |
| `gate_remove_avg` | ③ 移除 + 幸存者标位 | 2355-2373 |
| `gate_add_avg` | ④ 新进排序 + `update_visible_gay` | 2386-2391 |
| `gate_updates_avg` | ⑤ 全量枚举可见集 + 排序 | 2392-2421 |
| `gate_bind_avg` | ⑥ `is_visible_active` + 可见集回存 | 2422-2430 |
| `ev_scan_avg` | 事件窗遍历 | 721-753 |
| `ev_tail_avg` | 事件差集 | 755-763 |
| `death_scan_avg` | 死亡清理扫描 | 766-843 |
| 计数 | `touched_sum`、`visible_sum`、`removed_sum`、`view_updates_sum`、`ev_hits_sum`、`fallback_legacy_count`、`death_count`、`mirror_count` | 门内累加 |

自洽判据：`scan_count == legacy_count + inc_count + death_count`；`inc_count == gate_* 样本基数`；
`gate_cache+touched+remove+add+updates+bind ≈ gate 总时间`（逐样本求和后比，误差 ≤5%）；
`legacy_cells+legacy_tail ≈ legacy 总时间`（同上）；`sweep` 为两路公共前置，独立成项。

### 3.4 采样点与状态

- 新增 thread-local 累加器（照 `AoiStatsState` 的窗口/重置模式）：`AoiBreakdownState`，
  只存 u64 求和与 32 µs 线性直方图；**不改** `[AOI_STATS]`/`[AOI_IDX]` 既有字段与格式。
- 关闭态：每个采样点只有一次 `Option` 判别（[估计] <1 ns/点；**不是**绝对零成本）；
  `aoi_stats_enabled()` 在本 tick 入口判一次并缓存为局部 `bool`，所有点用 `if let Some(t)`；
  **不取 `Instant`、不写状态、不打印**。
- 开启态每趟搜索最多 12 次 `Instant::now`（sweep 2 + legacy 4 或 gate 6 + events 2 + death 2）。
- 为控制开销，`[AOI_SCAN]` 支持**抽样**：`scan_sampled` 只统计每 `MIR2_AOI_SCAN_SAMPLE` 趟
  （默认 `1` = 全采；建议 4–8 在有尖峰嫌疑时用）。该变量只在 `MIR2_AOI_STATS=1` 下解析一次，
  缺省/非法/0 ⇒ 1；关闭态不读环境。
- 计数（`touched_sum` 等）不受抽样影响：计数走零时钟的便宜增量，时间样本才抽样。

### 3.5 开销估计

| 状态 | 成本 | 依据 |
|---|---|---|
| 关（默认） | 每 tick 1 次 `OnceLock` bool + 每采样点 1 次 `Option` 判别；0 取钟/0 分配/0 打印 | 与 `aoi_idx_begin` 同模式；[估计] <1 ns/点 |
| 开、全采 | tick 级 ~9 读取 + 每趟 10–12 读取；4k 档 ≈800 趟/tick ⇒ ~0.8–1.0 万次 `Instant::now` | Windows QPC [估计] 20–50 ns/次 ⇒ **0.16–0.5 ms/tick**（占 104.73 的 0.15–0.5%） |
| 开、抽样 8 | 同上 ÷8 ⇒ **0.02–0.06 ms/tick**（≤0.06%） | 同上 |

直方图/求和只在采样写入与窗口边界做，O(1)/O(#maps)；相对 104.73 ms 可忽略。

### 3.6 对齐与 join 规则

- 行格式：`[AOI_OUT] ...` / `[AOI_SCAN] ...`，ASCII key=value、空白分隔，与 `[AOI_STATS]`/
  `[AOI_IDX]`/拟 `[AOI_MAP]` 同款；首 token 后接 `final=1 `（终值行）与
  `clock_ms/window_seq/tick_seq`，可逐值 join。
- 与 `MIR2_TICK_PROFILE`：`out_total_avg` 应 ≤ `[TICKPROF] World.OutputAoi` 同窗均值（差 = facade
  `prof_begin/end` 与 `run_tail_stage` 的记账开销 [估计] 微秒级）；二者窗口长度不同（TICKPROF 50 tick/10 s
  先到者，AOI 默认 500 tick），**只按均值比较，不逐 tick 对齐**。
- 与 `[AOI_STATS]`：同窗 `[AOI_SCAN] scan_count` 应等于 `[AOI_STATS] searches_in_window`
  （death 扫描不进 `searches` ⇒ 若含 death，差值 = death_count，行内单列后可对账）。
- 解析工具：tools/analysis/tickprof_parse.py 只扫 `[TICKPROF]`（第 121 行 `startswith` 判别），新行天然被忽略；证据脚本
  `p1-tickprof.py` 需扩计数（工具改动，不属本卡）。

### 3.7 红牙（一条主牙 + 变异靶点）

**T-AOB-1 `aoi_breakdown_off_zero_and_on_partitions`**（实现期新增，放 `aoi.rs` 测试模块）：

- 夹具（确定性）：`EntityStore` + `MapGrid` 2 图、2 玩家（`view_range=12`）+ 1 怪；玩家 A 在
  tick 6 因 `search_tick` 过期触发首扫，tick 10 移动一格触发窗口差分；`AoiStatsTestGuard` 控制门。
- 关态断言：`AoiStatsTestGuard::disabled()` 跑 20 tick ⇒ `aoi_stats_clock_calls_for_test() == 0`；
  `report_line` 不含 `[AOI_OUT]`/`[AOI_SCAN]`；既有 `aoi_stats_disabled_has_zero_counters_and_no_report`
  保持绿。
- 开态断言：20 tick 后取窗口快照：
  1. `out_count == 20`，所有键存在；
  2. 分区不变量成立：`|out_total − Σ段| ≤ max(2% × out_total, 5 µs)`；
  3. `scan_count == legacy_count + inc_count + death_count`，且 `[AOI_SCAN] scan_count` 与
     `[AOI_STATS] searches_in_window + death_count` 一致；
  4. gate 六相和与 gate 总时间逐样本比较，误差 ≤5%；`ev_scan_avg` 在无事件地图上仍 >0（证明测到了）。
- 行为等价：同夹具以开/关各跑一遍，`TickRecord` 与实体可见集快照逐项相等（复用
  `aoi_stats_behavior_equivalent` 口径）。
- **变异靶点（任选一，必须使 T-AOB-1 红）**：
  a) 去掉 `scan_count` 自增 ⇒ 断言 3 红；
  b) 把 `ev_scan` 样本计入 `legacy_cells`/`gate` 同一桶 ⇒ 分区或六相和红；
  c) 让 `begin` 无条件 `Some(Instant::now())` ⇒ 关态时钟计数 >0 红。
- 该牙不写时间阈值（CI 不比较绝对 ns），只断计数/分区/开关语义 —— 与既有 AOI_STATS 牙族同风格。

---

## 4. 成本假设排序（代码事实 vs 推断）

| 排名 | 段 | 代码事实（可证） | 推断（份额/依据） | 负责探针 |
|---|---|---|---|---|
| 1 | 增量 gate 本体（①–⑥，尤其 ⑤） | 每趟扫描全量枚举 `visible_actors` 并排序；4k 档 ≈667 玩家搜索/tick（1000 ms / 200 ms 步长），可见集可达数十–数百 | [推断] 30–60 ms（≈30–57%）；若 `ns_avg` 在 W1 显示单趟 40–90 µs 即坐实 | `[AOI_SCAN] gate_*` + W1 `ns_*` |
| 2 | 玩家事件扫描（第二趟 625 格） | 每个扫过的玩家再遍历整窗；事件格极少；每事件格 `events.iter().find` | [推断] 5–15 ms（5–14%） | `[AOI_SCAN] ev_*` |
| 3 | 外层逐实体门控/快照 | 每 tick 全实体 24 组件 `get_manual` + `monster_self_scans`；N≈1 万 | [推断] 5–15 ms | `[AOI_OUT] out_iter` |
| 4 | `begin_tick` 快照 + feed | 每 tick O(N) `store.get` + 格内 `position` + touched 派发 | [推断] 5–15 ms；`[AOI_IDX]` 可直接测 | `[AOI_IDX]` + W1 |
| 5 | `by_map` | 每 tick 全实体 `Transform` 查询 + 桶 push | [推断] 1–3 ms；C2 单列 | `[AOI_MAP]`（C2）/`out_bymap` |
| 6 | `sweep_departure_marks` | 每趟搜索调用；到期非空时对全表 `ids_sorted()` 逐个 24 组件 `get` 扫可见集（O(N×V)） | [推断] 均值≈0；P99 尖峰可达数 ms–数十 ms | `[AOI_SCAN] sweep` |
| 7 | `aoi_order`/元组装填 | 每 tick 对全部实体 push + `TickRecord.extend` 复制 1 万个 id | [推断] 0.5–2 ms | `[AOI_OUT] out_append` |

约束性代码事实：
- 104.73 ms 是段墙钟；若搜索趟数 ≈800，则每趟平均上限 ≈131 µs（含所有 tick 级摊派）——
  排名 1 若真占 30–60 ms，单趟 gate 需 37–75 µs，与 4k 可见集规模同量级 [推断]。
- `[AOI_STATS]` 未在 W-4k-true 开启 ⇒ 以上份额**全部未经测量**，不得当结论引用。
- 事件扫描与 `sweep` 都不在 `ns_*` 内 ⇒ 即使 W1 显示 `ns×searches` 只占 40%，也不代表其余 60% 是
  tick 级开销；必须先扣掉这两项再判 by_map/外层门控。

---

## 5. 窗口读数计划

1. **W1（零改码，最先）**：两臂同开 `MIR2_TICK_PROFILE=1 MIR2_AOI_STATS=1 MIR2_AOI_STATS_TICKS=150`。
   份额按**稳态段均值比**计算，**不做逐窗相除**：AOI 统计窗（默认 500 tick；W1 拟 150）与
   TICKPROF 窗（50 tick 或 10 s 先到）边界不同，慢 tick 下 10 s 臂会先切，逐窗配对会错位。
   做法：先按既有稳态窗口径（实体≥60% max、窗口均值≤2×预算、drain≥5 ms）选出两臂的稳态窗集合，
   分别求真值均值再相除——
   `share_scan = mean_windows(ns_avg × searches_per_tick) / mean_windows(OutputAoi)`
   ⇒ 扫描体（不含 sweep/begin_tick/事件）份额上界；
   `share_begin_tick = mean_windows(idx_avg × ticks_per_window) / mean_windows(OutputAoi)`；
   余量 = 事件 + 外层门控 + by_map + sweep + facade。
   若解析器坚持逐窗配对，替代做法是把 `MIR2_AOI_STATS_TICKS` 设到与 TICKPROF **同一有效窗**
   （需同时按 clock_ms 与 tick_seq 对齐，不能只按 tick 数），并在报告里写明对齐后的窗口数；
   判据阈值不变（§5.3）。
2. **W-AOB（本设计落地后）**：同一窗口加 `[AOI_OUT]`/`[AOI_SCAN]`，直接读七段份额；
   抽样默认全采，若自测显示开启态 `out_total` 相对关态偏移 >1%（同 pin A/B），把
   `MIR2_AOI_SCAN_SAMPLE` 设 4–8 重跑。
3. **判据（建议，总监定）**：
   - 若 gate 体 + 事件 ≥50% ⇒ AOI 优化列为第一优先级，O3 目标从这两段立项；
   - 若 20–50% ⇒ 先做外层门控/`begin_tick`/事件短路（低风险项），再做 gate；
   - <20% ⇒ 回到 by_map/数据布局/资源装卸与 facade 开销，另立迭代。
4. 所有窗口沿用 4k 真机口径与既有 pin/实体区间约束（DESIGN §4）；本卡不排窗口、不起栈。

---

## 6. 边界与不做

- 本卡**只出设计**：不改产品代码、不加探针实现、不构建、不起栈、不推 master；写集仅 `docs/`。
- 不重复 C2 的 by_map 规格；不重复宿主 `HostAoi*` 的出帧探针（wire 侧已测且可忽略）。
- 不做 O2/O3 的具体改动选型；不做事件短路/可见集缓存等优化（后续卡）。
- 与真同端口方案 B 无关；不占窗口端口、不连 `mir2_test*`。

## 7. 复现锚

```
git -C <repo> show bd5996663:mir2-rs/crates/world-bevy/src/aoi.rs | grep -n \
  'pub fn output_aoi_system\|pub fn search_view_range_with_updates\|pub fn search_view_range_incremental\|fn incremental_gate\|pub fn search_view_range_events\|fn begin_tick\|fn aoi_stats_tick'
git -C <repo> show bd5996663:mir2-rs/crates/world-bevy/src/world.rs | grep -n 'tick_tail_aoi\|prof_end(TickStage::OutputAoi'
git -C <repo> show bd5996663:mir2-rs/bins/game-svr/src/lib.rs | grep -n 'HostAoiDownlink\|fn drain_aoi_downlink\|fn drain_aoi_disappear_with_counts'
```
