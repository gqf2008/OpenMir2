# bigcloak 657 交付拍点与 recog 序漂移（2026-11-29 立卡，openmir2-56）

> 状态：**立卡（判别实验未做）**。白名单 T-301（`mir2-rs/tests/parity/whitelist.md`）临时挂起本差异，
> 实验结论落地后按结论处置并删行（fail-closed）。
> 来源：refmsg 阶段 1 核验——bigcloak 三驱动改名跟随 stem 约定（`big_cloak_parity_*` →
> `bigcloak_parity_*`，commit 32a3f3455）后驱动可跑，比较器首跑即显 30 条差。

## 1. 现象（实测，bigcloak-fix-2）

金标（oracle 装置产物）caster 侧两条 657：
`due_ms_rel = 800 / 800`、recog 序 = **1001 → 1002**。
Rust 台账（改名后首驱，同 seed）：
`due_ms_rel = 900 / 900`（**交付晚一拍**）、recog 序 = **1002 → 1001**（先后反）。
差集 30 条 = 这两帧的 recog + due 逐项（其余帧/RM 多重集/RNG 全等）。

## 2. 背景（两个既登记面在此交叠）

- **opc-07 取舍（2026-11-20）**：两条 657 **仅 `Recog` 不同**（recog = 发起 `StatusChanged` 的
  actor）⇒ 按总监裁定**不判先后**——登记为"我们的取舍"，"不是不可判，是不判"。
  但现行比较面（`sent_fields` 含 `recog`）**实际在判**——取舍与比较面已不一致。
- **B17 忠实泵（2026-11-26）**：`GetMessage` 语义复刻（未到期重入队 + return false），
  堆的**同刻两项**场景有"重入队后不再位于根 ⇒ 下一次泵先投次项、到点才投首项"的实测注
  （MG-48 同族机制候选）。

## 3. 判别实验（**先于任何产品/金标改动**；总监裁定 2026-11-29）

**E1（oracle 侧自身确定性）**：C# 装置 bigcloak 批（同 seed）连跑 **N≥10** 次，逐次记录
两条 657 的 `due_ms_rel` 与 recog 序：
- **oracle 恒定**（恒 800/800 + 1001→1002）⇒ 差异在 Rust 产品侧 ⇒ 走产品修
  （透明交付泵/堆历史，B17 族），验收 = bigcloak 比较器绿；
- **oracle 自身漂**（due 或 recog 序 run-to-run 变化；opc-07"不判先后"暗示可能）⇒
  金标按漂移面重出 + 比较面按裁定收窄（recog 移出比较面或按集合判）。

**E2（Rust 侧自身确定性）**：同场景同 seed 连跑 N≥10 次——若 Rust 自身也漂 ⇒
先钉非确定性源（时钟步进 vs delivery 边界）再谈对齐。

**E3（判据落点）**：实验数字与本卡结论互为牙；whitelist T-301 行在结论落地时删。

## 4. 关闭条件

实验结论落本卡 → 按结论**修产品**或**重出金标/收窄比较面**（二选一，不并施）→
`real_rust_ledger_bigcloak` 绿（不放宽其它面）→ 删 T-301 whitelist 行 → 本卡闭。

## 5. 边界

实验结论前**不许改产品也不许改金标**（总监裁定 2026-11-29）；本卡只允许：实验跑批
（产物进临时目录）、观测记录进本卡、whitelist 行维护。

## 6. 实验观测记录（2026-11-29 执行，产物 E:/UserTemp/bigcloak-exp/）

**E1（oracle 侧，N=12 同 seed 连跑）**：run-to-run **变体数 = 1**（12 次全同，且与金标一致）：
- 全部 9 个有帧接收者（s1/s5/s13 × caster/target/obs_in）两条 657 恒为
  `due_ms_rel = 800/800`、recog 序 = `<caster-id>→<target-id>`（s1=1001→1002）。
- **结论：oracle 装置侧自身完全确定**；opc-07"不判先后"取舍背后**不存在** oracle 自身的
  run-to-run 漂移——当时的取舍是面对"仅 recog 不同"的**比较面选择**，不是 oracle 性质。

