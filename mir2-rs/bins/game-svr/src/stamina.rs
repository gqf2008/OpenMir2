//! oracle `BaseObject.Run()`（`src/M2Server/Actor/BaseObject.Base.cs:26-109`）的
//! **体力/魔力点（`HealthTick`/`SpellTick`）段**与玩家 `RunTick` 门模型（T-237 实现）。
//!
//! # oracle 驱动与 `RunTick` 门（锚点均在 base `ec9a233e` 树核实）
//!
//! - `UserProcessor`（`src/GameSrv/Word/Threads/UserProcessor.cs:7`）以 50ms `PeriodicTimer`
//!   驱动 `ProcessPlayObjectData`（`src/GameSrv/Word/WorldServer.cs:754`）。
//! - 切片开头读一次 `dwCurTick`（`WorldServer.cs:758`）；玩家门是
//!   `if ((dwCurTick - playObject.RunTick) > playObject.RunTime)`（`WorldServer.cs:774`，**严格 `>`**），
//!   门内先写 `playObject.RunTick = dwCurTick;`（`:776`），最后 `:826 playObject.Run();`。
//! - 玩家 `PlayObject` 构造（`src/M2Server/Player/PlayObject.cs:898-899`）：
//!   `RunTick = HUtil32.GetTickCount();`（无随机相位）、`RunTime = 250`。
//! - 动作消息入口 `ProcessUserMessage`（`WorldServer.cs:897`）：`CM_*` 先 `SendMsg` 入队，
//!   再过 `:989` `if (!playObject.BoReadyRun) return;` 守卫，第二 `switch`（`:994`）恰 13 个
//!   case（`:996-1008`）执行 `:1009 playObject.RunTick -= 100;`——不以移动/攻击后续是否
//!   被接受为条件，不含 `CM_EAT`/`CM_SPELL`/`CM_HORSERUN`。
//!
//! # 一次 `Run()` 内的体力/魔力点公式（`BaseObject.Base.cs:25-109`）
//!
//! ```text
//! if (!Death) {                                              // :37
//!   recoveryTick = (GetTickCount() - AutoRecoveryTick) / 20  // :39 第一次实读钟 t1
//!   AutoRecoveryTick = GetTickCount()                        // :40 第二次独立读钟 t2
//!   HealthTick += recoveryTick; SpellTick += recoveryTick    // :41-42
//!   if (HP < MaxHP && HealthTick >= HealthFillTime)          // :44-55
//!       HP += MaxHP/75 + 1（夹 MaxHP）; HealthSpellChanged()  // :55
//!   if (MP < MaxMP && SpellTick >= SpellFillTime)            // :57-68
//!       MP += MaxMP/18 + 1（夹 MaxMP）; HealthSpellChanged()  // :68
//!   if (HP == 0) Die()                                       // :70-73（本段不重复死亡结算）
//!   if (HealthTick >= HealthFillTime) HealthTick = 0         // :74-76 清零到 0（不是减阈值）
//!   if (SpellTick  >= SpellFillTime ) SpellTick  = 0         // :78-80 满血满蓝也清零
//! }
//! if (HealthTick < -HealthFillTime && HP > 1) {              // :105-109 在 !Death 外，严格 <
//!   HP -= 1; HealthTick += HealthFillTime; HealthSpellChanged()  // :107-109
//! }
//! ```
//!
//! **真实经过时间，不做 50ms 固定 `+2` 重放**：每次 `Run` 门通过只执行一次本段，
//! `recovery_tick = (t1 - auto_recovery_tick) / 20`（整除 20）。在 200ms world tick 网格上，
//! 静止玩家每 2 拍过一次门（`P = 400ms`，`rec = 20`），动作推进后的间隔可为 `P ≈ 200–400ms`：
//! 闭式 `R_s(P) = 1000·floor(P/20)/P` 在 `P∈[250,400]` 上位于 `[46.33, 50.0]/s`（`P=259` 为下界点），
//! 200ms 网格上的 `P=400ms`（`20/0.4`）与 `P=200ms`（`10/0.2`）都给出 **50/s**；HP `+300` 阈值
//! 在 `P=400ms` 下 `15×0.4s = 6.0s` 名义间隔（Stage 2 A1 12×120s 与独立回放均支持 ~50/s、0 支持 40/s）。
//!
//! **死亡时不推进 `AutoRecoveryTick`**（`:39-40` 在 `if (!Death)` 内）：复活后第一次 `Run()` 的
//! `recoveryTick` 覆盖整段死亡时长（`death_freezes_auto_recovery_tick` 钉住）。
//!
//! # `HealthSpellChanged` 帧口径（本模块的 `changes` 出参）
//!
//! 一次 `Run()` 的 HP 支（`:55`）、MP 支（`:68`）、负值支（`:109`）落在同一个 pending 槽：
//! `SendUpdateMsg` 同 ident 去重 ⇒ **每次 `Run()` 至多一条终态快照** `(WAbil.HP, WAbil.MP, calls)`
//! （`calls` = 该 `Run()` 内 `HealthSpellChanged()` 调用次数，0..=3，通常 1..=2）。
//! 单次执行下 `changes` 长度只会是 **0 或 1**（`stamina_tick` 每次调用前 `clear`）。
//!
//! # 宿主顺序与已登记残余（不静默，R 窗口观察项）
//!
//! - 本宿主 world tick 为 200ms（`mir2_world_bevy::TICK_INTERVAL_MS`）；P1 药池在 `RECOVERY`
//!   相位由 `open_player_run_gate` 开票据，P7/P8 在 `AOI_DOWNLINK` 经 `drain_stamina` 用
//!   `join_player_run_gate` 消费同一票据 ⇒ 两者共享**同一次**门通过与同一个 `scan_now`、
//!   药池先于体力；但相位间仍隔着 `FRAMES`/`DEAL_TICK`（非紧邻 `PlayObject.Message.cs:70 → :765`），
//!   P1 53 经 `HealthSpellSlots` flush 而 P7 53 在 `drain_stamina` 内直发。
//! - 线程模型差：oracle 的 `RunTick -= 100` 在 TCP 消息线程立即执行（`TCPNetChannel.cs:494,504`、
//!   `ChannelMessageHandler.cs:213,218`），本宿主在 sim 线程 `INBOUND` 相位扣减（0–200ms 内相位差，
//!   同 tick 多包累计 `100*k`）。实测 `P` 分布与轨迹对比属 R 窗口判据。
//! - `BoReadyRun`/`LoginNoticeOk` 首轮环属已批准偏差 **T-73**：调用方以 `session_in_world`
//!   （`WorldStage::InWorld` 且非软/急关）映射 `!Ghost && BoReadyRun` 门，不加首轮 `RunNotice` 闩。
//! - `ShowHp`（`:219-222`）由 `drain_close_health_for`/`drain_close_health_residual` 按宿主现有
//!   扫描结构触发（本卡保留 T-177/T-296 接线位置）；`hunger` 段由宿主单独段驱动，不在本模块内。
//! - `SuperMan`（`B:31-35`）由调用方在 drain 内做实体→投影同步及 `sync_super_man_wabil` 处理；
//!   `if (HP == 0) Die()`（`B:70-73`）由 `crates/world-bevy` 攻击结算负责，本段不重复结算。
//!
//! # 写点同步义务（卡 `openmir2-spell-fill-projection-mirror`）
//!
//! 本模块只写**会话投影** `wabil`（调用方传 `&mut sg.state.wabil`）；调用方 [`crate::drain_stamina`]
//! 在回写段把 `wabil.hp/wabil.mp` 镜像进 `Entity`（HP 支 / MP 支 / 负值支同镜像），防 P21 刷回擦除。

