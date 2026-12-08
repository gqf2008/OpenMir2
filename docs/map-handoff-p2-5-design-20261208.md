# P2-5 跨片/跨区 map handoff 设计（design-only）

- 卡：`openmir2-map-handoff-p2-5-design`（issue `aa9404b7`，tier L，10k-shard-design §S2d 的 P2-5）
- 交付者：openmir2-2e（独立 worktree `.worktrees/map-handoff-p25`，分支 `card/map-handoff-p2-5-design`，
  基 `118c09048` = master）
- 日期：2026-12-08
- 范围：**设计稿 + 分阶段实施清单**；按卡面与总监口径**不写代码、不开分支、不动生产**。
- 锚约定：`docs/` 散文锚门禁止高 churn 文件（`bins/game-svr/**`、`crates/world-bevy/**`）的
  行号锚 ⇒ 本文用**符号锚**（文件 + 符号名），行号只作普通文本引用；精确行号证据见仓外
  `E:/UserTemp/opc/map-handoff-p2-5-2e.md` 与卡面 comment。
  本文所有代码锚均在 master `118c09048` 的工作树上实测（`git grep` / `sed`），不是凭记忆。

## 0. 结论摘要

1. **协议用三段提交（offer → prepared-ack → commit），不是现有边界 handoff 的两段**。
   理由见 §2.3：换图簇是**改变客户端地图状态**的不可逆帧，目标区提前出簇后一旦回滚，
   客户端会停在一张玩家不存在的图上；三段提交让「出簇」只在源区已释放后发生。
2. **三处合流点不是全部入口**：卡面列的三处里，world 侧那条（`switch_map_inner`）**不是
   TransMap 真正的入口**——踩格换图走的是 `route_enter`（`world.rs`（行 13278）），它在更早的位置
   fail-closed 并把走位回滚。另有 `SpaceMove` 两条（`world.rs`（行 9036） / `:9116`）也按
   「FindMap==null」吞掉跨区目标。设计把 5 处入口全部纳入，逐条给「现状→handoff 后」。
3. **已实现面可直接复用**：offer/ack 邮箱与超时回滚（`bins/game-svr/src/handoff.rs`）、
   跨区会话搬迁 A35-b（`detach_session_for_migration` / `deliver_session_migrations` /
   `restore_session`）、跨区帧邮箱（`cross_zone_frames.rs`）、离世帧第七面
   （`docs/issues/l2-5-step5b-depart-frames-design-20261123.md`）。P2-5 的新增面主要是
   （a）map-change 意图事件与三段提交；（b）shard 模式的传输层；（c）目标区出簇的 registry 前置。
4. **模式差异必须写死**：zone 模式（`MIR2_ZONES`）有两道屏障，可把不可见窗压到 1 tick；
   shard 模式（`MIR2_SHARDS>1`）**无跨片屏障**，ack 延迟上界只能靠重试+超时约束，
   不可见窗可能 >1 tick ⇒ 登记 D-*。两模式共用同一协议、不同传输。
5. **绝不靠跳过帧**：现三条路径都是 fail-closed 占位。P2-5 完成后它们只剩**不变式断言**
   （正常恒 0，非 0 = 缺陷信号），不是实现路径——与 maptransfer 卡（2c69fda2）验收逐条对应。

## 1. 现状核对（master 118c09048）

### 1.1 卡面三处合流点：实测锚与漂移

| # | 卡面写法 | 实测（118c09048） | 语义 |
| --- | --- | --- | --- |
| 1 | world `switch_map_inner`：`session.rs`（行 500），守卫 `:519-522` | `session.rs`（行 500）（fn）、守卫 `:518-520`（`is_map_owned` → `note_unowned_refusal` → `MapNotInShard`） | 局部换图的公共守卫；TransMap 主路径**不经过它**（见 §1.2） |
| 2 | 宿主 `drain_map_change_at_time`：`lib.rs`（行 28133-28139） | `lib.rs`（行 28134-28142）（`!world.is_map_owned(ev.map_id)` ⇒ WRN + `continue`，不发 TransMap 簇） | **防御性**：world 已 fail-closed ⇒ 正常不可达；可达即「world 侧漏了一个入口」 |
| 3 | 跨片 `cross_shard_map_change_refused`：`lib.rs`（行 48759-48771） | `lib.rs`（fn `tick_phase_rest` 行 48578；过滤点行 48764-48776；`!shard_runtime.accept_map_change` ⇒ 计数 + WRN，不入下行） | shard 模式的路由判定；zone 模式 `shard_runtime=single(0)` ⇒ `accept_map_change` 恒真 |

