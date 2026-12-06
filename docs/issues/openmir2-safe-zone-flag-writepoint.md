# C0：安全区旗标的生产写点（`Entity.in_safe_zone`）

> **卡**：`openmir2-safe-zone-flag-writepoint`（作者 `openmir2-d9`；总监 `opc-fb` 2026-12-05 20:34 裁定立卡）
> **状态**：**实现已写、待编译窗口**（2026-12-06）。卡面在 `card/safe-zone-flag-writepoint`（基 `7c3768b0d`）；
> 实现按总监三点裁定已落地（§12.8，**未编译**）；编译窗口排在本批总监门之后。
> **总监确认（2026-12-05 20:58）**：写点取**案甲**（§6）；脚本 `CHECKINSAFEZONE` 本卡不接、登记（§5）；§8 的订正文本按改后的草案批。
> **来源**：攻击批 C 设计件（`openmir2-attack-batch-c-design.md`）§4.2 的 R1。总监裁定：C 批取 R1-a（不扩大 C 的写集）；
> R1-b 的内容另立本卡——「实体 `in_safe_zone` 在生产没有写点」是**既有的、玩家看得见的偏差**（带安全区旗标的地图上打得到人，主击今天就是这样），
> 该修，只是不该搭在 C 里。
> **总监要求本卡卡面带三样**：① oracle `InSafeZone()` 的全部调用点 ↔ Rust 生产读点逐条对照（接上旗标后每个读点的行为怎么变）；
> ② 现网带安全区旗标的地图清单（从现网数据里查）；③ 判据草案与牙。
> **口径**：只读分析，没有写产品代码、没有跑构建；没读码的不下结论，推断标「推断」。

## 0. 一句话

oracle 的**无参** `InSafeZone()` 恒等于地图 `SafeArea` 旗标；本仓 `Entity.in_safe_zone` 在**生产没有任何写点** ⇒
主击的 PvP 保护（`combat::is_protect_target`）与 22 火墙的安全区门（开关在现网为 1）在生产恒放行。本卡给旗标接上生产写点。
按现网地图表，带这个旗标的是 **7 张**地图（§3）。

## 1. oracle 定义（事实）

**无参重载** `InSafeZone` `src/M2Server/Actor/BaseObject.cs:1777-1808`：

- `Envir == null` ⇒ 真。
- 初值 `result` `src/M2Server/Actor/BaseObject.cs:1783` = `Envir.Flag.SafeArea`。
- 之后整个 `if (result)` 块里**只有置真**的赋值：红名村一支 `result` `src/M2Server/Actor/BaseObject.cs:1804`、出生点一支 `:1796`。没有任何一处置假。
- ⇒ **返回值恒等于地图 `SafeArea` 旗标**。红名村、出生点半径两段改变不了结果。

**三参重载** `InSafeZone` `src/M2Server/Actor/BaseObject.cs:1810-1844`（带 `envir` 与坐标）是另一套逻辑，四步都有效：

旗标为真即真 → 红名村 ±`SafeZoneSize` 内为真 → 同图出生点（`StartPointList` `src/M2Server/Actor/BaseObject.cs:1831` 起）±`SafeZoneSize` 内为真 → 否则假
（`result` `src/M2Server/Actor/BaseObject.cs:1825` 处会置假）。全仓只有一处调用：22 火墙。

**对本卡的含义**：写点接上后，对**无参**重载的那一批调用点是完整等价；对**三参**重载（22 火墙）只覆盖第 1 步，
红名村 / 出生点两步仍未装载——这正是白名单 T-75 登记的缺口，**判据不变**。

## 2. ① 调用点 ↔ Rust 生产读点逐条对照

`grep "InSafeZone(" src --include=*.cs` 穷举（去掉两处定义与接口声明）共 19 行，逐条如下。

| # | oracle 调用点 | oracle 里的作用 | Rust 生产读点 | 读的是什么 |
| --- | --- | --- | --- | --- |
| 1 | `InSafeZone` `src/M2Server/Actor/BaseObject.Attack.cs:71` | 次级攻击的外层条件（攻方恒为玩家 ⇒ 恒真） | 无（C 批未接；C 取 R1-a） | — |
| 2 | `InSafeZone` `src/M2Server/Actor/BaseObject.Base.cs:366`（攻方、目标各读一次） | PvP 保护：任一方在安全区 ⇒ 不可打 | `combat::is_protect_target` ← `combat::is_proper_target_play_grouped` | **实体旗标** |
| 3 | `targetObject` `src/M2Server/Actor/BaseObject.Base.cs:428`（基版 `IsAttackTarget`，有主人的怪物打玩家） | 目标玩家在安全区 ⇒ 不可打 | 无：`combat::is_attack_target_base` 没有建模「有主人」那一支（既有登记） | — |
| 4 | `boSafeAreaLimited` `src/M2Server/Actor/BaseObject.cs:2273`（`CanRun`，另一处同形在 `:2340`） | 安全区内允许穿过别人跑（配置开关） | 按名字没搜到移植（只搜了 `can_run` / `can_walk_ex` / `safe_area_limited`）；现网该开关为 0（§4） | — |
| 5 | `AutoGetExpInSafeZone` `src/M2Server/Player/PlayObject.Message.cs:741`（安全区挂机经验） | 开了「只在安全区挂机」时要人在安全区 | 宿主现算 `registry.flag_of(map_id).safe_area`，作为入参传给 `World::auto_get_exp` | **地图旗标（现算）** |
| 6 | `InSafeDisableDrop` `src/M2Server/Player/PlayObject.Operate.cs:224`（丢金币）、`InSafeDisableDrop` `src/M2Server/Player/PlayObject.Operate.cs:254`（丢物品） | 安全区禁止丢弃 | 宿主现算 `flag.safe_area`，作为入参传给掉落规则 | **地图旗标（现算）** |
| 7 | `InSafeZone` `src/Modules/GameCommand/Commands/MakeItemCommand.cs:54`（GM 造物） | 要在安全区 | `gmcmd` 的 `self_in_safe_zone` | **实体旗标**；所在分支要同时满足权限低于 10 与 `can_make_item`，代码注释称后者生产恒假 ⇒ **生产不可达** |
| 8–12 | `RobotPlayer` 五处（`RobotPlayer.Attack.cs`、`RobotPlayer.Base.cs` 两处、`RobotPlayer.cs` 两处） | 机器人不打安全区里的 PK 目标等 | **没核**：本仓有没有机器人玩家没读 | — |
| 13 | `InSafeZone` `src/Modules/ScriptEngine/Processings/ConditionProcessingSys.cs:3566`、`InSafeZone` `src/Modules/ScriptEngine/ScriptEngine.cs:599`（脚本条件 `CHECKINSAFEZONE`） | 脚本里判是否在安全区 | 脚本引擎的 trait 默认实现恒假（`crates/script/src/engine/mod.rs` 的 `in_safe_zone`），宿主没有覆盖；现网脚本目录里没搜到使用 | **无真值（恒假）** |
| 14 | 三参 `DisableInSafeZoneFireCross` `src/M2Server/Magic/MagicManager.cs:1067`（22 火墙） | 开关开且落点在安全区 ⇒ 拒绝施放 | `World::cast_fire_wall_spell` 读施法者实体的 `in_safe_zone` | **实体旗标**（只有第 1 步） |

