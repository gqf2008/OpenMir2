//! `mir2_db` 的角色存储（对应 C# `Storeages/DBSvr.Storage.MySQL` 的
//! `PlayRecordStorage` + `PlayDataStorage` 中 5100 面用到的部分）。
//!
//! 两张表、两套编号，**不可混用**（现网实测：`characters_indexes.Id=6229` 对应的
//! `characters.Id=6226`）：
//! - `characters_indexes`（C# `PlayRecordStorage`）：账号 → 角色名/索引，表里还带
//!   `SelectID`（"最近选择"标记）与 `IsDeleted`（0 正常 / 1 删除 / 2 创建异常）；
//! - `characters`（C# `PlayDataStorage`）：角色存档本体；查询角色列表时只读
//!   `ChrName/Job/Hair/Sex/Level`，选角时还要 `MapName`。
//!
//! **启动时一次性载入内存索引**（名字 → Id、账号 → 角色列表），此后查询只走内存 —— 这是
//! C# 的既有行为：SQL 直开的新号/新角色要**重启 DBSrv** 才可见（同 `AccountStore` 的口径）。
//!
//! 名字一律只存**解码后的 String**（`ChrName` 是 utf8 列，oracle 绑的也是 string：
//! `PlayDataStorage.Add.cs:107`、PlayRecordStorage.cs:267/287）。内存键用
//! [`gbk::fold_text`](crate::gbk::fold_text)（String + D-2/B-103 折叠）；**不再**用
//! `CONVERT(… USING gbk)` 让 MySQL 生成 GBK 键（审计 v2 E-7：MySQL `gbk` 是第三张映射表，
//! 与 .NET cp936 不等价）。
//!
//! 线上字节只在出口生成：`EDCode.EncodeString` 等调用点用 [`crate::gbk::encode`]
//!（本地 `.NET cp936` 逐字节编码，不查库；DB 停机时 1100 取档帧的名字字节也不变）。
//!
//! 一处授权偏离（登记 `tests/parity/whitelist.md` A-10）：C# 连不上 MySQL / 表缺列时
//! **只打日志、带空索引继续跑**（之后所有角色操作都失败）；本实现按 M1 验收④
//! **返回错误、启动失败**。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use sqlx::mysql::MySqlConnection;
use sqlx::pool::PoolConnection;

use anyhow::{bail, Context, Result};
use sqlx::mysql::{MySqlConnectOptions, MySqlPool, MySqlPoolOptions, MySqlRow};
use sqlx::{Column, ConnectOptions, MySql, Row, Transaction};
use tokio::sync::{Mutex, RwLock};

use crate::gbk::{fold_key, fold_text};
use mir2_storage::LegacyDsn;

/// 角色索引条目（C# `PlayQuick`）。
#[derive(Debug, Clone)]
pub struct Quick {
    /// `characters_indexes.Id`。
    pub index: i64,
    /// 角色名（`characters_indexes.ChrName` 解码后的 String；线上字节在出口用
    /// [`crate::gbk::encode`] 生成）。
    pub name_text: String,
}

// 注：C# `PlayQuick.SelectID` 在 DBSrv 里**只写不读**（`LoadQuickList` 恒写 0，
// `AddRecord` 写 `Header.SelectID`，而 `FindByAccount`/`ChrCountOfAccount` 只用 `Index`/`ChrName`），
// 故 Rust 镜像不保留该字段（保留即为死字段）。

/// `characters_indexes` 一行（C# `PlayerRecordData`）。
#[derive(Debug, Clone)]
pub struct IndexRow {
    /// `characters_indexes.Id`。
    pub id: i64,
    /// `Account` 文本。
    pub account_text: String,
    /// `ChrName`（utf8 列，绑定/比较都用解码后的 String）。
    pub name_text: String,
    /// `SelectID`（C# 侧 `(byte)dr.GetInt32(...)` 截断到 8 位）。
    pub selected: u8,
    /// `IsDeleted != 0`。
    pub deleted: bool,
}

/// 选角列表里一个角色要用的字段（C# `QueryChr`）。
#[derive(Debug, Clone)]
pub struct QryChar {
    /// `Job`。
    pub job: u8,
    /// `Hair`。
    pub hair: u8,
    /// `Sex`。
    pub sex: u8,
    /// `Level`（C# `dr.GetUInt16("Level")`，列是 int，按 16 位取）。
    pub level: u16,
}

/// 三份内存索引的**联合体**：只由 [`Db::idx`] 保护。
///
/// 不变量：一次「建角/建索引」对 `quick`/`index_ids`/`by_account`（或
/// `name_quick`/`name_text`/`char_ids`）的更新在**同一个 `write()` 临界区**内完成，
/// 因此读者不可能看到「账号表里有、名字表里没有」的半套索引（无撕裂）。
#[derive(Default)]
pub(crate) struct Indexes {
    /// `characters_indexes`：名字（[`fold_text`] 折叠）→ Id，只含未删除行。
    quick: HashMap<String, i64>,
    /// `characters_indexes`：账号（折叠）→ 角色列表（按读库顺序）。
    by_account: HashMap<Vec<u8>, Vec<Quick>>,
    /// `characters_indexes`：未删除行的 Id 集合（C# `_indexQuickList`，`Update` 的存在性守卫）。
    index_ids: HashSet<i64>,
    /// `characters_indexes`：已删除的 Id（C# `_deletedList`，仅记录，建角不复用）。
    deleted_ids: Vec<i64>,
    /// `characters`：角色 Id 集合（C# `_IndexQuickIdMap`，键值同为 Id）。
    pub(crate) char_ids: HashSet<i64>,
    /// `characters`：名字（[`fold_text`] 折叠）→ `characters.Id`。
    ///
    /// 5100 面从线上 GBK 字节解码成 String 后查这里；6000 `DataService` 收的本来就是
    /// MemoryPack 字符串（C# `PlayDataStorage._NameQuickMap` 是 `StringComparer.OrdinalIgnoreCase`
    /// 的字符串键）。两张表共用同一折叠口径。
    pub(crate) name_quick: HashMap<String, i64>,
    /// `characters`：名字（[`fold_text`] 折叠）→ `characters.Id`（6000 `_NameQuickMap` 的镜像）。
    ///
    /// 与 `name_quick` 同键同值；保留两处是为了不动 6000 面既有的 `play_data_index_text` 入口。
    pub(crate) name_text: HashMap<String, i64>,
}

/// 角色存储（两张表共用一个池 + 三份内存索引）。
///
/// **方案 A（`design-dbsrv-connection-20261021.md` §4）**：不再有 `Arc<Mutex<Db>>` 外层全局锁。
/// `Db` 自身是 `Send + Sync`，由 `Arc<Db>` 跨连接共享：
/// - `pool` 由 sqlx 线程安全复用，一次慢存档只占它自己借出的那条连接；
/// - `idx` 只保护内存索引，**临界区内不 await SQL**（拿快照/改完即 drop）；
/// - `create_gates` 只按**名字**串行化「检查 → INSERT → 内存索引更新」的建角路径，
///   防同名并发建两行；不同名字走不同分片（撞片才串行，残余差异见 whitelist T-120）。
pub struct Db {
    /// 连接池（`playdata` 模块的 6000 面直接复用）。
    pub(crate) pool: MySqlPool,
    /// 内存索引（读多写少；写只发生在建角/建索引/软删）。
    pub(crate) idx: RwLock<Indexes>,
    /// 建角闸门（按名字分片）：5100 `CM_NEWCHR` 与 6000 自动建档可能并发，二者对同名
    /// 角色必须只有一个赢家。oracle 没有应用层全局锁（5100 单消息线程只串行 5100 面，
    /// 6000/5700 跨连接并发），因此闸门只按名字互斥。`characters`/`characters_indexes`
    /// **没有** `UNIQUE(ChrName)` 兜底（`sql/mir2_db.sql`），同名保护完全依赖本闸门。
    /// 残余差异（不同名哈希到同一分片时仍会串行）登记见 whitelist T-120。
    pub(crate) create_gates: Box<[Mutex<()>]>,
    /// **选角往返收敛（card/selectchr-roundtrip）**：真实 SQL 往返计数（内存索引不计）。
    /// 只作诊断/牙的读数，不参与任何行为分支。
    round_trips: AtomicU64,
    /// **整条复用一条连接**：取连接次数（旧实现=每条 SQL 一次；复用后=每条请求一次）。
    acquires: AtomicU64,
}

/// 建角闸门分片数（见 [`Db::create_gate`] 与 `tests/parity/whitelist.md` T-120）。
pub(crate) const CREATE_GATE_SHARDS: usize = 64;

