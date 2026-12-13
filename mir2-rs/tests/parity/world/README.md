# M2 世界/AOI 对拍（同地图同实体 → 位置与可见集逐项相同）

对应设计文档 §6 M2 判据②与 §4.2（世界模拟单线程串行）。夹具与金标准生成器在
`tests/parity/csharp/WorldGolden/`，场景在 `world/scenarios/`，金标准在 `world/golden/`。

## 一条命令

```bash
# 1) C# oracle 产出金标准（函数体逐字拷贝；路径自解析，不依赖 cwd）
dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -c Release -- basic

# 2) Rust 侧对拍（位置 + 可见集，逐行）
cargo test -p mir2-parity-tests --test world_aoi_parity
```

## 顺序契约（两侧必须一致，写死在各自实现里）

1. 实体按场景数组顺序插入 ⇒ **槽位顺序 = AOI 处理顺序**；
2. 每个实体插入时入队一条 `Enter`；
3. 每 tick：`clock += 200` → 追加本 tick 的命令（按场景顺序）→ FIFO 处理队列 → 按插入顺序做 AOI；
4. `Walk`：界内 → 目标格阻挡者（`!Ghost && !Death && !FixedHideMode && !ObMode`）→ `MoveToMovingObject` → 更新坐标；
5. `Leave`：从格子摘除 + 从仓库/ActorMgr 移除；
6. **虚拟时钟**：两侧都不读墙钟（C# 侧把 `HUtil32.GetTickCount()` 桩成由驱动推进的时钟）。

场景 `basic.json` 刻意覆盖：视野边界（dx=5 可见 / dx=6 不可见）、扫描序（X 外/Y 内）、
过滤器（Ghost/Invisible/FixedHideMode/ObMode 各自被排除）、主人规则（master 距离 ≤3 才可见）、
死亡路径（`SearchViewRangeDeath`）、阻挡反直觉项（Ghost/ObMode/FixedHideMode **不阻挡**，
Invisible **阻挡**）、离开世界。

## 与 C# 对齐时确认/踩到的两件事

1. **C# 的 AOI 不排除观察者自己**：`BaseObject.ViewRange.cs:108-116` 的过滤器没有
   `baseObject == this` 判断，自己格里的自己对象会被 `UpdateVisibleGay` 加进 `VisibleActors`
   （金标准第 1 tick 的 `ent 1 30 30 vis 1:2 …` 就是自证）。**照抄不修**（行为等价优先），
   由金标准钉住。
2. **桩的错误会伪装成"两侧不一致"**：第一次对拍差异是 `11:2` 只出现在 Rust 侧——
   根因是我在 C# 桩里**漏了给 `Master` 字段赋值**（Rust 侧主人规则其实是对的）。
   教训：对拍红了先查夹具自身（这次是夹具漏字段），别直接改被测实现。


## 玩家 `ViewRange=12`（25×25 窗口）——`aoi_viewrange12.json`（卡 `openmir2-client-e2e-enter-gaps`）

判据② 的几何：oracle 玩家构造器把 `ViewRange` 置 **12**（`src/M2Server/Player/PlayObject.cs:904`），
而 `BaseObject` 缺省是 5（`BaseObject.cs:383`）。生产宿主 `bins/game-svr/src/main.rs::new_player_entity`
必须同时置 `want_ref_msg=true`（`PlayObject.cs:889`）与 `view_range=12`，否则 Chebyshev **6..12** 的怪
不进 `visible_actors`（客户端同屏少怪）。

`aoi_viewrange12.json` 把该窗口的**环形边界**用 C# 金标准钉死（玩家 `(32,32) vr=12`；怪在
Chebyshev 1/7/12/13 的轴向/对角/-Y/混合符号位置；第二个玩家距 13；`tick=2` 走一格）：

```bash
dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -- aoi_viewrange12.json
cargo test -p mir2-parity-tests --test world_aoi_parity   # 含金标准自检 + vr=5 红检
```

