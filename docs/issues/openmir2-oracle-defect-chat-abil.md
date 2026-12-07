# openmir2-oracle-defect-chat-abil（A03 喊话 `!` 零帧 + A04 属性点加点无效：默认修复 + 单开关字面臂）

> 卡：`openmir2-oracle-defect-chat-abil`（车道 B9b，pane `%125`；作者 `openmir2-b9b`）。
> 工作令：`E:/OPC/docs/handoffs/oracle-defect-chat-abil-order-20261205.md`；通用规则/交付格式：
> 同目录 `server-g2-impl-order-20261205.md`。
> 白名单登记：T-320（`mir2-rs/tests/parity/whitelist.md` 末尾「原版缺陷修复：喊话出帧 + 属性点加点生效」节）。
> 起点：`walgit/master` = `ffe340633`；交付前 rebase 到最新 `walgit/master`（总监：`90f62ca00`）。

## 1. 范围与裁定

两笔 oracle 移植缺陷，均**默认修复**；单开关 `MIR2_ORACLE_DEFECTS=literal`（进程启动读一次，
`mir2_shared::oracle_defects::OracleDefects`（`install_from_env` 启动安装一次）；只有恰等于 `literal` 才进字面臂，大小写敏感、不 trim，与
`MIR2_NAME_TEMPLATE_FORMAT` 同解析口径）把两笔整体退回字面复刻。

| 片 | 缺陷（oracle / C#） | 裁定 | 工作令判据（本卡落地的用例） |
| --- | --- | --- | --- |
| A03 喊话 `!` | `CryCry` 逐收件人 `SendMsg(null, RM_CRY, …)`；`SendMsg` 取 `baseObject.ActorId` 抛 NRE，被 `ProcessSayMsg` 的 catch 吞掉 ⇒ **成功喊话零帧**（T-118） | 修复：按原意投递 `SM_HEAR(40)`（收件人含说话者自己） | `shout_produces_frames_with_speaker_recog`（区 0）、`zonek_shout_success_path_produces_frames`（区 k） |
| A04 加点 | C# 移植漏了 Delphi `DecodeBuffer(sMsg, @BonusAbil, …)` ⇒ `new NakedAbility()` 全零、加点不生效、门退化为 `nPoint == BonusPoint` | 修复：按原版 Delphi 语义解码客户端 20B `TNakedAbility` 并应用 | `add_points_increases_ability`、`add_points_accumulate`、`add_points_zero_bonus_point_is_rejected`；反向 `illegal_adjustment_still_rejected` = `adjust_bonus_mismatched_point_emits_only_red_sysmsg`；字面臂 `add_points_ignored_in_literal_mode` |

## 2. oracle 依据（阶段 0；总监 2026-12-05 采信：「证据链漂亮…准了」）

### A03 意图对象 = 说话者 PlayObject

- `src/GameSrv/Word/WorldServer.cs:755-764`（`CryCry`）：`PlayObjectList` 为全服玩家列表，谓词
  `!Ghost && Envir==pMap && BanShout && |dx|<nWide && |dy|<nWide`（`nWide=50`，**严格小于**）——
  **说话者自己也在列表中**（`ProcessSayMsg` 的调用方是 `this`，见
  `src/M2Server/Player/PlayObject.Chat.cs:190-226` `CryCry`）。
- `src/M2Server/Actor/BaseObject.Message.cs:154`（`ActorId = baseObject.ActorId`）：`null` 源的 NRE 点
  （缺陷本体）。
- 同族广播一律 `targetObject.SendMsg(this, …)`：`src/M2Server/Actor/BaseObject.Message.cs:433-470`
  （`SendMsg`）。
- `RM_CRY → SM_HEAR` 的 `Recog` 取 `processMsg.ActorId`（= 源对象 ActorId）：
  `src/M2Server/Player/PlayObject.Message.cs:1712`（`SM_HEAR`）；修复后源 = 说话者 ⇒
  `Recog = 说话者 ActorId`。
