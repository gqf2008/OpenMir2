# openmir2-delaycall-followup — `set_delay_call` 到点回调 + `DelayGoto(345)` 语义（阶段 0 设计件）

> 状态：**阶段 0（设计/勘察，未实现）**，2026-12-06，作者 openmir2-orchestrator；分支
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

这是**推断**，不是实测。出现双触发的先决条件：第一条 `GotoLable` 没有把 `IsDelayCall` 或对局
状态改掉（它只清 `IsTimeGoto`）、且两次检查落在同一 tick。**阶段 1 必须先用 C# 侧探针证实/证伪**
（见 §7 实验 1），再决定实现口径。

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

- **位置 ①`RECOVERY` 段尾（P2 之后）**：与 P1/P2 的相对次序正确；但晚于本 tick 的 INBOUND/
  PLAYER_RUN ⇒ 到点回调产生的说词帧会排在本 tick 的 P21 帧之后（oracle 是之前）。
- **位置 ②`PLAYER_RUN` 段首**（`host_now` 取得之后）：与 P21…P32 的次序正确；但仍晚于 INBOUND。
- **位置 ③`INBOUND` 段前（tick 头部）**：与「先于客户端命令」正确；但早于 P1/P2 与 P21…P32。

先按 ① 实现（与 A20 卡 §3.6 的「派发语义」一致的最小改动），把「帧序与 oracle 差一个段」
作为 R 窗口判据交对拍；若对拍出现可观察差异，再按探针结果挪位（②/③ 各有一条牙钉住段位）。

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

tier：**R**（真机对拍：`DelayCall` 链路至少 1 条窗口证据，判据 = 两次 `SM_MERCHANTSAY` 正文/次序
或「一次」按实测口径；窗口未跑前不得 `closed`）。白名单号落地时用 `next_t.py` 预约。

## 7. 工作量切分

| 阶段 | 内容 | 产出 | 门 |
| --- | --- | --- | --- |
| 1 实验 | C# 侧探针证 §1.5 双触发与 §5.3 帧序（构造一条 `DelayGoto 50 @x` 链，`@x` 发 `SysMsg`/`SENDMSG`，数次数与次序）；顺带证 `ClearDelayGoto` 半边语义 | `probe` 产物 + 结论入卡 | 不编译 Rust；C# 侧探针跑在 oracle 栈 |
| 2 状态层 | `DelayState` + `NpcPlayer` 镜像 + 入口 seed/写回（点击/商店/固定 NPC/组队/QFunction/@Login 六路） | 代码 + P1/P4 用例 | 五门（见工单） |
| 3 驱动层 | `drain_delay_callbacks` + 落位 ① + `run_merchant_goto` 回调执行与守卫 | 代码 + P2/P3/P5 | 五门 |
| 4 开关与字面臂 | 346 开关联动（P6）+ 白名单（T-31x 预约） | 代码 + 登记行 | 五门 |
| 5 对拍 | 四链夹具 + R 窗口 | 窗口证据 + 卡面回填 | 真机 |

## 8. 偏差与开关

- 若 §1.5 实测为「oracle 双触发」：实现照搬双触发（默认 Fixed 臂 = oracle 真行为）；**不**额外
  加语义修（修掉双触发会让 `GIVE` 只发一次，与 oracle 字面不同，需 Owner 裁定并另立 T 号）。
- 若裁决「清半边修掉」（`ClearDelayGoto` 两边都清）：属反向偏离，加 `MIR2_ORACLE_DEFECTS` 新臂
  语义并登记白名单（与 T-317/T-318 同一开关，落地时在开关模块里加消费点，**不**新开环境变量）。
- 固定 NPC 强转（§1.3）：部署不可达 ⇒ **照搬「仅商人可 TimeGoto」的可见结果**（固定 NPC 不跳），
  不模拟异常跳过整段的后效；登记为「oracle 异常路径未建模」。
- 位置 ① 的帧序差（§5.3）：若对拍出现差异，先以 R 窗口证据裁决，再决定挪位；挪位本身不改语义。

## 9. 未决问题（阶段 1 必须回答）

1. 同一动作是否**双触发**？（§1.5；决定所有用例的「恰好一次」还是「两次」口径）
2. 双触发时两次 `GotoLable` 的**先后**与 `IsDelayCall`/`IsTimeGoto` 清除次序（代码表明同一
   `Run` 内先 TimeGoto 后 DelayCall；需实测确认没有中间态阻断）。
3. `ClearDelayGoto` 之后 `DelayCall` 半边是否仍触发？（代码推演：是；需实测）
4. 到点回调的**帧序**相对 P21…P32 与客户端命令（§5.3）——决定 drain 落位。
5. `DelayCallNpc` 指向的 NPC 在换图/消失后的行为（`FindMerchant ?? FindNpc` 为空 ⇒ 静默）。
6. 重连/存档：oracle 不持久化 ⇒ Rust 也不入档；但 `DB_SAVEHUMANRCD` 的字段面是否需要
   （oracle 的 `SaveRcd` 不含这两组）——确认后登记「不入档」。

## 10. 附：本卡不做

- `TIMERECALL`/`BREAKTIMERECALL`（`IsTimeRecall`/`TimeRecallTick`，同族空实现）——另卡。
- `SETOFFLINE`/`OffLineFlag` 的 kick tick 驱动（同族时间态，已有 T-86 登记）。
- RM 自投消息层本身（`refmsg_queue` 的 S2/S3/S4 演进）——不动。
