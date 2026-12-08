# 负载敏感墙钟判据点名清单（2026-12-08，2026-12-09 增补 #20）

卡：`openmir2-hygiene-wallclock-flaky-under-load`（L）。范围：Rust 测试断言、工具/装置里的
**墙钟判据与紧超时**——机器忙碌（并行门禁、多测例并发）时墙钟被调度/争用拉长，与被测语义无关。

## 整改标准（卡面）

1. **判据只认 rc / 结构化信号**：帧、计数、校验和、进度事件、`ok==true`、文件出现/消失。
2. **墙钟只作兜底**，且紧值必须 **≥2× 本机实测**（写明实测来源/日期）。
3. 无法去墙钟的：**quarantine**（`#[ignore]` + 理由 + 复核条件），或改成「超时只报 NEED 不报 FAIL」。
4. 不许把裸紧值原样留着。

本清单的实测依据（在案唯一的长步骤实测）：D1/D9 场景正常跑 **121.2s** 一度被 120s 墙 kill
（总监 2026-12-07 登记）⇒ 长步骤兜底取 **240s**（≥2×）；毫秒级判据的兜底取额定值的
20–66×（见各行）。未另行实测的点位按「等就绪/等进度」登记，写明复核条件。另有本机实测：关闭端口的
ECONNREFUSED 上报 ~2.07s（HIPS/WFP），产品扩展观察 2.5s 只剩 ~0.4s 余量（见 #20）。

## 复跑命令

```sh
# ① 断言式墙钟上界（已有只读扫描器；卡 openmir2-wallclock-upperbound-scan）
python -I tools/hygiene/wallclock_scan.py --repo .

# ② 超时/deadline 类点位（本卡新增口径；只列候选，语义逐条人判）
git grep -n -E 'timeout *= *[0-9]+|TimeoutSec|deadline|ready_timeout_s|recv_timeout' \
  -- tools mir2-rs/bins 'mir2-rs/**/tests/*.rs' | grep -v '/target/'
```

## 点名清单

