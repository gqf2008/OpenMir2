# 657 直发点清点（分批；只读）

- **普查树**：master `05864d09752e657c6c665fc91310a8e190fd5335`（`git rev-parse HEAD` 实取）。
- **坐标系**：源码站点行（`grep -c "tx.send(SimToGate::SendFrame" lib.rs` = **124**，与 `2f` 的 124 一致）。
- **范围声明**：本普查只覆盖 `tx.send(SimToGate::SendFrame …)` **直发**路径（124 行）；`buf.push_actor` / `push_broadcast_cached` 等**缓冲路径不在本表**。因此"4 个真站点"≠"全部 657 发射点"。
- **口径**：每行只记事实——所在函数**可见**的 657 自通知/广播（给行号），不做"该不该改"的判断。
- 只读：未跑测试、未改仓内文件、未签。

## 批 1（第 1–25 / 124 行）

| file:line | 函数 | 实际 SM ident（可见性） | 自通知 657？（依据行） | 广播？（依据行） |
|---|---|---|---|---|
| mir2-rs/bins/game-svr/src/lib.rs:2437 | handle_say_with_saves | 40（var） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:2501 | handle_channel_say | 待定（body 为别名/helper 返回；缺：本分支构造点） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:2633 | send_self_sysmsg | 100（var） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:2989 | apply_pending_level_up | 657（var） | 是（: 2980） | 是（: 2995） |
| mir2-rs/bins/game-svr/src/lib.rs:3121 | apply_pending_gm_mountride | 待定（body 为别名/helper 返回；缺：本分支构造点） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:3213 | apply_gm_use_item_write | 657（var） | 是（: 3211） | 是（: 3219） |
| mir2-rs/bins/game-svr/src/lib.rs:3360 | send_gm_sysmsg | 100（var） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:3389 | send_self_sysmsg_color | 100（var） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:3445 | handle_whisper | 103（var） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:3544 | handle_party_cmd | 待定（body 为别名/helper 返回；缺：本分支构造点） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:3788 | run_party_goto_label | 待定（body 为别名/helper 返回；缺：本分支构造点） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:3854 | drain_party_death_events | 待定（body 为别名/helper 返回；缺：本分支构造点） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:4022 | drain_slave_mutiny_downlink | 42,656（var） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:4156 | handle_inbound_cmd | 100（shorthand） | 是（: 4200） | 是（: 4257） |
| mir2-rs/bins/game-svr/src/lib.rs:4253 | handle_inbound_cmd | 待定（body 为别名/helper 返回；缺：本分支构造点） | 是（: 4200） | 是（: 4257） |
| mir2-rs/bins/game-svr/src/lib.rs:4363 | handle_inbound_cmd | 767（shorthand） | 是（: 4200） | 是（: 4257） |
| mir2-rs/bins/game-svr/src/lib.rs:4469 | handle_inbound_cmd | 待定（body 为别名/helper 返回；缺：本分支构造点） | 是（: 4200） | 是（: 4257） |
| mir2-rs/bins/game-svr/src/lib.rs:4567 | handle_level_rank_request_cmd | 待定（body 为别名/helper 返回；缺：本分支构造点） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:4612 | send_movefail | 待定（body 为别名/helper 返回；缺：本分支构造点） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:4636 | emit_def_frames | 待定（body 为别名/helper 返回；缺：本分支构造点） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:4831 | handle_ground_cmd | 待定（body 为别名/helper 返回；缺：本分支构造点） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:5077 | handle_deal_cmd | 待定（body 为别名/helper 返回；缺：本分支构造点） | 无 | 无 |
| mir2-rs/bins/game-svr/src/lib.rs:5361 | handle_bag_cmd_with_magic | 200（inline） | 是（: 5430） | 是（: 5548） |
| mir2-rs/bins/game-svr/src/lib.rs:5376 | handle_bag_cmd_with_magic | 待定（body 为别名/helper 返回；缺：本分支构造点） | 是（: 5430） | 是（: 5548） |
| mir2-rs/bins/game-svr/src/lib.rs:5386 | handle_bag_cmd_with_magic | 待定（body 为别名/helper 返回；缺：本分支构造点） | 是（: 5430） | 是（: 5548） |

