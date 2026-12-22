#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""WB-D1 / T-262 — DBSrv 6000 错误应答原始字节对拍器（专用进程级，不改产品）。

设计：`E:/OPC/docs/wb-db-error-injection-20261222-draft.md`（Leader 批准方案 1）。
本工具只做测试装置：
  * 单侧串行只起 DBSrv 角色（C# `DBSrv.exe` / Rust `mir2-server.exe db-srv <conf>`）；
  * 只允许测试库 `mir2_test_db`（C# 侧）/ `mir2_test_db_r`（Rust 侧）（账号测试库仅白名单预留）；
  * 故障注入只用测试库内 `BEFORE UPDATE/INSERT ON characters` 的 SIGNAL 触发器；
  * 独立 Python MemoryPack/EDCode/信封编码器发同一份 `DB_SAVEHUMANRCD` 请求原始字节；
  * 逐字节比较 C# 与 Rust 的 6000 应答（6B ServerDataPacket + ServerRequestData/EDCode/Sign）；
  * 抓取前后 9 表 + `characters_indexes` 业务列快照（排除墙钟时间列）；
  * `finally` 删触发器、停 DBSrv、恢复本侧测试库基线并校验无残留。

用法：
  python -I -B tools/conformance/db_error_reply_compare.py --selftest
  python -I -B tools/conformance/db_error_reply_compare.py --dry-run \
      --conformance-root E:/UserFleet/w-a-conf-20261222
  python -I -B tools/conformance/db_error_reply_compare.py --out <dir> \
      --conformance-root <private-root> [--case T262-G2-update-fail]

严格边界：默认不打印/不写 DSN、密码；不停止/启动 MySQL；不碰生产库/全局权限。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import socket
import struct
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Iterable, Optional

REPO_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_MYSQL = r"D:\mysql\mariadb-10.11.19-winx64\bin\mysql.exe"
DEFAULT_BASH = r"C:/Program Files/Git/usr/bin/bash.exe"
PACKET_CODE = 0xAA9AAA9A
PACKET_HEADER_LEN = 6

DB_LOADHUMANRCD = 100
DB_SAVEHUMANRCD = 101
DB_SAVEHUMANRCDEX = 102
DBR_LOADHUMANRCD = 1100
DBR_SAVEHUMANRCD = 1102
DBR_FAIL = 2000

EDCODE_SEED = 0xAC
EDCODE_BASE = 0x3C

TEST_DB_ALLOW = {
    "csharp": ("mir2_test_db", "mir2_test_account"),
    "rust": ("mir2_test_db_r", "mir2_test_account_r"),
}
TEST_DB_RE = re.compile(r"^mir2_test_(?:db|account)(?:_r)?$")
IDENT_RE = re.compile(r"^[A-Za-z0-9_]{1,32}$")

SNAPSHOT_TABLES = [
    ("characters", ["Id", "ServerIndex", "LoginID", "ChrName", "MapName", "CX", "CY",
                    "Level", "Dir", "Hair", "Sex", "Job", "Gold", "GamePoint", "HomeMap",
                    "HomeX", "HomeY", "PkPoint", "ReLevel", "AttatckMode",
                    "FightZoneDieCount", "BodyLuck", "IncHealth", "IncSpell", "IncHealing",
                    "CreditPoint", "BonusPoint", "HungerStatus", "PayMentPoint",
                    "LockLogon", "MarryCount", "AllowGroup", "AllowGroupReCall",
                    "GroupRcallTime", "AllowGuildReCall", "IsMaster", "MasterName",
                    "DearName", "StoragePwd", "Deleted"], ["Id"]),
    ("characters_ablity", ["PlayerId", "Level", "Ac", "Mac", "Dc", "Mc", "Sc", "Hp",
                            "Mp", "MaxHP", "MAxMP", "Exp", "MaxExp", "Weight", "MaxWeight",
                            "WearWeight", "MaxWearWeight", "HandWeight", "MaxHandWeight"],
     ["PlayerId"]),
    ("characters_bonusability", ["PLAYERID", "AC", "MAC", "DC", "MC", "SC", "HP", "MP",
                                 "HIT", "SPEED", "RESERVED"], ["PLAYERID"]),
    ("characters_magic", ["Id", "PlayerId", "MagicId", "Level", "UseKey", "CurrTrain"], ["Id"]),
    ("characters_item", ["Id", "PlayerId", "Position", "MakeIndex", "StdIndex", "Dura",
                         "DuraMax"], ["Id"]),
    ("characters_bagitem", ["Id", "PlayerId", "Position", "MakeIndex", "StdIndex", "Dura",
                            "DuraMax"], ["Id"]),
    ("characters_storageitem", ["Id", "PlayerId", "Position", "MakeIndex", "StdIndex", "Dura",
                                "DuraMax"], ["Id"]),
    ("characters_item_attr", ["Id", "PlayerId", "MakeIndex"] + [f"Value{i}" for i in range(14)],
     ["Id"]),
    ("characters_status", ["PlayerId"] + [f"Status{i}" for i in range(16)], ["PlayerId"]),
    ("characters_indexes", ["Id", "Account", "ChrName", "SelectID", "IsDeleted"], ["Id"]),
]


class ToolError(Exception):
    """配置/环境/契约错误（rc=2，fail-closed）。"""


# ---------------------------------------------------------------------------
# EDCode（独立 Python 移植；与 src/OpenMir2/EncryptUtil.cs 同算法）
# ---------------------------------------------------------------------------

def edcode_encode(src: bytes) -> bytes:
    dst = bytearray()
    no = 2
    remainder = 0
    for b in src:
        c = b ^ EDCODE_SEED
        if no == 6:
            dst.append(((c & 0x3F) + EDCODE_BASE) & 0xFF)
            remainder |= (c >> 2) & 0x30
            dst.append((remainder + EDCODE_BASE) & 0xFF)
            remainder = 0
        else:
            temp = c >> 2
            dst.append((((temp & 0x3C) | (c & 0x3)) + EDCODE_BASE) & 0xFF)
            remainder = ((remainder << 2) | (temp & 0x3)) & 0xFF
        no = no % 6 + 2
    if no != 2:
        dst.append((remainder + EDCODE_BASE) & 0xFF)
    return bytes(dst)


def edcode_decode(src: bytes) -> bytes:
    n = len(src)
    cycles, left = divmod(n, 4)
    dst = bytearray()
    for i in range(cycles):
        base = i * 4
        remainder = (src[base + 3] - EDCODE_BASE) & 0xFF
        temp = (src[base] - EDCODE_BASE) & 0xFF
        c = ((temp << 2) & 0xF0) | (remainder & 0x0C) | (temp & 0x3)
        dst.append((c ^ EDCODE_SEED) & 0xFF)
        temp = (src[base + 1] - EDCODE_BASE) & 0xFF
        c = ((temp << 2) & 0xF0) | ((remainder << 2) & 0x0C) | (temp & 0x3)
        dst.append((c ^ EDCODE_SEED) & 0xFF)
        temp = (src[base + 2] - EDCODE_BASE) & 0xFF
        c = temp | ((remainder << 2) & 0xC0)
        dst.append((c ^ EDCODE_SEED) & 0xFF)
    if left == 2:
        remainder = (src[n - 1] - EDCODE_BASE) & 0xFF
        temp = (src[n - 2] - EDCODE_BASE) & 0xFF
        c = ((temp << 2) & 0xF0) | ((remainder << 2) & 0x0C) | (temp & 0x3)
        dst.append((c ^ EDCODE_SEED) & 0xFF)
    elif left == 3:
        remainder = (src[n - 1] - EDCODE_BASE) & 0xFF
        temp = (src[n - 3] - EDCODE_BASE) & 0xFF
        c = ((temp << 2) & 0xF0) | (remainder & 0x0C) | (temp & 0x3)
        dst.append((c ^ EDCODE_SEED) & 0xFF)
        temp = (src[n - 2] - EDCODE_BASE) & 0xFF
        c = ((temp << 2) & 0xF0) | ((remainder << 2) & 0x0C) | (temp & 0x3)
        dst.append((c ^ EDCODE_SEED) & 0xFF)
    return bytes(dst)


