#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""host_clock_context.py — 宿主 32 位 TickCount 旁路上下文只读采集工具（design v2）。

用途（离线旁路，绝不参与比较器 PASS/FAIL/UNDECIDABLE 判定）：
  在批次 closeout 后由外层脚本或人工运行，把宿主当前 [Environment]::TickCount
  实测符号与固定说明写到批次目录根（如 wa1/host-clock-context.json）供人工研判 T-261
  相关 MakeIndex / StdIndex / Dura / DuraMax 差异时参考。不改 pre/、不改 op-prep.ps1、
  不改 op-run.ps1、不改 MANIFEST、不改比较器，也不修改任何历史 FAIL 报告（含 05-T261）。

事实口径（design v2 §1，取代初版旧句）：
  * [Environment]::TickCount 是 int32 毫秒计数，每 2^32 ms = 49.7103 天溢出回绕并周期循环。
  * 以 32 位有符号解释时，uptime 处于 [24.8551, 49.7103) 天区间时 TickCount < 0（负半周期）；
    到满 49.7103 天（2^32 ms）溢出时自然回正为正值，之后每 49.7103 天循环一次，与重启无关。
  * tick32_sign 一律以**实测** [Environment]::TickCount 值（tick32 < 0 / == 0 / > 0）为准；
    uptime_days 只是尽力读取的参考附带字段，绝不参与 tick32_sign 或 context_note 判定。
  * T-261 的 MakeIndex masked_column_violation 中 occupied_a/occupied_b 是该掩码列非零行占用计数，
    不是 MakeIndex 字段值；本工具说明文案按此准确口径书写。

退出码：
  0 = 采集（或自测注入）成功并已写入新 JSON；
  2 = 采集失败（已写含 "error":"tick32_probe_failed" 的失败 JSON）、参数越界/非法、
      或 --out 已存在/父目录不存在等拒绝写入情形（已存在文件绝不被覆盖）。