### 批 1 的分布（对"15 处 `recalc_session_ability`"）

- 本批 25 行里 **9 行**落在 4 个含 recalc 的函数：`apply_pending_level_up`(:2989)、`apply_gm_use_item_write`(:3213)、
  `handle_inbound_cmd`(:4156/:4253/:4363/:4469)、`handle_bag_cmd_with_magic`(:5361/:5376/:5386)。
- 这 4 个函数在 **本树（05864d09）** 上**都有** 657 自通知与广播（行号见上表）——即我 2026-11-20 早先在
  `c29708af7` 出的「11 处两条都没有」在**本树上已不成立**（master 期间合入了 `openmir2-charstatuschanged-wiring`
  的若干点）。**2f 若按"11 处"排批，请以本树重算的分布为准**；本表只报本树事实。
- 其余 16 行分布在不含 recalc 的函数（说话/频道/私聊/队聊/队友死亡/从属叛变/等级榜/失败回帧/地面/交易等），
  其中 657 自通知与广播**均无可视依据**（上表"无"）。

### 注（ident 的可见性）

- `inline`：构造函数写在 `body:` 表达式里 ⇒ ident 静态可读；
- `var` 且同函数内**唯一**前置赋值 ⇒ 按该赋值取 ident（本批 :2437/:2633/:2989/:3213/:3360/:3389/:3445/:4022/:5361 属此类）；
- `shorthand`/多臂 `body`（如 `handle_inbound_cmd` 的四处、`handle_bag_cmd_with_magic` 两处）⇒ 记 `待定`，
  缺的是"该站点所在分支的构造点"（同函数内 `body` 多臂赋值，机械法不可区分）。

## 未完

- 已完成 **25 / 124**；**剩余 99 行**，按 20–25 行/批继续。

## 批 2（第 26–50 / 124 行；树 `6326cb3e2`）

| file:line | 函数〔§13 站点〕 | SM ident（可见性） | 自通知 657？（依据行） | 广播？（依据行） |
|---|---|---|---|---|
| lib.rs:5417 | handle_bag_cmd_with_magic 〔#4〕 | 203 | 是（: 5430） | 是（: 5548） |
| lib.rs:5436 | handle_bag_cmd_with_magic 〔#4〕 | 752 | 是（: 5430） | 是（: 5548） |
| lib.rs:5448 | handle_bag_cmd_with_magic 〔#4〕 | 52 | 是（: 5430） | 是（: 5548） |
| lib.rs:5544 | handle_bag_cmd_with_magic 〔#4〕 | 657 | 是（: 5430） | 是（: 5548） |
| lib.rs:5740 | handle_query_bag_cmd | 201 | 无 | 无 |
| lib.rs:5853 | handle_query_user_name_cmd | 待定（别名/helper） | 无 | 无 |
| lib.rs:5985 | handle_query_user_state_cmd | 751 | 无 | 无 |
| lib.rs:6369 | handle_click_npc_cmd | 100 | 无 | 无 |
| lib.rs:6459 | handle_click_npc_cmd | 100 | 无 | 无 |
| lib.rs:6864 | flush | 待定（别名/helper） | 无 | 无 |
| lib.rs:6871 | flush | 待定（别名/helper） | 无 | 无 |
| lib.rs:6927 | emit_shop_frames | 待定（别名/helper） | 无 | 无 |
| lib.rs:7197 | handle_selloff_cmd | 待定（别名/helper） | 无 | 无 |
| lib.rs:7561 | handle_shop_cmd_inner 〔#5〕 | 待定（别名/helper） | 是（: 7981） | 无 |
| lib.rs:7649 | handle_shop_cmd_inner 〔#5〕 | 待定（别名/helper） | 是（: 7981） | 无 |
| lib.rs:7689 | handle_shop_cmd_inner 〔#5〕 | 644 | 是（: 7981） | 无 |
| lib.rs:7767 | handle_shop_cmd_inner 〔#5〕 | 待定（别名/helper） | 是（: 7981） | 无 |
| lib.rs:7960 | handle_shop_cmd_inner 〔#5〕 | 待定（别名/helper） | 是（: 7981） | 无 |
| lib.rs:8065 | handle_shop_cmd_inner 〔#5〕 | 待定（别名/helper） | 是（: 7981） | 无 |
| lib.rs:8256 | handle_shop_cmd_inner 〔#5〕 | 待定（别名/helper） | 是（: 7981） | 无 |
| lib.rs:9401 | run_std_mode_func_script | 待定（别名/helper） | 无 | 无 |
| lib.rs:9413 | run_std_mode_func_script | 213 | 无 | 无 |
| lib.rs:10085 | emit_npc_says | 643 | 无 | 无 |
| lib.rs:10228 | fan_out_world_sysmessage | 100 | 无 | 无 |
| lib.rs:10320 | fan_out_npc_hear | 40 | 无 | 无 |

