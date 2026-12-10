# World 全量 ECS 迁移 P0：组件图 / 资源图 / tick 系统图（S3+）

> 卡片：`openmir2-world-ecs-migration`（tier R，P0 = 架构设计与组件骨架，**不改生产行为**）。
> 日期：2026-11-13。分支：`card/world-ecs-migration`，base `9f8cdf248`。
> 组件骨架落点：`mir2-rs/crates/world-bevy/src/components.rs`（P0 只编译、只做 round-trip 测试，不接生产）。

---

## 0. 结论摘要（先读这一节）

1. **这是 S3+ 的完整组件化路线**：把 `crates/world/src/entity.rs` 的 **151 字段大组件 `Entity`**
   拆成 **25 个细粒度 ECS 组件**（151/151 字段全覆盖），而不是「再加几个 tick 系统」。
   P0 交付组件布局与适配器形状；S3 起按切片把字段从 `Entity` 搬出、把段逻辑搬进系统。
2. **与旧卡的关系**：旧卡 `openmir2-world-bevy-migration` 的 S1（EcsStore + TickRunner 骨架）
   与 S2（性能调优）**已完成并合入** master `f5170a8e`（approve `e6d8de59`）；S3+ 当时按
   `docs/AGENTS.project.md` §4.2.2 与 §6.0-5 **暂缓**（避免与 M2/M3 验收争写集）。
   Owner 2026-11-13 指令要求全量迁移 ⇒ 视为**解冻**，本卡是新执行卡。**不重复 S1/S2**。
   **退役目标（旧卡 owner 裁决 `de11cdd4`，必须纳入）**：最终形态**不是**两个 crate 长期并存，
   而是 `world-bevy` 承接 entity/tick/map+aoi/combat/session 全部 API（含其余模拟模块）后
   **删除 `crates/world` 与 workspace 成员**；`tests/parity` 与 `tick_bench` 改指向 `world-bevy`。
   S3–S4 = map+aoi / combat+session 及其余模块，S5 = 切换并删除（§6.3/§6.7）。
3. **tick 系统图有一条硬结论**：现有 4 阶段 `Clock/Command/Simulate/Output` 在
   「每段一个系统、构建期歧义即失败」的目标下**需要扩展**。原因是 `TickRunner` 的歧义检测是
   `LogLevel::Error`，而所有模拟段都要 `&mut Entity`/组件 + `ResMut<Rng>` ⇒ 同阶段必冲突。
   替代方案是**一个单体 exclusive `Simulate` 系统**（一个 `fn(&mut World)` 串行跑完所有段，零歧义）。
   评审 P2-4 指出「4 阶段不可能」是**过度表述**；Leader scope_ruling 选了前者：
   S3a 做**一次 TickStage 契约变更**，把 Simulate 展开成「每段一个阶段」的线性链（见 §4）。
   两条路都能保住「显式顺序 + 构建期歧义即失败」，选择「每段一阶段」是为了后续每段独立成系统。
4. **S3a 试点切片 = `DupState`（3 字段）**：两个消费点（`World::check_dup_obj` + 宿主
   `apply_get_start_point_after_tick`）、无存档面、已有专项用例
   `crates/world/tests/check_dup_obj_vectors.rs`，是最小可独立验证的落点（见 §5.2）。
   **S3b 已落地**：`Transform`（4）+ `MapBinding`（6）从 `Entity` 删除（剩 **138** 字段），
   真值在 `world-bevy` 组件；读取经 `EntityStore::get` 的三组件只读视图 `EntityRef`，
   写入经 `transform_mut`/`map_binding_mut`；`World::maps` 在 tick 边界移入
   `mir2_world_bevy::MapsRes`，AOI 刷新是注册在 `TickStage::OutputAoi` 的系统
   （`aoi::output_aoi_system`，按 `AoiIds` 槽位顺序扫描，不迭代 `Query`）。
5. **P0 未改任何生产路径**：`crates/world` 的 `Entity` / `EntityStore` / `World` 一行未动；
   新增组件骨架与 `#[cfg(test)]` 适配器；五门全绿、golden/parity 不变。

---

## 1. 起点：S1/S2 已有什么，S3 从哪里开始

| 面 | S1/S2 已交付（`f5170a8e`） | S3+ 起点（本卡） |
| --- | --- | --- |
| 实体存储 | `World::entities: EntityStore` 已是 `mir2_world_bevy::EcsStore<Entity>` 的薄适配层；槽位顺序 / LIFO 空闲槽 / 代际号语义保持 | `EcsStore<T>` 当前**只承载单一组件 `T`**；需要扩展「同一实体上的多组件」访问（S3a 前置，见 §6.2） |
| tick 骨架 | `TickRunner`（`Schedule` + `SingleThreadedExecutor`）、`TickStage::{Clock,Command,Simulate,Output}`、`STAGE_ORDER`、构建期歧义检测 | `Command` / `Simulate` / `Output` **空**；只有 `advance_clock_system` 注册在 Clock |
| 顺序资源 | `SlotOrder`（槽位顺序句柄）、`TickOrder`（本 tick 业务 id 顺序）；`bevy_bridge::collect_tick_order_system` 已写好 | `collect_tick_order_system` **尚未注册**；`TickOrder` 目前无填入者 |
| 业务逻辑 | 全部仍在 `World` 的串行方法里（`tick_head` / `tick_tail` + 各模块函数） | 逐段迁入系统（§4/§5） |
| **退役路线** | 旧卡 owner 裁决 `de11cdd4`：**目标不是长期并存** | S1/S2 = entity+tick/存储调优；S3–S4 = map+aoi / combat+session（含其余模拟模块）；S5 = `tests/parity`/`tick_bench` 切 `world-bevy`、删 `crates/world` 与 workspace 成员（§6.3/§6.7） |
| 判据 | 三份 golden（`tests/parity/world/golden/{basic,session,combat}.txt`）逐字节不变；S2 相对门禁 P50 ≤ 10%、P99 中位数 ≤ 30%（500/1000/2000 三档） | 每切片沿用同一判据，**diff 必须为 0** |

S1/S2 的四条硬约束（沿用，不重新解释）：

1. 单线程 executor（禁 `MultiThreadedExecutor` / `bevy_tasks` 并行 API / `rayon` / `crossbeam`）；
2. 遍历顺序只来自显式槽位索引，`Query` 迭代序不是契约；
3. `TickStage` 是唯一系统顺序契约（注册入口收窄 + 歧义检测 = Error）；
4. 迁移验收 = 原判据不降级（golden/parity diff = 0、P99 不劣化）。

---

## 2. 架构边界（不得越界）

照 `docs/AGENTS.project.md` §4.2.2：

```
网关 Actor（tokio per-connection：连接/协议/会话/认证/限流）
    -> 输入 channel（玩家操作意图）
地图/副本：无头 bevy_ecs World（权威模拟：移动/战斗/AI/Buff/掉落/技能判定；固定 tick）
    -> 输出 channel（命令/事件）
同步层（自研：AOI 快照 + 带宽优先级）
全局服务 Actor（聊天/组队/公会/拍卖/邮件/DB）
```

- **ECS 只做地图/副本世界模拟**。连接/会话/认证/限流、聊天/组队/公会/拍卖/邮件、持久化与
  崩溃恢复、跨图分布式，**都不进 ECS**。
- `World::sessions: SessionRegistry` 只承载「谁在图内、离开事件」这类**模拟侧存在性**，
  不是认证/连接会话；字段在迁移中保持 facade（宿主所有）。按退役路线，`session.rs` 的**代码**
  在 S4 迁入 `world-bevy`（world 要能删），但它的边界不变：连接/认证/限流仍是 actor。
- `GroupState` 是**实体侧**组队状态（`GroupOwner`/`GroupMembers` 等 oracle 玩家字段）；
  组队协议与跨实体编排仍属全局服务 actor，不因本组件进 ECS。
- `MerchantState` 是商人实体的模拟状态；交易/补货的持久化仍在宿主/DB 侧。
- 仓库**没有** `World.cheats` 字段：作弊面是实体位（`admin_mode`/`super_man`）与宿主
  `bins/game-svr` 的 GM 命令处理器（actor 侧），不新增 ECS 资源。

---

## 3. 组件图（151 字段 → 25 组件）

### 3.1 总表

| # | 组件 | 字段数 | 形态 | 说明 |
| --- | --- | --- | --- | --- |
| C1 | `CoreIdentity` | 2 | 具体 | `id` / `name`；`id` 同时是存储键 |
| C2 | `Transform` | 4 | 具体 | `x` / `y` / `map_id` / `view_range` |
| C3 | `Appearance` | 5 | 具体 | `race` / `race_img` / `appr` / `light` / `name_color` |
| C4 | `Vitals` | 13 | 具体 | HP/MP/DC/AC/MAC/命中/敏捷/抗性/不死加成/HitSpeed |
| C5 | `AbilitySnapshot<B>` | 1 | 泛型载荷 | `abil: Option<BaseAbil>` |
| C6 | `Progression` | 6 | 具体 | 职业/不死系/等级/经验/杀怪经验 |
| C7 | `Flags` | 13 | 具体 | 隐身/管理员/石化/SuperMan/攻击模式等布尔位 |
| C8 | `PvpState` | 5 | 具体 | PK 点/标记/颜色时刻/配偶/攻城图死亡位 |
| C9 | `LifeCycle` | 8 | 具体 | 死亡/幽灵/时刻/可复活/已结算/直接 Die |
| C10 | `MapBinding<V,E>` | 6 | 泛型载荷 | 入图位/可见集/可见事件/活跃位/tick 标记/VerifyTick |
| C11 | `BuffState` | 14 | 具体 | 毒/状态位/`status_time`/心灵启示/魔法盾/`ExtraAbil` |
| C12 | `PlayerRunState` | 13 | 具体 | 幸运/倍率/随机号/烈火/双龙 |
| C13 | `DupState` | 3 | 具体 | 重叠推挤（**S3a 试点**） |
| C14 | `Inventory<S>` | 1 | 泛型载荷 | `use_items: [UseItemSlot; 13]` |
| C15 | `DropState<D>` | 5 | 泛型载荷 | 金币/掉落物/三个禁止掉落门 |
| C16 | `CombatAttribution` | 4 | 具体 | `LastHiter` / `ExpHitter` + 两个时刻 |
| C17 | `Recovery` | 3 | 具体 | `HealthTick` / `SpellTick` / `AutoRecoveryTick` |
| C18 | `Revival` | 4 | 具体 | 复活戒指/火球戒指粘滞位 + 复活时刻 |
| C19 | `SlaveState` | 11 | 具体 | 主人/宝宝表/克隆体/叛变与召唤等级 |
| C20 | `SpawnBinding<C,D>` | 4 | 泛型载荷 | 城堡绑定/MonGen 下标/ZenTime/ctor 抽数 |
| C21 | `MonsterClassState` | 19 | 具体 | 类专用字段（CowKing/Elf/SoccerBall…） |
| C22 | `AiState<A>` | 1 | 泛型载荷 | `AnimalState` 整块 |
| C23 | `MerchantState<M>` | 1 | 泛型载荷 | `Option<MerchantState>`（商人身份门） |
| C24 | `NpcState<N>` | 1 | 泛型载荷 | `Option<NpcState>`（固定 NPC 身份门） |
| C25 | `GroupState` | 4 | 具体 | 组队四字段 |

合计：**25 组件 / 151 字段**。泛型载荷 8 个（C5/C10/C14/C15/C20/C22/C23/C24）是
**依赖方向的迁移缝**：`world-bevy` 不能依赖 `world`，P0 不复制 100+ 字段的镜像结构
（复制会立刻产生两份真值）；S3 落点再决定把载荷类型的数据定义搬进 `world-bevy`
（方法留 `world`）还是放进新的 `mir2-world-types` 小 crate。

**退役约束**：泛型载荷只是过渡。按 `de11cdd4` 的退役路线，S3 起必须把载荷数据的**定义**
迁入 `world-bevy`（或 `mir2-world-types`），S4 收口为具体类型；S5 删除 `crates/world` 时
`components.rs` 的泛型参数、`[dev-dependencies] mir2-world` 与 `#[cfg(test)]` 适配器一并删除
（它们只为「两 crate 并存期」服务）。

### 3.2 逐组字段与读写点

> 位置一律写**文件 + 符号**（不写行号：`crates/world/**` 是高 churn 区，行号锚会腐烂）。
> 「读点/写点」列的是**主消费面**，不是穷举；迁移时以 `rg` 实况为写集依据。

#### C1 `CoreIdentity`：`id`, `name`

- 读点：`world.rs::World::tick_head`/`tick_tail`（`TickRecord.processed`）、`aoi.rs::visible_snapshot`、
  `session.rs::SessionRegistry`、`merchant.rs::merchant_ids_sorted`、`npc.rs::npc_ids_sorted`、
  `bins/game-svr` 的 downlink/feature 帧面。
- 写点：`world.rs::World::add_entity`、`mongen.rs::initialize_monster`、`merchant.rs::insert_merchant`、
  `npc.rs::insert_npc`；生成后不可变。
- 迁移序：**S4c（最后）**。`id` 是 `EcsStore` 索引键（组件与索引各一份、以索引为准），
  `name` 帧面引用广。

#### C2 `Transform`：`x`, `y`, `map_id`, `view_range`

- 读点：`aoi.rs::search_view_range_with_updates` / `search_view_range_death` / `update_visible_gay`、
  `map.rs::MapGrid` 的格子 API（`cell_valid` / `add_map_object` / `remove_map_object`）、
  `monai.rs::walk_to` / `wondering` / `goto_target_xy`、`space_move.rs::space_move_get_rand_xy`、
  `world.rs::verify_map_time`。
- 写点：`world.rs::try_step` / `enter_world` / `leave_world` / `push_now` / `rush_now`、
  `monai.rs::walk_to`、`slave.rs::recall_slave_target`、`castle.rs` 的防御单元落图。
- 迁移序：**最后（S3b）**，与 `MapBinding` + AOI 同切片。`x`/`y`/`map_id` 是格子索引键，
  字段搬出后必须与 `MapGrid` 的格子登记**原子**更新（不能出现「组件已改、格子未改」的中间态）。

#### C3 `Appearance`：`race`, `race_img`, `appr`, `light`, `name_color`

- 读点：`monai.rs`（race 门/主动寻敌）、`combat.rs::race_is_animal` / `is_attack_target_*`、
  `aoi.rs`（观察者分类）、`bins/game-svr` 的 feature/downlink（`race_img`/`appr`/`light`/`name_color`）。
- 写点：`mongen.rs::apply_monster_class_constants` / `initialize_monster`、
  `merchant.rs::insert_merchant`、`npc.rs::insert_npc`、`world.rs` 的 `name_color` 更新。
- 迁移注意：`race`（行为轴）与 `race_img`（外观轴）**不是同一字段**（商人 `race=10` /
  `race_img=50`），组件里也保持两个字段。`race` 使用面约 96 处，本组**不按「外观=低风险」
  排早**。
- 迁移序：S4b（与 `LifeCycle`/`Flags` 同波）。

#### C4 `Vitals`：`hp`, `max_hp`, `mp`, `max_mp`, `hit_speed`, `dc`, `ac`, `mac`, `hit_point`, `speed_point`, `anti_magic`, `anti_poison`, `undead_power`

- 读点：`combat.rs`（`get_attack_power*` / `attack_success` / `struck_damage`）、
  `buff.rs::damage_health`、`world.rs::clamp_overflow_abilitys`、`monai.rs` 的命中/伤害段。
- 写点：`buff.rs::damage_health`、`combat.rs`、`world.rs::tick_tail` 的 HP/MP 钳制、
  `bins/game-svr` 的 `apply_ability_to_entity`（宿主 RecalcAbilitys 等价物）。
- 存档面：HP/MP/DC/AC/MAC 等经宿主会话 `wabil` 同步进出存档（`bins/game-svr` 的
  `build_save_record` / `apply_ability_to_entity`），组件化后**同步函数仍是唯一存档入口**。
- 迁移序：S4a。

#### C5 `AbilitySnapshot<B>`：`abil`

- 读点：`slave.rs::apply_derived_slave_recalc`、`monai.rs` 的 `RecalcAbilitys` 等价段。
- 写点：生成/克隆/奴隶重算路径。
- 迁移序：与 C4 同片（懒取快照语义不能被重排）。

#### C6 `Progression`：`job`, `life_attrib`, `level`, `mon_exp`, `exp`, `max_exp`

- 读点：`combat.rs`（经验结算）、`world.rs::settle_deaths`、`bins/game-svr` 升级/经验段。
- 写点：击杀经验、升级、脚本/DB 登录。
- 存档面：`level` / `exp` 由宿主经验段写回会话记录。
- 迁移序：S4a。

#### C7 `Flags`：`invisible`, `hide_mode`, `fixed_hide_mode`, `ob_mode`, `nasty_mode`, `attack_mode`, `in_safe_zone`, `admin_mode`, `stone_mode`, `super_man`, `rush_mode`, `want_ref_msg`, `stick_mode`

- 读点：`aoi.rs`（过滤器与阻挡）、`monai.rs`（隐藏门/攻击目标门）、`combat.rs`（保护目标/攻击门）、
  `world.rs`（移动/推挤/死亡路由）。
- 写点：GM/脚本命令（宿主）、`bins/game-svr` 登录、魔法效果段。
- 迁移注意：`super_man` 的「回满」发生在 `tick_tail` 最前（oracle `BaseObject.Run` 首段），
  不能与死亡结算换序。
- 迁移序：S4b。

#### C8 `PvpState`：`dear_human`, `pk_point`, `pvp_flag`, `pvp_name_color_tick`, `die_in_fight3_zone`

- 读点：`combat.rs::is_attack_target_player*`、`world.rs::check_pk_status`、`death_drop`。
- 写点：`world.rs::set_pk_flag` 等价段、GM 命令、登录。
- 迁移序：S4a（写入面窄、无 RNG）。

#### C9 `LifeCycle`：`death`, `ghost`, `death_tick`, `ghost_tick`, `can_re_alive`, `re_alive_tick`, `death_settled`, `die_called`

- 读点：`world.rs::settle_deaths` / `tick_tail`、`aoi.rs`（死亡扫描/幽灵过滤）、
  `monai.rs`、`mongen.rs`（复活/幽灵清理门）。
- 写点：`world.rs::settle_deaths`、`monai.rs`、`mongen.rs`、`slave.rs::slave_list_cleanup_all`。
- 迁移序：S4b。`death`（约 58 处）/`ghost`（约 39 处）跨段引用多，不能早拆。

#### C10 `MapBinding<V,E>`：`add_to_mapped`, `visible_actors`, `visible_events`, `is_visible_active`, `processed_tick`, `verify_tick`

- 读点：`aoi.rs` 全部扫描/差集函数、`monai.rs::monster_self_scans`。
- 写点：`aoi.rs::update_visible_gay` / `search_view_range*`、`world.rs::verify_map_time`、
  `session.rs::enter_map_at`。
- 迁移序：S3b（与 Transform/AOI 原子切片）。

#### C11 `BuffState`：`poisoning_tick`, `green_poisoning_point`, `char_status`, `char_status_ex`, `status_time`, `transparent`, `show_hp`, `show_hp_tick`, `show_hp_interval`, `magic_shield`, `un_magic_shield`, `extra_abil`, `extra_abil_times`, `extra_abil_flag`

- 读点：`buff.rs`（`BuffSystem::do_work` / `get_char_status` / `damage_health` 读毒）、
  `magic.rs` / `magic_effect.rs`（隐身/盾/心灵启示）、`world.rs::expire_extra_abil`。
- 写点：`buff.rs`、`magic.rs`、`magic_effect.rs`、`world.rs`。
- 迁移注意：buff 段**不抽 RNG**（源码注释是显式口径）；`status_time` 只有写入点、
  没有周期衰减（oracle 递减循环被注释），不要「补」衰减。
- 迁移序：S4b。

#### C12 `PlayerRunState`：`luck`, `power_rate`, `power_rate_time`, `kill_mon_exp_rate`, `kill_mon_exp_rate_time`, `exp_rate_tick`, `random_no`, `bo_power_item`, `power_item`, `fire_hit_skill`, `latest_fire_hit_tick`, `twin_hit_skill`, `latest_twin_hit_tick`

