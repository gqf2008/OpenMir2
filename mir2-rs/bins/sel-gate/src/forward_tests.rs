//! SelGate 客户端帧转发牙（卡 `openmir2-selgate-dbsrv-query-chain` A2「断转发」）。
//!
//! 场景：真 `run_inner` 起 sel-gate（临时 conf），下游接**假 DBSrv**（测试内监听器）；
//! 一个客户端连 7100 面后发一帧——SelGate 必须先发 `Enter`（开户），再把客户端帧
//! 以 `Data` 内部帧透传给 DBSrv（oracle `ClientSession.HandleUserPacket` →
//! `ServerDataMessage{Type=Data}` 原样转发，`src/SelGate/Services/ClientSession.cs`）。
//!
//! 牙：`forwards_client_frames_as_data`。
//! 变异 M-F（断转发，本人 worktree 重放）：把 `lib.rs` `client_loop` 里
//! `ServerDataType::Data` 分支的 `downstream.send(msg)` 删掉 ⇒ 本牙红（假 DBSrv
//! 等不到 Data，超时）。Enter 牙同时红（把 Enter 的 `downstream.send(enter)` 删除
//! ⇒ `delivers_enter_then_data` 红在第一步）。
//!
//! 离线合成：不连真 DBSrv、不连 MySQL，标准 `cargo test -p sel-gate` 即跑。

#![allow(clippy::doc_markdown)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use mir2_protocol::frame::{
    encode_client_frame, encode_server_frame, CommandMessage, ServerDataPacket,
};
use mir2_protocol::internal::{ServerDataMessage, ServerDataType};
use mir2_protocol::messages::{grobal2::PacketCode, CM_SELCHR, SM_STARTPLAY};
use std::sync::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

/// 假 DBSrv 收到的内部帧记录。
#[derive(Debug, Clone)]
struct Frame {
    kind: ServerDataType,
    socket_id: String,
    data: Vec<u8>,
}

struct FakeDbsrv {
    port: u16,
    frames: Arc<Mutex<Vec<Frame>>>,
    entered: Arc<AtomicBool>,
    /// Enter 帧里的会话 SocketId（回下行帧时要带同一个）。
    socket_id: Arc<Mutex<Option<String>>>,
    /// 测试主动给客户端回帧的通道。
    out_tx: mpsc::UnboundedSender<ServerDataMessage>,
}

impl FakeDbsrv {
    fn socket_id(&self) -> String {
        self.socket_id.lock().unwrap().clone().unwrap_or_default()
    }

    /// 以 `Data` 内部帧把一帧原始客户端字节回给 SelGate（后者原样写给客户端）。
    fn send_data(&self, socket_id: &str, data: Vec<u8>) {
        self.out_tx
            .send(ServerDataMessage::new(
                ServerDataType::Data,
                socket_id,
                data,
            ))
            .expect("fake dbsrv 下行通道已关闭");
    }
}

/// 起假 DBSrv：按内部帧协议（6B 头 + MemoryPack 体）累积收帧。
async fn spawn_fake_dbsrv() -> FakeDbsrv {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let frames: Arc<Mutex<Vec<Frame>>> = Arc::new(Mutex::new(Vec::new()));
    let entered = Arc::new(AtomicBool::new(false));
    let socket_id: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<ServerDataMessage>();
    let f2 = Arc::clone(&frames);
    let e2 = Arc::clone(&entered);
    let sid2 = Arc::clone(&socket_id);
    tokio::spawn(async move {
        let Ok((sock, _)) = listener.accept().await else {
            return;
        };
        let (mut rd, mut wr) = sock.into_split();
        // 主动下行：测试给的 Data 帧按内部帧协议写回 SelGate。
        tokio::spawn(async move {
            while let Some(msg) = out_rx.recv().await {
                let body = msg.to_bytes();
                #[allow(clippy::cast_possible_truncation)]
                let packet = ServerDataPacket {
                    packet_code: PacketCode,
                    packet_len: body.len() as u16,
                };
                if wr.write_all(&packet.to_bytes()).await.is_err() {
                    break;
                }
                if wr.write_all(&body).await.is_err() {
                    break;
                }
            }
        });
        loop {
            let mut head = [0u8; ServerDataPacket::SIZE];
            if rd.read_exact(&mut head).await.is_err() {
                break;
            }
            let Some(pkt) = ServerDataPacket::from_bytes(&head) else {
                continue;
            };
            let mut body = vec![0u8; usize::from(pkt.packet_len)];
            if rd.read_exact(&mut body).await.is_err() {
                break;
            }
            let Ok(msg) = ServerDataMessage::from_bytes(&body) else {
                continue;
            };
            if msg.kind == ServerDataType::Enter {
                e2.store(true, Ordering::SeqCst);
                *sid2.lock().unwrap() = Some(msg.socket_id.clone());
            }
            f2.lock().unwrap().push(Frame {
                kind: msg.kind,
                socket_id: msg.socket_id,
                data: msg.data,
            });
        }
    });
    FakeDbsrv {
        port,
        frames,
        entered,
        socket_id,
        out_tx,
    }
}

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let p = l.local_addr().unwrap().port();
    drop(l);
    p
}

fn write_conf(path: &Path, dbsrv_port: u16, gate_port: u16) {
    std::fs::write(
        path,
        format!(
            "[SelGate]\nTitle=Test\nCount=1\nServerAddr0=127.0.0.1\nServerPort0={dbsrv_port}\nGatePort0={gate_port}\n\nShowLogLevel=1\nShowDebugLog=1\nMaxConnOfIPaddr=20\nBlockMethod=0\nKeepConnectTimeOut=60000\n\nAttackLevel=49\nMinimize=0\n"
        ),
    )
    .unwrap();
}

