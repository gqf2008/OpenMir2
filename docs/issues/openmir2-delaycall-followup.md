# openmir2-delaycall-followup — `set_delay_call` 到点回调 + `DelayGoto(345)` 语义（阶段 0 设计件）

> 状态：**阶段 0 + 阶段 1 探针已完成（未实现）**，2026-12-06，作者 openmir2-orchestrator；分支
> `card/delaycall-followup`，base `586d10abe` = `walgit/master`（A12/A20 已合入）。
> 来源：总监 opc-fb 派工（承接卡 `openmir2-oracle-defect-gm-script` §3.6 的边界）：A20 只交付了
> **派发语义**（`DELAYCALL(346)` 补注册），生产 `ScriptPlayer::set_delay_call` 仍是空默认、game-svr
> 无到点回调驱动 ⇒ 玩家可见的「到点跳标签」从未发生，345 `DelayGoto` 同样空转。
> 本阶段**不编译**；实现与真机等总监放行。

## 0. 一句话

oracle 的脚本延时跳转不是消息驱动的：`ActionOfDelayCall` 只写 `PlayObject` 的
`DelayCall*` / `TimeGoto*` 两组字段，由 **`PlayObject.Run()` 每 tick 轮询到点**后调
`GotoLable`。Rust 侧这两组字段、轮询点、`GotoLable` 回调全部缺位；本卡要实现它们，
并把 oracle 的三处「怪行为」（双触发、`ClearDelayGoto` 不清 `DelayCall`、固定 NPC 强转抛异常）
逐条裁决。

## 1. oracle 事实

### 1.1 字段（`src/M2Server/Player/PlayObject.cs`）

| 字段 | 行 | 语义 |
| --- | --- | --- |
| `DelayCall` / `DelayCallTick` / `IsDelayCall` / `DelayCallNpc` / `DelayCallLabel` | `:526-530` | DelayCall 半边：时长（ms，≥1）、起点 tick、待触发、发起 NPC 的 ActorId、目标 label |
| `IsTimeGoto` / `TimeGotoTick` / `TimeGotoLable` / `TimeGotoNpc` | `:820-823` | TimeGoto 半边：待触发、到点 tick、目标 label、NPC 对象引用 |

重置点：`UserLogon`/`ClearObj` 段 `:892-894`（`DelayCall=0; IsDelayCall=false; DelayCallNpc=0`）与
`:1028-1031`（`IsTimeGoto=false; TimeGotoTick=now; TimeGotoLable=""; TimeGotoNpc=null`）。
注意 `DelayCallLabel` **无**显式复位（保持引用初值 `null`）。

### 1.2 动作落点（`src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:3754-3780`）

`ActionOfDelayCall`（`DelayGoto(345)` 与修复臂下的 `DelayCall(346)` 共用）**一次写两组字段**：

1. `DelayCall = max(1, nParam1)`；`DelayCallLabel = sParam2`；`DelayCallTick = now`；
   `IsDelayCall = true`；`DelayCallNpc = normNpc.ActorId`。
2. `IsTimeGoto = true`；`mDelayGoto = StrToInt(GetLineVariableText(sParam1), 0)`，为 0 再走
   `GetValValue`；`mDelayGoto > 0` ⇒ `TimeGotoTick = now + mDelayGoto`，否则 `= now + nParam1`；
   `TimeGotoLable = sParam2`；`TimeGotoNpc = normNpc`（**对象引用**）。

⇒ 两条半边的 label 相同，但**时长算法可能不同**（TimeGoto 走变量文本/取值，DelayCall 恒 `nParam1`）。

### 1.3 到点检查（`src/M2Server/Player/PlayObject.Message.cs:229-248`，在 `Run()` 体内）

```csharp
if (IsTimeGoto && (HUtil32.GetTickCount() > TimeGotoTick)) //Delaygoto延时跳转
{
    IsTimeGoto = false;
    ((IMerchant)TimeGotoNpc)?.GotoLable(this, TimeGotoLable, false);
}
...
if (IsDelayCall && (HUtil32.GetTickCount() - DelayCallTick) > DelayCall)
{
    IsDelayCall = false;
    INormNpc normNpc = SystemShare.WorldEngine.FindMerchant(DelayCallNpc) ?? SystemShare.WorldEngine.FindNpc(DelayCallNpc);
    if (normNpc != null) normNpc.GotoLable(this, DelayCallLabel, false);
}
```

- 两条都是**严格 `>`**（到点当刻不触发，下一 tick 才触发），每 tick 在玩家 `Run()` 里轮询；
  **不是** `MsgQueue` 消息。`Run()` 在检查前已跑完 P1 恢复/额外属性到期段（`:70-227`），之后才
  `base.Run()` 处理消息队列（`:765`）——即「到点回调先于本 tick 的客户端命令执行」。
