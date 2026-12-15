# DBSrv 索引补全：复合 (PlayerId, Position) + item_attr + magic（2026-12-15）

- 卡：`openmir2-dbsrv-save-load-serial`（design R2 @9e11e338，1d `bebcd21e` + 7c `a59dbf0d` 双审通过；Owner A 路线：本机 5000 暂不验收/不重跑，本卡为后备容量/性能卡）。**2026-12-15 20:44–20:46 已按授权记录 `E:/OPC/docs/db-ab-auth-20261215.md`（sha `b526094692763dc5fdb502d7b223d9f4a09831ca4f34cdb1ea43c0500b064e35`）在 `mir2_test_db_r` 执行三阶段 A/B 并回滚回 0 基线；原始证据 `E:/UserFleet/evidence-dbsrv-ab-20261215/`（`AUTHORIZATION.txt`/`MANIFEST.sha256`）。**
- D-* 登记：**D-20261215-playerid-position-indexes**（载体=`sql/migrations/D-20261215-playerid-position-indexes.sql` 文件头 Authorized 行 + `sql/migrations/D-20261215-playerid-position-indexes-rollback.sql` + 本文档 + card/issue；按 D-20261117 先例，不改结果/协议/错误语义，**不加 `whitelist.md` 行**；若 A/B/测试发现任何行为差异，立即停合并并按仓库流程立 whitelist D-* 行）。
- 迁移文件：
  - 正向：`sql/migrations/D-20261215-playerid-position-indexes.sql`（MariaDB 10.11，5 条非唯一索引，`CREATE INDEX IF NOT EXISTS`）
    - `IX_characters_item_PlayerId_Position (PlayerId, Position)`
    - `IX_characters_bagitem_PlayerId_Position (PlayerId, Position)`
    - `IX_characters_storageitem_PlayerId_Position (PlayerId, Position)`
    - `IX_characters_item_attr_PlayerId_MakeIndex (PlayerId, MakeIndex)`
    - `IX_characters_magic_PlayerId (PlayerId)`
  - 回滚：`sql/migrations/D-20261215-playerid-position-indexes-rollback.sql`（仅删上述 5 条；不碰 D-20261117 单列）
- 相关既有迁移：`sql/migrations/D-20261117-playerid-indexes.sql`（3 条单列 `IX_characters_{item,bagitem,storageitem}_PlayerId`；原授权仅 `mir2_bf_db`，见 `docs/playerid-indexes-20261117.md`，本文档不改其历史授权）。

## 为什么需要复合索引（实测基线）

- 当前 `mir2_test_db_r` 无任何二级索引（2026-12-15 只读 SHOW INDEX）：load 三表 `type=ALL` rows 95076/336658/365848；槽 UPDATE `WHERE PlayerId=? AND Position=?` 为 `type=index key=PRIMARY` rows=95076。
- `mir2_bf_db` 已有 D-20261117 三单列（只读参照）：load `type=ref` rows 13/46/50；但槽 UPDATE 仍 `type=range key=IX_characters_*_PlayerId rows=13/46/50 Using where`——单列只解决全表扫描，槽更新仍扫该玩家全部槽。
- 复合 `(PlayerId, Position)` 左前缀覆盖 load，槽 UPDATE 用两列命中位置行（当前 7340 玩家数据中 `(PlayerId, Position)` 重复组=0，预期 rows≈1；**统计估计，不是唯一约束**）；不升级 UNIQUE（oracle 允许重复 Position 行）。
- `characters_item_attr`（当前 0 行）覆盖 load `PlayerId=? AND MakeIndex IN (?)` 与 save clear/update `WHERE PlayerId=... AND MakeIndex=...`；`characters_magic`（当前 8 行）覆盖 load SELECT 与 save DELETE `WHERE PlayerId=?`。
- 已有 PK 足够：`characters(Id)`、`characters_ablity(PlayerId)`、`characters_status(PlayerId)`、`characters_bonusability(PLAYERID)`，不动。
- 写放大评估：最终 3 单列 + 3 复合共存；周期 `save_item_table` UPDATE 只改 `MakeIndex/StdIndex/Dura/DuraMax`（Position 赋同槽值不变），两索引键列（PlayerId/Position）不变，不重写二级项；额外写放大主要在 INSERT/DELETE（建角/删角），每行约 8B 单列 + 12B 复合 + PK 指针（当前 80 万槽≈16MB 量级）。本卡不删单列；后续若在复合稳定后清理单列，另立迁移+授权并同步 preflight（不在本卡）。

## 部署顺序、授权范围与三阶段 A/B（本轮离线交付未执行 DDL）

