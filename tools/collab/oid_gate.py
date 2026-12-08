#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""oid_gate — collab 条目里处于「commit 位置」的 oid 必须解析到真实对象（卡 `openmir2-collab-oid-resolvability-gate`）。

**为什么有这道门**：walgit 对条目 body/refs 里的 oid **零校验**。今晚同一类错误在五个入口各犯一次
（review 的 `head` 手补 31 位、patch 的 `head`、`--parent` 截成 9 位 ×2、`--base/--head` 短号），
**服务端照收、三视图全绿**；直到有人手动 `git cat-file` 才发现那条 head 指向空气。
评审与合并的全部可复算性都建立在「oid 指向真实对象」上 ⇒ 把这条做成机判。

**本工具只报不改**：历史条目是签名事实，发现错误只点名，绝不回写。

**四态**（判不了 ≠ 证伪）：
  * 解析不到 ⇒ **rc=1**（点名 principal / oid / 字段 / 线程）；
  * git 不可用 / 仓库读不了 ⇒ **rc=2**；
  * oid 解析到 **blob/tree**（不在 commit 位置的意义上）⇒ **跳过并计数**（info）；
  * 全部可解析 ⇒ rc=0。
  短 oid（7 位以上、能解析）**放行并记 info** —— 今晚出事的从来不是「写短号」，是「**手补长号**」。
  空串 / 缺字段 **判红**（空不等于短）——但只对**声称带 oid 的字段**（`refs.base/head`、
  `body.head/base/reviewed_head/oid/merge_oid`）；`parent: ""` 是 walgit 的「根条目」约定、
  `merged: ""`/`false` 是「未合并」，两者都跳过并计数。
  例外（2026-12-08 合并阻塞修）：`kind=status` 条目的 `body.head` 为空串 ⇒ **不视为「声称带 oid」**
  （健康 status 条目多数根本没有该键），跳过并计数（输出可见）；其它 kind 与其它字段的空白仍判红。

**字段面**：`entry.refs.base` / `entry.refs.head`、`body.base` / `body.head` / `body.oid` /
`body.merged` / `body.merged.head` / `body.reviewed_head` / `body.merge_oid`（commit 位置）；
`entry.parent`（**条目 oid**：必须是存在的对象）。

**跨仓引用**（卡 `oid_gate-cross-repo-refs`；规范见
`docs/collab-oid-gate-cross-repo-norm-20261208.md`）：跨仓提交 sha 不得写进上述位置字段，
改写文本字段（`body.cross_repo_refs` / note / comment）并注明仓名。解析不到的位置字段值若
同时出现在文本字段，红字附「疑似跨仓引用」提示（只改措辞，不改判定/rc）；历史跨仓值按
baseline 逐条豁免，不回写。

**写侧**（`verify` 子命令，给签名脚本用）：输入必须是全 40 位小写 hex 且 `git rev-parse <oid>^{commit}`
能解析，否则 **rc=1 拒绝**——把「拒绝短号」从纪律变成工具行为。

与 [`entryrefs`](entryrefs.py) 互补：`entryrefs` 管「脚本**读**条目时取哪个字段」，本工具管
「**写**进去的值是否真实存在」。

用法：
  python -I tools/collab/oid_gate.py check [--limit N] [--json out.json]   # 默认读 tools/collab/oid_gate_baseline.json
  python -I tools/collab/oid_gate.py check --no-baseline                   # 关闭豁免（恢复严格判定）
  python -I tools/collab/oid_gate.py verify <oid> [...]        # 全 oid 才过，打印解析结果
  python -I tools/collab/oid_gate.py --selftest                # 合成夹具自证
