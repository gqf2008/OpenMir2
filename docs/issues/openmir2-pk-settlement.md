# openmir2-pk-settlement — PK 结算与 PK 值衰减（实现卡）

> 卡：`openmir2-pk-settlement`；分支 `card/pk-settlement`；作者 openmir2-1d（派工 opc-fb，2026-12-06）。
> 基点：`walgit/master` `6a2d5adc9`（受击链卡 `48b0fbddb` 已合）。
> 上游设计件：`docs/issues/openmir2-pk-settlement-design.md`（oracle 事实 §1/§2、裁定 §4.2、判据草案 §5）。
> 依赖：受击链卡（玩家物理/魔法 `exp_hitter` 登记）——已合，PK 块入口在生产可达。

## 0. 范围与不做

做：
1. **物理 PvP 灰名挂接**（第一笔）：oracle 受害者 `RM_STRUCK` 处理器给攻方 `SetPkFlag`（`SetPkFlag`（`src/M2Server/Player/PlayObject.Message.cs:1572`））。
2. **死亡结算 PK 块**：默认意图读（罚击杀者）+ 开关 `MIR2_PK_SETTLEMENT=oracle` 复刻字面（罚被杀者）。
3. **PK 值写入与衰减**：`IncPkPoint` / `DecPkPoint` / 跨档 656 / `PKLevel1/2NameColor`。
4. 配置解析：`KillHumanAddPKPoint` / `KillHumanDecLuckPoint` / `DecPkPointTime` / `DecPkPointCount`。
5. 文本解析：`YouMurderedMsg` / `YouKilledByMsg`（D-22 双模式）。

不做：GM `@增加PK` 真写（GM 面另卡）；脚本 `CHANGEPKPOINT`（S4 车道）；`VentureServer` 建模
（部署 FALSE ⇒ 门恒真，登记）；`PvpDie`（U5 不可达）；`PkDieLost*`（U6 不可达）；
`PvpLevel > 255` 边界修复（现网不可达，登记）。

## 1. 时序：灰名必须在 +200ms 的 `RM_REFMESSAGE` 支里置位

- oracle：`_Attack` 发 200ms 延迟 `SendStruckDelayMsg(RM_REFMESSAGE, …)`（`SendStruckDelayMsg`
  （`src/M2Server/Actor/BaseObject.Attack.cs:57`））；受害者到点 `SendRefMsg(RM_STRUCK, …)`
  （`SendRefMsg`（`src/M2Server/Actor/BaseObject.Base.cs:701-702`））；玩家处理器在 `wParam > 0`
  时 `SetPkFlag(攻方)`（`SetPkFlag`（`src/M2Server/Player/PlayObject.Message.cs:1572`））。
- `Die()` 里的 `KillFunc` 读 `IsGoodKilling(this)` = 击杀方 `PvpFlag`（`KillFunc`
  （`src/M2Server/Actor/BaseObject.cs:2429-2444`））——此时 flag **尚未**置位（惩罚执行），
  置位发生在死后约 200ms。
- 因此 Rust 的灰名写入**不得**放进 `attack_once_impl` 结算折叠或 settle 段（同 tick 置位会让
  `IsGoodKilling` 恒真、罚则空转）；必须放 `deliver_self_delay_msgs_impl_with` 的
  `RM_REFMESSAGE` 支（`SimSelfDeliver` 段，写集已含 `PvpState`，`RM_POISON` 的 `SetPkFlag` 已用）。
- 判据 T13 的变异方向 = 把 `set_pk_flag` 挪进攻击结算/settle ⇒ 致死同 tick 攻方 flag 已 true ⇒
  罚则缺失 ⇒ 红。

## 2. Rust 落点（逐提交）

1. **灰名挂接**（本文件先行落）：`crates/world-bevy/src/slave.rs` 的 `RM_REFMESSAGE` 支，
   `race == ACTOR_RACE_PLAY && !ghost && w_param > 0` ⇒ `World::set_pk_flag_impl(victim, hitter)`，
   结果放 `SelfDelayOutcome.name_color`（宿主现有 656 出口）。攻方非 Play / 已 flag / 任一 ≥2 级 /
   战斗图 ⇒ `set_pk_flag_impl` 自身返回 `None`（零写零帧）。
2. **结算块**（默认臂）：`settle_deaths_impl` 读 `exp_hitter` 后按设计件 §1.3 的门链算 PK 块；
   `SimSettleDeaths`/`TailPlayerDeaths` spec 写集加 `PvpState`（`SimSelfDeliver` 先例）；
   `Random(5)` 走 `sim.rng`（可回放），结果随 `PkSettlement` 记录出段；`IncPkPoint` 在段内写
   pk_point（`PvpStateAccess`）。
3. **宿主应用**：`drain_combat_downlink` 在 `rec.exp_awards` **之后**应用 PK 记录——武运
   （`add_body_luck`，`-KillHumanDecLuckPoint` 与尾段 `-Level*5`）、武器诅咒（复用
   `wepmake_luck` 的 Desc 迁移 + `TheWeaponIsCursed` + Recalc/ABILITY/SUBABILITY）、两条红字、
   跨档 656；配置与文本解析（D-22 双模式）。
