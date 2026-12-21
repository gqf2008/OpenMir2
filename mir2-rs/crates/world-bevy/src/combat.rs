//! 战斗子集 —— 移植源（逐条照抄，含注释里标注的 C# 行号）：
//! - `src/M2Server/Actor/BaseObject.Attack.cs:25` `GetBaseAttackPoewr`
//! - `BaseObject.Attack.cs:30` `_Attack`
//! - `BaseObject.Base.cs:886` `GetAttackPower`
//! - `BaseObject.Base.cs:789` `GetHitStruckDamage`
//! - `BaseObject.Base.cs:827` `StruckDamage`（职业对怪倍率、人物下属对人倍率）
//! - `BaseObject.cs:775` `DamageHealth`（护盾分支保留结构）
//! - `src/M2Server/Player/PlayObject.Base.cs:129/149` `WinExp` / `GetExp`（含单步升级）
//! - `src/M2Server/Actor/BaseObject.cs:2429` `KillFunc`（把击杀死讯发给 **`ExpHitter`**，不是 `LastHiter`）
//! - `src/M2Server/Player/PlayObject.cs:1632` `KillTargetTrigger`（`CalcGetExp` → `GainExp`）
//! - `src/M2Server/Actor/BaseObject.cs:1753` `SetLastHiter`（`LastHiter` 刷新、`ExpHitter` 粘第一个）
//! - `src/GameSrv/Word/WorldServer.MonGen.cs:439` `MonGetRandomItems`（**掉落在地图生成怪物时预算**，
//!   死亡时只是把预算好的物品散到地上）——由 `crates/formula::drop` 提供（D 线已对拍 == C#）
//!
//! **`LastHiter` 的写入点**（易错，本批修正）：`_Attack` 自己**不**写 `LastHiter`。
//! 人打怪时由 `targetObject.SendMsg(targetObject, RM_STRUCK, …)`（`BaseObject.Attack.cs:61-64`，
//! 条件是 `targetObject.Race > ActorRace.Play`）走消息队列，在怪物下一次 `Run()` 里
//! `AnimalObject.Operate`（`AnimalObject.cs:114-124`）调用 `SetLastHiter(攻击方)`。
//! ⇒ 同一次攻击里 `StruckDamage` 看到的仍是**上一次**的 `LastHiter`；本骨架把这一步
//! 折叠为"`_Attack` 结算完成后再 `set_last_hiter`"（见 `world::World::attack_once`），
//! 对"单/多攻击者逐次攻击"与 C# 同序（详见 `tests/parity/world/README.md` 的顺序契约）。
//!
//! 本批**不做**的（报告里写明）：技能（`MagicManager` 面太大）、狂暴/组队/任务条件、
//! 护身符与毒/麻痹状态、地图 `CanWalk` 地形（骨架格子属性恒 Walk）。

use mir2_data::models::StdItem;
use mir2_formula::drop::{mon_get_random_items, ItemCatalog, ItemNumberCounter, UserItem};
use mir2_formula::exp::{calc_get_exp, get_level_exp};
use mir2_shared::hutil;
use mir2_shared::rng::RandomSource;

use crate::entity::{EntitySpawn, PvpView, UseItemSlot, ACTOR_RACE_PLAY, USE_ITEM_SLOTS};

/// `HUtil32.LoByte(short)`：低 8 位。
pub fn lo_byte(w: i32) -> u8 {
    w as u8
}

/// `HUtil32.HiByte(short)`：`(byte)(w >> 8)`。
pub fn hi_byte(w: i32) -> u8 {
    (w >> 8) as u8
}

/// `M2Share.GetGoldShape`（`M2Share.cs:498`）：金币落地外观。
pub fn get_gold_shape(gold: i32) -> u16 {
    let mut result: u16 = 112;
    if gold >= 30 {
        result = 113;
    }
    if gold >= 70 {
        result = 114;
    }
    if gold >= 300 {
        result = 115;
    }
    if gold >= 1000 {
        result = 116;
    }
    result
}

/// `BaseObject.GetAttackPower`（`BaseObject.Base.cs:886`）。
///
/// 注意 `power < 0` 先归零；`AutoChangeColor/FixColor` 两个倍率分支未启用（本骨架无变色逻辑）。
pub fn get_attack_power(rng: &mut impl RandomSource, base_power: i32, power: i32) -> i32 {
    let power = if power < 0 { 0 } else { power };
    base_power + rng.random_range(0, power + 1)
}

/// `BaseObject.GetAttackPower`（`BaseObject.Base.cs:886-902`）抽数之后的宝宝变色倍率段：
///
/// ```csharp
/// if (AutoChangeColor) { result = result * AutoChangeIdx + 1; }
/// if (FixColor) { result = result * FixColorIdx + 1; }
/// ```
///
/// 不抽随机数；C# `int` 运算 unchecked ⇒ 用 `wrapping_*` 复刻回绕（`AutoChangeIdx`/`FixColorIdx`
/// 是 `byte`，提升为 `int` 参与乘法）。
#[must_use]
pub fn apply_color_attack_power(
    result: i32,
    auto_change_color: bool,
    auto_change_idx: u8,
    fix_color: bool,
    fix_color_idx: u8,
) -> i32 {
    let mut result = result;
    if auto_change_color {
        result = result
            .wrapping_mul(i32::from(auto_change_idx))
            .wrapping_add(1);
    }
    if fix_color {
        result = result
            .wrapping_mul(i32::from(fix_color_idx))
            .wrapping_add(1);
    }
    result
}

/// `BaseObject.GetBaseAttackPoewr`（`BaseObject.Attack.cs:25`）：
/// `GetAttackPower(LoByte(DC), (sbyte)(HiByte(DC) - LoByte(DC)))`。
pub fn get_base_attack_power(rng: &mut impl RandomSource, dc: i32) -> i32 {
    let (lo, diff) = base_power_parts(dc);
    get_attack_power(rng, lo, diff)
}

/// `WAbil.DC` → `(LoByte(DC), (sbyte)(HiByte(DC) - LoByte(DC)))`（`BaseObject.Attack.cs:27`）。
fn base_power_parts(dc: i32) -> (i32, i32) {
    let lo = i32::from(lo_byte(dc));
    let hi = i32::from(hi_byte(dc));
    let diff = (hi - lo) as i8 as i32; // C# 的 (sbyte) 强转
    (lo, diff)
}

/// `PlayObject.GetAttackPower`（`PlayObject.cs:2909-2911`）——**玩家攻方**的 override。
///
/// 与 [`get_attack_power`]（`BaseObject` 版）的差别：多了 `Luck` / `PowerRate` / `BoPowerItem`
/// 三段，导致**取数次数不同**（`Luck == 0` 时每次多抽一次 `Random(10)`），
/// 所以必须单独建模，不能拿 Base 版代替（否则同种子序列整体错位）。
pub fn get_attack_power_player(
    rng: &mut impl RandomSource,
    base_power: i32,
    power: i32,
    luck: i32,
    power_rate: i32,
    bo_power_item: bool,
    power_item: u8,
) -> i32 {
    let power = if power < 0 { 0 } else { power };
    let mut result;
    if luck > 0 {
        // `if (Random(10 - _MIN(9, Luck)) == 0) result = basePower + power; else result = basePower + Random(power+1);`
        if rng.random_below(10 - hutil::min_i32(9, luck)) == 0 {
            result = base_power + power;
        } else {
            result = base_power + rng.random_below(power + 1);
        }
    } else {
        result = base_power + rng.random_below(power + 1);
        // `if (Luck <= 0) if (Random(10 - _MAX(0, -Luck)) == 0) result = basePower;`
        if luck <= 0 && rng.random_below(10 - hutil::max_i32(0, -luck)) == 0 {
            result = base_power;
        }
    }
    result = hutil::round(f64::from(result) * (f64::from(power_rate) / 100.0));
    if bo_power_item {
        result = hutil::round(f64::from(power_item) * f64::from(result));
    }
    result
}

/// `PlayObject.GetBaseAttackPoewr` 的 override 版：`GetAttackPower_player(Lo(DC), (sbyte)Δ)`。
pub fn get_base_attack_power_player(
    rng: &mut impl RandomSource,
    dc: i32,
    luck: i32,
    power_rate: i32,
    bo_power_item: bool,
    power_item: u8,
) -> i32 {
    let (lo, diff) = base_power_parts(dc);
    get_attack_power_player(rng, lo, diff, luck, power_rate, bo_power_item, power_item)
}

// -------------------------------------------------------------------------------------------
// DoSpell 之外的战士近战技能路径（`PlayObject.Attack.cs` / `PlayObject.cs`）
//
// 真魔表里 `IsWarrSkill`（`MagicManager.cs:82-100`）命中的 8 行，`DoSpell` 前置就 `return false`
// （见 `skill-probe` 的 `warr_reject` 登记）；它们的「效果」实际由 `PlayObject` 的近战路径施加。
// 本段移植其中**可独立反射直调**的两个入口（真身向量见 `tests/parity/m3/attack-hit-probe`）：
//   - [`recalc_hit_speed`]      ← `PlayObject.cs:3659-3713` `RecalcHitSpeed`（被动技能效果）
//   - [`get_attack_power_hit`]  ← `PlayObject.Attack.cs:579-625` `GetAttackPowerHit`（主动倍率）
// 其余 4 行（12/25/27/34）尾调走 `Envir`/地图目标集，只登记可达性，不在本段。
// -------------------------------------------------------------------------------------------

/// `MessageSettings.DEFHIT`（`MessageSettings.cs:10`）。
pub const DEFHIT: u16 = 5;
/// `MessageSettings.DEFSPEED`（`MessageSettings.cs:11`）。
pub const DEFSPEED: i32 = 15;

/// `MagicConst.SKILL_ONESWORD`（基本剑术）。
pub const SKILL_ONESWORD: u16 = 3;
/// `MagicConst.SKILL_ILKWANG`（精神力战法）。
pub const SKILL_ILKWANG: u16 = 4;
/// `MagicConst.SKILL_YEDO`（攻杀剑术）。
pub const SKILL_YEDO: u16 = 7;
/// `MagicConst.SKILL_FIRESWORD`（烈火剑法）。
pub const SKILL_FIRESWORD: u16 = 26;

/// `PlayObject.RecalcHitSpeed`（`PlayObject.cs:3659-3713`）的输入。
///
/// `tick_hit` / `tick_speed` = `SystemShare.Config.BonusAbilof{Job}.Hit/Speed`（oracle 按 `Job` 选表）。
/// `hit_point` / `speed_point` 是**初始值**：oracle 只在 Warrior/Wizard 分支写 `HitPoint`，
/// 道士分支保持原值，故这里显式带进带出（不是「从 0 开始」的纯函数）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HitSpeedInput {
    pub job: u8,
    pub bonus_hit: u8,
    pub bonus_speed: i32,
    pub tick_hit: u8,
    pub tick_speed: i32,
    pub hit_point: u8,
    pub speed_point: u8,
    /// `MagicList` 顺序的 `(MagIdx, Level)`（顺序是契约：同一魔号出现两次会被处理两次）。
    pub magics: Vec<(u16, u8)>,
}

/// `PlayObject.RecalcHitSpeed` 的可观测输出。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HitSpeedOutcome {
    pub hit_point: u8,
    pub speed_point: u8,
    pub hit_plus: u16,
    pub hit_double: u16,
    pub attack_skill_count: u8,
    pub attack_skill_point_count: u8,
}

/// `PlayObject.RecalcHitSpeed`（`PlayObject.cs:3659-3713`）逐行移植。
///
/// 口径提醒（照抄 oracle，含 `byte` 截断与 `byte/byte` 整除）：
/// - `HitPoint += HUtil32.Round(...)` 是 `byte += int` ⇒ 隐式 `(byte)` 截断；
/// - `HitPlus = (byte)(DEFHIT + Level)`、`HitDouble = (byte)(4 + Level*4)` 同样先过 `byte`；
/// - 攻杀剑术分支**无论 Level 是否为 0 都会** `RandomByte(AttackSkillCount)`（取数不能少）。
// oracle 里攻杀剑术那行是 `HUtil32.Round(3 / 3.0 * userMagic.Level)`（`3 / 3.0` 为常量 1.0），
// 为保持 1:1 转写照抄字面式；clippy 的 `eq_op` 对此是误报，故显式放行。
#[allow(clippy::eq_op)]
pub fn recalc_hit_speed(rng: &mut impl RandomSource, input: &HitSpeedInput) -> HitSpeedOutcome {
    const JOB_WARRIOR: u8 = 0;
    const JOB_WIZARD: u8 = 1;

    let mut hit_point = input.hit_point;
    let mut speed_point = input.speed_point;
    // `HitPlus = 0; HitDouble = 0;`
    let mut hit_plus: u16 = 0;
    let mut hit_double: u16 = 0;
    let mut attack_skill_count: u8 = 0;
    let mut attack_skill_point_count: u8 = 0;

    match input.job {
        JOB_WARRIOR | JOB_WIZARD => {
            // HitPoint = (byte)(DEFHIT + BonusAbil.Hit / bonusTick.Hit)
            hit_point =
                (i32::from(DEFHIT) + i32::from(input.bonus_hit) / i32::from(input.tick_hit)) as u8;
            // SpeedPoint = (byte)(DEFSPEED + BonusAbil.Speed / bonusTick.Speed)
            speed_point = (DEFSPEED + input.bonus_speed / input.tick_speed) as u8;
        }
        // 道士：只算 SpeedPoint（`+ 3`），`HitPoint` 保持原值
        2 => {
            speed_point = (DEFSPEED + input.bonus_speed / input.tick_speed + 3) as u8;
        }
        // `PlayerJob` 只有 0/1/2；未知值 oracle 的 switch 落空 ⇒ 两项都不改（不是“当道士算”）。
        _ => {}
    }

    for &(mag_idx, level) in &input.magics {
        match mag_idx {
            SKILL_ONESWORD => {
                if level > 0 {
                    // HitPoint += (byte)Round(9 / 3.0 * Level)
                    hit_point =
                        (i32::from(hit_point) + hutil::round(9.0 / 3.0 * f64::from(level))) as u8;
                }
            }
            SKILL_ILKWANG => {
                if level > 0 {
                    hit_point =
                        (i32::from(hit_point) + hutil::round(8.0 / 3.0 * f64::from(level))) as u8;
                }
            }
            SKILL_YEDO => {
                if level > 0 {
                    hit_point =
                        (i32::from(hit_point) + hutil::round(3.0 / 3.0 * f64::from(level))) as u8;
                }
                // HitPlus = (byte)(DEFHIT + Level)
                hit_plus = u16::from((i32::from(DEFHIT) + i32::from(level)) as u8);
                // AttackSkillCount = (byte)(7 - Level); 无论 Level 是否为 0 都取数
                attack_skill_count = (7i32 - i32::from(level)) as u8;
                attack_skill_point_count = rng.random_byte(attack_skill_count);
            }
            SKILL_FIRESWORD => {
                // HitDouble = (byte)(4 + Level * 4)
                hit_double = u16::from((4 + i32::from(level) * 4) as u8);
            }
            _ => {}
        }
    }

    HitSpeedOutcome {
        hit_point,
        speed_point,
        hit_plus,
        hit_double,
        attack_skill_count,
        attack_skill_point_count,
    }
}

/// `PlayObject.GetAttackPowerHit`（`PlayObject.Attack.cs:579-625`）用到的对象状态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AttackHitState {
    pub power_hit: bool,
    pub fire_hit_skill: bool,
    pub twin_hit_skill: bool,
    pub hit_plus: u16,
    pub hit_double: u16,
}

/// `nPower = (ushort)(nPower + HUtil32.Round(nPower / 100 * HitDouble * 10.0))`
/// （`PlayObject.Attack.cs:594` / `:600`）——注意 `nPower / 100` 是**整除**，末段 `(ushort)` 截断。
fn hit_double_power(power: i32, hit_double: u16) -> i32 {
    let inc = hutil::round((power / 100 * i32::from(hit_double)) as f64 * 10.0);
    i32::from((power + inc) as u16)
}

/// `PlayObject.GetAttackPowerHit`（`PlayObject.Attack.cs:579-625`）逐行移植。
///
/// 返回 `(nPower, canHit)`，并**原地**清 `power_hit`/`fire_hit_skill`/`twin_hit_skill`。
/// `has_target == false` 时，mode 7/9 只清标志、不改威力、不置 `canHit`（oracle 的 null 分支）。
pub fn get_attack_power_hit(
    hit_mode: i16,
    power: i32,
    has_target: bool,
    state: &mut AttackHitState,
) -> (i32, bool) {
    let mut can_hit = false;
    let mut power = power;
    if has_target {
        match hit_mode {
            3 if state.power_hit => {
                state.power_hit = false;
                power += i32::from(state.hit_plus);
                can_hit = true;
            }
            7 if state.fire_hit_skill => {
                state.fire_hit_skill = false;
                power = hit_double_power(power, state.hit_double);
                can_hit = true;
            }
            9 if state.twin_hit_skill => {
                state.twin_hit_skill = false;
                power = hit_double_power(power, state.hit_double);
                can_hit = true;
            }
            _ => {}
        }
    } else {
        match hit_mode {
            3 if state.power_hit => {
                state.power_hit = false;
                power += i32::from(state.hit_plus);
                can_hit = true;
            }
            7 if state.fire_hit_skill => {
                state.fire_hit_skill = false;
            }
            9 if state.twin_hit_skill => {
                state.twin_hit_skill = false;
            }
            _ => {}
        }
    }
    (power, can_hit)
}

/// 攻方攻击力的建模口径（`_Attack` 的调用方：`GetBaseAttackPoewr`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttackPowerMode {
    /// `BaseObject.GetAttackPower`（怪物/无 override 的对象）——M2 既有 golden 用这条。
    Base,
    /// `PlayObject.GetAttackPower` override（`PlayObject.cs:2911`）。
    Player {
        luck: i32,
        power_rate: i32,
        bo_power_item: bool,
        power_item: u8,
    },
}

impl AttackPowerMode {
    /// 按攻方 `Race` 分派（oracle：`GetBaseAttackPoewr` 调**虚函数** `GetAttackPower`
    /// （`BaseObject.Attack.cs:25` → `BaseObject.Base.cs:886` 基版；`PlayObject.cs:2909` 玩家 override））。
    ///
    /// `Race == ActorRace.Play` ⇒ [`AttackPowerMode::Player`]；其余（怪物/召唤物/非玩家）⇒
    /// [`AttackPowerMode::Base`]。两版**取数次数不同**（`Luck <= 0` 时 override 多一次
    /// `Random(10)`）⇒ 必须按对象分派，不能一律走 `Base`。
    #[must_use]
    pub fn for_attacker(attacker: &impl PvpView) -> AttackPowerMode {
        if attacker.race() == ACTOR_RACE_PLAY {
            let run = attacker.player_run();
            AttackPowerMode::Player {
                luck: run.luck,
                power_rate: run.power_rate,
                bo_power_item: run.bo_power_item,
                power_item: run.power_item,
            }
        } else {
            AttackPowerMode::Base
        }
    }
}

// -------------------------------------------------------------------------------------------
// 攻击合法性（`IsProperTarget` 判定链）
//
// oracle 的 `_Attack`（`BaseObject.Attack.cs:30-37`）门是 **虚函数 `IsProperTarget`**，不是固定的
// race 规则。两条实现：
//   * 玩家攻方 → `PlayObject.IsProperTarget`（`PlayObject.cs:1924-1929` override）：
//       先 `PlayObject.IsAttackTarget`（`PlayObject.Attack.cs:627` override，按 `AttatckMode` 分派）；
//       目标为 `Play` ⇒ 再 `IsProtectTarget`（安全区，`BaseObject.Base.cs:360`）；
//       目标为非玩召唤物 ⇒ 按主人/召唤者分支；否则回落 `BaseObject.IsAttackTarget`（`BaseObject.Base.cs:377`）。
//   * 非玩家攻方 → `BaseObject.IsProperTarget`（`BaseObject.Base.cs:470`）= `BaseObject.IsAttackTarget`。
// 两处 `IsAttackTarget` **不能混用**：玩家版是攻击模式 switch，基版是主人目标集。
//
// 折入的「目标可见性」门（单独注明，别混进 `IsProperTarget` 的等价断言）：
//   `Envir.GetMovingObject(x, y, true)`（`Envirnoment.cs:1203`）与接线层 `handle_hit_cmd` 的
//   `!Ghost && !Death` 目标筛选；本骨架把「已死/幽灵/隐身不可被选为攻击目标」折进本函数顶部，
//   与 oracle 的最终可攻击集合同解（oracle 把它放在取目标那一层）。
// -------------------------------------------------------------------------------------------

/// `src/OpenMir2/Enums/Race.cs`。
pub const ACTOR_RACE_NPC: u8 = 10;
pub const ACTOR_RACE_PEACE_NPC: u8 = 15;
pub const ACTOR_RACE_ANIMAL: u8 = 50;

/// `BaseObject.Animal`（`src/M2Server/Actor/BaseObject.cs:399`，构造初值 `false`）的**构造期**等价物。
///
/// oracle 只在少数怪物构造路径上把它置 `true`（按 race 分支；其余 ctor 显式写 `false` 与初值同）：
/// - 对象初始化器 `WorldServer.MonGen.cs:518-553`：`AnimalChicken(51)` / `AnimalDeer(52)` / `AnimalWolf(53)`；
/// - 派生类构造器：`SpitSpider`（`src/M2Server/Monster/Monsters/SpitSpider.cs:12`，82）、`Scorpion(84)`（`Scorpion.cs:7`）、
///   `StickMonster`（`StickMonster.cs:13`，85）、`GasAttackMonster(90)`（`GasAttackMonster.cs:12`）。
///
/// `BaseObject.ReAliveEx` 的 `case 54: Animal = true`（`BaseObject.cs:2601-2603`）只在**复活**路径生效；
/// 本骨架未建模 `CanReAlive`/复活（⑨-3 登记）⇒ race 54 **不**计入（登记在案，勿按常识补）。
/// `MonsterObject.Animal` 只被 `DoSpell` 的 `SKILL_TAMMING` 支读（`MagicManager.cs:395`）。
#[must_use]
pub fn race_is_animal(race: u8) -> bool {
    matches!(race, 51 | 52 | 53 | 82 | 84 | 85 | 90)
}

/// `src/OpenMir2/Enums/AttackMode.cs`。
pub const ATTACK_MODE_HAM_ALL: u8 = 0;
pub const ATTACK_MODE_HAM_PEACE: u8 = 1;
pub const ATTACK_MODE_HAM_DEAR: u8 = 2;
pub const ATTACK_MODE_HAM_MASTER: u8 = 3;
pub const ATTACK_MODE_HAM_GROUP: u8 = 4;
pub const ATTACK_MODE_HAM_GUILD: u8 = 5;
pub const ATTACK_MODE_HAM_PKATTACK: u8 = 6;

/// `BaseObject.IsProtectTarget`（`BaseObject.Base.cs:360`）：`true` = **允许**（双方都不在安全区）。
///
/// 名字带 `Protect` 但语义是「不被安全区保护」：oracle `if (InSafeZone() || target.InSafeZone()) return false; return true;`。
pub fn is_protect_target(attacker: &impl PvpView, target: &impl PvpView) -> bool {
    !(attacker.flags().in_safe_zone || target.flags().in_safe_zone)
}

