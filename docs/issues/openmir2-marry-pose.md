# openmir2-marry-pose — 婚姻（月老）流程生产可达 + #7 登录配偶/师徒提示

> 状态：**实现完成，待编译窗口出红→绿证据**（2026-12-05）。代码与用例已写、`rustfmt` 解析通过，
> 尚未编译（总监未放窗口；按令「放窗口之前不起任何编译」）。
> 车道：`.worktrees/marry-pose`，分支 `card/marry-pose`（principal `openmir2-2e` 的车道镜像；本卡作者
> 会话 principal 见提交签名）。
> 判据分级：**L**（纯文案/状态接线，无 RNG 站点、无落库编码、无时序门；真机对拍不适用）。
> 关联：工作令 `E:/OPC/docs/handoffs/server-g2-impl-order-20261205.md` §S2；上游卡
> `openmir2-string-template-delphi-followups`（婚礼 10 行「生产不可达」登记 + T-306…T-313）；
> 台账 `mir2-rs/tests/parity/coverage/script_host_noop_audit.json`。

## 0. 背景与目标

`MARRY`/`UNMARRY` 脚本动作在 `crates/script` 引擎里早已实现，但生产 `NpcPlayer`
（`bins/game-svr/src/npc.rs` 的 `impl ScriptPlayer`）没有覆写任何一个婚姻缝：
`pose()` 恒 `None` ⇒ `ActionOfMarry` 首门即走 `@MarryCheckDir` 返回；`set_dear_name` 等
也恒 no-op。结果：月老 NPC（`Envir/Market_Def/封魔谷/月老-M101.txt`）能对话、能走到
`@StartMarry`/`@RevMarry`，但**婚礼流程在动作层直接短路**，`String.conf` 的 10 行婚嫁模板
（T-306…T-313）全部生产不可达。

本卡把 oracle 的婚姻/师徒字段与动作接到生产：

1. `NpcPlayer` 覆写 20 个婚姻缝（台账 22 行翻 `safe/overridden`，见 §6）；
2. 命令入口快照 `GetPoseCreate()`（宿主拿不到别的会话的 `&mut`，脚本侧是快照）；
3. 脚本对**其它会话/世界**的写走有序效应队列，在发送者帧队列 flush 之后按动作序落地
   （含 `pose` 标签脚本递归，与 oracle 的 per-recipient `MsgQueue` 同结构）；
4. #7 登录尾段 `CheckMarry()` / `CheckMaster()`（`src/M2Server/Player/PlayObject.cs:1443-1447`）——只做
   **已有记录的提示/绑定**；师徒关系的**建立**仍不可达（P11，见 §5）；
5. `MakeGhost()` 配偶段（下线红字 + 清双方 `DearHuman`）；
6. `RefShowName()`：展示名重算 + 同屏 `SM_USERNAME(42)`；
7. 存档三字段回写/装载（`DearName`/`MasterName`/`IsMaster`）；
8. `strings.rs` 新增 oracle 同源 Key 18 个（`src/Modules/SystemModule/MessageSettings.cs:155-181`），
   两臂语义（`string.Format` / `.Replace`）逐键对照（§3）。

## 1. 写集（实际改动）