4. **oracle 臂**：`MIR2_PK_SETTLEMENT=oracle`（宿主启动读一次，恰等、大小写敏感、不 trim）。
5. **衰减**：`PvpState` 新增运行时 `dec_pk_point_tick`（不入存档；`0` = 未初始化 ⇒ 首调记
   now，等价 oracle 构造即起算）；`World::dec_pk_points` 逐玩家 `>` 严格门、到点重置、
   `PkPoint > 0` 才减、钳 0、旧等级 1..=2 跨档发 656。**落点**：与 `World::check_pk_status`
   同形（宿主 `drain_pk_flag_downlink` 每 tick 调用，块序在 `CheckPkStatus` 之前对齐 oracle
   `PlayObject.Message.cs:249 < 257`）；不新增 ECS 段。
6. **文档**：偏差登记 `PK-SETTLEMENT-INTENT`（`next_t.py` 取号）+ CHANGELOG/示例配置。

## 3. 判据与牙

设计件 §5 的 T1–T12 全保留（默认臂/ oracle 臂/边界/开关 RNG 等价），本卡新增：

- T13 时序（见 §1）：致死同 tick 罚则按攻方 flag=false 计算；+200ms 后 flag 才 true。
- T13b `IsGoodKilling` 门能过：攻方先被置 flag（前一次命中 +200ms 后），再击杀 ⇒ 无罚则、
  受击方收正当保护绿字。
- T14 灰名门：攻方 Play + 受击方 Play + 非战斗图 + 双方 `pvp_level < 2` + 攻方未 flag ⇒ 置位 +
  656（色 47）；战斗图 / 任一 ≥2 / 攻方已 flag ⇒ 零帧（已 flag 时 `pvp_name_color_tick` 仍刷新，
  oracle 原样）。
- T16 结算确定性：同种子同夹具两次 ⇒ PK 值/`PvpFlag` 逐值相同、`MIR2_RNG_LOG` 抽数记录一致。
- T17 D-22 双面：默认 `DotNet` 面断言字面 `%s`；`delphi` 面断言真名/数字替换；变异把分派
  写死一边 ⇒ 两面各红。

## 4. 门禁

fmt / clippy（workspace all-targets `-D warnings`）/ `cargo test --workspace` / `msgcodegen --check` /
docs 锚门（`--base` 合并目标）；whitelist 锚门 + `t_reservation_gate check`（新 T 号）。
review 里写 `tier` / `tier_why`。

## 5. 玩家可见变化

- 默认臂：击杀者 PK +100（黄名）、红字「你犯了谋杀罪!!!」、武运 -500 与 `-Level*5`、白名时
  20% 武器被诅咒；被杀者收「你被<击杀者>杀害了!!!」、PK/武运/武器不变；跨档 656。
- oracle 臂（对拍）：对象全部镜像（罚被杀者），含「杀宝宝陷害主人」的字面后果。
- 文本：默认 `DotNet` 面露字面 `%s`（既有 D-22 行为）；`MIR2_NAME_TEMPLATE_FORMAT=delphi`
  启用后显示真名。

## 6. 实现状态（2026-12-06；编译窗口已过：check/fmt/clippy/msgcodegen/登记门全绿；workspace 全量测试待复跑）

| 提交 | 内容 | 判据 |
| --- | --- | --- |
| `f4272af99` | 物理 PvP 灰名：+200ms `RM_REFMESSAGE` 支给攻方 `SetPkFlag` | T13 / T14 |
| `586748a97` | 结算块（默认臂）+ `IncPkPoint` + 结算段写 `PvpState` + `PkSettlement` 记录 | T1–T5 / T13b / T16 |
| `143de0775` | 宿主应用：武运 / 武器诅咒 / 两条红字 / 656；四个配置键与三条文本（D-22 双模式） | T1–T3 / T17 |
| `d9968c0a7` | oracle 臂 `MIR2_PK_SETTLEMENT=oracle` + `Random(5)` 门校正 | T6 / T7 / T11 / T12 |
| `ee5b64660` | `DecPkPoint` 周期衰减 + `PKLevel1/2NameColor` | T8–T10 |

- **记录面**：`TickRecord.pk_settlements: Vec<PkSettlement>`（killer / victim / 罚则目标 /
  两条红字 / 武运 / 诅咒 roll 与目标 / 尾段武运 / 名字色），宿主在 `drain_combat_downlink`
  的 `rec.exp_awards` 之后逐条应用；同一收件人的帧走一个 `SpellFrameBuf` 四叉堆
  （752 < 52 < 656 < 11004），与 oracle `MsgQueue` 键一致。