覆盖：Chebyshev **12 可见 / 13 不可见**、扫描序（X 外升/Y 内升）、self 入集（D-8）、观察者过滤器
（怪只见玩家、不见怪）、以及走一格后新进窗口对象发 `Show` 的增量语义。

## M2 下半程（最小切片）：会话进世界 + 掉落系统

范围（刻意收窄，见 `M2骨架报告.md`）：**会话进世界**（进图/切图/掉线/小退/再进）+ **一个系统（掉落）**；
战斗结算（`_Attack` 的 RNG 面）不在本切片的 golden 里——击杀由脚本化 `kill` 触发，
因此随机流只由"掉落预算"消耗，先把逐行一致钉死。

```bash
# 金标准（两个场景）
dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -c Release -- basic
dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -c Release -- session
# Rust 对拍
cargo test -p mir2-parity-tests --test world_aoi_parity --test world_session_parity
```

场景 `session.json` 覆盖：进图 → 移动（含被怪物挡住的一步）→ 怪物生成（掉落预算在此消耗 RNG）
→ 脚本化击杀（掉落落地 + 金币）→ 切图 → 小退 → 再进（新 `ActorId`）。

**统一输出格式**（两个场景一致，两侧逐行比对）：

```
tick <t> clock <ms>
ent <id> <map> <x> <y> <hp> <level> <exp> vis <目标id>:<flag> ...
atk <攻击方> <目标> <攻击力> <结算后目标HP>            # 仅 extended 场景（战斗切片）
death <id> <落地件数> <金币> <经验归属者|-1> <获得经验> # 仅 extended 场景
floor <map> <x> <y> <obj_id>                          # 仅 extended 场景
```

对齐过程中修掉的一处真差异：**切图后"再进"必须用会话当前地图**——Rust 测试驱动最初用会话
初始地图（map 0），而 C# 把当前地图记在会话上（切图时更新）⇒ 首个差异就是 `ent 3 0 …` vs `ent 3 1 …`。
两侧驱动统一为"会话当前地图"后逐行一致（`session.txt`）。

## M2 下半程（第二批）：战斗结算 `_Attack` 入 golden（`combat.json`）

上一批把 RNG 面收在"掉落预算"一个系统上；本批把**战斗结算**（`_Attack` 的攻击力 / 命中 /
护甲三条 RNG）也钉进 golden，并把死亡后的**经验归属**纳入对拍。

```bash
# 金标准
dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -c Release -- combat
dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -c Release -- combat_exp_nofix
dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -c Release -- combat_exp_hitter_ghost
# Rust 对拍（含 2 条红检 + 1 条覆盖判据 + 1 条语义判据）
cargo test -p mir2-parity-tests --test world_combat_parity
```

`combat_exp_nofix.json` 是**判据专用场景**（4 tick，只为钉住第 3 条口径）：
`high_level_kill_mon_fix_exp=false` 且玩家 25 级打 1 级怪 ⇒ `CalcGetExp` 的入参若是"自己等级"
得 **500**（不衰减），若误传怪物等级得 **33**（衰减）——两者可分辨，故该行回退必被 `world_combat_parity`
的第 2 条测试抓到（审查 reviewer-3 的 M4a 变异实测：33 vs 500 判红）。
注：同一变异在 `combat.json`（fix=true、玩家 10 级 < 怪 1+10）下**测不出来**——那是本批补判据的原因。

`combat_exp_hitter_ghost.json` 是**第 4 条口径（命中者 ghost 化后不再认领经验）的判据场景**
（5 tick）：hero(1) 先命中僵尸（`ExpHitter=hero`），**同一 tick 内** hero 变 ghost 且 mate(4) 打死它
⇒ 两侧夹具都在"命令之后、死亡结算之前"跑同一个清理步 ⇒ `death 2 0 0 -1 0`（无人认领）。
把清理步去掉或挪到结算之后，`ghosted_hitter_loses_exp_credit_in_same_tick` 必红。