- 帧形：`SM_HEAR(40)`、`Param = MakeWord(CryMsgFColor, CryMsgBColor)`、`Series = 1`、
  尾 `EncodeString("(!)"+ChrName+": "+sText)`（GBK）。

### A04 基准能力 = 客户端解出的增量加到当前 BonusAbil

- 原版：`MirServer-Delphi/EM2Engine/ObjBase.pas:16466-16504`（`ClientAdjustBonus`）——
  `FillChar(BonusAbil, SizeOf(TNakedAbility), #0)` → **`DecodeBuffer(sMsg, @BonusAbil, SizeOf(TNakedAbility))`**
  → `nTotleUsePoint := 10 字段和` → 门
  `((nPoint + nTotleUsePoint) = m_nBonusPoint) and (m_nBonusPoint > 0) and (nPoint >= 0) and (m_nBonusPoint >= nPoint)`
  → 内层 `if nTotleUsePoint > 0` → `m_nBonusPoint := nPoint` + 逐项 `Inc(m_BonusAbil.*, BonusAbil.*)`
  + `RecalcAbilitys()` + `SendMsg(Self, RM_ABILITY)` + `SendMsg(Self, RM_SUBABILITY)`；
  否则 `SysMsg('非法数据调整!!!', c_Red, t_Hint)`。
- C# 移植（缺陷）：`src/M2Server/Player/PlayObject.Base.cs:1156-1180`（`ClientAdjustBonus`）——
  `NakedAbility bonusAbil = new NakedAbility();` **没有** `DecodeBuffer` ⇒ `nTotleUsePoint==0`、
  门 `nPoint + 0 == BonusPoint`、内层 `total > 0` 门缺失。
- 客户端协议：`MirClient/ClMain.pas:3376-3381`（`SendAdjustBonus(remain, babil)` =
  `MakeDefaultMsg(CM_ADJUST_BONUS, remain, 0,0,0)` + `EncodeBuffer(@babil, 20)`）；
  `MirClient/Common/Grobal2.pas:1095-1105`（`TNakedAbility` = 10×Word：`DC MC SC AC MAC HP MP Hit Speed X2`）；
  `MirClient/FState.pas:7097` 与 `MirClientZig/src/main.zig` 的 `uiAdjustBonusClickThunk` 同布局。
- 重算口径：`RecalcAdjusBonus` 往 `WAbil` 写的段被 `PlayObject.RecalcAbilitys` 尾段
  （`WAbil = Abil + AddAbil`、`HitSpeed = AddAbil.HitSpeed`）整体覆盖 ⇒ **加点对 52 载荷的 WAbil
  不可观测**；可观测面是 `HitPoint/SpeedPoint`（`RecalcHitSpeed`：战士/法师
  `DEFHIT(5) + BonusAbil.Hit/tick.Hit`、`DEFSPEED(15) + BonusAbil.Speed/tick.Speed`；`bonusTick` 取
  `Config.BonusAbilofXxx`，测试夹具 = 20/35）与 752 帧。

## 3. 实现（符号锚；`bins/game-svr/**` 是高 churn 文件，按规定不写行号）

- 开关语义由**共享模块** `mir2_shared::oracle_defects`（卡 `openmir2-oracle-defect-gm-script` 的 `499beafe4`，
  T-317/T-318）提供：`OracleDefects{Fixed, Literal}`、`install_from_env()`（启动安装一次；`var_os`，
  非 UTF-8 即报错）、`current()`、`ENV_KEY`、`from_env_value`、`as_str`。本卡初版曾自带
  `bins/game-svr/src/oracle_defects.rs`，rebase 到 `586d10abe` 时已删除并改为引用共享模块
  （语义只留一份，见 §7 收敛提交）。
- A03：`mir2-rs/bins/game-svr/src/chat.rs` 的 `cry_text` / `cry_hear_frame` 转生产（`cry_targets`
  语义不变）；`lib.rs::handle_local_shout` 按 `cry_targets` 逐人投递
  （`Recog = speaker.actor_id`），字面臂只写 tick + ERR；`ChatHost.cry_msg_f_color/cry_msg_b_color/defects`、
  `EnterConfig.oracle_defects`、`run_inner` 启动读一次环境变量。
