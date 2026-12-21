# openmir2-string-template-delphi-followups — `String.conf` 占位符语义跟进

> 状态：**已合并 master**（2026-12-05，openmir2-1e；总监 opc-fb 裁定）。
> 合并记录：车道头 `0c00069edb91d050680eb9ea55f81015928eb1d6` 由总监快进进 master（2026-12-05 09:56，
> 推 walgit 与 origin），合并前总监在最终头的游离 worktree 上独立复核通过；该头的 release exe 已冻结并在现网运行。
> 车道：`.worktrees/string-template-delphi-followups`，分支 `card/string-template-delphi-followups`。
> 先在现网线 `778cb7238`（现网 rev `294920562` + 头顶名字卡）上写好，2026-12-05 rebase 到头顶名字卡的
> 合并提交 `03283f033`（= 该卡进 master 之后的 master）之上——进 master 的是基于 master 的树。
> 现网线上的原始提交留在 reflog，以后要给现网栈单独叠加时可据此重建。
> 白名单：D-22 扩写（覆盖面 ② 喊话两道门）、B-119、T-302 … T-315（`mir2-rs/tests/parity/whitelist.md`）。

## 1. 裁定（总监 2026-12-05）

| 项 | 裁定 |
| --- | --- |
| (a) 婚礼两行 | **修，不带开关**。Rust 独有的引擎层缺陷；修完回到 oracle 配现网配置（也是原版）。先红后绿，断言落在脚本引擎接缝（引擎层动作函数的输出）。同时在卡面登记事实「这两行生产不可达：`NpcPlayer` 未覆写 `pose()`，`MARRY` 动作提前返回」——登记的是事实，不是豁免 |
| (b) 喊话两道门 | **并入同一个开关** `MIR2_NAME_TEMPLATE_FORMAT`。`delphi` 模式下 `%d` 按整数替换；默认逐字节不变；D-22 扩写覆盖面与改前 / 改后；两条都有帧级牙和双向变异 |
| (c) 两处前提不实的登记 | 订正，纯文档 |
| (d) 未实现 27 行、死配置 8 行 | 不动；普查文档留档入仓 |
| 14 行在案核查 | 新 T 号登记放进本卡（T-302 … T-315，逐行一条） |
| 交付 | 车道 head、五门禁 rc 与计数、release exe 放车道自己的 `CARGO_TARGET_DIR` 留着不删；**现网栈本轮不重启** |

## 2. 普查：现网 `String.conf` 的占位符语义（Delphi `%` vs C# `{0}`）

输入：现网 `E:\MirServer\M2GameSvr\String.conf`（12943 B / 308 行；`[String]` 段 = 第 1–284 行；全文无注释行，
含 `%` 的 65 行全部生效）。代码口径：oracle `src/`（冻结面）与车道基线 `778cb7238` 的 `mir2-rs/`。
原版：`MirServer-Delphi/EM2Engine`（`M2Share.pas` 内置模板；`ObjBase.pas` / `ObjNpc.pas` / `UsrEngn.pas` 调用点）。

### 2.1 结论

1. 现网 `String.conf` 含 `%` 的行共 **65**，其中含 `%s` 的 **30**。
2. **原版 Delphi 的内置模板本身就是 `%` 写法**（`M2Share.pas`：`g_sJoinGroup = '%s 已加入小组.'`、
   `g_sDefenceUpTime = '防御力增加%d秒'`、`g_sYouKilledByMsg = '你被%s杀害了！！！'` …），调用用 `format()`
   或 `AnsiReplaceText` 链。配上这份配置，**原版处处替换成功**。
3. **C# 移植把内置默认值改写成了 `{0}`**（`src/Modules/SystemModule/MessageSettings.cs`），消费分两种：
   `Format` / `string.Format`（只认花括号）与 `.Replace("%x", …)` 链。现网配置一覆盖，前者丢替换：
   **65 行里 44 行在 oracle 上露出字面占位符**（30 行 `%s` 里占 22 行）；`Replace` 链 13 行正常；
   8 行 C# 无消费者（死配置）。