场景覆盖：攻击力 RNG（`dc=0x1E14` ⇒ 20..30）；命中骰（`RandomByte(目标 SpeedPoint)`，**真的会闪避**）；
护甲 RNG 的两条分支（`ac=0` 一次取数 / `ac=0x0A05` 两次取数）；**目标 `HitPoint == 0` 时整段跳过命中骰**
（`BaseObject.Attack.cs:39`）⇒ 该场景是"RNG 消费次数"的判别器；击杀 → 掉落落地 + 经验；
攻击自己（`IsProperTarget` 假）；攻击已死目标（不再结算，但**仍**登记命中者）。

`attack` 的顺序契约（两侧写死）：`GetBaseAttackPoewr()` → `_Attack(nPower, target)` →
若 `target.Race > ActorRace.Play` 则 `target.SetLastHiter(攻击方)`。

### 本批改掉的 3 处 oracle 口径（含 1 处夹具自造的假行为）

1. **`_Attack` 里没有 `LastHiter` 赋值**（`BaseObject.Attack.cs:30-66` 原文如此）。命中者的登记走
   `SendMsg(targetObject, RM_STRUCK, …)`（同文件 `:61-64`，条件是 `targetObject.Race > ActorRace.Play`），
   由目标下一次 `Run()` 里 `AnimalObject.Operate`（`AnimalObject.cs:118-124`）调 `SetLastHiter`。
   ⇒ 夹具旧版在 `_Attack` 末尾自造了 `targetObject.LastHiter = this;`（**假行为**，已删）；Rust 侧旧版
   在 `attack()` 内部写 `last_hiter`（同错，已删），改为结算后按上述条件登记。
2. **经验归属是 `ExpHitter`，不是 `LastHiter`**（`BaseObject.cs:2429 KillFunc`）。而 `SetLastHiter`
   （`BaseObject.cs:1753`）里 `ExpHitter` **只在为空时**认领 ⇒ 归属者是"**第一个**命中者"，
   粘住到 6 秒过期或该命中者死亡。场景 `combat.json` 造了反例：zombie(3) 先被 hero(1) 命中、
   最后由 mate(4) 补掉 ⇒ 归属者必须是 1（`exp_goes_to_first_hitter_not_last` 断言）。
3. **`CalcGetExp` 的入参是自己等级**：`KillTargetTrigger`（`PlayObject.cs:1643`）写的是
   `CalcGetExp(WAbil.Level, fightExp)`，而 `CalcGetExp`（`BaseObject.cs:712`）内部又拿 `WAbil.Level`
   跟这个入参比 ⇒ `L < L + 10` 恒真 ⇒ **击杀经验不按等级差衰减**（哪怕 `HighLevelKillMonFixExp=false`）。
   Rust 旧版把怪物等级当入参（会在 fix=false 时衰减），已改为照抄调用口径；本条由
   `combat_exp_nofix.json` 覆写 `high_level_kill_mon_fix_exp=false` + 25 级打 1 级怪来**钉住**
   （正确 500 / 误传怪物等级 33，见上）。
4. **`StruckDamage` 的倍率取目标存的 `LastHiter`，不是本次攻击者**（`BaseObject.Base.cs:833-851`）：
   因为命中者登记要等目标下一轮 `Run()` 处理 `RM_STRUCK` ⇒ 本次攻击看到的是**上一次**命中者
   （`combat::LastHitter` + `world::World::attack_once` 里的取值）。默认倍率 10 时数值不可分辨，
   只有非默认 `WarrMon/WizardMon/TaosMon/MonHum` 或同 tick 混职业才可见，故 golden 测不到，
   但口径按 oracle 照抄。
5. **不死系加成不加 `> 0` 守卫**：oracle 是 `nDamage += target.AddAbil.UndeadPower` 无条件相加
   （`BaseObject.Base.cs:802-808`）；`UndeadPower` 为负时也要加。
