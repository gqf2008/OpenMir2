# 区 k 跨区换图语义设计（与 map handoff P2-5 合流）

- 卡：`zonek-cross-zone-maptransfer`（issue `2c69fda23d`，tier L，设计稿阶段，**禁改代码**）
- 裁定来源：f9 落卡 comment `6878fded3a`（opc-b9 2026-12-08 分诊令原文）——**与 handoff 两阶段
  统一裁决，不得靠「跳过帧」实现**；设计并入 handoff 卡之后派工。
- 设计基线：master `89c3c875b`（P2-5 已并入，merge head `cc697c572`）；本文所有代码锚都在该
  工作树上用 `git grep` / `sed` 实测，只写**符号锚**（文件 + 符号名），不写行号。
- 上游设计件：`docs/map-handoff-p2-5-design-20261208.md`（commit `c6335fed2`，设计卡
  `openmir2-map-handoff-p2-5-design`；该文件未并入 master 树）。**长期可解析引用**：walgit 分支
  `card/map-handoff-p2-5-design`（`refs/heads/card/map-handoff-p2-5-design`）钉在同一 commit，
  以 `git show card/map-handoff-p2-5-design:docs/map-handoff-p2-5-design-20261208.md` 读取。
- 本文只定义语义与实施口径；实现与窗口证据另卡。窗口不属本卡。

## 0. 结论摘要（写死）

1. **迁移路径 = P2-5 三段提交换图 handoff（offer → prepared-ack → commit）**，与边界 handoff
   （两阶段、地图不变、只出入场帧）是**两个协议**：换图簇会改变客户端地图状态，不可回滚，
   所以只能在源区已释放后由**目标区**出簇。
2. **「目标图不归本区」在 zone 模式下的正式口径是「目标落点 `(map_id, x, y)` 的区归属
   不是本区」**（`RegionLayout::zone_of`），不是「整张图属于别区」——一张图可以被多个区按
   rect 分片；「整图在别区」只是它的特例。判定谓词统一为
   `World::route_target_is_local(map_id, x, y)`（注入 `MapHandoffRouter` 时按 rect；未注入时
   退回 map 级 `is_map_owned`）。
3. **三种结局，全部写死**：
   - **移交（handoff）**：开关开、目标区可达、目标区 registry 就绪 ⇒ 三段提交，目标区 commit
     后出**完整换图簇**；
   - **拒绝（refuse）**：开关关，或目标区 nack（缺 registry / 路由不符 / 落格失败 / 占位），
     或 prepared 超时 ⇒ 走位按失败回滚到走前格、**零帧**、计数 + 日志；
   - **禁止的第三种**：源区本地换图把玩家留在「别区 rect」里（静默错区）——这是本卡要消灭的
     现行为面，不得作为实现路径（见 §2 入口矩阵的「现状」列）。
4. **绝不跳过帧**：三条旧路径（世界侧 fail-closed / 宿主 `WRN`+跳过簇 / 跨片「不入下行」）
   在 P2-5 后一律降级为**不变式观测**（WRN + 计数；debug/用例断言，release 下无硬断言；正常恒 0，
   非 0 = 缺陷信号），不是实现路径。拒绝路径
   的客户端可见结果就是「走不动 / 无帧」，不是「少几帧的簇」。

## 1. 术语与归属口径

| 术语 | 口径 |
| --- | --- |
| map 级归属 | `World::is_map_owned(map_id)`（`owned_maps` 位图）。**zone 模式不调用 `set_map_ownership`⇒ 恒 true**；shard 模式按片设置。 |
| 区归属（zone 模式） | `RegionLayout::zone_of(map_id, x, y)`：按落点格返回区号。布局解析要求每张图被 span **完整覆盖且不重叠**（缺口即 `MapNotCovered`），所以区内任意格都有唯一归属。 |
| 节点谓词 | `MapHandoffRouter::node_of(map, x, y)`；zone 模式实现 `ZoneRouterMap`（包 `RegionLayout::zone_of`），shard 模式 `ShardRouterMap`（图级）。 |
| 本地判定 | `World::route_target_is_local`：注入了 router ⇒ `node_of == 本节点`；未注入 ⇒ `is_map_owned`（= 旧行为）。 |
| 边界换区（同图） | 玩家在同一张图内走出本区 rect ⇒ `zone_bounds` 置 `flags.handoff_pending`，走 L2-5 的**两阶段边界 handoff**（地图不变，只出入场帧），不属于本卡。 |
| 换图 handoff | P2-5 三段提交；本卡的对象。 |

## 2. 入口矩阵（master `89c3c875b` 现状 → 目标）