/// 名字 → 建角闸门分片：折叠后的 **String 字节**做 FNV-1a（32 位）。
///
/// 5100 面先把线上 GBK 字节解码成 String、6000 面本来就有 String ⇒ 同名跨面必然落到同一分片。
pub(crate) fn create_gate_shard(name_text: &str) -> usize {
    let mut hash: u32 = 0x811c_9dc5;
    for b in fold_text(name_text).bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    // u32 → usize 在支持的目标上无损（32/64 位）；取模保证落在分片内。
    (hash as usize) % CREATE_GATE_SHARDS
}

/// 列名**大小写不敏感**地解析（C# MySqlConnector 的 `dr.GetXxx("HP")` 对 `Hp` 列也能取到）。
/// sqlx 按名字取列是大小写敏感的，这里统一先解析真实列名。
pub(crate) fn resolve_col<'a>(row: &'a MySqlRow, name: &str) -> Result<&'a str> {
    row.columns()
        .iter()
        .find(|c| c.name().eq_ignore_ascii_case(name))
        .map(Column::name)
        .ok_or_else(|| anyhow::anyhow!("列 {name} 不存在（表结构与 C# 预期不符）"))
}

/// 整数列取值：**按 sqlx 的类型阶梯逐个尝试**（`tinyint→i8`、`smallint→i16`、
/// `int→i32`、`bigint→i64` 各自映射不同 Rust 类型），全失败即报错 —— 不静默取默认值。
pub(crate) fn int_col(row: &MySqlRow, name: &str) -> Result<i64> {
    let name = resolve_col(row, name)?;
    macro_rules! try_ty {
        ($($t:ty),*) => {$(
            if let Ok(v) = row.try_get::<$t, _>(name) {
                return Ok(i64::from(v));
            }
        )*};
    }
    try_ty!(i8, u8, i16, u16, i32, u32, i64);
    bail!("列 {name} 不是可识别的整数类型（表结构与 C# 预期不符）")
}

pub(crate) fn text_col(row: &MySqlRow, name: &str) -> Result<String> {
    let name = resolve_col(row, name)?;
    row.try_get::<String, _>(name)
        .with_context(|| format!("列 {name} 不是文本类型（表结构与 C# 预期不符）"))
}

/// `characters_indexes` 查询列：`ChrName` 是 utf8 列，直接取文本。
const INDEX_COLS: &str = "Id, Account, ChrName, SelectID, IsDeleted";

impl Db {
    /// 取名字对应的建角闸门（同名同片；分片规则见 [`create_gate_shard`]）。
    pub(crate) fn create_gate(&self, name_text: &str) -> &Mutex<()> {
        &self.create_gates[create_gate_shard(name_text)]
    }

    /// sqlx 连接选项：**会话时区必须是 `SYSTEM`**（卡 `openmir2-dbsrv-session-timezone`）。
    ///
    /// C#（MySqlConnector）不改会话时区 ⇒ `SYSTEM`（部署本机 +08:00），SQL `now()` 落库的是
    /// **本地墙钟文本**；而 sqlx 的 `MySqlConnectOptions::timezone` **默认 `+00:00`**
    /// （`sqlx-mysql`：`Defaults to Some("+00:00") to ensure all timestamps are in UTC`）⇒ 同一时刻
    /// 两侧会落成差 8 小时的文本（真机实测 TZ-1：`characters.LASTUPDATE` 10:09:21 vs 02:10:25，
    /// `characters_ablity.ModifyTime` 同形）。这里显式贴 oracle。
    ///
    /// 关于 sqlx 的「改 `timezone` 会让 `DateTime<Utc>` 偏移」警告：本进程**不把任何 DATETIME
    /// 列解码成 Rust 时间类型**（生产路径只写 `now()`；`SELECT *` 仅出现在测试且只取整数列），
    /// 所以本设置只改变服务端 SQL `now()` 的语义，不影响任何参数/返回值解码。
    /// 时间列测试（`session_time_zone_*` / `stored_lastupdate_*`）锁住这一点。
    pub(crate) fn connect_options(dsn: &LegacyDsn) -> Result<MySqlConnectOptions> {
        // 仍走 `to_sqlx_url` 的 URL 解析（空口令/转义/端口缺省都与既有行为逐字一致），
        // 只在其后挂上 `timezone`。
        //
        // Errors: DSN 拼成的 URL 非法时返回错误（理论上不可能：`LegacyDsn` 已做过校验）。
        let url = url::Url::parse(&dsn.to_sqlx_url())
            .with_context(|| format!("测试/生产 DSN URL 非法：{}", dsn.to_sqlx_url()))?;
        Ok(MySqlConnectOptions::from_url(&url)?.timezone(String::from("SYSTEM")))
    }

    /// 连接 `mir2_db` 并建立连接池（连不上即报错，M1 验收④）。
    ///
    /// 池参数对齐 oracle 的 MySqlConnector 缺省（`design-dbsrv-connection-20261021.md` §4.2）：
    /// `Maximum Pool Size=100`、`Connection Timeout=15s`、`Connection Idle Timeout=180s`、
    /// 无连接寿命上限。旧实现的 `max_connections(8)` 会让 >8 并发取档在池上排队，
    /// 与 oracle 的连接模型不一致（LB-08 的第二个阻塞源）。
    ///
    /// Errors: 连接串非法、服务不可达、认证失败时返回错误。
    pub async fn connect(dsn: &LegacyDsn) -> Result<Self> {
        // **card/pool-headroom（2026-11-26，opc-27 批）**：峰值登录期 100 个池槽不够——
        // A/B 里 B 臂慢条的 `acq_ms` mean 96 ms、独立 `pool_ms` 25→47 ms。这里只把上限
        // 从 100 调到 200（`min_connections` 仍 0，连接超时仍 15 s）。这是**与 oracle
        // `Maximum Pool Size=100` 缺省的有意偏离**（本机/本部署的登录潮实测需要），
        // 可逆：改回 100 即恢复 oracle 口径。
        Self::connect_with(dsn, 200, Duration::from_secs(15)).await
    }

    /// **诊断用**：独立取一次连接并立刻归还，返回等待毫秒（`[DBSEL]` 的 `pool_ms`）。
    ///
    /// 只作**池压力读数**：它不改任何查询路径，也不代表查询内部各自取连接的耗时；
    /// 取连接失败时返回 `0`（不把诊断失败变成业务失败）。
    pub async fn probe_pool_ms(&self) -> u64 {
        let t = std::time::Instant::now();
        match self.pool.acquire().await {
            Ok(conn) => {
                drop(conn);
                #[allow(clippy::cast_possible_truncation)]
                let ms = t.elapsed().as_millis() as u64;
                ms
            }
            Err(_) => 0,
        }
    }

    /// 显式池参数版本（生产 [`Db::connect`] 用 oracle 缺省；测试用小池/短超时复现
    /// 「DB 不可达」并验证各连接独立失败）。
    ///
    /// Errors: 同 [`Db::connect`]。
    pub async fn connect_with(
        dsn: &LegacyDsn,
        max_connections: u32,
        acquire_timeout: Duration,
    ) -> Result<Self> {
        let pool = MySqlPoolOptions::new()
            .max_connections(max_connections)
            .min_connections(0)
            .acquire_timeout(acquire_timeout)
            .idle_timeout(Some(Duration::from_secs(180)))
            .max_lifetime(None)
            .test_before_acquire(true)
            .connect_with(Self::connect_options(dsn)?)
            .await
            .with_context(|| {
                format!(
                    "连接 MySQL 失败：{}:{}/{}（M1④：连不上库必须明确报错退出）",
                    dsn.host, dsn.port, dsn.database
                )
            })?;
        Ok(Self {
            pool,
            idx: RwLock::new(Indexes::default()),
            create_gates: (0..CREATE_GATE_SHARDS)
                .map(|_| Mutex::new(()))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            round_trips: AtomicU64::new(0),
            acquires: AtomicU64::new(0),
        })
    }

    /// 测试专用：惰性 MySQL 池（不建连接、不发网络请求），供仅走信封/无 DB 路径的
    /// 端到端测试构造 `Db`；生产构造仍只走 [`Db::connect`]/[`Db::connect_with`]。
    #[cfg(test)]
    #[must_use]
    pub(crate) fn lazy_for_tests() -> Self {
        let pool = MySqlPoolOptions::new()
            .connect_lazy("mysql://root@127.0.0.1:1/mir2_test_lazy")
            .expect("lazy MySQL pool");
        Self {
            pool,
            idx: RwLock::new(Indexes::default()),
            create_gates: (0..CREATE_GATE_SHARDS)
                .map(|_| Mutex::new(()))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            round_trips: AtomicU64::new(0),
            acquires: AtomicU64::new(0),
        }
    }

