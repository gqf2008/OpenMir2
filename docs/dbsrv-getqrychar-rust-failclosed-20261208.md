# db-srv Rust `GetQryChar` 失败路径 fail-open 修复（2026-12-08）

卡 `openmir2-dbsrv-rs-getqrychar-err-failopen`（R）。基准 `47d5cdf79`；分支
`card/dbsrv-rs-getqrychar-failclosed`。③「两侧同场景对拍」为真机窗口项，**本批未跑**。

## 1. 问题与来源核对

- C# 侧三态修复（`openmir2-dbsrv-getqrychar-tristate`，分支
  `card/dbsrv-getqrychar-tristate` @ `deda2beca`，**尚未并入 master**）把
  `GetQryChar` 拆成 `QueryChrLookup{Found,Missing,Error}`：MySQL 连接/查询失败 ⇒ `Error`；
  无行 ⇒ `Missing`。`UserService.DelChrSnameToLevel` 返回 `(态, 等级)`；`DeleteChr` 在
  `Error` 态 `boCheck=false` ⇒ **拒绝删除**、回 `SM_DELCHR_FAIL`；`Missing` 态保持旧路径
  （0 级 ⇒ 病态索引自愈删除）。
- Rust 侧读同一语义的入口是 `handler.rs` 的 `del_chr_sname_to_level`（基线 :675）：
  `db.get_query_char` 返回 `Err` 时**回 `Ok(0)`** ⇒ `0 < DELMaxLevel(30)` 成立 ⇒
  `delete_chr` 继续 `record_update` 软删——**DB 异常被当成 0 级角色放行删除**。
- 对照：Rust 的 `QUERYCHR` 路径（`get_query_char_on` 的 `Err` 分支）早已是
  「Error 日志 + 跳过该候选」，与 C# 三态 Error 语义一致；**只有 DELCHR 这个删除决定点 fail-open**。

## 2. 修复（只动 Rust）

`mir2-rs/bins/db-srv/src/handler.rs`：

- 新增 `enum QryCharLevel { Level(u16), DbError }`（:688）与三态返回的
  `del_chr_sname_to_level`（:694）：
  - `Ok(Some(q))` ⇒ `Level(q.level)`；
  - `data_index` 缺失 ⇒ `Level(0)`（保持 C# `Index<0 ⇒ 0` 旧语义）；
  - `Ok(None)`（行不存在）⇒ **保持原 `bail!`「不回包」路径不变**（本卡范围外，Missing 保持）；
  - `Err(e)` ⇒ Error 日志 + `DbError`（不再回 `Ok(0)`）。
- `delete_chr`（:642 起）：`DbError` ⇒ `bocheck=false`，不落 `Deleted`/`Update`，
  回 `SM_DELCHR_FAIL(524)`——与 C# 三态 Error 一致。

## 3. 黑盒一致性写法（Rust ↔ C#）

| `characters` 读取结果 | C#（三态分支 `deda2beca`） | Rust（本分支） |
| --- | --- | --- |
| Found | 等级 < 删除线 ⇒ 软删；否则成功回包 | 同左 |
| Missing（无行） | `(Missing, 0)` ⇒ 0 级 ⇒ 软删（索引自愈） | 保持旧口径：`bail!`（不回包，等同旧注释「C# NRE」路径）——本卡不改 |
| Error（连接/SQL 异常） | `boCheck=false` ⇒ `SM_DELCHR_FAIL`，不落删除/更新 | `DbError` ⇒ `bocheck=false` ⇒ `SM_DELCHR_FAIL`，不落删除/更新 |

（C# master（`47d5cdf79` 时点）仍为 bool `GetQryChar`；本表 C# 列按三态分支的**已交付语义**，
待该分支合入后两侧在 Error 态上一致。Missing 行的差异是本卡刻意的「只收 Err、Missing 保持」。）

## 4. 牙与证据

- 牙：`handler::fault_path_tests::delchr_chr_read_error_refuses_and_keeps_row`（:1116，`#[ignore]` 需本机 MySQL）。
  构造级注入 = **只 `DROP TABLE characters`**（`characters_indexes` 正常 ⇒ `record_get_by` 成功，
  走到 `get_query_char` 才失败）；断言：回 `SM_DELCHR_FAIL(524)` 且 `characters_indexes.IsDeleted` 保持 0。
- 负例（变异）：把 `Err` 改回 `Ok(QryCharLevel::Level(0))`（即旧 fail-open）⇒ 该用例 **红**
  （收到 SUCCESS 且行被软删）；还原后文件逐字节一致、复绿。
- 证据（`E:/UserTemp/dbsrv-getqrychar-evidence/`）：`green.log`（`delchr_*` 2 passed）、
  `red-mutation.log`（rc=101 红）、`lib-full.log`（72 passed / 41 ignored）、
  `fmt.log`（`cargo fmt -p db-srv -- --check` rc=0）、`clippy.log`
  （`cargo clippy -p db-srv --lib --tests -- -D warnings` rc=0）。
- 命令（私有 target `E:/UserTemp/dbsrv-getqrychar-target`）：
  `cargo test -p db-srv --lib -- --ignored fault_path_tests::delchr`；
  `cargo test -p db-srv --lib`；`cargo fmt -p db-srv -- --check`；
  `cargo clippy -p db-srv --lib --tests -- -D warnings`。

## 5. 未做 / 窗口项

- ③ C#/Rust 同场景对拍（QUERYCHR/DELCHR）需真机窗口，**窗口项待排**；本卡只证 Rust 侧单测与源码语义对齐。
- 不改协议、不动 C# 已交付件（三态分支仅作只读参照）。
