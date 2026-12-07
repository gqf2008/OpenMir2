# openmir2-chat-parity — 私聊拒绝与失败提示 / 刷屏禁言 / 超长截断（S1）

> 状态：**已合并；master `886d8875c`；门 8/8**。车道 `.worktrees/chat-parity`，分支 `card/chat-parity`，作者 `openmir2-f2`（tier=L）。
> 派工：总监 `opc-fb`，工作令 `E:/OPC/docs/handoffs/server-g2-impl-order-20261205.md` 车道 S1；
> 缺口总表 `E:/OPC/docs/handoffs/server-gameplay-gaps-social-20261205.md` §1 的 **#2 / #3 / #4 / #6**。
> 基线：`fd476919f` 起工 → rebase 到 `walgit/master`（`90f62ca00`）→ 交付前按总监指令把 master `6a2d5adc9` **合入**本分支（merge，冲突仅 `T-RESERVATIONS.md`/`whitelist.md`，两侧都保留）→ 再合入 master `7c3768b0d`（merge `bd2ab5fa4`；冲突：`lib.rs` 的 `ChatHost`/`handle_say_event`/`TestChatCtx` 三处字段取并集〔master 的 A03 `cry_msg_*`/`defects` + 本卡 `say_limits`〕、区 k `CM_SAY` 臂取 master 的 A03 注释 + 本卡的 `&line`〔Cow〕；两登记表并集，D-13 按合并后真实行重钉）。白名单登记：T-322。
> 写集：`mir2-rs/bins/game-svr/src/{chat.rs,lib.rs,config.rs,strings.rs}`、本卡面、白名单一行。
> 不动攻击 / NPC / 战斗函数。

## 1. 缺口事实（阶段 0 逐行核实，四行全部成立）

| # | 缺口 | oracle 锚 | 改前 Rust 现状 |
| --- | --- | --- | --- |
| 2 | `@拒绝私聊` / `@拒绝 名字` 只写 `GmSession` 状态，私聊投递从不读它 | `Whisper` 的 HearWhisper/IsBlockWhisper 门（`src/M2Server/Player/PlayObject.Chat.cs:26-28`）；`IsBlockWhisper` 折大小写（`src/M2Server/Player/PlayObject.Base.cs:230-242`） | `handle_whisper` 直接投递 103，不读 `gm.hear_whisper` / `gm.lock_whisper_list` |
| 3 | 私聊失败提示缺两种：目标不在线 / 未就绪 | `!BoReadyRun` ⇒ `whostr+CanotSendmsg`（`src/M2Server/Player/PlayObject.Chat.cs:20-24`）；找不到 ⇒ `whostr+UserNotOnLine`（`:74-77`） | 目标不在线只打 WRN 日志；未就绪无判 |
| 4 | 3 秒内第 3 句 ⇒ 禁言 60 秒 | `ProcessSayMsg` 频率门（`src/M2Server/Player/PlayObject.Chat.cs:117-141`）；阻断提示 `:220`；字段 `src/M2Server/Player/PlayObject.cs:254-257`；ctor 值 `:927-929` | 完全未接（`chat.rs` 模块头「仍未接」列表） |
| 6 | 聊天超长截断 `SayMsgMaxLen=80` | `ProcessSayMsg` 截断（`src/M2Server/Player/PlayObject.Chat.cs:113-116`） | 完全未接 |

配置与文案来源（照 oracle，读不到用源码缺省）：

- `[Setup]` 四键：`SayMsgMaxLen`（byte，80）/ `SayMsgTime`（int，3000）/ `SayMsgCount`（byte，2）/
  `DisableSayMsgTime`（int，60000）——字段 `src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:370-373`、ctor 缺省 `:1458-1461`。
- `[String]` 五键：`CanotSendmsg` / `UserDenyWhisperMsg` / `UserNotOnLine` / `YouCanotDisableSayMsg` /
  `YouIsDisableSendMsg`（读点 `src/Modules/SystemModule/Conf/StringConf.cs:231-233`、`:254`、`:260`；缺省
  `src/Modules/SystemModule/MessageSettings.cs:223-225`、`:255`、`:261`）。
- **部署件的值经 `ConfigFile.Load` Trim** ⇒ 线上 `UserDenyWhisperMsg`/`UserNotOnLine` **无前导空格**；
  只有「键缺失走源码缺省」才有前导空格。`strings.rs` 的单测把这两条路径分开钉住。
