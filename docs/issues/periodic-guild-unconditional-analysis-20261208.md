# periodic-guild-unconditional 分析：HostPeriodic 每 tick 构建的现状与可降幅上界（机检）

- 卡片：`periodic-guild-unconditional`（walgit 线程，tier R）
- 日期：2026-12-08
- 身份：openmir2-84
- 性质：**只读分析**——不动产品代码、不起栈、不构建、不占窗口；结论待 review
- 基线：master `eba6f5562`（本分支 base）与取证臂 `3ac846e0`（dirty=0）双核对

## 0. 结论摘要

1. 卡片现象**部分成立**：tick 周期块里确实每 tick 无条件构建，但每 tick 的 O(n) 工作**只有 `guild_ban` 快照**；
   `guild_recipients` 返回的是**闭包**（捕获 3 个引用，O(1)、零堆分配、不遍历，非 ZST），"它与 10s 门错配"不构成一项
   可回收的每 tick 计算。详见 §2。
2. 用既有 tickprof 归档（同一臂、同一二进制）回归：`HostPeriodic = 0.298 ms + 2.708 µs × in_world`
   （R²=0.9235，49 窗；斜率 SE 0.114 µs）。稳态 in_world≈3489–3722 时 `HostPeriodic ≈ 9.73–9.91 ms/tick`。
3. 可降幅的**机检上界**（脚本见附录 A，输出见 §3.3）：
   点估计带 `min(b·n, HostPeriodic) = 9.45–9.73 ms/tick`；把斜率 95% 上界代入后，上界为
   **≤ 9.91 ms/tick，即 ≤ 4.96% 的 200ms/tick 预算**（≤5.85% 工作段）。
   这是"HostPeriodic 的全部会话边际项一起消掉"的天花板；`guild_ban` 只是其中一项 ⇒ **实际可回收量必然更小，
   属"待测"，不是"可下结论的 3x 杠杆"**。
4. 建议：不无条件实装；本卡维持 R，进窗口按 §6 清单做 A/B 实测；若实测证明值得做，按 §5 的形态（门内构建、
   门式单源）落地，并把"实际降幅须真机窗口测"写进实现卡的验收。

## 1. 现状（代码事实）

master `eba6f5562` 的 tick 周期块（**符号锚**；该文件属高 churn，本文不引用行号，行号会随批次合并漂移）：

```rust
// G3：10s 门 + GuildManager.Run + 30s CheckSaveGuildFile（SystemProcessor.cs:70-77）。
// 收件人闭包只捕获 &online/&world/ban 快照（C-2：不得捕获 ground_sessions，否则 E0502）。
{
    let guild_ban: std::collections::HashMap<String, bool> = ground_sessions
        .iter()
        .map(|(k, sg)| (k.clone(), sg.guild.ban_guild_chat))
        .collect();
    let guild_rcpt_tick = guild_recipients(&online, &world, &guild_ban);
    let outcome = guild_runtime::step(
        &mut guilds,
        guild_startup_store,
        &enter_cfg.guild_sections,
        &enter_cfg.guild_msg_cfg,
        i32::from(enter_cfg.server_index),
        world.clock_ms as i32,
        &mut guild_run_tick,
        &guild_rcpt_tick,
    );
    send_guild_notices(&outcome.notices, &online, &gates);
}
```

- 门在 `guild_runtime::step` 内部：`if now_tick.wrapping_sub(*run_tick) <= 10_000 { return out; }`——
  严格 `>`（oracle `GetTickCount()-RunTimeTick>10000`）；越过门后 `*run_tick = now_tick`。
- 取证臂 `3ac846e0` 的同一段与 master **逐语句相同**（卡面 exec_point 记 36239–36255，是 `3ac846e0` 的行号；
  master 上该块因后续批次已漂移，故本文按符号定位）。
- `send_guild_notices` 对空 `notices` 是空循环（无帧、无日志、无可观测副作用）；非门控 tick `outcome` 为
  默认值 ⇒ `notices` 空 ⇒ 该调用在非门控 tick 上没有观测面。
- 快照存在的原因（块内注释 C-2）：收件人闭包**不得**捕获 `ground_sessions`，否则与 `on_disconnect` 的
  `&mut ground_sessions` 重叠借用（E0502）——所以 ban 必须在调用点之前快照。

## 2. 卡片前提的校正

卡片 phenomenon 写的是「`guild_ban` = `ground_sessions.iter().map(...).collect()`（O(n) 分配）+
`guild_recipients` 每 tick 无条件构建；`guild_runtime::step` 有 10s gate」。

