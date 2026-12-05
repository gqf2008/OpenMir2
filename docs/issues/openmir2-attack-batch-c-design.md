# 攻击批 C 设计件：`SkillAttackDamage` 次级攻击 + 模式 5 / 8 的 MP 门

> **卡**：`openmir2-attack-batch-c-design`（作者 `openmir2-d9`，总监 `opc-fb` 派工 2026-12-05 20:10 前后）
> **性质**：**设计件，只读分析；没有写产品代码、没有改测试、没有跑任何构建**（总监门窗口内）。
> **基线**：从 `card/attack-battle-state` `f6301b84fbdc46451922428eab561060a9148eb5` 切出（设计叠在段 3+4 之上）。
> **来源**：`openmir2-attack-yedo-batch-b.md` §0「不做」的 C 项——「`SkillAttackDamage` 次级攻击 / 模式 4 / 5 / 8 / 12 的 MP 门与邻居扫描，
> 等 IsProperTarget / 安全区口径裁定，另卡」。
> **口径**：没读码的不下结论；推断一律标「推断」；判「已有」必须看到生产写点（§3.3 给证据）。
> 本文的行号全部由作者重新定位并逐条核过（§1.2）；白名单新号不在本文手写，实现片走 `next_t.py` 预约。

## 0. 一句话

oracle 在 `AttackDir` 里、`GetAttackPowerHit` 之后、主击 `_Attack` 之前调一次 `SkillAttackDamage`：
刺杀（模式 4）打前方第 2 格，半月（模式 5）打 `Dir+{7,1,2}` 三格，逐日（模式 8）打 `Dir+{7,1,2,3,4,5,6}` 七格，
每格一次「不减防御」的次级伤害；模式 5 / 8 在此之前还有一道 MP 门（蓝 ≤ 0 就降成普通攻击）。
**Rust 侧这整段不存在**：不扣蓝、不降模式、没有次级伤害。本仓已有的可复用面比预想多（邻居定位、格子取对象、
`IsProperTarget` 链、受击延时消息都有逐行移植），**需要总监裁定的共 7 条**（§4.2），其中最重的是安全区口径。

## 1. 读码范围与方法

### 1.1 读了什么

| 面 | 文件 / 符号 | 读法 |
| --- | --- | --- |
| oracle 攻击入口 | `AttackDir` `src/M2Server/Player/PlayObject.Attack.cs:24`（到 `:78`）、`ClientHitXY` `src/M2Server/Player/PlayObject.Attack.cs:823`（到 `:968`） | 逐行 |
| oracle 次级攻击 | `SkillAttackDamage` `src/M2Server/Player/PlayObject.Attack.cs:140`（到 `:198`）；`SwordLongAttack` `src/M2Server/Actor/BaseObject.Attack.cs:93`、`SwordWideAttack` `src/M2Server/Actor/BaseObject.Attack.cs:119`、`CrsWideAttack` `src/M2Server/Actor/BaseObject.Attack.cs:146`、`AttackDirect` `src/M2Server/Actor/BaseObject.Attack.cs:68`、`_Attack` `src/M2Server/Actor/BaseObject.Attack.cs:30` | 逐行 |
| oracle 邻居与筛选 | `GetNextPosition` `src/M2Server/Maps/Envirnoment.cs:1097`、`GetMovingObject` `src/M2Server/Maps/Envirnoment.cs:1203`；`IsProperTarget` `src/M2Server/Player/PlayObject.cs:1924`、`IsAttackTarget` `src/M2Server/Player/PlayObject.Attack.cs:627`、`IsProtectTarget` `src/M2Server/Actor/BaseObject.Base.cs:360`、`IsAttackTarget` `src/M2Server/Actor/BaseObject.Base.cs:377`、`InSafeZone` `src/M2Server/Actor/BaseObject.cs:1777` | 逐行 |
| oracle MP 与帧 | `DamageSpell` `src/M2Server/Actor/BaseObject.cs:1383`、`HealthSpellChanged` `src/M2Server/Actor/BaseObject.cs:700`、`GetMagicSpell` `src/M2Server/Player/PlayObject.Attack.cs:19`、`SendStruckDelayMsg` `src/M2Server/Actor/BaseObject.Message.cs:211`、`RM_REFMESSAGE` `src/M2Server/Actor/BaseObject.Base.cs:699`、`Round` `src/OpenMir2/HUtil32.cs:137` | 逐行 |
| oracle 配置 | `WideAttack` `src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1330`、`SwordLongPowerRate` `src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1769`、`LimitSwordLong` `src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1768`、`SwordLongPowerRate` `src/Modules/SystemModule/Conf/ServerConf.cs:547`、`LimitSwordLong` `src/Modules/SystemModule/Conf/ServerConf.cs:546` | 逐行 |
| Rust 主击链 | `combat::attack_with_grouped_mode`、`combat::attack_dir_grouped_poison_ws_mode`、`World::attack_once_impl`、`World::attack_swing_with_mode`、`World::attack_swing_impl`、`handle_hit_cmd`、`sync_attack_battle_state`、`drain_skill_train_events`、`attackwire::hit_mode`、`attackwire::front_position` | 逐行 |
| Rust 筛选 / 邻居 | `combat::is_proper_target_grouped_direct`、`combat::is_proper_target_play_grouped`、`combat::is_protect_target`、`combat::is_attack_target_player_grouped`、`combat::is_attack_target_base`、`World::moving_object_at_impl`、`MapGrid::get_next_position` | 逐行 |
| Rust 其余 | `combat::struck_damage_apply`、`combat::apply_struck_damage_detail`、`warrskill::damage_spell_and_53`、`SkillTrainState`、`AttackSkillInput`、`HitModeEvent`、`StruckMsg` | 逐行或读到签名 |

### 1.2 锚怎么核的

oracle 行号全部用带行号的原文重新定位（`awk 'NR>=a && NR<=b'`），表里的「符号 + `path:line`」都满足「符号出现在该行 / 区间内」
（文档锚门 `tools/hygiene/docs_anchor_gate.py --prose` 的判据，见 §12 的门禁记录）。Rust 一律用符号锚，不写行号。

### 1.3 两处对派工原文的订正（事实）

1. **`_Attack` 里没有模式分支。** `_Attack` `src/M2Server/Actor/BaseObject.Attack.cs:30` 的签名是 `(int nPower, IActor targetObject)`，
   不看 `wHitMode`。模式 4 / 5 / 8 / 12 的分支只在 `SkillAttackDamage` `src/M2Server/Player/PlayObject.Attack.cs:140`。
2. **MP 门不作用于模式 4。** 门只挂在模式 5 / 8 / 12 上（§2.3）；刺杀不耗蓝。

## 2. oracle 事实

### 2.1 语句序（`AttackDir`，`src/M2Server/Player/PlayObject.Attack.cs:24-78`）

| 行 | 语句 | RNG | 备注 |
| --- | --- | --- | --- |
| `attackTarget` `src/M2Server/Player/PlayObject.Attack.cs:26` | `attackTarget = targetObject ?? GetPoseCreate()` | — | 取目标读的是**本帧之前的 `Dir`** |
| `:27-33` | 武器升级判定（门：`attackTarget != null`） | 无 | 本仓已接（`check_weapon_upgrade_status_impl`） |
| `DamageSpell` `src/M2Server/Player/PlayObject.Attack.cs:35-70` | **MP 门**（§2.3） | 无 | 可能改写 `wHitMode` |
| `GetAttackPowerHit` `src/M2Server/Player/PlayObject.Attack.cs:73` | `nPower = GetAttackPowerHit(wHitMode, GetBaseAttackPoewr(), attackTarget, ref canHit)` | 攻力抽 | 段 3+4 已接 |
| `SkillAttackDamage` `src/M2Server/Player/PlayObject.Attack.cs:74` | **次级攻击** | 每个可打邻居 1 抽 + 落血链 | 本设计件的主体 |
| `AttackDir` `src/M2Server/Player/PlayObject.Attack.cs:75` | 主击 `AttackDir(attackTarget, nPower, nDir)`（内部先 `Dir = nDir`） | 命中骰 + 减伤 + 落血链 | 本仓已接 |
| `SendAttackMsg` `src/M2Server/Player/PlayObject.Attack.cs:76` | 动作帧 `SendAttackMsg(GetHitMode(wHitMode), Dir, CurrX, CurrY)` | 无 | X1 口径（B-120） |
| `AttackSuccess` `src/M2Server/Player/PlayObject.Attack.cs:77` | `AttackSuccess(wHitMode, nPower, canHit, attackTarget)` | 条件抽 | 本仓已接（段 1 / 2） |

两个要点：