- 读点：`combat.rs`（`get_attack_power_player` 的 Luck）、`world.rs::expire_player_run_state`、
  `bins/game-svr` 的 P27 经验/攻击倍率段、脚本 `<$RANDOMNO>`（待接线）。
- 写点：`bins/game-svr` 的 P27/P32 宿主段、技能层（烈火/双龙未移植，当前恒 false）。
- 迁移序：S4b。

#### C13 `DupState`：`bo_duplication`, `dup_start_tick`, `check_dup_obj_tick`

- **消费点有两个**（P0 评审 P2-1 修正，不是「唯一消费点」）：
  1. `world.rs::check_dup_obj`（重叠推挤段：3s 门、≥2 首次观测、推挤门）；
  2. **宿主** `bins/game-svr/src/lib.rs::apply_get_start_point_after_tick` 每 tick 读取在线玩家的
     `check_dup_obj_tick`，用 `dup_tick_fired(tick == now)` 决定是否覆盖 `GetStartPoint` 的
     `HomeMap/HomeX/HomeY`。
- 写点：`world.rs::check_dup_obj`（门内落 `now`）、`EntityStore::insert`（ctor 缺省 `false/0/0`）、
  `world.rs::add_entity` / `session.rs::enter_map_at`（按 ctor 时刻重盖 `check_dup_obj_tick`）。
- 存档面：无（纯内存）。
- **S3a 已落地**：三字段从 `Entity` 删除，真值在 `world-bevy` 的 `DupState` 组件；
  读写经 `EntityStore::dup_state` / `dup_state_mut`（业务模块不持有裸 `Query`），宿主读点同步改为
  `world.entities.dup_state(actor_id)`。专项用例 `crates/world/tests/check_dup_obj_vectors.rs`。


#### C14 `Inventory<S>`：`use_items`

- 读点：`combat.rs`（`StruckDamage` 的 13 槽耐久循环）、`death_drop.rs::DropUseItems`、
  `slave.rs`（装备 Shape 判定）。
- 写点：`bins/game-svr` 的 `sync_use_items_to_entity` / `sync_use_item_slot_to_entity`、
  穿脱装备段。
- 存档面：`DuraMax` / `Desc[14]` 随槽进存档（`bins/game-svr` 的 `human_items_for_save`、
  `build_save_record`），迁移不得丢。
- 迁移序：S4c（与存档面一起最后动）。

#### C15 `DropState<D>`：`gold`, `drop_items`, `angry_ring`, `no_drop_use_item`, `no_item`

- 读点：`world.rs::settle_deaths` / `death_drop.rs`、`mongen.rs`（生成时预算）。
- 写点：`mongen.rs` / `combat.rs`（掉落预算）、GM `GIVE`。
- 迁移注意：掉落预算在**生成时**一次性消费 RNG（S1/D3 结论），不是每 tick 成本；
  迁移不得把它挪进每 tick 系统。
- **命名登记**：组件字段是 `items`，对应 `Entity.drop_items`（`Vec<DropItem>` 类型不变）；
  P0 适配器显式映射 `drop_items -> items`，这是 151 字段里**唯一**的改名。
- 迁移序：S4a。

#### C16 `CombatAttribution`：`last_hiter`, `exp_hitter`, `last_hiter_tick`, `exp_hitter_tick`

- 读点：`world.rs::expire_hitters` / `settle_deaths`、`combat.rs`、`slave.rs`、`death_drop.rs`。
- 写点：`combat.rs` 的 `set_last_hiter` 等价段。
- 迁移注意：PL-1 硬前置——玩家 `LastHiter` **快照**必须发生在 `expire_hitters` 之前
  （供宿主段 P32 读清理前的值）。系统阶段顺序必须保留这条。
- 迁移序：S4a。

#### C17 `Recovery`：`health_tick`, `spell_tick`, `auto_recovery_tick`

- 读点/写点：`stamina.rs`（恢复段）、`monai.rs`、`world.rs`。
- 迁移序：S4a。

#### C18 `Revival`：`revival`, `revival_tick`, `un_revival`, `flame_ring`

- 读点：`bins/game-svr` 的 P32 宿主段（`revival_tick` 60s 门）、`combat.rs`。
- 写点：宿主 `RecalcAbilitys` 等价段（粘滞锁存：`|=`，**没有**置 false 的写入点）。
- 迁移序：S4b（与宿主段边界一起验证）。

#### C19 `SlaveState`：`master`, `slave_relax`, `slave_list`, `special_children`, `is_slave`, `is_clone`, `slave_exp_level`, `slave_make_level`, `master_royalty_tick`, `master_tick`, `class_slave_list`

- 读点：`slave.rs`（`slave_list_cleanup_all` / `check_royalty` / `recall_slave`）、
  `monai.rs`（跟随/叛变）、`aoi.rs`（克隆体观察者分类）。
- 写点：`slave.rs`、`mongen.rs`、`special_monster.rs`。
- 迁移注意：`special_children`（BeeQueen/SpiderHouse）与 `class_slave_list`
  （ScultureKing `_mSlaveObjectList`）是**不同 C# 字段**，不得合并。
- 迁移序：S4c（AI 切片的一部分）。

#### C20 `SpawnBinding<C,D>`：`castle_binding`, `mon_gen`, `mon_gen_zen_time`, `ctor_draws`

- 读点：`monai.rs`（城堡门/墙 Run、MonGen 死亡门）、`mongen.rs`（复活/ZenTime）。
- 写点：`mongen.rs::initialize_monster` / `apply_monster_class_constants`、`castle.rs` 挂图。
- 迁移序：S4a（生成时写一次，无 RNG 重放问题）。

#### C21 `MonsterClassState`：`come_out_value`, `attack_range`, `use_magic`, `danger_level`, `n550`, `class_attack_tick`, `bo_is_first`, `dig_down_tick`, `appear_start_tick`, `guard_direction`, `siege_lock_count`, `jump_time`, `crazy_ready_mode`, `crazy_king_mode`, `crazy_count`, `crazy_ready`, `crazy_time`, `old_hit_time`, `old_walk_time`

- 读点/写点：`monai.rs`（MB 系列 `Run` 覆写）、`mongen.rs::apply_monster_class_constants`、
  `ctor_fold.rs`、`special_monster.rs`。
- 迁移序：S4b（与 AI 切片相邻，但字段全在少数类分支里，可先拆）。

#### C22 `AiState<A>`：`ai`

- 读点/写点：`monai.rs`（约 173 处，全部字段里最多）、`aoi.rs`（`search_tick` 自扫门）、
  `world.rs::tick_tail`。
- 迁移注意：**不在 P0 拆 `AnimalState` 的内部字段**——拆内部字段会产生 40+ 个新引用面，
  是另一个量级的改动。先整块搬。
- 迁移序：S4c（最后的大块之一）。

#### C23 `MerchantState<M>`：`merchant`

- 读点/写点：`merchant.rs`（`insert_merchant` / `merchant_tick` / 交易 API）、
  `monai.rs`（跳过商人）、`aoi.rs`（`entity_cell_type`）。
- 迁移注意：`Option` 的 `Some/None` 是商人**身份门**（不按 race 判定）。
- 迁移序：S4c。

#### C24 `NpcState<N>`：`npc`

- 读点/写点：`npc.rs`（`insert_npc` / `npc_tick` / `npc_run`）、`monai.rs`（显式跳过）。
- 迁移注意：`Some` ⇒ 固定 NPC；`monster_ai_tick` 与 `npc_tick` **不得双驱**。
- 迁移序：S4c。

#### C25 `GroupState`：`allow_group`, `allow_group_re_call`, `group_owner`, `group_members`

- 读点/写点：`party.rs`（`party_create_group` / `party_add_group_member` / 死亡退组）、
  `world.rs`、`bins/game-svr` 组队命令段。
- 边界：组队**服务编排**仍是全局 actor；本组件只是实体侧字段。
- 迁移序：S4b（与玩家运行态同片，字段引用面不大）。

### 3.3 字段覆盖与迁移顺序的输入

- **覆盖**：25 组件合计 2+4+5+13+1+6+13+5+8+6+14+13+3+1+5+4+3+4+11+4+19+1+1+1+4 = **151**。
  P0 的 round-trip 用例（`components::tests::split_and_apply_round_trip_all_151_fields`）
  对每个字段赋非缺省值后做 `Entity -> 25 组件 -> Entity`，用全字段 `Debug` 相等作判据。
  **S3a/S3b/S4a/S4b 起**：`DupState` 的 3 个字段（S3a）、`Transform` 的 4 个与 `MapBinding` 的 6 个
  字段（S3b）、S4a 的 41 个字段（Vitals 13 + AbilitySnapshot 1 + Progression 6 +
  SpawnBinding 4 + DropState 5 + CombatAttribution 4 + Recovery 3 + PvpState 5）、
  S4b 的 80 个字段（Flags 13 + LifeCycle 8 + Appearance 5 + MonsterClassState 19 +
  PlayerRunState 13 + GroupState 4 + Revival 4 + BuffState 14）已从 `Entity`
  删除（真值在组件），`Entity` 剩 **17** 字段（S4c 待迁的 CoreIdentity 2 + AiState 1 +
  SlaveState 11 + MerchantState 1 + NpcState 1 + Inventory 1）；用例更名为
  `split_and_apply_round_trip_all_remaining_fields`（只比较 `Entity` 主组件），
  对应适配器随字段删除（改用 `EntityRef` 只读视图 / `EntityMut` 可写视图 / `EntitySpawn`
  生成期载体）。
- **使用量**（Leader 统计，作为拆分顺序输入）：`ai` 173、`x` 101、`race` 96、`y` 95、
  `map_id` 88、`hp` 62、`death` 58、`ghost` 39。
  ⇒ **热点字段最后拆**；叶子组先拆。这和 §5 的波次一致。
- **迁移波次**：
  1. **S3a 试点**：`DupState` + 系统化骨架（TickStage 扩展）。
  2. **S3b 地图/AOI**：`Transform` + `MapBinding` + AOI + `MapsRes`（世界脊柱）。
  3. **S4a 叶子/生成期/属性**：`SpawnBinding`、`DropState`、`CombatAttribution`、`Recovery`、
     `PvpState`、`AbilitySnapshot` + `Vitals` + `Progression`。
  4. **S4b 玩家/Buff/生命周期**：`PlayerRunState`、`GroupState`、`Revival`、`BuffState`、
     `LifeCycle`、`Flags`、`Appearance`、`MonsterClassState`。
  5. **S4c AI/宝宝/商人/NPC/物品**：`AiState` + `SlaveState`（含 `process_run_counts` 旁挂表
     → 组件）、`MerchantState`、`NpcState`、`Inventory`、`CoreIdentity`。
  6. **S5 切换并删除**：parity/tick_bench/bins 改指 `world-bevy`；删 `crates/world`。

### 3.4 组件 `Default` 与 `EntitySpawn::new` 的非零缺省差异（迁移防漂移）

P0 组件大多 `derive(Default)`，但 `EntitySpawn::new`（各 `BaseObject` ctor 等价物）有**非零 ctor 缺省**。
**任何 S3+ 路径都不得用 `Component::default()` 直接造实体**，必须走统一 bundle 构造器（复刻
`EntitySpawn::new` 的值），否则行为会静默漂移。逐项差异（评审 P2-5）：

| 组件 | 字段 | `EntitySpawn::new` 缺省 | 派生 `Default` |
| --- | --- | --- | --- |
| `Transform` | `view_range` | 5 | 0 |
| `Appearance` | `name_color` | 255 | 0 |
| `Vitals` | `hp` / `max_hp` | 100 / 100 | 0 / 0 |
| `Progression` | `level` | 1 | 0 |
| `PlayerRunState` | `power_rate` / `kill_mon_exp_rate` | 100 / 100 | 0 / 0 |
| `BuffState` | `poisoning_tick` | `BUFF_EPOCH_MS` | 0 |

其余组件（含 S3a 的 `DupState`：`false/0/0`）的派生 `Default` 与 ctor 缺省逐字段相同。
`DupState` 的缺省由 `EntityStore::insert` 统一插入；落图时刻的重盖由 `add_entity`/`enter_map_at` 负责。

> **S4a 落实（2026-11-13）**：非零 ctor 缺省由 `EntitySpawn` 载体给出（`CTOR_HP`/`CTOR_MAX_HP`/
> `CTOR_LEVEL`），`EntityStore::insert` 消费 `SpawnParts` 整 bundle 挂 8 个 S4a 组件（缺任一即
> panic）。组件 `Default` 仍是 0/0/0；契约由 `s4a_component_ctor_defaults_match_entity_new`
> 与 `insert_uses_spawn_ctor_bundle_not_component_defaults` 两条用例钉住（`Transform::default()`
> 误用会触发后者）。

---

## 4. 资源图（`World` 字段 → Resource / facade）

### 4.1 分类

| 类别 | `World` 字段（代表） | S3+ 归宿 | 理由 |
| --- | --- | --- | --- |
| 时钟 | `clock_ms`, `tick_seq`, **`game_time`** | `clock_ms`/`tick_seq` 已是 `TickClock` 资源；`game_time`（昼夜桶，`World::refresh_game_time` 刷新）随 tick 边界同步，S3+ 可并入 `WorldClockRes` | 现在两处各一份（facade 写进资源、跑完读回），必须收敛；`game_time` 是可变的模拟时钟派生值，**不是**只读配置 |
| 随机源 | `rng`, `rng_attack` | `RngRes` / `RngAttackRes`（已存在 `RngRes`） | RNG 消费者次序是契约；资源只能有**一个**所有者 |
| 世界数据 | `maps` | `MapsRes`（S3b） | 格子表与 AOI 同切片；`SessionRegistry` 仍 facade |
| 会话存在性 | `sessions` | **facade**（模块代码 S4 迁 `world-bevy`） | 连接/认证属 actor；`SessionRegistry` 只承载进/出图与 depart 事件 |
| buff 系统 | `buffs` | `BuffRes`（S4b） | `BuffSystem` 是实体外的旁挂状态 |
| 城堡/行会 | `castles`, `actor_guilds`, `guild_allies`, `guard_castle_crime`, `castle_name_colors` | `CastleRes` 等（城堡切片） | 与实体切片解耦；公会**服务**仍 actor |
| 只读配置 | `item_catalog`, `mon_random_add_value`, `need_exps`, `combat_config`, `party_cfg`, `b4_cfg`, `b5_cfg`, `pet_slave_cfg`, 各 `*_time`/`*_rate`/`*_level`；名字表 `bee_name`/`spider_name`/`zuma_names` | 不可变 `WorldConfig` 资源包 | 宿主 tick 前灌入；系统只读（名字表是启动期装载后只读） |
| 命令输入 | `pending: VecDeque<Command>` | `CommandQueue` 资源（S3a） | Command 阶段的唯一输入面 |
| 输出/事件累积 | `pending_*`（AI 攻击、武器磨损、城堡结构、RefMsg、特殊生成…）、`fire_burn_events`, `dig_out_events` | 分阶段输出资源 + `TickRecord`（S3a+） | 每段产出、Output 阶段统一转抄 |
| 段内旁挂表 | `process_run_counts`, `attack_poison`, `attack_weapon_strong` | S4c/S4a 改成**实体组件**（按 id 查的 HashMap 是组件化的直接候选） | 旁挂表可消除哈希随机性/生命周期同步问题 |
| 段内游标 | `merchant_position`, `merchant_pass_tick`, `npc_position`, `npc_pass_tick`, `lamp_tick`, `pk_check_tick`, `spirit_mutiny_tick`, `event_sight`, `event_registered` | 随段迁入对应资源/组件 | 现在都是 facade 字段 |
| 段内初始化位 | `buff_pass_tick`, `lamp_tick_initialized`, `pk_check_tick_initialized` | 随所属段迁入对应游标资源 | 只是「首次运行」标记，不是模拟状态；与对应 tick 字段同所有者 |
| 诊断 | `last_tick`, `tail_phase_log`, `player_hiter_snapshot`, `by_map_scratch` | facade / scratch 资源 | `by_map_scratch` 是 AOI 复用缓冲，不能跨阶段共享 |
| 开关 | `ai_enabled`, `merchant_enabled`, `npc_enabled`, `buff_enabled`, `isolate_attack`, `slave_self_delay_enabled`, `refmessage_delay_enabled` | **facade** | 宿主起世界时设一次；不是模拟状态 |
| 驱动器 | `owner_thread`, `clock_runner` | `TickOwnerThread` 资源 + runner | 已部分在资源里 |
| 存储本体 | `entities: EntityStore` | facade（内含 bevy `World`） | 对外 API 不变；S3a 扩展多组件访问 |

> 本表是**类别级**分类（`World` 共 84 字段），不是逐字段枚举；归类规则是：可变模拟状态 →
> 资源/组件，只读启动配置 → `WorldConfig`，诊断/开关 → facade，存储/驱动器 → 现有资源或 facade。
> 评审 P2-3 指出的 `game_time`、`*_initialized`、名字表已显式列入上表。

### 4.2 所有权规则（避免双真值）

1. 每个字段**同一时刻只有一个所有者**：要么 facade 字段，要么资源/组件；不允许长期双写。
2. 过渡期的合法双写只有「**tick 边界一次性同步**」：进入 schedule 前 facade → 资源，
   跑完资源 → facade（`clock_ms`/`tick_seq` 现在就是这个形态）。同步点必须集中在一处，
   且 `cfg(debug_assertions)` 断言两侧相等。
3. 段内**禁止**跨所有权读写：系统读资源、facade 读字段会形成两条真值。
4. 写集层面：S3 起每个切片在「搬字段」的同一个提交里完成「搬真值」。

### 4.3 关于 `cheats`

`World` 没有 `cheats` 字段。GM/作弊面 = 实体位（`admin_mode`/`super_man`）+ 宿主
`bins/game-svr` 的 `gmcmd`（actor 侧）。本迁移**不**把 GM 命令塞进 ECS。

---

## 5. tick 系统图

### 5.1 现状段序（`World::tick` = `tick_head` + 宿主段 + `tick_tail`）

`tick_head` 内部顺序（源码注释与实现一致，这里按 `World::tick_head` / `World::tick_tail` 的符号列）：

| # | 段 | 现符号 | 建议阶段 | 抽 RNG？ | 串行约束 |
| --- | --- | --- | --- | --- | --- |
| 0 | 线程断言 + 时钟 | `advance_clock_system` | `Clock` | 否 | 已注册；每 tick 只跑一次 |
| 1 | 命令 FIFO | `sim_command_stage_system`（段内 `while let Some(cmd) = queue.pop_front()`），逐臂 `World::apply_command` → `enter_world_impl`/`leave_world_impl`/`try_step_impl`/`attack_once_impl`/`spawn_monster_now_impl`/`push_now_impl`/`rush_now_impl`/`butch_now_impl`/`butch_effect_now_impl`（**P7 起无内联 `match cmd`**） | `Command` | **是**（攻击/推挤/生成掉落） | 必须**逐条 FIFO**，一个系统；不得拆散/并行 |
| 2 | PL-1 玩家命中者快照 | `player_hiter_snapshot` 填充 | `SimHiterSnapshot` | 否 | 必须在 #3 之前（读清理前的值） |
| 3 | 命中者过期 | `World::expire_hitters` | `SimExpireHitters` | 否 | 在 #2 之后 |
| 4 | 非玩家死亡结算 | `World::settle_deaths(false)` | `SimSettleDeaths` | **是**（掉落/经验） | 在命令后；玩家死亡留到 tail |
| 5 | 宝宝自投递 | `World::deliver_self_delay_msgs` | `SimSelfDeliver` | 可能有（魔法/治疗） | 在宝宝清表之前 |
| 6 | `ExtraAbil` 过期 | `World::expire_extra_abil` | `SimExtraAbil` | 否 | |
| 7 | 地图事件 | `World::run_map_events` | `SimMapEvents` | 可能有（事件分支） | |
| 8 | 宝宝清表 | `slave::slave_list_cleanup_all` | `SimSlaveCleanup` | 否 | 在死亡结算之后 |
| 9 | buff | `World::buff_tick` | `SimBuff` | **否**（显式口径） | `buff_enabled` 门 |
| 10 | 怪物 AI | `monai::monster_ai_tick` | `SimMonsterAi` | **是（重）** | `ai_enabled` 门；按槽位顺序 |
| 11 | NPC | `World::npc_tick` | `SimNpc` | **是** | 必须在商人之前（oracle `ProcessNpcs` → `ProcessMerchants`） |
| 12 | 商人 | `World::merchant_tick` | `SimMerchant` | **是** | 在 NPC 之后 |
| 13 | 玩家 Run 到期 | `World::expire_player_run_state` | `SimPlayerRunExpiry` | 否 | |
| 14 | 重叠推挤 | `World::check_dup_obj` | `SimDup` | **是（有门）** | 在 Run 到期之后 |
| 15 | 输出转抄 | `record.*.append(&mut pending_*)` | `OutputDrain` | 否 | 每向量内保持发生序 |
| 16 | 玩家 SuperMan 回满 | `Entity::run_super_man_refill`（`tick_tail` 的玩家循环） | `TailSuperManRefill` | 否 | oracle `BaseObject.Run` 首段，**先于**玩家死亡结算 |
| 17 | 玩家死亡结算 | `World::settle_deaths(true)` | `TailPlayerDeaths` | **是** | 在宿主段 P21..P32 之后、SuperMan 回满之后 |
| 18 | VerifyMapTime + 钳制 | `World::verify_players_map_time` | `TailVerifyMapTime` | 否 | 在 AOI 之前 |
| 19 | AOI | `search_view_range_with_updates` / `search_view_range_death` / `search_view_range_events` | `OutputAoi` | 否 | 按地图、地图内按槽位顺序 |

