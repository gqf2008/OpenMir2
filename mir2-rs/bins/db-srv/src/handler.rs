//! 命令处理：C# `UserService` 的**消息线程**（单消费者队列）+ `DeCodeUserMsg` 的四个命令。
//!
//! 对齐要点：
//! - 透传数据按**客户端会话**累积（`userInfo.sText`），一次 `Data` **最多**抠出一帧
//!   （C# `ProcessMessage` 用 `if` 而非 `while`）；抠帧前先累加，再把缓冲替换成 `!` 之后的剩余；
//! - 抠出的内容**丢掉首字符**（客户端帧的 `1`），前 16 个字符是编码头、其余是编码体；
//! - 四个命令的**限频与前置条件**逐条照搬：`QUERYCHR` 200ms、`NEWCHR`/`DELCHR` 1000ms、
//!   `SELCHR` 必须先查过角色，且 `NEWCHR`/`DELCHR`/`SELCHR` 都要过 LoginSrv 会话校验，
//!   不过就回 `SM_OUTOFCONNECTION`；
//! - 回包体是 `#` + 编码头 + **已编码的体** + `!`（`user::encode_user_frame`）。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use anyhow::{bail, Result};
use mir2_protocol::edcode;
use mir2_protocol::frame::CommandMessage;
use mir2_protocol::messages::{
    CM_DELCHR, CM_NEWCHR, CM_QUERYCHR, CM_SELCHR, SM_DELCHR_FAIL, SM_DELCHR_SUCCESS,
    SM_NEWCHR_FAIL, SM_NEWCHR_SUCCESS, SM_OUTOFCONNECTION, SM_QUERYCHR, SM_QUERYCHR_FAIL,
    SM_STARTFAIL, SM_STARTPLAY,
};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::db::Db;
use crate::gbk::{arrest, char_count, decode, encode, str_to_int, trim_name};
use crate::log;
use crate::server::{GateUser, Queued, Server};
use crate::user::{self, ClientPacket};

/// 进程启动以来的毫秒数（C# `HUtil32.GetTickCount()` 的等价物，只用于间隔判定）。
#[must_use]
pub fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    let start = START.get_or_init(Instant::now);
    #[allow(clippy::cast_possible_truncation)]
    let ms = start.elapsed().as_millis() as u64;
    ms
}

/// `pick` 的 xorshift 状态。
static PICK_SEED: AtomicU64 = AtomicU64::new(0);

/// 单消费者队列：C# `Channel<UserGateMessage>` + `StartMessageThread`。
///
/// **仍是单消费者、逐条 await**：这是 5100 面全序的唯一来源（oracle 同）。
/// 不得改成「每消息 `tokio::spawn`」——那会破坏同网关连接的回包顺序。
pub async fn queue_loop(server: Arc<Server>, mut rx: UnboundedReceiver<Queued>, db: Arc<Db>) {
    while let Some(mut q) = rx.recv().await {
        q.queue_depth = rx.len();
        crate::ingprobe::begin_item();
        let outcome = process_data(&server, &db, q).await;
        crate::ingprobe::end_item();
        if let Err(e) = outcome {
            // C# 在消息线程里 catch 并 `LogService.Error(e)`：该条命令**不回包**、不影响后续
            log::error(&format!("处理角色网关数据失败: {e:#}"));
        }
    }
}

/// 处理一条 `Data`（C# `ProcessMessage` + `DeCodeUserMsg`）。
async fn process_data(server: &Arc<Server>, db: &Db, q: Queued) -> Result<()> {
    // 取会话：C# 按 `SessionId == packet.SocketId` 在网关的用户表里找
    let (mut u, tx, remote_ip) = {
        let t_lock = std::time::Instant::now();
        let gates = server.gates.lock().await;
        crate::ingprobe::note_gates_lock(
            u64::try_from(t_lock.elapsed().as_millis()).unwrap_or(u64::MAX),
        );
        let Some(Some(g)) = gates.get(q.slot) else {
            crate::ingprobe::on_drop(crate::ingprobe::Drop::NoGate);
            return Ok(());
        };
        let Some(u) = g.users.iter().find(|u| u.socket_id == q.msg.socket_id) else {
            crate::ingprobe::on_drop_no_user(&q.msg.data);
            return Ok(());
        };
        (u.clone(), g.tx.clone(), g.remote_ip.clone())
    };

    // C# `HUtil32.GetString(packet.Data, 0, packet.DataLen)`：DataLen 是独立字段
    let Some(n) = user::data_len(q.msg.data_len, q.msg.data.len()) else {
        log::debug("Data 报文 DataLen 越界（C# 会抛异常 ⇒ 丢弃该条）");
        crate::ingprobe::on_drop(crate::ingprobe::Drop::DataLen);
        return Ok(());
    };
    let text = q.msg.data[..n].to_vec();
    u.text.extend_from_slice(&text);
    // C# `if (sText.IndexOf("!") < 1) continue;`（-1 与 0 都跳过帧抠取，但缓冲已累加）
    let bang_ok = text.iter().position(|b| *b == b'!').is_some_and(|p| p >= 1);
    if bang_ok {
        if !u.text.contains(&b'!') {
            return Ok(()); // C# 此处是 `return`（整条消息结束）
        }
        let (frame, rest) = arrest(&u.text, b'#', b'!');
        u.text = rest;
        if frame.is_empty() {
            u.text.clear();
        } else if frame.len() > user::DEF_BLOCK_SIZE {
            let payload = &frame[1..];
            let packet = match user::decode_client_packet(payload) {
                Ok(p) => p,
                Err(len) => {
                    crate::ingprobe::on_drop(crate::ingprobe::Drop::Decode);
                    return Err(anyhow::anyhow!("客户端消息头长度不足（{len}）"));
                }
            };
            crate::ingprobe::mark_ident(packet.head.ident);
            crate::ingprobe::on_frame(q.slot);
            if packet.head.ident == CM_SELCHR {
                let queue_ms = q.enqueued_at.map_or(0, |t| t.elapsed().as_millis());
                crate::ingprobe::on_dispatch(q.slot, queue_ms, q.queue_depth, packet.head.ident);
            }
            dispatch(server, db, q.slot, &tx, &remote_ip, &mut u, &packet).await?;
        }
    }
    // 回写会话状态（会话已被摘掉就丢弃）
    let mut gates = server.gates.lock().await;
    if let Some(Some(g)) = gates.get_mut(q.slot) {
        if let Some(slot_user) = g.users.iter_mut().find(|x| x.socket_id == u.socket_id) {
            *slot_user = u;
        }
    }
    Ok(())
}

/// 包一次 DB 调用并累加 `db_ms`（探针关闭态零开销直通）。
/// 取连接的计时（只计入 `acq_ms`，不进 `db_ms`；探针关=直接 await）。
async fn timed_acq<T>(
    probe: &mut Option<&mut crate::dbprobe::Acc>,
    fut: impl std::future::Future<Output = T>,
) -> T {
    match probe {
        Some(p) => {
            let t = crate::dbprobe::start();
            let v = fut.await;
            p.acq_ms = p.acq_ms.saturating_add(crate::dbprobe::ms_since(t));
            v
        }
        None => fut.await,
    }
}

async fn timed_db<T>(
    probe: &mut Option<&mut crate::dbprobe::Acc>,
    fut: impl std::future::Future<Output = T>,
) -> T {
    if probe.is_none() {
        return fut.await;
    }
    let t = std::time::Instant::now();
    let v = fut.await;
    let ms = crate::dbprobe::ms_since(t);
    if let Some(p) = probe.as_mut() {
        p.db_ms = p.db_ms.saturating_add(ms);
    }
    v
}

