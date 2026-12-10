//! `PlayObject` 的脚本延时跳转态（`DelayCall`/`TimeGoto` 两半）与 `PlayObject.Run` 的到点轮询。
//!
//! 卡 `openmir2-delaycall-followup`（承接 `openmir2-oracle-defect-gm-script` 的 A20 派发修复）。
//! 白名单 T-325（QManage 解析截断，照搬）/ T-326（修复臂的单触发/双清/不按 NPC 类型跳过）。
//!
//! # oracle 事实（逐行）
//!
//! - `ActionOfDelayCall`（`ExecutionProcessingSys.cs:3754-3780`）一次写**两套**字段：
//!   `DelayCall = _MAX(1, nParam1)` / `DelayCallLabel = sParam2` / `DelayCallTick = now` /
//!   `IsDelayCall = true` / `DelayCallNpc = normNpc.ActorId`（DelayCall 半边），以及
//!   `IsTimeGoto = true` / `TimeGotoTick = now + 变量解析值（取不到则 nParam1）` /
//!   `TimeGotoLable = sParam2` / `TimeGotoNpc = normNpc`（TimeGoto 半边）。
//! - `PlayObject.Run`（`PlayObject.Message.cs:19`；体在 `:229-248`）**每 tick** 轮询两条独立检查
//!   （都是 strict `>`）：先 TimeGoto（`IsTimeGoto = false; ((IMerchant)TimeGotoNpc)?.GotoLable(...)`），
//!   再 DelayCall（`IsDelayCall = false; (FindMerchant(DelayCallNpc) ?? FindNpc(DelayCallNpc))?.GotoLable(...)`）。
//!   两半都到点 ⇒ 同一 tick 内 label 跑**两遍**（双触发）。`(IMerchant)` 强转遇非商人抛
//!   `InvalidCastException`，被 `Run` 的 catch 吞掉 ⇒ **当 tick 余下检查（含 DelayCall）全跳过**，
//!   下一 tick 补触发（探针原文 `probe-output-20261206.txt`）。
//! - `ActionOfClearDelayGoto`（`ExecutionProcessingSys.cs:2125-2130`）只清 TimeGoto 半边
//!   （`IsTimeGoto`/`TimeGotoLable`/`TimeGotoNpc`；`TimeGotoTick` 不动）。
//!
//! # 本仓两臂（`MIR2_ORACLE_DEFECTS`，与 346 注册同臂，一处开关控制）
//!
//! - **Fixed（默认，修复臂）**：一次 `set_delay_call` 只触发**一次** —— 哪半边先到点就在该 tick
//!   触发一次并同时清掉两半；`clear_delay_goto` 两半一起清；到点执行一律走
//!   `FindMerchant ?? FindNpc` 式解析（**不因** `TimeGotoNpc` 的 NPC 类型跳过/推迟）。
//! - **Literal（字面臂）**：逐行照搬 oracle —— 双触发、只清 TimeGoto 半边、非商人
//!   `TimeGotoNpc` 跳过当 tick 余下的 DelayCall 检查（一 tick 推迟）。
//!
//! 两臂的**写入**（`set_delay_call`）相同：oracle 的两半字段是全量写，差异只出现在轮询/清除。

use mir2_shared::oracle_defects::OracleDefects;

/// oracle 侧一次 NPC 查找的可见面（宿主按世界实体 + `merchant_lookup` 提供）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NpcProbe {
    /// `ActorMgr` 里没有这个 id（`merchant_lookup::Absent`）⇒ `FindMerchant`/`FindNpc` 都是 null。
    Absent,
    /// 存在且是 `IMerchant`（`MerChant.txt` / `Npcs.txt` type 0 / type 2）。
    Merchant,
    /// 存在且是 `INormNpc` 但不是 `IMerchant`（`Npcs.txt` type 1 `GuildOfficial`）——
    /// `FindNpc` 能命中、`(IMerchant)` 强转会抛。
    NormNpc,
    /// 存在但既不是商人也不是 `INormNpc`（玩家/怪物…）⇒ 两种查找都不命中。
    Other,
}