- `guild_ban`：**成立**。每 tick 对全部 ground sessions 做 `(String clone, bool)` 的映射并建 HashMap：
  O(n) 次字符串克隆 + 哈希插入，n≈3700 时是这段里唯一的重活。
- `guild_recipients`：**不构成每 tick 计算**。它的签名返回 `impl Fn(&str) -> Option<(i32, bool)>`，
  函数体是 `move |name| { ... }`——构造闭包只是捕获 `&online`/`&world`/`ban` 三个引用：
  O(1) 的引用捕获（三个指针大小的闭包值，**非 ZST**）、**零堆分配、不遍历**、不算任何收件人。
  它确实每 tick 被构造，但单次成本在噪声以下；
  真正在门控 tick 才发生的"收件人解析"是 `step` 调闭包时的事，本来就在门内。
- ⇒ 可挪进门内/缓存的每 tick 工作量**只有 `guild_ban` 快照**。§3 的上界按这一项推导，但斜率 b 仍取
  **整段 `HostPeriodic`** 的会话边际——对 `guild_ban` 是刻意放宽的上界（把它当成全部边际成本）。

## 3. 可降幅上界的推导（机检）

### 3.1 模型与不等式

记 n(t) = 窗口 t 的 in_world。把稳态窗口上的 `HostPeriodic` 看作

    HostPeriodic(t) = a + b·n(t) + e(t)

`guild_ban` 每 tick 做 n 次 (String clone + 哈希插入)，成本 c·n。由于 b 是 **HostPeriodic 对会话数的总
边际斜率**（行会快照只是其中一项，castle / depart / mon_gen / IDS 等会话相关项与闭包构造都是非负的其它子项），
必有 c ≤ b。于是可降幅（这项浪费消掉后 `HostPeriodic` 能减多少）的上界是

    UB = min(b · n_steady, HostPeriodic_steady)

b 的不确定性用 95% 上界 `b + 1.96·SE(b)` 代入，且仍与绝对天花板取小，作为 UB95。

**这不是在估 c**，而是在给"无论 c 是多少都不可能超过多少"的机检天花板。要做 c 的点估计，须真机窗口（§6）。

### 3.2 数据与口径（出处、哈希、锚）

| 项 | 值 |
| --- | --- |
| 原日志 | `E:/UserTemp/l25-slice/4k-single-heap8-20261123-0413/game-svr.out.log`，304,443,824 B，sha256 `600447682190e57222d2703bca4fc16c33f741ee994413199a2f4b8d6e5d9c97` |
| 窗口预筛 | 同目录工作副本 `tickprof-windows.txt`，153 行 = 51 窗 × 3 行，sha256 `78fbac51219b2d996693da29a36066a40536cd39e2d83d66116cb8459edb8a4e`；生成式 `grep -E '\[TICKPROF\] 窗口 [0-9]+ tick\|\[TICKPROF\]   HostPeriodic\|工作段合计' game-svr.out.log`（本分析已逐字节 `cmp` 复核为同一文件）；窗口实测 tick 数 ∈ {45,47,48,49,50}（尾部短窗**按实测 tick 数记账**，不按 50 假设） |
| in_world 序列 | `tier-4000/load_stats.ndjson`，sha256 `f3f9e4d47c78f700f0658832d1c62cb784c0d74f9daa5616dacf5e22b27faa33`（与该臂 `artifacts.sha256.json` 登记值一致） |
| 时间锚 | `tier-4000/bots.log` 首行 04:13:34.690（本地=UTC+8）⇒ UTC 20:13:34.690；`uptime_ms` 从该时刻起算；窗口行时间戳为 UTC |
| 二进制/提交 | `mir2-server.exe` sha256 `ec5b7b18ee4e903437dfa8dc94e0461d922a00a2b3077c898ed5f25f9d0b1505`（`stack-start.log` 的 `SERVER_EXE_SHA256`），`rev=3ac846e0… dirty=0` |
| 装载/拓扑 | 4k 单区、单线、420s；末段 in_world 未完全到 4000（末两窗 3704 / 3739） |

口径边界：