- **`SkillAttackDamage` 在主击之前**，且此时 `Dir` 还是旧值（`Dir = nDir` 发生在 `Dir` `src/M2Server/Actor/BaseObject.Attack.cs:12`，
  即 `:75` 进入之后）。所以邻居扫描的方向 = **取目标用的那个朝向**，不是本帧动作帧的朝向。
- `SkillAttackDamage` **不写** `PowerHit` / `FireHitSkill` / `TwinHitSkill`（函数体里唯一的赋值是 §2.12 那句死赋值）⇒ `:73` 与 `:76` 之间的
  语句序（段 3+4 的 X1 口径）不受 C 影响。

### 2.2 到不了 `:73` 的早退支（`ClientHitXY`，`src/M2Server/Player/PlayObject.Attack.cs:823-968`）

| 行 | 条件 | 后果 | Rust 现状（`handle_hit_cmd`） |
| --- | --- | --- | --- |
| `IsCanHit` `src/M2Server/Player/PlayObject.Attack.cs:832` | `!IsCanHit` | 返回 false，不进 `AttackDir` | 未见等价守卫（只读了 `handle_hit_cmd`） |
| `:836` | `Death \|\| StatusTimeArr[STONE] != 0` | 同上 | Death 已接；STONE 未接（既有登记） |
| `CheckActionStatus` `src/M2Server/Player/PlayObject.Attack.cs:844` 起 | 超速检测（`!CloseSpeedHackCheck` 且非延迟投递） | 拒绝或延时重投，不进 `AttackDir` | 未在 `handle_hit_cmd` 内 |
| `:883` | 报文坐标 != 当前坐标 | 不攻击 | 已接（`attackwire::at_self`） |
| `AttackDir` `src/M2Server/Player/PlayObject.Attack.cs:907-940` | 分派表：`CM_HIT`→0、`CM_HEAVYHIT`→1、`CM_BIGHIT`→2、`CM_POWERHIT`→3、`CM_LONGHIT`→4、`CM_WIDEHIT`→5、`CM_FIREHIT`→7、`CM_CRSHIT`→8、`CM_TWINHIT`→9、`CM_42HIT`→10 与 11 各一次 | — | `attackwire::hit_mode` 同表，但没有 `CM_42HIT`（返回 `None` ⇒ 命令被丢弃；范围外，§9.4） |
| `catch` `src/M2Server/Player/PlayObject.Attack.cs:962` | 整段在 `try` 里；异常只记日志，`result` 保持 `:885` 置的真 | 攻击做到哪算哪 | — |

**分派表里没有模式 12，也没有模式 6。** `AttackDir(…, wHitMode, …)` 的全部调用点就是上表这张分派表（`grep "AttackDir(" src/M2Server/Player/*.cs`
只有定义行与这 11 行调用），传入的字面量是 0–5、7–11。

### 2.3 MP 门（`src/M2Server/Player/PlayObject.Attack.cs:35-70`）

三支同形，条件都是「`case <模式> when (MagicArr[<技能>] != null)`」：

| 模式 | 技能 | 技能号（`MagicConst`） | 蓝够（`WAbil.MP > 0`） | 蓝不够 |
| --- | --- | --- | --- | --- |
| 5 | 半月弯刀 | `SKILL_BANWOL` `src/Modules/SystemModule/Const/MagicConst.cs:104` = 25 | `DamageSpell(DefSpell + GetMagicSpell(userMagic))` + `HealthSpellChanged()` | `wHitMode = Messages.RM_HIT` |
| 8 | 逐日剑法 | `SKILL_CROSSMOON` `src/Modules/SystemModule/Const/MagicConst.cs:159` = 34 | 同上 | 同上 |
| 12 | 红半月 | `SKILL_REDBANWOL` `src/Modules/SystemModule/Const/MagicConst.cs:197` = 56 | 同上 | 同上（**不可达**，§2.11） |

- 蓝够的那一支在 `SKILL_BANWOL` `src/M2Server/Player/PlayObject.Attack.cs:37` 起三行；降级的那一行是 `RM_HIT` `src/M2Server/Player/PlayObject.Attack.cs:45`。
- `GetMagicSpell` `src/M2Server/Player/PlayObject.Attack.cs:19-22`：`(ushort)Round(userMagic.Magic.Spell / 4.0 * (userMagic.Level + 1))`。
  这是**独立于** `GetSpellPoint`（施放用的那个）的另一个公式。
- `DamageSpell` `src/M2Server/Actor/BaseObject.cs:1383-1395`：`nSpellPoint > 0` 时 `MP - n > 0` 才减，否则 `MP = 0`（饱和）。
  门只判 `MP > 0`，所以 **MP = 1 也会放行并扣到 0**。
- `HealthSpellChanged` `src/M2Server/Actor/BaseObject.cs:700-710`：玩家给自己发 `RM_HEALTHSPELLCHANGED`；`ShowHp` 时再向周围广播。
- 没学该技能 ⇒ 这一支整体不进：**不扣蓝、模式不变**（随后的 `SkillAttackDamage` 因 `MagicArr == null` 算出 `nSecPwr = 0`，也不打邻居）。
- 降级发生在 `:73` 之前 ⇒ 之后的 `GetAttackPowerHit` / `SkillAttackDamage` / `GetHitMode` 全都按模式 0 走：无次级伤害、动作帧是普通攻击帧。

### 2.4 `SkillAttackDamage`（`src/M2Server/Player/PlayObject.Attack.cs:140-198`）

| 模式 | 技能号 | `nSecPwr` | `nSecPwr > 0` 时 | Rust 对应 |
| --- | --- | --- | --- | --- |
| 4 刺杀 | `SKILL_ERGUM` `src/Modules/SystemModule/Const/MagicConst.cs:52` = 12 | `Round(nPower / (TrainLv + 2.0) * (Level + 2.0))`（`SKILL_ERGUM` `src/M2Server/Player/PlayObject.Attack.cs:148` 起） | `SwordLongAttack(ref nSecPwr)`，返回假且 `LimitSwordLong` 时 `wHitMode = 0`（死赋值，§2.12） | 无 |
| 5 半月 | 25 | `Round(nPower / (TrainLv + 10.0) * (Level + 2.0))`（`SKILL_BANWOL` `src/M2Server/Player/PlayObject.Attack.cs:162` 起） | `SwordWideAttack(ref nSecPwr)` | 无 |
| 12 红半月 | 56 | 同 5 的公式，读 `SKILL_REDBANWOL` `src/M2Server/Player/PlayObject.Attack.cs:174` | `SwordWideAttack(ref nSecPwr)` | 无（不可达） |
| 8 逐日 | 34 | 同 5 的公式，读 `SKILL_CROSSMOON` `src/M2Server/Player/PlayObject.Attack.cs:186` | `CrsWideAttack(nSecPwr)`（按值） | 无 |

- `TrainLv` 是魔表行 `Magic.TrainLv`，`Level` 是玩家该技能等级 `UserMagic.Level`。
- `Round` `src/OpenMir2/HUtil32.cs:137-140` = `(int)Math.Round(r, MidpointRounding.AwayFromZero)`（四舍五入远离零，不是银行家）。
  C# 式 `nPower / (a + 2.0) * (b + 2.0)` 是先除后乘的 f64 运算；Rust 用 `f64` 同序同算子可逐位相等（**推断**，实现片要用向量钉住）。
- 公式输入（`Level`、`TrainLv`）本仓**已经有了**：`SkillTrainState` 的 `level` / `train_lv` 两格，由宿主在每条攻击命令时经
  `sync_attack_battle_state` 灌进世界副本 `attack_skill_train`（有目标支与空挥支都灌——段 3+4 的 ①）。
- **目标为空也照打**：`:74` 不看 `attackTarget`。正前方没有目标时，`GetAttackPowerHit` 走空支（照抽攻力），随后 `SkillAttackDamage` 照常打邻居。

### 2.5 三个邻居扫描（`src/M2Server/Actor/BaseObject.Attack.cs:93-171`）

| | 刺杀 `SwordLongAttack` `src/M2Server/Actor/BaseObject.Attack.cs:93-113` | 半月 `SwordWideAttack` `src/M2Server/Actor/BaseObject.Attack.cs:119-144` | 逐日 `CrsWideAttack` `src/M2Server/Actor/BaseObject.Attack.cs:146-171` |
| --- | --- | --- | --- |
| 方向 | `Dir` | `(Dir + WideAttack[nC]) % 8` | `(Dir + CrsAttack[nC]) % 8` |
| 距离 | 2 | 1 | 1 |
| 格数 | 1 | 3（`nC` 0..2） | 7（`nC` 0..6） |
| 威力再乘 | `Round(nSecPwr * SwordLongPowerRate / 100.0)`（`SwordLongPowerRate` `src/M2Server/Actor/BaseObject.Attack.cs:98`） | 无 | 无 |
| 格内有对象且 `IsProperTarget` | `AttackDirect` + `SetTargetCreat`（`AttackDirect` `src/M2Server/Actor/BaseObject.Attack.cs:106`、`SetTargetCreat` `src/M2Server/Actor/BaseObject.Attack.cs:107`） | 同（`AttackDirect` `src/M2Server/Actor/BaseObject.Attack.cs:133`、`SetTargetCreat` `src/M2Server/Actor/BaseObject.Attack.cs:134`） | 同（`SetTargetCreat` `src/M2Server/Actor/BaseObject.Attack.cs:161`） |
| 返回值 | 格内有对象即真（不看是否可打） | 最后一次 `AttackDirect` 的结果 | 同 |