6. **玩家攻方走 `PlayObject.GetAttackPower` override（B-1，M3②③ 交叉修正，owner `cc42a959` 批准）**：
   `_Attack` 的攻击力走**虚函数** `GetAttackPower`（`BaseObject.Attack.cs:25`）；`PlayObject` 覆盖它
   （`PlayObject.cs:2909`）：`Luck <= 0` 时在 `Random(power+1)` 之外**多抽一次 `Random(10)`**
   （命中时 `result` 直接取 `nBasePower`），再乘 `PowerRate`/`BoPowerItem`；怪物无覆盖 ⇒ 走基版
   （`BaseObject.Base.cs:886`，只抽 1 次）。旧 `WorldGolden` 桩把玩家也当基版 ⇒ 与真 oracle 从第一次
   命中起取数分岔。已按 oracle 更正桩（**只改「玩家攻方攻击力」这一路**）并重基准；连带变化：
   `combat_exp_hitter_ghost.txt` 的 `atk 4 2 25 0` → `atk 4 2 21 0`（这是玩家攻方数值，属同路变化），
   `combat.txt` 的 atk/ent 行随种子流整体重基准。
   **同时为保住「golden 含真闪避」这条覆盖**：B-1 重基准后的种子流下，`combat.json` 的幽灵(6)
   原 `speed_point=40` 已不再产生闪避 ⇒ 把该值调到 `51`（**只改夹具输入**；闪避判定结果变化会同路
   改变后续护甲取数分支，golden 由 oracle 桩重新产出、两侧逐行一致）。其余怪物/会话的 `speed_point`
   不动。对应红检仍为 `redcheck_speed_point_change_must_alter_attacks`（把速度归零 ⇒ `atk` 行必变）。

### 本切片**不做**（明确边界，不是"漏做"）

- **技能**（`MagicManager`）与 `GetAttackPowerHit`/`SkillAttackDamage` 的武器特攻面：不在 `_Attack` 子集内。
- **宝宝击杀**：`KillFunc` 里 `ExpHitter.Master != null` 那一支（经验发给主人）未实现。
- **升级曲线**：场景把 `max_exp` 调大，保证本批不触发升级；`need_exps` 表要与现网 `Exps.conf`
  对齐才有意义，留待升级专用场景（避免在这里抄一张会漂移的表）。
- **`LastHiter`/`ExpHitter` 的墙钟过期**（30s / 6s）**不做**（本骨架不读墙钟）。
  `Death || Ghost` 那一半**已按 oracle 的结构实现**：两侧夹具都在每 tick 的"命令之后、死亡结算之前"
  跑同一个清理步（`world.rs::expire_hitters()` ↔ 夹具里的同名循环，对应 `BaseObject.Base.cs:119-132`
  在命中者自己 `Run()` 里的清理）。已覆盖：**ghost 化 + 同 tick 击杀 ⇒ 无人认领**
  （`combat_exp_hitter_ghost.json`）。**仍无 golden 的两条时序**（登记为缺口，不静默跳过）：
  ① 过期后由**下一个**命中者接手认领（`SetLastHiter` 在 `ExpHitter` 为空时认领）；
  ② 命中者**死亡**（非 ghost）时的同两分支——夹具支持 `ghost` 命令但还没有 `kill <actor>` 造死亡命中者的场景。
- **不死系加成**（`LifeAttrib == LA_UNDEAD` 时加攻击方 `UndeadPower`）：场景尚未注入该字段。

## M2 ④ tick P99 门禁（`tick_bench`）

```bash
# 绝对门禁（历史行为）：任一档 P99 > 100ms ⇒ RED / exit 1
cargo run -p mir2-world --release --bin tick_bench -- 500 2000 1000 2000 2000 1000
# 相对门禁（推荐给合并门禁）：只判相对量，绝对 P99 降级为报告值
cargo run -p mir2-world --release --bin tick_bench -- \
  --baseline tests/parity/world/p99-baseline-tickbench.txt 500 2000 1000 2000 2000 1000
```

场景/百分位/基线口径写死在 `crates/world/src/bin/tick_bench.rs` 头注释与 `P99复测报告.md` §2/§5
（200×200 地图、实体间隔 2 格、每 tick 1/4 实体走一步、种子 42；改一处基线即不可比）。

