# 同图高密度 AOI 广播量与丢弃率（卡 `openmir2-aoi-broadcast-volume-samemap`）

- 卡：`openmir2-aoi-broadcast-volume-samemap`（tier **L**，`window_required=false`，`write_set=["docs/"]`）
- 作者：`openmir2-47`（worktree `.worktrees/aoi-volume-doc`，分支 `card/aoi-volume-doc`）
- 基线：`walgit/master` @ `546ac6b33`
- 性质：**观测/分析，docs-only**。不改 AOI、不改网关、不改协议，不写看板。
- 数据：只用既有窗口归档（2026-11-15 两次 500 档、2026-11-16 1000 档 D3/D1、2026-11-15 N1/N4 冒烟），
  **未重跑任何窗口**。

## 0. 结论（先读）

1. **每动作广播帧（fanout）**：500 同图、每假人 1 条 `CM_TURN`/秒的夹具下，稳态全窗均值
   **432.5 帧/动作**（320.9s 窗口）与 **430.0 帧/动作**（380.7s 窗口）；区间级 p50 **429.0 / 437.5**、
   p90 **466.7 / 460.1**（样本单位是 5s 区间，不是逐动作）。
2. **折算收件人**：oracle 的 `RM_TURN` 收件人支对**每个收件人**发 `SM_TURN`（ident 10）+
   `SM_FEATURECHANGED`（ident 41）两帧 ⇒ 两轮平均收件人 **≈216 / 215**，即 499 个同图同伴中
   约 **43%** 在 ±12 格广播范围内。总广播量是「动作数 × 2 × 在范围内收件人数」，**不是**全图 499。
3. **丢弃率**：**76.2% / 73.3%**（分母 `drop/(drop+sent)`，稳态窗），与卡面两轮 **76% / 73%**
   （累计口径）一致；区间 p50 76.5% / 73.1%，两轮同向。
4. **按 ident**：丢弃帧的 **99.95%** 是 ident 10/41 各半（41=49.9788%、10=49.9744%），top5 占
   **99.9998%**；送达侧同构（10=49.31%、41=49.30%）。通道丢弃**不按 ident 选择**，整条非关键
   通道一起丢；turn 对占了几乎全部流量。
5. **浪费来自哪里**：**观察者集合过大是主因**（每动作 2×K 帧、K 随同图密度增长）；
   turn 对里的 ident 41 与 10 载荷部分重叠，是「语义可合并」的次因（理论上限 = 50% 的 turn 流量）；
   本夹具**没有同帧字节重复的证据**；**按 tick 合并**在本夹具**零收益**（动作率 0.80–0.91 次/
   假人/秒，低于 tick 频率）。
6. **口径警告**：76%/73% 是 1 次转身/秒/假人的**合成负载**结果，也是 **Rust 网关非关键通道的
   策略读数**，**不是 oracle 的丢帧读数**，更不是生产丢帧率（真实玩家动作频率未测）。
7. **200 档同口径 = MISSING**：归档里没有任何 200 档带 `gate_stats` 的窗口；200 档数字不得由
   500 档或其它夹具外推。
8. **同图 = 最坏情况**：成立。1000 档分散点（D1）已存在（同图 D3 丢帧率 93.7% → 6 图 D1 79.8%，
   丢弃帧数 −69.5%），但 **500 档分散仍未测**；本卡**不得**据此直接改 AOI。

## 1. 口径与数据

### 1.1 定义

- **动作** = 1 条 `CM_TURN`。夹具每假人每 1000ms 发一条（`tools/botload/load_gate.ps1` 的
  `ActionProbeMs`），归档计数是 `probe_sent`。
- **每动作广播帧** = 服务端为该动作产生的**非关键 AOI 帧**数 = 稳态窗内
  `Δ(drop_noncritical_frames + noncritical_sent_frames) / Δprobe_sent`（下称「offered」）。
- **丢弃率** = `drop / (drop + sent)`；`sent` 是直发成功的非关键帧，`drop` 是网关当场丢弃的
  非关键帧（两者之和 = 收到的非关键帧总数）。