**Rust 侧读实体旗标的生产点只有三处**：第 2 行（经主击 `combat::attack_with_grouped_mode`、范围魔法的目标筛选、别人的召唤物那一支）、第 7 行、第 14 行。
**写点为零**：`Entity.in_safe_zone` 的非测试赋值只有构造默认 `false`；其余赋值逐个核过，都在 `#[cfg(test)]` 区内
（`entity.rs`、`components.rs`、`world.rs`、`gmcmd.rs` 的测试模块）。

## 3. ② 现网带安全区旗标的地图清单

- **数据源**：测试根 `E:/OPC/teststack/rust-root/M2GameSvr/Envir/MapInfo.txt`，以及 `E:/MirServer` 下四套 C# 部署
  （`M2GameSvr`、`M2GameSvr-hook`、`M2GameSvr-hook-m3cs16`、`Mir200`）各自的 `Envir/MapInfo.txt`。**五份文件 sha256 相同**
  （`86a6a68ca3604171ab92a706a102f4083fce94bcd1449bc3a211bc5e983c0c06`，81772 字节，322 个 section）。
- **规则**：照本仓 `mir2_envir` 的解析——行首必须是 `[`；`]` 之后按空格 / 逗号 / 制表符切 token，与 `SAFE` 忽略大小写全等的 token
  置 `safe_area`（`parse_flag_commands`）。清单脚本复刻这一条规则，没有加载别的数据。
- **清单：7 张**

| 行 | 逻辑地图名 | 取图文件名 | 描述 | 同一节的其它旗标 |
| --- | --- | --- | --- | --- |
| 1 | `jiaren` | `0150` | 假人配置室 | `KILLFUNC(1)`、`QUIZ` |
| 8 | `B013` | `B013` | 赌场 | `NORANDOMMOVE` |
| 9 | `B013A` | `B013` | 赌场 | `NORANDOMMOVE` |
| 11 | `GA0` | `GA0` | 庄园 | `DAY`、`STALL` |
| 14 | `0147` | `0147` | 监狱 | `NORECALL`、`NORANDOMMOVE`、`NOPOSITIONMOVE`、`NOTALLOWUSEMAGIC(…)`、`NOTALLOWUSEITEMS(…)` |
| 15 | `T2361` | `T2361` | 小黑屋 | 同上五行 |
| 18 | `G003` | `G003` | 玛法足球场 | `DAY` |

- 没有「`SAFE` 是子串但不成 token」的行（例如 `SAFE(015)` 这种写法现网不存在）。
- **观察（事实）**：主城（比奇、盟重等）不带 `SAFE` 旗标。按无参重载，oracle 在这些地图上同样不把这当安全区。
- **没核**：注册表装载时这 7 条是否都入表（`mir2_envir` 注册表对重复名、取图文件缺失有筛除），实现片核。
- 证据：`E:/UserTemp/attack-battle-state-evidence/c-design/c0/`（`list_safe_maps.py`、`safe-maps-rust-root.txt`、`safe-maps-detail.txt`）。

## 4. 现网相关配置（只按键名取行，没有读文件别的内容；`E:/MirServer/M2GameSvr/Server.conf`）

| 键 | 现网值 | 与本卡的关系 |
| --- | --- | --- |
| `DisableInSafeZoneFireCross` | 1 | 22 火墙的安全区门在现网是**开**的 ⇒ 旗标接上后立即生效 |
| `InSafeDisableDrop` | 1 | 已按地图旗标现算，不受本卡影响 |
| `SafeAreaLimitedRun` | 0 | 跑动的安全区别名项关闭（对应 oracle `CanRun` 的 `boSafeAreaLimited`） |
| `NonPKServer` | FALSE | 攻击模式筛选里的 `PveServer` 一支不触发 |

## 5. 接上旗标后每个读点的行为怎么变

| 读点 | 今天（生产） | 接上后 | 玩家怎么看得到 |
| --- | --- | --- | --- |
| `combat::is_protect_target`（主击、范围魔法的目标筛选、别人的召唤物） | 恒放行 | 攻方或守方任一在 §3 的 7 张地图上 ⇒ 不可打：主击威力归零、不发受击延时消息；范围魔法跳过该目标 | 这 7 张地图上打不到别的玩家，也打不到别人的召唤物；主城不受影响 |
| `World::cast_fire_wall_spell`（22 火墙） | 从不拒绝 | 施法者在这 7 张地图上 ⇒ 拒绝并回红字（「安全区不允许使用...」） | 这 7 张地图上放不出火墙 |
| `gmcmd` 的 GM 造物分支 | 恒「不在安全区」 | 读到真值；但该分支生产不可达 | 无 |
| 脚本 `CHECKINSAFEZONE` | 恒假 | **本卡不接、登记**（总监 2026-12-05 20:58）：trait 默认实现不变；依据 = 现网脚本目录 0 处使用，哪天脚本用上了另议 | 无（现网脚本未使用） |
| 安全区挂机经验、安全区禁丢 | 已按地图旗标现算 | 不变 | 无 |
| 怪物打人、打怪 | 不读这个旗标 | 不变 | 无 |

