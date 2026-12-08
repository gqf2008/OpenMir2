# 多线按线均衡路由与按线观测（卡 openmir2-gateway-throughput-pipeline 方案 S）

版本：v1.0（2026-12-08）。作者：openmir2-cd（worktree `.worktrees/gateway-throughput`，
分支 `card/gateway-throughput-pipeline`，基线 master `118c09048`）。
总监裁定（2026-12-08 夜，跨会话消息）：**点名方案 S（分线）**；条件 = 多线按线均衡路由 +
按线观测、默认行为不变、零协议偏离、不做 ack 序号/不做流水线；P（流水线）维持 `ae611002` 暂缓等 W-D。

## 1. 行为（默认单线不变，多线按线分配）

| 部署 | 行为 | 与改动前的关系 |
| --- | --- | --- |
| `ServerInfo.txt` 每条路由 1 个端口（现网 17600） | 恒取第 0 条；**连 round-robin 游标都不读不写** | 返回值、帧字节、内部状态都逐字节一致 |
| 同一路由多端口（`GateCount > 1`） | 每次成功 `CM_SELCHR` 回 `SM_STARTPLAY` 时按线 round-robin：`0,1,..,N-1,0,..` | 旧行为是 `pick % GateCount` 随机；本次默认改均衡 |
| `MIR2_GATE_ROUTE_POLICY=random` | 回到旧的 `pick % GateCount` 随机抽取 | 回滚/AB 通道；不动游标 |

- **不改客户端协议**：只改「选哪一条 game-gate 端点写进 `SM_STARTPLAY` 路由体」；帧布局、`EDCode`、
  端口/地图偏移拼接全部不动。
- **会话粘性天然成立**：客户端拿到端点后直连该端点；gate 的 `ServiceId`（端点下标）随认证串下发，
  game-svr 以它为 `GateIdx` ⇒ 该会话的后续下行固定走同一线，不存在中途换线。
- **不是 least-loaded**：DBSrv 只做登录期分配，看不到各 gate 线的在线数（跨进程负载反馈不在本卡
  范围内）；round-robin 在会话随机离开时仍保持长期均衡（A4 窗口按线实测再评估）。DBSrv 重启后
  游标归零，重启洪峰从 0 号线开始——A4 需按线观测分配形态。
- 抽取函数 `pick()` 的调用形态未改（仍在调用点求值），因此没有任何跨模块 RNG 语义变化。

## 2. 实现点（按符号索引，避免行号漂移）

| 位置 | 内容 |
| --- | --- |
| `mir2-rs/bins/db-srv/src/route.rs` | 新增 `RoutePolicy { Balanced(缺省), Random }` + `RoutePolicy::from_env/text`；`Share` 增 `policy` 与 `route_cursors: Vec<AtomicUsize>`；`Share::load` 一次读定策略并建游标；`Share::gate_route` 分三种分支（0 条 / 1 条 / 多线按策略） |
| `mir2-rs/bins/db-srv/src/lib.rs` | 启动日志新增一行「网关路由策略：按线均衡(rr)（GateCount>1 时按线分配；单线恒第 0 条）」 |
| `mir2-rs/bins/db-srv/src/testsupport.rs` | 测试夹具 `Share` 字面量补 `policy`/`route_cursors`（单线，Balanced） |
| `mir2-rs/bins/game-gate/src/lib.rs` | 新增 `endpoint_started_line(addr, port, service_id)`；端点启动行改为「游戏网关[ip:port]已启动（线号 N）...」——端点端口 ↔ `ServiceId` 的人工对照点 |
| `mir2-rs/bins/game-svr/src/lib.rs` | `RegisterGate` 日志由 DBG 升为 INF：「sim: 登记网关线号 N 的命令通道（在册 M 条）」 |
| `mir2-rs/bins/game-svr/src/gate_backpressure.rs` | 新增按线独立性用例（两线计数互不串扰、JSON 行携带自己的 `gate`） |

## 3. 按线观测映射（已有能力 + 本次接线）

| 观测面 | 字段/文本 | 线号来源 |
| --- | --- | --- |
| NDJSON（`MIR2_GATE_STATS_OUT`） | 每行 `"gate":N`，含 `queued_frames` / `flushed_frames` / `drop_noncritical_frames`（及 reject/degrade/close/overflow 等） | game-gate 端点下标 = `ServiceId` = game-svr `GateIdx` |
| 周期汇总（默认开） | `event=gate_backpressure_summary gate=N ...` | 同上 |
| 入队/丢弃/溢出日志 | `event=gate_frame_queued|gate_frame_drop|gate_frame_overflow gate=N ...` | 同上 |
| 断线终值 | `event=drain_stopped ... gate=N` + 终值汇总（有事件才落） | 同上 |
| 端点上电 | `游戏网关[ip:port]已启动（线号 N）...` | 端点循环下标 |
| 线登记 | `sim: 登记网关线号 N 的命令通道（在册 M 条）` | 认证串 `ServiceId` |
| 路由策略 | DBSrv 启动行「网关路由策略：…」 | DBSrv 环境变量 |

