#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Rust 注释锚全扫（卡 `openmir2-anchor-sweep-rust-comments`）。

背景：`docs_anchor_gate.py` 只守 registry 登记的文档；`mir2-rs` 代码注释里的
`*.cs:N` / `*.rs:N[-M]` 锚没有门（卡 `openmir2-doc-anchor-drift` 的 P3 延伸）。
2026-12-10 一次性扫出 9650 条锚、1846 条红（起点数字见卡面）。

判据（与 docs_anchor_gate 散文锚「紧邻反引号标识符」同源，另容表达式片段）：
  * 声明符号 = 锚前紧邻的纯标识符（`` `UserOpenInfo`（`X.cs:1-2`… ``），否则
    锚后 60 字符内第一个反引号片段：纯标识符直接用；表达式取**最长**标识符；
    `FailCount-50` 这类派生量不认；片段本身是文件锚 ⇒ INFO（不可断言）。
  * 目标行/区间（1 基，闭区间）必须含声明符号（完整标识符；`.rs` 目标先剥注释）。
  * 文件解析：带 `/` 的路径按仓库根；裸文件名先试 registry base_dirs，再全仓 basename 索引。
  * 越界 / 解析不到 / 文件多候选全不命中 ⇒ RED。

模式：
  python -I -B tools/hygiene/scan_rust_comment_anchors.py                # 全扫，红则 rc=1
  python -I -B tools/hygiene/scan_rust_comment_anchors.py --gate         # 对 baseline 门
  python -I -B tools/hygiene/scan_rust_comment_anchors.py --freeze-baseline
  python -I -B tools/hygiene/scan_rust_comment_anchors.py --selftest     # 夹具红绿自测
  --list 列全部；--json F 落结构化结果。

