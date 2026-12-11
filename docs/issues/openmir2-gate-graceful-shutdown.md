# openmir2-gate-graceful-shutdown —— game-gate 优雅关服入口（A1–A6）

> 卡：`openmir2-gate-graceful-shutdown`（tier=**R**；分支 `card/gate-graceful-shutdown`）。
> 状态（2026-12-11）：A1/A2/A3/A4/A5 已落地并有牙（已合并 `bd4a0487c`）；**A6 真机信号面
> 已由 W-closeattr-20261211 窗口采证**（空载四臂 + a6manual 非空 `in_flight=1000`，见 §5）。
> 锚约定：本文件只写**符号锚**（函数/常量/日志键名），不写行号——高 churn 文件禁行号锚。

## 0. 问题与结论

改造前 `bins/game-gate/src/lib.rs` 的 `run_inner` 在起完端点后执行
`for t in tasks { let _ = t.await; }`，而 `accept_loop` / `link_loop` / `session_sweep_loop`
都是无限循环、也不看任何关服信号 ⇒ `run_inner` **永不返回**，于是
`run_with_args` 里的关服断言行（`CLOSE_ATTR_ASSERT`）与终值行（`ENTRY_TELEMETRY … (final)`）
在生产上**不可达**：网关只能被强杀，`close_attr` 的关服口径永远拿不到。

本卡补一条关服入口：真实控制台信号（或测试触发文件）到达 ⇒ 三个服务循环各自返回 ⇒
`run_inner` 返回 `Ok(())` ⇒ `run_with_args` 打印关服断言与终值行（各一次）。
**不改会话协议语义**；默认路径（没有信号、没有注入）与改造前等价。

## 1. A1 信号面

`wait_for_shutdown_signal`（`bins/game-gate/src/lib.rs`）与 game-svr 的
`wait_for_shutdown_signal` 同一信号集合（game-svr 未改动）：

| 平台 | 信号/事件 | 说明 |
| --- | --- | --- |
| Windows | `CTRL_C_EVENT` | `tokio::signal::ctrl_c()` |
| Windows | `CTRL_BREAK_EVENT` | `tokio::signal::windows::ctrl_break()`（卡面点名） |
| Windows | `CTRL_CLOSE_EVENT` | 关控制台窗口 |
| Windows | `CTRL_SHUTDOWN_EVENT` | 注销/关机 |
| Unix | `SIGINT` / `SIGTERM` | Ctrl+C / `kill` |
| 其它 | — | 永远 pending（「平台不支持」不当成关服） |

**注册失败 ≠ 收到信号**：tokio 的信号流在注册失败时以 `Err` 就绪（例如没有控制台）。
`ctrl_c_or_pending` 把注册失败落成 pending（照 game-svr「注册失败只等 Ctrl+C」的口径），
避免无控制台的子进程一启动就把「注册失败」误当成关服信号而立刻退出——这是默认路径
零变化的关键细节。

`CTRL_BREAK` 的真实投递（控制台组、跨进程）属于 A6 真机项，见 §5。

## 2. A2 关服语义（权威口径）

**先停接受新连接、停掉后台循环；不排空在飞会话。** 逐条：

1. `run_inner` 在全部端点就绪后 `select!`：真实信号或测试触发文件，任一到达即进入关服；
   两者都无 ⇒ 永远 pending（默认路径与改造前一致）。
2. 进入关服后先打一行归因（见 §3），再向 `watch<bool>` 广播 `true`；
   `accept_loop` 在 `listener.accept()` 与 `shutdown.changed()` 之间 `select!`，看到关服即
   `return Ok(())`——**立刻停止接受新连接**；`link_loop`（链路监督/心跳/重连）与
   `session_sweep_loop`（空闲清理）同样在 `watch` 上返回。
3. `run_inner` 依次 `await` 这些任务（它们现在都会返回），随后 `Ok(())`。
   `client_loop` 任务**不做关服收尾**：它们不持有关服广播，随 tokio 运行期销毁而结束，
   等价于进程退出——这就是「不排空」。
4. **在飞会话的 identity 口径**：在飞会话不会走到 `record_close`，所以关服断言的
   `delta_sessions = 已登记会话数 − Σ 各原因` 等于**触发时点的在飞数**。这是
   **预期口径，不是违例**；差值必须显式可见，不允许静默：

   ```
   CLOSE_ATTR_SHUTDOWN trigger=<signal|test-hook> in_flight=<registered-close_total> \
     registered=<n> close_total=<m> note=in_flight_not_drained
   ```

   该行在 shutdown 广播**之前**取快照：`in_flight` 快照先于广播，`CLOSE_ATTR_ASSERT` 的
   差值在极端情况下可能**等于或略大于**快照（快照后才登记且仍未被记账的会话）；出现
   `CLOSE_ATTR_ASSERT_MISMATCH` 时按 `CLOSE_ATTR_SHUTDOWN` 的在飞数逐一解释。
5. C# oracle 的 GameGate **没有**关服收尾流程（进程被杀即结束），故本路径不引入任何
   oracle 侧行为对照点，也不改 `GM_OPEN`/`GM_CLOSE`/会话表等协议语义。

## 3. A3/A4 牙（进程级，`bins/game-gate/tests/relay.rs`）

