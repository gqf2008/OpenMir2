# oracle 缺陷复刻 A01/A02：丢弃物品 / 丢金币恒失败 —— 默认修 + `literal` 单开关

> **卡**：`openmir2-oracle-defect-drop`（作者 `openmir2-b9a`；总监 `opc-fb`）
> **分支**：`card/oracle-defect-drop`（worktree `.worktrees/oracle-defect-drop`）
> **基点**：`walgit/master` = `ffe340633`（交付前 rebase 到总监当时的最新 master）
> **依据**：`E:/OPC/docs/handoffs/oracle-broken-features-20261205.md` 主表 **A01 / A02**；
> 工作令 `E:/OPC/docs/handoffs/oracle-defect-drop-order-20261205.md`。
> **状态**：实现完成待审（判据与红绿证据见 §5；白名单订正见 §6）。

## 0. 一句话

oracle 全仓没有任何 `MapItem.ItemId = …` 赋值点（`src/Modules/SystemModule/Data/MapItem.cs:41`
的 `// this.ItemId = M2Share.ActorMgr.GetNextIdentity();` 是**注释**），而
`Envirnoment.AddItemToMap` 首行 `if (mapItem.ItemId == 0) return false;`（`src/M2Server/Maps/Envirnoment.cs:90-93`）
⇒ 丢弃物品、丢金币、死亡掉落**全部恒不落地**。本卡按总监裁定**默认修**（地图物品带有效 `ItemId`），
并保留单开关 `MIR2_ORACLE_DEFECTS=literal` 逐字节复刻 oracle 字面形态（供对拍/对照）。

## 1. oracle 事实与锚（ffe340633 树重核）

| 事实 | 锚 | 结论 |
| --- | --- | --- |
| `ItemId` 赋值行被注释 | `src/Modules/SystemModule/Data/MapItem.cs:41`（构造函数内） | 真 |
| 全仓无赋值点 | `new MapItem` 仅 4 处：`BaseObject.cs:551`（物品）、`:740`（金币）、`ExecutionProcessingSys.cs:5694/5730`（脚本）；`rg 'ItemId\s*='` 余下全是 `== 0`/`!=` 守卫 | 真 |
| `AddItemToMap` 首行门 | `src/M2Server/Maps/Envirnoment.cs:90-93`；落格 `CellObject.CellObjId = mapItem.ItemId`（`:156-162`） | 真 |
| 金币同样不赋 Id | `BaseObject.cs:735-771`（初始化式 `:740-748` 无 `ItemId`） | 真 |
| 死亡掉落同根 | 玩家 `DropUseItems`（`PlayObject.Message.cs:2152-2228`）；怪物 `DieDropItems`（`BaseObject.cs:2450-2464` → `ScatterBagItems` + `ScatterGolds`） | 真 |
| Rust 复刻点 | `bins/game-svr/src/ground.rs`（`item_id: 0`）、`inbound.rs`（`client_drop_gold` 净金币不变）、`crates/world-bevy/src/world.rs`（`settle_deaths` 的 `placed = 0`）、`death_drop.rs`（只产删除列表不落格） | 真 |

## 2. 裁定（总监 opc-fb 2026-12-05）

- **默认修**：地图物品带有效 `ItemId` ⇒ 丢物品 / 丢金币 / 死亡掉落真落地；拾取链按现有实现走，不新做。
- **单开关** `MIR2_ORACLE_DEFECTS=literal`：复刻字面（三条全部不落地），供对拍/对照；未设 = 修好。
- 卡面登记为**与 oracle 字面的有意偏差**（白名单 `T-321`）。

## 3. `ItemId` 等价物选择（迁移原意 + 依据）

oracle 注释行给出的生成器是 `M2Share.ActorMgr.GetNextIdentity()`。本 fork 的 `M2Share` 无 `ActorMgr`；
活体等价物 = `SystemShare.ActorMgr.GetNextIdentity()`（`src/Modules/SystemModule/ActorManager.cs:31-38`
= 回收队列出队、否则 `HUtil32.Sequence()`＝`Guid` 前 4 字节的非负 `int`）。同一生成器发
`ActorId`（`ActorEntity.cs:20`）与 `RouteId`（`src/GameSrv/Maps/MapManager.cs:134`）⇒ **迁移原意是
「全局唯一键」，不是 `MakeIndex`**。本仓取最接近的等价物：

