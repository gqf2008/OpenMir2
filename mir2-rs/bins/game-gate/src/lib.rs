//! Rust 版 **GameGate/RunGate**（M2 入口：顶住 7200，把会话中继进 GameSvr）。
//!
//! 协议面与行为面的取证见 `mir2-rs/docs/M2-GameGate协议梳理.md`（含一次实机取证：假 GameSvr +
//! 真 C# GameGate 的逐帧观测）。本文件按已证实的部分实现；20B 头 `Socket` 字段的语义已定案
//! （客户端 OS socket handle 的 i32 表示，见 `docs/M2-S3路由修复-20261011.md` 与
//! `mir2-rs/docs/M2-GameGate协议梳理.md` §7.3），不留未决占位注释；不假装等价：
//!
//! - 客户端 face：TCP 7200，**没有定长头**——oracle 的客户端 face 是裸 socket（`ServerService.Initialize()`
//!   的 `TcpService` 没挂任何 `DataHandlingAdapter`）⇒ **一次 read = 一帧**，帧本身是经典 `#…!`
//!   （登录帧 `#1…!`）。**别再按 20B 头去读**：实测（真网关）加头会被当成帧内垃圾前缀 ⇒ `Kicked 1`
//!   （协议梳理 §7.12 / `E:\tmp\openmir2-gamegate-imp\oracle-login-cap\FINDINGS.md`）。
//! - 网关↔GameSvr：同样的 20B 头 + `Grobal2.GM_*` 管理号（GM_OPEN/GM_CLOSE/GM_DATA/...）。
//! - **已由实机取证钉住的字段**：`GM_OPEN{session_id=<随机 4 位>, socket=客户端 handle, session_index=0,
//!   pack_length=IP 串长度} + body=IP 字符串`；客户端断开发 `GM_CLOSE{session_id=0, socket=handle}`。
//! - **`SessionId` 是随机 4 位数字（0..=9999）**，照 `ClientThread.cs:128-160` 的口径生成，
//!   ⇒ 差分/golden 不能按字节比这个字段（协议梳理 §7.5）。
//! - 空转/异常：body 长度 < `GateShare.CommandFixedLength`(=16) ⇒ 关会话（`ClientSession.cs:155-162`）；
//! - **第一帧必须是 `ClientLogin`**（`ClientSession.cs:655-680` / `:1058-`）：网关用 EDCode 解出内层文本
//!   并校验（`login::parse_client_login` 覆盖其 ①②③④ 步），**失败即剔除**；通过后（oracle 的
//!   `HandleLogin = true`，`:1228`）后续帧才按命令转成 `GM_DATA`。登录帧本身**不转发**。
//!   1 字节 body = 心跳 ⇒ 不转发（`ClientSession.cs:157-160`）。
//!
//! **速度/间隔规则已接线**（`rules.rs`；oracle `src/GameGate/Services/ClientSession.cs:221-388`）：`CM_WALK`/`CM_RUN`、
//! 攻击族、`CM_SPELL` 的间隔 + 惩罚支；聊天间隔保持原实现不变。登录包按 oracle
//! `SendLoginMessage`（`:1252`）入**延时消息队列**（`DelayTime=1`），三条规则读
//! `GetDelayMsgCount()` —— 登录后 ~0–210ms 内队列非空，超速帧走「丢帧、不 kick」支。
//! **下行接线（2026-12-20 续卡）**：`SM_CHARSTATUSCHANGED` → `ItemSpeed/DefItemSpeed`、
//! `SM_NEWMAP/SM_CHANGEMAP/SM_LOGON` 首帧采 `SvrObjectId`、`SM_RUSH` 重置计时
//! （`deliver_gm_data` → `SpeedState::apply_server_command`）；`CM_TURN` → `SpeedState::on_turn`。
//! `SpeedLimit` 在 oracle GameGate 的 `PunishList` 无新增键写入点 ⇒ 恒 false（行为等价），
//! 详见 `rules.rs` 模块文档。
//!
//! **已接线（B-5 / B-4，2026-10-20）**：`GM_CHECKCLIENT` 10s 健康帧、`GM_RECEIVE_OK` 回显、
//! `GM_STOP` 停止分配（`ClientThread.cs:431-459`、`:265-300`）；会话槽位按连接生命周期回收
//! （`ServerService.cs:131-209`），槽满时照 oracle 返回最后一个非空槽。
//!
//! **已接线（audit #18，2026-10-20）**：`ClientThread.CheckConnectedState` 的完整状态机
//! （`src/GameGate/Services/ClientThread.cs:478-481`：`GateReady` 每 10s 发 `GM_CHECKCLIENT` 并清失败计数；
//! `CheckServerTimeOut` 的 3min 严格 `>` 边界、失败标记/计数/断链/日志；`RunningState.Stop`
//! 的 10min 维护窗口）与 `TimedService.ClearIdleSession` + `ClientThread.ProcessIdleSession`
//! 的 15 天会话清理（硬编码 `GateShare.SessionTimeOutTime`）。
//!
//! **下行重连（2026-10-20，T-119）**：照 oracle `ClientThread.Start()`（`ClientThread.cs:431-460`）
//! 与 SelGate `downstream.rs` 的现成模式实现——运行期断链后按判定周期重连、失败计数、
//! `GateReady`/连接代次、`RestSessionArray()` 的会话摘除，以及 `Stop()` 的全关（读循环由关闭信号
//! 退出）。启动时连不上 GameSvr 仍按 M1④ 失败退出（重连只覆盖运行期断链）。
//!
//! **本切片不做**（登记在协议梳理 §6，切片 2/3）：`Filters/*`、
//! `Auth/DynamicAuthenticator`(OTP)、`ClientTimeOutTime` 空闲回收（死键）。
//!
//! **失败要响**：缺配置键、绑不上端口、连不上 GameSvr —— 明确报错并非零退出。

// 文档逐字引用 C# 标识符/文件名，不加反引号改造。
#![allow(clippy::doc_markdown)]

mod close_attr;
#[cfg(test)]
mod close_attr_teeth;
mod config;
mod gbk;
mod login;
mod rules;
mod telemetry;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use anyhow::{Context, Result};
use mir2_protocol::frame::ServerMessage;
use mir2_protocol::messages::grobal2;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, watch, Mutex};

/// C# `GateShare.CommandFixedLength`（`GateShare.cs:18`）：命令帧最小长度。
const COMMAND_FIXED_LENGTH: usize = 16;
/// C# `Packets/ClientPackets/ClientMesaagePacket.cs:24`：`CommandMessage.Size`（解码后的固定头长度）。
const COMMAND_MESSAGE_SIZE: usize = 12;
/// C# `GateShare.MaxSession`（`GateShare.cs:14`）：每条网关→服务器连接的会话上限。
const MAX_SESSION: usize = 10_000;

// 准入/会话观测（卡 `openmir2-gateway-session-slot-exhaustion`，只读旁路）：
// `full` = `allocate()` 走了「全满 ⇒ 返回最后一个非空槽的宿主会话」那条；`sessions_*` = 本线在用 SessionId 数。
static GAME_ACCEPTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static GAME_FULL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static GAME_SESSIONS_MAX: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// `SessionId` 空间耗尽被**拒绝**的新连接数（卡 `openmir2-sessionid-exhaustion-fail-closed`）：
/// fail-closed 后不再回落 oracle 覆盖，每次拒绝 +1（`claim_sid`），并入准入遥测行。
static GAME_SID_EXHAUSTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// 测试注入：会话槽位数（oracle 恒为 `GateShare.MaxSession`=10000，生产不设该变量）。
const MAX_SESSION_ENV: &str = "MIR2_GAME_GATE_MAX_SESSION";
/// C# `TimedService.KeepAlive`（`TimedService.cs:69-88`）：健康帧周期 10000ms。
const KEEPALIVE_MS: u64 = 10_000;
/// 测试注入：健康帧周期（生产不设该变量）。
const KEEPALIVE_ENV: &str = "MIR2_GAME_GATE_KEEPALIVE_MS";
/// `ClientThread.CheckConnectedState`（`src/GameGate/Services/ClientThread.cs:467`）：GM_STOP 后 60*10000ms 内不重连。
const MAINTENANCE_MS: i32 = 600_000;
/// C# `GateShare.CheckServerTimeOutTime`（`GateShare.cs:22`）：网关↔GameSvr 3min 无响应判定。
const CHECK_SERVER_TIMEOUT_MS: i32 = 3 * 60 * 1000;

/// 测试注入（A3 牙专用，卡 openmir2-flaky-relay-gmclose-race）：设置后上行写任务在写出
/// `GM_CLOSE` 前人为延迟 N 毫秒——用于证明用例的有界等待会「按预期原因」超时红并打印
/// 帧序，而不是静默变绿。生产与其它测试不设 ⇒ `None` ⇒ 零行为变化。
const GM_CLOSE_DELAY_ENV: &str = "MIR2_GATE_TEST_GM_CLOSE_DELAY_MS";
/// 测试注入：3min 无响应阈值（生产不设该变量）。
const CHECK_SERVER_TIMEOUT_ENV: &str = "MIR2_GAME_GATE_CHECK_SERVER_TIMEOUT_MS";
/// C# `GateShare.SessionTimeOutTime`（`GateShare.cs:26`）：会话 15 天无上行即清理。
const SESSION_IDLE_MS: i32 = 15 * 24 * 60 * 60 * 1000;
/// 测试注入：会话空闲阈值（生产不设该变量）。
const SESSION_IDLE_ENV: &str = "MIR2_GAME_GATE_SESSION_IDLE_MS";
/// C# `TimedService.ClearIdleSession`（`TimedService.cs:151-173`）：每 120000ms 扫一次。
const SESSION_SWEEP_MS: u64 = 120_000;
/// 测试注入：空闲会话扫描周期（生产不设该变量）。
const SESSION_SWEEP_ENV: &str = "MIR2_GAME_GATE_SESSION_SWEEP_MS";
/// 测试注入（卡 `openmir2-gate-graceful-shutdown` A3 牙）：设置后网关每
/// [`SHUTDOWN_TRIGGER_POLL_MS`] 轮询该路径，**文件出现即走与真实信号同一条关服路径**。
/// 用「文件到达」而不是「延时 N 毫秒」注入：判据是结构化事件，不受并行门禁下的墙钟饥饿影响
/// （本项目 `openmir2-hygiene-wallclock-flaky-under-load` 的教训）。生产不设 ⇒ 该分支永不触发。
const SHUTDOWN_TRIGGER_ENV: &str = "MIR2_GAME_GATE_SHUTDOWN_TRIGGER_FILE";
/// 关服触发文件的轮询间隔（只在 [`SHUTDOWN_TRIGGER_ENV`] 设置时运行）。
const SHUTDOWN_TRIGGER_POLL_MS: u64 = 50;
/// C# `TimedService` 的 `PeriodicTimer(TimeSpan.FromMilliseconds(10))`（`TimedService.cs:30`）。
const TIMED_POLL_MS: u64 = 10;
/// C# `ushort.MaxValue`：`CheckServerFailCount` 的比较上界（`ClientThread.cs:453/467`）。
const U16_MAX: u32 = 65_535;
/// 单次重连尝试超时（oracle 的 `ConnectAsync` 内建超时在仓库里没有配置值；同 SelGate `downstream.rs`）。
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// 单次 read 的缓冲：客户端帧的正常上界远小于它（`NomClientPacketSize=400`；登录帧 <254）。
const MAX_READ: usize = 64 * 1024;

/// C# Serilog 的输出模板同形前缀（便于与两侧日志对时间线）。
#[macro_export]
macro_rules! glog {
    ($lvl:expr, $($arg:tt)*) => {{
        let clock_ms = mir2_shared::clock::unix_millis();
        let line = format!(
            "{} [{}] {}",
            mir2_logfmt::prefix(clock_ms),
            $lvl,
            format!($($arg)*)
        );
        // 卡 `openmir2-close-attr-hardening` 牙②：测试内捕获同一字符串（生产零成本）。
        #[cfg(test)]
        $crate::glog_capture::push(line.clone());
        println!("{line}");
    }};
}

/// 测试用日志捕获（仅 `cfg(test)`；与 `glog!` 打印的是**同一字符串**，不另拼一份）。
#[cfg(test)]
pub mod glog_capture {
    use std::sync::Mutex;

    static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// 记一行（`glog!` 展开调用）。
    pub fn push(line: String) {
        if let Ok(mut g) = LINES.lock() {
            g.push(line);
        }
    }

    /// 取走并清空当前线程至今的全部行（测试串行使用）。
    #[must_use]
    pub fn take() -> Vec<String> {
        LINES
            .lock()
            .map(|mut g| std::mem::take(&mut *g))
            .unwrap_or_default()
    }
}

/// 会话表：`SessionId → 该客户端连接的发送端`（一条网关→服务器连接一张表）。
///
/// 卡 `openmir2-session-close-attribution`：每格另带**拆除发起方**（`Arc<AtomicU8>`，取值即
/// [`close_attr::CloseReason::code`]）。读循环退出时消费它：game-svr 的 `GM_CLOSE` 先把路由
/// 摘掉（墓碑化）再让客户端连接退出时，不能被随后的客户端 FIN 改判成 `client_fin`。
type Sessions = Arc<Mutex<HashMap<u16, SessionRoute>>>;

/// 一条会话的下行路由 + 拆除发起方登记（见 [`Sessions`]）。
#[derive(Clone)]
struct SessionRoute {
    /// 下行写端（读循环持有的 `tx`）。
    tx: mpsc::UnboundedSender<(Vec<u8>, u16)>,
    /// 发起方；`CloseReason::Unknown.code()` = 尚未登记。
    initiator: Arc<AtomicU8>,
    /// 会话速度状态（与 `client_loop` 的 `SessionRules.speed` 共享：下行 `SM_CHARSTATUSCHANGED`/
    /// `SM_RUSH` 由上行读循环 `deliver_gm_data` 在转发前写入；客户端帧规则在 `classify_frame` 读取）。
    speed: Arc<StdMutex<rules::SpeedState>>,
}

/// 卡 `openmir2-sm-logon-cross-session-delivery`：**诊断用**的会话键占用者登记
/// （`SessionId → (handle, peer)`）。与 [`Sessions`] 同键、同生命周期，只用于把
/// 「某 sid 当前指向哪条连接」打进日志；**不参与任何路由判定**（路由仍只看 `sessions`）。
type RouteOwners = Arc<Mutex<HashMap<u16, (i32, String)>>>;

/// 诊断开关：`MIR2_LOG_MISDELIVER=1` 才打印三方对齐日志（默认关 ⇒ 生产日志与行为不变）。
fn misdeliver_log_enabled() -> bool {
    std::env::var_os("MIR2_LOG_MISDELIVER").is_some_and(|v| v == "1")
}

/// `GM_DATA` body 里的 12B 命令头 → 内层 `Ident`（不足 12B 时返回 `None`）。
fn inner_ident(body: &[u8]) -> Option<u16> {
    (body.len() >= COMMAND_MESSAGE_SIZE).then(|| u16::from_le_bytes([body[4], body[5]]))
}

/// 诊断行里的 owner 标签：`handle@peer`（无登记时 `-`）。
fn owner_label(owner: Option<&(i32, String)>) -> String {
    owner.map_or_else(|| "-".to_string(), |(h, p)| format!("{h}@{p}"))
}

/// 空闲清理登记项（oracle `SessionInfo` 的 `Socket`/`ReceiveTick` 在 `SessionArray` 里的那一格）：
/// 最近一次上行时刻 + 空闲关闭信号。关掉读循环即等价于 `Socket.Close()`（`ClientThread.cs:417-424`）。
///
/// `idle_eligible` 等价于 oracle `ProcessIdleSession` 的 `userSession.Socket != null` 门：
/// `RestSessionArray()`（`src/GameGate/Services/ClientThread.cs:362`）在链路建立/断开时把每个非空槽的 `Socket`
/// 置 null ⇒ 这些会话**不再参与** 15 天空闲清理（但会话本身保留）。
struct IdleEntry {
    last_recv_ms: Arc<AtomicI32>,
    /// oracle：`SessionInfo.Socket != null` 才进入 `ProcessIdleSession` 的超时判定。
    idle_eligible: bool,
    close: watch::Sender<bool>,
}

/// `ClientThread.SessionArray` 里的非空槽（只登记**占槽**的会话，槽满复用分支不入表，
/// 与 oracle 的 `SessionArray` 口径一致）。
type IdleSessions = Arc<Mutex<HashMap<u16, IdleEntry>>>;

/// 会话在**引擎侧的索引**（`src/GameGate/Services/ClientSession.cs:658` 的 `SendMsg.SessionIndex = SvrListIdx`）：
/// 由服务端用 `GM_SERVERUSERINDEX` 下发（`src/GameGate/Services/ClientThread.cs:301` 存进会话的 `SvrListIdx`），
/// 之后该会话发往 GameSvr 的每一帧都要带上它（未收到时为 0）。
type SessionIndexes = Arc<Mutex<HashMap<u16, i32>>>;

/// 一次出站写（已经拼好的 20B 头 + body）。写任务按到达顺序原样写线上字节。
struct Outbound {
    wire: Vec<u8>,
    /// `Some` ⇒ 调用方在等「已 `write_all` **且** `flush`」的回执（[`Downstream::send_frame_sync`]）：
    /// 离开路径的控制帧必须确认已进入内核发送缓冲，语义对齐 oracle `ClientThread.Send` 的同步
    /// `Socket.Send`（`src/GameGate/Services/ClientThread.cs:429`）。普通 `GM_DATA` 走 `None`，保持异步入队。
    ack: Option<oneshot::Sender<bool>>,
}

/// 网关→GameSvr 链路句柄：连接由 [`link_loop`] 建立/重建，会话与健康帧只经它发送。
///
/// 与 oracle 的对应关系：
/// - [`Downstream::send_frame`] = `ClientThread.Send`（`src/GameGate/Services/ClientThread.cs:429`）：
///   `!_clientSocket.Online` 或写端已死时**静默丢弃**这一帧（oracle 的 `Send` 不向会话层抛）；
/// - `generation` 是连接代次：旧连接的 EOF/写失败不得误伤新连接（同 SelGate `downstream.rs`）；
/// - [`Downstream::stop`] = `ClientThread.Stop()`（`:431-434`）：`_clientSocket.Close()` 是**全关**，
///   这里同时给读循环一个关闭信号并摘掉写端 ⇒ 读/写任务都退出、socket 全关。
#[derive(Clone)]
struct Downstream(Arc<DownstreamInner>);

struct DownstreamInner {
    addr: String,
    port: u16,
    /// C# `ClientThread.EndPoint` = `"{ServerAdress}:{ServerPort}"`。
    endpoint: String,
    /// C# `ClientThread.IsConnected` / `_clientSocket.Online`。
    ready: AtomicBool,
    /// 当前连接代次：旧连接的 EOF/写失败不得影响新连接。
    generation: AtomicU64,
    /// 当前连接的写队列；`None` ⇒ `Send` 的 `Offline` 早退。
    tx: StdMutex<Option<(u64, mpsc::UnboundedSender<Outbound>)>>,
    /// 当前连接的“全关”信号（`Stop()` 用）；`None` ⇒ 无活连接。
    close: StdMutex<Option<(u64, watch::Sender<bool>)>>,
}

/// 拼一帧内部消息的线上字节：20B 小端头 + body。
fn server_message_wire(msg: ServerMessage, body: &[u8]) -> Vec<u8> {
    let mut wire = msg.to_bytes().to_vec();
    wire.extend_from_slice(body);
    wire
}

impl Downstream {
    fn new(addr: String, port: u16) -> Self {
        let endpoint = format!("{addr}:{port}");
        Self(Arc::new(DownstreamInner {
            addr,
            port,
            endpoint,
            ready: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            tx: StdMutex::new(None),
            close: StdMutex::new(None),
        }))
    }

    /// C# `ClientThread.IsConnected`。
    fn is_ready(&self) -> bool {
        self.0.ready.load(Ordering::SeqCst)
    }

    /// C# `ClientThread.EndPoint`。
    fn endpoint(&self) -> &str {
        &self.0.endpoint
    }

    fn addr(&self) -> (&str, u16) {
        (&self.0.addr, self.0.port)
    }

