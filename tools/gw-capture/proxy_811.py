#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""proxy_811.py — 从 `gate_shadow_proxy.py` 的抓包目录里提取 s2c 811 并逐段解码（窗口主线，非管理员）。

输入目录（代理产出）：
    session.json / chunks.ndjson / frames.ndjson / conn-NNNN.s2c.bin / conn-NNNN.c2s.bin / ready.flag

做法：frames.ndjson 里 `dir=s2c, ident=811` 的帧只带前 64 字节 hex，整帧从
`conn-NNNN.s2c.bin` 的 `off/len` 切片取全；随后与 `pcapng_811.py` 同一套 EDCode 解码：
body = enc(12B 头) + enc(A) + '/' + enc(B) + '/' + enc(C)，三段各 20B，同时给 10×Word 与
MemoryPack 两套读法。

用法：
    python -I -B tools/gw-capture/proxy_811.py <proxy-out-dir> [--out report.json]
    python -I -B tools/gw-capture/proxy_811.py --selftest
退出码：0 = 至少一帧 811 且三段解满 20B；1 = 未找到/解码缺段；2 = 输入不合法。
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from pcapng_811 import naked_views, split_811_body  # noqa: E402  (同一套解码)


def _strip_wire(frame: bytes) -> bytes:
    """去掉 s2c 帧封装：`#...!` 或 `#...!$`；返回编码体。"""
    if not frame.startswith(b"#"):
        raise ValueError("不是 '#' 开头的 s2c 帧：%r" % frame[:8])
    body = frame[1:]
    if body.endswith(b"!$"):
        return body[:-2]
    if body.endswith(b"!"):
        return body[:-1]
    raise ValueError("帧尾不是 '!'/'!$'：%r" % frame[-4:])


def scan_dir(out_dir: str):
    frames_path = os.path.join(out_dir, "frames.ndjson")
    if not os.path.isfile(frames_path):
        raise ValueError("缺 frames.ndjson：%s" % frames_path)
    rows = []
    with open(frames_path, encoding="utf-8") as fh:
        for line in fh:
            line = line.strip()
            if not line:
                continue
            j = json.loads(line)
            if j.get("dir") == "s2c" and j.get("ident") == 811:
                rows.append(j)
    report = {"dir": os.path.abspath(out_dir), "frames": []}
    for r in rows:
        conn = int(r.get("conn", 0))
        bin_path = os.path.join(out_dir, "conn-%04d.s2c.bin" % conn)
        if not os.path.isfile(bin_path):
            report["frames"].append(dict(r, error="缺 %s" % bin_path))
            continue
        blob = open(bin_path, "rb").read()
        off, n = int(r["off"]), int(r["len"])
        frame = blob[off:off + n]
        if len(frame) != n:
            report["frames"].append(dict(r, error="切片越界 off=%d n=%d bin=%d" % (off, n, len(blob))))
            continue
        hit = {
            "conn": conn,
            "seq": r.get("seq"),
            "kind": r.get("kind"),
            "len": len(frame),
            "frame_sha256": hashlib.sha256(frame).hexdigest(),
            "frame_hex": frame.hex(),
        }
        try:
            body = _strip_wire(frame)
            head, segs = split_811_body(body)
        except Exception as e:  # noqa: BLE001 — 报告里保留失败原因，不猜
            report["frames"].append(dict(hit, error=str(e)))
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


def _selftest() -> int:
    from pcapng_811 import edcode_encode
    import struct

    header = bytes(4) + struct.pack("<HHHH", 811, 0, 0, 0)
    a = bytes([0x11, 0x00, 0x14, 0x00, 0x14, 0x00, 0x14, 0x00, 0x14, 0x00,
               0x01, 0x00, 0x01, 0x00, 0x14, 0x23, 0x00, 0x00, 0x00, 0x00])
    b = bytes(20)
    c = bytes([0x00, 0x02, 0x00, 0x0A, 0x14, 0x00, 0x00, 0x03, 0x00, 0x05,
               0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00])
    frame = b"#" + edcode_encode(header) + edcode_encode(a) + b"/" + \
        edcode_encode(b) + b"/" + edcode_encode(c) + b"!"
    tmp = tempfile.mkdtemp(prefix="proxy811-")
    try:
        open(os.path.join(tmp, "conn-0001.s2c.bin"), "wb").write(frame)
        with open(os.path.join(tmp, "frames.ndjson"), "w", encoding="utf-8") as fh:
            fh.write(json.dumps({"seq": 1, "conn": 1, "port": 7201, "dir": "s2c",
                                 "off": 0, "len": len(frame), "kind": "full",
                                 "ident": 811, "hex": frame[:64].hex()}) + "\n")
        rep = scan_dir(tmp)
    finally:
        for name in ("frames.ndjson", "conn-0001.s2c.bin"):
            p = os.path.join(tmp, name)
            if os.path.isfile(p):
                os.remove(p)
        os.rmdir(tmp)
    if len(rep["frames"]) != 1:
        print("RED: 期望 1 帧，得到 %d" % len(rep["frames"]))
        return 2
    f = rep["frames"][0]
    if f.get("ident") != 811 or len(f.get("segments", [])) != 3:
        print("RED: ident/段数不对：%s" % f)
        return 2
    v = f["segments"][0]
    if (v["client_10word"]["hit"], v["client_10word"]["speed"]) != (0x2314, 0):
        print("RED: oracle 串的客户端读法应为 8980/0：%s" % v["client_10word"])
        return 2
    if (v["oracle_memorypack"]["hit"], v["oracle_memorypack"]["speed"]) != (20, 35):
        print("RED: oracle 串的 MemoryPack 读法应为 20/35：%s" % v["oracle_memorypack"])
        return 2
    if f["segments"][1]["hex"] != b.hex() or f["segments"][2]["hex"] != c.hex():
        print("RED: B/C 段回读不一致")
        return 2
    print("selftest PASS: 1 帧 811，三段 20B；oracle 串读成 8980/0（MemoryPack 读 20/35）；B/C 逐字节回读相等")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("proxy_dir", nargs="?")
    ap.add_argument("--out", default="")
    ap.add_argument("--selftest", action="store_true")
    a = ap.parse_args()
    if a.selftest:
        return _selftest()
    if not a.proxy_dir:
        ap.print_help()
        return 2
    try:
        report = scan_dir(a.proxy_dir)
    except Exception as e:  # noqa: BLE001
        print("RED:", e)
        return 2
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
