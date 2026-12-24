#!/usr/bin/env python3
# -*- coding: utf-8 -*-
r"""mir2_probe.py — 无头协议对拍台的**驱动器**（模拟客户端）。

把同一串 CM_* 打给两套栈（Rust 实现 / C# oracle），把 s2c 帧按字段落盘，
数据库后态由另一条车道的比较器负责。本工具只做「发 + 收 + 落证据」，
不做判定、不连数据库、不起任何服务端/客户端/代理进程之外的东西。

链路（全部照 C# 参考实现，只读）：
  1. LoginGate：CM_IDPASSWORD(2001) 体 ``account/password``
     -> 期望 SM_PASSOK_SELECTSERVER(529)；SM_NEEDUPDATE_ACCOUNT(531) 视为**未覆盖**（退出码 2）。
     （src/BotSrv/Scenes/Scene/LoginScene.cs SendLogin）
  2. 同一连接：CM_SELECTSERVER(104) 体 ``serverName`` -> 期望 SM_SELECTSERVER_OK(530)
     体 ``selgateIp/selgatePort/session``。
  3. 连 SelGate：CM_QUERYCHR(100) 体 ``account/session`` -> 期望 SM_QUERYCHR(520)。
     （src/DBSrv/Services/Impl/UserService.cs QueryChr 用 GetValidStr3 取 account，余下按 int 当 session）
  4. 同一连接：CM_SELCHR(103) 体 ``account/charName`` -> 期望 SM_STARTPLAY(525)
     体 ``gameGateIp/gameGatePort``。（src/DBSrv/Services/Impl/UserService.cs SelectChr）
  5. 连 GameGate：发**无 12B 头**的旧式登录串
     ``**account/charName/session/<clientVersion>/<clientVersion>``
     （src/BotSrv/Player/RobotPlayer.cs SendRunLogin；版本号取 Grobal2.ClientVersionNumber）。
  6. 世界握手（照 src/BotSrv/Player/RobotPlayer.Operate.cs）：
     收到 SM_SENDNOTICE(658) -> 回 CM_LOGINNOTICEOK(1018)；
     收到 SM_LOGON(50)        -> 发 CM_QUERYBAGITEMS(81, recog=1)。
     心跳：服务端单字节 '*'，回 '*'。
  7. 进世界后先做**延迟段 dwell**（``--dwell-ms``，默认 1200ms，0 = 旧行为）：
     Rust 首个 SearchViewRange 在 enter_map+1000ms（crates/world-bevy/src/entity.rs 的
     PLAYER_SEARCH_TIME），dwell 不足会在延迟段帧（10/41/654/657/100…）到达之前
     CM_SOFTCLOSE 小退，对拍时被误判成「对侧独有」。
  8. 执行场景步骤（scenarios/README.md 的 DSL），全程落 ``frames.ndjson``。
  9. 收尾：默认发 CM_SOFTCLOSE(1009)（= BotSrv 的小退形状），再 drain 后断开。

确定性约定（对拍必须逐字节一致）：
  * ``CM_LOGINNOTICEOK`` 的 ``recog`` 在 BotSrv 里取客户端 tick（1284 行），本驱动器固定 0。
    该字段服务端不读（只在 LoginSrv 的公告确认路径上被忽略），固定值才能让两次运行逐字节可比。
    登记为 **D-probe-1**（工具内偏差，非服务端行为偏差）。
  * 步骤之间的等待用 ``--between-ms`` 显式给出，不依赖墙钟抖动。

用法：
  python tools/probe/mir2_probe.py --login-gate 127.0.0.1:7000 \
      --account test01 --password test01 --server-name 热血传奇 \
      --char-name test01 --scenario tools/probe/scenarios/login_only.json \
      --out E:/tmp/probe-run-001
  python tools/probe/mir2_probe.py --selftest     # 离线：切帧+解析+落 ndjson 全链路

退出码：0 全绿；1 链路/场景失败（登录被拒、wait 超时、选角不存在等）；
        2 UNCLASSIFIED（帧解析失败、规则没覆盖、场景 DSL 非法、内部错误）。
"""
import argparse
import hashlib
import json
import os
import re
import socket
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from mir2frame import (FrameError, FrameSplitter, build_c2s_frame, build_legacy_c2s_frame,
                       build_s2c_frame, decode_bytes, decode_text, encode_bytes, encode_text,
                       pack_header)

TOOL = "tools/probe/mir2_probe.py"
SCHEMA_VERSION = 1

# ---- 消息号（src/OpenMir2/Messages.cs；只抄本驱动器用到的） ----
CM_QUERYBAGITEMS = 81
CM_NEWCHR = 101               # src/OpenMir2/Messages.cs:30（SelGate + DB UserService.NewChr）
CM_QUERYCHR = 100
CM_SELCHR = 103
CM_SELECTSERVER = 104
CM_CLICKNPC = 1010
CM_MERCHANTDLGSELECT = 1011
CM_TAKEONITEM = 1003
CM_EAT = 1006                 # src/OpenMir2/Messages.cs:53 → PlayObject.Message.cs:827 ClientUseItems
SM_ADDITEM = 200              # src/OpenMir2/Messages.cs（SendAddItem 的即时帧）
CM_SOFTCLOSE = 1009
CM_IDPASSWORD = 2001
CM_LOGINNOTICEOK = 1018
CM_SAY = 3030

SM_LOGON = 50                 # PlayObject.cs:1131 MakeMessage(SM_LOGON, ActorId, CurrX, CurrY, MakeWord(Dir,Light))
SM_FEATURECHANGED = 41        # PlayObject.cs:1145 SendDefMessage(SM_FEATURECHANGED, ActorId, ...)（SM_LOGON 同组）
SM_NEWMAP = 51                # PlayObject.Message.cs:1680-1684（RM_LOGON 支）：body = Envir.MapFileName
SM_MAPDESCRIPTION = 54        # PlayObject.Base.cs:894（Envir.MapDesc）
SM_CHANGEMAP = 634            # 只在 **换图**（RM_CHANGEMAP）发：BaseObject.cs:1134 / PlayObject.cs:3778；
                              # 首登不换图 ⇒ 首包地图帧是 SM_NEWMAP(51)，不是 634
SM_TURN = 10
SM_ABILITY = 52
SM_SYSMESSAGE = 100
SM_QUERYCHR = 520
SM_QUERYCHR_FAIL = 527
SM_NEWCHR_SUCCESS = 521       # DB UserService.cs:652（MakeMessage(SM_NEWCHR_SUCCESS,0,…)）
SM_NEWCHR_FAIL = 522          # DB UserService.cs:656（MakeMessage(SM_NEWCHR_FAIL, nCode, …) ⇒ Recog=nCode）
SM_STARTPLAY = 525
SM_STARTFAIL = 526
SM_PASSOK_SELECTSERVER = 529
SM_SELECTSERVER_OK = 530
SM_NEEDUPDATE_ACCOUNT = 531
SM_SENDNOTICE = 658
SM_MERCHANTSAY = 643
SM_MENU_OK = 767
SM_TAKEON_OK = 615
SM_TAKEON_FAIL = 616
SM_OUTOFCONNECTION = 528
SM_CHANGELIGHT = 654          # src/OpenMir2/Messages.cs（延迟段帧）
SM_CHARSTATUSCHANGED = 657    # src/OpenMir2/Messages.cs（延迟段帧）
SM_HIT = 14                   # SM_HIT：攻击者动作广播（recog=攻击者 ActorId）
SM_STRUCK = 31                # SM_STRUCK：受击广播（recog=被打对象的 ActorId；param=HP、tag=MaxHP、series=伤害）
CM_TURN = 3010                # src/OpenMir2/Messages.cs:120 → PlayObject.Message.cs:1218-1220 → ClientChangeDir
CM_HIT = 3014                 # Messages.cs:136 → PlayObject.Message.cs:1221-1230 → ClientHitXY（recog=**自身**坐标、tag=朝向）
CM_WALK = 3011                # Messages.cs → PlayObject.Message.cs:1059-1063 → ClientWalkXY（recog=目标格 (Y<<16)|X；成功回明文 +GD，失败回 SM_MOVEFAIL）
SM_MOVEFAIL = 28              # RM_MOVEFAIL → SM_MOVEFAIL：帧头 param/tag = 服务端认可的 x/y（Rust lib.rs:8716-8745；smframe.rs:702-713）
SM_DEATH = 32                 # 可见性刷新时的死亡帧（PlayObject.Message.cs:1642-1646；来自 PlayObject.cs:3235，nParam3=0）
SM_NOWDEATH = 34              # **真死亡广播**（BaseObject.Base.cs:351 RM_DEATH nParam3=1 → PlayObject.Message.cs:1632-1634）
#: 八向朝向：`(dx, dy) -> Dir`（Direction.cs：Up=0/UpRight=1/Right=2/DownRight=3/Down=4/DownLeft=5/Left=6/UpLeft=7）。
DIRECTION_BY_DELTA = {(0, -1): 0, (1, -1): 1, (1, 0): 2, (1, 1): 3,
                      (0, 1): 4, (-1, 1): 5, (-1, 0): 6, (-1, -1): 7}

CLIENT_VERSION_NUMBER = 1200409180  # src/OpenMir2/Grobal2.cs
HEARTBEAT = b"*"
# 进世界后的延迟段 dwell 默认值：Rust 首个 SearchViewRange 在 enter_map+1000ms
# （crates/world-bevy/src/entity.rs PLAYER_SEARCH_TIME），留 200ms 余量。
DEFAULT_DWELL_MS = 1200


class ProbeError(Exception):
    """驱动器无法继续（内部/协议/配置）。退出码 2。"""


class ScenarioError(ProbeError):
    """场景 DSL 非法 / 规则没覆盖。退出码 2。"""


class StepFailure(Exception):
    """链路或场景步骤失败（可分类的业务失败）。退出码 1。"""


def now_ms():
    return int(time.time() * 1000)


def iso_wall(ms=None):
    t = time.time() if ms is None else ms / 1000.0
    return time.strftime("%Y-%m-%dT%H:%M:%S%z", time.localtime(t))


def parse_hostport(spec, what):
    if not isinstance(spec, str) or ":" not in spec:
        raise ProbeError("%s must be HOST:PORT, got %r" % (what, spec))
    host, _, port_s = spec.rpartition(":")
    if not host:
        raise ProbeError("%s has empty host: %r" % (what, spec))
    try:
        port = int(port_s)
    except ValueError:
        raise ProbeError("%s port is not an int: %r" % (what, spec))
    if not (0 < port < 65536):
        raise ProbeError("%s port out of range: %d" % (what, port))
    return host, port


def sha256_hex(data):
    return hashlib.sha256(data).hexdigest()


class Recorder:
    """把 s2c 帧流式写成 frames.ndjson（一行一帧，字段固定）。"""

    FIELDS = ("seq", "t_ms", "phase", "conn", "ident", "recog", "param", "tag",
              "series", "body_len", "body_hex", "body_sha256")

    def __init__(self, out_dir, t0_ms, capture_c2s=True):
        self.out_dir = out_dir
        os.makedirs(out_dir, exist_ok=True)
        self.path = os.path.join(out_dir, "frames.ndjson")
        self._fh = open(self.path, "w", encoding="utf-8", buffering=1)
        self.t0_ms = t0_ms
        self.seq = 0
        self.counts = {}
        self.ident_hist = {}
        self.rows = []
        # 卡 openmir2-probe-c2s-capture：**方向的采集开关**。关掉不是「静默省略」——
        # 关闭时 `close()` 会写一条 `direction="meta"` 的账目（`capture="off"` + 跳过条数）。
        self.capture_c2s = bool(capture_c2s)
        self.c2s_skipped = 0
        self.c2s_written = 0
        self.s2c_written = 0
        # **方案 (c)**（review C1）：c2s 单独写 `c2s.ndjson`，`frames.ndjson` 保持**纯 s2c**
        # ⇒ `compare_runs.load_stream` / `frame_drift_report` / `param_discovery` **零改动**。
        self.c2s_path = os.path.join(out_dir, "c2s.ndjson")
        self._c2s_fh = open(self.c2s_path, "w", encoding="utf-8", buffering=1)

    def write_frame(self, phase, conn_label, frame):
        self.seq += 1
        self.s2c_written += 1
        row = {
            "seq": self.seq,
            "t_ms": now_ms() - self.t0_ms,
            "phase": phase,
            "conn": conn_label,
            "ident": frame.ident,
            "recog": frame.recog,
            "param": frame.param,
            "tag": frame.tag,
            "series": frame.series,
            "body_len": len(frame.body),
            "body_hex": frame.body.hex(),
            "body_sha256": sha256_hex(frame.body),
            "frame_class": frame.frame_class,
            "tail": frame.tail.decode("ascii"),
            "raw_len": len(frame.raw),
            "body_text": decode_text(frame.body_decoded, "gbk", "replace"),
        }
        self._fh.write(json.dumps(row, ensure_ascii=False) + "\n")
        self.rows.append(row)
        self.counts[conn_label] = self.counts.get(conn_label, 0) + 1
        key = ("%s/%s" % (conn_label, frame.ident) if frame.ident is not None
               else "%s/plain:%s" % (conn_label, frame.frame_class))
        self.ident_hist[key] = self.ident_hist.get(key, 0) + 1
        return row

    def write_c2s(self, phase, conn_label, data, ident=None):
        """记录**客户端→服务端**的原始字节（s2c 行逐字节不变；旧产物没有 `direction` ⇒ 按 s2c 读）。

        `raw_hex` 是**客户原始字节**（不是解码后的字段），`raw_sha256` 供逐字节比对；
        `t_ms` 与 s2c 行同一时钟原点，方向靠 `direction` 字段区分。
        """
        if not self.capture_c2s:
            self.c2s_skipped += 1
            return None
        self.seq += 1
        self.c2s_written += 1
        row = {
            "seq": self.seq,
            "t_ms": now_ms() - self.t0_ms,
            "phase": phase,
            "conn": conn_label,
            "direction": "c2s",
            "ident": ident,
            "raw_len": len(data),
            "raw_hex": data.hex(),
            "raw_sha256": sha256_hex(data),
            "frame_class": "c2s",
        }
        self._c2s_fh.write(json.dumps(row, ensure_ascii=False) + "\n")
        return row

    def close(self):
        """收尾：**账目行永远写**；写失败**不静默**（stderr + 重新抛出）；两个句柄都在 finally 里关。

        卡 `openmir2-probe-c2s-close-hygiene`：原实现把 meta 写入包在 `if True:` 里、
        并 `except Exception: pass` 吞掉一切——账目写失败时**产物看起来完整、实际没有账目行**。
        现在：① 注入异常 ⇒ `close()` 重新抛出（调用方看得见）；② 无论成败，`c2s.ndjson`
        与 `frames.ndjson` 的句柄都关掉（句柄泄漏比异常更糟）；③ 正常路径零 stderr。
        """
        err = None
        try:
            self.seq += 1
            self._c2s_fh.write(json.dumps({
                "seq": self.seq, "direction": "meta",
                "capture": "on" if self.capture_c2s else "off",
                "c2s_written": self.c2s_written, "c2s_skipped": self.c2s_skipped,
            }, ensure_ascii=False) + "\n")
        except Exception as ex:  # noqa: BLE001
            err = ex
            print("mir2_probe: c2s 账目行写入失败：%r" % (ex,), file=sys.stderr)
        finally:
            for fh, name in ((self._c2s_fh, "c2s.ndjson"), (self._fh, "frames.ndjson")):
                try:
                    fh.close()
                except Exception as ex:  # noqa: BLE001
                    if err is None:
                        err = ex
                    print("mir2_probe: %s 关闭失败：%r" % (name, ex), file=sys.stderr)
        if err is not None:
            raise err


def load_c2s(path):
    """读 `c2s.ndjson`：返回 `(rows, meta)`。`frames.ndjson` 仍是**纯 s2c**（消费者零改动）。"""
    rows, meta = [], []
    with open(path, encoding="utf-8") as fh:
        for line in fh:
            line = line.strip()
            if not line:
                continue
            row = json.loads(line)
            if row.get("direction") == "meta":
                meta.append(row)
            else:
                rows.append(row)
    return rows, meta


def _sorted_protocol_idents(frames, recog_filter=None):
    """诊断面列出已知协议 ident；控制帧的 ``None`` 不参与排序。

    控制帧仍保留在 ``conn.frames`` / ``frames.ndjson``，也可由 ``frame_class`` 谓词
    显式等待；这里只避免 ``seen_idents`` / dwell 摘要混合 ``None`` 与 int。
    """
    return sorted({fr.ident for _, fr in frames
                   if fr.ident is not None
                   and (recog_filter is None or recog_filter(fr))})


class Conn:
    """一条客户端连接：发帧、增量收帧、记证据。"""

    def __init__(self, label, recorder, on_frame=None):
        self.label = label
        self.recorder = recorder
        self.on_frame = on_frame
        self.sock = None
        self.splitter = FrameSplitter()
        self.frames = []          # [(seq, Frame)]
        self.phase = "init"
        self.heartbeats = 0
        self.garbage = []
        self.closed = False
        self.peer = None
        # relogin 步设置：段2 SM_LOGON 的 seq（卡 openmir2-probe-recog-self-after-relogin）。
        # wait_for 的下界取 min(步起始, floor)——relogin 内部 settle/dwell 期间到达并被缓冲
        # 的帧（段2 的 SM_FEATURECHANGED 批等）才可能被后续 wait_for(recog_is=self) 命中。
        # 其余路径恒 None ⇒ 旧语义零变化。
        self.match_floor_seq = None

    # ---- 生命周期 ----
    def connect(self, host, port, timeout_s):
        self.sock = socket.create_connection((host, port), timeout_s)
        self.sock.settimeout(0.05)   # 小超时用于轮询墙钟，不是业务超时
        self.peer = "%s:%d" % (host, port)

    def close(self):
        if self.sock is not None:
            try:
                self.sock.close()
            except OSError:
                pass
        self.sock = None
        self.closed = True

    # ---- 发送 ----
    def send_raw(self, data, ident=None):
        if self.sock is None:
            raise ProbeError("send on closed conn %s" % self.label)
        self.sock.sendall(data)
        if getattr(self, "recorder", None) is not None:
            self.recorder.write_c2s(self.phase, self.label, data, ident=ident)
        return data

    def send(self, recog, ident, param=0, tag=0, series=0, body=b""):
        frame = build_c2s_frame(recog, ident, param, tag, series, body)
        self.send_raw(frame, ident=ident)
        return frame

    def send_legacy(self, body):
        frame = build_legacy_c2s_frame(body)
        self.send_raw(frame)
        return frame

    # ---- 接收 ----
    def _handle_event(self, ev):
        if ev.kind == "heartbeat":
            self.heartbeats += 1
            try:
                self.send_raw(HEARTBEAT)
            except OSError:
                pass
            return None
        if ev.kind == "garbage":
            self.garbage.append(ev.data)
            raise ProbeError("conn %s: %d unclassified byte(s) outside frames: %s"
                             % (self.label, len(ev.data), ev.data[:32].hex()))
        frame = ev.frame
        row = self.recorder.write_frame(self.phase, self.label, frame)
        self.frames.append((row["seq"], frame))
        if self.on_frame is not None:
            self.on_frame(self, frame, row["seq"])
        return frame

    def pump(self, duration_ms):
        """读最多 duration_ms 的入站数据；返回本次新收的帧。"""
        end = time.time() + max(0, duration_ms) / 1000.0
        got = []
        while True:
            remain = end - time.time()
            if remain <= 0:
                break
            if self.sock is None:
                break
            try:
                data = self.sock.recv(65536)
            except socket.timeout:
                continue
            except OSError as ex:
                raise StepFailure("conn %s: recv failed: %r" % (self.label, ex))
            if not data:
                self.closed = True
                break
            for ev in self.splitter.feed(data):
                fr = self._handle_event(ev)
                if fr is not None:
                    got.append(fr)
        return got

    def next_seq(self):
        return self.recorder.seq + 1

    def wait_for(self, idents, timeout_ms, after_seq, recog_filter=None, predicate=None):
        """等 seq > after_seq 的第一条 ident ∈ idents 且 recog_filter / predicate 通过的帧。

        ``recog_filter``（可选）是 ``frame -> bool``：只看**来源**（帧头 ``recog``）匹配的帧。
        ``None`` = 旧语义（只按 ident 匹配，不筛来源）。场景 DSL 的 ``recog`` / ``recog_is``
        由 ``Run._recog_filter`` 编译成这个谓词（见 README「等待来源过滤」）。
        ``predicate``（可选）是 ``frame -> bool`` 的**内容/类别**谓词
        （卡 `openmir2-move-walk-waitfor-bug`：`frame_class` / `body_text_contains`），
        与 ident、来源过滤**同时满足**才算命中。idents 为 None 表示不按 ident 限制。
        """
        wanted = set(idents) if idents is not None else None
        end = time.time() + timeout_ms / 1000.0
        while True:
            for seq, fr in self.frames:
                if (seq > after_seq and (wanted is None or fr.ident in wanted)
                        and (recog_filter is None or recog_filter(fr))
                        and (predicate is None or predicate(fr))):
                    return seq, fr
            remain = end - time.time()
            if remain <= 0:
                return None
            self.pump(min(100, int(remain * 1000)))

    def wait_frames(self, count, idents, timeout_ms, recog_filter=None):
        """等累计帧数 >= count 且 idents 全部出现过（含等待前已收到的帧）。

        ``recog_filter`` 只作用于「idents 是否都出现过」；``count`` 仍是连接累计帧数
        （不过滤），保持旧口径。
        """
        required = set(idents or [])
        end = time.time() + timeout_ms / 1000.0
        while True:
            seen = {fr.ident for _, fr in self.frames
                    if recog_filter is None or recog_filter(fr)}
            if len(self.frames) >= count and required <= seen:
                return True
            remain = end - time.time()
            if remain <= 0:
                return False
            self.pump(min(100, int(remain * 1000)))

    def wait_idents(self, idents, timeout_ms, recog_filter=None):
        """等 idents **全部**出现过（累计口径，含等待前已收到的帧）；超时返回差集。

        返回 (missing, waited_ms)：missing 为空 = 全部到齐。与 wait_for 的区别：
        wait_for 只认本步开始之后的第一条（任一命中），本方法不设 seq 下界、要求全到。
        """
        required = set(idents)
        t0 = time.time()
        deadline = t0 + timeout_ms / 1000.0
        while True:
            missing = sorted(required - {fr.ident for _, fr in self.frames
                                         if recog_filter is None or recog_filter(fr)})
            now = time.time()
            if not missing or now >= deadline:
                return missing, int((now - t0) * 1000)
            self.pump(min(100, max(1, int((deadline - now) * 1000))))


# ==========================================================================
# 场景 DSL
# ==========================================================================
STEP_META_KEYS = {"timeout_ms", "note", "delay_ms", "session"}
ACTION_KEYS = {"send", "wait_for", "wait_frames", "wait_idents", "sleep",
               "say", "click_npc", "dlg_select", "dlg_select_any", "repeat", "newchr",
               "kill", "relogin", "eat_additems", "walk", "expect_recipients"}
#: `ClientItem.WritePacket`（`src/OpenMir2/Packets/ClientPackets/ClientItem.cs`）定长 124B：
#: `Name`@0 = 1B 长度 + 14B 定长 GBK、`MakeIndex`@100 = i32 LE。
#: **与 `tools/probe/param_discovery.py` 同一契约**；`--selftest` 的 `dsl-eat-additems`
#: 断言两边常量相等（防两处各写一份漂移）。
BAG_RECORD_LEN = 124
BAG_NAME_LEN = 14
BAG_RECORD_NAME_OFF = 0
BAG_RECORD_MAKEINDEX_OFF = 100


def decode_additem_client_item(frame):
    """`SM_ADDITEM(200)` 帧 → `{name, make_index, raw}`（124B ClientItem，fail-closed）。

    `SendAddItem` 的尾 = `EDCode.EncodeBuffer(ClientItem)`。坏帧（解码后长度 ≠124 /
    Name 长度越界 / 非 GBK / 空名 / `MakeIndex <= 0`）一律 `StepFailure`——
    **不跳过、不猜、不回落 0**（否则会把"解不出"伪装成"吃了个空号"）。
    """
    body = frame.body_decoded
    if len(body) != BAG_RECORD_LEN:
        try:
            body = decode_bytes(frame.body, strict=True)
        except FrameError:
            body = frame.body_decoded
    if len(body) != BAG_RECORD_LEN:
        raise StepFailure(
            "eat_additems: SM_ADDITEM(%s) body 解码后 %dB != %dB（EDCode(ClientItem) 契约不符；"
            "body_hex=%s）"
            % (frame.ident, len(body), BAG_RECORD_LEN, frame.body.hex()))
    name_len = body[BAG_RECORD_NAME_OFF]
    if name_len > BAG_NAME_LEN:
        raise StepFailure(
            "eat_additems: Name 长度 %d > %d（ClientItem 定长 14，fail-closed）"
            % (name_len, BAG_NAME_LEN))
    name_bytes = body[BAG_RECORD_NAME_OFF + 1:BAG_RECORD_NAME_OFF + 1 + name_len]
    try:
        name = name_bytes.decode("gbk")
    except UnicodeDecodeError as ex:
        raise StepFailure("eat_additems: Name 不是合法 GBK：%s" % ex)
    if not name:
        raise StepFailure("eat_additems: Name 为空（空槽不该出现在 SM_ADDITEM）")
    make_index = int.from_bytes(
        body[BAG_RECORD_MAKEINDEX_OFF:BAG_RECORD_MAKEINDEX_OFF + 4], "little", signed=True)
    if make_index <= 0:
        raise StepFailure(
            "eat_additems: MakeIndex=%d <= 0（DBSvr 跳过 0；不许拿它发 CM_EAT）" % make_index)
    return {"name": name, "make_index": make_index, "raw": body}


# 场景顶层 `requires` 只认这些夹具值（卡 `openmir2-scenario-fixture-precondition`）：
# 目前只有 `magic`（characters_magic 预置）。未知值 fail-closed，避免「加了值却没生效」假绿。
REQUIRES_KNOWN = ("magic",)


def _need_int(value, where, lo=0, hi=0xFFFF):
    if not isinstance(value, int) or isinstance(value, bool):
        raise ScenarioError("%s must be an int, got %r" % (where, value))
    if value < lo or value > hi:
        raise ScenarioError("%s out of range [%d,%d]: %r" % (where, lo, hi, value))
    return value


def _need_keys(obj, where, required=(), optional=()):
    if not isinstance(obj, dict):
        raise ScenarioError("%s must be an object, got %r" % (where, type(obj).__name__))
    keys = set(obj)
    missing = set(required) - keys
    unknown = keys - set(required) - set(optional)
    if missing:
        raise ScenarioError("%s missing key(s): %s" % (where, sorted(missing)))
    if unknown:
        raise ScenarioError("%s has unknown key(s): %s (fail-closed)" % (where, sorted(unknown)))


#: 场景里可用的**运行期令牌**（卡 `openmir2-probe-runtime-param-last-kill-xy`）。
#: 与静态 `params` 的区别：`params` 在加载期定值；令牌在**执行到该步时**从 `self.state` 取值。
#: 目前 `send` 的 `recog`/`param`/`tag`/`series` 四个字段会在运行期解析令牌
#: （其它动作收到令牌按「无法解析」报 scenario-error）。
RUNTIME_TOKENS = {
    "@last_kill_xy": "最近一次 kill 成功（result=dead）的尸体格 MakeLong(X,Y)；"
                     "kill 未成功/未执行时引用 ⇒ 报错（绝不回落 0、不用静态 params 顶替）",
    "@last_kill_x": "同一尸体格的 X（`LowWord`）——`CM_BUTCH` 的 nParam2",
    "@last_kill_y": "同一尸体格的 Y（`HighWord`）——`CM_BUTCH` 的 nParam3",
    "@last_kill_actor": "被击杀目标的 **ActorId**——`CM_BUTCH` 的 nParam1（Recog）。"
                        "`PlayObject.Operate.cs:702` 的签名是 `(charId, nX, nY, btDir)`，"
                        "Recog **不是**坐标；发坐标进去 `ActorMgr.Get()` 必失败",
}


def resolve_param(value, params, where):
    """把场景参数解析成 int：int 原样；str 先查 params，再按十进制数字。"""
    if isinstance(value, int) and not isinstance(value, bool):
        return value
    if isinstance(value, str):
        if value in params:
            return resolve_param(params[value], params, "params.%s" % value)
        try:
            return int(value, 10)
        except ValueError:
            raise ScenarioError("%s: cannot resolve %r (not a params name or int)" % (where, value))
    raise ScenarioError("%s must be int or params name, got %r" % (where, value))


def resolve_str_param(value, params, where):
    """把场景参数解析成**字符串**：字面量原样；是 params 名则取 params 里的字符串值。"""
    if not isinstance(value, str) or not value:
        raise ScenarioError("%s must be a non-empty string or params name, got %r"
                            % (where, value))
    if value in params:
        v = params[value]
        # `--var k=123` 会被 parse_vars 转成 int（数字串）——名字允许数字，转回字符串即可
        # （长度/字符门仍在调用方校验）。
        if isinstance(v, int) and not isinstance(v, bool):
            return str(v)
        if not isinstance(v, str) or not v:
            raise ScenarioError("%s: params[%r] must resolve to a non-empty string, got %r"
                                % (where, value, v))
        return v
    return value


# ---- NPC 按名/按坐标寻址（卡 openmir2-probe-npc-discovery）------------------------------
#
# `click_npc` 除 actor id / `auto:last_turn` 外新增两种**按可见对象**寻址：
#   * `name:<NPC 名>` —— 匹配 `SM_TURN(10)` 出现帧的名尾 `ShowName`；
#   * `pos:<x>,<y>`   —— 匹配该格的可见对象（`SM_TURN` 的 `Param=x` / `Tag=y`）。
# 两者都必须**唯一命中**：0 个或多于 1 个一律 StepFailure 并列出候选（fail-closed，
# 绝不「挑第一个」，也不回落到 `auto:last_turn`）。
#
# 名尾口径（oracle 同源）：`SM_TURN` 体 = `Encode(8B CharDesc)` [ + `Encode("ShowName/Color")` ]，
# 两段**各自** EDCode（`src/M2Server/Player/PlayObject.Message.cs:1549-1555`；
# Rust 侧 `mir2-rs/bins/game-svr/src/downlink.rs` 的 `turn_pair`）。`CM_TURN` 下行路径无名尾
# （`turn_pair_nameless`）⇒ 该对象 `name=None`，只能按 pos/actor 寻址。
SM_TURN_DESC_CHARS = 11   # Encode(8B CharDesc) = 11 字符（mir2frame.encode_bytes 的可逆长度）

# 移动帧族（服务端广播某对象移动）：对象**动过**的证据。值取自 `crates/protocol/src/messages.rs`。
SM_RUSH = 6
SM_RUSHKUNG = 7
SM_BACKSTEP = 9
SM_WALK = 11
SM_RUN = 13
SM_DISAPPEAR = 30
SM_HORSERUN = 5010
MOVE_IDENTS = frozenset({SM_RUSH, SM_RUSHKUNG, SM_BACKSTEP, SM_WALK, SM_RUN, SM_HORSERUN})

# 名尾 = `ShowName/Color`；颜色段必须是十进制（`$X/255`）。**最后一段不是颜色 ⇒ 整个名尾不可信**
# （宁可 `<无名>` 也不截断成前缀名；卡 `openmir2-probe-npc-addressing-followups` 的 N3）。
NAME_TAIL_RE = re.compile(r"^(?P<name>.*)/(?P<color>\d{1,3})$")


def actor_name_tail(frame):
    """`SM_TURN(10)` 体里的原始名尾文本（诊断用；无名尾 ⇒ None）。"""
    body = frame.body or b""
    if len(body) <= SM_TURN_DESC_CHARS:
        return None
    try:
        raw = decode_bytes(body[SM_TURN_DESC_CHARS:], strict=False)
    except FrameError:
        return None
    text = decode_text(raw, "gbk", "replace")
    return text or None


def actor_show_name(frame):
    """从 `SM_TURN(10)` 的体里取 `ShowName`；无名尾或名尾无颜色段 ⇒ None（不截断）。"""
    text = actor_name_tail(frame)
    if text is None:
        return None
    m = NAME_TAIL_RE.match(text)
    if m is None:
        return None
    name = m.group("name").strip()
    return name or None


def display_name_key(name):
    r"""`nearest:` 比较键：**两侧都剥尾部反斜杠**（delphi 名字模板的后缀，见卡
    `openmir2-probe-nearest-name-normalization`）。

    现网 `String.conf` 的 `[String] HumanShowName=%chrname\%guildname\%dearname`
    在无行会/无配偶时把两个空字段也展开，`SM_TURN` 名尾的 ShowName 变成 `名\`（真机
    实测为 `loadbot10\\\`）；oracle 客户端把它当展示名分隔符吃掉，但探针原先按
    **全名精确相等**比较 `track.nearest:<名>` ⇒ 场景写 `loadbot10` 永远 0 候选、
    kill 步拒空打（窗口 2026-12-06 证据 `window-20261206/s4-blocked-200847/`）。

    归一**只在比较侧**：不做前缀/子串/包含匹配（`loadbot1` 不得命中 `loadbot10`），
    也不改写帧里的原始名字（证据保持原文）。
    """
    return (name or "").rstrip("\\")


def scan_actors(frames, self_actor):
    """扫一遍帧流，返回 `(rows, order)`：**当前可见**对象 + 每对象的动态证据。

    `frames` 是 `Conn.frames`（`[(seq, Frame), ...]`）。口径（**启发式，不是协议级类型判定**）：
      * `SM_TURN(10)` = 出现/刷新帧（`Recog=actor id`、`Param=x`、`Tag=y`、可选名尾）；
      * `MOVE_IDENTS` 任一 = 该对象**动过**（`moves += 1`，坐标取该帧 `Param/Tag`）；
      * `SM_DISAPPEAR(30)` = 该对象从**当前**可见集移除（再出现则重新加入）；
      * 自身（`self_actor`）永不入集。
    """
    rows = {}
    order = []
    for seq, fr in frames:
        if fr.recog == self_actor:
            continue
        if fr.ident == SM_TURN:
            cur = rows.get(fr.recog)
            if cur is None:
                rows[fr.recog] = {
                    "actor": fr.recog, "name": actor_show_name(fr), "tail": actor_name_tail(fr),
                    "x": fr.param, "y": fr.tag, "first_seq": seq, "last_seq": seq,
                    "moves": 0, "coords": {(fr.param, fr.tag)}, "disappeared": False,
                }
                order.append(fr.recog)
            else:
                cur["name"] = actor_show_name(fr) or cur["name"]
                cur["tail"] = actor_name_tail(fr) or cur["tail"]
                cur["x"], cur["y"], cur["last_seq"] = fr.param, fr.tag, seq
                cur["coords"].add((fr.param, fr.tag))
                cur["disappeared"] = False
        elif fr.ident in MOVE_IDENTS:
            cur = rows.get(fr.recog)
            if cur is not None:
                cur["moves"] += 1
                cur["coords"].add((fr.param, fr.tag))
                cur["x"], cur["y"], cur["last_seq"] = fr.param, fr.tag, seq
        elif fr.ident == SM_DISAPPEAR:
            cur = rows.get(fr.recog)
            if cur is not None:
                cur["disappeared"] = True
                cur["last_seq"] = seq
    return rows, order


def visible_actors(frames, self_actor):
    """**当前可见**对象清单（剔除已 `SM_DISAPPEAR` 的；按 actor id 去重）。"""
    rows, order = scan_actors(frames, self_actor)
    return [rows[a] for a in order if not rows[a]["disappeared"]]


def actor_static(row, snapshot_end_seq):
    """启发式「固定/静态对象」判定 ⇒ `(ok, why)`。

    **三条同时满足**（卡 `openmir2-probe-npc-addressing-followups` 的 N2；协议里没有对象类别字段，
    依据是 `SM_TURN` 体只有 `CharDesc + 名尾`）：
      1. 没有任何移动帧（`moves == 0`）；
      2. 坐标从未变过（出现帧只给过一个格子）；
      3. **首见于玩家登录后的第一份可见快照内**（`first_seq < snapshot_end_seq`，固定 NPC 随地图加载下发，
         怪是后来刷的）。
    """
    if row["moves"]:
        return False, "有移动帧 %d 条" % row["moves"]
    if len(row["coords"]) > 1:
        return False, "坐标变过 %d 处" % len(row["coords"])
    if snapshot_end_seq is None:
        return False, "初始快照界未知（snapshot_end_seq=None）"
    if row["first_seq"] > snapshot_end_seq:
        return False, "首见于 seq=%d，晚于初始快照界 seq=%d" % (row["first_seq"], snapshot_end_seq)
    return True, "静态（无移动帧、坐标不变、首见 seq=%d ≤ 快照界 seq=%d）" % (
        row["first_seq"], snapshot_end_seq)


def format_actors(rows, snapshot_end_seq=None):
    """候选清单（错误信息用）：name/(x,y)/actor + 首见 seq + 移动帧数 (+ 类别/原始名尾)。

    无名对象写 `<无名>` 并附**原始名尾**（N3：名尾没有颜色段时一眼可见，而不是被截断成前缀名）。
    """
    parts = []
    for r in rows:
        seg = "name=%s (%d,%d) actor=%d 首见=seq%d 移动帧=%d" % (
            r.get("name") or "<无名>", r["x"], r["y"], r["actor"],
            r.get("first_seq", -1), r.get("moves", 0))
        if not r.get("name") and r.get("tail"):
            seg += " 原始名尾=%r" % r["tail"][:40]
        if snapshot_end_seq is not None:
            ok, why = actor_static(r, snapshot_end_seq)
            seg += " 类别=%s（%s）" % ("静态" if ok else "活动", why)
        if r.get("dead"):
            seg += " [已死]"
        parts.append(seg)
    return "; ".join(parts) or "<无可见对象>"


# ---- 商人表（MerChant.txt）与 merchant-aware 选靶 -----------------------------------------
#
# 卡 `openmir2-probe-clicknpc-merchantsay-timeout`：`auto:last_turn` 取的是「最近一条非己
# SM_TURN」，怪/玩家/固定非商人 NPC 都会刷新它；点中非 IMerchant 对象时 oracle 的
# `FindMerchant()` 强转抛异常被 Run 吞掉、Rust 走 `NotMerchant` 臂 ⇒ 线缆零帧、5s 超时。
# `auto:merchant` 改为按部署 `Envir/MerChant.txt` 的 `(map, name, x, y)` 唯一匹配一个
# **商人 actor**；0/多命中、读不到表、当前地图未知一律 fail-closed（报错退出，绝不回落到
# `auto:last_turn`，也不挑第一个）。
# `auto:last_turn` 自身也加**商人门**（`_verify_last_turn_merchant`）：发送 CM_CLICKNPC 前
# 按同一张表验证目标为本图商人行；非商人/地图未知/表缺失一律 StepFailure、零 C2S。
#
# 表格式（GBK；部署与两侧窗口件同源）：`地图/商人名 图 x y 显示名 …`——第 2 列是地图文件名
# （与 `SM_NEWMAP(51)` body 同源），第 5 列才是客户端显示名（SM_TURN 名尾）。
MERCHANT_TABLE_ENV = "MIR2_PROBE_MERCHANT_TABLE"
MERCHANT_TABLE_REL = os.path.join("csharp-root", "M2GameSvr", "Envir", "MerChant.txt")
MERCHANT_TABLE_DEFAULT_ROOT = "E:/tmp/conformance"


def merchant_table_candidates(args=None):
    """MerChant.txt 的查找顺序：显式 `--merchant-table` > env > conformance root > 默认根。

    前两者是**显式配置**：给了但不存在 ⇒ 直接失败（不静默跳过，避免「配了但没读到」）。
    后两者是**部署根推导**：取第一个存在的文件。
    """
    explicit = []
    if args is not None and getattr(args, "merchant_table", None):
        explicit.append(("--merchant-table", args.merchant_table))
    env = os.environ.get(MERCHANT_TABLE_ENV)
    if env:
        explicit.append((MERCHANT_TABLE_ENV, env))
    derived = []
    root = os.environ.get("MIR2_CONFORMANCE_ROOT")
    if root:
        derived.append(os.path.join(root, MERCHANT_TABLE_REL))
    derived.append(os.path.join(MERCHANT_TABLE_DEFAULT_ROOT, MERCHANT_TABLE_REL))
    return explicit, derived


def resolve_merchant_table(args=None):
    """返回第一个可读的 MerChant.txt 路径；显式配置缺失 ⇒ ProbeError（rc=2）。"""
    explicit, derived = merchant_table_candidates(args)
    for source, path in explicit:
        if os.path.isfile(path):
            return path
        raise ProbeError(
            "%s 指向的 MerChant.txt 不存在：%r（auto:merchant 需要商人表；"
            "显式配置不会静默回退）" % (source, path))
    for path in derived:
        if os.path.isfile(path):
            return path
    raise ProbeError(
        "找不到 MerChant.txt（试过：%s）；auto:merchant 需要部署 Envir/MerChant.txt "
        "（可置 MIR2_CONFORMANCE_ROOT，或显式 --merchant-table）⇒ fail-closed"
        % ", ".join(derived))


def parse_merchant_table(path):
    """解析 MerChant.txt ⇒ [{map,x,y,name,line}]；坏行 fail-closed（带行号）。"""
    rows = []
    with open(path, "rb") as fh:
        text = fh.read().decode("gbk", "replace")
    for lineno, line in enumerate(text.splitlines(), 1):
        s = line.strip()
        if not s or s.startswith(";"):
            continue
        parts = s.split()
        if len(parts) < 5:
            raise ProbeError(
                "%s:%d MerChant.txt 行不足 5 列（地图/商人名 图 x y 显示名）：%r"
                % (path, lineno, line))
        map_file, xs, ys, shown = parts[1], parts[2], parts[3], parts[4]
        try:
            x, y = int(xs), int(ys)
        except ValueError:
            raise ProbeError("%s:%d MerChant.txt 坐标不是整数：%r"
                             % (path, lineno, line))
        rows.append({"map": map_file, "x": x, "y": y, "name": shown,
                     "line": lineno})
    return rows


def merchant_rows_for_map(rows, map_file):
    """当前地图的商人行（地图文件名不区分大小写）。"""
    want = (map_file or "").strip().lower()
    if not want:
        return []
    return [r for r in rows if r["map"].strip().lower() == want]


# ---- 多会话：会话标注与收件人集合断言（卡 openmir2-multi-session-probe）-----------------
#
# 口径（卡上设计 comment bec70baf）：
# - 帧行 `conn` 列沿用旧值；多会话时标签为 `<session>.<hop>`（`s1.gamegate`/`s2.selgate`…），
#   单会话旧标签（`gamegate`/`selgate`/`login`）**不含 `.`** ⇒ `session_of` 归 `"main"`。
#   因此 `frames.ndjson` 旧字段逐字节不变，`compare_runs.py` 口径零改动。
# - 断言只吃「帧行 + 谓词」：不推算坐标、不假设 AOI；±N 边界由用例把期望集合直接给出。

RADIUS_CELLS = 12  # `SendRefMsgRange` 的 ±12（`SendRefMsg` 广播面；用例把期望集合喂进来）


def session_of(conn_label):
    """`<session>.<hop>` ⇒ 会话名；无 `.` 的旧标签 ⇒ `"main"`（单会话）。"""
    head, sep, _tail = (conn_label or "").partition(".")
    return head if sep else "main"


def session_label(session, hop):
    """多会话标签：`<session>.<hop>`（`hop` ∈ login/selgate/gamegate）。"""
    return "%s.%s" % (session, hop)


def _run_conn_label(run, hop):
    sid = getattr(run, "session_id", None)
    return session_label(sid, hop) if sid else hop


def within_radius(distance, radius=RADIUS_CELLS):
    """一维 `±N` 判定（含边界）。

    **注意（复审 M-1）**：oracle 的可见范围是**正方形**（`|dx|<=N && |dy|<=N`，
    `BaseObject.Message.cs:399-405`），不是欧氏半径；判「某格是否在视野内」请用
    [`within_square`]，不要把欧氏距离喂给本函数（(12,12) 的欧氏距离 16.97 会被误判为外）。
    """
    return abs(int(distance)) <= int(radius)


def within_square(dx, dy, radius=RADIUS_CELLS):
    """oracle 视野判定：`|dx| <= N && |dy| <= N`（端点在内；正方形，不是欧氏圆）。"""
    return abs(int(dx)) <= int(radius) and abs(int(dy)) <= int(radius)


def _row_matches(row, pred):
    for key in ("ident", "param", "tag", "series"):
        if key in pred and row.get(key) != pred[key]:
            return False
    if "body_text_contains" in pred:
        if pred["body_text_contains"] not in (row.get("body_text") or ""):
            return False
    t_from = pred.get("t_from")
    if t_from is not None and row.get("t_ms", 0) < t_from:
        return False
    t_to = pred.get("t_to")
    if t_to is not None and row.get("t_ms", 0) > t_to:
        return False
    return True


def compile_frame_predicate(plan):
    """把场景 wait 的 `frame_class` / `body_text_contains` 编译成 Frame 谓词。

    与 `_row_matches` 的口径一致：多个条件必须**同时**满足（ident 由 wait_for 另行限制）。
    只在 plan 里出现谓词键时返回可调用对象，否则 None（旧路径零开销）。
    """
    fc = plan.get("frame_class")
    needle = plan.get("body_text_contains")
    want_param = plan.get("param")
    want_tag = plan.get("tag")
    if fc is None and needle is None and want_param is None and want_tag is None:
        return None

    def match(fr):
        if fc is not None and fr.frame_class != fc:
            return False
        if want_param is not None and fr.param != want_param:
            return False
        if want_tag is not None and fr.tag != want_tag:
            return False
        if needle is not None and needle not in decode_text(fr.body_decoded, "gbk", "replace"):
            return False
        return True
    return match


def recipients(rows, pred, sessions=None, statuses=None):
    """命中谓词的帧**分别由哪些会话收到**（会话名有序集合）。

    `sessions` 给了就只计这些会话；`statuses`（`{name: online|offline|closed}`）给了就
    只计 `online`（复审 I-1：连接状态必须能进判定，不能只靠帧是否存在）。
    """
    if sessions is not None and statuses is not None:
        raise ValueError(
            "recipients: sessions 与 statuses 只能给一个（同时给会让 statuses 被静默忽略）")
    if sessions is None and statuses is not None:
        sessions = online_sessions(statuses)
    allowed = set(sessions) if sessions is not None else None
    got = set()
    for row in rows:
        if not _row_matches(row, pred):
            continue
        name = session_of(row.get("conn", ""))
        # 复审 `bc2a5f2b` I-1：给了 statuses 就必须覆盖**所有**出现过的会话；否则未登记
        # 会话的帧会被静默过滤掉，「非 online 会话收到帧」永远观测不到。
        if statuses is not None and name not in statuses:
            raise ValueError(
                "recipients: 帧里的会话 %r 不在 statuses 里（%r）——无法判定 online 与否，"
                "拒绝静默剔除" % (name, sorted(statuses)))
        if allowed is not None and name not in allowed:
            continue
        got.add(name)
    return sorted(got)


def recipient_first_seqs(rows, pred, sessions=None):
    """每个会话**首帧**的 `seq`（用于「三会话都收到且次序一致」类判据）。"""
    allowed = set(sessions) if sessions is not None else None
    out = {}
    for row in rows:
        if not _row_matches(row, pred):
            continue
        name = session_of(row.get("conn", ""))
        if allowed is not None and name not in allowed:
            continue
        seq = row.get("seq")
        if name not in out or (seq is not None and seq < out[name]):
            out[name] = seq
    return out


def assert_recipients(expected, actual):
    """收件人集合断言：`missing`/`extra` 两列都报，绝不「有人收到就算过」。"""
    want, got = set(expected), set(actual)
    missing = sorted(want - got)
    extra = sorted(got - want)
    if missing or extra:
        raise AssertionError(
            "收件人集合不符：missing=%r extra=%r（expected=%r actual=%r）"
            % (missing, extra, sorted(want), sorted(got))
        )


def assert_recipients_with_status(statuses, expected, actual):
    """带连接状态的收件人断言（复审 I-1 的默认口径）。

    1. `expected` 里只保留 `online` 会话（非 online 的不计）；
    2. `actual` 里若出现非 online 会话收到帧 ⇒ 直接报「已断/未连会话仍收帧」（不许静默）。
    """
    unknown_expected = sorted(set(expected) - set(statuses))
    if unknown_expected:
        raise AssertionError(
            "expected 里有未登记连接状态的会话：%r（statuses 必须覆盖所有参与判定的会话，"
            "禁止静默从判据里删掉）" % unknown_expected)
    unknown_actual = sorted(set(actual) - set(statuses))
    if unknown_actual:
        raise AssertionError(
            "actual 里有未登记连接状态的会话：%r（来源不明，拒绝采信）" % unknown_actual)
    live = online_sessions(statuses)
    want = sorted(set(expected) & set(live))
    dead_received = sorted(set(actual) - set(live))
    if dead_received:
        raise AssertionError(
            "非 online 会话收到帧：%r（statuses=%r）" % (dead_received, statuses)
        )
    assert_recipients(want, actual)


def online_sessions(statuses):
    """`{name: "online"|"offline"|"closed"}` ⇒ 参与判定的会话（只有 `online` 计入）。"""
    return sorted(name for name, st in statuses.items() if st == "online")


def load_scenario(path):
    try:
        with open(path, "r", encoding="utf-8") as fh:
            data = json.load(fh)
    except OSError as ex:
        raise ScenarioError("cannot read scenario %s: %s" % (path, ex))
    except ValueError as ex:
        raise ScenarioError("scenario %s is not valid JSON: %s" % (path, ex))
    # `computed` 是给 tools/probe/param_discovery.py 的**声明性注记**（场景声明 + 已推导量的算术），
    # 不是步骤 DSL：probe 不读它，无新 step 类型、不改 send/wait 语义。放行只是为了让带声明的场景
    # 仍能被 --check-scenario / 真跑加载（否则会被下面的 unknown key 拒绝）。
    _need_keys(data, "scenario", required=("name", "steps"),
               optional=("description", "params", "required", "computed",
                         "placement", "discovery", "blocked", "requires", "inventory",
                         "assets", "sessions"))
    if not isinstance(data["name"], str) or not data["name"]:
        raise ScenarioError("scenario.name must be a non-empty string")
    params = data.get("params") or {}
    if not isinstance(params, dict):
        raise ScenarioError("scenario.params must be an object")
    if not isinstance(data["steps"], list) or not data["steps"]:
        raise ScenarioError("scenario.steps must be a non-empty list")
    req = data.get("required")
    if req is not None:
        if not isinstance(req, list):
            raise ScenarioError("scenario.required must be a list of var names")
        for name in req:
            if not isinstance(name, str) or not name:
                raise ScenarioError("scenario.required[] must be non-empty strings, got %r" % (name,))
        dup = sorted({n for n in req if req.count(n) > 1})
        if dup:
            raise ScenarioError("scenario.required has duplicates: %s" % dup)
    _check_placement(data.get("placement"))
    _check_discovery(data.get("discovery"))
    _check_blocked(data.get("blocked"))
    _check_requires(data.get("requires"))
    _check_inventory(data.get("inventory"))
    _check_assets(data.get("assets"))
    _check_sessions(data.get("sessions"))
    return data


SESSION_NAME_RE = re.compile(r"^[A-Za-z0-9_]+$")


def _check_sessions(sessions):
    """多会话场景顶层 `sessions`：2..8 个唯一会话名（fail-closed）。"""
    if sessions is None:
        return
    if not isinstance(sessions, list) or not (2 <= len(sessions) <= 8):
        raise ScenarioError("scenario.sessions must be a list of 2..8 session names")
    seen = set()
    for i, name in enumerate(sessions):
        if not isinstance(name, str) or not SESSION_NAME_RE.match(name):
            raise ScenarioError("scenario.sessions[%d]=%r is not a valid session name "
                                "(allowed [A-Za-z0-9_]+)" % (i, name))
        if name in seen:
            raise ScenarioError("scenario.sessions contains duplicate name %r" % name)
        seen.add(name)


def _check_placement(pl):
    """`scenario.placement` 的**形状**校验（本驱动器不做预置位，只负责别让坏声明溜过去）。

    预置位由 `tools/conformance/card_window.py` 在开窗前改**测试库**的
    `characters.MapName/CX/CY` 完成（卡 `openmir2-window-character-placement`）；
    这里只校验形状，并在声明存在时提示「本驱动器不应用它」——避免有人直接跑 probe
    就以为预置已经生效。
    """
    if pl is None:
        return
    _need_keys(pl, "scenario.placement", required=("map", "x", "y"), optional=("note",))
    if not isinstance(pl["map"], str) or not pl["map"]:
        raise ScenarioError("scenario.placement.map must be a non-empty string")
    if len(pl["map"]) > 10:
        raise ScenarioError("scenario.placement.map %r is longer than 10 chars "
                            "(characters.MapName is varchar(10))" % pl["map"])
    if not all(("a" <= c <= "z") or ("A" <= c <= "Z") or ("0" <= c <= "9") or c == "_"
               for c in pl["map"]):
        raise ScenarioError("scenario.placement.map %r must match [A-Za-z0-9_]{1,10} "
                            "(same rule as tools/conformance/card_window.py)" % pl["map"])
    _need_int(pl["x"], "scenario.placement.x", 0, 0xFFFF)
    _need_int(pl["y"], "scenario.placement.y", 0, 0xFFFF)
    if pl.get("note") is not None and not isinstance(pl["note"], str):
        raise ScenarioError("scenario.placement.note must be a string")
    print("note: scenario.placement 声明了 map=%s x=%s y=%s，但**本驱动器不预置位**"
          "（由 tools/conformance/card_window.py 在起栈前改测试库完成）"
          % (pl["map"], pl["x"], pl["y"]), file=sys.stderr)


def _check_discovery(decl):
    """`scenario.discovery` 的**形状**校验（本驱动器不做发现，只负责别让坏声明溜过去）。

    语义：场景可以声明发现阶段该用哪个采集场景（确定性 `name:` 寻址），由
    `tools/conformance/card_window.py` 的采集器采用（卡
    `openmir2-world-ecs-s4d3-p6a-modules` 的 collector 后续）。形状（与 card_window.py
    的 `scenario_discovery()` 同口径，两处各自 fail-closed）::

        "discovery": {"scenario": "<repo 相对/绝对路径>", "note": "<可选 str>"}

    本驱动器**不解析路径、不校验文件存在**（发现由窗口工具跑）；只做形状校验并提示
    「本驱动器不使用它」——避免有人直接跑 probe 就以为声明生效。
    """
    if decl is None:
        return
    _need_keys(decl, "scenario.discovery", required=("scenario",), optional=("note",))
    if not isinstance(decl["scenario"], str) or not decl["scenario"].strip():
        raise ScenarioError("scenario.discovery.scenario must be a non-empty string")
    if decl.get("note") is not None and not isinstance(decl["note"], str):
        raise ScenarioError("scenario.discovery.note must be a string")
    print("note: scenario.discovery 声明了采集场景 %s，但**本驱动器不使用它**"
          "（由 tools/conformance/card_window.py 的 discovery 阶段采用）"
          % decl["scenario"], file=sys.stderr)


def _check_blocked(bl):
    """`scenario.blocked` 的**形状**校验：合法 ⇒ 放行（rc=0），结构非法 ⇒ ScenarioError（rc=2）。

    语义：场景可以声明自己被**封存**——形状合法、能加载、能过 `--check-scenario`，但**不可跑**。
    「为什么跑不了 / 缺什么夹具」必须写在**顶层机器可读字段**里，而不是只写在 `description`
    人话里（窗口批次读不到人话，本日已三次「文字写了但机判不拦」的假绿）。

    schema（顶层 `blocked`）：:

        "blocked": {"reason": "<非空 str>",
                    "missing_fixture": "<str，可选>",
                    "not_in_run3_reason": "<非空 str|object，可选>"}

    * `reason` 必填、非空字符串（缺/空/非字符串 ⇒ rc=2 点名 `scenario.blocked.reason`）；
    * `missing_fixture` 可选，给了就必须是**非空**字符串（空串按「没写」处理会掩盖信息，fail-closed）；
    * `not_in_run3_reason` 可选，给了就必须**非空**（字符串或对象）；它是
      `tools/window/blocked_sources_check.py:591` 读取的结构化封存理由（`{reason, evidence[]}`），
      **接受该键的结构化形态；纯文本的取舍由 `tools/window/blocked_sources_check.py` 深门判定
      （本驱动为浅层装载器）**（卡 `openmir2-probe-blocked-schema-align`）；空串/空对象/其它类型
      ⇒ rc=2 点名本键（不放宽）；
    * 未知键 fail-closed（与 `scenario.placement` 同口径）。

    消费侧：`tools/conformance/card_window.py` 在起栈前见到 `blocked` 一律 rc=2，不建 out、
    不起栈、不写 report —— 从产物层杜绝「跑了一份 BLOCKED 场景」。本驱动器只校验形状，
    `blocked` 场景的 `--check-scenario` 仍是 rc=0（它是形状合法的场景，只是不可跑）。
    """
    if bl is None:
        return
    _need_keys(bl, "scenario.blocked", required=("reason",),
               optional=("missing_fixture", "not_in_run3_reason"))
    reason = bl["reason"]
    if not isinstance(reason, str) or not reason.strip():
        raise ScenarioError("scenario.blocked.reason must be a non-empty string, got %r"
                            % (reason,))
    mf = bl.get("missing_fixture")
    if mf is not None and (not isinstance(mf, str) or not mf.strip()):
        raise ScenarioError("scenario.blocked.missing_fixture must be a non-empty string "
                            "when present, got %r" % (mf,))
    # 卡 `openmir2-probe-blocked-schema-align`（口径订正：参照 `blocked_sources_check.py:591`，
    # 不是 scenario_manifest_gate）：`not_in_run3_reason` 是那边读取的**结构化**封存理由
    # （`{reason, evidence[]}`）。本驱动器过去把它当未知键拒绝 ⇒ 同一场景一个门合法、另一个
    # 门 rc=2。这里只补「接受 + 非空」，不放宽：空串/空对象/其它类型仍点名本键 fail-closed。
    nr3 = bl.get("not_in_run3_reason")
    if nr3 is not None:
        nr3_ok = ((isinstance(nr3, str) and bool(nr3.strip()))
                  or (isinstance(nr3, dict) and bool(nr3)))
        if not nr3_ok:
            raise ScenarioError("scenario.blocked.not_in_run3_reason must be a non-empty "
                                "string or object, got %r" % (nr3,))


def _check_requires(rq):
    """`scenario.requires` 的**形状**校验（卡 `openmir2-scenario-fixture-precondition`）。

    语义：场景显式声明「跑我需要的 DB 夹具」（目前只认 `magic`）。**本驱动器不预置夹具、
    也没有 profile 概念**，所以只校验形状；「生效 profile 里有没有对应段」由
    `tools/conformance/card_window.py` 在**加载期**核（缺段 ⇒ rc=2 并点名，dry-run 与真跑同路径）。

    形状（fail-closed，与 `placement`/`blocked` 同口径）：
      * `requires` 必须是非空、无重复的非空字符串数组；
      * 只认 `magic`；未知值点名（拼错/未实现的值不许被静默忽略）。
    """
    if rq is None:
        return
    if (not isinstance(rq, list) or not rq
            or any(not isinstance(x, str) or not x for x in rq)):
        raise ScenarioError("scenario.requires must be a non-empty array of non-empty "
                            "strings, got %r" % (rq,))
    dup = sorted({x for x in rq if rq.count(x) > 1})
    if dup:
        raise ScenarioError("scenario.requires has duplicates: %s" % dup)
    unknown = [x for x in rq if x not in REQUIRES_KNOWN]
    if unknown:
        raise ScenarioError("scenario.requires has unknown fixture(s): %s "
                            "(only %s is implemented; fail-closed)"
                            % (unknown, list(REQUIRES_KNOWN)))


def _check_inventory(inv):
    """`scenario.inventory` 的**形状**校验（卡 `openmir2-inventory-fixture-reachability`）。

    语义：场景**自描述**背包夹具（要哪些物品、放哪个槽），内容全在场景里，不需要 profile 段；
    真正写入由 `tools/conformance/card_window.py` 的 `run_inventory` 在 restore 之后、起栈之前做
    （缺 `db.characters_db`/`char_name`/模板不存在/槽位被占 ⇒ 那边 rc=2 点名）。

    本驱动器只校验形状（与 `placement`/`blocked` 同口径 fail-closed）。
    """
    if inv is None:
        return
    required = ("index", "make_index", "position")
    optional = ("std_mode", "ani_count", "dura", "dura_max", "note")
    if not isinstance(inv, list) or not inv:
        raise ScenarioError("scenario.inventory must be a non-empty array, got %r" % (inv,))
    seen_pos, seen_make = set(), set()
    for i, item in enumerate(inv):
        where = "scenario.inventory[%d]" % i
        if not isinstance(item, dict):
            raise ScenarioError("%s must be an object, got %r" % (where, item))
        bad = set(item) - set(required) - set(optional)
        if bad:
            raise ScenarioError("%s has unknown key(s): %s" % (where, sorted(bad)))
        missing = [k for k in required if k not in item]
        if missing:
            raise ScenarioError("%s missing required key(s): %s" % (where, missing))
        for key in required + optional:
            v = item.get(key)
            if v is None or key == "note":
                continue
            if not isinstance(v, int) or isinstance(v, bool):
                raise ScenarioError("%s.%s must be an int, got %r" % (where, key, v))
            if v < 0 or v > 0xFFFFFFFF:
                raise ScenarioError("%s.%s out of range: %r" % (where, key, v))
        note = item.get("note")
        if note is not None and not isinstance(note, str):
            raise ScenarioError("%s.note must be a string, got %r" % (where, note))
        pos = int(item["position"])
        if pos > 45:
            raise ScenarioError("%s.position=%d out of range (0..45)" % (where, pos))
        if pos in seen_pos:
            raise ScenarioError("%s.position=%d duplicated" % (where, pos))
        seen_pos.add(pos)
        mk = int(item["make_index"])
        if mk <= 0:
            raise ScenarioError("%s.make_index must be > 0 (DBSvr skips 0)" % where)
        if mk in seen_make:
            raise ScenarioError("%s.make_index=%d duplicated" % (where, mk))
        seen_make.add(mk)


def _encode_send_body(val, where, params=None):
    given = [k for k in ("text", "raw_hex", "text_from") if k in val]
    if len(given) != 1:
        raise ScenarioError("%s needs exactly one of text/raw_hex/text_from, got %s"
                            % (where, sorted(given)))
    if "text_from" in val:
        name = val["text_from"]
        if not isinstance(name, str) or not name:
            raise ScenarioError("%s.text_from must be a non-empty param name" % where)
        if not params or name not in params:
            raise ScenarioError("%s.text_from: param %r is not defined (fail-closed)" % (where, name))
        text = params[name]
        text = text if isinstance(text, str) else str(text)
        if not text:
            raise ScenarioError("%s.text_from: param %r is empty" % (where, name))
        return text.encode("gbk")   # 原始 GBK；EDCode 由 build_c2s_frame 统一做（别再预编码）
    if "text" in val:
        text = val["text"]
        if not isinstance(text, str):
            raise ScenarioError("%s.text must be a string" % where)
        # 字面量：不与 params 做任何替换（要参数化文本请用 text_from）
        return text.encode("gbk")   # 原始 GBK；EDCode 由 build_c2s_frame 统一做
    raw = val["raw_hex"]
    if not isinstance(raw, str):
        raise ScenarioError("%s.raw_hex must be a hex string" % where)
    try:
        return bytes.fromhex(raw)
    except ValueError as ex:
        raise ScenarioError("%s.raw_hex is not valid hex: %s" % (where, ex))


#: `recog_is` 只认这两值（相对**自身** ActorId 的来源分类）。
RECOG_IS_VALUES = ("self", "other")

#: 「页面」帧：说词 `SM_MERCHANTSAY(643)` / 对话框 `SM_MENU_OK(767)`——body 文本里可能带
#: `<文字/@label>` 链接。`dlg_select_any` 只在**当前页**的链接里选候选（fail-closed）。
PAGE_LINK_IDENTS = frozenset({643, 767})
_PAGE_LINK_RE = re.compile(r"<([^<>]*)/(@[A-Za-z0-9_]+)>")


def parse_page_links(text):
    """从一页文本抽 `<文字/@label>` 链接（出现序、去重）。"""
    out = []
    for m in _PAGE_LINK_RE.finditer(text or ""):
        lab = m.group(2)
        if lab not in out:
            out.append(lab)
    return out


def choose_link(candidates, links):
    """按候选顺序返回第一个出现在 `links` 里的候选（大小写不敏感）；全不中 ⇒ None。"""
    lower = {x.lower() for x in links}
    for c in candidates:
        if c.lower() in lower:
            return c
    return None


def _plan_recog_filter(val, where, params, out):
    """把等待动作里的可选来源过滤键编译进 plan（形状/互斥 fail-closed）。

    **两个键都不写 = 旧语义逐字节不变**（`plan` 里不会多出 recog/recog_is）：
      * ``recog``：int 或 params 名（加载期 `resolve_param` + i32 范围，与 `send.recog`
        同口径），按帧头 ``recog`` **精确匹配**（例：SM_STRUCK 的目标 ActorId）；
      * ``recog_is``：``"self"`` / ``"other"``，与 ``run.state["self_actor"]``（进世界
        ``SM_LOGON(50).recog``）比较；运行期还不知道自身 ActorId 时 **fail-closed**。
    两者**互斥**（同时写 = 想不清跟谁比）。
    """
    if not isinstance(val, dict):
        return
    has_recog = "recog" in val
    has_is = "recog_is" in val
    if has_recog and has_is:
        raise ScenarioError("%s: recog and recog_is are mutually exclusive (fail-closed)"
                            % where)
    if has_recog:
        out["recog"] = _need_int(resolve_param(val["recog"], params, where + ".recog"),
                                 where + ".recog", -0x80000000, 0x7FFFFFFF)
    if has_is:
        isv = val["recog_is"]
        if isv not in RECOG_IS_VALUES:
            raise ScenarioError("%s.recog_is must be one of %s, got %r (fail-closed)"
                                % (where, list(RECOG_IS_VALUES), isv))
        out["recog_is"] = isv


def plan_step(step, index, params, depth=0):
    """校验并把一步场景展开成可执行动作（不依赖运行期状态）。

    `depth` 只服务 `repeat` 的嵌套上限（≤3 层，fail-closed）。
    """
    where = "steps[%s]" % (index,)
    if not isinstance(step, dict):
        raise ScenarioError("%s must be an object" % where)
    actions = [k for k in step if k in ACTION_KEYS]
    if len(actions) != 1:
        raise ScenarioError("%s must have exactly one action key %s, got %s"
                            % (where, sorted(ACTION_KEYS), sorted(actions)))
    unknown = set(step) - ACTION_KEYS - STEP_META_KEYS
    if unknown:
        raise ScenarioError("%s has unknown key(s): %s (fail-closed)" % (where, sorted(unknown)))
    action = actions[0]
    timeout_ms = step.get("timeout_ms")
    if timeout_ms is not None:
        timeout_ms = _need_int(timeout_ms, where + ".timeout_ms", 0, 3600000)
    delay_ms = step.get("delay_ms")
    if delay_ms is not None:
        delay_ms = _need_int(delay_ms, where + ".delay_ms", 0, 3600000)
    note = step.get("note", "")
    if not isinstance(note, str):
        raise ScenarioError("%s.note must be a string" % where)
    out = {"index": index, "kind": action, "timeout_ms": timeout_ms,
           "delay_ms": delay_ms, "note": note}
    sess = step.get("session")
    if sess is not None:
        if not isinstance(sess, str) or not SESSION_NAME_RE.match(sess):
            raise ScenarioError("%s.session must be a session name [A-Za-z0-9_]+" % where)
        out["session"] = sess

    val = step[action]
    if action == "relogin":
        # **「同一账号再登录」驱动步**（卡 `openmir2-softclose-reconnect-scenario`）。
        #
        # 为什么需要它：`CM_SOFTCLOSE` 之后客户端 socket 断开，而本驱动器一次 run 只有**一条**
        # login→selgate→gamegate 链 ⇒ 场景 DSL 无法表达「断开后用同一 account 再登录」，
        # `openmir2-softclose-cleanup-residue` 的两项真机判据永远跑不了。
        #
        # **不改协议语义**：运行期只是关掉当前 GameGate 连接、settle 一下、把**与首登完全相同**
        # 的三条链函数再走一遍（`do_login_gate`/`do_select_char`/`do_enter_world`），不构造任何
        # 新帧。第二段的 conn 打 `phase="login2"/"selgate2"/"gamegate2"`，`frames.ndjson` 的
        # `phase` 列因此能区分两段（`conn` 标签保持 `gamegate`，自动握手与首登同路径）。
        #
        # **`assert_same_actor`（默认 true）是判据的前提断言**：若第二段拿到的 ActorId 与第一段
        # 不同，「重连后名字/行会是新值」这条判据**恒真**（旧展示表根本没命中）⇒ 假绿。
        # 前提不成立必须让 run 红，而不是留给人事后看。
        _need_keys(val, where + ".relogin", required=(),
                   optional=("settle_ms", "assert_same_actor"))
        out["settle_ms"] = _need_int(val.get("settle_ms", 1500),
                                     where + ".relogin.settle_ms", 0, 600000)
        asa = val.get("assert_same_actor", True)
        if not isinstance(asa, bool):
            raise ScenarioError("%s.relogin.assert_same_actor must be a bool, got %r"
                                % (where, asa))
        out["assert_same_actor"] = asa
    elif action == "walk":
        # 走位步（卡 `openmir2-probe-walk-step`）：DSL 只给**目标格**，运行期按实测自身格
        # 动态生成 8 向单格 `CM_WALK(3011)`。为什么需要它：登录/重登落点是出生点 ±2 的随机格
        # （`src/GameSrv/Word/WorldServer.cs:339-340`），`MapName/CX/CY/Home*` 写库都不决定落点
        # ⇒ 场景里的 `send 3011` 常量坐标到不了指定格。
        _need_keys(val, where + ".walk", required=(),
                   optional=("to", "waypoints", "interval_ms", "max_steps"))
        has_to, has_wp = "to" in val, "waypoints" in val
        if has_to == has_wp:
            raise ScenarioError(
                "%s.walk: `to` 与 `waypoints` 必须二选一（有且只有一个）" % where)

        def _xy(raw, what):
            if not isinstance(raw, list) or len(raw) != 2:
                raise ScenarioError("%s: 必须是 [x, y] 两个整数，得到 %r" % (what, raw))
            if isinstance(raw[0], bool) or isinstance(raw[1], bool):
                raise ScenarioError("%s: bool 不是坐标" % what)
            return [_need_int(raw[0], what + ".x", 0, 0xFFFF),
                    _need_int(raw[1], what + ".y", 0, 0xFFFF)]

        if has_to:
            out["waypoints"] = [_xy(val["to"], where + ".walk.to")]
        else:
            wps = val["waypoints"]
            if not isinstance(wps, list) or not wps:
                raise ScenarioError("%s.walk.waypoints 必须是非空 [[x,y], ...]" % where)
            out["waypoints"] = [_xy(w, "%s.walk.waypoints[%d]" % (where, i))
                                for i, w in enumerate(wps)]
        # 部署 `WalkIntervalTime=600`（Server.conf:328）；低于它 oracle 回 movfail，且
        # `MaxWalkMsgCount=1`+`KickOverSpeed=1`+`OverSpeedKickCount=2`（Server.conf:321/406/407）
        # ⇒ 连续超速会被踢。下限钉 600。
        out["interval_ms"] = _need_int(val.get("interval_ms", 700),
                                       where + ".walk.interval_ms", 600, 5000)
        out["max_steps"] = _need_int(val.get("max_steps", 64),
                                     where + ".walk.max_steps", 1, 512)
        out["ident"] = CM_WALK
        if timeout_ms is not None:
            out["timeout_ms"] = timeout_ms
    elif action == "send":
        _need_keys(val, where + ".send", required=("ident",),
                   optional=("recog", "param", "tag", "series", "text", "raw_hex", "text_from"))
        out["ident"] = _need_int(val["ident"], where + ".send.ident")
        # recog/param/tag/series 与其它动作同口径：先 resolve_param（可写 params 名），
        # 再在 plan 期做范围校验（recog=i32，其余 u16）。否则要等到发送时 pack_header
        # 才抛 FrameError，被归类成 frame-parse(2) 而不是 scenario-error(2)。PRB-4。
        # `recog` / `param` / `tag` / `series` 都可以写**运行期令牌**（`@last_kill_*`）：
        # 加载期只校验**名字**（值要等 kill 步真的跑过），拼错在这里就拒并列出可用令牌。
        ranges = {"recog": (-0x80000000, 0x7FFFFFFF), "param": (0, 0xFFFF),
                  "tag": (0, 0xFFFF), "series": (0, 0xFFFF)}
        for name, (lo, hi) in ranges.items():
            v = val.get(name, 0)
            if isinstance(v, str) and v.startswith("@"):
                if v not in RUNTIME_TOKENS:
                    raise ScenarioError(
                        "%s.send.%s: 未知运行期令牌 %r（可用：%s）"
                        % (where, name, v, ", ".join(sorted(RUNTIME_TOKENS))))
                out[name + "_token"] = v
                out[name] = None
            else:
                out[name] = _need_int(resolve_param(v, params, where + ".send." + name),
                                      where + ".send." + name, lo, hi)
        out["body"] = (_encode_send_body(val, where + ".send", params)
                       if ("text" in val or "raw_hex" in val or "text_from" in val) else b"")
    elif action == "eat_additems":
        # **C1' 造件流水装置**：把最近 `count` 条 `SM_ADDITEM(200)` 解成 ClientItem
        # （124B：`Name`@0 / `MakeIndex`@100），再逐件发 `CM_EAT(1006)`——
        # **`recog = MakeIndex`、body = 物品名（GBK）**，与 `scenarios/eat_item.json` 的既有
        # 线格式一致（服务端 `handle_eat_cmd` 读 `Recog` 当 `make_index`、`tail` 只做名字）。
        _need_keys(val, where + ".eat_additems", required=(),
                   optional=("count", "idents", "interval_ms", "timeout_ms"))
        out["count"] = _need_int(val.get("count", 6), where + ".eat_additems.count", 1, 64)
        idents = val.get("idents", [SM_ADDITEM])
        if isinstance(idents, int) and not isinstance(idents, bool):
            idents = [idents]
        if not isinstance(idents, list) or not idents:
            raise ScenarioError("%s.eat_additems.idents must be a non-empty list of ints" % where)
        out["idents"] = [_need_int(x, where + ".eat_additems.idents[]", 0, 0xFFFF)
                         for x in idents]
        out["interval_ms"] = _need_int(val.get("interval_ms", 900),
                                       where + ".eat_additems.interval_ms", 0, 60000)
        out["timeout_ms"] = _need_int(val.get("timeout_ms", 4000),
                                      where + ".eat_additems.timeout_ms", 1, 600000)
    elif action == "kill":
        # 击杀步（卡 `openmir2-probe-kill-step`）：把活体夹具刷出的目标打到死亡。
        # 语义关键（别写反）：`CM_HIT(3014)` 的 **recog 是自身坐标**（PlayObject.Attack.cs:883
        # `nX == CurrX && nY == CurrY`），`tag` 是朝向；目标由 `GetPoseCreate()` 按**状态化
        # Dir** 取正前方格（PlayObject.Attack.cs:26）。所以本步先 `CM_TURN` 转身、再按同一
        # 朝向连击；`target_xy` 必须与 `self_pos` 八向相邻，否则加载期就拒（不猜）。
        _need_keys(val, where + ".kill", required=(),
                   optional=("target_xy", "track", "max_retries", "self_pos", "ident",
                             "turn_ident", "max_swings", "interval_ms", "wait_ident"))
        if "track" in val and "target_xy" in val:
            raise ScenarioError(
                "%s.kill: target_xy（固定格）与 track（按目标当前坐标寻靶）互斥，选一种" % where)
        if "track" not in val and "target_xy" not in val:
            raise ScenarioError(
                "%s.kill missing key: target_xy（固定前方格，旧模式）或 track（nearest:<名>/actor:<id>，"
                "寻靶模式）之一" % where)
        if "track" in val:
            t = val["track"]
            if not isinstance(t, str):
                raise ScenarioError("%s.kill.track 必须是字符串（nearest:<名> / actor:<id>）" % where)
            if t.startswith("nearest:"):
                nm = t[len("nearest:"):].strip()
                if not nm:
                    raise ScenarioError("%s.kill.track: `nearest:` 后必须跟名字" % where)
                out["track"] = {"kind": "nearest", "name": nm}
            elif t.startswith("actor:"):
                aid = _need_int(resolve_param(t[len("actor:"):], params, where + ".kill.track"),
                                where + ".kill.track", -0x80000000, 0x7FFFFFFF)
                out["track"] = {"kind": "actor", "actor": aid}
            else:
                raise ScenarioError(
                    "%s.kill.track 只认 nearest:<名> 或 actor:<id>，得到 %r" % (where, t))
            # 出手前复核「目标走开」时重算的次数上限（卡 openmir2-probe-kill-track-target）。
            out["max_retries"] = _need_int(val.get("max_retries", 3),
                                           where + ".kill.max_retries", 0, 10)
        # review `ad28d643` F1：kill 的时长只由 max_swings×interval_ms 决定；通用
        # `timeout_ms` 在这里**不被读取**——静默收下会让人以为它生效（与 repeat 同口径：拒）。
        if timeout_ms is not None:
            raise ScenarioError(
                "%s.kill does not accept timeout_ms (duration = max_swings × interval_ms); "
                "删掉它或改用 max_swings/interval_ms" % where)
        if "target_xy" in val:
            out["target_xy"] = _need_int(
                resolve_param(val["target_xy"], params, where + ".kill.target_xy"),
                where + ".kill.target_xy", 0, 0xFFFFFFFF)
        else:
            out["target_xy"] = 0   # 寻靶模式：运行期按目标当前帧解析
        raw_self = val.get("self_pos")
        if raw_self is None:
            if "self_pos" not in params:
                raise ScenarioError(
                    "%s.kill: 需要 self_pos（MakeLong(自身X,自身Y)）——声明在 params/required "
                    "里或在本步写 self_pos；没有它算不出朝向（CM_HIT 取目标用状态化 Dir）"
                    % where)
            raw_self = "self_pos"
        out["self_pos"] = _need_int(
            resolve_param(raw_self, params, where + ".kill.self_pos"),
            where + ".kill.self_pos", 0, 0xFFFFFFFF)
        out["ident"] = _need_int(resolve_param(val.get("ident", CM_HIT), params,
                                               where + ".kill.ident"),
                                 where + ".kill.ident", 0, 0xFFFF)
        out["turn_ident"] = _need_int(resolve_param(val.get("turn_ident", CM_TURN), params,
                                                    where + ".kill.turn_ident"),
                                      where + ".kill.turn_ident", 0, 0xFFFF)
        out["max_swings"] = _need_int(val.get("max_swings", 20),
                                      where + ".kill.max_swings", 1, 100)
        # 默认 1000ms：同 ident 连击之间 oracle 另有 `HitIntervalTime - HitSpeed*ItemSpeed`
        # （PlayObject.Attack.cs:850；部署 HitIntervalTime=850，Server.conf:325）——400ms 会
        # 被「攻击忙」节流吃掉一半挥击。允许覆盖，但下限仍是不同 ident 的 ActionIntervalTime=350。
        out["interval_ms"] = _need_int(val.get("interval_ms", 1000),
                                       where + ".kill.interval_ms", 350, 60000)
        if "track" in out and out["interval_ms"] < 450:
            raise ScenarioError(
                "%s.kill.interval_ms=%d 对 track 模式太小：track 每轮 = 选靶→TURN→pump(interval)→"
                "复核→HIT→pump(interval)，相邻两次 CM_HIT 间隔 ≈ 2×interval_ms；必须 ≥ 部署 "
                "HitIntervalTime=850（PlayObject.Attack.cs:850）⇒ interval_ms ≥ 450"
                % (where, out["interval_ms"]))
        wi = val.get("wait_ident", [SM_NOWDEATH, SM_DEATH])
        if isinstance(wi, int) and not isinstance(wi, bool):
            wi = [wi]
        if not isinstance(wi, list) or not wi:
            raise ScenarioError("%s.kill.wait_ident 必须是 ident 或非空 ident 数组" % where)
        out["wait_idents"] = [_need_int(x, where + ".kill.wait_ident[]") for x in wi]
        tx, ty = out["target_xy"] & 0xFFFF, (out["target_xy"] >> 16) & 0xFFFF
        sx, sy = out["self_pos"] & 0xFFFF, (out["self_pos"] >> 16) & 0xFFFF
        if "track" in out:
            out["recog"] = out["self_pos"]
            out["param"] = 0
            out["tag"] = 0          # 朝向在运行期按目标当前格算
            return out
        if (tx - sx, ty - sy) not in DIRECTION_BY_DELTA:
            raise ScenarioError(
                "%s.kill: target_xy (%d,%d) 与 self_pos (%d,%d) 不是八向相邻格——CM_HIT 只打 "
                "GetPoseCreate() 的正前方格（PlayObject.Attack.cs:26/883）；先把角色摆到目标邻格"
                % (where, tx, ty, sx, sy))
        out["recog"] = out["self_pos"]
        out["param"] = 0
        out["tag"] = DIRECTION_BY_DELTA[(tx - sx, ty - sy)]
    elif action == "say":
        if not isinstance(val, str):
            raise ScenarioError("%s.say must be a string" % where)
        out.update(ident=CM_SAY, recog=0, param=0, tag=0, series=0,
                   body=val.encode("gbk"))
    elif action == "click_npc":
        if val == "auto:last_turn":
            # 语义 =「最近一条非己 SM_TURN」，**发送前再验商人身份**（卡
            # `openmir2-probe-clicknpc-merchantsay-timeout`）：目标不在部署 `Envir/MerChant.txt`
            # 的本图商人行里 ⇒ StepFailure，绝不点非 IMerchant（oracle 抛异常被吞、Rust
            # 走 NotMerchant 臂 ⇒ 线缆零帧 5s 超时）。要「按表唯一匹配」请用 `auto:merchant`。
            out.update(ident=CM_CLICKNPC, recog=0, param=0, tag=0, series=0, body=b"",
                       _auto_recog="last_turn")
        elif val == "auto:merchant":
            # 商人-aware 选靶（卡 openmir2-probe-clicknpc-merchantsay-timeout）：按 MerChant.txt
            # 唯一匹配商人 actor；失败 fail-closed（见 _resolve_merchant_selector）。
            out.update(ident=CM_CLICKNPC, recog=0, param=0, tag=0, series=0, body=b"",
                       _npc_selector={"kind": "merchant"})
        elif isinstance(val, str) and val.startswith("name:"):
            name = val[len("name:"):].strip()
            if not name:
                raise ScenarioError(
                    "%s.click_npc: `name:` 后必须跟 NPC 名（fail-closed）" % where)
            if "?allow_any" in name:
                raise ScenarioError(
                    "%s.click_npc: `allow_any` 只适用于 `pos:`（`name:%s` 不接受查询参数）"
                    % (where, name))
            out.update(ident=CM_CLICKNPC, recog=None, param=0, tag=0, series=0, body=b"",
                       _npc_selector={"kind": "name", "value": name})
        elif isinstance(val, str) and val.startswith("pos:"):
            spec = val[len("pos:"):]
            m = re.match(r"^(\d{1,5}),(\d{1,5})(?:\?allow_any=([01]))?$", spec)
            if m is None:
                raise ScenarioError(
                    "%s.click_npc: `pos:` 必须写成 pos:<x>,<y>（可选 `?allow_any=1`），"
                    "得到 %r" % (where, spec))
            x, y = int(m.group(1)), int(m.group(2))
            if x > 0xFFFF or y > 0xFFFF:
                raise ScenarioError(
                    "%s.click_npc: pos 坐标越界（0..65535）：%r" % (where, spec))
            out.update(ident=CM_CLICKNPC, recog=None, param=0, tag=0, series=0, body=b"",
                       _npc_selector={"kind": "pos", "x": x, "y": y,
                                      "allow_any": m.group(3) == "1"})
        elif isinstance(val, str) and ":" in val:
            raise ScenarioError(
                "%s.click_npc: 未知寻址写法 %r（只认 auto:last_turn / auto:merchant / "
                "name:<名> / pos:<x>,<y>；其余按 params 名或数字）" % (where, val))
        else:
            out.update(ident=CM_CLICKNPC, recog=resolve_param(val, params, where + ".click_npc"),
                       param=0, tag=0, series=0, body=b"")
    elif action == "dlg_select":
        if isinstance(val, str):
            label, recog = val, None
        else:
            _need_keys(val, where + ".dlg_select", required=("label",), optional=("recog",))
            label = val["label"]
            recog = val.get("recog")
        if not isinstance(label, str) or not label:
            raise ScenarioError("%s.dlg_select label must be a non-empty string" % where)
        # recog 与 send.recog 同口径（PRB-4）：可以写 params 名，加载期就解析并校验 i32 范围；
        # 否则要等到发送时才抛 FrameError，被归类成 frame-parse(2) 而不是 scenario-error(2)。
        if recog is not None:
            recog = _need_int(resolve_param(recog, params, where + ".dlg_select.recog"),
                              where + ".dlg_select.recog", -0x80000000, 0x7FFFFFFF)
        out.update(ident=CM_MERCHANTDLGSELECT, recog=recog, param=0, tag=0, series=0,
                   body=label.encode("gbk"), _needs_merchant_recog=(recog is None))
    elif action == "dlg_select_any":
        # `["@rw02","@rw01"]`：按顺序选**当前页实际存在**的第一个链接；全不存在 ⇒ 运行期
        # StepFailure 并打印当前页链接清单（fail-closed，不静默跳过）。
        if not isinstance(val, list) or not val:
            raise ScenarioError("%s.dlg_select_any must be a non-empty list of label strings"
                                % where)
        seen = set()
        for c in val:
            if not isinstance(c, str) or len(c) < 2 or not c.startswith("@"):
                raise ScenarioError(
                    "%s.dlg_select_any[] entries must be labels starting with '@' (got %r)"
                    % (where, c))
            if c.lower() in seen:
                raise ScenarioError(
                    "%s.dlg_select_any has duplicate candidate %r (ordered candidates must be "
                    "unique; fail-closed)" % (where, c))
            seen.add(c.lower())
        out.update(ident=CM_MERCHANTDLGSELECT, recog=None, param=0, tag=0, series=0,
                   body=b"", candidates=list(val), _needs_merchant_recog=True)
    elif action == "newchr":
        # `CM_NEWCHR(101)`：SelGate → DB `UserService.NewChr`（`:566-666`）。载荷
        # `account/name/hair/job/sex`（`BotSrv/.../SelectChrScene.cs:237-241` 的
        # `SendNewChr(uid,uname,shair,sjob,ssex)`）；account 运行期才知（登录账号）。
        # 本步只能在 steps[0] 且整个场景至多一次（进世界前由 `do_select_char` 执行）。
        _need_keys(val, where + ".newchr", required=("name",),
                   optional=("job", "hair", "sex", "on_exists"))
        name = resolve_str_param(val["name"], params, where + ".newchr.name").strip()
        if not name:
            raise ScenarioError("%s.newchr.name must not be blank" % where)
        if "/" in name or "\\" in name:
            raise ScenarioError("%s.newchr.name %r must not contain '/' or '\\' "
                                "(payload separator; fail-closed)" % (where, name))
        if len(name) < 3 or len(name) > 20:
            raise ScenarioError(
                "%s.newchr.name %r length %d out of range 3..20 chars "
                "(oracle DB `NewChr`: len<3 ⇒ nCode 0; characters.ChrName varchar(20))"
                % (where, name, len(name)))
        job = _need_int(resolve_param(val.get("job", 0), params, where + ".newchr.job"),
                        where + ".newchr.job", 0, 2)
        hair = _need_int(resolve_param(val.get("hair", 0), params, where + ".newchr.hair"),
                         where + ".newchr.hair", 0, 255)
        sex = _need_int(resolve_param(val.get("sex", 0), params, where + ".newchr.sex"),
                        where + ".newchr.sex", 0, 1)
        on_exists = val.get("on_exists", "reuse")
        if on_exists not in ("reuse", "fail"):
            raise ScenarioError("%s.newchr.on_exists must be 'reuse' or 'fail', got %r"
                                % (where, on_exists))
        out.update(ident=CM_NEWCHR, recog=0, param=0, tag=0, series=0, body=b"",
                   name=name, job=job, hair=hair, sex=sex, on_exists=on_exists)
    elif action == "repeat":
        _need_keys(val, where + ".repeat", required=("times", "steps"),
                   optional=("stop_on_select",))
        times = _need_int(val["times"], where + ".repeat.times", 1, 100)
        sub = val["steps"]
        if not isinstance(sub, list) or not sub:
            raise ScenarioError("%s.repeat.steps must be a non-empty list" % where)
        if depth >= 3:
            raise ScenarioError("%s.repeat: nesting depth > 3 refused (fail-closed)" % where)
        stop = val.get("stop_on_select")
        if stop is not None and (not isinstance(stop, str) or not stop):
            raise ScenarioError("%s.repeat.stop_on_select must be a non-empty string" % where)
        if timeout_ms is not None:
            raise ScenarioError(
                "%s.repeat.timeout_ms is not supported: timing is per inner step "
                "(give the wait_for steps their own timeout_ms); fail-closed" % where)
        subplans = [plan_step(x, "%s.%d" % (index, j), params, depth + 1)
                    for j, x in enumerate(sub)]
        # `relogin` 会换掉「当前连接」并把整条登录链重走一遍；塞进 `repeat` 里语义含混
        #（每轮都换连接、还会反复断言同一 actor id）⇒ fail-closed，只允许顶层。
        if any(leaf["kind"] == "relogin" for leaf in _iter_plan_leaves(subplans)):
            raise ScenarioError(
                "%s.repeat: `relogin` is only allowed at top level (it swaps the live "
                "connection); nesting it is refused (fail-closed)" % where)
        if stop is not None:
            cands = set()
            for leaf in _iter_plan_leaves(subplans):
                if leaf["kind"] == "dlg_select_any":
                    cands.update(c.lower() for c in leaf["candidates"])
            if stop.lower() not in cands:
                raise ScenarioError(
                    "%s.repeat.stop_on_select %r is not one of the inner dlg_select_any "
                    "candidates %s (a typo would silently exhaust all attempts; fail-closed)"
                    % (where, stop, sorted(cands)))
        out.update(times=times, steps=subplans, stop_on_select=stop)
    elif action == "wait_for":
        # 旧形状（int / 非空 int 数组）原样保留；要来源过滤才写对象形状：
        #   {"idents": 31 | [31, 642], "recog": <int|params 名> | "recog_is": "self"|"other"}
        # 2026-10-26（卡 openmir2-move-walk-waitfor-bug）：另允许
        #   {"frame_class": "server_ack_time", "body_text_contains": "+GD/"}
        # idents 变成可选，但**三者至少给一个**（不许「等任意帧」）。
        if isinstance(val, dict):
            _need_keys(val, where + ".wait_for", optional=("idents", "recog", "recog_is",
                                                          "param", "tag",
                                                          "frame_class", "body_text_contains"))
            idents_val = val.get("idents", [])
        else:
            idents_val = val
        if isinstance(idents_val, int) and not isinstance(idents_val, bool):
            idents = [_need_int(idents_val, where + ".wait_for")]
        elif isinstance(idents_val, list) and idents_val:
            idents = [_need_int(x, where + ".wait_for[]") for x in idents_val]
        else:
            idents = []
        if not isinstance(val, dict):
            if not idents:
                raise ScenarioError("%s.wait_for must be an int, a non-empty list, or "
                                    "{idents, recog|recog_is|frame_class|body_text_contains}" % where)
        out["idents"] = idents
        if isinstance(val, dict):
            fc = val.get("frame_class")
            if fc is not None:
                if not isinstance(fc, str) or not fc.strip():
                    raise ScenarioError("%s.wait_for.frame_class must be a non-empty string" % where)
                out["frame_class"] = fc
            needle = val.get("body_text_contains")
            if needle is not None:
                if not isinstance(needle, str) or not needle:
                    raise ScenarioError("%s.wait_for.body_text_contains must be a non-empty string" % where)
                out["body_text_contains"] = needle
            # 可选帧头精确过滤（卡 openmir2-probe-walk-step 的同批需求：pk2 要等
            # SM_CHANGENAMECOLOR(656).param==47 的**灰名**边沿，区分 255 白名补发帧）。
            for _k in ("param", "tag"):
                if _k in val:
                    out[_k] = _need_int(val[_k], where + ".wait_for." + _k,
                                        -0x80000000, 0x7FFFFFFF)
            if not idents and "frame_class" not in out and "body_text_contains" not in out:
                raise ScenarioError(
                    "%s.wait_for needs idents / frame_class / body_text_contains "
                    "(at least one; refusing to wait for any frame)" % where)
        _plan_recog_filter(val, where + ".wait_for", params, out)
    elif action == "wait_frames":
        _need_keys(val, where + ".wait_frames", required=("count",),
                   optional=("idents", "timeout_ms", "recog", "recog_is"))
        out["count"] = _need_int(val["count"], where + ".wait_frames.count", 0, 1000000)
        ids = val.get("idents") or []
        if not isinstance(ids, list):
            raise ScenarioError("%s.wait_frames.idents must be a list" % where)
        out["idents"] = [_need_int(x, where + ".wait_frames.idents[]") for x in ids]
        if "timeout_ms" in val:
            out["timeout_ms"] = _need_int(val["timeout_ms"],
                                          where + ".wait_frames.timeout_ms", 0, 3600000)
        _plan_recog_filter(val, where + ".wait_frames", params, out)
    elif action == "wait_idents":
        _need_keys(val, where + ".wait_idents", required=("idents",),
                   optional=("timeout_ms", "recog", "recog_is"))
        ids = val["idents"]
        if not isinstance(ids, list) or not ids:
            raise ScenarioError("%s.wait_idents.idents must be a non-empty list" % where)
        out["idents"] = [_need_int(x, where + ".wait_idents.idents[]") for x in ids]
        if "timeout_ms" in val:
            out["timeout_ms"] = _need_int(val["timeout_ms"],
                                          where + ".wait_idents.timeout_ms", 0, 3600000)
        _plan_recog_filter(val, where + ".wait_idents", params, out)
    elif action == "sleep":
        if isinstance(val, int) and not isinstance(val, bool):
            out["ms"] = _need_int(val, where + ".sleep", 0, 3600000)
        else:
            _need_keys(val, where + ".sleep", required=("ms",))
            out["ms"] = _need_int(val["ms"], where + ".sleep.ms", 0, 3600000)
    elif action == "expect_recipients":
        _need_keys(val, where + ".expect_recipients", required=("ident", "sessions"),
                   optional=("recog", "param", "tag", "series", "body_text_contains",
                             "settle_ms", "timeout_ms"))
        ids = val["ident"]
        if isinstance(ids, int) and not isinstance(ids, bool):
            ids = [ids]
        if not isinstance(ids, list) or not ids:
            raise ScenarioError("%s.expect_recipients.ident must be int or non-empty list" % where)
        out["idents"] = [_need_int(x, where + ".expect_recipients.ident[]") for x in ids]
        sessions_val = val["sessions"]
        if (not isinstance(sessions_val, list) or not sessions_val
                or any(not isinstance(x, str) or not SESSION_NAME_RE.match(x)
                       for x in sessions_val)):
            raise ScenarioError("%s.expect_recipients.sessions must be a non-empty list of "
                                "session names" % where)
        if len(set(sessions_val)) != len(sessions_val):
            raise ScenarioError("%s.expect_recipients.sessions has duplicates" % where)
        out["sessions"] = list(sessions_val)
        for key, lo, hi in (("recog", -0x80000000, 0x7FFFFFFF), ("param", 0, 0xFFFF),
                            ("tag", 0, 0xFFFF), ("series", 0, 0xFFFF)):
            if key in val:
                out[key] = _need_int(val[key], where + ".expect_recipients." + key, lo, hi)
        if "body_text_contains" in val:
            needle = val["body_text_contains"]
            if not isinstance(needle, str) or not needle:
                raise ScenarioError("%s.expect_recipients.body_text_contains must be a "
                                    "non-empty string" % where)
            out["body_text_contains"] = needle
        out["settle_ms"] = _need_int(val.get("settle_ms", 200),
                                     where + ".expect_recipients.settle_ms", 0, 3600000)
        if "timeout_ms" in val:
            out["timeout_ms"] = _need_int(val["timeout_ms"],
                                          where + ".expect_recipients.timeout_ms", 0, 3600000)
    return out


def _iter_plan_leaves(plans):
    """展开后的 plan 树 → 叶子动作（`repeat` 递归）。语义校验/方向检查都看叶子。"""
    for p in plans:
        if p["kind"] == "repeat":
            for leaf in _iter_plan_leaves(p["steps"]):
                yield leaf
        else:
            yield p


def expand_scenario(data, params_override=None):
    """校验整个场景，返回展开后的动作列表（运行期只差 dlg_select 的 recog）。"""
    params = dict(data.get("params") or {})
    if params_override:
        for k, v in params_override.items():
            params[k] = v
    missing = [n for n in (data.get("required") or []) if n not in params]
    if missing:
        raise ScenarioError(
            "scenario %r requires --var %s (declared in \"required\"); refusing to send guessed values"
            % (data.get("name"), ", ".join("%s=<value>" % n for n in missing)))
    plans = [plan_step(s, i, params) for i, s in enumerate(data["steps"])]
    return plans, params


# ==========================================================================
# 场景语义校验（--check-scenario 的「牙」）
# ==========================================================================
# 背景：load_scenario + expand_scenario 只做**形状**校验（键名/类型/范围/required 变量/
# text_from 是否存在）。它对「这个场景能不能真跑」无能为力：删掉中间的 send 步（等一个
# 永远不会来的回包）、把 wait_for 写成协议表里不存在的 ident，曾经都是 rc=0 —— 审查者
# 无法拿工具本身证伪场景。check_scenario() 补上这层语义校验。
REPO_ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
MESSAGES_RS_REL = "mir2-rs/crates/protocol/src/messages.rs"
MESSAGES_RS = os.path.join(REPO_ROOT, *MESSAGES_RS_REL.split("/"))

# 发帧动作：在 GameGate 连接上真的写出 c2s 帧（say/click_npc/dlg_select 分别展开成
# CM_SAY / CM_CLICKNPC / CM_MERCHANTDLGSELECT）。`send` 只是其中最通用的一个。
SEND_KINDS = frozenset({"send", "say", "click_npc", "dlg_select", "dlg_select_any",
                        "newchr", "kill", "walk"})
# 累计观察动作：等的是「累计出现过」而不是「本步之后的第一条回包」——驱动器的登录链
# （CM_IDPASSWORD/SELECTSERVER/QUERYCHR/SELCHR + GameGate 登录）与自动握手
# （CM_LOGINNOTICEOK / CM_QUERYBAGITEMS）本来就会发帧，所以纯观察场景（login_only）合法。
# `kill` 也归入累计观察（卡 `openmir2-probe-kill-step`）：它内部等死亡帧，
# 只含 kill 的场景本身就有「观察」语义，不需要再补一条空 wait。
CUMULATIVE_WAIT_KINDS = frozenset({"wait_idents", "wait_frames", "kill",
                                   "expect_recipients"})
WAIT_KINDS = frozenset({"wait_for"}) | CUMULATIVE_WAIT_KINDS

# 只认「整行就是一个常量定义」：先按行剥 `//` 注释、再锚定 `pub const ... ;`。
# 这样注释掉的常量（`// removed: pub const SM_FAKE: u16 = 4095;`）、字符串里的同名文本
# 都不会进表（M4：否则 wait_for 4095 会假绿）。
_MSG_CONST_RE = re.compile(r"pub const (CM|SM)_([A-Z0-9_]+): u16 = (\d+);\s*$")


def load_message_constants(path=None):
    """解析 `mir2-rs/crates/protocol/src/messages.rs` -> {"CM": {ident: 名}, "SM": {...}}。

    不写死一张私有表：这张表由 `cargo run -p msgcodegen -- --check` 与 C# `Messages.cs`
    对拍，是「ident 是否真实存在」的唯一事实源。同值别名（如 CM_IDPASSWORD/CM_PASSWORD）
    与跨命名空间同值（CM_QUERYCHR == SM_SYSMESSAGE == 100）都合法，先出现的名字胜出。
    行注释（`// ...`）先剥掉再匹配：被注释掉的常量不算数（M4）。
    fail-closed：文件缺失或一条常量都解析不到 => ScenarioError。
    """
    path = path or MESSAGES_RS
    try:
        with open(path, "r", encoding="utf-8") as fh:
            text = fh.read()
    except OSError as ex:
        raise ScenarioError("cannot read protocol constant table %s: %s" % (path, ex))
    out = {"CM": {}, "SM": {}}
    for raw in text.splitlines():
        m = _MSG_CONST_RE.match(raw.split("//", 1)[0].strip())
        if not m:
            continue
        out[m.group(1)].setdefault(int(m.group(3)), "%s_%s" % (m.group(1), m.group(2)))
    if not out["CM"] or not out["SM"]:
        raise ScenarioError("protocol constant table %s parsed %d CM / %d SM constants "
                            "(parser drift?)" % (path, len(out["CM"]), len(out["SM"])))
    return out


# 攻击族的方向语义由 game-svr 的 `attackwire.rs` 承载（不写私有表）：
#   * `pub const HIT_IDENTS: [u16; 9]` —— PlayObject.Message.cs:1221-1230 的 9 条攻击 ident；
#   * `const DIR_*: u8 = 0..7` —— Enums/Direction.cs 的 8 个方向；
#   * 模块头 `nDir = (byte)Tag` —— 所以判据是 `(tag & 0xFF) in DIR_*`（截断后再判）。
ATTACKWIRE_RS_REL = "mir2-rs/bins/game-svr/src/attackwire.rs"
ATTACKWIRE_RS = os.path.join(REPO_ROOT, *ATTACKWIRE_RS_REL.split("/"))
_HIT_IDENTS_BLOCK_RE = re.compile(r"pub const HIT_IDENTS:[^=]*=\s*\[(.*?)\];", re.S)
_HIT_IDENT_NAME_RE = re.compile(r"messages::(CM_[A-Z0-9_]+)")
_DIR_CONST_RE = re.compile(r"^\s*const (DIR_[A-Z0-9_]+): u8 = (\d+);\s*$", re.M)


def load_direction_spec(path=None, messages=None):
    """从 `mir2-rs/bins/game-svr/src/attackwire.rs` 读 (攻击族 ident 集合, Direction 值域)。

    复用现成源（不写死私有表）：`HIT_IDENTS` 里的名字用 messages.rs 的「名→号」解析。
    fail-closed：文件缺失 / 找不到 HIT_IDENTS / 名字解析不了 / 方向不是 0..7 连续 8 个。
    """
    path = path or ATTACKWIRE_RS
    if messages is None:
        messages = load_message_constants()
    try:
        with open(path, "r", encoding="utf-8") as fh:
            text = fh.read()
    except OSError as ex:
        raise ScenarioError("cannot read attack-family table %s: %s" % (path, ex))
    block = _HIT_IDENTS_BLOCK_RE.search(text)
    if not block:
        raise ScenarioError("%s: cannot find `pub const HIT_IDENTS: [u16; N] = [...]` "
                            "(parser drift?)" % path)
    name_to_ident = {}
    for ns in ("CM", "SM"):
        for ident, name in messages[ns].items():
            name_to_ident[name] = ident
    idents = set()
    for name in _HIT_IDENT_NAME_RE.findall(block.group(1)):
        if name not in name_to_ident:
            raise ScenarioError("%s: HIT_IDENTS references %s, which is not in %s"
                                % (path, name, MESSAGES_RS_REL))
        idents.add(name_to_ident[name])
    if not idents:
        raise ScenarioError("%s: HIT_IDENTS parsed 0 idents (parser drift?)" % path)
    dirs = sorted(int(v) for _, v in _DIR_CONST_RE.findall(text))
    if dirs != list(range(8)):
        raise ScenarioError("%s: DIR_* constants parsed as %s, expected 0..7 (parser drift?)"
                            % (path, dirs))
    return idents, frozenset(dirs)


def _var_refs(data):
    """收集场景里**按变量名**引用的字段：[(where, name)]（`repeat` 内部递归）。"""
    refs = []

    def walk(steps, prefix):
        for i, step in enumerate(steps or []):
            if not isinstance(step, dict):
                continue
            where = "%s[%d]" % (prefix, i)
            send = step.get("send")
            if isinstance(send, dict):
                for key in ("recog", "param", "tag", "series"):
                    v = send.get(key)
                    if isinstance(v, str):
                        # 运行期令牌（`@last_kill_*`）不是 params 名：`send` 的四个字段都支持，
                        # 交给 `plan_step` 校验令牌名（拼错在那里拒并列出可用令牌）。
                        if v.startswith("@"):
                            continue
                        refs.append((where + ".send." + key, v))
                v = send.get("text_from")
                if isinstance(v, str):
                    refs.append((where + ".send.text_from", v))
            v = step.get("click_npc")
            if (isinstance(v, str) and v not in ("auto:last_turn", "auto:merchant")
                    and not v.startswith(("name:", "pos:"))):
                refs.append((where + ".click_npc", v))
            v = step.get("dlg_select")
            if isinstance(v, dict) and isinstance(v.get("recog"), str):
                refs.append((where + ".dlg_select.recog", v["recog"]))
            for kind in ("wait_for", "wait_frames", "wait_idents"):
                v = step.get(kind)
                if isinstance(v, dict) and isinstance(v.get("recog"), str):
                    refs.append((where + "." + kind + ".recog", v["recog"]))
            nc = step.get("newchr")
            if isinstance(nc, dict):
                for key in ("name", "job", "hair", "sex"):
                    v = nc.get(key)
                    if isinstance(v, str):
                        refs.append((where + ".newchr." + key, v))
            rep = step.get("repeat")
            if isinstance(rep, dict) and isinstance(rep.get("steps"), list):
                walk(rep["steps"], where + ".repeat.steps")

    walk(data.get("steps") or [], "steps")
    return refs


#: 由 `scenario.placement` 派生、必须与它自洽的变量：变量名 -> (比较口径, 说明)。
#:   * `self_pos`：按 `MakeLong(X, Y) = (unsigned short)X | (Y << 16)` 打包（HUtil32.MakeLong
#:     口径，docs/HUtil32-parity-inventory-20261020.md 第 9 条），低 16 位 X、高 16 位 Y；
#:   * `self_x` / `self_y`：自身坐标，必须分别等于 placement.x / placement.y。
PLACEMENT_DERIVED_VARS = {
    "self_pos": ("packed", "MakeLong(X,Y)=(Y<<16)|X"),
    "self_x": ("x", "自身坐标 X"),
    "self_y": ("y", "自身坐标 Y"),
}


def _decode_self_pos(value):
    """MakeLong(X,Y) -> (x, y)：低 16 位 X、高 16 位 Y（HUtil32.MakeLong 口径）。"""
    return value & 0xFFFF, (value >> 16) & 0xFFFF


def _is_int_literal(text):
    try:
        int(text, 10)
        return True
    except ValueError:
        return False


def check_scenario(data, plans, params=None, messages=None):
    """`--check-scenario` 的语义校验（形状之外）。非法即抛 ScenarioError。

    已有形状校验（load_scenario/expand_scenario）：键名/类型/范围、恰好一个动作键、
    required 变量是否给全、text_from 是否在 params 里。本函数补「这场景真跑得起来吗」：

      R2 每个 wait_for 之前必须已有发帧步骤（否则它等的回包没人产生）；
      R1 场景至少要有一个能发帧（send/say/click_npc/dlg_select）或能累计观察
         （wait_idents/wait_frames）的步骤 —— 全是 sleep 的场景什么也证不了；
      R3 所有 send/wait_* 的 ident 必须存在于协议常量表**且方向正确**：发帧动作（send/say/
         click_npc/dlg_select）是 C2S ⇒ 必须 CM_*；观察动作（wait_for/wait_frames/wait_idents）
         等的是 S2C ⇒ 必须 SM_*（表外 ident 与方向反了都等于「永远发不出/等不到」）；
      R4 变量引用必须能在场景声明的 required/params/computed 里找到（不许引用未声明变量）；
      R5 `scenario.placement` 与由位置派生的 params（如 self_pos=MakeLong(X,Y)）必须自洽
         （不一致 = 角色落在 A 点、期望值按 B 点算，真跑静默恒超时，card_window dry-run 也看不出来）；
      R6（**WARN 级，不改 rc**）攻击族（HIT_IDENTS 9 条）的 `send.tag` 按 oracle `(byte)Tag = nDir`
         截断后应是合法 Direction（0..7）。越界只打 stderr 警告：它**不影响本次命中**（取目标用
         状态化 Dir，nDir 之后才写入），但会污染状态 Dir（动作帧/此后取目标），且真实客户端不会发；
      W  至少要有一个等待步骤（原 main 里的 N-5 规则，收进来一起判）。

    R4 的「声明」口径刻意**不含 `--var`**：`--var` 是给已声明变量覆值的通道（README），
    不是声明通道 —— 否则把一个拼错的变量名用 `--var` 一喂，校验就绿了。
    """
    name = data.get("name")
    if messages is None:
        messages = load_message_constants()
    # R7（`relogin`）：最后一个 `relogin` 之后必须至少有一条等待步。
    # 否则第二段（重连后）的帧面**没有任何人收** —— 「重连后的出现帧」这条证据是空的（假绿）。
    rel = [i for i, p in enumerate(plans) if p["kind"] == "relogin"]
    if rel:
        after = list(_iter_plan_leaves(plans[rel[-1] + 1:]))
        if not any(leaf["kind"] in WAIT_KINDS for leaf in after):
            raise ScenarioError(
                "scenario %r: the last relogin (steps[%s]) is not followed by any wait step; "
                "the second segment's frames would never be collected (fail-closed)"
                % (name, plans[rel[-1]]["index"]))

    # `newchr` 只能在 steps[0] 且至多一次（它在选角相位执行，之后的 waits 才有意义）。
    nc_idx = [i for i, p in enumerate(plans) if p["kind"] == "newchr"]
    if len(nc_idx) > 1:
        raise ScenarioError("scenario %r has %d newchr steps; at most one is allowed"
                            % (name, len(nc_idx)))
    if nc_idx and nc_idx[0] != 0:
        raise ScenarioError(
            "scenario %r: newchr must be steps[0] (it runs in the select-char phase, before "
            "enter-world; later ones would be unreachable)" % name)
    # 生效参数 = 场景 params + --var 覆盖（R5 用；R4 的「声明」口径刻意不含 --var）。
    eff_params = dict(data.get("params") or {})
    if params:
        eff_params.update(params)
    declared = (set((data.get("params") or {}).keys())
                | set(data.get("required") or [])
                | set((data.get("computed") or {}).keys()))

    # 多会话：声明了 sessions 时，步骤必须逐条带合法 session（expect_recipients 指定收件人集合）。
    leaves = list(_iter_plan_leaves(plans))
    scen_sessions = data.get("sessions")
    if scen_sessions is not None:
        names = set(scen_sessions)
        for p in leaves:
            if p["kind"] in ("newchr", "repeat"):
                raise ScenarioError(
                    "steps[%s].%s is not supported in multi-session scenarios (fail-closed)"
                    % (p["index"], p["kind"]))
            if p["kind"] == "expect_recipients":
                unknown = sorted(set(p["sessions"]) - names)
                if unknown:
                    raise ScenarioError(
                        "steps[%s].expect_recipients.sessions has unknown session(s) %s"
                        % (p["index"], unknown))
                continue
            sess = p.get("session")
            if not sess:
                raise ScenarioError(
                    "steps[%s].%s: multi-session scenario requires `session` (one of %s)"
                    % (p["index"], p["kind"], sorted(names)))
            if sess not in names:
                raise ScenarioError(
                    "steps[%s].%s references unknown session %r (declared %s)"
                    % (p["index"], p["kind"], sess, sorted(names)))
    else:
        for p in leaves:
            if p["kind"] == "expect_recipients":
                raise ScenarioError(
                    "steps[%s].expect_recipients is only supported in multi-session mode "
                    "(scenario must declare top-level `sessions`)" % p["index"])

    # R2：wait_for 之前必须已有发帧步骤。先判这一步，坏样例拿到最具体的诊断。
    first_send = None
    for p in leaves:
        if p["kind"] in SEND_KINDS:
            if first_send is None:
                first_send = p["index"]
        elif p["kind"] == "wait_for" and first_send is None:
            raise ScenarioError(
                "steps[%s].wait_for %s: no send step precedes it — nothing in this scenario can "
                "produce that response (a scenario that only waits proves nothing; add one of "
                "%s before it)"
                % (p["index"], p["idents"], "/".join(sorted(SEND_KINDS))))

    kinds = [p["kind"] for p in leaves]

    # R1：至少一个发帧或累计观察步骤。
    if not any(k in SEND_KINDS or k in CUMULATIVE_WAIT_KINDS for k in kinds):
        raise ScenarioError(
            "scenario %r has no send step (%s) and no cumulative wait step (%s): "
            "steps contain only %s, so it neither triggers nor observes any frame"
            % (name, "/".join(sorted(SEND_KINDS)), "/".join(sorted(CUMULATIVE_WAIT_KINDS)),
               "/".join(sorted(set(kinds)))))

    # R3：ident 必须存在于协议常量表，**且方向必须对**。
    #   * 发帧动作（send/say/click_npc/dlg_select）是 C2S ⇒ 必须 CM_*；
    #   * 观察动作（wait_for/wait_frames/wait_idents）等的是 S2C ⇒ 必须 SM_*。
    # 并集口径的已知歧义：CM/SM 有 6 个**同值** ident（42/100/101/102/103/104），同一个号
    # 在两个命名空间里各有名字（例：100 = CM_QUERYCHR = SM_SYSMESSAGE），方向无法由号判定
    # ⇒ 两个方向都放行（集合与处理见 docs/probe-ident-direction-20261023.md；不是静默放过：
    # 代码在这里点名，docs 逐条列出）。ISM_* 不进表（解析器只认 `pub const (CM|SM)_`）。
    for p in leaves:
        if p["kind"] in SEND_KINDS:
            ident = p["ident"]
            if ident not in messages["CM"]:
                if ident in messages["SM"]:
                    raise ScenarioError(
                        "steps[%s].%s ident %d is %s, expected CM_* (%s are client→server "
                        "frames; an SM_* ident is server→client and can never be sent)"
                        % (p["index"], p["kind"], ident, messages["SM"][ident],
                           "/".join(sorted(SEND_KINDS))))
                raise ScenarioError(
                    "steps[%s].%s.ident %d is not a CM_*/SM_* constant in %s"
                    % (p["index"], p["kind"], ident, MESSAGES_RS_REL))
        elif p["kind"] in WAIT_KINDS:
            if not p["idents"] and not (p.get("frame_class") or p.get("body_text_contains")):
                raise ScenarioError(
                    "steps[%s].%s: wait must constrain idents / frame_class / body_text_contains "
                    "(at least one; refusing to wait for any frame)" % (p["index"], p["kind"]))
            for ident in p["idents"]:
                if ident not in messages["SM"]:
                    if ident in messages["CM"]:
                        raise ScenarioError(
                            "steps[%s].%s ident %d is %s, expected SM_* (a wait can only match "
                            "server→client frames; a CM_* ident is client→server and can never "
                            "arrive)" % (p["index"], p["kind"], ident, messages["CM"][ident]))
                    raise ScenarioError(
                        "steps[%s].%s ident %d is not a CM_*/SM_* constant in %s "
                        "(typo? this wait can never match)"
                        % (p["index"], p["kind"], ident, MESSAGES_RS_REL))

    # R3b（kill，卡 `openmir2-probe-kill-step`）：`ident`/`turn_ident` 必须是 CM_*，
    # `wait_ident` 必须是 SM_*——与 R3 同口径，只是 kill 一步里同时出现三组 ident。
    for p in leaves:
        if p["kind"] != "kill":
            continue
        for key in ("ident", "turn_ident"):
            ident = p[key]
            if ident not in messages["CM"]:
                if ident in messages["SM"]:
                    raise ScenarioError(
                        "steps[%s].kill.%s ident %d is %s, expected CM_* (client→server)"
                        % (p["index"], key, ident, messages["SM"][ident]))
                raise ScenarioError(
                    "steps[%s].kill.%s ident %d is not a CM_*/SM_* constant in %s"
                    % (p["index"], key, ident, MESSAGES_RS_REL))
        for ident in p["wait_idents"]:
            if ident not in messages["SM"]:
                if ident in messages["CM"]:
                    raise ScenarioError(
                        "steps[%s].kill.wait_ident %d is %s, expected SM_* (a wait can only "
                        "match server→client frames)" % (p["index"], ident,
                                                         messages["CM"][ident]))
                raise ScenarioError(
                    "steps[%s].kill.wait_ident %d is not a CM_*/SM_* constant in %s"
                    % (p["index"], ident, MESSAGES_RS_REL))

    # R4：变量引用必须在场景里声明过。
    for where, ref in _var_refs(data):
        if _is_int_literal(ref):
            continue
        if ref not in declared:
            raise ScenarioError(
                "%s references undeclared variable %r: declare it in required/params/computed "
                "(--var only overrides a declared name, it does not declare one)" % (where, ref))

    # R5：placement 与由位置派生的 params 必须自洽。取值与 plan_step 同口径走
    # resolve_param（**支持 params 名间接引用/链式**，否则 `"self_pos": "start_pos"` 会假红）。
    placement = data.get("placement")
    if isinstance(placement, dict):
        for var, (how_kind, how) in PLACEMENT_DERIVED_VARS.items():
            if var not in eff_params:
                continue
            value = resolve_param(eff_params[var], eff_params, "params." + var)
            if how_kind == "packed":
                x, y = _decode_self_pos(value)
                if (x, y) != (placement["x"], placement["y"]):
                    raise ScenarioError(
                        "scenario.placement map=%s x=%d y=%d disagrees with %s=%d "
                        "(decodes to x=%d y=%d via %s): the character would be placed at one point "
                        "while the scenario expects another (silent timeout at run time)"
                        % (placement["map"], placement["x"], placement["y"], var, value, x, y, how))
            elif value != placement[how_kind]:
                raise ScenarioError(
                    "scenario.placement map=%s x=%d y=%d disagrees with %s=%d (%s must equal "
                    "placement.%s): the character would be placed at one point while the scenario "
                    "expects another (silent timeout at run time)"
                    % (placement["map"], placement["x"], placement["y"], var, value, var, how_kind))

    # R6（**WARN 级，不改变 rc**）：攻击族 send.tag = (byte)wParam = 状态化朝向。
    # 机理（两侧一致，别写反）：oracle **先按状态化 Dir 取目标**，之后才写入 nDir ——
    #   C#：PlayObject.Attack.cs:26 GetPoseCreate()（状态 Dir）→ :75 AttackDir(...) →
    #       BaseObject.Attack.cs:12 `Dir = nDir;` → :13 `_Attack`（用已选好的目标）；
    #   Rust：bins/game-svr/src/lib.rs:8836-8848 `pose_dir = e.ai.dir` 取目标，随后 `e.ai.dir = dir`。
    # ⇒ 越界方向**不影响本击命中**（CM_TURN(tag=0)+CM_HIT(tag=99) 第一击照样命中并出 SM_STRUCK），
    #   它污染的是**此后**的状态 Dir（动作帧 + 下一次取目标）。所以这里只警告、不判死。
    direction_spec = None
    for p in leaves:
        if p["kind"] != "send":
            continue
        if direction_spec is None:
            direction_spec = load_direction_spec(messages=messages)
        hit_idents, dirs = direction_spec
        if p["ident"] not in hit_idents:
            continue
        eff_dir = p["tag"] & 0xFF          # oracle: (byte)Tag
        if eff_dir not in dirs:
            print("WARN: steps[%s].send.tag %d (ident %d, attack family) is not a valid Direction: "
                  "oracle takes nDir = (byte)Tag = %d, valid %s (source %s HIT_IDENTS/DIR_*). "
                  "真实客户端不会发送越界方向；该值**不影响本次命中**（取目标用的是状态化 Dir，"
                  "nDir 在取目标之后才写入），但会污染角色的状态 Dir，影响动作帧与**此后**的取目标。"
                  % (p["index"], p["tag"], p["ident"], eff_dir,
                     "%d..%d" % (min(dirs), max(dirs)), ATTACKWIRE_RS_REL), file=sys.stderr)

    # W：必须有等待步骤（N-5：只发不等证明不了任何东西）。
    if not any(k in WAIT_KINDS for k in kinds):
        raise ScenarioError(
            "scenario %r has no wait step: at least one of %s is required "
            "(a send-only scenario proves nothing)"
            % (name, sorted(WAIT_KINDS | {"kill"})))
    return True


# --------------------------------------------------------------------------
# 选角/网关地址解析（照 C# 的字段语义）
# --------------------------------------------------------------------------
def parse_char_list(body_text):
    """SM_QUERYCHR 体 -> [dict]；'*' 前缀表示上次选择的角色。"""
    fields = body_text.split("/")
    out = []
    for k in range(0, len(fields) - 4, 5):
        name = fields[k]
        if not name:
            continue
        out.append({
            "name": name[1:] if name.startswith("*") else name,
            "job": fields[k + 1], "hair": fields[k + 2],
            "level": fields[k + 3], "sex": fields[k + 4],
            "selected": name.startswith("*"),
        })
    return out


def first_char_name(body_text):
    chars = parse_char_list(body_text)
    return chars[0]["name"] if chars else None


def gamegate_login_body(account, char_name, session, version=CLIENT_VERSION_NUMBER):
    """BotSrv SendRunLogin 的明文字节（编码由 build_legacy_c2s_frame 做）。"""
    return ("**%s/%s/%s/%d/%d" % (account, char_name, session, version, version)).encode("gbk")


# ==========================================================================
# 运行器
# ==========================================================================
class Run:
    def __init__(self, args, recorder=None, session_id=None):
        self.args = args
        self.session_id = session_id
        if recorder is not None:
            self.recorder = recorder
            self.t0_ms = recorder.t0_ms
        else:
            self.t0_ms = now_ms()
            self.recorder = Recorder(args.out, self.t0_ms)
        self.start_wall = iso_wall(self.t0_ms)
        self.steps = []
        self.auto = []
        self.unclassified = []
        self.exit_code = 0
        self.exit_reason = "completed"
        self.chain = {}
        self.frames_by_conn = {}
        self.ident_hist = {}
        self.state = {"last_merchant_recog": None, "self_actor": None,
                      "last_turn_recog": None, "page": None,
                      "last_selected_label": None}
        self.gamegate = None
        self.conns = []
        self.dwell = None

    # ---- 自动握手（全在 GameGate 相位） ----
    def on_frame(self, conn, frame, seq):
        if not (conn.label == "gamegate" or conn.label.endswith(".gamegate")):
            return
        if frame.ident == SM_MERCHANTSAY:
            self.state["last_merchant_recog"] = frame.recog
        # **W-LF-1 首包**：`SM_LOGON`（PlayObject.cs:1131）携带 x/y + MakeWord(Dir,Light)；
        # 地图面：`SM_NEWMAP(51)`（`PlayObject.Message.cs:1680-1684` 的 RM_LOGON 支）body =
        # `Envir.MapFileName`；`SM_MAPDESCRIPTION(54)` body = `Envir.MapDesc`。
        # **`SM_CHANGEMAP(634)` 只在换图（RM_CHANGEMAP）时发**，首登不换图 ⇒ 不能用 634 当首包地图
        # （review F1）。逻辑 MapName 不上线，见 docs/probe-newchr-20261025.md §2.3。
        if frame.ident == SM_LOGON and "first_pack" not in self.state:
            self.state["first_pack"] = {
                "seq": seq, "actor_id": frame.recog, "x": frame.param, "y": frame.tag,
                "series": frame.series, "dir": frame.series & 0xFF,
                "light": (frame.series >> 8) & 0xFF, "body_hex": frame.body.hex(),
                # 组 D S1：C# 首登可能 **先发 SM_NEWMAP(51) 再发 SM_LOGON(50)**。
                # map_file/map_desc 在各自帧到达时即缓存；此处把先到的值带进 first_pack。
                "map_file": self.state.get("map_file"), "map_desc": self.state.get("map_desc"),
            }
        elif frame.ident == SM_MAPDESCRIPTION:
            desc = decode_text(frame.body_decoded, "gbk", "replace")
            if self.state.get("map_desc") is None:
                self.state["map_desc"] = desc
            fp = self.state.get("first_pack")
            if fp is not None and fp["map_desc"] is None:
                fp["map_desc"] = desc
        elif frame.ident == SM_NEWMAP:
            map_file = decode_text(frame.body_decoded, "gbk", "replace")
            if self.state.get("map_file") is None:
                self.state["map_file"] = map_file
            fp = self.state.get("first_pack")
            if fp is not None and fp["map_file"] is None:
                fp["map_file"] = map_file
        if frame.ident in PAGE_LINK_IDENTS:
            # 记「当前页」：`dlg_select_any` 只在这一页的链接里选候选。文本按 GBK 宽松解码
            # （坏字节只影响链接抽取，不影响其它判据）。
            text = decode_text(frame.body_decoded, "gbk", "replace")
            self.state["page"] = {"ident": frame.ident, "seq": seq, "text": text,
                                  "links": parse_page_links(text)}
        if frame.ident == SM_TURN and frame.recog != self.state.get("self_actor"):
            # 进世界后**最近一条**「非自己」的 actor（固定 NPC/怪/玩家都会刷新；修正过期注释，
            # 卡 openmir2-probe-clicknpc-merchantsay-timeout）。`auto:last_turn` 用它，语义是
            # 「最近一条」；点击前另有**商人门**（`_verify_last_turn_merchant`）拒绝非商人目标，
            # 需要按表唯一匹配时用 `auto:merchant`。
            self.state["last_turn_recog"] = frame.recog
        if self.args.no_auto_handshake:
            return
        if frame.ident == SM_SENDNOTICE:
            raw = conn.send(0, CM_LOGINNOTICEOK)
            self.auto.append({"reason": "SM_SENDNOTICE->CM_LOGINNOTICEOK", "t_ms": now_ms() - self.t0_ms,
                              "ident": CM_LOGINNOTICEOK, "recog": 0, "frame_hex": raw.hex()})
        elif frame.ident == SM_LOGON:
            raw = conn.send(1, CM_QUERYBAGITEMS)
            self.auto.append({"reason": "SM_LOGON->CM_QUERYBAGITEMS", "t_ms": now_ms() - self.t0_ms,
                              "ident": CM_QUERYBAGITEMS, "recog": 1, "frame_hex": raw.hex()})

    def _log_send(self, conn, raw, plan, t_ms):
        self.steps.append({
            "index": plan["index"], "kind": "send", "t_ms": t_ms,
            "ident": plan.get("ident"), "recog": plan.get("recog"),
            "param": plan.get("param"), "tag": plan.get("tag"),
            "series": plan.get("series"), "body_len": len(plan.get("body") or b""),
            "body_hex": (plan.get("body") or b"").hex(),
            "frame_hex": raw.hex(), "frame_sha256": sha256_hex(raw),
            "note": plan.get("note", ""),
        })

    def _resolve_npc_selector(self, conn, sel, idx):
        """`click_npc` 的 name:/pos: 寻址：唯一命中原样返回；0/多命中一律 StepFailure。

        `pos:` 追加**对象类别门**（N2）：只接受启发式的「固定/静态对象」（无移动帧、坐标不变、
        首见于初始快照），否则 fail-closed 并列出该格对象与类别；命中之前判定，**绝不先选中再报错**。
        `pos:<x>,<y>?allow_any=1` = 默认关闭的显式逃生阀（文档写清降级理由）。
        """
        snap = self.state.get("snapshot_end_seq")
        rows, order = scan_actors(conn.frames, self.state.get("self_actor"))
        actors = [rows[a] for a in order if not rows[a]["disappeared"]]
        if sel["kind"] == "merchant":
            return self._resolve_merchant_selector(actors, idx)
        allow_any = bool(sel.get("allow_any"))
        if sel["kind"] == "name":
            hits = [a for a in actors if a.get("name") == sel["value"]]
            what = "name=%s" % sel["value"]
        else:
            cell = [a for a in actors if a["x"] == sel["x"] and a["y"] == sel["y"]]
            what = "pos=(%d,%d)" % (sel["x"], sel["y"])
            static_cell = [a for a in cell if actor_static(a, snap)[0]]
            if cell and not static_cell and not allow_any:
                raise StepFailure(
                    "steps[%s].click_npc: %s 上的对象都**不是固定/静态形态**"
                    "（启发式：无移动帧 + 坐标不变 + 首见于初始快照；SM_TURN 体没有类别字段）"
                    "⇒ fail-closed，不选中：%s。确需按坐标选中活动对象请显式写 "
                    "`pos:%d,%d?allow_any=1`（默认关闭）"
                    % (idx, what, format_actors(cell, snap), sel["x"], sel["y"]))
            hits = cell if allow_any else static_cell
        if len(hits) == 1:
            ok, why = actor_static(hits[0], snap)
            hits[0]["_static_why"] = why if ok else "allow_any 放行（不是静态）"
            hits[0]["_allow_any"] = allow_any
            return hits[0]["actor"], hits[0]
        if not actors:
            raise StepFailure(
                "steps[%s].click_npc: 还没看到任何非己对象（无 SM_TURN(10)）⇒ 无法用 %s 寻址"
                "（fail-closed；先 wait_for 等到出现帧）" % (idx, what))
        if not hits:
            near = actors
            if sel["kind"] == "pos":
                near = [a for a in actors
                        if abs(a["x"] - sel["x"]) <= 3 and abs(a["y"] - sel["y"]) <= 3]
            raise StepFailure(
                "steps[%s].click_npc: 没有对象匹配 %s；%s%s"
                % (idx, what,
                   "该格邻近(±3)可见对象：" if (sel["kind"] == "pos" and near) else "可见对象：",
                   format_actors(near if near else actors, snap)))
        raise StepFailure(
            "steps[%s].click_npc: %s 命中 %d 个对象（歧义，fail-closed，不挑第一个）：%s"
            % (idx, what, len(hits), format_actors(hits, snap)))

    def _resolve_merchant_selector(self, actors, idx):
        """`auto:merchant`：按 MerChant.txt 的 (map,name,x,y) 唯一匹配商人 actor（fail-closed）。

        匹配面：`SM_NEWMAP(51)` 的地图文件名 + SM_TURN 名尾显示名 + 当前坐标。0/多命中、
        地图未知、表缺失一律报错退出（StepFailure/ProbeError），**不发送 CM_CLICKNPC**、
        不回落 `auto:last_turn`。红牙：把商人过滤去掉 / 换成 last_turn ⇒
        `--selftest` 的 merchant-selector 用例红。
        """
        snap = self.state.get("snapshot_end_seq")
        first_pack = self.state.get("first_pack") or {}
        map_file = first_pack.get("map_file")
        if not map_file:
            raise StepFailure(
                "steps[%s].click_npc: auto:merchant 需要当前地图（SM_NEWMAP(51) 的 map_file），"
                "尚未收到 ⇒ fail-closed；可见对象：%s"
                % (idx, format_actors(actors, snap)))
        path = resolve_merchant_table(getattr(self, "args", None))
        table = getattr(self, "_merchant_table", None)
        if table is None or table[0] != path:
            table = (path, parse_merchant_table(path))
            self._merchant_table = table
        rows = merchant_rows_for_map(table[1], map_file)
        keys = {(r["name"], r["x"], r["y"]) for r in rows}
        hits = [a for a in actors
                if a.get("name") and (a["name"], a["x"], a["y"]) in keys]
        what = "auto:merchant（map=%s，MerChant.txt 本图行=%d）" % (map_file, len(rows))
        last = self.state.get("last_turn_recog")
        tail = ""
        if last is not None:
            tail = ("；最近一条非己 SM_TURN 的 actor=%d（auto:last_turn 会点它；"
                    "auto:merchant 只认商人表匹配）" % last)
        if len(hits) == 1:
            ok, why = actor_static(hits[0], snap)
            hits[0]["_static_why"] = why if ok else "商人表匹配（静态启发式未过，表为准）"
            hits[0]["_allow_any"] = False
            return hits[0]["actor"], hits[0]
        if not rows:
            raise StepFailure(
                "steps[%s].click_npc: %s 在地图 %s 没有商人行（表与部署不同源？）；"
                "可见对象：%s%s ⇒ fail-closed，不回落 auto:last_turn"
                % (idx, what, map_file, format_actors(actors, snap), tail))
        if not hits:
            raise StepFailure(
                "steps[%s].click_npc: %s 没有可见 actor 与商人行 (name,x,y) 匹配；"
                "可见对象：%s%s ⇒ fail-closed，不回落 auto:last_turn"
                % (idx, what, format_actors(actors, snap), tail))
        raise StepFailure(
            "steps[%s].click_npc: %s 命中 %d 个 actor（歧义，fail-closed，不挑第一个）：%s%s"
            % (idx, what, len(hits), format_actors(hits, snap), tail))

    def _verify_last_turn_merchant(self, conn, idx, recog):
        """`auto:last_turn` 的商人门（卡 `openmir2-probe-clicknpc-merchantsay-timeout`）。

        `last_turn_recog` 只是「最近一条非己 SM_TURN」，怪/玩家/固定非商人 NPC 都会刷新它；
        点中非 `IMerchant` 对象时 oracle 的 `FindMerchant()` 强转异常被 Run 吞掉、Rust 走
        `NotMerchant` 臂 ⇒ 线缆零帧、5s 超时（W1-5b / W2-D1）。本门在**发送 CM_CLICKNPC 前**
        按部署 `Envir/MerChant.txt` 的 `(map, 显示名, x, y)` 验证目标确为本图商人行：
        地图未知 / 表缺失 / 目标不在表中一律 StepFailure，**零 C2S**，并提示改用
        `auto:merchant` 或 `name:<名>`。红牙：删掉本门（或放行非商人）⇒
        `--selftest` 的 dsl-last-turn-guard 用例红。
        """
        snap = self.state.get("snapshot_end_seq")
        rows, order = scan_actors(conn.frames, self.state.get("self_actor"))
        actors = [rows[a] for a in order if not rows[a]["disappeared"]]
        target = [a for a in actors if a["actor"] == recog]
        first_pack = self.state.get("first_pack") or {}
        map_file = first_pack.get("map_file")
        if not map_file:
            raise StepFailure(
                "steps[%s].click_npc: auto:last_turn 需要当前地图（SM_NEWMAP(51) 的 map_file）"
                "来验证商人身份，尚未收到 ⇒ fail-closed；改用 name:<名> 或 auto:merchant"
                % idx)
        path = resolve_merchant_table(getattr(self, "args", None))
        table = getattr(self, "_merchant_table", None)
        if table is None or table[0] != path:
            table = (path, parse_merchant_table(path))
            self._merchant_table = table
        mrows = merchant_rows_for_map(table[1], map_file)
        keys = {(r["name"], r["x"], r["y"]) for r in mrows}
        hits = [a for a in target
                if a.get("name") and (a["name"], a["x"], a["y"]) in keys]
        what = "auto:last_turn（map=%s，MerChant.txt 本图行=%d，目标 actor=%d）" % (
            map_file, len(mrows), recog)
        if len(hits) == 1:
            a = hits[0]
            ok, why = actor_static(a, snap)
            a["_static_why"] = why if ok else "商人表匹配（静态启发式未过，表为准）"
            return a
        tail = ""
        if target:
            tail = "；目标帧：%s" % format_actors(target, snap)
        if not mrows:
            raise StepFailure(
                "steps[%s].click_npc: %s 在地图 %s 没有商人行（表与部署不同源？）⇒ fail-closed，"
                "不发送 CM_CLICKNPC（请改用 auto:merchant/name:<名>，或核对 --merchant-table）："
                "%s%s" % (idx, what, map_file, format_actors(actors, snap), tail))
        raise StepFailure(
            "steps[%s].click_npc: %s 不是 MerChant.txt 本图商人行匹配的 actor ⇒ 拒绝点击"
            "（非 IMerchant 点击 5s 零帧）；请改用 auto:merchant 或 name:<名>；可见对象：%s%s"
            % (idx, what, format_actors(actors, snap), tail))

    def _recog_filter(self, plan, idx):
        """把 plan 里的 ``recog`` / ``recog_is`` 编译成 ``frame -> bool``（None = 不过滤）。

        ``recog_is`` 依赖 ``self.state["self_actor"]``（``do_enter_world`` 从
        ``SM_LOGON(50).recog`` 学到）。**还不知道自身 ActorId 时不许猜**：直接
        ``ScenarioError``（退出码 2），否则 self/other 过滤会静默退化成恒真/恒假。
        """
        if plan.get("recog_is") is not None:
            self_actor = self.state.get("self_actor")
            if self_actor is None:
                raise ScenarioError(
                    "steps[%s]: recog_is=%r needs the self actor id (SM_LOGON(50).recog), "
                    "which has not been observed; refusing to guess (fail-closed)"
                    % (idx, plan["recog_is"]))
            want_self = plan["recog_is"] == "self"
            return lambda fr: (fr.recog == self_actor) == want_self
        if plan.get("recog") is not None:
            want = plan["recog"]
            return lambda fr: fr.recog == want
        return None

    def _actor_dead(self, conn, actor):
        """目标是否已死：出现 `SM_DEATH(32)`/`SM_NOWDEATH(34)` 且 `recog == actor`。"""
        for _seq, fr in conn.frames:
            if fr.ident in (SM_DEATH, SM_NOWDEATH) and fr.recog == actor:
                return True
        return False

    def _track_candidates(self, conn, plan):
        """`track` 的候选集：当前可见、未死、匹配选择器的对象，带两种距离。

        `_cheb` = 八向距离（`max(|dx|,|dy|)`；**只有 ==1 才是 `CM_HIT` 能打到的邻格**）；
        `_dist` = 曼哈顿距离（仅用于同层内排序，沿用既有排序口径）。
        """
        rows, order = scan_actors(conn.frames, self.state.get("self_actor"))
        sx = plan["self_pos"] & 0xFFFF
        sy = (plan["self_pos"] >> 16) & 0xFFFF
        tr = plan["track"]
        cands = []
        for a in order:
            r = rows[a]
            if r["disappeared"] or self._actor_dead(conn, a):
                continue
            if tr["kind"] == "actor":
                if a != tr["actor"]:
                    continue
            elif display_name_key(r.get("name")) != display_name_key(tr["name"]):
                # 比较侧归一（两侧剥尾部反斜杠）；仍是**全名相等**，不做前缀/子串。
                continue
            dx, dy = abs(r["x"] - sx), abs(r["y"] - sy)
            r["_cheb"] = max(dx, dy)
            r["_dist"] = dx + dy
            cands.append(r)
        return cands

    def _pick_track_target(self, conn, plan):
        """按 `track` 选目标：**只在八向相邻（`_cheb==1`）的候选里取最近**。

        为什么不是「先选最近、再看是否相邻」（卡 `openmir2-probe-track-target-adjacency`，真机轮实测）：
        `CM_HIT` 只能打 `GetPoseCreate()` 的**正前方格**，所以「最近」若落在 2 格外、甚至玩家
        **自己那格**（距离 0 反而最"近"），选它必然空打。butch 真机轮三种形态都出现过：
        nearest 分别落在 (334,331)（4 格）、(330,328)（2 格）、(330,330)（同格）。

        返回相邻候选里最近的那个；**没有相邻候选 ⇒ None**（调用方 fail-closed 并列出候选与距离）。
        """
        cands = [r for r in self._track_candidates(conn, plan) if r["_cheb"] == 1]
        if not cands:
            return None
        cands.sort(key=lambda r: (r["_dist"], r["actor"]))
        return cands[0]

    @staticmethod
    def _format_track_candidates(cands, limit=5):
        """把候选按「八向距离 → 曼哈顿 → actor」排序后打印坐标与距离（报错/证据共用）。"""
        rows = sorted(cands, key=lambda r: (r["_cheb"], r["_dist"], r["actor"]))[:limit]
        return "、".join("actor=%s@(%d,%d) cheb=%d manhattan=%d"
                         % (r["actor"], r["x"], r["y"], r["_cheb"], r["_dist"]) for r in rows)

    # ---- 走位步（卡 openmir2-probe-walk-step） ----
    def _walk_start_xy(self, conn, idx):
        """walk 起点：本连接里**最新**自己的 `SM_LOGON(50)`/`SM_NEWMAP(51)`（param=x、tag=y）。

        登录/重登落点是出生点 ±2 的随机格（`WorldServer.cs:339-340`）⇒ 不能用场景常量；
        没有自身地图帧时退回 `scenario.placement`（只是声明）；两者都无 ⇒ ScenarioError。
        """
        actor = self.state.get("self_actor")
        if actor is None:
            raise ScenarioError(
                "steps[%s].walk: 自身 ActorId 未知（SM_LOGON 未到）⇒ 定位不了起点（fail-closed）"
                % idx)
        x = y = None
        for _seq, fr in conn.frames:
            if fr.recog == actor and fr.ident in (SM_LOGON, SM_NEWMAP):
                x, y = fr.param, fr.tag
        if x is None:
            pl = self.state.get("placement")
            if isinstance(pl, dict) and "x" in pl and "y" in pl:
                x, y = pl["x"], pl["y"]
        if x is None:
            raise ScenarioError(
                "steps[%s].walk: 本连接没有自己的 SM_LOGON/SM_NEWMAP，也没有 "
                "scenario.placement ⇒ 起点未知（fail-closed）" % idx)
        return int(x), int(y)

    def _execute_walk(self, conn, plan):
        """8 向单格走位：`CM_WALK(3011)` 的 recog=(目标Y<<16)|目标X（Rust lib.rs:17711-17712）。

        每步只等「本步之后的第一条」`+GD` ack（`MessageSettings.sSTATUS_GOOD`，
        成功支 `PlayObject.Message.cs:1059-1063`）或 `SM_MOVEFAIL(28)`（失败支；帧头
        param/tag 是服务端认可位，`smframe.rs:702-713`）。走路失败**不猜**：直接 StepFailure；
        ack 超时同样失败。步间隔 ≥ `interval_ms`（部署 WalkIntervalTime=600，低于它回
        movfail 且可能超速踢）。自身走路没有回声帧（`PlayObject.Message.cs:1403-1412`），
        ack 是唯一的到达凭据 ⇒ 本地推步与 ack 一一对应。
        """
        idx = plan["index"]
        sx, sy = self._walk_start_xy(conn, idx)
        interval = plan["interval_ms"]
        max_steps = plan["max_steps"]
        budget_ms = plan["timeout_ms"] if plan["timeout_ms"] is not None else 60000
        t_start = now_ms()
        last_send = None
        rec = {"index": idx, "kind": "walk", "from": [sx, sy],
               "waypoints": [list(w) for w in plan["waypoints"]],
               "interval_ms": interval, "steps": [], "note": plan.get("note", "")}
        cur = [sx, sy]

        def ack_or_fail(fr):
            if fr.ident == SM_MOVEFAIL:
                return True
            return fr.frame_class == "server_ack_time" and fr.body.startswith(b"+GD/")

        for tx, ty in plan["waypoints"]:
            while cur[0] != tx or cur[1] != ty:
                if len(rec["steps"]) >= max_steps:
                    rec.update(t_ms=now_ms() - t_start, result="max_steps", at=list(cur))
                    self.steps.append(rec)
                    raise StepFailure(
                        "steps[%s].walk: 走了 max_steps=%d 步仍未到 (%d,%d)（起点 (%d,%d)，"
                        "当前 (%d,%d)）" % (idx, max_steps, tx, ty, sx, sy, cur[0], cur[1]))
                if now_ms() - t_start > budget_ms:
                    rec.update(t_ms=now_ms() - t_start, result="timeout", at=list(cur),
                               want=[tx, ty])
                    self.steps.append(rec)
                    raise StepFailure(
                        "steps[%s].walk: 总预算 %dms 用尽仍未到 (%d,%d)（当前 (%d,%d)）"
                        % (idx, budget_ms, tx, ty, cur[0], cur[1]))
                if last_send is not None:
                    gap = now_ms() - last_send
                    if gap < interval:
                        conn.pump(interval - gap)
                dx = (tx > cur[0]) - (tx < cur[0])
                dy = (ty > cur[1]) - (ty < cur[1])
                dest = [cur[0] + dx, cur[1] + dy]
                packed = ((dest[1] << 16) | (dest[0] & 0xFFFF)) & 0xFFFFFFFF
                after = conn.recorder.seq
                last_send = now_ms()
                raw = conn.send(packed, CM_WALK, 0, 0, 0, b"")
                self._log_send(conn, raw, {"index": idx, "kind": "walk.step",
                                           "ident": CM_WALK, "recog": packed,
                                           "from": list(cur), "to": list(dest),
                                           "note": plan.get("note", "")},
                               now_ms() - self.t0_ms)
                got = conn.wait_for(None, max(2500, interval + 2000), after,
                                    None, ack_or_fail)
                if got is None:
                    rec.update(t_ms=now_ms() - t_start, result="ack_timeout",
                               at=list(cur), want=list(dest))
                    self.steps.append(rec)
                    raise StepFailure(
                        "steps[%s].walk: (%d,%d)->(%d,%d) 之后 %dms 内既无 +GD ack 也无 "
                        "SM_MOVEFAIL（ack 丢失/掉线；不猜位置）"
                        % (idx, cur[0], cur[1], dest[0], dest[1],
                           max(2500, interval + 2000)))
                seq, fr = got
                if fr.ident == SM_MOVEFAIL:
                    server_pos = [int(fr.param), int(fr.tag)]
                    rec.update(t_ms=now_ms() - t_start, result="movefail",
                               at=list(cur), want=list(dest),
                               server_pos=server_pos, body_hex=fr.body.hex())
                    self.steps.append(rec)
                    raise StepFailure(
                        "steps[%s].walk: 移动被拒 (%d,%d)->(%d,%d)，服务端认可位 (%d,%d)，"
                        "body=%s（障碍/超速/门控；walk 不猜，直接失败）"
                        % (idx, cur[0], cur[1], dest[0], dest[1], server_pos[0], server_pos[1],
                           fr.body.hex()))
                rec["steps"].append({"from": list(cur), "to": list(dest), "ack_seq": seq,
                                     "ack_body": fr.body.decode("ascii", "replace")})
                cur = dest
        rec.update(t_ms=now_ms() - t_start, result="arrived", at=list(cur))
        self.steps.append(rec)
        return rec

    def _execute_kill_track(self, conn, plan, idx):
        """寻靶模式（卡 `openmir2-probe-kill-track-target`）：按目标**当前**坐标转身 → 出手前复核 → 连击。

        与固定格模式（`target_xy`）的区别：目标会走位，固定格会空打；这里每次出手前都用**最新帧**
        复核目标仍在预期格，走开就重算（最多 `max_retries` 次），用尽 ⇒ `StepFailure` 并打印目标
        最后已知坐标与帧 seq。**不走位**：角色不在 8 邻格 ⇒ fail-closed 提示手动站位。
        """
        interval = plan["interval_ms"]
        death = set(plan["wait_idents"])
        sx = plan["self_pos"] & 0xFFFF
        sy = (plan["self_pos"] >> 16) & 0xFFFF
        retries = 0
        swings = 0
        turns = []
        last = None
        while True:
            row = self._pick_track_target(conn, plan)
            cands = self._track_candidates(conn, plan)
            waited = 0
            # 没有相邻目标时**只等不追**（不注入任何移动帧）：每轮 pump(interval) 后重读帧，
            # 最多等 max_retries 轮——鸡会自己走进邻格；等不到才 fail-closed。
            transitions = 0
            while row is None and cands and waited < plan["max_retries"]:
                waited += 1
                conn.pump(interval)
                row = self._pick_track_target(conn, plan)
                cands = self._track_candidates(conn, plan)
                if row is not None:
                    # **状态转移**（卡 openmir2-probe-dsl-track-adjacency-flake）：从「无相邻候选」
                    # 变成「已相邻」——这是**事件**，与墙钟无关，冲满载也不会变。
                    transitions += 1
            if row is None:
                last_known = ("(%d,%d) actor=%d seq=%s"
                              % (last["x"], last["y"], last["actor"], last["last_seq"])
                              if last else "无任何帧")
                if cands:
                    near = self._format_track_candidates(cands)
                    self.steps.append({"index": idx, "kind": "kill", "mode": "track",
                                       "selector": plan["track"], "result": "no-adjacent",
                                       "candidates": near, "waited": waited, "adjacent_transitions": transitions,
                                       "swings": swings, "retries": retries,
                                       "note": plan.get("note", "")})
                    raise StepFailure(
                        "steps[%s].kill(track): 有 %d 个匹配目标但**都不在八向相邻格**"
                        "（CM_HIT 只能打 GetPoseCreate() 的正前方格）；已等 %d 轮（每轮 %dms，"
                        "不注入移动帧）仍无相邻；最近的：%s；最后已出手目标 %s"
                        % (idx, len(cands), waited, interval, near, last_known))
                self.steps.append({"index": idx, "kind": "kill", "mode": "track",
                                   "selector": plan["track"], "result": "target-gone",
                                   "waited": waited, "adjacent_transitions": transitions,
                                   "last_known": last_known, "swings": swings,
                                   "retries": retries, "note": plan.get("note", "")})
                vis = visible_actors(conn.frames, self.state.get("self_actor"))
                for r in vis:
                    r["dead"] = self._actor_dead(conn, r["actor"])
                raise StepFailure(
                    "steps[%s].kill(track): 目标已消失/死亡，拒绝空打；最后已知 %s；可见集：%s"
                    % (idx, last_known, format_actors(vis)))
            last = row
            tx, ty = row["x"], row["y"]
            direction = DIRECTION_BY_DELTA.get((tx - sx, ty - sy))
            if direction is None:
                raise StepFailure(
                    "steps[%s].kill(track): 目标 actor=%d 当前在 (%d,%d)，与自身 (%d,%d) 不八向相邻"
                    " ⇒ 需手动站位（本步不走位；用 send/move 步把角色挪到目标邻格后重跑）"
                    % (idx, row["actor"], tx, ty, sx, sy))
            raw = conn.send(plan["self_pos"], plan["turn_ident"], 0, direction, 0, b"")
            turns.append(direction)
            self._log_send(conn, raw, {"index": idx, "kind": "kill.track_turn",
                                       "ident": plan["turn_ident"], "recog": plan["self_pos"],
                                       "tag": direction, "target": row["actor"],
                                       "note": plan.get("note", "")}, now_ms() - self.t0_ms)
            conn.pump(interval)
            again = self._pick_track_target(conn, plan)
            if again is None or again["actor"] != row["actor"] \
                    or (again["x"], again["y"]) != (tx, ty):
                retries += 1
                if retries > plan["max_retries"]:
                    lastn = again or last
                    self.steps.append({"index": idx, "kind": "kill", "mode": "track",
                                       "selector": plan["track"], "result": "retries-exhausted",
                                       "last_known": "(%d,%d) actor=%d seq=%s"
                                                     % (lastn["x"], lastn["y"], lastn["actor"],
                                                        lastn["last_seq"]),
                                       "swings": swings, "retries": retries,
                                       "note": plan.get("note", "")})
                    raise StepFailure(
                        "steps[%s].kill(track): 出手前复核失败 %d 次（max_retries=%d：允许 %d 次"
                        "重算，第 %d 次仍不一致才报错）——目标最后已知 (%d,%d) actor=%d seq=%s"
                        % (idx, retries, plan["max_retries"], plan["max_retries"],
                           plan["max_retries"] + 1, lastn["x"], lastn["y"],
                           lastn["actor"], lastn["last_seq"]))
                continue
            raw = conn.send(plan["self_pos"], plan["ident"], 0, direction, 0, b"")
            swings += 1
            self._log_send(conn, raw, {"index": idx, "kind": "kill.swing",
                                       "ident": plan["ident"], "recog": plan["self_pos"],
                                       "tag": direction, "swing": swings,
                                       "target": row["actor"], "note": plan.get("note", "")},
                           now_ms() - self.t0_ms)
            before = conn.recorder.seq
            conn.pump(interval)
            matched = None
            for seq, fr in conn.frames:
                if seq > before and fr.ident in death and (
                        fr.recog == row["actor"] or (fr.param == tx and fr.tag == ty)):
                    matched = (seq, fr)
                    break
            if matched:
                seq, fr = matched
                self._write_last_kill_xy(conn, idx, tx | (ty << 16), fr, death, before,
                                         actor=row.get("actor"))
                self.steps.append({"index": idx, "kind": "kill", "mode": "track",
                                   "selector": plan["track"], "result": "dead",
                                   "target": row["actor"], "target_xy": tx | (ty << 16),
                                   "direction": direction, "swings": swings,
                                   "retries": retries, "turns": turns,
                                   "waited": waited, "adjacent_transitions": transitions,
                                   "matched_seq": seq, "matched_ident": fr.ident,
                                   "matched_recog": fr.recog, "note": plan.get("note", "")})
                return
            if swings >= plan["max_swings"]:
                self.steps.append({"index": idx, "kind": "kill", "mode": "track",
                                   "selector": plan["track"], "result": "alive",
                                   "target": row["actor"], "target_xy": tx | (ty << 16),
                                   "swings": swings, "retries": retries,
                                   "note": plan.get("note", "")})
                raise StepFailure(
                    "steps[%s].kill(track): target alive after %d swing(s) (actor=%d at (%d,%d)); "
                    "no death frame among %s"
                    % (idx, swings, row["actor"], tx, ty, sorted(death)))

    def _write_last_kill_xy(self, conn, idx, step_xy, matched, death_idents, since_seq,
                            actor=None):
        """写 `self.state["last_kill_xy"]`（卡 `openmir2-probe-runtime-param-last-kill-xy`）。

        取值规则（**不许猜**）：
          * 匹配到的那帧死亡帧的 `param/tag` 恰为击杀步目标格 ⇒ 采纳（两种 kill 模式的常态）；
          * 它不是带坐标的形态时（例如 `SM_DEATH(32)` 的可见性刷新），在本次 kill 窗口内
            的死亡帧里找一帧 `param/tag == 目标格`；
          * 都找不到 ⇒ **fail-closed**：打印 matched 帧的 param/tag、步目标格、窗口内全部
            死亡帧的 (seq, ident, param, tag)，**绝不写一个猜出来的值**。
        """
        def cell(fr):
            return (fr.param & 0xFFFF) | ((fr.tag & 0xFFFF) << 16)

        def _store():
            self.state["last_kill_xy"] = step_xy
            self.state["last_kill_x"] = step_xy & 0xFFFF
            self.state["last_kill_y"] = (step_xy >> 16) & 0xFFFF
            self.state["last_kill_actor"] = actor

        if matched is not None and cell(matched) == step_xy:
            _store()
            return
        seen = []
        for seq, fr in conn.frames:
            if seq > since_seq and fr.ident in death_idents:
                seen.append((seq, fr.ident, fr.param, fr.tag))
                if cell(fr) == step_xy:
                    _store()
                    return
        raise StepFailure(
            "steps[%s].kill: 死亡帧的 param/tag 与击杀步目标格 (%d,%d) 对不上 ⇒ 拒绝写 "
            "last_kill_xy（matched 帧 ident=%s param=%s tag=%s；本次窗口内死亡帧"
            "(seq,ident,param,tag)=%r；step_xy=%d）——不允许猜：先用帧序确认尸体格"
            % (idx, step_xy & 0xFFFF, (step_xy >> 16) & 0xFFFF,
               matched.ident if matched is not None else None,
               matched.param if matched is not None else None,
               matched.tag if matched is not None else None, seen[:8], step_xy))

    def _execute_kill(self, conn, plan):
        """击杀步（卡 `openmir2-probe-kill-step`）：转身 → 连击 → 等死亡帧。

        三态失败可分（卡面验收②）：
          ① `no target frames at (x,y)` —— 整个窗口没有目标格的任何帧（`fixtures.monsters`
             未生效 / 落点不同格；也含「0 伤害打空」：SM_STRUCK 只在 wParam>0 时才发，
             PlayObject.Message.cs:1564）；
          ② `target alive after N swing(s)` —— 收到过目标格的活动帧（SM_TURN/SM_DEATH 带坐标）
             或带伤害的他人 SM_STRUCK，但没等到死亡帧；
          ③ 「死了但屠宰不接受」不在本步——由后续 `wait_for(33/637)` 超时表达（不同的步）。
        """
        idx = plan["index"]
        if plan.get("track"):
            return self._execute_kill_track(conn, plan, idx)
        tx = plan["target_xy"] & 0xFFFF
        ty = (plan["target_xy"] >> 16) & 0xFFFF
        sx = plan["self_pos"] & 0xFFFF
        sy = (plan["self_pos"] >> 16) & 0xFFFF
        direction = DIRECTION_BY_DELTA.get((tx - sx, ty - sy))
        if direction is None:  # plan_step 已拒；这里再兜一次（fail-closed）
            raise ScenarioError(
                "steps[%s].kill: target (%d,%d) 与自身 (%d,%d) 非八向相邻"
                % (idx, tx, ty, sx, sy))
        interval = plan["interval_ms"]
        death = set(plan["wait_idents"])
        start_seq = conn.recorder.seq
        # 1) 转身：CM_TURN 的 tag=Dir、recog=自身坐标（ClientChangeDir 只在 x/y==自身时改 Dir）
        raw = conn.send(plan["self_pos"], plan["turn_ident"], 0, direction, 0, b"")
        self._log_send(conn, raw, {"index": idx, "kind": "kill.turn",
                                   "ident": plan["turn_ident"],
                                   "recog": plan["self_pos"], "tag": direction,
                                   "note": plan.get("note", "")},
                       now_ms() - self.t0_ms)
        conn.pump(interval)  # 不同 ident 之间要 >= ActionIntervalTime(350ms)
        swings = 0
        matched = None
        while swings < plan["max_swings"]:
            raw = conn.send(plan["self_pos"], plan["ident"], 0, direction, 0, b"")
            swings += 1
            self._log_send(conn, raw, {"index": idx, "kind": "kill.swing",
                                       "ident": plan["ident"],
                                       "recog": plan["self_pos"], "tag": direction,
                                       "swing": swings,
                                       "note": plan.get("note", "")},
                           now_ms() - self.t0_ms)
            before = conn.recorder.seq
            conn.pump(interval)
            for seq, fr in conn.frames:
                if seq > before and fr.ident in death and fr.param == tx and fr.tag == ty:
                    matched = (seq, fr)
                    break
            if matched:
                break
        rec = {"index": idx, "kind": "kill", "target_xy": plan["target_xy"],
               "self_pos": plan["self_pos"], "direction": direction,
               "swings": swings, "max_swings": plan["max_swings"],
               "interval_ms": interval, "wait_idents": sorted(death),
               "note": plan.get("note", "")}
        if matched:
            seq, fr = matched
            self._write_last_kill_xy(conn, idx, plan["target_xy"], fr, death, start_seq,
                                     actor=fr.recog)
            rec.update(result="dead", matched_seq=seq, matched_ident=fr.ident,
                       matched_recog=fr.recog)
            self.steps.append(rec)
            return
        window = [(s_, fr) for (s_, fr) in conn.frames if s_ > start_seq]
        self_actor = self.state.get("self_actor")
        struck = [(s_, fr.recog, fr.series) for (s_, fr) in window
                  if fr.ident == SM_STRUCK and fr.series > 0
                  and (self_actor is None or fr.recog != self_actor)]
        at_cell = [(s_, fr.ident, fr.recog) for (s_, fr) in window
                   if fr.param == tx and fr.tag == ty
                   and fr.ident in (SM_TURN, SM_DEATH, SM_NOWDEATH)]
        rec.update(result=("alive" if (struck or at_cell) else "no-target"),
                   struck=struck[:5], frames_at_cell=at_cell[:5])
        self.steps.append(rec)
        if struck or at_cell:
            raise StepFailure(
                "steps[%s].kill: target alive after %d swing(s) at (%d,%d) — no death frame "
                "among %s; damage-carrying SM_STRUCK(31)=%r; frames at cell(SM_TURN/DEATH)=%r"
                % (idx, swings, tx, ty, sorted(death), rec["struck"],
                   rec["frames_at_cell"]))
        raise StepFailure(
            "steps[%s].kill: no target frames at (%d,%d) after %d swing(s) — "
            "fixtures.monsters 未生效/落点不同格（或 0 伤害打空：SM_STRUCK 只在 wParam>0 "
            "时才发，PlayObject.Message.cs:1564）" % (idx, tx, ty, swings))

    # ---- 「同一账号再登录」驱动步（卡 openmir2-softclose-reconnect-scenario） ----
    def relogin(self, conn, plan):
        """关掉当前 GameGate 连接 → settle → **重跑首登同一条链** → 断言两段 ActorId 相同。

        返回新的 GameGate 连接（主循环后续步骤都改用它）。

        * 协议语义零改动：只调用 [`do_login_gate`]/[`do_select_char`]/[`do_enter_world`]；
        * 第二段 conn 的 `phase` = `login2`/`selgate2`/`gamegate2`（帧行可分段）；
        * `assert_same_actor`（默认 true）把「两段 ActorId 相同」做成 in-process 断言：
          这是「重连后名字/行会是新值」判据的**前提**，前提不成立时那条判据恒真（假绿）；
        * `chain["segments"]` 记两段的 ActorId / SM_LOGON 字段 / settle，供证据侧复核。
        """
        prev_actor = self.state.get("self_actor")
        prev_world = dict(self.chain.get("world_entered") or {})
        prev_phase = conn.phase
        conn.close()
        self.chain.setdefault("closed", []).append(conn.label)
        settle = plan["settle_ms"]
        if settle:
            # 等 server 侧把 soft-close 的存档/清场跑完（oracle 的「角色数据保存中」窗口）。
            time.sleep(settle / 1000.0)
        login_conn, selgate_addr, session = do_login_gate(self, self.args, phase="login2")
        sg_conn, char_name, gg_addr = do_select_char(
            self, self.args, selgate_addr, session, None, phase="selgate2")
        gg = do_enter_world(self, self.args, gg_addr, char_name, session, phase="gamegate2")
        for c in (login_conn, sg_conn):
            c.close()
            self.chain.setdefault("closed", []).append(c.label)
        self.gamegate = gg
        # 下一条 wait_for 的下界降到段2 入场（SM_LOGON）seq：settle/dwell 期间已缓冲的
        # 段2 帧（SM_FEATURECHANGED 批等）不算「步前历史」。防误匹配由 recog_is 过滤保证。
        gg.match_floor_seq = (self.chain.get("world_entered") or {}).get("seq")
        new_actor = self.state.get("self_actor")
        row = {
            "index": plan["index"], "kind": "relogin",
            "t_ms": now_ms() - self.t0_ms,
            "settle_ms": settle,
            "prev_phase": prev_phase, "prev_actor": prev_actor,
            "new_phase": gg.phase, "new_actor": new_actor,
            "char_name": char_name,
            "assert_same_actor": plan["assert_same_actor"],
            "same_actor": prev_actor == new_actor,
            "prev_world_entered": prev_world,
            "new_world_entered": dict(self.chain.get("world_entered") or {}),
            "note": plan.get("note", ""),
        }
        self.steps.append(row)
        self.chain.setdefault("segments", []).append(
            {k: row[k] for k in ("kind", "t_ms", "prev_phase", "prev_actor",
                                 "new_phase", "new_actor", "same_actor", "char_name")})
        if plan["assert_same_actor"] and prev_actor != new_actor:
            raise StepFailure(
                "steps[%s]: relogin 后 ActorId 变了（prev=%r new=%r）⇒「重连后名字/行会是新值」"
                "这条判据的前提不成立：id 不同时它恒真（假绿）。若本场景不判 id 复用，"
                "请显式写 \"assert_same_actor\": false 并说明理由"
                % (plan["index"], prev_actor, new_actor))
        return gg

    def execute_step(self, conn, plan):
        idx = plan["index"]
        kind = plan["kind"]
        # 「玩家登录后的第一份可见快照」界：进世界 + dwell 之后、**第一个场景步**执行前的帧序号。
        # 固定 NPC 随地图加载下发（早于此刻），怪是后来刷的（晚于此刻）——`pos:` 的静态判定用它
        # （卡 `openmir2-probe-npc-addressing-followups` 的 N2；启发式，不是协议级类别）。
        if "snapshot_end_seq" not in self.state and conn is not None:
            self.state["snapshot_end_seq"] = getattr(conn.recorder, "seq", None)
        default_timeout = self.args.timeout_ms
        if kind == "kill":
            self._execute_kill(conn, plan)
            return
        if kind == "walk":
            self._execute_walk(conn, plan)
            return
        if kind == "sleep":
            time.sleep(plan["ms"] / 1000.0)
            self.steps.append({"index": idx, "kind": "sleep", "ms": plan["ms"]})
            return
        if kind == "dlg_select_any":
            recog = plan.get("recog")
            if recog is None:
                recog = self.state["last_merchant_recog"]
            if recog is None:
                raise ScenarioError(
                    "steps[%s].dlg_select_any: no SM_MERCHANTSAY(643) seen yet; cannot infer "
                    "NPC recog (fail-closed)" % plan["index"])
            page = self.state.get("page")
            links = list(page["links"]) if page else []
            chosen = choose_link(plan["candidates"], links)
            if chosen is None:
                raise StepFailure(
                    "steps[%s].dlg_select_any: none of %r is a link on the current page "
                    "(page ident=%r seq=%r); page links=%r; page text=%r"
                    % (plan["index"], plan["candidates"],
                       page.get("ident") if page else None,
                       page.get("seq") if page else None,
                       links, page.get("text") if page else None))
            body = chosen.encode("gbk")
            raw = conn.send(recog, CM_MERCHANTDLGSELECT, 0, 0, 0, body)
            self._log_send(conn, raw, dict(plan, recog=recog, body=body),
                           now_ms() - self.t0_ms)
            self.state["last_selected_label"] = chosen
            self.steps.append({"index": plan["index"], "kind": "dlg_select_any",
                               "candidates": plan["candidates"], "links": links,
                               "chosen": chosen, "recog": recog,
                               "note": plan.get("note", "")})
            return
        if kind == "repeat":
            attempts = []
            for k in range(plan["times"]):
                self.state["last_selected_label"] = None
                for j, sub in enumerate(plan["steps"]):
                    # 内层 pacing 与顶层同口径（`delay_ms` 缺省取 `--between-ms`）；
                    # 整个 repeat 的第一步不额外延迟（顶层循环已在 repeat 之前等过）。
                    if not (k == 0 and j == 0):
                        delay = (sub["delay_ms"] if sub["delay_ms"] is not None
                                 else getattr(self.args, "between_ms", 0))
                        if delay:
                            time.sleep(delay / 1000.0)
                    self.execute_step(conn, sub)
                page = self.state.get("page")
                attempts.append({"attempt": k + 1,
                                 "links": list(page["links"]) if page else [],
                                 "selected": self.state.get("last_selected_label")})
                want = plan.get("stop_on_select")
                if want and self.state.get("last_selected_label") == want:
                    self.steps.append({"index": plan["index"], "kind": "repeat",
                                       "times": plan["times"], "stop_on_select": want,
                                       "attempts": attempts, "stopped": True,
                                       "note": plan.get("note", "")})
                    return
            raise StepFailure(
                "steps[%s].repeat: stop_on_select %r not reached in %d attempt(s); "
                "per-attempt pages (links/selected)=%r"
                % (plan["index"], plan.get("stop_on_select"), plan["times"], attempts))
        if kind == "eat_additems":
            timeout = plan["timeout_ms"] if plan.get("timeout_ms") is not None else default_timeout
            t0 = now_ms()
            after = conn.recorder.seq
            got_frames = []
            while len(got_frames) < plan["count"]:
                remain = timeout - (now_ms() - t0)
                if remain <= 0:
                    break
                got = conn.wait_for(plan["idents"], remain, after, None, None)
                if got is None:
                    break
                seq, fr = got
                after = seq
                got_frames.append((seq, fr))
            if len(got_frames) < plan["count"]:
                raise StepFailure(
                    "steps[%s].eat_additems: 只收到 %d/%d 条 ident=%s 帧（%.0fms 内）；"
                    "缺帧/坏帧一律失败，不跳过"
                    % (idx, len(got_frames), plan["count"], plan["idents"], timeout))
            items = [decode_additem_client_item(fr) for _seq, fr in got_frames]
            sent = []
            for j, item in enumerate(items):
                body = item["name"].encode("gbk")
                raw = conn.send(item["make_index"], CM_EAT, 0, 0, 0, body)
                self._log_send(conn, raw, {
                    "index": idx, "ident": CM_EAT, "recog": item["make_index"],
                    "param": 0, "tag": 0, "series": 0, "body": body,
                    "note": plan.get("note", ""),
                }, now_ms() - self.t0_ms)
                sent.append({"make_index": item["make_index"], "name": item["name"],
                             "seq": got_frames[j][0]})
                if j + 1 < len(items) and plan.get("interval_ms"):
                    time.sleep(plan["interval_ms"] / 1000.0)
            self.steps.append({"index": idx, "kind": "eat_additems",
                               "count": plan["count"], "idents": plan["idents"],
                               "items": sent, "note": plan.get("note", "")})
            return
        if kind == "send" or kind in ("say", "click_npc", "dlg_select"):
            def _resolve_token(name):
                token = plan.get(name + "_token")
                if not token:
                    return plan.get(name)
                # 令牌名带 `@`（场景里可读），state 里的键不带 `@`。
                v = self.state.get(token[1:])
                if v is None:
                    raise ScenarioError(
                        "steps[%s].send.%s: 运行期令牌 %r 没有值——本轮 kill 尚未成功执行"
                        "（fail-closed：**不回落 0，也不拿静态 params 顶替**，否则会退回"
                        "「固定格打空」的形态）。可用令牌：%s"
                        % (idx, name, token, ", ".join(sorted(RUNTIME_TOKENS))))
                return v

            recog = _resolve_token("recog")
            _tok_param = _resolve_token("param")
            _tok_tag = _resolve_token("tag")
            _tok_series = _resolve_token("series")
            if kind == "click_npc" and plan.get("_auto_recog") == "last_turn":
                recog = self.state.get("last_turn_recog")
                if recog is None:
                    raise ScenarioError(
                        "steps[%s].click_npc: no non-self SM_TURN(10) seen yet; "
                        "cannot infer NPC recog (fail-closed)" % idx)
                picked = self._verify_last_turn_merchant(conn, idx, recog)
                self.steps.append({"index": idx, "kind": "click_npc",
                                   "selector": {"kind": "last_turn"}, "actor": recog,
                                   "name": picked.get("name"), "x": picked["x"],
                                   "y": picked["y"], "tail": picked.get("tail"),
                                   "first_seq": picked.get("first_seq"),
                                   "moves": picked.get("moves"),
                                   "static_why": picked.get("_static_why"),
                                   "note": plan.get("note", "")})
            if kind == "click_npc" and plan.get("_npc_selector"):
                recog, picked = self._resolve_npc_selector(conn, plan["_npc_selector"], idx)
                self.steps.append({"index": idx, "kind": "click_npc",
                                   "selector": plan["_npc_selector"], "actor": recog,
                                   "name": picked.get("name"), "x": picked["x"],
                                   "y": picked["y"], "tail": picked.get("tail"),
                                   "first_seq": picked.get("first_seq"),
                                   "moves": picked.get("moves"),
                                   "static_why": picked.get("_static_why"),
                                   "note": plan.get("note", "")})
            if kind == "dlg_select" and plan.get("_needs_merchant_recog"):
                recog = self.state["last_merchant_recog"]
                if recog is None:
                    raise ScenarioError(
                        "steps[%s].dlg_select: no SM_MERCHANTSAY(643) seen yet; "
                        "cannot infer NPC recog (fail-closed)" % idx)
            raw = conn.send(recog, plan["ident"], _tok_param, _tok_tag, _tok_series,
                            plan.get("body") or b"")
            self._log_send(conn, raw, dict(plan, recog=recog, param=_tok_param,
                                           tag=_tok_tag, series=_tok_series),
                           now_ms() - self.t0_ms)
            return
        if kind == "wait_for":
            after = conn.recorder.seq
            # relogin 后的连接带 match_floor_seq（段2 入场 seq）：下界降到 floor，让
            # relogin 步 settle/dwell 期间已缓冲的帧可被本步命中（run5：段2 41 批
            # t+9447 在 15s 窗内仍超时——步起始下界把它们排除了）。防误匹配由
            # recog_is 过滤保证（旧 id 帧对 recog_is=self 恒假）。非 relogin 路径
            # floor=None ⇒ 原语义零变化。
            if conn.match_floor_seq is not None:
                after = min(after, conn.match_floor_seq)
            t_start = now_ms()
            timeout = plan["timeout_ms"] if plan["timeout_ms"] is not None else default_timeout
            recog_filter = self._recog_filter(plan, idx)
            predicate = compile_frame_predicate(plan)
            got = conn.wait_for(plan["idents"] if plan["idents"] else None,
                                timeout, after, recog_filter, predicate)
            rec = {"index": idx, "kind": "wait_for", "idents": plan["idents"],
                   "timeout_ms": timeout, "t_ms": t_start - self.t0_ms,
                   "waited_ms": now_ms() - t_start, "matched": got is not None,
                   "note": plan.get("note", "")}
            if recog_filter is not None:
                # 加性字段：只在用了来源过滤时出现（旧场景的 run.json 逐字节不变）
                rec["recog"] = plan.get("recog")
                rec["recog_is"] = plan.get("recog_is")
            if got is None:
                self.steps.append(rec)
                raise StepFailure("steps[%s]: timeout waiting for ident(s) %s after %.0fms"
                                  % (idx, plan["idents"], timeout))
            seq, fr = got
            rec.update(matched_seq=seq, matched_ident=fr.ident, matched_recog=fr.recog,
                       matched_body_hex=fr.body.hex())
            if predicate is not None:
                rec["matched_frame_class"] = fr.frame_class
                rec["matched_body_text"] = decode_text(fr.body_decoded, "gbk", "replace")
            self.steps.append(rec)
            return
        if kind == "wait_frames":
            timeout = plan["timeout_ms"] if plan.get("timeout_ms") is not None else default_timeout
            t_start = now_ms()
            recog_filter = self._recog_filter(plan, idx)
            ok = conn.wait_frames(plan["count"], plan["idents"], timeout, recog_filter)
            seen = _sorted_protocol_idents(conn.frames, recog_filter)
            rec = {"index": idx, "kind": "wait_frames", "count": plan["count"],
                   "idents": plan["idents"], "timeout_ms": timeout,
                   "t_ms": t_start - self.t0_ms, "waited_ms": now_ms() - t_start,
                   "total_frames": len(conn.frames),
                   "seen_idents": seen,
                   "matched": ok, "note": plan.get("note", "")}
            if recog_filter is not None:
                rec["recog"] = plan.get("recog")
                rec["recog_is"] = plan.get("recog_is")
            self.steps.append(rec)
            if not ok:
                raise StepFailure("steps[%s]: wait_frames count=%d idents=%s not met in %.0fms "
                                  "(have %d frames)"
                                  % (idx, plan["count"], plan["idents"], timeout,
                                     len(conn.frames)))
            return
        if kind == "wait_idents":
            timeout = plan["timeout_ms"] if plan["timeout_ms"] is not None else default_timeout
            t_start = now_ms()
            recog_filter = self._recog_filter(plan, idx)
            missing, waited = conn.wait_idents(plan["idents"], timeout, recog_filter)
            seen = _sorted_protocol_idents(conn.frames, recog_filter)
            rec = {"index": idx, "kind": "wait_idents", "idents": plan["idents"],
                   "timeout_ms": timeout, "t_ms": t_start - self.t0_ms,
                   "waited_ms": waited, "seen_idents": seen,
                   "missing_idents": missing, "matched": not missing,
                   "note": plan.get("note", "")}
            if recog_filter is not None:
                rec["recog"] = plan.get("recog")
                rec["recog_is"] = plan.get("recog_is")
            self.steps.append(rec)
            if missing:
                raise StepFailure(
                    "steps[%s]: timeout waiting for ident(s) %s after %.0fms "
                    "(missing %s; seen %s)"
                    % (idx, plan["idents"], timeout, missing, seen))
            return
        raise ScenarioError("steps[%s]: unhandled action %r" % (idx, kind))


def _chain_send(run, conn, recog, ident, body=b"", note=""):
    raw = conn.send(recog, ident, body=body)
    run.chain.setdefault("sends", []).append({
        "t_ms": now_ms() - run.t0_ms, "conn": conn.label, "ident": ident,
        "recog": recog, "body_len": len(body), "body_hex": bytes(body).hex(),
        "frame_hex": raw.hex(), "frame_sha256": sha256_hex(raw), "note": note,
    })
    return raw


def _decode_body_text(frame, what):
    try:
        return decode_text(frame.body_decoded, "gbk", "strict")
    except UnicodeDecodeError as ex:
        raise ProbeError("%s: body is not valid GBK: %s" % (what, ex))


def do_login_gate(run, args, phase="login"):
    """登录 + 选服，返回 (login_conn, selgate_addr, session)。

    `phase` 只影响 `frames.ndjson` 的段标注（`relogin` 步传 `"login2"`，见 [Run.relogin]）；
    连接标签仍是 `login`，行为与首登逐字节相同。
    """
    conn = Conn(_run_conn_label(run, "login"), run.recorder)
    run.conns.append(conn)
    conn.phase = phase
    host, port = parse_hostport(args.login_gate, "--login-gate")
    try:
        conn.connect(host, port, args.timeout_ms / 1000.0)
    except OSError as ex:
        raise StepFailure("login gate %s unreachable: %r" % (args.login_gate, ex))
    run.chain["login_gate"] = conn.peer
    body = ("%s/%s" % (args.account, args.password)).encode("gbk")
    after = conn.recorder.seq
    _chain_send(run, conn, 0, CM_IDPASSWORD, body, "CM_IDPASSWORD")
    got = conn.wait_for([SM_PASSOK_SELECTSERVER, SM_NEEDUPDATE_ACCOUNT],
                         args.timeout_ms, after)
    if got is None:
        raise StepFailure("login: no SM_PASSOK_SELECTSERVER(%d) within %dms"
                          % (SM_PASSOK_SELECTSERVER, args.timeout_ms))
    seq, fr = got
    run.chain["login_result"] = {"ident": fr.ident, "recog": fr.recog, "seq": seq}
    if fr.ident == SM_NEEDUPDATE_ACCOUNT:
        raise ProbeError("login: server demands SM_NEEDUPDATE_ACCOUNT(531); "
                         "password-update flow is not modelled (fail-closed)")

    # CM_SELECTSERVER
    after = conn.recorder.seq
    _chain_send(run, conn, 0, CM_SELECTSERVER, args.server_name.encode("gbk"), "CM_SELECTSERVER")
    got = conn.wait_for([SM_SELECTSERVER_OK], args.timeout_ms, after)
    if got is None:
        raise StepFailure("select-server: no SM_SELECTSERVER_OK(530) within %dms"
                          % args.timeout_ms)
    seq, fr = got
    text = _decode_body_text(fr, "SM_SELECTSERVER_OK")
    parts = text.split("/")
    if len(parts) < 3:
        raise ProbeError("SM_SELECTSERVER_OK body needs ip/port/session, got %r" % text)
    sg_ip, sg_port_s, session = parts[0], parts[1], parts[2]
    try:
        sg_port = int(sg_port_s)
    except ValueError:
        raise ProbeError("SM_SELECTSERVER_OK port is not an int: %r" % sg_port_s)
    if not (0 < sg_port < 65536):
        raise ProbeError("SM_SELECTSERVER_OK port out of range: %r" % sg_port_s)
    run.chain["select_server"] = {"body": text, "selgate": "%s:%d" % (sg_ip, sg_port),
                                  "session": session}
    if sg_ip in ("", "0.0.0.0"):
        sg_ip = host
        run.chain["select_server"]["host_substituted"] = host
    return conn, (sg_ip, sg_port), session


def _query_chr(run, conn, args, session):
    """`CM_QUERYCHR` 一轮：返回角色列表（`SM_QUERYCHR_FAIL` ⇒ StepFailure）。"""
    after = conn.recorder.seq
    _chain_send(run, conn, 0, CM_QUERYCHR,
                ("%s/%s" % (args.account, session)).encode("gbk"), "CM_QUERYCHR")
    got = conn.wait_for([SM_QUERYCHR, SM_QUERYCHR_FAIL], args.timeout_ms, after)
    if got is None:
        raise StepFailure("query-chr: no SM_QUERYCHR(520) within %dms" % args.timeout_ms)
    seq, fr = got
    if fr.ident == SM_QUERYCHR_FAIL:
        raise StepFailure("query-chr: server returned SM_QUERYCHR_FAIL(527) "
                          "(session not accepted)")
    return parse_char_list(_decode_body_text(fr, "SM_QUERYCHR"))


def _do_newchr(run, conn, args, session, plan, names):
    """执行 `newchr` 步（SelGate 相位）：`CM_NEWCHR(101)` → 成功/复用/显式失败。

    oracle 链：`BotSrv/.../SelectChrScene.cs:237-241` 的 `SendNewChr(uid,uname,shair,sjob,ssex)`
    ⇒ SelGate 透传 DB ⇒ `DBSrv UserService.NewChr`（`:566-666`）⇒
    `SM_NEWCHR_SUCCESS(521)` / `SM_NEWCHR_FAIL(522, Recog=nCode)`；
    成功时 Bot 侧 `RobotPlayer.Operate.cs:175-176` 会 **重新 `SendQueryChr()`**（本函数同样重查）。
    """
    name = plan["name"]
    if args.char_name and args.char_name.lower() != name.lower():
        raise ScenarioError(
            "--char-name %r conflicts with scenario newchr.name %r (fail-closed)"
            % (args.char_name, name))
    if not args.account:
        raise ScenarioError("newchr needs --account (payload starts with the login account)")
    body = newchr_payload(args.account, name, plan["hair"], plan["job"], plan["sex"])
    after = conn.recorder.seq
    _chain_send(run, conn, 0, CM_NEWCHR, body, "CM_NEWCHR")
    got = conn.wait_for([SM_NEWCHR_SUCCESS, SM_NEWCHR_FAIL, SM_OUTOFCONNECTION],
                        args.timeout_ms, after)
    frames = [(seq, fr) for (seq, fr) in conn.frames if seq > after]
    base = {"index": plan["index"], "kind": "newchr", "phase": "selgate",
            "name": name, "job": plan["job"], "hair": plan["hair"], "sex": plan["sex"],
            "note": plan.get("note", "")}
    if got is None:
        base["result"] = "no-reply"
        run.chain["newchr"] = base
        run.steps.append(base)
        raise StepFailure("newchr(name=%r): no SM_NEWCHR_SUCCESS/FAIL within %dms; "
                          "frames since newchr=%r"
                          % (name, args.timeout_ms,
                             [(s_, f_.ident, f_.recog) for (s_, f_) in frames]))
    seq, fr = got
    if fr.ident == SM_OUTOFCONNECTION:
        base["result"] = "disconnected"
        run.chain["newchr"] = base
        run.steps.append(base)
        raise StepFailure("newchr(name=%r): server returned SM_OUTOFCONNECTION(528)" % name)
    if fr.ident == SM_NEWCHR_SUCCESS:
        base["result"] = "created"
        run.chain["newchr"] = base
        run.steps.append(base)
        return name
    n_code = fr.recog
    base["n_code"] = n_code
    if newchr_should_reuse(plan["on_exists"], n_code, names, name):
        base["result"] = "reused"
        run.chain["newchr"] = base
        run.steps.append(base)
        return name
    base["result"] = "failed"
    run.chain["newchr"] = base
    run.steps.append(base)
    raise StepFailure("steps[%s].newchr(name=%r, on_exists=%r): %s"
                      % (plan["index"], name, plan["on_exists"],
                         newchr_fail_message(n_code, frames)))


def do_select_char(run, args, selgate_addr, session, plans=None, phase="selgate"):
    """SelGate 查询/选择角色，返回 (selgate_conn, char_name, gamegate_addr)。

    `plans` 里的 `newchr` 步在**这里**执行（进世界之前）；主步骤循环会跳过它。
    `relogin` 重跑本链时传 `plans=None`（不许重复建号）与 `phase="selgate2"`。
    """
    conn = Conn(_run_conn_label(run, "selgate"), run.recorder)
    run.conns.append(conn)
    conn.phase = phase
    sg_ip, sg_port = selgate_addr
    try:
        conn.connect(sg_ip, sg_port, args.timeout_ms / 1000.0)
    except OSError as ex:
        raise StepFailure("selgate %s:%d unreachable: %r" % (sg_ip, sg_port, ex))
    run.chain["selgate"] = conn.peer
    chars = _query_chr(run, conn, args, session)
    run.chain["char_list"] = chars
    names = [c["name"] for c in chars]
    nc_plan = next((p for p in (plans or []) if p["kind"] == "newchr"), None)
    if nc_plan is not None:
        char_name = _do_newchr(run, conn, args, session, nc_plan, names)
        # oracle `SM_NEWCHR_SUCCESS` ⇒ Bot 重新 QueryChr（新角色进列表）
        chars = _query_chr(run, conn, args, session)
        run.chain["char_list_after_newchr"] = chars
        names = [c["name"] for c in chars]
        if not any(n.lower() == char_name.lower() for n in names):
            raise StepFailure(
                "newchr(name=%r) 成功但刷新后的 SM_QUERYCHR 列表里没有该角色：%s（fail-closed）"
                % (char_name, names))
        if char_name not in names:
            char_name = next(n for n in names if n.lower() == char_name.lower())
    elif args.char_name:
        if args.char_name not in names:
            raise ProbeError("char %r not in server list %s (fail-closed)"
                             % (args.char_name, names))
        char_name = args.char_name
    else:
        if not names:
            raise StepFailure("query-chr: account has no characters")
        char_name = names[0]
    run.chain["char_name"] = char_name

    after = conn.recorder.seq
    _chain_send(run, conn, 0, CM_SELCHR,
                ("%s/%s" % (args.account, char_name)).encode("gbk"), "CM_SELCHR")
    got = conn.wait_for([SM_STARTPLAY, SM_STARTFAIL, SM_OUTOFCONNECTION],
                         args.timeout_ms, after)
    if got is None:
        raise StepFailure("select-chr: no SM_STARTPLAY(525) within %dms" % args.timeout_ms)
    seq, fr = got
    if fr.ident == SM_STARTFAIL:
        raise StepFailure("select-chr: server returned SM_STARTFAIL(526) (server full)")
    if fr.ident == SM_OUTOFCONNECTION:
        raise StepFailure("select-chr: server returned SM_OUTOFCONNECTION(528)")
    text = _decode_body_text(fr, "SM_STARTPLAY")
    parts = text.split("/")
    if len(parts) < 2:
        raise ProbeError("SM_STARTPLAY body needs ip/port, got %r" % text)
    gg_ip, gg_port_s = parts[0], parts[1]
    try:
        gg_port = int(gg_port_s)
    except ValueError:
        raise ProbeError("SM_STARTPLAY port is not an int: %r" % gg_port_s)
    if not (0 < gg_port < 65536):
        raise ProbeError("SM_STARTPLAY port out of range: %r" % gg_port_s)
    if gg_ip in ("", "0.0.0.0"):
        gg_ip = sg_ip
        run.chain["host_substituted_gamegate"] = gg_ip
    run.chain["gamegate"] = {"from": "SM_STARTPLAY", "addr": "%s:%d" % (gg_ip, gg_port)}
    return conn, char_name, (gg_ip, gg_port)


def do_enter_world(run, args, gamegate_addr, char_name, session, phase="gamegate"):
    """GameGate 登录 + 等 SM_LOGON；返回 gamegate Conn。

    `phase` 只做段标注（`relogin` 传 `"gamegate2"`）；**连接标签仍是 `gamegate`**——
    `Run.on_frame` 的自动握手与首包采集按标签门控，第二段必须走同一条路径。
    """
    conn = Conn(_run_conn_label(run, "gamegate"), run.recorder, on_frame=run.on_frame)
    run.conns.append(conn)
    conn.phase = phase
    if args.game_gate:
        gg_ip, gg_port = parse_hostport(args.game_gate, "--game-gate")
        run.chain["gamegate"] = {"from": "argv", "addr": "%s:%d" % (gg_ip, gg_port)}
    else:
        gg_ip, gg_port = gamegate_addr
    try:
        conn.connect(gg_ip, gg_port, args.timeout_ms / 1000.0)
    except OSError as ex:
        raise StepFailure("gamegate %s:%d unreachable: %r" % (gg_ip, gg_port, ex))
    run.gamegate = conn
    body = gamegate_login_body(args.account, char_name, session, args.client_version)
    raw = conn.send_legacy(body)
    run.chain.setdefault("sends", []).append({
        "t_ms": now_ms() - run.t0_ms, "conn": conn.label, "legacy": True,
        "ident": None, "recog": None, "body_len": len(body), "body_hex": body.hex(),
        "frame_hex": raw.hex(), "frame_sha256": sha256_hex(raw),
        "note": "GameGate legacy ** login (no 12B header)",
    })
    after = conn.recorder.seq
    got = conn.wait_for([SM_LOGON, SM_OUTOFCONNECTION], args.timeout_ms, after)
    if got is None:
        raise StepFailure("enter-world: no SM_LOGON(%d) within %dms" % (SM_LOGON, args.timeout_ms))
    seq, fr = got
    if fr.ident == SM_OUTOFCONNECTION:
        raise StepFailure("enter-world: server returned SM_OUTOFCONNECTION(528)")
    run.chain["world_entered"] = {
        "seq": seq, "actor_id": fr.recog, "x": fr.param, "y": fr.tag,
        "series": fr.series, "body_hex": fr.body.hex(),
    }
    run.state["self_actor"] = fr.recog
    run.dwell = dwell_after_enter(conn,
                                  getattr(args, "dwell_ms", DEFAULT_DWELL_MS),
                                  getattr(args, "between_ms", 0))
    # 首包（W-LF-1）：dwell 之后再落 chain（`SM_NEWMAP/SM_MAPDESCRIPTION` 多在延迟段到达）。
    fp = dict(run.state.get("first_pack") or {})
    if fp:
        fp["map_name"] = None
        fp["map_name_note"] = ("客户端线上不含逻辑地图名：`map_file`=SM_NEWMAP(51) 的 MapFileName、"
                               "`map_desc`=SM_MAPDESCRIPTION 的 MapDesc；逻辑 MapName/出生点以 DB "
                               "`characters.MapName` 与 `!setup.txt` StartPoint 为准（W-LF-1）")
        run.chain["first_pack"] = fp
    return conn


def dwell_after_enter(conn, dwell_ms, legacy_pump_ms=0):
    """进世界后的延迟段 dwell，返回落 run.json 的记录。

    ``dwell_ms > 0``：至少 ``dwell_ms`` 的收帧窗口（纯墙钟下限，不看 ident）；
    ``dwell_ms == 0``：旧行为 —— 只 ``pump(legacy_pump_ms)``（= ``--between-ms``）。
    为什么需要：Rust 首个 SearchViewRange 在 enter_map+1000ms
    （crates/world-bevy/src/entity.rs 的 PLAYER_SEARCH_TIME），进世界后立刻小退会把
    整段延迟帧（10/41/654/657/100…）丢掉，对拍时被误判成对侧独有。
    """
    requested = max(0, int(dwell_ms or 0))
    legacy = 0 if requested > 0 else max(0, int(legacy_pump_ms or 0))
    before = _sorted_protocol_idents(conn.frames)
    t_start = now_ms()
    if requested > 0:
        conn.pump(requested)
    elif legacy > 0:
        conn.pump(legacy)
    after = _sorted_protocol_idents(conn.frames)
    return {
        "requested_ms": requested,
        "legacy_pump_ms": legacy,
        "actual_ms": now_ms() - t_start,
        "idents_before": before,
        "idents_after": after,
        "new_idents": sorted(set(after) - set(before)),
        "frames_total": len(conn.frames),
    }


def do_finish(run, args, conn):
    mode = args.finish
    if mode == "softclose":
        try:
            _chain_send(run, conn, 0, CM_SOFTCLOSE, b"", "CM_SOFTCLOSE (小退，正常断开)")
        except OSError as ex:
            raise StepFailure("finish: softclose send failed: %r" % ex)
    if mode != "none" and args.drain_ms > 0:
        try:
            conn.pump(args.drain_ms)
        except ProbeError:
            raise
        except StepFailure:
            pass


def _multi_row_matches(row, plan):
    if row.get("ident") not in set(plan["idents"]):
        return False
    pred = {k: plan[k] for k in ("recog", "param", "tag", "series", "body_text_contains")
            if k in plan}
    return _row_matches(row, pred)


def multi_recipients(rows, plan, start_seq):
    """按 seq > start_seq 与谓词返回匹配帧的会话集合（slice-1 session_of 口径）。"""
    got = set()
    for row in rows:
        if row.get("seq", 0) <= start_seq:
            continue
        if not _multi_row_matches(row, plan):
            continue
        got.add(session_of(row.get("conn", "")))
    return sorted(got)


class MultiSessionRun:
    """N 条并发登录会话的协调器（--sessions N）：共享 Recorder，按会话独立 Run。"""

    def __init__(self, args, recorder, session_specs):
        self.args = args
        self.recorder = recorder
        self.t0_ms = recorder.t0_ms
        self.start_wall = iso_wall(self.t0_ms)
        self.session_specs = list(session_specs)
        self.runs = {}
        self.gamegates = {}
        self.session_meta = []
        self.sessions = None
        self.multi_assertions = []
        self.steps = []
        self.auto = []
        self.unclassified = []
        self.conns = []
        self.chain = {"sessions": {}}
        self.dwell = {}
        self.exit_code = 0
        self.exit_reason = "completed"

    def active_conns(self):
        for name, conn in list(self.gamegates.items()):
            if conn is not None and getattr(conn, "sock", None) is not None \
                    and not getattr(conn, "closed", False):
                yield name, conn


def _aggregate_multi(mr):
    for name, srun in mr.runs.items():
        mr.auto.extend(dict(a, session=name) for a in srun.auto)
        mr.unclassified.extend(srun.unclassified)
        mr.dwell[name] = srun.dwell
        mr.chain["sessions"][name] = srun.chain
    mr.chain["multi_session"] = {"schema": "multi-session-probe/1",
                                 "assertions": list(mr.multi_assertions)}
    mr.sessions = list(mr.session_meta)
    # 保留登录中途失败时并入的局部 conns；再补有 srun 的 conns，按对象去重。
    merged = list(mr.conns)
    for srun in mr.runs.values():
        for c in srun.conns:
            if not any(c is x for x in merged):
                merged.append(c)
    mr.conns = merged


def _multi_execute_expect(mr, plan):
    idx = plan["index"]
    start_seq = mr.recorder.seq
    timeout = plan["timeout_ms"] if plan.get("timeout_ms") is not None else mr.args.timeout_ms
    expected = list(plan["sessions"])
    t0 = now_ms()
    deadline = time.time() + timeout / 1000.0
    while True:
        for _name, conn in list(mr.active_conns()):
            try:
                conn.pump(25)
            except StepFailure:
                raise
            except OSError as ex:
                raise StepFailure("steps[%s].expect_recipients: pump failed: %r" % (idx, ex))
        got = multi_recipients(mr.recorder.rows, plan, start_seq)
        if set(expected) <= set(got):
            break
        if time.time() >= deadline:
            break
    settle_ms = plan.get("settle_ms", 200)
    if settle_ms > 0:
        end = time.time() + settle_ms / 1000.0
        while True:
            remain = int((end - time.time()) * 1000)
            if remain <= 0:
                break
            for _name, conn in list(mr.active_conns()):
                try:
                    conn.pump(max(1, min(25, remain)))
                except StepFailure:
                    raise
                except OSError as ex:
                    raise StepFailure("steps[%s].expect_recipients: pump failed: %r" % (idx, ex))
    got = multi_recipients(mr.recorder.rows, plan, start_seq)
    rec = {"index": idx, "kind": "expect_recipients", "idents": list(plan["idents"]),
           "expected": expected, "actual": got, "timeout_ms": timeout,
           "settle_ms": settle_ms, "waited_ms": now_ms() - t0,
           "matched": set(expected) == set(got), "note": plan.get("note", "")}
    mr.steps.append(rec)
    mr.multi_assertions.append(rec)
    try:
        assert_recipients(expected, got)
    except AssertionError as ex:
        raise StepFailure("steps[%s].expect_recipients: %s" % (idx, ex))


def _run_multi_sessions(mr, data, plans, params):
    specs = {s["name"]: s for s in mr.session_specs}
    order = list(data.get("sessions") or [])
    for name in order:
        spec = specs[name]
        sargs = argparse.Namespace(**vars(mr.args))
        for key in ("account", "password", "char_name", "server_name"):
            setattr(sargs, key, spec.get(key, "") or "")
        srun = Run(sargs, recorder=mr.recorder, session_id=name)
        try:
            login_conn, sg_addr, srv_session = do_login_gate(srun, sargs)
            sg_conn, char_name, gg_addr = do_select_char(srun, sargs, sg_addr, srv_session, None)
            gg = do_enter_world(srun, sargs, gg_addr, char_name, srv_session)
            for c in (login_conn, sg_conn):
                c.close()
                srun.chain.setdefault("closed", []).append(c.label)
            srun.gamegate = gg
        except Exception:
            # 登录中途失败：局部 conns 不在 mr.runs 里，仍交给 _finish_evidence 关闭。
            mr.conns.extend(srun.conns)
            raise
        mr.runs[name] = srun
        mr.gamegates[name] = gg
        mr.conns.extend(srun.conns)
        mr.session_meta.append({
            "name": name, "account": sargs.account, "char_name": char_name,
            "actor_id": srun.state.get("self_actor"),
            "server_session": srv_session,
            "gamegate_conn": gg.label,
        })
    for i, plan in enumerate(plans):
        if i > 0:
            delay = plan["delay_ms"] if plan["delay_ms"] is not None else mr.args.between_ms
            if delay:
                time.sleep(delay / 1000.0)
        if plan["kind"] == "expect_recipients":
            _multi_execute_expect(mr, plan)
            continue
        sname = plan.get("session")
        if not sname or sname not in mr.runs:
            raise ScenarioError(
                "steps[%s].%s: unknown/missing session %r (multi-session mode requires a "
                "declared session)" % (plan["index"], plan["kind"], sname))
        srun = mr.runs[sname]
        before = len(srun.steps)
        if plan["kind"] == "relogin":
            gg = srun.relogin(mr.gamegates[sname], plan)
            mr.gamegates[sname] = gg
            srun.gamegate = gg
        else:
            srun.execute_step(mr.gamegates[sname], plan)
        for rec in srun.steps[before:]:
            rec2 = dict(rec)
            rec2.setdefault("session", sname)
            mr.steps.append(rec2)
    for name in order:
        srun = mr.runs.get(name)
        if srun is not None:
            do_finish(srun, srun.args, mr.gamegates[name])


def _write_multi_session_outputs(run, args):
    """每会话独立 out 文件：`<out>/sessions/<name>/{frames.ndjson,c2s.ndjson,session.json}`。"""
    root = args.out
    sess_root = os.path.join(root, "sessions")
    names = [m["name"] for m in (run.sessions or [])]
    for m in run.sessions or []:
        d = os.path.join(sess_root, m["name"])
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, "session.json"), "w", encoding="utf-8") as fh:
            json.dump(m, fh, ensure_ascii=False, indent=1)

    def split(src_rel, dst_name):
        src = os.path.join(root, src_rel)
        buckets = {n: [] for n in names}
        try:
            with open(src, "r", encoding="utf-8") as fh:
                for line in fh:
                    line = line.rstrip("\n")
                    if not line.strip():
                        continue
                    try:
                        row = json.loads(line)
                    except ValueError:
                        continue
                    if row.get("direction") == "meta":
                        continue
                    s = session_of(row.get("conn", ""))
                    if s in buckets:
                        buckets[s].append(line)
        except OSError:
            return
        for n in names:
            d = os.path.join(sess_root, n)
            os.makedirs(d, exist_ok=True)
            with open(os.path.join(d, dst_name), "w", encoding="utf-8", newline="\n") as fh:
                for line in buckets[n]:
                    fh.write(line + "\n")

    split("frames.ndjson", "frames.ndjson")
    split("c2s.ndjson", "c2s.ndjson")


def _finish_evidence(run, args, scenario, params, error):
    """收尾顺序（卡 `openmir2-probe-close-evidence-teeth`）：**run.json 先落盘**，再关 recorder。

    理由：`run.json` 才是主证据；`Recorder.close()` 写 meta 账目失败时**不得阻断证据**，
    但也**不许静默**——一律回显到 stderr。连接关闭同理（失败只报告）。
    """
    payload = build_run_json(run, args, scenario, params, error)
    os.makedirs(args.out, exist_ok=True)
    path = os.path.join(args.out, "run.json")
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(payload, fh, ensure_ascii=False, indent=1)
    try:
        run.recorder.close()
    except Exception as ex:  # noqa: BLE001
        print("mir2_probe: 证据收尾失败（run.json 已落盘）：%r" % (ex,), file=sys.stderr)
    for c in getattr(run, "conns", []):
        try:
            c.close()
        except Exception as ex:  # noqa: BLE001
            print("mir2_probe: 连接关闭失败（证据已落盘）：%r" % (ex,), file=sys.stderr)
    if getattr(run, "sessions", None) is not None:
        try:
            _write_multi_session_outputs(run, args)
        except Exception as ex:  # noqa: BLE001
            print("mir2_probe: 多会话独立 out 写入失败：%r" % (ex,), file=sys.stderr)
    # 卡 openmir2-probe-frames-total-callsite：控制台与 run.json **同一口径**
    # （都 = s2c + c2s 数据行，**不含 meta 账目行**）
    print("mir2_probe: exit=%d reason=%s frames=%d out=%s"
          % (run.exit_code, run.exit_reason, _frames_total(run.recorder), args.out))
    if error:
        print("  error: %s" % error, file=sys.stderr)
    return path


def _frames_total(recorder):
    """`frames_total` = **s2c + c2s 数据行**；**不含 `direction="meta"` 账目行**（review 86f7ef66 N1）。

    base 曾用 `recorder.seq`（行号，含 1 条 meta）⇒ 报告比实际帧数多 1。
    """
    return getattr(recorder, "s2c_written", 0) + getattr(recorder, "c2s_written", 0)


def build_run_json(run, args, scenario, params, error):
    frames_total = _frames_total(run.recorder)
    by_conn = dict(run.recorder.counts)
    hist = dict(run.recorder.ident_hist)
    out = {
        "tool": TOOL,
        "schema_version": SCHEMA_VERSION,
        "argv": masked_argv(getattr(args, "_argv", sys.argv)),
        "env": {
            "platform": sys.platform,
            "python": sys.version.split()[0],
            "cwd": os.getcwd(),
        },
        "start_wall": run.start_wall,
        "end_wall": iso_wall(),
        "wall_ms": now_ms() - run.t0_ms,
        "scenario": {
            "file": os.path.abspath(scenario["path"]) if scenario else None,
            "name": scenario["data"]["name"] if scenario else None,
            "params": params or {},
        },
        "chain": run.chain,
        "dwell": run.dwell,
        "steps": run.steps,
        "auto": run.auto,
        "frames_total": frames_total,
        "frames_by_conn": by_conn,
        "ident_hist": hist,
        "unclassified": run.unclassified,
        "exit": {"code": run.exit_code, "reason": run.exit_reason,
                 "error": error},
    }
    if getattr(run, "sessions", None) is not None:
        out["sessions"] = run.sessions
        out["multi_session"] = {
            "schema": "multi-session-probe/1",
            "session_count": len(run.sessions),
            "assertions": list(getattr(run, "multi_assertions", [])),
        }
    return out


def _mask_session_json(raw):
    try:
        obj = json.loads(raw)
    except (TypeError, ValueError):
        return "***"
    if isinstance(obj, dict) and "password" in obj:
        obj["password"] = "***"
        return json.dumps(obj, ensure_ascii=False, separators=(",", ":"))
    return raw


def masked_argv(argv):
    out = []
    i = 0
    while i < len(argv):
        a = argv[i]
        if a == "--password":
            out.append(a)
            out.append("***")
            i += 2
            continue
        if a == "--session-json":
            out.append(a)
            nxt = argv[i + 1] if i + 1 < len(argv) else ""
            out.append(_mask_session_json(nxt))
            i += 2
            continue
        if a.startswith("--session-json="):
            out.append("--session-json=" + _mask_session_json(a[len("--session-json="):]))
            i += 1
            continue
        if a.startswith("--password="):
            out.append("--password=***")
            i += 1
            continue
        out.append(a)
        i += 1
    return out


# ==========================================================================
# CLI
# ==========================================================================
def parse_vars(items):
    out = {}
    for item in items or []:
        if "=" not in item:
            raise ScenarioError("--var must be NAME=VALUE, got %r" % item)
        k, _, v = item.partition("=")
        if not k:
            raise ScenarioError("--var has empty name: %r" % item)
        try:
            out[k] = int(v, 10)
        except ValueError:
            out[k] = v
    return out


def build_argparser():
    ap = argparse.ArgumentParser(
        prog="mir2_probe.py",
        description="Mir2 无头协议对拍驱动器（模拟客户端）")
    ap.add_argument("--login-gate", help="LoginGate HOST:PORT（如 127.0.0.1:7000）")
    ap.add_argument("--account")
    ap.add_argument("--password")
    ap.add_argument("--server-name", help="CM_SELECTSERVER 的服务器名（GBK 文本）")
    ap.add_argument("--char-name", help="选角；缺省取角色列表第一条")
    ap.add_argument("--scenario", help="场景 JSON 文件")
    ap.add_argument("--out", help="证据输出目录（frames.ndjson / run.json）")
    ap.add_argument("--timeout-ms", type=int, default=8000,
                    help="每次等待的默认超时（默认 8000）")
    ap.add_argument("--between-ms", type=int, default=200,
                    help="场景步骤之间的默认间隔（默认 200）")
    ap.add_argument("--drain-ms", type=int, default=300,
                    help="收尾（CM_SOFTCLOSE 之后）的额外收帧窗口（默认 300）")
    ap.add_argument("--dwell-ms", type=int, default=DEFAULT_DWELL_MS,
                    help="进世界后的延迟段收帧窗口下限（毫秒，默认 %d，必须 >= 0）；"
                         "0 = 旧行为（只 pump --between-ms，会丢延迟段帧）；"
                         "负值 fail-closed（退出 2）"
                         % DEFAULT_DWELL_MS)
    ap.add_argument("--merchant-table",
                    help="MerChant.txt 路径（auto:merchant 用；缺省按 "
                         "MIR2_PROBE_MERCHANT_TABLE / MIR2_CONFORMANCE_ROOT / "
                         "E:/tmp/conformance 推导；显式给了但不存在 ⇒ 退出 2）")
    ap.add_argument("--game-gate", help="覆盖 SM_STARTPLAY 给的 GameGate 地址 HOST:PORT")
    ap.add_argument("--client-version", type=int, default=CLIENT_VERSION_NUMBER,
                    help="GameGate 登录串里的客户端版本号（默认 Grobal2.ClientVersionNumber）")
    ap.add_argument("--var", action="append", default=[],
                    help="覆盖场景 params：NAME=VALUE（可重复）")
    ap.add_argument("--no-auto-handshake", action="store_true",
                    help="不按 BotSrv 自动回 1018/81（调试用；对拍不要开）")
    ap.add_argument("--finish", choices=("softclose", "close", "none"), default="softclose",
                    help="收尾方式（默认 softclose = CM_SOFTCLOSE 后断开）")
    ap.add_argument("--check-scenario", action="store_true",
                    help="只加载+展开场景做校验（不连网）：rc=0 通过 / rc=2 场景错误。"
                         "顶层 `blocked`（schema {\"reason\": <非空 str>, "
                         "\"missing_fixture\": <str，可选>}）是**合法的形状**：合法 blocked 场景"
                         "仍 rc=0（只是不可跑，card_window 见到会 rc=2）；`blocked` 结构非法"
                         "（缺 reason / 类型错 / 未知键）⇒ rc=2 并点名 scenario.blocked.*")
    ap.add_argument("--sessions", type=int, default=None,
                    help="多会话模式：并发登录 N(2..8) 条会话；需配合 N 个 --session-json，"
                         "且场景顶层 sessions 声明同序会话名")
    ap.add_argument("--session-json", action="append", default=[], metavar="JSON",
                    help="多会话配置 JSON：{\"name\":...,\"account\":...,\"password\":...,"
                         "\"char_name\":...,\"server_name\":...}（可重复；缺省回落 --account 等）")
    ap.add_argument("--selftest", action="store_true", help="离线自测（不连网）")
    return ap


def parse_session_specs(args):
    """解析 `--sessions N` + N 个 `--session-json`（fail-closed）；无 --sessions 返回 None。"""
    if getattr(args, "sessions", None) is None:
        if getattr(args, "session_json", None):
            raise ProbeError("--session-json requires --sessions N")
        return None
    n = args.sessions
    if not isinstance(n, int) or isinstance(n, bool) or not (2 <= n <= 8):
        raise ProbeError("--sessions must be an integer in 2..8, got %r" % (n,))
    raws = list(getattr(args, "session_json", None) or [])
    if len(raws) != n:
        raise ProbeError("--sessions %d requires exactly %d --session-json entries (got %d)"
                         % (n, n, len(raws)))
    allowed = {"name", "account", "password", "char_name", "server_name"}
    fallback = {"account": getattr(args, "account", None),
                "password": getattr(args, "password", None),
                "char_name": getattr(args, "char_name", None),
                "server_name": getattr(args, "server_name", None)}
    specs, seen = [], set()
    for i, raw in enumerate(raws):
        try:
            obj = json.loads(raw)
        except (TypeError, ValueError) as ex:
            raise ProbeError("--session-json[%d] is not valid JSON: %s" % (i, ex))
        if not isinstance(obj, dict):
            raise ProbeError("--session-json[%d] must be a JSON object" % i)
        bad = set(obj) - allowed
        if bad:
            raise ProbeError("--session-json[%d] has unknown key(s): %s"
                             % (i, sorted(bad)))
        name = obj.get("name")
        if not isinstance(name, str) or not SESSION_NAME_RE.match(name):
            raise ProbeError("--session-json[%d].name must match [A-Za-z0-9_]+" % i)
        if name in seen:
            raise ProbeError("duplicate session name %r" % name)
        seen.add(name)
        spec = {"name": name}
        for key in ("account", "password", "char_name", "server_name"):
            val = obj.get(key)
            if val is None:
                val = fallback.get(key)
            if val is None:
                val = ""
            if not isinstance(val, str):
                raise ProbeError("--session-json[%d].%s must be a string" % (i, key))
            spec[key] = val
        if not spec["account"]:
            raise ProbeError("--session-json[%d]: empty account and no --account fallback" % i)
        specs.append(spec)
    return specs


def _check_required(args):
    missing = []
    for name in ("login_gate", "account", "password", "server_name", "scenario", "out"):
        if not getattr(args, name):
            missing.append("--" + name.replace("_", "-"))
    if missing:
        raise ProbeError("missing required argument(s): %s" % ", ".join(missing))
    if getattr(args, "dwell_ms", 0) < 0:
        raise ProbeError("--dwell-ms must be >= 0 (0 = 旧行为), got %d" % args.dwell_ms)
    parse_session_specs(args)


def main(argv=None):
    raw_argv = list(sys.argv) if argv is None else ["mir2_probe.py"] + list(argv)
    args = build_argparser().parse_args(argv)
    args._argv = raw_argv
    if args.selftest:
        return run_selftest()
    if args.check_scenario:
        if not args.scenario:
            print("mir2_probe: --check-scenario needs --scenario", file=sys.stderr)
            return 2
        try:
            data = load_scenario(args.scenario)
            plans, params = expand_scenario(data, parse_vars(args.var))
            check_scenario(data, plans, params)
            specs = parse_session_specs(args)
            if specs is not None:
                declared = data.get("sessions") or []
                if len(declared) != args.sessions:
                    raise ScenarioError("--sessions %d != scenario.sessions length %d"
                                        % (args.sessions, len(declared)))
                if [s["name"] for s in specs] != list(declared):
                    raise ScenarioError(
                        "--session-json names %r must match scenario.sessions %r in order"
                        % ([s["name"] for s in specs], list(declared)))
        except (ScenarioError, ProbeError) as ex:
            print("scenario-error: %s" % ex, file=sys.stderr)
            return 2
        print("scenario OK: %s (%d steps, params=%s)"
              % (data["name"], len(plans), ",".join("%s=%s" % (k, v) for k, v in sorted(params.items())) or "-"))
        return 0

    # 参数校验先于 Run/Recorder 创建：缺参数时还没有 --out 可落 run.json，
    # 按 README「退出码」退 2（fail-closed）；绝不能走到 run=None 的 AttributeError
    #（那是未捕获异常，退出码会变成 1）。PRB-2。
    try:
        _check_required(args)
    except ProbeError as ex:
        print("mir2_probe: %s" % ex, file=sys.stderr)
        return 2
    if args.sessions is not None:
        try:
            specs = parse_session_specs(args)
        except ProbeError as ex:
            print("mir2_probe: %s" % ex, file=sys.stderr)
            return 2
        try:
            shared_rec = Recorder(args.out, now_ms())
        except OSError as ex:
            print("mir2_probe: cannot create evidence dir %r: %r" % (args.out, ex),
                  file=sys.stderr)
            return 2
        mr = MultiSessionRun(args, shared_rec, specs)
        scenario = None
        params = {}
        error = None
        try:
            data = load_scenario(args.scenario)
            plans, params = expand_scenario(data, parse_vars(args.var))
            scenario = {"path": args.scenario, "data": data}
            declared = data.get("sessions")
            if not declared:
                raise ScenarioError("--sessions N requires scenario.sessions list")
            if [s["name"] for s in specs] != list(declared):
                raise ScenarioError(
                    "--session-json names %r must match scenario.sessions %r in order"
                    % ([s["name"] for s in specs], list(declared)))
            _run_multi_sessions(mr, data, plans, params)
            mr.exit_code, mr.exit_reason = 0, "completed"
        except ScenarioError as ex:
            error = str(ex)
            mr.exit_code, mr.exit_reason = 2, "scenario-error"
        except FrameError as ex:
            error = str(ex)
            mr.exit_code, mr.exit_reason = 2, "frame-parse"
            mr.unclassified.append({"kind": "frame", "detail": str(ex)})
        except ProbeError as ex:
            error = str(ex)
            mr.exit_code, mr.exit_reason = 2, "protocol/unclassified"
            mr.unclassified.append({"kind": "probe", "detail": str(ex)})
        except StepFailure as ex:
            error = str(ex)
            mr.exit_code, mr.exit_reason = 1, "step-failed"
        except OSError as ex:
            error = repr(ex)
            mr.exit_code, mr.exit_reason = 1, "network"
        except Exception as ex:  # noqa: BLE001
            error = "%s: %s" % (type(ex).__name__, ex)
            mr.exit_code, mr.exit_reason = 2, "internal"
        finally:
            _aggregate_multi(mr)
            _finish_evidence(mr, args, scenario, params, error)
        return mr.exit_code

    try:
        run = Run(args)
    except OSError as ex:
        print("mir2_probe: cannot create evidence dir %r: %r" % (args.out, ex),
              file=sys.stderr)
        return 2

    scenario = None
    params = {}
    error = None
    try:
        data = load_scenario(args.scenario)
        plans, params = expand_scenario(data, parse_vars(args.var))
        scenario = {"path": args.scenario, "data": data}
        if data.get("sessions") is not None:
            raise ScenarioError(
                "scenario declares sessions %r; run with --sessions N and matching "
                "--session-json entries (fail-closed)" % (data.get("sessions"),))
        if any(p["kind"] == "expect_recipients" for p in _iter_plan_leaves(plans)):
            raise ScenarioError(
                "scenario contains expect_recipients but declares no top-level `sessions` "
                "(multi-session mode only, fail-closed)")
        # walk 步的起点回退源（自身 SM_LOGON/SM_NEWMAP 缺失时）——placement 只是声明，不预置位。
        run.state["placement"] = data.get("placement")

        login_conn, selgate_addr, session = do_login_gate(run, args)
        sg_conn, char_name, gg_addr = do_select_char(run, args, selgate_addr, session, plans)
        gg = do_enter_world(run, args, gg_addr, char_name, session)

        # BotSrv 在切场景后（延时 1000ms）关掉 Login/SelGate 连接；这里在进世界后关，
        # 顺序一致（GameGate 登录先完成），且不引入额外时序噪声。
        for c in (login_conn, sg_conn):
            c.close()
            run.chain.setdefault("closed", []).append(c.label)

        for i, plan in enumerate(plans):
            if plan["kind"] == "newchr":
                continue  # 已在选角相位执行
            if i > 0:
                delay = plan["delay_ms"] if plan["delay_ms"] is not None else args.between_ms
                if delay:
                    time.sleep(delay / 1000.0)
            if plan["kind"] == "relogin":
                # 换连接：`relogin` 之后所有步骤都跑在第二条 GameGate 上。
                gg = run.relogin(gg, plan)
            else:
                run.execute_step(gg, plan)
        do_finish(run, args, gg)
        run.exit_code, run.exit_reason = 0, "completed"
    except ScenarioError as ex:
        error = str(ex)
        run.exit_code, run.exit_reason = 2, "scenario-error"
    except FrameError as ex:
        error = str(ex)
        run.exit_code, run.exit_reason = 2, "frame-parse"
        run.unclassified.append({"kind": "frame", "detail": str(ex)})
    except ProbeError as ex:
        error = str(ex)
        run.exit_code, run.exit_reason = 2, "protocol/unclassified"
        run.unclassified.append({"kind": "probe", "detail": str(ex)})
    except StepFailure as ex:
        error = str(ex)
        run.exit_code, run.exit_reason = 1, "step-failed"
    except OSError as ex:
        error = repr(ex)
        run.exit_code, run.exit_reason = 1, "network"
    except Exception as ex:  # noqa: BLE001
        error = "%s: %s" % (type(ex).__name__, ex)
        run.exit_code, run.exit_reason = 2, "internal"
    finally:
        _finish_evidence(run, args, scenario, params, error)
    return run.exit_code



# ==========================================================================
# 离线自测
# ==========================================================================
FIXTURE_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fixtures", "r9")
SCENARIO_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "scenarios")


def _replay_bytes(data, chunks):
    """按给定 chunk 大小循环喂入，返回 (frames, heartbeats)；任何垃圾都算失败。"""
    sp = FrameSplitter()
    frames = []
    heartbeats = 0
    i = 0
    k = 0
    while i < len(data):
        n = chunks[k % len(chunks)]
        k += 1
        for ev in sp.feed(data[i:i + n]):
            if ev.kind == "heartbeat":
                heartbeats += 1
            elif ev.kind == "garbage":
                raise ProbeError("selftest: garbage bytes in fixture: %s" % ev.data[:16].hex())
            else:
                frames.append(ev.frame)
        i += n
    sp.eof()
    return frames, heartbeats


def _synthetic_stream():
    frames = [
        (2000, SM_SENDNOTICE, 0, 0, 0, b"notice"),
        (6930, 51, 5, 9, 0, b"B013"),
        (6930, SM_LOGON, 5, 9, 0, bytes(16)),
        (6930, 41, 0, 2, 0, b""),
        (0, SM_ABILITY, 25345, 0, 0, bytes(58)),
        (6930, 100, 65499, 0, 1, "欢迎".encode("gbk")),
    ]
    for i in range(9):
        frames.append((119, 10, 8, 10, i, b"2\x00\x0c\x00\x00\x00\x00\x00"))
    return b"".join(build_s2c_frame(*f) for f in frames), len(frames)


def _selftest_replay_fixture(name, expected_count, required, count_643=0, expected_plain=0):
    path = os.path.join(FIXTURE_DIR, name)
    if os.path.exists(path):
        with open(path, "rb") as fh:
            data = fh.read()
        source = path
    else:
        data, expected_count = _synthetic_stream()
        source = "<synthetic>"
    frames, heartbeats = _replay_bytes(data, [1, 2, 3, 5, 7, 11, 13, 17, 64])
    assert len(frames) == expected_count, "%s: %d frames != %d" % (source, len(frames), expected_count)
    idents = [f.ident for f in frames]
    for want in required:
        assert want in idents, "%s: required ident %d missing" % (source, want)
    if count_643:
        assert idents.count(SM_MERCHANTSAY) == count_643, \
            "%s: SM_MERCHANTSAY count %d != %d" % (source, idents.count(SM_MERCHANTSAY), count_643)

    # 明文动作帧必须**被分类**而不是解析失败（PRB-1/PRB-3）：fixture 里的 +GD ack 是
    # Rust 13 位 epoch-ms 形状；C# 的 <=10 位形状由 mir2frame selftest 的
    # plain-csharp-shapes-red 牙单独钉住，这里钉住「条数」不许漂。
    if expected_plain:
        plains = [f for f in frames if f.frame_class == "server_ack_time"]
        assert len(plains) == expected_plain, (
            "%s: server_ack_time count %d != %d" % (source, len(plains), expected_plain))
        assert all(f.plain and f.ident is None for f in plains), (
            "%s: server_ack_time frame is not plain" % source)
        assert all(f.body.startswith(b"+GD/") for f in plains), (
            "%s: server_ack_time body does not start with +GD/" % source)

    import tempfile
    import shutil
    tmp = tempfile.mkdtemp(prefix="mir2probe-selftest-")
    try:
        rec = Recorder(tmp, now_ms())
        for f in frames:
            rec.write_frame("gamegate", "gamegate", f)
        rec.close()
        rows = []
        with open(rec.path, "r", encoding="utf-8") as fh:
            for line in fh:
                rows.append(json.loads(line))
        assert len(rows) == len(frames)
        last_seq = 0
        last_t = -1
        for row, fr in zip(rows, frames):
            for key in Recorder.FIELDS:
                assert key in row, "%s: ndjson row missing %s" % (source, key)
            assert row["seq"] > last_seq, "%s: seq not increasing" % source
            assert row["t_ms"] >= last_t, "%s: t_ms went backwards" % source
            last_seq, last_t = row["seq"], row["t_ms"]
            body = bytes.fromhex(row["body_hex"])
            assert len(body) == row["body_len"], "%s: body_len mismatch" % source
            assert sha256_hex(body) == row["body_sha256"], "%s: body_sha256 mismatch" % source
            assert row["ident"] == fr.ident and row["recog"] == fr.recog
            assert row["param"] == fr.param and row["tag"] == fr.tag
            assert row["series"] == fr.series
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    return (len(frames), heartbeats, source)


def _selftest_tamper():
    """改坏必红：fixture 里把一个载荷字节改成 0x00，切帧必须报错。"""
    path = os.path.join(FIXTURE_DIR, "conn-0001.s2c.bin")
    if os.path.exists(path):
        with open(path, "rb") as fh:
            data = bytearray(fh.read())
    else:
        data = bytearray(_synthetic_stream()[0])
    # 改 12B 头的第一段（'#' 后第 4 个字节）；body 允许原样分隔符，只有头是必编区。
    assert data[0:1] == b"#" and len(data) > 20, "selftest: fixture does not start with a frame"
    data[5] = 0x00
    sp = FrameSplitter()
    try:
        sp.feed(bytes(data))
    except FrameError:
        return
    raise AssertionError("tampered fixture was accepted (selftest tooth is broken)")


def _selftest_scenarios():
    paths = {n: os.path.join(SCENARIO_DIR, n)
             for n in ("login_only.json", "gm_time.json", "dice_chain.json")}
    for p in paths.values():
        assert os.path.exists(p), "missing scenario %s" % p
    lo = load_scenario(paths["login_only.json"])
    lo_plans, _ = expand_scenario(lo)
    assert len(lo_plans) == 1 and lo_plans[0]["kind"] == "wait_idents", lo_plans
    # 牙：等待集合必须含延迟段帧 654/657/100（退回「固定帧数就小退」这条会红）。
    assert set(lo_plans[0]["idents"]) == {
        SM_LOGON, SM_ABILITY, SM_SENDNOTICE,
        SM_CHANGELIGHT, SM_CHARSTATUSCHANGED, SM_SYSMESSAGE}, lo_plans[0]

    gm = load_scenario(paths["gm_time.json"])
    gm_plans, _ = expand_scenario(gm)
    assert gm_plans[0]["kind"] == "send" and gm_plans[0]["ident"] == CM_SAY, gm_plans[0]
    assert gm_plans[0]["body"] == "@时间".encode("gbk"), gm_plans[0]["body"]
    assert gm_plans[1]["kind"] == "wait_for", gm_plans[1]
    assert gm_plans[1]["idents"] == [SM_SYSMESSAGE], gm_plans[1]

    dice = load_scenario(paths["dice_chain.json"])
    dice_plans, dice_params = expand_scenario(dice)
    kinds = [p["kind"] for p in dice_plans]
    assert kinds == ["click_npc", "wait_for", "dlg_select", "wait_for",
                     "dlg_select", "wait_for", "dlg_select", "wait_for"], kinds
    assert dice_plans[0]["recog"] == dice_params["npc_actor"], dice_plans[0]
    # 末步是分支相关：持筹码包回 643、无包 #ELSEACT MESSAGEBOX 回 767（R-3）
    for p in dice_plans[1:-1:2]:
        assert p["idents"] == [SM_MERCHANTSAY], (p["index"], p["idents"])
    assert dice_plans[-1]["idents"] == [SM_MERCHANTSAY, SM_MENU_OK], dice_plans[-1]
    for p in dice_plans[2::2]:
        assert p["_needs_merchant_recog"] is True, (p["index"], p.get("_needs_merchant_recog"))
    bodies = [p["body"] for p in dice_plans[2::2]]
    assert bodies == [x.encode("gbk") for x in ("@kaiz", "@ya5", "@ya52")], bodies

    # fail-closed 负向：未知键 / text+raw_hex 同给 / 坏 hex / 解析不了的助记
    for bad_step in (
        {"send": {"ident": 3030, "text": "x"}, "bogus": 1},
        {"send": {"ident": 3030, "text": "x", "raw_hex": "00"}},
        {"send": {"ident": 3030, "raw_hex": "zz"}},
        {"click_npc": "no_such_param"},
        {"wait_frames": {"count": 1, "extra": 2}},
        {"wait_idents": {"idents": []}},
        {"wait_idents": {"idents": [SM_CHANGELIGHT], "bogus": 1}},
        {"wait_idents": {"idents": [70000]}},
    ):
        try:
            plan_step(bad_step, 0, {})
        except ScenarioError:
            continue
        raise AssertionError("bad step accepted: %r" % (bad_step,))

    # PRB-4：send 的 recog/param/tag/series 也走 resolve_param，且 plan 期就校验范围，
    # 错误必须落在 scenario-error(2)，不能拖到发送时变成 frame-parse。
    sp = plan_step({"send": {"ident": 1010, "recog": "npc_actor",
                             "param": "one", "tag": 5, "series": "one"}},
                   0, {"npc_actor": 119, "one": 1})
    assert (sp["recog"], sp["param"], sp["tag"], sp["series"]) == (119, 1, 5, 1), sp
    for bad in ({"send": {"ident": 1010, "param": 70000}},
                {"send": {"ident": 1010, "tag": -1}},
                {"send": {"ident": 1010, "recog": "no_such_param"}},
                {"send": {"ident": 1010, "recog": 0x80000000}}):
        try:
            plan_step(bad, 0, {})
        except ScenarioError:
            continue
        raise AssertionError("bad send accepted: %r" % (bad,))
    return len(paths)


def _selftest_scenario_discovery():
    """`scenario.discovery` 形状校验的牙（collector 后续，卡 …p6a-modules）。"""
    import tempfile
    tmp = tempfile.mkdtemp(prefix="mir2probe-discdecl-")
    path = os.path.join(tmp, "scen.json")
    good = {"name": "selftest_discovery", "steps": [{"wait_for": 100}],
            "discovery": {"scenario": "tools/probe/scenarios/npc_click_merchant.json",
                          "note": "x"}}

    def _load(body):
        with open(path, "w", encoding="utf-8") as f:
            json.dump(body, f)
        return load_scenario(path)

    try:
        d = _load(good)
        assert d["discovery"]["scenario"].endswith("npc_click_merchant.json"), d
        # 真实场景：npc_click.json 必须真带 declaration（删掉声明这条就红）
        real = load_scenario(os.path.join(SCENARIO_DIR, "npc_click.json"))
        assert isinstance(real.get("discovery"), dict) and str(
            real["discovery"].get("scenario") or "").endswith("npc_click_merchant.json"), \
            real.get("discovery")
        bad_cases = [
            ({"discovery": {"scenario": "x", "bogus": 1}}, "unknown"),
            ({"discovery": "x"}, "object"),
            ({"discovery": {"scenario": ""}}, "non-empty"),
            ({"discovery": {"scenario": "x", "note": 1}}, "note"),
        ]
        for body, needle in bad_cases:
            err = None
            try:
                _load(dict(good, **body))
            except ScenarioError as ex:
                err = str(ex)
            assert err is not None, "accepted bad discovery decl: %r" % (body,)
            assert needle in err, (needle, err)
        return "discovery 声明 1 正 + 4 负（未知键/非对象/空串/note 类型）+ 真实场景"
    finally:
        try:
            os.unlink(path)
        except OSError:
            pass


def _selftest_helpers():
    # 自测失败诊断牙（卡 openmir2-r3-selftest-mir2probe-flake-20261224）：裸 assert 空消息与常规异常都必须含检查名/类型/位置
    _bare_line = None
    try:
        assert 1 == 2
    except AssertionError as _ex:
        _bare_line = _format_selftest_failure("probe-bare-assert", _ex)
    assert _bare_line is not None and "probe-bare-assert: AssertionError:" in _bare_line, _bare_line
    assert "<empty message>" in _bare_line and "mir2_probe.py:" in _bare_line, _bare_line
    try:
        raise ValueError("boom-detail")
    except ValueError as _ex2:
        _v_line = _format_selftest_failure("probe-val-err", _ex2, unexpected=True)
    assert "probe-val-err: unexpected ValueError: boom-detail (" in _v_line and "mir2_probe.py:" in _v_line, _v_line
    body = gamegate_login_body("acct", "hero", "777")
    assert body == b"**acct/hero/777/1200409180/1200409180", body
    text = "*甲/0/1/22/0/乙/1/2/3/1/"
    chars = parse_char_list(text)
    assert [c["name"] for c in chars] == ["甲", "乙"], chars
    assert chars[0]["selected"] and not chars[1]["selected"]
    assert first_char_name(text) == "甲"
    assert parse_hostport("127.0.0.1:7000", "x") == ("127.0.0.1", 7000)
    for bad in ("127.0.0.1", ":7000", "h:0", "h:70000", "h:abc"):
        try:
            parse_hostport(bad, "x")
        except ProbeError:
            continue
        raise AssertionError("parse_hostport accepted %r" % bad)
    assert masked_argv(["p", "--password", "s3cret"]) == ["p", "--password", "***"]
    assert masked_argv(["p", "--password=s3cret"]) == ["p", "--password=***"]


def _selftest_scenario_required():
    """`required` 元数据 + `send.text` 走 params 的口径（F1/F2 的回归）。"""
    import tempfile
    base = {
        "name": "selftest_required",
        "description": "required 元数据 + send.text params",
        "required": ["make_index", "item_name"],
        "steps": [
            {"send": {"ident": CM_TAKEONITEM, "recog": "make_index", "param": 1, "text_from": "item_name"}},
            {"wait_for": [SM_TAKEON_OK, SM_TAKEON_FAIL]},
        ],
    }
    fd, path = tempfile.mkstemp(suffix=".json")
    os.close(fd)
    try:
        with open(path, "w", encoding="utf-8") as fh:
            json.dump(base, fh, ensure_ascii=False)
        data = load_scenario(path)
        # 1) 缺 required ⇒ 加载期即报错（与 CLI rc=2 同一条路径），并点名缺的是哪个变量
        try:
            expand_scenario(data, {})
        except ScenarioError as ex:
            assert "--var make_index" in str(ex), str(ex)
            assert "item_name" in str(ex), str(ex)
        else:
            raise AssertionError("expand_scenario accepted missing required vars")
        # 2) 给全 ⇒ 展开成功，text_from 解析成参数值（GBK+EDCode）
        plans, _ = expand_scenario(data, {"make_index": 42, "item_name": "屠龙"})
        assert plans[0]["recog"] == 42, plans[0]
        assert plans[0]["body"] == "屠龙".encode("gbk"), plans[0]["body"]
        assert plans[1]["idents"] == [SM_TAKEON_OK, SM_TAKEON_FAIL], plans[1]
        # 3) text 不是 params 名时保持字面量
        lit = dict(base, required=[], steps=[{"send": {"ident": CM_SAY, "text": "@时间"}}])
        with open(path, "w", encoding="utf-8") as fh:
            json.dump(lit, fh, ensure_ascii=False)
        plans, _ = expand_scenario(load_scenario(path), {"@时间": "不该命中"})
        assert plans[0]["body"] == "@时间".encode("gbk"), plans[0]["body"]
        # 3b) 只有 send、没有任何 wait 的场景必须被 --check-scenario 拒绝（N-5）
        sendonly = {"name": "sendonly", "steps": [{"send": {"ident": CM_SAY, "text": "x"}}]}
        with open(path, "w", encoding="utf-8") as fh:
            json.dump(sendonly, fh, ensure_ascii=False)
        data2 = load_scenario(path)
        plans2, _ = expand_scenario(data2)
        assert [pl["kind"] for pl in plans2] == ["send"], plans2
        # 4) required 形状非法 / 未知顶层键仍 fail-closed
        for bad in (dict(base, required="make_index"), dict(base, required=[1]),
                    dict(base, bogus=1)):
            with open(path, "w", encoding="utf-8") as fh:
                json.dump(bad, fh, ensure_ascii=False)
            try:
                load_scenario(path)
            except ScenarioError:
                pass
            else:
                raise AssertionError("load_scenario accepted bad scenario: %r" % sorted(bad))
        return "required/text-params 4 项"
    finally:
        try:
            os.unlink(path)
        except OSError:
            pass


def _selftest_scenario_requires():
    """`scenario.requires` 形状校验（卡 `openmir2-scenario-fixture-precondition`）：

    * `["magic"]` 放行（夹具段由 `card_window.py` 按生效 profile 核，本驱动器不读）；
    * 未知值（含大小写/未来值）⇒ ScenarioError 并点名，不许静默不生效；
    * 非数组 / 空数组 / 非字符串元素 / 重复 ⇒ ScenarioError。
    """
    import tempfile
    good = {
        "name": "selftest_requires",
        "requires": ["magic"],
        "steps": [{"send": {"ident": CM_SAY, "text": "@时间"}},
                  {"wait_for": SM_SYSMESSAGE}],
    }
    fd, path = tempfile.mkstemp(suffix=".json")
    os.close(fd)
    try:
        def _load(doc):
            with open(path, "w", encoding="utf-8") as fh:
                json.dump(doc, fh, ensure_ascii=False)
            return load_scenario(path)

        assert _load(good).get("requires") == ["magic"]
        bad_cases = [
            ({"requires": "magic"}, "non-empty array"),
            ({"requires": []}, "non-empty array"),
            ({"requires": [1]}, "non-empty array"),
            ({"requires": ["magic", "magic"]}, "duplicates"),
            ({"requires": ["inventory"]}, "unknown fixture"),
            ({"requires": ["magic", "Magic"]}, "unknown fixture"),
        ]
        for patch, needle in bad_cases:
            err = None
            try:
                _load(dict(good, **patch))
            except ScenarioError as ex:
                err = str(ex)
            assert err is not None, "load_scenario accepted bad requires: %r" % (patch,)
            assert needle in err, (needle, err)
        return "requires 形状 6 项"
    finally:
        try:
            os.unlink(path)
        except OSError:
            pass


def _selftest_scenario_inventory():
    """`scenario.inventory` 形状校验（卡 `openmir2-inventory-fixture-reachability`）：
    合法声明放行；坏声明（缺键/未知键/槽位越界/重复槽位/重复 MakeIndex/非数组）⇒ ScenarioError。
    """
    import tempfile
    good = {
        "name": "selftest_inventory",
        "inventory": [{"index": 207, "make_index": 5001, "position": 40, "std_mode": 5},
                      {"index": 3, "make_index": 5002, "position": 41, "dura": 1}],
        "steps": [{"send": {"ident": CM_SAY, "text": "@时间"}},
                  {"wait_for": SM_SYSMESSAGE}],
    }
    fd, path = tempfile.mkstemp(suffix=".json")
    os.close(fd)
    try:
        def _load(doc):
            with open(path, "w", encoding="utf-8") as fh:
                json.dump(doc, fh, ensure_ascii=False)
            return load_scenario(path)

        assert len(_load(good)["inventory"]) == 2
        bad_cases = [
            ({"inventory": []}, "non-empty array"),
            ({"inventory": {"index": 1}}, "non-empty array"),
            ({"inventory": [{"index": 1, "position": 1}]}, "missing required"),
            ({"inventory": [{"index": 1, "make_index": 1, "position": 1, "zzz": 2}]},
             "unknown key"),
            ({"inventory": [{"index": 1, "make_index": 1, "position": 46}]}, "out of range"),
            ({"inventory": [{"index": 1, "make_index": 1, "position": 1},
                            {"index": 2, "make_index": 2, "position": 1}]}, "duplicated"),
            ({"inventory": [{"index": 1, "make_index": 0, "position": 1}]}, "make_index"),
            ({"inventory": [{"index": 1, "make_index": 5, "position": 1},
                            {"index": 2, "make_index": 5, "position": 2}]}, "duplicated"),
            ({"inventory": [{"index": 1, "make_index": 1, "position": 1,
                             "note": 123}]}, "note"),
        ]
        for body, needle in bad_cases:
            err = None
            try:
                _load(dict(good, **body))
            except ScenarioError as ex:
                err = str(ex)
            assert err is not None, "load_scenario accepted bad inventory: %r" % (body,)
            assert needle in err, (needle, err)
        return "inventory 形状 9 项（含 note 类型）"
    finally:
        try:
            os.unlink(path)
        except OSError:
            pass


# ---------------------------------------------------------------------------
# 资产声明（assets）的**形状**校验。通道真身（读声明 -> UPDATE 测试库 -> 指纹/读回
# 断言）在 `tools/conformance/card_window.py`（卡 `openmir2-window-gold-declaration-
# channel`）；本驱动器不写库，只做**同口径形状校验**（卡 `openmir2-probe-assets-key-
# delta`，Gold 通道卡 review f7a4acc9bf 登记的 follow-up），使带 assets 声明的场景
# 能被 `--check-scenario` / 真跑加载（否则顶层 unknown key 直接 rc=2，通道端到端不可用）。
# **同口径 = 同形输入同判**：白名单/值域/note 的规则两处必须同步改，下面三个常量与
# card_window.py 的 ASSETS_COLUMNS/ASSETS_MAX/ASSETS_NOTE_KEY 逐一对应。
# ---------------------------------------------------------------------------
#: 资产声明白名单列（事实源 = `tools/conformance/card_window.py` 的 `ASSETS_COLUMNS`；
#: 2026-10-25 起含 `GamePoint`）。运行时显式同步，`--selftest` 的可执行同源校验见
#: `_card_window_assets_columns()`（漂移即红）。
ASSETS_COLUMNS = ("Gold", "GamePoint")
#: 声明值上限：characters.Gold/GamePoint 都是 int(11) 有符号（= card_window.py ASSETS_MAX）。
ASSETS_MAX = 0x7FFFFFFF
#: 声明里的备注键（不参与 UPDATE，只进证据；= card_window.py ASSETS_NOTE_KEY）。
ASSETS_NOTE_KEY = "note"


def _check_assets(assets):
    """`scenario.assets` 的**形状**校验：合法 ⇒ 放行（rc=0），非法 ⇒ ScenarioError（rc=2）。

    与 `tools/conformance/card_window.py` 的 `scenario_assets()` **同口径**（fail-closed，
    与 `placement`/`blocked`/`requires`/`inventory` 一致）：

    * `assets` 缺省（无此键 / null）⇒ 放行；给了就必须是**非空对象**（列→目标值）；
    * 键只允许白名单列（`Gold` / `GamePoint`，与 card_window 单一来源同源）+ `note`，
      未知列点名拒绝（拼错/未声明列不许静默）；
    * `note` 给了就必须是字符串；
    * 值必须是 JSON 整数（bool/浮点/字符串/null 一律拒）、0..0x7FFFFFFF
      （characters.Gold 是 int(11) 有符号；负数/超 int32 一律拒）；
    * 只有 `note`、没声明任何白名单列 ⇒ 拒（无意义声明）。
    """
    if assets is None:
        return
    if not isinstance(assets, dict) or not assets:
        raise ScenarioError("scenario.assets must be a non-empty object (column -> value), "
                            "got %r" % (assets,))
    bad = set(assets) - set(ASSETS_COLUMNS) - {ASSETS_NOTE_KEY}
    if bad:
        raise ScenarioError("scenario.assets has non-whitelisted column(s) %s "
                            "(fail-closed; whitelist=%s + note key %r; same rule as "
                            "tools/conformance/card_window.py scenario_assets)"
                            % (sorted(bad), list(ASSETS_COLUMNS), ASSETS_NOTE_KEY))
    note = assets.get(ASSETS_NOTE_KEY)
    if note is not None and not isinstance(note, str):
        raise ScenarioError("scenario.assets.note must be a string, got %r" % (note,))
    declared = 0
    for col in ASSETS_COLUMNS:
        if col not in assets:
            continue
        v = assets[col]
        if not isinstance(v, int) or isinstance(v, bool):
            raise ScenarioError("scenario.assets.%s must be a JSON int (got %r: %s; "
                                "string/float/bool/null are all rejected)"
                                % (col, v, type(v).__name__))
        if v < 0 or v > ASSETS_MAX:
            raise ScenarioError("scenario.assets.%s=%r out of range [0,%d] "
                                "(characters.%s is int(11) signed; negative / >int32 "
                                "are all rejected)" % (col, v, ASSETS_MAX, col))
        declared += 1
    if not declared:
        raise ScenarioError("scenario.assets has only %r and no declared column(s) %s "
                            "(meaningless declaration, rejected)"
                            % (ASSETS_NOTE_KEY, list(ASSETS_COLUMNS)))
    print("note: scenario.assets 声明了 %s，但**本驱动器不写库**"
          "（由 tools/conformance/card_window.py 在 restore 后、起栈前应用）"
          % sorted(k for k in assets if k != ASSETS_NOTE_KEY), file=sys.stderr)


def _card_window_assets_columns():
    """懒加载 `tools/conformance/card_window.py` 的资产白名单常量（**只在 selftest** 调用）。

    探针运行时不 import 它（脚本文件、无包结构）；此函数把「单一来源」变成**可执行**的
    一致性校验：三常量任一漂移，`--selftest` 的 `scenario-assets` 即红。
    """
    import importlib.util
    from pathlib import Path

    path = Path(__file__).resolve().parent.parent / "conformance" / "card_window.py"
    spec = importlib.util.spec_from_file_location("_card_window_assets_sync", str(path))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return (tuple(mod.ASSETS_COLUMNS), mod.ASSETS_MAX, mod.ASSETS_NOTE_KEY)


def _selftest_scenario_assets():
    """`scenario.assets` 形状校验（卡 `openmir2-probe-assets-key-delta` + 白名单对齐卡
    `openmir2-probe-assets-whitelist`）：

    * **同源校验**：本文件的 `ASSETS_COLUMNS/ASSETS_MAX/ASSETS_NOTE_KEY` 必须与
      `tools/conformance/card_window.py` 逐项相同（漂移即红）；
    * 正例：`{"Gold": 10000}`、`{"GamePoint": 9}`（GAMEPOINT 窗口前置）与两者同声明放行；
      边界 0 与 0x7FFFFFFF 放行；缺省放行；
    * 负例：非白名单列（含 `Foo`）/ 空对象 / note-only ⇒ 拒并点名（fail-closed）；
    * 值口径：bool/浮点/字符串/null/负数/超 int32 一律拒（与 card_window.scenario_assets
      同口径——同形输入同判）。
    """
    import tempfile
    good = {
        "name": "selftest_assets",
        "assets": {"Gold": 10000, "note": "upgrade_retrieve 前置 Gold>=10000"},
        "steps": [{"send": {"ident": CM_SAY, "text": "@时间"}},
                  {"wait_for": SM_SYSMESSAGE}],
    }
    fd, path = tempfile.mkstemp(suffix=".json")
    os.close(fd)
    try:
        def _load(doc):
            with open(path, "w", encoding="utf-8") as fh:
                json.dump(doc, fh, ensure_ascii=False)
            return load_scenario(path)

        # 同源校验（单一来源 = card_window.py）。
        cw_cols, cw_max, cw_note = _card_window_assets_columns()
        assert tuple(ASSETS_COLUMNS) == cw_cols, (
            "ASSETS_COLUMNS drift: probe=%r card_window=%r" % (ASSETS_COLUMNS, cw_cols))
        assert ASSETS_MAX == cw_max, "ASSETS_MAX drift: %r vs %r" % (ASSETS_MAX, cw_max)
        assert ASSETS_NOTE_KEY == cw_note, "ASSETS_NOTE_KEY drift"
        assert "GamePoint" in cw_cols, "card_window 白名单必须含 GamePoint（P0 卡）"

        assert _load(good)["assets"]["Gold"] == 10000
        assert _load(dict(good, assets={"Gold": 0}))["assets"]["Gold"] == 0
        assert _load(dict(good, assets={"Gold": 0x7FFFFFFF}))["assets"]["Gold"] == 0x7FFFFFFF
        # 正例②：GamePoint（`真爱-G002 @9hua` 的 `CHECKGAMEPOINT > 8` 前置）。
        assert _load(dict(good, assets={"GamePoint": 9}))["assets"]["GamePoint"] == 9
        assert _load(dict(good, assets={"Gold": 1, "GamePoint": 9}))["assets"] == {
            "Gold": 1, "GamePoint": 9}
        assert _load(dict(good, assets={"GamePoint": 0}))["assets"]["GamePoint"] == 0
        assert "assets" not in _load({k: v for k, v in good.items() if k != "assets"})
        bad_cases = [
            # 负例①（本卡判据）：未知列 `Foo` 必须 fail-closed 点名。
            ({"assets": {"Foo": 1}}, "non-whitelisted"),
            ({"assets": {"GamePoint": "9"}}, "must be a JSON int"),
            ({"assets": {"GamePoint": -1}}, "out of range"),
            ({"assets": {"GamePoint": True}}, "must be a JSON int"),
            ({"assets": {}}, "non-empty object"),
            ({"assets": []}, "non-empty object"),
            ({"assets": {"Credit": 100}}, "non-whitelisted"),
            ({"assets": {"Gold": 1, "Level": 2}}, "non-whitelisted"),
            ({"assets": {"note": "only note"}}, "no declared column"),
            ({"assets": {"Gold": "10000"}}, "must be a JSON int"),
            ({"assets": {"Gold": 1.5}}, "must be a JSON int"),
            ({"assets": {"Gold": True}}, "must be a JSON int"),
            ({"assets": {"Gold": None}}, "must be a JSON int"),
            ({"assets": {"Gold": -1}}, "out of range"),
            ({"assets": {"Gold": 0x80000000}}, "out of range"),
            ({"assets": {"Gold": 1, "note": 123}}, "note"),
        ]
        for patch, needle in bad_cases:
            err = None
            try:
                _load(dict(good, **patch))
            except ScenarioError as ex:
                err = str(ex)
            assert err is not None, "load_scenario accepted bad assets: %r" % (patch,)
            assert needle in err, (needle, err)
        return ("assets 形状 %d 项（7 正 + %d 负；含 GamePoint 正例、Foo 未知列、"
                "bool/浮点/字符串/null/负数/超 int32 拒绝；三常量与 card_window 同源）"
                % (7, len(bad_cases)))
    finally:
        try:
            os.unlink(path)
        except OSError:
            pass


def _write_tmp_rs(text):
    """selftest 用：写一个临时 .rs 文件（假 messages.rs / attackwire.rs），返回路径。"""
    import tempfile
    fd, path = tempfile.mkstemp(suffix=".rs")
    os.close(fd)
    with open(path, "w", encoding="utf-8") as fh:
        fh.write(text)
    return path


def _selftest_scenario_validation():
    """`--check-scenario` 的语义牙：R1/R2/R3/R4，外加「纯观察场景不误伤」。

    卡面要求的三条坏样例：① 删 send 步 ② wait_for 写成表外的 4095 ③ 引用未声明变量；
    另加 ④ wait_for 排在 send 之前、⑤ 全 sleep 场景，以及 login_only/dice_chain 仍绿的断言。
    """
    messages = load_message_constants()
    base = {
        "name": "selftest_validation",
        "required": ["target_x", "target_y", "hit_dir"],
        "steps": [
            {"send": {"ident": 3014, "recog": "target_x",
                      "param": "target_y", "tag": "hit_dir"}},
            {"wait_for": 14},
        ],
    }
    ok_vars = {"target_x": 30, "target_y": 32, "hit_dir": 4}

    def clone(obj):
        return json.loads(json.dumps(obj))

    def expect_red(mut, needle):
        d = clone(base)
        mut(d)
        try:
            plans, _ = expand_scenario(d, dict(ok_vars))
        except ScenarioError as ex:
            msg = str(ex)
        else:
            try:
                check_scenario(d, plans, None, messages)
            except ScenarioError as ex:
                msg = str(ex)
            else:
                raise AssertionError("bad scenario accepted (tooth broken): %r" % (needle,))
        assert needle in msg, (needle, msg)
        return msg

    # 好样例（与 combat_hit 同形）必须绿
    check_scenario(clone(base), expand_scenario(clone(base), dict(ok_vars))[0],
                   ok_vars, messages)

    # ① 删掉 send 步 ⇒ wait_for 之前没有发帧步骤（R2 点名）
    expect_red(lambda d: d.__setitem__("steps", [s for s in d["steps"] if "send" not in s]),
               "no send step precedes")
    # ② wait_for 写成协议表里不存在的 ident ⇒ R3 点名 4095
    expect_red(lambda d: d["steps"][1].__setitem__("wait_for", 4095),
               "ident 4095 is not a CM_*/SM_* constant")
    # ③ 引用未声明变量（拼错）⇒ 加载期就红
    expect_red(lambda d: d["steps"][0]["send"].__setitem__("recog", "no_such_var"),
               "no_such_var")
    # ③b 只在 --var 里出现、场景从未声明 ⇒ R4 仍然红（--var 是覆值通道，不是声明通道）
    expect_red(lambda d: d.__setitem__("required", ["target_y", "hit_dir"]),
               "undeclared variable 'target_x'")
    # ④ wait_for 排在 send 之前 ⇒ R2
    expect_red(lambda d: d.__setitem__("steps", [d["steps"][1], d["steps"][0]]),
               "no send step precedes")
    # ②b send.ident 也必须在协议表里（R3 的 send 分支；M2：单独禁用该分支必须红）
    expect_red(lambda d: d["steps"][0]["send"].__setitem__("ident", 4095),
               "send.ident 4095 is not a CM_*/SM_* constant")
    # ②c **R3-direction**：方向写反必须红（SM 号当 send / CM 号当 wait）。
    #     这两条也是「禁用方向校验」这个变异的牙：只留旧并集口径时，它们会被接受 ⇒ 本 check 红。
    expect_red(lambda d: d["steps"][0]["send"].__setitem__("ident", 4),
               "send ident 4 is SM_41, expected CM_*")
    expect_red(lambda d: d["steps"][1].__setitem__("wait_for", 80),
               "wait_for ident 80 is CM_QUERYUSERNAME, expected SM_*")
    # ②d 并集歧义（同号在 CM 与 SM 都有名字）两个方向都放行：100 = CM_QUERYCHR = SM_SYSMESSAGE。
    #     没有这一条的话，下次有人「顺手」把歧义号判死会把合法场景误伤。
    amb_wait = clone(base)
    amb_wait["steps"][1]["wait_for"] = 100
    check_scenario(amb_wait, expand_scenario(clone(amb_wait), dict(ok_vars))[0],
                   ok_vars, messages)
    amb_send = clone(base)
    amb_send["steps"][0]["send"]["ident"] = 100
    check_scenario(amb_send, expand_scenario(clone(amb_send), dict(ok_vars))[0],
                   ok_vars, messages)
    # ②e say / click_npc / dlg_select 这三种 C2S 动作同样走方向校验（正向：合法常量必须绿）
    say_case = {"name": "selftest_say", "steps": [{"say": "@时间"}, {"wait_for": 100}]}
    check_scenario(say_case, expand_scenario(clone(say_case))[0], None, messages)
    # ⑤ 全是 sleep ⇒ R1（既不发帧也不观察）
    expect_red(lambda d: d.__setitem__("steps", [{"sleep": 1}, {"sleep": 2}]),
               "has no send step")

    # M4：常量表先剥 `//` 注释再匹配 —— 注释掉的常量不得进表（否则 wait_for 假绿）
    import tempfile
    fake_rs = _write_tmp_rs("// removed: pub const SM_FAKE: u16 = 4095;\n"
                            "pub const SM_REAL: u16 = 50;   // 行尾注释内的 pub const SM_X: u16 = 51;\n"
                            "pub const CM_OTHER: u16 = 3014;\n")
    try:
        tbl = load_message_constants(fake_rs)
        assert 4095 not in tbl["SM"] and 4095 not in tbl["CM"], tbl   # 整行注释
        assert 51 not in tbl["SM"], tbl                                # 行尾注释
        assert tbl["SM"] == {50: "SM_REAL"} and tbl["CM"] == {3014: "CM_OTHER"}, tbl
    finally:
        os.unlink(fake_rs)

    # R5：placement 与 params.self_pos 必须自洽（牙：placement.y 改 1 ⇒ 红）
    placed = {
        "name": "selftest_placement",
        "params": {"self_pos": 15204608},                 # MakeLong(X=256, Y=232)
        "placement": {"map": "4", "x": 256, "y": 232},
        "steps": [{"send": {"ident": 3010, "recog": "self_pos"}}, {"wait_for": 10}],
    }
    check_scenario(clone(placed), expand_scenario(clone(placed))[0], None, messages)
    bad_pl = clone(placed)
    bad_pl["placement"]["y"] = 233
    try:
        check_scenario(bad_pl, expand_scenario(clone(bad_pl))[0], None, messages)
    except ScenarioError as ex:
        msg = str(ex)
        assert "disagrees with self_pos" in msg and "x=256 y=232" in msg, msg
    else:
        raise AssertionError("placement/self_pos mismatch accepted (R5 tooth broken)")
    # --var 覆成不一致的值也必须红（生效参数口径）
    try:
        check_scenario(clone(placed), expand_scenario(clone(placed), {"self_pos": 15204609})[0],
                       {"self_pos": 15204609}, messages)
    except ScenarioError as ex:
        assert "disagrees with self_pos" in str(ex), str(ex)
    else:
        raise AssertionError("--var self_pos mismatch accepted (R5 tooth broken)")

    # M1：self_x / self_y 也必须与 placement 自洽
    placed_xy = {
        "name": "selftest_placement_xy",
        "params": {"self_x": 256, "self_y": 232},
        "placement": {"map": "4", "x": 256, "y": 232},
        "steps": [{"send": {"ident": 3011, "recog": "self_x", "param": "self_y"}},
                  {"wait_for": 11}],
    }
    check_scenario(clone(placed_xy), expand_scenario(clone(placed_xy))[0], None, messages)
    for var, bad in (("self_x", 257), ("self_y", 233)):
        d = clone(placed_xy)
        d["params"][var] = bad
        try:
            check_scenario(d, expand_scenario(clone(d))[0], None, messages)
        except ScenarioError as ex:
            assert ("disagrees with %s" % var) in str(ex), str(ex)
        else:
            raise AssertionError("%s mismatch accepted (R5 tooth broken)" % var)

    # M2：派生变量写成**间接 params 名**（链式）不得假红；链到错值仍要红
    indirect = {
        "name": "selftest_indirect",
        "params": {"self_pos": "start_pos", "start_pos": 15204608},
        "placement": {"map": "4", "x": 256, "y": 232},
        "steps": [{"send": {"ident": 3010, "recog": "self_pos"}}, {"wait_for": 10}],
    }
    check_scenario(clone(indirect), expand_scenario(clone(indirect))[0], None, messages)
    indirect_bad = clone(indirect)
    indirect_bad["params"]["start_pos"] = 15204609
    try:
        check_scenario(indirect_bad, expand_scenario(clone(indirect_bad))[0], None, messages)
    except ScenarioError as ex:
        assert "disagrees with self_pos" in str(ex), str(ex)
    else:
        raise AssertionError("indirect self_pos mismatch accepted")

    # R6（WARN 级）：攻击族 tag=(byte)Direction 越界 ⇒ stderr 警告，**不判死**。
    # 机理：oracle 先按**状态化** Dir 取目标（PlayObject.Attack.cs:26 / lib.rs:8836-8848），
    # nDir 之后才写入 ⇒ CM_TURN(tag=0)+CM_HIT(tag=99) 的第一击照样命中，不能 rc=2。
    import contextlib
    import io as _io
    hit_idents, dirs = load_direction_spec(messages=messages)
    assert len(hit_idents) == 9 and dirs == frozenset(range(8)), (hit_idents, dirs)
    assert 3014 in hit_idents, hit_idents          # CM_HIT

    def stderr_of(data):
        """展开 + 校验，返回 stderr 文本（不抛 = 通过；抛则冒泡）。"""
        plans, _ = expand_scenario(clone(data))
        buf = _io.StringIO()
        with contextlib.redirect_stderr(buf):
            check_scenario(clone(data), plans, None, messages)
        return buf.getvalue()

    turn_hit = {
        "name": "selftest_turn_hit",
        "steps": [{"send": {"ident": 3010, "recog": 1, "param": 1, "tag": 0}},
                  {"send": {"ident": 3014, "recog": 1, "param": 1, "tag": 99}},
                  {"wait_for": 31}],
    }
    warn = stderr_of(turn_hit)       # 不得抛：oracle 第一击仍命中
    assert "WARN" in warn and "tag 99" in warn, warn
    assert "不影响本次命中" in warn and "状态 Dir" in warn, warn
    assert "never hits" not in warn and "only time out" not in warn, warn
    ok_dir = clone(turn_hit)
    ok_dir["steps"][1]["send"]["tag"] = 7
    assert stderr_of(ok_dir) == "", "合法 Direction (tag=7) 不该有警告"
    # 非攻击族不受 R6 约束（不误伤）：CM_SAY 的 tag 没有方向语义
    say_scen = {"name": "selftest_say", "steps": [{"send": {"ident": 3030, "tag": 99}},
                                                  {"wait_for": 100}]}
    assert stderr_of(say_scen) == "", "非攻击族 ident 不该有方向警告"

    # M3：R6 取表 fail-closed 的五种 drift 都要在 selftest 里被钉住
    _NL = "\n"
    dir_consts = "".join("const DIR_X%d: u8 = %d;\n" % (i, i) for i in range(8))
    good_aw = ("pub const HIT_IDENTS: [u16; 1] = [\n    messages::CM_HIT,\n];\n" + dir_consts)
    drift_cases = [
        ("missing-file", None, "cannot read attack-family table"),
        ("no-hit-idents", "pub const NOPE: u16 = 1;\n" + dir_consts,
         "cannot find `pub const HIT_IDENTS"),
        ("unknown-name", "pub const HIT_IDENTS: [u16; 1] = [messages::CM_NOPE];\n" + dir_consts,
         "references CM_NOPE"),
        ("short-direction-set",
         "pub const HIT_IDENTS: [u16; 1] = [messages::CM_HIT];\n"
         + "".join("const DIR_X%d: u8 = %d;\n" % (i, i) for i in range(7)),
         "expected 0..7"),
        # 多出一个越界方向（0..7+99）：任何「放宽成包含」的变异都必须被这条钉住
        ("extra-direction",
         "pub const HIT_IDENTS: [u16; 1] = [messages::CM_HIT];" + _NL + dir_consts
         + "const DIR_XBOGUS: u8 = 99;" + _NL,
         "expected 0..7"),
    ]
    assert load_direction_spec(_write_tmp_rs(good_aw), messages)[0] == {3014}, "good fake"
    for label, text, needle in drift_cases:
        path = os.path.join(tempfile.mkdtemp(prefix="pd-dir-"), "no-such.rs") if text is None \
            else _write_tmp_rs(text)
        try:
            load_direction_spec(path, messages)
        except ScenarioError as ex:
            assert needle in str(ex), (label, needle, str(ex))
        else:
            raise AssertionError("direction-table drift %r accepted (fail-closed broken)" % label)

    # BLOCKED：顶层 `blocked` 是**合法的形状**（rc=0，只是不可跑）；结构非法才 rc=2。
    # 牙：① 合法 blocked 必须放行（含结构化 not_in_run3_reason；否则所有封存场景都会被判死）；
    #     ② 缺 reason / reason 非字符串 / 未知键 / 空串 / not_in_run3_reason 非空校验 必须点名
    import shutil
    bl_dir = tempfile.mkdtemp(prefix="pd-blocked-")

    def _load_doc(name, doc):
        path = os.path.join(bl_dir, name + ".json")
        with open(path, "w", encoding="utf-8") as fh:
            json.dump(doc, fh, ensure_ascii=False)
        return load_scenario(path)

    try:
        good_blocked = clone(base)
        good_blocked["blocked"] = {"reason": "夹具不存在：AC 30..59 无解",
                                   "missing_fixture": "combat_strike 夹具矩阵"}
        gb = _load_doc("good", good_blocked)
        check_scenario(gb, expand_scenario(gb, dict(ok_vars))[0], ok_vars, messages)
        only_reason = clone(base)
        only_reason["blocked"] = {"reason": "只写理由，不写 missing_fixture"}
        orr = _load_doc("only-reason", only_reason)   # missing_fixture 可选
        check_scenario(orr, expand_scenario(orr, dict(ok_vars))[0], ok_vars, messages)
        # 卡 openmir2-probe-blocked-schema-align：结构化 `not_in_run3_reason`（与
        # tools/window/blocked_sources_check.py:591 同径）必须放行（正例）。
        with_nr3 = clone(base)
        with_nr3["blocked"] = {
            "reason": "缺夹具",
            "not_in_run3_reason": {
                "reason": "结构性不可判，故不进 run3",
                "evidence": [{"kind": "path", "value": "tools/probe/mir2_probe.py"}],
            },
        }
        wr = _load_doc("with-not-in-run3-reason", with_nr3)
        check_scenario(wr, expand_scenario(wr, dict(ok_vars))[0], ok_vars, messages)

        for i, (label, blocked, needle) in enumerate((
            ("缺 reason", {"missing_fixture": "x"}, "scenario.blocked missing key(s): ['reason']"),
            ("reason 非字符串", {"reason": 123},
             "scenario.blocked.reason must be a non-empty string"),
            ("reason 空串", {"reason": "   "}, "scenario.blocked.reason must be a non-empty string"),
            ("blocked 非对象", "yes", "scenario.blocked must be an object"),
            ("未知键", {"reason": "x", "note": "y"}, "scenario.blocked has unknown key(s)"),
            ("missing_fixture 空串", {"reason": "x", "missing_fixture": ""},
             "scenario.blocked.missing_fixture must be a non-empty string"),
            ("not_in_run3_reason 空串", {"reason": "x", "not_in_run3_reason": ""},
             "scenario.blocked.not_in_run3_reason must be a non-empty"),
            ("not_in_run3_reason 空对象", {"reason": "x", "not_in_run3_reason": {}},
             "scenario.blocked.not_in_run3_reason must be a non-empty"),
            ("not_in_run3_reason 非字符串/对象", {"reason": "x", "not_in_run3_reason": 123},
             "scenario.blocked.not_in_run3_reason must be a non-empty"),
            ("空 blocked（无任何 reason 键）", {}, "scenario.blocked missing key(s): ['reason']"),
        )):
            d = clone(base)
            d["blocked"] = blocked
            try:
                _load_doc("bad%d" % i, d)
            except ScenarioError as ex:
                assert needle in str(ex), (label, needle, str(ex))
            else:
                raise AssertionError("bad blocked accepted (%s) — fail-closed broken" % label)
    finally:
        shutil.rmtree(bl_dir, ignore_errors=True)

    # 防误伤：login_only（纯累计观察）与 dice_chain（params 默认值）必须绿
    for name in ("login_only.json", "dice_chain.json"):
        d = load_scenario(os.path.join(SCENARIO_DIR, name))
        check_scenario(d, expand_scenario(d)[0], None, messages)
    return "R1-R5 硬牙（含 R3 方向：send=CM_*/wait=SM_*）+ R6 tag WARN + 取表 drift 五例 + blocked 形状（10 坏例 + 3 正例，含 not_in_run3_reason）+ 不误伤"


class _TimedSock:
    """selftest 用：按墙钟延迟吐出预录字节（不占端口、不连网）。

    chunks = [(delay_s, bytes)]，delay_s 相对本 sock 创建时刻；未到期抛 socket.timeout，
    让 Conn.pump 的超时轮询继续（与真 socket 的 50ms 轮询同形状）。
    """

    def __init__(self, chunks):
        self.t0 = time.monotonic()
        self.chunks = [(float(d), bytes(b)) for d, b in chunks]
        self.sent = []

    def recv(self, n):
        now = time.monotonic()
        if not self.chunks:
            time.sleep(0.001)
            raise socket.timeout()
        due, data = self.chunks[0]
        if now < self.t0 + due:
            time.sleep(min(self.t0 + due - now, 0.05))
            raise socket.timeout()
        self.chunks.pop(0)
        if len(data) > n:
            self.chunks.insert(0, (0.0, data[n:]))
            data = data[:n]
        return data

    def sendall(self, data):
        self.sent.append(bytes(data))

    def close(self):
        pass


def _delayed_frames():
    """进世界握手段（early=SM_LOGON）与延迟段（late=10/654/657/100）。"""
    early = build_s2c_frame(6930, SM_LOGON, 5, 9, 0, bytes(16))
    late = b"".join(build_s2c_frame(*f) for f in (
        (119, 10, 8, 10, 0, b"2\x00\x0c\x00\x00\x00\x00\x00"),
        (0, SM_CHANGELIGHT, 0, 0, 0, b""),
        (0, SM_CHARSTATUSCHANGED, 1, 0, 0, b""),
        (6930, SM_SYSMESSAGE, 0, 0, 0, encode_text("welcome")),
    ))
    return early, late


def _selftest_frames_total_payload():
    """卡 `openmir2-probe-frames-total-callsite`：**payload 级**牙。

    `build_run_json(...)["frames_total"]` 必须等于 `_frames_total(recorder)`（s2c + c2s，不含 meta）；
    **把调用点改回 `recorder.seq` ⇒ 本牙必红**。控制台的 `frames=` 与 run.json 同口径（也排除 meta）。
    """
    import shutil
    import tempfile
    import types as _types
    from contextlib import redirect_stdout
    import io as _io
    tmp = tempfile.mkdtemp(prefix="mir2probe-framestotal-")
    try:
        rec = Recorder(os.path.join(tmp, "r"), now_ms())
        conn = Conn("gamegate", rec)
        conn.phase = "gamegate"
        conn.sock = _FakeSock([build_s2c_frame(6930, SM_LOGON, 5, 9, 0, bytes(16))])
        conn.pump(20)                      # 1 条 s2c
        conn.send(CM_TURN, 1, 0, 0, 0, b"")  # 1 条 c2s
        rec.close()                        # + 1 条 meta
        assert rec.seq == 3, ("前置：行号应为 3（s2c+c2s+meta）", rec.seq)
        assert _frames_total(rec) == 2, ("前置：数据行应为 2", _frames_total(rec))

        run = _types.SimpleNamespace(
            recorder=rec, start_wall="2026-10-27T00:00:00+08:00", t0_ms=now_ms(),
            chain=None, dwell=None, steps=[], auto=None, unclassified=[],
            exit_code=0, exit_reason="ok", conns=[])
        args = _types.SimpleNamespace(out=os.path.join(tmp, "out"), _argv=["mir2_probe.py"])
        payload = build_run_json(run, args, None, {}, None)
        assert payload["frames_total"] == _frames_total(rec) == 2, (
            "payload.frames_total 必须等于 _frames_total(recorder)，实得 %r" % (payload["frames_total"],))
        assert payload["frames_total"] != rec.seq, "frames_total 不得等于 seq（seq 含 meta 行）"

        # 控制台同口径：`_finish_evidence` 打印的 frames= 必须与 payload 一致。
        # 注意用**另一个仍打开的** recorder（上面的 rec 已经 close 过；重复 close 会写失败并打 stderr，
        # 那是另一颗牙管的场景，别在这里制造噪声）。
        rec2 = Recorder(os.path.join(tmp, "r2"), now_ms())
        conn2 = Conn("gamegate", rec2)
        conn2.phase = "gamegate"
        conn2.sock = _FakeSock([build_s2c_frame(6930, SM_LOGON, 5, 9, 0, bytes(16))])
        conn2.pump(20)
        conn2.send(CM_TURN, 1, 0, 0, 0, b"")
        run2 = _types.SimpleNamespace(**dict(run.__dict__))
        run2.recorder = rec2
        buf = _io.StringIO()
        with redirect_stdout(buf):
            _finish_evidence(run2, args, None, {}, None)
        def _console_frames_line(text):
            """**行锚**取控制台那一行（卡 `openmir2-probe-console-line-parse`）。

            原来用「第一条含 `frames=` 的行」，一旦输出前后混进别的带 `frames=` 的诊断行
            （日志、告警、别的工具的行），牙就会去检查**错的那行**。锚必须是完整的行首前缀。
            """
            for line in text.splitlines():
                if line.startswith("mir2_probe: exit="):
                    return line
            return None

        target = _console_frames_line(buf.getvalue())
        assert target is not None and ("frames=2 " in target), (
            "控制台 frames 口径必须与 run.json 一致（行锚 = `mir2_probe: exit=`）", target)

        # **反例牙**：在目标行前后插入别的含 `frames=` 的诊断行 ⇒ 仍必须命中锚定的那行。
        noisy = ("warn: helper frames=99 (noise before)" + chr(10)
                 + buf.getvalue()
                 + "tail: other tool frames=0 (noise after)" + chr(10))
        noisy_target = _console_frames_line(noisy)
        assert noisy_target is not None and "frames=2 " in noisy_target, (
            "插入噪声行后仍必须命中 `mir2_probe: exit=` 那一行（不许退化成『第一条含 frames=』）",
            noisy_target)
        return ("payload.frames_total == _frames_total == 2（seq=3）；控制台行锚 `mir2_probe: exit=` "
                "在同口径检查下取到 frames=2，且前后插入噪声 frames=99/0 后仍命中目标行")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def _selftest_c2s_close_hygiene():
    """卡 `openmir2-probe-c2s-close-hygiene`：`Recorder.close()` 的三条不变量。

    ① **不吞异常**：账目行写入失败 ⇒ `close()` 必须**重新抛出**（调用方看得见），并至少写 stderr；
    ② **句柄仍关**：即使写入失败，`c2s.ndjson` 与 `frames.ndjson` 的句柄也必须关闭（泄漏比异常更糟）；
    ③ **正常路径零 stderr**：不失败时不得往 stderr 输出任何东西。
    """
    import shutil
    import tempfile
    from contextlib import redirect_stderr
    import io as _io
    tmp = tempfile.mkdtemp(prefix="mir2probe-close-")
    try:
        # ③ 正常路径
        rec = Recorder(os.path.join(tmp, "ok"), now_ms())
        buf = _io.StringIO()
        with redirect_stderr(buf):
            rec.close()
        assert buf.getvalue() == "", "正常 close 不得写 stderr：%r" % buf.getvalue()
        assert rec._fh.closed and rec._c2s_fh.closed, "两个句柄都必须关闭"

        # ①② 注入写入异常
        rec2 = Recorder(os.path.join(tmp, "bad"), now_ms())
        real = rec2._c2s_fh

        class _BadWriter(object):
            def write(self, _s):
                raise OSError("injected: disk full")

            def close(self):
                return real.close()

            @property
            def closed(self):
                return real.closed

        rec2._c2s_fh = _BadWriter()
        buf2 = _io.StringIO()
        raised = None
        with redirect_stderr(buf2):
            try:
                rec2.close()
            except Exception as ex:  # noqa: BLE001
                raised = ex
        assert isinstance(raised, OSError) and "disk full" in str(raised), (
            "close 必须重新抛出账目写入错误（不吞），实得 %r" % (raised,))
        assert rec2._fh.closed and rec2._c2s_fh.closed, "写入失败时句柄也必须关闭"
        assert "账目行写入失败" in buf2.getvalue(), "至少写 stderr：%r" % buf2.getvalue()

        # ①b `_BadCloser`（review info ①）：**finally 里关句柄失败**也必须报告——
        #    把 `finally` 里那个 `except` 体退化成 `pass` ⇒ 本断言必红。
        rec3 = Recorder(os.path.join(tmp, "badclose"), now_ms())
        real3 = rec3._c2s_fh

        class _BadCloser(object):
            def write(self, data):
                return real3.write(data)

            def close(self):
                raise OSError("injected: close failed")

            @property
            def closed(self):
                return real3.closed

        rec3._c2s_fh = _BadCloser()
        buf3 = _io.StringIO()
        raised3 = None
        with redirect_stderr(buf3):
            try:
                rec3.close()
            except Exception as ex:  # noqa: BLE001
                raised3 = ex
        assert isinstance(raised3, OSError) and "close failed" in str(raised3), (
            "句柄关闭失败必须重新抛出（不吞），实得 %r" % (raised3,))
        assert "关闭失败" in buf3.getvalue(), "句柄关闭失败必须写 stderr：%r" % buf3.getvalue()
        assert rec3._fh.closed, "另一侧句柄仍必须关闭"

        # ② 证据优先（review info ②）：`_finish_evidence` 必须先落 run.json，
        #    recorder.close() 失败**不阻断证据**且**不静默**。
        import types as _types
        out_dir = os.path.join(tmp, "evidence")
        # **真顺序牙**（review C1）：close 在**被调用那一刻**记录「run.json 是否已存在」。
        # 把 close 块挪到 build 之前 ⇒ 该记录变 False ⇒ 牙红（不再依赖「抛异常」这种间接证据）。
        _seen = {"evidence_at_close": None}

        def _close_probe():
            # **只记第一次调用**：若实现被改成「先 close 一次、之后又 close 一次」，
            # 只记最后一次会让顺序牙假绿（review C1 就是这种情形）。
            if _seen["evidence_at_close"] is None:
                _seen["evidence_at_close"] = os.path.isfile(os.path.join(out_dir, "run.json"))
            _seen["calls"] = _seen.get("calls", 0) + 1
            raise OSError("injected: meta failed")

        fake_run = _types.SimpleNamespace(
            recorder=_types.SimpleNamespace(seq=0, close=_close_probe),
            conns=[], exit_code=0, exit_reason="ok")
        fake_args = _types.SimpleNamespace(out=out_dir)
        _real_build = globals()["build_run_json"]
        globals()["build_run_json"] = lambda *a, **k: {"ok": True, "marker": "evidence-first"}
        buf4 = _io.StringIO()
        try:
            with redirect_stderr(buf4):
                evidence_path = _finish_evidence(fake_run, fake_args, None, {}, None)
        finally:
            globals()["build_run_json"] = _real_build
        assert os.path.isfile(evidence_path), "close 失败时 run.json 必须已经落盘（%r）" % evidence_path
        assert _seen.get("calls", 0) >= 1, "close 必须被调用过"
        assert _seen["evidence_at_close"] is True, (
            "**顺序牙**：recorder.close() 被调用时 run.json 必须已存在（先 close 后落盘 ⇒ 这里为 False）")
        assert "证据收尾失败" in buf4.getvalue(), "close 失败不得静默：%r" % buf4.getvalue()

        # N1：`frames_total` = s2c + c2s 数据行，**不含 meta 账目行**
        rec5 = Recorder(os.path.join(tmp, "counts"), now_ms())
        conn5 = Conn("gamegate", rec5)
        conn5.phase = "gamegate"
        conn5.sock = _FakeSock([build_s2c_frame(6930, SM_LOGON, 5, 9, 0, bytes(16))])
        conn5.pump(20)
        conn5.send(CM_TURN, 1, 0, 0, 0, b"")
        rec5.close()
        total = _frames_total(rec5)
        assert total == 2, ("frames_total 必须是 s2c+c2s 数据行", total, rec5.s2c_written, rec5.c2s_written)
        assert rec5.seq == 3, ("seq 是**行号**（1 s2c + 1 c2s + 1 meta）", rec5.seq)
        assert total != rec5.seq, "frames_total 与 seq 必须不同（meta 行不得计入）"
        return ("正常 close 零 stderr + 双句柄关；写失败 ⇒ 重新抛出；关句柄失败 ⇒ 报告（_BadCloser）；"
                "收尾失败 ⇒ run.json 已落盘且 stderr 点名")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def _selftest_c2s_capture():
    """卡 `openmir2-probe-c2s-capture`（**方案 c**：c2s 单文件）的牙——全部合成，不起栈不占端口。

    ① 合成 socket 双向已知帧：c2s 行写进 `c2s.ndjson`，`raw_hex` 与发出的字节**逐字节相等**；
       `frames.ndjson` **仍然纯 s2c**（1 条），消费者零改动。
    ② **消费者等价**：带 c2s 的目录与关采集的目录，`compare_runs.load_stream` 读到的帧数**相同**。
    ③ **关采集不得静默省略**：`c2s.ndjson` 仍写出 `direction="meta"` + `capture="off"` + `c2s_skipped=N`。
    """
    import shutil
    import tempfile
    import importlib.util
    tmp = tempfile.mkdtemp(prefix="mir2probe-c2s-")
    try:
        s2c_bytes = build_s2c_frame(6930, SM_LOGON, 5, 9, 0, bytes(16))

        def _mk(sub, capture):
            rec = Recorder(os.path.join(tmp, sub), now_ms(), capture_c2s=capture)
            conn = Conn("gamegate", rec)
            conn.phase = "gamegate"
            conn.sock = _FakeSock([s2c_bytes])
            conn.pump(20)
            f1 = conn.send(CM_TURN, 7, 3, 0, 0, b"")
            f2 = conn.send(CM_SOFTCLOSE, 0, 1, 0, 0, b"")
            rec.close()
            return rec, f1, f2

        # ① 双向字节
        rec_on, f1, f2 = _mk("on", True)
        with open(rec_on.path, encoding="utf-8") as fh:
            s2c_rows = [json.loads(l) for l in fh if l.strip()]
        assert len(s2c_rows) == 1 and "direction" not in s2c_rows[0], "frames.ndjson 必须仍是纯 s2c"
        c2s_rows, c2s_meta = load_c2s(rec_on.c2s_path)
        assert len(c2s_rows) == 2, c2s_rows
        assert c2s_rows[0]["raw_hex"] == f1.hex() and c2s_rows[1]["raw_hex"] == f2.hex(), "c2s 原始字节必须逐字节相等"
        assert c2s_rows[0]["direction"] == "c2s" and c2s_rows[0]["ident"] == 7, c2s_rows[0]
        assert c2s_rows[0]["raw_sha256"] == sha256_hex(f1), c2s_rows[0]
        assert len(c2s_meta) == 1 and c2s_meta[0]["capture"] == "on", c2s_meta

        # ② 消费者等价：load_stream 帧数相同
        rec_off, _g1, _g2 = _mk("off", False)
        spec = importlib.util.spec_from_file_location(
            "compare_runs_probe", os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "conformance", "compare_runs.py"))
        cr = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cr)
        on_frames = cr.load_stream(os.path.dirname(rec_on.path), "on")
        off_frames = cr.load_stream(os.path.dirname(rec_off.path), "off")
        assert len(on_frames.frames) == len(off_frames.frames) == 1, (len(on_frames.frames), len(off_frames.frames))

        # ③ 关采集留账目
        off_rows, off_meta = load_c2s(rec_off.c2s_path)
        assert off_rows == [], off_rows
        assert len(off_meta) == 1 and off_meta[0]["capture"] == "off" and off_meta[0]["c2s_skipped"] == 2, off_meta
        return "c2s 单文件 2 条逐字节相等；frames.ndjson 纯 s2c 且 load_stream 帧数不变；关采集留 meta(skipped=2)"
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def _selftest_dwell():
    """dwell 默认值 + 正例 + 牙：dwell>0 收齐延迟段帧，dwell=0（旧行为）丢帧。"""
    import shutil
    import tempfile
    tmp = tempfile.mkdtemp(prefix="mir2probe-dwell-")
    try:
        early, late = _delayed_frames()
        base = ["--login-gate", "h:1", "--account", "a", "--password", "p",
                "--server-name", "s", "--scenario", "x", "--out", tmp]
        parsed = build_argparser().parse_args(base)
        assert parsed.dwell_ms == DEFAULT_DWELL_MS == 1200, parsed.dwell_ms
        parsed0 = build_argparser().parse_args(base + ["--dwell-ms", "0"])
        assert parsed0.dwell_ms == 0, parsed0.dwell_ms
        neg = build_argparser().parse_args(base + ["--dwell-ms", "-1"])
        try:
            _check_required(neg)
        except ProbeError:
            pass
        else:
            raise AssertionError("negative --dwell-ms accepted (must fail-closed, rc=2)")

        # 正例：dwell=300ms => 150ms 后才到的延迟段帧（654/657/100）收齐
        args = argparse.Namespace(out=tmp, no_auto_handshake=False, timeout_ms=8000)
        run = Run(args)
        conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn.phase = "gamegate"
        conn.sock = _TimedSock([(0.0, early), (0.15, late)])
        conn.pump(20)  # 进世界握手：只到 SM_LOGON
        before = {f.ident for _, f in conn.frames}
        assert SM_LOGON in before and SM_CHANGELIGHT not in before, before
        rec = dwell_after_enter(conn, 300, 200)
        assert rec["requested_ms"] == 300 and rec["legacy_pump_ms"] == 0, rec
        assert rec["actual_ms"] >= 300, rec
        want = {SM_CHANGELIGHT, SM_CHARSTATUSCHANGED, SM_SYSMESSAGE}
        assert want <= set(rec["idents_after"]), rec
        assert want <= set(rec["new_idents"]), rec
        run.dwell = rec
        # 执行路径：到齐 => 步骤记录 matched；缺 ident => StepFailure（退出码 1 的路径）
        plan = plan_step({"wait_idents": {"idents": [SM_CHANGELIGHT, SM_SYSMESSAGE],
                                          "timeout_ms": 100}}, 0, {})
        run.execute_step(conn, plan)
        step = run.steps[-1]
        assert step["kind"] == "wait_idents" and step["matched"], step
        assert step["missing_idents"] == [], step
        assert {SM_CHANGELIGHT, SM_SYSMESSAGE} <= set(step["seen_idents"]), step
        plan_bad = plan_step({"wait_idents": {"idents": [SM_STARTPLAY],
                                              "timeout_ms": 10}}, 1, {})
        try:
            run.execute_step(conn, plan_bad)
        except StepFailure as ex:
            assert ("missing [%d]" % SM_STARTPLAY) in str(ex), str(ex)
        else:
            raise AssertionError("wait_idents accepted a missing ident")
        assert run.steps[-1]["kind"] == "wait_idents", run.steps[-1]
        assert run.steps[-1]["missing_idents"] == [SM_STARTPLAY], run.steps[-1]
        payload = build_run_json(run, args, None, {}, None)
        assert payload["dwell"]["requested_ms"] == 300, payload.get("dwell")
        assert SM_CHANGELIGHT in payload["dwell"]["idents_after"], payload.get("dwell")

        # 牙（反例）：dwell=0 且无 legacy pump => 同一串延迟段帧收不到。
        # 与上面的默认值断言合起来钉住「dwell 必须 > 0」：把 --dwell-ms 默认改回 0、
        # 或让 dwell_after_enter 不再 pump，默认值断言/正例即红（已实测 tooth1 红）。
        tmp0 = os.path.join(tmp, "dwell0")
        os.makedirs(tmp0, exist_ok=True)
        args0 = argparse.Namespace(out=tmp0, no_auto_handshake=False, timeout_ms=8000)
        run0 = Run(args0)
        conn0 = Conn("gamegate", run0.recorder, on_frame=run0.on_frame)
        conn0.phase = "gamegate"
        conn0.sock = _TimedSock([(0.0, early), (0.15, late)])
        conn0.pump(20)
        # 卡 `openmir2-mir2-probe-selftest-need-flake` A3：原断言 `actual_ms < 300` 是**墙钟上界**，
        # 它想表达的其实是「dwell=0 时**一次 pump 都没发生**」；墙钟上界会被调度停顿顶穿
        # （一次 >300ms 的停顿就翻红 ⇒ 工具门记 NEED）。改成**可观测同步点**：直接数 `pump` 调用；
        # 墙钟只留一个宽松兜底（5s，抓「等别的东西」的异常实现），失败时两侧数值都打出来。
        _pumps0 = []
        _orig_pump0 = conn0.pump

        def _counting_pump(ms, _f=_orig_pump0, _log=_pumps0):
            _log.append(ms)
            return _f(ms)

        conn0.pump = _counting_pump
        rec0 = dwell_after_enter(conn0, 0, 0)
        seen0 = set(rec0["idents_after"])
        assert rec0["requested_ms"] == 0, rec0
        assert SM_CHANGELIGHT not in seen0 and SM_SYSMESSAGE not in seen0, seen0
        assert not _pumps0, ("dwell=0 不得 pump（可观测同步点，不是墙钟）：pump 调用=%r，actual_ms=%d"
                             % (_pumps0, rec0["actual_ms"]))
        assert rec0["actual_ms"] < 5000, (
            "dwell=0 的墙钟兜底上界被顶穿（这是异常实现，不是判据）：actual_ms=%d，pump=%r"
            % (rec0["actual_ms"], _pumps0))
        # 反向牙（规则 20）：把 legacy pump 打开 ⇒ **必须**观察到一次 pump ——
        # 证明上面那个计数器真的接在链路上（否则「零次调用」是空断言）。
        _pumps1 = []
        conn1 = Conn("gamegate", run0.recorder, on_frame=run0.on_frame)
        conn1.phase = "gamegate"
        conn1.sock = _TimedSock([(0.0, early), (0.15, late)])
        conn1.pump(20)
        _orig_pump1 = conn1.pump

        def _counting_pump1(ms, _f=_orig_pump1, _log=_pumps1):
            _log.append(ms)
            return _f(ms)

        conn1.pump = _counting_pump1
        rec1 = dwell_after_enter(conn1, 0, 25)
        assert _pumps1 == [25], ("反向牙：legacy pump 必须被观察到（否则计数器没接上）；实得 %r" % (_pumps1,))
        return "dwell 300ms 收齐 654/657/100；dwell=0 丢帧（牙），默认 %dms" % DEFAULT_DWELL_MS
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def _selftest_wait_recog_filter():
    """合成帧流（不连网）：同 ident、来源 recog=自己 vs 他人 ⇒ 过滤只认匹配的来源。

    覆盖：① 旧语义（不带过滤）两条都算命中（兼容性牙）；② ``recog_is=self/other``；
    ③ ``recog`` 精确值（含 params 名加载期解析）；④ wait_idents/wait_frames 的过滤；
    ⑤ 互斥/非法 recog_is/未知键在**加载期** rc=2；⑥ 运行期未知 self_actor 时 fail-closed。
    """
    import shutil
    import tempfile
    tmp = tempfile.mkdtemp(prefix="mir2probe-recog-")
    try:
        self_actor, other_actor = 6930, 119
        frames = [
            build_s2c_frame(self_actor, SM_STRUCK, 1, 2, 0, b"\x00\x00"),
            build_s2c_frame(other_actor, SM_STRUCK, 3, 4, 0, b"\x00\x00"),
            build_s2c_frame(other_actor, SM_HIT, 0, 0, 0, b""),
        ]
        args = argparse.Namespace(out=tmp, no_auto_handshake=True, timeout_ms=8000)
        run = Run(args)
        # do_enter_world 从 SM_LOGON(50).recog 学到自身 ActorId（这里直接喂状态）
        run.state["self_actor"] = self_actor
        conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn.phase = "gamegate"
        conn.sock = _FakeSock(frames)
        conn.pump(100)
        assert [f.ident for _, f in conn.frames] == [SM_STRUCK, SM_STRUCK, SM_HIT], conn.frames
        seq_self = conn.frames[0][0]
        seq_other = conn.frames[1][0]

        # ① 旧语义：不带过滤 ⇒ 同 ident 的两条都算命中（先到先得）——兼容性判据。
        got = conn.wait_for([SM_STRUCK], 30, 0)
        assert got is not None and got[0] == seq_self, got
        got = conn.wait_for([SM_STRUCK], 30, seq_self)
        assert got is not None and got[0] == seq_other, got

        # ② recog_is=other / self：只认来源匹配的帧（同 ident 两条的区分点）。
        got = conn.wait_for([SM_STRUCK], 30, 0, lambda fr: fr.recog != self_actor)
        assert got is not None and got[0] == seq_other, got
        got = conn.wait_for([SM_STRUCK], 30, 0, lambda fr: fr.recog == self_actor)
        assert got is not None and got[0] == seq_self, got
        # 精确 recog=OTHER 同口径
        got = conn.wait_for([SM_STRUCK], 30, 0, lambda fr: fr.recog == other_actor)
        assert got is not None and got[0] == seq_other, got

        # ③ 加载期编译：dict 形状 / params 名 / 互斥与非法值 fail-closed。
        plan = plan_step({"wait_for": {"idents": SM_STRUCK, "recog_is": "other"}}, 0, {})
        assert plan["idents"] == [SM_STRUCK] and plan["recog_is"] == "other", plan
        assert "recog" not in plan, plan
        plan = plan_step({"wait_for": {"idents": [SM_STRUCK], "recog": "want"}}, 0,
                         {"want": other_actor})
        assert plan["recog"] == other_actor and "recog_is" not in plan, plan
        plan = plan_step({"wait_idents": {"idents": [SM_STRUCK], "recog_is": "self"}}, 0, {})
        assert plan["recog_is"] == "self", plan
        plan = plan_step({"wait_frames": {"count": 3, "recog": other_actor}}, 0, {})
        assert plan["count"] == 3 and plan["recog"] == other_actor, plan
        for bad in ({"idents": SM_STRUCK, "recog": other_actor, "recog_is": "self"},
                    {"idents": SM_STRUCK, "recog_is": "me"},
                    {"idents": SM_STRUCK, "bogus": 1},
                    {"recog_is": "self"}):
            try:
                plan_step({"wait_for": bad}, 0, {})
            except ScenarioError:
                continue
            raise AssertionError("bad wait_for accepted: %r" % (bad,))

        # ③b 帧头精确过滤 param/tag（卡 openmir2-probe-walk-step 同批：pk2 只认灰名 656(47)，
        #     255 白名补发帧不命中）。不带 param 时先到的 255 会被命中 ⇒ 证明过滤真的起作用。
        grey_frames = [build_s2c_frame(other_actor, 656, 255, 0, 0, b""),
                       build_s2c_frame(other_actor, 656, 47, 0, 0, b"")]
        conn_g = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn_g.phase = "gamegate"
        conn_g.sock = _FakeSock(grey_frames)
        conn_g.pump(50)
        pg = plan_step({"wait_for": {"idents": [656], "recog_is": "other", "param": 47}}, 0, {})
        assert pg["param"] == 47 and pg["idents"] == [656], pg
        got = conn_g.wait_for([656], 30, 0, None, compile_frame_predicate(pg))
        assert got is not None and got[1].param == 47, got
        got = conn_g.wait_for([656], 30, 0)
        assert got is not None and got[1].param == 255, got
        try:
            plan_step({"wait_for": {"idents": [656], "param": "x"}}, 0, {})
        except ScenarioError:
            pass
        else:
            raise AssertionError("bad param accepted")

        # ④ wait_idents / wait_frames 的过滤只作用于 ident 覆盖判定（count 仍是总帧数）。
        missing, _ = conn.wait_idents([SM_STRUCK], 20, lambda fr: fr.recog == other_actor)
        assert missing == [], missing
        missing, _ = conn.wait_idents([SM_HIT], 20, lambda fr: fr.recog == self_actor)
        assert missing == [SM_HIT], missing
        assert conn.wait_frames(3, [SM_STRUCK], 20, lambda fr: fr.recog == other_actor) is True
        assert conn.wait_frames(3, [SM_HIT], 20, lambda fr: fr.recog == self_actor) is False

        # ⑤ 运行期还不知道自身 ActorId ⇒ recog_is 必须 fail-closed（不许猜）。
        run2 = Run(args)
        conn2 = Conn("gamegate", run2.recorder, on_frame=run2.on_frame)
        conn2.phase = "gamegate"
        plan = plan_step({"wait_for": {"idents": SM_STRUCK, "recog_is": "other"}}, 0, {})
        try:
            run2.execute_step(conn2, plan)
        except ScenarioError as ex:
            assert "self actor" in str(ex), str(ex)
        else:
            raise AssertionError("recog_is with unknown self actor was accepted (fail-closed broken)")

        # ⑥ 完整 execute_step：过滤后 matched_recog 必须是「他人」那帧；
        #    同一串帧**不带过滤**必须命中第一条（自己那帧），且旧 run.json 字段不多不少。
        run3 = Run(args)
        run3.state["self_actor"] = self_actor
        conn3 = Conn("gamegate", run3.recorder, on_frame=run3.on_frame)
        conn3.phase = "gamegate"
        conn3.sock = _FakeSock(frames)
        plan = plan_step({"wait_for": {"idents": SM_STRUCK, "recog_is": "other"},
                          "timeout_ms": 200}, 0, {})
        run3.execute_step(conn3, plan)
        step = run3.steps[-1]
        assert step["matched"] and step["matched_recog"] == other_actor, step
        assert step["recog"] is None and step["recog_is"] == "other", step

        run4 = Run(args)
        conn4 = Conn("gamegate", run4.recorder, on_frame=run4.on_frame)
        conn4.phase = "gamegate"
        conn4.sock = _FakeSock(frames)
        plan = plan_step({"wait_for": SM_STRUCK, "timeout_ms": 200}, 0, {})
        run4.execute_step(conn4, plan)
        step4 = run4.steps[-1]
        assert step4["matched_recog"] == self_actor, step4
        assert "recog_is" not in step4 and "recog" not in step4, step4
        return "合成帧 3 条：self/other 过滤各认其源；无过滤两者都命中"
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


#: oracle `DBSrv UserService.NewChr` 的 nCode 语义（`:566-666`；`SM_NEWCHR_FAIL.Recog`）。
NEWCHR_FAIL_CODES = {
    0: "角色名含非法字符/长度<3/多余字段（NewChr 解析门）",
    2: "角色名已被使用（Index>=0 或 CheckDenyChrName/Add 失败）",
    3: "该账号已有两个角色（ChrCountOfAccount >= 2）",
    4: "创建角色数据失败（NewChrData 落库失败，已回滚索引）",
}


def newchr_payload(account, name, hair, job, sex):
    """`CM_NEWCHR` 载荷：`account/name/hair/job/sex`。

    oracle 同序：`BotSrv/.../SelectChrScene.cs:237-241` `SendNewChr(uid,uname,shair,sjob,ssex)` 拼
    `uid + "/" + uname + "/" + shair + "/" + sjob + "/" + ssex`；DB `NewChr` 按同序
    `GetValidStr3(…, Backslash)` 收 5 段（`UserService.cs:572-576`）。**hair 在 job 之前**。
    """
    return ("%s/%s/%d/%d/%d" % (account, name, hair, job, sex)).encode("gbk")


def newchr_fail_message(n_code, frames):
    """`SM_NEWCHR_FAIL` 的显式失败串：nCode 语义 + 服务端返回帧清单（不静默继续）。"""
    meaning = NEWCHR_FAIL_CODES.get(n_code, "未知错误码")
    fl = []
    for (seq, fr) in frames:
        text = decode_text(fr.body_decoded, "gbk", "replace")
        fl.append("seq=%s ident=%s recog=%s body=%r" % (seq, fr.ident, fr.recog, text))
    return ("newchr: server returned SM_NEWCHR_FAIL(%d) Recog(nCode)=%r ⇒ %s; "
            "server frames since newchr: %s"
            % (SM_NEWCHR_FAIL, n_code, meaning, fl or "<none>"))


def newchr_should_reuse(on_exists, n_code, names, target):
    """重名时是否复用：策略=reuse 且服务端 nCode=2 且目标名已在角色列表里。"""
    return (on_exists == "reuse" and n_code == 2
            and any(n.lower() == target.lower() for n in names))


def _selftest_recog_self_after_relogin():
    """卡 openmir2-probe-recog-self-after-relogin：relogin 步 settle/dwell 期间到达并被
    缓冲的段2 SM_FEATURECHANGED(41) 批，下一条 wait_for(recog_is=self) 必须命中。

    run5 实测（E:/tmp/window/run5/softclose_relogin）：段2 41 批 t+9447 在 15s 窗内，
    step6 仍超时——wait_for 的下界=步起始，把 relogin 步内部缓冲的帧排除了。self id
    跟踪本身不需要修：do_enter_world 每次进世界都刷新 state["self_actor"]（:2895）。
    ① floor 路径：relogin 设置 match_floor_seq=段2 SM_LOGON 的 seq ⇒ 下界降级 ⇒ 命中新 id B；
    ② 负对照（非 relogin 路径语义不变）：不设 floor ⇒ 预缓冲帧仍被排除 ⇒ 超时；
    ③ 负对照（防误匹配）：floor 已设但只有**旧 id** 的 41 ⇒ recog_is=self 不得误匹配。
    """
    import shutil
    import tempfile
    tmp = tempfile.mkdtemp(prefix="mir2probe-recog-relogin-")
    try:
        new_self, old_self, _bystander = 1022611374, 2097542662, 119
        args = argparse.Namespace(out=tmp, no_auto_handshake=True, timeout_ms=8000)

        def make_conn(with_floor, only_old):
            run = Run(args)
            # do_enter_world 在段2 已把 self_actor 刷新为新 id（:2895），这里直接喂状态。
            run.state["self_actor"] = new_self
            conn = Conn("gamegate2", run.recorder, on_frame=run.on_frame)
            conn.phase = "gamegate2"
            logon = build_s2c_frame(new_self, SM_LOGON, 321, 328, 0, b"")
            batch = build_s2c_frame(old_self if only_old else new_self,
                                    SM_FEATURECHANGED, 0, 2, 0, b"\x00\x00")
            conn.sock = _FakeSock([logon, batch])
            conn.pump(100)
            assert [f.ident for _, f in conn.frames] == [SM_LOGON, SM_FEATURECHANGED], conn.frames
            if with_floor:
                # relogin 步在 do_enter_world 返回后设置（=段2 SM_LOGON 的 seq）。
                conn.match_floor_seq = conn.frames[0][0]
            return run, conn

        # ① floor 路径：命中**新** self id 的 41（run5 的窗内超时形态被修掉）。
        run, conn = make_conn(with_floor=True, only_old=False)
        plan = plan_step({"wait_for": {"idents": SM_FEATURECHANGED, "recog_is": "self"},
                          "timeout_ms": 200}, 1, {})
        run.execute_step(conn, plan)
        step = run.steps[-1]
        assert step["matched"] and step["matched_recog"] == new_self, step
        assert step["recog_is"] == "self", step

        # ② 负对照：不设 floor（非 relogin 路径）⇒ 旧语义——预缓冲帧被步起始下界排除 ⇒ 超时。
        run2, conn2 = make_conn(with_floor=False, only_old=False)
        plan2 = plan_step({"wait_for": {"idents": SM_FEATURECHANGED, "recog_is": "self"},
                           "timeout_ms": 200}, 1, {})
        try:
            run2.execute_step(conn2, plan2)
        except StepFailure as ex:
            assert "timeout" in str(ex), str(ex)
        else:
            raise AssertionError("无 floor 时预缓冲帧不应被命中（非 relogin 路径语义必须不变）")

        # ③ 负对照：floor 已设但缓冲里只有**旧 id** 的 41 ⇒ recog_is=self 不得误匹配。
        run3, conn3 = make_conn(with_floor=True, only_old=True)
        plan3 = plan_step({"wait_for": {"idents": SM_FEATURECHANGED, "recog_is": "self"},
                           "timeout_ms": 200}, 1, {})
        try:
            run3.execute_step(conn3, plan3)
        except StepFailure as ex:
            assert "timeout" in str(ex), str(ex)
        else:
            raise AssertionError("旧 id 的 41 帧不得被 recog_is=self 误匹配")
        return "relogin 后 recog_is=self：floor 命中新 id；无 floor 保持旧语义；旧 id 不误匹配"
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def _selftest_dlg_select_any():
    """`dlg_select_any`（卡 `openmir2-probe-conditional-dlg-select`）：

    * 纯函数：`parse_page_links`（`<文字/@label>` 抽取，出现序去重）与 `choose_link`
      （候选顺序优先、大小写不敏感、全不中 ⇒ None）；
    * 形状：候选列表必须非空/都是 `@label`/不重复；`repeat` 的 times 1..100、steps 非空、
      `stop_on_select` 字符串、嵌套 ≤3；
    * 语义：合成场景（repeat 内 send/select/wait）`check_scenario` 通过；wait 在 send 之前 ⇒ 拒；
    * 叶子展开：`_iter_plan_leaves` 把 repeat 内层动作纳入方向/顺序校验。
    """
    # ① 页面链接抽取与择一
    page_text = ("高级武士：“我出的是<石头> 你赢了！”\\ \\ "
                 "<打听[命运之刃]的下落/@rw02>\\ \\ <放弃任务/@exit>")
    links = parse_page_links(page_text)
    assert links == ["@rw02", "@exit"], links
    assert parse_page_links("<再来/@rw01><石头/@st>") == ["@rw01", "@st"]
    # 先钉「候选顺序压过链接顺序」（变异：按链接顺序 ⇒ 本行先红，便于归因）
    assert choose_link(["@rw02", "@rw01"], ["@rw01", "@rw02"]) == "@rw02",         "候选顺序压过链接顺序（反序链接下仍选 @rw02）"
    assert choose_link(["@rw02", "@rw01"], links) == "@rw02"
    assert choose_link(["@rw03", "@rw01"], links) is None
    assert choose_link(["@RW02"], links) == "@RW02", "大小写不敏感"
    assert choose_link(["@rw01", "@rw02"], links) == "@rw02", "按候选顺序，不是链接顺序"

    # ② 形状：合法
    def plan1(step):
        return plan_step(step, 0, {})

    p = plan1({"dlg_select_any": ["@rw02", "@rw01"]})
    assert p["kind"] == "dlg_select_any" and p["candidates"] == ["@rw02", "@rw01"]
    assert p["ident"] == CM_MERCHANTDLGSELECT and p["_needs_merchant_recog"] is True
    rep = plan1({"repeat": {"times": 2, "stop_on_select": "@rw02",
                            "steps": [{"dlg_select": "@st"},
                                      {"wait_for": 643},
                                      {"dlg_select_any": ["@rw02", "@rw01"]},
                                      {"wait_for": 643}]}})
    assert rep["kind"] == "repeat" and rep["times"] == 2
    assert [x["kind"] for x in rep["steps"]] == ["dlg_select", "wait_for",
                                                 "dlg_select_any", "wait_for"]
    assert [x["index"] for x in rep["steps"]] == ["0.0", "0.1", "0.2", "0.3"]
    assert [x["kind"] for x in _iter_plan_leaves([rep])] == [
        "dlg_select", "wait_for", "dlg_select_any", "wait_for"]

    # ③ 形状：非法（fail-closed）
    bad = [
        ({"dlg_select_any": []}, "non-empty list"),
        ({"dlg_select_any": "x"}, "non-empty list"),
        ({"dlg_select_any": ["x"]}, "starting with '@'"),
        ({"dlg_select_any": ["@a", "@A"]}, "duplicate"),
        ({"dlg_select_any": [1]}, "starting with '@'"),
        ({"repeat": {"times": 0, "steps": [{"dlg_select": "@st"}]}}, "out of range"),
        ({"repeat": {"times": 101, "steps": [{"dlg_select": "@st"}]}}, "out of range"),
        ({"repeat": {"times": 1, "steps": []}}, "non-empty list"),
        ({"repeat": {"times": 1, "steps": [{"dlg_select": "@st"}], "stop_on_select": 1}},
         "non-empty string"),
        ({"repeat": {"times": 1, "steps": [{"dlg_select": "@st"}], "bogus": 1}},
         "unknown key"),
        ({"repeat": {"times": 1, "steps": [{"dlg_select": "@st"}]}, "timeout_ms": 100},
         "timeout_ms is not supported"),
        ({"repeat": {"times": 1, "stop_on_select": "@typo",
                     "steps": [{"dlg_select_any": ["@rw02"]}]}}, "not one of the inner"),
    ]
    for step, needle in bad:
        err = None
        try:
            plan1(step)
        except ScenarioError as ex:
            err = str(ex)
        assert err is not None, "plan_step accepted bad step: %r" % (step,)
        assert needle in err, (needle, err)

    # 嵌套深度 >3
    deep = {"dlg_select": "@st"}
    for _ in range(4):
        deep = {"repeat": {"times": 1, "steps": [deep]}}
    err = None
    try:
        plan1(deep)
    except ScenarioError as ex:
        err = str(ex)
    assert err is not None and "depth" in err, err

    # ④ 语义：合成场景通过；repeat 内「wait 先于 send」被 R2 拒
    messages = load_message_constants()
    good_doc = {
        "name": "selftest_dlg_any_semantics",
        "steps": [
            {"click_npc": "auto:last_turn"},
            {"wait_for": 643},
            {"repeat": {"times": 2, "stop_on_select": "@rw02", "steps": [
                {"dlg_select_any": ["@rw02", "@rw01"]},
                {"wait_for": 643},
            ]}},
            {"wait_for": 643},
        ],
    }
    plans, _ = expand_scenario(good_doc, {"npc_actor": 1})
    check_scenario(good_doc, plans, None, messages)
    bad_doc = {
        "name": "selftest_dlg_any_bad_order",
        "steps": [
            {"repeat": {"times": 1, "steps": [{"wait_for": 643}]}},
            {"click_npc": "auto:last_turn"},
        ],
    }
    plans_bad, _ = expand_scenario(bad_doc, {"npc_actor": 1})
    err = None
    try:
        check_scenario(bad_doc, plans_bad, None, messages)
    except ScenarioError as ex:
        err = str(ex)
    assert err is not None and "no send step precedes" in err, err
    # ⑤ 运行期（合成帧，不连网）：正例选中 + 负例打印链接清单 + repeat 终止/超限
    import shutil  # noqa: F401
    import tempfile

    def page(ident, text):
        return build_s2c_frame(ident, SM_MERCHANTSAY, 0, 0, 0, text.encode("gbk"))

    def mkrun(chunks):
        tmpd = tempfile.mkdtemp(prefix="mir2probe-dlgany-")
        args = argparse.Namespace(out=tmpd, no_auto_handshake=True, timeout_ms=8000)
        run = Run(args)
        conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn.phase = "gamegate"
        conn.sock = _FakeSock(chunks)
        return run, conn, tmpd

    win = page(119, "你赢了 <打听[命运之刃]的下落/@rw02> <放弃任务/@exit>")
    tie = page(119, "平局 <再来/@rw01>")
    lose = page(119, "输了 <放弃任务/@exit>")
    p_any = plan_step({"dlg_select_any": ["@rw02", "@rw01"]}, 0, {})
    run, conn, tmpd = mkrun([win])
    try:
        conn.pump(100)
        assert run.state["page"]["links"] == ["@rw02", "@exit"], run.state["page"]
        run.execute_step(conn, p_any)
        assert run.state["last_selected_label"] == "@rw02"
        sent = conn.sock.sent[-1]
        # 线上 body 是 EDCode 编码后的标签（build_s2c_frame/c2s 同口径）⇒ 断言编码片段在场。
        assert encode_text("@rw02") in sent, sent
        assert run.steps[-1]["chosen"] == "@rw02"
    finally:
        shutil.rmtree(tmpd, ignore_errors=True)

    run, conn, tmpd = mkrun([lose])
    try:
        conn.pump(100)
        err = None
        try:
            run.execute_step(conn, p_any)
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "dlg_select_any accepted a page without any candidate"
        assert "none of" in err and "@exit" in err, err
    finally:
        shutil.rmtree(tmpd, ignore_errors=True)

    # repeat：按「发送什么就回什么页面」的脚本化 socket 驱动（不预 pump，避免一次 pump
    # 把后续页也吃掉——真实服务端也只在收到选择后才发下一页）。
    class _ScriptedSock:
        def __init__(self):
            self.chunks = []
            self.sent = []
            self.script = []

        def recv(self, n):
            if not self.chunks:
                raise socket.timeout()
            chunk = self.chunks.pop(0)
            if len(chunk) > n:
                self.chunks.insert(0, chunk[n:])
                chunk = chunk[:n]
            return chunk

        def sendall(self, data):
            self.sent.append(bytes(data))
            for needle, frame in self.script:
                if encode_text(needle) in data:
                    self.chunks.append(frame)
                    break

        def close(self):
            pass

    def mkrun_scripted(script):
        tmpd = tempfile.mkdtemp(prefix="mir2probe-dlgany-")
        args = argparse.Namespace(out=tmpd, no_auto_handshake=True, timeout_ms=8000)
        run = Run(args)
        conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn.phase = "gamegate"
        sock = _ScriptedSock()
        sock.script = script
        conn.sock = sock
        run.state["last_merchant_recog"] = 119
        run.state["page"] = {"ident": 643, "seq": 0, "text": "<石头/@st>",
                             "links": parse_page_links("<石头/@st>")}
        return run, conn, sock, tmpd

    rw02_page = page(119, "@rw03 挑战 <挑战命运教主/@rw03>")
    rep_plan = plan_step({"repeat": {"times": 4, "stop_on_select": "@rw02",
                                     "steps": [{"dlg_select": "@st"}, {"wait_for": 643},
                                               {"dlg_select_any": ["@rw02", "@rw01"]},
                                               {"wait_for": 643}]}}, 0, {})
    run, conn, sock, tmpd = mkrun_scripted([("@st", win), ("@rw02", rw02_page)])
    try:
        run.execute_step(conn, rep_plan)
        rec = run.steps[-1]
        assert rec["kind"] == "repeat" and rec["stopped"] is True, rec
        assert len(rec["attempts"]) == 1 and rec["attempts"][0]["selected"] == "@rw02", rec
    finally:
        shutil.rmtree(tmpd, ignore_errors=True)

    # repeat **不得吞子步失败**：@st 后只回输页（links=['@exit']）⇒ 显式失败且只发 1 帧
    run, conn, sock, tmpd = mkrun_scripted([("@st", lose)])
    try:
        err = None
        try:
            run.execute_step(conn, rep_plan)
        except StepFailure as ex:
            err = str(ex)
        assert err is not None and "none of" in err and "@exit" in err, err
        assert len(sock.sent) == 1, (
            "repeat 吞掉了子步失败并空转：sent=%d" % len(sock.sent))
    finally:
        shutil.rmtree(tmpd, ignore_errors=True)

    # repeat 超限：每次 @st 给平局页、每次 @rw01 也给平局页 ⇒ 2 轮后仍非 @rw02 ⇒ fail
    rep_plan2 = plan_step({"repeat": {"times": 2, "stop_on_select": "@rw02",
                                      "steps": [{"dlg_select": "@st"}, {"wait_for": 643},
                                                {"dlg_select_any": ["@rw02", "@rw01"]},
                                                {"wait_for": 643}]}}, 0, {})
    run, conn, sock, tmpd = mkrun_scripted([("@st", tie), ("@rw01", tie)])
    try:
        err = None
        try:
            run.execute_step(conn, rep_plan2)
        except StepFailure as ex:
            err = str(ex)
        assert err is not None and "not reached" in err and "attempt" in err, err
        assert "@rw01" in err, err
    finally:
        shutil.rmtree(tmpd, ignore_errors=True)
    return ("parse/choose 8 项；形状 %d 坏例；repeat 叶子 0.0-0.3；"
            "语义正/反；运行期 选中/清单打印/终止/超限/子步失败不吞 5 例" % len(bad))


def _selftest_newchr():
    """`newchr` 步（卡 `openmir2-probe-newchr-step`）：

    * 形状：name 字面量/params 名、job 0..2、hair 0..255、sex 0..1、`on_exists` 枚举；
      blank/长度 3..20/含 `/` 或 `\\`/未知键 ⇒ ScenarioError；
    * 位置：`newchr` 必须 steps[0] 且至多一次（check_scenario）；
    * 纯逻辑：`newchr_should_reuse` 四象限、`newchr_fail_message` 带 nCode 语义与帧清单；
    * 运行期（假 socket）：成功；重名 + reuse ⇒ reused；重名 + fail ⇒ 显式失败带帧；
      code=3（已有两个角色）不接受 reuse；
    * **S-2 钉**：只有 `dlg_select_any`+wait 的场景必须过 check_scenario（删 SEND_KINDS 即 R1 红）；
    * **B1 钉**：没有 643 时 `dlg_select_any` 必须 ScenarioError（不许 recog=0 猜测）。
    """
    messages = load_message_constants()

    # ① 形状：合法（字面量 + params 名）
    p1 = plan_step({"newchr": {"name": "abc", "job": 1, "hair": 3, "sex": 1}}, 0, {})
    assert p1["kind"] == "newchr" and p1["ident"] == CM_NEWCHR and p1["recog"] == 0
    assert (p1["name"], p1["job"], p1["hair"], p1["sex"], p1["on_exists"]) == \
        ("abc", 1, 3, 1, "reuse")
    p2 = plan_step({"newchr": {"name": "chrname", "job": "job", "hair": "hair", "sex": "sex"}},
                   0, {"chrname": "英雄A", "job": 2, "hair": 5, "sex": 0})
    assert (p2["name"], p2["job"], p2["hair"], p2["sex"]) == ("英雄A", 2, 5, 0)

    # ② 形状：非法（fail-closed）
    bad = [
        ({"newchr": {"job": 0}}, "missing key"),
        ({"newchr": {"name": "   "}}, "not be blank"),
        ({"newchr": {"name": "ab"}}, "length 2 out of range"),
        ({"newchr": {"name": "x" * 21}}, "length 21 out of range"),
        ({"newchr": {"name": "a/b"}}, "must not contain"),
        ({"newchr": {"name": "abc", "job": 3}}, "out of range"),
        ({"newchr": {"name": "abc", "hair": 256}}, "out of range"),
        ({"newchr": {"name": "abc", "sex": 2}}, "out of range"),
        ({"newchr": {"name": "abc", "on_exists": "ignore"}}, "on_exists"),
        ({"newchr": {"name": "abc", "bogus": 1}}, "unknown key"),
    ]
    for step, needle in bad:
        err = None
        try:
            plan_step(step, 0, {})
        except ScenarioError as ex:
            err = str(ex)
        assert err is not None, "plan_step accepted bad newchr: %r" % (step,)
        assert needle in err, (needle, err)

    # ③ 位置：必须 steps[0] 且至多一次
    def check_doc(steps):
        doc = {"name": "selftest_newchr_doc", "required": ["newchr_name"], "steps": steps}
        plans, _ = expand_scenario(doc, {"newchr_name": "abcdef"})
        check_scenario(doc, plans, None, messages)

    ok_steps = [
        {"newchr": {"name": "newchr_name"}},
        {"wait_idents": {"idents": [SM_LOGON], "timeout_ms": 100}},
    ]
    check_doc(ok_steps)
    for bad_steps, needle in [
        ([{"send": {"ident": CM_SAY, "text": "x"}}, {"newchr": {"name": "abcdef"}}],
         "must be steps[0]"),
        ([{"newchr": {"name": "abcdef"}}, {"newchr": {"name": "abcdef2"}},
          {"wait_for": SM_LOGON}], "at most one"),
    ]:
        err = None
        try:
            check_doc(bad_steps)
        except ScenarioError as ex:
            err = str(ex)
        assert err is not None and needle in err, (needle, err)

    # ④ 纯逻辑
    assert newchr_should_reuse("reuse", 2, ["abc", "def"], "ABC") is True
    assert newchr_should_reuse("fail", 2, ["abc"], "abc") is False
    assert newchr_should_reuse("reuse", 3, ["abc"], "abc") is False
    assert newchr_should_reuse("reuse", 2, ["def"], "abc") is False
    msg = newchr_fail_message(2, [])
    assert "SM_NEWCHR_FAIL(522)" in msg and "已被使用" in msg, msg

    # ⑤ 运行期（假 socket）：成功 / 重名 reuse / 重名 fail / code=3
    class _Sock:
        def __init__(self, reply):
            self.chunks = []
            self.sent = []
            self.reply = reply
            self.fired = False

        def recv(self, n):
            if not self.chunks:
                raise socket.timeout()
            return self.chunks.pop(0)

        def sendall(self, data):
            self.sent.append(bytes(data))
            if not self.fired and self.reply is not None:
                self.fired = True
                self.chunks.append(self.reply)

        def close(self):
            pass

    def mk(reply):
        import tempfile
        tmpd = tempfile.mkdtemp(prefix="mir2probe-newchr-")
        args = argparse.Namespace(out=tmpd, no_auto_handshake=True, timeout_ms=800,
                                  account="ua", char_name=None)
        run = Run(args)
        conn = Conn("selgate", run.recorder)
        conn.phase = "selgate"
        sock = _Sock(reply)
        conn.sock = sock
        return run, conn, tmpd

    import shutil

    def reply(frame):
        return build_s2c_frame(0, frame, 0, 0, 0, b"")

    plan = plan_step({"newchr": {"name": "abcdef", "job": 0, "hair": 0, "sex": 0}}, 0, {})
    run, conn, tmpd = mk(reply(SM_NEWCHR_SUCCESS))
    try:
        assert _do_newchr(run, conn, run.args, "sess", plan, []) == "abcdef"
        assert run.chain["newchr"]["result"] == "created"
        assert len(conn.sock.sent) == 1
    finally:
        shutil.rmtree(tmpd, ignore_errors=True)

    run, conn, tmpd = mk(reply(SM_NEWCHR_FAIL))
    try:
        # `SM_NEWCHR_FAIL` 的 nCode 在 recog 上（MakeMessage(SM_NEWCHR_FAIL, nCode, …)）
        conn.sock.reply = build_s2c_frame(2, SM_NEWCHR_FAIL, 0, 0, 0, b"")
        assert _do_newchr(run, conn, run.args, "sess", plan, ["abcdef"]) == "abcdef"
        assert run.chain["newchr"]["result"] == "reused"
    finally:
        shutil.rmtree(tmpd, ignore_errors=True)

    run, conn, tmpd = mk(build_s2c_frame(2, SM_NEWCHR_FAIL, 0, 0, 0, b""))
    plan_fail = plan_step({"newchr": {"name": "abcdef", "on_exists": "fail"}}, 0, {})
    try:
        err = None
        try:
            _do_newchr(run, conn, run.args, "sess", plan_fail, ["abcdef"])
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "duplicate+fail was not rejected"
        assert "SM_NEWCHR_FAIL(522)" in err and "已被使用" in err, err
        assert "server frames since newchr" in err, err
        assert run.chain["newchr"]["result"] == "failed"
    finally:
        shutil.rmtree(tmpd, ignore_errors=True)

    run, conn, tmpd = mk(build_s2c_frame(3, SM_NEWCHR_FAIL, 0, 0, 0, b""))
    try:
        err = None
        try:
            _do_newchr(run, conn, run.args, "sess", plan, ["abcdef"])
        except StepFailure as ex:
            err = str(ex)
        assert err is not None and "两个角色" in err, err
    finally:
        shutil.rmtree(tmpd, ignore_errors=True)

    # ⑥ S-2：只有 dlg_select_any + wait 的场景必须过（删 SEND_KINDS 即 R1 红）
    s2_doc = {"name": "selftest_send_kinds_dlg_any", "steps": [
        {"click_npc": "auto:last_turn"},
        {"wait_for": 643},
        {"dlg_select_any": ["@rw02", "@rw01"]},
        {"wait_for": 643},
    ]}
    s2_plans, _ = expand_scenario(s2_doc, {"npc_actor": 1})
    check_scenario(s2_doc, s2_plans, None, messages)
    only_doc = {"name": "selftest_send_kinds_only", "steps": [
        {"dlg_select_any": ["@rw02"]},
        {"wait_for": 643},
    ]}
    only_plans, _ = expand_scenario(only_doc, {})
    check_scenario(only_doc, only_plans, None, messages)  # 删 SEND_KINDS 里的 dlg_select_any ⇒ R1 红

    # ⑦ B1：没有 643 时 dlg_select_any 必须 fail-closed（不许 recog=0）
    import tempfile
    tmpd = tempfile.mkdtemp(prefix="mir2probe-b1-")
    try:
        args = argparse.Namespace(out=tmpd, no_auto_handshake=True, timeout_ms=200)
        run = Run(args)
        conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn.phase = "gamegate"
        conn.sock = _FakeSock([])
        err = None
        try:
            run.execute_step(conn, plan_step({"dlg_select_any": ["@rw02"]}, 0, {}))
        except ScenarioError as ex:
            err = str(ex)
        assert err is not None and "no SM_MERCHANTSAY(643) seen yet" in err, err
    finally:
        shutil.rmtree(tmpd, ignore_errors=True)

    # ⑧ F2：newchr 载荷顺序（account/name/**hair**/job/sex——hair 在 job 前）
    assert newchr_payload("ua", "abcdef", 5, 2, 1) == b"ua/abcdef/5/2/1"
    run, conn, tmpd = mk(reply(SM_NEWCHR_SUCCESS))
    try:
        _do_newchr(run, conn, run.args, "sess", plan, [])
        sent = conn.sock.sent[-1]
        assert encode_text("ua/abcdef/0/0/0") in sent, sent  # plan 默认 hair=0/job=0/sex=0
    finally:
        shutil.rmtree(tmpd, ignore_errors=True)

    # ⑨ F2：first_pack 三条路径（SM_LOGON 位拆 dir/light、SM_NEWMAP(51) 取 map_file、
    #     SM_MAPDESCRIPTION(54) 取 map_desc）。**刻意在 51 前塞一条 634（body=WRONG）**：
    #     若实现回退成用 634 ⇒ map_file=WRONG ⇒ 本断言红（review F1 的构造级钉）。
    import tempfile
    tmpd = tempfile.mkdtemp(prefix="mir2probe-fp-")
    try:
        series = 3 | (5 << 8)  # MakeWord(Dir=3, Light=5)
        frames = [
            build_s2c_frame(7, SM_LOGON, 10, 20, series, b""),
            build_s2c_frame(0, SM_CHANGEMAP, 0, 0, 0, b"WRONG"),
            build_s2c_frame(0, SM_NEWMAP, 10, 20, 0, b"0114"),
            build_s2c_frame(0, SM_MAPDESCRIPTION, 0, 0, 0, "比奇省".encode("gbk")),
        ]
        args = argparse.Namespace(out=tmpd, no_auto_handshake=True, timeout_ms=200)
        run = Run(args)
        conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn.phase = "gamegate"
        conn.sock = _FakeSock(frames)
        conn.pump(100)
        fp = run.state["first_pack"]
        assert fp["map_file"] == "0114", fp        # 来自 SM_NEWMAP(51)，不是 634
        assert fp["map_desc"] == "比奇省", fp
        assert (fp["x"], fp["y"]) == (10, 20), fp
        assert (fp["dir"], fp["light"]) == (3, 5), fp   # series&0xFF=Dir、>>8=Light
        assert fp["actor_id"] == 7 and fp["series"] == series, fp
    finally:
        shutil.rmtree(tmpd, ignore_errors=True)

    return ("形状 2 正 + %d 坏例；位置 2 坏例；reuse 4 象限；运行期 created/reused/fail(code2)/code3 4 例；"
            "S-2 与 B1 各 1 钉；F2 载荷序 + first_pack(51/位拆) 各 1" % len(bad))


def _selftest_first_pack_order():
    """卡 `openmir2-probe-newmap-before-logon-mapfile`：SM_NEWMAP(51) 与 SM_LOGON(50) 的帧序解耦。

    组 D S1 实测 C# 侧可能 **先发 51（map_file）再发 50（logon）**。旧实现只在
    `first_pack` 已存在时收 51 ⇒ map_file 丢失 ⇒ `auto:merchant` 步 0 fail-closed。
    本牙同时钉两序：
      a. 51/54 先到：`first_pack.map_file/map_desc` 必须取到先到的值；
      b. 50 先到：旧序回归仍绿（51 后到写入 first_pack）。
    """
    import argparse as _argparse
    import shutil as _shutil
    import tempfile as _tempfile

    def first_pack(frames):
        tmpd = _tempfile.mkdtemp(prefix="mir2probe-fp-order-")
        try:
            args = _argparse.Namespace(out=tmpd, no_auto_handshake=True, timeout_ms=200)
            run = Run(args)
            conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
            conn.phase = "gamegate"
            conn.sock = _FakeSock(list(frames))
            conn.pump(100)
            return dict(run.state.get("first_pack") or {})
        finally:
            _shutil.rmtree(tmpd, ignore_errors=True)

    series = 3 | (5 << 8)  # MakeWord(Dir=3, Light=5)
    # 牙 a：51 + 54 先于 50（组 D S1 序）
    fp = first_pack([
        build_s2c_frame(0, SM_NEWMAP, 10, 20, 0, b"0114"),
        build_s2c_frame(0, SM_MAPDESCRIPTION, 0, 0, 0, "比奇省".encode("gbk")),
        build_s2c_frame(7, SM_LOGON, 10, 20, series, b""),
    ])
    assert fp.get("map_file") == "0114", fp
    assert fp.get("map_desc") == "比奇省", fp
    assert fp.get("actor_id") == 7 and fp.get("x") == 10 and fp.get("y") == 20, fp
    # 牙 b：50 先于 51（旧序回归）
    fp2 = first_pack([
        build_s2c_frame(7, SM_LOGON, 10, 20, series, b""),
        build_s2c_frame(0, SM_NEWMAP, 10, 20, 0, b"0114"),
    ])
    assert fp2.get("map_file") == "0114", fp2
    return "51-before-50 map_file/map_desc 缓存；旧序回归绿"


def _selftest_walk():
    """`walk` 步（卡 `openmir2-probe-walk-step`）：

    * schema：`to`/`waypoints` 二选一、坐标 0..65535、interval ∈ 600..5000（部署
      WalkIntervalTime=600，低于它回 movfail 且可能超速踢）、max_steps ∈ 1..512；
    * check_scenario：walk 计入发帧动作，ident=CM_WALK(3011) 方向合法；
    * 运行期：按 self SM_LOGON(50) 的 param/tag 定起点，8 向单格 `recog=(Y<<16)|X`；
      `+GD` ack 逐条推进；`SM_MOVEFAIL(28)` ⇒ StepFailure（服务端认可位入错误、不再发 3011）；
      ack 丢失 ⇒ 单步超时 StepFailure；无自身地图帧且无 placement ⇒ ScenarioError。
    """
    import argparse as _argparse
    import shutil
    import tempfile

    checks = []
    plan = plan_step({"walk": {"to": [331, 328]}}, 0, {})
    checks.append((plan["waypoints"] == [[331, 328]] and plan["interval_ms"] == 700
                   and plan["max_steps"] == 64 and plan["ident"] == CM_WALK,
                   "walk 默认值：to 归一成 waypoints、interval=700、max_steps=64、ident=3011"))
    bads = [({"walk": {}}, "二选一"),
            ({"walk": {"to": [1, 2], "waypoints": [[1, 2]]}}, "二选一"),
            ({"walk": {"to": [1]}}, "必须是 [x, y]"),
            ({"walk": {"to": [1, 2], "interval_ms": 599}}, "out of range"),
            ({"walk": {"to": [1, 2], "max_steps": 0}}, "out of range"),
            ({"walk": {"waypoints": []}}, "非空"),
            ({"walk": {"to": [70000, 2]}}, "out of range")]
    ok, detail = True, ""
    for step, needle in bads:
        try:
            plan_step(step, 0, {})
            ok, detail = False, "accepted %r" % (step,)
            break
        except ScenarioError as ex:
            if needle not in str(ex):
                ok, detail = False, "%r not in %s" % (needle, ex)
                break
    checks.append((ok, "walk 坏例全拒（二选一/坐标形状/越界/空 waypoints）%s"
                   % ("" if ok else detail)))

    msgs = load_message_constants()
    doc = {"name": "selftest_walk_doc",
           "steps": [{"walk": {"to": [331, 328]}}, {"wait_for": SM_TURN}]}
    try:
        plans, _ = expand_scenario(doc)
        check_scenario(doc, plans, None, msgs)
        ok, detail = True, ""
    except ScenarioError as ex:
        ok, detail = False, str(ex)
    checks.append((ok, "check_scenario R1/R3：walk ∈ SEND_KINDS 计入发帧，CM_WALK=3011 方向合法%s"
                   % ("" if ok else detail)))

    tmp = tempfile.mkdtemp(prefix="mir2probe-walk-")
    try:
        args = _argparse.Namespace(out=tmp, no_auto_handshake=True, timeout_ms=8000)
        actor = 4242

        class _WalkSock(_FakeSock):
            def __init__(self, plan_):
                # 首帧：自己的 SM_LOGON(50)（param=x、tag=y），walk 起点就靠它
                super().__init__([build_s2c_frame(actor, SM_LOGON, 328, 328, 0, b"")])
                self.plan = list(plan_)
                self.walks = []

            def sendall(self, data):
                super().sendall(data)
                if not data.startswith(b"#1"):
                    return
                inner = decode_bytes(data[2:-1])
                ident = inner[4] | (inner[5] << 8)
                if ident != CM_WALK:
                    return
                self.walks.append(int.from_bytes(inner[0:4], "little", signed=False))
                kind = self.plan.pop(0) if self.plan else "ack"
                if kind == "ack":
                    self.chunks.append(b"#+GD/123456789!")
                elif kind == "fail":
                    self.chunks.append(build_s2c_frame(actor, SM_MOVEFAIL, 330, 329, 4, b""))
                # "drop" ⇒ 不回包

        def fresh(sock_plan):
            run = Run(args)
            run.state["self_actor"] = actor
            conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
            conn.phase = "gamegate"
            sock = _WalkSock(sock_plan)
            conn.sock = sock
            conn.pump(60)
            return run, conn, sock

        # ① 三格走（328,328 -> 331,328）：recog 逐条 =(Y<<16)|X，终格 arrived
        run, conn, sock = fresh(["ack", "ack", "ack"])
        run.execute_step(conn, plan_step({"walk": {"to": [331, 328]},
                                          "timeout_ms": 20000}, 0, {}))
        rec = run.steps[-1]
        want = [(328 << 16) | 329, (328 << 16) | 330, (328 << 16) | 331]
        checks.append((rec["result"] == "arrived" and rec["at"] == [331, 328]
                       and sock.walks == want and len(rec["steps"]) == 3,
                       "运行期三格走：recog=(Y<<16)|X 逐条正确、终格 (331,328)、arrived"))

        # ② 障碍失败：第二步 movfail(330,329) ⇒ StepFailure，错误含服务端位，不再发 3011
        run, conn, sock = fresh(["ack", "fail", "ack"])
        try:
            run.execute_step(conn, plan_step({"walk": {"to": [331, 328]},
                                              "timeout_ms": 20000}, 0, {}))
            ok, detail = False, "movfail accepted"
        except StepFailure as ex:
            msg = str(ex)
            ok = ("移动被拒" in msg and "(330,329)" in msg and len(sock.walks) == 2
                  and run.steps[-1]["result"] == "movefail"
                  and run.steps[-1]["server_pos"] == [330, 329])
            detail = "" if ok else msg
        checks.append((ok, "障碍失败：SM_MOVEFAIL ⇒ StepFailure（服务端认可位入错误、不再发 3011）%s"
                       % ("" if ok else detail)))

        # ③ ack 丢失：第一步 ack、第二步静默 ⇒ 单步超时 StepFailure（不当成功）
        run, conn, sock = fresh(["ack", "drop", "ack"])
        try:
            run.execute_step(conn, plan_step({"walk": {"to": [331, 328], "interval_ms": 600},
                                              "timeout_ms": 30000}, 0, {}))
            ok, detail = False, "missing ack accepted"
        except StepFailure as ex:
            ok = "ack" in str(ex) and len(sock.walks) == 2
            detail = "" if ok else str(ex)
        checks.append((ok, "ack 丢失：单步超时 ⇒ StepFailure（不把无回执当成功）%s"
                       % ("" if ok else detail)))

        # ④ 起点 fail-closed：无自身地图帧且无 placement
        run4 = Run(args)
        run4.state["self_actor"] = actor
        conn4 = Conn("gamegate", run4.recorder, on_frame=run4.on_frame)
        conn4.phase = "gamegate"
        try:
            run4.execute_step(conn4, plan_step({"walk": {"to": [1, 2]}}, 0, {}))
            ok, detail = False, "unknown start accepted"
        except ScenarioError as ex:
            ok = "起点未知" in str(ex)
            detail = "" if ok else str(ex)
        checks.append((ok, "无 SM_LOGON/SM_NEWMAP 且无 placement ⇒ ScenarioError（fail-closed）%s"
                       % ("" if ok else detail)))
        # ⑤ 起点取**本连接**最新 self 地图帧：relogin 后新连接落到 (330,330) 也从那里算
        run5 = Run(args)
        run5.state["self_actor"] = actor
        conn5 = Conn("gamegate", run5.recorder, on_frame=run5.on_frame)
        conn5.phase = "gamegate2"
        sock5 = _WalkSock([])
        sock5.chunks = [build_s2c_frame(actor, SM_NEWMAP, 330, 330, 0, b"0114")]
        conn5.sock = sock5
        conn5.pump(60)
        sock5.plan = ["ack", "ack"]
        run5.execute_step(conn5, plan_step({"walk": {"to": [332, 331], "interval_ms": 600},
                                            "timeout_ms": 30000}, 0, {}))
        rec5 = run5.steps[-1]
        checks.append((rec5["from"] == [330, 330] and rec5["at"] == [332, 331]
                       and len(rec5["steps"]) == 2 and sock5.walks[0] == (331 << 16) | 331,
                       "起点取本连接最新 SM_NEWMAP（重登新连接）：斜走 2 格到 (332,331)"))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)

    bad = [msg for good, msg in checks if not good]
    assert not bad, "；".join(bad)
    return "%d 牙：schema/发帧口径/三格走/movfail/ack 丢失/起点 fail-closed" % len(checks)


def _selftest_kill():
    """`kill` 步（卡 `openmir2-probe-kill-step`）：

    * schema：默认 ident=CM_HIT(3014)/turn_ident=CM_TURN(3010)/interval 1000/max_swings 20/
      wait_ident=[SM_NOWDEATH(34), SM_DEATH(32)]；未知键/越界/缺 self_pos/非相邻 ⇒ ScenarioError；
    * 方向：tag = 自身→目标的八向 Dir（Direction.cs 口径）；
    * check_scenario：ident/turn_ident 必须 CM_*、wait_ident 必须 SM_*；
    * 运行期三态：死了（死亡帧带 (x,y)）/打了没死（他人 SM_STRUCK 带伤害或目标格活动帧）/
      没刷出来（窗口内目标格零帧）——错误串各不相同。
    """
    import argparse as _argparse
    import time as _time
    import tempfile as _tempfile
    import shutil as _shutil

    checks = []
    self_xy = (330 | (330 << 16))
    tgt_xy = (330 | (331 << 16))          # 正下方一格 ⇒ Dir=4 (Down)

    # ① schema 正例与默认值
    plan = plan_step({"kill": {"target_xy": tgt_xy}}, 0, {"self_pos": self_xy})
    checks.append((plan["ident"] == CM_HIT and plan["turn_ident"] == CM_TURN
                   and plan["max_swings"] == 20 and plan["interval_ms"] == 1000
                   and plan["wait_idents"] == [SM_NOWDEATH, SM_DEATH]
                   and plan["tag"] == 4 and plan["recog"] == self_xy,
                   "kill 默认值：ident=3014/turn=3010/interval=1000/max=20/wait=[34,32]/tag=Down(4)"))
    plan2 = plan_step({"kill": {"target_xy": tgt_xy, "wait_ident": SM_NOWDEATH,
                                "max_swings": 5, "interval_ms": 350}},
                      0, {"self_pos": self_xy})
    checks.append((plan2["wait_idents"] == [SM_NOWDEATH] and plan2["max_swings"] == 5
                   and plan2["interval_ms"] == 350,
                   "kill 显式参数（wait_ident 单值归一成数组、max_swings/interval 可覆盖）"))

    # 八个方向
    ok_dirs = True
    for dxy, want in (((0, -1), 0), ((1, -1), 1), ((1, 0), 2), ((1, 1), 3),
                      ((0, 1), 4), ((-1, 1), 5), ((-1, 0), 6), ((-1, -1), 7)):
        tx = (330 + dxy[0]) | ((330 + dxy[1]) << 16)
        p = plan_step({"kill": {"target_xy": tx}}, 0, {"self_pos": self_xy})
        ok_dirs = ok_dirs and p["tag"] == want
    checks.append((ok_dirs, "kill 八向 Dir 映射与 Direction.cs 一致（0..7）"))

    # ② schema 反例
    bad_cases = [
        ({"kill": {}}, {}, "missing key"),
        ({"kill": {"target_xy": tgt_xy, "bogus": 1}}, {"self_pos": self_xy}, "unknown key"),
        ({"kill": {"target_xy": tgt_xy, "max_swings": 0}}, {"self_pos": self_xy},
         "out of range"),
        ({"kill": {"target_xy": tgt_xy, "max_swings": 101}}, {"self_pos": self_xy},
         "out of range"),
        ({"kill": {"target_xy": tgt_xy, "interval_ms": 349}}, {"self_pos": self_xy},
         "out of range"),
        ({"kill": {"target_xy": tgt_xy}}, {}, "self_pos"),
        ({"kill": {"target_xy": tgt_xy}, "timeout_ms": 5000}, {"self_pos": self_xy},
         "does not accept timeout_ms"),
        ({"kill": {"target_xy": (330 + 3) | (330 << 16)}}, {"self_pos": self_xy},
         "八向相邻"),
    ]
    bad_ok = True
    detail = ""
    for step, params, needle in bad_cases:
        try:
            plan_step(step, 0, params)
            bad_ok = False
            detail = "accepted %r" % (step,)
            break
        except ScenarioError as ex:
            if needle not in str(ex):
                bad_ok = False
                detail = "%s not in %s" % (needle, ex)
                break
    checks.append((bad_ok, "kill 坏例全拒（缺 target_xy/未知键/越界/缺 self_pos/非相邻）%s"
                   % ("" if bad_ok else detail)))

    # ③ check_scenario 方向校验
    msgs = load_message_constants()

    def check_kill(doc, params):
        plans, _ = expand_scenario(doc, params)
        check_scenario(doc, plans, params, msgs)

    good = {"name": "selftest_kill_good", "steps": [
        {"kill": {"target_xy": tgt_xy}}, {"wait_for": 32}]}
    try:
        check_kill(good, {"self_pos": self_xy})
        good_ok = True
    except ScenarioError:
        good_ok = False
    checks.append((good_ok, "check_scenario：合法 kill + wait_for(32) 通过"))
    bad_waits = []
    ident_err = ""
    for doc in (
            {"name": "selftest_kill_wait_cm", "steps": [
                {"kill": {"target_xy": tgt_xy, "wait_ident": CM_TURN}}]},
            {"name": "selftest_kill_ident_sm", "steps": [
                {"kill": {"target_xy": tgt_xy, "ident": SM_STRUCK}}]},
            # turn_ident 只由 R3b 校验（通用 R3 只看 kill 的 ident）——这条专钉 R3b
            {"name": "selftest_kill_turn_sm", "steps": [
                {"kill": {"target_xy": tgt_xy, "turn_ident": SM_STRUCK}}]},
    ):
        try:
            check_kill(doc, {"self_pos": self_xy})
            bad_waits.append("accepted %s" % doc["name"])
        except ScenarioError as ex:
            ident_err += str(ex)
            if "expected CM_*" not in str(ex) and "expected SM_*" not in str(ex):
                bad_waits.append("%s: unexpected %s" % (doc["name"], ex))
    # R3 的候选列表必须**动态**取自 SEND_KINDS（review `e9731a5e5` F3 第二半）：
    # 断言完整候选串出现，而不是只看「kill」这个词（它也会出现在 steps[0].kill 前缀里）。
    want_kinds = "/".join(sorted(SEND_KINDS))
    checks.append((not bad_waits and want_kinds in ident_err,
                   "check_scenario 拒 wait_ident=CM_* 与 ident=SM_*（%s；R3 候选串动态=%r）"
                   % ("；".join(bad_waits) or "三条都拒", want_kinds)))

    # ④ 运行期三态（假 socket：每次 sendall 触发一次脚本回帧）
    class _KSock(object):
        def __init__(self, replies):
            self.replies = list(replies)   # 每个元素：该次 sendall 后要推入的帧列表
            self.chunks = []
            self.sent = []

        def recv(self, n):
            if not self.chunks:
                raise socket.timeout()
            return self.chunks.pop(0)

        def sendall(self, data):
            self.sent.append(bytes(data))
            if self.replies:
                self.chunks.extend(self.replies.pop(0))

        def close(self):
            pass

    def mk(replies):
        tmpd = _tempfile.mkdtemp(prefix="mir2probe-kill-")
        args = _argparse.Namespace(out=tmpd, no_auto_handshake=True, timeout_ms=800,
                                   account="ua", char_name=None)
        run = Run(args)
        run.state["self_actor"] = 700
        conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn.phase = "gamegate"
        conn.sock = _KSock(replies)
        return run, conn, tmpd

    def struck(actor=800, dmg=9):
        return build_s2c_frame(actor, SM_STRUCK, 100, 200, dmg, b"")

    def death(ident=SM_NOWDEATH, x=330, y=331, actor=800):
        return build_s2c_frame(actor, ident, x, y, 4, b"")

    plan3 = plan_step({"kill": {"target_xy": tgt_xy, "max_swings": 6,
                                "interval_ms": 350}}, 0, {"self_pos": self_xy})
    # 第 1 次 sendall 是转身（不推帧），之后每击一帧；第 3 击附带死亡帧
    run, conn, tmpd = mk([[], [struck()], [struck()], [struck(), death()]])
    try:
        run.execute_step(conn, plan3)
        rec = run.steps[-1]
        checks.append((rec["kind"] == "kill" and rec["result"] == "dead"
                       and rec["swings"] == 3 and rec.get("matched_ident") == SM_NOWDEATH
                       and rec["direction"] == 4,
                       "kill 运行期：第 3 击收到 SM_NOWDEATH(34)@(330,331) ⇒ result=dead（swings=3）"))
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    run, conn, tmpd = mk([[struck()] for _ in range(8)])
    try:
        err = None
        try:
            run.execute_step(conn, plan3)
        except StepFailure as ex:
            err = str(ex)
        checks.append((err is not None and "target alive after 6 swing(s)" in err
                       and "SM_STRUCK(31)" in err,
                       "kill 运行期：有伤害帧但没死 ⇒ target alive after 6 swing(s)（含帧摘要）"))
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # F1（review `b0a7797b0`）：死亡帧的**坐标谓词**必须承重——同 ident 但在别的格子
    # 不能算击杀成功。变异「去掉 fr.param==tx and fr.tag==ty」时本条必须红。
    wrong = [[struck()] for _ in range(8)]
    wrong[3].append(death(x=331, y=331))
    run, conn, tmpd = mk(wrong)
    try:
        err = None
        try:
            run.execute_step(conn, plan3)
        except StepFailure as ex:
            err = str(ex)
        checks.append((err is not None and "target alive after 6 swing(s)" in err,
                       "kill 运行期：死亡帧在**别的格子**（331,331）不算成功 ⇒ target alive"
                       "（钉住坐标谓词）"))
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    run, conn, tmpd = mk([])
    try:
        err = None
        try:
            run.execute_step(conn, plan3)
        except StepFailure as ex:
            err = str(ex)
        checks.append((err is not None and "no target frames at (330,331)" in err,
                       "kill 运行期：目标格零帧 ⇒ no target frames（与 alive 错误串不同）"))
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # F2（review `b0a7797b0`）：转身/挥击的**tag=Dir 与 recog=自身坐标**必须被钉
    run, conn, tmpd = mk([[], [struck()], [struck()], [struck(), death()]])
    calls = []
    orig_send = conn.send

    def _rec_send(recog, ident, param=0, tag=0, series=0, body=b""):
        calls.append((recog, ident, param, tag, series))
        return orig_send(recog, ident, param, tag, series, body)

    conn.send = _rec_send
    try:
        run.execute_step(conn, plan3)
        checks.append((calls[:2] == [(self_xy, CM_TURN, 0, 4, 0),
                                     (self_xy, CM_HIT, 0, 4, 0)],
                       "kill 运行期：前两帧 = (自身坐标, CM_TURN, tag=4) 与 "
                       "(自身坐标, CM_HIT, tag=4)（钉住 recog 与朝向）"))
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # kill 属累计观察：只含 kill 的场景不应被「has no wait step」拒（review info）
    only_kill = {"name": "selftest_kill_only", "steps": [
        {"kill": {"target_xy": tgt_xy}}]}
    try:
        check_kill(only_kill, {"self_pos": self_xy})
        only_ok = True
    except ScenarioError:
        # review `ee452351` N1：任何拒绝都算失败（旧写法 "no wait step" not in msg 是恒真面）
        only_ok = False
    checks.append((only_ok, "check_scenario：只含 kill 的场景必须**不被拒**（任何 ScenarioError 都算红）"))

    # N2（review `ee452351`）：R2 的 no-send 文案必须有断言——只 wait 的场景，
    # 错误串里要出现完整候选（含 kill）。变异回旧硬编码串 ⇒ 红。
    only_wait = {"name": "selftest_r2_msg", "steps": [{"wait_for": SM_DEATH}]}
    r2_err = None
    try:
        check_kill(only_wait, {"self_pos": self_xy})
    except ScenarioError as ex:
        r2_err = str(ex)
    checks.append((r2_err is not None
                   and "/".join(sorted(SEND_KINDS)) in r2_err,
                   "R2 no-send 错误串点名完整候选（%r）"
                   % "/".join(sorted(SEND_KINDS))))

    for cond, msg in checks:
        assert cond, msg
    return "schema 正/反例 + 八向 + check 方向 3 例 + 运行期 dead/alive/no-target 3 态"


def _selftest_track_adjacency():
    """`track` 选靶：**只在八向相邻（cheb==1）的候选里取最近**（卡 `openmir2-probe-track-target-adjacency`）。

    背景（butch 真机轮实测）：旧实现「先选最近、再要求相邻」⇒ nearest 落在 4 格 / 2 格 / **玩家同格**
    时立刻 StepFailed，而鸡会走位，选它必然空打。
    """
    import argparse as _argparse
    import tempfile as _tempfile
    import shutil as _shutil
    import time as _time

    self_xy = (330 | (330 << 16))
    checks = []

    def turn_frame(actor, x, y, name="鸡"):
        body = encode_bytes(bytes(8)) + encode_text(name + "/255")
        return b"#" + encode_bytes(pack_header(actor, SM_TURN, x, y, 0)) + body + b"!"

    class _Sock(object):
        def __init__(self, chunks):
            self.chunks = list(chunks)
            self.sent = []

        def recv(self, n):
            if not self.chunks:
                raise socket.timeout()
            return self.chunks.pop(0)

        def sendall(self, data):
            self.sent.append(bytes(data))

        def close(self):
            pass

    class _TimedSock(object):
        """**定时交付**的假 socket：`items=[(at_ms, bytes)]`，到点才给。

        为什么不用预置帧：预置帧会在 `execute_step` 前被一次 `pump` 全消费 ⇒ 牙 b 根本进不到
        等待分支（reviewer-20 F1）。这里首帧立刻给、后续帧 250/300ms 才给，模拟「鸡走进邻格」。
        """

        def __init__(self, timed):
            self.items = sorted(timed, key=lambda it: it[0])
            self.sent = []                      # [(t_ms, bytes)]
            self.t0 = _time.time()

        def _now(self):
            return (_time.time() - self.t0) * 1000.0

        def recv(self, n):
            if self.items and self._now() >= self.items[0][0]:
                return self.items.pop(0)[1]
            raise socket.timeout()

        def sendall(self, data):
            self.sent.append((self._now(), bytes(data)))

        def close(self):
            pass

    def run_timed(timed):
        tmpd = _tempfile.mkdtemp(prefix="mir2probe-adj-")
        args = _argparse.Namespace(out=tmpd, no_auto_handshake=True, timeout_ms=200)
        run = Run(args)
        conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn.phase = "gamegate"
        conn.sock = _TimedSock(list(timed))
        return run, conn, tmpd


    def run_with(chunks):
        tmpd = _tempfile.mkdtemp(prefix="mir2probe-adj-")
        args = _argparse.Namespace(out=tmpd, no_auto_handshake=True, timeout_ms=200)
        run = Run(args)
        conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn.phase = "gamegate"
        conn.sock = _Sock(list(chunks))
        return run, conn, tmpd

    def kill_plan(max_retries=1, interval_ms=450):
        return plan_step({"kill": {"track": "nearest:鸡", "self_pos": self_xy,
                                   "max_swings": 2, "max_retries": max_retries,
                                   "interval_ms": interval_ms}}, 0, {})

    plan = kill_plan()

    # 牙 a/d：同格候选（cheb=0）**永不选中**，相邻候选（cheb=1）优先。
    run, conn, tmpd = run_with([turn_frame(700, 330, 330), turn_frame(701, 331, 331)])
    try:
        conn.pump(50)
        picked = run._pick_track_target(conn, plan)
        checks.append((picked is not None and picked["actor"] == 701
                       and picked["_cheb"] == 1,
                       "牙a 同格(700@330,330)与相邻(701@331,331)并存 ⇒ 选相邻的 701（旧 nearest 会选同格）"))
        run2, conn2, tmpd2 = run_with([turn_frame(700, 330, 330)])
        try:
            conn2.pump(50)
            none_row = run2._pick_track_target(conn2, kill_plan())
            checks.append((none_row is None,
                           "牙d 只有同格候选 ⇒ _pick_track_target 返回 None（cheb=0 不算相邻）"))
        finally:
            _shutil.rmtree(tmpd2, ignore_errors=True)
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 b（reviewer-20 F1）：**定时交付**——首帧「2 格外」立刻给、两只 SM_WALK 在 250/300ms 才给
    # （模拟鸡走进邻格）⇒ 应等待后出手，且**等待期一帧都不写**（只允许 TURN/HIT）。
    run, conn, tmpd = run_timed([
        (0, turn_frame(701, 332, 330)),
        (250, build_s2c_frame(701, SM_WALK, 331, 330, 0, b"")),
        (300, build_s2c_frame(701, SM_WALK, 331, 331, 0, b"")),
        # 死亡帧放在**首次 HIT 之后**（HIT 约 t≈950ms）⇒ 死亡发生在「等过一轮」的那次迭代里，
        # 成功记录带着 waited>=1；放更早会被 `seq > before` 排除、放更晚会落到下一轮（waited=0）。
        (1000, build_s2c_frame(701, SM_DEATH, 331, 331, 0, b"")),
    ])
    try:
        conn.pump(50)                      # 只拿到「2 格外」那一帧
        base = len(conn.sock.sent)
        err = None
        try:
            run.execute_step(conn, kill_plan(max_retries=3, interval_ms=450))
        except StepFailure as ex:
            err = str(ex)
        sent = conn.sock.sent[base:]
        first_t = sent[0][0] if sent else -1
        # 等待期零 write：每条发送都必须**逐字节等于** TURN 或 HIT 的期望帧（方向 = 走到 (331,331) 后的 Dir）
        d = DIRECTION_BY_DELTA[(1, 1)]
        turn_expect = build_c2s_frame(self_xy, CM_TURN, 0, d, 0, b"")
        hit_expect = build_c2s_frame(self_xy, CM_HIT, 0, d, 0, b"")
        only_turn_hit = bool(sent) and all(raw in (turn_expect, hit_expect)
                                           for _, raw in sent)
        # 阈值取**第二只 SM_WALK 的交付时刻**（300ms），并直接断言 step 记录里 `waited >= 1`
        # （reviewer-21 F6：旧阈值 200 抓不到「相邻目标在 wait 前就可用」——pump(450) 到窗口末才
        # 返回，帧提前到 100/120ms 时首个发送仍是 ~501ms，只靠 first_t 分辨不出；`waited` 才准。
        # 负例：帧提前到 30/40ms（落进 execute_step 前的 pump(50)）⇒ waited=0、first_t≈51ms ⇒ 本牙红。）
        rec_b = run.steps[-1] if run.steps else {}
        waited_b = rec_b.get("waited")
        # 卡 `openmir2-probe-dsl-track-adjacency-flake`：**不再用墙钟**（`first_t >= 300`）。
        # 满载时首个发送的时刻只增不减，但**「等过几轮」与「是否观察到『无相邻→相邻』的状态转移」**
        # 才是这条牙真正要钉的东西；它们是**事件计数**，与机器快慢无关。
        # **为什么连 `waited >= 1` 也不能要**：`pump(450)` 到窗口末才返回，帧在 250/300ms 落地时
        # 会在**同一次 pump** 里被读到 ⇒ 满载/快机器上 `waited`（以及相邻转移计数）天然可能是 0，
        # 而行为完全正确。真正该钉的是「**出手时目标就在八向相邻格**」，这由 `only_turn_hit`
        # （逐字节只发 TURN/HIT）与 `target_xy` 直接表达，与机器快慢无关。
        trans_b = rec_b.get("adjacent_transitions")
        checks.append((not (err is not None and "都不在八向相邻格" in err)
                       and len(sent) >= 2 and only_turn_hit
                       and rec_b.get("result") == "dead"
                       and rec_b.get("target_xy") == (331 | (331 << 16)),
                       "牙b 事件断言：等待期零 write（逐字节只发 TURN/HIT=%s，共 %d 帧）、"
                       "result=%r、target_xy=%r（出手时目标就在八向相邻格）；"
                       "step.waited=%r / adjacent_transitions=%r / 首个发送 t=%.0fms 仅作 info；err=%r"
                       % (only_turn_hit, len(sent), rec_b.get("result"), rec_b.get("target_xy"),
                          waited_b, trans_b, first_t, err)))
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 c：始终不相邻 ⇒ fail-closed，报错**列出坐标与距离**、step 结果 no-adjacent。
    run, conn, tmpd = run_with([turn_frame(701, 332, 330)])
    try:
        conn.pump(50)          # 先收首帧
        plan_c = kill_plan(max_retries=1, interval_ms=450)
        err = None
        try:
            run.execute_step(conn, plan_c)
        except StepFailure as ex:
            err = str(ex)
        rec = run.steps[-1] if run.steps else {}
        checks.append((err is not None and "都不在八向相邻格" in err
                       and "cheb=2" in err and "manhattan=2" in err and "(332,330)" in err
                       and rec.get("result") == "no-adjacent",
                       "牙c 始终不相邻 ⇒ fail-closed 且报错含坐标与 cheb 距离（%r）" % (err,)))
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    bad = [msg for ok, msg in checks if not ok]
    if bad:
        raise AssertionError("%d/%d 牙红：%s" % (len(bad), len(checks), "；".join(bad)))
    return checks


def _selftest_runtime_token():
    """运行期令牌 `@last_kill_actor` / `@last_kill_x` / `@last_kill_y` / `@last_kill_xy`
    （卡 `openmir2-probe-runtime-param-last-kill-xy`）。

    牙：
      a. kill 成功 ⇒ 四个令牌都有值，且后续 `send` 发出去的就是 recog=ActorId、param=X、tag=Y；
      b. kill 失败 ⇒ 引用令牌报错且**一帧不发**（不回落 0、不拿静态 params 顶替）；
      c. 未执行 kill ⇒ 同上；
      d. 令牌拼写错 ⇒ **加载期**拒并列出可用令牌；
      e. 死亡帧 param/tag 与击杀步目标格不一致 ⇒ 拒绝写（fail-closed，打印两值）。
    """
    import argparse as _argparse
    import tempfile as _tempfile
    import shutil as _shutil

    checks = []
    self_xy = (330 | (330 << 16))
    tgt_xy = (330 | (331 << 16))          # 正下方一格 ⇒ Dir=4

    class _TSock(object):
        def __init__(self, replies):
            self.replies = list(replies)
            self.chunks = []
            self.sent = []

        def recv(self, n):
            if not self.chunks:
                raise socket.timeout()
            return self.chunks.pop(0)

        def sendall(self, data):
            self.sent.append(bytes(data))
            if self.replies:
                self.chunks.extend(self.replies.pop(0))

        def close(self):
            pass

    def mk(replies):
        tmpd = _tempfile.mkdtemp(prefix="mir2probe-token-")
        args = _argparse.Namespace(out=tmpd, no_auto_handshake=True, timeout_ms=800,
                                   account="ua", char_name=None)
        run = Run(args)
        run.state["self_actor"] = 700
        conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn.phase = "gamegate"
        conn.sock = _TSock(replies)
        return run, conn, tmpd

    def struck(actor=800, dmg=9):
        return build_s2c_frame(actor, SM_STRUCK, 100, 200, dmg, b"")

    def death(ident=SM_NOWDEATH, x=330, y=331, actor=800):
        return build_s2c_frame(actor, ident, x, y, 4, b"")

    kill_plan = plan_step({"kill": {"target_xy": tgt_xy, "max_swings": 6,
                                    "interval_ms": 350}}, 0, {"self_pos": self_xy})
    # 用**四个令牌**拼 `CM_BUTCH`（Recog=charId、Param=X、Tag=Y）——这正是真机轮踩到的字段映射。
    butch_plan = plan_step({"send": {"ident": 1007, "recog": "@last_kill_actor",
                                     "param": "@last_kill_x", "tag": "@last_kill_y"}}, 1,
                           {"self_pos": self_xy})

    # a) kill 成功 ⇒ 令牌取到尸体格，后续 send 的 recog 就是它
    run, conn, tmpd = mk([[], [struck()], [struck()], [struck(), death()]])
    try:
        run.execute_step(conn, kill_plan)
        before = len(conn.sock.sent)
        run.execute_step(conn, butch_plan)
        sent = run.steps[-1]
        checks.append((run.state.get("last_kill_xy") == tgt_xy
                       and run.state.get("last_kill_x") == 330
                       and run.state.get("last_kill_y") == 331
                       and run.state.get("last_kill_actor") == 800
                       and sent["recog"] == 800 and sent["param"] == 330
                       and sent["tag"] == 331
                       and len(conn.sock.sent) == before + 1,
                       "牙a kill 成功 ⇒ 四个令牌都有值；send 发出 recog=actor(800)/param=330/"
                       "tag=331（%r / %r）" % (run.state.get("last_kill_actor"), sent)))
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # b) kill 失败（打了没死）⇒ 引用令牌报错且一帧不发
    run, conn, tmpd = mk([[struck()] for _ in range(8)])
    try:
        try:
            run.execute_step(conn, kill_plan)
        except StepFailure:
            pass
        before = len(conn.sock.sent)
        err = None
        try:
            run.execute_step(conn, butch_plan)
        except ScenarioError as ex:
            err = str(ex)
        checks.append((err is not None and "@last_kill_xy" in err
                       and "尚未成功执行" in err and len(conn.sock.sent) == before
                       and "last_kill_xy" not in run.state,
                       "牙b kill 失败 ⇒ 引用令牌 ScenarioError 且**一帧不发**（sent 不变、state 无值）"))
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # c) 未执行 kill ⇒ 同上
    run, conn, tmpd = mk([])
    try:
        err = None
        try:
            run.execute_step(conn, butch_plan)
        except ScenarioError as ex:
            err = str(ex)
        checks.append((err is not None and "@last_kill_xy" in err
                       and len(conn.sock.sent) == 0,
                       "牙c 未执行 kill ⇒ 引用令牌 ScenarioError 且零发送"))
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # d) 拼写错 ⇒ 加载期拒并列出可用令牌
    err = None
    try:
        plan_step({"send": {"ident": 1007, "recog": "@last_kill_bogus"}}, 0,
                  {"self_pos": self_xy})
    except ScenarioError as ex:
        err = str(ex)
    checks.append((err is not None and "未知运行期令牌" in err
                   and "@last_kill_xy" in err,
                   "牙d 令牌拼写错（@last_kill_bogus）⇒ 加载期拒并列出可用令牌（%r）" % (err,)))

    # e) 死亡帧坐标与目标格不一致 ⇒ 拒绝写（不猜）
    run, conn, tmpd = mk([[], [struck()], [struck()], [struck(), death(x=331, y=331)]])
    try:
        err2 = None
        try:
            run._write_last_kill_xy(conn, 0, tgt_xy,
                                    type("F", (), {"ident": SM_DEATH, "param": 331,
                                                   "tag": 331})(),
                                    {SM_NOWDEATH, SM_DEATH}, -1)
        except StepFailure as ex:
            err2 = str(ex)
        checks.append((err2 is not None and "对不上" in err2
                       and "331" in err2 and str(tgt_xy) in err2
                       and "last_kill_xy" not in run.state,
                       "牙e 死亡帧 param/tag 与目标格不一致 ⇒ 拒绝写并打印两值（不猜）"))
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)
    # 本套的 5 条**必须承重**：selftest harness 只看**异常**（返回值只当明细打印），
    # 所以套内自己把 False 聚合成 AssertionError —— 与 `_selftest_kill` 结尾的
    # `for cond, msg in checks: assert cond, msg` 同口径。
    # 牙 a/b/d（卡 `openmir2-probe-check-runtime-token`）：`check_scenario` 的变量引用检查
    # 必须放行运行期令牌（令牌名仍由 plan_step 校验），同时仍要拦真正未声明的参数。
    msgs = load_message_constants()

    def check_doc(doc):
        plans, _ = expand_scenario(doc, {})
        check_scenario(doc, plans, {}, msgs)

    tok_doc = {"name": "selftest_token_ok", "params": {"self_pos": self_xy},
               "steps": [{"kill": {"track": "nearest:鸡", "interval_ms": 1000}},
                         {"send": {"ident": 1007, "recog": "@last_kill_xy"}}]}
    try:
        check_doc(tok_doc)
        tok_err = None
    except ScenarioError as ex:
        tok_err = str(ex)
    checks.append((tok_err is None,
                   "牙CS-a check_scenario 放行运行期令牌 @last_kill_xy（%r）" % (tok_err,)))

    bad_doc = {"name": "selftest_token_bad", "params": {"self_pos": self_xy},
               "steps": [{"send": {"ident": 1007, "recog": "no_such_param"}}]}
    try:
        check_doc(bad_doc)
        bad_err = "accepted"
    except ScenarioError as ex:
        bad_err = str(ex)
    checks.append(("no_such_param" in bad_err,
                   "牙CS-b 未声明的普通 params 名仍被拦（%r）" % (bad_err,)))

    typo_doc = {"name": "selftest_token_typo", "params": {"self_pos": self_xy},
                "steps": [{"send": {"ident": 1007, "recog": "@last_kill_bogus"}},
                          {"wait_for": 637, "timeout_ms": 1000}]}
    try:
        check_doc(typo_doc)
        typo_err = "accepted"
    except ScenarioError as ex:
        typo_err = str(ex)
    checks.append(("未知运行期令牌" in typo_err and "@last_kill_xy" in typo_err,
                   "牙CS-d 拼错令牌 @last_kill_bogus 仍拒并列出可用令牌（%r）" % (typo_err,)))

    bad = [msg for ok, msg in checks if not ok]
    if bad:
        raise AssertionError("%d/%d 牙红：%s" % (len(bad), len(checks), "；".join(bad)))
    return checks


def _selftest_npc_discovery():
    """卡 openmir2-probe-npc-discovery：`click_npc` 的 name:/pos: 寻址（4 牙，构造级）。

    * schema：name:/pos: 展开成 `_npc_selector`（recog=None）；未知前缀/空名/坏坐标 ⇒
      ScenarioError；`check_scenario` 不把 name:/pos: 当 params 名（否则 R2 误报缺参）；
    * 运行期（合成 SM_TURN 出现帧，不连网、不占端口）：
      a. 同名两处 ⇒ StepFailure 且列出两处；b. 坐标格空 ⇒ StepFailure 且给邻近对象；
      c. 名字不存在 ⇒ StepFailure（**不回落 auto:last_turn**，且一帧都不发）；
      d. 唯一匹配 ⇒ 真的发出 `CM_CLICKNPC`，recog=该 actor id；
      另加同格多对象（pos 歧义）一例。
    """
    import argparse as _argparse
    import shutil as _shutil
    import tempfile as _tempfile

    def turn_frame(actor, x, y, name=None):
        """oracle 同形出现帧：'#' + Encode(12B 头) + Encode(8B CharDesc) [+ Encode("名/色")] + '!'。"""
        body = encode_bytes(bytes(8))            # Encode(8B CharDesc) = 11 字符
        if name is not None:
            body += encode_text(name + "/255")   # Encode("ShowName/Color")，两段各自编码
        return b"#" + encode_bytes(pack_header(actor, SM_TURN, x, y, 0)) + body + b"!"

    # ① schema 正例
    p_name = plan_step({"click_npc": "name:沙巴克城堡管理"}, 0, {})
    p_pos = plan_step({"click_npc": "pos:7,16"}, 0, {})
    assert p_name["_npc_selector"] == {"kind": "name", "value": "沙巴克城堡管理"}, p_name
    assert p_pos["_npc_selector"] == {"kind": "pos", "x": 7, "y": 16,
                                   "allow_any": False}, p_pos
    assert p_name["ident"] == CM_CLICKNPC and p_name["recog"] is None, p_name
    # ② schema 反例（fail-closed）
    bad = [({"click_npc": "name:"}, "必须跟 NPC 名"),
           ({"click_npc": "name:   "}, "必须跟 NPC 名"),
           ({"click_npc": "pos:7"}, "pos:<x>,<y>"),
           ({"click_npc": "pos:-1,2"}, "pos:<x>,<y>"),
           ({"click_npc": "pos:7,70000"}, "越界"),
           ({"click_npc": "auto:lastturn"}, "未知寻址写法"),
           ({"click_npc": "name:商人?allow_any=1"}, "allow_any` 只适用于 `pos:")]
    for step, needle in bad:
        err = None
        try:
            plan_step(step, 0, {})
        except ScenarioError as ex:
            err = str(ex)
        assert err is not None, "accepted bad click_npc: %r" % (step,)
        assert needle in err, (needle, err)
    # ③ check_scenario：name:/pos: 不是 params 名，不得报缺参
    messages = load_message_constants()
    doc = {"name": "selftest_npc_discovery", "steps": [
        {"click_npc": "name:沙巴克城堡管理"}, {"wait_for": 643},
        {"click_npc": "pos:7,16"}, {"wait_for": 643}]}
    plans, _ = expand_scenario(doc, {})
    check_scenario(doc, plans, None, messages)

    def run_with(frames):
        tmpd = _tempfile.mkdtemp(prefix="mir2probe-npc-")
        args = _argparse.Namespace(out=tmpd, no_auto_handshake=True, timeout_ms=200)
        run = Run(args)
        conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn.phase = "gamegate"
        conn.sock = _FakeSock(list(frames))
        conn.pump(100)
        return run, conn, tmpd

    def click(run, conn, spec):
        run.execute_step(conn, plan_step({"click_npc": spec}, 0, {}))

    # 牙 a：同名两处 ⇒ 红且列出两处
    run, conn, tmpd = run_with([turn_frame(101, 7, 16, "守卫"),
                                turn_frame(102, 9, 16, "守卫")])
    try:
        err = None
        try:
            click(run, conn, "name:守卫")
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "同名两处未被拒（会挑第一个）"
        assert "歧义" in err and "actor=101" in err and "actor=102" in err, err
        assert "(7,16)" in err and "(9,16)" in err, err
        assert conn.sock.sent == [], "歧义却发了帧：%r" % (conn.sock.sent,)
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 b：坐标格空 ⇒ 红且给出该格邻近可见对象
    run, conn, tmpd = run_with([turn_frame(201, 7, 16, "商人")])
    try:
        err = None
        try:
            click(run, conn, "pos:8,17")
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "空格坐标未被拒"
        assert "邻近" in err and "actor=201" in err, err
        assert conn.sock.sent == [], "空坐标却发了帧：%r" % (conn.sock.sent,)
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 c：名字不存在 ⇒ 红（**不许**静默回落到 auto:last_turn）
    run, conn, tmpd = run_with([turn_frame(201, 7, 16, "商人")])
    try:
        err = None
        try:
            click(run, conn, "name:不存在的NPC")
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "不存在的名字未被拒"
        assert "没有对象匹配" in err and "actor=201" in err, err
        assert "last_turn" not in err, err
        assert conn.sock.sent == [], "名字不存在却发了帧：%r" % (conn.sock.sent,)
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 d：唯一匹配 ⇒ 真的发出 CM_CLICKNPC，recog = 该 actor id
    run, conn, tmpd = run_with([turn_frame(301, 7, 16, "沙巴克城堡管理")])
    try:
        click(run, conn, "name:沙巴克城堡管理")
        assert len(conn.sock.sent) == 1, conn.sock.sent
        assert encode_bytes(pack_header(301, CM_CLICKNPC)) in conn.sock.sent[0], conn.sock.sent
        step = [x for x in run.steps if x.get("kind") == "click_npc"][-1]
        assert step["actor"] == 301 and step["name"] == "沙巴克城堡管理", step
        assert (step["x"], step["y"]) == (7, 16), step
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 另：pos 上多个对象 ⇒ 同样红（fail-closed，不挑「第一个」）
    run, conn, tmpd = run_with([turn_frame(401, 7, 16, "甲"),
                                turn_frame(402, 7, 16, "乙")])
    try:
        err = None
        try:
            click(run, conn, "pos:7,16")
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "同格多对象未被拒"
        assert "actor=401" in err and "actor=402" in err and "歧义" in err, err
        assert conn.sock.sent == [], "歧义却发了帧：%r" % (conn.sock.sent,)
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # ---- N2（卡 openmir2-probe-npc-addressing-followups）：pos: 的对象类别门 ----
    # 造一个「动过」的对象：先出现，再一条移动帧
    def moved_frame(actor, x, y):
        return build_s2c_frame(actor, SM_WALK, x, y, 0, b"")

    run, conn, tmpd = run_with([turn_frame(601, 7, 16, "野怪"),
                                moved_frame(601, 8, 16)])
    try:
        err = None
        try:
            click(run, conn, "pos:8,16")
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "活动对象被 pos: 直接命中（N2 未修）"
        assert "不是固定/静态形态" in err and "移动帧" in err, err
        assert "类别=活动" in err and "allow_any=1" in err, err
        assert conn.sock.sent == [], "活动对象却发了帧：%r" % (conn.sock.sent,)
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 逃生阀：显式 ?allow_any=1 才按坐标选中活动对象（默认关闭）
    run, conn, tmpd = run_with([turn_frame(601, 7, 16, "野怪"),
                                moved_frame(601, 8, 16)])
    try:
        click(run, conn, "pos:8,16?allow_any=1")
        assert len(conn.sock.sent) == 1, conn.sock.sent
        assert encode_bytes(pack_header(601, CM_CLICKNPC)) in conn.sock.sent[0], conn.sock.sent
        step = [x for x in run.steps if x.get("kind") == "click_npc"][-1]
        assert step["actor"] == 601 and step["selector"]["allow_any"] is True, step
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 「首见于初始快照之后」的对象同样不是静态：先执行一步钉住快照界，再让对象出现
    run, conn, tmpd = run_with([])
    try:
        run.execute_step(conn, plan_step({"sleep": 1}, 0, {}))
        assert "snapshot_end_seq" in run.state
        conn.sock.chunks.append(turn_frame(701, 7, 16, "后来刷的"))
        conn.pump(100)
        err = None
        try:
            click(run, conn, "pos:7,16")
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "晚于初始快照的对象被 pos: 命中"
        assert "不是固定/静态形态" in err and "晚于初始快照" in err, err
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # ---- N1：自身过滤的牙（name: 与 pos: 各一颗；去掉 self 过滤 ⇒ 变绿 ⇒ 必须红）----
    # 自身 actor=900 在 (7,16)、名字「守卫」；NPC=901 在 (9,16)、名字「商人」
    run, conn, tmpd = run_with([turn_frame(900, 7, 16, "守卫"),
                                turn_frame(901, 9, 16, "商人")])
    try:
        run.state["self_actor"] = 900
        err = None
        try:
            click(run, conn, "name:守卫")
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "把自己当成按名候选（N1 未修）"
        assert "actor=900" in err or "没有对象匹配" in err, err
        assert conn.sock.sent == [], "按名命中自己却发了帧：%r" % (conn.sock.sent,)
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    run, conn, tmpd = run_with([turn_frame(900, 7, 16, "守卫"),
                                turn_frame(901, 9, 16, "商人")])
    try:
        run.state["self_actor"] = 900
        err = None
        try:
            click(run, conn, "pos:7,16")
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "把自己当成按坐标候选（N1 pos: 未修）"
        assert "没有对象匹配" in err, err
        assert conn.sock.sent == [], "按坐标命中自己却发了帧：%r" % (conn.sock.sent,)
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # ---- N3：名字含 '/' 的边界 ----
    # 正确：名尾是 "GM/测试/255" ⇒ 名字 = "GM/测试"（按最后一个 '/' 切，且最后一段是颜色）
    run, conn, tmpd = run_with([turn_frame(801, 7, 16, "GM/测试")])
    try:
        click(run, conn, "name:GM/测试")
        step = [x for x in run.steps if x.get("kind") == "click_npc"][-1]
        assert step["actor"] == 801 and step["name"] == "GM/测试", step
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 名尾没有颜色段（"A/B"）⇒ `<无名>` + 原始名尾，不得被截断成 "A"
    run, conn, tmpd = run_with([])
    try:
        body = encode_bytes(bytes(8)) + encode_text("A/B")
        conn.sock.chunks.append(b"#" + encode_bytes(pack_header(802, SM_TURN, 7, 16, 0))
                                + body + b"!")
        conn.pump(100)
        err = None
        try:
            click(run, conn, "name:A")
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "无名尾被截断成前缀名（N3 未修）"
        assert "没有对象匹配" in err and "<无名>" in err and "原始名尾" in err, err
        assert conn.sock.sent == [], "把无名对象当成 A 却发了帧：%r" % (conn.sock.sent,)
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # ---- 静态判据的三颗**不可替代**牙（卡 openmir2-probe-npc-teeth）----
    # 牙 i：同格 SM_RUSH(6) —— 坐标没变，但**有移动帧** ⇒ 必须是「活动」（咬 `moves`）
    run, conn, tmpd = run_with([turn_frame(911, 7, 16, "怪"),
                                build_s2c_frame(911, SM_RUSH, 7, 16, 0, b"")])
    try:
        err = None
        try:
            click(run, conn, "pos:7,16")
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "同格 SM_RUSH 被判成静态（moves 判据失效）"
        assert "不是固定/静态形态" in err and "移动帧 1 条" in err, err
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 j：两条 SM_TURN 报不同坐标、**无移动帧** ⇒ 必须是「活动」（咬 `coords`）
    run, conn, tmpd = run_with([turn_frame(912, 7, 16, "怪"),
                                turn_frame(912, 8, 16, "怪")])
    try:
        err = None
        try:
            click(run, conn, "pos:8,16")
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "坐标变过仍被判成静态（coords 判据失效）"
        assert "不是固定/静态形态" in err and "坐标变过" in err, err
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 k：出现 → SM_DISAPPEAR → **再出现** ⇒ 再现后能命中（咬「再出现重加」）
    run, conn, tmpd = run_with([turn_frame(913, 7, 16, "商人"),
                                build_s2c_frame(913, SM_DISAPPEAR, 0, 0, 0, b""),
                                turn_frame(913, 7, 16, "商人")])
    try:
        click(run, conn, "name:商人")
        assert len(conn.sock.sent) == 1, conn.sock.sent
        assert encode_bytes(pack_header(913, CM_CLICKNPC)) in conn.sock.sent[0], conn.sock.sent
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # ---- 第 4 颗牙：消失后**再来移动帧**不得复活（卡 openmir2-probe-npc-doc-teeth-followups 的 F2）----
    # 正确行为：移动帧只更新「动过」证据，**不**清 disappeared；否则加一行 `cur["disappeared"] = False`
    # 到移动分支，作者 selftest 会全绿。
    run, conn, tmpd = run_with([turn_frame(921, 7, 16, "商人"),
                                build_s2c_frame(921, SM_DISAPPEAR, 0, 0, 0, b""),
                                build_s2c_frame(921, SM_WALK, 7, 16, 0, b"")])
    try:
        err = None
        try:
            click(run, conn, "name:商人")
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "消失后的一帧移动把对象复活了（移动分支不得清 disappeared）"
        assert conn.sock.sent == [], "对已消失对象发了帧：%r" % (conn.sock.sent,)
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # ---- SM_DISAPPEAR(30)：已消失对象不再是候选 ----
    run, conn, tmpd = run_with([turn_frame(901, 7, 16, "商人"),
                                build_s2c_frame(901, SM_DISAPPEAR, 0, 0, 0, b"")])
    try:
        err = None
        try:
            click(run, conn, "name:商人")
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "已消失对象仍被当成候选（DISAPPEAR 未剔除）"
        assert conn.sock.sent == [], "点已消失对象却发了帧：%r" % (conn.sock.sent,)
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    return ("name:/pos: schema 2 正 6 反；牙 a/b/c/d + 同格多对象；"
            "N2 活动对象/allow_any/晚于初始快照 3 例；N1 name:/pos: 自身过滤 2 例；"
            "N3 名含/与无名尾 2 例；DISAPPEAR 剔除 1 例；"
            "静态三颗独立牙（同格 SM_RUSH / 双 TURN 换格 / 消失再出现）+ name?allow_any 加载期拒")


def _selftest_kill_track():
    """卡 `openmir2-probe-kill-track-target`：kill 的寻靶模式（4 牙 + schema）。

    构造级（合成 SM_TURN/SM_WALK/SM_DISAPPEAR/死亡帧，不连网）：
      a. 目标 t0 在 A、t1 移到 B ⇒ 出手朝向是 **B**（若仍按首次出现格 A 出手必红）；
      b. 目标消失（SM_DISAPPEAR）⇒ 不空打、直接 StepFailure；
      c. 同名两只 ⇒ 选**最近**（断朝向/actor）；
      d. 复核次数用尽 ⇒ StepFailure 并带目标最后已知坐标与帧 seq（且一次 CM_HIT 都没发）。
    """
    import argparse as _argparse
    import shutil as _shutil
    import tempfile as _tempfile

    def turn_frame(actor, x, y, name=None):
        body = encode_bytes(bytes(8))
        if name is not None:
            body += encode_text(name + "/255")
        return b"#" + encode_bytes(pack_header(actor, SM_TURN, x, y, 0)) + body + b"!"

    def walk_frame(actor, x, y):
        return build_s2c_frame(actor, SM_WALK, x, y, 0, b"")

    self_xy = 330 | (330 << 16)

    # ① schema：track 与 target_xy 二选一；nearest/actor 两种写法；坏值加载期拒
    p1 = plan_step({"kill": {"track": "nearest:鸡", "self_pos": self_xy}}, 0, {})
    assert p1["track"] == {"kind": "nearest", "name": "鸡"}, p1
    assert p1["max_retries"] == 3 and p1["recog"] == self_xy, p1
    p2 = plan_step({"kill": {"track": "actor:701", "self_pos": self_xy}}, 0, {})
    assert p2["track"] == {"kind": "actor", "actor": 701}, p2
    bad = [({"kill": {"target_xy": self_xy, "track": "nearest:鸡", "self_pos": self_xy}}, "互斥"),
           ({"kill": {"track": "foo:1", "self_pos": self_xy}}, "只认 nearest"),
           ({"kill": {"track": "nearest:", "self_pos": self_xy}}, "必须跟名字"),
           ({"kill": {"track": "nearest:鸡", "max_retries": 99, "self_pos": self_xy}}, "max_retries")]
    for step, needle in bad:
        err = None
        try:
            plan_step(step, 0, {})
        except ScenarioError as ex:
            err = str(ex)
        assert err is not None, "accepted bad kill track: %r" % (step,)
        assert needle in err, (needle, err)

    def run_with(chunks):
        tmpd = _tempfile.mkdtemp(prefix="mir2probe-kt-")
        args = _argparse.Namespace(out=tmpd, no_auto_handshake=True, timeout_ms=200)
        run = Run(args)
        conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn.phase = "gamegate"
        conn.sock = _FakeSock(list(chunks))
        conn.pump(100)
        return run, conn, tmpd

    def kill_plan(max_swings=1, max_retries=3):
        return plan_step({"kill": {"track": "nearest:鸡", "self_pos": self_xy,
                                   "max_swings": max_swings, "max_retries": max_retries,
                                   "interval_ms": 450}}, 0, {})

    # 牙 a：t0 在 A=(331,330)、t1 走到 B=(330,331) ⇒ 出手朝向必须是 B 的 Dir(4)
    run, conn, tmpd = run_with([turn_frame(701, 331, 330, "鸡"), walk_frame(701, 330, 331)])
    try:
        err = None
        try:
            run.execute_step(conn, kill_plan())
        except StepFailure as ex:
            err = str(ex)
        assert err is not None and "alive" in err, err
        turns = [x for x in run.steps if x.get("kind") == "send" and x.get("ident") == CM_TURN]
        swings = [x for x in run.steps if x.get("kind") == "send" and x.get("ident") == CM_HIT]
        assert turns and turns[-1]["tag"] == 4, turns
        assert swings and swings[-1]["tag"] == 4, swings
        assert all(x["tag"] != 2 for x in turns), turns   # 绝不按首次出现格 A 出手
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 b：目标消失 ⇒ 不空打、直接报错
    run, conn, tmpd = run_with([turn_frame(701, 331, 330, "鸡"),
                                build_s2c_frame(701, SM_DISAPPEAR, 0, 0, 0, b"")])
    try:
        err = None
        try:
            run.execute_step(conn, kill_plan())
        except StepFailure as ex:
            err = str(ex)
        assert err is not None and "目标已消失/死亡" in err, err
        assert conn.sock.sent == [], "目标已消失却发了帧：%r" % (conn.sock.sent,)
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 c：同名两只 ⇒ 选最近（701 在 (331,330) 距离 1；702 在 (329,329) 距离 2）
    run, conn, tmpd = run_with([turn_frame(701, 331, 330, "鸡"),
                                turn_frame(702, 329, 329, "鸡")])
    try:
        err = None
        try:
            run.execute_step(conn, kill_plan())
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "同名两只却成功（不应有死亡帧）"
        turns = [x for x in run.steps if x.get("kind") == "send" and x.get("ident") == CM_TURN]
        swings = [x for x in run.steps if x.get("kind") == "send" and x.get("ident") == CM_HIT]
        assert turns and turns[-1]["tag"] == 2, turns     # 最近的是 701(331,330) ⇒ Dir=2
        assert swings and swings[-1]["tag"] == 2, swings
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 d：出手前复核永远失败 ⇒ 用尽 max_retries，报最后已知坐标 + seq，且一次 CM_HIT 都没发
    run, conn, tmpd = run_with([turn_frame(701, 331, 330, "鸡")])
    try:
        cells = [(331, 330), (330, 331)]
        calls = {"n": 0}

        def fake_pick(conn_, plan_):
            rows, _order = scan_actors(conn_.frames, run.state.get("self_actor"))
            row = dict(rows[701])
            row["x"], row["y"] = cells[calls["n"] % 2]
            calls["n"] += 1
            return row

        run._pick_track_target = fake_pick
        err = None
        try:
            run.execute_step(conn, kill_plan(max_retries=1))
        except StepFailure as ex:
            err = str(ex)
        assert err is not None and "复核" in err and "max_retries=1" in err, err
        assert "(330,331)" in err and "seq=" in err, err
        hit_header = encode_bytes(pack_header(self_xy, CM_HIT))
        assert all(hit_header not in x for x in conn.sock.sent), "复核未过却发了 CM_HIT"
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 e：两只**等距**同名 ⇒ 必须稳定按 actor id 决胜（帧序换了也选同一只）
    run, conn, tmpd = run_with([turn_frame(702, 329, 330, "鸡"),
                                turn_frame(701, 331, 330, "鸡")])
    try:
        err = None
        try:
            run.execute_step(conn, kill_plan())
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "等距两只却成功（不应有死亡帧）"
        turns = [x for x in run.steps if x.get("kind") == "send" and x.get("ident") == CM_TURN]
        assert turns and turns[-1]["tag"] == 2, turns   # 701 在 (331,330) ⇒ Dir=2（actor id 决胜）
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 f：目标**只发死亡帧**（无 DISAPPEAR） ⇒ 不得再被选中、不得空打
    run, conn, tmpd = run_with([turn_frame(701, 331, 330, "鸡"),
                                build_s2c_frame(701, SM_NOWDEATH, 331, 330, 0, b"")])
    try:
        err = None
        try:
            run.execute_step(conn, kill_plan())
        except StepFailure as ex:
            err = str(ex)
        assert err is not None and "目标已消失/死亡" in err, err
        assert "[已死]" in err, err
        assert conn.sock.sent == [], "目标已死却发了帧：%r" % (conn.sock.sent,)
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 g：差一语义——max_retries=1 允许**一次**重算；只走开一次后稳定 ⇒ 应继续出手（alive），
    # 而不是在第一次复核失败就报「复核用尽」（`>` 改 `>=` 会红）
    run, conn, tmpd = run_with([turn_frame(701, 331, 330, "鸡")])
    try:
        cells = [(331, 330), (330, 331)]
        calls = {"n": 0}

        def one_hop(conn_, plan_):
            rows, _order = scan_actors(conn_.frames, run.state.get("self_actor"))
            row = dict(rows[701])
            row["x"], row["y"] = cells[0] if calls["n"] == 0 else cells[1]
            calls["n"] += 1
            return row

        run._pick_track_target = one_hop
        err = None
        try:
            run.execute_step(conn, kill_plan(max_retries=1))
        except StepFailure as ex:
            err = str(ex)
        assert err is not None and "alive" in err, err
        assert "复核失败" not in err, err   # 允许 1 次重算 ⇒ 不应报复核用尽
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 h（T7）：**距离优先于 actor**——近者 702、远者 701 ⇒ 必须选近的 702（tag=2）
    run, conn, tmpd = run_with([turn_frame(701, 329, 329, "鸡"),   # 远：距离 2
                                turn_frame(702, 331, 330, "鸡")])  # 近：距离 1
    try:
        err = None
        try:
            run.execute_step(conn, kill_plan())
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "两只却成功（不应有死亡帧）"
        turns = [x for x in run.steps if x.get("kind") == "send" and x.get("ident") == CM_TURN]
        assert turns and turns[-1]["tag"] == 2, turns   # 近者 702 在 (331,330) ⇒ Dir=2
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 i（T8）：成功路径——发 CM_HIT 后注入死亡帧 ⇒ result=dead 且不再重算
    run, conn, tmpd = run_with([turn_frame(701, 331, 330, "鸡")])
    try:
        orig_send = conn.send
        injected = {"n": 0}

        def hooked(recog, ident, param=0, tag=0, series=0, body=b""):
            raw = orig_send(recog, ident, param, tag, series, body)
            if ident == CM_HIT:
                injected["n"] += 1
                conn.sock.chunks.append(build_s2c_frame(701, SM_NOWDEATH, 331, 330, 0, b""))
            return raw

        conn.send = hooked
        run.execute_step(conn, kill_plan(max_swings=5))
        rec = [x for x in run.steps if x.get("kind") == "kill"][-1]
        assert rec.get("result") == "dead", rec
        assert rec.get("swings") == 1, rec
        assert injected["n"] == 1, injected
        assert rec.get("retries") == 0, rec
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 j：track 模式的 interval_ms 下限（有效间隔 = 2×interval ≥ HitIntervalTime 850）
    err = None
    try:
        plan_step({"kill": {"track": "nearest:鸡", "self_pos": self_xy,
                            "interval_ms": 350}}, 0, {})
    except ScenarioError as ex:
        err = str(ex)
    assert err is not None and "interval_ms ≥ 450" in err, err
    ok_plan = plan_step({"kill": {"track": "nearest:鸡", "self_pos": self_xy,
                                  "interval_ms": 450}}, 0, {})
    assert ok_plan["interval_ms"] == 450, ok_plan
    old_mode = plan_step({"kill": {"target_xy": self_xy | (1 << 16), "self_pos": self_xy,
                                   "interval_ms": 350}}, 0, {})
    assert old_mode["interval_ms"] == 350, old_mode   # 旧固定格模式不受影响

    # 牙 k（卡 openmir2-probe-nearest-name-normalization）：delphi 展示名的**尾随反斜杠**只在
    # 比较侧归一。现网 `[String] HumanShowName=%chrname\%guildname\%dearname` 在无行会/无
    # 配偶时展开成 `名` + 尾随 `\`（真机实测 3 个），帧里原样保留；场景写干净名也必须命中。
    def kill_plan_named(name, max_swings=1):
        return plan_step({"kill": {"track": "nearest:" + name, "self_pos": self_xy,
                                   "max_swings": max_swings, "interval_ms": 450}}, 0, {})
    slash3 = "\\" * 3   # 三个字面反斜杠
    run, conn, tmpd = run_with([turn_frame(701, 331, 330, "loadbot10" + slash3)])
    try:
        err = None
        try:
            run.execute_step(conn, kill_plan_named("loadbot10"))
        except StepFailure as ex:
            err = str(ex)
        assert err is not None and "alive" in err, err   # 命中并出手，只是没有死亡帧
        swings = [x for x in run.steps if x.get("kind") == "send" and x.get("ident") == CM_HIT]
        assert swings and swings[-1]["tag"] == 2, swings   # (331,330) 在自身 (330,330) 正东
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)
    # 反方向：帧里是干净名、选择器带尾随反斜杠 ⇒ 同样命中（两侧都归一）
    run, conn, tmpd = run_with([turn_frame(701, 331, 330, "loadbot10")])
    try:
        err = None
        try:
            run.execute_step(conn, kill_plan_named("loadbot10" + slash3))
        except StepFailure as ex:
            err = str(ex)
        assert err is not None and "alive" in err, err
        swings = [x for x in run.steps if x.get("kind") == "send" and x.get("ident") == CM_HIT]
        assert swings and swings[-1]["tag"] == 2, swings
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 l：归一**不是**前缀/子串匹配——`loadbot1` 不得命中 `loadbot10` / `loadbot11`
    run, conn, tmpd = run_with([turn_frame(701, 331, 330, "loadbot10"),
                                turn_frame(702, 330, 331, "loadbot11")])
    try:
        err = None
        try:
            run.execute_step(conn, kill_plan_named("loadbot1"))
        except StepFailure as ex:
            err = str(ex)
        assert err is not None and "目标已消失/死亡" in err, err
        hit_header = encode_bytes(pack_header(self_xy, CM_HIT))
        assert all(hit_header not in x for x in conn.sock.sent), "前缀名误配却发了 CM_HIT"
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    return ("schema 4 反 + 牙 a(打新格)/b(消失不空打 + [已死] 标注)/c(同名选最近)/d(复核用尽带坐标)；"
            "e(等距按 actor 决胜)/f(只发死亡帧不空打)/g(max_retries 差一语义)/"
            "h(距离优先于 actor)/i(成功路径 result=dead 不重算)/j(track interval 下限)/"
            "k(delphi 尾随反斜杠两侧归一)/l(前缀名不误配)")


def _selftest_discovery_addressing():
    """卡 `openmir2-discovery-deterministic-addressing`：discovery 的确定性寻址（4 牙，构造级）。

    a. `npc_click_king.json`（`name:比奇国王`）在目标格有固定 NPC 时**不发任何等待帧**直接点；
    b. 目标不存在 ⇒ fail-closed 点名，**不静默回落到 `auto:last_turn`**；
    c. `auto:last_turn` 通用路径仍可跑（inline 场景；不再依赖 `npc_click_auto` 文件）；
    d. `npc_click_auto.json` 已换成 merchant-aware 选靶（`auto:merchant`），643 等待保留。
    """
    import argparse as _argparse
    import shutil as _shutil
    import tempfile as _tempfile

    def turn_frame(actor, x, y, name=None):
        body = encode_bytes(bytes(8))
        if name is not None:
            body += encode_text(name + "/255")
        return b"#" + encode_bytes(pack_header(actor, SM_TURN, x, y, 0)) + body + b"!"

    def say_frame(actor):
        return build_s2c_frame(actor, SM_MERCHANTSAY, 0, 0, 0, b"")

    class _ClickGatedSock(_FakeSock):
        """sendall 之后才放出 `after_send` 块（模拟「点击后才到的应答帧」）。"""

        def __init__(self, chunks, after_send):
            super().__init__(chunks)
            self._after_send = list(after_send or [])

        def sendall(self, data):
            super().sendall(data)
            if self._after_send:
                self.chunks.extend(self._after_send)
                self._after_send = []

    def run_doc(path, chunks, late=(), after_send=()):
        with open(path, "r", encoding="utf-8") as fh:
            doc = json.load(fh)
        plans, _ = expand_scenario(doc, {})
        tmpd = _tempfile.mkdtemp(prefix="mir2probe-disc-")
        run = Run(_argparse.Namespace(out=tmpd, no_auto_handshake=True, timeout_ms=200))
        conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn.phase = "gamegate"
        conn.sock = _ClickGatedSock(list(chunks), after_send)
        conn.pump(100)
        conn.sock.chunks.extend(late)   # 点击**之前**就排队的帧（wait_for 只认 after 之后的帧）
        return run, conn, tmpd, plans

    king_path = os.path.join("tools", "probe", "scenarios", "npc_click_king.json")
    auto_path = os.path.join("tools", "probe", "scenarios", "npc_click_auto.json")

    # 牙 a：固定 NPC 在场 ⇒ 直接点，**零等待帧**
    run, conn, tmpd, plans = run_doc(king_path, [turn_frame(500, 29, 32, "比奇国王")],
                                     late=[say_frame(500)])
    try:
        for plan in plans:
            run.execute_step(conn, plan)
        assert len(conn.sock.sent) == 1, conn.sock.sent
        assert encode_bytes(pack_header(500, CM_CLICKNPC)) in conn.sock.sent[0], conn.sock.sent
        turn_header = encode_bytes(pack_header(29 | (32 << 16), CM_TURN))
        assert all(turn_header not in x for x in conn.sock.sent), "discovery 发了 CM_TURN（应零等待）"
        kinds = [x.get("kind") for x in run.steps]
        assert "send" in kinds, kinds
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 b：目标不存在（但另有别的可见对象）⇒ fail-closed，且**不回落**到别的对象/auto:last_turn
    run, conn, tmpd, plans = run_doc(king_path, [turn_frame(600, 10, 10, "商人")])
    try:
        err = None
        try:
            for plan in plans:
                run.execute_step(conn, plan)
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "无目标时没有失败"
        assert "没有对象匹配" in err, err
        assert "auto" not in err, err
        assert conn.sock.sent == [], "无目标却发了帧：%r" % (conn.sock.sent,)
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 c：`auto:last_turn` 语义收窄（卡 openmir2-probe-clicknpc-merchantsay-timeout）——
    # 发送前必须有地图 + 商人表；无 SM_NEWMAP ⇒ fail-closed、零 C2S。商人正例见
    # `dsl-last-turn-guard`（本函数只咬「没地图不许猜」这一面）。
    inline = {"name": "selftest_last_turn",
              "steps": [{"click_npc": "auto:last_turn"}]}
    tmpd = _tempfile.mkdtemp(prefix="mir2probe-disc-")
    run = Run(_argparse.Namespace(out=tmpd, no_auto_handshake=True, timeout_ms=200))
    conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
    conn.phase = "gamegate"
    conn.sock = _FakeSock([turn_frame(701, 10, 10, "商人")])
    conn.pump(100)
    try:
        err = None
        try:
            for plan in expand_scenario(inline, {})[0]:
                run.execute_step(conn, plan)
        except StepFailure as ex:
            err = str(ex)
        assert err is not None and "需要当前地图" in err, err
        assert conn.sock.sent == [], "无地图时 auto:last_turn 仍发了帧：%r" % (conn.sock.sent,)
    finally:
        _shutil.rmtree(tmpd, ignore_errors=True)

    # 牙 d：npc_click_auto.json 已换成 merchant-aware 选靶，643 等待保留
    with open(auto_path, "r", encoding="utf-8") as fh:
        auto_doc = json.load(fh)
    assert auto_doc["steps"][0].get("click_npc") == "auto:merchant", auto_doc["steps"][0]
    assert auto_doc["steps"][1]["wait_for"] == [643, 100], auto_doc["steps"][1]

    return ("牙 a(king 零等待直接点)/b(无目标 fail-closed 不回落)/c(auto:last_turn 无地图 fail-closed)/"
            "d(npc_click_auto=auto:merchant 且 643 等待保留)")


def _selftest_relogin():
    """`relogin` 步（卡 `openmir2-softclose-reconnect-scenario`）：形状 + 语义牙（不连网）。

    * 默认值：`settle_ms`=1500、**`assert_same_actor` 默认 true**（前提断言默认开）；
    * 硬牙①：`assert_same_actor` 非 bool / `settle_ms` 越界 / 未知键 ⇒ ScenarioError；
    * 硬牙②：`relogin` 嵌进 `repeat` ⇒ ScenarioError（它换连接，嵌套语义含混）；
    * 硬牙③（check_scenario R7）：最后一个 `relogin` **之后没有等待步** ⇒ ScenarioError
      —— 否则第二段的帧面没有任何人收，「重连后的出现帧」这条证据是空的（假绿）；
    * 真实场景 `scenarios/softclose_relogin.json` 必须过与 `--check-scenario` 同一条链。
    """
    import tempfile
    import shutil

    def scn(steps):
        return {
            "name": "relogin-probe",
            "placement": {"map": "3", "x": 320, "y": 328},
            "params": {"walk_xy": 21496129},
            "steps": steps,
        }

    seg1 = {"wait_idents": {"idents": [41], "recog_is": "self"}, "timeout_ms": 1000}
    walk = {"send": {"ident": 3011, "recog": "walk_xy", "param": 0}}
    rel = {"relogin": {"settle_ms": 7}}
    seg2 = {"wait_for": {"idents": [41], "recog_is": "self"}, "timeout_ms": 1000}

    good = scn([seg1, walk, rel, seg2])
    plans, _ = expand_scenario(good)
    check_scenario(good, plans)
    rp = [x for x in plans if x["kind"] == "relogin"]
    assert len(rp) == 1 and rp[0]["settle_ms"] == 7, rp
    assert rp[0]["assert_same_actor"] is True, rp

    # 默认值
    dflt = plan_step({"relogin": {}}, 0, {})
    assert (dflt["settle_ms"], dflt["assert_same_actor"]) == (1500, True), dflt

    # 硬牙①：形状 fail-closed
    for bad, why in (
        ({"relogin": {"assert_same_actor": 1}}, "assert_same_actor 非 bool"),
        ({"relogin": {"settle_ms": -1}}, "settle_ms 负数"),
        ({"relogin": {"typo": 1}}, "未知键"),
    ):
        try:
            plan_step(bad, 0, {})
        except ScenarioError:
            pass
        else:
            raise AssertionError("应拒绝：%s" % why)

    # 硬牙②：嵌套
    try:
        plan_step({"repeat": {"times": 2, "steps": [{"relogin": {}}]}}, 0, {})
    except ScenarioError:
        pass
    else:
        raise AssertionError("relogin 嵌进 repeat 必须拒绝")

    # 硬牙③：R7
    no_wait = scn([seg1, walk, rel])
    try:
        pl, _ = expand_scenario(no_wait)
        check_scenario(no_wait, pl)
    except ScenarioError:
        pass
    else:
        raise AssertionError("R7 失效：最后一个 relogin 之后没有等待步仍放行")

    # 硬牙④（运行期，假连接 + 替换三条链函数）：**前提断言真的会红**。
    # 红的是「id 变了」这条断言本身：同一组输入把 assert_same_actor 显式关掉 ⇒ 不红。
    # 注意：本函数体内**不得直接赋值**这三个名字（Python 会判定为局部变量）⇒ 一律走 globals()。
    real = (globals()["do_login_gate"], globals()["do_select_char"],
            globals()["do_enter_world"])
    tmpd = tempfile.mkdtemp(prefix="mir2probe-relogin-")

    class _FakeConn:
        def __init__(self, phase):
            self.phase = phase
            self.label = "gamegate"
            self.closed = False

        def close(self):
            self.closed = True

    def fake_login(run, args, phase="login"):
        return _FakeConn(phase), ("127.0.0.1", 1), {"session": 1}

    def fake_select(run, args, addr, session, plans=None, phase="selgate"):
        return _FakeConn(phase), "winplay0", ("127.0.0.1", 2)

    def fake_enter(run, args, addr, char_name, session, phase="gamegate"):
        run.state["self_actor"] = fake_enter.actor
        run.chain["world_entered"] = {"actor_id": fake_enter.actor,
                                      "x": 321, "y": 328}
        c = _FakeConn(phase)
        run.conns.append(c)
        return c

    def mkrun(name):
        d = os.path.join(tmpd, name)
        os.makedirs(d, exist_ok=True)
        run = Run(argparse.Namespace(out=d, timeout_ms=1000))
        run.state["self_actor"] = 7
        run.chain["world_entered"] = {"actor_id": 7}
        return run

    globals()["do_login_gate"] = fake_login
    globals()["do_select_char"] = fake_select
    globals()["do_enter_world"] = fake_enter
    try:
        plan_on = plan_step({"relogin": {"settle_ms": 0}}, 0, {})
        plan_off = plan_step({"relogin": {"settle_ms": 0, "assert_same_actor": False}}, 0, {})

        # ① 同 id ⇒ 通过，第二段 phase=gamegate2，segment 落账
        fake_enter.actor = 7
        run = mkrun("same")
        gg = run.relogin(_FakeConn("gamegate"), plan_on)
        assert gg.phase == "gamegate2", gg.phase
        rec = run.steps[-1]
        assert rec["kind"] == "relogin" and rec["same_actor"] is True, rec
        assert run.chain["segments"][-1]["new_actor"] == 7, run.chain["segments"]
        run.recorder.close()

        # ② id 变了 ⇒ StepFailure（前提不成立必须显式红）
        fake_enter.actor = 8
        run = mkrun("diff")
        err = None
        try:
            run.relogin(_FakeConn("gamegate"), plan_on)
        except StepFailure as ex:
            err = str(ex)
        assert err is not None, "前提断言失效：ActorId 变了仍放行（判据会恒真 = 假绿）"
        assert "ActorId 变了" in err and "假绿" in err, err
        run.recorder.close()

        # ③ 同一组输入 + 显式关断言 ⇒ 不红（红的是断言本身，不是别的路径）
        run = mkrun("off")
        gg3 = run.relogin(_FakeConn("gamegate"), plan_off)
        assert run.steps[-1]["same_actor"] is False and gg3.phase == "gamegate2"
        run.recorder.close()
    finally:
        (globals()["do_login_gate"], globals()["do_select_char"],
         globals()["do_enter_world"]) = real
        shutil.rmtree(tmpd, ignore_errors=True)

    # 真实场景文件必须自洽
    data = load_scenario(os.path.join(SCENARIO_DIR, "softclose_relogin.json"))
    pl, _ = expand_scenario(data)
    check_scenario(data, pl)
    kinds = [x["kind"] for x in pl]
    assert "relogin" in kinds, kinds
    assert kinds.index("relogin") < len(kinds) - 0 and any(
        k in ("wait_for", "wait_idents", "wait_frames") for k in kinds[kinds.index("relogin") + 1:]), kinds
    return "默认断言开 / 3 形状牙 / 嵌套牙 / R7 牙 / 运行期前提断言(同id绿·异id红·关断言不红) / 场景文件自洽"


def _selftest_ack_wait():
    """A2 牙（卡 openmir2-move-walk-waitfor-bug）：真实回执 `+GD/` 才可匹配。

    ① 含 `+GD/` ack ⇒ 谓词命中；② **删掉 ack、只塞随机 `SM_TURN(10)` ⇒ 必须超时**
    （证明不再靠随机帧蒙对，这是本卡的核心牙）；③ 文本不匹配（`+FL/`）⇒ 不命中；
    ④ `frame_class` 单独可用；⑤ 加载期与 `check_scenario`：谓词形状合法、空 wait fail-closed。
    """
    import shutil
    import tempfile
    tmp = tempfile.mkdtemp(prefix="mir2probe-ackwait-")
    try:
        args = argparse.Namespace(out=tmp, no_auto_handshake=True, timeout_ms=8000)
        run = Run(args)

        def feed(chunks):
            conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
            conn.phase = "gamegate"
            conn.sock = _FakeSock(chunks)
            conn.pump(100)
            return conn

        ack = b"#+GD/731376687!"
        conn = feed([ack, build_s2c_frame(119, SM_TURN, 0, 0, 0, b"")])
        assert conn.frames[0][1].frame_class == "server_ack_time", conn.frames[0][1].frame_class
        pred = compile_frame_predicate({"frame_class": "server_ack_time",
                                        "body_text_contains": "+GD/"})
        got = conn.wait_for(None, 30, 0, predicate=pred)
        assert got is not None and got[1].body.startswith(b"+GD/"), got

        conn2 = feed([build_s2c_frame(119, SM_TURN, 0, 0, 0, b"")])
        got = conn2.wait_for(None, 5, 0, predicate=pred)
        assert got is None, got
        got = conn.wait_for(None, 5, 0,
                            predicate=compile_frame_predicate({"body_text_contains": "+FL/"}))
        assert got is None, got
        got = conn.wait_for(None, 30, 0,
                            predicate=compile_frame_predicate({"frame_class": "server_ack_time"}))
        assert got is not None, "frame_class-only predicate did not match"

        plan = plan_step({"wait_for": {"frame_class": "server_ack_time",
                                       "body_text_contains": "+GD/"}}, 0, {})
        assert (plan["idents"] == [] and plan["frame_class"] == "server_ack_time"
                and plan["body_text_contains"] == "+GD/"), plan
        for bad in ({}, {"idents": []}, {"body_text_contains": ""},
                    {"frame_class": "  "}, {"frame_class": 5}):
            try:
                plan_step({"wait_for": bad}, 0, {})
            except ScenarioError:
                continue
            raise AssertionError("bad ack wait accepted: %r" % (bad,))
        data = {"name": "ackwait-ok", "steps": [
            {"send": {"ident": 3011, "recog": 0}},
            {"wait_for": {"frame_class": "server_ack_time",
                          "body_text_contains": "+GD/"}}]}
        plans, params = expand_scenario(data)
        check_scenario(data, plans, params)
        bad_data = {"name": "ackwait-empty", "steps": [
            {"send": {"ident": 3011, "recog": 0}}, {"wait_for": {}}]}
        try:
            plans2, params2 = expand_scenario(bad_data)
            check_scenario(bad_data, plans2, params2)
        except ScenarioError:
            pass
        else:
            raise AssertionError("empty wait accepted (any-frame)")
        return "ack matched; random-turn-only timed out; shape checks ok"
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def _selftest_null_ident_steps():
    """null-ident 控制帧不破坏步进诊断；目标协议帧缺席仍必须红。"""
    import shutil
    import tempfile
    tmp = tempfile.mkdtemp(prefix="mir2probe-null-ident-")
    run = None
    durachange = 642  # SM_DURACHANGE
    try:
        args = argparse.Namespace(out=tmp, no_auto_handshake=True, timeout_ms=8000)
        run = Run(args)
        conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn.phase = "gamegate"
        conn.sock = _FakeSock([b"#+GD/874754328!"])

        # 正例：null 与目标 642 都在 wait_for 的等待窗口内新到；null 不得成为通配匹配。
        conn.sock.chunks.append(build_s2c_frame(3997, durachange, 1, 4000, 0, b""))
        run.execute_step(conn, plan_step({"wait_for": durachange}, 0, {}))
        assert [fr.ident for _, fr in conn.frames] == [None, durachange], conn.frames
        assert conn.frames[0][1].frame_class == "server_ack_time"
        positive_matched_ident = run.steps[-1]["matched_ident"]
        run.execute_step(conn, plan_step({
            "wait_idents": {"idents": [durachange], "timeout_ms": 10}}, 1, {}))
        assert run.steps[-1]["matched"] and run.steps[-1]["missing_idents"] == [], run.steps[-1]
        assert run.steps[-1]["seen_idents"] == [durachange], run.steps[-1]

        # 同型排序点一并覆盖：wait_frames 与 dwell 的 before/after/new 诊断。
        run.execute_step(conn, plan_step({
            "wait_frames": {"count": 2, "idents": [durachange], "timeout_ms": 10}}, 2, {}))
        assert run.steps[-1]["seen_idents"] == [durachange], run.steps[-1]
        dwell = dwell_after_enter(conn, 0, 0)
        assert dwell["idents_before"] == [durachange], dwell
        assert dwell["idents_after"] == [durachange] and dwell["new_idents"] == [], dwell

        # 负例：等待开始后才注入新 null；SM_STRUCK 真缺席时仍必须 timeout。
        negative_after = conn.recorder.seq
        negative_timeout = False
        conn.sock.chunks.append(b"#+GD/874755156!")
        try:
            run.execute_step(conn, plan_step({
                "wait_for": SM_STRUCK, "timeout_ms": 5}, 3, {}))
        except StepFailure as ex:
            negative_timeout = "timeout waiting" in str(ex)
        assert any(seq > negative_after and fr.ident is None for seq, fr in conn.frames), (
            "负例必须在等待窗口内实际收到新 null，而不是用步前帧凑数")
        assert not any(fr.ident == SM_STRUCK for _, fr in conn.frames), conn.frames
        # 放在两臂都执行后统一断言：null-wildcard 变异时，输出同时暴露正/负两臂都错。
        assert positive_matched_ident == durachange and negative_timeout, (
            "null-wildcard 牙：正例 matched_ident=%r（应为 %d），负例 timeout=%r（应为 True）"
            % (positive_matched_ident, durachange, negative_timeout))
        rows = [json.loads(line) for line in open(run.recorder.path, encoding="utf-8")]
        assert rows[0]["ident"] is None and rows[0]["frame_class"] == "server_ack_time", rows[0]
        return "in-window null positive/negative + wildcard tooth; diagnostics and capture unchanged"
    finally:
        if run is not None:
            run.recorder.close()
        shutil.rmtree(tmp, ignore_errors=True)


def _selftest_eat_additems():
    """`eat_additems` 解析契约（124B ClientItem：Name@0 / MakeIndex@100）+ fail-closed 负例。

    合成 `SM_ADDITEM(200)` 帧（`build_s2c_frame` + EDCode，与线上同路径）→ 断言解出的
    Name/MakeIndex 正确；再断言截断 / 名字长度越界 / MakeIndex<=0 / 空名 一律 `StepFailure`
    （不许静默跳过）。另断言 DSL 默认值与范围 fail-closed。
    """
    import os as _os
    import sys as _sys
    _sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
    import param_discovery as _pd
    assert (BAG_RECORD_LEN, BAG_NAME_LEN, BAG_RECORD_NAME_OFF, BAG_RECORD_MAKEINDEX_OFF) == (
        _pd.BAG_RECORD_LEN, _pd.BAG_NAME_LEN, _pd.BAG_RECORD_NAME_OFF,
        _pd.BAG_RECORD_MAKEINDEX_OFF), "与 param_discovery 的 ClientItem 契约漂移"

    def record(name, make_index, name_len=None):
        raw = bytearray(BAG_RECORD_LEN)
        nb = name.encode("gbk")
        assert len(nb) <= BAG_NAME_LEN, "夹具名字过长"
        raw[BAG_RECORD_NAME_OFF] = len(nb) if name_len is None else name_len
        raw[BAG_RECORD_NAME_OFF + 1:BAG_RECORD_NAME_OFF + 1 + len(nb)] = nb
        raw[BAG_RECORD_MAKEINDEX_OFF:BAG_RECORD_MAKEINDEX_OFF + 4] = (
            int(make_index).to_bytes(4, "little", signed=True))
        return bytes(raw)

    def frame(raw):
        splitter = FrameSplitter()
        # `build_s2c_frame` 自己会做 EDCode（body=原始字节，别先编码一遍）。
        evs = [e for e in splitter.feed(build_s2c_frame(0, SM_ADDITEM, body=raw))
               if e.kind == "frame"]
        splitter.eof()
        assert len(evs) == 1, "合成帧必须恰好切出 1 帧"
        return evs[0].frame

    # 正例：Name/MakeIndex 逐个对齐（值故意不连续，抓偏移错位）。
    got = decode_additem_client_item(frame(record("随机传送卷", 412072)))
    assert got["name"] == "随机传送卷", got
    assert got["make_index"] == 412072, got
    assert len(got["raw"]) == BAG_RECORD_LEN, got
    got2 = decode_additem_client_item(frame(record("金创药", 99999991)))
    assert (got2["name"], got2["make_index"]) == ("金创药", 99999991), got2

    def expect_fail(raw_bytes, needle):
        try:
            decode_additem_client_item(frame(raw_bytes))
        except StepFailure as ex:
            assert needle in str(ex), "诊断缺 %r：%s" % (needle, ex)
            return
        raise AssertionError("坏帧被接受（应 fail-closed）：needle=%r" % (needle,))

    expect_fail(record("随机传送卷", 1)[:123], "124")           # 截断 1B
    expect_fail(record("随机传送卷", 1, name_len=15), "定长 14")  # 名字长度越界
    expect_fail(record("随机传送卷", 0), "MakeIndex=0")         # 0 号不许发
    expect_fail(record("", 7), "Name 为空")                    # 空名

    # DSL：默认值与范围 / 未知键 fail-closed。
    plan = plan_step({"eat_additems": {"count": 2, "interval_ms": 0}}, 0, {})
    assert plan["kind"] == "eat_additems" and plan["count"] == 2, plan
    assert plan["idents"] == [SM_ADDITEM] and plan["interval_ms"] == 0, plan
    assert plan["timeout_ms"] == 4000, plan
    for bad in ({"count": 0}, {"count": 65}, {"count": "6"}, {"idents": []}, {"bogus": 1}):
        try:
            plan_step({"eat_additems": dict(bad)}, 0, {})
        except ScenarioError:
            continue
        raise AssertionError("eat_additems %r 未被拒（应 scenario-error）" % (bad,))
    return "2 正例 + 4 负例 + DSL 默认/越界"


def _selftest_merchant_selector():
    """`auto:merchant`（卡 openmir2-probe-clicknpc-merchantsay-timeout）。

    * 正例：最近一条非己 SM_TURN 是**固定非商人**（卫兵），商人 actor 也在屏
      ⇒ 选商人（9）、不选 last_turn（7），且恰好发送一条 CM_CLICKNPC(1010, recog=9)；
    * 红牙①：本图无商人行 ⇒ StepFailure，错误含「没有商人行」/「auto:last_turn」/候选里的
      非商人名字，且**零 C2S**（把商人过滤删掉或回落到 last_turn ⇒ 本断言红）；
    * 红牙②：两条商人行都命中可见 actor ⇒ 歧义 fail-closed（不挑第一个）；
    * 表解析：注释/空行跳过、坏行带行号 rc=2；显式 `--merchant-table` 缺失 ⇒ ProbeError；
    * 写法：`auto:merchant` 加载期接受；`auto:npc` 仍是 ScenarioError（rc=2）。
    """
    import shutil
    import tempfile
    tmp = tempfile.mkdtemp(prefix="mir2probe-merchant-")
    try:
        table = os.path.join(tmp, "MerChant.txt")
        body = chr(10).join([
            "; comment",
            "",
            "比奇城/卫家店 0103 19 18 卫家店 0 1 0",
            "比奇城/书店 0103 20 20 书店老板 0 2 0",
            "新手村/接待 0 292 613 边界老兵 0 1 0",
        ])
        with open(table, "wb") as fh:
            fh.write(body.encode("gbk"))
        rows = parse_merchant_table(table)
        assert [r["name"] for r in rows] == ["卫家店", "书店老板", "边界老兵"], rows
        assert merchant_rows_for_map(rows, "0103")[0]["line"] == 3, rows
        assert merchant_rows_for_map(rows, "9999") == []

        # 写法校验：auto:merchant 接受；未知 auto:* 拒绝
        plan = plan_step({"click_npc": "auto:merchant"}, 0, {})
        assert plan["_npc_selector"] == {"kind": "merchant"}, plan
        for bad in ("auto:npc", "auto:merchant?x=1", "auto:"):
            try:
                plan_step({"click_npc": bad}, 0, {})
            except ScenarioError:
                continue
            raise AssertionError("unknown auto spelling accepted: %r" % (bad,))

        def _turn(actor, x, y, name):
            # 两段各自 EDCode（与 oracle `SM_TURN` 体同形）：Encode(8B CharDesc) + Encode("名/色")
            frame_body = encode_bytes(bytes(8)) + encode_text(name + "/255")
            return (b"#" + encode_bytes(pack_header(actor, SM_TURN, x, y, 0))
                    + frame_body + b"!")

        logon = build_s2c_frame(6930, SM_LOGON, 5, 9, 0, bytes(16))
        newmap = build_s2c_frame(0, SM_NEWMAP, 0, 0, 0, b"0103")

        def _make_run(frames, label, table_path):
            out = os.path.join(tmp, label)
            os.makedirs(out, exist_ok=True)
            args = argparse.Namespace(out=out, no_auto_handshake=True,
                                      timeout_ms=800, merchant_table=table_path)
            run = Run(args)
            conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
            conn.phase = "gamegate"
            conn.sock = _FakeSock(frames)
            # selftest fixture ingestion determinism (flake card): Conn.pump loops on
            # wall-clock time.time() until budget expiry, so a >100ms stall between frames
            # can leave SM_TURN chunks unread. Bounded drain via real pump keeps all
            # original assertions unchanged and adds a completeness assert.
            for _ in range(200):
                if not conn.sock.chunks:
                    break
                conn.pump(5)
            assert not conn.sock.chunks, 'selftest fixture chunks not fully drained'
            return run, conn

        # 顺序：商人先转身、非商人（卫兵）最后转身 ⇒ last_turn_recog = 7（非商人）
        frames = [logon, newmap, _turn(9, 19, 18, "卫家店"), _turn(7, 10, 10, "卫兵")]
        run, conn = _make_run(frames, "ok", table)
        assert run.state.get("last_turn_recog") == 7, run.state
        before = len(conn.sock.sent)
        run.execute_step(conn, plan_step({"click_npc": "auto:merchant"}, 0, {}))
        clicks = [x for x in run.steps if x["kind"] == "click_npc"]
        assert len(clicks) == 1 and clicks[0]["actor"] == 9, run.steps
        step = clicks[0]
        assert step["selector"] == {"kind": "merchant"}, step
        assert len(conn.sock.sent) == before + 1, conn.sock.sent
        assert conn.sock.sent[-1] == build_c2s_frame(9, CM_CLICKNPC),             conn.sock.sent[-1].hex()

        # 红牙①：表里本图无商人 ⇒ fail-closed、零 C2S；最近转身是卫兵要出现在错误里
        table2 = os.path.join(tmp, "MerChant_map0.txt")
        with open(table2, "wb") as fh:
            fh.write(("新手村/接待 0 292 613 边界老兵 0 1 0" + chr(10)).encode("gbk"))
        run2, conn2 = _make_run(frames, "nomerchant", table2)
        before2 = len(conn2.sock.sent)
        try:
            run2.execute_step(conn2, plan_step({"click_npc": "auto:merchant"}, 0, {}))
        except StepFailure as ex:
            msg = str(ex)
            assert "没有商人行" in msg, msg
            assert "auto:last_turn" in msg, msg
            assert "卫兵" in msg, msg
        else:
            raise AssertionError("merchant selector accepted a non-merchant-only screen")
        assert len(conn2.sock.sent) == before2, "fail-closed 前不得发送 CM_CLICKNPC"
        assert run2.steps == [], run2.steps

        # 红牙①′：表里有本图商人行、但屏幕上一个商人 actor 都没有（只有卫兵）⇒
        # 「有行无命中」支也必须 fail-closed、零 C2S（静默回落 last_turn 会被这里抓住）
        frames4 = [logon, newmap, _turn(7, 10, 10, "卫兵")]
        run4, conn4 = _make_run(frames4, "norowhit", table)
        before4 = len(conn4.sock.sent)
        try:
            run4.execute_step(conn4, plan_step({"click_npc": "auto:merchant"}, 0, {}))
        except StepFailure as ex:
            msg = str(ex)
            assert "没有可见 actor 与商人行" in msg, msg
            assert "auto:last_turn" in msg, msg
        else:
            raise AssertionError("merchant selector accepted a screen without merchants")
        assert len(conn4.sock.sent) == before4, "有行无命中也不得发送 CM_CLICKNPC"
        assert run4.steps == [], run4.steps

        # 红牙②：两条商人行都可见 ⇒ 命中 2 ⇒ 歧义 fail-closed
        frames3 = [logon, newmap, _turn(9, 19, 18, "卫家店"), _turn(10, 20, 20, "书店老板")]
        run3, conn3 = _make_run(frames3, "ambiguous", table)
        before3 = len(conn3.sock.sent)
        try:
            run3.execute_step(conn3, plan_step({"click_npc": "auto:merchant"}, 0, {}))
        except StepFailure as ex:
            assert "命中 2 个 actor" in str(ex), str(ex)
        else:
            raise AssertionError("merchant selector picked one of two candidates")
        assert len(conn3.sock.sent) == before3, conn3.sock.sent

        # 配置/解析负例
        try:
            resolve_merchant_table(argparse.Namespace(
                merchant_table=os.path.join(tmp, "nope.txt")))
        except ProbeError as ex:
            assert "不存在" in str(ex), str(ex)
        else:
            raise AssertionError("missing explicit merchant table accepted")
        bad = os.path.join(tmp, "bad.txt")
        with open(bad, "wb") as fh:
            fh.write(("only three cols" + chr(10)).encode("gbk"))
        try:
            parse_merchant_table(bad)
        except ProbeError as ex:
            assert "行不足 5 列" in str(ex) and ":1" in str(ex), str(ex)
        else:
            raise AssertionError("malformed MerChant row accepted")

        return "正例 1 + 无商人 fail-closed 1 + 歧义 1 + 写法 3 + 表解析/配置 2"
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def _selftest_last_turn_guard():
    """`auto:last_turn` 商人门 + 643 等待判据（卡 openmir2-probe-clicknpc-merchantsay-timeout）。

    * 正例：最后转身是**商人**（卫家店）⇒ 放行并发送一条 CM_CLICKNPC(recog=商人)；
    * 红牙①：最后转身是**非商人**（卫兵），商人也在屏 ⇒ StepFailure「不是 MerChant.txt
      本图商人行匹配」，**零 C2S**（删掉商人门/直接放行 ⇒ 本断言红）；
    * 红牙②：当前地图未知（无 SM_NEWMAP）⇒ fail-closed、零 C2S；
    * 红牙③：表里本图无商人行 ⇒ fail-closed、零 C2S；
    * 643 判据：`npc_click_auto` 场景等待仍为 `[643,100]` 且 `timeout_ms=5000`（不放宽）；
      运行期 `wait_for` 无 643/100 ⇒ StepFailure「timeout waiting」（不许静默绿）。
    """
    import json as _json
    import shutil
    import tempfile
    tmp = tempfile.mkdtemp(prefix="mir2probe-lastturn-")
    try:
        table = os.path.join(tmp, "MerChant.txt")
        body = chr(10).join([
            "比奇城/卫家店 0103 19 18 卫家店 0 1 0",
            "新手村/接待 0 292 613 边界老兵 0 1 0",
        ])
        with open(table, "wb") as fh:
            fh.write(body.encode("gbk"))

        def _turn(actor, x, y, name):
            frame_body = encode_bytes(bytes(8)) + encode_text(name + "/255")
            return (b"#" + encode_bytes(pack_header(actor, SM_TURN, x, y, 0))
                    + frame_body + b"!")

        logon = build_s2c_frame(6930, SM_LOGON, 5, 9, 0, bytes(16))
        newmap = build_s2c_frame(0, SM_NEWMAP, 0, 0, 0, b"0103")
        say = build_s2c_frame(9, SM_MERCHANTSAY, 0, 0, 0, b"hi")

        def _make_run(frames, label, table_path):
            out = os.path.join(tmp, label)
            os.makedirs(out, exist_ok=True)
            args = argparse.Namespace(out=out, no_auto_handshake=True,
                                      timeout_ms=300, merchant_table=table_path)
            run = Run(args)
            conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
            conn.phase = "gamegate"
            conn.sock = _FakeSock(frames)
            conn.pump(100)
            return run, conn

        # 正例：最后转身=商人 ⇒ 放行，且步骤记录 selector=last_turn
        run, conn = _make_run([logon, newmap, _turn(9, 19, 18, "卫家店")], "ok", table)
        assert run.state.get("last_turn_recog") == 9, run.state
        before = len(conn.sock.sent)
        run.execute_step(conn, plan_step({"click_npc": "auto:last_turn"}, 0, {}))
        clicks = [x for x in run.steps if x["kind"] == "click_npc"]
        assert len(clicks) == 1 and clicks[0]["actor"] == 9, run.steps
        assert clicks[0]["selector"] == {"kind": "last_turn"}, clicks[0]
        assert clicks[0]["name"] == "卫家店", clicks[0]
        assert len(conn.sock.sent) == before + 1, conn.sock.sent
        assert conn.sock.sent[-1] == build_c2s_frame(9, CM_CLICKNPC), conn.sock.sent[-1].hex()

        # 红牙①：最后转身=卫兵（非商人）⇒ 拒绝，零 C2S
        run2, conn2 = _make_run(
            [logon, newmap, _turn(9, 19, 18, "卫家店"), _turn(7, 10, 10, "卫兵")],
            "nonmerchant", table)
        assert run2.state.get("last_turn_recog") == 7, run2.state
        before2 = len(conn2.sock.sent)
        try:
            run2.execute_step(conn2, plan_step({"click_npc": "auto:last_turn"}, 0, {}))
        except StepFailure as ex:
            msg = str(ex)
            assert "不是 MerChant.txt 本图商人行匹配" in msg, msg
            assert "卫兵" in msg, msg
            assert "auto:merchant" in msg, msg
        else:
            raise AssertionError("auto:last_turn 点到了非商人（商人门失效）")
        assert len(conn2.sock.sent) == before2, "拒绝前不得发送 CM_CLICKNPC"
        assert run2.steps == [], run2.steps

        # 红牙②：无 SM_NEWMAP（地图未知）⇒ fail-closed、零 C2S
        run3, conn3 = _make_run([logon, _turn(9, 19, 18, "卫家店")], "nomap", table)
        before3 = len(conn3.sock.sent)
        try:
            run3.execute_step(conn3, plan_step({"click_npc": "auto:last_turn"}, 0, {}))
        except StepFailure as ex:
            assert "需要当前地图" in str(ex), str(ex)
        else:
            raise AssertionError("地图未知仍放行了 auto:last_turn")
        assert len(conn3.sock.sent) == before3, conn3.sock.sent

        # 红牙③：表里本图无商人行 ⇒ fail-closed、零 C2S
        table2 = os.path.join(tmp, "MerChant_no0103.txt")
        with open(table2, "wb") as fh:
            fh.write(("新手村/接待 0 292 613 边界老兵 0 1 0" + chr(10)).encode("gbk"))
        run4, conn4 = _make_run([logon, newmap, _turn(9, 19, 18, "卫家店")],
                                "norows", table2)
        before4 = len(conn4.sock.sent)
        try:
            run4.execute_step(conn4, plan_step({"click_npc": "auto:last_turn"}, 0, {}))
        except StepFailure as ex:
            assert "没有商人行" in str(ex), str(ex)
        else:
            raise AssertionError("本图无商人行仍放行了 auto:last_turn")
        assert len(conn4.sock.sent) == before4, conn4.sock.sent

        # 643 判据：场景文件不放宽（[643,100] + timeout_ms=5000）
        scen = os.path.join(os.path.dirname(os.path.abspath(__file__)),
                            "scenarios", "npc_click_auto.json")
        with open(scen, encoding="utf-8") as fh:
            doc = _json.load(fh)
        wait = doc["steps"][1]
        assert wait.get("wait_for") == [643, 100], wait
        assert wait.get("timeout_ms") == 5000, wait

        # 运行期：有 643 ⇒ wait_for 命中；无 643 ⇒ 严格超时（不许静默绿）
        run5, conn5 = _make_run([logon, newmap, _turn(9, 19, 18, "卫家店")],
                                "wait-ok", table)
        run5.execute_step(conn5, plan_step({"click_npc": "auto:merchant"}, 0, {}))
        conn5.sock.chunks.append(say)   # 点击**之后**才到 643（wait_for 只认步内新帧）
        run5.execute_step(conn5, plan_step({"wait_for": [643, 100],
                                            "timeout_ms": 300}, 1, {}))
        assert run5.steps[-1]["matched"] is True, run5.steps[-1]

        run6, conn6 = _make_run([logon, newmap, _turn(9, 19, 18, "卫家店")],
                                "wait-timeout", table)
        run6.execute_step(conn6, plan_step({"click_npc": "auto:merchant"}, 0, {}))
        try:
            run6.execute_step(conn6, plan_step({"wait_for": [643, 100],
                                                "timeout_ms": 300}, 1, {}))
        except StepFailure as ex:
            assert "timeout waiting for ident(s)" in str(ex), str(ex)
        else:
            raise AssertionError("无 643/100 时 wait_for 静默通过（判据被放宽）")

        return "last_turn 商人门 1 正 + 3 反；643 判据 场景钉 1 + 运行期 1 正 1 反"
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def _format_selftest_failure(name, ex, unexpected=False):
    """selftest 失败诊断格式化（纯自测辅助）：检查名 + 异常类型 + 消息 + 内层 file:line。

    裸 assert（str(ex) 为空）也绝不输出空白详情；无 traceback 的手工异常也有兜底位置说明。
    """
    msg = str(ex)
    try:
        tb = getattr(ex, "__traceback__", None)
        if tb is not None:
            while tb.tb_next is not None:
                tb = tb.tb_next
            loc = "%s:%d" % (tb.tb_frame.f_code.co_filename, tb.tb_lineno)
        else:
            loc = "<no-traceback>"
    except Exception:  # noqa: BLE001 - 诊断格式化本身绝不抛出，避免在 except 分支二次异常掩盖失败检查名
        loc = "<traceback-unavailable>"
    kind = ("unexpected " if unexpected else "") + type(ex).__name__
    return "%s: %s: %s (%s)" % (name, kind, msg if msg else "<empty message>", loc)


def run_selftest():
    fails = []
    fail_names = []
    checked = [0]

    def check(name, fn):
        checked[0] += 1
        try:
            detail = fn()
            print("  [ok] %-24s %s" % (name, detail if detail is not None else ""))
        except AssertionError as ex:
            entry = _format_selftest_failure(name, ex)
            fails.append(entry)
            fail_names.append(name)
            print("SELFTEST_CHECK_FAIL " + entry, file=sys.stderr, flush=True)
        except Exception as ex:  # noqa: BLE001
            entry = _format_selftest_failure(name, ex, unexpected=True)
            fails.append(entry)
            fail_names.append(name)
            print("SELFTEST_CHECK_FAIL " + entry, file=sys.stderr, flush=True)

    print("mir2_probe selftest (offline, no sockets):")
    check("fixture conn-0001.s2c", lambda: _selftest_replay_fixture(
        "conn-0001.s2c.bin", 44, [SM_LOGON, SM_ABILITY, SM_SENDNOTICE], expected_plain=2))
    check("fixture conn-0002.s2c", lambda: _selftest_replay_fixture(
        "conn-0002.s2c.bin", 106, [SM_LOGON, SM_ABILITY, SM_SENDNOTICE], count_643=4,
        expected_plain=6))
    check("tamper-red", _selftest_tamper)
    check("scenario-dsl", _selftest_scenarios)
    check("scenario-required", _selftest_scenario_required)
    check("scenario-requires", _selftest_scenario_requires)
    check("scenario-inventory", _selftest_scenario_inventory)
    check("scenario-assets", _selftest_scenario_assets)
    check("scenario-discovery", _selftest_scenario_discovery)
    check("dsl-eat-additems", _selftest_eat_additems)
    check("dsl-dlg-select-any", _selftest_dlg_select_any)
    check("dsl-newchr", _selftest_newchr)
    check("first-pack-order", _selftest_first_pack_order)
    check("dsl-kill", _selftest_kill)
    check("dsl-walk", _selftest_walk)
    check("dsl-kill-track", _selftest_kill_track)
    check("dsl-relogin", _selftest_relogin)
    check("dsl-runtime-token", _selftest_runtime_token)
    check("dsl-track-adjacency", _selftest_track_adjacency)
    check("dsl-npc-discovery", _selftest_npc_discovery)
    check("dsl-merchant-selector", _selftest_merchant_selector)
    check("dsl-last-turn-guard", _selftest_last_turn_guard)
    check("discovery-addressing", _selftest_discovery_addressing)
    check("scenario-validation", _selftest_scenario_validation)
    check("helpers", _selftest_helpers)
    check("conn-semantics", _selftest_conn_semantics)
    check("multi-session", _selftest_multi_session)
    check("multi-session-cli", _selftest_multi_session_cli)
    check("dwell-after-enter", _selftest_dwell)
    check("wait-recog-filter", _selftest_wait_recog_filter)
    check("recog-self-after-relogin", _selftest_recog_self_after_relogin)
    check("ack-predicate-wait", _selftest_ack_wait)
    check("null-ident-steps", _selftest_null_ident_steps)
    check("c2s-capture", _selftest_c2s_capture)
    check("c2s-close-hygiene", _selftest_c2s_close_hygiene)
    check("frames-total-payload", _selftest_frames_total_payload)
    if fails:
        print("mir2_probe selftest: FAIL")
        for f in fails:
            print("  -", f)
        print("mir2_probe selftest FAILED %d/%d checks: %s" % (len(fails), checked[0], ", ".join(fail_names)),
              file=sys.stderr, flush=True)
        return 2
    print("mir2_probe selftest: OK (%d checks; fixtures replayed at 1/2/3/5/7/11/13/17/64-byte chunks)"
          % checked[0])
    return 0



class _FakeSock:
    """selftest 用：按块吐出预录字节，sendall 只记录（不占端口、不连网）。"""

    def __init__(self, chunks):
        self.chunks = list(chunks)
        self.sent = []

    def recv(self, n):
        if not self.chunks:
            raise socket.timeout()
        chunk = self.chunks.pop(0)
        if len(chunk) > n:
            self.chunks.insert(0, chunk[n:])
            chunk = chunk[:n]
        return chunk

    def sendall(self, data):
        self.sent.append(bytes(data))

    def close(self):
        pass


def _selftest_multi_session():
    """卡 openmir2-multi-session-probe：会话标注 + 收件人集合断言（5 用例 + 2 牙）。

    帧行用手搓的最小集合（字段与 `Recorder.write_frame` 同形），不连服务端。
    """
    def row(seq, conn, ident, t_ms=0, body_text=""):
        return {"seq": seq, "t_ms": t_ms, "conn": conn, "ident": ident,
                "param": 0, "tag": 0, "series": 0, "body_text": body_text}

    pred = {"ident": 657}  # SM_CHARSTATUSCHANGED（广播类）

    # ① 两会话都在同图两格内 ⇒ 都收到
    rows = [row(1, session_label("s1", "gamegate"), 657), row(2, session_label("s2", "gamegate"), 657)]
    assert_recipients(["s1", "s2"], recipients(rows, pred))

    # ② 一格超出 ±12 ⇒ 只近的收到（远的那条帧根本不存在）；期望含远者必须报 missing
    rows_far = [row(1, session_label("s1", "gamegate"), 657)]
    assert_recipients(["s1"], recipients(rows_far, pred))
    try:
        assert_recipients(["s1", "s2"], recipients(rows_far, pred))
    except AssertionError as ex:
        assert "missing=['s2']" in str(ex), str(ex)
    else:
        raise AssertionError("超界一格时不该把远会话算进收件人")

    # ③ 三会话同格 ⇒ 三个都收到且首帧次序一致
    rows3 = [row(1, session_label("s1", "gamegate"), 657),
             row(2, session_label("s2", "gamegate"), 657),
             row(3, session_label("s3", "gamegate"), 657)]
    assert_recipients(["s1", "s2", "s3"], recipients(rows3, pred))
    seqs = recipient_first_seqs(rows3, pred)
    assert seqs == {"s1": 1, "s2": 2, "s3": 3}, seqs

    # ④ 一个会话不在线 ⇒ 不参与判定
    online = online_sessions({"s1": "online", "s2": "online", "s3": "offline"})
    assert online == ["s1", "s2"], online
    assert_recipients(["s1", "s2"], recipients(rows3, pred, sessions=online))

    # ⑤ 会话断开后不再收：断线会话从**参与判定的集合**里剔除（不是靠帧恰好不存在）
    rows5 = [row(1, session_label("s1", "gamegate"), 657, t_ms=10),
             row(2, session_label("s2", "gamegate"), 657, t_ms=20),
             row(3, session_label("s1", "gamegate"), 657, t_ms=150),
             row(4, session_label("s2", "gamegate"), 657, t_ms=500)]
    after = dict(pred, t_from=100)
    alive = online_sessions({"s1": "online", "s2": "closed"})
    assert alive == ["s1"], alive
    assert_recipients(["s1"], recipients(rows5, after, sessions=alive))
    # 反证：若把已断开的 s2 也算进来，它的 500ms 帧会污染期望 ⇒ 必须被集合剔除挡住
    assert_recipients(["s1", "s2"], recipients(rows5, after))

    # 牙①：把断言放宽成「有人收到就算过」⇒ ② 的 missing 抓不到 ⇒ 必须红
    def _lax(expected, actual):
        if not actual:
            raise AssertionError("没人收到")
    try:
        _lax(["s1", "s2"], recipients(rows_far, pred))
    except AssertionError:
        raise AssertionError("牙①失效：放宽断言反而报错")
    # 放宽版放过了「缺 s2」——严格版必须拒绝（上面 ② 已证），这里再钉一次差异
    assert_recipients(["s1"], recipients(rows_far, pred))

    # 牙②：±12 改 ±11 ⇒ 第 12 格的会话被判成收不到（期望集合随之变化）
    assert within_radius(12) and within_radius(-12)
    assert not within_radius(12, radius=11) and within_radius(11, radius=11)

    # ⑥ 复审 I-1：`statuses` 进判定——非 online 会话不参与
    st = {"s1": "online", "s2": "offline", "s3": "closed"}
    assert recipients(rows3, pred, statuses=st) == ["s1"], "statuses 给了 ⇒ 只计 online"
    # ⑦ 复审 I-1：带状态的断言口径
    assert_recipients_with_status(st, ["s1", "s2"], ["s1"])  # s2 offline 不计入 expected
    try:
        assert_recipients_with_status(st, ["s1"], ["s1", "s2"])  # s2 已 offline 却收到帧
    except AssertionError as ex:
        assert "非 online 会话收到帧" in str(ex), str(ex)
    else:
        raise AssertionError("已断会话收到帧必须报错（I-1）")
    # 牙（I-1）：不带状态的旧断言会放过「expected 里的 offline 会话」——新断言不会
    try:
        assert_recipients(["s1", "s2"], ["s1"])
    except AssertionError:
        pass
    # ⑧ 复审 M-1：视野是正方形（端点在内），不是欧氏半径
    assert within_square(12, 12) and within_square(-12, 12)
    assert not within_square(13, 0) and not within_square(0, -13)
    assert within_radius(12) and not within_radius(13)
    # ⑨ 复审 `bc2a5f2b` I-1：expected 里的未登记会话必须报错（不是静默剔除）
    try:
        assert_recipients_with_status(st, ["s1", "s9"], ["s1"])
    except AssertionError as ex:
        assert "未登记连接状态" in str(ex) and "s9" in str(ex), str(ex)
    else:
        raise AssertionError("expected 里拼错/未登记的会话被静默剔除（I-1 假绿）")
    # ⑩ sessions 与 statuses 同时给 ⇒ 报错（不许静默让 statuses 失效）
    try:
        recipients(rows3, pred, sessions=["s2"], statuses={"s1": "online"})
    except ValueError as ex:
        assert "只能给一个" in str(ex), str(ex)
    else:
        raise AssertionError("sessions+statuses 同时给被静默接受（M-1 分叉）")
    # ⑪ statuses 未覆盖帧里出现过的会话 ⇒ 报错（不许静默过滤）
    try:
        recipients(rows3, pred, statuses={"s1": "online"})
    except ValueError as ex:
        assert "不在 statuses 里" in str(ex), str(ex)
    else:
        raise AssertionError("未登记会话的帧被静默剔除")
    # 单会话回归：旧标签不含 `.` ⇒ 归 "main"
    rows_main = [row(1, "gamegate", 657), row(2, "selgate", 657)]
    assert recipients(rows_main, pred) == ["main"]


def _selftest_multi_session_cli():
    """C7a：--sessions N + --session-json 校验、多会话场景 check、收件人断言 helper。"""
    import tempfile

    def _args(**kw):
        base = {"account": "acct", "password": "pw", "char_name": "chr",
                "server_name": "srv", "sessions": 2, "session_json": []}
        base.update(kw)
        return argparse.Namespace(**base)

    def _must_err(fn, what):
        try:
            fn()
        except (ProbeError, ScenarioError) as ex:
            return str(ex)
        raise AssertionError("%s did not raise" % what)

    # 1) session spec parse
    raws = [json.dumps({"name": "s1", "account": "a1", "char_name": "c1"}),
            json.dumps({"name": "s2"})]
    specs = parse_session_specs(_args(session_json=raws))
    assert [s["name"] for s in specs] == ["s1", "s2"]
    assert specs[0]["account"] == "a1" and specs[0]["char_name"] == "c1"
    assert specs[1]["account"] == "acct" and specs[1]["char_name"] == "chr"
    assert "sessions" in _must_err(lambda: parse_session_specs(_args(sessions=1, session_json=raws[:1])),
                                   "sessions=1")
    assert "requires exactly" in _must_err(
        lambda: parse_session_specs(_args(sessions=2, session_json=raws[:1])), "count mismatch")
    assert "duplicate" in _must_err(
        lambda: parse_session_specs(_args(session_json=[raws[0], raws[0]])), "duplicate")
    assert "valid JSON" in _must_err(
        lambda: parse_session_specs(_args(session_json=["{", raws[1]])), "bad json")
    assert "unknown key" in _must_err(
        lambda: parse_session_specs(_args(session_json=[json.dumps({"name": "s1", "x": 1}),
                                                        raws[1]])), "unknown key")
    assert "empty account" in _must_err(
        lambda: parse_session_specs(_args(account="", session_json=[raws[1], raws[1]])),
        "empty account")
    # password masking
    mj = _mask_session_json(json.dumps({"name": "s1", "password": "secret"}))
    assert "secret" not in mj and "***" in mj
    ma = masked_argv(["prog", "--session-json", json.dumps({"name": "s1", "password": "secret"})])
    assert "secret" not in " ".join(ma)
    ma_eq = masked_argv(["prog", '--session-json={"name":"s1","password":"secret"}'])
    assert "secret" not in " ".join(ma_eq) and "***" in " ".join(ma_eq), ma_eq
    # F2: --session-json without --sessions must fail closed in _check_required
    req_args = argparse.Namespace(login_gate="127.0.0.1:1", account="acct", password="pw",
                                  server_name="srv", scenario="x.json", out="out",
                                  dwell_ms=0, sessions=None, session_json=[raws[0]])
    assert "--session-json requires --sessions" in _must_err(
        lambda: _check_required(req_args), "session-json without sessions")

    # 2) scenario shape/check positive
    doc = {
        "name": "ms_selftest",
        "sessions": ["s1", "s2"],
        "steps": [
            {"session": "s1", "send": {"ident": 3030, "text": "@时间"}},
            {"session": "s1", "wait_for": 100, "timeout_ms": 1000},
            {"expect_recipients": {"ident": 100, "sessions": ["s1", "s2"],
                                   "settle_ms": 0, "timeout_ms": 1000}},
        ],
    }
    fd, path = tempfile.mkstemp(suffix=".json")
    os.close(fd)
    try:
        with open(path, "w", encoding="utf-8") as fh:
            json.dump(doc, fh, ensure_ascii=False)
        data = load_scenario(path)
        plans, params = expand_scenario(data)
        assert check_scenario(data, plans, params) is True
        assert plans[2]["kind"] == "expect_recipients" and plans[2]["sessions"] == ["s1", "s2"]
        # bad session reference
        bad1 = json.loads(json.dumps(doc))
        del bad1["steps"][0]["session"]
        with open(path, "w", encoding="utf-8") as fh:
            json.dump(bad1, fh, ensure_ascii=False)
        d = load_scenario(path)
        try:
            check_scenario(d, expand_scenario(d)[0])
            raise AssertionError("missing session did not raise")
        except ScenarioError as ex:
            assert "requires `session`" in str(ex)
        bad2 = json.loads(json.dumps(doc))
        bad2["steps"][0]["session"] = "s3"
        with open(path, "w", encoding="utf-8") as fh:
            json.dump(bad2, fh, ensure_ascii=False)
        d = load_scenario(path)
        try:
            check_scenario(d, expand_scenario(d)[0])
            raise AssertionError("unknown session did not raise")
        except ScenarioError as ex:
            assert "unknown session" in str(ex)
        bad3 = json.loads(json.dumps(doc))
        bad3["steps"][2]["expect_recipients"]["sessions"] = ["s1", "s9"]
        with open(path, "w", encoding="utf-8") as fh:
            json.dump(bad3, fh, ensure_ascii=False)
        d = load_scenario(path)
        try:
            check_scenario(d, expand_scenario(d)[0])
            raise AssertionError("unknown recipient did not raise")
        except ScenarioError as ex:
            assert "unknown session" in str(ex)
        bad4 = json.loads(json.dumps(doc))
        bad4["steps"][2]["expect_recipients"]["ident"] = 3030
        with open(path, "w", encoding="utf-8") as fh:
            json.dump(bad4, fh, ensure_ascii=False)
        d = load_scenario(path)
        try:
            check_scenario(d, expand_scenario(d)[0])
            raise AssertionError("CM ident in expect did not raise")
        except ScenarioError as ex:
            assert "expected SM_*" in str(ex)
        bad5 = dict(doc, sessions=["s1"])
        with open(path, "w", encoding="utf-8") as fh:
            json.dump(bad5, fh, ensure_ascii=False)
        try:
            load_scenario(path)
            raise AssertionError("single-session sessions list did not raise")
        except ScenarioError as ex:
            assert "2..8" in str(ex)
        # duplicate session names
        bad6 = dict(doc, sessions=["s1", "s1"])
        with open(path, "w", encoding="utf-8") as fh:
            json.dump(bad6, fh, ensure_ascii=False)
        try:
            load_scenario(path)
            raise AssertionError("duplicate scenario sessions did not raise")
        except ScenarioError as ex:
            assert "duplicate" in str(ex)
        # P3: single-session scenario with expect_recipients must be rejected by check
        bad_single = {"name": "single_expect",
                      "steps": [{"send": {"ident": 3030, "text": "@时间"}},
                                {"expect_recipients": {"ident": 100, "sessions": ["s1"],
                                                       "settle_ms": 0, "timeout_ms": 100}}]}
        with open(path, "w", encoding="utf-8") as fh:
            json.dump(bad_single, fh, ensure_ascii=False)
        d = load_scenario(path)
        try:
            check_scenario(d, expand_scenario(d)[0])
            raise AssertionError("single-session expect_recipients did not raise")
        except ScenarioError as ex:
            assert "multi-session" in str(ex), str(ex)
        # F2/P3: check-scenario rejects stray --session-json and mismatched names/order.
        import contextlib
        import io as _io
        smoke = os.path.join(os.path.dirname(os.path.abspath(__file__)),
                             "scenarios", "multi_session_smoke.json")
        buf = _io.StringIO()
        with contextlib.redirect_stderr(buf), contextlib.redirect_stdout(buf):
            rc_stray = main(["--check-scenario", "--scenario", smoke,
                             "--session-json", '{"name":"s1"}'])
        assert rc_stray == 2 and "requires --sessions" in buf.getvalue(), (rc_stray, buf.getvalue())
        buf = _io.StringIO()
        with contextlib.redirect_stderr(buf), contextlib.redirect_stdout(buf):
            rc_badnames = main(["--check-scenario", "--scenario", smoke, "--sessions", "2",
                                "--account", "acct",
                                "--session-json", '{"name":"x1"}',
                                "--session-json", '{"name":"x2"}'])
        assert rc_badnames == 2 and "must match scenario.sessions" in buf.getvalue(), (
            rc_badnames, buf.getvalue())
        buf = _io.StringIO()
        with contextlib.redirect_stderr(buf), contextlib.redirect_stdout(buf):
            rc_ok = main(["--check-scenario", "--scenario", smoke, "--sessions", "2",
                          "--account", "acct",
                          "--session-json", '{"name":"s1"}',
                          "--session-json", '{"name":"s2"}'])
        assert rc_ok == 0, (rc_ok, buf.getvalue())
    finally:
        try:
            os.unlink(path)
        except OSError:
            pass

    # 3) recipient helper exact-set semantics (missing + extra both fail)
    rows = [
        {"seq": 1, "conn": "s1.gamegate", "ident": 100, "recog": 1, "param": 2, "tag": 0,
         "series": 0, "body_text": "before"},
        {"seq": 2, "conn": "s1.gamegate", "ident": 100, "recog": 1, "param": 2, "tag": 0,
         "series": 0, "body_text": "hi"},
        {"seq": 3, "conn": "s2.gamegate", "ident": 100, "recog": 1, "param": 2, "tag": 0,
         "series": 0, "body_text": "hi"},
        {"seq": 4, "conn": "s3.gamegate", "ident": 100, "recog": 1, "param": 2, "tag": 0,
         "series": 0, "body_text": "hi"},
    ]
    plan = {"idents": [100], "sessions": ["s1", "s2"], "param": 2,
            "body_text_contains": "hi"}
    got = multi_recipients(rows, plan, 1)
    assert got == ["s1", "s2", "s3"]
    try:
        assert_recipients(["s1", "s2"], got)
        raise AssertionError("extra recipient did not raise")
    except AssertionError as ex:
        assert "extra" in str(ex)
    assert multi_recipients(rows[:3], plan, 1) == ["s1", "s2"]
    assert multi_recipients(rows[:3], plan, 3) == []
    assert_recipients(["s1", "s2"], multi_recipients(rows[:3], plan, 1))

    # 4) 真执行器（monkeypatch 登录链 + _FakeSock）：两条独立登录会话并发、
    #    共享 Recorder 标签 <name>.gamegate、expect_recipients 正例/缺收件人负例。
    import shutil as _shutil
    tmpd = tempfile.mkdtemp(prefix="mir2probe-ms-cli-")
    orig = (globals()["do_login_gate"], globals()["do_select_char"], globals()["do_enter_world"])
    try:
        args = argparse.Namespace(out=os.path.join(tmpd, "out"), timeout_ms=120,
                                  between_ms=0, finish="none", drain_ms=0,
                                  no_auto_handshake=True, client_version=CLIENT_VERSION_NUMBER,
                                  account="acct", password="pw", char_name="chr",
                                  server_name="srv",
                                  sessions=2, session_json=raws, _argv=["mir2_probe.py"])
        specs2 = parse_session_specs(args)

        def fake_login(run, a, phase="login"):
            c = Conn(_run_conn_label(run, "login"), run.recorder)
            run.conns.append(c)
            return c, ("127.0.0.1", 1), "srv-" + str(run.session_id)

        def fake_select(run, a, sg_addr, srv_session, plans=None, phase="selgate"):
            c = Conn(_run_conn_label(run, "selgate"), run.recorder)
            run.conns.append(c)
            return c, a.char_name or a.account, ("127.0.0.1", 2)

        def fake_enter_factory(s2_ident):
            def fake_enter(run, a, gg_addr, char_name, srv_session, phase="gamegate"):
                c = Conn(_run_conn_label(run, "gamegate"), run.recorder, on_frame=run.on_frame)
                c.phase = phase
                ident = s2_ident if run.session_id == "s2" else SM_SYSMESSAGE
                c.sock = _FakeSock([build_s2c_frame(1, ident, 0, 0, 0, b"ok")])
                run.conns.append(c)
                run.state["self_actor"] = 100 + len(run.recorder.rows)
                run.gamegate = c
                return c
            return fake_enter

        for s2_ident, expect_fail in ((SM_SYSMESSAGE, False), (SM_OUTOFCONNECTION, True)):
            globals()["do_login_gate"] = fake_login
            globals()["do_select_char"] = fake_select
            globals()["do_enter_world"] = fake_enter_factory(s2_ident)
            outd = os.path.join(tmpd, "pos" if not expect_fail else "neg")
            a2 = argparse.Namespace(**vars(args)); a2.out = outd
            rec = Recorder(outd, now_ms())
            mr = MultiSessionRun(a2, rec, specs2)
            plans_ms = [
                plan_step({"session": "s1", "say": "@时间"}, 0, {}),
                plan_step({"expect_recipients": {"ident": SM_SYSMESSAGE,
                                                  "sessions": ["s1", "s2"],
                                                  "settle_ms": 0, "timeout_ms": 120}}, 1, {}),
            ]
            try:
                _run_multi_sessions(mr, {"sessions": ["s1", "s2"]}, plans_ms, {})
                assert not expect_fail, "missing recipient should fail"
                assert mr.multi_assertions and mr.multi_assertions[0]["actual"] == ["s1", "s2"]
                assert mr.multi_assertions[0]["matched"] is True
                assert mr.session_meta[0]["gamegate_conn"] == "s1.gamegate"
                assert mr.session_meta[1]["gamegate_conn"] == "s2.gamegate"
                assert any(r["conn"] == "s1.gamegate" and r["ident"] == SM_SYSMESSAGE
                           for r in rec.rows)
                _aggregate_multi(mr)
                rec.close()
                _write_multi_session_outputs(mr, a2)
                for sn in ("s1", "s2"):
                    assert os.path.isfile(os.path.join(outd, "sessions", sn, "session.json"))
                    assert os.path.isfile(os.path.join(outd, "sessions", sn, "frames.ndjson"))
                    assert os.path.isfile(os.path.join(outd, "sessions", sn, "c2s.ndjson"))
                with open(os.path.join(outd, "sessions", "s2", "frames.ndjson"),
                          encoding="utf-8") as fh:
                    assert SM_SYSMESSAGE in [json.loads(l)["ident"] for l in fh if l.strip()]
            except StepFailure as ex:
                if not expect_fail:
                    raise
                assert "missing=['s2']" in str(ex), str(ex)
                assert "expected" in str(ex) and "actual" in str(ex), str(ex)
                mr.exit_code, mr.exit_reason = 1, "step-failed"
                _aggregate_multi(mr)
                rec.close()
            if not expect_fail:
                assert mr.exit_code == 0
        assert not os.path.exists(os.path.join(tmpd, "neg", "sessions", "s1", "session.json"))

        # F1: delivered smoke scenario (say -> expect_recipients, no consuming wait_for)
        # must pass through the real executor, and fail on an extra recipient.
        smoke_path = os.path.join(os.path.dirname(os.path.abspath(__file__)),
                                  "scenarios", "multi_session_smoke.json")
        sdata = load_scenario(smoke_path)
        splans, sparams = expand_scenario(sdata)
        assert check_scenario(sdata, splans, sparams) is True
        assert [p["kind"] for p in splans] == ["say", "expect_recipients"], splans
        globals()["do_login_gate"] = fake_login
        globals()["do_select_char"] = fake_select
        # positive: only s1 emits SM_SYSMESSAGE; s2 emits an unrelated frame.
        globals()["do_enter_world"] = fake_enter_factory(SM_OUTOFCONNECTION)
        out_smoke = os.path.join(tmpd, "smoke-pos")
        a_sm = argparse.Namespace(**vars(args)); a_sm.out = out_smoke
        rec_sm = Recorder(out_smoke, now_ms())
        mr_sm = MultiSessionRun(a_sm, rec_sm, specs2)
        try:
            _run_multi_sessions(mr_sm, sdata, splans, sparams)
            assert mr_sm.multi_assertions and mr_sm.multi_assertions[0]["actual"] == ["s1"]
            assert mr_sm.multi_assertions[0]["matched"] is True
            _aggregate_multi(mr_sm)
        finally:
            rec_sm.close()
            for c in mr_sm.conns:
                try:
                    c.close()
                except Exception:
                    pass
        # negative: both sessions emit SM_SYSMESSAGE while smoke expects only s1.
        globals()["do_enter_world"] = fake_enter_factory(SM_SYSMESSAGE)
        out_extra = os.path.join(tmpd, "smoke-extra")
        a_ex = argparse.Namespace(**vars(args)); a_ex.out = out_extra
        rec_ex = Recorder(out_extra, now_ms())
        mr_ex = MultiSessionRun(a_ex, rec_ex, specs2)
        try:
            try:
                _run_multi_sessions(mr_ex, sdata, splans, sparams)
                raise AssertionError("extra recipient did not fail smoke scenario")
            except StepFailure as ex:
                assert "extra=['s2']" in str(ex), str(ex)
                assert "expected" in str(ex) and "actual" in str(ex), str(ex)
        finally:
            rec_ex.close()
            for c in mr_ex.conns:
                try:
                    c.close()
                except Exception:
                    pass
        # P3: mid-login failure local conns survive _aggregate_multi for cleanup.
        def fake_enter_fail(run, a, gg_addr, char_name, srv_session, phase="gamegate"):
            raise ProbeError("boom-mid-login")
        globals()["do_enter_world"] = fake_enter_fail
        out_fail = os.path.join(tmpd, "fail-mid")
        a_f = argparse.Namespace(**vars(args)); a_f.out = out_fail
        rec_f = Recorder(out_fail, now_ms())
        mr_f = MultiSessionRun(a_f, rec_f, specs2)
        try:
            try:
                _run_multi_sessions(mr_f, {"sessions": ["s1", "s2"]}, splans, sparams)
                raise AssertionError("mid-login failure did not raise")
            except ProbeError as ex:
                assert "boom-mid-login" in str(ex), str(ex)
            _aggregate_multi(mr_f)
            labels = [c.label for c in mr_f.conns]
            assert "s1.login" in labels and "s1.selgate" in labels, labels
        finally:
            rec_f.close()
            for c in mr_f.conns:
                try:
                    c.close()
                except Exception:
                    pass
    finally:
        globals()["do_login_gate"], globals()["do_select_char"], globals()["do_enter_world"] = orig
        _shutil.rmtree(tmpd, ignore_errors=True)
    return "parse/check/mask/recipients + 执行器正反例（两独立登录/expect 缺收件人）"


def _selftest_conn_semantics():
    import shutil
    import tempfile
    tmp = tempfile.mkdtemp(prefix="mir2probe-conn-")
    # selftest 确定性虚拟时钟（卡 openmir2-r3-selftest-mir2probe-flake-20261224；只作用于本自测函数）：
    # 生产 wait_idents 以 now >= deadline 判退出却返回 int((now - t0)*1000) 截断值，在 epoch 秒浮点精度下
    # (t0+0.03-t0)*1000 = 29.999971…；当 OS 时钟 tick 与整 30ms 边界对齐时，旧自测墙钟下会偶发 waited=29。
    # 本卡写集仅限自测部分、不改生产 Conn.wait_idents，也不放宽任何生产行为断言（下方原断言逐字保留）：
    # 改用从 0 起每次读取推进 5ms 的整数毫秒分子虚拟时钟（5 整除 30，t=30ms 时 now=0.03、int(0.03*1000)=30），
    # 保证自测断言完全脱离真实时钟 tick 相位与调度抖动。
    _orig_time = time.time
    _clk_ms = [0]

    def _virtual_time(_s=_clk_ms):
        v = _s[0] / 1000.0
        _s[0] += 5
        return v

    time.time = _virtual_time
    try:
        args = argparse.Namespace(out=tmp, no_auto_handshake=False)
        run = Run(args)
        frames = [
            build_s2c_frame(0, SM_SENDNOTICE, body=encode_text("notice")),
            build_s2c_frame(6930, SM_LOGON, 5, 9, 0, bytes(16)),
            build_s2c_frame(119, SM_MERCHANTSAY, 0, 0, 0, encode_text("@main")),
            build_s2c_frame(6930, SM_SYSMESSAGE, 1, 0, 0, encode_text("hi")),
        ]
        conn = Conn("gamegate", run.recorder, on_frame=run.on_frame)
        conn.phase = "gamegate"
        conn.sock = _FakeSock(frames)
        got = conn.pump(500)
        assert len(got) == 4, "pump got %d frames" % len(got)
        # 自动握手：658 -> 1018，50 -> 81（各一条）
        assert len(run.auto) == 2, run.auto
        auto_idents = [a["ident"] for a in run.auto]
        assert auto_idents == [CM_LOGINNOTICEOK, CM_QUERYBAGITEMS], auto_idents
        assert len(conn.sock.sent) == 2
        # 643 的 recog 被记住
        assert run.state["last_merchant_recog"] == 119
        # wait_for 只认 after_seq 之后的帧：第一条 100 在 after_seq 之前，不应命中
        first_100_seq = [s for s, f in conn.frames if f.ident == SM_SYSMESSAGE][0]
        assert conn.wait_for([SM_SYSMESSAGE], 50, first_100_seq) is None
        assert conn.wait_for([SM_SYSMESSAGE], 50, first_100_seq - 1) is not None
        # wait_frames 是累计口径（含等待前已收的帧）
        assert conn.wait_frames(4, [SM_SENDNOTICE, SM_LOGON], 50) is True
        assert conn.wait_frames(5, [SM_SENDNOTICE], 50) is False
        # wait_idents 累计口径且要求全到：已收的立即满足，缺的按 timeout 返回差集
        missing, _ = conn.wait_idents([SM_SENDNOTICE, SM_SYSMESSAGE], 50)
        assert missing == [], missing
        missing, waited = conn.wait_idents([SM_STARTPLAY], 30)
        assert missing == [SM_STARTPLAY] and waited >= 30, (missing, waited)
        # 部分命中：不能把「任一命中」当成功 —— missing 必须保留差集，且必须等满 timeout
        # （把 wait_idents 退化成 any-match 则这里必红：missing 变 [] 或 waited 变 ~0）
        missing, waited = conn.wait_idents([SM_SENDNOTICE, SM_STARTPLAY], 30)
        assert missing == [SM_STARTPLAY], missing
        assert waited >= 30, waited
        run.recorder.close()
        rows = [json.loads(line) for line in open(run.recorder.path, encoding="utf-8")]
        # 卡 openmir2-probe-c2s-capture（方案 c）：`frames.ndjson` **仍然是纯 s2c**，
        # 所以这里的「4 条」断言原样成立——c2s 在**另一个文件** `c2s.ndjson` 里。
        assert len(rows) == 4 and rows[0]["frame_class"] == "protocol", len(rows)
        assert all("direction" not in r for r in rows), "frames.ndjson 不得混入方向字段"
        c2s_rows, c2s_meta = load_c2s(run.recorder.c2s_path)
        assert len(c2s_rows) >= 1 and all(r["raw_len"] > 0 for r in c2s_rows), c2s_rows
        assert len(c2s_meta) == 1 and c2s_meta[0]["capture"] == "on", c2s_meta
        return "%d s2c frames（c2s 另存 %d 条），2 auto replies" % (len(rows), len(c2s_rows))
    finally:
        time.time = _orig_time
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