# ---------------------------------------------------------------------------
# MemoryPack 独立编码器（仅 6000 数据面所需子集；字段序照 C# 声明序）
# ---------------------------------------------------------------------------

def _u8(v: int) -> bytes:
    return bytes([v & 0xFF])


def _i16(v: int) -> bytes:
    return struct.pack("<h", v)


def _u16(v: int) -> bytes:
    return struct.pack("<H", v)


def _i32(v: int) -> bytes:
    return struct.pack("<i", v)


def _f64(v: float) -> bytes:
    return struct.pack("<d", v)


def _bool(v: bool) -> bytes:
    return _u8(1 if v else 0)


def _header(members: int) -> bytes:
    if members < 249:
        return _u8(members)
    raise ValueError("object header escape not needed/supported")


def _null_ref() -> bytes:
    return b"\xff"


def _null_len() -> bytes:
    return _i32(-1)


def mp_string(s: Optional[str]) -> bytes:
    if s is None:
        return _null_len()
    raw = s.encode("utf-16-le")
    return _i32(len(raw) // 2) + raw


def mp_bytes(b: Optional[bytes]) -> bytes:
    if b is None:
        return _null_len()
    return _i32(len(b)) + b


def mp_u16s(vals: Optional[Iterable[int]]) -> bytes:
    if vals is None:
        return _null_len()
    arr = list(vals)
    return _i32(len(arr)) + b"".join(_u16(x) for x in arr)


def _opt_obj(members: int, body: bytes, present: bool = True) -> bytes:
    if not present:
        return _null_ref()
    return _header(members) + body


def encode_ability(level: int = 1, hp: int = 10, mp: int = 10) -> bytes:
    """Ability（members=22，C# 声明序；测试值小且固定）。"""
    body = b"".join([
        _u8(level), _u8(0),
        _u16(0), _u16(0), _u16(0), _u16(0), _u16(0),
        _u16(hp), _u16(mp), _u16(hp), _u16(mp),
        _i16(0),
        _u8(0), _u8(0),
        _i32(0), _i32(0),
        _u16(0), _u16(0),
        _u8(0), _u8(0), _u8(0), _u8(0),
    ])
    return _opt_obj(22, body)


def encode_naked_ability() -> bytes:
    body = b"".join([_u16(0)] * 7 + [_u8(0), _i32(0), _u8(0)])
    return _opt_obj(10, body)


def encode_server_user_item() -> bytes:
    """C# ServerUserItem 默认：Desc=byte[14] 全 0，Prefix=char[13] 全 0。"""
    body = b"".join([
        _i32(0), _u16(0), _u16(0), _u16(0),
        mp_bytes(bytes(14)),
        _u8(0), _u8(0), _u8(0),
        mp_u16s([0] * 13),
    ])
    return _opt_obj(9, body)


def encode_magic_rcd() -> bytes:
    body = b"".join([_u16(0), _u8(0), _u16(0), _i32(0)])
    return _opt_obj(4, body)


def encode_character_data(chr_name: str, account: str, gold: int = 424242,
                          cur_x: int = 333, cur_y: int = 327) -> bytes:
    """CharacterData（members=52，照 C# 声明序；物品/技能数组填非空默认对象，同 C# OnSerializing）。"""
    item = encode_server_user_item()
    magic = encode_magic_rcd()
    parts: list[bytes] = [
        _u8(0), mp_string(chr_name), mp_string("0153"), _i16(cur_x), _i16(cur_y),
        _u8(0), _u8(0), _u8(0), _u8(0),
        _i32(gold),
        encode_ability(),
        mp_u16s([0] * 15),
        mp_string(None), _i16(0), _i16(0),
        encode_naked_ability(),
        _i32(0), _u8(0), _u8(0),
        mp_string(None), _bool(False), mp_string(None), mp_string(None),
        _i32(0), _i32(123), _i32(0), _i32(0),
        _u8(0), _u8(0), _u8(0), _u8(0), _u8(0), _u8(0), _u8(0), _u8(0), _u8(0),
        mp_string(account), _bool(False), _i16(0), _i32(0), _bool(False), _i16(0),
        _f64(0.0), _bool(False),
        mp_bytes(bytes(128)), mp_bytes(bytes(128)), mp_bytes(bytes(128)),
        _u8(0),
        _i32(13) + item * 13,
        _i32(46) + item * 46,
        _i32(50) + item * 50,
        _i32(20) + magic * 20,
    ]
    return _header(52) + b"".join(parts)


def encode_save_character_data(account: str, chr_name: str, gold: int = 424242,
                               cur_x: int = 333, cur_y: int = 327) -> bytes:
    """SaveCharacterData（members=3）→ CharacterDataInfo（2）→ RecordHeader（7）+ CharacterData（52）。"""
    rh = b"".join([
        mp_string(None), mp_string(chr_name), _i32(0), _f64(0.0), _bool(False),
        _f64(0.0), _f64(0.0),
    ])
    char_data = encode_character_data(chr_name, account, gold, cur_x, cur_y)
    cdi_body = _header(7) + rh + _opt_obj(52, char_data[1:], present=True)
    save_body = b"".join([
        mp_string(account), mp_string(chr_name), _opt_obj(2, cdi_body),
    ])
    return _header(3) + save_body


def encode_server_request_message(ident: int, recog: int = 0, param: int = 0,
                                  tag: int = 0, series: int = 0) -> bytes:
    return _header(5) + _i32(recog) + _u16(ident) + _u16(param) + _u16(tag) + _u16(series)


def encode_load_character_data(account: str, chr_name: str, user_addr: str,
                               session_id: int) -> bytes:
    return _header(4) + mp_string(account) + mp_string(chr_name) + mp_string(user_addr) + _i32(session_id)


def encode_request_frame(query_id: int, ident: int, packet_raw: bytes,
                         recog: int = 0) -> bytes:
    """ServerDataPacket(6B) + MemoryPack(ServerRequestData{QueryId,Message,Packet,Sign})。"""
    msg_enc = edcode_encode(encode_server_request_message(ident, recog))
    pkt_enc = edcode_encode(packet_raw)
    sign_hi = (len(msg_enc) + len(pkt_enc) + PACKET_HEADER_LEN) & 0xFFFF
    sign_lo = (query_id ^ 170) & 0xFFFF
    sign_u32 = (sign_hi << 16) | sign_lo
    sign_enc = edcode_encode(struct.pack("<I", sign_u32))
    body = b"".join([
        _header(4), _i32(query_id), mp_bytes(msg_enc), mp_bytes(pkt_enc), mp_bytes(sign_enc),
    ])
    return struct.pack("<IH", PACKET_CODE, len(body)) + body


def encode_load_request(query_id: int, account: str, chr_name: str, user_addr: str,
                        session_id: int, ident: int = DB_LOADHUMANRCD) -> bytes:
    packet = encode_load_character_data(account, chr_name, user_addr, session_id)
    return encode_request_frame(query_id, ident, packet)


# ---------------------------------------------------------------------------
# 应答/请求解析（独立解码；原始 bytes 比较才是判据）
# ---------------------------------------------------------------------------

def _read_i32(buf: bytes, pos: int) -> tuple[int, int]:
    if pos + 4 > len(buf):
        raise ToolError("truncated i32")
    return struct.unpack_from("<i", buf, pos)[0], pos + 4


def _read_bytes_field(buf: bytes, pos: int) -> tuple[Optional[bytes], int]:
    n, pos = _read_i32(buf, pos)
    if n == -1:
        return None, pos
    if n < 0 or pos + n > len(buf):
        raise ToolError("bad bytes length")
    return buf[pos:pos + n], pos + n


def _parse_envelope(raw: bytes) -> dict[str, Any]:
    if len(raw) < PACKET_HEADER_LEN:
        raise ToolError("frame shorter than 6B header")
    code, plen = struct.unpack_from("<IH", raw, 0)
    if code != PACKET_CODE:
        raise ToolError(f"packet code mismatch: {code:#x}")
    if plen != len(raw) - PACKET_HEADER_LEN:
        raise ToolError(f"packet_len mismatch: field={plen} actual={len(raw) - 6}")
    body = raw[PACKET_HEADER_LEN:]
    if not body or body[0] != 4:
        raise ToolError("ServerRequestData header != 4")
    pos = 1
    qid, pos = _read_i32(body, pos)
    msg_raw, pos = _read_bytes_field(body, pos)
    pkt_raw, pos = _read_bytes_field(body, pos)
    sign_raw, pos = _read_bytes_field(body, pos)
    if pos != len(body):
        raise ToolError("trailing bytes")
    if msg_raw is None or sign_raw is None:
        raise ToolError("missing Message/Sign")
    msg_dec = edcode_decode(msg_raw)
    if len(msg_dec) != 13 or msg_dec[0] != 5:
        raise ToolError(f"Message header/len unexpected: {len(msg_dec)}B")
    recog = struct.unpack_from("<i", msg_dec, 1)[0]
    ident, param, tag, series = struct.unpack_from("<HHHH", msg_dec, 5)
    pkt_enc = pkt_raw or b""
    sign_dec = edcode_decode(sign_raw)
    sign_ok = False
    if len(sign_dec) == 4:
        exp_hi = (len(msg_raw) + len(pkt_enc) + PACKET_HEADER_LEN) & 0xFFFF
        exp_lo = (qid ^ 170) & 0xFFFF
        sign_ok = sign_dec == struct.pack("<I", (exp_hi << 16) | exp_lo)
    return {
        "packet_code": code, "packet_len_field": plen, "query_id": qid,
        "message_enc_len": len(msg_raw), "packet_enc_len": len(pkt_enc),
        "message_present": msg_raw is not None, "packet_present": pkt_raw is not None,
        "sign_present": sign_raw is not None, "sign_ok": sign_ok,
        "sign_decoded_hex": sign_dec.hex(),
        "ident": ident, "recog": recog, "param": param, "tag": tag, "series": series,
        "packet_decoded": edcode_decode(pkt_enc),
        "raw_sha256": hashlib.sha256(raw).hexdigest(), "raw_len": len(raw),
    }


def parse_reply_frame(raw: bytes) -> dict[str, Any]:
    d = _parse_envelope(raw)
    pkt_enc_hex = d.pop("packet_decoded")
    out = dict(d)
    out["packet_decoded_len"] = len(pkt_enc_hex)
    out["packet_decoded_sha256"] = hashlib.sha256(pkt_enc_hex).hexdigest()
    return out


def parse_request_frame(raw: bytes) -> dict[str, Any]:
    return _parse_envelope(raw)


# ---------------------------------------------------------------------------
# 用例 / 故障定义 / 作用域护栏
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class CaseSpec:
    cid: str
    title: str
    request_kind: str          # "g2" | "g3" | "unknown"
    fault: str                 # "none" | "g2_update_fail" | "g3_add_fail"
    expected_ident: int
    expected_recog: int
    marker_kind: str           # "g2_gold" | "g3_count" | "none"


CASES: list[CaseSpec] = [
    CaseSpec("T262-G2-normal", "G2 正常：索引命中，Update 成功仍回 1102/1",
             "g2", "none", DBR_SAVEHUMANRCD, 1, "g2_gold"),
    CaseSpec("T262-G2-update-fail", "G2 故障：characters UPDATE 触发器失败被吞仍回 1102/1（后态不写 Gold）",
             "g2", "g2_update_fail", DBR_SAVEHUMANRCD, 1, "g2_gold"),
    CaseSpec("T262-G3-normal", "G3 正常：索引缺失，自动建档成功回 1102/1",
             "g3", "none", DBR_SAVEHUMANRCD, 1, "g3_count"),
    CaseSpec("T262-G3-add-fail", "G3 故障：characters INSERT 触发器失败，索引仍缺失回 1100/0",
             "g3", "g3_add_fail", DBR_LOADHUMANRCD, 0, "g3_count"),
    CaseSpec("T262-FAIL-envelope", "可选边界：未知 ident 回 DBR_FAIL(2000)/0",
             "unknown", "none", DBR_FAIL, 0, "none"),
]

G2_ACCOUNT = "winplay0"
G2_CHAR_NAME = "winplay0"
G3_ACCOUNT = "wbd1acct"
G3_CHAR_NAME = "wbd1g3new"
FAULT_GOLD_MARKER = 424242
QUERY_ID = 7

FAULTS = {
    "g2_update_fail": {"trigger": "wbd1_g2_update_fail", "event": "UPDATE", "table": "characters"},
    "g3_add_fail": {"trigger": "wbd1_g3_add_fail", "event": "INSERT", "table": "characters"},
}


def validate_test_db(side: str, db: str) -> None:
    if side not in TEST_DB_ALLOW:
        raise ToolError(f"unknown side: {side}")
    if not TEST_DB_RE.match(db or ""):
        raise ToolError(f"测试库作用域拒绝：db={db!r}（只允许 mir2_test_db/_r / mir2_test_account/_r）")
    if db not in TEST_DB_ALLOW[side]:
        raise ToolError(f"测试库作用域拒绝：side={side} db={db!r} 不在 {TEST_DB_ALLOW[side]}")
    if db.startswith("mir2_db") or db in ("mir2_data", "mir2_account", "mysql"):
        raise ToolError(f"拒绝非测试库：{db!r}")


def validate_ident_arg(value: str, name: str) -> str:
    if not IDENT_RE.match(value or ""):
        raise ToolError(f"{name} 只允许 [A-Za-z0-9_]{{1,32}}：{value!r}")
    return value


def sql_quote(s: str) -> str:
    return "'" + s.replace("\\", "\\\\").replace("'", "''") + "'"


def _side_for_db(db: str) -> str:
    for side, dbs in TEST_DB_ALLOW.items():
        if db in dbs:
            return side
    raise ToolError(f"拒绝非白名单测试库：{db!r}")


def trigger_create_sql(db: str, fault: str) -> str:
    validate_test_db(_side_for_db(db), db)
    spec = FAULTS[fault]
    if spec["table"] != "characters":
        raise ToolError("trigger table 非白名单")
    return (
        f"CREATE TRIGGER `{spec['trigger']}` BEFORE {spec['event']} ON `{spec['table']}` "
        f"FOR EACH ROW SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = "
        f"{sql_quote('WB-D1 injected ' + spec['event'] + ' failure')}"
    )


def trigger_drop_sql(db: str, fault: str) -> str:
    validate_test_db(_side_for_db(db), db)
    spec = FAULTS[fault]
    return f"DROP TRIGGER IF EXISTS `{db}`.`{spec['trigger']}`"


def trigger_count_sql(db: str, fault: str) -> str:
    validate_test_db(_side_for_db(db), db)
    spec = FAULTS[fault]
    return (
        "SELECT COUNT(*) FROM information_schema.TRIGGERS "
        f"WHERE TRIGGER_SCHEMA={sql_quote(db)} AND TRIGGER_NAME={sql_quote(spec['trigger'])}"
    )


def build_case_request(case: CaseSpec, query_id: int = QUERY_ID) -> bytes:
    if case.request_kind == "g2":
        payload = encode_save_character_data(G2_ACCOUNT, G2_CHAR_NAME, gold=FAULT_GOLD_MARKER)
        return encode_request_frame(query_id, DB_SAVEHUMANRCD, payload)
    if case.request_kind == "g3":
        payload = encode_save_character_data(G3_ACCOUNT, G3_CHAR_NAME, gold=FAULT_GOLD_MARKER)
        return encode_request_frame(query_id, DB_SAVEHUMANRCD, payload)
    if case.request_kind == "unknown":
        # 合法大包 + 未知 ident(999)：通过 envelope/签名门后走 ProcessServerMsg default ⇒ DBR_FAIL
        payload = encode_save_character_data(G2_ACCOUNT, G2_CHAR_NAME, gold=FAULT_GOLD_MARKER)
        return encode_request_frame(query_id, 999, payload)
    raise ToolError(f"unknown request_kind: {case.request_kind}")


def check_reply_semantics(case: CaseSpec, raw: bytes, query_id: int = QUERY_ID) -> tuple[dict[str, Any], list[str]]:
    errors: list[str] = []
    try:
        parsed = parse_reply_frame(raw)
    except ToolError as e:
        return {"error": str(e)}, [f"reply parse: {e}"]
    if parsed.get("query_id") != query_id:
        errors.append(f"query_id={parsed.get('query_id')} != {query_id}")
    if parsed.get("ident") != case.expected_ident:
        errors.append(f"ident={parsed.get('ident')} != {case.expected_ident}")
    if parsed.get("recog") != case.expected_recog:
        errors.append(f"recog={parsed.get('recog')} != {case.expected_recog}")
    if parsed.get("param") != 0 or parsed.get("tag") != 0 or parsed.get("series") != 0:
        errors.append(f"param/tag/series={(parsed.get('param'), parsed.get('tag'), parsed.get('series'))} != zeros")
    if not parsed.get("packet_present"):
        errors.append("reply Packet 字段为 null（期望空数组 Some(0B)）")
    elif parsed.get("packet_enc_len") != 0:
        errors.append(f"packet_enc_len={parsed.get('packet_enc_len')} != 0 (错误应答应空体)")
    if not parsed.get("sign_ok"):
        errors.append("sign_ok=false")
    return parsed, errors


def evaluate_marker(case: CaseSpec, before: dict[str, Optional[str]],
                    after: dict[str, Optional[str]]) -> tuple[bool, list[str]]:
    errs: list[str] = []
    if case.marker_kind == "g2_gold":
        if before.get("gold") is None:
            errs.append("G2 前置角色不存在（baseline 无 winplay0）")
            return False, errs
        if case.fault == "g2_update_fail":
            if before["gold"] == str(FAULT_GOLD_MARKER):
                errs.append("G2 故障前置 Gold 已是 marker（无法证明未写）")
            if after.get("gold") != before.get("gold"):
                errs.append(f"G2 故障后 Gold={after.get('gold')} != before={before.get('gold')}（触发器未生效）")
        else:
            if after.get("gold") != str(FAULT_GOLD_MARKER):
                errs.append(f"G2 正常后 Gold={after.get('gold')} != {FAULT_GOLD_MARKER}")
    elif case.marker_kind == "g3_count":
        if before.get("char_count") != "0":
            errs.append(f"G3 前置角色计数={before.get('char_count')} != 0")
        if case.fault == "g3_add_fail":
            if after.get("char_count") != "0":
                errs.append(f"G3 故障后角色计数={after.get('char_count')} != 0（触发器未生效）")
        else:
            if after.get("char_count") != "1":
                errs.append(f"G3 正常后角色计数={after.get('char_count')} != 1")
        if after.get("index_count") != "0":
            errs.append(f"G3 后 characters_indexes 计数={after.get('index_count')} != 0")
    return not errs, errs


# ---------------------------------------------------------------------------
# 配置解析 / 作用域 / 计划
# ---------------------------------------------------------------------------

@dataclass
class DbConf:
    server_addr: str
    server_port: int
    db_name: str
    storeage: str


@dataclass
class SidePlan:
    side: str
    root: Path
    exe: Path
    conf: Path
    workdir: Path
    db_conf: DbConf
    start_argv: list[str]
    restore_script: Path
    baseline_dir: Path
    side_db: str


def parse_ini_text(text: str) -> dict[str, dict[str, str]]:
    out: dict[str, dict[str, str]] = {}
    sec = ""
    for raw in text.splitlines():
        line = raw.strip().lstrip("\ufeff")
        if not line or line.startswith(";") or line.startswith("#"):
            continue
        if line.startswith("[") and line.endswith("]"):
            sec = line[1:-1].strip().lower()
            out.setdefault(sec, {})
            continue
        if "=" in line:
            k, v = line.split("=", 1)
            out.setdefault(sec, {})[k.strip().lower()] = v.strip()
    return out


def extract_db_name(conn: str) -> str:
    m = re.search(r"(?:^|;)\s*database\s*=\s*([^;]+)", conn, re.IGNORECASE)
    if not m:
        return ""
    return m.group(1).strip().strip("`\"'")


def parse_dbsvr_conf(path: Path) -> DbConf:
    raw = path.read_bytes()
    try:
        text = raw.decode("utf-8-sig")
    except UnicodeDecodeError:
        text = raw.decode("gb18030", errors="replace")
    ini = parse_ini_text(text)
    setup = ini.get("setup", {})
    database = ini.get("database", {})
    try:
        port = int(setup.get("serverport", "").strip())
    except ValueError:
        raise ToolError(f"dbsvr.conf ServerPort 非法：{path}") from None
    addr = setup.get("serveraddr", "").strip()
    if not (1 <= port <= 65535) or addr not in ("127.0.0.1", "0.0.0.0", "localhost"):
        raise ToolError(f"dbsvr.conf ServerAddr/ServerPort 拒绝：{addr}:{port}")
    db_name = extract_db_name(database.get("connctionstring", ""))
    return DbConf(server_addr="127.0.0.1" if addr in ("0.0.0.0", "localhost") else addr,
                  server_port=port, db_name=db_name,
                  storeage=database.get("storeage", "").strip())


def build_side_plan(side: str, args: argparse.Namespace) -> SidePlan:
    conf_root = Path(args.conformance_root)
    baseline_dir = Path(args.baseline_dir) if args.baseline_dir else conf_root / "baseline"
    if side == "csharp":
        root = Path(args.csharp_root) if args.csharp_root else conf_root / "csharp-root"
        exe = root / "DBSrv" / "DBSrv.exe"
        conf = root / "DBSrv" / "dbsvr.conf"
        workdir = root / "DBSrv"
        restore = REPO_ROOT / "tools" / "window" / "restore-baseline.sh"
        start_argv = [str(exe)]
    elif side == "rust":
        root = Path(args.rust_root) if args.rust_root else conf_root / "rust-root"
        exe = Path(args.rust_exe) if args.rust_exe else REPO_ROOT / "mir2-rs" / "target" / "release" / "mir2-server.exe"
        conf = root / "DBSrv" / "dbsvr.conf"
        workdir = root / "DBSrv"
        restore = REPO_ROOT / "tools" / "window" / "restore-baseline-r.sh"
        start_argv = [str(exe), "db-srv", str(conf)]
    else:
        raise ToolError(f"unknown side: {side}")
    if not conf.is_file():
        raise ToolError(f"缺 dbsvr.conf：{conf}")
    dbc = parse_dbsvr_conf(conf)
    validate_test_db(side, dbc.db_name)
    if dbc.storeage.lower() != "mysql":
        raise ToolError(f"Storeage 非 MySQL：{dbc.storeage!r}")
    if not exe.is_file():
        raise ToolError(f"缺 DBSrv 可执行件：{exe}")
    if not restore.is_file():
        raise ToolError(f"缺基线恢复脚本：{restore}")
    return SidePlan(side, root, exe, conf, workdir, dbc, start_argv, restore, baseline_dir, dbc.db_name)


def redact_text(text: str, secrets: Iterable[str] = ()) -> str:
    out = text
    for s in secrets:
        if s:
            out = out.replace(s, "***")
    out = re.sub(r"(?i)(password|pwd)\s*=\s*[^;\s]+", r"\1=***", out)
    out = re.sub(r"(?i)(--password=)\S+", r"\1***", out)
    return out


def redact_file(path: Path, secrets: Iterable[str] = ()) -> None:
    try:
        text = path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return
    clean = redact_text(text, secrets)
    if clean != text:
        path.write_text(clean, encoding="utf-8")


def safe_argv_for_log(argv: list[str]) -> list[str]:
    out = []
    for a in argv:
        a2 = re.sub(r"(?i)^(--password=).*", r"\1***", a)
        a2 = re.sub(r"(?i)((?:password|pwd)=)[^;\s]+", r"\1***", a2)
        out.append(a2)
    return out


# ---------------------------------------------------------------------------
# MySQL / 进程 / 基线（真实运行路径）
# ---------------------------------------------------------------------------

def _mysql_env(args: argparse.Namespace) -> dict[str, str]:
    env = os.environ.copy()
    pw = getattr(args, "mysql_password", "") or ""
    if pw:
        env["MYSQL_PWD"] = pw
    else:
        env.pop("MYSQL_PWD", None)
    return env


def mysql_run(args: argparse.Namespace, db: str, sql: str, timeout: int = 90) -> str:
    if db not in (TEST_DB_ALLOW["csharp"] + TEST_DB_ALLOW["rust"]):
        raise ToolError(f"mysql_run 作用域拒绝 db={db!r}")
    argv = [
        args.mysql, "-h", args.mysql_host, "-P", str(args.mysql_port),
        "-u", args.mysql_user, "--default-character-set=utf8mb4",
        "--batch", "--raw", "--skip-column-names", "-D", db, "-e", sql,
    ]
    try:
        p = subprocess.run(argv, capture_output=True, text=True, encoding="utf-8",
                           errors="replace", timeout=timeout, env=_mysql_env(args))
    except (OSError, subprocess.TimeoutExpired) as e:
        raise ToolError(f"mysql 执行失败：{type(e).__name__}") from None
    if p.returncode != 0:
        err = redact_text((p.stderr or "").strip()[-500:], [getattr(args, "mysql_password", "") or ""])
        raise ToolError(f"mysql rc={p.returncode} db={db}: {err}")
    return p.stdout


def mysql_scalar(args: argparse.Namespace, db: str, sql: str) -> str:
    out = mysql_run(args, db, sql).strip()
    if "\n" in out:
        raise ToolError("mysql_scalar 返回多行")
    return out


def restore_baseline(args: argparse.Namespace, plan: SidePlan, out_dir: Optional[Path]) -> None:
    if not args.bash or not Path(args.bash).is_file():
        raise ToolError(f"缺 Git bash：{args.bash}")
    if not plan.baseline_dir.is_dir():
        raise ToolError(f"缺基线目录：{plan.baseline_dir}")
    argv = [args.bash, str(plan.restore_script), str(plan.baseline_dir)]
    env = _mysql_env(args)
    env["MIR2_MYSQL"] = args.mysql
    env["MIR2_CONFORMANCE_ROOT"] = str(Path(args.conformance_root))
    try:
        p = subprocess.run(argv, capture_output=True, text=True, encoding="utf-8",
                           errors="replace", timeout=300, env=env)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise ToolError(f"baseline restore 执行失败：{type(e).__name__}") from None
    if out_dir is not None:
        out_dir.mkdir(parents=True, exist_ok=True)
        (out_dir / "baseline_restore.log").write_text(
            f"---- restore rc={p.returncode} ----\n{p.stdout}{p.stderr}", encoding="utf-8")
        redact_file(out_dir / "baseline_restore.log", [getattr(args, "mysql_password", "") or ""])
    if p.returncode != 0:
        raise ToolError(f"baseline restore rc={p.returncode} side={plan.side}")


def snapshot_db(args: argparse.Namespace, db: str, out_path: Path) -> dict[str, Any]:
    lines: list[str] = []
    per_table: dict[str, str] = {}
    for table, cols, order in SNAPSHOT_TABLES:
        col_sql = ",".join(f"`{c}`" for c in cols)
        order_sql = ",".join(f"`{c}`" for c in order)
        sql = f"SELECT {col_sql} FROM `{table}` ORDER BY {order_sql}"
        data = mysql_run(args, db, sql)
        block = f"## {table}\n" + data
        if data and not data.endswith("\n"):
            block += "\n"
        lines.append(block)
        per_table[table] = hashlib.sha256(block.encode("utf-8")).hexdigest()
    text = "".join(lines)
    out_path.write_text(text, encoding="utf-8")
    return {"sha256": hashlib.sha256(text.encode("utf-8")).hexdigest(),
            "bytes": len(text.encode("utf-8")), "tables": per_table}


def wait_port(host: str, port: int, proc: subprocess.Popen[bytes], timeout_s: float) -> None:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            raise ToolError(f"DBSrv 提前退出 rc={proc.returncode}")
        try:
            with socket.create_connection((host, port), timeout=0.25):
                return
        except OSError:
            time.sleep(0.1)
    raise ToolError(f"DBSrv 端口未就绪：{host}:{port}（{timeout_s}s）")


def start_dbsrv(plan: SidePlan, case_dir: Path, args: argparse.Namespace):
    case_dir.mkdir(parents=True, exist_ok=True)
    out_f = open(case_dir / "dbsrv.out.log", "wb")
    err_f = open(case_dir / "dbsrv.err.log", "wb")
    flags = getattr(subprocess, "CREATE_NO_WINDOW", 0) if os.name == "nt" else 0
    proc: Optional[subprocess.Popen[bytes]] = None
    try:
        proc = subprocess.Popen(plan.start_argv, cwd=str(plan.workdir),
                                stdout=out_f, stderr=err_f, creationflags=flags)
        wait_port(plan.db_conf.server_addr, plan.db_conf.server_port, proc, args.start_timeout_s)
        if args.startup_settle_s > 0:
            time.sleep(args.startup_settle_s)
        if proc.poll() is not None:
            raise ToolError(f"DBSrv settle 后退出 rc={proc.returncode}")
        return proc, (out_f, err_f)
    except Exception:
        if proc is not None and proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
        out_f.close()
        err_f.close()
        raise


def stop_dbsrv(proc: Optional[subprocess.Popen[bytes]], files: tuple[Any, ...]) -> None:
    try:
        if proc is not None and proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)
    finally:
        for f in files:
            try:
                f.close()
            except Exception:
                pass