## 批 3（第 51–75 / 124 行；树 `cc62ee05e`）

| file:line | 函数〔§13 站点〕 | SM ident（可见性） | 自通知 657？（函数内依据） | 广播？（函数内依据） |
|---|---|---|---|---|
| lib.rs:10448 | emit_script_frames_raw | 待定（别名/helper） | 无 | 无 |
| lib.rs:10601 | emit_eat_notices | 待定（别名/helper） | 是 | 无 |
| lib.rs:11089 | handle_eat_cmd | 待定（别名/helper） | 是 | 是 |
| lib.rs:11105 | handle_eat_cmd | 53 | 是 | 是 |
| lib.rs:11113 | handle_eat_cmd | 53 | 是 | 是 |
| lib.rs:11233 | broadcast_feature_changed_except | 41 | 无 | 无 |
| lib.rs:11257 | send_charstatuschanged_self_and_observers | 657 | 是 | 是 |
| lib.rs:11294 | broadcast_charstatuschanged_except_self | 657 | 是 | 是 |
| lib.rs:13163 | flush | 待定（别名/helper） | 无 | 无 |
| lib.rs:16921 | send_self_frame | 待定（别名/helper） | 无 | 无 |
| lib.rs:17057 | send_ref_msg_to_targets | 待定（别名/helper） | 无 | 无 |
| lib.rs:17641 | drain_aoi_disappear_with_counts | 待定（别名/helper） | 无 | 无 |
| lib.rs:17703 | drain_depart_frames | 待定（别名/helper） | 无 | 无 |
| lib.rs:17884 | drain_aoi_downlink | 待定（别名/helper） | 无 | 无 |
| lib.rs:17950 | drain_aoi_events | 805 | 无 | 无 |
| lib.rs:18002 | drain_aoi_events | 804 | 无 | 无 |
| lib.rs:18461 | drain_merchant_disappears | 待定（别名/helper） | 无 | 无 |
| lib.rs:18538 | drain_login_tail | 待定（别名/helper） | 无 | 是 |
| lib.rs:18783 | drain_buff_downlink 〔#9〕 | 52 | 是 | 无 |
| lib.rs:18822 | drain_buff_downlink 〔#9〕 | 100 | 是 | 无 |
| lib.rs:18862 | drain_buff_downlink 〔#9〕 | 待定（别名/helper） | 是 | 无 |
| lib.rs:18973 | broadcast_day_changing | 46 | 无 | 无 |
| lib.rs:19008 | drain_line_notice | 待定（别名/helper） | 无 | 无 |
| lib.rs:19111 | drain_map_change | 待定（别名/helper） | 无 | 无 |
| lib.rs:19254 | drain_combat_downlink | 待定（别名/helper） | 无 | 无 |

### 副产物：124 行里 657 的分布（树 `cc62ee05e`）

