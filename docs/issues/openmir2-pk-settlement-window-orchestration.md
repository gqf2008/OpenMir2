# openmir2-pk-settlement-window-orchestration：PK 结算真机编排配方（单刀必杀 + 灰名过期门 + 656 全序）

> 卡：`openmir2-pk-settlement-window-orchestration`（作者 `openmir2-48`；tier=R，判级理由见 §1）。
> 起点：`walgit/master` = `45647332b`（2026-12-06）。白名单：**T-331**（`next_t.py` 预约，
> 2026-12-06T12:27:48Z「在用」；见 `mir2-rs/tests/parity/T-RESERVATIONS.md`）。
> **性质：本卡不改产品代码**。交付物 = ①可真机复现的编排配方；②预置/驱动脚本要求；
> ③判读器要求。PK 结算实现（默认 `intent` 臂 + 观测线）已合 master，本卡只解决
> 「怎么在真机上把结算路走通并取证」——2026-12-06 窗口的固定格重跑就是因编排不成立
> 记了 BLOCKED（见 §7）。

## 1. 目的与判据

一次真机取证，四件套：

1. **首杀结算**：`INF PK_SETTLE killer=A2 target=B point=100 roll=<r> t_ms=<t>` 后
   `PKFLAG_SET actor=A2 color=47 t_ms=<t'>`，且 `t' − t ∈ [150,300] ms`（日志格式见 §2 末）。
2. **656 全序**：`251`（首杀跨档 0→1）→ `255`（灰名过期回白）→ `249`（二杀跨档 1→2）。
   调色板字节：灰 **47** / 黄 **251** / 红 **249** / 白 **255**（部署 `Server.conf` 第 740/744/745 行；
   255 为 `BaseObject` 构造默认）。只认 `frames.ndjson` 中 `ident==656` 行的 `recog`（变色者
   ActorId）与 `param`（调色板字节），不读 ARGB、不读 nearby。
3. **二杀**：`PK_SETTLE … point=200`，且 +200ms **无** `PKFLAG_SET`（`SetPkFlag` 的
   `targetObject.PvpLevel()<2` 门在结算把击杀者推到 2 后不通过，oracle 原样）；
   ⇒ 配对判据只对首杀。
4. **不变量**：第二杀后 `PvpLevel=2`，第三杀起无罚则（`PvpLevel()<2` 结算门，§2）——
   200 点是单窗口上限，不要试图三连。

判级 `tier=R`：产品帧面（656）与落库列（`PkPoint`）都是玩家可见/可读的真机事实，
且 2026-12-06 窗口已证明编排本身是失败根因；编排配方必须在真机验证一次，不能只靠单测。

## 2. 机制事实（oracle 语义——**已知事实，不是缺陷**）

### 2.1 结算（罚则）在**击杀者**对象上运行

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
- 结论（本卡核心约束）：**击杀者只要在击杀前 60.2 秒内落过刀（命中带伤），结算时就已带灰
  ⇒ 走 protected 支（被杀者收「正当规则保护」绿字），无 IncPkPoint、无 `PK_SETTLE` 行。**
  ⇒ 多刀击杀拿不到 PK 点是 oracle 语义，不是缺陷；**击杀那一击必须是击杀者的单刀致命击**。

### 2.2 灰名怎么来、怎么没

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

### 2.3 本仓实现与观测线（高 churn 文件，仅符号锚）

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

## 3. 编排配方（推荐：铺垫攻方 + 处决链）

角色：**B**（受害者，站定不还手）、**A1**（铺垫，允许反复落刀）、**F1..Fn**（处决链，**每人都必须
在出手前从未落过刀 ⇒ 无灰名**）。同图非 SAFE/FIGHT（现成点：3 号图 `(350,148)/(351,148)`，
2026-12-06 窗口 s4/s6 已验可走、可打真伤害）。

1. **站位**：B 站 `(351,148)`；A1 与各 Fi 分占 B 的八向邻格（如 A1 西侧 `(350,148)`、
   F1 东侧 `(352,148)`、F2 北/南侧……；CM_HIT 只打正前方格，所有人必须与 B 八向相邻，
   彼此不得互相挡格）。
2. **预置与只读前置**：三人以上位置预置（`db_preset` 全表 MD5 + `--allow-row`）；
   三个 probe 登录后核位置；直连 MySQL 只读核 `pk_point` 全为 0（口令运行时取、不打印）。
