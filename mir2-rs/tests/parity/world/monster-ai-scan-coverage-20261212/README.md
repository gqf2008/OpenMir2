# monsterAI 全量扫描细目：覆盖对照与 golden 盲区（K11-2 注记）

- 卡：`openmir2-world-ecs-s4d3-p6b`，项 2（UNJUDGEABLE：monsterAI 全量扫描细目，`IsVisibleActive`/`ProcessRunCount` 门）
- 车道：`openmir2-b6-f1`（worktree `E:/UserTemp/wt-b6-f1`），2026-12-12；只读盘点+注记，**不改任何代码/夹具**
- 结论口径（按总监 12:1x 指示）：**world golden / 窗口层对「不可见怪跳步门」无行为牙**。
  单测层有 A2 系列牙（见证据 B），但**不得**把「有单测」冒充「扫描门在 golden 层有牙」。

## 证据 A：跳步门原文（Rust 唯一消费点）

`mir2-rs/crates/world-bevy/src/monai.rs:6605`（文件 sha256 `c3c3a669ed3bf5e7dd99328554a7672f78d0372eff17c9710b5c82c3655917a0`）：

```rust
// 6583-6609（节选，行号为原文）：
// **不可见怪跳步门**（`WorldServer.MonGen.cs:294-296/314`）：
//   if (!monster.IsVisibleActive && (monster.ProcessRunCount < Config.ProcessMonsterInterval))
//       monster.ProcessRunCount++;
//   else { /* 守卫/下属 SearchViewRange */ monster.ProcessRunCount = 0; monster.Run(); }
let (visible_active, run_count) = match access.get(id) { ... };
if !visible_active && run_count < sim.process_monster_interval {   // ← 6605
    crate::world::World::set_process_run_count_impl(sim, id, run_count + 1);
    continue;
}
crate::world::World::set_process_run_count_impl(sim, id, 0);
```

oracle 锚：`src/GameSrv/Word/WorldServer.MonGen.cs:294-296`（严格 `<` 递增）、`:314`（实际 Run 前清零）；
配置读入：`mir2-rs/bins/game-svr/src/mongen.rs:94-98`（`[Setup] ProcessMonsterInterval`，构造缺省 2）。

## 证据 B：单测层的牙（A2 系列，**不是** golden 牙）

文件同上（monai.rs）：

- `invisible_monster_runs_once_per_three_passes`（:10251，A2①）：不可见 + interval=2 ⇒ 3 个 pass 只跑 1 次，计数 1→2→0；
- `zero_interval_runs_every_pass`（:10267，A2②）：interval=0 ⇒ 每 pass 都跑（oracle 无特判，`0 < 0` 为假）；
- `visible_monster_ignores_interval_gate`（:10287，A2③）：`IsVisibleActive=true` ⇒ 不受门限；
- `monster_attack_target_gates_on_interval_and_records_attack`（:9930）：门对攻击/索敌段的端到端读数。
- 测量 harness（非判据）：`mir2-rs/bins/game-svr/src/simmonsterai_bench.rs`（`#[ignore]`、`MIR2_SIMMON_BENCH=1` 二道门；
  文件头自述「**测量 harness（不是判据）**」）——其 `IsVisibleActive` 相位去同步仿真真栈，但**不出金标、不进 window 判读**。

这些牙证明单测语义正确；它们**不覆盖** world golden 的逐行对拍，也不覆盖真机窗口。

## 证据 C：golden 为什么没有这条门（盲区说明）

world golden 的两侧驱动在夹具契约里**显式不启用怪物 AI**（原文锚，逐条可复核）：

- `mir2-rs/tests/parity/csharp/WorldGolden/Program.cs:14-15`（sha256 `bf0c50b8…`）：
  「本夹具与 parity 驱动同样**不启用怪物 AI** ⇒ 投递队列不消费（与 Rust 侧 `World::tick` + `ai_enabled=false` 逐字节一致）」；
- `mir2-rs/tests/parity/csharp/WorldGolden/Stubs.cs:135`：「本夹具与世界侧 parity 驱动一样**不启用怪物 AI / 不消费**消息」；
- `mir2-rs/tests/parity/world/monster-ai-20261013/README.md:18-19`：`World` 的 `ai_enabled` **缺省关闭**，理由写明
  「`tests/parity/world/scenarios/*.json` 的 golden 是 …」（既有口径）；
- `mir2-rs/tests/parity/world/monster-ai-host-20261013/01-oracle-anchors.txt:47`：
  「合成 golden（`tests/parity/world/scenarios/*.json`）**不含**该线程 ⇒ 本片保持 `ai_enabled` 缺省 false」。

因此 golden 的 `ent/atk/death/floor` 行里**没有任何一条**由 `ProcessRunCount` 门或 `IsVisibleActive`
门决定——把 AI 打开会改变两侧逐行输出（AI 体、索敌、视野投递），属于**夹具契约变更**，不是加几个场景能完成的。

## 未覆盖范围（明确写出）

1. world golden 层：扫描门（不可见怪跳步 / 可见怪直通 / 间隔 0 与负数）**零行覆盖**；
2. 真机窗口层：W-A/W-A2 场景没有单独驱动「不可见怪跨 pass 跳步」的帧序判据（K11-2 本身来源）；
3. 逐 actor `RunTime` 门：Rust 侧未建模（`mongen.rs::process_cert_lists` 已文档化差异）——与本门相邻的
   oracle 行为（`:280` 的 `(currentTick-RunTick)>RunTime`）不在任何 golden 里；
4. 多线程怪物处理（`ProcessMonsterMultiThreadLimit`）不在 golden 面内。

## 建议（待总监裁）

- 本项按「注记收口」处理：golden/窗口层**无行为牙**如实登记；单测 A2 系列作为语义守卫保留引用，
  不升级为窗口判据；
- 若要补 golden 牙，须先立卡做**两侧同批**的夹具契约变更（打开 AI + 固定相位），并重生成
  `world/golden/*`；本次不做（会动 golden 全量字节，且需 cargo/dotnet 双构建槽）。

## 复核命令（原文见本目录 commands.txt）

```text
grep -n "ProcessMonsterInterval" mir2-rs/crates/world-bevy/src/monai.rs
sed -n '6583,6609p' mir2-rs/crates/world-bevy/src/monai.rs
grep -n "fn invisible_monster_runs_once_per_three_passes\|fn zero_interval_runs_every_pass\|fn visible_monster_ignores_interval_gate\|fn monster_attack_target_gates_on_interval_and_records_attack" mir2-rs/crates/world-bevy/src/monai.rs
grep -n "不启用怪物 AI" mir2-rs/tests/parity/tests/common/mod.rs mir2-rs/tests/parity/csharp/WorldGolden/Program.cs
sha256sum mir2-rs/crates/world-bevy/src/monai.rs mir2-rs/tests/parity/tests/common/mod.rs mir2-rs/tests/parity/csharp/WorldGolden/Program.cs mir2-rs/bins/game-svr/src/simmonsterai_bench.rs
```