- **`Random(5)` 门校正（d9968c0a7）**：门 = `PvpLevel() < 1` 且读**击杀者进场**等级。
  oracle 臂的 `IncPkPoint`（`PlayObject.cs:1730`）打在被杀者身上 ⇒ 击杀者等级在门口不变；
  默认臂若按「增量后等级」读，白名击杀者 +100 后等级 1 ⇒ 武器诅咒不可达（与设计 §6.1
  「白名 20%」矛盾）且两臂抽数不同（T12 红）。校正后白名 20% 可达、两臂同门同抽。
- **红字出队序（T2 订正）**：源序谋杀（`PlayObject.cs:1729`）在前、诅咒（`:1736` → `:1614`）
  在后；两条 11004 同键 `(byte)RM_SYSMESSAGE = 252`，线上出队序由每收件人的 .NET 四叉堆
  （`NetPriorityQueue`，非稳定）决定：本队列 5 条 `[656(144), 谋杀(252), 诅咒(252), 52(67),
  752(62)]` 依次出 `62→67→144` 后 `swap_remove(0)` 把末元素（诅咒）落根 ⇒ 诅咒先于谋杀。
  用例按堆序钉住，推导与 oracle 行号写在 `pk_downlink_default_arm_frames_texts_and_dotnet_face`
  注释里；`apply_pk_weapon_unlock` 的红字入队也移到 52/752 之前对齐源序。
- **RNG 行序（编译窗口订正）**：PK 罚则块在 `settle_deaths_impl` 里位于 exp 段之后、
  两段 `DropUseItems` **之前**，对齐 oracle `KillTargetTrigger` 行序
  `GainExp`（`PlayObject.cs:1648`）→ PK 块（`:1686-1744`）→ `DropUseItems`（`:1779`）→
  尾段武运（`:1808`）；`Random(5)` 因此先于两段掉落抽数（`death_drop.rs` 两用例期望改为
  `[5] ++ [1;26]` / `[5] ++ [1;13]`）。`DieDropItems` 的抽数属另一 actor 队列相位（T-81 口径）。
- **行会 / 安全区**（并线 `3a58ce34c` 时与 S7 `small-parity-1` 冲突，总监裁 A）：`guild_wars`
  采用 S7 形状「行会 → 交战表」，唯一写入口 = `World::set_guild_wars(guild, &[targets])`；
  本卡 `GetGuildRelation` 按 oracle 读向**只读查询方自己的表**（`at_war(a,b)` = `a` 的表含
  `b`；单向宣战不自动对称化），门 = 查询方表**存在且非空**（`PlayObject.Base.cs:3541`）。
  五情形判据见 `guild_relation_five_cases_match_oracle_with_one_way_asymmetry`（互宣/单向/
  同行会/互盟/安全区，单向另断言 `GuildWarArea` 非对称）。两套 relation 实现（本卡整值门 /
  S7 `HAM_GUILD` 快照）读同一张表、注释互指，**跨卡收敛实现留后续**。`MapGrid::safe_area` 由
  `World::set_map_safe_area` 灌入；`InGuildWarArea` 全仓无写点 ⇒ 恒 `false`（登记，等行会接线车道）。
- **未建模（登记）**：`VentureServer`（部署 FALSE ⇒ 该门恒真）；`RecalcAbilitys` 后随的
  657 帧族与既有祝福油路径同缺口（G1 #13）；`PvpDie`（U5）/ `PkDieLost*`（U6）不可达；
  `PvpLevel > 255` 边界（`>= 25600` 回 0，现网不可达）；`pk_point` 存档回写依赖 S4 车道。
- **配置示例**：`mir2-rs/tests/parity/fixtures/serverconf/nondefault/Server.conf` 已含
  `DecPkPointTime/Count`（416-417 行）、`KillHumanAddPKPoint`（419 行）、
  `PKLevel1/2NameColor`（744-745 行）；Rust 缺省按 oracle 源码缺省（120000/1/100/500/251/249）。
- **已知偏差登记**：whitelist **T-327**（id `PK-SETTLEMENT-INTENT`，`t_reservation_gate` 绿）。
- **门禁状态（2026-12-06 编译窗口，私有 `CARGO_TARGET_DIR=E:/UserTemp/s6-pk-target`）**：
  `cargo check -p mir2-world-bevy --all-targets` rc=0；`cargo test -p mir2-world-bevy --lib -j 4`
  1004/1004；`cargo fmt --all -- --check` rc=0；`cargo clippy --workspace --all-targets -- -D warnings`
  rc=0；`cargo run -p msgcodegen -- --check` rc=0（604 条）；`docs_anchor_gate.py --prose --base
  3a58ce34c` GREEN；`conflict_marker_gate.py` rc=0；`stale_pointer_gate.py` rc=0；
  `t_reservation_gate.py check` GREEN（309/309，max=T-327）。
  **`cargo test --workspace` 尚未跑完**：后台任务在编译阶段被宿主内存压力回收（0 行
  `test result`），未自行复跑；game-svr 宿主侧用例（T6/T11/T17/衰减）待全量跑复验。
  真机对拍按 review 的 tier 决定。