方向表（写死的初值，没有读配置的地方——`grep` 全仓只有这两行初值与三处使用）：

- `WideAttack` `src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1330` = `{ 7, 1, 2 }` ⇒ 相对朝向 −1、+1、+2。朝上（0）时是：左上(7)、右上(1)、右(2)。
  **不对称**：左侧(6)与正后方(4)不在内；正前方(0)由主击负责。
- `CrsAttack` `src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1331` = `{ 7, 1, 2, 3, 4, 5, 6 }` ⇒ 除正前方外的七格。

取格与取对象：

- `GetNextPosition` `src/M2Server/Maps/Envirnoment.cs:1097-1157`：按方向逐支判界，不动就返回假。**原样有怪行为**：
  `Direction.UpRight` `src/M2Server/Maps/Envirnoment.cs:1134-1136` 的判界写成 `snx > nFlag - 1 && sny < Height - nFlag`
  （正确应是 `snx < Width - nFlag && sny > nFlag - 1`）⇒ 站在最左列或最下行时右上邻格被跳过；`Down` 支用 `Width` 判界。
- `GetMovingObject` `src/M2Server/Maps/Envirnoment.cs:1203-1239`：按格子对象表的**插入序**取第一个 `!Ghost` 的角色对象，
  `boFlag = true` 时还要 `baseObject.Death` `src/M2Server/Maps/Envirnoment.cs:1227` 为假。**一格只取一个对象**（重叠站位的第二个对象打不到）。
  越界坐标在 `GetCellInfo` 处失败 ⇒ 返回 null。

### 2.6 `AttackDirect`（`src/M2Server/Actor/BaseObject.Attack.cs:68-88`）

```
if ((Race == Play) || (target.Race == Play) || !(InSafeZone() && target.InSafeZone()))   // :71
    if (IsProperTarget(target))                                                            // :73
        if (RandomByte(target.SpeedPoint) < HitPoint)                                      // :75
            target.StruckDamage(nSecPwr);                                                  // :77
            target.SendStruckDelayMsg(RM_REFMESSAGE, nSecPwr, HP, MaxHP, ActorId, "", 500);// :78
            if (target.Race != Play) target.SendMsg(target, RM_STRUCK, nSecPwr, HP, MaxHP, ActorId); // :79-82
            result = true;
```

与主击 `_Attack` `src/M2Server/Actor/BaseObject.Attack.cs:30-66` 的四处不同（都要照搬，不是笔误）：

| | 主击 `_Attack` | 次级 `AttackDirect` |
| --- | --- | --- |
| 命中骰的门 | `target.HitPoint > 0` 才抽（`:39`） | **无门**，只要可打就抽一次 |
| 减伤 | `GetHitStruckDamage`（减 AC）后才落血 | **不减 AC**，`nSecPwr` 直接进 `StruckDamage` |
| 受击延时 | 200 ms | **500 ms** |
| 非玩家目标自投 `RM_STRUCK` | `Race > Play` | `Race != Play`（`Race` 是 `byte` 且 `Play` `src/OpenMir2/Enums/Race.cs:8` = 0 是最小值 ⇒ 等价） |

- `:71` 对本设计件恒真：三个扫描函数只有玩家会调（`grep` 全仓，调用点只有 `PlayObject.Attack.cs` 的三行）⇒ 攻方 `Race == Play`。
  安全区在次级路径上**只经 `IsProperTarget` 一处**起作用。
- `StruckDamage` 里的倍率读目标**当时**的 `LastHiter`（上一次命中者），与主击同口径（本仓 `attack_once_impl` 的既有注释已写明）。

### 2.7 目标筛选 `IsProperTarget` 与安全区

调用链（玩家攻方）：`IsProperTarget` `src/M2Server/Player/PlayObject.cs:1924-1962`

1. 空或自己 ⇒ 假。
2. `IsAttackTarget` `src/M2Server/Player/PlayObject.Attack.cs:627-753`：按 `AttatckMode` 七种模式分派（`HAM_ALL` / `HAM_PEACE` / `HAM_DEAR` / `HAM_MASTER` / `HAM_GROUP` / `HAM_GUILD` / `HAM_PKATTACK`）。
3. 结果为真时：目标是玩家 ⇒ 直接返回 `IsProtectTarget` `src/M2Server/Player/PlayObject.cs:1935`；目标是别人的召唤物 ⇒ 再过基版与 `IsProtectTarget`。
4. `IsProtectTarget` `src/M2Server/Actor/BaseObject.Base.cs:360-371`：`InSafeZone() || target.InSafeZone()` ⇒ 假（受保护）。
5. `InSafeZone` `src/M2Server/Actor/BaseObject.cs:1777-1808`：**返回值恒等于地图 `SafeArea` 旗标**（`Envir == null` 时为真）。初值是 `result = Envir.Flag.SafeArea`，而 `:1784` 的 `if (result)` 整块里只有置真的赋值（红名村一支 `result` `src/M2Server/Actor/BaseObject.cs:1804`、出生点一支 `:1796`），没有任何一处把它置假 ⇒ 红名村与出生点半径两段**改变不了结果**。 带坐标的三参重载 `InSafeZone` `src/M2Server/Actor/BaseObject.cs:1810-1844` 是另一套逻辑：旗标为真即真，否则红名村或同图出生点 `SafeZoneSize` 范围内为真（`result` `src/M2Server/Actor/BaseObject.cs:1825` 处会置假）——四步都有效；全仓只有 22 火墙一处调用（`InSafeZone` `src/M2Server/Magic/MagicManager.cs:1067`）。
   ② 红名村（`RedHomeMap` `src/M2Server/Actor/BaseObject.cs:1786`，带 `SafeZoneSize` 半径）⇒ 真；③ 各出生点（`StartPointList` `src/M2Server/Actor/BaseObject.cs:1788`）
   `SafeZoneSize` 方形半径内 ⇒ 真；④ 都不是 ⇒ 假（初值真被留到最后的返回）。

**对怪物目标没有安全区检查**：第 3 步只对玩家目标调 `IsProtectTarget`；怪物目标直接返回第 2 步的结果。
所以玩家在安全区里用半月砍安全区里的怪，oracle 是允许的。

### 2.8 RNG 抽数点与次序（一次「有目标 + 已学技能」的模式 5 攻击为例）

| # | 位置 | 抽数 | 备注 |
| --- | --- | --- | --- |
| 1 | `GetAttackPower` `src/M2Server/Player/PlayObject.cs:2909-2936`（`GetBaseAttackPoewr` 的玩家 override） | `Luck <= 0`：2 抽 | 本仓已接 |
| 2 | `GetAttackPowerHit` | 0 | — |
| 3 | `SkillAttackDamage` 算 `nSecPwr` | 0 | 纯算术 |
| 4 | 每个可打邻居：`AttackDirect` 的 `RandomByte` `src/M2Server/Actor/BaseObject.Attack.cs:75` | 各 1 抽 | **不可打的邻居不抽**（`&&` 短路，`IsProperTarget` 在前） |
| 5 | 每个被命中的邻居：`StruckDamage` | 怪物 0 抽；玩家目标有耐久磨损抽（既有 `struck_damage_apply` 口径） | 致死走 `Die()`，其抽数本文没读（§10） |
| 6 | 主击命中骰 + `GetHitStruckDamage` + `StruckDamage` | 既有 | **排在全部次级抽之后** |
| 7 | `AttackSuccess`（毒门 / `Random(5)` / 熟练度） | 既有 | — |

#4、#5 是本仓今天**缺的抽**。补上后，凡是用过这三种技能的会话，同种子的后续随机序列都会位移（§9.2）。

### 2.9 帧面（谁收到什么、先后）

