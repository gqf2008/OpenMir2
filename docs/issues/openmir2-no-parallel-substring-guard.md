# no_parallel 正向断言从子串匹配改为标识符边界匹配（TickRunner / set_executor）

> 状态：**实现已交，待审**（2026-12-07，openmir2-1e）。来源：walgit 线程
> `openmir2-no-parallel-substring-guard`（总监 opc-b9 派工）。
> 判据分级：**L**（测试守卫面，不改协议、不改产品代码）。
> 一句话：`crates/world-bevy/tests/no_parallel.rs` 的两处正向断言原来用 `str::contains`
> 做子串匹配，把 `TickRunner` 改名成 `TickRunnerCore`（或 `my_set_executor(`）后守卫仍绿；
> 现改为按**标识符边界**匹配，改名（含加前后缀）即红。

## 1. 现状缺口（改动前，基线 `walgit/master` `4a65bdaa4`）

`mir2-rs/crates/world-bevy/tests/no_parallel.rs` 里有两处**正向**断言（守卫 §4.2.2 硬约束①）：

1. `world_sources_are_single_threaded_ecs_only`：`joined.contains("TickRunner")`。
   子串语义下 `TickRunnerCore` / `MyTickRunner` / `TickRunnerV2` 都含 `TickRunner` ⇒ 改名后仍绿。
2. `tick_has_explicit_executor_and_rationale`：`code.contains("set_executor(")`。
   子串语义下 `my_set_executor(` / `set_executor_v2(` 都含 `set_executor(` ⇒ 改名后仍绿。

后果：tick 骨架被改名（或换成同类命名的执行器调用）时，守卫不会红，§4.2.2 的
「单线程 tick 骨架 + 显式执行器」正面判据静默失效。**已实测**（见 §4 T1：同一份改名源码，
旧守卫绿、新守卫红）。

## 2. 设计

只在测试文件内新增两个纯函数并替换两处断言：

```rust
fn is_ident_char(c: char) -> bool { c.is_alphanumeric() || c == '_' }

fn contains_ident(haystack: &str, ident: &str) -> bool   // 前后都是标识符边界才算命中
fn contains_ident_call(code: &str, ident: &str) -> bool  // 边界命中 + 紧跟 '('
```

- 边界定义：命中区间左侧最后一个字符、右侧第一个字符都不是标识符字符（字母/数字/`_`；
  与 Rust 标识符约定一致）。`tick::TickRunner::new`、`&mut TickRunner` 仍命中；
  `MyTickRunner`、`TickRunnerCore`、`pre_TickRunner` 不命中。
- `set_executor` 用调用形态判定：必须有边界且紧跟 `(`（`let f = set_executor;` 不算）。
- `EXECUTOR-RATIONALE` 是注释哨符、不是标识符，保持子串判定（注释在 `strip_comments_and_strings`
  之前用原始源码查，语义不变）。
- **不动负向扫描**（`FORBIDDEN_CODE` 的 `rayon` / `crossbeam` / `thread::spawn`）：
  负向子串只会误报、不会漏报，且本卡范围是「正向断言」。

## 3. 写集

- `mir2-rs/crates/world-bevy/tests/no_parallel.rs`：两个 helper + 两处断言替换 +
  新增牙 `positive_assertions_require_identifier_boundaries`
- 本卡

不改产品代码、不改依赖、不改白名单。

## 4. 牙（红→绿/绿→红，证据在 `E:/UserTemp/npsg-teeth/`）

| # | 变异 | 期望 | 实测 |
| --- | --- | --- | --- |
| T1-A | 把 `crates/world-bevy/src` 6 个文件里的 `TickRunner` 全部改名为 `TickRunnerCore`（机械替换，无其它改动），跑**新**守卫 | 红 | `world_sources_are_single_threaded_ecs_only` FAILED（rc=101）：`crates/world-bevy 必须用单线程 tick 骨架 TickRunner（…改名加前后缀也算缺失）`（`t1-new.log`） |
| T1-B | 同一份改名源码，换成**旧**（master）版测试文件 | 绿（证明缺口真实存在） | `1 passed`（rc=0，`t1-old.log`） |
| T2 | 把 `contains_ident` 体改成 `return haystack.contains(ident);` | 牙红 | 牙 FAILED：`改名后不得命中 TickRunner: MyTickRunner`（`t2.log`） |
| T3 | 把 `contains_ident_call` 里的边界判断删掉，只留 `code.contains("{ident}(")` | 牙红 | 牙 FAILED：`改名后不得命中 set_executor(: schedule.my_set_executor(X::new());`（`t3.log`） |

每个变异后用备份还原，`sha256sum -c before.sha` 全 OK（测试文件 + `src/tick.rs` + `src/lib.rs`；
T1 额外改名其余 4 个 src 文件也按同一替换反向还原，`grep TickRunnerCore` 归零）。
T1-A/T1-B 是同一份改名源码的 A/B，两次运行之间只替换了测试文件。

## 5. 门与自测

| 项 | 命令 | 结果 |
| --- | --- | --- |
| 守卫测试 | `cargo test -p mir2-world-bevy --test no_parallel` | `9 passed; 0 failed`（rc=0） |
| 格式 | `cargo fmt --all -- --check` | rc=0 |
| clippy（改动 crate） | `cargo clippy -p mir2-world-bevy --all-targets -- -D warnings` | rc=0 |
| 工作区全量五门 | `clippy --workspace` / `test --workspace` / msgcodegen / 锚门 / 白名单门 | **未跑**：工作区级全量需窗口，交总监合并门执行（本卡只改一个测试文件，不涉协议与产品代码） |

构建目录独立：`CARGO_TARGET_DIR=E:/UserTemp/no-parallel-guard-target`，`-j 4`。

## 6. 未跑 / 边界

- 本守卫只证明「crate 源码里仍有独立标识符 `TickRunner` 与 `set_executor(` 调用形态」，
  不证明运行期只有一个 world 在用该骨架（那由 `tests/ecs_migration.rs::tick_refuses_to_run_on_another_thread`
  运行期断言与 §4.2.2 其它判据承担）。
- 未改 `scan_parallel_code` 的负向子串匹配（见 §2）。
- 工作区全量门未跑（见 §5）。