**执行状态**：实现片离线交付时未执行 DDL；随后按总监授权记录 `E:/OPC/docs/db-ab-auth-20261215.md`（sha `b5260946…`）执行 A/B（仅 `mir2_test_db_r`，顺序 0→1→2→可选 ANALYZE→rollback→回 0 基线），**已执行完毕并最终回到 0 基线**；证据见 `E:/UserFleet/evidence-dbsrv-ab-20261215/`。主库 `mir2_db` 始终不在授权内；`mir2_bf_db` 本卡不改。

**授权前置（本次已满足）**：执行任何 DDL/`ANALYZE TABLE` 前须有授权记录与 `AUTHORIZATION.txt`；本次授权记录=`E:/OPC/docs/db-ab-auth-20261215.md`（sha `b5260946…`，授权人 opc-b9/2026-12-15 20:44:03 +0800，仅 `mir2_test_db_r`，钉住脚本 sha：D-20261117 `f3cd87f7…`、D-20261215 `17630be8…`、rollback `ee72cde4…`），执行时落 `E:/UserFleet/evidence-dbsrv-ab-20261215/AUTHORIZATION.txt`。`ANALYZE TABLE` 仅更新优化器统计、不改业务数据，须在授权中列明（本次未执行，阶段 2 无 ANALYZE 已满足 preflight rc0）。

**三阶段（`mir2_test_db_r` 原地；之前需先将业务停栈/确认无写入；`before/ stage1/ stage2/ rollback/` 存原始输出）**：

| 阶段 | 动作 | 期望索引 | 期望 EXPLAIN | preflight `--explain` |
|---|---|---|---|---|
| 0 基线 | 固定时间戳 `SHOW INDEX` 9 表 + `COUNT(*)` + 7 类 EXPLAIN 存 `before/` | 5 目标表仅 PRIMARY，无二级索引 | load 三表 `type=ALL`；槽 UPDATE `type=index key=PRIMARY rows=95076` | rc2（预期失败，门工作） |
| 1 单列 | 授权后按顺序执行 `D-20261117-playerid-indexes.sql` | 3 单列在位 | load 三表 `type=ref key=IX_characters_*_PlayerId rows≈13/46/50`；槽 UPDATE 仍 `type=range` 单列 `rows≈13/46/50` | rc2（缺新 5，预期） |
| 2 复合 | 再执行 `D-20261215-playerid-position-indexes.sql`；（如需且授权）`ANALYZE TABLE characters_item, characters_bagitem, characters_storageitem, characters_item_attr, characters_magic` | 3 单列+5 新=8 | load `type=ref/range key∈{单列,复合}`；槽清空/更新 `key=IX_*_PlayerId_Position rows<=1`；attr/magic 走各自新索引 | **rc0** |
| 回滚新迁移 | 仅执行 `D-20261215-playerid-position-indexes-rollback.sql` | 回到阶段 1：3 单列仍在，新 5 消失 | 槽 UPDATE 回单列 `range rows≈13/46/50` | rc2（预期） |
| 回滚旧迁移（可选） | 执行 `D-20261117-playerid-indexes-rollback.sql` | 回到阶段 0：无二级索引 | 回 `type=ALL`；`COUNT(*)` 与 before 一致 | rc2（预期） |

- **最终状态**：默认 A/B 结束后回滚 D-20261215（保持 `mir2_test_db_r` 原基线=无索引）；若后续窗口授权要求留用，须在窗口执行单写明「默认回滚后窗口重应用步骤」（按顺序重跑 D-20261117→D-20261215 并在窗口回执记 `SHOW INDEX`/preflight rc0），并写入回执最终库状态。
- **两库 preflight 预期**：`mir2_test_db_r` 阶段 0/1/回滚后 rc2，阶段 2 rc0；`mir2_bf_db` 当前仅 3 单列 ⇒ rc2（**预期部署缺口**，本卡不改 bf；若未来在 bf 应用 D-20261215 才 rc0）；`mir2_db` 不运行/另行授权。门禁只要求**目标窗口库** rc0。
- **EXPLAIN 验证要点**：`--explain` 已扩为 8 条索引必需 + 槽清空/更新必须实际选复合且 `rows<=1`。`rows` 是优化器统计估计：若优化器仍选单列或 `rows>1`，**不得静默豁免 preflight**；按 design R2 处置：记录计划原始输出，在授权范围内评估 `ANALYZE TABLE` 统计，必要时另卡评估删除单列/扩展索引，门保持红并停合并。
- **只读计时/证据**：阶段 0/1/2 各做 5 轮只读 `SELECT` 计时（不写业务数据）；原始输出（`SHOW INDEX`、`EXPLAIN`、`timing`、preflight 输出）带固定时间戳入 `MANIFEST`；`COUNT(*)` 前后一致证明只 DDL 无 DML。
- **离线自测**：`python -I -B tools/db/playerid_index_preflight.py --selftest`（无 DB 需）；红线夹具覆盖缺单列/缺复合/列序错/唯一/槽 UPDATE 仍选单列/rows>1/attr/magic 缺或计划错等。