偏差处置：行号漂移（1 处 1–3 行、2 处约 1 行、3 处约 5 行）只影响阅读，不影响结论；
**真正的问题是卡面把 world 侧的入口写成了 `switch_map_inner`**，见下。

### 1.2 卡面未列的入口（设计必须覆盖）

| 入口 | 锚 | 现状语义 |
| --- | --- | --- |
| **TransMap 踩格（真正入口）** | `world.rs`（行 13236）（所在图必须归本 World，防御）；`world.rs`（行 13278）（`!is_map_owned(hop.dst_map_id)` ⇒ `failed=true`，走位回滚、不记 `MapChange`） | 玩家踩传送点去外图 = **走不动**（客户端无帧；与 `EnterAnotherMap` 前置失败同形） |
| `enter_map`（登录/进世界落图，`enter_map_at`） | `session.rs`（行 390-392）（fn `:358`） | 进世界目标图不归本 World ⇒ `MapNotInShard`。**属登录落区问题**（`docs/issues/shard-session-placement-design-20261121.md`），本设计不接管；登记为前置依赖 |
| `SpaceMove` 魔法（`SKILL_SPACEMOVE`） | `world.rs`（行 9036-9038） | `HomeMap` 不归本 World ⇒ 视同 `FindMap==null`：不抽、不动、不出帧 |
| `MoveToHome`（`BaseObjectMove`） | `world.rs`（行 9116-9118） | 同上 |
| `switch_map` / `switch_map_space` 直连调用方 | `session.rs:476/489` 的公开 API | 宿主其它路径（若有）同样 fail-closed；P2-5 后改为意图（§2.1） |

> `route_enter` 的注释已写「跨片 handoff 归 P2-5」——它是 P2-3a 留的**主**接缝；
> `switch_map_inner` 的守卫是**兜底**（spawn/其它直连路径）。

### 1.3 今日可达性矩阵

| 模式 | world 归属口径 | 踩格去外图是否可达「拒绝」 | 现观测 |
| --- | --- | --- | --- |
| N=1（默认） | 全拥有（`owned_maps=全 true`） | 不可达 | 零行为变化 |
| `MIR2_SHARDS>1` | 每片按 `ShardLayout` 拥有子集；非拥有图 1×1 stub | 可达：`route_enter` 判 `failed` ⇒ **走位回滚、静默**（客户端表现为走不动） | 无日志（只有 world 计数 `unowned_refusal_count`）；`cross_shard_route_refused` 在注册期计数 |
| `MIR2_ZONES>1`（`MIR2_ZONE_SLICING=1`） | 每区一个 World；`is_map_owned` 目前仍全 true（逐图归属未接，区按 **`RegionLayout` 的 rect** 划分） | **不可达**（map 级全拥有）；但踩格换到「另一个区 rect 覆盖的图」时会**本地换图**并由本区出帧（无跨区语义） | 区 k 的换图簇因 registry 缺失而**降级**（`move_map_change_unsupported`，见 frame-degraded 卡 2d9eff8a；该卡现已 needs-review、47 approve@5cc1188ac） |

⇒ P2-5 的触发谓词不能只看 `is_map_owned`：
- shard 模式：`ShardLayout::owns(local, map_id)` 是充分条件；
- zone 模式：必须用 `RegionLayout::zone_of(map_id, x, y)`（**目标格**所在区）——现存
  `HandoffRuntime` 的边界判定就是这个口径（`handoff.rs`（行 250） 附近的 `layout.zone_of(...) == Some(self.zone)`）。
设计统一为：**`route_owner(dst_map, x, y) -> Local | Foreign(transport)`**，一个谓词，两种实现。

### 1.4 已具备、可直接复用的机制