/// `BaseObject.IsAttackTarget`（`BaseObject.Base.cs:377`）——**基版**（非玩家攻方，或玩家版回落）。
///
/// 未建模分支（报告登记）：`Race >= Animal` 且 `Master != null` 的主从目标集（需要取主人的
/// `LastHiter/ExpHitter/TargetCret` 实体，本函数只拿得到 `&Entity`）、`CrazyMode`（本骨架无狂暴）、
/// `HolySeize`/`SlaveRelax`。本骨架驱怪攻人的路径 `Master == null`，该分支逐行覆盖。
pub fn is_attack_target_base(attacker: &impl PvpView, target: &impl PvpView) -> bool {
    if attacker.base().id == target.base().id {
        return false;
    }
    if target.flags().admin_mode || target.flags().stone_mode {
        return false;
    }
    if attacker.race() >= ACTOR_RACE_ANIMAL {
        let mut result = false;
        if attacker.master().is_none() {
            // `else` 支（`BaseObject.Base.cs:438-452`）：
            if target.race() == ACTOR_RACE_PLAY {
                result = true; // 怪打人
            }
            if attacker.race() > ACTOR_RACE_PEACE_NPC && attacker.race() < ACTOR_RACE_ANIMAL {
                result = true;
            }
            if target.master().is_some() {
                result = true; // 可打对方召唤物
            }
        }
        // `CrazyMode` 未建模（本骨架无狂暴态）；`NastyMode` 已建模。
        if attacker.flags().nasty_mode
            && (target.race() < ACTOR_RACE_NPC || target.race() > ACTOR_RACE_PEACE_NPC)
        {
            result = true;
        }
        return result;
    }
    // `Race < Animal` 的攻方：oracle 直接 `return true`（`BaseObject.Base.cs:463`）。
    true
}

/// `PlayObject.MyGuild` / `GuildWarArea` 的只读关系输入（oracle `PlayObject.Attack.cs:702-729`
/// 的 `HAM_GUILD` 支 + `PlayObject.cs:4202-4278` 的 `IsProperIsFriend` 支）。
///
/// - `attacker_guild` = 攻方 `MyGuild`（`None` ⇔ oracle `MyGuild == null`）；
/// - `target_guild` = 目标行会（`None` ⇔ 目标无行会 / 不在行会名册）；
/// - `guild_war_area` = oracle `PlayObject.GuildWarArea`（`PlayObject.Base.cs:3531-3548` 的
///   `GetGuildRelation` 早段：双方都有行会、都不在安全区、攻方 `GuildWarList.Count > 0` ⇒ `true`）；
/// - `attacker_allies` = 攻方行会的 `GuildAllList`（`GuildInfo.IsAllyGuild` 的查表源）。
///
/// `IsMember` 的等价：`target_guild == attacker_guild`（同一行会 id）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuildRelation {
    pub attacker_guild: Option<crate::castle::GuildId>,
    pub target_guild: Option<crate::castle::GuildId>,
    pub guild_war_area: bool,
    pub attacker_allies: Vec<crate::castle::GuildId>,
}

impl GuildRelation {
    /// 无行会上下文（`MyGuild == null`）：`HAM_GUILD` 支不剔除任何玩家。
    pub const NONE: GuildRelation = GuildRelation {
        attacker_guild: None,
        target_guild: None,
        guild_war_area: false,
        attacker_allies: Vec::new(),
    };
}

/// `PlayObject.IsMaster` / `MasterList` 的只读关系快照（卡 `openmir2-masterlist-friend-gate` B1）。
///
/// oracle `PlayObject.cs:4221-4248`（`IsProperIsFriend` HAM_MASTER）与
/// `PlayObject.Attack.cs:649-679`（`IsAttackTarget` HAM_MASTER）只读四个布尔事实：
/// - `attacker_is_master` = 攻方 `IsMaster`（师父侧）；
/// - `attacker_master_has_target` = 攻方 `MasterList.Contains(target)`；
/// - `target_is_master` = 目标 `IsMaster`（目标为师父侧）；
/// - `target_master_has_attacker` = 目标 `MasterList.Contains(attacker)`。
///
/// **B1 只落纯门与传参**：`MasterList` 运行时表（`CheckMaster` 绑定/出师/下线/死亡清理）归
/// B2 `openmir2-masterlist-lifecycle-b2-20261220`；B2 落地前生产 `World::master_relation` 返回
/// [`MasterRelation::NONE`]，不伪造名单。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MasterRelation {
    pub attacker_is_master: bool,
    pub attacker_master_has_target: bool,
    pub target_is_master: bool,
    pub target_master_has_attacker: bool,
}

impl MasterRelation {
    /// 无师徒关系快照（`MasterList` 运行时未接线时的默认；四布尔全 false）。
    pub const NONE: MasterRelation = MasterRelation {
        attacker_is_master: false,
        attacker_master_has_target: false,
        target_is_master: false,
        target_master_has_attacker: false,
    };
}

/// `PlayObject.IsAttackTarget`（`PlayObject.Attack.cs:627`）——按 `AttatckMode` 分派的**玩家版**。
///
/// 未建模分支（报告登记）：`PveServer`（现网 `Server.conf NonPKServer=FALSE` ⇒ 默认不触发）。
/// 师徒关系由 [`MasterRelation`] 输入（本包装传 [`MasterRelation::NONE`]）；运行时表见 B2
/// `openmir2-masterlist-lifecycle-b2-20261220`。无行会上下文 ⇒ [`GuildRelation::NONE`]。
pub fn is_attack_target_player(attacker: &impl PvpView, target: &impl PvpView) -> bool {
    is_attack_target_player_grouped(attacker, target, &[])
}

/// 带组队注册表的 [`is_attack_target_player`]（M3⑦-实现 4）。
///
/// `attacker_group_members` = **攻方所在组团长**的成员表（`attacker.GroupOwner == 0` 时传空表）；
/// oracle `PlayObject.IsGroupMember(target)`（`PlayObject.cs:5158-5175`）：`GroupOwner == 0` ⇒
/// `false`，否则遍历团长 `GroupMembers` 逐个引用比对。`HAM_GROUP` 支（`PlayObject.Attack.cs:667-673`）：
/// 先按 `Race` 置 `result`，再 `if (target.Race == ActorRace.Play) if (IsGroupMember(target)) result = false;`
/// ⇒ **同组玩家被剔除**（不同组/无组照旧可打）。
pub fn is_attack_target_player_grouped(
    attacker: &impl PvpView,
    target: &impl PvpView,
    attacker_group_members: &[i32],
) -> bool {
    is_attack_target_player_grouped_guild(
        attacker,
        target,
        attacker_group_members,
        GuildRelation::NONE,
    )
}

/// [`is_attack_target_player_grouped`] 的**行会感知**版本（卡 `small-parity-1`，G1 §1 #2）：
/// `HAM_GUILD` 支按 `guild` 剔除同会成员与行会战盟友（oracle `PlayObject.Attack.cs:702-729`）。
pub fn is_attack_target_player_grouped_guild(
    attacker: &impl PvpView,
    target: &impl PvpView,
    attacker_group_members: &[i32],
    guild: GuildRelation,
) -> bool {
    is_attack_target_player_grouped_guild_master(
        attacker,
        target,
        attacker_group_members,
        guild,
        MasterRelation::NONE,
    )
}

/// [`is_attack_target_player_grouped_guild`] 的**师徒感知**版本（卡 `openmir2-masterlist-friend-gate` B1）：
/// `HAM_MASTER` 支照 `PlayObject.Attack.cs:649-679`——玩家目标恒 `result=true`，再**两个独立 `if`**
/// 依次剔除（`IsMaster && MasterList.Contains(target)` / `target.IsMaster && target.MasterList.Contains(this)`）。
/// 不是 else-if（双主且双方名单不含对方时，第一个 `if` 不命中仍会查第二侧）。非玩家目标恒 `true`。
pub fn is_attack_target_player_grouped_guild_master(
    attacker: &impl PvpView,
    target: &impl PvpView,
    attacker_group_members: &[i32],
    guild: GuildRelation,
    master: MasterRelation,
) -> bool {
    // S4a：PK 字段在 `PvpState` 组件；判定期间不写 pvp ⇒ 按值取快照。
    // S4b-1：`race`/`attack_mode`/`group_owner` 在组件 ⇒ 经 `PvpView` 读取。
    let apvp = attacker.pvp_state();
    let tpvp = target.pvp_state();
    let mut result = false;
    match attacker.attack_mode() {
        ATTACK_MODE_HAM_ALL => {
            if target.race() < ACTOR_RACE_NPC || target.race() > ACTOR_RACE_PEACE_NPC {
                result = true;
            }
            // `if (PveServer) return true;` 登记未建模（默认 false）。
        }
        ATTACK_MODE_HAM_PEACE => {
            if target.race() >= ACTOR_RACE_ANIMAL {
                return true;
            }
        }
        ATTACK_MODE_HAM_DEAR => {
            if Some(target.base().id) != apvp.dear_human {
                return true;
            }
        }
        ATTACK_MODE_HAM_MASTER => {
            if target.race() == ACTOR_RACE_PLAY {
                result = true;
                // `PlayObject.Attack.cs:655-678`：两个独立 `if`（不是 else-if）逐侧剔除。
                if master.attacker_is_master && master.attacker_master_has_target {
                    result = false;
                }
                if master.target_is_master && master.target_master_has_attacker {
                    result = false;
                }
            } else {
                result = true;
            }
        }
        ATTACK_MODE_HAM_GROUP => {
            if target.race() < ACTOR_RACE_NPC || target.race() > ACTOR_RACE_PEACE_NPC {
                result = true;
            }
            // `if (targetObject.Race == ActorRace.Play) { if (IsGroupMember(targetObject)) result = false; }`
            // （`PlayObject.cs:5158-5163`）——`IsGroupMember` 的第一步是 `GroupOwner == 0 ⇒ false`。
            if target.race() == ACTOR_RACE_PLAY
                && attacker.group_state().group_owner != 0
                && attacker_group_members.contains(&target.base().id)
            {
                result = false;
            }
        }
        ATTACK_MODE_HAM_GUILD => {
            if target.race() < ACTOR_RACE_NPC || target.race() > ACTOR_RACE_PEACE_NPC {
                result = true;
            }
            // `PlayObject.Attack.cs:709-724`：`MyGuild.IsMember(target.ChrName)` ⇒ 不可打；
            // `GuildWarArea && target.MyGuild != null && MyGuild.IsAllyGuild(target.MyGuild)` ⇒ 不可打。
            if target.race() == ACTOR_RACE_PLAY {
                if let Some(my_guild) = guild.attacker_guild {
                    if guild.target_guild == Some(my_guild) {
                        result = false;
                    }
                    if guild.guild_war_area {
                        if let Some(tg) = guild.target_guild {
                            if guild.attacker_allies.contains(&tg) {
                                result = false;
                            }
                        }
                    }
                }
            }
        }
        ATTACK_MODE_HAM_PKATTACK => {
            if target.race() < ACTOR_RACE_NPC || target.race() > ACTOR_RACE_PEACE_NPC {
                result = true;
            }
            if target.race() == ACTOR_RACE_PLAY {
                let atk_pvp = (apvp.pk_point / 100) as u8;
                let tgt_pvp = (tpvp.pk_point / 100) as u8;
                if atk_pvp >= 2 {
                    result = tgt_pvp < 2;
                } else {
                    result = tgt_pvp >= 2;
                }
            }
        }
        _ => {}
    }
    result
}

/// `ItemLocation.Ringl` / `Ringr`（`src/OpenMir2/Enums/ItemLocation.cs`）——戒指两格
/// （下标与 `bins/game-svr/src/ability.rs` 的 `SLOT_RING_L`/`SLOT_RING_R` 同源）。
pub const ITEM_LOCATION_RING_L: usize = 7;
pub const ITEM_LOCATION_RING_R: usize = 8;

/// `ItemShapeConst.RING_MAKESTONE_ITEM`（`src/M2Server/Actor/ActorConst.cs:60`）——麻痹戒指的 Shape。
/// oracle 是 `byte` ⇒ 与 `StdItem.shape`（`mir2-rs/crates/data/src/models.rs:13`，`u8`）同型。
pub const RING_MAKESTONE_ITEM: u8 = 113;

/// 攻方是否戴了麻痹戒指（`PlayObject.cs:2226-2239`：`Case ItemLocation.Ringl/Ringr` 的
/// `switch (stdItem.Shape)` 命中 `RING_MAKESTONE_ITEM` ⇒ `Paralysis = true`）。
///
/// 入参 = 两枚戒指的 `StdItem.Shape`（缺槽 / `Index == 0` / 模板缺 ⇒ `None`）；任一为
/// `RING_MAKESTONE_ITEM` 即 `true`。宿主 `bins/game-svr` 从会话 `UseItems[Ringl/Ringr]` 查模板得 Shape
/// （与 [`crate::world::World::set_attack_poison`] 同址灌入）。
#[must_use]
pub fn paralysis_from_ring_shapes(shapes: impl IntoIterator<Item = Option<u8>>) -> bool {
    shapes
        .into_iter()
        .flatten()
        .any(|s| s == RING_MAKESTONE_ITEM)
}

/// `PlayObject.IsProperIsFriend`（`PlayObject.cs:4202-4296`）——玩家对玩家的「友军」判定。
///
/// 逐 `AttatckMode` 分派；`HAM_GUILD`（5）由 [`is_proper_is_friend_guild`] 接 `GuildRelation`
/// （`small-parity-1` 已实现本会/战盟友军面）；`HAM_MASTER`（3）由
/// [`is_proper_is_friend_guild_master`] 接 [`MasterRelation`]（卡 `openmir2-masterlist-friend-gate`
/// B1；严格照 oracle else-if；旧包装传 `NONE`。运行时绑表归 B2）。
/// `is_group_member` 由调用方按 oracle `IsGroupMember` 解析（`GroupOwner != 0` 且成员表含 `cret`）。
///
/// **登记 F2（订正版，独立复验 2026-10-17，`openmir2-buff-producer-wiring`，未实现；现状更新见
/// `openmir2-guild-friend-gates`）**：
/// 原文把偏差说成「返回**上界**（比 oracle 宽松，A-5 的 `MagMakeDefenceArea` 可能**多加点**）」
/// ——**方向说反了**，本处更正。逐条核实：
///
/// ① **`PlayObject.Attack.cs:755-817` 那三段是玩家目标路径上的死代码**（省略**不产生偏差**）：
///    该 `IsProperFriend` override 先 `bool result = IsProperIsFriend(targetObject)`（`:759`），
///    其 `:757` 判 `targetObject.Race == ActorRace.Play`，紧接 **`:760 if (targetObject.Race <
///    ActorRace.Animal) return result;`**；而 `ActorRace.Play = 0`（`src/OpenMir2/Enums/Race.cs:8`）、
///    `Animal = 50`（同文件 `:24`）⇒ `0 < 50` **恒成立** ⇒ `:764-817` 的
///    **`target.Master` 链 / PK 值保护 / `MapMoveTick` 3 秒窗**在**玩家目标**路径上永不执行。
///    ⇒ 原登记的「三段未建模 ⇒ 上界」**不成立**：省略它们**不产生任何偏差**（无论方向）。
///
/// ② **真实偏差在另一侧、方向相反（收窄 ⇒ 漏加点）**：F2 登记时本函数对
///    `HAM_MASTER`（= `AttackMode.HAM_MASTER`，3）与 `HAM_GUILD`（5）只保留 `self == cret`
///    （见 `match caster.attack_mode`），而 oracle 的 `IsProperIsFriend`（`PlayObject.cs:4202-4296`）
///    在这两支还收**名单**：
///    · `HAM_MASTER` 走 `MasterList`（师徒）——`PlayObject.cs:4221-4248`（`IsMaster` / 对方 `IsMaster`
///      两向遍历 `MasterList`）；
///    · `HAM_GUILD` 走 `MyGuild.IsMember(cret.ChrName)` 与 `GuildWarArea && MyGuild.IsAllyGuild(…)`
///      ——`PlayObject.cs:4259-4278`。
///    ⇒ 本仓这两支**比 oracle 窄** ⇒ 在该模式下 14/15（`MagMakeDefenceArea` 的友军门）会
///    **漏加**友军 buff（**漏加点**，不是多加点）。
///    **现状更新（`openmir2-guild-friend-gates`）**：`HAM_GUILD` 已由 `small-parity-1` 实现
///    （`is_proper_is_friend_guild`/`is_proper_target_grouped_guild` + `MagMakeDefenceArea`）；剩余行会
///    调用点与 `HAM_MASTER` `MasterList` 归该卡（`openmir2-guild-friend-gates`）；模式 3/5 经 `@AttackMode`/DB 载入。
///    **B1 更新（`openmir2-masterlist-friend-gate`）**：`HAM_MASTER` 友军/攻击纯门已照 oracle 接
///    [`MasterRelation`]（`_guild_master` 变体；运行时 `MasterList` 绑表/生命周期归 B2，旧包装/生产
///    `World::master_relation` 目前返回 `NONE`，不伪造名单）。
#[must_use]
pub fn is_proper_is_friend(
    caster: &impl PvpView,
    cret: &impl PvpView,
    is_group_member: bool,
) -> bool {
    is_proper_is_friend_guild(caster, cret, is_group_member, GuildRelation::NONE)
}

/// [`is_proper_is_friend`] 的行会感知版本（卡 `small-parity-1`，G1 §1 #2）。
///
/// `HAM_GUILD` 支照 `PlayObject.cs:4259-4278`：`cret == this` ⇒ 友军；`MyGuild != null` 时
/// `IsMember(cret)` 或 `GuildWarArea && target.MyGuild != null && IsAllyGuild(target.MyGuild)`
/// ⇒ 友军。与 [`is_attack_target_player_grouped_guild`] 的剔除面**互为镜像**（两侧同一输入）。
pub fn is_proper_is_friend_guild(
    caster: &impl PvpView,
    cret: &impl PvpView,
    is_group_member: bool,
    guild: GuildRelation,
) -> bool {
    is_proper_is_friend_guild_master(caster, cret, is_group_member, guild, MasterRelation::NONE)
}

/// [`is_proper_is_friend_guild`] 的**师徒感知**版本（卡 `openmir2-masterlist-friend-gate` B1）。
///
/// `HAM_MASTER` 支严格照 `PlayObject.cs:4221-4248` 的 **else-if 链**：
/// `this == cret` ⇒ true；否则若 `IsMaster` ⇒ `MasterList.Contains(cret)`（不命中即 false，
/// **不再看** `cret.IsMaster`）；否则若 `cret.IsMaster` ⇒ `cret.MasterList.Contains(this)`；否则 false。
/// 非玩家 `cret` 恒 false。与攻击面的两个独立 `if`（`PlayObject.Attack.cs:649-679`）非对称，
/// 双主且名单不含对方时两面结果不同，须逐面照抄。
pub fn is_proper_is_friend_guild_master(
    caster: &impl PvpView,
    cret: &impl PvpView,
    is_group_member: bool,
    guild: GuildRelation,
    master: MasterRelation,
) -> bool {
    let cpvp = caster.pvp_state();
    let tpvp = cret.pvp_state();
    if cret.race() != ACTOR_RACE_PLAY {
        return false;
    }
    match caster.attack_mode() {
        ATTACK_MODE_HAM_ALL | ATTACK_MODE_HAM_PEACE => true,
        ATTACK_MODE_HAM_DEAR => {
            caster.base().id == cret.base().id || cpvp.dear_human == Some(cret.base().id)
        }
        ATTACK_MODE_HAM_MASTER => {
            if caster.base().id == cret.base().id {
                true
            } else if master.attacker_is_master {
                master.attacker_master_has_target
            } else if master.target_is_master {
                master.target_master_has_attacker
            } else {
                false
            }
        }
        ATTACK_MODE_HAM_GROUP => caster.base().id == cret.base().id || is_group_member,
        ATTACK_MODE_HAM_GUILD => {
            if caster.base().id == cret.base().id {
                true
            } else if let Some(my_guild) = guild.attacker_guild {
                guild.target_guild == Some(my_guild)
                    || (guild.guild_war_area
                        && guild
                            .target_guild
                            .is_some_and(|tg| guild.attacker_allies.contains(&tg)))
            } else {
                false
            }
        }
        ATTACK_MODE_HAM_PKATTACK => {
            if caster.base().id == cret.base().id {
                true
            } else {
                let caster_pvp = (cpvp.pk_point / 100) as u8;
                let target_pvp = (tpvp.pk_point / 100) as u8;
                if caster_pvp >= 2 {
                    target_pvp < 2
                } else {
                    target_pvp >= 2
                }
            }
        }
        _ => false,
    }
}

/// `BaseObject.IsProperFriend`（`BaseObject.Base.cs:588-606`）——**基版**（非玩家攻方，或玩家版回落）。
#[must_use]
pub fn base_is_proper_friend(caster: &impl PvpView, target: &impl PvpView) -> bool {
    if caster.race() >= ACTOR_RACE_ANIMAL {
        let mut result = target.race() >= ACTOR_RACE_ANIMAL;
        if target.master().is_some() {
            result = false;
        }
        return result;
    }
    false
}

/// `IsProperFriend` 虚调用分派（`BaseObject.Base.cs:588` + `PlayObject.Attack.cs:755`）。
///
/// 玩家施法者：目标是玩家 ⇒ [`is_proper_is_friend`]；否则回落基版（玩家施法者的基版恒 `false`
/// —— `Race(0) < Animal` ⇒ 只保护玩家友军）。`is_group_member` 仅在目标是玩家且 `HAM_GROUP` 时被消费。
#[must_use]
pub fn is_proper_friend(
    caster: &impl PvpView,
    target: &impl PvpView,
    is_group_member: bool,
) -> bool {
    is_proper_friend_guild(caster, target, is_group_member, GuildRelation::NONE)
}

/// [`is_proper_friend`] 的行会感知版本：玩家目标时把 `guild` 透传给
/// [`is_proper_is_friend_guild`]；非玩家目标仍走基版（忽略 `guild`）。
pub fn is_proper_friend_guild(
    caster: &impl PvpView,
    target: &impl PvpView,
    is_group_member: bool,
    guild: GuildRelation,
) -> bool {
    is_proper_friend_guild_master(caster, target, is_group_member, guild, MasterRelation::NONE)
}

/// [`is_proper_friend_guild`] 的**师徒感知**版本（卡 `openmir2-masterlist-friend-gate` B1）：
/// 玩家目标时把 `guild`/`master` 透传给 [`is_proper_is_friend_guild_master`]；非玩家目标仍走基版。
pub fn is_proper_friend_guild_master(
    caster: &impl PvpView,
    target: &impl PvpView,
    is_group_member: bool,
    guild: GuildRelation,
    master: MasterRelation,
) -> bool {
    if caster.race() == ACTOR_RACE_PLAY && target.race() == ACTOR_RACE_PLAY {
        return is_proper_is_friend_guild_master(caster, target, is_group_member, guild, master);
    }
    base_is_proper_friend(caster, target)
}

