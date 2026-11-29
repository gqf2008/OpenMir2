# `RM_*` 下发队列化 — 决策依据设计稿（2026-11-29，openmir2-56）

> **性质**：`openmir2-refmsg-queue-model.md` 的决策依据文档（Owner 拍板"做不做/何时做/接受多少代价"用）。
> **硬边界**：纯设计稿 + 只读机检（grep/计数/读实现），零产品代码改动、零 golden 变更。
> **挂靠**：本卡是 `openmir2-tick-frame-priority-queue.md`（opc-19 定的"唯一出口"卡）的下发面子集；
> 落地不得另起炉灶，载具就是该卡已定义的**每收件人 `NetPriorityQueue`**。
> 机检基线 commit：`26e4210d5`（本车道分支，含 master `5fd360754` 合流）。数字会漂移，引用时带 commit。

## 0. 结论摘要（TL;DR，给 Owner 的三句话）

1. **该做，且真正的成本不是性能**——队列化每 tick 增量在 2000 在线下约 **0.02–0.2ms（推算）**，
   占稳态 work p50 65.25ms 的 **<0.4%**，低于测量噪声；4k 规模下 <work 的 2%（推算）。
   真正的代价在**等价性风险**：装置序基准化前置（§3 阶段 0）+ 跨拍驻留语义的取舍（§4 R1）。
2. **该何时**：跟着 MG-48 的两支未验臂走。全量队列化（含非延迟 RM 占队列位）同时是
   MG-48 已登记根因假设（"堆历史差一段"）的**判别实验**——队列化落地即判死活，一石二鸟。
   除此之外无排期压力：STRICT 面 0 差异（`openmir2-10` 独立口径），现状不产生错误伤害。
3. **接受多少代价**：一次装置面改造（`Sent` 补 `delivery` 或全量 `StepDrainMs=1` 重出）+
   45 处直发点的机械改写 + 按 §6 逐条拆放宽后的全量回归。性能上无可见代价（推算）；
   回滚开关建议做成 env 双路切换（§3 阶段 2），可随时退回直发。

---

## 1. 改什么：落点方案

### 1.1 目标模型（oracle 逐条对应，锚 = 卡面 §1，此处只列对应关系）

| oracle | Rust 现状 | 队列化后 |
| --- | --- | --- |
| `SendRefMsg` 坐标扫描（`BaseObject.Message.cs:383`，±`SendRefMsgRange`=12） | `broadcast_ref_msg_opt` → `send_ref_msg_to_targets` → `hear_targets`（同窗口语义） | **扫描不变**（本卡不触 `hear_targets`；500ms 收件人缓存 `SendRefMsgTick` 亦不动） |
| `SendMsg` 尾部统一入队 `MsgQueue.Enqueue(msg, (byte)wIdent)`（`BaseObject.Message.cs:181`） | 直发族 **绕过队列**：`tx.send(SimToGate::SendFrame)`，序 = 调用序 | 直发族改 **push 进宿主级每 tick `TickFrameQueue`**（每收件人一条 `NetPriorityQueue`，键 = `(byte)RM ident`） |
| 自延迟 `SendSelfDelayMsg` 键 = `MessagePriority.Lowest`(255)（卡 §1，golden `Rm.priority` 可证） | `self_delay_msgs` 独立队列（只装延迟消息） | 不变（自延迟不入下行队列；**但见 §4 R1——堆历史问题**） |
| 出队：收件人 `Run()` 的消息循环（每 50ms 周期一次），优先级升序 | 直发即出；缓冲族（`SpellFrameBuf`/`TickFrameQueue`）**逐效果体自建自冲** | **每 tick 恰一次 flush**，落点 = 生产 `PhaseSet::FRAMES` 相位（`lib.rs` `if phases.has(PhaseSet::FRAMES)`，现打 `drain_run_state_expiries` 等的段）；flush 语义 = 现 `TickFrameQueue::flush`（在线校验 + 逐收件人出队 + `tx.send`） |

### 1.2 四叉堆语义与「同优先级序」（**订正卡面 §1 的一处表述**）