use crate::ability::Ability;

/// `PlayObject.RunTime = 250`（`src/M2Server/Player/PlayObject.cs:899`）。
pub const RUN_TIME_MS: i64 = 250;

/// `recoveryTick = (GetTickCount() - AutoRecoveryTick) / 20`（`BaseObject.Base.cs:39`）的除数。
const RECOVERY_DIVISOR: i64 = 20;

/// `BaseObject.HealthTick` / `SpellTick` / `AutoRecoveryTick` 与玩家 `RunTick`
/// （`BaseObject.cs:287/288/306`、`PlayObject.cs:898`）。
///
/// **相等性只比较 4 个语义字段**（`health_tick`、`spell_tick`、`auto_recovery_tick`、`run_tick`）：
/// 3 个 `scan_*` 门票据字段是单次 tick 内的瞬态调度缓存（`open` 即使判 false 也会写它们），
/// 不属于体力持久/语义状态 ⇒ 手写 `PartialEq` 排除，避免整结构相等断言假红（Leader review R1）。
#[derive(Debug, Clone, Eq)]
pub struct Stamina {
    /// `BaseObject.HealthTick`（`BaseObject.cs:287`）。
    pub health_tick: i32,
    /// `BaseObject.SpellTick`（`BaseObject.cs:288`）。
    pub spell_tick: i32,
    /// `BaseObject.AutoRecoveryTick`（`BaseObject.cs:306`；oracle `int`，本宿主 `i64`）。
    pub auto_recovery_tick: i64,
    /// `PlayObject.RunTick`（`PlayObject.cs:898` 初值 `GetTickCount()`；门通过时写 `now`、
    /// 13 个动作命令到达时 `-= 100`）。
    pub run_tick: i64,
    /// 瞬态：本次扫描门判定票据是否待 `join` 消费（下一 tick `open` 也会无条件覆盖）。
    pub scan_gate_open: bool,
    /// 瞬态：票据对应的门判定结果。
    pub scan_gate_pass: bool,
    /// 瞬态：开票据时的 `now`（药池与体力共用同一时刻戳）。
    pub scan_now: i64,
}

impl PartialEq for Stamina {
    fn eq(&self, other: &Self) -> bool {
        self.health_tick == other.health_tick
            && self.spell_tick == other.spell_tick
            && self.auto_recovery_tick == other.auto_recovery_tick
            && self.run_tick == other.run_tick
    }
}

impl Stamina {
    /// 玩家初值：`HealthTick = 0`、`SpellTick = 0`、`AutoRecoveryTick = now`（`BaseObject.cs:445-448`）、
    /// `RunTick = now`（`PlayObject.cs:898` 玩家覆盖，无随机相位）。
    #[must_use]
    pub fn new(now: i64) -> Self {
        Self {
            health_tick: 0,
            spell_tick: 0,
            auto_recovery_tick: now,
            run_tick: now,
            scan_gate_open: false,
            scan_gate_pass: false,
            scan_now: now,
        }
    }

