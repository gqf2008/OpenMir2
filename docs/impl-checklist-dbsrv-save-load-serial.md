# openmir2-dbsrv-save-load-serial — 实现片清单草案（design R2 @9e11e338；等 1d+7c 双通过 + 总监开实现）

- 基准：design R2 `bc3118a4…`（issue `9e11e338…`）；base `b09c1df1a`；worktree `.worktrees/dbsrv-save-load-serial` / 分支 `feat/openmir2-dbsrv-save-load-serial`。本清单仅准备，不改生产码。
- 范围：阶段 1（索引迁移+D-* 登记+preflight+docs）；阶段 2–4 仅在阶段 1 实测未达目标且经设计评审/总监批准并取 T-* 后实施。主库 `mir2_db` 不在授权/范围；`mir2_bf_db` 不改（其 preflight rc2 为预期部署缺口，门禁只要求目标窗口库 rc0）。

## 0. 开工前置（硬门）
- [ ] 收到 1d + 7c 双 approve 与总监「开实现」指令；记录到卡/回执。
- [ ] 确认 worktree HEAD 基于 `b09c1df1a`（或总监指定最新 master，重新 rebase/merge 后复核设计锚点）。
- [ ] 阶段 1 不触碰 `mir2-rs/` 生产代码、不碰 `sql/mir2_db.sql`、不碰主库 `mir2_db`；所有改动正式提交到 feat 分支（非仅 record ref）。
- [ ] 先取 T-* 仅当进入阶段 2–4 时执行：`python -I tools/whitelist/next_t.py --card openmir2-dbsrv-save-load-serial`；阶段 1 无 T-*。

## 1. 阶段 1 交付物（实现片）
- [ ] 新 `sql/migrations/D-20261215-playerid-position-indexes.sql`：5 条非唯一索引（`IX_characters_item_PlayerId_Position`、`IX_characters_bagitem_PlayerId_Position`、`IX_characters_storageitem_PlayerId_Position`、`IX_characters_item_attr_PlayerId_MakeIndex`、`IX_characters_magic_PlayerId`）；`CREATE INDEX IF NOT EXISTS`；头部含卡号/D-* 登记/Authorized 行/应用顺序/幂等说明；不含数据 DML、不删 D-20261117 单列。
- [ ] 新 `sql/migrations/D-20261215-playerid-position-indexes-rollback.sql`：仅 `DROP INDEX IF EXISTS` 上述 5 条；不碰 D-20261117 单列。
- [ ] 新 `docs/playerid-position-indexes-20261215.md`：三阶段 A/B 步骤、两库 preflight 预期 rc 表、授权范围（先 D-20261117 再 D-20261215，仅 mir2_test_db_r；主库另授权）、回滚逆序（新→旧）、写放大评估、后续单列清理条件、实测 EXPLAIN/耗时/最终库状态。
- [ ] 更新 `tools/db/playerid_index_preflight.py`：必需 8 条（3 单列+3 复合+attr 复合+magic 单列）；`--explain` load 接受单列或复合 `ref/range`，槽 UPDATE 必须 `key=IX_*_PlayerId_Position, type∈ref/range, rows<=1`；attr/magic 走新索引；缺一 rc2；保留 CLI/退出码；`--selftest` 增夹具（全齐通过、缺单列/复合、列序错、唯一、UPDATE 选单列、rows>1、缺 attr/magic 均 rc2）。
- [ ] 阶段 1 不改 `docs/playerid-indexes-20261117.md`、不改 D-20261117 SQL 语义；按授权在 `mir2_test_db_r` 应用既有 D-20261117（新授权范围写入 AUTHORIZATION）。
- [ ] 提交前门：`python -I -B tools/db/playerid_index_preflight.py --selftest` rc0；`git diff --check`；按项目五门（docs/SQL 类）及 docs_anchor_gate（如适用）；正式 commit 到 feat 分支，待 review。