| 文件 | 改动 |
| --- | --- |
| `mir2-rs/crates/script/src/engine/mod.rs` | `ScriptPlayer` 新增 3 个缺省空 hook：`bind_dear_human`（`:779`）、`bind_pose_dear_human`（`:792`）、`clear_force_un_marry_dear`（`:807`） |
| `mir2-rs/crates/script/src/engine/actions.rs` | `RESPONSEMARRY OK` 支补 `bind_dear_human`/`bind_pose_dear_human`（`src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:3309/3311`）；`FORCE` 支补 `clear_force_un_marry_dear`（`:3663-3682`） |
| `mir2-rs/crates/script/tests/engine_tests.rs` | `MockPlayer` 计数 + 用例 `marry_response_ok_binds_dear_human_only_on_success`（拒绝不绑、OK 各绑一次、UNMARRY 不清引用——`:3634-3641` 口径） |
| `mir2-rs/bins/game-svr/src/npc.rs` | `PoseHostPlayer`/`MarryEffect`/`MarryOp`；`NpcPlayer` 20 项婚姻覆写（见 §2） |
| `mir2-rs/bins/game-svr/src/strings.rs` | 18 个 `[String]` 键 + `format_dotnet`（`{n}` 最小 `string.Format` 等价）+ `marry_pose_format_arm_tests` |
| `mir2-rs/bins/game-svr/src/lib.rs` | `DeferredSend::Marry`/`MarryDeferred`/`ShopSession` 5 字段；`run_merchant_goto` 播种与写回；`push_marry_deferred`/`apply_marry_deferred`/`apply_marry_effects`/`run_pose_label`；`login_check_marry`/`login_check_master`/`notify_spouse_on_leave`/`get_play_object_id`；`pose_host_snapshot`；`drain_show_name_refresh`（`26003`，sim 循环 `HostMarryShowName` 段）；存档回写、登录 `master_name` 装载（`session_ground_from_login`）、登录 Ok 尾段调用、区 0 `Closed` 臂配偶通知 |
| `mir2-rs/tests/parity/coverage/script_host_noop_audit.json` / `.py` | 22 行翻 `safe/overridden` + 3 行新增（`bind_dear_human`/`bind_pose_dear_human`/`clear_force_un_marry_dear`）；计数 171/168/3（safe 96 / needs_card 73 / covered 2；safe_kind overridden 93 / equivalent 2 / approximation 1） |
| 白名单 | T-306…T-313 各行加 2026-12-05 订正（可达性恢复）；新增 T-319（pose 侧标签执行点，见 §4.3） |

未改：`handle_hit_cmd`/战斗、聊天、`world.rs`（别车道写集）。

## 2. oracle 接缝表（逐条）

| 缝 | oracle | 生产实现 |
| --- | --- | --- |
| `pose()`/`pose_actor_id`/`pose_dear_name` | `BaseObject.GetPoseCreate()`（`src/M2Server/Actor/BaseObject.cs:1253-1263`） | `handle_shop_cmd_inner`/`handle_click_npc_cmd` 在取 `sessions.get_mut` **之前**算 `pose_host_snapshot`（前方格首个 `!Ghost && !Death`，`is_mutual` = 对方也面朝自己），存 `ShopSession.pose_host`，`run_merchant_goto` 灌进 `NpcPlayer` |
| `gender`/`dear_name`/`master_name`/`is_master` | `src/M2Server/Player/PlayObject.cs:26/645/674`、`src/GameSrv/Word/WorldServer.cs:1134-1136` | 读 `SessionGround.gm`（`GmSession`）；登录装载含 `master_name`（补装载面） |
| `set_dear_name`/`set_pose_dear_name` | `src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:3313/3315/3654-3655` | 自方写 `NpcPlayer.dear_name` + 脚本尾写回 `gm.dear_name`；对方入队 `SetDearName` |
| `is_start_marry`/`set_is_start_marry`/`set_pose_is_start_marry` | `src/M2Server/Player/PlayObject.cs:709`、`src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:3254-3255/3306-3307` | 自方 `ShopSession.is_start_marry`；对方入队 `SetIsStartMarry`（目标在线即补建会话条目） |
| `is_start_un_marry` 三件 | `src/M2Server/Player/PlayObject.cs:711`、`:3619-3648` | 同上（`SetIsStartUnMarry`） |
| `inc_marry_count`/`inc_pose_marry_count` | `src/M2Server/Player/PlayObject.cs:674`（`byte`）、`:3640/3642` | 自方 `wrapping_add`；对方入队 `IncMarryCount` |
| `bind_dear_human`/`bind_pose_dear_human` | `src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:3309/3311` | 入队 `BindDearHuman{counterpart}` ⇒ 宿主写 `Entity.pvp_state.dear_human`（`combat.rs:505/625` 的 HAM_DEAR 读它） |
| `ref_show_name`/`pose_ref_show_name` | `src/M2Server/Actor/BaseObject.cs:1174-1177` | 入队 `RefShowName` ⇒ 置 `pending_show_name_refresh`，sim 循环 `drain_show_name_refresh` 重算 `GetShowName()` + 同屏 42 |
| `pose_goto_label` | `src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:3239/3286/3305/3321/3619/3648`（`GotoLable(poseHuman, label, false)`） | 入队 `GotoLabel`；命令尾 `run_pose_label` 用**同一**商人脚本给对方跑该标签（偏差 §4.3 / T-319） |
| `clear_force_un_marry_dear` | `src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:3663-3682`（FORCE 支 `GetPlayObject(DearName)`） | 入队三条按名效应（`SetDearName("")`/`IncMarryCount`/`RefShowName`）；离线 ⇒ 丢弃（oracle 的 `UnMarry.txt` 追加整段被注释） |
| 登录 `CheckMarry` | `src/M2Server/Player/PlayObject.Base.cs:2884-2948`，调用点 `src/M2Server/Player/PlayObject.cs:1443-1447` | `login_check_marry`（`login_check_marry`（`lib.rs` 符号锚））：配偶在线 ⇒ 双方蓝字 + `DearHuman.DearHuman = this`；离线 ⇒ 单条红字 |
| 登录 `CheckMaster` 通知段 | `src/M2Server/Player/PlayObject.Base.cs:3069-3111` | `login_check_master`（`login_check_master`（`lib.rs` 符号锚））：`IsMaster` 选 `MasterOnline*` / `MasterListOnline*`；离线红字。出师/名单支见 §5 |
| `MakeGhost` 配偶段 | `src/M2Server/Player/PlayObject.cs:3452-3475` | 区 0 `GateEvent::Closed` 臂在 `online_take` 之前 `notify_spouse_on_leave`（`notify_spouse_on_leave`（`lib.rs` 符号锚））：红字 + 双方 `dear_human = None` |
| 存档三字段 | `src/GameSrv/Word/WorldServer.cs:1289-1291`（`MakeSaveRcd`） | `build_save_record_with_map_name`：`master_name`/`is_master`/`dear_name` 取 `gm` 活值（空串落 `None`） |
| 登录装载 | `src/GameSrv/Word/WorldServer.cs:1134` | `session_ground_from_login`：`gm.master_name = d.master_name`（`from_character` 未收该字段） |