/// `CM_SELCHR` 一支：会话校验 → `select_chr` →（探针开启时）打一行 `[DBSEL]`。
async fn handle_selchr(
    server: &Arc<Server>,
    db: &Db,
    remote_ip: &str,
    tx: &tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    u: &mut GateUser,
    body: &[u8],
) -> Result<()> {
    if !u.chr_queryed {
        log::warn(&format!(
            "Double send SELCHR {}/{}",
            String::from_utf8_lossy(&u.account),
            String::from_utf8_lossy(&u.user_ip)
        ));
        return Ok(());
    }
    // `[DBSEL]` 探针（`MIR2_DBSEL_PROBE=1`；关闭态只多读一次 OnceLock）
    let probe_on = crate::dbprobe::enabled();
    let probe_t0 = probe_on.then(crate::dbprobe::start);
    let lock_t = probe_on.then(crate::dbprobe::start);
    let session_ok = !u.account.is_empty()
        && server
            .login
            .lock()
            .await
            .check_session(&u.account, u.session_no);
    let lock_ms = lock_t.map_or(0, crate::dbprobe::ms_since);
    if !session_ok {
        out_of_connect(tx, u);
        return Ok(());
    }
    let mut acc = crate::dbprobe::Acc {
        lock_ms,
        ..crate::dbprobe::Acc::default()
    };
    if probe_on {
        acc.wait_ms = probe_t0
            .map_or(0, crate::dbprobe::ms_since)
            .saturating_sub(lock_ms);
        acc.pool_ms = db.probe_pool_ms().await;
    }
    let ok = select_chr(
        server,
        db,
        remote_ip,
        tx,
        u,
        body,
        if probe_on { Some(&mut acc) } else { None },
    )
    .await?;
    if ok {
        u.chr_selected = true;
    }
    if let Some(t0) = probe_t0 {
        acc.total_ms = crate::dbprobe::ms_since(t0);
        let (_, name) = user::account_and_name(body);
        crate::dbprobe::note(&acc, &decode(&name), ok);
    }
    Ok(())
}

/// `DeCodeUserMsg` 的四个命令（其余消息号 C# 侧也是 default 静默忽略）。
pub(crate) async fn dispatch(
    server: &Arc<Server>,
    db: &Db,
    slot: usize,
    tx: &tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    remote_ip: &str,
    u: &mut GateUser,
    packet: &ClientPacket,
) -> Result<()> {
    let now = now_ms();
    match packet.head.ident {
        x if x == CM_QUERYCHR => {
            if !u.chr_queryed || now.saturating_sub(u.chr_tick) > 200 {
                u.chr_tick = now;
                // C# `UserService.cs:356-371`：`QueryChr` 成功才置 `boChrQueryed`，
                // 否则后续 `CM_SELCHR` 恒被 `if (userInfo.boChrQueryed)` 拒掉（本卡修的缺陷）。
                if query_chr(server, db, slot, tx, u, &packet.body).await? {
                    u.chr_queryed = true;
                }
            } else {
                log::warn(&format!(
                    "[Hacker Attack] QueryChr:{}",
                    String::from_utf8_lossy(&u.user_ip)
                ));
            }
        }
        x if x == CM_NEWCHR => {
            if now.saturating_sub(u.chr_tick) > 1000 {
                u.chr_tick = now;
                if !u.account.is_empty()
                    && server
                        .login
                        .lock()
                        .await
                        .check_session(&u.account, u.session_no)
                {
                    if new_chr(server, db, tx, u, &packet.body).await? {
                        u.chr_queryed = false;
                    }
                } else {
                    out_of_connect(tx, u);
                }
            } else {
                log::warn(&format!(
                    "[Hacker Attack] NEWCHR {}/{}",
                    String::from_utf8_lossy(&u.account),
                    String::from_utf8_lossy(&u.user_ip)
                ));
            }
        }
        x if x == CM_DELCHR => {
            if now.saturating_sub(u.chr_tick) > 1000 {
                u.chr_tick = now;
                if !u.account.is_empty()
                    && server
                        .login
                        .lock()
                        .await
                        .check_session(&u.account, u.session_no)
                {
                    delete_chr(server, db, tx, u, &packet.body).await?;
                    u.chr_queryed = false;
                } else {
                    out_of_connect(tx, u);
                }
            } else {
                log::warn(&format!(
                    "[Hacker Attack] DELCHR {}/{}",
                    String::from_utf8_lossy(&u.account),
                    String::from_utf8_lossy(&u.user_ip)
                ));
            }
        }
        x if x == CM_SELCHR => {
            handle_selchr(server, db, remote_ip, tx, u, &packet.body).await?;
        }
        _ => {}
    }
    Ok(())
}

/// 发一条下行帧（C# `SendUserSocket`：`Data = "#" + 编码头 + 已编码体 + "!"`）。
fn send_user(
    tx: &tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    socket_id: &str,
    head: &CommandMessage,
    encoded_body: &[u8],
) {
    let frame = user::encode_user_frame(head, encoded_body);
    let msg = mir2_protocol::internal::ServerDataMessage::new(
        mir2_protocol::internal::ServerDataType::Data,
        socket_id,
        frame,
    );
    let _ = tx.send(msg.to_wire());
}

/// C# `OutOfConnect`：回 `SM_OUTOFCONNECTION`（无体）。
fn out_of_connect(tx: &tokio::sync::mpsc::UnboundedSender<Vec<u8>>, u: &GateUser) {
    let head = CommandMessage::make(i32::from(SM_OUTOFCONNECTION), 0, 0, 0, 0);
    send_user(tx, &u.socket_id, &head, &[]);
}

/// C# `CloseUser(userInfo.SessionId, …)`：摘掉会话（并可能通知 LoginSrv 软下线）。
pub async fn close_user_by_socket(server: &Arc<Server>, slot: usize, socket_id: &str) {
    let mut gates = server.gates.lock().await;
    let Some(Some(g)) = gates.get_mut(slot) else {
        return;
    };
    let Some(idx) = g.users.iter().position(|u| u.socket_id == socket_id) else {
        return;
    };
    let u = g.users[idx].clone();
    log::debug(&format!(
        "会话关闭 socket_id={} 存活={}ms",
        u.socket_id,
        now_ms().saturating_sub(u.tick34)
    ));
    let mut login = server.login.lock().await;
    if !login.get_play(u.session_no) {
        login.send_soft_out(&u.account, u.session_no);
        login.close_session(&u.account, u.session_no);
    }
    g.users.remove(idx);
}

