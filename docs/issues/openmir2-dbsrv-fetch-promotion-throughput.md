# 取档提升吞吐（`openmir2-dbsrv-fetch-promotion-throughput`）

> tier=R，`window_required`。离线实现与红牙已交付；1000 在途真机窗口证据补齐前本卡不 closed。
> 偏离登记：`mir2-rs/tests/parity/whitelist.md` **T-340**。

## 1. 背景（de findings）

1000 并发登录 burst（18:35:14–18:35:34）实测 991 条「获取玩家数据[..]失败.」。根因不是 DB
（同窗 DBSrv 0 ERR / 0 WRN / 0 超时、`open_fail=0`），而是**消费/提升吞吐模型**：

- oracle `ProcessQueryQueue` 在 500ms 定时器里一次调用、每次只出队 **一条**；
  miss 回队尾轮询（`QueryCount>=60` 才放弃）；
- 成功支末尾还有一条 `QueryProcessList.TryDequeue(out _)`，每成功提升一条就**静默丢弃下一个
  待提升项**（`ProcessQueryList` 双出队），净提升 ≈1 条/s；
- `ProcessHumans` 每 `>200ms`（50ms 定时器 + 严格门，实际 ≈250ms）扫待开人表，
  `FailCount>=50` 即判失败并踢回（≈10–12.5s 阈值）；
- 命中包只进 `LoadPlayDataMap`，开人发生在 `ProcessHumans` 扫 `LoadPlayList` 的**插入序**。

⇒ 1000 在途远快于 ≈1 条/s，绝大多数在 10s 内轮不到提升 ⇒ 记失败。证据基线：
`E:/UserTemp/opc/dbsrv-fetch-fail/FINDINGS.md`、comment `74a60677`。

## 2. 实现（oracle 逐锚对照）

新模块 `mir2-rs/bins/game-svr/src/fetch_promotion.rs` + `lib.rs` 接线：

| oracle（C#） | Rust 实现 | 语义 |
| --- | --- | --- |
| `QueryPlayData` / `QueryProcessList` | `QueryQueue` | FIFO；miss 回队尾、`QueryCount++` |
| `ProcessQueryQueue` 单次出队一条 | 容量档：每 tick **排空**（T-340）；忠实档：1 条/调用 | 吞吐偏离点 |
| `QueryCount >= 60` 放弃 + WRN | 同（WRN 原文前缀 + `queryId=`） | 阈值不变 |
| 成功支双出队丢弃下一条 | 忠实档照抄；容量档**不**复制（T-340） | 失败放大源 |
| `LoadPlayDataMap.TryAdd` | `DbWiring.loaded: HashMap<i32, Reply>` | 回包先入提升表 |
| `UserOpenInfo.FailCount` + `ProcessHumans` | `OpenProcessor` | 插入序扫描；先失败后取数 |
| `FailCount >= 50` 判失败 + WRN + 踢 | 同（WRN 原文前缀 + `queryId=`） | 阈值不变 |
| `GetPlayData` 命中开人 / miss `FailCount++` | 同 | 顺序不变 |
| `data.Length > 0` 门 | 同（空包不提升、人保留） | 不变 |

**两段式顺序**（本卡关键）：读侧只把命中包放进 `loaded`；开人在同 tick 的
`OpenProcessor::process` 里按**待开人插入序**发生，不是按回包到达序。这样批量排空不会改变
进世界顺序 ⇒ RNG 流位置（登录落点等）不受吞吐方案影响。

**已登记的偏离（T-340）**：

1. 容量档批量排空（oracle 1 条/500ms）。
2. 不复制成功支的「丢下一条」（oracle 侧失败放大源）。
3. 不复制失败路径的 `LoadPlayDataMap` 泄漏（判失败后已提升包永不取走）；失败/踢时一并清理。
   queryId 不复用 ⇒ 无观测差异，仅避免无界滞留。

