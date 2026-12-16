//! **取角色的控制流** —— C# `GameSrv/Services/FrnEngn.cs`（加载队列）+ `GameSrv/Word/Threads/CharacterDataProcessor.cs`
//! （读档循环）。本切片只做"控制流"，不碰 DB 线上协议（那是 S2b-2b）。
//!
//! 逐条对照：
//! - `AddToLoadRcdList`（`FrnEngn.cs:138-149`）：往 `m_LoadRcdList` 追加；
//! - `ProcessGameDate`（`:76-118`）的 **load 半边**：把 `m_LoadRcdList` 与 `m_LoadRcdTempList` **交换**（`:89-91`）
//!   ⇒ 消费者拿 temp、生产者继续塞 load，互不阻塞；
//! - `InSaveRcdList`（`:156-176`）：按 `ChrName` **OrdinalIgnoreCase** 线性找；
//! - `ProcessReadStorage`（`CharacterDataProcessor.cs:95-147`）+ `LoadCharacterData`（`:149-182`）：
//!   `SessionID == 0` 跳过（`:102-105`）；**保存中** ⇒ 重排队（`:112-121`，日志"角色数据保存中,稍后重新读取."）；
//!   否则 `QueryCharacterData(...)`（`:165`）：失败 ⇒ `SendOutConnectMsg` + 调用方 `NetChannel.CloseUser`
//!   + 日志"读取用户数据失败,踢出用户."（`:125-126`）；成功 ⇒ `AddUserOpenInfo`（`:171-178`，交给世界侧开人）；
//! - **注意 `SendOutConnectMsg` 在 oracle 里是"待实现"**：`TCP/TCPNetChannel.cs:388-402` 拼好了消息但**发送那句被注释掉**、
//!   只 `LogService.Info("待实现")` ⇒ 我们这一支也**不发帧**（只清槽 + 日志）。
//!
//! **登记不做（S2b-2b）**：真正的 DB 请求——`PlayerDataService.LoadRcd`（`:166-181`）→
//! `GameShare.DataServer.SendRequest`（`DataQueryServer.cs:62-90`：`ServerDataPacket` 头 + `EDCode(ServerRequestMessage)`
//! + `EDCode(LoadCharacterData)` + `Sign`），以及结果回收 `ProcessQueryQueue`（`:141-163`）。

/// 一次"取角色"请求（照 `ChannelMessageHandler.cs:323-337` 构造 `LoadDBInfo` 时填的字段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadDbInfo {
    pub account: String,
    pub chr_name: String,
    pub ipaddr: String,
    /// 认证链里的 `nSessionId`（`SessionID`）。
    pub session_id: i32,
    /// `SoftVersionDate`（客户端版本）。
    pub soft_version_date: i32,
    pub pay_ment: i32,
    pub pay_mode: i32,
    /// `SocketId` = 客户端 socket 句柄（`CloseUser`/踢人用它）。
    pub socket_id: i32,
    /// `GSocketIdx` = 网关侧的 `SessionId`。
    pub gate_socket_idx: u16,
    /// `GateIdx` = 该网关连接的线号（`ClientSession` 的 `ServiceId`）。
    pub gate_idx: i32,
    /// `NewUserTick`（`HUtil32.GetTickCount`，本切片按调用方传入的毫秒数填）。
    pub new_user_tick: i64,
    pub play_time: i64,
}

/// 读档循环对单个用户的处置（`CharacterDataProcessor.cs:106-143` 的三个出口）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadAction {
    /// 保存中 ⇒ 重排队（日志照 `:121`）。
    RequeueSaving { account: String, chr_name: String },
    /// 取数失败 ⇒ `CloseUser` + 日志照 `:126`（oracle 的 `SendOutConnectMsg` 是"待实现"、不发帧）。
    KickNoData {
        gate_idx: i32,
        socket_id: i32,
        account: String,
        chr_name: String,
    },
    /// 取数成功 ⇒ 交给世界侧开人（`AddUserOpenInfo`，`:171-178`；进世界属 S2b-2b/3）。
    StartQuery {
        query_id: i32,
        account: String,
        chr_name: String,
    },
    /// T-342 容量档准入排队：请求**未发出**（不分配 qid / 不建 opens/QueryQueue / 不占槽），
    /// 已进 admission FIFO 等 dispatch。`query` 闭包返回 [`QueryDispatch::Deferred`] 时产生。
    Deferred {
        gate_idx: i32,
        socket_id: i32,
        account: String,
        chr_name: String,
    },
    /// T-346 阶段 4：OrderGate 忙（同 account/chr 有在飞或 waiting）⇒ 不分配 qid、不发帧、
    /// 回 load_list 重排队（不踢人/不丢失；仅 on 路径出现）。
    RequeueBusy { account: String, chr_name: String },
}