注入方式：`MIR2_GAME_GATE_SHUTDOWN_TRIGGER_FILE`（**测试钩子**，生产不设）——网关每 50ms
轮询该路径，文件出现即走**与真实信号同一条**关服路径。用结构化事件而不是「延时 N 毫秒」：
并行门禁下的墙钟饥饿不会把「还没到点」误判成「关服没生效」（`openmir2-hygiene-wallclock-flaky-under-load` 的教训）。

| 用例 | 判据 |
| --- | --- |
| `graceful_shutdown_returns_and_prints_assert_and_final_once`（A3 + A4 空载臂） | 子进程**自行退出**、码 0；`CLOSE_ATTR_ASSERT` 恰好 1 次；` (final)` 恰好 1 次；`CLOSE_ATTR_SHUTDOWN … in_flight=0`；`identity=ok`；无 `CLOSE_ATTR_ASSERT_MISMATCH` |
| `graceful_shutdown_with_in_flight_session_is_attributed`（A4 在飞臂） | 以服务端收到 `GM_OPEN` 为「会话已登记」同步点（`client_loop` 先 `note_session_registered` 后发 `GM_OPEN`），客户端 socket 保持打开；关服后 `CLOSE_ATTR_SHUTDOWN … in_flight=1`、断言 `delta_sessions=1`、`CLOSE_ATTR_ASSERT_MISMATCH` 在场 |

变异证据（2026-12-11，`cargo test -p game-gate --test relay graceful_shutdown`）：

| 变异 | 改动 | 结果 |
| --- | --- | --- |
| M1 | 删除关服入口（不 `select` 信号/触发文件、不广播，恢复改造前永等） | **2/2 红**，`wait_exit` 15s 超时 `网关子进程未在 15s 内自行退出（关服路径未生效）⇒ fail-closed`，rc=101 |
| M2 | `accept_loop` 不看关服广播（其余循环仍退出） | **2/2 红**，同上 15s 超时（证明 watch 接线本身在判据里） |
| M3 | 删除 `CLOSE_ATTR_SHUTDOWN` 归因行 | **2/2 红**（0.15s，日志断言；差值只剩 WRN 即「不显式归因」） |

恢复后绿：`2 passed; 0 failed; 29 filtered out`，rc=0。

## 4. 默认路径零变化

无信号、无 `MIR2_GAME_GATE_SHUTDOWN_TRIGGER_FILE` 时：`select!` 两支都是 pending；
`accept_loop` 的 `select!` 中 `shutdown.changed()` 永远 pending，`listener.accept()` 分支
与改造前的 `listener.accept().await` 等价；`link_loop`/`session_sweep_loop` 的新增分支同理。
`watch::channel(false)` 与 clone 均无副作用。A5 的 workspace 全绿即包含既有 31 条 relay 用例
（会话/槽位/中继/GM_CLOSE/空闲清理等）全部照旧通过。

## 5. A6 真机证据（W-closeattr-20261211，已采证）

证据根：`E:/UserFleet/evidence-W-closeattr-20261211/`；报告
`REPORT-W-closeattr-20261211.md`（sha256 `63f18c7453ca79b4…`）。受测件 pin `bd4a0487c`
（含本卡全部提交）。四行判据：`收到关服信号（signal）` / `CLOSE_ATTR_SHUTDOWN` /
`CLOSE_ATTR_ASSERT` / `(final)` **各恰 1 次**、`gate exit=0x0`。

| 臂 | 场景 | 结果 |
| --- | --- | --- |
| r1 / r2 / r3 | 1000 假人，正常停栈 | 四行各 1、`in_flight=0`、`identity=ok`、exit 0x0 |
| hp4k / hp4k-retry | 4000 假人（重跑 8GiB 堆） | gate 侧同上（`in_flight=0`、`identity=ok`、exit 0x0）；hp4k 的 RED 是装置侧 in_world 闸门/假人 OOM，**不是关服断言红** |
| a6manual | 1000 假人在线时停栈（非空分支） | `CLOSE_ATTR_SHUTDOWN trigger=signal in_flight=1000 registered=2000 close_total=1000`；断言行 `delta_sessions=1000 identity=mismatch`；四行各 1、exit 0x0；svr 侧 `在册 1000 / 发起 1000 / 应答 1000 / 超时 false / 耗时 2776ms` + `关服完成` |

- `a6manual` 的 `registered=2000` 来历：前一轮已关 1000（上一轮 load_gate teardown）+ 在飞 1000；
  `delta_sessions=1000 == in_flight`，按 A6 规则记 WARN、**不判红**。
- **A6 判据**：`delta_sessions ≤ in_flight`（mismatch 需按 `CLOSE_ATTR_SHUTDOWN` 在飞数归因；
  该 WRN 属预期，不是失败）。
- 对照（改造前）：同窗口发信号无上述输出、进程不退出（被后续 `-Force` 杀）。

## 6. 已知边界与风险

- 信号注册发生在**所有端点起好之后**（`run_inner` 尾部）：启动期（首连 game-svr、bind 端口）
  若卡住，关服信号不会打断启动；与改造前「进程只能强杀」相比不更差，窗口项里一并观察。
- `in_flight` 是**触发时点快照**，与断言（更晚）存在单会话级竞态窗口：断言差值极端情况下
  可能等于或略大于快照，见 §2 第 4 条；两端都是旁路计数，不参与任何判定分支。
- 本卡不引入排空/宽限期（oracle 无此语义）；若未来窗口证据要求排空，另卡（新口径需改 A2）。