- **确定 ident 含 657 的站点：6 个**（复核后：**5 个真站点 + 1 个是广播 helper 本身**）：
  `lib.rs:2989 apply_pending_level_up`、`:3213 apply_gm_use_item_write`、`:5544 handle_bag_cmd_with_magic`、
  `:11257 send_charstatuschanged_self_and_observers`（均调广播 helper）；`:11294` 是 `broadcast_charstatuschanged_except_self` **本体（投递点，非站点）**；
  `:24682 drain_monster_ref_msgs` 的 657 是**逐收件人内联** fan-out（`:24664-24687`，按 `m.recipients` 循环并对每个收件人用其自己的 `hit_speed` 重编码，不调 helper）。
- **真·单边 = 0**：上面最后一条不是缺口——oracle 的 `StatusChanged()`（`BaseObject.cs:1514-1517`）就是 `SendRefMsg` 一次扇出到可见玩家（含自己），
  Rust 因 `Series` 取**收件人自己**的 `HitSpeed`（`PlayObject.Message.cs:1845-1847`）而内联逐人编码，语义等价。
- **ident 待定（别名/helper 返回值）：71 个** —— 不能排除也发 657，需逐函数读后定稿。
- 口径：ident 由 `sm_*` 构造器映射（`sm_charstatuschanged`=657）；"成对"= 站点所在函数内出现 `broadcast_charstatuschanged_except_self`（行号见批次 1/2 表）。

## 口径勘误（批 1–3，2026-11-20 回查）

**教训**：前两批的"自通知 657？/广播？"列是按**函数内是否出现相关标识符**判的，不是按**本行**判。同类陷阱今天已出现两次
（① 用 helper 名判"有没有广播"，漏了 `drain_monster_ref_msgs` 的手写内联 fan-out；② 用"每次 recalc 都广播1+自1"归纳模板，被 `da` 实测打掉）。
**判据要对齐行为，不要对齐实现形态/标识符。**

**回查结果（批 1–3 共 75 行）**：
- **本行 ident 就是 657 的行：5 行**——`lib.rs:2989`（`apply_pending_level_up`）、`:3213`（`apply_gm_use_item_write`）、`:5544`（`handle_bag_cmd_with_magic`）、`:11257`（`send_charstatuschanged_self_and_observers`）、`:11294`（`broadcast_charstatuschanged_except_self` 本体，投递点）；
- **函数内有 657、但本行 ident ≠ 657 的：24 行**——这些行在批 1–3 的"657 列"应按**函数级**读，不能当作该行发 657：
  4156(handle_inbound_cmd,100)、4253(handle_inbound_cmd,待定)、4363(handle_inbound_cmd,767)、4469(handle_inbound_cmd,待定)、
5361(handle_bag_cmd_with_magic,200)、5376(…,待定)、5386(…,待定)、5417(…,203)、5436(…,752)、5448(…,52)、
7561(handle_shop_cmd_inner,待定)、7649(…)、7689(644)、7767(…)、7960(…)、8065(…)、8256(…)、
10601(emit_eat_notices,待定)、11089(handle_eat_cmd,待定)、11105(…,53)；
- 其中 11 行 ident 已解析成**其它帧**（100/767/200/203/752/52/644/53…），13 行为待定（不排除，但未证实）。

**对最终统计的影响**：`ident 含 657` 的站点点数不变（6 个标识 → 5 个真站点 + 1 个 helper 本体）；
但"函数级 657"**不能**替换成"该行是 657 站点"。后续批次只按**本行 ident** 记 657，函数级证据另列"函数内 657 在别行"。

## 批 4（第 76–100 / 124 行；树 `cc62ee05e`；行级口径）