- A04：`mir2-rs/bins/game-svr/src/inbound.rs` 的 `client_adjust_bonus`（两臂）/ `decode_naked_ability` /
  `naked_zero`；`lib.rs` 的 `GateEvent::Command.tail_raw`（纯增量；`tail = gbk_decode(tail_raw)`）
  → `handle_inbound_cmd(…, tail_raw, …)` → 1043 支；`InboundFramesCtx.defects`；区 k 生产路径
  `handle_zone_command_on(…, tail_raw, …)` 透传（测试专用 wrapper 传 `None`，见 §6）。
- 出站口径：1043 成功支沿用既有 `752 → 52 → 657` 队列（优先级
  `RM_SUBABILITY(62) < RM_ABILITY(67) < RM_CHARSTATUSCHANGED(155)`；657 头-only 去重）。

## 4. 两臂与开关语义

| 开关 | A03 行为 | A04 行为 |
| --- | --- | --- |
| 未设 / 空 / 其它值 ⇒ `fixed`（默认） | 三门（`boQUIZ`/10s/等级）与提示不变；全过后写 `shout_msg_tick`，向 `cry_targets` 投递 `SM_HEAR`（含自己） | 解码 20B 体 → 原版门 → `total>0` → `BonusAbil += delta` → `RecalcAbilitys` → `752/52/657`；非法 ⇒ 红字；合法零增量 ⇒ 静默 no-op |
| `MIR2_ORACLE_DEFECTS=literal` | 成功喊话零帧 + ERR 日志（NRE 字面复刻，T-118） | `new NakedAbility()` 全零、门 `nPoint == BonusPoint`、体被忽略、加点不生效（C# 字面） |

`tail_raw` 纯增量：`None` 时 A04 字面臂与改前逐字节相同
（`add_points_ignored_in_literal_mode` 用「有体/无体逐字节相同」钉住）；其它命令不读该字段。

## 5. 用例与牙（每条牙实跑红 → sha256 还原）

### A03（rebase 到 `586d10abe` 后提交 `2d463decc`；此前 `39f72e153`/`02a4877dc`）

| 用例 | 断言 | 牙（实跑红） |
| --- | --- | --- |
| `shout_produces_frames_with_speaker_recog`（区 0） | 自己 + `dx=49` 各收 1 条与 `chat::cry_hear_frame` 逐字节相同的 `SM_HEAR`（`Recog=自己 ActorId`）；`dx=50`/异图 0 条；`shout_msg_tick` 已写 | 目标集置空 ⇒「范围内必须收到 1 条 SM_HEAR: Empty」红 |
| `shout_success_path_is_zero_frames_in_literal_mode`（原 `…_like_oracle_nre`） | literal 臂零帧 | 字面臂失效（`if false && defects.is_literal()`）⇒「自己不得收到任何帧」红 |
| `zonek_shout_success_path_produces_frames`（区 k） | 单人在线 ⇒ socket 7 恰 1 条、逐字节等于 `cry_hear_frame`；tick 已写；`zone_cmd_unsupported` 不增 | 同上族（字面臂失效 ⇒ 红） |
| 其余 6 处原「零帧」断言（`guild_say_without_guild_falls_through_to_shout`、`shout_second_within_10s_sends_hint_and_no_hear`、`shout_level_gate_is_inclusive_at_configured_level`、`a20_guild_channel_without_guild_falls_back_to_shout`、`zonek_shout_success_path_is_zero_frames`、`bangbang_and_single_bang_after_a20`） | 逐条改为显式 literal 臂（`send_with(…, Literal)` / `shared.enter_cfg.oracle_defects = Literal`），fix 臂兄弟用例见上两行 | — |

### A04（本次提交）

