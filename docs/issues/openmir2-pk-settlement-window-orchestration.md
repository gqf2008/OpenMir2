# openmir2-pk-settlement-window-orchestration：PK 结算真机编排配方（受害者先灰 + 同会话多刀连杀 + 656 全序）

> 卡：`openmir2-pk-settlement-window-orchestration`（作者 `openmir2-48`；tier=R，判级理由见 §1）。
> 起点：`walgit/master` = `73ad1d2df`（2026-12-07）。白名单：**T-331**（`next_t.py` 预约，
> 2026-12-06T12:27:48Z「已落地」——2026-12-07 事件 1+2 双证完成；
> 见 `mir2-rs/tests/parity/T-RESERVATIONS.md`）。
> **性质：本卡不改产品代码**。交付物 = ①可真机复现的编排配方；②预置/驱动脚本要求；
> ③判读器要求。PK 结算实现（默认 `intent` 臂 + 观测线）已合 master，本卡只解决
> 「怎么在真机上把结算路走通并取证」。
>
> **v5 版（2026-12-07 夜）**：新增 §2.5 **PkPoint 衰减相位**（两杀跨 60s 刻度 ⇒ 199 且无 249，
> 判据缺陷、非产品）；§3 二杀预期改为「[100,200] 且两杀落在 F1 登录后同一 60s 衰减窗」，
> B `Hp` 预置 120（工具 `--pk2-victim-hp` 拒绝 <64/>MaxHP），节奏 `--pk2-settle-ms 2000`；
> §7.4 记录 r1（BLOCKED-by-decay-phase）/r2（PASS）。T-331 已落地。
>
> **v4 版（2026-12-07 夜）**：订正登录落点机制——**只有 `HP<=0` 的死亡改写支才随机**；
> `HP>0` 登录精确落记录格（§3 引言、§7.3）。开窗前用 `hp_preset` 把 B/F1 的存档 HP 写回
> MaxHP ⇒ 登录即精确落位、walk 0 步；走位降为死亡路径/移位/安全垫。关联工具卡
> `openmir2-probe-walk-step`（f9，L 级：waypoints 走位 + pk2 编排接线）。
>
> **v3 版（2026-12-07 夜）**：追加「登录→走位→核位」前缀（§3、§7.3）；
> 2026-12-07 01:25 窗口在 B 首登位置门 BLOCKED，固定战区说法作废。
>
> **v2 版（2026-12-06 夜）**：§3 配方**整节重写**。原「A1 铺垫 + F1 单刀处决」配方经 23:07
> 实证**作废**——结算归属不是致命刀者，而是受害者 6s 内**首个命中者 `ExpHitter`**（§2.2）；
> 铺垫者 A1 占住 ExpHitter 且必灰 ⇒ 结算走 protected，**永不可能拿点**。新配方 = 受害者先灰 +
> 同一攻方连续多刀。事件 1 已于 2026-12-06 23:11 真机成立（收窗后判读 PASS，§7.2）。

## 1. 目的与判据

一次真机取证，四件套（**新配方口径**）：

1. **首杀结算**：`INF PK_SETTLE killer=F1 target=F1 point=100 roll=<r> t_ms=<t>`；
   灰名来自**受害者 B 自己**：`PKFLAG_SET actor=B color=47` 在击杀前 **60s 内**；
   B 的 `656(47)` 在案；**F1 本人无 `PKFLAG_SET`**（F1 全程白名，结算能出本身即证白）。
2. **二杀（必须同一会话）**：`PK_SETTLE killer=F1 point=200` + F1 的 `656(249)`（1→2 档）；
   B 重登后重新置灰、重新选位再杀。定点数**不跨会话**（§2.4）。
3. **归因**：B 的 `SM_NOWDEATH(34)` 与 F1 刀链对齐；F1 是 B 死亡前 6s 内的**首个命中者**
   （`ExpHitter`），且**首刀不致命**（首个命中必须在死亡处理前 ≥200ms 落账，§2.2）；
   同一事件 F1 落刀 ≥2 刀、相邻刀距 ≤6s（续期窗口）。
4. **不变量**：B 的灰必须覆盖致命刀；**A1（诱饵）全程不得命中 B**；除 F1 外任何人不得命中 B；
   诱饵不得被 B 打死（打死 ⇒ 非目标 settle，本轮作废，见 §3.1）。

判级 `tier=R`：产品帧面（656）与结算日志都是玩家可见/可读的真机事实；编排配方必须在真机验证，
不能只靠单测。**陈旧口径作废**：旧 §1 的「251→255→249 同一人全序」「首杀 +200ms 与 PKFLAG_SET
成对」只属于旧配方（攻方灰、过期回白），新配方下 F1 永不置灰、没有 255；`47` 属于受害者 B。

## 2. 机制事实（oracle 语义——**已知事实，不是缺陷**）