| 地面物 | 默认臂 | 依据 |
| --- | --- | --- |
| 普通物品 | `ItemId = UserItem.MakeIndex` | Rust 地面物唯一键现状就是它（`crates/world-bevy/src/map.rs` 的 `FloorItemMeta`/`FloorItemView` 文档）；`pickwire::build_ground_map` 用 `item_id` 反装 `BagItem.make_index`，拾取回 `SM_ADDITEM` 依赖它；`MakeIndex` 由全进程共享 `ItemNumberCounter` 发非 0 唯一号 |
| 金币 | `World::alloc_map_item_id()`：`SimState` 内**专用单调正数**（**2026-12-08 订正：号段 `[i32::MAX/2+1, i32::MAX]`、`i32::MAX` 后回起点**，与物品 `MakeIndex` 段 `[1, i32::MAX/2-1]` 结构不相交——卡 `openmir2-oracle-defect-drop-id-namespace`；原口径「1 起、溢出回 1」） | 金币无 `MakeIndex`；不用 `ItemNumberCounter`（否则改变 `GetItemNumber` 消费次序，T-72 纪律）；不用 `Guid` 随机（不可复现）。**oracle 的 Guid 随机被确定性计数器替代，值不可观测**（`RM_ITEMSHOW` 广播未接线）。不用「落主 ActorId」：同角色两次丢金币落同格时键碰撞，而 `DeleteFromMap` 以 `ItemId` 为键 |

literal 臂：两处都回 `0`，保留 `AddItemToMap` 首行门（`MapGrid::add_item_to_map` 的 `item_id == 0` 首行）。

## 4. 实现点（写集）

- `crates/world-bevy/src/world.rs`：`SimState.oracle_defects_literal` / `map_item_id_next` /
  `mon_one_drop_gold_count`（缺省 2000，部署 `Server.conf:827` 同值）；`set_oracle_defects_literal` /
  `oracle_defects_literal` / `alloc_map_item_id`；`settle_deaths_impl` 的死亡掉落改为**真落地**
  （怪物 `ScatterBagItems` 倒序逐件、`dropWide = MIN(DropItemRage,7)`；`ScatterGolds` 按 2000/堆、≤17 堆）。
- `crates/world-bevy/src/map.rs`：`MapGrid::add_item_to_map`（首行 `ItemId == 0` 门，`obj_id = item_id`
  = oracle `CellObject.CellObjId`）、`get_item_ex` / `get_drop_position`（`BaseObject.cs:459-524` 的螺旋扫格）。
- `crates/world-bevy/src/death_drop.rs`：玩家 `DropUseItems` 第二段命中槽真落地（`ItemId = MakeIndex`、
  `OfBaseObject = baseObject(owner)`）；成功且 `ItemDesc & 10 == 0` 才清槽并进删除列表（oracle 的
  `& 10 != 0`「已落地但不清槽」形态照抄）。
- `bins/game-svr/src/ground.rs`：`DropContext.oracle_defects_literal`；`drop_item_down` 赋
  `ItemId = MakeIndex`；`DropOutcome.placed`（供派发层写回）；新增 `drop_gold`（`DropGoldDown` 等价物，
  `Looks = GetGoldShape`）；`GroundMap` 增不可走格集合（`GetDropPosition` 的 `cellInfo.Valid` 门）。
- `bins/game-svr/src/inbound.rs`：`DropGoldOutcome::Allowed`（过门后由派发层执行落地/回滚）。
- `bins/game-svr/src/lib.rs`：`CM_DROPITEM` 成功 → `world.maps[map_id].add_item_to_map` 写回；
  `CM_DROPGOLD` 落地 + `Gold -= n`（失败回滚，净不变）；literal 臂取共享单开关
  `mir2_shared::oracle_defects`（2026-12-06 与卡 `openmir2-oracle-defect-gm-script` 收敛，
  启动期 `install_from_env()` 安装一次），`production_world` / `new_zone_state` 用 `current()`
  下发到区 0 / 区 k 的 `World`。
- `tests/parity/tests/common/mod.rs`：世界 golden 场景**显式置 literal**（golden 全部是 literal oracle 产物）。

## 5. 判据与牙（两臂分开列，不共用 golden）

默认臂（生产入口）：

