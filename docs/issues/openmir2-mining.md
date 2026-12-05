# openmir2-mining — 挖矿整条链（G3 §2 #1）：世界侧矿脉事件 + `PileStones`/`MakeMine`

> 状态：**车道进行中**（2026-12-05，车道 S5；`card/mining`）。
> 阶段 0 已交总监 `opc-fb` 并经总监裁定（A 意图读 / B1 最小事件存储 / C 不做 `MakeMine2` /
> D 配置键 / E 启动建矿次序）；**宿主攻击支（`handle_hit_cmd` 的挖矿分支）按总监通知暂不接**——
> 它落在 `card/attack-battle-state` 也会改的函数里，等对齐通知。本卡的 `pile_stones()` /
> `make_mine()` 是可供该支直接调用的纯逻辑，当前**生产不可达**（除世界侧矿脉表本身已建）。
> 工作区 `.worktrees/mining`，分支 `card/mining`，基点 `fd476919f`；交付前 rebase 到最新
> `walgit/master`（总监 23:31 通知时为 `90f62ca00`）。
> 提交：世界侧 `a5b7cd545`；宿主配置/接线 `5529f97ee`。

## 1. 任务与事实来源

- 工作令：`E:/OPC/docs/handoffs/server-g13-impl-order-20261205.md` 车道 S5 节；
  缺口表 `server-gameplay-gaps-items-npc-20261205.md` G3 §2 #1。
- 玩家可见缺口：鹤嘴锄在比奇卫家店有卖，废矿入口 D401 从比奇省 (664,212) 直进；
  Rust 上对矿壁重击只是普通重击，**永远不出矿**。

### 1.1 oracle 调用链（行号以 master `fd476919f` 的 `src/` 为准）

| 环节 | 锚点 | 要点 |
| --- | --- | --- |
| 攻击入口 | `src/M2Server/Player/PlayObject.Attack.cs:823` `ClientHitXY`；挖矿支 `:887-903` | `CM_HEAVYHIT` + 武器 `Dura>0` + `GetFrontPosition` 格 `!Envir.CanWalk(front,false)` + 武器 `StdItem.Shape==19` ⇒ `PileStones(nX,nY)`；命中发 `SendSocket("=DIG")`；随后 `HealthTick-=30; SpellTick-=50; PerHealth-=2; PerSpell-=2; return true`（**不进普通攻击**；字面臂也扣这四项，总监口述「不出矿、不扣体力」只适用于「不出矿」部分，卡面以此为准） |
| 出矿判定 | `src/M2Server/Player/PlayObject.Base.cs:1537-1586` `PileStones` | 见 §2 RNG 轨迹 |
| 矿石生成 | 同文件 `:2441-2527` `MakeMine`、`:2428-2436` `MakeMineRandomDrua` | 见 §2 |
| 事件对象 | `src/Modules/SystemModule/MagicEvent/Events/StoneMineEvent.cs:16-55` | ctor `:39` `MineCount=Random(200)+1`、`:42` `_addStoneCount=Random(80)+1`；`AddStoneMine` = 10 分钟回充 |
| 脚下矿石堆 | `src/M2Server/Event/Events/PileStones.cs` | `Visible=true`、`EventParam=1`、上限 5；寿命 5 分钟 |
| 启动建矿 | `src/GameSrv/Maps/Maps.cs:426-448` `MakeStoneMines` | 逐格（`x` 外 `y` 内）判放置谓词、每格两抽 |
| `MINE` 旗标 | `src/GameSrv/Maps/Maps.cs:289-292`；`src/GameSrv/Maps/MapManager.cs:110-113` | `MINE`→`Flag.Mine`、`MINE2`→`Flag.BoMine2` |
| 配置键 | `src/Modules/SystemModule/Conf/ServerConf.cs:444-461`（读）、`src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1653-1668`（缺省）、`:1306-1310`（矿名缺省） | 见 §3 |
| 部署件 | `E:/MirServer/M2GameSvr/Server.conf:683-698`（数值）/`:83-87`（矿名）；`Envir/MapInfo.txt:636` `[D401 废矿入口] MINE CHECKQUEST(Q001)` | `MakeMineHitRate=2`、`MakeMineRate=6`、矿名 `金矿/银矿/铁矿/铜矿/黑铁矿石` |

### 1.2 关键缺陷：**oracle 字面挖矿是死的**

- `Envirnoment.GetCellInfo`（`src/M2Server/Maps/Envirnoment.cs:322-337`）只在
  **界内 && `Valid`** 时返回 `success=true`；而 `AddToMapMineEvent`（`:806-843`）的放置条件是
  `cellSuccess && !cellInfo.Valid` ⇒ **恒假**。