/// T-342：`drain_read_storage` 的 `query` 闭包三态返回值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryDispatch {
    /// 已发出（分配了 qid）⇒ `LoadAction::StartQuery` + 出口 Success。
    Sent(i32),
    /// 容量档已入 admission FIFO、尚未发 ⇒ `LoadAction::Deferred` + 出口 Admitted。
    Deferred,
    /// 未连接 / send 失败 ⇒ `LoadAction::KickNoData` + 出口 Kicked。
    Failed,
    /// T-346：OrderGate 忙 ⇒ `LoadAction::RequeueBusy`（不分配 qid、不发帧、不踢）。
    Busy,
}

/// R7 §2.3 pending-save token 记录：账号/角色均存 ASCII 小写折叠键；空串不入键。
#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingSaveRecord {
    account: Option<String>,
    chr: Option<String>,
}

fn fold_pending_key(s: &str) -> Option<String> {
    if s.is_empty() {
        None
    } else {
        Some(s.to_ascii_lowercase())
    }
}

/// `FrnEngn` 的加载队列（双缓冲）+ 保存名单（`InSaveRcdList` 的判据）
/// + T-344 阶段 2 的 pending-save token 门与周期存档节流状态。
#[derive(Debug)]
pub struct FrontEngine {
    /// `m_LoadRcdList`（生产者侧）
    load_list: Vec<LoadDbInfo>,
    /// `m_LoadRcdTempList`（消费者侧）
    load_temp: Vec<LoadDbInfo>,
    /// `m_SaveRcdList` 里本切片只用得到 `ChrName`（`AddToSaveRcdList` 的口径）
    save_list: Vec<String>,
    /// T-344：pending save 票据表（`token -> account/chr 折叠键`）。
    pending_save_tokens: std::collections::HashMap<u64, PendingSaveRecord>,
    next_pending_token: u64,
    /// T-344：周期存档节流队列（off 时空队列、零堆分配、零观测）。
    pub(crate) save_pacing: crate::save_pacing::SavePacing,
}

impl Default for FrontEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl FrontEngine {
    #[must_use]
    pub fn new() -> Self {
        Self {
            load_list: Vec::new(),
            load_temp: Vec::new(),
            save_list: Vec::new(),
            pending_save_tokens: std::collections::HashMap::new(),
            next_pending_token: 0,
            save_pacing: crate::save_pacing::SavePacing::new(crate::save_pacing_mode()),
        }
    }

    /// `AddToLoadRcdList`（`FrnEngn.cs:138-149`）。
    pub fn add_to_load_rcd_list(&mut self, info: LoadDbInfo) {
        self.load_list.push(info);
    }

    /// `FrnEngn.DeleteHuman`（`FrnEngn.cs:208-226`）：按 `(GateIdx, SocketId)` 把**未完成的**读档项
    /// 从 `m_LoadRcdList` 里摘掉（`CloseUser` 时调用）。这里按 `socket_id` 匹配就够——
    /// 一个 socket 只属于一条网关连接，且本骨架的 load/temp 双缓冲在 [`Self::drain_read_storage`]
    /// 里会把项搬去 `load_temp` ⇒ **两边都要清**，否则下一轮 `swap_load_lists` 又把它搬回来。
    ///
    /// 返回被摘掉的条数（=0 表示本来就没有待读项，不是错误）。
    pub fn delete_human(&mut self, socket_id: i32) -> usize {
        let before = self.load_list.len() + self.load_temp.len();
        self.load_list.retain(|i| i.socket_id != socket_id);
        self.load_temp.retain(|i| i.socket_id != socket_id);
        let removed = before - (self.load_list.len() + self.load_temp.len());
        // **出口⑤**（卡 `openmir2-entry-gap-buckets`）：断线抢占把**未排水**的 logon 摘掉——
        // 这条路径原先完全不可见，是「enter 与 Σ出口对不上」的一个候选。
        crate::telemetry::record_logon_disconnect_drop(removed as u64);
        removed
    }