4. **Rust 现网玩家能看到字面占位符的只有 2 行**：喊话两道门（第 244 行 `YouNeedLevelSendMsg`、第 246 行
   `YouCanSendCyCyLaterMsg`）——Rust 读部署模板并复刻花括号语义 ⇒ 字面 `%d`。触发：等级 ≤ 34
   （现网 `Server.conf` 的 `CanShoutMsgLevel=34`）用 `!`；10 秒内第二次 `!`。成功喊话在 oracle 与 Rust
   都是零帧（白名单 T-118 的 NRE 1:1 搬运），所以喊话的可见面几乎只剩这两条提示。
5. Rust 侧 65 行的分布：**线上字面 2**（244、246，本卡并入开关）+ **线上真名 / 真值 4**（174、175、187、213；
   = 原版，与 oracle 配现网配置不同）+ **生产不可达 12**（婚礼 10 行：119–122、123、124、125–128；
   脚本改 HP / MP 2 行：239、240）+ `Replace` 链一致 7 + 未实现 27 + 头顶名字 D-22 5 + 死配置 8。
6. **生产不可达的依据**：生产适配层 `NpcPlayer`（`mir2-rs/bins/game-svr/src/npc.rs` 的 `ScriptPlayer`
   实现）没有覆写 `pose()`（trait 缺省恒 `None`）⇒ `MARRY` 动作进函数即走 `@MarryCheckDir` 返回，后面所有
   分支（含曾露出 `{0}` 的两行）到不了；`CHANGEHUMANHP` / `CHANGEHUMANMP` 的提示受
   `config_show_script_action_msg()` 门控，适配层未覆写（缺省 false）⇒ 不发。登记的是事实，不是豁免：
   婚礼两行仍在本卡修（接 `pose` 缝的卡一到就会露出来）。

### 2.2 含 `%s` 的 30 行逐条

缩写：**F** = `Format` / `string.Format`（`src/M2Server/Actor/BaseObject.cs` 的 `Format`，只认 `{0}`）；
**R** = `.Replace` 链；**字面** = 占位符原样出现在玩家屏幕上。「oracle+现网」= C# 读到现网模板后的实际输出；
「原版」= Delphi 配同一份配置。