**容量档的「入口队长」门（实现要点）**：单次 `process` 只处理**入口时已在队**的条目一次
（`budget = drain_cap.min(队列长)`）。否则「miss 回队尾 + 无限 cap」会在同一次调用里把同一条
反复轮询到 `QueryCount>=60` 并立刻放弃（回包未到就误判「超过最大查询次数」）——WIP 的容量档
正是如此，被 `relay` 四个进世界用例抓住（日志：`超过最大查询次数 queryId=1` 后紧跟
`执行任务Id:1成功`）。已修并加牙 `capacity_processes_each_pending_once_per_call_without_spinning_to_give_up`。

**运行期档位**：`MIR2_FETCH_PROMOTION`（进程内读一次）：

- 缺省 / 未知 ⇒ 容量档（本卡默认臂）；
- `faithful` ⇒ oracle 原样（1 条/调用 + 成功丢一条），供 R 窗口把 Rust 拉回 oracle 语义对拍，
  预期复现 ≈980–991/1000 失败。

## 3. 红牙（模块内 `#[cfg(test)]`）

| 牙 | 断言 | 默认树 |
| --- | --- | --- |
| T1 `faithful_single_dequeue_reproduces_failcount_starvation` | 忠实档 1000 在途/30s ⇒ `failures >= 800` | **entered 20 / failures 980**（oracle 991/1000 同型） |
| T2 `capacity_drain_all_clears_1000_in_flight` | 容量档一次排空 ⇒ failures=0、entered=1000、无丢弃 | 1000 / 0 |
| T5 `oracle_double_dequeue_drops_one_pending_per_success` | 忠实档一拍「提升 1 + 丢 1」；容量档全提升不丢 | 通过 |
| T3 `query_count_60_gives_up` | 第 61 次出队放弃、丢弃不回队 | 通过 |
| T4 `fail_count_boundary_and_order` | 49 只 +1；50 判失败且**先判失败后取数** | 通过 |
| 插入序 `open_scan_returns_insertion_order_not_reply_order` | 开人按插入序、不按数据可用序 | 通过 |
| 单拍限流 `capacity_processes_each_pending_once_per_call_without_spinning_to_give_up` | 无回包时每拍只 +1、不得同一拍触发 QueryCount-60 | 通过 |

**变异臂（4/4 红，在最终 head `7945ae300` 上重跑）**：

| 变异 | 目标牙 | 结果 |
| --- | --- | --- |
| M1 `CAPACITY_DRAIN_PER_CALL = 1` | T2 | rc=101：`一个扫内全开人 left=1 right=1000` |
| M2 `CAPACITY.drop_next_on_success = true` | T2 | rc=101：提升数 ≠ 1000 |
| M3 `FAIL_COUNT_LIMIT = 500` | T1 | rc=101：`failures=0 entered=61` |
| M4 先取数后判失败 | T4 | rc=101：`先判失败，不再取数据` |

## 4. 前后对比（离线模型，1000 在途，回包全部就绪）

| 档位 | 语义 | 30s 内 entered | failures | 说明 |
| --- | --- | --- | --- | --- |
| 忠实档（= oracle） | 1 条/500ms + 丢一条，250ms 人扫 | 20 | **980** | 复现 oracle 991/1000 失败模式 |
| 容量档（本卡默认） | 每 tick 排空，200ms 人扫 | **1000（一个扫内）** | **0** | 失败模式消除 |

> 真机 1000 档窗口（R）仍待排：需实测 `in_world` 成功率、`获取玩家数据` 计数与耗时，
> 并与 oracle 权威臂同窗对比；窗口证据回填前保持 needs-review。

## 5. 门禁（最终 head `7945ae300` 上跑；命令在 `mir2-rs/` 下）