**E2（Rust 侧，N=12 同 seed 连跑，s1）**：run-to-run **变体数 = 1**（12 次全同）：
- caster 两条 657 恒为 `due_ms_rel = 900/900`、recog 序 = `1002→1001`。
- **结论：Rust 侧自身也完全确定**——分歧是**系统性的产品-vs-oracle 偏差**，不是非确定性。

**双侧对照（E3 输入）**：
| 面 | oracle（金标） | Rust（产品） | 差 |
| --- | --- | --- | --- |
| 交付拍点 | 800/800 | 900/900 | 恒定晚一拍（100ms 步进栅格 +1 格） |
| 双 657 先后（recog 序） | 1001→1002（受惠序=actor 建序） | 1002→1001（反） | 交付调度序差 |

**机制候选（观测推断，未做代码级判别）**：
1. 拍点 +1：交付泵的到期比较或钟簿记差一拍（`now < DeliveryTime` 重入队语义在 now==DeliveryTime
   应交付 ⇒ 疑在驱动步进与泵取钟的基准差，或透明入队时的钟已 +100）；
2. recog 序反：Rust 自交付泵的组间序 =「actor 首次入队序」，oracle = `PlayObjectList`（actor
   建序）——本支受惠者建序 caster 先、入队序可能 target 先 ⇒ 两调度序在此场景相反。

按裁定：E1/E2 结论齐，**待总监 E3 裁定**（修产品 = 泵拍点 + 自交付组间序；或金标重出 + 比较面
收窄——本卡实验证据支持"修产品"方向：oracle 侧恒定且序有明确的 oracle 语义锚（actor 建序））。

## 7. E3 处置记录（2026-11-29，"修产品"裁定的第一刀：30→3，余 3 停报）

**已修（两修点之一半 + ②全解）**：装置语义泵——`world-bevy` 新增
`drain_due_self_delay_msgs`（`deliver_self_delay_msgs_impl_with(rotate_on_not_due=false)`：
未到期项 **peek-and-stop 不轮换**，对齐 C# 装置 `DrainRaw` 全量出队口径）；
`fireball_parity_drive` 交付循环**非 faithful 支**切换该泵（faithful 支保持真机泵——
MG-48 面的等键轮换语义 B17 复刻，不受影响）。

**代码级判别（定位到行）**：
- ①根因行 = `crates/world-bevy/src/slave.rs` `deliver_self_delay_msgs_impl` 的未到期分支
  （dequeue + `priority=Lowest` 重入队 + break）：驱动每 100ms 步泵一次 ⇒ 每次泵轮换一次
  队根 ⇒ 双项队列（caster：8045@1200 + 10123@1400，同 prio 255）在**到期拍上根=未到期项**
  （10123@1400）⇒ 8045 晚一泵交付（台账 due=900）。oracle 对照：真机 `GetMessage`
  （`PlayObject.Message.cs:360-364`）同旋转——但**金标源 = C# 装置 `DrainRaw` 全量出队，
  无轮换** ⇒ 金标 due=800 无 artifact。装置探针（N=1 实测）：
  `queue[1001]=(8045,1200,255)/(10123,1400,255)`、根随每次泵交替、8045 于 clock=1300 才出。
- ②序反 = ① 的纯下游：1001 的 8045 晚一拍 ⇒ 1002 的先出（recog 序 1002→1001）。
  入队序两侧同构（格扫描 x-major，[1001,1002]；oracle `MagMakeGroupTransparent` 同
  `GetMapBaseObjects` 扫描）⇒ 无独立"组间序"修点。

**修后**：bigcloak 台账 30 条差 → **3 条**（recog 序全归位、caster 自身 657 due=800 ✓）。

**余 3 条 = 停报面（未修，跨卡交互）**：target（1002）的透明在 step 800 交付后，其
`StatusChanged` 广播的 657（recog=1002）到 caster/obs_in 的**非发起者拷贝**被
**657 per-viewer pilot 持有一拍**（`SpellFrameBuf` 的 `deferred`/`pending_657` 机制，
`flush_with_deferred`/`drain_b3_self_deliveries_with_pending`——登记于
frame-drain-order-audit 卡的 "(ii) pilot"）⇒ 台账 due=900；金标=800（oracle `SendRefMsg`
即时广播、同拍达）。改持有规则 = 动 pilot 注册面（跨卡），按裁定"波及别处即停"收手。
**处置候选**：(i) pilot 持有规则修订（该面 oracle 即时）或 (ii) 登记 T-30x 偏差；
**待总监跨卡裁定**。

