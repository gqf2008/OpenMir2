-- 卡：openmir2-playerid-indexes（D-* 偏差卡，Authorized 2026-11-17）
-- 目的：给 DBSrv 取档（每次进世界 7 条查询里的 3 张表）加 PlayerId 非唯一索引，
--       把「全表扫描」降为索引查找。**不改列/表结构/数据语义**，可 DROP 回滚。
--
-- 依据（2026-11-17 实测，mir2_bf_db）：单次取档 7 条 SQL 合计 ≈ 69.6 ms，
--   其中 characters_bagitem 331,016 行 28.6 ms、characters_storageitem 359,800 行 32.2 ms、
--   characters_item 93,548 行 8.3 ms（EXPLAIN 均为 type=ALL）；其余 4 条（含主键查找）合计 < 0.7 ms。
--
-- 应用（执行前先备份三表，或至少 `SHOW INDEX FROM <table>` 记录索引现状）：
--   mysql.exe -h127.0.0.1 -uroot -p <库名> < sql/migrations/D-20261117-playerid-indexes.sql
-- 回滚：见 sql/migrations/D-20261117-playerid-indexes-rollback.sql（独立脚本，幂等）。
--
-- 幂等：三条均带 `IF NOT EXISTS`。**生产栈 MariaDB 10.11 支持 `CREATE INDEX IF NOT EXISTS`**——
--   索引已存在时该语句是 no-op，重跑不会产生 ERROR 1061（Duplicate key name）。
--   **MySQL 8 不支持该子句**；本文件的部署目标是 MariaDB（不是 MySQL），不要把前者读成后者。

CREATE INDEX IF NOT EXISTS `IX_characters_bagitem_PlayerId`     ON `characters_bagitem` (`PlayerId`);
CREATE INDEX IF NOT EXISTS `IX_characters_storageitem_PlayerId` ON `characters_storageitem` (`PlayerId`);
CREATE INDEX IF NOT EXISTS `IX_characters_item_PlayerId`        ON `characters_item` (`PlayerId`);