def send_raw_request(host: str, port: int, frame: bytes, timeout_s: float = 10.0) -> bytes:
    with socket.create_connection((host, port), timeout=timeout_s) as s:
        s.settimeout(timeout_s)
        s.sendall(frame)
        head = b""
        while len(head) < PACKET_HEADER_LEN:
            chunk = s.recv(PACKET_HEADER_LEN - len(head))
            if not chunk:
                raise ToolError("DBSrv 在 6B 头前关闭连接")
            head += chunk
        code, plen = struct.unpack("<IH", head)
        if code != PACKET_CODE:
            raise ToolError(f"DBSrv 应答帧头 PacketCode 非法：{code:#x}")
        body = b""
        while len(body) < plen:
            chunk = s.recv(min(65536, plen - len(body)))
            if not chunk:
                raise ToolError(f"DBSrv 应答体截断：{len(body)}/{plen}")
            body += chunk
        return head + body


def read_markers(args: argparse.Namespace, db: str, case: CaseSpec) -> dict[str, Optional[str]]:
    if case.marker_kind == "g2_gold":
        sql = f"SELECT Gold FROM `characters` WHERE ChrName={sql_quote(G2_CHAR_NAME)} ORDER BY Id LIMIT 1"
        val = mysql_scalar(args, db, sql)
        return {"gold": val if val != "" else None}
    if case.marker_kind == "g3_count":
        q1 = f"SELECT COUNT(*) FROM `characters` WHERE ChrName={sql_quote(G3_CHAR_NAME)}"
        q2 = f"SELECT COUNT(*) FROM `characters_indexes` WHERE ChrName={sql_quote(G3_CHAR_NAME)}"
        return {"char_count": mysql_scalar(args, db, q1),
                "index_count": mysql_scalar(args, db, q2)}
    return {}