| file:line | 函数〔§13 站点〕 | SM ident（可见性） | 本行是 657？ | 函数内 657 在别行（行号） |
|---|---|---|---|---|
| lib.rs:19297 | drain_combat_downlink | 待定 | 否 | 无 |
| lib.rs:19340 | drain_combat_downlink | 44 | 否 | 无 |
| lib.rs:19444 | drain_levelup_healthspell_with_magic | 待定 | 否 | 是：函数内 657 在 19430 |
| lib.rs:19479 | drain_levelup_healthspell_with_magic | 待定 | 否 | 是：函数内 657 在 19430 |
| lib.rs:19506 | send_levelup_frames | 待定 | 否 | 无 |
| lib.rs:19823 | flush_healthspell_slots | 待定 | 否 | 无 |
| lib.rs:19843 | flush_healthspell_slots | 待定 | 否 | 无 |
| lib.rs:20019 | drain_stamina | 待定 | 否 | 无 |
| lib.rs:20044 | drain_stamina | 待定 | 否 | 无 |
| lib.rs:20443 | broadcast_healthspellchanged | 待定 | 否 | 无 |
| lib.rs:20672 | drain_attack_weapon_wear | 待定 | 否 | 无 |
| lib.rs:21162 | send_guild_notices | 待定 | 否 | 无 |
| lib.rs:21357 | drain_kicks | 528 | 否 | 无 |
| lib.rs:21482 | handle_kick_account | 100 | 否 | 无 |
| lib.rs:22138 | apply_pending_gm_target_ops 〔#11/#12〕 | 待定 | 否 | 无 |
| lib.rs:22163 | apply_pending_gm_target_ops 〔#11/#12〕 | 27 | 否 | 无 |
| lib.rs:22347 | apply_pending_gm_target_ops 〔#11/#12〕 | 212 | 否 | 无 |
| lib.rs:22431 | apply_pending_gm_target_ops 〔#11/#12〕 | 待定 | 否 | 无 |
| lib.rs:22869 | apply_pending_gm_m_commands | 待定 | 否 | 无 |
| lib.rs:22923 | apply_pending_gm_m_commands | 待定 | 否 | 无 |
| lib.rs:23283 | apply_pending_gm_guild_commands | 750 | 否 | 无 |
| lib.rs:23298 | apply_pending_gm_guild_commands | 42 | 否 | 无 |
| lib.rs:23394 | drain_script_gm_pendings | 待定 | 否 | 无 |
| lib.rs:23409 | drain_script_gm_pendings | 待定 | 否 | 无 |
| lib.rs:23718 | execute_admin_gm_command | 213 | 否 | 无 |

### helper 本体（非站点，不得进缺口/已接栏）

- `lib.rs:11257 send_charstatuschanged_self_and_observers` —— **helper 本体**：发 1 条自己 + 调广播；
- `lib.rs:11294 broadcast_charstatuschanged_except_self` —— **helper 本体**：逐收件人广播、显式跳过自己；调用方（:4185/:5442/:10899/:18119 等）才是站点。

### 注释与实现不一致（单独记录，交 `2f`）

- `lib.rs:11269`（`broadcast_charstatuschanged_except_self` 的文档注释）："自己那两条（`SendRefMsg` 回环 + `SendUpdateMsg`）由调用方按发送序放进 `out`，本函数跳过自己"
  —— 但调用方 `send_charstatuschanged_self_and_observers`（`:11257`）实际只发 **1 条自己**（`:11252-11262`）。
  **注释与实现不一致**（"两条"应为"一条"或需说明 dedup），会误导后续接线。

## 批 5（第 101–124 / 124 行；树 `3df3b0202`，与 `cc62ee05e` 的 lib.rs 无差异；行级口径）