**验证现状**：bigcloak 三驱 1 passed ×3；比较器 30→3（余 3 = 上述停报面）；
T-301 行**保留**（比较器未绿）。全量门等总监跑。

## 8. 卡闭（2026-11-29，E3 裁定"修产品"处置完成）

- **修点**（两笔：4f0454db6 + 4724632fc）：
  1. **装置语义泵** `drain_due_self_delay_msgs`（world-bevy 新增；未到期项 peek-and-stop
     **不轮换**，对齐 C# 装置 `DrainRaw` 全量出队口径）——修 B17 轮换在到期拍上根错位的
     **晚一拍**（E2 恒 900 的根因行=`deliver_self_delay_msgs_impl` 未到期分支的
     出队+Lowest 重入队+break）；
  2. **deferral 收敛到 faithful 面**（总监裁定 2026-11-29）：`fireball_parity_drive`
     非 faithful 支交付 rec 传空 turns（657 立即）——修**recog 序反**（两修点之②的下游面）；
     faithful 支（firecharm）真机泵 + turn-aware deferral 原样。
  3. bigcloak 三驱动牙随金标真值改 800 ×6（dab72ec06 牙 ×6 中 3 改 3 原值即 800）。
- **修后证据**：bigcloak 三驱 1 passed ×3；`real_rust_ledger_bigcloak` 绿（30 条差全消）；
  **全量门 mini 版自跑：234 驱动 pass=234 fail=0 + 57 比较器全绿**（mg12p1-full 统一 id，
  泵切换+deferral 收敛零波及）；firecharm（faithful 面）/poison 族含于 234 绿。
- **T-301**：whitelist 行删 + 号码**已释放**（判别实验判定为产品缺陷修复，非登记偏差；
  t_reservation_gate GREEN 285 号）。
- **机制存档**：deferral 机制（turn-aware + pending）保留于 faithful 面；B3 单测
  （lib.rs 104619 区）保留=机制语义牙；B4 施工图补 §12.4 偏离补记（"当年把观测漂移当
  目标行为固化，本笔纠正；非对 B4 判责任人"）。
- **oracle 真值存档**：金标三接收者 657 全 800（同拍）；E1 N=12 恒定——本卡的
  `rm_priority`/`rm_delivery` 盖章与普查 v2 判定数（§6）为阶段 2 的输入基准。

## 9. 附加节：ExtraCase 判别实验——656 时序面 + pilot 657 turn 面（2026-12-01，openmir2-2f；opc-66 派工"A+B 都做"）

> 背景：S5④/2b 两处登记边界（656 时序面、pilot 657 turn 语义）卡"装置缺 ExtraCase 金标"。
> MagicGolden 是自有装置 ⇒ 自扩场景即出判别金标。**判别阶段产品/金标既有 case 零改动**
> （金标重出纯追加：fireball-5.json +417 行、bigcloak.json +433 行，0 删——git diff 实证）。

### 9.1 场景（opc-66 裁定 A+B；原派工前提"656 面零承载"经金标核查纠偏后改瞄）

- **A = fireball-5 + `faithful_player`**（ExtraCase：FaithfulPump=true、UseHitSeed=true、
  IdBase=5000）：magic 5 cast 相位无 SetPkFlag、struck 相位有 ⇒ PvpFlag 未置真走；faithful
  面下 struck-656 的时序可判别（同拍 hack vs 槽位泵）。
- **B = bigcloak + `faithful_657pair`**（ExtraCase：FaithfulPump=true、IdBase=5000）：双 657
  同刻 + per-viewer turn 判别面（pilot `pending_657` 持有规则的 oracle 真值问题）。

### 9.2 E1（oracle 侧，N=10 同 seed 连跑；产物 E:/UserTemp/s6-2f-identity/e1-extra/）