- `handoff::HandoffRuntime`（`bins/game-svr/src/handoff.rs`）：offer/ack 邮箱、每 tick 重发、
  `(src, id, epoch)` 去重、`HANDOFF_TIMEOUT_TICKS=3`、目标区 `handoff_accept`
  （`Promoted/Inserted/AlreadyHeld/RefusedOccupied/RefusedCell`，`world.rs`（行 4036-4053）、`:9676`）。
- A35-b 会话搬迁：`detach_session_for_migration`（`lib.rs`，fn 行 1686）搬 `ground/online/save/
  login_tail/aoi_total/shop/pending_cmds` + world 会话 `Left/actor_id=None`；
  `deliver_session_migrations`（`:1898`）跨锁搬运；`restore_session`（`:45032`）。
- 跨区帧邮箱 `cross_zone_frames.rs`（按 (dst,src) 分槽、恰好 1 tick、拒新）。
- 离世帧第七面（`drain_depart_frames` → `note_mirror_recipient(DepartFrames, …)`）。
- 区 0 与区 k 的 handoff 运行时构造点：`lib.rs`（行 3402）（区 k）、`:44182`（区 0）；
  `tick_top` 在 A 段、`after_phase2` 在 barrier2 之后（`lib.rs:3537/3626`、`44473`）。
- 会话搬迁驱动点（区 k）在**锁1 之后、barrier1 之前**（`lib.rs`（行 3563） 注释）——P2-5 的
  attach 必须沿用该位置约束。

## 2. 目标协议

### 2.1 参与者与状态机

参与者：源 World（实体/会话）、源宿主（`HostLoop`：displays/online/saves/ground…）、
传输（zone 邮箱或 shard 邮箱）、目标 World、目标宿主。

会话/实体状态：

```
InWorld ──(踩格/副本目标属外区)──> HandoffPending{frozen}
   HandoffPending ──(prepared-ack)──> Committed(源区释放实体/会话迁出)
   HandoffPending ──(nack / 超时)──> InWorld（解冻；走位按失败处理，无帧）
```

冻结定义（写死）：
- 该 actor 的**新命令**照常入队（保持收件人帧序），但在 `HandoffPending` 期间**不执行**
  （到期后按序执行或随迁；与 `pending_local` 的 A6 语义一致：只搬本 chr 的在飞命令）；
- **定时行为**冻结：`Run()` 段（体力/魔力恢复、毒、buff 计时、延迟消息）对该 actor 不推进；
  注意这是 dev（oracle 无此态），实现阶段必须逐项列出被冻结的定时面并在 D-* 登记；
- 存档：`HandoffPending` 期间不写该 chr 的存档（避免源区存档覆盖目标区状态）；
- 交易/寄售：跨界 = 离开范围 ⇒ 沿用 A35-b 的 `cancel_cross_zone_trade_and_selloff`
  （帧先发、两表不搬）；
- 组队/行会：组关系随人（A38），`GroupState` 捕获在 `release_entity` 之前（已有牙）。

### 2.2 序列（成功路径）

T0（源区，本 tick）：
1. 走位/技能判定命中「目标属外区」⇒ world 产生 `MapHandoffIntent`（**不**改实体坐标、
   **不**记 `MapChange`、**不**回滚走位——回滚留给失败路径）；
2. 宿主在本 tick 内把会话置 `HandoffPending`（冻结），并缓存触发步的
   `(ident=CM_WALK/CM_RUN/CM_HORSERUN, dir, steps)` 与目标 `(map,x,y, space_move_show)`；
3. `after_phase2`（barrier2 之后/锁外）投 `MapHandoffOffer{from, epoch, chr_name, gate,
   session_attrs, spec(全量 actor+会话载荷), trigger}`。

T+1（目标区，tick 顶）：
4. `tick_top` 排 offer ⇒ `route_owner` 复核（归属 + 落格可行）；
5. **暂存接管**：插入实体（`handoff_accept` 的 Inserted/Promoted 路径或新增 `insert_player`
   路径）+ 会话 attach（`deliver_session_migrations` 的既有机制；`OnlineRegistry`/`displays`/
   `ground`/`saves`/`router.assign` 均在此完成）；