    /// 攻击成功（`PlayObject.Attack.cs:955-957`）：`HealthTick -= 30`、
    /// `SpellTick -= 100`、`SpellTick = max(0, SpellTick)`。
    pub fn on_attack_success(&mut self) {
        self.health_tick -= 30;
        self.spell_tick = (self.spell_tick - 100).max(0);
    }

    /// 走路成功（`PlayObject.Attack.cs:1424`）：`HealthTick -= 10`。
    pub fn on_walk_success(&mut self) {
        self.health_tick -= 10;
    }

    /// 跑步/骑跑成功（`PlayObject.Attack.cs:1352-1353` / `:1041-1042`）：
    /// `HealthTick -= 60`、`SpellTick -= 10`、`SpellTick = max(0, SpellTick)`。
    pub fn on_run_success(&mut self) {
        self.health_tick -= 60;
        self.spell_tick = (self.spell_tick - 10).max(0);
    }

    /// 施法包装层（`src/M2Server/Player/PlayObject.Attack.cs:1109-1110`）：
    /// `SpellTick -= 450`、`SpellTick = max(0, SpellTick)`。只动 `spell_tick`，不触 `health_tick`。
    pub fn on_spell_cast(&mut self) {
        self.spell_tick = (self.spell_tick - 450).max(0);
    }

    /// 受击（`PlayObject.Message.cs:1587-1588`）：`HealthTick = 0; SpellTick = 0`。
    pub fn on_struck(&mut self) {
        self.health_tick = 0;
        self.spell_tick = 0;
    }
}

/// `WorldServer.cs:774` 的严格 `>` 门谓词：`dwCurTick - RunTick > RunTime`。
#[must_use]
pub fn run_gate_due(run_tick: i64, now: i64, run_time_ms: i64) -> bool {
    now.saturating_sub(run_tick) > run_time_ms
}

/// 扫描内**先执行的** drain（`drain_recovery`，`RECOVERY` 相位）开票据：
/// 每次调用无条件覆盖票据；门通过时先写 `run_tick = now`（`WorldServer.cs:776`），
/// 把 `scan_now = now` 与判定结果留给后执行的 drain 消费。
pub fn open_player_run_gate(st: &mut Stamina, now: i64, run_time_ms: i64) -> bool {
    let pass = run_gate_due(st.run_tick, now, run_time_ms);
    if pass {
        st.run_tick = now;
    }
    st.scan_now = now;
    st.scan_gate_pass = pass;
    st.scan_gate_open = true;
    pass
}

/// 扫描内**后执行的** drain（`drain_stamina`，`AOI_DOWNLINK` 相位）消费票据：
/// - 有未消费票据：取票据的 `(pass, scan_now)` 并立即清 `scan_gate_open`（一次性消费，
///   跨相位几毫秒墙钟漂移不影响命中同一判定）；
/// - 无未消费票据（单独调用 `drain_stamina` 或相位组合无 `RECOVERY`）：按 `now_fallback`
///   自判一次门，过门同样写 `run_tick = now_fallback`。
pub fn join_player_run_gate(st: &mut Stamina, now_fallback: i64, run_time_ms: i64) -> (bool, i64) {
    if st.scan_gate_open {
        let out = (st.scan_gate_pass, st.scan_now);
        st.scan_gate_open = false;
        return out;
    }
    let pass = run_gate_due(st.run_tick, now_fallback, run_time_ms);
    if pass {
        st.run_tick = now_fallback;
    }
    (pass, now_fallback)
}

/// oracle `WorldServer.ProcessUserMessage` 第二 `switch`（`:994`）的 13 个 case（`:996-1008`）：
/// `CM_TURN, CM_WALK, CM_SITDOWN, CM_RUN, CM_HIT, CM_HEAVYHIT, CM_BIGHIT, CM_POWERHIT,
/// CM_LONGHIT, CM_WIDEHIT, CM_FIREHIT, CM_CRSHIT, CM_TWINHIT` ⇒ `:1009 RunTick -= 100`。
///
/// 显式排除 `CM_HORSERUN(3035)`（在 `:910` 第一 switch `:959`）与别名 `3009`（尽管 Rust 的
/// `movewire::is_move_command` 含骑马，此处绝不能用 `is_move_command` 代替）、`CM_EAT(1006)`、
/// `CM_SPELL(3017)`。
#[must_use]
pub const fn is_run_tick_advance_ident(ident: u16) -> bool {
    matches!(
        ident,
        mir2_protocol::messages::CM_TURN
            | mir2_protocol::messages::CM_WALK
            | mir2_protocol::messages::CM_SITDOWN
            | mir2_protocol::messages::CM_RUN
            | mir2_protocol::messages::CM_HIT
            | mir2_protocol::messages::CM_HEAVYHIT
            | mir2_protocol::messages::CM_BIGHIT
            | mir2_protocol::messages::CM_POWERHIT
            | mir2_protocol::messages::CM_LONGHIT
            | mir2_protocol::messages::CM_WIDEHIT
            | mir2_protocol::messages::CM_FIREHIT
            | mir2_protocol::messages::CM_CRSHIT
            | mir2_protocol::messages::CM_TWINHIT
    )
}

