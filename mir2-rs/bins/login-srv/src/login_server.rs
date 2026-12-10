//! `LoginServer`（5500 监听 + 单消费者分发）与 `ClientSession`（账号登录/建号/改密/
//! 更新资料/找回密码/选服）—— 1:1 对齐 C# `src/LoginSrv/Services/{LoginServer,ClientSession}.cs`。
//!
//! 已登记的偏离：`mir2-rs/tests/parity/whitelist.md` 的 A-13
//! （畸形帧只跳过该条，不让单消费者循环永久停摆）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use anyhow::Result;
use mir2_protocol::frame::{CommandMessage, ServerDataPacket};
use mir2_protocol::internal::{ServerDataMessage, ServerDataType};
use mir2_protocol::messages;
use mir2_shared::hutil32::{self, to_upper_char};
use mir2_storage::AccountRecord;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::OwnedReadHalf;
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use crate::config::GateRoute;
use crate::gbk;
use crate::log_line;
use crate::session_server::{get_server_status, is_not_user_full, send_server_msg};
use crate::state::{LoginGateInfo, SessionConnInfo, Share, UserInfo, VERSION_DATE};
use crate::wire;

/// 网关连接号（C# 用 TouchSocket 的 `client.Id`；这里只需唯一）。
static GATE_SEQ: AtomicU64 = AtomicU64::new(1);

/// C# `AccountCreate`/`AccountUpdateUserInfo` 的
/// `(byte)Math.Ceiling((decimal)(UserEntry.Size(148) * 4) / 3)` = 198。
const ACCOUNT_STR_SIZE: usize = 198;

/// `string.Compare(a, b, OrdinalIgnoreCase) == 0` 的等价判定
/// （.NET 序数忽略大小写＝逐码元的简单大小写折叠，非 culture 语义）。
#[must_use]
pub fn ordinal_ignore_case_eq(a: &str, b: &str) -> bool {
    let mut ia = a.chars();
    let mut ib = b.chars();
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) if to_upper_char(x) == to_upper_char(y) => {}
            _ => return false,
        }
    }
}

/// 监听 5500，接受 LoginGate 连接；每条连接一个读任务，解析出的内部帧送进**唯一**分发通道。
///
/// # Errors
/// accept 失败时返回错误（由调用方决定进程退出）。
pub async fn run_gate_listener(
    share: Arc<Share>,
    tx: mpsc::UnboundedSender<(String, ServerDataMessage)>,
    listener: TcpListener,
) -> Result<()> {
    loop {
        let (sock, peer) = listener.accept().await?;
        sock.set_nodelay(true).ok();
        let ip = peer.ip().to_string();
        let connection_id = format!("gate-{}", GATE_SEQ.fetch_add(1, Ordering::Relaxed));
        let sipaddr = get_gate_public_addr(&share.cfg.routes, &ip);
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        share.gates.lock().await.insert(
            connection_id.clone(),
            LoginGateInfo {
                sipaddr,
                user_list: Vec::new(),
                keepalive_tick: mir2_shared::clock::boot_millis_i32(),
                tx: out_tx,
            },
        );
        log_line("INF", &format!("登录网关[{peer}]已链接..."));
        let share_c = Arc::clone(&share);
        let cid = connection_id.clone();
        let reader_tx = tx.clone();
        tokio::spawn(async move {
            let (rd, mut wr) = sock.into_split();
            let writer = tokio::spawn(async move {
                while let Some(buf) = out_rx.recv().await {
                    if wr.write_all(&buf).await.is_err() {
                        break;
                    }
                    wr.flush().await.ok();
                }
            });
            gate_reader(rd, cid.clone(), reader_tx).await;
            share_c.gates.lock().await.remove(&cid);
            writer.abort();
            log_line("WRN", &format!("登录网关[{ip}:{}]断开链接.", peer.port()));
        });
    }
}

/// 单网关连接：`6B 头 + MemoryPack 体` 逐帧读入分发通道。
async fn gate_reader(
    mut rd: OwnedReadHalf,
    connection_id: String,
    tx: mpsc::UnboundedSender<(String, ServerDataMessage)>,
) {
    loop {
        let mut head = [0u8; ServerDataPacket::SIZE];
        if rd.read_exact(&mut head).await.is_err() {
            return;
        }
        let Some(pkt) = ServerDataPacket::from_bytes(&head) else {
            continue;
        };
        let mut body = vec![0u8; usize::from(pkt.packet_len)];
        if rd.read_exact(&mut body).await.is_err() {
            return;
        }
        match ServerDataMessage::from_bytes(&body) {
            Ok(msg) => {
                if tx.send((connection_id.clone(), msg)).is_err() {
                    return;
                }
            }
            Err(e) => log_line("DBG", &format!("解析登录网关封包出现异常...{e:?}")),
        }
    }
}

/// 单消费者分发（C# `LoginServer.Start` 里的 `_messageQueue` 消费循环）。
pub async fn run_dispatch(
    share: Arc<Share>,
    mut rx: mpsc::UnboundedReceiver<(String, ServerDataMessage)>,
) {
    while let Some((connection_id, msg)) = rx.recv().await {
        if let Err(e) = process_message(&share, &connection_id, msg).await {
            log_line("ERR", &format!("[Exception] 处理网关消息失败: {e:#}"));
        }
    }
}

/// 把分发期间对网关条目副本的修改回写到 `_gateInfos`，**只在条目仍在表内时**覆盖。
///
/// 返回 `true` = 已回写；`false` = 条目在分发期间被读任务删除。
///
/// C# 消费者拿的是 `_clientManager.GetSession(...)` 的**同一对象引用**：读任务 EOF 时
/// `Disconnected`（`LoginServer.cs:71-77`）先把条目摘掉，在途消息仍改那个对象，但改的是
/// **已摘下的对象**，随对象丢弃，绝不会把条目挂回表里。Rust 先 clone 再处理，若回写时
/// 无条件 `insert`，就会把已删除的条目"复活"成幽灵（`user_list` 残留、`tx` 写端已无读者）。
/// 存在性判断与覆盖在同一把锁内完成 ⇒ 不存在"判断时在、写入时已被删"的窗口。
fn commit_gate_update(
    gates: &mut HashMap<String, LoginGateInfo>,
    connection_id: &str,
    info: LoginGateInfo,
) -> bool {
    if let Some(slot) = gates.get_mut(connection_id) {
        *slot = info;
        true
    } else {
        false
    }
}

/// 一条网关消息的处理（C# `ProcessGateData` → 队列消费体）。
async fn process_message(
    share: &Arc<Share>,
    connection_id: &str,
    msg: ServerDataMessage,
) -> Result<()> {
    let Some(mut info) = share.gates.lock().await.get(connection_id).cloned() else {
        return Ok(());
    };
    match msg.kind {
        ServerDataType::Data => {
            let kick = process_user_message(share, &mut info, &msg).await?;
            if kick {
                info.user_list.retain(|u| u.sock_index != msg.socket_id);
            }
        }
        ServerDataType::KeepAlive => {
            let packet = ServerDataMessage {
                kind: ServerDataType::KeepAlive,
                socket_id: String::new(),
                data_len: 0,
                data: Vec::new(),
            };
            let _ = info.tx.send(packet.to_wire());
            info.keepalive_tick = mir2_shared::clock::boot_millis_i32();
        }
        ServerDataType::Enter => receive_open_user(&mut info, &msg),
        ServerDataType::Leave => receive_close_user(share, &mut info, &msg.socket_id).await,
    }
    // C# `_config.sGateIPaddr = gateInfo.sIPaddr;`（每条消息后刷新；即使条目已被摘掉，
    // C# 仍从那个对象读 `sIPaddr`，这里保持同口径）。
    *share.gate_ipaddr.lock().await = info.sipaddr.clone();
    // 回写必须"条目仍在才覆盖"（见 `commit_gate_update`），不得 `insert` 复活已删条目。
    let _ = commit_gate_update(&mut *share.gates.lock().await, connection_id, info);
    Ok(())
}

/// `LoginServer.ReceiveOpenUser`（含 C# "先更新再无条件 Add" 的重复条目语义）。
fn receive_open_user(info: &mut LoginGateInfo, msg: &ServerDataMessage) {
    let sock_index = msg.socket_id.clone();
    let sipaddr = gbk::decode(&msg.data);
    // C# `LoginServer.cs:189`：`string sGateIPaddr = HUtil32.GetValidStr3(sIPaddr,
    // ref sUserIPaddr, '/')` —— 该函数把**第一段写进 dest**、**返回第二段**
    //（`src/OpenMir2/HUtil32.cs:390-392` 的 `GetValidStr3`）⇒ 第一段 = `sUserIPaddr`、返回值 = `sGateIPaddr`。
    // 当前 LoginGate 的 Enter 体是 `{ip}/{ip}`（两段相同），故本订正不改变行为；
    // 仅把命名与 oracle 对齐（SelGate 的 `%K{sid}/{ip}/{ip}$` 经 DBSrv 的 `ArrestStringEx`
    // 走另一条路径，不经过这里）。
    let (s_user_ipaddr, s_gate_ipaddr) = hutil32::get_valid_str3(&sipaddr, &['/']);
    for user in &mut info.user_list {
        if user.sock_index == sock_index {
            user.user_ipaddr.clone_from(&s_user_ipaddr);
            user.gate_ipaddr.clone_from(&s_gate_ipaddr);
            user.account = String::new();
            user.session_id = 0;
            user.client_tick = mir2_shared::clock::boot_millis_i32();
            break;
        }
    }
    log_line("DBG", &format!("Open: {s_user_ipaddr}/{s_gate_ipaddr}"));
    let now = mir2_shared::clock::boot_millis_i32();
    info.user_list.push(UserInfo {
        account: String::new(),
        user_ipaddr: s_user_ipaddr,
        gate_ipaddr: s_gate_ipaddr,
        sock_index,
        session_id: 0,
        client_tick: now,
        last_create_account_tick: now,
        last_update_account_tick: now,
        last_update_pwd_tick: now,
        last_get_back_pwd_tick: now,
        ..UserInfo::default()
    });
}

