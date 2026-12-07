#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""clock_source_gate — 单一时钟源门禁（卡 `openmir2-clock-source-single`，步骤 3）。

背景：钟源曾是散装实现——`state::tick()`（Unix 毫秒截 u32）、各处的
`SystemTime::now().duration_since(UNIX_EPOCH)`、每个 bin 自带 `fn now_ms()`。
C# oracle 的判定钟是 `HUtil32.GetTickCount()` = **开机毫秒的 int32 位型**（>2^31 后为负、
>2^32 回绕）；Unix epoch 不能替代它做间隔/超时判定（2^31/2^32 跨界减法会错）。
步骤 1/2 已把判定钟收敛到 `mir2_shared::clock`（`boot_millis_i32` / `now_ms` /
`injected_origin`）与 `unix_millis`（仅 epoch 对齐：日志、文件戳、随机种子），并删除了
`state::tick()` / `tick_as_i32`。本门禁把那两个入口「删掉即红」的负向证明固化下来，
同时禁止再长出新的裸钟源。

判定域（**写清**）：
  * 扫什么：`mir2-rs/crates/*/src/**/*.rs` 与 `mir2-rs/bins/*/src/**/*.rs`；
  * 不扫：`crates/shared/src/clock.rs`（它就是唯一钟源）、`src/bin/`（基准/工具二进制）、
    `tests/`（测试辅助的临时路径/期限不参与判定）；
  * 怎么判：**行级文本**扫描，规则 R1–R5（见 `RULES`），命中行号原文打印；
  * allowlist：`(仓库相对路径, 规则, 最大条数, 理由)`——条数**不得超过**登记值；
    多一条就红（防止「登记一次、以后随便加」）。注释不豁免，登记理由写在这里；
  * rc：0 全绿；1 有违规；2 判不了（用法错 / 扫描根缺失）。
  * `--selftest`：在临时目录合成 `clean/` 与 `violating/` 两棵树，**用同一个扫描函数**断言
    违规树恰好 3 条（R1/R3/R5 各一）、干净树 0 条，打印
    `CLOCK_SOURCE_GATE_SELFTEST ok violating=4 clean=0`；删除相应规则 ⇒ selftest 红。

用法：
  python -I -B tools/hygiene/clock_source_gate.py [--repo .] [--json out.json]
  python -I -B tools/hygiene/clock_source_gate.py --selftest