- 时钟：oracle `HUtil32.GetTickCount()` = `Environment.TickCount`（`src/OpenMir2/HUtil32.cs:36-39`，i32、
  unchecked 回绕）。本仓取 `now_ms() as i32`：差分口径一致（同一时钟的两次读数相减），跨回绕用
  `wrapping_sub`，`:132` 的 `>=` 用有符号比较。

## 2. 提交切分（三提交，各自可构建）

| 提交 | 内容 |
| --- | --- |
| `fcd38df6a` c1 | 配置管线：`config.rs` 四键解析（缺省 80/3000/2/60000；`SayMsgMaxLen=300` 拒绝——byte）；`strings.rs` 五键 + getter；两条解析单测 |
| `ef0e4ea51` c2 | 私聊面：`handle_whisper` 三道门 + 两种失败提示；目标查找改 `guild_cmd::find_play_object`（OrdinalIgnoreCase + 跳过 Ghost，= `GetPlayObject`，`src/GameSrv/Word/WorldServer.cs:937-956`）；`chat::is_block_whisper`；6 条私聊用例 |
| `8e4cdd1dd` c3 | say 面：`chat::{truncate_say, SayFloodState, say_flood_step, SayLimits}` + `lib.rs::say_gate`/`speaker_nochat`/`ChannelSayGate`；区 0 与区 k 两条路径接线；6 条纯函数单测 + 6 条区 0 集成用例 + 1 条区 k `Channel` 用例 |

## 3. 判定序（1:1）与「每条恰一次门、一次截断」

oracle 的两层顺序：

1. `ProcessUserLineMsg` 先判 `@`：**以 `@` 开头的行不进 `ProcessSayMsg`**
   （`src/M2Server/Player/PlayObject.Chat.cs:363-367`）⇒ 不过门、不截断。
2. `ProcessSayMsg`：**先截断**（`:113-116`）→ **再过门**（`:117-141`，`switch (sData[0])` 之前）
   → 才分 `/`、`!`、普通行（空白/异常行也计数：`sData[0]` 的越界异常发生在门之后）。

本仓落点（每条 `CM_SAY` 恰好过一次门、一次截断）：

| 路径 | 门/截断位置 | 备注 |
| --- | --- | --- |
| 区 0 全部 `CM_SAY` | `handle_say_with_saves`：`@` 先分流 → `truncate_say` → `say_gate` → `!`/普通/私聊 | 唯一入口 |
| 区 k `Local` 类（普通/私聊/单 `!`/`!~` 无行会回落） | `handle_zone_command_on` 的 `CM_SAY` 臂：`@` 防御支之后 → `truncate_say` → `say_gate` | 暂缓/溢出后执行时也只过一次（门在**执行点**） |
| 区 k `Channel` 类（`!!`/`!~` 有行会） | `a6_dispatch_local` 的 `Channel` 臂：截断在 `parse_channel` 前；门在**入队前**（`Group`/`Guild` 两臂） | `Shout`/单 `!` 回落走 `exec` → `handle_zone_command_on` 过门；此处**不**重复 |

- 截断幂等（对已截断的行再截无变化）⇒ `Channel` 回落臂里的二次截断无副作用。
- `Channel` 臂的截断若把行截成非 `!` 前缀（只在 `SayMsgMaxLen=0` 这种退化配置下），`parse_channel` 返回
  `None` → 回落 `exec` → `handle_zone_command_on` 过门一次；合计仍恰一次。
- 区 k `Channel` 门需要 `online`/`world`，而 `exec` 对它们是 `&mut` 借用 ⇒ 门输入以**说话者快照**
  （`OnlineEntry: Clone` + `nochat`）在 `exec` 创建前取好；`gates`/`colors`/`strings` 是共享借用，可与 `exec` 共存。

**时钟域（oracle 依据）**：刷屏门里每个 `now` 都是 `HUtil32.GetTickCount()`——定义见
`src/OpenMir2/HUtil32.cs:42-45`（返回 `Environment.TickCount`：i32 毫秒、约 24.8 天回绕），
读点见 `src/M2Server/Player/PlayObject.Chat.cs:117-132`；**不是**世界 tick（`Run`/`world.clock_ms`）。
本仓对应 `now_ms() as i32`（差分口径一致、`wrapping_sub`），与喊话门用的 `world.clock_ms`
是两个域，不得混用。