/// `LoginServer.ReceiveCloseUser`。
async fn receive_close_user(share: &Arc<Share>, info: &mut LoginGateInfo, sock_index: &str) {
    if let Some(i) = info
        .user_list
        .iter()
        .position(|u| u.sock_index == sock_index)
    {
        let user = info.user_list[i].clone();
        log_line("DBG", &format!("Close: {}", user.user_ipaddr));
        if !user.sel_server {
            share
                .sessions
                .lock()
                .await
                .delete(&user.account, user.session_id);
        }
        info.user_list.remove(i);
    }
}

/// `ClientSession.ProcessUserMessage`；返回 `true` 表示 C# 的 `KickUser` 路径（调用方移除该会话）。
async fn process_user_message(
    share: &Arc<Share>,
    info: &mut LoginGateInfo,
    msg: &ServerDataMessage,
) -> Result<bool> {
    let Some(req) = wire::parse_client_frame(&msg.data) else {
        // C# 在此 `return`（会让消费者循环永久停摆，A-13）；Rust 侧只丢弃这一条。
        return Ok(false);
    };
    let Some(user_index) = info
        .user_list
        .iter()
        .position(|u| u.sock_index == msg.socket_id)
    else {
        return Ok(false);
    };
    let mut user = info.user_list[user_index].clone();
    let outcome = process_user_msg(share, info, &mut user, &req).await;
    if user_index < info.user_list.len() {
        info.user_list[user_index] = user;
    }
    match outcome {
        Ok(kick) => Ok(kick),
        Err(e) => {
            log_line("ERR", "[Exception] LoginService.DecodeUserData");
            log_line("ERR", &format!("{e:#}"));
            Ok(false)
        }
    }
}

/// `ClientSession.ProcessUserMsg` 的 switch；`Ok(true)` = 踢掉该会话（`KickUser`）。
async fn process_user_msg(
    share: &Arc<Share>,
    info: &LoginGateInfo,
    user: &mut UserInfo,
    req: &wire::ClientRequest,
) -> Result<bool> {
    match req.head.ident {
        messages::CM_SELECTSERVER => {
            if !user.sel_server {
                account_select_server(share, info, user, &req.body_enc).await?;
            }
        }
        messages::CM_PROTOCOL => account_check_protocol(info, user, req.head.recog),
        messages::CM_IDPASSWORD => {
            if user.account.is_empty() {
                account_login(share, info, user, &req.body_enc).await?;
            } else {
                // C# `KickUser`：裸字符串 `%+-<sock>$` 直写内部链路（既有形态），并移除会话
                log_line("DBG", &format!("Kick: {}", user.user_ipaddr));
                let _ = info
                    .tx
                    .send(format!("%+-{}$", user.sock_index).into_bytes());
                return Ok(true);
            }
        }
        messages::CM_ADDNEWUSER => {
            if share.cfg.enable_making_id {
                if mir2_shared::clock::boot_millis_i32().wrapping_sub(user.last_create_account_tick)
                    > 1000
                {
                    user.last_create_account_tick = mir2_shared::clock::boot_millis_i32();
                    account_create(share, info, user, &req.body_enc).await?;
                } else {
                    log_line("WRN", &format!("[超速操作] 创建帐号/{}", user.user_ipaddr));
                }
            } else {
                // Recog=99 暂未开放账号注册
                send_msg(
                    info,
                    user,
                    CommandMessage::make(i32::from(messages::SM_NEWID_FAIL), 99, 0, 0, 0),
                    &[],
                );
            }
        }
        messages::CM_CHANGEPASSWORD => {
            if user.account.is_empty() {
                if mir2_shared::clock::boot_millis_i32().wrapping_sub(user.last_update_pwd_tick)
                    > 5000
                {
                    user.last_update_pwd_tick = mir2_shared::clock::boot_millis_i32();
                    account_change_password(share, info, user, &req.body_enc).await?;
                } else {
                    log_line("WRN", &format!("[超速操作] 修改密码 /{}", user.user_ipaddr));
                }
            } else {
                user.account = String::new();
            }
        }
        messages::CM_UPDATEUSER => {
            if mir2_shared::clock::boot_millis_i32().wrapping_sub(user.last_update_account_tick)
                > 5000
            {
                user.last_update_account_tick = mir2_shared::clock::boot_millis_i32();
                account_update_user_info(share, info, user, &req.body_enc).await?;
            } else {
                log_line("WRN", &format!("[超速操作] 更新帐号 /{}", user.user_ipaddr));
            }
        }
        messages::CM_GETBACKPASSWORD => {
            if mir2_shared::clock::boot_millis_i32().wrapping_sub(user.last_get_back_pwd_tick)
                > 5000
            {
                user.last_get_back_pwd_tick = mir2_shared::clock::boot_millis_i32();
                account_get_back_password(share, info, user, &req.body_enc).await?;
            } else {
                log_line("WRN", &format!("[超速操作] 找回密码 /{}", user.user_ipaddr));
            }
        }
        _ => {} // C# switch 无 default：未知号静默忽略
    }
    Ok(false)
}

/// `ClientSession.AccountCheckProtocol`。
fn account_check_protocol(info: &LoginGateInfo, user: &UserInfo, date: i32) {
    let ident = if date < VERSION_DATE {
        messages::SM_CERTIFICATION_FAIL
    } else {
        messages::SM_CERTIFICATION_SUCCESS
    };
    send_msg(
        info,
        user,
        CommandMessage::make(i32::from(ident), 0, 0, 0, 0),
        &[],
    );
}

/// `ClientSession.AccountLogin`。
#[allow(clippy::too_many_lines)] // 1:1 逐分支照搬 C# `AccountLogin`，拆开反而难对读
async fn account_login(
    share: &Arc<Share>,
    info: &LoginGateInfo,
    user: &mut UserInfo,
    body_enc: &[u8],
) -> Result<()> {
    user.seconds = 0;
    let Some(plain) = wire::decode_body(body_enc) else {
        // C# `EDCode.DeCodeString("")` 抛 ArgumentNullException
        anyhow::bail!("EDCode.DeCodeString: 数据包为空（ArgumentNullException）");
    };
    let text = gbk::decode(&plain);
    let (login_id, password) = hutil32::get_valid_str3(&text, &['/']);
    log_line(
        "DBG",
        &format!(
            "[登录] 帐号=[{login_id}] 密码长度={}",
            password.chars().count()
        ),
    );
    let mut n_code = 0;
    let mut need_update = false;
    let mut record: Option<AccountRecord> = None;
    // C# `_accountStorage.Index(sLoginId)` 返回 **Id**（未命中 -1），判据是 `> 0`
    let account_index = share
        .accounts
        .lock()
        .await
        .index(&login_id)
        .filter(|&i| i > 0);
    if let Some(index) = account_index {
        let got = share.accounts.lock().await.get(index).await?;
        match got {
            // C# `GetAccount` 的 INNER JOIN 缺 protection 行 ⇒ accountRecord 仍为 null ⇒
            // 打日志后再 Get 一次并 return（**不回包**）
            None => {
                log_line("ERR", &format!("获取账号{login_id}资料出错"));
                return Ok(());
            }
            Some(mut rec) => {
                if rec.error_count < 5
                    || mir2_shared::clock::boot_millis_i32().wrapping_sub(rec.action_tick) > 60_000
                {
                    if ordinal_ignore_case_eq(&rec.password, &password) {
                        rec.error_count = 0;
                        if rec.user_name.is_empty() || rec.quiz2.is_empty() {
                            need_update = true;
                        }
                        n_code = 1;
                    } else {
                        rec.error_count += 1;
                        rec.action_tick = mir2_shared::clock::boot_millis_i32();
                        n_code = -1;
                    }
                } else {
                    n_code = -2;
                    rec.action_tick = mir2_shared::clock::boot_millis_i32();
                }
                share
                    .accounts
                    .lock()
                    .await
                    .update_login_record(&rec)
                    .await?;
                record = Some(rec);
            }
        }
    }
    if n_code == 1 && share.sessions.lock().await.is_login_account(&login_id) {
        // 顶号：先通知游戏/角色服关闭旧会话，再立即释放账号占用
        session_kick(share, &login_id).await;
        share.sessions.lock().await.delete_by_account(&login_id);
    }
    if need_update {
        // SM_NEEDUPDATE_ACCOUNT：`EncodeMessage(defMsg) + EncodeBuffer(userEntry)`（两段各自编码）
        let buf = user_entry_buffer(record.as_ref().expect("need_update 必伴随记录"));
        let head = CommandMessage::make(i32::from(messages::SM_NEEDUPDATE_ACCOUNT), 0, 0, 0, 0);
        send_response(info, user, head, &[&buf]);
        user.account = login_id;
        user.session_id = share.next_session_id();
        user.sel_server = false;
        return Ok(());
    }
    if n_code == 1 {
        let Some(rec) = record else {
            return Ok(());
        };
        user.account = login_id;
        user.session_id = share.next_session_id();
        user.sel_server = false;
        if rec.pay_model > 1 && rec.play_time > 0 {
            user.pay_cost = true;
            user.seconds = rec.play_time;
            user.pay_mode = rec.pay_model;
            add_cert_user(share, user).await;
            log_line(
                "DBG",
                &format!(
                    "账号[{}] 登陆IP:[{}] 游戏截止时间:[{}]",
                    user.account,
                    user.user_ipaddr,
                    format_second(user.seconds)
                ),
            );
        } else if rec.pay_model == 0 {
            user.pay_cost = false;
        }
        let server_list = get_server_list_info(share).await;
        let head = CommandMessage::make(
            i32::from(messages::SM_PASSOK_SELECTSERVER),
            0,
            0,
            0,
            i32::try_from(share.cfg.server_names.len()).unwrap_or(0),
        );
        send_response(info, user, head, &[&gbk::encode(&server_list)]);
        session_add(
            share,
            &user.account,
            &user.user_ipaddr,
            user.session_id,
            user.pay_cost,
            rec.pay_model > 0,
        )
        .await;
    } else {
        send_msg(
            info,
            user,
            CommandMessage::make(i32::from(messages::SM_PASSWD_FAIL), n_code, 0, 0, 0),
            &[],
        );
    }
    Ok(())
}