    fn next_generation(&self) -> u64 {
        self.0.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn current_generation(&self) -> u64 {
        self.0.generation.load(Ordering::SeqCst)
    }

    fn tx_slot(&self) -> std::sync::MutexGuard<'_, Option<(u64, mpsc::UnboundedSender<Outbound>)>> {
        self.0
            .tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn close_slot(&self) -> std::sync::MutexGuard<'_, Option<(u64, watch::Sender<bool>)>> {
        self.0
            .close
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// C# `ClientThread.Send`：离线/写端已死 ⇒ 静默丢弃并返回 `false`。
    fn send_frame(&self, wire: Vec<u8>) -> bool {
        let Some((generation, tx)) = self.tx_slot().clone() else {
            return false;
        };
        if tx.send(Outbound { wire, ack: None }).is_ok() {
            return true;
        }
        self.mark_dead(generation);
        false
    }

    /// **同步**写一帧：入队后等写任务回执「已 `write_all` + `flush`」。
    ///
    /// oracle 的 `ClientThread.Send` 是同步 `_clientSocket.Send(sendBuffer)`（`ClientThread.cs:393-399`）：
    /// 调用返回时字节已在**内核发送缓冲**里，之后进程即使立刻退出也不会丢帧。Rust 侧普通发送是
    /// 「入队即返回、写任务稍后落盘」，客户端断开后的 `GM_CLOSE` 因此可能在进程收工前还躺在队列里
    /// —— 2026-10-20 全量并行门禁的 `header_prefixed_login_is_kicked` 偶发失败就是这条路径。
    ///
    /// 到达顺序不变：先入队，写任务按 FIFO 写完它前面的帧后才回执。链路已死 ⇒ 返回 `false`
    /// （oracle 的 `!_clientSocket.Online` 静默丢弃）；写失败/写任务被 `Stop` 打断 ⇒ `ack` 发送端
    /// 被丢弃，同样返回 `false`，不会挂住会话任务。
    async fn send_frame_sync(&self, wire: Vec<u8>) -> bool {
        // 标准库互斥量守卫不能跨 await：先取出「代次 + 发送端」再释放。
        let Some((generation, tx)) = self.tx_slot().clone() else {
            return false;
        };
        let (ack_tx, ack_rx) = oneshot::channel();
        if tx
            .send(Outbound {
                wire,
                ack: Some(ack_tx),
            })
            .is_err()
        {
            self.mark_dead(generation);
            return false;
        }
        ack_rx.await.unwrap_or(false)
    }

    /// 发一帧内部消息：20B 小端头 + body。
    fn send_internal(&self, msg: ServerMessage, body: &[u8]) -> bool {
        self.send_frame(server_message_wire(msg, body))
    }

    /// 同 [`Self::send_internal`]，但等写任务确认已写入并 `flush`（控制帧用，见 `send_frame_sync`）。
    async fn send_internal_sync(&self, msg: ServerMessage, body: &[u8]) -> bool {
        self.send_frame_sync(server_message_wire(msg, body)).await
    }

    /// 发一段**已经拼好**的线上字节（命令路径自己拼 20B 头 + 解码头 + 编码尾，见 §7.9）。
    fn send_raw(&self, wire: &[u8]) -> bool {
        self.send_frame(wire.to_vec())
    }

    fn install(
        &self,
        generation: u64,
        tx: mpsc::UnboundedSender<Outbound>,
        close: watch::Sender<bool>,
    ) {
        *self.tx_slot() = Some((generation, tx));
        *self.close_slot() = Some((generation, close));
        self.0.ready.store(true, Ordering::SeqCst);
    }

    /// 断开判死：只认**当前代次**；清发送端（写任务随之退出）与关闭信号。
    fn mark_dead(&self, generation: u64) {
        if generation != self.current_generation() {
            return;
        }
        {
            let mut slot = self.tx_slot();
            if slot
                .as_ref()
                .is_some_and(|(current, _)| *current == generation)
            {
                *slot = None;
            }
        }
        {
            let mut slot = self.close_slot();
            if slot
                .as_ref()
                .is_some_and(|(current, _)| *current == generation)
            {
                *slot = None;
            }
        }
        self.0.ready.store(false, Ordering::SeqCst);
    }

    /// C# `ClientThread.Stop()`：`_clientSocket.Close()` 全关。给读循环一个关闭信号，
    /// 同时摘掉写端发送端 ⇒ 读/写任务都退出（不是只半关写半端）。
    fn stop(&self) {
        let close = {
            let mut slot = self.close_slot();
            slot.take()
        };
        if let Some((_, close)) = close {
            let _ = close.send(true);
        }
        let _ = self.tx_slot().take();
    }
}

/// 后台连接事件（连接任务 / 读任务 / 写任务 → 监督循环）。
#[derive(Debug)]
enum LinkEvent {
    Connected { generation: u64, stream: TcpStream },
    ConnectRefused,
    ConnectTimedOut,
    ConnectFailed,
    Dead(u64),
}

/// 一条端点线的链路监督上下文（连接/重连 + 会话摘除 + 状态机）。
#[derive(Clone)]
struct LinkCtx {
    downstream: Downstream,
    sessions: Sessions,
    /// 诊断：会话键占用者（见 [`RouteOwners`]；不参与路由）。
    route_owner: RouteOwners,
    indexes: SessionIndexes,
    idle: IdleSessions,
    state: Arc<StdMutex<GateState>>,
    /// C# `ClientThread.LocalEndPoint` = `IPEndPoint(ServerAdress, GatePort)`（日志用）。
    local_endpoint: String,
    srv_addr: String,
    srv_port: u16,
    /// `TimedService.KeepAlive` 的判定周期（生产 10s；测试注入）。
    period: Duration,
    /// `[Integer] MaxItemSpeed`（下行 `SM_CHARSTATUSCHANGED` 的 `ItemSpeed` 夹取上限；
    /// `ClientSession.cs:971` 的 `HUtil32._MIN(Config.MaxItemSpeed, Series)`）。
    max_item_speed: i64,
    /// `GateShare.CheckServerTimeOutTime`（生产 3min；测试注入）。
    timeout_ms: i32,
    /// A3 牙注入：GM_CLOSE 写出前的人为延迟（`GM_CLOSE_DELAY_ENV`；生产恒 `None`）。
    gm_close_delay_ms: Option<u64>,
}

/// `ClientThread.cs:158`：`游戏网关[{LocalEndPoint}] 游戏引擎[{EndPoint}]链接成功.`
fn connected_log(local: &str, endpoint: &str) -> String {
    format!("游戏网关[{local}] 游戏引擎[{endpoint}]链接成功.")
}

/// `src/GameGate/Services/ClientThread.cs:210`：`游戏网关[{LocalEndPoint}] 游戏引擎[{GetEndPoint()}]断开链接.`
fn disconnected_log(local: &str, endpoint: &str) -> String {
    format!("游戏网关[{local}] 游戏引擎[{endpoint}]断开链接.")
}

/// C# `RestSessionArray()`（`src/GameGate/Services/ClientThread.cs:364`）：会话**保留**，但每个非空槽的
/// `Socket` 置 null ⇒ `ProcessIdleSession`（`:410-427`）的 `Socket != null` 门为假，
/// 这些会话**不再参与** 15 天空闲清理。等价物 = 把所有登记项标成 `idle_eligible = false`。
async fn detach_idle_sessions(idle: &IdleSessions) {
    for entry in idle.lock().await.values_mut() {
        entry.idle_eligible = false;
    }
}

/// `ClientThread.RunningState`（`src/GameGate/GateShare.cs:140`）：`GM_STOP` 后不再向该引擎分配新用户。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunningState {
    Waiting,
    Running,
    Stop,
}

/// 网关→GameSvr 链路状态（`ClientThread` 的 `GateReady` / `CheckServerFail` /
/// `CheckServerFailCount` / `CheckServerTick` / `RunningState`）。
struct GateState {
    running: RunningState,
    /// `GateReady`：连接建立后才发 `GM_CHECKCLIENT`（`src/GameGate/Services/ClientThread.cs:480`）。
    gate_ready: bool,
    /// `CheckServerFail`：连接失败/断开后置真，`GM_CHECKSERVER` 清假（`ClientThread.cs:155-191/268-271`）。
    check_server_fail: bool,
    /// `CheckServerFailCount`（oracle 是 `int`；比较上界为 `ushort.MaxValue`）。
    check_server_fail_count: u32,
    /// `CheckServerTick`：最近一次连接成功/收到 `GM_CHECKSERVER` 的时刻。
    last_server_tick: i32,
}

/// 一次 10s tick 的处置（`ClientThread.CheckConnectedState` 的状态判定与 I/O 分开，
/// 便于用注入时钟逐条钉住边界）。
#[derive(Debug, PartialEq, Eq)]
enum KeepaliveTick {
    /// `GateReady` ⇒ 发 `GM_CHECKCLIENT`，并把 `CheckServerFailCount` 清零。
    Send,
    /// GM_STOP 后的 10min 维护窗口已过（oracle 在此调用 `Start()`；本网关无下行重连，只照抄日志）。
    Maintenance,
    /// `CheckServerFail` ⇒ `Start()` 重连尝试（本线只照抄失败日志与计数，见 T-119）。
    RetryConnect { fail_count: u32 },
    /// 失败计数达到 `ushort.MaxValue` 之后（`ClientThread.cs:455-459`）。
    MaxRetries,
    /// `CheckServerTimeOut()` 首判 ⇒ 置 `CheckServerFail`、`Stop()`、计数、日志（`:463-474`）。
    TimeoutStop { fail_count: u32 },
    /// 不动作。
    Idle,
}

/// 一个被占用的会话槽：oracle `SessionInfo` 在本片用到的两个字段
/// （`SckHandle` 与所属会话；`SessionArray` 见 `ServerService.cs:131-147`）。
struct SlotOwner {
    sid: u16,
    handle: i32,
}

/// C# `ClientThread.SessionArray`（`new SessionInfo[GateShare.MaxSession]`）：
/// 槽位在**客户端断开**时回收（`ServerService.cs:166-209`）。
/// 槽满时 oracle **不拒绝新连接**：扫描循环结束后 `userSession` 停在最后一个非空槽，
/// 新会话拿到的是那个陈旧槽的 `SckHandle`（`allocate` 的返回值复刻该语义）。
struct SessionSlots {
    slots: Vec<Option<SlotOwner>>,
    /// 本线**在用**的 `SessionId` 集合（卡 `openmir2-sm-logon-cross-session-delivery`）。
    ///
    /// oracle 的 `GetSessionId`（`src/GameGate/Services/ClientThread.cs:128`）取 4 位随机数、
    /// **无唯一性检查**，`SessionContainer` 以它为下标 ⇒ 同线两条会话撞号时后者覆盖前者
    /// （下行按 `msg.session_id` 查表 ⇒ 前者的帧被投到后者的连接、前者写端被丢弃）。
    /// 本集合让分配**避开**在用键：撞号时改用下一个空闲 4 位值。线上字段仍是 4 位
    /// （`0..=9999`），客户端不可见该值 ⇒ 协议形状不变；这是相对 oracle 的**有意偏离
    /// （Intentional Deviation）**，不是「修复」：**理由** = 不偏离无法支撑目标并发
    /// （n=1000 会话 / 10^4 键空间，无撞号概率 ≈ 2.1e-22 ⇒ 必然出现同线会话键重复）；
    /// **影响面** = 读该键的只有网关↔GameSvr 内部 20B 头（`GM_OPEN`/`GM_DATA`/`GM_CLOSE`）
    /// 与网关侧 `SessionContainer`/`route_owner` 路由表——碰撞时后建连覆盖前建连的键，
    /// 前者下行帧被改投到后者连接、其写端被丢弃；偏离后双方各自保有路由。
    /// 登记为 D-18（见 `mir2-rs/tests/parity/whitelist.md`）。
    live_sids: std::collections::HashSet<u16>,
}

/// `SessionId` 的取值空间（`gen_session_id` 的 4 位十进制，`0..=9999`）。
const SESSION_ID_SPACE: u16 = 10_000;

impl SessionSlots {
    fn new(capacity: usize) -> Self {
        Self {
            slots: (0..capacity).map(|_| None).collect(),
            live_sids: std::collections::HashSet::new(),
        }
    }

    /// 给新会话分配一个**本线唯一**的 `SessionId`：候选值空闲就用它，否则顺序找下一个空闲值。
    /// 空间耗尽 ⇒ **fail-closed**：返回 `None`、计 `GAME_SID_EXHAUSTED`、记 `ERR`（带当前占用数），
    /// **不插入候选键、不覆盖既有会话**（卡 `openmir2-sessionid-exhaustion-fail-closed`，tier=R；
    /// oracle 语义是覆盖，见 D-18）。可达面：容量注入 > 10000（`MIR2_GAME_GATE_MAX_SESSION`）；
    /// 生产 `MaxSession = SESSION_ID_SPACE` 时 10000 键用尽必然无空槽 ⇒ 走「槽满借宿主」分支。
    fn claim_sid(&mut self, candidate: u16) -> Option<u16> {
        let mut sid = candidate % SESSION_ID_SPACE;
        for _ in 0..SESSION_ID_SPACE {
            if self.live_sids.insert(sid) {
                return Some(sid);
            }
            sid = (sid + 1) % SESSION_ID_SPACE;
        }
        GAME_SID_EXHAUSTED.fetch_add(1, Ordering::Relaxed);
        glog!(
            "ERR",
            "会话 SessionId 空间耗尽（{}/{} 在用）⇒ 拒绝新会话（fail-closed，不覆盖既有会话）candidate={candidate}",
            self.live_sids.len(),
            SESSION_ID_SPACE
        );
        None
    }

    /// 分配：首个空槽；全满则照 oracle 返回**最后一个非空槽**的 `SckHandle`
    /// 与宿主会话 id（新会话不入槽）。返回 `(slot_handle, donor, 最终 sid)`；
    /// `None` = `SessionId` 空间耗尽（fail-closed：`?` 在占槽**之前**返回 ⇒ 槽与键集合都不动）。
    fn allocate(&mut self, sid: u16, handle: i32) -> Option<(i32, Option<u16>, u16)> {
        if let Some(idx) = self.slots.iter().position(Option::is_none) {
            let sid = self.claim_sid(sid)?;
            self.slots[idx] = Some(SlotOwner { sid, handle });
            return Some((handle, None, sid));
        }
        match self.slots.last().and_then(Option::as_ref) {
            // 槽满分支的新会话不登记路由（复用宿主），故不占用新的 `SessionId` 键。
            Some(owner) => Some((owner.handle, Some(owner.sid), sid)),
            // 容量为 0（仅测试注入；oracle 的 10000 不会走这里）。
            None => Some((handle, None, sid)),
        }
    }

    /// 断开回收：只清**属于该会话**的槽（oracle 按 `ConnectionId` 匹配，`ServerService.cs:166-201`；
    /// 槽满分支的新会话从未入槽，因此不得误清宿主槽），并释放它的 `SessionId` 键。
    fn release(&mut self, sid: u16) {
        if let Some(slot) = self
            .slots
            .iter_mut()
            .find(|s| matches!(s, Some(o) if o.sid == sid))
        {
            *slot = None;
            // 只有**确实占有槽**的会话才释放键（槽满分支的 sid 从未登记）。
            self.live_sids.remove(&sid);
        }
    }

    #[cfg(test)]
    fn active(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }
}

/// RAII：`client_loop` 的任何退出路径（含 `?` 早退）都回收槽位（B-4）。
struct SlotGuard {
    slots: Arc<StdMutex<SessionSlots>>,
    sid: u16,
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        if let Ok(mut slots) = self.slots.lock() {
            slots.release(self.sid);
        }
    }
}

/// 绑定一个端点的对外监听（卡 `openmir2-login-srv-bind-addr` A2 审计）：**按 conf
/// `GateAddressN` 字面绑定**（缺省回退链终点即 `0.0.0.0`）——与 C# GameGate 同语义
/// （生产实况：conf GateAddress1=127.0.0.1 ⇒ 监听 127.0.0.1:7200）。conf 含不可本机
/// 绑定地址 ⇒ bind 报错 fail-loud（M1④），与 C# 字面绑定同判。A2 牙钉住本 parity。
async fn bind_endpoint_listener(ep: &config::Endpoint) -> std::io::Result<TcpListener> {
    TcpListener::bind((ep.gate_addr.as_str(), ep.gate_port)).await
}

#[allow(clippy::too_many_lines)] // 端点循环：连接/状态/槽表/两个任务；拆函数只会多传一坨 Arc
async fn run_inner(args: &[String]) -> Result<()> {
    let conf = args
        .first()
        .map_or_else(config::default_path, std::path::PathBuf::from);
    let cfg = config::load(&conf)?;
    let gate_rules = rules::GateRules {
        chat_interval_enabled: cfg.chat_interval_enabled,
        chat_interval_ms: cfg.chat_interval_ms,
        speed: cfg.speed.clone(),
    };
    // 测试注入（生产环境不设这两个变量 ⇒ oracle 口径：10000 槽 / 10s 心跳）。
    let max_session = std::env::var(MAX_SESSION_ENV)
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(MAX_SESSION);
    let keepalive_ms = std::env::var(KEEPALIVE_ENV)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(KEEPALIVE_MS);
    let check_server_timeout_ms = std::env::var(CHECK_SERVER_TIMEOUT_ENV)
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(i64::from(CHECK_SERVER_TIMEOUT_MS));
    let session_idle_ms = std::env::var(SESSION_IDLE_ENV)
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(i64::from(SESSION_IDLE_MS));
    let session_sweep_ms = std::env::var(SESSION_SWEEP_ENV)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(SESSION_SWEEP_MS);
    // A3 牙注入（见 `GM_CLOSE_DELAY_ENV`；不设 ⇒ None ⇒ 零行为变化）。
    let gm_close_delay_ms = std::env::var(GM_CLOSE_DELAY_ENV)
        .ok()
        .and_then(|v| v.parse::<u64>().ok());
    // 关服测试钩子（A3 牙，见 `SHUTDOWN_TRIGGER_ENV`；不设 ⇒ None ⇒ 该分支永不触发）。
    let shutdown_trigger = std::env::var_os(SHUTDOWN_TRIGGER_ENV).map(std::path::PathBuf::from);
    if let Some(trigger) = &shutdown_trigger {
        glog!(
            "INF",
            "测试注入：关服触发文件 {}（出现即走与真实信号同一关服路径）",
            trigger.display()
        );
    }
    if max_session != MAX_SESSION
        || keepalive_ms != KEEPALIVE_MS
        || check_server_timeout_ms != i64::from(CHECK_SERVER_TIMEOUT_MS)
        || session_idle_ms != i64::from(SESSION_IDLE_MS)
        || session_sweep_ms != SESSION_SWEEP_MS
    {
        glog!(
            "INF",
            "测试注入：MaxSession={max_session} KeepAlive={keepalive_ms}ms CheckServerTimeOut={check_server_timeout_ms}ms SessionIdle={session_idle_ms}ms Sweep={session_sweep_ms}ms"
        );
    }
    glog!(
        "INF",
        "游戏网关启动：{} 组端点（config={}）",
        cfg.endpoints.len(),
        conf.display()
    );
    // 卡 `openmir2-close-attr-hardening` scope 4：二进制-源码一致性锚（编译期 rev + 退出分支数）。
    glog!("INF", "{}", close_attr::anchor_line());

    // **心跳汇总**（卡 openmir2-entry-telemetry）：每 10s 一行；与上一行完全相同就不打，
    // 空载不刷屏。进程被强杀（Ctrl-C / Stop-Process）时最多丢最后一个 10s 窗口，
    // 正好补上「整千帧才打印」在短跑/尾段丢不掉也等不到的问题。
    tokio::spawn(async {
        let mut last = String::new();
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            let line = telemetry::summary_line();
            if line != last {
                glog!("INF", "{}", line);
                last = line;
            }
        }
    });

    // 关服广播（卡 `openmir2-gate-graceful-shutdown`）：用 `watch` 而不是 `Notify`——广播值是
    // 单调状态，迟到的接收者 `changed()` 也会立刻看到「已关服」，不会因为错过一次唤醒就挂死。
    // 所有服务循环（accept / link / session_sweep）都持有接收端；生产不设触发文件、没收到信号时
    // 它们的行为与改造前逐字节相同（`changed()` 永远 pending）。
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let mut tasks = Vec::new();
    for (i, ep) in cfg.endpoints.into_iter().enumerate() {
        let sessions: Sessions = Arc::new(Mutex::new(HashMap::new()));
        // 诊断：会话键占用者（卡 sm-logon-cross-session-delivery；默认只做登记、不打日志）。
        let route_owner: RouteOwners = Arc::new(Mutex::new(HashMap::new()));
        // 会话→引擎侧索引（`SvrListIdx`；由 `GM_SERVERUSERINDEX` 下发）
        let indexes: SessionIndexes = Arc::new(Mutex::new(HashMap::new()));
        // 会话槽表（`ClientThread.SessionArray`）与本线引擎状态（`GateReady`/`RunningState`）。
        let slots = Arc::new(StdMutex::new(SessionSlots::new(max_session)));
        // 空闲清理登记（`SessionArray` 的非空槽 + `ReceiveTick`）。
        let idle: IdleSessions = Arc::new(Mutex::new(HashMap::new()));
        let state = Arc::new(StdMutex::new(GateState {
            running: RunningState::Waiting,
            gate_ready: false,
            check_server_fail: false,
            check_server_fail_count: 0,
            last_server_tick: now_ms(),
        }));
        // 下行链路：启动时连不上 GameSvr 即失败退出（M1④）；运行期断链由 `link_loop` 重连。
        let downstream = Downstream::new(ep.srv_addr.clone(), ep.srv_port);
        let initial = TcpStream::connect((ep.srv_addr.as_str(), ep.srv_port))
            .await
            .with_context(|| {
                format!(
                    "连接游戏服务 {}:{} 失败（M1④：缺服务要明确报错退出）",
                    ep.srv_addr, ep.srv_port
                )
            })?;
        initial.set_nodelay(true).ok();
        let link_ctx = LinkCtx {
            downstream: downstream.clone(),
            sessions: Arc::clone(&sessions),
            route_owner: Arc::clone(&route_owner),
            indexes: Arc::clone(&indexes),
            idle: Arc::clone(&idle),
            state: Arc::clone(&state),
            // C# `ClientThread.LocalEndPoint = IPEndPoint(ServerAdress, GatePort)`（日志用）。
            local_endpoint: format!("{}:{}", ep.gate_addr, ep.gate_port),
            srv_addr: ep.srv_addr.clone(),
            srv_port: ep.srv_port,
            period: Duration::from_millis(keepalive_ms),
            max_item_speed: cfg.max_item_speed,
            timeout_ms: i32::try_from(check_server_timeout_ms).unwrap_or(i32::MAX),
            gm_close_delay_ms,
        };
        // `ClientThread.ClientSocketConnect`：GateReady/Connected/Runing + RestSessionArray + 日志。
        // 首连在绑定监听**之前**登记，避免 accept 抢在 GateReady 之前（M1④ 的启动门）。
        let (link_events, link_events_rx) = mpsc::unbounded_channel();
        let generation = downstream.next_generation();
        on_connected(&link_ctx, generation, initial, &link_events).await;
        // `TimedService.KeepAlive`（判定周期 + `CheckConnectedState`）与断链重连在本任务里跑。
        let link_shutdown = shutdown_rx.clone();
        tasks.push(tokio::spawn(async move {
            link_loop(link_ctx, link_events, link_events_rx, link_shutdown).await;
            Ok::<(), anyhow::Error>(())
        }));
        // `TimedService.ClearIdleSession`（120s 扫描 / 15 天阈值）在本线独立任务里跑。
        let sweep_idle = Arc::clone(&idle);
        let sweep_shutdown = shutdown_rx.clone();
        tasks.push(tokio::spawn(async move {
            session_sweep_loop(
                sweep_idle,
                Duration::from_millis(session_sweep_ms),
                i32::try_from(session_idle_ms).unwrap_or(i32::MAX),
                sweep_shutdown,
            )
            .await;
            Ok::<(), anyhow::Error>(())
        }));

        let listener = bind_endpoint_listener(&ep).await.with_context(|| {
            format!("绑定 {}:{} 失败（端口被占？）", ep.gate_addr, ep.gate_port)
        })?;
        // `src/GameGate/Conf/ConfigManager.cs:18`：`GateList[i].ServiceId = (byte)i`
        // ⇒ 第 i 组端点的线号就是 i（合成登录包的第 7 段用它）。
        let service_id = u8::try_from(i).unwrap_or(0);
        glog!(
            "INF",
            "{}",
            endpoint_started_line(&ep.gate_addr, ep.gate_port, service_id)
        );
        let gate_ctx = GateCtx {
            gate_addr: ep.gate_addr.clone(),
            gate_port: ep.gate_port,
            service_id,
            sessions,
            route_owner,
            indexes,
            idle,
            downstream,
            gate_rules: gate_rules.clone(),
            nom_client_packet_size: cfg.nom_client_packet_size,
        };
        let accept_shutdown = shutdown_rx.clone();
        tasks.push(tokio::spawn(accept_loop(
            listener,
            gate_ctx,
            slots,
            state,
            accept_shutdown,
        )));
    }

    // ---- 关服入口（卡 `openmir2-gate-graceful-shutdown` A1/A2）-----------------------
    //
    // A1：真实信号（`wait_for_shutdown_signal`：Windows `CTRL_BREAK`/`CTRL_C`/关窗/关机，
    //     Unix `SIGINT`/`SIGTERM`）或测试触发文件，**任一**到达即进入关服路径；两者都没有时
    //     这个 `select!` 永远 pending ⇒ 默认路径与改造前一致（`run_inner` 仍靠运行期被杀退出）。
    // A2 关服语义（本注释与 `docs/issues/openmir2-gate-graceful-shutdown.md` 同一份口径）：
    //   - **先停止接受新连接、停掉后台循环；不排空在飞会话**。所有服务循环在 `watch` 上看到
    //     关服后返回；`client_loop` 任务不做收尾（它们随运行期销毁，等价于进程退出）。
    //   - 因此关服时**在飞会话不会计入 `record_close`**：关服断言的 `delta_sessions` 等于
    //     触发时点的在飞数，这是**预期口径**，不是违例；本路径显式打一行
    //     `CLOSE_ATTR_SHUTDOWN in_flight=…` 归因，`CLOSE_ATTR_ASSERT_MISMATCH` 的差值与它
    //     必须对得上（断言在更晚时点取快照，收尾中的会话只会让差值更小，不会更大）。
    //   - C# oracle 的 GameGate 没有关服收尾流程（进程被杀即结束）；本路径只补齐「让
    //     `run_inner` 返回、跑 `run_with_args` 的关服断言与终值行」，不改任何会话协议语义。
    let trigger = tokio::select! {
        () = wait_for_shutdown_signal() => "signal",
        () = wait_shutdown_trigger_file(shutdown_trigger.clone()) => "test-hook",
    };
    glog!(
        "INF",
        "收到关服信号（{trigger}）：停止接受新连接与后台循环，不排空在飞会话"
    );
    let id_at_shutdown = close_attr::identity();
    let in_flight = id_at_shutdown
        .registered
        .saturating_sub(id_at_shutdown.close_total);
    glog!(
        "INF",
        "CLOSE_ATTR_SHUTDOWN trigger={trigger} in_flight={in_flight} registered={} close_total={} note=in_flight_not_drained",
        id_at_shutdown.registered,
        id_at_shutdown.close_total
    );
    let _ = shutdown_tx.send(true);
    for t in tasks {
        let _ = t.await;
    }
    Ok(())
}