| # | 行 | 键 | C# 消费点 | oracle+现网 | 原版 Delphi | Rust 现状（车道基线） | 玩家可见条件（Rust 现网） |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 113 | PasswordNotSetMsg | 仅注释行（`src/M2Server/Player/PlayObject.cs:1473`） | 不出现 | `format`（`ObjBase.pas` 第 14942 行） | 不读该键 | 不可见（死配置） |
| 2 | 114 | NotPasswordProtectMode | 仅注释行（`src/M2Server/Player/PlayObject.cs:1477`） | 不出现 | `format`（同文件第 14945 行） | 不读该键 | 不可见（死配置） |
| 3 | 119 | StartMarryManMsg | F（`src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:3242`，全服 Say 广播） | 字面 | R（`ObjNpc.pas` 第 3469 行） | 引擎层写死真名（`mir2-rs/crates/script/src/engine/actions.rs` 的 `action_of_marry`）；生产不可达 | 不可见 |
| 4 | 120 | StartMarryWoManMsg | F（同文件第 3249 行） | 字面 | R（同文件第 3478 行） | 引擎层写死真名（男女共用男版文案 = C# 缺省模板）；生产不可达 | 不可见 |
| 5 | 121 | StartMarryManAskQuestionMsg | F（同文件第 3244 行） | 字面 | R（同文件第 3473 行） | 引擎层写死真名；生产不可达 | 不可见 |
| 6 | 122 | StartMarryWoManAskQuestionMsg | F（同文件第 3251 行） | 字面 | R（同文件第 3482 行） | 引擎层写死真名（同 #5）；生产不可达 | 不可见 |
| 7 | 123 | MarryManAnswerQuestionMsg | R 链（同文件第 3277 行起：`%n` / `%s` / `%d`） | **正常** | R（`ObjNpc.pas` 第 3502 行） | 改前引擎层字面 `[{0}]: 我愿意!!!，{1} 小姐…`；**本卡修**为 oracle 配现网配置的输出 | 不可见（生产不可达） |
| 8 | 124 | MarryManAskQuestionMsg | R 链（同文件第 3281 行起） | **正常** | R（`ObjNpc.pas` 第 3506 行） | 改前引擎层字面 `[{0}]: {1} 你愿意嫁给 {2} 先生…`；**本卡修** | 不可见（生产不可达） |
| 9 | 125 | MarryWoManAnswerQuestionMsg | F（同文件第 3300 行） | 字面 | R（`ObjNpc.pas` 第 3520 行） | 引擎层写死真名；生产不可达 | 不可见 |
| 10 | 126 | MarryWoManGetMarryMsg | F（同文件第 3302 行） | 字面 | R（`ObjNpc.pas` 第 3524 行） | 引擎层写死真名（男女次序照 C# 缺省模板）；生产不可达 | 不可见 |
| 11 | 127 | MarryWoManDenyMsg | F（同文件第 3324 行） | 字面 | R（`ObjNpc.pas` 第 3545 行） | 引擎层写死真名；生产不可达 | 不可见 |
| 12 | 132 | ManLoginDearOnlineDearMsg | F（`src/M2Server/Player/PlayObject.Base.cs:2926`） | 字面（`你的老公%s在:%m上线了!!!`） | R 链（`ObjBase.pas` 第 24100 行起） | 未实现（无该消息；白名单 T-167 配偶在线态未接线） | 不可见 |
| 13 | 134 | WoManLoginDearOnlineDearMsg | F（同文件第 2933 行） | 字面 | R 链（`ObjBase.pas` 第 24114 行起） | 未实现 | 不可见 |
| 14 | 149 | MasterListOnlineMasterMsg | F（同文件第 3096 行） | 字面（`你的徒弟%s在:%m上线了!!!`） | R 链（`ObjBase.pas` 第 24299 行起） | 未实现（白名单 T-168 师徒在线列表未接线；**2026-12-20 B2/B3 已落地、T-168 已退役，见文末订正**） | 不可见 |
| 15 | 151 | MasterOnlineMasterListMsg | F（同文件第 3073 行） | 字面 | R 链（`ObjBase.pas` 第 24271 行起） | 未实现（**2026-12-20 B2/B3 已落地、T-168 已退役，见文末订正**） | 不可见 |
| 16 | 153 | MasterListLongOutMasterOnlineMsg | R 链（`src/M2Server/Player/PlayObject.cs:3497`） | **正常** | R 链（`ObjBase.pas` 第 24360 行起） | 未实现（下线提示；**2026-12-20 B2/B3 已落地、T-168 已退役，见文末订正**） | 不可见 |
| 17 | 166 | NPCSayUnMasterOKMsg | F（`src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:4381`，全服 Say 广播） | 字面 | R（`ObjNpc.pas` 第 11469 行） | 未实现（全树无该文案） | 不可见 |
| 18 | 167 | NPCSayForceUnMasterMsg | F（同文件第 4403 行，全服 Say 广播） | 字面 | R（`ObjNpc.pas` 第 11490 行） | 未实现 | 不可见 |
| 19 | 187 | JoinGroupMsg | F（`src/M2Server/Player/PlayObject.Base.cs:2421`，组内消息） | 字面（`%s 已加入小组.`） | `format`（`ObjBase.pas` 第 21973 行） | 源码缺省 `{0} 已加入小组.` + 真名（`mir2-rs/crates/world-bevy/src/party.rs`）；线上可达（T-304） | 入组时组内可见；Rust 显示真名 |
| 20 | 212 | TheMapDisableMove | F（`src/Modules/GameCommand/Commands/MapMoveCommand.cs:40`、`src/Modules/GameCommand/Commands/PositionMoveCommand.cs:52`） | 字面（`地图%s(%s)不允许传送!!!`） | `format`（`ObjBase.pas` 第 11860 / 11890 行） | 未读该键 | 不可见 |
| 21 | 213 | TheMapNotFound | F（`src/Modules/GameCommand/Commands/MapMoveCommand.cs:30`） | 字面（`%s 此地图号不存在!!!`） | `format`（`ObjBase.pas` 第 11853 行） | 写死真图号（`mir2-rs/bins/game-svr/src/gmcmd.rs` 的 `map_move`）；线上可达（T-305） | `@f <错图号>`；Rust 显示真图号 |
| 22–26 | 228–232 | RankLevelName / ManDearName / WoManDearName / MasterName / NoMasterName | F（`src/M2Server/Player/PlayObject.cs:3359` 起，`GetShowName`） | 字面（`%s`） | `format`（`ObjBase.pas` 的 `GetShowName`） | **D-22 开关**（头顶名字卡，已上线） | 每个玩家；默认字面，`delphi` 真名 |
| 27 | 249 | YouKilledByMsg | F（`src/M2Server/Player/PlayObject.Base.cs:1248`、`src/M2Server/Player/PlayObject.cs:1732`） | 字面（`你被%s杀害了!!!`） | `format`（`ObjBase.pas` 第 19020 / 19187 行） | 未实现（全树无该文案） | 不可见 |
| 28 | 270 | DropItemHint | C# 无引用（连装载都没有） | — | 无调用点 | 不读该键 | 死配置 |
| 29 | 281 | JuLingZhuExpFull | C# 无引用 | — | 无调用点 | 不读该键 | 死配置 |
| 30 | 284 | PasswordProtectMode | C# 无引用 | — | 无调用点 | 不读该键 | 死配置 |