| 时刻 | 谁 | 收到什么 | 来源 |
| --- | --- | --- | --- |
| 进 `AttackDir` 后立刻 | 攻击者自己 | `RM_HEALTHSPELLCHANGED`（扣蓝；`ShowHp` 时周围玩家也收） | MP 门 |
| `:74` 期间，每个被命中的非玩家邻居 | 该怪物自己的消息队列 | `RM_STRUCK`（立即，进受击 / 反击 AI） | `RM_STRUCK` `src/M2Server/Actor/BaseObject.Attack.cs:81` |
| `:74` 期间，每个被命中的邻居 | 该邻居的延迟队列 | `RM_REFMESSAGE`，**500 ms** 后投递 | `SendStruckDelayMsg` `src/M2Server/Actor/BaseObject.Attack.cs:78` |
| `:75` 主击命中 | 主目标 | 同上两种，延时 **200 ms** | `SendStruckDelayMsg` `src/M2Server/Actor/BaseObject.Attack.cs:57` |
| `:76` | 附近观察者（不含自己） | 动作帧（`GetHitMode` 决定标识） | 不变 |
| 邻居延迟到点 | 附近玩家 | `SendRefMsg` `src/M2Server/Actor/BaseObject.Base.cs:700`（广播的 `RM_STRUCK`，字段：伤害 / HP / MaxHP / 攻击者）；非玩家目标再自投一次 `RM_STRUCK` | `RM_REFMESSAGE` `src/M2Server/Actor/BaseObject.Base.cs:699-710` |

玩家看到的先后：自己的蓝条先变 → 邻居与主目标**同时**掉血（HP 是即时扣的）→ 主目标的受击帧先到（200 ms）→ 邻居的受击帧晚约 300 ms（500 ms）。

### 2.10 模式 12（红半月）在 oracle 里不可达——证据

1. 分派表（§2.2）没有任何 `case` 传 12；`AttackDir(…)` 的调用点已穷举。
2. `MagicArr` `src/M2Server/Player/PlayObject.cs:1041` = `new UserMagic[50]`，而 `SKILL_REDBANWOL = 56` ⇒ `MagicArr[56]` 越界
   （已有卡 `openmir2-magic-56-oracle-index-out-of-range` 记同一件事的施放侧）。
3. 即使可达，`case 12 when (MagicArr[56] != null)`（`SKILL_REDBANWOL` `src/M2Server/Player/PlayObject.Attack.cs:59`）在求值条件时就抛异常，
   被 `catch` `src/M2Server/Player/PlayObject.Attack.cs:962` 吞掉。

⇒ MP 门、`SkillAttackDamage`、`GetHitMode` 三处的 `case 12` 都是死支。是否「不实现 + 登记」见 §4.2 R2。

### 2.11 `LimitSwordLong` 是死赋值

`SwordLongAttack` `src/M2Server/Player/PlayObject.Attack.cs:154-157`：

```csharp
if (!SwordLongAttack(ref nSecPwr) && SystemShare.Config.LimitSwordLong)
{
    wHitMode = 0;
}
```

`SkillAttackDamage(short wHitMode, int nPower)` 的 `wHitMode` 是**按值**参数，函数不返回它 ⇒ 这句赋值对调用方没有任何作用。
`LimitSwordLong` 的默认值是 `false`（`LimitSwordLong` `src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1768`），配置键在
`LimitSwordLong` `src/Modules/SystemModule/Conf/ServerConf.cs:546`，全仓只有这一处使用。

## 3. Rust 现状

### 3.1 今天这三种攻击在 Rust 里发生什么（事实，读 `handle_hit_cmd` 全函数）

`CM_LONGHIT` / `CM_WIDEHIT` / `CM_CRSHIT` → `attackwire::hit_mode` 给出 4 / 5 / 8 → `sync_attack_battle_state` 灌战斗态与技能表 →
有目标：`push_hit_mode` + `attack_cmd`（下一 tick 由 `World::attack_once_impl` 结算）；无目标：`attack_swing_with_mode`（当场结算）。
`combat::apply_get_attack_power_hit` 只认 3 / 7 / 9 ⇒ 模式 4 / 5 / 8 的主击就是一次普通攻击。**不扣蓝、不降模式、没有次级伤害。**
动作帧由 `attackwire::action_sm_ident` 按「已学技能」给 `SM_LONGHIT` / `SM_WIDEHIT` / `SM_CRSHIT`（不看蓝）。

### 3.2 可复用面（逐项核过生产调用点）

| oracle | Rust 等价物 | 生产调用点（看到的） | 结论 |
| --- | --- | --- | --- |
| `Envirnoment.GetNextPosition` | `MapGrid::get_next_position`（`mir2-rs/crates/world-bevy/src/map.rs`，逐行移植，含 §2.5 两处怪行为，带用例） | 范围魔法（`mir2-rs/crates/world-bevy/src/magic.rs` 里 `map.get_next_position(x, y, dir, 1)`） | 可直接照搬 |
| `Envirnoment.GetMovingObject(x, y, true)` | `World::moving_object_at_impl`（逐行移植，按格子对象表插入序） | 怪物 AI 段共用（注释标 P6b2） | 可直接照搬（`exclude_dead = true`） |
| `PlayObject.IsProperTarget`（玩家攻方） | `combat::is_proper_target_grouped_direct` + `World::attacker_group_members_impl` | `mir2-rs/crates/world-bevy/src/world.rs` 两处范围魔法（带组队表）、`monai.rs` 多处（怪攻怪 / 怪攻人） | 可直接照搬（不走折入版 `is_proper_target_grouped`：那版顶部多折了 Death / Ghost / Invisible） |
| `IsProtectTarget` | `combat::is_protect_target` | 经上一条间接调用 | **读的旗标在生产没有写点**（§3.3）⇒ 见 R1 |
| `InSafeZone()`（无参重载） | 不需要移植：oracle 的返回值恒等于地图 `safe_area` 旗标（§2.7 第 5 步）；本仓在掉落 / 用药 / 挂机经验等处已按 `flag.safe_area` 现算后传参 | 宿主 `lib.rs` 的掉落 / 用药规则入参 | 见 R1 |
| `AttackDirect` 的命中骰 | 无（主击版带 `hit_point > 0` 门） | — | **新写一行**：`rng.random_byte(target.speed_point) < attacker.hit_point` |
| `target.StruckDamage(nSecPwr)` | `combat::struck_damage_apply`（不减 AC 的那半边；主击用的是先减 AC 的 `combat::apply_struck_damage_detail`） | 魔法命中路径共用 | 可直接照搬 |
| `SendStruckDelayMsg(RM_REFMESSAGE, …, 500)` | `slave::send_struck_delay_msg_refmessage_impl`（延时是入参；主击传 `monai::ATTACK_STRUCK_DELAY_MS` = 200） | `World::attack_once_impl` | 可直接照搬，传 500 |
| 非玩家目标自投 `RM_STRUCK` + `LastHiter` | `StruckMsg` 入 `pending_struck` + `Entity::set_last_hiter` | `World::attack_once_impl` | 可直接照搬 |
| `SetTargetCreat` | 写实体的 `ai.target_creature` 与 `ai.target_focus_tick` | 施法路径（「逐目标覆盖、末值胜」的既有写法） | 可直接照搬 |
| `HUtil32.Round` | 段 3+4 的 `combat::apply_get_attack_power_hit` 已有同口径（先整除再舍入）的写法 | — | 实现片复用同一 helper（名字在实现片核） |
| `nSecPwr` 的输入 `Level` / `TrainLv` | `SkillTrainState.level` / `SkillTrainState.train_lv`，经 `AttackSkillInput` 进 `attack_skill_train` | `sync_attack_battle_state`（两条分支都走） | 可直接照搬 |
| `GetMagicSpell`（MP 门的耗蓝公式） | **无**（全仓 `grep get_magic_spell` 为空；现有的是施放用的 `magic::get_spell_point`，公式不同） | — | **新写**一个小函数 |
| `DamageSpell` + `HealthSpellChanged` | `warrskill::damage_spell_and_53`（饱和扣蓝、给自己发 53、`ShowHp` 广播） | `warrskill::run` 的三个施放臂 | 可复用；它是 `warrskill.rs` 的私有函数，MP 门在 `lib.rs` 用需要提可见性或搬到共享模块（写集问题，非口径问题） |
| `WideAttack` / `CrsAttack` 方向表 | 无 | — | **新写常量**（oracle 不可配置） |
| `SwordLongPowerRate` | 无（全仓 `grep -i sword_long` 为空） | — | 见 R4 |
| 击杀链（经验 / 掉落 / 死亡帧） | `World::attack_once_impl` 的结果进 `TickRecord.attacks`，宿主按它排水 | 宿主击杀经验链 | 次级结果需要同样进这张表（§6） |
| 受击延时投递（`RM_REFMESSAGE` 到点广播） | `World::deliver_self_delay_msgs` | tick 内 | 可直接照搬（该支本文只读了调用点注释，未逐行读，§10） |

### 3.3 安全区旗标在生产没有写点（R1 的证据）