/// `PlayObject.IsProperTarget`（`PlayObject.cs:1924-1929`）——**玩家攻方**的判定链。
/// 带组队注册表的 [`is_proper_target_play`]（M3⑦-实现 4）。
fn is_proper_target_play_grouped(
    attacker: &impl PvpView,
    target: &impl PvpView,
    attacker_group_members: &[i32],
    guild: GuildRelation,
    master: MasterRelation,
) -> bool {
    let mut result = is_attack_target_player_grouped_guild_master(
        attacker,
        target,
        attacker_group_members,
        guild,
        master,
    );
    if result {
        if target.race() == ACTOR_RACE_PLAY {
            // `if (baseObject.Race == ActorRace.Play) return IsProtectTarget(baseObject);`
            return is_protect_target(attacker, target);
        }
        if let Some(master) = target.master() {
            if master == attacker.base().id {
                // 自己的宝宝：非 `HAM_ALL` 直接拒绝；`HAM_ALL` 落到下面的 `if (result) return result`。
                if attacker.attack_mode() != ATTACK_MODE_HAM_ALL {
                    return false;
                }
            } else {
                // 对方召唤者：`result = base.IsAttackTarget(...)`，再 `if (IsProtectTarget(...)) result = false;`
                // ——**照抄 oracle 的这段反直觉写法**（`IsProtectTarget` 为真时应置假）。
                result = is_attack_target_base(attacker, target);
                if is_protect_target(attacker, target) {
                    result = false;
                }
            }
        }
        if result {
            return result;
        }
        return is_attack_target_base(attacker, target);
    }
    false
}

/// 攻击合法性（`BaseObject.Attack.cs:37` 的 `IsProperTarget`，虚函数分派）。
///
/// 顶部折入「已死/幽灵/隐身不可被选为目标」（见本节注释）；其余逐行照 oracle。
pub fn is_proper_target(attacker: &impl PvpView, target: &impl PvpView) -> bool {
    is_proper_target_grouped(attacker, target, &[])
}

/// 带组队注册表的 [`is_proper_target`]（M3⑦-实现 4）：`attacker_group_members` 供
/// `HAM_GROUP` 的 `IsGroupMember` 剔除用（其它攻击模式忽略它）。
pub fn is_proper_target_grouped(
    attacker: &impl PvpView,
    target: &impl PvpView,
    attacker_group_members: &[i32],
) -> bool {
    is_proper_target_grouped_guild(
        attacker,
        target,
        attacker_group_members,
        GuildRelation::NONE,
    )
}

/// [`is_proper_target_grouped`] 的行会感知版本（`HAM_GUILD` 支见
/// [`is_attack_target_player_grouped_guild`]）。
pub fn is_proper_target_grouped_guild(
    attacker: &impl PvpView,
    target: &impl PvpView,
    attacker_group_members: &[i32],
    guild: GuildRelation,
) -> bool {
    is_proper_target_grouped_guild_master(
        attacker,
        target,
        attacker_group_members,
        guild,
        MasterRelation::NONE,
    )
}

/// [`is_proper_target_grouped_guild`] 的**师徒感知**版本（卡 `openmir2-masterlist-friend-gate` B1）。
pub fn is_proper_target_grouped_guild_master(
    attacker: &impl PvpView,
    target: &impl PvpView,
    attacker_group_members: &[i32],
    guild: GuildRelation,
    master: MasterRelation,
) -> bool {
    if attacker.base().id == target.base().id {
        return false;
    }
    if target.death() || target.ghost() || target.invisible() {
        return false;
    }
    if attacker.race() == ACTOR_RACE_PLAY {
        return is_proper_target_play_grouped(
            attacker,
            target,
            attacker_group_members,
            guild,
            master,
        );
    }
    is_attack_target_base(attacker, target)
}

/// **P3-B5**：oracle `PlayObject.IsProperTarget`（`PlayObject.cs:1924-1965`）**不读 `Invisible`**
/// ——[`is_proper_target_grouped`] 顶部折入的 `target.invisible` 是既有攻击调用点（`_Attack` 的
/// `SearchTarget` 下游）的口径，不是本函数。
///
/// 9/10 的 `MagPassThroughMagic` 逐格对象（`GetMovingObject(...,true)` 已过滤 Ghost/Death）与
/// 22 的事件格对象（`GetBaseObjects(...,true)` 已过滤 Death）都走本函数。
/// **登记 T-B5-1**：与折入版的唯一差异就是「隐身目标是否可被范围魔法命中」；oracle 可命中。
#[must_use]
pub fn is_proper_target_grouped_direct(
    attacker: &impl PvpView,
    target: &impl PvpView,
    attacker_group_members: &[i32],
) -> bool {
    is_proper_target_grouped_direct_guild(
        attacker,
        target,
        attacker_group_members,
        GuildRelation::NONE,
    )
}

/// [`is_proper_target_grouped_direct`] 的行会感知版本（攻击结算 `_Attack` 的直通调用点用）。
pub fn is_proper_target_grouped_direct_guild(
    attacker: &impl PvpView,
    target: &impl PvpView,
    attacker_group_members: &[i32],
    guild: GuildRelation,
) -> bool {
    is_proper_target_grouped_direct_guild_master(
        attacker,
        target,
        attacker_group_members,
        guild,
        MasterRelation::NONE,
    )
}

/// [`is_proper_target_grouped_direct_guild`] 的**师徒感知**版本（卡 `openmir2-masterlist-friend-gate` B1）。
pub fn is_proper_target_grouped_direct_guild_master(
    attacker: &impl PvpView,
    target: &impl PvpView,
    attacker_group_members: &[i32],
    guild: GuildRelation,
    master: MasterRelation,
) -> bool {
    if attacker.base().id == target.base().id {
        return false;
    }
    // **不折入 `death/ghost/invisible`**：oracle `PlayObject.IsProperTarget`（`PlayObject.cs:1924`）
    // 只做 `ActorId` 相等门 + `IsAttackTarget`/`IsProtectTarget`；Death/Ghost 由枚举面
    // （`GetMovingObject(...,true)` 的 `!Ghost && !Death`、`GetBaseObjects(...,true)` 的 `!Death`）负责。
    // 折进来会让「枚举面漏掉 Death 过滤」的改坏不可见（B5-9-2 牙）。
    if attacker.race() == ACTOR_RACE_PLAY {
        return is_proper_target_play_grouped(
            attacker,
            target,
            attacker_group_members,
            guild,
            master,
        );
    }
    is_attack_target_base(attacker, target)
}

/// 兼容别名：`crates/world-bevy` 旧调用点与既有用例用的名字（现与 [`is_proper_target`] 同义）。
pub fn is_attack_target(attacker: &impl PvpView, target: &impl PvpView) -> bool {
    is_proper_target(attacker, target)
}

/// `ItemLocation.Dress`（`src/OpenMir2/Enums/ItemLocation.cs:8`）：`UseItems` 的衣服位。
pub const ITEM_LOCATION_DRESS: usize = 0;

/// `PlayObject.StruckDamage` 的单格耐久磨损（`PlayObject.cs:2965-2996` 衣服位特判 /
/// `:3005-3038` 逐格循环共用）。
///
/// 逐字复刻 oracle 的两点易错语义（**不是**「减到 0 就停」）：
///   1. `ushort nDura; nDura -= nDam;` 是 **unchecked ushort 回绕**（工程默认
///      `CheckForOverflowUnderflow=false`，`Directory.Build.targets` 未开启 checked）
///      ⇒ `Dura < nDam` 时结果是**大正数**，**不破零**；
///   2. `if (nDura <= 0)` 对 `ushort` 等价于 `nDura == 0` ⇒ 只有 `Dura` **恰好等于** `nDam`
///      才破零；破零后 `Index = 0`（`:2982`/`:3014`/`:3016`）+ `Dura = 0`（`:2985`/`:3017`）。
///
/// 为什么必须逐字：破零清 `Index` 会改变**同一击**里逐格循环是否给该格抽 `Random(8)`
/// （衣服位特判在循环之前跑），从而让全局 RNG 流错位。
/// `StruckDamage` 破零/桶位变化的**下行事件**（按 oracle 发帧序）。
///
/// `PlayObject.StruckDamage`（`PlayObject.cs:2954-3039`）的每个破零格依次：
/// `SendDelItems(UseItems[i])`（**清位前快照**：`Dura` 仍是扣前值！）→ `FeatureChanged()`（队列 41）→
/// 尾部 `RM_DURACHANGE`（队列 642，`nDura` 为扣后值，破零时为 0）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StruckDurabilityFrame {
    /// `SendDelItems(UseItems[i])` 的快照（`Index`/`Dura` 均为清位前的旧值；与 `DoDamageWeapon`
    /// 先把 `Dura` 置 0 再发不同，照 oracle 的 StruckDamage 字面）。
    DelItem { slot: UseItemSlot },
    /// `FeatureChanged()`（`BaseObject.cs:1509`）的取值时点快照（只依赖 Dress/Weapon 槽的 Index）。
    FeatureChanged { dress_index: u16, weapon_index: u16 },
    /// 尾部 `SendMsg(RM_DURACHANGE, i, nDura, DuraMax, 0)`（`nDura` 为扣后值）。
    DuraChange { slot: u8, dura: u16, dura_max: u16 },
}

/// `PlayObject.StruckDamage` 耐久段的结果：事件序 + 是否需要 `RecalcAbilitys()`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StruckDurabilityOutcome {
    pub frames: Vec<StruckDurabilityFrame>,
    pub recalc: bool,
    pub items_after: Box<[UseItemSlot; USE_ITEM_SLOTS]>,
}

/// 挂在 `EntitySpawn` 上的暂存事件：由 [`struck_damage_apply`] 填充，世界侧取出后转抄进
/// [`crate::world::TickRecord::durability_timeline`]。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StruckDurabilityEvent {
    pub actor_id: i32,
    pub frames: Vec<StruckDurabilityFrame>,
    pub recalc: bool,
    /// `StruckDamage` 耐久段结束时的完整装备快照：`RecalcAbilitys` 的输入必须是**事件时点**的
    /// `UseItems`（同 tick 后续伤害/磨损可能再改它，宿主排水时不能读最终世界态）。
    pub items_after: Box<[UseItemSlot; USE_ITEM_SLOTS]>,
}

/// 单格 `PlayObject.StruckDamage` 衣服位特判 / 逐格循环共用（`PlayObject.cs:2965-2996` /
/// `:3005-3038`）。返回是否破零；事件按 oracle 调用序追加进 `out`。
fn struck_wear_slot(
    items: &mut [UseItemSlot; USE_ITEM_SLOTS],
    i: usize,
    n_dam: u16,
    out: &mut StruckDurabilityOutcome,
) {
    let old = items[i];
    let next = old.dura.wrapping_sub(n_dam);
    let n_old_dura = hutil::round(f64::from(old.dura) / 1000.0);
    if next == 0 {
        // oracle：SendDelItems 用的是**尚未清位**的 UseItems[i]（Dura 仍为旧值）；
        // 随后 Index=0 → FeatureChanged() → Index=0 → Dura=0，boRecalcAbi=true。
        out.frames
            .push(StruckDurabilityFrame::DelItem { slot: old });
        items[i].index = 0;
        out.frames.push(StruckDurabilityFrame::FeatureChanged {
            dress_index: items[ITEM_LOCATION_DRESS].index,
            weapon_index: items[crate::world::ITEM_LOCATION_WEAPON].index,
        });
        items[i].dura = 0;
        out.recalc = true;
    } else {
        items[i].dura = next;
    }
    let new_dura = if next == 0 { 0 } else { next };
    if n_old_dura != hutil::round(f64::from(new_dura) / 1000.0) {
        out.frames.push(StruckDurabilityFrame::DuraChange {
            slot: u8::try_from(i).unwrap_or(0),
            dura: new_dura,
            dura_max: old.dura_max,
        });
    }
}

/// `BaseObject.GetMagStruckDamage(IActor baseObject, int nDamage)`
/// `GetMagStruckDamage`（`src/M2Server/Actor/BaseObject.Base.cs:812-821`）——`RM_MAGSTRUCK` 交付段的唯一骰。
///
/// 逐行：
/// ```text
/// :814  n14 = LoByte(WAbil.MAC) + Random(|HiByte(WAbil.MAC) - LoByte(WAbil.MAC)| + 1)
/// :815  nDamage = (ushort)MAX(0, nDamage - n14)
/// :816  if (LifeAttrib == LA_UNDEAD && baseObject != null) nDamage += AddAbil.UndeadPower
/// ```
///
/// **`baseObject` 条件**：`RM_MAGSTRUCK` 的处理器传的是 `null`
/// （`BaseObject.Base.cs:624` 的 `GetMagStruckDamage(null, processMsg.nParam1)`）⇒ undead 加项
/// **不生效**。`Some(power)` 只给将来会传真实攻方的调用面（`MonDelHptoExp` 支等）。
///
/// **F4（`attacktarget-overrides` 复验登记，不在该片改）**：oracle 的 undead 加项读的是
/// `this.AddAbil.UndeadPower`（**接收者**），且门是 `LifeAttrib == LA_UNDEAD`；本函数的
/// `undead_power` 由调用面自选，`monai` 的攻击路径（`spit_attack`/`elf_warrior_spit_attack`
/// 等）现传**攻方**的 `undead_power`，且函数本身未判 `LifeAttrib`。生产怪物
/// `undead_power` 恒 0 ⇒ 现网无差异；修正需同时（a）改取接收者、（b）补 `LA_UNDEAD` 门，
/// 单开后续卡，本片不动。
///
/// `MAC` 是 `WAbil.MAC` 的 `ushort`；`Random` 参数用**绝对值+1**（Hi<Lo 时不 panic）。
/// 返回值按 oracle 的 `int`（`BaseObject.GetMagStruckDamage` 返回 `int`，不是 `ushort`）。
#[must_use]
pub fn get_mag_struck_damage(
    rng: &mut impl RandomSource,
    mac: u16,
    n_power: i32,
    undead_power: Option<i32>,
) -> i32 {
    let lo = i32::from(lo_byte(i32::from(mac)));
    let hi = i32::from(hi_byte(i32::from(mac)));
    let n14 = lo + rng.random_below((hi - lo).abs() + 1);
    let mut damage = hutil::max_i32(0, n_power - n14);
    if let Some(power) = undead_power {
        damage += power;
    }
    damage
}

/// `PlayObject.StruckDamage`（`PlayObject.cs:2954-3036`）在 `base.StruckDamage` 之后、
/// 只与**耐久与取数**有关的那一部分（`nDam` 抽取 + 衣服位特判 + 逐格循环）。
///
/// RNG 消耗（仅玩家目标）：`Random(10)` 一次（`:2957`），再对每个 `Index > 0` 的格子各抽
/// `Random(8)`（`:3000`）——衣服位在特判里破零清 `Index` 会**少抽一次**（见 [`wear_durability`]）。
///
/// 怪物目标走 `BaseObject.StruckDamage`（`BaseObject.Base.cs:827`，无随机数）⇒ 直接返回。
pub fn struck_damage_durability(
    rng: &mut impl RandomSource,
    items: &mut [UseItemSlot; USE_ITEM_SLOTS],
    race: u8,
) {
    let _ = struck_damage_durability_outcome(rng, items, race);
}

/// [`struck_damage_durability`] 的**事件版**（`PlayObject.StruckDamage` 的耐久段 + 收尾帧序）。
///
/// 逐字保持 RNG 抽取：玩家目标先 `Random(10)`（`nDam = +5`），衣服位特判**不抽数**，
/// 随后逐格 `Index > 0` 若成立才 `Random(8)`（短路口径：`Index == 0` 不抽）。
#[must_use]
pub fn struck_damage_durability_outcome(
    rng: &mut impl RandomSource,
    items: &mut [UseItemSlot; USE_ITEM_SLOTS],
    race: u8,
) -> StruckDurabilityOutcome {
    let mut out = StruckDurabilityOutcome {
        frames: Vec::new(),
        recalc: false,
        items_after: Box::new(*items),
    };
    if race != ACTOR_RACE_PLAY {
        return out;
    }
    // `ushort nDam = (ushort)(Random(10) + 5)`（`PlayObject.cs:2957`）。
    let n_dam = (rng.random_below(10) + 5) as u16;
    // 衣服位特判（`PlayObject.cs:2965-2996`）：**不抽数**，只扣耐久；破零先清 `Index`。
    if items[ITEM_LOCATION_DRESS].index > 0 {
        struck_wear_slot(items, ITEM_LOCATION_DRESS, n_dam, &mut out);
    }
    // 逐格循环（`PlayObject.cs:2998-3039`）：每格 `Index > 0` **先抽一次 `Random(8)`**。
    for i in 0..USE_ITEM_SLOTS {
        if items[i].index > 0 && rng.random_below(8) == 0 {
            struck_wear_slot(items, i, n_dam, &mut out);
        }
    }
    out.items_after = Box::new(*items);
    out
}

/// `BaseObject.GetHitStruckDamage`（`BaseObject.Base.cs:789`）——目标侧护甲减免。
///
/// 逐字语义：`nRnd = LoByte(AC) + Random(|HiByte(AC)-LoByte(AC)| + 1)`；
/// `nRnd > 0` 时 `nArmor = LoByte(AC) + Random(nRnd)`，否则 `nArmor = LoByte(AC)`；
/// `damage = max(0, damage - nArmor)`；不死系再加攻击方的 `UndeadPower`。
pub fn get_hit_struck_damage(
    rng: &mut impl RandomSource,
    target: &EntitySpawn,
    attacker: &EntitySpawn,
    n_damage: i32,
) -> u16 {
    let ac_lo = i32::from(lo_byte(target.ac));
    let ac_hi = i32::from(hi_byte(target.ac));
    let n_rnd = ac_lo + rng.random_range(0, (ac_hi - ac_lo).abs() + 1);
    let n_armor = if n_rnd > 0 {
        ac_lo + rng.random_range(0, n_rnd)
    } else {
        ac_lo
    };
    let mut damage = hutil::max_i32(0, n_damage - n_armor);
    if damage > 0 && target.life_attrib == 1 {
        // `if ((LifeAttrib == Grobal2.LA_UNDEAD) && (target != null)) nDamage += target.AddAbil.UndeadPower;`
        // 注意：oracle **无条件**相加（没有 `> 0` 守卫），UndeadPower 为负时也照加。
        damage += attacker.undead_power;
    }
    damage as u16
}

/// 目标实体当下存着的 `LastHiter` 子集（`StruckDamage` 的倍率只看它，不看本次攻击者）。
///
/// 为什么要有这个类型：`_Attack` **不写** `LastHiter`，命中者登记走 `RM_STRUCK` 消息、
/// 由目标自己的 `Run()` 调 `SetLastHiter`（见 `attack()` 末尾与 `world::attack_once`）。
/// ⇒ 本次攻击的 `StruckDamage` 看到的 `LastHiter` 是**上一次**的命中者——这是 oracle 的真实语义，
/// 倍率必须按它取，不能按本次攻击者取。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LastHitter {
    /// `LastHiter.Race`
    pub race: u8,
    /// `LastHiter.Job`
    pub job: u8,
    /// `LastHiter.Master != null`
    pub has_master: bool,
}

/// `BaseObject.StruckDamage`（`BaseObject.Base.cs:827`）的职业/主从倍率部分。
///
/// 配置项取 `GameSvrConf` 默认值（`WarrMon/WizardMon/TaosMon/MonHum` 都是 10 ⇒ 倍率 1.0，
/// 与现网 Server.conf 未改动时一致；如需别的值由调用方传入）。
///
/// **取谁的 job**：oracle 用 `LastHiter`（`:833-846` 的 `LastHiter.Race == Play` + `((IPlayerActor)LastHiter).Job`），
/// 不是本次攻击者；默认配置下两者都归到倍率 1.0，只有非默认倍率或同 tick 混职业时才有数值差异。
pub fn struck_damage_multiplier(
    target: &impl PvpView,
    last_hitter: Option<LastHitter>,
    warr_mon: i32,
    wizard_mon: i32,
    taos_mon: i32,
    mon_hum: i32,
) -> i32 {
    // 返回"十分之几"的倍率（C# 里是 `伤害 * per10 / 10`）
    if let Some(hitter) =
        last_hitter.filter(|h| target.race() >= ACTOR_RACE_ANIMAL && h.race == ACTOR_RACE_PLAY)
    {
        // `(Race >= ActorRace.Animal) && (LastHiter != null) && (LastHiter.Race == ActorRace.Play)`
        match hitter.job {
            0 => warr_mon,   // Warrior
            1 => wizard_mon, // Wizard
            _ => taos_mon,   // Taoist
        }
    } else if last_hitter.is_some_and(|h| target.race() == ACTOR_RACE_PLAY && h.has_master) {
        // `(Race == ActorRace.Play) && (LastHiter != null) && (LastHiter.Master != null)`
        mon_hum
    } else {
        10 // 无倍率
    }
}

/// `_Attack` 的一次结算结果（供对拍与断言）。
/// **攻击批 B（段 1）**：`PlayObject.GetAttackPowerHit`（`src/M2Server/Player/PlayObject.Attack.cs:579-627`）
/// 的运行态输入。
///
/// 一次攻击只挂一个模式；标志来自会话（`PowerHit`/`FireHitSkill`/`TwinHitSkill` 由本仓宿主注入，
/// 见 `World::set_attack_skill_train`）。`hit_plus` / `hit_double` 是**上次 Recalc 的存量**
/// （`RecalcHitSpeed` 写），本函数**不**重算它们。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HitModeEffect {
    pub mode: i16,
    pub power_hit: bool,
    /// `PlayObject.FireHitSkill`（26 烈火剑法充能态；模式 7 的消费条件。卡 `openmir2-attack-battle-state`）。
    pub fire_hit_skill: bool,
    pub twin_hit_skill: bool,
    pub hit_plus: u8,
    pub hit_double: u8,
}

/// [`apply_get_attack_power_hit`] 的副作用：哪个标志被消费（宿主据此清零会话态并刷限速戳）、是否 `canHit`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HitModeResult {
    /// oracle 的 `canHit`（模式 3/7/9 目标非空命中消费时为真；`AttackSuccess` 用它决定攻杀熟练度抽）。
    pub can_hit: bool,
    pub power_hit_consumed: bool,
    /// 模式 7 消费了 `FireHitSkill`（宿主据此清会话态 + 刷 `LatestFireHitTick`，10 s 再放门的起点）。
    pub fire_hit_consumed: bool,
    pub twin_hit_consumed: bool,
}

