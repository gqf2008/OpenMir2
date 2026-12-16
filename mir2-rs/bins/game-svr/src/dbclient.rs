//! GameSvr → DBSvr 的**取角色请求**编码 —— 照 `src/GameSrv/Services/DataQueryServer.cs:62-90`
//! （`SendRequest` + `SendMessage`）与 `PlayerDataService.cs:166-181`（`LoadRcd`）。
//!
//! 线上形态（**用部署件的序列化器实测钉住**，不是照直觉推 MemoryPack 布局）：
//! ```text
//! frame = ServerDataPacket{ PacketCode:u32, PacketLen:u16 }        // 6 字节定长头（:80-88）
//!       + ServerRequestData{ QueryId:i32, Message:byte[], Packet:byte[], Sign:byte[] }
//! ```
//! 其中 `Message = EDCode(Serialize(ServerRequestMessage{Recog,Ident,Param,Tag,Series}))`、
//! `Packet = EDCode(Serialize(LoadCharacterData{Account,ChrName,UserAddr,SessionID}))`、
//! `Sign = EDCode(LE32(MakeLong((ushort)(queryId ^ 170), (ushort)(msg.len + pkt.len + 6))))`（`:72-73`）。
//!
//! MemoryPack 的两条布局事实（实测）：
//! 1. **`[MemoryPackable]` 且非"unmanaged"的类型**（`ServerRequestMessage` 是 class、`LoadCharacterData`
//!    含 string）会在最前面写 **成员数字节**（5 / 4）；`ServerDataPacket` 全是值类型 ⇒ **裸布局**（6 字节、无前缀）；
//! 2. `string` = `i32(字符数)` + **UTF-16LE** 字节；`i32` = 小端 4 字节。
//!
//! 基准（部署件 `OpenMir2.dll` 跑出来的，见 `tests/fixtures/db_request_oracle.txt`，
//! 输入 `queryId=7 / ident=100 / account=loadbot1 / chr=lb1a / addr=127.0.0.1 / session=2`）：
//! `msg` 13B、`packet` 59B、`signId=6750381`、`sendBuffer` 120B、`frame` 126B。

use mir2_protocol::edcode;

use std::ffi::OsStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};

use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

/// `Grobal2.PacketCode`（`0xAA9AAA9A`）。
const PACKET_CODE: u32 = 0xAA9A_AA9A;

/// `ServerDataPacket.FixedHeaderLen`（`ServerDataMessage.cs:22`）。
pub const SERVER_DATA_FIXED_HEADER_LEN: usize = 6;

/// MemoryPack 的"成员数前缀"（非 unmanaged 类型才有）。
fn mp_prefix(members: u8) -> Vec<u8> {
    vec![members]
}

/// `string`：`i32(字符数)` + UTF-16LE。
fn mp_string(s: &str) -> Vec<u8> {
    let n = i32::try_from(s.chars().count()).unwrap_or(i32::MAX);
    let mut out = n.to_le_bytes().to_vec();
    for c in s.chars() {
        let mut buf = [0u16; 2];
        for u in c.encode_utf16(&mut buf) {
            out.extend_from_slice(&u.to_le_bytes());
        }
    }
    out
}

/// `ServerRequestMessage`（`src/OpenMir2/Packets/ServerPackets/ServerRequestMessage.cs:11-28`）：
/// 成员数 5 + Recog(i32) + Ident/Param/Tag/Series(各 u16)。
#[must_use]
pub fn server_request_message(ident: u16) -> Vec<u8> {
    server_request_message_with(ident, 0)
}

/// 带 `Recog` 的版本（应答里 DBSvr 会把 `Recog` 置 1，`PlayerDataService.cs:150` 用 `nRecog == 1` 判定「取角色成功」）。
#[must_use]
pub fn server_request_message_with(ident: u16, recog: i32) -> Vec<u8> {
    let mut out = mp_prefix(5);
    out.extend_from_slice(&recog.to_le_bytes()); // Recog
    out.extend_from_slice(&ident.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // Param
    out.extend_from_slice(&0u16.to_le_bytes()); // Tag
    out.extend_from_slice(&0u16.to_le_bytes()); // Series
    out
}

/// `LoadCharacterData`（`src/OpenMir2/Packets/ServerPackets/PlayerDataInfo.cs:46-52`）：
/// 成员数 4 + 三个 string + SessionID(i32)。
#[must_use]
pub fn load_character_data(
    account: &str,
    chr_name: &str,
    user_addr: &str,
    session_id: i32,
) -> Vec<u8> {
    let mut out = mp_prefix(4);
    out.extend_from_slice(&mp_string(account));
    out.extend_from_slice(&mp_string(chr_name));
    out.extend_from_slice(&mp_string(user_addr));
    out.extend_from_slice(&session_id.to_le_bytes());
    out
}

/// `HUtil32.MakeLong(lo, hi)`：实测 `signId = (hi << 16) | lo`（`ServerRequestData` 那行算出来的 6750381 反推）。
#[must_use]
pub fn make_long(lo: u16, hi: u16) -> i32 {
    i32::from_ne_bytes((u32::from(hi) << 16 | u32::from(lo)).to_ne_bytes())
}

/// 一帧 `ServerRequestData`（`DataQueryServer.cs:62-90` 的逐行复刻），返回**含 6 字节头**的完整线上字节。
#[must_use]
pub fn encode_request(query_id: i32, message: &[u8], packet: &[u8]) -> Vec<u8> {
    let msg_enc = edcode::encode(message);
    let pkt_enc = edcode::encode(packet);
    let sign_id = make_long(
        u16::try_from(query_id ^ 170).unwrap_or(0),
        u16::try_from(msg_enc.len() + pkt_enc.len() + SERVER_DATA_FIXED_HEADER_LEN)
            .unwrap_or(u16::MAX),
    );
    let sign_enc = edcode::encode(&sign_id.to_le_bytes());

    // `ServerRequestData`：成员数 4 + QueryId + Message + Packet + Sign（每个 byte[] = i32 长度 + 字节）
    let mut body = mp_prefix(4);
    body.extend_from_slice(&query_id.to_le_bytes());
    for part in [&msg_enc, &pkt_enc, &sign_enc] {
        body.extend_from_slice(&i32::try_from(part.len()).unwrap_or(i32::MAX).to_le_bytes());
        body.extend_from_slice(part);
    }

    // `ServerDataPacket`：裸布局（无成员数前缀）
    let mut frame = Vec::with_capacity(SERVER_DATA_FIXED_HEADER_LEN + body.len());
    frame.extend_from_slice(&PACKET_CODE.to_le_bytes());
    frame.extend_from_slice(&u16::try_from(body.len()).unwrap_or(u16::MAX).to_le_bytes());
    frame.extend_from_slice(&body);
    frame
}

/// `DB_LOADHUMANRCD` 请求（`PlayerDataService.LoadRcd` `:166-181`）。
#[must_use]
pub fn load_human_rcd_request(
    query_id: i32,
    account: &str,
    chr_name: &str,
    user_addr: &str,
    session_id: i32,
) -> Vec<u8> {
    let msg = server_request_message(mir2_protocol::messages::DB_LOADHUMANRCD);
    let pkt = load_character_data(account, chr_name, user_addr, session_id);
    encode_request(query_id, &msg, &pkt)
}

/// `DB_SAVEHUMANRCD` 请求（`WorldServer.SaveHumanRcd` → `PlayerDataService.SavePlayerRcd`）：
/// 与取档同一个信封，`Packet` = `record::encode_save_character_data(account, chr_name, rec)`。
///
/// `packet` 是**已序列化的 `SaveCharacterData`**（GameSvr 侧用 `record::Writer` 编，DBSvr 侧用
/// `crates/storage::SaveCharacterData` 解；两侧同 MemoryPack 布局）。
#[must_use]
pub fn save_human_rcd_request(query_id: i32, packet: &[u8]) -> Vec<u8> {
    let msg = server_request_message(mir2_protocol::messages::DB_SAVEHUMANRCD);
    encode_request(query_id, &msg, packet)
}

/// DB 链路的"已连接"标志（C# `DataQueryServer.IsConnected`，`:60`）—— sim 侧据此选
/// `QueryCharacterData` 的真/假分支（`CharacterDataProcessor.cs:165`）。
#[derive(Debug, Clone)]
pub struct DbLinkState(Arc<AtomicBool>);

impl DbLinkState {
    #[must_use]
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    fn set(&self, up: bool) {
        self.0.store(up, Ordering::SeqCst);
    }

    /// 是否已连上 DBSvr（对应 `_tcpClient.Online`）。
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// 测试用：把链路标成已连（生产只有 [`run_db_link`] 在 TCP 连上时置位）。
    #[cfg(test)]
    pub(crate) fn mark_connected(&self) {
        self.set(true);
    }

    /// 测试用：把链路标成断开（阶段 4 断链/重连测试）。
    #[cfg(test)]
    pub(crate) fn mark_disconnected(&self) {
        self.set(false);
    }
}

impl Default for DbLinkState {
    fn default() -> Self {
        Self::new()
    }
}

/// 阶段 4（T-346）开关 env 与常量。
pub const MULTICONN_ENV: &str = "MIR2_DB_LINK_CONNS";
/// 重连等待 sim reset ack 的单次有界等待（ms）。
pub const RECONNECT_ACK_WAIT_MS: u64 = 1_000;
/// 连接失败/ack 超时/断线后的重连退避（ms）。
pub const RECONNECT_BACKOFF_MS: u64 = 3_000;

/// 纯函数：`MIR2_DB_LINK_CONNS` 解析（0/1/空/未设=Off；2..=8 on；非空非法=Invalid 记一次 WRN）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultiConnGate {
    Off,
    On(usize),
    Invalid,
}

#[must_use]
pub fn parse_multiconn_gate(raw: Option<&OsStr>) -> MultiConnGate {
    let Some(s) = raw.and_then(OsStr::to_str) else {
        return MultiConnGate::Off;
    };
    if s.is_empty() || s == "0" || s == "1" {
        return MultiConnGate::Off;
    }
    match s.parse::<usize>() {
        Ok(n) if (2..=8).contains(&n) => MultiConnGate::On(n),
        _ => MultiConnGate::Invalid,
    }
}

