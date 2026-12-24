#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""tool_selftest_gate — 工具自测纳入合并门禁（卡 `openmir2-tool-selftest-gate`）。

背景（2026-10-25 实证）：`card_window --selftest` 与 `card_evidence --selftest` 不在
`goal_gate` 的 7 项门禁里 ⇒ `db-makeindex-mask` 合入后 master 带着
`card_window --selftest 412/435` 的工具回归，而合并门禁全绿。本门禁把**工具自测**
（含各 hygiene 门自带的 selftest）变成可机判的一道门。

**判定域（必须写清）**：
  * 扫什么：下表中的**固定注册项**（`REGISTRY`），每项 = 一个可复跑的自测命令；
  * 在哪跑：仓库根（`--repo`，默认本脚本上溯两级），`python -I -B`，每项独立子进程；
  * rc 从哪取：子进程退出码（不经管道/`tail`，避免取到 tail 的 rc）；
  * 判定：任一注册项 rc≠0 ⇒ 本门 RED（rc=2）；全 0 ⇒ GREEN（rc=0）；用法错误 ⇒ rc=2。
  * `--skip <name,...>` 必须**打印 SKIP**（不许静默）；`--only` 用于变异自证/快跑。
  * **门自己必须先能超时退出**：单项超时按**进程树**终止（Windows `taskkill /T /F`、POSIX `killpg`），
    再以 10s 兜底 `communicate()`；另有**总墙钟**（`--total-timeout`，默认 1200s < CI 任务 25m；
    2026-12-09 按 91 项实测 724s 重校准，旧值 420s 在默认形态下必 BUDGET_EXHAUSTED）——
    超时/兜底 ⇒ rc=2 并**点名滞留项**，绝不允许「挂住」冒充「跑完」。牙 TSG7/8/9/10 钉住。
  * **总墙钟耗尽 ⇒ BUDGET_EXHAUSTED + rc=2**（卡 `openmir2-tool-gate-budget-under-load`，2026-12-08）：
    预算吃尽后的 NOT-RUN 项与「被残余预算钳断的 124」**不是工具缺陷**——两者进「需人工」桶
    （`state=NEED`），但门整体按预算耗尽判 **rc=2**，并打印机器可判读的结构化行
    `BUDGET_EXHAUSTED total_timeout_s=… clipped=… not_run=…`。真工具 124（未被钳断）仍是 FAIL 红，
    两形态不混同。牙 TSG-B1/B2/B3 钉住（旧行为：NOT-RUN 无 state ⇒ 汇总 `需人工 0` 且可 rc=0 假绿）。

  * **单项显式预算**（卡 `openmir2-tool-gate-self-item-timeout-budget`，2026-12-09）：个别注册项
    的自测耗时是结构性的（self = 本文件 `--selftest`，实测 229–571s，视负载），默认 300s 单项
    会在负载下钳断（3d rc=124 300.2s 实例）。用模块级 `ITEM_TIMEOUTS` 给这类项单独上限
    （self=900s），**其余项仍用 `--timeout`**；总墙钟（`--total-timeout`）语义不变，残余预算
    钳断仍记 BUDGET_CLIPPED/NEED。牙 TSG-I1..I4 钉住（含「无显式预算 ⇒ 同一慢项被钳断」红牙）。

**收哪些、不收哪些**（`--inventory` 可看全量清点）：**只要自带 selftest 且能离线判红，就收**
——不按「文件在哪个目录 / 是不是别域 / 是不是一次性脚本」筛（Leader 2026-10-25 裁定：
「一次性 / 人工使用 / 别域」都不是合法出域理由，除非工具**真的需要交互式输入、外部产物或真实环境**）。
门内条数 = `REGISTRY` 的长度（**不在这里写死**；`--inventory` 会打印实时条数与出域理由）。
出域项逐条列在 `OUT_OF_SCOPE`（外部截图产物 / 需要真库 / 需要构建产物 / 部署配置 / 无独立入口的模块）。
新增工具按 `REGISTRY` 同一格式登记即可；**非 Python 的自测**（如 `-Selftest` 的 .ps1）同样登记，
由 `build_cmd()` 按扩展名拼出 PowerShell 命令行。

用法：
  python -I -B tools/hygiene/tool_selftest_gate.py [--repo .] [--only a,b]
         [--skip a,b] [--timeout 300] [--json out.json] [--inventory] [--selftest]
  python -I -B tools/hygiene/tool_selftest_gate.py --sync-doc-anchors [--tip <sha>] [--write]
退出码：**0 全绿**（含被 --skip 的项已打印 SKIP）；**3 有「需人工」（NEED）但无红**；**2 有红/用法错**。

认树锚（全跑末尾的 `DOC_ANCHORS` 行；卡 anchor-freshness-baseline 2026-12-05 起绑定认树 tip）：
`docs/real-machine-window-plan-20261025.md` 的三处活锚写的是**认树 tip 那棵树的实况**，本门按 tip 复核
（`git show <tip>:本文件` 后按 AST 数 `REGISTRY`，**不执行历史代码**；tip 还必须是 `HEAD` 的祖先）。
REGISTRY 之后加/删条目**不判红**，只在行尾报 info（`HEAD 实况 M 项（认树 tip <短 sha> 之后 +k）`）；
开窗前用 `--sync-doc-anchors` 把三处数字与 tip 刷成目标树（默认 `HEAD`）的实况——**默认只出 diff**，
看过没问题再加 `--write` 落盘；写入只动三处数字与 tip，历史说明一个字不改。