/// 名字的 GBK 字节 → 尽量可读的文本（日志用；非 ASCII 名字按替换字符显示）。
fn show(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// C# `QueryChr`：查角色列表（会话校验 → 逐角色读库 → `SM_QUERYCHR[_FAIL]`）。
// 探针接入 + 逐行错误日志使函数略超 100 行；拆分属独立重构，先显式 allow。
#[allow(clippy::too_many_lines)]
async fn query_chr(
    server: &Arc<Server>,
    db: &Db,
    slot: usize,
    tx: &tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    u: &mut GateUser,
    body: &[u8],
) -> Result<bool> {
    let (account, session) = user::query_chr_request(body);
    let mut nchr = 0i32;
    let mut items: Vec<(Vec<u8>, u8, u8, u16, u8, bool)> = Vec::new();
    let found = {
        let mut login = server.login.lock().await;
        let ok = login.check_session(&account, session);
        if ok {
            login.set_no_play(session);
        }
        ok
    };
    if found {
        u.account.clone_from(&account);
        u.session_no = session;
        // 先做内存索引查询（0 SQL），再取连接——峰值期不白占池槽。
        let quicks = db.find_by_account(&account).await;
        // **card/selectchr-roundtrip**：整条查询复用一条连接（不开事务）。
        // **card/openmir2-dbsrv-acquire-closed-pool-empty-list**：取连接失败（池已关/MySQL 停）按
        // C# `Open` 失败口径处理——每个 `GetBy` 返 default、`result` 保持 false ⇒ 逐行跳过、
        // 照常回 `SM_QUERYCHR` 空列表（UserService.cs QueryChr；错误只记 stderr，不上抛）。
        let mut conn = match db.acquire().await {
            Ok(c) => Some(c),
            Err(e) => {
                log::error(&format!(
                    "[QueryChr] 取连接失败（C# Open 失败同口径：逐行跳过、照常回空列表）: {e:#}"
                ));
                None
            }
        };
        // oracle `QueryChr` 的 `bool result` 是**粘性**的（`GetRecord` 只在 `dr.Read()` 时置真、
        // 从不重置）：全部 `GetBy` 因 `Open` 失败返回 `default` 时它保持 false ⇒ 逐行跳过、
        // 照常回空列表；一旦某行成功过，后续失败/无行会让 `humRecord=null` ⇒
        // `!humRecord.Deleted` NRE 冒到消息线程 catch ⇒ **不回包**（与 Rust Err 上抛同形）。
        let mut result = false;
        for (i, q) in quicks.into_iter().enumerate() {
            log::info(&format!(
                "[QueryChr] 候选 account={} i={i} name=[{}] quickIndex={}",
                show(&account),
                q.name_text,
                q.index
            ));
            let rec = match conn.as_mut() {
                Some(c) => match db.record_get_by_on(c, q.index).await {
                    Ok(rec) => {
                        // C# `GetBy`：`nIndex <= 0` 显式 `success=false`；`dr.Read()` 才置真。
                        if q.index <= 0 {
                            result = false;
                        } else if rec.is_some() {
                            result = true;
                        }
                        rec
                    }
                    Err(e) => {
                        // C# `GetRecord`：`Open` 失败返回 `default`、**不改 success**（LB-02 更正节）。
                        log::error(&format!(
                            "[QueryChr]   GetBy 失败（C# Open 失败同口径，result={result}）: {e:#}"
                        ));
                        None
                    }
                },
                // 连接都取不到 ⇒ 等同 C# `Open` 失败：`GetBy` 返 `default`、**不改 result**。
                None => None,
            };
            // 日志口径照抄 C# 的 `$"...result={result}"`（.NET 布尔渲染 True/False），
            // 便于把两侧日志按行 diff 当证据用。
            log::info(&format!(
                "[QueryChr]   GetBy -> result={}",
                if result { "True" } else { "False" }
            ));
            let Some(rec) = rec else {
                if result {
                    // C# `if (result && !humRecord.Deleted)` 对 null 行 NRE ⇒ 消息线程 catch ⇒ 不回包。
                    bail!(
                        "角色[{}]GetBy 无行/失败而 result 已为真（C# 同场景 NRE，不回包）",
                        q.index
                    );
                }
                continue;
            };
            if rec.deleted {
                continue;
            }
            let data_index = db.data_index(&q.name_text).await;
            log::info(&format!(
                "[QueryChr]   dataIndex={} nChrCount={nchr}",
                data_index.map_or(-1, |v| i32::try_from(v).unwrap_or(i32::MAX))
            ));
            let Some(index) = data_index else { continue };
            if nchr >= 2 {
                continue;
            }
            let Some(c) = conn.as_mut() else {
                // 连接不可用时 `result` 恒 false、上一步已 `continue`；这里仅是类型层兜底。
                continue;
            };
            let ch = match db.get_query_char_on(c, index).await {
                Ok(Some(ch)) => ch,
                // C# 三态 `QueryChrLookup.Missing`（`src/DBSrv/Services/Impl/UserService.cs:555`；Warn 跳过见 `UserService.cs:526`）的
                // `else` 支）：记 Warn、跳过该角色，循环结束照常回 `SM_QUERYCHR`（不整条命令失败）。
                // （基线 bool 版对无行返回 false；卡 `openmir2-dbsrv-getqrychar-tristate` 后语义为 Missing。）
                // 卡 `openmir2-dbsrv-querychr-missing-bail`：旧实现 bail! ⇒ 零回包，与 C# 不一致。
                Ok(None) => {
                    log::warn(&format!(
                        "[QueryChr]   候选无角色行 account={} id={index} name={} ⇒ 按无角色处理",
                        show(&account),
                        q.name_text
                    ));
                    continue;
                }
                Err(e) => {
                    // C# 三态 `QueryChrLookup.Error`（`src/DBSrv/Services/Impl/UserService.cs:515-520`）：
                    // 存储层异常在 `src/Storeages/DBSvr.Storage.MySQL/PlayDataStorage.Query.cs:619-623`
                    // 折成 Error（服务层兜底 catch `UserService.cs:498-504` 同样置 Error）；
                    // Error 分支记 Error 日志（`:519`）、剔除该候选；协议仍照常回 `SM_QUERYCHR`
                    // （不整条命令失败）。旧「catch ⇒ false」语义随三态作废。
                    // 卡 `openmir2-rust-dbsrv-failopen-tighten`。
                    log::error(&format!(
                        "[QueryChr]   GetQryChar 失败（C# 三态 Error ⇒ 剔除该候选、仍回 SM_QUERYCHR）: {e:#}"
                    ));
                    continue;
                }
            };
            log::info("[QueryChr]   GetQryChar -> True");
            items.push((
                encode(&q.name_text),
                ch.job,
                ch.hair,
                ch.level,
                ch.sex,
                rec.selected == 1,
            ));
            nchr += 1;
        }
        let head = CommandMessage::make(i32::from(SM_QUERYCHR), nchr, 0, 1, 0);
        let encoded = edcode::encode(&user::query_chr_body(&items));
        send_user(tx, &u.socket_id, &head, &encoded);
        log::debug(&format!("[QueryChr]:{} nChrCount={nchr}", show(&account)));
        Ok(true)
    } else {
        let head = CommandMessage::make(i32::from(SM_QUERYCHR_FAIL), nchr, 0, 1, 0);
        send_user(tx, &u.socket_id, &head, &[]);
        log::debug(&format!("[QueryChr]:{} 会话校验失败", show(&account)));
        close_user_by_socket(server, slot, &u.socket_id).await;
        Ok(false)
    }
}

/// oracle `NewChrData`（`UserService.cs:259-280`）的可观测出口。
///
/// **G4 / 硬约束③（照抄 oracle）**：`_playDataStorage.Add(chrRecord)` 的返回值被**忽略**
/// （`:278-279`）——`PlayDataStorage.Add` 内部 catch 吞掉 SQL 异常返回 false，但
/// `NewChrData` 仍 `return true` ⇒ `nCode = 1` + `SM_NEWCHR_SUCCESS`（索引留成孤儿）。
/// 唯一走到 Delete 支的是 `Index(sChrName) != -1`（`:261-264`）：`NewChrData` 返回 false
/// ⇒ `_playRecordStorage.Delete(sChrName)`，其 `_quickIdList.DelRecord` 抛
/// `KeyNotFoundException` 冒泡 ⇒ **不回包**。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NewChrDataOutcome {
    /// `Add` 成功**或抛错**（oracle 两条都 `return true`）。
    Success,
    /// `Index != -1` ⇒ `NewChrData` 返回 false ⇒ Delete 异常路径。
    IndexExists,
}

fn new_chr_data_outcome(add: &Result<Option<i64>>) -> NewChrDataOutcome {
    match add {
        Ok(Some(_)) | Err(_) => NewChrDataOutcome::Success,
        Ok(None) => NewChrDataOutcome::IndexExists,
    }
}

/// C# `NewChr`：建角（前置校验 → 插索引 → 插存档 → `SM_NEWCHR_SUCCESS[_FAIL(code)]`）。
async fn new_chr(
    server: &Arc<Server>,
    db: &Db,
    tx: &tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    u: &mut GateUser,
    body: &[u8],
) -> Result<bool> {
    let req = user::new_chr_request(body);
    let account = show(&req.account);
    let mut ncode: i32 = -1;
    if !trim_name(&req.rest).is_empty() {
        ncode = 0;
    }
    let name = trim_name(&req.name);
    // E-7：DB 列值是解码后的 String（`ChrName` 是 utf8 列），键也用 String 折叠；
    // 线上字节 `name` 只用于 `IsEnglishStr`/拒绝名单等字节面。
    let name_text = decode(&name);
    if char_count(&name) < 3 {
        ncode = 0;
    }
    if server.cfg.english_names && !user::is_english_str(&name) {
        ncode = 0;
    }
    if !server.share.check_deny_chr_name(&name_text) {
        ncode = 2;
    }
    if ncode == -1 {
        if db.data_index(&name_text).await.is_some() {
            ncode = 2;
        } else {
            let count = match db.chr_count_of_account(&req.account).await {
                Ok(n) => n,
                Err(e) => {
                    // C# `ChrCountOfAccount`：`GetBy` 的 `Open` 失败只让该条不计入 ⇒ 计数 0。
                    log::error(&format!(
                        "创建角色[{}]：统计账号角色数失败（C# Open 失败同口径按 0）: {e:#}",
                        show(&name)
                    ));
                    0
                }
            };
            if count >= 2 {
                ncode = 3;
            } else {
                // C# `Add` 绑的 `@SelectID` 是 `PlayerRecordData.Selected`（此处恒 0），
                // `Header.SelectID`（= 网关 ID）只用于内存索引 —— 如实照搬。
                let added = match db.record_add(&name_text, &account, u.sel_gate_id).await {
                    Ok(v) => v,
                    Err(e) => {
                        // C# `PlayRecordStorage.Add` → `UpdateRecord` 内部 catch ⇒ false ⇒ `nCode=2`。
                        log::error(&format!(
                            "创建角色[{}]：插入 characters_indexes 失败（C# 吞异常后 nCode=2）: {e:#}",
                            show(&name)
                        ));
                        None
                    }
                };
                if added.is_none() {
                    ncode = 2;
                } else {
                    let sex = byte_cast(str_to_int(&req.sex, 0));
                    let job = byte_cast(str_to_int(&req.job, 0));
                    let hair = byte_cast(str_to_int(&req.hair, 0));
                    // **G4（照抄 oracle；硬约束③）**：`NewChrData`（`UserService.cs:259-280`）
                    // ① 先 `if (_playDataStorage.Index(sChrName) != -1) return false;`
                    // ② 否则 `_playDataStorage.Add(chrRecord); return true;` —— **忽略 Add 返回值**。
                    let add = db.data_add(&name_text, &account, sex, job, hair).await;
                    if let Err(e) = &add {
                        log::error(&format!(
                            "创建角色[{}]数据失败（C# 同场景吞异常并回成功）: {e:#}",
                            show(&name)
                        ));
                    }
                    match new_chr_data_outcome(&add) {
                        NewChrDataOutcome::Success => ncode = 1,
                        NewChrDataOutcome::IndexExists => {
                            // ①：`NewChrData` 返回 false ⇒ `_playRecordStorage.Delete(sChrName)`
                            // （`:645`）先写 `IsDeleted=2`；随后 `Delete` 里的
                            // `_quickIdList.DelRecord` 用角色名查 account 键表抛
                            // `KeyNotFoundException`，异常从 `NewChr`（调用点无 catch）冒泡
                            // ⇒ **不回包**。Rust 的 `record_soft_delete` 不抛，故显式 `bail!`
                            // 让上层只记日志（`process_server_msg` 的 Err 支），保持同一可观测语义。
                            db.record_soft_delete(&name_text).await?;
                            bail!(
                                "创建角色[{}]：NewChrData 返回 false（Index != -1）⇒ 照 oracle Delete 异常路径，不回包",
                                show(&name)
                            );
                        }
                    }
                }
            }
        }
    }
    let head = if ncode == 1 {
        CommandMessage::make(i32::from(SM_NEWCHR_SUCCESS), 0, 0, 0, 0)
    } else {
        CommandMessage::make(i32::from(SM_NEWCHR_FAIL), ncode, 0, 0, 0)
    };
    send_user(tx, &u.socket_id, &head, &[]);
    log::info(&format!(
        "创建角色:{} 结果:{}",
        show(&name),
        if ncode == 1 { "成功" } else { "失败" }
    ));
    Ok(ncode == 1)
}