本仓 `NetPriorityQueue`（`crates/world-bevy/src/msgqueue.rs`）是 **.NET 8 `PriorityQueue` 四叉最小堆的
逐操作复刻**（`Vec<(T,u8)>` 承载，enqueue = 尾插+上浮、dequeue = swap_remove+下沉），并有
**同优先级出队序 = 四叉堆序、非 FIFO** 的实测牙：同优先级 3 条出队 `[0,2,1]`、4 条 `[0,3,2,1]`
（dotnet 实跑结果，`msgqueue.rs` 测试 `ties_dequeue_in_four_ary_heap_order` 钉死）。

⇒ 卡面 §1「同优先级按入队序」**不精确**：oracle 客户端可见的同优先级序 = **堆布局历史依赖**
（入队序 + 中途出队/swap_remove 的历史共同决定）。设计含义：

- 队列化要做到「与 oracle 同序」，仅"键相同"不够，必须让**每收件人队列的入队序列与 oracle
  `MsgQueue` 同序列**（含非延迟 RM 是否占位——见 §4 R1 / MG-48 假设）；
- 现有 `TickFrameQueue` 的 `order: Vec`（跨收件人首次入队序）是**发送批序**，不是堆语义的一部分，
  保留（它与 oracle 跨收件人不可观测的结论一致：每 socket 各有 `MsgQueue`，跨 socket 先后非线上面）。

### 1.3 直发点普查（本次机检，口径=非注释非定义的 `name(` 调用点）

| 符号 | 卡面数（旧，grep -c 口径） | 本次精确数（`26e4210d5`） |
| --- | --- | --- |
| `broadcast_ref_msg` | 9 | **6** |
| `broadcast_ref_msg_with_self` | 30 | **24** |
| `broadcast_ref_msg_with_self_at` | 3 | **2** |
| `send_self_frame` | 12 | **11** |
| `send_ref_msg_to_targets` | 3 | **2** |
| **直发合计** | 57 | **45**（另有公共核心 `broadcast_ref_msg_opt` 5 处调用，多为族内） |
| `push_actor` / `push_broadcast_cached` / `push_socket`（缓冲族） | 44 | **55**（含族内互调） |

（漂移原因：旧口径把定义行与注释计入。**两口径都登记**，落地前以当时 head 重普查一次。）

更宽的口径（`route_to_gate(`，`openmir2-tick-frame-priority-queue` 卡 §3 的清单法）：
lib.rs 现约 **141** 处 raw（含定义/注释；旧卡 130）。**本卡范围 = 上表 45 处"广播族直发"**；
`route_to_gate` 的其余直发（GM/购物/行会/掉落等单发路径）属出口卡的全量范围，**不在本卡强制面**，
但阶段 2 的载具（宿主级 TickFrameQueue）对它们同样可用（见 §4 R4 的未登记面说明）。

### 1.4 缓冲族收敛

`SpellFrameBuf`（44/55 处）与三处 handler 局部 `TickFrameQueue`（换装 752/52、eat 通知泵、657）
现状是**逐效果体自建自冲**——同一次施法里与直发族形成两个序（卡 §2 的结论）。阶段 2 统一为：

- **一只宿主级 `TickFrameQueue`**（生命周期 = 一个 tick，挂在 `HostLoop` 上与 `ground_sessions`
  同级；`tick()` 开头 `take`、FRAMES 相位 flush）；
- 45 直发点全部改 `push`；缓冲族的 `push_actor`/`push_broadcast_cached` 改投同一只
  （`push_socket` 的 socket 直投语义保留在 flush 内部）；
- flush 点 = FRAMES 相位（生产已有段），**子 tick 内所有帧的先后交给堆键**——这正是
  `openmir2-tick-frame-priority-queue` 卡反例（"延后冲刷不是解"）的正确解：252 类帧排 657 后
  靠的是键 252 > 155，不是冲刷时刻。

---

## 2. 性能代价量化（**实测基线 + 推算增量，逐项标注**）

### 2.1 实测基线（引用，非本卡产出）

