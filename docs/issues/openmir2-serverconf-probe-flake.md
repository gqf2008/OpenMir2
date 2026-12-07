# serverconf_parse_parity 探针首跑 create 竞态：**基线已含修复，20×0 红复核**

> 状态：**已核实（基线已修），待总监关卡**（2026-12-07，openmir2-84；线程
> `openmir2-serverconf-probe-flake`，claim ts=1796654046）。
> 判据分级：**L**（test-infra，无产品代码改动）。
> 结论：卡面建议的修法（探针串行化 + 默认 conf 预建）已由 commit `ab9f68d40`
> （`fix(test): C10 —— 探针构建不再留 node + 默认 conf 预建 + 探针串行化`）落在基线
> `walgit/master`（复核时 tip `85c27780f`）上；按卡面 repro 在「临时件缺失」状态下
> **连跑 20 次全部 rc=0（20×2 tests passed，0 failed）**。本卡不重复改代码。

## 1. 现象与根因（卡面原文，2026-11-23 worker-101）

- 现象：`cargo test --workspace` 偶发 `real_deployment_conf_matches_when_present` 红，
  C# 探针 `System.IO.IOException: The process cannot access the file '.../ServerConfProbe/bin/Release/server.conf' because it is being used by another process`。
- 根因：探针 `ConfigFile.Load()` 只在目标 conf 不存在时 `File.Create`（独占）并落 0 字节临时件；
  `serverconf_parse_parity` 的两个 `#[test]` 并行跑、各自启动探针进程，首跑时两进程同时 create ⇒
  一侧 IOException ⇒ 探针 `TypeInitializationException` ⇒ 断言红；之后临时件已存在 ⇒ 只走只读分支 ⇒ 不再撞。

## 2. 基线核查（`walgit/master` `85c27780f`）

- `git merge-base --is-ancestor ab9f68d40 walgit/master` → **rc=0**（修复在基线里）。
- 修复形态（`mir2-rs/bins/game-svr/tests/serverconf_parse_parity.rs`）：
  - `ensure_probe` 用 `OnceLock` 串行化**构建**；`build_probe` 在探针 exe 目录**预建**五个默认 conf
    （`server.conf`/`string.conf`/`exps.conf`/`global.conf`/`setting.conf`，空文件即可），
    让任何后续探针都走 `File.Exists == true` 只读分支；
  - `static PROBE_LOCK: Mutex<()>` 包住 `csharp_values` 全程 ⇒ 两个 `#[test]` 的探针**进程**
    也串行，即便预建件被外部清掉/构建目录被重置也不会并发 `File.Create`。
- 本 worktree 的测试文件 sha256 = `a7faf91d59bc9306cc9a2c21228e7ff9afc47f3b9abd920d3d0a74c26c6c2eef`，
  与 `walgit/master` 同路径文件**逐字节相同**（未改断言、未跳过用例）。

## 3. Reproduce / 验证（20 次）

- repro 命令（卡面口径：把临时件移走再跑；**移走不删除**）：
  ```powershell
  $rel = 'mir2-rs/tests/parity/csharp/ServerConfProbe/bin/Release'
  # 若 server.conf 存在：Move-Item "$rel/server.conf" <evidence>/moved-<i>-server.conf
  cd mir2-rs; $env:CARGO_TARGET_DIR='E:/UserTemp/scprobe-verify-target'
  cargo test -j 4 -p game-svr --test serverconf_parse_parity
  ```
- 执行：2026-12-07 22:4x 起，连跑 **20 次**，每次跑前把上一跑生成的
  `bin/Release/server.conf` 移到 `E:/UserTemp/scprobe-verify-20261207/moved-<i>-server.conf`
  （run01 起跑时文件本就不存在＝首跑场景；run02–20 各有一个 moved 件，共 **19** 个，
  证明每次都以「临时件缺失」状态起跑）。
- 结果：**20/20 rc=0**，每次 `test result: ok. 2 passed; 0 failed`（原文见
  `E:/UserTemp/scprobe-verify-20261207/run01.log` … `run20.log`；rc/耗时汇总 `rcs.txt`）。
  run01 首跑含构建 171s；其后单跑 12–29s。
- 未改任何仓库文件；跑完 `git status --porcelain` 为空（探针 `bin/`、`obj/` 为 gitignore 产物）。

## 4. 门

- 本卡无代码改动，按卡面验收（「临时件缺失状态连跑 20 次红=0，且不得改断言或跳过用例」）已满足。
- 不跑工作区全量五门：无 diff。

## 5. 结论与建议

- **判为已修复**：基线 `ab9f68d40` 即卡面建议的修法；20 次「缺失起跑」全绿。
- 建议总监按已修复关口（或 `status=done`）关闭本卡；如需把「每次以缺失状态起跑」固化成
  自动化回归，另开小卡（本卡范围只登记/复核，不扩写测试）。
- 本卡未做：不改探针（C# `src/` 冻结）、不改断言、不新增测试。