    /// 载入两张表的快速索引（C# 两个 `LoadQuickList`）。
    ///
    /// 在本地 `Indexes` 上建好再一次替换，避免启动期持写锁跨多条 SQL。
    ///
    /// Errors: 表/列缺失（`SELECT` 报错）、两张表里有重名列（C# `Dictionary.Add` 会抛）。
    pub async fn load_quick_lists(&mut self) -> Result<()> {
        let mut idx = self.load_indexes().await?;
        self.load_chars(&mut idx).await?;
        *self.idx.get_mut() = idx;
        Ok(())
    }

    /// `characters_indexes`（`IsDeleted < 2`，与 C# 的 SQL 一字不差）。
    ///
    /// 重名判定按折叠键（等价 C# `StringComparer.OrdinalIgnoreCase`）：C# 的
    /// `_quickList.Add` / `_indexQuickList.Add` 都是 `Dictionary.Add`，重名/重 Id 直接抛
    /// `ArgumentException` ⇒ 宿主启动失败（LB-09）。这里同样 `bail!`，**不得**静默覆盖。
    async fn load_indexes(&self) -> Result<Indexes> {
        let mut idx = Indexes::default();
        let sql = format!("select {INDEX_COLS} from characters_indexes where IsDeleted < 2");
        let rows = sqlx::query(&sql)
            .fetch_all(&self.pool)
            .await
            .context("载入 characters_indexes 失败（表/列与 C# 预期不符 ⇒ 启动失败）")?;
        let mut account_list: Vec<(Vec<u8>, String, i64)> = Vec::new();
        let mut names: Vec<(String, String, i64)> = Vec::new();
        let mut deleted: Vec<i64> = Vec::new();
        for row in &rows {
            let id = int_col(row, "Id")?;
            let account = text_col(row, "Account")?;
            let name_text = text_col(row, "ChrName")?;
            if int_col(row, "IsDeleted")? != 0 {
                deleted.push(id);
                continue;
            }
            names.push((fold_text(&name_text), name_text.clone(), id));
            account_list.push((fold_key(account.as_bytes()), name_text, id));
        }
        for (key, name_text, id) in names {
            // LB-09：oracle `PlayRecordStorage.LoadQuickList` 的 `_quickList.Add` 重名即抛，
            // 未捕获 ⇒ 启动失败；Rust 曾经 `insert` 静默覆盖（带病运行），两侧口径不一致。
            if idx.quick.insert(key, id).is_some() {
                bail!(
                    "characters_indexes 表里角色名重复（C# 侧 Dictionary.Add 会抛异常 ⇒ 启动失败）：{name_text}"
                );
            }
            // 同一循环里 oracle 还有 `_indexQuickList.Add(Id, Name)`（Dictionary.Add ⇒ 重 Id 也抛）；
            // `Id` 是主键，实际不可达，仍按 oracle 口径守住。
            if !idx.index_ids.insert(id) {
                bail!(
                    "characters_indexes 表里 Id 重复（C# 侧 _indexQuickList 的 Dictionary.Add 会抛异常 ⇒ 启动失败）：{id}"
                );
            }
        }
        idx.deleted_ids = deleted;
        for (account, name_text, id) in account_list {
            idx.by_account.entry(account).or_default().push(Quick {
                index: id,
                name_text,
            });
        }
        Ok(idx)
    }

    /// `characters`（`Deleted=0`，与 C# 的 SQL 一字不差）。
    async fn load_chars(&self, idx: &mut Indexes) -> Result<()> {
        let rows = sqlx::query("SELECT Id, LoginID, ChrName FROM characters WHERE Deleted=0")
            .fetch_all(&self.pool)
            .await
            .context("载入 characters 失败（表/列与 C# 预期不符 ⇒ 启动失败）")?;
        for row in &rows {
            let id = int_col(row, "Id")?;
            let name_text = text_col(row, "ChrName")?;
            if name_text.is_empty() {
                continue;
            }
            if idx.name_quick.insert(fold_text(&name_text), id).is_some() {
                bail!(
                    "characters 表里角色名重复（C# 侧 Dictionary.Add 会抛异常 ⇒ 启动失败）：{name_text}"
                );
            }
            // oracle 的 `_IndexQuickIdMap.Add(Id, Id)` 同样是 `Dictionary.Add`；`Id` 是主键，
            // 重 Id 不可达，仍按 oracle 口径守住。
            if !idx.char_ids.insert(id) {
                bail!(
                    "characters 表里 Id 重复（C# 侧 _IndexQuickIdMap 的 Dictionary.Add 会抛异常 ⇒ 启动失败）：{id}"
                );
            }
            idx.name_text.insert(fold_text(&name_text), id);
        }
        Ok(())
    }

    /// C# `PlayRecordStorage.Index`：名字 → `characters_indexes.Id`。
    #[must_use]
    pub async fn record_index(&self, name_text: &str) -> Option<i64> {
        self.idx
            .read()
            .await
            .quick
            .get(&fold_text(name_text))
            .copied()
    }

    /// C# `PlayRecordStorage.FindByAccount`：账号 → 角色列表（账号键大小写不敏感）。
    #[must_use]
    pub async fn find_by_account(&self, account: &[u8]) -> Vec<Quick> {
        self.idx
            .read()
            .await
            .by_account
            .get(&fold_key(account))
            .cloned()
            .unwrap_or_default()
    }

    /// 选角路径的 SQL 往返读数（诊断/牙用；内存索引调用不计数）。
    #[must_use]
    pub fn round_trips(&self) -> u64 {
        self.round_trips.load(Ordering::Relaxed)
    }

    fn note_round_trip(&self) {
        self.round_trips.fetch_add(1, Ordering::Relaxed);
        crate::db6000probe::count_round_trip();
    }

    /// 取连接次数读数（诊断/牙用）。旧实现每条 SQL 内部各取一次 ⇒ = SQL 条数；
    /// 复用一条连接后每条请求 1 次。
    #[must_use]
    pub fn acquires(&self) -> u64 {
        self.acquires.load(Ordering::Relaxed)
    }

    fn note_acquire(&self) {
        self.acquires.fetch_add(1, Ordering::Relaxed);
    }

    /// **card/selectchr-roundtrip**：为整条请求取一条连接（`select_chr`/`query_chr` 复用）。
    /// 不开事务：调用方每条语句仍是自动提交。
    ///
    /// Errors: 池取连接失败/超时（acquire_timeout）时返回错误。
    pub(crate) async fn acquire(&self) -> Result<PoolConnection<MySql>> {
        self.note_acquire();
        self.pool.acquire().await.context("取数据库连接失败")
    }

    /// C# `PlayRecordStorage.GetBy` 的**批量版**：一条 `IN (...)` 取多个 Id
    /// （card/selectchr-roundtrip：把选角的 N+1 收敛成 1 次）。
    ///
    /// 语义与逐条 [`Self::record_get_by`] 逐项相同：`id <= 0` 视为无行、缺行即不在 map 里；
    /// SQL 失败返回 `Err`，调用方**回退逐条**（保持旧实现的逐行错误语义与日志）。
    ///
    /// Errors: SQL 失败时返回错误。
    #[allow(dead_code)] // 池版保留（选角/查角已改走 `_on`；测试与其它调用方仍可用同形 API）
    pub async fn records_get_by(&self, ids: &[i64]) -> Result<HashMap<i64, IndexRow>> {
        self.note_acquire();
        self.records_get_by_on(
            &mut *self.pool.acquire().await.context("取数据库连接失败")?,
            ids,
        )
        .await
    }

    /// [`Self::records_get_by`] 的连接复用版：不取连接、只执行 SQL（counts round trip）。
    ///
    /// Errors: SQL 失败时返回错误。
    pub async fn records_get_by_on(
        &self,
        conn: &mut MySqlConnection,
        ids: &[i64],
    ) -> Result<HashMap<i64, IndexRow>> {
        let ids: Vec<i64> = ids.iter().copied().filter(|id| *id > 0).collect();
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        self.note_round_trip();
        let marks = vec!["?"; ids.len()].join(",");
        let sql = format!("select {INDEX_COLS} from characters_indexes where Id in ({marks})");
        let mut query = sqlx::query(&sql);
        for id in &ids {
            query = query.bind(*id);
        }
        let rows = query
            .fetch_all(&mut *conn)
            .await
            .context("批量查询 characters_indexes 失败")?;
        let mut out = HashMap::with_capacity(rows.len());
        for row in &rows {
            let rec = IndexRow {
                id: int_col(row, "Id")?,
                account_text: text_col(row, "Account")?,
                name_text: text_col(row, "ChrName")?,
                selected: u8::try_from(int_col(row, "SelectID")? & 0xFF).unwrap_or(0),
                deleted: int_col(row, "IsDeleted")? != 0,
            };
            out.insert(rec.id, rec);
        }
        Ok(out)
    }

