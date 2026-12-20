//! `openmir2-m3-attack-magic-wiring`（**第一片：攻击派发**）：客户端攻击命令
//! （`CM_HIT`/`CM_HEAVYHIT`/`CM_BIGHIT`/`CM_POWERHIT`/`CM_LONGHIT`/`CM_WIDEHIT`/`CM_FIREHIT`/
//! `CM_CRSHIT`/`CM_TWINHIT`）的**纯函数接缝**（不含 I/O / 世界状态）。
//!
//! 移植源（逐条照 oracle，不按常识重推）：
//!
//! - **入帧映射**（`WorldServer.cs:959-981`，与 `CM_TURN/WALK/RUN` 同段）：
//!   `SendMsg(playObject, Ident, Tag, LoWord(Recog), HiWord(Recog), 0)`
//!   ⇒ `nX = LoWord(Recog)`、`nY = HiWord(Recog)`、`nDir = (byte)Tag`。
//! - **派发**（`PlayObject.Message.cs:1221-1230`）：9 条 ident **归一个处理器**
//!   `ClientHitXY(wIdent, nParam1, nParam2, (byte)wParam, LateDelivery, ref delayTime)`；
//!   成功 ⇒ `ActionTick = GetTickCount(); SendSocket(GetGoodTick)`（`+GD` ack）；
//!   失败且 `delayTime == 0` ⇒ `SendRefMsg(RM_MOVEFAIL, …)` ⇒ `SM_MOVEFAIL(28)`（`handle_hit_cmd` 已接 `send_movefail`）。
//! - **命中模式表**（`ClientHitXY` 的 `switch (wIdent)`，`PlayObject.Attack.cs:907-939`）：
//!   `CM_HIT→0`、`CM_HEAVYHIT→1`、`CM_BIGHIT→2`、`CM_POWERHIT→3`、`CM_LONGHIT→4`、
//!   `CM_WIDEHIT→5`、`CM_FIREHIT→7`、`CM_CRSHIT→8`、`CM_TWINHIT→9`（无 6）。
//! - **动作帧 ident**（`PlayObject.Attack.cs:78-120` 的 `GetHitMode`）：把 `wHitMode`
//!   映成 `RM_*`，再由观察者的 `PlayObject.Message.cs:1433-1521` 映成 `SM_HIT` 一类。
//! - **`nX == CurrX && nY == CurrY` 门**（`PlayObject.Attack.cs:884`）：**只有**点在自己所站格
//!   才 `result = true`（随后 `AttackDir(null, wHitMode, nDir)` 取**前方格**的目标）。
//! - **取目标**（`BaseObject.cs:1253-1261` 的 `GetPoseCreate` + `BaseObject.cs:977-1030` 的
//!   `GetFrontPosition`）：`Envir.GetMovingObject(frontX, frontY, true)` = 前方格里**首个**
//!   `!Ghost && !Death` 的对象。
//!
//! # 登记（偏离/未接，不静默）
//!
//! - **限速/超速（MG-52 对账定案 2026-11-27）**：`CheckActionStatus` + `AttackTick`/
//!   `HitIntervalTime`/`HitSpeed` + `AttackCount`/`OverSpeedCount`/`BoEmergencyClose` =
//!   **oracle 死代码**（`CloseSpeedHackCheck` 缺省 `true` 且无配置读点 ⇒ 门恒假，
//!   `GameSvrConf.cs:1920`/`SystemShare.cs:191`，见 `magicwire` 模块头）⇒ Rust 同构
//!   缺省不接。影响面不变：本片恒回 `+GD`，与部署 oracle（门不可达）行为一致。
//! - **技能/装备态**（`GetHitMode` 的 `PowerHit`/`FireHitSkill`/`TwinHitSkill`/`MagicArr[SKILL_ERGUM|
//!   BANWOL|CROSSMOON]` 条件）：由会话派生（`skill_ability::hit_skill_state`；IT-17b 接 12/25/34 三个
//!   `MagicArr` 条件，卡 `openmir2-attack-battle-state` 接 3/7/9 三个战斗态）。`MagicArr` 三条件
//!   不满足 ⇒ 回落 `RM_HIT`；3 / 7 / 9 三个战斗态条件在**唯一调用点恒不成立**（oracle 的语句序，见
//!   [`hit_skill_state_after_get_attack_power_hit`]）⇒ 这三个模式也恒 `RM_HIT`。
//! - **`Success` 支的体力/魔力点**：`HealthTick -= 30` / `SpellTick -= 100` / `SpellTick = max(0,…)`
//!   与 `PerHealth -= 2` / `PerSpell -= 2` 均已在调用方作用（`handle_hit_cmd` ⇒
//!   `stamina::Stamina::on_attack_success` + `recover::Recovery`）。
//! - **`IsProperTarget`/`IsAttackTarget`/`InSafeZone`** 与 PK/红名判定：目标筛选沿用
//!   `GetMovingObject` 的 `!Ghost && !Death`，**不**做安全区/攻击模式过滤（登记）。
//! - **`RM_MOVEFAIL`**：已接（`handle_hit_cmd` 违规点走 `send_movefail` 回 `SM_MOVEFAIL(28)`；`movewire` 模块头同源）。