6. 回 `ack{prepared, ok}`；**不**出任何帧、**不**进入 AOI 可见集（暂存态实体带
   `invisible=true` 或独立 provisional 标志，见 §7 开放问题 O2）。

T+2（源区，tick 顶）：
7. 源区排 ack：ok ⇒ 出**离场帧**（旧图观察者：`release_entity` → departures → SM_DISAPPEAR，
   复用第七面）；`detach` 会话表（A35-b）；发 `commit{epoch}` 给目标区；
   实体/会话不再回滚。

T+2（目标区，tick 顶之后的下行段）：
8. 收 `commit` ⇒ provisional 转正 ⇒
   **目标区出完整换图簇**（逐字节同 oracle 构造）：
   `SM_CLEAROBJECTS(633)` → `SM_CHANGEMAP(634)` → `SM_AREASTATE(766)`+`SM_MAPDESCRIPTION(54)`
   →（`SoftVersionDate≠0`）`SM_SERVERCONFIG(11029)` →（SpaceMove 时）`SM_SPACEMOVE_SHOW(801)`/
   `SM_SPACEMOVE_SHOW2(807)`；
   随后按触发步出移动帧（`SM_WALK(11)`/`SM_RUN(13)`/`SM_HORSERUN(5010)`，oracle 序：
   **簇在移动帧之前**，`lib.rs`（行 18956） 注释与 golden 同源）；再按 AOI 出入场。
   簇的接收者按帧分两类（`sessionwire::map_change_frames` 现有构造）：**633/634/766/54/11029
   为 `Route::SelfOnly`（只该玩家）**；**801/807 为 `Route::Ref`**（oracle `SendRefMsg`，
   按观察者引用集扇出，不是「只发玩家」）。移动帧/出入场按目标区 AOI 广播。

失败路径：见 §2.5。

### 2.3 为什么三段而不是两段

现有边界 handoff（`handoff.rs`）是两段：offer → 目标**立即提升/插入 + ack** → 源释放。
它能成立是因为边界跨界**不产生客户端可见的「地图状态」帧**（只有出入场帧，客户端地图不变）。
换图不同：

- 633/634 一旦到达客户端，客户端地图就变了；若随后回滚（源区超时判定失败），玩家回到旧图，
  客户端会停在目标图上（没有反向 634 的 oracle 语义可复用），且目标区已把玩家放进 AOI。
- ack 丢包 + 源区超时 + 目标区已插入 ⇒ **两个 World 同 id 实体并存**（现有两段协议的
  已知风险面；P2-5 不能把它带进「玩家」路径）。

⇒ 三段提交把「客户端可见的不可逆动作」放在**源区已释放之后**：任何在 commit 之前发生的
失败（nack/超时/目标区崩溃）都只回滚**暂存态**，客户端从未看到新图。代价是延迟 +1 拍
（zone 模式恒 2 拍 = 1 tick 不可见；shard 模式见 §2.7）。

### 2.4 帧内容与顺序（与 oracle 同构造）

- 簇构造函数：`sessionwire::map_change_frames`（`sessionwire.rs`（行 71））已产出
  633/634/766/54/11029/801/807 的 oracle 序；633/634/766/54/11029 为 `Route::SelfOnly`、
  801/807 为 `Route::Ref`；P2-5 只改**调用方**（目标区）
  与输入来源（目标区 registry/展示表），**不改帧字节**。
- 移动帧：源区不自己发这一拍的移动帧；目标区按缓存的 `(ident, dir, steps)` 用既有
  `drain_action_downlink`/`sync_display_dir` 同源构造（实现阶段须证明与单区路径逐字节一致）。
- 离场/入场：源区 `release_entity` → departures → SM_DISAPPEAR(30)；目标区按 AOI 出
  SM_OBJECTSHOW/`SM_SHOW` 等既有出现面（与镜像提升后的出现路径同构造）。
- **禁止**用降级簇（缺 map_file/flag/766/54）冒充 handoff 簇：目标区必须持有 registry；
  缺 registry ⇒ **拒绝 offer**（nack），不得出帧（§4.2）。

### 2.5 失败 / 回滚 / 超时 / 幂等矩阵

