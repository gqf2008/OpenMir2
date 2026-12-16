//! 阶段 4（T-346）GameSrv 侧 OrderGate：account 分片、Account∪Chr 双键单在飞、
//! waiting_save 域 FIFO/同 chr 原位更新、qid_link(sent_generation) 与释放账本。
//!
//! 仅 sim 线程单线程访问（`DbWiring` 内），无需内部锁；所有计数走 telemetry（off 时无人调用）。

use std::collections::{BTreeMap, HashMap, VecDeque};

/// inflight 无终态兜底释放（ms；窗口要求 timeout=0）。
pub const CHR_GATE_STALE_RELEASE_MS: i64 = 120_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateKind {
    Load,
    Save,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateRelease {
    Reply,
    SendFail,
    GiveUp,
    QueueDrop,
    Abandon,
    LinkReset,
    ShutdownTimeout,
    StaleTimeout,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum OrderKey {
    Account(String),
    Chr(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrderKeys {
    pub account: Option<String>,
    pub chr: Option<String>,
}

fn fold(raw: &str) -> Option<String> {
    if raw.is_empty() {
        None
    } else {
        Some(raw.to_ascii_lowercase())
    }
}

impl OrderKeys {
    #[must_use]
    pub fn from_raw(account: &str, chr: &str) -> Self {
        Self {
            account: fold(account),
            chr: fold(chr),
        }
    }
    #[must_use]
    pub fn canonical_keys(&self) -> Vec<OrderKey> {
        let mut out = Vec::new();
        if let Some(a) = &self.account {
            out.push(OrderKey::Account(a.clone()));
        }
        if let Some(c) = &self.chr {
            out.push(OrderKey::Chr(c.clone()));
        }
        out
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.account.is_none() && self.chr.is_none()
    }
    #[must_use]
    pub fn intersects(&self, other: &Self) -> bool {
        (self.account.is_some() && self.account == other.account)
            || (self.chr.is_some() && self.chr == other.chr)
    }
}

/// FNV-1a 64（account/chr 折叠字节）。
#[must_use]
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// account 一致分片：account 非空用 account，否则 chr，均空落 link 0（返回空键标记）。
#[must_use]
pub fn link_for(account: &str, chr: &str, n: usize) -> (usize, bool) {
    if n == 0 {
        return (0, true);
    }
    if let Some(a) = fold(account) {
        #[allow(clippy::cast_possible_truncation)]
        return ((fnv1a64(a.as_bytes()) % n as u64) as usize, false);
    }
    if let Some(c) = fold(chr) {
        #[allow(clippy::cast_possible_truncation)]
        return ((fnv1a64(c.as_bytes()) % n as u64) as usize, false);
    }
    (0, true)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QidLink {
    pub link: usize,
    pub kind: GateKind,
    pub sent_generation: u64,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct InflightInfo {
    pub keys: OrderKeys,
    pub kind: GateKind,
    pub link: usize,
    pub since_ms: i64,
    pub sent_generation: u64,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitingSaveSource {
    PeriodicZone0 { save_time: i64 },
    PeriodicZoneK,
    Direct,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingSave {
    pub account: String,
    pub chr_name: String,
    pub packet: Vec<u8>,
    pub enqueued_ms: i64,
    pub source: WaitingSaveSource,
    pub pending_token: u64,
    pub keys: OrderKeys,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitingPushOutcome {
    /// true = 同 chr 已存在 waiting 条目，本次原位更新（保留原 token/位置）。
    pub coalesced: bool,
    /// Some(t) = incoming token（t）与保留 token 不同，宿主必须立即 end_pending_save(t) 恰一次。
    pub end_incoming_token: Option<u64>,
}

#[derive(Debug, Default)]
pub struct OrderGate {
    inflight_by_qid: HashMap<i32, InflightInfo>,
    inflight_keys: HashMap<OrderKey, i32>,
    waiting_save_by_domain: BTreeMap<OrderKey, VecDeque<WaitingSave>>,
    qid_link: HashMap<i32, QidLink>,
}

fn waiting_count(g: &OrderGate) -> u64 {
    g.waiting_save_by_domain
        .values()
        .map(|q| q.len() as u64)
        .sum()
}

impl OrderGate {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn is_busy(&self, account: &str, chr: &str) -> bool {
        let keys = OrderKeys::from_raw(account, chr);
        if keys.is_empty() {
            return false;
        }
        let key_list = keys.canonical_keys();
        if key_list.iter().any(|k| self.inflight_keys.contains_key(k)) {
            return true;
        }
        self.waiting_save_by_domain
            .values()
            .any(|q| q.iter().any(|w| w.keys.intersects(&keys)))
    }

    #[must_use]
    pub fn keys_free(&self, keys: &OrderKeys) -> bool {
        keys.canonical_keys()
            .iter()
            .all(|k| !self.inflight_keys.contains_key(k))
    }

    /// 真实 send Ok 后登记；返回 false 表示 keys 与当前 inflight 冲突（调用方不应发生）。
    #[allow(clippy::too_many_arguments)]
    pub fn enter(
        &mut self,
        qid: i32,
        account: &str,
        chr: &str,
        kind: GateKind,
        link: usize,
        sent_generation: u64,
        now_ms: i64,
    ) -> bool {
        let keys = OrderKeys::from_raw(account, chr);
        if !self.keys_free(&keys) {
            return false;
        }
        let key_list = keys.canonical_keys();
        for k in &key_list {
            self.inflight_keys.insert(k.clone(), qid);
        }
        self.inflight_by_qid.insert(
            qid,
            InflightInfo {
                keys,
                kind,
                link,
                since_ms: now_ms,
                sent_generation,
            },
        );
        self.qid_link.insert(
            qid,
            QidLink {
                link,
                kind,
                sent_generation,
            },
        );
        crate::telemetry::record_chr_gate_entered();
        crate::telemetry::set_chr_gate_inflight_current(self.inflight_by_qid.len() as u64);
        true
    }

    /// 唯一释放入口（幂等：qid 不在表 ⇒ None，不计数）：移除 gate/qid_link 并计 cause。
    pub fn release(&mut self, qid: i32, cause: GateRelease) -> Option<OrderKeys> {
        let info = self.inflight_by_qid.remove(&qid)?;
        for k in info.keys.canonical_keys() {
            if self.inflight_keys.get(&k).copied() == Some(qid) {
                self.inflight_keys.remove(&k);
            }
        }
        self.qid_link.remove(&qid);
        crate::telemetry::record_chr_gate_released(cause);
        crate::telemetry::set_chr_gate_inflight_current(self.inflight_by_qid.len() as u64);
        Some(info.keys)
    }

    #[cfg(test)]
    #[must_use]
    pub fn inflight_len(&self) -> usize {
        self.inflight_by_qid.len()
    }
    #[allow(dead_code)]
    #[must_use]
    pub fn inflight_info(&self, qid: i32) -> Option<&InflightInfo> {
        self.inflight_by_qid.get(&qid)
    }
    #[cfg(test)]
    #[must_use]
    pub fn qid_link_len(&self) -> usize {
        self.qid_link.len()
    }
    #[allow(dead_code)]
    #[must_use]
    pub fn qid_link_get(&self, qid: i32) -> Option<&QidLink> {
        self.qid_link.get(&qid)
    }

    /// 按 (link, failed_gen) 收集并移除 qid_link 中 `link==i && sent_generation <= gen` 的 qid；
    /// 返回确定性升序。不需要（不应）清理更新代条目。
    pub fn take_stale_link_qids(&mut self, link: usize, failed_gen: u64) -> Vec<i32> {
        let mut qids: Vec<i32> = self
            .qid_link
            .iter()
            .filter(|(_, v)| v.link == link && v.sent_generation <= failed_gen)
            .map(|(q, _)| *q)
            .collect();
        qids.sort_unstable();
        for q in &qids {
            self.qid_link.remove(q);
        }
        qids
    }

    #[cfg(test)]
    #[must_use]
    pub fn waiting_len(&self) -> usize {
        self.waiting_save_by_domain
            .values()
            .map(VecDeque::len)
            .sum()
    }

    fn domain_key(account: &str, chr: &str) -> OrderKey {
        if let Some(a) = fold(account) {
            OrderKey::Account(a)
        } else if let Some(c) = fold(chr) {
            OrderKey::Chr(c)
        } else {
            OrderKey::Chr(String::new())
        }
    }

    #[must_use]
    pub fn waiting_chr_token(&self, account: &str, chr: &str) -> Option<u64> {
        let dom = Self::domain_key(account, chr);
        self.waiting_save_by_domain.get(&dom).and_then(|q| {
            q.iter()
                .find(|w| w.chr_name.eq_ignore_ascii_case(chr))
                .map(|w| w.pending_token)
        })
    }

    /// 入 waiting_save（域 = account 非空否则 chr）；同 chr 原位更新（保留位置/原 token，
    /// 覆盖 packet/enqueued_ms/source）；返回需由 caller 立即 end 的 incoming token（若不同）。
    #[allow(clippy::too_many_arguments)]
    pub fn push_waiting(
        &mut self,
        account: &str,
        chr_name: &str,
        packet: Vec<u8>,
        enqueued_ms: i64,
        source: WaitingSaveSource,
        pending_token: u64,
    ) -> WaitingPushOutcome {
        let dom = Self::domain_key(account, chr_name);
        let keys = OrderKeys::from_raw(account, chr_name);
        if let Some(q) = self.waiting_save_by_domain.get_mut(&dom) {
            if let Some(existing) = q
                .iter_mut()
                .find(|w| w.chr_name.eq_ignore_ascii_case(chr_name))
            {
                let kept = existing.pending_token;
                existing.packet = packet;
                existing.enqueued_ms = enqueued_ms;
                existing.source = source;
                crate::telemetry::record_chr_gate_save_coalesced();
                let end_incoming_token = (pending_token != kept).then_some(pending_token);
                return WaitingPushOutcome {
                    coalesced: true,
                    end_incoming_token,
                };
            }
        }
        self.waiting_save_by_domain
            .entry(dom)
            .or_default()
            .push_back(WaitingSave {
                account: account.to_string(),
                chr_name: chr_name.to_string(),
                packet,
                enqueued_ms,
                source,
                pending_token,
                keys,
            });
        crate::telemetry::set_chr_gate_waiting_current(waiting_count(self));
        WaitingPushOutcome {
            coalesced: false,
            end_incoming_token: None,
        }
    }

    /// 取一个可派发 waiting_save（各 account 域 FIFO；仅当该域队首 keys 与 inflight 无冲突；
    /// 不越过同域队首）。
    pub fn pop_dispatchable_waiting(&mut self) -> Option<WaitingSave> {
        let mut chosen: Option<OrderKey> = None;
        for (dom, q) in &self.waiting_save_by_domain {
            if let Some(front) = q.front() {
                if self.keys_free(&front.keys) {
                    chosen = Some(dom.clone());
                    break;
                }
            }
        }
        let dom = chosen?;
        let entry = self
            .waiting_save_by_domain
            .get_mut(&dom)
            .and_then(VecDeque::pop_front);
        if self
            .waiting_save_by_domain
            .get(&dom)
            .is_some_and(VecDeque::is_empty)
        {
            self.waiting_save_by_domain.remove(&dom);
        }
        crate::telemetry::set_chr_gate_waiting_current(waiting_count(self));
        entry
    }

    /// 移除指定 chr 的 waiting（直接保存覆盖等）：返回被移除条目的 token 列表（按原序）。
    #[allow(dead_code)]
    pub fn remove_waiting_for_chr(&mut self, account: &str, chr: &str) -> Vec<u64> {
        let mut removed = Vec::new();
        let mut empty_domains = Vec::new();
        for (dom, q) in &mut self.waiting_save_by_domain {
            let before = q.len();
            let mut kept = VecDeque::with_capacity(before);
            while let Some(w) = q.pop_front() {
                if w.chr_name.eq_ignore_ascii_case(chr) {
                    removed.push(w.pending_token);
                } else {
                    kept.push_back(w);
                }
            }
            *q = kept;
            if q.is_empty() {
                empty_domains.push(dom.clone());
            }
        }
        for dom in empty_domains {
            self.waiting_save_by_domain.remove(&dom);
        }
        for _ in &removed {
            crate::telemetry::record_chr_gate_save_superseded();
        }
        let _ = account;
        crate::telemetry::set_chr_gate_waiting_current(waiting_count(self));
        removed
    }

    /// LinkReset：丢弃 domain link_idx == link 的全部 waiting_save，返回其 token（各恰 end 一次）；
    /// 计 `chr_gate_wait_discarded_on_link_reset_total` 每条。
    pub fn discard_waiting_for_link(&mut self, link: usize, n_links: usize) -> Vec<u64> {
        let mut removed = Vec::new();
        let mut empty_domains = Vec::new();
        for (dom, q) in &mut self.waiting_save_by_domain {
            let dom_link = match dom {
                OrderKey::Account(a) => link_for(a, "", n_links),
                OrderKey::Chr(c) => link_for("", c, n_links),
            }
            .0;
            if dom_link == link {
                while let Some(w) = q.pop_front() {
                    crate::telemetry::record_chr_gate_wait_discarded_on_link_reset();
                    glog_warn_discard(&w, link);
                    removed.push(w.pending_token);
                }
                empty_domains.push(dom.clone());
            }
        }
        for dom in empty_domains {
            self.waiting_save_by_domain.remove(&dom);
        }
        crate::telemetry::set_chr_gate_waiting_current(waiting_count(self));
        removed
    }

    /// pump 派发遇断链/发送失败：把刚弹出某域的条目放回该域**队首**（保留原 token/包/位置），
    /// 不结束 token；下一次 pump 或 LinkReset 再按正常路径处理。
    pub fn requeue_waiting_front(&mut self, entry: WaitingSave) {
        let dom = Self::domain_key(&entry.account, &entry.chr_name);
        self.waiting_save_by_domain
            .entry(dom)
            .or_default()
            .push_front(entry);
        crate::telemetry::set_chr_gate_waiting_current(waiting_count(self));
    }

    /// 某 token 是否仍被 waiting 条目持有（pacing/direct 令牌移交后调用方据此避免重复 end）。
    #[must_use]
    pub fn waiting_has_token(&self, token: u64) -> bool {
        self.waiting_save_by_domain
            .values()
            .any(|q| q.iter().any(|w| w.pending_token == token))
    }

    /// 关服排空：按域 FIFO 取出全部 waiting 条目并清空（调用方逐条绕过 gate 直发并 end token）。
    pub fn drain_all_waiting_entries(&mut self) -> Vec<WaitingSave> {
        let mut out = Vec::new();
        for q in self.waiting_save_by_domain.values_mut() {
            while let Some(w) = q.pop_front() {
                out.push(w);
            }
        }
        self.waiting_save_by_domain.clear();
        crate::telemetry::set_chr_gate_waiting_current(0);
        out
    }

    /// 关服排空：返回全部 waiting token 并清空（不按 link reset 计 discarded）。
    #[allow(dead_code)]
    pub fn drain_all_waiting_tokens(&mut self) -> Vec<u64> {
        let mut removed = Vec::new();
        for q in self.waiting_save_by_domain.values_mut() {
            while let Some(w) = q.pop_front() {
                removed.push(w.pending_token);
            }
        }
        self.waiting_save_by_domain.clear();
        crate::telemetry::set_chr_gate_waiting_current(0);
        removed
    }

    /// 兜底 stale：超过 `CHR_GATE_STALE_RELEASE_MS` 的 inflight 逐个 release(StaleTimeout)，
    /// 返回被释放 qid 列表（供宿主同步清理但保留 save_list/in_save 原语义）。
    pub fn release_stale(&mut self, now_ms: i64) -> Vec<i32> {
        let stale: Vec<i32> = self
            .inflight_by_qid
            .iter()
            .filter(|(_, info)| now_ms.saturating_sub(info.since_ms) >= CHR_GATE_STALE_RELEASE_MS)
            .map(|(q, _)| *q)
            .collect();
        let mut released = stale.clone();
        released.sort_unstable();
        for q in stale {
            let _ = self.release(q, GateRelease::StaleTimeout);
        }
        released
    }

    /// 测试：当前 waiting 条目快照（域顺序 + 队列顺序）。
    #[cfg(test)]
    pub(crate) fn waiting_snapshot(&self) -> Vec<WaitingSave> {
        self.waiting_save_by_domain
            .values()
            .flat_map(|q| q.iter().cloned())
            .collect()
    }

    /// 测试：qid→link 映射快照。
    #[cfg(test)]
    pub(crate) fn qid_links(&self) -> Vec<(i32, usize, u64)> {
        let mut v: Vec<_> = self
            .qid_link
            .iter()
            .map(|(q, l)| (*q, l.link, l.sent_generation))
            .collect();
        v.sort_unstable();
        v
    }
}

fn glog_warn_discard(w: &WaitingSave, link: usize) {
    crate::glog!(
        "WRN",
        "LinkReset 丢弃等待存档 ChrName:{} Account:{}（阶段 4 连接重置） link={link}",
        w.chr_name,
        w.account
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharding_account_primary_chr_fallback_fold_and_empty() {
        let (a, empty) = link_for("Acct", "chrA", 4);
        let (b, empty2) = link_for("acct", "other", 4);
        assert_eq!(a, b, "同 account 大小写折叠必须同 link");
        assert!(!empty && !empty2);
        let (c, empty3) = link_for("", "Hero", 4);
        let (d, _) = link_for("", "hero", 4);
        assert_eq!(c, d, "空 account 退化 chr 折叠");
        assert!(!empty3);
        let (e, empty4) = link_for("", "", 4);
        assert_eq!(e, 0);
        assert!(empty4);
    }

    #[test]
    fn account_chr_dual_key_busy_and_release_idempotent() {
        let mut g = OrderGate::new();
        assert!(g.enter(10, "Acct", "Hero", GateKind::Save, 0, 0, 100));
        assert!(
            !g.enter(11, "Acct", "Other", GateKind::Load, 0, 0, 100),
            "单在飞：同 account 冲突 enter 必须拒绝"
        );
        assert!(g.is_busy("acct", "Other")); // 同 account 任意角色
        assert!(g.is_busy("Other", "hero")); // 同 chr 跨账号
        assert!(!g.is_busy("Other", "Other"));
        assert!(!g.is_busy("", "")); // 无键不忙
        assert_eq!(g.qid_link_len(), 1);
        let keys = g.release(10, GateRelease::Reply).unwrap();
        assert_eq!(keys.account.as_deref(), Some("acct"));
        assert!(g.release(10, GateRelease::Reply).is_none(), "释放幂等");
        assert!(!g.is_busy("acct", "Hero"));
        assert_eq!(g.qid_link_len(), 0);
        assert!(g.enter(11, "Acct", "Other", GateKind::Load, 0, 0, 100));
        assert!(g.release(11, GateRelease::Reply).is_some());
    }

    #[test]
    fn waiting_domain_fifo_coalesce_tokens_and_link_reset_discard() {
        let mut g = OrderGate::new();
        assert!(g.enter(1, "acct", "hero", GateKind::Save, 0, 0, 0));
        // 同 account 不同角色：同域不同条目独立 token，不互相覆盖
        let o1 = g.push_waiting(
            "acct",
            "hero",
            b"A".to_vec(),
            1,
            WaitingSaveSource::Direct,
            11,
        );
        assert!(!o1.coalesced);
        let o2 = g.push_waiting(
            "acct",
            "other",
            b"B".to_vec(),
            2,
            WaitingSaveSource::Direct,
            12,
        );
        assert!(!o2.coalesced);
        assert_eq!(g.waiting_len(), 2);
        // 同 chr 原位更新：保留位置/原 token，end incoming token 恰一次
        let o3 = g.push_waiting(
            "ACCT",
            "Hero",
            b"A2".to_vec(),
            3,
            WaitingSaveSource::PeriodicZoneK,
            13,
        );
        assert!(o3.coalesced);
        assert_eq!(o3.end_incoming_token, Some(13));
        assert_eq!(g.waiting_chr_token("acct", "hero"), Some(11));
        let snap = g.waiting_snapshot();
        assert_eq!(snap.len(), 2);
        assert_eq!(snap[0].chr_name, "hero");
        assert_eq!(snap[0].packet, b"A2");
        assert_eq!(snap[0].pending_token, 11);
        assert_eq!(snap[1].chr_name, "other");
        // 门占用时 waiting 不可派发；释放后可派发同域 FIFO
        assert!(g.pop_dispatchable_waiting().is_none());
        g.release(1, GateRelease::Reply);
        let first = g.pop_dispatchable_waiting().unwrap();
        assert_eq!(first.chr_name, "hero");
        assert_eq!(first.pending_token, 11);
        // LinkReset 丢弃对应 link 域
        let dom_link = link_for("acct", "", 4).0;
        let toks = g.discard_waiting_for_link(dom_link, 4);
        assert_eq!(toks, vec![12]);
        assert_eq!(g.waiting_len(), 0);
        // drain_all
        let o4 = g.push_waiting("x", "y", vec![], 1, WaitingSaveSource::Direct, 7);
        assert!(!o4.coalesced);
        assert_eq!(g.drain_all_waiting_tokens(), vec![7]);
        assert_eq!(g.waiting_len(), 0);
    }

    #[test]
    fn stale_qids_filter_and_generation_ledger() {
        let mut g = OrderGate::new();
        assert!(g.enter(1, "a", "x", GateKind::Load, 1, 0, 10));
        assert!(g.enter(2, "b", "y", GateKind::Load, 1, 1, 10));
        assert!(g.enter(3, "c", "z", GateKind::Load, 0, 0, 10));
        assert_eq!(g.qid_links(), vec![(1, 1, 0), (2, 1, 1), (3, 0, 0)]);
        // failed_gen=0 只清 link1 sent_generation<=0 的旧 qid；gen1 新代保留
        assert_eq!(g.take_stale_link_qids(1, 0), vec![1]);
        assert_eq!(g.take_stale_link_qids(1, 1), vec![2]);
        assert_eq!(g.qid_link_len(), 1);
        assert_eq!(g.qid_link_get(3).unwrap().link, 0);
        // 旧代 qid 先按 LinkReset 释放（模拟 poll_link_resets 调 helper）
        g.release(1, GateRelease::LinkReset);
        g.release(2, GateRelease::LinkReset);
        // stale timeout 兜底（120s）
        let released = g.release_stale(10 + CHR_GATE_STALE_RELEASE_MS);
        assert_eq!(released, vec![3]);
        assert_eq!(g.inflight_len(), 0);
    }
}