/// `BaseObject.Run()`（`BaseObject.Base.cs:26-109`）体力/魔力点段的**一次执行**。
///
/// - `t1` 对应 `:39` 第一次实读钟（算 `recovery_tick`），`t2` 对应 `:40` 第二次独立读钟
///   （写回 `auto_recovery_tick`）；调用方 `stamina_tick` 单钟实参时两者同值。
/// - `changes` 先清空，本次 `Run` 有 `HealthSpellChanged` 调用时压入 **至多一条**
///   `(WAbil.HP, WAbil.MP, calls)` 终态快照；返回 `(changes.len(), last_run_changed)`，
///   供调用方 P8 决定合并进本 Run pending 还是新入队一条。
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn stamina_run_once(
    st: &mut Stamina,
    wabil: &mut Ability,
    death: bool,
    t1: i64,
    t2: i64,
    health_fill_time: i32,
    spell_fill_time: i32,
    changes: &mut Vec<(u16, u16, u8)>,
) -> (u32, bool) {
    changes.clear();
    let mut run_calls = 0_u8;
    if !death {
        // `:39-40`：`AutoRecoveryTick` 只在 `if (!Death)` 里更新 ⇒ 死亡期间冻结，
        // 复活后第一次 Run 的 `recoveryTick` 覆盖整段死亡时长。
        let recovery_tick = (t1 - st.auto_recovery_tick) / RECOVERY_DIVISOR;
        st.auto_recovery_tick = t2;
        let delta = clamp_i32(recovery_tick);
        st.health_tick = st.health_tick.wrapping_add(delta);
        st.spell_tick = st.spell_tick.wrapping_add(delta);
        // `if ((WAbil.HP < WAbil.MaxHP) && (HealthTick >= HealthFillTime))`（`:44`）
        if wabil.hp < wabil.max_hp && st.health_tick >= health_fill_time {
            let n18 = wabil.max_hp / 75 + 1; // `(ushort)((MaxHP / 75) + 1)`
            wabil.hp = if wabil.hp.saturating_add(n18) < wabil.max_hp {
                wabil.hp + n18
            } else {
                wabil.max_hp
            };
            run_calls += 1; // `HealthSpellChanged()`（`:55`）
        }
        // `if ((WAbil.MP < WAbil.MaxMP) && (SpellTick >= SpellFillTime))`（`:57`）
        if wabil.mp < wabil.max_mp && st.spell_tick >= spell_fill_time {
            let n18 = wabil.max_mp / 18 + 1; // `(ushort)((MaxMP / 18) + 1)`
            wabil.mp = if wabil.mp.saturating_add(n18) < wabil.max_mp {
                wabil.mp + n18
            } else {
                wabil.max_mp
            };
            run_calls += 1; // `HealthSpellChanged()`（`:68`）
        }
        // `:74-80`：到量清零到 0（**不是**减阈值；在负值扣血之前、HP/MP 满时也执行）。
        if st.health_tick >= health_fill_time {
            st.health_tick = 0;
        }
        if st.spell_tick >= spell_fill_time {
            st.spell_tick = 0;
        }
    }
    // `if ((HealthTick < -HealthFillTime) && (WAbil.HP > 1))`（`:105-109`）在 `if (!Death)` 外。
    if st.health_tick < -health_fill_time && wabil.hp > 1 {
        wabil.hp -= 1;
        st.health_tick += health_fill_time;
        run_calls += 1; // `HealthSpellChanged()`（`:109`）
    }
    let last_run_changed = run_calls > 0;
    if last_run_changed {
        changes.push((wabil.hp, wabil.mp, run_calls));
    }
    (
        u32::try_from(changes.len()).unwrap_or(u32::MAX),
        last_run_changed,
    )
}

/// 一次 `Run()` 体力/魔力点段的单钟入口（`t1 = t2 = now`）：签名与历史调用方兼容。
///
/// 调用方须先用 `open_player_run_gate`/`join_player_run_gate` 判过 `Run` 门再调用；
/// 本函数本身只做一次 `base.Run` 体力段公式，不再做 50ms 游标重放。
#[must_use]
pub fn stamina_tick(
    st: &mut Stamina,
    wabil: &mut Ability,
    death: bool,
    now: i64,
    health_fill_time: i32,
    spell_fill_time: i32,
    changes: &mut Vec<(u16, u16, u8)>,
) -> (u32, bool) {
    stamina_run_once(
        st,
        wabil,
        death,
        now,
        now,
        health_fill_time,
        spell_fill_time,
        changes,
    )
}

/// `recoveryTick` 是 C# `int`（`BaseObject.Base.cs:39`）；本宿主用 `i64` 算差值，转回 `i32` 时**夹**
/// 到边界（只有复活/长暂停时差值才大；夹取避免 debug 溢出 panic）。
fn clamp_i32(v: i64) -> i32 {
    i32::try_from(v).unwrap_or(if v > 0 { i32::MAX } else { i32::MIN })
}

#[cfg(test)]
mod tests {
    use super::{
        join_player_run_gate, open_player_run_gate, run_gate_due, stamina_run_once, stamina_tick,
        Stamina, RUN_TIME_MS,
    };
    use crate::ability::Ability;