- 只代表**该臂、该二进制、该机器**；i32 wrapping tick 时钟；单实例单区。
- 拟合域 = in_world ≥ 100 的窗口（排除开跑前空窗：4 个窗口的 `HostPeriodic ≤ 1 ms`）。
- in_world(t) 按 `load_stats.ndjson` 的 `uptime_ms` 线性插值（与 l25 的 aoi-4k-decompose 同法）。
- 稳态域 A（与卡面 9.90 ms/tick 同口径）= 运行**末 4 个窗口**；稳态域 B（4000 档完全落齐段）=
  in_world ≥ 3700 的**末 2 个窗口**。两域都给，避免"末段近似平台"带来的单点选择偏差。

### 3.3 脚本与逐字输出

脚本全文见附录 A（工作区副本 `E:/UserTemp/periodic-ub-84/ub.py`，sha256
`7dbfce1055872bac9c4a097deb323d205fa9d4262b4de7da06abf7123e29029b`）。

运行（默认参数即 §3.2 的表）：

    python -I -B ub.py tickprof-windows.txt

输出（逐字，`ub-output.json` sha256 `95e17031f27cfefe7fc8b107c540efa9e740b5dda476c7162d41514b3316b56a`）：

```json
{
 "input": {
  "windows_file": "E:/UserTemp/periodic-ub-84/tickprof-windows.txt",
  "stats_file": "E:/UserTemp/l25-slice/4k-single-heap8-20261123-0413/tier-4000/load_stats.ndjson",
  "anchor_utc": "20:13:34.690",
  "windows_total": 51,
  "windows_fit_in_world_ge_100": 49,
  "window_tick_counts": [
   45,
   47,
   48,
   49,
   50
  ]
 },
 "fit": {
  "a_ms": 0.298,
  "b_us_per_session": 2.7083,
  "slope_se_ms_per_session": 0.1137,
  "r2": 0.9235,
  "n_fit": 49,
  "b_95_upper_norm_us_per_session": 2.9311
 },
 "steady_A_final4": {
  "windows": [
   "20:21:29.828",
   "20:21:40.090",
   "20:21:50.432",
   "20:22:00.706"
  ],
  "n_mean": 3488.7,
  "hostperiodic_mean_ms": 9.909,
  "work_mean_ms": 169.645,
  "ub_regression_ms": 9.449,
  "ub_95_ms": 9.909,
  "ub_ms": 9.449,
  "ub_pct_of_work": 5.57,
  "ub_pct_of_200ms_budget": 4.72
 },
 "steady_B_plateau_ge_3700": {
  "windows": [
   "20:21:50.432",
   "20:22:00.706"
  ],
  "n_mean": 3721.5,
  "hostperiodic_mean_ms": 9.729,
  "work_mean_ms": 176.61,
  "ub_regression_ms": 10.079,
  "ub_95_ms": 9.729,
  "ub_ms": 9.729,
  "ub_pct_of_work": 5.51,
  "ub_pct_of_200ms_budget": 4.86
 },
 "n_windows_with_periodic_le_1ms": 4
}
```

### 3.4 读法

- 斜率 b = **2.708 µs/会话**（SE 0.114 µs；95% 上界 2.931 µs），截距 a = 0.298 ms，R² = 0.9235（n=49）。
- 稳态域 A（末 4 窗）：n=3488.7，`HostPeriodic`=9.909 ms/tick（工作段 169.645），
  UB = min(9.449, 9.909) = **9.449 ms/tick**（5.57% 工作段、4.72% 200ms 预算）。
- 稳态域 B（n≥3700 末 2 窗）：n=3721.5，`HostPeriodic`=9.729 ms/tick（工作段 176.61），
  UB = min(10.079, 9.729) = **9.729 ms/tick**（5.51% 工作段、4.86% 预算）。
- 点估计带：**9.45–9.73 ms/tick**（域 A 9.449 / 域 B 9.729）。把斜率 95% 上界代入：域 A 的 UB95 被
  绝对天花板截为 9.909 ms/tick（域 B 为 9.729，受天花板 9.729 截）——**两域不在同一带**，域 A 的
  95% 口径上界 9.909 高于域 B 的点估计。
  保守说法（跨域取大）：**≤ 9.91 ms/tick，即 ≤ 4.96% 的 200ms/tick 预算**（按域 A 工作段 169.645 计为 5.84%）。
- **别把这 9.7ms 读成"`guild_ban` 值 9.7ms"**：它是 `HostPeriodic` 的**全部**会话边际项之和
  （行会快照 + castle/depart/mon_gen/IDS 等会话相关部分 + 闭包构造）。`guild_ban` 只取其中一份，
  单次 (clone, insert) 在 n≈3700 时的真实量级通常远小于 9.7ms——但那属于实测项，不是本推导的结论。