- **稳态窗**：`metrics.json` 的 `window.ramp_ms` 到 `ramp_ms + measured_steady_window_ms`；
  两轮都按同一区间取 bot 侧计数增量（bot 与 gate 是不同进程，按两进程末次采样对齐后插值到
  bot 采样时刻）。
- **区间分位**：门与 bot 统计都是 ~5s 采样；下表分位是「每 5s 区间内的每动作均值」的分位，
  样本数 48 / 70（已剔除 `in_world<500` 与动作率 <0.7 的边界区间）。**逐动作样本归档里没有**。

### 1.2 两轮 500 档数据（同图）

| 项 | 第 1 轮 | 第 2 轮 |
| --- | --- | --- |
| 归档 | `E:/UserFleet/archive/gate-capacity-360-20261115/` | `E:/UserFleet/archive/gate-capacity-360-20261115b/` |
| 配置窗口 / 实测稳态 | 360s / **320.9s（无效：<360s 判据）** | 380s / **380.7s（有效）** |
| 假人 / 地图 | 500；`0:499`、`0136:1` | 500；`0:499`、`0136:1` |
| `probe_sent`（稳态增量） | 128,868 | 173,237 |
| offered（drop+sent） | 55,738,770 | 74,492,527 |
| `drop_noncritical` | 42,453,726 | 54,620,153 |
| `noncritical_sent` | 13,285,044 | 19,872,374 |
| **丢弃率（稳态）** | **76.17%** | **73.32%** |
| 丢弃率（卡面累计口径） | 42,464,590/(42,464,590+13,415,413) = **76.0%** | 54,631,699/(54,631,699+20,002,694) = **73.2%** |
| offered / 动作 | **432.53** | **430.00** |
| 收件人 / 动作（÷2，见 §2.1） | ≈216.3 | ≈215.0 |
| 送达帧 / 动作（bot 侧 `frames_decoded` 增量） | 102.76 | 115.45 |
| 每客户端 offered / 秒（AVI 同义） | 347.4 | 391.4 |
| 每客户端送达帧 / 秒 | 82.5 | 105.1 |
| 动作率（次/假人/秒） | 0.803 | 0.910 |

> 两轮 `metrics.json` 的 `drop_and_routing.steady_delta[0]` 是上表稳态值的来源；卡面引用的
> 累计值（`last_overall`）只差 ramp 段约 1.1 万帧（<0.03%），两种口径都给出 76%/73%。

## 2. A1 指标

### 2.1 每动作广播帧（fanout）

**公式**：`offered(动作) = 2 × (|targets(actor, ±12)| − 1)`（`targets` 含自己，广播时按 oracle 的
`processMsg.ActorId != ActorId` 去掉自己）。

- oracle `RM_TURN` 收件人支在 `src/M2Server/Player/PlayObject.Message.cs:1524-1560` `RM_TURN`
  里先发 `SM_TURN`（ident 10，带 `CharDesc` 尾），再对同一收件人发
  `src/M2Server/Player/PlayObject.Message.cs:1552-1560` `SM_FEATURECHANGED`（ident 41）——
  **每个收件人两帧**，这不是 Rust 的重复实现。
- 收件人集合 = oracle `SendRefMsg` 的 ±`SendRefMsgRange` 格扫描（见 §3.1），Rust 侧由
  `mir2-rs/bins/game-svr/src/ref_msg_cache.rs` `targets` 提供，生产投递由
  `mir2-rs/bins/game-svr/src/lib.rs` `broadcast_ref_msg` 完成（去自己：oracle 的
  `processMsg.ActorId != ActorId` 守卫）。
- 本例动作只有 `CM_TURN`，送达侧 ident 10 与 41 计数几乎 1:1（§2.3），因此「÷2」成立；
  若动作混入走/跑/攻击，该折算不成立（不同 ident 的每动作帧数不同）。

**区间级分位（每 5s 区间的均值）**

| 轮 | 样本 | p10 | p50 | p90 | p99 | 均值 | SD |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 第 1 轮 | 48 | 399.47 | **429.01** | 466.67 | 531.25 | 436.08 | 33.69 |
| 第 2 轮 | 70 | 418.03 | **437.54** | 460.06 | 471.40 | 438.60 | 15.10 |