纯 Python 标准库实现。
"""
from __future__ import annotations

import argparse
import ctypes
import datetime
import json
import math
import os
import re
import subprocess
import sys
from typing import List, Optional, Sequence, Tuple

FORMAT = "host-clock-context/1"
RC_OK = 0
RC_ERROR = 2
INT32_MIN = -2147483648
INT32_MAX = 2147483647

CONTEXT_NOTE_NEGATIVE = (
    "本次宿主实测 [Environment]::TickCount 为负值（当前处于 32 位毫秒时钟 49.71 天回绕周期的负半周期）。"
    "若报告出现 MakeIndex 的 masked_column_violation（occupied_a/b 非零占用计数差）或 StdIndex/Dura/DuraMax 等相关差异，"
    "请对照白名单 T-261 与 closeout 披露人工研判；本标注只提供时钟上下文，不改变也不参与任何 PASS/FAIL/UNDECIDABLE 判定。"
)

DEFAULT_PS_CMD = (
    "powershell.exe", "-NoProfile", "-Command",
    "[Console]::Out.Write([Environment]::TickCount)",
)

_DECIMAL_RE = re.compile(r"^[+-]?[0-9]+$")


def int32_arg(text: str) -> int:
    try:
        v = int(text, 10)
    except (TypeError, ValueError):
        raise argparse.ArgumentTypeError("--tick32 必须是十进制整数: %r" % text)
    if v < INT32_MIN or v > INT32_MAX:
        raise argparse.ArgumentTypeError("--tick32 超出 int32 范围 [-2147483648, 2147483647]: %s" % text)
    return v


def timeout_arg(text: str) -> float:
    try:
        v = float(text)
    except (TypeError, ValueError):
        raise argparse.ArgumentTypeError("--timeout-s 必须是正数: %r" % text)
    if not math.isfinite(v) or v <= 0:
        raise argparse.ArgumentTypeError("--timeout-s 必须是有限正数: %r" % text)
    return v


def tick32_sign_of(v: int) -> str:
    if v < 0:
        return "negative"
    if v > 0:
        return "positive"
    return "zero"


def probe_tick32_powershell(
    timeout_s: float,
    cmd: Optional[Sequence[str]] = None,
) -> Tuple[bool, Optional[int], Optional[str]]:
    """运行 PowerShell 读取 [Environment]::TickCount，返回 (ok, value, error_kind)。

    使用 Popen + communicate(timeout=...) 防止管道挂死；超时先 kill 再 communicate 回收子进程，
    避免遗留孤儿进程。rc!=0、输出非纯十进制整数或越出 int32 均 fail-closed 返回 ok=False。
    """
    argv = list(cmd) if cmd is not None else list(DEFAULT_PS_CMD)
    try:
        proc = subprocess.Popen(
            argv,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
    except OSError:
        return False, None, "spawn_oserror"
    try:
        out, _err = proc.communicate(timeout=timeout_s)
    except subprocess.TimeoutExpired:
        try:
            proc.kill()
        except OSError:
            pass
        try:
            proc.communicate(timeout=10)
        except Exception:
            pass
        return False, None, "timeout"
    if proc.returncode != 0:
        return False, None, "nonzero_rc"
    try:
        text = out.decode("ascii", errors="strict").strip()
    except UnicodeDecodeError:
        return False, None, "non_ascii_output"
    if not _DECIMAL_RE.match(text):
        return False, None, "not_decimal_int"
    v = int(text, 10)
    if v < INT32_MIN or v > INT32_MAX:
        return False, None, "out_of_int32_range"
    return True, v, None


def _kernel32_handle():
    """返回独立的 WinDLL 实例（而非共享的 ctypes.windll.kernel32），避免 restype 声明污染共享函数对象缓存。"""
    return ctypes.WinDLL("kernel32")  # type: ignore[attr-defined]


def read_uptime_days_best_effort() -> Optional[float]:
    """尽力读取系统 64 位 uptime（天），失败返回 None；绝不用于符号或文案判定。

    GetTickCount64 返回值类型是 ULONGLONG（64 位无符号）；ctypes 默认 restype 是 c_int（32 位有符号），
    会在 uptime 超过 2^31 ms（约 24.8551 天）后把参考值截断成负数。这里在独立 WinDLL 实例上显式设置
    GetTickCount64.restype = ctypes.c_ulonglong，只改本实例的函数对象签名，不影响其它调用方。
    """
    try:
        if os.name != "nt":
            return None
        k32 = _kernel32_handle()
        fn = k32.GetTickCount64
        fn.restype = ctypes.c_ulonglong
        ms = int(fn())
        if ms < 0:
            return None
        return float(ms) / 86400000.0
    except Exception:
        return None


def build_record(
    *,
    ok: bool,
    value: Optional[int],
    source: str,
    probe_error_kind: Optional[str] = None,
) -> dict:
    now_iso = datetime.datetime.now().astimezone().isoformat()
    uptime = read_uptime_days_best_effort()
    if not ok or value is None:
        return {
            "format": FORMAT,
            "captured_at": now_iso,
            "error": "tick32_probe_failed",
            "probe_error_kind": probe_error_kind or "unknown",
            "tick32_value": None,
            "tick32_sign": None,
            "uptime_days": uptime,
            "powershell_probe_ok": False,
            "context_note": "",
            "tick32_source": source,
        }
    sign = tick32_sign_of(value)
    return {
        "format": FORMAT,
        "captured_at": now_iso,
        "tick32_value": value,
        "tick32_sign": sign,
        "uptime_days": uptime,
        # 自测覆盖注入时未运行 PowerShell，诚实记 null 并以 tick32_source 标明来源
        "powershell_probe_ok": True if source == "powershell" else None,
        "context_note": CONTEXT_NOTE_NEGATIVE if sign == "negative" else "",
        "tick32_source": source,
    }


def write_exclusive(out_path: str, record: dict) -> Optional[str]:
    """排他写入新文件；已存在、父目录不存在或不可写时返回错误串（绝不覆盖、不建目录树）。"""
    if os.path.lexists(out_path):
        return "--out 已存在，拒绝覆盖"
    parent = os.path.dirname(os.path.abspath(out_path))
    if not os.path.isdir(parent):
        return "--out 父目录不存在（由调用方保证存在）: %s" % parent
    try:
        with open(out_path, "x", encoding="utf-8", newline="\n") as f:
            f.write(json.dumps(record, ensure_ascii=False, indent=2) + "\n")
    except FileExistsError:
        return "--out 在写入瞬间已被创建，拒绝覆盖"
    except OSError as e:
        return "写入 --out 失败: %s" % (e.__class__.__name__)
    return None


def main(argv: Optional[List[str]] = None, probe_cmd: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(
        description="宿主 [Environment]::TickCount 只读旁路上下文工具（不改比较器判定、拒绝覆盖 --out）")
    ap.add_argument("--out", required=True, help="输出 JSON 新路径（父目录须已存在；已存在文件拒绝覆盖）")
    ap.add_argument("--tick32", type=int32_arg, default=None,
                    help="仅供自测覆盖注入的 int32 值（给出时跳过 PowerShell 采集，范围外报参数错误）")
    ap.add_argument("--timeout-s", type=timeout_arg, default=5.0,
                    help="PowerShell 采集超时秒数（默认 5）")
    args = ap.parse_args(argv)

    out_path = args.out
    # 先检查目标路径状态，避免明知不能写还去拉起子进程；最终仍由 write_exclusive 的 open('x') 原子把关
    if os.path.lexists(out_path):
        print("host_clock_context: --out 已存在，拒绝覆盖: %s" % out_path, file=sys.stderr)
        return RC_ERROR
    parent = os.path.dirname(os.path.abspath(out_path))
    if not os.path.isdir(parent):
        print("host_clock_context: --out 父目录不存在（不代建目录树）: %s" % parent, file=sys.stderr)
        return RC_ERROR

    if args.tick32 is not None:
        record = build_record(ok=True, value=args.tick32, source="selftest_inject")
        err = write_exclusive(out_path, record)
        if err is not None:
            print("host_clock_context: %s" % err, file=sys.stderr)
            return RC_ERROR
        return RC_OK

    ok, value, error_kind = probe_tick32_powershell(args.timeout_s, cmd=probe_cmd)
    if not ok:
        fail_record = build_record(ok=False, value=None, source="powershell", probe_error_kind=error_kind)
        err = write_exclusive(out_path, fail_record)
        if err is not None:
            print("host_clock_context: 采集失败且写失败记录失败: %s" % err, file=sys.stderr)
            return RC_ERROR
        print("host_clock_context: tick32 采集失败 (%s)，已写失败上下文 JSON" % error_kind, file=sys.stderr)
        return RC_ERROR

    record = build_record(ok=True, value=value, source="powershell")
    err = write_exclusive(out_path, record)
    if err is not None:
        print("host_clock_context: %s" % err, file=sys.stderr)
        return RC_ERROR
    return RC_OK


if __name__ == "__main__":
    sys.exit(main())