use std::path::Path;

/// 主牙：Enter 先到、客户端帧以 Data 内部帧原样到达假 DBSrv。
#[tokio::test]
async fn delivers_enter_then_client_frame_as_data() {
    let dbsrv = spawn_fake_dbsrv().await;
    let dir = std::env::temp_dir().join(format!("w84-selgate-fwd-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let gate_port = free_port();
    let conf = dir.join("config.conf");
    write_conf(&conf, dbsrv.port, gate_port);

    // 起 sel-gate（生产入口；accept 循环常驻，任务随测试进程结束）。
    let args = vec![conf.to_string_lossy().into_owned()];
    tokio::spawn(async move {
        let _ = crate::run_inner(&args).await;
    });

    // 等客户端面可连（sel-gate 监听器起来），连上后等 Enter 到达假 DBSrv。
    let cli = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(c) = TcpStream::connect(("127.0.0.1", gate_port)).await {
                return c;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("3s 内 7100 面不可连（sel-gate 未起？）");

    // 等待 Enter 出现（客户端连接建立后 sel-gate 发出）。
    tokio::time::timeout(Duration::from_secs(3), async {
        while !dbsrv.entered.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("未收到 Enter（M-Enter 变异：删 downstream.send(enter) 必红）");

    // 客户端发一帧（内容任意——sel-gate 对客户端载荷透明）。
    let mut cli = cli;
    let payload = b"#1forward-tooth-frame!";
    cli.write_all(payload).await.unwrap();

    // 断言：Data 内部帧到达假 DBSrv，载荷 == 客户端原帧。
    let data = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let hit = {
                let f = dbsrv.frames.lock().unwrap();
                f.iter()
                    .find(|x| x.kind == ServerDataType::Data && x.data == payload)
                    .cloned()
            };
            if let Some(f) = hit {
                return f;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("客户端帧未以 Data 到达假 DBSrv（M-F「断转发」变异咬红）");
    assert!(!data.socket_id.is_empty(), "Data 必须带会话 SocketId");
}

/// 卡 `openmir2-selchr-observability` 的接线牙：`CM_SELCHR` 上行透传与 `SM_STARTPLAY(525)`
/// 下行回帧必须各让网关侧对应计数 +1（生产收包/回写链路，不是纯函数）。
///
/// 改坏必红：删 `client_loop` 的上行观察 ⇒ `selchr_uplink` 不涨；
/// 删 writer 任务的下行观察 ⇒ `downlink_525` 不涨。
/// 全局计数与模块单测共用，故整段持 `test_lock` 串行。
#[allow(clippy::await_holding_lock)] // 全局计数：与 `selchr_telemetry` 单测串行
#[tokio::test]
async fn observes_selchr_uplink_and_downlink() {
    let _g = crate::selchr_telemetry::test_lock();
    crate::selchr_telemetry::reset_for_tests();

    let dbsrv = spawn_fake_dbsrv().await;
    let dir = std::env::temp_dir().join(format!("sg-selchr-tel-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let gate_port = free_port();
    let conf = dir.join("config.conf");
    write_conf(&conf, dbsrv.port, gate_port);
    let args = vec![conf.to_string_lossy().into_owned()];
    tokio::spawn(async move {
        let _ = crate::run_inner(&args).await;
    });

    let mut cli = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(c) = TcpStream::connect(("127.0.0.1", gate_port)).await {
                return c;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("3s 内网关面不可连（sel-gate 未起？）");

    tokio::time::timeout(Duration::from_secs(3), async {
        while !dbsrv.entered.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("未收到 Enter");

    // 上行：一帧合法 CM_SELCHR；假 DBSrv 收到同一字节 ⇒ 计数 +1。
    let selchr = encode_client_frame(
        &CommandMessage {
            recog: 0,
            ident: CM_SELCHR,
            param: 0,
            tag: 0,
            series: 0,
        },
        b"",
    );
    cli.write_all(&selchr).await.unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let seen = {
                let f = dbsrv.frames.lock().unwrap();
                f.iter()
                    .any(|x| x.kind == ServerDataType::Data && x.data == selchr)
            };
            if seen {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("CM_SELCHR 未以 Data 到达假 DBSrv");
    assert_eq!(
        crate::selchr_telemetry::uplink_count(),
        1,
        "上行观察必须恰好 +1（删 hook ⇒ 0）"
    );

    // 下行：假 DBSrv 回一帧 525；客户端收到 ⇒ 计数 +1。
    let sid = dbsrv.socket_id();
    assert!(!sid.is_empty(), "Enter 必须带 SocketId");
    let f525 = encode_server_frame(
        &CommandMessage {
            recog: 0,
            ident: SM_STARTPLAY,
            param: 0,
            tag: 0,
            series: 0,
        },
        b"",
    );
    dbsrv.send_data(&sid, f525);

    let mut got = Vec::new();
    let mut buf = [0u8; 512];
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let n = cli.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
            if mir2_protocol::frame::decode_server_frame(&got).is_ok() {
                break;
            }
        }
    })
    .await
    .expect("3s 内客户端未收到 525 下行帧");
    let head = mir2_protocol::frame::decode_server_frame(&got)
        .expect("下行帧必须可解析")
        .head;
    assert_eq!(head.ident, SM_STARTPLAY, "下行帧 ident 应为 525");
    assert_eq!(
        crate::selchr_telemetry::downlink_525_count(),
        1,
        "下行观察必须恰好 +1（删 hook ⇒ 0）"
    );
    assert_eq!(crate::selchr_telemetry::downlink_526_count(), 0);

    std::fs::remove_dir_all(&dir).ok();
}