| 事件 | 源区 | 目标区 | 客户端 |
| --- | --- | --- | --- |
| offer 落点不属本区（路由错） | 收 nack ⇒ 解冻；走位按失败（回滚到走前格、无帧） | 不插入 | 无帧（= oracle EnterAnotherMap 前置失败） |
| 目标区落格失败 `RefusedCell` | 同上；计 `handoff_refused`+WRN | 不插入 | 无帧 |
| 目标区崩溃/邮箱丢失 | 超时（§2.7 上界）⇒ probe 重发；超过上限 ⇒ 回滚 + `handoff_refused` + WRN | — | 无帧 |
| ack 丢失 | 每 tick 重发同 epoch ⇒ 目标 `AlreadyHeld` 幂等再 ack | 去重表 + 重 ack | 无帧（未 commit） |
| commit 丢失 | 源区保持「已释放 + 等 commit-ack」，重发 commit ≤N 次 | 收不到 commit ⇒ provisional 租约到期 ⇒ **自删 provisional 并回 `abort`** | 无帧（目标区从未转正/出簇） |
| 源区 commit 重发耗尽 | 计 `handoff_commit_lost` + WRN（实体已在目标、源已释放 ⇒ 目标租约到期后会自删 ⇒ **需人工介入**：这是双死态，必须报警） | 同上 | — |
| 重复 offer（epoch 相同） | — | 丢弃，重 ack（不重复插入） | — |
| 重复 offer（epoch 更新） | 新一轮；旧轮若未 commit ⇒ 目标按租约清理旧轮 | 同 id 暂存只允许一个 epoch | — |

幂等键：`(from_zone_or_shard, actor_id, epoch)`，`epoch = 源区 pending 起始 tick`
（与 `handoff.rs` 同口径）。重试上限：offer 每 tick 重发直到 ack/超时；
commit 重发 `HANDOFF_COMMIT_RETRY=3`；provisional 租约 `HANDOFF_PROVISIONAL_TTL=6`（**本设计
建议值，实施卡按窗口实测调**，所有上限写进配置/常量并测试钉住）。

### 2.6 会话载荷清单（P2-5e 逐项对账）

必须随迁（源区 → 目标区），任何一项缺失都是状态丢失（10k §2.1.5 风险 4）：

| 面 | 现位置 | 现成机制 |
| --- | --- | --- |
| 位置/朝向/外观/视野 | world `Entity`/`Transform`/`MapBinding`/展示 | `MirrorSpec`（`world.rs`（行 3981））+ `restore_session` |
| HP/MP/属性/等级/经验 | world `Vitals/AbilitySnapshot/Progression` **与** host `GroundState.wabil` 双源 | A35-b 搬 `ground`；重建时以 host 为准（`lib.rs:17247/19059` 同步点） |
| 背包/仓库/金币/装备 | host `GroundState` / `StorageState` | A35-b 随 `ground`/`storage` |
| buff/毒/计时器/冷却 | world 组件（`BuffState` 等） | **无现成载荷** ⇒ P2-5e 新增（捕获/恢复点、牙） |
| 宝宝/分身 | world 实体（`master=`） | **无现成载荷** ⇒ P2-5e：随迁集合或明确释放（开放问题 O4） |
| 组队/行会 | world `GroupState` + 进程级 party/guild | A38（组关系）+ 进程级服务不搬 |
| 会话/路由/展示/存档 | host 各表 | A35-b 全套 |
| 脚本会话态/GM 会话 | host `SessionGround` | A35-b（整个 `ground` 结构） |

指纹对账（判定 R）：commit 前源区与目标区各算一份 `(map,x,y,hp,mp,buff集合,背包摘要,
组关系,宝宝集合)` 指纹；不等 ⇒ 拒绝 commit 并报告（fail-closed）。

### 2.7 时序与不可见窗

- zone 模式：屏障保证所有区在同一拍；协议固定 2 拍（T0 意图 → T+1 prepared → T+2 commit/出簇）
  ⇒ **1 tick 玩家对两侧都不可见的窗口**，登记 D-*（10k §2.1.1 已预告「中间一拍不可见」）。