- `Entity` 的 `in_safe_zone` 字段只有一处非测试赋值：构造默认 `false`（`mir2-rs/crates/world-bevy/src/entity.rs` 的默认构造）。
- 其余全部赋值都在 `#[cfg(test)]` 区内：`entity.rs`、`components.rs`、`world.rs` 的测试模块，以及 `bins/game-svr/src/gmcmd.rs` 的测试模块
  （逐个核过所在文件 `#[cfg(test)]` 的行号在赋值之前）。
- `bins/game-svr/src/lib.rs` 里没有任何对实体 `in_safe_zone` 的读写（`grep` 只命中「安全区挂机经验」的另一个字段和掉落 / 用药的传参）。
- 本仓自己也登记了这件事：`World::auto_get_exp` 的文档注释写着该字段「在生产没有写入点（F1），读它等于安全区门恒 `false`」。

⇒ **现网主击的 `combat::is_protect_target` 恒返回真**：安全区对 PvP 主击今天就不设防。C 的次级攻击如果照搬同一条链，会继承这个现状。

## 4. 两张清单

### 4.1 可直接照搬的（不需要裁定）

1. 语句序：次级攻击插在 `combat::apply_get_attack_power_hit` 之后、主击命中骰之前（§2.1）。
2. 邻居定位 `MapGrid::get_next_position`、格子取对象 `World::moving_object_at_impl`（含 oracle 的怪行为，不「修正」）。
3. 目标筛选 `combat::is_proper_target_grouped_direct`（直通版）+ 组队表；不可打的邻居不抽 RNG。
4. `AttackDirect` 的四个特征照搬：无 `hit_point > 0` 门、不减 AC、延时 500 ms、非玩家目标自投 `RM_STRUCK`。
5. 方向表 `{7,1,2}` 与 `{7,1,2,3,4,5,6}`、距离（刺杀 2、其余 1）、一格只取插入序第一个对象。
6. `nSecPwr` 公式与 `Round`（远离零）；输入取 `attack_skill_train`。
7. MP 门：只挂模式 5 / 8；`MP > 0` 才放行并扣 `DefSpell + Round(Spell / 4.0 * (Level + 1))`；蓝不够降成模式 0；没学该技能整支不进。
8. `LimitSwordLong` 那句赋值无效果（§2.11）——实现上等价于「`SwordLongAttack` 的返回值丢弃」。
9. `AttackDirect` 外层的安全区条件（`:71`）对玩家攻方恒真，不需要建模。
10. 对怪物目标不查安全区（§2.7 末）。
11. 消费链（段 3+4）不动：`attack_once_impl` 里「结算后立刻清世界副本标志」的写法保证同 tick 第二击读不到已消费的充能，C 不改它。

### 4.2 需要总监裁定的（7 条；每条列选项与后果，作者不替定）

**R1 安全区口径**（`IsProtectTarget` 读 `InSafeZone()`；本仓旗标无生产写点）

| 选项 | 做法 | 线缆 / 行为后果 | 玩家怎么看得到 |
| --- | --- | --- | --- |
| R1-a 沿用现状 | 次级攻击直接用现有 `combat::is_proper_target_grouped_direct`（不碰旗标） | 与 oracle 的差：任一方在安全区地图时，oracle 不掉血、不发受击帧；本仓照打。**主击今天已经是这样** | 安全区地图里被人用半月 / 逐日波及会掉血（今天主击也能打到） |
| R1-b 接地图旗标的写点 | 给实体 `in_safe_zone` 接上「地图 `safe_area` 旗标」的生产写点，主击与次级同时生效 | **与 oracle 逐值等价**（§2.7：oracle 的 `InSafeZone()` 就等于这个旗标）。**会改变主击的现网行为** | 带 SAFE 旗标的地图上打不到人（主击的伤害帧消失）；其它地图照旧 |

作者的观察（不是建议）：R1-b 超出 C 的写集，且会改主击行为，需要单独立卡或作为 C 的前置片；R1-a 不引入新的偏差类别。

顺带一条：`World::auto_get_exp` 的文档注释把「第 2–4 步」写成未建模并指向白名单 T-75；按 §2.7 第 5 步，这几步在 oracle 里是空操作。该注释与那条登记要不要订正，由总监定（本文没读 T-75 原文，也没改白名单）。 **（订正，20:50 读过 T-75 原文与三参重载之后）**：这一段说得不准——T-75 引用的 `InSafeZone` `src/M2Server/Actor/BaseObject.cs:1810-1844` 是**三参重载**，那两步在三参重载里是有效逻辑，T-75 本身没有错；「空操作」只对无参重载成立。详见 §13 与 C0 卡面。

**R2 模式 12 的三处死支**

| 选项 | 后果 |
| --- | --- |
| R2-a 不实现 + 登记 | 代码少三支；卡面与白名单登记「oracle 不可达（分派表无 12；`MagicArr` 长 50）」 |
| R2-b 照实现 | 写一段永远到不了的代码并配牙；无玩家可见差异 |

**R3 `LimitSwordLong` 开关**

| 选项 | 后果 |
| --- | --- |
| R3-a 不接配置键、不实现，登记「按值参数 ⇒ 死赋值」 | 配置文件里写这个键不生效（与 oracle 实际效果相同） |
| R3-b 接配置键但注明无效果 | 多一个只做摆设的配置项；文档要写明 |

**R4 `SwordLongPowerRate`**

| 选项 | 后果 |
| --- | --- |
| R4-a 接配置键（`[Setup]` 节的 `SwordLongPowerRate`，默认 100） | 需要同步文档与示例（契约纪律）；刺杀次级威力可调，与 oracle 一致 |
| R4-b 先写死 100 并登记 | 少一个配置项；改了 ini 的现网与 oracle 有差（现网值需核，本文没读现网 ini） |

**R5 次级扫描的朝向来源**

oracle 用命令前的 `Dir`（§2.1）。本仓宿主已为「取目标」算了一个命令前朝向（`handle_hit_cmd` 里的 `pose_dir`，取自实体 `ai.dir`，在写入本帧朝向之前），
但它不传给世界；世界结算时实体朝向已经是本帧的新值。

| 选项 | 后果 |
| --- | --- |
| R5-a 与取目标共用同一个 `pose_dir`（随命令入队传给世界） | 语义与 oracle 同源；继承既有的「取目标口径」登记（走 / 跑失败后实体朝向与 oracle 的 `Dir` 可能不同，`handle_hit_cmd` 既有注释已登记） |
| R5-b 先修取目标口径，再让两者都读修好的来源 | 多一张前置卡；C 顺延 |
| R5-c 用本帧朝向 | 一条命令里「转向 + 攻击」时邻居打在 新朝向 的周围，而主目标取自 旧朝向 的前方——两者不一致，偏离 oracle |

**R6 空挥支的结算时机**

oracle 同步结算，不分有无目标。本仓今天：有目标支在下一 tick 的攻击段结算；空挥支在命令时刻当场结算（`attack_swing_with_mode`）。

| 选项 | 后果 |
| --- | --- |
| R6-a 次级攻击跟随各自分支 | 与既有两分支的时机差一致：空挥的次级伤害比有目标的早 ≤ 1 tick 生效；受击帧都走各自的延迟队列（500 ms），玩家基本看不出 |
| R6-b 把空挥支也改成入队到 tick | 统一时机；但要动现有空挥的攻力抽数时机，可能移动既有夹具的取数位置（需实现片先核受影响清单） |

**R7 既有夹具 / 对拍产物的处置**

补上次级抽数后，Rust 侧凡含这三种技能攻击的同种子序列都会位移（§2.8）。按「期望只从 golden / oracle 产物反推」的纪律，
受影响的夹具需要 C# 侧产物重生成或逐条归因。

| 选项 | 后果 |
| --- | --- |
| R7-a 实现片先交「受影响夹具 / 探针清单」（只跑不交码），清单回来再定重生成的范围 | 多一个往返；不会出现「夹具红了就地改数」 |
| R7-b 实现片内直接重生成并逐条归因 | 快；但重生成与实装混在同一批，评审面大 |

## 5. 与段 3+4 消费链的衔接

1. **`:73` 与 `:76` 之间不许变的语句序不变。** C 只在 `:73` 与 `:75` 之间插 `:74`；`SkillAttackDamage` 不写三个战斗态标志（§2.1）。
   宿主动作帧仍由 `attackwire::action_sm_ident` 在命令时刻算，X1 口径（B-120）不受影响。
2. **MP 门在 `:73` 之前**，可能把模式 5 / 8 改写成 0。宿主要在灌战斗态、入队模式、算动作帧**之前**完成这道门，
   让世界副本的 `HitModeEffect.mode`、`pending_hit_modes` 与动作帧读到同一个改写后的模式。5 / 8 不是消费模式 ⇒ 3 / 7 / 9 的消费不受门影响。