- TimeGoto 半边 `(IMerchant)TimeGotoNpc` 是**硬转**：`GuildOfficial`（`Npcs.txt type 1`，见
  `src/GameSrv/DB/LocalDB.cs:690-694`）不实现 `IMerchant` ⇒ 抛 `InvalidCastException`，被
  `Run()` 的 catch（`:352`）吞掉，**该 tick 后续整段（含 DelayCall 检查）被跳过**。
  现网能走 TimeGoto 的脚本宿主都是 `Merchant`（Market_Def 商人、`QManage`/`QFunction`/
  `RobotNPC` 都是 `new Merchant`，`src/GameSrv/GameApp.cs:85-87`、`src/GameSrv/DB/LocalDB.cs:210/268`）
  ⇒ 部署不可达；`CastleOfficial : Merchant`（`src/GameSrv/Npc/CastleOfficial.cs:13`）⇒ 也不抛。
- DelayCall 半边用 `FindMerchant ?? FindNpc` **按 ActorId**，不依赖对象引用 ⇒ 对任何 NPC 类型可用。

### 1.4 `ClearDelayGoto`（`src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:2125-2130`）

只清 `IsTimeGoto=false; TimeGotoLable=""; TimeGotoNpc=null` —— **不清** `DelayCall*`。
oracle 里 346 从未注册 ⇒ 这半套字段在生产永远不触发，清不清无所谓；A20 修好后两条半边都存在，
这个「清一半」就会变成**可观察差异**（见 §1.5）。

### 1.5 待实测的核心怪行为：同一动作**双触发**

一次 `DelayGoto 100 @x`（或修复臂下的 `DelayCall 100 @x`）同时点亮两条半边，到点后又各自
`GotoLable` 一次 ⇒ 理论推演上 `@x` 会**跑两遍**（两次 `GotoLable`，间隔≈0ms；若 `sParam1` 是变量，
两半边的到点时刻还可能不同）。`GotoLable` 内的 `GIVE`/`TAKE`/`INC` 等动作会双执行。
同理，目标的 `#ELSEAct` 里写 `ClearDelayGoto`（月老/项链店/`QFunction-0` 都是这个写法）只能取消
TimeGoto 半边，**取消不了** DelayCall 半边。

### 1.5b 实测（2026-12-06，`DelayCallProbe`，真 `PlayObject.Run()`）

探针：`mir2-rs/tests/parity/csharp/DelayCallProbe`（输出原文 `probe-output-20261206.txt`），
真 `PlayObject` + 真 `ScriptEngine` + 真 `Run()`，观测手段 = 标签每次执行 `GIVE 金币 1`（数 `Gold`）。

| 用例 | 结果 | 结论 |
| --- | --- | --- |
| `delaycall_unregistered_control`（346） | 字段全未写、Gold=0 | **346 在 oracle 未注册**（A20 前提成立） |
| `delaygoto_terminal`（345，终端标签） | 一次 `Run` 内 **Gold=2**，两标志全清 | **双触发确认**：同一动作到点后 label 跑两遍 |
| `delaygoto_rearm_first`（标签首动作再发 DelayGoto） | Gold=0、pending 改指新标签、第二检查被刷新为假 | 自我重排可抑制**当 tick** 的第二发 |
| `delaygoto_rearm_first_two_runs`（上接，连跑两次） | Golds=[0,**2**] | 终端跳仍**双触发**（链尾每次都双发） |
| `clear_isolated`（单独执行 ClearDelayGoto） | `IsTimeGoto=False`、`IsDelayCall=True` | **ClearDelayGoto 清不掉 DelayCall 半边** |
| `clear_delaygoto_first`（标签首动作 ClearDelayGoto） | 一次 `Run` 后 `IsDelayCall=False` | 即便标签里清了 TimeGoto，DelayCall 半边仍触发 |
| `timegoto_non_merchant`（TimeGotoNpc 换 NormNpc） | Gold=0、`IsDelayCall` 仍 true | 强转抛异常被吞，**当 tick 跳过 DelayCall 检查** |
| `timegoto_non_merchant_next_tick`（上接，再跑一次） | Golds=[0,**1**] | 异常只**推迟**一个 tick，不取消 |
| `not_due_control` / `direct_y_control` | 未到点零执行；`@y` 直调可跑 | 对照通过 |

**「出现次数 ≠ 可达次数」量化（同日 `--reach` 模式；输出原文 `probe-output-reach-20261206.txt`）**

规则来源：`GotoLableQuestActionProcess` 只执行动作表中**第一个已注册动作**后立即返回
（`src/Modules/ScriptEngine/ScriptEngine.cs:884-894`；Rust `run_actions` 已 1:1 照搬并注释）。
统计口径：**过程内位置可达性** —— `DelayCall`/`DelayGoto` 只有在「其所在动作表
（`ActionList` 或 `ElseActionList`）里它之前没有已注册动作」时才算可达；不评估「该标签会不会被
触发」（条件表另维）。