/// 等待一条关服信号（卡 `openmir2-gate-graceful-shutdown` A1）。
///
/// 与 game-svr 的 `wait_for_shutdown_signal`（`bins/game-svr/src/lib.rs`）同一信号集合：
///
/// - **Windows**：`CTRL_C_EVENT` / `CTRL_BREAK_EVENT` / `CTRL_CLOSE_EVENT`（关控制台窗口）/
///   `CTRL_SHUTDOWN_EVENT`（注销/关机）；
/// - **Unix**：`SIGINT`（Ctrl+C）/ `SIGTERM`；
/// - 其它平台：永远 pending（不把「平台不支持」误当成关服）。
///
/// **注册失败 ≠ 收到信号**：`tokio::signal` 的流在注册失败时以 Err 就绪（例如没有控制台），
/// 直接 `_ =` 会让网关一启动就「优雅退出」。这里把注册失败落成 pending（照 game-svr 的
/// 「只等 Ctrl+C」口径），只认真正到达的信号。
async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    () = ctrl_c_or_pending() => {}
                    _ = term.recv() => {}
                }
            }
            Err(e) => {
                glog!("WRN", "注册 SIGTERM 失败（{e}）⇒ 只等 Ctrl+C");
                ctrl_c_or_pending().await;
            }
        }
    }
    #[cfg(windows)]
    {
        use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_shutdown};
        let mut brk = ctrl_break().ok();
        let mut close = ctrl_close().ok();
        let mut shutdown = ctrl_shutdown().ok();
        tokio::select! {
            () = ctrl_c_or_pending() => {}
            () = async {
                match brk.as_mut() {
                    Some(s) => { s.recv().await; }
                    None => std::future::pending::<()>().await,
                }
            } => {}
            () = async {
                match close.as_mut() {
                    Some(s) => { s.recv().await; }
                    None => std::future::pending::<()>().await,
                }
            } => {}
            () = async {
                match shutdown.as_mut() {
                    Some(s) => { s.recv().await; }
                    None => std::future::pending::<()>().await,
                }
            } => {}
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::future::pending::<()>().await;
    }
}

/// Ctrl+C 流；注册失败（无控制台等）⇒ 永不就绪（注册失败不是关服信号）。
async fn ctrl_c_or_pending() {
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// 关服测试钩子（A3 牙）：轮询触发文件，出现即返回（与真实信号汇入同一个 `select!`）。
/// 不设路径 ⇒ 永远 pending ⇒ 生产零行为变化。只在测试注入时每 [`SHUTDOWN_TRIGGER_POLL_MS`]
/// 做一次 `stat`，跑在 tokio 任务里，`exists()` 的代价可忽略。
async fn wait_shutdown_trigger_file(path: Option<std::path::PathBuf>) {
    match path {
        Some(path) => loop {
            if path.exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(SHUTDOWN_TRIGGER_POLL_MS)).await;
        },
        None => std::future::pending::<()>().await,
    }
}

/// 端点启动行（含线号）：线号 = 该端点的 `ServiceId`，也是 game-svr 侧的 `GateIdx` ——
/// per-line 统计/日志（`event=gate_backpressure_summary gate=N`、`gate_stats.ndjson` 的 `gate`）
/// 靠它把「端点端口 ↔ 统计行」对上（卡 `openmir2-gateway-throughput-pipeline` 方案 S 的观测面）。
fn endpoint_started_line(gate_addr: &str, gate_port: u16, service_id: u8) -> String {
    format!("游戏网关[{gate_addr}:{gate_port}]已启动（线号 {service_id}）...")
}

/// 一条端点线的共享上下文：把「监听标识 + 下游发送端 + 会话表 + 规则」打包，
/// 免得每个函数都排一长串参数（clippy `too_many_arguments`）。
#[derive(Clone)]
struct GateCtx {
    /// 监听地址（只用于日志与 `SessionId` 播种，见 `gen_session_id`）。
    gate_addr: String,
    /// 监听端口（同上）。
    gate_port: u16,
    /// 该端点的线号（`src/GameGate/Conf/ConfigManager.cs:18`：`GateList[i].ServiceId = (byte)i`）——
    /// 合成登录包的第 7 段（`ClientSession.cs:1203`）。
    service_id: u8,
    /// 本线会话表：`SessionId → 该客户端连接的发送端`。
    sessions: Sessions,
    /// 诊断：会话键占用者（见 [`RouteOwners`]；不参与路由）。
    route_owner: RouteOwners,
    /// 本线会话→引擎侧索引（`SvrListIdx`）。
    indexes: SessionIndexes,
    /// 空闲清理登记（`SessionArray` 的非空槽）。
    idle: IdleSessions,
    /// 本线到 GameSvr 的链路句柄（断链期间发送静默丢弃，照 `ClientThread.Send`）。
    downstream: Downstream,
    /// 本线生效的网关规则（速度/间隔）。
    gate_rules: rules::GateRules,
    /// `[Integer] NomClientPacketSize`（登录后超限帧只丢不关；照 oracle 带默认读取）。
    nom_client_packet_size: usize,
}

/// 一帧的处置结果（读循环据此决定下一步）。
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// 处理完毕（含已转发），继续读下一帧。
    Next,
    /// 登录帧通过——已按 `ClientSession.cs:1199-1224` 补发合成登录包。
    LoggedIn,
    /// 按 oracle 剔除/关闭该会话（附日志原因）。
    Close(String),
    /// 静默丢弃（不转发）：聊天间隔未到（`ClientSession.cs:492-495`）或 move/attack/spell
    /// 速度规则判丢（`ClientSession.cs:243-262` 等分支的 `return`）。
    Drop,
}

/// 客户端 face：接受连接并为每个会话分配 `SessionId`。
#[allow(clippy::too_many_lines)] // 与 oracle 的 Connect 回调一一对应（停服分支/槽满分支/登记）
async fn accept_loop(
    listener: TcpListener,
    ctx: GateCtx,
    slots: Arc<StdMutex<SessionSlots>>,
    state: Arc<StdMutex<GateState>>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<()> {
    loop {
        // 关服（A2）：立刻停止接受新连接；在飞会话不排空（见 `run_inner` 关服入口注释）。
        let (sock, peer) = tokio::select! {
            _ = shutdown.changed() => return Ok(()),
            accepted = listener.accept() => accepted.context("accept 失败")?,
        };
        sock.set_nodelay(true).ok();
        // `ServerService.cs:123-129`：GM_STOP 后 `ServerManager.GetClientThread` 找不到
        // `RunningState.Runing` 的实例 ⇒ 不建会话、不发 `GM_OPEN`，也**不关**客户端连接
        // （socket 留在服务端）。客户端此后的上行同样没有会话可路由（照 oracle 静默丢弃）。
        let stopped = state
            .lock()
            .is_ok_and(|s| s.running != RunningState::Running);
        if stopped {
            glog!(
                "DBG",
                "获取GameSvr服务器实例失败，请确认GameGate和GameSvr是否链接正常。"
            );
            tokio::spawn(async move {
                let mut sock = sock;
                let mut buf = [0u8; 4096];
                loop {
                    match sock.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                }
            });
            continue;
        }
        let Some(handle) = raw_socket_i32(&sock) else {
            // oracle `src/GameGate/Services/ServerService.cs:141` `e.Socket.Handle.ToInt32()` 对
            // 超出 int32 的句柄抛 OverflowException（发生在写 `SessionArray[nIdx]`/`GM_OPEN` 之前
            // ⇒ 不建会话、不发 GM_OPEN）。Rust 保守等价：WRN + 丢弃该连接（drop sock），不 panic。
            glog!(
                "WRN",
                "客户端 socket handle 超出 int32 范围（oracle Socket.Handle.ToInt32() 抛 OverflowException）⇒ 拒连 peer={peer}"
            );
            continue;
        };
        let candidate = gen_session_id(&format!("{peer}|{}|{}", ctx.gate_addr, ctx.gate_port));
        // `ServerService.cs:131-147`：找首个空槽；全满则返回**最后一个非空槽**的 SckHandle
        // （`donor` 是那个宿主会话，复用其下行路由，见 `client_loop`）。
        // 卡 `openmir2-sm-logon-cross-session-delivery`（D-18）：同一把锁里给本线挑一个**唯一**的
        // `SessionId`（oracle 无此检查 ⇒ 撞号时后建连覆盖前建连的会话键）。
        let mut live_now = 0u64;
        let mut max_slots = 0u64;
        let allocated = match slots.lock() {
            Ok(mut table) => {
                let out = table.allocate(candidate, handle);
                if out.is_some() {
                    live_now = u64::try_from(table.live_sids.len()).unwrap_or(u64::MAX);
                    max_slots = u64::try_from(table.slots.len()).unwrap_or(u64::MAX);
                }
                // `allocate` 返回 `(slot_handle, donor, sid)`；本处按 `(sid, slot_handle, donor)` 收口
                //（与 `Err` 兜底臂同形），供下方 let-else 解构。
                out.map(|(slot_handle, donor, sid)| (sid, slot_handle, donor))
            }
            Err(_) => Some((candidate, handle, None)),
        };
        // 卡 `openmir2-sessionid-exhaustion-fail-closed`（tier=R）：SessionId 空间耗尽 ⇒
        // **fail-closed**——拒绝新会话（drop socket 关连接），绝不回落候选值覆盖既有会话的
        // 会话键。ERROR 与 `GAME_SID_EXHAUSTED` 计数已在 `claim_sid` 内落（带当前占用数）。
        let Some((sid, slot_handle, donor)) = allocated else {
            glog!(
                "ERR",
                "拒绝新连接: {peer} (socket={handle})（SessionId 空间耗尽，fail-closed）"
            );
            continue;
        };
        {
            use std::sync::atomic::Ordering::Relaxed;
            let total = GAME_ACCEPTS.fetch_add(1, Relaxed) + 1;
            if donor.is_some() {
                GAME_FULL.fetch_add(1, Relaxed);
            }
            let mut cur = GAME_SESSIONS_MAX.load(Relaxed);
            while live_now > cur {
                match GAME_SESSIONS_MAX.compare_exchange(cur, live_now, Relaxed, Relaxed) {
                    Ok(_) => break,
                    Err(observed) => cur = observed,
                }
            }
            if total.is_multiple_of(100) {
                glog!(
                    "INF",
                    "GAME_GATE_ADMISSION total={} accepted={} full={} sid_exhausted={} max_slots={} sessions_now={} sessions_max={} sid={}",
                    total,
                    total,
                    GAME_FULL.load(Relaxed),
                    GAME_SID_EXHAUSTED.load(Relaxed),
                    max_slots,
                    live_now,
                    GAME_SESSIONS_MAX.load(Relaxed),
                    sid
                );
            }
        }
        if sid != candidate {
            glog!(
                "WRN",
                "会话 SessionId 撞号：candidate={candidate} ⇒ 改用空闲值 {sid}（{peer}）"
            );
        }
        glog!("INF", "开始连接: {peer} (SessionId={sid} socket={handle})");
        let ctx = ctx.clone();
        let slots = Arc::clone(&slots);
        tokio::spawn(async move {
            if let Err(e) = client_loop(
                sock,
                sid,
                slot_handle,
                handle,
                donor,
                peer.to_string(),
                ctx,
                slots,
            )
            .await
            {
                glog!("WRN", "客户端[{peer}]会话结束: {e:#}");
            }
        });
    }
}

/// 登记一条客户端会话的下行路由（`SessionContainer.AddSession` 的落地）。
///
/// 卡 `openmir2-sm-logon-cross-session-delivery`（D-18）：`SessionId` 已由
/// [`SessionSlots::claim_sid`] 保证本线唯一，这里仍保留一次占用者观测——若将来有人把
/// 唯一性去掉，`collision=1` 会立刻在日志里现形（路由语义仍按 `sessions` 覆盖，与 oracle 同）。
async fn register_session(
    ctx: &GateCtx,
    sid: u16,
    handle: i32,
    peer: &str,
    route: Option<SessionRoute>,
) {
    let Some(route) = route else {
        return;
    };
    let prev = ctx.route_owner.lock().await.get(&sid).cloned();
    if misdeliver_log_enabled() {
        glog!(
            "INF",
            "MISDELIVER_ACCEPT peer={peer} sid={sid} handle={handle} collision={} owner_peer={}",
            u8::from(prev.is_some()),
            owner_label(prev.as_ref())
        );
    }
    ctx.route_owner
        .lock()
        .await
        .insert(sid, (handle, peer.to_string()));
    ctx.sessions.lock().await.insert(sid, route);
}

/// 读循环退出原因（`client_loop` 里每个 `break` 落一个明确取值）。
enum CloseExit {
    /// 客户端 socket 读到 EOF（对端先发 FIN）。
    ClientFin,
    /// 空闲清理发来关闭信号（`ProcessIdleSession` 等价物）。
    IdleSweep,
    /// 网关规则/登录解析要求关会话（`Step::Close`）。
    RuleClose,
    /// 客户端 socket 读出错（带 errno）。
    ReadError(std::io::Error),
    /// `handle_frame` 返回 Err（当前恒为非 io 错误）⇒ 不猜，落 `unknown`。
    FrameError,
}

impl CloseExit {
    /// 稳定分支名（卡 `openmir2-close-attr-hardening` scope 1：全字段行的 `exit=` 列；
    /// 也给 `CloseAttrAnchor exits=` 计数牙用）。
    fn name(&self) -> &'static str {
        match self {
            Self::ClientFin => "client_fin",
            Self::IdleSweep => "idle_sweep",
            Self::RuleClose => "rule_close",
            Self::ReadError(_) => "read_error",
            Self::FrameError => "frame_error",
        }
    }
}

/// 退出原因 → 归因（纯判定；测试可逐个钉住，不必起网络）。
///
/// 优先级：已被 game-svr `GM_CLOSE` 墓碑化（`initiator == Tombstone`）时不看后续退出原因——
/// 服务端先发起，之后客户端 FIN / 空闲扫除都只是收尾（否则「谁先发 FIN」被误记成 client_fin）。
fn classify_close(initiator: u8, exit: &CloseExit) -> (close_attr::CloseReason, Option<i32>) {
    use close_attr::CloseReason as R;
    if R::from_code(initiator) == R::Tombstone {
        return (R::Tombstone, None);
    }
    match exit {
        CloseExit::ClientFin => (R::ClientFin, None),
        CloseExit::IdleSweep => (R::Timeout, None),
        CloseExit::RuleClose => (R::ServerKick, None),
        CloseExit::ReadError(e) => (R::Error, e.raw_os_error()),
        // 未分类的 handle_frame 错误落 unknown（不猜成 client_fin）。
        CloseExit::FrameError => (R::Unknown, None),
    }
}