### 2.1 结算（罚则）运行在击杀者对象上

- `KillTargetTrigger` 由击杀者的 `RM_PLAYERKILLMONSTER` 触发
  （`src/M2Server/Player/PlayObject.Message.cs:2110` `RM_PLAYERKILLMONSTER`）；
  `this` = 击杀者，`killObject` = 死者（`src/M2Server/Player/PlayObject.cs:1632` `KillTargetTrigger`）。
- 进块门：`!VentureServer && !FightZone && !Fight3Zone` 且 `PvpLevel() < 2`
  （`src/M2Server/Player/PlayObject.cs:1688` `PvpLevel`，`PvpLevel = PkPoint / 100`，
  `src/M2Server/Player/PlayObject.cs:4352` `PvpLevel`）。
- 罚则门：`if (!IsGoodKilling(this))`（`src/M2Server/Player/PlayObject.cs:1728` `IsGoodKilling`），
  而 `IsGoodKilling(cert) => cert.PvpFlag`
  （`src/M2Server/Player/PlayObject.cs:5394` `IsGoodKilling`）——**读的是击杀者自己的 PvpFlag**。
- 罚则：`targetObject.IncPkPoint(KillHumanAddPKPoint)`（`src/M2Server/Player/PlayObject.cs:1730` `IncPkPoint`），
  **oracle 字面臂的 `targetObject` 是死者**（字面 bug：罚被杀者，见 master 的 PK 结算卡）；
  本仓默认臂（`MIR2_PK_SETTLEMENT` 未设 = `intent`）按设计件把罚则移到**击杀者**。
  两臂共用同一个 `IsGoodKilling` 门（RNG 门也共用，开关不改变 RNG 流）。

### 2.2 结算归属 = 受害者 6s 内首个命中者（`ExpHitter`），**不是致命刀的人**

- 玩家死亡路径把 `RM_PLAYERKILLMONSTER` 发给死者的 **`ExpHitter`**
  （`src/M2Server/Actor/BaseObject.cs:2439` `ExpHitter`；`ExpHitter.Master` 分支给宠物主人）。
  ⇒ `KillTargetTrigger` 跑在**首个命中者**身上，`IsGoodKilling` 读的也是**首个命中者**的 `PvpFlag`。
- `ExpHitter` 的认领语义（`src/M2Server/Actor/BaseObject.cs:1753` `SetLastHiter`）：
  **只在为空时认领**；同一命中者再次命中才续期；**6s 过期**
  （`src/M2Server/Actor/BaseObject.Base.cs:128` `ExpHitter`）。它只由 `RM_STRUCK` 写，
  而玩家目标的 `RM_STRUCK` 是 **+200ms 延迟投递**
  （`src/M2Server/Actor/BaseObject.Attack.cs:57` `SendStruckDelayMsg`，
  到点后受击方 `src/M2Server/Player/PlayObject.Message.cs:1572` `SetPkFlag`）。
- 本仓镜像（高 churn 文件，只给符号锚）：`mir2-rs/crates/world-bevy/src/world.rs` 的
  `pk_settlement_impl`（`killer_id` 取 `exp_hitter`）、`inc_pk_point_impl`；
  `mir2-rs/crates/world-bevy/src/entity.rs` 的 `set_last_hiter`（只在 None 时认领、同人续期）。
- 结论（本卡核心约束）：**先落刀者抢占归因**——铺垫者/旁人的第一刀会把击杀权拿走；
  若它带灰（或之后带灰），结算走 protected（被杀者收「正当规则保护」绿字），无点数、无
  `PK_SETTLE` 行。**致命刀的人是谁不影响归属**。

### 2.3 灰名怎么来、怎么没

- 物理命中 `nPower>0`：受击方收到 +200ms 延迟的 `RM_REFMESSAGE`
  （`src/M2Server/Actor/BaseObject.Attack.cs:57` `SendStruckDelayMsg`，延迟 200）；
  到点后受击方对攻方调 `SetPkFlag`
  （`src/M2Server/Player/PlayObject.Message.cs:1572` `SetPkFlag`）。
- `SetPkFlag` 门：`PvpLevel()<2 && targetObject.PvpLevel()<2 && !FightZone && !Fight3Zone && !PvpFlag`
  （`src/M2Server/Player/PlayObject.cs:4331` `PvpLevel`；`src/M2Server/Player/PlayObject.cs:4326` `SetPkFlag`）——
  `!PvpFlag` 是**受击方自己**的（受击方已灰时不置位攻方），`targetObject` = 攻方。
  已 flag 再命中**不产帧**（656 不重发）但无条件刷新过期时刻。