/// C# `DeleteChr`：删角（软删 `IsDeleted=1`）。
async fn delete_chr(
    server: &Arc<Server>,
    db: &Db,
    tx: &tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    u: &mut GateUser,
    body: &[u8],
) -> Result<()> {
    let name = edcode::decode(body);
    let name_text = decode(&name);
    let mut bocheck = false;
    if let Some(nindex) = db.record_index(&name_text).await {
        let rec = match db.record_get_by(nindex).await {
            Ok(rec) => rec,
            Err(e) => {
                // C# `_playRecordStorage.Get` 的 `Open` 失败返回 `default`、`boCheck` 保持 false
                // ⇒ 回 `SM_DELCHR_FAIL(524)`（不是零回包，LB-03）。
                log::error(&format!(
                    "删除角色[{}]：读 characters_indexes 失败（C# Open 失败 ⇒ boCheck=false）: {e:#}",
                    show(&name)
                ));
                None
            }
        };
        if let Some(rec) = rec {
            bocheck = true; // C# `Get(nIndex, ref boCheck)` 读到行即置 true
            if rec.account_text.as_bytes() == u.account.as_slice() {
                match del_chr_sname_to_level(db, &name_text).await? {
                    QryCharLevel::DbError => {
                        // 卡 `openmir2-dbsrv-rs-getqrychar-err-failopen`：与 C# 三态 Error 对齐——
                        // boCheck 归 false（拒绝删除、不落 Deleted/Update），回 `SM_DELCHR_FAIL`。
                        bocheck = false;
                    }
                    QryCharLevel::Level(level) => {
                        if i32::from(level) < server.cfg.delete_min_level {
                            let mut row = rec;
                            row.deleted = true;
                            bocheck = match db.record_update(&row).await {
                                Ok(v) => v,
                                Err(e) => {
                                    // C# `PlayRecordStorage.Update` → `UpdateRecord` 内部 catch ⇒ false。
                                    log::error(&format!(
                                        "删除角色[{}]：更新 characters_indexes 失败（C# catch ⇒ boCheck=false）: {e:#}",
                                        show(&name)
                                    ));
                                    false
                                }
                            };
                        }
                    }
                }
            }
        }
    }
    let head = if bocheck {
        CommandMessage::make(i32::from(SM_DELCHR_SUCCESS), 0, 0, 0, 0)
    } else {
        CommandMessage::make(i32::from(SM_DELCHR_FAIL), 0, 0, 0, 0)
    };
    send_user(tx, &u.socket_id, &head, &[]);
    log::info(&format!(
        "删除角色[{}] account={} 结果:{}",
        show(&name),
        show(&u.account),
        if bocheck { "成功" } else { "失败" }
    ));
    Ok(())
}

/// `del_chr_sname_to_level` 的三态结果（卡 `openmir2-dbsrv-rs-getqrychar-err-failopen`）。
///
/// `Level` = 正常读到等级（索引缺失或 characters 无行时按 0，保持 C# `Index(sName) < 0 ⇒ 0`
/// 与三态 `Missing ⇒ 0` 语义）；
/// `DbError` = **storage 读取失败**（对齐 C# 三态 `QueryChrLookup.Error`）——
/// 调用方必须拒绝该次删除，不得把「0 级」当成可删依据放行（fail-open）。
enum QryCharLevel {
    Level(u16),
    DbError,
}

/// C# `DelChrSnameToLevel`（三态对齐 `openmir2-dbsrv-getqrychar-tristate`）。
async fn del_chr_sname_to_level(db: &Db, name: &str) -> Result<QryCharLevel> {
    let Some(index) = db.data_index(name).await else {
        return Ok(QryCharLevel::Level(0));
    };
    match db.get_query_char(index).await {
        Ok(Some(q)) => Ok(QryCharLevel::Level(q.level)),
        // 卡 `openmir2-dbsrv-delchr-missing-selfheal`：**Missing（无行）≠ Error**。
        // C# 三态（`UserService.cs:558/601-607`）Missing ⇒ `(Missing, 0)` ⇒
        // `0 < DeleteMinLevel` ⇒ `Deleted=true` + `Update`：幽灵索引条目 0 级自愈软删；
        // 只有 Error 态才拒绝删除（`QryCharLevel::DbError` 分支）。旧注释「C# 同场景为 NRE，
        // 不回包」不成立（基线 C# 对无行返回 false ⇒ 0 级软删，从不 NRE），随本卡更正。
        Ok(None) => Ok(QryCharLevel::Level(0)),
        Err(e) => {
            // 卡 `openmir2-dbsrv-rs-getqrychar-err-failopen`：DB 异常 ≠「无角色」。
            // C# 三态（`openmir2-dbsrv-getqrychar-tristate`）的 Error 态拒绝删除
            // （`UserService.cs:601-607`：`boCheck=false` + Error 日志、不落 Deleted/Update）；
            // 这里不再回 `Ok(0)`（那会让 `0 < DELMaxLevel` 成立、删除路径放行）：交给调用方拒绝。
            log::error(&format!(
                "删除角色[{index}]：GetQryChar 失败（C# 三态 Error ⇒ 拒绝删除）: {e:#}"
            ));
            Ok(QryCharLevel::DbError)
        }
    }
}

