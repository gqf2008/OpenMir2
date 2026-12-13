# D-24 怪物侧负 TickCount 门 — 穷举清单与修法（2026-12-14）

卡 `openmir2-negativetick-family-fix-d24`；分支 `card/d24-monster-tick`（base `053dd53a9`）。
范围：`src/M2Server/Monster/**` 与 `src/M2Server/Actor/BaseObject*.cs`（含 `AnimalObject.cs`——
`MonsterObject`/`NormNpc` 的共同基类，Grep 口径下所有怪物/守卫实例都会经过它的构造器）。

## 1. 族定义（与 D-23 同口径）

「tick 字段**可能为 0** + `(HUtil32.GetTickCount() - tick)` 差值门 / deadline 比较」：
负钟（`Environment.TickCount` 为 int32 开机毫秒，uptime > 2^31 后为负）下

- `>` 型门：`负 - 0` 恒负 ⇒ **恒假**（自锁）；`now > deadline` 同病；
- `<=` 型门：`负 - 0` 恒负 ⇒ `<= window` **恒真**（永不刷新）。

修法统一为 `TickGate` 的 0=unset 哨兵（`ElapsedBeyond`/`WithinInterval`，unchecked 回绕差值）；
复合站点（0 有显式含义、或外层还有 `> 0` 守卫）收进 `MonsterTickGate` 站点谓词，便于逐条驱动单测。
正 tick 下与原表达式逐字等价（唯一差异是 `tick == 0` 且 `uptime < window` 的退化窗口——该窗口里
原门本就表达「从未发生」）。

## 2. 本卡修复的站点（8 条谓词 / 8 个站点）

| # | 站点（修后行号） | 原式 | 0 的来源 | 修法 |
| --- | --- | --- | --- | --- |
| 1 | `src/M2Server/Monster/MonsterObject.cs:138` | `(now - SearchTick) <= SearchTime` → return | `src/M2Server/Monster/Monsters/ExplosionSpider.cs:15` / `src/M2Server/Monster/Monsters/SpiderHouseMonster.cs:18` 构造期显式 `SearchTick = 0` | `MonsterTickGate.SearchThrottled`（`!ElapsedBeyond`；0=未刷新 ⇒ 不节流） |
| 2 | `src/M2Server/Monster/MonsterObject.cs:374` | `now > MasterRoyaltyTick` | `:372` 显式置 0 = 立刻叛变（SpiritMutinyTick 生效时） | `RoyaltyDeadlineReached`（`0 || now > tick`） |
| 3 | `src/M2Server/Monster/MonsterObject.cs:388` | `MasterTick > 0` 守卫 + `(now - MasterTick) > 12h` | `MasterTick` 仅 `src/M2Server/Magic/MagicManager.cs:763` 在入魔时写；负钟下写成负值，`> 0` 守卫误判「未设」 | `SlaveTamedTimeout`（`!= 0 && ElapsedBeyond(12h)`） |
| 4 | `src/M2Server/Actor/BaseObject.Base.cs:114` | `(now - TargetFocusTick) > 30000` | `TargetCret` 直赋值路径（`src/M2Server/Monster/Monsters/ChickenDeer.cs:45`、`src/M2Server/Monster/Monsters/CentipedeKingMonster.cs:76`、`MakeClone` 拷贝）不置 `TargetFocusTick` | `TargetFocusExpired` |
| 5 | `src/M2Server/Actor/BaseObject.Base.cs:219` | `ShowHp && (now - ShowHpTick) > ShowHpInterval` | `RM_DOOPENHEALTH -> MakeOpenHealth`（`BaseObject.cs:944`）只置 `ShowHp`，`ShowHpTick` 仅 `src/M2Server/Magic/MagicManager.cs:436` 写 | `ShowHpExpired` |
| 6 | `src/M2Server/Monster/Monsters/ElfWarriorMonster.cs:137` | `(now - DigDownTick) > 6 * 10 * 1000` | `DigDownTick` 仅 `AppearNow()` / 目标离开分支写；初始 0 | `DigDownDue` |
| 7 | `src/M2Server/Monster/Monsters/SandMobObject.cs:30` | `(now - _mDwAppearStart) > 3000` | `_mDwAppearStart` 仅现身分支写；初始 0（可见刷新时仍 0） | `AppearStartDue` |
| 8 | `src/M2Server/Monster/Monsters/RunAway.cs:40` | `(now - time1) > 5000` | `time1` 是每次 `Run()` 的局部 0（else 分支写局部无效） | `RunDelayDue` |

谓词实现：`src/M2Server/Monster/MonsterTickGate.cs:23-74`。