| 文件 | `DelayCall` 出现/位置可达 | `DelayGoto` 出现/位置可达 |
| --- | --- | --- |
| `Market_Def/盟重土城/铁匠铺-0159` | 15 / 15 | 0 / 0 |
| `Market_Def/QFunction-0` | 11 / 1 | 0 / 0 |
| `Market_Def/QFunction-0 - 副本` | 6 / 0 | 0 / 0 |
| `MapQuest_def/QManage` | 1 / 0（自写 9 行全在加载期被丢，见下） | 0 / 0 |
| `Market_Def/封魔谷/月老-M101` | 7 / 0 | 0 / 0 |
| `Market_Def/比奇城/项链店-0105` | 4 / 3 | 0 / 0 |
| `Market_Def/盟重土城/手镯店-0158` | 2 / 1 | 0 / 0 |
| `Market_Def/比奇城/不法-DM001` | 2 / 1 | 0 / 0 |
| `QuestDiary/LEGM2.CC假人系统/假人登录脚本`（6 自写 + 6 经她自己的 #CALL 展开） | 12 / 3 | 0 / 0 |
| `Market_Def/任务NPC/衣服-2` | 0 / 0 | 1 / 1 |
| `Market_Def/功能NPC/桃源-N109` | 0 / 0 | 2 / 2 |
| `Market_Def/功能NPC/真爱-G002` | 0 / 0 | 1 / 1 |
| `Market_Def/功能NPC/真爱666-G002` | 0 / 0 | 1 / 1 |
| **合计（解析后 13 文件）** | **60 / 24** | **5 / 5** |

（语料原文字面共 62 行含 `DelayCall`、9 文件——A20 卡 §3.3 的「56 处」是其中 8 个
`Market_Def`/`MapQuest_def` 文件的行数，是**出现次数**，不是可达次数。）

两处解析层事实（不是本卡实现缺陷，但会缩小「游戏里真能看到」的面）：
1. **QManage 截断缺陷**：同一文件第二次 `#CALL` 时 `LoadCallScript` 直接 `break` 并丢弃父脚本其余行
   （`src/Modules/ScriptEngine/ScriptParsers.cs:160-166`）。QManage 第 21/26 行两次 `#CALL`
   同一 `假人登录脚本.txt` ⇒ 第 26 行之后（含自写 9 处 `DelayCall` 所在的 88/89/96/101/102/118/123/
   128/137 行）**加载期即消失**；解析后只剩 `@假人执行` 展开块里的 1 处。Rust 解析器同口径
   （`mir2-script-tool parse-stats` 的 QManage 摘要与 C# 探针一致：36 records / 38 procs）。
2. 月老 7 处、项链店完成分支等，`DelayCall` 前有已注册动作（`INC`/`MOV`/`GIVE`…），链早退，
   位置不可达（月老全灭、项链店 4 中 3 可达即此消彼长）。

**范围结论**：游戏内**可能到点触发**的 `DelayCall` 位置至多 24 处（上限；标签触发维度另计），
`DelayGoto` 5 处全部位置可达。宿主实现按「注册就派发」的机制照抄，不按可达性裁剪——可达性只是
用来校准「玩家可见面」的说法，不是实现开关。

**阶段 1 结论**：双触发**证实**。按总监 2026-12-06 裁定：默认（Fixed）臂 = 一次调用只触发一次、
`ClearDelayGoto` 同时清两半；`literal` 臂 = 照搬（双触发 + 只清 TimeGoto）；登记反向偏差（§8）。

### 1.6 与「自投 RM 延迟消息」层的关系

oracle 另有一套**延迟消息**机制：`BaseObject.Message.cs:188-206` 的 `SendSelfDelayMsg` 把消息以
`DeliveryTime = now + delay`、`LateDelivery = true` 入 `MsgQueue`（`RM_REFMESSAGE`/`RM_DELAYMAGIC`/
`RM_DELAYPUSHED` 等用它）。**脚本延时跳转不使用它**——没有任何 `SendSelfDelayMsg(RM_…)` 参与
`DelayCall`/`TimeGoto`，两套机制只共享 `HUtil32.GetTickCount()` 的毫秒域。

## 2. Rust 现状

### 2.1 动作侧（已实现一半）

- `crates/script/src/engine/actions.rs` 的 `"ActionOfDelayCall"` 臂：算出 `delay = max(1,nParam1)`、
  `goto_tick`（变量文本 → `get_val_value` → 否则 `now + nParam1`），调
  `set_delay_call(delay, s_param2, npc_id, goto_tick)` —— **只算一份时间**（TimeGoto 公式）并塞给
  一个方法，DelayCall 半边的「起点 + 时长」语义被折叠掉。
- `"ActionOfClearDelayGoto"` 调 `clear_delay_goto()`；`TIMERECALL`/`BREAKTIMERECALL` 同族空实现。
- `crates/script/src/engine/mod.rs:622-630`：`ScriptPlayer` 的 `clear_delay_goto` /
  `set_time_recall` / `set_is_time_recall` / `set_delay_call` **全是空默认**，文档注释已写明它们
  对应 oracle 哪些字段（含 `IsTimeGoto*`），但没有任何生产者读。

### 2.2 生产侧（无任何写入与驱动）

- `bins/game-svr/src/npc.rs` 的 `NpcPlayer`（每脚本调用重建的快照）**没有**任何 delay/time-goto
  字段，`impl ScriptPlayer for NpcPlayer` 未覆写上述四个方法 ⇒ 动作是纯 no-op。
- game-svr 全仓无 `IsDelayCall`/`IsTimeGoto`/`TimeGotoTick` 的读点，也没有到点 drain
  （`docs/script-host-noop-audit-20261023.md` 第 68 行登记「需开卡（P3）」；`P13` 登记
  `set_delay_call` 空默认、无到点回调驱动）。

### 2.3 已有的可复用零件