"""
import argparse
import json
import re
import sys
import tempfile
from pathlib import Path

#: (规则号, 正则, 说明)。顺序即匹配顺序；同一行可命中多条规则（都计）。
RULES = [
    ("R1", re.compile(r"tick_as_i32"), "步骤 2 删除的旧入口名（login-srv `tick_as_i32`）"),
    (
        "R2",
        re.compile(r"fn\s+tick\s*\(\s*\)\s*->\s*(?:u32|i32|i64|u64)"),
        "零参数数字钟 getter（旧 `state::tick()` 形态）",
    ),
    (
        "R3",
        re.compile(r"SystemTime::now\s*\("),
        "裸墙钟读取——日志/文件戳也必须走共享 `unix_millis()`",
    ),
    ("R4", re.compile(r"\bUNIX_EPOCH\b"), "裸 epoch 算术——epoch 对齐统一走 `unix_millis()`"),
    (
        "R5",
        re.compile(r"fn\s+now_ms\s*\("),
        "本地钟源定义——判定钟只允许 `mir2_shared::clock`（委托/Instant 例外见 ALLOWLIST）",
    ),
]

#: 仓库相对路径（'/' 分隔）→ 规则 → (最大条数, 理由)。
ALLOWLIST = {
    "mir2-rs/bins/game-svr/src/lib.rs": {
        "R3": (4, "四处均为 #[cfg(test)] 临时路径/日志文件名（`temp_dir()` 下唯一化）"),
        "R4": (4, "同上，测试临时路径唯一化"),
        "R5": (1, "`fn now_ms() -> i64 { clock::now_ms() }`：委托 shared 注入时钟的薄封装"),
    },
    "mir2-rs/bins/game-svr/src/eat_move.rs": {
        "R3": (1, "#[cfg(test)] 临时目录名唯一化"),
        "R4": (1, "同上"),
    },
    "mir2-rs/bins/game-svr/src/gate_backpressure.rs": {
        "R3": (1, "#[cfg(test)] 临时目录名唯一化"),
        "R4": (1, "同上"),
    },
    "mir2-rs/bins/game-svr/src/mongen.rs": {
        "R3": (1, "#[cfg(test)] 临时 conf 文件名唯一化"),
        "R4": (1, "同上"),
    },
    "mir2-rs/bins/game-svr/src/slave.rs": {
        "R3": (1, "#[cfg(test)] 临时目录名唯一化"),
        "R4": (1, "同上"),
    },
    "mir2-rs/bins/game-svr/src/planes.rs": {
        "R5": (1, "`fn now_ms()`：断线重连节流的委托封装（`unix_millis`，只看间隔）"),
    },
    "mir2-rs/bins/game-svr/src/tick_watchdog.rs": {
        "R5": (2, "`WatchdogClock`/`ZoneWatch` 的 Instant 单调钟方法（间隔判定，非 oracle 钟）"),
    },
    "mir2-rs/bins/game-gate/src/lib.rs": {
        "R5": (1, "`fn now_ms() -> i32 { mir2_shared::clock::boot_millis_i32() }`：委托封装"),
    },
    "mir2-rs/bins/db-srv/src/handler.rs": {
        "R5": (1, "进程启动 Instant 起的单调毫秒：只用于间隔与 `pick` 种子（C# 同链路非 oracle 钟）"),
    },
    "mir2-rs/bins/mir2-mcp/src/conf.rs": {
        "R4": (2, "文件 mtime 的 epoch 对齐（import 行 + `modified.duration_since(UNIX_EPOCH)`）"),
        "R5": (1, "`fn now_ms()`：委托 `unix_millis` 的文件戳封装（工具侧）"),
    },
    "mir2-rs/bins/mir2-mcp/src/server.rs": {
        "R5": (1, "测试内 `fn now_ms()`：委托 `unix_millis` 的期限辅助"),
    },
}

SCAN_SUBDIRS = ("mir2-rs/crates", "mir2-rs/bins")
EXEMPT_FILES = {"mir2-rs/crates/shared/src/clock.rs"}


def _skip(rel: str) -> bool:
    if rel in EXEMPT_FILES:
        return True
    if "/tests/" in rel:
        return True
    # 基准/工具二进制（`src/bin/`）；注意不是 `bins/`（那是服务端 bin crate）。
    if "/bin/" in rel:
        return True
    return not rel.endswith(".rs")


def scan_tree(root: Path, allowlist, subdirs=SCAN_SUBDIRS):
    """返回 [(相对路径, 行号, 规则, 原文)]，已按 allowlist 的**条数上限**过滤。"""
    per_key = {}
    for sub in subdirs:
        base = root / sub
        if not base.is_dir():
            raise FileNotFoundError(f"扫描根缺失: {base}")
        for path in sorted(base.rglob("*.rs")):
            rel = path.relative_to(root).as_posix()
            if _skip(rel):
                continue
            for ln, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
                for rule, rx, _why in RULES:
                    if rx.search(line):
                        per_key.setdefault((rel, rule), []).append((ln, line.strip()))
    out = []
    for (rel, rule), hits in sorted(per_key.items()):
        allowed = allowlist.get(rel, {}).get(rule, (0, ""))[0]
        if len(hits) > allowed:
            for ln, text in hits:
                out.append((rel, ln, rule, text))
            out.append(
                (
                    rel,
                    hits[max(allowed, 0)][0],
                    "ALLOWLIST",
                    f"{rule} 命中 {len(hits)} 条 > 登记上限 {allowed}（新增裸钟源未登记）",
                )
            )
    return sorted(out)


def selftest() -> int:
    with tempfile.TemporaryDirectory(prefix="clock-gate-selftest-") as tmp:
        root = Path(tmp)
        clean = root / "clean"
        bad = root / "violating"
        (clean / "crates/x/src").mkdir(parents=True)
        (clean / "bins").mkdir(parents=True)
        (bad / "crates/x/src").mkdir(parents=True)
        (bad / "bins/y/src").mkdir(parents=True)
        (clean / "crates/x/src/ok.rs").write_text(
            "fn probe(now: i32) -> i32 { mir2_shared::clock::boot_millis_i32() + now }\n"
            "fn stamp() -> i64 { mir2_shared::clock::unix_millis() }\n",
            encoding="utf-8",
        )
        (bad / "crates/x/src/bad.rs").write_text(
            "fn tick_as_i32() -> i32 { 0 }\n"
            "fn stamp() -> u128 {\n"
            "    std::time::SystemTime::now()\n"
            "        .duration_since(std::time::UNIX_EPOCH)\n"
            "        .unwrap().as_millis()\n"
            "}\n",
            encoding="utf-8",
        )
        (bad / "bins/y/src/bad.rs").write_text(
            "fn now_ms() -> i64 { 0 }\n",
            encoding="utf-8",
        )
        clean_hits = scan_tree(clean, {}, ("crates", "bins"))
        bad_hits = scan_tree(bad, {}, ("crates", "bins"))
        real = [h for h in bad_hits if h[2] != "ALLOWLIST"]
        bad_rules = sorted({h[2] for h in real})
        ok = (
            clean_hits == []
            and len(real) == 4
            and bad_rules == ["R1", "R3", "R4", "R5"]
        )
        if not ok:
            print("CLOCK_SOURCE_GATE_SELFTEST FAILED", file=sys.stderr)
            print(f"clean={clean_hits!r}", file=sys.stderr)
            print(f"bad={bad_hits!r}", file=sys.stderr)
            return 1
        print(
            f"CLOCK_SOURCE_GATE_SELFTEST ok violating={len(real)} "
            f"clean={len(clean_hits)} rules={','.join(bad_rules)}"
        )
        return 0


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="单一时钟源门禁（卡 openmir2-clock-source-single）")
    ap.add_argument("--repo", default=str(Path(__file__).resolve().parents[2]))
    ap.add_argument("--json", default=None)
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv)

    if args.selftest:
        return selftest()

    root = Path(args.repo).resolve()
    try:
        violations = scan_tree(root, ALLOWLIST)
    except FileNotFoundError as e:
        print(f"CLOCK_SOURCE_GATE ERROR {e}", file=sys.stderr)
        return 2

    if args.json:
        Path(args.json).write_text(
            json.dumps([{"path": v[0], "line": v[1], "rule": v[2], "text": v[3]} for v in violations]
                       , ensure_ascii=False, indent=2),
            encoding="utf-8",
        )
    if violations:
        for rel, ln, rule, text in violations:
            print(f"{rel}:{ln}: [{rule}] {text}")
        print(f"CLOCK_SOURCE_GATE RED violations={len(violations)}", file=sys.stderr)
        return 1
    print("CLOCK_SOURCE_GATE GREEN violations=0")
    return 0


if __name__ == "__main__":
    sys.exit(main())