static MULTICONN_N: OnceLock<usize> = OnceLock::new();
/// 当前进程是否阶段 4 on 及 N（0=off；非法非空打一次 WRN 后 off）。
pub fn multiconn_n() -> usize {
    *MULTICONN_N.get_or_init(|| {
        let raw = std::env::var_os(MULTICONN_ENV);
        match parse_multiconn_gate(raw.as_deref()) {
            MultiConnGate::On(n) => n,
            MultiConnGate::Off => 0,
            MultiConnGate::Invalid => {
                let shown = raw.as_deref().and_then(OsStr::to_str).unwrap_or("");
                crate::glog!(
                    "WRN",
                    "MIR2_DB_LINK_CONNS={shown:?} 非法（须纯数字 2..=8；0/1/空/未设=off）⇒ 按 off（单连接）运行"
                );
                0
            }
        }
    })
}

#[allow(dead_code)]
#[must_use]
pub fn multiconn_enabled() -> bool {
    multiconn_n() >= 2
}

/// 每 link 句柄（阶段 4）：连接位、reset gen、sim ack gen、独立发送端。
#[derive(Debug, Clone)]
pub struct DbLink {
    pub state: DbLinkState,
    pub reset_generation: Arc<AtomicU64>,
    pub reset_ack_generation: Arc<AtomicU64>,
    pub req_tx: mpsc::UnboundedSender<Vec<u8>>,
}

impl DbLink {
    #[must_use]
    pub fn new(req_tx: mpsc::UnboundedSender<Vec<u8>>) -> Self {
        Self {
            state: DbLinkState::new(),
            reset_generation: Arc::new(AtomicU64::new(0)),
            reset_ack_generation: Arc::new(AtomicU64::new(0)),
            req_tx,
        }
    }
    #[cfg(test)]
    pub(crate) fn for_test(req_tx: mpsc::UnboundedSender<Vec<u8>>, connected: bool) -> Self {
        let link = Self::new(req_tx);
        if connected {
            link.state.mark_connected();
        }
        link
    }
}

/// 测试用：构造 DbLink 列表。
#[allow(dead_code)]
#[cfg(test)]
pub(crate) fn test_links(txs: Vec<mpsc::UnboundedSender<Vec<u8>>>, connected: bool) -> Vec<DbLink> {
    txs.into_iter()
        .map(|tx| DbLink::for_test(tx, connected))
        .collect()
}

/// DBSvr → GameSvr 的一帧（与请求**同一个信封**：`ServerDataPacket` + `ServerRequestData`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub query_id: i32,
    /// `ServerRequestData.Message`（**编码态**：`EDCode(ServerRequestMessage)`）。
    pub message: Vec<u8>,
    /// `ServerRequestData.Packet`（**编码态**：`EDCode(LoadPlayerDataPacket)`）。
    pub packet: Vec<u8>,
    /// `ServerRequestData.Sign`（编码态）。
    pub sign: Vec<u8>,
}

/// 收侧分帧（`DataQueryServer.ProcessServerPacket` `:132-186`）：
/// 6B 头 + `ServerRequestData`；`PacketCode` 不对时 oracle 是**偏移 1 字节再试**（`:143-150`），这里照做。
#[derive(Debug, Default)]
pub struct ReplyParser {
    buf: Vec<u8>,
    /// `ServerDataPacket.PacketCode` 不匹配时累计的偏移（oracle 用 `srcOffset`；仅日志用）。
    pub resync_bytes: u64,
}

impl ReplyParser {
    /// 喂入原始字节（等价于 `DataSocketRead` `:104-130` 的累积）。
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// 取下一帧；不足一帧时返回 `None`（剩下留在缓冲里，等价于 oracle 的 `BuffLen`）。
    pub fn next(&mut self) -> Option<Reply> {
        loop {
            if self.buf.len() < SERVER_DATA_FIXED_HEADER_LEN {
                return None;
            }
            let code = u32::from_le_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]);
            if code != PACKET_CODE {
                // `:143-150`：偏移 1 字节继续找
                self.buf.remove(0);
                self.resync_bytes += 1;
                continue;
            }
            let plen = u16::from_le_bytes([self.buf[4], self.buf[5]]);
            let total = SERVER_DATA_FIXED_HEADER_LEN + usize::from(plen);
            if self.buf.len() < total {
                return None; // `:151-155`：不够就等下一批
            }
            let body = self.buf[SERVER_DATA_FIXED_HEADER_LEN..total].to_vec();
            self.buf.drain(..total);
            return parse_request_data(&body);
        }
    }
}

/// 解 `ServerRequestData`（MemoryPack：前缀 4 + QueryId + 3×(i32 长度 + 字节)）。
fn parse_request_data(body: &[u8]) -> Option<Reply> {
    let mut i = 0usize;
    let mut take = |n: usize| -> Option<&[u8]> {
        if i + n > body.len() {
            return None;
        }
        let s = &body[i..i + n];
        i += n;
        Some(s)
    };
    if *take(1)?.first()? != 4 {
        return None; // 成员数前缀（实测 0x04）
    }
    let query_id = i32::from_le_bytes(take(4)?.try_into().ok()?);
    let mut parts: Vec<Vec<u8>> = Vec::with_capacity(3);
    for _ in 0..3 {
        let len = i32::from_le_bytes(take(4)?.try_into().ok()?);
        let len = usize::try_from(len).ok()?;
        parts.push(take(len)?.to_vec());
    }
    let mut it = parts.into_iter();
    Some(Reply {
        query_id,
        message: it.next()?,
        packet: it.next()?,
        sign: it.next()?,
    })
}

/// 签名的判定（`ProcessServerData` `:188-220`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyVerdict {
    /// 接受（`:213` → `PlayerDataService.Enqueue`）
    Accept,
    /// `Message.len + Packet.len + 6 < 12`（`:201` 的 `nLen >= 12` 门外）：
    /// oracle 在这个分支里**什么都不做**（既不累 `LoadDBErrorCount`、也不打日志）⇒ 静默丢。
    TooShort,
    /// `Sign` 为空或 `queryId <= 0`（`:204`）
    EmptySign,
    /// 签名对不上（`:215-218`）
    BadSign,
}

/// **照抄 oracle 的两处怪癖**（别按"更安全"改）：
/// 1. 期望值 `queryId = MakeLong((ushort)(qid ^ 170), (ushort)nLen)`，但比较只用 **低 16 位**
///    （`BitConverter.ToInt16(...)`，`:211`）⇒ `nLen` 那半根本没被校验；
/// 2. 校验失败（`EmptySign`/`BadSign`）只累 `SystemShare.Config.LoadDBErrorCount`、**不记日志**
///    （本实现另加一条 WARN，登记为可观测性差异）；
/// 3. 但 `nLen < 12` 的 `TooShort` 在 `:201` 的 `nLen >= 12` 门**之外**，oracle 连计数都不做。
#[must_use]
pub fn verify_sign(r: &Reply) -> ReplyVerdict {
    let n_len = r.message.len() + r.packet.len() + SERVER_DATA_FIXED_HEADER_LEN;
    if n_len < 12 {
        return ReplyVerdict::TooShort; // `:201`
    }
    let expect = make_long(
        u16::try_from(r.query_id ^ 170).unwrap_or(0),
        u16::try_from(n_len).unwrap_or(u16::MAX),
    );
    if expect <= 0 || r.sign.is_empty() {
        return ReplyVerdict::EmptySign; // `:204`
    }
    let got = edcode::decode(&r.sign);
    if got.len() < 2 {
        return ReplyVerdict::BadSign;
    }
    let want_lo = u16::from_le_bytes([expect.to_le_bytes()[0], expect.to_le_bytes()[1]]);
    let got_lo = u16::from_le_bytes([got[0], got[1]]);
    if want_lo == got_lo {
        ReplyVerdict::Accept
    } else {
        ReplyVerdict::BadSign
    }
}

/// 应答 `Message` 段解出 `(Ident, Recog)`（`GetDataSrvMessage` `:38-44`）。
///
/// `ServerRequestMessage` 的 MemoryPack 布局：前缀 5 + Recog(i32) + Ident/Param/Tag/Series(各 u16)。
#[must_use]
pub fn parse_reply_message(encoded: &[u8]) -> Option<(u16, i32)> {
    let raw = edcode::decode(encoded);
    if raw.first().copied()? != 5 || raw.len() < 13 {
        return None;
    }
    let recog = i32::from_le_bytes([raw[1], raw[2], raw[3], raw[4]]);
    let ident = u16::from_le_bytes([raw[5], raw[6]]);
    Some((ident, recog))
}

/// T-342：被放弃 qid 的 tombstone FIFO 上限（内存上限；有界性由 expected/unknown 门保证）。
pub const ABANDONED_QID_CAP: usize = 4096;

/// T-342：放弃 qid 的原因（仅对账/诊断用；表内 tombstone 与计数不区分 cause）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbandonCause {
    /// QueryQueue give-up（容量档墙钟预算 / faithful `QueryCount>=60`）。
    GiveUp,
    /// faithful `drop_next_on_success` 丢弃的下一条。
    QueueDrop,
    /// 关服有界等待超时后仍留在 `save_outstanding` 的存档请求。
    ShutdownSave,
    /// 阶段 4：单 link 写失败/重连代际重置时清理的旧连接 qid。
    LinkReset,
}

/// T-342：被放弃 qid 的 tombstone 集合（FIFO 淘汰最旧，**不做一次性消费**）。
#[derive(Debug, Default)]
struct AbandonedQids {
    order: std::collections::VecDeque<i32>,
    set: std::collections::HashSet<i32>,
}

impl AbandonedQids {
    fn contains(&self, qid: i32) -> bool {
        self.set.contains(&qid)
    }