> 区间均值（436/439）略高于全窗动作加权值（432.5/430.0）：分位是按区间等权，全窗是按动作数
> 加权。两种都给，避免「选一个好看的口径」。

**读数**：同图 500、±12 格、~43% 在范围内 ⇒ 每动作 430 帧左右；在范围内的收件人几乎逐动作
全部收到这一对帧（与「动作数 × 收件人数」模型一致，区间 SD 33.7/15.1，第 2 轮更平稳）。

### 2.2 丢弃率

| 轮 | 稳态丢弃率 | 区间 p10 | p50 | p90 | 区间均值 |
| --- | --- | --- | --- | --- | --- |
| 第 1 轮 | 76.17% | 74.03% | 76.49% | 79.28% | 76.50% |
| 第 2 轮 | 73.32% | 66.90% | 73.10% | 81.31% | 73.50% |

机制（Rust 侧）：非关键帧完全绕开关键帧队列，`send_noncritical` 在
`SendChecked > 0` 或关键帧队列非空时**立即丢弃**并计数
（`mir2-rs/bins/game-svr/src/gate_backpressure.rs` `note_drop_noncritical`）；
ident 10/41 在 `NON_CRITICAL_IDENTS` 清单里（`mir2-rs/bins/game-svr/src/gate_criticality.rs`
`NON_CRITICAL_IDENTS`）。丢弃是**逐收件人、逐帧**发生的，不是逐动作。

**注意**：归档只有 `drop_noncritical_frames` 总量，没有 `CriticalPending` / `SendChecked`
两个原因的分桶 ⇒ 不能把这 76% 进一步归因到某一种背压原因（MISSING，见 §6）。

### 2.3 按 ident 分布

**丢弃侧**（`top_idents`，累计值；两轮形状一致）

| ident | 第 1 轮帧数 / 占比 | 第 2 轮帧数 / 占比 |
| --- | --- | --- |
| 41 `SM_FEATURECHANGED` | 21,222,154 / 49.976% | 27,304,275 / 49.979% |
| 10 `SM_TURN` | 21,220,271 / 49.972% | 27,301,847 / 49.974% |
| 657 `SM_CHARSTATUSCHANGED` | 19,229 / 0.045% | 18,481 / 0.034% |
| 14 `SM_HIT` | 1,794 / 0.004% | 3,940 / 0.007% |
| 11 `SM_WALK` | 1,139 / 0.003% | 3,039 / 0.006% |
| 其余（不在 top5） | 3 帧 | 117 帧 / 0.0002% |
| 合计 | 42,464,590 | 54,631,699 |

**送达侧**（第 2 轮稳态增量，bot 侧 `ident_counts`）

| ident | 帧数 | 占比 |
| --- | --- | --- |
| 10 | 9,860,270 | 49.313% |
| 41 | 9,858,063 | 49.302% |
| 11 | 185,750 | 0.929% |
| 14 | 35,450 | 0.177% |
| 657 | 34,413 | 0.172% |
| 656 | 12,780 | 0.064% |
| 31 / 30 / 100 / 42 | 4,233 / 2,084 / 1,760 / 615 | 0.021% / 0.010% / 0.009% / 0.003% |

> 第 2 轮 bot 侧 `frames_decoded` 增量为 20,000,419，上表 ident 合计 19,995,418，差 5,001 帧
> （0.025%）是无 ident 分类的帧/部分帧（`partial_frames`），不影响比例结论。

**交叉验证（第 2 轮）**：ident 10 送达 9,860,270 ÷ 173,237 动作 = **56.9 帧/动作**，
≈ 收件人 215 × 通过率 26.7% —— 与「每动作、每收件人恰 1 条 ident 10」吻合；ident 41 同理
（9,858,063 ÷ 173,237 = 56.9）。这同时说明本夹具**没有额外汇总的同 ident 帧**（§4 D3）。

**判读**：丢弃与送达两侧都是 ident 10/41 各半 ⇒ 非关键通道对 ident 不偏心，turn 对就是流量
主体；657 等状态帧在此夹具里可忽略。

