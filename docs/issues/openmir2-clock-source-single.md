# 卡 openmir2-clock-source-single — 决策记录

波次 2-1（tier R，P0 时间基座）：时钟单源化。车道分支
`card/clock-source-single-rebase`（base `1de373f5a`），principal `openmir2-cc`，
总监 `opc-b9`。

## D1（2026-12-08）：`crates/shared` 依赖判据从「零依赖」改为「显式白名单 `["uptime_lib"]`」

- **背景**：`boot_millis_i32()` 在 Windows 上需要 `GetTickCount64()` 作为开机毫秒来源。
  最初实现给 `crates/shared` 增加了 `uptime_lib = "=0.3.2"`，触发
  `mir2-world-bevy --test no_parallel::shared_crate_has_no_dependencies_at_all` 红
  （不变量：shared 零依赖，B 线也依赖它）。
- **候选**：①裸 `extern "system" { fn GetTickCount64() -> u64; }` FFI（零依赖，但需要
  `unsafe`）；②保留 `uptime_lib` 并放宽判据；③其他依赖。
- **约束**：workspace 全局 `[workspace.lints.rust] unsafe_code = "forbid"`，`forbid` 无法在
  单个 crate 局部放开（cargo 亦不允许 `lints.workspace = true` 与覆盖并存）。
- **结论（总监裁定）**：选 ②——`uptime_lib` 保留，判据改为**显式白名单**，白名单精确等于
  `["uptime_lib"]`；其余任何依赖（含任何假依赖）仍红。理由：`uptime_lib` 是
  `GetTickCount64()` 的成熟安全封装（MIT，只读、无线程/无并行），不违背「不给 B 线引入
  并行/线程面」的初衷；裸 FFI 被 lint 禁止。
- **落地**：`crates/world-bevy/tests/no_parallel.rs`
  - `SHARED_DEP_WHITELIST = ["uptime_lib"]`；精确相等断言（多/少一条都红）。
  - 牙 `shared_dependency_whitelist_rejects_injected_fake_dependency`：合成 manifest 注入
    `fake_dep` ⇒ 必红；只含白名单项 ⇒ 绿（纯字符串，不写真实 manifest）。
- **复核**：判据变更需非作者复核（总监指派 1d / f2）。本记录随重放分支提交入库。
