//! DBSrv **6000 `DataService` 面**：GameSvr ↔ DBSrv 的取档/存档链路
//! （C# `src/DBSrv/Services/Impl/DataService.cs`）。
//!
//! 线上形态：6B `ServerDataPacket`（`PacketCode` + `PacketLen`）+ MemoryPack `ServerRequestData`；
//! 体内 `Message`/`Packet`/`Sign` 都是 **EDCode 编码后的字节**，各自再 MemoryPack。
//! 帧格式与记录类型的字节级口径由 `crates/storage::playerdata` 的 C# oracle 向量钉住。
//!
//! 逐条对齐 C#（含既有怪行为）：
//! - 校验码 `HUtil32.MakeLong((ushort)(queryId ^ 170), (ushort)packetLen)`；
//!   `packetLen = Message.Length + Packet.Length + 6`（`Message` 是**编码后**长度）；
//! - `checkCode <= 0` 或 `Sign` 为空时**跳过签名比对直接处理**；签名不匹配则**关闭连接**；
//! - `DB_LOADHUMANRCD`(100)/`DB_SAVEHUMANRCD`(101)/`DB_SAVEHUMANRCDEX`(102)，其余回 `DBR_FAIL`；
//! - 取档必须先过 `ClientSession.CheckSessionLoadRcd`（会话号 + 账号，账号大小写敏感），
//!   成功回 `DBR_LOADHUMANRCD`(1100) recog=1 series=1 + `LoadPlayerDataPacket`，失败回同一 ident + 负码；
//! - 存档成功回 `DBR_SAVEHUMANRCD`(1102) recog=1；失败回 **`DBR_LOADHUMANRCD`(1100) recog=0**（C# 原样）。
//!
//! `EDCode.EncodeBuffer(byte[])` 在 `data.Length >= 10000` 时返回**空数组**（C# `BufferSize`），如实照搬。

use std::ffi::OsStr;
use std::future::Future;
#[cfg(test)]
use std::sync::atomic::AtomicU8;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use mir2_protocol::edcode;
use mir2_protocol::frame::{ServerDataPacket, DEF_BLOCK_SIZE};
use mir2_protocol::messages::grobal2::PacketCode;
use mir2_protocol::messages::{
    DBR_FAIL, DBR_LOADHUMANRCD, DBR_SAVEHUMANRCD, DB_LOADHUMANRCD, DB_SAVEHUMANRCD,
    DB_SAVEHUMANRCDEX,
};
use mir2_storage::playerdata::{
    CharacterDataInfo, LoadCharacterData, LoadPlayerDataPacket, MemPack, SaveCharacterData,
    ServerRequestData, ServerRequestMessage,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex, Notify};

use crate::cache::CacheStore;
use crate::db::Db;
use crate::db6000probe;
use crate::gbk;
use crate::log;
use crate::sched::{
    format_stats_line, global_snapshot, JobClass, JobId, OrderKeys, PriorityStats, Scheduler,
};
use crate::server::Server;

/// C# `EDCode.BufferSize`（`EncodeBuffer` 超过即返回空数组）。
const EDCODE_BUFFER_SIZE: usize = 10_000;

/// C# 校验码里的 `queryId ^ 170` 常量（`170 = 0xAA`）。
const CHECK_XOR: i32 = 0xAA;

/// 取 i32 的低 16 位（C# `(ushort)` 强制转换）。
pub(crate) fn low16(v: i32) -> u16 {
    u16::try_from(v & 0xFFFF).unwrap_or(0)
}

/// 处理一条请求后对连接的动作。
pub(crate) enum ConnAction {
    Continue,
    /// C# `client.Close()`（签名不匹配）。
    Close,
}

/// 阶段 3（T-345）开关：只有字面 `"1"` 开启（未设置/其它值逐字节现行 off 路径）。
pub(crate) const PRIORITY_ENV: &str = "MIR2_DBSRV_PRIORITY";
/// 阶段 3 P3 统计出口开关：只有字面 `"1"` 且 `MIR2_DBSRV_PRIORITY=1` 时输出 `[DBPRIO]` 行。
pub(crate) const PRIORITY_STATS_ENV: &str = "MIR2_DBSRV_PRIORITY_STATS";
/// 周期统计行间隔（正整数毫秒；缺省/非法/0 回落 5000ms）。
pub(crate) const PRIORITY_STATS_EVERY_ENV: &str = "MIR2_DBSRV_PRIORITY_STATS_EVERY_MS";
/// 周期统计行缺省间隔（毫秒）。
pub(crate) const DEFAULT_PRIORITY_STATS_EVERY_MS: u64 = 5_000;
/// 连接整体收尾上限（reader 停止后等待 worker 完成已接受作业 + writer 排空）。
pub(crate) const CONN_SHUTDOWN_DRAIN_TIMEOUT_MS: u64 = 5_000;
/// 正常收尾等待 writer 排空回包的上限。
pub(crate) const WRITER_FLUSH_TIMEOUT_MS: u64 = 2_000;

static PRIORITY_ON: OnceLock<bool> = OnceLock::new();
static PRIORITY_STATS_ON: OnceLock<bool> = OnceLock::new();
static PRIORITY_STATS_EVERY: OnceLock<u64> = OnceLock::new();
#[cfg(test)]
static TEST_PRIORITY_GATE: AtomicU8 = AtomicU8::new(0);

/// 纯函数：env 值 → 是否开启；只认精确字面 `"1"`（空白/`true`/`0`/非法均 off）。
#[must_use]
pub(crate) fn priority_gate_from(raw: Option<&OsStr>) -> bool {
    raw.and_then(OsStr::to_str) == Some("1")
}

/// 阶段 3 是否开启（首次读 env 后缓存；测试可经 `TEST_PRIORITY_GATE` 覆盖）。
#[must_use]
pub(crate) fn priority_enabled() -> bool {
    #[cfg(test)]
    {
        match TEST_PRIORITY_GATE.load(Ordering::Relaxed) {
            1 => return true,
            2 => return false,
            _ => {}
        }
    }
    *PRIORITY_ON.get_or_init(|| priority_gate_from(std::env::var_os(PRIORITY_ENV).as_deref()))
}

/// 纯函数：统计出口 env 值 → 是否请求输出（只认精确字面 `"1"`）。
#[must_use]
pub(crate) fn priority_stats_gate_from(raw: Option<&OsStr>) -> bool {
    raw.and_then(OsStr::to_str) == Some("1")
}

/// 纯函数：统计出口仅当阶段 3 本身开启且 stats env 字面 `"1"` 时生效。
#[must_use]
pub(crate) fn priority_stats_active(priority_on: bool, stats_raw: Option<&OsStr>) -> bool {
    priority_on && priority_stats_gate_from(stats_raw)
}

/// 统计出口是否开启（首次读 env 后缓存；priority off 时恒 false）。
#[must_use]
pub(crate) fn priority_stats_enabled() -> bool {
    *PRIORITY_STATS_ON.get_or_init(|| {
        priority_stats_active(
            priority_enabled(),
            std::env::var_os(PRIORITY_STATS_ENV).as_deref(),
        )
    })
}

/// 纯函数：统计周期 env 值 → 毫秒（正整数；缺省/非法/0 回落 5000）。
#[must_use]
pub(crate) fn priority_stats_every_ms_from(raw: Option<&OsStr>) -> u64 {
    raw.and_then(OsStr::to_str)
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_PRIORITY_STATS_EVERY_MS)
}

/// 周期统计行间隔（毫秒）。
#[must_use]
pub(crate) fn priority_stats_every_ms() -> u64 {
    *PRIORITY_STATS_EVERY.get_or_init(|| {
        priority_stats_every_ms_from(std::env::var_os(PRIORITY_STATS_EVERY_ENV).as_deref())
    })
}

/// 按需输出一条进程级 `[DBPRIO]` 快照（默认 off / stats env 未开时零调用成本）。
fn log_priority_stats(scope: &str) {
    if priority_stats_enabled() {
        log::info(&format_stats_line(scope, &global_snapshot()));
    }
}

/// 周期统计任务（仅 priority+stats env 双开时由 `run` 启动；默认 off 不建任务）。
async fn priority_stats_task() {
    let every = priority_stats_every_ms();
    log_priority_stats("start");
    let mut ticker = tokio::time::interval(Duration::from_millis(every));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ticker.tick().await;
    loop {
        ticker.tick().await;
        log_priority_stats("periodic");
    }
}

/// 测试用门控：`Some(true)` 强开、`Some(false)` 强关、`None` 恢复读 env。
#[cfg(test)]
pub(crate) fn set_priority_gate_for_tests(gate: Option<bool>) {
    let v = match gate {
        Some(true) => 1,
        Some(false) => 2,
        None => 0,
    };
    TEST_PRIORITY_GATE.store(v, Ordering::Relaxed);
}

/// 绑定 6000 数据面监听（卡 `openmir2-login-srv-bind-addr` A2 审计）：**按 conf
/// `[Setup] ServerAddr` 字面绑定**——与 C# DBSvr 同语义（生产实况：conf
/// ServerAddr=127.0.0.1 ⇒ 监听 127.0.0.1:6000；LoginSrv 的字面绑定缺陷不适用：
/// 本角色 conf 可绑定，且 C# 同样字面绑定）。conf 含不可本机绑定地址 ⇒ bind
/// 报错 fail-loud（M1④）。A2 牙钉住本 parity。注：5100 面（GateAddr/GatePort）
/// 当前只解析未起监听（S4b 未完片），起监听时须同样字面绑定。
async fn bind_data_listener(advertised_addr: &str, port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind((advertised_addr, port)).await
}

/// 起 6000 监听并服务（`DataService.Initialize` + `Start`）。
///
/// # Errors
/// 绑定失败（端口被占/地址非法）时返回错误（M1④：启动失败要明确报错并给退出码）。
pub async fn run(server: Arc<Server>, db: Arc<Db>) -> Result<()> {
    let listener = bind_data_listener(&server.cfg.server_addr, server.cfg.server_port)
        .await
        .with_context(|| {
            format!(
                "绑定 {}:{} 失败（端口被占？M1④）",
                server.cfg.server_addr, server.cfg.server_port
            )
        })?;
    log::info(&format!(
        "玩家数据存储服务[{}:{}]已启动.等待链接...",
        server.cfg.server_addr, server.cfg.server_port
    ));
    if priority_stats_enabled() {
        tokio::spawn(priority_stats_task());
    }
    loop {
        let (sock, peer) = listener.accept().await.context("accept 失败")?;
        sock.set_nodelay(true).ok();
        let server = Arc::clone(&server);
        let db = Arc::clone(&db);
        tokio::spawn(async move {
            if let Err(e) = conn_task(server, db, sock, peer.to_string()).await {
                log::warn(&format!("玩家数据服务[{peer}]会话结束: {e:#}"));
            }
        });
    }
}

/// 单个 GameSvr 连接（C# `Connecting`/`Received`/`Disconnected`）。
///
/// off（默认/非字面 `"1"`）：原样走 [`conn_task_serial`] 的读→`process`→写循环；
/// on（`MIR2_DBSRV_PRIORITY=1`）：走 [`conn_task_priority`] 的 reader/worker/writer 编排。
async fn conn_task(server: Arc<Server>, db: Arc<Db>, sock: TcpStream, peer: String) -> Result<()> {
    if priority_enabled() {
        conn_task_priority(server, db, sock, peer).await
    } else {
        conn_task_serial(server, db, sock, peer).await
    }
}

/// 默认 off 路径：原读→`process`→写循环逐调用保持（off 基线逐字节一致）。
async fn conn_task_serial(
    server: Arc<Server>,
    db: Arc<Db>,
    sock: TcpStream,
    peer: String,
) -> Result<()> {
    let ip = peer
        .rsplit_once(':')
        .map_or(peer.as_str(), |(h, _)| h)
        .to_string();
    if !server.share.check_server_ip(&ip) {
        // 卡 `openmir2-selgate-dbsrv-handshake`（A2）：与 5100 面（server.rs `gate_conn`）
        // 同族同修——生效白名单随运行目录而异（oracle 实际放行 127.0.0.1，证据见 server.rs
        // 同位注释），白名单不命中仅记日志、**不断链**（6000 面 = GameSvr 取档/存档链，
        // 秒断会让 game-srv 也进重连循环）。login-srv 同族先例 5a41e5f8d。
        log::warn(&format!(
            "非法服务器连接: {ip}（不在 AddrTable 白名单；按 oracle 接受，不断链）"
        ));
    }
    log::info(&format!("服务器连接: {ip}"));
    // 卡 `openmir2-db6000-request-probe`：per-request 探针（env 门控，关闭态不计数）。
    let conn_no = db6000probe::next_conn();
    let (mut rd, mut wr) = sock.into_split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let writer = tokio::spawn(async move {
        while let Some(buf) = rx.recv().await {
            if wr.write_all(&buf).await.is_err() {
                break;
            }
            wr.flush().await.ok();
        }
    });
    let mut head = [0u8; ServerDataPacket::SIZE];
    loop {
        if rd.read_exact(&mut head).await.is_err() {
            break;
        }
        let Some(pkt) = ServerDataPacket::from_bytes(&head) else {
            log::error("解析玩家数据封包出现异常...");
            break;
        };
        let mut body = vec![0u8; usize::from(pkt.packet_len)];
        if rd.read_exact(&mut body).await.is_err() {
            break;
        }
        if pkt.packet_code != PacketCode {
            log::error("验证玩家数据封包头出现异常...");
            continue;
        }
        let request = match ServerRequestData::from_bytes(&body) {
            Ok(v) => v,
            Err(e) => {
                log::error(&format!("解析玩家数据封包出现异常... {e:#}"));
                continue;
            }
        };
        // 卡 `openmir2-db6000-request-probe`：queue_ms 只覆盖「body 读完→进入 process」，
        // 真正的排队在 game-svr→6000 的 socket 缓冲里（模块头口径）；关闭态零成本。
        let t_read_done = db6000probe::active().then(std::time::Instant::now);
        let started = db6000probe::begin(t_read_done);
        let sql_before = started.map_or(0, |_| db.round_trips());
        // ident/chr/sql 计数都是 task-local，出了 `scope` 就取不到 ⇒ 在 scope 内一并带出。
        let (outcome, probe_ctx, sql_ctx) = db6000probe::scope(async {
            let outcome = process(&server, &db, &tx, &request).await;
            (outcome, db6000probe::ctx(), db6000probe::sql_ctx())
        })
        .await;
        if let Some((t0, queue_ms)) = started {
            db6000probe::note(
                conn_no,
                probe_ctx.0,
                &probe_ctx.1,
                queue_ms,
                db6000probe::ms_since(t0),
                db.round_trips().saturating_sub(sql_before),
                sql_ctx.0,
                db6000probe::commit_ms(sql_ctx.1),
                outcome.is_ok(),
            );
        }
        match outcome {
            Ok(ConnAction::Continue) => {}
            Ok(ConnAction::Close) => break,
            Err(e) => log::error(&format!("处理玩家数据失败: {e:#}")),
        }
    }
    writer.abort();
    Ok(())
}

/// 请求判定结果（`process` 与原 `process` 语义的只读镜像共享的纯 helper）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RequestDecision {
    MissingMessage,
    BadMessageHeader,
    Dispatch {
        query_id: i32,
        message: ServerRequestMessage,
        s_data: Vec<u8>,
    },
    CloseBadSign {
        query_id: i32,
    },
    FailReply {
        query_id: i32,
    },
}

/// 纯判定：只做解码/长度/签名判断，不打印、不回包、不碰 DB/会话。
#[must_use]
pub(crate) fn classify_request(request: &ServerRequestData) -> RequestDecision {
    let query_id = request.query_id;
    let Some(message_enc) = request.message.as_ref() else {
        return RequestDecision::MissingMessage;
    };
    let message_bytes = edcode::decode(message_enc);
    let Ok(request_message) = ServerRequestMessage::from_bytes(&message_bytes) else {
        return RequestDecision::BadMessageHeader;
    };
    let packet_len = message_enc
        .len()
        .saturating_add(request.packet.as_ref().map_or(0, Vec::len))
        .saturating_add(ServerDataPacket::SIZE);
    if packet_len >= DEF_BLOCK_SIZE && query_id > 0 {
        if let (Some(packet_enc), Some(sign)) = (request.packet.as_ref(), request.sign.as_ref()) {
            let s_data = edcode::decode(packet_enc);
            let check_code = make_long(
                low16(query_id ^ CHECK_XOR),
                u16::try_from(packet_len).unwrap_or(u16::MAX),
            );
            if check_code <= 0 || sign.is_empty() {
                return RequestDecision::Dispatch {
                    query_id,
                    message: request_message,
                    s_data,
                };
            }
            let signature_id = low16(check_code); // BitConverter.ToInt16 低 16 位
            let sign_dec = edcode::decode(sign);
            let sign_id = if sign_dec.len() >= 2 {
                u16::from_le_bytes([sign_dec[0], sign_dec[1]])
            } else {
                0
            };
            if sign_id == signature_id {
                return RequestDecision::Dispatch {
                    query_id,
                    message: request_message,
                    s_data,
                };
            }
            return RequestDecision::CloseBadSign { query_id };
        }
    }
    RequestDecision::FailReply { query_id }
}

/// 分类预览：无副作用、无日志/无回包；键仅在确认进入 `process_server_msg` 时从请求体提取。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Preview {
    pub class: JobClass,
    pub keys: OrderKeys,
    pub terminal_close: bool,
    pub t_read_done: Option<Instant>,
}

