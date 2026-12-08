//! 门禁 ①：各表加载条数与 C# 启动日志一致（**同源对齐 + 登记式差集**版）。
//!
//! C# 侧数字 = W-A 窗口同 pin（`93df6b8e2`）的 C# 私栈 GameSvr 启动日志四行
//! （2026-12-08 19:20:48.945–19:20:50.340，采集归档
//! `E:/UserFleet/evidence-a4-window-20261208/A0-w-a-parity/10-verify/csharp-startup-counts.txt`）：
//!
//! ```text
//! 19:20:48.945 [INF] 物品数据库加载成功...[1000]
//! 19:20:50.277 [INF] 加载怪物数据库成功...[705]
//! 19:20:50.280 [INF] 加载技能数据库成功...[108]
//! 19:20:50.340 [INF] 读取物品寄售列表成功...[0]
//! ```
//!
//! **库源（W-A E2 只读核查，归档
//! `E:/UserFleet/evidence-a4-window-20261208/A0-w-a-parity/10-verify/e2-db-diff.txt`）**：
//!
//! - C# 私栈 GameSvr 连 `mir2_test_data`，其 `stditems=1000` ⇒ 与启动日志 `[1000]` 同源；
//! - 本机 Rust 栈默认库 `mir2_data` 是它的**超集**：多 **12 行马牌**（Id 1001–1012，名称
//!   马牌01..马牌12，正常内容），反向差集 0 行；`monsters`/`magics`/`goldsales` 两库一致
//!   （705/108/0）。
//!
//! ⇒ 本测试**同时连两个库**并做登记式判定：
//!
//! - `MIR2_DATA_URL`（缺省 `mysql://root@127.0.0.1:3306/mir2_data`）——Rust 栈默认库；
//! - `MIR2_ORACLE_DATA_URL`（缺省 `mysql://root@127.0.0.1:3306/mir2_test_data`）——oracle 同源库。
//!
//! 断言：oracle 同源库四表 == 启动日志四行；`mir2_data` 的三表与 oracle 相同、
//! `stditems == 1000 + 已登记 12 行`；两库 `stditems` 的 `(Id, Name)` 差集**必须恰等于**
//! 下方登记的 12 行、反向差集为空 ⇒ **差集一变（改一行/删一行/多一行）就红**。
//!
//! 纪律：**禁止**把 oracle 参照改成 1012 来掩盖源差；**禁止**删除库行迁就常量
//! （删除库数据需 Owner 授权，不在本测试范围）。要变更差集，先补两库只读 SQL 证据
//! （COUNT + 差集 Id/Name + 反向 0）再改本文件的登记表。
//!
//! 默认 `#[ignore]`，显式运行：
//!
//! ```text
//! cargo test -p mir2-parity-tests --test table_counts -- --ignored --nocapture
//! ```

use std::collections::BTreeSet;

use mir2_data::loaders::DataLoaders;
use sqlx::Row;

/// C# 启动日志四行（oracle 同源库 `mir2_test_data` 的实测值；见模块注释的日志出处）。
const ORACLE_STDITEMS: usize = 1000;
const ORACLE_MONSTERS: usize = 705;
const ORACLE_MAGICS: usize = 108;
const ORACLE_GOLDSALES: usize = 0;

/// `mir2_data` 相对 oracle 同源库的**已登记差集**：12 行马牌（Id 1001–1012）。
///
/// 这不是「放宽期望」，而是把两库源差显式登记：差集集合本身参与断言，
/// 任何一行变化（改名/改 Id/增删）都会让用例红。
const REGISTERED_STDITEM_EXTRA: [(i32, &str); 12] = [
    (1001, "马牌01"),
    (1002, "马牌02"),
    (1003, "马牌03"),
    (1004, "马牌04"),
    (1005, "马牌05"),
    (1006, "马牌06"),
    (1007, "马牌07"),
    (1008, "马牌08"),
    (1009, "马牌09"),
    (1010, "马牌10"),
    (1011, "马牌11"),
    (1012, "马牌12"),
];

const DATA_URL_DEFAULT: &str = "mysql://root@127.0.0.1:3306/mir2_data";
const ORACLE_URL_DEFAULT: &str = "mysql://root@127.0.0.1:3306/mir2_test_data";