| 指标 | 值 | 来源 |
| --- | --- | --- |
| 2000 在线稳态 work（1 线、需求自抑） | **p50 中位 65.25 / p95 113.48 / p99 中位 123.69 / max 474 ms**；SLOW tick p99 129.5 | `l25-capacity-campaign-20261123.md` §3（上界近似，非 open-loop 真值） |
| 2000 档 load_gate（另一口径） | tick **P50 31 / P90 125 / P99 201 / max 390 ms**，RED 仅 P99>100ms | `capacity-curve-release-20261121.md` |
| 2k→4k work 斜率 | 113.24 → 169.47 ≈ **1.50×**；1 万外推 ≈ 280ms/tick（推算） | `l25-capacity-campaign-20261123.md` §5 |
| **下行帧量 @2k（实测）** | 单线 flushed 中位 **767–844 帧/s**（3 线每线 146–175） | 同上 §59 |
| 帧面广播段 @4k（实测） | `HostAoiMonsterWalk` **17.64ms/tick**（O(走位者 × 收件人扇出)，走位下行广播主成本） | `l25-4k-tick-cost-attribution-20261123.md` |

### 2.2 队列化每 tick 增量（**推算**，leader-hypotheses：落地前需以 TICKPROF 实测校准）

每帧增量 = 直发（1 次 `tx.send`，unbounded 通道锁+节点 ~40–80ns）→ 队列（`Vec` 尾插 + 上浮
≤3 次交换 + 出队 + 原 `tx.send`）≈ **+50–150ns/帧**；另有每收件人队列容器分配（现 `flush` 的
`remove`+`take` 形态，每收件人每轮 1 个 `Vec`+HashMap 项，~50ns）。

| 规模 | 帧/tick（推算） | 队列增量/tick（推算） | 占基线 |
| --- | --- | --- | --- |
| 2000 | 767–844 帧/s ÷ 5 tick/s ≈ **155 帧** | ≈ 155×150ns + ~100 收件人×50ns ≈ **0.02–0.05ms** | **<p50 65ms 的 0.1%**，低于测量噪声 |
| 4000 | 帧量随扇出超线性（走位广播主导）⇒ 300–600 帧（推算） | ≈ 0.05–0.2ms；帧面段（HostAoiMonsterWalk 17.64ms）内的堆操作摊 **5–15% ≈ 0.9–2.6ms** | <work 169.47ms 的 **2%** |

**可见性结论（推算）**：2k 完全不可见；可见阈值在 **4k+ 或走位扇出主导的负载**，且表现为
帧面段 +1–2ms 级——不改变任何 load_gate 判定（P99 201ms 的红与队列无关，队列增量不进 P99
的病因子——诊断尖峰/满扇出才是）。**每 tick flush 轮 ~2000 个容器分配**是唯一值得在实现时
顺手规避的点（`TickFrameQueue` 保留容器复用、只 `clear` 不 `remove`，零语义差）。

**性能不是本卡的决策变量**；决策变量是 §3 阶段 0 的装置改造与 §4 R1 的语义取舍。

---

## 3. 分期方案（验收判据 + 回滚开关）

### 阶段 0（前置，必做；纯装置面）

- **做**：台账 `Sent` 补 `delivery` 字段（`Rm` 已有），或全量 `StepDrainMs=1` 重出 42 份 magic golden。
  两者取一；前者一次到位（卡 §3.3 的"可判定改进"）。
- **验收**：卡 §3 的普查从"上界 127"变为可判定数；`openmir2-10` 的 STRICT/RELAXED 两口径可复核。
- **回滚**：不需要（装置字段纯增量，旧比较面零变化）。

### 阶段 1（stopgap，**可整段跳过**——卡 §5 原话，本稿维持该判断）

- **做**：仅 8/37 支——`RM_PUSH` 派生帧（SM_BACKSTEP）与共享尾 `RM_MAGICFIRE` 派生帧收进同一
  `SpellFrameBuf` 统一 flush（写集：8/37 分支 + `finish_spell_tail` 调用点）。