**变体数 = 1（完全确定），且与仓内金标逐字节一致**。判别面真值：
- **A**：caster Sent `[638@0, 656@700, 31@700]`（**施法者副本晚一拍**——8090 在受击者 Operate
  中入施法者队列、施法者 faithful 泵下一拍才出）vs target/obs `[.., 53@600, 31@600, 656@600]`；
- **B**：caster 657 = `(recog=5001)@800, (recog=5002)@900`（**非发起者副本晚一拍**），
  target/obs 全 @800。

### 9.3 E2（Rust 侧对照；台账 E:/UserTemp/s6-2f-identity/ledger-2b2-e2/，驱动红=判别数据）

- **B = 双侧帧面逐字节一致**：Rust 台账 caster `[638,642,657(5001)@800,657(5002)@900,640@1000]`
  与金标全同 ⇒ **`pending_657` pilot 持有规则正是 oracle faithful 真值**——"余 3 条停报面"
  的机制问题解除（pilot 语义获金标背书），登记边界可转正（余量：RNG 记账面 golden[0,0] vs
  rust[]，比较面细节非帧面）。
- **A = 双侧分歧实锤**：Rust caster `[638@0, 31@600, 656@600]`（`flush_hitter_name_colors`
  同拍直发 hack）vs oracle `[638@0, 31@700, 656@700]`（受击者下一拍处理）；RNG 账 8(oracle)
  vs 7(rust)——oracle 的 struck RM 在施法者下一拍处理时才抽。**修产品方向的数据齐**：
  hack → 正式队列形状（struck-656 入统一队列、随收件者泵拍出）。
- 驱动面：两个新驱动 fn（`fireball5_parity_faithful_player`/`bigcloak_parity_faithful_657pair`）
  现红于 RNG 账断言（判别数据本身）；比较器未挂新 label 的强制判定（fireball5 自动发现待
  E3 后接线，bigcloak label 表已追加）。

### 9.4 E3 处置候选（待总监裁）

1. **B（pilot 657）**：pilot 持有规则**转正**（faithful 面金标已背书；RNG 记账差按比较面
   细节登记或对齐装置 RmAcc 抽样点）；bigcloak 既有 non-faithful 三支不动。
2. **A（struck-656）**：修产品 = struck-656 从 `flush_hitter_name_colors` 迁统一队列
   （SEG_STRUCK 或新段，随收件者泵拍出）——修后 faithful_player 比较器应绿；或先登记
   T-30x 偏差（同拍 vs 下一拍，单拍幅）再排期。
3. 两个新 label 的比较器接线在 E3 处置笔一并落（fail-closed：现在挂上即红）。

### 9.5 E3 裁定落卡与 ② 修复设计要点（2026-12-01，opc-66 三条裁定收讫）

**裁定**：①B 面 pilot 持有规则转正（RNG 记账差按比较面细节登记，不对齐）；②A 面修产品
（struck-656 入统一队列、随收件者泵拍出、RNG 账 8v7 一并核对）；③两新 label 比较器接线
随 ② 落。验收=bigcloak 主比较器绿 + 新 label 比较器绿 + 全量门无波及 + --lib 双路；
修完连白名单维护+卡闭一笔送审。

**② 修复的承重设计点（动手前必读）**：
- golden 判别形状（fireball-5/faithful_player）：caster [31@700, 656@700] vs target/obs
  [@600]——**施法者副本晚一拍 = byWho 槽位相位语义**（施法者槽先泵、受击者槽内结算入队、
  观察者槽后泵 @600、施法者下一槽 @700）——**只有槽位机能复现**。
- **但 magic 5 的 DM 载体是 self_delay**（unified_delay_face 只扩了 50/13）⇒ 现槽位机
  （drain_refmsg_slots_step 只泵统一队列）直接扩到 magic 5 会**让 DM 永不交付**。