/// 只读镜像 `process` 的分派语义（`class` 与 key 解耦；Load/Save 解析失败仍保留 class，仅键缺失）。
#[must_use]
pub(crate) fn preview_request(
    request: &ServerRequestData,
    t_read_done: Option<Instant>,
) -> Preview {
    match classify_request(request) {
        RequestDecision::CloseBadSign { .. } => Preview {
            class: JobClass::Other,
            keys: OrderKeys::default(),
            terminal_close: true,
            t_read_done,
        },
        RequestDecision::Dispatch {
            message, s_data, ..
        } => match message.ident {
            x if x == DB_LOADHUMANRCD => {
                let keys = LoadCharacterData::from_bytes(&s_data).map_or_else(
                    |_| OrderKeys::default(),
                    |d| OrderKeys::from_raw(d.account.as_deref(), d.chr_name.as_deref()),
                );
                Preview {
                    class: JobClass::Load,
                    keys,
                    terminal_close: false,
                    t_read_done,
                }
            }
            x if x == DB_SAVEHUMANRCD || x == DB_SAVEHUMANRCDEX => {
                let keys = SaveCharacterData::from_bytes(&s_data).map_or_else(
                    |_| OrderKeys::default(),
                    |d| OrderKeys::from_raw(d.account.as_deref(), d.chr_name.as_deref()),
                );
                Preview {
                    class: JobClass::Save,
                    keys,
                    terminal_close: false,
                    t_read_done,
                }
            }
            _ => Preview {
                class: JobClass::Other,
                keys: OrderKeys::default(),
                terminal_close: false,
                t_read_done,
            },
        },
        RequestDecision::MissingMessage
        | RequestDecision::BadMessageHeader
        | RequestDecision::FailReply { .. } => Preview {
            class: JobClass::Other,
            keys: OrderKeys::default(),
            terminal_close: false,
            t_read_done,
        },
    }
}

/// 信封阶段结果：`Done` 已产生日志/回包/连接动作；`Dispatch` 待 `process_server_msg`。
enum EnvelopeStep {
    Done(ConnAction),
    Dispatch {
        query_id: i32,
        message: ServerRequestMessage,
        s_data: Vec<u8>,
    },
}

/// 信封处理（不碰 DB/会话）：日志与回包分支与串行基线逐字一致，仅派发延迟到调用方。
fn process_envelope(
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    request: &ServerRequestData,
) -> EnvelopeStep {
    match classify_request(request) {
        RequestDecision::MissingMessage => {
            // C#：`requestData.Message.Length` 先 NPE（异常被 TouchSocket 记日志、不回包）
            log::error("玩家数据封包缺少 Message 字段（C# 同场景 NPE）");
            EnvelopeStep::Done(ConnAction::Continue)
        }
        RequestDecision::BadMessageHeader => {
            log::error("解析玩家数据消息头失败");
            EnvelopeStep::Done(ConnAction::Continue)
        }
        RequestDecision::CloseBadSign { query_id } => {
            log::error(&format!("关闭错误的任务{query_id}查询请求."));
            EnvelopeStep::Done(ConnAction::Close)
        }
        RequestDecision::FailReply { query_id } => {
            // 包长不足/queryId 非法/缺 Packet/Sign：回 DBR_FAIL（C# 同）。
            send_request_plain(
                tx,
                query_id,
                ServerRequestMessage::new(DBR_FAIL, 0, 0, 0, 0),
            );
            EnvelopeStep::Done(ConnAction::Continue)
        }
        RequestDecision::Dispatch {
            query_id,
            message,
            s_data,
        } => EnvelopeStep::Dispatch {
            query_id,
            message,
            s_data,
        },
    }
}

/// C# `ProcessMessagePacket` + `ProcessServerMsg`（判定统一走 [`classify_request`]）。
async fn process(
    server: &Arc<Server>,
    db: &Db,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    request: &ServerRequestData,
) -> Result<ConnAction> {
    match process_envelope(tx, request) {
        EnvelopeStep::Done(action) => Ok(action),
        EnvelopeStep::Dispatch {
            query_id,
            message,
            s_data,
        } => {
            process_server_msg(server, db, tx, query_id, &message, &s_data).await?;
            Ok(ConnAction::Continue)
        }
    }
}

/// 阶段 3 收尾超时参数（生产用 `Default`；测试可注入短超时验证行为）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PriorityTimeouts {
    pub drain: Duration,
    pub writer_flush: Duration,
}

impl Default for PriorityTimeouts {
    fn default() -> Self {
        Self {
            drain: Duration::from_millis(CONN_SHUTDOWN_DRAIN_TIMEOUT_MS),
            writer_flush: Duration::from_millis(WRITER_FLUSH_TIMEOUT_MS),
        }
    }
}

/// 单条已接受作业的载荷（原请求 + reader 在 body 读毕后采集的 `t_read_done`）。
#[derive(Debug)]
struct PriorityJobPayload {
    request: ServerRequestData,
    t_read_done: Option<Instant>,
}

struct PriorityShared {
    sched: StdMutex<Scheduler<PriorityJobPayload>>,
    work: Notify,
    space: Notify,
    reader_done: AtomicBool,
}

fn prio_lock(shared: &PriorityShared) -> std::sync::MutexGuard<'_, Scheduler<PriorityJobPayload>> {
    shared.sched.lock().unwrap_or_else(PoisonError::into_inner)
}