/// `PlayObject.GetAttackPowerHit(short wHitMode, int nPower, IActor targetObject, ref bool canHit)`
/// 的逐行移植（`src/M2Server/Player/PlayObject.Attack.cs:579-627`；与 [`get_attack_power_hit`] 同一
/// 语义，输入/输出换成「攻击批 B」的 [`HitModeEffect`] / [`HitModeResult`]——不原地改入参，由调用方
/// 据 `*_consumed` 回写战斗态）。
///
/// - **目标非空支**（`:584-601`）：
///   - 模式 3 + `PowerHit`：`PowerHit=false; nPower += HitPlus; canHit=true`（`:586-590`）；
///   - 模式 7 + `FireHitSkill`：`FireHitSkill=false; LatestFireHitTick=now;
///     nPower=(ushort)(nPower+Round(nPower/100*HitDouble*10)); canHit=true`（`:591-596`）；
///   - 模式 9 + `TwinHitSkill`：同式，换 `TwinHitSkill` / `LatestTwinHitTick`（`:597-601`）。
/// - **目标为空支**（`:605-622`）：3 臂**同样** `nPower += HitPlus; canHit=true`（`:608-612`）；
///   7 / 9 只清标志 + 刷 tick，不改威力、不置 `canHit`。
///
/// 两个 `Latest*Tick` 不在本函数写（它没有时钟）：宿主在排水时按 `*_consumed` 刷会话戳
/// （10 s 再放门的起点），世界在结算点刷实体投影（到期的起点）。
///
/// `nPower / 100` 是**整除**、外层 `(ushort)` 截断 ⇒ 一律走 [`hit_double_power`]（卡
/// `openmir2-attack-battle-state` H4：此处旧写法是浮点除法且无截断，power=150 / HitDouble=8 得 270，
/// oracle 是 230；9 臂此前是死码所以没暴露）。
#[must_use]
pub fn apply_get_attack_power_hit(
    effect: HitModeEffect,
    n_power: i32,
    has_target: bool,
) -> (i32, HitModeResult) {
    let mut out = HitModeResult::default();
    let mut power = n_power;
    let hit_double = u16::from(effect.hit_double);
    match (effect.mode, has_target) {
        // 目标非空支（`:584-601`）。
        (3, true) if effect.power_hit => {
            out.power_hit_consumed = true;
            power += i32::from(effect.hit_plus);
            out.can_hit = true;
        }
        (7, true) if effect.fire_hit_skill => {
            out.fire_hit_consumed = true;
            power = hit_double_power(power, hit_double);
            out.can_hit = true;
        }
        (9, true) if effect.twin_hit_skill => {
            out.twin_hit_consumed = true;
            power = hit_double_power(power, hit_double);
            out.can_hit = true;
        }
        // 目标为空支（`:605-622`）。
        (3, false) if effect.power_hit => {
            out.power_hit_consumed = true;
            power += i32::from(effect.hit_plus);
            out.can_hit = true;
        }
        (7, false) if effect.fire_hit_skill => {
            out.fire_hit_consumed = true;
        }
        (9, false) if effect.twin_hit_skill => {
            out.twin_hit_consumed = true;
        }
        _ => {}
    }
    (power, out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttackOutcome {
    /// 攻击方原始攻击力（`GetBaseAttackPoewr` 的结果）
    pub power: i32,
    /// 命中判定的结果：`false` = 未命中（`nPower` 被归零）
    pub hit: bool,
    /// 护甲减免后的实际伤害（`GetHitStruckDamage` 之后）
    pub damage: u16,
    /// **卡 `openmir2-rm-refmessage-delay-layer`**：`_Attack` 传给
    /// `SendStruckDelayMsg(RM_REFMESSAGE, nPower, …)`（`BaseObject.Attack.cs:57`）的
    /// `nPower` —— `GetHitStruckDamage` **之后**、`StruckDamage` 倍率**之前**的值。
    ///
    /// `damage` 是倍率之后的最终掉血；两者在默认配置（倍率 10/10）相等，但非默认
    /// `WarrMon/WizardMon/TaosMon/MonHum` 下必须分开（oracle 的延时/自投消息都带 `nPower`）。
    pub struck_power: u16,
    /// 目标 HP 是否降到 0（本 tick 触发死亡）
    pub killed: bool,
    /// 结算后目标的 `WAbil.HP`（对拍逐行输出用）
    pub target_hp_after: u16,
}

/// `_Attack`（`BaseObject.Attack.cs:30`）——一次攻击的完整结算（攻方走 [`AttackPowerMode::Base`]）。
///
/// **RNG 消耗顺序**（与 C# 一致，勿改）：
/// 1. 攻击力：`GetAttackPower` → `Random(power+1)`（1 次）
/// 2. 命中判定：`RandomByte(target.SpeedPoint)` → `Random(SpeedPoint)`（1 次）
/// 3. 护甲：`Random(|ΔAC|+1)`，若 `nRnd>0` 再 `Random(nRnd)`（1~2 次）
pub fn attack(
    rng: &mut impl RandomSource,
    attacker: &mut EntitySpawn,
    target: &mut EntitySpawn,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
) -> AttackOutcome {
    attack_with(
        rng,
        attacker,
        target,
        last_hitter,
        config,
        AttackPowerMode::Base,
    )
}

/// [`attack`] 的带攻方口径版本（M3 战斗线：玩家攻方走 `PlayObject.GetAttackPower` override）。
///
/// 无组队注册表 ⇒ 等价于 [`attack_with_grouped`] 传空成员表。
pub fn attack_with(
    rng: &mut impl RandomSource,
    attacker: &mut EntitySpawn,
    target: &mut EntitySpawn,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
    power_mode: AttackPowerMode,
) -> AttackOutcome {
    attack_with_grouped(rng, attacker, target, last_hitter, config, power_mode, &[])
}

/// [`attack_with`] 的组队感知版本（M3⑦-实现 4）：`attacker_group_members` = 攻方所在组团长的成员表，
/// 供 `HAM_GROUP` 的 `IsGroupMember` 剔除用（见 [`is_proper_target_grouped`]）。
pub fn attack_with_grouped(
    rng: &mut impl RandomSource,
    attacker: &mut EntitySpawn,
    target: &mut EntitySpawn,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
    power_mode: AttackPowerMode,
    attacker_group_members: &[i32],
) -> AttackOutcome {
    attack_with_grouped_mode(
        rng,
        attacker,
        target,
        last_hitter,
        config,
        power_mode,
        attacker_group_members,
        HitModeEffect::default(),
        GuildRelation::NONE,
    )
    .0
}

/// [`attack_with_grouped`] 的**带战斗态**版本（攻击批 B）：在攻击力抽出之后、`_Attack` 之前
/// 插 `GetAttackPowerHit`（oracle `PlayObject.Attack.cs:73` 的求值位置），并回传 `canHit`。
#[allow(clippy::too_many_arguments)]
pub fn attack_with_grouped_mode(
    rng: &mut impl RandomSource,
    attacker: &mut EntitySpawn,
    target: &mut EntitySpawn,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
    power_mode: AttackPowerMode,
    attacker_group_members: &[i32],
    effect: HitModeEffect,
    guild: GuildRelation,
) -> (AttackOutcome, HitModeResult) {
    attack_with_grouped_mode_guild_master(
        rng,
        attacker,
        target,
        last_hitter,
        config,
        power_mode,
        attacker_group_members,
        effect,
        guild,
        MasterRelation::NONE,
    )
}

/// [`attack_with_grouped_mode`] 的**师徒感知**版本（卡 `openmir2-masterlist-friend-gate` B1）。
#[allow(clippy::too_many_arguments)]
pub fn attack_with_grouped_mode_guild_master(
    rng: &mut impl RandomSource,
    attacker: &mut EntitySpawn,
    target: &mut EntitySpawn,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
    power_mode: AttackPowerMode,
    attacker_group_members: &[i32],
    effect: HitModeEffect,
    guild: GuildRelation,
    master: MasterRelation,
) -> (AttackOutcome, HitModeResult) {
    let ph = attack_power_phase(rng, attacker, power_mode, effect);
    let (mut outcome, _hit) = attack_resolve_phase_guild_master(
        rng,
        attacker,
        target,
        ph.n_power,
        last_hitter,
        config,
        attacker_group_members,
        guild,
        master,
    );
    // `AttackOutcome.power` 语义 = `GetBaseAttackPoewr` 原值（C2 相拆分后由第一相带回）。
    outcome.power = ph.power;
    (outcome, ph.mode_result)
}

/// 一次攻击的**攻力相**（C2 三相拆分的第①相）：`GetBaseAttackPoewr` + `GetAttackPowerHit`
/// （oracle `PlayObject.Attack.cs:73`），不碰目标、不抽命中骰。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttackPowerPhase {
    /// `GetBaseAttackPoewr` 的原始结果（= `AttackOutcome.power` 的语义）。
    pub power: i32,
    /// `GetAttackPowerHit` 之后的攻力（C2 次级威力的输入 = oracle `nPower`）。
    pub n_power: i32,
    /// 战斗态消费结果（攻击批 B 段 1）。
    pub mode_result: HitModeResult,
}

/// C2 第①相：攻力抽 + `GetAttackPowerHit`（`PlayObject.Attack.cs:73`）。
#[must_use]
pub fn attack_power_phase(
    rng: &mut impl RandomSource,
    attacker: &EntitySpawn,
    power_mode: AttackPowerMode,
    effect: HitModeEffect,
) -> AttackPowerPhase {
    let power = match power_mode {
        AttackPowerMode::Base => apply_color_attack_power(
            get_base_attack_power(rng, attacker.dc),
            attacker.auto_change_color,
            attacker.auto_change_idx,
            attacker.fix_color,
            attacker.fix_color_idx,
        ),
        AttackPowerMode::Player {
            luck,
            power_rate,
            bo_power_item,
            power_item,
        } => get_base_attack_power_player(
            rng,
            attacker.dc,
            luck,
            power_rate,
            bo_power_item,
            power_item,
        ),
    };
    let (n_power, mode_result) = apply_get_attack_power_hit(effect, power, true);
    AttackPowerPhase {
        power,
        n_power,
        mode_result,
    }
}

/// C2 第②相：`_Attack`（`BaseObject.Attack.cs:30-37`）——`IsProperTarget` 门 + 主击命中骰 +
/// 减 AC 落血。语义与拆相前逐位相同（`attack_with_grouped_mode` 为直连薄封装）。
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn attack_resolve_phase(
    rng: &mut impl RandomSource,
    attacker: &EntitySpawn,
    target: &mut EntitySpawn,
    n_power: i32,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
    attacker_group_members: &[i32],
    guild: GuildRelation,
) -> (AttackOutcome, bool) {
    attack_resolve_phase_guild_master(
        rng,
        attacker,
        target,
        n_power,
        last_hitter,
        config,
        attacker_group_members,
        guild,
        MasterRelation::NONE,
    )
}

/// [`attack_resolve_phase`] 的**师徒感知**版本（卡 `openmir2-masterlist-friend-gate` B1）。
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn attack_resolve_phase_guild_master(
    rng: &mut impl RandomSource,
    attacker: &EntitySpawn,
    target: &mut EntitySpawn,
    n_power: i32,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
    attacker_group_members: &[i32],
    guild: GuildRelation,
    master: MasterRelation,
) -> (AttackOutcome, bool) {
    let mut n_power = n_power;
    let mut hit = false;
    if is_proper_target_grouped_direct_guild_master(
        attacker,
        target,
        attacker_group_members,
        guild,
        master,
    ) {
        // `if (targetObject.HitPoint > 0) { if (HitPoint < RandomByte(targetObject.SpeedPoint)) nPower = 0; }`
        if target.hit_point > 0 && attacker.hit_point < rng.random_byte(target.speed_point) {
            n_power = 0;
        } else {
            hit = true;
        }
    } else {
        n_power = 0;
    }
    let (damage, struck_power, killed) = if n_power > 0 {
        apply_struck_damage_detail(rng, attacker, target, n_power, last_hitter, config)
    } else {
        (0, 0, false)
    };
    (
        AttackOutcome {
            power: n_power, // 调用方用攻力相带出的 `power` 覆盖（薄封装与生产路径同）
            hit,
            damage,
            struck_power,
            killed,
            target_hp_after: target.hp,
        },
        hit,
    )
}

/// `PlayObject.AttackSuccess` 的虹魔吸血结果（`PlayObject.Attack.cs:230-239`）。
///
/// **oracle 怪癖（照抄，不修）**：`DamageHealth((ushort)-n20)` 在 C# 中是
/// `unchecked((ushort)(-n20)) = 65536 - n20`（正数），传给 `DamageHealth(int)` 后走“扣血”
/// 分支而非“回血”分支。`damage_health_arg` 即该正数实参；正常 HP 下会把攻方 HP 打到 0。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SuckupHealthOutcome {
    /// `SuckupEnemyHealth = n20`（`Convert.ToUInt16` 四舍六入五成双后的值）。
    pub n20: u16,
    /// `DamageHealth((ushort)-n20)` 传给 `DamageHealth(int)` 的实参（`65536 - n20`）。
    pub damage_health_arg: i32,
}

/// 虹魔吸血的计算段（`PlayObject.Attack.cs:230-239`；**不抽 RNG**）。
///
/// - `rate <= 0`：oracle 不进该 `if`（`SuckupEnemyHealth` 也不写）⇒ `None`；
/// - `SuckupEnemyHealth = nPower / 100.0 * rate`（double，C# 语义）；
/// - 仅当 `>= 2.0` 时 `Convert.ToUInt16`（.NET 默认 `ToEven` 舍入）并 `DamageHealth((ushort)-n20)`；
/// - 越界/NaN 时 C# `Convert.ToUInt16` 抛 `OverflowException`；Rust 侧 fail-closed 返回 `None`
///   （部署模板/玩家攻力范围不触发；不 panic、不伪造回血）。
#[must_use]
pub fn suckup_health_outcome(n_power: i32, rate: i32) -> Option<SuckupHealthOutcome> {
    if rate <= 0 {
        return None;
    }
    let suckup_enemy_health = f64::from(n_power) / 100.0 * f64::from(rate);
    // C# `if (SuckupEnemyHealth >= 2.0)`：NaN/小于 2.0 均不进入（显式 NaN 门避免 clippy 负比较改写）。
    if suckup_enemy_health.is_nan() || suckup_enemy_health < 2.0 {
        return None;
    }
    let rounded = suckup_enemy_health.round_ties_even();
    if !rounded.is_finite() || !(0.0..=65535.0).contains(&rounded) {
        return None;
    }
    let n20 = rounded as u16;
    // C# `(ushort)-n20`：负 int 显式转 ushort（unchecked）⇒ 65536 - n20。
    let damage_health_arg = i32::from((-(i32::from(n20))) as u16);
    Some(SuckupHealthOutcome {
        n20,
        damage_health_arg,
    })
}

/// [`attack_success_phase`] 的**带虹魔吸血参数**版本（卡 `openmir2-moxie-hongmo-sets-20261221`）：
/// 在毒门 + `Random(5)` 武器磨损之后追加 `AttackSuccess` 的虹魔吸血段（无 RNG）。
///
/// `n_power` 必须是 `AttackDir` 里 `GetAttackPowerHit` 之后的 `nPower`（护甲/命中前）；只要
/// `targetObject != null`（本函数仅在有目标攻击时调用）即参与，与命中/闪避无关（oracle 原样）。
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn attack_success_phase_with_suckup(
    rng: &mut impl RandomSource,
    power_mode: AttackPowerMode,
    attacker: &mut EntitySpawn,
    poison: Option<AttackPoisonState>,
    config: &CombatConfig,
    weapon_strong: u16,
    n_power: i32,
    suckup_enemy_health_rate: i32,
) -> (bool, Option<WeaponWearOutcome>, Option<SuckupHealthOutcome>) {
    let (mut poisoned, mut weapon_wear) = (false, None);
    let mut suckup = None;
    if matches!(power_mode, AttackPowerMode::Player { .. }) {
        // `if (!targetObject.UnParalysis && Paralysis && (Random(targetObject.AntiPoison +
        //  SystemShare.Config.AttackPosionRate) == 0))`（`PlayObject.Attack.cs:221`）——
        // `&&` 短路：两项门都过才抽。
        if let Some(p) = poison {
            if !p.un_paralysis
                && p.paralysis
                && rng.random_below(i32::from(p.anti_poison) + config.attack_poison_rate) == 0
            {
                poisoned = true;
            }
        }
        // `AttackSuccess(..., targetObject)`：目标非空 ⇒ 抽 `Random(5)`（`PlayObject.Attack.cs:225`）。
        weapon_wear =
            attack_success_weapon_wear_with_strong(rng, &mut attacker.use_items, weapon_strong);
        // `PlayObject.Attack.cs:230-239`：虹魔（无 RNG）。
        suckup = suckup_health_outcome(n_power, suckup_enemy_health_rate);
    }
    (poisoned, weapon_wear, suckup)
}

/// C2 第③相：`PlayObject.AttackSuccess`（`PlayObject.Attack.cs:215-225`）的攻击后置——
/// 毒门 `Random(AntiPoison + AttackPosionRate)` **先于** `Random(5)` 武器磨损；只对玩家攻方。
///
/// **接线约定（评审 A1）**：`attack_once_impl` 直连三相时，本相仍在其后执行——次级攻击插在
/// 第①相与第②相之间，但**不得**跳过本相（否则丢掉毒门与 `Random(5)` 两次取数）。
///
/// 以下为旧签名封装（不含虹魔吸血状态）；生产路径用 [`attack_success_phase_with_suckup`]。
#[must_use]
pub fn attack_success_phase(
    rng: &mut impl RandomSource,
    power_mode: AttackPowerMode,
    attacker: &mut EntitySpawn,
    poison: Option<AttackPoisonState>,
    config: &CombatConfig,
    weapon_strong: u16,
) -> (bool, Option<WeaponWearOutcome>) {
    let (poisoned, weapon_wear, _) = attack_success_phase_with_suckup(
        rng,
        power_mode,
        attacker,
        poison,
        config,
        weapon_strong,
        0,
        0,
    );
    (poisoned, weapon_wear)
}

/// `AttackDirect` 的命中骰取数点（`BaseObject.Attack.cs:75` 的 `RandomByte(SpeedPoint)`）。
///
/// **取数点留在 combat.rs**，供 `attack_rng_ledger.py` 的站点表归 attack 类（评审 A1）。
/// 半径与返回值都是 `u8`（`shared/src/rng.rs:349` 的 `random_byte`），`HitPoint` 也是 `u8`。
/// 次级命中 ⇔ `roll < HitPoint`（严格 `<`，无 `hit_point > 0` 门）；主击是
/// `roll ≤ HitPoint` 命中（另有 `target.HitPoint > 0` 前置门）——两者只在 `roll == HitPoint` 处不同。
#[must_use]
pub fn attack_direct_roll(rng: &mut impl RandomSource, speed_point: u8) -> u8 {
    rng.random_byte(speed_point)
}

// ---- C2 次级攻击（oracle `SkillAttackDamage`，`PlayObject.Attack.cs:140-198`） ----

/// `MagicConst.SKILL_ERGUM`（刺杀；`MagicConst.cs:52`）。
pub const SKILL_ERGUM: u16 = 12;
/// `MagicConst.SKILL_BANWOL`（半月弯刀；`MagicConst.cs:104`）。
pub const SKILL_BANWOL: u16 = 25;
/// `MagicConst.SKILL_CROSSMOON`（日闪/逐日；`MagicConst.cs:159`）。
pub const SKILL_CROSSMOON: u16 = 34;

/// `SystemShare.Config.WideAttack`（`GameSvrConf.cs:1330`；oracle 不可配置）——半月三格偏移。
pub const SECONDARY_WIDE_DIRS: [u8; 3] = [7, 1, 2];
/// `SystemShare.Config.CrsAttack`（`GameSvrConf.cs:1331`）——逐日七格偏移。
pub const SECONDARY_CRS_DIRS: [u8; 7] = [7, 1, 2, 3, 4, 5, 6];

/// `SkillAttackDamage` 的 `nSecPwr` 纯函数（含模式 4 的 `SwordLongPowerRate`）。
///
/// - 模式 4：`Round(nPower / (TrainLv + 2.0) * (Level + 2.0))`，再 `Round(* rate / 100.0)`
///   （`BaseObject.Attack.cs:98`，乘点在**寻位之前**，无 RNG）；
/// - 模式 5 / 8：`Round(nPower / (TrainLv + 10.0) * (Level + 2.0))`；
/// - 其余（含模式 12，本骨架按不可达不建模）：0。
#[must_use]
pub fn secondary_power(mode: i16, n_power: i32, train_lv: u8, level: u8, rate: i32) -> i32 {
    let (den, mul) = match mode {
        4 => (f64::from(train_lv) + 2.0, f64::from(level) + 2.0),
        5 | 8 => (f64::from(train_lv) + 10.0, f64::from(level) + 2.0),
        _ => return 0,
    };
    let base = hutil::round(f64::from(n_power) / den * mul);
    if mode == 4 {
        hutil::round(f64::from(base) * f64::from(rate) / 100.0)
    } else {
        base
    }
}

/// `StruckDamage` + `DamageHealth` 的伤害落体（`attack_with_grouped` 与 MB-3 的
/// `HitMagAttackTarget`/`ArcherGuard.AttackTarger` 共用）。
///
/// **取数次序（oracle 同序，勿改）**：`GetHitStruckDamage`（AC 骰 1~2 抽）→ `StruckDamage`
/// 倍率 → `PlayObject.StruckDamage` 的耐久磨损（玩家目标：`Random(10)` + 逐格 `Random(8)`）。
/// 返回 `(damage, killed)`；`damage == 0` ⇒ 调用方不得 `SendStruckDelayMsg`。
pub fn apply_struck_damage(
    rng: &mut impl RandomSource,
    attacker: &EntitySpawn,
    target: &mut EntitySpawn,
    n_power: i32,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
) -> (u16, bool) {
    let (damage, _struck_power, killed) =
        apply_struck_damage_detail(rng, attacker, target, n_power, last_hitter, config);
    (damage, killed)
}

/// [`apply_struck_damage`] 的**三段**版本：额外返回 `GetHitStruckDamage` 之后、倍率之前的
/// `nPower`（= `_Attack` 传给 `SendStruckDelayMsg` 的值，见
/// [`AttackOutcome::struck_power`]）。取数次序与两段版逐字相同。
pub fn apply_struck_damage_detail(
    rng: &mut impl RandomSource,
    attacker: &EntitySpawn,
    target: &mut EntitySpawn,
    n_power: i32,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
) -> (u16, u16, bool) {
    let reduced = get_hit_struck_damage(rng, target, attacker, n_power);
    if reduced == 0 {
        return (0, 0, false);
    }
    let (damage, killed) =
        struck_damage_apply(rng, target, i32::from(reduced), last_hitter, config);
    (damage, reduced, killed)
}

