# fetch 读侧节拍 follow-up：三态分类口径 + 窗口预检索引门（卡 `openmir2-fetch-read-pacing-followups`）

- 来源：opc-b9 2026-12-10 裁决（read-pacing 分析受理第 2 项，A0 单开小卡）。
- 依据：`E:/UserFleet/evidence-windowG-churn-20261210/ANALYSIS-read-pacing.md`（wG-03 arm-A，rev `b28f99515`）；
  1d 复核三处收紧（存档非严格串行、147s 段 ENTRY_TELEMETRY 开区间 1493、尾部 200 读 ready 占比 45%）。
- 在案事实：85–90ms 节拍在生产端（db-srv 6000 面每连接串行 × 单请求 ≈90ms）；根因是 `mir2_test_db_r`
  三张物品表缺 `PlayerId` 索引（111,581 / 394,932 / 429,286 行，EXPLAIN `type=ALL`），已应用
  `sql/migrations/D-20261117-playerid-indexes.sql`，EXPLAIN 转 `type=ref`（证据 `E:/UserFleet/evidence-db-index-20261210/`）。

## 1. 分类口径（`telemetry.rs`）

`classify_read_pacing` 只吃 `(gap_ms, wait_ms)` 样本，按层判：

| 结论 | 判据 |
| --- | --- |
| `SchedulerPaced` | **ready 读**（`wait_ms<=READY_WAIT_MS`）中存在 `gap>=PACED_GAP_MS`，且这类「迟到的 ready 读」占 ready 样本 ≥1/10（避免毛刺翻面） |
| `ProducerPaced`（新增） | 无上述情形，且**非 ready 读**的正间隔中位 ∈ `[PACED_GAP_MS, STALL_GAP_MS)`（`STALL_GAP_MS=2000ms`） |
| `SocketEmpty` | 非 ready 读的正间隔中位 ≥ `STALL_GAP_MS`（链路真停/超长空窗） |
| `DrainedInBurst` | 无大间隔（同 tick 一口气排空） |
| `Inconclusive` | 样本 <8 |

**不得**用 ready 占比做硬判据（G 窗尾部 200 读 ready 仅 45%，但该窗是生产端节拍）。
`FRT_STATS` 行每满 200 读输出一次：`conn/seq/n/ready_n/nonready_n/ready_gap_p50/ready_gap_max/nonready_gap_p50/nonready_gap_max/verdict`，
由 drain 任务在 `on_read` 之后经 `trace.take_stats()` 输出（`dbclient.rs`），默认关时零输出。

## 2. 窗口预检门（`tools/db/playerid_index_preflight.py`）

窗口起栈前 fail-closed 断言三条索引在位（dump 不含索引，重建库会漏）：

```bash
python -I -B tools/db/playerid_index_preflight.py --db mir2_test_db_r \
    [--mysql <mysql.exe>] [--host 127.0.0.1] [--port 3306] [--user root] [--password ''] \
    [--explain] [--probe-player-id 1] [--conf-file <db-srv conf>] [--json]
```

- 退出码：0 齐（`--explain` 也过）；2 缺索引/未走索引；3 判不了（连接失败、配置抽不到）；4 用法错误。
- `--conf-file`：从配置抽 `database=...` 并与 `--db` 比对（防连错库）；抽不到 ⇒ rc=3。
- `--explain`：`EXPLAIN SELECT * FROM <t> WHERE PlayerId=N` 必须 `key=IX_<t>_PlayerId` 且 `type∈{ref,eq_ref,const,range}`。 解析同时接受**带表头**与**无表头**（`-N` 真实形态：按位置列 cells[3]=type、cells[5]=key）两种 EXPLAIN 输出。
- 自带 `--selftest`（19 项，纯函数 + 假 client，不连库、不联网）。
- **G 包接线（待下次窗口准备时执行一次）**：在窗口 `preflight` 脚本里、起栈之前加一行
  `python -I -B tools/db/playerid_index_preflight.py --db <栈配置库名> --conf-file <db-srv conf> --explain`，
  非零即中止起栈；G 包在仓外，接线改动记在窗口准备日志（本卡只交付工具与命令）。

## 3. 单测牙（`telemetry.rs` / `lib.rs`）

- G 窗画像（3 块/应答：首块 `wait≈90ms`、后两块 ready）⇒ `ProducerPaced`（旧实现给 `SchedulerPaced`，红→绿）。
- 尾部 200 读画像（90 ready / 110 非 ready、非 ready 中位 88ms、含 146743ms 极值）⇒ `ProducerPaced`（旧实现给 `SocketEmpty`，红→绿）。
- 94ms 间隔且 `wait=0` ⇒ `SchedulerPaced`；非 ready 中位 5s ⇒ `SocketEmpty`；同 tick 10 帧 ⇒ `DrainedInBurst`；四态两两可分。
- `FRT_STATS` 第 200 条输出一次、取走即清；默认关零输出；样本 <8 ⇒ `Inconclusive`。
- 接线保鲜（`lib.rs`）：`FRT_STATS` 前缀原位、`trace.take_stats()` 由 drain 任务在 `on_read` 之后调用。

## 4. 验收

五门全绿（fmt / clippy `-D warnings` / `test --workspace` / `msgcodegen --check` / docs_anchor_gate）；
牙红绿原文与变异（至少一臂红：如把 `STALL_GAP_MS` 降到 50 应使 `ProducerPaced` 牙变红）；证据随 head 交付。