fn mono_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    u64::try_from(START.get_or_init(Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkerExit {
    Drained,
    Closed,
}

enum FirstDone {
    Reader,
    Worker,
}

/// in-flight 守卫：若 worker 在 process 中被 panic/取消，Drop 仍会释放全部键并计 aborted。
struct InFlightGuard {
    shared: Arc<PriorityShared>,
    id: JobId,
    armed: bool,
}

impl InFlightGuard {
    fn new(shared: Arc<PriorityShared>, id: JobId) -> Self {
        Self {
            shared,
            id,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if self.armed {
            let mut sched = prio_lock(&self.shared);
            let _ = sched.abort_in_flight(self.id);
        }
    }
}

/// reader 任务：逐帧读 head/body，分类预览后按容量门入队；终止/EOF 后通知 worker。
async fn priority_reader<R: AsyncRead + Unpin>(mut rd: R, shared: Arc<PriorityShared>) {
    let mut head = [0u8; ServerDataPacket::SIZE];
    loop {
        if rd.read_exact(&mut head).await.is_err() {
            break;
        }
        let Some(pkt) = ServerDataPacket::from_bytes(&head) else {
            log::error("解析玩家数据封包出现异常...");
            break;
        };
        let mut body = vec![0u8; usize::from(pkt.packet_len)];
        if rd.read_exact(&mut body).await.is_err() {
            break;
        }
        if pkt.packet_code != PacketCode {
            log::error("验证玩家数据封包头出现异常...");
            continue;
        }
        let request = match ServerRequestData::from_bytes(&body) {
            Ok(v) => v,
            Err(e) => {
                log::error(&format!("解析玩家数据封包出现异常... {e:#}"));
                continue;
            }
        };
        // queue_ms 起点：body 读完且整帧解析成功之后、入队/分类等待之前（仅 probe 开才取）。
        let t_read_done = db6000probe::active().then(Instant::now);
        let preview = preview_request(&request, t_read_done);
        let bytes = body.len().max(1);
        let terminal = preview.terminal_close;
        enqueue_with_backpressure(
            &shared,
            preview.class,
            preview.keys,
            terminal,
            bytes,
            PriorityJobPayload {
                request,
                t_read_done,
            },
        )
        .await;
        if terminal {
            break;
        }
    }
    shared.reader_done.store(true, Ordering::Release);
    shared.work.notify_one();
}

/// 容量门等待：满员时 reader 阻塞在此（不丢/不拒绝），作业完成或强制 abort 释放容量后继续。
async fn enqueue_with_backpressure(
    shared: &Arc<PriorityShared>,
    class: JobClass,
    keys: OrderKeys,
    terminal: bool,
    bytes: usize,
    payload: PriorityJobPayload,
) {
    let mut payload = Some(payload);
    loop {
        let notified = shared.space.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let enqueued = {
            let mut sched = prio_lock(shared);
            if sched.can_enqueue(bytes) {
                let p = payload.take().expect("payload must exist until enqueue");
                let _ = sched.enqueue(class, keys.clone(), terminal, bytes, p, mono_ms());
                true
            } else {
                false
            }
        };
        if enqueued {
            shared.work.notify_one();
            return;
        }
        notified.await;
    }
}

/// 单 SQL worker：从调度器取可执行作业，调用原 `process`（probe `begin/scope/note` 同串行语义）。
async fn priority_worker<F, Fut, S>(
    process_fn: F,
    tx: mpsc::UnboundedSender<Vec<u8>>,
    shared: Arc<PriorityShared>,
    conn_no: u64,
    sql_round_trips: S,
) -> WorkerExit
where
    F: Fn(ServerRequestData, mpsc::UnboundedSender<Vec<u8>>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<ConnAction>> + Send + 'static,
    S: Fn() -> u64 + Send + Sync + 'static,
{
    loop {
        let notified = shared.work.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let popped = {
            let mut sched = prio_lock(&shared);
            sched.pop_next(mono_ms())
        };
        let Some(job) = popped else {
            let done = {
                let sched = prio_lock(&shared);
                shared.reader_done.load(Ordering::Acquire) && sched.is_idle()
            };
            if done {
                return WorkerExit::Drained;
            }
            notified.await;
            continue;
        };
        let job_id = job.id;
        let mut guard = InFlightGuard::new(Arc::clone(&shared), job_id);
        let started = db6000probe::begin(job.payload.t_read_done);
        let sql_before = started.map_or(0, |_| sql_round_trips());
        let request = job.payload.request;
        let (outcome, probe_ctx, sql_ctx) = db6000probe::scope(async {
            let outcome = process_fn(request, tx.clone()).await;
            (outcome, db6000probe::ctx(), db6000probe::sql_ctx())
        })
        .await;
        if let Some((t0, queue_ms)) = started {
            db6000probe::note(
                conn_no,
                probe_ctx.0,
                &probe_ctx.1,
                queue_ms,
                db6000probe::ms_since(t0),
                sql_round_trips().saturating_sub(sql_before),
                sql_ctx.0,
                db6000probe::commit_ms(sql_ctx.1),
                outcome.is_ok(),
            );
        }
        let ok = outcome.is_ok();
        {
            let mut sched = prio_lock(&shared);
            sched.complete(job_id, ok);
        }
        guard.disarm();
        shared.space.notify_one();
        match outcome {
            Ok(ConnAction::Continue) => {}
            Ok(ConnAction::Close) => return WorkerExit::Closed,
            Err(e) => log::error(&format!("处理玩家数据失败: {e:#}")),
        }
    }
}

/// on 路径连接核心：reader/worker/writer 三任务 + 收尾超时；返回本次连接本地 `priority_*` 快照。
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn priority_conn_core<R, W, F, Fut, S>(
    rd: R,
    wr: W,
    conn_no: u64,
    process_fn: F,
    sql_round_trips: S,
    record_global: bool,
    timeouts: PriorityTimeouts,
) -> PriorityStats
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
    F: Fn(ServerRequestData, mpsc::UnboundedSender<Vec<u8>>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<ConnAction>> + Send + 'static,
    S: Fn() -> u64 + Send + Sync + 'static,
{
    let shared = Arc::new(PriorityShared {
        sched: StdMutex::new(Scheduler::new(record_global)),
        work: Notify::new(),
        space: Notify::new(),
        reader_done: AtomicBool::new(false),
    });
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let mut wr = wr;
    let mut writer_handle = tokio::spawn(async move {
        while let Some(buf) = rx.recv().await {
            if wr.write_all(&buf).await.is_err() {
                break;
            }
            wr.flush().await.ok();
        }
    });
    let mut reader_handle = tokio::spawn(priority_reader(rd, Arc::clone(&shared)));
    let mut worker_handle = tokio::spawn(priority_worker(
        process_fn,
        tx.clone(),
        Arc::clone(&shared),
        conn_no,
        sql_round_trips,
    ));

    let first = tokio::select! {
        r = &mut reader_handle => { let _ = r; FirstDone::Reader }
        w = &mut worker_handle => { let _ = w; FirstDone::Worker }
    };
    let drain_deadline: tokio::time::Instant;
    let mut forced_abort = false;
    match first {
        FirstDone::Reader => {
            drain_deadline = tokio::time::Instant::now() + timeouts.drain;
            shared.reader_done.store(true, Ordering::Release);
            shared.work.notify_one();
            if tokio::time::timeout_at(drain_deadline, &mut worker_handle)
                .await
                .is_err()
            {
                forced_abort = true;
                worker_handle.abort();
                let _ = (&mut worker_handle).await;
                let mut sched = prio_lock(&shared);
                let _ = sched.abort_all();
            }
        }
        FirstDone::Worker => {
            drain_deadline = tokio::time::Instant::now() + timeouts.drain;
            reader_handle.abort();
            let _ = (&mut reader_handle).await;
            shared.reader_done.store(true, Ordering::Release);
        }
    }
    if !forced_abort {
        // worker 已退出（Drained/Closed/panic）：清空余下 queued（正常排空为 0；Close 提前终止计 aborted）。
        let mut sched = prio_lock(&shared);
        let _ = sched.abort_all();
    }
    // worker task（含其 tx 克隆）已 join/abort-await；丢弃本任务持有的原始 tx，让 writer 排空退出。
    drop(tx);
    let mut writer_aborted = false;
    if forced_abort {
        if writer_handle.is_finished() {
            let _ = (&mut writer_handle).await;
        } else {
            writer_handle.abort();
            let _ = (&mut writer_handle).await;
            writer_aborted = true;
        }
    } else {
        let remaining = drain_deadline.saturating_duration_since(tokio::time::Instant::now());
        let limit = remaining.min(timeouts.writer_flush);
        if limit.is_zero() {
            if writer_handle.is_finished() {
                let _ = (&mut writer_handle).await;
            } else {
                writer_handle.abort();
                let _ = (&mut writer_handle).await;
                writer_aborted = true;
            }
        } else {
            match tokio::time::timeout(limit, &mut writer_handle).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => writer_aborted = true,
                Err(_) => {
                    writer_handle.abort();
                    let _ = (&mut writer_handle).await;
                    writer_aborted = true;
                }
            }
        }
    }
    if writer_aborted {
        let mut sched = prio_lock(&shared);
        sched.record_writer_abort();
    }
    let sched = prio_lock(&shared);
    sched.stats()
}

/// on 路径入口：与串行路径同样的 IP 检查/连接日志/`conn_no`，随后把连接交给优先级编排。
async fn conn_task_priority(
    server: Arc<Server>,
    db: Arc<Db>,
    sock: TcpStream,
    peer: String,
) -> Result<()> {
    let ip = peer
        .rsplit_once(':')
        .map_or(peer.as_str(), |(h, _)| h)
        .to_string();
    if !server.share.check_server_ip(&ip) {
        log::warn(&format!(
            "非法服务器连接: {ip}（不在 AddrTable 白名单；按 oracle 接受，不断链）"
        ));
    }
    log::info(&format!("服务器连接: {ip}"));
    let conn_no = db6000probe::next_conn();
    let (rd, wr) = sock.into_split();
    let server_c = Arc::clone(&server);
    let db_c = Arc::clone(&db);
    let process_fn = move |request: ServerRequestData, tx: mpsc::UnboundedSender<Vec<u8>>| {
        let server = Arc::clone(&server_c);
        let db = Arc::clone(&db_c);
        async move { process(&server, &db, &tx, &request).await }
    };
    let db_sql = Arc::clone(&db);
    let sql_round_trips = move || db_sql.round_trips();
    let _stats = priority_conn_core(
        rd,
        wr,
        conn_no,
        process_fn,
        sql_round_trips,
        true,
        PriorityTimeouts::default(),
    )
    .await;
    log_priority_stats("conn_close");
    Ok(())
}

/// C# `ProcessServerMsg`。
async fn process_server_msg(
    server: &Arc<Server>,
    db: &Db,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    query_id: i32,
    packet: &ServerRequestMessage,
    s_data: &[u8],
) -> Result<()> {
    db6000probe::set_ident(packet.ident);
    match packet.ident {
        x if x == DB_LOADHUMANRCD => load_human_rcd(server, db, tx, query_id, s_data).await,
        x if x == DB_SAVEHUMANRCD => save_human_rcd(server, db, tx, query_id, s_data).await,
        x if x == DB_SAVEHUMANRCDEX => save_human_rcd(server, db, tx, query_id, s_data).await,
        _ => {
            send_request_plain(
                tx,
                query_id,
                ServerRequestMessage::new(DBR_FAIL, 0, 0, 0, 0),
            );
            Ok(())
        }
    }
}

/// C# `DataService.LoadHumanRcd`。
pub(crate) async fn load_human_rcd(
    server: &Arc<Server>,
    db: &Db,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    query_id: i32,
    s_data: &[u8],
) -> Result<()> {
    // `ProcessServerMsg` 传来的 `s_data` 已经是 EDCode 解好的体（C# 同）；这里直接反序列化。
    let Ok(req) = LoadCharacterData::from_bytes(s_data) else {
        log::error(&format!(
            "解析 LoadCharacterData 失败（体 {}B）",
            s_data.len()
        ));
        return Ok(());
    };
    if req.session_id <= 0 {
        return Ok(());
    }
    let account = req.account.clone().unwrap_or_default();
    let chr_name = req.chr_name.clone().unwrap_or_default();
    db6000probe::set_chr(&chr_name);
    let mut n_check_code = -1;
    let mut bo_found = false;
    if !account.is_empty() && !chr_name.is_empty() {
        let (found, code) = server
            .login
            .lock()
            .await
            .check_session_load_rcd(account.as_bytes(), req.session_id);
        bo_found = found;
        n_check_code = code;
        if n_check_code < 0 || !bo_found {
            log::warn(&format!(
                "[非法请求] 帐号: {account} IP: {} 标识: {}",
                req.user_addr.clone().unwrap_or_default(),
                req.session_id
            ));
        }
    }
    let mut human_rcd: Option<CharacterDataInfo> = None;
    if n_check_code == 1 || bo_found {
        if let Some(_n_index) = db.play_data_index_text(&chr_name).await {
            // 注意：`if let` 的临时量活到整个 block 结束 —— 这里的 `lock()` guard 不能写进
            // 条件位置，否则会把缓存锁一直持到下面的 `play_data_get().await`，把 N 条取档
            // 串行化（LB-08 判据 `db_down_requests_fail_in_parallel` 会因此变红）。
            let cached = { server.cache.lock().await.get(&chr_name) };
            if let Some(cached) = cached {
                human_rcd = Some(cached);
            } else {
                // oracle `DataService.cs:244-250`：`_playDataStorage.Get(...)` 返回 false
                // （`Open` 失败 / `GetRecord` 内部吞掉读异常）时只置 `nCheckCode = -2`，
                // **不回包也不上抛**；应答分支只看 `(nCheckCode == 1) || boFoundSession`
                // ⇒ 会话已找到时仍回 `DBR_LOADHUMANRCD(1100) recog=1 series=1` +
                // `HumDataInfo = null`（降级成功帧）。
                // 旧实现用 `?` 上抛 ⇒ MySQL 停机/重启窗内取档**零回包**，GameSvr 永久挂起（LB-01）。
                match db.play_data_get(&chr_name).await {
                    Ok(Some(v)) => human_rcd = Some(v),
                    Ok(None) => n_check_code = -2,
                    Err(e) => {
                        log::error(&format!(
                            "获取玩家[{chr_name}]数据失败（C# 同场景置 nCheckCode=-2）: {e:#}"
                        ));
                        n_check_code = -2;
                    }
                }
            }
        } else {
            n_check_code = -3;
        }
    }
    if n_check_code == 1 || bo_found {
        // oracle `DataService.cs:263`：`EDCode.EncodeString(chrName)` 内部是
        // `HUtil32.GetBytes`（GB2312），**不查库**。旧实现让 MySQL 做
        // `CONVERT(... USING gbk)`，DB 停机时回退 UTF-8 ⇒ 非 ASCII 名字在降级帧上
        // 字节不等（复验 F1）。这里用本地 GBK 编码，与会话/缓存/库状态无关。
        let encoded_name =
            String::from_utf8(edcode::encode(&gbk::encode(&chr_name))).unwrap_or_default();
        let load = LoadPlayerDataPacket {
            chr_name: Some(encoded_name),
            hum_data_info: human_rcd,
        };
        let message = ServerRequestMessage::new(DBR_LOADHUMANRCD, 1, 0, 0, 1);
        send_request_with(tx, query_id, message, &load);
        log::debug(&format!("获取玩家[{chr_name}]数据成功"));
    } else {
        send_request_plain(
            tx,
            query_id,
            ServerRequestMessage::new(DBR_LOADHUMANRCD, n_check_code, 0, 0, 0),
        );
    }
    Ok(())
}

/// C# `DataService.SaveHumanRcd`（`SaveHumanRcdEx` 亦走此函数）。
pub(crate) async fn save_human_rcd(
    server: &Arc<Server>,
    db: &Db,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    query_id: i32,
    s_data: &[u8],
) -> Result<()> {
    // `ProcessServerMsg` 传来的 `s_data` 已经是 EDCode 解好的体（C# 同）。
    let Ok(save) = SaveCharacterData::from_bytes(s_data) else {
        log::error("保存玩家数据出错.");
        return Ok(());
    };
    let s_user_id = save.account.clone().unwrap_or_default();
    let s_chr_name = save.chr_name.clone().unwrap_or_default();
    db6000probe::set_chr(&s_chr_name);
    let Some(mut rcd) = save.character_data else {
        // C# `bo21 = humanRcd == null` ⇒ 直接走失败应答（`DBR_LOADHUMANRCD recog=0`）。
        send_request_plain(tx, query_id, save_reply(true));
        return Ok(());
    };
    rcd.header.set_name(Some(s_chr_name.clone()));
    // oracle `DataService.cs:225-234` + `:237`：库侧处置（吞掉 Add/Update 的失败），随后
    // **只要 humanRcd 非 null** 就 `SetSessionSaveRcd`（与是否落库成功无关）。
    let bo21 = store_human_rcd(db, &server.cache, &s_chr_name, &rcd).await;
    server
        .login
        .lock()
        .await
        .set_session_save_rcd(s_user_id.as_bytes());
    send_request_plain(tx, query_id, save_reply(bo21));
    Ok(())
}

/// oracle `DataService.cs:225-234` 的库侧处置，返回 `bo21`。
///
/// `bo21 = true` ⇒ 索引仍缺失（应答 `DBR_LOADHUMANRCD recog=0`）；`false` ⇒ 已进入
/// `Update`（应答 `DBR_SAVEHUMANRCD recog=1`，**与 `Update` 是否成功无关** —— oracle 忽略
/// `_playDataStorage.Update` 的返回值，`DataService.cs:234`）。
///
/// 失败路径（G2/G3）逐条照 oracle：
/// - `Add` 失败：`PlayDataStorage.Add` 内部 `catch` 吞 SQL 异常并返回 false（`Add.cs:78-82`），
///   `DataService.cs:228` **忽略返回值** → `:229` 再 `Index` 仍 <0 ⇒ `bo21` 保持 true；
/// - `Update` 失败：`PlayDataStorage.SaveRecord` 的 `Open` 失败返回 false / `Commit` 抛异常返回
///   false（`PlayDataStorage.Save.cs:50-53/66-74`），`DataService.cs:234` **忽略返回值** ⇒
///   `bo21 = false`（成功应答，GameSvr 侧据此清 in-save）。
///
/// 旧实现两处都用 `?` 上抛 ⇒ 不回包、`save_outstanding`/`begin_save` 永不清（角色永久 in-save）。
pub(crate) async fn store_human_rcd(
    db: &Db,
    cache: &Arc<Mutex<CacheStore>>,
    name: &str,
    rcd: &CharacterDataInfo,
) -> bool {
    let mut n_index = db.play_data_index_text(name).await;
    if n_index.is_none() {
        // oracle `DataService.cs:302-306`：`_playDataStorage.Add(humanRcd)` 的返回值被忽略。
        if let Err(e) = db.play_data_add(rcd).await {
            log::error(&format!(
                "保存玩家数据出错（自动建档，C# 同场景吞异常）: {e:#}"
            ));
        }
        n_index = db.play_data_index_text(name).await;
    }
    let Some(_n_index) = n_index else {
        return true;
    };
    // oracle 顺序：先 `_cacheStorage.Add`（`:233`）再 `Update`（`:234`）。
    cache.lock().await.add(name, rcd.clone());
    if let Err(e) = db.play_data_update(name, rcd).await {
        log::error(&format!(
            "保存玩家数据出错（Update 失败被吞，C# 同口径仍回成功应答）: {e:#}"
        ));
    }
    false
}

/// oracle `DataService.cs:242/248` 的应答选择：
/// `bo21 == false` ⇒ `DBR_SAVEHUMANRCD recog=1`；否则 `DBR_LOADHUMANRCD recog=0`。
fn save_reply(bo21: bool) -> ServerRequestMessage {
    if bo21 {
        ServerRequestMessage::new(DBR_LOADHUMANRCD, 0, 0, 0, 0)
    } else {
        ServerRequestMessage::new(DBR_SAVEHUMANRCD, 1, 0, 0, 0)
    }
}

// ==== 信封编解码（C# `SendRequest`/`SendRequest<T>`/`GetCheckCode`/`SendMessage`） ====

/// C# `HUtil32.MakeLong(ushort, ushort)`。
pub(crate) fn make_long(low: u16, high: u16) -> i32 {
    (u32::from(low) | (u32::from(high) << 16)).cast_signed()
}

/// C# `EDCode.EncodeBuffer(byte[])`：≥ 10000 字节返回空数组。
pub(crate) fn encode_buffer(data: &[u8]) -> Vec<u8> {
    if data.len() >= EDCODE_BUFFER_SIZE {
        return Vec::new();
    }
    edcode::encode(data)
}

/// C# `GetCheckCode`（6000/5700 面共用；`SendRequest` 的校验码口径）。
pub(crate) fn get_check_code(query_id: i32, packet: &ServerRequestData) -> i32 {
    let len = packet
        .message
        .as_ref()
        .map_or(0, Vec::len)
        .saturating_add(packet.packet.as_ref().map_or(0, Vec::len))
        .saturating_add(ServerDataPacket::SIZE);
    make_long(
        low16(query_id ^ CHECK_XOR),
        u16::try_from(len).unwrap_or(u16::MAX),
    )
}

/// C# `SendRequest`（无业务体）：设 QueryId → 补空 Packet → 算 Sign → 发。
pub(crate) fn send_request_plain(
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    query_id: i32,
    message: ServerRequestMessage,
) {
    let mut resp = ServerRequestData {
        query_id,
        message: Some(encode_buffer(&message.to_bytes())),
        packet: None,
        sign: None,
    };
    let check = if resp.packet.is_some() {
        get_check_code(query_id, &resp)
    } else {
        resp.packet = Some(Vec::new());
        make_long(
            low16(query_id ^ CHECK_XOR),
            u16::try_from(
                resp.message
                    .as_ref()
                    .map_or(0, Vec::len)
                    .saturating_add(ServerDataPacket::SIZE),
            )
            .unwrap_or(u16::MAX),
        )
    };
    resp.sign = Some(encode_buffer(&check.to_le_bytes()));
    send_message(tx, &resp.to_bytes());
}

/// C# `SendRequest<T>`（带业务体）。
pub(crate) fn send_request_with<T: MemPack>(
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    query_id: i32,
    message: ServerRequestMessage,
    body: &T,
) {
    send_request_bytes(tx, query_id, message, &body.to_bytes());
}

/// C# `SendRequest`（带**已序列化**业务体）：5700 面用它发送非 `mir2_storage` 的 MemoryPack 体。
pub(crate) fn send_request_bytes(
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    query_id: i32,
    message: ServerRequestMessage,
    body: &[u8],
) {
    let mut resp = ServerRequestData {
        query_id,
        message: Some(encode_buffer(&message.to_bytes())),
        packet: Some(encode_buffer(body)),
        sign: None,
    };
    let check = get_check_code(query_id, &resp);
    resp.sign = Some(encode_buffer(&check.to_le_bytes()));
    send_message(tx, &resp.to_bytes());
}

/// C# `SendMessage`：6B `ServerDataPacket` + 体。
pub(crate) fn send_message(tx: &mpsc::UnboundedSender<Vec<u8>>, body: &[u8]) {
    let header = ServerDataPacket {
        packet_code: PacketCode,
        packet_len: u16::try_from(body.len()).unwrap_or(u16::MAX),
    };
    let mut wire = header.to_bytes().to_vec();
    wire.extend_from_slice(body);
    let _ = tx.send(wire);
}

// ==== TimedService 的缓存回写（C# `TimedService.ProcessCacheStorage`） ====

/// C# `TimedService` 的 5 分钟缓存回写循环。
///
/// C# `TimedService` 另有两个周期（10s 重连 LoginSrv、7s 上报 `(103/…)`）已由
/// [`crate::loginsrv::login_link_task`] 承担（同一 `ClientSession`/`LoginState` 语义），这里不重复。
pub async fn cache_flush_task(server: Arc<Server>, db: Arc<Db>) {
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(1));
    let mut last_flush = tokio::time::Instant::now();
    loop {
        tick.tick().await;
        if last_flush.elapsed() >= std::time::Duration::from_secs(300) {
            last_flush = tokio::time::Instant::now();
            process_cache_storage(&server, &db).await;
        }
    }
}

/// C# `TimedService.ProcessCacheStorage`：把缓存里的存档刷回库并从缓存删除。
///
/// 由于 [`crate::cache::CacheStore`] 的 `Add` 只在键已存在时替换（C# 既有行为），
/// 缓存实际恒为空 —— 这个循环跑起来是**空转**，但日志两条与 C# 一致。
async fn process_cache_storage(server: &Arc<Server>, db: &Db) {
    log::info("同步玩家缓存数据.");
    let items = server.cache.lock().await.query_all();
    for play in items {
        let name = play.header.name.clone().unwrap_or_default();
        let ok = db.play_data_update(&name, &play).await.unwrap_or(false);
        log::debug(&format!("{name}同步{}.", if ok { "成功" } else { "失败" }));
        server.cache.lock().await.delete(&name);
    }
    log::info("同步玩家缓存数据完成.");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `MakeLong` 与 C# 一致（高位进 bit16+，负数来自高 16 位）。
    #[test]
    fn make_long_matches_csharp() {
        assert_eq!(make_long(0x0001, 0x0002), 0x0002_0001);
        assert_eq!(make_long(0xFFFF, 0xFFFF), -1);
        assert_eq!(make_long(0x0000, 0x8000), i32::MIN);
    }

    /// `checkCode <= 0` 的边界：`MakeLong` 的高 16 位最高位为 1 时为负（= `packetLen >= 0x8000`）。
    #[test]
    fn check_code_sign_boundary() {
        assert!(make_long(0, 0x8000) <= 0);
        assert!(make_long(0xFFFF, 0x7FFF) > 0);
        assert!(make_long(1u16, 0) > 0);
    }

    /// `EncodeBuffer` 的 10000 字节阈值（C# `BufferSize`）。
    #[test]
    fn encode_buffer_threshold() {
        assert_eq!(encode_buffer(&[0u8; 9999]).len(), edcode::encoded_len(9999));
        assert_eq!(encode_buffer(&vec![0u8; 10_000]), [] as [u8; 0]);
    }

    /// 空业务体的 `DBR_FAIL` 信封可被解析回 `ServerRequestMessage`。
    #[test]
    fn fail_envelope_roundtrips() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        send_request_plain(&tx, 7, ServerRequestMessage::new(DBR_FAIL, 0, 0, 0, 0));
        let wire = rx.try_recv().unwrap();
        assert!(wire.len() >= 6);
        let pkt = ServerDataPacket::from_bytes(&wire[..6]).unwrap();
        assert_eq!(pkt.packet_code, PacketCode);
        assert_eq!(usize::from(pkt.packet_len), wire.len() - 6);
        let resp = ServerRequestData::from_bytes(&wire[6..]).unwrap();
        assert_eq!(resp.query_id, 7);
        let msg = ServerRequestMessage::from_bytes(&edcode::decode(resp.message.as_ref().unwrap()))
            .unwrap();
        assert_eq!(msg.ident, DBR_FAIL);
    }

    /// **卡 `openmir2-db-error-reply`（G2/G3）构造级判据**：失败路径必须**有应答**，且
    /// `Update` 失败走成功应答（GameSvr `apply_save_reply` 只在 `1102 && recog==1` 时清 in-save）。
    #[test]
    fn save_reply_matches_oracle_failure_paths() {
        // G2：`Update` 的 Err（acquire/begin 失败）在 oracle 里被忽略（`DataService.cs:234`）
        // ⇒ `bo21 = false` ⇒ 成功应答。GameSvr 收到后 `end_save`（清 in-save）。
        let ok = save_reply(false);
        assert_eq!(ok.ident, DBR_SAVEHUMANRCD);
        assert_eq!(ok.recog, 1, "G2：Update 失败仍回成功应答");

        // G3：`Add` 失败后 `Index` 仍 <0 ⇒ `bo21 = true` ⇒ 失败应答
        // （oracle `DataService.cs:265-273`：`DBR_LOADHUMANRCD recog=0`）。
        let fail = save_reply(true);
        assert_eq!(fail.ident, DBR_LOADHUMANRCD);
        assert_eq!(fail.recog, 0, "G3：自动建档失败回失败应答");
    }

    /// 请求侧信封：`Message`/`Packet` 都经 EDCode 往返后仍能解出原结构（回归测试里的“解析 LoadCharacterData 失败”）。
    #[test]
    fn request_envelope_roundtrips_load_character_data() {
        let load = LoadCharacterData {
            account: Some("mir2test6k".into()),
            chr_name: Some("zz6k30840".into()),
            user_addr: Some("127.0.0.1".into()),
            session_id: 6000,
        };
        let message =
            edcode::encode(&ServerRequestMessage::new(DB_LOADHUMANRCD, 0, 0, 0, 0).to_bytes());
        let packet = edcode::encode(&load.to_bytes());
        let request = ServerRequestData {
            query_id: 1,
            message: Some(message.clone()),
            packet: Some(packet.clone()),
            sign: Some(edcode::encode(&[0u8; 4])),
        };
        let back = ServerRequestData::from_bytes(&request.to_bytes()).unwrap();
        let msg = ServerRequestMessage::from_bytes(&edcode::decode(back.message.as_ref().unwrap()))
            .expect("Message 解不出");
        assert_eq!(msg.ident, DB_LOADHUMANRCD);
        let s_data = edcode::decode(back.packet.as_ref().unwrap());
        assert_eq!(
            s_data,
            load.to_bytes(),
            "Packet 解码后应等于原始 MemoryPack"
        );
        let l2 = LoadCharacterData::from_bytes(&s_data).expect("LoadCharacterData 解不出");
        assert_eq!(l2, load);
    }
}

#[cfg(test)]
mod save_failure_tests {
    //! 失败注入（G2/G3）：用**关闭连接池**制造 `acquire`/`begin` 失败——这正是 oracle
    //! `StorageContext.Open` 失败/`Update` 抛异常的可达场景（MySQL 瞬断/池耗尽/死锁）。
    //!
    //! 跑法（需本机 MySQL；三个用例各用独立 `mir2_test_*` 库，自建自删）：
    //! `cargo test -p db-srv --lib save_failure_tests -- --ignored --nocapture`

    use super::{save_reply, store_human_rcd, Db, DBR_LOADHUMANRCD, DBR_SAVEHUMANRCD};
    use crate::cache::CacheStore;
    use mir2_storage::playerdata::CharacterDataInfo;
    use mir2_storage::LegacyDsn;
    use sqlx::mysql::MySqlConnection;
    use sqlx::Connection;
    use std::sync::Arc;
    use tokio::sync::Mutex;

    const TABLES: [&str; 10] = [
        "characters_indexes",
        "characters",
        "characters_ablity",
        "characters_bonusability",
        "characters_item",
        "characters_bagitem",
        "characters_storageitem",
        "characters_item_attr",
        "characters_magic",
        "characters_status",
    ];

    fn ddl_for(dump: &str, table: &str) -> String {
        let marker = format!("CREATE TABLE `{table}` ");
        let start = dump
            .find(&marker)
            .unwrap_or_else(|| panic!("{table} 建表语句缺失"));
        let rest = &dump[start..];
        let engine = rest.find(") ENGINE").expect("建表语句缺 ENGINE 尾");
        let semi = rest[engine..].find(';').expect("建表语句缺分号");
        rest[..=engine + semi].to_string()
    }

    async fn setup(database: &str) -> LegacyDsn {
        let dsn = LegacyDsn::parse(&format!(
            "server=127.0.0.1;uid=root;pwd=;database={database};"
        ))
        .expect("测试 DSN 非法");
        assert!(
            dsn.database.starts_with("mir2_test_"),
            "拒绝写非测试库：{}",
            dsn.database
        );
        let admin = LegacyDsn {
            database: "mysql".to_string(),
            ..dsn.clone()
        };
        let mut conn = MySqlConnection::connect(&admin.to_sqlx_url())
            .await
            .expect("连测试 MySQL 失败（本测试需本机 MySQL）");
        sqlx::query(&format!("DROP DATABASE IF EXISTS `{}`", dsn.database))
            .execute(&mut conn)
            .await
            .expect("删测试库失败");
        sqlx::query(&format!(
            "CREATE DATABASE `{}` CHARACTER SET utf8 COLLATE utf8_general_ci",
            dsn.database
        ))
        .execute(&mut conn)
        .await
        .expect("建测试库失败");
        let dump = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sql/mir2_db.sql"
        ))
        .expect("读 sql/mir2_db.sql 失败");
        let mut conn = MySqlConnection::connect(&dsn.to_sqlx_url())
            .await
            .expect("连测试库失败");
        for table in TABLES {
            let ddl = ddl_for(&dump, table);
            sqlx::query(&ddl)
                .execute(&mut conn)
                .await
                .unwrap_or_else(|e| panic!("建表 {table} 失败: {e}"));
        }
        dsn
    }

    fn info(name: &str) -> CharacterDataInfo {
        let mut v = CharacterDataInfo::csharp_new();
        v.header.set_name(Some(name.to_string()));
        if let Some(d) = v.data.as_mut() {
            d.chr_name = Some(name.to_string());
        }
        v
    }

    async fn insert_character(dsn: &LegacyDsn, name: &str) -> i64 {
        let mut conn = MySqlConnection::connect(&dsn.to_sqlx_url())
            .await
            .expect("连测试库失败");
        let res =
            sqlx::query("INSERT INTO characters (LoginID, ChrName, Deleted) VALUES ('acct', ?, 0)")
                .bind(name)
                .execute(&mut conn)
                .await
                .expect("插入 characters 失败");
        #[allow(clippy::cast_possible_wrap)]
        let id = res.last_insert_id() as i64;
        id
    }

    /// G2：索引命中 ⇒ `play_data_update` 的 `acquire` 失败被吞 ⇒ `bo21=false`（成功应答）。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_savefail_g2（自建自删）"]
    async fn update_failure_still_answers_success_for_in_save_release() {
        let dsn = setup("mir2_test_savefail_g2").await;
        insert_character(&dsn, "g2hero").await;
        let mut db = Db::connect(&dsn).await.expect("连测试库失败");
        db.load_quick_lists().await.expect("载入索引失败");
        assert!(
            db.play_data_index_text("g2hero").await.is_some(),
            "索引必须命中"
        );
        // 失败注入：关闭连接池 ⇒ `play_data_update` 的 `pool.acquire()` 返回 Err。
        db.pool.close().await;
        let db = Arc::new(db);
        let cache = Arc::new(Mutex::new(CacheStore::default()));
        let bo21 = store_human_rcd(&db, &cache, "g2hero", &info("g2hero")).await;
        assert!(!bo21, "G2：Update 失败必须按 oracle 口径视为已进入 Update");
        let m = save_reply(bo21);
        assert_eq!((m.ident, m.recog), (DBR_SAVEHUMANRCD, 1));
        let mut conn = MySqlConnection::connect(&dsn.to_sqlx_url())
            .await
            .expect("连测试库失败");
        sqlx::query("DROP DATABASE IF EXISTS `mir2_test_savefail_g2`")
            .execute(&mut conn)
            .await
            .expect("清理测试库失败");
    }

    /// G3：索引缺失 + `Add` 失败（池关闭）⇒ `bo21=true`（失败应答，但**有应答**）。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_savefail_g3（自建自删）"]
    async fn add_failure_still_answers_failure() {
        let dsn = setup("mir2_test_savefail_g3").await;
        let mut db = Db::connect(&dsn).await.expect("连测试库失败");
        db.load_quick_lists().await.expect("载入索引失败");
        assert!(db.play_data_index_text("g3hero").await.is_none());
        db.pool.close().await;
        let db = Arc::new(db);
        let cache = Arc::new(Mutex::new(CacheStore::default()));
        let bo21 = store_human_rcd(&db, &cache, "g3hero", &info("g3hero")).await;
        assert!(bo21, "G3：Add 失败后索引仍缺失");
        let m = save_reply(bo21);
        assert_eq!((m.ident, m.recog), (DBR_LOADHUMANRCD, 0));
        let mut conn = MySqlConnection::connect(&dsn.to_sqlx_url())
            .await
            .expect("连测试库失败");
        sqlx::query("DROP DATABASE IF EXISTS `mir2_test_savefail_g3`")
            .execute(&mut conn)
            .await
            .expect("清理测试库失败");
    }

    /// 成功路径不变：索引命中、库可用 ⇒ `bo21=false`，且 `Update` 真的落库。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_savefail_ok（自建自删）"]
    async fn success_path_still_updates_and_answers_success() {
        let dsn = setup("mir2_test_savefail_ok").await;
        let id = insert_character(&dsn, "okhero").await;
        let mut db = Db::connect(&dsn).await.expect("连测试库失败");
        db.load_quick_lists().await.expect("载入索引失败");
        let db = Arc::new(db);
        let cache = Arc::new(Mutex::new(CacheStore::default()));
        let mut rcd = info("okhero");
        if let Some(d) = rcd.data.as_mut() {
            d.gold = 321;
            d.allow_group = 1;
        }
        let bo21 = store_human_rcd(&db, &cache, "okhero", &rcd).await;
        assert!(!bo21);
        assert_eq!(save_reply(bo21).ident, DBR_SAVEHUMANRCD);
        let mut conn = MySqlConnection::connect(&dsn.to_sqlx_url())
            .await
            .expect("连测试库失败");
        let row = sqlx::query("SELECT Gold FROM characters WHERE Id=?")
            .bind(id)
            .fetch_one(&mut conn)
            .await
            .expect("读 characters 失败");
        let gold: i64 = sqlx::Row::try_get(&row, "Gold").expect("Gold 列");
        assert_eq!(gold, 321, "成功路径必须真的落库");
        sqlx::query("DROP DATABASE IF EXISTS `mir2_test_savefail_ok`")
            .execute(&mut conn)
            .await
            .expect("清理测试库失败");
    }
}