    /// C# `PlayRecordStorage.GetBy`：`Id > 0` 才查库，取不到返回 `None`。
    ///
    /// Errors: SQL 失败时返回错误。
    pub async fn record_get_by(&self, id: i64) -> Result<Option<IndexRow>> {
        self.note_acquire();
        let mut conn = self.pool.acquire().await.context("取数据库连接失败")?;
        self.record_get_by_on(&mut conn, id).await
    }

    /// [`Self::record_get_by`] 的连接复用版（不取连接）。
    ///
    /// Errors: SQL 失败时返回错误。
    pub async fn record_get_by_on(
        &self,
        conn: &mut MySqlConnection,
        id: i64,
    ) -> Result<Option<IndexRow>> {
        if id <= 0 {
            return Ok(None);
        }
        self.note_round_trip();
        let sql = format!("select {INDEX_COLS} from characters_indexes where Id=?");
        let Some(row) = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .context("查询 characters_indexes 失败")?
        else {
            return Ok(None);
        };
        Ok(Some(IndexRow {
            id: int_col(&row, "Id")?,
            account_text: text_col(&row, "Account")?,
            name_text: text_col(&row, "ChrName")?,
            selected: u8::try_from(int_col(&row, "SelectID")? & 0xFF).unwrap_or(0),
            deleted: int_col(&row, "IsDeleted")? != 0,
        }))
    }

    /// C# `PlayRecordStorage.Add`：插入一行索引（`IsDeleted=0`），返回新 Id。
    ///
    /// 名字已在索引里（含"已软删但未重启"的）即返回 `Ok(None)`（C# 返回 false）。
    ///
    /// Errors: SQL 失败时返回错误。
    pub async fn record_add(
        &self,
        name_text: &str,
        account_text: &str,
        sel_gate_id: i16,
    ) -> Result<Option<i64>> {
        // 建角闸门：同名检查 + INSERT + 索引更新必须是不可分割的线性化区间。
        // 5100 单消息线程本来串行，但 6000 自动建档（`play_data_add`）与 5100 可并发；
        // oracle 的 `Dictionary.Add` 竞争（G10）不是可观测契约，这里取更强的不变量。
        // 闸门按名字分片、只互斥同名（原全局实现的范围更宽），登记见 whitelist T-120。
        let _gate = self.create_gate(name_text).lock().await;
        if self
            .idx
            .read()
            .await
            .quick
            .contains_key(&fold_text(name_text))
        {
            return Ok(None);
        }
        // C# `Add` 先从 `_deletedList` 头部取一个待复用 Id（`_recordCount++` 为备选），
        // 随后被 INSERT 的 `LastInsertedId` 覆盖 ⇒ 取值只影响这两个计数器，如实照搬。
        let reuse = {
            let mut idx = self.idx.write().await;
            if idx.deleted_ids.is_empty() {
                None
            } else {
                Some(idx.deleted_ids.remove(0))
            }
        };
        let res = sqlx::query(
            "INSERT INTO characters_indexes (Account, ChrName, SelectID, IsDeleted, CreateDate, ModifyDate) \
             VALUES (?, ?, ?, 0, now(), now())",
        )
        .bind(account_text)
        .bind(name_text)
        // C# 绑的是 `PlayerRecordData.Selected`（此处恒 0），`Header.SelectID`（网关 ID）只进内存索引
        .bind(0i16)
        .execute(&self.pool)
        .await
        .context("插入 characters_indexes 失败")?;
        #[allow(clippy::cast_possible_wrap)]
        let id = res.last_insert_id() as i64;
        // 三份索引在**同一个写临界区**内更新（读者不可能看到半套）。
        {
            let mut idx = self.idx.write().await;
            idx.quick.insert(fold_text(name_text), id);
            idx.index_ids.insert(id);
            idx.by_account
                .entry(fold_key(account_text.as_bytes()))
                .or_default()
                .push(Quick {
                    index: id,
                    name_text: name_text.to_string(),
                });
        }
        crate::log::info(&format!(
            "新建角色索引[{name_text}] account={account_text} id={id} selGate={sel_gate_id} reuse={reuse:?}",
        ));
        Ok(Some(id))
    }

    /// C# `PlayRecordStorage.Update`（**带** `_indexQuickList` 存在性守卫）：整行更新。
    ///
    /// Errors: SQL 失败时返回错误。
    pub async fn record_update(&self, row: &IndexRow) -> Result<bool> {
        if !self.idx.read().await.index_ids.contains(&row.id) {
            return Ok(false);
        }
        self.write_index_row(row).await?;
        Ok(true)
    }