宿主段（`bins/game-svr` 驱动，P21 装备复检 … P32 复活戒指）**仍在宿主**，不在 ECS；
它夹在 `tick_head` 与 `tick_tail` 之间，是 facade API 的一部分。

### 5.2 RNG 消费者次序（合同，必须逐项保持）

```
命令 FIFO
  → 命中者过期（不抽）
  → 非玩家死亡结算
  → 宝宝自投递
  → ExtraAbil 过期（不抽）
  → 地图事件
  → 宝宝清表（不抽）
  → buff（不抽）
  → 怪物 AI
  → NPC
  → 商人
  → 玩家 Run 到期（不抽）
  → 重叠推挤（有门才抽）
  → [宿主段 P21..P32]
  → 玩家死亡结算
  → VerifyMapTime（不抽）
  → AOI（不抽）
```

任何新系统只要**可能抽 RNG**，就必须插在合同位置；「不抽 RNG」的系统插入位置
不影响流，但**仍要**避免改变后续段的可见状态。

### 5.3 阶段链必须扩展（S3a 的契约变更）

现状：`TickStage::{Clock, Command, Simulate, Output}`，阶段间 `.chain()`，同阶段冲突 ⇒
构建失败（`tick_schedule_build_settings` 的 `ambiguity_detection = Error`）。

问题：上表 #2–#14 全部读写**同一批实体组件**（至少 `LifeCycle`/`Vitals`/`AiState`），
且多数需要 `ResMut<Rng>`。把它们作为**独立系统**放进同一个 `Simulate` 阶段 ⇒ 必然冲突 ⇒
schedule 构建 panic；`TickRunner` 又只接受「一个阶段 + 一个系统」，不提供 `.chain()` 入口。

**两条可行路线**（不是「只有一条」——评审 P2-4）：

1. **单体 exclusive `Simulate` 系统**：一个 `fn(&mut World)` 在内部按 oracle 段序串行调用各段，
   零歧义、4 阶段不变；代价是段与段之间没有系统级边界，后续逐段迁移时仍要再拆一次；
2. **每段一个阶段**（Leader scope_ruling 选择）：把 `TickStage` 展开为线性段链，每段一个阶段、
   每段一个系统；代价是**一次显式契约变更**（`STAGE_ORDER`、`TickRunner::new` 的 chain、
   `tick_skeleton` 守卫必须同一提交更新），收益是后续每段可独立成系统、顺序仍只由枚举决定。

S3a 采用路线 2（见 `crates/world-bevy/src/tick.rs` 的 `TickStage`/`STAGE_ORDER`）。建议新增枚举项
（顺序即 `STAGE_ORDER`；`Clock` + 19 个 oracle 业务段 = 20 项）：

```
Clock
Command
SimHiterSnapshot
SimExpireHitters
SimSettleDeaths
SimSelfDeliver
SimExtraAbil
SimMapEvents
SimSlaveCleanup
SimBuff
SimMonsterAi
SimNpc
SimMerchant
SimPlayerRunExpiry
SimDup
OutputDrain
TailSuperManRefill   // tick_tail 第 0 段（玩家 SuperMan 回满）
TailPlayerDeaths     // tick_tail 第 1 段（玩家死亡）
TailVerifyMapTime    // tick_tail 第 2 段（VerifyMapTime + 钳制）
OutputAoi            // tick_tail 第 3 段（AOI）
```

**与原四相位的映射**（语义不变，只是把 Simulate 展开）：

- `Clock` 相位 = `Clock`；
- `Command` 相位 = `Command`（命令 FIFO）；
- `Simulate` 相位 = `SimHiterSnapshot` … `SimDup` + `TailSuperManRefill`/`TailPlayerDeaths`/`TailVerifyMapTime`
  （全部世界模拟段；拆开只为显式定序，不是新语义）；
- `Output` 相位 = `OutputDrain` + `OutputAoi`（记录转抄与 AOI 刷新）。

约束与注意：

- 这是**契约变更**：`STAGE_ORDER`、`TickRunner::new` 的 `.chain()`、`tick_skeleton` 守卫
  （阶段链/ambiguity/`TickRunner` 方法白名单）必须同一提交更新；评审里单独说明。
- 仍然**不用** `.before()`/`.after()`/`.chain()` 做业务排序——顺序只由阶段枚举决定。
- 同阶段仍只放一个系统（或**确认无访问冲突**的只读系统）；不要把「反正 chain 了」当排序。
- `collect_tick_order_system`（`bevy_bridge.rs`）**S3a 未注册**（S3a 只交付了 20 阶段契约，
  业务段仍为空）：把它接到 `Command` 之前（或由 facade 直接填 `TickOrder`）留到**首次搬迁
  业务段的切片**，届时它作为「按槽位顺序处理」的显式入口。
- `tick_tail` 的玩家死亡/VerifyMapTime/AOI 三段在宿主段之后，因此排在 `OutputDrain` 之后；
  宿主段本身不进入 schedule（facade 调用）。

### 5.4 必须在同阶段 / 必须拆阶段的清单

| 需求 | 系统 | 说明 |
| --- | --- | --- |
| 必须同阶段（不可拆） | `CommandPump` | FIFO 逐条；拆开会改变命令间可见状态 |
| 必须前后相邻 | HiterSnapshot → ExpireHitters | PL-1 快照读清理前的 `LastHiter` |
| 必须前后相邻 | `SimMonsterAi` → `SimNpc` → `SimMerchant` | RNG 消费者次序 |
| 必须前后相邻 | `SimPlayerRunExpiry` → `SimDup` | oracle `PlayObject.Run` 段序 |
| 必须拆阶段 | 所有写 `&mut Entity` 组件或 `ResMut<Rng>` 的段 | 同阶段会被歧义检测判失败 |
| 可同阶段（确认无冲突） | 纯只读统计/诊断系统 | 相对顺序不是契约，不依赖彼此 |

---

## 6. 迁移切片

### 6.1 策略：单写者接管，不做长期影子组件

每片两条路径二选一，**默认选 A**：

- **A. 单写者接管（推荐）**：字段从 `Entity` 物理移除 → 成为组件；所有引用点改成
  组件访问；`From<&Entity>`/`apply_to` **只作为片边界的等价验证工具**，验证通过后删除。
  好处：没有长期双真值；坏处：写集包含该字段的全部引用点（所以先拆叶子）。
- **B. 影子组件 + 同步**：组件与 `Entity` 字段同时存在，tick 边界同步。只有在某片引用点
  多到无法一次改完时才用，且必须配 `cfg(debug_assertions)` 两侧相等断言 + 明确删除条件。

P0 的适配器（`crates/world-bevy/src/components.rs` 的 `adapters` 模块）就是路径 A 的
片边界工具：把切片前后的 `Entity` 各拆一次组件、比较值，证明「搬出去的字段没有语义漂移」。

### 6.2 S3a 前置：`EcsStore<T>` 的多组件访问

当前 `EcsStore<T>` 只承载一个组件 `T`（`insert(id, value)` / `get::<T>` / cached `QueryState<&T>`）。
组件化需要：

- 同一 bevy 实体上**追加/读取/移除**任意组件（`insert_component` / `get_component` / `remove_component`）；
- 结构变更后刷新缓存 `QueryState` 的 archetype 匹配集（现有 `update_archetypes` 模式可复用）；
- 槽位顺序仍只来自 `slots`，新增组件不得改变遍历来源；
- 插入/移除组件 = **archetype 迁移**，要评估热路径成本（P99 参数见 §6.6）；
- `Entity` 最终可能退化为薄标签（`CoreIdentity` + 迁移期剩余字段），`EcsStore<T>` 的
  泛型主组件届时需要重新定义（S5 收口）。

### 6.3 切片表（S0–S5，按「world 可删」推进）

> 编号对齐旧卡 owner 裁决 `de11cdd4`：S1/S2 已做 entity+tick/存储调优；
> S3 = map+aoi；S4 = combat+session（含其余模拟模块）；S5 = 切换并删除 `crates/world`。
> 每批内部再按「叶子先、热点后」拆子片（S3a/S3b…），子片各自独立可回退。

| 批/片 | 范围（组件与 API） | 写集（文件级） | 行为等价判据 | 回滚点 |
| --- | --- | --- | --- | --- |
| **S0 = P0**（本卡） | 组件骨架 + 设计文档 | `crates/world-bevy/src/components.rs`、`lib.rs`、`Cargo.toml`、本文件 | 五门 + 151 字段 round-trip（P0 即本卡） | 丢弃分支 |
| **S1/S2（`f5170a8e` 已完成）** | entity 存储 + tick 骨架 + 存储调优 | `crates/world-bevy/src/{ecs.rs,tick.rs,lib.rs}`、`crates/world/src/{entity.rs,world.rs,bevy_bridge.rs}` | 三份 golden 逐字节不变；P50 ≤ 10% / P99 中位数 ≤ 30% | 已合并，不回退 |
| **S3a 试点** | `DupState`（3 字段）+ `EcsStore` 多组件访问 + TickStage 段链（§5.3） | `crates/world-bevy/src/{ecs.rs,components.rs,tick.rs,lib.rs}`、`crates/world-bevy/tests/tick_skeleton.rs`、`crates/world/src/{entity.rs,world.rs,session.rs}`、`bins/game-svr/src/lib.rs`（宿主 `check_dup_obj_tick` 读点）、`crates/world/tests/{check_dup_obj_vectors.rs,ecs_migration.rs}` | `check_dup_obj_vectors`；ctor 基准用例；golden 三份；parity 三件；RNG trace 不变；`tick_skeleton` 20 段链/歧义守卫绿 | 按子片回退（无存档面） |
| **S3b map+aoi** | `Transform`+`MapBinding`+`MapsRes` + AOI 系统 + 世界侧 session 存在性（`SessionRegistry` 的进/出图 API） | `crates/world/src/{entity.rs,world.rs,aoi.rs,map.rs,session.rs,space_move.rs}` + `crates/world-bevy/{src/ecs.rs,src/components.rs}` | `world_aoi_parity` + `aoi_viewrange12` + `world_session_parity`；golden 三份；P99 参数记录 | 按子片回退；格子登记与组件更新必须同提交 |
| **S4a 属性/归属/叶子** | `SpawnBinding`、`DropState`、`CombatAttribution`、`Recovery`、`PvpState`、`Vitals`+`AbilitySnapshot`+`Progression`；RNG 抽数站点 `ctor_fold`/`run_gap` | `crates/world/src/{entity.rs,world.rs,combat.rs,mongen.rs,slave.rs,death_drop.rs,buff.rs,ctor_fold.rs,run_gap.rs}` + `bins/game-svr/src/{stamina.rs,lib.rs}`（`apply_ability_to_entity`） | golden 三份；`world_combat_parity`；`rng_parity`/`rng_replay_parity`；`drop_parity`/`exp_parity`/`levelabil_parity`；DB 存档对拍（HP/MP/exp/level/gold） | 按子片回退 |
| **S4b 玩家/Buff/生命周期** | `PlayerRunState`、`GroupState`、`Revival`、`BuffState`、`Flags`、`LifeCycle`、`Appearance`、`MonsterClassState`；出站事件词汇 `action`/优先级队列 `msgqueue` | `crates/world/src/{entity.rs,world.rs,party.rs,buff.rs,magic.rs,magic_effect.rs,aoi.rs,monai.rs,combat.rs,mongen.rs,action.rs,msgqueue.rs}` + `bins/game-svr` P27/P32 | golden 三份 + `aoi_viewrange12`；`party_vectors`/`party_attribution`；`special_monster_vectors`；帧面逐字节 | 按子片回退 |
| **S4c AI/商人/NPC/物品** | `AiState`+`SlaveState`+`MerchantState`+`NpcState`+`Inventory`+`CoreIdentity`（含 `process_run_counts` 旁挂表 → 组件） | `crates/world/src/{entity.rs,monai.rs,slave.rs,special_monster.rs,merchant.rs,npc.rs,world.rs}` + `bins/game-svr` 物品/存档同步 | `monster-ai-*`/`merchant-tick`/`npc` 场景；`world_combat_parity`；RNG 账本；存档/DB 对拍 | 按子片回退 |
| **S4d 城堡/行会/税收** | `castle`（攻城状态机）、`castle_tax`（税率/金库）、`guild`（会话态/成员/联盟）整模块迁入 `world-bevy`（公会**服务**仍是 actor，只搬状态机 API） | `crates/world/src/{castle.rs,castle_tax.rs,guild.rs}` + 对应 `bins/game-svr` 城堡/行会段 | 城堡/行会既有用例向量；golden 三份；`rg` 无 `mir2_world` 残留前先跑模块级 | 按子片回退 |
| **S5 切换并删除** | `tests/parity` + `tick_bench` + `bins/game-svr` + 守卫全部改指 `world-bevy`；删除 `crates/world` 与 workspace 成员 | `mir2-rs/crates/world-bevy/{Cargo.toml,src/bin,tests}`、`mir2-rs/tests/parity/{Cargo.toml,tests,src}`、`mir2-rs/bins/game-svr/{Cargo.toml,src}`、`mir2-rs/Cargo.toml`、`mir2-rs/Cargo.lock`、删除 `mir2-rs/crates/world/**` | 全 workspace 五门 + golden 三份 + parity 全套 + RNG trace + DB 窗口；`crates/world/tests/no_parallel.rs` 守卫**先移植**到 `world-bevy/tests` 并绿；`rg -n "mir2_world|mir2-world" mir2-rs/crates/world-bevy mir2-rs/bins mir2-rs/tests/parity` 无残留（除历史文档）；`cargo metadata` 无 world 成员 | 合并前整提交回退；合并后按 follow-up 卡处理 |

> **S3b 落地登记**：`Entity` 删除 `x/y/map_id/view_range` + `add_to_mapped/visible_actors/`
> `visible_events/is_visible_active/processed_tick/verify_tick`（151→138 字段）。`EntitySpawn`
> 作为生成期载体（`insert` 时落成 `Transform`/`MapBinding` 组件），`EntityRef` 为三组件只读视图；
> `MapsRes` 在 tick 边界一次性移入/移出，`TickStage::OutputAoi` 的 `aoi::output_aoi_system`
> 按 `AoiIds` 槽位顺序完成全部 AOI 刷新（算法仍是 `aoi.rs` 的同一实现，经 `AoiStore`
> trait 由 `EntityStore` 与 bevy `World` 两个实现复用）。

> **S4a 落地登记**：`Entity` 删除 S4a 的 41 个字段（151→97）。`EntitySpawn` 平铺生成期字段
> （`drop_items` 保留原名），`EntityRef` 平铺只读投影（`drop_items: &Vec<DropItem>`），
> `EntityMut` 暴露 `vitals`/`ability`/`progression`/`spawn`/`drop`/`attribution`/`recovery`/`pvp`
> 组件字段；`EntityStore::insert` 用 `SpawnParts` 整 bundle 挂组件，读路径 `get`/`iter_ref`、
> 写路径 `get_mut`/`for_each_mut`，另有 `vitals(_mut)`/`progression(_mut)`/`ability(_mut)`/
> `set_progression`/`write_back` 受控入口。`combat` 的攻击/经验结算改在生成期载体上跑，
> `slave` 的 Recalc 与宿主 `apply_ability_to_entity` 改收 `EntityMut`；战斗目标判定链改收
> `PvpView`（`base()` + `pvp_state()`），对 `EntitySpawn`/`EntityRef`/`EntityMut` 统一实现。
> **回写纪律**：`spawn_cloned → 改副本 → 回写` 必须用 `EntityStore::write_back`（整包写
> 主组件 + 8 个组件），不得只写 `*e = spawn.entity`（会丢 HP/MP/exp；回归牙
> `write_back_preserves_spawn_cloned_vitals`）。
>
> **RNG 站点（ctor_fold/run_gap）**：S4a 未改抽数次序。`ctor_fold` 的生成期 4 抽/
> 登录期第 5 抽与 `run_gap::dup_push_dir` 仍在原消费者位置；字段访问只是读取/写回组件值，
> 不新增/不移动任何 `random_*` 调用。证据：`rng_parity`/`rng_replay_parity`/golden 零 diff，
> 以及 M3 的「RNG 站点换序 ⇒ rng_parity 红」变异重放。
>
> **S3b 评审 P3 处置**：① `output_aoi_system` 的 `AoiIds`/`AoiParams`/`MapsRes` 由
> `unwrap_or_default` 改为 `expect`（缺资源是接线错误；`AoiScratch` 仍是每 tick 新建的合法
> 缺省）；② `insert_parts` 收窄为 `SpawnParts` 单一入参、唯一调用方是 `EntitySpawn::into_parts`，
> 并加 `insert_uses_spawn_ctor_bundle_not_component_defaults` 防 `Transform::default()` 误用；
> ③ `BevyAoiStore` 仍按 `World::get::<T>` 逐组件取（S4a 新增 5 次 TypeId 查表），属性能项，
> S4a 不压测、只登记（后续可改缓存 `QueryState`）。