## 4. 解读与优先级

- 这段浪费**整段消掉**的收益上限 <5% tick 预算；`HostPeriodic` 在稳态也只占工作段 ~5.6%。
  这与 `l25-4k-tick-cost-attribution-20261123` 的总结论一致：**没有任何一段存在可断言的"3 倍级"降空间**。
- 因此本卡的正确收口是"**降幅待测**"，不是"实装即得收益"：维持 R（tier_why 已写"降幅须真机窗口测"），
  进窗口按 §6 做 A/B；只有 A/B 证明单位收益值得，才排实现。
- 排期含义：即便做，收益在 5% 以内；应让位于 HostPlayerRun（28.6%）、HostAoiDownlink（27.3%）等大项
  （数值见 l25 归因报告的 SLOW 行样本，不同窗口会有波动）。

## 5. 实现形态（若窗口实测值得做）与语义约束

- **形态 A（推荐，最小改动）**：把 10s 判定提到块前——`let due = now.wrapping_sub(guild_run_tick) > 10_000;`，
  仅在 `due` 时构建 `guild_ban`、调 `step`、`send_guild_notices`。把门算式抽成
  `guild_runtime::due(now, run)` 一个函数，供 `step` 内部与调用方共用，避免两份 `> 10_000` 漂移
  （`step` 内部仍保留同一门，作为唯一权威；调用方只是提前判同一谓词）。
- **形态 B（不选）**：把"按需构建收件人"做成工厂闭包传进 `step`。不选的真实理由是**相对 A 无收益**
  （构建量相同，只是把快照时机后移）**且需改 `step` 的签名**。E0502（见 §1 注释 C-2）的适用范围是
  "共享 helper 长期持有会话表（`ground_sessions`）"这一形态——它与 `on_disconnect` 的 `&mut` 借用重叠；
  tick 块内的**本地闭包**按借用规则本身不触发该冲突。因此 B 的问题不是借用，而是收益/改动面。
- **形态 C（不推荐）**：缓存 ban 快照 + 在 `BanGuildChat` 的每个写点失效——引入新状态与失效遗漏风险；
  除非 §6 实测证明收益远超 5%，否则不值得。
- 三种形态都必须保的**语义不变量**：
  1. 严格 `>` 语义；`*run_tick` 只在越过门后更新为当 tick 时间；
  2. 门控 tick 上 `guild_ban` → `step` → `send_guild_notices` 的相对位置与帧序不变（快照取当 tick 数据）；
  3. 非门控 tick **无可观测副作用**（当前 `outcome` 默认空 ⇒ 无帧、`run_tick` 不动；优化后须仍如此）。
- 实现卡的单测（对应卡片"收口条件"）：
  - 加 test-only 构建计数（如把快照抽成 `fn build_guild_ban(...)`，`#[cfg(test)]` 记账）：连续 <100 次
    非门控 tick 断言 0 次构建；
  - 跨 10s 边界的那一 tick 断言 1 次构建，且内容来自该 tick 的 sessions 快照（改一个 session 的
    `ban_guild_chat` 再越门，断言读到新值）；
  - 同一用例断言门控 tick 产出的 `notices` 与未优化路径一致。

## 6. 窗口项（真机验证，R 级）

本分析**未起栈、未构建、未占窗口**。以下全部留作窗口项：

- [ ] **A/B**：同一 4k 装载，唯一差异是"门内构建"，采 50-tick 块的 `HostPeriodic` 与工作段合计；
      对照 §3.4 的上界（95% 口径 ≤9.91 ms/tick，点估计带 9.45–9.73，实际很可能远小于它）。
- [ ] **帧面**：门控 tick 的行会 104 帧/跨服事件逐字节与基线一致；10s 边界两侧的 tick 时序不变。
- [ ] **500 档 + 4k 档各一次**：验证斜率依赖（500 档预期 b·500 ≈ 1.35 ms 的天花板）。
- [ ] **c 的点估计**：窗口装置里给 `guild_ban` 块临时打点（属装置、不入产品代码），与同窗 `HostPeriodic`
      对比，得 c·n 的实测值；只有它显著（例如 >10% HostPeriodic）才值实现。
- [ ] 若 A/B 显示收益 <0.5 ms/tick，按"收益不足"关账，本文保留为记录（不实装）。

## 7. 已知偏差与限制

- 回归的拟合域含 ramp 段（n 从 100 升到 3700），b 可能吸收了 ramp 期其它随装载变化的系统状态；
  R²=0.9235 可接受，但对 UB 是**放宽**（不会把上界压小），方向安全。