    /// C# `PlayRecordStorage.Delete(sChrName)`：软删索引（`IsDeleted=2`）并摘掉 `_indexQuickList`。
    ///
    /// **如实保留 C# 的怪行为**：`_quickList`（名字 → Id）**不删**，所以重启前同名角色
    /// 不能重建（`Add` 命中已存在的名字即返回 false）。名字不在表里时 C# 也返回 true。
    ///
    /// Errors: SQL 失败时返回错误。
    pub async fn record_soft_delete(&self, name_text: &str) -> Result<bool> {
        let Some(id) = self
            .idx
            .read()
            .await
            .quick
            .get(&fold_text(name_text))
            .copied()
        else {
            return Ok(true);
        };
        sqlx::query("UPDATE characters_indexes SET IsDeleted = 2, ModifyDate = now() WHERE Id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .context("软删 characters_indexes 失败")?;
        self.idx.write().await.index_ids.remove(&id);
        Ok(true)
    }

    /// C# `PlayRecordStorage.UpdateBy`（**不带**守卫）：选角时写 `SelectID`。
    ///
    /// Errors: SQL 失败时返回错误。
    #[allow(dead_code)] // 池版保留（同上；生产选角走 `record_update_by_on`）
    pub async fn record_update_by(&self, row: &IndexRow) -> Result<()> {
        self.write_index_row(row).await
    }

    /// [`Self::record_update_by`] 的连接复用版（不取连接）。
    ///
    /// Errors: SQL 失败时返回错误。
    pub async fn record_update_by_on(
        &self,
        conn: &mut MySqlConnection,
        row: &IndexRow,
    ) -> Result<()> {
        self.write_index_row_on(conn, row).await
    }

    /// `UPDATE characters_indexes`（C# `UpdateChrIndexes`，列与顺序一致）。
    async fn write_index_row(&self, row: &IndexRow) -> Result<()> {
        self.note_acquire();
        let mut conn = self.pool.acquire().await.context("取数据库连接失败")?;
        self.write_index_row_on(&mut conn, row).await
    }

    async fn write_index_row_on(&self, conn: &mut MySqlConnection, row: &IndexRow) -> Result<()> {
        self.note_round_trip();
        sqlx::query(
            "UPDATE characters_indexes SET Account = ?, ChrName = ?, \
             SelectID = ?, IsDeleted = ?, ModifyDate = now() WHERE Id = ?",
        )
        .bind(&row.account_text)
        .bind(&row.name_text)
        .bind(i16::from(row.selected))
        .bind(i16::from(row.deleted))
        .bind(row.id)
        .execute(&mut *conn)
        .await
        .context("更新 characters_indexes 失败")?;
        Ok(())
    }

    /// C# `PlayRecordStorage.ChrCountOfAccount`：账号下**未删除**角色数（逐条 `GetBy` 复核）。
    ///
    /// Errors: SQL 失败时返回错误。
    pub async fn chr_count_of_account(&self, account: &[u8]) -> Result<i32> {
        let mut n = 0;
        for q in self.find_by_account(account).await {
            if let Some(row) = self.record_get_by(q.index).await? {
                if !row.deleted {
                    n += 1;
                }
            }
        }
        Ok(n)
    }

    /// C# `PlayDataStorage.Index`：`ChrName → characters.Id`。
    #[must_use]
    pub async fn data_index(&self, name_text: &str) -> Option<i64> {
        self.idx
            .read()
            .await
            .name_quick
            .get(&fold_text(name_text))
            .copied()
    }

    /// C# `PlayDataStorage.GetQryChar`：取选角列表要用的字段。
    ///
    /// 取不到行返回 `Ok(None)`：C# 三态为 `QueryChrLookup.Missing`（`UserService.cs:555`；Warn 跳过见 `UserService.cs:526`）；
    /// 删角 `UserService.cs:558/601-607` 按 0 级自愈软删），从不 NRE；
    /// Rust 侧 `Ok(None)`（Missing）与 `Err`（DB 异常，对齐 C# `QueryChrLookup.Error`
    /// `UserService.cs:515-520`）由调用方分开处置。
    ///
    /// Errors: SQL 失败时返回错误。
    pub async fn get_query_char(&self, id: i64) -> Result<Option<QryChar>> {
        self.note_acquire();
        let mut conn = self.pool.acquire().await.context("取数据库连接失败")?;
        self.get_query_char_on(&mut conn, id).await
    }

    /// [`Self::get_query_char`] 的连接复用版（不取连接）。
    ///
    /// Errors: SQL 失败时返回错误。
    pub async fn get_query_char_on(
        &self,
        conn: &mut MySqlConnection,
        id: i64,
    ) -> Result<Option<QryChar>> {
        if id < 0 {
            return Ok(None);
        }
        self.note_round_trip();
        let Some(row) =
            sqlx::query("SELECT ChrName, Job, Hair, Sex, Level FROM characters WHERE ID=?")
                .bind(id)
                .fetch_optional(&mut *conn)
                .await
                .context("查询 characters（选角字段）失败")?
        else {
            return Ok(None);
        };
        Ok(Some(QryChar {
            job: u8::try_from(int_col(&row, "Job")? & 0xFF).unwrap_or(0),
            hair: u8::try_from(int_col(&row, "Hair")? & 0xFF).unwrap_or(0),
            sex: u8::try_from(int_col(&row, "Sex")? & 0xFF).unwrap_or(0),
            level: u16::try_from(int_col(&row, "Level")? & 0xFFFF).unwrap_or(0),
        }))
    }

    /// C# `PlayDataStorage.Query`：取 `ChrName` + `MapName`（选角决定进哪张图）。
    ///
    /// Errors: SQL 失败时返回错误。
    #[allow(dead_code)] // 池版保留（选角已改走 _on；其它路径/测试仍可用同形 API）
    pub async fn query_name_and_map(&self, id: i64) -> Result<Option<(String, String)>> {
        self.note_acquire();
        let mut conn = self.pool.acquire().await.context("取数据库连接失败")?;
        self.query_name_and_map_on(&mut conn, id).await
    }

    /// [`Self::query_name_and_map`] 的连接复用版（不取连接）。
    ///
    /// Errors: SQL 失败时返回错误。
    pub async fn query_name_and_map_on(
        &self,
        conn: &mut MySqlConnection,
        id: i64,
    ) -> Result<Option<(String, String)>> {
        self.note_round_trip();
        let Some(row) = sqlx::query("SELECT ChrName, MapName FROM characters WHERE ID=?")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .context("查询 characters（地图）失败")?
        else {
            return Ok(None);
        };
        let name = row.try_get::<Option<String>, _>("ChrName").ok().flatten();
        let map = row.try_get::<Option<String>, _>("MapName").ok().flatten();
        Ok(Some((name.unwrap_or_default(), map.unwrap_or_default())))
    }

    /// C# `PlayDataStorage.Add`：建角写 `characters` + 六张附属表（同一事务）。
    ///
    /// 附属表的失败在 C# 里各自 `catch` 吞掉（只打日志、不回滚），这里同样只记日志。
    ///
    /// 早退守卫复刻 `Add → CheckChrExists(_NameQuickMap)`：同名已在 `characters` 即返回
    /// `None`，整条事务不开始（含附属表），与 oracle `Add` 的重复判定**等价**。
    ///
    /// **不建 `characters_bonusability` 行**：oracle `PlayDataStorage.Add`/`AddRecord` 同样
    /// **没有** `CreateBonusAbility`（全仓该表只有 `SELECT` 与 `UPDATE`）⇒ 本仓照抄。
    /// 审计件的 G-03 原判「Rust 缺 INSERT」**不成立**——两侧同为「奖励属性永不落库」，
    /// 属 oracle 既有行为（硬约束③：先照搬，不在此批修）。
    ///
    /// **F4 登记（本片不展开）**：`Ok(None)` 同时承载两种 **oracle 语义不同**的情形——
    /// ① `name_quick` 命中（C# `CheckChrExists` => `Add` 返回 false，**不建角**）；
    /// ② `create_character` 返回 `id <= 0`（C# `CreateCharacters`/`AddRecord` 失败 =>
    ///    上一条 INSERT 已执行、事务被回滚，返回 false）。
    /// 两者在 oracle 的对外行为不同：①「名字已存在」⇒ `NewChrData` 返 false（`UserService.cs:261-265`，
    /// 调用方随后走 `Delete` 的异常路径、**不回包**）；②「建角失败」⇒ `Add` 返 false 被忽略、
    /// `NewChrData` 恒 true ⇒ **回成功**。本仓 ① 已由 `IndexExists` 分支 `record_soft_delete + bail!`
    /// 对齐（不回包）；② 在 Rust 由 `Err` 传播（与 oracle 吞异常同口径），`Ok(None)` 的 `id<=0`
    /// 支近乎不可达、若触发则与 oracle 不一致（**未覆盖**）。后续若要把两者映射成不同应答/日志级别，
    /// 必须先在此处拆分返回类型（如 `enum DataAddOutcome { Added(i64), NameExists, CreateFailed }`），
    /// 而不是继续用 `Option`。拆分点：本函数的 `Ok(None)` 两处 + `handler.rs` 的 `Ok(None)` 匹配臂。
    ///
    /// Errors: 主表插入失败、事务失败时返回错误。
    pub async fn data_add(
        &self,
        name_text: &str,
        account_text: &str,
        sex: u8,
        job: u8,
        hair: u8,
    ) -> Result<Option<i64>> {
        // 建角闸门：见 `record_add`。同名的检查 + 建角事务 + 索引更新必须线性化
        // （按名字分片，只互斥同名；残余差异见 whitelist T-120）。
        let _gate = self.create_gate(name_text).lock().await;
        // C# `PlayDataStorage.Add` → `CheckChrExists(_NameQuickMap)`：同名已在 `characters`
        // （启动时载入 + 本进程内新建）即返回 false，后续 INSERT 一条都不执行。
        if self
            .idx
            .read()
            .await
            .name_quick
            .contains_key(&fold_text(name_text))
        {
            return Ok(None);
        }
        let mut tx = self.pool.begin().await.context("开启事务失败")?;
        let player_id = create_character(&mut tx, name_text, account_text, sex, job, hair).await?;
        if player_id <= 0 {
            tx.rollback().await.ok();
            return Ok(None);
        }
        // 附属表：C# 各自 catch 吞异常（不随主表一起回滚）
        if let Err(e) = sqlx::query(
            "INSERT INTO characters_ablity (PlayerId, Level, Ac, Mac, Dc, Mc, Sc, Hp, Mp, MaxHP, \
             MAxMP, Exp, MaxExp, Weight, MaxWeight, WearWeight, MaxWearWeight, HandWeight, MaxHandWeight) \
             VALUES (?, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)",
        )
        .bind(player_id)
        .execute(&mut *tx)
        .await
        {
            crate::log::warn(&format!(
                "建角附属表 characters_ablity 写入失败（C# 同样吞掉）: {e}"
            ));
        }
        if let Err(e) = sqlx::query(
            "INSERT INTO characters_status (PlayerId, Status0, Status1, Status2, Status3, Status4, \
             Status5, Status6, Status7, Status8, Status9, Status10, Status11, Status12, Status13, \
             Status14, Status15) VALUES (?, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)",
        )
        .bind(player_id)
        .execute(&mut *tx)
        .await
        {
            crate::log::warn(&format!(
                "建角附属表 characters_status 写入失败（C# 同样吞掉）: {e}"
            ));
        }
        // C# `CreateUseItem`/`CreateBagItem` 的 INSERT 循环在 `AddRecord` 的 try **之外**
        // ⇒ 任一 INSERT 抛异常就冒到 `AddRecord` 的 catch ⇒ `RollBack()`（连 characters 行
        // 一起回滚）；`CreateStorageItem` 的循环在自己的 try 内 ⇒ 吞错并继续提交（LB-07）。
        for (table, count, swallow) in [
            ("characters_item", 13i32, false),
            ("characters_bagitem", 46, false),
            ("characters_storageitem", 50, true),
        ] {
            let sql = format!(
                "INSERT INTO {table} (PlayerId, Position, MakeIndex, StdIndex, Dura, DuraMax) \
                 VALUES (?, ?, 0, 0, 0, 0)"
            );
            let mut items: Vec<Option<mir2_storage::playerdata::ServerUserItem>> = Vec::new();
            for pos in 0..count {
                match sqlx::query(&sql)
                    .bind(player_id)
                    .bind(pos)
                    .execute(&mut *tx)
                    .await
                {
                    Ok(_) => {
                        items.push(Some(mir2_storage::playerdata::ServerUserItem::csharp_new()));
                    }
                    Err(e) => {
                        if swallow {
                            crate::log::warn(&format!(
                                "建角附属表 {table} 写入失败（C# CreateStorageItem 吞错并继续）: {e}"
                            ));
                            break;
                        }
                        // oracle 整次建角回滚（含主表 characters 行）；调用方按 `Add` 返回
                        // false 处理（5100 侧忽略返回值回成功、6000 侧回 1100 recog=0）。
                        tx.rollback().await.ok();
                        return Err(anyhow::anyhow!(
                            "建角附属表 {table} 写入失败（C# 在 try 外 ⇒ 整次建角回滚）: {e}"
                        ));
                    }
                }
            }
            // C# `CreateUseItem`/`CreateBagItem`/`CreateStorageItem` 在插完空行后调用
            // `CreateItemAttr`；`addItem` 全是 `new UserItem()`（`MakeIndex=0`）⇒ 门把它们
            // 全部挡掉（G-01 的 oracle 既有行为，照搬）。
            if let Err(e) = crate::playdata::create_item_attr(&mut tx, player_id, &items).await {
                crate::log::warn(&format!(
                    "建角附属表 {table} CreateItemAttr 写入失败（C# 同样吞掉）: {e}"
                ));
            }
        }
        tx.commit().await.context("提交建角事务失败")?;
        // 同一写临界区更新三份名字/Id 索引（读者不可能看到半套）。
        {
            let mut idx = self.idx.write().await;
            idx.name_quick.insert(fold_text(name_text), player_id);
            idx.name_text.insert(fold_text(name_text), player_id);
            idx.char_ids.insert(player_id);
        }
        Ok(Some(player_id))
    }
}

/// C# `PlayDataStorage.CreateCharacters`：列与值一字不差（新角色字段全是默认值 0 / 空串）。
async fn create_character(
    tx: &mut Transaction<'_, MySql>,
    name_text: &str,
    account_text: &str,
    sex: u8,
    job: u8,
    hair: u8,
) -> Result<i64> {
    let res = sqlx::query(
        // 值口径逐列对 C# `PlayDataStorage.CreateCharacters`：`MapName`/`HomeMap`/`MasterName`/`DearName`/
        // `StoragePwd` 在 C# 绑的是 `CharacterData` 里**未赋值**的字符串 ⇒ 落库是 **NULL**（不是空串）；
        // `Ac` 那格 C# 绑的是 `hd.Abil.Level`（既有 bug），新角色两个值都是 0，故这里写 0。
        "insert into characters (ServerIndex, LoginID, ChrName, MapName, CX, CY, Level, Dir, Hair, Sex, Job, \
         Gold, GamePoint, HomeMap, HomeX, HomeY, PkPoint, ReLevel, AttatckMode, FightZoneDieCount, BodyLuck, \
         IncHealth, IncSpell, IncHealing, CreditPoint, BonusPoint, HungerStatus, PayMentPoint, LockLogon, \
         MarryCount, AllowGroupReCall, GroupRcallTime, AllowGuildReCall, IsMaster, MasterName, DearName, \
         StoragePwd, Deleted, CREATEDATE, LASTUPDATE) VALUES \
         (0, ?, ?, NULL, 0, 0, 0, 0, ?, ?, ?, 0, 0, NULL, 0, 0, 0, 0, 0, 0, 0, \
          0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, NULL, NULL, NULL, 0, now(), now())",
    )
    .bind(account_text)
    .bind(name_text)
    .bind(i16::from(hair))
    .bind(i16::from(sex))
    .bind(i16::from(job))
    .execute(&mut **tx)
    .await
    .context("插入 characters 失败")?;
    #[allow(clippy::cast_possible_wrap)]
    Ok(res.last_insert_id() as i64)
}

#[cfg(test)]
mod create_rows_tests {
    use super::{int_col, Db};
    use crate::testsupport as ts;
    use mir2_storage::playerdata::{Ability, CharacterDataInfo};
    use mir2_storage::LegacyDsn;
    use sqlx::{Connection, MySqlConnection, Row};

