#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""probe_811.py — 从 `tools/probe/mir2_probe.py` 的 frames.ndjson 里提取 s2c 811 并解码。

背景：Be­vy 客户端只有一条连接、且不是经典 `#…!` 协议，没法走影子代理；pktmon 又要管理员。
`mir2_probe.py` 是**经典协议驱动器**（7000→7100→7200，登录→进图），它的 `frames.ndjson`
每行带 `body_hex` = **线上原样 body**（811 的 body = `enc(A) + '/' + enc(B) + '/' + enc(C)`，
83 字符；12B 头已单独解出）。因此本脚本只读 probe 产物，不需要管理员、不需要客户端、不改配置。

用法：
    python -I -B tools/gw-capture/probe_811.py <probe-out-dir> [--out report.json]
    python -I -B tools/gw-capture/probe_811.py --selftest
退出码：0 = 至少一帧 811 且 A/B/C 各解满 20B；1 = 未找到/缺段；2 = 输入不合法。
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
from pcapng_811 import edcode_decode, edcode_encode, naked_views  # noqa: E402


def scan_frames(frames_path: str):
    rows = []
    with open(frames_path, encoding="utf-8") as fh:
        for line in fh:
            line = line.strip()
            if not line:
                continue
            j = json.loads(line)
            if j.get("ident") == 811:
                rows.append(j)
    report = {"frames_ndjson": os.path.abspath(frames_path), "frames": []}
    for r in rows:
        hit = {
            "seq": r.get("seq"),
            "conn": r.get("conn"),
            "phase": r.get("phase"),
            "ident": r.get("ident"),
            "recog": r.get("recog"),
            "param": r.get("param"),
            "tag": r.get("tag"),
            "series": r.get("series"),
            "body_len": r.get("body_len"),
            "body_sha256": r.get("body_sha256"),
            "body_hex": r.get("body_hex"),
        }
        try:
            body = bytes.fromhex(r["body_hex"])
            parts = body.split(b"/")
            if len(parts) != 3:
                raise ValueError("body 不是 3 段（%d 段）" % len(parts))
            if [len(p) for p in parts] != [27, 27, 27]:
                raise ValueError("段编码长度异常：%s" % [len(p) for p in parts])
            segs = [edcode_decode(p) for p in parts]
            if [len(s) for s in segs] != [20, 20, 20]:
                raise ValueError("段解码长度异常：%s" % [len(s) for s in segs])
        except Exception as e:  # noqa: BLE001 — 报告里保留失败原因，不猜
            report["frames"].append(dict(hit, error=str(e)))
            continue
        hit["segments"] = [naked_views(s) for s in segs]
        hit["decoded_body_sha256"] = hashlib.sha256(b"".join(segs)).hexdigest()
        report["frames"].append(hit)
    return report


def _selftest() -> int:
    """合成 probe 产物（frames.ndjson）两帧：oracle 串与客户端串。"""
    header = bytes(4) + (811).to_bytes(2, "little") + bytes(6)

    def body_for(a: bytes) -> bytes:
        return edcode_encode(a) + b"/" + edcode_encode(bytes(20)) + b"/" + edcode_encode(
            bytes([0x00, 0x02, 0x00, 0x0A, 0x14, 0x00, 0x00, 0x03, 0x00, 0x05,
                   0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]))

    a_oracle = bytes([0x11, 0x00, 0x14, 0x00, 0x14, 0x00, 0x14, 0x00, 0x14, 0x00,
                      0x01, 0x00, 0x01, 0x00, 0x14, 0x23, 0x00, 0x00, 0x00, 0x00])
    a_client = bytes([0x11, 0x00, 0x14, 0x00, 0x14, 0x00, 0x14, 0x00, 0x14, 0x00,
                      0x01, 0x00, 0x01, 0x00, 0x14, 0x00, 0x23, 0x00, 0x00, 0x00])
    tmp = tempfile.mkdtemp(prefix="probe811-")
    path = os.path.join(tmp, "frames.ndjson")
    try:
        with open(path, "w", encoding="utf-8") as fh:
            for i, a in enumerate((a_oracle, a_client), 1):
                body = body_for(a)
                fh.write(json.dumps({"seq": i, "conn": "game", "phase": "login",
                                     "ident": 811, "recog": 0, "param": 0, "tag": 0,
                                     "series": 0, "body_len": len(body),
                                     "body_hex": body.hex(),
                                     "body_sha256": hashlib.sha256(body).hexdigest()}) + "\n")
        rep = scan_frames(path)
    finally:
        if os.path.isfile(path):
            os.remove(path)
        os.rmdir(tmp)
    if len(rep["frames"]) != 2:
        print("RED: 期望 2 帧，得到 %d" % len(rep["frames"]))
        return 2
    for f in rep["frames"]:
        if "segments" not in f:
            print("RED: 解码失败：%s" % f.get("error"))
            return 2
    v0, v1 = rep["frames"][0]["segments"][0], rep["frames"][1]["segments"][0]
    if (v0["client_10word"]["hit"], v0["client_10word"]["speed"]) != (0x2314, 0):
        print("RED: oracle 串的客户端读法应为 8980/0：%s" % v0["client_10word"])
        return 2
    if (v1["client_10word"]["hit"], v1["client_10word"]["speed"]) != (20, 35):
        print("RED: 客户端串的客户端读法应为 20/35：%s" % v1["client_10word"])
        return 2
    print("selftest PASS: 2 帧 811（probe body_hex -> 3×27 字符 -> 3×20B）；oracle 串 8980/0、客户端串 20/35")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("probe_dir", nargs="?")
    ap.add_argument("--out", default="")
    ap.add_argument("--selftest", action="store_true")
    a = ap.parse_args()
    if a.selftest:
        return _selftest()
    if not a.probe_dir:
        ap.print_help()
        return 2
    frames_path = a.probe_dir
    if os.path.isdir(frames_path):
        frames_path = os.path.join(frames_path, "frames.ndjson")
    try:
        report = scan_frames(frames_path)
    except Exception as e:  # noqa: BLE001
        print("RED:", e)
        return 2
    text = json.dumps(report, ensure_ascii=False, indent=2)
    if a.out:
        open(a.out, "w", encoding="utf-8").write(text + "\n")
    frames = report["frames"]
    print("811 frames:", len(frames))
    for f in frames:
        print("  seq=%s conn=%s ident=%s recog=%s body_len=%s" % (
            f.get("seq"), f.get("conn"), f.get("ident"), f.get("recog"), f.get("body_len")))
        if "segments" in f:
            for i, s in enumerate(f["segments"]):
                print("    seg%d %s  client(hit,speed)=%s/%s  oracle(hit,speed)=%s/%s" % (
                    i + 1, s["hex"],
                    s["client_10word"]["hit"], s["client_10word"]["speed"],
                    s["oracle_memorypack"]["hit"], s["oracle_memorypack"]["speed"]))
        else:
            print("    error:", f.get("error"))
    ok = bool(frames) and all(len(f.get("segments", [])) == 3 for f in frames)
    print("RESULT:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