- 过期：`PvpFlag && (tick − PvpNameColorTick) > dwPKFlagTime(=60000)`
  ⇒ 清 flag + `RefNameColor()`（`src/M2Server/Player/PlayObject.cs:4357` `CheckPkStatus`；
  656 回 255）。扫描周期 `DecLightItemDrugTime=500` ⇒ 实际过期 ≈ **60.5s**。
- 灰名只由**玩家**攻方的落刀产生（`SetPkFlag` 要求攻方 `Race==Play`）；宠物/怪物伤害不置灰
  （`src/M2Server/Actor/AnimalObject.cs:128` `SetPkFlag` 是「宠物被打 → 主人置灰打宠物者」的护主方向）。
  ⇒ **新配方的灰只能由受害者 B 自己去打另一个玩家（诱饵）获得。**

### 2.4 定点数（PkPoint）不跨会话

- oracle 载入不读 PKPoint、登录时直接清零
  （`src/M2Server/Player/PlayObject.cs:1315` `PkPoint`；载入链同义）⇒ **重登归 0 是 oracle 语义**，
  两侧一致；差别只在存档列（oracle 写活态值、本仓漏写）——那属 R 级存档缺口，
  另卡 `openmir2-save-pk-point-writeback`，不影响本卡配方。
- ⇒ **二杀 200 必须与首杀在同一会话内完成**（F1 不重登）。B 死亡要重登是允许的，
  但 B 重登会清掉 B 的灰，**必须重新置灰**再杀。

### 2.5 PkPoint 衰减相位（判据关键）

- `DecPkPoint`：每 **`DecPkPointTime=60000` 毫秒**（**严格 `>`**，到点重设游标）扣
  `DecPkPointCount=1` 点；游标是**每玩家**的，自登录（首次运行时初始化为 now）起算。
  Rust `dec_pk_points`（world-bevy，符号锚）；oracle
  `src/M2Server/Player/PlayObject.Message.cs:249` `DecPkPointTime` 门、
  `src/M2Server/Player/PlayObject.cs:4379` `DecPkPoint`。
- ⇒ **两杀跨 60s 刻度 ⇒ 二杀结算 = 100−1+100 = 199**（不是 200）。
  `PvpLevel = PkPoint/100`：199/100=1 ⇒ 仍 1 级 ⇒ **`656(249)` 不出现**。
  「等 ≥60.5s 再二杀」的旧口径下，200 与 249 **结构性不可达**——这是判据设计缺陷，
  产品行为与 oracle 一致（2026-12-07 r1 实证）。
- ⇒ 干净 200 的硬约束：**两杀都落在 F1 登录后同一个 60s 衰减窗内**（二杀 < 登录+60s，
  严格小于下一个刻度）。200 ⇒ 跨到 2 级 ⇒ 656(251)→656(249)。
- 跨刻度得到的 **199 是已记录语义**（非红）；不得用它宣称 200/249 已达成。

### 2.6 本仓实现与观测线（高 churn 文件，仅符号锚）

- `mir2-rs/crates/world-bevy/src/world.rs`：`PkSettlement` / `pk_point_target` / `set_pk_flag_impl`
  （默认臂 `killer_flagged` 门 = §2.1 的 `IsGoodKilling` 同源；`MIR2_PK_SETTLEMENT=oracle` 切字面臂）。
- `mir2-rs/bins/game-svr/src/lib.rs`：`apply_pk_settlements`（帧/日志应用）、`pk_settle_log_line`、
  `pk_flag_set_log_line`、`epoch_ms`（两行共用 `SystemTime` 毫秒时钟）。
- 日志两行（格式即契约，按空格与 `=` 解析）：
  `INF PK_SETTLE killer=<名> target=<名> point=<i32> roll=<i32> t_ms=<epoch_ms>`
  `INF PKFLAG_SET actor=<名> color=<u32> t_ms=<epoch_ms>`
  `point` = 结算后**目标实体**的 `pk_point` 总值（100→200）；`roll` = 武器诅咒 `Random(5)`，未抽为 -1。
  `PK_SETTLE` **只在 `pk_point_target.is_some()` 时打行**（protected 支不记）——「没有行 ≠ 没结算」，
  判据须帧面 + 日志互证。

## 3. 编排配方（推荐：受害者先灰 + 同一攻方多刀连杀）

角色：**B**（受害者，**先灰者**，用高 HP 档 271/989）、**A1**（诱饵，**高 HP 站桩、全程不还手**）、
**F1**（处决者，**全程白名**，同会话完成两杀）。同图非 SAFE/FIGHT（现成点：3 号图
`(350,148)/(351,148)`，2026-12-06 窗口 s4/s6 已验可走、可打真伤害）。