- 叠加第二层缺陷：`MapEvent.Id` 恒 0（`src/Modules/SystemModule/MagicEvent/MapEvent.cs:12` 只读、`:59` 赋值被注释掉）
  + `CellObjectMgr` 是全服 `ConcurrentDictionary`（`src/M2Server/CellObjectMgr.cs`）⇒
  `Envir.GetEvent(x,y)`（`src/M2Server/Maps/Envirnoment.cs:1344-1360`）即使有事件也只能拿到同一个全局对象。
- 结论：**字面 oracle 启动建 0 个矿、任何重击都不出矿**。总监据此把 oracle 臂定义为
  「字面死矿」，不要求模拟「放置成功 + 槽 0」。`MapEvent.Id` 的一般性缺陷**不在本卡修**（另卡）。

## 2. 两臂与判决口径（总监裁定 A）

### 2.1 缺省 = 意图读（`MapEventSlotMode::Intent`）

- 按格独立矿事件（**不复刻**槽 0 折叠）；放置谓词照 `AddToMapMineEvent` 的意图：
  **格 `!Valid`（`CellValid`：越界 = true）** 且 3×3 邻域存在 `Valid` 格（至少一个可站邻格）。
  扫描序 `x` 外层、`y` 内层（`src/GameSrv/Maps/Maps.cs:439-443`）；每放一格抽
  `Random(200)+1`（`MineCount`）→ `Random(80)+1`（`AddStoneCount`）。
- **假设基线（意图臂，不是 oracle 实测）**：D401（`E:/MirServer/M2GameSvr/Map/D401.map`，
  200×200，480052 字节）在该谓词下 **3516 个可放格 / 7032 抽**（Python 逐格模拟，2026-12-05）。
- 次摆 RNG 轨迹（`PileStones` + `MakeMine`，**次数与次序是判据**）：
  `MineCount--` → R1=`Random(MakeMineHitRate)`
  →（R1=0 时）脚下矿事件判重/`EventParam` 1→5
  → R2=`Random(MakeMineRate)`
  →（R2=0 且地图 `MINE`）`MakeMine`：R3=`Random(StoneTypeRate)` → R4=`Random(StoneGeneralDuraRate)+StoneMinDura`
  → R5=`Random(StoneAddDuraRate)`（=0 时再 R6=`Random(StoneAddDuraMax)`）
  → 成功支末 `Random(15)+5` 武器掉持久（`DoDamageWeapon`）。
  未命中支若 `now - AddStoneMineTick > 600000` ⇒ `MineCount = AddStoneCount`（**不抽数**）。
- 「R1 命中但脚下已有 pile」按裁定做成 **`EventParam 1→5` 递增**用例，不走 oracle 的
  异常路径。`MakeMine` 前有背包门（`ItemList.Count >= MaxBagItem(46)` ⇒ 直接 return，
  **不抽 R3–R6**）；矿名找不到（`CopyToUserItemFromName` 失败）⇒ 不发矿、**不抽 R4–R6**。

### 2.2 oracle 臂 = 字面死矿（`MIR2_MAP_EVENT_SLOT=oracle`）

- 不建任何矿事件、启动零抽；重击照走 `Shape==19` 判定但 `GetEvent` 找不到矿 ⇒ 不出矿
  （`=DIG` 不发的分支、体力四项照扣——本卡宿主支接入时按 `PlayEvent` 实际返回路径实现）。
- 开关语义（纯函数 `MapEventSlotMode::from_env_value`）：**恰等于** `oracle` ⇒ 字面臂；
  未设 / 空串 / 其它值 ⇒ 意图臂（大小写敏感、不 trim）。进程启动读一次，逻辑层不读 env。

### 2.3 玩家可见差异（登记）

| 场景 | 意图臂（缺省） | oracle 臂 |
| --- | --- | --- |
| D401 启动 | 3516 个矿格有 `MineCount`（1–200 击耗尽） | 0 个矿格 |
| 对矿壁重击 | 命中后出 `金/银/铁/铜/黑铁矿石`（持久 3000–16000） | 永不出矿 |
| 10 分钟回充 | 有（耗尽后 `MineCount=AddStoneCount`） | 无矿可回充 |
| 脚下矿石堆 | 5 分钟、`EventParam` 至多 5、不可见 | 无 |
| 体力/攻击间隔 | 接入宿主支后按 oracle 扣 | 同左（字面臂也扣四项，见 §1.1） |

## 3. 配置键（裁定 D）