    fn wabil(hp: u16, mp: u16) -> Ability {
        Ability {
            level: 51,
            reserved1: 0,
            ac: 0,
            mac: 0,
            dc: 0,
            mc: 0,
            sc: 0,
            hp,
            mp,
            max_hp: 20669,
            max_mp: 900,
            reserved2: 0,
            exp_count: 0,
            exp_max_count: 0,
            exp: 0,
            max_exp: 0,
            weight: 0,
            max_weight: 0,
            wear_weight: 0,
            max_wear_weight: 0,
            hand_weight: 0,
            max_hand_weight: 0,
        }
    }

    /// 攻方体力点每次攻击扣 30（`PlayObject.Attack.cs:955`），`P=400ms` 单次 Run `rec=20`：
    /// 净 `-10`/步下滑到严格 `< -300` 扣 1 HP（第 34 步触发，第 33 步判前恰 `-300` 不触发）。
    #[test]
    fn attacker_loses_one_hp_when_health_tick_drops_below_fill_time() {
        let start = 3_000;
        let mut w = wabil(20669, 900);
        let mut st = Stamina::new(start);
        let step = 400;
        let mut changes: Vec<(u16, u16, u8)> = Vec::new();
        let mut drops = 0;
        for k in 1..=40 {
            let now = start + k * step;
            let (n, _) = stamina_tick(&mut st, &mut w, false, now, 300, 800, &mut changes);
            drops += n;
            st.on_attack_success();
            if k == 33 {
                assert_eq!(
                    st.health_tick, -330,
                    "第 33 步判前值恰 -300（严格 < 不触发），攻击后 -330"
                );
                assert_eq!(w.hp, 20669);
            }
            if k == 34 {
                assert_eq!(
                    st.health_tick, -40,
                    "第 34 步判前 -310 ⇒ -1 HP 后 -310+300=-10，攻击后 -40"
                );
                assert_eq!(w.hp, 20668);
            }
        }
        assert_eq!(
            drops, 1,
            "P=400ms（rec=20）配合每步攻击 -30 ⇒ 40 步内只触发一次 HealthTick<-300 的扣血"
        );
        assert_eq!(w.hp, 20668, "终值 20669-1=20668");
        assert_eq!(st.health_tick, -100, "终态 HT = -40 - 6*10 = -100");
    }

    /// 改名 1:1（旧 `health_tick_recovers_two_per_fifty_ms`）：40/s 固定 +2/50ms 废止，
    /// 改为按真实经过时间 `(t1 - auto)/20` 单次 Run 结算。
    #[test]
    fn health_tick_recovers_from_real_elapsed_per_gated_run() {
        let mut w = wabil(20669, 900);
        let mut st = Stamina::new(1_000);
        let mut changes = Vec::new();
        let _ = stamina_tick(&mut st, &mut w, false, 1_400, 300, 800, &mut changes);
        assert_eq!(
            st.health_tick, 20,
            "P=400ms ⇒ rec=floor(400/20)=20（不是 50ms×8 重放的 8 也不是固定 +2）"
        );
        assert_eq!(st.auto_recovery_tick, 1_400);
        let _ = stamina_tick(&mut st, &mut w, false, 1_400, 300, 800, &mut changes);
        assert_eq!(
            st.health_tick, 20,
            "同一时刻 elapsed=0 ⇒ rec=0（杀固定 +2/次变异）"
        );
        let _ = stamina_tick(&mut st, &mut w, false, 1_459, 300, 800, &mut changes);
        assert_eq!(st.health_tick, 22, "再隔 59ms ⇒ floor(59/20)=2 ⇒ HT=22");
    }

    /// 改坏必红（牙齿）：删掉 `:105-109` 的负值扣血 ⇒ 低于 `-HealthFillTime` 也不再掉 HP。
    #[test]
    fn removing_the_negative_tick_branch_must_break_the_regression() {
        let mut w = wabil(20669, 900);
        let mut st = Stamina::new(0);
        st.health_tick = -303;
        st.run_tick = 1_000;
        st.auto_recovery_tick = 1_000;
        let before = w.hp;
        let mut changes = Vec::new();
        let (changed, _) = stamina_tick(&mut st, &mut w, false, 1_050, 300, 800, &mut changes);
        assert_eq!(w.hp, before - 1, "HealthTick < -300 且 HP>1 ⇒ 扣 1 HP");
        assert_eq!(st.health_tick, -1, "-303+rec(50/20=2)+300 = -1");
        assert_eq!(changed, 1, "该扣血调用 HealthSpellChanged() 一次");
        assert_eq!(changes, vec![(20668u16, 900u16, 1u8)]);
    }

    #[test]
    fn struck_resets_stamina() {
        let mut st = Stamina::new(0);
        st.health_tick = 123;
        st.spell_tick = 45;
        st.on_struck();
        assert_eq!((st.health_tick, st.spell_tick), (0, 0));
    }