> **登录落点（按存档 HP 分路径，2026-12-07 订正）**：
> - **`HP > 0`**：登录**精确落在记录格**——`MapName/CurrX/CurrY` 直接取存档
>   （`src/GameSrv/Word/WorldServer.cs:1105` `MapName`、`src/GameSrv/Word/WorldServer.cs:1106` `CurrX`、
>   `src/GameSrv/Word/WorldServer.cs:1107` `CurrY`），HP 取存档（`src/GameSrv/Word/WorldServer.cs:1114` `Abil`），**无随机**。
> - **`HP <= 0`**：走**死亡改写支**（`src/GameSrv/Word/WorldServer.cs:324` `Abil` 门 → `src/GameSrv/Word/WorldServer.cs:349`
>   `Abil` 写 14），落点 = `Home` −2 + Random(5)（±2 随机，`src/GameSrv/Word/WorldServer.cs:339` `CurrX`、
>   `src/GameSrv/Word/WorldServer.cs:340` `CurrY`），且 `Home` 已被 `GetStartPoint()` 覆盖为出生点表坐标（330,330）。
> ⇒ 2026-12-07 01:25 的 BLOCKED 根因是 **B 的存档 HP=0 触发了死亡支**，不是「所有登录都随机」。
> ⇒ 开窗前用 `hp_preset` 把 B/F1 的 `characters_ablity.Hp` 写回 MaxHP ⇒ 登录即精确落位、
>   walk 0 步；走位只用于死亡路径/移位/安全垫（Rust 侧同源 `relocate_on_death`，world-bevy）。

1. **前置登记（硬门，不做不许开打）**：
   - **`hp_preset`（硬门）**：开窗前把 B 的 `characters_ablity.Hp` 写 **120**（MaxHP 保留 271；
     工具 `--pk2-victim-hp` 拒绝 `<64` 或 `>MaxHP`）；F1 保持满血（989）。护栏同 `db_preset`：
     前后全表 MD5、仅目标行可变、失败回滚；`HP>0` 登录即精确落 `CurrMap/CX/CY`，walk 0 步；
   - **衰减窗（硬门）**：两杀必须落在 **F1 登录后同一个 60s 衰减窗**内（§2.5），节奏参数
     `--pk2-settle-ms 2000`；否则二杀只得 199（记录语义，见 §7.4 r1）；
   - **走位能力（降级为安全垫）**：仅死亡路径、移位或核位失败时使用（缺口卡
     `openmir2-probe-walk-step`，f9，L 级：waypoints 走位 + pk2 编排接线）；
   - **登录后核位**：读自己坐标帧确认在 V/诱饵格/exec 格（`HP>0` 路径应为精确格）；
     不得沿用 DB 预置格的「以为在位」；
   - **武器 DC 区间**：登记 B 与 F1 的武器 DC（例：2026-12-06 事故 `loadbot10` 带皓月神剑
     DC18–130，**8 刀打死 19HP 诱饵**，产生非目标 settle）；
   - **诱饵 HP**：A1 必须用高 HP 站桩（≥271，最好 989），且 **A1 全程不得命中 B**；
   - **受害者 HP 档**：B 必须扛得住第一刀（首刀不得致命，§2.2）——r2 用 `Hp=120` 预置，
     实测首刀 21（剩 99），两杀刀数压到 7/5；
   - 位置预置（三人以上，±12 格视野内）、只读核 `pk_point` 全 0（§5.3）。
2. **B 置灰**：B 对 A1 打出**至少一次带伤害命中**（A1 的 `SM_STRUCK(31)` 出现在 B 自己的流里，
   `series`>0）⇒ +200ms 后 A1 对 B 调 `SetPkFlag` ⇒ B 灰：日志
   `PKFLAG_SET actor=B color=47`、B 的 `656(47)`。**A1 必须活着**：B 打得越少越好
   （一次命中即可；DC 高的 B 需先算刀数，或用低 DC 武器）。
3. **F1 处决**：F1 对 B **连续多刀**（第一刀非致命、相邻刀距 ≤6s 续期 `ExpHitter`，
   B 灰期 60s 内完成击杀；F1 全程不得打其他白名玩家，否则 F1 自灰）。
   - B 死亡 ⇒ `PK_SETTLE killer=F1 point=100` + F1 的 `656(251)`（0→1 档）；
   - F1 的刀若没杀死 B 而在 6s 内停手，B 的灰还在，可继续补刀；
   - 旁证：F1 的首刀在 B 的流里是 `SM_STRUCK`（hitter=F1），B 的 `SM_NOWDEATH(34)` 对齐 F1 刀链。
4. **二杀（同一会话）**：B 死亡 → 确认 B 的存档 `Hp=0`（死亡落库）→ B 登出 →
   `hp_preset` 把 B 的 `characters_ablity.Hp` 写回 **120**（`--pk2-victim-hp`）→ B 重新登录
   （`HP>0` ⇒ **精确落 V**，无随机、不回 HP=14）→ 重走第 2 步（B 再打 A1 置灰）→ F1 再连续
   多刀杀 B ⇒ `PK_SETTLE killer=F1 point=200` + `656(249)`。**两杀都必须压在 F1 登录后同一
   60s 衰减窗内**（§2.5）；跨刻度则得 199（无 249），属记录语义、不判红。**F1 不得重登**（重登 PkPoint 归 0，200 拿不到）；
   两杀之间 F1 可以等待，但 B 的灰（每次 ≤60s）与 `ExpHitter`（6s）按第 2、3 步重新建立。