/// [`apply_struck_damage`] 的「已过 `GetHitStruckDamage`」半边：MB-3 的
/// `GasAttackMonster.GasAttack`（`GetMagStruckDamage` 之后 `StruckDamage`）与
/// `ScultureKingMonster.Attack`（两段之和）需要在**不同的减伤入口**之后复用同一段
/// `StruckDamage`/`DamageHealth`。
///
/// `reduced` = 已减伤后的伤害（oracle 调用点里就是 `GetHitStruckDamage`/
/// `GetMagStruckDamage` 的返回值之和）；`reduced <= 0` ⇒ 调用方不得调用（oracle 有 `> 0` 门）。
pub fn struck_damage_apply(
    rng: &mut impl RandomSource,
    target: &mut EntitySpawn,
    reduced: i32,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
) -> (u16, bool) {
    if reduced <= 0 {
        return (0, false);
    }
    // `StruckDamage`：职业对怪倍率 / 主从对人倍率，然后 `DamageHealth`
    let per10 = struck_damage_multiplier(
        target,
        last_hitter,
        config.warr_mon,
        config.wizard_mon,
        config.taos_mon,
        config.mon_hum,
    );
    let final_damage = (reduced * per10 / 10).max(0) as u16;
    if i32::from(target.hp) - i32::from(final_damage) > 0 {
        target.hp -= final_damage;
    } else {
        target.hp = 0;
    }
    let killed = target.hp == 0;
    // `PlayObject.StruckDamage`（`PlayObject.cs:2954`）在 `base.StruckDamage` 之后的作用：
    //   1. `:2957` **无条件**抽一次 `Random(10)`（护甲耐久磨损点数 `nDam = Random(10)+5`）；
    //   2. `:2965-2996` 衣服位（`UseItems[ItemLocation.Dress=0]`）特判——**不抽数**，只扣耐久，
    //      但破零会先清 `Index`（`:2982`），使逐格循环跳过该格的 `Random(8)`；
    //   3. `:2998-3039` 逐格循环：`Index > 0`（已装备）的每格**各抽一次 `Random(8)`**。
    // 玩家目标走这个 override，怪物走 `BaseObject.StruckDamage`（无随机数）。
    // 漏掉任一条都会让同种子跨侧取数账本从第一次命中起整体错位。
    let target_race = target.race;
    let outcome = struck_damage_durability_outcome(rng, &mut target.use_items, target_race);
    if !outcome.frames.is_empty() || outcome.recalc {
        target
            .pending_struck_durability
            .push(StruckDurabilityEvent {
                actor_id: target.id,
                frames: outcome.frames,
                recalc: outcome.recalc,
                items_after: outcome.items_after,
            });
    }
    (final_damage, killed)
}

/// `PlayObject.AttackSuccess`（`PlayObject.Attack.cs:215`）里与**取数**有关的那一部分。
///
/// oracle 的 `PlayObject.AttackDir` 在 `_Attack`（+`SendAttackMsg`，无取数）之后调
/// `AttackSuccess(wHitMode, nPower, canHit, attackTarget)`（`:77`）；只要 `attackTarget != null`
/// 就**无条件**抽一次 `Random(5)`（`:225` `nWeaponDamage = (ushort)(Random(5) + 2 - AddAbil.WeaponStrong)`）
/// —— 记录站点是 `PlayObject.AttackSuccess@PlayObject.Attack.cs:223`。
///
/// **命中/躲闪都抽**（`AttackSuccess` 在 `_Attack` 返回后无条件调用，不看 `canHit`/`nPower`）。
/// 漏掉这一次会让跨侧取数账本从**第一击**起整体错位（C# 每次有目标的攻击都多 1 抽）。
///
/// 其余 `AttackSuccess` 取数都依赖运行态（`Paralysis` / `SuckupEnemyHealthRate` / `MagicArr`）。
/// **登记订正 1（独立复验 2026-10-17）**——原文写「`:221` … 未建模」与「`:254/:261`」两处**已陈旧**
/// （`:221` 本片已建模；`:261` 行号有漂）。按现况如实登记（见模块头），不做静默降级：
/// - **`:221` 麻痹门** `Random(targetObject.AntiPoison + Config.AttackPosionRate)`：**本片已建模**——
///   [`attack_dir_grouped_poison`] 在 `poison = Some(..)` 且 `!UnParalysis && Paralysis` 时插一次抽取
///   并回 `poisoned`；**`poison = None` ⇒ 不抽**。故 [`attack_dir_grouped`]（恒传 `None`）与
///   `attack_with` / `World::attack_once` 等**不传运行态的入口仍不抽**（与旧口径逐取数等价）。
/// - **`:246` / `:254` 技能熟练度** `CheckSkillProficiency(M2Share.RandomNumber.Random(3) + 1, …)`
///   （`SKILL_ILKWANG` 支 `:246`、`SKILL_YEDO` 支 `:254`；原注的 `:254/:261` 订正为 `:246`/`:254`）；
/// - **`:364` / `:375` / `:388` / `:1207`** 亦有 `TrainSkill(MagicArr[…], Random(3) + 1)`（`wHitMode`
///   尾与另一处命中尾）。
///   以上技能熟练度支都要求对应 `MagicArr` 槽非 null（本骨架无 `MagicArr` / `UserMagic[]` 面）
///   ⇒ **未建模**，维持登记。
///
/// 返回值 = 未扣 `WeaponStrong` 的裸值；消费点见 [`attack_success_weapon_wear`]（不二次抽数）。
#[must_use]
pub fn attack_success_weapon_damage(rng: &mut impl RandomSource) -> u16 {
    (rng.random_below(5) + 2) as u16
}

/// `PlayObject.AttackDir(targetObject, wHitMode, nDir)`（`PlayObject.Attack.cs:25`）的**玩家版**
/// 完整取数口径：`GetAttackPowerHit(GetBaseAttackPoewr(), ...)` → `AttackDir(..., nPower)`（= `_Attack`）
/// → `SendAttackMsg`（无取数）→ `AttackSuccess`。
///
/// 与 [`attack_with`] 的区别**只在末尾**多一次 [`attack_success_weapon_damage`]（`AttackSuccess` 的
/// `Random(5)`；`Race == Play` 攻方有目标时必有）。
///
/// **不能**把它并进 [`attack_with`]：`combat-probe` 的真身向量是直接调 `GetBaseAttackPoewr` +
/// `_Attack`（**不含** `AttackSuccess`）产出的，[`attack_with`] 必须与那份向量逐字段对得上；
/// 这里按 oracle 的结构把「攻击入口」补全。
///
/// 按攻方 `Race` 自动选 `AttackPowerMode`（oracle 的虚调用分派，见 [`AttackPowerMode::for_attacker`]）；
/// `AttackSuccess` 只在玩家攻方（`Race == Play`）追加——oracle 里它是 `PlayObject` 的私有方法，
/// 怪物/召唤物的 `BaseObject` 攻击路径不调它。
pub fn attack_dir(
    rng: &mut impl RandomSource,
    attacker: &mut EntitySpawn,
    target: &mut EntitySpawn,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
) -> AttackOutcome {
    attack_dir_grouped(rng, attacker, target, last_hitter, config, &[])
}

/// [`attack_dir`] 的组队感知版本（M3⑦-实现 4）：`attacker_group_members` 供 `HAM_GROUP` 的
/// `IsGroupMember` 剔除用（`PlayObject.Attack.cs:667-673`）；其余口径与 [`attack_dir`] 相同。
pub fn attack_dir_grouped(
    rng: &mut impl RandomSource,
    attacker: &mut EntitySpawn,
    target: &mut EntitySpawn,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
    attacker_group_members: &[i32],
) -> AttackOutcome {
    attack_dir_grouped_poison(
        rng,
        attacker,
        target,
        last_hitter,
        config,
        attacker_group_members,
        None,
    )
    .0
}

/// `PlayObject.AttackSuccess`（`PlayObject.Attack.cs:215-225`）的**攻击命中中毒门**运行态：
/// `:221` 的 `!targetObject.UnParalysis && Paralysis` 两项（`target.AntiPoison` 与
/// `Config.AttackPosionRate` 由 [`attack_dir_grouped_poison`] 的其余入参给出）。
///
/// oracle 里 `Paralysis` 是 `PlayObject` 的属性（`PlayObject.cs:474`；`PlayObject.cs:2238` 由
/// `RING_MAKESTONE_ITEM` 戒指置位），`UnParalysis`/`AntiPoison` 是 `BaseObject` 的属性
/// （`BaseObject.cs:85/109`）。本片把这组**攻/守双方**的写实放进
/// [`crate::world::World::attack_poison`]（与 `World::buffs` 同为「按 actor id 挂世界侧」的表），
/// 由宿主 `bins/game-svr` 在攻击派发前灌入（见 [`crate::world::World::set_attack_poison`]）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AttackPoisonState {
    /// `PlayObject.Paralysis`（攻方麻痹戒指）。
    pub paralysis: bool,
    /// `BaseObject.UnParalysis`（守方免疫石化）。
    pub un_paralysis: bool,
    /// `BaseObject.AntiPoison`（守方抗毒）。
    pub anti_poison: u16,
}

/// [`attack_dir_grouped`] 的**中毒门感知**版本（本片 `buff-producer-wiring` 新增）。
/// 与 [`attack_dir_grouped`] 的差别**只在末尾的取数插入位置**：oracle `AttackSuccess` 里
/// `:221-224` 的麻痹中毒门（`Random(target.AntiPoison + Config.AttackPosionRate) == 0` ⇒
/// `targetObject.MakePosion(PoisonState.STONE, Config.AttackPosionTime, 0)`）**先于** `:225` 的
/// `Random(5)`。本函数按此序插入抽取，回「是否中毒」与武器磨损（[`WeaponWearOutcome`]）。
///
/// **短路口径照 oracle**：`!targetObject.UnParalysis && Paralysis && (Random(...) == 0)`——
/// `UnParalysis` 或 `!Paralysis` 时**不抽**（C# 的 `&&` 短路）；只有两项都过才抽一次。`poison`
/// 传 `None`（buff 关 / 无该 actor 的运行态）⇒ 与 [`attack_dir_grouped`] **逐取数等价**（不抽）。
/// 只对**玩家攻方**（`AttackPowerMode::Player`）生效——`AttackSuccess` 是 `PlayObject` 的私有方法，
/// 怪物/召唤物的 `BaseObject` 攻击路径不调它（见 [`attack_dir`] 注释）。
#[allow(clippy::too_many_arguments)] // 8 个实参 = oracle `AttackSuccess` 的同名/同序概念 + `weapon_strong`
pub fn attack_dir_grouped_poison_ws(
    rng: &mut impl RandomSource,
    attacker: &mut EntitySpawn,
    target: &mut EntitySpawn,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
    attacker_group_members: &[i32],
    poison: Option<AttackPoisonState>,
    weapon_strong: u16,
) -> (AttackOutcome, bool, Option<WeaponWearOutcome>) {
    let (outcome, poisoned, wear, _mode) = attack_dir_grouped_poison_ws_mode(
        rng,
        attacker,
        target,
        last_hitter,
        config,
        attacker_group_members,
        poison,
        weapon_strong,
        HitModeEffect::default(),
        GuildRelation::NONE,
    );
    (outcome, poisoned, wear)
}

/// [`attack_dir_grouped_poison_ws`] 的**带战斗态**版本（攻击批 B 段 1）：把 `GetAttackPowerHit`
/// 的加成/消费透传给 [`attack_with_grouped_mode`]，并把 `canHit` 一并回传。
#[allow(clippy::too_many_arguments)]
pub fn attack_dir_grouped_poison_ws_mode(
    rng: &mut impl RandomSource,
    attacker: &mut EntitySpawn,
    target: &mut EntitySpawn,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
    attacker_group_members: &[i32],
    poison: Option<AttackPoisonState>,
    weapon_strong: u16,
    effect: HitModeEffect,
    guild: GuildRelation,
) -> (
    AttackOutcome,
    bool,
    Option<WeaponWearOutcome>,
    HitModeResult,
) {
    attack_dir_grouped_poison_ws_mode_guild_master(
        rng,
        attacker,
        target,
        last_hitter,
        config,
        attacker_group_members,
        poison,
        weapon_strong,
        effect,
        guild,
        MasterRelation::NONE,
    )
}

/// [`attack_dir_grouped_poison_ws_mode`] 的**师徒感知**版本（卡 `openmir2-masterlist-friend-gate` B1）。
#[allow(clippy::too_many_arguments)]
pub fn attack_dir_grouped_poison_ws_mode_guild_master(
    rng: &mut impl RandomSource,
    attacker: &mut EntitySpawn,
    target: &mut EntitySpawn,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
    attacker_group_members: &[i32],
    poison: Option<AttackPoisonState>,
    weapon_strong: u16,
    effect: HitModeEffect,
    guild: GuildRelation,
    master: MasterRelation,
) -> (
    AttackOutcome,
    bool,
    Option<WeaponWearOutcome>,
    HitModeResult,
) {
    let mode = AttackPowerMode::for_attacker(attacker);
    let (outcome, mode_result) = attack_with_grouped_mode_guild_master(
        rng,
        attacker,
        target,
        last_hitter,
        config,
        mode,
        attacker_group_members,
        effect,
        guild,
        master,
    );
    let (poisoned, weapon_wear) =
        attack_success_phase(rng, mode, attacker, poison, config, weapon_strong);
    (outcome, poisoned, weapon_wear, mode_result)
}

/// [`attack_dir_grouped_poison_ws`] 的**薄包装**：`WeaponStrong` 缺省 0（与建模前逐取数/逐字节等价）。
///
/// 卡 `openmir2-ability-weaponstrong`（tier=R）：带 `WeaponStrong` 的实现**原地**改名为 `_ws` 并在
/// 参数行末尾加 `weapon_strong`，使函数体（含毒门 `random_below` 的物理行）**不移动**——RNG 账本
/// canonical 站点（`attack_rng_ledger.py` 现读源码钉住的 `combat.rs:1260`）因此逐字节不变。
/// 生产路径走 [`crate::world::World::attack_once`] → `_ws`（宿主经
/// [`crate::world::World::set_attack_weapon_strong`] 灌入）；本包装只保留历史签名给
/// [`attack_dir_grouped`] 与无 `WeaponStrong` 的调用方。
#[must_use]
pub fn attack_dir_grouped_poison(
    rng: &mut impl RandomSource,
    attacker: &mut EntitySpawn,
    target: &mut EntitySpawn,
    last_hitter: Option<LastHitter>,
    config: &CombatConfig,
    attacker_group_members: &[i32],
    poison: Option<AttackPoisonState>,
) -> (AttackOutcome, bool, Option<WeaponWearOutcome>) {
    attack_dir_grouped_poison_ws(
        rng,
        attacker,
        target,
        last_hitter,
        config,
        attacker_group_members,
        poison,
        0,
    )
}

/// 无目标挥砍（`PlayObject.AttackDir(targetObject = null)`）的**唯一**取数：攻击力。
///
/// oracle 在取目标之前先算 `GetBaseAttackPoewr()`（`PlayObject.Attack.cs:73`），所以即使
/// 前方格无目标也照抽（玩家 `Luck <= 0` 时 2 抽）。之后 `_Attack(null)` 与
/// `AttackSuccess(…, null)` 都立刻返回 ⇒ 无其它取数。供 [`crate::world::World::attack_swing`] 与
/// 单测（`CountingRng`）共用。
pub fn swing_power(rng: &mut impl RandomSource, dc: i32, mode: AttackPowerMode) -> i32 {
    match mode {
        AttackPowerMode::Base => get_base_attack_power(rng, dc),
        AttackPowerMode::Player {
            luck,
            power_rate,
            bo_power_item,
            power_item,
        } => get_base_attack_power_player(rng, dc, luck, power_rate, bo_power_item, power_item),
    }
}

/// 战斗相关配置（默认值 = `GameSvrConf` 初值；现网 Server.conf 未改动时即为默认）。
#[derive(Clone, Copy, Debug)]
pub struct CombatConfig {
    pub warr_mon: i32,
    pub wizard_mon: i32,
    pub taos_mon: i32,
    pub mon_hum: i32,
    pub high_level_kill_mon_fix_exp: bool,
    pub kill_mon_exp_multiple: i32,
    pub mn_kill_mon_exp_multiple: i32,
    /// `SystemShare.Config.AttackPosionRate`（`GameSvrConf.cs:796/1723` 缺省 5；
    /// `ServerConf.cs:501` 读 `[Setup] AttackPosionRate`）——玩家攻击命中中毒门的抽样上界
    /// （`PlayObject.Attack.cs:221` 的 `Random(target.AntiPoison + AttackPosionRate) == 0`）。
    pub attack_poison_rate: i32,
    /// `SystemShare.Config.AttackPosionTime`（`GameSvrConf.cs:800/1724` 缺省 5）——命中中毒时
    /// 石化毒（`PoisonState.STONE`）的 `nTime` 取 `AttackPosionTime`（`PlayObject.Attack.cs:223`）。
    pub attack_poison_time: i32,
    /// `[Setup] SwordLongPowerRate`（oracle `ServerConf.cs:547`；`GameSvrConf` 源码缺省 `100`）——
    /// 刺杀（模式 4）次级威力的倍率：`nSecPwr = Round(nSecPwr * rate / 100.0)`
    /// （`BaseObject.Attack.cs:98`，`SwordLongAttack` 内、**寻位之前**）。现网部署件 = `110`。
    pub sword_long_power_rate: i32,
}

impl Default for CombatConfig {
    fn default() -> Self {
        CombatConfig {
            warr_mon: 10,
            wizard_mon: 10,
            taos_mon: 10,
            mon_hum: 10,
            high_level_kill_mon_fix_exp: true, // 现网 Exps.conf: HighLevelKillMonFixExp=1
            kill_mon_exp_multiple: 1,
            mn_kill_mon_exp_multiple: 1,
            attack_poison_rate: 5,      // GameSvrConf.cs:1723
            attack_poison_time: 5,      // GameSvrConf.cs:1724
            sword_long_power_rate: 100, // R4-a：源码缺省 1.0 倍；现网 110 由 Server.conf 注入
        }
    }
}

/// 掉落预算里的一件物品（`mon.ItemList` 的元素；`crates/formula` 的 `UserItem` 别名）。
pub type DropItem = UserItem;

/// 在**怪物生成时**预算掉落（`WorldServer.MonGen.cs:440` 的时机）——RNG 在这里消耗。
///
/// 返回 `(gold, items)`：gold 对应 `mon.Gold`，items 对应 `mon.ItemList`。
pub fn generate_drops<C: ItemCatalog>(
    rng: &mut impl RandomSource,
    drop_list: &[mir2_data::models::MonsterDropItem],
    catalog: &C,
    mon_random_add_value: i32,
    gold_name: &str,
    item_number: &ItemNumberCounter,
) -> (i32, Vec<UserItem>) {
    let out = mon_get_random_items(
        drop_list,
        catalog,
        rng,
        mon_random_add_value,
        gold_name,
        item_number,
    );
    (out.gold, out.items)
}

/// 死亡时的经验结算（`BaseObject.cs:2429 KillFunc` → `PlayObject.cs:1632 KillTargetTrigger` +
/// `PlayObject.Base.cs:129 WinExp` + `:149 GetExp` 的子集）。
///
/// **调用口径（注意复刻 oracle 的原样调用）**：`KillTargetTrigger` 里是
/// `CalcGetExp(WAbil.Level /*玩家自己的等级*/, fightExp)`，而 `CalcGetExp` 内部又拿
/// `WAbil.Level` 与入参 `nLevel` 比——入参就是自己等级 ⇒ `L < L + 10` 恒真 ⇒
/// **击杀经验不按等级差衰减**（哪怕 `HighLevelKillMonFixExp = false`）。
/// 所以这里 `n_level` 传的是**击杀者自己的等级**，不是怪物等级（照抄 oracle，包括这个无效分支）。
///
/// 返回 `(获得经验, 是否进入升级块, 升级后等级)`。
///
/// 第 2 项口径：oracle `GetExp`（`PlayObject.Base.cs:149-165`）里 `Abil.Level++` 受
/// `Abil.Level < MAXUPLEVEL(255)` 门控，但**只要** `Abil.Exp >= Abil.MaxExp` 就进该块，
/// 块内 `HasLevelUp`/`AddBodyLuck(100)`/`IncHealthSpell(2000,2000)` **无条件**执行 ⇒ 宿主用
/// 这一位决定是否出 `SM_LEVELUP(45)`/`SM_ABILITY(52)`/`SM_SUBABILITY(752)`/`SM_HEALTHSPELLCHANGED(53)`。
pub fn award_kill_exp(
    killer: &mut EntitySpawn,
    mon_exp: i32,
    need_exps: &[i32],
    config: &CombatConfig,
    map_exp_rate: Option<i32>,
) -> (i32, bool, u8) {
    // KillTargetTrigger: monsterExp = CalcGetExp(WAbil.Level, fightExp)
    let monster_exp = calc_get_exp(
        i32::from(killer.level),
        i32::from(killer.level), // 入参即自己等级（oracle 原样）
        mon_exp,
        config.high_level_kill_mon_fix_exp,
    );
    win_exp(killer, monster_exp, need_exps, config, map_exp_rate)
}

/// `PlayObject.WinExp(int dwExp)`（`PlayObject.Base.cs:129-147`）+ `GetExp`（`:149-165`）
/// 的乘法 + 升级段（M3⑦-实现 4 从 [`award_kill_exp`] 拆出，供组队分配逐成员调用）。
///
/// 入参 `dw_exp` = **乘倍率之前**的值（oracle `GainExp` 传给每个成员的
/// `HUtil32.Round(dwExp/n)` 就是原值；`KillTargetTrigger` 传给 `GainExp` 的是
/// `CalcGetExp` 的结果）。返回 `(乘完倍率后的实际加值, 是否进升级块, 升级后等级)`。
pub fn win_exp(
    killer: &mut EntitySpawn,
    dw_exp: i32,
    need_exps: &[i32],
    config: &CombatConfig,
    map_exp_rate: Option<i32>,
) -> (i32, bool, u8) {
    // WinExp：等级超过 LimitExpLevel 时给固定值（本骨架 LimitExpLevel=1000，实际不触发）
    let mut dw_exp = dw_exp;
    if dw_exp > 0 {
        dw_exp *= config.kill_mon_exp_multiple;
        dw_exp *= config.mn_kill_mon_exp_multiple;
        // **PL-3 / P27**：`KillMonExpRate` 是 **per-player** 字段（`PlayObject.cs:720`），
        // 不再是全局 `CombatConfig` 字段——组队时每个成员各读自己的值（oracle `GainExp`
        // 对每个成员调各自的 `WinExp`）。`rate == 100` 时与旧公式逐字节相同。
        dw_exp = hutil::round(f64::from(killer.kill_mon_exp_rate) / 100.0 * f64::from(dw_exp));
        // `Envir.Flag.boEXPRATE` ⇒ 地图级经验倍率（`PlayObject.Base.cs:143-146`）。
        // `map_exp_rate = Some(rate)` 对应 `boEXPRATE==true` 时的 `Envir.Flag.ExpRate`。
        if let Some(rate) = map_exp_rate {
            dw_exp = hutil::round(f64::from(rate) / 100.0 * f64::from(dw_exp));
        }
    }
    get_exp_raw(killer, dw_exp, need_exps)
}