- **15 个数值键**（oracle `src/Modules/SystemModule/Conf/ServerConf.cs:444-459` 的 `ReadWriteInteger`；总监口述「12」为约数，
  实际 `MakeMine` 依赖 15 个）：
  `MakeMineHitRate` / `MakeMineRate` / `StoneTypeRate` / `GoldStoneMin` / `GoldStoneMax` /
  `SilverStoneMin` / `SilverStoneMax` / `SteelStoneMin` / `SteelStoneMax` /
  `BlackStoneMin` / `BlackStoneMax` / `StoneMinDura` / `StoneGeneralDuraRate` /
  `StoneAddDuraRate` / `StoneAddDuraMax`。
  缺省照 `src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1653-1668`：`4 / 12 / 120 / 1,2 / 3,20 / 21,45 / 46,56 /
  3000 / 13000 / 20 / 10000`；部署件（`Server.conf:683-698`）HitRate=2、MineRate=6，其余同。
- **5 个矿名**（`[Names]`，`src/Modules/SystemModule/Conf/ServerConf.cs:87-91`）：`GoldStone`/`SilverStone`/`SteelStone`/
  `CopperStone`/`BlackStone`；缺省 `金矿/银矿/铁矿/铜矿/黑铁矿`（`src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1306-1310`），
  部署 `BlackStone=黑铁矿石`。`BlackStone` 与武器升级材料**同一字段**（oracle 同）。
- 空值 == 缺键（`ConfigFile.ReadInteger` `:125-140`、`ReadString` `:237-241`）⇒ 回落缺省，
  不按 0 / 空名收。**oracle 读 `StoneTypeRateMin`（`:447`）但 `MakeMine`/`MakeMine2` 均不引用
  ⇒ 不建模**（登记）。
- 无模板/示例文件需要同步（`Server.conf` 是部署件，不在仓内）。

## 4. 实现（写集）

| 文件 | 改动 |
| --- | --- |
| `mir2-rs/crates/world-bevy/src/stone_mine.rs`（新） | `StoneMineEvent` / `PileStoneEvent` / `StoneMineConfig` / `MapEventSlotMode` / `StoneDrop` / `MineSwingOutcome`；`front_position`（`GetFrontPosition` 边界夹取）、`stone_name_for_draw`（金→银→铁→黑→铜）、`pile_stone_expired`；`World` 上 `set_map_mine` / `set_mine_config` / `set_map_event_slot_mode` / `create_stone_mines` / `stone_mine_at` / `pile_stone_at` / `pile_stones(actor_id, bag_full)`（纯逻辑，宿主支未接）/ 私有 `make_mine` |
| `world-bevy/src/map.rs` | `MapGrid` 加 `mine`/`mine2` 旗标与 `set_mine`/`is_mine`/`is_mine2` |
| `world-bevy/src/world.rs` | `SimState` 加 `stone_mines` / `pile_stones` / `mine_cfg` / `map_event_slot_oracle`；`SimMapEvents` 阶段加 5 分钟 `pile_stones` 过期（严格 `>`，与 `PileStones.Run` 同口径） |
| `world-bevy/src/lib.rs` | `pub mod stone_mine;` 与再导出 |
| `bins/game-svr/src/config.rs` | `GateConfig::mining: StoneMineConfig`；15 数值键（独立 `[Setup]` 前置 match，理由同 `ScriptGotoCountLimit`）+ `[Names]` 5 键（带 `!v.is_empty()` 守卫，clippy `collapsible_match` 口径）；两档用例 |
| `bins/game-svr/src/lib.rs` | `EnterConfig::mining`；启动旗标循环与 `sync_map_flags_into_world` 加 `set_map_mine`；`sim_loop` 在格子属性→传送点→门之后：`set_mine_config` → 槽模式（读一次 `MIR2_MAP_EVENT_SLOT`）→ `create_stone_mines()`，一行 INF（`mines=… slot_mode=…`）；区 k 的 `load_zone_map_data` 同函数同次序（`new_zone_state` 传 `enter_cfg.mining`），启动日志加 `mines=` |
| `bins/game-svr/src/smframe.rs` | 订正「本仓世界侧尚未建模 `PileStones`（登记为不可达）」的过时注释 |

**次序硬约束**：建矿读格子 `Valid` ⇒ 必须在 `mapwire::apply_map_cells_owned` 之后（与 oracle
`LoadMapData` → `LoadMapInfo` 尾段 `MakeStoneMines` 同序）；`MINE2` 旗标只解析不消费
（部署无 MINE2 地图，裁定 C）。

## 5. 用例与牙（world-bevy `stone_mine::tests`，14 条全绿）