5. **收尾**：三端 `frames.ndjson` 的 656 行（并集，47 属于 B、251/249 属于 F1）、`c2s.ndjson`
   的攻击帧、服务端日志（每事件一条 `PK_SETTLE` + B 的 `PKFLAG_SET`）、`run.json` 入档。

### 3.1 X 配方作废（保留作历史教训，**不再可选**）

原「A1 铺垫把 B 压到 HP≤30 + 处决链 F1..Fn 各出单刀」**作废**。原因（2026-12-06 23:07 实证）：
A1 的第一刀即占住受害者的 `ExpHitter`（§2.2），且 A1 打白名 B 必然自己带灰
⇒ 结算在 A1 身上跑、`IsGoodKilling(A1)` 为假 ⇒ 走 protected：**有真实死亡、零结算、零 PK 消耗**
（第二轮 kill1 已证：真杀、无 `PK_SETTLE`、DB 点数不变）。「哪个 Fi 补最后一刀」与归属无关。
**注意区分**：旧配方里「A1 误杀 B」与「A1 首刀占归因」是两件事——后者即使 A1 只打一刀也会发生。

替代配方（证据强度递减）：

- (b) **怪物先打残 + 玩家补刀**：**删除**。怪物先命中即占住 `ExpHitter`，而 `ExpHitter` 非玩家
  且无主人 ⇒ 死亡路径根本不发 `RM_PLAYERKILLMONSTER` ⇒ **无结算、拿不到点**（§2.2）。
- (c) **宠物处决**：F1 召唤宝宝打死已灰的 B——结算归 F1（`ExpHitter.Master` 分支），F1 无灰
  ⇒ 100/200 与 251/249 能拿；B 的灰仍由 B 打诱饵获得（灰不靠攻方）。**只能证结算半面**：
  攻方非玩家、无 F1 的 CM_HIT/`SM_STRUCK(hitter=F1)` 攻击帧，归因只能靠 `Master` 关系。
- (d) **不在真机做**：以单测 + 日志路径证结算臂（`pk_obs_lines_tests` 已钉日志格式、`world.rs`
  的 PK 用例已钉门）——但本卡作为 R 级窗口项仍记「未采」。

## 4. 通道与坑（2026-12-06 窗口实锤）

- 探针 `nearest:<名>` 的展示名尾随反斜杠已归一（`card/probe-nearest-name-normalization` 已合入
  本次起点，`8575b35c9` 前的 `8ccd9661b`）。固定格 `target_xy` 仍建议用于可复现证据链；
  两模式均须三人 ±12 格内。
- 固定格 `kill` 步的相邻出手 = `interval_ms`（每轮只 pump 一次；不是 track 模式的 2×interval）
  ⇒ **F1 的多刀间隔由驱动脚本控制，必须 ≤6s 且不重启会话**。
- 攻方已带灰时再命中：`SetPkFlag` 不产帧、不记行（只续期）⇒ 日志 `PKFLAG_SET` 行数少于
  落刀次数是正常的。**F1 命中 B（已灰）不会让 F1 置灰**（门的 `!PvpFlag` 看受击方 B，已灰 ⇒ 拒绝）。
- 656 发给 ±12 格观察者（含自己）；两侧 probe 的 656 取并集再判序。
- **失败模式「B 把诱饵打死」**：B 的 DC 高 + 诱饵 HP 低 ⇒ 产生**非目标 `PK_SETTLE killer=B`**
  （2026-12-06 事故：19HP 诱饵 8 刀被打死）。这不是产品缺陷，但**该轮事件作废**（配方前置没做，
  §3.1 前置登记）；判读器只记录、不判产品红。
- **失败模式「诱饵死亡后格位易主」**：诱饵 A1 被打死后，其所在格会被之后登录/走位经过的角色占用
  （2026-12-06 实测：A1 死后 F1 新登录落在该格，B 的还击刀落在 F1 身上，F1 掉血 989→917）。
  新配方要求 A1 全程存活；若 A1 已死，下一轮必须先处理「格位已易主」，重新预置 A1 位置并核
  三人格位，不得沿用旧坐标直接开打。

## 5. 预置/驱动脚本要求（本卡交付物之一）

