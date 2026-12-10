//! **IT-17b 结构层**：`PlayObject.RecalcHitSpeed` 的**技能被动** + `MagicArr`。
//!
//! # oracle 锚（`src/M2Server/Player/PlayObject.cs`）
//!
//! `RecalcHitSpeed`（`:3659-3713`，由 `BaseObject.Abil.cs:54` 在**装备循环之前**调用）：
//! 1. 按 `Job` 写 `HitPoint/SpeedPoint` 的**职业底**（本仓在 [`crate::ability::hit_speed_base`] 已建模，
//!    含道士不重置 `HitPoint` 的怪癖）；
//! 2. 遍历 `MagicList`：**填 `MagicArr[MagIdx]`**（`:3684`；`new UserMagic[50]`，`:1041`）并按技能加：
//!    - 基本剑法 `SKILL_ONESWORD(3)`：`Level>0 ⇒ HitPoint += Round(9/3*L)`（`:3687-3692`）
//!    - 精神力战法 `SKILL_ILKWANG(4)`：`HitPoint += Round(8/3*L)`（`:3693-3698`）
//!    - 攻杀剑法 `SKILL_YEDO(7)`：`HitPoint += Round(3/3*L)=L`；`HitPlus = DEFHIT(5)+L`；
//!      `AttackSkillCount = 7-L`；**`AttackSkillPointCount = RandomByte(7-L)`（每次 Recalc 抽 1 次）**
//!      （`:3699-3707`）
//!    - 烈火剑法 `SKILL_FIRESWORD(26)`：`HitDouble = 4 + 4*L`（`:3708-3710`）
//!
//! # 本批（结构层）的范围与边界
//!
//! - **无 RNG**：攻杀剑法的 `RandomByte(7-L)` 抽数**不在本批**（含攻杀的角色留到后续批，届时
//!   本函数要加 `rng` 形参并把这一抽记进账本）。本批只要 `MagicList` 不含攻杀 ⇒ 0 抽是**结构性**的。
//! - **`MagicArr` 三条硬事实照抄**：① `MagIdx >= 50` 在 oracle 会抛 `IndexOutOfRangeException`
//!   （数组 50）——本仓**跳过并 WRN**（不把内容错误升级成进程崩溃，登记）；② **从不清空**
//!   （删技能后留残影；oracle 只有 `:3684` 一个写点）；③ 下游 `GetAttackMagic`/`GetHitMode`
//!   （模式 4/5/8/12）/`SkillAttackDamage` 读它——消费接线在后续批。
//! - `SpeedPoint` 不受技能被动影响（只有职业底 + `AddAbil.SPEED`）。

use crate::record::MagicRcd;

/// `MagicConst.SKILL_ONESWORD`（基本剑法，`MagicConst.cs:16`）。
pub const SKILL_ONESWORD: u16 = 3;
/// `MagicConst.SKILL_ILKWANG`（精神力战法，`MagicConst.cs:20`）。
pub const SKILL_ILKWANG: u16 = 4;
/// `MagicConst.SKILL_YEDO`（攻杀剑法，`MagicConst.cs:32`）。
pub const SKILL_YEDO: u16 = 7;
/// `MagicConst.SKILL_FIRESWORD`（烈火剑法，`MagicConst.cs:108`）。
pub const SKILL_FIRESWORD: u16 = 26;
/// `MagicConst.SKILL_ERGUM`（刺杀剑术，`MagicConst.cs:52`）。
pub const SKILL_ERGUM: u16 = 12;
/// `MagicConst.SKILL_BANWOL`（半月弯刀，`MagicConst.cs:104`）。
pub const SKILL_BANWOL: u16 = 25;
/// `MagicConst.SKILL_CROSSMOON`（逐日剑法，`MagicConst.cs:159`）。
pub const SKILL_CROSSMOON: u16 = 34;
/// `MagicConst.SKILL_MOOTEBO`（野蛮冲撞，`MagicConst.cs:112`）。
pub const SKILL_MOOTEBO: u16 = 27;
/// `MagicConst.SKILL_TWINBLADE`（狂风斩，`MagicConst.cs:162`）。
pub const SKILL_TWINBLADE: u16 = 38;
/// `MagicConst.SKILL_43`（破空剑，`MagicConst.cs:166`；ClientSpellXY 显式 case `:1253-1266`）。
pub const SKILL_43: u16 = 43;
/// `MagicArr = new UserMagic[50]`（`PlayObject.cs:1041`）。
pub const MAGIC_ARR_LEN: usize = 50;
/// `MessageSettings.DEFHIT`（`MessageSettings.cs:10`；`HitPlus = DEFHIT + Level`）。
pub const DEF_HIT: u8 = 5;

