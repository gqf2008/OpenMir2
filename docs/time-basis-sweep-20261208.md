# 时间基底/位宽总清扫——收口说明（卡 `openmir2-time-basis-sweep`，2026-12-08）

> 基线 `master` `118c09048`。**核实结论：本卡修复清单 D1/D2 在 master 祖先链上已实装**（由
> `openmir2-gd-ack-boot-millis` 与 `openmir2-clock-source-single` 两条前置车道落成）。本分支
> **不重复改实现**，只补卡面剩余验收：A4 落库类牙、A6 结论句、A2/A3 的证据与方案口径。

## 1. 现状核对（已实装证据）

- **前置已齐**：普查表定稿在 `docs/time-field-basis-audit-20261115.md`（§6 偏离项 D1–D7）；
  唯一时钟模块 `mir2_shared::clock::{boot_millis_i32, unix_millis}` 已合入
  （`mir2-rs/crates/shared/src/clock.rs`），whitelist 行 **T-337** 登记 login-srv 基底切换。
- **D1 `+GD`（线上帧）**：`6748e660f` 把 `+GD` 改回 oracle `Environment.TickCount`
  （开机毫秒 int32）。发射点是 `game-svr` 里 `+GD` 短包的
  `movewire::good_tick_payload(clock::good_tick_i32())` 调用（`mir2-rs/bins/game-svr/src/lib.rs`；
  高 churn 文件按锚策略只写符号）；`clock::good_tick_i32`（`mir2-rs/bins/game-svr/src/clock.rs`）
  直接委托 shared `boot_millis_i32`（同 int32 位型）。
- **D2 `account.PassFailTime`（落库 int32）**：`dcfbc0d70`（T-337，波次2-1 步骤 2）删除
  `login-srv` 的 Unix 截断 `tick_as_i32()`；现读写均为
  `mir2_shared::clock::boot_millis_i32()`——
  `mir2-rs/bins/login-srv/src/login_server.rs:431`（60s 门 `wrapping_sub`）、
  `:441`/`:446`（失败/锁定臂写 `action_tick`）；存储层
  `mir2-rs/crates/storage/src/account.rs:305`（读 i32）、`:415`/`:432`（绑列写）。
- **D3（日志前缀 UTC/本地）**：未修（`glog` 仍按 `unix_millis` 的 UTC 格式化）；普查报告
  §6 建议另开卡，总监 2026-12-08 裁定**由 f9 单开跟进卡**，本卡只登记依赖。
- **D5 `$DATETIME` 漏斗 / D6 epoch→i32 同侧截断 / D7 `MakeIndex` / N1 账户有效期列语义**：
  按普查报告处置（不修/已登记/证伪），本卡不重复。

## 2. A2 A/B 证据协议（R 窗口项，未跑）

落库类（`PassFailTime`）必须**同场景各写一次、读回对比**，而不是只比代码：

1. 同一账号夹具，C# 栈与 Rust 栈各做一次错密码登录；
2. 各自从 `mir2_test_account.account` 读回 `PassFailTime` 列值；
3. 判据：两侧读回值都落在各自 `GetTickCount`/`boot_millis_i32` 的**同量级域**（差值约为
   场景耗时，秒级），不得出现 10^9 ms 量级差；另加一臂「预置 61s 前值 ⇒ 两侧均放行（-1）」。
4. 窗口结论需回填到卡面；窗口未跑前本卡保持 R 未收口。

## 3. A3 兼容与迁移（方案，不执行）

旧库中可能存在**旧 Rust 实现**写入的 `PassFailTime`（Unix 毫秒截 u32 后转 i32）：

- 与 boot 毫秒值**不可靠区分**（2^32 回绕后区间重叠）；
- 实际影响：该账号下一次失败登录的 60s 锁窗判定可能错一次；任何更新路径（错密码、改密）
  会以新基底覆盖旧值，即「一次自愈」；
- **方案（推荐）**：容忍，不批量改库。若需主动清理，模板为
  `UPDATE account SET PassFailTime = 0 WHERE PassFailTime < -1576800000 OR PassFailTime > 1576800000`
  （boot 毫秒在本机域内 |值| ≤ 2^31），**须 Owner 授权后另行执行**；本卡不执行任何数据修改。

## 4. A4 牙（本分支新增）

`mir2-rs/bins/login-srv/tests/login.rs::pass_fail_time_uses_boot_millis_basis`（`#[ignore]`，
需本机 MySQL）：

- **写侧（基底牙）**：错密码登录后 `SELECT PassFailTime` 读回，必须落在
  `boot_millis_i32()` ±5s（`wrapping_sub` 差）；把 `action_tick` 改回旧 `tick_as_i32()`
  （Unix 截断）⇒ 差值 10^9 量级 ⇒ **必红**；
- **读侧两臂（60s 锁窗门语义）**：预置 `PassFailCount=5` 且 `PassFailTime=boot-61s` ⇒ 回
  `503/-1`（放行到错密码分支）；`PassFailTime=boot` ⇒ 回 `503/-2`（锁定）。

证据（**窗口期禁跑，收窗后回填**）：绿/变异日志放 `E:/UserTemp/time-basis-sweep-*.log`，
变异 = 在 `login_server.rs` 把写点临时改回 Unix 截断（`e8e24426` 前的 `tick_as_i32` 形态），
还原后逐字节一致复绿。

## 5. A5 whitelist 与门

- whitelist：T-337 已登记（login 基底切换）；本分支零实现改动 ⇒ **无新增 T-*/D-* 条目**。
- 门（收窗后实跑）：`cargo fmt --all -- --check`、`cargo clippy -p login-srv --all-targets -- -D warnings`、
  `cargo test -p login-srv --lib`（本分支只动 tests+docs，lib 应无变化）、
  `cargo run -p msgcodegen -- --check`（期望无 diff）、
  `python -I -B tools/hygiene/docs_anchor_gate.py --prose --base 118c09048`。

## 6. A6 结论（写入总卡）

> **移植验收除行为面外，必须有一张「基底 / 位宽 / 单位」对照表，否则这类错误只能靠事后撞上。**

## 7. 依赖与跟进

- **D3 日志前缀（UTC vs 本地，P2）**：另开跟进卡（f9 建卡），本卡登记依赖；未并入本卡。
- **D5/D6/D7/N1**：随普查报告登记处置，不属本卡实现面。
- A2 窗口项未跑 ⇒ 本卡不得在窗口证据回填前 `closed`。
