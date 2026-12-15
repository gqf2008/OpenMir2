#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""RF-4 变异模板/runner（fail-closed；树/证据路径全部来自参数或本次 run root）。

为什么（C2 W 段作废）：旧变异脚本把旧 worktree / evidence 绝对路径写死在脚本里；窗口时树/目录
已变，跑出来的红/绿不可信。本工具强制：

  1) 参数/env：`--repo <worktree>`、`--expected-head <40hex>`、`--evidence-root <本次 run root>`、
     `--manifest <JSON>`（缺省从 env MUT_REPO / MUT_EXPECTED_HEAD / MUT_EVIDENCE_ROOT /
     MUT_MANIFEST 读取；CLI 优先）。
  2) **启动第一步**（写任何文件之前）：
     - `git -C repo rev-parse HEAD == expected_head`，不符 => `MUTATION_GUARD RED` + **rc=2**、零写；
     - 工作树 dirty 必须显式声明：clean，或用 `--dirty-allow p1,p2[/dir/]` 覆盖全部 dirty 路径
       （精确路径或目录前缀），未声明的 dirty => rc=2、零写；
     - manifest 预检：所有突变文件必须在 repo 内且存在、replace 次数匹配（旧路径缺失/绝对路径
       `C:/…` / `/e/…` 等 => rc=2、零写）；
  3) manifest 中**禁止硬编码绝对路径**（file/cwd/command/post_command/replace 均不可含盘符/`/e/` 等）；
     路径只能用 repo 相对或占位符 `{repo}` / `{evidence_root}` / `{python}` / `{mutation_id}`；
  4) 每条突变：文件 sha 前/后、unified diff、命令、rc、还原校验（SHA-EQ）、post_command（还原后绿）、
     日志 `<evidence_root>/logs/mut-<id>.log`（相对 run root）；汇总写 `<evidence_root>/mutation.json`：
       format/repo/head/expected_head/dirty/dirty_allow/dirty_paths/manifest/started_at/finished_at/
       mutations[{id,description,file,file_sha256_pre,file_sha256_post,restore,mutation_diff,
                  command,rc,expected,post_rc,verdict,log,duration_s}]
  5) 退出码：0 = 全部 KILLED（还原 SHA-EQ 且 post_command rc=0）；1 = 有 SURVIVED/POST_FAIL/
     RESTORE_FAIL；2 = 守卫/预检/用法错误（零写）。

manifest JSON（mutation-plan/1）：
  {"format":"mutation-plan/1","mutations":[{
      "id":"N1","file":"mir2-rs/.../x.rs","description":"...",
      "replace":[{"old":"...","new":"...","occurrences":1}],
      "cwd":"{repo}/mir2-rs",                      # 可选，默认 {repo}
      "command":["cargo","test","-p","game-svr","--lib","some_test"],
      "post_command":["cargo","test","-p","game-svr","--lib","some_test"],  # 可选：还原后应 rc=0
      "expect":"fail",                              # 默认 fail（命令 rc!=0 才算 KILLED）；可 pass
      "timeout_sec":300
  }]}
  变异命令 env 会注入：MUT_REPO/MUT_EVIDENCE_ROOT/MUT_MUTATION_ID/MUT_HEAD/MUT_EXPECTED_HEAD。

用法：
  python -I -B tools/mutation/run_mutations.py --repo <wt> --expected-head <40hex> \
      --evidence-root <dir> --manifest <plan.json> [--dirty-allow a,b/]
  python -I -B tools/mutation/run_mutations.py --selftest