### 2.4 档位对照

| 档位 | 地图形态 | 稳态丢弃率 | offered/动作 | AVI（offered/客户端/秒） | 备注 |
| --- | --- | --- | --- | --- | --- |
| **500 × 2 轮** | 同图（499+1） | **76.2% / 73.3%** | **432.5 / 430.0** | 347.4 / 391.4 | 本卡主数据；1 turn/s/假人 |
| 1000 D3（`E:/UserFleet/load-1000-dispersion-20261116/D3/`） | 同图（999+1） | **93.7%** | ~1018（按 `probe_sent`，窗口不同，量级） | 689.2 | 单次对照；Σn²=998,002 |
| 1000 D1（同目录 `D1/`） | 6 图（375+125×5） | **79.8%** | ~297（同上） | 245.9 | 单次对照；Σn²=218,750；`timeout_flushes` 1220→25 |
| 500 N=1 冒烟 | 同图 | 66.2% | — | — | `HoldSec=60`，**结论无效**（仅机制旁证；源 `docs/gate-frame-criticality-20261115.md` §6） |
| 500 N=4 冒烟 | 同图 | 43.5% | — | — | 同上；4 条 gate 线摊薄背压 |
| **200 档** | — | **MISSING** | **MISSING** | **MISSING** | 无同口径归档（见下） |

- 1000 档两轮与 500 档两轮不是同一批次/同一窗口，CPU 与 DB 基线不同
  （`docs/dispersion-1000-conclusion-20261116.md` §7：D3 `cpu_mean=4.95`、D1 首轮 29.26 未过、
  次轮 18.72），**只能读量级与方向，不能把 500→1000 的差值归因给单一变量**。
- **200 档为什么是 MISSING**：`E:/UserFleet/archive/load-tiers-20261115-0245/tier-200/` 只有
  `report.json`/`load_stats.ndjson`（tick/延迟），**没有 `gate_stats`**，且该轮早于关键性两通道；
  `E:/UserFleet/summary-200.json`（2026-11-16，200 bot，360s）是 walk/attack/chat/pickup
  画像探针（walk 93,749、attack 27,290、chat 6,575、pickup 3,227、idle 19,593），
  **没有网关丢弃计数**，动作形态也不同（不是 1 `CM_TURN`/秒）⇒ 不能产出本卡的丢弃率或
  turn 扇出。**不猜、不外推。**

## 3. A2 与 oracle 对照：量是「设计如此」还是「实现浪费」

### 3.1 oracle 的广播语义

- **不是全图视野**：`SendRefMsg` 按发送者中心 ±`SendRefMsgRange` 格扫格（
  `src/M2Server/Actor/BaseObject.Message.cs:383` `SendRefMsg`），缺省/部署半径
  `src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1503` `SendRefMsgRange` = **12**
  （部署 `Server.conf` 同为 12）⇒ 每次广播的收件人上限是 25×25 格内的玩家，**不是整张图**。
- **500ms 收件人缓存**：`VisibleHumanList` 每 ≥500ms 重建一次，其余时间复用旧快照
  （`src/M2Server/Actor/BaseObject.Message.cs:395-455` `VisibleHumanList`）⇒ oracle 也避免
  逐动作全格扫；Rust 已按 T-287 建模（`mir2-rs/crates/world-bevy/src/world.rs`
  `ref_msg_targets_from_scan`）。
- **每次转身两帧/收件人**：`RM_TURN` 收件人支发 `SM_TURN` + `SM_FEATURECHANGED`
  （§2.1 的两个 oracle 锚）⇒ 「2× 收件人」是 **oracle 协议形态**，不是 Rust 多发的。