3. **技能表输入已就位。** 段 3+4 的 ① 让空挥支也走 `sync_attack_battle_state` ⇒ 空挥的次级攻击能从 `attack_skill_train` 读到 `Level` / `TrainLv`。
4. **消费回写不动。** `World::attack_once_impl` 结算后立即清世界副本的标志；次级攻击不读也不写这三个标志。
5. 「先砍后放」窗口（段 3+4 卡面 §9.3）与 C 无交集：C 不新增会话态写入点（MP 扣减是既有会话字段的同步写）。

## 6. 设计草案（标「草案」；以实现片的红绿为准）

**接线点 1，宿主 `handle_hit_cmd`（MP 门）。** 位置：取到前方格目标之后、`sync_attack_battle_state` 之前（oracle 的 `:26-33` 在门之前，`:73` 之后才灌战斗态）。
新增一个纯函数（暂名 `attackwire::mp_gate`）：输入「模式、是否已学、魔表行、技能等级、当前 MP」，输出「改写后的模式、应扣的蓝」。
应扣的蓝 > 0 ⇒ 复用饱和扣蓝 + 53 的既有写法。`GetMagicSpell` 作为新的小函数放在 `magic` 模块，与 `magic::get_spell_point` 并列。

**接线点 2，世界 `World::attack_once_impl`（有目标支）。** 现在的 `combat::attack_dir_grouped_poison_ws_mode` → `combat::attack_with_grouped_mode`
把「抽攻力 + `GetAttackPowerHit`」与「主击命中骰 + 减伤 + 落血」连在一个函数里。草案：把它拆成两相，旧函数保留为「两相直接相接」的薄封装（既有用例与
63 个变异的锚都不动），`World::attack_once_impl` 在两相之间调新的 `skill_attack_damage_impl`。

**`skill_attack_damage_impl` 的步骤（草案）。**

1. 门：攻方是玩家 且 模式 ∈ {4, 5, 8}（怪物走的 `attack_once_impl` 两个调用点不受影响）。
2. 从 `attack_skill_train[actor]` 找该模式的技能；没学 ⇒ 返回。
3. 算 `nSecPwr`（纯函数，便于用向量钉）；`<= 0` ⇒ 返回。刺杀再乘 `SwordLongPowerRate`。
4. 逐格：`MapGrid::get_next_position` → `World::moving_object_at_impl(…, exclude_dead = true)` → `combat::is_proper_target_grouped_direct`。
5. 可打 ⇒ 命中骰（1 抽）⇒ 命中：`combat::struck_damage_apply` → 写回目标实体的 HP 与装备耐久 → `RM_STRUCK` 入队与 `LastHiter` →
   受击延时消息（500 ms）→ 写攻击者的 `TargetCret`。
6. 每个被命中的邻居产出一条与主击同形的结算结果，推进一张新的待处理队列；攻击段把它并进 `TickRecord.attacks`，
   让既有的击杀链（经验 / 掉落 / 死亡帧）覆盖次级击杀。

**接线点 3，空挥支 `World::attack_swing_with_mode`。** 草案：把 `World::attack_swing_impl` 的「抽攻力」与「攻杀计数尾巴」拆开，
中间插同一个 `skill_attack_damage_impl`（oracle：`:74` 在 `AttackDir` 返回之后才轮到尾巴）。

**接线点 4，朝向。** 草案：`World::push_hit_mode` 增带命令前朝向（R5 选 R5-a 时），两条分支都带。

**RNG。** 次级抽数与主击用同一个世界 RNG（`World::attack_once_impl` 现在取的那个），抽数位置严格在攻力抽之后、主击命中骰之前。

## 7. 判据草案与牙

测试名是草案。帧级用例经 `handle_hit_cmd` 比线缆体；结算级用例经 `World::attack_once_impl` / `World::attack_swing_with_mode`。

| # | 判据 | 调用的生产函数 | oracle 锚 | 把实现改坏会红在哪条断言 |
| --- | --- | --- | --- | --- |
| J1 | 耗蓝 = `DefSpell + Round(Spell / 4.0 * (Level + 1))` | `handle_hit_cmd`（经 MP 门纯函数） | `GetMagicSpell` `src/M2Server/Player/PlayObject.Attack.cs:19` | 换成施放公式 ⇒ `mp_gate_charges_def_spell_plus_get_magic_spell` 的 MP 差值断言 |
| J2 | `MP > 0` 才放行；MP = 1 放行并扣到 0 | 同上 | `WAbil` `src/M2Server/Player/PlayObject.Attack.cs:38` | 门改成 `>= 应扣蓝` ⇒ `mp_gate_passes_with_one_mp_and_saturates` |
| J3 | 蓝不够 ⇒ 模式 0：动作帧变普通攻击帧、无次级伤害 | `handle_hit_cmd` | `RM_HIT` `src/M2Server/Player/PlayObject.Attack.cs:45` | 删降级 ⇒ `mp_gate_demotes_to_plain_hit_frame`（帧级）与 `mp_gate_demotes_pending_mode` |
| J4 | 门只挂 5 / 8；模式 4 与没学技能时不扣蓝不改模式 | 同上 | `DamageSpell` `src/M2Server/Player/PlayObject.Attack.cs:35-70` | 给模式 4 加门 ⇒ `mp_gate_leaves_mode_4_and_unlearned_alone` |
| J5 | `nSecPwr`：刺杀分母 `+2.0`，其余 `+10.0`；`Round` 远离零 | 次级威力纯函数（草案） | `SKILL_ERGUM` `src/M2Server/Player/PlayObject.Attack.cs:150` | 分母互换或舍入改银行家 ⇒ `secondary_power_matches_oracle_vectors`（含 x.5 边界向量） |
| J6 | 刺杀打前方第 2 格，再乘 `SwordLongPowerRate / 100` | `skill_attack_damage_impl`（草案） | `GetNextPosition` `src/M2Server/Actor/BaseObject.Attack.cs:99` | 距离 2 → 1 ⇒ `sword_long_hits_second_cell_only`；漏乘 ⇒ `sword_long_applies_power_rate` |
| J7 | 半月扫 `Dir+{7,1,2}`，按此序 | 同上 | `WideAttack` `src/M2Server/Actor/BaseObject.Attack.cs:127` | 改表或换序 ⇒ `sword_wide_scans_three_cells_in_order`（逐格夹具 + 同种子抽号序列） |
| J8 | 逐日扫七格 | 同上 | `CrsAttack` `src/M2Server/Actor/BaseObject.Attack.cs:154` | 上限 7 → 3 ⇒ `crs_wide_scans_seven_cells` |
| J9 | 不可打的邻居不抽 RNG | 同上 | `IsProperTarget` `src/M2Server/Actor/BaseObject.Attack.cs:131` | 把抽号挪到筛选之前 ⇒ `improper_neighbor_draws_no_rng`（同种子 A/B） |
| J10 | 命中骰无 `hit_point > 0` 门 | 同上 | `RandomByte` `src/M2Server/Actor/BaseObject.Attack.cs:75` | 加门 ⇒ `attack_direct_rolls_even_when_hit_point_zero` |
| J11 | 次级伤害不减 AC | 同上 | `StruckDamage` `src/M2Server/Actor/BaseObject.Attack.cs:77` | 改成先减 AC ⇒ `secondary_damage_ignores_armor`（高 AC 目标） |
| J12 | 受击延时 500 ms，晚于主击的 200 ms | 同上 | `SendStruckDelayMsg` `src/M2Server/Actor/BaseObject.Attack.cs:78` | 500 → 200 ⇒ `secondary_struck_frame_is_500ms`（帧时序） |
| J13 | 非玩家目标入 `RM_STRUCK` 并登记命中者 | 同上 | `RM_STRUCK` `src/M2Server/Actor/BaseObject.Attack.cs:81` | 删 ⇒ `secondary_hit_enqueues_rm_struck_for_monster` |
| J14 | 攻击者的当前目标被写成邻居（末值） | 同上 | `SetTargetCreat` `src/M2Server/Actor/BaseObject.Attack.cs:134` | 删 ⇒ `secondary_sets_target_creature_to_neighbor` |
| J15 | 语句序：次级抽数在攻力抽之后、主击命中骰之前 | `World::attack_once_impl` | `SkillAttackDamage` `src/M2Server/Player/PlayObject.Attack.cs:74` | 把钩子挪到主击之后 ⇒ `secondary_draws_precede_main_hit_roll`（同种子序列位置） |
| J16 | 只对玩家攻方的模式 4 / 5 / 8 生效 | 同上 | `SkillAttackDamage` `src/M2Server/Player/PlayObject.Attack.cs:74` | 去掉攻方门 ⇒ 怪物攻击的既有取数用例变红 |
| J17 | 空挥照样打邻居 | `World::attack_swing_with_mode` | `SkillAttackDamage` `src/M2Server/Player/PlayObject.Attack.cs:140` | 空挥支不接 ⇒ `swing_mode_5_still_hits_neighbors` |
| J18 | 扫描朝向 = 命令前朝向 | 同上与 `World::attack_once_impl` | `attackTarget` `src/M2Server/Player/PlayObject.Attack.cs:26` | 改用本帧朝向 ⇒ `secondary_scan_uses_pose_dir`（转向攻击夹具） |
| J19 | `GetNextPosition` 的两处怪行为在次级路径上仍成立 | 同上 | `Direction.UpRight` `src/M2Server/Maps/Envirnoment.cs:1134` | 「修正」判界 ⇒ `secondary_scan_keeps_next_position_quirks`（最左列 / 最下行夹具） |
| J20 | 次级击杀进击杀链 | `World::attack_once_impl` → `TickRecord.attacks` | `RM_STRUCK` `src/M2Server/Actor/BaseObject.Base.cs:701` | 不并表 ⇒ `secondary_kill_feeds_kill_chain` |
| J21 | 段 3+4 回归：既有 37 条用例与 63 个变异不变 | 既有 | — | 任何一条变红即红 |
| J22 | 安全区行为（按 R1 的裁定补） | 同上 | `IsProtectTarget` `src/M2Server/Actor/BaseObject.Base.cs:360` | 裁定后定 |

