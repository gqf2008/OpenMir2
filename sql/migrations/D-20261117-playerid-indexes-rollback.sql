-- 回滚：卡 openmir2-playerid-indexes / sql/migrations/D-20261117-playerid-indexes.sql
-- 目的：删除三条 PlayerId 非唯一索引，恢复加索引前的执行计划（EXPLAIN `type=ALL`）。
--
-- 幂等：生产栈 MariaDB 10.11 支持 `DROP INDEX IF EXISTS`——索引不存在时是 no-op，
--   重跑不会产生 ERROR 1091（Can't DROP ...; check that column/key exists）。
--   MySQL 8 不支持该子句；本文件的部署目标是 MariaDB。
-- 应用：mysql.exe -h127.0.0.1 -uroot -p <库名> < sql/migrations/D-20261117-playerid-indexes-rollback.sql
-- 验收：回滚后三表 `EXPLAIN SELECT * FROM <table> WHERE PlayerId=...` 应回到 `type=ALL`。

DROP INDEX IF EXISTS `IX_characters_bagitem_PlayerId`     ON `characters_bagitem`;
DROP INDEX IF EXISTS `IX_characters_storageitem_PlayerId` ON `characters_storageitem`;
DROP INDEX IF EXISTS `IX_characters_item_PlayerId`        ON `characters_item`;