禁言提示的渲染：`Format(DisableSayMsg, DisableSayMsgTime / 60000)`（`src/M2Server/Player/PlayObject.Chat.cs:124`）
走既有的 D-22 两臂渲染器 `chat::format_int_with` + `NameTemplateFormat`（dotnet 臂只认 `{0}`；delphi 臂
`%d` 真数，模板畸形则这条不发）——与喊话两道门同源，不新开开关。

## 4. 用例与牙（牙 = 把实现改坏会红在哪条断言）

### 4.1 `chat.rs` 纯函数（6 条）

| 用例 | 钉住 | 牙 |
| --- | --- | --- |
| `truncate_say_matches_oracle_utf16_length` | 恰 80 字不截（`Length > MaxLen`）；81 字截到 80 **字符**（GBK 只出 BMP ⇒ 字符数 == UTF-16 码元数） | `>` 改 `>=`；按字节切 |
| `truncate_say_zero_max_is_empty` | `max_len=0` ⇒ 空串（oracle 随后 `sData[0]` 越界被 catch） | — |
| `flood_third_message_in_window_bans_for_sixty_seconds` | 窗口内第 3 句禁言 + 本条被挡 + 禁言期再发续期并重发提示（oracle 原样） | 阈值 `>=` 改 `>`；窗口方向反 |
| `flood_unbans_at_disable_tick` | `now >= DisableSayMsgTick` 恰好到点解除 | `>=` 改 `>` |
| `flood_nochat_and_deny_list_block_after_counting` | `boNOCHAT`/名单只挡投递；计数逻辑无条件先跑 | 把 NOCHAT 判前移到计数前 |
| `flood_window_subtraction_wraps_like_csharp` | 跨 i32 回绕的 1000ms 间隔仍判窗口内 | `wrapping_sub` 改裸 `-`/saturating |

### 4.2 区 0 生产入口（`handle_say`，6 条）

| 用例 | 钉住 | 牙 |
| --- | --- | --- |
| `say_long_line_is_truncated_at_say_msg_max_len` | 100 字 ⇒ `SM_HEAR` 正文 `aaa:` + 80 字 | 删截断行 |
| `say_truncation_follows_configured_say_msg_max_len` | 截断长度读 `[Setup] SayMsgMaxLen`（配置 5 ⇒ 正文 5 字） | 写回字面量 80 |
| `say_third_message_in_window_gets_ban_hint_and_block` | 第 1/2 句投递、第 3 句两条红字且不投递；模板 `Format(…,1)` | 阈值 `>`；删禁言支 |
| `say_spam_while_banned_extends_ban_and_repeats_hints` | 禁言期再发 ⇒ 续期 + 再发两条提示 | 窗口内分支只挡不再判 |
| `say_at_command_bypasses_flood_gate` | `@` 不过门、不动状态 | `@` 分支挪到门后 |
| `say_whisper_is_also_gated` | `/` 私聊也在门后（目标收不到 103） | 门挪到 `parse_whisper` 之后 |

### 4.3 区 k（1 条）

| 用例 | 钉住 | 牙 |
| --- | --- | --- |
| `zonek_channel_say_truncated_and_gated_before_enqueue` | `!!` 入队前过门（被挡 ⇒ 队列空 + 两条红字）；整行截 80 后入队正文 78 字 | 删 `Channel` 臂的门；删截断 |

### 4.3b `handle_plain_or_whisper` 的 8 参 allow

`#[allow(clippy::too_many_arguments)]`（提交 `d4ba6e870`）与同族 handler（`handle_local_shout`、
`a6_dispatch_local`）**同款**；8 参来自既有函数的读源增长（c2 补 `sessions`/`strings` 两个读源），
不是新造的数据簇。**参数再长必须回看是否该把读源收成一个上下文结构体**。

### 4.4 既有用例的适配（不是放宽）