工具链说明：本机 PATH 的 `cargo` 是 msvc 宿主包装器（不认 `RUSTUP_TOOLCHAIN`）。交付测试**统一用
msvc 1.99.0**（与 deps 产物同树）：cargo = `C:/Users/gxh/bin/cargo.exe` 1.99.0（host msvc）、
rustc = `stable-x86_64-pc-windows-msvc` 1.99.0（b940084d7）、clippy 0.1.99（b940084d7e）。
**gnu 1.99.0** 的 clippy 也单独跑过绿（同一份源码，1.98.1 的 `missing_const_for_thread_local` 假阳性不触发）；
workspace test 因 D: 满盘从 gnu 改 msvc 1.99.0 执行（跨宿主未混用同一次构建）。身份见
`E:/UserTemp/opc/dbsrv-fetch-promotion/toolchain.txt` / `toolchain-msvc.txt`。

| 门 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | rc=0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | rc=0（msvc 1.99.0；gnu 1.99.0 亦绿） |
| `cargo test --workspace -j 2 --no-fail-fast` | **rc=0，170 段：5412 passed / 0 failed / 384 ignored** |
| `cargo test -p game-svr --lib` | 2911 passed / 0 failed / 251 ignored |
| `cargo test -p game-svr --test relay` | 19 passed / 0 failed（含 4 个进世界用例） |
| `cargo run -p msgcodegen -- --check` | rc=0（604 条常量） |
| `docs_anchor_gate.py --prose --base c87b38ce3` | GREEN（检查 0：新增行无 path:line 锚） |
| `whitelist_anchor_gate.py check` | ALL PASS（740 锚） |
| `t_reservation_gate.py check` | GREEN（323 行，max T-340） |

> 工具门全量归总监合并门，本卡不跑（总监裁定）。

## 6. 不做 / 边界

- 不改客户端协议/帧；不借本卡改其他模块；
- 不修 oracle 的双出队/泄漏缺陷（只登记、不复制以达吞吐目标）；
- 限速/超速等在其它卡。

## 7. 残留物清单

- worktree `.worktrees/fetch-01`：**保留**（一个 worktree 一个身份；不删）。
- 构建缓存 `D:/cargo-target/fetch-01`：本线私有 target（共享 target 会跨 worktree 混用产物）；
  窗口复跑可复用，不在仓库内。
- 证据目录 `E:/UserTemp/opc/dbsrv-fetch-promotion/`（测试日志、牙/变异记录、head 记录）。
- 未起任何服务/客户端/假人/代理进程；未占用 15000/17000/17100/17200/17600。
- `git status` 干净（交付时）；`git diff --stat c87b38ce3 -- src/ sql/` 为空。

## 8. 判别实验：`MIR2_FETCH_READ_TRACE`（G 窗归因后新增，默认关）

G 窗（2026-12-10，wG-02 arm-A，rev 7b486721a）capacity 臂 in_world=124：DB 侧 p50=1ms 处理完
1000 条取档应答，但 game 侧只以恒定 ≈10.65 帧/s 摄取（间隔 p50=89ms、无 tick 成簇）。现有日志
不能区分两种解释——（a）socket 当时无数据（对端慢）；（b）数据早已在 socket，读任务被**调度**
推迟。归因报告：`E:/UserFleet/evidence-windowG-churn-20261210/ANALYSIS-in_world124.md`。

本开关给 `run_db_link` 的 drain 任务加**读侧轨迹**（只观测，不改读语义）：

| 开关 | 行为 |
| --- | --- |
| 未设 / `0` / 其它非法值 | **关**（fail-closed）：读路径与旧版逐调用一致（只有 `read().await`，无 `try_read`、无额外时钟读） |
| `1` / `true` / `on` / `yes`（大小写不敏感、去空白） | 开：先 `try_read` 判「数据是否已就绪」，不就绪才 `await` |

打开后每次读到字节出一行 `FRT_READ`，每次「无就绪数据、进入等待」出一行 `FRT_WAIT`（`DBG`）：