/// C# `SelectChr`：写 `SelectID` 标记 → 取地图 → 回 `SM_STARTPLAY[_FAIL]`。
// 批量+逐条回退两条路 + 探针计数使函数超 100 行；拆分属独立重构，先显式 allow。
#[allow(clippy::too_many_lines)]
async fn select_chr(
    server: &Arc<Server>,
    db: &Db,
    remote_ip: &str,
    tx: &tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    u: &mut GateUser,
    body: &[u8],
    mut probe: Option<&mut crate::dbprobe::Acc>,
) -> Result<bool> {
    let (account, name) = user::account_and_name(body);
    let name_text = decode(&name);
    let mut data_ok = false;
    let mut cur_map = String::new();
    // **card/selectchr-roundtrip**：整条选角复用一条连接（一次 acquire，4 条 SQL 顺序执行；
    // **不开事务**，每条语句仍是自动提交）。未匹配账号的分支不取连接（与旧实现同形）。
    let acq0 = db.acquires();
    let sql0 = db.round_trips();
    if u.account.eq_ignore_ascii_case(&account) {
        // oracle `bool result` 同理粘性：全部 `GetBy` 失败（Open 失败）时跳过、继续走
        // `_playDataStorage.Query`；一旦成功过再遇 null 行 ⇒ NRE、不回包。
        let mut result = false;
        let quicks = timed_db(&mut probe, db.find_by_account(&account)).await;
        // **card/selectchr-roundtrip**：本账号的角色索引一次 `IN (...)` 取回（原实现逐条
        // `GetBy` = N+1）。批量失败 ⇒ **回退逐条**，逐行错误日志/粘性 `result` 语义与旧实现
        // 完全一致；批量成功时按 `quicks` 原序遍历，缺行仍按 None 处理。
        let ids: Vec<i64> = quicks.iter().map(|q| q.index).collect();
        // **acquire 推迟到第一条真正需要 SQL 的语句之前**：`find_by_account` 是内存索引、
        // 0 SQL，先取连接只会白白多占池槽一段（峰值期这正是稀缺资源）。
        // **card/openmir2-dbsrv-selectchr-db-down-startfail**：取连接失败（池已关/MySQL 停）按
        // C# `Open` 失败处理——每个 `GetBy` 返 default、`result` 保持 false；**未命中/未知名字**
        // 继续走 `data_ok=false` 分支回恰好一帧 `SM_STARTFAIL`（UserService.cs:768-775），
        // 不再静默。已知名字 + 库停仍保持 C# 的 NRE 口径（Query 支不回包，见下）。
        let mut conn = match timed_acq(&mut probe, db.acquire()).await {
            Ok(c) => Some(c),
            Err(e) => {
                log::error(&format!(
                    "选择角色[{}]：取连接失败（C# Open 失败同口径）: {e:#}",
                    show(&name)
                ));
                None
            }
        };
        let mut batch = match conn.as_mut() {
            Some(c) => match timed_db(&mut probe, db.records_get_by_on(c, &ids)).await {
                Ok(rows) => Some(rows),
                Err(e) => {
                    log::error(&format!(
                        "选择角色[{}]：批量 GetBy 失败，回退逐条（行为与旧实现一致）: {e:#}",
                        show(&name)
                    ));
                    None
                }
            },
            // 连接都取不到 ⇒ 批量与逐条 GetBy 都按 C# `Open` 失败口径（返 None、不改 result）。
            None => None,
        };
        for q in quicks {
            let rec = if let Some(rows) = batch.as_mut() {
                let rec = if q.index <= 0 {
                    None
                } else {
                    rows.remove(&q.index)
                };
                if q.index <= 0 {
                    result = false;
                } else if rec.is_some() {
                    result = true;
                }
                rec
            } else {
                match conn.as_mut() {
                    Some(c) => match timed_db(&mut probe, db.record_get_by_on(c, q.index)).await {
                        Ok(rec) => {
                            if q.index <= 0 {
                                result = false;
                            } else if rec.is_some() {
                                result = true;
                            }
                            rec
                        }
                        Err(e) => {
                            log::error(&format!(
                                "选择角色[{}]：GetBy 失败（C# Open 失败且 result={result}）: {e:#}",
                                show(&name)
                            ));
                            None
                        }
                    },
                    // 无连接 ⇒ 等同 C# `Open` 失败：`GetBy` 返 default、不改 result。
                    None => None,
                }
            };
            let Some(mut rec) = rec else {
                if result {
                    bail!("选择角色：GetBy 无行/失败而 result 已为真（C# 同场景 NRE，不回包）");
                }
                continue;
            };
            if rec.name_text == name_text {
                rec.selected = 1;
                // C# `UpdateBy` → `UpdateRecord` 内部 catch：写失败被吞、继续回 STARTPLAY
                // （LB-05 的真实差异格：索引 UPDATE 失败但 characters SELECT 正常）。
                // 行是刚读到的 ⇒ 连接必为 Some；`if let` 只是类型层兜底。
                if let Some(c) = conn.as_mut() {
                    if let Err(e) = timed_db(&mut probe, db.record_update_by_on(c, &rec)).await {
                        log::error(&format!(
                            "选择角色[{}]：写入 SelectID 失败（C# UpdateBy 吞异常、照常回 STARTPLAY）: {e:#}",
                            show(&name)
                        ));
                    }
                }
            } else if rec.selected == 1 {
                rec.selected = 0;
                if let Some(c) = conn.as_mut() {
                    if let Err(e) = timed_db(&mut probe, db.record_update_by_on(c, &rec)).await {
                        log::error(&format!(
                            "选择角色[{}]：清除 SelectID 失败（C# UpdateBy 吞异常）: {e:#}",
                            show(&name)
                        ));
                    }
                }
            }
        }
        let data_index = timed_db(&mut probe, db.data_index(&name_text)).await;
        if let Some(index) = data_index {
            // C# `PlayDataStorage.Query` 对 `Open` 失败/读异常都返回 null ⇒ `chrRecord.ChrName`
            // NRE ⇒ 不回包（与 Rust Err 上抛/None 走 bail 同形；这里不降级）。
            // **已知名字 + 库不可用**保持该 NRE 口径：绝不回 STARTFAIL（那是未命中分支）。
            let Some(c) = conn.as_mut() else {
                bail!("角色[{index}]：库不可用（C# Query null ⇒ NRE，不回包）");
            };
            match timed_db(&mut probe, db.query_name_and_map_on(c, index)).await? {
                None => bail!("角色[{index}]在 characters 表取不到行（C# 同场景为 NRE，不回包）"),
                Some((chr_name, map)) => {
                    if !chr_name.is_empty() {
                        cur_map = map;
                        data_ok = true;
                    }
                }
            }
        }
    }
    if let Some(p) = probe.as_mut() {
        p.acq_n = db.acquires().saturating_sub(acq0);
        p.sql_n = db.round_trips().saturating_sub(sql0);
    }
    if data_ok {
        // 地图编号：C# `DBShare.GetMapIndex(sCurMap)`（本部署 `[Setup] MapFile` 缺省为空 ⇒ 恒 0）
        let map_index = server.share.get_map_index(&cur_map);
        let (route_ip, port) = server
            .share
            .gate_route(remote_ip.as_bytes(), pick(usize::MAX));
        let route_ip = if server.cfg.dynamic_ip_mode {
            u.gate_ip.clone()
        } else {
            route_ip
        };
        let mut route = route_ip;
        route.push(b'/');
        route.extend_from_slice((port + map_index).to_string().as_bytes());
        let head = CommandMessage::make(i32::from(SM_STARTPLAY), 0, 0, 0, 0);
        let encoded = edcode::encode(&route);
        send_user(tx, &u.socket_id, &head, &encoded);
        server.login.lock().await.set_play(u.session_no);
        log::debug(&format!(
            "玩家获取游戏网关信息 RunGame:{} Port:{}",
            show(&route),
            port + map_index
        ));
        Ok(true)
    } else {
        let head = CommandMessage::make(i32::from(SM_STARTFAIL), 0, 0, 0, 0);
        send_user(tx, &u.socket_id, &head, &[]);
        Ok(false)
    }
}

/// C# `(byte)int` 强转：**按 8 位截断**（既有行为，不是校验）。
fn byte_cast(v: i32) -> u8 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let b = v as u8;
    b
}

/// C# `RandomNumber.Random(n)`：`n <= 1` 恒 0；`n >= 2` 取 `[0, n)`。
///
/// `.NET Random` 的无参序列不可复刻（whitelist D-3 同族），且"选哪台游戏网关"本身就是随机的；
/// 这里用进程内 xorshift，`GateCount == 1`（现网）时与 C# 完全一致地恒取 0。
fn pick(count: usize) -> usize {
    if count <= 1 {
        return 0;
    }
    let mut s = PICK_SEED.load(Ordering::Relaxed);
    if s == 0 {
        s = now_ms() | 1;
    }
    s ^= s << 13;
    s ^= s >> 7;
    s ^= s << 17;
    PICK_SEED.store(s, Ordering::Relaxed);
    #[allow(clippy::cast_possible_truncation)]
    let v = s as usize;
    v % count
}

#[cfg(test)]
mod new_chr_g4_tests {
    use super::{new_chr_data_outcome, NewChrDataOutcome};
    use anyhow::anyhow;