    fn insert(&mut self, qid: i32) {
        if !self.set.insert(qid) {
            return;
        }
        self.order.push_back(qid);
        while self.order.len() > ABANDONED_QID_CAP {
            if let Some(old) = self.order.pop_front() {
                self.set.remove(&old);
                crate::telemetry::record_abandoned_qid_evicted();
            }
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.set.len()
    }
}

/// 收侧汇总：分帧 + 签名判定 + 查询表（`PlayerDataService.QueryMap`）。
#[derive(Debug, Default)]
pub struct DbReplies {
    pub parser: ReplyParser,
    /// `queryId -> 应答`（oracle 的 `QueryMap`）
    map: std::collections::HashMap<i32, Reply>,
    /// `SystemShare.Config.LoadDBErrorCount` 的对应物（`EmptySign`/`BadSign` 的次数；`TooShort` **不**计）
    pub load_db_error_count: u64,
    /// T-342：活跃已派发 qid（send 前注册；`take` 命中 / `mark_abandoned` / send 失败 移除）。
    expected: std::collections::HashSet<i32>,
    /// T-342：被放弃 qid 的 tombstone（cap=`ABANDONED_QID_CAP`，满淘汰最旧；非一次性消费）。
    abandoned: AbandonedQids,
}

impl DbReplies {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// T-342：在 `req_tx.send` **之前**登记已派发 qid（应答到达时据此判定是否允许入表）。
    pub fn register_expected(&mut self, qid: i32) {
        self.expected.insert(qid);
    }

    /// T-342：`req_tx.send` 失败回滚（无请求在途，不得留 expected）。
    pub fn unregister_expected(&mut self, qid: i32) {
        self.expected.remove(&qid);
    }

    /// T-342：放弃某个已派发 qid —— 仅当它仍在 `expected` 时移入 tombstone 并扫表（幂等：
    /// 已 taken / 已 abandoned / 从未注册 ⇒ no-op，返回 `None`，不刷 FIFO、不触发淘汰）。
    /// 返回被扫出的应答；调用方仅对 `ident==DBR_LOADHUMANRCD` 的应答计 swept。
    #[must_use]
    pub fn mark_abandoned(&mut self, qid: i32, _cause: AbandonCause) -> Option<Reply> {
        if !self.expected.remove(&qid) {
            return None;
        }
        self.abandoned.insert(qid);
        self.map.remove(&qid)
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn expected_len(&self) -> usize {
        self.expected.len()
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn abandoned_len(&self) -> usize {
        self.abandoned.len()
    }

    /// T-346：接受一帧已分帧应答（验签/计数/expected-abandoned/map 全逻辑）；返回入表 qid。
    /// `feed` 与 N>=2 每 link reader 共用本函数（禁止两套实现漂移）。
    pub fn accept_reply(&mut self, reply: Reply) -> Option<i32> {
        match verify_sign(&reply) {
            ReplyVerdict::Accept => {
                let qid = reply.query_id;
                let is_load = matches!(
                    parse_reply_message(&reply.message),
                    Some((ident, _recog)) if ident == mir2_protocol::messages::DBR_LOADHUMANRCD
                );
                if is_load {
                    if let Some(line) = crate::telemetry::record_loaddb_reply_seen() {
                        crate::glog!("INF", "{}", line);
                    }
                }
                if !self.expected.contains(&qid) {
                    if self.abandoned.contains(qid) {
                        if is_load {
                            crate::telemetry::record_reply_dropped_abandoned_late();
                        } else {
                            crate::telemetry::record_reply_dropped_abandoned_other();
                        }
                    } else if is_load {
                        crate::telemetry::record_reply_dropped_unknown();
                    } else {
                        crate::telemetry::record_reply_dropped_unknown_other();
                    }
                    return None;
                }
                if self.map.contains_key(&qid) {
                    if is_load {
                        let _ = crate::telemetry::record_reply_duplicate_qid();
                        crate::telemetry::record_reply_dup_overwritten();
                    }
                } else if is_load {
                    crate::telemetry::record_reply_stored();
                }
                self.map.insert(qid, reply);
                Some(qid)
            }
            ReplyVerdict::TooShort => None,
            other => {
                self.load_db_error_count += 1;
                let _ = crate::telemetry::record_reply_verify_fail();
                crate::glog!(
                    "WRN",
                    "DB 应答被拒（{other:?}）queryId={} —— 照 oracle 只累 LoadDBErrorCount（本条日志是本实现加的可观测性差异）",
                    reply.query_id
                );
                None
            }
        }
    }

    /// 喂字节并处理所有完整帧；返回"被接受并入表"的 query_id 列表（调用方照 `Enqueue` 记日志）。
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<i32> {
        self.parser.push(bytes);
        let mut accepted = Vec::new();
        while let Some(reply) = self.parser.next() {
            if let Some(qid) = self.accept_reply(reply) {
                accepted.push(qid);
            }
        }
        accepted
    }

    /// 当前滞留的应答条数（排水后仍未被取走 ⇒ `fed 了但没进 attempt`）。
    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// 取走某个 query 的应答（`GetDataSrvMessage` `:32-48`：命中即从表里移除）。
    #[must_use]
    pub fn take(&mut self, query_id: i32) -> Option<Reply> {
        let taken = self.map.remove(&query_id);
        // T-342：仅命中才移除 expected（QueryQueue 轮询 miss 不得移除，否则迟到应答被判 unknown）。
        if taken.is_some() {
            self.expected.remove(&query_id);
        }
        // **应答表移除**（只数取档应答）：与 `REPLY_SEEN` 构成
        // `reply_seen == reply_consumed + 仍在表里的条数`（卡 `openmir2-entry-gap-buckets`）。
        if let Some(r) = &taken {
            if let Some((ident, _)) = parse_reply_message(&r.message) {
                if ident == mir2_protocol::messages::DBR_LOADHUMANRCD {
                    crate::telemetry::record_reply_consumed();
                }
            }
        }
        taken
    }

    /// 用例专用：直接投一条应答进表（不经过签名校验/分帧），用于驱动「关服存档有界等待」的
    /// 应答到达时刻（生产唯一入口是 [`Self::feed`]）。
    #[cfg(test)]
    pub(crate) fn insert_for_test(&mut self, query_id: i32, reply: Reply) {
        self.map.insert(query_id, reply);
    }
}

/// 起 DB 链路（照 `DataQueryServer` 的 `Start` `:35-53`：连不上**只记日志、不退出**；
/// 断线在 `DataSocketDisconnected`（`:92-96`）也只是记错误日志）。
///
/// 本切片只**发**请求；**收**（`LoadPlayerDataPacket` → 取角色 → 进世界）属 S2b-2b 的第二半（已登记）。
pub async fn run_db_link(
    db_addr: String,
    db_port: u16,
    state: DbLinkState,
    mut req_rx: mpsc::UnboundedReceiver<Vec<u8>>,
    replies: Arc<std::sync::Mutex<DbReplies>>,
) {
    let mut connect_count: u64 = 0;
    loop {
        match tokio::net::TcpStream::connect((db_addr.as_str(), db_port)).await {
            Ok(sock) => {
                sock.set_nodelay(true).ok();
                state.set(true);
                connect_count += 1;
                if connect_count > 1 {
                    // 断链重连：上一轮写成功的请求可能随旧连接一起丢（卡 `openmir2-db-link-request-drop`）
                    if let Some(line) = crate::telemetry::record_db_link_reconnect() {
                        crate::glog!("INF", "{}", line);
                    }
                }
                crate::glog!("INF", "数据库服务器[{db_addr}:{db_port}]连接成功...");
                // 收半边：分帧 + 签名判定 + 入查询表（`DataQueryServer.ProcessServerPacket/ProcessServerData`）
                let (mut rd, mut wr) = sock.into_split();
                let replies_for_task = Arc::clone(&replies);
                let drain = tokio::spawn(async move {
                    use tokio::io::AsyncReadExt;
                    let mut buf = [0u8; 4096];
                    // 卡 `openmir2-fetch-read-trace`（判别实验，默认关）：关 ⇒ `trace_on=false`，
                    // 读路径与旧版**逐调用一致**（只有 `rd.read().await`，没有 `try_read`）。
                    let mut trace = crate::telemetry::FetchReadTrace::from_env(connect_count);
                    let trace_on = trace.enabled();
                    loop {
                        let (n, wait_ms) = if trace_on {
                            let attempt_ms = crate::clock::now_ms();
                            match rd.try_read(&mut buf) {
                                // 数据已就绪：本次尝试直接命中（wait≈0）⇒ 若相邻取帧间隔很大，
                                // 说明是**调度**推迟了读，而不是网络慢。
                                Ok(n) => (n, 0),
                                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                    let tick = crate::telemetry::world_tick();
                                    if let Some(line) = trace.on_wait(attempt_ms, tick) {
                                        crate::glog!("DBG", "{}", line);
                                    }
                                    match rd.read(&mut buf).await {
                                        Ok(n) => {
                                            (n, crate::clock::now_ms().saturating_sub(attempt_ms))
                                        }
                                        Err(_) => break,
                                    }
                                }
                                Err(_) => break,
                            }
                        } else {
                            match rd.read(&mut buf).await {
                                Ok(0) | Err(_) => break,
                                Ok(n) => (n, 0),
                            }
                        };
                        if n == 0 {
                            break; // try_read 的 EOF（Ok(0)）
                        }
                        let now = crate::clock::now_ms();
                        // 卡 `openmir2-db-write-stall`：记「最后一次读到字节」的时刻，
                        // 停写时 `db_read_age_ms` 持续变大 ⇒ 读任务没在跑（对端 send 会堵）。
                        crate::telemetry::record_db_read(now);
                        let mut r = replies_for_task.lock().expect("DB 应答表锁被毒化");
                        let qids = r.feed(&buf[..n]);
                        if trace_on {
                            let tick = crate::telemetry::world_tick();
                            if let Some(line) = trace.on_read(now, tick, n, &qids, wait_ms) {
                                crate::glog!("DBG", "{}", line);
                            }
                            if let Some(line) = trace.take_stats() {
                                crate::glog!("DBG", "{}", line);
                            }
                        }
                        for qid in qids {
                            // 照 `PlayerDataService.Enqueue` `:20-24` 的调试日志
                            crate::glog!("DBG", "执行任务Id:{qid}成功");
                        }
                    }
                });
                while let Some(frame) = req_rx.recv().await {
                    let write_err = wr.write_all(&frame).await.is_err();
                    let flush_err = !write_err && wr.flush().await.is_err();
                    if write_err || flush_err {
                        // **入口四段计数 ③**：写 6000 面失败 ⇒ 已排队的请求丢了（连接断开/对端不读）。
                        if let Some(line) = crate::telemetry::record_loaddb_write_error() {
                            crate::glog!("INF", "{}", line);
                        }
                        crate::glog!("ERR", "写数据库服务器失败（连接断开？）");
                        // 断链后已排队的帧不会重放：排队计数归零（否则仪表永久挂住）。
                        crate::telemetry::record_db_pending_reset();
                        break;
                    }
                    // 卡 `openmir2-db-write-stall`：write_all+flush 都成功才算离开「排队未写出」。
                    crate::telemetry::record_db_written();
                }
                state.set(false);
                drain.abort();
                crate::glog!("ERR", "数据库服务器[{db_addr}]断开连接...");
            }
            Err(e) => {
                crate::glog!("ERR", "链接数据库服务器[{db_addr}:{db_port}]失败...（{e}）");
                state.set(false);
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            }
        }
    }
}

/// T-346：有界等待 sim 写入 `reset_ack_generation >= target_gen`（Q4-1 方案 2）。
pub(crate) async fn wait_reset_ack(
    reset_ack_generation: &AtomicU64,
    target_gen: u64,
    wait_ms: u64,
) -> bool {
    if reset_ack_generation.load(Ordering::SeqCst) >= target_gen {
        return true;
    }
    let deadline = Instant::now() + Duration::from_millis(wait_ms);
    loop {
        if reset_ack_generation.load(Ordering::SeqCst) >= target_gen {
            return true;
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        let remain = deadline.saturating_duration_since(now);
        tokio::time::sleep(remain.min(Duration::from_millis(5))).await;
    }
}

/// T-346：排空 req_rx 残留帧并逐帧 discard（不写 DB），返回丢弃帧数。
fn drain_req_rx_discard(req_rx: &mut mpsc::UnboundedReceiver<Vec<u8>>, link: usize) -> u64 {
    let mut n = 0u64;
    while req_rx.try_recv().is_ok() {
        crate::telemetry::record_db_link_discard(link, 1);
        n += 1;
    }
    n
}

/// T-346 阶段 4：单 link writer/reconnect 任务（单 owner 持有 req_rx）。
///
/// 状态机按 R3 §1.2：
/// 写失败 → `record_loaddb_write_error` + `record_db_link_write_fail` → state=false → gen++ →
/// drain 残留逐帧 discard → abort+join 旧 reader/旧 socket → 退避重连；
/// 重连 TCP connect → 首次 drain → 等待 sim `reset_ack_generation >= gen`（有界；超时关 socket/
/// 退避重试，禁止强置 connected）→ 二次 drain → spawn fresh reader（fresh ReplyParser）→
/// state=true → writer 循环。
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub async fn run_db_link_sharded_with(
    db_addr: String,
    db_port: u16,
    link: usize,
    state: DbLinkState,
    reset_generation: Arc<AtomicU64>,
    reset_ack_generation: Arc<AtomicU64>,
    mut req_rx: mpsc::UnboundedReceiver<Vec<u8>>,
    replies: Arc<StdMutex<DbReplies>>,
    ack_wait_ms: u64,
    backoff_ms: u64,
) {
    use tokio::io::AsyncReadExt;
    let mut connect_count: u64 = 0;
    loop {
        match tokio::net::TcpStream::connect((db_addr.as_str(), db_port)).await {
            Ok(stream) => {
                stream.set_nodelay(true).ok();
                // 首次 drain（重连前残留）
                let _ = drain_req_rx_discard(&mut req_rx, link);
                let target_gen = reset_generation.load(Ordering::SeqCst);
                let acked = wait_reset_ack(&reset_ack_generation, target_gen, ack_wait_ms).await;
                if !acked {
                    drop(stream);
                    crate::glog!(
                        "WRN",
                        "数据库服务器[{db_addr}:{db_port}] link={link} 等待 sim reset ack 超时 ⇒ 本轮连接放弃并重试"
                    );
                    if backoff_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                    }
                    continue;
                }
                // 二次 drain（捕获 ack 等待期 race 残留帧）
                let _ = drain_req_rx_discard(&mut req_rx, link);
                let (mut rd, mut wr) = stream.into_split();
                let replies_for_task = Arc::clone(&replies);
                // fresh reader（fresh ReplyParser；旧 reader 已 abort+join）
                let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<()>();
                let drain = tokio::spawn(async move {
                    let mut parser = ReplyParser::default();
                    // 确定性就绪握手（R3 Q4-1 / 7c P3）：parser 构造完成、任务已被调度并即将进入
                    // read 循环后才通知 writer 线程；writer 收到后才会 state.set(true)。
                    let _ = ready_tx.send(());
                    let mut buf = [0u8; 4096];
                    loop {
                        match rd.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let now = crate::clock::now_ms();
                                crate::telemetry::record_db_read_for_link(link, now);
                                let mut accepted = Vec::new();
                                {
                                    let mut r = replies_for_task.lock().expect("DB 应答表锁被毒化");
                                    parser.push(&buf[..n]);
                                    while let Some(reply) = parser.next() {
                                        if let Some(qid) = r.accept_reply(reply) {
                                            accepted.push(qid);
                                        }
                                    }
                                }
                                for qid in accepted {
                                    crate::glog!("DBG", "执行任务Id:{qid}成功 link={link}");
                                }
                            }
                        }
                    }
                });
                // 先 spawn fresh reader 并等待其就绪握手，再置 connected（R3 Q4-1；非 sleep/yield 竞态）。
                if ready_rx.await.is_err() {
                    crate::glog!(
                        "WRN",
                        "fresh reader 就绪握手失败（reader 任务提前退出），关闭本次连接并重试... link={link}"
                    );
                    drain.abort();
                    let _ = drain.await;
                    continue;
                }
                state.set(true);
                crate::telemetry::record_multiconn_link_connected(true);
                connect_count += 1;
                if connect_count > 1 {
                    if let Some(line) = crate::telemetry::record_db_link_reconnect_for_link(link) {
                        crate::glog!("INF", "{line} link={link}");
                    }
                    crate::glog!(
                        "INF",
                        "数据库服务器[{db_addr}:{db_port}]连接成功... link={link}"
                    );
                } else {
                    crate::glog!(
                        "INF",
                        "数据库服务器[{db_addr}:{db_port}]连接成功... link={link}"
                    );
                }
                // writer 循环（单 owner）
                while let Some(frame) = req_rx.recv().await {
                    if wr.write_all(&frame).await.is_err() || wr.flush().await.is_err() {
                        if let Some(line) = crate::telemetry::record_loaddb_write_error() {
                            crate::glog!("INF", "{line} link={link}");
                        }
                        crate::glog!("ERR", "写数据库服务器失败（连接断开？） link={link}");
                        // 失败帧回冲该 link/全局 pending（不计 discard）
                        crate::telemetry::record_db_link_write_fail(link);
                        state.set(false);
                        crate::telemetry::record_multiconn_link_connected(false);
                        let _ = reset_generation.fetch_add(1, Ordering::SeqCst) + 1;
                        // 写失败时排空已排队帧并逐帧 discard（不写 DB）
                        let _ = drain_req_rx_discard(&mut req_rx, link);
                        break;
                    }
                    crate::telemetry::record_db_written_for_link(link, true, false);
                }
                drain.abort();
                let _ = drain.await;
                if state.is_connected() {
                    state.set(false);
                    crate::telemetry::record_multiconn_link_connected(false);
                }
                crate::glog!("ERR", "数据库服务器[{db_addr}]断开连接... link={link}");
                if backoff_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                }
            }
            Err(e) => {
                crate::glog!(
                    "ERR",
                    "链接数据库服务器[{db_addr}:{db_port}]失败...（{e}） link={link}"
                );
                if state.is_connected() {
                    state.set(false);
                    crate::telemetry::record_multiconn_link_connected(false);
                }
                if backoff_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                }
            }
        }
    }
}