## 本次 A/B 实测结果（2026-12-15 20:44–20:46 +0800；仅 mir2_test_db_r；无 DML）

- 授权/证据：授权记录 `b5260946…`；`AUTHORIZATION.txt`；原始输出在 `E:/UserFleet/evidence-dbsrv-ab-20261215/` 的 `before/stage1/stage2/rollback/final/`（SHOW INDEX、13 条 EXPLAIN、`SHOW CREATE TABLE` 5 表、9 表 COUNT、5 轮只读计时、preflight json/rc、应用/回滚 rc）；MANIFEST 见证据目录。
- **阶段 0 基线**：5 目标表仅 PRIMARY；load 三表 `type=ALL` rows 95076/336658/365848；槽 UPDATE `type=index key=PRIMARY rows=95076`；preflight `--explain` rc2（预期）。5 轮只读 load 9 条 SELECT 序列 `SHOW PROFILES` 总 mean **75.808ms**（rounds 113.168/76.553/62.864/63.317/63.136ms）。
- **阶段 1（D-20261117，rc0）**：3 单列在位；load 三表 `type=ref key=IX_*_PlayerId rows 13/46/50`；槽清空/更新均 `type=range key=IX_*_PlayerId rows 13/46/50`（单列仍未缩到位置行）；preflight rc2（缺新 5，预期）；只读 load 序列 mean **1.488ms**（item/bag/storage 0.173/0.193/0.184ms）。
- **阶段 2（D-20261215，rc0；未 ANALYZE）**：8 条索引齐；load 三表 `type=ref key=IX_*_PlayerId rows 13/46/50`（优化器用较窄单列）；槽清空/更新 **`type=range key=IX_*_PlayerId_Position key_len=12 rows=1`**（item/bag/storage 均 rows=1）；`characters_item_attr` select/update **`type=range key=IX_characters_item_attr_PlayerId_MakeIndex key_len=16 rows=1`**；`characters_magic` select `type=ref key=IX_characters_magic_PlayerId rows=3`、delete `type=range same key rows=3`；**preflight `--explain` rc0（21 checks 全 PASS）**；只读 load 序列 mean **1.360ms**（item/bag/storage 0.164/0.183/0.170ms）。
  - **P2-1 小表优化器实际选择**：`characters_item_attr` 0 行仍选 attr 复合索引（`range rows=1`）、`characters_magic` 8 行选 magic 索引（select ref rows=3 / delete range rows=3），**未出现 ALL/假红**；无需 ANALYZE。后续若极小表统计漂移选 ALL 且 8 索引齐，按设计记录真实计划并评估 ANALYZE/FORCE INDEX 证明，不得静默豁免。
- **回滚 D-20261215（rc0）**：回到阶段 1：3 旧单列仍在（`SHOW INDEX` 证实）、新 5 消失；槽 UPDATE 回单列 `range rows 13/46/50`；preflight rc2（预期）；只读 load 序列 mean 1.342ms。
- **回滚 D-20261117（rc0）→ final 0 基线**：无任何二级索引；5 表 `SHOW CREATE TABLE` 与 before 逐字相同、9 表 COUNT 与 before 相同（只 DDL 无 DML）；load 回 `type=ALL`/槽 PRIMARY；preflight rc2（预期）；只读 load 序列 mean 64.015ms。
- **计时范围与限制（如实）**：上列 `mean T_load` 为只读 load 9 条 SELECT 序列的 `SHOW PROFILES` 5 轮均值（不含网络/pool/协议，且 DB 数据为当前测试库）。授权禁止 DML，**未实测 mean T_save**（save 含 UPDATE/DELETE 事务）；仅可报 save compare SELECT 子集（item+bag+storage）mean 由 74.836ms→0.550ms→0.517ms（阶段 0/1/2，非 T_save）。预算式 `λ_load·T_load+λ_save·T_save≤1` 的 T_save 需后续授权 bench/窗口代入，本节不冒充实测或预算闭合。
- **SQL 头 Authorized 措辞（P2-2）**：迁移脚本头 `Authorized: 仅 mir2_test_db_r（测试库）；执行 DDL 前必须先在 AUTHORIZATION.txt 记录…` 为授权范围/前置声明；实际授权记录为本节 `db-ab-auth-20261215.md` + 证据目录 `AUTHORIZATION.txt`（脚本 sha 保持 `17630be8…`/`ee72cde4…` 未改）。

## 回滚说明

1. 逆序回滚：`D-20261215-playerid-position-indexes-rollback.sql` →（可选）`D-20261117-playerid-indexes-rollback.sql`。
2. 仅删索引不改数据；回滚后核对 `SHOW INDEX`、`EXPLAIN`、行数不变；默认回阶段 0。
3. 若在阶段 2 已验证并希望留用，回执需列明最终库状态与授权依据；窗口执行单含再次应用步骤（见上）。