`GetPlayObject(name)`（`src/GameSrv/Word/WorldServer.cs:937-957`）等价 = `get_play_object_id`：`ChrName`
**OrdinalIgnoreCase** 首个、`!Ghost`；`IsPasswordLocked`/`ObMode`/`AdminMode` 三门本骨架无生产写点，
合取后仍是 `!Ghost` 一道门（登记）。

## 3. Format / Replace 两臂（18 个新键）

oracle 的两条臂**不同**，必须分开实现：

- **`string.Format` 臂**：`CheckMarry`/`CheckMaster` 的四组提示（`src/M2Server/Player/PlayObject.Base.cs:2895-3111`）。
  模板里的 `{n}` 被替换，`%d`/`%m`/`%s` **不是占位符**。实现 = `strings::format_dotnet`。
- **`.Replace` 臂**：`MakeGhost` 配偶段（`src/M2Server/Player/PlayObject.cs:3452-3475`）：`%d`→`DearName`、
  `%s`→`ChrName`、`%m`→`MapDesc`、`%x`/`%y`→坐标，**真替换**。

部署 `E:/MirServer/M2GameSvr/String.conf` 中 18 键**全部存在**（第 129-138、148-155 行），全部是
`%` 写法、**无 `{n}` 占位符** ⇒ 线上行为：

