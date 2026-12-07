#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""pcapng_811.py — 从 pktmon 抓包（etl -> pcapng）里提取 s2c 811 SM_ADJUST_BONUS 帧。

窗口用途（卡 `client-ability-layout`，2026-12-06）：在**不改栈、不重启**的前提下，
被动镜像 7200 端口的一次客户端登录，拿到 811 的**原始线上字节**并逐段解码，用来核
「A/B/C 三段是 10×Word（冻结客户端）还是 MemoryPack 成员序（oracle）」。

链路：`pktmon start --capture`（ETL）→ `pktmon etl2pcap`（pcapng）→ 本脚本。

用法：
    python -I -B tools/gw-capture/pcapng_811.py <capture.pcapng> [--port 7200] [--out out.json]
    python -I -B tools/gw-capture/pcapng_811.py --selftest

判据（脚本自证）：
  * 找到 ident=811 的 s2c 帧；
  * body = enc(12B 头) + enc(A) + '/' + enc(B) + '/' + enc(C)（头与 A 相邻无分隔）；
  * 三段各 20B；A 段解码后按 10×Word 与 MemoryPack 各打印一遍（`--out` 里两套都在）。
退出码 0 = 至少一帧 811 且三段都解满 20B；1 = 未找到（窗口未产生 811）；2 = 解析失败。
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import gwcap_common as gw  # noqa: E402  (同目录既有切帧/EDCode 入口)


# ---------------------------------------------------------------- EDCode（自足）
def edcode_encode(src: bytes) -> bytes:
    """`EncryptUtil.Encode` 复刻（XOR 0xAC、基 0x3C、no 2→4→6）。仅 selftest 造帧用。"""
    out = bytearray()
    no, rem = 2, 0
    for s in src:
        c = s ^ 0xAC
        if no != 6:
            out.append((((c >> 2) & 0x3C) | (c & 0x3)) + 0x3C)
            rem = ((rem << 2) | ((c >> 2) & 0x3)) & 0xFF
        else:
            out.append((c & 0x3F) + 0x3C)
            out.append((rem | ((c >> 2) & 0x30)) + 0x3C)
            rem = 0
        no = no % 6 + 2
    if no != 2:
        out.append(rem + 0x3C)
    return bytes(out)


def edcode_decode(s: bytes) -> bytes:
    """`EncryptUtil.Encode` 逆运算（4 字符组 / 3 字符尾 / 2 字符 1 字节尾）。"""
    v = [c - 0x3C for c in s]
    n, i, out = len(v), 0, bytearray()
    while i < n:
        rem = n - i
        if rem >= 4:
            a, b, c, d = v[i:i + 4]
            b1 = ((a & 0x3C) << 2) | (d & 0x0C) | (a & 0x03)
            b2 = ((b & 0x3C) << 2) | ((d & 0x03) << 2) | (b & 0x03)
            b3 = ((d & 0x30) << 2) | (c & 0x3F)
            out += bytes([b1 ^ 0xAC, b2 ^ 0xAC, b3 ^ 0xAC])
            i += 4
        elif rem == 3:
            a, b, c = v[i:i + 3]
            b1 = ((a & 0x3C) << 2) | (c & 0x0C) | (a & 0x03)
            b2 = ((b & 0x3C) << 2) | ((c & 0x03) << 2) | (b & 0x03)
            out += bytes([b1 ^ 0xAC, b2 ^ 0xAC])
            i += 3
        elif rem == 2:
            a, t = v[i:i + 2]
            b1 = ((a & 0x3C) << 2) | ((t & 0x03) << 2) | (a & 0x03)
            out += bytes([b1 ^ 0xAC])
            i += 2
        else:
            raise ValueError("bad remainder %d" % rem)
    return bytes(out)


def naked_views(b: bytes) -> dict:
    """同一段 20B 按两种布局各解释一遍。"""
    w = [int.from_bytes(b[j:j + 2], "little") for j in range(0, 20, 2)]
    return {
        "hex": b.hex(),
        "sha256": hashlib.sha256(b).hexdigest(),
        "client_10word": {
            "dc": w[0], "mc": w[1], "sc": w[2], "ac": w[3], "mac": w[4],
            "hp": w[5], "mp": w[6], "hit": w[7], "speed": w[8], "x2": w[9],
        },
        "oracle_memorypack": {
            "dc": w[0], "mc": w[1], "sc": w[2], "ac": w[3], "mac": w[4],
            "hp": w[5], "mp": w[6], "hit": b[14],
            "speed": int.from_bytes(b[15:19], "little", signed=True),
            "reserved": b[19],
        },
    }