3. **A1 铺垫**：A1 对 B 连击（≥850ms 间隔，`HitIntervalTime`），**读 B 的 HP**——A1 自己的
   `frames.ndjson` 里就有 B 的 `SM_STRUCK(31)` 帧（`recog`=B、`param`=结算后 HP、`series`=本次伤害，
   2026-12-06 s4 实测成立）。A1 在 **B 的 HP ≤ 30** 时**停手**（30 > 单刀上限 26，保证 A1
   的下一刀不会意外杀 B；A1 若杀了 B，A1 已灰 ⇒ protected，本轮作废但不消耗点数，B 重登即可重来）。
4. **处决链**：F1 对 B 打**恰好一刀**（固定格 `kill` 步 `max_swings=1`）：
   - 若 B 死亡（B 的 `SM_NOWDEATH(34)`/日志 `PK_SETTLE`）：本次处决刀就是杀击——F1 在出手前
     未落刀 ⇒ 无灰 ⇒ 结算罚 100、656(251)，+200ms 受击方 `SetPkFlag(F1)`（F1 此时 `PvpLevel=1`）
     ⇒ 656(47) + `PKFLAG_SET` 成对。
   - 若 B 未死（单刀伤害不足；F1 自此带灰，**不影响后续**）：F2 立刻补一刀，依此类推 F3、F4。
     因铺垫已把 HP 压到 ≤30、单刀 10–26，**≤3 刀内必死**，且**哪一个 Fi 的刀是致命刀，
     它出手前都从未落刀 ⇒ 结算必定罚点是它**。建议备 3–4 个处决账号。
5. **首杀后**：等 **>60.5s**（F_killer 灰名过期 ⇒ 656(255) 出现），B `relogin`（死亡不落库）
   并回到预置点（预置复核）。
6. **二杀**：A1 重新铺垫到 HP ≤30 → 处决链再跑。此时所有 Fi 距上次落刀已 >60.5s（第 5 步
   的等待覆盖）⇒ 全部重新「无灰」；同一处决者（若顺序不变即首杀者）拿到 200：
   `PK_SETTLE … point=200` + 656(249)；+200ms **无** PKFLAG_SET（`targetObject.PvpLevel()<2` 门挡）。
7. **收尾**：三端 `frames.ndjson` 的 656 行（并集）、`c2s.ndjson` 的攻击帧、服务端日志两/三行、
   `run.json`（`target_xy`、无 track）入档。

替代配方（证据强度递减）：

- (b) **怪物先打残 + 单攻补刀**：可单攻完成，但怪物落点/仇恨/回血时机难控，且难保证不在
  铺垫阶段被抢杀；
- (c) **宠物处决**：A2 仅召唤宝宝打死 B——结算罚则落 A2（`killer_id` 走 `exp_hitter → master`），
  A2 无灰 ⇒ 100/200 与 251/249 能拿；但攻方非 Play ⇒ 受击方**不置灰**、无 656(47)、无
  `PKFLAG_SET` ⇒ **656 全序的 47 与配对项取证不到**，只证结算半面；
- (d) **不在真机做**：以单测 + 日志路径证结算臂（`pk_obs_lines_tests` 已钉日志格式、`world.rs`
  的 PK 用例已钉门）——但本卡作为 R 级窗口项仍记「未采」。

## 4. 通道与坑（2026-12-06 窗口实锤）