| 入口 | 代码锚（符号） | 现状（`MIR2_MAP_HANDOFF` 缺省 0） | 目标语义 |
| --- | --- | --- | --- |
| 踩 `MapRoute` 格走位换图（含 `CM_TURN` 原地 `walk_route_check`） | `world.rs` `route_enter` / `walk_route_check` / `RouteOutcome::Handoff`（映射为 `StepOutcome` 的 handoff 结果） | **router 只在开关开时注入**；开关关 ⇒ 退回 map 级恒 true ⇒ **源区本地换图**（静默错区，旧行为） | 开关开：`MapHandoffIntent` → 三段提交；开关关：**拒绝**（回滚、无帧），不得本地换图 |
| `SpaceMove` 技能（`SKILL_SPACEMOVE`） | `world.rs` `cast_space_move_spell`、`note_map_handoff_intent_for` | 只查 map 级归属（zone 恒 true）⇒ 源区本地落图/`switch_map_space`，可落在别区 rect | P2-5e：源区抽 RNG 并解析落格，产 intent；commit 后簇 + `SM_SPACEMOVE_SHOW`/`SHOW2` |
| `MoveToHome`（`BaseObjectMove`） | `world.rs` `base_object_move_player` | 同上 | 同 `SpaceMove`（`space_move_show` 变体） |
| 脚本/GM 传送（`switch_map` / `switch_map_space`） | `session.rs` `switch_map_inner` | 只查 map 级归属 ⇒ 源区本地改图 | **拒绝**：目标格不归本区 ⇒ 返回可区分错误 + WRN/计数；跨区传送待专用管理通道，另卡 |
| 登录/进世界落图 | `session.rs` `enter_map_at`；宿主 `decide_login_landing` | 登录落区已按 `zone_of` 分派（另有设计件） | 不在本卡；登记前置依赖 |
| 跨片 `MapChange` 下行过滤 | `lib.rs` `tick_phase_rest`（`accept_map_change` 判定） | 非本片 ⇒ 计数 + WRN、不入下行 | 本地：本地下行；外节点：投 offer（`map_change_handoff_offered` 已有计） |
| 宿主换图下行守卫 | `lib.rs` `drain_map_change_at_time` / `note_map_change_foreign_unexpected` | `!is_map_owned` ⇒ WRN + 跳过簇 | **不变式**：正常恒 0；非 0 即漏入口（缺陷），不再作为路径 |

**关键现状差（本卡要解决的）**：开关关（默认）时，zone 模式仍会**源区本地换图**到别区 rect，
客户端拿到的簇是源区构造的、玩家被错误的区模拟。这不是「跳过帧」，而是「错区出帧」，
同属不得作为验收形态的行为面。目标语义要求：**要么移交、要么拒绝**；拒绝的客户端结果是
无簇（走位失败），不允许本地出簇。

## 3. 目标协议（复用 P2-5，不改帧字节）

### 3.1 成功路径（移交）

```
T0 源区：入口命中「目标格属外区」⇒ MapHandoffIntent（不改坐标、不记 MapChange、不回滚）
        源区本拍不播触发步的移动帧；宿主缓存 (move_ident, from_x, from_y, 目标 (map,x,y))
T+1 目标区：tick_top 排 offer ⇒ 归属复核 ⇒ registry 就绪门（缺 ⇒ nack）
        ⇒ handoff_accept 暂存插入（invisible，不进 AOI，零帧）⇒ prepared{ok}
T+2 源区：排 prepared ok ⇒ 组关系捕获 ⇒ release_entity（离场帧走既有 departures）
        ⇒ A35-b 七表 detach ⇒ commit{epoch}
T+2/T+3 目标区：排 commit ⇒ provisional 转正（恢复可见性）⇒ **唯一** MapChange 记录点
        ⇒ 宿主下行段用 sessionwire::map_change_frames 出完整簇
        ⇒ 按缓存的 move_ident 在簇之后补移动帧 ⇒ commit_ack
```

帧契约（与 P2-5 设计件 §2.4 同构造，字节不改）：

- `633 SM_CLEAROBJECTS` → `634 SM_CHANGEMAP` → `766 SM_AREASTATE` + `54 SM_MAPDESCRIPTION`
  →（`SoftVersionDate≠0`）`11029 SM_SERVERCONFIG`；633/634/766/54/11029 为 **SelfOnly**。
- `SM_WALK`/`SM_RUN`/`SM_HORSERUN` 在簇**之后**由目标区补出（oracle 序）。
- `SpaceMove` 变体在 `634` 之后追加 `801/807`（`Route::Ref`，按观察者引用集扇出）；
  该变体随 P2-5e 落地。