## 6. 写点（总监裁定取**案甲**，2026-12-05 20:58；两案的对照留作记录）

| 案 | 做法 | 好处 | 代价 |
| --- | --- | --- | --- |
| 甲（作者倾向） | 与其它地图旗标同一套路：宿主在装载地图表的两处把 `safe_area` 推给世界（与 `World::set_map_fight_zone`、`World::set_map_no_drop_item`、`World::set_map_exp_rate`、`World::set_map_need_hole` 并列）；世界在实体**落图 / 换图的入口**写 `flags.in_safe_zone` | 所有实体种类、所有换图路径一处覆盖；镜像 / 跨区实体也走同一入口 | 写集含 `world.rs` 与实体存取层 |
| 乙 | 只在宿主写：玩家登录构造 `new_player_entity_with_login_ctor` 之后写一次，每次换图调用之后再写；召唤物创建处也要写 | 不动世界 | 换图入口多，容易漏；召唤物、镜像要逐处补 |

两案都要逐个核的落图 / 换图入口（按 `.map_id =` 的非测试赋值点找的，加实体插入）：
`EntityStore::insert`（所有新建）、`EntityStore::set_map_id`、`World::base_object_move_player`、`World::cast_space_move_spell_with`、
`World::spawn_monster_now_impl`、`World::spawn_monster_precomputed`、`World::rollback_move`，以及镜像的 `World::upsert_mirror`、`World::handoff_accept`
（镜像不参与模拟 ⇒ **推断**不需要带旗标，实现片核）。

需要带旗标的实体：玩家（主击与范围魔法的保护）；有主人的召唤物（`combat::is_proper_target_play_grouped` 的「别人的召唤物」那一支会读它的旗标）。
怪物不读（第 1、3 行都不适用于怪物目标）。按案甲做则不必区分。

## 7. ③ 判据草案与牙

测试名是草案。结算级用例经 `World::attack_once_impl` 与范围魔法入口；帧级用例经 `handle_hit_cmd` 比线缆体。

| # | 判据 | 调用的生产函数 | oracle 锚 | 把实现改坏会红在哪条断言 |
| --- | --- | --- | --- | --- |
| K1 | 登录落图：带旗标地图上的新玩家实体旗标为真；不带的为假 | 实体插入 / 落图入口 | `result` `src/M2Server/Actor/BaseObject.cs:1783` | 删写点 ⇒ `safe_zone_flag_set_on_login_by_map_flag` |
| K2 | 换图：从带旗标地图走到不带的 ⇒ 假；反向 ⇒ 真。**逐个换图入口各一颗** | `EntityStore::set_map_id`、`World::base_object_move_player`、`World::cast_space_move_spell_with` 等 | `result` `src/M2Server/Actor/BaseObject.cs:1783` | 某个入口漏写 ⇒ 对应那条 `safe_zone_flag_follows_map_change_*` |
| K3 | 主击：任一方在带旗标地图上 ⇒ 不可打（威力归零、无受击延时消息） | `World::attack_once_impl` → `combat::attack_with_grouped_mode` | `IsProtectTarget` `src/M2Server/Actor/BaseObject.Base.cs:360-371` | `is_protect_target` 的「或」改「与」、删取反 ⇒ `safe_zone_blocks_pvp_main_hit_either_side` |
| K4 | 不带旗标的地图上 PvP 与今天逐取数相同（负对照，同种子） | 同上 | `IsProtectTarget` `src/M2Server/Actor/BaseObject.Base.cs:360-371` | 旗标恒真 ⇒ `non_safe_map_pvp_unchanged` |
| K5 | 范围魔法：带旗标地图上的玩家目标被跳过 | `World` 的范围魔法入口 → `combat::is_proper_target_grouped_direct` | `InSafeZone` `src/M2Server/Actor/BaseObject.Base.cs:366` | `safe_zone_skips_player_targets_in_range_magic` |
| K6 | 别人的召唤物在带旗标地图上 ⇒ 不可打 | 同 K3 | `targetObject` `src/M2Server/Actor/BaseObject.Base.cs:366` | `safe_zone_protects_others_summon` |
| K7 | 怪物攻人不受影响（负对照） | 怪物攻击路径（`attack_once_impl` 的另两个调用点） | `targetObject` `src/M2Server/Actor/BaseObject.Base.cs:428`（该支本仓未建模，本卡不接） | `monster_attacks_ignore_safe_zone_flag` |
| K8 | 22 火墙：施法者在带旗标地图上且开关开 ⇒ 拒绝；在不带的地图上 ⇒ 不拦（三参重载第 2–4 步仍未装载，照 T-75） | `World::cast_fire_wall_spell` | `DisableInSafeZoneFireCross` `src/M2Server/Magic/MagicManager.cs:1067` | `fire_wall_blocked_in_safe_map_when_enabled` |
| K9 | 安全区挂机经验、安全区禁丢：行为不变（回归） | `World::auto_get_exp`、掉落规则 | `AutoGetExpInSafeZone` `src/M2Server/Player/PlayObject.Message.cs:741` | 既有用例全绿 |
| K10 | 帧级：带旗标地图上攻击另一玩家 ⇒ 无受击帧、动作帧照发、`+GD` 照回 | `handle_hit_cmd` | `InSafeZone` `src/M2Server/Actor/BaseObject.Base.cs:366` | `safe_zone_pvp_hit_sends_no_struck_frame` |
| K11 | 现网清单钉住：按 §3 的 7 张地图名各跑一次 K1（用合成地图表，不读现网文件） | 同 K1 | — | 清单少一张 ⇒ `live_safe_map_list_covers_all_seven` |