> **S4b 落地登记（2026-11-13）**：`Entity` 删除 S4b 的 80 个字段（97→17，仅剩 S4c 的
> `CoreIdentity`/`AiState`/`SlaveState`/`MerchantState`/`NpcState`/`Inventory`）。分三笔子里程碑：
> ① S4b-1 `Flags`(13)/`LifeCycle`(8)/`Appearance`(5)/`MonsterClassState`(19)；
> ② S4b-2 `PlayerRunState`(13)/`GroupState`(4)/`Revival`(4)/`BuffState`(14)；
> ③ S4b-3 出站事件词汇登记 + S4a 评审 P3 处置。`EntitySpawn` 平铺生成期字段（ctor 缺省：
> `race=Play`、`name_color=255`、`power_rate`/`kill_mon_exp_rate=100`、
> `poisoning_tick=BUFF_EPOCH_MS`），`EntityRef` 平铺只读投影，`EntityMut` 暴露组件可变引用；
> `EntityStore::insert` 用 `SpawnParts` 整 bundle 挂组件，`write_back` 整包写回全部 21 个迁移
> 组件（S4a 8 + S4b-1 4 + S4b-2 4 + S4c-1 4 + AiState 1）。bevy `QueryData` 元组上限 15 只是实现约束：读路径用第二个
> `QueryState`（两次共享借用，不迭代求序），写路径把 `Recovery`/`PvpState` 移出 `EntityMut`
> 改 `recovery_mut`/`pvp_state_mut`（组件仍是唯一真值，无影子副本、无读写换序），语义由
> golden/parity 兜底。`PvpView` 现只对 `EntitySpawn`/`EntityRef` 实现（S4a 时曾含
> `EntityMut`），并新增 `race`/`death`/`ghost`/`invisible`/`attack_mode`/`flags`/
> `name_color`/`player_run`/`group_state`/`buff` 快照方法供 combat/monai 视图读取。
>
> **出站事件词汇（action/msgqueue）= 已迁/登记**：`action.rs`（`PushEvent`/`RushEvent`/
> `RushFrame`/`ButchEvent`/`SkeletonEvent`）与 `msgqueue.rs`（.NET 8 四叉堆出队序）自
> `openmir2-frame-drain-order-audit` 起就在 `crates/world`，**不持有任何 `Entity` 字段**
> （纯确定性事件/算法），S4b 只需登记为稳定词汇、无需字段迁移；帧编码仍在宿主 `bins/game-svr`。
>
> **S4a 评审 P3 处置**：① 注释计数过期——`Entity` 剩余字段数与 `EntitySpawn::new` 调用计数改为
> 「剩余 17 字段」与「约 737 处 `EntitySpawn::new` 调用」（不再写死会腐烂的精确数）；② `write_back` 只断言 HP/MP/exp 的
> 盲区——新增 `write_back_covers_all_migrated_components`，把 16 组件逐字段置非缺省后
> `spawn_cloned → write_back → get` 逐组断言，漏写 attribution/pvp/recovery/drop/spawn/ability
> 任一即红；③ `insert_parts`/`into_parts` 收窄为私有、`SpawnParts` 降为 `pub(crate)`
> （唯一调用方是 `EntitySpawn::new → EntityStore::insert`）。

> **S4c 落地登记（2026-11-13）**：`Entity` 的最后 17 个字段全部迁出（17→**0**）；分三笔子里程碑：
> ① S4c-1 `SlaveState`(11)/`Inventory`(1)/`MerchantState`(1)/`NpcState`(1)；
> ② S4c-2 `AiState`(1，`AnimalState` 整块)；③ S4c-3 `CoreIdentity`(2) 收口。
> **最终形态**：`Entity` 不再是本 crate 定义的类型，而是
> `pub type Entity = mir2_world_bevy::CoreIdentity;` 的类型别名；`EntityStore.inner` 是
> `EcsStore<CoreIdentity>`（主组件 = 业务身份 `id`/`name`）。`id` 同时是 store 索引键：
> 索引与组件各持一份、**以索引为准、生成后不可变**（无第三个可写真值）。生成期 ctor 由
> `EntitySpawn::new(id,name,x,y)` 提供（base 738 次 `Entity::new` 调用点改为
> `EntitySpawn::new`，源码残留 0），`EntitySpawn.entity` 即 `CoreIdentity` 载体，`insert` 把它
> 作为主组件插入。
> **视图**：`EntityRef` 平铺 17 个 S4c 只读投影（`ai: &AnimalState`、`use_items: &[UseItemSlot;13]`、
> `merchant/npc: Option<&Payload>` 等），`EntityMut` 暴露 `slave`/`inventory`/`merchant_state`/
> `npc_state` 组件可变引用 + `ai: &mut AnimalState`（monai 的 `e.ai.<field>` 原形不变）。
> **查询**：读路径 `view3_state`（5 组件）+ 写路径嵌套元组内层 5；仍按显式句柄 `get_manual`，
> 不迭代 `Query` 求顺序。`AoiStore::get_mut(&mut Entity)` 改为 `ai_mut(&mut AnimalState)`。
> **write_back/spawn_cloned** 整包覆盖全部 21 个迁移组件；`write_back_covers_all_migrated_components`
> 追加 `SpawnBinding.castle_binding` / `DropState.items` / `MonsterCtorDraws` 全字段牙，以及
> S4c 的 SlaveState/Inventory/MerchantState/NpcState/AiState 全字段断言。
> **BevyAoiStore 性能计数**：`BevyAoiStore::get` 现在每实体每次构造做 **24** 次
> `World::get::<T>`（S3b 3 + S4a 8 + S4b 8 + S4c 5），仍属性能项、未压测。

> **S4d 落地登记（tick 业务段系统化；本卡口径，2026-11-13）**：
> 本节与 §6.3 表里同名的「S4d 城堡/行会/税收」切片**不是同一事项**——本卡指
> `World::tick_head`/`tick_tail` 的业务段迁入 §5.3 的 20 段 `TickStage` 系统。分两笔子里程碑：
>
> ① **S4d-1 资源化（`SimState`）**：`World` 的全部**非实体**状态（`maps`/`sessions`/`rng`/
> `clock_ms`/配置/命令队列/输出累积/旁挂表…，共 88 字段）移入 `pub struct SimState`
> （`#[derive(Resource)]`，`crates/world/src/world.rs::SimState`）；`World` 只保留
> `entities: EntityStore`、四个 `TickRunner`（`clock_runner`/`tail_runner`/`drain_runner`/
> `snapshot_runner`）与 `pub sim: SimState`，并对 `SimState` 实现 `Deref`/`DerefMut`，
> 因此全部既有 `world.clock_ms` / `world.rng` / `world.maps` 访问形态**不变**（跨 crate 亦然）。
> **所有权规则**：`sim` 平时归 facade；进入段系统前 `std::mem::take` 成 bevy `World` 的
> `SimState` 资源，跑完 `remove_resource` 归还原处 —— 同一时刻只有一个所有者（§4.2 规则 2，
> 与 §6.3 S3b 的 `MapsRes` 同法）。`EntityStore` **未**复制进资源（实体仍在它的 bevy `World`）。
> **首段验证 = `OutputDrain`（#15）**：`world.rs::output_drain_system` 以普通系统
> （`ResMut<SimState>` + `ResMut<TickRecordRes>`）完成迁移前 `tick_head` 的 5 处
> `record.*.append(&mut pending_*)`（castle_structures / attacks / weapon_breaks /
> weapon_wears / show_hp_health_changes），转抄点从「AI 之后、showhp 之前」合并到 #15；
> 向量内部发生序不变（命令攻击仍先进 `record.attacks`，AI 攻击后进），不抽 RNG。
>
> ② **S4d-2 首片（`SimHiterSnapshot` #2）**：`world.rs::sim_hiter_snapshot_system` 只读
> `Appearance`/`LifeCycle`/`CombatAttribution` 三组件，按 `TickEntityIds`（tick 边界由
> `EntityStore::order_index`/`order_entities` 填的槽位序 id 表，与 `AoiIds` 同口径）
> 写 `SimState::player_hiter_snapshot`；段位仍在命令 FIFO 之后、`expire_hitters` 之前，
> 过滤条件（`race == Play && !ghost`）逐项不变。
>
> **未做 / 结构结论（S4d-2 余段与 S4d-3）**：段系统运行在 `EntityStore` 内部那个 bevy
> `World` 上，系统拿不到 `EntityStore` 的槽位索引与缓存 `QueryState`（它持有 bevy `World`，
> 无法同时交给系统），所以**只读**段可循 `SimHiterSnapshot` 的
> 「id 表资源 + 裸 `&mut World` 取组件」模式；**写实体**的段（`expire_hitters`、
> `settle_deaths`、AI/NPC/商人/宝宝等）需要一个按段裁剪的 `EntityMut` 等价适配器（`get_mut`
> 写路径、`for_each_mut` 的等价体），才能在不复制 `EntityStore` 的前提下系统化。S4d-3
> （`World::tick` 只驱动 `TickRunner`、删除 `tick_head`/`tick_tail` 业务段）以该适配器为前置。
> 本卡只交付 S4d-1 + S4d-2 首片，其余段仍由 facade 串行驱动（顺序与 RNG 消费者次序不变）。

> **S4d-3/P0+P1 落地登记（2026-11-13，本卡第一批；返工后 commit 见卡片 patch）**：
> `SlotTable` 资源化（D1 四项条件全部落实）+ 段白名单/适配器骨架 + `StageTrace` +
> 段边界哨兵（C5）+ 四个既有段收口到 `HeadRunner`/`tail_runner`（P1）。设计依据
> `docs/world-ecs-s4d3-entitymut-20261113.md`；本批**不改段语义、不改 RNG 消费者次序**。
>
> **C1 普查（实况 + 逐点分类；返工后按 reviewer-25 P3-1 重做，给出可复算口径）**
>
> 范围：`mir2-rs/crates/world/src/**` 的**生产代码**（每个文件截到**首个** `#[cfg(test)]`）。
> **口径写死在这里**（reviewer-25 P3-1R 要求可复算；本表即权威清单）：
>
> ```text
> 12 个方法：
>   get get_mut iter_ref for_each_mut spawn_cloned write_back insert remove
>   order_index order_entities get_component get_component_mut
> 20 对受控访问器（每项都含 _mut 变体）+ 1 个写入口：
>   dup_state vitals ability progression flags life_cycle appearance monster_class
>   player_run group revival buff ai slave inventory merchant npc_state transform
>   map_binding recovery   以及 set_progression
> ```
>
> 命中正则（`\s` 匹配换行，因此跨行链算**一次**）：
> `\.entities\s*\.\s*(<上面 41 个名字，按 | 展开>)\s*\(`。
> 复算三步：① 每文件截到首个 `#[cfg(test)]` 当整体；② raw = 全部命中，code = raw 减去
> 「命中起点所在行 strip 后以 `//` 开头」的命中；③ 分类**沿调用链**（不是整条语句）：
> 链上遇到 `.expect(`/`.unwrap(` ⇒ C，遇到 `unwrap_or*`/`map_or*` ⇒ B，
> 方法是 `insert`/`remove`/`write_back`/`order_*`/`for_each_mut`/`set_progression` ⇒ D，
> 其余（`?` / `if let` / `match` / `map` / `filter` / `is_some_and` / 忽略返回值）⇒ A。
> 独立复算脚本：`E:/UserTemp/c1_scan.py`（算法与该三步逐行对应；未入仓，避免新增工具门登记）。
>
> **口径声明（reviewer-25 P3-1R 的 pvp_state 差异）**：`pvp_state` / `pvp_state_mut`
> （生产 3 处：`crates/world/src/world.rs` 的 `World::check_pk_status` 1 处与
> `World::set_pk_flag` 2 处，均 A 类跳过）**不在上表清单内**；若纳入则为
> 943 code / 944 raw（A 811），其余分类不变。本表沿用 P0 §3.2 的受控访问器清单（S4a 之前
> 的 20 对 + recovery），并在文档里显式披露这 3 处差值——结论（C 类 9 处、无需改行为的结论）
> 不受影响。
>
> 计数单位与差异（同一份清单，三种数法）：
>
> | 口径 | 计数 | 说明 |
> | --- | --- | --- |
> | 逐行、每行只算一次、跳过注释行 | 727 | 初版登记的数（**作废**：一行两个调用只算一次，且未含 recovery） |
> | 同一批行内按出现次数（含 recovery） | 733 | 727 的行里 3 行各含 2 次（+3），再加 recovery 3 处（+3） |
> | reviewer-25 逐行口径 | 733 / 734 raw | 与上一行同一量级（含 1 条 doc 注释行） |
> | **多行感知出现次数** | **940 code / 941 raw** | **权威口径**：733 行内 + **207 跨行调用链** + 1 条 doc 注释 |
>
> 跨行链 = `world` / `.entities` / `.get(x)` 这类拆行写法；逐行口径（含 `rg`）**看不见**这 207 处，
> 这是 733 与 941 的全部差异来源（733 + 207 + 1 = 941）。
>
> 分类结果（940 code）：**A 静默跳过 808 / B 默认值 100 / C panic 9 / D 结构 23**。
> C 类**逐点穷举 9 处**（初版只列了行内的 4 处，返工补上跨行链的 5 处）：
>
> - `crates/world/src/buff.rs`：`world.entities.get_mut(actor_id).expect("actor exists")` ×2；
> - `crates/world/src/monai.rs`：`world.entities.spawn_cloned(tid).expect("target exists")` ×2
>   （3942/4610）与跨行链 `world.entities.spawn_cloned(actor_id).expect("attacker exists")` ×2（3944/4612）；
> - `crates/world/src/slave.rs`：跨行链 `self.entities.get_mut(caster_id).expect("caster 已确认存在")` ×2（645/867）；
> - `crates/world/src/world.rs`：跨行链 `self.entities.dup_state_mut(id).expect("EntityStore::insert 必须给每个实体插 DupState")` ×1（5242）。
>
> 这 9 处的 `.expect` 都是「同段内刚校验过存在」的业务不变量，与 id 解析无关；迁移时
> **原文照搬 `.expect`**（今天 panic 的仍 panic）。反向（今天跳过的变成 panic）由适配器
> 「三态一律 `None`」杜绝，四条负例牙逐条钉住。
>
> **P0 实现**
> - `crates/world-bevy/src/ecs.rs`：`SlotTable` 资源（`slots`/`free`/`IdIndex`/`next_id` 唯一真值）
>   进 bevy `World`；`EcsStore` 对外方法签名**不变**，内部改读资源；`unbind`/`release_slot`
>   收窄为 `pub(crate)` 供段适配器结构操作。
> - `crates/world-bevy/src/tick.rs`：`StageSpec` / `Reads<C>` / `Writes<C>` / `Structural` /
>   `StageEntities`（`order`/`resolve`/`get`/`get_mut`/`for_each_mut`/`remove`）/ `StageTrace`。
> - `crates/world/src/world.rs`：`sim_in_flight` 哨兵 + `enter_stage_world` / `leave_stage_world` /
>   `run_head_stage` / `run_tail_stage` 四个边界助手。
> - 确定性对照：`crates/world-bevy/src/ecs.rs::tests::id_alloc_sequence_matches_master_vector`
>   （期望向量在改动前于 master `95fdbb68a` 上实跑记录，逐项 12 条）；既有 5 条顺序/组件
>   用例断言**未改**。
>
> **P0 未交付项（reviewer-25 P2-1 / P3-4；均为 P2/P6 前置，P0 偏差登记）**
> （**本表是 P0 当时的快照**；各行状态以对应批次的落地登记为准——P5P-7）
>
> | 项（设计件位置） | 状态 | 何时必须落地 |
> | --- | --- | --- |
> | `ComponentRegistry`（§2.4 运行期镜像白名单 + 组件注册完整性 fail-closed） | **未交付** | **P2 首批必须落地** |
> | `T-neg-1`（越白名单编译失败守卫）/ `T-neg-2`（未注册组件构建期 panic） | **未交付** | **P2 首批必须落地** |
> | `StageSkip::ComponentMissing` 计数器（§2.4 缺失组件可观测） | **未交付** | **P2 首批必须落地**（写实体段马上要用） |
> | `StageEntities::view_mut`（§3.3 组合视图） | **未交付** | **P2 首批必须落地**（写实体段马上要用） |
> | `StageEntities::insert` + `refresh_archetypes` 接线（§3.3 只有 remove；结构段需要 insert） | **已交付（P5-pre ad36cab57）**；段侧 `StageQueries` 刷新由 P5P-1（P5-main 首笔）补 | 原「P5 前必须落地」已满足 |
> | `WritesRecord<Field>`（§2.1 记录栏白名单） | **弃用** | 理由：`TickRecord` 字段写集本批以「每段只写自己那几栏」的评审约定 + golden 兜底，标记 trait 收益不抵 12 个字段 × 18 段的 impl 噪声；如 P2 起出现跨段误写再重新引入 |
>
> 与设计的另一处偏差：设计 §3.4 的 `StageWorld` 包装未落地（P0/P1 无模块函数迁移，
> 留到 P2 起「第一个需要复用 `impl World` 段实现的批次」按需引入）。
> 设计件 §2.4 的「S4d-3 必交付」表述与本表冲突时，**以本表为准**（Leader 已裁决按批次交付）。
>
> **P1 实现**：`HeadRunner`（`Clock` / `SimHiterSnapshot` / `OutputDrain` 三个 `TickRunner`）
> + `tail_runner`（`OutputAoi`，经 `output_aoi_stage_system` 薄壳记段序）。`tick_head`/`tick_tail`
> 只剩边界助手调用与本批尚未迁移的内联段（P2–P7 消灭）。
>
> **段边界窗口数（reviewer-25 P3-3；P2/P2b 订正）**：窗口数随已系统化的段**单调增加**，按批纪事：
> P0+P1 = **4**（Clock / SimHiterSnapshot / OutputDrain / OutputAoi）、
> P2 = **8**（head 6 = Clock / SimHiterSnapshot / SimExpireHitters / SimExtraAbil /
> SimPlayerRunExpiry / OutputDrain；tail 2 = TailSuperManRefill / OutputAoi）、
> **P2b = 9**、**P3a = 10**、**P3b = 12**、**P4 = 14**（+`SimSlaveCleanup`（head 10）+ `TailVerifyMapTime`（tail 4））。
> Clock 也走 `run_head_stage`，因此**不是**设计初稿写的「3 → 2」。设计 §2.5 的目标仍是
> **P7 收口时 2 个**（head 一个、tail 一个，其余段全部系统化后 head 只跑一次）。
> 本节与设计 §2.5 均按真实数字表述；`world.rs` 里指向 `snapshot_runner` 的陈旧注释、
> `ecs.rs` 模块文档里「slots/free/index 在本结构」的旧布局描述均已更新。
>
> **段边界哨兵语义（C5）**：`enter_stage_world` 置位 `sim_in_flight` 并把 `SimState` 移入
> bevy `World`；`leave_stage_world` 取回并清位。任何段内 panic 使哨兵停在 `true` ⇒ 下一次
> `tick_head`/`tick_tail` 入口以「上一次 tick 在段内 panic 且未恢复」断言停机；
> **不做热恢复**（`catch_unwind` 后捞资源会在 unwind 边界读非 unwind-safe 的 bevy `World`）。
> 牙：`world.rs::tests::stage_boundary_sentinel_fails_fast_after_panic`。
>
> **tick_bench 三档（P99 验收归 perf-window 卡，本卡只留基线）**
>
> | 档 | before（master，单跑）P50/P99 | after（3 跑中位数）P50/P99 | ΔP50 | ΔP99 |
> | --- | --- | --- | --- | --- |
> | 500×2000 | 421 / 4683 us | 441 / 4741 us | +4.8% | +1.2% |
> | 1000×2000 | 850 / 9846 us | 910 / 10265 us | +7.1% | +4.3% |
> | 2000×2000 | 1788 / 21033 us | 1878 / 21173 us | +5.0% | +0.7% |
>
> after 三次原始值（P50/P99）：(471/5358, 931/10877, 1878/21173)、(441/4741, 890/9744,
> 1823/20052)、(441/4657, 910/10265, 1958/21692)；三档全部 GREEN（P99 < 100ms）。
> 首次 release 跑偏高属冷缓存/并行负载噪声（同机多车道）。
>
> **变异矩阵（只在本车道 worktree；恢复后 `git hash-object` == `HEAD:<path>`、无 MUTATION 残留）**
>
> | 变异 | 目标 | 结果 |
> | --- | --- | --- |
> | M1 删 `Clock` 注册 | `tick_stage_registrations_are_wired_in_order` | RED（left 缺 Clock） |
> | M2 删 `SimHiterSnapshot` 注册 | 同上 | RED |
> | M3 删 `OutputDrain` 注册 | 同上 | RED |
> | M4 删 `OutputAoi` 注册 | 同上 | RED |
> | M5 未知 id 分支（`entity_of` 的 `?` → `unwrap`） | `adapter_unknown_id_is_none` | RED |
> | M6 已移除 id 分支（index 不删 + entity 不 take） | `adapter_removed_id_is_none` | RED |
> | M7 槽位复用护栏（id → slot 索引改 `unwrap_or(0)`） | `adapter_slot_reuse_does_not_alias_ids` | RED |
> | M8 组件缺失分支（`None` → `unwrap`） | `adapter_missing_component_is_none_and_skipped` | RED |
> | M9 哨兵断言（`assert!` 改恒真） | `stage_boundary_sentinel_fails_fast_after_panic` | RED |
>
> “写段丢写回”不适用本批：P0/P1 未迁移任何写实体段（P2–P7 逐段交付时补）。
>
> **门禁（返工后，全部在 `git rev-parse HEAD` 指名的提交树上跑；工作树 clean）**：
> fmt `cargo fmt --all -- --check` **rc=0**（P1-1：初版登记写的 rc=0 是假陈述——那次 `cargo fmt`
> 跑在主检出而非本车道 worktree；返工已在本 worktree 重新格式化并提交，且门禁一律对提交树跑）；
> clippy `-D warnings` rc=0；`cargo test --workspace` rc=0；157 suites / passed=3813 failed=0 ignored=69
> （基线 3806 + 本批 7 条新用例）；msgcodegen `--check` rc=0（604 条常量）；docs prose 锚门 GREEN。
> golden 六份 blob 与 base 相同（basic `ed629da2` / session `014f7c11` / combat `13a0c079` /
> aoi_viewrange12 `e214caf6` / combat_exp_hitter_ghost `098f0e5f` / combat_exp_nofix `0ef04922`）。
> parity 实跑：world_aoi 6/0、world_combat 7/0、world_session 2/0、rng 5/0、rng_replay 4/0、
> drop 4/0、exp 4/0、levelabil 2/0、player_ctor_rng_trace 1/0、csharp_parity 3/0；
> RNG trace（ctor_fold/magic_effect/merchant/p3b1–p3b5/spell_tail）各 1/0；`table_counts` 需 DB（未跑）。
>
> **S4d-3/P2 落地登记（2026-11-13，第二批）**：P2 前置三项全部落地（ComponentRegistry +
> 运行期镜像、StageSkip::ComponentMissing、StageEntities::view_mut，各配删分支必红牙），
> 并迁移 4/5 段：SimExpireHitters（#3）/ SimExtraAbil（#6）/ SimPlayerRunExpiry（#13）/
> TailSuperManRefill（#16），每段一个可独立回退提交；段运行器改为「段 -> TickRunner」映射
> （HeadRunner/TailRunner），段输出经 StageOut 旁路（tick_head 的 record 仍是栈上局部）。
> **SimMapEvents（#7）未迁移（登记缺口）**：该段对实体**只读**但需要 `spawn_cloned` 的
> 完整 21 组件快照来构造 `PvpView`（`is_proper_target_grouped_direct` 的 attacker/target）；
> `StageEntities` 目前无 `snapshot_spawn`（设计 §3.3 只到 `remove`）。建议作为 P2b 首批前置：
> 先落 `StageEntities::snapshot_spawn`（world 侧组装 `EntitySpawn` 或写一个 owned
> `PvpView` 视图），再迁该段；不要为了赶批次手写一版不等价的 PvpView。
> **牙的缺口（review 时请核）**：4 段「删注册必红」由 trace 序列牙覆盖（M1–M4 全 RED）；
> 写回变异 M5（expire_hitters）/M7（run_state_expiry）RED；M6/M8 的见证用例已补齐
> （`extra_abil_expiry_clears_slot_value` / `super_man_refill_restores_hp_mp_in_tail`，
> 各自删对应写回即 RED）。**注意：P2 本批是 4/5 段已迁——`SimMapEvents` 未迁，P2 不是全绿。**
> **回退单位（P3-COMMIT-REVERT）**：P2 批的回退单位是 **`9c8764649` + `218760540` 两笔**——
> 单独 revert `9c8764649` **不编译**（它删除了 `tests/run_state_expiry_vectors.rs` 仍在用的
> pub API），`218760540`（恢复 `expire_player_run_state` 兼容入口）是其前置。P2 其余提交
> 可逐笔 revert。P2b 的三笔**不可各自独立回退，必须按逆序**：`efa2b0d65`（SimMapEvents）
> 依赖 `17287ced3`（`view_*` 的 `ViewAccess`）与 `d9de6052f`（`TypeId` 白名单）；`17287ced3`
> 也依赖 `d9de6052f`。回退顺序 = `efa2b0d65` → `17287ced3` → `d9de6052f`。
> 合并前补丁（两颗组合视图负例牙 + 四条 P3 文字修正）另成一笔，可单独回退、不影响前三笔。
>
> **S4d-3/P2b 落地登记（2026-11-13，第三批）**：review `c309baf1` 点名的两处适配器缺陷已修：
> `P2-GENERIC-NAMES`（段白名单改**类型身份** `TypeId`：`StageSpec::reads/writes(TypeId)` 由
> `stage_spec!` 生成，泛型组件按实例匹配；字符串名单与 `short_type_name` 删除）与
> `P2-VIEW-MUT-BYPASS`（组合视图新增 `ViewAccess` 声明，`view_mut` / 新增的只读 `view_ref`
> 在借出视图前逐项核对注册表与段白名单，空名单段不可再经视图读写任意组件）。
> 各配负例牙：`t_generic_1/2`（泛型实例被识别 / 另一实例被拒）、`t_neg_4/5/6`
> （空白名单段的 `view_mut` / `view_ref` / 视图内第二项越界都必须 panic）。
>
> `SimMapEvents`（#7）已迁成段系统（`sim_map_events_stage_system`），前置
> `StageEntities::snapshot_spawn` / `entity_ref`（world 侧扩展 trait `StageSnapshotExt`）：
> 24 组件快照与旧 `EntityStore::spawn_cloned` / `get` **共用同一个装配函数**
> （`EntityStore::from_components` / `EntityRef::from_components`），段内 `PvpView` 的
> attacker/target 判定链（`is_proper_target_grouped_direct` + 团长成员表）与旧 facade 同源；
> 格子枚举拆成「`map_cell_object_ids`（同 `maps` 格子表）+ 段内 `LifeCycle.death` 过滤」，
> 与旧 `base_objects_at` 的 `!e.death` 同真值源；事件三重门 / 关闭门 /
> `owner_id` 归一 / `msg_order` 入队序逐项照抄，**不抽 RNG**。段内不写实体，因此
> 「Phase 1 只碰 `SimState` → Phase 2 只碰实体 → Phase 3 回写 `SimState`」的拆分不改变
> 任何可观测顺序（设计 §2.2 A4）。
> **段数口径（历史批次 P2+P2b；单位 = 20 阶段）**：已系统化 **9 段**（P1 #0/#2/#15/#19 + P2 #3/#6/#13/#16 + P2b #7），余 11。原始明细（SimExpireHitters #3、SimExtraAbil #6、
> SimMapEvents #7、SimPlayerRunExpiry #13、TailSuperManRefill #16）；tick 段序牙
> `tick_stage_registrations_are_wired_in_order` 已含 `SimMapEvents`。