/// `RecalcHitSpeed` 的技能被动输出（`PlayObject` 上的 `HitPoint/HitPlus/HitDouble/AttackSkill*` 增量）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SkillPassives {
    /// 加到 `HitPoint` 上的技能增量（职业底与 `AddAbil.HIT` 由 [`crate::ability`] 叠加）。
    pub hit_point: u8,
    /// `PlayObject.HitPlus`（`RecalcHitSpeed` 顶部清零；攻杀支置 `DEFHIT+L`）。
    pub hit_plus: u8,
    /// `PlayObject.HitDouble`（顶部清零；烈火支置 `4+4L`）。
    pub hit_double: u8,
    /// `PlayObject.AttackSkillCount`（攻杀支置 `7-L`）。
    pub attack_skill_count: u8,
    /// `PlayObject.AttackSkillPointCount`（攻杀支 `RandomByte(7-L)` 的抽值；`rng=None` 的
    /// 过渡态保持 0——见 `recalc_hit_speed_skills` 的文档）。
    pub attack_skill_point_count: u8,
}

/// `HUtil32.Round`（`(int)Math.Round(r, AwayFromZero)`）：Rust `f64::round` 同为半数远离零。
fn round_away(r: f64) -> i32 {
    r.round() as i32
}

/// `RecalcHitSpeed` 的 `MagicArr` 填充段（`PlayObject.cs:3684`）：**只写不清**；
/// `mag_idx >= 50` 的条目**跳过**（oracle 越界崩溃；本仓登记不崩）。
///
/// 与 [`recalc_hit_speed_skills`] 拆开是为了登录装配：登录的被动在 `recalc_for_session` 前算
/// （需要 `world.rng`），会话构造时只**补填** `MagicArr`，**不能**重算被动（否则攻杀会二次抽数）。
pub fn fill_magic_arr(arr: &mut [Option<MagicRcd>], magics: &[Option<MagicRcd>]) {
    for m in magics.iter().flatten() {
        match arr.get_mut(usize::from(m.mag_idx)) {
            Some(slot) => *slot = Some(m.clone()),
            None => crate::glog!(
                "WRN",
                "RecalcHitSpeed：MagIdx={} >= {MAGIC_ARR_LEN}（oracle MagicArr 越界；本仓跳过并登记）",
                m.mag_idx
            ),
        }
    }
}