- shard 模式：无跨片屏障，目标区可能在下一次任意 tick 处理 offer；不可见窗 = 1–3 tick
  （受重试/超时约束），**同样登记 D-***；不得用「源区继续模拟」掩盖——冻结就是冻结。
- 冻结期间若有外部事件（断线/踢人/软关），按既有路径处理（先解冻再走断线语义）。

## 3. 三处合流点「现状 → handoff 后」逐条对照

| 合流点 | 现状（118c09048） | handoff 后 |
| --- | --- | --- |
| world `switch_map_inner`（`session.rs`（行 518）） | 外图 ⇒ `MapNotInShard` | 保留 fail-closed（不变式）；**TransMap 主路径不再走它**——`route_enter` 产生 intent |
| world `route_enter`（`world.rs`（行 13278），卡面未列） | 外图 ⇒ `failed` ⇒ 走位回滚 | 外图 ⇒ `MapHandoffIntent`（不改状态、不回滚）；失败路径才回滚 |
| world `SpaceMove`/`MoveToHome`（`world.rs:9036/9116`，卡面未列） | 外图 ⇒ `FindMap==null`（不抽不动） | 外图 ⇒ 同 intent（`space_move_show` 变体；RNG 已在源区抽完，注意 §7 O5） |
| 宿主 `drain_map_change_at_time`（`lib.rs`（行 28134）） | 外图 ⇒ WRN + 跳过簇 | 正常不可达；保留为**不变式断言**（非 0 ⇒ 缺陷）。计数改名 `map_change_foreign_unexpected` |
| 跨片 `tick_phase_rest`（`lib.rs`，fn 行 48578；过滤点行 48764） | `!accept_map_change` ⇒ 计数 + WRN、不入下行 | 改为路由：本地 ⇒ 本地下行；外区 ⇒ 投 offer（`map_change_handoff_offered`），不再说「不入下行」 |
| （新）目标区下行段 | — | 收 commit ⇒ 出完整簇 + 移动帧 + AOI 出入场（§2.2 第 8 步） |

## 4. 与依赖卡口径

### 4.1 maptransfer（`zonek-cross-zone-maptransfer`，2c69fda2）

验收三条逐条映射：
1. 「区 k 会话换到别区拥有的图 ⇒ 有明确迁移路径」= §2.2 三段提交；
2. 「客户端拿到完整换图簇」= §2.4，且簇由**目标区**出；
3. 「WRN 计数归零或转明确登记项」= §3 的计数改名与 §2.5 的 `handoff_*` 计数。

### 4.2 frame-degraded（`zonek-map-change-frame-degraded`，2d9eff8a；现 needs-review，47 approve@`5cc1188ac`）

- 目标区出完整簇的前置 = 目标区有 `MapRegistry`/`ZoneMapView`（634 的 map_file、766/54 的
  flag/desc）。**P2-5 把「缺 registry ⇒ nack」写死**：不得用降级簇冒充 handoff 簇。
- 依赖顺序：frame-degraded 先落地（或与 P2-5b 同批），否则 zone 模式目标区恒 nack、P2-5
  只能在 shard 模式验收。
- 「不得把降级帧当 handoff 帧」= §2.4 末段。

### 4.3 「不得靠跳过帧」

三条现路径（WRN+continue / 静默失败 / 不入下行）在 P2-5 后**都不是实现路径**：
- world：intent（不再失败）；
- 宿主：不变式（正常恒 0）；
- 跨片：路由（投 offer）。
任何一条仍以「跳过」收场 = 实现未完成，门禁判红。

## 5. 分阶段实施清单（每阶段可独立判红/绿）