    /// 改名 1:1（旧 `recovery_is_fifty_ms_based_not_world_tick_based`）：
    /// 真实经过时间速率闭式 `R_s(P) = 1000*floor(P/20)/P` 的整数累加牙（含 `P=259` 下界点 `46.33/s`）。
    #[test]
    fn recovery_uses_real_elapsed_band_not_fixed_plus2() {
        let mut w = wabil(20669, 900);
        let mut changes = Vec::new();
        let mut st1 = Stamina::new(0);
        let _ = stamina_tick(&mut st1, &mut w, false, 300, 300, 800, &mut changes);
        assert_eq!(
            st1.health_tick, 15,
            "P=300ms ⇒ floor(300/20)=15（40/s 重放得 12、固定 +2 得 2）"
        );

        let mut w2 = wabil(20669, 900);
        let mut st2 = Stamina::new(0);
        let _ = stamina_tick(&mut st2, &mut w2, false, 259, 300, 800, &mut changes);
        assert_eq!(
            st2.health_tick, 12,
            "P=259ms ⇒ floor(259/20)=12（12/0.259≈46.33/s 下界点）"
        );

        let mut w3 = wabil(20669, 900);
        let mut st3 = Stamina::new(0);
        let _ = stamina_tick(&mut st3, &mut w3, false, 20, 300, 800, &mut changes);
        assert_eq!(
            st3.health_tick, 1,
            "P=20ms ⇒ floor(20/20)=1（专杀固定 +2 变异）"
        );
    }

    /// **C1**：一次 `Run()` 内 HP 支与 MP 支同时命中 ⇒ 共享一条 pending ⇒ **恰 1 条帧**终态快照。
    #[test]
    fn c1_one_run_with_hp_and_mp_branches_emits_one_terminal_snapshot() {
        let mut w = wabil(10, 10);
        w.max_hp = 100;
        w.max_mp = 100;
        let mut st = Stamina::new(0);
        st.health_tick = 300;
        st.spell_tick = 800;
        st.run_tick = 0;
        let mut changes = Vec::new();
        let (n, _) = stamina_tick(&mut st, &mut w, false, 50, 300, 800, &mut changes);
        assert_eq!(n, 1, "同一 Run 的 HP/MP 支共享一条 pending");
        assert_eq!(changes, vec![(12u16, 16u16, 2u8)]);
        assert_eq!((w.hp, w.mp), (12, 16));
    }

    /// **C2**（保留测试名）：四个真实的门后 `Run()`（各自间隔 `P=400ms`，`rec=20`）各命中两支
    /// 并各产一条终态快照；单次调用绝不产生 4 条。
    #[test]
    fn c2_four_runs_emit_four_terminal_snapshots() {
        let mut w = wabil(10, 10);
        w.max_hp = 100;
        w.max_mp = 100;
        let mut st = Stamina::new(0);
        st.run_tick = 0;
        let mut all = Vec::new();
        for now in [400, 800, 1_200, 1_600] {
            let mut one = Vec::new();
            let (n, last) = stamina_tick(&mut st, &mut w, false, now, 20, 20, &mut one);
            assert_eq!(
                (n, last),
                (1, true),
                "每个 400ms Run 各命中 HP+MP 两支 ⇒ 1 条 pending"
            );
            assert_eq!(one.len(), 1);
            all.extend(one);
        }
        assert_eq!(
            all,
            vec![(12, 16, 2), (14, 22, 2), (16, 28, 2), (18, 34, 2)],
            "逐 Run 终态递增（HP 每 Run +2、MP 每 Run +6）"
        );
        assert_eq!((w.hp, w.mp), (18, 34));
    }

    #[test]
    fn death_freezes_auto_recovery_tick() {
        let mut w = wabil(50, 50);
        w.max_hp = 100;
        w.max_mp = 100;
        let mut st = Stamina::new(0);
        let mut changes = Vec::new();
        let _ = stamina_tick(&mut st, &mut w, true, 500, 300, 800, &mut changes);
        assert_eq!((st.auto_recovery_tick, st.health_tick), (0, 0));
        let _ = stamina_tick(&mut st, &mut w, false, 550, 300, 800, &mut changes);
        assert_eq!(st.auto_recovery_tick, 550);
        assert_eq!(st.health_tick, 27, "复活后一次补回死亡期间 27 点");
    }

    /// 改名 1:1（旧 `v1_last_run_changed_flag_distinguishes_quiet_tail_run`）：
    /// 单次 Run 模型下用两次相邻 Run 分别钉 `last_run_changed=true`（P8 应合并）与 `false`（P8 自入队）。
    #[test]
    fn last_run_changed_flag_distinguishes_changed_and_quiet_run() {
        let mut w = wabil(105, 0);
        w.max_hp = 100;
        w.max_mp = 100;
        let mut st = Stamina::new(0);
        st.spell_tick = 794;
        let mut changes = Vec::new();
        // ① Changed Run：now=120 ⇒ rec=6 ⇒ ST=794+6=800 命中 MP ⇒ MP=6，ST 清零。
        let (n1, last1) = stamina_tick(&mut st, &mut w, false, 120, 300, 800, &mut changes);
        assert_eq!(n1, 1);
        assert_eq!(changes, vec![(105u16, 6u16, 1u8)]);
        assert!(last1, "本 Run 命中 MP 填充 ⇒ last_run_changed=true");
        assert_eq!((w.hp, w.mp), (105, 6));

        // ② Quiet Run：now=140 ⇒ rec=(140-120)/20=1 ⇒ HT=7、ST=1 均不到阈值 ⇒ 零变更。
        let (n2, last2) = stamina_tick(&mut st, &mut w, false, 140, 300, 800, &mut changes);
        assert_eq!(n2, 0);
        assert!(
            changes.is_empty(),
            "无 HealthSpellChanged 调用 ⇒ changes 为空"
        );
        assert!(!last2, "安静 Run ⇒ last_run_changed=false");
        assert_eq!((w.hp, w.mp), (105, 6));
    }