use mir2_protocol::messages;

/// `Direction` 常量（与 [`crate::movewire`] 同源，避免循环依赖只在测试里解引用）。
const DIR_UP: u8 = 0;
const DIR_UPRIGHT: u8 = 1;
const DIR_RIGHT: u8 = 2;
const DIR_DOWNRIGHT: u8 = 3;
const DIR_DOWN: u8 = 4;
const DIR_DOWNLEFT: u8 = 5;
const DIR_LEFT: u8 = 6;
const DIR_UPLEFT: u8 = 7;

/// 本片派发的 9 条攻击 ident（`PlayObject.Message.cs:1221-1230` 的 `case` 列）。
pub const HIT_IDENTS: [u16; 9] = [
    messages::CM_HIT,
    messages::CM_HEAVYHIT,
    messages::CM_BIGHIT,
    messages::CM_POWERHIT,
    messages::CM_LONGHIT,
    messages::CM_WIDEHIT,
    messages::CM_FIREHIT,
    messages::CM_CRSHIT,
    messages::CM_TWINHIT,
];

/// `ident` 是否属于 9 条攻击命令。
#[must_use]
pub fn is_hit_ident(ident: u16) -> bool {
    HIT_IDENTS.contains(&ident)
}

/// `ClientHitXY` 的 `switch (wIdent)`（`PlayObject.Attack.cs:907-939`）：`ident → wHitMode`。
///
/// 非攻击 ident ⇒ `None`（调用方不得猜）。
#[must_use]
pub fn hit_mode(ident: u16) -> Option<i16> {
    match ident {
        messages::CM_HIT => Some(0),
        messages::CM_HEAVYHIT => Some(1),
        messages::CM_BIGHIT => Some(2),
        messages::CM_POWERHIT => Some(3),
        messages::CM_LONGHIT => Some(4),
        messages::CM_WIDEHIT => Some(5),
        messages::CM_FIREHIT => Some(7),
        messages::CM_CRSHIT => Some(8),
        messages::CM_TWINHIT => Some(9),
        _ => None,
    }
}

/// `ClientHitXY` 的成功门（`PlayObject.Attack.cs:883`）：`nX == CurrX && nY == CurrY`。
#[must_use]
pub fn at_self(nx: i32, ny: i32, cur_x: i32, cur_y: i32) -> bool {
    nx == cur_x && ny == cur_y
}

/// `BaseObject.GetFrontPosition`（`BaseObject.cs:977-1030`）：按 `Dir` 取前方相邻格；越界时
/// oracle 的 `nX/nY` **保持 CurrX/CurrY**（每个 `case` 内的边界 `if` 不满足就不动）。
/// 非法 `Dir`（>7）无 `default` ⇒ 同样原地。
#[must_use]
pub fn front_position(dir: u8, x: i32, y: i32, width: i32, height: i32) -> (i32, i32) {
    match dir {
        DIR_UP if y > 0 => (x, y - 1),
        DIR_UPRIGHT if x < width - 1 && y > 0 => (x + 1, y - 1),
        DIR_RIGHT if x < width - 1 => (x + 1, y),
        DIR_DOWNRIGHT if x < width - 1 && y < height - 1 => (x + 1, y + 1),
        DIR_DOWN if y < height - 1 => (x, y + 1),
        DIR_DOWNLEFT if x > 0 && y < height - 1 => (x - 1, y + 1),
        DIR_LEFT if x > 0 => (x - 1, y),
        DIR_UPLEFT if x > 0 && y > 0 => (x - 1, y - 1),
        _ => (x, y),
    }
}