| 键（String.conf 行） | 部署模板 | Format 臂（登录提示，实际输出） |
| --- | --- | --- |
| `ForceUnMarryManLoginMsg`(129) | `你的老婆%d已经强行与你脱离了夫妻关系了!!!` | `%d` 字面（本卡不实现该支，见 §5） |
| `ForceUnMarryWoManLoginMsg`(130) | `你的老公%d已经强行与你脱离了夫妻关系了!!!` | 同上 |
| `ManLoginDearOnlineSelfMsg`(131) | `你的老婆%d当前位于:%m` | `你的老婆%d当前位于:%m`（原样） |
| `ManLoginDearOnlineDearMsg`(132) | `你的老公%s在:%m上线了!!!` | 原样 |
| `WoManLoginDearOnlineSelfMsg`(133) | `你的老公当前位于:%m` | 原样（无占位符，本来就不变） |
| `WoManLoginDearOnlineDearMsg`(134) | `你的老婆%s在:%m上线了!!!` | 原样 |
| `ManLoginDearNotOnlineMsg`(135) | `你的老婆现在不在线!!!` | 原样（该支不做 Format，直接发） |
| `WoManLoginDearNotOnlineMsg`(136) | `你的老公现在不在线!!!` | 原样 |
| `ManLongOutDearOnlineMsg`(137) | `你的老公在:%m下线了!!!` | **Replace 臂**：`%m`→地图描述（`%d/%s` 不出现则无替换） |
| `WoManLongOutDearOnlineMsg`(138) | `你的老婆在:%m下线了!!!` | 同上 |
| `MasterListOnlineSelfMsg`(148) | `你的师父%d当前位于%m` | 原样 |
| `MasterListOnlineMasterMsg`(149) | `你的徒弟%s在:%m上线了!!!` | 原样 |
| `MasterOnlineSelfMsg`(150) | `你的徒弟当前位于%m` | 原样 |
| `MasterOnlineMasterListMsg`(151) | `你的师父%s在:%m上线了!!!` | 原样 |
| `MasterLongOutMasterListOnlineMsg`(152) | `你的师父在:%m下线了!!!` | 本卡当时未接（MakeGhost 师徒段，T-168；**2026-12-20 已由 B2/B3 落地并退役，见下订正**） |
| `MasterListLongOutMasterOnlineMsg`(153) | `你的徒弟%s在:%m下线了!!!` | 同上 |
| `MasterListNotOnlineMsg`(154) | `你的师父现不在线!!!` | 原样 |
| `MasterNotOnlineMsg`(155) | `你的徒弟现不在线!!!` | 原样 |

**缺键行为**：`[String]` 段无该键 ⇒ 回落 C# 源码默认（`src/Modules/SystemModule/MessageSettings.cs:155-181`，`{0}` 写法，
Format 臂下会真替换）。与既有 40+ 个 `[String]` 键同口径（`strings.rs` 的 `Option` + `unwrap_or`）。
键名大小写不敏感（`ConfigFile` 段/键 `OrdinalIgnoreCase`）。

**牙**：`strings::marry_pose_format_arm_tests::format_dotnet_substitutes_braces_only`——同一函数对
`{0}` 替换、对 `%d` 原样（把替换扩成 `%` ⇒ 红）；生产侧 4 个用例各自用部署风格模板钉住两臂
（`login_check_marry_*` 用 Format 臂、`notify_spouse_on_leave_*` 用 Replace 臂）。

## 4. 效应队列（设计、执行点与偏差）

### 4.1 为什么不能当场写

oracle 动作里 `poseHuman.DearName = …`、`poseHuman.IsStartMarry = …` 写的是活 `PlayObject`；
本仓脚本执行者 `NpcPlayer` 是每次调用重建的快照，且宿主在 `handle_shop_cmd_inner` 里已经
`&mut sg` 借住了发送者会话，拿不到别的会话/`&mut World`。因此：

1. `NpcPlayer` 的对方侧 setter 只改快照 + 入队 `MarryEffect{target_chr, target_id, op}`；
2. `run_merchant_goto` 脚本尾把队列写回 `ShopSession.pending_marry`；
3. `push_marry_deferred` 在动作序处转成 `DeferredSend::Marry`（`@back` 第二轮继续 append）；
4. `handle_shop_cmd` 在**发送者帧队列 flush 之后、其它 deferred 之前**按序应用
   （`apply_marry_deferred`）；`pose` 标签脚本可能再产生效应 ⇒ 递归应用（深度 >2 丢弃并 WRN）。

序对齐依据：oracle 里收件人帧走 per-recipient `MsgQueue`（四叉堆 `(byte)RM_*`），发送者先 `Run`
排空、再做其它收件人的发送——本仓同构（`HandlerMsgQueue` + `DeferredSend`）。`@back` 两轮脚本
的效应批按动作序合并。

### 4.2 已登记的偏差（卡面口径）