- 用**固定格 `target_xy`**（`tools/probe/mir2_probe.py` 的 `_execute_kill`）；**不要用
  `nearest:<名>`**——它是精确匹配，部署 `HumanShowName` 模板让名尾带反斜杠（实测
  `loadbot10\\\`，3 个）⇒ 0 候选、拒空打（证据 `s4-blocked-200847/`）。
- 固定格 `kill` 步的相邻出手 = `interval_ms`（每轮只 pump 一次；不是 track 模式的 2×interval）。
  **任何间隔 <60.2s 的连击都会让攻方整场带灰**——这就是 2026-12-06 固定格轮 BLOCKED 的第二因。
- 攻方已带灰时再命中：`SetPkFlag` 不产帧、不记行（只续期）⇒ 日志 `PKFLAG_SET` 行数少于
  落刀次数是正常的。
- 656 发给 ±12 格观察者（含自己）；两侧 probe 的 656 取并集再判序。
- 失败模式「A1 把 B 打死」= protected 支（绿字给被杀者），**不产生点数消耗**；B 重登后可重来。
  真正的消耗点是 **首个 `point=100`**（§6）。

## 5. 预置/驱动脚本要求（本卡交付物之一）

1. `db_preset`：N 行位置（A1、F1..F4、B）；`--allow-row` 覆盖这些角色的非位置列；
   其它行零 diff（全表 MD5）。
2. probe 能力缺口（需工具卡补，或在驱动脚本里绕过）：
   - **「打到 HP≤阈值就停」**：现有 `kill` 步只有 `max_swings`，没有 HP 阈值。两条路：
     ① 给 probe 加「读自身流里某 ActorId 的 `SM_STRUCK.param`，≤阈值停」的步；
     ② 驱动脚本逐刀驱动 A1（每刀后读 A1 的 `frames.ndjson`），阈值 ≤30 停。
   - **处决刀**：固定格 `kill`，`max_swings=1`。未致死时 probe 会报
     `target alive after 1 swing(s)`——驱动脚本**必须把它当正常分支**（下一名处决者接手），
     不是错误终止。
   - 处决链的相邻两刀间隔 ≥1000ms（攻击间隔 850ms），且 **A1 停手 → F1 出刀 ≤2s**（32s 回血
     ≈+16，拖久会超过阈值）。
3. 只读前置：三个以上账号 `pk_point` 全 0；复跑前必须确认上一轮没有产生 100 点（§6）。
4. 判读器：泛化 `E:/OPC/docs/handoffs/window-20261206-tools/frames48_pk.py`
   （`SM_STRUCK` 的 `MessageBodyWL` hitter@body[8..12]、656 并集与首现序、`PK_SETTLE`/`PKFLAG_SET`
   配对）；新增断言：①处决者的 `CM_HIT` 恰 1 刀；②致命刀之前该处决者无落刀记录；
   ③首杀 251 与 47 的 recog 是同一 ActorId。
5. 证据目录：**成功轮与失败轮分目录**（如 `window-YYYYMMDD/s4/` 成功轮、
   `s4-attempt-<HHMMSS>/` 失败轮），失败轮原样保留、不重试覆盖。

## 6. 一次性消耗与重跑纪律

- `DecPkPointTime=60000` / `DecPkPointCount=1`（部署 `Server.conf` 第 416/417 行）
  ⇒ 200 点需 **200 分钟**自然衰减：**同一对角色一次干净成功后 3 小时内无法再产完整全序**。
- 首杀成功（100 点）而二杀失败 ⇒ 重跑拿不到 251（251 只在 0→1 档出现）；是否允许届时重置
  `pk_point` 由总监定（DB 写不在判读方职责内）。
- 失败轮不重试超过一次；**`PK_SETTLE` 一出现立刻停手核数**，防把二杀顶掉。
- 开跑前只读核 `pk_point=0`（三账号），并在 RESULT 里写明实测值。

## 7. 2026-12-06 窗口证据（失败轮，只读保留）

- `E:/UserTemp/window-20261206/s4/`（固定格轮）：victim@`(351,148)`、6 刀 4 中（伤害 23/26/10/25）、
  每 32s 回血≈+16、`656(47)`@t=68394、`656(255)`@t=191351/192850、**0 行 `PK_SETTLE`**、
  `PKFLAG_SET` 2 行（12:13:24.805 / 12:15:32.865）。判读全文 `s4/RESULT-48.log`。
- `E:/UserTemp/window-20261206/s4-blocked-200847/`（nearest 名匹配轮）：0 消费、0 攻击。
- `E:/UserTemp/window-20261206/s6-control/`：同图非 SAFE 对照，`SM_STRUCK(31)` 真伤害可打
  （刺激通道健康；`s6-control/RESULT-48.log`）。
- 判读工具基线：`E:/OPC/docs/handoffs/window-20261206-tools/frames48_pk.py`。

## 8. 判据值速查

| 项 | 值 | 来源 |
| --- | --- | --- |
| 656 调色板 | 灰 47 / 黄 251 / 红 249 / 白 255 | 部署 `Server.conf` 740/744/745；255 为构造默认 |
| 灰名时长/过期 | `PKFlagTime=60000` + `DecLightItemDrugTime=500` ⇒ ≈60.5s | 部署 `Server.conf` 418/421 |
| 罚点 | `KillHumanAddPKPoint=100`；`PvpLevel=PkPoint/100`，`<2` 才有罚则/置灰 | 部署 `Server.conf` 419；§2 |
| 首杀配对 | `PKFLAG_SET.t_ms − PK_SETTLE.t_ms ∈ [150,300]` | 观测线卡 + 2026-12-06 窗口单 |
| 二杀 | `point=200`、656(249)、**无** PKFLAG_SET | `SetPkFlag` 的 `targetObject.PvpLevel()<2` 门 |
| 衰减 | 1 点 / 60000ms（Count=1） | 部署 `Server.conf` 416/417 |

## 9. 不在本卡范围

- PK 结算实现本体（默认臂 / `MIR2_PK_SETTLEMENT=oracle` 字面臂 / 观测线）。
- 红名保护等级门（`RedPKProtectLevel`）、PK 点自然衰减实现、行会战豁免。
- 工具卡（probe 归一化 / `db_preset` 路径）——总监另开。