```
FRT_READ conn=1 seq=N t=<ms> tick=<world tick> bytes=<n> qids=<q1,q2|-> wait_ms=<尝试→返回> gap_ms=<距上次数据> ready=<0|1> idle_waits=<n>
FRT_WAIT conn=1 t=<ms> tick=<world tick> idle_waits=<n>
```

判别口径（分层证据，供离线分类；**不要**用 ready 占比做硬判据——G 窗尾部 200 读 ready 仅 45%，但当时是生产端节拍）：

- **ready 读**（`wait_ms<=1`）出现大间隔 ⇒ **调度节流**（`SchedulerPaced`）：数据在 socket 里等读任务；
- **非 ready 读**的正间隔**中位** ∈ [20ms, 2s) ⇒ **生产端节拍**（`ProducerPaced`）：读任务一直停在 await 上，数据按对端节拍到达；
- 非 ready 正间隔中位 ≥ 2s ⇒ **socket 真停/超长空窗**（`SocketEmpty`）；
- 同 tick 一把多帧、`gap_ms=0` ⇒ **一口气排空**（`DrainedInBurst`）。

每读满 200 条另出一行 `FRT_STATS`（分层统计 + 结论）：

```
FRT_STATS conn=1 seq=200 n=200 ready_n=.. nonready_n=.. ready_gap_p50=.. ready_gap_max=.. nonready_gap_p50=.. nonready_gap_max=.. verdict=<ProducerPaced|SchedulerPaced|SocketEmpty|DrainedInBurst|Inconclusive>
```

单测牙（`telemetry.rs`，合成队列驱动，不依赖网络/真机）：10 帧无 sleep ⇒ 全落同一 tick、
`DrainedInBurst`；94ms 间隔且 `wait=0` ⇒ `SchedulerPaced`；每帧都要等 5s ⇒ `SocketEmpty`；
G 窗画像（3 块/应答、首块 wait≈90ms）与非 ready 过半窗（ready 45%、非 ready 中位 88ms、含 146s 极值）
⇒ `ProducerPaced`；`FRT_STATS` 每 200 条一次、取走即清；四态两两可分；默认关 ⇒ 零输出；样本 <8 ⇒ `Inconclusive`。
接线保鲜（`lib.rs`）：world 序号只在单一 tick 源后写；`try_read` 唯一且只在 `trace_on` 分支内；
`FRT_READ`/`FRT_WAIT`/`FRT_STATS` 前缀原位且不得冒充 `ENTRY_TELEMETRY`；`FRT_STATS` 由 drain 任务在
`on_read` 之后输出（`trace.take_stats()`）。

### 8.x G 窗实测（wG-03 arm-A，rev b28f99515）与修复走向

- 147s「零 FRT」段 = drain 停在一次 `rd.read().await`、链路零字节（首个新字节=存档应答 qid 1001；存档请求 146s 后才发出），非停摆；
- 85–90ms 节拍在生产端（db-srv 6000 面每连接串行 × 单请求 ≈90ms），game 读任务事件驱动、跟得上（ready 读 2000 条中 gap>20ms 为 0）；
- 根因：`mir2_test_db_r` 三张物品表缺 `PlayerId` 索引（111,581/394,932/429,286 行，EXPLAIN `type=ALL`）；应用 `sql/migrations/D-20261117-playerid-indexes.sql` 后 EXPLAIN 变 `type=ref`（证据 `E:/UserFleet/evidence-db-index-20261210/`）；
- 分析全文 `E:/UserFleet/evidence-windowG-churn-20261210/ANALYSIS-read-pacing.md`；分类口径与 `FRT_STATS` 的改动由 follow-up 卡 `openmir2-fetch-read-pacing-followups` 承载。

> 本开关只用于归因/回归窗口；容量重跑保留 `MIR2_FETCH_READ_TRACE=1` 即可用同一臂验证修复效果。drain/预算/10s 门不在本卡改动范围。