"""
import argparse
import contextlib
import datetime
import io
import json
import os
import re
import subprocess
import sys

FULL_OID_RE = re.compile(r"^[0-9a-f]{40}$")
#: 嵌套自测保护：`gate` 会调 `selfcheck()`，而「接线牙」又要在夹具里调 `main(["gate",…])`——
#: 不挡住会无限递归。嵌套时跳过夹具（**真仓库 check 仍照常跑**，那才是要验的东西）。
_IN_SELFTEST = False
DEFAULT_LIMIT = 200
COMMIT_FIELDS = ("base", "head", "oid", "merged", "merged.head", "reviewed_head", "merge_oid")


class GitUnavailable(Exception):
    """git 跑不起来 / 仓库读不了 ⇒ 判不了（rc=2），不是证伪。"""


def _clean_env():
    drop = {"GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR",
            "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES"}
    return {k: v for k, v in os.environ.items() if k not in drop}


def _git(repo, args, git_cmd=("git",), timeout=120):
    try:
        p = subprocess.run(list(git_cmd) + ["-C", str(repo)] + list(args),
                           capture_output=True, text=True, timeout=timeout, env=_clean_env())
    except (OSError, subprocess.SubprocessError) as ex:
        raise GitUnavailable("git 跑不起来（%s）" % ex)
    # 128 = `fatal: Not a valid object name`（对象不存在，属于**解析不到**而不是 git 坏了）
    if p.returncode not in (0, 1, 128):
        raise GitUnavailable("git %s rc=%d：%s" % (" ".join(args), p.returncode,
                                                  (p.stderr or "").strip()[:160]))
    return p


def load_entries(repo, limit=DEFAULT_LIMIT, git_cmd=("git",), since=None):
    """读最近的条目（按 ts 倒序取 limit 条）。返回 (entries, 库内可读条目总数)。"""
    out = _git(repo, ["for-each-ref", "--format=%(refname) %(objectname)",
                      "refs/collab/inbox/"], git_cmd=git_cmd).stdout
    # 注意：ref 名末段是 **walgit 的 32 位条目 id**（不是 git 对象名；`cat-file --batch`
    # 不接受缩写，会报 missing）⇒ 必须用 `%(objectname)` 的 40 位 blob oid 去批量读。
    refs = [ln.split() for ln in out.splitlines() if ln.strip()]
    if not refs:
        return [], 0
    names = [r[0] for r in refs]
    oids = [r[1] for r in refs]
    payload = "".join(o + "\n" for o in oids).encode()
    try:
        p = subprocess.run(list(git_cmd) + ["-C", str(repo), "cat-file", "--batch"],
                           input=payload, capture_output=True, timeout=300, env=_clean_env())
    except (OSError, subprocess.SubprocessError) as ex:
        raise GitUnavailable("git cat-file --batch 失败（%s）" % ex)
    buf, pos, entries, seen = p.stdout, 0, [], 0
    while pos < len(buf):
        nl = buf.find(b"\n", pos)
        if nl < 0:
            break
        header = buf[pos:nl].decode("utf-8", "replace").split()
        pos = nl + 1
        if len(header) < 3:
            continue
        oid, typ, size = header[0], header[1], int(header[2])
        body = buf[pos:pos + size]
        pos += size + 1
        if typ != "blob":
            continue
        try:
            e = json.loads(body.decode("utf-8"))
        except ValueError:
            continue
        seen += 1
        idx = oids.index(oid)
        principal = names[idx].split("/")[3] if names[idx].count("/") >= 3 else "?"
        entries.append((principal, e.get("id", "?"), oid, e))
    entries.sort(key=lambda t: int(t[3].get("ts") or 0), reverse=True)
    return _window(entries, limit, since), seen


#: 这些字段**空了就是错**（一条 patch/review 声称有 base/head 却留空 ⇒ 无从对账）。
EMPTY_IS_RED = {"refs.base", "refs.head", "body.base", "body.head",
                "body.reviewed_head", "body.oid", "body.merge_oid"}
#: 这些字段空/假是**正常状态**（未合并 / 根条目无 parent），跳过不判。
EMPTY_IS_OK = {"body.merged", "body.merged.head", "parent"}


def _window(entries, limit, since):
    """扫描窗口：`--since` 给定时**绝不按 `--limit` 截断**（A4：窗口缩小也必须抓得到新坏条目）。

    内部先按 ts 倒序（与 `load_entries` 同序），保证 `limit` 截的是「最新的 N 条」。
    """
    entries = sorted(entries, key=lambda e: int(e[3].get("ts") or 0), reverse=True)
    if since is not None:
        return [e for e in entries if int(e[3].get("ts") or 0) >= int(since)]
    return entries[:limit]


def load_entry_ids(repo, git_cmd=("git",)):
    """所有条目的 **walgit 条目 id**（ref 名末段，32 位 hex；**不是 git 对象名**）。"""
    out = _git(repo, ["for-each-ref", "--format=%(refname)", "refs/collab/inbox/"],
               git_cmd=git_cmd).stdout
    return {ln.rsplit("/", 1)[-1] for ln in out.splitlines() if ln.strip()}


#: 仓库内缺省豁免清单（卡 `openmir2-oid-gate-default-baseline`；与 `--audit-baseline` 现有口径对齐）。
DEFAULT_BASELINE_REL = ("tools", "collab", "oid_gate_baseline.json")


def default_baseline_path(repo):
    """仓库内缺省 baseline 的路径（不判断存在性；缺失交给 `load_baseline` ⇒ rc=2）。"""
    return os.path.join(repo, *DEFAULT_BASELINE_REL)


DATE_RE = re.compile(r"\b(\d{4}-\d{2}-\d{2})\b")
#: 所有条目都必须有的六个字段（历史口径）。
BASELINE_BASE_FIELDS = ("principal", "thread", "entry_oid", "field", "value", "reason")
#: 新条目（不在 `grandfathered_entry_oids` 里的）额外强制的两个字段（卡 C26）。
BASELINE_STRICT_FIELDS = BASELINE_BASE_FIELDS + ("added_at", "added_by")
#: reason 的最小长度（字符数，卡 C26）。
REASON_MIN_CHARS = 40


def _registered_principals(repo, git_cmd=("git",)):
    """`refs/collab/meta/principals/<name>` 里已登记的 principal 名集合。"""
    out = subprocess.run(
        list(git_cmd) + ["-C", repo, "for-each-ref", "--format=%(refname)",
                         "refs/collab/meta/principals/"],
        capture_output=True)
    if out.returncode != 0:
        raise GitUnavailable("读不到 principals refs（判不了 added_by 是否已登记）：%s"
                             % out.stderr.decode("utf-8", "replace").strip()[:120])
    names = set()
    for ref in out.stdout.decode("utf-8", "replace").split():
        names.add(ref.rsplit("/", 1)[-1])
    return names


def load_baseline(path, repo=".", git_cmd=("git",)):
    """读 baseline 豁免清单（**逐条、可审计**）。

    缺失 / 读不了 / 空清单 ⇒ 抛 `GitUnavailable`（rc=2：**判不了**，不许静默全绿）；
    非法条目（通配 / 空值 / 缺字段）⇒ 抛 `ValueError`（rc=1：豁免必须带**具体** oid 与理由）。

    卡 C26（`openmir2-oidgate-baseline-format`）：**新条目**必须带全八字段——
    `added_at` 为 `YYYY-MM-DD` 且 ≤ 今天、`added_by` 已在
    `refs/collab/meta/principals/` 登记、`reason` ≥ 40 字符且含日期；`entry_oid` 在对象库
    不可达时**只 WARN**（`BASELINE_ENTRY_UNREACHABLE <oid>`），但要求 reason 写明"不可达"
    （C24 正是 blob 已不可达的条目）。既有历史条目通过 `grandfathered_entry_oids`（按
    entry_oid 列名）grandfather，只过基础六字段检查。
    """
    if not path:
        raise GitUnavailable("未给 baseline（历史坏条目无处登记，判不了）")
    if not os.path.isfile(path):
        raise GitUnavailable("baseline 文件缺失：%s" % path)
    try:
        with io.open(path, encoding="utf-8") as fh:
            data = json.load(fh)
    except (OSError, ValueError) as ex:
        raise GitUnavailable("baseline 读不了（%s）" % ex)
    entries = data.get("entries")
    if not isinstance(entries, list) or not entries:
        raise GitUnavailable("baseline 为空（不知道豁免什么 ⇒ 等于没校验）：%s" % path)
    grandfathered = set()
    gf = data.get("grandfathered_entry_oids")
    if gf is not None:
        if not isinstance(gf, list) or any(
                not re.match(r"^[0-9a-f]{40}$", str(x)) for x in gf):
            raise ValueError("grandfathered_entry_oids 必须是 40 位 hex blob oid 列表")
        grandfathered = {str(x) for x in gf}
    principals = None
    today = datetime.date.today()
    out = []
    for e in entries:
        if not isinstance(e, dict):
            raise ValueError("baseline 条目不是对象：%r" % (e,))
        eoid = str(e.get("entry_oid") or "")[:9]
        missing = [k for k in BASELINE_BASE_FIELDS if not e.get(k)]
        if missing:
            raise ValueError("baseline 条目缺字段 %s（豁免必须逐条带 principal/thread/entry_oid/"
                             "field/value/reason）" % missing)
        if not re.match(r"^[0-9a-f]{40}$", str(e["entry_oid"])):
            raise ValueError("baseline 的 entry_oid 必须是 40 位 blob oid（%r）" % (e["entry_oid"],))
        v = str(e["value"])
        if "*" in v or "…" in v or "..." in v:
            raise ValueError("baseline 不许通配（%s）" % v)
        if not re.match(r"^[0-9a-fA-F]{7,40}$", v):
            raise ValueError("baseline 的 value 不是 hex oid（%r）" % v)
        eo = str(e["entry_oid"])
        if eo in grandfathered:
            out.append((e["principal"], e["thread"], eo, e["field"], v))
            continue
        # ---- C26：新条目从严 ----
        missing = [k for k in BASELINE_STRICT_FIELDS if not str(e.get(k) or "").strip()]
        if missing:
            raise ValueError("baseline 条目（%s）缺字段 %s（新条目必须带全八字段；历史条目请登记到"
                             " grandfathered_entry_oids）" % (eoid, missing))
        added_at = str(e["added_at"]).strip()
        if not re.match(r"^\d{4}-\d{2}-\d{2}$", added_at):
            raise ValueError("baseline 条目（%s）的 added_at 必须是 YYYY-MM-DD（%r）"
                             % (eoid, added_at))
        try:
            added_date = datetime.date.fromisoformat(added_at)
        except ValueError:
            raise ValueError("baseline 条目（%s）的 added_at 不是合法日期（%r）"
                             % (eoid, added_at))
        if added_date > today:
            raise ValueError("baseline 条目（%s）的 added_at 不得晚于今天（%s > %s）"
                             % (eoid, added_at, today.isoformat()))
        reason = str(e["reason"]).strip()
        if len(reason) < REASON_MIN_CHARS:
            raise ValueError("baseline 条目（%s）的 reason 过短（%d < %d 字符）：豁免必须写清调查"
                             "结论" % (eoid, len(reason), REASON_MIN_CHARS))
        if not DATE_RE.search(reason):
            raise ValueError("baseline 条目（%s）的 reason 必须含日期（YYYY-MM-DD）" % eoid)
        added_by = str(e["added_by"]).strip()
        if principals is None:
            principals = _registered_principals(repo, git_cmd)
        if added_by not in principals:
            raise ValueError("baseline 条目（%s）的 added_by %r 未在 refs/collab/meta/principals/ "
                             "登记" % (eoid, added_by))
        if subprocess.run(list(git_cmd) + ["-C", repo, "cat-file", "-e", eo],
                          capture_output=True).returncode != 0:
            if "不可达" not in reason:
                raise ValueError("baseline 条目（%s）的 entry_oid 在对象库不可达，reason 必须写明"
                                 "「不可达」（现为 %r）" % (eoid, reason[:40]))
            print("BASELINE_ENTRY_UNREACHABLE %s" % eo)
        out.append((e["principal"], e["thread"], eo, e["field"], v))
    return out


def oid_fields(entry):
    """条目里处于 commit 位置的 oid，+ 每条目一次 parent（条目 oid）。

    返回值里的值可能是**自由文本**（编排常常写 `"base": "master `cf5f2c630`"`）⇒
    真正取 oid 的动作在 `check_entries` 里做（用 `[0-9a-f]{7,40}` 抠出来逐个解析）。
    """
    out = []
    refs = entry.get("refs") or {}
    body = entry.get("body") or {}
    if isinstance(refs, dict):
        for k in ("base", "head"):
            if k in refs:
                out.append(("refs." + k, refs[k], "commit"))
    for k in COMMIT_FIELDS:
        cur, ok = body, True
        for part in k.split("."):
            if isinstance(cur, dict) and part in cur:
                cur = cur[part]
            else:
                ok = False
                break
        if ok and cur is not None:
            out.append(("body." + k, cur, "commit"))
    if "parent" in entry:
        out.append(("parent", entry["parent"], "entry"))
    return out


def _resolve(repo, oid, want_commit, git_cmd):
    """返回 'commit' / 'other' / None（解析不到）；git 不可用 ⇒ 抛 GitUnavailable。"""
    if not isinstance(oid, str) or not oid.strip():
        return None
    spec = oid.strip()
    p = _git(repo, ["cat-file", "-t", spec + "^{commit}" if want_commit else spec],
             git_cmd=git_cmd)
    if p.returncode == 0:
        return "commit"
    q = _git(repo, ["cat-file", "-t", spec], git_cmd=git_cmd)
    return "other" if q.returncode == 0 else None


def _text_ref_fields(entry):
    """条目里**非 commit 位置**的字符串叶子：[(字段路径, 文本)]（供跨仓诊断提示用，不参与判定）。"""
    out = []

    def _add(path, val):
        if isinstance(val, str):
            out.append((path, val))
        elif isinstance(val, list):
            for x in val:
                if isinstance(x, str):
                    out.append((path, x))

    body = entry.get("body")
    if isinstance(body, dict):
        def _walk(node, prefix):
            for k, v in node.items():
                path = prefix + "." + str(k) if prefix else str(k)
                if path.startswith("body.") and path[5:] in COMMIT_FIELDS:
                    continue        # 位置字段本身已在 oid_fields 里判过
                if isinstance(v, dict):
                    _walk(v, path)
                else:
                    _add(path, v)
        _walk(body, "body")
    return out


def _cross_repo_hint(entry, field, cand):
    """诊断提示（卡 `oid_gate-cross-repo-refs`）：位置字段的值解析不到、但同值出现在文本字段
    ⇒ 疑似跨仓引用。**只加提示，不改 rc/判定**（B 臂）。"""
    for path, text in _text_ref_fields(entry):
        if cand.lower() in text.lower():
            return ("；提示：%s=%s 同时出现在文本字段 %s ⇒ 疑似跨仓引用——跨仓 sha 按规范"
                    "应写文本字段（body.cross_repo_refs / note / comment）并注明仓名，"
                    "见 docs/collab-oid-gate-cross-repo-norm-20261208.md"
                    % (field, cand, path))
    return ""


def check_entries(entries, repo, git_cmd=("git",), entry_ids=None, baseline=None):
    """四态判定。返回 (rc, detail, stats)。"""
    stats = {"entries": len(entries), "oids": 0, "ok": 0, "short": 0,
             "non_commit": 0, "bad": 0, "empty": 0, "exempted": 0, "ellipsis": 0,
             "explanatory": 0, "status_empty_head": 0}
    bad, short_hits, skipped, exempt = [], [], [], []
    baseline = set(baseline or [])
    used_baseline = set()

    def _flag(principal, thread, entry_oid, field, value, message):
        """判红前先看这条是不是**逐条登记过**的历史豁免（A1：不许一刀切忽略 parent）。

        **键必须含 `thread` 与 `entry_oid`**（reviewer-21 实测：只按 (principal,field,value)
        豁免时，**新卡复用旧坏 parent 也被豁免** ⇒ 豁免外溢）。所以豁免精确到「这条条目」。
        """
        key = (principal, thread, entry_oid, field, value)
        if key in baseline:
            stats["exempted"] += 1
            used_baseline.add(key)
            exempt.append("豁免 %s / %s / 条目 %s / %s=%s"
                          % (principal, thread, entry_oid[:9], field, value))
        else:
            bad.append(message)
    oid_re = re.compile(r"[0-9a-f]{7,40}")
    try:
        for principal, thread, eoid, entry in entries:
            for field, value, kind in oid_fields(entry):
                text = value if isinstance(value, str) else ""
                if not text.strip():
                    if field in EMPTY_IS_OK:
                        skipped.append("%s 空（未合并/根条目，正常）" % field)
                    elif field in EMPTY_IS_RED:
                        if field == "body.head" and entry.get("kind") == "status":
                            # 2026-12-08：kind=status 不声称 oid（健康条目根本没有该键）；
                            # 空串跳过并计数。其它 kind / 其它字段的空白仍判红。
                            stats["status_empty_head"] += 1
                            skipped.append("%s 空（kind=status：不声称 oid，跳过）" % field)
                        else:
                            stats["oids"] += 1
                            stats["empty"] += 1
                            _flag(principal, thread, eoid, field, "",
                                  "空值：%s / %s / %s / 条目 %s ⇒ 空不等于短，判红"
                                  % (principal, thread, field, str(eoid)[:9]))
                    continue
                # 用 `finditer` 的 **span** 取当前候选的尾部：同一 hex 片段在文本里出现多次时，
                # `text.find(cand)` 永远命中第一处 ⇒ 位置判断错位（① 第二个该跳过却红；
                # ② 第二个该判红却被跳过）。
                matches = list(oid_re.finditer(text))
                if not matches:
                    skipped.append("%s 不含 oid（自由文本：%r）" % (field, text[:40]))
                    continue
                _declared_seen = False
                _pure_oid = bool(re.fullmatch(r"[0-9a-fA-F]{7,40}", text.strip()))
                for _m in matches:
                    cand = _m.group(0)
                    # 卡 `openmir2-oid-gate-ellipsis-abbrev`：**紧跟省略号**的 hex 片段是
                    # 展示缩写（如 `binary sha 31c0dec8…`），不是 oid 声明 ⇒ 跳过计 info。
                    # 只放宽 `body.*` 自由文本；`refs.*` 的严格性不变（A3）。
                    _tail = text[_m.end():_m.end() + 3]
                    if (field.startswith("body.")
                            and (_tail.startswith("…") or _tail.startswith("..."))):
                        stats["ellipsis"] += 1
                        skipped.append("%s=%s（紧跟省略号 ⇒ 展示缩写，跳过）"
                                       % (field, cand))
                        continue
                    # 卡 `openmir2-oid-baseline-audit-free-text` 的续修：**body.head / body.base
                    # 的自由文本**只把**第一个**（非省略号）候选当 oid 声明去解析；
                    # 其后候选是说明性片段（如 `binary sha e49a8ede`）⇒ 跳过计 info。
                    # 纯 oid 值、refs.*、parent 的严格性不变。
                    if (field in ("body.head", "body.base") and not _pure_oid
                            and _declared_seen):
                        stats["explanatory"] += 1
                        skipped.append("%s=%s（首个候选之后的说明性片段，跳过）"
                                       % (field, cand))
                        continue
                    _declared_seen = True
                    stats["oids"] += 1
                    if kind == "entry":
                        # parent 指的是**条目本身**——它是 git **blob** 对象（thread 视图里的 oid 就是
                        # blob oid），所以判据是「对象存在」，而不是「是 commit」。
                        state = _resolve(repo, cand, False, git_cmd)
                    else:
                        state = _resolve(repo, cand, True, git_cmd)
                    if state is None:
                        stats["bad"] += 1
                        _flag(principal, thread, eoid, field, cand,
                              "解析不到：%s / %s / %s=%s（条 %s，原文 %r）%s"
                              % (principal, thread, field, cand, str(eoid)[:9], text[:48],
                                 (_cross_repo_hint(entry, field, cand)
                                  if kind == "commit" else "")))
                    elif state == "other":
                        stats["non_commit"] += 1
                        skipped.append("%s=%s（非 commit ⇒ 跳过计数）" % (field, cand))
                    else:
                        stats["ok"] += 1
                        if not FULL_OID_RE.match(cand):
                            stats["short"] += 1
                            short_hits.append("%s=%s" % (field, cand))
    except GitUnavailable as ex:
        return 2, "判不了：%s" % ex, stats
    if not entries:
        return 2, "扫描到 0 条条目 ⇒ 判不了（扫了 0 个不许算绿）", stats
    detail = ("扫描 %d 条条目 / %d 个 oid：可解析 %d（其中短 oid %d）、非 commit 跳过 %d、"
              "空值 %d、status 空 head 跳过 %d、解析不到 %d（其中已豁免 %d）、省略号缩写跳过 %d、"
              "说明性片段跳过 %d"
              % (stats["entries"], stats["oids"], stats["ok"], stats["short"],
                 stats["non_commit"], stats["empty"], stats["status_empty_head"],
                 stats["bad"], len(exempt), stats["ellipsis"], stats["explanatory"]))
    stats["exempted"] = len(exempt)
    stats["baseline_total"] = len(baseline)
    stats["baseline_unused"] = len(baseline - used_baseline)
    if exempt:
        detail = ("豁免 %d 处（逐条）：%s || " % (len(exempt), "；".join(exempt[:8]))) + detail
    if baseline:
        detail += "；baseline 共 %d 条（命中 %d，未命中 %d）" % (
            stats["baseline_total"], len(used_baseline), stats["baseline_unused"])
    if bad:
        return 1, "；".join(bad[:12]) + ("（共 %d 处）" % len(bad)) + " || " + detail, stats
    if short_hits:
        detail += "；info：短 oid %d 处（可解析即放行）：%s" % (
            len(short_hits), "、".join(short_hits[:6]))
    if skipped:
        detail += "；info：跳过 %d 处（根条目无 parent / 未合并 / 自由文本 / 非 commit）" % len(skipped)
    return 0, detail, stats


def real_check(repo, limit=DEFAULT_LIMIT, baseline_path=None, since=None, git_cmd=("git",)):
    """真仓库检查（`check` 与 `gate` 共用）。返回 (rc, detail, stats)。

    **这是合并门真正该调的那条路**：`--selftest` 只跑合成夹具，不等于这条已被调用（规则 36）。
    """
    try:
        entries, total = load_entries(repo, limit, git_cmd=git_cmd, since=since)
        ids = load_entry_ids(repo, git_cmd)
        baseline = load_baseline(baseline_path, repo=repo) if baseline_path else []
    except GitUnavailable as ex:
        return 2, "判不了：%s" % ex, {}
    except ValueError as ex:
        return 1, "baseline 非法：%s" % ex, {}
    rc, detail, stats = check_entries(entries, repo, entry_ids=ids, baseline=baseline)
    scope = ("ts >= %s" % since) if since is not None else ("最近 %d 条" % len(entries))
    detail = "（库内共 %d 条；范围 %s，实扫 %d 条）%s" % (total, scope, len(entries), detail)
    return rc, detail, stats


def verify_oids(repo, values, git_cmd=("git",)):
    """写侧：全 40 位小写 hex 且能解析到 commit；否则拒绝（rc=1）。"""
    problems, resolved = [], []
    for v in values:
        if not isinstance(v, str) or not FULL_OID_RE.match(v.strip()):
            problems.append("拒绝非全 oid：%r（要 40 位小写 hex）" % (v,))
            continue
        try:
            state = _resolve(repo, v.strip(), True, git_cmd)
        except GitUnavailable as ex:
            return 2, "判不了：%s" % ex, []
        if state != "commit":
            problems.append("拒绝解析不到 commit 的 oid：%s" % v.strip())
        else:
            resolved.append(v.strip())
    if problems:
        return 1, "；".join(problems), resolved
    return 0, "全部 oid 可解析（%d 个）" % len(resolved), resolved


def verify_parent(repo, values, git_cmd=("git",)):
    """写侧（父条目）：必须是非空 hex 且 `git cat-file -t` 解析得到对象（条目 id 是 32 位缩写）。"""
    problems = []
    for v in values:
        if not isinstance(v, str) or not v.strip():
            problems.append("拒绝空 parent：%r（根条目请显式写空并说明，不要塞占位）" % (v,))
            continue
        if not re.match(r"^[0-9a-f]{7,40}$", v.strip().lower()):
            problems.append("拒绝非 hex parent：%r" % (v,))
            continue
        try:
            state = _resolve(repo, v.strip(), False, git_cmd)
        except GitUnavailable as ex:
            return 2, "判不了：%s" % ex
        if state is None:
            problems.append("拒绝解析不到的 parent（不是存在的对象）：%s" % v.strip())
    if problems:
        return 1, "；".join(problems)
    return 0, "parent 全部可解析（%d 个）" % len(values)


def _baseline_count(path):
    try:
        with io.open(path, encoding="utf-8") as fh:
            data = json.load(fh)
        return len(data.get("entries") or [])
    except Exception:
        return 0

def audit_baseline(repo, path, git_cmd=("git",)):
    """逐条核 baseline 的 `entry_oid`（卡 `openmir2-oid-gate-baseline-audit` A1）。

    每条必须：`git cat-file -t <entry_oid>` **是 blob**；解析后 `actor == principal`、
    `id == thread`、`field` 的值等于登记的 `value`。

    返回 `(rc, red, undec)`：
      * `rc=0` 全部可核；`rc=1` 有**不一致**（逐条点名）；`rc=2` **判不了**
        （文件缺失/读不了/条目缺字段/blob 解析不了）。
    **手抄错 entry_oid 会让豁免静默失效**——本模式就是把那一点变成红。
    """
    if not path or not os.path.isfile(path):
        return 2, [], ["baseline 文件缺失/未给：%s" % path]
    try:
        with io.open(path, encoding="utf-8") as fh:
            data = json.load(fh)
    except (OSError, ValueError) as ex:
        return 2, [], ["baseline 读不了：%s" % ex]
    entries = data.get("entries")
    if not isinstance(entries, list) or not entries:
        return 2, [], ["baseline 为空：没有任何可核对象（不等于通过）"]
    red, undec, ok = [], [], 0
    for i, e in enumerate(entries):
        tag = "entries[%d]" % i
        if not isinstance(e, dict):
            undec.append("%s 不是对象（判不了）" % tag)
            continue
        # `value` 允许空串（条目字段本身为空）⇒ 只要求**键存在**；其余要求非空
        missing = [k for k in ("principal", "thread", "entry_oid", "field", "value", "reason")
                   if k not in e or (k != "value" and not e.get(k))]
        if missing:
            undec.append("%s 缺字段 %s（判不了）" % (tag, missing))
            continue
        oid = str(e["entry_oid"])
        if not re.match(r"^[0-9a-f]{40}$", oid):
            undec.append("%s entry_oid 不是 40 位 hex：%r（判不了）" % (tag, oid))
            continue
        p = _git(repo, ["cat-file", "-t", oid], git_cmd=git_cmd)
        if p.returncode != 0:
            red.append("%s entry_oid %s 解析不到（不是现有对象）" % (tag, oid))
            continue
        kind = (p.stdout or "").strip()
        if kind != "blob":
            red.append("%s entry_oid %s 是 %s，不是 blob" % (tag, oid, kind))
            continue
        q = _git(repo, ["cat-file", "-p", oid], git_cmd=git_cmd)
        try:
            raw = json.loads(q.stdout)
        except ValueError as ex:
            undec.append("%s blob 解析不了：%s" % (tag, ex))
            continue
        entry = raw.get("entry") if isinstance(raw, dict) and isinstance(raw.get("entry"), dict) else raw
        if not isinstance(entry, dict):
            undec.append("%s blob 不是条目对象（判不了）" % tag)
            continue
        problems = []
        if entry.get("actor") != e["principal"]:
            problems.append("principal 登记 %r ≠ 条目 actor %r" % (e["principal"], entry.get("actor")))
        if entry.get("id") != e["thread"]:
            problems.append("thread 登记 %r ≠ 条目 id %r" % (e["thread"], entry.get("id")))
        want_field = e["field"]
        want_value = str(e["value"]).strip().lower()
        have = None
        for name, val, _kind in oid_fields(entry):
            if name == want_field:
                have = str(val)
                break
        if have is None:
            problems.append("条目里没有字段 %s" % want_field)
        else:
            raw = have.strip()
            raw_l = raw.lower()
            # 卡 `openmir2-oid-baseline-audit-free-text`：**纯 oid 字段**（整段就是 7–40 位 hex）
            # 仍要求逐字相等；**自由文本字段**（如 parent 写成「refs/… 0080494a… 7668c284…」）
            # 按**候选 oid 出现**匹配 —— 与 check 同口径（`[0-9a-f]{7,40}` 抠候选），
            # 否则「登记值 == 整段原文」对自由文本永远不可能满足（entries[4] 的历史红）。
            if raw == "" and want_value == "":
                pass  # 空字段对空登记值：一致（load_baseline 允许 value 为空串）
            elif re.fullmatch(r"[0-9a-fA-F]{7,40}", raw):
                if raw_l != want_value:
                    problems.append("字段 %s 是纯 oid，登记 %r ≠ 条目 %r"
                                    % (want_field, e["value"], have))
            else:
                cands = [c.lower() for c in re.findall(r"[0-9a-fA-F]{7,40}", raw)]
                if want_value not in cands:
                    problems.append("字段 %s 的自由文本里没有候选 %r（候选=%r）"
                                    % (want_field, e["value"], cands))
        if problems:
            red.append("%s（entry_oid %s）：%s" % (tag, oid, "；".join(problems)))
        else:
            ok += 1
    rc = 1 if red else (2 if undec else 0)
    return rc, red, undec


def _audit_teeth():
    """baseline 审计的五态牙（卡 `openmir2-oid-gate-baseline-audit` A2）。临时仓库，不碰真仓库。"""
    import shutil
    import tempfile
    ok = []

    def chk(cond, name):
        ok.append((name, bool(cond)))

    tmp = tempfile.mkdtemp(prefix="oid-audit-")
    env = {k: v for k, v in os.environ.items()
           if k not in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE")}
    try:
        subprocess.run(["git", "init", "-q", tmp], check=True, env=env)
        entry = {"version": 1, "kind": "status", "id": "card-a", "actor": "p",
                 "parent": "", "sig": "", "ts": 0, "body": {"x": 1}}
        blob = json.dumps(entry).encode()
        h = subprocess.run(["git", "-C", tmp, "hash-object", "-w", "--stdin"],
                           input=blob, capture_output=True, check=True, env=env).stdout.decode().strip()
        # C26：C1 牙里 `main` 审计后会继续跑真仓库 check ⇒ baseline 走严格校验 ⇒
        # `added_by: "t"` 必须在 tmp 仓库的 principals 里登记。
        subprocess.run(["git", "-C", tmp, "update-ref",
                        "refs/collab/meta/principals/t", h], check=True, env=env)
        good = {"principal": "p", "thread": "card-a", "entry_oid": h, "field": "parent",
                "value": "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
                "reason": "2026-10-27 审计夹具：parent 为臆造 oid、对象不存在，只登记不回写。",
                "added_at": "2026-10-27", "added_by": "t"}

        def run_with(entries):
            path = os.path.join(tmp, "baseline.json")
            with io.open(path, "w", encoding="utf-8", newline="") as fh:
                fh.write(json.dumps({"format": "oid-gate-baseline/1", "entries": entries}))
            return audit_baseline(tmp, path)

        # ① 全 0 entry_oid ⇒ rc=1
        zero = dict(good, entry_oid="0" * 40)
        rc, red, undec = run_with([zero])
        chk(rc == 1 and red, "牙①：全 0 entry_oid ⇒ rc=1")
        # ② thread 改错 ⇒ rc=1
        rc, red, undec = run_with([dict(good, thread="card-OTHER")])
        chk(rc == 1 and any("thread" in r for r in red), "牙②：thread 改错 ⇒ rc=1")
        # ③ value 改错 ⇒ rc=1
        rc, red, undec = run_with([dict(good, value="cafebabecafebabecafebabecafebabecafebabe")])
        chk(rc == 1 and any("字段" in r for r in red), "牙③：value 改错 ⇒ rc=1")
        # ④ 完全正确 ⇒ rc=0（entry 的 parent 为空串，登记值也应为空串）
        exact = dict(good, value="")
        rc, red, undec = run_with([dict(exact, value="x")])
        # parent 为空 ⇒ 与登记 "x" 不符 ⇒ rc=1；正确形态用空值登记：
        ok_entry = dict(good, value="")
        rc2, red2, undec2 = run_with([ok_entry])
        chk(rc == 1, "牙④a：value 与条目不符（空 vs x）⇒ rc=1")
        chk(rc2 == 0 and not red2 and not undec2, "牙④b：完全正确 ⇒ rc=0")

        # ---- 自由文本字段按**候选 oid 出现**匹配（卡 openmir2-oid-baseline-audit-free-text）----
        def _blob_for(ent):
            b = json.dumps(ent).encode()
            return subprocess.run(["git", "-C", tmp, "hash-object", "-w", "--stdin"],
                                  input=b, capture_output=True, check=True,
                                  env=env).stdout.decode().strip()

        # ⑤ entries[4] 的历史形态：parent 是自由文本，登记值是其中一个 32-hex 候选 ⇒ rc=0
        free_entry = dict(entry, parent="refs/collab/inbox/p/0080494a37c0a623179b3334910864f1 "
                                        "7668c284e611c7c307150dc6c9e08e1ac0e41642")
        free_ok = {"principal": "p", "thread": "card-a", "entry_oid": _blob_for(free_entry),
                   "field": "parent", "value": "0080494a37c0a623179b3334910864f1", "reason": "r"}
        rc5, red5, _ = run_with([free_ok])
        chk(rc5 == 0 and not red5,
            "牙⑤ 自由文本字段：登记值是文本里的候选 ⇒ rc=0（整段相等的老口径不可能满足）")
        # ⑥ 登记一个文本里不存在的候选 ⇒ 仍红（放宽不得外溢）
        rc6, red6, _ = run_with([dict(free_ok, value="cafebabecafebabecafebabecafebabecafebabe")])
        chk(rc6 == 1 and red6, "牙⑥ 自由文本里的**错误**候选 ⇒ 仍红")
        # ⑦ 纯 oid 字段仍逐字相等：父字段是 40-hex 时，登记它的前缀（也是候选）依然红
        pure_entry = dict(entry, parent="deadbeefdeadbeefdeadbeefdeadbeefdeadbeef")
        pure_ok = {"principal": "p", "thread": "card-a", "entry_oid": _blob_for(pure_entry),
                   "field": "parent", "value": "deadbeef", "reason": "r"}
        rc7, red7, _ = run_with([pure_ok])
        chk(rc7 == 1 and red7, "牙⑦ 纯 oid 字段：前缀候选不算相等 ⇒ 仍红")
        # ⑧ 条目里根本没有该字段 ⇒ 仍红（放宽不得变成「任意字段候选即可」）
        no_field = {"principal": "p", "thread": "card-a", "entry_oid": h,
                    "field": "body.oid", "value": "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
                    "reason": "r"}
        rc8, red8, _ = run_with([no_field])
        chk(rc8 == 1 and red8, "牙⑧ 条目里没有登记字段 ⇒ 仍红")
        # N3：`field = refs.head` 也要能核（现有只覆盖 parent）
        entry_r = {"version": 1, "kind": "patch", "id": "card-r", "actor": "p",
                   "parent": "", "sig": "", "ts": 0,
                   "refs": {"base": "0" * 0 + "a" * 40, "head": "b" * 40}, "body": {}}
        h_r = subprocess.run(["git", "-C", tmp, "hash-object", "-w", "--stdin"],
                             input=json.dumps(entry_r).encode(), capture_output=True,
                             check=True, env=env).stdout.decode().strip()
        rc_r, red_r, _ = run_with([{"principal": "p", "thread": "card-r", "entry_oid": h_r,
                                    "field": "refs.head", "value": "b" * 40, "reason": "r"}])
        chk(rc_r == 0 and not red_r, "牙⑥：field=refs.head 绑定一致 ⇒ rc=0")
        rc_r2, red_r2, _ = run_with([{"principal": "p", "thread": "card-r", "entry_oid": h_r,
                                      "field": "refs.head", "value": "c" * 40, "reason": "r"}])
        # 卡 `openmir2-oid-gate-audit-polish` A1：**只断 rc 的牙分不清两种原因**——把审计的
        # 「值不符」分支删掉后，条目照样被判红（`None` 走「没有字段」那一支），牙仍然绿。
        # 所以这里同时钉诊断文本：必须点名「字段 refs.head 登记 … ≠ 条目 …」，且**不是**缺字段。
        chk(rc_r2 == 1 and any("字段 refs.head" in r and "≠ 条目" in r and "没有字段" not in r
                               for r in red_r2),
            "牙⑥b：field=refs.head 值不符 ⇒ rc=1 且点名「登记≠条目」（与「没有字段」分开）")
        # ⑥c：**对照**——条目里根本没有 refs.head（refs 只带 base）⇒ rc=1 且点名缺字段。
        # ⑥b/⑥c 一起把「值不符」与「字段不存在」两条诊断都钉住。
        entry_nh = {"version": 1, "kind": "patch", "id": "card-r", "actor": "p",
                    "parent": "", "sig": "", "ts": 0, "refs": {"base": "a" * 40}, "body": {}}
        h_nh = subprocess.run(["git", "-C", tmp, "hash-object", "-w", "--stdin"],
                              input=json.dumps(entry_nh).encode(), capture_output=True,
                              check=True, env=env).stdout.decode().strip()
        rc_nh, red_nh, _ = run_with([{"principal": "p", "thread": "card-r", "entry_oid": h_nh,
                                      "field": "refs.head", "value": "b" * 40, "reason": "r"}])
        chk(rc_nh == 1 and any("条目里没有字段 refs.head" in r for r in red_nh),
            "牙⑥c：条目没有 refs.head ⇒ rc=1 且点名「条目里没有字段 refs.head」")

        # C1：**不带 `--baseline`** 时，`check --audit-baseline` 的 rc 必须等于审计 rc
        #（旧实现会把 bpath 丢掉 ⇒ 真仓库 check 按「已豁免 0」全红、覆盖审计返回码）
        bad_entry = {"version": 1, "kind": "status", "id": "card-a", "actor": "p",
                     "parent": "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef", "sig": "", "ts": 99,
                     "body": {}}
        h_bad = subprocess.run(["git", "-C", tmp, "hash-object", "-w", "--stdin"],
                               input=json.dumps(bad_entry).encode(), capture_output=True,
                               check=True, env=env).stdout.decode().strip()
        subprocess.run(["git", "-C", tmp, "update-ref", "refs/collab/inbox/p/card-a-1", h_bad],
                       check=True, env=env)
        os.makedirs(os.path.join(tmp, "tools", "collab"))
        with io.open(os.path.join(tmp, "tools", "collab", "oid_gate_baseline.json"),
                     "w", encoding="utf-8", newline="") as fh:
            fh.write(json.dumps({"format": "oid-gate-baseline/1",
                                 "entries": [dict(good, entry_oid=h_bad)]}))
        # 卡 `openmir2-oid-gate-audit-polish` A2：嵌套调 `main()` 会把 N1 的 `AUDIT-OK` 行混进
        # **gate 自己的**输出（顶层看起来像「审计跑了两次/自检污染」）。这里把那次调用的 stdout
        # 收进 StringIO：既不让它漏出去，又能在自检里**断言**它确实打了 AUDIT-OK（收掉 ≠ 关掉）。
        c1_buf = io.StringIO()
        with contextlib.redirect_stdout(c1_buf):
            rc_c1 = main(["check", "--audit-baseline", "--repo", tmp])
        c1_out = c1_buf.getvalue()
        chk(rc_c1 == 0 and c1_out.count("AUDIT-OK") == 1,
            "C1 牙：不带 --baseline 时 check --audit-baseline 仍 = 审计 rc（0），"
            "且那次调用的 AUDIT-OK 被 redirect 捕获（恰 1 行，不漏进 gate 输出）")

        # ⑤ baseline 缺失 ⇒ rc=2
        rc3, red3, undec3 = audit_baseline(tmp, os.path.join(tmp, "no-such.json"))
        chk(rc3 == 2, "牙⑤：baseline 文件缺失 ⇒ rc=2")
    finally:
        shutil.rmtree(tmp, onerror=_rmtree_force)   # 同上：只读 loose object 需去只读位
    return ok

def main(argv=None):
    ap = argparse.ArgumentParser(description="collab 条目 oid 可解析性门（只读，只报不改）")
    ap.add_argument("cmd", nargs="?", choices=("check", "gate", "verify", "verify-entry"))
    ap.add_argument("oids", nargs="*")
    ap.add_argument("--repo", default=".")
    ap.add_argument("--limit", type=int, default=DEFAULT_LIMIT)
    ap.add_argument("--json")
    _bl = ap.add_mutually_exclusive_group()
    _bl.add_argument("--baseline", help="逐条豁免清单（历史坏条目）；缺失/空 ⇒ rc=2")
    _bl.add_argument("--no-baseline", action="store_true",
                     help="显式关闭豁免（恢复严格判定；此时历史坏条目重新判红）")
    ap.add_argument("--audit-baseline", action="store_true",
                    help="逐条核 baseline 的 entry_oid：必须是 blob 且 principal/thread/field/value 绑定一致"
                         "（0 全核过 / 1 不一致并点名 / 2 判不了）")
    ap.add_argument("--since", type=int, default=None, help="只查 ts >= N 的新条目（给了就**不按 --limit 截断**）")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv)
    if args.selftest:
        return selfcheck()
    repo = os.path.abspath(args.repo)
    if args.cmd == "verify-entry":
        rc, detail = verify_parent(repo, args.oids)
    elif args.cmd == "verify":
        rc, detail, resolved = verify_oids(repo, args.oids)
        if rc == 0:
            for r in resolved:
                print(r)
    elif args.cmd in ("check", "gate"):
        if args.audit_baseline:
            if args.no_baseline:
                print("用法错：--no-baseline 与 --audit-baseline 互斥（审计必须有一个 baseline 可核）",
                      file=sys.stderr)
                return 2
            bpath = args.baseline or default_baseline_path(repo)
            # **C1（reviewer-21 `5b2b7171`）**：审计通过后 main 会继续跑真仓库 check；
            # 必须把 bpath 一起传下去，否则 args.baseline=None ⇒ 历史豁免按「已豁免 0」全红、
            # 把 `--audit-baseline` 的返回码覆盖掉。
            args.baseline = bpath
            arc, red, undec = audit_baseline(repo, bpath)
            for r in red:
                print("AUDIT-RED   " + r)
            for u in undec:
                print("AUDIT-NEED  " + u)
            if arc != 0:
                print(("PASS " if arc == 0 else ("NEED " if arc == 2 else "FAIL "))
                      + "baseline audit（%d 条不一致 / %d 条判不了）" % (len(red), len(undec)))
                return arc
            # N1：通过也必须说话（静默成功与「没跑」在日志里分不开）
            print("AUDIT-OK %d 条（entry_oid 均为 blob，principal/thread/field/value 与条目一致）"
                  % _baseline_count(bpath))
        # 卡 `openmir2-oid-gate-default-baseline`：**不传 `--baseline` 时缺省加载仓库内清单**
        # （与 `--audit-baseline` 同口径）；`--no-baseline` 显式关闭豁免 ⇒ 恢复严格判定。
        # 默认文件缺失/不可解析**不在这里吞掉**：交给 `load_baseline` 抛 GitUnavailable ⇒ rc=2（fail-closed）。
        if args.no_baseline:
            args.baseline = None
        elif args.baseline is None:
            args.baseline = default_baseline_path(repo)
        if args.cmd == "gate":
            st = selfcheck()
            if st != 0:
                return st
        rc, detail, stats = real_check(repo, max(1, args.limit), args.baseline, args.since)
        if args.json:
            with io.open(args.json, "w", encoding="utf-8", newline="") as fh:
                fh.write(json.dumps({"rc": rc, "detail": detail, "stats": stats},
                                    ensure_ascii=False, indent=1) + chr(10))
    else:
        ap.print_help()
        return 2
    print(("PASS " if rc == 0 else ("NEED " if rc == 2 else "FAIL ")) + detail)
    return rc


def _rmtree_force(func, path, _exc_info):
    """T1：Windows 上 git 的 loose object 是只读文件，直接 rmtree 会 PermissionError；
    先去只读位再删（只对本进程自建的临时树调用）。"""
    import stat
    try:
        os.chmod(path, stat.S_IWRITE)
    except OSError:
        pass
    func(path)


def selfcheck():
    """合成夹具自证：临时 git 仓库，**不碰真仓库**。"""
    global _IN_SELFTEST
    if _IN_SELFTEST:
        return 0        # 由 `gate` 间接调用时不再跑夹具（防递归）；真仓库 check 不受影响
    _IN_SELFTEST = True
    import shutil
    import tempfile
    tmp = tempfile.mkdtemp(prefix="oid-gate-")
    try:
        return _selfcheck_in(tmp)
    finally:
        # T1（卡 openmir2-collab-tool-tails）：只清理**本进程用 mkdtemp 建的这一棵**
        # （路径已知）；绝不按通配扫临时目录——非本进程创建的 `oid-gate-*` 一律不碰。
        # git loose object 是只读文件，Windows 下需先去只读位（_rmtree_force）。
        shutil.rmtree(tmp, onerror=_rmtree_force)


def _selfcheck_in(tmp):
    ok = bad = 0

    def chk(cond, name):
        nonlocal ok, bad
        if cond:
            ok += 1
            print("PASS " + name)
        else:
            bad += 1
            print("FAIL " + name)

    env = dict(_clean_env(), GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@t",
               GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@t")
    subprocess.run(["git", "init", "-q", tmp], check=True, env=env)
    subprocess.run(["git", "-C", tmp, "commit", "-q", "--allow-empty", "-m", "x"],
                   check=True, env=env)
    real = _git(tmp, ["rev-parse", "HEAD"]).stdout.strip()
    missing = "0" * 40
    # C26 夹具：tmp 仓库里登记两个 principal，并写一个**可达** blob 供 baseline 的 entry_oid 用。
    for _p in ("t", "dev"):
        subprocess.run(["git", "-C", tmp, "update-ref",
                        "refs/collab/meta/principals/" + _p, real], check=True, env=env)
    _blob = subprocess.run(["git", "-C", tmp, "hash-object", "-w", "--stdin"],
                           input=b'{"fixture":1}', capture_output=True, check=True,
                           env=env).stdout.decode().strip()
    _blob2 = subprocess.run(["git", "-C", tmp, "hash-object", "-w", "--stdin"],
                            input=b'{"fixture":2}', capture_output=True, check=True,
                            env=env).stdout.decode().strip()

    def mk(refs, body, parent=None):
        e = {"id": "t", "ts": 1, "refs": refs, "body": body}
        if parent is not None:
            e["parent"] = parent
        return e

    cases = [
        ("A4-① 不存在的 head ⇒ 红并点名",
         [("p", "th", "e" * 40, mk({"head": missing}, {}))], 1, "解析不到"),
        ("A4-② 短 oid（能解析）⇒ 放行 + info",
         [("p", "th", "e" * 40, mk({"head": real[:7]}, {}))], 0, "短 oid"),
        ("A4-③ 空串 ⇒ 红（空不等于短）",
         [("p", "th", "e" * 40, mk({"head": ""}, {}))], 1, "空值"),
        ("parent 空 ⇒ 放行 + info（walgit 的「根条目无 parent」约定，不是空 oid）",
         [("p", "th", "e" * 40, mk({}, {}, parent=""))], 0, "根条目无 parent"),
        ("parent 指向不存在的条目 id ⇒ 红",
         [("p", "th", "e" * 40, mk({"head": real}, {}, parent="deadbeef" * 4))], 1, "解析不到"),
        ("全 oid ⇒ rc=0",
         [("p", "th", "e" * 40, mk({"head": real, "base": real}, {}))], 0, "可解析"),
        ("扫描 0 条 ⇒ rc=2（扫了 0 个不许算绿）", [], 2, "0 条条目"),
        ("B 臂① 位置字段坏值同时出现在文本字段 ⇒ 红且带「疑似跨仓引用」提示（判定不变）",
         [("p", "th", "e" * 40,
           mk({"head": missing}, {"cross_repo_refs": ["walgit:" + missing]}))],
         1, "疑似跨仓引用"),
    ]
    for name, entries, want, needle in cases:
        rc, detail, _ = check_entries(entries, tmp, entry_ids={"dead" + "beef" * 7})
        chk(rc == want and needle in detail, "%s（rc=%d，%r）" % (name, rc, detail[:110]))
    # B 臂②（负向）：同样的坏值、但文本字段里是**另一个不同的 40-hex** ⇒ 红且**无**跨仓提示。
    # （不能放空列表：那样 _text_ref_fields 不产生叶子、循环根本不执行——「有文本字段就提示」
    #  的变异会存活。卡复核 P1 修正。）
    _other40 = "1" * 40
    rc_nh, d_nh, _ = check_entries(
        [("p", "th", "e" * 40,
          mk({"head": missing}, {"cross_repo_refs": ["walgit:" + _other40]}))],
        tmp, entry_ids={"dead" + "beef" * 7})
    chk(rc_nh == 1 and "解析不到" in d_nh and "疑似跨仓引用" not in d_nh,
        "B 臂② 文本字段里是别的值 ⇒ 红但不加跨仓提示（rc=%d，%r）" % (rc_nh, d_nh[:110]))
    # B 臂③：parent（kind=entry）解析不到、同值也在文本字段 ⇒ 仍**不加**提示（提示只对 commit 位置字段）
    _pbad = "7" * 40
    rc_ph, d_ph, _ = check_entries(
        [("p", "th", "e" * 40,
          mk({}, {"cross_repo_refs": ["walgit:" + _pbad]}, parent=_pbad))],
        tmp, entry_ids={"dead" + "beef" * 7})
    chk(rc_ph == 1 and "解析不到" in d_ph and "疑似跨仓引用" not in d_ph,
        "B 臂③ parent 坏值不加跨仓提示（提示仅限 commit 位置字段；rc=%d，%r）"
        % (rc_ph, d_ph[:110]))
    rc, detail, _ = check_entries([("p", "th", "e" * 40, mk({"head": real}, {}))], tmp,
                                 git_cmd=("no-such-git-exe",))
    chk(rc == 2 and "判不了" in detail, "A4-④ git 不可用 ⇒ rc=2 不是红（%r）" % (detail[:80],))
    rc_s, d_s, _ = verify_oids(tmp, [real[:9]])
    rc_x, d_x, _ = verify_oids(tmp, ["zz" * 20])
    rc_m, d_m, _ = verify_oids(tmp, [missing])
    rc_f, d_f, got = verify_oids(tmp, [real])
    chk(rc_s == 1 and "非全 oid" in d_s, "写侧 短号 ⇒ 拒绝（%r）" % (d_s[:60],))
    chk(rc_x == 1 and "非全 oid" in d_x, "写侧 非 hex ⇒ 拒绝（%r）" % (d_x[:60],))
    chk(rc_m == 1 and "解析不到" in d_m, "写侧 解析不到 ⇒ 拒绝（%r）" % (d_m[:60],))
    chk(rc_f == 0 and got == [real], "写侧 全号 ⇒ 通过并回吐全 oid")
    # ---- baseline（A1/A3）：逐条豁免 + 未豁免的新坏条目仍红 + 缺失/空 ⇒ rc=2 ----
    import json as _json_b
    _bad_entry = ("dev", "th-bad", "a" * 40, mk({"head": missing}, {}))
    _bl_path = os.path.join(tmp, "baseline.json")
    with io.open(_bl_path, "w", encoding="utf-8", newline="") as fh:
        fh.write(_json_b.dumps({"entries": [{
            "principal": "dev", "thread": "th-bad", "entry_oid": "a" * 40,
            "field": "refs.head", "value": missing,
            "reason": "2026-10-27 夹具：条目 head 为臆造 oid、对象不存在，只登记不回写；"
                      "该 entry_oid 不可达仅作测试。",
            "added_at": "2026-10-27", "added_by": "t"}]}))
    rc_b, detail_b, stats_b = real_check(tmp, baseline_path=_bl_path)
    chk(rc_b == 2 and "判不了" in detail_b,
        "baseline 生效前：真仓库没有条目可读 ⇒ rc=2（不是绿；%r）" % (detail_b[:80],))
    # 直接喂条目：① baseline 命中 ⇒ 豁免可见；② 加一条不在 baseline 的 ⇒ 仍红
    bl = load_baseline(_bl_path, repo=tmp)
    rc1, d1, st1 = check_entries([_bad_entry], tmp, baseline=bl)
    chk(rc1 == 0 and "豁免 1 处" in d1 and "baseline 共 1 条" in d1,
        "A3① baseline 里那条不存在 oid ⇒ 被豁免且审计输出可见（%r）" % (d1[:130],))
    _new_bad = ("dev", "th-new", "b" * 40, mk({"head": "1" * 40}, {}))
    rc2, d2, _ = check_entries([_bad_entry, _new_bad], tmp, baseline=bl)
    chk(rc2 == 1 and ("th-new" in d2) and "1" * 40 in d2,
        "A3② 不在 baseline 的新坏条目 ⇒ 仍红并点名（%r）" % (d2[:130],))
    # 卡 C24（openmir2-collab-oid-orphan-parent-zone-loop-m0-p1）：豁免键
    # (principal, thread, entry_oid, field, value) ⇒ 同 principal、同字段 `parent`、同坏值，
    # 但**不同 entry blob** ⇒ 仍判红（证明不是按 actor 或按值整批放行）。
    _pbad = "9" * 40
    _parent_hit = ("l25-step5-5b", "th-p", "c" * 40, mk({}, {}, parent=_pbad))
    _parent_other = ("l25-step5-5b", "th-p", "d" * 40, mk({}, {}, parent=_pbad))
    _parent_bl = {("l25-step5-5b", "th-p", "c" * 40, "parent", _pbad)}
    rc_p1, d_p1, _ = check_entries([_parent_hit], tmp, baseline=_parent_bl)
    chk(rc_p1 == 0 and "豁免 1 处" in d_p1,
        "C24① 条目精确命中的坏 parent ⇒ 被豁免且审计输出可见（%r）" % (d_p1[:120],))
    rc_p2, d_p2, st_p2 = check_entries([_parent_hit, _parent_other], tmp, baseline=_parent_bl)
    chk(rc_p2 == 1 and ("条 ddddddddd" in d_p2) and st_p2.get("baseline_unused") == 0,
        "C24② 同 principal/同字段/同坏 parent、不同 entry_oid ⇒ 仍红（非整批放行；rc=%d，"
        "baseline 命中=%d 未命中=%d，%r）"
        % (rc_p2, st_p2.get("baseline_total", 0) - st_p2.get("baseline_unused", 0),
           st_p2.get("baseline_unused", 0), d_p2[:120]))

    # 卡 C26（openmir2-oidgate-baseline-format）：新条目强制八字段（added_at/added_by/reason 形态），
    # 既有条目按 entry_oid grandfather；entry_oid 不可达只 WARN（且 reason 必须写明「不可达」）。
    def _write_c26(name, entries, grandfather=None):
        path = os.path.join(tmp, name)
        data = {"format": "oid-gate-baseline/1", "entries": entries}
        if grandfather is not None:
            data["grandfathered_entry_oids"] = grandfather
        with io.open(path, "w", encoding="utf-8", newline="") as fh:
            fh.write(json.dumps(data, ensure_ascii=False))
        return path

    _reason_ok = ("2026-10-27 夹具：parent 为臆造 oid、对象不存在，只登记不回写历史条目"
                  "（不可达条目示例）。")
    _good_new = {"principal": "dev", "thread": "th-good", "entry_oid": _blob,
                 "field": "parent", "value": "9" * 40, "reason": _reason_ok,
                 "added_at": "2026-10-27", "added_by": "dev"}

    def _c26_err(entries, grandfather=None):
        try:
            load_baseline(_write_c26("c26.json", entries, grandfather), repo=tmp)
            return None
        except ValueError as ex:
            return str(ex)

    msg = _c26_err([{k: v for k, v in _good_new.items() if k != "added_by"}])
    chk(msg is not None and "added_by" in msg,
        "C26① 新条目缺 added_by ⇒ 红（%r）" % (msg and msg[:90],))
    msg = _c26_err([dict(_good_new, added_at="2999-01-01")])
    chk(msg is not None and "added_at" in msg and "今天" in msg,
        "C26②a added_at 为未来日期 ⇒ 红（%r）" % (msg and msg[:90],))
    msg = _c26_err([dict(_good_new, added_at="2026/10/27")])
    chk(msg is not None and "YYYY-MM-DD" in msg,
        "C26②b added_at 格式错 ⇒ 红（%r）" % (msg and msg[:90],))
    msg = _c26_err([dict(_good_new, reason="短")])
    chk(msg is not None and "reason" in msg and "40" in msg,
        "C26③a reason 过短 ⇒ 红（%r）" % (msg and msg[:90],))
    msg = _c26_err([dict(_good_new,
                         reason="历史坏条目只登记不回写，parent 为臆造 oid、对象不存在，"
                                "无需更正任何已发布条目内容。")])
    chk(msg is not None and "日期" in msg,
        "C26③b reason 缺日期 ⇒ 红（%r）" % (msg and msg[:90],))
    _old_style = {"principal": "dev", "thread": "th-old", "entry_oid": "a" * 40,
                  "field": "parent", "value": "9" * 40, "reason": "历史坏条目（夹具）"}
    ok_gf = load_baseline(_write_c26("c26gf.json", [_old_style], ["a" * 40]), repo=tmp)
    chk(len(ok_gf) == 1, "C26④ 既有条目（entry_oid 在 grandfather 列表）⇒ 放行（%r）"
        % (ok_gf,))
    _unreach = dict(_good_new, entry_oid="b" * 40)
    _buf = io.StringIO()
    with contextlib.redirect_stdout(_buf):
        ok_un = load_baseline(_write_c26("c26un.json", [_unreach]), repo=tmp)
    chk(len(ok_un) == 1
        and ("BASELINE_ENTRY_UNREACHABLE " + "b" * 40) in _buf.getvalue(),
        "C26⑤a entry_oid 不可达 + reason 写明 ⇒ WARN 且不红（%r）"
        % (_buf.getvalue().strip()[:90],))
    msg = _c26_err([dict(_unreach,
                         reason="2026-10-27 夹具：parent 为臆造 oid、对象不存在，只登记不回写。")])
    chk(msg is not None and "不可达" in msg,
        "C26⑤b entry_oid 不可达但 reason 未写明「不可达」⇒ 红（%r）" % (msg and msg[:90],))
    _bad_new = {k: v for k, v in _good_new.items() if k != "added_by"}
    _bad_new["entry_oid"] = _blob2
    msg = _c26_err([_good_new, _bad_new])
    chk(msg is not None and _blob2[:9] in msg and _blob[:9] not in msg,
        "C26⑥ 坏条目夹在好条目里 ⇒ 只点坏的那条（%r）" % (msg and msg[:120],))

    try:
        load_baseline(os.path.join(tmp, "no-such-baseline.json"))
        _bl_missing = 0
    except GitUnavailable:
        _bl_missing = 2
    chk(_bl_missing == 2, "A3③ baseline 缺失 ⇒ rc=2 判不了（不许静默全绿）")
    with io.open(_bl_path, "w", encoding="utf-8", newline="") as fh:
        fh.write(_json_b.dumps({"entries": []}))
    try:
        load_baseline(_bl_path, repo=tmp)
        _bl_empty = 0
    except GitUnavailable:
        _bl_empty = 2
    chk(_bl_empty == 2, "A3③b baseline 为空 ⇒ rc=2（不知道豁免什么等于没校验）")
    with io.open(_bl_path, "w", encoding="utf-8", newline="") as fh:
        fh.write(_json_b.dumps({"entries": [{"principal": "*", "thread": "*", "field": "parent",
                                            "value": "*", "reason": "x"}]}))
    try:
        load_baseline(_bl_path, repo=tmp)
        _bl_wild = 0
    except ValueError:
        _bl_wild = 1
    chk(_bl_wild == 1, "红线① 通配豁免（`principal:\"*\"` / `value:\"*\"`）⇒ 拒绝（不许一刀切）")

    # ---- 豁免键必须含 thread + entry_oid（reviewer-21 的「复用旧坏 parent」攻击面）----
    # ① 同 principal / 同 thread / 同字段 / 同值，**但条目不同**（entry_oid 不同）⇒ 必须仍红。
    _same_value_other_entry = ("dev", "th-bad", "c" * 40, mk({"head": missing}, {}))
    rc_e1, d_e1, st_e1 = check_entries([_bad_entry, _same_value_other_entry], tmp, baseline=bl)
    chk(rc_e1 == 1 and st_e1.get("exempted") == 1,
        "牙① 同 principal/field/value 但**不同 entry_oid** ⇒ 仍红（豁免只落在这条条目上；rc=%d，豁免 %d）"
        % (rc_e1, st_e1.get("exempted", -1)))
    # ② 同 principal / 同 entry_oid / 同字段 / 同值，**但 thread 不同** ⇒ 必须仍红。
    _same_value_other_thread = ("dev", "th-other", "a" * 40, mk({"head": missing}, {}))
    rc_e2, d_e2, st_e2 = check_entries([_bad_entry, _same_value_other_thread], tmp, baseline=bl)
    chk(rc_e2 == 1 and st_e2.get("exempted") == 1,
        "牙② 同 principal/entry_oid/field/value 但**不同 thread** ⇒ 仍红（rc=%d，豁免 %d）"
        % (rc_e2, st_e2.get("exempted", -1)))
    # ③ 对照：键完全相同的同一条 ⇒ 仍然豁免（不是「一律不豁免」）
    rc_e3, _d3, st_e3 = check_entries([_bad_entry], tmp, baseline=bl)
    chk(rc_e3 == 0 and st_e3.get("exempted") == 1,
        "牙③ 对照：键完全相同 ⇒ 豁免仍生效（rc=%d）" % rc_e3)

    # ---- 省略号缩写（卡 openmir2-oid-gate-ellipsis-abbrev）----
    # A1/A2：自由文本里「hex 紧跟 …/...」是展示缩写，跳过计 info、不判红。
    _ell = ("dev", "th-ell", "e" * 40,
            mk({}, {"head": "%s（重建 stamp=head，binary sha 31c0dec8…）" % real}))
    rc_ell, d_ell, st_ell = check_entries([_ell], tmp)
    chk(rc_ell == 0 and st_ell.get("ellipsis") == 1 and "省略号缩写跳过 1" in d_ell,
        "A2 自由文本里紧跟 … 的缩写 ⇒ 跳过计 info、不判红（rc=%d，%r）"
        % (rc_ell, d_ell[:110]))
    # A3①：没有省略号的坏 40 位仍红。
    _ell_plain = ("dev", "th-ell2", "f" * 40,
                  mk({}, {"head": "见 deadbeefdeadbeefdeadbeefdeadbeefdeadbeef"}))
    rc_ep, d_ep, _ = check_entries([_ell_plain], tmp)
    chk(rc_ep == 1 and "deadbeefdeadbeef" in d_ep,
        "A3① 无省略号的 40 位坏 oid ⇒ 仍红并点名（rc=%d）" % rc_ep)
    # A3②：refs.head 的严格性不放宽（即使带省略号也红）。
    _ell_refs = ("dev", "th-ell3", "1" * 40, mk({"head": "deadbeef…"}, {}))
    rc_er, d_er, _ = check_entries([_ell_refs], tmp)
    chk(rc_er == 1, "A3② refs.head 带省略号也不豁免（refs 严格性不变；rc=%d）" % rc_er)
    # A3④（reviewer 指出的位置错位）：同一片段出现多次时，必须按**当前候选的位置**判尾部。
    # 第一处带省略号、第二处不带 ⇒ 第二处仍红。
    _ell_order = ("dev", "th-ell5", "3" * 40,
                  mk({}, {"head": "31c0dec8… 31c0dec8"}))
    rc_eo, d_eo, st_eo = check_entries([_ell_order], tmp)
    chk(rc_eo == 1 and st_eo.get("ellipsis") == 1,
        "A3④ 同一文本：第一处带省略号、第二处不带 ⇒ 第二处仍红（rc=%d，ellipsis=%d）"
        % (rc_eo, st_eo.get("ellipsis", -1)))
    # 反向：第一处不带、第二处带省略号 ⇒ 第一处仍红（放宽不得外溢到前面的候选）。
    _ell_order2 = ("dev", "th-ell6", "4" * 40,
                   mk({}, {"head": "31c0dec8 31c0dec8…"}))
    rc_eo2, d_eo2, st_eo2 = check_entries([_ell_order2], tmp)
    chk(rc_eo2 == 1 and st_eo2.get("ellipsis") == 1,
        "A3⑤ 反向：第一处不带省略号、第二处带 ⇒ 第一处仍红（rc=%d，ellipsis=%d）"
        % (rc_eo2, st_eo2.get("ellipsis", -1)))

    # ---- body.head/base 自由文本：只把**第一个**候选当 oid 声明（卡续修）----
    # ① `95b2e9e（binary sha e49a8ede）`：首个候选是真实短 oid ⇒ 绿，说明性片段跳过 1。
    _first_ok = ("dev", "th-fr1", "5" * 40,
                 mk({}, {"head": "%s（binary sha e49a8ede）" % real[:7]}))
    rc_f1, d_f1, st_f1 = check_entries([_first_ok], tmp)
    chk(rc_f1 == 0 and st_f1.get("explanatory") == 1,
        "续修① 自由文本首个候选是好短 oid、其后是 binary sha ⇒ rc=0 且说明性片段跳过 1"
        "（rc=%d，explanatory=%d）" % (rc_f1, st_f1.get("explanatory", -1)))
    # ② 首个候选是坏 40 位 ⇒ 仍红（说明性片段规则不得掩盖声明本身）。
    _first_bad = ("dev", "th-fr2", "6" * 40,
                  mk({}, {"head": "master deadbeefdeadbeefdeadbeefdeadbeefdeadbeef"}))
    rc_f2, d_f2, _ = check_entries([_first_bad], tmp)
    chk(rc_f2 == 1, "续修② 首个候选是坏 40 位 ⇒ 仍红（rc=%d）" % rc_f2)
    # ③ 纯 oid 的 body.head 坏 ⇒ 仍红（不适用说明性片段规则）。
    _pure_bad = ("dev", "th-fr3", "7" * 40, mk({}, {"head": "0" * 40}))
    rc_f3, d_f3, _ = check_entries([_pure_bad], tmp)
    chk(rc_f3 == 1, "续修③ 纯 oid 的 body.head 坏 ⇒ 仍红（rc=%d）" % rc_f3)

    # A3③：refs.head 空值仍红（空不等于短）。
    _empty_refs = ("dev", "th-ell4", "2" * 40, mk({"head": ""}, {}))
    rc_ef, _, _ = check_entries([_empty_refs], tmp)
    chk(rc_ef == 1, "A3③ refs.head 空值 ⇒ 仍红（rc=%d）" % rc_ef)

    # 2026-12-08（合并阻塞修，f9 closed 条目）：kind=status 的 body.head 空串 ⇒ 跳过、不判红；
    # 其它 kind 仍红；status 的 refs.head 空仍红（例外只限 body.head）。
    _st_status_empty = ("dev", "th-status-empty", "9" * 40,
                        dict(mk({}, {"head": ""}), kind="status"))
    rc_se, d_se, st_se = check_entries([_st_status_empty], tmp)
    chk(rc_se == 0 and st_se.get("status_empty_head") == 1
        and "status 空 head 跳过 1" in d_se,
        "status 空 head ⇒ 跳过不判红（rc=%d，%r）" % (rc_se, d_se[:110]))
    _st_patch_empty = ("dev", "th-patch-empty", "8" * 40,
                       dict(mk({}, {"head": ""}), kind="patch"))
    rc_pe, d_pe, _ = check_entries([_st_patch_empty], tmp)
    chk(rc_pe == 1 and "空值" in d_pe,
        "patch 空 head ⇒ 仍红（rc=%d，%r）" % (rc_pe, d_pe[:110]))
    _st_refs_empty = ("dev", "th-status-refs", "7" * 40,
                      dict(mk({"head": ""}, {}), kind="status"))
    rc_sr, d_sr, _ = check_entries([_st_refs_empty], tmp)
    chk(rc_sr == 1 and "空值" in d_sr,
        "status 的 refs.head 空 ⇒ 仍红（例外只限 body.head；rc=%d）" % rc_sr)

    # ---- since（A4）：过滤新条目，且**不给 limit 悄悄截断** ----
    _old = ("dev", "th-old", "c" * 40, dict(mk({"head": missing}, {}), ts=10))
    _new = ("dev", "th-new2", "d" * 40, dict(mk({"head": "2" * 40}, {}), ts=100))
    rc_s, d_s, st_s = check_entries([_old, _new], tmp)
    chk(rc_s == 1, "since 前置：未过滤时两条都红（%r）" % (d_s[:60],))

    _w_all = _window([_old, _new], 1, None)
    _w_since = _window([_old, _new], 1, 50)
    chk(len(_w_all) == 1 and _w_all[0][1] == "th-new2",
        "since 前置②：不给 since 时 `--limit 1` 只留最新一条")
    chk(len(_w_since) == 1 and _w_since[0][1] == "th-new2",
        "A4：`--since 50` 过滤掉旧条目；**`--limit 1` 不会把它再截掉**（窗口缩小仍抓得到新坏条目）")
    _w_since2 = _window([_old, _new], 1, 200)
    chk(_w_since2 == [], "A4b：`--since` 之后没有条目 ⇒ 空（上层据此 rc=2，不许算绿）")
    for _name, _good in _audit_teeth():
        chk(_good, "audit " + _name)

    # 端到端牙（规则 36 的硬证据）：在**真 git 仓库**里写一条带坏 head 的 collab ref，
    # `real_check` 必须**读得到并判红**；再把那条逐条写进 baseline ⇒ 变绿且豁免可见。
    _entry_json = _json_b.dumps({"id": "th-fixture", "ts": 999, "refs": {"head": missing},
                                 "body": {}}).encode()
    blob = subprocess.run(["git", "-C", tmp, "hash-object", "-w", "--stdin"],
                          input=_entry_json, capture_output=True, env=env)
    assert blob.returncode == 0, blob.stderr
    blob_oid = blob.stdout.decode().strip()
    subprocess.run(["git", "-C", tmp, "update-ref", "refs/collab/inbox/dev/fixture-bad-entry",
                    blob_oid], check=True, env=env)
    rc_real, d_real, _ = real_check(tmp)
    chk(rc_real == 1 and "th-fixture" in d_real,
        "端到端牙：真仓库里带坏 head 的 collab 条目 ⇒ `real_check` 红并点名（%r）" % (d_real[:120],))
    rc_real2, d_real2, _ = real_check(tmp, baseline_path=_bl_path)
    chk(rc_real2 == 1, "端到端牙②：baseline 里只有别的条目 ⇒ 这条新坏条目**仍红**（豁免不外溢）")
    with io.open(_bl_path, "w", encoding="utf-8", newline="") as fh:
        fh.write(_json_b.dumps({"entries": [{
            "principal": "dev", "thread": "th-fixture", "entry_oid": blob_oid, "field": "refs.head",
            "value": missing,
            "reason": "2026-10-27 端到端夹具：条目 head 为臆造 oid、对象不存在，"
                      "只登记不回写历史条目。",
            "added_at": "2026-10-27",
            "added_by": "t"}]}))
    rc_real3, d_real3, _ = real_check(tmp, baseline_path=_bl_path)
    chk(rc_real3 == 0 and "豁免 1 处" in d_real3,
        "端到端牙③：把**这条**逐条登记进 baseline ⇒ 变绿且豁免可见（%r）" % (d_real3[:120],))
    subprocess.run(["git", "-C", tmp, "update-ref", "-d", "refs/collab/inbox/dev/fixture-bad-entry"],
                   check=True, env=env)

    # 接线牙（规则 36）：`gate` 子命令**必须真的调用真仓库 check**，不是只跑自测。
    with io.open(_bl_path, "w", encoding="utf-8", newline="") as fh:   # 恢复成合法 baseline
        fh.write(_json_b.dumps({"entries": [{
            "principal": "dev", "thread": "th-bad", "entry_oid": "a" * 40,
            "field": "refs.head", "value": missing,
            "reason": "2026-10-27 夹具：条目 head 为臆造 oid、对象不存在，只登记不回写；"
                      "该 entry_oid 不可达仅作测试。",
            "added_at": "2026-10-27", "added_by": "t"}]}))
    import contextlib as _cl_gate
    _orig_check = check_entries
    try:
        globals()["check_entries"] = lambda *a, **k: (1, "INJECTED-REAL-CHECK-RED", {})
        _buf_gate = io.StringIO()
        with _cl_gate.redirect_stdout(_buf_gate):
            rc_gate = main(["gate", "--repo", tmp, "--baseline", _bl_path])
    finally:
        globals()["check_entries"] = _orig_check
    chk(rc_gate == 1, "接线牙：把真仓库 check 换成必红 ⇒ `gate` 必须红（只跑自测不算接入；rc=%d）" % rc_gate)

    # ---- 卡 `openmir2-oid-gate-default-baseline`：默认加载 / `--no-baseline` / fail-closed ----
    # 三颗牙都走 **CLI（main）**，因为缺省取参就发生在那一层。
    _default_bl = os.path.join(tmp, "tools", "collab", "oid_gate_baseline.json")
    os.makedirs(os.path.dirname(_default_bl), exist_ok=True)
    subprocess.run(["git", "-C", tmp, "update-ref", "refs/collab/inbox/dev/fixture-bad-entry",
                    blob_oid], check=True, env=env)       # 重新挂上上面删掉的坏条目
    with io.open(_default_bl, "w", encoding="utf-8", newline="") as fh:
        fh.write(_json_b.dumps({"format": "oid-gate-baseline/1", "entries": [{
            "principal": "dev", "thread": "th-fixture", "entry_oid": blob_oid,
            "field": "refs.head", "value": missing,
            "reason": "2026-11-01 默认加载牙夹具：条目 head 为臆造 oid、对象不存在，只登记不回写。",
            "added_at": "2026-11-01", "added_by": "t"}]}))
    _buf_d = io.StringIO()
    with _cl_gate.redirect_stdout(_buf_d):
        rc_def = main(["check", "--repo", tmp])
    _out_def = _buf_d.getvalue()
    chk(rc_def == 0 and "豁免 1 处" in _out_def and "baseline 共 1 条" in _out_def,
        "默认加载牙①：不带 --baseline ⇒ 读仓库内 tools/collab/oid_gate_baseline.json"
        "并豁免（rc=%d，%r）" % (rc_def, _out_def[:110]))
    _buf_nb = io.StringIO()
    with _cl_gate.redirect_stdout(_buf_nb):
        rc_nb = main(["check", "--repo", tmp, "--no-baseline"])
    _out_nb = _buf_nb.getvalue()
    chk(rc_nb == 1 and "th-fixture" in _out_nb and "已豁免 0" in _out_nb,
        "默认加载牙②：--no-baseline ⇒ 恢复严格 rc=1 并点名（rc=%d，%r）"
        % (rc_nb, _out_nb[:110]))
    os.replace(_default_bl, _default_bl + ".bak")          # 让**默认**文件缺失
    try:
        _buf_m = io.StringIO()
        with _cl_gate.redirect_stdout(_buf_m):
            rc_missing = main(["check", "--repo", tmp])
        chk(rc_missing == 2 and "baseline 文件缺失" in _buf_m.getvalue(),
            "默认加载牙③：默认 baseline 缺失 ⇒ rc=2 fail-closed（rc=%d）" % (rc_missing,))
    finally:
        os.replace(_default_bl + ".bak", _default_bl)
    _buf_a = io.StringIO()
    with _cl_gate.redirect_stdout(_buf_a):
        rc_absent = main(["check", "--repo", tmp, "--baseline", os.path.join(tmp, "nope.json")])
    chk(rc_absent == 2, "默认加载牙④：显式 --baseline 指向不存在路径 ⇒ rc=2（rc=%d）" % (rc_absent,))
    subprocess.run(["git", "-C", tmp, "update-ref", "-d", "refs/collab/inbox/dev/fixture-bad-entry"],
                   check=True, env=env)

    print("%s: oid_gate selftest %d/%d" % ("GREEN" if not bad else "RED", ok, ok + bad))
    return 0 if not bad else 1


if __name__ == "__main__":
    sys.exit(main())