    const DEFAULT_DSN: &str = "server=127.0.0.1;uid=root;pwd=;database=mir2_test_pcrow_rows;";
    /// 建角涉及的 8 张表（DDL 从冻结的 `sql/mir2_db.sql` 原样抽取）。
    const TABLES: [&str; 8] = [
        "characters_indexes",
        "characters",
        "characters_ablity",
        "characters_bonusability",
        "characters_item",
        "characters_bagitem",
        "characters_storageitem",
        "characters_status",
    ];
    const ABLITY_COLS: [&str; 18] = [
        "Level",
        "Ac",
        "Mac",
        "Dc",
        "Mc",
        "Sc",
        "Hp",
        "Mp",
        "MaxHP",
        "MAxMP",
        "Exp",
        "MaxExp",
        "Weight",
        "MaxWeight",
        "WearWeight",
        "MaxWearWeight",
        "HandWeight",
        "MaxHandWeight",
    ];

    fn ddl_for(dump: &str, table: &str) -> String {
        let marker = format!("CREATE TABLE `{table}` ");
        let start = dump
            .find(&marker)
            .unwrap_or_else(|| panic!("{table} 建表语句缺失"));
        let rest = &dump[start..];
        let engine = rest.find(") ENGINE").expect("建表语句缺 ENGINE 尾");
        let semi = rest[engine..].find(';').expect("建表语句缺分号");
        rest[..=engine + semi].to_string()
    }