/// `GetHitMode` 需要的技能/装备运行态（`PlayObject.Attack.cs:80-138` 的条件项）。
///
/// 条件不满足时 oracle **保留初值 `RM_HIT`**（`int wIdent = Messages.RM_HIT;`）。生产路径由会话派生
/// （`skill_ability::hit_skill_state`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HitSkillState {
    /// `PlayObject.PowerHit`（攻杀剑术 `SKILL_YEDO` 触发）。
    pub power_hit: bool,
    /// `PlayObject.FireHitSkill`（烈火剑法 `SKILL_FIRESWORD`）。
    pub fire_hit_skill: bool,
    /// `PlayObject.TwinHitSkill`（狂风斩 `SKILL_TWINBLADE`；卡 `openmir2-attack-battle-state`）。
    pub twin_hit_skill: bool,
    /// `MagicArr[SKILL_ERGUM] != null`（刺杀剑术）。
    pub ergum: bool,
    /// `MagicArr[SKILL_BANWOL] != null`（半月弯刀）。
    pub banwol: bool,
    /// `MagicArr[SKILL_CROSSMOON] != null`（逐日剑法）。
    pub crossmoon: bool,
}

/// `PlayObject.GetHitMode(wHitMode)`（`PlayObject.Attack.cs:80-138`）：`wHitMode → RM_*`。
///
/// 条件不满足时保留初值 `RM_HIT`（**不**回落到同模式，见 oracle 的 `int wIdent = RM_HIT`）。
/// `case 9` 是 `if (TwinHitSkill)`（`:124-128`），不是无条件支。
///
/// 这是 `GetHitMode` 的**孤立语义**——喂什么状态就按什么状态判。宿主发帧**不得**直接拼
/// `sm_ident_for_rm(rm_action_ident(..))`：那会绕过 oracle 调用点的语句序（见
/// [`hit_skill_state_after_get_attack_power_hit`]），必须走 [`action_sm_ident`]。
#[must_use]
pub fn rm_action_ident(mode: i16, skill: HitSkillState) -> u16 {
    match mode {
        1 => messages::RM_HEAVYHIT,
        2 => messages::RM_BIGHIT,
        3 if skill.power_hit => messages::RM_SPELL2,
        4 if skill.ergum => messages::RM_LONGHIT,
        5 if skill.banwol => messages::RM_WIDEHIT,
        7 if skill.fire_hit_skill => messages::RM_FIREHIT,
        8 if skill.crossmoon => messages::RM_CRSHIT,
        9 if skill.twin_hit_skill => messages::RM_TWINHIT,
        _ => messages::RM_HIT,
    }
}

/// **卡 `openmir2-attack-battle-state`（X1）——动作帧口径的唯一出处。**
///
/// oracle `PlayObject.AttackDir`（`src/M2Server/Player/PlayObject.Attack.cs:24-78`）的语句序：
///
/// ```text
/// :73  int nPower = GetAttackPowerHit(wHitMode, GetBaseAttackPoewr(), attackTarget, ref canHit);
/// :74  SkillAttackDamage(wHitMode, nPower);
/// :75  AttackDir(attackTarget, nPower, nDir);
/// :76  SendAttackMsg(GetHitMode(wHitMode), Dir, CurrX, CurrY);
/// ```
///
/// `GetAttackPowerHit`（`:579-627`）在模式 3 / 7 / 9 且对应标志为真时**先清标志**（目标非空支
/// `:587` / `:592` / `:598`，目标为空支 `:610` / `:615` / `:619`；`:73` 到 `:76` 之间没有任何置位点）
/// ⇒ `:76` 的 `GetHitMode`——全仓**唯一**调用点——读到的是清**之后**的值 ⇒ 本调用点 3 / 7 / 9 恒
/// `RM_HIT`，`RM_SPELL2` / `RM_FIREHIT` / `RM_TWINHIT` 不可达。
///
/// 本仓的动作帧在命令时刻发（`lib.rs` 的 `handle_hit_cmd`）、消费在世界下一 tick ⇒ 这里按 `:73` 的
/// 同一条规则**就地推**「`GetAttackPowerHit` 之后」的三个战斗态。只推不改：入参、会话、世界副本都不动
/// （真正的消费与伤害加成仍在世界结算里）。
///
/// **别"修"**：把它改回直接用入参（= 命令时刻、消费**前**的标志）会让攻杀 / 烈火 / 狂风斩的消费击多发
/// `SM_POWERHIT` / `SM_FIREHIT` / `SM_TWINHIT`——那是相对 oracle 的帧面偏离，不是修复。
/// [`tests::host_action_frame_follows_oracle_statement_order`] 与 `lib.rs` 的
/// `abs_hit_frame_*` 用例会红，失败信息指回 `:73` → `:76`。
#[must_use]
pub fn hit_skill_state_after_get_attack_power_hit(
    mode: i16,
    skill: HitSkillState,
) -> HitSkillState {
    let mut after = skill;
    match mode {
        3 => after.power_hit = false,
        7 => after.fire_hit_skill = false,
        9 => after.twin_hit_skill = false,
        _ => {}
    }
    after
}