| 判据 | 用例 | 牙（改坏 ⇒ 红） |
| --- | --- | --- |
| `drop_item_lands_on_map` | `game-svr::zone_command_tests::zonek_ground_drop_lands_in_fixed_arm_and_pickup_gets_it`（`CM_DROPITEM` → `SM_DROPITEM_SUCCESS` + 世界地面 `item_id = MakeIndex` → 同格 `CM_PICKUP` 拾回同一实例） | 把 `drop_item_down` 的 `item_id` 置 0 |
| `drop_gold_lands_on_map` | `game-svr::zone_command_tests::zonek_dropgold_lands_in_fixed_arm_and_pickup_succeeds`（`CM_DROPGOLD` → `Gold 1000→700`、地面金币堆 300、`SM_GOLDCHANGED(700)` → `CM_PICKUP` → `Gold 1000`） | 把金币 `item_id` 置 0 |
| `death_drop_lands`（怪物） | `mir2-world-bevy`：`world::tests::monster_death_item_drops_land_with_make_index_key`、`monster_death_drops_items_and_awards_exp`（金币 1 堆、归属=击杀者） | 把 `item_id` 置 0 |
| `death_drop_lands`（玩家） | `mir2-world-bevy`：`death_drop::tests::drop_use_items_lands_in_fixed_arm`（`ItemId = MakeIndex`、清槽、删除列表带模板名） | 把 `item_id` 置 0 |
| 接缝半边 | `game-svr::ground::tests::drop_item_and_pickup_land_in_fixed_arm`、`drop_gold_lands_in_fixed_arm_and_literal_or_walls_stay_empty`（含墙格不可落） | 同上 |

literal 臂（对照）：

| 判据 | 用例 |
| --- | --- |
| 丢弃恒失败 | `ground::tests::drop_fails_because_oracle_map_item_id_is_always_zero`、`matches_oracle_ground_fixture`（`ground_vectors.json` 全组）、`zone_command_tests::zonek_ground_drop_is_oracle_fail`（显式 literal + 时钟过 3000ms 门） |
| 丢金币净不变 | `tests::cm_dropgold_deep_body_draws_zero_rng_and_emits_goldchanged`（显式 literal） |
| 死亡掉落不落地 | `world::tests::monster_death_drops_do_not_land_matches_oracle_add_item_to_map_gate`、`death_drop::tests::drop_use_items_draws_thirteen_plus_shape_and_clears_only_item_desc_8` |
| 对拍 golden | `tests/parity` 的 `run_scenario` 全部场景显式 `set_oracle_defects_literal(true)`（golden 系 literal oracle 产物；`death` 行第 3 列恒 0、无 `floor` 行） |

## 6. 白名单

- **新增 `T-321`**：默认修是**与 oracle 字面的有意偏差**（三条不再恒失败）；literal 臂逐字节复刻字面。
- **订正**：`T-19` / `T-25` / `T-82` 行尾加 2026-12-05 带日期订正（默认修 + literal 臂保留原文形态）。

## 7. 玩家可见差异（两臂）

| 场景 | literal 臂（oracle 字面） | 默认臂（本卡生产默认） |
| --- | --- | --- |
| 丢弃物品 | 恒失败提示，物品留在背包 | 物品落地，任何人可拾（`OfBaseObject=0`） |
| 丢金币 | 金币不减少，地上没有金币堆 | 金币减少，地上出现金币堆（`GetGoldShape` 外观） |
| 死亡掉落 | 不掉落（装备/金币留尸体） | 装备/金币落地；击杀者 2 分钟内优先拾取（`OfBaseObject=击杀者`） |

## 8. 已知限制 / 未做（登记，不是静默跳过）

1. **`RM_ITEMSHOW(8082→610)` 广播未接线**（`smframe_ext.rs` 已有 builder，登记 `T-179`）：
   默认臂地面物对**其他玩家**要重新进视野才看得到（落主本人不受影响）。
2. **`AddItemToMap` 金币合并分支未建模**：oracle 自身 bug `nGoldCount = mapItem.Count + mapItem.Count`
   （加自己）+ 5 件上限；落地打开后该分支**变可达**（目标格无空格时）。本仓 `put_item` 直接追加，
   不合并、不限 5 件（既有登记延续）。
3. **`GroundMap` 不建模「活体演员占格」**：`GetDropPosition` 只按墙格（`mark_invalid`）过滤；物品可能
   落在活人脚下（仅影响散布位置，不影响拾取）。世界侧（死亡掉落）走 `MapGrid::get_drop_position`，**有**活体判定。