- **oracle 也有背压停发点，但不分类、不计数**：`SendSocket` → `M2Share.NetChannel.AddGateBuffer`
  （`src/M2Server/Player/PlayObject.Socket.cs:70` `AddGateBuffer`）→
  `TCPNetChannel.AddGateBuffer` → `ProcessBufferSend`
  （`src/M2Server/Net/ChannelMessageHandler.cs:50` `ProcessBufferSend`）。后者在
  `GateInfo.SendChecked > 0`（网关未回 `GM_RECEIVE_OK`）时**直接 return**——该 gate 线上的帧
  整体不发、也不计数；发送队列本身是 `Channel.CreateUnbounded<byte[]>`（
  `src/M2Server/Net/ChannelMessageHandler.cs:496-505` `SocketSendQueue`），过载时先积压，
  再由 `SendChecked` 门限（`SocCheckTimeOut=2s` 后清零）把整条线暂停。Rust 网关的区别是：
  按 ident 分关键/非关键、逐会话有界队列、丢弃逐帧计数（**本项目按关键性卡裁定的网关设计**）。
  所以 **76%/73% 是 Rust 侧计数，不是 oracle 的「丢弃率」读数**；只能说同等过载下 oracle 也会
  停发/积压，但没有逐帧、逐 ident 的账。

### 3.2 「O(N²) 全图视野」是否成立

- **不成立为「全图」**：每动作只发给 ±12 格内的人；只有当 N 个玩家**挤在同一片 25×25 格的
  邻域**时，每客户端入站才随 N 线性增长 ⇒ 全服广播量才是 O(N²)。
- **本夹具的实测**：同图 500 时每动作收件人 ≈216（43.3% 的 499 个同伴在 ±12 格内）；同图 1000
  D3 时按 `probe_sent` 粗算收件人 ≈509（51%），量级随密度上升 ⇒ 总广播量随 N 近似二次增长，
  这就是 D3/D1 对照里 `Σ(每图实体²)` 与丢弃量的关系。
- 所以「同图 N 人时 AOI 量本来就大」**对**（oracle 同样产生），但「全图每个人都发」**不对**。

### 3.3 设计如此 vs 实现浪费

| 项 | 判定 | 依据 |
| --- | --- | --- |
| 每次转身 2 帧/收件人（10+41） | **设计如此（oracle 协议）** | oracle `RM_TURN` 支两个发送点 |
| ±12 格广播、500ms 收件人缓存 | **设计如此（oracle 机制）** | `SendRefMsg` + `VisibleHumanList`；Rust T-287 已建模 |
| 每动作都产生一套帧（不跨 tick 合并） | **设计如此（oracle 逐条投递）** | oracle `MsgQueue` 逐条；Rust `TickFrameQueue` 明确「不做跨路径/全 tick 归并（片③b）」 |
| 1 次转身/秒/假人的负载 | **夹具选择（合成负载）** | `ActionProbeMs=1000`；真实玩家动作频率未测 |
| 网关先产生再丢弃 3/4 | **实现侧成本（Rust 网关策略）** | 非关键通道在过载下逐帧丢弃并计数；oracle 同等过载会停发整条 gate 线，但不分类、不计数 |
| 编码/路由/逐收件人复制这些最终被丢的帧 | **实现浪费（候选，CPU 未量）** | 帧量已量（§1–2）；生成侧 CPU 未在本窗口埋点，能省多少需另测 |
| 减少收件人/合并帧的改动均属协议偏离 | **受 oracle 约束** | 见 §4；每条都需 T-* 登记 + 真机窗口 |

**一句话**：广播**量**是 oracle 设计使然（±12 格 × 2 帧 × 动作数）；过载时其中 73–76% 没送到
客户端（Rust 网关计数）——这些帧按关键性判据可被后续帧覆盖，丢弃是安全的；但服务端仍为它们
做了生成/编码/路由。**本卡只量了帧量与丢弃量，没有量生成侧 CPU**，优化能省多少要另测。

## 4. A3 四条候选方向（只列不改）

> 四条都触及 AOI/协议语义，**本卡一条都不实施**。每条都需：偏差登记（T-*）+ 真机 R 窗口 +
> 双栈对拍；估算里的「上界」都是从本卡数据/几何推的，不是实测收益。

### D1 视野裁剪