| 偏差 | 说明 / 为什么可接受 |
| --- | --- |
| `GetPoseCreate()` 取命令入口快照（不是每步重读） | 同一 handler 内 oracle 也不会换对象（`ClientMerchantDlgSelect` 一次 `UserSelect`）；跨命令重算。脚本动作之间若有 `MAPMOVE` 换位，快照不跟——部署婚嫁动作无换位 |
| 效应在命令尾应用（oracle 在动作中） | 只影响同一 handler 内的时序，客户端可见结果（说词/广播帧/42）同序同文；见 T-319 |
| `pose` 标签脚本的 RNG 序 | oracle 立即跑，本仓延后到批应用 ⇒ 若标签脚本来抽数，共享 `world.rng` 的流位置会不同。部署 月老-M101 的 `@StartMarry`/`@RevMarry`/`@EndMarry` 只有 `CheckMarry`/`Goto`/`Break`/`Messagebox`/`Close`/说词，**无 `RANDOM*`** ⇒ 观察不到 |
| `GetChrColor` 未逐观察者重算（42 的 Param） | 用展示表缓存的 `name_color`（玩家恒 `PLAY_NAME_COLOR=255`）。PK/行会/攻城区重算属 `GetChrColor` 族（别卡范围），登记 |
| 区 k（非 0 区）不排 `HostMarryShowName` 段 | 展示表重算目前只在区 0 的 AOI_DOWNLINK 相位接线；区 k 的 `pending_show_name_refresh` 会跨 tick 蓄着（不影响区 0）。登记，接缝时按 `per-zone` 段补 |
| `CM_CLICKNPC`/`QFunction`/固定 NPC 漏斗不应用效应批 | 点击漏斗已装 `pose_host` 快照，但 `push_marry_deferred` 只在 `CM_MERCHANTDLGSELECT` 路径；月老流程全部走 dlgselect ⇒ 部署无差异。登记（将来给点击路径补同一循环即可） |
| 30s `DearHuman` 有效性复查（oracle `CheckDearHumanTick` 族）未建模 | 配偶下线由 `MakeGhost` 清引用；异常路径（对端进程崩溃不走 Closed）会留悬挂 id，`get_play_object_id` 解析不到即无动作（比 oracle 少一次清理）。登记 |
| `IsStartMarry` 等写回用「目标在线才建 `ShopSession` 条目」 | 目标必须在线（pose 存在即在线）；离线目标不建条目（oracle 的 `GetPlayObject` 为 null 时同样无写点） |

### 4.3 T-319：`pose` 侧标签执行点

- **oracle 调用点**：`src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:3239`（MARRY 开局 `GotoLable(poseHuman, "@StartMarry", false)`）、
  `:3286`（REQUESTMARRY `@RevMarry`）、`:3305`（RESPONSEMARRY OK `@EndMarry`）、`:3321`（拒绝 `@EndMarryFail`）、
  `:3619`（UNMARRY 开局 `@StartUnMarry`）、`:3648`（`@UnMarryEnd`）。触发条件 = 上述动作分支命中。
  oracle 在这些调用点**立即**用同一 `Merchant.ScriptList` 给对方玩家跑标签。
- **本仓**：`NpcPlayer::pose_goto_label` 入队 ⇒ `run_pose_label` 在 `handle_shop_cmd` 尾部、发送者帧
  flush 之后执行同一标签（对方自己的 `HandlerMsgQueue`，与 oracle per-recipient 队列同构）。
- **不可观测性**：差异只在服务器内部同一 handler 的调用时刻（毫秒级、不跨消息交错）；客户端收到的
  说词/广播/帧序与 oracle 相同。生产上无法从协议面测出该差异；可用 `MIR2_LOG_LEVEL=DBG` 的
  「婚姻 pose 标签」日志观察执行，或由单测 `handle_shop_cmd_marry_flow_end_to_end` 钉住顺序。
  RNG 面见 §4.2（部署婚嫁标签不抽数）。

## 5. 未实现 / 不可达登记（#7 边界）