1. `db_preset`：N 行位置（B、A1、F1..F2）；`--allow-row` 覆盖这些角色的非位置列；
   其它行零 diff（全表 MD5）。**注意：预置只写 Map/CX/CY/Home*；登录落点由存档 `Hp` 分路径**
   （`HP>0` 精确落记录格，`HP<=0` 走死亡支随机落 Home±2，§3 引言）——必须配合 `hp_preset`。
2. 驱动参数（2026-12-07 终稿）：`--pk2-victim-hp 120`（Hp 预置，拒绝 `<64/>MaxHP`）、
   `--pk2-settle-ms 2000`（压缩两杀节奏、压进同一 60s 衰减窗）、`--pk2-wait-bait-ms` 按需回血；
   f9 终稿 sha：`run_window.py` `3ca6d0a0`、`run_pk2.sh` `ec43e1b1`、`hp_preset.py` `faa939a4`。
3. probe 能力缺口（需工具卡补，或在驱动脚本里绕过）：
   - **「打一刀就停 / 打到 HP 阈值就停」**：现有 `kill` 步只有 `max_swings`，没有 HP 阈值。
     两条路：① 给 probe 加「读自身流里某 ActorId 的 `SM_STRUCK.param`，≤阈值停」的步；
     ② 驱动脚本逐刀驱动（每刀后读 `frames.ndjson`）。
     **新配方的阈值语义变了**：B 只需**一次带伤害命中**（置灰），不需要压 HP；
   - **处决多刀**：固定格 `kill`，F1 侧 `max_swings≥2`，相邻刀距 ≤6000ms；B 的 HP 从 F1 自己的
     流里读（`SM_STRUCK` 的 `param`=结算后 HP）；
   - **B 重登**：B 死亡后 `relogin` + 回预置点；`kill` 步未致死时 probe 报
     `target alive after N swing(s)`，驱动须当正常分支处理。
4. 只读前置：三个以上账号 `pk_point` 全 0；复跑前确认上一轮没有产生非预期 100 点（§6）。
5. 判读器：`E:/OPC/docs/handoffs/window-20261206-tools/frames48_pk_x.py`（不进仓）——用法与语义：
   - `--recipe flagged`（新配方）、`--events 1|2`、`--victim-name B`、`--killer-name F1`、
     `--victim-max-hp <B 的 max HP>`（受害者 id 指纹）、`--killer-id <F1 actor id>`（可省，自动按死亡推断）、
     `--align-ms`（死亡与末刀的容差）、`--since-ms`（日志游标）；
   - 断言：`pkx-settle`（按 killer 过滤后 F1 恰 N 笔 100→200）、`pkx-flag`（每事件 B 一笔置灰）、
     `pkx-grey`（F1 的 656 子序 251→249）、`pkx-deaths`（34 与 F1 刀对齐）、`pkx-killhit`
     （每事件 F1 ≥2 刀、首刀非致命、刀距 ≤6s、非 F1 命中 B=0）、`pkx-victimgrey`（B 灰覆盖首刀）；
   - `--selftest` 内置正负例（含 A1 命中 B ⇒ 红、B 未灰 ⇒ 红、首刀即致命 ⇒ 红）。
6. 证据目录：**成功轮与失败轮分目录**（如 `window-YYYYMMDD/pk/<轮>/`），失败轮原样保留、不覆盖。

## 6. 一次性消耗与重跑纪律

- `DecPkPointTime=60000` / `DecPkPointCount=1`（部署 `Server.conf` 第 416/417 行）
  ⇒ 200 点需 **200 分钟**自然衰减：同一角色一次干净成功后 3 小时内无法再产完整全序。
- 首杀成功（100 点）而二杀失败 ⇒ 同会话内重试仍可拿 200（只要 F1 未重登、点数未衰减）；
  跨会话重来则从 0 开始。
- 失败轮不重试超过一次；**`PK_SETTLE` 一出现立刻核数**，防把二杀顶掉。
- 开跑前只读核 `pk_point=0`（三账号），并在 RESULT 里写明实测值。
- **PkPoint 不落库**（§2.4）：窗口内所有点数只在内存；DB 复核为 0 是预期，不作判定依据。

## 7. 2026-12-06 窗口证据

### 7.1 失败轮（只读保留，教训已并入 §3.1/§4）

- `E:/UserTemp/window-20261206/s4/`（旧配方固定格轮）：victim@`(351,148)`、6 刀 4 中
  （伤害 23/26/10/25）、每 32s 回血≈+16、`656(47)`@t=68394、`656(255)`@t=191351/192850、
  **0 行 `PK_SETTLE`**、`PKFLAG_SET` 2 行（12:13:24.805 / 12:15:32.865）。判读
  `E:/UserTemp/window-20261206/pk/round1-prepblocked/`（铺垫被回血抵消，14 会话未收敛）。
- 第二轮（X 配方：A1 铺垫 + F1 单刀）：真杀、**零 `PK_SETTLE`、零 PK 消耗** ⇒ `ExpHitter`
  归因机制由此发现；判读 `E:/UserTemp/window-20261206/pk/round2-exp-hitter-protected/`。