    /// **G4（照抄 oracle `NewChrData`，硬约束③）**：
    /// - `Add` 抛错 ⇒ oracle 内部 catch 吞掉、`NewChrData` 忽略返回值仍返回 true
    ///   ⇒ `nCode = 1`（成功应答 + `characters_indexes` 孤儿）。
    /// - `Ok(None)`（`Index(sChrName) != -1`）⇒ `NewChrData` 返回 false ⇒ Delete 异常路径
    ///   （不软删前的写入 + 不回包）。
    ///
    /// 红检：把 `Err(_)` 归到 `IndexExists` 支 ⇒ 第一条断言必红（这会退回“未照抄 oracle bug”
    /// 的旧实现：失败码/无回包）。
    #[test]
    fn new_chr_data_swallows_add_failure_like_oracle() {
        assert_eq!(
            new_chr_data_outcome(&Ok(Some(42))),
            NewChrDataOutcome::Success
        );
        assert_eq!(
            new_chr_data_outcome(&Err(anyhow!("db down"))),
            NewChrDataOutcome::Success,
            "Add 抛错在 oracle 里被吞成 false 且返回值被忽略 ⇒ 仍算成功"
        );
        assert_eq!(
            new_chr_data_outcome(&Ok(None)),
            NewChrDataOutcome::IndexExists,
            "Index != -1 ⇒ NewChrData false ⇒ Delete 异常路径"
        );
    }
}

#[cfg(test)]
mod fault_path_tests {
    //! 5100 面 DB 故障路径（LB-02/03/04/05 + LB-07 的 5100 侧）。
    //!
    //! 全部走生产 `dispatch`（限频门/会话门/`chr_queryed` 门都在），故障注入用
    //! `db.pool.close()`（MySQL 停机/重启）或 `SIGNAL` 触发器（单条 SQL 失败）：
    //! - `CM_QUERYCHR` 停库 ⇒ `SM_QUERYCHR` 0 个角色（不是 527、不是零回包）；
    //! - `CM_DELCHR` 停库 ⇒ `SM_DELCHR_FAIL(524)`；
    //! - `CM_NEWCHR` 停库 ⇒ `SM_NEWCHR_FAIL(522) recog=2`；
    //! - `CM_SELCHR` 仅 `characters_indexes` 的 UPDATE 失败 ⇒ 仍回 `SM_STARTPLAY(525)`；
    //! - `CM_NEWCHR` 的 `characters_item` 第 5 条 INSERT 失败 ⇒ 整次建角回滚、索引留孤儿
    //!   （oracle `NewChrData` 忽略 `Add` 返回值 ⇒ 仍回成功）。
    //!
    //! 跑法（需本机 MySQL；各用例独立 `mir2_test_*` 库，自建自删）：
    //! `cargo test -p db-srv --lib fault_path_tests -- --ignored --nocapture`

    use super::dispatch;
    use crate::server::{GateUser, Server};
    use crate::testsupport as ts;
    use crate::user::ClientPacket;
    use mir2_protocol::edcode;
    use mir2_protocol::frame::CommandMessage;
    use mir2_protocol::messages::{
        CM_DELCHR, CM_NEWCHR, CM_QUERYCHR, CM_SELCHR, SM_DELCHR_FAIL, SM_DELCHR_SUCCESS,
        SM_NEWCHR_FAIL, SM_NEWCHR_SUCCESS, SM_QUERYCHR, SM_STARTFAIL, SM_STARTPLAY,
    };
    use sqlx::Row;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

    const SESSION: i32 = 4242;
    const ACCOUNT: &str = "acct";

    fn client(ident: u16, plain: &[u8]) -> ClientPacket {
        ClientPacket {
            head: CommandMessage::make(i32::from(ident), 0, 0, 0, 0),
            body: edcode::encode(plain),
        }
    }

    async fn setup(
        tag: &str,
        database: &str,
        with_rows: bool,
    ) -> (
        mir2_storage::LegacyDsn,
        Arc<Server>,
        crate::db::Db,
        GateUser,
    ) {
        let dsn = ts::setup_db(database).await;
        if with_rows {
            ts::insert_index(&dsn, ACCOUNT, "aaa").await;
            ts::insert_character(&dsn, ACCOUNT, "aaa").await;
        }
        let db = ts::open_db(&dsn).await;
        let server = ts::test_server(tag, &dsn);
        server
            .login
            .lock()
            .await
            .add_session(ACCOUNT.as_bytes().to_vec(), SESSION, Vec::new());
        let u = ts::gate_user("s1", ACCOUNT.as_bytes());
        (dsn, server, db, u)
    }

    /// 协议前置（评审更正）：同 socket 先成功 `CM_QUERYCHR`（填 `sAccount`/`chr_queryed`），
    /// 并等 >1000ms 过 `NEWCHR`/`DELCHR` 的限频门。
    async fn query_ok(
        server: &Arc<Server>,
        db: &crate::db::Db,
        tx: &UnboundedSender<Vec<u8>>,
        rx: &mut UnboundedReceiver<Vec<u8>>,
        u: &mut GateUser,
    ) {
        let body = format!("{ACCOUNT}/{SESSION}");
        dispatch(
            server,
            db,
            0,
            tx,
            "127.0.0.1",
            u,
            &client(CM_QUERYCHR, body.as_bytes()),
        )
        .await
        .expect("前置 QUERYCHR 不得失败");
        let frames = ts::take_frames(rx);
        assert_eq!(frames.len(), 1, "前置 QUERYCHR 必须有应答");
        let (head, list) = ts::decode_user_reply(&frames[0]);
        assert_eq!(head.ident, SM_QUERYCHR, "前置 QUERYCHR 必须成功");
        assert_eq!(head.recog, 1, "前置：1 个角色");
        assert_eq!(list, b"aaa/0/0/1/0/");
    }

    /// LB-02 主判据：停库 ⇒ `SM_QUERYCHR` 空列表（oracle 逐行 `GetBy` 失败即跳过）。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_hfault_q（自建自删）"]
    async fn querychr_db_down_answers_empty_list() {
        let (dsn, server, db, mut u) = setup("hfault_q", "mir2_test_hfault_q", true).await;
        db.pool.close().await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let body = format!("{ACCOUNT}/{SESSION}");
        dispatch(
            &server,
            &db,
            0,
            &tx,
            "127.0.0.1",
            &mut u,
            &client(CM_QUERYCHR, body.as_bytes()),
        )
        .await
        .expect("故障路径不得上抛（旧实现 `?` ⇒ 零回包）");
        let frames = ts::take_frames(&mut rx);
        assert_eq!(frames.len(), 1, "必须有应答（旧实现零回包）");
        let (head, list) = ts::decode_user_reply(&frames[0]);
        assert_eq!(head.ident, SM_QUERYCHR, "oracle 是成功 ident，不是 527");
        assert_eq!(head.recog, 0, "oracle 回 0 个角色");
        assert!(list.is_empty(), "空列表体");
        ts::drop_db(&dsn).await;
    }

    /// LB-02 第二条：`characters` 读失败（`GetQryChar` 内部 catch）⇒ 跳过该角色、仍空列表。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_hfault_q2（自建自删）"]
    async fn querychr_chr_table_failure_skips_character() {
        let (dsn, server, db, mut u) = setup("hfault_q2", "mir2_test_hfault_q2", true).await;
        // characters_indexes 正常、characters 查询失败（GetQryChar 的 catch 支）。
        sqlx::query("DROP TABLE characters")
            .execute(&mut ts::conn(&dsn).await)
            .await
            .expect("drop characters 失败");
        let (tx, mut rx) = mpsc::unbounded_channel();
        let body = format!("{ACCOUNT}/{SESSION}");
        dispatch(
            &server,
            &db,
            0,
            &tx,
            "127.0.0.1",
            &mut u,
            &client(CM_QUERYCHR, body.as_bytes()),
        )
        .await
        .expect("GetQryChar 失败必须被跳过");
        let frames = ts::take_frames(&mut rx);
        assert_eq!(frames.len(), 1);
        let (head, list) = ts::decode_user_reply(&frames[0]);
        assert_eq!((head.ident, head.recog), (SM_QUERYCHR, 0));
        assert_eq!(list, [] as [u8; 0]);
        ts::drop_db(&dsn).await;
    }