def run_case_side(args: argparse.Namespace, plan: SidePlan, case: CaseSpec,
                  out_dir: Path) -> dict[str, Any]:
    side_dir = out_dir / plan.side / case.cid
    side_dir.mkdir(parents=True, exist_ok=True)
    request = build_case_request(case)
    (side_dir / "request.hex").write_text(request.hex() + "\n", encoding="utf-8")
    result: dict[str, Any] = {
        "side": plan.side, "case": case.cid, "db": plan.side_db,
        "server_port": plan.db_conf.server_port,
        "request_sha256": hashlib.sha256(request).hexdigest(),
        "request_len": len(request),
        "errors": [], "trigger": None,
    }
    proc = None
    files: tuple[Any, ...] = ()
    trigger_created = False
    restored_before = False
    try:
        restore_baseline(args, plan, side_dir)
        restored_before = True
        before_markers = read_markers(args, plan.side_db, case)
        result["markers_before"] = before_markers
        if case.marker_kind == "g2_gold" and before_markers.get("gold") is None:
            raise ToolError("G2 baseline 缺 winplay0 角色")
        if case.marker_kind == "g3_count" and before_markers.get("char_count") != "0":
            raise ToolError("G3 前置角色已存在（baseline 不干净）")
        proc, files = start_dbsrv(plan, side_dir, args)
        if case.fault != "none":
            mysql_run(args, plan.side_db, trigger_create_sql(plan.side_db, case.fault))
            trigger_created = True
            n = mysql_scalar(args, plan.side_db, trigger_count_sql(plan.side_db, case.fault))
            if n != "1":
                raise ToolError(f"触发器创建后读回计数={n}（期望 1）")
            result["trigger"] = {"name": FAULTS[case.fault]["trigger"],
                                 "event": FAULTS[case.fault]["event"],
                                 "table": "characters", "created": True}
        result["db_before"] = snapshot_db(args, plan.side_db, side_dir / "db_before.tsv")
        # probe reply should contain no password; use sanitized error
        reply = send_raw_request(plan.db_conf.server_addr, plan.db_conf.server_port,
                                 request, timeout_s=args.reply_timeout_s)
        (side_dir / "reply.hex").write_text(reply.hex() + "\n", encoding="utf-8")
        parsed, sem_errs = check_reply_semantics(case, reply)
        (side_dir / "reply_decoded.json").write_text(
            json.dumps(parsed, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        if sem_errs:
            result["errors"].extend(sem_errs)
        result["reply"] = {"sha256": hashlib.sha256(reply).hexdigest(), "len": len(reply),
                           "ident": parsed.get("ident"), "recog": parsed.get("recog"),
                           "query_id": parsed.get("query_id"), "sign_ok": parsed.get("sign_ok")}
        result["reply_raw_hex"] = reply.hex()
        after_markers = read_markers(args, plan.side_db, case)
        result["markers_after"] = after_markers
        marker_ok, marker_errs = evaluate_marker(case, before_markers, after_markers)
        if not marker_ok:
            result["errors"].extend(marker_errs)
        result["db_after"] = snapshot_db(args, plan.side_db, side_dir / "db_after.tsv")
        result["marker_ok"] = marker_ok
        result["reply_ok"] = not sem_errs
    except Exception as e:
        result["errors"].append(redact_text(str(e), [getattr(args, "mysql_password", "") or ""]))
    finally:
        stop_dbsrv(proc, files)
        for lf in (side_dir / "dbsrv.out.log", side_dir / "dbsrv.err.log"):
            redact_file(lf, [getattr(args, "mysql_password", "") or ""])
        if trigger_created:
            try:
                mysql_run(args, plan.side_db, trigger_drop_sql(plan.side_db, case.fault))
                n = mysql_scalar(args, plan.side_db, trigger_count_sql(plan.side_db, case.fault))
                result["trigger_after_drop_count"] = n
                if n != "0":
                    result["errors"].append(f"触发器清理后计数={n}")
            except Exception as e:
                result["errors"].append(f"触发器清理失败：{e}")
        if restored_before:
            try:
                restore_baseline(args, plan, None)
            except Exception as e:
                result["errors"].append(f"case 后基线恢复失败：{e}")
        result["ok"] = not result["errors"]
    (side_dir / "case.json").write_text(json.dumps(result, ensure_ascii=False, indent=2, sort_keys=True)
                                        + "\n", encoding="utf-8")
    return result


def compare_side_results(cases: list[CaseSpec],
                         results: dict[str, dict[str, dict[str, Any]]]) -> dict[str, Any]:
    comp: dict[str, Any] = {"format": "wb-d1-db-error-reply-compare/1", "cases": {}, "ok": False}
    all_ok = True
    for c in cases:
        rc = results.get("csharp", {}).get(c.cid)
        rr = results.get("rust", {}).get(c.cid)
        if not rc or not rr:
            comp["cases"][c.cid] = {"ok": False, "errors": ["缺一侧结果"]}
            all_ok = False
            continue
        errs: list[str] = []
        if rc.get("errors"):
            errs += [f"csharp: {e}" for e in rc["errors"]]
        if rr.get("errors"):
            errs += [f"rust: {e}" for e in rr["errors"]]
        cr = rc.get("reply_raw_hex")
        rr_raw = rr.get("reply_raw_hex")
        reply_equal = cr is not None and rr_raw is not None and cr == rr_raw
        if not reply_equal:
            errs.append("reply bytes csharp != rust")
        after_equal = False
        if rc.get("db_after") and rr.get("db_after"):
            after_equal = rc["db_after"].get("sha256") == rr["db_after"].get("sha256")
            if not after_equal:
                errs.append("db_after snapshot sha256 csharp != rust")
        else:
            errs.append("缺 db_after snapshot")
        before_equal = False
        if rc.get("db_before") and rr.get("db_before"):
            before_equal = rc["db_before"].get("sha256") == rr["db_before"].get("sha256")
            if not before_equal:
                errs.append("db_before snapshot sha256 csharp != rust")
        else:
            errs.append("缺 db_before snapshot")
        ok = (not errs) and reply_equal and after_equal and before_equal
        all_ok = all_ok and ok
        comp["cases"][c.cid] = {
            "title": c.title, "ok": ok, "errors": errs,
            "reply_bytes_equal": reply_equal,
            "reply_csharp_sha256": (rc.get("reply") or {}).get("sha256"),
            "reply_rust_sha256": (rr.get("reply") or {}).get("sha256"),
            "db_before_sha256_csharp": (rc.get("db_before") or {}).get("sha256"),
            "db_before_sha256_rust": (rr.get("db_before") or {}).get("sha256"),
            "db_before_equal": before_equal,
            "db_after_sha256_csharp": (rc.get("db_after") or {}).get("sha256"),
            "db_after_sha256_rust": (rr.get("db_after") or {}).get("sha256"),
            "db_after_equal": after_equal,
            "marker_ok": {"csharp": rc.get("marker_ok"), "rust": rr.get("marker_ok")},
        }
    ids = {c.cid for c in cases}
    pair_results = []
    need = {"T262-G2-normal", "T262-G2-update-fail", "T262-G3-normal", "T262-G3-add-fail"}
    if need.issubset(ids):
        for side in ("csharp", "rust"):
            g2n = results.get(side, {}).get("T262-G2-normal", {})
            g2f = results.get(side, {}).get("T262-G2-update-fail", {})
            g3n = results.get(side, {}).get("T262-G3-normal", {})
            g3f = results.get(side, {}).get("T262-G3-add-fail", {})
            g2_eff = ((g2n.get("markers_after") or {}).get("gold") == str(FAULT_GOLD_MARKER)
                      and (g2f.get("markers_after") or {}).get("gold") != str(FAULT_GOLD_MARKER))
            g3_reply_change = ((g3n.get("reply") or {}).get("ident") == DBR_SAVEHUMANRCD and
                               (g3f.get("reply") or {}).get("ident") == DBR_LOADHUMANRCD)
            g3_count_change = ((g3n.get("markers_after") or {}).get("char_count") == "1" and
                               (g3f.get("markers_after") or {}).get("char_count") == "0")
            pair_results.append({"side": side, "g2_fault_effect": g2_eff,
                                 "g3_reply_changed_by_fault": g3_reply_change,
                                 "g3_count_changed_by_fault": g3_count_change})
            all_ok = all_ok and g2_eff and g3_reply_change and g3_count_change
    else:
        pair_results.append({"skipped": "red-green pair checks require G2/G3 normal+failed cases"})
    comp["red_green"] = pair_results
    comp["ok"] = all_ok
    return comp


# ---------------------------------------------------------------------------
# dry-run / CLI
# ---------------------------------------------------------------------------

def selected_cases(args: argparse.Namespace) -> list[CaseSpec]:
    if not args.case:
        return list(CASES)
    by_id = {c.cid: c for c in CASES}
    out = []
    for cid in args.case:
        if cid not in by_id:
            raise ToolError(f"未知 case：{cid}（可选 {', '.join(by_id)}）")
        out.append(by_id[cid])
    return out


def selected_sides(args: argparse.Namespace) -> list[str]:
    if args.side == "both":
        return ["csharp", "rust"]
    return [args.side]


def print_dry_run(args: argparse.Namespace) -> int:
    cases = selected_cases(args)
    sides = selected_sides(args)
    plans = {s: build_side_plan(s, args) for s in sides}
    print("WB-D1 DB ERROR REPLY COMPARE (dry-run; no DB/ports/process/out)")
    for s in sides:
        p = plans[s]
        print(f"SIDE {s} root={p.root} exe={p.exe} conf={p.conf}")
        print(f"  db={p.db_conf.db_name} port={p.db_conf.server_port} addr={p.db_conf.server_addr}")
        print(f"  start_argv={safe_argv_for_log(p.start_argv)} cwd={p.workdir}")
        print(f"  restore={safe_argv_for_log([args.bash, str(p.restore_script), str(p.baseline_dir)])}")
    print(f"CASES {len(cases)}: {', '.join(c.cid for c in cases)}")
    for c in cases:
        req = build_case_request(c)
        print(f"CASE {c.cid} request_len={len(req)} request_sha256={hashlib.sha256(req).hexdigest()} "
              f"expected=({c.expected_ident},{c.expected_recog}) fault={c.fault}")
        if c.fault != "none":
            for s in sides:
                print(f"  fault_sql[{s}]={trigger_create_sql(plans[s].side_db, c.fault)}")
    print("DRY_RUN_OK")
    return 0


def run_real(args: argparse.Namespace) -> int:
    if not args.out:
        raise ToolError("实跑必须给 --out <证据目录>")
    out = Path(args.out)
    cases = selected_cases(args)
    sides = selected_sides(args)
    plans = {s: build_side_plan(s, args) for s in sides}
    out.mkdir(parents=True, exist_ok=True)
    results: dict[str, dict[str, dict[str, Any]]] = {s: {} for s in sides}
    for s in sides:
        for c in cases:
            results[s][c.cid] = run_case_side(args, plans[s], c, out)
    if set(sides) == {"csharp", "rust"}:
        comp = compare_side_results(cases, results)
        (out / "compare.json").write_text(json.dumps(comp, ensure_ascii=False, indent=2, sort_keys=True)
                                          + "\n", encoding="utf-8")
        lines = [f"WB-D1 compare ok={comp['ok']}"]
        for cid, row in comp["cases"].items():
            lines.append(f"  {cid}: ok={row['ok']} reply_equal={row.get('reply_bytes_equal')} "
                         f"db_after_equal={row.get('db_after_equal')} errors={row.get('errors')}")
        lines.append(f"  red_green={comp.get('red_green')}")
        (out / "README.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
        print("\n".join(lines))
        return 0 if comp["ok"] else 1
    ok = all(r.get("ok") for s in sides for r in results[s].values())
    (out / "SUMMARY.json").write_text(json.dumps(results, ensure_ascii=False, indent=2, sort_keys=True)
                                       + "\n", encoding="utf-8")
    print(f"WB-D1 single-side ok={ok}")
    return 0 if ok else 1


# ---------------------------------------------------------------------------
# selftest（纯离线：无 MySQL / 无进程 / 无端口）
# ---------------------------------------------------------------------------

def _mp_read_i32(buf: bytes, pos: int) -> tuple[int, int]:
    if pos + 4 > len(buf):
        raise ValueError("truncated")
    return struct.unpack_from("<i", buf, pos)[0], pos + 4


def _mp_read_string(buf: bytes, pos: int) -> tuple[Optional[str], int]:
    n, pos = _mp_read_i32(buf, pos)
    if n == -1:
        return None, pos
    raw = buf[pos:pos + n * 2]
    if len(raw) != n * 2:
        raise ValueError("truncated string")
    return raw.decode("utf-16-le"), pos + n * 2


def _mp_skip_bytes_or_null(buf: bytes, pos: int) -> tuple[int, int]:
    n, pos = _mp_read_i32(buf, pos)
    if n == -1:
        return -1, pos
    if n < 0 or pos + n > len(buf):
        raise ValueError("bad bytes")
    return n, pos + n


def _selftest_samples(tmp: Path) -> list[tuple[bool, str, str]]:
    checks: list[tuple[bool, str, str]] = []

    def ck(cond: bool, name: str, detail: str = "") -> None:
        checks.append((bool(cond), name, detail))

    # 1) EDCode + 独立请求编码器：对齐仓内 oracle 帧基准
    fixture = (REPO_ROOT / "mir2-rs/bins/game-svr/tests/fixtures/db_request_oracle.txt")
    frame_hex = ""
    if fixture.is_file():
        for line in fixture.read_text(encoding="utf-8").splitlines():
            m = re.search(r"(?:^|\s)frame=([0-9a-fA-F]+)", line)
            if m:
                frame_hex = m.group(1).strip()
                break
    want = bytes.fromhex(frame_hex) if frame_hex else b""
    got = encode_load_request(7, "loadbot1", "lb1a", "127.0.0.1", 2)
    ck(bool(want) and got == want, "EDCode/信封/独立编码器 == 仓内 DB_LOAD oracle 基准帧",
       f"want_len={len(want)} got_len={len(got)}")

    # 2) SaveCharacterData 编码结构 + 请求解析往返
    save = encode_save_character_data(G2_ACCOUNT, G2_CHAR_NAME, gold=FAULT_GOLD_MARKER)
    ok_struct = save[:1] == b"\x03"
    pos = 1
    acc, pos = _mp_read_string(save, pos)
    chrname, pos = _mp_read_string(save, pos)
    cdi_hdr = save[pos]
    pos += 1
    rh_hdr = save[pos]
    pos += 1
    rh_s, pos = _mp_read_string(save, pos)      # s_account None
    rh_name, pos = _mp_read_string(save, pos)   # Name
    ok_struct = ok_struct and (acc == G2_ACCOUNT) and (chrname == G2_CHAR_NAME) and \
        cdi_hdr == 2 and rh_hdr == 7 and rh_s is None and rh_name == G2_CHAR_NAME
    ck(ok_struct, "SaveCharacterData 独立编码字段序/头(3,2,7)", f"len={len(save)}")

    req = build_case_request(CASES[0])
    pr = parse_request_frame(req)
    ck(pr["ident"] == DB_SAVEHUMANRCD and pr["query_id"] == QUERY_ID and pr["sign_ok"]
       and pr["packet_decoded"] == save,
       "Save 请求信封独立解析往返（ident/qid/sign/packet）",
       f"ident={pr['ident']} sign_ok={pr['sign_ok']} pkt={len(pr['packet_decoded'])}")

    # 3) 应答语义/签名：合成 reply（独立于生产解析器构造）并测变异必红
    def synth_reply(ident: int, recog: int, qid: int = QUERY_ID, packet: bytes = b"") -> bytes:
        msg_enc = edcode_encode(encode_server_request_message(ident, recog))
        pkt_enc = edcode_encode(packet)
        sign_enc = edcode_encode(struct.pack("<I", (((len(msg_enc) + len(pkt_enc) + 6) & 0xFFFF) << 16)
                                             | ((qid ^ 170) & 0xFFFF)))
        body = b"".join([b"\x04", _i32(qid), mp_bytes(msg_enc), mp_bytes(pkt_enc), mp_bytes(sign_enc)])
        return struct.pack("<IH", PACKET_CODE, len(body)) + body

    g2_ok = synth_reply(DBR_SAVEHUMANRCD, 1)
    p, errs = check_reply_semantics(CASES[0], g2_ok)
    ck(not errs and p.get("ident") == DBR_SAVEHUMANRCD, "合成 1102/1 应答语义通过（G2）", str(errs))
    bad = bytearray(g2_ok)
    bad[-1] ^= 0x01
    _, errs_bad = check_reply_semantics(CASES[0], bytes(bad))
    ck(bool(errs_bad), "变异 1 字节应答必红（sign/解析）", f"{errs_bad[:2]}")
    _, errs_rec = check_reply_semantics(CASES[1], synth_reply(DBR_SAVEHUMANRCD, 0))
    ck(bool(errs_rec), "recog 变异必红（不放宽 recog）", f"{errs_rec[:1]}")
    g3_ok = synth_reply(DBR_LOADHUMANRCD, 0)
    p3, e3 = check_reply_semantics(CASES[3], g3_ok)
    ck(not e3 and p3.get("ident") == DBR_LOADHUMANRCD, "合成 1100/0 应答语义通过（G3 故障）", str(e3))
    _, e_bad_pkt = check_reply_semantics(CASES[3], synth_reply(DBR_LOADHUMANRCD, 0, packet=b"X"))
    ck(bool(e_bad_pkt), "错误应答带业务体必红（packet_enc_len != 0）", str(e_bad_pkt[:1]))
    pf, efail = check_reply_semantics(CASES[4], synth_reply(DBR_FAIL, 0))
    ck(not efail and pf.get("ident") == DBR_FAIL, "合成 DBR_FAIL(2000)/0 应答语义通过（可选边界）", str(efail))

    # 4) marker 红→绿判定
    okn, en = evaluate_marker(CASES[0], {"gold": "100"}, {"gold": str(FAULT_GOLD_MARKER)})
    okf, ef = evaluate_marker(CASES[1], {"gold": "100"}, {"gold": "100"})
    ck(okn and okf, "G2 正常/故障 marker 判定绿", f"{en}/{ef}")
    _, e_eff = evaluate_marker(CASES[1], {"gold": "100"}, {"gold": str(FAULT_GOLD_MARKER)})
    ck(bool(e_eff), "G2 故障未生效（Gold 被写）必红", str(e_eff[:1]))
    ok3n, e3n = evaluate_marker(CASES[2], {"char_count": "0", "index_count": "0"},
                                {"char_count": "1", "index_count": "0"})
    ok3f, e3f = evaluate_marker(CASES[3], {"char_count": "0", "index_count": "0"},
                                {"char_count": "0", "index_count": "0"})
    ck(ok3n and ok3f, "G3 正常/故障 marker 判定绿", f"{e3n}/{e3f}")
    _, e3_bad = evaluate_marker(CASES[3], {"char_count": "0", "index_count": "0"},
                                {"char_count": "1", "index_count": "0"})
    ck(bool(e3_bad), "G3 故障未生效（角色被建）必红", str(e3_bad[:1]))

    # 5) 作用域 fail-closed + 触发器 SQL
    scope_ok = True
    try:
        validate_test_db("csharp", "mir2_test_db")
        validate_test_db("rust", "mir2_test_db_r")
        validate_test_db("rust", "mir2_test_account_r")
    except ToolError:
        scope_ok = False
    ck(scope_ok, "测试库白名单正例通过", "")
    for side, db in [("csharp", "mir2_db"), ("rust", "mir2_test_db"), ("csharp", "mir2_test_db_r"),
                     ("csharp", "mir2_data"), ("rust", "mysql")]:
        rejected = False
        try:
            validate_test_db(side, db)
        except ToolError:
            rejected = True
        ck(rejected, f"作用域负例拒绝 {side}/{db}", "")
    trig_ok = "BEFORE UPDATE" in trigger_create_sql("mir2_test_db", "g2_update_fail") and \
        "BEFORE INSERT" in trigger_create_sql("mir2_test_db_r", "g3_add_fail")
    ck(trig_ok, "触发器 SQL 生成（仅 characters UPDATE/INSERT）", "")
    prod_rej = False
    try:
        trigger_create_sql("mir2_db", "g2_update_fail")
    except ToolError:
        prod_rej = True
    ck(prod_rej, "触发器 SQL 拒绝生产库 mir2_db", "")

    # 6) 比较器：同 bytes/快照绿，reply 字节差异红，快照差异红
    def fake(cid: str, raw_hex: str, snap: str) -> dict[str, Any]:
        return {"reply_raw_hex": raw_hex, "reply": {"sha256": hashlib.sha256(bytes.fromhex(raw_hex)).hexdigest()},
                "db_before": {"sha256": snap}, "db_after": {"sha256": snap},
                "errors": [], "marker_ok": True,
                "markers_after": {"gold": str(FAULT_GOLD_MARKER), "char_count": "1"}}

    c = CASES[4]  # FAIL-envelope no marker
    same = {"csharp": {c.cid: fake(c.cid, "001122", "s")}, "rust": {c.cid: fake(c.cid, "001122", "s")}}
    comp_same = compare_side_results([c], same)
    ck(comp_same["ok"], "比较器：同 reply bytes+同快照 => PASS", str(comp_same["cases"][c.cid]["errors"]))
    diff = {"csharp": {c.cid: fake(c.cid, "001122", "s")}, "rust": {c.cid: fake(c.cid, "001123", "s")}}
    comp_diff = compare_side_results([c], diff)
    ck(not comp_diff["ok"], "比较器：reply 字节差 1 字节 => RED", "")
    diff_snap = {"csharp": {c.cid: fake(c.cid, "001122", "s1")}, "rust": {c.cid: fake(c.cid, "001122", "s2")}}
    comp_snap = compare_side_results([c], diff_snap)
    ck(not comp_snap["ok"], "比较器：db_after 快照差异 => RED", "")

    # 7) 凭据 redact
    txt = "server=127.0.0.1;uid=root;pwd=TOPSECRET;database=mir2_test_db; --password=TOPSECRET"
    red = redact_text(txt, ["TOPSECRET"])
    ck("TOPSECRET" not in red, "redact_text 不泄漏密码", red)

    # 8) 配置解析（临时假 conf，带假密码；不连库）
    td = tmp / "confcase"
    td.mkdir(parents=True, exist_ok=True)
    cf = td / "dbsvr.conf"
    cf.write_text("[Setup]\nServerAddr=0.0.0.0\nServerPort=16000\n[DataBase]\nStoreage=MySQL\n"
                  "ConnctionString=server=127.0.0.1;uid=root;pwd=FAKEPASS;database=mir2_test_db_r;\n",
                  encoding="utf-8")
    dc = parse_dbsvr_conf(cf)
    ck(dc.server_addr == "127.0.0.1" and dc.server_port == 16000 and dc.db_name == "mir2_test_db_r"
       and dc.storeage.lower() == "mysql", "parse_dbsvr_conf 字段解析", str(dc))

    return checks


def run_selftest() -> int:
    with tempfile.TemporaryDirectory(prefix="wbd1-selftest-") as td:
        checks = _selftest_samples(Path(td))
    passed = sum(1 for ok, _, _ in checks if ok)
    for ok, name, detail in checks:
        print(("PASS " if ok else "FAIL ") + name + ((" :: " + detail) if detail and not ok else ""))
    print(f"WB-D1 db_error_reply_compare selftest: {'GREEN' if passed == len(checks) else 'RED'} "
          f"({passed}/{len(checks)})")
    return 0 if passed == len(checks) else 1


def build_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(description="WB-D1 T-262 DBSrv 6000 DB error reply raw-byte comparator")
    ap.add_argument("--selftest", action="store_true", help="纯离线自测（无 MySQL/进程/端口）")
    ap.add_argument("--dry-run", action="store_true", help="只打印计划（不连库/不起进程/不建 out）")
    ap.add_argument("--out", default="", help="证据输出目录（实跑必填）")
    ap.add_argument("--conformance-root", default=os.environ.get("MIR2_CONFORMANCE_ROOT", "E:/tmp/conformance"))
    ap.add_argument("--csharp-root", default="")
    ap.add_argument("--rust-root", default="")
    ap.add_argument("--rust-exe", default="")
    ap.add_argument("--baseline-dir", default="")
    ap.add_argument("--mysql", default=os.environ.get("MIR2_MYSQL", DEFAULT_MYSQL))
    ap.add_argument("--mysql-host", default="127.0.0.1")
    ap.add_argument("--mysql-port", type=int, default=3306)
    ap.add_argument("--mysql-user", default="root")
    ap.add_argument("--bash", default=DEFAULT_BASH)
    ap.add_argument("--side", choices=["both", "csharp", "rust"], default="both")
    ap.add_argument("--case", action="append", default=None)
    ap.add_argument("--start-timeout-s", type=float, default=30.0)
    ap.add_argument("--startup-settle-s", type=float, default=0.5)
    ap.add_argument("--reply-timeout-s", type=float, default=10.0)
    return ap


def main(argv: Optional[list[str]] = None) -> int:
    ap = build_parser()
    args = ap.parse_args(argv)
    args.mysql_password = os.environ.get("MIR2_MYSQL_PASSWORD", "")
    if args.selftest:
        return run_selftest()
    try:
        if args.dry_run:
            return print_dry_run(args)
        return run_real(args)
    except ToolError as e:
        print("RED: " + redact_text(str(e), [args.mysql_password]), file=sys.stderr)
        return 2
    except KeyboardInterrupt:
        print("RED: interrupted", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
