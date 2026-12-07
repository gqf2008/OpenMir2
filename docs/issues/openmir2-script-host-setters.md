# S4 脚本宿主 setter 缺省空写面——批次落地记录

> **状态**：2026-12-07，分支 `card/script-host-setters`（作者 `openmir2-2e`）。
> **上游**：台账卡 `openmir2-script-host-noop-audit`（168 行缺省实现清单，
> `mir2-rs/tests/parity/coverage/script_host_noop_audit.json`）。
> **本卡范围**：把几条「脚本写了、宿主没接」的 `ScriptPlayer` 缺省空写面接到生产宿主，
> 并给台账门补一条**源 ↔ 台账同步**检查防回退。PK 语义对齐 `openmir2-1d`（卡
> `openmir2-pk-settlement-design`）。

## 0. 一句话结论

五组 setter 接线完成：`CREDITPOINT`、`CHANGEPKPOINT`、`KICK`、`SETSENDMSGFLAG`
（`@@sendmsg` 的 `SendCustemMsg` 链）、`CHANGELEVEL`。PK 点的**唯一生活态权威** = 实体
`pvp_state.pk_point`（脚本写穿 + 登录种子 + 存档落库，行为变化见 §2）。台账门新增
「`engine/mod.rs` 每个缺省实现必须进台账（或 4 条带理由豁免）」的同步判据 + 两颗牙。

## 1. 范围与落点（符号锚）

| 脚本面 | oracle | 宿主落点（本仓） | 用例 |
| --- | --- | --- | --- |
| `CREDITPOINT`（`set_credit_point`） | `src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:2756` `ActionOfChangeCreditPoint` | `NpcPlayer::set_credit_point` → `write_back_player_gold_deal` 写 `SessionGround.equip.credit_point`；登录 `src/GameSrv/Word/WorldServer.cs:1132`、存档 `:1287` 同源 | `script_credit_point_writes_session_and_save_record` |
| `CHANGEPKPOINT`（`pk_point`/`set_pk_point`/`pvp_level`/`ref_name_color`） | `src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:2949` `ActionOfChangePkPoint`；`src/M2Server/Player/PlayObject.cs:4352` `PvpLevel`；`src/M2Server/Actor/BaseObject.cs:730` `RefNameColor` | 快照字段 → `ShopSession::pending_pk_point/pending_name_color_refresh` → `apply_script_pk_writeback` 写实体 `pvp_state.pk_point` + `SM_CHANGENAMECOLOR(656)` | `script_change_pk_point_writes_entity_and_emits_656`、`pk_point_round_trips_through_login_and_save` |
| `KICK`（`set_kick_flags`） | `src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:5265` `ActionOfKick`（三标志位）；`src/M2Server/Player/PlayObject.Message.cs:367-378` 泵尾落地 | `ShopSession::pending_kick` → `collect_script_kick_pending` 并入本 tick `kick_pending` → 既有 `drain_kicks`（528 → KickUser → MakeGhost → 存档）；`DisconnectCtx` 两旗改从会话读 | `script_kick_sets_flags_and_feeds_kick_pending`、`drain_kicks_respects_script_kick_flags_for_guild_notices` |
| `SETSENDMSGFLAG`（`set_bo_send_msg_flag`）+ `@@sendmsg` | `src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:2320`；`SETSCRIPTFLAG 0 n` `:3503`；`src/GameSrv/Npc/Merchant.cs:803-812`、`src/GameSrv/Npc/Merchant.cs:1734`、`src/M2Server/Npc/NormNpc.cs:1662` `SendCustemMsg` | 快照字段 ↔ `ShopSession::bo_send_msg_flag`（跨脚本存活）；选中 `@@sendmsg` 时按世界 `MerchantState.flags.is_send_msg` 门控，清位 + `RM_SYSMESSAGE`（Cust 色，含自己）+ 全区分发 | `sendmsg_broadcasts_cust_text_and_clears_flag`、`sendmsg_without_merchant_flag_is_zero_frames` |
| `CHANGELEVEL`（`set_abil_level`/`has_level_up`） | `src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:2907` `ActionOfChangeLevel`；`src/M2Server/Player/PlayObject.cs:5242` `HasLevelUp` | 快照写 `level` + `level_up_requested` → `SessionGround.gm.pending_level_up` → 事件末 `command_event_tail_gm_drain` 的 `apply_pending_level_up`（与 `@Level0` 同一落地：`MaxExp` + 重算 + `RM_LEVELUP` 三帧） | `script_change_level_sets_pending_and_applies_level_up`、`script_change_level_invalid_equals_writes_nothing` |

## 2. PK 单权威与**玩家可见行为变化**

- **唯一生活态写点** = `World::entities.pvp_state(id).pk_point`。脚本 `CHANGEPKPOINT`
  经 `apply_script_pk_writeback` 写穿；登录时从角色记录种子（`LoginScriptWriteBack.pk_point`）；
  存档 `build_save_record` 从实体派生落库（`src/GameSrv/Word/WorldServer.cs:1283/1287` 同源）。
- **行为变化（玩家可见）**：此前脚本 `CHANGEPKPOINT`、以及登录期 PK 点写回**不落库**，
  重启/换线后被旧记录覆盖；现在写穿实体并随存档持久化，跨 `PvpLevel` 档时同日发 656
  名色刷新（`(byte)(PkPoint/100)`，`src/M2Server/Player/PlayObject.cs:4352-4355`）。