## 3. 穷举审计：32 个差值字段 / 101 个门，其余不改（逐类理由）

### 3.1 构造期已播种（AnimalObject 构造器，`src/M2Server/Actor/AnimalObject.cs:76-83`）

`AttackTick`、`WalkTick`、`SearchEnemyTick`、`WalkWaitTick`、`RunAwayStart` 在**每次实例构造**时写成
`GetTickCount() - Random(3000)` / `GetTickCount()`（负钟下为负值，差值仍为小正）。

- 覆盖 `MonsterObject` 及其全部 `Monster/**` 子类（`Monsters/*.cs` 里所有 `Run/Walk/Attack/Search`
  覆盖门：AttackTick 21 文件、WalkTick 17 文件、SearchEnemyTick 20 文件——逐行清单见 §3.4）。
- **也覆盖守卫**：`ArcherGuard : GuardUnit : NormNpc : AnimalObject`（`src/M2Server/Monster/Monsters/GuardUnit.cs:14`、`src/M2Server/Npc/NormNpc.cs:18`），
  所以 `ArcherGuard.Run()` 的 `(now - WalkTick) >= WalkSpeed` / `(now - AttackTick) >= NextHitTime`
  在负钟下**不自锁**（构造期牙实证，见 §5）。

### 3.2 构造期已播种（BaseObject 构造器，`src/M2Server/Actor/BaseObject.cs:369-466`）

`SearchTick`（:442）、`PoisoningTick`（:443）、`VerifyTick`（:444）、`AutoRecoveryTick`（:445）、
`AutoChangeColorTick`（:456）、`SendRefMsgTick`（:377）、`RunTick`（:439，`now + Random(1500)`）。
对应门（`src/M2Server/Monster/MonsterObject.cs:138` 除外的 SearchTick 门、`BaseObject.Base.cs` 的 VerifyTick/AutoChangeColor、
`WorldServer.MonGen.cs:279` 的 RunTick 处理循环等）在负钟下差值正常。

### 3.3 标志/指针蕴含 tick 已写（0 不可达）

| 字段 | 依据 |
| --- | --- |
| `ThinkTick` / `CheckRoyaltyTick` | `MonsterObject` 构造器 :62/:67 |
| `HolySeizeTick` | `OpenHolySeizeMode` 同时置 `HolySeize`、tick、interval（`AnimalObject.cs:323-328`） |
| `CrazyModeTick` | `OpenCrazyMode` 同时置 `CrazyMode` 与 tick（`src/M2Server/Monster/MonsterObject.cs:465-470`） |
| `CrazyReady` / `CrazyTime` | 各自与 `CrazyReadyMode` / `CrazyKingMode` 同时置（`src/M2Server/Monster/Monsters/CowKingMonster.cs:60-80`） |
| `JumpTime` | `CowKingMonster` 构造器 :20 |
| `GhostTick` | `MakeGhost` 置 tick（`BaseObject.Base.cs:494`）；门只在 `Ghost==true` 下评估 |
| `DeathTick` | `Die`/`KickException` 置 tick（`:325`、`:922`）；门只在 `Death==true` 下评估 |
| `ReAliveTick` / `ZilkinDieTick` | `ZilKinZombi.Die` 成对置值；门要求 `Death && ZilKillCount>=0` |
| `LastHiterTick` / `ExpHitterTick` | `SetLastHiter` 与指针同置（`BaseObject.cs:1756-1766`）；门要求指针非空 |
| `_attackTick` | `CentipedeKingMonster` 构造器 :17 |
| `explosionMakeTime` | `ExplosionSpider` 构造器 :16 |
| `MasterRoyaltyTick` | 入盟/克隆时写成 `now + royalty`（`BaseObject.cs:1195` / `src/M2Server/Monster/MonsterObject.cs:110`）；0 分支已由 #2 处理 |
| `MasterTick` | 仅入魔时写（`src/M2Server/Magic/MagicManager.cs:763`）；守卫 + 差值已由 #3 处理 |

### 3.4 非时间戳 / 域外

- `HealthTick` / `SpellTick`（`BaseObject.Base.cs:53-80`）是**计数器**（累加后到阈值清零），不是 tick 差值门；
  `WalkCount` / `ProcessRunCount` 同理。
- `M2Share.SpiritMutinyTick > now`（`src/M2Server/Monster/MonsterObject.cs:376`）是 GM 命令写入的**未来截止时刻**，与 now 同一时钟，
  负数域比较自洽；不改。