#[cfg(test)]
mod db_fault_tests {
    //! 6000 面故障路径（LB-01 + LB-07 的 6000 侧）：
    //! - `DB_LOADHUMANRCD` 在 `acquire` 失败时必须回 oracle 的**降级成功帧**
    //!   （`1100 recog=1 series=1` + `HumDataInfo=null`），不得零回包；
    //! - 自动建档时 `characters_item`/`characters_bagitem` 的 INSERT 失败必须整次回滚
    //!   （oracle `CreateUseItem`/`CreateBagItem` 在 `AddRecord` 的 try 之外），而
    //!   `characters_storageitem` 的失败被吞并提交（它在 try 内）。
    //!
    //! 跑法（需本机 MySQL；各用例独立 `mir2_test_*` 库，自建自删）：
    //! `cargo test -p db-srv --lib db_fault_tests -- --ignored --nocapture`

    use super::{load_human_rcd, save_reply, store_human_rcd, DBR_LOADHUMANRCD, DBR_SAVEHUMANRCD};
    use crate::cache::CacheStore;
    use crate::testsupport as ts;
    use mir2_protocol::edcode;
    use mir2_protocol::frame::ServerDataPacket;
    use mir2_storage::playerdata::{
        CharacterDataInfo, LoadCharacterData, LoadPlayerDataPacket, MemPack, ServerRequestData,
        ServerRequestMessage,
    };
    use mir2_storage::LegacyDsn;
    use sqlx::Row;
    use std::sync::Arc;
    use tokio::sync::{mpsc, Mutex};

    const SESSION: i32 = 7001;

    fn info(name: &str) -> CharacterDataInfo {
        let mut v = CharacterDataInfo::csharp_new();
        v.header.set_name(Some(name.to_string()));
        if let Some(d) = v.data.as_mut() {
            d.chr_name = Some(name.to_string());
        }
        v
    }

    /// 拆 6B 头 + `ServerRequestData`，返回 `(query_id, 消息头, 业务体解码结果)`。
    fn parse_reply(wire: &[u8]) -> (i32, ServerRequestMessage, Option<Vec<u8>>) {
        let head =
            ServerDataPacket::from_bytes(&wire[..ServerDataPacket::SIZE]).expect("应答 6B 头非法");
        assert_eq!(
            head.packet_len as usize,
            wire.len() - ServerDataPacket::SIZE
        );
        let resp = ServerRequestData::from_bytes(&wire[ServerDataPacket::SIZE..])
            .expect("应答信封解析失败");
        let message = resp.message.as_ref().expect("应答缺 Message");
        let m =
            ServerRequestMessage::from_bytes(&edcode::decode(message)).expect("应答消息头解析失败");
        let body = resp.packet.as_ref().map(|p| edcode::decode(p));
        (resp.query_id, m, body)
    }

    async fn count_where(dsn: &LegacyDsn, table: &str, col: &str, value: &str) -> i64 {
        let mut c = ts::conn(dsn).await;
        let sql = format!("SELECT COUNT(*) AS n FROM {table} WHERE {col}=?");
        let row = sqlx::query(&sql)
            .bind(value)
            .fetch_one(&mut c)
            .await
            .unwrap_or_else(|e| panic!("统计 {table}.{col} 失败: {e}"));
        row.try_get("n").expect("COUNT 列")
    }

    async fn count_all(dsn: &LegacyDsn, table: &str) -> i64 {
        let mut c = ts::conn(dsn).await;
        let sql = format!("SELECT COUNT(*) AS n FROM {table}");
        let row = sqlx::query(&sql)
            .fetch_one(&mut c)
            .await
            .unwrap_or_else(|e| panic!("统计 {table} 失败: {e}"));
        row.try_get("n").expect("COUNT 列")
    }

    /// LB-01 主判据：`pool.close()`（MySQL 停机/重启时 acquire 失败）⇒ oracle 降级成功帧。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_loadfail_a（自建自删）"]
    async fn load_db_acquire_failure_answers_degraded_success_frame() {
        let dsn = ts::setup_db("mir2_test_loadfail_a").await;
        ts::insert_character(&dsn, "acct", "loadhero").await;
        let db = ts::open_db(&dsn).await;
        assert!(
            db.play_data_index_text("loadhero").await.is_some(),
            "内存索引必须命中（否则走 -3 分支）"
        );
        // 故障注入：关闭连接池 ⇒ 后续 `acquire` 返回 Err（评审更正：池占满不可达，
        // 真实触发是 MySQL 停机/重启）。
        db.pool.close().await;
        let db = Arc::new(db);

        let server = ts::test_server("loadfail_a", &dsn);
        server
            .login
            .lock()
            .await
            .add_session(b"acct".to_vec(), SESSION, Vec::new());
        let (tx, mut rx) = mpsc::unbounded_channel();
        let req = LoadCharacterData {
            account: Some("acct".to_string()),
            chr_name: Some("loadhero".to_string()),
            user_addr: Some("127.0.0.1".to_string()),
            session_id: SESSION,
        };
        load_human_rcd(&server, &db, &tx, 7, &req.to_bytes())
            .await
            .expect("故障路径不得上抛（旧实现 `?` 会冒到 conn_task 只记日志）");
        let frames = ts::take_frames(&mut rx);
        assert_eq!(frames.len(), 1, "必须有且只有一帧（旧实现零回包）");
        let (qid, m, packet) = parse_reply(&frames[0]);
        assert_eq!(qid, 7);
        assert_eq!(
            (m.ident, m.recog, m.param, m.tag, m.series),
            (DBR_LOADHUMANRCD, 1, 0, 0, 1),
            "oracle `DataService.cs:190-199`：会话已找到时即使 Get 失败也回成功帧"
        );
        let body = LoadPlayerDataPacket::from_bytes(&packet.expect("成功帧必须带业务体"))
            .expect("LoadPlayerDataPacket 解析失败");
        assert_eq!(body.hum_data_info, None, "oracle 同场景 HumDataInfo=null");
        let expected_name = String::from_utf8(edcode::encode(b"loadhero")).unwrap();
        assert_eq!(body.chr_name.as_deref(), Some(expected_name.as_str()));
        println!("[golden] DBR_LOADHUMANRCD degraded frame hex = {}", {
            use std::fmt::Write as _;
            let mut s = String::new();
            for b in &frames[0] {
                let _ = write!(s, "{b:02x}");
            }
            s
        });
        ts::drop_db(&dsn).await;
    }

    /// **复验 F1 主判据**：降级 1100 帧的 `ChrName` 是 GB2312 字节（oracle `DataService.cs:192`
    /// 的 `HUtil32.GetBytes`），**与 MySQL 可用性无关**；旧实现走 `db.gbk_bytes`，`pool.close()`
    /// 后回退 UTF-8 ⇒ 非 ASCII 名字逐字节不等。
    ///
    /// ASCII 反向对照是上一条用例（`loadhero`，同样 `pool.close()`）。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_loadfail_gbk（自建自删）"]
    async fn load_degraded_frame_chr_name_is_gb2312_not_utf8() {
        let dsn = ts::setup_db("mir2_test_loadfail_gbk").await;
        let name = "测试";
        ts::insert_character(&dsn, "acct", name).await;
        let db = ts::open_db(&dsn).await;
        assert!(
            db.play_data_index_text(name).await.is_some(),
            "内存索引必须命中（否则走 -3 分支）"
        );
        db.pool.close().await;
        let db = Arc::new(db);

        let server = ts::test_server("loadfail_gbk", &dsn);
        server
            .login
            .lock()
            .await
            .add_session(b"acct".to_vec(), SESSION, Vec::new());
        let (tx, mut rx) = mpsc::unbounded_channel();
        let req = LoadCharacterData {
            account: Some("acct".to_string()),
            chr_name: Some(name.to_string()),
            user_addr: Some("127.0.0.1".to_string()),
            session_id: SESSION,
        };
        load_human_rcd(&server, &db, &tx, 9, &req.to_bytes())
            .await
            .expect("DB 停机不得上抛");
        let frames = ts::take_frames(&mut rx);
        assert_eq!(frames.len(), 1, "必须有且只有一帧");
        let (qid, m, packet) = parse_reply(&frames[0]);
        assert_eq!(qid, 9);
        assert_eq!(
            (m.ident, m.recog, m.param, m.tag, m.series),
            (DBR_LOADHUMANRCD, 1, 0, 0, 1),
            "oracle `DataService.cs:190-199`：会话已找到时降级成功帧"
        );
        let body = LoadPlayerDataPacket::from_bytes(&packet.expect("成功帧必须带业务体"))
            .expect("LoadPlayerDataPacket 解析失败");
        assert_eq!(body.hum_data_info, None, "oracle 同场景 HumDataInfo=null");

        // 期望：`EDCode.EncodeString("测试")`，其中 `HUtil32.GetBytes` = GB2312。
        let gbk = [0xB2u8, 0xE2, 0xCA, 0xD4];
        assert_eq!(crate::gbk::encode(name), gbk, "本地编码口径 = GB2312");
        let expected = String::from_utf8(edcode::encode(&gbk)).unwrap();
        assert_eq!(body.chr_name.as_deref(), Some(expected.as_str()));

        // 反向牙：旧实现的 UTF-8 回退字节与期望**不同**（本断言让「改回 UTF-8」必红）。
        let utf8_fallback = String::from_utf8(edcode::encode(name.as_bytes())).unwrap();
        assert_ne!(expected, utf8_fallback, "GBK 与 UTF-8 字节必须可区分");
        ts::drop_db(&dsn).await;
    }