/// 生产入口（默认 1000ms ack 等待 / 3000ms 退避）。
#[allow(clippy::too_many_arguments)]
pub async fn run_db_link_sharded(
    db_addr: String,
    db_port: u16,
    link: usize,
    state: DbLinkState,
    reset_generation: Arc<AtomicU64>,
    reset_ack_generation: Arc<AtomicU64>,
    req_rx: mpsc::UnboundedReceiver<Vec<u8>>,
    replies: Arc<StdMutex<DbReplies>>,
) {
    run_db_link_sharded_with(
        db_addr,
        db_port,
        link,
        state,
        reset_generation,
        reset_ack_generation,
        req_rx,
        replies,
        RECONNECT_ACK_WAIT_MS,
        RECONNECT_BACKOFF_MS,
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use mir2_protocol::messages::DB_LOADHUMANRCD;

    /// 造一帧应答（与请求同信封；`bad_sign` 时把签名改成错的低 16 位）。
    fn reply_frame(
        query_id: i32,
        ident: u16,
        recog: i32,
        packet: &[u8],
        bad_sign: bool,
    ) -> Vec<u8> {
        let message = server_request_message_with(ident, recog);
        let msg_enc = edcode::encode(&message);
        let pkt_enc = edcode::encode(packet);
        let n_len = msg_enc.len() + pkt_enc.len() + SERVER_DATA_FIXED_HEADER_LEN;
        let sign_id = make_long(
            u16::try_from(query_id ^ 170).unwrap_or(0) ^ if bad_sign { 1 } else { 0 },
            u16::try_from(n_len).unwrap_or(u16::MAX),
        );
        let sign_enc = edcode::encode(&sign_id.to_le_bytes());
        let mut body = mp_prefix(4);
        body.extend_from_slice(&query_id.to_le_bytes());
        for part in [&msg_enc, &pkt_enc, &sign_enc] {
            body.extend_from_slice(&i32::try_from(part.len()).unwrap().to_le_bytes());
            body.extend_from_slice(part);
        }
        let mut frame = PACKET_CODE.to_le_bytes().to_vec();
        frame.extend_from_slice(&u16::try_from(body.len()).unwrap().to_le_bytes());
        frame.extend_from_slice(&body);
        frame
    }

    /// `take()` 的移除计数**只数取档应答**：取走 1102（存档）不得让 `reply_consumed` 增加。
    #[test]
    fn take_counts_only_load_replies() {
        // 进程级计数器被并行用例共享：会断言「差值」的用例必须串行
        let _g = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use std::sync::atomic::Ordering;
        let before = crate::telemetry::REPLY_CONSUMED.load(Ordering::Relaxed);
        let mut r = DbReplies::new();
        r.register_expected(31);
        r.register_expected(32);
        assert_eq!(
            r.feed(&reply_frame(
                31,
                mir2_protocol::messages::DBR_SAVEHUMANRCD,
                1,
                b"P",
                false
            )),
            vec![31]
        );
        assert!(r.take(31).is_some());
        assert_eq!(
            crate::telemetry::REPLY_CONSUMED.load(Ordering::Relaxed),
            before,
            "存档应答被取走不得计入 reply_consumed"
        );
        assert_eq!(
            r.feed(&reply_frame(
                32,
                mir2_protocol::messages::DBR_LOADHUMANRCD,
                1,
                b"P",
                false
            )),
            vec![32]
        );
        assert!(r.take(32).is_some());
        assert_eq!(
            crate::telemetry::REPLY_CONSUMED.load(Ordering::Relaxed),
            before + 1,
            "取档应答被取走必须 +1"
        );
    }

    /// `reply_stored` 与 `reply_seen` 分开计：两者都**只认取档应答**（1102 不计）。
    #[test]
    fn reply_stored_counts_only_load_replies() {
        // 进程级计数器被并行用例共享：会断言「差值」的用例必须串行
        let _g = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use std::sync::atomic::Ordering;
        let seen0 = crate::telemetry::LOADDB_REPLY_SEEN.load(Ordering::Relaxed);
        let stored0 = crate::telemetry::REPLY_STORED.load(Ordering::Relaxed);
        let mut r = DbReplies::new();
        r.register_expected(41);
        r.register_expected(42);
        let _ = r.feed(&reply_frame(
            41,
            mir2_protocol::messages::DBR_SAVEHUMANRCD,
            1,
            b"P",
            false,
        ));
        assert_eq!(
            crate::telemetry::REPLY_STORED.load(Ordering::Relaxed),
            stored0,
            "存档应答不入 stored"
        );
        let _ = r.feed(&reply_frame(
            42,
            mir2_protocol::messages::DBR_LOADHUMANRCD,
            1,
            b"P",
            false,
        ));
        assert_eq!(
            crate::telemetry::REPLY_STORED.load(Ordering::Relaxed),
            stored0 + 1
        );
        assert_eq!(
            crate::telemetry::LOADDB_REPLY_SEEN.load(Ordering::Relaxed),
            seen0 + 1
        );
    }

    /// 同 qid 重复到达必须计一桶（表按 qid 覆盖 ⇒ 多出的应答会消失）。
    #[test]
    fn duplicate_qid_is_counted() {
        // 进程级计数器被并行用例共享：会断言「差值」的用例必须串行
        let _g = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use std::sync::atomic::Ordering;
        let before = crate::telemetry::REPLY_DUPLICATE_QID.load(Ordering::Relaxed);
        let mut r = DbReplies::new();
        r.register_expected(21);
        assert_eq!(
            r.feed(&reply_frame(
                21,
                mir2_protocol::messages::DBR_LOADHUMANRCD,
                1,
                b"P",
                false
            )),
            vec![21]
        );
        assert_eq!(
            crate::telemetry::REPLY_DUPLICATE_QID.load(Ordering::Relaxed),
            before,
            "首次到达不得计重复"
        );
        assert_eq!(
            r.feed(&reply_frame(
                21,
                mir2_protocol::messages::DBR_LOADHUMANRCD,
                1,
                b"Q",
                false
            )),
            vec![21]
        );
        assert_eq!(
            crate::telemetry::REPLY_DUPLICATE_QID.load(Ordering::Relaxed),
            before + 1,
            "同 qid 第二次到达必须计一桶"
        );
    }

    /// 卡 `openmir2-entry-db-chain-counters` 的行为牙：**只在收到 `DBR_LOADHUMANRCD` 且签名通过时**
    /// 记 `loaddb_reply_seen`——`DBR_SAVEHUMANRCD` 不计，签名不过不计。
    #[test]
    fn reply_seen_counts_only_accepted_load_replies() {
        // 进程级计数器被并行用例共享：会断言「差值」的用例必须串行
        let _g = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use std::sync::atomic::Ordering;
        let before = crate::telemetry::LOADDB_REPLY_SEEN.load(Ordering::Relaxed);
        let mut r = DbReplies::new();
        r.register_expected(11);
        r.register_expected(12);
        r.register_expected(13);
        assert_eq!(
            r.feed(&reply_frame(
                11,
                mir2_protocol::messages::DBR_LOADHUMANRCD,
                1,
                b"P",
                false
            )),
            vec![11]
        );
        let after_load = crate::telemetry::LOADDB_REPLY_SEEN.load(Ordering::Relaxed);
        assert_eq!(after_load, before + 1, "取档应答到达必须 +1");

        // 存档应答（1102）不算
        assert_eq!(
            r.feed(&reply_frame(
                12,
                mir2_protocol::messages::DBR_SAVEHUMANRCD,
                1,
                b"P",
                false
            )),
            vec![12]
        );
        assert_eq!(
            crate::telemetry::LOADDB_REPLY_SEEN.load(Ordering::Relaxed),
            after_load,
            "存档应答不得计入取档应答到达"
        );

        // 签名不过：入表失败 ⇒ 不计
        assert!(r
            .feed(&reply_frame(
                13,
                mir2_protocol::messages::DBR_LOADHUMANRCD,
                1,
                b"P",
                true
            ))
            .is_empty());
        assert_eq!(
            crate::telemetry::LOADDB_REPLY_SEEN.load(Ordering::Relaxed),
            after_load,
            "签名不过的应答不得计入"
        );
    }

    #[test]
    fn reply_round_trip_and_sign_verdicts() {
        let mut r = DbReplies::new();
        r.register_expected(7);
        let good = reply_frame(7, 101, 1, b"PAYLOAD", false);
        let accepted = r.feed(&good);
        assert_eq!(accepted, vec![7], "签名对 ⇒ 入表（Enqueue）");
        let reply = r.take(7).expect("取走");
        assert_eq!(reply.query_id, 7);
        assert_eq!(reply.packet, edcode::encode(b"PAYLOAD"));
        let (ident, recog) = parse_reply_message(&reply.message).unwrap();
        assert_eq!((ident, recog), (101, 1), "应答 Message 解出 Ident/Recog");
        // 取走后再取：None（`:48` 命中即移除）
        assert!(r.take(7).is_none());

        // 签名错 ⇒ 拒 + 错误计数 +1
        let mut r2 = DbReplies::new();
        assert!(r2.feed(&reply_frame(7, 101, 1, b"P", true)).is_empty());
        assert_eq!(r2.load_db_error_count, 1);
        assert!(r2.take(7).is_none());
    }

    /// N3（reviewer-3）：`nLen < 12` 的应答照 `DataQueryServer.cs:199-208` **什么都不做**
    /// （落在 `nLen >= 12` 门之外）⇒ 不累 `LoadDBErrorCount`、不入表。
    #[test]
    fn too_short_reply_is_silently_dropped_without_error_count() {
        // nLen = encoded_len(1) + encoded_len(1) + 6 = 2 + 2 + 6 = 10 < 12
        let msg_enc = edcode::encode(b"M");
        let pkt_enc = edcode::encode(b"P");
        let sign_enc = edcode::encode(b"S");
        let mut body = mp_prefix(4);
        body.extend_from_slice(&7i32.to_le_bytes());
        for part in [&msg_enc, &pkt_enc, &sign_enc] {
            body.extend_from_slice(&i32::try_from(part.len()).unwrap().to_le_bytes());
            body.extend_from_slice(part);
        }
        let mut frame = PACKET_CODE.to_le_bytes().to_vec();
        frame.extend_from_slice(&u16::try_from(body.len()).unwrap().to_le_bytes());
        frame.extend_from_slice(&body);

        let mut r = DbReplies::new();
        assert!(r.feed(&frame).is_empty(), "TooShort 不入表");
        assert_eq!(
            r.load_db_error_count, 0,
            "oracle 在 nLen<12 时什么都不做 ⇒ 不累 LoadDBErrorCount"
        );
        assert!(r.take(7).is_none());
    }

    #[test]
    fn reply_parser_resyncs_on_bad_packet_code() {
        let mut p = ReplyParser::default();
        let mut junk = vec![0x00, 0x11];
        junk.extend_from_slice(&reply_frame(3, 100, 1, b"X", false));
        p.push(&junk);
        let got = p.next().expect("偏移后应能解出帧");
        assert_eq!(got.query_id, 3);
        assert_eq!(p.resync_bytes, 2, "两个坏字节各偏移一次");
    }

    #[test]
    fn reply_parser_waits_for_full_frame() {
        let mut p = ReplyParser::default();
        let frame = reply_frame(9, 100, 1, b"XY", false);
        p.push(&frame[..frame.len() - 3]);
        assert!(p.next().is_none(), "不足一帧 ⇒ 等下一批（BuffLen 语义）");
        p.push(&frame[frame.len() - 3..]);
        assert_eq!(p.next().unwrap().query_id, 9);
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// **oracle 字节基准**（部署件 `OpenMir2.dll` 跑的，见 `tests/fixtures/db_request_oracle.txt`）：
    /// 输入 `queryId=7 / ident=DB_LOADHUMANRCD(100) / account=loadbot1 / chr=lb1a / addr=127.0.0.1 / session=2`。
    const ORACLE_MSG: &str = "05000000006400000000000000";
    const ORACLE_PACKET: &str = "04080000006c006f006100640062006f0074003100040000006c00620031006100090000003100320037002e0030002e0030002e00310002000000";
    const ORACLE_FRAME: &str = "9aaa9aaa7800040700000012000000656468676464447b6464686b6464686b643f4f0000006464686564643c7b646f68686d64447b646e686b6f64546f6461686b64646867646c68686e64596b646d686b656468636461686b6264576b645e686860643e6b6460686b5e64595f6466686b64644b060000003d64476f643f";

    #[test]
    fn server_request_message_matches_oracle_bytes() {
        assert_eq!(
            server_request_message(DB_LOADHUMANRCD),
            hex(ORACLE_MSG),
            "ServerRequestMessage 的 MemoryPack 布局（成员数前缀 5 + Recog/Ident/Param/Tag/Series）"
        );
    }

    #[test]
    fn load_character_data_matches_oracle_bytes() {
        assert_eq!(
            load_character_data("loadbot1", "lb1a", "127.0.0.1", 2),
            hex(ORACLE_PACKET),
            "LoadCharacterData 的 MemoryPack 布局（成员数前缀 4 + 3×string + i32）"
        );
    }

    #[test]
    fn whole_request_frame_matches_oracle_bytes() {
        let got = load_human_rcd_request(7, "loadbot1", "lb1a", "127.0.0.1", 2);
        assert_eq!(
            got.len(),
            126,
            "帧长必须等于 oracle 的 126（6 头 + 120 体）"
        );
        assert_eq!(
            got,
            hex(ORACLE_FRAME),
            "整帧必须逐字节等于 oracle 的合成结果"
        );
    }

    #[test]
    fn make_long_is_hi_shifted_lo() {
        assert_eq!(
            make_long(173, 103),
            6_750_381,
            "queryId=7 时 oracle 的 signId"
        );
    }

    /// 存档请求：与取档同信封，`Message` 的 `Ident = DB_SAVEHUMANRCD(101)`、`Packet` = 传入的
    /// `SaveCharacterData` 编码。用**收侧解析器**解回（不按公式重推）。
    #[test]
    fn save_request_carries_db_savehumanrcd_and_packet() {
        let req = save_human_rcd_request(9, b"SAVEBODY");
        let mut p = ReplyParser::default();
        p.push(&req);
        let r = p.next().expect("存档请求帧应可被同信封解析器解出");
        assert_eq!(r.query_id, 9);
        assert_eq!(
            parse_reply_message(&r.message),
            Some((mir2_protocol::messages::DB_SAVEHUMANRCD, 0)),
            "Message.Ident 必须是 DB_SAVEHUMANRCD(101)"
        );
        assert_eq!(
            r.packet,
            edcode::encode(b"SAVEBODY"),
            "Packet 原样携带 SaveCharacterData 编码"
        );
        assert!(p.next().is_none());
    }

    // ---- T-342 late-reply teeth (LR-1/2/4/5/7/8/10/12/15/17；计数器差值均持 TEST_LOCK) ----

    fn t342_load(qid: i32) -> Vec<u8> {
        reply_frame(
            qid,
            mir2_protocol::messages::DBR_LOADHUMANRCD,
            1,
            b"L",
            false,
        )
    }

    fn t342_save(qid: i32) -> Vec<u8> {
        reply_frame(
            qid,
            mir2_protocol::messages::DBR_SAVEHUMANRCD,
            1,
            b"S",
            false,
        )
    }

    /// 模拟宿主落账：mark_abandoned 扫出的应答若为 LOAD 才计 swept（与 apply_queue_abandons 同口径）。
    fn t342_mark_and_count(r: &mut DbReplies, qid: i32, cause: AbandonCause) -> Option<Reply> {
        let swept = r.mark_abandoned(qid, cause);
        if let Some(reply) = &swept {
            if let Some((ident, _)) = parse_reply_message(&reply.message) {
                if ident == mir2_protocol::messages::DBR_LOADHUMANRCD {
                    crate::telemetry::record_reply_dropped_abandoned_swept();
                }
            }
        }
        swept
    }

    /// LR-1（give-up 后 feed）：迟到 LOAD 应答不入表、late+1、stored 0、tombstone 保留。
    #[test]
    fn t342_lr1_late_load_reply_after_give_up_is_dropped() {
        let _g = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use std::sync::atomic::Ordering::Relaxed;
        let stored0 = crate::telemetry::REPLY_STORED.load(Relaxed);
        let late0 = crate::telemetry::REPLY_DROPPED_ABANDONED_LATE.load(Relaxed);
        let mut r = DbReplies::new();
        r.register_expected(1);
        assert!(r.mark_abandoned(1, AbandonCause::GiveUp).is_none());
        assert_eq!(r.expected_len(), 0);
        assert_eq!(r.abandoned_len(), 1);
        assert!(r.feed(&t342_load(1)).is_empty(), "迟到应答不得入表");
        assert_eq!(r.len(), 0, "map 0");
        assert_eq!(
            crate::telemetry::REPLY_DROPPED_ABANDONED_LATE.load(Relaxed),
            late0 + 1,
            "late+1"
        );
        assert_eq!(
            crate::telemetry::REPLY_STORED.load(Relaxed),
            stored0,
            "stored 不得增"
        );
        assert_eq!(r.abandoned_len(), 1, "tombstone 保留（非一次性）");
    }

    /// LR-2（feed 先入表 → give-up 扫表）：map 0、swept+1、stored 守恒成立。
    #[test]
    fn t342_lr2_feed_before_give_up_is_swept() {
        let _g = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use std::sync::atomic::Ordering::Relaxed;
        let stored0 = crate::telemetry::REPLY_STORED.load(Relaxed);
        let consumed0 = crate::telemetry::REPLY_CONSUMED.load(Relaxed);
        let swept0 = crate::telemetry::REPLY_DROPPED_ABANDONED_SWEPT.load(Relaxed);
        let active0 = crate::telemetry::reply_in_flight();
        let mut r = DbReplies::new();
        r.register_expected(2);
        assert_eq!(r.feed(&t342_load(2)), vec![2]);
        assert_eq!(r.len(), 1);
        assert_eq!(crate::telemetry::REPLY_STORED.load(Relaxed), stored0 + 1);
        let swept = t342_mark_and_count(&mut r, 2, AbandonCause::GiveUp).expect("扫出已到应答");
        let (ident, _) = parse_reply_message(&swept.message).unwrap();
        assert_eq!(ident, mir2_protocol::messages::DBR_LOADHUMANRCD);
        assert_eq!(r.len(), 0, "map 0");
        assert_eq!(r.expected_len(), 0);
        assert_eq!(r.abandoned_len(), 1);
        assert_eq!(
            crate::telemetry::REPLY_DROPPED_ABANDONED_SWEPT.load(Relaxed),
            swept0 + 1,
            "swept+1"
        );
        // 守恒：stored1 = consumed0 + swept1 + active0（stored +1 与 swept +1 抵消）
        assert_eq!(
            stored0 + 1,
            consumed0 + (swept0 + 1) + u64::try_from(active0).unwrap_or(0),
            "stored == consumed + swept + active"
        );
    }

    /// LR-4（正常零回归）：活跃应答入表、take 消费、expected 命中移除。
    #[test]
    fn t342_lr4_active_reply_round_trip_zero_regression() {
        let _g = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use std::sync::atomic::Ordering::Relaxed;
        let stored0 = crate::telemetry::REPLY_STORED.load(Relaxed);
        let consumed0 = crate::telemetry::REPLY_CONSUMED.load(Relaxed);
        let mut r = DbReplies::new();
        r.register_expected(3);
        assert_eq!(r.feed(&t342_load(3)), vec![3]);
        assert_eq!(r.len(), 1);
        assert_eq!(crate::telemetry::REPLY_STORED.load(Relaxed), stored0 + 1);
        let reply = r.take(3).expect("活跃应答必须可取走");
        assert_eq!(reply.query_id, 3);
        assert_eq!(r.len(), 0);
        assert_eq!(r.expected_len(), 0, "take 命中移除 expected");
        assert_eq!(
            crate::telemetry::REPLY_CONSUMED.load(Relaxed),
            consumed0 + 1
        );
    }

    /// LR-5（evicted 路径）：tombstone 满 CAP 后最旧 qid 被淘汰 ⇒ 其迟到应答走 unknown 丢弃。
    #[test]
    fn t342_lr5_evicted_tombstone_falls_to_unknown() {
        let _g = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use std::sync::atomic::Ordering::Relaxed;
        let ev0 = crate::telemetry::ABANDONED_QID_EVICTED.load(Relaxed);
        let unknown0 = crate::telemetry::REPLY_DROPPED_UNKNOWN.load(Relaxed);
        let late0 = crate::telemetry::REPLY_DROPPED_ABANDONED_LATE.load(Relaxed);
        let stored0 = crate::telemetry::REPLY_STORED.load(Relaxed);
        let mut r = DbReplies::new();
        for q in 0..ABANDONED_QID_CAP as i32 {
            r.register_expected(q);
            assert!(r.mark_abandoned(q, AbandonCause::GiveUp).is_none());
        }
        assert_eq!(r.abandoned_len(), ABANDONED_QID_CAP);
        assert_eq!(crate::telemetry::ABANDONED_QID_EVICTED.load(Relaxed), ev0);
        r.register_expected(999_999);
        let _ = r.mark_abandoned(999_999, AbandonCause::GiveUp);
        assert_eq!(
            crate::telemetry::ABANDONED_QID_EVICTED.load(Relaxed),
            ev0 + 1,
            "满 CAP ⇒ 淘汰最旧并计数"
        );
        assert_eq!(r.abandoned_len(), ABANDONED_QID_CAP);
        assert!(
            r.feed(&t342_load(0)).is_empty(),
            "被淘汰的最旧 qid 不得入表"
        );
        assert_eq!(
            crate::telemetry::REPLY_DROPPED_UNKNOWN.load(Relaxed),
            unknown0 + 1,
            "evicted ⇒ unknown+1"
        );
        assert_eq!(r.len(), 0);
        assert_eq!(crate::telemetry::REPLY_STORED.load(Relaxed), stored0);
        assert!(r.feed(&t342_load(999_999)).is_empty());
        assert_eq!(
            crate::telemetry::REPLY_DROPPED_ABANDONED_LATE.load(Relaxed),
            late0 + 1,
            "未淘汰的 tombstone 仍按 abandoned late"
        );
    }

    /// LR-7（表长有界）：混合 100 qid 后 map 只含活跃 expected 条目，迟到/重复不撑表。
    #[test]
    fn t342_lr7_table_bounded_by_expected() {
        let _g = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut r = DbReplies::new();
        for q in 0..100i32 {
            r.register_expected(1000 + q);
            assert_eq!(r.feed(&t342_load(1000 + q)), vec![1000 + q]);
        }
        assert_eq!(r.len(), 100);
        for q in 0..50i32 {
            t342_mark_and_count(&mut r, 1000 + q, AbandonCause::GiveUp);
        }
        assert_eq!(r.len(), 50);
        assert_eq!(r.expected_len(), 50);
        assert_eq!(r.abandoned_len(), 50);
        for q in 0..25i32 {
            assert!(r.feed(&t342_load(1000 + q)).is_empty(), "迟到不得入表");
        }
        for q in 50..75i32 {
            assert_eq!(
                r.feed(&t342_load(1000 + q)),
                vec![1000 + q],
                "活跃重复到达覆盖（不增表）"
            );
        }
        assert_eq!(r.len(), 50, "map 只含活跃 expected 条目");
        assert!(r.len() <= r.expected_len(), "map.len <= 活跃在途");
    }

    /// LR-8（重复迟到应答）：同一 abandoned qid 两次 feed 都 dropped（late 累计 2），tombstone 仍在。
    #[test]
    fn t342_lr8_repeated_late_reply_stays_dropped() {
        let _g = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use std::sync::atomic::Ordering::Relaxed;
        let late0 = crate::telemetry::REPLY_DROPPED_ABANDONED_LATE.load(Relaxed);
        let stored0 = crate::telemetry::REPLY_STORED.load(Relaxed);
        let mut r = DbReplies::new();
        r.register_expected(8);
        let _ = r.mark_abandoned(8, AbandonCause::GiveUp);
        assert!(r.feed(&t342_load(8)).is_empty());
        assert!(r.feed(&t342_load(8)).is_empty(), "第二次迟到仍须丢弃");
        assert_eq!(
            crate::telemetry::REPLY_DROPPED_ABANDONED_LATE.load(Relaxed),
            late0 + 2
        );
        assert_eq!(r.len(), 0);
        assert_eq!(r.abandoned_len(), 1, "命中后 tombstone 不移除");
        assert_eq!(crate::telemetry::REPLY_STORED.load(Relaxed), stored0);
    }

    /// LR-10（重复 qid stored 守恒）：同 qid feed 两次 → stored 只 +1、duplicate/overwritten 各 +1。
    #[test]
    fn t342_lr10_duplicate_qid_stored_conservation() {
        let _g = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use std::sync::atomic::Ordering::Relaxed;
        let stored0 = crate::telemetry::REPLY_STORED.load(Relaxed);
        let consumed0 = crate::telemetry::REPLY_CONSUMED.load(Relaxed);
        let dup0 = crate::telemetry::REPLY_DUPLICATE_QID.load(Relaxed);
        let dupov0 = crate::telemetry::REPLY_DUP_OVERWRITTEN.load(Relaxed);
        let swept0 = crate::telemetry::REPLY_DROPPED_ABANDONED_SWEPT.load(Relaxed);
        let active0 = crate::telemetry::reply_in_flight();
        let mut r = DbReplies::new();
        r.register_expected(10);
        assert_eq!(r.feed(&t342_load(10)), vec![10]);
        assert_eq!(r.feed(&t342_load(10)), vec![10], "重复仍覆盖入表");
        assert_eq!(
            crate::telemetry::REPLY_STORED.load(Relaxed),
            stored0 + 1,
            "只 vacant 插入才 +stored"
        );
        assert_eq!(
            crate::telemetry::REPLY_DUPLICATE_QID.load(Relaxed),
            dup0 + 1
        );
        assert_eq!(
            crate::telemetry::REPLY_DUP_OVERWRITTEN.load(Relaxed),
            dupov0 + 1
        );
        assert!(r.take(10).is_some());
        assert_eq!(
            crate::telemetry::REPLY_CONSUMED.load(Relaxed),
            consumed0 + 1
        );
        // 守恒 + 到达面：stored1 == consumed1 + swept0 + active；seen1 == stored1 + dup1 + late0 + unknown0
        assert_eq!(
            stored0 + 1,
            (consumed0 + 1) + swept0 + u64::try_from(active0).unwrap_or(0),
            "stored == consumed + swept + active"
        );
        assert_eq!(
            crate::telemetry::reply_in_flight(),
            active0,
            "活跃量回到初值"
        );
    }

    /// LR-12（expected 必需 + 非 LOAD 分列）：从未派发 qid 丢弃；save 应答 expected 命中可入表/取走。
    #[test]
    fn t342_lr12_unknown_qid_is_dropped() {
        let _g = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use std::sync::atomic::Ordering::Relaxed;
        let unknown0 = crate::telemetry::REPLY_DROPPED_UNKNOWN.load(Relaxed);
        let unknown_other0 = crate::telemetry::REPLY_DROPPED_UNKNOWN_OTHER.load(Relaxed);
        let stored0 = crate::telemetry::REPLY_STORED.load(Relaxed);
        let consumed0 = crate::telemetry::REPLY_CONSUMED.load(Relaxed);
        let mut r = DbReplies::new();
        assert!(r.feed(&t342_load(77)).is_empty(), "未注册 qid 不得入表");
        assert_eq!(
            crate::telemetry::REPLY_DROPPED_UNKNOWN.load(Relaxed),
            unknown0 + 1
        );
        assert_eq!(r.len(), 0);
        assert_eq!(crate::telemetry::REPLY_STORED.load(Relaxed), stored0);
        assert!(
            r.feed(&t342_save(78)).is_empty(),
            "未注册 save 应答同样丢弃"
        );
        assert_eq!(
            crate::telemetry::REPLY_DROPPED_UNKNOWN_OTHER.load(Relaxed),
            unknown_other0 + 1
        );
        // save expected 命中：入表、取走；不计 LOAD 的 stored/consumed。
        r.register_expected(79);
        assert_eq!(r.feed(&t342_save(79)), vec![79]);
        assert_eq!(crate::telemetry::REPLY_STORED.load(Relaxed), stored0);
        assert!(r.take(79).is_some());
        assert_eq!(crate::telemetry::REPLY_CONSUMED.load(Relaxed), consumed0);
        assert_eq!(r.expected_len(), 0);
    }

    /// LR-15（take miss 不清 expected）：未到应答前连续 take miss 3 次仍保留 expected。
    #[test]
    fn t342_lr15_take_miss_keeps_expected() {
        let _g = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut r = DbReplies::new();
        r.register_expected(15);
        for _ in 0..3 {
            assert!(r.take(15).is_none(), "应答未到 ⇒ miss");
        }
        assert_eq!(r.expected_len(), 1, "miss 不得移除 expected");
        assert_eq!(r.feed(&t342_load(15)), vec![15], "应答到达必须仍可入表");
        assert!(r.take(15).is_some());
        assert_eq!(r.expected_len(), 0, "命中后才移除 expected");
    }

    /// LR-17（幂等 mark）：重复 mark / 已 take / 未注册均 no-op；不刷新 FIFO（淘汰仍按原序）。
    #[test]
    fn t342_lr17_mark_abandoned_is_idempotent_not_fifo_refreshed() {
        let _g = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use std::sync::atomic::Ordering::Relaxed;
        let ev0 = crate::telemetry::ABANDONED_QID_EVICTED.load(Relaxed);
        let late0 = crate::telemetry::REPLY_DROPPED_ABANDONED_LATE.load(Relaxed);
        let unknown0 = crate::telemetry::REPLY_DROPPED_UNKNOWN.load(Relaxed);
        let mut r = DbReplies::new();
        r.register_expected(17);
        assert!(r.mark_abandoned(17, AbandonCause::GiveUp).is_none());
        assert_eq!(r.abandoned_len(), 1);
        assert!(
            r.mark_abandoned(17, AbandonCause::GiveUp).is_none(),
            "重复 mark no-op"
        );
        assert_eq!(r.abandoned_len(), 1);
        assert_eq!(crate::telemetry::ABANDONED_QID_EVICTED.load(Relaxed), ev0);
        // 已 take qid：mark no-op、不插 tombstone；之后迟到走 unknown。
        r.register_expected(18);
        assert_eq!(r.feed(&t342_load(18)), vec![18]);
        assert!(r.take(18).is_some());
        assert!(r.mark_abandoned(18, AbandonCause::GiveUp).is_none());
        assert_eq!(r.abandoned_len(), 1, "已 take qid 不得变 tombstone");
        assert!(r.feed(&t342_load(18)).is_empty());
        assert_eq!(
            crate::telemetry::REPLY_DROPPED_UNKNOWN.load(Relaxed),
            unknown0 + 1
        );
        // 从未注册 qid：no-op。
        assert!(r.mark_abandoned(19, AbandonCause::GiveUp).is_none());
        assert_eq!(r.abandoned_len(), 1);
        // FIFO 不因重复 mark 刷新：填满 CAP（17 是最旧），重复 mark 17 后新增 qid 仍淘汰 17 而非 100。
        for q in 100..100 + (ABANDONED_QID_CAP as i32 - 1) {
            r.register_expected(q);
            let _ = r.mark_abandoned(q, AbandonCause::GiveUp);
        }
        assert_eq!(r.abandoned_len(), ABANDONED_QID_CAP);
        assert_eq!(crate::telemetry::ABANDONED_QID_EVICTED.load(Relaxed), ev0);
        assert!(r.mark_abandoned(17, AbandonCause::GiveUp).is_none());
        r.register_expected(777_777);
        let _ = r.mark_abandoned(777_777, AbandonCause::GiveUp);
        assert_eq!(
            crate::telemetry::ABANDONED_QID_EVICTED.load(Relaxed),
            ev0 + 1
        );
        assert!(r.feed(&t342_load(17)).is_empty());
        assert_eq!(
            crate::telemetry::REPLY_DROPPED_UNKNOWN.load(Relaxed),
            unknown0 + 2,
            "17 是最旧 ⇒ 被淘汰 ⇒ unknown"
        );
        assert!(r.feed(&t342_load(100)).is_empty());
        assert_eq!(
            crate::telemetry::REPLY_DROPPED_ABANDONED_LATE.load(Relaxed),
            late0 + 1,
            "100 仍在 tombstone ⇒ late"
        );
    }
    /// T-346：`MIR2_DB_LINK_CONNS` fail-closed 解析（0/1/空/未设=off；2..=8 on；非法=Invalid）。
    #[test]
    fn multiconn_gate_parse_fail_closed() {
        assert_eq!(parse_multiconn_gate(None), MultiConnGate::Off);
        for v in ["", "0", "1"] {
            assert_eq!(
                parse_multiconn_gate(Some(OsStr::new(v))),
                MultiConnGate::Off,
                "{v:?}"
            );
        }
        for n in 2..=8usize {
            assert_eq!(
                parse_multiconn_gate(Some(OsStr::new(&n.to_string()))),
                MultiConnGate::On(n)
            );
        }
        for bad in ["9", "abc", "-1", " 2 ", "2x", "true"] {
            assert_eq!(
                parse_multiconn_gate(Some(OsStr::new(bad))),
                MultiConnGate::Invalid,
                "{bad:?}"
            );
        }
    }

    /// T-346：`accept_reply` 与 `feed` 共用同一判定；LinkReset cause 存在且 tombstone 幂等。
    #[test]
    fn accept_reply_matches_feed_and_link_reset_tombstone() {
        let mut reply = Reply {
            query_id: 21,
            message: server_request_message_with(mir2_protocol::messages::DBR_LOADHUMANRCD, 1),
            packet: vec![1, 2, 3],
            sign: Vec::new(),
        };
        let frame = reply_frame_from_reply(&reply);
        reply.sign = frame_sign_for(&reply);
        let mut a = DbReplies::new();
        a.register_expected(21);
        assert_eq!(a.feed(&frame), vec![21]);
        assert!(a.take(21).is_some());
        let mut b = DbReplies::new();
        b.register_expected(21);
        assert_eq!(b.accept_reply(reply), Some(21));
        assert!(b.take(21).is_some());
        assert!(b.mark_abandoned(21, AbandonCause::LinkReset).is_none());
        b.register_expected(22);
        assert!(b.mark_abandoned(22, AbandonCause::LinkReset).is_none());
        assert!(b.mark_abandoned(22, AbandonCause::LinkReset).is_none());
    }

    fn frame_sign_for(reply: &Reply) -> Vec<u8> {
        let n_len = reply.message.len() + reply.packet.len() + SERVER_DATA_FIXED_HEADER_LEN;
        let expect = make_long(
            u16::try_from(reply.query_id ^ 170).unwrap_or(0),
            u16::try_from(n_len).unwrap_or(u16::MAX),
        );
        edcode::encode(&expect.to_le_bytes())
    }

    fn reply_frame_from_reply(reply: &Reply) -> Vec<u8> {
        let sign = frame_sign_for(reply);
        let mut body = mp_prefix(4);
        body.extend_from_slice(&reply.query_id.to_le_bytes());
        for part in [&reply.message, &reply.packet, &sign] {
            body.extend_from_slice(&i32::try_from(part.len()).unwrap_or(i32::MAX).to_le_bytes());
            body.extend_from_slice(part);
        }
        let mut frame = Vec::new();
        frame.extend_from_slice(&PACKET_CODE.to_le_bytes());
        frame.extend_from_slice(&u16::try_from(body.len()).unwrap_or(u16::MAX).to_le_bytes());
        frame.extend_from_slice(&body);
        frame
    }

    /// T-346 Q4-1：sim ack 屏障（无 ack 有界超时 false；ack 到达 true）。
    #[tokio::test]
    async fn t346_wait_reset_ack_barrier_and_timeout() {
        let ack = AtomicU64::new(0);
        assert!(
            !wait_reset_ack(&ack, 1, 15).await,
            "未 ack 必须有界超时 false"
        );
        ack.store(1, Ordering::SeqCst);
        assert!(wait_reset_ack(&ack, 1, 100).await, "ack>=gen 立即通过");
        assert!(wait_reset_ack(&ack, 0, 0).await);
        assert!(!wait_reset_ack(&ack, 2, 5).await);
    }

    /// T-346 Q4-1：drain_req_rx_discard 丢弃残留帧并回冲 per-link pending（不写 DB）。
    #[test]
    fn t346_drain_req_rx_discard_clears_link_pending() {
        let _g = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let before = crate::telemetry::multiconn_link_pending(3);
        crate::telemetry::record_db_enqueued_for_link(3, true, 1);
        crate::telemetry::record_db_enqueued_for_link(3, true, 2);
        assert_eq!(crate::telemetry::multiconn_link_pending(3), before + 2);
        tx.send(vec![1]).unwrap();
        tx.send(vec![2]).unwrap();
        assert_eq!(drain_req_rx_discard(&mut rx, 3), 2);
        assert_eq!(crate::telemetry::multiconn_link_pending(3), before);
        assert!(rx.try_recv().is_err());
    }

    /// T-346 4-R6/R7：每 link 独立 parser 半帧交错不串帧；共享 DbReplies map 按 qid 消费。
    #[test]
    fn t346_per_link_parsers_interleaved_and_shared_replies_map() {
        let mk = |qid: i32| -> Vec<u8> {
            let reply = Reply {
                query_id: qid,
                message: server_request_message_with(mir2_protocol::messages::DBR_LOADHUMANRCD, 1),
                packet: vec![qid as u8],
                sign: Vec::new(),
            };
            let n_len = reply.message.len() + reply.packet.len() + SERVER_DATA_FIXED_HEADER_LEN;
            let expect = make_long(
                u16::try_from(qid ^ 170).unwrap_or(0),
                u16::try_from(n_len).unwrap_or(u16::MAX),
            );
            let sign = edcode::encode(&expect.to_le_bytes());
            let mut body = mp_prefix(4);
            body.extend_from_slice(&qid.to_le_bytes());
            for part in [&reply.message, &reply.packet, &sign] {
                body.extend_from_slice(
                    &i32::try_from(part.len()).unwrap_or(i32::MAX).to_le_bytes(),
                );
                body.extend_from_slice(part);
            }
            let mut frame = Vec::new();
            frame.extend_from_slice(&PACKET_CODE.to_le_bytes());
            frame.extend_from_slice(&u16::try_from(body.len()).unwrap_or(u16::MAX).to_le_bytes());
            frame.extend_from_slice(&body);
            frame
        };
        let fa = mk(101);
        let fb = mk(202);
        let mut pa = ReplyParser::default();
        let mut pb = ReplyParser::default();
        let mut replies = DbReplies::new();
        replies.register_expected(101);
        replies.register_expected(202);
        // 两条流各喂半帧，交错推进
        let (a1, a2) = fa.split_at(fa.len() / 2);
        let (b1, b2) = fb.split_at(fb.len() / 2);
        pa.push(a1);
        pb.push(b1);
        assert!(pa.next().is_none());
        assert!(pb.next().is_none());
        pa.push(a2);
        pb.push(b2);
        let ra = pa.next().expect("link A complete");
        let rb = pb.next().expect("link B complete");
        assert_eq!(ra.query_id, 101);
        assert_eq!(rb.query_id, 202);
        assert_eq!(replies.accept_reply(ra), Some(101));
        assert_eq!(replies.accept_reply(rb), Some(202));
        assert_eq!(replies.take(101).unwrap().packet, vec![101u8]);
        assert_eq!(replies.take(202).unwrap().packet, vec![202u8]);
    }

    /// T-346 Q4-1/R2-N1 端到端状态机：写失败 gen++；重连先等 sim ack（不置 connected/不写帧）；
    /// ack 后二次 drain 丢弃残留、先 fresh reader 再 connected；新代帧可写、旧残留不写出。
    #[allow(deprecated)]
    #[tokio::test]
    async fn t346_sharded_reconnect_waits_sim_ack_and_discards_residual() {
        use tokio::io::AsyncReadExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let state = DbLinkState::new();
        let gen = Arc::new(AtomicU64::new(0));
        let ack = Arc::new(AtomicU64::new(0));
        let replies = Arc::new(StdMutex::new(DbReplies::new()));
        replies.lock().unwrap().register_expected(55);
        let handle = tokio::spawn(run_db_link_sharded_with(
            "127.0.0.1".to_string(),
            addr.port(),
            0,
            state.clone(),
            gen.clone(),
            ack.clone(),
            rx,
            replies.clone(),
            500,
            10,
        ));
        // 首次连接
        let (mut s1, _) = tokio::time::timeout(Duration::from_secs(2), listener.accept())
            .await
            .expect("accept1 timeout")
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !state.is_connected() {
            assert!(Instant::now() < deadline, "initial connect timeout");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tx.send(vec![1u8; 4]).unwrap();
        let mut buf = [0u8; 4];
        tokio::time::timeout(Duration::from_secs(2), s1.read_exact(&mut buf))
            .await
            .expect("read1 timeout")
            .unwrap();
        assert_eq!(buf, [1u8; 4]);
        // RST 使下一次写失败
        let _ = s1.set_linger(Some(Duration::ZERO));
        drop(s1);
        tokio::time::sleep(Duration::from_millis(20)).await;
        tx.send(vec![2u8; 4]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while state.is_connected() || gen.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < deadline, "write failure/gen not observed");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(gen.load(Ordering::SeqCst), 1);
        // 重连 TCP connect 成功，但 sim 未 ack ⇒ 不得 connected、不得写帧
        let (mut s2, _) = tokio::time::timeout(Duration::from_secs(2), listener.accept())
            .await
            .expect("accept2 timeout")
            .unwrap();
        // 先让 writer 越过 TCP connect 后的首次 drain 并阻塞在 ack 等待上（状态仍为未连接），
        // 再注入 race 残留帧：它只能被 ack 之后的二次 drain 丢弃，不得写出。
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(!state.is_connected(), "ack 前禁止 connected");
        tx.send(vec![9u8; 4]).unwrap();
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(!state.is_connected(), "ack 前禁止 connected（残留注入后）");
        let early = tokio::time::timeout(Duration::from_millis(40), s2.read(&mut buf)).await;
        assert!(early.is_err(), "ack 前不得写出任何帧（含残留）");
        // sim ack（模拟 poll_link_resets 完成后写 ack）
        ack.store(1, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !state.is_connected() {
            assert!(Instant::now() < deadline, "reconnect after ack timeout");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // 新代帧写出，且旧残留 [2;4] 不写
        tx.send(vec![3u8; 4]).unwrap();
        tokio::time::timeout(Duration::from_secs(2), s2.read_exact(&mut buf))
            .await
            .expect("read new gen timeout")
            .unwrap();
        assert_eq!(buf, [3u8; 4]);
        // fresh reader 收到应答并进共享 replies map
        let message = edcode::encode(&server_request_message_with(
            mir2_protocol::messages::DBR_LOADHUMANRCD,
            1,
        ));
        let packet = edcode::encode(&[9u8]);
        let reply = Reply {
            query_id: 55,
            message,
            packet,
            sign: Vec::new(),
        };
        let frame = reply_frame_from_reply(&reply);
        use tokio::io::AsyncWriteExt;
        s2.write_all(&frame).await.unwrap();
        s2.flush().await.ok();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if replies.lock().unwrap().take(55).is_some() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "fresh reader did not accept reply"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        handle.abort();
        let _ = handle.await;
    }
}