| 零件 | 位置 | 用途 |
| --- | --- | --- |
| 逐会话持久态 + 脚本前 seed / 脚本后写回的模式 | `SessionGround`（`bins/game-svr/src/lib.rs`，`off_line_flag`/`kick_off_line_tick`/`last_npc`/`p22` 都是这个模式） | 新 `DelayState` 放这里，`NpcPlayer` 加镜像字段 |
| `ScriptEngine.GotoLable(player, actorId, label, false)` 的等价物 | `game_svr::npc::MerchantScriptBook::goto_label(actor_id, player, label, bo_ext_jmp)`（`bins/game-svr/src/npc.rs`） | 按**实体 id** 查商人/固定 NPC 脚本，正是 `FindMerchant(id) ?? FindNpc(id)` 的宿主形态 |
| 生产包装（说词/物品/世界动作/帧） | `run_merchant_goto(...)`（`bins/game-svr/src/lib.rs`，点击/商店/固定 NPC 六处调用） | 到点回调应走同一条包装，避免第二套语义 |
| 每 tick 的 `PlayObject.Run` 宿主段 | `PhaseSet::PLAYER_RUN`（`drain_player_need_recheck_with_magic`/P22/PL-3…）与 `PhaseSet::RECOVERY`（P1/P2） | 到点检查的落位候选（§5.3） |
| 单 tick 墙钟基准 | `host_now = now_ms()`（PLAYER_RUN 段首取一次）与 `NpcPlayer.tick`（构造时注入 `now_ms() as i32`） | 到点比较必须与此同域（不是 `world.clock_ms`） |
| 延迟 RM 队列 | `crates/world-bevy` 的 `refmsg_queue`（`enqueue_delayed`，到点泵） | **不建议**用于本卡（§5.2） |

## 3. 缺口清单

1. **状态缺位**：两组字段没有宿主真源（`SessionGround` 无、`NpcPlayer` 无）⇒ 动作写了没人存。
2. **写回缺位**：所有脚本入口（点击/商店/固定 NPC/组队/QFunction/@Login）都要 seed 与写回
   `DelayState`，与 `off_line_flag`/`last_npc` 同法；漏一个入口就是一个「进了脚本、延时丢了」的缝。
3. **到点驱动缺位**：没有任何每 tick 扫描；且要保证只在「在线、非 Ghost」会话上触发（oracle 的
   `Run` 只对 `!Ghost` 跑）。
4. **回调执行缺位**：到点后要跑 `GotoLable`——必须复用 `run_merchant_goto` 的完整包装（说词帧、
   物品写回、`SENDMSG` 扇出、`WorldAction`），并处理「NPC 已不在/已换图/已下线」的守卫
   （oracle：`FindMerchant ?? FindNpc` 为空 ⇒ 静默跳过；TimeGoto 分支对象引用可能指向已移除 NPC）。
5. **语义裁决缺位**：§1.5 双触发与 `ClearDelayGoto` 半边清理（§1.4）、固定 NPC 强转（§1.3）三处
   怪行为，未定「照搬 / 修掉 + 白名单」。
6. **A20 开关联动**：`MIR2_ORACLE_DEFECTS=literal` 时 346 不注册（A20 字面臂）⇒ 本卡的 346 回调
   只在修复臂可见；345 两臂都该有（oracle 既有）。开关在**注册表**与**回调语义**（若 §1.5 裁决为
   「修掉」）两处生效，必须单源。

## 4. 实现候选

### 4.1 候选 A（推荐）：字段 + Run 轮询（oracle 结构直译）

- `SessionGround` 增 `delay: DelayState`（9 个字段，默认值照 oracle 重置点）；
  `NpcPlayer` 增同样的镜像字段，`ScriptPlayer::set_delay_call/clear_delay_goto` 覆写写镜像；
  所有脚本入口按 `off_line_flag` 的既有写法 seed/写回。
- 新增 `drain_delay_callbacks(...)`：每 tick 对在线非 Ghost 会话，按 §1.3 的两条 `>` 检查，
  命中先清标志再走 `run_merchant_goto`（TimeGoto 半边的 NPC 取 `DelayState` 里存的对象/ActorId）。
- 优点：四处怪行为**逐条可控**（照搬或修掉都能精确表达）；tick 基准与 `host_now` 同域；
  无新消息种类、不动 RM 优先级堆历史（MG-48/S3 的段序证据不受扰）。
- 代价：改多处脚本入口的 seed/写回；回调执行依赖 `run_merchant_goto` 的完整参数表（catalog/
  item_number/npc_vars/shop/sell_off/rng/gm/world），需要把这些上下文接到 drain 的调用点。

### 4.2 候选 B：自投延迟 RM 消息（复用 `refmsg_queue::enqueue_delayed`）

- 动作只入队一条「伪 RM」（`delay_ms = tick - now`），到点泵回调 `GotoLable`；不引入会话字段。
- 优点：接线点少（队列泵已有）；`ClearDelayGoto` 可用 `UpdateDelayMsg` 式删队首同键项（机制已存在）。
- 代价/风险：oracle **没有**这条消息 ⇒ 帧序多一个 `Lowest(255)` 堆项，会改变同批 RM 的堆历史
  与出队序（S3/MG-48 判死的正是这类差异）；不天然复现双触发/半边清理/强转三处怪行为；
  重连/换图/下线时的队列归属要另定。**仅在 §1.5 实测证明「oracle 也只有单次触发」且接受
  顺序差异（R 窗口证据）时才考虑。**

