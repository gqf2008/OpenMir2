# tools/mutation — RF-4 变异模板/runner

C2 W 段作废的根因：旧变异脚本把旧 worktree / evidence 绝对路径写死，树/目录一变跑出的红绿不可信。
`run_mutations.py` 是统一变异 runner（fail-closed）：

```bash
python -I -B tools/mutation/run_mutations.py \
  --repo <worktree> --expected-head <40hex> --evidence-root <本次 run root> \
  --manifest <mutation-plan.json> [--dirty-allow path1,dir/] [--dirty-allow-repo? no]
# 也可用 env：MUT_REPO / MUT_EXPECTED_HEAD / MUT_EVIDENCE_ROOT / MUT_MANIFEST
python -I -B tools/mutation/run_mutations.py --selftest
```

## 守卫（写任何文件之前）
1. `git -C repo rev-parse HEAD` 必须等于 `--expected-head`（40 hex）；不符 ⇒ `MUTATION_GUARD RED`、
   **rc=2、零写**（不创建 evidence root、不改任何文件）。
2. 工作树 dirty 必须显式声明：clean，或 `--dirty-allow a.txt,dir/` 覆盖全部 dirty 路径（精确或目录前缀）；
   未声明的 dirty ⇒ rc=2 零写。
3. manifest 预检（全部在内存中）：file 必须是 repo 内相对路径且存在；replace `old` 出现次数匹配；
   file/cwd/command/post_command/replace **禁止硬编码绝对路径**（盘符、`/e/` 等）；违规 ⇒ rc=2 零写。

## manifest（mutation-plan/1）
```json
{
  "format": "mutation-plan/1",
  "mutations": [{
    "id": "N1",
    "file": "mir2-rs/bins/game-svr/src/fetch_promotion.rs",
    "description": "删 pop_ready 槽门",
    "replace": [{"old": "if self.in_flight >= self.cfg.max_in_flight {", "new": "if false {", "occurrences": 1}],
    "cwd": "{repo}/mir2-rs",
    "command": ["cargo", "test", "-p", "game-svr", "--lib", "test_name"],
    "post_command": ["cargo", "test", "-p", "game-svr", "--lib", "test_name"],
    "expect": "fail",
    "timeout_sec": 300
  }]
}
```
- 占位符：`{repo}`、`{evidence_root}`、`{python}`、`{mutation_id}`（命令 cwd/args 均可）；禁止旧绝对路径。
- 命令 env 注入 `MUT_REPO/MUT_EVIDENCE_ROOT/MUT_MUTATION_ID/MUT_HEAD/MUT_EXPECTED_HEAD`。
- `expect`：默认 `fail`（变异后命令 rc!=0 ⇒ KILLED；rc==0 ⇒ SURVIVED）；`post_command` 在还原后运行，
  rc!=0 ⇒ POST_FAIL。`occurrences` 默认 1。

## 产物（全部相对本次 run root）
- `logs/mut-<id>.log`：头含 repo/head/expected_head/dirty/文件 sha pre/post/restore/mutation diff/command；
  尾含输出、rc/post_rc/verdict。
- `mutation.json`（`mutation-result/1`）：`repo/head/expected_head/dirty/dirty_allow/dirty_paths/manifest/
  started_at/finished_at/mutations[]`，每条含 `id,description,file,file_sha256_pre,file_sha256_post,restore,
  replacements,mutation_diff,command,post_command,rc,post_rc,expected,verdict,log,duration_s`。
- 退出码：0=全部 KILLED；1=有 SURVIVED/POST_FAIL/RESTORE_FAIL；2=守卫/预检/用法错误。

## 已登记计划
- `plans/openmir2-t342-M-R6-6.json`：T342-1 取证补录（`M-R6-6-SHUTDOWN-LOCK-SCOPE`，`openmir2-t342-late-reply`；静态牙 `entry_telemetry_wiring::t342_lr6_shutdown_abandon_lock_scope`）。

## 已登记 selftest
`tools/hygiene/tool_selftest_gate.py` REGISTRY `run_mutations`（离线临时 git 仓：错 head 零写 / dirty 未声明 /
绝对路径 / 旧路径缺失 / replace 不命中 / 正例变异红+还原绿 SHA-EQ+post_rc=0+字段齐 / SURVIVED rc=1）。