- `shout_second_within_10s_sends_hint_and_no_hear`：该用例用 `world.clock_ms` 模拟两次喊话间隔
  9.999s/10.001s，而刷屏门读墙钟（见 §3 的 oracle 依据）。**这是「模拟时间与真实 10 秒间隔对齐」**：
  真实世界里间隔 9.999s 的两次喊话必然已越过 3s 刷屏窗口，因此用例在每次模拟推进时把
  `say_flood.say_msg_tick` 同步拨到窗口外；断言与意图不变，**不是放宽判据**。
- 其余 `say*`/`shout*`/`whisper*` 既有用例零改动通过。

## 5. 已知偏差与登记

- **T-322（已入 `mir2-rs/tests/parity/whitelist.md`）**：刷屏门四字段初始化时机 = 会话建立（登录/进图），
  而 oracle 是 `PlayObject` ctor（进世界）。两事件生产同拍；差异仅「初始化后 3s 内首句」的计数起点差 1。
- **`DenySayMsgList` 不建模**（`:137-139` 恒传 `false`）：唯一写点 `ShutupCommand` 整段被注释、
  启动建空表 ⇒ 生产恒空，传 `false` 与 oracle 等价。
- **`FilterSendMsg` 不建模**：写点只在 GM 命令族（本仓未接的同批命令），生产可达面为 false。
- **`@@加速处理` 特判不接**（`:145-149`）：需要 `FunctionNPC.GotoLable` 接缝，属脚本缝另卡。
- **GM 红字支（`sData[2] == GMRedMsgCmd`）未接**：注意它与本门共写 `SayMsgTick`
  （`src/M2Server/Player/PlayObject.Chat.cs:378-380` 的 `> 2000` 节流）——将来接该支时必须同源写
  刷屏门状态（本卡在 `chat.rs` 模块头保留登记）。
- **私聊面未建模**（c2 起已登记）：`OffLineFlag` 自动回复（`:31-42`）、GM 权限红字支（`:44-52` 附近的
  Permission 分支）、密码锁定 + ObMode + AdminMode 的 Ghost 排除——现网不可达或属 GM 面。
- 截断的 UTF-16 口径：GBK 解码只出 BMP 字符（无代理对）⇒ `chars()` 与 `sData[..n]` 等价；`max_len=0`
  的退化路径与 oracle 同为「截成空串 + 后续越界被 catch ⇒ 零帧」。
- 门的会话缺失兜底（以 ctor 缺省态就地判定、不落盘）是防御路径，登录态不变量外，生产不可达。
- 区 k `Channel` 臂的「先 parse 后过门」相对 oracle「先过门后 switch」是**纯顺序重排**（parse 无副作用），
  帧集合逐字节等价。

## 6. 未做清单

- 现网/真机对拍与重启：**未做**（窗口由总监排；本卡 tier=L，`tier_why` 见白名单节）。
- `@!` GM 红字支（含 `SayRedMsgMaxLen`、`ShutRedMsgShowGMName`）——GM 面另卡，注意上一节的状态耦合。
- `DenySayMsgList` 的写入面（`@Shutup`）——oracle 自身整段被注释。
- `@@加速处理` 脚本跳转、`FilterSendMsg` 全局位。
- 跨服 `SS_208`（无接收端，T-113 既有登记）。
- 私聊的 `OffLineFlag` 留言回传。

## 7. 证据

定向过滤实测（`CARGO_TARGET_DIR=E:/UserTemp/s1-chat-target cargo test -p game-svr --lib -j 4 <filter>`；
「改前」= 在 `walgit/master`（`90f62ca00`）的 detached 树上同 target 重编重跑）：

| 过滤 | 改前（master 90f62ca00） | 改后（合并 master 前的代码树 `d4ba6e870`；合并后树待总监门复跑） |
| --- | --- | --- |
| `whisper_` | 6 passed / 0 failed | 15 passed / 0 failed |
| `say_` | 25 passed / 0 failed | 35 passed / 0 failed |
| `truncate_` | 1 passed / 0 failed | 3 passed / 0 failed |
| `flood_` | 2 passed / 0 failed | 8 passed / 0 failed |
| `zone_k_channel` | 1 passed / 0 failed | 1 passed / 0 failed |
| 全量 `--lib` | **2697 passed / 0 failed / 250 ignored** | **2719 passed / 0 failed / 250 ignored** |
| 全量 `--lib`（不接过滤，rebase 后） | 首红：2718 passed / 1 failed（既有 `shout_second_within_10s_sends_hint_and_no_hear`，模拟时间与刷屏门墙钟不同步，见 §4.4）→ 适配后 **2719 passed / 0 failed / 250 ignored**（rc=0） |