### 4.3 候选 C：混合（推荐形态）= A 的落位 + 队列式守望

字段仍是唯一真源（存档/重连/半边清理都按字段走），但 drain 不做全量扫描：入队一个
「最近到期 tick」的索引，或直接依赖会话数规模（单区数百会话的全量扫描与 P1 恢复同量级）。
本阶段倾向 A/C，全量扫描的量化留到实现阶段的基准。

## 5. 落位与顺序

### 5.1 会话生命周期

- 触发条件：会话在线、`!Ghost`（oracle `Run` 只对可见玩家跑）、且 `world.entities` 里实体存在。
- 离线/掉线：oracle 对象随 `MakeGhost`/`ClearObj` 消失 ⇒ pending 延时**不跨重连保留**；Rust 侧
  同理（`SessionGround` 随会话建立/销毁，不入档）。
- 换图：oracle 不清这两个字段（换图不会重置 `DelayCall*`），回调时按 ActorId 重新 `Find*`。

### 5.2 与 RM 队列的关系

见 §1.6/§4.2：本卡**不走** `SendSelfDelayMsg` 层；`refmsg_queue` 只作为「不要碰」的边界登记。

### 5.3 tick 内位置（待窗口/探针定）

oracle 每 tick 次序：P1/P2（恢复/到期）→ **到点检查** → P21…P32 → `base.Run()`（消息/脚本）。
Rust 宿主段序：`INBOUND` → … → `PLAYER_RUN`（P21…P32）→ `WORLD_TAIL` → `RECOVERY`（P1/P2）→
`FRAMES`。没有任何单一位置能同时匹配「先于 P21…P32」与「先于 INBOUND」：

- **位置 ①`RECOVERY` 段尾（P2 之后）——总监 2026-12-06 已接受采用**：与 P1/P2 的相对次序正确；
  **次序差必须写明**：oracle 在 P1/P2 之后、`base.Run()` 消息泵之前；宿主是 `INBOUND →
  PLAYER_RUN → WORLD_TAIL → RECOVERY`，即本段的到点回调**晚于**本 tick 的客户端命令与 P21…P32。
  到点回调产生的说词/帧因此可能排在本 tick 的 P21 帧之后；**帧序差列为 R 窗口判据**（§6）。
- **位置 ②`PLAYER_RUN` 段首**（`host_now` 取得之后）：与 P21…P32 的次序正确；但仍晚于 INBOUND。
- **位置 ③`INBOUND` 段前（tick 头部）**：与「先于客户端命令」正确；但早于 P1/P2 与 P21…P32。

先按 ① 实现（与 A20 卡 §3.6 的「派发语义」一致的最小改动），把「帧序与 oracle 差一个段」
作为 R 窗口判据交对拍；若对拍出现可观察差异，再按探针结果挪位（②/③ 各有一条牙钉住段位）。

**实现落点（2026-12-06，阶段 2/3）**：`tick_phase_rest` 的 `RECOVERY` 段尾调
`drain_delay_callbacks`。该函数要进程态脚本宿主（`merchant_book`/`npc_vars_base`/GM 通道）⇒
`PhaseSet::PROCESS_ONLY` 增加 `RECOVERY` 位（0x2610d → **0x2630d**，`process_only_mask_*`
用例同步改pin）；区 k 的段集（`M1A_PROD`/`M1A_ZONE_REST`）不含 `RECOVERY` ⇒ `process=None`
分支不受影响（`m1a_bits_do_not_intersect_process_only` 仍绿）。GM 跳线按与点击路径同一份
快照口径装配（`ScriptGmHost` 逐通道）；`CLEARMAPMON`/`MONGENEX` 世界副作用**不接线**
（与固定 NPC 路同口径，部署语料无该用法，非空则 WRN）。

## 6. 判据草案与牙（实现阶段用）

| 判据 | 用例形态 | 牙（改回旧/变异 ⇒ 红） |
| --- | --- | --- |
| P1 状态写：`DelayGoto 100 @x` 后会话 `DelayState` 两半边都点亮、时刻为 `now+100` | 引擎级 + 宿主级（调 `run_merchant_goto` 或点击路径跑真脚本） | 删 `set_delay_call` 覆写 ⇒ 红 |
| P2 到点触发：`now+101` 的 tick 上 `@x` 恰好执行一次（或按 §1.5 实测口径） | 宿主级：构造会话 → 设字段 → 跑 drain → 断言脚本副作用（`GIVE`/帧） | 把 `>` 改 `>=` ⇒ 红；删 drain ⇒ 红 |
| P3 不早触发：`now+100` 当刻（相等）不触发 | 同上 | 同上 |
| P4 `ClearDelayGoto`：清 TimeGoto 后不再触发 TimeGoto 半边；DelayCall 半边按裁决 | 宿主级 | 若裁决「两边都清」则改回只清半边 ⇒ 红 |
| P5 目标缺失：NPC 已移除 ⇒ 静默零帧、标志已清 | 宿主级 | 不置空守卫 ⇒ 红（panic/误触发） |
| P6 字面臂：`MIR2_ORACLE_DEFECTS=literal` 下 346 不触发（A20 字面臂） | 独立进程集成测试 | 去掉开关判断 ⇒ 红 |
| P7 四链回归：项链店/铁匠铺/月老/QManage 各一条端到端（见 §7 阶段 2 的脚本夹具） | 宿主级 | 见各用例 |