    /// 改名 1:1（旧 `run_interval_is_fifty_ms`）：`RunTime=250` 与 `WorldServer.cs:774` 严格 `>`。
    #[test]
    fn run_time_ms_is_250_and_gate_is_strict_gt() {
        assert_eq!(RUN_TIME_MS, 250);
        let rt = 10_000i64;
        assert!(
            !run_gate_due(rt, rt + 250, RUN_TIME_MS),
            "差值恰 250 ⇒ 不过门"
        );
        assert!(run_gate_due(rt, rt + 251, RUN_TIME_MS), "差值 251 ⇒ 过门");
        // `RunTick -= 100` 后：原差 150ms 变 250ms 仍不过；原差 151ms 变 251ms 即过门。
        assert!(!run_gate_due(rt - 100, rt + 150, RUN_TIME_MS));
        assert!(run_gate_due(rt - 100, rt + 151, RUN_TIME_MS));
    }

    #[test]
    fn spell_cast_clamps_at_zero_on_empty_accumulator() {
        let mut st = Stamina::new(0);
        st.on_spell_cast();
        assert_eq!(st.spell_tick, 0, "0-450 ⇒ max(0)=0");
    }

    #[test]
    fn spell_cast_subtracts_exactly_450_and_never_touches_health_tick() {
        for (before, after) in [(800, 350), (500, 50), (450, 0), (449, 0)] {
            let mut st = Stamina::new(0);
            st.spell_tick = before;
            st.health_tick = 77;
            st.on_spell_cast();
            assert_eq!(st.spell_tick, after, "spell_tick {before}-450");
            assert_eq!(st.health_tick, 77, "施法只动 SpellTick，不触 HealthTick");
        }
    }

    #[test]
    fn spell_cast_delays_mp_recovery_threshold_crossing() {
        let mut a_w = wabil(100, 800);
        a_w.max_hp = 100;
        let mut a = Stamina::new(0);
        a.run_tick = 0;
        a.spell_tick = 796;
        let mut changes = Vec::new();
        let _ = stamina_tick(&mut a, &mut a_w, false, 80, 300, 800, &mut changes);
        assert_eq!(
            a_w.mp, 851,
            "A：P=80ms rec=4 ⇒ 796+4=800 ≥ 800 ⇒ MP +51（900/18+1）"
        );

        let mut b_w = wabil(100, 800);
        b_w.max_hp = 100;
        let mut b = Stamina::new(0);
        b.run_tick = 0;
        b.spell_tick = 796;
        b.on_spell_cast();
        assert_eq!(b.spell_tick, 346, "796-450=346");
        let mut changes2 = Vec::new();
        let _ = stamina_tick(&mut b, &mut b_w, false, 80, 300, 800, &mut changes2);
        assert_eq!(b_w.mp, 800, "B：346+4=350 < 800 ⇒ 不恢复（回蓝推后）");
    }

    #[test]
    fn spell_cast_then_struck_resets_to_zero() {
        let mut st = Stamina::new(0);
        st.spell_tick = 800;
        st.on_spell_cast();
        assert_eq!(st.spell_tick, 350);
        st.on_struck();
        assert_eq!((st.health_tick, st.spell_tick), (0, 0));
    }

    // ================= T-237 新增纯函数/票据牙齿 =================

    /// T-G2：`t1` 只用于算 `recovery_tick`、`t2` 写回 `auto_recovery_tick`（`BaseObject.Base.cs:39-40`）。
    #[test]
    fn t1_and_t2_read_clock_seam_uses_t1_for_delta_and_t2_for_stamp() {
        let mut w = wabil(100, 50);
        let mut st = Stamina::new(1_000);
        let mut changes = Vec::new();
        let (n, last) = stamina_run_once(
            &mut st,
            &mut w,
            false,
            1_400,
            1_450,
            100_000,
            100_000,
            &mut changes,
        );
        assert_eq!((n, last), (0, false));
        assert_eq!(
            st.health_tick, 20,
            "rec=(t1 1400 - auto 1000)/20 = 20（用 t2 会错算成 22）"
        );
        assert_eq!(st.spell_tick, 20);
        assert_eq!(st.auto_recovery_tick, 1_450, "回写必须用第二次读钟 t2=1450");
        assert!(changes.is_empty());
    }

    /// T-G3：阈值到量清零为 0（不是减阈值），且 HP/MP 已满也清零、不发 `HealthSpellChanged`。
    #[test]
    fn fill_time_reset_is_to_zero_even_at_full_hp_mp() {
        let mut w = wabil(20669, 900);
        let mut st = Stamina::new(0);
        st.health_tick = 296;
        st.spell_tick = 796;
        let mut changes = Vec::new();
        let (n, last) = stamina_tick(&mut st, &mut w, false, 100, 300, 800, &mut changes);
        // rec = 100/20 = 5 ⇒ HT=301、ST=801：若按「减阈值」HT/ST 各留 1 而非 0（C4 收紧 M03 过冲 1）。
        assert_eq!((st.health_tick, st.spell_tick), (0, 0));
        assert_eq!((w.hp, w.mp), (20669, 900));
        assert_eq!((n, last), (0, false));
        assert!(
            changes.is_empty(),
            "满血满蓝分支本身不进 HealthSpellChanged"
        );
    }