/// 连接串脱敏：`mysql://user:pass@host:port/db` → `mysql://user:***@host:port/db`。
///
/// 任何日志/panic/证据里只许出现脱敏串（凭据不落日志）；无口令或不是
/// `scheme://user[:pass]@host…` 形状时原样返回。口令里即使含未转义的 `@`，
/// 也按 authority 段最后一个 `@` 切分（`@` 只可能是 userinfo/host 的分隔符）。
fn redact_url(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);
    let Some(at) = authority.rfind('@') else {
        return url.to_string();
    };
    let (userinfo, hostport) = (authority[..at].to_string(), &authority[at + 1..]);
    let Some(colon) = userinfo.find(':') else {
        return url.to_string();
    };
    format!("{scheme}://{}:***@{hostport}{tail}", &userinfo[..colon])
}

async fn connect(url: &str, source: &str) -> sqlx::MySqlPool {
    sqlx::mysql::MySqlPoolOptions::new()
        .max_connections(4)
        .connect(url)
        .await
        .unwrap_or_else(|err| panic!("连接 {source} 失败（{}）：{err}", redact_url(url)))
}

/// `stditems` 的 `(Id, Name)` 全集（SQL 层，用于两库差集判定）。
async fn stditem_id_name(pool: &sqlx::MySqlPool) -> BTreeSet<(i32, String)> {
    let rows = sqlx::query("SELECT Id, Name FROM stditems")
        .fetch_all(pool)
        .await
        .expect("查询 stditems(Id, Name) 失败");
    rows.iter()
        .map(|row| (row.get::<i32, _>("Id"), row.get::<String, _>("Name")))
        .collect()
}

/// 脱敏本身必须可判红：把 `redact_url` 改成直通 ⇒ 本用例红。
#[test]
fn redact_url_masks_password_only() {
    let masked = redact_url("mysql://root:s3cr3t@127.0.0.1:3306/mir2_data");
    assert_eq!(masked, "mysql://root:***@127.0.0.1:3306/mir2_data");
    assert!(!masked.contains("s3cr3t"), "脱敏后不得含口令：{masked}");
    assert!(
        masked.contains("127.0.0.1:3306") && masked.contains("/mir2_data"),
        "主机与库名必须保留：{masked}"
    );
    // 无口令 / 无 userinfo：原样返回，不得误伤。
    assert_eq!(
        redact_url("mysql://root@127.0.0.1:3306/mir2_data"),
        "mysql://root@127.0.0.1:3306/mir2_data"
    );
    assert_eq!(
        redact_url("mysql://127.0.0.1:3306/mir2_data"),
        "mysql://127.0.0.1:3306/mir2_data"
    );
}