牙：K3 / K5 / K6 是「或」串联的判据，按纪律**逐子句各删一次**（攻方一侧、守方一侧）；K2 逐入口；
还原后 sha 相等。R 级（真机）：K10 的线缆结果要在窗口里对拍一次（带旗标地图上两个号互打）。

## 8. 随卡订正：T-75 与 `World::auto_get_exp` 注释（文本**总监已批**，2026-12-05 20:58；随 C0 落笔）

总监 20:34 的裁定原文是「第 2–4 步在 oracle 里是空操作（`if (result)` 块内只有置真）」，并注明这条是按作者的读码结论裁的、要求先读原文。
读过之后的结论（§1）：**这只对无参重载成立**。T-75 引用的是三参重载，那两步在三参重载里是有效逻辑 ⇒ **T-75 本身的描述没有错**。
草案文本因此与 20:34 的裁定原文不同；20:58 总监按改后的草案批，并要求把两个重载的行锚写进订正文本、
C0 交件时把两个重载的**原文片段**列进证据：

- **T-75 追加一条（不删 T 号、不改判据）**：
  「订正（2026-12-05，卡 `openmir2-safe-zone-flag-writepoint`）：本条引用的是**三参重载** `InSafeZone` `src/M2Server/Actor/BaseObject.cs:1810-1844`（22 火墙的调用点），
  它的红名村、出生点两步是有效逻辑，仍未装载。**无参重载** `InSafeZone()` 恒等于地图 `SafeArea` 旗标（`if (result)` 块内只有置真），
  没有这两步的缺口。`Entity::in_safe_zone` 的生产写点由该卡接上；接上后 22 火墙的安全区真值在第 1 步上生效。」
  （无参重载的锚：`InSafeZone` `src/M2Server/Actor/BaseObject.cs:1777-1808`。落笔进白名单时按白名单自己的锚写法。）
- **`World::auto_get_exp` 的文档注释**：把「第 2–4 步未建模见 whitelist T-75」改成「无参 `InSafeZone()` 恒等于地图旗标 ⇒ 本函数没有第 2–4 步的缺口；
  T-75 的两步只属于三参重载（22 火墙）」；「`Entity.in_safe_zone` 在生产没有写入点」一句在写点接上后同步改。
  宿主调用点注释里「注册表缺失 ⇒ 假，与 oracle 的 `Envir == null ⇒ true` 的差异见 T-75」那一句**保留**（那是另一处差异）。

## 9. 风险 / 玩家可见变化清单

1. 这 7 张地图上 PvP 与火墙会从「不设防」变成「设防」——这是向 oracle 靠拢，但**是现网行为变化**，卡面与 CHANGELOG 要写明。
2. 「假人配置室」（`jiaren`，带 `KILLFUNC(1)`）也在清单里：玩家在里面互打会被拦；打假人（怪物）不受影响。
3. 红名村 / 出生点半径的保护**不在本卡**（无参重载里它们本就不起作用；三参重载的两步照 T-75 另议）。
4. 脚本 `CHECKINSAFEZONE`：本卡不接、登记（总监 2026-12-05 20:58）；将来要用时需宿主覆盖脚本引擎的 trait，另议。

## 10. 没读 / 没核到的

- 本仓是否有机器人玩家（第 8–12 行）；`CanRun` 是否以别的名字移植。
- `can_make_item` 的生产取值（只读了 `gmcmd` 的注释）。
- 注册表装载对这 7 条地图的筛除情况。
- 现网脚本只在 `E:/MirServer/Mir200/Envir` 下的 `*.txt` 里搜过 `CHECKINSAFEZONE`。
- 地图描述按 GB18030 解码，只用于展示；旗标判定是 ASCII，不受影响。

## 11. 门禁记录（卡面阶段）

分支 `card/attack-batch-c-design`（与设计件的裁定记录同一提交）。只新增文档 ⇒ 只跑 python 门，每条单独判 rc，不接管道。
证据目录 `E:/UserTemp/attack-battle-state-evidence/c-design/`。

| 门 | rc | 计数 | 证据 |
| --- | --- | --- | --- |
| `docs_anchor_gate.py --prose --base walgit/card/attack-battle-state`（本轮三份文档合计） | 0 | 检查 153 / 悬空 0 / 越界 0 / 符号缺失 0 / 高 churn 0 | `c3d-docs-anchor-vs-card.txt` |
| `docs_anchor_gate.py --prose --base walgit/master`（叠在段 3+4 卡之上） | 0 | 检查 165 / 悬空 0 / 越界 0 / 符号缺失 0 / 高 churn 0 | `c3d-docs-anchor-vs-master.txt` |
| `t_reservation_gate.py check` | 0 | 预约表 299 行 / whitelist 299 号 | `c3b-t-reservation.txt` |
| `whitelist_anchor_gate.py check` | 0 | 672 条锚 ALL PASS | `c4b-whitelist-anchor.txt` |

**红过留痕**：散文锚门本轮首跑 rc=1（`c3a-docs-anchor-vs-card.txt`：检查 153 / 符号缺失 3）——C0 卡面三处把方法名写在了它的调用行上
（那一行里只有被调用的函数名）。换成该行实际出现的符号后复跑绿；没有改判据。

**没跑的**：`cargo` 各门与 `tool_selftest_gate.py` 全量（本轮没有 Rust 改动、没有工具改动）。

## 12. 卡面扩展（2026-12-06）：写点勘察与总监三样判据