#[cfg(test)]
thread_local! {
    /// 牙②注入开关（默认 false；只影响当前测试线程的 handle_frame）。
    static INJECT_FRAME_ERROR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 牙②：打开当前线程的 FrameError 注入（`cfg(test)`；配合 current_thread 测试运行时）。
#[cfg(test)]
fn inject_frame_error_for_test() {
    INJECT_FRAME_ERROR.with(|c| c.set(true));
}

fn frame_error_injected() -> bool {
    #[cfg(test)]
    {
        INJECT_FRAME_ERROR.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// 牙④：五个退出分支的构造样本（新增分支必须同时加到这里，否则锚测试红）。
#[cfg(test)]
fn close_exit_samples() -> Vec<CloseExit> {
    vec![
        CloseExit::ClientFin,
        CloseExit::IdleSweep,
        CloseExit::RuleClose,
        CloseExit::ReadError(std::io::Error::from_raw_os_error(1)),
        CloseExit::FrameError,
    ]
}

/// 单客户端会话：登记会话表 → 发 `GM_OPEN` → 逐帧处置 → 断开发 `GM_CLOSE`。
#[allow(clippy::too_many_arguments)] // sid/handle/槽 handle/宿主/对端 都是 oracle 同名概念
#[allow(clippy::too_many_lines)] // 登记→读循环→离开三段与 oracle `ClientSession` 生命周期一一对应
async fn client_loop(
    sock: TcpStream,
    sid: u16,
    slot_handle: i32,
    handle: i32,
    donor: Option<u16>,
    peer: String,
    ctx: GateCtx,
    slots: Arc<StdMutex<SessionSlots>>,
) -> Result<()> {
    // 卡 `openmir2-close-attr-hardening` scope 3：会话登记计数与「退出必记一次 close」同源。
    close_attr::note_session_registered();
    // 任何退出路径（含下面的 `?` 早退）都回收槽位。
    let _slot_guard = SlotGuard { slots, sid };
    let (mut rd, mut wr) = sock.into_split();
    let (tx, mut rx) = mpsc::unbounded_channel::<(Vec<u8>, u16)>();
    // C# `SessionInfo.ReceiveTick`（`ClientSession.ProcessSessionPacket` 首行刷新）。
    let last_recv_ms = Arc::new(AtomicI32::new(now_ms()));
    // `ProcessIdleSession` 的 `Socket.Close()` 等价物：唤醒读循环 ⇒ 退出时关 socket、发 `GM_CLOSE`。
    let (close_tx, mut close_rx) = watch::channel(false);
    // 卡 `openmir2-session-close-attribution`：本会话的拆除发起方。读循环退出时消费；
    // game-svr 的 `GM_CLOSE`（`handle_server_message`）会先把它置成 `Tombstone`。
    let initiator = Arc::new(AtomicU8::new(close_attr::CloseReason::Unknown.code()));
    // 槽满复用时，新会话在 oracle 里绑的是**宿主的** `SessionInfo`：下行仍经宿主的
    // `ConnectionId` 发出（`ClientSession.cs:908`）。宿主已断开（槽已释放）⇒ oracle 的
    // `Session.Socket == null` 静默丢弃；这里不登记新键，让 `handle_server_message` 走
    // 「会话不存在，丢弃下行」分支。
    let route_tx = match donor {
        None => Some(tx),
        Some(donor_sid) => ctx
            .sessions
            .lock()
            .await
            .get(&donor_sid)
            .map(|r| r.tx.clone()),
    };
    // 每会话的规则状态：聊天计时 + 三条速度规则的计时 + 延时消息队列
    // （C# `ClientSession` 里的 `gameSpeed` / `SayMsgTick` / `MsgList`）。
    // 速度状态同时挂进 `SessionRoute`：下行 `GM_DATA`（`deliver_gm_data`）在转发前按 oracle
    // `ProcessServerPacket` 更新 `ItemSpeed/SvrObjectId/SM_RUSH`，客户端帧规则读同一份状态。
    let speed = Arc::new(StdMutex::new(rules::SpeedState::new(now_ms())));
    let route = route_tx.map(|tx| SessionRoute {
        tx,
        initiator: Arc::clone(&initiator),
        speed: Arc::clone(&speed),
    });
    let mut session = SessionRules {
        chat: rules::ChatThrottle::new(now_ms()),
        // 三个 tick 的初值 = 会话创建时刻（`SessionSpeedRule()` 构造函数）。
        speed,
    };

    // 回写任务：把下行读循环已经拼好的**客户端帧**（`#…!`，见 `client_frame`）原样写给客户端
    let writer = tokio::spawn(async move {
        while let Some((buf, ident)) = rx.recv().await {
            if wr.write_all(&buf).await.is_err() {
                // **遥测**：下行写客户端 socket 失败（原实现静默 break，与 774→759 的缺口相关）。
                telemetry::record_downlink_write_fail(ident);
                break;
            }
            let _ = wr.flush().await;
        }
    });

    // 新玩家进游戏：GM_OPEN(session_id, socket=handle, session_index=0, pack_length=IP 串长度) + body=IP
    // （实机取证确认；协议梳理 §7.5）
    let ip_bytes = ip_bytes(&peer);
    let open = ServerMessage {
        packet_code: grobal2::PacketCode,
        socket: slot_handle,
        session_id: sid,
        ident: u16::from(grobal2::GM_OPEN),
        session_index: 0,
        pack_length: i32::try_from(ip_bytes.len()).unwrap_or(i32::MAX),
    };
    ctx.downstream.send_internal(open, &ip_bytes);
    // oracle 顺序：先 `UserEnter`（发 GM_OPEN）、后 `SessionContainer.AddSession`
    // （`ServerService.cs:147-159`）⇒ 这里同样**在发送之后**登记会话与空闲项；
    // 发送不再可失败（断链时按 `Send` 的 `Online` 门静默丢弃），也就不存在失败早退的泄漏路径。
    register_session(&ctx, sid, handle, &peer, route).await;
    // 只有**占槽**的会话进入 `SessionArray` 的空闲清理面（槽满复用分支不新增 SessionInfo）。
    if donor.is_none() {
        ctx.idle.lock().await.insert(
            sid,
            IdleEntry {
                last_recv_ms: Arc::clone(&last_recv_ms),
                idle_eligible: true,
                close: close_tx.clone(),
            },
        );
    }

    // 读循环：**客户端 face 无定长头**，一次 read 就是**一帧**（`#…!`）——照 oracle
    // （`ServerService.Initialize()` 的 TcpService 不挂 `DataHandlingAdapter` ⇒
    // `ClientSession.ProcessSessionPacket` 直接吃一次 read 的字节），这里也没有跨 read 的
    // 重组缓冲。因此帧被 TCP 拆开/合并时**既不拼回、也不一律剔除**，后果按片段长度分叉：
    //
    // 拆帧（一个 `#…!` 跨两次 read，两段各自按「一次 read 一帧」独立处理；`deCodeLen` 只由
    // 本次片段长度决定——`EncryptUtil.DecodeSpan` / `edcode::decode` 对截断流不报错，只产出垃圾字节）：
    // - 登录后、片段 < `CommandFixedLength`（16 字节）：长度 1 当心跳丢弃；其余 `Socket.Close()` 关会话。
    // - 登录后、16–18 字节：剥壳（`destinationSpan[2..^1]`）后 `tempBuff` 剩 13–15 字节，
    //   `deCodeLen` = 9/10/11 < 12 ⇒ 关会话。
    // - 登录后、≥19 字节（且 ≤ `NomClientPacketSize`，现网默认 400）：长度门全过，截断编码流解成
    //   垃圾字节；垃圾 `Ident` 不命中任何 `CM_*` case 时，oracle 那个没有 `default` 的
    //   `switch (clientMessage.Ident)` **顺序贯穿**到转发代码（这里的 `_ => Forward` 等价），
    //   把这段垃圾以 `GM_DATA` 转发给 GameSvr（极小概率命中某个 `CM_*` 时按该分支规则处置）；
    //   超过 `NomClientPacketSize` 则只记日志、丢帧。
    // - 登录前（`ProcessSessionPacket` 的 `else` 分支）：≥4 字节走 `EDCode.DeCodeString` →
    //   `ClientLogin`，失败即 `Kick(1)` 剔除；≤3 字节都到不了 `ClientLogin` —— 1–2 字节时
    //   `destinationSpan[2..(packetLen-1)]` 越界（`[2..0]`/`[2..1]`）、3 字节时 `[2..2]` 是空
    //   payload、被 `DeCodeString(ReadOnlySpan<byte>)` 的 `IsEmpty` 检查抛
    //   `ArgumentNullException`，两条异常都被 `ServerManager` 的 catch 吞掉（只记日志）
    //   ⇒ 丢帧、会话存活（对应 `classify_frame` 的 `frame.len() <= 3` ⇒ `Ignore`）。
    //   3 字节这条的旧实现偏差与修复见卡 `openmir2-game-gate-3byte-prelogin`。
    //
    // 合帧（多帧落进同一次 read）：只按**一帧**处理，剥壳只去掉首 2 字节与最后一个字节，
    // 后续帧的 `#…` 帧头与正文留在解码流里，成为首帧的正文/尾部（例如 say+walk 的第二帧头被
    // 并进 SAY 正文），**不重组、也不逐帧分类** ⇒ 后续帧绕过 `CM_WALK`/攻击族/`CM_SPELL` 的
    // 分类与限速；长度门以整次 read 的总长为判据，合帧一旦越过 `NomClientPacketSize`，
    // 整段被丢（而不是只丢后续帧）。
    let mut buf = vec![0u8; MAX_READ];
    let mut logged_in = false;
    let mut closed = Ok(());
    // 卡 `openmir2-session-close-attribution`：读循环的退出原因（分类的唯一输入）。
    // 每个 `break` 都必须给出明确取值；未登记的退出路径不存在（编译期兜底）。
    let exit = loop {
        let n = tokio::select! {
            // 空闲超时：oracle `ProcessIdleSession` 直接 `Socket.Close()`。
            _ = close_rx.changed() => break CloseExit::IdleSweep,
            read = rd.read(&mut buf) => match read {
                Ok(0) => break CloseExit::ClientFin,
                Ok(n) => n,
                Err(e) => break CloseExit::ReadError(e),
            },
        };
        // C# `ClientSession.ProcessSessionPacket` 第一行：收到任何上行（含心跳/无效帧）都刷新。
        last_recv_ms.store(now_ms(), Ordering::Relaxed);
        match handle_frame(
            &buf[..n],
            logged_in,
            &mut session,
            &ctx,
            sid,
            slot_handle,
            now_ms(),
        )
        .await
        {
            Ok(Step::Next | Step::Drop) => {}
            Ok(Step::LoggedIn) => {
                logged_in = true;
                glog!("INF", "客户端登录通过: {peer} (SessionId={sid})");
            }
            Ok(Step::Close(reason)) => {
                glog!("WRN", "{reason} SessionId={sid}");
                break CloseExit::RuleClose;
            }
            Err(e) => {
                // 卡 `openmir2-close-attr-hardening` scope 2：Err 不得静默（`exit` 分支名固定）。
                glog!(
                    "WRN",
                    "handle_frame 返回 Err（exit=frame_error）：sid={sid} err={e:#}"
                );
                closed = Err(e);
                break CloseExit::FrameError;
            }
        }
    };
    // 离开：GM_CLOSE(session_id=0, socket=handle)（实机取证确认）。
    //
    // **同步发送**：oracle `ClientThread.UserLeave` → `SendServerMsg` → `Send` 是同步
    // `_clientSocket.Send`（`src/GameGate/Services/ClientThread.cs:433`），返回时帧已进内核。这里必须等写任务
    // 回执，否则客户端先看到 EOF、测试/进程收工会把还在队列里的 `GM_CLOSE` 丢掉。
    // 诊断：离开时记录该 sid 的键占用者（可能是**另一条**连接，见 accept 的 collision 行）。
    let exiting_owner = ctx.route_owner.lock().await.remove(&sid);
    if misdeliver_log_enabled() {
        glog!(
            "INF",
            "MISDELIVER_CLOSE peer={peer} sid={sid} handle={handle} map_owner={}",
            owner_label(exiting_owner.as_ref())
        );
    }
    ctx.sessions.lock().await.remove(&sid);
    ctx.indexes.lock().await.remove(&sid);
    ctx.idle.lock().await.remove(&sid);
    let leave = ServerMessage {
        packet_code: grobal2::PacketCode,
        socket: handle,
        session_id: 0,
        ident: u16::from(grobal2::GM_CLOSE),
        session_index: 0,
        pack_length: 0,
    };
    let _ = ctx.downstream.send_internal_sync(leave, &[]).await;
    writer.abort();
    // 拆除唯一出口：归因计数与每会话行**只在这里**落——与 `断开链接` 同一条直线段
    // （中间无 await / 无取消点）⇒ `close_total` 与 `断开链接` 行数同源，强杀时一起缺。
    let initiator_code = initiator.load(Ordering::Relaxed);
    let (reason, errno) = classify_close(initiator_code, &exit);
    close_attr::record_close(reason, errno);
    glog!(
        "INF",
        "{}",
        // 日志时间戳走纪元毫秒（值不变）；门限判定走 `now_ms()` 的 boot int32。
        close_attr::session_line(
            mir2_shared::clock::unix_millis(),
            ctx.service_id,
            handle,
            sid,
            reason,
            errno
        )
    );
    // 卡 `openmir2-close-attr-hardening` scope 1：全字段行与累计桶并存（`SESSION_CLOSE` 历史行保留）。
    glog!(
        "INF",
        "{}",
        close_attr::close_line(
            reason,
            close_attr::CloseReason::from_code(initiator_code),
            exit.name(),
            errno,
            sid
        )
    );
    glog!("INF", "断开链接: {peer} (SessionId={sid})");
    closed
}

/// 会话级可变规则状态（聊天计时 + 速度/延时队列），打包以减少函数参数。
struct SessionRules {
    /// `CM_SAY` 的间隔计时。
    chat: rules::ChatThrottle,
    /// 三条速度规则 + 延时消息队列（与 `SessionRoute.speed` 共享；锁只在同步规则判定内持有，
    /// 不跨 `.await`）。
    speed: Arc<StdMutex<rules::SpeedState>>,
}

/// 帧的**纯判定结果**：`handle_frame` 据此做 I/O，测试可直接断言（不经网络）。
#[derive(Debug, PartialEq, Eq)]
enum Classified {
    /// 登录帧（长度 ≥ 4）：调用方走 `handle_login`。
    Login,
    /// 不转发、会话继续：登录前 ≤3 字节的短帧（oracle 的越界/空 span 异常被吞）与 1 字节心跳。
    Ignore,
    /// 静默丢弃：超长帧 / 速度规则 Drop / 聊天间隔未到。
    Drop,
    /// 速度规则 DropKick（oracle `SendKickMsg(0)` 只记日志）：同样丢帧、**不关会话**。
    DropKick,
    /// 异常帧：关会话（附原因）。
    Close(String),
    /// 放行：附解码后的命令字节（调用方重建 `GM_DATA` 帧并发送）。
    Forward(Vec<u8>),
}

/// 处置一帧：先做**纯判定**（`classify_frame`），再按结果做 I/O
/// （分支顺序照 `ClientSession.cs:98-` 的 `ProcessSessionPacket`）。
async fn handle_frame(
    frame: &[u8],
    logged_in: bool,
    session: &mut SessionRules,
    ctx: &GateCtx,
    sid: u16,
    handle: i32,
    now: i32,
) -> Result<Step> {
    // 卡 `openmir2-close-attr-hardening` 牙②：Error 路径目前无生产触发源（handle_login 的
    // 解析失败走 `Step::Close`）；测试用线程本地开关注入一次 Err，验证「不静默」。
    // `#[tokio::test(flavor = "current_thread")]` 保证 client_loop 与注入同线程；生产恒 false。
    if frame_error_injected() {
        anyhow::bail!("注入的 handle_frame 错误（测试钩子 MIR2_INJECT_FRAME_ERROR）");
    }
    let frames_in = telemetry::FRAMES_IN.fetch_add(1, Ordering::Relaxed) + 1;
    if let Some(line) = telemetry::maybe_summary(frames_in) {
        glog!("INF", "{}", line);
    }
    match classify_frame(
        frame,
        logged_in,
        session,
        &ctx.gate_rules,
        ctx.nom_client_packet_size,
        sid,
        now,
    ) {
        Classified::Login => handle_login(frame, ctx, sid, handle, &session.speed, now).await,
        Classified::Ignore => Ok(Step::Next),
        Classified::Drop | Classified::DropKick => Ok(Step::Drop),
        Classified::Close(reason) => Ok(Step::Close(reason)),
        Classified::Forward(decoded) => {
            let payload = &frame[2..frame.len() - 1]; // = C# 的 `tempBuff`
            let session_index = *ctx.indexes.lock().await.get(&sid).unwrap_or(&0);
            let wire = rebuild_command_frame(&decoded, payload, handle, sid, session_index);
            // C# `ClientThread.Send`：离线时静默丢弃，不向会话层抛。
            // **遥测**（卡 openmir2-entry-telemetry）：原实现 `let _ =` 完全静默，这里只计数、不改行为。
            if ctx.downstream.send_raw(&wire) {
                telemetry::GM_DATA_FORWARDED.fetch_add(1, Ordering::Relaxed);
            } else {
                telemetry::SEND_RAW_FAIL.fetch_add(1, Ordering::Relaxed);
            }
            Ok(Step::Next)
        }
    }
}

/// 规则丢弃的桶号：`Verdict::Drop` / `DropKick` 只可能来自 move/attack/spell 三支
/// （[`classify_frame`] 的 `match ident`），故不需要「其它」兜底桶。
fn drop_bucket(ident: u16) -> usize {
    use mir2_protocol::messages as m;
    match ident {
        m::CM_WALK | m::CM_RUN => 0,
        m::CM_SPELL => 2,
        _ => 1,
    }
}

/// `ProcessSessionPacket`（`ClientSession.cs:98-497`）的分支判定：**纯函数、不碰网络**，
/// 时钟由调用方传入（可测）。
fn classify_frame(
    frame: &[u8],
    logged_in: bool,
    session: &mut SessionRules,
    gate_rules: &rules::GateRules,
    nom_client_packet_size: usize,
    sid: u16,
    now: i32,
) -> Classified {
    if !logged_in {
        // 登录前走 oracle 的 `:671-680` else 分支（直接 `EDCode.DeCodeString`），**没有**
        // 「1 字节 = 心跳」与「< 16 字节 = 异常封包」这两条（那两条在 `HandleLogin` 分支里 `:155-164`）。
        // oracle 的 `destinationSpan[2..(packetLen-1)]` 在 `packetLen <= 3` 时全部到不了 `ClientLogin`：
        // 1–2 字节（含 0：`ushort` 下溢）越界抛 ArgumentOutOfRangeException；3 字节是 `[2..2]` 空 span，
        // `DeCodeString(ReadOnlySpan<byte>)` 的 `IsEmpty` 检查抛 ArgumentNullException。两条异常都被
        // `ServerManager.cs:238` 的 catch 吞掉（只记日志）⇒ 帧被丢、**会话存活**；这里照此丢弃
        // （不是剔除）。≥4 字节才进 `ClientLogin`（失败 ⇒ `Kick(1)`，见 `handle_login`）。
        if frame.len() <= 3 {
            return Classified::Ignore;
        }
        return Classified::Login;
    }
    if frame.len() == 1 {
        // 心跳：`ClientSession.cs:157-160` 直接 `return`（不转发）
        return Classified::Ignore;
    }
    if frame.len() < COMMAND_FIXED_LENGTH {
        // 异常消息封包（`:155-162`）：关会话
        return Classified::Close(format!("异常消息封包（{} 字节），关闭会话...", frame.len()));
    }
    let payload = &frame[2..frame.len() - 1]; // = C# 的 `tempBuff`（去掉 `#1` 与尾 `!`）
    let decoded = mir2_protocol::edcode::decode(payload);
    if decoded.len() < COMMAND_MESSAGE_SIZE {
        // `:170-175`：解码后不足 12 字节 ⇒ 关会话（reviewer-1 的 Minor #3）
        return Classified::Close(format!("解析数据包小于12...解析后长度:{}", decoded.len()));
    }
    if frame.len() > nom_client_packet_size {
        // `:196-199`：超过 `NomClientPacketSize` **只记日志丢帧**（不是关会话）
        glog!(
            "INF",
            "Kick off user,over nom client packet size: {}",
            frame.len()
        );
        return Classified::Drop;
    }
    // `ClientSession.cs:206-388` 的 `switch (clientMessage.Ident)`：move/attack/spell 三条速度规则。
    // 顺序照 oracle：在 `NomClientPacketSize` 之后、转发之前。互斥的 ident 之间先后无影响，
    // 但惩罚分支的"丢帧/延迟"必须在这里发生（不能让帧先转发出去）。
    let ident = u16::from_le_bytes([decoded[4], decoded[5]]);
    let tag = u16::from_le_bytes([decoded[8], decoded[9]]);
    let verdict = {
        let mut speed = session
            .speed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match ident {
            mir2_protocol::messages::CM_WALK | mir2_protocol::messages::CM_RUN => {
                speed.on_move(now, tag, &gate_rules.speed)
            }
            mir2_protocol::messages::CM_HIT
            | mir2_protocol::messages::CM_HEAVYHIT
            | mir2_protocol::messages::CM_BIGHIT
            | mir2_protocol::messages::CM_POWERHIT
            | mir2_protocol::messages::CM_LONGHIT
            | mir2_protocol::messages::CM_WIDEHIT
            | mir2_protocol::messages::CM_CRSHIT
            | mir2_protocol::messages::CM_FIREHIT => speed.on_attack(now, tag, &gate_rules.speed),
            mir2_protocol::messages::CM_SPELL => speed.on_spell(now, tag, &gate_rules.speed),
            mir2_protocol::messages::CM_TURN => speed.on_turn(now, tag, &gate_rules.speed),
            _ => rules::Verdict::Forward,
        }
    };
    match verdict {
        rules::Verdict::Forward => {}
        rules::Verdict::Drop => {
            telemetry::RULE_DROPPED[drop_bucket(ident)].fetch_add(1, Ordering::Relaxed);
            glog!(
                "DBG",
                "超速/间隔未到，丢弃该帧（Ident={ident} SessionId={sid}）"
            );
            return Classified::Drop;
        }
        rules::Verdict::DropKick => {
            telemetry::RULE_DROPPED[drop_bucket(ident)].fetch_add(1, Ordering::Relaxed);
            // oracle `SendKickMsg(0)` 的发送代码整段被注释（`ClientSession.cs:1030-1046`）：
            // 只 `LogService.Debug(OverSpeedSendBack)`，**不发帧、不关会话** ⇒ 这里同样只记日志。
            glog!(
                "DBG",
                "超速累计（oracle SendKickMsg(0)，仅日志）：Ident={ident} SessionId={sid}"
            );
            return Classified::DropKick;
        }
    }
    // `CM_SAY` 的间隔门（`:485-497`）：太快的聊天帧**直接丢**（`return`，不转发）。
    // 内容 = 解码后的 `decodeBuff[12..]`；`@` 开头的内容不判间隔；开关与阈值照现网
    // `[Switch] ChatInterval=1` / `[Integer] ChatInterval=800`。
    if gate_rules.chat_interval_enabled
        && ident == mir2_protocol::messages::CM_SAY
        && !session.chat.allows(
            now,
            &decoded[COMMAND_MESSAGE_SIZE..],
            gate_rules.chat_interval_ms,
        )
    {
        telemetry::RULE_DROPPED[3].fetch_add(1, Ordering::Relaxed);
        glog!(
            "DBG",
            "聊天间隔未到（{}ms），丢弃该帧（SessionId={sid}）",
            gate_rules.chat_interval_ms
        );
        return Classified::Drop;
    }
    Classified::Forward(decoded)
}

/// 登录帧（`:673-679` → `ClientLogin`）：校验通过 ⇒ **补发合成登录包**（`:1199-1224`）并置“已登录”；
/// 失败 ⇒ 剔除（`:677-678` 的 `Kick(1)`）。登录帧本身**不转发**。
async fn handle_login(
    body: &[u8],
    ctx: &GateCtx,
    sid: u16,
    handle: i32,
    speed: &StdMutex<rules::SpeedState>,
    now: i32,
) -> Result<Step> {
    let text = gbk::decode(&mir2_protocol::edcode::decode(&body[2..body.len() - 1]));
    match login::parse_client_login(&text, body.len()) {
        Err(reason) => {
            telemetry::LOGIN_PARSE_KICK.fetch_add(1, Ordering::Relaxed);
            Ok(Step::Close(format!(
                "客户端登陆消息处理失败，剔除链接: {reason}"
            )))
        }
        Ok(fields) => {
            let login_body = login::synthetic_login_body(&fields, ctx.service_id);
            let head = ServerMessage {
                packet_code: grobal2::PacketCode,
                socket: handle,
                session_id: sid,
                ident: u16::from(grobal2::GM_DATA),
                // `:1217` 用会话当时的 `SessionIndex`（`SvrListIdx`；登录阶段通常还是 0）
                session_index: *ctx.indexes.lock().await.get(&sid).unwrap_or(&0),
                pack_length: i32::try_from(login_body.len()).unwrap_or(i32::MAX),
            };
            ctx.downstream.send_internal(head, &login_body);
            // oracle `ClientSession.cs:1114-1118` 的登录 `GateShare.PunishList.TryGetValue`：
            // `PunishList` 只有空 `Initialize`、没有任何新增键写入点 ⇒ 恒为空 ⇒ `TryGetValue` 恒假
            // ⇒ `SpeedLimit` 保持初值 `false`（行为等价；见 `rules.rs` 模块文档）。
            // `src/GameGate/Services/ClientSession.cs:1262` 的 `SendLoginMessage` → `SendDelayMsg(..., 1)`：
            // 登录包入 `MsgList`（`DelayTime = now + 1`），`HandleLogin=true` 之后的三条
            // 速度规则会看到非空队列（`GetDelayMsgCount()`）。**发送本身仍照当前实现立即完成**
            // （oracle 实际会推迟到 drain 时才 `ClientThread.Send`；该延迟不在本片范围，见报告登记）。
            speed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .delays
                .send_delay_msg(now, 1);
            Ok(Step::LoggedIn)
        }
    }
}

/// 下行 `GM_DATA`：按 `session_id` 取该会话的写端并投递（`ClientThread.cs:310-316`）。
///
/// 卡 `openmir2-sm-logon-cross-session-delivery`：`send_ok=false` / 无路由都要留诊断
/// （oracle 与修复前都是 `let _ = tx.send(...)` 静默吞掉）。
async fn deliver_gm_data(ctx: &LinkCtx, msg: &ServerMessage, body: &[u8]) {
    let wire = client_frame(msg.pack_length, body);
    let owner = ctx.route_owner.lock().await.get(&msg.session_id).cloned();
    // ident 只解一次：成功路径（随帧下传写失败归组）与「无路由」路径共用。
    let ident = inner_ident(body).unwrap_or(0);
    let guard = ctx.sessions.lock().await;
    if let Some(route) = guard.get(&msg.session_id) {
        // oracle `ProcessServerPacket`：在把帧交给客户端发送队列**之前**，对 `bufferLen > 8` 的
        // 下行解析 12B `CommandMessage` 并更新会话状态（`ClientSession.cs:936-971`）。
        // 只改会话规则状态，不改发给客户端的 `wire` 字节。
        {
            let mut speed = route
                .speed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            speed.apply_server_command(msg.pack_length, body, ctx.max_item_speed, now_ms());
        }
        let ok = route.tx.send((wire, ident)).is_ok();
        // **只对 SM_LOGON(50) 打行**：AOI 帧可达 1e4/s，逐帧日志会拖慢网关读循环
        // （2026-11-15 首轮 200 档实测：24.7 万行 DBG 把进世界流水拖到停滞，结果不可用）。
        if misdeliver_log_enabled() && ident == mir2_protocol::messages::SM_LOGON {
            glog!(
                "DBG",
                "MISDELIVER_DELIVER sid={} owner={} ident={} bytes={} send_ok={}",
                msg.session_id,
                owner_label(owner.as_ref()),
                ident,
                body.len(),
                u8::from(ok)
            );
        }
    } else {
        if misdeliver_log_enabled() && ident == mir2_protocol::messages::SM_LOGON {
            glog!(
                "DBG",
                "MISDELIVER_NOROUTE sid={} ident={} bytes={}",
                msg.session_id,
                ident,
                body.len()
            );
        }
        telemetry::record_downlink_unknown(ident);
        glog!(
            "WRN",
            "会话[{}]不存在，丢弃下行 {} 字节",
            msg.session_id,
            body.len()
        );
    }
}

/// 网关 ↔ GameSvr：收管理帧并分派（`GM_*`，`ClientThread.cs:265-300` 的同构实现）。
async fn handle_server_message(ctx: &LinkCtx, msg: ServerMessage, body: &[u8]) {
    match u8::try_from(msg.ident).unwrap_or(0) {
        grobal2::GM_DATA => deliver_gm_data(ctx, &msg, body).await,
        grobal2::GM_CLOSE => {
            let owner = ctx.route_owner.lock().await.remove(&msg.session_id);
            if misdeliver_log_enabled() {
                glog!(
                    "INF",
                    "MISDELIVER_CLOSE_BY_SERVER sid={} map_owner={}",
                    msg.session_id,
                    owner_label(owner.as_ref())
                );
            }
            // 卡 `openmir2-session-close-attribution`：先给该会话登记**服务端发起**（墓碑），
            // 再摘路由。之后客户端连接怎么退出（FIN/被扫除）都按 tombstone 归因，
            // 不会被误记成 client_fin。
            if let Some(route) = ctx.sessions.lock().await.remove(&msg.session_id) {
                route
                    .initiator
                    .store(close_attr::CloseReason::Tombstone.code(), Ordering::Relaxed);
            }
            ctx.indexes.lock().await.remove(&msg.session_id);
            glog!("INF", "游戏服务要求关闭会话[{}]", msg.session_id);
        }
        grobal2::GM_CHECKSERVER => {
            // `src/GameGate/Services/ClientThread.cs:294`：`CheckServerFail=false; CheckServerTick=now`。
            // oracle **不**恢复 `GateReady`（只有 `ClientSocketConnect` 置真）⇒ 这个分支只清
            // 失败标志、刷新 tick，不会把 3min 超时判定“救活”。
            if let Ok(mut st) = ctx.state.lock() {
                st.check_server_fail = false;
                st.last_server_tick = now_ms();
            }
        }
        grobal2::GM_RECEIVE_OK => {
            // `ClientThread.cs:279-280`：收到即回发同 ident 的 20B 头（其余字段全 0）。
            // GameSvr 的 `ProcessBufferSend` 在 `SendChecked>0` 时暂停下行，只有收到回显
            // 才复位（`src/M2Server/Net/ChannelMessageHandler.cs:166-169` 的 `GM_RECEIVE_OK` 复位）；否则要等 `SocCheckTimeOut`(50ms)。
            let echo = ServerMessage {
                packet_code: grobal2::PacketCode,
                socket: 0,
                session_id: 0,
                ident: u16::from(grobal2::GM_RECEIVE_OK),
                session_index: 0,
                pack_length: 0,
            };
            if !ctx.downstream.send_internal(echo, &[]) {
                glog!(
                    "WRN",
                    "GM_RECEIVE_OK 回显未发出（链路离线，按 oracle `Send` 的 Online 门静默丢弃）"
                );
            }
        }
        grobal2::GM_SERVERUSERINDEX => {
            // `src/GameGate/Services/ClientThread.cs:301`：把 SessionIndex 记到会话的 `SvrListIdx`，
            // 之后该会话发往 GameSvr 的每帧都带它（`ClientSession.cs:649`）。
            ctx.indexes
                .lock()
                .await
                .insert(msg.session_id, msg.session_index);
            glog!(
                "DBG",
                "服务端分配会话索引：SessionId={} index={}",
                msg.session_id,
                msg.session_index
            );
        }
        grobal2::GM_STOP => {
            // `ClientThread.cs:265-267`：置 `RunningState.Stop`；此后
            // `ServerManager.GetClientThread` 只挑 `Runing` 实例（`ServerManager.cs:161-163`），
            // 新客户端不再拿到 GM_OPEN（`src/GameGate/Services/ServerService.cs:123-129` 的 `GetClientThread` 失败支），已有会话不动。
            if let Ok(mut st) = ctx.state.lock() {
                st.running = RunningState::Stop;
            }
            glog!(
                "WRN",
                "游戏引擎停止服务（{}:{}），网关不再分配用户连接到该实例",
                ctx.srv_addr,
                ctx.srv_port
            );
        }
        other => glog!("DBG", "未处理的 GM_{other}（SessionId={}）", msg.session_id),
    }
}

/// 上游帧体长度上界（卡 `openmir2-gate-packlen-validation`）。
///
/// **依据（oracle 未定义协议上限，只能从代码里最硬的界推）**：
/// - 另一类网关链路（LoginGate/SelGate ↔ 服务端）用 `ServerDataPacket.PacketLen: ushort`
///   （`crates/protocol/src/frame.rs` 的 `ServerDataPacket`，C# `ServerDataMessage.cs`）⇒ **64 KiB** 硬界；
/// - 客户端→网关方向由网关配置封顶：`MaxClientPacketSize` 默认 **10,240 B**
///   （`src/GameGate/Conf/GateConfig.cs` 的 `GateConfig` 默认值）；
/// - `GM_DATA` 体是"发给客户端的消息"的再封装，其构造全部来自小常量/小数组（最大者如
///   `MaxBagItem = 46` 件背包，`src/OpenMir2/Grobal2.cs`）。
///
/// 取 **1 MiB = 64 KiB × 16**：比代码里最硬的上界高 16 倍、比客户端配置上限高 100 倍，
/// 任何合法帧都不可能接近；只拒绝畸形/恶意帧（`PackLength = i32::MIN` ⇒ 绝对值 2 GiB）。
pub const MAX_UPSTREAM_BODY: usize = 1 << 20;

/// 因长度上界被拒并断链的累计次数（WRN 行内带出；供外部观测/报告）。
static UPSTREAM_LEN_REJECTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 累计拒绝次数（只增）。
#[must_use]
pub fn upstream_len_reject_count() -> u64 {
    UPSTREAM_LEN_REJECTS.load(std::sync::atomic::Ordering::Relaxed)
}

/// 上游帧体是否在防御上界内（`body_len` = `PackLength` 的绝对值）。
#[must_use]
pub fn upstream_body_allowed(len: usize) -> bool {
    len <= MAX_UPSTREAM_BODY
}

/// 下行读循环：逐帧读 20B 头 + body；EOF / 关闭信号 / 读失败 ⇒ 判死并通知监督循环。
async fn reader(
    mut rd: OwnedReadHalf,
    ctx: LinkCtx,
    generation: u64,
    mut close_rx: watch::Receiver<bool>,
    events: mpsc::UnboundedSender<LinkEvent>,
) {
    loop {
        let mut head = [0u8; ServerMessage::SIZE];
        let read = tokio::select! {
            // `Stop()` 的全关信号；oracle 的 `_clientSocket.Close()` 会同时终止读循环。
            _ = close_rx.changed() => break,
            r = rd.read_exact(&mut head) => r,
        };
        if read.is_err() {
            break;
        }
        let Some(msg) = ServerMessage::from_bytes(&head) else {
            continue;
        };
        let body_len = msg.body_len();
        // 卡 `openmir2-gate-packlen-validation`：头部长度是不可信输入。C# 侧的等价校验是
        // 「拷贝前 `packetLen <= data.Length`」；Rust 是流式 `read_exact`（构造上不越界），
        // 但 `vec![0u8; body_len]` 对畸形头（`PackLength = i32::MIN` ⇒ 2 GiB）会尝试巨量分配。
        // 超上界 ⇒ WRN + 断开链路（读循环退出 ⇒ 监督循环判死）。
        if !upstream_body_allowed(body_len) {
            // 为什么**断链**而不是"丢帧继续"：声明长度超过上界后，要跳过该帧必须按这个
            // **不可信的长度**去读/丢弃字节（最多 2 GiB），读完也无法确认下一个头的位置
            // ——流已无法安全再对齐。断链让监督循环重建一条干净的链路，是唯一能保证
            // "后续帧不被错位解析"的处置；正常帧不受影响（上界见 `MAX_UPSTREAM_BODY` 注释）。
            let rejects =
                UPSTREAM_LEN_REJECTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            glog!(
                "WRN",
                "引擎帧头 PackLength={} 超出上界 {} 字节（累计拒绝 {} 次），断开链路",
                msg.pack_length,
                MAX_UPSTREAM_BODY,
                rejects
            );
            break;
        }
        let mut body = vec![0u8; body_len];
        if body_len > 0 {
            let read = tokio::select! {
                _ = close_rx.changed() => break,
                r = rd.read_exact(&mut body) => r,
            };
            if read.is_err() {
                break;
            }
        }
        handle_server_message(&ctx, msg, &body).await;
    }
    // 读端先判死；写任务可能随后也发 Dead（监督循环只认第一次）。
    ctx.downstream.mark_dead(generation);
    let _ = events.send(LinkEvent::Dead(generation));
}

/// 下行写循环：一帧一个完整线上帧；写失败 / 关闭信号 ⇒ 判死并通知监督循环。
async fn writer(
    mut rx: mpsc::UnboundedReceiver<Outbound>,
    mut wr: OwnedWriteHalf,
    downstream: Downstream,
    generation: u64,
    mut close_rx: watch::Receiver<bool>,
    events: mpsc::UnboundedSender<LinkEvent>,
    gm_close_delay_ms: Option<u64>,
) {
    loop {
        let out = tokio::select! {
            _ = close_rx.changed() => break,
            item = rx.recv() => match item {
                Some(out) => out,
                None => break,
            },
        };
        // A3 牙注入：只延迟 `GM_CLOSE` 的写出（测试 env 恒 None ⇒ 不进这支）。
        if let Some(ms) = gm_close_delay_ms {
            if ServerMessage::from_bytes(&out.wire[..ServerMessage::SIZE]).map(|m| m.ident)
                == Some(u16::from(grobal2::GM_CLOSE))
            {
                tokio::time::sleep(Duration::from_millis(ms)).await;
            }
        }
        let written = wr.write_all(&out.wire).await.is_ok() && wr.flush().await.is_ok();
        // 同步发送方（离开路径的 `GM_CLOSE`）在等这个回执：只有确认写进 socket 才放它返回。
        if let Some(ack) = out.ack {
            let _ = ack.send(written);
        }
        if !written {
            break;
        }
    }
    downstream.mark_dead(generation);
    let _ = events.send(LinkEvent::Dead(generation));
}

/// C# `ClientThread.Start()`（`ClientThread.cs:431-460`）：`if (_clientSocket.Online) return;`
/// 后 `ConnectAsync()`。oracle 是 fire-and-forget；这里用 `connecting` 闸门避免重叠 tick 的连接风暴
/// （失败计数/日志仍按 tick 照打）。
fn spawn_connect(ctx: &LinkCtx, events: &mpsc::UnboundedSender<LinkEvent>, connecting: &mut bool) {
    if ctx.downstream.is_ready() || *connecting {
        return;
    }
    *connecting = true;
    let ctx = ctx.clone();
    let events = events.clone();
    tokio::spawn(async move {
        let (addr, port) = ctx.downstream.addr();
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((addr, port))).await {
            Ok(Ok(stream)) => {
                stream.set_nodelay(true).ok();
                let generation = ctx.downstream.next_generation();
                let _ = events.send(LinkEvent::Connected { generation, stream });
            }
            Ok(Err(e)) => {
                let event = match e.kind() {
                    std::io::ErrorKind::ConnectionRefused => LinkEvent::ConnectRefused,
                    std::io::ErrorKind::TimedOut => LinkEvent::ConnectTimedOut,
                    _ => LinkEvent::ConnectFailed,
                };
                let _ = events.send(event);
            }
            Err(_) => {
                let _ = events.send(LinkEvent::ConnectTimedOut);
            }
        }
    });
}

fn install_connection(
    ctx: &LinkCtx,
    generation: u64,
    stream: TcpStream,
    events: &mpsc::UnboundedSender<LinkEvent>,
) {
    let (rd, wr) = stream.into_split();
    let (tx, rx) = mpsc::unbounded_channel::<Outbound>();
    let (close_tx, close_rx) = watch::channel(false);
    ctx.downstream.install(generation, tx, close_tx);
    tokio::spawn(writer(
        rx,
        wr,
        ctx.downstream.clone(),
        generation,
        close_rx.clone(),
        events.clone(),
        ctx.gm_close_delay_ms,
    ));
    tokio::spawn(reader(
        rd,
        ctx.clone(),
        generation,
        close_rx,
        events.clone(),
    ));
}

/// C# `ClientSocketConnect`（`src/GameGate/Services/ClientThread.cs:179`）：`GateReady=true; CheckServerTick=now;`
/// `Connected=true; RunningState=Runing; RestSessionArray();` + 链接成功日志。
async fn on_connected(
    ctx: &LinkCtx,
    generation: u64,
    stream: TcpStream,
    events: &mpsc::UnboundedSender<LinkEvent>,
) {
    if let Ok(mut st) = ctx.state.lock() {
        st.gate_ready = true;
        st.last_server_tick = now_ms();
        st.running = RunningState::Running;
    }
    // C# 在连接回调里也调 `RestSessionArray()`：链路每次建立都把当前会话摘出空闲清理面。
    detach_idle_sessions(&ctx.idle).await;
    install_connection(ctx, generation, stream, events);
    glog!(
        "INF",
        "{}",
        connected_log(&ctx.local_endpoint, ctx.downstream.endpoint())
    );
}

/// 链路监督：`TimedService` 每 10ms 看一次、严格 `>` 过周期才跑一轮
/// `CheckConnectedState`；连接事件驱动重连与断开状态复位。
#[allow(clippy::too_many_lines)] // 状态机 + 事件分派一一对应 oracle 分支；拆函数只会多传一坨 Clone 上下文
async fn link_loop(
    ctx: LinkCtx,
    events: mpsc::UnboundedSender<LinkEvent>,
    mut events_rx: mpsc::UnboundedReceiver<LinkEvent>,
    mut shutdown: watch::Receiver<bool>,
) {
    let period_ms = i32::try_from(ctx.period.as_millis()).unwrap_or(i32::MAX);
    let mut connecting = false;
    let mut link_up = ctx.downstream.is_ready();
    let mut last_check = now_ms();
    let mut poll = tokio::time::interval(Duration::from_millis(TIMED_POLL_MS));
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    poll.tick().await; // `interval` 首 tick 立即就绪；跳过 ⇒ 第一次判定落在 `period` 之后。

    loop {
        tokio::select! {
            // 关服（A2）：链路监督循环随进程一起收工（不排空在飞会话）。
            _ = shutdown.changed() => break,
            _ = poll.tick() => {
                let now = now_ms();
                if !keepalive_due(now, last_check, period_ms) {
                    continue;
                }
                last_check = now;
                let action = match ctx.state.lock() {
                    Ok(mut st) => connected_state_action(&mut st, now, ctx.timeout_ms),
                    Err(_) => continue,
                };
                match action {
                    KeepaliveTick::Send => {
                        // `SendServerMsg(GM_CHECKCLIENT, 0, 0, 0, "", 0)`：20B 头，其余字段全 0。
                        let head = ServerMessage {
                            packet_code: grobal2::PacketCode,
                            socket: 0,
                            session_id: 0,
                            ident: u16::from(grobal2::GM_CHECKCLIENT),
                            session_index: 0,
                            pack_length: 0,
                        };
                        ctx.downstream.send_internal(head, &[]);
                    }
                    KeepaliveTick::Maintenance => {
                        // oracle 先 `_ = Start()`（在线时立即返回）、后打日志。
                        glog!(
                            "DBG",
                            "游戏引擎维护时间结束,重新连接游戏引擎[{}].",
                            ctx.downstream.endpoint()
                        );
                        spawn_connect(&ctx, &events, &mut connecting);
                    }
                    KeepaliveTick::RetryConnect { fail_count } => {
                        // `_ = Start(); CheckServerFailCount++; log(新计数)`（`:449-455`）。
                        glog!(
                            "DBG",
                            "链接服务器[{}:{}] 失败次数[{fail_count}]",
                            ctx.srv_addr,
                            ctx.srv_port
                        );
                        spawn_connect(&ctx, &events, &mut connecting);
                    }
                    KeepaliveTick::MaxRetries => glog!(
                        "DBG",
                        "超过最大重试次数，请重启程序后再次确认链接是否正常。"
                    ),
                    KeepaliveTick::TimeoutStop { fail_count } => {
                        // `Stop()`：oracle 的 `_clientSocket.Close()` 全关；本实现给读循环发关闭信号
                        // 并摘掉写端（读/写任务都退出，不是只半关写半端）。
                        ctx.downstream.stop();
                        glog!(
                            "DBG",
                            "服务器[{}:{}]长时间没有响应,断开链接.失败次数:[{fail_count}]",
                            ctx.srv_addr,
                            ctx.srv_port
                        );
                    }
                    KeepaliveTick::Idle => {}
                }
            }
            event = events_rx.recv() => {
                let Some(event) = event else { break };
                match event {
                    LinkEvent::Connected { generation, stream } => {
                        connecting = false;
                        on_connected(&ctx, generation, stream, &events).await;
                        link_up = true;
                    }
                    LinkEvent::ConnectRefused => {
                        connecting = false;
                        if let Ok(mut st) = ctx.state.lock() {
                            // `ClientThread.ClientSocketError`：GateReady=false; CheckServerFail=true。
                            st.gate_ready = false;
                            st.check_server_fail = true;
                        }
                        glog!(
                            "WRN",
                            "游戏网关[{}] 链接游戏引擎[{}]拒绝链接...",
                            ctx.local_endpoint,
                            ctx.downstream.endpoint()
                        );
                    }
                    LinkEvent::ConnectTimedOut => {
                        connecting = false;
                        if let Ok(mut st) = ctx.state.lock() {
                            st.gate_ready = false;
                            st.check_server_fail = true;
                        }
                        glog!(
                            "INF",
                            "游戏网关[{}] 链接游戏引擎[{}]超时...",
                            ctx.local_endpoint,
                            ctx.downstream.endpoint()
                        );
                    }
                    LinkEvent::ConnectFailed => {
                        connecting = false;
                        if let Ok(mut st) = ctx.state.lock() {
                            st.gate_ready = false;
                            st.check_server_fail = true;
                        }
                        glog!(
                            "INF",
                            "游戏网关[{}] 链接游戏引擎[{}]失败...",
                            ctx.local_endpoint,
                            ctx.downstream.endpoint()
                        );
                    }
                    LinkEvent::Dead(generation) => {
                        // 同一代次读/写任务都可能判死；只处理第一次。
                        if generation == ctx.downstream.current_generation() && link_up {
                            link_up = false;
                            ctx.downstream.mark_dead(generation);
                            // `ClientSocketDisconnect` 的 `RestSessionArray()`。
                            detach_idle_sessions(&ctx.idle).await;
                            if let Ok(mut st) = ctx.state.lock() {
                                st.gate_ready = false;
                                st.check_server_fail = true;
                            }
                            glog!(
                                "INF",
                                "{}",
                                disconnected_log(&ctx.local_endpoint, ctx.downstream.endpoint())
                            );
                        }
                    }
                }
            }
        }
    }
}

/// `TimedService.KeepAlive`（`TimedService.cs:69-88`）的 10s 门：严格 `>`。
fn keepalive_due(now: i32, last_check: i32, period_ms: i32) -> bool {
    now.wrapping_sub(last_check) > period_ms
}

/// `ClientThread.CheckConnectedState`（`ClientThread.cs:431-474`）的完整状态机：
/// 判定 + 计数变更 + 选动作，I/O 由调用方做。严格按 oracle 的分支顺序。
fn connected_state_action(state: &mut GateState, now: i32, timeout_ms: i32) -> KeepaliveTick {
    if state.running == RunningState::Stop {
        // 停止服务后暂时停止心跳检查；`> 60 * 10000` 才 `Start()`。
        if now.wrapping_sub(state.last_server_tick) > MAINTENANCE_MS {
            return KeepaliveTick::Maintenance;
        }
        return KeepaliveTick::Idle;
    }
    if state.gate_ready {
        // 先发健康帧、再把失败计数清零（oracle `:443-448`）。
        state.check_server_fail_count = 0;
        return KeepaliveTick::Send;
    }
    if state.check_server_fail && state.check_server_fail_count <= U16_MAX {
        // `_ = Start(); CheckServerFailCount++; log(新计数)`（`:449-455`）。
        state.check_server_fail_count += 1;
        return KeepaliveTick::RetryConnect {
            fail_count: state.check_server_fail_count,
        };
    }
    if state.check_server_fail_count >= U16_MAX {
        return KeepaliveTick::MaxRetries;
    }
    // `CheckServerTimeOut()`（`:463-472`）：严格 `>`；触发后 `CheckServerFail=true; Stop(); count++`。
    if now.wrapping_sub(state.last_server_tick) > timeout_ms
        && state.check_server_fail_count <= U16_MAX
    {
        state.check_server_fail = true;
        state.check_server_fail_count += 1;
        return KeepaliveTick::TimeoutStop {
            fail_count: state.check_server_fail_count,
        };
    }
    KeepaliveTick::Idle
}

/// `ClientThread.ProcessIdleSession`（`src/GameGate/Services/ClientThread.cs:446`）的判定：严格 `>`。
fn session_idle_expired(now: i32, last_recv: i32, timeout_ms: i32) -> bool {
    now.wrapping_sub(last_recv) > timeout_ms
}

/// `TimedService.ClearIdleSession`（`TimedService.cs:151-173`）：每 `sweep` 扫一遍
/// `SessionArray` 的非空槽，超时者关客户端 socket（读循环退出 ⇒ 发 `GM_CLOSE`）。
async fn session_sweep_loop(
    idle: IdleSessions,
    sweep: Duration,
    idle_ms: i32,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            // 关服（A2）：扫描循环直接退出（不排空在飞会话）。
            _ = shutdown.changed() => return,
            () = tokio::time::sleep(sweep) => {}
        }
        let now = now_ms();
        let stale: Vec<watch::Sender<bool>> = {
            let guard = idle.lock().await;
            guard
                .values()
                .filter(|entry| {
                    // oracle `ProcessIdleSession`：`userSession.Socket != null` 才参与超时判定；
                    // `RestSessionArray()` 摘除过的会话（`idle_eligible == false`）永不在这里关闭。
                    entry.idle_eligible
                        && session_idle_expired(
                            now,
                            entry.last_recv_ms.load(Ordering::Relaxed),
                            idle_ms,
                        )
                })
                .map(|entry| entry.close.clone())
                .collect()
        };
        for close in &stale {
            let _ = close.send(true);
        }
        // oracle 在清完整轮后打 Debug（没有任何会话也打）。
        glog!("DBG", "清理空闲或无效客户端会话...");
    }
}

