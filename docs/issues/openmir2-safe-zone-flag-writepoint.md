# C0：安全区旗标的生产写点（`Entity.in_safe_zone`）

> **卡**：`openmir2-safe-zone-flag-writepoint`（作者 `openmir2-d9`；总监 `opc-fb` 2026-12-05 20:34 裁定立卡）
> **状态**：**卡面阶段，未开工**。开工顺序：aoi 小卡 → **本卡** → C1。卡面先放在设计分支 `card/attack-batch-c-design` 上。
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
