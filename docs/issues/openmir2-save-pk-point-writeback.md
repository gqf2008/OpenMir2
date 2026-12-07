# openmir2-save-pk-point-writeback（R）：存档构造器不回写 `PkPoint` —— 落库列恒为载入值

> 卡：`openmir2-save-pk-point-writeback`（R；作者：项目总监，窗口实证由 `openmir2-f9` 提供）。
> 起点：`walgit/master` = `8575b35c9`（2026-12-06，本卡 docs-only）。
> 关联：PK 结算链卡 `docs/issues/openmir2-pk-settlement.md`、`docs/issues/openmir2-pk-settlement-window-orchestration.md`；
> 同族存档写回先例 `docs/issues/openmir2-bonus-abil-writeback.md`（P1，已修 `049e4d003`）。

## 1. 结论（R）

真机窗口（2026-12-06 23:10–23:11，栈 `3af12b199`）两笔 PK 结算后 ~70s 只读三查：

- 结算日志（产品行为正常）：
  `PK_SETTLE killer=loadbot12 target=loadbot10 point=100 roll=3 t_ms=1796569878760`
  （同窗另有一笔配方事故产生的 `PK_SETTLE killer=loadbot10 point=100`，与结算逻辑无关）
- `SELECT ChrName,PkPoint FROM characters` ⇒ `loadbot0 0 / loadbot10 0 / loadbot11 0 / loadbot12 0`
- 同批 `characters_ablity.HP` 已落库（`loadbot10 0/271`、`loadbot12 917/989`）
  ⇒ **存档路径确实跑了，只是 `PkPoint` 没有被写。**

oracle 存档体有这一笔、Rust 存档构造器没有；差距仅在 `characters.PkPoint` 列的**可观察值**。
**登录路径两侧都不恢复 PkPoint**（见 §3），玩家可见行为一致 ⇒ 定级 **R（口径/落库差距）**，不是玩家可见的 P1 数据丢失。

## 2. oracle 依据（逐条引原文）

- 写侧（`MakeSaveRcd`）：`src/GameSrv/Word/WorldServer.cs:1283`
  `playerInfo.PKPoint = playObject.PkPoint;`
- 载入侧**不读**：`src/Storeages/DBSvr.Storage.MySQL/PlayDataStorage.Query.cs:196`
  `GetChrRecord`（`:198` `SELECT * FROM characters WHERE ID=@ID`）的显式映射整段（Account/ChrName/
  CurMap/CX/CY/Dir/Hair/…/BonusPoint/BodyLuck）**没有 `PKPoint`** ⇒ `CharacterData.PKPoint` 保持默认 0；
  `src/GameSrv/Word/WorldServer.cs:1145` `playObject.PkPoint = humData.PKPoint;` 赋的就是这个 0。
- 登录清零是 oracle 主动语义：`src/M2Server/Player/PlayObject.cs:1314`
  `if (BtB2 == 0) { PkPoint = 0; BtB2++; }`
  ⇒ 重登 PkPoint 归 0 在 oracle 里同样成立；窗口里 `loadbot12` 的 100 随会话消失**属预期**。

## 3. Rust 现状

- 存档构造器缺写点：`mir2-rs/bins/game-svr/src/lib.rs` `build_save_record_with_map_name`
  从 `saved.record.clone()` 起步，只覆盖列出的活态字段（`:17124` gold、`:17132` bonus_point、
  `:17143` body_luck 等）；**全文没有 `rec.data.pk_point` 赋值**（保存路径 grep 为 0，
  仅测试与两个读点 `:16942`/`:38195` 出现该字段）。
- 记录字段：`mir2-rs/crates/storage/src/playerdata.rs:651` `pub pk_point: i32`。
- db-srv 写侧**不是缺陷点**：`mir2-rs/bins/db-srv/src/playdata.rs:423` `SAVE_CHARACTERS_SQL` 含
  `PkPoint = ?`、`:453` `.bind(d.pk_point)` 照 oracle 绑参——但上游 `d.pk_point` 恒为载入值 0。