/// 命令帧的出帧重建（照 `ClientSession.cs:646-669`；口径见协议梳理 §7.8/§7.9）：
/// - 无尾部（解码后 ≤ `COMMAND_MESSAGE_SIZE`=12）：`PackLength = 12`，body = **解码态**字节；
/// - 有尾部：`PackLength = 12 + tLen + 1`（`tLen` = 尾部重编码后的长度），
///   body = 解码态 12B + **输入的编码态尾部**（`payload[16..]`）+ 1 字节；
/// - 那 1 字节在 oracle 里是 `BytePool.Rent` 的**未初始化内存**，这里固定送 `0`（已知的不可比对差异）。
///
/// **S3 路由修复**：头里的 `Socket` 必须是**该客户端连接的 socket handle**——oracle 的
/// `SendMsg` 在构造时就把 `Socket = _session.SckHandle`（`ClientSession.cs:65-70`），
/// 与 `GM_OPEN` 的 `socketId`（`src/GameGate/Services/ClientThread.cs:412` 的 `UserEnter` 传 `userSession.SckHandle`）
/// 是同一个值。GameSvr 侧收 `GM_DATA` 时**先按 `SessionIndex-1` 找槽、且要求 `Socket` 相同**，
/// 否则线性扫 `Socket`（`ChannelMessageHandler.cs:170-198`）⇒ 送 0 会让每个已进世界的会话都
/// 落进「用户不存在」分支、客户端命令（走路/攻击/说话）全被丢。真机症状：
/// `[WRN] SessionIndex=1 socket=0 的用户不存在，丢弃 12/28/32/35 字节`。
fn rebuild_command_frame(
    decoded: &[u8],
    payload: &[u8],
    handle: i32,
    sid: u16,
    session_index: i32,
) -> Vec<u8> {
    let mut wire: Vec<u8> = Vec::with_capacity(ServerMessage::SIZE + decoded.len() + 1);
    let (pack_length, tail): (i32, &[u8]) = if decoded.len() > COMMAND_MESSAGE_SIZE {
        let t_len = mir2_protocol::edcode::encode(&decoded[COMMAND_MESSAGE_SIZE..]).len();
        let pl = i32::try_from(COMMAND_MESSAGE_SIZE + t_len + 1).unwrap_or(i32::MAX);
        let tail = if payload.len() > COMMAND_FIXED_LENGTH {
            &payload[COMMAND_FIXED_LENGTH..]
        } else {
            &[]
        };
        (pl, tail)
    } else {
        (i32::try_from(COMMAND_MESSAGE_SIZE).unwrap_or(i32::MAX), &[])
    };
    let head = ServerMessage {
        packet_code: grobal2::PacketCode,
        // 命令帧的 Socket = 客户端 handle（= GM_OPEN 的 socketId），照 `SendMsg.Socket = _session.SckHandle`
        // （`ClientSession.cs:65-70`）；送 0 会让 GameSvr 的按 socket 查找全部落空（见函数文档）。
        socket: handle,
        session_id: sid,
        ident: u16::from(grobal2::GM_DATA),
        session_index,
        pack_length,
    };
    wire.extend_from_slice(&head.to_bytes());
    if decoded.len() > COMMAND_MESSAGE_SIZE {
        wire.extend_from_slice(&decoded[..COMMAND_MESSAGE_SIZE]);
        wire.extend_from_slice(tail);
        wire.push(0); // oracle 的未初始化字节（我们送 0）
    } else {
        wire.extend_from_slice(decoded);
    }
    wire
}

/// 网关 → 客户端的出帧（照 `ClientSession.cs:891-924` 的 `ProcessServerPacket`）：
///
/// - `PackLength < 0`（"小包"：走路/攻击等）⇒ `#` + body **原样** + `!`（**不编码**）；
/// - 否则 ⇒ `#` + `Encode(body[..12])` + `body[12..]` **原样** + `!`。
///
/// 实测（真 C# 网关 + 真客户端夹具，`oracle-login-cap/FINDINGS.md`）：`PackLength=+16` 时客户端收到
/// `23` + `68697a6b6b68756a6a6b7066696a7361` + `1c1d1e1f` + `21`（= `#`+Encode(12B)+余下+`!`）；
/// `PackLength=-4` 时收到 `23 deadbeef 21`。
///
/// 已知不可等价的角落：`0 <= len < 12` 的正数包——oracle `:917` 固定编码 **12** 字节（读越界），
/// 这里按实际长度编码；真实服务端不会发这种包，`:926-928` 的 `bufferLen > 8` 分支还会在
/// `Deserialize<CommandMessage>` 时抛异常被 `ClientThread` 吞掉（实测客户端收不到任何东西）。
fn client_frame(pack_length: i32, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 8);
    out.push(b'#');
    if pack_length < 0 {
        out.extend_from_slice(body);
    } else if body.len() >= COMMAND_MESSAGE_SIZE {
        out.extend_from_slice(&mir2_protocol::edcode::encode(
            &body[..COMMAND_MESSAGE_SIZE],
        ));
        out.extend_from_slice(&body[COMMAND_MESSAGE_SIZE..]);
    } else {
        out.extend_from_slice(&mir2_protocol::edcode::encode(body));
    }
    out.push(b'!');
    out
}

/// oracle `IntPtr.ToInt32()` 的可表示范围检查（`0..=i32::MAX`）：超出范围返回 `None`
/// （C# 抛 `OverflowException`）。Windows raw `SOCKET`/Unix fd 句柄都按无符号原值传入。
#[must_use]
fn socket_handle_to_i32(raw: u64) -> Option<i32> {
    i32::try_from(raw).ok()
}