- **验收**：`firewind`/`energyrepulsor` 两 stem 的 `real_rust_ledger_*` 严格序绿；其余 stem 不动。
- **回滚**：站点级（revert 该分支即可，无全局状态）。
- **跳过判据**：若阶段 2 排期确定且装置基准化完成，直接做阶段 2、跳过本段（做了也要按 §6 表第 3 行删）。

### 阶段 2（全量切换，本卡主体）

- **做**：宿主级每 tick `TickFrameQueue`（容器复用版）+ 45 直发点改 push + 缓冲族投同队 +
  FRAMES 相位统一 flush（§1.4）。
- **回滚开关**：**env 双路**（如 `MIR2_REFMSG_DIRECT=1` ⇒ 直发旧路，缺省走队列）——45 处调用点
  各留一个 `if` 分口；开关仅逃生用，**验收必须在缺省（队列）路径**做。回滚 = 翻 env，不改代码。
- **验收（按"比较面有多宽"分层，卡 §7 的表在此生效）**：
  1. 宽面 12 stem（fireboom/fireboom47/lightflower/snowwind/grouplightening/lightning-11/
     lightning-45/fireball/fireball-5/firecharm/hbfireball/showhp）——队列化后**预期转绿**
     （53↔638、656↔31 两组换位归位）；若红 = 队列模型与 oracle 堆历史不同构，按 §4 R1 处置；
  2. marker 6 stem：删 `frame_order_scope` 后按宽面复判（§6 表第 1 行）；
  3. 窄面/裁剪/多重集 stem（skeleton/sinsu/angel/holyshield/groupdeding）：**"红不了 ≠ 没问题"**
     ——不拿全绿当帧序对齐的证据；
  4. 全量 `--lib` + 全部 magic 比较器 + **MG-48 两支（`monster` 成功臂、`stone_time20`）在不放宽
     比较器下转绿**——这是队列化的判别实验价值：转绿 ⇒ MG-48"堆历史"假设升级为已证并删卡面
     该节；仍红 ⇒ 假设被推翻，登记"跨拍驻留差异"为残余（见 §4 R1）。
- **性能验收**：TICKPROF 对照（2k 臂 work p50/p99 前后差 ≤ 噪声带；推算 <0.1%，实测确认）。

### 阶段 3（收尾）

- 删阶段 1 站点改动；按 §6 表拆放宽 1/2/3；`parity-gap-magic.json` 的 MG-48 两条移入已验
  （前提=上一条的转绿）；普查脚本（卡 §3.2）重跑一次留档。

---

## 4. 风险与未登记面清单

**R1（最高优先，语义取舍）跨拍驻留**：oracle 的每收件人 `MsgQueue` 是**持久的**——未出队项
（尤其 255 自延迟与低优先级帧）跨 50ms 周期驻留，堆布局历史跨拍延续；Rust 现自延迟队列也是
持久的，但**下行帧若做成"每 tick 清队"**（现 `TickFrameQueue` 语义），堆历史每拍归零 ⇒ 与
oracle 的等键序仍可差一拍（MG-48 的同一类效应，只是换了触发器）。设计取舍：
**(a) 每 tick 清队**（简单，等键序风险残留，MG-48 可能不转绿）；**(b) 持久队列、只出队到期项**
（忠实 oracle，但 flush/在线校验/丢弃语义要重做，写集扩大）。**本稿建议 (a) 起步、以 MG-48
两支的转绿为判据决定是否升 (b)**——这正是"队列化即判别实验"的另一半。

**R2 装置序不是 oracle 序**：golden = pass 内优先级 + pass 间时间（多 pass 排水）；不先做阶段 0
就切阶段 2 = "修了产品、红了装置"（卡 §5 前置原文）。**这是排期上唯一硬前置。**

