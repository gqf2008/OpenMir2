# D-25：Rust 怪物 AI 侧 0 哨兵门对应审计（D-24 交叉）

- 基线：`master 20178b763`（D-24 merge `2ae5a02a2` + D-25 P3 doc `20178b763`）。
- 卡：`openmir2-d25-rust-monster-tick-gates`；tier L，不开窗、不改运行时代码。
- 结论：D-24 修的 8 个 C# 谓词在 Rust 侧均有对应门，且 **8 面已与 C# 修后语义等价**（0 = 未发生/久远哨兵），无需改产品代码；本卡交付审计 + 8 条回归牙防回退。

## 1. 时钟前提（为什么 Rust 天然等价）

Rust 世界钟 = `mir2_shared::clock::unix_millis()`（i64，`mir2-rs/bins/game-svr/src/lib.rs` `unix_millis`，`world.clock_ms = origin` 见同文件 `:43734`）。它不是 int32 开机毫秒：初值 0 的 tick 字段在 Rust 里等于「1970 年」，任何 `now - 0` 都是巨大正值。因此：

- `>` 型门：`now - 0 > window` 恒真 ⇒ 等价 C# 修后的 `tick == 0 || ...`。
- `<=`/`<` 型门：`now - 0 <= window` 恒假 ⇒ 等价 C# 修后的 `tick != 0 && ...` 才拦。

C# 侧修后谓词集中在 `src/M2Server/Monster/MonsterTickGate.cs`（8 谓词，全部走 `TickGate.ElapsedBeyond/WithinInterval`）。

## 2. 八面对应表（C# 谓词行 ↔ Rust 锚行）

| # | C# 站点（修后） | Rust 锚 | 0 值语义 | 判定 |
| --- | --- | --- | --- | --- |
| 1 | `src/M2Server/Monster/MonsterObject.cs:138` `SearchThrottled`；0 值构造 `src/M2Server/Monster/Monsters/ExplosionSpider.cs:15`/`src/M2Server/Monster/Monsters/SpiderHouseMonster.cs` `SearchTick` | `mir2-rs/crates/world-bevy/src/aoi.rs` `update_monster_visible`；批量段 `mir2-rs/crates/world-bevy/src/aoi.rs` `output_aoi_system`；race116 `mir2-rs/crates/world-bevy/src/special_monster.rs` `apply_ctor_fields`；race117 `mir2-rs/crates/world-bevy/src/mongen.rs` `apply_monster_class_constants` | 0 ⇒ 不节流（首扫放行） | 等价 |
| 2 | `src/M2Server/Monster/MonsterObject.cs:374` `RoyaltyDeadlineReached` | `mir2-rs/crates/world-bevy/src/slave.rs` `check_royalty_impl` | 0 ⇒ 立刻叛变 | 等价（clock==0 一瞬除外，见 §3） |
| 3 | `src/M2Server/Monster/MonsterObject.cs:388` `SlaveTamedTimeout` | `mir2-rs/crates/world-bevy/src/slave.rs` `check_royalty_impl` | 0 ⇒ 不判死 | 等价（Rust 值域非负 ⇒ `>0`≡`!=0`） |
| 4 | `src/M2Server/Actor/BaseObject.Base.cs:114` `TargetFocusExpired` | `mir2-rs/crates/world-bevy/src/monai.rs` `target_cret_cleanup_impl` | 0 ⇒ 目标过期清除 | 等价 |
| 5 | `src/M2Server/Actor/BaseObject.Base.cs:219` `ShowHpExpired` | `mir2-rs/bins/game-svr/src/lib.rs` `drain_close_health_for` | 0 ⇒ 立即关血条 | 等价 |
| 6 | `src/M2Server/Monster/Monsters/ElfWarriorMonster.cs:137` `DigDownDue` | `mir2-rs/crates/world-bevy/src/monai.rs` `elf_warrior_run_impl` | 0 ⇒ 立即到期（缩回） | 等价 |
| 7 | `src/M2Server/Monster/Monsters/SandMobObject.cs:30` `AppearStartDue` | `mir2-rs/crates/world-bevy/src/monai.rs` `sand_mob_object_run_impl` | 0 ⇒ 立即 ComeDown | 等价 |
| 8 | `src/M2Server/Monster/Monsters/RunAway.cs:40` `RunDelayDue`（局部 `time1` 恒 0 死分支） | `mir2-rs/crates/world-bevy/src/monai.rs` `run_away_run` | 0/恒 0 ⇒ 恒放行 | 等价（unix ms 恒 >5000；等价域见 §3） |

面 1 的批量扫描门与单点门共用 `search_tick`/`search_time` 语义；回归牙只钉单点门 `update_monster_visible`，批量门在同表注明同语义、同 0 值落点。

## 3. 单向差与等价域

- 单向差①：**C# 负域 tick 值只存在于 C#**。C# 的 `MasterTick`/`MasterRoyaltyTick` 可被写成负值（负钟 + 时长），Rust 侧这些字段恒为非负 i64 unix ms。窗口对拍只比帧/计数/行为，不比原始 tick 值；不要把两侧 tick 数值直接对齐。
- 单向差②：**面 2 在 `clock_ms == 0` 的精确一瞬**。C# 修后 `tick == 0 ⇒ true`；Rust `now > 0` 在该瞬为 false。生产进程启动首毫秒不可被观测定理；回归牙只在 `clock_ms > 0` 的生产域断言，并注明该瞬不测的理由。
- 单向差③：**面 8 的 Rust 门是绝对值式 `now > 5000`，不是差值式**（照抄 oracle 的 bug 形态）。任何把 `clock_ms` 注入到 `<= 5000` 的夹具都不代表生产（unix ms 恒 >5000）。回归牙固定用生产域（如 `1_700_000_000_000`），并额外加一条说明性断言：`clock_ms <= 5000` 时不走该分支——防止后人写小钟假红或误改门。