/// 客户端 socket 句柄（C# `src/GameGate/Services/ServerService.cs:141`
/// `e.Socket.Handle.ToInt32()`）。该字段是网关↔GameSvr 协议中每连接的不透明匹配键
/// （`GM_OPEN`/`GM_DATA`/`GM_CLOSE` 同源；见协议梳理 §7.3 与 `docs/M2-S3路由修复-20261011.md`）。
///
/// - Windows：`as_raw_socket()` 转 i32；超出 `i32::MAX` ⇒ `None`（oracle `ToInt32()` 的
///   `OverflowException` 语义，调用方拒连且不建会话/不发 `GM_OPEN`）。
/// - Unix（POSIX）：`as_raw_fd()` 即 `fd: c_int = i32`（oracle POSIX 下 `Socket.Handle.ToInt32()`
///   返回同一 fd）；此前恒 0 的平台差异已收口。
/// - 其它非 Windows/Unix 平台：保留旧 0 兜底（无 POSIX fd 模型）。
#[cfg(windows)]
#[allow(clippy::unnecessary_cast)] // RawSocket 在目标平台可能已是 u64 或 usize
fn raw_socket_i32(sock: &TcpStream) -> Option<i32> {
    use std::os::windows::io::AsRawSocket;
    socket_handle_to_i32(sock.as_raw_socket() as u64)
}

#[cfg(unix)]
fn raw_socket_i32(sock: &TcpStream) -> Option<i32> {
    use std::os::unix::io::AsRawFd;
    Some(sock.as_raw_fd())
}

#[cfg(not(any(windows, unix)))]
fn raw_socket_i32(_sock: &TcpStream) -> Option<i32> {
    Some(0)
}

/// 取客户端 IP 的字节（`GM_OPEN` 体；C# 侧 `HUtil32.GetBytes(IP字符串)`，ASCII 下与字节串一致）。
fn ip_bytes(peer: &str) -> Vec<u8> {
    let ip = peer.rsplit_once(':').map_or(peer, |(h, _)| h);
    ip.as_bytes().to_vec()
}

/// 判定钟：oracle `HUtil32.GetTickCount()` 的 int32 位模式（卡 `openmir2-clock-source-single`）——
/// 开机毫秒低 32 位按 int 重解释（`>2^31` 后为负、`>2^32` 回绕）；门限比较一律
/// `wrapping_sub`（C# `int` 回绕语义）。**不是** epoch 毫秒：`2^31/2^32` 跨界处两者不等价。
fn now_ms() -> i32 {
    mir2_shared::clock::boot_millis_i32()
}

/// C# `ClientThread.GetSessionId`（`ClientThread.cs:128-160`）的等价实现：
/// 取"连接标识"哈希最低 8 位，与 4 个随机字节逐字节异或、每个 `% 10`、拼接成 4 位数字串再 `TryParse`
/// ⇒ **取值 0..=9999 且随机**（C# 侧也没有唯一性检查）。这里用共享时钟毫秒 + 入参做种子，
/// 保持"随机 4 位"这一可观测形态；**差分/golden 必须归一化该字段**。
fn gen_session_id(seed_src: &str) -> u16 {
    // 卡 `openmir2-clock-source-single`：熵源改共享时钟（`unix_millis()`，epoch 毫秒低 32 位）——
    // 与 oracle `GetSessionId` 同域；纯函数核 `gen_session_id_with` 与算法逐字节不变。
    let entropy = gen_session_id_entropy(mir2_shared::clock::unix_millis());
    gen_session_id_with(seed_src, entropy)
}

/// 生产熵源：epoch 毫秒的**低 32 位**。
///
/// 必须先掩码再 `try_from`：真实 epoch 毫秒 `≈1.79e12 > u32::MAX`，直接
/// `u32::try_from(unix_millis())` 恒 `Err` ⇒ `unwrap_or(0)` 让熵恒 0（f2 复核发现的真 bug）。
/// 低位掩码与旧口径 `subsec_nanos()`（秒内亚秒纳秒）不是同一个量。
fn gen_session_id_entropy(epoch_ms: i64) -> u32 {
    u32::try_from(epoch_ms & 0xFFFF_FFFF).unwrap_or(0)
}

/// [`gen_session_id`] 的**纯函数核**（卡 `openmir2-sessionid-collision-birthday-proof`）：
/// 熵由调用方给定 ⇒ 固定 `(seed_src, entropy)` 必得同一候选，供生日界证明用例确定性复跑。
/// 拆分只换了熵源（生产传共享时钟毫秒低 32 位），算法逐字节不变——牙
/// `tests::gen_session_id_with_matches_legacy_algorithm` 用拆分前函数体做 10 组逐值对照。
fn gen_session_id_with(seed_src: &str, entropy: u32) -> u16 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    seed_src.hash(&mut h);
    entropy.hash(&mut h);
    let hash_lo = (h.finish() & 0xFF) as u8;
    let mut state = h.finish() ^ 0x9E37_79B9_7F4A_7C15;
    let mut digits = String::with_capacity(4);
    for _ in 0..4 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let rnd = u8::try_from((state >> 33) & 0xFF).unwrap_or(0);
        digits.push(char::from(b'0' + (rnd ^ hash_lo) % 10));
    }
    digits.parse::<u16>().unwrap_or(0)
}

/// 旧二进制入口（`game-gate.exe`）：argv 语义与改造前一致（`env::args().skip(1)`）。
///
/// 单测/`mir2-server` 都走 [`run_with_args`]，本函数只负责取进程 argv。
#[must_use]
pub fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    run_with_args(&args)
}

/// 角色分派入口：`args` = **角色名之后**的剩余 argv（与旧二进制的 `env::args().skip(1)` 等长同序，
/// 含首个可选配置文件路径）。启动参数解析、日志、端口、配置读取全部沿用 [`run_inner`]，
/// 退出码口径与 `fn main() -> Result<()>` 相同（成功 0，失败 1）。
///
/// # Panics
///
/// 仅在 tokio 运行期构建失败时 panic（与 `#[tokio::main]` 展开的行为一致）。
#[must_use]
pub fn run_with_args(args: &[String]) -> i32 {
    use std::io::Write as _;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Failed building the Runtime");
    let result = rt.block_on(run_inner(args));
    // 卡 `openmir2-close-attr-hardening` scope 3/6：关服断言（差值单列、非 0 不静默）。
    glog!("INF", "{}", close_attr::shutdown_assert_line());
    if !close_attr::identity().ok() {
        let id = close_attr::identity();
        glog!(
            "WRN",
            "CLOSE_ATTR_ASSERT_MISMATCH registered={} sum_reasons={} close_total={} delta_sessions={} delta_breakdown={}（差值非 0 必须归因）",
            id.registered,
            id.sum_reasons,
            id.close_total,
            id.delta_sessions,
            id.delta_breakdown
        );
    }
    // 退出前补一行终值（强杀拿不到，靠 10s 心跳兜底；见 `telemetry` 模块头）。
    glog!("INF", "{} (final)", telemetry::summary_line());
    let code = match result {
        Ok(()) => 0,
        Err(err) => {
            // 与 `fn main() -> Result<()>` 的 `Termination` 实现同形：`Error: {err:?}` 进 stderr。
            let _ = writeln!(std::io::stderr(), "Error: {err:?}");
            1
        }
    };
    // `process::exit` 跳过运行期退出清理，显式刷新，保持旧二进制"退出前输出可见"。
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    code
}

#[cfg(test)]
mod tests {
    /// **汇总行接线牙**（卡 `openmir2-gateway-session-slot-exhaustion`）：标识、`full=`、
    /// 槽表容量与会话峰值三个字段必须在源码里（删任一 ⇒ 红）。
    #[test]
    fn admission_line_is_wired() {
        let src = include_str!("lib.rs");
        let marker = format!("GAME_GATE_{}", "ADMISSION");
        // 模板本身不得包含完整 needle（否则 include_str! 会数到本测试自己）
        let full = format!("accepted={} {}{}", "{}", "full=", "{}");
        let slots = format!("max_{}=", "slots");
        let peak = format!("sessions_{}=", "max");
        assert!(src.contains(&marker), "汇总行标识缺失");
        assert!(src.contains(&full), "full 分支计数缺失");
        assert!(src.contains(&slots), "槽表容量字段缺失");
        assert!(src.contains(&peak), "会话峰值字段缺失");
    }

    use super::*;

    /// 卡 `openmir2-gate-packlen-validation`：畸形/超大包头长度必须被拒（Rust 侧对齐）。
    #[test]
    fn upstream_body_bound_rejects_pathological_lengths() {
        assert!(upstream_body_allowed(0));
        assert!(upstream_body_allowed(MAX_UPSTREAM_BODY));
        assert!(!upstream_body_allowed(MAX_UPSTREAM_BODY + 1));
        let pathological = ServerMessage {
            packet_code: 0,
            socket: 0,
            session_id: 0,
            ident: 0,
            session_index: 0,
            pack_length: i32::MIN,
        };
        assert!(
            !upstream_body_allowed(pathological.body_len()),
            "PackLength=i32::MIN 的绝对值（2 GiB）必须被拒，不得进入 vec! 分配"
        );
        let normal = ServerMessage {
            pack_length: -255,
            ..pathological
        };
        assert!(upstream_body_allowed(normal.body_len()), "正常帧不得误伤");
    }