> **S4d-3/P3a 落地登记（2026-11-13，第四批；裁决 B：SimDup 先做）**：`SimDup`（#14）已迁成
> 段系统（`sim_dup_stage_system`），段位 = `tick_head` 原 `record.pushes.extend(self.check_dup_obj())`
> 那一行；`World::check_dup_obj` 保留为兼容入口（驱动该段并取 `StageOut::pushes`）。
> **实现形状**：按 2026-11-13 裁决，段内 `remove_resource::<SimState>()` 取走 owned `SimState`，
> 与 `StageEntities` 并行使用，段尾归还（设计 §3.4 的 `StageWorld` 不再实现，偏差 Dv5）。
> **共用函数不动**：`char_pushed_now` 与 `Command::Push` / slave 自投递共用，**签名保持不变**
> （coordinator 裁决：P5 Command 迁移时统一；**P5-A2 已兑现**：`char_pushed_now` 已删除、
> `push_now` 走 `push_now_impl` → `char_pushed_core`，`can_walk_cell` 死代码同批删除）；逐格推进/RNG 邻接判定抽成
> `char_pushed_core` / `check_dup_obj_core` / `can_walk_cell_core`，facade 与段访问器
> （`StageAccess`，实现 `crate::entity::EntityAccess`）走**同一份**实现，不复制。
> `monai::count_at_cell` 拆出 `count_at_cell_with(maps, …, is_blocking)`（只读辅助，语义逐行相同）。
> **RNG 对拍（改动前后同一夹具）**：3 名玩家同格 (5,5)，clock=10_000 第一趟置位（零推挤），
> clock=13_001 第二趟 ⇒ 仅槽位首名过门、抽 `RandomByte(8)` 恰一次：推挤序列
> `[(1, dir=1, 4, 6)]`、RNG 后继 5 值 `[1,1,4,1,2]`、`dup_states=[(13001,true,10000);3]`；
> 改动前（base `f823bf8ca` 内联实现）与改动后逐项相同（用例
> `world::tests::sim_dup_stage_matches_recorded_vectors`）。
> **段数口径（历史批次 P3a；单位 = 20 阶段）**：已系统化 **10 段**（+P3a #14），余 10。
>
> **S4d-3/P3b 落地登记（2026-11-13，第五批）**：`SimSettleDeaths`（#4，tick_head）与
> `TailPlayerDeaths`（#17，tick_tail）作为**同一实现点**（`settle_deaths(only_players)`）迁成
> 两个段系统（`sim_settle_deaths_stage_system` / `tail_player_deaths_stage_system`），段位 =
> 旧内联 `self.settle_deaths(&mut record, false)` / `(record, true)` 的同一行；`World::settle_deaths`
> 保留为薄包装。借用形状沿用 2026-11-13 裁决（`remove_resource::<SimState>()` + `StageEntities`
> 并行，Dv5）；`TickRecord` 由段边界以 `TickRecordRes` 搬入、段后取回（与 OutputDrain 同口径）。
> **实现面**：新增 `crate::entity::EntityAccess`（5 方法）+ 两份实现（`EntityStore` / `StageAccess`），
> 把 `settle_deaths` / `gain_exp` / `party_*` 链 / `drop_use_items_on_death` / `zil_kin_zombi_die`
> / `send_self_delay_msg_full` 全部收敛为 facade/段共用实现（facade 方法退化为薄包装，**无第三份拷贝**）。
> **RNG 对拍（已失效，不得复用；P4-2）**：原论证「`format!("{:?}", rng)` 与 `draws_after(seed, maxes)`
> 逐值相同 ⇒ 抽数点/次数/次序不变」**只钉得住抽数次数**（`internal_sample()` 的状态推进与 `max`
> 无关），钉不住 site/order/max 漂移。自 P4 起 RNG 证据一律用 `MIR2_RNG_LOG` **逐点 trace**
> （`seq/kind/max/result/site` 五列，base/head 各跑一遍逐行对比；见 P4 登记）。
> **段数口径（历史批次 P3b；单位 = 20 阶段）**：已系统化 **12 段**（+P3b #4/#17），余 8。
>
> **S4d-3/P4 落地登记（2026-11-13，第六批）**：`SimSlaveCleanup`（#8，tick_head）与
> `TailVerifyMapTime`（#18，tick_tail）已迁成段系统（各自一个可独立回退提交）：
> - `SimSlaveCleanup`：段位 = 原 `slave::slave_list_cleanup_all(self)` 行；槽位序 + 表内倒序
>   删除 + `slave_list` 写回 + ghost 主人不清理（B14），不抽 RNG；
> - `TailVerifyMapTime`：段位 = 原 `self.verify_players_map_time()` 行；槽位序 + 30s 严格 `>` 门
>   + `VerifyMapTime` 刷格 + HP/MP 钳制（`:230-245`），`pending_verify_health_changes` 由
>   facade 在段后 append（顺序不变），不抽 RNG。
> 两段沿用 Dv5 借用形状；`EntityAccess` 增 `map_binding_mut`（`EntityMut` 不含 `MapBinding`）。
> **RNG 逐点 trace（P2-1 口径）**：`MIR2_RNG_LOG` 在 base（168f18843）与 head 上跑同一夹具
> （`settle_deaths_pvp_calls_drop_use_items_twice`，site 全部落在未改动的 death_drop.rs），
> `seq/kind/max/result/site` 五列逐行 diff 0 行；两段窗口内 trace 0 条（代码里无 `rng` 调用）。
> **S4d-3/P5-pre 落地登记（2026-11-13，结构前置）**：Command 迁移的结构前置已落地（设计件
> P0 未交付项「`StageEntities::insert` + `refresh_archetypes` 接线 …… P5 前必须落地」）：
> - `world-bevy/src/tick.rs`：`StageEntities::insert<B: Bundle>(id, bundle)`（`S: Structural`；
>   取空闲槽 LIFO + 代际号 +1 + `next_id` 单调，`bind_new` 与 `EcsStore::insert` 同序）；
> - `world-bevy/src/ecs.rs`（**可见性微调，2 处**）：`SlotTable::bind_new` 新增 `pub(crate)`、
>   `EcsStore::refresh_archetypes` 改 `pub`（供 facade 段后刷新内核缓存）；
> - `world/src/entity.rs`：`EntityStore::refresh_views()`（段后钩子：刷新内核 read/write/pairs +
>   view*/mut_view 四个视图）、`StructuralAccess::{insert, remove}`（facade `EntityStore` 与
>   `StageAccess<S: Structural>` 两份实现；与 `EntityAccess` 分开，非结构段编译期无权）；
> - 牙：段内 insert 后 facade 未 refresh 不可见 / refresh 后 get+iter+get_mut 立即可见（P5P1 删
>   内核刷新、P5P2 删视图刷新均 RED）；段内 remove 后 facade 立即查不到（槽位真值）；半实体按
>   组件缺失 `None` + `StageSkip` 计数；段内插入的未登记组件读取仍 panic（registry fail-closed）。
> - **RNG**：本批 0 抽（`MIR2_RNG_LOG` 运行记录只有 2 行头 `INJECT_OK`/`SEED_PROBE`）。
> 段数口径（历史：P5-main 其后已交付，P7 收口后 20/20）：本批时点余 6 段。
>
> **T10 Top1 落地登记（2026-11-13，访问层预编译；卡 `openmir2-ecs-stage-whitelist-precompile`）**：
> `world-bevy` 的段适配器把「运行期白名单」从**逐次**的两步核对（`ComponentRegistry` 资源查询 +
> 注册表 `HashMap` 查询 + `reads()`/`writes()` 最多 25 条 `TypeId` 短链）改为**段实例预编译查表**：
> - `stage_spec!` 另外生成 `StageSpec::compiled_whitelist()`（`LazyLock` 静态清单，与
>   `reads`/`writes`、`Reads`/`Writes` 标记同源，`t_neg_9` 逐项比对）；
> - `StageEntities::new` 把「白名单 ∩ 已登记」编译成 `StageAccessTable`（`TypeId ⇒ 访问位`），
>   逐次访问只查一次表；**未命中一律交回旧判据**（注册表断言 + `reads`/`writes` 短链）⇒
>   三条 fail-closed 路径（越白名单 / 未登记 / 组件缺失）的判定与 panic 消息逐字不变；
> - 组合视图去掉每次调用的临时 `Vec` 分配，且**每个视图类型只核对一次**（`verified_views`；
>   第一次违规照旧 panic）；手写 `StageSpec` 无可枚举清单 ⇒ 全量走旧判据。
>   既有牙 `t_neg_1/4/5/6/7/8`、`t_generic_1/2` 全绿且未放宽。
>
> **实测收益与口径（11k 实体；同机交错 A/B——改前/改后二进制在同一次运行窗口内交替跑，本机处于
> 高负载窗口，绝对值受并行车道污染，结论取同轮相对量）**：
>
> | 负载 | 口径 | 改前 | 改后 | Δ |
> | --- | --- | --- | --- | --- |
> | 纯移动 `tick_bench`（11000×10 档） | P50，5 轮交错 | 77.5 ms（76.4–81.9） | **42.7 ms**（42.5–42.8） | **−45%** |
> | AI+buff 11k（合成怪 race=81/hp=100、`defence_up(5)`、400×400 图；预热 1 tick 后 8 tick） | min / 中位数，3 轮交错 | 62.4 / 65.4–72.9 ms | **38.0–39.2 / 39.4–46.8 ms** | **−38% / −31%** |
>
> 复现：`cd mir2-rs && cargo run -p mir2-world --release --bin tick_bench -- 11000 10`（纯移动档）；
> AI+buff 档的合成世界参数见上表（harness 是一次性临时 test，不入库）。