小计：oracle 字面 22（#3–6、#9–15、#17–21、#22–26、#27）；oracle 正常 3（#7、#8、#16）；死配置 5（#1、#2、#28–30）。

### 2.3 其余 35 行（含 `%d` / `%m` / `%n` / `%c` / `%g` 等，不含 `%s`）

| 归类 | 行 | 说明 |
| --- | --- | --- |
| F ⇒ oracle 字面；**Rust 复刻字面 `%d`（本卡并入开关）** | **244、246** | 喊话两道门：`mir2-rs/bins/game-svr/src/lib.rs` 的 `handle_local_shout` 经 `chat::format_int`（只换 `{0}`）。**Rust 线上可见** |
| F ⇒ oracle 字面；Rust 写死真值（线上可见，= 原版） | 174、175 | 防御 / 魔御 buff 秒数（`handle_spell_cmd_with_magic` 的 buff 应用事件；T-302 / T-303） |
| F ⇒ oracle 字面；Rust 引擎层写死真值、**生产不可达** | 128、239、240 | 128 婚礼取消广播（T-313）；239 / 240 脚本改 HP / MP 上限（`config_show_script_action_msg()` 缺省 false 且适配层未覆写；T-314 / T-315） |
| F ⇒ oracle 字面；Rust 未实现 | 129、130、131、133、147、148、150、163、172、234–238、241 | 登录时的解除夫妻 / 配偶位置 / 逐出师门 / 师父位置 / 徒弟出师提示；在线人数广播（现网 `Server.conf` 的 `SendOnlineCount=0` 本就关闭）；脚本 `CHANGE` 权限 / 经验倍数 / 攻击倍数 / 会员等级 / 会员类型；重复发言禁言提示 |
| R 链 ⇒ oracle 正常 | 137、138、152、168、223、224、225、226、227、233 | 168（MyInfo）、223 / 224（城堡行会名）、225–227（转生名）、233（HumanShowName）Rust 已实现且一致；137 / 138 / 152（配偶 / 师父下线提示，**152 已随 2026-12-20 T-168/B2/B3 落地退役，137/138 见下注**） |
| C# 装载但无消费者 / 无引用 | 242、243、280 | 死配置（原版对 242 / 243 有调用点：`ObjBase.pas` 第 7949 / 7957 行） |

合计：65 = oracle 字面 44（22 + 22）+ oracle 正常 13（3 + 10）+ 死配置 8（5 + 3）。

### 2.4 在案核查（「Rust 真名 / 真值、≠ oracle 配现网配置」各行）

| 行 | Rust 侧 | 线上可达 | 本卡登记 |
| --- | --- | --- | --- |
| 119–122、125–128（婚礼 8 行） | 引擎层写死真名（`action_of_marry`） | 否（`NpcPlayer` 无 `pose()` 覆写） | T-306 … T-313；此前白名单无任何条目 |
| 239、240（脚本改 HP / MP） | 引擎层写死真值 | 否（`config_show_script_action_msg()` 缺省 false、适配层未覆写） | T-314 / T-315；此前无条目 |
| 174、175（防御 / 魔御 buff 秒数） | 写死真值 | 是 | T-302 / T-303；此前只有 `docs/issues/openmir2-magic-parity.md` 的「未做 / 登记」（前提不实，本卡订正） |
| 187（入组提示） | 源码缺省 `{0}` 模板 + 真名 | 是 | T-304；此前只有 `mir2-rs/bins/game-svr/src/party.rs` 的一段注释（前提不实，本卡订正） |
| 213（图号不存在） | 写死真图号（`map_move`） | 是 | T-305；此前白名单与 `docs/` 都无对应条目 |