# ---------------------------------------------------------------- pcapng 解析
def iter_epb(data: bytes):
    """产出 (linktype, timestamp_units_100ns_or_None, packet_bytes)。仅 SHB/IDB/EPB/SPB。"""
    pos, endian, linktypes = 0, "<", []
    while pos + 12 <= len(data):
        btype = struct.unpack(endian + "I", data[pos:pos + 4])[0]
        blen = struct.unpack(endian + "I", data[pos + 4:pos + 8])[0]
        if blen < 12 or pos + blen > len(data):
            break
        body = data[pos + 8:pos + blen - 4]
        if btype == 0x0A0D0D0A:  # Section Header
            bom = body[0:4]
            endian = "<" if bom == b"\x4d\x3c\x2b\x1a" else ">"
            linktypes = []
        elif btype == 1:  # Interface Description
            linktypes.append(struct.unpack(endian + "H", body[0:2])[0])
        elif btype == 6:  # Enhanced Packet
            ifid, tsh, tsl, caplen = struct.unpack(endian + "IIII", body[0:16])
            pkt = body[20:20 + caplen]
            lt = linktypes[ifid] if ifid < len(linktypes) else 1
            yield lt, ((tsh << 32) | tsl), pkt
        elif btype == 3:  # Simple Packet
            origlen = struct.unpack(endian + "I", body[0:4])[0]
            lt = linktypes[0] if linktypes else 1
            yield lt, None, body[4:4 + origlen]
        pos += blen


def _ipv4_at(pkt: bytes, off: int):
    if off + 20 > len(pkt) or (pkt[off] >> 4) != 4:
        return None
    ihl = (pkt[off] & 0x0F) * 4
    if ihl < 20 or off + ihl + 20 > len(pkt):
        return None
    total = int.from_bytes(pkt[off + 2:off + 4], "big")
    if total and total <= len(pkt) - off:
        return pkt[off:off + total]
    return pkt[off:]


def tcp_segment(linktype: int, pkt: bytes):
    """(src_ip, sport, dst_ip, dport, payload) 或 None。兼容 Ethernet/RAW/NULL/SLL。"""
    off = None
    if linktype == 1 and len(pkt) >= 14:
        et = int.from_bytes(pkt[12:14], "big")
        if et == 0x0800:
            off = 14
        elif et == 0x86DD:
            return None
    elif linktype in (101, 228):
        off = 0
    elif linktype in (0, 108):
        off = 4
    elif linktype == 113:
        off = 16
    elif linktype == 276:
        off = 20
    if off is None:
        for cand in (0, 14, 4, 16):
            if _ipv4_at(pkt, cand) is not None:
                off = cand
                break
    if off is None:
        return None
    ip = _ipv4_at(pkt, off)
    if ip is None or ip[9] != 6:
        return None
    ihl = (ip[0] & 0x0F) * 4
    tcp = ip[ihl:]
    if len(tcp) < 20:
        return None
    sport = int.from_bytes(tcp[0:2], "big")
    dport = int.from_bytes(tcp[2:4], "big")
    doff = (tcp[12] >> 4) * 4
    payload = tcp[doff:]
    src = ".".join(str(x) for x in ip[12:16])
    dst = ".".join(str(x) for x in ip[16:20])
    return src, sport, dst, dport, payload