    /// 卡 `openmir2-dbsrv-querychr-missing-bail`：QueryChr 遇 `characters` 无行（Missing）⇒
    /// 基线 C# `UserService.cs:488-517`（118c09048）记 Warn、**跳过该角色**，循环结束照常回
    /// `SM_QUERYCHR`（其余角色照列）；不得 bail!（旧实现零回包）。
    /// 构造：两角色索引+存档；只删 `aaa` 的 characters 行（bbb 保留）⇒ Missing 臂。
    /// 负例：Ok(None) 改回 bail! ⇒ dispatch 上抛、零回包 ⇒ 本用例必红。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_hfault_qm（自建自删）"]
    async fn querychr_missing_char_row_skips_and_replies() {
        let dsn = ts::setup_db("mir2_test_hfault_qm").await;
        ts::insert_index(&dsn, ACCOUNT, "aaa").await;
        ts::insert_character(&dsn, ACCOUNT, "aaa").await;
        ts::insert_index(&dsn, ACCOUNT, "bbb").await;
        ts::insert_character(&dsn, ACCOUNT, "bbb").await;
        let db = ts::open_db(&dsn).await;
        let server = ts::test_server("hfault_qm", &dsn);
        server
            .login
            .lock()
            .await
            .add_session(ACCOUNT.as_bytes().to_vec(), SESSION, Vec::new());
        let mut u = ts::gate_user("s1", ACCOUNT.as_bytes());
        // 只删 characters 行（characters_indexes 保留）⇒ 索引有、数据行无 = Missing。
        sqlx::query("DELETE FROM characters WHERE ChrName = 'aaa'")
            .execute(&mut ts::conn(&dsn).await)
            .await
            .expect("删 characters 行失败");
        let (tx, mut rx) = mpsc::unbounded_channel();
        let body = format!("{ACCOUNT}/{SESSION}");
        dispatch(
            &server,
            &db,
            0,
            &tx,
            "127.0.0.1",
            &mut u,
            &client(CM_QUERYCHR, body.as_bytes()),
        )
        .await
        .expect("Missing 不得上抛（旧实现 bail! ⇒ 零回包）");
        let frames = ts::take_frames(&mut rx);
        assert_eq!(
            frames.len(),
            1,
            "必须回一帧 SM_QUERYCHR（旧实现 bail! ⇒ 零回包）"
        );
        let (head, list) = ts::decode_user_reply(&frames[0]);
        assert_eq!(
            (head.ident, head.recog),
            (SM_QUERYCHR, 1),
            "缺行角色被跳过，其余角色照列（C# Warn+跳过）"
        );
        assert_eq!(list, b"bbb/0/0/1/0/");
        ts::drop_db(&dsn).await;
    }

    /// LB-03：停库 ⇒ `SM_DELCHR_FAIL(524)`（oracle `boCheck` 保持 false）。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_hfault_d（自建自删）"]
    async fn delchr_db_down_answers_fail() {
        let (dsn, server, db, mut u) = setup("hfault_d", "mir2_test_hfault_d", true).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        query_ok(&server, &db, &tx, &mut rx, &mut u).await;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        db.pool.close().await;
        dispatch(
            &server,
            &db,
            0,
            &tx,
            "127.0.0.1",
            &mut u,
            &client(CM_DELCHR, b"aaa"),
        )
        .await
        .expect("故障路径不得上抛（旧实现 `?` ⇒ 零回包）");
        let frames = ts::take_frames(&mut rx);
        assert_eq!(frames.len(), 1, "必须有应答（旧实现零回包）");
        let (head, body) = ts::decode_user_reply(&frames[0]);
        assert_eq!((head.ident, head.recog), (SM_DELCHR_FAIL, 0));
        assert_eq!(body, [] as [u8; 0]);
        ts::drop_db(&dsn).await;
    }

    /// 卡 `openmir2-dbsrv-rs-getqrychar-err-failopen`：删角时 `characters` 读失败（storage Err）
    /// ⇒ 拒绝删除（`SM_DELCHR_FAIL`），且 **不落** `IsDeleted`/Update——C# 三态 Error 语义。
    ///
    /// 构造级注入：只 DROP `characters`（`characters_indexes` 正常 ⇒ `record_get_by` 成功，
    /// 走到 `get_query_char` 才失败），正好覆盖旧实现 `Err ⇒ Ok(0)` 的 fail-open 分支。
    /// 负例：把 Err 并回「0 级」⇒ 本用例必红（回 SUCCESS 且行被软删）。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_hfault_dr（自建自删）"]
    async fn delchr_chr_read_error_refuses_and_keeps_row() {
        let (dsn, server, db, mut u) = setup("hfault_dr", "mir2_test_hfault_dr", true).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        query_ok(&server, &db, &tx, &mut rx, &mut u).await;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        // 只拆 characters：characters_indexes 正常（Get/Update 可达），GetQryChar 必然 Err。
        sqlx::query("DROP TABLE characters")
            .execute(&mut ts::conn(&dsn).await)
            .await
            .expect("drop characters 失败");
        dispatch(
            &server,
            &db,
            0,
            &tx,
            "127.0.0.1",
            &mut u,
            &client(CM_DELCHR, b"aaa"),
        )
        .await
        .expect("DB 异常不得上抛（拒绝删除，回 FAIL）");
        let frames = ts::take_frames(&mut rx);
        assert_eq!(frames.len(), 1, "必须回一帧");
        let (head, body) = ts::decode_user_reply(&frames[0]);
        assert_eq!(
            (head.ident, head.recog),
            (SM_DELCHR_FAIL, 0),
            "GetQryChar 失败 ⇒ SM_DELCHR_FAIL（旧实现 Ok(0) ⇒ SUCCESS 放行）"
        );
        assert_eq!(body, [] as [u8; 0]);
        let mut c = ts::conn(&dsn).await;
        let deleted: i8 =
            sqlx::query("SELECT IsDeleted FROM characters_indexes WHERE ChrName = 'aaa'")
                .fetch_one(&mut c)
                .await
                .map(|r| r.get("IsDeleted"))
                .expect("读 characters_indexes 失败");
        assert_eq!(deleted, 0, "DB 异常 ⇒ 不得落删除（IsDeleted 必须保持 0）");
        ts::drop_db(&dsn).await;
    }

    /// 卡 `openmir2-dbsrv-delchr-missing-selfheal`（验收 A：对齐 C#）：删角时 `characters` **无行**
    /// （Missing）≠ DB 异常（Error）。C# 三态 Missing ⇒ `(Missing, 0)` ⇒ `0 < DeleteMinLevel`
    /// ⇒ `Deleted=true` + `Update`：幽灵索引条目 0 级自愈软删（`deda2beca`
    /// `UserService.cs:558/601-608`）。构造：`characters_indexes` 有行、`characters` 删行。
    ///
    /// 负例：把 `Ok(None)` 改回 `bail!` ⇒ dispatch 上抛、**零回包** ⇒ 本用例必红。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_hfault_dm（自建自删）"]
    async fn delchr_missing_char_row_selfheals_like_oracle() {
        let (dsn, server, db, mut u) = setup("hfault_dm", "mir2_test_hfault_dm", true).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        query_ok(&server, &db, &tx, &mut rx, &mut u).await;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        // 只删 characters 行（characters_indexes 保留）⇒ 索引有、数据行无 = Missing。
        sqlx::query("DELETE FROM characters WHERE ChrName = 'aaa'")
            .execute(&mut ts::conn(&dsn).await)
            .await
            .expect("删 characters 行失败");
        dispatch(
            &server,
            &db,
            0,
            &tx,
            "127.0.0.1",
            &mut u,
            &client(CM_DELCHR, b"aaa"),
        )
        .await
        .expect("Missing 不得上抛（旧实现 bail! ⇒ 零回包）");
        let frames = ts::take_frames(&mut rx);
        assert_eq!(frames.len(), 1, "必须回一帧（旧实现 bail! ⇒ 零回包）");
        let (head, body) = ts::decode_user_reply(&frames[0]);
        assert_eq!(
            (head.ident, head.recog),
            (SM_DELCHR_SUCCESS, 0),
            "C# Missing ⇒ 0 级 < DELMaxLevel ⇒ 软删并回 SUCCESS"
        );
        assert_eq!(body, [] as [u8; 0]);
        let mut c = ts::conn(&dsn).await;
        let deleted: i8 =
            sqlx::query("SELECT IsDeleted FROM characters_indexes WHERE ChrName = 'aaa'")
                .fetch_one(&mut c)
                .await
                .map(|r| r.get("IsDeleted"))
                .expect("读 characters_indexes 失败");
        assert_eq!(deleted, 1, "Missing ⇒ 幽灵索引条目自愈软删（IsDeleted=1）");
        ts::drop_db(&dsn).await;
    }