逐名 diff（口径：基线 `walgit/master` 与本头按源码枚举 `#[test]` 名；missing = 0，green→red = 0）：

| 过滤 | 改前 | 改后 | new | missing |
| --- | --- | --- | --- | --- |
| `whisper_` | 6 | 15 | 9 | 0 |
| `say_` | 25 | 35 | 10 | 0 |
| `truncate_` | 1 | 3 | 2 | 0 |
| `flood_` | 2 | 8 | 6 | 0 |
| `zone_k_channel` | 1 | 1 | 0 | 0 |
| 全库枚举 | 2909 | 2931 | 22 | 0 |

> 说明：改前/改后的过滤计数为**源码枚举**（含跨模块重名一次一条）；实测运行计数见上表。改前全量运行计数未在本机重跑（内存门窗口），以基线提交的枚举数 + 本头实测数为准。

红→绿留痕（要点）：

- 首次全量 `--lib`：`test result: FAILED. 2718 passed; 1 failed; 250 ignored`，失败用例
  `tests::shout_second_within_10s_sends_hint_and_no_hear`，断言 `rx0.try_recv().is_err()`
  （第三次 `!hi` 期望成功支零帧，实际先撞 3s 刷屏门出两条红字）。
- 编译过程留痕：`a6_dispatch_local` 新增 `say` 参数后，3 处既有直调用点 + 2 处新写位置的
  E0061/E0308 逐一修正（`None` 实参、本地 `CommandMessage` 类型、`format!` 占位符转义）。
- 白名单锚门首跑：`RESULT: FAILED`，`RED ANCHOR_DRIFT D-13`（`chat.rs` 的 `hear_targets_at`
  行号锚被本卡插入前移）→ 重钉到新行 → `ALL PASS（673 条锚）` rc=0（提交 `4ed251904`；
  散文锚门禁高 churn 行号锚，卡面按此只写符号与文件、不写行号）。
- 包级 clippy 首跑：`error: this function has too many arguments (8/7)`（`handle_plain_or_whisper`，
  c2 补两读源后 8 参）→ 就地 `#[allow(clippy::too_many_arguments)]` + 理由 →
  `cargo clippy -p game-svr --all-targets -- -D warnings` rc=0（提交 `d4ba6e870`）。
- 三处文档门（最终 head）：散文锚门 GREEN（检查 14 / 悬空 0 / 越界 0 / 符号缺失 0 / 高churn 0）；
  预约门 GREEN（300 行，max=T-322）；白名单锚门 ALL PASS（673 锚）。

> 证据目录：`E:/UserTemp/s1-chat-target`（私有 CARGO_TARGET_DIR，不与总监/其他车道共用）。

## 8. 残留物清单（本线临时物，均在 `E:/UserTemp`，不入库）

| 路径 | 为何保留 / 处置 |
| --- | --- |
| `E:/UserTemp/s1-chat-target` | 本线私有 `CARGO_TARGET_DIR`（证据可复跑；不与他人共用） |
| `E:/UserTemp/chat-parity-before.txt` | 基线（90f62ca00）全量 `--lib` 原始输出 |
| `E:/UserTemp/chat-parity-after.txt` | 交付树全量 `--lib` 原始输出 |
| `E:/UserTemp/chat-parity-clippy.txt` / `chat-parity-clippy2.txt` | clippy 首红 / 复绿原始输出 |
| `E:/UserTemp/chat-parity-wlag{,2,3}.txt` | 白名单锚门三次输出（含 D-13 首红） |
| `E:/UserTemp/chat-parity-c1-lib.patch`、`chat-parity-{c2-tests,c3-chat,saylimits-block}.rs/txt`、`chat-parity-chat-c3-full.rs`、`chat-parity-lib-before-abc.rs` | 提交拆分时的中间快照（c1/c2/c3 三提交构造用）；内容已全部进入 git 历史，可按需删除 |
| `E:/UserTemp/c3{a,b,c,d,e,f,g1,g2}.py` | 逐块拼接 lib.rs 的脚本（同上，已入历史） |

本线未起停任何服务/客户端进程；未动 `E:\MirServer`；未在仓内留临时物。