- 出现帧由目标区 AOI 在该玩家进入可见集后按既有面广播。
- **目标区必须持有该图的 registry**（map_file/flag/desc）；缺 ⇒ nack，**禁止降级簇**。
  zone 模式这一前置由已批的 frame-degraded 卡（`5cc1188ac`，区副本 registry 接线）保证。

### 3.2 失败/拒绝矩阵（客户端不变量：未 commit ⇒ 零帧）

| 事件 | 源区 | 目标区 | 客户端 |
| --- | --- | --- | --- |
| 开关关（`MIR2_MAP_HANDOFF`≠1）且目标格属外区 | 走位回滚到走前格；`unowned_refusal_count` +1；WRN（登记项） | 不参与 | 走不动（无簇，无降级帧） |
| 目标区 nack：缺 registry | 回滚 + `handoff_refused`/`nack_missing_registry` + WRN | 不插入 | 无帧 |
| 目标区 nack：路由不符/落格失败/占位 | 同上（分桶计数） | 不插入 | 无帧 |
| prepared 超时（`MAP_HANDOFF_TIMEOUT_TICKS`） | 解冻 + 回滚 + `handoff_timeout` + WRN | 旧轮按租约清理 | 无帧 |
| prepared 后源区 detach 失败（断线/踢/软关） | `abort_after_release` 通知目标区 | 自删暂存，回 abort | 无帧 |
| commit 丢失（目标租约到期） | 收 abort；源已释放 ⇒ `commit_lost` **ERR 双死态报警** | 自删暂存 | 无帧（从未转正） |
| 重复 offer / ack 丢失 | 按 `(from, actor_id, epoch)` 幂等重发/重 ack | 去重表 | 无帧 |

所有「拒绝」都是**显式**的：计数 + WRN/ERR +（脚本传送）可区分错误码；不允许静默吞。
所有「未 commit」都必须零帧；目标区 `provisional` 在 commit 前不在 AOI 可见集。

### 3.3 不可见窗与冻结

- zone 模式有屏障：协议固定 2 拍完成 ⇒ **1 tick 玩家对两侧不可见**（设计件已登记）。
- 冻结面：`HandoffPending` 期间该 actor 不执行新命令、定时行为不推进、不写存档；
  断线/踢人/软关走既有路径（先解冻再走断线语义）。
- 该冻结面与 P2-5e 载荷完备性绑定；本卡只引用，不重复设计。

## 4. 卡面验收逐条映射

| 验收 | 本设计的落点 | 现状证据/待办 |
| --- | --- | --- |
| ① 区 k 会话换到别区拥有的图 ⇒ **明确迁移路径**（handoff/移交/拒绝口径写死） | §3.1 三段提交 + §3.2 拒绝矩阵 | 踩格路径已实现（P2-5，默认关）；**开关关时仍本地换图**（§2 关键差）待 ZK-2；`SpaceMove`/脚本传送待 ZK-3/ZK-4 |
| ② 客户端拿到**完整换图簇** | §3.1 帧契约；目标区 commit 出簇，缺 registry ⇒ nack | P2-5 窗口已证：簇 `[633,634,766,54,11029]` 四 run 同 raw sha、`move_map_change_unsupported=0`（单客户端、route 触发） |
| ③ **WRN 归零或转明确登记项** | `map_change_foreign_unexpected` = 不变式（正常恒 0）；`move_map_change_unsupported` = 0；handoff 失败计数分桶 | 旧「WRN+跳过簇」已转不变式；开关关时的「本地换图」登记为**待消除项**（ZK-2 落地后消失）；`SM_MOVEFAIL(28)` 与 `+GD` 次序属既有登记（见 §7） |
| 不靠跳过帧 | §3.2 客户端不变量 + §2 不变式列 | P2-5 已把三处旧路径转**不变式/路由**；本卡补「本地换图」这一残留形态 |

## 5. 决策建议与分阶段清单

### 5.1 决策（交总监/评审裁定）