- **机制**：收窄 `SendRefMsgRange`，或按观察者/actor 的精确可见矩形裁剪（当前是 ±12 方形）。
- **数据上界**：均匀密度下收件人数 ∝ 半径²。12→8：(17/25)²≈0.46 ⇒ 帧量最多 −54%；
  12→10：(21/25)²≈0.71 ⇒ 最多 −29%。**几何估算，未实测**。
- **偏离 oracle**：是（`SendRefMsgRange` 是配置契约，部署 12）。
- **风险**：视距 >12 的客户端漏动作/出现延迟；不同客户端分辨率/视距表现不同。
- **验收**：真机双栈对拍 + 窗口内客户端帧面检查（出现/转身/动画序列）。

### D2 按 tick 合并位置帧

- **机制**：同一 tick 内同一 `(收件人, actor, ident 族)` 只保留最后一条状态快照（转向/走位/
  跑步都是快照，后帧覆盖前帧）。
- **本夹具**：动作率 0.80–0.91 次/假人/秒，低于 tick 频率 ⇒ **合并收益 ≈0**。
- **目标场景**：生产里行走/攻击的连续动作在 tick 内叠加；当前 `TickFrameQueue`
  （`mir2-rs/bins/game-svr/src/lib.rs` `TickFrameQueue`）明确不做跨路径/全 tick 归并。
- **偏离 oracle**：是（oracle 逐条投递）。
- **风险**：动画跳变；只允许合并位置/朝向快照类 ident（10/11/13 等），
  **不得**合并一次性状态帧（`SM_CHARSTATUSCHANGED`/`SM_FEATURECHANGED` 的语义要单独论证）。
- **验收**：动作序列金标准 + 真机走位对拍。

### D3 同目标帧去重

- **机制**：同一 tick 内对同一收件人、同一 actor、同一 ident、**字节相同**的帧只发一次。
- **本夹具证据**：每动作恰好 2 帧/收件人，ident 10 与 41 是**不同 ident、不同字节**，
  不是重复帧；`ident_counts` 与「动作 × 收件人 × 2」吻合 ⇒ **无同帧重复证据，收益 0**。
- **生产可能重复点**：AOI 重现（出现帧 `turn_pair_nameless`）与同时刻转身/状态变化叠加，
  可能给同一收件人同一 actor 发两条同 ident 帧——**需先埋点量重复率**。
- **偏离 oracle**：字节级重复去重理论上不改变语义，但 oracle 客户端是否依赖重复帧（动画重播）
  需确认。
- **风险**：低（仅同字节）；但先量后改，否则优化的是 0。
- **验收**：先加重复率计数（默认关，窗口里读一次），再决定。

### D4 只发可见集合变化

- **机制**：按 `(观察者, actor)` 记录上次已发快照（特征/状态/朝向）；观察者重新可见时，
  若状态未变则不重发出现帧（`turn_pair`）。
- **本夹具**：位置静态，AOI 出现只在 ramp 登录期；稳态没有重现 ⇒ **收益 0**。
- **目标场景**：拥挤地图的反复进出视野（回城点、门口）。
- **偏离 oracle**：是（oracle 每次出现都发）。
- **风险**：客户端依赖出现帧重建 actor（切图/隐藏恢复）；必须逐分支证明「未发的那条已由
  更早的帧覆盖」。
- **验收**：真机进出视野对拍 + 客户端实体列表完整性检查。

### 与卡面三个假设的对应

| 卡面假设 | 本卡判读 | 对应方向 |
| --- | --- | --- |
| 观察者集合过大 | **主因**：每动作 2×K，K 随同图密度增长（500→1000 时 offered/动作 430→~1018） | D1 |
| 帧重复 | 只有 turn 对的 10/41 语义重叠（oracle 原生），**无字节重复证据**；把 41 并进 10 属协议偏离 | D2/D3 边界 |
| 无合并 | 本夹具动作率低于 tick 率 ⇒ **零收益**；生产动作突发才可能有效 | D2 |

## 5. A4 结论与边界

1. **同图 = 最坏情况**：本卡主数据（500 两轮）全部是同图（499 map0 + 1 map0136），扇出与
   丢弃率都随同图密度上升；这是上界形态（1000 档对照见 §2.4）。