- `--baseline` 模式只判**相对量**：每档 3 轮**跨档交错**、取 P50/P99 中位数，`P50 > +10%`
  或 `P99 中位数 > +30%` ⇒ `RED` / `exit 1`；
- **绝对 P99 只在空载窗口有意义**（它是 M5 的验收目标，不是并行环境下的每次合并门禁）
  ⇒ `--baseline` 模式只把绝对 P99 打印为报告值；
- **高负载 ⇒ `SKIP-UNDER-LOAD` 且 `exit 0`**（CPU ≥ 40% 或 `rustc`/`cargo`/`cargo-clippy`/`msbuild` ≥ 4 个）；
  但数量级劣化（P50 > +150% **且** P99 中位数 > +400%，**两侧同时越线**）仍判 `RED`——单侧越线
  （如 P99 +632% 而 P50 +65%）按负载噪声 SKIP；不把负载导致的 RED 当作者的锅，也不让门禁失去牙齿；
- 缺档 ⇒ `SKIP`（不静默当通过）；读基线文件失败 ⇒ `RED`。

阳性/阴性对照与逐条口径见 `P99复测报告.md` §5（含为什么不是"同进程 A/B"的结构性理由）。

## D3 成本基线（`drop_bench`）

```bash
cargo run -p mir2-world-bevy --release --bin drop_bench                 # 三条路径 + 输出一致性自检
cargo run -p mir2-world-bevy --release --bin drop_bench -- --redcheck    # 追加"每只怪建一次 world"红检路径
```

口径写死在 `crates/world-bevy/src/bin/drop_bench.rs` 头注释（32 只怪/次、2000 次、预热 100 次、
种子 42、`MonRandomAddValue 40`；改一处基线即不可比）。现行基线 = `d3-drop-bench-rebuild.txt`
（历史 `d3-drop-bench.txt` 的生成器从未入库，仅作对照），对账与"派生结论更正"见 `D3成本复现报告.md`。
注意口径：掉落预算在**怪物生成时**一次性预算，**不是每 tick** 一次。

## S1 迁移（实体存储 + tick 骨架 → bevy_ecs）

卡片 `openmir2-world-bevy-migration` 的 S1：`crates/world` 的 `EntityStore` 改为 **bevy_ecs
内核（`crates/world-bevy/src/ecs.rs`）的薄适配层**，tick 的时钟推进/线程断言由单线程
`TickRunner`（`Schedule` + `SingleThreadedExecutor`）承担；依赖方向为 `mir2-world` →
`mir2-world-bevy`。三份 golden 对拍 **diff = 0**；**P99 已劣化并登记**（根因：bevy
`World::get` 的 entity→location→row 间接层落在 AOI 热路径；绝对值 P99 ≤ 5ms，M5 ≤100ms 仍 GREEN）。
细节、阳性对照与裁决项见 `S1迁移报告.md`。

## 同格推挤（dup 段）——`same_cell_push.json`（卡 `openmir2-window-samecell-fixture`）

S4d-3/P3 的「同格推挤」原先只有 Rust 单测的录制向量（3 名玩家同格 `(5,5)`），**双栈对拍**是 W-A
窗口的覆盖缺口（既有 golden 里唯一的同格是 `basic` 的「活人走进 ghost 格」，不是两名活玩家）。
本场景补上直接判据：

- 夹具：3 名活玩家同格 `(32,32)`，84 tick，无命令（推挤由 dup 段产生，不靠 walk）。
- oracle 段：`PlayObject.Message.cs:263-283`（3s 检查门 → `GetXYObjCount` → `BoDuplication`/
  `DupStartTick` → 推挤门 `(count>=3 && elapsed>3000 || count==2 && elapsed>10000) && elapsed<20000`
  → `CharPushed(RandomByte(8),1)`）。C# 侧在 `WorldGolden` 的「死亡结算后、AOI 前」插入同一段，
  与 Rust `TickStage::SimDup` 同序；`GetStartPoint()` 只写 Home 坐标、零取数，两侧都不建模（已登记）。