> **总监 2026-12-06 指令**：C0 开工——做卡面扩展与写点勘察，**不编译**；判据三样（① 落图/换图入口写旗标、
> ② 宿主推 `safe_area` 的两个入口、③「写点为零」可被删写点变红证明）照批。基点 `7c3768b0d`，等轮到时再并当时最新 master；
> **报卡面 draft 再定实现**。本节就是交总监的 draft；实现方案（§12.5）待批。
>
> 本节事实全部按基点树 `7c3768b0d` **只读读码**核过，没有编译、没有改动产品代码。行号只作定位、不写成行号锚
>（高 churn 文件的行号锚会被散文锚门判红）；定位以符号名与「第 N 行」为准。

### 12.1 写点全景（生产；逐处核过）

#### A. 落图（实体插入）

| # | 入口 | 位置 | 现状 |
| --- | --- | --- | --- |
| A1 | `World::add_entity` | `world.rs` 第 9149 行（内部 `self.entities.insert` 在第 9163 行） | 世界级封装入口：按落图时刻重盖 ctor tick 后插入 |
| A2 | `World::insert_merchant` | `merchant.rs` 第 299 行起（`self.entities.insert` 在第 361 行） | 直接插入，**绕过** `add_entity` |
| A3 | `insert_npc_with_ctor` | `npc.rs` 第 241 行起（`self.entities.insert` 在第 307 行） | 直接插入，**绕过** `add_entity` |
| A4 | `World::enter_map_at` | `session.rs` 第 358 行起（`entities.insert` 在第 429 行） | 玩家登录进图落图，直接插入 |
| A5 | `spawn_clone` | `slave.rs` 第 2844 行起（`world.entities.insert` 在第 2900 行） | 克隆（`PlayCloneObject`）；既有注释明说绕开 `World::add_entity` |
| A6 | `World::spawn_monster_precomputed` | `world.rs` 第 11213 行起（`self.entities.insert` 在第 11281 行） | 直接插入 |
| A7 | `World::upsert_mirror` / `World::handoff_accept` | `world.rs` 第 8877 / 8980 行（`insert_foreign` 各一处：第 8877、8980 行） | 镜像 / handoff 提升（外来 id）。镜像不参与模拟（**推断**：不读旗标）；handoff 提升后参与模拟 |

#### B. 换图（活实体 `map_id` 改写）

| # | 入口 | 位置 | 覆盖谁 |
| --- | --- | --- | --- |
| B1 | `World::switch_map_inner`（公开入口 `World::switch_map` / `World::switch_map_space`） | `session.rs` 第 500 行起；成功支写在 538、回滚支写在 558 | 玩家切图（传送、地图链接、随机传送、回城）；**成功与回滚各一处** |
| B2 | `monster_space_move_impl`（facade `monster_space_move` 与 SimMonsterAi 段共用） | `space_move.rs` 第 118 行起；成功支写在 144、回滚支写在 171 | 怪物瞬移 / 跟随；成功与回滚各一处 |
| B3 | `World::recall_slave` | `slave.rs` 第 872 行起（写在 932） | 宝宝回召 |
| B4 | `World::rollback_move` | `world.rs` 第 12606 行起（写在 12614） | 移动回滚 |
| B5 | `World::upsert_mirror` 的已存在支 | `world.rs` 第 8844 行 | 镜像刷新（不参与模拟） |
| B6 | `EntityStore::set_map_id` | `entity.rs` 第 2707 行 | **今天没有生产调用方**：全仓唯一调用在 `monai.rs` 第 10991 行，位于用例 `master_on_other_map_triggers_space_move` 内 |

所有 A 类与 B 类入口今天都**不写** `in_safe_zone`；插入路径上 `EntitySpawn` 的平铺字段只是把
ctor 缺省 `false` 带进 `Flags` 组件。

#### C. 「写点为零」的现状原料（§2 结论的逐条出处）

- 类型占位与构造缺省，全是被动复制，不是生产写点：
  `EntitySpawn` 平铺字段（`entity.rs` 第 605 行）、`Flags::in_safe_zone`（`components.rs` 第 177 行）、
  `EntityRef` 只读投影（`entity.rs` 第 1158 行）、`EntitySpawn::new` 的 ctor 缺省
  （`entity.rs` 第 1954 行 `in_safe_zone: false`）、`SpawnParts` 拆分与重组的若干复制
  （`entity.rs` 第 778 / 1352 / 1687 / 3269 行）。
- 其余赋值**全部在测试**：
  - `components.rs` 第 649 行、`entity.rs` 第 4491 行：测试夹具构造函数 `distinctive_entity` 内部（本轮逐处核过所在函数）；
  - `world.rs` 第 17635 行：`is_proper_target` 用例里的克隆体；
  - `bins/game-svr/src/gmcmd.rs` 第 13386 行：GM 造物用例；
  - `world-bevy/tests/combat_skill_vectors.rs` 第 1744 / 1756 行：集成用例夹具。
- `world.rs` 第 21050 / 21066 行的 `in_safe_zone` 是 `AutoGetExpState` 的**入参字段**，不是实体旗标（别误算）。
- **结论（与 §2 一致）**：`Entity.in_safe_zone` 在生产没有任何写点；现网带 SAFE 旗标的 7 张地图上，
  `combat::is_protect_target` 与 22 火墙的安全区门因此恒放行。

### 12.2 宿主推 `safe_area` 的两个入口（总监判据 ②）

| # | 入口 | 位置 | 现状 | C0 要加的 |
| --- | --- | --- | --- | --- |
| H1 | `sim_loop`（起世界：按本片地图逐图灌 Flag） | `bins/game-svr/src/lib.rs` 第 39394 行起；四个 setter 在 39709–39715 | 只推 `set_map_exp_rate` / `set_map_need_hole` / `set_map_fight_zone` / `set_map_no_drop_item` | 第五个 setter：`world.set_map_safe_area(map_id, f.safe_area)` |
| H2 | `sync_map_flags_into_world`（`SETMAPMODE` 落库后回填世界镜像） | `bins/game-svr/src/lib.rs` 第 35796 行起；四个 setter 在 35804–35807 | 同上 | 同上 |