共同门禁（每阶段）：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --
-D warnings`、`cargo test --workspace`、`cargo run -p msgcodegen -- --check`、
`docs_anchor_gate --prose --base <合并目标>`、工具门全量；N=1 两树 stdout 等价
（`n1_stdout_equivalence`）。判级：触及移动/时序/帧 ⇒ **R**；纯装置/文档 ⇒ L。

| 阶段 | 写集 | 判据（红/绿） | 回滚点 |
| --- | --- | --- | --- |
| **P2-5a** 意图事件（world 侧） | `crates/world-bevy/src/session.rs`、`world.rs`（route_enter/SpaceMove 两处）、`components.rs`（flags 如需）、`region_loop.rs`（镜像 spec 不动） | 单区：外图目标 ⇒ **不**回滚走位、产生 1 条 intent、`unowned_refusal_count` 不增；单区无外图 ⇒ 全部既有 golden 不变；牙：删 intent 分支 ⇒ 回滚断言红 | 开关 `MIR2_MAP_HANDOFF=0` 默认关 ⇒ 走原 fail-closed |
| **P2-5b** 协议骨架 + zone 传输 | `bins/game-svr/src/handoff.rs`（新 `MapHandoff` 邮箱/epoch/租约）、`lib.rs`（tick_top/after_phase2/下行段）、`sessionwire.rs`（仅调用方） | 2 区合成夹具：intent→offer→prepared→commit→目标区出簇（逐字节 golden）；nack/超时/ack 丢失/commit 丢失 4 条注入各恰红一条用例 | 同上开关 |
| **P2-5c** zone 模式端到端 | 无新文件；`lib.rs` 接线 + `docs/` D-* 登记 | 2 区 1k 边界/传送点窗口：`handoff_offered>0, prepared>0, committed>0, refused=0`；`move_map_change_unsupported` 不再增长；客户端收簇序 633→634→…→移动帧；不可见窗 ≤1 tick | 开关关 ⇒ 恢复 fail-closed |
| **P2-5d** shard 模式传输 | `bins/game-svr/src/shard.rs`（新邮箱或复用）、`lib.rs`（shard 循环接 tick_top/下行） | N=2 构造级：两片各自 World，跨片换图完整簇；`cross_shard_map_change_refused` 归 0（防御位保留） | 开关关 |
| **P2-5e** 载荷完备 + 指纹 | world 组件捕获/恢复（buff/冷却/宝宝）、`lib.rs` 会话包扩展 | 源/目标指纹逐项相等；失败注入 ⇒ 指纹不等 ⇒ 拒绝 commit（红）；牙：删任一载荷项 ⇒ 对应用例红 | 同上 |
| **P2-5f** 观测/文档/窗口 | `perf_counters`、TSV 列、docs 设计件收口 | 计数列齐全、R 窗口 2-map 场景对账（10k §S2d 判据 ①–④） | 文档可回退 |

阶段依赖：a → b → c；a → d（d 可与 c 并行，依赖 b 的协议层）；e 依赖 b；f 收口。

## 6. 观测（每阶段计数/日志）

- 计数：`map_handoff_intent / offered / prepared / committed / refused / timeout /
  commit_lost / provisional_expired / dup_dropped`（进程级，perf TSV 新列）；
- 保留并改名：`unowned_refusal_count`（world，defensive）、`cross_shard_map_change_refused`
  （防御位，正常恒 0）、`map_change_foreign_unexpected`（宿主防御断言）；
- 日志：每阶段一条 INF（`handoff 意图/接管/提交/转正`，带 `from/to actor chr map(x,y) epoch tick`）；
  失败一条 WRN + 计数；不得静默。

## 7. 开放问题（实施卡裁定项）

| # | 问题 | 建议 |
| --- | --- | --- |
| O1 | 玩家实体在目标区是「镜像提升」还是「重建」 | 边界 handoff 先镜像后提升（同 id）；换图 handoff 目标区无镜像 ⇒ `Inserted` 路径 + host wabil 重建；需统一 `handoff_accept` 的 player 分支 |
| O2 | provisional 的可见性实现 | `Entity.invisible=true`（已有字段）或新增 `HandoffProvisional` 组件；前者影响 AOI 谓词，需牙 |
| O3 | buff/冷却/宝宝的载荷位置 | P2-5e 先列「源区持有面」清单，逐项定捕获点 |
| O4 | 宝宝随迁 vs 释放 | oracle 宝宝随主人换图（`RM_MAPCHANGED`）；建议随迁集合（同 offer），否则登记行为差 |
| O5 | SpaceMove 跨区 RNG 站点归属 | 落点在源区抽（分片后 RNG 已按区私有，属既有偏离）；只搬结果，不在目标区重抽 |
| O6 | shard 模式不可见窗上界 | 无屏障 ⇒ 以重试/超时约束；窗口实测后写死 D-* |
| O7 | 登录落区（`enter_map` 外图）是否并卡 | 不并：属 `docs/issues/shard-session-placement-design-20261121.md`；P2-5 只保证 log in 后不跨 |

## 8. 证据与复现（只读命令）

```sh
# 锚点核对（在 118c09048 的 worktree）
grep -n "is_map_owned" mir2-rs/crates/world-bevy/src/session.rs mir2-rs/crates/world-bevy/src/world.rs
grep -n "is_map_owned(ev.map_id)\|accept_map_change" mir2-rs/bins/game-svr/src/lib.rs mir2-rs/bins/game-svr/src/shard.rs
grep -n "fn route_enter\|is_map_owned(hop.dst_map_id)" mir2-rs/crates/world-bevy/src/world.rs
grep -n "fn map_change_frames" mir2-rs/bins/game-svr/src/sessionwire.rs
grep -n "SM_CLEAROBJECTS\|SM_CHANGEMAP\|SM_SPACEMOVE_SHOW" mir2-rs/crates/protocol/src/messages.rs
```

实测锚表（本机 2026-12-08，master `118c09048`）：

| 符号 | 文件:行 |
| --- | --- |
| `switch_map` / `switch_map_space` / `switch_map_inner` 守卫 | `world-bevy/src/session.rs:476 / 489 / 500, 518-520` |
| `enter_map_at` 归属守卫 | `world-bevy/src/session.rs`（行 390-392）（fn `:358`） |
| `route_enter` 所在图断言 / TransMap 外图分支 | `world-bevy/src/world.rs:13236-13239 / 13278-13281` |
| `cast_space_move_spell` 归属守卫 | `world-bevy/src/world.rs`（行 9036-9038） |
| `base_object_move_player` 归属守卫 | `world-bevy/src/world.rs`（行 9116-9118） |
| 宿主换图下行守卫 | `game-svr/src/lib.rs`（行 28134-28142） |
| 跨片路由拒绝 | `game-svr/src/lib.rs`（fn `tick_phase_rest` 行 48578，过滤点 48764-48776）；`game-svr/src/shard.rs`（行 1029-1034） |
| `map_change_frames` | `game-svr/src/sessionwire.rs`（行 71-140） |
| `handoff_accept` / `MirrorSpec` | `world-bevy/src/world.rs:9676 / 3981` |
| handoff 运行时 | `game-svr/src/handoff.rs`（`tick_top:190`、`after_phase2:379`） |
| A35-b detach/attach | `game-svr/src/lib.rs:1677 / 1898 / 45032` |
| 帧号 | `protocol/src/messages.rs:270/271/361/367/168/170/190/396` |

## 9. 卡面偏差与建议（供卡内 comment）

1. 卡面 `session.rs`（行 519-522） → 实为 `:518-520`；`lib.rs`（行 28133-28139） → `:28134-28142`；
   `lib.rs`（行 48759-48771） → 实测 `fn tick_phase_rest` 行 48578、过滤点行 48764-48776（漂移不影响结论）。
2. **卡面把 TransMap 主入口写成 `switch_map_inner`**，实际入口是 `route_enter`
   （`world.rs`（行 13278））；`switch_map_inner` 是兜底。建议卡面补一行。
3. 卡面未列 `SpaceMove`/`MoveToHome` 两条入口——跨片 SpaceMove 是常态玩法（HomeMap 可能在
   别片），设计已纳入。
4. 卡面「交付：设计稿（docs/）」与「不含代码、**不开分支**」字面冲突。总监裁定（2026-12-08）：
   「不开分支」按「不开产品代码分支」执行——**允许 docs-only 分支入库**（单 ref 推 walgit，
   commit 只加设计稿）。本文入库路径 `docs/map-handoff-p2-5-design-20261208.md`；仓外副本
   `E:/UserTemp/opc/map-handoff-p2-5-2e.md` 保留作证据。
5. 依赖卡 frame-degraded 已 needs-review（47 approve@`5cc1188ac`）：P2-5c 的 zone 模式验收
   以它合入为前提（目标区 registry），否则只能在 shard 模式验收。
