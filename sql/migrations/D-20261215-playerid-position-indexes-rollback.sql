-- 回滚：卡 openmir2-dbsrv-save-load-serial / sql/migrations/D-20261215-playerid-position-indexes.sql
-- D-* 登记：D-20261215-playerid-position-indexes
-- 目的：仅删除 D-20261215 新增的 5 条索引，回到 D-20261117 单列在位的阶段 1 状态；
--       **不碰**既有 D-20261117 单列 `IX_characters_{item,bagitem,storageitem}_PlayerId`
--       （若需回无索引阶段 0，再单独执行 D-20261117-playerid-indexes-rollback.sql）。
--
-- Authorized: 仅 mir2_test_db_r（测试库）；执行前须有 AUTHORIZATION.txt 授权记录（同正向迁移）。
--   实现片离线交付未执行任何 DDL；主库 mir2_db 不在授权范围。
-- 应用（授权记录后）：
--   mysql.exe -h127.0.0.1 -uroot -p mir2_test_db_r < sql/migrations/D-20261215-playerid-position-indexes-rollback.sql
-- 幂等：MariaDB 10.11 支持 DROP INDEX IF EXISTS（不存在时 no-op）；不用于 MySQL 8。
-- ============================================================================

DROP INDEX IF EXISTS `IX_characters_magic_PlayerId` ON `characters_magic`;

DROP INDEX IF EXISTS `IX_characters_item_attr_PlayerId_MakeIndex` ON `characters_item_attr`;

DROP INDEX IF EXISTS `IX_characters_storageitem_PlayerId_Position` ON `characters_storageitem`;

DROP INDEX IF EXISTS `IX_characters_bagitem_PlayerId_Position` ON `characters_bagitem`;

DROP INDEX IF EXISTS `IX_characters_item_PlayerId_Position` ON `characters_item`;