| file:line | 函数〔§13 站点〕 | SM ident（可见性） | 本行是 657？ | 函数内 657 在别行 |
|---|---|---|---|---|
| lib.rs:23913 | drain_reconnects | 802 | 否 | 无 |
| lib.rs:24655 | drain_monster_ref_msgs | 待定 | 否 | 是：函数内 657 在 24664 |
| lib.rs:24682 | drain_monster_ref_msgs | 657 | 是 | — |
| lib.rs:24847 | drain_monster_ref_msgs | 待定 | 否 | 是：函数内 657 在 24664 |
| lib.rs:25107 | drain_player_need_recheck_with_magic 〔#13〕 | 622 | 否 | 无 |
| lib.rs:25113 | drain_player_need_recheck_with_magic 〔#13〕 | 622 | 否 | 无 |
| lib.rs:25505 | flush_run_frames | 100, 642, 708 | 否 | 无 |
| lib.rs:25522 | flush_run_frames | 待定 | 否 | 无 |
| lib.rs:25686 | drain_player_game_gold | 653 | 否 | 无 |
| lib.rs:25999 | drain_player_revival_with_magic 〔#15〕 | 待定 | 否 | 无 |
| lib.rs:26323 | drain_run_state_expiries | 100 | 否 | 无 |
| lib.rs:28572 | sim_loop | 待定 | 否 | 是：函数内 657 在 30450 |
| lib.rs:28593 | sim_loop | 待定 | 否 | 是：函数内 657 在 30450 |
| lib.rs:28727 | sim_loop | 待定 | 否 | 是：函数内 657 在 30450 |
| lib.rs:29584 | sim_loop | 待定 | 否 | 是：函数内 657 在 30450 |
| lib.rs:30667 | sim_loop | 待定 | 否 | 是：函数内 657 在 30450 |
| lib.rs:30970 | sim_loop | 213 | 否 | 是：函数内 657 在 30450 |
| lib.rs:31264 | sim_loop | 213 | 否 | 是：函数内 657 在 30450 |
| lib.rs:31280 | sim_loop | 213 | 否 | 是：函数内 657 在 30450 |
| lib.rs:31624 | sim_loop | 766 | 否 | 是：函数内 657 在 30450 |
| lib.rs:37080 | tombstone_does_not_touch_live_socket | 待定 | 否 | 无 |
| lib.rs:49033 | say | 待定 | 否 | 无 |
| lib.rs:49108 | say | 待定 | 否 | 无 |
| lib.rs:54177 | at_command_line_produces_no_chat_frame | 待定 | 否 | 无 |

## 最终统计（124 行）

- **本行 ident 含 657：6 行** —— `lib.rs:``2989`, `3213`, `5544`, `11257`, `11294`, `24682`。
  其中 **真站点 4 个**（`apply_pending_level_up`、`apply_gm_use_item_write`、`handle_bag_cmd_with_magic`、`drain_monster_ref_msgs` 内联 fan-out），
  **helper 本体 2 个**（`send_charstatuschanged_self_and_observers`、`broadcast_charstatuschanged_except_self`，非站点）。
- **ident 待定（别名/helper 返回值）：71 行** —— 不排除 657，但未证实；不并入"否"。
- **口径：下界 6 / 上界 77**（"本行确定发 657"到"本行可能发 657"）。
- 4 个真站点**全部**是"自通知 + 观察者"（3 个经 helper、1 个内联逐人重编码）。

## §13/§14 12 站点 → 行号对照（接线后回归索引）

- **#1**（apply_pending_level_up）：`lib.rs:2989`
- **#11/#12**（apply_pending_gm_target_ops）：`lib.rs:22138`, `lib.rs:22163`, `lib.rs:22347`, `lib.rs:22431`
- **#13**（drain_player_need_recheck_with_magic）：`lib.rs:25107`, `lib.rs:25113`
- **#15**（drain_player_revival_with_magic）：`lib.rs:25999`
- **#2**（apply_gm_use_item_write）：`lib.rs:3213`
- **#3**（handle_inbound_cmd）：`lib.rs:4156`, `lib.rs:4253`, `lib.rs:4363`, `lib.rs:4469`
- **#4**（handle_bag_cmd_with_magic）：`lib.rs:5361`, `lib.rs:5376`, `lib.rs:5386`, `lib.rs:5417`, `lib.rs:5436`, `lib.rs:5448`, `lib.rs:5544`
- **#5**（handle_shop_cmd_inner）：`lib.rs:7561`, `lib.rs:7649`, `lib.rs:7689`, `lib.rs:7767`, `lib.rs:7960`, `lib.rs:8065`, `lib.rs:8256`
- **#9**（drain_buff_downlink）：`lib.rs:18783`, `lib.rs:18822`, `lib.rs:18862`

> 其余 §13 站点（#6/#8/#10 等）在 2f 卡上未给函数名或已转 `da`，本表按函数名匹配，未匹配到的站点无行号。