- 期望（两侧同 seed 42）：tick 16 首次过 3s 门只置位；tick 32 一号 `RandomByte(8)=5`（DownLeft）
  ⇒ 推到 `(31,33)`；tick 80 二号 `=1`（UpRight）⇒ 推到 `(33,31)`；三号不动。
- 生成与判据：

```bash
dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -- same_cell_push.json
cargo test -p mir2-parity-tests --test world_aoi_parity   # 含金标准自检 + 「摆开必不动」红检
```

真机探针（run_batch 场景）仍属窗口项待排，不在本卡。

## B6 离线批：K7 攻击判定 + K8 进离图细目（卡 B6 / openmir2-48，2026-12-12）

W-A 判读遗留的四个离线-金标项 + 一个进离图场景，全部用既有 `WorldGolden` 驱动、零生产代码改动：

| 场景 | 覆盖 | 判据要点 |
| --- | --- | --- |
| `combat_hit.json` | K7-① 同屏怪物 + 伤害 | 目标 HitPoint=0 ⇒ 命中骰整段跳过；AC=MakeWord(1,1) ⇒ 随机护甲恒 1；DC=MakeWord(20,20) ⇒ 攻击力恒 20 ⇒ 每击伤害恒 19（100→81→62→43）；同屏目标出现在 `vis` |
| `combat_strike.json` | K7-② 必中 + 必伤害（配装口径） | HitPoint=1/SPEED=1 ⇒ 命中骰必过（`RandomByte(1)=0`）；DC=MakeWord(30,30) 对 AC=MakeWord(10,14)（护甲 ∈ [10,23]）⇒ 每击伤害 ∈ [7,20] 恒 > 0 |
| `armor_boundary.json` | K7-④ 随机护甲边界 | 四支：AC=0（`nRnd=0` 单抽，伤害=攻击力）、AC=MakeWord(1,1)（单值）、AC=MakeWord(10,14)（Hi≠Lo 两抽，30 攻击力伤害 ∈ [7,20]）、AC=MakeWord(20,20)（护甲 ≥ 攻击力 ⇒ 伤害恒 0、HP 不变） |
| `enter_leave.json` | K8-① 进离图细目 | enter → switch → leave → reenter → switch 回 → leave：逐 tick 断言实体是否在场、在哪张图 |
| `rush.json` | K8-③ 冲刺 | `rush` 命令逐格前进（`RM_RUSH`）；被怪挡住不记事件并重试；对角逐格 `(x+1,y+1)`；地图边界正前原地失败 ⇒ 零事件（`RushKung` 需非法格，合成图不可达，由 Rust 单元/变异用例覆盖） |

生成与判据（seed 42，两侧同源）：

```bash
dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -- combat_hit.json
dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -- combat_strike.json
dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -- armor_boundary.json
dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -- enter_leave.json
dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -- rush.json
cargo test -p mir2-parity-tests --test world_combat_parity
cargo test -p mir2-parity-tests --test world_session_parity
```

口径与边界（登记 ≠ 覆盖）：

- 这些是 **World 层**夹具（`crates/world-bevy` 的 `World`），不是探针栈场景；W-A2 窗口的 `combat_hit`/
  `combat_strike` **探针**仍未解 BLOCKED（缺同屏/配装的真库夹具），真机判定仍须窗口复采。
- K7-③「毒/次级攻击分支」不在本批：次级攻击（`SkillAttackDamage`）在 Rust 侧尚未实现
  （设计件 `docs/issues/openmir2-attack-batch-c-design.md`，J 系列牙待建）；毒门（攻击麻痹毒）
  需 `buff_enabled` + `attack_poison` 运行态，走 `World::set_attack_poison` 的单元级夹具，见 K7-③ 交付。
- K8-②「推挤」由既有 `same_cell_push.json`（卡 `openmir2-window-samecell-fixture`）覆盖，不重复建场景。
- K8-③「冲刺」：`rush` 命令已进两侧驱动（`common/mod.rs` 的 `Command::Rush`；`WorldGolden`
  的 `RushNow` 镜像 `DoMotaebo` 无正前目标支），`rush.json` 钉住逐格/被挡/对角/边界四支；
  `RushKung` 与有正前目标支（推挤+伤害）不在本夹具（前者合成图不可达、后者属 P5-A1 推挤面）。