    /// 补强 `<` vs `<=` 边界牙：`HealthTick` 恰等于 `-HealthFillTime`（-300）**不扣血**。
    #[test]
    fn health_tick_exactly_minus_fill_time_does_not_drop_hp() {
        let mut w = wabil(20669, 900);
        let mut st = Stamina::new(1_000);
        st.health_tick = -302;
        st.auto_recovery_tick = 1_000;
        let mut changes = Vec::new();
        let (n, _) = stamina_tick(&mut st, &mut w, false, 1_040, 300, 800, &mut changes);
        assert_eq!(n, 0);
        assert_eq!(w.hp, 20669, "HT=-302+2=-300 恰等于阈值，严格 < -300 不成立");
        assert_eq!(st.health_tick, -300, "未触发负值支 ⇒ HT 保持 -300");
    }

    /// T-G4：200ms world tick 网格上跑 10s 静止门模型 ⇒ 门在 `now=400,800,…,10000` 共 25 拍通过，
    /// 每拍 `rec=20` ⇒ `ht` 累加 500（`50.0/s`），杀 40/s 重放（得 400）与固定 `+2`（得 50）两种变异。
    #[test]
    fn stationary_gate_on_200ms_grid_recovers_fifty_per_second_over_10s() {
        let mut w = wabil(20669, 900);
        let mut st = Stamina::new(0);
        let mut changes = Vec::new();
        let mut passes = 0u32;
        let mut now = 0i64;
        while now < 10_000 {
            now += 200;
            if open_player_run_gate(&mut st, now, RUN_TIME_MS) {
                passes += 1;
                let _ = stamina_tick(&mut st, &mut w, false, now, 100_000, 100_000, &mut changes);
            }
        }
        assert_eq!(passes, 25, "200ms 网格静止每 400ms 过一次门 ⇒ 10s 内 25 次");
        assert_eq!(
            st.health_tick, 500,
            "25 次 × 20 = 500 ⇒ 50.0/s（40/s 得 400、固定 +2 得 50）"
        );
    }

    /// T-G5：open/join 票据共享同一判定与 `scan_now`、一次性消费，不误写下一次自判。
    #[test]
    fn gate_ticket_open_join_consumes_once_and_shares_scan_now() {
        let mut st = Stamina::new(0);
        st.run_tick = 700;
        assert!(open_player_run_gate(&mut st, 1_000, 250));
        assert_eq!(st.run_tick, 1_000);
        assert_eq!(join_player_run_gate(&mut st, 1_003, 250), (true, 1_000));
        assert!(!st.scan_gate_open, "消费后票据必须关闭");
        assert_eq!(
            join_player_run_gate(&mut st, 1_003, 250),
            (false, 1_003),
            "票据已消费 ⇒ 第二次 join 自判，且 run_tick 已是 1000 ⇒ 差 3ms 不过门"
        );
        assert_eq!(st.run_tick, 1_000, "自判未过门不改 run_tick");

        let mut st2 = Stamina::new(0);
        st2.run_tick = 900;
        assert!(
            !open_player_run_gate(&mut st2, 1_000, 250),
            "差 100ms 不过门"
        );
        assert_eq!(st2.run_tick, 900, "未过门绝不改 run_tick");
        assert_eq!(join_player_run_gate(&mut st2, 1_005, 250), (false, 1_000));
        assert!(!st2.scan_gate_open);
    }

    /// R1 自证：`scan_*` 瞬态票据字段不参与 `PartialEq`，4 个语义字段任一不同则不等。
    #[test]
    fn stamina_partial_eq_ignores_ticket_fields_only() {
        let mut a = Stamina::new(100);
        let mut b = Stamina::new(100);
        a.scan_gate_open = true;
        a.scan_gate_pass = true;
        a.scan_now = 999;
        assert_eq!(a, b, "瞬态票据字段差异不得影响相等性");
        b.run_tick += 1;
        assert_ne!(a, b, "语义字段 run_tick 不同 ⇒ 不等");
    }

    /// T-G6：精确 13 个动作 ident（`WorldServer.cs:996-1008`），骑马/别名/EAT/SPELL 全排除。
    #[test]
    fn run_tick_advance_ident_list_is_exact_thirteen() {
        use mir2_protocol::messages as m;
        let included = [
            m::CM_TURN,
            m::CM_WALK,
            m::CM_SITDOWN,
            m::CM_RUN,
            m::CM_HIT,
            m::CM_HEAVYHIT,
            m::CM_BIGHIT,
            m::CM_POWERHIT,
            m::CM_LONGHIT,
            m::CM_WIDEHIT,
            m::CM_FIREHIT,
            m::CM_CRSHIT,
            m::CM_TWINHIT,
        ];
        assert_eq!(included.len(), 13);
        for id in included {
            assert!(
                super::is_run_tick_advance_ident(id),
                "ident {id} 必须在 13 列表内"
            );
        }
        for id in [
            m::CM_EAT,
            m::CM_SPELL,
            m::CM_HORSERUN,
            crate::movewire::CM_HORSERUN_LEGACY,
            m::CM_LOGINNOTICEOK,
            0,
            u16::MAX,
        ] {
            assert!(
                !super::is_run_tick_advance_ident(id),
                "负例 ident {id} 不得进列表"
            );
        }
    }
}