def collect_streams(pcapng: bytes, port: int):
    """按 (conn,dir) 聚合 TCP 载荷与块边界；返回 {stream_key: {"chunks":[], "stream":bytearray}}。"""
    streams = {}
    conn_ids = {}
    for linktype, ts, pkt in iter_epb(pcapng):
        seg = tcp_segment(linktype, pkt)
        if seg is None or not seg[4]:
            continue
        src, sport, dst, dport, payload = seg
        if port not in (sport, dport):
            continue
        uni = tuple(sorted([(src, sport), (dst, dport)]))
        conn = conn_ids.setdefault(uni, len(conn_ids) + 1)
        direction = "s2c" if sport == port else "c2s"
        key = (conn, direction)
        st = streams.setdefault(key, {"conn": conn, "port": port, "dir": direction,
                                      "chunks": [], "stream": bytearray()})
        t_wall_ms = (ts // 10) if ts is not None else 0  # pcapng 默认微秒
        st["chunks"].append({"off": len(st["stream"]), "n": len(payload),
                             "conn": conn, "port": port, "dir": direction,
                             "t_wall_ms": t_wall_ms, "t_rel_us": None})
        st["stream"].extend(payload)
    return streams


def split_811_body(payload: bytes):
    """s2c 帧 payload（不含 '#'/'!'）= enc(header) + enc(A) + '/' + enc(B) + '/' + enc(C)。"""
    head = edcode_decode(payload[:16])
    rest = payload[16:]
    parts = rest.split(b"/")
    if len(parts) != 3:
        raise ValueError("body 不是 3 段（得到 %d 段）" % len(parts))
    segs = [edcode_decode(p) for p in parts]
    return head, segs


def scan(pcapng: bytes, port: int):
    out = []
    streams = collect_streams(pcapng, port)
    for key in sorted(streams):
        st = streams[key]
        if st["dir"] != "s2c":
            continue
        rows = gw.segment_with_times(st["chunks"], bytes(st["stream"]))
        for row in rows:
            if row.get("ident") != 811:
                continue
            out.append({"conn": st["conn"], "seq": row["seq"],
                        "kind": row["kind"], "frame_hex": frame_hex(row, st),
                        "len": row["len"], "sha256": row["sha256"]})
    return out


def frame_hex(row, st):
    """从切帧行还原整帧字节：off/len 指向该 (conn,dir) 的流。"""
    return bytes(st["stream"][row["off"]:row["off"] + row["len"]]).hex()


def build_report(pcapng: bytes, port: int):
    hits = scan(pcapng, port)
    report = {"port": port, "frames": []}
    for hit in hits:
        frame = bytes.fromhex(hit["frame_hex"])
        body = frame[1:]
        if body.endswith(b"!$"):
            body = body[:-2]
        elif body.endswith(b"!"):
            body = body[:-1]
        try:
            head, segs = split_811_body(body)
        except Exception as e:  # noqa: BLE001 — 报告里保留失败原因
            hit = dict(hit, error=str(e))
            report["frames"].append(hit)
            continue
        hit.update({
            "ident": int.from_bytes(head[4:6], "little"),
            "recog": int.from_bytes(head[0:4], "little"),
            "param": int.from_bytes(head[6:8], "little"),
            "tag": int.from_bytes(head[8:10], "little"),
            "series": int.from_bytes(head[10:12], "little"),
            "header_hex": head.hex(),
            "segments": [naked_views(s) for s in segs],
            "body_sha256": hashlib.sha256(b"".join(segs)).hexdigest(),
        })
        report["frames"].append(hit)
    return report


# ---------------------------------------------------------------- selftest
def _mk_pkt(payload: bytes, sport: int, dport: int) -> bytes:
    src, dst = b"\x7f\x00\x00\x01", b"\x7f\x00\x00\x01"
    tcp = struct.pack("!HHIIBBHHH", sport, dport, 1, 1, 5 << 4, 0x18, 4096, 0, 0) + payload
    total = 20 + len(tcp)
    ip = struct.pack("!BBHHHBBH4s4s", 0x45, 0, total, 0, 0, 64, 6, 0, src, dst) + tcp
    eth = b"\x00" * 12 + b"\x08\x00"
    return eth + ip


def _mk_pcapng(packets) -> bytes:
    def block(btype, body):
        blen = 12 + len(body)
        pad = (4 - len(body) % 4) % 4
        body += b"\x00" * pad
        blen = 12 + len(body)
        return struct.pack("<II", btype, blen) + body + struct.pack("<I", blen)

    out = block(0x0A0D0D0A, struct.pack("<IHHq", 0x1A2B3C4D, 1, 0, -1))
    out += block(1, struct.pack("<HHI", 1, 0, 65535))
    for ts, pkt in packets:
        out += block(6, struct.pack("<IIIII", 0, ts >> 32, ts & 0xFFFFFFFF, len(pkt), len(pkt)) + pkt)
    return out


def selftest() -> int:
    # 1) 编解码 round-trip
    for n in range(1, 41):
        b = bytes((i * 37 + 11) & 0xFF for i in range(n))
        if edcode_decode(edcode_encode(b)) != b:
            print("RED: roundtrip fail at %d" % n)
            return 2
    # 2) 造两帧 811：oracle 布局（今日线上）与客户端布局（修后目标）。
    header = bytes(4) + struct.pack("<HHHH", 811, 0, 0, 0)
    a_oracle = bytes([0x11, 0x00, 0x14, 0x00, 0x14, 0x00, 0x14, 0x00, 0x14, 0x00,
                      0x01, 0x00, 0x01, 0x00, 0x14, 0x23, 0x00, 0x00, 0x00, 0x00])
    a_client = bytes([0x11, 0x00, 0x14, 0x00, 0x14, 0x00, 0x14, 0x00, 0x14, 0x00,
                      0x01, 0x00, 0x01, 0x00, 0x14, 0x00, 0x23, 0x00, 0x00, 0x00])
    b = bytes(20)
    c = bytes([0x00, 0x02, 0x00, 0x0A, 0x14, 0x00, 0x00, 0x03, 0x00, 0x05,
               0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00])

    def make(a):
        return (b"#" + edcode_encode(header) + edcode_encode(a) + b"/" +
                edcode_encode(b) + b"/" + edcode_encode(c) + b"!")

    frames = [make(a_oracle), make(a_client)]
    packets = []
    ts = 1
    for idx, frame in enumerate(frames):
        half = len(frame) // 2
        cport = 50001 + idx
        packets.append((ts, _mk_pkt(frame[:half], 7200, cport)))
        ts += 1
        packets.append((ts, _mk_pkt(frame[half:], 7200, cport)))
        ts += 1
    rep = build_report(_mk_pcapng(packets), 7200)
    if len(rep["frames"]) != 2:
        print("RED: 期望 2 帧 811，得到 %d" % len(rep["frames"]))
        return 2
    for f in rep["frames"]:
        if f.get("ident") != 811 or len(f.get("segments", [])) != 3:
            print("RED: ident/段数不对：%s" % f)
            return 2
        if f["segments"][1]["hex"] != b.hex() or f["segments"][2]["hex"] != c.hex():
            print("RED: B/C 段回读不一致")
            return 2
    # 第 1 帧 = oracle 布局：客户端读法 8980/0、oracle 读法 20/35（负例）。
    v0 = rep["frames"][0]["segments"][0]
    if (v0["client_10word"]["hit"], v0["client_10word"]["speed"]) != (0x2314, 0):
        print("RED: oracle 串的客户端读法应为 8980/0：%s" % v0["client_10word"])
        return 2
    if (v0["oracle_memorypack"]["hit"], v0["oracle_memorypack"]["speed"]) != (20, 35):
        print("RED: oracle 串的 MemoryPack 读法应为 20/35：%s" % v0["oracle_memorypack"])
        return 2
    # 第 2 帧 = 客户端布局：两种读法都是 20/35（目标态）。
    v1 = rep["frames"][1]["segments"][0]
    if (v1["client_10word"]["hit"], v1["client_10word"]["speed"]) != (20, 35):
        print("RED: 客户端布局帧的 10×Word 读法应为 20/35：%s" % v1["client_10word"])
        return 2
    print("selftest PASS: 2 帧 811；oracle 串读成 8980/0、客户端串读成 20/35；B/C 逐字节回读相等")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("pcapng", nargs="?")
    ap.add_argument("--port", type=int, default=7200)
    ap.add_argument("--out", default="")
    ap.add_argument("--selftest", action="store_true")
    a = ap.parse_args()
    if a.selftest:
        return selftest()
    if not a.pcapng:
        ap.print_help()
        return 2
    report = build_report(open(a.pcapng, "rb").read(), a.port)
    text = json.dumps(report, ensure_ascii=False, indent=2)
    if a.out:
        open(a.out, "w", encoding="utf-8").write(text + "\n")
    frames = report["frames"]
    print("811 frames:", len(frames))
    for f in frames:
        print("  conn=%s seq=%s kind=%s len=%s ident=%s recog=%s" % (
            f.get("conn"), f.get("seq"), f.get("kind"), f.get("len"),
            f.get("ident"), f.get("recog")))
        if "segments" in f:
            for i, s in enumerate(f["segments"]):
                print("    seg%d %s  client(hit,speed)=%s/%s  oracle(hit,speed)=%s/%s" % (
                    i + 1, s["hex"],
                    s["client_10word"]["hit"], s["client_10word"]["speed"],
                    s["oracle_memorypack"]["hit"], s["oracle_memorypack"]["speed"]))
        print("    body_sha256:", f.get("body_sha256"))
    ok = bool(frames) and all(len(f.get("segments", [])) == 3 for f in frames)
    print("RESULT:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