## 4. 回归牙（8 条；每条走生产调用点，断言「调用前→调用后」）

| # | 牙名 | 调用点 | 断言 | 红法（变异后该牙单独 rc≠0） |
| --- | --- | --- | --- | --- |
| 1 | `d25_search_throttle_zero_tick_scans` | `aoi::update_monster_visible` | search_tick=0、now 生产域 ⇒ 返回 true 且 search_tick 被写成 now；对照 tick=now ⇒ 返回 false | 门内加 `if ai.search_tick == 0 { return false; }` |
| 2 | `d25_royalty_zero_deadline_mutinies` | `slave::check_royalty` | master_royalty_tick=0 ⇒ master 摘除、HP/=10、SlaveList 移除 | `if royalty_deadline != 0 && now > royalty_deadline` |
| 3 | `d25_master_tick_zero_no_death` | `slave::check_royalty` | master_tick=0 ⇒ HP 不变；master_tick=now-12h-1ms ⇒ HP=0 | 去掉 `master_tick > 0 &&` 守卫 |
| 4 | `d25_target_focus_zero_expires` | `monai` 的怪物 `base.Run` 目标清理段（`target_cret_cleanup_impl` 经生产路径） | focus=0 ⇒ TargetCret 被清；对照 focus=now ⇒ 保留 | `focus != 0 && (now - focus) > 30_000` |
| 5 | `d25_show_hp_zero_tick_closes` | `drain_close_health_for` | show_hp=true、show_hp_tick=0 ⇒ 出 1101、show_hp=false、`CharStatusEx` 的 OPENHEATH XOR 清位（`CharStatus` 重算同清）、会话镜像 `show_hp=false`；对照 tick=now ⇒ 零帧且各位置保持（`BreakOpenHealth` 不改 tick，牙里显式钉住该字段保持原值） | 门加 `show_hp_tick != 0 &&` |
| 6 | `d25_elf_dig_down_zero_due` | `elf_warrior_run`（生产 Run 链） | dig_down_tick=0、怪名尾 `1` ⇒ 产生 MakeClone 请求；对照 tick=now ⇒ 不产生 | 门加 `dig_down_tick != 0 &&` |
| 7 | `d25_sandmob_appear_zero_due` | `sand_mob_object_run` | appear_start=0、HP<MaxHP/20、visible 非空 ⇒ visible 清空且 fixed_hide_mode=true；对照 appear=now ⇒ 不清 | 门加 `appear_start != 0 &&` |
| 8 | `d25_runaway_zero_time_walks` | `monai::run_away_run` | now 生产域、有目标、HP≤半 ⇒ 走 WalkTo 分支并消费 RNG（与预期 RNG 流比对）；另断言 now<=5000 ⇒ 不进该分支（等价域说明） | 门改为「time1=0; time1 != 0 && now-time1 > 5000」 |

牙的位置：1 在 `aoi.rs` 测试模块；2/3 在 `slave.rs` 测试模块；4/6 在 `monai.rs` 的 `monai::tests`、7/8 在 `monai::mb89_tests`（复用各模块既有夹具）；5 在 `bins/game-svr/src/lib.rs` 测试模块。只改 `#[cfg(test)]` 块，不动产品代码。

## 5. 门禁与基线

- 基线（干净 master `20178b763`，未改任何文件）：`cargo fmt --all -- --check` rc=0、无输出（日志 `E:/UserFleet/evidence-d25-20261214/fmt-baseline.log`）；clippy 基线见 `clippy-baseline.log` / `clippy-baseline.rc.txt`。
- 交付门禁：`cd mir2-rs && cargo fmt --all -- --check`；`cargo clippy --workspace --all-targets -- -D warnings`；`cargo test --workspace`；仓库根 `python -I -B tools/hygiene/docs_anchor_gate.py --prose --base master`。逐条 rc 落日志，禁管道吞 rc。
- 若基线已有红：只对本次触的 4 个文件要求 clean，绝不整仓 reformat；clippy 只对新增代码零告警。
- **工具链口径（2026-12-14 实测）**：PATH 首选的 `cargo` 是 1.99 包装器，但 rustc/clippy driver 会落到 stable 1.98.1；clippy 0.1.98 对 `aoi.rs` 的 `thread_local!` 报已知假阳性 `missing_const_for_thread_local`（1.99 不报，仓库多处已有 allow 注记）。门禁必须用真 **cargo 1.99.0-gnu**（`~/.rustup/toolchains/1.99.0-x86_64-pc-windows-gnu/bin/cargo.exe`，其 rustc/clippy 均为 1.99.0）；用包装器跑出的 clippy 红不算本卡引入。

## 6. 边界

- 不开真机窗、不占端口/构建窗口。
- 不改产品语义；若任何一面实测不等价，停手只报差异，由总监裁决。
- Rust 侧无 0 哨兵改动需求（本审计结论）；未来若 Rust 时钟改为开机毫秒，本表需重审。