| # | 位置 | 现状（整改前） | 为何负载敏感 | 整改 | 状态 |
|---|---|---|---|---|---|
| 1 | `mir2-rs/bins/game-svr/src/lib.rs`<br>`a43d_exec_cpu_tests::busy_fixture_has_cpu_close_to_wall` | 断言 `cpu + 20_000 >= wall`（把 wall 当 CPU 基准） | 重载下 wall=74.0ms、cpu=46.9ms ⇒ 假红（本卡实例）；**抢占期间忙等不跑 ⇒ 单改断言仍有残余负载敏感** | 两道：① 夹具忙等改**按线程 CPU 预算**（`spin_cpu_us`，负载只拉长 wall、不缩水 cpu）；② 判据改 CPU 下界 `cpu >= 30_000`（额定 60ms 的一半，高出睡眠夹具一格）；`wall >= 55_000` 是下界，保留 | **已改** |
| 2 | `mir2-rs/bins/game-gate/tests/relay.rs`<br>`gm_checkclient_is_sent_every_keepalive_period` | 心跳间隔上界 `gap <= 2s`（额定 150ms） | 调度停顿秒级 ⇒ 假红 | 上界放宽到 10s（额定 66×，仅兜底）；下界 140ms 与「每周期收帧」不动 | **已改** |
| 3 | `mir2-rs/bins/game-gate/tests/relay.rs`<br>`idle_session_without_traffic_is_closed_after_timeout` | 读超时 3s + `elapsed <= 2s`（额定 ~500ms） | 同上 | 读超时 3s→30s（兜底），上界 2s→10s（20×）；判据=读到 EOF + 下界 380ms | **已改** |
| 4 | `mir2-rs/bins/game-gate/tests/relay.rs`<br>`first_at <= 30s` | 收首帧耗时的**上界** | 纯墙钟上界，无结构语义 | **删除**（下界 1900ms 与帧到达本身已足够） | **已删** |
| 5 | `mir2-rs/bins/mir2-mcp/tests/conf_lock_e2e.rs` | 锁文件出现/消失等待 5–10s；自愈写入 `elapsed < 2500ms` 断言 | 子进程启动/杀软扫描在负载下变慢 | 等待 10s→30s；2500ms 断言改为 **WARN**（判据=`ok==true` 且无超时错误路径） | **已改** |
| 6 | `mir2-rs/bins/mir2-mcp/src/server.rs`（F3 活锁测例） | 等 N 个会话启动 10s；`gm_latency < 1s` | 线程启动停顿 + 毫秒级判据 | 等进度 10s→60s；延迟阈值 1s→3s（基线 ms 的 ≥2×，仍远低于被 5s 队列饿住的签名） | **已改** |
| 7 | `mir2-rs/bins/res-svr/tests/res_svr_e2e.rs`<br>`idle_connection_times_out_and_releases_slot` | `request()` 的 `read_to_end` 遇 `Os 10053 ConnectionAborted` 直接 panic | 并行批次 3a 实测红；隔离 `--exact` 绿（opc-b9 登记） | 新增 `try_request`/`request_tolerant`：**只在传输层错误**上重试（20×100ms），HTTP 状态判据不被掩盖；仅该测例使用 | **已改** |
| 8 | `mir2-rs/bins/game-svr/tests/relay.rs`（`try_output_bounded` 测例） | 3s 上界 kill + `elapsed < 15s` | 15s = 3s 的 5×，是兜底而非紧值 | 保留（≥2×）；复核条件：出现 15s 超时则按实测抬 | 保留 |
| 9 | `mir2-rs/bins/mir2-mcp/tests/conf_lock_e2e.rs`（会话启动 60s）/ `mcp_e2e.rs`（30s） | 等子进程推进 | 兜底量级（正常 ms），已 ≥2× | 保留 | 保留 |
| 10 | `tools/conformance/card_window.py` | 21 处 `timeout=120` + 1 处 `timeout = 120`（子进程/MySQL/Magic/库存/存档等默认值） | 长步骤（D1 121.2s）会被 120s 墙 kill | 收敛为常量 `SUBPROCESS_TIMEOUT_S = 240`（≥2× 121.2s，来源/日期写在常量注释） | **已改** |
| 11 | `tools/conformance/card_window.py` `ready_timeout_s: 120`（`window-layout`/`alt` 默认 + 6 个 profile json） | 等栈就绪（端口监听 + 暖 45s 后） | 是**等就绪**兜底，不是通过判据；失败=栈没起来（结构化错误点名 missing 端口） | 保留 120s；复核条件：窗口日志出现「端口未监听」且栈实际已起 ⇒ 按实测抬（保持 ≥2×） | 保留 |
| 12 | `tools/conformance/card_window.py` selftest 夹具 `ready_timeout_s: 0.8` / `0.1` | 负例：**必须**超时 | 故意取极小值验超时路径，与负载无关 | 保留 | 保留 |
| 13 | `tools/window/invoke-bounded.ps1` `-TimeoutSec` 默认 120 | 有界运行的硬超时（超时杀进程树，rc=124） | 长步骤 121.2s 被 120s 杀（D1/D9 实例） | 默认 120→**300**（≥2×），文档注明「只作兜底」 | **已改** |
| 14 | `tools/botload/load_report.py` selftest 子进程 `timeout=120` | 跑 `summarize` 处理合成小文件 | 实测 <1s；120s = 两个数量级余量 | 保留 | 保留 |
| 15 | `tools/window/preflight_private_stack.py` `-CheckPinsOnly` `timeout=90` | 冒烟 PowerShell 自证 | 正常 ~5s；90s = 18× | 保留 | 保留 |
| 16 | `mir2-rs/bins/game-svr/tests/clock_inject.rs` `NO_DB_SLACK = 1s` | 注入时钟的偏移量 | **合成时钟**，不是墙钟（同输入同结果） | 保留 | 非墙钟 |
| 17 | `tools/hygiene/wallclock_scan.py` 上界候选 3 条 | `delay_before_ms <= 1000`（plan 配置值）/ `interval_ms < 450`（参数校验）/ `actual_ms < 5000`（pump 计数判据之后的**兜底**） | 前两条不是墙钟；第三条 5s 是额定 300ms 的 16× | 保留（详见 2026-10-27 清点） | 非墙钟/兜底 |
| 18 | e6 的 D1 90s 墙、d9 driver 120s 墙 | 车道自有测试驱动 | 同上（121.2s 被 kill） | **不在本仓树内**（车道脚本）；共享工具已抬到 240/300，车道驱动按 ≥2× 实测自查 | 车道侧跟进 |
| 19 | `tools/botload/load_gate.ps1` `-MaxRunSec 10800` / `-RampTimeoutSec 600` / `run_bots.ps1 -TimeoutSec 900` | 窗口装置的环境级上界（到点正常停栈并记 `BOTGUARD_BOUND`） | 这是**窗口预算**，不是被测语义判据；到点有结构化收尾 | 保留 | 装置预算 |
| 20 | `mir2-rs/bins/game-svr/tests/clock_inject.rs`<br>`refused_db_probe_fails_fast_and_skips_four_tables` | 断言「关闭端口 ⇒ 窗内必得 refused ⇒ 四表逐条跳过」 | 产品探活是**墙钟观察窗**（fast 1s / confirm 2.5s）；本机 refused 上报 ~2.07s，只剩 ~0.4s 余量；并行满载时结论晚于窗口 ⇒ 产品如实报「未知」⇒ 四表各试 4s ⇒ 断言红（opc-b9 批次 3b 实例） | 对**明确未知态**做整场景有界重试（≤5 轮；判据仍是日志三态 + SLA，不放宽）；变异（confirm 2500→200）5 轮全未知 ⇒ 红（非空转）；产品侧根治（refused 立即定性 / IP 字面量不走 getaddrinfo）属产品行为变更，另卡裁定 | **已改** |

## quarantine 决策

**本卡没有新增 `#[ignore]`**：所有「上界」都改成了**兜底值**（≥2× 实测或额定值的 16–66×），
结构信号仍在（EOF/帧/端口/`ok==true`/rc）。这样负载下不假红，且真回归（事件不发生、栈不起、
心跳机制失效）仍会红——比 `#[ignore]` 保留更多检测力。若将来某条兜底仍假红：
先按该测例实测**再乘 2**；无法获稳定实测的，改「超时只报 NEED」或 quarantine 并在此表登记。

## 扫不到 / 故意不扫的形态

1. **等待输入**（`timeout=` 参数、`recv_timeout`、`wait_ready`）本身不是断言——本清单按
   「是否作为通过/失败判据」逐条人判，不按出现即列。
2. **数据时间戳比较**（`t_wall_ms` 单调性/窗口）比的是数据里的时间，与负载无关（2026-10-27 清点已核）。
3. **合成时钟**（`make_clock()` 注入）计时不算墙钟。
4. **skipped 形态**：跨进程脚本里 `timeout` 命令（`run_batch.sh` 外层 `--timeout-sec`）是**窗口总预算**，
   到点终止并留日志，不判被测语义。

## 维护约定

- 新增「耗时 < 阈值」或紧 timeout 前，先跑上面的①；判成上界的必须证明不是墙钟，或写成兜底（≥2× 实测）。
- 新增/调整兜底值时，把**实测来源与日期**写进紧邻注释（本卡已在各处照此写）。