核查结论：线上可达且与 oracle 配现网配置不同的 4 行（174、175、187、213）此前**都没有白名单条目**；
生产不可达的 10 行（婚礼 8 + HP / MP 2）其「不可达」本身此前也没有登记。每行的模板、oracle 真值来源
（`src/**` 行号）、原版 Delphi 来源（pas 行号）、Rust 现值、可达性依据与处置，逐条写在白名单
T-302 … T-315 各行里。

## 3. 实现（写集）

| 文件 | 改动 |
| --- | --- |
| `mir2-rs/bins/game-svr/src/enter.rs` | 把 `delphi_format_1` 的说明符扫描抽成共用扫描器（`delphi_format_with` / `parse_delphi_spec` / `pad_width`），字符串分支行为逐字节不变；新增 `delphi_format_int`（`format(模板, [整数])`：只建模 `%d`，其余按异常分支返回 `None`） |
| `mir2-rs/bins/game-svr/src/chat.rs` | 新增 `format_int_with`（按模式分派：`DotNet` = 原 `format_int`，逐字节不变；`Delphi` = `delphi_format_int`）；`format_int` 本体零改动 |
| `mir2-rs/bins/game-svr/src/lib.rs` | `handle_local_shout` 两处调用点改走 `format_int_with`（`None` ⇒ 不出帧，= 原版 `format` 抛异常时 `SysMsg` 不执行）；启动日志保留前缀「头顶名字模板占位符语义：…」并追加「；覆盖：头顶名字五模板、喊话两道门提示」；订正 buff 文案注释（T-302 / T-303） |
| `mir2-rs/bins/game-svr/src/strings.rs` | `NameTemplateFormat` 文档改为「部署 `String.conf` 模板的占位符语义」，写明覆盖面 ① ② |
| `mir2-rs/bins/game-svr/src/party.rs` | 订正入组提示的登记（T-304） |
| `mir2-rs/crates/script/src/engine/actions.rs` | (a) 婚礼 `REQUESTMARRY` 两行改为 oracle 配现网配置的输出（`Replace` 链：`%n` → NPC 名、`%s` → playerActor、`%d` → poseHuman） |
| `mir2-rs/crates/script/tests/engine_tests.rs` | 新增 `marry_request_broadcasts_match_oracle_with_deployed_templates`（引擎接缝断言） |
| `mir2-rs/bins/game-svr/src/chat.rs`（tests） | 新增 `format_int_with_dotnet_mode_keeps_deployed_templates_verbatim` / `format_int_with_delphi_mode_substitutes_percent_d_as_integer` / `format_int_with_delphi_mode_abnormal_templates_yield_none` |
| `mir2-rs/bins/game-svr/src/lib.rs`（tests） | 新增 `shout_gate_prompts_follow_name_template_format_switch`（现网两条模板、两种模式，经 `handle_local_shout` 出帧后线缆体逐字节；期望手写） |
| `mir2-rs/tests/parity/whitelist.md` | D-22 扩写（覆盖面 ②、改前 / 改后、边界 ④、牙与红检）；B 表新增 B-119（喊话 `%d` 不替换，指向 D-22）；新增一节 T-302 … T-315 逐行登记 |
| `mir2-rs/tests/parity/T-RESERVATIONS.md` | `next_t.py` 预约 14 行（T-302 … T-315） |
| `docs/issues/openmir2-magic-parity.md` | 订正「部署同串」的登记前提 |

### 3.1 `delphi` 模式下喊话提示的边界（整数实参）

| 输入模板（`delphi` 模式） | 结果 |
| --- | --- |
| `%d秒后才可以再发文字!!!` | `7秒后才可以再发文字!!!` |
| `你的等级要在%d级以上才能用此功能!!!` | `你的等级要在35级以上才能用此功能!!!` |
| `%%done=%d%%` | `%done=9%` |
| `%-4d` / `%4d` / `%0:d` | `7   ` / `   7` / `7`（空格补白、索引 0 合法） |
| `{0}秒后…` / 无 `%` 的模板 | 原样（Delphi `Format` 里花括号不是占位符；C# 写法的模板请用默认模式） |
| `%s` `%u` `%x` `%f` 大写 `%S` / `%*d` / `%1:d` / `%d %d` / `%` / `%5` / `%.2d` / `%05d` / `%10000d` | **该提示不发**（原版 `format` 抛 `EConvertError`，`SysMsg` 不执行） |