| 用例 | 断言 | 牙（实跑红） |
| --- | --- | --- |
| `add_points_increases_ability`（区 0 生产入口） | `BonusPoint=72`、`nPoint=0`、体 `{DC=17,Hit=20,Speed=35}` ⇒ `bonus_point==0`、`bonus_abil={17,20,35}`、`sub.hit_point==6`、`sub.speed_point==16`、`WAbil` 不变 `(max_hp,dc,ac)=(19,257,0)`、帧 `[752,52,657]` 且 752/52 逐字节重建、657 `Series=hit_speed`、实体 `hit_point/speed_point=6/16` | ① 修复臂不读体（退回 `naked_zero()`）⇒ 只红字 ⇒ 红 |
| `add_points_accumulate` | 两次 `+17` ⇒ `bonus_abil.dc==34`、`bonus_point` 34→17→0 | ② `+=` 写成赋值 ⇒ `dc==17` 红 |
| `add_points_zero_bonus_point_is_rejected` | `BonusPoint=0`、`nPoint=0` ⇒ 只红字（原版 `m_nBonusPoint > 0` 门） | ③ 删 `bonus_point > 0` ⇒ 静默 no-op 零帧 ⇒ 红 |
| `add_points_ignored_in_literal_mode` | literal 臂：带体合法请求 ⇒ 只红字、属性不动；有体/无体逐字节相同 | ④ literal 臂误读体 ⇒ 3 帧 ⇒ 红 |
| `adjust_bonus_mismatched_point_emits_only_red_sysmsg`（反向 `illegal_adjustment_still_rejected`） | `bonus=3`、`n∈{0,7,-1}` ⇒ 恰 1 条红色 `SysMsg("非法数据调整!!!",253,0)`，状态不动 | 门写反 ⇒ 红 |
| `adjust_bonus_literal_arm_equal_point_emits_752_52_and_one_657` | literal 臂等值 ⇒ `752/52/657`、657 仅 1 条 | 撤会话态 / 改序 ⇒ 红 |
| `adjust_bonus_recalc_matches_oracle_pinned_ability` | 52/752 载荷逐字节钉住（literal 臂；修复臂 `BonusPoint=0` 会被新门拒） | 漏装备 / `prior` 口径 ⇒ 红 |
| `inbound::tests::{cm_adjust_bonus_literal_arm_is_npoint_eq_bonuspoint, cm_adjust_bonus_fixed_arm_applies_client_delta, decode_naked_ability_is_10_words_le}` | 两臂纯函数语义、20B 解码与截断、短体 ⇒ None | — |
| `a34_slice1_adjust_bonus_zone_k_emits_752_52_657` | 改 literal 臂（原用例钉的就是字面口径；修复臂由区 0 用例覆盖） | — |

## 6. 已知限制与登记（不修、已登记）

1. **`Hit`/`X2` 截断**：客户端 `TNakedAbility` 是 10×Word，C# 记录 `NakedAbility`
   （`src/OpenMir2/Packets/ClientPackets/NakedAbility.cs`）的 `Hit`/`Reserved` 是 `byte` ⇒
   解码按 oracle 宽度截断（>255 高位丢弃，`decode_naked_ability_is_10_words_le` 钉住）。
2. **缺体/短体 = 全零**：`body` 缺失（12 字节消息）或 `<20B` ⇒ 全零增量（= 原版 `FillChar` 缺省）
   ⇒ 只有 `nPoint == BonusPoint && BonusPoint>0` 时静默 no-op，否则红字。
3. **未动（登记）**：`FilterSendMsg` 支的 `SendMsg(null, RM_CRY, …)`
   （`src/M2Server/Player/PlayObject.Chat.cs:190-226` `FilterSendMsg`）、行会战比分处第二 `CryCry`
   （1000 格，`src/M2Server/Player/PlayObject.Message.cs:544`）、死代码 `HearMsg`
   （`src/M2Server/Actor/BaseObject.cs:1427`）；三者仍按字面（前两者零帧 / 不发）。
4. **出站 811 body 布局分叉**（`SM_ADJUST_BONUS` 入图帧用 MemoryPack 布局 vs 客户端
   `TNakedAbility` 10×Word）——按总监指示**单列登记**、另派卡，不并入本卡。