## 2. 授权与三阶段 A/B（阶段 1 实测，DDL 前）
- [ ] 写 `E:/UserFleet/evidence-dbsrv-index-20261215/AUTHORIZATION.txt`：授权人（总监/Owner）、时间、库 `mir2_test_db_r`、D-20261117 + rollback + D-20261215 + rollback 四脚本 sha256、证据目录；无授权不执行 DDL/ANALYZE。
- [ ] 阶段 0 基线（固定时间戳）：`SHOW INDEX` 9 表 + 各表 `COUNT(*)` + 7 类 EXPLAIN 原始输出 → `before/`；`preflight --db mir2_test_db_r --explain` 预期 rc2。
- [ ] 阶段 1：按授权执行 `D-20261117-playerid-indexes.sql` → `SHOW INDEX`+EXPLAIN（load `type=ref` rows 13/46/50；槽 UPDATE `type=range` rows 13/46/50）+ 只读 SELECT 计时 → `stage1/`；preflight 预期 rc2（缺新 5，预期）。
- [ ] 阶段 2：执行 `D-20261215-playerid-position-indexes.sql`（如需且授权：5 表 `ANALYZE TABLE`）→ `SHOW INDEX`+7 类 EXPLAIN（槽 UPDATE 必须选复合 rows≤1；`rows<=1` 为统计估计，若优化器仍选单列或 rows>1：**不得静默豁免 preflight**，按 docs 处置：记录计划原始输出、在授权内评估 ANALYZE 统计/另卡评估删单列，门保持 red/停合并）→ 5 轮只读计时 → `stage2/`；`preflight --explain` rc0。
- [ ] 回滚：仅执行 D-20261215 rollback → 核旧 3 单列仍在、新 5 消失、槽 UPDATE 回单列 range rows 13/46/50、preflight rc2 → `rollback-new/`；可选执行 D-20261117 rollback → 核无二级索引/type=ALL/row counts 不变/preflight rc2 → `rollback-old/`。
- [ ] 收尾：默认回到 test_db_r 原基线（无索引）；若窗口授权要求留用，**默认回滚后窗口重应用步骤写进窗口执行单**（D-20261117→D-20261215 重跑、记 SHOW INDEX/preflight rc0），并在回执写清最终状态。`MANIFEST` 收录 AUTHORIZATION、脚本 sha、before/stage1/stage2/rollback 原始输出、最终 `SHOW INDEX`、`COUNT(*)` 前后一致；**AUTHORIZATION/A-B 证据路径与收尾基线核对写入交付回执**。

## 3. 容量目标核验（阶段 1 后 / 未来窗口）
- [ ] 报告实测 **mean** `T_load`/`T_save`（不只 p50/p95）；预算式 `λ_load·T_load + λ_save·T_save ≤1`（λ_load=6/s，λ_save=3.33/s ⇒ T_save=150ms 时 mean T_load≤83ms）；若 p50≤80/p95≤150 不保证 mean（95%×80+5%×150≈83.5），以实测 mean 复算目标。
- [ ] 主判据：纯稳态列 `db_rate_load_steady ≥6.0/s`（ramp 后至首周期触发前 ≥180s，剔除 ramp/burst）；burst 列单独披露（≥6/s 且不断流：kick=0/give_up=0/write_error=0/gap<10s/tick p99≤200ms/conn_lost=0/internal_errors=0）；全窗混合率仅附列。
- [ ] save 排空：2000 到期 save <600s（平均 3.33/s）；`save_outstanding` 峰值≤N、不跨周期累积；`ENTRY_TELEMETRY` I1–I6 全 true。
- [ ] 既有窗口收尾：restore-baseline/B013/SabukW/12 口 0；不跑 5000、不宣称 D PASS（Owner A 路线）。

## 4. 阶段 2–4（仅阶段 1 未达标时，另行设计评审+总监批准+T-*）
- [ ] 阶段 2 GameSrv 节流：入队时编码（DealCancelA `WorldServer.cs:701` 先于编码）；入队顺序=现行角色名升序；pending 入队即入 in-save 等价门（锚 `WorldServer.cs:1220/617`，`lib.rs:18993/18929-18955/26336-26355/42435-42529`）；**队列满动作（已钉死）**：先按 FIFO 直接派发队头一项（绕过节流限速但保持队列 FIFO 序）腾出位，再入队新项；记 `pacing_bypass_sends` 计数；不丢档、不重排、不阻塞世界 tick；若直接派发失败按现行 send 失败路径 WRN 且新项不丢；在 T-*/实现说明写明；内存/字节上界；默认 off；T-* 取号+whitelist+T-RESERVATIONS；红牙（队列满先出队头/保序/不丢/计数）全套。
- [ ] 阶段 3 DBSrv 优先级队列：单 SQL worker 仍串行；同 chr 任意请求局部 FIFO（含执行中 save，save→load→save/load→save，失败/解析错误释放不永久阻塞）；半包/多帧/解析失败与 oracle 一致；有界队列背压不丢；默认 off；T-*；红牙全套。
- [ ] 阶段 4 多连接：仅架构评审后；qid 全局唯一/路由/同角色 save→load ack 顺序/重连不丢不重/共享锁；默认 N=1；T-*；红牙全套。
- [ ] 不做：跨角色批处理、补 TimedService T-343、改默认 SaveHumanRcdTime/关闭存档、主库 mir2_db DDL。

## 5. 交付回执必列
- [ ] 分支/commit SHA/文件清单/正式提交证明（feat 分支非仅 record ref）；阶段 1 测试与 preflight selftest/rc 前后证据。
- [ ] 授权文件路径/内容摘要、A/B 证据目录与 MANIFEST sha、最终 test_db_r 索引状态（默认回基线）。
- [ ] 实测 mean/p50/p95 T_load/T_save 与预算式复算；窗口判据结果（阶段 1 只给索引 A/B 与只读证据，不宣称 5000/D PASS）。
- [ ] 未决/风险（复合 EXPLAIN 实跑、优化器选单列处置、bf 预期 rc2 仅记录不修）。