4. **脚本掉落**（`ExecutionProcessingSys.cs` 的 `AddItemToMap`）Rust 未移植生产路径，不在本卡。
5. **P21（背包满掉落）/ `GotoLableGiveItem` 满包支**仍传 0×0 `GroundMap` ⇒ 依旧不落地（原判据「恒 false」
   的根因已从「Id 门」改为「0×0 地图不可落」，用例名与注释同步改）。
6. 怪物死亡 `e.gold` 预算在落地后**不归零**（oracle `ScatterGolds` 会扣到 0）——怪物已死、`ReAliveEx`
   会归零，本仓无消费点 ⇒ 无可见差异（登记）。
7. 玩家死亡 `DropUseItems` 的 `ItemDesc & 10 != 0` 槽：oracle 落地但**不清槽**（dup 形态）——本卡照抄。

## 9. 证据（2026-12-06 回填）

工作树 `.worktrees/oracle-defect-drop`，分支 `card/oracle-defect-drop`；
原始输出在 `E:/UserTemp/b9a-drop-evidence/`（`*.out` / `*.err`）。

| 门 | 命令 | 结果 |
| --- | --- | --- |
| fmt | `cargo fmt --all -- --check` | rc=0 |
| clippy | `cargo clippy --workspace --all-targets -- -D warnings` | rc=0 |
| 单测（game-svr） | `cargo test -p game-svr --lib -j 4` | 2709 passed / 0 failed / 250 ignored |
| 单测（world-bevy） | `cargo test -p mir2-world-bevy --lib -j 4` | 974 passed / 0 failed |
| 对拍 | `cargo test -p mir2-parity-tests -j 4` | 14 个测试二进制全 ok，67 passed / 0 failed |
| 消息码 | `cargo run -p msgcodegen -- --check` | OK：604 条常量与 C# 源一致 |
| 文档锚 | `python -I -B tools/hygiene/docs_anchor_gate.py --prose --base 6a2d5adc9` | GREEN（检查 12 / 悬空 0 / 越界 0） |
| T 号预约 | `python -I tools/whitelist/t_reservation_gate.py check` | GREEN（303 行 / 303 号 / max=T-324） |
| 白名单审计 | `python -I -B mir2-rs/tests/parity/m3/m3_whitelist_registry_audit.py audit` | GREEN（entries=303，无重复） |

> 2026-12-06 二轮复跑口径：分支先 rebase 到 `586d10abe`（29 卡共享模块）并按总监裁决收敛
> literal 臂开关，再 merge `walgit/master=6a2d5adc9`（合并冲突仅两份登记表），
> 上表全部在新树上重跑（merge-base = 6a2d5adc9 = master tip）。

两臂用例逐名（均为 `ok`，见 `gs-lib.out` / `wb-lib.out`）：

- 默认臂：`zone_command_tests::zonek_ground_drop_lands_in_fixed_arm_and_pickup_gets_it`、
  `zone_command_tests::zonek_dropgold_lands_in_fixed_arm_and_pickup_succeeds`、
  `ground::tests::drop_item_and_pickup_land_in_fixed_arm`、
  `ground::tests::drop_gold_lands_in_fixed_arm_and_literal_or_walls_stay_empty`、
  `world::tests::monster_death_item_drops_land_with_make_index_key`、
  `death_drop::tests::drop_use_items_lands_in_fixed_arm`
- literal 臂：`zone_command_tests::zonek_ground_drop_is_oracle_fail`、
  `tests::cm_dropgold_deep_body_draws_zero_rng_and_emits_goldchanged`、
  `tests::drop_blocked_by_fresh_deal_last_tick`（显式 literal）、
  `tests::dropitem_reply_recog_is_wire_recog_not_param`（`ground_vectors.json` 回放，显式 literal）、
  `death_drop::tests::drop_use_items_draws_thirteen_plus_shape_and_clears_only_item_desc_8`

过程记录：中途一次 `cargo fmt --check` 触发 rustfmt 1.9.0 的 check 模式
`memory allocation of 73485450468 bytes failed`（写模式正常、格式化后 check 通过，确定性复现，
与业务代码无关）；另有 11 个源码切片元测试因文件被写成 CRLF 而红——已把所有改动文件统一转 LF
（仓库 attr 即 `eol=lf`）后全绿。