5. **区 k 测试入口不带 `tail_raw`**：按总监条件，`handle_zone_command_with_tail_and_shared`
   （测试专用）保持 `None` 实参，54 处测试签名不动；修复臂的区 k 覆盖由生产闭包透传
   与区 0 用例共同保证（同一 `handle_inbound_cmd` 分支）。
6. **A03 重写 `chat.rs` 模块头使 `hear_targets_at` 198→202 行**，白名单 D-13 行号锚随之更新
   （随本笔 A04 提交一并收口，见 §7）。

## 7. 提交与门禁

| 提交 | 内容 | 门禁 |
| --- | --- | --- |
| `2d463decc`（rebase 到 `586d10abe`；此前 `39f72e153`/`02a4877dc`） | A03 喊话投递（4 文件 +427/−65） | 定向测试全绿；两条牙红→sha256 还原 |
| `bd64bf45a`（rebase 到 `586d10abe`） | A04 加点两臂 + 测试 + T-320 登记 + 本卡；附带 D-13 行号锚 `198`→`202`（A03 副作用的收口，`whitelist_anchor_gate.py check` 绿） | 见下方回填 |
| 收敛提交 | 删 `bins/game-svr/src/oracle_defects.rs`，`EnterConfig/ChatHost/InboundFramesCtx` 统一引用 `mir2_shared::oracle_defects`（总监指令；master `586d10abe` 已含 `499beafe4` 共享模块） | 待编译窗口回填 |

门禁证据（2026-12-06，`CARGO_TARGET_DIR=E:/UserTemp/b9b-chat-abil-target`）：

- `cargo fmt --all -- --check`：rc=0。
- 全量 `cargo test -p game-svr --lib`：**2707 passed / 0 failed / 250 ignored**。
- 定向：`adjust_bonus` 8 passed；`add_points` 4 passed；`decode_naked_ability` 1 passed；`shout` 17 passed。
- `cargo clippy -p game-svr --all-targets -- -D warnings`：rc=0（Finished dev profile，无 warning/error）。
- `cargo run -p msgcodegen -- --check`：OK（604 条常量与 C# 源一致）。
- `python -I tools/whitelist/t_reservation_gate.py check`：GREEN（300 行 / 300 号）。
- `python -I tests/parity/m3/whitelist_anchor_gate.py check`：RESULT: ALL PASS（682 条锚）。
- `python -I -B tools/hygiene/docs_anchor_gate.py --prose --base walgit/master`：（提交后回填）。
- rebase 最新 `walgit/master`（`90f62ca00`）后复跑：fmt rc=0；全量 game-svr --lib
  **2707 passed / 0 failed / 250 ignored**；clippy rc=0；whitelist_anchor_gate ALL PASS；
  docs_anchor_gate --prose GREEN（检查 9）。

## 8. 窗口项（tier=R，`window_required: true`；留待真机窗口）

1. A03：50 格内（含自己、`dx=49`）真机可见喊话；`dx=50` 与异图不可见；HUD 颜色 =
   `CryMsgFColor`/`CryMsgBColor`。
2. A04：真机加点后 752 的 `HitPoint/SpeedPoint` 与 52 的 `MaxHP/MaxMP` 按 `bonusTick` 变化；
   `BonusPoint` 扣减；非法体弹「非法数据调整!!!」。
3. literal 开关：`MIR2_ORACLE_DEFECTS=literal` 下与今天（零帧喊话 / 加点无效）逐字节相同。

## 9. 状态

`needs-review`：A03/A04 两笔已提交并 rebase 到 `walgit/master`（`586d10abe`）；
定向用例、四条牙与全量门禁见 §5/§7。按总监收敛指令，开关语义已改为引用共享模块
`mir2_shared::oracle_defects`（本地实现已删，见 §7 收敛提交）；收敛后的门禁待编译窗口
（总监要求 1d 总监门跑完前不起编译）回填。真机窗口证据（§8）另批回填。