    async fn setup(dsn: &LegacyDsn) {
        let admin = LegacyDsn {
            database: "mysql".to_string(),
            ..dsn.clone()
        };
        let mut conn = MySqlConnection::connect(&admin.to_sqlx_url())
            .await
            .expect("连测试 MySQL 失败（本测试需本机 MySQL）");
        sqlx::query(&format!("DROP DATABASE IF EXISTS `{}`", dsn.database))
            .execute(&mut conn)
            .await
            .expect("删测试库失败");
        sqlx::query(&format!(
            "CREATE DATABASE `{}` CHARACTER SET utf8 COLLATE utf8_general_ci",
            dsn.database
        ))
        .execute(&mut conn)
        .await
        .expect("建测试库失败");
        let dump = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sql/mir2_db.sql"
        ))
        .expect("读 sql/mir2_db.sql 失败");
        let mut conn = MySqlConnection::connect_with(&Db::connect_options(dsn).expect("连接选项"))
            .await
            .expect("连测试库失败");
        for table in TABLES {
            let ddl = ddl_for(&dump, table);
            sqlx::query(&ddl)
                .execute(&mut conn)
                .await
                .unwrap_or_else(|e| panic!("建表 {table} 失败: {e}"));
        }
    }

    async fn row_ints(conn: &mut MySqlConnection, sql: &str, id: i64, cols: &[&str]) -> Vec<i64> {
        let row = sqlx::query(sql)
            .bind(id)
            .fetch_one(&mut *conn)
            .await
            .expect("期望的行不存在");
        cols.iter()
            .map(|c| int_col(&row, c).expect("整数列"))
            .collect()
    }

    async fn count(conn: &mut MySqlConnection, sql: &str, id: i64) -> i64 {
        let row = sqlx::query(sql)
            .bind(id)
            .fetch_one(&mut *conn)
            .await
            .expect("计数查询失败");
        int_col(&row, "c").expect("计数列")
    }

    async fn count_str(conn: &mut MySqlConnection, sql: &str, name: &str) -> i64 {
        let row = sqlx::query(sql)
            .bind(name)
            .fetch_one(&mut *conn)
            .await
            .expect("计数查询失败");
        int_col(&row, "c").expect("计数列")
    }

    /// 构造级验收（G-20；G-03 已证伪——oracle 同样不建 `characters_bonusability` 行）：
    /// a) 正常建角后 `characters`/`characters_ablity` 各 1 行（ablity 18 列全 0），
    ///    **`characters_bonusability` 0 行**（与 oracle `Add` 一样不建）；
    /// b) 索引缺失触发的 `play_data_add` 兜底路径必须建出 `characters_ablity` 行，值 = `hd.Abil`
    ///    （`Ac = Level` 的既有 bug 照搬）；
    /// c) 二次建角（同名）不产生任何重复行（oracle `Add → CheckChrExists` 语义）。
    ///
    /// 跑法（需本机 MySQL；默认 `root` 空口令、库名 `mir2_test_pcrow_rows`，测试自建自删）：
    /// `cargo test -p db-srv --lib create_rows_tests -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "需要本机 MySQL；MIR2_TEST_DB_DSN 可覆盖，库名必须以 mir2_test_ 开头"]
    #[allow(clippy::too_many_lines)]
    async fn normal_and_fallback_creation_write_oracle_default_rows() {
        let text = std::env::var("MIR2_TEST_DB_DSN").unwrap_or_else(|_| DEFAULT_DSN.to_string());
        let dsn = LegacyDsn::parse(&text).expect("测试 DSN 非法");
        assert!(
            dsn.database.starts_with("mir2_test_"),
            "拒绝写非测试库：{}",
            dsn.database
        );
        setup(&dsn).await;

        let mut db = Db::connect(&dsn).await.expect("连测试库失败");
        db.load_quick_lists().await.expect("载入索引失败");

        // ---- a) 正常建角（handler.rs → data_add） ----
        let id = db
            .data_add("pcrow_a", "pcrow_acct", 1, 2, 3)
            .await
            .expect("data_add 失败")
            .expect("首次建角应成功");
        let mut conn = MySqlConnection::connect(&dsn.to_sqlx_url())
            .await
            .expect("连测试库失败");
        assert_eq!(
            count(
                &mut conn,
                "SELECT COUNT(*) AS c FROM characters WHERE Id=?",
                id
            )
            .await,
            1,
            "characters 应恰 1 行"
        );
        let abl = row_ints(
            &mut conn,
            "SELECT * FROM characters_ablity WHERE PlayerId=?",
            id,
            &ABLITY_COLS,
        )
        .await;
        assert_eq!(abl.len(), 18);
        assert!(abl.iter().all(|v| *v == 0), "ablity 列值必须全 0: {abl:?}");
        // G-03 证伪：oracle `PlayDataStorage.Add` 没有 `CreateBonusAbility`，全仓该表只有
        // SELECT/UPDATE ⇒ 正常建角**不得**出现该行（照抄 oracle 既有行为）。
        assert_eq!(
            count(
                &mut conn,
                "SELECT COUNT(*) AS c FROM characters_bonusability WHERE PlayerId=?",
                id
            )
            .await,
            0,
            "oracle 不建 bonusability 行，Rust 必须照抄"
        );
        assert_eq!(
            count(
                &mut conn,
                "SELECT COUNT(*) AS c FROM characters_status WHERE PlayerId=?",
                id
            )
            .await,
            1
        );

        // ---- b) 兜底建角（data.rs::save_human_rcd → play_data_add） ----
        let mut info = CharacterDataInfo::csharp_new();
        info.header.name = Some("pcrow_b".to_string());
        info.header.s_account = Some("pcrow_acct".to_string());
        let d = info.data.as_mut().expect("csharp_new 的 Data 非空");
        d.chr_name = Some("pcrow_b".to_string());
        d.account = Some("pcrow_acct".to_string());
        d.abil = Some(Ability {
            level: 7,
            ac: 99, // 必须被忽略：oracle CreateAblity 的 @Ac 绑的是 Level
            mac: 1,
            dc: 2,
            mc: 3,
            sc: 4,
            hp: 5,
            mp: 6,
            max_hp: 8,
            max_mp: 9,
            exp: 10,
            max_exp: 11,
            weight: 12,
            max_weight: 13,
            wear_weight: 14,
            max_wear_weight: 15,
            hand_weight: 16,
            max_hand_weight: 17,
            ..Ability::default()
        });
        assert!(db.play_data_add(&info).await.expect("play_data_add 失败"));
        let row = sqlx::query("SELECT Id FROM characters WHERE ChrName=?")
            .bind("pcrow_b")
            .fetch_one(&mut conn)
            .await
            .expect("兜底建角未写 characters");
        let id_b: i64 = row.try_get("Id").expect("Id 列");
        // **G6**：oracle `Add` 成功后立即 `_NameQuickMap.Add(sChrName, playerId)`
        // （`Add.cs:42-47`）⇒ 6000 面新建的角色必须立刻对 5100 面可见。Rust 的 5100 面
        // `data_index` 读 String 键 ⇒ `play_data_add` 也必须更新 `name_quick`。
        assert_eq!(
            db.data_index("pcrow_b").await,
            Some(id_b),
            "G6：play_data_add 必须更新 name_quick（否则 5100 面看不到该角色）"
        );
        assert_eq!(
            count(
                &mut conn,
                "SELECT COUNT(*) AS c FROM characters_ablity WHERE PlayerId=?",
                id_b
            )
            .await,
            1,
            "兜底路径必须建出 characters_ablity 行（G-20）"
        );
        let abl_b = row_ints(
            &mut conn,
            "SELECT * FROM characters_ablity WHERE PlayerId=?",
            id_b,
            &ABLITY_COLS,
        )
        .await;
        assert_eq!(
            abl_b,
            vec![7, 7, 1, 2, 3, 4, 5, 6, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17],
            "兜底建角 ablity 值必须 = hd.Abil（Ac = Level）"
        );

        // ---- c) 二次建角：同名不重复插入（oracle Add 的重复判定） ----
        assert!(!db
            .play_data_add(&info)
            .await
            .expect("二次 play_data_add 失败"));
        assert_eq!(
            count_str(
                &mut conn,
                "SELECT COUNT(*) AS c FROM characters WHERE ChrName=?",
                "pcrow_b"
            )
            .await,
            1
        );
        assert_eq!(
            count(
                &mut conn,
                "SELECT COUNT(*) AS c FROM characters_ablity WHERE PlayerId=?",
                id_b
            )
            .await,
            1
        );
        assert!(
            db.data_add("pcrow_a", "pcrow_acct", 0, 0, 0)
                .await
                .expect("二次 data_add 失败")
                .is_none(),
            "同名二次 data_add 必须返回 None"
        );
        assert_eq!(
            count_str(
                &mut conn,
                "SELECT COUNT(*) AS c FROM characters WHERE ChrName=?",
                "pcrow_a"
            )
            .await,
            1
        );
        assert_eq!(
            count(
                &mut conn,
                "SELECT COUNT(*) AS c FROM characters_bonusability WHERE PlayerId=?",
                id
            )
            .await,
            0,
            "二次建角后仍不得出现 bonusability 行（oracle 从不建）"
        );

        drop(db);
        sqlx::query(&format!("DROP DATABASE IF EXISTS `{}`", dsn.database))
            .execute(&mut conn)
            .await
            .expect("清理测试库失败");
    }

    /// 卡 `openmir2-dbsrv-session-timezone` 的牙（a/b/c）：会话时区与 oracle 一致，且
    /// 经生产连接写入的时间列落的是**本地墙钟**（不是 UTC）。
    ///
    /// 跑法（需本机 MySQL；默认 `root` 空口令、库名 `mir2_test_dbsrv_tz`，测试自建自删）：
    /// `cargo test -p db-srv --lib session_time_zone_and_local_wall_clock -- --ignored --nocapture`
    ///
    /// 牙：
    ///   a) 生产连接 `SELECT @@session.time_zone` == `SYSTEM`（oracle 的 MySqlConnector 缺省）；
    ///   b) 经生产连接写 `LASTUPDATE = now()` 后读出的文本，与 SYSTEM 参考会话的 `NOW()` 相差
    ///      ≤ 120s（若会话时区是 UTC，这里会差 28800s）；
    ///   c) 负向对照：**不带**本选项时 sqlx 默认就是 `+00:00` —— 证明 a/b 承重。
    #[tokio::test]
    #[ignore = "需要本机 MySQL；MIR2_TEST_DB_DSN 可覆盖，库名必须以 mir2_test_ 开头"]
    async fn session_time_zone_and_local_wall_clock_match_oracle() {
        let text = std::env::var("MIR2_TEST_DB_DSN").unwrap_or_else(|_| {
            "server=127.0.0.1;uid=root;pwd=;database=mir2_test_dbsrv_tz;".to_string()
        });
        let dsn = LegacyDsn::parse(&text).expect("测试 DSN 非法");
        assert!(
            dsn.database.starts_with("mir2_test_"),
            "拒绝写非测试库：{}",
            dsn.database
        );
        setup(&dsn).await;
        let db = Db::connect(&dsn).await.expect("连测试库失败");

        // 牙 a：生产连接的会话时区（贴 oracle）
        let (tz,): (String,) = sqlx::query_as("SELECT @@session.time_zone")
            .fetch_one(&db.pool)
            .await
            .expect("查会话时区失败");
        assert_eq!(
            tz, "SYSTEM",
            "会话时区必须贴 oracle（SYSTEM）；sqlx 默认是 +00:00（卡 openmir2-dbsrv-session-timezone）"
        );

        // 牙 c：负向对照——不带本卡选项的 sqlx 缺省确实是 +00:00，证明牙 a 承重
        let mut plain = MySqlConnection::connect(&dsn.to_sqlx_url())
            .await
            .expect("默认连接失败");
        let (tz_default,): (String,) = sqlx::query_as("SELECT @@session.time_zone")
            .fetch_one(&mut plain)
            .await
            .expect("查默认会话时区失败");
        assert_eq!(
            tz_default, "+00:00",
            "sqlx 默认会话时区不再是 +00:00？本牙的前提变了，需复核（卡 openmir2-dbsrv-session-timezone）"
        );

        // 牙 b：经**生产连接**写时间列，读出的文本必须是本地墙钟
        let id = db
            .data_add("tzprobe", "tzacct", 1, 2, 3)
            .await
            .expect("建角失败")
            .expect("首次建角应成功");
        sqlx::query("UPDATE characters SET LASTUPDATE = now() WHERE Id=?")
            .bind(id)
            .execute(&db.pool)
            .await
            .expect("写时间列失败");
        let (stored,): (String,) = sqlx::query_as(
            "SELECT DATE_FORMAT(LASTUPDATE, '%Y-%m-%d %H:%i:%s') FROM characters WHERE Id=?",
        )
        .bind(id)
        .fetch_one(&db.pool)
        .await
        .expect("读时间列失败");
        let mut refc = MySqlConnection::connect_with(&Db::connect_options(&dsn).expect("连接选项"))
            .await
            .expect("参考连接失败");
        let (delta,): (i64,) = sqlx::query_as("SELECT ABS(TIMESTAMPDIFF(SECOND, ?, NOW()))")
            .bind(&stored)
            .fetch_one(&mut refc)
            .await
            .expect("算时间差失败");
        assert!(
            delta <= 120,
            "写入的时间列 {stored} 与 SYSTEM 会话的 NOW() 相差 {delta}s（>120s 说明会话时区不是本地墙钟）"
        );

        drop(db);
        ts::drop_db(&dsn).await;
    }
}