    /// 读档缓冲长度（只读诊断用）。
    #[must_use]
    pub fn load_list_len(&self) -> usize {
        self.load_list.len()
    }

    /// swap 后暂存缓冲长度（只读诊断用）。
    #[must_use]
    pub fn load_temp_len(&self) -> usize {
        self.load_temp.len()
    }

    /// `InSaveRcdList`（`:156-176`）：**OrdinalIgnoreCase** 比较（旧调用兼容；仅 chr 维度）。
    #[allow(dead_code)]
    #[must_use]
    pub fn in_save_rcd_list(&self, chr_name: &str) -> bool {
        self.save_list
            .iter()
            .any(|c| c.eq_ignore_ascii_case(chr_name))
            || (!chr_name.is_empty()
                && self.pending_save_tokens.values().any(|r| {
                    r.chr
                        .as_deref()
                        .is_some_and(|c| c.eq_ignore_ascii_case(chr_name))
                }))
    }

    /// T-344（R7 §2.3）：Account ∪ Chr pending-save 门。
    ///
    /// 命中条件：`save_list` 有该 chr（OrdinalIgnoreCase）**或** 任一 pending token 的
    /// chr 折叠匹配该 chr **或** account 非空且任一 token 的 account 折叠匹配该 account。
    #[must_use]
    pub fn in_save_rcd_list_for(&self, account: &str, chr_name: &str) -> bool {
        if self
            .save_list
            .iter()
            .any(|c| c.eq_ignore_ascii_case(chr_name))
        {
            return true;
        }
        let acct_fold = fold_pending_key(account);
        let chr_fold = fold_pending_key(chr_name);
        self.pending_save_tokens.values().any(|r| {
            (chr_fold.is_some() && r.chr.is_some() && r.chr == chr_fold)
                || (acct_fold.is_some() && r.account.is_some() && r.account == acct_fold)
        })
    }

    /// 创建一个 pending-save token（同 account/chr 可有多个 token，由调用方按所有权释放）；
    /// 返回唯一 token，并即时更新 `pacing_pending_tokens_current` gauge。
    pub fn begin_pending_save(&mut self, account: &str, chr_name: &str) -> u64 {
        let mut token = self.next_pending_token.wrapping_add(1);
        if token == 0 {
            token = 1;
        }
        while self.pending_save_tokens.contains_key(&token) {
            token = token.wrapping_add(1);
            if token == 0 {
                token = 1;
            }
        }
        self.next_pending_token = token;
        self.pending_save_tokens.insert(
            token,
            PendingSaveRecord {
                account: fold_pending_key(account),
                chr: fold_pending_key(chr_name),
            },
        );
        crate::telemetry::set_pacing_pending_tokens_current(self.pending_tokens_len());
        token
    }

    /// 释放 pending-save token（**幂等**：重复/未知 token no-op）；仅当无 token 占用时门解除。
    pub fn end_pending_save(&mut self, token: u64) -> bool {
        let removed = self.pending_save_tokens.remove(&token).is_some();
        if removed {
            crate::telemetry::set_pacing_pending_tokens_current(self.pending_tokens_len());
        }
        removed
    }

    #[must_use]
    pub fn pending_tokens_len(&self) -> u64 {
        u64::try_from(self.pending_save_tokens.len()).unwrap_or(u64::MAX)
    }