| 用例 | 钉住 | 牙（改坏实现 ⇒ 该用例红） |
| --- | --- | --- |
| `placement_predicate_scan_order_and_two_draws_per_placed_cell` | 谓词 + `x` 外 `y` 内 + 每格两抽（次序） | 谓词取反/次序换 `/` 少一棵邻格判定 |
| `oracle_arm_creates_no_mines_and_draws_nothing` | oracle 臂 0 矿 0 抽 | 删字面臂早退 |
| `r1_miss_decrements_count_and_consumes_one_draw` | `MineCount--` + 1 抽 | 去掉 `MineCount--` / 多抽 |
| `r1_hit_r2_miss_creates_pile_and_consumes_three_draws` | R1→R2 次序 + 3 抽 | 次序对调 / 少抽 |
| `repeated_hits_increment_event_param_up_to_five` | `EventParam` 1→5 递增与封顶 | 不递增 / 不封顶 |
| `make_mine_draws_name_and_dura_in_order` | R3 名→R4 持久→R5（→R6）重放 | 次序对调 / 常量替身 |
| `bag_full_skips_make_mine_draws` | 背包门在 R3 前 | 把门挪到 R4 后 |
| `name_miss_skips_dura_draws` | 名缺失 ⇒ 不抽持久 | 先抽持久再查名 |
| `depleted_mine_recharges_after_ten_minutes_without_draws` | 10 分钟回充且不抽数 | 回充分支抽数 / 阈值取 `>=` |
| `stone_bands_follow_oracle_ranges` | 名区间边界（1,2/3,20/21,45/46,56/其余→铜） | 区间改端点 |
| `front_position_matches_engine_border_clamp` | `GetFrontPosition` 边界夹取 | 不夹取 |
| `walkable_front_takes_no_mining_branch` | 面前格可走 ⇒ 不进分支 | 删 `!CanWalk` 门 |
| `slot_mode_env_value_mapping` | `oracle` 恰等 / 其余=意图 | 宽松大小写/trim |
| `pile_expiry_is_strictly_greater_than_five_minutes` | 5 分钟严格 `>` | 改 `>=` |

- 宿主配置侧：`config::mining_config_tests::{mining_keys_read_deployed_values,
  mining_keys_default_when_missing_or_empty}` —— 部署值覆盖缺省、缺键/空值回落
  `StoneMineConfig::default()`（含空矿名不得成 `Some("")`，该用例曾先红后绿）。
- 区 k 回归：`new_zone_state`（3 条）与 `zone_k_*`（33 条）全绿（签名加参数后的既有判据）；
  `config::` 38 条全绿。

## 6. 未验证 / 未做（如实登记）

**交件口径（显式）**：宿主攻击支未接 ⇒ 挖矿在世界侧**生产不可达**；本卡当前判据只到
**构造级 / 世界级**（`stone_mine::tests` 14 条 + 宿主 config/区 k 回归），**没有**进程级或
真机对拍判据。

**判级（总监 opc-fb 2026-12-05 裁定）**：本笔（世界侧，`b25703f36`）**L 级**——虽含 RNG 抽数轨迹
（R 级要素），但生产不可达、无进程级判据；**宿主攻击支接入、真机可跑时那张卡升 R 并补窗口证据**。

1. **宿主攻击支未接**（总监令）：`handle_hit_cmd` 的挖矿分支、`=DIG`、体力/攻击间隔、
   `SM_HEAVYHIT` 尾 `"1"` 仍不生效 ⇒ 世界侧逻辑当前在生产**不可达**（矿表已建）。
   接入时注意：oracle `GetFrontPosition()` 读的是**命令前朝向**，而 Rust `handle_hit_cmd`
   会先更新 `e.ai.dir` ⇒ 必须在同步帧朝向**之前**调 `pile_stones`。
2. 真机/对拍窗口证据未跑（R 级窗口项在攻击支接入后才有对象）。D401 的 3516/7032 是
   **意图臂假设基线**（Python 模拟），不是 oracle 实测（oracle 字面恒 0）。
3. 区 k 切片路径未起 `MIR2_ZONES` 实测；只验证了构造链与既有单测（矿旗标/建矿在
   `load_zone_map_data` 内与区 0 同函数）。区 k 其它 Flag 仍只由区 0 镜像（未改）。
4. 未做 oracle `SetMapMode` 侧的 `MINE` 旗标动态变更（部署无此路径）；`sync_map_flags_into_world`
   收进了同一 setter，属于一致性镜像。
5. `MakeMine2` 不实现（裁定 C：部署无 `MINE2` 图；登记为不可达）。
6. `MapEvent.Id` 恒 0 的一般性缺陷不在本卡（另卡）；本卡以「按格独立事件」绕开，oracle 臂
   按「字面死矿」复现，不复刻槽 0 折叠。

## 7. 收尾清单（Cleanup DoD 预填）

- worktree：`.worktrees/mining`（保留，等合并）；分支 `card/mining`（合并后删）。
- 进程：未起任何服务/对拍进程；未起现网栈。
- 临时物：私有 target `E:/UserTemp/s5-mining-target`（本车道专用，保留到 follow-up 完成）；
  编辑脚本 `E:/UserTemp/s5_edit_lib.py`（非仓库文件，留待清理授权）。
- 删除：本卡未删除任何文件/分支。