**不变量（写进每条用例的判据）**：到点比较严格 `>`（到点当刻不触发）；每 tick 轮询（不是消息驱动）；
**不动** `refmsg_queue`（不新增 RM 项、不改堆序）。tier：**R**（真机对拍：`DelayCall` 链路至少 1 条
窗口证据，判据 = 两次 `SM_MERCHANTSAY` 正文/次序或「一次」按 Fixed 口径；帧序差按 §5.3 的序号差
举证；窗口未跑前不得 `closed`）。

**已落地的用例映射（阶段 2/3，2026-12-06；编译/门待窗口）**：

| 判据 | 落点 |
| --- | --- |
| P1 状态写 | `delaycall::tests::set_delay_call_writes_both_halves` + `delaycall_host_round_trip_single_fire`（跑真脚本 `DelayCall 1000 @later` 后断言会话两半） |
| P2 到点一次（修复臂） | `delaycall::tests::p1_fixed_fires_once_and_clears_both_halves` + 宿主级同用例（`GAMEGOLD +5` 只 +1 次、再 drain 不重复） |
| P3 不早触发 | `delaycall::tests::p3_strict_greater_than` + 宿主级「未到点零执行」段 |
| P4 清除按臂 | `delaycall::tests::p5_clear_delay_goto_arm_split` + `cleardelaygoto_cancels_pending_callback_in_fixed_arm` |
| P5 目标缺失 | `delaycall::tests::absent_target_clears_state_without_firing` |
| P6 字面臂 | 346 未注册由 A20 的独立进程用例（`tests/oracle_defects_literal.rs`）钉住；回调双触发/单边清/非商人推迟由 `delaycall::tests::p2_*`、`p5_*`、`p6_*` 按臂钉住 |
| P7 四链回归 | **窗口阶段**（真机 R），卡面 §7 阶段 5 |

牙（实现随代码落）：把 `poll_run_checks` 的 `>` 改 `>=`、把 `clear_delay_goto` 的 Fixed/ Literal
分支互换、把 Fixed 分支的 `*state = DelayState::default()` 删掉（留双触发）⇒ 上述用例逐条红。

## 7. 工作量切分

| 阶段 | 内容 | 产出 | 门 |
| --- | --- | --- | --- |
| 1 实验 ✅ | C# 侧探针 `DelayCallProbe` 证双触发/清单边/强转跳过（§1.5b）；`--reach` 量化「出现≠可达」 | `mir2-rs/tests/parity/csharp/DelayCallProbe` + `probe-output-20261206.txt` + `probe-output-reach-20261206.txt`，结论入卡 | 已完成（2026-12-06，真 `Run()`） |
| 2 状态层 ✅代码 | `DelayState`（`delaycall.rs`）+ `NpcPlayer` 镜像 + `SessionGround.delay` + 入口 seed/写回（商人/固定 NPC/组队/QFunction/@Login 五路；前四路共用 `npc_player_from_session`+`write_back_player_delay`，@Login 内联） | 代码 + P1/P4 用例 | 五门待窗口 |
| 3 驱动层 ✅代码 | `drain_delay_callbacks` + 落位 ①（`RECOVERY` 段尾，`RECOVERY` 进 `PROCESS_ONLY`）+ `run_merchant_goto` 回调执行与守卫（`online`+`session_in_world` 过滤，`npc_probe_for_delay`） | 代码 + P2/P3/P5 | 五门待窗口 |
| 4 开关与字面臂 ✅代码 | 与 A20 共用 `MIR2_ORACLE_DEFECTS`（注册与回调语义同臂）+ 白名单 **T-326** | 代码 + 登记行 | 五门待窗口 |
| 5 对拍 | 四链夹具 + R 窗口 | 窗口证据 + 卡面回填 | 真机 |

**总监门 #1（2026-12-06，head `1e14d1147`）红→绿留痕**：七门绿；`cargo test --workspace` rc=101，
game-svr lib 2731 passed / 2 failed —— 恰是 §6 的两条宿主级用例
`delaycall_host_round_trip_single_fire`、`cleardelaygoto_cancels_pending_callback_in_fixed_arm`，
且都停在**各自第一条金币断言**（`left: 10  right: 0`）。根因不是延时语义：夹具
`new_with_king_type` 历来给 hero 初始金币 **10**（买/卖/元宝用例共用该口径），两条新用例误按 0 断言；
`left: 10` 即初始值，并非「`GAMEGOLD +5` 跑两次」。处置：**不动夹具**，两条用例一律改为按
`gold0 = rig.game_gold()` 的**增量**断言（首次 drain 不变、到点 +5、再轮询仍 +5 / 取消后不变），
语义与判据未放宽。**窗口复跑（2026-12-06，head `7c0546b6b`，私有 target，-j 4）全绿**：
`cargo test -p game-svr --lib -- delaycall` = 11 passed / 0 failed（`delaycall::tests` 10 条单测 +
`tests::delaycall_host_round_trip_single_fire`）；两条全名 `--exact` 各 `running 1 test` / `1 passed`
（rc=0）。至此红→绿闭环。