- 修复落点（两选一，建议 (i)）：
  (i) **槽位面扩 magic-5-faithful + 槽步前置换自延迟交付趟**——slot_face 键加
  `|| (faithful_step && matches!(magic_id, 1|5|11|44|45))`（B1 DM 族=有 struck-656 面的
  载体；bigcloak(19) 不入键 ⇒ B 面现匹配形状零风险），并在槽步前先跑一次
  `deliver_self_delay_msgs_turns`（DM@600 在施法者槽拍到期 → pending → 受击者槽内结算
  → 31/656 入各玩家队列 → target/obs 槽后泵 @600、caster 下一槽 @700）。50/13 的
  self_delay 队列在队列路恒空 ⇒ 对既有槽位面零影响。
  (ii) 最小面：仅把 struck-656（连同 31 的 caster 副本）入统一队列 + 驱动为
  faithful+player-victim 案例建 byWho 相位泵——等于 (i) 的全部工作量再加段迁移，
  不推荐。
- RNG 账 8v7：oracle 的 struck RM 在施法者下一拍处理时才抽（R(1000)/MSD 在 caster 下一
  槽拍的账面）——随 (i) 的槽位相位自然对齐，核对点在驱动 Rng 账断言。
- 比较器接线：fireball5 自动发现（修后即绿）；bigcloak label 表已追加（faithful_657pair
  帧面已证匹配，RNG 记账差按①登记不动）。

### 9.6 ② 修复交付（2026-12-01，openmir2-7d 接棒 2f 施工；§9.5 三条裁定落地）

**修点**（一笔，`mir2-rs/bins/game-svr/src/lib.rs` 槽位机/驱动侧，产品路径零改动——槽位机
本就是 faithful 面的 `#[cfg(test)]` 装置载具）：
1. **槽位面扩 B1 DM 族**（§9.5 落点(i)）：`slot_face` 键 `matches!(magic_id, 50 | 13)` →
   `50 | 13 | 1 | 5 | 11 | 44 | 45`（faithful 且非 DIRECT；DIRECT=1 回滚面不入新面）。
2. **槽步前自延迟交付趟**：槽分支先跑一趟 `deliver_self_delay_msgs_turns`——B1 载体
   self_delay 的 DM@600 在该趟到期 → `pending_mag_struck` → 受击者槽内结算。50/13 队列路
   self_delay 恒空 ⇒ 本趟零旋转零交付，既有槽位面零影响（§9.5 ③核实）。
3. **结算发射改 oracle 形状**（新 `emit_struck_plan_slot_face`，`settle_struck_slot` 专用；
   §9.5 设计点之外的**第三落点**，由金标批内序反推实证）：
   - 受害者自己的 31 **直发**（oracle 处理*自投递* RM_STRUCK_MAG 时 `SendSocket`，
     `PlayObject.Message.cs:1600`）+ 8103 广播**跳过受害者**（免双 31）；
   - hitter 656（攻击方 `SetPkFlag → RefNameColor`）**改入队**（prio=`(byte)8090`=154、
     sender=攻击方、含攻击者自己）——替代 `flush_hitter_name_colors` 主批后同拍直发 hack。
   - 机制＝oracle 的 8090 在受害者处理自投递 8103 **之内**才入队 ⇒ 受害者队列堆序从未同场
     竞技（8090 入队时 8103 已出队）——金标 `target [53,31,656]` vs `obs [656,31]` 的批内差
     就是这条时序；观察者/施法者堆序 154<167 ⇒ `[656,31]`、施法者下一槽 ⇒ `@700`。
4. **收尾 fail-closed**：`slot_face_active` 面下新增 `self_delay_msgs` 排空断言（B1 饿死面
   ——槽步前自延迟趟漏跑 = DM 永不交付，红给驱动不许吞）。

**验收四件全绿**：
- **A 面驱动**：fireball5/faithful_player 1 passed——caster `[638@0, 656@700, 31@700]`、
  target `[17,638 @0, 53@600, 31@600, 656@600]`、obs_in `[17,638 @0, 656@600, 31@600]`、
  obs_out 空——与金标逐字段（ident/param/tag/series/recog/due/tail）相等；RNG
  `[3,0,0,0,4]+[0,0,9]` 逐值对齐金标 8 抽（位点 anti_magic_roll/mpow/get_power/
  GetAttackPower×2/GetMagStruckDamage×2/StruckDamage 耐久抽）。
- **比较器**：`real_rust_ledger_fireball5`（faithful_player 金标自动发现）绿；
  `real_rust_ledger_bigcloak`（含 faithful_657pair）绿。
