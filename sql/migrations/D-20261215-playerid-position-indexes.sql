-- ============================================================================
-- 卡：openmir2-dbsrv-save-load-serial（P1；design R2 @9e11e338）
-- D-* 登记：D-20261215-playerid-position-indexes（迁移文件头 + rollback + docs/card；
--           索引不改查询结果/协议/错误语义，按 D-20261117 先例不写 whitelist 行为偏差行）
-- 目的：DB-srv 取档/存档关键查询补索引（见 design R2 §3）：
--   1) characters_item / characters_bagitem / characters_storageitem 复合 (PlayerId, Position)：
--      load `SELECT * FROM <t> WHERE PlayerId=?` 走左前缀；槽清空/更新
--      `WHERE PlayerId=? AND Position=? [AND MakeIndex=? AND StdIndex=?]` 精确命中位置行。
--      （D-20261117 单列只能把全表扫变 ref；槽 UPDATE 实测仍 range rows=13/46/50，故需复合。）
--   2) characters_item_attr (PlayerId, MakeIndex)：load `PlayerId=? AND MakeIndex IN (?)` 与
--      save clear/update `PlayerId=? AND MakeIndex=?`。
--   3) characters_magic (PlayerId)：load SELECT 与 save DELETE WHERE PlayerId=?。
-- 不改列/表/数据/事务/协议；非唯一索引（oracle schema 允许重复 Position 行，不升级 UNIQUE）。
--
-- 部署顺序（新车环境 / mir2_test_db_r）：
--   1) sql/migrations/D-20261117-playerid-indexes.sql（既有 3 条单列；本次新增授权应用于 mir2_test_db_r）
--   2) 本文件（新增 5 条；与既有单列共存，不删除单列）
-- 回滚（逆序）：先本文件 rollback（删 5 条新索引，保留 D-20261117 单列），
--               可选再 D-20261117 rollback（删单列，回无索引基线）。
--
-- Authorized: 仅 mir2_test_db_r（测试库）；执行 DDL 前必须先在
--   E:/UserFleet/evidence-dbsrv-index-20261215/AUTHORIZATION.txt 写入授权人（总监/Owner）、时间、
--   库名、本脚本 + rollback 与 D-20261117 两脚本 sha256、证据目录（design R2 §5 授权前置）。
--   实现片离线交付未执行任何 DDL；主库 mir2_db 不在授权范围，任何 DDL 须另行授权。
-- 应用（授权记录后）：
--   mysql.exe -h127.0.0.1 -uroot -p mir2_test_db_r < sql/migrations/D-20261215-playerid-position-indexes.sql
-- 回滚：
--   mysql.exe -h127.0.0.1 -uroot -p mir2_test_db_r < sql/migrations/D-20261215-playerid-position-indexes-rollback.sql
-- 幂等：MariaDB 10.11 支持 CREATE INDEX IF NOT EXISTS（重复执行 no-op）；不用于 MySQL 8。
-- ============================================================================

CREATE INDEX IF NOT EXISTS `IX_characters_item_PlayerId_Position`
    ON `characters_item` (`PlayerId`, `Position`);

CREATE INDEX IF NOT EXISTS `IX_characters_bagitem_PlayerId_Position`
    ON `characters_bagitem` (`PlayerId`, `Position`);

CREATE INDEX IF NOT EXISTS `IX_characters_storageitem_PlayerId_Position`
    ON `characters_storageitem` (`PlayerId`, `Position`);

CREATE INDEX IF NOT EXISTS `IX_characters_item_attr_PlayerId_MakeIndex`
    ON `characters_item_attr` (`PlayerId`, `MakeIndex`);

CREATE INDEX IF NOT EXISTS `IX_characters_magic_PlayerId`
    ON `characters_magic` (`PlayerId`);