- **D-1（谓词常开）**：zone 模式只要切片开启（`MIR2_ZONES` 布局存在），就注入
  `ZoneRouterMap`，**不再依赖 handoff 开关**。开关只决定「外目标 ⇒ intent」还是
  「外目标 ⇒ 拒绝」。理由：判定与执行解耦，开关关时也绝不静默错区；N=1/单区不受影响。
  **操作面后果（写死）**：ZK-2 合入后，切片栈在 `MIR2_MAP_HANDOFF=0` 下会**拒绝一切跨区路线**
  （回滚、无帧）——跨区传送要可用，部署必须显式 `MIR2_MAP_HANDOFF=1`；该开关是运行时配置项，
  须写进部署说明与窗口环境位。
  **登记（2026-12-09，47 裁定①）**：开关关 + **越界目标**（`zone_of == None`，只可能来自出图坐标：
  布局装载要求整图覆盖 `MapNotCovered`）⇒ `RouteOutcome::Failed`、回滚走前格、**不复位**（宿主
  泡点/金币复位支不跑）。与 oracle 分属**两个配置面**：oracle `CellValid` 对越界恒 true ⇒ 前置门放行
  ⇒ `AddToMap`（`CellMatch`）失败 ⇒ `RolledBack` 并复位；本仓在**落点谓词**即拒（zone 切片专属，
  oracle 无 zone 概念）。数据面未发现越界 route（47 记录：route 表由 MapInfo 生成，装载只校验源格
  与图名）⇒ **不取 T- 号**（该路径不进入单区 parity），登记在本设计件 + 牙
  `zonek_zk2_tests::out_of_layout_target_is_failed_without_rollback_reset`。
- **D-2（脚本/GM 传送拒绝）**：`switch_map`/`switch_map_space` 目标格不归本区 ⇒ 返回显式
  错误并计数；跨区传送如需保留，走专用管理通道（目标区 inbox），另卡定义。理由：脚本语义是
  同步换图，改成异步三段提交会改变脚本可观察行为。
- **D-3（默认开关）**：`MIR2_MAP_HANDOFF` 默认仍为 0（零行为变化）；**但 1 万验收/多区窗口
  配置必须显式 `=1`**，并在窗口证据里记录该环境位。多区部署若要默认开，另行裁定并登记。

### 5.2 阶段（每阶段可独立判红；判级见括号）

| 阶段 | 写集（预估） | 判据 |
| --- | --- | --- |
| **ZK-2**（D-1 落地，L） | 宿主区 k/区 0 构造处；谓词注入改为「切片即注入」；开关关分支 ⇒ 走位失败计数 | 两区合成牙：开关关 + 外目标 ⇒ **无本地 MapChange**、回滚、计数 +1；开关开行为不变；红牙：把注入收回开关内 ⇒ 必红 |
| **ZK-3**（SpaceMove/MoveToHome，**L 构造 + R 真机归 ZK-6**） | `world.rs` 两条入口产 intent；`map_handoff.rs` 落格解析与 801/807 补帧 | 构造级（L）：外图 SpaceMove ⇒ intent，commit 后簇 + 801/807，源区不本地换图；失败 ⇒ 回滚零帧。真机判据并入 **ZK-6**（见下），不得以构造级冒充 R 证据 |
| **ZK-4**（脚本/GM 传送拒绝，L） | `session.rs` `switch_map_inner` 的目标格谓词 + 错误码；调用方日志 | 外区目标传送 ⇒ 显式错误 + 计数、玩家不动、零帧；区内传送行为逐字节不变 |
| **ZK-5**（观测，L） | 计数接 TSV（P2-5f 口径：`map_handoff_intent/offered/prepared/committed/refused/timeout/commit_lost/provisional_expired`） | 列存在、窗口内可对账；缺列/吞计数 ⇒ 牙红 |
| **ZK-6**（R 窗口） | 无代码；两区栈 + `MIR2_MAP_HANDOFF=1` | ① 边界/传送点场景：`offered>0, prepared>0, committed>0, refused=0, timeout=0`；簇逐字节同单区；`move_map_change_unsupported=0`；② **SpaceMove 跨区场景**（ZK-3 的真机判据）：commit 簇之后出现 `801/807`，与单区同场景逐字节/逐字段一致；源区无本地换图帧；③ 不可见窗（可机判）：同一 epoch 的 `commit` 段 INF 与 `offer` 段 INF 的 **tick 差 ≤ 1**，且该 epoch 的 offer→commit 区间内**目标区下行/捕获对该 actor 零可见帧**（不可见期内无任何该 actor 帧）；数据源 = map_handoff 五段 INF（带 tick） + probe `frames.ndjson`（按 ident/接收者过滤） |

依赖：ZK-2 先于 ZK-3/ZK-4（谓词常开是共同前提）；ZK-5 可与 ZK-3 并行；ZK-6 需前三项合入。

**排期硬约束（ZK-2 × 既有装置）**：ZK-2（D-1 谓词常开）合入后，`zone_mapframe_rig` 的
`zone1_arm`（S=源图归区 1、route 目标图 D011 未列 ⇒ 宿主区 0）在开关关时被**拒绝**、开关开时由
**宿主区 0** 出簇——两侧都不再验证「区 k 自己出帧」。因此：
1. **`zonek-map-change-frame-degraded` 的 R 窗口证据必须在 ZK-2 合入前采集**（本文交付时的
   master 即满足：handoff 缺省 0、router 未注入 ⇒ 区 k 本地换图并出簇）；或