- 单元格 `CellObject.AddTime`（`src/M2Server/Monster/Monsters/GuardUnit.cs:155`、`BaseObject.ViewRange.cs:95/194/207`、
  `src/M2Server/Maps/Envirnoment.cs:870` 等）在所有插入路径都以当前 tick 写入（`src/M2Server/Maps/Envirnoment.cs:153/186/210/241/277/420/794/840`），
  不存在 0 初值 ⇒ 差值门 wrap 安全；不改。
- `BaseObject.Base.cs:622` 的 `WalkTick = WalkTick + 800 + Random(1000)` 是修正而非门；不变。
- `sendMessage` 是 grep 误报（局部 `SendMessage` 结构体）。

### 3.5 覆盖统计

在范围内以正则穷举 `GetTickCount() - <field>` 与 `GetTickCount() <op> <field>` 两类门：
**101 行 / 32 个字段**（不含赋值与注释）。逐字段处置：8 个修复（§2）；5 个 AnimalObject 构造期播种；
7 个 BaseObject 构造期播种；9 个标志/指针蕴含；2 个计数器；1 个域外 deadline（SpiritMutinyTick）。
`HealthTick/SpellTick` 的 `>=` 是计数器阈值，不计门。

## 4. 牙（TestProject1/MonsterTickGateTest.cs）

每条谓词两牙：正 tick 与站点原表达式逐字等价（含严格边界）；负钟经 `HUtil32._tickOverride` 注入
本机实测值 `-1_143_801_328`，断言「0 / 已置负值不再恒假/恒真」，并给出原表达式负钟恒假（或恒真）的
对照断言。另附构造期牙：负钟下 `new ArcherGuard()` / `new MonsterObject()` 后 AI tick 字段非 0，
再推进 3s 断言 `ElapsedBeyond(now, AttackTick, NextHitTime)` 与 Walk 门可过——防止「守卫初值 0」误判复发。

运行：`dotnet test TestProject1/GameSrvTest.csproj --filter FullyQualifiedName~MonsterTickGateTest`。
> **变异与复跑顺序（P3，2026-12-14）**：变异体把谓词体换回原表达式后，必须**先 `dotnet build`**
> 再 `dotnet test --no-build`；`--no-build` 会直接读旧/变异 dll，把「未重建」伪装成通过或假红
> （bd 复核实测过该坑）。BOM 修复后重跑的变异日志为 `E:/UserFleet/evidence-d24-20261214/mutation2-*.log`；
> 修前的 `mutation-*.log` 仅存档、不作证据。


## 5. 归因订正（重要）：archer POS 红 ≠ 怪物侧 tick 自锁

`E:/UserFleet/evidence-archer-guard-window-20261213/POS-RED-ANALYSIS.md` §2 的「根因 A：ArcherGuard 的
WalkTick/AttackTick 默认 0」**不成立**：

- `ArcherGuard : GuardUnit`（`src/M2Server/Monster/Monsters/ArcherGuard.cs:10`）、`GuardUnit : NormNpc`（`src/M2Server/Monster/Monsters/GuardUnit.cs:14`）、
  `NormNpc : AnimalObject`（`src/M2Server/Npc/NormNpc.cs:18`）⇒ 构造链必经 `AnimalObject()` 构造器；
- `AnimalObject.cs:76-77` 在构造期写 `AttackTick/WalkTick = GetTickCount() - Random(3000)`；
- 本节 §4 的构造期牙在负钟 seam 下实测两者非 0，3s 后两门均可过。

POS 红的**充分原因**是同一文档 §3 的根因 B：靶怪「卧龙守将1」`Race=150`，oracle `CreateMonster`
的 switch 无 `case 150` 也无 default ⇒ 返回 null ⇒ 靶从未刷出（两侧皆然），守卫自然 0 抽靶、0 `SM_FLYAXE`。
该结论与观测（`AttackTarger` 站点 0 条、无 ident 22）完全吻合。

因此：**D-24 修的是真实存在的怪物侧 0 初值门，但不会让 archer POS 变绿**；POS 夹具需把靶怪换成
oracle 有类的 race（候选见 POS-RED-ANALYSIS §3：冰宫骑士 81 / 火龙神0 107 / 暗之魔龙教主 101 /
冰眼巨魔3 134），属窗包/判据变更，由总监裁定。

## 6. 边界

- 不改 `MonsterObject`/`AnimalObject` 构造期播种（正常 uptime 行为不变）；
- 不改守卫/怪物 AI 的其它门形（只把 0 可达的 8 处换成哨兵谓词）；
- 不动 Rust 侧（Rust 对应实现由 D-23 已修；怪物 AI 的 Rust 对应门不在本卡——如后续对拍证明需要，
  另卡按同语义补）。