> **白名单精度损失登记（review 69bd8351 P5P-4/P5P-9；设计件 Dv6）**：为了让 `SimDup` 复用
> `EntityAccess`，其 spec 从 read 6 / write 3 扩到 **read 25 / write 22**（含 `Entity`、`DupState`、
> `Transform` 与 `EntityMut` 的 20 个写组件）——运行期白名单对该段实际失效（误写 `Inventory`
> 不会被拒），由 golden/parity + 评审兜底；这是「统一到 `EntityAccess`」的固有代价。另：
> `EntityAccess::map_binding_mut` 的段实现走 `view_mut::<(&mut MapBinding,)>`，`SimDup` 未声明
> `Writes<MapBinding>`（现不调用）——latent，若将来调用会 panic。
> **follow-up（monai.rs 不在本片写集）**：`monai.rs` 的 `count_at_cell` doc 仍写
> 「`crate::world::StageDupAccess`」，应改为 `StageAccess`/`EntityAccess` 口径，登记待 P6 或扩写集时清理。
> **S4d-3/P5-A1 落地登记（2026-11-13，Command·attack 族 port）**：attack 族 handler 已改成
> 「`EntityAccess` + `&mut SimState`」形态。**本批只做 port：Command 段仍未切系统，FIFO 入队序不变**。
> - `World::attack_once` → `Self::attack_once_impl<A: EntityAccess>(access, sim, actor, target)`；
>   facade 退化为一行委派，公开签名与全部调用点（命令 FIFO / monai 的 attack_target / npc 用例）零改动；
> - helper 链同形：`attacker_group_members_impl`、`attack_rng_of(&mut SimState)`、
>   `check_weapon_upgrade_status_impl`（配置值作入参、不读实体）、`make_posion_impl`、
>   `get_char_status_impl`；slave 侧 `send_struck_delay_msg_7_impl` /
>   `send_struck_delay_msg_refmessage_impl` / `next_msg_order_impl`（crate 内自由函数，与 P3b 同形）；
> - `entity.rs` **零改动**：本族用现有 `EntityAccess` 方法即可，未新增方法 ⇒ 卡面
>   「删新增方法分支必红」不适用；其余三份写集（`world.rs` / `slave.rs` / 本文件）按卡面。
> - **依赖面**：monai 的 **9 个** `send_struck_delay_msg_refmessage` 调用点与 **2 个**
>   `send_struck_delay_msg_7` 调用点全部走 facade、签名未变 ⇒ 零改动；攻击链只读
>   `crate::monai::ATTACK_STRUCK_DELAY_MS` 常量 ⇒ **不扩写集、不置 blocked**。
>   （P3 订正：原文写「8 个」；实数按 `rg 'send_struck_delay_msg_refmessage\(|send_struck_delay_msg_7\('
>   mir2-rs/crates/world/src/monai.rs` 的非测试段清点为 9 + 2。）
> - **RNG 逐点 trace（`MIR2_RNG_LOG`，五列 seq/kind/max/result/site）**：base `7a7706323` 与 head
>   各跑两副既有攻击夹具（`attack_poison_end_to_end_yields_char_status_change` 4 抽、
>   `attack_outcome_is_deterministic` 10 抽；site 全部落在未改动的 `combat.rs`），`diff -u` 0 行。
> - **牙（5 颗，均先红后绿）**：删目标 HP 回写 / 目标 `UseItems` 回写 / 武器磨损 `UseItems` 回写 /
>   `make_posion_impl` 的 `CharStatus` 回写 / `set_last_hiter` 回写，各自对应用例 RED；
>   另有 `attack_stage_access_path_matches_facade_path`：同一夹具跑 facade 与 `StageAccess` 两路，
>   比对 `AttackOutcome` 六字段 + 双方实体/待抄事件/消息队列快照，并用绝对 HP 断言钉住写回。
> - **判据**：六份 golden（`tests/parity/world/golden/*.txt`）blob 与 base 逐个相等（6/6）；
>   `cargo test -p mir2-parity-tests` 35 passed / 0 failed / 1 ignored（`table_counts` 需 MySQL）。
>
> **S4d-3/P5-A2 落地登记（2026-11-14，Command·walk/enter/leave/rush/push 五族 port）**：五族 handler 已改成
> 「`EntityAccess`（leave 另需 `StructuralAccess`）+ `&mut SimState`」形态。**本批只做 port：
> Command 段仍未切系统，FIFO 入队序 = 处理序不变；`tick_head` 的 `match cmd` 一行未动**。
> - `World::try_step` → `try_step_impl`（判据链 `try_step_blocked_impl` / `cell_free_blocked_impl` /
>   `classify_block_impl` 在 P6b2 已是 impl 形态）；P6b2 遗留的无 impl 包装 `try_step_blocked`
>   删除，其「先删后判」文档并入 `try_step_blocked_impl`。
> - `World::enter_world` → `enter_world_impl`（落格类型 `entity_cell_type` + `map.add_map_object` +
>   `MapBinding.add_to_mapped`）；`World::leave_world` → `leave_world_impl<A: EntityAccess + StructuralAccess>`
>   （摘格 `retain`/`clear` + `entities.remove` → `StructuralAccess::remove`）。
> - `World::rush_now` → `rush_now_impl`；私有 `can_walk_ignore_objects` → `can_walk_ignore_objects_impl(sim, ..)`。
> - `World::push_now` → `push_now_impl`，逐格推进体仍是 P3a 的 `char_pushed_core`（单一实现，
>   与 `SimDup` / slave `RM_DELAYPUSHED` 共用）。P3a 登记的「P5 统一时清理」按约执行：删除无调用方的
>   `World::char_pushed_now` facade（slave 已直接调 `char_pushed_core`）与 `World::can_walk_cell` 死代码；
>   oracle 逐句文档随函数迁到 `char_pushed_core`。
> - **WalkXY 面**：`ClientWalkXY` 的同步移动 `try_step_now` 已在 P6b2 port；host 侧 CM_WALK 的
>   `step_with_route` / `route_enter`（TransMap）**不属于 Command(#1) 段**，且 `route_enter` 依赖
>   `session.rs` 的 `switch_map`（本卡写集外）⇒ 本批不 port（若 Leader 需要，另行开卡扩写集）。
> - **RNG 逐点 trace（`MIR2_RNG_LOG` + `MIR2_RNG_SEED=42`，五列 seq/kind/arg/result/site）**：
>   base `62fc26fd7`（`git archive` 导出树 + 独立 target）与 head 各跑五副夹具
>   （`session_and_drops_match_csharp` 会话进/离图 + 走位 + 掉落、`push_command_emits_backstep_per_step`、
>   `rush_command_emits_rush_per_step`、`tick_order_is_deterministic_and_documented`、
>   `world_tick_consumes_rng_npc_before_merchant`）：**seq/kind/arg/result 四列逐行 diff 0**
>   （取数行 4 / 0 / 0 / 0 / 200,008；session 的 4 抽落在未改动的 `drop.rs:591/593/603`）。
>   site 列在 rngorder 夹具上有 **8 个位移对 / 120,000 行**，逐条回读两树源码文本相同——全部是
>   **用例自身的期望流复算行**（测试模块随本批插入下移 +323 行：11769→12092 等），
>   **零生产抽点位移**。本批五族自身**零抽数**（`try_step`/`enter`/`leave`/`rush`/`char_pushed_core`
>   均无 `Random` 调用），用整 tick 夹具证明其它消费者的取数序列未平移。
> - **牙（3 颗段语义 + 5 个变异重放）**：`walk_stage_access_blocked_wall_keeps_coords_and_drops_source_cell`
>   （撞墙：坐标不动 + 源格按 `move_object` 先删后判摘空；可走格 `Transform` 与格子一起迁移）、
>   `enter_leave_stage_access_lands_and_removes_actor`（落格 + `add_to_mapped`；摘格 + `remove`）、
>   `rush_push_stage_access_path_matches_facade_path`（段访问器与 facade 逐事件相同；rush 3 格截断 /
>   `RushKung` 正前格；push `nBackDir` + 走后格）。变异（只在本人 worktree 重放、恢复后 sha256 相等）：
>   删 `try_step_blocked_impl` 的 `Transform` 写回 / 删 enter 的 `add_to_mapped` 写回 / 删 leave 的
>   `access.remove` / rush 步数截到 1 / push 的 `back_dir` 改 `n_dir`，五者均 RED。
> - **判据**：六份 golden blob 6/6 与 base 相等；`cargo test --workspace --no-fail-fast` =
>   **157 suites / 3876 passed / 0 failed / 69 ignored**（本批 +3 条段语义牙，`mir2-world` lib
>   762→765；parity 全清单 0 failed）；段序牙与既有 FIFO（`tick_order_is_deterministic_and_documented`）/
>   推挤/冲刺用例未放宽。

> **S4d-3/P5-A3 落地登记（2026-11-14，Command·spawn/butch 两族 port；九族收尾）**：spawn / butch /
> butch_effect 三族 handler 已改成「`EntityAccess`（spawn 另需 `StructuralAccess`）+ `&mut SimState`
> + `&mut TickRecord`」形态。**本批只做 port：Command 段仍未切系统，FIFO 入队序 = 处理序不变；
> `tick_head` 的 `match cmd` 一行未动**。
> - `World::spawn_monster_now` → `Self::spawn_monster_now_impl<A: EntityAccess + StructuralAccess>`：
>   越界门 → 掉落预算（`generate_drops`，生成时取数）→ `monster_from_row` → `StructuralAccess::insert`
>   → `enter_world_impl` 落格。facade 一行委派并返回 `ok`；`_record` 只为统一 Command-handler 形态
>   保留（本族不产 `TickRecord` 事件，`processed` 记账仍在 `tick_head` 调用点）。
> - `World::butch_effect_now` → `butch_effect_now_impl<A: EntityAccess>`：全部门（`|Δ|<=2` /
>   `IsValidObject` 格成员 / `Death && !Skeleton && Animal`）在两次抽**之前**；门过 ⇒ 恰 2 抽
>   （先 `Random(16)+5`、再 `Random(201)+100`）。命中骨架支 ⇒ `record.skeletons` 一条（发送者 = 尸体）。
> - `World::butch_now` → `butch_now_impl<A: EntityAccess>`：只读屠宰者坐标；`record.butches` 一条。
>   本族无 RNG、不读非实体状态（`_sim` 保留统一形态）。
> - 三族的 `processed` 记账仍由**调用点**按返回值记（与旧 `tick_head` 同拆分）；facade 用一次性
>   scratch `TickRecord` 承接语义事件，真实 record 的入队点未变。
> - **RNG 逐点 trace（`MIR2_RNG_LOG` + `MIR2_RNG_SEED=42`，五列 seq/kind/max/result/site）**：
>   base `08fa9c890`（`git show` 取回旧 `world.rs`，跑完恢复并核 sha256）与 head 各跑三副夹具：
>   `monster_death_drops_items_and_awards_exp`（整 tick 7 抽，含 spawn 的掉落预算）、
>   `butch_effect_hits_zero_leathery_sets_skeleton_and_records_event`（生产 2 抽 + 用例参照 3 抽）、
>   `butch_command_emits_event_at_current_cell`（0 抽）。**seq/kind/max/result 四列逐行 diff 0**；
>   site 列位移 5 对，逐条回读两树源码文本相同：生产两抽 `world.rs:10171/10172 →
>   10261/10262`（函数迁到 impl，接收者 `self.rng` → `sim.rng`；位移 = spawn impl 增长的 +90 行），
>   用例参照抽 3 行随测试模块下移（+402）——**零生产抽点位移**（formula/combat 站点逐行相同）。
> - **牙（2 颗段语义 + 4 个变异重放）**：
>   `spawn_stage_access_path_matches_facade_path`：结构插入 + `enter_world` 落格（cell 登记
>   `CellType::Monster` + `add_to_mapped`）、`race = 80`、金币/掉落清单、掉落预算的 RNG 流位置，
>   以及越界门「零抽数」；`butch_stage_access_path_matches_facade_path`：尸体转肉（`BodyLeathery`
>   归零 ⇒ `Skeleton = true` 且复位 50、`MeatQuality` 按第 2 抽回绕扣减、`SkeletonEvent` 发送者为
>   尸体、屠宰者 `DeathTick`）+ 恰 2 抽 + `butch_now` 的屠宰者坐标/缺失实体支。变异（只在本人
>   worktree 重放、恢复后 sha256 相等）：删 spawn 的 `enter_world_impl` 调用 / 对调 butch 两次抽 /
>   删 `record.skeletons` 记账 / 写错 `ButchEvent` 的 y 坐标，四者均 RED。
> - **判据**：六份 golden blob 6/6 与 base 相等（`git diff 08fa9c890 -- tests/parity/world/golden`
>   空）；`cargo test --workspace --no-fail-fast` = **157 suites / 3878 passed / 0 failed / 69 ignored**
>   （本批 +2 条段语义牙，`mir2-world` lib 765→767；parity 全清单 0 failed）；五门见证 head。

> **S4d-3/P6a 落地登记（2026-11-13，模块段批量化）**：本批只交付 **#9 `SimBuff`**；
> #5 `SimSelfDeliver` 与 #11 `SimNpc` **受阻**（依赖面超出卡面写集，按 Leader 批量化口径登记，未扩写集）。
> - **#9 `SimBuff`（已系统化）**：段系统 `sim_buff_stage_system`（`TickStage::SimBuff`，#9）；段位 =
>   `tick_head` 原 `if self.buff_enabled { self.buff_tick() }` 那一行（`SimSlaveCleanup` 之后、
>   `SimMonsterAi` 之前）。`BuffSystem::do_work_impl` / `operate` / `damage_health_impl` 改为
>   `EntityAccess` 形态，facade `World::buff_do_work` 与段系统共用同一份实现；`World::buff_tick`
>   退化为「驱动该段 + 取 `StageOut::buff`」的兼容入口。`EntityAccess` 新增 `recovery_mut`
>   （毒伤段写 `Recovery::health_tick`/`spell_tick`）。**不抽 RNG**（`operate`/`reap_destroyed`/
>   `damage_health_impl` 无 `rng` 调用）⇒ RNG 消费者次序不变。诊断：按 pass 的命名探针
>   `buff.pass` 取消（聚合耗时仍在 `TickProfile` 的 `SimBuff` 段），见 `buff_tick` doc。
> - **#5 `SimSelfDeliver`（blocked）**：段主体在 `slave.rs::World::deliver_self_delay_msgs_with`
>   （`slave.rs` 不在本卡写集），且每个 ident 效果体都是 `&mut World` 形态的跨模块调用
>   （`special_monster::clone_operate`/`operate_special`/`special_spawn_request`、
>   `process_slave_mutiny`/`process_slave_ghost`、`mag_make_private_transparent`、
>   `make_open_health`、`open_holy_seize_mode`、`deliver_delay_magic`、`deliver_poison`、
>   `char_pushed_now`）。要落 `(EntityAccess, &mut SimState)` 形态必须先扩写集到
>   `slave.rs` + `special_monster.rs`（+ 视情况 `action.rs`）。
> - **#11 `SimNpc`（blocked）**：`npc_tick` 的每 NPC 尾段调 `monai::animal_run` /
>   `monai::base_object_run_monster`（`monai.rs`），`BoCanMove` 支调
>   `merchant::map_random_move`（`merchant.rs`）——三者都是 `&mut World` 形态且不在本卡写集；
>   `base_object_run_monster` 还串 `aoi`/`combat`/`mongen`/`special_monster`。要落段系统必须先扩
>   写集到 `monai.rs` + `merchant.rs`。
>
> **S4d-3/P6a2 落地登记（2026-11-14，#5 `SimSelfDeliver`）**：P6a 的两段 blocked 按 Leader 裁决扩写集
> 后重做；本批交付 **#5**，#11 仍 blocked（依赖面仍超写集，见下）。
> - **#5 `SimSelfDeliver`（已系统化）**：段系统 `sim_self_deliver_stage_system`
>   （`TickStage::SimSelfDeliver`，#5）；段位 = `tick_head` 原
>   `record.slave_self_deliveries = self.deliver_self_delay_msgs()` 那一行（`SimSettleDeaths` 之后、
>   `SimExtraAbil` 之前）。实现体 = `slave::deliver_self_delay_msgs_impl`（`EntityAccess` +
>   `&mut SimState`）；facade `World::deliver_self_delay_msgs[_with]` 与段共用同一份，无第二份拷贝。
>   效果体链一并 port：`clone_operate` / `special_spawn_request`（`special_monster.rs`）、
>   `process_slave_mutiny` / `process_slave_ghost` / `deliver_delay_magic` / `deliver_poison`
>   （`slave.rs`）、`mag_make_private_transparent` / `make_open_health` / `open_holy_seize_mode` /
>   `set_pk_flag`（`world.rs`）、`animal_struck` / `break_holy_seize_mode` / `soccer_ball_struck` /
>   `set_target_creature` / `send_ref_msg`（`monai.rs`）；`session::send_ref_msg_targets_at` 抽出
>   `_impl`（格扫算法仍单份）。`EntityAccess` 新增 `PvpStateAccess`（`PvpState` 不在 `EntityMut`
>   组合视图内）；段 spec = 24 读 / 22 写（`EntityMutData` 20 + `Transform` + `PvpState`）。
> - **`RM_ZEN_BEE` 的宿主同步产仔**：`SpecialSpawner::regen_monster_by_name` 取 `&mut World`，
>   段访问器无法提供 ⇒ 段恒走「入队 + 宿主 `flush_special_spawns`」形态；facade 的
>   `_with(Some(spawner))` 兼容入口在泵返回后同步处理本次新入队请求（仓库内无调用方，登记）。
> - **RNG**：本段抽数（`RM_TRANSPARENT` 的 `R(2)`、`RM_DELAYMAGIC` 的 MSD、`RM_STRUCK` 的
>   `Random(6)`/`Random(300)`、叛变的 `Random(rate)`）；段位未动 ⇒ 消费者序不变。
> - **#11 `SimNpc`（仍 blocked）**：`npc_tick` / `npc_run` 与 `guild_official_run_body` /
>   `merchant_body_run` 位于 **`npc.rs`（不在 P6a2 写集）**；其余依赖链
>   （`monai::animal_run` / `base_object_run_monster` / `merchant::map_random_move`）在写集内。
>   需先把 `npc.rs` 加入写集再落地。
>
> **S4d-3/P6a2b 落地登记（2026-11-14，#11 `SimNpc`）**：P6a/P6a2 的最后一个 blocked 段按 Leader
> 裁决把 `npc.rs` 加入写集后落地；本批交付 **#11**。
> - **#11 `SimNpc`（已系统化）**：段系统 `sim_npc_stage_system`（`TickStage::SimNpc`，#11）；段位 =
>   `tick_head` 原 `let n = self.npc_tick();` 那一行（`SimBuff` 之后、`SimMerchant` 之前；oracle
>   `MerchantProcessor.ExecuteInternal` 先 `ProcessNpcs` 后 `ProcessMerchants` ⇒ RNG 消费者序不变）。
>   实现体 = `npc::npc_tick_impl`（`EntityAccess` + `StructuralAccess` + `&mut SimState`）；facade
>   `World::npc_tick` 退化为「驱动该段 + 取 `StageOut::npc`」，签名与调用点不变。
> - **尾段链一并 port**：`npc_run` / `guild_official_run_body` / `merchant_body_run` → `*_impl`
>   （`npc.rs`）；`monai::animal_run` / `base_object_run_monster` / `make_ghost` /
>   `target_cret_cleanup` / `clear_target_creature`（`monai.rs`）；`merchant::map_random_move`
>   （`merchant.rs`）；`disappear_a_impl`（`world.rs`，`VerifyMapTime` 复用既有 P4 实现）。
>   `base_object_run_monster_impl` 的 `RM_UPDATEVIEWRANGE` 段经 `entity::AoiAccess` 适配器复用
>   `aoi::update_monster_visible`（同一份格扫算法，不复制第二份）。
> - **结构段**：Ghost 60s 过期支 `QuestNpcList.RemoveAt(i)` 的等价物是 `remove` 实体 ⇒ `SimNpc`
>   声明 `Structural`；facade 在段边界后 `refresh_views()`（`World::run_npc_stage`），否则读缓存
>   仍看得到已删实体。
> - **写集**：`EntityMutData` 的 20 组件 + `Transform`（`MapRandomMove` 落点）+ `MapBinding`
>   （`VerifyMapTime` / `ClearTargetCreat` / `DisappearA` / 可见刷新）+ `Recovery`（`base.Run`
>   恢复段）；读集为 `StageAccess` 的 24 组件全集。`EntityAccess` 新增 `ai_mut`（AOI 适配器用）。
> - **RNG**：本段抽数（`GuildOfficial.Run` 的 `Random(40)`/`RandomByte(8)`/`Random(30)`、
>   `Merchant.Run` 的 `Random(50)`/`RandomByte(8)`/`Random(50)`、`BoCanMove` 支的
>   `MapRandomMove` 两抽 + 移位环）；段位未动 ⇒ 消费者序不变。六副既有 NPC 夹具 base/head
>   逐点 trace：83 行、前四列（seq/kind/max/result）`diff` 0 行；site 列只有 `npc.rs` 行号位移
>   （`*_impl` 的 run 体 +48/+53、两副单测自身的复算行 +55/+108；`entity.rs` 的构造 4 抽与
>   `combat.rs` 的攻击抽点不变）。
> - **牙**：删 `HeadRunner` 的 `SimNpc` 注册 ⇒ `tick_stage_registrations_are_wired_in_order`
>   panic（段序牙已含三段）；新增 `npc_stage_can_move_branch_writes_transform`（`BoCanMove` 支的
>   `Transform` 回写 + 取数对齐）；既有
>   `player_attack_npc_produces_name_color_through_base_run` 覆盖尾段
>   `base_object_run_monster`（删尾段调用 ⇒ 656 缺失 ⇒ 红）。
>
> **S4d-3/P6b 落地登记（2026-11-14，#12 `SimMerchant`）**：本轮最后一批模块段；#10 `SimMonsterAi`
> 置 **blocked**（依赖面超出本卡写集，见下），本批交付 **#12**。
> - **#12 `SimMerchant`（已系统化）**：段系统 `sim_merchant_stage_system`（`TickStage::SimMerchant`，
>   #12）；段位 = `tick_head` 原 `if self.merchant_enabled { let m = self.merchant_tick(); }` 那一行
>   （`SimNpc` 之后、`SimPlayerRunExpiry` 之前；oracle `MerchantProcessor.ExecuteInternal` 先
>   `ProcessNpcs` 后 `ProcessMerchants` ⇒ RNG 消费者序不变）。实现体 =
>   `merchant::merchant_tick_impl`（`EntityAccess` + `StructuralAccess` + `&mut SimState`）；
>   facade `World::merchant_tick` 退化为「驱动该段 + 取 `StageOut::merchant`」，签名与全部调用点不变。
> - **链 port（除 `merchant_goods_count` 外单份实现）**：`merchant_run` / `refill_goods` → `_impl`；
>   `merchant_refill_goods_items` / `merchant_del_items_from_end` / `make_merchant_item_by_name` /
>   `std_item_idx_by_name` / `std_item_by_idx` 抽出访问器/目录参数形态，facade 入口退化为薄包装。
>   **例外（F-2 P3）**：`merchant_goods_count` 未改动，仍经 `merchant_goods_group` /
>   `merchant_goods_groups` 自算，与段内 `merchant_goods_count_impl` 构成同一查询的第二份等价
>   实现（find 首组 + `len`，无分支差异）；生产路径已全走 `_impl`，facade 仅剩本文件测试 3 处调用。
>   尾段复用既有 `monai::animal_run_impl` / `base_object_run_monster_impl`、
>   `merchant::map_random_move_impl`、`session::send_ref_msg_targets_at_impl`、
>   `World::verify_map_time_impl`。
> - **结构段**：Ghost 60s 过期支 `MerchantList.RemoveAt(i)` 的等价物是 `remove` 实体 ⇒
>   `SimMerchant` 声明 `Structural`；facade 在段边界后 `refresh_views()`
>   （`World::run_merchant_stage`）。
> - **写集**：`EntityMutData` 的 20 组件 + `Transform`（`MapRandomMove` 落点）+ `MapBinding`
>   （尾段 `VerifyMapTime`）+ `Recovery`（尾段 `base.Run` 恢复段）；读集为 `StageAccess` 的
>   24 组件全集。
> - **RNG**：本段抽数（`Merchant.Run` 的 `Random(50)` / `RandomByte(8)` / `Random(50)`、
>   `BoCanMove` 支的 `MapRandomMove` 两抽 + 移位环）；段位未动 ⇒ 消费者序不变。六副既有夹具
>   （`merchant_run_rng_stream_matches_oracle_order` / `merchant_can_move_uses_two_map_random_draws` /
>   `merchant_pass_runs_each_of_many_merchants_once` /
>   `castle_merchant_fixed_hide_toggles_on_war_transitions` /
>   `hidden_merchant_turn_and_rng_hit_are_self_only` / `world_tick_consumes_rng_npc_before_merchant`）
>   base/head 逐点 trace：合计 201,878 行；**seq/kind/max/result 四列 `diff` 0 行**。site 列 32 个
>   位移对，逐条回读：生产抽点 5 处（`merchant_run` 的 3 抽只把 `world.rng` 改名为 `sim.rng`、
>   `map_random_move_xy` 的 2 抽文本未变；都只是行号随 `merchant_tick` 段系统插入而下移），
>   其余 27 处全部是**用例自身的期望流复算行**（`*_rng_*` / `world_tick_consumes_*` 测试就地
>   重算 oracle 序列，随测试整体下移）。`entity.rs`（商人构造 4 抽）与 `npc.rs`（`GuildOfficial.Run`）
>   的抽点两侧完全相同（同 site 同值，共 1,056 / 40,000 条，未进入 site diff）；
>   `space_move.rs` 的移位环在这些夹具里零抽（落点可走）。
> - **trace 归档补正（F-1，2026-12-11）**：作者随 patch 提交的 `trace_head` 归档产自 05:30 的
>   非交付树（`merchant.rs` 站点行号整体比交付 head 多 2：生产 1586/1596/1932/1933 vs 交付 head 的
>   1584/1594/1930/1931，用例期望流 2352-2355 vs 2350-2353 等；`world.rs` / `entity.rs` 站点不变）。
>   2026-12-11 在交付 head `d186e2d3f` 重跑六副夹具（`MIR2_RNG_SEED=42` + `MIR2_RNG_LOG`，
>   逐测试独立进程、`--test-threads=1`）：两侧行数同为 16/20/1538/32/262/200010（合计 201,878，
>   去每文件 2 行头 = 201,866 个抽数点），seq/kind/max/result 四列 0 行差异；corrected site 清单
>   （base `58aeffcb6` → 交付 head，全部同一语句纯行号位移；merchant.rs 24 = 生产 5 + 用例期望流
>   19、world.rs 8，合计 32 对）：生产 5 处 = merchant.rs 1572→1584 / 1573→1585 / 1582→1594 /
>   1787→1930 / 1788→1931（前三处仅 `world.rng`→`sim.rng`，后两处文本逐字相同）；用例期望流
>   27 处 = merchant.rs 2207-2210→2350-2353、2305/2309/2312→2448/2452/2455、2348/2349→2491/2492、
>   2369/2370→2512/2513、2389→2532、2674/2675→2817/2818、2792/2795/2798/2799→2935/2938/2941/2942、
>   2803→2946，world.rs 11163/11164/11166/11168/11169/11171/11193/11194→
>   11341/11342/11344/11346/11347/11349/11371/11372。**归档行号 = 本清单 merchant.rs 侧 +2**
>   （world.rs 相同）；四列数值不受影响。
> - **牙**：删 `HeadRunner` 的 `SimMerchant` 注册 ⇒ `tick_stage_registrations_are_wired_in_order`
>   panic（段序牙已含四段）；新增 `merchant_stage_runs_then_ghost_expiry_removes`
>   （`RunTick = now` 回写 + Ghost 支段内 `remove` + 段后 `merchant_ids_sorted` 为空）。
> - **#10 `SimMonsterAi`（blocked）**：`monster_ai_tick` 的 Run 链在 3 个**写集外**文件里调用
>   `&mut World` 形态函数——`slave.rs`（`check_royalty`）、`space_move.rs`（`monster_space_move`）、
>   `special_monster.rs`（`special_monster_run` / `make_child` / `cleanup_children`）。要落段系统
>   必须先把这三处 port 成 `_impl`（另加写集内的 `monai.rs` 全 Run 链与 `world.rs` 若干
>   `&mut World` 方法的 `_impl` 化）。本批未改这三文件一行，段位/取数/可见性门保持不变。

> **S4d-3/P6b2 落地登记（2026-11-14，#10 `SimMonsterAi`）**：P6b 的 blocked 段按 Leader 扩写集
> （`world.rs` / `monai.rs` / `slave.rs` / `space_move.rs` / `special_monster.rs` / `entity.rs` + 本文件）
> 落地；本批交付 **#10**，20 阶段余 `#1 Command`。
> - **#10 `SimMonsterAi`（已系统化）**：段系统 `sim_monster_ai_stage_system`（`TickStage::SimMonsterAi`，
>   #10）；段位 = `tick_head` 原 `if self.ai_enabled { crate::monai::monster_ai_tick(self); }` 那一行
>   （`SimBuff` 之后、`SimNpc` 之前；oracle `ProcessMonsters` 线程 + 设计 §5.2 的 RNG 消费者序不变）。
>   实现体 = `monai::monster_ai_tick_impl`（`EntityAccess` + `&mut SimState`）；facade
>   `monai::monster_ai_tick` 退化为薄包装（签名与全部调用点不变）。
> - **全量扫描段的三条语义逐句保留**：① 收集序 = `EntityAccess::order_ids`（= `EntityStore::iter_ref`
>   的槽位插入序，非 `Query` 迭代序）；② 身份门 `race > ActorRace.Play && merchant.is_none() &&
>   npc.is_none() && !ghost`；③ 不可见怪跳步门 `!IsVisibleActive && ProcessRunCount <
>   ProcessMonsterInterval`（严格 `<`，计数清零点在 Run 前，与 `WorldServer.MonGen.cs:294-314` 同序）。
> - **链 port（单份实现，facade 薄包装）**：`monai.rs` 的 Run 链 113 个 `&mut World` 函数（113 =
>   卡面「Run 链入口」口径；机测本批 `monai.rs` 新增 `_impl` **116** 个 + 非 `_impl` 辅助
>   `send_ref_msg_impl_default` 1 个，base 既有 `_impl` 14 个——两数口径不同，非漏 port）改
>   `(EntityAccess, &mut SimState)` 形态并保留同名 `&mut World` 兼容入口（`wondering` / `search_target` /
>   `goto_target_xy` / `monster_run` / `monster_class_run` / 专用怪 `Run` 覆写族等）；跨文件依赖
>   port 成 `_impl`：`slave::check_royalty_impl`、`space_move::monster_space_move_impl`、
>   `special_monster::special_monster_run_impl`（含 `make_child` / `cleanup_children`）；
>   复用既有 `merchant::map_random_move_impl`、`buff::damage_health_impl`、
>   `monai::animal_run_impl` / `base_object_run_monster_impl`、`session::send_ref_msg_targets_at_impl`。
> - **`world.rs` 访问器化**：`try_step_now_impl`（含 `try_step_now_blocked_impl` /
>   `try_step_blocked_impl` / `cell_free_blocked_impl` / `classify_block_impl`）、
>   `moving_object_at_impl`、`base_objects_at_impl`（两口径）、`can_walk_at_impl`、`can_fly_impl`、
>   `event_at_impl`、`add_fire_burn_event_impl` / `add_map_event_at_impl` / `add_dig_out_event_impl`、
>   `actor_guild_impl` / `is_ally_guild_impl` / `castle_exempts_guild_impl`、
>   `guard_crime_for_castle_tick_impl` / `clear_guard_crime_for_castle_impl`、
>   `record_castle_structure_impl`、`mag_pass_through_magic_impl`、`target_anti_poison_impl`、
>   `process_run_count_impl` / `set_process_run_count_impl`；facade 全部退化为一行委托。
> - **写集**：`EntityMutData` 的 20 组件 + `Transform`（`WalkTo`/`TryStepNow` 落点）+
>   `MapBinding`（`SearchTarget` 可见集 / `VerifyMapTime`）+ `Recovery`（`base.Run` 恢复段）；
>   读集为 `StageAccess` 的 24 组件全集。**非结构段**：产仔/召唤走既有 `pending_special_*` /
>   `pending_sculture_spawns` 队列（宿主排水），段内不 `insert`/`remove`，无需 `refresh_views()`。
> - **RNG**：本段是最大消费者（`Think`/`Wondering`/`GotoTargetXY`/`SearchTarget`/专用怪 `Run`/
>   召唤/攻击抽数）。十副既有夹具（`wondering_turn_branch_matches_oracle_draw_order` /
>   `goto_target_xy_walks_and_consumes_one_random3` /
>   `monster_ai_tick_is_slot_ordered_and_deterministic` /
>   `mb4_siege_failure_falls_back_to_map_random_move_with_two_draws` /
>   `mb7_r05_bone_king_integer_division_and_slave_draw_order` /
>   `atk_spit_spider_hits_with_magic_damage_poison_and_exact_draws` /
>   `mb6_r14_use_magic_threshold_and_lighting_attack_rng` /
>   `fireball_only_draws_dc_when_anti_magic_zero` /
>   `mb1_big_heart_attack_target_draws_once_and_delivers_after_200ms` /
>   `green_monster_draws_before_dechealth_gate`）base/head 逐点 trace：合计 **283 行；
>   seq/kind/max/result 四列 `diff` 0 行**。site 列 57 个位移对，逐条回读：生产抽点 **11 对**
>   （`wondering` ×3、`spit_attack` ×3、`goto_target_xy`、`green_red_monster_run`、
>   `big_heart_attack_target`、`bone_king_call_slave`、`flush_sculture_spawns` 各 1；都是同一函数
>   改名为 `*_impl`/随插入的兼容包装下移，文本与值不变），其余 **46 对**全部是**用例自身的期望流
>   复算行**（`seed_with_gate` / `assert_stream_eq` / `seed_with_last_zero` 等测试辅助与各用例
>   就地重算 oracle 序列，随测试模块整体下移）。
> - **诊断偏差（登记）**：按 pass 的命名探针 `monai.collect` 取消（与 P6a 的 `buff.pass` 同口径）；
>   聚合耗时仍由 `TickProfile` 的 `SimMonsterAi` 段给出，收集逻辑（槽位序）不变。
> - **牙**：删 `HeadRunner` 的 `SimMonsterAi` 注册 ⇒ `tick_stage_registrations_are_wired_in_order`
>   panic（段序牙已含五段）；新增段语义牙三条——
>   `monster_ai_stage_process_run_count_gate_throttles_invisible_monster`（0→1→2→清零/Run 的
>   严格 `<` 门）、`monster_ai_stage_visible_active_bypasses_process_run_count_gate`
>   （`IsVisibleActive` 直接走 else 支）、
>   `monster_ai_stage_walk_writes_transform_through_stage_access`（`GotoTargetXY` 单步落点经
>   `StageAccess` 写回 `Transform`；`Transform` 缺失/只读 ⇒ `view_mut` 运行期 panic）。

> **段数口径（历史批次 P6b2 交付 head；单位 = 20 阶段）**：已系统化 **19 段**（P1 的 #0/#2/#15/#19 + P2–P4 的
> #3/#4/#6/#7/#8/#13/#14/#16/#17/#18 + P6a 的 #9 + P6a2 的 #5 + P6a2b 的 #11 + P6b 的 #12 +
> 本批 #10），**余 1 段：`#1 Command`**。
> **历史注（F2）**：P7 已补 #1 `Command`，当前口径见下方「20/20 全部系统化」，本段是 P6b2 时点快照。

> **S4d-3/P7 落地登记（2026-11-14，#1 `Command`；20/20 收口）**：命令 FIFO 的内联 `match cmd`
> 整体切成段系统，`tick_head` 只剩边界代码。
> - **段系统**：`sim_command_stage_system`（`TickStage::Command`，#1）；注册在 `HeadRunner::new`
>   （`Clock` 之后第一个段），`StageTrace` 记 `TickStage::Command`。段位 = 迁移前那一行
>   （`Clock` 之后、PL-1 快照 `SimHiterSnapshot` 之前）⇒ **RNG 消费者次序不变**。
> - **FIFO 入队序 = 处理序**：段内是**一个** `while let Some(cmd) = pending.0.pop_front()` 循环 +
>   逐臂 `World::apply_command`（九族一律调已 port 的 `*_impl`）；队列本身由 `CommandQueueRes`
>   在段边界整条移入/移出（tick 内不产命令 ⇒ 只减不增）。**不重排、不拆系统、不并行**。
>   牙 `command_stage_keeps_fifo_order_within_one_tick`：同一 tick 内
>   `SpawnMonster(2) → Attack(p→2) → Walk(p,+1)`，断言 `record.processed` 的 id 序 = `[2, p, p]`、
>   `record.attacks` 恰一条（**同段 `insert` 的实体对后续命令立即可见**）、`Walk` 生效。
>   把 `pop_front` 改 `pop_back` ⇒ 处理序变成 `[p, p, 2]` 且攻击看不到目标 ⇒ 红（实测 2 条用例红）。
> - **传真实 `TickRecord`（P5-A3 遗留 cleanup）**：`TickRecordRes` 在段边界插入、段内取用；
>   `spawn_monster_now` / `butch_effect_now` / `butch_now` 三个 facade **不再自造 scratch record**
>   （P7 起接收调用方的 `&mut TickRecord`），`record.processed` 仍由 `World::apply_command`（调用点）
>   记，`butches`/`skeletons` 由各自 impl 独占写入（迁移前是 facade scratch + `tick_head` 手工补写，
>   向量互不相交 ⇒ 逐项相同）。等价牙 `butch_stage_access_path_matches_facade_path` 增两条断言：
>   facade 传真实 record 的 `skeletons`/`butches` 与段路径逐项相同。
> - **结构段**：`Command::SpawnMonster`（`insert`）与 `Command::Leave`（`remove`）⇒
>   `impl Structural for SimCommand`；`tick_head` 在段边界后立即 `EntityStore::refresh_views()`
>   （快照/结算/AI/宿主段必须看得到新生成的怪、看不到已离场的实体）。非结构段编译期仍拿不到
>   `insert`/`remove`（`StructuralAccess` 的 `S: Structural` 门未放宽）。
>   **独立牙（review f6f410d3 F1 更正）**：FIFO 牙 `command_stage_keeps_fifo_order_within_one_tick`
>   的段后可见断言**不承重**——该用例同一 tick 先 `add_entity` 了玩家，facade 早已见过 25 组件
>   archetype，删 `refresh_views()` 它仍绿。真正的独立牙是
>   `budget_monster_drops_matches_spawn_monster_now_drop_budget`（`world.rs` 空世界首实体路径：
>   `World::new` → `enqueue(SpawnMonster)` → `tick()` → `entities.get(2)`）：archetype 在
>   **Command 段内才首次创建**，facade 的 `view_state`/`read_state` 只有
>   `EntityStore::refresh_views()` 会 `update_archetypes`；删掉段边界这次调用 ⇒ 段后 `get(2)`
>   为 `None` ⇒ `.expect("spawned")` panic（reviewer-25 独立复现：删 `tick_head` 段边界的
>   `self.entities.refresh_views();` ⇒ 该用例 FAILED，lib 767 passed / 1 failed；head 原样
>   768 passed）。`refresh_views()` 仍是 P5-pre 的段边界契约（结构段后可见性的唯一刷新入口）。
> - **写集**：`EntityMutData` 的 20 组件 + `Transform`（`try_step`/`char_pushed_core` 落点）+
>   `MapBinding`（`enter_world_impl` 的 `add_to_mapped`）；读集为 `StageAccess` 的 24 组件全集
>   （`EntityMut` 组合视图要求）。`PvpState`/`Recovery`/`DupState` 本段不写（未声明写）。
> - **facade 清点**：`World::try_step`（唯一无测试引用的薄包装）随 P7 删除；
>   `attack_once`/`rush_now`/`spawn_monster_now`/`butch_effect_now`/`butch_now` 保留为用例的
>   `EntityStore` 对照入口（`#[allow(dead_code)]`，与 `death_drop.rs` / `monai.rs` 同口径注释）。
> - **RNG 逐点 trace（`MIR2_RNG_LOG` + `MIR2_RNG_SEED=42`，五列 seq/kind/max/result/site）**：
>   base `8cf3e8dee`（`git show` 取回旧 `world.rs`，sha256=`6550913c3e41…`，跑完恢复并核
>   sha256=`e5400ca4aa7c…`）与 head 各跑三族夹具：`attack_outcome_is_deterministic`（12 行）、
>   `monster_death_drops_items_and_awards_exp`（9 行，含 spawn 的掉落预算）、
>   `butch_effect_hits_zero_leathery_sets_skeleton_and_records_event`（7 行，恰 2 抽）。
>   **seq/kind/max/result 四列逐行 `diff` 0 行**（三族全覆盖）。
> - **变异（只在本人 worktree 重放；恢复后 sha256 相等、`git status` 只有本批改动）**：
>   M1 删 `HeadRunner::new` 的 `TickStage::Command` 注册 ⇒ 段序牙 panic（`段 Command 未在
>   HeadRunner 注册`），`mir2-world` lib 全量 **125 failed / 643 passed**；M2 `pop_front` 改
>   `pop_back` ⇒ FIFO 牙红（`[1,1,2]` vs `[2,1,1]`），全量 **2 failed / 766 passed**
>   （另一条是 `p3b2_mag_objects_in_range_order_is_x_then_y_then_objlist`，同样对处理序敏感）。
> - **可回滚**：单独一个提交；`git revert <sha>` 后回到 `tick_head` 内联 `while let Some(cmd) =
>   self.pending.pop_front() { match cmd { … } }` 形态（facade 签名、`try_step`、三族 record 参数、
>   段注册一并还原），仍编译、测试绿（revert 树 = base 树）。
> - **判据**：六份 golden blob 6/6 与 base 相等（`git hash-object` 逐个对照）；三族 RNG trace 四列
>   diff 0；五门 @head 见本卡 patch 的 `gates_at_head`。

> **段数口径（P7 交付 head；单位 = 20 阶段）**：**20/20 全部系统化**（本批补 #1 `Command`）。
> `HeadRunner` 仍是「每段一个 `TickRunner`」（段边界要搬 `SimState`/`TickRecordRes`/
> `CommandQueueRes`/`TickEntityIds`）；合成单个 `TickRunner` 需要把这些资源窗口统一到整条 head
> 链，属后续优化，不影响段序或 RNG 消费者序。
>
> **S4d 收口（2026-11-14；20/20 全部系统化）**：P1–P7 的 20 个 tick 阶段全部切成段系统，
> `tick_head` 只剩边界代码（搬 `SimState`/`TickRecordRes`/`CommandQueueRes`/`TickEntityIds`
> 与段后 `refresh_views()`）。
> - **段号清点（20/20）**：P1 #0/#2/#15/#19 + P2 #3/#6/#13/#16 + P2b #7 + P3a #14 +
>   P3b #4/#17 + P4 #8/#18 + P5-pre/P5-main + P6a #9 + P6a2 #5 + P6a2b #11 + P6b #12 +
>   P6b2 #10 + P5-A1/A2/A3 Command 九族 handler port + P7 #1 `Command`。
> - **里程碑提交**：`80f97231e`（P7 merge，父 `e2cbb6517`）。
> - **关键判据**：`tick_head` 只剩边界；Command FIFO 入队序 = 处理序
>   （`command_stage_keeps_fifo_order_within_one_tick`）；`git revert` 后树 = base 树
>   （逐字节回同）；world golden 6/6 与 base 相等、parity 包 0 failed、三族 RNG trace 的
>   seq/kind/max/result 四列 diff 0。
> - **遗留 follow-up（不阻塞收口）**：P5M-1..6（remove 分支刷新无牙、`refresh_archetypes`
>   「刷全部」无牙、facade 侧 archetype 不刷新 StageQueries latent、`EntityAccess` 读/写枚举
>   残留、patch 写集声明不实、牙注释不精确）；P6b F-1/F-2（trace 非交付 head 产出、
>   `merchant_goods_count` 第二份实现）；A2 F-1/F-2/F-3（`whitelist.md` 旧符号、设计件 §2.1
>   悬空引用、`try_step_impl` 可见性待收口卡确认）；P7 F1/F2 已于 `83f94198b` 修正
>   （refresh_views 独立牙口径见上节「独立牙（review f6f410d3 F1 更正）」、历史段落已加
>   「历史快照」标注）；P7 F3（`tick.rs` 写集外 1 行 doc 注释）已由 Leader 在 P7
>   merge_result 的 pending 中显式接受。
> - **S5 未做**：`crates/world` 删除**尚未执行**，等 Owner 授权原文后再开工（写集越界项见下节
>   「S5 的写集越界提醒」）。

> 段序牙 `tick_stage_registrations_are_wired_in_order` 已含五段（`SimBuff` / `SimMonsterAi` /
> `SimNpc` / `SimMerchant` 在各自 `*_enabled` 门内、开门后进 trace），并已补 `TickStage::Command`
> （P7）。

> **尚未做（历史快照：以 P6b2 交付 head 为准；单位 = 20 阶段。P7 已补 #1 `Command`，当前 20/20）**：P5–P7（余 **1** 段——#1 Command）、
> `SlotTable` 的 `QueryState` 缓存优化（按需）、`TickOrder`/`SlotOrder` 清理（D3：登记进 S5）、
> `crates/world` 删除（S5，等 Owner 授权）。段号清单与写集见设计 §2.1/§4。

> **段数口径（历史批次 P5-A3 交付 head；单位 = 20 阶段）**：结构段数不变 **19/20**（`#1 Command` 仍未切系统；P7 已补，当前 20/20）。
> Command 九族 handler port **已齐**：attack（P5-A1）+ walk/enter/leave/rush/push（P5-A2）+
> spawn/butch/butch_effect（P5-A3）；由 **P7 收口卡**一次性把 Command FIFO 切成
> `TickStage::Command` 系统（入队序 = 处理序仍为硬契约）。


> **模块级收口登记（评审 P2-2）**：`crates/world` 的 28 个模块逐一有归宿——
> `entity/tick/存储`=S1/S2；`DupState`+tick 段链=S3a；`map/aoi/space_move/session`=S3b；
> `combat/mongen/slave/death_drop/stamina(宿主)/buff/ctor_fold/run_gap`=S4a；
> `party/magic/magic_effect/action/msgqueue/special_monster`=S4b；`monai/merchant/npc`=S4c；
> `castle/castle_tax/guild`=S4d；`lib.rs`（crate 根再导出）、`bevy_bridge.rs`、`bin/tick_bench.rs`
> 由 S5 随 crate 删除/迁往 `world-bevy`（不是功能缺口）。S4a 的 `stamina.rs` 路径是
> `bins/game-svr/src/stamina.rs`（`crates/world/src` 无此文件）。

> **S5 的写集越界提醒**：本卡 issue 声明的 write_set 是
> `crates/world/**`、`crates/world-bevy/**`、`bins/game-svr/src/lib.rs`、`tests/parity/**`；
> S5 还必须改 `mir2-rs/Cargo.toml`（删 workspace 成员）、`bins/game-svr/Cargo.toml`、
> `tests/parity/Cargo.toml`、`crates/world-bevy/Cargo.toml`（删 dev-dependency），并搬迁
> `crates/world/tests/**` 与 `crates/world/src/bin/tick_bench.rs`。**这些不在当前 write_set 内**，
> S5 开工前必须由 Leader 扩写集（否则违反 §12.4 写集纪律）。

> 判据里「golden」= `tests/parity/world/golden/{basic,session,combat}.txt` 逐行 diff = 0；
> 「RNG trace」= `crates/world/tests/hit_dice_rng_trace.rs`、`magic_draws_rng_trace.rs`、
> `tests/parity/tests/rng_parity.rs`、`rng_replay_parity.rs`、`player_ctor_rng_trace.rs`；
> 「DB 面」= 真机窗口内 `bins/game-svr` 存档/入库与 C# 参照对比（测试栈与生产库隔离，
> 以实例重启为边界取快照）。

### 6.4 推荐的第一片（S3a 试点）：`DupState`

选择理由：

1. **最小**：3 个字段；逻辑消费点有**两个**——`World::check_dup_obj` 与宿主
   `bins/game-svr/src/lib.rs::apply_get_start_point_after_tick`（每 tick 读 `check_dup_obj_tick`
   决定 `GetStartPoint` 覆盖，见 C13/P2-1）。写点：`EntityStore::insert`（ctor 缺省）/
   `World::add_entity` / `SessionRegistry::enter_map_at`。
2. **可独立验证**：已有 `crates/world/tests/check_dup_obj_vectors.rs` 专测「3s/10s/20s 门
   与首次观测标记」。
3. **无存档面**：纯内存字段，不触碰 DB/存档，回滚零数据风险。
4. **RNG 有门**：`run_gap::dup_push_dir` 只在门通过时抽数；迁移后调用位置不变 ⇒
   账本应逐项不变（这正好验证「系统化不改变 RNG 消费者次序」）。
5. **能验证 S3a 前置**：它同时逼出 `EcsStore` 的多组件访问模式（`get_component::<DupState>` /
   `insert_component`），是后续所有片的模板。

S3a 步骤（建议提交 2–3 笔）：

1. `EcsStore` 增加多组件读写 API + 单测（不改 `EntityStore` 对外 API）。
2. `DupState` 成为真值：`Entity` 移除 3 字段；`check_dup_obj` 改为经组件读写；
   `EntityStore::insert` 插 `DupState::default`，`add_entity`/`enter_map_at` 经
   `dup_state_mut` 按 ctor 时刻重盖；宿主读点改为 `entities.dup_state`。
3. 片边界等价：`check_dup_obj_vectors`（3s/10s/20s 门、首次观测、RNG 抽数）+
   `verify_and_dup_ticks_base_is_playobject_ctor_not_map_entry` + 三份 golden + RNG trace；
   记录 P99 参数（不压测）。旧适配器已无字段可比，删除并用上述行为判据取代。

回滚点：每个提交独立可回退；S3a 不涉及持久化，回退即恢复字段。

### 6.5 与卡面 acceptance 的对齐（一处待 Leader 裁决）

卡 `openmir2-world-ecs-migration` 的 acceptance 原文要求「**P1 实体组件拆分第一片：至少
Position/Transform、Vitals、Appearance、Flags 从大 Entity 拆出**」。按 `de11cdd4` 的退役路线，
这四项分属不同批，不能强行压成一片而不改风险：

- `Transform`：必须与 `MapBinding` + `MapGrid` 格子登记 + AOI **原子**完成（S3b）。
  单独搬字段会出现「组件已改、格子未改」的中间态；`x`/`y`/`map_id` 合计约 280 处引用。
- `Vitals`：S4a（与 `AbilitySnapshot`/`Progression` 同片）。
- `Flags`：S4b（与 `LifeCycle` 同片，`super_man` 的回满段定序相关）。
- `Appearance`：S4b；其中 `race` 是行为轴（约 96 处引用），不宜早于 AOI/战斗切片。

**建议**（供 Leader 裁决）：

1. S3a 先做 `DupState` 试点，验证 `EcsStore` 多组件访问与片边界等价工具；
2. S3b 满足卡面的 `Transform` 部分（连同 AOI，原子切片）；
3. S4a/S4b 满足 `Vitals`/`Flags`/`Appearance`；
4. 若 Leader 要求卡面四项必须在**同一片**完成，则该片只能 = S3b+S4a+S4b 合并，
   写集覆盖 map/aoi + combat + 玩家状态，风险显著更高；本文件不替 Leader 做这个合并决定。

---

### 6.6 验收命令（每片）

```bash
# 五门（待合并分支上）
cd mir2-rs && cargo fmt --all -- --check
cd mir2-rs && cargo clippy --workspace --all-targets -- -D warnings
cd mir2-rs && cargo test --workspace --no-fail-fast
cd mir2-rs && cargo run -p msgcodegen -- --check
python -I -B tools/hygiene/docs_anchor_gate.py --prose --base <合并目标 ref>

# golden / parity（Rust 侧；金标准已入库，不需要重跑 C#）
cd mir2-rs && cargo test -p mir2-parity-tests --test world_aoi_parity
cd mir2-rs && cargo test -p mir2-parity-tests --test world_session_parity
cd mir2-rs && cargo test -p mir2-parity-tests --test world_combat_parity

# RNG 账本（进程级开关，必须独占测试二进制）
cd mir2-rs && cargo test -p mir2-world --test hit_dice_rng_trace -- --nocapture
cd mir2-rs && cargo test -p mir2-world --test magic_draws_rng_trace -- --nocapture
cd mir2-rs && cargo test -p mir2-parity-tests --test rng_parity --test rng_replay_parity

# P99 参数（当前不压测；每片记录一次三档，口径同 S2）
cd mir2-rs && cargo run -p mir2-world --release --bin tick_bench -- 500 2000 1000 2000 2000 1000
```

S2 的相对门禁参数（沿用）：三档 500/1000/2000 实体，**P50 ≤ 10%、P99 中位数 ≤ 30%**；
绝对值 P99 只作报告值（200ms tick 预算内）。当前**不压测**，但每片必须记录参数与趋势。

---

## 7. 风险与处置

| # | 风险 | 表现 | 处置 / 守卫 |
| --- | --- | --- | --- |
| R1 | **`Query` 迭代序** | 组件拆分改变 archetype/table 布局，`Query` 迭代序随之变化；若用它定序，AOI/RNG 立刻漂 | 系统一律按 `SlotOrder`/`TickOrder` 定序；`Query` 只按显式句柄取组件；`ecs_migration` 与 `tick_skeleton` 守卫保持 |
| R2 | **槽位复用与组件原子性** | `free` LIFO 复用槽时，若只插部分组件，会出现「半实体」；`iter_mut` 的 `Query` 只取有 `T` 的实体，缺主组件的实体会被静默跳过 | 插入/移除必须**整 bundle**；`EcsStore::insert/remove` 扩展为 bundle 语义；加单测：复用槽后组件集合完整 |
| R3 | **151 字段引用面** | `x` 101、`race` 96、`ai` 173 处引用；一次性拆会不可审查 | 按 §3.3 波次；每片写集只含该组字段的引用；热点最后 |
| R4 | **快照/存档字段** | HP/MP/exp/level/use_items/gold 等经宿主会话 `wabil`/物品同步进出存档；组件化后同步函数若漏字段 ⇒ DB 面差异 | 存档面**永不进 ECS**；`bins/game-svr` 的 `apply_ability_to_entity`/`sync_use_items_*`/`build_save_record` 是唯一入口；每片跑真机 DB 对拍（窗口） |
| R5 | **borrow checker** | 拆组件后原「`&mut Entity` + `&mut World` 同时借」的模式不再自然；系统参数一多会冲突 | 每系统只取自己需要的组件；跨实体访问用 `Commands`/显式 id 二阶段；facade 保留 `std::mem::take` scratch 模式 |
| R6 | **双写/真值** | 过渡期 facade 字段与组件各一份，读写不一致 ⇒ 难查的漂移 | 单写者接管（路径 A）；若必须影子，`cfg(debug_assertions)` 两侧相等 + 单一 tick 边界同步 + 明确删除条件 |
| R7 | **持久化/重建** | 组件不在 `Entity` 里，登录/重生/切图时若漏插组件 ⇒ 实体缺状态 | 生成/登录/切图路径统一走一个 bundle 构造器；`mongen`/`merchant`/`npc`/`session` 各自的插入点加「组件集合完整」断言 |
| R8 | **RNG 消费者次序** | 新系统插入/搬段改变抽数次序，账本逐击漂 | §5.2 合同；每片跑 RNG trace 与 golden；系统阶段位置显式登记 |
| R9 | **TickStage 契约变更** | 扩展枚举会改 `STAGE_ORDER`/守卫；改错则歧义检测失效或顺序静默变化 | S3a 单独评审；`tick_skeleton` 阶段链/歧义/方法白名单同步更新；禁止 `.before()`/`.after()`/`.chain()` 做业务排序 |
| R10 | **P99 劣化** | 多组件 archetype 迁移、`get_component` 走查表可能抬热路径 | 每片记录 `tick_bench` 三档；必要时像 S2 一样缓存 `QueryState`；不达标按 S2 口径回退 |
| R11 | **泛型载荷的落点** | P0 用 `AiState<A>` 等泛型避免环依赖；S3 若一直不收敛，载荷类型会长期漂在两处 | 每个泛型组件在 S3 计划里写明「类型搬去哪里」；最迟 S4c 收口为具体类型（S5 删除 world 前必须完成） |
| R12 | **守卫扫描域** | `components.rs` 会被 `tick_skeleton` 全 crate 扫描（禁配置对象 token/包含指令）；`no_parallel_guard` 扫 `[dependencies]` 白名单 | 组件文件不出现 `IntoScheduleConfigs`/`ScheduleConfigs`/`IntoSystemConfigs`/`ambiguous_with`/`ignore_ambiguity`/`include!`/`#[path`/`OUT_DIR`；`mir2-world` 只放 `[dev-dependencies]` |
| R13 | **P0 适配器的覆盖边界** | round-trip 用「全字段赋非缺省值 + 全量 `Debug` 比较」；若 `Entity` 以后新增字段而没进组件/没进 `distinctive_entity`，用例不会自动报警 | 在 `components.rs` 用例注释与本文 §3.3 登记；S3 起由「字段搬出 + 编译错误」强制覆盖，不再依赖该用例 |
| R14 | **两 crate 长期并存（偏离 `de11cdd4`）** | 迁移若只加系统不删 `crates/world`，会形成两份 API/两份真值，退役永远不到 | 每批以「world 可删」为准入：S3/S4 每片把模块与测试的归宿写清；S5 设硬判据（§6.3/§8）。不允许新增 `world -> world-bevy` 之外的耦合 |
| R15 | **S5 写集越界 / 守卫随 crate 消失** | 删 workspace 成员要改 `mir2-rs/Cargo.toml`（不在卡面 write_set）；`crates/world/tests/no_parallel.rs` 若随 crate 删除，并行守卫会静默消失 | S5 前由 Leader 扩写集；先把 `no_parallel` 守卫移植到 `world-bevy/tests` 并验证“注入并行 ⇒ 红”，再删 `crates/world`；删除后跑 `cargo metadata` + `rg mir2_world` 断言 |

---

## 8. P0 交付物与判据

| 项 | 内容 |
| --- | --- |
| 文档 | 本文件（组件图 / 资源图 / tick 系统图 / 切片 / 风险） |
| 组件骨架 | `crates/world-bevy/src/components.rs`：25 组件、151 字段、8 个泛型载荷、`#[cfg(test)]` 适配器 |
| 导出 | `crates/world-bevy/src/lib.rs` 导出全部组件与槽位常量 |
| 依赖 | `crates/world-bevy/Cargo.toml` 仅新增 `[dev-dependencies] mir2-world`（测试/迁移工具用） |
| 测试 | `split_and_apply_round_trip_all_151_fields`、`debug_snapshot_detects_single_field_change`、`dup_state_adapter_carries_values_not_defaults` |
| 门禁 | fmt rc=0；clippy rc=0；test **3795 passed / 0 failed / 69 ignored** rc=0（基线 3792 + 本卡 3 个新用例）；msgcodegen rc=0；docs prose anchor GREEN（检查 0） |
| 写集 | 本文件 + `world-bevy` 的三个文件（`components.rs` / `lib.rs` / `Cargo.toml`）；`Cargo.lock` 因新增 dev-dependency 自动增加 1 行依赖边（生成物，非手改）；**未动 `crates/world`** |
| 不做 | 压测、并行 executor、冻结客户端/C#/协议、`World`/`EntityStore` API、生产路径 |
| 退役判据（S5） | `crates/world` 与其 workspace 成员删除；`tests/parity`/`tick_bench`/`bins/game-svr` 全部指向 `world-bevy`；`no_parallel` 守卫已移植且绿；`rg -n "mir2_world|mir2-world" mir2-rs/crates/world-bevy mir2-rs/bins mir2-rs/tests/parity` 无残留；golden/parity/RNG/DB 面全绿 |

**P0 的「完成」不等于迁移开始**：S3a 的前置是 `EcsStore` 多组件访问（§6.2）与 TickStage 段链契约变更（§5.3）。两者都应在 S3a 卡里显式列出，而不是在 P0 里偷跑。

> **S3a 状态注记**：上面这张表是 **P0 当时的交付快照**。S3a 已把 `DupState` 三字段搬出
> `Entity` 并把 TickStage 展开为 20 段：round-trip 用例更名为
> `split_and_apply_round_trip_all_remaining_fields`，`dup_state_adapter_carries_values_not_defaults`
> 由 `dup_state_component_default_matches_entity_ctor_defaults` + `EcsStore` 可选组件用例替代。
> 门禁计数以 S3a 卡面报告为准。

---

## 9. MOVEFAIL 日志的 `reason` 字段（卡 `openmir2-movefail-log-reason`，L 级）

移动被拒的日志此前把「被挡 / 越界 / 地形不可走」混成一句，客户端 lane 无法判定主因。本节登记
**纯日志分类**：移动判定结果不变，只把原因带出来。

- 世界侧：`crates/world/src/world.rs` 新增 `StepBlock { Actor, Terrain, Bounds, Other }`；
  `cell_free_blocked` 是**唯一**分类点（`try_step` / `try_step_now` 保留 bool 薄封装，返回真值与
  改动前逐例相同），`StepOutcome` 增 `blocked: Option<StepBlock>`。
- **判序（R26-1）**：`try_step_blocked` 的 `cell_match` 假在 `move_object` 之前返回（base 同），
  其余一律交给 `move_object`，**分类在它返回 false 之后**做。原因：oracle `MoveToMovingObject`
  对「界内但 `CellValid` 假」的目标格会**先删源格、后判 `cellSuccess`**；提前短路会让撞墙后的
  源格登记从 0 变 1（审查者探针 base=0/head=1）。回归牙 `walk_into_wall_keeps_oracle_delete_then_fail_side_effect`
  钉住该侧效应；该路径只有 `Command::Walk`/`Command::Rush` 直调可达（生产无调用方）。
- 分类口径：`Bounds` = `cell_match` 假；`Terrain` = `cell.valid()` 假 / `GetCellInfo` 的
  `cellSuccess` 假（含非玩家踩 `MapRoute` 落点阻挡与 `EnterAnotherMap` 目的地不可进）；
  `Actor` = 目标格有 `!Ghost && !Death && !FixedHideMode && !ObMode` 的 actor；
  `Other` = 退化输入（`steps <= 0` / `(0,0)`）或 actor/地图缺失。
- 宿主：`bins/game-svr/src/lib.rs` 的 `movefail_reason` 把 `blocked` 映射为日志字面量
  `actor` / `terrain` / `bounds`（`None` ⇒ `other`）；`movefail_blocked_log` 产出**完整日志行**
  （`glog!` 直接打印它，抽出即为让接缝可判）。两条日志：
  「`… 格被挡/越界 ⇒ 不动（已回 SM_MOVEFAIL(28)）reason={actor|terrain|bounds|other}`」；
  「`… 格后 (x,y) != 目标 (x,y) ⇒ … SM_MOVEFAIL(28) reason=other`」（动了但没到请求格）。
- 牙（8 条）：`movefail_reason_*` 五条构造用例（actor / terrain / bounds / 多格第一处失败格 /
  死人负例）+ 成功移动 `blocked = None` + **日志行接缝** `movefail_log_line_carries_reason_literal`
  （断言 `movefail_blocked_log` 文本含 `reason=actor`/`reason=terrain`，R26-3）+ **撞墙侧效应**
  `walk_into_wall_keeps_oracle_delete_then_fail_side_effect`（R26-1）。变异复验（分类换位、
  字面量改错、删 actor 判定、去掉存活过滤、**删日志占位/日志参数改常量**、**恢复提前短路**）
  逐项必红（8/8）。
- 行为等价：成功/失败集合与 base 逐例相同；golden / parity 零 diff。