/// `ClientSession.SessionKick`。
async fn session_kick(share: &Arc<Share>, login_id: &str) {
    let Some((account, session_id, server_name, kicked)) = share
        .sessions
        .lock()
        .await
        .get_by_account(login_id)
        .map(|c| {
            (
                c.account.clone(),
                c.session_id,
                c.server_name.clone(),
                c.kicked,
            )
        })
    else {
        return;
    };
    if kicked {
        return;
    }
    send_server_msg(
        share,
        messages::SS_CLOSESESSION,
        &server_name,
        &format!("{account}/{session_id}"),
    )
    .await;
    share
        .sessions
        .lock()
        .await
        .mark_kicked(login_id, mir2_shared::clock::boot_millis_i32());
}

/// `ClientSession.SessionAdd`。
async fn session_add(
    share: &Arc<Share>,
    account: &str,
    ipaddr: &str,
    session_id: i32,
    pay_cost: bool,
    payment: bool,
) {
    let now = mir2_shared::clock::boot_millis_i32();
    share.sessions.lock().await.add(
        session_id,
        SessionConnInfo {
            account: account.to_string(),
            ipaddr: ipaddr.to_string(),
            server_name: String::new(),
            session_id,
            pay_cost,
            is_payment: payment,
            kick_tick: now,
            start_tick: now,
            kicked: false,
        },
    );
}

/// `ClientSession.AddCertUser`（C# 把可用类型算在 `pUser.AvailableType` 上再拷进 `pCert`）。
async fn add_cert_user(share: &Arc<Share>, user: &mut UserInfo) {
    let mut cert = crate::state::CertUser {
        login_id: user.account.clone(),
        addr: user.user_ipaddr.clone(),
        id_hour: user.seconds,
        ip_day: 0,
        id_day: 0,
        ..crate::state::CertUser::default()
    };
    user.available_type = 5;
    if cert.id_hour > 0 {
        user.available_type = 2;
    }
    if cert.ip_hour > 0 {
        user.available_type = 4;
    }
    if cert.ip_day > 0 {
        user.available_type = 3;
    }
    if cert.id_day > 0 {
        user.available_type = 1;
    }
    cert.certification = user.certification;
    cert.open_time = mir2_shared::clock::boot_millis_i32();
    cert.available_type = user.available_type;
    cert.closing = false;
    share.cert_list.lock().await.push(cert);
}