> 口径：`GateCount>1` 且网关为**一个进程多端点**时，线号 0..N-1 与端点一一对应（`Conf\ConfigManager.cs:18`
> 的 `GateList[i].ServiceId = i`）。**N 个单端点进程**仍会全部登记为 0 号线（既有约束，不在本卡修）。

## 3.5 写集说明（给评审/总监）

登录期「选哪条 game-gate 端点」的决策点在 **DBSrv**（`select_chr` 的 `SM_STARTPLAY` 路由体），
而卡面 `write_set` 只列了 `bins/game-svr`、`bins/game-gate`、`tests/parity/whitelist.md`、`docs/`。
本次实现因此**触碰了 `bins/db-srv/src/{route,lib,testsupport}.rs`**——这是方案 S 的真实落点
（game-svr 的 `get_multi_server_addr_port` 只服务跨服换线，不是普通登录）。请评审把 `bins/db-srv`
纳入审查范围；卡面 `write_set` 由总监决定是否补一行。

## 4. 牙（构造级，红/绿证据见回执）

| # | 牙 | 断言 | 变异应红（M） |
| --- | --- | --- | --- |
| ① | `single_line_route_is_unchanged_and_cursor_untouched` | 单线 5 次分配全部 `(ip, 7200)`，且游标保持 0 | M2：单线分支也推进游标 |
| ② | `multi_line_route_round_robins` | 三线六次分配 = `[7200,7300,7400,7200,7300,7400]`，游标 = 6 | M1：Balanced 分支改回 `pick % n` |
| ③ | `random_policy_keeps_old_pick_semantics` | `random` 下按 `pick % n`（4→7300、7→7300、2→7400），不动游标 | M3：Random 分支写成 `fetch_add` |
| ④ | `per_line_counters_are_independent` | 0/1 两线 JSON 各带 `"gate":0/1`，`queued/flushed/dropped` 互不串扰 | M4：`DropStats::new` 忽略 `gate` 参数 |
| ⑤ | `endpoint_started_line_carries_service_id` | 启动行含 `游戏网关[127.0.0.1:17602]已启动` 与 `线号 2` | M5：去掉线号段 |

## 5. 默认等价声明（给评审）

- 单线部署（现网）下：`gate_route` 的返回值、`SM_STARTPLAY` 帧字节、`pick()` 调用形态、内部游标状态
  全部与改动前一致；新增日志各一行（DBSrv 启动、game-gate 每端点、game-svr 每线登记）。
- 多线部署下：唯一行为变化 = 分配策略由随机变 round-robin（可用 `MIR2_GATE_ROUTE_POLICY=random` 回退）。
  **无协议帧变化、无 RNG 流变化、无丢弃/队列语义变化。**

## 6. 剩余验收（A4 窗口项，本批不跑）

- 装置：`ServerInfo.txt` 列 N 个端点（同一 game-gate 进程，N≤20 槽位），500/1000 档各一轮；
  对照 `MIR2_GATE_ROUTE_POLICY=random` 一轮（同装置）。
- 判据：每线会话数分布（round-robin 期望 N 等分；报告实际方差）；每线 `gate_stats` 行存在且
  `overflow` 不高于单线基线；`world_ok`/`tick p50/p90/p99`/`drop_pct` 按既有窗口口径同报；
  **禁止**用采样器或计数器替代 TSV/NDJSON 快照。
- 已知偏差：round-robin 不感知在线负载；DBSrv 重启后游标归零；单端点多进程仍全登记 0 号线。
- **端口间距**：`SM_STARTPLAY` 的路由体是 `port + map_index`（C# 原样），多线时相邻端口必须
  间隔大于最大 `map_index`，否则某线的「端口+偏移」会与另一线重合（现有部署 `MapFile` 为空 ⇒
  `map_index=0`，不触发；A4 若启用 MapFile 需先核对）。

## 7. 关联

- 卡：`openmir2-gateway-throughput-pipeline`（issue `060401d3`；`ae611002` 暂缓 P；本批 S）。
- 既有口径：`docs/gateway-multiline-sharding-20261115.md`（N=1/N=2/N=4 实验与「线数 ≠ 并发」教训）、
  `docs/gateway-throughput-pipeline-readiness-20261208.md`（本卡 A1 对比与 W-C 旁证）。
- 相邻卡：A+B 队列（T-281/D-20）、关键性/合并（`openmir2-gateway-frame-criticality-queue`、
  `openmir2-gate-noncritical-flood`）。