- 这两处**就是**宿主推地图 Flag 的全部生产入口（本轮全仓核过；`lib.rs` 第 109688 行那一处是测试）。
- **必须同步改的注释**：`sync_map_flags_into_world` 的文档注释今天写着
  「只镜像**世界建了对应存储的四项**……其它 Flag（SAFE/…）本来就只由宿主读注册表，不需要镜像」——
  接上 SAFE 存储后这句不再成立（写集含这条注释）。
- 建议把两处共用的五行推点抽成一个小函数（如 `push_map_flags`），两处都调它：
  「两个入口都推 SAFE」由结构保证，并且这个小函数可以直接单测（§12.6 的 K13）。

### 12.3 新发现：SAFE 可以在运行时被脚本翻转（判据必须覆盖）

- oracle 的脚本动作 `ActionOfSetMapMode` 能改 `Flag.SafeArea`：置真在
  `src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:4439`、置假在 `:4443`
  （`SAFE` 分支，参数非空为真、为空为假）。
- 本仓**已经接通**这条链：`map_mode.rs` 的 `apply_set_map_mode` 有 `SAFE` 分支（`bool_branch!("SAFE", safe_area)`），
  `flush_map_mode_writes` 写回注册表；随后宿主用 `sync_map_flags_into_world` 回填世界。
- oracle 语义：`InSafeZone()` 每次调用读**当时的** `Envir.Flag.SafeArea` ⇒ 翻转对**已经在图上**的实体立即生效。
- ⇒ 「只在落图/换图入口写实体旗标」在运行时翻转下会漂：已在图上的实体仍带着旧值。
  实现时 `World::set_map_safe_area` 必须在写地图值之外，把**该图上所有活实体**的旗标
  一并重同步（判据 K15，见 §12.6）。
- 今天这条链对 SAFE 只走到注册表（世界侧没有存储，`auto_get_exp` 与禁丢两处读点都是宿主现算注册表）；
  接上 SAFE 存储后，SAFE 成为**第五个**被镜像的地图 Flag。

### 12.4 总监三样判据的落位

| 总监要求 | 落位 | 牙 |
| --- | --- | --- |
| ① 落图/换图入口写旗标 | 落图 = §12.1 A1–A7、换图 = B1–B6 逐入口；判据 K12（落图）/ K16（换图逐入口） | 删任意一个写点 ⇒ 该入口的命名用例红（K14 交件时抽两条现场演示） |
| ② 宿主推 `safe_area` 的两个入口 | §12.2 H1 / H2（两处共用 `push_map_flags`） | 删 `push_map_flags` 里的 SAFE ⇒ `host_push_map_flags_includes_safe_area` 红；两处调用点由共用结构保证，且世界侧用例在地图值为假时也会红 |
| ③「写点为零」可被测试证明 | 判据 K14：**实现前**这组命名用例在基点上先跑——旗标恒假 ⇒ 应当**全红**（这就是「写点为零」的直接证明）；实现后全绿；交件时再把 A1 与 B1 成功支两个写点删掉重放，留红输出 | 红→绿→删点复红三段输出都留档 |

### 12.5 实现方案（建议，待总监定）

- **地图存储**：`Map` 加 `safe_area: bool` 与 `set_safe_area` / `safe_area()`，与 `no_drop_item` 同形（`map.rs`）；
  `World::set_map_safe_area(map_id, bool)` 与 `set_map_no_drop_item` 同形（`world.rs`；越界静默忽略、幂等）。
- **落图写点（单点覆盖所有插入路）**：新增 bevy 资源（如 `MapSafeAreas`），由 `World::set_map_safe_area` 维护；
  `EntityStore` 的 `insert_parts_inner`（A1–A7 的公共插入点）在插组件前按 `parts.transform.map_id`
  从该资源取真值写 `parts.flags.in_safe_zone`。⇒ 所有插入路（含 A2–A6 这些宿主/世界直接 `entities.insert` 的点）
  自动带上旗标，新增插入路也不必记得补写。
  - **备选**（若否决资源方案）：在 A1–A6 各构造点写 `spawn.in_safe_zone = maps[spawn.map_id].safe_area()`；
    代价是「新增插入路要记得写」，只能靠 K12 的逐路用例兜底。
- **换图写点**：`EntityStore` 增加带同步的重定位方法（如 `retarget_map(id, map_id)`：写 `transform.map_id`
  ＋按资源写 `flags.in_safe_zone`），`EntityAccess` trait 加同名方法（段访问器委托）；把 B1–B6 的
  `transform_mut(...).map_id = …` 全部换成它。`EntityStore::set_map_id` 今天没有生产调用方——
  实现时全仓核调用面后决定保成别名还是删除（**删除类决定要留痕**）。
- **运行时翻转**：`World::set_map_safe_area` 写地图值之外，重同步该图上所有活实体（§12.3 / K15）。
- **不动**：`auto_get_exp` 与禁丢仍按宿主现算的注册表值；三参重载第 2–4 步（T-75 保持）；脚本 `CHECKINSAFEZONE`（不接、登记）。

### 12.6 判据增量（在 §7 的 K1–K11 之上）