## 8. 偏差与开关

- **已实测双触发（§1.5b）**，按总监 2026-12-06 裁定落地：**默认 Fixed 臂 = 一次调用只触发一次**
  （同一动作只走一条半边；实现上 `set_delay_call` 写两半、到点分支去重）＋ `ClearDelayGoto`
  **同时清两半**；**`literal` 臂 = 照搬**（双触发 + 只清 TimeGoto）。两臂共用
  `MIR2_ORACLE_DEFECTS` 单开关，**两处必须一致**：346 注册（T-318）与回调语义同臂，不许只做一半。
- 反向偏差登记 **T-326**（whitelist 行已随实现提交落地：`ExecuteProcessingSys`/`PlayObject.Message`
  的 oracle 锚 + `delaycall.rs` 的 `poll_run_checks` 行号锚 + `npc.rs`/`lib.rs` 的符号锚；探针输出原文
  `mir2-rs/tests/parity/csharp/DelayCallProbe/probe-output-20261206.txt`）：玩家可见变化 = 修复臂下
  `DelayCall`/`DelayGoto` 终端标签只跑一次（oracle 跑两次，`GIVE` 类副作用双发；
  literal 臂会造成 `GIVE` 双发、`ClearDelayGoto` 取消不生效、非 Merchant 的 `TimeGotoNpc` 延后
  一 tick）；引 `src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:3754-3780` 的 `ActionOfDelayCall`、
  `src/M2Server/Player/PlayObject.Message.cs:229-248` 的双检查、`src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:2125-2130`
  的 `ActionOfClearDelayGoto`；写进已知问题清单（`mir2-rs/tests/parity/whitelist.md`）。
- **实现口径登记（`drain_delay_callbacks`，2026-12-06）**：① 每 tick 只取**一次** `now`
  （oracle 每条检查各自 `GetTickCount()`；边界 tick 至多差一 tick，不改变 strict `>` 语义）；
  ② GM 跳线按点击路径的快照口径装配（`ScriptGmHost` 逐通道），`CLEARMAPMON`/`MONGENEX`
  世界副作用**不接线**（与固定 NPC 路同口径，非空时 WRN）；③ 遍历面 = 在线（`online`）且
  `session_in_world` 的会话，`chr_name` 升序；④ 回调脚本的 `map_text` 取轮询时刻的实体
  `map_id`（同 tick 内先前的回调若已 `MAPMOVE`，字面臂第二条会读到新图——oracle 读的是
  `PlayObject.Envir`，语义一致）。
- **literal 臂的异常后效只建模可见结果**：oracle 的非商人 `TimeGotoNpc` 强转异常会**跳过该 tick
  `Run` 余下的全部段**（P21…P32 与 `base.Run()` 消息泵都在 try 块内）；本仓 drain 是独立段，
  无法回滚式跳过，只建模对回调可见的后果（当 tick 跳过 DelayCall、下一 tick 补触发）。
  登记为「oracle 异常路径未建模」；Fixed 臂无此路径。
- **NPC 存在性口径**：oracle 的 TimeGoto 半边是**对象引用**（NPC 被移出世界后仍可 `GotoLable`），
  DelayCall 半边走 `FindMerchant ?? FindNpc`（ActorMgr 注册表）。本仓探针用世界实体表
  （`merchant_lookup` + `npc` 态）近似两者；部署 NPC 为静态装载、运行期不移除 ⇒ 差异不可达。
  若目标缺失 ⇒ 按 P5 静默零帧、标志照清（与 oracle 的 null 查找分支同形）。
- **QManage 截断缺陷（已登记 T-325，本卡不修）**：同一文件第二次 `#CALL` 时解析器直接 `break`
  丢父脚本其余行（`src/Modules/ScriptEngine/ScriptParsers.cs:160` 的 `CallScriptDict` 命中支）
  ⇒ `MapQuest_def/QManage.txt` 第 26 行之后自写 9 处 `DelayCall` 加载期即消失。默认（修复）臂与
  `literal` 臂**都照搬当前解析语义**；修它要改 `#CALL` 语义、波及全量脚本，将来单开解析器卡再议
  （总监 2026-12-06 裁定）。
- **A20 卡口径订正（docs-only 提交）**：A20 卡 §3.3 的「56 处 / 8 文件」读作**出现次数**；本卡复核为
  **原文字面 62 行 / 9 文件、解析后出现 60、过程内位置可达至多 24，QManage 截断再减 9**（§1.5b）。
  A20 卡已加 §3.3b 订正段并指回本卡。
- 固定 NPC 强转（§1.3）：部署不可达 ⇒ **照搬「仅商人可 TimeGoto」的可见结果**（固定 NPC 不跳），
  不模拟异常跳过整段的后效；登记为「oracle 异常路径未建模」。
- 位置 ① 的帧序差（§5.3）：若对拍出现差异，先以 R 窗口证据裁决，再决定挪位；挪位本身不改语义。