/// `PlayObject.RecalcHitSpeed` 的**技能循环**（`:3681-3712`）：填 `MagicArr`（**不清空**）并返回技能被动。
///
/// `rng` = `world.rng`（与其它取数同一流）。**攻杀支每次调用恰抽 1 次** `RandomByte(7-L)`
/// （`PlayObject.cs:3704-3706`；`Level=0` 也抽——见 `case SKILL_YEDO` 的门位）。`None` = **3b-1 过渡态**
/// （签名/透传先落、抽数后接）：此时 `attack_skill_point_count` 保持 0，调用方**不得**在生产路径传 None。
pub fn recalc_hit_speed_skills(
    magics: &[Option<MagicRcd>],
    arr: &mut [Option<MagicRcd>],
    rng: Option<&mut dyn mir2_shared::rng::RandomSource>,
) -> SkillPassives {
    fill_magic_arr(arr, magics);
    let mut rng = rng;
    let mut out = SkillPassives::default();
    for m in magics.iter().flatten() {
        let level = i32::from(m.level);
        match m.mag_idx {
            SKILL_ONESWORD => {
                if level > 0 {
                    out.hit_point = out
                        .hit_point
                        .wrapping_add(round_away(9.0 / 3.0 * f64::from(level)) as u8);
                }
            }
            SKILL_ILKWANG => {
                if level > 0 {
                    out.hit_point = out
                        .hit_point
                        .wrapping_add(round_away(8.0 / 3.0 * f64::from(level)) as u8);
                }
            }
            SKILL_YEDO => {
                // oracle `PlayObject.cs:3699-3707`：**只有 `HitPoint += L` 在 `if (Level > 0)` 内**；
                // `HitPlus = DEFHIT + L`、`AttackSkillCount = 7 - L`（以及 `RandomByte(7-L)`，3b 接）
                // 在门**外** —— Level=0 也会置/抽。
                if level > 0 {
                    out.hit_point = out.hit_point.wrapping_add(level as u8);
                }
                out.hit_plus = DEF_HIT.saturating_add(level as u8);
                out.attack_skill_count = 7u8.wrapping_sub(level as u8);
                // `AttackSkillPointCount = RandomByte(AttackSkillCount)`（`PlayObject.cs:3706`）：
                // 在 Level 门外 ⇒ **L=0 也抽**；`RandomByte(v)` = `random.Next(v)`（v=0 也会推进采样）。
                if let Some(r) = rng.as_deref_mut() {
                    out.attack_skill_point_count =
                        r.random_below(i32::from(out.attack_skill_count)) as u8;
                }
            }
            SKILL_FIRESWORD => {
                out.hit_double = 4u8.wrapping_add((level * 4) as u8);
            }
            _ => {}
        }
    }
    out
}