- in_world 插值分辨率等于 `load_stats` 采样间隔；末两窗 n 仍在涨（3704→3739），"稳态"是**末段近似**，
  不是完全平台；这也是给出两个稳态域的原因。
- 只用单一臂、单次运行；A5 的 500 档窗口可作为跨臂旁证，但未纳入机检（不同臂、不同二进制，斜率不可直接合并）。
- 时钟为 i32 wrapping（`wrapping_sub`），本推导只用到窗口间相对时间（420s 内），不受负钟影响。

## 附录 A：`ub.py`（sha256 `7dbfce1055872bac9c4a097deb323d205fa9d4262b4de7da06abf7123e29029b`）

```python
#!/usr/bin/env python3
# -*- coding: utf-8 -*-
r"""periodic-guild-unconditional：HostPeriodic 每 tick 构建的可降幅**上界**（机检脚本）。

数据（既有 tickprof 归档，未重新起栈）：
  log    E:/UserTemp/l25-slice/4k-single-heap8-20261123-0413/game-svr.out.log
         304,443,824 B，sha256 600447682190e57222d2703bca4fc16c33f741ee994413199a2f4b8d6e5d9c97
  windows同目录预筛 tickprof-windows.txt（sha256 78fbac51219b2d996693da29a36066a40536cd39e2d83d66116cb8459edb8a4e）
         生成式：grep -E '\[TICKPROF\] 窗口 [0-9]+ tick|\[TICKPROF\]   HostPeriodic|工作段合计' game-svr.out.log
         （51 个窗口块，含尾部 45/47/48/49-tick 的短窗；窗口行给出实测 tick 数）
  stats  E:/UserTemp/l25-slice/4k-single-heap8-20261123-0413/tier-4000/load_stats.ndjson
         sha256 f3f9e4d47c78f700f0658832d1c62cb784c0d74f9daa5616dacf5e22b27faa33（= 该臂 artifacts.sha256.json 登记值）
  anchor tier-4000/bots.log 首行 04:13:34.690（本地=UTC+8 ⇒ UTC 20:13:34.690）；load_stats 的 uptime_ms 从该时刻起算。

口径：
  - 同一臂/同一二进制：4k-single-heap8-20261123-0413，commit 3ac846e00771f47786268a0327739156f18d9679（dirty=0），
    mir2-server.exe sha256 ec5b7b18ee4e903437dfa8dc94e0461d922a00a2b3077c898ed5f25f9d0b1505
    （stack-start.log `SERVER_EXE_SHA256`）；单区、单线 7200、420s。
  - 窗口 = `[TICKPROF] 窗口 N tick` 块（N=45..50 tick/窗，含实测 N）；时间戳 UTC；
  - in_world(t) 由 load_stats.ndjson 按 uptime_ms 线性插值（与 l25 的 aoi-4k-decompose 同法）；
  - 拟合域：in_world >= 100 的窗口（排除开跑前空窗）；
  - 稳态域 A（与卡面 9.90 ms/tick 同口径）：运行末 4 个窗口；
  - 稳态域 B（4000 档完全落齐段）：in_world >= 3700 的末 2 个窗口。

推导（上界）：
  HostPeriodic(t) = a + b*in_world(t) + e(t)。guild_ban 每 tick 做 n_sessions 次
  (String clone + hash+insert) ⇒ 其成本 c*n，且 c <= b（HostPeriodic 的边际斜率包含
  全部随会话/实体增长的子项，guild_ban 只是其中一项，其余边际项 >= 0）。
  ⇒ 降幅上界 UB = min(b*n_steady, HostPeriodic_steady)；b 的 95% 上界同法给出 UB_95。
"""
import json, re, sys, statistics

WIN = re.compile(r'^(\d{2}:\d{2}:\d{2}\.\d{3}).*窗口 (\d+) tick：整 tick 均值 ([-\d.]+) ms/tick.*实体内 (\d+)')
PER = re.compile(r'^(\d{2}:\d{2}:\d{2}\.\d{3}).*HostPeriodic\s+([-\d.]+) ms/tick')
WORK = re.compile(r'^(\d{2}:\d{2}:\d{2}\.\d{3}).*工作段合计（= HostTickTotal - HostSleep）= ([-\d.]+)')

path = sys.argv[1] if len(sys.argv) > 1 else 'tickprof-windows.txt'
stats_path = sys.argv[2] if len(sys.argv) > 2 else r'E:/UserTemp/l25-slice/4k-single-heap8-20261123-0413/tier-4000/load_stats.ndjson'
anchor = sys.argv[3] if len(sys.argv) > 3 else '20:13:34.690'

def secs(hms):
    h, m, s = hms.split(':')
    return int(h)*3600 + int(m)*60 + float(s)

wins, cur = [], None
for line in open(path, encoding='utf-8', errors='replace'):
    m = WIN.match(line)
    if m:
        cur = {'ts': m.group(1), 'tick': int(m.group(2)), 'tot': float(m.group(3)), 'ent': int(m.group(4)), 'per': None, 'work': None}
        wins.append(cur); continue
    m = PER.match(line)
    if m and cur is not None: cur['per'] = float(m.group(2)); continue
    m = WORK.match(line)
    if m and cur is not None: cur['work'] = float(m.group(2))
assert wins and all(w['per'] is not None for w in wins), '窗口/HostPeriodic 解析不全'

samples = []
for line in open(stats_path, encoding='utf-8', errors='replace'):
    d = json.loads(line)
    samples.append((d['uptime_ms']/1000.0, d['in_world']))

a0 = secs(anchor)
def in_world_at(ts):
    t = secs(ts) - a0
    if t <= samples[0][0]: return samples[0][1]
    if t >= samples[-1][0]: return samples[-1][1]
    lo, hi = 0, len(samples)-1
    while hi - lo > 1:
        mid = (lo+hi)//2
        if samples[mid][0] <= t: lo = mid
        else: hi = mid
    (t0, v0), (t1, v1) = samples[lo], samples[hi]
    return v0 + (v1-v0)*(t-t0)/max(t1-t0, 1e-9)

for w in wins: w['n'] = in_world_at(w['ts'])

fit = [w for w in wins if w['n'] >= 100]
xs = [w['n'] for w in fit]; ys = [w['per'] for w in fit]
mx, my = statistics.mean(xs), statistics.mean(ys)
sxx = sum((x-mx)**2 for x in xs); sxy = sum((x-mx)*(y-my) for x, y in zip(xs, ys))
b = sxy/sxx; a = my - b*mx
ss_res = sum((y-(a+b*x))**2 for x, y in zip(xs, ys))
ss_tot = sum((y-my)**2 for y in ys)
r2 = 1 - ss_res/ss_tot if ss_tot else float('nan')
nfit = len(xs)
se_b = (ss_res/(nfit-2)/sxx) ** 0.5 if nfit > 2 else float('nan')
t95 = 2.0117 if nfit >= 20 else 1.96   # t_{0.975, nfit-2}

def domain(ws):
    n = statistics.mean(w['n'] for w in ws)
    per = statistics.mean(w['per'] for w in ws)
    work = statistics.mean(w['work'] for w in ws) if all(w['work'] for w in ws) else None
    ub_reg = b*n
    ub = min(ub_reg, per)
    return {
        'windows': [w['ts'] for w in ws],
        'n_mean': round(n, 1),
        'hostperiodic_mean_ms': round(per, 3),
        'work_mean_ms': round(work, 3) if work else None,
        'ub_regression_ms': round(ub_reg, 3),
        'ub_95_ms': round(min((b + 1.96*se_b)*n, per), 3),
        'ub_ms': round(ub, 3),
        'ub_pct_of_work': round(ub/work*100, 2) if work else None,
        'ub_pct_of_200ms_budget': round(ub/200*100, 2),
    }

plateau = [w for w in wins if w['n'] >= 3700]
final4 = wins[-4:]
out = {
 'input': {'windows_file': path, 'stats_file': stats_path, 'anchor_utc': anchor,
           'windows_total': len(wins), 'windows_fit_in_world_ge_100': len(fit),
           'window_tick_counts': sorted(set(w['tick'] for w in wins))},
 'fit': {'a_ms': round(a, 4), 'b_us_per_session': round(b*1000, 4),
         'slope_se_ms_per_session': round(se_b*1000, 4),
         'r2': round(r2, 4), 'n_fit': nfit,
         'b_95_upper_norm_us_per_session': round((b + 1.96*se_b)*1000, 4)},
 'steady_A_final4': domain(final4),
 'steady_B_plateau_ge_3700': domain(plateau) if plateau else None,
 'n_windows_with_periodic_le_1ms': sum(1 for w in wins if w['per'] <= 1.0),
}
print(json.dumps(out, ensure_ascii=False, indent=1))
```
