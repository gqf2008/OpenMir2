# DBSrv 删角 Missing 臂对齐：Rust `bail!` ⇒ C# 0 级自愈软删

- 卡：`openmir2-dbsrv-delchr-missing-selfheal`（L；派生自 review `a6eb3155` P3-2 披露）
- 日期：2026-12-08
- 验收选择：**A（对齐 C#）**——Missing 走 0 级自愈软删，不保留「不回包」差异。

## 1. 逐行对照

C# 三态参照（分支 `deda2beca`，`src/DBSrv/Services/Impl/UserService.cs`）：

| C# 位置 | 语义 |
| --- | --- |
| `:558` `DelChrSnameToLevel` | 三态读取入口 |
| `:562` `nIndex < 0` | ⇒ `(Missing, 0)` |
| `:575` 异常 | ⇒ `(Error, 0)`（拒绝删除） |
| `:600` `DeleteChr` 调三态 | `(lookup, nLevel)` |
| `:601-607` `Error` | `boCheck=false`，不落 `Deleted`/`Update`，回 `SM_DELCHR_FAIL` |
| `:608` 其余（含 `Missing`） | `nLevel(=0) < DeleteMinLevel(30)` ⇒ `Deleted=true` + `Update` ⇒ 幽灵索引条目**自愈软删** |

Rust 侧（本卡 base `118c09048`，`mir2-rs/bins/db-srv/src/handler.rs`）：

| Rust 位置（base） | 语义 |
| --- | --- |
| `delete_chr` `:615` | `dispatch` → `delete_chr`；`?` 上抛 ⇒ 调用处只 `log::error`、**零回包** |
| `QryCharLevel` `:688` | 三态（`Level(u16)` / `DbError`），fail-closed 卡引入，本卡复用、不新增枚举 |
| `del_chr_sname_to_level` `:694` | 索引缺失 `:696` ⇒ `Level(0)`（C# `Index<0 ⇒ 0`） |
| `:699` `Ok(Some)` | ⇒ `Level(q.level)` |
| `:700` `Ok(None)`（base） | **`bail!("…characters 表取不到行（C# 同场景为 NRE，不回包）")`** ⇒ `delete_chr` 返 `Err` ⇒ 零回包 ← 本卡修点 |
| `:708` `Err` | ⇒ `log::error` + `DbError`（调用方拒删） |

`bail!` 注释里的「C# 同场景为 NRE」不成立：基线 C# `GetQryChar` 无行返回 false ⇒
`DelChrSnameToLevel` 回 0 ⇒ 0 级软删，**从不 NRE**（NRE 只出现在父卡修前的 `true+null` 形态）。
本卡随代码一并更正该注释。

## 2. 改动

`del_chr_sname_to_level` 的 `Ok(None)` 由 `bail!` 改为 `Ok(QryCharLevel::Level(0))`，
其余分支（`Some` ⇒ `Level(level)`；`Err` ⇒ `DbError`）不动；调用方 `delete_chr` 的
`Level` 臂本来就按 `nLevel < delete_min_level` 决策，因此**零调用方改动**即对齐 C#。

行为影响：`characters_indexes` 有行而 `characters` 无行（幽灵索引条目）时，删角现在会
标记 `IsDeleted=1` 并回 `SM_DELCHR_SUCCESS`（`Update` 失败则回 `SM_DELCHR_FAIL`），
与 C# 一致；DB 异常（Error）仍为拒删 + FAIL（fail-closed 牙不变）。

## 3. 牙与变异

新牙 `fault_path_tests::delchr_missing_char_row_selfheals_like_oracle`
（`#[ignore]`，本机 MySQL，库 `mir2_test_hfault_dm` 自建自删）：
- 构造：`characters_indexes` 有行、`DELETE FROM characters` 删行 ⇒ Missing；
- 期望：一帧 `SM_DELCHR_SUCCESS(0)`，且 `characters_indexes.IsDeleted = 1`；
- 负例（变异）：把 `Ok(None)` 改回 `bail!` ⇒ `dispatch` 上抛、零回包 ⇒ 本牙红。

既有 fail-closed 牙 `delchr_chr_read_error_refuses_and_keeps_row`（只 DROP `characters`
⇒ storage `Err` ⇒ `DbError`）保持不变、同跑复绿，证明 Missing 与 Error 两臂互不串。

## 4. 门禁

`cargo fmt --all -- --check`；`cargo clippy --workspace --all-targets -- -D warnings`；
`cargo test --workspace`；`cargo run -p msgcodegen -- --check`；
`python -I -B tools/hygiene/docs_anchor_gate.py --prose --base 118c09048`；
MySQL 定向：`cargo test -p db-srv --lib fault_path_tests::delchr -- --ignored`。
（均为实测，结果见 patch/status 条目。）