- 口径与 `openmir2-1d`（PK 结算设计）一致：结算侧写同一个 `pvp_state.pk_point`，本卡不新增
  第二写点。

## 3. KICK 口径：**接线已通、脚本入口待定**

- 本卡证明的是**动作→落地**链路：`ActionOfKick` 置三标志位 → 宿主会话两旗 +
  `kick_pending` → `drain_kicks` 发 528 + KickUser + MakeGhost + 存档，且
  `!BoReconnection && BoSoftClose` 不成立 ⇒ **不发** 104/SS_208（`src/M2Server/Player/PlayObject.Message.cs:373-377`）。
- **不证明**现网部署脚本会调用 `KICK`（G3 记录里「现网跑得到」的说法不成立）：生产
  `Npc_def`/`Merchant.txt` 内容是否含该动作未核，卡面按「入口待定」登记。

## 4. `@@sendmsg` 的可达边界（oracle 事实）

- `IsSendMsg` 只在**装载时**由脚本头 `(...)` 写（`src/Modules/ScriptEngine/ScriptParsers.cs:761-764`），且该解析
  受 `boFlag=true` 门控：只有 `Merchant.txt` 商人走 `boFlag=true`；固定 `Npcs.txt` NPC 走
  `NormNpc.LoadNPCScript`（`src/M2Server/Npc/NormNpc.cs:1590`）→ `LoadScriptFile(..., boFlag=false)` ⇒
  **固定 NPC 永远拿不到 `IsSendMsg`** ⇒ 固定 NPC 的 `@@sendmsg` 分支**不可达**（事实登记，
  不是缺口）。本仓因此不引入「固定 NPC 脚本旗标副本」字段，门控只读世界
  `MerchantState.flags.is_send_msg`。
- `CastleOfficial` 的 `@@sendmsg` 覆盖支（`src/GameSrv/Npc/CastleOfficial.cs:113`、`:134`、`:408`）在部署构造下
  不可达（`Castle == null` ⇒ 早退），**跳过实现并登记**。
- `SETSENDMSGFLAG` 写 `PlayObject.BoSendMsgFlag`，跨脚本存活：宿主 `ShopSession` 承载，
  脚本前 seed、脚本后写回；广播成功即清位（`src/M2Server/Npc/NormNpc.cs:1669-1673`）。

## 5. 已知限制 / 未接线登记

1. **帧序**：oracle 的 `HasLevelUp` / GM 副作用帧在**动作内同步**发出；本仓脚本快照的
   写回在脚本跑完后由事件末 drain 落地 ⇒ 升级帧（45/52/752/657）排在**本事件脚本帧之后**。
   与既有 `drain_script_gm_pendings` 的登记同口径（R 级帧序面留窗口对拍）。
2. `[Setup] SendCustemMsg` 键**未接线**：`ShopCfg::send_custem_msg` 取 oracle ctor 缺省
   `true`（现网部署 = 1，同值）。
3. `CustMsgPreFix`（`〖祝福〗`）与 `sys_msg_prefix` 同类：本仓 `String.conf` 装载器未解析该键，
   `ShowPreFixMsg=0` 使差异**不可达**（登记）。
4. `@Login` 脚本的 `CHANGELEVEL` 在登录事件末复用 `apply_pending_level_up`（`world.rng`
   归还后调用，避免用占位 RNG 做重算）。
5. `has_level_up` 也被 `RESTRENEWLEVEL` / `BONUSPOINT` 调用：两者 oracle 同样调
   `HasLevelUp`，本仓按当前等级重算并发升级帧（与 oracle 同义，帧序见 1）。

## 6. 台账门（`script_host_noop_audit.py`）扩展

- 新增判据 ⑨ **源 ↔ 台账同步**：解析 `crates/script/src/engine/mod.rs` 两个 trait 体内
  有缺省体的方法（165 + 3），要求「每个缺省实现都有台账行，或命中 `DEFAULT_EXEMPT`」；
  反向要求台账每行仍能在源里找到缺省实现。
- `DEFAULT_EXEMPT` 4 条带理由：`take_say_abort`、`take_world_actions`、
  `use_item_name_count`、`use_item_slot_present`（引擎内部辅助，无同名 C# 方法；源里消失会判红）。
- 牙（selftest）：⑤ 删一条 `needs_card` 行 ⇒ 红；假来源侧新增 `__fake_new_default__` ⇒ 红在
  同步判据。另修 `mut_tooth2`（原来固定挑 `space_move`，该行已被既有清账改为 safe ⇒ 动态挑
  当下 `needs_card` 行）。
- **行号基线重钉**：`line_baseline` 上一版 master `14ec2e943`（2026-10-25），其后
  `mod.rs`/`npc.rs` 增长导致 `--strict-lines` 248 处漂移（selftest 在基线上已红）。本卡按当前
  源码逐符号重钉 `mod_line`/`mod_ref`/`evidence.line`；语义/verdict/counts/oracle 锚不变。
  `check`、`check --strict-lines`、`selftest` 三者 rc=0。

## 7. 验证（本树实跑）

```
python -I -B mir2-rs/tests/parity/coverage/script_host_noop_audit.py check              # rc=0
python -I -B mir2-rs/tests/parity/coverage/script_host_noop_audit.py check --strict-lines # rc=0
python -I -B mir2-rs/tests/parity/coverage/script_host_noop_audit.py selftest           # rc=0
cd mir2-rs && cargo test -p game-svr --lib <filter>   # 见提交信息中的红→绿证据
```