/// `GetHitMode` 的**技能态**（`PlayObject.Attack.cs:80-138`）——**命令时刻**会话里的六个条件项：
/// `MagicArr` 的 `ergum/banwol/crossmoon`（`arr[id].is_some()`；IT-17b）+ 三个战斗态
/// `PowerHit` / `FireHitSkill` / `TwinHitSkill`（卡 `openmir2-attack-battle-state`）。
///
/// 返回的是**消费前**的值（oracle `AttackDir` 走到 `:73` 之前的状态）。发帧必须过
/// [`game_svr::attackwire::action_sm_ident`]——它按 oracle 的语句序先推「`GetAttackPowerHit` 之后」的值。
#[must_use]
pub fn hit_skill_state(magic: &crate::readbook::MagicState) -> game_svr::attackwire::HitSkillState {
    game_svr::attackwire::HitSkillState {
        power_hit: magic.power_hit,
        fire_hit_skill: magic.fire_hit_skill,
        twin_hit_skill: magic.twin_hit_skill,
        ergum: magic
            .arr
            .get(usize::from(SKILL_ERGUM))
            .is_some_and(Option::is_some),
        banwol: magic
            .arr
            .get(usize::from(SKILL_BANWOL))
            .is_some_and(Option::is_some),
        crossmoon: magic
            .arr
            .get(usize::from(SKILL_CROSSMOON))
            .is_some_and(Option::is_some),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **IT-17b 3b**：带计数的随机源（只数 `random_below` 调用——攻杀 `RandomByte` 走这一支），
    /// 值用同种子 `RandomNumber` 委托，便于与独立重放流逐次对照。
    struct CountingRng {
        inner: mir2_shared::rng::RandomNumber,
        below_calls: usize,
        values: Vec<i32>,
    }

    impl CountingRng {
        fn new(seed: i32) -> Self {
            Self {
                inner: mir2_shared::rng::RandomNumber::with_seed(seed),
                below_calls: 0,
                values: Vec::new(),
            }
        }
    }

    impl mir2_shared::rng::RandomSource for CountingRng {
        fn random(&mut self) -> i32 {
            self.inner.random()
        }
        fn random_below(&mut self, value: i32) -> i32 {
            self.below_calls += 1;
            let v = self.inner.random_below(value);
            self.values.push(v);
            v
        }
        fn random_range(&mut self, min_value: i32, max_value: i32) -> i32 {
            self.inner.random_range(min_value, max_value)
        }
        fn next_double(&mut self) -> f64 {
            self.inner.next_double()
        }
    }

    fn yedo(level: u8) -> Option<MagicRcd> {
        Some(MagicRcd {
            mag_idx: SKILL_YEDO,
            level,
            magic_key: 0,
            tran_point: 0,
        })
    }

    /// **3b 用例①**：带攻杀（L=2，`7-L=5`）**每次 Recalc 恰抽 1 次**；两次 Recalc ⇒ 记录器 2 抽，
    /// 值与同种子独立重放逐次相等，且 `attack_skill_point_count` = 第二次抽值。
    ///
    /// 红检：删 `if let Some(r) = rng…` 抽（或把 `rng` 恒 None）⇒ 记录器 0 抽、断言红。
    #[test]
    fn yedo_recalc_draws_once_per_recalc() {
        let mut sg = crate::tests::test_session_ground(1);
        sg.equip.job = 0;
        sg.magic.list = vec![yedo(2)];
        let catalog = game_svr::ability::StdItemCatalog::new();
        let seed = 20261120;
        let mut rng = CountingRng::new(seed);
        for _ in 0..2 {
            let _ = crate::recalc_session_ability(&mut sg, &catalog, None, None, Some(&mut rng));
        }
        assert_eq!(rng.below_calls, 2, "两次 Recalc ⇒ 恰 2 抽（每次 1 次）");
        let mut replay = mir2_shared::rng::RandomNumber::with_seed(seed);
        let v1 = replay.random_below(5);
        let v2 = replay.random_below(5);
        assert_eq!(rng.values, vec![v1, v2], "逐次值与同种子重放相等");
        assert_eq!(
            i32::from(sg.magic.passives.attack_skill_point_count),
            v2,
            "AttackSkillPointCount = 第二次抽值"
        );
        assert_eq!(sg.magic.passives.attack_skill_count, 5, "Count = 7-L");
    }

    /// **3b 用例②**：攻杀 L=0 **仍抽 1 次**（`RandomByte(7-L)` 在 `Level>0` 门外）。
    ///
    /// 红检：把抽数塞回 `if level > 0` 门内 ⇒ 记录器 0 抽、断言红。
    #[test]
    fn yedo_level_zero_still_draws_once() {
        let mut sg = crate::tests::test_session_ground(1);
        sg.equip.job = 0;
        sg.magic.list = vec![yedo(0)];
        let catalog = game_svr::ability::StdItemCatalog::new();
        let mut rng = CountingRng::new(7);
        let _ = crate::recalc_session_ability(&mut sg, &catalog, None, None, Some(&mut rng));
        assert_eq!(rng.below_calls, 1, "L=0 也抽 1 次");
        assert_eq!(sg.magic.passives.attack_skill_count, 7);
        assert_eq!(
            i32::from(sg.magic.passives.attack_skill_point_count),
            rng.values[0]
        );
    }

    /// **3b 用例③**：不含攻杀 ⇒ 记录器 **0 抽**（0 抽由记录器自证，不靠"没看到数"）。
    ///
    /// 红检：把抽数挪到技能循环外（无条件抽）⇒ 本用例红。
    #[test]
    fn no_yedo_draws_zero() {
        let mut sg = crate::tests::test_session_ground(1);
        sg.equip.job = 0;
        sg.magic.list = vec![
            m(SKILL_ONESWORD, 3),
            m(SKILL_ILKWANG, 3),
            m(SKILL_FIRESWORD, 2),
        ];
        let catalog = game_svr::ability::StdItemCatalog::new();
        let mut rng = CountingRng::new(9);
        let _ = crate::recalc_session_ability(&mut sg, &catalog, None, None, Some(&mut rng));
        assert_eq!(rng.below_calls, 0, "无攻杀 ⇒ 0 抽");
        assert_eq!(sg.magic.passives.hit_point, 9 + 8);
    }

    fn m(id: u16, level: u8) -> Option<MagicRcd> {
        Some(MagicRcd {
            mag_idx: id,
            level,
            magic_key: 0,
            tran_point: 0,
        })
    }

    fn arr() -> Vec<Option<MagicRcd>> {
        vec![None; MAGIC_ARR_LEN]
    }

    /// 四条技能公式逐条（`Round` 用 `AwayFromZero`）：基本剑法 3L、精神力 Round(8/3L)、
    /// 攻杀 L + HitPlus/HitCount、烈火 4+4L。红检：把 9/3 改 8/3 或把 `Round` 改截断 ⇒ 必红。
    #[test]
    fn skill_formulas_match_oracle() {
        let mut a = arr();
        let p = recalc_hit_speed_skills(
            &[
                m(SKILL_ONESWORD, 3),
                m(SKILL_ILKWANG, 3),
                m(SKILL_YEDO, 2),
                m(SKILL_FIRESWORD, 2),
            ],
            &mut a,
            None,
        );
        // 3*3=9（基本）+ Round(8/3*3)=8（精神）+ 2（攻杀）= 19。
        assert_eq!(p.hit_point, 19, "HitPoint = 9 + 8 + 2");
        assert_eq!(p.hit_plus, DEF_HIT + 2, "HitPlus = DEFHIT + L");
        assert_eq!(p.attack_skill_count, 5, "AttackSkillCount = 7 - L");
        assert_eq!(p.hit_double, 4 + 2 * 4, "HitDouble = 4 + 4L");
        // 魔法 id 全部进 MagicArr。
        for id in [SKILL_ONESWORD, SKILL_ILKWANG, SKILL_YEDO, SKILL_FIRESWORD] {
            assert_eq!(a[usize::from(id)].as_ref().map(|x| x.mag_idx), Some(id));
        }
    }

    /// Level==0 时：基本/精神力/攻杀**都不加 HitPoint**（三支的 `if (Level > 0)` 门）；
    /// 烈火支无 Level 门（`HitDouble = 4+0`）。
    ///
    /// **旧期望错在哪**（IT-17b 3a 返工）：本用例 v1 断言 L=0 的攻杀 `hit_plus==0 && count==0`，
    /// 把 oracle `PlayObject.cs:3704-3705` **门外的** `HitPlus=DEFHIT+L`/`AttackSkillCount=7-L`
    /// 也当成了门内 ⇒ 用一个错期望钉住了错实现。oracle 只有 `HitPoint += L`（`:3700-3703`）在门内；
    /// L=0 攻杀仍是 `HitPlus=5`、`Count=7`（且 3b 起还会抽 1 次 `RandomByte(7)`）。
    #[test]
    fn level_zero_skills_add_nothing_but_fire_sword() {
        let mut a = arr();
        let p = recalc_hit_speed_skills(
            &[
                m(SKILL_ONESWORD, 0),
                m(SKILL_ILKWANG, 0),
                m(SKILL_YEDO, 0),
                m(SKILL_FIRESWORD, 0),
            ],
            &mut a,
            None,
        );
        assert_eq!(p.hit_point, 0, "三支的 HitPoint 增量都在 Level 门内");
        assert_eq!(p.hit_plus, DEF_HIT, "攻杀 HitPlus 在门外：DEFHIT + 0");
        assert_eq!(p.attack_skill_count, 7, "攻杀 Count 在门外：7 - 0");
        assert_eq!(p.hit_double, 4, "烈火支无 Level 门 ⇒ 4+0");
    }

    /// **`MagicArr` 从不清空**：第二次以**空** MagicList 重算后，旧条目仍在（oracle 只有 `:3684` 一个写点）。
    ///
    /// 红检：在函数开头 `arr.fill(None)` ⇒ 本用例必红。
    #[test]
    fn magic_arr_is_never_cleared() {
        let mut a = arr();
        let _ = recalc_hit_speed_skills(&[m(SKILL_ONESWORD, 1)], &mut a, None);
        assert!(a[usize::from(SKILL_ONESWORD)].is_some());
        let p = recalc_hit_speed_skills(&[], &mut a, None);
        assert_eq!(p, SkillPassives::default(), "空表不加被动");
        assert!(
            a[usize::from(SKILL_ONESWORD)].is_some(),
            "删技能后 MagicArr 仍非空（残影，oracle 原样）"
        );
    }

    /// `hit_skill_state` = `MagicArr` 三条件（12/25/34）+ 三个战斗态（取会话 `MagicState`）。
    ///
    /// **旧期望错在哪**（卡 `openmir2-attack-battle-state`）：v1 用例名 `hit_skill_state_reads_magic_arr_only`，
    /// 断言 `!st.power_hit && !st.fire_hit_skill`（"战斗态不在本批"），把函数里写死的两个 `false` 钉住——
    /// 那是 IT-17b 当时的批次边界，不是 oracle 行为（`GetHitMode` 的 `case 3/7/9` 各读各的战斗态）。
    /// 自本卡起三个战斗态由会话的 `power_hit` / `fire_hit_skill` / `twin_hit_skill` 供给。
    ///
    /// 红检：任一字段回 `false` 或接错会话字段（如 `fire_hit_skill: magic.twin_hit_skill`）⇒ 对应行红。
    #[test]
    fn hit_skill_state_reads_magic_arr_and_battle_state() {
        let mut sg = crate::readbook::MagicState::default();
        sg.arr[usize::from(SKILL_ERGUM)] = m(SKILL_ERGUM, 1);
        let st = hit_skill_state(&sg);
        assert!(st.ergum && !st.banwol && !st.crossmoon, "MagicArr 三条件");
        assert!(
            !st.power_hit && !st.fire_hit_skill && !st.twin_hit_skill,
            "没充能 ⇒ 三个战斗态都假"
        );
        // 逐个置位（防串线）。
        sg.power_hit = true;
        let st = hit_skill_state(&sg);
        assert!(
            st.power_hit && !st.fire_hit_skill && !st.twin_hit_skill,
            "只置 PowerHit"
        );
        sg.fire_hit_skill = true;
        let st = hit_skill_state(&sg);
        assert!(
            st.power_hit && st.fire_hit_skill && !st.twin_hit_skill,
            "PowerHit + FireHitSkill"
        );
        sg.twin_hit_skill = true;
        let st = hit_skill_state(&sg);
        assert!(
            st.twin_hit_skill,
            "TwinHitSkill 取会话 magic.twin_hit_skill"
        );
        assert!(
            st.ergum && !st.banwol && !st.crossmoon,
            "战斗态不串进 MagicArr 三条件"
        );
        // `MagicArr` 全空的三条件照旧为假（战斗态不影响）。
        let empty = crate::readbook::MagicState {
            power_hit: true,
            fire_hit_skill: true,
            twin_hit_skill: true,
            ..crate::readbook::MagicState::default()
        };
        let st = hit_skill_state(&empty);
        assert!(!st.ergum && !st.banwol && !st.crossmoon);
    }

    /// **跨 Recalc 的顺序例**：两次重算用**不同**技能 ⇒ `arr` 里应**同时**留两次的条目
    /// （「只写不清」的直接后果，不是第二次覆盖第一次）。红检：在函数开头 `arr.fill(None)` 或
    /// 每次只写当前项（先清再写）⇒ 本用例必红。
    #[test]
    fn magic_arr_keeps_entries_across_recalcs() {
        let mut a = arr();
        let _ = recalc_hit_speed_skills(&[m(SKILL_ONESWORD, 1)], &mut a, None);
        let _ = recalc_hit_speed_skills(&[m(SKILL_ILKWANG, 1)], &mut a, None);
        assert!(
            a[usize::from(SKILL_ONESWORD)].is_some(),
            "第一次的条目必须在（不清空）"
        );
        assert!(a[usize::from(SKILL_ILKWANG)].is_some(), "第二次的条目也在");
    }

    /// **`MagIdx >= 50` 不崩、不写**（oracle 越界抛异常；本仓跳过并 WRN——登记的原样差异）。
    #[test]
    fn magic_arr_ignores_id_out_of_range() {
        let mut a = arr();
        let p = recalc_hit_speed_skills(&[m(50, 1), m(SKILL_ONESWORD, 1)], &mut a, None);
        assert_eq!(p.hit_point, 3, "越界条目不参与；合法条目照算");
        assert!(a.iter().all(|x| x.as_ref().map(|v| v.mag_idx) != Some(50)));
        assert!(a[usize::from(SKILL_ONESWORD)].is_some());
    }

    /// **会话级接线**（IT-17b）：`recalc_session_ability` 把技能被动带进 `752` 的
    /// `Tag = MakeWord(HitPoint, SpeedPoint)`，并填 `MagicArr`；删技能后 `MagicArr` 仍有残影。
    ///
    /// 红检：`recalc_session_ability` 不传 `skill`（回 `with_prior`）⇒ 第一步 `sub.hit_point` 断言红；
    /// 在 `recalc_hit_speed_skills` 开头清空 `arr` ⇒ 第四步断言红。
    #[test]
    fn session_recalc_feeds_subability_and_magic_arr() {
        use mir2_protocol::frame::CommandMessage;
        let mut sg = crate::tests::test_session_ground(1);
        sg.equip.job = 0;
        let catalog = game_svr::ability::StdItemCatalog::new();
        let _ = crate::recalc_session_ability(&mut sg, &catalog, None, None, None);
        let h0 = sg.sub.hit_point;
        let s0 = sg.sub.speed_point;
        // 学基本剑法 L3 ⇒ HitPoint +9（`PlayObject.cs:3687-3692`）。
        sg.magic.list = vec![Some(MagicRcd {
            mag_idx: SKILL_ONESWORD,
            level: 3,
            magic_key: 0,
            tran_point: 0,
        })];
        let _ = crate::recalc_session_ability(&mut sg, &catalog, None, None, None);
        assert_eq!(sg.magic.passives.hit_point, 9, "技能被动 3L=9");
        assert_eq!(
            sg.sub.hit_point,
            h0.wrapping_add(9),
            "752 HitPoint 必须含技能被动"
        );
        assert_eq!(sg.sub.speed_point, s0, "技能不改 SpeedPoint");
        assert!(
            sg.magic.arr[usize::from(SKILL_ONESWORD)].is_some(),
            "MagicArr 填了基本剑法"
        );
        // 752 帧：`Tag = MakeWord(HitPoint, SpeedPoint)`（`PlayObject.Message.cs:1675`）。
        let body = game_svr::smframe::sm_subability(
            sg.sub.anti_magic,
            sg.sub.hit_point,
            sg.sub.speed_point,
            sg.sub.anti_poison,
            (sg.sub.poison_recover & 0xFF) as u8,
            (sg.sub.health_recover & 0xFF) as u8,
            (sg.sub.spell_recover & 0xFF) as u8,
        );
        let m = CommandMessage::from_bytes(&body).expect(">=12B");
        // oracle 调用 `MakeMessage(SM_SUBABILITY, MakeLong(AntiMagic,0), MakeWord(HitPoint,SpeedPoint),
        // MakeWord(AntiPoison,PoisonRecover))` ⇒ 线上 **`Param`** = HitPoint(lo)/SpeedPoint(hi)
        // （oracle 源码里该实参位置上写作 `nParam`；`0` 是 `Recog` 槽）。`Tag` 是 AntiPoison/PoisonRecover。
        assert_eq!(
            m.param,
            u16::from(sg.sub.hit_point) | (u16::from(sg.sub.speed_point) << 8),
            "752 Param 的低/高字节 = HitPoint/SpeedPoint"
        );
        assert_eq!(
            m.tag,
            u16::from(sg.sub.anti_poison) | ((sg.sub.poison_recover & 0xFF) << 8),
            "752 Tag = AntiPoison/PoisonRecover"
        );
        // 删技能（MagicList 清空）后再重算：被动归零，但 MagicArr 留残影（oracle 从不清空）。
        sg.magic.list.clear();
        let _ = crate::recalc_session_ability(&mut sg, &catalog, None, None, None);
        assert_eq!(sg.magic.passives.hit_point, 0);
        assert_eq!(sg.sub.hit_point, h0);
        assert!(
            sg.magic.arr[usize::from(SKILL_ONESWORD)].is_some(),
            "删技能后 MagicArr 仍非空（残影）"
        );
    }

    /// Round 的半数行为（精神力 L1：8/3=2.667⇒3；L2：5.333⇒5；L3：8）——与 oracle `HUtil32.Round` 同。
    #[test]
    fn spirit_round_is_away_from_zero() {
        for (level, want) in [(1u8, 3u8), (2, 5), (3, 8)] {
            let mut a = arr();
            let p = recalc_hit_speed_skills(&[m(SKILL_ILKWANG, level)], &mut a, None);
            assert_eq!(p.hit_point, want, "精神力 L{level}");
        }
    }
}