| 项 | 状态 | 依据 |
| --- | --- | --- |
| `UnMarry.txt` 支（`src/M2Server/Player/PlayObject.Base.cs:2888-2915`） | 不可达，未实现 | 部署文件 0 字节；oracle 唯一写点（FORCE 离线追加）**整段被注释**（`src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:3675-3682`）⇒ 恒空 |
| `UnForceMasterList` 支（`:2954-2974`） | 当时登记不可达/未实现（**2026-12-20 B3 已落文件表装载并随 T-349 退役，见下订正**） | 部署无 `UnForceMasterList.txt`；`SaveUnForceMasterList` 函数体被注释（`src/M2Server/M2Share.cs:1240`）⇒ 运行期无写点 |
| `CheckMaster` 出师支（`:2976-3051`） | **当时登记：记录可达、本卡未实现**（**2026-12-20 已由 B2 落地出师支并随 T-168 退役，见下订正**） | 触发 = 徒弟记录（`MasterName` 非空、`!IsMaster`）登录且 `Abil.Level >= MasterOKLevel`（部署 30）。在线师父支要 `MasterHuman.MasterList`（对象引用，T-168）与师父侧 `MasterName` 清写；离线师父支要写 `UnMasterList.txt` 文件（新文件管理）。二者都超出 #7「登录提示」范围 ⇒ 当时交总监裁定是否另开卡（后续由 B2/B3 承接并已合 master） |
| `CheckMaster` 通知段的 `MasterHuman`/`MasterList` 引用链（`:3069-3111` 的 `MasterHuman.MasterHuman = this` 等） | 未建模（T-168；**2026-12-20 已由 B2 落地并退役，见下订正**） | 只做「按名解析 + 双方 sysmsg」；对象引用无对等物，引用链本身无客户端可见行为 |
| `MakeGhost` 师徒段（`src/M2Server/Player/PlayObject.cs:3476-3510`） | 未建模（T-168 同因；**2026-12-20 已由 B2/B3 落地并退役，见下订正**） | 只做配偶段 |
| 拜师/出师脚本动作的生产可达 | 不在本卡 | P11：`ActionOfMaster` 族未接 `NpcPlayer`；工作令明确「不为 #7 新开入口」 |
| 30s `DearHuman` 复查、`GetChrColor` 逐观察者、区 k 展示名段 | 见 §4.2 | — |

> **2026-12-20 后续注记**：`openmir2-masterlist-friend-gate` 的 B1（master `4c2ab9be4`，`d0087dbd0`）已落
> `MasterRelation` + `_guild_master` 纯逻辑与调用点透传（oracle 绑表/查表源见 `src/M2Server/Player/PlayObject.Base.cs:3069` 与 `src/M2Server/Player/PlayObject.cs:4230`）；运行时 `World::master_relation*` 接缝仍恒 NONE
> （在线绑表/`CheckMaster` 子集卡 `openmir2-masterlist-lifecycle-b2-20261220`，截至 base `4c2ab9be4` 在办、未合 master）。
> 上表 165-167 中 `UnForceMasterList`/`UnMasterList` **两文件表全量**当时由 B3 在办（**2026-12-21 订正：B3 已合 master**）；
> 出师支与在线 `MasterList`/`MasterHuman` 绑表当时由 B2 卡 `openmir2-masterlist-lifecycle-b2-20261220` 在办（**2026-12-21 订正：B2 已合 master `da6b87d47`，B3 已合 `c42abc2fe`**；`CheckMaster` 子集含出师支在线/离线支、内存态 `UnMasterList` 怪癖、credit/bonus/811、清名删表）；
> T-168 在线对象链由 B2 落、其余消费者当时留 B3（**2026-12-21 订正：B3 已落，T-168/T-349 均已退役，whitelist T-168/T-349 与 T-RESERVATIONS 均记已落地**）；上表保留为当时登记留痕。
>
> **2026-12-21 状态订正（base master `925004ad0`；docs-only）**：B2 `openmir2-masterlist-lifecycle-b2-20261220` 与 B3 `openmir2-masterlist-full-unmaster-b3-20261220` 均已合 master；whitelist T-168 已标 2026-12-20 已修/退役、T-349 亦已退役；T-RESERVATIONS T-168/T-349 均「已落地」。上表 102/165-167 与 2026-12-20 注记为当时留痕；现行以 `mir2-rs/tests/parity/whitelist.md` T-168/T-349 为准。