    /// **跨栈 golden**（卡 `openmir2-gate-utf8-body-length`）：C# `ClientThread.BuildServerFrame`
    /// 产出的完整线上帧，必须与 Rust 的 `ServerMessage::to_bytes` + `gbk::encode` 逐字节相等。
    ///
    /// golden 由 C# 生产函数生成（`GATE_UTF8_GOLDEN_WRITE=1 dotnet test --filter GateUtf8FrameGolden`），
    /// 文件：`mir2-rs/tests/parity/golden/gate_utf8_frame/gate_control_frames.txt`。
    /// 这个测试证明的是「**两侧字节一致**」，不是「Rust 有 bug」——Rust 一直是字节口径。
    #[test]
    fn control_frame_golden_matches_csharp_oracle() {
        let golden =
            include_str!("../../../tests/parity/golden/gate_utf8_frame/gate_control_frames.txt");
        let mut checked = 0usize;
        for line in golden.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let (name, expected) = line.split_once('|').expect("golden 行格式必须是 name|hex");
            let (data, ident, session_id, socket, session_index): (&str, u16, u16, i32, i32) =
                match name {
                    "empty" => ("", u16::from(grobal2::GM_CLOSE), 0, 0, 0),
                    "ip" => ("127.0.0.1", u16::from(grobal2::GM_OPEN), 7, 9, 0),
                    "chinese" => ("中文角色", u16::from(grobal2::GM_OPEN), 3, 4, 0),
                    "chinese2" => ("热血传奇", u16::from(grobal2::GM_OPEN), 1, 2, 0),
                    "mixed" => ("ab热血12", u16::from(grobal2::GM_OPEN), 65535, i32::MAX, 42),
                    other => panic!("未知 golden 样本：{other}"),
                };
            let body = gbk::encode(data);
            let head = ServerMessage {
                packet_code: grobal2::PacketCode,
                socket,
                session_id,
                ident,
                session_index,
                pack_length: i32::try_from(body.len()).expect("样本长度可表示"),
            };
            let mut frame = head.to_bytes().to_vec();
            frame.extend_from_slice(&body);
            let mut actual = String::with_capacity(frame.len() * 2);
            for byte in &frame {
                use std::fmt::Write as _;
                write!(actual, "{byte:02x}").expect("写入 String 不会失败");
            }
            assert_eq!(actual, expected, "样本 {name} 与 C# oracle 不一致");
            checked += 1;
        }
        assert_eq!(checked, 5, "golden 必须覆盖 5 个样本");
    }

    /// 按线观测牙：端点启动行必须带线号（端点端口 ↔ gate 统计行的唯一人工对照点）。
    #[test]
    fn endpoint_started_line_carries_service_id() {
        let line = endpoint_started_line("127.0.0.1", 17_602, 2);
        assert!(line.contains("游戏网关[127.0.0.1:17602]已启动"), "{line}");
        assert!(line.contains("线号 2"), "{line}");
    }

    /// 接线牙：上界校验必须在 body 分配之前（删掉校验 ⇒ 红）。
    #[test]
    fn reader_validates_upstream_body_before_allocating() {
        let src = include_str!("lib.rs");
        let check = src
            .find("if !upstream_body_allowed(body_len)")
            .expect("读循环缺上界校验");
        let alloc = src
            .find("let mut body = vec![0u8; body_len];")
            .expect("缺 body 分配");
        assert!(check < alloc, "上界校验必须在分配之前");
    }

    fn deployed_speed() -> rules::SpeedRules {
        rules::SpeedRules {
            move_interval: 366,
            attack_interval: 500,
            ..rules::SpeedRules::oracle_defaults()
        }
    }

    fn gate_rules() -> rules::GateRules {
        rules::GateRules {
            chat_interval_enabled: true,
            chat_interval_ms: 800,
            speed: deployed_speed(),
        }
    }

    /// 构造客户端线缆帧：`#1` + Encode(12B CommandMessage) + `!`（客户端 face 无定长头）。
    fn walk_frame(direction: u16) -> Vec<u8> {
        let mut cmd = vec![0u8; COMMAND_MESSAGE_SIZE];
        cmd[4..6].copy_from_slice(&mir2_protocol::messages::CM_WALK.to_le_bytes());
        cmd[8..10].copy_from_slice(&direction.to_le_bytes());
        let mut frame = Vec::new();
        frame.extend_from_slice(b"#1");
        frame.extend_from_slice(&mir2_protocol::edcode::encode(&cmd));
        frame.push(b'!');
        assert!(
            frame.len() >= COMMAND_FIXED_LENGTH,
            "编码后必须过 <16 字节门"
        );
        frame
    }

    /// F5：经 relay 的帧判定入口注入 `CM_WALK`。登录包已入队（`DelayTime=1`）⇒ 60ms 处
    /// 队列非空、间隔未到 ⇒ **丢帧**（不是 DropKick）；drain 后同一会话按正常间隔规则
    /// （DelaySend 空队列支）**放行**。
    #[test]
    fn relay_walk_dropped_while_login_delay_pending_then_forwarded() {
        let rules = gate_rules();
        let mut session = SessionRules {
            chat: rules::ChatThrottle::new(1_000),
            speed: Arc::new(StdMutex::new(rules::SpeedState::new(1_000))),
        };
        session
            .speed
            .lock()
            .unwrap()
            .delays
            .send_delay_msg(1_000, 1); // = handle_login 的 SendDelayMsg(..., 1)
        assert_eq!(
            classify_frame(&walk_frame(1), true, &mut session, &rules, 400, 7, 1_060),
            Classified::Drop,
            "登录后 60ms：队列非空 ⇒ 丢帧，且**不** DropKick"
        );
        match classify_frame(&walk_frame(2), true, &mut session, &rules, 400, 7, 1_260) {
            Classified::Forward(decoded) => {
                assert_eq!(
                    u16::from_le_bytes([decoded[4], decoded[5]]),
                    mir2_protocol::messages::CM_WALK
                );
                assert_eq!(
                    u16::from_le_bytes([decoded[8], decoded[9]]),
                    2,
                    "转发的是第二帧"
                );
            }
            other => panic!("drain 后应放行，实际 {other:?}"),
        }
    }

    /// F5（端到端）：同一帧经 `handle_frame`（relay 的会话入口）注入：首帧被规则丢弃，
    /// **不向下游写任何字节**；第二帧被转发成 20B `GM_DATA` 头 + 12B 解码命令。
    #[tokio::test]
    async fn relay_session_entry_drops_then_forwards_walk_frame() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let downstream = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut head = [0u8; ServerMessage::SIZE];
            sock.read_exact(&mut head).await.unwrap();
            let msg = ServerMessage::from_bytes(&head).unwrap();
            let mut body = vec![0u8; msg.body_len()];
            sock.read_exact(&mut body).await.unwrap();
            (msg, body)
        });
        let stream = TcpStream::connect(addr).await.unwrap();
        let (_rd, mut wr) = stream.into_split();
        // 生产里写任务由 `link_loop` 的 `install_connection` 起；这里装同一条写通路。
        let down = Downstream::new("127.0.0.1".into(), 0);
        let (tx, mut rx) = mpsc::unbounded_channel::<Outbound>();
        let (close_tx, _close_rx) = watch::channel(false);
        down.install(1, tx, close_tx);
        let _writer = tokio::spawn(async move {
            while let Some(out) = rx.recv().await {
                let written = wr.write_all(&out.wire).await.is_ok() && wr.flush().await.is_ok();
                if let Some(ack) = out.ack {
                    let _ = ack.send(written);
                }
                if !written {
                    break;
                }
            }
        });
        let ctx = GateCtx {
            gate_addr: "127.0.0.1".into(),
            gate_port: 0,
            service_id: 0,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            route_owner: Arc::new(Mutex::new(HashMap::new())),
            indexes: Arc::new(Mutex::new(HashMap::new())),
            idle: Arc::new(Mutex::new(HashMap::new())),
            downstream: down,
            gate_rules: gate_rules(),
            nom_client_packet_size: 400,
        };
        let mut session = SessionRules {
            chat: rules::ChatThrottle::new(1_000),
            speed: Arc::new(StdMutex::new(rules::SpeedState::new(1_000))),
        };
        session
            .speed
            .lock()
            .unwrap()
            .delays
            .send_delay_msg(1_000, 1);
        assert_eq!(
            handle_frame(&walk_frame(1), true, &mut session, &ctx, 7, 0x1234, 1_060)
                .await
                .unwrap(),
            Step::Drop,
            "队列非空 ⇒ 规则丢帧，下游零字节"
        );
        assert_eq!(
            handle_frame(&walk_frame(2), true, &mut session, &ctx, 7, 0x1234, 1_260)
                .await
                .unwrap(),
            Step::Next,
            "drain 后放行"
        );
        let (head, body) = downstream.await.unwrap();
        assert_eq!(head.session_id, 7);
        assert_eq!(head.ident, u16::from(grobal2::GM_DATA));
        assert_eq!(
            head.pack_length,
            i32::try_from(COMMAND_MESSAGE_SIZE).unwrap()
        );
        assert_eq!(body.len(), COMMAND_MESSAGE_SIZE, "12B 解码态命令");
        assert_eq!(
            u16::from_le_bytes([body[8], body[9]]),
            2,
            "转发的是第二帧（第一帧必须没写下游）"
        );
    }

    /// 登录前路径用的 `GateCtx`：`Ignore` 根本不碰下游；`Login` 在 `packetLen` 门上就返回、
    /// 不发帧（`Downstream` 未 install）。
    fn prelogin_ctx() -> GateCtx {
        GateCtx {
            gate_addr: "127.0.0.1".into(),
            gate_port: 0,
            service_id: 0,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            route_owner: Arc::new(Mutex::new(HashMap::new())),
            indexes: Arc::new(Mutex::new(HashMap::new())),
            idle: Arc::new(Mutex::new(HashMap::new())),
            downstream: Downstream::new("127.0.0.1".into(), 0),
            gate_rules: gate_rules(),
            nom_client_packet_size: 400,
        }
    }

    /// 线缆帧：`#1` + Encode(12B CommandMessage) + `!`；`CM_SPELL`、`Tag=200`
    /// （`>= 128` ⇒ oracle `ClientSession.cs:333-336` 直接丢帧，不进延时表）。
    fn spell_drop_frame() -> Vec<u8> {
        let mut cmd = vec![0u8; COMMAND_MESSAGE_SIZE];
        cmd[4..6].copy_from_slice(&mir2_protocol::messages::CM_SPELL.to_le_bytes());
        cmd[8..10].copy_from_slice(&200u16.to_le_bytes());
        let mut frame = Vec::new();
        frame.extend_from_slice(b"#1");
        frame.extend_from_slice(&mir2_protocol::edcode::encode(&cmd));
        frame.push(b'!');
        frame
    }

    /// 桶映射本身（纯函数）：三族各归各桶，绝不都落到同一个桶。
    #[test]
    fn drop_bucket_maps_each_family() {
        assert_eq!(drop_bucket(mir2_protocol::messages::CM_WALK), 0);
        assert_eq!(drop_bucket(mir2_protocol::messages::CM_RUN), 0);
        assert_eq!(drop_bucket(mir2_protocol::messages::CM_HEAVYHIT), 1);
        assert_eq!(drop_bucket(mir2_protocol::messages::CM_SPELL), 2);
    }

    /// 规则丢弃**真的**进了桶：spell 的 Drop 让第 3 个桶 +1。
    /// 用「差值」而不是绝对值——其它用例也在用同一组全局计数器；
    /// 选 spell 桶是因为别的用例都不碰它。
    #[test]
    fn spell_drop_counts_into_spell_bucket() {
        let before = telemetry::RULE_DROPPED[2].load(std::sync::atomic::Ordering::Relaxed);
        let mut s = fresh_session();
        let got = classify_frame(
            &spell_drop_frame(),
            true,
            &mut s,
            &gate_rules(),
            400,
            7,
            1_000,
        );
        assert_eq!(got, Classified::Drop);
        let after = telemetry::RULE_DROPPED[2].load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!(
            after,
            before + 1,
            "spell 桶必须 +1（删掉分桶计数 ⇒ 本断言红）"
        );
    }

    fn fresh_session() -> SessionRules {
        SessionRules {
            chat: rules::ChatThrottle::new(1_000),
            speed: Arc::new(StdMutex::new(rules::SpeedState::new(1_000))),
        }
    }

    /// 登录前 1 字节：oracle `destinationSpan[2..(packetLen-1)]` = `[2..0]` 越界抛
    /// ArgumentOutOfRangeException，被 `ServerManager.cs:238` 的 catch 吞掉 ⇒ 丢帧、会话存活。
    /// 登录前的 1 字节**不是**心跳（心跳门在 `HandleLogin` 分支里，登录前走 `else`）。
    #[tokio::test]
    async fn prelogin_one_byte_frame_dropped_session_survives() {
        let ctx = prelogin_ctx();
        let mut session = fresh_session();
        let frame = [0x01_u8];
        assert_eq!(
            classify_frame(&frame, false, &mut session, &ctx.gate_rules, 400, 7, 1_000),
            Classified::Ignore,
            "登录前 1 字节 ⇒ 丢帧（不得进 Login）"
        );
        let step = handle_frame(&frame, false, &mut session, &ctx, 7, 0x1234, 1_000)
            .await
            .unwrap();
        assert_eq!(step, Step::Next, "会话必须存活（不得 Close/剔除）");
    }

    /// 登录前 2 字节：oracle `destinationSpan[2..1]` 越界抛 ArgumentOutOfRangeException，
    /// 被 catch 吞掉 ⇒ 丢帧、会话存活。
    #[tokio::test]
    async fn prelogin_two_byte_frame_dropped_session_survives() {
        let ctx = prelogin_ctx();
        let mut session = fresh_session();
        let frame = b"#1";
        assert_eq!(
            classify_frame(frame, false, &mut session, &ctx.gate_rules, 400, 7, 1_000),
            Classified::Ignore,
            "登录前 2 字节 ⇒ 丢帧（不得进 Login）"
        );
        let step = handle_frame(frame, false, &mut session, &ctx, 7, 0x1234, 1_000)
            .await
            .unwrap();
        assert_eq!(step, Step::Next, "会话必须存活（不得 Close/剔除）");
    }

    /// 登录前 3 字节（本卡修的偏差）：oracle `destinationSpan[2..2]` 是**空 span**，
    /// `EDCode.DeCodeString(ReadOnlySpan<byte>)` 的 `IsEmpty` 检查抛 ArgumentNullException，
    /// 被 `ServerManager.cs:238` 的 catch 吞掉 ⇒ 丢帧、会话存活。
    /// 旧实现（门 `< 3`）会把它当登录帧送进 `handle_login`，被 `packetLen <= 15` 判失败后关会话。
    #[tokio::test]
    async fn prelogin_three_byte_frame_dropped_session_survives() {
        let ctx = prelogin_ctx();
        let mut session = fresh_session();
        let frame = b"#1!";
        assert_eq!(
            classify_frame(frame, false, &mut session, &ctx.gate_rules, 400, 7, 1_000),
            Classified::Ignore,
            "登录前 3 字节 ⇒ 丢帧（不得进 Login）"
        );
        let step = handle_frame(frame, false, &mut session, &ctx, 7, 0x1234, 1_000)
            .await
            .unwrap();
        assert_eq!(step, Step::Next, "会话必须存活（不得 Close/剔除）");
    }

    /// 反向：登录前 4 字节**仍**走 `ClientLogin`——剥壳后 payload 为 `[2..3]` 的 1 字节，
    /// `packetLen=4` 落在 `(15,254)` 之外 ⇒ 校验失败 ⇒ `Kick(1)`（`Step::Close`）。
    /// 这条证明 ≤3 字节的忽略门没有被一并放宽到 ≥4。
    #[tokio::test]
    async fn prelogin_four_byte_frame_still_enters_login_and_is_kicked() {
        let ctx = prelogin_ctx();
        let mut session = fresh_session();
        let frame = b"#1!?"; // 4 字节
        assert_eq!(
            classify_frame(frame, false, &mut session, &ctx.gate_rules, 400, 7, 1_000),
            Classified::Login,
            "登录前 4 字节 ⇒ 仍进 Login（不得被一并忽略）"
        );
        match handle_frame(frame, false, &mut session, &ctx, 7, 0x1234, 1_000)
            .await
            .unwrap()
        {
            Step::Close(reason) => assert!(
                reason.contains("客户端登陆消息处理失败") && reason.contains("packetLen=4"),
                "必须是 ClientLogin 校验失败后 Kick(1)，实得: {reason}"
            ),
            other => panic!("登录前 4 字节必须 Close（Kick(1)），实得: {other:?}"),
        }
    }

    /// 离开路径的控制帧必须**同步**落地（oracle `ClientThread.Send` 的同步 `Socket.Send`，
    /// `ClientThread.cs:393-399`）：`send_frame_sync` 在写任务回执之前**不得**返回；
    /// 回执成功返回 `true`。写任务消失（链路死/`Stop`）时 `ack` 被丢弃 ⇒ 立即返回 `false`，
    /// 不得挂住会话任务。
    ///
    /// 判据不靠 sleep 碰运气：`timeout(50ms, &mut fut)` 只有「未来已就绪」才会是 `Ok`，
    /// 所以提前返回必定红；机器负载只会让超时更容易成立。
    #[tokio::test]
    async fn sync_control_frame_waits_for_writer_ack() {
        let down = Downstream::new("127.0.0.1".into(), 0);
        let (tx, mut rx) = mpsc::unbounded_channel::<Outbound>();
        let (close_tx, _close_rx) = watch::channel(false);
        down.install(1, tx, close_tx);

        // 1) 写任务还没确认 ⇒ 同步发送必须挂住。
        let mut send = Box::pin(down.send_frame_sync(vec![7, 8, 9]));
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut send)
                .await
                .is_err(),
            "写任务确认前 send_frame_sync 不得返回"
        );
        let out = rx.recv().await.expect("同步帧必须入队");
        assert_eq!(out.wire, vec![7, 8, 9], "入队字节不得被改写");
        // 2) 写任务回执 true ⇒ 同步发送返回 true。
        out.ack
            .expect("同步帧必须带回执")
            .send(true)
            .expect("回执接收端仍在等");
        assert!(send.await, "写任务确认成功 ⇒ true");

        // 3) 回执端被丢弃（写任务退出/Stop）⇒ false，且不得挂住。
        //    先 poll 一次让 future 真的入队（async fn 不 poll 不执行）。
        let mut send = Box::pin(down.send_frame_sync(vec![1]));
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut send)
                .await
                .is_err(),
            "写任务确认前 send_frame_sync 不得返回"
        );
        let out = rx.recv().await.expect("同步帧必须入队");
        drop(out);
        assert!(!send.await, "写任务消失 ⇒ false（不得一直等）");
    }

    /// `GAME_SID_EXHAUSTED` 是进程级静态计数；并行用例断言 delta 时必须串行，否则互相加数
    /// （用例各自只 +1，但读-改-写窗口重叠会让 delta 断言假红）。
    static SID_EXHAUSTED_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn lock_sid_exhausted() -> std::sync::MutexGuard<'static, ()> {
        SID_EXHAUSTED_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// B-4：槽位按「首个空槽」分配；全满时照 oracle 返回**最后一个非空槽**的 handle，
    /// 且不吞掉新连接（`ServerService.cs:131-147`）。
    #[test]
    fn session_slots_allocate_release_and_full_branch() {
        let mut slots = SessionSlots::new(2);
        assert_eq!(slots.allocate(11, 100), Some((100, None, 11)));
        assert_eq!(slots.allocate(22, 200), Some((200, None, 22)));
        assert_eq!(slots.active(), 2);
        assert_eq!(
            slots.allocate(33, 300),
            Some((200, Some(22), 33)),
            "槽满：返回最后一个非空槽（22）的 SckHandle，宿主 sid=22"
        );
        assert_eq!(slots.active(), 2, "槽满不新增槽");
        // 释放后同一 sid 可再用（旧 `used: HashSet` 泄漏的回归牙）。
        slots.release(11);
        assert_eq!(slots.active(), 1);
        assert_eq!(slots.allocate(11, 111), Some((111, None, 11)));
        // 回收必须按宿主匹配：槽满分支的新会话从未入槽，断开它不得误清宿主槽。
        slots.release(33);
        assert_eq!(slots.active(), 2, "33 从未入槽，release 不得清掉宿主槽");
    }

    /// **D-18 回归牙**（卡 `openmir2-sm-logon-cross-session-delivery`）：同线两条会话
    /// 撞到同一个 4 位候选 `SessionId` 时，**后者必须换到空闲值**，不得覆盖前者的会话键。
    ///
    /// 删除 `SessionSlots::claim_sid` 的 `live_sids` 判重（直接返回 candidate）⇒ 第二个
    /// `allocate` 返回 7 ⇒ 本用例红。反向：`release` 不释放键 ⇒ 第三个会话拿不到 7。
    #[test]
    fn session_slots_collision_gets_a_unique_sid() {
        let mut slots = SessionSlots::new(4);
        assert_eq!(slots.allocate(7, 100), Some((100, None, 7)));
        assert_eq!(
            slots.allocate(7, 200).expect("分配成功").2,
            8,
            "撞号必须换到下一个空闲 4 位值（否则后者覆盖前者的下行路由）"
        );
        assert_eq!(slots.live_sids.len(), 2);
        // 释放 7 后，新会话可以重新拿到 7。
        slots.release(7);
        assert_eq!(
            slots.allocate(7, 300).expect("分配成功").2,
            7,
            "键必须随槽回收而释放"
        );
        // 槽满分支不占用新键（它不入槽、不登记路由）。
        let mut full = SessionSlots::new(1);
        assert_eq!(full.allocate(9, 1).expect("分配成功").2, 9);
        let (h, donor, sid) = full.allocate(9, 2).expect("分配成功");
        assert_eq!(
            (h, donor, sid),
            (1, Some(9), 9),
            "槽满分支沿用候选、不登记新键"
        );
        assert_eq!(full.live_sids.len(), 1, "槽满分支不得泄漏 SessionId 键");
    }

    /// **卡 `openmir2-sessionid-exhaustion-fail-closed`（tier=R）**：`SessionId` 空间（10000）
    /// 耗尽 ⇒ **fail-closed**：`allocate` 返回 `None`、不占槽、不插入候选键、键集合前后完全一致、
    /// 遥测计数 +1；腾出一个键（等价于一条会话断开）后恢复可分配。oracle 是回落候选值**覆盖**
    /// 既有会话，本侧拒绝新会话（whitelist D-18 2026-12-07 订正）。
    ///
    /// 牙：耗尽分支改回 `Some(candidate)`（oracle 覆盖语义）⇒ 本用例红。
    #[test]
    fn session_slots_sid_exhaustion_fails_closed() {
        use std::sync::atomic::Ordering::Relaxed;
        let _serial = lock_sid_exhausted();
        // 容量注入 10001：生产 `MaxSession = 10000` 时 10000 键用尽必无空槽 ⇒ 该分支不可达，
        // 只能经测试注入面（`MIR2_GAME_GATE_MAX_SESSION`）构造。
        let mut slots = SessionSlots::new(10_001);
        for sid in 0..SESSION_ID_SPACE {
            slots.live_sids.insert(sid);
        }
        let keys_before = slots.live_sids.clone();
        let exhausted_before = GAME_SID_EXHAUSTED.load(Relaxed);
        assert_eq!(
            slots.allocate(5, 900),
            None,
            "空间耗尽必须显式失败，不得回落候选值覆盖既有会话"
        );
        assert_eq!(slots.active(), 0, "失败不得占槽");
        assert_eq!(slots.live_sids, keys_before, "失败不得改动在用的键集合");
        assert_eq!(
            GAME_SID_EXHAUSTED.load(Relaxed),
            exhausted_before + 1,
            "每次拒绝必须计数（遥测面）"
        );
        // 腾出一个键（等价于一条会话断开）⇒ 恢复可分配，且只占那一个键。
        slots.live_sids.remove(&7);
        let keys_after = slots.live_sids.clone();
        let (h, donor, sid) = slots.allocate(7, 901).expect("腾出键后必须恢复可分配");
        assert_eq!((h, donor, sid), (901, None, 7));
        assert_eq!(slots.active(), 1, "恢复后恰好占一槽");
        let mut expect_keys = keys_after;
        expect_keys.insert(7);
        assert_eq!(slots.live_sids, expect_keys, "恢复后键集合 = 原集合");
        assert_eq!(
            GAME_SID_EXHAUSTED.load(Relaxed),
            exhausted_before + 1,
            "成功分配不得再计数"
        );
    }

    /// **A4 补强（卡 `openmir2-sessionid-exhaustion-fail-closed`，tier=R）**：耗尽拒绝时**既有会话的
    /// 槽位绑定与路由身份**必须原样保留——旧覆盖行为会把候选键压到既有会话上（D-18 实测：前者的
    /// 下行帧被改投到后者连接、写端被丢弃）。本牙把不变量钉到「槽表 handle↔sid 逐项不变 +
    /// 失败后既有 sid 仍能按自己的槽释放」，比只比键集合更接近 route_tx/帧归属面。
    ///
    /// 牙：耗尽分支改回 `Some(candidate)`（oracle 覆盖语义）⇒ `allocate` 不再返回 `None`，
    /// 本用例在首个断言即红（并连带改动槽表/键集合）。
    #[test]
    fn session_slots_exhaustion_rejection_keeps_existing_route_identity() {
        let _serial = lock_sid_exhausted();
        let mut slots = SessionSlots::new(10_001);
        // 一条「正在玩」的既有会话：sid=7、socket handle=700。
        assert_eq!(slots.allocate(7, 700), Some((700, None, 7)));
        // 其余 9999 个键被别人占着（容量注入 10001 ⇒ 还剩空槽，可走到 claim_sid 的耗尽分支）。
        for sid in 0..SESSION_ID_SPACE {
            if sid != 7 {
                slots.live_sids.insert(sid);
            }
        }
        let before: Vec<Option<(u16, i32)>> = slots
            .slots
            .iter()
            .map(|s| s.as_ref().map(|o| (o.sid, o.handle)))
            .collect();
        let keys_before = slots.live_sids.clone();
        // 候选撞既有会话 7，且空间无空闲 ⇒ 必须拒绝，不得把 7 覆盖/改绑到新连接。
        assert_eq!(
            slots.allocate(7, 701),
            None,
            "耗尽必须显式失败（不得覆盖既有会话的会话键）"
        );
        let after: Vec<Option<(u16, i32)>> = slots
            .slots
            .iter()
            .map(|s| s.as_ref().map(|o| (o.sid, o.handle)))
            .collect();
        assert_eq!(
            after, before,
            "拒绝不得改动既有会话的槽位绑定（handle↔sid）"
        );
        assert_eq!(slots.live_sids, keys_before, "拒绝不得改动会话键集合");
        // 既有会话仍按自己的 sid 命中自己的槽（路由身份未错位）；释放后键才释放。
        slots.release(7);
        assert_eq!(slots.active(), 0, "release(7) 必须命中既有会话自己的槽");
        assert!(!slots.live_sids.contains(&7), "释放后键才释放");
    }

    /// **A5（同卡）**：非耗尽路径**零变化**——非撞号候选原样返回（线上 4 位值不变）、
    /// 无撞号的 `allocate` 仍返回 `(handle, None, candidate)`、槽满借用分支不参与 sid 分配、
    /// 拒绝计数不涨。
    ///
    /// 牙：把 `claim_sid` 的起点改成 `(candidate + 1) % SESSION_ID_SPACE` ⇒ 首个断言红
    ///（首选候选被改，非撞号会话的线上值随之改变）。
    #[test]
    fn session_slots_non_exhausted_path_unchanged() {
        use std::sync::atomic::Ordering::Relaxed;
        let _serial = lock_sid_exhausted();
        let exhausted_before = GAME_SID_EXHAUSTED.load(Relaxed);
        // 非撞号：候选原样返回（oracle 同值 ⇒ 线上字节不变）。
        let mut slots = SessionSlots::new(4);
        assert_eq!(slots.claim_sid(7), Some(7), "非撞号必须原样返回候选");
        assert_eq!(slots.claim_sid(8), Some(8), "下一个非撞号同样原样");
        // 常规分配形：首个空槽、donor=None、sid=候选。
        let mut fresh = SessionSlots::new(2);
        assert_eq!(fresh.allocate(42, 4242), Some((4242, None, 42)));
        // 槽满借用分支沿用候选、不新占键（oracle 语义），也不触碰拒绝计数。
        let mut full = SessionSlots::new(1);
        assert_eq!(full.allocate(3, 30), Some((30, None, 3)));
        assert_eq!(full.allocate(3, 31), Some((30, Some(3), 3)));
        assert_eq!(
            GAME_SID_EXHAUSTED.load(Relaxed),
            exhausted_before,
            "非耗尽路径不得触碰拒绝计数"
        );
    }

    /// 卡 `openmir2-clock-source-single`（f2 复核）：`gen_session_id` 的生产熵源取
    /// `unix_millis()` 的**低 32 位**。回归牙——旧写法 `u32::try_from(unix_millis())` 在真实
    /// epoch 毫秒（≈1.79e12 > u32::MAX）下恒 `Err` ⇒ 熵恒 0；掩码口径也不同于旧的
    /// `subsec_nanos()`（后者是秒内亚秒纳秒，与整毫秒低位无关）。
    ///
    /// 变异牙：把 `gen_session_id_entropy` 改回 `u32::try_from(epoch_ms).unwrap_or(0)` ⇒
    /// 熵恒 0 ⇒ 下面 `assert_ne!(a, 0)` / `assert_ne!(a, b)` 红。
    #[test]
    fn session_id_entropy_uses_low_32_bits_of_epoch_ms() {
        // 真实量级：2026-12 的 epoch 毫秒 ≈ 1.79e12（显著大于 u32::MAX）。
        const MS_A: i64 = 1_794_000_000_000;
        const MS_B: i64 = 1_794_000_000_123;
        let a = gen_session_id_entropy(MS_A);
        let b = gen_session_id_entropy(MS_B);
        assert_ne!(a, 0, "低 32 位掩码后不得恒 0（直接 try_from 会饱和成 0）");
        assert_eq!(a, 2_998_637_568, "MS_A & 0xFFFF_FFFF 的确定值");
        assert_ne!(a, b, "相邻毫秒必须得到不同 seed");
        assert_ne!(b, 123_000_000, "低 32 位毫秒 ≠ 旧口径的秒内纳秒");
        // 掩码跨 2^32 边界仍取低位：
        assert_eq!(gen_session_id_entropy(4_294_967_296), 0);
        assert_eq!(gen_session_id_entropy(4_294_967_297), 1);
    }

    /// **卡 `openmir2-sessionid-collision-birthday-proof`（tier=L）**：拆分后的纯函数核与拆分前
    /// 旧实现（把 `subsec_nanos()` 改为显式 `entropy` 入参）输出**逐值相等**——证明本次拆分只换
    /// 熵源、算法未变。样本 10 组，含 `entropy=0` 与 `u32::MAX`、空 seed 等边界。
    ///
    /// 牙：改动核里任一常量或哈希输入顺序（如删 `entropy.hash(&mut h)`）⇒ 至少一组不等 ⇒ 红。
    #[test]
    fn gen_session_id_with_matches_legacy_algorithm() {
        // 拆分前 `gen_session_id` 的函数体（熵改为入参）——测试侧参照件，禁止与生产核互相调用。
        fn legacy(seed_src: &str, entropy: u32) -> u16 {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            seed_src.hash(&mut h);
            entropy.hash(&mut h);
            let hash_lo = (h.finish() & 0xFF) as u8;
            let mut state = h.finish() ^ 0x9E37_79B9_7F4A_7C15;
            let mut digits = String::with_capacity(4);
            for _ in 0..4 {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let rnd = u8::try_from((state >> 33) & 0xFF).unwrap_or(0);
                digits.push(char::from(b'0' + (rnd ^ hash_lo) % 10));
            }
            digits.parse::<u16>().unwrap_or(0)
        }
        let cases: [(&str, u32); 10] = [
            ("127.0.0.1:7200|7200|1", 0),
            ("127.0.0.1:7200|7200|2", u32::MAX),
            ("sid-proof-0", 1),
            ("sid-proof-1", 0x00FF_FFFF),
            ("sid-proof-2", 0x1234_5678),
            ("sid-proof-3", 0xDEAD_BEEF),
            ("loadbot-500", 42),
            ("192.168.1.10:7200|7200|7", 1_000_000_007),
            ("", 0),
            ("a", 999),
        ];
        for &(seed, entropy) in &cases {
            assert_eq!(
                gen_session_id_with(seed, entropy),
                legacy(seed, entropy),
                "拆分后核与旧实现必须逐值相等：seed={seed:?} entropy={entropy}"
            );
        }
    }

    /// **卡 `openmir2-sessionid-collision-birthday-proof`（tier=L）**：生日界证明（确定性、不读墙钟）。
    ///
    /// 构造：`n = 1000` 条会话（目标并发档），候选 = `gen_session_id_with("sid-proof-{i}", ENTROPY)`，
    /// `ENTROPY = 0xC0FF_EE00` 固定 ⇒ 每次复跑同一候选序列（纯函数核，见上一用例）。
    /// 键空间 = [`SESSION_ID_SPACE`] = `10_000`：`gen_session_id_with` 只产 4 轮 `% 10` 十进制位
    /// （`0..=9999`，见其函数体与常量定义）。
    /// 期望：oracle 语义（候选直接作 `SessionContainer` 键）下无撞号概率
    /// `P = Π_{i=0}^{999}(1 - i/10000) ≈ e^{-1000·999/2/10000} ≈ 2.1e-22` ⇒ 实际必然撞号；
    /// 新语义（`claim_sid` 顺序找空闲键）下 1000 个 `SessionId` 两两不同。
    /// 用例内按占用模型算出生日期望 `E[碰撞] ≈ 48.3`、`σ ≈ 6.6`，打印
    /// `BIRTHDAY_PROOF …` 并断言实测碰撞数落在期望 ±4σ 内（同时断言 ≥1）。
    ///
    /// 牙：`claim_sid` 分配分支改回直接返回候选（oracle 覆盖）⇒ 新语义侧出现重复 ⇒ 红。
    #[test]
    fn session_id_birthday_bound_old_collides_new_unique() {
        const N: usize = 1000;
        const ENTROPY: u32 = 0xC0FF_EE00;
        let candidates: Vec<u16> = (0..N)
            .map(|i| gen_session_id_with(&format!("sid-proof-{i}"), ENTROPY))
            .collect();
        // oracle 语义：候选值直接当会话键 ⇒ 重复即覆盖（后者顶掉前者的路由）。
        let old_distinct: std::collections::HashSet<u16> = candidates.iter().copied().collect();
        let dups = N - old_distinct.len();
        // 生日期望（占用模型）：E[distinct] = m(1-(1-1/m)^n)，E[碰撞] = n - E[distinct]；
        // Var(碰撞) = m·p(1-p) + m(m-1)·((1-2/m)^n - (1-1/m)^{2n})，p = E[distinct]/m。
        // m = SESSION_ID_SPACE = 10_000，n = 1000 ⇒ E[碰撞] ≈ 48.3、σ ≈ 6.6。
        let m = f64::from(SESSION_ID_SPACE);
        let n = f64::from(u32::try_from(N).expect("样本量在 u32 内"));
        let expected_distinct = m * (1.0 - (1.0 - 1.0 / m).powf(n));
        let expected_dups = n - expected_distinct;
        let q = 1.0 - 1.0 / m;
        let p = expected_distinct / m;
        let var_dups =
            m * p * (1.0 - p) + m * (m - 1.0) * ((1.0 - 2.0 / m).powf(n) - q.powf(2.0 * n));
        let sigma = var_dups.max(0.0).sqrt();
        eprintln!(
            "BIRTHDAY_PROOF n={N} space={SESSION_ID_SPACE} old_distinct={} dups={dups} E[dups]={expected_dups:.1} sigma={sigma:.1} band=[{:.1},{:.1}]",
            old_distinct.len(),
            expected_dups - 4.0 * sigma,
            expected_dups + 4.0 * sigma
        );
        assert!(
            dups >= 1,
            "固定种子 n=1000 / 空间 10^4：oracle 语义必须出现撞号（无撞号概率 ≈ 2.1e-22；实测 dups={dups}）"
        );
        assert!(
            (f64::from(u32::try_from(dups).expect("碰撞数在 u32 内")) - expected_dups).abs()
                <= 4.0 * sigma,
            "实测碰撞数必须落在生日期望 ±4σ 内：dups={dups} E={expected_dups:.1} σ={sigma:.1}"
        );
        // 新语义：逐条经生产接缝 `claim_sid` 分配唯一键。
        let mut slots = SessionSlots::new(N);
        let mut new_distinct = std::collections::HashSet::new();
        for &candidate in &candidates {
            let sid = slots.claim_sid(candidate).expect("1000 << 10000：空间充足");
            assert!(new_distinct.insert(sid), "新语义下 SessionId 必须两两不同");
        }
        assert_eq!(new_distinct.len(), N, "1000 条会话必须拿到 1000 个不同键");
        assert_eq!(slots.live_sids.len(), N);
    }

    // ------------------------------------------------------------------
    // audit #18：GameGate↔GameSvr 保活/超时（tier=R）的构造级判据
    // ------------------------------------------------------------------

    fn link_state() -> GateState {
        GateState {
            running: RunningState::Running,
            gate_ready: false,
            check_server_fail: false,
            check_server_fail_count: 0,
            last_server_tick: 1_000,
        }
    }

    /// C1：`TimedService.KeepAlive` 的 10s 门是严格 `>`（`TimedService.cs:71`）。
    #[test]
    fn keepalive_period_is_strictly_greater() {
        assert!(!keepalive_due(10_000, 0, 10_000), "恰好 10000ms 不得触发");
        assert!(keepalive_due(10_001, 0, 10_000), "10001ms 必须触发");
        assert_eq!(KEEPALIVE_MS, 10_000);
    }

    /// C2：`CheckServerTimeOut` 的 3min 边界是严格 `>`，触发即
    /// `CheckServerFail=true` + `Stop()`(动作) + 计数 +1（`ClientThread.cs:463-472`）。
    #[test]
    fn check_server_timeout_boundary_marks_fail_and_counts() {
        assert_eq!(CHECK_SERVER_TIMEOUT_MS, 3 * 60 * 1000);
        let mut st = link_state();
        assert_eq!(
            connected_state_action(&mut st, 1_000 + 180_000, CHECK_SERVER_TIMEOUT_MS),
            KeepaliveTick::Idle,
            "恰好 3min 不得超时（oracle 是 `>`）"
        );
        assert!(!st.check_server_fail);
        assert_eq!(st.check_server_fail_count, 0);

        assert_eq!(
            connected_state_action(&mut st, 1_000 + 180_001, CHECK_SERVER_TIMEOUT_MS),
            KeepaliveTick::TimeoutStop { fail_count: 1 },
            "3min+1ms 必须走 CheckServerTimeOut"
        );
        assert!(st.check_server_fail, "超时后 CheckServerFail 必须置真");
        assert_eq!(st.check_server_fail_count, 1);
    }

    /// C5：超时后的动作/顺序——失败计数逐 tick +1，到 `ushort.MaxValue` 的下一轮转
    /// `MaxRetries` 的上限对应 oracle `src/GameGate/Services/ClientThread.cs:491` 的 `CheckServerFailCount >= ushort.MaxValue`。
    #[test]
    fn timeout_then_retry_until_max_retries() {
        let mut st = link_state();
        assert_eq!(
            connected_state_action(&mut st, 181_001, CHECK_SERVER_TIMEOUT_MS),
            KeepaliveTick::TimeoutStop { fail_count: 1 }
        );
        for expected in 2..=U16_MAX {
            assert_eq!(
                connected_state_action(&mut st, 181_010, CHECK_SERVER_TIMEOUT_MS),
                KeepaliveTick::RetryConnect {
                    fail_count: expected
                },
                "CheckServerFail 分支每 tick 计数 +1"
            );
        }
        assert_eq!(
            connected_state_action(&mut st, 181_010, CHECK_SERVER_TIMEOUT_MS),
            KeepaliveTick::RetryConnect { fail_count: 65_536 },
            "65535 <= ushort.MaxValue 仍走重连分支"
        );
        assert_eq!(
            connected_state_action(&mut st, 181_010, CHECK_SERVER_TIMEOUT_MS),
            KeepaliveTick::MaxRetries
        );
        assert_eq!(U16_MAX, u32::from(u16::MAX));
    }

    /// audit #18 ② 的可达性：`TimeoutStop`（3min）分支要求 `!gate_ready && !check_server_fail`。
    ///
    /// 生产路径里**所有**置 `gate_ready = false` 的地方（读 EOF / 写失败判死）都同时置
    /// `check_server_fail = true` ⇒ 普通断链走 `RetryConnect`，3min 分支不可达。唯一能让
    /// `check_server_fail` 留在 `false` 的是窄竞态：写失败判死先把 `gate_ready` 置假，随后
    /// 读循环处理到在途的 `GM_CHECKSERVER` 又清零 fail（并刷新 tick）。本用例钉住这两条
    /// 状态序列的判定结果（构造级；进程级竞态无法确定性注入）。
    #[test]
    fn timeout_branch_needs_the_write_failure_race() {
        // 普通断链：两标志同时置真 ⇒ 每 tick 都是重连，不会进 3min 分支。
        let mut st = link_state();
        st.gate_ready = false;
        st.check_server_fail = true;
        assert_eq!(
            connected_state_action(
                &mut st,
                1_000 + CHECK_SERVER_TIMEOUT_MS + 1,
                CHECK_SERVER_TIMEOUT_MS
            ),
            KeepaliveTick::RetryConnect { fail_count: 1 },
            "普通断链必须先走 Start() 重连分支"
        );

        // 窄竞态后：`!gate_ready && !check_server_fail` ⇒ 3min 严格 `>` 才 TimeoutStop。
        let mut st = link_state();
        st.gate_ready = false; // 写失败判死（`writer` → Dead → GateReady=false）
        st.check_server_fail = false; // 随后到达的 GM_CHECKSERVER 清零 fail
        st.last_server_tick = 1_000;
        assert_eq!(
            connected_state_action(
                &mut st,
                1_000 + CHECK_SERVER_TIMEOUT_MS,
                CHECK_SERVER_TIMEOUT_MS
            ),
            KeepaliveTick::Idle,
            "恰好 3min 不得触发（严格 `>`）"
        );
        assert_eq!(
            connected_state_action(
                &mut st,
                1_000 + CHECK_SERVER_TIMEOUT_MS + 1,
                CHECK_SERVER_TIMEOUT_MS
            ),
            KeepaliveTick::TimeoutStop { fail_count: 1 }
        );
    }

    /// audit #18 ③ + `RestSessionArray`：链路建立/断开把会话摘出空闲清理面
    /// （oracle `SessionInfo.Socket = null`），但会话登记本身**保留**（不清表）。
    /// 牙：`detach_idle_sessions` 改成 `idle.clear()` ⇒ `len()` 变 0 ⇒ 红；把
    /// `session_sweep_loop` 的 `idle_eligible` 门删掉 ⇒ 进程级
    /// `downstream_drop_detaches_existing_sessions_from_idle_close` 红。
    #[tokio::test]
    async fn rest_session_array_detaches_idle_but_keeps_sessions() {
        let idle: IdleSessions = Arc::new(Mutex::new(HashMap::new()));
        let (close, _rx) = watch::channel(false);
        idle.lock().await.insert(
            7,
            IdleEntry {
                last_recv_ms: Arc::new(AtomicI32::new(1_000)),
                idle_eligible: true,
                close,
            },
        );
        detach_idle_sessions(&idle).await;
        {
            let guard = idle.lock().await;
            assert_eq!(guard.len(), 1, "RestSessionArray 不得清空会话登记");
            assert!(!guard[&7].idle_eligible, "断链后会话必须不再参与空闲清理");
        }
        // 幂等：重连再次 RestSessionArray 不会改变结论。
        detach_idle_sessions(&idle).await;
        assert!(!idle.lock().await[&7].idle_eligible);
    }

    /// Moderate 2（`Stop()` 全关）：oracle `ClientThread.Stop()` 的 `_clientSocket.Close()`
    /// 同时终止读/写。本实现用关闭信号唤醒读循环、并摘掉写端——**两个任务都必须退出**
    /// （旧实现只对写半端 `shutdown()`，读循环没有关闭信号）。真实 TCP 对端同时必须读到 EOF。
    #[tokio::test]
    async fn stop_closes_the_downstream_socket_fully() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let peer = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1];
            let eof = matches!(
                tokio::time::timeout(Duration::from_millis(300), sock.read(&mut buf)).await,
                Ok(Ok(0))
            );
            // **不要立刻关对端**：否则对端关闭会反过来唤醒网关读循环，掩盖“只半关写端”。
            tokio::time::sleep(Duration::from_millis(800)).await;
            eof
        });
        let stream = TcpStream::connect(addr).await.unwrap();
        let down = Downstream::new("127.0.0.1".into(), addr.port());
        let ctx = LinkCtx {
            downstream: down.clone(),
            sessions: Arc::new(Mutex::new(HashMap::new())),
            route_owner: Arc::new(Mutex::new(HashMap::new())),
            indexes: Arc::new(Mutex::new(HashMap::new())),
            idle: Arc::new(Mutex::new(HashMap::new())),
            state: Arc::new(StdMutex::new(GateState {
                running: RunningState::Running,
                gate_ready: true,
                check_server_fail: false,
                check_server_fail_count: 0,
                last_server_tick: now_ms(),
            })),
            local_endpoint: "127.0.0.1:0".into(),
            srv_addr: "127.0.0.1".into(),
            srv_port: addr.port(),
            period: Duration::from_millis(10),
            max_item_speed: 6,
            timeout_ms: 60_000,
            gm_close_delay_ms: None,
        };
        let (events, mut events_rx) = mpsc::unbounded_channel();
        let generation = down.next_generation();
        install_connection(&ctx, generation, stream, &events);
        down.stop();
        // 读、写任务各发一次 Dead：两个都到 = 读循环也被关闭信号唤醒（不是只半关写端）。
        let mut dead = 0;
        for _ in 0..2 {
            match tokio::time::timeout(Duration::from_millis(500), events_rx.recv()).await {
                Ok(Some(LinkEvent::Dead(g))) if g == generation => dead += 1,
                other => panic!("Stop() 后读写任务必须都退出并报 Dead，实得 {other:?}"),
            }
        }
        assert_eq!(dead, 2, "读/写任务都必须退出");
        assert!(peer.await.unwrap(), "全关后对端必须读到 EOF");
    }

    /// C4：`GateReady` 时只发健康帧并清零计数；GM_STOP 后停发，10min 维护窗口严格 `>`。
    #[test]
    fn gate_ready_sends_and_stop_uses_maintenance_window() {
        let mut st = link_state();
        st.gate_ready = true;
        st.check_server_fail_count = 42;
        assert_eq!(
            connected_state_action(&mut st, 200_000, CHECK_SERVER_TIMEOUT_MS),
            KeepaliveTick::Send
        );
        assert_eq!(st.check_server_fail_count, 0, "就绪态必须清零失败计数");

        let mut stopped = link_state();
        stopped.running = RunningState::Stop;
        assert_eq!(
            connected_state_action(
                &mut stopped,
                1_000 + MAINTENANCE_MS,
                CHECK_SERVER_TIMEOUT_MS
            ),
            KeepaliveTick::Idle,
            "恰好 10min 不得重连"
        );
        assert_eq!(
            connected_state_action(
                &mut stopped,
                1_000 + MAINTENANCE_MS + 1,
                CHECK_SERVER_TIMEOUT_MS
            ),
            KeepaliveTick::Maintenance,
            "10min+1ms 才走维护结束分支"
        );
        assert!(!stopped.gate_ready, "Stop 分支不得发健康帧");
    }

    /// C3：15 天会话超时（`GateShare.SessionTimeOutTime`）与 120s 扫描周期；
    /// 判定是严格 `>`（`ClientThread.cs:418`）。
    #[test]
    fn session_idle_timeout_is_strictly_greater() {
        assert_eq!(SESSION_IDLE_MS, 15 * 24 * 60 * 60 * 1000);
        assert_eq!(SESSION_SWEEP_MS, 120_000);
        assert!(
            !session_idle_expired(SESSION_IDLE_MS, 0, SESSION_IDLE_MS),
            "恰好 15 天不得清理"
        );
        assert!(
            session_idle_expired(SESSION_IDLE_MS + 1, 0, SESSION_IDLE_MS),
            "15 天 +1ms 必须清理"
        );
        assert!(!session_idle_expired(5_000, 1_000, SESSION_IDLE_MS));
        assert!(session_idle_expired(
            1_000 + SESSION_IDLE_MS + 1,
            1_000,
            SESSION_IDLE_MS
        ));
    }

    /// B-4：`GateShare.MaxSession`(=10000) 全满再分配不 panic，且返回最后一个非空槽。
    #[test]
    fn session_slots_full_at_oracle_max_does_not_panic() {
        let mut slots = SessionSlots::new(MAX_SESSION);
        for i in 0..MAX_SESSION {
            let sid = u16::try_from(i % 10_000).unwrap();
            let handle = i32::try_from(i).unwrap();
            assert_eq!(slots.allocate(sid, handle), Some((handle, None, sid)));
        }
        assert_eq!(
            slots.allocate(1, 42),
            Some((
                i32::try_from(MAX_SESSION - 1).unwrap(),
                Some(u16::try_from(MAX_SESSION - 1).unwrap()),
                1
            )),
            "第 10001 个连接返回最后一个槽（9999）的 handle，不 panic"
        );
    }
    // ---------------- 下行 ItemSpeed / CM_TURN 接线牙（2026-12-20 续卡） ----------------

    /// 客户端命令帧：`CM_TURN` + `direction`（与 `walk_frame` 同壳）。
    fn turn_frame(direction: u16) -> Vec<u8> {
        let mut cmd = vec![0u8; COMMAND_MESSAGE_SIZE];
        cmd[4..6].copy_from_slice(&mir2_protocol::messages::CM_TURN.to_le_bytes());
        cmd[8..10].copy_from_slice(&direction.to_le_bytes());
        let mut frame = b"#1".to_vec();
        frame.extend_from_slice(&mir2_protocol::edcode::encode(&cmd));
        frame.push(b'!');
        frame
    }

    /// 客户端 face 登录帧：`#1` + EDCode(GBK(text)) + `!`（照 `relay.rs::login_frame`）。
    fn login_frame_for_test(text: &str) -> Vec<u8> {
        let mut frame = b"#1".to_vec();
        frame.extend_from_slice(&mir2_protocol::edcode::encode(&gbk::encode(text)));
        frame.push(b'!');
        frame
    }

    fn downlink_ctx(sessions: Sessions, max_item_speed: i64) -> LinkCtx {
        LinkCtx {
            downstream: Downstream::new("127.0.0.1".into(), 0),
            sessions,
            route_owner: Arc::new(Mutex::new(HashMap::new())),
            indexes: Arc::new(Mutex::new(HashMap::new())),
            idle: Arc::new(Mutex::new(HashMap::new())),
            state: Arc::new(StdMutex::new(GateState {
                running: RunningState::Running,
                gate_ready: true,
                check_server_fail: false,
                check_server_fail_count: 0,
                last_server_tick: 1_000,
            })),
            local_endpoint: "127.0.0.1:0".into(),
            srv_addr: "127.0.0.1".into(),
            srv_port: 0,
            period: Duration::from_millis(10),
            max_item_speed,
            timeout_ms: 60_000,
            gm_close_delay_ms: None,
        }
    }

    fn gm_data_head(session_id: u16, pack_length: i32) -> ServerMessage {
        ServerMessage {
            packet_code: grobal2::PacketCode,
            socket: 0x1234,
            session_id,
            ident: u16::from(grobal2::GM_DATA),
            session_index: 0,
            pack_length,
        }
    }

    /// 下行接线牙：`deliver_gm_data` 先按 oracle `ProcessServerPacket` 更新共享 `SpeedState`
    /// （`SM_LOGON` 采 SvrObjectId，`SM_CHARSTATUSCHANGED` 同 Recog 才写 ItemSpeed/DefItemSpeed，
    /// Series=9 被 MaxItemSpeed=6 夹到 6），再把同一帧原样写给客户端（wire 字节不变）。
    ///
    /// 红检：删掉 `deliver_gm_data` 里的 `apply_server_command` 调用 ⇒ item_speed 保持 0；
    /// 去掉 `SvrObjectId == Recog` 门 ⇒ 未登录时 Recog=42 也会写 ⇒ 断言红；
    /// 去掉 `_MIN` 夹取 ⇒ Series=9 写成 9 ⇒ 断言红。
    #[tokio::test]
    async fn deliver_gm_data_updates_shared_speed_state_and_forwards_unchanged_wire() {
        use mir2_protocol::frame::CommandMessage;
        use mir2_protocol::messages as m;

        let shared_speed = Arc::new(StdMutex::new(rules::SpeedState::new(1_000)));
        let (tx, mut rx) = mpsc::unbounded_channel();
        let sessions: Sessions = Arc::new(Mutex::new(HashMap::new()));
        sessions.lock().await.insert(
            7,
            SessionRoute {
                tx,
                initiator: Arc::new(AtomicU8::new(0)),
                speed: Arc::clone(&shared_speed),
            },
        );
        let ctx = downlink_ctx(sessions, 6);

        // 未采 SvrObjectId 前：Recog=42 的 CHARSTATUSCHANGED 必须被忽略，但帧仍照常转发。
        let status_before =
            CommandMessage::make(i32::from(m::SM_CHARSTATUSCHANGED), 42, 0, 0, 9).to_bytes();
        deliver_gm_data(&ctx, &gm_data_head(7, 12), &status_before).await;
        let (wire, ident) = rx.recv().await.unwrap();
        assert_eq!(ident, m::SM_CHARSTATUSCHANGED);
        assert_eq!(
            wire,
            client_frame(12, &status_before),
            "下行 wire 字节不得被规则改动"
        );
        assert_eq!(
            {
                let s = shared_speed.lock().unwrap();
                (s.item_speed, s.def_item_speed, s.svr_object_id)
            },
            (0, 0, 0),
            "SvrObjectId=0≠Recog(42) ⇒ 不写 ItemSpeed"
        );

        // SM_LOGON 采 SvrObjectId=42（并转发）。
        let logon = CommandMessage::make(i32::from(m::SM_LOGON), 42, 0, 0, 0).to_bytes();
        deliver_gm_data(&ctx, &gm_data_head(7, 12), &logon).await;
        let (wire, _) = rx.recv().await.unwrap();
        assert_eq!(wire, client_frame(12, &logon));
        assert_eq!(shared_speed.lock().unwrap().svr_object_id, 42);

        // 同 Recog：Series=9，MaxItemSpeed=6 ⇒ Def=9、Item=6。
        deliver_gm_data(&ctx, &gm_data_head(7, 12), &status_before).await;
        let (wire, _) = rx.recv().await.unwrap();
        assert_eq!(wire, client_frame(12, &status_before));
        {
            let s = shared_speed.lock().unwrap();
            assert_eq!((s.item_speed, s.def_item_speed), (6, 9));
        }

        // 不同 Recog 的 CHARSTATUSCHANGED 忽略，但仍转发。
        let wrong =
            CommandMessage::make(i32::from(m::SM_CHARSTATUSCHANGED), 43, 0, 0, 2).to_bytes();
        deliver_gm_data(&ctx, &gm_data_head(7, 12), &wrong).await;
        let (wire, _) = rx.recv().await.unwrap();
        assert_eq!(wire, client_frame(12, &wrong));
        let s = shared_speed.lock().unwrap();
        assert_eq!((s.item_speed, s.def_item_speed), (6, 9), "Recog 不符不改写");
    }

    /// `classify_frame` 的 `CM_TURN` 路径：恒 `Forward`（不丢帧），并通过共享 `SpeedState` 读取/
    /// 更新 `LastDirection` 与 `TurnTick`（350ms 边界；`SpeedState` 初值 turn_tick=会话创建 1_000）。
    #[test]
    fn classify_frame_cm_turn_forwards_and_updates_shared_speed_state() {
        let shared = Arc::new(StdMutex::new(rules::SpeedState::new(1_000)));
        let mut session = SessionRules {
            chat: rules::ChatThrottle::new(1_000),
            speed: Arc::clone(&shared),
        };
        let rules = gate_rules();

        match classify_frame(&turn_frame(3), true, &mut session, &rules, 400, 7, 1_100) {
            Classified::Forward(decoded) => {
                assert_eq!(
                    u16::from_le_bytes([decoded[4], decoded[5]]),
                    mir2_protocol::messages::CM_TURN
                );
                assert_eq!(u16::from_le_bytes([decoded[8], decoded[9]]), 3);
            }
            other => panic!("CM_TURN 必须 Forward，实得 {other:?}"),
        }
        {
            let s = shared.lock().unwrap();
            assert_eq!((s.last_direction, s.turn_tick), (-1, 1_000), "100<350 不改");
        }

        assert!(matches!(
            classify_frame(&turn_frame(3), true, &mut session, &rules, 400, 7, 1_350),
            Classified::Forward(_)
        ));
        {
            let s = shared.lock().unwrap();
            assert_eq!((s.last_direction, s.turn_tick), (3, 1_350), "恰 350 通过");
        }

        // 同向不刷新；异向在 1_351（elapsed=1<350）不改；1_700 才通过。
        assert!(matches!(
            classify_frame(&turn_frame(3), true, &mut session, &rules, 400, 7, 1_351),
            Classified::Forward(_)
        ));
        assert!(matches!(
            classify_frame(&turn_frame(4), true, &mut session, &rules, 400, 7, 1_699),
            Classified::Forward(_)
        ));
        {
            let s = shared.lock().unwrap();
            assert_eq!((s.last_direction, s.turn_tick), (3, 1_350));
        }
        assert!(matches!(
            classify_frame(&turn_frame(4), true, &mut session, &rules, 400, 7, 1_700),
            Classified::Forward(_)
        ));
        let s = shared.lock().unwrap();
        assert_eq!((s.last_direction, s.turn_tick), (4, 1_700));
    }

    /// 登录通过后 `speed_limit` 保持 false（oracle GameGate `PunishList` 无新增键写入点 ⇒ 恒为空）；
    /// 登录延时包仍入队 1 条（原有行为）。
    #[tokio::test]
    async fn login_keeps_speed_limit_false_and_enqueues_login_delay() {
        let ctx = prelogin_ctx();
        let shared = Arc::new(StdMutex::new(rules::SpeedState::new(1_000)));
        let frame = login_frame_for_test("**loadbot1/lb1a/1/120020522/1200205220/AABB");
        let step = handle_login(&frame, &ctx, 7, 0x1234, &shared, 1_000)
            .await
            .unwrap();
        assert_eq!(step, Step::LoggedIn);
        let s = shared.lock().unwrap();
        assert!(
            !s.speed_limit,
            "oracle PunishList 恒空 ⇒ SpeedLimit 恒 false"
        );
        assert_eq!(s.delays.count(), 1, "登录包仍入延时队列（原有 F1 行为）");
    }
}