#[tokio::test]
#[ignore = "需要本机 MySQL（mir2_data + mir2_test_data）；显式 --ignored 运行"]
async fn table_counts_match_csharp_startup_log() {
    let data_url = std::env::var("MIR2_DATA_URL").unwrap_or_else(|_| DATA_URL_DEFAULT.to_string());
    let oracle_url =
        std::env::var("MIR2_ORACLE_DATA_URL").unwrap_or_else(|_| ORACLE_URL_DEFAULT.to_string());
    let data_pool = connect(&data_url, "MIR2_DATA_URL").await;
    let oracle_pool = connect(&oracle_url, "MIR2_ORACLE_DATA_URL").await;

    // MonsterPowerRate=10（现网 Server.conf:377）
    let data = DataLoaders::new(data_pool.clone(), 10);
    let oracle = DataLoaders::new(oracle_pool.clone(), 10);

    let data_items = data
        .load_items_db()
        .await
        .expect("stditems 加载失败（data）");
    let data_monsters = data
        .load_monster_db()
        .await
        .expect("monsters 加载失败（data）");
    let data_magics = data.load_magic_db().await.expect("magics 加载失败（data）");
    let data_goldsales = data
        .load_sell_off_item_list()
        .await
        .expect("goldsales 加载失败（data）");

    let oracle_items = oracle
        .load_items_db()
        .await
        .expect("stditems 加载失败（oracle 同源库）");
    let oracle_monsters = oracle
        .load_monster_db()
        .await
        .expect("monsters 加载失败（oracle 同源库）");
    let oracle_magics = oracle
        .load_magic_db()
        .await
        .expect("magics 加载失败（oracle 同源库）");
    let oracle_goldsales = oracle
        .load_sell_off_item_list()
        .await
        .expect("goldsales 加载失败（oracle 同源库）");

    // 先全部打印、再断言：旧装置「循环里 println 后立刻 assert」会在首对不一致时
    // 中断后续三表输出，看不出全貌。
    let registered: BTreeSet<(i32, String)> = REGISTERED_STDITEM_EXTRA
        .iter()
        .map(|(id, name)| (*id, name.to_string()))
        .collect();
    println!("表加载条数对拍（rust 加载器 vs C# 启动日志；oracle 同源库 = mir2_test_data）:");
    println!(
        "  stditems: data={}  oracle={}  csharp={}  (已登记差集 {} 行)",
        data_items.len(),
        oracle_items.len(),
        ORACLE_STDITEMS,
        registered.len()
    );
    println!(
        "  monsters: data={}  oracle={}  csharp={}",
        data_monsters.len(),
        oracle_monsters.len(),
        ORACLE_MONSTERS
    );
    println!(
        "  magics:   data={}  oracle={}  csharp={}",
        data_magics.len(),
        oracle_magics.len(),
        ORACLE_MAGICS
    );
    println!(
        "  goldsales: data={}  oracle={}  csharp={}",
        data_goldsales.len(),
        oracle_goldsales.len(),
        ORACLE_GOLDSALES
    );

    // ① oracle 同源库（C# 私栈用的库）必须与启动日志四行逐项一致。
    assert_eq!(
        oracle_items.len(),
        ORACLE_STDITEMS,
        "oracle 同源库 stditems 条数与 C# 启动日志不一致"
    );
    assert_eq!(
        oracle_monsters.len(),
        ORACLE_MONSTERS,
        "oracle 同源库 monsters 条数与 C# 启动日志不一致"
    );
    assert_eq!(
        oracle_magics.len(),
        ORACLE_MAGICS,
        "oracle 同源库 magics 条数与 C# 启动日志不一致"
    );
    assert_eq!(
        oracle_goldsales.len(),
        ORACLE_GOLDSALES,
        "oracle 同源库 goldsales 条数与 C# 启动日志不一致"
    );

    // ② mir2_data：三表必须与 oracle 同源库一致；stditems == oracle 1000 + 登记的 12 行。
    assert_eq!(
        data_monsters.len(),
        oracle_monsters.len(),
        "mir2_data 与 oracle 同源库的 monsters 条数不一致"
    );
    assert_eq!(
        data_magics.len(),
        oracle_magics.len(),
        "mir2_data 与 oracle 同源库的 magics 条数不一致"
    );
    assert_eq!(
        data_goldsales.len(),
        oracle_goldsales.len(),
        "mir2_data 与 oracle 同源库的 goldsales 条数不一致"
    );
    assert_eq!(
        data_items.len(),
        ORACLE_STDITEMS + REGISTERED_STDITEM_EXTRA.len(),
        "mir2_data.stditems 必须 = oracle {ORACLE_STDITEMS} + 已登记差集 {} 行",
        REGISTERED_STDITEM_EXTRA.len()
    );

    // ③ 登记式差集判定：两库 (Id, Name) 差集必须恰为登记的 12 行，反向为空。
    let data_set = stditem_id_name(&data_pool).await;
    let oracle_set = stditem_id_name(&oracle_pool).await;
    let forward: BTreeSet<(i32, String)> = data_set.difference(&oracle_set).cloned().collect();
    let reverse: BTreeSet<(i32, String)> = oracle_set.difference(&data_set).cloned().collect();
    println!("  stditems 差集（mir2_data − mir2_test_data）：{forward:?}");
    println!("  stditems 反向差集（mir2_test_data − mir2_data）：{reverse:?}");

    assert_eq!(
        forward, registered,
        "mir2_data 相对 oracle 同源库的 stditems 差集必须恰为已登记的 12 行马牌；\
         差集变化 ⇒ 先补两库只读 SQL 证据再更新登记表，不得改 oracle 常量或删库行"
    );
    assert!(
        reverse.is_empty(),
        "oracle 同源库不得有 mir2_data 缺失的 stditems 行（反向差集必须为空）：{reverse:?}"
    );
}