### 7.2 新配方事件 1：**PASS（采信）**

- 证据：`E:/UserTemp/window-20261206/pk/round3-flagged-event1/{RESULT-48.log,judge.log}`；
  帧面 `E:/UserTemp/window-20261206/s4/{victim,attacker/kill1-01,bait/bait1}/frames.ndjson`。
- 日志原文（since-ms=1796569833080 起，窗口内仅三行）：
  `15:10:49.900 PK_SETTLE killer=loadbot10 target=loadbot10 point=100 roll=1 t_ms=1796569849900`
  （B 误杀 19HP 诱饵 = 配方事故，记账不判红）
  `15:10:50.092 PKFLAG_SET actor=loadbot10 color=47 t_ms=1796569850092`
  （B 置灰，距致命结算 **28.668s < 60s** ⇒ 灰覆盖致命刀）
  `15:11:18.760 PK_SETTLE killer=loadbot12 target=loadbot12 point=100 roll=3 t_ms=1796569878760`
  （**目标事件 1**：F1 白名击杀已灰的 B）
- 判据 6/6：settle（按 killer 过滤恰一笔 100）、flag（B 每事件一笔置灰）、grey（F1 656 仅 251，
  无 47/255）、deaths（B 的 34 对齐 F1 刀链）、killhit（F1 14 刀、首刀非致命、刀距 ≤6s、非 F1 命中 0）、
  victimgrey（B 灰早于 F1 首刀且 ≤60s）。**F1 本轮无 `PKFLAG_SET`**（全文唯一一笔 loadbot12 置灰
  在上一轮 15:05:12，早于 since-ms）。
- 事件 2 未做（23:14 收窗）：F1 的 100 是会话内存态，二杀须同一会话，本轮无二杀证据。
- **PkPoint 落库差距**（R 级，另卡 `openmir2-save-pk-point-writeback`）：本仓存档列漏写活态值；
  oracle 载入不读、登录置 0（§2.4），故窗口后 DB `PkPoint=0` 是预期，不是本卡判据。

### 7.3 2026-12-07 01:25 窗口：**BLOCKED pre-kill（登录落点随机）**

- 结果行原文：`RESULT pk2 BLOCKED b_login_pos={'x': 328, 'y': 328, 'actor': 37058} want=(332, 331)`
  （B 首登 1.5s 后即被位置门拦下）。
- 机制归因（权威）：**B 的存档 HP=0 → 登录走死亡改写支**（`src/GameSrv/Word/WorldServer.cs:324`
  `Abil` 门 → `src/GameSrv/Word/WorldServer.cs:349` 写 14），落点 = `Home` −2 + Random(5)
  （±2 随机，`src/GameSrv/Word/WorldServer.cs:339` `CurrX`；`GetStartPoint()` 已把 Home 覆盖为
  出生点表坐标 330,330）。`HP>0` 登录是**精确记录格、无随机**（§3 引言）。
  两轮实测不同：2026-12-06 落 `(332,331)`、2026-12-07 落 `(328,328)`——两次都是**死亡后重登
  （存档 HP=0）**，正是死亡支的随机落点。
- 零消耗：事件 1 未开始（诱饵/F1 从未登录、零出手）；自 START_MS 之后
  `PK_SETTLE`/`PKFLAG_SET` **0 行**，无 `SM_STRUCK(31)`、无 656 帧；三账号 `PkPoint=0`。
- DB 指纹：01:14 pair 299260b0→9ae81374；01:14 exec →8573a58a；01:25 两次预置
  before/after 均 8573a58a（changed_ids=[]，目标已在位）；窗口后 **1df2051e**——仅
  **12246（loadbot10）一行**变化（服务端登录存档把 MapName/CX/CY 332,331→328,328、
  Home*→330,330），其余 11840 行零变化。
- 对配方的修正：§3 改为「`hp_preset` 精确落位（走位为安全垫）→ 核位 → 置灰/出刀」；
  固定战区说法删除（§3 引言）。
- **根因订正（v4）**：BLOCKED 的直接根因是 **B 的存档 HP=0 触发了死亡改写支**——`HP>0`
  登录是**精确记录格、无随机**（`src/GameSrv/Word/WorldServer.cs:1105` `MapName` 等），随机只发生在
  `HP<=0` 支（`src/GameSrv/Word/WorldServer.cs:324` `Abil` 门 → `src/GameSrv/Word/WorldServer.cs:349` 写 14）。
- **B 重登 HP=14 风险改由 `hp_preset` 规避**：开窗前把 B 的存档 HP 写回 271，即走 `HP>0`
  精确落位路径，**不再依赖回血等待**；首刀门仍按实测刀伤定阈。