#[cfg(test)]
mod bind_addr_teeth {
    use super::*;

    /// A2（卡 `openmir2-login-srv-bind-addr`）：parity 钉死牙——端点监听**跟随 conf
    /// `GateAddressN` 字面绑定**（与 C# GameGate 同语义；生产实况 conf=127.0.0.1 ⇒
    /// 监听 127.0.0.1:7200）。防误改 0.0.0.0（暴露 loopback-only 服务）或改绑他址。
    #[tokio::test]
    async fn a2_bind_follows_conf_addr_csharp_parity() {
        let ep = config::Endpoint {
            srv_addr: "127.0.0.1".into(),
            srv_port: 1,
            gate_addr: "127.0.0.1".into(),
            gate_port: 0,
        };
        let l = bind_endpoint_listener(&ep).await.expect("bind 必须成功");
        assert_eq!(
            l.local_addr().unwrap().ip().to_string(),
            ep.gate_addr,
            "端点监听必须按 conf GateAddress 字面绑定（C# parity）"
        );
    }
}

#[cfg(test)]
mod socket_platform_tests {
    use super::*;

    /// **卡 `openmir2-gate-socket-platform-p3-20261221`**：`IntPtr.ToInt32()` 范围语义。
    /// 超出 `i32::MAX` 的 handle（0x8000_0000..）必须 `None`（oracle OverflowException），
    /// 不得回绕负数或静默给 0；`0..=i32::MAX` 原样保留（Windows 真实小句柄 1260 等）。
    #[test]
    fn socket_handle_to_i32_matches_intptr_toint32_range() {
        assert_eq!(socket_handle_to_i32(0), Some(0));
        assert_eq!(socket_handle_to_i32(1260), Some(1260));
        assert_eq!(
            socket_handle_to_i32(u64::from(i32::MAX as u32)),
            Some(i32::MAX)
        );
        assert_eq!(socket_handle_to_i32(0x8000_0000), None);
        assert_eq!(socket_handle_to_i32(0xFFFF_FFFF), None);
        assert_eq!(socket_handle_to_i32(u64::MAX), None);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_raw_socket_i32_matches_as_raw_socket() {
        use std::os::windows::io::AsRawSocket;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let _client = tokio::net::TcpStream::connect(addr).await.expect("connect");
        let (server, _) = listener.accept().await.expect("accept");
        let raw = server.as_raw_socket();
        assert_eq!(
            raw_socket_i32(&server),
            socket_handle_to_i32(raw),
            "Windows 取 raw socket（超 i32::MAX 为 None）"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unix_raw_socket_i32_uses_as_raw_fd() {
        use std::os::unix::io::AsRawFd;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let _client = tokio::net::TcpStream::connect(addr).await.expect("connect");
        let (server, _) = listener.accept().await.expect("accept");
        assert_eq!(
            raw_socket_i32(&server),
            Some(server.as_raw_fd()),
            "Unix 必须用 as_raw_fd()（oracle POSIX fd），不得恒 0"
        );
    }
}