**R3 due/latency 面的既有 artifact 被扰动**：heal 53 帧 due=0（装置 artifact，两侧一致）、
施法批 due=0 建模约定等，flush 点改变可能改这些 **artifact 的承载面**。阶段 2 验收必须
全量 magic 比较器（含 due 面）而非只看帧序。**未登记登记**：本卡此前未逐 stem 盘点
"哪些 golden 的序判据依赖现直发调用序恰巧一致"（卡 §4 的"恰好同序"层）——阶段 2 的预期红
清单（§3 阶段 2.1）需在装置基准化后重算一次，本稿不预填数字。

**R4 未登记面（无判据面的迁移）**：本卡 45 点之外的直发（`route_to_gate` 宽口径：GM 应答、
购物、行会、掉落、走位广播、warrskill、readbook 等约 150 处 raw）**没有任何帧序判据面**——
迁移它们是"朝 oracle 走但没有验收"。设计取舍：阶段 2 只迁本卡 45 点（有判据面）；宽口径
归 `openmir2-tick-frame-priority-queue` 卡的全量范围另行排期。**两卡必须显式分工，否则
"唯一出口"卡与本卡的责任边界会糊掉。**

**R5 怪物收件人与跨服**：`WantRefMsg` 支（怪物收件人的下行）与 `SS_208` 跨服无接收端（T-113）
在现直发与缓冲两族都有特判；队列化时这两支的"收件人不在在线表 ⇒ 丢弃"语义照抄现 `flush`
（已实现），但需要逐点核（`hear_targets` 的怪物过滤不变）。

**R6 每 tick flush 的在线校验成本**：现 `flush` 对每收件人做 `online.iter().any(...)` 线性扫
——2k 收件人 × 2k 在线 = O(n²) 一拍 4M 次比较（推算 ~1-3ms）。实现时改为
`OnlineRegistry` 的 (gate,socket) 索引查表（该表已有 `find_linear_actor`，补一个按 (gate,socket)
的直查即可）。**这是队列化唯一可能超估算的性能点，已识别、有既修法。**

**R7 普查数字漂移**：45/55/141 都是快照值（§1.3），落地前以当时 head 重普查并 diff 一次；
新 stem/新帧族的加入会改变阶段 2 的预期红清单。

---

## 5. 一句话给排期

阶段 0（装置）先走、无风险；阶段 2 是否开工的真正扳机是 **MG-48 两支的判死活**与 Owner 对
"等价性风险换 STRICT 帧序对齐"的接受度——性能从不是理由（推算 <0.4%@2k）。

---

## 6. 阶段 2 分段执行方案（2026-11-29 开工令落地分解；每段=独立提交+金标对照+门禁）

### 6.0 关键架构判定（开工前核实）

阶段 2 的真形态**不是**"TickFrameQueue 换壳"——MG-48 两支的判别实验要求的是
**oracle MsgQueue 全模型**：每收件人**一条队列装全部 RM**（即时项 prio=(byte)ident、
延迟项 prio=255 同队），泵=GetMessage 语义（B17 已复刻）——即时项**占队列位**
（堆历史），这才是 MG-48"堆历史差一段"假设的判别条件。现有
`self_delay_msgs`（只装延迟）+ 直发/SpellFrameBuf（即时）必须**合并**为该统一队列。
载具=b4-per-actor-queue-blueprint（施工图 §12 已被 pilot 批偏离过一次，§12.4 补记在案）。

### 6.1 分段