| # | 判据 | 调用的生产函数 | 牙（把实现改坏会红在哪条断言） |
| --- | --- | --- | --- |
| K12 | 落图写点单点覆盖：A1–A6 六条插入路各一颗用例（带 SAFE 图 ⇒ 真、不带 ⇒ 假），含宿主直接 insert 的商人 / NPC / 克隆 / 进图 | `World::add_entity`、`insert_merchant`、`insert_npc_with_ctor`、`enter_map_at`、`spawn_clone`、`spawn_monster_precomputed` | 删 `insert_parts_inner` 的推导 ⇒ 六颗全红 |
| K13 | 宿主两入口推 SAFE：`push_map_flags` 五旗标（含 SAFE）落世界；H1 / H2 共用 | `sim_loop`、`sync_map_flags_into_world`、`push_map_flags` | 删 helper 里的 SAFE ⇒ `host_push_map_flags_includes_safe_area` 红 |
| K14 | 「写点为零」可证：实现前这组命名用例在基点上**全红**（旗标恒假）；交件时抽 A1 与 B1 成功支删写点复红 | — | 红→绿→复红三段输出留档 |
| K15 | 运行时翻转：翻转时已在图上的实体立即读到新值、不在该图的实体不动 | `World::set_map_safe_area` | 删重同步 ⇒ `safe_zone_flag_resyncs_live_entities_on_runtime_flip` 红 |
| K16 | 换图逐入口：B1 成功 / B1 回滚 / B2 成功 / B2 回滚 / B3 / B4 / B5 各一颗（安全↔非安全两向） | `switch_map_inner`、`monster_space_move_impl`、`recall_slave`、`rollback_move`、`upsert_mirror` | 某个入口漏同步 ⇒ 对应 `safe_zone_flag_follows_map_change_<入口>` 红 |

K2 草案的「逐个换图入口各一颗」并入 K16；K1 由 K12 细化。K3–K11 原样保留。

### 12.7 写集预告与不做的

- **预测写集**（实现时以实际为准）：world-bevy 的 `map.rs`、`world.rs`、`entity.rs`、`session.rs`、`space_move.rs`、
  `slave.rs`（新增测试模块或扩充既有模块）；宿主 `bins/game-svr/src/lib.rs`（两处推点、共用小函数、注释）；
  本卡面；`mir2-rs/tests/parity/whitelist.md`（T-75 追加 §8 已批文本；不改 T 号、不改判据）。
- **不做**：三参重载第 2–4 步（T-75 保持）；脚本 `CHECKINSAFEZONE`；`auto_get_exp` 改读实体旗标；
  `entity.rs` 里 aoi 那处旧字样（总监已并入另卡）。
- **判级初判**：核心是玩家可见的行为变化（现网 7 张图上 PvP 与火墙从「放行」变「拦截」）⇒ **R 级候选**；
  真机对拍项见 §7 尾（K10 的线缆结果要在窗口里对拍一次）。最终判级留给 review。

## 12.8 实现记录（2026-12-06，按总监三点裁定；**未编译**）

> **总监 2026-12-06 三点裁定**：① 资源派生（`MapSafeAreas` + `insert_parts_inner` 单点）可以，但先证漏斗——
> A1–A7 七条插入路径逐条追到插入漏斗（或给「绕开会红」的守卫 / 扫描），证不了就退回 A1–A6 逐点写；
> 另须钉一条运行时翻转的活实体重同步用例（覆盖 `ActionOfSetMapMode` 翻转后已在图实体立刻跟随）。
> ② `EntityStore::set_map_id` **删掉、不留别名**（无生产调用方、只一个测试点；代码整理，授权），
> 唯一调用点改用 `retarget_map`，卡面记一句。③ 判级 R 认可；实现现在写（不编译），窗口在本批总监门之后。

### 12.8.1 漏斗证明（判据 ①）

- `EntityStore` 的**公开插入入口只有两个**：`insert`（advance）与 `insert_foreign`（外来 id）；
  两者都进 `insert_parts_inner`，旗标派生就加在这一个函数里。`inner` 是私有字段 ⇒ 仓内没有第三条
  直接插入路。
- A1–A7 逐条落点（扫描证据 `E:/UserTemp/attack-battle-state-evidence/c0/c0-funnel-scan.txt`）：
  A1 `World::add_entity` → `entities.insert`；A2 `insert_merchant` → `entities.insert`；
  A3 `insert_npc_with_ctor` → `entities.insert`；A4 `World::enter_map_at` → `entities.insert`；
  A5 `spawn_clone` → `entities.insert`；A6 `spawn_monster_precomputed` → `entities.insert`；
  A7 `upsert_mirror` / `handoff_accept` → `insert_foreign`。
- 段插入漏斗（`StructuralAccess for StageAccess`）**不是** A1–A7 的路径，但也一并派生
  （`Command::SpawnMonster` 一类的段内插入不会漏写）；该漏斗只对声明 `Structural` 的段开放。
- 守卫用例：K12 的八条（六条直接插入路 + 插入门面 + `insert_foreign`）各一颗；删
  `insert_parts_inner` 的派生 ⇒ 全红。

### 12.8.2 删除的 API 与唯一调用点（判据 ②）

删除 `EntityStore::set_map_id`；全仓唯一调用点 = `monai.rs` 的用例 `master_on_other_map_triggers_space_move`
（第 10991 行，测试），改用 `retarget_map(master, 1, safe)`。旧方法的文档引用（`entity.rs` 的 S3b 注释）
同步改成 `retarget_map`。

### 12.8.3 落地清单（代码已写、未编译）

| 文件 | 改动 |
| --- | --- |
| `map.rs` | `MapGrid.safe_area` + `set_safe_area` / `safe_area`（与 `no_drop_item` 同形） |
| `entity.rs` | `MapSafeAreas`（bevy 资源）+ `derive_in_safe_zone`（两漏斗共用）；`insert_parts_inner` 派生；`retarget_map`（删 `set_map_id`）；`EntityStore::set_map_safe_area`（镜像 + 活实体重同步 + 同值快径）；`EntityAccess::flags_mut`（三处实现：EntityStore / StageAccess / monai 计数包装） |
| `world.rs` | `World::set_map_safe_area`；`upsert_mirror` 与 `rollback_move` 的换图支同步 |
| `session.rs` | `switch_map_inner` 成功 / 回滚两支改用 `retarget_map` |
| `space_move.rs` | `monster_space_move_impl` 成功 / 回滚两支经 `EntityAccess::flags_mut` 同步 |
| `slave.rs` | `recall_slave` 改用 `retarget_map` |
| 宿主 `lib.rs` | `push_map_flags`（五旗标，H1 `sim_loop` 与 H2 `sync_map_flags_into_world` 共用）+ 两处调用 + 注释更新（「四项」→「五项」） |
| 用例 | world-bevy 新模块 `safe_zone_flag_tests`（14 条：K12 ×8、K16 ×5、K15 ×1）；宿主两条（K13 / K15）⇒ 共 16 条 |