    /// LB-04：停库 ⇒ `SM_NEWCHR_FAIL(522) recog=2`（`Add` 失败吞成 false）。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_hfault_n（自建自删）"]
    async fn newchr_db_down_answers_fail2() {
        let (dsn, server, db, mut u) = setup("hfault_n", "mir2_test_hfault_n", true).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        query_ok(&server, &db, &tx, &mut rx, &mut u).await;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        db.pool.close().await;
        dispatch(
            &server,
            &db,
            0,
            &tx,
            "127.0.0.1",
            &mut u,
            &client(CM_NEWCHR, b"acct/dbfailhero/1/0/0"),
        )
        .await
        .expect("故障路径不得上抛（旧实现 `?` ⇒ 零回包）");
        let frames = ts::take_frames(&mut rx);
        assert_eq!(frames.len(), 1, "必须有应答（旧实现零回包）");
        let (head, body) = ts::decode_user_reply(&frames[0]);
        assert_eq!(
            (head.ident, head.recog),
            (SM_NEWCHR_FAIL, 2),
            "oracle：计数 0 + Add 失败 ⇒ nCode=2（不是 0/3/4）"
        );
        assert_eq!(body, [] as [u8; 0]);
        ts::drop_db(&dsn).await;
    }

    /// LB-05：`characters_indexes` 的 UPDATE 失败但 `characters` SELECT 正常 ⇒ 仍回 STARTPLAY。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_hfault_s（自建自删）"]
    async fn selchr_selectid_write_failure_still_startplay() {
        let (dsn, server, db, mut u) = setup("hfault_s", "mir2_test_hfault_s", true).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        query_ok(&server, &db, &tx, &mut rx, &mut u).await;
        ts::fail_update_trigger(&dsn, "trg_sel_fail", "characters_indexes").await;
        dispatch(
            &server,
            &db,
            0,
            &tx,
            "127.0.0.1",
            &mut u,
            &client(CM_SELCHR, b"acct/aaa"),
        )
        .await
        .expect("UpdateBy 失败必须被吞");
        let frames = ts::take_frames(&mut rx);
        assert_eq!(frames.len(), 1, "必须有应答（旧实现 `?` ⇒ 零回包）");
        let (head, body) = ts::decode_user_reply(&frames[0]);
        assert_eq!(
            head.ident, SM_STARTPLAY,
            "oracle 吞 UpdateBy 失败、照常回 525"
        );
        assert_eq!(body, b"127.0.0.1/7200", "路由体与正常路径逐字节相同");
        ts::drop_db(&dsn).await;
    }

    /// **card/openmir2-dbsrv-selectchr-db-down-startfail** 臂 1：未知名字 + 库正常 ⇒
    /// 回恰一帧 `SM_STARTFAIL`（C# `boDataOk=false` 支，UserService.cs:768-775），不是零回包。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_hfault_sn（自建自删）"]
    async fn selchr_unknown_name_db_up_startfail() {
        let (dsn, server, db, mut u) = setup("hfault_sn", "mir2_test_hfault_sn", true).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        query_ok(&server, &db, &tx, &mut rx, &mut u).await;
        dispatch(
            &server,
            &db,
            0,
            &tx,
            "127.0.0.1",
            &mut u,
            &client(CM_SELCHR, b"acct/zzz"),
        )
        .await
        .expect("未知名字必须回 STARTFAIL（不是 Err/零回包）");
        let frames = ts::take_frames(&mut rx);
        assert_eq!(frames.len(), 1, "必须有应答且恰一帧（旧实现零回包）");
        let (head, body) = ts::decode_user_reply(&frames[0]);
        assert_eq!(head.ident, SM_STARTFAIL, "oracle 未命中回 526");
        assert!(body.is_empty(), "SM_STARTFAIL 无附加体");
        ts::drop_db(&dsn).await;
    }

    /// 臂 2：未知名字 + 库停（pool closed）⇒ 仍回恰一帧 `SM_STARTFAIL`。连接取不到按 C# `Open`
    /// 失败口径（GetBy 全返 default、result 保持 false）；未命中不触发 `Query` ⇒ 无 NRE ⇒ 有回包。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_hfault_sd（自建自删）"]
    async fn selchr_unknown_name_db_down_startfail() {
        let (dsn, server, db, mut u) = setup("hfault_sd", "mir2_test_hfault_sd", true).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        query_ok(&server, &db, &tx, &mut rx, &mut u).await;
        db.pool.close().await;
        dispatch(
            &server,
            &db,
            0,
            &tx,
            "127.0.0.1",
            &mut u,
            &client(CM_SELCHR, b"acct/zzz"),
        )
        .await
        .expect("库停 + 未命中必须回 STARTFAIL（旧实现 acquire Err 静默）");
        let frames = ts::take_frames(&mut rx);
        assert_eq!(frames.len(), 1, "库停也必须恰一帧应答（不得零回包）");
        let (head, body) = ts::decode_user_reply(&frames[0]);
        assert_eq!(head.ident, SM_STARTFAIL, "库停 + 未命中回 526");
        assert!(body.is_empty(), "SM_STARTFAIL 无附加体");
        ts::drop_db(&dsn).await;
    }

    /// 臂 3（NRE 口径保护）：**已知名字** + 库停 ⇒ 与 C# 一致**不回包**
    /// （`PlayDataStorage.Query` 返回 null ⇒ `chrRecord.ChrName` NRE ⇒ 消息线程 catch）。
    /// 防「把已知名字也改成回 STARTFAIL」的过度修复。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_hfault_sk（自建自删）"]
    async fn selchr_known_name_db_down_silent_like_nre() {
        let (dsn, server, db, mut u) = setup("hfault_sk", "mir2_test_hfault_sk", true).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        query_ok(&server, &db, &tx, &mut rx, &mut u).await;
        db.pool.close().await;
        let r = dispatch(
            &server,
            &db,
            0,
            &tx,
            "127.0.0.1",
            &mut u,
            &client(CM_SELCHR, b"acct/aaa"),
        )
        .await;
        assert!(
            r.is_err(),
            "已知名字 + 库停按 C# NRE 口径不回包（handler 返回 Err，不能回 STARTFAIL）"
        );
        let frames = ts::take_frames(&mut rx);
        assert!(frames.is_empty(), "零回包（C# NRE 同形）");
        ts::drop_db(&dsn).await;
    }

    /// LB-07（5100 侧）：建角时 `characters_item` 第 5 条 INSERT 失败 ⇒ 整次建角回滚。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；库名 mir2_test_hfault_i4（自建自删）"]
    async fn newchr_item_insert_failure_rolls_back_whole_character() {
        let (dsn, server, db, mut u) = setup("hfault_i4", "mir2_test_hfault_i4", true).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        // `new_chr` 本身不要求先 QUERYCHR，但会话/账号与 1000ms 限频门先满足。
        query_ok(&server, &db, &tx, &mut rx, &mut u).await;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        ts::fail_insert_trigger(&dsn, "trg_item_fail", "characters_item", 4).await;
        dispatch(
            &server,
            &db,
            0,
            &tx,
            "127.0.0.1",
            &mut u,
            &client(CM_NEWCHR, b"acct/itemhero/1/0/0"),
        )
        .await
        .expect("oracle 同场景吞异常并回成功（G4）");
        let frames = ts::take_frames(&mut rx);
        assert_eq!(frames.len(), 1);
        let (head, _) = ts::decode_user_reply(&frames[0]);
        assert_eq!(
            head.ident, SM_NEWCHR_SUCCESS,
            "oracle `NewChrData` 忽略 Add 返回值 ⇒ 仍回成功（索引留孤儿）"
        );
        let mut c = ts::conn(&dsn).await;
        let n: i64 = sqlx::query("SELECT COUNT(*) AS n FROM characters WHERE ChrName=?")
            .bind("itemhero")
            .fetch_one(&mut c)
            .await
            .expect("统计 characters 失败")
            .try_get("n")
            .expect("COUNT 列");
        assert_eq!(n, 0, "oracle 整次建角回滚（characters 0 行）");
        let idx: i64 = sqlx::query("SELECT COUNT(*) AS n FROM characters_indexes WHERE ChrName=?")
            .bind("itemhero")
            .fetch_one(&mut c)
            .await
            .expect("统计 characters_indexes 失败")
            .try_get("n")
            .expect("COUNT 列");
        assert_eq!(idx, 1, "索引行残留（oracle 同：Add 先于建档、独立提交）");
        assert!(
            db.data_index("itemhero").await.is_none(),
            "内存索引不得污染"
        );
        ts::drop_db(&dsn).await;
    }
}