2. 另开小卡让 `zone_slice_layout` 支持把 route 目标图切进同一区（D011 入区 1），再重采。
本设计**不**用 ZK-2 后的口径回填旧窗口；旧窗口证据与 ZK-2 后行为分属两个配置面，须在证据
文件首行写明所用配置（`MIR2_MAP_HANDOFF` 值、布局串）。

## 6. 观测口径

- **不变式计数**（非 0 即缺陷）：`map_change_foreign_unexpected`（宿主下行，正常恒 0）、
  `move_map_change_unsupported`（降级簇，正常恒 0）、`cross_shard_map_change_refused`
  （防御位，正常恒 0）。
- **拒绝/失败计数**（可非 0，按原因分桶）：`unowned_refusal_count`（开关关/谓词拒绝）与
  P2-5 `MapHandoffCounters` 的 `refused` / `nack_missing_registry` / `timeout` / `commit_lost`（ERR）/
  `provisional_expired` / `dup_dropped`。**注意口径**：P2-5 计数目前只在进程内/INF 日志，
  `handoff_*` 六列 TSV 是区矩形边界 handoff 的计数器，**不是**本卡换图 handoff；TSV 列名
  （拟 `map_handoff_refused` 等）属 ZK-5 待接，不得混读。
- **INFO 五段**：意图/暂存接管/源区释放/目标区转正/提交完成；每条带
  `from/to actor chr map(x,y) epoch tick`。
- TSV 列：P2-5f 待接（ZK-5）；窗口判据以「TSV 全 0 + 五段 INF = 1/1/1/1/1」对账。

## 7. 已知偏差与登记（不在本卡消除）

1. **`+GD` ack 次序**：handoff 开时 A 臂 `+GD` 在簇前，oracle 在簇后（P2-5 引入、默认关；
   跟进卡「ack 次序对齐 oracle」）。
2. **B 臂簇后 `SM_MOVEFAIL(28)`**：既有 SpaceMoved 缺口（`movewire.rs` 模块头登记），非本卡引入。
3. **F8 覆盖**：post_moves 补帧走 `broadcast_ref_msg`（`include_self=false`），单客户端窗口不可
   观察；abort_after_release 未被注入 ⇒ 该窗口不构成 F8 覆盖（另有卡）。
4. **shard 模式**：`MIR2_MAP_HANDOFF=1` 在 shard 模式当前被显式忽略（P2-5d 未接）；
   本设计仅约束 zone 模式。
5. **登录落区**：属 `docs/issues/shard-session-placement-design-20261121.md`，本卡只保证
   「进世界后跨区换图不静默错区」。

## 8. 复现（只读）

```sh
# 入口与谓词（在 master 89c3c875b 的工作树）
grep -n "fn route_enter\|route_target_is_local\|StepOutcome::Handoff" mir2-rs/crates/world-bevy/src/world.rs
grep -n "fn switch_map_inner\|MapNotInShard" mir2-rs/crates/world-bevy/src/session.rs
grep -n "fn cast_space_move_spell\|fn base_object_move_player" mir2-rs/crates/world-bevy/src/world.rs
grep -n "drain_map_change_at_time\|note_map_change_foreign_unexpected" mir2-rs/bins/game-svr/src/lib.rs
grep -n "ZoneRouterMap\|ShardRouterMap\|MapHandoffRuntime" mir2-rs/bins/game-svr/src/map_handoff.rs
grep -n "fn map_change_frames" mir2-rs/bins/game-svr/src/sessionwire.rs
# 开关与注入点
grep -n "MIR2_MAP_HANDOFF\|set_map_handoff_router" mir2-rs/bins/game-svr/src/lib.rs
```

P2-5 窗口证据（引用卡 `openmir2-map-handoff-p2-5`，closed）：窗口 comment `477a803f` 与终裁
`fc7448ed`；证据根 `E:/UserTemp/opc/map-handoff-p2-5-window-20261209/`。

## 9. 与 P2-5 设计件的关系

- 协议、失败矩阵、载荷清单直接继承 P2-5 设计件（commit `c6335fed2`），本卡**不重开协议争论**。
- 本卡新增/收紧三点：**谓词常开（D-1）**、**脚本传送拒绝（D-2）**、**「本地换图」这一残留
  形态明确列为不得作为实现路径**。三点都不改帧字节。