**并线（2026-12-06，master `886d8875c`；未编译）**：两处代码冲突已解——
`map.rs` 的 `safe_area` 与挖矿的 `mine`/`mine2` 字段与访问器**并存**（`MINE` 段已在现网地图里出现）；
宿主 `push_map_flags` **吸收并线的 `set_map_mine(map_id, f.mine, f.bo_mine2)`**（六个 setter、七个旗标名：
`FIGHT3` 并在 `set_map_fight_zone` 的入参、`MINE2` 并在 `set_map_mine` 的入参），
`sim_loop` 与 `sync_map_flags_into_world` 继续共用它（并线前 master 在每处各写一份）。
K13 宿主用例扩成六旗标断言（含 `MINE`；`MINE2` 断言为假）。

**再并 PK（2026-12-06，master `f034f4ae2`；未编译）**：`map.rs` 与 `world.rs` 两处冲突是**同义重叠**——
PK 也给 `MapGrid` 加了 `safe_area` 字段与 `set_safe_area`/`is_safe_area`，与 C0 的字段/访问器语义相同
（无参 `InSafeZone()` 恒等于地图旗标）。按总监裁定保留一份：用 C0 的 `safe_area()`，删掉 PK 的同名重复
`set_safe_area`/`is_safe_area`（自动合并曾把两对访问器并成重复定义，已删一份、字段初始化去重），
PK 的唯一消费点 `get_guild_relation_impl` 的安全区门改读 `safe_area()`。
`World::set_map_safe_area` 取其并集（PK 写地图值 + C0 的活实体重同步），文档同时记两个消费方
（主击/火墙；`GetGuildRelation`）。

**新增用例名**（牙口径逐条写在 §12.6 表里）：
`safe_zone_flag_set_on_insert_by_map_flag`、`safe_zone_flag_set_on_add_entity`、
`safe_zone_flag_set_on_insert_foreign`、`safe_zone_flag_set_on_merchant_insert`、
`safe_zone_flag_set_on_npc_insert`、`safe_zone_flag_set_on_monster_precomputed`、
`safe_zone_flag_set_on_enter_map`、`safe_zone_flag_set_on_spawn_clone`、
`safe_zone_flag_follows_map_change_switch_map`、`safe_zone_flag_follows_map_change_switch_map_rollback`、
`safe_zone_flag_follows_map_change_monster_space_move`、`safe_zone_flag_follows_map_change_recall_slave`、
`safe_zone_flag_follows_map_change_upsert_mirror`、`safe_zone_flag_resyncs_live_entities_on_runtime_flip`、
`push_map_flags_pushes_all_six_including_safe`、`setmpamode_safe_resyncs_live_entities_on_runtime_flip`。

### 12.8.4 缺口（如实）

- K16 的 B4 `rollback_move` 与其它入口共用 `retarget_map`，但它是私有入口，没有单起 route 失败场景
  （窗口里视成本补）；B3 是同图回召，只钉「不丢旗标」。
- K14 的「实现前基点上命名用例全红」与「删写点复红」必须**窗口**里跑（现在不编译）；红→绿→复红三段输出留档。
- 段插入漏斗的运行时白名单：`SimMonsterAi` 已声明写 `Flags`（本实现依赖）；其它段将来若调用
  `monster_space_move_impl` 会因白名单 fail-closed（有意）。
- 本批**没有编译**：语法/借用/白名单是否通过，以窗口里的 fmt/clippy/test 为准。

## 12.9 本轮门禁（不编译）

| 门 | rc | 结果 / 证据 |
| --- | --- | --- |
| `cargo fmt --all -- --check`（在 `mir2-rs/` 下） | **首跑 1 → 0** | 首跑红 3 处（纯格式化：断言拆行）⇒ `cargo fmt --all` 后复跑绿。`c0-fmt-check.txt`（红）、`c0-fmt-check5.txt`（绿） |
| `mir2-rs/tests/parity/m3/whitelist_anchor_gate.py check` | 0 | 698 条锚 ALL PASS（T-75 订正新增两条 oracle 锚）`c0-whitelist-anchor2.txt` |
| `tools/whitelist/t_reservation_gate.py check` | 0 | 预约表 305 行 / whitelist 305 号 `c0-t-reservation2.txt` |
| `docs_anchor_gate.py --prose --base walgit/master` | 0 | 本卡 §12 首版：检查 1 / 悬空 0 / 越界 0 / 符号缺失 0 / 高churn 0（`c0-docs-anchor.txt`）；§12.8 追加后重跑 |
| 并线树复跑（master `886d8875c`） | 0 / 0 / 0 | t_reservation 309 / 309（`c0-merge-tres.txt`）；白名单锚 704 ALL PASS（`c0-merge-wla.txt`）；散文锚 检查 76 / 五档全 0（`c0-merge-anchor.txt`） |
| 再并 PK 树复跑（master `f034f4ae2`） | 0 / 0 / 0 | t_reservation 310 / 310（`c0-pkmerge-tres.txt`）；白名单锚 705 ALL PASS（`c0-pkmerge-wla.txt`）；散文锚 检查 10 / 五档全 0（`c0-pkmerge-anchor.txt`） |
| `cargo clippy` / `cargo test --workspace` / `cargo run -p msgcodegen -- --check` | 〈窗口〉 | **未编译**（总监指令：窗口排在本批总监门之后） |

**红过留痕**：fmt 首跑红是本批自己造成的（只影响格式，没有改判据）；处置 = `cargo fmt --all`。