    /// LB-01 反向子断言：会话未命中时仍回 `1100 recog=-1`（不得把失败帧也改成成功帧）。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_loadfail_b（自建自删）"]
    async fn load_session_miss_still_answers_negative_code() {
        let dsn = ts::setup_db("mir2_test_loadfail_b").await;
        ts::insert_character(&dsn, "acct", "loadhero").await;
        let db = Arc::new(ts::open_db(&dsn).await);
        let server = ts::test_server("loadfail_b", &dsn);
        // 不推会话 ⇒ `CheckSessionLoadRcd` 未命中。
        let (tx, mut rx) = mpsc::unbounded_channel();
        let req = LoadCharacterData {
            account: Some("acct".to_string()),
            chr_name: Some("loadhero".to_string()),
            user_addr: Some("127.0.0.1".to_string()),
            session_id: SESSION,
        };
        load_human_rcd(&server, &db, &tx, 8, &req.to_bytes())
            .await
            .expect("会话未命中不得上抛");
        let frames = ts::take_frames(&mut rx);
        assert_eq!(frames.len(), 1);
        let (qid, m, packet) = parse_reply(&frames[0]);
        assert_eq!(qid, 8);
        assert_eq!(
            (m.ident, m.recog, m.series),
            (DBR_LOADHUMANRCD, -1, 0),
            "未命中会话 ⇒ nCheckCode=-1 的失败帧"
        );
        assert_eq!(packet.map_or(0, |p| p.len()), 0, "失败帧不得带业务体");
        ts::drop_db(&dsn).await;
    }

    /// LB-07（6000 侧）：自动建档的 `characters_item` 第 5 条 INSERT 失败 ⇒ 整次建角回滚。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_4k_item（自建自删）"]
    async fn save_auto_create_item_insert_failure_rolls_back_character() {
        let dsn = ts::setup_db("mir2_test_4k_item").await;
        ts::fail_insert_trigger(&dsn, "trg_item_fail", "characters_item", 4).await;
        let db = Arc::new(ts::open_db(&dsn).await);
        let cache = Arc::new(Mutex::new(CacheStore::default()));
        let name = "k6itemhero";
        let bo21 = store_human_rcd(&db, &cache, name, &info(name)).await;
        assert!(bo21, "建角失败 ⇒ 索引仍缺失 ⇒ DBR_LOADHUMANRCD recog=0");
        let m = save_reply(bo21);
        assert_eq!((m.ident, m.recog), (DBR_LOADHUMANRCD, 0));
        assert_eq!(
            count_where(&dsn, "characters", "ChrName", name).await,
            0,
            "oracle：CreateUseItem 在 try 外 ⇒ characters 行一起回滚"
        );
        assert_eq!(count_all(&dsn, "characters_item").await, 0);
        assert!(
            db.play_data_index_text(name).await.is_none(),
            "回滚后不得写内存索引"
        );
        ts::drop_db(&dsn).await;
    }

    /// LB-07 反向子断言：`characters_storageitem` 的 INSERT 失败被吞并照常提交。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_4k_storage（自建自删）"]
    async fn save_auto_create_storage_insert_failure_is_swallowed() {
        let dsn = ts::setup_db("mir2_test_4k_storage").await;
        ts::fail_insert_trigger(&dsn, "trg_storage_fail", "characters_storageitem", -1).await;
        let db = Arc::new(ts::open_db(&dsn).await);
        let cache = Arc::new(Mutex::new(CacheStore::default()));
        let name = "k6storhero";
        let bo21 = store_human_rcd(&db, &cache, name, &info(name)).await;
        assert!(!bo21, "CreateStorageItem 在 try 内 ⇒ 吞错、照常回存档成功");
        let m = save_reply(bo21);
        assert_eq!((m.ident, m.recog), (DBR_SAVEHUMANRCD, 1));
        assert_eq!(
            count_where(&dsn, "characters", "ChrName", name).await,
            1,
            "主表必须提交"
        );
        assert_eq!(count_all(&dsn, "characters_storageitem").await, 0);
        assert_eq!(
            count_all(&dsn, "characters_item").await,
            13,
            "item 表不受 storage 失败影响"
        );
        ts::drop_db(&dsn).await;
    }
}

#[cfg(test)]
mod bind_addr_teeth {
    use super::*;

    /// A2（卡 `openmir2-login-srv-bind-addr`）：parity 钉死牙——6000 数据面监听**跟随
    /// conf `ServerAddr` 字面绑定**（与 C# DBSvr 同语义；生产实况 conf=127.0.0.1 ⇒
    /// 监听 127.0.0.1:6000）。防误改 0.0.0.0 或改绑他址。
    #[tokio::test]
    async fn a2_bind_follows_conf_addr_csharp_parity() {
        let l = bind_data_listener("127.0.0.1", 0)
            .await
            .expect("bind 必须成功");
        assert_eq!(
            l.local_addr().unwrap().ip().to_string(),
            "127.0.0.1",
            "6000 数据面监听必须按 conf ServerAddr 字面绑定（C# parity）"
        );
    }
}