### 8.1 两臂差异表（逐行；验收对照用）

单开关 `MIR2_ORACLE_DEFECTS`（**恰等 `literal`** ⇒ 字面臂；其余 ⇒ 修复臂）。**注册（T-318）与回调语义同臂**，
不许只做一半。3 个 oracle 锚：`ActionOfDelayCall`（`src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:3754-3780`）、
`PlayObject.Run` 双检查（`src/M2Server/Player/PlayObject.Message.cs:229-248`）、`ActionOfClearDelayGoto`
（`src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:2125-2130`）。

| # | 行为点 | oracle 字面 | 修复臂（默认） | literal 臂 | 玩家可见差（默认 vs oracle） |
| --- | --- | --- | --- | --- | --- |
| 1 | 一次 `DelayCall`/`DelayGoto` 的字段写入 | 两半全量写 | 同 | 同 | 无 |
| 2 | 同一动作到点后的执行次数 | **同 tick 双触发**（先 TimeGoto 后 DelayCall，label 跑两遍） | **只一次**（谁先到点谁发、两半同清） | 双触发 | 终端 label 的 `GIVE`/`GAMEGOLD`/`showeffect`/对话框等副作用一次 vs 两次 |
| 3 | 两半到点时刻不同（`<变量>` 延迟） | 两次分别在各自时刻执行 | 先到点者执行一次、两半同清 | 同 oracle | 第二次执行被取消 |
| 4 | `ClearDelayGoto` | 只清 TimeGoto 半边，DelayCall 仍到点执行 | 两半一起清（取消生效） | 只清 TimeGoto | 取消真生效 vs 假取消（DelayCall 半边仍触发） |
| 5 | `TimeGotoNpc` 非商人（`GuildOfficial`） | `(IMerchant)` 强转抛异常被 `Run` 的 catch 吞：当 tick 余下检查（DelayCall）跳过、**该 tick `Run` 余下段也跳过**（P21…P32/base.Run），DelayCall 下一 tick 补触发 | 不区分 NPC 类型，照常到点执行一次 | 只建模「当 tick 跳过 DelayCall、下一 tick 补触发」；**`Run` 其余段被跳过这点未建模** | 非商人 NPC 的延时回调不推迟一 tick。**部署语料不可达**：345/346 的执行者 NPC 全是 Merchant（QManage/QFunction 是隐藏 `Merchant`，Market_Def 是 `MerChant`）⇒ 构造级可达 |
| 6 | 目标 NPC 已不在 | TimeGoto 半边是对象引用仍可执行；DelayCall 半边 `FindMerchant ?? FindNpc` 为 null ⇒ 零执行 | 世界实体探针（`merchant_lookup`+`npc` 态）：缺失 ⇒ 零执行、状态照清 | 同 oracle 分支形态（Absent ⇒ TimeGoto no-op；DelayCall 零执行） | 部署不可达（NPC 静态装载、运行期不移除） |
| 7 | 346 与回调的联动 | 346 未注册 ⇒ DelayCall 链静默跳过 | 346 注册（A20 T-318）+ 本卡回调语义 | 346 不注册（A20 字面）+ 回调照搬 | 修复臂下 DelayCall 链第一次真正派发；literal 臂全链仍断 |
| 8 | tick 内时序 | P1/P2 之后、P21…P32 之前 | RECOVERY 段尾（P21…P32 之后） | 同修复臂 | 回调的脚本帧晚一批（R 窗口判据，§5.3） |
| 9 | 每 tick 时间基准 | 每条检查各自 `GetTickCount()` | 每 tick 取一次 `now` | 同修复臂 | 边界 tick 至多差一 tick，不改变 strict `>` 语义 |

## 9. 未决问题

**阶段 1 已答（2026-12-06 探针，原文见 `probe-output-20261206.txt`）**：
1. **是双触发**（`delaygoto_terminal` 一次 `Run` Gold=2；链尾 `..._two_runs` Golds=[0,2]）。
2. 同一 `Run` 内先 TimeGoto 后 DelayCall；标签若首动作再发 DelayGoto 可刷新第二检查（当 tick 只一发）。
3. **ClearDelayGoto 不清 DelayCall 半边**（`clear_isolated`：`IsTimeGoto=False`、`IsDelayCall=True`）。

**仍待答**：
4. 到点回调的**帧序**相对 P21…P32 与客户端命令（§5.3）——决定 drain 落位。
5. `DelayCallNpc` 指向的 NPC 在换图/消失后的行为（`FindMerchant ?? FindNpc` 为空 ⇒ 静默）。
6. 重连/存档：oracle 不持久化 ⇒ Rust 也不入档；但 `DB_SAVEHUMANRCD` 的字段面是否需要
   （oracle 的 `SaveRcd` 不含这两组）——确认后登记「不入档」。

## 10. 附：本卡不做

- `TIMERECALL`/`BREAKTIMERECALL`（`IsTimeRecall`/`TimeRecallTick`，同族空实现）——另卡。
- `SETOFFLINE`/`OffLineFlag` 的 kick tick 驱动（同族时间态，已有 T-86 登记）。
- RM 自投消息层本身（`refmsg_queue` 的 S2/S3/S4 演进）——不动。