- **全量门**：`rerun_magic_plane.sh` 一条链——238 驱动 pass=238 + **57 比较器全绿** +
  238 侧车 run_id mismatch=0（PLANE_OK）。既有 50/13 槽位面零波及单验
  （MAGIC_PLANE_ONLY=mabmabe 5 支 + firecharm 4 支：stone_time20/monster 逐金标全绿）。
- **--lib 双路**：game-svr 2666 passed / world-bevy 954 passed（0 failed）。
- **五门**：fmt --check OK；clippy --workspace --all-targets -D warnings OK；
  msgcodegen --check OK（604 常量）；cargo test --workspace 全绿（见交付报告）；
  docs_anchor_gate --prose --base master GREEN。

**变异证据（打槽位面键，§16c 单跑纪律照旧）**：把 B1 族摘出 `slot_face` 键 ⇒ 238 驱动
全过（驱动不判帧序）、`real_rust_ledger_fireball5` 红 **26 条**（faithful_player caster
`Sent[1]` golden=656@700 vs 变异=31@600、`Sent[2]` golden=31@700 vs 变异=656@600 逐字段；
obs_in `[656,31]`→`[31,656]`），其余 56 比较器全绿——判定牙恰好咬中 E3-② 判别面、零误伤；
还原后 fireball5 链 PLANE_OK。红原文存 `E:/UserTemp/s6-7d-mutation.log`。

**E2 判别数据更正（重要，防误导后人）**：§9.3/9.5 的两条 RNG 差异——A 面「8v7」、B 面
「RNG 记账 golden[0,0] vs rust[]」——经逐位点核对均为**陈旧构建产物**
（`E:/UserTemp/s6-2f-identity/ledger-2b2-e2/` 的台账出自旧二进制：其 TSV 多出
`get_power13`/`spell_train_points` 两抽位点、现基线无）。真实基线（b7bb31632=1cc6a90ab）
上：fireball5/faithful_player 施法段+交付段 = 8 抽逐值对齐金标；bigcloak/faithful_657pair
rust `Rng=[0,0]` == golden。**E2 唯一真实分歧 = 帧面三处**（本笔修复面）；E2 的帧面数字
（A 分歧实锤、B 帧面一致）不受影响。§9.5 的「RNG 账 8v7 随 (i) 自然对齐」一条作废——
本就无需对齐。

**T-301**：无行可删——`mir2-rs/tests/parity/whitelist.md` 现查无 T-301 行（§8 卡闭时已删、
号码已释放），判别期亦未新增 A 面登记行（无 faithful_player / struck-656 条目）。

**基线既有红牙两颗随批最小修复**（workspace 门在基线即红、非本笔引入——责任锚定后随批收口，
test 侧零产品波及）：
1. `fireball5_golden_antimagic_boundary_is_covered`——b7bb31632 判别笔给 fireball-5.json 追加
   faithful_player 支，守卫的未知 label panic 白名单没跟（`monster|monster_undead` 之外即红，
   自判别笔起 workspace 门恒红）。修 = 白名单补 `faithful_player`（checked 计数同步跳过）。
2. `tooth_target_hp_new_criterion_matches_old_on_existing_mabmabe`——旧判据的逐帧恒等式
   前置对**多拍**支（stone_time20 双拍：末帧 98+3=101≠100 是多拍本征形状）与**怪目标**支
   （monster：target_hp 变异不走新判据的 TargetMonsterHp 面，变异 A 不生效）不定义；
   自 MG-48 S4（130bf2d35）落 stone_time20 起即红。修 = 等价性前置/变异块收窄到
   **单拍玩家目标支**（s5/s13 继续全链证明），多拍支只钉「新判据对未变异件绿」。

**签名收敛注记**：`pump_slots_once`/`settle_struck_slot` 去 hitter 参数（玩家受害者 hitter
656 已在结算时刻入队）；`drain_refmsg_slots_step` 与 `SpellFrameRig::deliver` 的
SEG_DELIVERY 补泵两处调用点随签名收敛；`flush_hitter_name_colors` 仍服务于怪结算趟
（怪受害者恒无 hitter——`SetPkFlag` 仅 `PlayObject` 处理自投递 8103 的自分支触发，
`PlayObject.Message.cs:1572`——语义不变）。