## 4. 验收（证据目录 `E:/UserTemp/string-template-delphi-followups-evidence/`）

| 项 | 判据 | 用例 / 证据 | 结果 |
| --- | --- | --- | --- |
| (a) 先红后绿 | 引擎接缝用例在修复前红、修复后绿 | 反向施加婚礼提交的补丁后跑 `marry_request_broadcasts_match_oracle_with_deployed_templates`：`a-red.log` rc=101，实际输出是 `[{0}]: 我愿意!!!，{1} 小姐…`；复原后 `a-green.log` rc=0（1 passed） | 通过 |
| (b) 默认逐字节不变 | 默认模式下两条提示线缆体与改前相同（`%d` 原样）；既有喊话用例不改 | `shout_gate_prompts_follow_name_template_format_switch` 的 (1a)(2a)（`b-frame.log`，1 passed） | 通过 |
| (b) delphi 替换 | 现网两条模板 + `delphi` ⇒ `7秒后…` / `你的等级要在35级以上…` | 同上 (1b)(2b) | 通过 |
| (b) 边界 | 畸形模板不出帧；`{0}` 非占位符 | 同上 (3)(4) + `chat.rs` 的 `format_int_with_*` 三颗（`b-unit.log`，3 passed） | 通过 |
| 双向变异 | `format_int_with` 写死 `DotNet` 臂 ⇒ delphi 牙红；写死 `Delphi` 臂 ⇒ 默认面牙红 | 变异 C（`DotNet` 臂改成 `delphi` 渲染）：帧级牙红在 (1a)、unit 两颗红，rc=101（`mut-C-*.log`）；变异 D（`Delphi` 臂改成 `format_int`）：帧级牙红在 (1b)、unit 两颗红，rc=101（`mut-D-*.log`）；两次还原后 `chat.rs` 的 sha256 与变异前一致 | 通过 |
| 头顶名字 D-22 回归 | 扫描器重构后既有 delphi / 默认面牙全绿 | `cargo test -p game-svr --lib name`：116 passed / 0 failed（`name-regression.log`） | 通过 |
| 启动日志 | 保留前缀并追加覆盖面 | 隔离探针 `startup-probe-card2-env-*.out.log` | 见交件报告 |
| 门禁 | 章程五门禁 | 见 §5 | 见交件报告 |

## 5. 门禁与交付件

在 rebase 后的车道 head 上跑（证据目录同上，rc 落 `rc-B.txt` / `rc-C.txt`；判 rc 的命令不接管道）：

| 门 | 命令（`mir2-rs/` 下，独立 `CARGO_TARGET_DIR=E:/UserTemp/string-template-delphi-followups-target`） |
| --- | --- |
| fmt | `cargo fmt --all -- --check` |
| msgcodegen | `cargo run -p msgcodegen -- --check` |
| 全量测试 | `cargo test --workspace -j 4` |
| clippy | `cargo clippy --workspace --all-targets -j 4 -- -D warnings` |
| 文档锚门 | `python -I -B tools/hygiene/docs_anchor_gate.py --prose --base 03283f033`（仓库根） |
| 附带登记门 | `python -I -B tools/whitelist/t_reservation_gate.py check`、`python -I -B mir2-rs/tests/parity/m3/whitelist_anchor_gate.py check` |
| release exe | `cargo build --release -p mir2-server -j 4`；`--version` 自报、sha256、隔离启动日志探针 |

各门的 rc 与计数、exe 的 sha256 与自报在交件报告里给（车道 head 不能包含跑在自己之后的结果）。

## 6. 并入 master 的说明

本卡先在现网线 `778cb7238`（现网 rev `294920562` + 头顶名字卡）上写好，随后 rebase 到头顶名字卡的
合并提交 `03283f033` 之上（零冲突）——进 master 的是基于 master 的树。五门禁与
`t_reservation_gate.py check` 在 rebase 后的头（= master + 头顶名字卡 + 本卡）上跑，release exe 也从该头
构建。登记行里的 Rust 行号口径是 rebase 后的树；白名单行对 Rust 只用符号，行号锚只用于 oracle `src/**`
冻结面。现网线上的原始提交留在 reflog，以后要给现网栈单独叠加时可据此重建。