牙的要求：J5–J20 每条至少一个「只改这一处」的变异，逐支（三个扫描函数各删一次），还原后 sha 相等；J9、J15 是同种子 A/B，
要各配一颗只改分叉支的变异（段 3+4 卡面 §7 记过这类用例的坑）。

## 8. 玩家可见变化清单（接上 C 之后，相对今天）

| 职业 / 技能 | 怎么触发 | 今天 | 接上后 |
| --- | --- | --- | --- |
| 战士 · 刺杀剑术（12） | 开启后发 `CM_LONGHIT` | 只打正前方 1 格，不耗蓝 | 另打**前方第 2 格**一次；这次伤害**不减防御**；命中看目标敏捷；不耗蓝 |
| 战士 · 半月弯刀（25） | 开启后发 `CM_WIDEHIT` | 只打正前方 1 格，不耗蓝，动作帧是半月帧 | **每击耗蓝**；左前、右前、右侧三格各挨一次（不减防御）；**蓝为 0 时**：不扣蓝、动作帧变普通攻击、三格无伤害 |
| 战士 · 逐日剑法（34） | 开启后发 `CM_CRSHIT` | 只打正前方 1 格，不耗蓝 | **每击耗蓝**；周围七格各挨一次（不减防御）；蓝为 0 时同上降级 |
| 以上三种 · 正前方没人 | 同上 | 只有动作帧 | 邻居照样挨打（oracle `:74` 不看有没有正面目标） |
| 被波及的玩家 / 怪 | — | — | HP 立刻掉；受击帧比主目标晚约 300 ms 到；怪物立即进入受击 / 反击 |
| 安全区里的玩家 | 被半月 / 逐日波及 | — | 按 R1：R1-a 会掉血；R1-b 不掉血 |
| 同队 / 师徒 / 行会 | 被波及 | — | 按既有攻击模式筛选（`combat::is_attack_target_player_grouped`）：与主击同一套规则；行会 / 师徒名单的既有登记不变 |
| 红半月（56） | — | 不可达 | 不可达（R2） |

范围外、已有登记（白名单 T-297「`CM_42HIT` 不可达」，本卡不处理）：`attackwire::hit_mode` 没有 `CM_42HIT` 支 ⇒ 破空剑的攻击命令在本仓被整条丢弃；oracle 做两次
`AttackDir` `src/M2Server/Player/PlayObject.Attack.cs:936-939`。不属于 C，是否开卡由总监定。

## 9. 风险

1. **RNG 账本位移**（§2.8）：接上之后，含这三种技能的对拍场景与 Rust 侧自产夹具会变。处置见 R7。
2. **安全区**：见 R1。任一选项都需要在卡面写明现网后果。
3. **性能**：逐日每次攻击多七次格子查询与至多七次结算；有目标支在攻击段内同步执行，量级与既有范围魔法（九格）相同（**推断**，没测）。
4. **范围外**：`CM_42HIT` 被丢弃（§8 末；白名单 T-297 已登记，非新缺口）；`IsCanHit` 与超速检测不在 `handle_hit_cmd` 内（§2.2）——都只读了 `handle_hit_cmd`，是否在别处实现本文没核。

## 10. 没读 / 没核到的（如实）

- `StruckDamage` 的各 override、`Die()` 之后的抽数（掉落等）、`RM_STRUCK` 入队后怪物侧的处理（`AnimalObject.Operate`）——主击链既有的移植面，本文只确认了可复用的函数名，没有逐行重读。
- 本仓 `World::deliver_self_delay_msgs` 的 `RM_REFMESSAGE` 支：只读了 `World::attack_once_impl` 里调用点上的注释，没有读该支的实现。
- `CombatConfig` 由宿主灌入的位置（R4 选接配置时要用）。
- 现网 ini 里 `SwordLongPowerRate` / `LimitSwordLong` 的实际值。
- Delphi 原版引擎在这几处的写法。
- 受影响夹具 / 探针清单（需要构建，窗口内没跑）。
- `f64` 同序运算的逐位相等（J5 的向量要钉）。

## 11. 工作量与切分建议（草案）

依赖顺序：**（C0）→ C1 → C2 → C3 → C4**。C1–C3 每片都动高 churn 的核心文件 ⇒ 每片都要跑工作区级全量门；C4 本身就是对拍。
规模是相对判断（S / M / L），没有估人时。

| 片 | 内容 | 写集（预估） | 前置 | 规模 | 全量重跑 |
| --- | --- | --- | --- | --- | --- |
| C0 安全区旗标写点（**仅当 R1 选 R1-b**） | 给实体 `in_safe_zone` 接地图 `safe_area` 旗标的生产写点；补主击的安全区用例 | 宿主 `lib.rs`（登录 / 换图处）+ 用例 | R1 裁定 | S–M | 是（改主击现网行为，建议单独立卡） |
| C1 MP 门 | 纯函数（模式、是否已学、魔表行、技能等级、当前 MP → 改写后的模式、应扣的蓝）+ `GetMagicSpell` 小函数 + `handle_hit_cmd` 接线；帧级用例 J1–J4 | `attackwire.rs`、`magic.rs`、`lib.rs`；`warrskill.rs` 的扣蓝函数提可见性或搬到共享模块 | 无 | S–M | 是 |
| C2 次级攻击核心（有目标支） | 两相拆分 + `skill_attack_damage_impl` + 待处理队列 + 并进 `TickRecord.attacks` + `SwordLongPowerRate`（按 R4）；用例 J5–J16、J19、J20 与逐支变异 | `combat.rs`、`world.rs`、`entity.rs`（队列字段）、配置读取 | C1；R2 / R3 / R4 裁定 | **L**（本设计件里最大的一片） | 是 |
| C3 空挥支 + 朝向入队 | `attack_swing_impl` 拆成「抽攻力」与「尾巴」并插钩子；命令前朝向随命令入队；用例 J17、J18 | `world.rs`、`lib.rs` | C2；R5 / R6 裁定 | M | 是 |
| C4 对拍与登记 | 受影响夹具清单（R7）→ C# / Rust 双栈场景：三种技能 × 有无正面目标 × 蓝够不够 × 邻居布局（空 / 不可打 / 重叠站位 / 地图边缘）；白名单登记（走 `next_t.py`）；卡面 | `mir2-rs/tests/parity`、`mir2-rs/tests/parity/whitelist.md`、卡面 | C1–C3 | M + 窗口 | 是 + 真机窗口（R 级） |

两点说明：

- C1 排在 C2 之前，是因为蓝不够时必须先把模式降成 0，世界才不会在 C2 接上后对「没蓝的半月」打出邻居。
- 段 3+4 卡面 §7 的 63 个变异要在 C2 / C3 之后的最终 Rust 树上整套重放（它们钉的 `combat::apply_get_attack_power_hit` 调用位置正是 C2 要拆的那个函数）。

## 12. 门禁记录（本设计件）

分支 `card/attack-batch-c-design`（基线 `f6301b84f`），只新增本文件。总监门窗口内不起构建 ⇒ 只跑了 python 门；每条单独判 rc，不接管道。
证据目录 `E:/UserTemp/attack-battle-state-evidence/c-design/`。