    /// T-346：查找同 chr（或同 account）的现存 pending token（pacing→waiting 直接移交用）。
    #[must_use]
    pub fn pending_token_for_save(&self, account: &str, chr_name: &str) -> Option<u64> {
        let acct = fold_pending_key(account);
        let chr = fold_pending_key(chr_name);
        self.pending_save_tokens
            .iter()
            .filter(|(_, r)| {
                (chr.is_some() && r.chr == chr) || (acct.is_some() && r.account == acct)
            })
            .map(|(t, _)| *t)
            .min()
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn save_list_len_for_tests(&self) -> usize {
        self.save_list.len()
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn pending_tokens_snapshot(&self) -> Vec<u64> {
        let mut v: Vec<u64> = self.pending_save_tokens.keys().copied().collect();
        v.sort_unstable();
        v
    }

    /// 保存侧入队（`AddToSaveRcdList`；**存档回写属 S2b-3**，本切片先只有单测用）。
    #[allow(dead_code)]
    pub fn begin_save(&mut self, chr_name: &str) {
        self.save_list.push(chr_name.to_string());
    }

    /// `FrnEngn.IsFull()`（`:120-133`）：oracle 的实现是 `m_SaveRcdList.Count >= int.MaxValue`
    /// ⇒ **实际恒 `false`**（1:1 搬，不“修”成有意义的容量上限；周期存档的 `!IsFull()` 门用到它，
    /// `WorldServer.cs:698`）。
    #[must_use]
    pub fn is_full(&self) -> bool {
        // 本宿主 `save_list` 是 `Vec<String>`，长度不可能 >= `i32::MAX`。
        self.save_list.len() >= usize::try_from(i32::MAX).unwrap_or(usize::MAX)
    }

    /// 保存侧出队（`RemoveSaveList`/`ClearSaveList` 的简化：按名字删第一条）。
    #[allow(dead_code)]
    pub fn end_save(&mut self, chr_name: &str) {
        if let Some(i) = self
            .save_list
            .iter()
            .position(|c| c.eq_ignore_ascii_case(chr_name))
        {
            self.save_list.remove(i);
        }
    }

    /// `ProcessGameDate`（`:76-118`）的 load 半边：交换 load/temp（`:89-91`）。
    fn swap_load_lists(&mut self) {
        std::mem::swap(&mut self.load_temp, &mut self.load_list);
    }

    /// 一轮读档：交换 → 逐个判定 → 清 temp（`ProcessReadStorage` `:95-147`）。
    ///
    /// `query` 是"向 DB 取该角色数据"的接缝（oracle 的 `QueryCharacterData` `:165`）：
    /// 返回 `Some(query_id)` = 请求已发出（oracle 随后 `AddUserOpenInfo`）；`None` = 取数失败 ⇒ 踢。
    /// **本切片传的闭包恒返回 `None`**（还没有 DB 链路）⇒ 行为等价于"DBSvr 未连接"时 oracle 的做法。
    pub fn drain_read_storage(
        &mut self,
        mut query: impl FnMut(&LoadDbInfo) -> QueryDispatch,
    ) -> Vec<LoadAction> {
        self.swap_load_lists();
        let temp = std::mem::take(&mut self.load_temp);
        let mut actions = Vec::with_capacity(temp.len());
        for info in &temp {
            // **RAII 出口守卫**：本迭代无论从哪条路径离开（含 `continue`），Drop 都会计一次出口。
            let mut exit_guard = crate::telemetry::LogonExitGuard::new();
            if info.session_id == 0 {
                exit_guard.set(crate::telemetry::LogonExitReason::ZeroSession);
                // 分支③：`SessionID == 0` 被跳过（卡 `openmir2-entry-gap-buckets`）
                let _ = crate::telemetry::record_logon_no_request(
                    crate::telemetry::LogonNoRequest::ZeroSession,
                );
                continue; // `:102-105`
            }
            if self.in_save_rcd_list_for(&info.account, &info.chr_name) {
                exit_guard.set(crate::telemetry::LogonExitReason::Requeue);
                // 分支④：保存中重排队（卡 `openmir2-entry-gap-buckets`）
                let _ = crate::telemetry::record_logon_no_request(
                    crate::telemetry::LogonNoRequest::Requeue,
                );
                // `:154-158` ⇒ 调用方重排队（`:112-121`）
                self.load_list.push(info.clone());
                actions.push(LoadAction::RequeueSaving {
                    account: info.account.clone(),
                    chr_name: info.chr_name.clone(),
                });
                continue;
            }
            match query(info) {
                QueryDispatch::Sent(query_id) => {
                    exit_guard.set(crate::telemetry::LogonExitReason::Success);
                    actions.push(LoadAction::StartQuery {
                        query_id,
                        account: info.account.clone(),
                        chr_name: info.chr_name.clone(),
                    });
                }
                QueryDispatch::Deferred => {
                    exit_guard.set(crate::telemetry::LogonExitReason::Admitted);
                    actions.push(LoadAction::Deferred {
                        gate_idx: info.gate_idx,
                        socket_id: info.socket_id,
                        account: info.account.clone(),
                        chr_name: info.chr_name.clone(),
                    });
                }
                QueryDispatch::Failed => {
                    exit_guard.set(crate::telemetry::LogonExitReason::Kicked);
                    actions.push(LoadAction::KickNoData {
                        gate_idx: info.gate_idx,
                        socket_id: info.socket_id,
                        account: info.account.clone(),
                        chr_name: info.chr_name.clone(),
                    });
                }
                QueryDispatch::Busy => {
                    exit_guard.set(crate::telemetry::LogonExitReason::Requeue);
                    crate::telemetry::record_multiconn_load_requeued_busy();
                    self.load_list.push(info.clone());
                    actions.push(LoadAction::RequeueBusy {
                        account: info.account.clone(),
                        chr_name: info.chr_name.clone(),
                    });
                }
            }
        }
        // **滞留归位**：本轮排水后仍待在缓冲里（还没轮到下一拍 swap）的条数——用来给
        // 「enter 与出口对不上」的缺口定位（卡 `openmir2-entry-gap-buckets`）。
        crate::telemetry::record_logon_pending(
            (self.load_list.len() + self.load_temp.len()) as u64,
        );
        crate::telemetry::record_logon_in_flight_sample();
        actions // temp 已被 take ⇒ 等价于 `ClearLoadRcdTempList`（`:145`）
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `CloseUser` 的 `FrontEngine.DeleteHuman`：`delete_human` 必须把未读项从 **load 与 temp 两边**
    /// 都摘掉（只清 load 侧、下一轮 `swap_load_lists` 会把 temp 里的搬回来 ⇒ 连接断了还会去 DBSvr 取档）。
    #[test]
    fn delete_human_removes_pending_load_on_both_buffers() {
        let mut e = FrontEngine::new();
        e.load_list.push(info("a", "hero_a", 5));
        e.load_temp.push(info("b", "hero_b", 6));
        assert_eq!(e.delete_human(4242), 2, "load 与 temp 两边各一条都要摘掉");
        assert!(e.load_list.is_empty());
        assert!(e.load_temp.is_empty());
        assert_eq!(e.delete_human(4242), 0, "幂等：再删没有可删的");
        // 只按 socket 匹配：别的 socket 不动
        e.load_list.push(LoadDbInfo {
            socket_id: 7,
            ..info("c", "hero_c", 7)
        });
        assert_eq!(e.delete_human(4242), 0);
        assert_eq!(e.load_list.len(), 1, "socket_id=7 的项不得被误删");
    }

    fn info(account: &str, chr: &str, session_id: i32) -> LoadDbInfo {
        LoadDbInfo {
            account: account.to_string(),
            chr_name: chr.to_string(),
            ipaddr: "127.0.0.1".to_string(),
            session_id,
            soft_version_date: 120020522,
            pay_ment: 1,
            pay_mode: 1,
            socket_id: 4242,
            gate_socket_idx: 77,
            gate_idx: 0,
            new_user_tick: 0,
            play_time: 3600,
        }
    }

    #[test]
    fn double_buffer_delivers_each_request_once() {
        let mut e = FrontEngine::new();
        e.add_to_load_rcd_list(info("a", "hero_a", 5));
        e.add_to_load_rcd_list(info("b", "hero_b", 6));
        let acts = e.drain_read_storage(|_| QueryDispatch::Sent(11));
        assert_eq!(acts.len(), 2, "两个请求各出一条动作");
        assert!(matches!(
            acts[0],
            LoadAction::StartQuery { query_id: 11, .. }
        ));
        assert!(
            acts[1].clone()
                == LoadAction::StartQuery {
                    query_id: 11,
                    account: "b".into(),
                    chr_name: "hero_b".into()
                }
        );
        // 再 drain 一次：temp 已清 ⇒ 无动作（不会重复处理）
        assert!(e.drain_read_storage(|_| QueryDispatch::Sent(11)).is_empty());
    }

    #[test]
    fn saving_character_is_requeued_then_processed_next_round() {
        let mut e = FrontEngine::new();
        e.begin_save("Hero_A"); // 大小写不同也命中（OrdinalIgnoreCase）
        e.add_to_load_rcd_list(info("a", "hero_a", 5));
        let acts = e.drain_read_storage(|_| QueryDispatch::Sent(1));
        assert_eq!(
            acts,
            vec![LoadAction::RequeueSaving {
                account: "a".into(),
                chr_name: "hero_a".into()
            }]
        );
        // 保存结束后下一轮才真取数
        e.end_save("hero_a");
        let acts2 = e.drain_read_storage(|_| QueryDispatch::Sent(9));
        assert_eq!(
            acts2,
            vec![LoadAction::StartQuery {
                query_id: 9,
                account: "a".into(),
                chr_name: "hero_a".into()
            }]
        );
    }

    #[test]
    fn query_failure_kicks_and_session_zero_is_skipped() {
        let mut e = FrontEngine::new();
        e.add_to_load_rcd_list(info("a", "hero_a", 0)); // SessionID == 0 ⇒ 跳过（`:102-105`）
        e.add_to_load_rcd_list(info("b", "hero_b", 6));
        let acts = e.drain_read_storage(|_| QueryDispatch::Failed); // DB 链路不在 ⇒ 取数失败
        assert_eq!(
            acts,
            vec![LoadAction::KickNoData {
                gate_idx: 0,
                socket_id: 4242,
                account: "b".into(),
                chr_name: "hero_b".into()
            }]
        );
    }

    #[test]
    fn in_save_list_case_insensitive_and_removable() {
        let mut e = FrontEngine::new();
        assert!(!e.in_save_rcd_list("hero"));
        e.begin_save("HERO");
        assert!(e.in_save_rcd_list("Hero"), "OrdinalIgnoreCase");
        e.end_save("hero");
        assert!(!e.in_save_rcd_list("HERO"));
    }

    /// T-342 N6：`QueryDispatch::Deferred` ⇒ `LoadAction::Deferred` + 出口桶 Admitted（无 qid/无请求）；
    /// 三态同轮混排时动作各归其位。
    #[test]
    fn deferred_produces_deferred_action_and_admitted_exit() {
        let mut e = FrontEngine::new();
        e.add_to_load_rcd_list(info("a", "hero_a", 5));
        let acts = e.drain_read_storage(|_| QueryDispatch::Deferred);
        assert_eq!(
            acts,
            vec![LoadAction::Deferred {
                gate_idx: 0,
                socket_id: 4242,
                account: "a".into(),
                chr_name: "hero_a".into()
            }]
        );
    }

    /// T-344 2-R7/2-R26：pending token 的 Account∪Chr 门（大小写折叠、空串无键、多 token
    /// 引用计数、幂等 end、account 异角色阻挡、drain_read_storage requeue）。
    #[test]
    fn t344_r7_r26_pending_token_gate_account_and_chr() {
        let _g = crate::save_pacing::T344_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut e = FrontEngine::new();
        assert_eq!(e.pending_tokens_len(), 0);
        let t = e.begin_pending_save("Acct", "Hero");
        assert_eq!(e.pending_tokens_len(), 1);
        assert_eq!(crate::telemetry::pacing_pending_tokens_current(), 1);
        assert!(e.in_save_rcd_list("hero"));
        assert!(e.in_save_rcd_list_for("ACCT", "HERO"));
        assert!(
            e.in_save_rcd_list_for("acct", "other_role"),
            "同账号异角色被挡"
        );
        assert!(!e.in_save_rcd_list_for("other", "other"));
        e.add_to_load_rcd_list(info("acct", "other_role", 5));
        let acts = e.drain_read_storage(|_| panic!("pending account gate 必须 requeue"));
        assert_eq!(
            acts,
            vec![LoadAction::RequeueSaving {
                account: "acct".into(),
                chr_name: "other_role".into()
            }]
        );
        assert!(e.end_pending_save(t));
        assert!(!e.end_pending_save(t), "end 幂等");
        assert_eq!(e.pending_tokens_len(), 0);
        assert_eq!(crate::telemetry::pacing_pending_tokens_current(), 0);
        assert!(!e.in_save_rcd_list_for("acct", "hero"));
        assert!(!e.in_save_rcd_list("hero"));

        // 空 account/chr 不建键：不挡任何请求。
        let empty = e.begin_pending_save("", "");
        assert_eq!(e.pending_tokens_snapshot(), vec![empty]);
        assert!(!e.in_save_rcd_list_for("acct", "hero"));
        assert!(e.end_pending_save(empty));

        // 多 token 独立：同 chr 两个 token，释放一个仍挡，两个都释放才解门。
        let a = e.begin_pending_save("a1", "C");
        let b = e.begin_pending_save("a2", "c");
        assert!(e.end_pending_save(a));
        assert!(e.in_save_rcd_list_for("a2", "C"), "仍有 b 持有");
        assert!(e.end_pending_save(b));
        assert!(!e.in_save_rcd_list_for("a2", "C"));
        assert_eq!(e.pending_tokens_len(), 0);
    }
}
