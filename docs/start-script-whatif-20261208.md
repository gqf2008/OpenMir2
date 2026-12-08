# 起栈脚本 `-WhatIf` 静默失效的类缺陷修复（2026-12-08）

卡 `openmir2-start-script-whatif-ineffective`（L / P3）。基准 `118c09048`；分支
`card/start-script-whatif-guard`。

## 1. 事故与根因

- R attempt4（2026-12-08）T-30：操作员 `& start-attempt4.ps1 -WhatIf` 期望 dry-run，
  **整栈被真起**（START/CORE_UP/PIDFILE/MIR2_SERVER_STACK_OK，09:47 才停）。证据
  `E:/UserFleet/evidence-a4-window-20261208/70-crossdeliv-attempt4/10-run/misstart-whatif/`。
- 复测：仓库内的 `start_mir2_server.ps1 -WhatIf` **本身有效**（打印计划后 exit 0，0 进程/0 端口）。
  根因在**包装层**：窗口侧包装脚本没有 `param` 块也不转发参数——PowerShell 对不带
  `[CmdletBinding()]` 的脚本把**未绑定命名参数静默收进 `$args`**，`-WhatIf` 被吞掉后内层按实跑执行。
- 同类风险在仓库内同样存在：`start-stack-wmi.ps1` / `start-csharp.ps1` / `start-rust.ps1`
  等都有 `param` 块但无 `[CmdletBinding()]`，未知参数（含 `-WhatIf`）会被吞掉继续起栈。

## 2. 修复（两类，全部 fail-closed）

1. **未绑定参数一律拒绝**（六个起栈/包装脚本统一加同一段守卫）：
   `tools/window/start-stack-wmi.ps1`、`start-csharp.ps1`、`start-rust.ps1`、
   `tools/m2-acceptance/start_mir2_server.ps1`、`tools/release-kit/start_server.ps1`、
   `tools/botload/run_l25_slice.ps1`。
   `$args.Count > 0` ⇒ stderr 点名参数并 `exit 2`（0 进程、0 端口）。这样任何被吞掉的
   `-WhatIf`/拼错参数都变成**响亮拒绝**，不再变成「真起栈」。
2. **`-WhatIf` 正确绑定**：
   - `start-stack-wmi.ps1` 新增 `[switch]$WhatIf`：只打印 WHATIF 计划行并 `exit 0`，
     不派生 WMI、不转发 env、不等端口。
   - `start-csharp.ps1` / `start-rust.ps1`：`-WhatIf` 绑定为既有 `-Plan` 的别名
     （`[Alias('WhatIf')][switch]$Plan`）——行为与 `-Plan` 相同。
   - `start_mir2_server.ps1` / `release-kit/start_server.ps1` / `run_l25_slice.ps1`
     原本已支持 `-WhatIf`，本次只加守卫，`-WhatIf` 行为不变。

**给后续包装脚本的规则**：任何会起进程的包装脚本要么 `param(...)` 并显式转发 `-WhatIf`，
要么依赖本守卫 fail-closed；**禁止**无 `param` 块的包装脚本承接 `-WhatIf`。

## 3. 牙（selftest）

`tools/window/start-stack-wmi.ps1 -Selftest`（工具门登记项 `start_stack_wmi`）新增两条负例：

- **N4 `-WhatIf` 只核对计划**：探针脚本若被执行会立写 marker；断言 `-WhatIf` ⇒ rc=0、
  marker 不存在、给定端口无监听（进程/端口快照均为空）。旧实现（无 `-WhatIf` 绑定）
  会把 `-WhatIf` 吞进 `$args` 并按实跑派生 ⇒ marker 出现 ⇒ 本牙红。
- **N5 未知参数拒绝**：`-Frobnicate 1` ⇒ rc=2 且探针未执行（旧实现 rc=0 静默实跑 ⇒ 红）。
- 另修 P1 正例的读文件竞态（`Set-Content` 先建空文件再写值；改为等 policy 文件**非空**再读，
  否则加 N4/N5 后时序变化会假红）。

## 4. 证据（`E:/UserTemp/whatif-guard-evidence/`）

- 绿：`worktree-green-{1,2,3}.log` 三次 `GREEN (5 negative + 1 positive)` rc=0；六个脚本
  `Parser::ParseFile` 0 错误。
- 红（变异 = 去掉 param 绑定 + 守卫 + WHATIF 早退，即旧行为）：`red-mutation.log` rc=1，
  N4 `marker=True`（真派生）、N5 `rc=0`（静默实跑）⇒ 与事故形态一致；还原后逐字节一致复绿。
- 手动核对：`start-csharp.ps1 -WhatIf` / `start-rust.ps1 -WhatIf` 打印 PLAN 并 rc=0；
  六脚本加未知参数均 rc=2 并点名。

## 5. 未做 / 窗口项

- 真机窗口 RUNLOG 复核（在真实窗口里用包装脚本跑 `-WhatIf` 并核对进程/端口快照）**待排**——
  本轮 22:40–23:30 窗口由 openmir2-29 独占，本卡只做静态/离线验证。
- 窗口侧（仓库外）的历史包装脚本不改（不在本仓）；本仓规则与守卫从源头兜住同类用法。