| 门 | rc | 计数 | 证据 |
| --- | --- | --- | --- |
| `docs_anchor_gate.py --prose --base walgit/card/attack-battle-state`（本文件单列） | 0 | 检查 122 / 悬空 0 / 越界 0 / 符号缺失 0 / 高 churn 0 | `c1d-docs-anchor-vs-card.txt` |
| `docs_anchor_gate.py --prose --base walgit/master`（叠在段 3+4 卡之上） | 0 | 检查 134 / 悬空 0 / 越界 0 / 符号缺失 0 / 高 churn 0 | `c2d-docs-anchor-vs-master.txt` |
| `t_reservation_gate.py check` | 0 | 预约表 299 行 / whitelist 299 号 | `c3-t-reservation.txt` |
| `whitelist_anchor_gate.py check` | 0 | 672 条锚 ALL PASS | `c4-whitelist-anchor.txt` |

**红过留痕**：散文锚门首跑红（`c1-docs-anchor-vs-card.txt` rc=1：检查 119 / 符号缺失 2；`c2-docs-anchor-vs-master.txt` rc=1）——
两处锚写错了文件：`SwordLongAttack` `src/M2Server/Player/PlayObject.Attack.cs:154-157` 与 MP 门 `WAbil` `src/M2Server/Player/PlayObject.Attack.cs:38`
在 `PlayObject.Attack.cs`，我写成了 `BaseObject.Attack.cs`。订正路径后复跑绿；补上 §11 之后的定稿复跑是 `c1e` / `c2e` 与 `c1f` / `c2f`（计数与上表相同）；没有改判据。

**没跑的**：`cargo` 各门（本分支没有 Rust 改动；合并时随段 3+4 卡的最终头由总监跑）、`tool_selftest_gate.py` 全量（本分支没碰工具）。

**第二轮（裁定记录 + C0 卡面 + aoi 小卡卡面，2026-12-05 20:50）**：三份文档合计，散文锚门对本卡分支 检查 153 / 悬空 0 / 越界 0 / 符号缺失 0 / 高 churn 0、对 master 165 / 0 / 0 / 0 / 0（`c3d-*`），预约门 299 / 299（`c3b-t-reservation.txt`），白名单锚门 672（`c4b-whitelist-anchor.txt`），rc 全 0。首跑 rc=1（符号缺失 3，都在 C0 卡面：把方法名写在了它的调用行上），换符号后复跑绿，记录在 C0 卡面 §11。

**第三轮（总监 20:58 追加确认的回填，§13.1；同日 21:05）**：散文锚门对本卡分支 检查 155 / 悬空 0 / 越界 0 / 符号缺失 0 / 高 churn 0、对 master 167 / 0 / 0 / 0 / 0（`c5d-*`），两条 rc 都是 0；本轮没有新增 T 号、没有改白名单与 Rust。

## 13. 裁定记录（总监 opc-fb，2026-12-05 20:34；被否的选项保留在 §4.2，不删）

| 号 | 裁定 | 带来的后续 |
| --- | --- | --- |
| R1 | **R1-a**：C 批不扩大写集，次级攻击沿用现有 `combat::is_proper_target_grouped_direct`。R1-b 的内容**另立卡 C0**，排在 C1 之前 | 卡面 `docs/issues/openmir2-safe-zone-flag-writepoint.md`（带三样清单：调用点 ↔ 读点对照、现网安全区地图清单、判据草案与牙） |
| T-75 与 `auto_get_exp` 注释 | 随 C0 订正：T-75 原文加一条带日期的订正（不删 T 号、不改判据），`World::auto_get_exp` 的文档注释同步改。总监注明这条是按作者的读码结论裁的，要求先读 T-75 原文与三参重载再落笔 | **读过之后的订正（事实）**：T-75 引用的是**三参重载**，那两步在三参重载里是有效逻辑；空操作的只有**无参重载**。⇒ 裁定里「第 2–4 步是空操作」只对无参重载成立，T-75 本身没有错。订正文本的草案改写在 C0 卡面 §9，**待总监确认后再落笔**；本设计件 §4.2 的那条观察已就地标注订正 |
| R2 | **R2-a**：不实现 + 登记 | 照白名单 T-297 的「不可达分支登记」先例，卡面 + 白名单各一条；T 号走 `next_t.py` 预约 |
| R3 | **R3-a**：不接配置键，登记「按值参数 ⇒ 死赋值」 | 随 C2 登记 |
| R4 | **R4-a**：接配置键，默认 100，文档与示例同步。实现前先核现网值 | **现网值已核（2026-12-05 20:38）**：`SwordLongPowerRate=110`、`LimitSwordLong=0`——`E:/MirServer` 下四套 C# 部署与测试根 `E:/OPC/teststack/rust-root/M2GameSvr/` 的 `Server.conf` / `Server1.conf` 一致（第 401–402 行）。只按键名取了这两行，没有读文件别的内容。⇒ 现网刺杀次级威力是 1.1 倍，不是默认的 1.0 |
| R5 | **R5-a**：与取目标共用同一个命令前朝向，随命令入队，继承既有登记。R5-b 另议，不阻塞 C | 随 C3 |
| R6 | **R6-a**：跟随现有两分支，不动既有空挥的抽数时机 | — |
| R7 | **R7-a**，但**不为等清单停工**：实现代码照常推进；凡要改既有夹具 / golden / 对拍产物的地方一律扣住——先报「受影响清单 + 每条归因 + 重生成方案」，批了再动；清单没批之前不许就地改数 | 适用于 C1–C4 全部 |
| 「先砍后放」 | **开，并入 C3**（不单独开卡）：那一片本来就要把朝向随命令入队——三个战斗态标志一起入队、排水停止写会话，同一处代码一次做完 | C3 交件时带同批「攻击后紧跟施放」的用例：双刃终态（重新充能）与烈火门（红字拒绝）。背景见段 3+4 卡面 §9.3 |
| `CM_42HIT` | 不是新缺口：白名单 T-297「不可达分支登记」早已登记，Rust 不实现 | 范围外的顺手发现以后先搜白名单再报 |
| 切分 | 批准 **（C0）→ C1 → C2 → C3 → C4**。一人串行（每片都动 `lib.rs` / `world.rs` 核心，不并第二个人）；每片全量重跑；段 3+4 的 63 个变异在最终 Rust 树上整套重放 | 合并后的开工顺序：aoi 小卡 → C0 → C1 |

### 13.1 追加确认（总监 opc-fb，2026-12-05 20:58；针对 `9660a6cf2` 上的三份文档）

- **T-75 订正文本**：按 C0 卡面 §8 改后的草案批——T-75 追加一条（不删 T 号、不改判据），**把两个重载的行锚写进订正文本**；
  `World::auto_get_exp` 的注释改成「无参重载没有第 2–4 步的缺口」。随 C0 落笔。
  C0 交件时把两个重载的**原文片段**列进证据（总监注明：那段 C# 没读，这条按作者的读码批）。
- **C0 两处**：脚本 `CHECKINSAFEZONE` **本卡不接、登记**（脚本引擎 trait 默认恒假、现网脚本 0 处使用；哪天脚本用上了另议）；
  写点取**案甲**（宿主把 `safe_area` 推给世界，世界在实体落图 / 换图入口写旗标）。
- **aoi 小卡取 F2**（计数器挪进 `DepartureMarks`，治本），四个条件：
  ① 先证——不入库的确定性复现器对着旧实现跑红，留输出；② 修后 world-bevy 包并行至少 50 次全绿；
  ③ 逐名 diff 无 new / missing、三项计数不变；④ 动手时若发现这个计数器其实有生产读点，改走 F1 并先报。
  开工顺序随之调整：aoi 小卡**不等段 3+4 卡合并，现在就做**——从 `walgit/master` 新开分支 `card/aoi-held-past-cap-flake`
  （不叠在段 3+4 卡上，只动 `aoi.rs` 与卡面，可独立合并），卡面随该分支走；本分支上那一份卡面停在 v1。
- **R4**：现网 `SwordLongPowerRate` 是 110 ⇒ 接配置键之后，刺杀次级威力按现网是 1.1 倍；卡面判据要按 **110 与默认 100 各钉一组**。

## 14. 待裁定索引

| 号 | 一句话 | 作者观察（非建议） |
| --- | --- | --- |
| R1 | 安全区口径：沿用现状 / 接地图旗标的写点 | 后者与 oracle 等价，但超出 C 写集且改主击现网行为 |
| R2 | 模式 12 死支：不实现 + 登记 / 照实现 | oracle 不可达有三重证据 |
| R3 | `LimitSwordLong`：不接 / 接了无效果 | 该赋值对调用方无作用 |
| R4 | `SwordLongPowerRate`：接配置键 / 先写死 100 | 接键要同步文档与示例 |
| R5 | 扫描朝向：共用取目标的 `pose_dir` / 先修取目标口径 / 用本帧朝向 | 第三项会让邻居与主目标方向不一致 |
| R6 | 空挥支时机：跟随现有分支 / 改成入队 | 后者要动既有空挥抽数时机 |
| R7 | 受影响夹具处置：先出清单 / 片内直接重生成 | — |