"""
from __future__ import annotations

import argparse
import difflib
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import time

FORMAT_RESULT = "mutation-result/1"
FORMAT_PLAN = "mutation-plan/1"
ABS_PATH_RE = re.compile(r"(?:^|[\s\"'=])(?:[A-Za-z]:[\\/]|/(?:e|d|c|tmp)/)", re.IGNORECASE)
ID_RE = re.compile(r"^[A-Za-z0-9._-]+$")
PLACEHOLDERS = ("{repo}", "{evidence_root}", "{python}", "{mutation_id}")


class GuardError(RuntimeError):
    pass


def _git(repo: str, *args: str) -> str:
    p = subprocess.run(["git", "-C", repo] + list(args), capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    if p.returncode != 0:
        raise GuardError("git %s 失败（rc=%d）：%s"
                         % (" ".join(args), p.returncode,
                            (p.stderr or p.stdout).strip()[:300]))
    return p.stdout


def _sha256_bytes(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()


def _is_under(abs_path: str, root: str) -> bool:
    try:
        return (os.path.commonpath([os.path.abspath(abs_path), os.path.abspath(root)])
                == os.path.abspath(root))
    except ValueError:
        return False


def _check_no_abs(field: str, value) -> None:
    """禁止字段内硬编码绝对路径（盘符/根路径）；占位符由展开阶段处理。"""
    if isinstance(value, list):
        for i, v in enumerate(value):
            _check_no_abs("%s[%d]" % (field, i), v)
        return
    if not isinstance(value, str):
        raise GuardError("%s 必须是字符串/字符串数组" % field)
    m = ABS_PATH_RE.search(value)
    if m:
        raise GuardError(
            "%s 含硬编码绝对路径 %r（禁止：只能用 repo 相对路径或占位符 %s）"
            % (field, m.group(0).strip(), "/".join(PLACEHOLDERS)))


def _expand(s: str, mapping: dict) -> str:
    out = s
    for k, v in mapping.items():
        out = out.replace(k, str(v))
    return out


def _dirty_paths(repo: str) -> list:
    out = _git(repo, "status", "--porcelain=v1", "--untracked-files=all", "-z")
    paths = []
    records = out.split("\0")
    i = 0
    while i < len(records):
        rec = records[i]
        i += 1
        if not rec:
            continue
        if len(rec) < 4:
            raise GuardError("无法解析 git status 行：%r" % rec)
        code = rec[:2]
        path = rec[3:]
        paths.append(path)
        if code[0] in ("R", "C") or code[1] in ("R", "C"):
            # porcelain v1 -z: rename/copy 第 2 条记录是来源路径（跳过）
            if i < len(records):
                i += 1
    return sorted(set(paths))


def _allow_dirty(dirty: list, allow: list) -> list:
    bad = []
    for p in dirty:
        ok = False
        for a in allow:
            a = a.strip().replace("\\", "/")
            if not a:
                continue
            if a.endswith("/"):
                if p == a[:-1] or p.startswith(a):
                    ok = True
                    break
            elif p == a:
                ok = True
                break
        if not ok:
            bad.append(p)
    return bad


def _validate_manifest(plan: dict, repo: str) -> tuple:
    """返回 (normalized_mutations, errors)；不写任何文件。"""
    errors = []
    muts_raw = plan.get("mutations") if isinstance(plan, dict) else None
    if not isinstance(muts_raw, list) or not muts_raw:
        return [], ["manifest 缺非空 mutations[]"]
    fmt = plan.get("format")
    if fmt is not None and fmt != FORMAT_PLAN:
        errors.append("manifest format=%r（期望 %s）" % (fmt, FORMAT_PLAN))
    seen = set()
    out = []
    for idx, m in enumerate(muts_raw):
        tag = "mutations[%d]" % idx
        if not isinstance(m, dict):
            errors.append("%s 不是对象" % tag)
            continue
        mid = m.get("id")
        if not isinstance(mid, str) or not ID_RE.match(mid):
            errors.append("%s id 非法：%r（需 [A-Za-z0-9._-]+）" % (tag, mid))
            continue
        if mid in seen:
            errors.append("重复 id：%s" % mid)
            continue
        seen.add(mid)
        tag = "mutation[%s]" % mid
        rel = m.get("file")
        if not isinstance(rel, str) or not rel.strip():
            errors.append("%s 缺 file" % tag)
            continue
        try:
            _check_no_abs("%s.file" % tag, rel)
        except GuardError as ex:
            errors.append(str(ex))
            continue
        rel_norm = rel.replace("\\", "/")
        if rel_norm.startswith("/") or any(part == ".." for part in rel_norm.split("/")):
            errors.append("%s file 必须是 repo 内相对路径：%r" % (tag, rel))
            continue
        abs_file = os.path.normpath(os.path.join(repo, rel_norm))
        if not _is_under(abs_file, repo):
            errors.append("%s file 越出 repo：%r" % (tag, rel))
            continue
        if not os.path.isfile(abs_file):
            errors.append("%s 突变文件不存在（旧路径缺失/树不对）：%s" % (tag, rel))
            continue
        reps = m.get("replace")
        if reps is None and "old" in m and "new" in m:
            reps = [{"old": m["old"], "new": m["new"]}]
        if not isinstance(reps, list) or not reps:
            errors.append("%s 缺非空 replace[]" % tag)
            continue
        norm_reps = []
        for j, r in enumerate(reps):
            if (not isinstance(r, dict) or not isinstance(r.get("old"), str)
                    or not isinstance(r.get("new"), str)):
                errors.append("%s.replace[%d] 需 {old,new} 字符串" % (tag, j))
                break
            if r["old"] == "":
                errors.append("%s.replace[%d].old 不能为空" % (tag, j))
                break
            occ = r.get("occurrences", 1)
            if not isinstance(occ, int) or isinstance(occ, bool) or occ <= 0:
                errors.append("%s.replace[%d].occurrences 非法：%r" % (tag, j, occ))
                break
            try:
                _check_no_abs("%s.replace[%d].old" % (tag, j), r["old"])
                _check_no_abs("%s.replace[%d].new" % (tag, j), r["new"])
            except GuardError as ex:
                errors.append(str(ex))
                break
            norm_reps.append({"old": r["old"], "new": r["new"], "occurrences": occ})
        if len(norm_reps) != len(reps):
            continue
        cmd = m.get("command")
        if not isinstance(cmd, list) or not cmd or not all(isinstance(x, str) for x in cmd):
            errors.append("%s command 需非空字符串数组" % tag)
            continue
        try:
            _check_no_abs("%s.command" % tag, cmd)
        except GuardError as ex:
            errors.append(str(ex))
        post = m.get("post_command")
        if post is not None:
            if not isinstance(post, list) or not post or not all(isinstance(x, str) for x in post):
                errors.append("%s post_command 需非空字符串数组" % tag)
                continue
            try:
                _check_no_abs("%s.post_command" % tag, post)
            except GuardError as ex:
                errors.append(str(ex))
        cwd = m.get("cwd", "{repo}")
        if not isinstance(cwd, str) or not cwd:
            errors.append("%s cwd 非法" % tag)
            continue
        try:
            _check_no_abs("%s.cwd" % tag, cwd)
        except GuardError as ex:
            errors.append(str(ex))
        expect = m.get("expect", "fail")
        if expect not in ("fail", "pass"):
            errors.append("%s expect 只能是 fail|pass：%r" % (tag, expect))
        timeout = m.get("timeout_sec", 300)
        if not isinstance(timeout, (int, float)) or isinstance(timeout, bool) or timeout <= 0:
            errors.append("%s timeout_sec 非法：%r" % (tag, timeout))
        desc = m.get("description", "")
        if not isinstance(desc, str):
            errors.append("%s description 必须是字符串" % tag)
        try:
            with open(abs_file, "rb") as fh:
                text = fh.read().decode("utf-8")
        except (OSError, UnicodeDecodeError) as ex:
            errors.append("%s 读/解码失败：%s" % (tag, ex))
            continue
        cur = text
        for j, r in enumerate(norm_reps):
            cnt = cur.count(r["old"])
            if cnt != r["occurrences"]:
                errors.append("%s.replace[%d] old 出现 %d 次（期望 %d）"
                              % (tag, j, cnt, r["occurrences"]))
                break
            if r["old"] == r["new"]:
                errors.append("%s.replace[%d] new 与 old 相同（空变异）" % (tag, j))
                break
            cur = cur.replace(r["old"], r["new"], r["occurrences"])
        out.append({
            "id": mid,
            "description": desc,
            "file": rel_norm,
            "abs_file": abs_file,
            "replacements": norm_reps,
            "cwd": cwd,
            "command": cmd,
            "post_command": post,
            "expect": expect,
            "timeout_sec": float(timeout),
        })
    return out, errors


def _atomic_write_json(path: str, doc: dict) -> None:
    directory = os.path.dirname(os.path.abspath(path))
    os.makedirs(directory, exist_ok=True)
    tmp = os.path.join(directory, ".%s.tmp.%d" % (os.path.basename(path), os.getpid()))
    with open(tmp, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(doc, fh, ensure_ascii=False, indent=2, sort_keys=True)
        fh.write("\n")
    os.replace(tmp, path)


def run_plan(repo: str, expected_head: str, evidence_root: str, manifest_path: str,
             dirty_allow: list) -> int:
    if not re.fullmatch(r"[0-9a-f]{40}", expected_head or ""):
        print("MUTATION_GUARD RED expected-head 必须是 40 位小写 hex：%r" % (expected_head,),
              file=sys.stderr)
        return 2
    repo = os.path.abspath(repo)
    if not os.path.isdir(repo):
        print("MUTATION_GUARD RED repo 不存在：%s" % repo, file=sys.stderr)
        return 2
    try:
        head = _git(repo, "rev-parse", "HEAD").strip()
    except GuardError as ex:
        print("MUTATION_GUARD RED %s" % ex, file=sys.stderr)
        return 2
    if head != expected_head:
        print("MUTATION_GUARD RED head=%s expected=%s repo=%s（变异前 fail-closed，零写）"
              % (head, expected_head, repo), file=sys.stderr)
        return 2
    try:
        dirty = _dirty_paths(repo)
    except GuardError as ex:
        print("MUTATION_GUARD RED %s" % ex, file=sys.stderr)
        return 2
    allow = [x for x in (dirty_allow or []) if x.strip()]
    if dirty:
        if not allow:
            print("MUTATION_GUARD RED 工作树 dirty 未声明（--dirty-allow 缺失）：%s"
                  % ", ".join(dirty), file=sys.stderr)
            return 2
        bad = _allow_dirty(dirty, allow)
        if bad:
            print("MUTATION_GUARD RED dirty 路径未在 --dirty-allow 声明：%s（allow=%s）"
                  % (", ".join(bad), ",".join(allow)), file=sys.stderr)
            return 2
    if not os.path.isfile(manifest_path):
        print("MUTATION_PREP RED manifest 不存在：%s" % manifest_path, file=sys.stderr)
        return 2
    try:
        with open(manifest_path, encoding="utf-8") as fh:
            plan = json.load(fh)
    except (OSError, ValueError) as ex:
        print("MUTATION_PREP RED manifest 解析失败：%s" % ex, file=sys.stderr)
        return 2
    muts, errors = _validate_manifest(plan, repo)
    if errors:
        for e in errors:
            print("MUTATION_PREP RED %s" % e, file=sys.stderr)
        return 2

    evidence_root = os.path.abspath(evidence_root)
    os.makedirs(os.path.join(evidence_root, "logs"), exist_ok=True)
    started_at = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    result = {
        "format": FORMAT_RESULT,
        "repo": repo,
        "head": head,
        "expected_head": expected_head,
        "dirty": bool(dirty),
        "dirty_allow": allow,
        "dirty_paths": dirty,
        "manifest": os.path.abspath(manifest_path),
        "started_at": started_at,
        "finished_at": started_at,
        "mutations": [],
    }
    result_path = os.path.join(evidence_root, "mutation.json")
    _atomic_write_json(result_path, result)
    mapping_base = {
        "{repo}": repo,
        "{evidence_root}": evidence_root,
        "{python}": sys.executable,
    }
    exit_code = 0
    for m in muts:
        mid = m["id"]
        abs_file = m["abs_file"]
        rel = m["file"]
        log_rel = "logs/mut-%s.log" % mid
        log_abs = os.path.join(evidence_root, log_rel)
        with open(abs_file, "rb") as fh:
            orig = fh.read()
        sha_pre = _sha256_bytes(orig)
        try:
            text = orig.decode("utf-8")
        except UnicodeDecodeError as ex:
            print("MUTATION_PREP RED [%s] 非 UTF-8：%s" % (mid, ex), file=sys.stderr)
            exit_code = 1
            continue
        mutated_text = text
        for r in m["replacements"]:
            mutated_text = mutated_text.replace(r["old"], r["new"], r["occurrences"])
        diff_lines = list(difflib.unified_diff(
            text.splitlines(), mutated_text.splitlines(),
            fromfile="a/" + rel, tofile="b/" + rel, lineterm=""))
        mutation_diff = "\n".join(diff_lines)
        mapping = dict(mapping_base)
        mapping["{mutation_id}"] = mid
        env = dict(os.environ)
        env.update({
            "MUT_REPO": repo,
            "MUT_EVIDENCE_ROOT": evidence_root,
            "MUT_MUTATION_ID": mid,
            "MUT_HEAD": head,
            "MUT_EXPECTED_HEAD": expected_head,
        })
        cwd = _expand(m["cwd"], mapping)
        cmd = [_expand(a, mapping) for a in m["command"]]
        post_cmd = ([_expand(a, mapping) for a in m["post_command"]]
                    if m.get("post_command") else None)
        t0 = time.time()
        rc = None
        out_log = ""
        post_rc = None
        post_out = ""
        restore = "NOT_RESTORED"
        try:
            with open(abs_file, "wb") as fh:
                fh.write(mutated_text.encode("utf-8"))
            p = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True,
                               encoding="utf-8", errors="replace", timeout=m["timeout_sec"])
            rc = p.returncode
            out_log = p.stdout + p.stderr
        except subprocess.TimeoutExpired as ex:
            rc = 124
            out_log = "TIMEOUT %ss: %s" % (m["timeout_sec"], ex)
        except OSError as ex:
            rc = 127
            out_log = "EXEC ERROR: %s" % ex
        finally:
            with open(abs_file, "wb") as fh:
                fh.write(orig)
            with open(abs_file, "rb") as fh:
                sha_post = _sha256_bytes(fh.read())
            restore = "SHA-EQ" if sha_post == sha_pre else "SHA-DIFF"
        if post_cmd is not None:
            try:
                pp = subprocess.run(post_cmd, cwd=cwd, env=env, capture_output=True, text=True,
                                    encoding="utf-8", errors="replace", timeout=m["timeout_sec"])
                post_rc = pp.returncode
                post_out = pp.stdout + pp.stderr
            except subprocess.TimeoutExpired:
                post_rc = 124
                post_out = "POST TIMEOUT %ss" % m["timeout_sec"]
            except OSError as ex:
                post_rc = 127
                post_out = "POST EXEC ERROR: %s" % ex
        duration = round(time.time() - t0, 2)
        if restore != "SHA-EQ":
            verdict = "RESTORE_FAIL"
        elif m["expect"] == "fail":
            verdict = "KILLED" if (rc != 0) else "SURVIVED"
        else:
            verdict = "KILLED" if (rc == 0 and (post_rc is None or post_rc == 0)) else (
                "SURVIVED" if rc != 0 else "POST_FAIL")
        if verdict == "KILLED" and post_cmd is not None and post_rc != 0:
            verdict = "POST_FAIL"
        if verdict != "KILLED":
            exit_code = 1
        header = "\n".join([
            "# RF-4 mutation %s" % mid,
            "repo=%s" % repo,
            "head=%s" % head,
            "expected_head=%s" % expected_head,
            "dirty=%s dirty_allow=%s" % ("true" if dirty else "false", ",".join(allow)),
            "file=%s" % rel,
            "file_sha256_pre=%s" % sha_pre,
            "file_sha256_post=%s" % sha_post,
            "restore=%s" % restore,
            "description=%s" % m["description"],
            "command=%s" % json.dumps(cmd, ensure_ascii=False),
            "post_command=%s" % (json.dumps(post_cmd, ensure_ascii=False) if post_cmd else "-"),
            "rc=%r post_rc=%r expect=%s verdict=%s" % (rc, post_rc, m["expect"], verdict),
            "mutation_diff:",
            mutation_diff,
            "--- output ---",
            out_log,
        ])
        if post_out:
            header += "\n--- post output ---\n" + post_out
        with open(log_abs, "w", encoding="utf-8", newline="\n") as fh:
            fh.write(header + "\n")
        rec = {
            "id": mid,
            "description": m["description"],
            "file": rel,
            "file_sha256_pre": sha_pre,
            "file_sha256_post": sha_post,
            "restore": restore,
            "replacements": m["replacements"],
            "mutation_diff": mutation_diff,
            "command": cmd,
            "post_command": post_cmd,
            "rc": rc,
            "post_rc": post_rc,
            "expected": m["expect"],
            "verdict": verdict,
            "log": log_rel,
            "duration_s": duration,
        }
        result["mutations"].append(rec)
        result["finished_at"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        _atomic_write_json(result_path, result)
        print("MUTATION %s verdict=%s rc=%s post_rc=%s restore=%s log=%s"
              % (mid, verdict, rc, post_rc, restore, log_rel))
    print("MUTATION_SUMMARY total=%d killed=%d failed=%d result=%s"
          % (len(result["mutations"]),
             sum(1 for x in result["mutations"] if x["verdict"] == "KILLED"),
             sum(1 for x in result["mutations"] if x["verdict"] != "KILLED"),
             result_path))
    return exit_code


# ---------------------------------------------------------------------------
# selftest（离线：临时 git 仓、真实变异+还原+post_check、负牙零写）
# ---------------------------------------------------------------------------

def _make_repo(base: str) -> tuple:
    repo = os.path.join(base, "repo")
    os.makedirs(repo)
    subprocess.run(["git", "init", "-q", repo], check=True)
    subprocess.run(["git", "-C", repo, "config", "user.email", "selftest@example.invalid"],
                   check=True)
    subprocess.run(["git", "-C", repo, "config", "user.name", "selftest"], check=True)
    with open(os.path.join(repo, "target.txt"), "w", encoding="utf-8", newline="\n") as fh:
        fh.write("GOOD\n")
    subprocess.run(["git", "-C", repo, "add", "target.txt"], check=True)
    subprocess.run(["git", "-C", repo, "commit", "-q", "-m", "init"], check=True)
    head = subprocess.check_output(["git", "-C", repo, "rev-parse", "HEAD"], text=True).strip()
    return repo, head


def selftest() -> int:
    tool = os.path.abspath(__file__)
    checks = []

    def chk(cond, name):
        checks.append((name, bool(cond)))

    def run(args):
        return subprocess.run([sys.executable, "-I", "-B", tool] + args, capture_output=True,
                              text=True, encoding="utf-8", errors="replace", timeout=120)

    py_check = "import sys;sys.exit(0 if open('target.txt').read().strip()=='GOOD' else 1)"
    good_plan = {
        "format": FORMAT_PLAN,
        "mutations": [{
            "id": "T1", "file": "target.txt", "description": "GOOD -> BAD",
            "replace": [{"old": "GOOD", "new": "BAD"}],
            "cwd": "{repo}",
            "command": ["{python}", "-I", "-B", "-c", py_check],
            "post_command": ["{python}", "-I", "-B", "-c", py_check],
            "expect": "fail", "timeout_sec": 30,
        }],
    }
    with tempfile.TemporaryDirectory(prefix="mut-selftest-") as tmp:
        repo, head = _make_repo(tmp)
        plan = os.path.join(tmp, "plan.json")
        with open(plan, "w", encoding="utf-8") as fh:
            json.dump(good_plan, fh)
        ev = os.path.join(tmp, "ev-badhead")
        p = run(["--repo", repo, "--expected-head", "0" * 40, "--evidence-root", ev,
                 "--manifest", plan])
        st = subprocess.check_output(["git", "-C", repo, "status", "--porcelain"], text=True)
        chk(p.returncode == 2 and "MUTATION_GUARD RED" in p.stderr and not os.path.exists(ev)
            and st.strip() == "" and open(os.path.join(repo, "target.txt")).read() == "GOOD\n",
            "负牙：--expected-head 错 => rc=2 零写（无 evidence、target 未动、git status 干净）")

        p = run(["--repo", repo, "--expected-head", "abc", "--evidence-root", ev,
                 "--manifest", plan])
        chk(p.returncode == 2 and "MUTATION_GUARD RED" in p.stderr,
            "负牙：expected-head 非 40hex => rc=2")

        repo2, head2 = _make_repo(os.path.join(tmp, "dirty"))
        with open(os.path.join(repo2, "scratch.txt"), "w", encoding="utf-8") as fh:
            fh.write("scratch\n")
        ev2 = os.path.join(tmp, "ev-dirty")
        p = run(["--repo", repo2, "--expected-head", head2, "--evidence-root", ev2,
                 "--manifest", plan])
        chk(p.returncode == 2 and "dirty" in p.stderr and not os.path.exists(ev2),
            "负牙：dirty 未声明 => rc=2 零写")
        ev2b = os.path.join(tmp, "ev-dirty-allow")
        p = run(["--repo", repo2, "--expected-head", head2, "--evidence-root", ev2b,
                 "--manifest", plan, "--dirty-allow", "scratch.txt"])
        doc = json.load(open(os.path.join(ev2b, "mutation.json"), encoding="utf-8")) \
            if os.path.isfile(os.path.join(ev2b, "mutation.json")) else {}
        chk(p.returncode == 0 and doc.get("dirty") is True
            and doc.get("dirty_paths") == ["scratch.txt"]
            and doc.get("dirty_allow") == ["scratch.txt"],
            "dirty 显式 --dirty-allow => 记录 dirty/dirty_paths/allow 并跑完")

        bad_abs = json.loads(json.dumps(good_plan))
        bad_abs["mutations"][0]["file"] = "E:" + "/old/worktree/target.txt"
        plan_abs = os.path.join(tmp, "plan-abs.json")
        with open(plan_abs, "w", encoding="utf-8") as fh:
            json.dump(bad_abs, fh)
        ev3 = os.path.join(tmp, "ev-abs")
        p = run(["--repo", repo, "--expected-head", head, "--evidence-root", ev3,
                 "--manifest", plan_abs])
        chk(p.returncode == 2 and "绝对路径" in p.stderr and not os.path.exists(ev3),
            "负牙：manifest 硬编码绝对路径 => rc=2 零写")

        bad_missing = json.loads(json.dumps(good_plan))
        bad_missing["mutations"][0]["file"] = "missing-file.txt"
        plan_miss = os.path.join(tmp, "plan-miss.json")
        with open(plan_miss, "w", encoding="utf-8") as fh:
            json.dump(bad_missing, fh)
        ev4 = os.path.join(tmp, "ev-miss")
        p = run(["--repo", repo, "--expected-head", head, "--evidence-root", ev4,
                 "--manifest", plan_miss])
        chk(p.returncode == 2 and "不存在" in p.stderr and not os.path.exists(ev4),
            "负牙：突变文件旧路径缺失 => rc=2 零写")
        bad_nohit = json.loads(json.dumps(good_plan))
        bad_nohit["mutations"][0]["replace"] = [{"old": "NOPE", "new": "X"}]
        plan_nohit = os.path.join(tmp, "plan-nohit.json")
        with open(plan_nohit, "w", encoding="utf-8") as fh:
            json.dump(bad_nohit, fh)
        ev5 = os.path.join(tmp, "ev-nohit")
        p = run(["--repo", repo, "--expected-head", head, "--evidence-root", ev5,
                 "--manifest", plan_nohit])
        chk(p.returncode == 2 and "出现 0 次" in p.stderr and not os.path.exists(ev5),
            "负牙：replace old 不命中（旧锚失效）=> rc=2 零写")

        ev6 = os.path.join(tmp, "ev-good")
        p = run(["--repo", repo, "--expected-head", head, "--evidence-root", ev6,
                 "--manifest", plan])
        mp = os.path.join(ev6, "mutation.json")
        doc = json.load(open(mp, encoding="utf-8")) if os.path.isfile(mp) else {}
        mrec = (doc.get("mutations") or [{}])[0]
        st = subprocess.check_output(["git", "-C", repo, "status", "--porcelain"], text=True)
        logp = os.path.join(ev6, "logs", "mut-T1.log")
        chk(p.returncode == 0 and doc.get("format") == FORMAT_RESULT
            and doc.get("head") == head and doc.get("expected_head") == head
            and doc.get("dirty") is False and doc.get("dirty_paths") == []
            and mrec.get("verdict") == "KILLED" and mrec.get("rc") != 0
            and mrec.get("post_rc") == 0 and mrec.get("restore") == "SHA-EQ"
            and mrec.get("file_sha256_pre") == mrec.get("file_sha256_post")
            and "-GOOD" in mrec.get("mutation_diff", "") and "+BAD" in mrec.get("mutation_diff", "")
            and mrec.get("log") == "logs/mut-T1.log" and os.path.isfile(logp)
            and st.strip() == "" and open(os.path.join(repo, "target.txt")).read() == "GOOD\n",
            "正例：正确 head + 真实变异红/还原绿(SHA-EQ)/post_rc=0/mutation.json 字段齐/工作树干净")

        surv = json.loads(json.dumps(good_plan))
        surv["mutations"][0]["command"] = ["{python}", "-I", "-B", "-c", "import sys;sys.exit(0)"]
        plan_surv = os.path.join(tmp, "plan-surv.json")
        with open(plan_surv, "w", encoding="utf-8") as fh:
            json.dump(surv, fh)
        ev7 = os.path.join(tmp, "ev-surv")
        p = run(["--repo", repo, "--expected-head", head, "--evidence-root", ev7,
                 "--manifest", plan_surv])
        doc7 = json.load(open(os.path.join(ev7, "mutation.json"), encoding="utf-8")) \
            if os.path.isfile(os.path.join(ev7, "mutation.json")) else {}
        chk(p.returncode == 1 and (doc7.get("mutations") or [{}])[0].get("verdict") == "SURVIVED",
            "负牙/SURVIVED：变异后测试仍 rc=0 => rc=1 verdict=SURVIVED（不洗绿）")

    n = sum(1 for _, ok in checks if ok)
    for name, ok in checks:
        print(("PASS " if ok else "FAIL ") + name)
    print("run_mutations selftest: %s %d/%d"
          % ("GREEN" if n == len(checks) else "RED", n, len(checks)))
    return 0 if n == len(checks) else 1


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="RF-4 mutation runner（fail-closed head/dirty/路径守卫）")
    ap.add_argument("--repo", default=os.environ.get("MUT_REPO", ""))
    ap.add_argument("--expected-head", default=os.environ.get("MUT_EXPECTED_HEAD", ""))
    ap.add_argument("--evidence-root", default=os.environ.get("MUT_EVIDENCE_ROOT", ""))
    ap.add_argument("--manifest", default=os.environ.get("MUT_MANIFEST", ""))
    ap.add_argument("--dirty-allow", default="", help="逗号分隔 repo 相对路径（目录以 / 结尾）")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv)
    if args.selftest:
        return selftest()
    if not args.repo or not args.expected_head or not args.evidence_root or not args.manifest:
        ap.print_usage(sys.stderr)
        return 2
    allow = [x.strip() for x in args.dirty_allow.split(",") if x.strip()]
    return run_plan(args.repo, args.expected_head, args.evidence_root, args.manifest, allow)


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