/// `PlayObject.GetExp(int dwExp)`（`PlayObject.Base.cs:149-166`）的**裸加经验**段。
///
/// **P31（`SETAUTOGETEXP`）的唯一入口**：oracle 的 `PlayObject.Message.cs:743` 是
/// `GetExp(AutoGetExpPoint)`——**不经** `WinExp`，所以这里**不得**乘 `KillMonExpMultiple` /
/// `MNKillMonExpMultiple` / `KillMonExpRate` / 地图 `ExpRate`，也**不得**过 `CalcGetExp`
/// 或组队均分（那些都在 [`win_exp`] / [`award_kill_exp`] 里）。逐行：
///
/// ```text
/// Abil.Exp += dwExp;
/// AddBodyLuck(dwExp * 0.002);            // 世界层不建模，宿主按 exp_awards 补
/// SendMsg(RM_WINEXP, 0, dwExp, 0, 0);    // 宿主按 exp_awards 出 44
/// if (Abil.Exp >= Abil.MaxExp) {
///     Abil.Exp -= Abil.MaxExp;
///     if (Abil.Level < MAXUPLEVEL) Abil.Level++;
///     HasLevelUp(Abil.Level - 1);
///     AddBodyLuck(100);                  // 宿主补
///     IncHealthSpell(2000, 2000);        // 宿主升级链补
/// }
/// ```
///
/// 返回 `(本次加值, 是否进入升级块, 升级后等级)`——`leveled` 是**进块**而非「等级真的 +1」
/// （255 级时 `Level++` 被门挡住，但块内 `HasLevelUp`/`IncHealthSpell` 仍无条件执行）。
pub fn get_exp_raw(entity: &mut EntitySpawn, dw_exp: i32, need_exps: &[i32]) -> (i32, bool, u8) {
    entity.exp += dw_exp;
    let leveled = entity.exp >= entity.max_exp;
    if leveled {
        entity.exp -= entity.max_exp;
        // oracle：`if (Abil.Level < MessageSettings.MAXUPLEVEL) Abil.Level++;`
        // （`MAXUPLEVEL = byte.MaxValue = 255`，`MessageSettings.cs:7`）⇒ u8 饱和自增。
        entity.level = entity.level.saturating_add(1);
        entity.max_exp = get_level_exp(need_exps, 255, i32::from(entity.level));
    }
    (dw_exp, leveled, entity.level)
}

/// 生成怪物所需的行数据（`monsters` 表子集 + 位置）。
#[derive(Clone, Copy, Debug)]
pub struct MonsterRow<'a> {
    pub id: i32,
    pub name: &'a str,
    pub x: i32,
    pub y: i32,
    pub level: u8,
    pub exp: i32,
    pub hp: u16,
    pub dc: u16,
    pub ac: u16,
    pub undead: u8,
    /// `HitPoint`（准确，命中判定的攻方一侧）——`BaseObject` 构造默认 5（`BaseObject.cs:386`）
    pub hit_point: u8,
    /// `SpeedPoint`（敏捷，命中判定的守方一侧）——`BaseObject` 构造默认 15（`BaseObject.cs:387`）
    pub speed_point: u8,
}

/// 由行数据构造怪物实体（数值语义与 `GameSvr/DB/MySqlDB.cs::LoadMonsterDB` 的产物一致）。
pub fn monster_from_row(row: MonsterRow<'_>) -> EntitySpawn {
    let mut e = crate::EntitySpawn::new(row.id, row.name, row.x, row.y);
    e.race = 80; // ActorRace.Monster
                 // `EntitySpawn::new` 是**玩家** ctor 等价物（`PlayObject.cs:899-901` 覆盖 `SearchTime=1000`）；
                 // 怪物这里还原非玩家缺省占位值，真实值由生成路径的 ctor 抽/`seed_from_spawn` 落定。
    e.ai.search_time = crate::entity::BASE_ANIMAL_SEARCH_TIME;
    e.level = row.level;
    e.mon_exp = row.exp;
    e.hp = row.hp;
    e.max_hp = row.hp;
    e.dc = i32::from(row.dc);
    e.ac = i32::from(row.ac);
    e.life_attrib = row.undead;
    e.hit_point = row.hit_point;
    e.speed_point = row.speed_point;
    e
}

/// 便于测试/对拍：把掉落物品落到地上的位置（`BaseObject.GetDropPosition` 的扫描顺序子集）。
///
/// C# 的扫描是 `for i in 0..nRange { for ii in -i..=i { for iii in -i..=i { (orgX+iii+1, orgY+ii+1) } } }`，
/// 选第一个"格内物品数 == 0"的格子；若都不空则退回"物品数最少"的格子（`n24/n28/n2C` 分支）。
/// 本骨架只实现前者（地图够空时与 C# 同解），后者留待 `Envir.ChFlag` 语义明确后补。
pub fn drop_position(
    is_free: impl Fn(i32, i32) -> bool,
    org_x: i32,
    org_y: i32,
    range: i32,
) -> Option<(i32, i32)> {
    for i in 0..range {
        for ii in -i..=i {
            for iii in -i..=i {
                let px = org_x + iii + 1;
                let py = org_y + ii + 1;
                if is_free(px, py) {
                    return Some((px, py));
                }
            }
        }
    }
    None
}

/// 物品目录（`ItemSystem` 子集）：掉落生成时需要按名查 `StdItem`。
pub use mir2_formula::drop::VecItemCatalog as ItemCatalogImpl;

/// 便捷：把 `Vec<StdItem>` 包成目录。
pub fn catalog(items: &[StdItem]) -> ItemCatalogImpl<'_> {
    ItemCatalogImpl { items }
}

// ---- 魔法/技能里的**攻击语义**取数（2026-10-17 从 `magic.rs` 等价搬入）--------------------
//
// 搬迁只移动文件位置：函数体 / 取数式 / 次序 / 门逐字不变；`crate::magic` 侧用
// `pub use crate::combat::{group_melee_damage, power_uenhancer};` 保持既有对外路径。
//
// 站点归组（`tests/parity/m3/rng-trace-probe/consumer_groups.tsv`）：这两个函数里的
// `random_below` **不是**近战攻击路径——C# 对侧分别在 `MagicManager.cs:623`（无极真气
// `Random(Level)`）与 `:957`（`MagGroupDeDing` 的 `Random(SpeedPoint)`），均不匹配
// `CSHARP_ATTACK_RE`。因此按**精确行**归 `magic_effect`，**不**加进 `RUST_ATTACK_RE`
// （加进去会让 `groups --no-attack` 把它们静默剔除，重现历史语义漂移）。
use crate::magic_effect::power_defence_area;
use mir2_data::models::MagicInfo;

/// 无极真气分支（`SKILL_UENHANCER = 36`；数据行名为「火焰冰」——oracle 按魔号分派，本实现照搬）：
/// `MagicManager.cs:625-626`。
///
/// `power = (ushort)(Level + 1 + Random(Level))`；
/// `time  = GetAttackPower(GetPower13(60) + Lo(SC) * 10, ΔSC + 1)`（与 [`power_defence_area`] 同式）。
/// 取数顺序：`Random(Level)` → time。
pub fn power_uenhancer(
    rng: &mut impl RandomSource,
    magic: &MagicInfo,
    level: u8,
    sc: i32,
    atk: AttackPowerMode,
) -> (i32, i32) {
    let power = i32::from(level) + 1 + rng.random_below(i32::from(level));
    let time = power_defence_area(rng, magic, level, sc, atk);
    (power, time)
}

/// `MagicManager.MagGroupDeDing`（函数起于 `MagicManager.cs:942`，逐目标结算体 `:956-963`）的**单目标**结算（39 `SKILL_GROUPDEDING`）。
///
/// 逐字照抄循环体（取数顺序勿改）：
/// 1. `nPower = playObject.GetAttackPower(LoByte(DC), HiByte(DC) - LoByte(DC))`
///    —— 注意与普攻 `GetBaseAttackPoewr` 不同：这里第二参**不做 sbyte 强转、也不 +1**；
/// 2. `if (Random(baseObject.SpeedPoint) >= playObject.HitPoint) nPower = 0;`
///    —— **无条件**抽一次 `Random(SpeedPoint)`（在攻击力之后）；
/// 3. `if (nPower > 0) nPower = baseObject.GetHitStruckDamage(playObject, nPower);`
///
/// 返回 `(闪避前的 power, 护甲减免后的 damage)`。
/// 遍历可见集 / `StruckDamage` 倍率 / `RM_DELAYMAGIC` 回帧由调用方承接（需地图与目标态）。
pub fn group_melee_damage(
    rng: &mut impl RandomSource,
    attacker: &EntitySpawn,
    target: &EntitySpawn,
    atk: AttackPowerMode,
) -> (i32, u16) {
    let dc_lo = i32::from(lo_byte(attacker.dc));
    let dc_diff = i32::from(hi_byte(attacker.dc)) - dc_lo;
    let mut power = atk_power(rng, dc_lo, dc_diff, atk);
    if rng.random_below(i32::from(target.speed_point)) >= i32::from(attacker.hit_point) {
        power = 0;
    }
    let damage = if power > 0 {
        get_hit_struck_damage(rng, target, attacker, power)
    } else {
        0
    };
    (power, damage)
}

/// 攻方攻击力口径（`GetAttackPower`）：`DoSpell` 的施法者是 `PlayObject`，
/// 走 `PlayObject.GetAttackPower` override（`PlayObject.cs:2909`）——**取数次数与 Base 版不同**
/// （`Luck == 0` 时多一次 `Random(10)`），因此不能拿 [`AttackPowerMode::Base`] 代替，
/// 否则当威力之后还有取数（如火墙的 `time`）时序列会错位。
pub(crate) fn atk_power(
    rng: &mut impl RandomSource,
    base: i32,
    range: i32,
    atk: AttackPowerMode,
) -> i32 {
    match atk {
        AttackPowerMode::Base => get_attack_power(rng, base, range),
        AttackPowerMode::Player {
            luck,
            power_rate,
            bo_power_item,
            power_item,
        } => get_attack_power_player(
            rng,
            base,
            range,
            luck,
            power_rate,
            bo_power_item,
            power_item,
        ),
    }
}

// ---- 卡 `openmir2-attack-weapon-wear-642`：`AttackSuccess` 的武器耐久磨损 ------------------

/// `AttackSuccess` 武器磨损的**下行帧**（按 oracle 的发帧序排列）。
///
/// 两条发点（`PlayObject.Attack.cs:1436-1470` 的 `DoDamageWeapon`）：
/// - `SendDelItems(UseItems[Weapon])`（`PlayObject.Base.cs:1648-1665`）——`SendSocket` **直发**
///   （不经消息队列）⇒ `SM_DELITEM(202)`，因此**先于**队列里的 `RM_DURACHANGE`；
/// - `SendMsg(RM_DURACHANGE, ItemLocation.Weapon, Dura, DuraMax, 0)`（`:1460` / `:1468`）——
///   进**自己**的优先级队列（`(byte)RM_DURACHANGE = 141`），由 `PlayObject.Message.cs:1803-1804`
///   `SendDefMessage(SM_DURACHANGE, nParam1, wParam, LoWord(nParam2), HiWord(nParam2))` 出
///   `SM_DURACHANGE(642)`：`Recog = Dura`、`Param = 槽位`、`Tag/Series = DuraMax`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WeaponWearFrame {
    /// `SendDelItems`（⇒ 202）：载荷是**破零瞬间**的槽快照（`Dura = 0`、`Index` 仍 > 0，
    /// `DuraMax`/`Desc`/`MakeIndex` 保留——`SendDelItems` 先于 `Index = 0` 执行）。
    DelItem { slot: UseItemSlot },
    /// `RM_DURACHANGE`（⇒ 642）。
    DuraChange { dura: u16, dura_max: u16, slot: u8 },
}

/// 一次 [`do_damage_weapon`] 的结算结果：**按发帧序**的帧序列（空 = 本次一帧不发）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WeaponWearOutcome {
    pub frames: Vec<WeaponWearFrame>,
}

/// 本 tick 的一次 `AttackSuccess` 武器磨损事件（按攻击结算序）。
///
/// `actor_id` = **攻击者**（`SendDelItems`/`SendMsg(this)` 都只投自己）；`frames` = 按其发帧序的
/// 下行帧（见 [`WeaponWearFrame`]）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeaponWearEvent {
    pub actor_id: i32,
    pub frames: Vec<WeaponWearFrame>,
}

/// `(ushort)(M2Share.RandomNumber.Random(5) + 2 - AddAbil.WeaponStrong)`（`PlayObject.Attack.cs:225`）
/// 的 **unchecked `ushort` 强转**语义。
///
/// 工程未开 `CheckForOverflowUnderflow`（`Directory.Build.targets` 未置 checked）⇒ 结果为负时
/// 回绕成**大正数**：`Random(5)+2 < WeaponStrong` 时 `nWeaponDamage` 极大，`DoDamageWeapon`
/// 于是按回绕后的值扣耐久（`Dura` 反而变大、且不破零）。
///
/// **不得**改成 `saturating_sub`：那会静默改掉 oracle 的分支（`nWeaponDamage == 0` ⇒ 不扣）。
#[must_use]
pub fn weapon_damage_with_strong(n_weapon_damage: u16, weapon_strong: u16) -> u16 {
    n_weapon_damage.wrapping_sub(weapon_strong)
}

/// `PlayObject.DoDamageWeapon(ushort nWeaponDamage)`（`PlayObject.Attack.cs:1436-1470`）的逐行等价物：
/// 扣武器耐久、破零清 `Index`，并给出按 oracle **发帧序**排列的下行帧。
///
/// 逐字复刻三处易错语义（**不是**「减到 0 就停」）：
///   1. `ushort nDura; nDura -= nWeaponDamage;` 是 **unchecked ushort 回绕**（同
///      [`wear_durability`]）⇒ `Dura < nWeaponDamage` 时结果是大正数，**不破零**；
///   2. `if (nDura <= 0)` 对 `ushort` 等价 `nDura == 0` ⇒ 只有**恰好扣到 0** 才破零；
///   3. 破零支发过一条 `RM_DURACHANGE` 之后**仍会**过尾部桶位检查
///      （`Math.Abs(nDura / 1.03) != nDuraPoint`，`nDuraPoint` 是**扣之前**的 `Round(Dura/1.03)`）
///      ⇒ 旧 `Dura` 不为 0 时同一击会**再发一条**同载荷的 642（连 oracle 的重复帧怪癖一起搬）。
///
/// 收件人：`SendDelItems` 与 `SendMsg(this)` 都只投**攻击者自己**。
pub fn do_damage_weapon(weapon: &mut UseItemSlot, n_weapon_damage: u16) -> WeaponWearOutcome {
    let mut frames = Vec::new();
    // `if (UseItems[ItemLocation.Weapon] == null || UseItems[ItemLocation.Weapon].Index <= 0) return;`
    // （`:1438-1441`）——`:226` 已判过一次，本函数照 oracle 再判一次。
    if weapon.index == 0 {
        return WeaponWearOutcome { frames };
    }
    // `int nDuraPoint = HUtil32.Round(nDura / 1.03);`（`:1446`）——**扣之前**的桶位。
    let n_dura_point = hutil::round(f64::from(weapon.dura) / 1.03);
    // `nDura -= nWeaponDamage;`（`:1447`）—— ushort 回绕减。
    let n_dura = weapon.dura.wrapping_sub(n_weapon_damage);
    if n_dura == 0 {
        // 破零支（`:1449-1461`）：`Dura = 0` → `SendDelItems` → `Index = 0` → `RM_DURACHANGE(0)`。
        weapon.dura = 0;
        frames.push(WeaponWearFrame::DelItem { slot: *weapon });
        weapon.index = 0;
        frames.push(WeaponWearFrame::DuraChange {
            dura: 0,
            dura_max: weapon.dura_max,
            slot: crate::world::ITEM_LOCATION_WEAPON as u8,
        });
    } else {
        weapon.dura = n_dura;
    }
    // `if (Math.Abs((nDura / 1.03)) != nDuraPoint) SendMsg(RM_DURACHANGE, …)`（`:1466-1469`）——
    // **两侧精度不对称，逐字照抄**：LHS 是**未取整**的 `double`（`nDura` 是 `ushort`，`/1.03`
    // 提升为 `double`；`nDura` 非负 ⇒ `Math.Abs` 是空操作），RHS `nDuraPoint` 是 `int`
    // （隐式提升为 `double` 后**精确**比较）。⇒ 只要这次磨损真的发生（`n_dura >= 1`），LHS 几乎
    // 恒为非整数 ⇒ 恒不等 ⇒ **必再发一条** `RM_DURACHANGE`；破零支局部 `nDura` 已置 0，故
    // `nDuraPoint != 0`（旧 `Dura >= 1`）时同样再发一条。
    //
    // **不得**把两侧都 `Round`（那是「语义修正」而非 oracle）：`d = 1` 时会有 1909 个 `before`
    // 值与 oracle 分歧（例 `before=52, d=1`：`51 / 1.03 = 49.514…`，而 `Round(52/1.03) = 50`
    // ⇒ **oracle 发、都 Round 的版本不发**）。见用例
    // `do_damage_weapon_tail_gate_is_unrounded_double_vs_int`（reviewer-6 `5ae805d9` I-1）。
    if f64::from(weapon.dura) / 1.03 != f64::from(n_dura_point) {
        frames.push(WeaponWearFrame::DuraChange {
            dura: weapon.dura,
            dura_max: weapon.dura_max,
            slot: crate::world::ITEM_LOCATION_WEAPON as u8,
        });
    }
    WeaponWearOutcome { frames }
}

/// `AttackSuccess` 的武器磨损结算，**生产口径**：`weapon_strong = 0`。
///
/// **登记 `T-266`**：oracle 的 `AddAbil.WeaponStrong`（`PlayObject.cs:4426/4566`，=
/// `clientItem.Item.SpecialPwr`，StdMode 5/6/24/26 且 `SpecialPwr ∈ 1..=10`）在本骨架的 ability
/// 层**未建模**（`PlayObject.cs:4424-4426` 的 `SpecialPwr` 赋值；注册见 ability.rs 文档注释），故生产路径传 0；`SpecialPwr = 0`
/// 的武器（现网绝大多数）逐次等价。算术本身用 [`attack_success_weapon_wear_with_strong`] 钉住。
///
/// 取数：**只**调 [`attack_success_weapon_damage`] 一次（`PlayObject.Attack.cs:225`），
/// 之后全是纯数值/写槽 ⇒ 不增加、不移动任何取数。
#[must_use]
pub fn attack_success_weapon_wear(
    rng: &mut impl RandomSource,
    items: &mut [UseItemSlot; USE_ITEM_SLOTS],
) -> Option<WeaponWearOutcome> {
    attack_success_weapon_wear_with_strong(rng, items, 0)
}