| 段 | 内容 | 验收 | 预估 |
| --- | --- | --- | --- |
| S1 | **统一队列骨架**：world-bevy 新增 per-recipient 统一 MsgQueue（`enqueue_all`：即时项 prio=(byte)ident、延迟项 255；`pump_due`：GetMessage 语义=现 B17 泵复用）+ env 双路开关 `MIR2_REFMSG_DIRECT`（缺省=队列路径；置 1=旧直发+旧自延迟队列）。**零站点转换**（纯骨架+开关，行为面不变） | 全量 lib + 234 驱动 + 57 比较器全绿（双路各跑一次抽查）；变异=开关翻转不改行为（恒等牙：两路输出逐字节同） | 中 |
| S2 | **首组站点转换**：showhp 面（最小宽面 stem——1100 家族 2-3 处直发）切统一队列；驱动侧经同一生产调用点取帧（经 `tick_phase_rest` FRAMES 相位——MG-12 端到端已证 rig 可达） | showhp 比较器绿 + 全量 234/57 绿 + 变异（队列 push 摘除 ⇒ 红） | 小 |
| S3 | **宽面 12 stem 组**：fireball 系效果体直发/缓冲点全部切统一队列（53/31/656/638 同队） | 宽面 12 stem 比较器绿（**若红=金标需改写 ⇒ 停报**——那是"装置多 pass 序=可复现 oracle 行为"假设的判定点） | 中 |
| S4 | **MG-48 判别面**：mabmabe 系（stone_time20/monster 两支）切统一队列（即时 RM 占位生效） | 两支**不放宽比较器转绿** ⇒ 堆历史假设升级已证、MG-48 两条移入已验；仍红 ⇒ 假设推翻、登记残余停报 | 小 |
| S5 | **剩余直发族**：GM/购物/行会/掉落等无判据面站点（route_to_gate 宽口径余量）+ 阶段 1 的 spell_buf 站点级收口删除（§6 表第 3 行）+ faithful 支复核 | 全量门绿 + firecharm/MG-48 面绿 | 中 |

### 6.2 硬边界与停报点

- 生产调用点 = `tick_phase_rest` FRAMES 相位的统一 flush（rig 可达性已由 MG-12 端到端实证）；
  变异打 flush 调用（摘除 ⇒ 帧消失 ⇒ 端到端牙红）。
- **S3 是假设判死点**：宽面 stem 若队列化后红（金标多 pass 序 ≠ 队列化序）= "oracle 装置
  单遍排水序可由产品队列复现"假设证死 ⇒ 停报裁定（金标按 StepDrainMs=1 重出 vs 队列模型
  修正），**不许顺手改金标**。
- 每段红即停报照旧；双推送审不自行并；全量门总监侧复验。

### 6.3 与 faithful 面的互锁

faithful 支（firecharm/MG-48 的 FaithfulPump 金标）的装置=**旋转真机泵**（B17）——统一队列的
`pump_due` 必须保留 rotate=true 形态（`deliver_self_delay_msgs_impl` 原样保留，S1 的双路
开关同时覆盖泵语义选择）。MG-48 判别（S4）用的是 rotate=true + 即时项占位 ⇒ 与
faithful 面的旋转语义同源，不冲突。

### 6.4 S2 选组修正 + 代码级判别（2026-11-29 开工核实）

**修正**：设计稿原选 showhp 面——**核实为无直发面**（其 1100/657 帧全走 SpellFrameBuf
缓冲族：`b3_outcome_frames` 的 `push_open_health`/`push_charstatuschanged`）。
真首组 = **`finish_spell_tail_with`（共享法术尾，lib.rs:18432）**：638 直发广播
（`broadcast_ref_msg_with_self`，:18506）+ 即时 640 回退（`buf.push_socket`/
`send_self_frame`，:18552 区）——服务**全部施法 stem**（金标覆盖最宽，宽面 12 stem
的 638 面全部经过它）。

**S2 写集（判别完成）**：
- `SimState` 增 per-recipient 统一队列（复用 S1 `RecipientMsgQueue` 形态或
  `self_delay_msgs` 扩容为全模型——S1 骨架接口已按此设计）；
- `finish_spell_tail_with` 的 638 广播 + 即时 640：env 关（队列路）⇒ 入统一队列；
  env 开（DIRECT 路）⇒ 原直发（恒等牙面）；
- 同位置新 pump-drain（生产调用点）出帧 → SpellFrameBuf 原路径下发（帧字节恒等、
  顺序=队列优先级序）；
- 交互注意：`buf: Option<&mut SpellFrameBuf>` 参数与阶段 1 spell_buf 站点收口的
  互斥/共存需在实现时逐调用点核（8/37 臂传 spell_buf、其余传 None）。
- 恒等牙：DIRECT=1 与队列路双驱 ledger 逐字节同（首组面）。

S2 实现（下一会话续）：本判别+写集已完备，接口/交互点已标注。