/// 观察者的 `PlayObject.Message.cs:1433-1521`：`RM_HIT` → `SM_HIT`（`GetMessage` 的 `case` 表）。
///
/// 表内遗漏（如 `RM_POWERHIT`）**不猜**：回落 `SM_HIT`（oracle 侧不存在这条 `RM` 的处理器 ⇒
/// 收不到帧；这里只在显式已知的 9 条上调用，回落支仅作防御）。
#[must_use]
pub fn sm_ident_for_rm(rm: u16) -> u16 {
    match rm {
        messages::RM_HEAVYHIT => messages::SM_HEAVYHIT,
        messages::RM_BIGHIT => messages::SM_BIGHIT,
        messages::RM_SPELL2 => messages::SM_POWERHIT,
        messages::RM_LONGHIT => messages::SM_LONGHIT,
        messages::RM_WIDEHIT => messages::SM_WIDEHIT,
        messages::RM_FIREHIT => messages::SM_FIREHIT,
        messages::RM_CRSHIT => messages::SM_CRSHIT,
        messages::RM_TWINHIT => messages::SM_TWINHIT,
        _ => messages::SM_HIT,
    }
}

/// `ClientHitXY` 成功支发出的**动作帧** ident——宿主发帧的**唯一**入口。
///
/// = oracle `PlayObject.Attack.cs:76` 那一调用的等价物：先按 `:73` 的 `GetAttackPowerHit` 推
/// 「消费后」的战斗态（[`hit_skill_state_after_get_attack_power_hit`]），再 `GetHitMode`
/// （[`rm_action_ident`]），最后过观察者的 `RM_* → SM_*` 表。`skill` 传**命令时刻**（会话里）的值。
#[must_use]
pub fn action_sm_ident(mode: i16, skill: HitSkillState) -> u16 {
    sm_ident_for_rm(rm_action_ident(
        mode,
        hit_skill_state_after_get_attack_power_hit(mode, skill),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nine_hit_idents_and_modes() {
        let want = [
            (messages::CM_HIT, 0),
            (messages::CM_HEAVYHIT, 1),
            (messages::CM_BIGHIT, 2),
            (messages::CM_POWERHIT, 3),
            (messages::CM_LONGHIT, 4),
            (messages::CM_WIDEHIT, 5),
            (messages::CM_FIREHIT, 7),
            (messages::CM_CRSHIT, 8),
            (messages::CM_TWINHIT, 9),
        ];
        assert_eq!(HIT_IDENTS.len(), want.len(), "9 条 ident");
        for (ident, mode) in want {
            assert!(is_hit_ident(ident), "ident={ident} 应属攻击");
            assert_eq!(hit_mode(ident), Some(mode), "ident={ident} 的模式");
        }
        // 非攻击 ident 不猜
        assert!(!is_hit_ident(messages::CM_WALK));
        assert_eq!(hit_mode(messages::CM_WALK), None);
        assert_eq!(hit_mode(0), None);
    }

    /// 只置第 `j` 个标志（0 PowerHit / 1 FireHitSkill / 2 TwinHitSkill / 3 Ergum / 4 Banwol / 5 Crossmoon）。
    fn only(j: usize) -> HitSkillState {
        let mut s = HitSkillState::default();
        match j {
            0 => s.power_hit = true,
            1 => s.fire_hit_skill = true,
            2 => s.twin_hit_skill = true,
            3 => s.ergum = true,
            4 => s.banwol = true,
            5 => s.crossmoon = true,
            _ => unreachable!(),
        }
        s
    }

    fn all_on() -> HitSkillState {
        HitSkillState {
            power_hit: true,
            fire_hit_skill: true,
            twin_hit_skill: true,
            ergum: true,
            banwol: true,
            crossmoon: true,
        }
    }

    /// `GetHitMode` 的孤立语义（喂什么状态就按什么状态判）：条件不满足保留初值 `RM_HIT`，
    /// 条件满足给对应 `RM_*`。
    ///
    /// **旧期望错在哪**（卡 `openmir2-attack-battle-state`，oracle `PlayObject.Attack.cs:124-128`）：
    /// 本用例 v1 在「无条件支」里断言 `rm_action_ident(9, none) == RM_TWINHIT`，把 case 9 的
    /// **无条件**实现钉住了。oracle 是 `case 9: if (TwinHitSkill) wIdent = RM_TWINHIT;`——没充能时
    /// 保留初值 `RM_HIT`。旧实现等于「没放狂风斩也发狂风斩帧」，是相对 oracle 的反向偏差。
    #[test]
    fn hit_mode_conditions_fall_back_to_rm_hit() {
        let none = HitSkillState::default();
        // 无条件支（oracle `:85-90` 只有 0 / 1 / 2 三条）。
        assert_eq!(rm_action_ident(0, none), messages::RM_HIT);
        assert_eq!(rm_action_ident(1, none), messages::RM_HEAVYHIT);
        assert_eq!(rm_action_ident(2, none), messages::RM_BIGHIT);
        // 条件支：无技能 / 无充能 ⇒ 回落 RM_HIT（oracle 的初值）。**9 也在其中**。
        for mode in [3, 4, 5, 7, 8, 9] {
            assert_eq!(
                rm_action_ident(mode, none),
                messages::RM_HIT,
                "mode={mode} 条件不满足 ⇒ RM_HIT（PlayObject.Attack.cs:94-134 的 `if` 都不成立）"
            );
        }
        // 条件全满足 ⇒ 对应 RM。
        let all = all_on();
        assert_eq!(rm_action_ident(3, all), messages::RM_SPELL2);
        assert_eq!(rm_action_ident(4, all), messages::RM_LONGHIT);
        assert_eq!(rm_action_ident(5, all), messages::RM_WIDEHIT);
        assert_eq!(rm_action_ident(7, all), messages::RM_FIREHIT);
        assert_eq!(rm_action_ident(8, all), messages::RM_CRSHIT);
        assert_eq!(rm_action_ident(9, all), messages::RM_TWINHIT);
    }

    /// 六个条件**各自独立**（防串线）：每次只置一个标志，只有「模式 ↔ 它自己的标志」那一格给
    /// 特技 `RM`，其余 5 个标志对同一模式都不成立 ⇒ `RM_HIT`。
    ///
    /// 红检：把任一臂的守卫换成别的标志（如 `7 if skill.twin_hit_skill`）⇒ 对应两格红。
    #[test]
    fn hit_mode_six_conditions_are_independent() {
        // (模式, 它自己的标志下标, 条件满足时的 RM)
        let arms: [(i16, usize, u16); 6] = [
            (3, 0, messages::RM_SPELL2),
            (7, 1, messages::RM_FIREHIT),
            (9, 2, messages::RM_TWINHIT),
            (4, 3, messages::RM_LONGHIT),
            (5, 4, messages::RM_WIDEHIT),
            (8, 5, messages::RM_CRSHIT),
        ];
        for (mode, own, special) in arms {
            for j in 0..6 {
                assert_eq!(
                    rm_action_ident(mode, only(j)),
                    if j == own { special } else { messages::RM_HIT },
                    "mode={mode} + 标志#{j}：{}",
                    if j == own {
                        "自己的标志 ⇒ 特技 RM"
                    } else {
                        "别的标志不顶替 ⇒ RM_HIT"
                    }
                );
            }
        }
    }

    /// **X1（卡 `openmir2-attack-battle-state`）**：`hit_skill_state_after_get_attack_power_hit` 只清
    /// 「本模式自己的那个」标志；别的标志、别的模式都不动。
    ///
    /// 红检：把它写成「三个标志全清」⇒ 模式 3 / 7 / 9 的「另两个仍在」断言红；写成恒等 ⇒ 「自己的被清」红。
    #[test]
    fn statement_order_clears_only_the_own_flag_of_the_mode() {
        let all = all_on();
        let a3 = hit_skill_state_after_get_attack_power_hit(3, all);
        assert!(
            !a3.power_hit && a3.fire_hit_skill && a3.twin_hit_skill,
            "模式 3 只清 PowerHit"
        );
        assert!(
            a3.ergum && a3.banwol && a3.crossmoon,
            "MagicArr 三条件不是战斗态，不动"
        );
        let a7 = hit_skill_state_after_get_attack_power_hit(7, all);
        assert!(
            a7.power_hit && !a7.fire_hit_skill && a7.twin_hit_skill,
            "模式 7 只清 FireHitSkill"
        );
        let a9 = hit_skill_state_after_get_attack_power_hit(9, all);
        assert!(
            a9.power_hit && a9.fire_hit_skill && !a9.twin_hit_skill,
            "模式 9 只清 TwinHitSkill"
        );
        // 其它模式：三个战斗态都不动（`GetAttackPowerHit` 的 switch 无对应臂）。
        for mode in [0, 1, 2, 4, 5, 8, 12, -1, 99] {
            assert_eq!(
                hit_skill_state_after_get_attack_power_hit(mode, all),
                all,
                "mode={mode} 不清任何标志"
            );
        }
        // 没充能 ⇒ 还是没充能。
        assert_eq!(
            hit_skill_state_after_get_attack_power_hit(3, HitSkillState::default()),
            HitSkillState::default()
        );
    }

    /// **X1 牙（卡 `openmir2-attack-battle-state`）**：宿主口径下 3 / 7 / 9 三个模式**恒 `SM_HIT`**——
    /// 哪怕命令时刻三个标志全是真的。
    ///
    /// 这颗牙咬的是「看起来像修复」的改动：有人把 `action_sm_ident` 改成直接用命令时刻的标志
    /// （"充能了就该发烈火帧"）⇒ 本用例红。那不是修复：oracle `PlayObject.Attack.cs:73` 的
    /// `GetAttackPowerHit` 先把标志清掉，`:76` 的 `GetHitMode` 读到的是 false。
    ///
    /// 合并前后线缆上唯一的变化：case 9 不再无条件发 `SM_TWINHIT`。
    #[test]
    fn host_action_frame_follows_oracle_statement_order() {
        let charged = all_on();
        for (mode, name) in [(3i16, "CM_POWERHIT"), (7, "CM_FIREHIT"), (9, "CM_TWINHIT")] {
            assert_eq!(
                action_sm_ident(mode, charged),
                messages::SM_HIT,
                "{name}：oracle PlayObject.Attack.cs:73 GetAttackPowerHit（清标志）先于 :76 GetHitMode（读标志）⇒ RM_HIT；用「命令时刻 / 消费前」的标志发特技帧是偏离 oracle"
            );
        }
        // 没充能也一样（本来就 RM_HIT）。
        for mode in [3i16, 7, 9] {
            assert_eq!(
                action_sm_ident(mode, HitSkillState::default()),
                messages::SM_HIT
            );
        }
        // 对照：`MagicArr` 三条件与三条无条件支不受语句序影响，照常给各自的帧。
        assert_eq!(action_sm_ident(0, charged), messages::SM_HIT);
        assert_eq!(action_sm_ident(1, charged), messages::SM_HEAVYHIT);
        assert_eq!(action_sm_ident(2, charged), messages::SM_BIGHIT);
        assert_eq!(action_sm_ident(4, charged), messages::SM_LONGHIT);
        assert_eq!(action_sm_ident(5, charged), messages::SM_WIDEHIT);
        assert_eq!(action_sm_ident(8, charged), messages::SM_CRSHIT);
    }

    /// 观察者映射表 `RM_* → SM_*`（`PlayObject.Message.cs:1433-1521`）+ 回落。
    ///
    /// **旧期望错在哪**（卡 `openmir2-attack-battle-state`）：v1 断言 `action_sm_ident(9, none) ==
    /// SM_TWINHIT`（无条件 case 9）与 `action_sm_ident(3, all) == SM_POWERHIT`（把「命令时刻的标志」
    /// 直接喂给 `GetHitMode`，漏了 `:73 → :76` 的语句序）。oracle 里这两格都是 `SM_HIT`。表本身没变：
    /// `RM_SPELL2 → SM_POWERHIT` 仍是观察者表的映射，只是该 `RM` 从 `:76` 不可达。
    #[test]
    fn action_sm_ident_matches_observer_table() {
        // 观察者表逐条。
        assert_eq!(
            sm_ident_for_rm(messages::RM_HEAVYHIT),
            messages::SM_HEAVYHIT
        );
        assert_eq!(sm_ident_for_rm(messages::RM_BIGHIT), messages::SM_BIGHIT);
        assert_eq!(sm_ident_for_rm(messages::RM_SPELL2), messages::SM_POWERHIT);
        assert_eq!(sm_ident_for_rm(messages::RM_LONGHIT), messages::SM_LONGHIT);
        assert_eq!(sm_ident_for_rm(messages::RM_WIDEHIT), messages::SM_WIDEHIT);
        assert_eq!(sm_ident_for_rm(messages::RM_FIREHIT), messages::SM_FIREHIT);
        assert_eq!(sm_ident_for_rm(messages::RM_CRSHIT), messages::SM_CRSHIT);
        assert_eq!(sm_ident_for_rm(messages::RM_TWINHIT), messages::SM_TWINHIT);
        // 宿主口径：无技能 / 无充能 ⇒ 0 / 1 / 2 三条无条件支照发，其余全 SM_HIT。
        let none = HitSkillState::default();
        assert_eq!(action_sm_ident(0, none), messages::SM_HIT);
        assert_eq!(action_sm_ident(1, none), messages::SM_HEAVYHIT);
        assert_eq!(action_sm_ident(2, none), messages::SM_BIGHIT);
        for mode in [3, 4, 5, 7, 8, 9] {
            assert_eq!(action_sm_ident(mode, none), messages::SM_HIT, "mode={mode}");
        }
        let all = all_on();
        assert_eq!(action_sm_ident(5, all), messages::SM_WIDEHIT);
        assert_eq!(action_sm_ident(8, all), messages::SM_CRSHIT);
    }

    #[test]
    fn front_position_clamps_at_border_like_oracle() {
        // 8 向（图 10×10，中心 (5,5)）
        assert_eq!(front_position(DIR_UP, 5, 5, 10, 10), (5, 4));
        assert_eq!(front_position(DIR_UPRIGHT, 5, 5, 10, 10), (6, 4));
        assert_eq!(front_position(DIR_RIGHT, 5, 5, 10, 10), (6, 5));
        assert_eq!(front_position(DIR_DOWNRIGHT, 5, 5, 10, 10), (6, 6));
        assert_eq!(front_position(DIR_DOWN, 5, 5, 10, 10), (5, 6));
        assert_eq!(front_position(DIR_DOWNLEFT, 5, 5, 10, 10), (4, 6));
        assert_eq!(front_position(DIR_LEFT, 5, 5, 10, 10), (4, 5));
        assert_eq!(front_position(DIR_UPLEFT, 5, 5, 10, 10), (4, 4));
        // 边界：原地（oracle 的 `if` 不满足 ⇒ nX/nY 保持 CurrX/CurrY）
        assert_eq!(front_position(DIR_UP, 5, 0, 10, 10), (5, 0));
        assert_eq!(front_position(DIR_LEFT, 0, 5, 10, 10), (0, 5));
        assert_eq!(front_position(DIR_RIGHT, 9, 5, 10, 10), (9, 5));
        assert_eq!(front_position(DIR_DOWN, 5, 9, 10, 10), (5, 9));
        // 对角：任一条件不满足即原地
        assert_eq!(front_position(DIR_UPRIGHT, 9, 5, 10, 10), (9, 5));
        assert_eq!(front_position(DIR_UPLEFT, 0, 5, 10, 10), (0, 5));
        // 非法方向：原地
        assert_eq!(front_position(8, 5, 5, 10, 10), (5, 5));
    }

    #[test]
    fn at_self_only_when_same_tile() {
        assert!(at_self(287, 619, 287, 619));
        assert!(!at_self(288, 619, 287, 619));
        assert!(!at_self(287, 618, 287, 619));
    }
}