基线门口径（总监 2026-12-10 裁定）：**新增红即红；已修必须出 baseline**
（baseline 里有、现在不红的条目 = stale，同样 rc=1，促使用例批次把修掉的锚
从 baseline 删除）。
"""
import argparse
import json
import os
import re
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from docs_anchor_gate import strip_rust_comments, symbol_in_text  # noqa: E402

ANCHOR = re.compile(r"`([^`\s]+?\.(?:cs|rs)):(\d+)(?:-(\d+))?`")
BACKTICK = re.compile(r"`([^`]+)`")
KW = set("""if else for while return continue break new var int byte bool string void get set
public private internal protected static readonly const out ref in null true false this base
await async using namespace class struct record interface delegate override virtual abstract""".split())

SCHEMA = "openmir2.rust-comment-anchor-baseline/1"


def comment_part(line):
    s = line.lstrip()
    if s.startswith("//") or s.startswith("/*") or s.startswith("*"):
        return s
    return None


def pick_symbol(comment, anchor_start, anchor_end):
    head = comment[:anchor_start]
    m0 = re.search(r"`([A-Za-z_][A-Za-z0-9_]*)`\s*[（：,，]?\s*$", head)
    if m0:
        return m0.group(1), "before"
    tail = comment[anchor_end:anchor_end + 60]
    m = BACKTICK.search(tail)
    frag = None if m is None else m.group(1)
    if frag is not None and ANCHOR.search("`" + frag + "`"):
        return None, "anchor-frag"
    if frag is not None:
        if re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*-\d+", frag):
            return None, "derived"
        if re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", frag):
            return frag, "pure"
        ids = [x for x in re.findall(r"[A-Za-z_][A-Za-z0-9_]*", frag)
               if x not in KW and len(x) >= 3]
        if ids:
            ids.sort(key=len, reverse=True)
            return ids[0], "expr"
    return None, "none"


def load_base_dirs(registry):
    if registry and os.path.isfile(registry):
        with open(registry, encoding="utf-8") as f:
            dirs = re.findall(r'dir\s*=\s*"([^"]*)"', f.read())
        if dirs:
            return dirs
    return [""]


def build_index(root):
    idx = {}
    for dp, dn, fns in os.walk(root):
        dn[:] = sorted(d for d in dn if d not in (".git", ".worktrees", "target", "bin", "obj", "__pycache__"))
        for f in sorted(fns):
            if f.endswith((".cs", ".rs")):
                idx.setdefault(f, []).append(os.path.join(dp, f))
    return idx


def scan(root, registry=None):
    root = os.path.abspath(root)
    base_dirs = load_base_dirs(registry)
    idx = build_index(root)
    results = []
    rs_root = os.path.join(root, "mir2-rs")
    for dp, dn, fns in os.walk(rs_root):
        dn[:] = sorted(d for d in dn if d not in (".git", "target", "__pycache__"))
        for fn in sorted(fns):
            if not fn.endswith(".rs"):
                continue
            fp = os.path.join(dp, fn)
            relf = os.path.relpath(fp, root).replace("\\", "/")
            with open(fp, encoding="utf-8", errors="replace") as f:
                for ln, line in enumerate(f, 1):
                    c = comment_part(line)
                    if not c:
                        continue
                    for m in ANCHOR.finditer(c):
                        path, n1, n2 = m.group(1), int(m.group(2)), m.group(3)
                        sym, how = pick_symbol(c, m.start(), m.end())
                        rec = {"rust_file": relf, "line": ln, "anchor": m.group(0),
                               "symbol": sym, "how": how, "status": "INFO", "detail": ""}
                        if sym is None:
                            results.append(rec)
                            continue
                        cand = []
                        if "/" in path:
                            p = os.path.join(root, path)
                            if os.path.isfile(p):
                                cand = [p]
                        else:
                            for bd in base_dirs:
                                p = os.path.join(root, bd, path)
                                if os.path.isfile(p) and p not in cand:
                                    cand.append(p)
                            for p in idx.get(path, []):
                                if p not in cand:
                                    cand.append(p)
                        lo = n1
                        hi = n1 if n2 is None else int(n2)
                        if not cand:
                            rec.update(status="RED", detail="文件不可解析")
                            results.append(rec)
                            continue
                        hit = None
                        for t in cand:
                            with open(t, encoding="utf-8", errors="replace") as f:
                                raw = f.read()
                            if t.endswith(".rs"):
                                raw = strip_rust_comments(raw)
                            lines = raw.splitlines()
                            if lo < 1 or hi > len(lines):
                                continue
                            blob = "\n".join(lines[lo - 1:hi])
                            if symbol_in_text(sym, blob):
                                hit = t
                                break
                        if hit is None:
                            rec.update(status="RED",
                                       detail="锚定行 %d-%d 不含符号（候选 %d）" % (lo, hi, len(cand)))
                        else:
                            rec["status"] = "GREEN"
                        results.append(rec)
    return results


def summarize(results):
    green = sum(1 for r in results if r["status"] == "GREEN")
    red = [r for r in results if r["status"] == "RED"]
    info = sum(1 for r in results if r["status"] == "INFO")
    return green, red, info


def red_key(r):
    return "%s|%s|%s" % (r["rust_file"], r["anchor"], r["symbol"])


def cmd_scan(root, registry, list_all=False, json_out=None):
    results = scan(root, registry)
    green, red, info = summarize(results)
    if list_all:
        for r in results:
            print("%-7s %s:%d  %s  符号=%s  %s" % (r["status"], r["rust_file"], r["line"],
                                                   r["anchor"], r["symbol"] or "-", r["detail"]))
    for r in red:
        print("RED     %s:%d  %s  符号=%s  %s" % (r["rust_file"], r["line"], r["anchor"],
                                                 r["symbol"], r["detail"]))
    print("SUMMARY 扫描 %d / GREEN %d / RED %d / INFO %d" % (len(results), green, len(red), info))
    if json_out:
        with open(json_out, "w", encoding="utf-8", newline="\n") as f:
            json.dump(results, f, ensure_ascii=False, indent=1)
    return 1 if red else 0


def cmd_freeze(root, registry, baseline):
    results = scan(root, registry)
    green, red, info = summarize(results)
    keys = sorted(red_key(r) for r in red)
    doc = {"schema": SCHEMA, "start_numbers": {"anchors": len(results), "green": green,
                                               "red": len(red), "info": info},
           "red": keys}
    with open(baseline, "w", encoding="utf-8", newline="\n") as f:
        json.dump(doc, f, ensure_ascii=False, indent=1)
        f.write("\n")
    print("BASELINE_FROZEN %s red=%d anchors=%d" % (baseline, len(keys), len(results)))
    return 0


def cmd_gate(root, registry, baseline):
    if not os.path.isfile(baseline):
        print("BASELINE_GATE_RED 缺 baseline：%s（先 --freeze-baseline）" % baseline)
        return 1
    with open(baseline, encoding="utf-8") as f:
        doc = json.load(f)
    base = list(doc.get("red") or [])
    results = scan(root, registry)
    green, red, info = summarize(results)
    cur = [red_key(r) for r in red]
    base_set, cur_set = {}, {}
    for k in base:
        base_set[k] = base_set.get(k, 0) + 1
    for k in cur:
        cur_set[k] = cur_set.get(k, 0) + 1
    new = []
    for k, n in cur_set.items():
        if n > base_set.get(k, 0):
            new.extend([k] * (n - base_set.get(k, 0)))
    stale = []
    for k, n in base_set.items():
        if n > cur_set.get(k, 0):
            stale.extend([k] * (n - cur_set.get(k, 0)))
    print("BASELINE_GATE 扫描 %d / 当前红 %d / baseline %d / 新增红 %d / stale %d"
          % (len(results), len(red), len(base), len(new), len(stale)))
    for k in sorted(new):
        print("NEW_RED    " + k)
    for k in sorted(stale):
        print("STALE      " + k)
    if new or stale:
        print("RESULT: RED")
        return 1
    print("RESULT: GREEN")
    return 0


# ---------------------------------------------------------------- selftest
def _w(p, s):
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "w", encoding="utf-8", newline="\n") as f:
        f.write(s)


def selftest():
    cases = []

    def check(name, ok, detail=""):
        cases.append((name, ok, detail))

    tmp = tempfile.mkdtemp(prefix="rust-anchor-selftest-")
    root = os.path.join(tmp, "repo")
    _w(os.path.join(root, "src/T/A.cs"),
       "class A {\n  void Foo() {}\n  int Bar;\n  int Baz;\n  // Baz only comment\n}\n")
    _w(os.path.join(root, "src/T/Other.cs"), "class Other {\n  int Q;\n}\n")
    _w(os.path.join(root, "mir2-rs/crates/x/target.rs"),
       "// Foo 只在注释里\npub fn real() {}\n")
    rs = "\n".join([
        '//! 标题',
        '/// `A.cs:2` `Foo` —— 命中',
        '/// `A.cs:1` `Foo` —— 行 1 无 Foo',
        '/// `Bar`（`A.cs:3`）—— 锚前符号',
        '/// `A.cs:4` `Baz-50` —— 派生量不认',
        '/// `A.cs:5` `Other.cs:1` —— 片段是文件锚',
        '/// `A.cs:99` `Foo` —— 越界',
        '/// `target.rs:1` `Foo` —— .rs 目标剥注释后无 Foo',
        '/// `Nope.cs:1` `Foo` —— 文件不可解析',
        'let s = "`A.cs:2` `Foo`"; // 代码行字符串不算',
        ''])
    _w(os.path.join(root, "mir2-rs/a.rs"), rs)
    _w(os.path.join(root, "tools/hygiene/docs_anchor_registry.toml"),
       '[[base_dirs]]\ndir = ""\n[[base_dirs]]\ndir = "src/T/"\n')
    reg = os.path.join(root, "tools/hygiene/docs_anchor_registry.toml")
    results = scan(root, reg)
    by = {}
    for r in results:
        by[(r["line"], r["anchor"])] = r
    check("锚总数=9 且代码行字符串不入扫（行6 含两个锚）", len(results) == 9, "n=%d" % len(results))
    check("行2 绿（纯标识符）", by[(2, "`A.cs:2`")]["status"] == "GREEN")
    check("行3 红（符号不在行）", by[(3, "`A.cs:1`")]["status"] == "RED")
    check("行4 绿（锚前符号）", by[(4, "`A.cs:3`")]["status"] == "GREEN" and by[(4, "`A.cs:3`")]["symbol"] == "Bar")
    check("行5 INFO（派生量）", by[(5, "`A.cs:4`")]["status"] == "INFO" and by[(5, "`A.cs:4`")]["how"] == "derived")
    check("行6 INFO（片段是锚）", by[(6, "`A.cs:5`")]["status"] == "INFO" and by[(6, "`A.cs:5`")]["how"] == "anchor-frag")
    check("行7 红（越界）", by[(7, "`A.cs:99`")]["status"] == "RED")
    check("行8 红（.rs 目标剥注释）", by[(8, "`target.rs:1`")]["status"] == "RED")
    check("行9 红（文件不可解析）", by[(9, "`Nope.cs:1`")]["status"] == "RED")
    g, red, info = summarize(results)
    check("汇总 9/2/4/3", (len(results), g, len(red), info) == (9, 2, 4, 3),
          "%d/%d/%d/%d" % (len(results), g, len(red), info))
    # baseline 门：冻结→绿；新增红→红；修掉→stale 红；重冻→绿
    bl = os.path.join(tmp, "baseline.json")
    rc = cmd_freeze(root, reg, bl)
    check("freeze rc=0", rc == 0)
    rc = cmd_gate(root, reg, bl)
    check("gate 冻结后绿", rc == 0)
    _w(os.path.join(root, "mir2-rs/b.rs"), '/// `A.cs:1` `Foo` —— 新红\n')
    rc = cmd_gate(root, reg, bl)
    check("gate 新增红→红", rc == 1)
    os.remove(os.path.join(root, "mir2-rs/b.rs"))
    _w(os.path.join(root, "mir2-rs/a.rs"), rs.replace('`A.cs:1` `Foo`', '`A.cs:2` `Foo`'))
    rc = cmd_gate(root, reg, bl)
    check("gate 修复未出 baseline→stale 红", rc == 1)
    rc = cmd_freeze(root, reg, bl)
    rc = cmd_gate(root, reg, bl)
    check("重冻后绿", rc == 0)
    import shutil
    shutil.rmtree(tmp, ignore_errors=True)
    bad = [c for c in cases if not c[1]]
    for name, ok, detail in cases:
        print("SELFTEST %s %s %s" % ("PASS" if ok else "FAIL", name, detail))
    if bad:
        print("SELFTEST_RED cases=%d failed=%d" % (len(cases), len(bad)))
        return 1
    print("SELFTEST_GREEN cases=%d" % len(cases))
    return 0


def main(argv):
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=os.path.dirname(os.path.dirname(HERE)))
    ap.add_argument("--registry", default="")
    ap.add_argument("--baseline", default="")
    ap.add_argument("--gate", action="store_true")
    ap.add_argument("--freeze-baseline", action="store_true")
    ap.add_argument("--selftest", action="store_true")
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--json", default="")
    a = ap.parse_args(argv)
    root = os.path.abspath(a.root)
    reg = a.registry or os.path.join(root, "tools/hygiene/docs_anchor_registry.toml")
    bl = a.baseline or os.path.join(root, "tools/hygiene/rust_comment_anchor_baseline.json")
    if a.selftest:
        return selftest()
    if a.freeze_baseline:
        return cmd_freeze(root, reg, bl)
    if a.gate:
        return cmd_gate(root, reg, bl)
    return cmd_scan(root, reg, a.list, a.json or None)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