## 6. 台账（`script_host_noop_audit`）

22 行翻 `safe / safe_kind=overridden`（`gender`、`dear_name`、`master_name`、`is_master`、`pose`、
`pose_actor_id`、`pose_dear_name`、`is_start_marry`、`is_start_un_marry`、`ref_show_name`、
`set_dear_name`、`set_is_start_marry`、`set_is_start_un_marry`、`set_pose_dear_name`、
`set_pose_is_start_marry`、`set_pose_is_start_un_marry`、`inc_marry_count`、`inc_pose_marry_count`、
`pose_goto_label`、`pose_ref_show_name`），新增 3 行（`bind_dear_human`/`bind_pose_dear_human`/
`clear_force_un_marry_dear`）。计数：171 行 = ScriptPlayer 168 + ScriptNpc 3；safe 96 / needs_card 73 /
covered 2；safe_kind overridden 93 / equivalent 2 / approximation 1。

闸门 `python -I -B tests/parity/coverage/script_host_noop_audit.py check` 在本卡 head 上仍报 **11 处
pre-existing 红**（`space_move`、`send_update_item`、`set_use_item_desc`、`set_use_item_dura_max`、
`use_item_desc`、`use_item_dura`、`map_random_move`、`set_use_item_dura`、`use_item_dura_max`、
`use_item_std_item_present`（approximation）、`pose_actor_id`（oracle 行文本不匹配））——与本卡记录
的基线**逐项相同**，本卡新增红 = **0**。`pose_actor_id` 行是 pre-existing 文本口径问题（本卡只翻
`verdict` 不重写 oracle 文本），已在白名单/T 号之外单独登记于本卡（红线保留，不掩盖）。

## 7. 测试与变异牙（代码已写，等窗口跑红→绿）

用例都在生产函数上（不走 mock 替身）：`bins/game-svr/src/lib.rs` 的 `mod marry_pose_wiring`
（`mod marry_pose_wiring`（`lib.rs` 符号锚））+ `strings.rs::marry_pose_format_arm_tests` + `engine_tests.rs` 的绑定用例。

| 用例 | 断言要点 | 牙（删/改哪行 ⇒ 红） |
| --- | --- | --- |
| `format_dotnet_substitutes_braces_only` | `{n}` 替换、`%d` 原样、越界占位符保留 | 删替换支 / 把 `%` 当占位符 |
| `pose_snapshot_front_cell_mutual_and_session_fields` | 前方格、互指、对方 `gm` 字段、对方 `IsStartMarry`；背对/空格两支 | `is_mutual` 恒 true；删 `sessions` 读取 |
| `login_check_marry_online_format_arm_and_dear_human` | 双方各一条蓝字、Format 臂字面 `%d@%m`、`DearHuman` 绑定 | 换成 `.replace` 臂；删 `pvp_state_mut` 绑定 |
| `login_check_marry_offline_single_red_literal` | 单条红字、字面模板 | 色词改蓝 |
| `login_check_master_online_and_offline_branches` | `IsMaster` 两套模板 + 离线两支 | 两支对调 |
| `notify_spouse_on_leave_replace_arm_and_clears_dear_human` | Replace 臂替换结果、双方 `dear_human` 清空 | 删 `.replace`；删两处 `= None` |
| `marry_effects_apply_in_order_and_skip_offline_targets` | 五条效应逐项落地、离线目标不建条目、不产帧 | `entry().or_default()` 回退 `get_mut`；删 `BindDearHuman` 支 |
| `run_merchant_goto_marry_start_seeds_pose_and_queues_effects` | `pose_host` 播种、自方 `is_start_marry` 写回、效应批 `[GotoLabel, SetIsStartMarry]`、SAY 广播 | 删 `player.pose_host = …`；删写回 |
| `save_record_writes_marry_and_master_fields` | 三字段活值 + 空串 `None` | 删三行回写 |
| `drain_show_name_refresh_rewrites_display_and_sends_42` | 展示表重算覆写、`42` 尾 = 新名、含「的老公」段、两条帧 | 删 `d.show_name = …`；`dear_name` 传空 |
| `handle_shop_cmd_marry_flow_end_to_end` | dlgselect 三连（`@main`/`@ask`/`@ok`）：双方 `DearName`、双向 `DearHuman`、旗复位、双方待刷新 | 删 `apply_marry_deferred` 循环 / 删 `push_marry_deferred` |
| `engine_tests::marry_response_ok_binds_dear_human_only_on_success` | 拒绝 0 次、OK 各 1 次、UNMARRY 不清 | 删 `bind_*` 调用 |