/// LB-09：`characters_indexes` 重名必须**启动失败**（oracle `PlayRecordStorage.LoadQuickList`
/// 用 `Dictionary.Add`，重名抛 `ArgumentException` 且无 catch ⇒ 宿主退出），不得像旧的
/// `HashMap::insert` 那样静默覆盖后带病运行。
///
/// 跑法（需本机 MySQL；用例自建自删 `mir2_test_*` 库）：
/// `cargo test -p db-srv --lib index_dup_tests -- --ignored --nocapture`
#[cfg(test)]
mod index_dup_tests {
    use crate::db::Db;
    use crate::testsupport as ts;

    const DB: &str = "mir2_test_lb09_dup_index";

    #[tokio::test]
    #[ignore = "需要本机 MySQL；自建 mir2_test_* 库"]
    async fn duplicate_index_name_fails_startup() {
        let dsn = ts::setup_db(DB).await;
        let mut c = ts::conn(&dsn).await;

        // 两条同 `ChrName`、`IsDeleted=0` 的索引行。`characters_indexes` 只有 `Id` 主键、
        // 没有 `ChrName` 唯一索引 ⇒ 历史脏数据/双写可以造出这种行（LB-09 的可达场景）。
        for account in ["lb09_acct_a", "lb09_acct_b"] {
            sqlx::query(
                "INSERT INTO characters_indexes (Account, ChrName, SelectID, IsDeleted, \
                 CreateDate, ModifyDate) VALUES (?, 'lb09_dup', 0, 0, now(), now())",
            )
            .bind(account)
            .execute(&mut c)
            .await
            .expect("插入重复索引行失败（表上无 ChrName 唯一索引，应当允许）");
        }

        // ---- 有重复 ⇒ `load_quick_lists`（lib.rs 的启动路径）返回 Err，且信息含冲突键 ----
        let mut db = Db::connect(&dsn).await.expect("连测试库失败");
        let err = db
            .load_quick_lists()
            .await
            .expect_err("重名索引必须启动失败（oracle Dictionary.Add 会抛）");
        let msg = format!("{err:#}");
        assert!(msg.contains("lb09_dup"), "错误信息必须含冲突键：{msg}");
        assert!(
            msg.contains("重复"),
            "措辞必须与 characters 重名路径同口径：{msg}"
        );

        // ---- 去掉重复行 ⇒ 启动正常 ----
        sqlx::query(
            "DELETE FROM characters_indexes WHERE ChrName='lb09_dup' ORDER BY Id DESC LIMIT 1",
        )
        .execute(&mut c)
        .await
        .expect("删除重复行失败");
        db.load_quick_lists().await.expect("无重复时必须启动成功");
        assert!(
            db.record_index("lb09_dup").await.is_some(),
            "正常路径的索引缺失"
        );
        assert_eq!(
            db.find_by_account(b"lb09_acct_a").await.len(),
            1,
            "正常路径应按账号建出 1 条索引"
        );

        drop(db);
        drop(c);
        ts::drop_db(&dsn).await;
    }

    /// E-7（R 级，真机窗口）：`ChrName` 列值绑定**解码后的 String**，两条表路径用同一个
    /// String 键命中同一个 Id。
    ///
    /// oracle 依据：`PlayDataStorage.Add.cs:107` / `PlayRecordStorage.cs:267,287` 绑 `string`；
    /// `characters.ChrName` / `characters_indexes.ChrName` 都是 `utf8mb3_general_ci`（审计 v2
    /// E-7 的 `information_schema` 实测）。判别点用 cp936-only 字符 `U+E7C8`（GBK `A8 BF`，
    /// B-105）：旧实现 `CONVERT(? USING gbk)` 走 MySQL 的第三张 gbk 表，落库 HEX 与 oracle
    /// 不等；绑定 String 时 `HEX(ChrName)` 必须等于该 String 的 UTF-8 字节。
    ///
    /// 牙：把 INSERT 改回 `CONVERT(? USING gbk)`（或把 `name_text` 换回 GBK 字节键）⇒
    /// `HEX(ChrName)` 或 Id 命中必红。**必须在 R 窗口用 oracle 程序集复测一次**。
    ///
    /// 跑法：`cargo test -p db-srv --lib e7_chrname_binds_decoded_string -- --ignored`
    #[tokio::test]
    #[ignore = "R 级：需要本机 MySQL + oracle 对照窗口；自建 mir2_test_* 库"]
    async fn e7_chrname_binds_decoded_string() {
        let dsn = ts::setup_db("mir2_test_e7_name").await;
        let db = ts::open_db(&dsn).await;
        let mut c = ts::conn(&dsn).await;

        // 名字含 `U+E7C8`（cp936 `A8 BF`；MySQL gbk 与 .NET cp936 的已知分歧点）。
        let name = "\u{6D4B}\u{8BD5}\u{E7C8}";
        let want = name.as_bytes();

        // 5100 `characters_indexes`：String 绑定 + String 键。
        let id = db
            .record_add(name, "e7acct", 0)
            .await
            .expect("record_add 不得上抛")
            .expect("索引必须新建");
        let raw_idx: Vec<u8> =
            sqlx::query_scalar("SELECT ChrName FROM characters_indexes WHERE Id=?")
                .bind(id)
                .fetch_one(&mut c)
                .await
                .expect("读回索引行失败");
        assert_eq!(
            raw_idx, want,
            "characters_indexes.ChrName 必须是 String 的 UTF-8 字节"
        );
        assert_eq!(
            db.record_index(name).await,
            Some(id),
            "String 键必须命中同一个 Id"
        );
        let quick = db.find_by_account(b"e7acct").await;
        assert_eq!(quick.len(), 1);
        assert_eq!(quick[0].name_text, name);
        assert_eq!(quick[0].index, id);

        // 6000 `characters`：同一条 String 键，`data_index` 命中同一个 `characters.Id`。
        let pid = db
            .data_add(name, "e7acct", 0, 0, 0)
            .await
            .expect("data_add 不得上抛")
            .expect("角色必须新建");
        let raw_chr: Vec<u8> = sqlx::query_scalar("SELECT ChrName FROM characters WHERE Id=?")
            .bind(pid)
            .fetch_one(&mut c)
            .await
            .expect("读回角色行失败");
        assert_eq!(
            raw_chr, want,
            "characters.ChrName 必须是 String 的 UTF-8 字节"
        );
        assert_eq!(
            db.data_index(name).await,
            Some(pid),
            "5100/6000 面必须命中同一个 characters.Id"
        );

        drop(db);
        drop(c);
        ts::drop_db(&dsn).await;
    }
}