- 载入侧照抄 oracle 的单边语义：`mir2-rs/bins/db-srv/src/playdata.rs:80` `get_chr_record` 不取
  `PkPoint`；既有用例 `mir2-rs/bins/db-srv/src/playdata.rs:1672` 断言 `loaded.pk_point == 0`（「PkPoint 只写不读（oracle 单边）」）。
- 活态真值在实体：world-bevy `entity.rs` 的 `PvpState` 结构字段 `pk_point: i32`；
  结算写点 `mir2-rs/crates/world-bevy/src/world.rs` `inc_pk_point_impl`（`:5837` `p.pk_point += n_point`）。
  **不在 `sg`（SessionGround）里**。

## 4. 影响面

- `characters.PkPoint` 恒为登录载入值，与 oracle 存档后的活态值不一致；DB 直读/外部工具看到的 PK 值
  永远 0（oracle 该列是可用的）。
- 登录不读 PkPoint 两侧一致 ⇒ 当前**无玩家可见差异**，本卡不改变任何线上帧面。
- 若将来补「登录读 PkPoint」链，本缺口升级为正确性问题（灰名/红名累计依据丢失）；本卡先把写侧补平，
  使两侧在「写」这一半对齐。

## 5. 修复建议

1. 在 `build_save_record_with_map_name` 的「实体派生标量」块（`live`/`derived` 同区，与 `dir`/
   `attack_mode` 等并列）回写实体活态值：
   `rec.data.pk_point = d.pk_point;`，并给 `EntityDerived`
   与 `mir2-rs/bins/game-svr/src/lib.rs` `entity_derived_snapshot` 加上 `pk_point` 字段（取 `e.pvp_state().pk_point`）。
   理由：soft-close 后存档存在「实体已摘、离世快照在」的窗口——只读实体时该窗口会回落载入值，
   与 `Dir`/`AttackMode` 的同族教训一致（卡 `openmir2-dir-persistence-writeback`）。
2. 注释引 oracle `WorldServer.cs:1283`，与相邻 `:17132`（`BonusPoint`）注释成对。
3. **不改载入链**：`get_chr_record` 不读 PkPoint 是照抄 oracle（`src/Storeages/DBSvr.Storage.MySQL/PlayDataStorage.Query.cs:196` +
   `PlayObject.cs:1314`），要改须另开卡并带 oracle 行为论证。

## 6. 牙（tier=L，存档构造器可单测钉住）

- 正牙：构造带实体的会话 → 置 `pk_point = 100`（或经 `inc_pk_point`）→ `build_save_record_with_map_name`
  → 断言 `rec.data.pk_point == 100`；**撤掉回写行 ⇒ 断言红**（记录停在载入值）。
- 快照档牙：实体移除但 `saved.derived` 在场 → 断言仍写快照值（防 §5.1 的回落）。
- 反向说明：`get_chr_record` 读出 0 的现有断言（`mir2-rs/bins/db-srv/src/playdata.rs:1672`）保持绿，本卡不动它。

## 7. 窗口证据与事故归因

- 事件 1（目标）：`PK_SETTLE killer=loadbot12 point=100`，灰来源 `PKFLAG_SET actor=loadbot10 color=47`
  （23:10:50），证据目录 `E:/UserTemp/window-20261206/s4/`（`victim/frames.ndjson`、`attacker/kill1-01/`）。
- 同窗非目标 settle 的归因：bait 选择未核武器——B=`loadbot10` 带皓月神剑 DC18–130（非空手），
  8 刀打死 19HP 诱饵 `loadbot0`；执行端按红线停手、未做补偿/清点，**不是结算缺陷**。
- 事件 2 未做：PkPoint 会话内有效、重登归 0（oracle 语义），要拿 200 必须同一会话连杀——属编排约束，
  与本源码缺口无关；新配方待 `docs/issues/openmir2-pk-settlement-window-orchestration.md` 按 ExpHitter
  机制重写后另行排窗。