#[cfg(test)]
mod priority_tests {
    #![allow(clippy::similar_names)]
    use super::*;
    use crate::db6000probe;
    use crate::sched::{self, PriorityStats, QUEUE_MAX_BYTES};
    use std::collections::{HashMap, HashSet};
    use std::pin::Pin;
    use std::sync::PoisonError;
    use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};
    use tokio::sync::Semaphore;

    fn lock<T>(m: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn build_request(qid: i32, ident: u16, body: &[u8]) -> ServerRequestData {
        let message = edcode::encode(&ServerRequestMessage::new(ident, 0, 0, 0, 0).to_bytes());
        let packet = edcode::encode(body);
        let len = message.len() + packet.len() + ServerDataPacket::SIZE;
        let check = make_long(
            low16(qid ^ CHECK_XOR),
            u16::try_from(len).unwrap_or(u16::MAX),
        );
        let sign = edcode::encode(&check.to_le_bytes());
        ServerRequestData {
            query_id: qid,
            message: Some(message),
            packet: Some(packet),
            sign: Some(sign),
        }
    }

    fn wire_frame(request: &ServerRequestData) -> Vec<u8> {
        let body = request.to_bytes();
        let header = ServerDataPacket {
            packet_code: PacketCode,
            packet_len: u16::try_from(body.len()).unwrap(),
        };
        let mut wire = header.to_bytes().to_vec();
        wire.extend_from_slice(&body);
        wire
    }

    fn raw_frame(packet_code: u32, body: &[u8]) -> Vec<u8> {
        let header = ServerDataPacket {
            packet_code,
            packet_len: u16::try_from(body.len()).unwrap(),
        };
        let mut wire = header.to_bytes().to_vec();
        wire.extend_from_slice(body);
        wire
    }

    fn load_body(account: Option<&str>, chr: Option<&str>) -> Vec<u8> {
        LoadCharacterData {
            account: account.map(str::to_string),
            chr_name: chr.map(str::to_string),
            user_addr: Some("127.0.0.1".to_string()),
            session_id: 1,
        }
        .to_bytes()
    }

    fn save_body(account: Option<&str>, chr: Option<&str>) -> Vec<u8> {
        SaveCharacterData {
            account: account.map(str::to_string),
            chr_name: chr.map(str::to_string),
            character_data: None,
        }
        .to_bytes()
    }

    fn load_req(qid: i32, account: Option<&str>, chr: Option<&str>) -> ServerRequestData {
        build_request(qid, DB_LOADHUMANRCD, &load_body(account, chr))
    }

    fn load_frame(qid: i32, account: Option<&str>, chr: Option<&str>) -> Vec<u8> {
        wire_frame(&load_req(qid, account, chr))
    }

    fn save_frame(qid: i32, account: Option<&str>, chr: Option<&str>) -> Vec<u8> {
        wire_frame(&build_request(
            qid,
            DB_SAVEHUMANRCD,
            &save_body(account, chr),
        ))
    }

    fn manual_reply_wire(qid: i32) -> Vec<u8> {
        let ident = 1100u16.saturating_add(u16::try_from(qid.unsigned_abs() % 7).unwrap());
        let recog = qid.rem_euclid(9);
        let msg = ServerRequestMessage::new(ident, recog, 0, 0, 0);
        let message = edcode::encode(&msg.to_bytes());
        let resp = if qid % 2 == 0 {
            let check = make_long(
                low16(qid ^ CHECK_XOR),
                u16::try_from(message.len() + ServerDataPacket::SIZE).unwrap_or(u16::MAX),
            );
            ServerRequestData {
                query_id: qid,
                message: Some(message),
                packet: Some(Vec::new()),
                sign: Some(edcode::encode(&check.to_le_bytes())),
            }
        } else {
            let packet = edcode::encode(format!("body-{qid}").as_bytes());
            let len = message.len() + packet.len() + ServerDataPacket::SIZE;
            let check = make_long(
                low16(qid ^ CHECK_XOR),
                u16::try_from(len).unwrap_or(u16::MAX),
            );
            ServerRequestData {
                query_id: qid,
                message: Some(message),
                packet: Some(packet),
                sign: Some(edcode::encode(&check.to_le_bytes())),
            }
        };
        let body = resp.to_bytes();
        let header = ServerDataPacket {
            packet_code: PacketCode,
            packet_len: u16::try_from(body.len()).unwrap(),
        };
        let mut wire = header.to_bytes().to_vec();
        wire.extend_from_slice(&body);
        wire
    }

    fn parse_one_wire(wire: &[u8]) -> (i32, Vec<u8>) {
        let pkt = ServerDataPacket::from_bytes(&wire[..ServerDataPacket::SIZE]).unwrap();
        assert_eq!(pkt.packet_code, PacketCode);
        let end = ServerDataPacket::SIZE + usize::from(pkt.packet_len);
        let resp = ServerRequestData::from_bytes(&wire[ServerDataPacket::SIZE..end]).unwrap();
        (resp.query_id, wire.to_vec())
    }

    async fn read_wire_frames<R: AsyncRead + Unpin>(mut r: R) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        loop {
            let mut head = [0u8; ServerDataPacket::SIZE];
            if r.read_exact(&mut head).await.is_err() {
                break;
            }
            let Some(pkt) = ServerDataPacket::from_bytes(&head) else {
                break;
            };
            let mut body = vec![0u8; usize::from(pkt.packet_len)];
            if r.read_exact(&mut body).await.is_err() {
                break;
            }
            let mut wire = head.to_vec();
            wire.extend_from_slice(&body);
            out.push(wire);
        }
        out
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum MockEvent {
        Start(i32),
        Finish(i32),
    }

    struct JobGate {
        entered: Arc<Semaphore>,
        release: Arc<Semaphore>,
    }

    impl JobGate {
        fn new() -> Self {
            Self {
                entered: Arc::new(Semaphore::new(0)),
                release: Arc::new(Semaphore::new(0)),
            }
        }

        async fn wait_entered(&self) {
            self.entered.acquire().await.expect("gate entered").forget();
        }

        fn release(&self) {
            self.release.add_permits(1);
        }
    }

    #[derive(Default)]
    struct MockState {
        events: StdMutex<Vec<MockEvent>>,
        gates: StdMutex<HashMap<i32, Arc<JobGate>>>,
        sleeps: StdMutex<HashMap<i32, u64>>,
        err_qids: StdMutex<HashSet<i32>>,
        silent_qids: StdMutex<HashSet<i32>>,
        close_qids: StdMutex<HashSet<i32>>,
        big_replies: StdMutex<HashMap<i32, (usize, usize)>>,
    }

    impl MockState {
        fn add_gate(&self, qid: i32) -> Arc<JobGate> {
            let gate = Arc::new(JobGate::new());
            lock(&self.gates).insert(qid, Arc::clone(&gate));
            gate
        }

        fn events(&self) -> Vec<MockEvent> {
            lock(&self.events).clone()
        }
    }

    fn record_event(state: &MockState, ev: MockEvent) {
        lock(&state.events).push(ev);
    }

    async fn wait_event(state: &MockState, want: &MockEvent, limit: Duration) {
        let deadline = Instant::now() + limit;
        loop {
            if state.events().contains(want) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timeout waiting for {want:?}; events={:?}",
                state.events()
            );
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    fn simulate_probe_context(request: &ServerRequestData) {
        if let RequestDecision::Dispatch {
            message, s_data, ..
        } = classify_request(request)
        {
            db6000probe::set_ident(message.ident);
            match message.ident {
                x if x == DB_LOADHUMANRCD => {
                    if let Ok(d) = LoadCharacterData::from_bytes(&s_data) {
                        db6000probe::set_chr(d.chr_name.as_deref().unwrap_or(""));
                    }
                }
                x if x == DB_SAVEHUMANRCD || x == DB_SAVEHUMANRCDEX => {
                    if let Ok(d) = SaveCharacterData::from_bytes(&s_data) {
                        db6000probe::set_chr(d.chr_name.as_deref().unwrap_or(""));
                    }
                }
                _ => {}
            }
        }
    }

    type BoxProcFuture = Pin<Box<dyn Future<Output = Result<ConnAction>> + Send>>;

    fn mock_process(
        state: Arc<MockState>,
    ) -> impl Fn(ServerRequestData, mpsc::UnboundedSender<Vec<u8>>) -> BoxProcFuture
           + Send
           + Sync
           + 'static {
        move |request, tx| {
            let state = Arc::clone(&state);
            Box::pin(async move {
                let qid = request.query_id;
                record_event(&state, MockEvent::Start(qid));
                let gate = lock(&state.gates).get(&qid).cloned();
                if let Some(gate) = gate {
                    gate.entered.add_permits(1);
                    let permit = gate.release.acquire().await.expect("gate release");
                    permit.forget();
                }
                let sleep_ms = lock(&state.sleeps).get(&qid).copied().unwrap_or(0);
                if sleep_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(sleep_ms)).await;
                }
                if lock(&state.err_qids).contains(&qid) {
                    record_event(&state, MockEvent::Finish(qid));
                    return Err(anyhow::anyhow!("mock err {qid}"));
                }
                if lock(&state.close_qids).contains(&qid) {
                    record_event(&state, MockEvent::Finish(qid));
                    return Ok(ConnAction::Close);
                }
                if lock(&state.silent_qids).contains(&qid) {
                    record_event(&state, MockEvent::Finish(qid));
                    return Ok(ConnAction::Continue);
                }
                simulate_probe_context(&request);
                let big = lock(&state.big_replies).get(&qid).copied();
                if let Some((size, count)) = big {
                    for _ in 0..count {
                        send_message(&tx, &vec![b'x'; size]);
                    }
                    record_event(&state, MockEvent::Finish(qid));
                    return Ok(ConnAction::Continue);
                }
                let ident = 1100u16.saturating_add(u16::try_from(qid.unsigned_abs() % 7).unwrap());
                let recog = qid.rem_euclid(9);
                let msg = ServerRequestMessage::new(ident, recog, 0, 0, 0);
                if qid % 2 == 0 {
                    send_request_plain(&tx, qid, msg);
                } else {
                    send_request_bytes(&tx, qid, msg, format!("body-{qid}").as_bytes());
                }
                record_event(&state, MockEvent::Finish(qid));
                Ok(ConnAction::Continue)
            })
        }
    }

    async fn serial_mock_run(frames: &[Vec<u8>], state: Arc<MockState>) -> Vec<(i32, Vec<u8>)> {
        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let process_fn = mock_process(Arc::clone(&state));
        let mut out = Vec::new();
        for frame in frames {
            let pkt = ServerDataPacket::from_bytes(&frame[..ServerDataPacket::SIZE]).unwrap();
            let body = &frame
                [ServerDataPacket::SIZE..ServerDataPacket::SIZE + usize::from(pkt.packet_len)];
            if pkt.packet_code != PacketCode {
                continue;
            }
            let Ok(req) = ServerRequestData::from_bytes(body) else {
                continue;
            };
            let outcome = process_fn(req, tx.clone()).await;
            while let Ok(w) = rx.try_recv() {
                out.push(parse_one_wire(&w));
            }
            if matches!(outcome, Ok(ConnAction::Close)) {
                break;
            }
        }
        while let Ok(w) = rx.try_recv() {
            out.push(parse_one_wire(&w));
        }
        out
    }

    fn assert_stats_conserved(st: &PriorityStats) {
        assert_eq!(
            st.dispatched_total,
            st.completed_total + st.process_err_total,
            "dispatched = completed + process_err: {st:?}"
        );
        assert_eq!(
            st.dispatched_total,
            st.high_dispatched_total + st.low_dispatched_total,
            "dispatched = high + low: {st:?}"
        );
        assert_eq!(
            st.enqueued_total,
            st.dispatched_total + st.aborted_total + st.queued_current + st.in_flight_current,
            "enqueued = dispatched + aborted + queued + inflight: {st:?}"
        );
    }

    struct CoreRun {
        stats: PriorityStats,
        replies: Vec<(i32, Vec<u8>)>,
        events: Vec<MockEvent>,
    }

    async fn run_core_frames_with(
        frames: Vec<Vec<u8>>,
        state: Arc<MockState>,
        timeouts: PriorityTimeouts,
        record_global: bool,
    ) -> CoreRun {
        let (client, server) = duplex(64 * 1024);
        let (mut cr, mut cw) = tokio::io::split(client);
        let (rd, wr) = tokio::io::split(server);
        let process_fn = mock_process(Arc::clone(&state));
        let core = tokio::spawn(priority_conn_core(
            rd,
            wr,
            77,
            process_fn,
            || 0u64,
            record_global,
            timeouts,
        ));
        let send = tokio::spawn(async move {
            for f in frames {
                cw.write_all(&f).await.unwrap();
            }
            cw.shutdown().await.unwrap();
        });
        let reader = tokio::spawn(async move {
            read_wire_frames(&mut cr)
                .await
                .into_iter()
                .map(|w| parse_one_wire(&w))
                .collect::<Vec<_>>()
        });
        let stats = tokio::time::timeout(Duration::from_secs(5), core)
            .await
            .expect("core timeout")
            .expect("core join");
        send.await.unwrap();
        let replies = tokio::time::timeout(Duration::from_secs(5), reader)
            .await
            .expect("reader timeout")
            .expect("reader join");
        CoreRun {
            stats,
            replies,
            events: state.events(),
        }
    }

    async fn run_core_frames(frames: Vec<Vec<u8>>) -> CoreRun {
        let state = Arc::new(MockState::default());
        run_core_frames_with(frames, state, PriorityTimeouts::default(), false).await
    }

    #[test]
    fn priority_gate_literal_one_only_and_constants() {
        assert!(priority_gate_from(Some(OsStr::new("1"))));
        for bad in [" 1 ", "0", "true", "yes", "on", "", "2", "1x"] {
            assert!(
                !priority_gate_from(Some(OsStr::new(bad))),
                "{bad:?} 必须 off"
            );
        }
        assert!(!priority_gate_from(None));
        assert_eq!(CONN_SHUTDOWN_DRAIN_TIMEOUT_MS, 5_000);
        assert_eq!(WRITER_FLUSH_TIMEOUT_MS, 2_000);
        let t = PriorityTimeouts::default();
        assert_eq!(t.drain, Duration::from_millis(5_000));
        assert_eq!(t.writer_flush, Duration::from_millis(2_000));
        set_priority_gate_for_tests(Some(true));
        assert!(priority_enabled());
        set_priority_gate_for_tests(Some(false));
        assert!(!priority_enabled());
        set_priority_gate_for_tests(None);
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn classify_preview_and_envelope_match_oracle_branches() {
        // Missing Message：Continue 无回包；预览 Other low 无键。
        let missing = ServerRequestData {
            query_id: 2,
            message: None,
            packet: None,
            sign: None,
        };
        assert_eq!(classify_request(&missing), RequestDecision::MissingMessage);
        let p = preview_request(&missing, None);
        assert_eq!(p.class, JobClass::Other);
        assert_eq!(p.keys, OrderKeys::default());
        assert!(!p.terminal_close);
        let (tx, mut rx) = mpsc::unbounded_channel();
        assert!(matches!(
            process_envelope(&tx, &missing),
            EnvelopeStep::Done(ConnAction::Continue)
        ));
        assert!(rx.try_recv().is_err());

        // 坏 Message 头：Continue 无回包；预览 Other。
        let bad = ServerRequestData {
            query_id: 3,
            message: Some(Vec::new()),
            packet: None,
            sign: None,
        };
        assert_eq!(classify_request(&bad), RequestDecision::BadMessageHeader);
        assert_eq!(preview_request(&bad, None).class, JobClass::Other);
        assert!(matches!(
            process_envelope(&tx, &bad),
            EnvelopeStep::Done(ConnAction::Continue)
        ));
        assert!(rx.try_recv().is_err());

        // 包长不足/queryId 非法 ⇒ FailReply：回 DBR_FAIL 且 Continue。
        let mut fail_req = load_req(0, Some("A"), Some("C"));
        fail_req.query_id = 0;
        assert_eq!(
            classify_request(&fail_req),
            RequestDecision::FailReply { query_id: 0 }
        );
        assert_eq!(preview_request(&fail_req, None).class, JobClass::Other);
        assert!(matches!(
            process_envelope(&tx, &fail_req),
            EnvelopeStep::Done(ConnAction::Continue)
        ));
        let wire = rx.try_recv().expect("DBR_FAIL 回包");
        let (qid, msg) = {
            let pkt = ServerDataPacket::from_bytes(&wire[..ServerDataPacket::SIZE]).unwrap();
            let resp = ServerRequestData::from_bytes(
                &wire[ServerDataPacket::SIZE..ServerDataPacket::SIZE + usize::from(pkt.packet_len)],
            )
            .unwrap();
            let m =
                ServerRequestMessage::from_bytes(&edcode::decode(resp.message.as_ref().unwrap()))
                    .unwrap();
            (resp.query_id, m)
        };
        assert_eq!(qid, 0);
        assert_eq!(msg.ident, DBR_FAIL);
        assert_eq!(msg.recog, 0);
        assert!(rx.try_recv().is_err());

        // 坏签名 ⇒ Close（无回包），预览 terminal_close=true。
        let mut bad_sign = load_req(41, Some("A"), Some("C"));
        bad_sign.sign = Some(edcode::encode(&[0u8; 4]));
        assert_eq!(
            classify_request(&bad_sign),
            RequestDecision::CloseBadSign { query_id: 41 }
        );
        let p = preview_request(&bad_sign, None);
        assert!(p.terminal_close);
        assert_eq!(p.class, JobClass::Other);
        assert_eq!(p.keys, OrderKeys::default());
        assert!(matches!(
            process_envelope(&tx, &bad_sign),
            EnvelopeStep::Done(ConnAction::Close)
        ));
        assert!(rx.try_recv().is_err());

        // Dispatch Load：预览提取 account/chr 并 ascii lowercase 折叠。
        let load = load_req(5, Some("AlPhA"), Some("HeroX"));
        let p = preview_request(&load, None);
        assert_eq!(p.class, JobClass::Load);
        assert_eq!(p.keys.account.as_deref(), Some("alpha"));
        assert_eq!(p.keys.chr.as_deref(), Some("herox"));
        assert!(!p.terminal_close);
        match process_envelope(&tx, &load) {
            EnvelopeStep::Dispatch {
                query_id, message, ..
            } => {
                assert_eq!(query_id, 5);
                assert_eq!(message.ident, DB_LOADHUMANRCD);
            }
            EnvelopeStep::Done(_) => panic!("Load 应为 Dispatch"),
        }
        assert!(rx.try_recv().is_err());

        // Save / SaveEx：class Save，键来自 account/chr_name（不串字段）。
        let save = build_request(6, DB_SAVEHUMANRCD, &save_body(Some("AcctS"), Some("ChrS")));
        let p = preview_request(&save, None);
        assert_eq!(p.class, JobClass::Save);
        assert_eq!(p.keys.account.as_deref(), Some("accts"));
        assert_eq!(p.keys.chr.as_deref(), Some("chrs"));
        let saveex = build_request(
            7,
            DB_SAVEHUMANRCDEX,
            &save_body(Some("AcctE"), Some("ChrE")),
        );
        let p = preview_request(&saveex, None);
        assert_eq!(p.class, JobClass::Save);
        assert_eq!(p.keys.account.as_deref(), Some("accte"));
        assert_eq!(p.keys.chr.as_deref(), Some("chre"));

        // 未知 ident ⇒ Other low，无键。
        let unknown = build_request(8, 999, &load_body(Some("A"), Some("C")));
        let p = preview_request(&unknown, None);
        assert_eq!(p.class, JobClass::Other);
        assert_eq!(p.keys, OrderKeys::default());

        // 解析体失败/空串/单字段：class 保留，key 缺失/仅有效单键。
        let bad_body = build_request(9, DB_LOADHUMANRCD, &[0xFF, 0x00, 0xFF]);
        assert!(
            LoadCharacterData::from_bytes(&edcode::decode(bad_body.packet.as_ref().unwrap()))
                .is_err()
        );
        let p = preview_request(&bad_body, None);
        assert_eq!(p.class, JobClass::Load);
        assert_eq!(p.keys, OrderKeys::default());
        let empty = load_req(10, Some(""), Some(""));
        let p = preview_request(&empty, None);
        assert_eq!(p.class, JobClass::Load);
        assert_eq!(p.keys, OrderKeys::default());
        let only_acct = load_req(11, Some("OnlyA"), Some(""));
        let p = preview_request(&only_acct, None);
        assert_eq!(p.keys.account.as_deref(), Some("onlya"));
        assert_eq!(p.keys.chr, None);
        let only_chr = load_req(12, Some(""), Some("OnlyC"));
        let p = preview_request(&only_chr, None);
        assert_eq!(p.keys.account, None);
        assert_eq!(p.keys.chr.as_deref(), Some("onlyc"));
        let save_bad = build_request(13, DB_SAVEHUMANRCD, &[0xFF, 0x00, 0xFF]);
        assert!(
            SaveCharacterData::from_bytes(&edcode::decode(save_bad.packet.as_ref().unwrap()))
                .is_err()
        );
        let p = preview_request(&save_bad, None);
        assert_eq!(p.class, JobClass::Save);
        assert_eq!(p.keys, OrderKeys::default());
    }

    #[tokio::test]
    async fn priority_load_overtakes_queued_save_cross_key_and_replies_fifo() {
        let state = Arc::new(MockState::default());
        lock(&state.sleeps).insert(1, 80);
        let frames = vec![
            load_frame(1, Some("block"), Some("block")),
            save_frame(10, Some("s1"), Some("c1")),
            load_frame(11, Some("l1"), Some("c2")),
            load_frame(12, Some("l2"), Some("c3")),
        ];
        let run = run_core_frames_with(
            frames,
            Arc::clone(&state),
            PriorityTimeouts::default(),
            false,
        )
        .await;
        let starts: Vec<i32> = run
            .events
            .iter()
            .filter_map(|e| match e {
                MockEvent::Start(q) => Some(*q),
                MockEvent::Finish(_) => None,
            })
            .collect();
        assert_eq!(starts[0], 1);
        let pos10 = starts.iter().position(|q| *q == 10).unwrap();
        let pos11 = starts.iter().position(|q| *q == 11).unwrap();
        let pos12 = starts.iter().position(|q| *q == 12).unwrap();
        assert!(pos11 < pos10, "Load 必须越过低队列 save: {starts:?}");
        assert!(pos12 < pos10, "Load 必须越过低队列 save: {starts:?}");
        assert_eq!(run.replies.len(), 4);
        let map: HashMap<i32, Vec<u8>> = run.replies.into_iter().collect();
        for qid in [1, 10, 11, 12] {
            assert_eq!(map[&qid], manual_reply_wire(qid), "qid {qid} 回包逐字节");
        }
        assert_eq!(run.stats.enqueued_total, 4);
        assert_eq!(run.stats.completed_total, 4);
        assert_eq!(run.stats.aborted_total, 0);
        assert_stats_conserved(&run.stats);
    }

    #[tokio::test]
    async fn priority_reply_bytes_and_serial_baseline_match() {
        let mut frames = Vec::new();
        let mut qids = Vec::new();
        for i in 0..24 {
            let qid = 100 + i;
            qids.push(qid);
            let frame = if i % 2 == 0 {
                load_frame(qid, Some(&format!("acct{i}")), Some(&format!("chr{i}")))
            } else {
                save_frame(qid, Some(&format!("acct{i}")), Some(&format!("chr{i}")))
            };
            frames.push(frame);
        }
        let run = run_core_frames(frames.clone()).await;
        assert_eq!(run.stats.enqueued_total, 24);
        assert_eq!(run.stats.completed_total, 24);
        assert_eq!(run.stats.process_err_total, 0);
        assert_eq!(run.stats.aborted_total, 0);
        assert_eq!(run.stats.queued_current, 0);
        assert_eq!(run.stats.in_flight_current, 0);
        assert_stats_conserved(&run.stats);
        assert_eq!(run.replies.len(), qids.len(), "每帧恰 1 个回包");
        let mut seen = HashSet::new();
        for (qid, wire) in &run.replies {
            assert!(seen.insert(*qid), "qid {qid} 不得重复回包");
            assert_eq!(wire, &manual_reply_wire(*qid), "qid {qid} 回包逐字节");
        }
        assert_eq!(seen, qids.iter().copied().collect::<HashSet<_>>());
        for q in &qids {
            assert_eq!(
                run.events
                    .iter()
                    .filter(|e| **e == MockEvent::Start(*q))
                    .count(),
                1
            );
            assert_eq!(
                run.events
                    .iter()
                    .filter(|e| **e == MockEvent::Finish(*q))
                    .count(),
                1
            );
        }
        let serial_state = Arc::new(MockState::default());
        let serial = serial_mock_run(&frames, serial_state).await;
        let serial_map: HashMap<i32, Vec<u8>> = serial.into_iter().collect();
        let priority_map: HashMap<i32, Vec<u8>> = run.replies.into_iter().collect();
        assert_eq!(priority_map, serial_map, "按 qid 对齐回包逐字节 = 串行基线");
    }

    #[test]
    fn off_path_gate_and_serial_loop_static() {
        let src = include_str!("data.rs");
        let gate_start = src.find("async fn conn_task(server").unwrap();
        let serial_start = src.find("async fn conn_task_serial(").unwrap();
        let gate_src = &src[gate_start..serial_start];
        assert!(gate_src.contains("if priority_enabled()"));
        assert!(gate_src.contains("conn_task_priority(server, db, sock, peer).await"));
        assert!(gate_src.contains("conn_task_serial(server, db, sock, peer).await"));
        let serial_end = serial_start
            + src[serial_start..]
                .find("\n/// 请求判定结果")
                .expect("serial region end marker");
        let serial = &src[serial_start..serial_end];
        assert!(serial
            .contains("let t_read_done = db6000probe::active().then(std::time::Instant::now);"));
        assert!(serial.contains("process(&server, &db, &tx, &request).await"));
        assert!(serial.contains("writer.abort();"));
        assert!(!serial.contains("priority_conn_core"));
        assert!(!serial.contains("Scheduler"));
        assert!(!serial.contains("enqueue_with_backpressure"));
    }

    #[tokio::test]
    async fn reader_bad_packet_code_body_half_frame_not_enqueued_no_reply() {
        let state = Arc::new(MockState::default());
        let valid_a = load_frame(80, Some("R"), Some("RA"));
        let bad_code_req = load_req(85, Some("R"), Some("RBad"));
        let bad_code = raw_frame(PacketCode ^ 1, &bad_code_req.to_bytes());
        let bad_body = b"not-a-memorypack-request";
        assert!(ServerRequestData::from_bytes(bad_body).is_err());
        let bad_body_frame = raw_frame(PacketCode, bad_body);
        let valid_b = load_frame(81, Some("R"), Some("RB"));
        let half = load_frame(86, Some("R"), Some("RHalf"));
        let half = &half[..ServerDataPacket::SIZE + 5];
        let mut bytes = Vec::new();
        for f in [
            &valid_a,
            &bad_code,
            &bad_body_frame,
            &valid_b,
            &half.to_vec(),
        ] {
            bytes.extend_from_slice(f);
        }
        let (client, server) = duplex(64 * 1024);
        let (mut cr, mut cw) = tokio::io::split(client);
        let (rd, wr) = tokio::io::split(server);
        let process_fn = mock_process(Arc::clone(&state));
        let core = tokio::spawn(priority_conn_core(
            rd,
            wr,
            77,
            process_fn,
            || 0u64,
            false,
            PriorityTimeouts::default(),
        ));
        cw.write_all(&bytes).await.unwrap();
        cw.shutdown().await.unwrap();
        let reader = tokio::spawn(async move {
            read_wire_frames(&mut cr)
                .await
                .into_iter()
                .map(|w| parse_one_wire(&w))
                .collect::<Vec<_>>()
        });
        let stats = tokio::time::timeout(Duration::from_secs(3), core)
            .await
            .expect("bad frames must not hang")
            .expect("join");
        let replies = reader.await.unwrap();
        assert_eq!(
            replies.iter().map(|(q, _)| *q).collect::<Vec<_>>(),
            vec![80, 81],
            "packet_code 不符/解析失败/半包不得入队或回包，且其后有效帧继续处理"
        );
        assert_eq!(replies[0].1, manual_reply_wire(80));
        assert_eq!(replies[1].1, manual_reply_wire(81));
        assert_eq!(
            state.events(),
            vec![
                MockEvent::Start(80),
                MockEvent::Finish(80),
                MockEvent::Start(81),
                MockEvent::Finish(81)
            ],
            "坏帧不得进入 process"
        );
        assert_eq!(stats.enqueued_total, 2);
        assert_eq!(stats.completed_total, 2);
        assert_eq!(stats.aborted_total, 0);
        assert_stats_conserved(&stats);
    }

    #[tokio::test]
    async fn same_account_inflight_barrier_and_reply_order() {
        let state = Arc::new(MockState::default());
        let gate = state.add_gate(10);
        let (client, server) = duplex(64 * 1024);
        let (mut cr, mut cw) = tokio::io::split(client);
        let (rd, wr) = tokio::io::split(server);
        let process_fn = mock_process(Arc::clone(&state));
        let core = tokio::spawn(priority_conn_core(
            rd,
            wr,
            77,
            process_fn,
            || 0u64,
            false,
            PriorityTimeouts::default(),
        ));
        cw.write_all(&save_frame(10, Some("AcctX"), Some("Hero1")))
            .await
            .unwrap();
        wait_event(&state, &MockEvent::Start(10), Duration::from_secs(2)).await;
        // 同 account 不同角色（大小写折叠）的高优先级 Load 在 Save 执行中不得抢跑。
        cw.write_all(&load_frame(11, Some("acctx"), Some("Other")))
            .await
            .unwrap();
        cw.flush().await.unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(
            !state.events().contains(&MockEvent::Start(11)),
            "同 account in-flight 屏障必须挡住 Load: {:?}",
            state.events()
        );
        gate.wait_entered().await; // already entered, permit stored; harmless check
        gate.release();
        cw.shutdown().await.unwrap();
        let reader = tokio::spawn(async move {
            read_wire_frames(&mut cr)
                .await
                .into_iter()
                .map(|w| parse_one_wire(&w))
                .collect::<Vec<_>>()
        });
        let stats = tokio::time::timeout(Duration::from_secs(3), core)
            .await
            .unwrap()
            .unwrap();
        let replies = reader.await.unwrap();
        assert_eq!(
            state.events(),
            vec![
                MockEvent::Start(10),
                MockEvent::Finish(10),
                MockEvent::Start(11),
                MockEvent::Finish(11)
            ]
        );
        assert_eq!(
            replies.iter().map(|(q, _)| *q).collect::<Vec<_>>(),
            vec![10, 11]
        );
        assert_eq!(stats.completed_total, 2);
        assert_stats_conserved(&stats);
    }

    #[tokio::test]
    async fn same_chr_cross_account_inflight_barrier() {
        let state = Arc::new(MockState::default());
        let gate = state.add_gate(12);
        let (client, server) = duplex(64 * 1024);
        let (mut cr, mut cw) = tokio::io::split(client);
        let (rd, wr) = tokio::io::split(server);
        let process_fn = mock_process(Arc::clone(&state));
        let core = tokio::spawn(priority_conn_core(
            rd,
            wr,
            77,
            process_fn,
            || 0u64,
            false,
            PriorityTimeouts::default(),
        ));
        cw.write_all(&save_frame(12, Some("A1"), Some("Hero")))
            .await
            .unwrap();
        wait_event(&state, &MockEvent::Start(12), Duration::from_secs(2)).await;
        cw.write_all(&load_frame(13, Some("A2"), Some("hero")))
            .await
            .unwrap();
        cw.flush().await.unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(
            !state.events().contains(&MockEvent::Start(13)),
            "同 chr 跨账号 in-flight 屏障: {:?}",
            state.events()
        );
        gate.release();
        cw.shutdown().await.unwrap();
        let reader = tokio::spawn(async move {
            read_wire_frames(&mut cr)
                .await
                .into_iter()
                .map(|w| parse_one_wire(&w))
                .collect::<Vec<_>>()
        });
        let stats = tokio::time::timeout(Duration::from_secs(3), core)
            .await
            .unwrap()
            .unwrap();
        let replies = reader.await.unwrap();
        assert_eq!(
            state.events(),
            vec![
                MockEvent::Start(12),
                MockEvent::Finish(12),
                MockEvent::Start(13),
                MockEvent::Finish(13)
            ]
        );
        assert_eq!(
            replies.iter().map(|(q, _)| *q).collect::<Vec<_>>(),
            vec![12, 13]
        );
        assert_stats_conserved(&stats);
    }

    #[tokio::test]
    async fn same_account_fifo_load_save_load_preserves_arrival_order() {
        let state = Arc::new(MockState::default());
        let gate = state.add_gate(20);
        let (client, server) = duplex(64 * 1024);
        let (mut cr, mut cw) = tokio::io::split(client);
        let (rd, wr) = tokio::io::split(server);
        let process_fn = mock_process(Arc::clone(&state));
        let core = tokio::spawn(priority_conn_core(
            rd,
            wr,
            77,
            process_fn,
            || 0u64,
            false,
            PriorityTimeouts::default(),
        ));
        cw.write_all(&load_frame(20, Some("X"), Some("C1")))
            .await
            .unwrap();
        wait_event(&state, &MockEvent::Start(20), Duration::from_secs(2)).await;
        // 同 account 三个请求：到达序 Load20 → Save21 → Load22，高队列不得让 22 越过 21。
        cw.write_all(&save_frame(21, Some("x"), Some("C2")))
            .await
            .unwrap();
        cw.write_all(&load_frame(22, Some("X"), Some("c3")))
            .await
            .unwrap();
        cw.flush().await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        gate.release();
        cw.shutdown().await.unwrap();
        let reader = tokio::spawn(async move {
            read_wire_frames(&mut cr)
                .await
                .into_iter()
                .map(|w| parse_one_wire(&w))
                .collect::<Vec<_>>()
        });
        let stats = tokio::time::timeout(Duration::from_secs(3), core)
            .await
            .unwrap()
            .unwrap();
        let replies = reader.await.unwrap();
        assert_eq!(
            state.events(),
            vec![
                MockEvent::Start(20),
                MockEvent::Finish(20),
                MockEvent::Start(21),
                MockEvent::Finish(21),
                MockEvent::Start(22),
                MockEvent::Finish(22)
            ]
        );
        assert_eq!(
            replies.iter().map(|(q, _)| *q).collect::<Vec<_>>(),
            vec![20, 21, 22]
        );
        assert_stats_conserved(&stats);
    }

    #[tokio::test]
    async fn err_and_swallowed_failure_release_all_keys() {
        // Err 路径：同键后续请求必须继续。
        let state = Arc::new(MockState::default());
        lock(&state.err_qids).insert(30);
        let run = run_core_frames_with(
            vec![
                save_frame(30, Some("F"), Some("F1")),
                load_frame(31, Some("f"), Some("F2")),
            ],
            state,
            PriorityTimeouts::default(),
            false,
        )
        .await;
        assert_eq!(
            run.events,
            vec![
                MockEvent::Start(30),
                MockEvent::Finish(30),
                MockEvent::Start(31),
                MockEvent::Finish(31)
            ]
        );
        assert_eq!(run.stats.process_err_total, 1);
        assert_eq!(run.stats.completed_total, 1);
        assert_eq!(run.replies.len(), 1);
        assert_eq!(run.replies[0].0, 31);
        assert_stats_conserved(&run.stats);

        // 吞错/解析失败无回包（Ok Continue）路径：释放键，后续同键继续。
        let state2 = Arc::new(MockState::default());
        lock(&state2.silent_qids).insert(32);
        let run2 = run_core_frames_with(
            vec![
                save_frame(32, Some("G"), Some("G1")),
                load_frame(33, Some("g"), Some("G2")),
            ],
            state2,
            PriorityTimeouts::default(),
            false,
        )
        .await;
        assert_eq!(
            run2.events,
            vec![
                MockEvent::Start(32),
                MockEvent::Finish(32),
                MockEvent::Start(33),
                MockEvent::Finish(33)
            ]
        );
        assert_eq!(run2.stats.completed_total, 2);
        assert_eq!(run2.replies.len(), 1);
        assert_eq!(run2.replies[0].0, 33);
        assert_stats_conserved(&run2.stats);
    }

    #[tokio::test]
    async fn terminal_close_runs_after_all_regular_and_stops_reader() {
        let state = Arc::new(MockState::default());
        let gate = state.add_gate(40);
        lock(&state.close_qids).insert(41);
        let (client, server) = duplex(64 * 1024);
        let (mut cr, mut cw) = tokio::io::split(client);
        let (rd, wr) = tokio::io::split(server);
        let process_fn = mock_process(Arc::clone(&state));
        let core = tokio::spawn(priority_conn_core(
            rd,
            wr,
            77,
            process_fn,
            || 0u64,
            false,
            PriorityTimeouts::default(),
        ));
        let regular = save_frame(40, Some("T"), Some("T1"));
        let mut terminal_req = load_req(41, Some("T2"), Some("T2"));
        terminal_req.sign = Some(edcode::encode(&[0u8; 4]));
        let terminal = wire_frame(&terminal_req);
        let trailing = load_frame(42, Some("T3"), Some("T3"));
        cw.write_all(&regular).await.unwrap();
        wait_event(&state, &MockEvent::Start(40), Duration::from_secs(2)).await;
        cw.write_all(&terminal).await.unwrap();
        cw.write_all(&trailing).await.unwrap();
        cw.flush().await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        gate.release();
        cw.shutdown().await.unwrap();
        let reader = tokio::spawn(async move {
            read_wire_frames(&mut cr)
                .await
                .into_iter()
                .map(|w| parse_one_wire(&w))
                .collect::<Vec<_>>()
        });
        let stats = tokio::time::timeout(Duration::from_secs(3), core)
            .await
            .unwrap()
            .unwrap();
        let replies = reader.await.unwrap();
        assert_eq!(
            state.events(),
            vec![
                MockEvent::Start(40),
                MockEvent::Finish(40),
                MockEvent::Start(41),
                MockEvent::Finish(41)
            ],
            "终止作业必须排在已接受普通作业之后，且其后帧不再读取"
        );
        assert_eq!(replies.len(), 1, "仅普通作业 40 有回包；终止/尾帧无回包");
        assert_eq!(replies[0].0, 40);
        assert_eq!(replies[0].1, manual_reply_wire(40));
        assert_eq!(stats.enqueued_total, 2);
        assert_eq!(stats.completed_total, 2);
        assert_eq!(stats.aborted_total, 0);
        assert_eq!(stats.queued_current, 0);
        assert_eq!(stats.in_flight_current, 0);
        assert_stats_conserved(&stats);
    }

    #[tokio::test]
    async fn non_terminal_close_cleans_queue_and_does_not_hang() {
        let state = Arc::new(MockState::default());
        let gate = state.add_gate(50);
        lock(&state.close_qids).insert(50);
        let (client, server) = duplex(64 * 1024);
        let (mut _cr, mut cw) = tokio::io::split(client);
        let (rd, wr) = tokio::io::split(server);
        let process_fn = mock_process(Arc::clone(&state));
        let core = tokio::spawn(priority_conn_core(
            rd,
            wr,
            77,
            process_fn,
            || 0u64,
            false,
            PriorityTimeouts::default(),
        ));
        cw.write_all(&save_frame(50, Some("C"), Some("C1")))
            .await
            .unwrap();
        wait_event(&state, &MockEvent::Start(50), Duration::from_secs(2)).await;
        cw.write_all(&load_frame(51, Some("C2"), Some("C2")))
            .await
            .unwrap();
        cw.write_all(&load_frame(52, Some("C3"), Some("C3")))
            .await
            .unwrap();
        cw.flush().await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        gate.release();
        cw.shutdown().await.unwrap();
        let stats = tokio::time::timeout(Duration::from_secs(2), core)
            .await
            .expect("non-terminal Close 不得挂死")
            .expect("join");
        assert_eq!(
            state.events(),
            vec![MockEvent::Start(50), MockEvent::Finish(50)],
            "Close 判决后剩余 queued 不得再执行"
        );
        assert_eq!(stats.enqueued_total, 3);
        assert_eq!(stats.completed_total, 1);
        assert_eq!(stats.aborted_total, 2);
        assert_eq!(stats.queued_current, 0);
        assert_eq!(stats.in_flight_current, 0);
        assert_stats_conserved(&stats);
    }

    #[tokio::test]
    async fn none_key_empty_account_chr_load_high_over_save_low() {
        let state = Arc::new(MockState::default());
        lock(&state.sleeps).insert(1, 80);
        let frames = vec![
            load_frame(1, Some("blk"), Some("blk")),
            save_frame(61, Some(""), Some("")),
            load_frame(62, Some(""), Some("")),
        ];
        let run = run_core_frames_with(frames, state, PriorityTimeouts::default(), false).await;
        let starts: Vec<i32> = run
            .events
            .iter()
            .filter_map(|e| match e {
                MockEvent::Start(q) => Some(*q),
                MockEvent::Finish(_) => None,
            })
            .collect();
        assert_eq!(starts[0], 1);
        let pos62 = starts.iter().position(|q| *q == 62).unwrap();
        let pos61 = starts.iter().position(|q| *q == 61).unwrap();
        assert!(
            pos62 < pos61,
            "无键 Load 仍走高队列、无键 Save 仍走低队列: {starts:?}"
        );
        assert_stats_conserved(&run.stats);
    }

    fn big_load_frame(qid: i32) -> (Vec<u8>, usize) {
        let name = "A".repeat(20_000);
        let body = load_body(Some("bigacct"), Some(&name));
        let frame = wire_frame(&build_request(qid, DB_LOADHUMANRCD, &body));
        let body_len = frame.len() - ServerDataPacket::SIZE;
        (frame, body_len)
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines, clippy::await_holding_lock)]
    async fn bounded_queue_backpressure_no_drop_frames_and_bytes() {
        // 全局镜像由所有 on 路径连接写入；与其它触达全局统计的测试串行（test_lock），
        // 用全局快照观察 reader 阻塞（不丢/不拒绝）。
        let _guard = db6000probe::test_lock();
        // ---- 阶段 1：1024 帧上限 ----
        let base = sched::global_snapshot();
        let state = Arc::new(MockState::default());
        let gate = state.add_gate(1);
        let (client, server) = duplex(64 * 1024);
        let (mut cr, mut cw) = tokio::io::split(client);
        let (rd, wr) = tokio::io::split(server);
        let process_fn = mock_process(Arc::clone(&state));
        let core = tokio::spawn(priority_conn_core(
            rd,
            wr,
            77,
            process_fn,
            || 0u64,
            true,
            PriorityTimeouts {
                drain: Duration::from_secs(5),
                writer_flush: Duration::from_secs(2),
            },
        ));
        let blocker = load_frame(1, Some("blk"), Some("blk"));
        cw.write_all(&blocker).await.unwrap();
        wait_event(&state, &MockEvent::Start(1), Duration::from_secs(2)).await;
        let total_qids: Vec<i32> = std::iter::once(1).chain(1000..2030).collect();
        let frames: Vec<Vec<u8>> = total_qids[1..]
            .iter()
            .map(|q| save_frame(*q, Some(&format!("a{q}")), Some(&format!("c{q}"))))
            .collect();
        let send = tokio::spawn(async move {
            for f in frames {
                cw.write_all(&f).await.unwrap();
            }
            cw.shutdown().await.unwrap();
        });
        let reader = tokio::spawn(async move {
            read_wire_frames(&mut cr)
                .await
                .into_iter()
                .map(|w| parse_one_wire(&w))
                .collect::<Vec<_>>()
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let snap = sched::global_snapshot();
            let dq = snap.queued_current - base.queued_current;
            let di = snap.in_flight_current - base.in_flight_current;
            if dq == 1023 && di == 1 {
                break;
            }
            assert!(Instant::now() < deadline, "等待队列满超时: dq={dq} di={di}");
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
        let full = sched::global_snapshot();
        assert_eq!(full.queued_current - base.queued_current, 1023);
        assert_eq!(full.in_flight_current - base.in_flight_current, 1);
        assert_eq!(
            full.enqueued_total - base.enqueued_total,
            1024,
            "满 1024 帧后 reader 阻塞，不丢/不拒绝/不继续入队"
        );
        gate.wait_entered().await;
        gate.release();
        let stats1 = tokio::time::timeout(Duration::from_secs(10), core)
            .await
            .expect("core timeout")
            .expect("join");
        send.await.unwrap();
        let replies1 = reader.await.unwrap();
        assert_eq!(replies1.len(), 1031, "容量释放后全部帧处理并回包");
        let got: HashSet<i32> = replies1.iter().map(|(q, _)| *q).collect();
        assert_eq!(got, total_qids.iter().copied().collect::<HashSet<_>>());
        assert_eq!(stats1.enqueued_total, 1031);
        assert_eq!(stats1.completed_total, 1031);
        assert_eq!(stats1.aborted_total, 0);
        assert_eq!(stats1.queued_current, 0);
        assert_eq!(stats1.in_flight_current, 0);
        assert_stats_conserved(&stats1);

        // ---- 阶段 2：8 MiB 字节上限 ----
        let base2 = sched::global_snapshot();
        let state2 = Arc::new(MockState::default());
        let gate2 = state2.add_gate(1);
        let (client2, server2) = duplex(64 * 1024);
        let (mut cr2, mut cw2) = tokio::io::split(client2);
        let (rd2, wr2) = tokio::io::split(server2);
        let process_fn2 = mock_process(Arc::clone(&state2));
        let core2 = tokio::spawn(priority_conn_core(
            rd2,
            wr2,
            77,
            process_fn2,
            || 0u64,
            true,
            PriorityTimeouts {
                drain: Duration::from_secs(10),
                writer_flush: Duration::from_secs(2),
            },
        ));
        cw2.write_all(&load_frame(1, Some("blk"), Some("blk")))
            .await
            .unwrap();
        wait_event(&state2, &MockEvent::Start(1), Duration::from_secs(2)).await;
        let mut big_frames = Vec::new();
        let mut body_len = 0usize;
        for q in 3000..3180 {
            let (f, len) = big_load_frame(q);
            body_len = len;
            big_frames.push(f);
        }
        let total_big = big_frames.len();
        let send2 = tokio::spawn(async move {
            for f in big_frames {
                cw2.write_all(&f).await.unwrap();
            }
            cw2.shutdown().await.unwrap();
        });
        let reader2 = tokio::spawn(async move {
            read_wire_frames(&mut cr2)
                .await
                .into_iter()
                .map(|w| parse_one_wire(&w))
                .collect::<Vec<_>>()
        });
        let deadline2 = Instant::now() + Duration::from_secs(10);
        loop {
            let snap = sched::global_snapshot();
            let dq_bytes = snap.queued_bytes_current - base2.queued_bytes_current;
            let dq = snap.queued_current - base2.queued_current;
            if usize::try_from(dq_bytes).unwrap_or(usize::MAX) >= QUEUE_MAX_BYTES - 2 * body_len
                && dq > 0
            {
                break;
            }
            assert!(
                Instant::now() < deadline2,
                "等待字节容量门超时: dq={dq} dq_bytes={dq_bytes} body_len={body_len}"
            );
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
        let full2 = sched::global_snapshot();
        let qbytes = full2.queued_bytes_current - base2.queued_bytes_current;
        assert!(
            qbytes <= QUEUE_MAX_BYTES as u64,
            "queued bytes 超 8MiB: {qbytes}"
        );
        let enq_mid = full2.enqueued_total - base2.enqueued_total;
        assert!(
            enq_mid < (total_big + 1) as u64,
            "字节满后 reader 必须阻塞（enq={enq_mid}, total={})",
            total_big + 1
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(
            sched::global_snapshot().enqueued_total - base2.enqueued_total,
            enq_mid,
            "阻塞期间不得丢帧/继续入队"
        );
        gate2.wait_entered().await;
        gate2.release();
        let stats2 = tokio::time::timeout(Duration::from_secs(20), core2)
            .await
            .expect("core2 timeout")
            .expect("join2");
        send2.await.unwrap();
        let replies2 = reader2.await.unwrap();
        assert_eq!(replies2.len(), total_big + 1);
        assert_eq!(
            replies2.iter().map(|(q, _)| *q).collect::<HashSet<_>>(),
            std::iter::once(1).chain(3000..3180).collect::<HashSet<_>>()
        );
        assert_eq!(stats2.enqueued_total, (total_big + 1) as u64);
        assert_eq!(stats2.completed_total, (total_big + 1) as u64);
        assert_eq!(stats2.aborted_total, 0);
        assert_eq!(stats2.queued_current, 0);
        assert_eq!(stats2.in_flight_current, 0);
        assert_stats_conserved(&stats2);
    }

    #[tokio::test]
    async fn shutdown_timeout_aborts_stuck_worker_and_counts() {
        let state = Arc::new(MockState::default());
        let _gate = state.add_gate(70);
        let frame = load_frame(70, Some("hang"), Some("HangHero"));
        let (client, server) = duplex(4096);
        let (mut _cr, mut cw) = tokio::io::split(client);
        let (rd, wr) = tokio::io::split(server);
        let process_fn = mock_process(Arc::clone(&state));
        let timeouts = PriorityTimeouts {
            drain: Duration::from_millis(120),
            writer_flush: Duration::from_millis(100),
        };
        let core = tokio::spawn(priority_conn_core(
            rd,
            wr,
            77,
            process_fn,
            || 0u64,
            false,
            timeouts,
        ));
        let start = Instant::now();
        cw.write_all(&frame).await.unwrap();
        cw.shutdown().await.unwrap();
        let stats = tokio::time::timeout(Duration::from_secs(2), core)
            .await
            .expect("stuck worker 必须在 drain 超时内收尾")
            .expect("join");
        let elapsed = start.elapsed();
        assert!(elapsed >= Duration::from_millis(100), "elapsed={elapsed:?}");
        assert!(elapsed < Duration::from_secs(1), "elapsed={elapsed:?}");
        assert_eq!(stats.enqueued_total, 1);
        assert_eq!(stats.completed_total, 0);
        assert_eq!(stats.dispatched_total, 0);
        assert_eq!(stats.aborted_total, 1);
        assert_eq!(stats.queued_current, 0);
        assert_eq!(stats.in_flight_current, 0);
        assert!(stats.writer_aborted_total <= 1);
        assert_stats_conserved(&stats);
    }

    #[tokio::test]
    async fn shutdown_timeout_writer_not_reading_counts_writer_aborted() {
        let state = Arc::new(MockState::default());
        lock(&state.big_replies).insert(71, (1024, 100));
        let frame = load_frame(71, Some("wr"), Some("WriterHero"));
        // 客户端不读；duplex 缓冲仅 1KiB ⇒ writer 写大回包必阻塞，触发 flush 超时。
        let (client, server) = duplex(1024);
        let (mut _cr, mut cw) = tokio::io::split(client);
        let (rd, wr) = tokio::io::split(server);
        let process_fn = mock_process(Arc::clone(&state));
        let timeouts = PriorityTimeouts {
            drain: Duration::from_millis(1_000),
            writer_flush: Duration::from_millis(120),
        };
        let core = tokio::spawn(priority_conn_core(
            rd,
            wr,
            77,
            process_fn,
            || 0u64,
            false,
            timeouts,
        ));
        let start = Instant::now();
        cw.write_all(&frame).await.unwrap();
        cw.shutdown().await.unwrap();
        let stats = tokio::time::timeout(Duration::from_secs(2), core)
            .await
            .expect("writer flush 超时必须收尾")
            .expect("join");
        let elapsed = start.elapsed();
        assert!(elapsed >= Duration::from_millis(100), "elapsed={elapsed:?}");
        assert!(elapsed < Duration::from_secs(1), "elapsed={elapsed:?}");
        assert_eq!(stats.enqueued_total, 1);
        assert_eq!(stats.completed_total, 1);
        assert_eq!(stats.aborted_total, 0);
        assert_eq!(stats.writer_aborted_total, 1);
        assert_eq!(stats.queued_current, 0);
        assert_eq!(stats.in_flight_current, 0);
        assert_stats_conserved(&stats);
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock, clippy::too_many_lines)]
    async fn probe_queue_ms_t_read_done_conn_ident_chr_on_priority_path() {
        let _guard = db6000probe::test_lock();
        db6000probe::test_set_gate(1);

        // 场景 A：慢速半包体，t_read_done 必须在 body 读完且整帧解析后采集，不计 body 等待。
        db6000probe::test_clear_samples();
        {
            let state = Arc::new(MockState::default());
            lock(&state.sleeps).insert(61, 10);
            let frame = load_frame(61, Some("PAcct"), Some("SlowBodyHero"));
            let (client, server) = duplex(64 * 1024);
            let (mut cr, mut cw) = tokio::io::split(client);
            let (rd, wr) = tokio::io::split(server);
            let process_fn = mock_process(Arc::clone(&state));
            let core = tokio::spawn(priority_conn_core(
                rd,
                wr,
                88,
                process_fn,
                || 0u64,
                false,
                PriorityTimeouts::default(),
            ));
            let split = ServerDataPacket::SIZE + 14;
            cw.write_all(&frame[..split]).await.unwrap();
            cw.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(80)).await;
            cw.write_all(&frame[split..]).await.unwrap();
            cw.shutdown().await.unwrap();
            let reader = tokio::spawn(async move { read_wire_frames(&mut cr).await });
            let stats = tokio::time::timeout(Duration::from_secs(3), core)
                .await
                .unwrap()
                .unwrap();
            let _replies = reader.await.unwrap();
            assert_eq!(stats.completed_total, 1);
            let samples = db6000probe::test_samples();
            assert_eq!(samples.len(), 1, "samples={samples:?}");
            let s = &samples[0];
            assert_eq!(s.conn, 88);
            assert_eq!(s.ident, DB_LOADHUMANRCD);
            assert_eq!(s.chr, "SlowBodyHero");
            assert!(
                s.queue_ms < 50,
                "t_read_done 必须晚于 body 读完（慢半包 80ms 不得计入 queue_ms={}）",
                s.queue_ms
            );
            assert!(s.service_ms >= 5, "service_ms={}", s.service_ms);
            assert!(s.service_ms < 50, "service_ms={}", s.service_ms);
        }

        // 场景 B：排队延迟必须进 queue_ms，service_ms 不含排队；conn/ident/chr 正确归属。
        db6000probe::test_clear_samples();
        {
            let state = Arc::new(MockState::default());
            let gate = state.add_gate(1);
            lock(&state.sleeps).insert(60, 10);
            let (client, server) = duplex(64 * 1024);
            let (mut cr, mut cw) = tokio::io::split(client);
            let (rd, wr) = tokio::io::split(server);
            let process_fn = mock_process(Arc::clone(&state));
            let core = tokio::spawn(priority_conn_core(
                rd,
                wr,
                88,
                process_fn,
                || 0u64,
                false,
                PriorityTimeouts::default(),
            ));
            cw.write_all(&load_frame(1, Some("BlockAcct"), Some("BlockHero")))
                .await
                .unwrap();
            wait_event(&state, &MockEvent::Start(1), Duration::from_secs(2)).await;
            cw.write_all(&load_frame(60, Some("QueueAcct"), Some("QueuedHero")))
                .await
                .unwrap();
            cw.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(90)).await;
            gate.release();
            cw.shutdown().await.unwrap();
            let reader = tokio::spawn(async move { read_wire_frames(&mut cr).await });
            let stats = tokio::time::timeout(Duration::from_secs(3), core)
                .await
                .unwrap()
                .unwrap();
            let _replies = reader.await.unwrap();
            assert_eq!(stats.completed_total, 2);
            let samples = db6000probe::test_samples();
            assert_eq!(samples.len(), 2, "samples={samples:?}");
            let blocker = samples
                .iter()
                .find(|s| s.chr == "BlockHero")
                .expect("blocker sample");
            let queued = samples
                .iter()
                .find(|s| s.chr == "QueuedHero")
                .expect("queued sample");
            for s in &samples {
                assert_eq!(s.conn, 88, "conn_no 每连接恒定");
                assert_eq!(s.ident, DB_LOADHUMANRCD, "ident 必须来自任务 scope");
            }
            assert!(
                blocker.queue_ms < 50,
                "blocker queue_ms={}",
                blocker.queue_ms
            );
            assert!(
                queued.queue_ms >= 60,
                "排队时间必须计入 queue_ms={}",
                queued.queue_ms
            );
            assert!(
                queued.service_ms >= 5 && queued.service_ms < queued.queue_ms,
                "service_ms={} 不得包含排队 queue_ms={}",
                queued.service_ms,
                queued.queue_ms
            );
        }
        db6000probe::test_set_gate(0);
    }

    #[test]
    fn priority_stats_gate_interval_and_active_combo() {
        assert!(priority_stats_gate_from(Some(OsStr::new("1"))));
        for bad in [" 1 ", "0", "true", "yes", "on", "", "2", "1x"] {
            assert!(
                !priority_stats_gate_from(Some(OsStr::new(bad))),
                "{bad:?} 必须 off"
            );
        }
        assert!(!priority_stats_gate_from(None));
        assert!(priority_stats_active(true, Some(OsStr::new("1"))));
        assert!(!priority_stats_active(false, Some(OsStr::new("1"))));
        assert!(!priority_stats_active(true, Some(OsStr::new("0"))));
        assert!(!priority_stats_active(true, None));
        assert_eq!(priority_stats_every_ms_from(Some(OsStr::new("1"))), 1);
        assert_eq!(priority_stats_every_ms_from(Some(OsStr::new(" 250 "))), 250);
        for bad in ["0", "abc", "-1", "", "  "] {
            assert_eq!(
                priority_stats_every_ms_from(Some(OsStr::new(bad))),
                DEFAULT_PRIORITY_STATS_EVERY_MS,
                "{bad:?}"
            );
        }
        assert_eq!(
            priority_stats_every_ms_from(None),
            DEFAULT_PRIORITY_STATS_EVERY_MS
        );
        assert_eq!(DEFAULT_PRIORITY_STATS_EVERY_MS, 5_000);
    }

    async fn run_envelope_conn(
        server: Arc<Server>,
        db: Arc<Db>,
        priority: bool,
    ) -> (Vec<Vec<u8>>, Vec<(i32, Vec<u8>)>) {
        let missing = wire_frame(&ServerRequestData {
            query_id: 2,
            message: None,
            packet: None,
            sign: None,
        });
        let bad_header = wire_frame(&ServerRequestData {
            query_id: 3,
            message: Some(Vec::new()),
            packet: None,
            sign: None,
        });
        let fail_reply = wire_frame(&load_req(0, Some("A"), Some("C")));
        let unknown_ident = wire_frame(&build_request(9, 777, &[]));
        let bad_code_req = load_req(4, Some("A"), Some("C"));
        let bad_code = raw_frame(PacketCode ^ 1, &bad_code_req.to_bytes());
        let bad_body = raw_frame(PacketCode, b"not-a-memorypack-request");
        let mut close_req = load_req(41, Some("A"), Some("C"));
        close_req.sign = Some(edcode::encode(&[0u8; 4]));
        let close_frame = wire_frame(&close_req);
        let first_frames = [
            missing,
            bad_header,
            fail_reply,
            unknown_ident,
            bad_code,
            bad_body,
        ]
        .concat();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let client = tokio::spawn(async move {
            let sock = tokio::net::TcpStream::connect(addr).await.unwrap();
            sock.set_nodelay(true).ok();
            let (mut rd, mut wr) = sock.into_split();
            wr.write_all(&first_frames).await.unwrap();
            wr.flush().await.unwrap();
            let mut raw_replies = Vec::new();
            for _ in 0..2 {
                let mut head = [0u8; ServerDataPacket::SIZE];
                rd.read_exact(&mut head).await.unwrap();
                let pkt = ServerDataPacket::from_bytes(&head).unwrap();
                let mut body = vec![0u8; usize::from(pkt.packet_len)];
                rd.read_exact(&mut body).await.unwrap();
                let mut wire = head.to_vec();
                wire.extend_from_slice(&body);
                raw_replies.push(wire);
            }
            wr.write_all(&close_frame).await.unwrap();
            wr.flush().await.unwrap();
            wr.shutdown().await.unwrap();
            let mut rest = Vec::new();
            rd.read_to_end(&mut rest).await.unwrap();
            assert!(rest.is_empty(), "Close 后不得再回包: {rest:?}");
            raw_replies
        });
        let (sock, peer) = listener.accept().await.unwrap();
        if priority {
            conn_task_priority(server, db, sock, peer.to_string())
                .await
                .unwrap();
        } else {
            conn_task_serial(server, db, sock, peer.to_string())
                .await
                .unwrap();
        }
        let raw = tokio::time::timeout(Duration::from_secs(5), client)
            .await
            .expect("client timeout")
            .expect("client join");
        let parsed = raw.iter().map(|w| parse_one_wire(w)).collect::<Vec<_>>();
        (raw, parsed)
    }

    fn fake_server_for_envelope_e2e() -> Arc<Server> {
        let cfg = crate::config::for_test("127.0.0.1".to_string(), 5600);
        let share = Arc::new(crate::route::Share {
            server_ips: vec!["127.0.0.1".to_string()],
            gate_ids: Vec::new(),
            routes: Vec::new(),
            map_list: Vec::new(),
            deny_names: Vec::new(),
            policy: crate::route::RoutePolicy::Balanced,
            route_cursors: Vec::new(),
        });
        let cache = Arc::new(Mutex::new(crate::cache::CacheStore::default()));
        let (server, _rx) = Server::new(cfg, share, cache);
        server
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn off_serial_end_to_end_matches_priority_envelope_frames_and_probe() {
        let _guard = db6000probe::test_lock();
        db6000probe::test_set_gate(1);
        let server = fake_server_for_envelope_e2e();
        let db = Arc::new(Db::lazy_for_tests());

        db6000probe::test_clear_samples();
        let (off_raw, off_parsed) =
            run_envelope_conn(Arc::clone(&server), Arc::clone(&db), false).await;
        let off_samples = db6000probe::test_samples();

        db6000probe::test_clear_samples();
        let (on_raw, on_parsed) =
            run_envelope_conn(Arc::clone(&server), Arc::clone(&db), true).await;
        let on_samples = db6000probe::test_samples();
        db6000probe::test_set_gate(0);

        assert_eq!(
            off_raw, on_raw,
            "off 串行与 on 优先级对同一组信封帧的回包必须逐字节相同"
        );
        assert_eq!(
            off_parsed.iter().map(|(q, _)| *q).collect::<Vec<_>>(),
            vec![0, 9]
        );
        assert_eq!(on_parsed.len(), 2);
        for (qid, wire) in &off_parsed {
            let pkt = ServerDataPacket::from_bytes(&wire[..ServerDataPacket::SIZE]).unwrap();
            let resp = ServerRequestData::from_bytes(
                &wire[ServerDataPacket::SIZE..ServerDataPacket::SIZE + usize::from(pkt.packet_len)],
            )
            .unwrap();
            let msg =
                ServerRequestMessage::from_bytes(&edcode::decode(resp.message.as_ref().unwrap()))
                    .unwrap();
            assert_eq!(resp.query_id, *qid);
            assert_eq!(msg.ident, DBR_FAIL);
        }

        let sanitize = |samples: &[db6000probe::Sample]| {
            samples
                .iter()
                .map(|s| (s.ident, s.chr.clone(), s.ok))
                .collect::<Vec<_>>()
        };
        let off_sem = sanitize(&off_samples);
        let on_sem = sanitize(&on_samples);
        assert_eq!(off_sem.len(), 5, "off samples={off_samples:?}");
        assert_eq!(on_sem.len(), 5, "on samples={on_samples:?}");
        assert_eq!(
            off_sem, on_sem,
            "off 串行与 on 优先级的 probe ident/chr/ok 归属必须一致"
        );
        assert!(
            off_samples.iter().any(|s| s.ident == 777),
            "未知 ident 经 process_server_msg 设 ident 进 probe: {off_samples:?}"
        );
        for s in &off_samples {
            let same_conn = off_samples.iter().all(|x| x.conn == s.conn);
            assert!(same_conn, "同一连接 conn_no 恒定: {off_samples:?}");
        }
        for s in &on_samples {
            let same_conn = on_samples.iter().all(|x| x.conn == s.conn);
            assert!(same_conn, "同一连接 conn_no 恒定: {on_samples:?}");
        }
    }
}