impl NpcProbe {
    /// `FindMerchant(id) ?? FindNpc(id) != null` 的可见面。
    fn is_norm_npc(self) -> bool {
        matches!(self, Self::Merchant | Self::NormNpc)
    }
}

/// `PlayObject` 的延时跳转两半（字段名与 oracle 一一对应；`*_npc == 0` 表示 null 引用）。
///
/// 生产真源 = 宿主 `SessionGround.delay`（与 `PlayObject` 同生命周期）；脚本调用期由
/// `NpcPlayer.delay` 快照 seed/写回（与 `SETOFFLINE`/`SaleDeal` 同法）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DelayState {
    /// `PlayObject.IsTimeGoto`（`PlayObject.cs:820`）。
    pub is_time_goto: bool,
    /// `PlayObject.TimeGotoTick`（`:527`，`int` 毫秒）。
    pub time_goto_tick: i32,
    /// `PlayObject.TimeGotoLable`（`:528`）。
    pub time_goto_label: String,
    /// `PlayObject.TimeGotoNpc`（`:529`；oracle 是对象引用，本仓存 `ActorId`，0 = null）。
    pub time_goto_npc: i32,
    /// `PlayObject.DelayCall`（`:820`，毫秒，oracle 写入时就已是 `_MAX(1, nParam1)`）。
    pub delay: i32,
    /// `PlayObject.DelayCallTick`（`:821`，动作执行时刻）。
    pub delay_tick: i32,
    /// `PlayObject.IsDelayCall`（`:822`）。
    pub is_delay_call: bool,
    /// `PlayObject.DelayCallLabel`（`:823`）。
    pub delay_label: String,
    /// `PlayObject.DelayCallNpc`（`:824`；0 = null）。
    pub delay_npc: i32,
}

impl DelayState {
    /// `ActionOfDelayCall`（`ExecutionProcessingSys.cs:3754-3780`）的字段写入（两半一起）。
    ///
    /// `delay` = `_MAX(1, nParam1)`（动作层已解析）；`goto_tick` = TimeGoto 半边的到点时刻；
    /// `now` = `HUtil32.GetTickCount()`（`DelayCallTick`）。不按臂分支：oracle 的写入是全量。
    pub fn set_delay_call(
        &mut self,
        delay: i32,
        label: &str,
        npc_id: i32,
        goto_tick: i32,
        now: i32,
    ) {
        self.delay = delay;
        self.delay_label = label.to_string();
        self.delay_tick = now;
        self.is_delay_call = true;
        self.delay_npc = npc_id;
        self.is_time_goto = true;
        self.time_goto_tick = goto_tick;
        self.time_goto_label = label.to_string();
        self.time_goto_npc = npc_id;
    }

    /// `ActionOfClearDelayGoto` 的字面半边（`ExecutionProcessingSys.cs:2125-2130`）：
    /// 只清 `IsTimeGoto/TimeGotoLable/TimeGotoNpc`（`TimeGotoTick` 不动）。
    fn clear_time_goto_half(&mut self) {
        self.is_time_goto = false;
        self.time_goto_label.clear();
        self.time_goto_npc = 0;
    }
}

/// `ActionOfClearDelayGoto`（`ExecutionProcessingSys.cs:2125-2130`）的**按臂**语义：
/// literal 只清 TimeGoto 半边（oracle 原文）；fixed 两半一起清（T-326）。
pub fn clear_delay_goto(state: &mut DelayState, mode: OracleDefects) {
    match mode {
        OracleDefects::Literal => state.clear_time_goto_half(),
        OracleDefects::Fixed => *state = DelayState::default(),
    }
}

/// 本 tick 要执行的延时跳转（`npc_id` = 目标 NPC 的 `ActorId`，`label` = 目标标签）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DelayFire {
    pub npc_id: i32,
    pub label: String,
}