## P7 收尾批：Push + Butch/ButchEffect 双栈 golden（卡 `openmir2-p7-push-butch-golden`，2026-12-13）

Command 覆盖 10/10 的最后三条（Push、Butch、ButchEffect），仍是既有 `WorldGolden` 驱动、
**零生产代码改动**（`crates/world-bevy/src/**` 与 `src/` 不碰）：

| 场景 | 命令 | 覆盖 | 判据要点 |
| --- | --- | --- | --- |
| `push.json` | `push` | `BaseObject.CharPushed`（`BaseObject.cs:854-901`）逐格事件 | 每成功一格一条 `push <actor> <back_dir> <x> <y>`（`back_dir = GetBackDir(nDir)`，非推进方向）；被静态实体挡住即停；地图边界夹边后正前 = 自身格 ⇒ `CanWalk=false` ⇒ 停；`count=0` 零事件；`result==0` 时 `Dir` 复原 |
| `butch_effect.json` | `butch` / `butcheffect` | `PlayObject.ClientGetButchItem`（`Operate.cs:702-750`）的世界侧两段 | `butch <actor> <dir> <x> <y>`（`RM_BUTCH`，零抽数）；`butcheffect` 效果体：2 格门 → `IsValidObject`（格内 ObjList 含目标）→ `Death && !Skeleton && Animal` 门 → **恰 2 抽** `Random(16)+5` / `Random(201)+100` → `body_leathery`/`meat_quality` unchecked 回绕减法 → 骨架支 race ∈ [50,80) → `animal <id> <body> <meat> <skel>` 行 |

生成与判据（seed 42，两侧同源）：

```bash
dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -c Release -- push
dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -c Release -- butch_effect
cargo test -p mir2-parity-tests --test world_session_parity   # push_cells_blocked_and_boundary_match_csharp
cargo test -p mir2-parity-tests --test world_butch_parity     # butch_and_butch_effect_match_csharp
```

**oracle 类型事实（校准依据，勿按 int 想当然）**：`BaseObject.BodyLeathery` 是 **byte**、
`AnimalObject.MeatQuality` 是 **ushort**；效果体的 `-=` 是 **unchecked 回绕**，
`if (x <= 0) x = 0` 只命中 **恰好减到 0**。因此骨架/夹 0 两臂需要把尸体初值**校准为对应抽值**
（`butch_effect.json` 的 12 号 `body_leathery`、14 号 `meat_quality` 是 seed 42 下的校准值，
改动场景里任何前序抽数都必须重校）。

**门负例零抽数**：`Animal=false`（race 80 的 `MonsterObject` 缺省）、已 `Skeleton`、距离>2、
坐标格不含目标 —— 四条任一条误抽都会平移后续 A 臂/骨架臂取值，`animal` 行随之红。

**Dir 复原可观测**：骨架臂前对 12 号尸体执行一次 `push dir=2 count=1`（正前格 = 存活玩家 ⇒
零事件 + `result==0` 支），随后 `skeleton` 行以尸体 `Dir` 输出 ⇒ `CharPushed` 末尾的
`Dir = olddir` 复原若被删，`skeleton 12 <dir>` 即变（seed 42 下 0→6），golden 必红。

**既有 golden 不变**：`push` 输出行按「场景含 `push` 命令」开闸（`rec.pushes` 另含 dup 推挤段）；
`butch`/`skeleton`/`animal` 行只由本场景的命令/实体开关产生，其余 7 份既有 golden 逐字节不变。

**边界（登记 ≠ 覆盖）**：这些是 World 层夹具；p7 的 R 级真机探针帧（`SM_BACKSTEP(9)`/`SM_BUTCH(637)`/
`SM_SKELETON(33)` 的收件人与编码）仍属 W-A2 窗口项，不在本批。`TakeBagItems`/`ApplyMeatQuality`
两侧均未建模（登记 T-206）。