**合并结果（2026-12-05）**：车道头 `0c00069edb91d050680eb9ea55f81015928eb1d6` 已由总监快进进 master
（09:56）。合并前总监在最终头的游离 worktree 上独立复核：五门禁、`cargo test --workspace` 165 套件
（passed=5024 failed=0 ignored=376）与交件逐项相同；该头的 release exe 随后在现网运行。

## 7. 2026-12-05 订正：婚礼 10 行「生产不可达」已被接缝卡撤回

> 订正对象 = 本卡 §1 裁定 (a) 的登记句「这两行生产不可达：`NpcPlayer` 未覆写 `pose()`，
> `MARRY` 动作提前返回」，以及 §2.1 第 42/44 行的「生产不可达 12」统计与 §2.2 逐行表的「可达性依据」列。
> **原文不删除**（登记是当时的事实）；以下为带日期的后续状态。

- **事实订正（2026-12-05，卡 `openmir2-marry-pose`）**：该卡已把 `NpcPlayer` 的婚姻缝全部接上
  （`pose()`/`pose_actor_id`/`dear_name`/`is_start_marry`/`ref_show_name` 等 20 项覆写 + 命令入口
  `GetPoseCreate()` 快照 + 有序效应批），`MARRY`/`UNMARRY` 流程在 `CM_MERCHANTDLGSELECT` 生产路径
  可达。因此 T-306 … T-313 的「可达性依据」列里的「生产不可达」自即日起**失效**，各行的
  「Rust 现值」列就是现网配置下的线上输出（引擎层文案口径不变，本卡 (a) 的修复仍有效）。
  白名单 T-306 … T-313 已逐行加同日订正注（不删行）。
- **续裁定 (d)（2026-12-05，总监口径，由卡 `openmir2-marry-pose` 承接）**：「未实现 27 行、死配置
  8 行不动；普查留档」不变。婚姻/师徒相关的**后续**工作全部归 `openmir2-marry-pose` 卡面 §5/§9
  的未做清单（出师支、`MakeGhost` 师徒段、`MasterHuman/MasterList` 引用链 T-168、`UnMarry.txt`
  不可达登记等）；本卡不再承接该面。新增登记号见白名单 T-319（`pose` 侧标签执行点）。
- **2026-12-21 状态订正（base master `925004ad0`；docs-only）**：上表 149/151/153（MasterList 在线/下线提示）与第 200 行 T-168 缺口随 `openmir2-masterlist-lifecycle-b2-20261220` / `openmir2-masterlist-full-unmaster-b3-20261220` 合 master 落地；whitelist T-168 已标 2026-12-20 已修/退役、T-RESERVATIONS T-168/T-349 已落地。上表保留为 2026-12-05 普查留档，现行以 `mir2-rs/tests/parity/whitelist.md` T-168/T-349 为准；137/138 配偶下线提示仍按 T-167 现状单独跟踪。

- **2026-12-21 收口注（卡 `openmir2-string-template-config-20261221`，merge `6849fc068`）**：T-302…T-315 已在 whitelist 全部标 2026-12-21 已修/退役——`DefenceUpTime`/`MagDefenceUpTime`（T-302/303）、`JoinGroupMsg`（T-304）、婚礼 8 行（T-306…T-313）与脚本 HP/MP 上限 2 行（T-314/315）已由 `String.conf [String]` 13 键接线（缺键/空值回落 `MessageSettings` 缺省 + `format_dotnet`；T-314/315 仍受 `config_show_script_action_msg()` 缺省 false 门控不可达）；**T-305 `TheMapNotFound` 是死键**（oracle `StringConf.cs` 第 265-288 行 整块注释掉 `CommandHelp.*` 读取），Rust `gmcmd.rs` 输出与 oracle `CommandHelp.cs` 第 130 行 缺省一致，不读配置。上文 `:43/:78/:80/:94-95/:106-112/:115` 的「线上真名/真值」「T-305 线上可达」「生产不可达」为 2026-12-05 普查历史口径（123/124 不动）；现行以 whitelist T-302…T-315 为准。