**红→绿证据**（`CARGO_TARGET_DIR=E:/UserTemp/s2-marry-target`，`-j 4`；证据目录 `E:/UserTemp/marry-pose-evidence/`）：

| 轮 | 命令 | 三连（前 → 后） | 日志 |
| --- | --- | --- | --- |
| 首绿 | `cargo test -p game-svr --lib marry_pose` | 编译 6 错 → 全修 → **11 passed / 0 failed** | `mp-test4.log`（首跑）；`green-run.log`（还原后复跑 11 passed） |
| 红轮（12 处变异） | 同上 | **1 passed / 10 failed**（唯一存活 = `pose_snapshot…`，其牙见下行） | `red-run.log`；变异 diff `mutations.diff` |
| 快照牙 | 同上（`pose_snapshot_front_cell`） | **0 passed / 1 failed**（`is_mutual` 恒 false ⇒ 断言红） | `red-snapshot.log` |
| 引擎牙 | `cargo test -p mir2-script --test engine_tests marry_response_ok` | **0 passed / 1 failed**（删两个 `bind_*` 调用 ⇒ `left: 0 right: 1`） | `red-engine.log`；`mutation-engine.diff` |
| 还原复跑 | 两套 | **11 passed / 0 failed；1 passed / 0 failed**（工作区 sha256 见 `restored-sha256.txt`，`git status` 空） | `green-run.log`、`green-engine.log` |

## 8. 门禁与证据（回填区）

- `docs_anchor_gate.py --prose --base walgit/master`：**RC=0 GREEN**（检查 24 / 悬空 0 / 越界 0 / 符号缺失 0 / 高churn 0）。首版有 6 悬空 + 1 越界 + 3 高churn，均已改符号锚/仓库相对全路径（`src/M2Server/Actor/BaseObject.cs:1174-1177` 是 RefShowName 的正确锚）。
- `tools/whitelist/t_reservation_gate.py check`：**RC=0 GREEN**（rows=300 whitelist=300 live=92 landed=208 max=T-319）。
- `mir2-rs/tests/parity/m3/whitelist_anchor_gate.py check`：**RC=0 ALL PASS**（673 条锚）。
- `script_host_noop_audit.py check`：**11 处 pre-existing 红**（逐项同基线，见 §6），本卡新增 0。
- 编译/测试：已跑通，见 §7 红→绿表（11 passed 绿、红轮 1/10、两条单点牙、还原复跑绿）。首轮编译曾被宿主内存闸门杀过一次（**环境失败**，非代码红）；期间另修两轮编译错（`85c918422`/`61e8474e0`）与一处期望值订正（`7daacbbc4`，`%d` = 配偶名）。
- 证据目录 `E:/UserTemp/marry-pose-evidence/`：`green-run.log`、`green-engine.log`、`red-run.log`、`red-snapshot.log`、`red-engine.log`、`mutations.diff`、`mutation-engine.diff`、`restored-sha256.txt`、`docs-anchor-green.log`、`resv-green.log`、`wlane-green.log`、`audit.log`。

## 9. 未做清单（not-done）

1. 出师支（§5）——记录可达，需总监裁定是否另开卡（涉及 `UnMasterList.txt` 与 credit/bonus 落点）。
2. `MakeGhost` 师徒段 + `MasterHuman/MasterList` 引用链（T-168；**2026-12-20 已由 B2/B3 落地并退役，见 §5 订正**）。
3. `GetChrColor` 逐观察者重算（42 的 Param 恒用展示表缓存色）。
4. 区 k 的 `HostMarryShowName` 段。
5. 点击漏斗/QFunction/固定 NPC 路径的效应批应用（部署月老流程不受影响）。
6. 30s `DearHuman` 有效性复查。
7. 真机对拍（L 级不适用；如需窗口对拍由总监排）。