2. **分散未测（500 档）**：500 档没有分散窗口（MISSING）。1000 档已有**单次** D1（6 图）对照
   （丢弃帧 −69.5%、AVI 689.2→245.9、`timeout_flushes` 1220→25），但两轮基线不同，
   只能作为方向证据。
3. **不得外推**：不得用 500 同图数字外推生产，也不得用 1000 档单次对照外推 500 档分散。
4. **不得据此直接改 AOI**：本卡只给量级、根因排序与候选方向；任何改动的判据是新的 R 窗口 +
   客户端帧面对拍，不是本卡的数字。
5. **补 200 档对照需要另开窗口**：用同一 harness（`probe_sent` + `gate_stats`）跑 200 档；
   本卡不跑（派工明确「别重跑窗口」）。

## 6. 缺失与已知限制

- **逐动作 fanout 分位 MISSING**：归档没有逐动作样本；本卡给的是 5s 区间均值分位（§2.1），
  两者不要混用。
- **200 档同口径 MISSING**（§2.4）。
- **生产动作率 MISSING**：真实玩家转身/走位频率未测 ⇒ 76%/73% 是压力上限，不是生产丢帧率。
- **丢弃原因未分桶**：`CriticalPending` vs `SendChecked` 的拆分不在归档里（§2.2）。
- **N1/N4 冒烟不可作结论**：`HoldSec=60 < 360`，`conclusion_valid=false`；两轮 gate 拓扑不同
  （N=1 单端点 7200 / N=4 四端点 7200..7203），差异（66.2% vs 43.5%）不做因果归因。
- **10/41 的每收件人两帧**是本夹具的成立前提；混入走/跑/攻击动作后「÷2」与「每动作帧数」
  都要重算。
- **bot 与 gate 的时钟对齐**：两进程末次采样对齐后插值；区间分位对 ±1 个采样点的抖动不敏感
  （两轮 SD 33.7/15.1），但全窗动作加权值才是主口径。

## 7. 复现

数据源（只读）：

- 500 档两轮：`E:/UserFleet/archive/gate-capacity-360-20261115{,b}/`
  （`metrics.json` 的 `window` 与 `drop_and_routing.steady_delta`；
  `run/tier-500/load_stats.ndjson` 的 `probe_sent`/`frames_decoded`/`ident_counts`；
  `gate_stats/gate_stats.ndjson` 的 `drop_noncritical_frames`/`noncritical_sent_frames`）。
- 1000 档 D3/D1：`E:/UserFleet/load-1000-dispersion-20261116/{D3,D1}/analysis.json`
  （`gateway`、`avi_steady_frames_per_client_s`、`sum_map_sq`）。
- 旁证：`docs/capacity-model-20261114.md` §4.6（76%/73% 与同图口径警告）、
  `docs/dispersion-1000-conclusion-20261116.md`（D3/D1 对照）、
  `docs/gate-frame-criticality-20261115.md`（ident 分类与两通道机制）。

计算式（稳态窗内）：

```text
offered        = Δ(drop_noncritical_frames + noncritical_sent_frames)
fanout/动作     = offered / Δprobe_sent
收件人/动作      = fanout/动作 / 2          # 仅当动作只产生 ident 10+41 时
丢弃率          = Δdrop_noncritical / offered
区间 fanout     = 各 5s 区间的 Δoffered / Δ动作数（本卡脚本用 `act_frames` 增量，
                  与 `probe_sent` 差 <0.4%）；分位按区间等权
```

## 8. 门证据（docs-only）

- 散文锚门：`python -I -B tools/hygiene/docs_anchor_gate.py --prose --base walgit/master --paths docs/issues/openmir2-aoi-broadcast-volume-samemap.md`
- 高 churn 文件（`mir2-rs/bins/game-svr/**`、`mir2-rs/crates/world-bevy/**`）**只写
  path + 反引号符号，不写行号**；oracle `src/**` 的少量行号锚是冻结面，已逐条核对。
- 没有代码改动 ⇒ 不跑 cargo 五门；tier L、`window_required=false`、无 T-* 登记（无行为偏离）。