三态口径（卡 `openmir2-docs-gate-rc-semantics`）：工具自己用 **rc=2 表示「判不了」**（环境/仓库问题，不是证伪）⇒ 本门记 **NEED**、单独计数、**不并进「红」**；其余非零（含超时 124）才是 **FAIL**。「判不了 ≠ 证伪」——把两者折叠会教人「红了重跑一下」，那会毁掉门禁的可信度。
"""
import argparse
import ast
import difflib
import json
import os
import re
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import time

#: (name, argv 相对仓库根, slow?) —— 顺序即执行顺序；slow 项可被 `--skip` 显式跳过。
REGISTRY = [
    ("card_window", ["tools/conformance/card_window.py", "--selftest"], True),
    # 卡 openmir2-map-handoff-failure-arm-injection：窗口 A 判据（自 E:/UserTemp/windowA-package/
    # scripts/judge_window.py 入仓，来源 sha256 见文件头）；fail 模式含 `--injection route` 注入
    # 失败臂判据（28/位置/无 +GD/无簇/五段日志阶段）+ 反例牙，离线 selftest <2s。
    ("judge_window", ["tools/botload/judge_window.py", "--selftest"], False),
    ("card_evidence", ["tools/window/card_evidence.py", "--selftest"], False),
    ("compare_runs", ["tools/conformance/compare_runs.py", "selftest"], False),
    # 卡 openmir2-flaky-shape-checker：runbook §6.1「RNG 流位类差异」形状检查器。
    # 判等域复用 compare_runs 的规则语义（rules.json + global masks），不是 raw bytes；
    # 自测用仓库 npc_click run1 fixture（PASS m=1）、五类反例 + w1c 真实 FAIL，离线、<1s。
    ("rng_stream_shape", ["tools/conformance/rng_stream_shape.py", "selftest"], False),
    # 卡 openmir2-rng-crossside-alignment（接线阶段）：RNG 跨侧对齐进对拍流程的适配器。
    # 自测用合成场景目录，9 例（off/report/judge × 齐/缺/不可比 + 未知 mode）；离线 <2s。
    # 默认 off 时不被 run_batch 调用 ⇒ 本项只验适配器本身，不验窗口行为。
    ("rng_align_step", ["tools/conformance/rng_align_step.py", "--selftest"], False),
    # 卡批次二：合并后条目级抽查（parity-gap-magic 的 scope/evidence 是否单向丢失）；--selftest 用临时目录合成两份 manifest，离线。
    ("manifest_merge_audit", ["tools/parity/manifest_merge_audit.py", "--selftest"], False),
    # 卡 `openmir2-charstatuschanged-gap`/IT-12 C1（opc-19 清点单第 7 条）：夹具声明的
    # `oracle_source_sha256` 按 **git blob（LF）** 复算——Windows 工作树 CRLF 与 blob 会算出两个值；
    # selftest 含顺序敏感 / 工作树 CRLF 不敏感 / 夹具 round-trip 三类断言。
    ("oracle_source_sha", ["tools/parity/oracle_source_sha.py", "--selftest"], False),
    # 卡 device-recipient-model-design：装置 sweep 四类兼容判据分类器。自测用合成 before/after/audit
    # 三目录，证明 ① INSTRUMENT_RED（无审计行 / 仅 due 无 cross）；② 有 cross 证据时 rc=0；离线 <2s。
    ("sweep_classify", ["tools/parity/sweep_classify.py", "--selftest"], False),
    # 卡 shard-map-group-closure（P0-3）：MapInfo 出口图 → 弱连通分量/切分实验。自测用合成 GBK 夹具
    # （A->B->C + D/T9 孤立），断言 maps/edges/分量/跨前缀边；离线 <1s。
    ("map_group_closure", ["tools/parity/map_group_closure.py", "--selftest"], False),
    # 卡 openmir2-zonek-maxexp（区 k 登录 MaxExp=0 证据配套）：两区验收比较器。自测用合成
    # frames/空 sidecar，钉 self 桶四态（off 不看 / report 只报 / judge 计红 / 单侧 0）+ 空输入。
    ("zone_align_check", ["tools/parity/zone_align_check.py", "--self-selftest"], False),
    # 卡 openmir2-cross-delivered-semantics / M1b 第 4 步 A6：同玩家跨类帧序判据（P 自接收面）。
    # 自测钉四态（相等/换序/缺 @ 帧/空输入）+ precheck 三态（2/0/其它），header-only 标签。
    ("zone_frame_order_check", ["tools/parity/zone_frame_order_check.py", "--self-selftest"], False),
    ("dbsnap_pair", ["tools/db-parity/dbsnap_pair.py", "selftest"], False),
    ("mir2_probe", ["tools/probe/mir2_probe.py", "--selftest"], True),
    ("selftest_bclass", ["tools/probe/selftest_bclass.py"], False),
    ("butch_ledger", ["tools/window/butch_ledger.py", "--selftest"], False),
    # 卡 openmir2-equip-struck-dura-db-triage（reviewer-20 F1）：run6 武器磨损/落库只读
    # 重建；`--check` 含输入/快照/事件数/RNG 账本负对照。显式登记，避免「入仓未入账」。
    ("equip_struck_dura_triage",
     ["tools/window/equip_struck_dura_triage.py", "--check"], False),
    ("rc_attribution", ["tools/window/rc_attribution.py", "--selftest"], False),
    # 卡 openmir2-start-mir2-server-wrapper-hang：起栈包装器的四臂矩阵（排水重定向挂 / 安全包装器返回）
    # + 退出码透传；合成 starter，不占端口。**实测 40.5s（--only 单项）/ 两并发各 ~41s**（2026-12-09 新 head）。
    # 结构最坏 ~160s：B 臂 2×15s（挂起观察窗）+ S 臂 3×25s（每臂墙钟上限 15+10s）+ S4 60s + 余量，
    # 远小于单项默认 300s 预算，故不进 ITEM_TIMEOUTS。（旧 head 无每臂上限，S 臂排水捕获 ~91s/臂，
    # 84 实测并发 214.6s；新 head 每臂显式 WaitForExit 上限后不再堆积到门项超时。）
    ("start_wrapper_selftest", ["tools/m2-acceptance/selftest_start_wrapper.ps1"], False),
    ("window_criteria_lint", ["tools/goal/window_criteria_lint.py", "--selftest"], False),
    ("blocked_sources_check", ["tools/window/blocked_sources_check.py", "selftest"], False),
    # 卡 openmir2-refs-head-guard（Lead 裁决「只加这一行」）：collab 条目 refs.head/base 的
    # fail-closed 取值 + 反模式 lint；不登记就是 UNCLASSIFIED rc=2（既有团队规矩：新工具必须进工具门）。
    ("entryrefs", ["tools/collab/entryrefs.py", "--selftest"], False),
    # 卡 openmir2-signing-script-head-placeholder：collab patch 条目的 head/base 必须由本脚本
    # rev-parse 实取（40 位小写 hex assert，非 hex 拒签）——2ddb6d94 的 refs.head 缺失事故源头。
    ("sign_entry", ["tools/collab/sign_entry.py", "--selftest", "--repo", "."], False),
    # 规则 36：注册**真仓库 check**（`gate` = 自测 + 真仓库判据），不是只跑合成夹具。
    ("oid_gate", ["tools/collab/oid_gate.py", "gate",
                  "--baseline", "tools/collab/oid_gate_baseline.json"], False),
    # 卡 openmir2-merge-without-review-audit：只读普查「已合并且缺非作者 approve」的卡。
    # selftest 38 项（verdict/decision 双认、作者集合排除、临时仓库求真实合并提交、只读守卫、
    # 空输入/渲染）；`_git` 对写子命令 fail-closed，跑普查不可能写 refs。
    ("merge_without_review_audit",
     ["tools/collab/merge_without_review_audit.py", "selftest"], False),
    ("run_batch", ["tools/window/run_batch_selftest.py"], False),
    ("goal_gate", ["tools/goal/goal_gate.py", "selftest"], False),
    ("conflict_marker_gate", ["tools/hygiene/conflict_marker_gate.py", "--selftest"], False),
    ("dynamic_count_stamp_gate", ["tools/hygiene/dynamic_count_stamp_gate.py", "--selftest"], False),
    ("merge_tree_helper", ["tools/hygiene/merge_tree_helper.py", "--selftest"], False),
    # 卡 openmir2-clock-source-single（步骤 3）：单一时钟源门禁——违规样例必红的反向证明
    # （R1/R3/R4/R5 各一）+ 干净树 0 违规；与真仓库扫描同一实现（`--selftest`）。
    ("clock_source", ["tools/hygiene/clock_source_gate.py", "--selftest"], False),
    ("stale_pointer_gate", ["tools/hygiene/stale_pointer_gate.py", "--selftest"], False),
    # 卡 openmir2-rust-toolchain-drift-gate-pin：工具链身份头 + --require/--require-pin 硬门
    # （版本不符 ⇒ rc=2 TOOLCHAIN_MISMATCH，漂移不静默）；自测 T1–T7 含 allow 静态检查与
    # 「allow 被删 / 初值不再是 const{} ⇒ 红」两臂；离线、不依赖 1.98 工具链。
    ("toolchain_identity", ["tools/hygiene/toolchain_identity.py", "--selftest"], False),
    # 卡 openmir2-zone-mirror-depart-frames（writer 列错位回算）：按旧 `write_tick` 的 vals 位置
    # 回算旧 perf TSV 受影响列；自测用合成 ④b/⑤-6/⑤-8 三份 TSV 断言 as_read vs true；离线 <1s。
    ("tsv_recompute_legacy", ["tools/hygiene/tsv_recompute_legacy.py", "--selftest"], False),
    # 卡 `openmir2-entry-gap-buckets`：主检出 / 影子 / 本次构建 三份 DBSrv 产物的 **sha 相等** 断言。
    # 判据是相等而不是 `-Check GREEN`（旧的戳配旧的文件同样 GREEN，两次误报都源于此）。
    ("assert_three_way_aligned", ["tools/hygiene/assert_three_way_aligned.ps1", "-Selftest"], False),
    # 卡 `openmir2-tick-cost-decomposition`：TICKPROFILE 解析与恒等校验（离线合成夹具；
    # 缺段/未知段/恒等 >1% 三种解析失败都要报错，不许当 0）。
    ("tickprof_parse", ["tools/analysis/tickprof_parse.py", "--selftest"], False),
    ("board_coverage_gate", ["tools/hygiene/board_coverage_gate.py", "--selftest"], False),
    # 卡 `openmir2-scenario-manifest-gate`：卡面/文档引用的 probe 场景必须真的在 run3 清单里。
    ("scenario_manifest_gate", ["tools/hygiene/scenario_manifest_gate.py", "--selftest"], False),
    # 卡 `openmir2-doc-anchor-drift`：判据文档（`[[files]]` 登记）里的行号/符号锚。
    ("docs_anchor_gate", ["tools/hygiene/docs_anchor_gate.py", "--selftest"], False),
    # 卡 `openmir2-n1-stdout-equivalence`：N=1 归一化 stdout 的可复跑判据（两棵树 + 同一启动命令 +
    # 剥 12 位时间戳 + 顺序 sha/多重集 sha）。此前「51 行逐字节」没有任何可复跑命令。
    ("n1_stdout_equivalence",
     ["tools/hygiene/n1_stdout_equivalence.ps1", "-Selftest"], False),
    ("t_reservation_gate", ["tools/whitelist/t_reservation_gate.py", "selftest"], False),
    ("next_t", ["tools/whitelist/next_t.py", "selftest"], False),
    # 卡 `openmir2-whitelist-status-audit`：只读普查 whitelist 的「待独立 principal 复核」
    # 状态（认 review 的 decision/verdict 两字段）。离线合成夹具 14/14，0.0s。
    ("wl_status_audit", ["tools/whitelist/wl_status_audit.py", "selftest"], False),
    # dbsnap 的自测会连**本机 MySQL** 读 13 张库表（mir2_account.* / mir2_db.*，mysql.exe 路径硬编码）
    # ⇒ 无库环境下的红属**环境**而非工具回归（runbook §7「判定域」F2）。
    ("dbsnap", ["tools/dbsnap/dbsnap.py", "selftest"], False),
    ("param_discovery", ["tools/probe/param_discovery.py", "selftest"], False),
    ("mir2frame", ["tools/probe/mir2frame.py", "selftest"], False),
    ("frame_drift_report", ["tools/window/frame_drift_report.py", "--selftest"], False),
    # 卡 openmir2-zonek-mapframe-window-rig：两区换图帧装置（pick/scenario/diff/counters/capture）。
    # selftest 全离线（合成 Map/MapInfo + 帧/TSV 夹具），31 项；六变异（分词/可走/归一/计数/首现取簇/占位符）可判红；<2s。
    ("zone_mapframe_rig", ["tools/window/zone_mapframe_rig.py", "--selftest"], False),
    ("check_client_ability_layout_doc_counts",
     ["tools/m2-acceptance/check_client_ability_layout_doc_counts.py", "--selftest"], False),
    ("verify_sha256sums", ["tools/evidence-hash/verify_sha256sums.py", "selftest"], False),
    # --- 2026-10-25 扩容（Leader 裁定：「一次性/人工使用」不是出域理由；离线可判红的一律接入）---
    # 每一项都在本机实测：离线、确定性、rc 为 pass/fail（见 runbook §7 的表）。
    ("review_principal_check", ["tools/hygiene/review_principal_check.py", "--selftest"], False),
    ("scenario_undecidable_audit", ["tools/hygiene/scenario_undecidable_audit.py", "selftest"], False),
    ("rules_approve", ["tools/conformance/rules_approve.py", "--selftest"], False),
    ("capture_login_compare", ["tools/loginfixture/capture_login_compare.py", "--selftest"], False),
    ("s2c_diff", ["tools/m2-acceptance/s2c_diff.py", "--selftest"], False),
    ("error_curve", ["tools/logdiff/error_curve.py", "selftest"], False),
    ("timeline", ["tools/logdiff/timeline.py", "selftest"], False),
    ("world_sampler", ["tools/worldsample/world_sampler.py", "selftest"], False),
    ("preflight", ["tools/conformance/preflight.py", "--selftest"], False),
    ("gate_shadow_proxy", ["tools/gw-capture/gate_shadow_proxy.py", "--selftest"], False),
    ("gate_timer_gate", ["tools/gw-capture/gate_timer_gate.py", "--selftest"], False),
    ("count_m1_logs", ["tools/m1-acceptance/count_m1_logs.py", "--selftest"], False),
    ("selftest_proxy", ["tools/capture/selftest_proxy.py", "--selftest"], False),
    ("selftest_gate_shadow", ["tools/gw-capture/selftest_gate_shadow.py", "--selftest"], False),
    # 卡 client-ability-layout（811 布局窗口，2026-12-06）：三条抓包/解码工具都是离线自测
    # （合成帧：oracle 串读成 8980/0、客户端串读成 20/35，B/C 逐字节回读），<1s。
    ("pcapng_811", ["tools/gw-capture/pcapng_811.py", "--selftest"], False),
    ("probe_811", ["tools/gw-capture/probe_811.py", "--selftest"], False),
    ("proxy_811", ["tools/gw-capture/proxy_811.py", "--selftest"], False),
    ("load_report", ["tools/botload/load_report.py", "selftest"], False),
    # P0-1-AOI-HIST 只读汇总（hist 校验/分位/溢出>=5120/5000 敏感性表，离线 selftest）。
    ("aoi_hist_summary", ["tools/botload/aoi_hist_summary.py", "--selftest"], False),
    # P0-1 主门只读后处理（guard 起点 snapshot_start-2s/整区间排除/差分守恒/P99/ack/边界牙 13 项，离线）。
    ("p01_guard_postprocess", ["tools/botload/p01_guard_postprocess.py", "--selftest"], False),
    # P0-1 外部哨兵驱动（p01-dump-marker/1 原子写/去重/磁盘预算/超时杀树/Finalize 必写 driver_done/
    # stop 信号与 incomplete_marks 对账，离线 selftest 11 项，不连端口不碰 BotSrv）。
    ("p01_sentinel_driver", ["tools/botload/p01_sentinel_driver.ps1", "--selftest"], False),
    # 卡 openmir2-botsrv-loh-growth：counters CSV -> A8-trend 复算（合成夹具 13 条；缺计数器/空样本/坏时间戳 fail-closed）。
    ("counters_series", ["tools/botload/counters_series.py", "--selftest"], False),
    # 卡 `openmir2-gate-noncritical-flood`：`gate_stats.ndjson` 只读账本复算器（首尾差分出
    # drop/sent/coalesce_*；turn 洪泛识别 = 丢弃率 >50% 且 top2 ∈ {10,41}；合并开关两向
    # fail-closed：on 零活动 / off 有计数都 RED；`coalesce_slots_max > 4096` 判有界破坏）。
    # 自测 8 组（洪泛/低占比/非 turn top/缺字段/超上限/off 有活动/on 零活动/坏 JSON），离线 <1s。
    ("gate_stats_recompute", ["tools/botload/gate_stats_recompute.py", "--selftest"], False),
    ("prepare_safe_login", ["tools/loginfixture/prepare_safe_login.py", "--selftest"], False),
    ("preflight_private_stack", ["tools/window/preflight_private_stack.py", "--selftest"], False),
    # RF-6：RngSeedHook 构建戳/dll sha/源 hash 校验离线自检（build-rng-hook -SelfCheckNoStack；
    # 不起 dotnet/栈，临时夹具：匹配/篡改/期望错/源漂移/缺 dll/缺戳/坏戳）。
    ("build_rng_hook_selfcheck", ["tools/window/build-rng-hook.ps1", "-SelfCheckNoStack"], False),
    # RF-1（D errata-2 / 12-12 ServerInfo 公告卡）：端口剖面 ↔ DBSrv/ServerInfo.txt 公告端口硬门 +
    # 自动同步；自测含 17600/17200 与 declared_divergence 牙、生成器临时根产出 17600+RunGate
    # GatePort1 一致、conformance 25B（sha f60e6698…）字节保真、同步原子写/幂等，离线。
    ("server_info_gate", ["tools/window/server_info_gate.py", "--selftest"], False),
    # RF-3：run_bots -ConnectStaggerMs 参数自检（缺省不写字段/显式 20/0/非法）与统一预热入口 preheat.ps1
    # 离线自检（ConnectStaggerMs/ExpectNewChars/JSON schema；不起进程、不碰栈）。
    ("run_bots_selfcheck", ["tools/botload/run_bots.ps1", "-SelfCheckNoStack"], False),
    ("preheat_selfcheck", ["tools/botload/preheat.ps1", "-SelfCheckNoStack"], False),
    # RF-4：变异模板/runner（--repo/--expected-head/--evidence-root/--manifest）；selftest 覆盖错 head
    # 零写、dirty 未声明、manifest 绝对路径、旧路径缺失、真实变异红/还原绿 SHA-EQ、SURVIVED 不洗绿。
    ("run_mutations", ["tools/mutation/run_mutations.py", "--selftest"], False),
    # 卡 openmir2-docs-gate-rc-semantics（Leader 2026-10-27 批准扩写集）：窗口期两个 PowerShell
    # 自测此前**不在任何门禁里**。二者都离线、确定性、自带 `-Selftest`（stop-mysql 用注入 hook +
    # 临时 mysqladmin.cmd；invoke-bounded 用临时子进程），且实测**不触碰真实 mysqld**（跑完 pid/StartTime 不变）。
    ("stop_mysql_graceful", ["tools/window/stop-mysql-graceful.ps1", "-Selftest"], False),
    # C7（reviewer-21）：`tools/client/mir_flow.selftest.ps1` 有 **153 条断言**却既不在 REGISTRY
    # 也不在 OUT_OF_SCOPE —— 此前只被手工跑过（Leader 2026-10-27 合并树上手工 `SELFTEST_PASS=153`）。
    # 依赖 C3：无 PowerShell 的机器会落 NEED（rc=3）而不是把门崩成红。
    ("mir_flow_selftest", ["tools/client/mir_flow.selftest.ps1"], False),
    ("invoke_bounded", ["tools/window/invoke-bounded.ps1", "-Selftest"], False),
    # 卡 `openmir2-wmi-selftest-registry`：`start-stack-wmi.ps1 -Selftest` 是 WMI 派生链的牙
    # （3 负例 + 1 正例：Create=0 后进程秒退 / 非零退出点名 / exit 0 但端口未起 / 正例）。
    # 正例断言内层 `Get-ExecutionPolicy -Scope Process` = Bypass（删 `PSExecutionPolicyPreference`
    # 转发 env 必红）；负例端口运行时取空闲端口（本机占用不假红）。合成夹具、不碰真实端口/栈、~10s。
    ("start_stack_wmi", ["tools/window/start-stack-wmi.ps1", "-Selftest"], False),
    # 卡 `openmir2-window-tmp-hardening`：停止器收进仓库（原 E:/tmp 会被外部清扫）。
    ("stop_rust", ["tools/window/stop-rust.ps1", "-Selftest"], False),
    ("selftest_mutations", ["tools/conformance/selftest_mutations.py", "--selfcheck"], False),
    ("startup_param", ["tools/window/startup_param.py", "selftest"], False),
    # reviewer-21 实跑：`in_world_stability.py selftest` ⇒ rc=0、7/7（纯合成数据，0.1s）。
    ("in_world_stability", ["tools/botload/in_world_stability.py", "selftest"], False),
    # 卡 `openmir2-l25-s3-cross-recipient-count` 段 4（总监 2026-11-22）：容量切片摘要——
    # perf TSV **按列名**读 7 列（缺列/无 tick 行/合计≠六面之和 ⇒ rc=2）。自测覆盖：列序打散、
    # 缺列、合计漂移、零 tick 行、report 缺 p50、compare 区数不递减；离线、合成夹具、<1s。
    ("perf_tsv_summary", ["tools/botload/perf_tsv_summary.py", "--selftest"], False),
    # M3 落地时由「未分类>0 ⇒ rc≠0」当场抓到的第一例（master 新工具，2026-10-25 合入）。
    ("gm_gate_check", ["tools/window/gm_gate_check.py", "selftest"], False),
    # 2026-10-25 mirflow-teeth 合入时由 --inventory 抓到（未分类 1）；离线假 mysql + 合成 frames，0.0s。
    ("provision_real_machine_fixtures",
     ["tools/client/provision_real_machine_fixtures.py", "--selftest"], False),
    ("tool_selftest_gate", ["tools/hygiene/tool_selftest_gate.py", "--selftest"], False),
    # 卡 `openmir2-docs-delivery-gate`：交付文档的结构性门（hex / 表格 / 路径 / 命令期望值）。
    # 自测 38 项、离线、临时 git 仓库；<2s。
    ("docs_delivery_gate", ["tools/hygiene/docs_delivery_gate.py", "--selftest"], False),
    # 卡 openmir2-anchor-sweep-rust-comments：Rust 注释锚全扫（v3 三态 + baseline 门）。
    # 自测 21 例（红/绿/INFO/baseline 四态/剥注释/三态反向牙），离线 <2s。
    ("scan_rust_comment_anchors", ["tools/hygiene/scan_rust_comment_anchors.py", "--selftest"], False),
    ("playerid_index_preflight", ["tools/db/playerid_index_preflight.py", "--selftest"], False),
    # 卡 `openmir2-rng-ledger-tooth-and-groups`：M3 RNG 消费者站点组表（`consumer_groups.tsv`）
    # 的自检此前**不在任何门禁里**（复审 N2）。离线、确定性：只读 TSV + 仓内 C# 源码，
    # `selftest` 27/27、rc 0/1 可判红。路径在 `mir2-rs/tests/…`（不在 `tools/`）⇒ 由 `discover()`
    # 的「REGISTRY 显式登记的非 `tools/` 入口」分支收进清点（否则会 INVENTORY_MISMATCH）。
    ("rng_consumer_groups",
     ["mir2-rs/tests/parity/m3/rng-trace-probe/rng_consumer_groups.py", "selftest"], False),
    # 卡 `openmir2-walgit-local-commands-env`：2026-11-02 12:52 起 `walgit collab` 缺
    # `WALGIT_LOCAL_COMMANDS=1` 时直接拒绝（stderr + rc=1）；裸调 + `2>/dev/null | grep` 会把
    # 「接口被拒」吞成「看板为空」的假绿。封装显式带 env + 哨兵 fail-closed（rc=3），
    # 自测用替身 walgit 覆盖 ok / rc 透传 / 哨兵（rc=0 与打到 stdout 两种）/ 找不到可执行 /
    # 空参数，并扫 `tools/orchestration/*.sh` 不再出现裸调（注释行不误报）。
    ("walgit_collab", ["tools/orchestration/walgit_collab.py", "--selftest"], False),
    # 卡 `openmir2-collab-interface-wg-migration`：wg 0.1.0 在本仓库（14,529 条 inbox ref）
    # 聚合必失败（trace2：`git cat-file --batch` 只写不读，与 git 的 stdout 管道互锁，
    # 子进程永不退出 ⇒ wg 超时报 GitFailed）。本工具是**只读替代读路径**：分块写读、
    # 不验证签名（verified=null）、rc 0/1/2。自测 17 项，含 2000 条 ref 的规模牙
    # （朴素整批写会互锁挂住）。离线、合成仓库、~5s。
    ("collab_read", ["tools/orchestration/collab_read.py", "--selftest"], False),
    # 卡 `openmir2-csharp-stack-binary-provenance`（第 1 步）：窗口拉起的 game-svr /
    # game-gate / login-gate / sel-gate（及 C# 侧 DBSrv/LoginSrv）产 `mir2-build-stamp/1`
    # 戳并校验。`-Selftest` 离线合成夹具：1 正例（sha 独立复算 + C# dotnet/runtime 等价字段）
    # + 7 负例（缺字段 / 篡改 sha / head 不存在 / built_at 与 mtime 差 >5 分钟 / 空目录 /
    # 产戳后覆盖二进制 / 产戳时 head 不可解析）；临时 git 仓库在 tempdir，不碰真实仓库/
    # 真实二进制，`-NoToolchainProbe` 不跑 cargo/dotnet。
    ("stamp_binaries", ["tools/orchestration/stamp-binaries.ps1", "-Selftest"], False),
    # 卡 openmir2-acceptance-stack-bin-provenance：acceptance 栈被测件的 rev/sha/profile/路径门
    # （两张栈脚本 dot-source 的共享 helper）。离线 13 例：sha 向量、profile 判段、期望解析正负、
    # 假 exe ⇒ SELF_REV_UNAVAILABLE、活进程路径正负例；不起栈、不连库。
    ("bin_provenance", ["tools/m2-acceptance/bin_provenance_selftest.ps1"], False),
    # 卡 openmir2-deploy-deps-manifest：部署依赖清单（生成器 + 两级核验，离线合成夹具）
    ("deps_manifest", ["tools/deploy/deps_manifest.py", "selftest"], False),
    # L2-5 ③ 段 1a：登录完成块「纯搬移」机械对账——base 的 DBR_LOADHUMANRCD recog==1 臂体 vs
    # `finish_login` 函数体；去空白正文逐字符相等 + 字符串字面量多重集相等；已知适配归一：
    # reborrow/前导/写回/Copy 拷贝、rustfmt 花括号折叠与尾逗号/臂逗号增删。
    ("finish_login_move_diff", ["tools/hygiene/finish_login_move_diff.py", "--selftest"], False),
    # 卡 openmir2-launcher-name-format：发布套件装配的**生成物**断言——包内启动包装缺省 delphi（静态 +
    # `-WhatIf` 行为两层，含 dotnet 覆盖与 DELPHI 非法值两个反例）、README 首条启动命令是启动包装、
    # MANIFEST 收录两个新脚本且逐行可验、启动器是仓库件的原样副本且缺省 dotnet、部署自检对合成日志的
    # 三态、幂等保护。离线合成夹具（临时目录，创建方自清）；找不到 PowerShell ⇒ rc=2（NEED，不是证伪）。
    ("release_kit", ["tools/release-kit/package_server.py", "--selftest"], False),
    # 卡 openmir2-collab-sign-shared-identity-guard：`wg collab entry` 包装层——主检出 identity
    # （冻结共享身份 openmir2-orchestrator）或 --actor 与 identity 不一致 ⇒ 拒签；非 TTY 不弹确认。
    # 自测 13 项（假 wg 只记录 argv）：冻结身份/案例 bd0e09c9 回归/非 TTY fail-closed/rc 透传/未改 identity。
    ("wg_entry_guard", ["tools/orchestration/wg_entry_guard.py", "selftest"], False),
    # 卡 rf5-adopt（RF-5 收编，2026-12-15）：D 批 admission 计数机读解析（源 E:/OPC/tools/d-batch/，
    # 保留 --selftest 6/6；两 gate/末行覆盖/不变量/close_inworld/缺字段/无 summary；离线 <1s）。
    ("parse_admission", ["tools/botload/parse_admission.py", "--selftest"], False),
    # 卡 openmir2-fetch-giveup-capacity（T-342 / B-14）：game-svr ENTRY_TELEMETRY 守恒解析器
    # （末行覆盖/缺字段 fail-closed rc=2 点名/I1–I6 守恒红；离线 <1s）。
    ("parse_entry_telemetry", ["tools/botload/parse_entry_telemetry.py", "--selftest"], False),
    # 卡 openmir2-dbsrv-ab-tools（DB 阶段 2 A/B 冻结前置；只读观测工具，r3 草案 §3）：
    # ENTRY_TELEMETRY pacing_* 守恒/收尾/延迟机判（off 全 0；缺字段 rc2；离线 <1s）。
    ("parse_save_pacing", ["tools/botload/parse_save_pacing.py", "--selftest"], False),
    # DB6000 探针聚合：slow-census p95、滚动 summary p50、加权采样 T_save；2000 合成分布与边界。
    ("db6000_summary", ["tools/analysis/db6000_summary.py", "--selftest"], False),
    # 只读 MySQL 采样器 -SelfTest：SQL 白名单/解析/NDJSON schema（不连库、不写库）。
    ("mysql_window_sample", ["tools/analysis/mysql_window_sample.ps1", "-SelfTest"], False),
    # A/B 指标汇总：逐 qid 对账、首轮/第二波、pre_stop_final 组合判据、MySQL 饱和布尔式/边界。
    ("parse_save_ab_metrics", ["tools/analysis/parse_save_ab_metrics.py", "--selftest"], False),
    # 卡 openmir2-dbsrv-ab-tools（阶段 3/4 冻结前置；只读观测工具）：
    # [DBPRIO] 14 token/守恒/生命周期/容量(含 in-flight 帧)/low+process_err 硬门。
    ("parse_dbsrv_priority", ["tools/analysis/parse_dbsrv_priority.py", "--selftest"], False),
    # 阶段 3 A/B 指标/对账/判据/饱和真值表（priority-json 机判）。
    ("parse_priority_ab_metrics", ["tools/analysis/parse_priority_ab_metrics.py", "--selftest"], False),
    # [DBMULTI] 55 字段/schema/G1-G3/scope/5s 间隔/off 零行。
    ("parse_dbmutil", ["tools/analysis/parse_dbmutil.py", "--selftest"], False),
    # 阶段 4 全行扫描 ENTRY_TELEMETRY Q15/守恒/M4/M1/configured==N + A/B 指标。
    ("parse_multiconn_ab_metrics", ["tools/analysis/parse_multiconn_ab_metrics.py", "--selftest"], False),
    # 卡 rf5-adopt（RF-5 收编）：W1 frames/rng-stream 分析器（P13-1/2/4 判定；正例/无 14/形错/无 rng/
    # 无命中支/场景锚 34 项；离线 <2s，含 mir2_probe --check-scenario）。
    ("analyze_w1", ["tools/r-batch/analyze_w1.py", "--selftest"], False),
    # master 478033b6d 既有 UNCLASSIFIED（B5 分片窗口工具，来自已 closed 的
    # openmir2-shard-mapid-ownership；非 rf5-adopt 两项）。三件实测 --selftest ALL PASS / rc=0，
    # 仅登记进 CI 入口，不改工具本体（卡 rf5-adopt，总监裁 (a)）。
    ("assert_shard_ownership", ["tools/window/shard/assert_shard_ownership.py", "--selftest"], False),
    ("golden_compare", ["tools/window/shard/golden_compare.py", "--selftest"], False),
    ("make_ports_b5", ["tools/window/shard/make_ports_b5.py", "--selftest"], False),
    # 卡 openmir2-tool-selftest-gate-d1-red（2026-12-20）：temp-sweep 工具（e482e515c 合入）自带离线
    # 红牙 T-TR-1..11（11/11 PASS、rc=0；夹具按设计只落 --base-dir 默认
    # E:/UserFleet/evidence-temp-sweep-20261215/selftest/，不碰真实根、无删除）。
    # 此前被 discover() 扫到却未分类 ⇒ 工具门 --inventory rc=2 且 --selftest 13 项派生红。
    ("testroot", ["tools/testroot/selftest.py"], False),
    # 卡 openmir2-tool-selftest-inventory-d1-hygiene-20261225（2026-12-25）：原基线 5 项
    # UNCLASSIFIED 中 2 个纯内存/纯离线自测入口（无外部证据/构建产物依赖、干净 CI 可移植）：
    # verify_hp --selftest（15/15 内存断言，实测 rc=0 <0.5s）；
    # db_error_reply_compare --selftest（26/26 离线例，实测 rc=0 <0.5s，不连 MySQL）。
    ("verify_hp", ["tools/run-cadence-hp/verify_hp.py", "--selftest"], False),
    ("db_error_reply_compare", ["tools/conformance/db_error_reply_compare.py", "--selftest"], False),
]

#: **单项显式预算（秒）**——卡 `openmir2-tool-gate-self-item-timeout-budget`（2026-12-09）。
#: 默认每个注册项都用全局 `--timeout`（默认 300s）；个别项的自测耗时是**结构性的**
#: （不是挂住），给它单独开口子：只覆盖「该项自己的单项上限」，总墙钟仍按
#: `--total-timeout` 走（残余预算钳断照旧记 BUDGET_CLIPPED/NEED，不混同真 124）。
#:   * `tool_selftest_gate`（self 项 = 本文件的 `--selftest`，95+ 臂、含 D1 驱动子进程）：
#:     2e 在 map-handoff 分支实测 **571s**（重负载，`tools/` 与 master 字节同 ⇒ 非分支引入），
#:     轻载 ~230s；默认 300s 项在负载下必被钳断（3d 已有 `FAIL tool_selftest_gate rc=124
#:     300.2s TIMEOUT 300s` 实例）。900s ≈ 1.6× 实测最坏值。
ITEM_TIMEOUTS = {"tool_selftest_gate": 900}

#: 清点用：仓库内其余带 selftest 的工具 → 为何**不**纳入本门禁（人工复核过的分类）。
OUT_OF_SCOPE = {
    # 2026-10-25 Leader 裁定后重审：只保留**真的无法离线自动判红**的项（当前 6 项；以 `--inventory` 实测为准），理由必须是
    # 「需要交互/外部产物/真实环境」，不能是「一次性/人工使用/别域」（那等于垃圾桶）。
    "tools/client/dlg_links.py":
        "selftest 需外部截图 E:/tmp/window/r7/shot-dice5.png；缺失时打印 SKIP 且 rc=0 ⇒ 接入会永远假绿（要接须先有人给该产物或改工具）",
    "tools/window/alt_port_profile.py":
        "`selftest` 需要**主检出构建产物/部署配置** `src/DBSrv/bin/Release/dbsvr.conf`（实测 `RED: db-srv: 找不到源配置，候选 …` ⇒ rc=1）；"
        "干净 CI 上没有该产物 ⇒ 红属环境、不能当工具回归（不是「只打印」）",
    "tools/capture/golden_fresh_check.py":
        "需要先 `dotnet build` 出 GoldenExport.exe（实测 rc=2「前置不满足」）⇒ 依赖外部构建产物",
    "tools/conformance/selftest_impl.py":
        "无独立 CLI 入口（`--selftest` 空转 rc=0、无输出）：它是 `compare_runs selftest` 的实现模块，已被 compare_runs 覆盖 ⇒ 单列会假绿",
    "tools/db-parity/newchr_delchr_selchr_probe.py":
        "需要真实 MySQL 与建/删/选角色状态（真机），不能离线判红",
    "tools/gw-capture/capture_811_pktmon.ps1":
        "管理员 pktmon 抓包（UAC + 实时登录流量 + pktmon/etl2pcap 工具链），无 -Selftest 入口、无可离线复跑的判据"
        "（外部产物 ETL），故出域；判据离线部分由 pcapng_811.py 的 --selftest 覆盖",
    "tools/gw-capture/run_proxy_811_window.ps1":
        "窗口编排：起影子代理 + 真实客户端登录现网栈（占 7200 / 真实登录），无 -Selftest 入口、不能离线判红；"
        "代理与 811 解析的离线牙由 proxy_811.py / pcapng_811.py 的 --selftest 覆盖",
    # 卡 openmir2-tool-selftest-inventory-d1-hygiene-20261225（2026-12-25）：3 项归类依据
    # 逐项源码行号与实测耗时见 design（commit fca0b8ee）与 verify 记录。
    "tools/conformance/host_clock_context.py":
        "无独立自测入口的被测 CLI 工具本体（discover 因 --tick32 help 文案含「自测」被扫入）：--out 必填，--tick32 仅注入 int32 时钟写单个 JSON 恒 rc=0、无自测断言 ⇒ 单列必假绿（同 selftest_impl.py 先例）；其离线判红由专用自测脚本覆盖",
    "tools/conformance/selftest_host_clock_context.py":
        "自测硬编码依赖未入库外部证据产物 E:/OPC/evidence/w-a-window-20261222/...（DEFAULT_T232_EVIDENCE/RULES）与 W_A_OUT_ROOT 历史 05-T261 报告 sha；外部证据缺失时牙 6a 直接记 FAIL（rc=1），且 main 无参数可改指向合成夹具 ⇒ 干净 CI 必红属环境外部产物，不能当工具回归",
    "tools/conformance/selftest_t232_shift_invariant.py":
        "自测依赖未入库外部证据产物与地图文件（默认 E:/OPC/evidence/w-a-window-20261222/... 与 E:/UserFleet/w-a-conf-20261222/.../0.map），缺输入打印 SELFTEST INPUT MISSING 返回 rc=2，且硬断言 report.json sha==固定历史 HISTORICAL_16_REPORT_SHA ⇒ 干净 CI 必红属外部产物约束",
}


def repo_root(explicit=None):
    if explicit:
        return os.path.abspath(explicit)
    return os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def discover():
    """清点全部「带 selftest 的工具」（不执行）：扫 `tools/**/*.py`，再并上 REGISTRY 里
    显式登记的、位于 `tools/` 之外的入口（`.ps1` 与 `mir2-rs/tests/…` 的探针 `.py`）。"""
    root = repo_root()
    out = []
    for base, _dirs, files in os.walk(os.path.join(root, "tools")):
        if "__pycache__" in base:
            continue
        for fn in files:
            if not fn.endswith(".py"):
                continue
            path = os.path.join(base, fn)
            try:
                text = open(path, encoding="utf-8", errors="replace").read()
            except OSError:
                continue
            if "--selftest" in text or "selftest" in text:
                out.append(os.path.relpath(path, root).replace(os.sep, "/"))
    # 非 `tools/` 下的入口（如 `-Selftest` 的 .ps1、`mir2-rs/tests/…` 的探针 .py）**只收
    # REGISTRY 显式登记的**：`tools/**/*.ps1` 里有 20+ 个带 selftest 字样的部署/验收脚本，
    # 全局扫描会把它们全变成「未分类」⇒ 判红；`mir2-rs/tests` 探针目录同理不做目录爆破。
    # 清点的语义是「谁在门内/谁被显式出域」，不是「目录爆破」。`rel not in out` 去重：
    # `tools/**/*.py` 的已登记项本来就在上面被扫到。
    for _n, argv, _slow in REGISTRY:
        if not argv:
            continue
        rel = str(argv[0]).replace(os.sep, "/")
        low = rel.lower()
        if not (low.endswith(".ps1") or low.endswith(".py")):
            continue
        if os.path.isfile(os.path.join(root, rel)) and rel not in out:
            out.append(rel)
    return sorted(out)


_ORIG_DISCOVER = discover


#: 自测用「会挂住的项」：自己睡 600s，并起一个同样睡 600s 的**孙进程**（继承 stdout）。
#: 专门复现「只杀直接子进程 ⇒ 第二次 communicate() 等管道 EOF ⇒ 门挂住」。
_HANG_CODE = ("import os, subprocess, sys, time\n"
              "p = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(30)'])\n"
              "_pf = os.environ.get('TSG_HANG_PIDFILE')\n"
              "if _pf:\n"
              "    open(_pf, 'w').write(str(p.pid))\n"
              "time.sleep(30)\n")


#: 仅供自测：关掉进程树终止，模拟「只 kill 直接子进程」⇒ 验证 10s 兜底本身能返回。
_TREE_KILL_DISABLED = False


def _apply_test_flag(args, err=None):
    """隐藏自测开关的生效规则（防「牙自己变成漏洞」）。

    * 只有和 `--selftest-hang-probe` 同用才真正关掉进程树终止；
    * `--selftest` 下**不生效**并 WARN（自测本身需要真树终止）；
    * 其它路径一律**忽略并 WARN**，绝不许一次真实门跑被静默关掉防护。
    返回是否真的开启了「关掉树终止」。
    """
    global _TREE_KILL_DISABLED
    if err is None:
        err = sys.stderr          # 不能在 def 默认值绑定：重定向 stderr 时默认值仍是旧对象
    if not getattr(args, "selftest_no_tree_kill", False):
        return False
    if getattr(args, "selftest_hang_probe", False):
        _TREE_KILL_DISABLED = True
        return True
    if getattr(args, "selftest", False):
        print("WARN: --selftest-no-tree-kill 不作用于 --selftest（自测需要真树终止），已忽略",
              file=err)
    else:
        print("WARN: --selftest-no-tree-kill 只在 --selftest-hang-probe 下生效，本次已忽略",
              file=err)
    return False


def _kill_tree(proc):
    """终止 proc **及其所有后代**。只杀直接子进程会留下孙进程占着 stdout 管道 ⇒ 门挂住。"""
    if _TREE_KILL_DISABLED:
        proc.kill()   # 自测路径：故意只杀直接子进程
        return
    if os.name == "nt":
        try:
            subprocess.run(["taskkill", "/T", "/F", "/PID", str(proc.pid)],
                           capture_output=True, text=True, timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()  # taskkill 自己挂住也不许拖住门
            return
    else:
        try:
            os.killpg(os.getpgid(proc.pid), signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            proc.kill()


#: 工具自测用 rc=2 表示「判不了」（环境/仓库问题）；与 rc=1（证伪）必须分开。
NEED_RC = 2

_HARD_ERROR_MODE_SET = False


def suppress_hard_error_dialogs():
    """Windows：抑制装载器硬错误对话框（卡 `openmir2-tool-gate-detached-pwsh-hang`）。

    detach 隐藏 pwsh（无控制台 / 管道捕获 stdout）下，进程的默认错误模式没有
    `SEM_FAILCRITICALERRORS`；此时 CreateProcess 执行**非 PE 文件**会弹「不支持的 16 位
    应用程序」系统对话框并**阻塞创建者线程**——Process.Start 既不返回也不抛，工具门因此
    300s/600s 超时（本卡实证；挂住时子 pwsh 的窗口标题即该框）。

    错误模式**按 CreateProcess 创建时继承** ⇒ 本进程在**创建**注册项子进程之前设好，子进程
    （及其孙进程）就不会再被弹框卡住；已创建的进程不受之后的修改影响。语义仍是
    **fail-closed**：拦不住的错误变成可捕获的 Win32Exception，由各工具
    自己的 rc 判红/判不了，绝不会静默变绿。POSIX 无此问题，直接返回 False。

    幂等；返回是否生效（供自测断言）。
    """
    global _HARD_ERROR_MODE_SET
    if os.name != "nt":
        return False
    try:
        import ctypes
        ctypes.windll.kernel32.SetErrorMode(0x0001 | 0x8000)   # SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX
        _HARD_ERROR_MODE_SET = True
    except Exception:
        _HARD_ERROR_MODE_SET = False
    return _HARD_ERROR_MODE_SET


#: 自测里的「探针」重入标记（F1rev：整跑一次 selftest 验 SKIP 不吞 FAIL）。
_PROBE = {"active": False}
PASS, NEED, FAIL = "PASS", "NEED", "FAIL"


def classify_rc(rc):
    """工具自测的 rc → 三态：0 绿 / 2 需人工（判不了） / 其它 红（含 124 超时）。"""
    if rc == 0:
        return PASS
    if rc == NEED_RC:
        return NEED
    return FAIL


def build_cmd(argv):
    """注册项 → 真正执行的命令行。

    `.py` ⇒ `python -I -B <script> ...`；`.ps1` ⇒ `pwsh|powershell -NoProfile -ExecutionPolicy Bypass -File <script> ...`。
    其它（`-c` 片段等自测夹具）一律按 Python 处理。非 `.py` 的入口只允许来自 REGISTRY（不扫目录）。
    """
    argv = [str(a) for a in argv]
    if argv and argv[0].lower().endswith(".ps1"):
        shell = shutil.which("pwsh") or shutil.which("powershell")
        if not shell:
            raise RuntimeError("找不到 PowerShell（pwsh/powershell 都不在 PATH）：%s" % argv[0])
        return [shell, "-NoProfile", "-ExecutionPolicy", "Bypass", "-File"] + argv
    return [sys.executable, "-I", "-B"] + argv


#: 失败诊断行（卡 `openmir2-mir2-probe-selftest-need-flake` A0）——工具打印完失败清单后，
#: 往往还会再往 stderr 打一句 `note: …`；只留最后一行就把**原因**顶掉了（mir2_probe 实测）。
FAIL_LINE_RE = re.compile(
    r"^(FAIL\b|FAILED\b|ERROR\b|Traceback\b|panic(ked)? at |AssertionError\b|- \S)|.*\bFAIL(ED)?\b")

#: 失败时最多保留多少行诊断（够看到失败清单，又不把整屏塞进结果）。
FAIL_LINES_MAX = 12


def _failure_lines(lines, limit=FAIL_LINES_MAX):
    """从工具输出里**挑出失败诊断行**（而不是只留最后一行）。

    退化输入（规则 19）：没有任何匹配行 ⇒ **不返回空**，退回最后 5 行（宁可粗糙也不能空）；
    空输入 ⇒ `[]`。去重保序，单行截到 200 字符，最多 `limit` 行。
    """
    if not lines:
        return []
    picked = [l for l in lines if FAIL_LINE_RE.match(l.strip())] or lines[-5:]
    seen, out = set(), []
    for line in picked:
        if line in seen:
            continue
        seen.add(line)
        out.append(line[:200])
    return out[-limit:]


def failure_report_lines(state, fail_lines):
    """只有 FAIL / NEED 才回吐诊断行（绿色不许产生噪声）。"""
    if state not in (FAIL, NEED) or not fail_lines:
        return []
    return list(fail_lines[-6:])


def run_one(repo, name, argv, timeout):
    try:
        cmd = build_cmd(argv)
    except RuntimeError as ex:
        # C3（reviewer-21 7060d720）：拿不到 PowerShell 是**判不了**，不是「工具坏了」。
        # 记 NEED（rc=2）而不是抛出去把整个门崩成 rc=1。
        return {"name": name, "argv": [str(a) for a in argv], "rc": NEED_RC,
                "elapsed_s": 0.0, "tail": "判不了：%s" % ex, "timed_out": False}
    t0 = time.time()
    kw = {"start_new_session": True} if os.name != "nt" else {}
    proc = subprocess.Popen(cmd, cwd=repo, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                            text=True, encoding="utf-8", errors="replace", **kw)
    timed_out = False
    try:
        out, err = proc.communicate(timeout=timeout)
        rc = proc.returncode
    except subprocess.TimeoutExpired:
        # subprocess.run(timeout=…) 只 kill 直接子进程：孙进程继承 stdout 后，超时路径的
        # 第二次 communicate() 一直等 EOF ⇒ **门可无限挂住、300s 上限形同虚设**（本卡实证）。
        timed_out = True
        _kill_tree(proc)
        rc = 124
        try:
            out, err = proc.communicate(timeout=10)
        except subprocess.TimeoutExpired:
            out, err = "", ""   # 树仍没收干净：照样判红，绝不许挂住
    if timed_out:
        how = ("树终止已被自测关闭，走兜底" if _TREE_KILL_DISABLED
               else "已按进程树终止")
        text = ["TIMEOUT %ss（%s）" % (timeout, how)]
        fail_lines = list(text)
    else:
        all_lines = ((out or "") + (err or "")).strip().splitlines()
        text = all_lines[-1:] or [""]
        # A0：**多条**诊断行单独存（`tail` 保持单行，打印布局不变）
        fail_lines = _failure_lines(all_lines)
    return {"name": name, "argv": list(argv), "rc": rc,
            "elapsed_s": round(time.time() - t0, 1), "tail": text[0][:160],
            "fail_lines": fail_lines, "timed_out": timed_out}


DOC_ANCHOR_REL = "docs/real-machine-window-plan-20261025.md"

# 卡 `openmir2-goal-gate-count-anchor`：同一块文档里的另外两行也要机判——
#   ① `**N 条断言 N 通过**`（goal_gate selftest 的实跑条数）；
#   ② `**N suites，running R = passed P + ignored I**（`<tip>` 实测）`（cargo 三元组）。
# ② 的数值来自**测试车道的实测证据文件**（不在这里跑 workspace：那是几分钟量级）。
# 证据缺失 / 格式不认识 / 该 tip 没有条目 / 该条目 rc≠0 ⇒ **rc=2 判不了**（不是绿，也不是红）。
DOC_EVIDENCE_REL = ("tester", "last-workspace-test.json")
DOC_EVIDENCE_FORMAT = "mir2-tester-workspace-evidence/1"


def _clean_git_env():
    """去掉会让 `git -C <repo>` 指错仓库的变量（与 docs_delivery_gate 同口径）。"""
    drop = {"GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR",
            "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES"}
    return {k: v for k, v in os.environ.items() if k not in drop}


def _git_common_dir(repo):
    """返回 `<repo>` 的 git 公共目录（跨 worktree 共享）；拿不到 ⇒ None。"""
    try:
        p = subprocess.run(["git", "-C", str(repo), "rev-parse",
                            "--path-format=absolute", "--git-common-dir"],
                           capture_output=True, text=True, timeout=30,
                           env=_clean_git_env())
    except (OSError, subprocess.SubprocessError):
        return None
    out = (p.stdout or "").strip()
    return out if p.returncode == 0 and out else None


def _default_evidence_path(repo):
    gcd = _git_common_dir(repo)
    return os.path.join(gcd, *DOC_EVIDENCE_REL) if gcd else None


def _run_goal_assertion_count(repo, goal_cmd=None):
    """跑 `goal_gate selftest` 取**实跑**断言数；任何失败 ⇒ `(None, 原因)`，由调用方判 rc=2。"""
    if goal_cmd is None:
        tool = os.path.normpath(os.path.join(
            os.path.dirname(os.path.abspath(__file__)), "..", "goal", "goal_gate.py"))
        goal_cmd = [sys.executable, "-I", "-B", tool, "selftest"]
    try:
        p = subprocess.run(list(goal_cmd), cwd=str(repo), capture_output=True,
                           text=True, timeout=120)
    except (OSError, subprocess.SubprocessError) as ex:
        return None, "`goal_gate selftest` 跑不起来（%s）" % ex
    if p.returncode != 0:
        return None, "`goal_gate selftest` rc=%d（判不了，不是红）" % p.returncode
    m = re.search(r"(\d+)\s*条断言[，,]\s*(\d+)\s*通过", p.stdout or "")
    if not m:
        return None, "解析不到 `N 条断言 N 通过`（判不了）"
    total, passed = int(m.group(1)), int(m.group(2))
    if total != passed:
        return None, "`goal_gate selftest` 自报 %d 条断言但只过 %d 条（判不了）" % (total, passed)
    return total, ""


def _tip_distance(repo, tip):
    """info 用：证据 tip 到 HEAD 之间有多少个提交；查不到 ⇒ None。

    **只作显示、绝不判红**（review/Leader：窗口值守要看得见「这是几个提交前的数」，
    但每次合并都会拉开距离，若据此判红就会逼人放松判据）。
    """
    try:
        p = subprocess.run(["git", "-C", str(repo), "rev-list", "--count", tip + "..HEAD"],
                           capture_output=True, text=True, timeout=30, env=_clean_git_env())
    except (OSError, subprocess.SubprocessError):
        return None
    try:
        return int((p.stdout or "").strip())
    except ValueError:
        return None


def _load_evidence(path):
    """读测试车道的 workspace 证据文件；`(entries, 原因)`，第二个非空即判不了。"""
    if not path:
        return None, "定位不到证据文件（拿不到 git 公共目录？）"
    if not os.path.isfile(path):
        return None, "证据文件缺失：%s" % path
    try:
        with open(path, encoding="utf-8") as fh:
            d = json.load(fh)
    except (OSError, ValueError) as ex:
        return None, "证据文件读不了（%s）：%s" % (path, ex)
    if not isinstance(d, dict) or d.get("format") != DOC_EVIDENCE_FORMAT:
        return None, "证据文件格式不认识：%r（要 %s）" % (
            d.get("format") if isinstance(d, dict) else d, DOC_EVIDENCE_FORMAT)
    entries = d.get("entries")
    if not isinstance(entries, dict):
        return None, "证据文件缺 entries（%s）" % path
    return entries, ""


#: 本门自身在仓库内的路径：认树 tip 复核 = `git show <tip>:<该路径>` 后按 AST 数 `REGISTRY`。
_GATE_SELF_REL = "tools/hygiene/tool_selftest_gate.py"
_TIP_HEX_RE = re.compile(r"^[0-9a-f]{7,40}$")
#: 「认树 tip `<hex>`」标记：与锚同行、在第一个历史标记之前（锚前锚后都认）。
_TIP_MARK_PAT = r"认树\s*tip\s*`([0-9a-f]{7,40})`"
#: ①②两类锚的原文。`check_doc_anchors`（判）与 `sync_doc_anchors`（回填）**必须共用同一份正则**，
#: 否则「门认的锚」与「回填改的字」会各说各话。分隔符捕获成组，回填时原样放回。
_N_GREEN_RE = re.compile(r"\*\*(\d+)(\s*项全绿)\*\*")
_N_SLASH_RE = re.compile(r"\*\*(\d+)(\s*项\s*/\s*清点)")
_TRI_RE = re.compile(r"清点(\s*\*{0,2}\s*)(\d+)(\s*=\s*)(\d+)(\s*\+\s*)(\d+)(\s*\+\s*)(\d+)")
_DOC_HISTORY_MARKERS = ("历史", "此前", "原始记录", "当时", "曾")


def registry_counts_in_source(src):
    """按 AST 数**一份门源码**里的 `len(REGISTRY)` / `len(OUT_OF_SCOPE)`（**不执行**那份代码）。

    返回 `{"items", "out_scope", "names"}`；只认模块顶层的字面量赋值
    （`REGISTRY = [(…), …]`、`OUT_OF_SCOPE = {…}`），认不出来 ⇒ `ValueError`。
    认树 tip 多半是旧提交——为了数个数去 import 历史代码是没必要的执行面。
    2026-12-05 实测：本文件自 2026-10-25 落地以来、沿 first-parent 历史的 43 个版本，AST 计数与
    导入计数逐一相等（卡 anchor-freshness-baseline §5.4；期间 REGISTRY 条数有过 36 种取值）。
    """
    tree = ast.parse(src)
    counts, names = {}, []
    for node in tree.body:
        if not (isinstance(node, ast.Assign) and len(node.targets) == 1
                and isinstance(node.targets[0], ast.Name)):
            continue
        name = node.targets[0].id
        if name == "REGISTRY" and "items" not in counts:
            if not isinstance(node.value, ast.List):
                raise ValueError("REGISTRY 不是字面量列表")
            for elt in node.value.elts:
                first = (elt.elts[0].value
                         if isinstance(elt, ast.Tuple) and elt.elts
                         and isinstance(elt.elts[0], ast.Constant) else None)
                if not isinstance(first, str):
                    raise ValueError("REGISTRY 里有非常量名字的条目")
                names.append(first)
            counts["items"] = len(node.value.elts)
        elif name == "OUT_OF_SCOPE" and "out_scope" not in counts:
            if not isinstance(node.value, ast.Dict):
                raise ValueError("OUT_OF_SCOPE 不是字面量字典")
            counts["out_scope"] = len(node.value.keys)
    if "items" not in counts or "out_scope" not in counts:
        raise ValueError("源码里找不到 REGISTRY / OUT_OF_SCOPE 的字面量赋值")
    counts["names"] = names
    return counts


def _rm_tree(path):
    """删目录树。Windows 下 git 对象是只读文件，`rmtree(ignore_errors=True)` 会**静默留下**它们
    ⇒ 先去掉只读位再删（R3o 牙的临时仓库用）。"""
    for root, _dirs, files in os.walk(path):
        for name in files:
            try:
                os.chmod(os.path.join(root, name), stat.S_IWRITE)
            except OSError:
                pass
    shutil.rmtree(path, ignore_errors=True)


def _tip_is_ancestor(repo, tip):
    """`tip` 是否 `HEAD` 的祖先（`git merge-base --is-ancestor`）：True / False；git 判不了 ⇒ None。"""
    try:
        p = subprocess.run(["git", "-C", str(repo), "merge-base", "--is-ancestor", tip, "HEAD"],
                           capture_output=True, timeout=30, env=_clean_git_env())
    except (OSError, subprocess.SubprocessError):
        return None
    if p.returncode == 0:
        return True
    if p.returncode == 1:
        return False
    return None


def registry_counts_at(repo, tip):
    """认树 tip 那棵树的实况：`({"items","out_scope","names"}, "")`；拿不到 ⇒ `(None, 原因)`。

    三步，任一步不满足都是「判不了」（调用方记 rc=2，**不许落成 PASS**）：
      ① `tip` 是 7–40 位小写 hex；
      ② `git -C <repo> show <tip>:<本门路径>` 取得到（提交在仓内、那棵树上有本门）且数得出
         `REGISTRY` / `OUT_OF_SCOPE`——取数只有 `git show` + AST，**不执行任何历史代码**；
      ③ **tip 是 `HEAD` 的祖先**——认树锚只能指「已经在当前历史里」的树；指到别的分支、
         或被 rebase 掉的旧提交上，数字对得上也不算数。
    """
    tip = str(tip or "")
    if not _TIP_HEX_RE.match(tip):
        return None, "认树 tip %r 不是 7–40 位小写 hex" % tip
    try:
        p = subprocess.run(["git", "-C", str(repo), "show", "%s:%s" % (tip, _GATE_SELF_REL)],
                           capture_output=True, timeout=30, env=_clean_git_env())
    except (OSError, subprocess.SubprocessError) as ex:
        return None, "`git show %s:%s` 跑不起来（%s）" % (tip, _GATE_SELF_REL, ex)
    if p.returncode != 0 or not p.stdout:
        return None, "认树 tip `%s` 取不到 `%s`（提交不在本仓历史里，或那棵树上还没有本门）" % (
            tip, _GATE_SELF_REL)
    try:
        counts = registry_counts_in_source(p.stdout.decode("utf-8"))
    except (ValueError, SyntaxError, UnicodeDecodeError) as ex:
        return None, "认树 tip `%s` 的门源码数不出 REGISTRY（%s）" % (tip, ex)
    ancestor = _tip_is_ancestor(repo, tip)
    if ancestor is None:
        return None, "认树 tip `%s` 判不了是否 HEAD 的祖先（`git merge-base --is-ancestor` 跑不起来）" % tip
    if not ancestor:
        return None, ("认树 tip `%s` 不是 HEAD 的祖先（指到了别的分支 / 被 rebase 掉的旧提交）⇒ 判不了"
                      % tip)
    return counts, ""


def check_doc_anchors(repo, evidence_path=None, goal_cmd=None, tip_resolver=None):
    """R3（卡 openmir2-tool-gate-teeth-residuals）+ F1/F2（review 92f425e9 / Leader 活锚地板）。

    开窗当天会**照抄三处渲染**里的数字确认「开的就是预期那棵树」：
      ① 表行：`⇒ **N 项全绿**；`
      ② 正文：`⇒ **N 项全绿**；… 清点 **M = N + K + 0**`
      ③ 提示行：`（**N 项 / 清点 M = N + K + 0**）`
    只机判其中一种时，另两种各说各话而门仍绿（review F1：把表行改成 99 仍 rc=0）⇒ 现在**三处都收**：
    所有 `N 项(全绿|/)` 命中都必须相等，所有 `清点 M = N + K + Z` 命中都必须相等。

    **认树 tip 绑定（卡 anchor-freshness-baseline，2026-12-05）**：①②两类的活锚写的是**认树 tip
    那棵树的实况**，不再是 HEAD 实况——每个活锚所在行、第一个历史标记之前必须有
    「认树 tip `<hex>`」标记，三处必须指同一个 tip；本函数按 tip 复核（[`registry_counts_at`]：
    `git show` 该提交的本门源码 + AST 数 `REGISTRY`，不执行历史代码；tip 必须是 `HEAD` 的祖先）。
    三态：
      * **PASS**：N == tip 的 `len(REGISTRY)` 且三元组 == `(items + out_scope, items, out_scope, 0)`；
        行尾 info 报 `HEAD 实况 M 项（认树 tip <短 sha> 之后 +k）`。
      * **FAIL（rc=1）**：数字与 tip 实况不一致；或三处 tip 不同。
      * **NEED（rc=2，判不了）**：活锚没有 tip 标记；tip 不在仓内 / 取不到 / 不是 `HEAD` 的祖先。
    **REGISTRY 之后加/删条目不判红**（只进 info）——认树锚是「开窗当天认树」用的；并行车道每加
    一个自测就改同三行，正是 2026-12-02 合并 7f42f596b 在冲突消解里丢掉 +1（文档 80/85 对
    REGISTRY 81 项）的成因。与 ⑤ cargo 锚「标注测量 tip、距 HEAD 只报 info」同一口径。
    开窗前用 `--sync-doc-anchors` 刷新认树 tip。范围只限 ①② 两类（④ 断言数类仍是 HEAD 实跑口径）。

    **历史叙事跳过 + 活锚地板**：紧邻前文出现「历史 / 此前 / 原始记录 / 当时 / 曾」的命中是**记录、不是锚**，
    跳过；但**每一类在排除之后都必须仍有 ≥1 处活锚**——某类被排除到空 ⇒ **rc=2 判不了**
    （否则「历史」两个字就成了新的万能挡箭牌，和 `LEGACY_MARK_RE` 同族）。
    被排除的条数与行号**打印在输出里**，让「跳过清单变长」可见。

    **排除项必须严格小于现值**（两类计数只增）：`排除的 N < 认树 tip 的 len(REGISTRY)`、
    `排除的 M < tip 的 total`（tip 判不了时退回 HEAD 实况，伪造照样抓得到）。
    否则「把写错的锚加个『历史』前缀」就能躲进排除集（review 实测：`历史：**53 项全绿**` 曾 rc=0）。
    若某天计数真的缩水，别用「历史」标记写法——把旧值写成不带标记的叙述，或改这份 docstring 的契约。

    **另外两类（卡 openmir2-goal-gate-count-anchor）**，同一块文档、同一套「历史排除 + 活锚地板」口径：
      ④ `**N 条断言 N 通过**` —— 与 `goal_gate selftest` 的**实跑**条数比对；跑不起来 / 解析不到 ⇒ **rc=2**。
      ⑤ `**N suites，running R = passed P + ignored I**（`<tip>` 实测）` —— 先自洽（R = P + I），
         再与测试车道的证据文件（`<git-common-dir>/tester/last-workspace-test.json`，
         format `mir2-tester-workspace-evidence/1`）里**该 tip** 的实测比。
         证据缺失 / 格式不认识 / 该 tip 无条目 / 该条目 `rc≠0` ⇒ **rc=2**（判不了 ≠ 绿）。
         ⑤ 的锚**必须标注测量 tip**，否则无从对账 ⇒ 也判 rc=2。
    """
    path = os.path.join(str(repo), DOC_ANCHOR_REL)
    if not os.path.isfile(path):
        return 2, "认树锚文档缺失：%s" % DOC_ANCHOR_REL
    with open(path, encoding="utf-8", errors="replace") as fh:
        text = fh.read()
    # 早绑定：`_dist_note()` 在「伪造历史」那条提前返回里也会调用，别让 `wrong` 未绑定。
    missing, wrong = [], []
    n_items = len(REGISTRY)          # HEAD（本进程）实况——只用于 info 与 tip 判不了时的兜底
    total = len(inventory_rows())

    _HISTORY_MARKERS = _DOC_HISTORY_MARKERS

    def _is_history(pos):
        # **行内**判定：标记必须与数字在同一行（早期版本看前 40 字符，会误伤下一行——review 的
        # `历史：**51 项全绿**` 下一行的三元组被连带当成历史）。
        line_start = text.rfind(chr(10), 0, pos) + 1
        return any(w in text[line_start:pos] for w in _HISTORY_MARKERS)

    def _lineno(pos):
        return text.count("\n", 0, pos) + 1

    n_all = [(int(m.group(1)), m.start()) for m in _N_GREEN_RE.finditer(text)]
    n_all += [(int(m.group(1)), m.start()) for m in _N_SLASH_RE.finditer(text)]
    tri_all = [((int(m.group(2)), int(m.group(4)), int(m.group(6)), int(m.group(8))), m.start())
               for m in _TRI_RE.finditer(text)]

    n_live = [(v, p) for v, p in n_all if not _is_history(p)]
    tri_live = [(v, p) for v, p in tri_all if not _is_history(p)]
    n_excl = [p for _v, p in n_all if _is_history(p)]
    tri_excl = [p for _v, p in tri_all if _is_history(p)]

    # ---- 认树 tip 绑定（卡 anchor-freshness-baseline，2026-12-05）----
    # ①②两类的活锚声明的是「认树 tip 那棵树的实况」：每个活锚所在行、第一个历史标记之前必须有
    # 「认树 tip `<hex>`」标记，三处指同一个 tip。取数走 `tip_resolver`（缺省 = git show + AST +
    # 祖先校验，见 registry_counts_at；自测注入合成解析器，不看真实仓库）。
    resolve_tip = tip_resolver or registry_counts_at

    def _tip_of(pos):
        """锚所在行、第一个历史标记之前的「认树 tip `<hex>`」；没有 ⇒ None（锚前锚后都认）。"""
        ls = text.rfind(chr(10), 0, pos) + 1
        le = text.find(chr(10), pos)
        line = text[ls:(len(text) if le < 0 else le)]
        cut = len(line)
        for w in _HISTORY_MARKERS:
            i = line.find(w)
            if 0 <= i < cut:
                cut = i
        m = re.search(_TIP_MARK_PAT, line[:cut])
        return m.group(1) if m else None

    tip_lines, no_tip = {}, []
    for _v, p in n_live + tri_live:
        _t = _tip_of(p)
        if _t is None:
            no_tip.append(_lineno(p))
        else:
            tip_lines.setdefault(_t, []).append(_lineno(p))
    anchor_tip = next(iter(tip_lines)) if len(tip_lines) == 1 else None
    anchored, anchor_err = None, ""
    if anchor_tip is not None and not no_tip:
        anchored, anchor_err = resolve_tip(repo, anchor_tip)
    # 对账基准 = 认树 tip 的实况；tip 判不了时退回 HEAD 实况（伪造历史的判定要有数可比；
    # 「判不了」在下面照样点名为 rc=2，不会被这里放过去）。
    base_n = anchored["items"] if anchored else n_items
    base_m = (anchored["items"] + anchored["out_scope"]) if anchored else total

    # **伪造历史**（review：多锚情形下的洞）：把写错的锚前缀加个『历史』就能躲进排除集。
    # 排除项必须**严格小于**现值——本卡两类计数都是只增的，真历史值（47/48、52=47+5+0）都小于现值；
    # 出现「排除项 ≥ 现值」只可能是伪造（或计数真的缩过水，那就别用历史标记写法，见 docstring）。
    forged = []
    for v, p in n_all:
        if _is_history(p) and v >= base_n:
            forged.append("N 类排除项 %d ≥ 现值 %d（行 %d）⇒ 不能当历史" % (v, base_n, _lineno(p)))
    for t, p in tri_all:
        if _is_history(p) and t[0] >= base_m:
            forged.append("三元组类排除项 M=%d ≥ 现值 %d（行 %d）⇒ 不能当历史"
                          % (t[0], base_m, _lineno(p)))

    # ---- ④ 断言数类 / ⑤ cargo 三元组类（卡 openmir2-goal-gate-count-anchor）----
    # 这两类与上面两类**同一块文档**：历史排除 + 活锚地板 + 「排除项必须能证成历史」同口径。
    ga_all = [(int(m.group(1)), int(m.group(2)), m.start()) for m in re.finditer(
        r"\*\*(\d+)\s*条断言\s*(\d+)\s*通过\*\*", text)]
    car_all = []
    for m in re.finditer(
            r"(\d+)\s*suites?[，,]\s*running\s+(\d+)\s*=\s*passed\s+(\d+)\s*\+\s*ignored\s+(\d+)",
            text):
        ls = text.rfind(chr(10), 0, m.start()) + 1
        le = text.find(chr(10), m.end())
        le = len(text) if le < 0 else le
        tm = re.search(r"`([0-9a-f]{7,40})`", text[ls:le])
        car_all.append((tuple(int(x) for x in m.groups()), m.start(),
                        tm.group(1) if tm else None))

    ga_live = [x for x in ga_all if not _is_history(x[2])]
    car_live = [x for x in car_all if not _is_history(x[1])]
    ga_excl = [x[2] for x in ga_all if _is_history(x[2])]
    car_excl = [x[1] for x in car_all if _is_history(x[1])]

    # ④ 实跑值：**可失败**地取（A2）——跑不起来 / 解析不到 / 自报通过数不等 ⇒ (None, 原因) ⇒ rc=2。
    # 有锚就取（**即使活锚为空**）：伪造历史（排除值 ≥ 实跑值）要先有实跑值才判得了。
    ga_actual, ga_err = (None, "")
    if ga_all:
        ga_actual, ga_err = _run_goal_assertion_count(repo, goal_cmd)
    # ⑤ 证据：只在有带 tip 的活锚时才读（否则在「活锚为空 / 无 tip」处已判 rc=2）。
    entries, ev_err = (None, "")
    if car_live and any(tip for _t, _p, tip in car_live):
        entries, ev_err = _load_evidence(
            evidence_path if evidence_path is not None else _default_evidence_path(repo))

    # 伪造历史（④）：排除值 ≥ 实跑值 ⇒ 只可能是把写错的锚加个「历史」前缀躲进来。
    if ga_actual is not None:
        for a, _b, p in ga_all:
            if _is_history(p) and a >= ga_actual:
                forged.append("断言数类排除项 %d ≥ 实跑 %d（行 %d）⇒ 不能当历史"
                              % (a, ga_actual, _lineno(p)))
    # 伪造历史（⑤）：排除行与活锚**同一 tip** 但数值不同 ⇒ 自相矛盾，不能当历史。
    _live_by_tip = {}
    for _t, _p, _tip in car_live:
        if _tip:
            _live_by_tip.setdefault(_tip, _t)
    for t, p, tip in car_all:
        if _is_history(p) and tip in _live_by_tip and t != _live_by_tip[tip]:
            forged.append("cargo 类排除项与活锚同一 tip `%s` 但数值不同（行 %d）⇒ 不能当历史"
                          % (tip, _lineno(p)))

    def _dist_note():
        """info：每个活锚的 tip 距 HEAD 多少个提交（查不到就不显示，绝不判红）。"""
        seen, parts = set(), []
        for _t, _p, tip in car_live:
            if not tip or tip in seen:
                continue
            seen.add(tip)
            d = _tip_distance(repo, tip)
            if d is not None:
                parts.append("证据 tip `%s` 距 HEAD %d 个提交（info，不判红）" % (tip, d))
        # 认树锚：**HEAD 实况与认树 tip 的差**——登记项加/删不判红，只在这里可见。
        # `HEAD 实况 M 项（认树 tip <短 sha> 之后 +k[：`新增名`…]）`。
        if anchored is not None:
            head_names = [nm for nm, _a, _s in REGISTRY]
            tip_names = set(anchored["names"])
            changed = ([nm for nm in head_names if nm not in tip_names]
                       + [nm for nm in anchored["names"] if nm not in set(head_names)])
            parts.append("HEAD 实况 %d 项（认树 tip %s 之后 %+d%s）"
                         % (n_items, anchor_tip[:9], n_items - anchored["items"],
                            ("：" + "、".join("`%s`" % nm for nm in changed)) if changed else ""))
        if anchor_tip is not None:
            d = _tip_distance(repo, anchor_tip)
            if d is not None:
                parts.append("认树 tip `%s` 距 HEAD %d 个提交（info，不判红）" % (anchor_tip, d))
        return ("；" + "；".join(parts)) if parts else ""

    def _excl_note():
        parts = []
        for name, exc in (("N 类", n_excl), ("三元组类", tri_excl),
                          ("断言数类", ga_excl), ("cargo 类", car_excl)):
            if exc:
                parts.append("%s排除历史 %d 处（行 %s）"
                             % (name, len(exc), ",".join(str(_lineno(p)) for p in exc[:8])))
        return ("；" + "；".join(parts)) if parts else ""

    if forged:
        return 1, "；".join(forged) + _excl_note() + _dist_note()

    if not n_live:
        why = ("所有 N 类锚都被历史排除（共 %d 处）⇒ 该类失去判据" % len(n_all)) if n_all \
            else "找不到任何「**N 项全绿**」或「**N 项 / 清点」锚"
        missing.append("N 类活锚为空：" + why)
    if not tri_live:
        why = ("所有三元组锚都被历史排除（共 %d 处）⇒ 该类失去判据" % len(tri_all)) if tri_all \
            else "找不到任何「清点 M = N + K + 0」锚"
        missing.append("三元组类活锚为空：" + why)
    # ---- ①② 两类按认树 tip 对账（三态见 docstring）----
    if no_tip:
        missing.append("N/三元组类活锚没有标注认树 tip（行 %s）⇒ 无从对账（开窗前 `--sync-doc-anchors`）"
                       % ",".join(str(x) for x in sorted(set(no_tip))))
    if len(tip_lines) > 1:
        wrong.append("认树 tip 不一致（三处渲染必须指同一棵树）：%s" % "；".join(
            "`%s`（行 %s）" % (t, ",".join(str(x) for x in ls))
            for t, ls in sorted(tip_lines.items())))
    if anchor_tip is not None and anchored is None:
        missing.append("认树锚判不了：%s" % anchor_err)
    if anchored is not None:
        for v in sorted({v for v, _p in n_live}):
            if v != anchored["items"]:
                wrong.append("`N 项` 锚写作 %d，认树 tip `%s` 实况 len(REGISTRY)=%d"
                             % (v, anchor_tip, anchored["items"]))
        want = (anchored["items"] + anchored["out_scope"], anchored["items"], anchored["out_scope"], 0)
        for t in sorted({v for v, _p in tri_live}):
            if t != want:
                wrong.append("清点锚写作 %d = %d + %d + %d，认树 tip `%s` 实况 %d = %d + %d + %d"
                             % (t + (anchor_tip,) + want))

    # ④ 断言数类：地板 → 实跑可失败 → 文档值必等于实跑值。
    if not ga_live:
        why = ("所有「N 条断言」锚都被历史排除（共 %d 处）⇒ 该类失去判据" % len(ga_all)) if ga_all             else "找不到任何「**N 条断言 N 通过**」锚"
        missing.append("断言数类活锚为空：" + why)
    elif ga_actual is None:
        missing.append("断言数类判不了：" + ga_err)
    else:
        for a, b, p in ga_live:
            if a != b:
                wrong.append("「N 条断言 N 通过」自相矛盾（行 %d）：%d ≠ %d"
                             % (_lineno(p), a, b))
            elif a != ga_actual:
                wrong.append("「N 条断言」锚写作 %d（行 %d），`goal_gate selftest` 实跑 %d"
                             % (a, _lineno(p), ga_actual))

    # ⑤ cargo 三元组类：地板 → 每个活锚必须带 tip → 自洽 → 证据可查且数值一致。
    if not car_live:
        why = ("所有 cargo 三元组锚都被历史排除（共 %d 处）⇒ 该类失去判据" % len(car_all)) if car_all             else "找不到任何「N suites，running R = passed P + ignored I」锚"
        missing.append("cargo 类活锚为空：" + why)
    else:
        for t, p, tip in car_live:
            if t[1] != t[2] + t[3]:
                wrong.append("cargo 三元组不自洽（行 %d）：running %d ≠ passed %d + ignored %d"
                             % (_lineno(p), t[1], t[2], t[3]))
            if not tip:
                missing.append("cargo 锚没有标注测量 tip（行 %d）⇒ 无从与证据对账"
                               % _lineno(p))
        if entries is None:
            missing.append("cargo 类判不了：" + (ev_err or "没有带 tip 的 cargo 锚，无从读证据"))
        else:
            for t, p, tip in car_live:
                if not tip:
                    continue
                keys = [k for k in entries if str(k).startswith(tip)]
                if not keys:
                    missing.append("证据里没有 tip `%s` 的实测（行 %d）⇒ 证据缺失/过期"
                                   % (tip, _lineno(p)))
                    continue
                if len(keys) > 1:
                    missing.append("证据里 tip 前缀 `%s` 命中 %d 个条目（行 %d）⇒ 判不了"
                                   % (tip, len(keys), _lineno(p)))
                    continue
                e = entries[keys[0]]
                if isinstance(e, dict) and all(
                        isinstance(e.get(k), int) for k in ("suites", "running", "passed", "ignored"))                         and e["running"] != e["passed"] + e["ignored"]:
                    # **证据不自洽 = 证据坏了**（不是文档写错）⇒ rc=2 判不了，不许拿它去判别人。
                    missing.append("证据条目（`%s`）不自洽：running %d ≠ passed %d + ignored %d "
                                   "⇒ 坏证据，判不了" % (tip, e["running"], e["passed"], e["ignored"]))
                    continue
                if not isinstance(e, dict) or not all(
                        isinstance(e.get(k), int) for k in ("suites", "running", "passed", "ignored")):
                    missing.append("证据条目（`%s`）缺字段或字段不是整数 ⇒ 坏证据，判不了" % tip)
                    continue
                if e.get("rc") not in (0, "0"):
                    missing.append("tip `%s` 的实测 rc=%r（行 %d）⇒ 失败的实跑不能当证据"
                                   % (tip, (e or {}).get("rc") if isinstance(e, dict) else e,
                                      _lineno(p)))
                    continue
                for idx, name in enumerate(("suites", "running", "passed", "ignored")):
                    if e.get(name) != t[idx]:
                        wrong.append("cargo 锚 %s 写作 %d（行 %d），证据（`%s`）是 %r"
                                     % (name, t[idx], _lineno(p), tip, e.get(name)))
    # 距离 info 在**判定之前**求值：info 通道自己若写错（比如被改成往 wrong 里塞），
    # 必须能在下面的 rc 判定里体现出来，而不是在 return 表达式里算完就丢。
    _dist = _dist_note()
    if missing:
        return 2, "；".join(missing + wrong) + _excl_note() + _dist
    if wrong:
        return 1, "；".join(wrong) + _excl_note() + _dist
    if anchored is None:
        # 理论上不可达（上面 missing 已点名「没有标注 tip / 判不了」）；兜底也不许落成 PASS。
        return 2, "认树锚判不了：没有可对账的认树 tip" + _excl_note() + _dist
    return 0, ("认树锚一致：认树 tip `%s` ⇒ %d 项 / 清点 %d = %d + %d + 0（N 活 %d/共 %d、三元组活 %d/共 %d、"
               "断言数活 %d/共 %d=实跑 %s、cargo 活 %d/共 %d）%s"
               % (anchor_tip[:9], anchored["items"],
                  anchored["items"] + anchored["out_scope"], anchored["items"], anchored["out_scope"],
                  len(n_live), len(n_all), len(tri_live), len(tri_all),
                  len(ga_live), len(ga_all), ga_actual, len(car_live), len(car_all),
                  _excl_note() + _dist))


def _live_region(line):
    """一行里「第一个历史标记之前」的部分——活锚只可能落在这里（与 check_doc_anchors 同口径）。"""
    cut = len(line)
    for w in _DOC_HISTORY_MARKERS:
        i = line.find(w)
        if 0 <= i < cut:
            cut = i
    return line[:cut]


def rewrite_doc_anchors(text, counts, tip):
    """把认树锚文档里的活锚数字与「认树 tip」改成 `counts` / `tip` 的实况。返回 `(新文本, [拒改原因])`。

    **只改机器所有的部分**：`**N 项全绿**`、`**N 项 / 清点 …**`、`清点 M = N + K + 0` 里的数字，
    以及**已有**「认树 tip `<hex>`」标记里的 hex。历史叙事（第一个「此前 / 历史 / …」标记之后的）
    一个字不动；行尾形态原样保留。正则与 `check_doc_anchors` 共用（`_N_GREEN_RE` 等），
    保证「门认的锚」就是「回填改的字」。

    活锚所在行的活区里没有 tip 标记 ⇒ **不猜插入位置**：整份拒改并点名行号——标记格式由卡
    anchor-freshness-baseline 一次定型，新增渲染请先手工补标记。
    """
    items, out_scope = counts["items"], counts["out_scope"]
    total = items + out_scope
    problems, lines = [], text.splitlines(keepends=True)
    for idx, line in enumerate(lines):
        core = line.rstrip("\r\n")
        ending = line[len(core):]
        region = _live_region(core)
        rest = core[len(region):]
        if not (_N_GREEN_RE.search(region) or _N_SLASH_RE.search(region)
                or _TRI_RE.search(region)):
            continue
        if not re.search(_TIP_MARK_PAT, region):
            problems.append("行 %d 的活锚没有「认树 tip」标记（请先手工补标记，回填不猜位置）" % (idx + 1))
            continue
        region = _N_GREEN_RE.sub(lambda m: "**%d%s**" % (items, m.group(2)), region)
        region = _N_SLASH_RE.sub(lambda m: "**%d%s" % (items, m.group(2)), region)
        region = _TRI_RE.sub(
            lambda m: "清点%s%d%s%d%s%d%s%d" % (m.group(1), total, m.group(3), items,
                                               m.group(5), out_scope, m.group(7), 0),
            region)
        region = re.sub(r"(认树\s*tip\s*`)[0-9a-f]{7,40}(`)",
                        lambda m: m.group(1) + tip + m.group(2), region)
        lines[idx] = region + rest + ending
    if problems:
        return text, problems
    return "".join(lines), []


def sync_doc_anchors(repo, tip=None, write=False, resolver=None):
    """把认树锚文档的三处活锚回填成 `tip`（默认 `HEAD`）那棵树的实况。返回 `(rc, 说明, diff)`。

    * rc **0**：已一致（无需写）或已写盘；rc **1**：需要回填但未写（默认只出 diff——**先看清
      diff 再加 `--write`**）；rc **2**：判不了 / 拒改（文件未动）。
    * 只写 `DOC_ANCHOR_REL` 一个文件，且只在 `write=True` 且确有变化时写；写入范围见
      [`rewrite_doc_anchors`]（三处数字 + tip，历史说明不动）。
    * 实况取法与门同一口径（[`registry_counts_at`]：git show + AST + 祖先校验），所以这里回填的
      数字正是门随后要复核的数字。认树 tip 建议取**合并目标**的 tip（稳定祖先）——取尚未合并的
      车道提交，rebase 之后它就不再是 HEAD 的祖先，门会判 NEED。
    """
    path = os.path.join(str(repo), DOC_ANCHOR_REL)
    if not os.path.isfile(path):
        return 2, "认树锚文档缺失：%s" % DOC_ANCHOR_REL, None
    resolve = resolver or registry_counts_at
    if tip is None:
        try:
            p = subprocess.run(["git", "-C", str(repo), "rev-parse", "HEAD"],
                               capture_output=True, text=True, timeout=30, env=_clean_git_env())
        except (OSError, subprocess.SubprocessError) as ex:
            return 2, "取不到 HEAD（%s）" % ex, None
        tip = (p.stdout or "").strip() if p.returncode == 0 else ""
        if not re.fullmatch(r"[0-9a-f]{40}", tip):
            return 2, "取不到 HEAD（`git rev-parse HEAD` rc=%s）⇒ 请用 --tip 指定" % p.returncode, None
    tip = str(tip).lower()
    counts, why = resolve(repo, tip)
    if counts is None:
        return 2, "认树锚判不了：%s" % why, None
    with open(path, encoding="utf-8", newline="") as fh:
        raw = fh.read()
    new, problems = rewrite_doc_anchors(raw, counts, tip)
    if problems:
        return 2, "拒改（文件未动）：" + "；".join(problems), None
    summary = "认树 tip `%s` ⇒ %d 项 / 清点 %d = %d + %d + 0" % (
        tip, counts["items"], counts["items"] + counts["out_scope"], counts["items"], counts["out_scope"])
    if new == raw:
        return 0, "认树锚已是 %s（%s 无需改动）" % (summary, DOC_ANCHOR_REL), None
    diff = "".join(difflib.unified_diff(
        raw.splitlines(keepends=True), new.splitlines(keepends=True),
        fromfile=DOC_ANCHOR_REL, tofile=DOC_ANCHOR_REL + "（回填后）", n=0))
    if not write:
        return 1, "需要回填：%s（未写盘：看过下面的 diff 没问题再加 --write）" % summary, diff
    with open(path, "w", encoding="utf-8", newline="") as fh:
        fh.write(new)
    return 0, "已回填：%s（%s）" % (summary, DOC_ANCHOR_REL), diff


def run(repo, only=None, skip=None, timeout=300, total_timeout=1200,
        check_inventory=True):
    suppress_hard_error_dialogs()
    only = set(only or [])
    skip = set(skip or [])
    # 未知条目的 rc=2 由 main() 前置校验（F4：原先这里还有一条不可达的 raise）
    results = []
    deadline = (time.time() + total_timeout) if total_timeout and total_timeout > 0 else None
    # **卡 `openmir2-tool-gate-budget-under-load`**：总墙钟是否真的耗尽（而非工具失败）。
    budget_exhausted = False
    for name, argv, _slow in REGISTRY:
        if only and name not in only:
            continue
        if name in skip:
            print("SKIP %-24s（--skip 显式跳过）" % name)
            results.append({"name": name, "skipped": True})
            continue
        # 卡 `openmir2-tool-gate-self-item-timeout-budget`：单项显式预算（ITEM_TIMEOUTS）
        # 优先于全局 `--timeout`；没有显式预算的项行为与旧实现逐字节一致（item_budget == timeout）。
        item_budget = ITEM_TIMEOUTS.get(name, timeout)
        eff = item_budget
        if deadline is not None:
            remaining = deadline - time.time()
            if remaining <= 0:
                # 总墙钟兜底：没跑到的项判「判不了」（NEED, rc=2）并点名——「跑没跑完」必须可
                # 区分，不许静默退出、更不许挂住（卡 openmir2-tool-selftest-gate 的 F5）。
                # **卡 `openmir2-tsg-tooth8-wallclock-flake`（A1-③）**：批量 + 并发负载把外层
                # 预算吃尽时，被 deadline 钳掉的**慢项不是工具缺陷**——按本文件 rc 口径
                #（:33「判不了 ≠ 证伪」）记 NEED 而不是 FAIL。
                # **卡 `openmir2-tool-gate-budget-under-load`**：`state` 必须写（旧实现漏写 ⇒
                # 汇总/rc 只按 state 计数 ⇒ NOT-RUN 不进「需人工」且可 rc=0 假绿）。
                # 预算形态的最终判据 = 下面的 `budget_exhausted` ⇒ **rc=2 + BUDGET_EXHAUSTED 行**
                #（被残余预算钳断的 124 同样记 NEED，不再算红）。
                r = {"name": name, "rc": NEED_RC, "elapsed_s": 0.0, "timed_out": True,
                     "state": NEED, "budget_not_run": True,
                     "tail": "NOT-RUN：总墙钟 %ss 已尽（滞留项）" % total_timeout}
                results.append(r)
                budget_exhausted = True
                print("NEED %-24s rc=2          %s" % (name, r["tail"]))
                continue
            # **浮点 remaining（卡 `openmir2-tsg-tooth8-wallclock-flake`）**：此前的
            # `max(1, int(remaining))` 把分数秒**截断**——负载下启动慢 1.2s 时，hang 项只拿
            # `int(1.8)=1`s，下一项重算 remaining≈0.9>0 ⇒ 正常跑完 ⇒ NOT-RUN 不出现，
            # 牙8 在 `NOT-RUN + after` 上假红（run5 批次 68/69 实录）。改浮点后 kill 精确落在
            # deadline 上，下一项 remaining≤0 必走 NOT-RUN（3s 预算本身不动）。
            eff = min(item_budget, max(1.0, remaining))
        # 被总墙钟残余预算**钳短**（eff < 该项单项预算）时，124 是预算形态、不是工具超时；
        # 必须与真 124 区分（卡 `openmir2-tool-gate-budget-under-load`）。
        budget_clipped = deadline is not None and eff < item_budget
        r = run_one(repo, name, argv, eff)
        r["state"] = classify_rc(r["rc"])
        if budget_clipped and r["rc"] == 124:
            r["state"] = NEED
            r["budget_clipped"] = True
            budget_exhausted = True
            r["tail"] = ("BUDGET_CLIPPED：总墙钟仅余 %.1fs（< 该项预算 %ss）⇒ 提前杀出 rc=124，"
                         "不是工具超时%s"
                         % (eff, item_budget, ("；" + r["tail"]) if r.get("tail") else ""))
        results.append(r)
        print("%-4s %-24s rc=%-3s %5.1fs  %s"
              % (r["state"], name, r["rc"], r["elapsed_s"], r["tail"]))
        # A0：失败/判不了时把**原因行**也打出来（否则只看到最后一句 note）
        for _line in failure_report_lines(r["state"], r.get("fail_lines")):
            print("       | %s" % _line)
    bad = [r for r in results if not r.get("skipped") and r.get("state") == FAIL]
    need = [r for r in results if not r.get("skipped") and r.get("state") == NEED]
    # A3：全跑末尾**显式**检查 inventory（不看牙的副作用）；`--only` 等调试跑同样适用。
    inv_rc, unclassified = inventory_gate_rc() if check_inventory else (0, [])
    doc_rc, doc_detail = check_doc_anchors(repo) if check_inventory else (0, "")
    if check_inventory:
        print("%s DOC_ANCHORS %s" % (
            {0: "PASS", 1: "FAIL", 2: "NEED"}.get(doc_rc, "FAIL"), doc_detail))
    # **门级检查必须上汇总行**（卡 anchor-freshness-baseline，2026-12-05）：注册项之外还有
    # 两类同样决定 rc 的门级检查——未分类（A3）与认树锚（R3，299636772 接入时只加了独立行
    # `FAIL/NEED DOC_ANCHORS …` 与 rc 分支，没同步汇总行）⇒ master 0c00069ed 实况：
    # `TOTAL 81 项：绿 81 / 红 0` 与 `FAIL DOC_ANCHORS`、rc=2 同屏，只看汇总行会误读成全绿。
    # 未分类此前已有 `；**未分类 N**` 后缀，这里给认树锚补同构后缀。**计数口径不变**：
    # TOTAL/绿/红/需人工/跳过仍只数注册项（牙13b/13c 钉住 `红 0`/`需人工 1` 的注册项语义），
    # 门级状态只以后缀呈现（牙12c 钉住后缀与 run() 级 rc 接线）。
    gate_level = []
    if unclassified:
        gate_level.append("**未分类 %d**" % len(unclassified))
    if doc_rc == 1:
        gate_level.append("**认树锚 FAIL**")
    elif doc_rc == 2:
        gate_level.append("**认树锚 NEED**")
    if budget_exhausted:
        gate_level.append("**BUDGET_EXHAUSTED**")
    print("TOTAL %d 项：绿 %d / 红 %d / 需人工 %d / 跳过 %d%s"
          % (len(results),
             sum(1 for r in results if not r.get("skipped") and r.get("state") == PASS),
             len(bad), len(need), sum(1 for r in results if r.get("skipped")),
             ("；" + " / ".join(gate_level)) if gate_level else ""))
    if need:
        print("NEED %d 项（工具自述判不了 rc=2，**不是**红；需人工确认环境/仓库）：%s"
              % (len(need), ", ".join(r["name"] for r in need)))
    if budget_exhausted:
        # 机器可判读的结构化行（卡 `openmir2-tool-gate-budget-under-load` 验收 B）：
        # 预算形态由这一行单独给出，不再依赖被钳断项自身的 124。
        print("BUDGET_EXHAUSTED total_timeout_s=%s clipped=%d not_run=%d"
              % (total_timeout,
                 sum(1 for r in results if r.get("budget_clipped")),
                 sum(1 for r in results if r.get("budget_not_run"))))
    # 红/未分类 ⇒ 2；只有「判不了」⇒ 3（既不是绿，也不是红）；否则 0。
    if bad or inv_rc == 2 or doc_rc == 1:
        return results, 2
    if budget_exhausted:
        # **卡 `openmir2-tool-gate-budget-under-load`**：预算耗尽 ⇒ rc=2（旧实现可 rc=0 假绿）。
        return results, 2
    if need or doc_rc == 2:
        return results, 3
    return results, 0


def inventory_rows():
    """分类全部带 selftest 的工具（不打印）：IN_GATE / OUT_OF_SCOPE / UNCLASSIFIED。"""
    in_gate = {a[0] for _n, a, _s in REGISTRY}
    rows = []
    for rel in discover():
        if rel in in_gate:
            status = "IN_GATE"
        elif rel in OUT_OF_SCOPE:
            status = "OUT_OF_SCOPE: " + OUT_OF_SCOPE[rel]
        else:
            status = "UNCLASSIFIED"
        rows.append({"tool": rel, "status": status})
    return rows


def unclassified_tools():
    return [r["tool"] for r in inventory_rows() if r["status"] == "UNCLASSIFIED"]


def inventory_gate_rc():
    """A3：全跑末尾**显式**检查 inventory。未分类>0 ⇒ 2 并点名。

    不再依赖 selftest 里的「仓库无未分类」断言（那会把仓库变化伪装成门坏了）。
    """
    un = unclassified_tools()
    for t in un:
        print("UNCLASSIFIED %s（未登记：加进 REGISTRY 或 OUT_OF_SCOPE）" % t)
    if un:
        print("未分类 %d 项 ⇒ 全跑判红（A3：inventory 是判据，不靠牙的副作用）" % len(un))
    return (2 if un else 0), un


def inventory(repo):
    rows = inventory_rows()
    for r in rows:
        print("%-12s %s" % (r["status"].split(":")[0], r["tool"])
              + (("  （%s）" % r["status"].split(": ", 1)[1]) if ": " in r["status"] else ""))
    n_unclassified = sum(1 for r in rows if r["status"] == "UNCLASSIFIED")
    n_in_gate = sum(1 for r in rows if r["status"] == "IN_GATE")
    print("清点：%d 个带 selftest 的工具；门禁内 %d；已分类出域 %d；未分类 %d"
          % (len(rows), n_in_gate,
             sum(1 for r in rows if r["status"].startswith("OUT_OF_SCOPE")),
             n_unclassified))
    # M3（2026-10-25 裁定）：未分类 > 0 ⇒ rc≠0。清点是判据，不是打印。
    if n_unclassified:
        return rows, 2
    # discover() 与 REGISTRY 必须自洽：否则「门内 N」是假的（例如有人给 REGISTRY 加了非 .py
    # 入口却没同步 discover()，门会在跑它、清点却看不见）。只在**真实** discover 下判——
    # 自测会替换 discover 做合成清点（牙11/11b），那不是事实源。
    if globals().get("discover") is _ORIG_DISCOVER and n_in_gate != len(REGISTRY):
        print("INVENTORY_MISMATCH 门禁内 %d ≠ REGISTRY %d（discover() 与 REGISTRY 不自洽）"
              % (n_in_gate, len(REGISTRY)))
        return rows, 2
    return rows, 0


def selftest():
    global REGISTRY, ITEM_TIMEOUTS
    ok = fail = skip_n = 0

    def chk(cond, name):
        nonlocal ok, fail
        if cond:
            ok += 1
            print("PASS " + name)
        else:
            fail += 1
            print("FAIL " + name)

    def skip(name):
        """环境不具备 ⇒ SKIP（**不是** PASS，也**不是** FAIL）。

        F1（review bdd1a28c）：C3 的判据是「**门仍能判**」而不是「门必须绿」——
        没有 PowerShell 的机器上，`牙14 前置` 不该把门自测判红。
        """
        nonlocal skip_n
        skip_n += 1
        print("SKIP " + name)

    root = repo_root()
    names = [n for n, _a, _s in REGISTRY]
    chk(len(names) == len(set(names)), "TSG1 注册项名字唯一")
    missing = [a[0] for _n, a, _s in REGISTRY if not os.path.exists(os.path.join(root, a[0]))]
    chk(not missing, "TSG2 注册项文件都存在（缺 %r）" % missing)
    # 卡 `openmir2-tool-gate-self-item-timeout-budget`：显式预算表本身的可判性——只许落在
    # 已注册项上（拼错名字 = 静默失效），且 self 项的值必须**高于**默认单项 300s（否则
    # 等于没加预算，负载下照样钳断）。
    chk(set(ITEM_TIMEOUTS) <= set(names),
        "TSG 牙I1 显式预算只落在已注册项（未知名=%r）" % sorted(set(ITEM_TIMEOUTS) - set(names)))
    chk(ITEM_TIMEOUTS.get("tool_selftest_gate", 300) > 300,
        "TSG 牙I2 self 项显式预算 > 默认单项 300s（当前 %r；实测 --selftest 229–571s）"
        % (ITEM_TIMEOUTS.get("tool_selftest_gate"),))
    # 卡 `openmir2-tool-gate-total-budget-recalibration`（2026-12-09）：默认总预算在源码里
    # 有两处字面量（run() 形参与 argparse 默认），必须一致（改一处漏一处 = 判定与 CLI 脱节）；
    # 且不得低于 900s——91 项空载实测 610–724s（交付头默认跑 609.7s；base 36cebcfa4 基线
    # 724s），旧值 420 在默认形态下必 BUDGET_EXHAUSTED（clipped/not_run>0）。红牙：两处任一
    # 改成不一致 ⇒ 牙T1 必红；仅 CLI 回退到 <900 ⇒ 牙T2 亦红（单独回退 run() 时 T1 红、T2 仍绿，
    # 两牙分工不同）。
    _self_src = open(os.path.join(root, _GATE_SELF_REL), encoding="utf-8").read()
    _run_default = re.search(r"def run\(.*?total_timeout=(\d+)", _self_src, re.S)
    _cli_default = re.search(r'"--total-timeout", type=int, default=(\d+)', _self_src)
    chk(bool(_run_default) and bool(_cli_default)
        and _run_default.group(1) == _cli_default.group(1),
        "TSG 牙T1 run() 与 --total-timeout 默认值一致（run=%r cli=%r）" % (
            _run_default.group(1) if _run_default else None,
            _cli_default.group(1) if _cli_default else None))
    chk(bool(_cli_default) and int(_cli_default.group(1)) >= 900,
        "TSG 牙T2 默认总预算 >=900s（实测 91 项 610–724s；420 必 BUDGET_EXHAUSTED；当前 %r）"
        % (_cli_default.group(1) if _cli_default else None))
    # 牙T3（29 review 44e537bb P1）：goal_gate 条件④ 外层给工具门的超时必须**大于**工具门
    # 默认总预算——否则条件④ 先在外层被杀（600s 时代：新默认 1200 不可达，报「超时，判不了」）。
    # 红牙：把 goal_gate 的 timeout 改回 600（< 默认 1200）⇒ 本牙必红。
    # 注意取**全部**匹配（函数默认值与调用点各自一行）：只测函数默认值时，把调用点
    # 改小（600）仍会假绿——2026-12-09 返工时实测到的变异存活，故用 min() 兜住每一处。
    _gg_vals = [int(v) for v in re.findall(
        r"tool_gate_check\([^)]*?timeout=(\d+)",
        open(os.path.join(root, "tools/goal/goal_gate.py"), encoding="utf-8").read(), re.S)]
    chk(bool(_gg_vals) and bool(_cli_default)
        and min(_gg_vals) > int(_cli_default.group(1)),
        "TSG 牙T3 goal_gate 外层超时 > 工具门默认总预算（外层=%r 默认=%r）" % (
            _gg_vals or None,
            _cli_default.group(1) if _cli_default else None))
    # 卡 `openmir2-goal-gate-budget-need-mapping`（2026-12-09，3k 对抗复核）：goal_gate
    # 条件④ 外层给工具门的超时必须**大于**工具门自身默认总预算——否则预算先在外层被杀、
    # 条件④ 报「超时判不了」。旧实现（d9 子树）是源码正则 `tool_gate_check\([^)]*?timeout=(\d+)`，
    # 只抓字面量；**位置参数 / `timeout` 前有嵌套括号 / `timeout=变量`** 三类写法会逃逸。
    # 本牙改用 **AST**：取每个 `tool_gate_check(...)` 调用的 timeout 实参（keyword 或第 3 个
    # 位置实参）与函数默认值；**非字面量 timeout ⇒ fail-closed 红**（无法静态判定就不许放任）。
    import ast as _ast
    _gg_path2 = os.path.join(root, "tools/goal/goal_gate.py")
    _gg_src2 = ""
    if os.path.exists(_gg_path2):
        with open(_gg_path2, encoding="utf-8") as _fh2:
            _gg_src2 = _fh2.read()

    def _t3ast_timeouts(src_text):
        """⇒ (vals, bad)：tool_gate_check 可静态判定的全部外层超时；bad=非字面量/解析失败。"""
        try:
            tree2 = _ast.parse(src_text)
        except SyntaxError as ex:
            return [], ["语法错误：%s" % ex]
        vals, bad = [], []

        def _isint(node):
            return (isinstance(node, _ast.Constant) and isinstance(node.value, int)
                    and not isinstance(node.value, bool))

        for node2 in _ast.walk(tree2):
            if isinstance(node2, _ast.FunctionDef) and node2.name == "tool_gate_check":
                a = node2.args
                for idx, argn in enumerate(a.args):
                    if argn.arg != "timeout":
                        continue
                    dpos = idx - (len(a.args) - len(a.defaults))
                    dflt = a.defaults[dpos] if dpos >= 0 else None
                    if dflt is None:
                        bad.append("def 默认缺失")
                    elif _isint(dflt):
                        vals.append(dflt.value)
                    else:
                        bad.append("def 默认非字面量")
                continue
            if not isinstance(node2, _ast.Call):
                continue
            fn = node2.func
            nm = fn.attr if isinstance(fn, _ast.Attribute) else getattr(fn, "id", None)
            if nm != "tool_gate_check":
                continue
            kw = [k for k in node2.keywords if k.arg == "timeout"]
            if kw:
                if _isint(kw[0].value):
                    vals.append(kw[0].value.value)
                else:
                    bad.append("keyword timeout 非常量（第 %d 行）" % node2.lineno)
            elif len(node2.args) >= 3:
                if _isint(node2.args[2]):
                    vals.append(node2.args[2].value)
                else:
                    bad.append("位置 timeout 非常量（第 %d 行）" % node2.lineno)
        return vals, bad

    _t3_vals, _t3_bad = _t3ast_timeouts(_gg_src2)
    with open(os.path.join(root, _GATE_SELF_REL), encoding="utf-8") as _fh3:
        _cli_def_m = re.search(r'"--total-timeout", type=int, default=(\d+)', _fh3.read())
    chk(bool(_cli_def_m) and bool(_gg_src2) and bool(_t3_vals) and not _t3_bad
        and min(_t3_vals) > int(_cli_def_m.group(1)),
        "TSG 牙T3ast goal_gate 外层超时(AST)全字面量且 > 工具门默认总预算（外层=%r 默认=%r 非字面量=%r）"
        % (_t3_vals, _cli_def_m.group(1) if _cli_def_m else None, _t3_bad))
    _t3_def = int(_cli_def_m.group(1)) if _cli_def_m else 420
    _t3_hi = _t3_def + 600
    _t3_lo = max(1, _t3_def // 2)

    def _t3_case(want_red, body):
        src2 = ("def tool_gate_check(repo, run=None, timeout=%d):" % _t3_hi + chr(10)
                + "    pass" + chr(10) + body + chr(10))
        v2, b2 = _t3ast_timeouts(src2)
        red2 = bool(b2) or (bool(v2) and min(v2) <= _t3_def)
        return red2 == want_red

    chk(_t3_case(False, "tool_gate_check(repo, run=run_cmd, timeout=%d)" % _t3_hi)
        and _t3_case(True, "tool_gate_check(repo, run_cmd, %d)" % _t3_lo)
        and _t3_case(True, "tool_gate_check(get_repo(), run=run_cmd, timeout=%d)" % _t3_lo)
        and _t3_case(True, "tool_gate_check(repo, run=run_cmd, timeout=TG_BUDGET)")
        and _t3_case(True, "tool_gate_check(repo, run=run_cmd, timeout=%d)" % _t3_lo),
        "TSG 牙T3ast-形 对照样本：正常绿；位置参数/嵌套括号/变量/字面量改小 四形态必红")
    tmp = tempfile.mkdtemp(prefix="tsg-selftest-")
    okf = os.path.join(tmp, "ok.py")
    badf = os.path.join(tmp, "bad.py")
    with open(okf, "w", encoding="utf-8") as fh:
        fh.write("print('GREEN fake 1/1')\n")
    with open(badf, "w", encoding="utf-8") as fh:
        fh.write("print('RED fake 0/1')\nraise SystemExit(1)\n")
    r_ok = run_one(tmp, "ok", [okf], 30)
    chk(r_ok["rc"] == 0, "TSG 牙1 假·绿 ⇒ rc=0")
    r_bad = run_one(tmp, "bad", [badf], 30)
    chk(r_bad["rc"] == 1 and "RED" in r_bad["tail"], "TSG 牙2 假·红 ⇒ rc=1（门会判红）")
    # 牙A0（卡 `openmir2-mir2-probe-selftest-need-flake`）：失败时**不能只留最后一行**。
    # 复刻 mir2_probe 的真实形态：stdout 打 FAIL 清单，stderr 再打一句 note（正是它把原因顶掉）。
    probef = os.path.join(tmp, "probe_like.py")
    with open(probef, "w", encoding="utf-8") as fh:
        fh.write("import sys" + chr(10)
                 + "print('mir2_probe selftest: FAIL')" + chr(10)
                 + "print('  - dwell-after-enter: late frames missing')" + chr(10)
                 + "sys.stderr.write('note: scenario.placement ...')" + chr(10)
                 + "raise SystemExit(2)" + chr(10))
    r_a0 = run_one(tmp, "probe_like", [probef], 30)
    chk(r_a0["rc"] == 2 and "note: scenario.placement" in r_a0["tail"],
        "TSG 牙A0a 前置：最后一行确实是 note（原诊断被顶掉的形态；%r）" % (r_a0["tail"],))
    chk(any("FAIL" in l for l in r_a0["fail_lines"])
        and any("dwell-after-enter" in l for l in r_a0["fail_lines"]),
        "TSG 牙A0b 失败清单整段留在 fail_lines（%r）" % (r_a0["fail_lines"],))
    chk(failure_report_lines(PASS, r_a0["fail_lines"]) == [],
        "TSG 牙A0c 绿色不产生噪声（PASS ⇒ 不回吐诊断行）")
    chk(failure_report_lines(FAIL, r_a0["fail_lines"]) != []
        and failure_report_lines(NEED, r_a0["fail_lines"]) != [],
        "TSG 牙A0d 红与判不了都回吐（FAIL/NEED ⇒ 非空）")
    chk(_failure_lines([]) == [], "TSG 牙A0e 空输入 ⇒ []（规则 19 退化输入）")
    chk(_failure_lines(["只有一行普通输出"]) == ["只有一行普通输出"],
        "TSG 牙A0f 没有失败样式的行 ⇒ 退回末尾（不许返回空）")
    # 端到端接线牙：**只存不打印 = 人还是看不到** ⇒ 真 run() 必须把它打到 stdout。
    import io as _io_a0
    from contextlib import redirect_stdout as _rdout_a0
    saved_a0 = REGISTRY
    REGISTRY = [("probe_like", [probef], False)]
    try:
        buf_a0 = _io_a0.StringIO()
        with _rdout_a0(buf_a0):
            _res_a0, rc_a0 = run(tmp, check_inventory=False)
    finally:
        REGISTRY = saved_a0
    out_a0 = buf_a0.getvalue()
    chk(rc_a0 in (2, 3) and "dwell-after-enter" in out_a0,
        "TSG 牙A0g 真 run() 把失败原因打出来（否则只剩最后一句 note；输出尾=%r）"
        % (out_a0.splitlines()[-3:],))
    saved = REGISTRY
    REGISTRY = [("ok", [okf], False), ("bad", [badf], False)]
    try:
        import io
        from contextlib import redirect_stdout
        buf = io.StringIO()
        with redirect_stdout(buf):
            _res, rc = run(tmp, check_inventory=False)
        chk(rc == 2, "TSG 牙3 一绿一红 ⇒ 门 rc=2")
        buf = io.StringIO()
        with redirect_stdout(buf):
            _res, rc = run(tmp, skip=["bad"], check_inventory=False)
        out = buf.getvalue()
        chk(rc == 0 and "SKIP bad" in out,
            "TSG 牙4 --skip 打印 SKIP 且不放水（rc=0 仅因显式跳过）")
        buf = io.StringIO()
        with redirect_stdout(buf):
            _res, rc = run(tmp, only=["ok"], check_inventory=False)
        chk(rc == 0 and "ok" in buf.getvalue() and "bad" not in buf.getvalue(),
            "TSG 牙5 --only 只跑指定项")
        # 卡 `openmir2-tool-gate-self-item-timeout-budget`：per-item 预算必须真的生效。
        # 同一慢项（睡 3s），全局 timeout=2：显式预算 10 ⇒ 跑完 rc=0（牙I3）；
        # 无显式预算（= 回退默认值的形态）⇒ 2s 钳断 124 判红（牙I4，红牙）。
        slowf = os.path.join(tmp, "slow_item.py")
        with open(slowf, "w", encoding="utf-8") as fh:
            fh.write("import time" + chr(10) + "time.sleep(3)" + chr(10)
                     + "print('GREEN slow 1/1')" + chr(10))
        saved_bt = ITEM_TIMEOUTS
        saved_reg = REGISTRY
        REGISTRY = [("slow", [slowf], False)]
        try:
            ITEM_TIMEOUTS = {"slow": 10}
            try:
                buf_i3 = io.StringIO()
                with redirect_stdout(buf_i3):
                    res_i3, rc_i3 = run(tmp, timeout=2, total_timeout=0,
                                        check_inventory=False)
            finally:
                ITEM_TIMEOUTS = saved_bt
            ITEM_TIMEOUTS = {}
            try:
                buf_i4 = io.StringIO()
                with redirect_stdout(buf_i4):
                    res_i4, rc_i4 = run(tmp, timeout=2, total_timeout=0,
                                        check_inventory=False)
            finally:
                ITEM_TIMEOUTS = saved_bt
        finally:
            REGISTRY = saved_reg
        chk(rc_i3 == 0 and not res_i3[0]["timed_out"] and res_i3[0]["elapsed_s"] >= 2.5,
            "TSG 牙I3 显式预算 10s 兑现：全局 timeout=2 下慢项仍跑完 rc=0（%.1fs）"
            % res_i3[0]["elapsed_s"])
        chk(rc_i4 == 2 and res_i4[0]["timed_out"] and res_i4[0]["rc"] == 124,
            "TSG 牙I4 红牙：无显式预算（回退全局 2s）⇒ 同一慢项被钳断 124 判红")
        # 牙6：未知条目 ⇒ rc=2（用法错不许被当成「有红」，也不许假绿）
        import contextlib
        with contextlib.redirect_stderr(io.StringIO()):
            r6 = main(["--repo", tmp, "--only", "no-such-entry"])
            r6b = main(["--repo", tmp, "--skip", "no-such-entry"])
        chk(r6 == 2, "TSG 牙6 未知条目 ⇒ rc=2（用法错）")
        chk(r6b == 2, "TSG 牙6b --skip 未知条目 ⇒ rc=2")

        # ---- PowerShell 入口（卡 openmir2-docs-gate-rc-semantics 扩写集）----
        have_ps = bool(shutil.which("pwsh") or shutil.which("powershell"))
        if not have_ps:
            skip("TSG 牙14a/14b/14c（本机无 PowerShell：跳过 PS 分发牙；"
                 "C3 判据是「门仍能判」，不是「门必须绿」）")
        if have_ps:
            ok_ps = os.path.join(tmp, "ok.ps1")
            need_ps = os.path.join(tmp, "need.ps1")
            with open(ok_ps, "w", encoding="utf-8") as fh:
                fh.write("Write-Output 'PS GREEN'\nexit 0\n")
            with open(need_ps, "w", encoding="utf-8") as fh:
                fh.write("Write-Output 'PS NEED 判不了'\nexit 2\n")
            chk(build_cmd([ok_ps])[0].lower().endswith(("pwsh", "pwsh.exe", "powershell",
                                                        "powershell.exe")),
                "TSG 牙14a .ps1 ⇒ build_cmd 走 PowerShell（不是 python）")
            r_ps_ok = run_one(tmp, "ps_ok", [ok_ps], 60)
            chk(r_ps_ok["rc"] == 0 and classify_rc(r_ps_ok["rc"]) == PASS,
                "TSG 牙14b 真跑临时 .ps1（exit 0）⇒ PASS（rc=0）")
            r_ps_need = run_one(tmp, "ps_need", [need_ps], 60)
            chk(r_ps_need["rc"] == 2 and classify_rc(r_ps_need["rc"]) == NEED,
                "TSG 牙14c 真跑临时 .ps1（exit 2）⇒ NEED（判不了，不是红）")

        # ---- C2/C3（reviewer-21 7060d720）：自洽判据与 PowerShell 缺失都必须有机器守 ----
        # 注意：此刻 REGISTRY 还是牙3 的假表（[ok,bad]）——必须换成**真实**表再追加，
        # 否则 discovered 里的真工具全变 UNCLASSIFIED，判据在 mismatch 之前就先 rc=2 了。
        _real_reg_c2 = list(saved)
        REGISTRY[:] = _real_reg_c2 + [("r21_fake", ["tools/__r21_missing__.py", "--selftest"], False)]
        try:
            _buf_c2 = io.StringIO()
            with redirect_stdout(_buf_c2):
                _rows_c2, rc_c2 = inventory(root)
            out_c2 = _buf_c2.getvalue()
        finally:
            REGISTRY[:] = _real_reg_c2
        chk(rc_c2 == 2 and "INVENTORY_MISMATCH" in out_c2,
            "TSG 牙C2a REGISTRY 多一条但 discover 收不到 ⇒ --inventory rc=2 + INVENTORY_MISMATCH"
            "（rc=%r，输出尾=%r）" % (rc_c2, out_c2.strip().splitlines()[-1:]))
        # 反例：discover 被替换（合成清点）时**不**套这条判据——判据只在真实 discover 下生效
        _orig_disc_c2 = globals()["discover"]
        REGISTRY[:] = _real_reg_c2
        globals()["discover"] = lambda: []
        try:
            _buf_c2b = io.StringIO()
            with redirect_stdout(_buf_c2b):
                _rows_c2b, rc_c2b = inventory(root)
        finally:
            globals()["discover"] = _orig_disc_c2
        chk(rc_c2b == 0,
            "TSG 牙C2b discover 被替换（合成清点）⇒ 不套自洽判据（rc=0，作用域牙）")
        chk(any(str(a[0]).endswith("mir_flow.selftest.ps1") for _n, a, _s in saved),
            "TSG 牙C7 tools/client/mir_flow.selftest.ps1 已登记进 REGISTRY（153 条断言不再无人跑）")
        # C3：拿不到 PowerShell ⇒ run_one 记 NEED（不抛）
        _real_which = shutil.which
        globals()["shutil"].which = lambda name, *a, **k: None
        try:
            r_c3 = run_one(tmp, "ps_noshell", ["tools/window/no-such.ps1"], 5)
        finally:
            globals()["shutil"].which = _real_which
        # R3（卡 openmir2-tool-gate-teeth-residuals）+ F1（review 92f425e9）：
        # 认树锚机判必须覆盖**三种渲染**且彼此一致：表行 `**N 项全绿**`、正文三元组、提示行 `**N 项 / 清点 …**`。
        import tempfile as _tf_r3
        _r3_root = _tf_r3.mkdtemp(prefix="tsg-docanchor-")
        _r3_doc = os.path.join(_r3_root, "docs")
        os.makedirs(_r3_doc, exist_ok=True)
        _r3_path = os.path.join(_r3_doc, "real-machine-window-plan-20261025.md")
        _rows = inventory_rows()
        _m = len(_rows)
        _g = sum(1 for r in _rows if r["status"] == "IN_GATE")
        _o = sum(1 for r in _rows if r["status"].startswith("OUT_OF_SCOPE"))
        _n = len(REGISTRY)

        # ④⑤（卡 openmir2-goal-gate-count-anchor）夹具：合成证据文件 + 真实的 goal_gate 实跑值。
        # 夹具里的 tip 是**合成**的（不是真 commit）——⑤ 只认证据里的条目，不查 git 是否存在该 commit；
        # 「证据缺失/过期 ⇒ rc=2」由 R5c/R5d 钉住。
        _r3_ev = os.path.join(_r3_root, "evidence.json")
        _r3_tip = "abc1234de"
        _r3_car = (141, 3366, 3303, 63)
        # 认树 tip（卡 anchor-freshness-baseline）：合成 tip → 合成实况。默认映射 = 「与 HEAD
        # （本进程 REGISTRY / 清点）完全一致」；个别牙往里登记更早的树 / 第二棵树，或删掉条目
        # 制造「tip 取不到」。不看真实仓库的 git 历史。
        _r3_tip2 = "abc1234df"
        _fake_tip_ok = {"items": _n, "out_scope": _o,
                        "names": [nm for nm, _a, _s in REGISTRY]}
        _fake_tip_map = {_r3_tip: dict(_fake_tip_ok)}

        def _fake_tip(repo, tip):
            got = _fake_tip_map.get(tip)
            return (got, "") if got is not None else (None, "合成：认树 tip `%s` 取不到" % tip)
        _ga_real, _ga_real_err = _run_goal_assertion_count(_r3_root)
        chk(_ga_real is not None and _ga_real > 0,
            "R4pre goal_gate selftest 实跑值可取得（实跑 %r；%s）" % (_ga_real, _ga_real_err))

        def _r3_ev_write(entries=None, drop=False):
            if drop:
                try:
                    os.remove(_r3_ev)
                except OSError:
                    pass
                return
            d = {"format": DOC_EVIDENCE_FORMAT,
                 "entries": {_r3_tip: {"suites": _r3_car[0], "running": _r3_car[1],
                                       "passed": _r3_car[2], "ignored": _r3_car[3], "rc": 0}}
                 if entries is None else entries}
            with open(_r3_ev, "w", encoding="utf-8") as fh:
                fh.write(json.dumps(d))

        _r3_ev_write()

        def _r3_check(**kw):
            kw.setdefault("evidence_path", _r3_ev)
            kw.setdefault("tip_resolver", _fake_tip)
            return check_doc_anchors(_r3_root, **kw)

        def _r3_write(table_n=None, tri=None, note_n=None, drop_tri=False,
                      ga=None, car=None, car_tip=_r3_tip, drop_ga=False, drop_car=False,
                      body_n=None, anchor_tip=_r3_tip, anchor_tip_body=None):
            tn = _n if table_n is None else table_n
            bn = _n if body_n is None else body_n
            tr = (_m, _g, _o) if tri is None else tri
            nn = _n if note_n is None else note_n
            _NL3 = chr(10)

            def _at(t):
                # 认树 tip 标记：锚之后、历史标记之前；`None` ⇒ 不写标记（R3k / 牙S6 用）。
                return ("（认树 tip `%s`）" % t) if t else ""

            at_head = _at(anchor_tip)
            at_body = _at(anchor_tip if anchor_tip_body is None else anchor_tip_body)
            body = "| 1 | 工具门 | ⇒ **%d 项全绿**%s；`--inventory` rc=0 |" % (tn, at_head) + _NL3
            if not drop_tri:
                body += ("- ⇒ **%d 项全绿**；`--inventory` ⇒ 清点 **%d = %d + %d + 0**%s"
                         % (bn, tr[0], tr[1], tr[2], at_body)) + _NL3
                body += ("> 提示：**%d 项 / 清点 %d = %d + %d + 0**%s"
                         % (nn, tr[0], tr[1], tr[2], at_head)) + _NL3
            # ④⑤：与生产文档同形的两行（不写死 85 —— 跟着实跑值走，否则下次加牙自己就红了）。
            gv = (_ga_real, _ga_real) if ga is None else ga
            cv = _r3_car if car is None else car
            if not drop_ga:
                body += ("- `goal_gate selftest` ⇒ **%d 条断言 %d 通过**" % gv) + _NL3
            if not drop_car:
                body += (("- `cargo test --workspace` ⇒ **%d suites，running %d = passed %d + "
                          "ignored %d**" % cv)
                         + (("（`%s` 实测）" % car_tip) if car_tip else "") + _NL3)
            with open(_r3_path, "w", encoding="utf-8") as fh:
                fh.write(body)

        _r3_write()
        _r3_rc, _r3_dt = _r3_check()
        chk(_r3_rc == 0 and "一致" in _r3_dt, "R3a 三种渲染都一致 ⇒ rc=0（%r）" % (_r3_dt,))

        _r3_write(table_n=_n + 1)
        _r3b_rc, _r3b_dt = _r3_check()
        chk(_r3b_rc == 1 and "实况 len(REGISTRY)=" in _r3b_dt,
            "R3b 表行写错一项 ⇒ rc=1 并点名（%r）" % (_r3b_dt,))

        _r3_write(note_n=_n + 1)
        _r3e_rc, _r3e_dt = _r3_check()
        chk(_r3e_rc == 1 and "实况 len(REGISTRY)=" in _r3e_dt,
            "R3e 提示行 `**N 项 / 清点 …**` 写错 ⇒ rc=1（%r）" % (_r3e_dt,))

        _r3_write(tri=(_m, _g + 1 if _g < _m else _g, _o))
        _r3d_rc, _r3d_dt = _r3_check()
        chk(_r3d_rc == 1 and "清点锚写作" in _r3d_dt,
            "R3d 紧凑三元组写错 ⇒ rc=1（%r）" % (_r3d_dt,))

        _r3_write(drop_tri=True)
        _r3c_rc, _r3c_dt = _r3_check()
        chk(_r3c_rc == 2 and "找不到任何「清点" in _r3c_dt,
            "R3c 三元组锚被删掉 ⇒ rc=2 判不了（不静默通过；%r）" % (_r3c_dt,))
        # 活锚地板（Leader 2026-10-27）：某一类被「历史」排除到空 ⇒ rc=2 判不了。
        with open(_r3_path, "w", encoding="utf-8") as fh:
            fh.write("> 历史：**%d 项全绿**（旧记录）" % (_n - 1) + chr(10)
                     + "清点 **%d = %d + %d + 0**" % (_m, _g, _o) + chr(10))
        _r3f_rc, _r3f_dt = _r3_check()
        chk(_r3f_rc == 2 and "N 类活锚为空" in _r3f_dt and "历史" in _r3f_dt,
            "R3f N 类的唯一活锚被『历史』排除 ⇒ rc=2 判不了（%r）" % (_r3f_dt,))
        with open(_r3_path, "w", encoding="utf-8") as fh:
            fh.write("**%d 项全绿**" % _n + chr(10)
                     + "> 历史：清点 **%d = %d + %d + 0**（旧记录）" % (_m - 1, _g, _o) + chr(10))
        _r3g_rc, _r3g_dt = _r3_check()
        chk(_r3g_rc == 2 and "三元组类活锚为空" in _r3g_dt,
            "R3g 三元组类的唯一活锚被『历史』排除 ⇒ rc=2 判不了（%r）" % (_r3g_dt,))
        _r3_write()
        with open(_r3_path, "a", encoding="utf-8") as fh:
            fh.write("> 历史：清点 52 = 47 + 5 + 0（旧记录）" + chr(10))
        _r3h_rc, _r3h_dt = _r3_check()
        chk(_r3h_rc == 0 and "排除历史 1 处（行" in _r3h_dt,
            "R3h 被排除的条数与行号出现在输出里（%r）" % (_r3h_dt,))
        # 伪造历史（review 实测的洞）：把写错的锚前缀加「历史」躲进排除集 ⇒ 排除项 ≥ 现值 ⇒ rc=1。
        with open(_r3_path, "w", encoding="utf-8") as fh:
            fh.write("> 历史：**%d 项全绿**（伪造）" % (_n + 1) + chr(10)
                     + "| 1 | 工具门 | ⇒ **%d 项全绿**；`--inventory` rc=0 |" % _n + chr(10)
                     + "清点 **%d = %d + %d + 0**" % (_m, _g, _o) + chr(10))
        _r3i_rc, _r3i_dt = _r3_check()
        chk(_r3i_rc == 1 and "不能当历史" in _r3i_dt,
            "R3i 单锚伪装：`历史：**N+1 项全绿**` ⇒ rc=1（不能当历史；%r）" % (_r3i_dt,))
        with open(_r3_path, "w", encoding="utf-8") as fh:
            fh.write("> 历史：**%d 项全绿**（伪造1）" % (_n + 1) + chr(10)
                     + "- 历史：**%d 项全绿**（伪造2）" % (_n + 2) + chr(10)
                     + "| 1 | 工具门 | ⇒ **%d 项全绿**；`--inventory` rc=0 |" % _n + chr(10)
                     + "清点 **%d = %d + %d + 0**" % (_m, _g, _o) + chr(10))
        _r3j_rc, _r3j_dt = _r3_check()
        chk(_r3j_rc == 1 and "不能当历史" in _r3j_dt,
            "R3j 多锚伪装（N 活 1/共 3）：两处 53/54 带历史前缀 ⇒ rc=1（%r）" % (_r3j_dt,))
        # ④⑤（卡 openmir2-goal-gate-count-anchor）：同一块文档的另两行也必须有牙。
        def _r3_live_lines(ga=None, car=None, tip=_r3_tip):
            _N = chr(10)
            g = (_ga_real, _ga_real) if ga is None else ga
            c = _r3_car if car is None else car
            return ("| 1 | 工具门 | ⇒ **%d 项全绿**（认树 tip `%s`）；`--inventory` rc=0 |"
                    % (_n, _r3_tip) + _N
                    + "清点 **%d = %d + %d + 0**（认树 tip `%s`）" % (_m, _g, _o, _r3_tip) + _N
                    + "- `goal_gate selftest` ⇒ **%d 条断言 %d 通过**" % g + _N
                    + "- `cargo test --workspace` ⇒ **%d suites，running %d = passed %d + "
                      "ignored %d**%s" % (c + ((("（`%s` 实测）" % tip) if tip else ""),)) + _N)

        _r3_write(ga=(_ga_real + 1, _ga_real + 1))
        _r4a_rc, _r4a_dt = _r3_check()
        chk(_r4a_rc == 1 and ("实跑 %d" % _ga_real) in _r4a_dt,
            "R4a 断言数写成实跑+1 ⇒ rc=1 并点名实跑值（%r）" % (_r4a_dt,))

        _r3_write(ga=(_ga_real, _ga_real - 1))
        _r4f_rc, _r4f_dt = _r3_check()
        chk(_r4f_rc == 1 and "自相矛盾" in _r4f_dt,
            "R4f 「N 条断言 M 通过」两数不等 ⇒ rc=1（自相矛盾；%r）" % (_r4f_dt,))

        _r3_write(drop_ga=True)
        _r4b_rc, _r4b_dt = _r3_check()
        chk(_r4b_rc == 2 and "断言数类活锚为空" in _r4b_dt,
            "R4b 断言数整行删掉 ⇒ rc=2 判不了（退化输入；%r）" % (_r4b_dt,))

        _r3_write()
        _r4c_rc, _r4c_dt = _r3_check(goal_cmd=[
            sys.executable, "-I", "-B", os.path.join(_r3_root, "no-such-goal.py"), "selftest"])
        chk(_r4c_rc == 2 and "断言数类判不了" in _r4c_dt,
            "R4c `goal_gate selftest` 跑不起来 ⇒ rc=2 判不了（不是绿、也不是红；%r）" % (_r4c_dt,))

        with open(_r3_path, "w", encoding="utf-8") as fh:
            fh.write("> 历史：**%d 条断言 %d 通过**（旧记录）" % (_ga_real - 1, _ga_real - 1) + chr(10)
                     + "| 1 | 工具门 | ⇒ **%d 项全绿**；`--inventory` rc=0 |" % _n + chr(10)
                     + "清点 **%d = %d + %d + 0**" % (_m, _g, _o) + chr(10)
                     + "- `cargo test --workspace` ⇒ **%d suites，running %d = passed %d + ignored %d**（`%s` 实测）" % (_r3_car + (_r3_tip,)) + chr(10))
        _r4d_rc, _r4d_dt = _r3_check()
        chk(_r4d_rc == 2 and "断言数类活锚为空" in _r4d_dt,
            "R4d 断言数类的唯一活锚被『历史』排除 ⇒ rc=2（活锚地板；%r）" % (_r4d_dt,))

        with open(_r3_path, "w", encoding="utf-8") as fh:
            fh.write("> 历史：**%d 条断言 %d 通过**（伪造）" % (_ga_real + 1, _ga_real + 1) + chr(10)
                     + "| 1 | 工具门 | ⇒ **%d 项全绿**；`--inventory` rc=0 |" % _n + chr(10)
                     + "清点 **%d = %d + %d + 0**" % (_m, _g, _o) + chr(10)
                     + "- `cargo test --workspace` ⇒ **%d suites，running %d = passed %d + ignored %d**（`%s` 实测）" % (_r3_car + (_r3_tip,)) + chr(10))
        _r4e_rc, _r4e_dt = _r3_check()
        chk(_r4e_rc == 1 and "不能当历史" in _r4e_dt,
            "R4e 伪造历史（断言数排除值 ≥ 实跑）⇒ rc=1（%r）" % (_r4e_dt,))

        _r3_write(car=(141, 3366, 3303, 62))
        _r5a_rc, _r5a_dt = _r3_check()
        chk(_r5a_rc == 1 and "不自洽" in _r5a_dt,
            "R5a cargo 三元组 running ≠ passed+ignored ⇒ rc=1（自洽判据；%r）" % (_r5a_dt,))

        _r3_write(car_tip=None)
        _r5b_rc, _r5b_dt = _r3_check()
        chk(_r5b_rc == 2 and "没有标注测量 tip" in _r5b_dt,
            "R5b cargo 锚不标 tip ⇒ rc=2（无从对账；%r）" % (_r5b_dt,))

        _r3_write()   # 恢复带 tip 的形态：后面的牙只改证据、不改文档
        _r3_ev_write(drop=True)
        _r5c_rc, _r5c_dt = _r3_check()
        chk(_r5c_rc == 2 and "证据文件缺失" in _r5c_dt,
            "R5c 证据文件缺失 ⇒ rc=2 判不了（不是绿；%r）" % (_r5c_dt,))
        _r3_ev_write()

        _r3_ev_write(entries={})
        _r5d_rc, _r5d_dt = _r3_check()
        chk(_r5d_rc == 2 and ("证据里没有 tip `%s`" % _r3_tip) in _r5d_dt,
            "R5d 证据里没有该 tip（缺失/过期）⇒ rc=2（%r）" % (_r5d_dt,))
        _r3_ev_write()

        _r3_ev_write(entries={_r3_tip: {"suites": 141, "running": 3358, "passed": 3295,
                                        "ignored": 63, "rc": 0}})
        _r5e_rc, _r5e_dt = _r3_check()
        chk(_r5e_rc == 1 and "cargo 锚 running 写作 3366" in _r5e_dt,
            "R5e 证据数值与文档不符 ⇒ rc=1 并点名（%r）" % (_r5e_dt,))
        _r3_ev_write()

        _r3_ev_write(entries={_r3_tip: {"suites": 141, "running": 3366, "passed": 3303,
                                        "ignored": 63, "rc": 1}})
        _r5f_rc, _r5f_dt = _r3_check()
        chk(_r5f_rc == 2 and "不能当证据" in _r5f_dt,
            "R5f 该 tip 的实跑 rc≠0 ⇒ rc=2（失败的真跑不能当证据；%r）" % (_r5f_dt,))
        _r3_ev_write()

        _r3_write(drop_car=True)
        _r5g_rc, _r5g_dt = _r3_check()
        chk(_r5g_rc == 2 and "cargo 类活锚为空" in _r5g_dt,
            "R5g cargo 整行删掉 ⇒ rc=2 判不了（%r）" % (_r5g_dt,))

        with open(_r3_path, "w", encoding="utf-8") as fh:
            fh.write("> 历史：`cargo test --workspace` ⇒ **141 suites，running 3358 = passed 3295 + "
                     "ignored 63**（`%s` 实测）" % _r3_tip + chr(10)
                     + "| 1 | 工具门 | ⇒ **%d 项全绿**；`--inventory` rc=0 |" % _n + chr(10)
                     + "清点 **%d = %d + %d + 0**" % (_m, _g, _o) + chr(10)
                     + "- `goal_gate selftest` ⇒ **%d 条断言 %d 通过**" % (_ga_real, _ga_real) + chr(10))
        _r5h_rc, _r5h_dt = _r3_check()
        chk(_r5h_rc == 2 and "cargo 类活锚为空" in _r5h_dt,
            "R5h cargo 类的唯一活锚被『历史』排除 ⇒ rc=2（活锚地板；%r）" % (_r5h_dt,))

        with open(_r3_path, "w", encoding="utf-8") as fh:
            fh.write("> 历史：`cargo test --workspace` ⇒ **141 suites，running 3358 = passed 3295 + "
                     "ignored 63**（`%s` 实测）" % _r3_tip + chr(10)
                     + _r3_live_lines())
        _r5i_rc, _r5i_dt = _r3_check()
        chk(_r5i_rc == 1 and "不能当历史" in _r5i_dt,
            "R5i 排除行与活锚同一 tip 但数值不同 ⇒ rc=1（不能当历史；%r）" % (_r5i_dt,))

        _r3_write()   # R5i 手写过文档：先恢复干净形态，再单独动证据
        _r3_ev_write(entries={_r3_tip: {"suites": 141, "running": 3400, "passed": 3303,
                                        "ignored": 63, "rc": 0}})
        _r5j_rc, _r5j_dt = _r3_check()
        chk(_r5j_rc == 2 and ("不自洽" in _r5j_dt) and ("坏证据" in _r5j_dt),
            "R5j 证据自身 running ≠ passed+ignored ⇒ rc=2（坏证据 = 判不了，不是文档写错）"
            "（%r）" % (_r5j_dt,))
        _r3_ev_write(entries={_r3_tip: {"suites": 141, "running": 3366, "passed": 3303, "rc": 0}})
        _r5k_rc, _r5k_dt = _r3_check()
        chk(_r5k_rc == 2 and "缺字段" in _r5k_dt,
            "R5k 证据条目缺 ignored 字段 ⇒ rc=2（坏证据，判不了；%r）" % (_r5k_dt,))
        _r3_ev_write()

        _r5l_root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
        _r5l_head = subprocess.run(["git", "-C", _r5l_root, "rev-parse", "HEAD"],
                                   capture_output=True, text=True).stdout.strip()
        chk(bool(_r5l_head) and _tip_distance(_r5l_root, _r5l_head[:9]) == 0,
            "R5l 距离 info：真实 tip（HEAD 前缀）⇒ 0 个提交（实得 %r）"
            % (_tip_distance(_r5l_root, _r5l_head[:9]),))
        chk(_tip_distance(_r5l_root, "0" * 9) is None,
            "R5m 距离 info：查不到的 tip ⇒ None（**不判红**，只是不显示）")
        _r5y_rc, _r5y_dt = _r3_check()      # 夹具 tip 是合成的 ⇒ 距离显示不出来，但必须仍 rc=0
        chk(_r5y_rc == 0 and "距 HEAD" not in _r5y_dt,
            "R5n 合不成的 tip 不显示距离且**不判红**（info 通道不许变成红；%r）" % (_r5y_dt,))

        _r3_write()
        _r3_ev_write()
        _r3z_rc, _r3z_dt = _r3_check()
        chk(_r3z_rc == 0, "R4z/R5z 复原后仍 rc=0（%r）" % (_r3z_dt,))

        # ---- 认树 tip 三态 + 「登记项增减不判红」（卡 anchor-freshness-baseline）----
        _r3_write(anchor_tip=None)        # 三处活锚都没有 tip 标记
        _r3k_rc, _r3k_dt = _r3_check()
        chk(_r3k_rc == 2 and "没有标注认树 tip" in _r3k_dt and "行 1,2,3" in _r3k_dt,
            "R3k 活锚没有认树 tip 标记 ⇒ rc=2 判不了并点名行号（%r）" % (_r3k_dt,))
        _r3_write()                       # 标记在，但 tip 取不到（从合成解析器里删掉）
        del _fake_tip_map[_r3_tip]
        try:
            _r3l_rc, _r3l_dt = _r3_check()
        finally:
            _fake_tip_map[_r3_tip] = dict(_fake_tip_ok)
        chk(_r3l_rc == 2 and "认树锚判不了" in _r3l_dt and _r3_tip in _r3l_dt,
            "R3l 认树 tip 取不到 ⇒ rc=2 判不了（不许落成 PASS；%r）" % (_r3l_dt,))
        # 登记项增减**不判红**：认树 tip 是较早的树（少 1 项），文档数字与该 tip 一致 ⇒ PASS，
        # 差额只进 info（`HEAD 实况 … 项（认树 tip … 之后 +1：`<新增名>``）。
        _fake_tip_map["00000a1"] = {"items": _n - 1, "out_scope": _o,
                                    "names": _fake_tip_ok["names"][:-1]}
        _r3_write(table_n=_n - 1, body_n=_n - 1, tri=(_m - 1, _n - 1, _o), note_n=_n - 1,
                  anchor_tip="00000a1")
        _r3m_rc, _r3m_dt = _r3_check()
        chk(_r3m_rc == 0 and ("HEAD 实况 %d 项（认树 tip 00000a1 之后 +1" % _n) in _r3m_dt
            and ("`%s`" % _fake_tip_ok["names"][-1]) in _r3m_dt,
            "R3m REGISTRY 比认树 tip 多 1 项 ⇒ 仍 PASS，差额只进 info（%r）" % (_r3m_dt,))
        # 三处渲染指不同的树 ⇒ 各说各话 ⇒ rc=1（即便两棵树条数相同）。
        _fake_tip_map[_r3_tip2] = dict(_fake_tip_ok)
        _r3_write(anchor_tip_body=_r3_tip2)
        _r3n_rc, _r3n_dt = _r3_check()
        chk(_r3n_rc == 1 and "认树 tip 不一致" in _r3n_dt,
            "R3n 三处渲染的认树 tip 不同 ⇒ rc=1（%r）" % (_r3n_dt,))

        # ---- 真解析器（总监条件 a/b：git show + AST + 必须是 HEAD 祖先；不执行历史代码）----
        _r3o_repo = _tf_r3.mkdtemp(prefix="tsg-tiprepo-")
        _r3o_gate_dir = os.path.join(_r3o_repo, "tools", "hygiene")
        os.makedirs(_r3o_gate_dir, exist_ok=True)

        def _r3o_git(*args):
            return subprocess.run(
                ["git", "-C", _r3o_repo, "-c", "user.name=tsg-selftest",
                 "-c", "user.email=tsg@example.invalid", "-c", "core.autocrlf=false"]
                + list(args), capture_output=True, text=True, timeout=60, env=_clean_git_env())

        def _r3o_commit(items):
            with open(os.path.join(_r3o_gate_dir, "tool_selftest_gate.py"), "w",
                      encoding="utf-8") as fh:
                fh.write("REGISTRY = [\n" + "".join(
                    "    (\"t%d\", [\"tools/t%d.py\", \"--selftest\"], False),\n" % (i, i)
                    for i in range(items)) + "]\nOUT_OF_SCOPE = {\"tools/x.py\": \"why\"}\n")
            _r3o_git("add", "-A")
            _r3o_git("commit", "-q", "-m", "items=%d" % items)
            return _r3o_git("rev-parse", "HEAD").stdout.strip()

        _r3o_git("init", "-q")
        _r3o_a = _r3o_commit(2)
        _r3o_b = _r3o_commit(3)       # HEAD：3 项；A 是 HEAD 的祖先
        _r3o_ca, _ = registry_counts_at(_r3o_repo, _r3o_a[:9])
        _r3o_cb, _ = registry_counts_at(_r3o_repo, _r3o_b)
        chk(_r3o_ca is not None and _r3o_cb is not None
            and (_r3o_ca["items"], _r3o_ca["out_scope"], _r3o_ca["names"]) == (2, 1, ["t0", "t1"])
            and (_r3o_cb["items"], _r3o_cb["names"]) == (3, ["t0", "t1", "t2"]),
            "R3o 真解析器：祖先 tip（短号 / 全号）⇒ 该树实况 {items,out_scope,names}"
            "（git show + AST，不执行历史代码）")
        _r3o_x, _r3o_xwhy = registry_counts_at(_r3o_repo, "0" * 40)
        _r3o_y, _r3o_ywhy = registry_counts_at(_r3o_repo, "zzzz")
        chk(_r3o_x is None and "取不到" in _r3o_xwhy and _r3o_y is None and "hex" in _r3o_ywhy,
            "R3p 真解析器：tip 不在仓内 / 不是 hex ⇒ (None, 原因)")
        # 非祖先：另起一条独立历史当 HEAD ⇒ 旧 HEAD（3 项那棵）不再是祖先 ⇒ 判不了。
        _r3o_git("checkout", "-q", "--orphan", "side")
        _r3o_git("rm", "-rq", "--cached", ".")
        _r3o_c = _r3o_commit(9)
        _r3o_nb, _r3o_nbwhy = registry_counts_at(_r3o_repo, _r3o_b)
        _r3o_nc, _ = registry_counts_at(_r3o_repo, _r3o_c)
        chk(_r3o_nb is None and "不是 HEAD 的祖先" in _r3o_nbwhy and _r3o_nc is not None
            and _r3o_nc["items"] == 9,
            "R3q 真解析器：tip 不是 HEAD 的祖先 ⇒ 判不了（数字对得上也不算数；%r）"
            % (_r3o_nbwhy,))
        # （_r3o_repo 留给牙S8：它需要一个真实的 git 仓库来验「默认取 HEAD」，用完在那里删。）
        # AST 计数器对**本文件工作区版本**必须等于导入计数（与仓库历史无关的状态牙）。
        with open(os.path.abspath(__file__), encoding="utf-8") as fh:
            _r3p_counts = registry_counts_in_source(fh.read())
        chk(_r3p_counts["items"] == len(REGISTRY)
            and _r3p_counts["out_scope"] == len(OUT_OF_SCOPE)
            and _r3p_counts["names"] == [nm for nm, _a, _s in REGISTRY],
            "R3r AST 计数器对本文件 == 导入计数（items %d / out_scope %d / 名单同序）"
            % (len(REGISTRY), len(OUT_OF_SCOPE)))

        # ---- --sync-doc-anchors 回填（总监条件 d：先看 diff 再写；只动三处数字与 tip）----
        def _sync_read():
            with open(_r3_path, encoding="utf-8", newline="") as fh:
                return fh.read()

        _r3_write()                                  # 规范形态 = 手写 oracle
        _sync_canonical = _sync_read()
        _r3_write(table_n=_n + 3, body_n=_n + 3, tri=(_m + 3, _n + 3, _o), note_n=_n + 3)   # 陈旧：三处都多 3
        _sync_before = _sync_read()
        _sync_rc, _sync_msg, _sync_diff = sync_doc_anchors(_r3_root, tip=_r3_tip, resolver=_fake_tip)
        chk(_sync_rc == 1 and bool(_sync_diff) and "需要回填" in _sync_msg
            and _sync_read() == _sync_before,
            "TSG 牙S1 回填默认不写盘：需要回填 ⇒ rc=1 + 出 diff、文件逐字节未动")
        _sync_rc2, _sync_msg2, _sync_diff2 = sync_doc_anchors(
            _r3_root, tip=_r3_tip, write=True, resolver=_fake_tip)
        chk(_sync_rc2 == 0 and _sync_read() == _sync_canonical,
            "TSG 牙S2 --write 回填结果 == 规范形态（逐字节：只改了三处数字与 tip）")
        _sync_rc3, _sync_msg3, _sync_diff3 = sync_doc_anchors(
            _r3_root, tip=_r3_tip, write=True, resolver=_fake_tip)
        chk(_sync_rc3 == 0 and _sync_diff3 is None and _sync_read() == _sync_canonical,
            "TSG 牙S3 已一致 ⇒ rc=0、无 diff、不写盘（幂等）")
        _r3_sync_rc, _r3_sync_dt = _r3_check()
        chk(_r3_sync_rc == 0, "TSG 牙S4 回填后的文档过门：认树锚一致 rc=0（%r）" % (_r3_sync_dt,))
        # 只换 tip（两棵树条数相同）：只有标记里的 hex 变，数字与历史说明不动。
        _sync_rc5, _sync_msg5, _sync_diff5 = sync_doc_anchors(
            _r3_root, tip=_r3_tip2, write=True, resolver=_fake_tip)
        chk(_sync_rc5 == 0 and _sync_read() == _sync_canonical.replace(
                "认树 tip `%s`" % _r3_tip, "认树 tip `%s`" % _r3_tip2),
            "TSG 牙S5 换认树 tip（条数相同）⇒ 只有 tip 标记变、其余逐字节不动")
        # 历史说明不动（总监条件 d）：锚所在行带「此前 / 历史」叙事——里面也有数字、甚至同形的
        # `N 项全绿` / 清点三元组——回填只能改活区。构造：规范形态 + 两行历史尾；陈旧形态 = 同样的
        # 历史尾 + 活锚多 3。回填后必须与「规范形态 + 同样的历史尾」逐字节相等，且过门 rc=0。
        _s9_hist1 = ("；此前 2026-11-26 起 **80/85**，含 `manifest_merge_audit`；"
                     "历史：`8b7c9c281` 当时 **47 项全绿**")

        def _s9_with_history():
            # 按行尾保留切分：`_r3_write` 用文本模式写盘 ⇒ Windows 下合成文档是 CRLF（真实文档是
            # LF）；回填对两种行尾都必须原样保留，所以这里不能假设行尾形态。
            ls = _sync_read().splitlines(keepends=True)

            def _core(x):
                return x.rstrip("\r\n")

            c0, c1 = _core(ls[0]), _core(ls[1])
            assert c0.endswith(" |") and c1.endswith("）"), "牙S9 夹具形态变了"
            ls[0] = c0[:-2] + _s9_hist1 + " |" + ls[0][len(c0):]
            ls[1] = c1 + "；此前 清点 **60 = 55 + 5 + 0**" + ls[1][len(c1):]
            return "".join(ls)

        _r3_write()
        _s9_want = _s9_with_history()
        _r3_write(table_n=_n + 3, body_n=_n + 3, tri=(_m + 3, _n + 3, _o), note_n=_n + 3)
        _s9_stale = _s9_with_history()      # 先算内容，再开文件写（"w" 会先截断）
        with open(_r3_path, "w", encoding="utf-8", newline="") as fh:
            fh.write(_s9_stale)
        _s9_rc, _s9_msg, _s9_diff = sync_doc_anchors(
            _r3_root, tip=_r3_tip, write=True, resolver=_fake_tip)
        chk(_s9_rc == 0 and _sync_read() == _s9_want,
            "TSG 牙S9 锚所在行的「此前 / 历史」叙事逐字节不动（只改活区数字与 tip）")
        _s9_chk_rc, _s9_chk_dt = _r3_check()
        chk(_s9_chk_rc == 0 and "排除历史" in _s9_chk_dt,
            "TSG 牙S9 历史尾里的同形数字过门时仍被排除（rc=0；%r）" % (_s9_chk_dt,))
        _r3_write()                                  # 复原（tip = _r3_tip）
        # 活锚没有 tip 标记 ⇒ 拒改（不猜插入位置），文件未动。
        _r3_write(anchor_tip=None)
        _sync_before = _sync_read()
        _sync_rc6, _sync_msg6, _sync_diff6 = sync_doc_anchors(
            _r3_root, tip=_r3_tip, write=True, resolver=_fake_tip)
        chk(_sync_rc6 == 2 and "拒改" in _sync_msg6 and "行 1" in _sync_msg6
            and _sync_read() == _sync_before,
            "TSG 牙S6 活锚没有 tip 标记 ⇒ 拒改 rc=2、文件未动（%r）" % (_sync_msg6[:60],))
        _r3_write()
        _sync_rc7, _sync_msg7, _sync_diff7 = sync_doc_anchors(
            _r3_root, tip="00000b1", write=True, resolver=_fake_tip)
        chk(_sync_rc7 == 2 and "判不了" in _sync_msg7 and _sync_read() == _sync_canonical,
            "TSG 牙S7 认树 tip 判不了 ⇒ rc=2、不写盘")
        # 不传 tip ⇒ 取**仓库 HEAD** 的全 40 位，且默认不写盘。在 R3o 的临时 git 仓库里验——
        # **不碰真实仓库的计划文档**（变异体若让回填无视 write，对着真文档跑就会把它改掉）。
        _s8_doc_dir = os.path.join(_r3o_repo, "docs")
        os.makedirs(_s8_doc_dir, exist_ok=True)
        _s8_doc = os.path.join(_s8_doc_dir, "real-machine-window-plan-20261025.md")
        _r3_write()
        _s8_raw = _sync_read()
        with open(_s8_doc, "w", encoding="utf-8", newline="") as fh:
            fh.write(_s8_raw)
        _r3o_git("add", "-A")
        _r3o_git("commit", "-q", "-m", "plan doc")
        _s8_head = _r3o_git("rev-parse", "HEAD").stdout.strip()
        _sync_seen = []

        def _sync_capture(r, t):
            _sync_seen.append(t)
            return {"items": len(REGISTRY), "out_scope": len(OUT_OF_SCOPE),
                    "names": [nm for nm, _a, _s in REGISTRY]}, ""

        _s8_rc, _s8_msg, _s8_diff = sync_doc_anchors(_r3o_repo, resolver=_sync_capture)

        def _s8_untouched():
            with open(_s8_doc, encoding="utf-8", newline="") as fh:
                return fh.read() == _s8_raw

        chk(_sync_seen == [_s8_head] and re.fullmatch(r"[0-9a-f]{40}", _s8_head) is not None,
            "TSG 牙S8 不传 --tip ⇒ 取仓库 HEAD 的全 40 位（实得 %r）" % (_sync_seen[:1],))
        chk(_s8_rc == 1 and bool(_s8_diff) and _s8_untouched(),
            "TSG 牙S8b 不带 --write ⇒ 只出 diff（rc=1）、文档逐字节未动")
        _rm_tree(_r3o_repo)   # 本组新建的临时仓库用完即删
        _r3_write()
        _r3_ev_write()
        _r3zz_rc, _r3zz_dt = _r3_check()
        chk(_r3zz_rc == 0, "R3z/S 组复原后仍 rc=0（%r）" % (_r3zz_dt,))
        chk(r_c3["rc"] == NEED_RC and classify_rc(r_c3["rc"]) == NEED
            and "PowerShell" in r_c3["tail"],
            "TSG 牙C3 找不到 PowerShell ⇒ run_one rc=2/NEED（判不了，不抛异常）")
        # F3（review bdd1a28c）：`docs_delivery_gate` 的**守卫调用点**也要有牙——
        # 只删调用、函数留着时，那边的自测仍 52/52 绿（下一个人顺手摘掉链路不会红）。
        # 做法：把 _assert_fixture_consistent 换成抛异常的探针，再整跑一次 docs gate selftest；
        # 调用点若被删 ⇒ 探针不触发 ⇒ 那边 rc=0（本牙红）。
        import importlib.util as _ilu
        _dg_path = os.path.join(root, "tools", "hygiene", "docs_delivery_gate.py")
        _spec = _ilu.spec_from_file_location("_dg_probe", _dg_path)
        _dg = _ilu.module_from_spec(_spec)
        _spec.loader.exec_module(_dg)

        def _guard_bomb(*a, **k):
            raise _dg.GitUnavailable("守卫调用点牙（F3）：夹具必须过守卫")

        _real_guard = _dg._assert_fixture_consistent
        _dg._assert_fixture_consistent = _guard_bomb
        try:
            import contextlib as _cl3
            import io as _io3
            _buf3 = _io3.StringIO()
            with _cl3.redirect_stdout(_buf3):
                _f3_rc = _dg.selftest()
            _f3_out = _buf3.getvalue()
        finally:
            _dg._assert_fixture_consistent = _real_guard
        chk(_f3_rc == 2 and "守卫调用点牙" in _f3_out,
            "TSG 牙F3 docs gate 的守卫**调用点**在链路上（删调用 ⇒ 本牙红；rc=%r）" % (_f3_rc,))

        # F1rev（Leader 2026-10-27 反向要求）：`skip()` 是「把红变不红」的通道，必须证明它**不能**
        # 掩盖真正的 FAIL——PS 在场（which 假返回）且 PS 牙真失败 ⇒ 自测必须仍红。
        # 退化形态（A3/规则 19 空输入）：若内层 selftest 已无任何 ps_ 项可咬（PS 分发牙整块被删），
        # 内层会绿（rc=0）⇒ 下方 chk 立即 FAIL——本牙红，**不许静默空过**；
        # 把 ps_ 项改名则假 which 指向不存在的 shell，内层在 run_one 的 Popen 处炸（异常外泄，
        # run_one 只兜 build_cmd 的 RuntimeError）⇒ 同样不静默。
        if not _PROBE["active"]:
            _PROBE["active"] = True
            _real_which_f1 = shutil.which
            _real_run_one_f1 = globals()["run_one"]

            def _fake_which_f1(name, *a, **k):
                return ("C:/fake/pwsh.exe" if name in ("pwsh", "powershell")
                        else _real_which_f1(name, *a, **k))

            def _fake_run_one_f1(repo, name, argv, timeout):
                if name.startswith("ps_"):
                    return {"name": name, "argv": list(argv), "rc": 1, "elapsed_s": 0.0,
                            "tail": "fake PS failure（牙注入）", "timed_out": False}
                return _real_run_one_f1(repo, name, argv, timeout)

            globals()["shutil"].which = _fake_which_f1
            globals()["run_one"] = _fake_run_one_f1
            try:
                _buf_f1 = io.StringIO()
                with redirect_stdout(_buf_f1):
                    _rc_f1 = selftest()
                _out_f1 = _buf_f1.getvalue()
            finally:
                globals()["shutil"].which = _real_which_f1
                globals()["run_one"] = _real_run_one_f1
                _PROBE["active"] = False
            chk(_rc_f1 == 1 and any(l.startswith("FAIL TSG 牙14") for l in _out_f1.splitlines()),
                "TSG 牙F1rev PS 在场且 PS 牙真失败 ⇒ 自测仍红（rc=%r）；SKIP 通道没掩盖 FAIL" % (_rc_f1,))

        # ---- 三态（卡 openmir2-docs-gate-rc-semantics）：判不了 ≠ 证伪 ----
        needf = os.path.join(tmp, "need.py")
        with open(needf, "w", encoding="utf-8") as fh:
            fh.write("print('NEED fake: git 不可用 ⇒ 判不了（rc=2）')\nraise SystemExit(2)\n")
        r_need = run_one(tmp, "need", [needf], 30)
        chk(r_need["rc"] == 2 and classify_rc(r_need["rc"]) == NEED,
            "TSG 牙13a 假·判不了（rc=2）⇒ classify=NEED（不是 FAIL）")
        reg13 = [("ok", [okf], False), ("need", [needf], False)]
        saved13 = REGISTRY
        REGISTRY = reg13
        try:
            buf = io.StringIO()
            with redirect_stdout(buf):
                _res13, rc13 = run(tmp, check_inventory=False)
            out13 = buf.getvalue()
        finally:
            REGISTRY = saved13
        chk(rc13 == 3 and "NEED" in out13 and "需人工 1" in out13 and "红 0" in out13,
            "TSG 牙13b 绿+判不了 ⇒ 门 rc=3、NEED 单列、红仍 0（%r）" % rc13)
        REGISTRY = [("ok", [okf], False), ("need", [needf], False), ("bad", [badf], False)]
        try:
            buf13c_ = io.StringIO()
            with redirect_stdout(buf13c_):
                _res13c, rc13c = run(tmp, check_inventory=False)
            out13c = buf13c_.getvalue()
        finally:
            REGISTRY = saved13
        chk(rc13c == 2 and "需人工 1" in out13c and "红 1" in out13c,
            "TSG 牙13c 绿+判不了+红 ⇒ 门 rc=2（红压过需人工）且两者各自计数")

        # ---- 预算形态（卡 `openmir2-tool-gate-budget-under-load`，2026-12-08）----
        # 牙 B1（假绿必须死）：总墙钟极小 ⇒ 首项跑完、次项走 NOT-RUN、**没有 FAIL** ⇒
        # 旧实现的 rc=0 假绿必须变 rc=2，且 NOT-RUN 进「需人工」桶 + 结构化行可 grep。
        REGISTRY = [("ok1", [okf], False), ("ok2", [okf], False)]
        try:
            bufB1 = io.StringIO()
            with redirect_stdout(bufB1):
                _resB1, rcB1 = run(tmp, total_timeout=0.001, check_inventory=False)
            outB1 = bufB1.getvalue()
        finally:
            REGISTRY = saved13
        chk(rcB1 == 2 and "BUDGET_EXHAUSTED" in outB1 and "NOT-RUN" in outB1
            and "需人工 1" in outB1 and "红 0" in outB1,
            "TSG 牙B1 总墙钟耗尽且无 FAIL ⇒ rc=2（不再假绿）+ BUDGET_EXHAUSTED + NOT-RUN 计入需人工（%r）"
            % rcB1)
        # 牙 B2（钳断 124 ≠ 工具 124）：把 run_one 换成恒回 124，预算 < 单项 timeout ⇒
        # 该项按 BUDGET_CLIPPED 记 NEED（不计红），门 rc=2 由预算形态给出。
        _real_run_one_b = globals()["run_one"]

        def _fake_run_one_124(repo_, name_, argv_, timeout_):  # noqa: ARG001
            return {"name": name_, "argv": [str(a) for a in argv_], "rc": 124,
                    "elapsed_s": float(timeout_), "timed_out": True,
                    "tail": "TIMEOUT after %.1fs（牙注入）" % timeout_}

        globals()["run_one"] = _fake_run_one_124
        REGISTRY = [("slow", [okf], False)]
        try:
            bufB2 = io.StringIO()
            with redirect_stdout(bufB2):
                _resB2, rcB2 = run(tmp, timeout=300, total_timeout=2, check_inventory=False)
            outB2 = bufB2.getvalue()
        finally:
            REGISTRY = saved13
            globals()["run_one"] = _real_run_one_b
        chk(rcB2 == 2 and "BUDGET_CLIPPED" in outB2 and "红 0" in outB2
            and "需人工 1" in outB2 and "BUDGET_EXHAUSTED" in outB2,
            "TSG 牙B2 残余预算钳断的 124 ⇒ NEED+BUDGET_CLIPPED（不计红），门 rc=2 由预算形态给出（%r）"
            % rcB2)
        # 牙 B3（两形态不混同）：无预算（total_timeout=0 ⇒ 不设 deadline）时同一 124
        # 必须仍判 FAIL 红，且不得出现 BUDGET_CLIPPED。
        globals()["run_one"] = _fake_run_one_124
        REGISTRY = [("slow", [okf], False)]
        try:
            bufB3 = io.StringIO()
            with redirect_stdout(bufB3):
                _resB3, rcB3 = run(tmp, timeout=300, total_timeout=0, check_inventory=False)
            outB3 = bufB3.getvalue()
        finally:
            REGISTRY = saved13
            globals()["run_one"] = _real_run_one_b
        chk(rcB3 == 2 and "红 1" in outB3 and "BUDGET_CLIPPED" not in outB3
            and "BUDGET_EXHAUSTED" not in outB3,
            "TSG 牙B3 真工具 124（无预算钳断）仍判红，不得与 BUDGET_CLIPPED 混同（%r）" % rcB3)
        # 牙7/牙8：**门自己必须先能超时退出**。只杀直接子进程时，孙进程占着 stdout ⇒
        # 第二次 communicate() 等 EOF ⇒ 门无限挂住（本卡实证 pid 1772）/ 300s 上限形同虚设。

        def _bounded(cmd, secs, env=None):
            """跑子进程并按**进程树**终止；返回 (rc|None, out, elapsed)。"""
            t0 = time.time()
            pr = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, env=env,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  text=True, encoding="utf-8", errors="replace")
            try:
                o, e = pr.communicate(timeout=secs)
                return pr.returncode, (o or "") + (e or ""), time.time() - t0
            except subprocess.TimeoutExpired:
                _kill_tree(pr)
                try:
                    o, e = pr.communicate(timeout=10)
                except subprocess.TimeoutExpired:
                    o, e = "", ""
                return None, (o or "") + (e or ""), time.time() - t0

        gate_py = os.path.join(root, "tools", "hygiene", "tool_selftest_gate.py")
        rc7, out7, el7 = _bounded([sys.executable, "-I", "-B", gate_py, "--repo", tmp,
                                   "--selftest-hang-probe", "--timeout", "2"], 25)
        # 墙钟必须≈单项超时（2s）；若进程树没杀掉，会退到 10s 兜底 → ~12s ⇒ 牙红。
        chk(rc7 == 2 and "hang" in out7 and "TIMEOUT" in out7 and el7 < 8,
            "TSG 牙7 挂住的项 ⇒ 进程树终止 + rc=2 + 点名（%.1fs < 8s）" % el7)
        rc8, out8, el8 = _bounded([sys.executable, "-I", "-B", gate_py, "--repo", tmp,
                                   "--selftest-hang-probe", "--timeout", "300",
                                   "--total-timeout", "3"], 25)
        # 未跑项必须**可 grep**：点名（after）+ 标记 NOT-RUN + 原因「总墙钟」，不能只有 rc=124。
        chk(rc8 == 2 and "总墙钟" in out8 and "NOT-RUN" in out8 and "after" in out8
            and el8 < 20,
            "TSG 牙8 总墙钟 3s ⇒ rc=2，滞留项点名可 grep（NOT-RUN + after，%.1fs）" % el8)
        # 牙9：**关掉进程树终止**（只 kill 直接子进程）⇒ 孙进程仍持 stdout，门必须靠
        # 10s 兜底返回 rc=2，**不许挂住**。这条把「兜底」本身钉住，与牙7（树终止生效）可区分。
        pidfile = os.path.join(tmp, "hang-grand.pid")
        env9 = dict(os.environ)
        env9["TSG_HANG_PIDFILE"] = pidfile
        grand = ""
        try:
            rc9, out9, el9 = _bounded([sys.executable, "-I", "-B", gate_py, "--repo", tmp,
                                       "--selftest-hang-probe", "--timeout", "2",
                                       "--selftest-no-tree-kill"], 35, env=env9)
        finally:
            # 失败路径也必须收尾：断言先红时不许把孙进程留在机器上
            try:
                with open(pidfile, encoding="utf-8") as fh:
                    grand = fh.read().strip()
            except OSError:
                grand = ""
            if grand.isdigit():
                if os.name == "nt":
                    _bounded(["taskkill", "/F", "/PID", grand], 10)
                else:
                    try:
                        os.kill(int(grand), signal.SIGKILL)
                    except (ProcessLookupError, PermissionError):
                        pass
        # 收尾后再断言：pidfile 里的 PID 必须已经不存在
        alive9 = False
        if grand.isdigit():
            if os.name == "nt":
                tl = _bounded(["tasklist", "/FI", "PID eq %s" % grand], 10)[1]
                alive9 = grand in (tl or "")
            else:
                try:
                    os.kill(int(grand), 0)
                    alive9 = True
                except (ProcessLookupError, PermissionError):
                    alive9 = False
        chk(rc9 == 2 and "TIMEOUT" in out9 and 10 <= el9 < 30 and grand.isdigit()
            and not alive9,
            "TSG 牙9 关掉树终止 ⇒ 10s 兜底生效：rc=2、%.1fs 返回、孙进程已清理（%s）"
            % (el9, grand or "无孙PID"))
        # 牙10：隐藏开关**不许**在真实门跑/`--selftest` 里生效（防「牙自己变成漏洞」）
        import argparse as _ap
        import contextlib
        import io as _io
        saved_flag = _TREE_KILL_DISABLED

        def _flag_case(**kw):
            a = _ap.Namespace(selftest=False, selftest_hang_probe=False,
                              selftest_no_tree_kill=True)
            for k, v in kw.items():
                setattr(a, k, v)
            buf = _io.StringIO()
            with contextlib.redirect_stderr(buf):
                got = _apply_test_flag(a, err=buf)
            globals()["_TREE_KILL_DISABLED"] = False   # 每个分支后复位
            return got, buf.getvalue()

        got_probe, _ = _flag_case(selftest_hang_probe=True)
        got_self, warn_self = _flag_case(selftest=True)
        got_none, warn_none = _flag_case()
        globals()["_TREE_KILL_DISABLED"] = saved_flag
        chk(got_probe is True and got_self is False and got_none is False
            and "不作用于 --selftest" in warn_self
            and "只在 --selftest-hang-probe" in warn_none,
            "TSG 牙10 隐藏开关：仅挂住夹具生效；--selftest/真实路径 ⇒ 忽略 + WARN")
        buf10 = _io.StringIO()
        with contextlib.redirect_stderr(buf10):
            rc10 = main(["--repo", tmp, "--selftest-no-tree-kill",
                         "--only", "no-such-entry"])
        chk(rc10 == 2 and "WARN" in buf10.getvalue()
            and _TREE_KILL_DISABLED == saved_flag,
            "TSG 牙10b 真实路径 --only 未知项：开关被忽略 + WARN，rc=2")
        # 牙D1（卡 openmir2-tool-gate-detached-pwsh-hang）：**无控制台等效条件**下两个真
        # selftest 必须 ≤60s 且 rc 正确，且不新增 stamp-binaries-selftest-* 残留。
        # 构造：驱动 python 先把**自身**错误模式清成 0（= detach 隐藏 pwsh / 管道捕获下子进程
        # 的默认态，本卡实测的挂起根因），再用 PIPE 起真 selftest ⇒ 非 PE 夹具会弹系统硬错误框。
        # 修复前：挂起（本卡 90s 超时实证）；修复后：门/selftest 抑制 ⇒ 秒级绿。
        if os.name != "nt" or not have_ps:
            skip("TSG 牙D1 无控制台负例（需要 Windows + PowerShell）")
        else:
            drv = os.path.join(tmp, "no_console_driver.py")
            with open(drv, "w", encoding="utf-8") as fh:
                fh.write(
                    "import ctypes, os, subprocess, sys, tempfile, time\n"
                    "ctypes.windll.kernel32.SetErrorMode(0)  # 构造 detach 默认（无 SEM_FAILCRITICALERRORS）\n"
                    "t0 = time.time()\n"
                    "sys.stdout.write('DRIVER TMPDIR=%s TEMP=%s TMP=%s GETTEMP=%s\\n' % (os.environ.get('TMPDIR'), os.environ.get('TEMP'), os.environ.get('TMP'), tempfile.gettempdir()))\n"
                    "p = subprocess.Popen([sys.executable, '-I', '-B', sys.argv[1], '--repo', sys.argv[2],\n"
                    "                      '--only', sys.argv[3], '--timeout', '240', '--total-timeout', '360'],\n"
                    "                     stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,\n"
                    "                     stderr=subprocess.PIPE, text=True, encoding='utf-8', errors='replace')\n"
                    "try:\n"
                    "    out, err = p.communicate(timeout=400)\n"
                    "    sys.stdout.write('DRIVER rc=%d elapsed=%.1f\\n' % (p.returncode, time.time() - t0))\n"
                    "    sys.stdout.write(out or '')\n"
                    "except subprocess.TimeoutExpired:\n"
                    "    p.kill()\n"
                    "    sys.stdout.write('DRIVER rc=124 elapsed=%.1f TIMEOUT\\n' % (time.time() - t0))\n")
            # **卡 `openmir2-tool-gate-d1c-private-temp-root`（2026-12-09）**：旧判据扫**共享系统
            # temp**（`tempfile.gettempdir()`）的前后差集 ⇒ 多会话并发跑工具门时，另一会话**在飞**
            # 的 `stamp-binaries-selftest-*` 落进同一根 ⇒ 被当成本次残留 ⇒ 假红（47 实测两次；
            # 同树单跑 98/98 绿）。改为**私有 temp 根**，且子进程树三键同值：Python `tempfile`
            # 根序 TMPDIR→TEMP→TMP、pwsh/.NET 看 TEMP/TMP ⇒ 只设一两个键隔离不住。
            _priv_tmp = os.path.join(tmp, "d1c-private-temp")
            os.makedirs(_priv_tmp, exist_ok=True)
            _d1c_env = os.environ.copy()
            for _k in ("TMPDIR", "TEMP", "TMP"):
                _d1c_env[_k] = _priv_tmp

            # **卡 `openmir2-tool-gate-d1c-root-binding-residuals`（2026-12-09，84 review P3①）**：
            # 判据根与快照根**单一绑定**——`_d1c_stamp_dirs()` 不收 root 参数，只认
            # `_d1c_judge_root`；谁把判据根改回共享根（`tempfile.gettempdir()`），快照、残差与
            # 牙 D1c-a 的取样根**同时**改变 ⇒ 牙必红（持久，不依赖真并发复现）。
            _d1c_judge_root = _priv_tmp

            def _d1c_stamp_dirs():
                """判据唯一取证根 = `_d1c_judge_root`（快照/残差/牙同源；共享根不参与）。"""
                return {n for n in os.listdir(_d1c_judge_root)
                        if n.startswith("stamp-binaries-selftest-")}

            _left_before = _d1c_stamp_dirs()
            for _item in ("stamp_binaries", "bin_provenance"):
                _rcD, _outD, _elD = _bounded(
                    [sys.executable, "-I", "-B", drv, gate_py, root, _item], 480,
                    env=_d1c_env)
                # **判据不是墙钟**（e6 P1：60s 边界负载下 39s/61s 抖动误伤；e6 初判④：
                # 单项超时不得超过总墙钟，否则 driver 先被外层杀）。层级：
                # 单项 240s < 总 360s < communicate 400s < 外层 _bounded 480s；
                # 真挂起 = 单项 240s 超时 ⇒ 门 rc≠0 ⇒ 下面 rc==0 子句红；负载只让正常项变慢
                # （e6 实测 D1 37.3s/14.6s；本机重载 56s 仍绿），460s 上限只兜异常。
                # 卡 openmir2-tool-selftest-inventory-d1-hygiene-20261225：去掉子串 PASS 弱匹配，
                # 收紧为行首精确 PASS rc=0 行 + 无门级后缀的精确 TOTAL 行（内层未分类/预算问题必红）；
                # 原 _rcD==0、"DRIVER rc=0"、_elD<460 与 D1d 私有根三键、D1c 零残留全部保留。
                chk(_rcD == 0 and "DRIVER rc=0" in _outD and _elD < 460
                    and re.search(r"^PASS[ \t]+" + re.escape(_item) + r"[ \t]+rc=0[ \t]+[0-9.]+s",
                                  _outD, re.M) is not None
                    and re.search(r"^TOTAL 1 项：绿 1 / 红 0 / 需人工 0 / 跳过 0[ \t]*\r?$",
                                  _outD, re.M) is not None,
                    "TSG 牙D1 %s 无控制台等效条件 ⇒ rc=0 且 TOTAL 无后缀（%.1fs；driver rc=%r）"
                    % (_item, _elD, _rcD))
                # 覆盖证明（卡验收③）：driver 看到的三键都等于私有根；它 `Popen` 起的门子进程
                # 继承同一 env ⇒ 门内 `tempfile.gettempdir()` 与 pwsh 的 TEMP/TMP 都落在私有根。
                chk(("DRIVER TMPDIR=%s TEMP=%s TMP=%s GETTEMP=%s"
                     % (_priv_tmp, _priv_tmp, _priv_tmp, _priv_tmp)) in _outD,
                    "TSG 牙D1d %s driver 三键与 tempfile 根都==私有根（%s）"
                    % (_item, _priv_tmp))
            _residue = _d1c_stamp_dirs() - _left_before
            chk(not _residue,
                "TSG 牙D1c 挂住/超时后 selftest 自清临时目录（私有根 %s；新增残留 %r）"
                % (_priv_tmp, sorted(_residue)))
            # 牙D1c-a（判据不空转）：私有根人为留残留 ⇒ 判定必须看得见（真实判据即「必红」）。
            _priv_seed = os.path.join(_priv_tmp, "stamp-binaries-selftest-privtooth")
            try:
                os.makedirs(_priv_seed, exist_ok=True)
                chk("stamp-binaries-selftest-privtooth"
                    in (_d1c_stamp_dirs() - _left_before),
                    "TSG 牙D1c-a 私有根残留必被判定（判据不空转）")
            finally:
                shutil.rmtree(_priv_seed, ignore_errors=True)
            # 牙D1c-b（判据绑定私有根，不回到共享根）：共享根视角的同形目录不进私有根判定。
            # **刻意不在真共享 temp 里落干扰物**——那会反过来污染并发会话的旧版门；
            # 并发绿由两进程同时跑 selftest 的实测覆盖（见 patch evidence）。
            _shared_like = os.path.join(tmp, "shared-like-temp")
            os.makedirs(_shared_like, exist_ok=True)
            _shared_seed = os.path.join(_shared_like, "stamp-binaries-selftest-sharedtooth")
            try:
                os.makedirs(_shared_seed, exist_ok=True)
                chk("stamp-binaries-selftest-sharedtooth"
                    not in (_d1c_stamp_dirs() - _left_before),
                    "TSG 牙D1c-b 判定只看私有根（共享根视角的残留不参与）")
            finally:
                shutil.rmtree(_shared_seed, ignore_errors=True)
                shutil.rmtree(_shared_like, ignore_errors=True)
            # 牙D1c-c（P3① 持久绑定牙）：判据根**必须就是**私有根。把 `_d1c_judge_root`
            # 改回共享根（如 `tempfile.gettempdir()`）⇒ 本牙直接红，无需真并发；D1c-a 同时
            # 因取样根漂移而红（双保险）。
            chk(os.path.realpath(_d1c_judge_root) == os.path.realpath(_priv_tmp),
                "TSG 牙D1c-c 判据根==私有根（单一绑定；改回共享根必红；绑定=%s）"
                % _d1c_judge_root)
        # 牙11（M3）：--inventory 出现 UNCLASSIFIED ⇒ rc=2（不再恒 0），并点名
        _orig_discover = discover

        def _fake_discover():
            return sorted(set(_orig_discover()) | {"tools/__fake_unclassified__.py"})

        globals()["discover"] = _fake_discover
        _reg_before11 = REGISTRY
        globals()["REGISTRY"] = saved      # 上面为牙1-6 换成了假注册表，这里必须换回真表
        try:
            buf11 = _io.StringIO()
            with contextlib.redirect_stdout(buf11):
                _rows11, rc11 = inventory(root)
        finally:
            globals()["discover"] = _orig_discover
        chk(rc11 == 2 and "UNCLASSIFIED" in buf11.getvalue(),
            "TSG 牙11 --inventory 有 UNCLASSIFIED ⇒ rc=2 并点名（M3）")
        # 牙11b（A2）：**合成 discover**——只返回 REGISTRY 里的文件，不依赖真实仓库状态。
        _gate_files = sorted({a[0] for _n, a, _s in saved})

        def _fake_clean_discover():
            return list(_gate_files)

        globals()["discover"] = _fake_clean_discover
        try:
            buf11b = _io.StringIO()
            with contextlib.redirect_stdout(buf11b):
                _rows11b, rc11b = inventory(root)
        finally:
            globals()["discover"] = _orig_discover
            globals()["REGISTRY"] = _reg_before11   # 交回牙1-6 的假注册表，保持外层 finally 语义
        chk(rc11b == 0 and "UNCLASSIFIED" not in buf11b.getvalue(),
            "TSG 牙11b（合成 discover）无未分类 ⇒ rc=0（不看真实仓库）")

        # 牙12（A3/F1）：全跑末尾的显式 inventory 检查——**纯合成 discover**（不并真实仓库），
        # 否则「仓库多出一个未分类工具」会把本牙弄红，重演 A2 要消灭的失效模式。
        def _fake_unc_discover():
            return list(_gate_files) + ["tools/__fake_unclassified__.py"]

        globals()["REGISTRY"] = saved
        globals()["discover"] = _fake_unc_discover
        try:
            buf12 = _io.StringIO()
            with contextlib.redirect_stdout(buf12):
                rc12, un12 = inventory_gate_rc()
        finally:
            globals()["discover"] = _orig_discover
            globals()["REGISTRY"] = _reg_before11
        chk(rc12 == 2 and un12 == ["tools/__fake_unclassified__.py"]
            and "UNCLASSIFIED tools/__fake_unclassified__.py" in buf12.getvalue(),
            "TSG 牙12 全跑 inventory 检查：未分类>0 ⇒ rc=2 并单独点名（A3）")
        # 牙12b（F2 接线）：假 discover + **真 run()**；把 run() 末尾的 inventory 接线删掉 ⇒ 本牙红。
        _reg_before12b = REGISTRY

        def _fake_unc_discover2():
            return [okf, "tools/__fake_unclassified__.py"]

        globals()["REGISTRY"] = [("ok", [okf], False)]
        globals()["discover"] = _fake_unc_discover2
        try:
            buf12b = _io.StringIO()
            with contextlib.redirect_stdout(buf12b):
                _res12b, rc12b = run(tmp, timeout=30)
        finally:
            globals()["discover"] = _orig_discover
            globals()["REGISTRY"] = _reg_before12b
        chk(rc12b == 2
            and "UNCLASSIFIED tools/__fake_unclassified__.py" in buf12b.getvalue(),
            "TSG 牙12b（F2）真 run() + 假未分类 ⇒ rc=2 且打印 UNCLASSIFIED（接线牙）")
        # 牙12c（卡 anchor-freshness-baseline，2026-12-05）：**门级检查必须上汇总行**。
        # 认树锚（DOC_ANCHORS）判红/判不了时 rc 早就对（2/3），但汇总行 `TOTAL … 红 b`
        # 只数注册项 ⇒ master 0c00069ed 实况：`TOTAL 81 项：绿 81 / 红 0` 与
        # `FAIL DOC_ANCHORS`、rc=2 同屏。未分类这类门级红此前已有 `；**未分类 N**` 后缀，
        # 认树锚没有 ⇒ 同一行对两类门级红处理不一致。本牙钉三件事：
        #   ① run() 级接线：doc_rc=1 ⇒ rc=2、doc_rc=2 ⇒ rc=3（删 rc 分支 ⇒ 红）；
        #   ② 汇总行带 `认树锚 FAIL` / `认树锚 NEED` 后缀（删后缀 ⇒ 红；注册项红仍 0）；
        #   ③ 认树锚一致 ⇒ rc=0 且汇总行不带任何门级后缀。
        # 全合成：假 discover（无未分类）+ 假 check_doc_anchors + 真 run()，不看真实仓库。
        _reg_before12c = REGISTRY
        _doc_before12c = globals()["check_doc_anchors"]

        def _fake_clean_discover12c():
            return [okf]

        def _run12c(doc_result):
            globals()["REGISTRY"] = [("ok", [okf], False)]
            globals()["discover"] = _fake_clean_discover12c
            globals()["check_doc_anchors"] = (
                lambda repo, evidence_path=None, goal_cmd=None: doc_result)
            buf = _io.StringIO()
            try:
                with contextlib.redirect_stdout(buf):
                    _res, rc = run(tmp, timeout=30)
            finally:
                globals()["discover"] = _orig_discover
                globals()["REGISTRY"] = _reg_before12c
                globals()["check_doc_anchors"] = _doc_before12c
            total = [l for l in buf.getvalue().splitlines() if l.startswith("TOTAL ")]
            return rc, buf.getvalue(), (total[-1] if total else "")

        _rc12c_red, _out12c_red, _total12c_red = _run12c((1, "合成：N 项锚不一致"))
        chk(_rc12c_red == 2 and "FAIL DOC_ANCHORS" in _out12c_red
            and "认树锚 FAIL" in _total12c_red and "红 0" in _total12c_red,
            "TSG 牙12c 认树锚判红 ⇒ 门 rc=2 且汇总行带「认树锚 FAIL」（注册项红仍 0）（rc=%r / %r）"
            % (_rc12c_red, _total12c_red))
        _rc12c_need, _out12c_need, _total12c_need = _run12c((2, "合成：认树锚判不了"))
        chk(_rc12c_need == 3 and "NEED DOC_ANCHORS" in _out12c_need
            and "认树锚 NEED" in _total12c_need,
            "TSG 牙12c-b 认树锚判不了 ⇒ 门 rc=3 且汇总行带「认树锚 NEED」（rc=%r / %r）"
            % (_rc12c_need, _total12c_need))
        _rc12c_ok, _out12c_ok, _total12c_ok = _run12c((0, "合成：认树锚一致"))
        chk(_rc12c_ok == 0 and "PASS DOC_ANCHORS" in _out12c_ok
            and "认树锚" not in _total12c_ok and "未分类" not in _total12c_ok,
            "TSG 牙12c-c 认树锚一致 ⇒ rc=0 且汇总行不带门级后缀（%r）" % _total12c_ok)
        # 牙12d（卡 openmir2-tool-selftest-inventory-d1-hygiene-20261225）：inventory 三态分类
        # 与「已登记不误报」纯内存回归牙。不跑子进程、不递归调门、不碰真实仓库文件。
        _disc_before12d = globals()["discover"]
        _reg_before12d = REGISTRY
        _fake_un12d = "tools/__fake_unclassified_tooth12d__.py"
        _reg0_12d = next(a[0] for _n, a, _s in saved if a[0].endswith(".py"))
        _oos0_12d = sorted(OUT_OF_SCOPE)[0]
        try:
            globals()["REGISTRY"] = saved
            globals()["discover"] = lambda: [_reg0_12d, _oos0_12d, _fake_un12d]
            _rows12d = {r["tool"]: r["status"] for r in inventory_rows()}
            _un12d = unclassified_tools()
        finally:
            globals()["discover"] = _disc_before12d
            globals()["REGISTRY"] = _reg_before12d
        chk(_rows12d.get(_reg0_12d) == "IN_GATE"
            and _rows12d.get(_oos0_12d, "").startswith("OUT_OF_SCOPE: ")
            and _rows12d.get(_fake_un12d) == "UNCLASSIFIED",
            "TSG 牙12d inventory 三态精确分类（IN_GATE / OUT_OF_SCOPE / UNCLASSIFIED 各归其位）")
        chk(_un12d == [_fake_un12d],
            "TSG 牙12d-b 未分类清单只抓漏登项：已登记与 OUT_OF_SCOPE 均不误报（%r）" % _un12d)
    finally:
        REGISTRY = saved
    print("%s: tool_selftest_gate selftest %d/%d%s"
          % ("GREEN" if not fail else "RED", ok, ok + fail,
             ("（SKIP %d）" % skip_n) if skip_n else ""))
    return 0 if not fail else 1


def main(argv=None):
    global REGISTRY
    ap = argparse.ArgumentParser(description="工具自测门禁（跑注册表里的 selftest）")
    ap.add_argument("--repo", default=None)
    ap.add_argument("--only", default="")
    ap.add_argument("--skip", default="")
    ap.add_argument("--timeout", type=int, default=300,
                    help="单项墙钟（秒），超时按进程树终止并判红，默认 300")
    ap.add_argument("--total-timeout", type=int, default=1200,
                    help="总墙钟（秒），超时后未跑的项判红并点名，默认 1200（< CI 任务 1500s=25m；"
                         "当前 REGISTRY %d 项；2026-12-09 按 91 项空载实测 609.7s（交付头默认跑）"
                         "/ 724s（base 基线）重校准，约 1.66–1.97× 余量）；0=不限" % len(REGISTRY))
    ap.add_argument("--json", default=None)
    ap.add_argument("--inventory", action="store_true")
    ap.add_argument("--selftest", action="store_true")
    ap.add_argument("--sync-doc-anchors", action="store_true",
                    help="把认树锚文档的三处活锚回填成 --tip（默认 HEAD）的实况后退出；"
                         "默认只打印 diff，带 --write 才写盘")
    ap.add_argument("--tip", default="",
                    help="--sync-doc-anchors 用的认树 tip（7–40 位小写 hex；默认 HEAD）")
    ap.add_argument("--write", action="store_true",
                    help="--sync-doc-anchors 真正写盘（不带 = 只看 diff）")
    ap.add_argument("--selftest-hang-probe", action="store_true", help=argparse.SUPPRESS)
    ap.add_argument("--selftest-no-tree-kill", action="store_true", help=argparse.SUPPRESS)
    args = ap.parse_args(argv)
    suppress_hard_error_dialogs()
    # 守卫必须在 `--selftest` 分支之前：否则 `--selftest --selftest-no-tree-kill` 会被静默忽略。
    _apply_test_flag(args)
    if args.sync_doc_anchors:
        rc, msg, diff = sync_doc_anchors(repo_root(args.repo), tip=(args.tip or None),
                                         write=args.write)
        print(msg)
        if diff:
            sys.stdout.write(diff)
        return rc
    if args.selftest:
        return selftest()
    if args.selftest_hang_probe:
        # 仅供自测：把注册表换成「一个会挂住的项 + 一个正常项」，复现挂住与总墙钟两条路径。
        print("WARN: --selftest-hang-probe 是自测夹具，不是一次真实的门跑", file=sys.stderr)
        REGISTRY = [("hang", ["-c", _HANG_CODE], False),
                    ("after", ["-c", "print('ok')"], False)]
    repo = repo_root(args.repo)
    if args.inventory:
        _rows, inv_rc = inventory(repo)
        return inv_rc
    only = [x for x in args.only.split(",") if x]
    skip = [x for x in args.skip.split(",") if x]
    known = {n for n, _a, _s in REGISTRY}
    unknown = sorted((set(only) | set(skip)) - known)
    if unknown:
        # 用法错 ⇒ rc=2（F3：此前 raise SystemExit(str) 会得到 rc=1，与文档不一致）
        print("tool_selftest_gate: 未知条目 %s（可用：--inventory 或 REGISTRY）"
              % ", ".join(unknown), file=sys.stderr)
        return 2
    results, rc = run(repo, only=only, skip=skip, timeout=args.timeout,
                      total_timeout=args.total_timeout)
    if args.json:
        with open(args.json, "w", encoding="utf-8") as fh:
            json.dump({"format": "tool-selftest-gate/1", "repo": repo,
                       "results": results, "rc": rc}, fh, ensure_ascii=False, indent=2)
    return rc


if __name__ == "__main__":
    sys.exit(main())