/// [`attack_success_weapon_wear`] 的**带 `WeaponStrong`** 版本（`(ushort)(Random(5) + 2 - WeaponStrong)`）。
///
/// 逐行：`:225` 抽一次 → `:226` 门 `(nWeaponDamage > 0) && (UseItems[Weapon] != null) &&
/// (UseItems[Weapon].Index > 0)` → `DoDamageWeapon(nWeaponDamage)`。
/// 门不过（`nWeaponDamage == 0` 或武器槽空）⇒ `None`，**不写槽、不发帧**。
#[must_use]
pub fn attack_success_weapon_wear_with_strong(
    rng: &mut impl RandomSource,
    items: &mut [UseItemSlot; USE_ITEM_SLOTS],
    weapon_strong: u16,
) -> Option<WeaponWearOutcome> {
    let n_weapon_damage =
        weapon_damage_with_strong(attack_success_weapon_damage(rng), weapon_strong);
    if n_weapon_damage > 0 && items[crate::world::ITEM_LOCATION_WEAPON].index > 0 {
        return Some(do_damage_weapon(
            &mut items[crate::world::ITEM_LOCATION_WEAPON],
            n_weapon_damage,
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::{ACTOR_RACE_MONSTER, ACTOR_RACE_PLAY};
    use mir2_shared::rng::{RandomNumber, RandomSource};

    /// `Animal` 构造期置真的 race 集合（`MonsterInfo`/各 ctor 的 oracle 事实）。
    #[test]
    fn animal_races_match_oracle_constructors() {
        for r in [51_u8, 52, 53, 82, 84, 85, 90] {
            assert!(race_is_animal(r), "race {r} 应为 Animal");
        }
        // 常见非动物怪：骷髅/神兽/钉耙猫/多钩猫/毒蜘蛛/半兽人等。
        for r in [80_u8, 81, 83, 101, 100, 10, 50, 0, 54] {
            assert!(!race_is_animal(r), "race {r} 不应为 Animal");
        }
    }

    // ================= 片 A-5（buff 生产者接线） =================

    /// 计数随机源：委托同种子 [`RandomNumber`]，记录每次 `random_below` 的入参（取数**次序 + 参数**）。
    struct CountingRng {
        inner: RandomNumber,
        below: Vec<i32>,
    }

    impl CountingRng {
        fn new(seed: i32) -> Self {
            Self {
                inner: RandomNumber::with_seed(seed),
                below: Vec::new(),
            }
        }
    }

    impl RandomSource for CountingRng {
        fn random(&mut self) -> i32 {
            self.inner.random()
        }
        fn random_below(&mut self, value: i32) -> i32 {
            self.below.push(value);
            self.inner.random_below(value)
        }
        fn random_range(&mut self, min_value: i32, max_value: i32) -> i32 {
            self.inner.random_range(min_value, max_value)
        }
        fn next_double(&mut self) -> f64 {
            self.inner.next_double()
        }
    }

    /// **A-5**：麻痹戒指的 `StdItem.Shape` 判定（`PlayObject.cs:2230-2239`）。
    #[test]
    fn paralysis_from_ring_shapes_matches_ring_shape() {
        assert!(paralysis_from_ring_shapes([
            Some(RING_MAKESTONE_ITEM),
            None
        ]));
        assert!(paralysis_from_ring_shapes([
            None,
            Some(RING_MAKESTONE_ITEM)
        ]));
        assert!(!paralysis_from_ring_shapes([None, Some(0)]));
        assert!(!paralysis_from_ring_shapes([None, None]));
        // 红检（变异牙）：把 `s == RING_MAKESTONE_ITEM` 改成恒 `true` ⇒ 上面两条 `!` 断言必红。
    }

    /// **卡 `openmir2-ability-weaponstrong`**：带 `WeaponStrong` 的入口**不改变抽取次数与顺序**——
    /// 同种子下与旧入口的 `random_below` 入参序列逐项相同；数值只影响磨损结果。
    #[test]
    fn weapon_strong_does_not_change_rng_draws() {
        use crate::entity::{ACTOR_RACE_MONSTER, ACTOR_RACE_PLAY};
        let cfg = CombatConfig::default();
        let mk = || {
            let mut a = crate::EntitySpawn::new(1, "a", 0, 0);
            a.race = ACTOR_RACE_PLAY;
            a.dc = 20;
            a.luck = 0;
            a.power_rate = 100;
            let mut t = crate::EntitySpawn::new(2, "t", 0, 0);
            t.race = ACTOR_RACE_MONSTER;
            t.hit_point = 0;
            t.speed_point = 10;
            t.hp = 100;
            t.max_hp = 100;
            (a, t)
        };
        let (mut a1, mut t1) = mk();
        let mut base = CountingRng::new(7);
        let _ = attack_dir_grouped_poison_ws(&mut base, &mut a1, &mut t1, None, &cfg, &[], None, 0);
        let (mut a2, mut t2) = mk();
        let mut ws = CountingRng::new(7);
        let _ = attack_dir_grouped_poison_ws(&mut ws, &mut a2, &mut t2, None, &cfg, &[], None, 9);
        assert_eq!(
            base.below, ws.below,
            "抽取入参序列必须逐项相同（同位置、同次数）"
        );
    }

    /// **A-5**：中毒门的抽取**插在** `AttackSuccess` 的 `Random(5)` **之前**（oracle `:221` < `:225`），
    /// 且 `&&` 短路（`UnParalysis` / `!Paralysis` ⇒ 不抽）。
    #[test]
    fn poison_gate_draws_before_weapon_damage_and_shortcircuits() {
        // `attack_poison_rate = 1` ⇒ `random_below(1)` 恒 0 ⇒ 门开时必中毒。
        let cfg = CombatConfig {
            attack_poison_rate: 1,
            attack_poison_time: 5,
            ..CombatConfig::default()
        };
        let mk_attacker = || {
            let mut e = crate::EntitySpawn::new(1, "a", 0, 0);
            e.race = ACTOR_RACE_PLAY;
            e.dc = 20;
            e.luck = 0;
            e.power_rate = 100;
            e
        };
        let mk_target = || {
            let mut e = crate::EntitySpawn::new(2, "t", 0, 0);
            e.race = ACTOR_RACE_MONSTER;
            e.hit_point = 0; // 命中门不抽
            e.speed_point = 10;
            e.hp = 100;
            e.max_hp = 100;
            e
        };
        let open = AttackPoisonState {
            paralysis: true,
            un_paralysis: false,
            anti_poison: 0,
        };

        let mut rng_open = CountingRng::new(7);
        let (_, poisoned, _) = attack_dir_grouped_poison(
            &mut rng_open,
            &mut mk_attacker(),
            &mut mk_target(),
            None,
            &cfg,
            &[],
            Some(open),
        );
        assert!(poisoned, "rate=1 ⇒ 中毒门必中");

        let mut rng_none = CountingRng::new(7);
        let _ = attack_dir_grouped_poison(
            &mut rng_none,
            &mut mk_attacker(),
            &mut mk_target(),
            None,
            &cfg,
            &[],
            None,
        );
        // 门开 ⇒ 恰好多一次抽取，且该抽取紧邻末抽（`Random(5)`）之前。
        assert_eq!(
            rng_open.below.len(),
            rng_none.below.len() + 1,
            "门开恰好多一次 `Random(AntiPoison + rate)`"
        );
        let n = rng_open.below.len();
        assert_eq!(
            rng_open.below[n - 1],
            5,
            "末抽 = `AttackSuccess` 的 `Random(5)`"
        );
        assert_eq!(
            rng_open.below[n - 2],
            1,
            "中毒抽样紧接 `Random(5)` 之前（oracle `:221` 先于 `:225`）"
        );

        // `paralysis=false` ⇒ 短路，逐取数等价（与 `None` 完全一致）。
        let mut rng_shut = CountingRng::new(7);
        let (_, p2, _) = attack_dir_grouped_poison(
            &mut rng_shut,
            &mut mk_attacker(),
            &mut mk_target(),
            None,
            &cfg,
            &[],
            Some(AttackPoisonState {
                paralysis: false,
                ..open
            }),
        );
        assert!(!p2);
        assert_eq!(
            rng_shut.below, rng_none.below,
            "!Paralysis ⇒ 短路，逐取数等价"
        );

        // `un_paralysis=true`（守方免疫）⇒ 短路。
        let mut rng_imm = CountingRng::new(7);
        let (_, p3, _) = attack_dir_grouped_poison(
            &mut rng_imm,
            &mut mk_attacker(),
            &mut mk_target(),
            None,
            &cfg,
            &[],
            Some(AttackPoisonState {
                un_paralysis: true,
                ..open
            }),
        );
        assert!(!p3);
        assert_eq!(
            rng_imm.below, rng_none.below,
            "UnParalysis ⇒ 短路，逐取数等价"
        );
        // 红检（变异牙）：把中毒门的两条 `&&` 判断去掉、或把抽样挪到 `Random(5)` 之后 ⇒ 上面断言必红。
    }

    /// **A-5**：`IsProperFriend` 的基版（怪→怪）与玩家版（玩家→玩家按 `AttatckMode`）。
    #[test]
    fn is_proper_friend_base_and_player() {
        // 基版：怪施法者只认怪目标（且目标无 master）。
        let mut mon = crate::EntitySpawn::new(1, "m", 0, 0);
        mon.race = ACTOR_RACE_MONSTER;
        let mut mon2 = crate::EntitySpawn::new(2, "m2", 0, 0);
        mon2.race = ACTOR_RACE_MONSTER;
        assert!(is_proper_friend(&mon, &mon2, false));
        // 目标有 master ⇒ 剔除。
        mon2.master = Some(9);
        assert!(!is_proper_friend(&mon, &mon2, false));
        // 玩家施法者：基版回落 ⇒ 怪目标 false。
        let mut ply = crate::EntitySpawn::new(3, "p", 0, 0);
        ply.race = ACTOR_RACE_PLAY;
        assert!(!is_proper_friend(&ply, &mon, false));
        // 玩家→玩家：HAM_ALL/HAM_PEACE ⇒ true；HAM_DEAR ⇒ 仅配偶/自己。
        let mut p2 = crate::EntitySpawn::new(4, "p2", 0, 0);
        p2.race = ACTOR_RACE_PLAY;
        assert!(is_proper_friend(&ply, &p2, false), "HAM_ALL 默认 ⇒ 友军");
        ply.attack_mode = ATTACK_MODE_HAM_DEAR;
        assert!(
            !is_proper_friend(&ply, &p2, false),
            "HAM_DEAR 非配偶 ⇒ 非友军"
        );
        ply.dear_human = Some(4);
        assert!(is_proper_friend(&ply, &p2, false), "HAM_DEAR 配偶 ⇒ 友军");
    }

    /// **卡 `small-parity-1`（G1 §1 #2）**：`HAM_GUILD` 两侧镜像——可打面
    /// [`is_attack_target_player_grouped_guild`] 与友军面 [`is_proper_is_friend_guild`]。
    ///
    /// oracle 锚：`PlayObject.Attack.cs:702-729`（`IsMember` ⇒ 不可打；`GuildWarArea &&
    /// MyGuild.IsAllyGuild(target.MyGuild)` ⇒ 不可打）与 `PlayObject.cs:4259-4278`（同两条件 ⇒ 友军）。
    ///
    /// 改坏必红：① 只改一侧（两函数断言成对）；② 去掉 `guild_war_area` 门（盟友在非战状态被剔除）；
    /// ③ 把 `IsMember` 写成 `attacker_guild == target_guild` 之外的条件。
    #[test]
    fn guild_attack_mode_is_mirrored_on_both_faces() {
        let mut me = crate::EntitySpawn::new(1, "me", 0, 0);
        me.race = ACTOR_RACE_PLAY;
        me.attack_mode = ATTACK_MODE_HAM_GUILD;
        let mut other = crate::EntitySpawn::new(2, "other", 1, 0);
        other.race = ACTOR_RACE_PLAY;
        let g1 = crate::castle::GuildId(1);
        let g2 = crate::castle::GuildId(2);
        let g3 = crate::castle::GuildId(3);

        // 无行会：可打、非友军（oracle `MyGuild == null` ⇒ 两支都不生效）。
        assert!(is_attack_target_player_grouped(&me, &other, &[]));
        assert!(!is_proper_is_friend(&me, &other, false));

        let check = |target_guild, war, allies: Vec<crate::castle::GuildId>| {
            let rel = GuildRelation {
                attacker_guild: Some(g1),
                target_guild,
                guild_war_area: war,
                attacker_allies: allies,
            };
            (
                is_attack_target_player_grouped_guild(&me, &other, &[], rel.clone()),
                is_proper_is_friend_guild(&me, &other, false, rel),
            )
        };

        // 同会：不可打、友军。
        assert_eq!(
            check(Some(g1), false, vec![]),
            (false, true),
            "IsMember 剔除"
        );
        // 异会、非战：可打、非友军（盟友表在非战状态不生效）。
        assert_eq!(
            check(Some(g2), false, vec![g2]),
            (true, false),
            "GuildWarArea=false ⇒ 盟友照打"
        );
        // 行会战中、异会且是盟友：不可打、友军。
        assert_eq!(
            check(Some(g2), true, vec![g2]),
            (false, true),
            "战中盟友剔除"
        );
        // 行会战中、非盟友：可打、非友军。
        assert_eq!(
            check(Some(g3), true, vec![g2]),
            (true, false),
            "战中非盟友照打"
        );
    }

    /// **卡 `openmir2-masterlist-friend-gate` B1**：`HAM_MASTER` 友军面严格照 oracle
    /// `PlayObject.cs:4221-4248` 的 **else-if 链**：`self`；否则 `IsMaster` 侧 `MasterList` 含对方；
    /// 否则（仅当攻方不是师父）目标 `IsMaster` 侧 `MasterList` 含攻方。非玩家目标恒 false。
    #[test]
    fn master_attack_mode_friend_gate_matrix_follows_oracle_else_if() {
        let mut caster = crate::EntitySpawn::new(1, "master", 0, 0);
        caster.race = ACTOR_RACE_PLAY;
        caster.attack_mode = ATTACK_MODE_HAM_MASTER;
        let mut target = crate::EntitySpawn::new(2, "student", 1, 0);
        target.race = ACTOR_RACE_PLAY;

        // 无关系 ⇒ 仅 self 是友军。
        assert!(!is_proper_is_friend_guild_master(
            &caster,
            &target,
            false,
            GuildRelation::NONE,
            MasterRelation::NONE
        ));
        assert!(is_proper_is_friend_guild_master(
            &caster,
            &caster,
            false,
            GuildRelation::NONE,
            MasterRelation::NONE
        ));

        // 攻方为师父且名单含对方 ⇒ 友军。
        let attacker_side = MasterRelation {
            attacker_is_master: true,
            attacker_master_has_target: true,
            ..MasterRelation::NONE
        };
        assert!(is_proper_is_friend_guild_master(
            &caster,
            &target,
            false,
            GuildRelation::NONE,
            attacker_side
        ));
        assert!(is_proper_friend_guild_master(
            &caster,
            &target,
            false,
            GuildRelation::NONE,
            attacker_side
        ));

        // 攻方为师父但名单**不含**对方：oracle else-if 直接 false，不再看目标侧（双主不对称）。
        let attacker_master_miss_target_master_has = MasterRelation {
            attacker_is_master: true,
            attacker_master_has_target: false,
            target_is_master: false,
            target_master_has_attacker: false,
        };
        assert!(!is_proper_is_friend_guild_master(
            &caster,
            &target,
            false,
            GuildRelation::NONE,
            attacker_master_miss_target_master_has
        ));
        let both_masters_no_membership = MasterRelation {
            attacker_is_master: true,
            attacker_master_has_target: false,
            target_is_master: true,
            target_master_has_attacker: true,
        };
        assert!(
            !is_proper_is_friend_guild_master(
                &caster,
                &target,
                false,
                GuildRelation::NONE,
                both_masters_no_membership
            ),
            "else-if：攻方 IsMaster 为真且不含对方 ⇒ false（不看目标侧）"
        );

        // 攻方不是师父、目标为师父且目标名单含攻方 ⇒ 友军（反查）。
        let target_side = MasterRelation {
            attacker_is_master: false,
            attacker_master_has_target: false,
            target_is_master: true,
            target_master_has_attacker: true,
        };
        assert!(is_proper_is_friend_guild_master(
            &caster,
            &target,
            false,
            GuildRelation::NONE,
            target_side
        ));

        // 双向互含 ⇒ 友军。
        let mutual = MasterRelation {
            attacker_is_master: true,
            attacker_master_has_target: true,
            target_is_master: true,
            target_master_has_attacker: true,
        };
        assert!(is_proper_is_friend_guild_master(
            &caster,
            &target,
            false,
            GuildRelation::NONE,
            mutual
        ));

        // 名单标志不得越过 IsMaster 门：未置 IsMaster 的同侧标志不生效。
        let stray_flags = MasterRelation {
            attacker_is_master: false,
            attacker_master_has_target: true,
            target_is_master: false,
            target_master_has_attacker: true,
        };
        assert!(!is_proper_is_friend_guild_master(
            &caster,
            &target,
            false,
            GuildRelation::NONE,
            stray_flags
        ));

        // 非玩家目标：oracle `cret.Race == ActorRace.Play` 外门 ⇒ 恒非友军（即便关系表如此）。
        let mut mon = crate::EntitySpawn::new(3, "mon", 0, 0);
        mon.race = ACTOR_RACE_MONSTER;
        assert!(!is_proper_is_friend_guild_master(
            &caster,
            &mon,
            false,
            GuildRelation::NONE,
            mutual
        ));
        assert!(!is_proper_friend_guild_master(
            &caster,
            &mon,
            false,
            GuildRelation::NONE,
            mutual
        ));
    }

    /// **卡 `openmir2-masterlist-friend-gate` B1**：`HAM_MASTER` 攻击面严格照 oracle
    /// `PlayObject.Attack.cs:649-679` 的**两个独立 `if`**：玩家目标先 `result=true`，再逐侧剔除
    /// （`IsMaster && 名单含目标` / `目标 IsMaster && 目标名单含我`）；非玩家目标恒 true。
    #[test]
    fn master_attack_mode_attack_gate_matrix_follows_oracle_two_ifs() {
        let mut attacker = crate::EntitySpawn::new(1, "master", 0, 0);
        attacker.race = ACTOR_RACE_PLAY;
        attacker.attack_mode = ATTACK_MODE_HAM_MASTER;
        let mut target = crate::EntitySpawn::new(2, "student", 1, 0);
        target.race = ACTOR_RACE_PLAY;

        // 无关系 ⇒ 可打。
        assert!(is_attack_target_player_grouped_guild_master(
            &attacker,
            &target,
            &[],
            GuildRelation::NONE,
            MasterRelation::NONE
        ));

        // 攻方为师父且名单含目标 ⇒ 剔除。
        let attacker_side = MasterRelation {
            attacker_is_master: true,
            attacker_master_has_target: true,
            ..MasterRelation::NONE
        };
        assert!(!is_attack_target_player_grouped_guild_master(
            &attacker,
            &target,
            &[],
            GuildRelation::NONE,
            attacker_side
        ));

        // 目标为师父且目标名单含攻方 ⇒ 剔除。
        let target_side = MasterRelation {
            attacker_is_master: false,
            attacker_master_has_target: false,
            target_is_master: true,
            target_master_has_attacker: true,
        };
        assert!(!is_attack_target_player_grouped_guild_master(
            &attacker,
            &target,
            &[],
            GuildRelation::NONE,
            target_side
        ));

        // 双向互含 ⇒ 剔除。
        let mutual = MasterRelation {
            attacker_is_master: true,
            attacker_master_has_target: true,
            target_is_master: true,
            target_master_has_attacker: true,
        };
        assert!(!is_attack_target_player_grouped_guild_master(
            &attacker,
            &target,
            &[],
            GuildRelation::NONE,
            mutual
        ));

        // **与友军面的不对称**：攻方 IsMaster 为真但名单不含目标、目标名单含攻方
        // ⇒ 攻击面第二个独立 `if` 仍把 result 置 false（else-if 会错误保留 true）。
        let both_masters_target_has = MasterRelation {
            attacker_is_master: true,
            attacker_master_has_target: false,
            target_is_master: true,
            target_master_has_attacker: true,
        };
        assert!(
            !is_attack_target_player_grouped_guild_master(
                &attacker,
                &target,
                &[],
                GuildRelation::NONE,
                both_masters_target_has
            ),
            "两个独立 if：攻方侧不命中后仍查目标侧"
        );
        assert!(
            !is_proper_target_grouped_guild_master(
                &attacker,
                &target,
                &[],
                GuildRelation::NONE,
                both_masters_target_has,
            ),
            "IsProperTarget 链同样经攻击面剔除"
        );
        assert!(
            !is_proper_target_grouped_direct_guild_master(
                &attacker,
                &target,
                &[],
                GuildRelation::NONE,
                both_masters_target_has,
            ),
            "直通 IsProperTarget 链同样经攻击面剔除"
        );
        assert!(
            is_proper_target_grouped_direct_guild_master(
                &attacker,
                &target,
                &[],
                GuildRelation::NONE,
                MasterRelation::NONE,
            ),
            "无关系 ⇒ 直通门可打"
        );

        // 名单标志不得越过 IsMaster 门（不一致快照不生效）⇒ 可打。
        let stray_flags = MasterRelation {
            attacker_is_master: false,
            attacker_master_has_target: true,
            target_is_master: false,
            target_master_has_attacker: true,
        };
        assert!(is_attack_target_player_grouped_guild_master(
            &attacker,
            &target,
            &[],
            GuildRelation::NONE,
            stray_flags
        ));

        // 非玩家目标：恒可打（关系不参与）。
        let mut mon = crate::EntitySpawn::new(3, "mon", 0, 0);
        mon.race = ACTOR_RACE_MONSTER;
        assert!(is_attack_target_player_grouped_guild_master(
            &attacker,
            &mon,
            &[],
            GuildRelation::NONE,
            mutual
        ));
    }

    /// 审计 G09 / MCS-A10：`_Attack`（`BaseObject.Attack.cs:30-37`）走虚函数 `IsProperTarget`
    /// ——oracle 的基版（`BaseObject.Base.cs:470-473`）与玩家版（`PlayObject.cs:1924-1962`）
    /// **都不查 `Death/Ghost/Invisible`**。折入版会提前把 `nPower = 0`，导致漏掉
    /// `RandomByte(target.SpeedPoint)` 与后续 `GetHitStruckDamage` 的伤害抽数。
    ///
    /// 改坏必红：把 `attack_with_grouped` 改回 [`is_proper_target_grouped`] ⇒ 三态
    /// `rng.below` 均为空、`damage == 0`。
    #[test]
    fn attack_path_uses_direct_proper_target_and_restores_draws() {
        let cfg = CombatConfig::default();
        for flag in ["death", "ghost", "invisible"] {
            let mut attacker = crate::EntitySpawn::new(1, "a", 0, 0);
            attacker.race = ACTOR_RACE_MONSTER; // 怪物攻方走基版 IsAttackTarget
            attacker.dc = 0x0A0A; // Lo=Hi=10 ⇒ 攻击力抽 1 次（不记录在 below）
            attacker.hit_point = 100;
            let mut target = crate::EntitySpawn::new(2, "t", 0, 0);
            target.race = ACTOR_RACE_PLAY;
            target.hp = 100;
            target.max_hp = 100;
            target.hit_point = 10; // 准确度非 0 ⇒ 命中骰照抽
            target.speed_point = 10;
            target.ac = 0;
            match flag {
                "death" => target.death = true,
                "ghost" => target.ghost = true,
                _ => target.invisible = true,
            }
            // 折入版（显示/枚举路径）仍拒；直通版（_Attack）照 true。
            assert!(
                !is_proper_target_grouped(&attacker, &target, &[]),
                "{flag}: 折入版应拒"
            );
            assert!(
                is_proper_target_grouped_direct(&attacker, &target, &[]),
                "{flag}: 直通版 = oracle IsProperTarget 应接受"
            );

            let mut rng = CountingRng::new(7);
            let out = attack_with_grouped(
                &mut rng,
                &mut attacker,
                &mut target,
                None,
                &cfg,
                AttackPowerMode::Base,
                &[],
            );
            assert!(out.hit, "{flag}: 命中骰必须被抽（hit=true）");
            assert!(out.damage > 0, "{flag}: 必须走伤害结算");
            assert_eq!(
                rng.below.first(),
                Some(&10),
                "{flag}: 第 1 次记录抽必须是 `RandomByte(SpeedPoint=10)`"
            );
            assert!(
                rng.below.len() >= 2,
                "{flag}: 后续 `GetHitStruckDamage`/耐久抽数必须恢复（实际 {:?}）",
                rng.below
            );
        }
    }

    /// 反向对照：仍被折入版判真的正常目标与三态目标的**取数流水完全一致**（除目标状态外
    /// 没有其它门），证明差异只来自 fold。
    #[test]
    fn attack_draw_ledger_is_identical_for_normal_and_folded_flags() {
        fn run(flag: Option<&str>) -> (Vec<i32>, i32, bool) {
            let cfg = CombatConfig::default();
            let mut attacker = crate::EntitySpawn::new(1, "a", 0, 0);
            attacker.race = ACTOR_RACE_MONSTER;
            attacker.dc = 0x0A0A;
            attacker.hit_point = 100;
            let mut target = crate::EntitySpawn::new(2, "t", 0, 0);
            target.race = ACTOR_RACE_PLAY;
            target.hp = 100;
            target.max_hp = 100;
            target.hit_point = 10;
            target.speed_point = 10;
            target.ac = 0;
            match flag {
                Some("death") => target.death = true,
                Some("ghost") => target.ghost = true,
                Some("invisible") => target.invisible = true,
                _ => {}
            }
            let mut rng = CountingRng::new(11);
            let out = attack_with_grouped(
                &mut rng,
                &mut attacker,
                &mut target,
                None,
                &cfg,
                AttackPowerMode::Base,
                &[],
            );
            (rng.below, i32::from(out.damage), out.hit)
        }
        let normal = run(None);
        for flag in ["death", "ghost", "invisible"] {
            assert_eq!(run(Some(flag)), normal, "{flag}: 取数流水应与正常目标一致");
        }
    }
    /// PL-3 / P27：`win_exp` 读 **per-player** `kill_mon_exp_rate`（全局 `CombatConfig` 字段已删）；
    /// `rate=100` 时与旧公式逐字节相同（既有 golden 回归门）。
    ///
    /// 牙：改回全局字段/忽略 `killer.kill_mon_exp_rate` ⇒ 200 与队伍用例必红。
    #[test]
    fn win_exp_reads_per_player_kill_mon_exp_rate() {
        let cfg = CombatConfig::default();
        let need = [0i32; 256];
        for dw in [0, 1, 3, 25, 99, 100, 101, 999, 12_345] {
            let mut e = crate::EntitySpawn::new(1, "a", 0, 0);
            e.kill_mon_exp_rate = 100;
            let (got, _, _) = win_exp(&mut e, dw, &need, &cfg, None);
            assert_eq!(got, dw, "rate=100 ⇒ 旧公式 round(1.0*dw) = dw");
        }
        let mut e = crate::EntitySpawn::new(1, "a", 0, 0);
        e.kill_mon_exp_rate = 200;
        assert_eq!(win_exp(&mut e, 123, &need, &cfg, None).0, 246);
        let mut e = crate::EntitySpawn::new(1, "a", 0, 0);
        e.kill_mon_exp_rate = 0;
        assert_eq!(win_exp(&mut e, 123, &need, &cfg, None).0, 0);
        // 队伍 per-member：A=100 / B=200 ⇒ B 拿双倍（oracle 对每成员调各自的 WinExp）。
        let mut a = crate::EntitySpawn::new(1, "a", 0, 0);
        a.kill_mon_exp_rate = 100;
        let mut b = crate::EntitySpawn::new(2, "b", 0, 0);
        b.kill_mon_exp_rate = 200;
        let ea = win_exp(&mut a, 280, &need, &cfg, None).0;
        let eb = win_exp(&mut b, 280, &need, &cfg, None).0;
        assert_eq!((ea, eb), (280, 560));
    }

    // ================= 卡 `openmir2-attack-weapon-wear-642`：武器耐久磨损 =================

    fn wear_slot(dura: u16) -> UseItemSlot {
        UseItemSlot {
            make_index: 7,
            index: 22,
            dura,
            dura_max: 9000,
            desc: [0; 14],
        }
    }

    /// 扣减支 + 尾部桶位检查：`Dura 5000 → 4995`，`Round(5000/1.03)=4854` vs
    /// `Round(4995/1.03)=4850` 变化 ⇒ **恰一条** `RM_DURACHANGE`（`Recog=4995`、`Tag=DuraMax`）。
    ///
    /// 牙：删掉 `do_damage_weapon` 的 `weapon.dura = n_dura` ⇒ 第 1 断言必红。
    #[test]
    fn do_damage_weapon_deducts_and_emits_642_when_bucket_changes() {
        let mut slot = wear_slot(5000);
        let out = do_damage_weapon(&mut slot, 5);
        assert_eq!(slot.dura, 4995, "`nDura -= nWeaponDamage`");
        assert_eq!(slot.index, 22, "未破零 ⇒ `Index` 不动");
        assert_eq!(
            out.frames,
            vec![WeaponWearFrame::DuraChange {
                dura: 4995,
                dura_max: 9000,
                slot: 1,
            }],
            "桶位变化 ⇒ 恰一条 642（oracle `:1465-1469`）"
        );
    }

    /// 尾桶门是**逐字** oracle：`Math.Abs((nDura / 1.03)) != nDuraPoint` 两侧精度**不对称**
    /// （LHS 未取整 `double`、RHS `int`）⇒ 只要磨损真的发生（`n_dura >= 1`）就**必再发一条** 642。
    ///
    /// 本用例钉的是「两侧都 Round」这个**错实现**会漏掉的最小反例：`Dura 52 - 1 = 51`——
    /// `Round(52/1.03)=Round(50.485)=50`、`Round(51/1.03)=Round(49.515)=50` ⇒ 都 Round 会判相等、
    /// **漏发**；oracle 的 LHS `51 / 1.03 = 49.514…` ≠ `50` ⇒ **发**。
    /// （reviewer-6 `5ae805d9` I-1 穷举：`d = 1` 有 1909 个 `before` 值与「都 Round」分歧；
    /// `d ∈ 2..=6` 当前生产 0 处分歧 —— 所以这是个会在 `WeaponStrong` 接线后立刻可观测的逐字门。）
    #[test]
    fn do_damage_weapon_tail_gate_is_unrounded_double_vs_int() {
        let mut slot = wear_slot(52);
        let out = do_damage_weapon(&mut slot, 1);
        assert_eq!(slot.dura, 51, "耐久照扣");
        assert_eq!(
            out.frames,
            vec![WeaponWearFrame::DuraChange {
                dura: 51,
                dura_max: 9000,
                slot: 1,
            }],
            "oracle 的尾桶门几乎恒真 ⇒ `d = 1` 也发一条 642"
        );
    }

    /// 破零支（`Dura == nWeaponDamage` ⇒ `nDura == 0`）：`SendDelItems` 的槽快照先于 `Index = 0`，
    /// 随后一条 642（`Recog = 0`），且尾部桶位检查（`Round(5/1.03)=5 != 0`）**再发一条**同载荷 642
    /// —— oracle 的重复帧怪癖一起搬。`DuraMax`/`Desc`/`MakeIndex` 保留（`SendDelItems` 还要读）。
    ///
    /// 牙：把 `weapon.index = 0` 删掉 ⇒ `Index` 断言必红；把 DelItem 的 push 移到 `Index=0` 之后
    /// ⇒ 快照 `index` 断言必红。
    #[test]
    fn do_damage_weapon_break_emits_delitem_then_two_642() {
        let mut slot = wear_slot(5);
        slot.desc = [7; 14];
        let out = do_damage_weapon(&mut slot, 5);
        assert_eq!(slot.dura, 0, "破零清 Dura");
        assert_eq!(slot.index, 0, "破零清 Index（`PlayObject.Attack.cs:1459`）");
        assert_eq!(slot.dura_max, 9000, "oracle 不清 DuraMax");
        assert_eq!(slot.desc, [7; 14], "oracle 不清 Desc");
        assert_eq!(
            out.frames,
            vec![
                WeaponWearFrame::DelItem {
                    slot: UseItemSlot {
                        make_index: 7,
                        index: 22,
                        dura: 0,
                        dura_max: 9000,
                        desc: [7; 14],
                    },
                },
                WeaponWearFrame::DuraChange {
                    dura: 0,
                    dura_max: 9000,
                    slot: 1,
                },
                WeaponWearFrame::DuraChange {
                    dura: 0,
                    dura_max: 9000,
                    slot: 1,
                },
            ],
            "帧序 = 202（直发）→ 642(0) → 642(0)（尾部桶位检查再发一条）"
        );
    }

    /// `WeaponStrong > 磨损量` ⇒ `(ushort)(Random(5)+2-WeaponStrong)` **回绕成大正数**，
    /// `DoDamageWeapon` 按回绕后的值扣耐久（`Dura` 反而变大），**不 panic、不 saturating**。
    #[test]
    fn weapon_strong_greater_than_wear_wraps_like_unchecked_ushort() {
        let seed = 11;
        let mut probe = RandomNumber::with_seed(seed);
        let raw = attack_success_weapon_damage(&mut probe); // `Random(5)+2` ∈ 2..=6
        let n = raw.wrapping_sub(9); // `(ushort)(raw - 9)`：负 ⇒ 回绕
        assert!(n > 60_000, "回绕成大正数（实得 {n}）");
        assert_ne!(n, 0, "不得为 0 ⇒ 不落 `nWeaponDamage == 0` 的门");

        let mut hero = crate::EntitySpawn::new(1, "a", 0, 0);
        hero.use_items[crate::world::ITEM_LOCATION_WEAPON] = wear_slot(500);
        let mut rng = RandomNumber::with_seed(seed);
        let out = attack_success_weapon_wear_with_strong(&mut rng, &mut hero.use_items, 9)
            .expect("n > 0 且武器已装备 ⇒ 必结算");
        // oracle：`ushort nDura = 500; nDura -= n;` ⇒ 回绕。
        let expected = 500u16.wrapping_sub(n);
        assert_eq!(
            hero.use_items[crate::world::ITEM_LOCATION_WEAPON].dura,
            expected,
            "按回绕后的 nWeaponDamage 扣耐久（不 saturating、不 panic）"
        );
        assert_eq!(
            hero.use_items[crate::world::ITEM_LOCATION_WEAPON].index,
            22,
            "非 0 ⇒ 不破零"
        );
        assert_eq!(out.frames.len(), 1, "桶位变化 ⇒ 一条 642");
    }

    /// `nWeaponDamage == 0`（`WeaponStrong` 恰等于 `Random(5)+2`）⇒ 门不过：**仍抽一次**
    /// `Random(5)`，但不写槽、不发帧（oracle `:226` 的 `nWeaponDamage > 0`）。
    #[test]
    fn zero_weapon_damage_still_draws_but_does_not_wear() {
        let mut rng = CountingRng::new(11);
        let mut probe = RandomNumber::with_seed(11);
        let raw = attack_success_weapon_damage(&mut probe);
        let mut hero = crate::EntitySpawn::new(1, "a", 0, 0);
        hero.use_items[crate::world::ITEM_LOCATION_WEAPON] = wear_slot(500);
        let out = attack_success_weapon_wear_with_strong(&mut rng, &mut hero.use_items, raw);
        assert!(out.is_none(), "`nWeaponDamage == 0` ⇒ 不结算");
        assert_eq!(rng.below, vec![5], "仍恰抽一次 `Random(5)`（取数账本不变）");
        assert_eq!(
            hero.use_items[crate::world::ITEM_LOCATION_WEAPON].dura,
            500,
            "不写槽"
        );
    }

    /// **无目标对照（零抽）**：空挥只有攻击力两抽（`Luck <= 0`），**没有** `Random(5)`；
    /// 有目标的一次攻击则恰多一次 `Random(5)`（`AttackSuccess`，`PlayObject.Attack.cs:215-225`）。
    #[test]
    fn swing_draws_no_weapon_dice_but_targeted_attack_draws_exactly_one() {
        let mut hero = crate::EntitySpawn::new(1, "a", 0, 0);
        hero.race = ACTOR_RACE_PLAY;
        hero.dc = 20;
        hero.luck = 0;
        hero.power_rate = 100;
        hero.use_items[crate::world::ITEM_LOCATION_WEAPON] = wear_slot(500);
        let mut swing_rng = CountingRng::new(7);
        let _ = swing_power(
            &mut swing_rng,
            hero.dc,
            AttackPowerMode::for_attacker(&hero),
        );
        assert!(
            !swing_rng.below.contains(&5),
            "空挥（`AttackSuccess(…, null)` 立刻 return）不得有 `Random(5)`；实得 {:?}",
            swing_rng.below
        );

        let mut target = crate::EntitySpawn::new(2, "t", 0, 0);
        target.race = ACTOR_RACE_MONSTER;
        target.hit_point = 0; // 命中门不抽
        target.speed_point = 10;
        target.hp = 100;
        target.max_hp = 100;
        let mut atk_rng = CountingRng::new(7);
        let mut attacker = hero.clone();
        let (_, _, wear) = attack_dir_grouped_poison(
            &mut atk_rng,
            &mut attacker,
            &mut target,
            None,
            &CombatConfig::default(),
            &[],
            None,
        );
        assert_eq!(
            atk_rng.below.iter().filter(|v| **v == 5).count(),
            1,
            "有目标 ⇒ 恰一次 `Random(5)`；流水 = {:?}",
            atk_rng.below
        );
        assert!(
            wear.is_some_and(|w| !w.frames.is_empty()),
            "500 耐久扣 2..=6 ⇒ 桶位变化 ⇒ 有 642 帧"
        );
        assert!(
            attacker.use_items[crate::world::ITEM_LOCATION_WEAPON].dura < 500,
            "耐久已扣"
        );
    }
}

/// C2 次级攻击的纯函数牙（J5 公式向量 / J10 骰半径）。世界级牙见 C2-TEETH.md。
#[cfg(test)]
mod secondary_attack_tests {
    use super::*;
    use mir2_shared::rng::RandomNumber;

    #[test]
    fn secondary_power_matches_oracle_vectors() {
        // 模式 5：n=5, train=0, level=3 ⇒ 5/10*5 = 2.5 ⇒ 3（AwayFromZero）。
        assert_eq!(secondary_power(5, 5, 0, 3, 100), 3);
        // 模式 5：n=25, train=5, level=0 ⇒ 25/15*2 = 3.333 ⇒ 3。
        assert_eq!(secondary_power(5, 25, 5, 0, 100), 3);
        // 模式 8：n=100, train=0, level=0 ⇒ 100/10*2 = 20。
        assert_eq!(secondary_power(8, 100, 0, 0, 100), 20);
        // 模式 4：n=100, train=2, level=0 ⇒ 100/4*2 = 50；rate 110 ⇒ 55、rate 100 ⇒ 50。
        assert_eq!(secondary_power(4, 100, 2, 0, 110), 55);
        assert_eq!(secondary_power(4, 100, 2, 0, 100), 50);
        // 其余模式（含 oracle 的 12，本骨架不可达）⇒ 0。
        assert_eq!(secondary_power(12, 100, 0, 0, 100), 0);
        assert_eq!(secondary_power(0, 100, 0, 0, 100), 0);
    }

    /// **T-166 `@bb` GetAttackPower 倍率**（`BaseObject.Base.cs:886-902`）：先 Auto（`*idx + 1`），
    /// 再 Fix（`*idx + 1`）；C# unchecked ⇒ `wrapping_*`。
    #[test]
    fn bb_color_attack_power_applies_auto_then_fix_and_wraps() {
        assert_eq!(apply_color_attack_power(10, false, 5, false, 5), 10);
        assert_eq!(
            apply_color_attack_power(10, true, 0, false, 0),
            1,
            "idx0 ⇒ *0+1"
        );
        assert_eq!(apply_color_attack_power(10, true, 3, false, 0), 31);
        assert_eq!(apply_color_attack_power(10, false, 0, true, 2), 21);
        assert_eq!(apply_color_attack_power(10, true, 3, true, 2), 63);
        assert_eq!(
            apply_color_attack_power(i32::MAX, true, 2, false, 0),
            i32::MAX.wrapping_mul(2).wrapping_add(1),
            "unchecked int 回绕"
        );
        // `attack_power_phase` 的 Base 支消费 Auto/Fix；Player override 不乘（oracle 虚分派）。
        let mut rng = RandomNumber::with_seed(0xB5);
        let mut e = EntitySpawn::new(0, "mob", 0, 0);
        e.dc = 10 | (10 << 8); // lo=10, hi=10 ⇒ Random(1)=0 ⇒ result=10
        e.auto_change_color = true;
        e.auto_change_idx = 3;
        e.fix_color = true;
        e.fix_color_idx = 2;
        let ph = attack_power_phase(
            &mut rng,
            &e,
            AttackPowerMode::Base,
            HitModeEffect::default(),
        );
        assert_eq!(ph.power, 63, "10*3+1=31; 31*2+1=63");
        let mut rng2 = RandomNumber::with_seed(0xB5);
        let player_e = EntitySpawn::new(0, "hero", 0, 0);
        let mut pe = player_e;
        pe.dc = 10 | (10 << 8);
        pe.auto_change_color = true;
        pe.auto_change_idx = 3;
        let ph_player = attack_power_phase(
            &mut rng2,
            &pe,
            AttackPowerMode::Player {
                luck: 0,
                power_rate: 100,
                bo_power_item: false,
                power_item: 0,
            },
            HitModeEffect::default(),
        );
        let mut rng3 = RandomNumber::with_seed(0xB5);
        let mut plain = EntitySpawn::new(0, "hero", 0, 0);
        plain.dc = 10 | (10 << 8);
        let ph_plain = attack_power_phase(
            &mut rng3,
            &plain,
            AttackPowerMode::Player {
                luck: 0,
                power_rate: 100,
                bo_power_item: false,
                power_item: 0,
            },
            HitModeEffect::default(),
        );
        assert_eq!(ph_player.power, ph_plain.power, "Player override 不乘颜色");
    }

    #[test]
    fn attack_direct_roll_is_below_speed_point() {
        let mut rng = RandomNumber::with_seed(0xC2_5EC0);
        for _ in 0..200 {
            let r = attack_direct_roll(&mut rng, 10);
            assert!(r < 10, "RandomByte(10) 必须 ∈ [0,10)，实际 {r}");
        }
    }
    #[test]
    fn suckup_health_outcome_matches_oracle_threshold_rounding_and_ushort_cast() {
        // rate<=0：不进 oracle if（SuckupEnemyHealth 不写，无 DamageHealth）。
        assert_eq!(suckup_health_outcome(1000, 0), None);
        assert_eq!(suckup_health_outcome(1000, -5), None);
        // nPower / 100.0 * rate：39/100*5=1.95 (<2.0) ⇒ 无；40/100*5=2.0 ⇒ n20=2。
        assert_eq!(suckup_health_outcome(39, 5), None);
        let two = suckup_health_outcome(40, 5).expect("2.0 门");
        assert_eq!(two.n20, 2);
        assert_eq!(two.damage_health_arg, 65534, "(ushort)-2 = 65534");
        // Convert.ToUInt16(double) 四舍六入五成双：2.5→2、3.5→4、3.0→3。
        assert_eq!(suckup_health_outcome(50, 5).unwrap().n20, 2);
        assert_eq!(suckup_health_outcome(70, 5).unwrap().n20, 4);
        assert_eq!(suckup_health_outcome(60, 5).unwrap().n20, 3);
        // n20=65535 ⇒ (ushort)-65535 = 1；n20=65536（溢出）⇒ fail-closed None（C# 抛 OverflowException）。
        let max = suckup_health_outcome(1_310_700, 5).expect("65535.0 在范围内");
        assert_eq!((max.n20, max.damage_health_arg), (65535, 1));
        assert_eq!(suckup_health_outcome(1_310_720, 5), None);
        // 负数 nPower ⇒ double 负 <2.0 ⇒ None。
        assert_eq!(suckup_health_outcome(-1000, 5), None);
    }
    #[test]
    fn attack_success_phase_with_suckup_uses_post_hit_n_power_and_no_extra_rng() {
        let mut attacker = EntitySpawn::new(1, "hero", 10, 10);
        attacker.race = ACTOR_RACE_PLAY;
        attacker.dc = 0x0A0A; // Lo=Hi=10 ⇒ base attack power 10（固定）
        attacker.hit_point = 100;
        let mode = AttackPowerMode::Player {
            luck: 0,
            power_rate: 100,
            bo_power_item: false,
            power_item: 0,
        };
        let cfg = CombatConfig::default();
        // GetAttackPowerHit mode=3 + HitPlus=50 ⇒ nPower = 10 + 50 = 60；rate=5 ⇒ 3.0 ⇒ n20=3。
        let mut rng = RandomNumber::with_seed(7);
        let ph = attack_power_phase(
            &mut rng,
            &attacker,
            mode,
            HitModeEffect {
                mode: 3,
                power_hit: true,
                hit_plus: 50,
                ..Default::default()
            },
        );
        assert_eq!((ph.power, ph.n_power), (10, 60));
        let (_, _, suckup) = attack_success_phase_with_suckup(
            &mut rng,
            mode,
            &mut attacker,
            None,
            &cfg,
            0,
            ph.n_power,
            5,
        );
        assert_eq!(
            suckup.unwrap().n20,
            3,
            "必须用 GetAttackPowerHit 后的 nPower"
        );
        // 若误用 pre-hit ph.power=10 ⇒ 10/100*5=0.5 <2 ⇒ None（上述断言红）。

        // 吸血段不抽 RNG：rate=0 与 rate=5 的后续流必须一致（仅毒门+Random(5)）。
        let mut r1 = RandomNumber::with_seed(99);
        let mut a1 = EntitySpawn::new(1, "a", 0, 0);
        a1.race = ACTOR_RACE_PLAY;
        let _ = attack_success_phase_with_suckup(&mut r1, mode, &mut a1, None, &cfg, 0, 100, 0);
        let mut r2 = RandomNumber::with_seed(99);
        let mut a2 = EntitySpawn::new(1, "a", 0, 0);
        a2.race = ACTOR_RACE_PLAY;
        let (_, _, s2) =
            attack_success_phase_with_suckup(&mut r2, mode, &mut a2, None, &cfg, 0, 100, 5);
        assert!(s2.is_some());
        assert_eq!(r1.random_below(1000), r2.random_below(1000));
        assert_eq!(r1.random_below(1000), r2.random_below(1000));
    }
}

#[cfg(test)]
mod struck_durability_outcome_tests {
    use super::*;
    use mir2_shared::rng::RandomNumber;

    /// 选一个种子使 `Random(10)+5 == n_dam` 且槽 2 的 `Random(8) == 0`。
    fn seed_for(n_dam: i32) -> i32 {
        for seed in 0..10_000i32 {
            let mut r = RandomNumber::with_seed(seed);
            let d = r.random_below(10) + 5;
            let eight = r.random_below(8);
            if d == n_dam && eight == 0 {
                return seed;
            }
        }
        panic!("找不到种子：n_dam={n_dam}");
    }

    #[test]
    fn struck_damage_outcome_records_old_dura_delitem_feature_and_bucket_change() {
        let n_dam = 7i32;
        let seed = seed_for(n_dam);
        let mut rng = RandomNumber::with_seed(seed);
        let mut items = [UseItemSlot::default(); USE_ITEM_SLOTS];
        let desc = [9u8; 14];
        let dress_old = UseItemSlot {
            make_index: 11,
            index: 10,
            dura: n_dam as u16, // 衣服位特判必破零（不抽 Random(8)）
            dura_max: 1000,
            desc,
        };
        items[ITEM_LOCATION_DRESS] = dress_old;
        // 槽 2：旧桶 Round(2500/1000)=3；扣 7 后 2493 ⇒ Round(2.493)=2（必发 642）。
        let slot2_old = UseItemSlot {
            make_index: 22,
            index: 11,
            dura: 2500,
            dura_max: 4000,
            desc: [3u8; 14],
        };
        items[2] = slot2_old;

        let out = struck_damage_durability_outcome(&mut rng, &mut items, ACTOR_RACE_PLAY);
        assert!(out.recalc, "破零 ⇒ boRecalcAbi=true");
        assert_eq!(
            out.frames,
            vec![
                StruckDurabilityFrame::DelItem { slot: dress_old },
                StruckDurabilityFrame::FeatureChanged {
                    dress_index: 0,
                    weapon_index: 0,
                },
                StruckDurabilityFrame::DuraChange {
                    slot: 2,
                    dura: 2493,
                    dura_max: 4000,
                },
            ],
            "StruckDamage：SendDelItems(旧 Dura/旧 Index 快照) → FeatureChanged → 642；破零 Dura 不进 642 因为旧桶 0==新桶 0"
        );
        assert_eq!(items[ITEM_LOCATION_DRESS].index, 0);
        assert_eq!(items[ITEM_LOCATION_DRESS].dura, 0);
        assert_eq!(items[2].dura, 2493);
        assert_eq!(
            out.frames[0],
            StruckDurabilityFrame::DelItem { slot: dress_old },
            "202 是清位前快照（Dura 仍 = nDam，不是 0）"
        );
    }

    #[test]
    fn struck_damage_outcome_skips_random8_for_dress_broken_in_special_branch() {
        // 衣服位在特判先破零 ⇒ 逐格循环到 i=0 时 Index==0，短路不得抽 Random(8)；
        // 只应有槽 2 的 1 次 `Random(8)`（总共 2 抽：Random(10) + 1 次 Random(8)）。
        let n_dam = 9i32;
        let seed = seed_for(n_dam);
        let mut probe = RandomNumber::with_seed(seed);
        probe.random_below(10);
        let _ = probe.random_below(8);
        let expected_next = probe.random_below(1000);

        let mut rng = RandomNumber::with_seed(seed);
        let mut items = [UseItemSlot::default(); USE_ITEM_SLOTS];
        items[ITEM_LOCATION_DRESS] = UseItemSlot {
            make_index: 1,
            index: 10,
            dura: n_dam as u16,
            dura_max: 100,
            desc: [0; 14],
        };
        items[2] = UseItemSlot {
            make_index: 2,
            index: 10,
            dura: 5000,
            dura_max: 9000,
            desc: [0; 14],
        };
        let _ = struck_damage_durability_outcome(&mut rng, &mut items, ACTOR_RACE_PLAY);
        assert_eq!(
            rng.random_below(1000),
            expected_next,
            "破零后的衣服槽在逐格循环不再抽 Random(8)"
        );
    }

    #[test]
    fn struck_damage_outcome_is_empty_for_non_player() {
        let mut rng = RandomNumber::with_seed(1);
        let mut items = [UseItemSlot::default(); USE_ITEM_SLOTS];
        let out = struck_damage_durability_outcome(&mut rng, &mut items, 80);
        assert!(out.frames.is_empty());
        assert!(!out.recalc);
    }
}