- 证据：`E:/UserTemp/window-20261207/`（RESULT.log、pk2/victim 21 帧登录流、db-backup 指纹）。

### 7.4 2026-12-07 02:15 HP 预置版：r1 BLOCKED-by-decay-phase / r2 **PASS**

- **r1（BLOCKED，判据缺陷）**：证据 `E:/UserTemp/window-20261207-pk2hp/`。两笔 settle 原文：
  `18:15:49.089 PK_SETTLE killer=loadbot12 point=100 roll=0 t_ms=1796580949089`、
  `18:16:21.564 PK_SETTLE killer=loadbot12 point=199 roll=1 t_ms=1796580981564`（差 **32.475s**）。
  F1 登录 02:15:18.234 ⇒ 首个 60s 刻度（严格 `>`）落在两杀之间（100−1=99，+100=199）；
  `199/100=1` ⇒ 无 656(249)。**判据设计缺陷、非产品红**：产品行为与 oracle 一致；
  「等 ≥60.5s 再二杀」的旧口径结构性不可达 200/249（§2.5）。
- **r2（PASS）**：证据 `E:/UserTemp/window-20261207-pk2hp-r2/`（判读全文 `pk2-judge/RESULT-48.log`）。
  窗口内日志恰 4 行：
  `18:18:48.705 PKFLAG_SET actor=loadbot10 color=47`、
  `18:19:05.143 PK_SETTLE killer=loadbot12 point=100 roll=1`、
  `18:19:13.957 PKFLAG_SET actor=loadbot10 color=47`、
  `18:19:23.980 PK_SETTLE killer=loadbot12 point=200 roll=-1`。
  判据 6/6：settle [100,200]；B 每事件一笔 47；F1 无 PKFLAG_SET；F1 的 656 子序 251→249
  （recog=F1，B 的 47 行按 recog 过滤不计入）；deaths=2 均在 V(332,331)；首刀非致命
  （事件 1 dmg=21、事件 2 dmg=18，B 首刀前 HP≈120）；刀距 ≤6s；非 F1 命中=0。
  F1 登录 02:18:49.064，两杀 +16.1s/+34.9s ⇒ 同一 60s 衰减窗 ⇒ 200 ⇒ 2 级 ⇒ 249。
  HP 预置报告：`db-preset/pk2-hp-021838.json`（loadbot10 0→120，changed_ids=[12246]，
  unexpected_diff=[]，column_changes 仅 Hp；loadbot12 skip=989）与 `pk2-hp-re-021907.json`。
- 判读器本轮修正（仓外）：flagged 配方 victimgrey 改**日志口径**（B 重登换 actor id、
  47 帧只出现在观察者流；灰持续 60s ⇒ 结算前 60s 内的 `PKFLAG_SET actor=B` 即证覆盖），
  `--selftest` 20 例 PASS；判据语义未变。

## 8. 判据值速查

| 项 | 值 | 来源 |
| --- | --- | --- |
| 656 调色板 | 灰 47 / 黄 251 / 红 249 / 白 255 | 部署 `Server.conf` 740/744/745；255 为构造默认 |
| 新配方 656 归属 | 47=B（受害者自己置灰）；251/249=F1（跨档）；**无 255** | §3；2026-12-06 事件 1 |
| 灰名时长/过期 | `PKFlagTime=60000` + `DecLightItemDrugTime=500` ⇒ ≈60.5s | 部署 `Server.conf` 418/421 |
| 归因窗口 | `ExpHitter` 只在空时认领、同人续期，6s 过期 | §2.2 |
| 首杀 | `point=100` + F1 的 `656(251)` | 事件 1 实证 |
| 二杀 | `point=200`、`656(249)`、**同一会话** | §2.4、§3.4 |
| 罚点 | `KillHumanAddPKPoint=100`；`PvpLevel=PkPoint/100`，`<2` 才有罚则/置灰 | 部署 `Server.conf` 419；§2.1 |
| 衰减 | 1 点 / 60000ms（Count=1） | 部署 `Server.conf` 416/417 |
| 衰减相位（判据） | 1 点/60000ms（严格 `>`），游标自登录起算；同窗两杀=200、跨刻度=199（无 249） | §2.5；r1/r2 |
| B Hp 预置 | `Hp=120`（MaxHP 271；工具拒绝 `<64/>MaxHP`）；首刀非致命（实测 21） | §3；r2 |

## 9. 不在本卡范围

- PK 结算实现本体（默认臂 / `MIR2_PK_SETTLEMENT=oracle` 字面臂 / 观测线）。
- 红名保护等级门（`RedPKProtectLevel`）、PK 点自然衰减实现、行会战豁免。
- 工具卡（probe 归一化 / `db_preset` 路径）——总监另开。
- **PkPoint 存档写回缺口**（R 级）——另卡 `openmir2-save-pk-point-writeback`。