/// `PlayObject.Run` 的两条到点检查（`PlayObject.Message.cs:229-248`）的一 tick 轮询。
///
/// 就地推进 `state`（与 oracle 的字段写入同序：先清标志再执行），返回本 tick 要 `GotoLable`
/// 的目标（fixed 0/1 条；literal 0/1/2 条 = 双触发）。
///
/// - strict `>`：`now > TimeGotoTick` 与 `now - DelayCallTick > DelayCall`（C# `int` 减法
///   unchecked ⇒ 用 `wrapping_sub` 复刻）。
/// - literal 的非商人 `TimeGotoNpc` 分支照搬 oracle「强转异常吞掉当 tick 余下检查」的
///   **可见结果**（不模拟异常本身）：返回已积累的 fires，`is_delay_call` 保持 true。
pub fn poll_run_checks(
    state: &mut DelayState,
    now: i32,
    mode: OracleDefects,
    probe: impl Fn(i32) -> NpcProbe,
) -> Vec<DelayFire> {
    let mut fires: Vec<DelayFire> = Vec::new();
    match mode {
        OracleDefects::Fixed => {
            let time_due = state.is_time_goto && now > state.time_goto_tick;
            let delay_due = state.is_delay_call && now.wrapping_sub(state.delay_tick) > state.delay;
            if !time_due && !delay_due {
                return fires;
            }
            // 修复臂：一次调用只触发一次；TimeGoto 半边先到点时用它的 label（oracle 检查序），
            // 触发后两半一起清（防止同一动作在后续 tick 再发一次 = 双触发）。
            let (npc_id, label) = if time_due {
                (state.time_goto_npc, state.time_goto_label.clone())
            } else {
                (state.delay_npc, state.delay_label.clone())
            };
            *state = DelayState::default();
            // 不走 `(IMerchant)` 强转：NPC 类型不跳过、不推迟（异常路径只在 literal 臂照搬）。
            if probe(npc_id).is_norm_npc() {
                fires.push(DelayFire { npc_id, label });
            }
            fires
        }
        OracleDefects::Literal => {
            // ① TimeGoto（`PlayObject.Message.cs:229-237`）：`IsTimeGoto = false` 先落，
            //    再 `((IMerchant)TimeGotoNpc)?.GotoLable(...)`。
            if state.is_time_goto && now > state.time_goto_tick {
                state.is_time_goto = false;
                match probe(state.time_goto_npc) {
                    NpcProbe::Merchant => fires.push(DelayFire {
                        npc_id: state.time_goto_npc,
                        label: state.time_goto_label.clone(),
                    }),
                    // `?.` 对 null 是 no-op ⇒ 继续走 DelayCall 检查。
                    NpcProbe::Absent => {}
                    // 非商人 ⇒ 强转抛异常、被 `Run` 的 catch 吞 ⇒ 当 tick 余下检查全跳过。
                    NpcProbe::NormNpc | NpcProbe::Other => return fires,
                }
            }
            // ② DelayCall（`PlayObject.Message.cs:239-248`）：`FindMerchant ?? FindNpc`；
            //    命中靠实体存在性，不要求是商人。
            if state.is_delay_call && now.wrapping_sub(state.delay_tick) > state.delay {
                state.is_delay_call = false;
                let npc_id = state.delay_npc;
                if probe(npc_id).is_norm_npc() {
                    fires.push(DelayFire {
                        npc_id,
                        label: state.delay_label.clone(),
                    });
                }
            }
            fires
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mir2_shared::oracle_defects::OracleDefects::{Fixed, Literal};

    /// 构造一条 `DelayGoto 50 @x`（或修复臂下 `DelayCall 50 @x`）留下的状态：
    /// `DelayCall = 50`、`DelayCallTick = now`、`TimeGotoTick = now + 50`、两半都指向 npc 7。
    fn armed(now: i32) -> DelayState {
        let mut st = DelayState::default();
        st.set_delay_call(50, "@x", 7, now + 50, now);
        st
    }

    fn merchant(_: i32) -> NpcProbe {
        NpcProbe::Merchant
    }

    /// P0：`set_delay_call` 写**两半**全量字段（`DelayCallTick = now`，`TimeGotoTick = goto_tick`）。
    #[test]
    fn set_delay_call_writes_both_halves() {
        let st = armed(1_000);
        assert!(st.is_delay_call && st.is_time_goto);
        assert_eq!(st.delay, 50);
        assert_eq!(st.delay_tick, 1_000);
        assert_eq!(st.time_goto_tick, 1_050);
        assert_eq!(st.delay_label, "@x");
        assert_eq!(st.time_goto_label, "@x");
        assert_eq!(st.delay_npc, 7);
        assert_eq!(st.time_goto_npc, 7);
    }

    /// P1（修复臂）：同一动作只触发**一次**，触发后两半全清。
    #[test]
    fn p1_fixed_fires_once_and_clears_both_halves() {
        let mut st = armed(1_000);
        assert!(poll_run_checks(&mut st, 1_050, Fixed, merchant).is_empty());
        let fires = poll_run_checks(&mut st, 1_051, Fixed, merchant);
        assert_eq!(
            fires.len(),
            1,
            "修复臂：一次调用只触发一次（oracle 同 tick 双发）"
        );
        assert_eq!(fires[0].label, "@x");
        assert_eq!(fires[0].npc_id, 7);
        assert_eq!(st, DelayState::default(), "触发后两半一起清");
        // 后续 tick 不得再发（双触发已被消灭）。
        assert!(poll_run_checks(&mut st, 9_999, Fixed, merchant).is_empty());
    }

    /// P2（字面臂）：同一 tick 双触发 —— TimeGoto 先跑、DelayCall 再跑（label 两遍）。
    #[test]
    fn p2_literal_double_fires() {
        let mut st = armed(1_000);
        let fires = poll_run_checks(&mut st, 1_051, Literal, merchant);
        assert_eq!(
            fires.len(),
            2,
            "oracle 同一 Run 内跑两遍 label（探针 Gold=2）"
        );
        assert!(fires.iter().all(|f| f.label == "@x" && f.npc_id == 7));
        assert!(!st.is_time_goto && !st.is_delay_call);
    }

    /// P3：strict `>` —— 恰好到点时刻**不**触发，+1ms 才触发（两臂同）。
    #[test]
    fn p3_strict_greater_than() {
        for mode in [Fixed, Literal] {
            let mut st = armed(1_000);
            assert!(
                poll_run_checks(&mut st, 1_050, mode, merchant).is_empty(),
                "{mode:?}: now == TimeGotoTick / 差 == DelayCall 不得触发"
            );
            assert!(
                st.is_time_goto && st.is_delay_call,
                "{mode:?}: 未到点不得改状态"
            );
            assert_eq!(
                poll_run_checks(&mut st, 1_051, mode, merchant).len(),
                2 - usize::from(mode == Fixed)
            );
        }
    }

    /// P4：每 tick 轮询 —— 未到点零触发、状态原样（不是一次性注册表）。
    #[test]
    fn p4_not_due_is_pure_noop() {
        let mut st = armed(1_000);
        for now in [1_000, 1_000, 1_049, 1_050] {
            assert!(poll_run_checks(&mut st, now, Fixed, merchant).is_empty());
            assert_eq!(st, armed(1_000));
        }
    }

    /// P5：`ClearDelayGoto` 按臂 —— literal 只清 TimeGoto 半边（DelayCall 仍会触发）；
    /// fixed 两半一起清（取消生效）。探针：`clear_isolated` 的 `IsDelayCall=True`。
    #[test]
    fn p5_clear_delay_goto_arm_split() {
        let mut literal = armed(1_000);
        clear_delay_goto(&mut literal, Literal);
        assert!(!literal.is_time_goto && literal.time_goto_label.is_empty());
        assert!(
            literal.is_delay_call,
            "literal：只清 TimeGoto，DelayCall 半边保留"
        );
        assert_eq!(
            poll_run_checks(&mut literal, 1_051, Literal, merchant).len(),
            1
        );

        let mut fixed = armed(1_000);
        clear_delay_goto(&mut fixed, Fixed);
        assert_eq!(
            fixed,
            DelayState::default(),
            "fixed：两半一起清（取消生效）"
        );
        assert!(poll_run_checks(&mut fixed, 1_051, Fixed, merchant).is_empty());
    }

    /// P6（字面臂）：`TimeGotoNpc` 是非商人 ⇒ 强转异常吞掉当 tick，DelayCall 推迟一 tick。
    /// 探针：`timegoto_non_merchant` Golds=[0]、`_next_tick` Golds=[0,1]。
    #[test]
    fn p6_literal_non_merchant_postpones_delay_call_one_tick() {
        let mut st = armed(1_000);
        let probe = |id: i32| {
            if id == 7 {
                NpcProbe::NormNpc
            } else {
                NpcProbe::Absent
            }
        };
        let tick1 = poll_run_checks(&mut st, 1_051, Literal, probe);
        assert!(tick1.is_empty(), "非商人 TimeGotoNpc：当 tick 零执行");
        assert!(
            !st.is_time_goto,
            "IsTimeGoto=false 先于强转落地（oracle 同序）"
        );
        assert!(st.is_delay_call, "DelayCall 半边被跳过、未清");
        let tick2 = poll_run_checks(&mut st, 1_052, Literal, probe);
        assert_eq!(tick2.len(), 1, "下一 tick 补触发 DelayCall 半边");
        assert_eq!(tick2[0].label, "@x");
    }

    /// P7（修复臂）：同样的非商人 `TimeGotoNpc` **不跳过、不推迟**（T-326 的第三件）。
    #[test]
    fn p7_fixed_ignores_time_goto_npc_type() {
        let mut st = armed(1_000);
        let probe = |id: i32| {
            if id == 7 {
                NpcProbe::NormNpc
            } else {
                NpcProbe::Absent
            }
        };
        let fires = poll_run_checks(&mut st, 1_051, Fixed, probe);
        assert_eq!(fires.len(), 1, "修复臂：NPC 类型不阻止到点执行");
        assert_eq!(st, DelayState::default());
    }

    /// 目标 NPC 已不在（`Absent`）：状态照清、零执行（oracle 的 null 查找语义）。
    #[test]
    fn absent_target_clears_state_without_firing() {
        for mode in [Fixed, Literal] {
            let mut st = armed(1_000);
            let fires = poll_run_checks(&mut st, 1_051, mode, |_| NpcProbe::Absent);
            assert!(fires.is_empty(), "{mode:?}: NPC 不在 ⇒ 不执行");
            assert!(!st.is_time_goto && !st.is_delay_call, "{mode:?}: 标志照清");
        }
    }

    /// 修复臂的「先到点者胜」：TimeGoto 未到点、DelayCall 先到 ⇒ 用 DelayCall 的 label，
    /// 两半一起清，TimeGoto 半边不会再发（单触发语义）。
    #[test]
    fn fixed_earliest_half_wins_and_cancels_the_other() {
        let mut st = DelayState::default();
        // TimeGotoTick = now+1000（远）；DelayCall = 50（近）。
        st.set_delay_call(50, "@x", 7, 1_000 + 1_000, 1_000);
        let fires = poll_run_checks(&mut st, 1_051, Fixed, merchant);
        assert_eq!(fires.len(), 1);
        assert_eq!(fires[0].label, "@x");
        assert!(poll_run_checks(&mut st, 9_999, Fixed, merchant).is_empty());
    }
}