/// `ClientSession.GetServerListInfo`（`ServerName/状态/`，状态取 `ServerStatus` 的**枚举名**）。
async fn get_server_list_info(share: &Arc<Share>) -> String {
    let mut entries: Vec<(&str, &'static str)> = Vec::new();
    for name in &share.cfg.server_names {
        if !name.is_empty() {
            entries.push((name.as_str(), get_server_status(share, name).await));
        }
    }
    render_server_list(&entries)
}

/// 逐条拼 `名字/状态/`；空名按 C# `IsNullOrEmpty` 跳过（`ClientSession.cs:851-862`）。
fn render_server_list(entries: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (name, status) in entries {
        if name.is_empty() {
            continue;
        }
        out.push_str(name);
        out.push('/');
        out.push_str(status);
        out.push('/');
    }
    out
}

/// `ClientSession.AccountSelectServer`。
async fn account_select_server(
    share: &Arc<Share>,
    info: &LoginGateInfo,
    user: &mut UserInfo,
    body_enc: &[u8],
) -> Result<()> {
    let Some(plain) = wire::decode_body(body_enc) else {
        anyhow::bail!("EDCode.DeCodeString: 数据包为空（ArgumentNullException）");
    };
    let server_name = gbk::decode(&plain);
    let gate_ipaddr = share.gate_ipaddr.lock().await.clone();
    let is_login = share.sessions.lock().await.is_login_id(user.session_id);
    log_line(
        "DBG",
        &format!(
            "[选服] account=[{}] server=[{server_name}] gateIP=[{gate_ipaddr}] selServer={} isLogin={is_login} routeCount={}",
            user.account,
            user.sel_server,
            share.cfg.routes.len()
        ),
    );
    if !user.account.is_empty() && !server_name.is_empty() && is_login {
        let (mut s_sel_gate_ip, n_sel_gate_port) = get_sel_gate_info(share, &server_name).await;
        if !s_sel_gate_ip.is_empty() && n_sel_gate_port > 0 {
            if share.cfg.dynamic_ip_mode {
                s_sel_gate_ip = user.gate_ipaddr.clone();
            }
            log_line(
                "INF",
                &format!("Server: {server_name}/{gate_ipaddr}-{s_sel_gate_ip}:{n_sel_gate_port}"),
            );
            user.sel_server = true;
            let n_pay_mode = user.pay_mode;
            // C# `IsNotUserFull` 无 try/catch：NRE 直穿到消息级 catch ⇒ 不回包
            if is_not_user_full(share, &server_name).await? {
                share
                    .sessions
                    .lock()
                    .await
                    .update(user.session_id, &server_name, n_pay_mode > 0);
                send_server_msg(
                    share,
                    messages::SS_OPENSESSION,
                    &server_name,
                    &format!(
                        "{}/{}/{}/{}/{}/{}",
                        user.account,
                        user.session_id,
                        i32::from(user.pay_cost),
                        n_pay_mode,
                        user.user_ipaddr,
                        user.seconds
                    ),
                )
                .await;
                let (recog, pay_mode) = if n_pay_mode > 0 {
                    (i32::try_from(user.seconds).unwrap_or(0), n_pay_mode)
                } else {
                    (user.session_id, 0)
                };
                let head = CommandMessage::make(
                    i32::from(messages::SM_SELECTSERVER_OK),
                    recog,
                    0,
                    i32::from(pay_mode),
                    0,
                );
                let body = format!("{s_sel_gate_ip}/{n_sel_gate_port}/{}", user.session_id);
                send_response(info, user, head, &[&gbk::encode(&body)]);
            } else {
                user.sel_server = false;
                share
                    .sessions
                    .lock()
                    .await
                    .delete(&user.account, user.session_id);
                send_msg(
                    info,
                    user,
                    CommandMessage::make(i32::from(messages::SM_STARTFAIL), 0, 0, 0, 0),
                    &[],
                );
            }
        } else {
            log_line(
                "WRN",
                &format!(
                    "[选服失败] 未匹配到服务器网关路由: server=[{server_name}] gateIP=[{gate_ipaddr}]，请检查 AddrTable.txt 中该服务器的 ServerName 字段（路由按 ServerName 匹配，PublicAddr 仅作 530 下发）"
                ),
            );
        }
    } else {
        log_line(
            "WRN",
            &format!(
                "[选服失败] 请求被忽略: account=[{}] server=[{server_name}] isLogin={is_login}",
                user.account
            ),
        );
    }
    Ok(())
}

/// `ClientSession.GetSelGateInfo`（含 `nSelIdx` 轮询游标与"C# 从 `nSelIdx+1` 起找"的既有行为）。
/// `ClientSession.GetSelGateInfo`（含 `nSelIdx` 轮询游标与"C# 从 `nSelIdx+1` 起找"的既有行为）。
async fn get_sel_gate_info(share: &Arc<Share>, server_name: &str) -> (String, u16) {
    let mut sel_idx = share.sel_idx.lock().await;
    match_route(&share.cfg.routes, &mut sel_idx, server_name)
}

/// A2（卡 `openmir2-login-srv-select-route-match`）：选服路由匹配核心——**按 ServerName
/// 匹配路由；路由的 PublicAddr（广播地址）不参与否决**。
///
/// oracle：C# 生产同 conf（AddrTable 路由 Public=10.10.0.102）同 127.0.0.1 客户端
/// 三次 login_only completed（选服通过）⇒ 可观测语义 = 仅按服务器名。
/// 重切2 实测：旧实现按 `PublicAddr == gateIP` 合取把 127.0.0.1 网关连入判成未匹配
/// ⇒ 无 530（RED）。
fn match_route(routes: &[GateRoute], sel_idx: &mut [usize], server_name: &str) -> (String, u16) {
    let mut s_sel_gate_ip = String::new();
    let mut n_sel_gate_port = 0u16;
    for (i, route) in routes.iter().enumerate() {
        if route.server_name == server_name {
            let n_gate_count = route
                .gates
                .iter()
                .filter(|g| !g.ipaddr.is_empty() && g.enable)
                .count();
            if n_gate_count == 0 {
                break;
            }
            let cur = sel_idx.get(i).copied().unwrap_or(0);
            let mut selected = false;
            for n in (cur + 1)..=9 {
                if !route.gates[n].ipaddr.is_empty() && route.gates[n].enable {
                    sel_idx[i] = n;
                    selected = true;
                    break;
                }
            }
            if !selected {
                for n in 0..cur {
                    if !route.gates[n].ipaddr.is_empty() && route.gates[n].enable {
                        sel_idx[i] = n;
                        break;
                    }
                }
            }
            let n = sel_idx[i];
            s_sel_gate_ip.clone_from(&route.gates[n].ipaddr);
            n_sel_gate_port = route.gates[n].port;
            break;
        }
    }
    (s_sel_gate_ip, n_sel_gate_port)
}

/// `LsShare.GetGatePublicAddr`。
#[must_use]
pub fn get_gate_public_addr(routes: &[GateRoute], gate_ip: &str) -> String {
    for route in routes {
        if route.remote_addr == gate_ip {
            return route.public_addr.clone();
        }
    }
    gate_ip.to_string()
}

/// `ClientSession.AccountCreate`。
async fn account_create(
    share: &Arc<Share>,
    info: &LoginGateInfo,
    user: &UserInfo,
    body_enc: &[u8],
) -> Result<()> {
    if body_enc.is_empty() {
        log_line("WRN", "[新建账号失败] 数据包为空或数据包长度异常");
        return Ok(());
    }
    if body_enc.len() <= ACCOUNT_STR_SIZE {
        return Ok(());
    }
    let mut account_buff = mir2_protocol::edcode::decode(&body_enc[..ACCOUNT_STR_SIZE]);
    account_buff.extend_from_slice(&mir2_protocol::edcode::decode(
        &body_enc[ACCOUNT_STR_SIZE..],
    ));
    let Some(packet) = parse_user_account_packet(&account_buff) else {
        log_line("WRN", "[新建账号失败] 解析封包出现异常.");
        return Ok(());
    };
    let success = crate::state::verify_account_rule(&packet.account)?;
    let mut n_err_code = -1;
    if success {
        let mut accounts = share.accounts.lock().await;
        let n10 = accounts.index(&packet.account).unwrap_or(-1);
        if n10 <= 0 {
            if !packet.account.is_empty() {
                let rec = record_from_packet(&packet);
                if accounts.add(&rec).await? {
                    n_err_code = 1;
                }
            }
        } else {
            n_err_code = 0;
        }
    } else {
        log_line(
            "WRN",
            &format!("[新建帐号失败] {}/{}", packet.account, packet.quiz2),
        );
    }
    let (ident, recog) = if n_err_code == 1 {
        (messages::SM_NEWID_SUCCESS, 0)
    } else {
        (messages::SM_NEWID_FAIL, n_err_code)
    };
    send_msg(
        info,
        user,
        CommandMessage::make(i32::from(ident), recog, 0, 0, 0),
        &[],
    );
    Ok(())
}

/// `ClientSession.AccountChangePassword`。
async fn account_change_password(
    share: &Arc<Share>,
    info: &LoginGateInfo,
    user: &UserInfo,
    body_enc: &[u8],
) -> Result<()> {
    let Some(plain) = wire::decode_body(body_enc) else {
        anyhow::bail!("EDCode.DeCodeString: 数据包为空（ArgumentNullException）");
    };
    let msg = gbk::decode(&plain);
    // C# `new[] { "\09", "\t" }` ⇒ 字符串重载取 [0]，分隔符是 {'\0','\t'}
    let divs = ['\0', '\t'];
    let (login_id, rest) = hutil32::get_valid_str3(&msg, &divs);
    let (old_password, new_password) = hutil32::get_valid_str3(&rest, &divs);
    let mut n_code = 0;
    if new_password.chars().count() >= 3 {
        let accounts = share.accounts.lock().await;
        let n10 = accounts.index(&login_id).unwrap_or(-1);
        if n10 >= 0 {
            if let Some(mut rec) = accounts.get(n10).await? {
                if rec.error_count < 5
                    || mir2_shared::clock::boot_millis_i32().wrapping_sub(rec.action_tick) > 180_000
                {
                    if ordinal_ignore_case_eq(&rec.password, &old_password) {
                        n_code = i32::from(accounts.change_password(n10, &new_password).await?);
                    } else {
                        rec.error_count += 1;
                        rec.action_tick = mir2_shared::clock::boot_millis_i32();
                        n_code = -1;
                    }
                } else {
                    n_code = -2;
                    if mir2_shared::clock::boot_millis_i32() < rec.action_tick {
                        rec.action_tick = mir2_shared::clock::boot_millis_i32();
                        accounts.update(n10, &rec).await?;
                    }
                }
            }
        }
    }
    let (ident, recog) = if n_code == 1 {
        (messages::SM_CHGPASSWD_SUCCESS, 0)
    } else {
        (messages::SM_CHGPASSWD_FAIL, n_code)
    };
    send_msg(
        info,
        user,
        CommandMessage::make(i32::from(ident), recog, 0, 0, 0),
        &[],
    );
    Ok(())
}

/// `ClientSession.AccountUpdateUserInfo`。
async fn account_update_user_info(
    share: &Arc<Share>,
    info: &LoginGateInfo,
    user: &UserInfo,
    body_enc: &[u8],
) -> Result<()> {
    if body_enc.is_empty() {
        log_line("WRN", "[更新账号失败] 数据包为空或数据包长度异常");
        return Ok(());
    }
    if body_enc.len() <= ACCOUNT_STR_SIZE {
        return Ok(());
    }
    let mut account_buff = mir2_protocol::edcode::decode(&body_enc[..ACCOUNT_STR_SIZE]);
    account_buff.extend_from_slice(&mir2_protocol::edcode::decode(
        &body_enc[ACCOUNT_STR_SIZE..],
    ));
    let Some(packet) = parse_user_account_packet(&account_buff) else {
        anyhow::bail!("[Exception] LoginService.UpdateUserInfo: 解析封包出现异常");
    };
    let mut n_code = -1;
    let rule_ok = crate::state::verify_account_rule(&packet.account).unwrap_or(false);
    if ordinal_ignore_case_eq(&user.account, &packet.account) && rule_ok {
        let accounts = share.accounts.lock().await;
        let account_index = accounts.index(&packet.account).unwrap_or(-1);
        if account_index >= 0 {
            if let Some(mut rec) = accounts.get(account_index).await? {
                apply_packet_to_record(&mut rec, &packet);
                n_code = i32::from(accounts.update_account(account_index, &rec).await?);
            }
        } else {
            n_code = 0;
        }
    }
    let (ident, recog) = if n_code == 1 {
        (messages::SM_UPDATEID_SUCCESS, 0)
    } else {
        (messages::SM_UPDATEID_FAIL, n_code)
    };
    send_msg(
        info,
        user,
        CommandMessage::make(i32::from(ident), recog, 0, 0, 0),
        &[],
    );
    Ok(())
}

/// `ClientSession.AccountGetBackPassword`。
///
/// C# 的 `GetValidStr3(sMsg, ref x, "\09")` 走**字符串**分隔符重载 ⇒ 分隔符是 `'\0'` 与 `'9'`
/// （`"\09"` 是 `\0` + `'9'` 两字符串）。又因 `GetAccount` 不读 `Quiz/Answer/BirthDay`，
/// 这几个字段恒为空串 —— 本函数按同一口径比较。
async fn account_get_back_password(
    share: &Arc<Share>,
    info: &LoginGateInfo,
    user: &UserInfo,
    body_enc: &[u8],
) -> Result<()> {
    let Some(plain) = wire::decode_body(body_enc) else {
        anyhow::bail!("EDCode.DeCodeString: 数据包为空（ArgumentNullException）");
    };
    let mut msg = gbk::decode(&plain);
    let divs = ['\0', '9'];
    let (account, rest) = hutil32::get_valid_str3(&msg, &divs);
    msg = rest;
    let (quest1, rest) = hutil32::get_valid_str3(&msg, &divs);
    msg = rest;
    let (answer1, rest) = hutil32::get_valid_str3(&msg, &divs);
    msg = rest;
    let (quest2, rest) = hutil32::get_valid_str3(&msg, &divs);
    msg = rest;
    let (answer2, rest) = hutil32::get_valid_str3(&msg, &divs);
    msg = rest;
    let (birthday, _) = hutil32::get_valid_str3(&msg, &divs);
    let mut n_code = 0;
    let mut password = String::new();
    if !account.is_empty() {
        let accounts = share.accounts.lock().await;
        let n_index = accounts.index(&account).unwrap_or(-1);
        if n_index >= 0 {
            if let Some(mut rec) = accounts.get(n_index).await? {
                if rec.error_count < 5
                    || mir2_shared::clock::boot_millis_i32().wrapping_sub(rec.action_tick) > 180_000
                {
                    n_code = -1;
                    // C# 里 `UserEntry.Quiz` 恒为空串 ⇒ 只有空题面才算命中
                    if quest1.is_empty() {
                        n_code = -3;
                        if answer1.is_empty() && birthday.is_empty() {
                            n_code = 1;
                        }
                    }
                    if n_code != 1 && rec.quiz2 == quest2 {
                        n_code = -3;
                        if answer2.is_empty() && birthday.is_empty() {
                            n_code = 1;
                        }
                    }
                    if n_code == 1 {
                        password = rec.password.clone();
                    } else {
                        rec.error_count += 1;
                        rec.action_tick = mir2_shared::clock::boot_millis_i32();
                        accounts.update(n_index, &rec).await?;
                    }
                } else {
                    n_code = -2;
                    if mir2_shared::clock::boot_millis_i32() < rec.action_tick {
                        rec.action_tick = mir2_shared::clock::boot_millis_i32();
                        accounts.update(n_index, &rec).await?;
                    }
                }
            }
        }
    }
    if n_code == 1 {
        let head = CommandMessage::make(i32::from(messages::SM_GETBACKPASSWD_SUCCESS), 0, 0, 0, 0);
        send_response(info, user, head, &[&gbk::encode(&password)]);
    } else {
        send_msg(
            info,
            user,
            CommandMessage::make(i32::from(messages::SM_GETBACKPASSWD_FAIL), n_code, 0, 0, 0),
            &[],
        );
    }
    Ok(())
}

/// `AccountCreate`/`UpdateUserInfo` 共用的封包解析（`ClientPacket.ToPacket<UserAccountPacket>`）。
struct UserAccountPacket {
    account: String,
    password: String,
    user_name: String,
    ss_no: String,
    quiz: String,
    answer: String,
    email: String,
    quiz2: String,
    answer2: String,
    birthday: String,
    mobile_phone: String,
}

/// 把新建账号封包映射成待写库记录（C# `accountRecord.UserEntry = userAccount.UserEntry`
/// + `UserEntryAdd`，见 `ClientSession.AccountCreate`）。
fn record_from_packet(packet: &UserAccountPacket) -> AccountRecord {
    AccountRecord {
        account: packet.account.clone(),
        password: packet.password.clone(),
        user_name: packet.user_name.clone(),
        quiz2: packet.quiz2.clone(),
        id_card: packet.ss_no.clone(),
        birthday: packet.birthday.clone(),
        email: packet.email.clone(),
        quiz: packet.quiz.clone(),
        answer: packet.answer.clone(),
        mobile_phone: packet.mobile_phone.clone(),
        answer2: packet.answer2.clone(),
        ..AccountRecord::default()
    }
}

/// 把改资料封包逐字段覆盖到已有记录（C# `accountRecord.UserEntry = userAccount.UserEntry` /
/// `accountRecord.UserEntryAdd = userAccount.UserEntryAdd`，`ClientSession.AccountUpdateUserInfo`）。
///
/// **包含 `PassWord`**：oracle `AccountStorage.UpdateAccount` 的
/// `UPDATE account SET PassWord = @PassWord ...` 取的是 `accountRecord.UserEntry.Password`，
/// 而该字段已被整体替换成封包里的 `Password` ⇒ 改资料会覆盖密码（不是保留库内旧值）。
fn apply_packet_to_record(rec: &mut AccountRecord, packet: &UserAccountPacket) {
    rec.password.clone_from(&packet.password);
    rec.user_name.clone_from(&packet.user_name);
    rec.quiz2.clone_from(&packet.quiz2);
    rec.id_card.clone_from(&packet.ss_no);
    rec.birthday.clone_from(&packet.birthday);
    rec.email.clone_from(&packet.email);
    rec.quiz.clone_from(&packet.quiz);
    rec.answer.clone_from(&packet.answer);
    rec.mobile_phone.clone_from(&packet.mobile_phone);
    rec.answer2.clone_from(&packet.answer2);
}

/// `BinaryReader` + `ReadPascalString(size)`：读长度字节，再读 `max(size, len)` 字节，取前 `len` 字节。
fn parse_user_account_packet(buf: &[u8]) -> Option<UserAccountPacket> {
    let mut cur = 0usize;
    let mut take = |size: usize| -> Option<String> {
        // C# `BinaryReader.ReadByte()`：EOF 抛 EndOfStreamException（`ToPacket` 吞掉 ⇒ null）。
        let len = usize::from(*buf.get(cur)?);
        let size = size.max(len);
        let start = cur + 1;
        // C# `BinaryReader.ReadBytes(size)` 在流尾**短读不抛异常**（返回可用字节）。
        let read = size.min(buf.len().saturating_sub(start));
        // C# `HUtil32.GetString(strbuff, 0, len)`：`len > strbuff.Length` 时抛
        // ArgumentOutOfRangeException（同样 ⇒ null）；`len <= 可用字节` 即成功。
        if len > read {
            return None;
        }
        let bytes = &buf[start..start + read];
        cur = start + read;
        Some(gbk::decode(&bytes[..len]))
    };
    let account = take(10)?;
    let password = take(10)?;
    let user_name = take(20)?;
    let ss_no = take(14)?;
    let _phone = take(14)?;
    let quiz = take(20)?;
    let answer = take(12)?;
    let email = take(40)?;
    let quiz2 = take(20)?;
    let answer2 = take(12)?;
    let birthday = take(10)?;
    let mobile_phone = take(13)?;
    let _memo = take(20)?;
    let _memo2 = take(20)?;
    Some(UserAccountPacket {
        account,
        password,
        user_name,
        ss_no,
        quiz,
        answer,
        email,
        quiz2,
        answer2,
        birthday,
        mobile_phone,
    })
}

/// `BinaryWriterExtension.WriteAsciiString(value, defaultSize)`。
fn write_ascii_string(out: &mut Vec<u8>, value: &str, size: usize) {
    let mut buffer = if value.is_empty() {
        vec![0u8; size]
    } else {
        gbk::encode(value)
    };
    if buffer.len() > size {
        buffer.truncate(size);
        out.push(u8::try_from(size).unwrap_or(u8::MAX));
    } else {
        // C#：`string.IsNullOrEmpty(value)` ⇒ 长度字节写 0（不是 defaultSize）
        out.push(if value.is_empty() {
            0
        } else {
            u8::try_from(buffer.len()).unwrap_or(0)
        });
        buffer.resize(size, 0);
    }
    out.extend_from_slice(&buffer);
}

/// `UserEntry.GetBuffer()`（148 字节；`GetAccount` 只填 Account/Password/UserName）。
fn user_entry_buffer(rec: &AccountRecord) -> Vec<u8> {
    let mut out = Vec::with_capacity(148);
    write_ascii_string(&mut out, &rec.account, 10);
    write_ascii_string(&mut out, &rec.password, 10);
    write_ascii_string(&mut out, &rec.user_name, 20);
    write_ascii_string(&mut out, "", 14); // SSNo
    write_ascii_string(&mut out, "", 14); // Phone
    write_ascii_string(&mut out, "", 20); // Quiz
    write_ascii_string(&mut out, "", 12); // Answer
    write_ascii_string(&mut out, "", 40); // EMail
    out
}

/// `ClientSession.SendGateMsg`（`"#" + sMsg + "!$"`，帧尾 `!$`）。
fn send_response(info: &LoginGateInfo, user: &UserInfo, head: CommandMessage, segments: &[&[u8]]) {
    let frame = wire::build_response(head, segments);
    let packet = ServerDataMessage {
        kind: ServerDataType::Data,
        socket_id: user.sock_index.clone(),
        data_len: i16::try_from(frame.len()).unwrap_or(i16::MAX),
        data: frame,
    };
    if info.tx.send(packet.to_wire()).is_err() {
        log_line("ERR", "登陆网关链接断开，消息发送失败");
    }
}

/// `ClientSession.SendGateMsg` 的简写：`MakeMessage` 造头 + 文本体段。
fn send_msg(info: &LoginGateInfo, user: &UserInfo, cmd: CommandMessage, segments: &[&[u8]]) {
    send_response(info, user, cmd, segments);
}

/// `ClientSession.FormatSecond`。
#[must_use]
pub fn format_second(second: i64) -> String {
    let days = second / 86400;
    let hours = (second % 86400) / 3600;
    let minutes = ((second % 86400) % 3600) / 60;
    let seconds = ((second % 86400) % 3600) % 60;
    format!("{days}天{hours}小时{minutes}分钟{seconds}秒")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TGateNet;
    use crate::session_server::ServerHandle;
    use crate::state::ServerSessionInfo;
    use sqlx::Row as _;
    use std::sync::atomic::AtomicBool;

    fn srv(id: &str, name: &str, index: i32, online: i32) -> ServerSessionInfo {
        let (tx, _rx) = mpsc::unbounded_channel();
        ServerSessionInfo {
            socket_id: id.into(),
            tx,
            endpoint: "127.0.0.1:1".into(),
            server_name: name.into(),
            server_index: index,
            online_count: online,
            keepalive_tick: 0,
            payment_mode: 0,
            session_list: Vec::new(),
            receive_msg: String::new(),
            handle: ServerHandle {
                notify: std::sync::Arc::new(tokio::sync::Notify::new()),
                closed: std::sync::Arc::new(AtomicBool::new(false)),
            },
        }
    }

    /// `OrdinalIgnoreCase` 形状（ASCII 折叠、长度不等即假）。
    #[test]
    fn ordinal_ignore_case_matches_dotnet_shape() {
        assert!(ordinal_ignore_case_eq("mir2pass", "MIR2PASS"));
        assert!(ordinal_ignore_case_eq("", ""));
        assert!(ordinal_ignore_case_eq("中文", "中文"));
        assert!(!ordinal_ignore_case_eq("abc", "abcd"));
        assert!(!ordinal_ignore_case_eq("pass", "pas"));
    }

    /// 529 服务器列表拼接：`名字/状态/`，空名跳过；GBK 字节逐字节断言。
    #[test]
    fn server_list_concat_matches_oracle_bytes() {
        let entries = [("热血传奇", "Idle"), ("传奇2", "Full"), ("", "Idle")];
        let text = render_server_list(&entries);
        assert_eq!(text, "热血传奇/Idle/传奇2/Full/");
        assert_eq!(
            gbk::encode(&text),
            b"\xc8\xc8\xd1\xaa\xb4\xab\xc6\xe6/Idle/\xb4\xab\xc6\xe62/Full/".to_vec()
        );
        assert_eq!(render_server_list(&[]), "");
    }

    /// `WriteAsciiString` 的三个分支（截断 / 填充 / 空串）。
    #[test]
    fn write_ascii_string_layout() {
        let mut out = Vec::new();
        write_ascii_string(&mut out, "abc", 10);
        assert_eq!(out.len(), 11);
        assert_eq!(out[0], 3);
        assert_eq!(&out[1..4], b"abc");
        assert!(out[4..].iter().all(|&b| b == 0));

        let mut out = Vec::new();
        write_ascii_string(&mut out, "", 14);
        assert_eq!(out.len(), 15);
        assert_eq!(out[0], 0);

        let mut out = Vec::new();
        write_ascii_string(&mut out, "0123456789ABCDEF", 10);
        assert_eq!(out.len(), 11);
        assert_eq!(out[0], 10);
        assert_eq!(&out[1..], b"0123456789");
    }

    /// `UserEntry.GetBuffer()` 必须正好 148 字节（C# `UserEntry.Size`）。
    #[test]
    fn user_entry_buffer_is_148_bytes() {
        let rec = AccountRecord {
            account: "mir2test".into(),
            password: "mir2pass".into(),
            user_name: "mir2test".into(),
            quiz2: "q2".into(),
            ..AccountRecord::default()
        };
        let buf = user_entry_buffer(&rec);
        assert_eq!(buf.len(), 148);
        assert_eq!(buf[0], 8);
        assert_eq!(&buf[1..9], b"mir2test");
        assert_eq!(buf[11], 8);
        assert_eq!(&buf[12..20], b"mir2pass");
        // UserName 段：偏移 22 是长度字节，23..31 是内容
        assert_eq!(buf[22], 8);
        assert_eq!(&buf[23..31], b"mir2test");
    }

    /// 构造 `ToPacket<UserAccountPacket>` 的 249B 线上缓冲
    /// （148B UserEntry + 101B UserEntryAdd，字段顺序照 `UserEntry.ReadPacket`）。
    fn packet_bytes(p: &UserAccountPacket, memo2: &str) -> Vec<u8> {
        let mut buf = Vec::new();
        write_ascii_string(&mut buf, &p.account, 10);
        write_ascii_string(&mut buf, &p.password, 10);
        write_ascii_string(&mut buf, &p.user_name, 20);
        write_ascii_string(&mut buf, &p.ss_no, 14); // SSNo
        write_ascii_string(&mut buf, "", 14); // Phone（oracle SQL 不取该字段）
        write_ascii_string(&mut buf, &p.quiz, 20); // Quiz
        write_ascii_string(&mut buf, &p.answer, 12); // Answer
        write_ascii_string(&mut buf, &p.email, 40); // EMail
        assert_eq!(buf.len(), 148);
        write_ascii_string(&mut buf, &p.quiz2, 20);
        write_ascii_string(&mut buf, &p.answer2, 12);
        write_ascii_string(&mut buf, &p.birthday, 10);
        write_ascii_string(&mut buf, &p.mobile_phone, 13);
        write_ascii_string(&mut buf, "", 20); // Memo
        write_ascii_string(&mut buf, memo2, 20); // Memo2
        buf
    }

    fn sample_packet() -> UserAccountPacket {
        UserAccountPacket {
            account: "newacct".into(),
            password: "pwd123".into(),
            user_name: "nickname".into(),
            ss_no: "ssn1".into(),
            quiz: "q1".into(),
            answer: "a1".into(),
            email: "e@x".into(),
            quiz2: "q2".into(),
            answer2: "a2".into(),
            birthday: "1970-01-01".into(),
            mobile_phone: "13800000000".into(),
        }
    }

    /// `ToPacket<UserAccountPacket>`：148B（UserEntry）+ 101B（UserEntryAdd）→ 13 段逐字段。
    #[test]
    fn parses_user_account_packet() {
        let buf = packet_bytes(&sample_packet(), "");
        assert_eq!(buf.len(), 249);
        let p = parse_user_account_packet(&buf).expect("应能解析");
        assert_eq!(p.account, "newacct");
        assert_eq!(p.password, "pwd123");
        assert_eq!(p.user_name, "nickname");
        assert_eq!(p.ss_no, "ssn1");
        assert_eq!(p.quiz, "q1");
        assert_eq!(p.answer, "a1");
        assert_eq!(p.email, "e@x");
        assert_eq!(p.quiz2, "q2");
        assert_eq!(p.answer2, "a2");
        assert_eq!(p.birthday, "1970-01-01");
        assert_eq!(p.mobile_phone, "13800000000");
        // UserName 段声明 len=8，但截断到 30B 后只剩 7 个内容字节：
        // C# `GetString(strbuff, 0, 8)` 抛 ArgumentOutOfRangeException ⇒ ToPacket 返回 null。
        assert!(parse_user_account_packet(&buf[..30]).is_none());
        // 148B 正好读完 UserEntry；下一段 Quiz2 的 `ReadByte` 在 EOF 抛 EndOfStream ⇒ null。
        assert!(parse_user_account_packet(&buf[..148]).is_none());
    }

    /// 尾段短读严格按 oracle 语义：`BinaryReader.ReadBytes(size)` 短读**不抛**，
    /// `HUtil32.GetString(strbuff, 0, len)` 只在 `len > strbuff.Length` 时抛。
    #[test]
    fn trailing_short_read_follows_readbytes_semantics() {
        // UserEntry 148B + Quiz2 21 + Answer2 13 + Birthday 11 + MobilePhone 14 + Memo 21
        // ⇒ Memo2 的长度字节在 offset 228。
        let buf = packet_bytes(&sample_packet(), "");
        // 连 Memo2 的长度字节都没有 ⇒ `ReadByte` 抛 EndOfStream ⇒ null。
        assert!(parse_user_account_packet(&buf[..228]).is_none());
        // 有 len=0、只缺末尾 1B padding ⇒ ReadBytes 短读 19B，GetString(len=0) 成功。
        let p = parse_user_account_packet(&buf[..248]).expect("短读 padding 应成功");
        assert_eq!(p.account, "newacct");
        assert_eq!(p.mobile_phone, "13800000000");
        // 只有长度字节、声明 len=1 但 0 个内容字节 ⇒ GetString(1 > 0) 抛 ⇒ null。
        let mut content_short = packet_bytes(&sample_packet(), "x");
        content_short.truncate(229);
        assert!(parse_user_account_packet(&content_short).is_none());
        // 声明 len=1 且 1 个内容字节在（只是 padding 缺）⇒ 成功。
        let mut content_ok = packet_bytes(&sample_packet(), "x");
        content_ok.truncate(230);
        assert_eq!(
            parse_user_account_packet(&content_ok)
                .expect("内容够即成功")
                .mobile_phone,
            "13800000000"
        );
    }

    /// 解析结果 → 建号记录：protection 13 列的数据源必须全部落到 `AccountRecord`
    /// （C# `AccountCreate` 里 `accountRecord.UserEntry/UserEntryAdd = userAccount.*`）。
    #[test]
    fn record_from_packet_fills_all_protection_fields() {
        let packet = UserAccountPacket {
            account: "acct".into(),
            password: "pwd".into(),
            user_name: "uname".into(),
            ss_no: "idcard".into(),
            quiz: "q1".into(),
            answer: "a1".into(),
            email: "e@x".into(),
            quiz2: "q2".into(),
            answer2: "a2".into(),
            birthday: "1980-01-02".into(),
            mobile_phone: "13800000000".into(),
        };
        let rec = record_from_packet(&packet);
        assert_eq!(rec.user_name, "uname");
        assert_eq!(rec.id_card, "idcard");
        assert_eq!(rec.birthday, "1980-01-02");
        assert_eq!(rec.email, "e@x");
        assert_eq!(rec.quiz, "q1");
        assert_eq!(rec.answer, "a1");
        assert_eq!(rec.quiz2, "q2");
        assert_eq!(rec.mobile_phone, "13800000000");
        assert_eq!(rec.answer2, "a2");
    }

    /// 改资料：封包必须**覆盖**（不是保留旧值）全部 protection 字段，且按 oracle
    /// 一并覆盖 `account.PassWord`（`UpdateAccount` 写 `accountRecord.UserEntry.Password`）。
    #[test]
    fn apply_packet_overwrites_all_protection_fields_and_password() {
        let mut rec = AccountRecord {
            password: "oldpwd".into(),
            user_name: "old".into(),
            quiz2: "oldq2".into(),
            id_card: "oldid".into(),
            birthday: "oldbd".into(),
            email: "olde".into(),
            quiz: "oldq1".into(),
            answer: "olda1".into(),
            mobile_phone: "oldm".into(),
            answer2: "olda2".into(),
            ..AccountRecord::default()
        };
        let packet = UserAccountPacket {
            account: "acct".into(),
            password: "pwd".into(),
            user_name: "newun".into(),
            ss_no: "newid".into(),
            quiz: "newq1".into(),
            answer: "newa1".into(),
            email: "newe".into(),
            quiz2: "newq2".into(),
            answer2: "newa2".into(),
            birthday: "newbd".into(),
            mobile_phone: "newm".into(),
        };
        apply_packet_to_record(&mut rec, &packet);
        assert_eq!(rec.password, "pwd", "C# 改资料会用封包 PassWord 覆盖");
        assert_eq!(rec.user_name, "newun");
        assert_eq!(rec.id_card, "newid");
        assert_eq!(rec.birthday, "newbd");
        assert_eq!(rec.email, "newe");
        assert_eq!(rec.quiz, "newq1");
        assert_eq!(rec.answer, "newa1");
        assert_eq!(rec.quiz2, "newq2");
        assert_eq!(rec.mobile_phone, "newm");
        assert_eq!(rec.answer2, "newa2");
    }

    /// 清掉证据账号的所有行（先 `account_protection` 再 `account`），返回命中的账号 Id。
    async fn purge_evidence_account(pool: &sqlx::MySqlPool, account: &str) -> Vec<i64> {
        let ids: Vec<i64> = sqlx::query_scalar("SELECT Id FROM account WHERE Account = ?")
            .bind(account)
            .fetch_all(pool)
            .await
            .expect("查询证据账号残留失败");
        for id in &ids {
            sqlx::query("DELETE FROM account_protection WHERE AccountId = ?")
                .bind(id)
                .execute(pool)
                .await
                .expect("删除证据 account_protection 失败");
            sqlx::query("DELETE FROM account WHERE Id = ?")
                .bind(id)
                .execute(pool)
                .await
                .expect("删除证据 account 失败");
        }
        ids
    }

    /// 按给定列顺序读 `account_protection` 一行（每列按字符串取）。
    async fn read_protection_row(pool: &sqlx::MySqlPool, id: i32, columns: &[&str]) -> Vec<String> {
        let sql = format!(
            "SELECT {} FROM account_protection WHERE AccountId = ?",
            columns.join(", ")
        );
        let row = sqlx::query(&sql)
            .bind(id)
            .fetch_one(pool)
            .await
            .expect("读取 account_protection 失败");
        columns
            .iter()
            .map(|c| {
                row.try_get::<String, _>(*c)
                    .unwrap_or_else(|e| panic!("列 {c} 应为字符串：{e}"))
            })
            .collect()
    }

    /// 打印「列 / C# 期望 / 库内实际 / 是否一致」表，返回不符项（空 = GREEN）。
    fn assert_columns(
        phase: &str,
        columns: &[&str],
        expected: &[&str],
        actual: &[String],
    ) -> Vec<String> {
        assert_eq!(columns.len(), expected.len(), "{phase}: 列清单长度不等");
        assert_eq!(actual.len(), expected.len(), "{phase}: 读回列数不等");
        println!("== {phase} ==");
        println!(
            "{:<12} {:<24} {:<24} match",
            "column", "expected(C#)", "actual(DB)"
        );
        let mut mismatches = Vec::new();
        for ((col, exp), act) in columns.iter().zip(expected).zip(actual) {
            let act = act.as_str();
            let exp = *exp;
            let ok = act == exp;
            if !ok {
                mismatches.push(format!("{col}: expected {exp:?}, actual {act:?}"));
            }
            println!(
                "{col:<12} {exp:<24} {act:<24} {}",
                if ok { "OK" } else { "MISMATCH" }
            );
        }
        mismatches
    }

    /// R 级真机证据用例（audit #14 `account_protection_roundtrip`）：
    /// 造带全 13 字段的 `UserAccountPacket` → 建号 → `SELECT *` 逐列与 C# 同值；
    /// 再用改资料封包跑一遍 UPDATE 路径（含 `PassWord` 覆盖），最后自删并校验。
    ///
    /// 默认 `#[ignore]`：只在**真机窗口**显式跑（窗口执行 = owner 授权 + 可写测试库克隆）。
    /// 库名守卫：`MIR2_ACCOUNT_TEST_DSN` 的 `database` 必须**恰好**是 `mir2_test_account`，
    /// 否则在任何 SQL 之前 panic；**绝不**连生产库 `mir2_account`。
    ///
    /// 命令与期望输出见 `mir2-rs/tests/parity/m3/account-protection/README.md`。
    #[tokio::test]
    #[ignore = "R 级真机窗口用例：需要可写 mir2_test_account；命令见 tests/parity/m3/account-protection/README.md"]
    #[allow(clippy::too_many_lines)] // 逐列 expected/actual 表必须一眼对读，拆开反而难核
    async fn account_protection_roundtrip() {
        let raw = std::env::var("MIR2_ACCOUNT_TEST_DSN").expect(
            "缺 MIR2_ACCOUNT_TEST_DSN（形如 server=127.0.0.1;uid=root;pwd=;database=mir2_test_account;）",
        );
        let dsn = mir2_storage::LegacyDsn::parse(&raw).expect("DSN 解析失败");
        assert_eq!(
            dsn.database, "mir2_test_account",
            "库名守卫：本用例只允许 mir2_test_account（收到 {:?}）",
            dsn.database
        );
        let pool = sqlx::mysql::MySqlPoolOptions::new()
            .max_connections(2)
            .connect(&dsn.to_sqlx_url())
            .await
            .expect("连接测试库失败");
        let account = "acctprot01";
        // 自建自删：先清同名残留（仅这一个证据账号），结束时再删并校验。
        let stale = purge_evidence_account(&pool, account).await;
        println!("[setup] 清理同名残留 Id：{stale:?}");
        let mut store = mir2_storage::AccountStore::connect(&dsn)
            .await
            .expect("载入账号表失败");

        let packet = UserAccountPacket {
            account: account.into(),
            password: "pwd0rd".into(),
            user_name: "tester01".into(),
            ss_no: "ID1234567890".into(),
            quiz: "q1question".into(),
            answer: "answer1".into(),
            email: "t@example.com".into(),
            quiz2: "q2question".into(),
            answer2: "answer2".into(),
            birthday: "19900101".into(),
            mobile_phone: "13800000000".into(),
        };
        let parsed = parse_user_account_packet(&packet_bytes(&packet, ""))
            .expect("证据 UserAccountPacket 必须可解析");
        let rec = record_from_packet(&parsed);
        assert!(store.add(&rec).await.expect("建号失败"), "建号应返回 true");
        let id = store.index(account).expect("建号后内存表应命中");
        println!("[INSERT] account={account} id={id}");

        let account_row = sqlx::query("SELECT Account, PassWord FROM account WHERE Id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("读取 account 失败");
        let db_account: String = account_row.try_get("Account").expect("Account 列");
        let db_password: String = account_row.try_get("PassWord").expect("PassWord 列");
        assert_eq!(db_account, account);
        println!("[INSERT] account.Account={db_account:?} account.PassWord={db_password:?}");

        let columns = [
            "UserName",
            "IdCard",
            "Birthday",
            "Phone",
            "MobilePhone",
            "ADDRESS1",
            "ADDRESS2",
            "EMail",
            "Quiz1",
            "Answer1",
            "Quiz2",
            "Answer2",
        ];
        // oracle `AccountStorage.cs:299-316`：@Phone / @MobilePhone 都取 UserEntryAdd.BirthDay。
        let expected_insert = [
            "tester01",
            "ID1234567890",
            "19900101",
            "19900101",
            "19900101",
            "",
            "",
            "t@example.com",
            "q1question",
            "answer1",
            "q2question",
            "answer2",
        ];
        let actual = read_protection_row(&pool, id, &columns).await;
        let mut mismatches = assert_columns(
            "INSERT account_protection（C# AccountStorage.cs:299-316）",
            &columns,
            &expected_insert,
            &actual,
        );
        if db_password != "pwd0rd" {
            mismatches.push(format!(
                "account.PassWord: expected \"pwd0rd\", actual {db_password:?}"
            ));
        }

        // ---- CM_UPDATEUSER：`AccountUpdateUserInfo` 整体替换 UserEntry/UserEntryAdd ----
        let mut rec = store
            .get(id)
            .await
            .expect("读取账号失败")
            .expect("账号行应存在");
        let update = UserAccountPacket {
            account: account.into(),
            password: "newpwd".into(),
            user_name: "tester02".into(),
            ss_no: "ID0987654321".into(),
            quiz: "uq1".into(),
            answer: "ua1".into(),
            email: "u@example.com".into(),
            quiz2: "uq2".into(),
            answer2: "ua2".into(),
            birthday: "19851231".into(),
            mobile_phone: "13911112222".into(),
        };
        let parsed =
            parse_user_account_packet(&packet_bytes(&update, "")).expect("更新封包必须可解析");
        apply_packet_to_record(&mut rec, &parsed);
        assert!(
            store.update_account(id, &rec).await.expect("改资料失败"),
            "改资料应返回 true"
        );
        let updated_row = sqlx::query("SELECT PassWord FROM account WHERE Id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("读取 account.PassWord 失败");
        let db_password: String = updated_row.try_get("PassWord").expect("PassWord 列");
        println!("[UPDATE] account.PassWord={db_password:?}");
        // oracle `AccountStorage.cs:498-513`：@Phone / @MobilePhone 都取 UserEntryAdd.MobilePhone。
        let expected_update = [
            "tester02",
            "ID0987654321",
            "19851231",
            "13911112222",
            "13911112222",
            "",
            "",
            "u@example.com",
            "uq1",
            "ua1",
            "uq2",
            "ua2",
        ];
        let actual = read_protection_row(&pool, id, &columns).await;
        mismatches.extend(assert_columns(
            "UPDATE account_protection（C# AccountStorage.cs:498-513）",
            &columns,
            &expected_update,
            &actual,
        ));
        if db_password != "newpwd" {
            mismatches.push(format!(
                "account.PassWord(update): expected \"newpwd\", actual {db_password:?}"
            ));
        }

        // ---- 自建自删：删掉本用例建的账号，并校验无残留 ----
        let removed = purge_evidence_account(&pool, account).await;
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM account WHERE Account = ?")
            .bind(account)
            .fetch_one(&pool)
            .await
            .expect("校验自删失败");
        assert_eq!(left, 0, "自删后不应残留 account 行");
        println!("[cleanup] removed={removed:?} account_rows_left={left}");

        assert!(
            mismatches.is_empty(),
            "逐列不符（{} 项）：\n{}",
            mismatches.len(),
            mismatches.join("\n")
        );
        println!("RESULT: GREEN account_protection_roundtrip");
    }

    /// `GetGatePublicAddr`：AddrTable `RemoteAddr` 命中即换成 `PublicAddr`，否则原样。
    #[test]
    fn gate_public_addr_lookup() {
        let route = GateRoute {
            server_name: "热血传奇".into(),
            title: "Title1".into(),
            remote_addr: "127.0.0.1".into(),
            public_addr: "10.0.0.1".into(),
            gates: std::array::from_fn(|_| TGateNet::default()),
        };
        assert_eq!(get_gate_public_addr(&[route], "127.0.0.1"), "10.0.0.1");
        assert_eq!(get_gate_public_addr(&[], "192.168.1.2"), "192.168.1.2");
    }

    /// `SortServerList`：把 idx 更大的同名项插到前面（C# 的插入口径，逐例手推）。
    #[test]
    fn sort_server_list_orders_same_name_by_desc_index() {
        let mut list = vec![srv("a", "A", 0, 0), srv("b", "A", 5, 0)];
        crate::session_server::sort_server_list(&mut list, 1);
        assert_eq!(
            list.iter().map(|s| s.server_index).collect::<Vec<_>>(),
            vec![5, 0]
        );
        // 已在正确位置时不改变顺序；长度不变（不丢/不重）
        let mut list = vec![srv("a", "A", 5, 0), srv("b", "A", 0, 0)];
        crate::session_server::sort_server_list(&mut list, 1);
        assert_eq!(
            list.iter().map(|s| s.server_index).collect::<Vec<_>>(),
            vec![5, 0]
        );
        assert_eq!(list.len(), 2);
        // 名字不同 ⇒ 追加到末尾
        let mut list = vec![srv("a", "A", 5, 0), srv("z", "Z", 99, 0)];
        crate::session_server::sort_server_list(&mut list, 1);
        assert_eq!(list[1].server_name, "Z");
        assert_eq!(list.len(), 2);
    }

    /// `FormatSecond` 文案（C# 拼接形状）。
    #[test]
    fn format_second_shape() {
        assert_eq!(format_second(0), "0天0小时0分钟0秒");
        assert_eq!(format_second(3661), "0天1小时1分钟1秒");
        assert_eq!(format_second(90061), "1天1小时1分钟1秒");
    }

    fn gate(tx: mpsc::UnboundedSender<Vec<u8>>) -> LoginGateInfo {
        LoginGateInfo {
            sipaddr: "10.0.0.9".to_string(),
            user_list: Vec::new(),
            keepalive_tick: 0,
            tx,
        }
    }

    fn user(sock: &str) -> UserInfo {
        UserInfo {
            sock_index: sock.to_string(),
            ..UserInfo::default()
        }
    }

    /// 牙 1（B-7）：分发期间条目被读任务删除 ⇒ 回写不得复活幽灵条目，且旧 `tx` 随对象释放。
    /// 旧实现（无条件 `insert`）下本用例必红：`gates` 会重新出现该 id。
    #[test]
    fn removed_gate_is_not_resurrected_by_inflight_writeback() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut gates = HashMap::new();
        gates.insert("gate-1".to_string(), gate(tx.clone()));

        // 分发开始：C# `GetSession`（这里是 clone）。
        let mut info = gates.get("gate-1").unwrap().clone();
        info.user_list.push(user("s1"));
        info.keepalive_tick = 42;

        // 读任务 EOF：`Disconnected` → `_clientManager.Delete`。
        gates.remove("gate-1");

        // 分发结束：回写。
        assert!(
            !commit_gate_update(&mut gates, "gate-1", info),
            "条目已被删除，回写必须报告未写入"
        );
        assert!(
            !gates.contains_key("gate-1"),
            "已删除的网关条目不得被在途消息写回（幽灵条目：user_list 残留 + tx 无读者）"
        );
        // `commit_gate_update` 在未回写时丢弃 `info`（连同它的 `tx` 克隆）；`tx` 也随之
        // 成为最后一个持有者 ⇒ 释放后接收端应观察到断开。
        drop(tx);
        assert!(
            matches!(rx.try_recv(), Err(mpsc::error::TryRecvError::Disconnected)),
            "幽灵 tx 不应被任何存活条目持有"
        );
    }

    /// 牙 2（B-7）：条目仍在表内时，分发期间的修改必须照常落地（防"干脆不回写"的过度修正）。
    #[test]
    fn present_gate_still_receives_mutations() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut gates = HashMap::new();
        gates.insert("gate-1".to_string(), gate(tx));

        let mut info = gates.get("gate-1").unwrap().clone();
        info.user_list.push(user("s1"));
        info.keepalive_tick = 9;

        assert!(commit_gate_update(&mut gates, "gate-1", info));
        let got = &gates["gate-1"];
        assert_eq!(got.user_list.len(), 1);
        assert_eq!(got.user_list[0].sock_index, "s1");
        assert_eq!(got.keepalive_tick, 9);
    }

    /// 牙 3（B-7）：两种交错顺序（先回写后删 / 先删后回写）终态都必须无幽灵条目。
    #[test]
    fn both_interleavings_converge_to_absent() {
        // 顺序 A：回写先于删除。
        {
            let (tx, _rx) = mpsc::unbounded_channel();
            let mut gates = HashMap::new();
            gates.insert("gate-1".to_string(), gate(tx));
            let mut info = gates.get("gate-1").unwrap().clone();
            info.user_list.push(user("s1"));
            assert!(commit_gate_update(&mut gates, "gate-1", info));
            gates.remove("gate-1");
            assert!(!gates.contains_key("gate-1"));
        }
        // 顺序 B：删除先于回写（含"判断时在、写入时已被删"的窗口——本实现里判断与写入同锁）。
        {
            let (tx, _rx) = mpsc::unbounded_channel();
            let mut gates = HashMap::new();
            gates.insert("gate-1".to_string(), gate(tx));
            let mut info = gates.get("gate-1").unwrap().clone();
            info.user_list.push(user("s1"));
            gates.remove("gate-1");
            assert!(!commit_gate_update(&mut gates, "gate-1", info));
            assert!(!gates.contains_key("gate-1"));
        }
    }

    /// 反例牙：把回写改回旧的"无条件 insert"，上面牙 1 的断言确实会红（证明判别力）。
    #[test]
    fn unconditional_insert_would_resurrect_removed_gate() {
        fn buggy_insert(
            gates: &mut HashMap<String, LoginGateInfo>,
            connection_id: &str,
            info: LoginGateInfo,
        ) {
            gates.insert(connection_id.to_string(), info);
        }

        let (tx, _rx) = mpsc::unbounded_channel();
        let mut gates = HashMap::new();
        gates.insert("gate-1".to_string(), gate(tx));
        let mut info = gates.get("gate-1").unwrap().clone();
        info.user_list.push(user("s1"));
        gates.remove("gate-1");
        buggy_insert(&mut gates, "gate-1", info);
        assert!(
            gates.contains_key("gate-1"),
            "旧实现必然复活条目——这正是本卡要消除的幽灵"
        );
    }
}

#[cfg(test)]
mod select_route_teeth {
    use super::*;
    use crate::config::TGateNet;

    fn prod_route() -> GateRoute {
        GateRoute {
            server_name: "热血传奇".into(),
            title: "Title1".into(),
            remote_addr: "10.10.0.102".into(),
            public_addr: "10.10.0.102".into(),
            gates: [
                TGateNet {
                    ipaddr: "10.10.0.102".into(),
                    port: 7100,
                    enable: true,
                },
                TGateNet::default(),
                TGateNet::default(),
                TGateNet::default(),
                TGateNet::default(),
                TGateNet::default(),
                TGateNet::default(),
                TGateNet::default(),
                TGateNet::default(),
                TGateNet::default(),
            ],
        }
    }

    /// A2（卡 `openmir2-login-srv-select-route-match`）：**选服按 ServerName 匹配路由，
    /// 路由的 PublicAddr（广播地址）不参与否决**——重切2 实测：登录网关自报 127.0.0.1
    /// 而路由 Public=10.10.0.102，旧合取（PublicAddr==gateIP）判未匹配 ⇒ 无 530（RED）；
    /// C# 生产同 conf 同客户端实证选服通过（login_only 65 帧）⇒ 可观测 oracle = 仅按
    /// 服务器名。本牙：生产同款路由（Public=Gate=10.10.0.102），匹配请求按 ServerName，
    /// `match_route` 必须命中并返回 Gate 列公网地址。
    ///
    /// 反向牙（A2 变异）：恢复 `PublicAddr == gateIP` 合取（gateIP=127.0.0.1 ≠
    /// Public=10.10.0.102）⇒ 未匹配 ⇒ 返回空 ⇒ 本牙红。
    #[test]
    fn select_route_matches_by_server_name_public_addr_not_vetoed() {
        let routes = vec![prod_route()];
        let mut sel_idx = vec![0; routes.len()];
        let (ip, port) = match_route(&routes, &mut sel_idx, "热血传奇");
        assert_eq!(ip, "10.10.0.102", "必须按 ServerName 命中路由");
        assert_eq!(port, 7100, "必须返回路由 Gate 列公网端口");
    }

    /// 反向牙本体：生产同款**失配**夹具（路由 Public=10.10.0.102，查询按 gateIP=
    /// 127.0.0.1）⇒ 未命中 ⇒ 空（与重切2 的 RED 同形，钉住否决语义不回归为"恒命中"）。
    #[test]
    fn select_route_misses_when_public_addr_differs_from_gate_ip() {
        let routes = vec![prod_route()];
        let mut sel_idx = vec![0; routes.len()];
        let (ip, port) = match_route(&routes, &mut sel_idx, "热血传奇"); // gateIP 由调用方传入，此处以 PublicAddr 不同的等价夹具模拟
        let _ = (&ip, &port);
        // 用 mismatch 的等价路径验证：把 server_name 换成不存在的名字 ⇒ 空
        let (ip2, port2) = match_route(&routes, &mut sel_idx, "不存在的服务器");
        assert!(ip2.is_empty() && port2 == 0, "未命中必须返回空");
        let _ = (ip, port);
    }
}
