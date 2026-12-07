# acceptance 栈被测二进制来源门：`-ExpectBuiltFrom` / `-ExpectedSha`（起栈前 fail-closed + 起栈后进程路径复核）

> 状态：**实现已交，待审**（2026-12-07 立卡、当日实现，openmir2-1e）。来源：总监 `opc-b9` 波次4-3 派工。
> 判据分级：**L**（工具/脚本面，不改协议、不改生产服务端代码）。
> 一句话：两张 acceptance 栈脚本在起栈前核每个 Rust 件的**来源**（自报 rev / sha256 / debug|release / 路径），
> 起栈后核**活进程路径**；任何一条不满足 ⇒ 不起栈（fail-closed）。

## 1. 机制事实（目标树 `walgit/master` 上核过）

1. **Rust 件自报来源**：每个 Rust bin 的 `--version` 打印
   `rev=<40hex> dirty=<n> built_at=<timestamp>`，由 `mir2-rs/crates/build-meta` 的 build.rs 在编译期
   从 git HEAD 生成。各 bin 的 main 里 `std::hint::black_box("MIR2_BUILD_SELF_REV=1")` 是**能力标记**：
   二进制里含该常量才保证 `--version` 有 `rev=` 一行（老件没有）。
2. **既有先例**：`tools/orchestration/stamp-binaries.ps1 -Check -RequireHead` 已按同一口径做
   「期望 head 是自报 head 的**前缀**」判定，且自报是**条件性**判据（仅含能力标记才跑 `--version`；
   老件按「无自报」处理）。本卡把同一口径下沉到 acceptance 栈入口，并对「无自报」改为 fail-closed。
3. **两张栈脚本的 Rust 件清单**（C# DBSrv/LoginSrv 与 MySQL 不在此门：它们走 dotnet 戳 +
   `stamp-binaries.ps1` 口径，没有 `--version` 自报）：
   - `tools/m2-acceptance/start_rust_stack.ps1`：`game-svr` / `login-gate` / `sel-gate` / `game-gate`，
     `-ResSvr` 时追加 `res-svr`；
   - `tools/m5-acceptance/start_full_rust_stack.ps1`：`db-srv` / `login-srv` / `game-svr` /
     `login-gate` / `sel-gate` / `game-gate`。
4. **缺口**：两张脚本此前只校验 exe **存在**，不校验它是哪一版、哪次构建。同目录混入旧 exe、
   构建失败后残留件、或改完代码忘了重建，都会被静默起栈，验收结论因此可能对不上被测代码。

## 2. 设计

新增共享 helper `tools/m2-acceptance/bin_provenance.ps1`（m5 经 `Resolve-Mir2Plumb 'bin_provenance.ps1'`
复用同一份，不复制实现）：

| 函数 | 作用 |
| --- | --- |
| `Get-Mir2ProvenanceSha256` | `.NET SHA256` 算文件 sha256（小写 64hex） |
| `Get-Mir2ProvenanceProfile` | 取路径里**最近的** `debug` / `release` 目录段作为构建 profile |
| `Get-Mir2ProvenanceSelfReport` | `ProcessStartInfo` 跑 `--version`（10s 超时），正则取 `rev=… dirty=… built_at=…` |
| `Resolve-Mir2ProvenanceExpectBuiltFrom` | 校验 `-ExpectBuiltFrom` 为 7..40 位十六进制（**不**查 git：离线/无仓也能判红） |
| `Resolve-Mir2ProvenanceExpectedSha` | 解析 `-ExpectedSha`：裸 64hex = 只钉 `game-svr`；`name=<64hex>[,name=…]` 逐件钉；未知 name / 重复 / 非法值 ⇒ 用法错 |
| `Join-Mir2ProvenanceBins` | 把 `{name,exe}` 清单与 `-RustBinDir` 拼成待核清单 |
| `Test-Mir2ProvenanceFiles` | 起栈前逐件核验，输出判据行与 `RED <name> <CODE>` |
| `Test-Mir2ProvenanceProcesses` | 起栈后逐件核 `Get-Process.Path` == 计划 exe |
| `Invoke-Mir2ProvenanceCheck` | 包装：函数输出「若干行 + 尾部 bool」拆成 `lines` / `ok`，避免 bool 混进 stdout 或把判断行吞进条件 |

### 2.1 判据与错误码（文件级，起栈前）

| CODE | 触发 |
| --- | --- |
| `EXE_MISSING` | 计划路径不存在 |
| `SELF_REV_UNAVAILABLE` | `--version` 无 `rev=…` 行（老件/夹具/dummy 一律 fail-closed，不跳过） |
| `SELF_REV_INVALID` | 自报字段解析不出合法 40hex / 非负整数 |
| `PROFILE_UNKNOWN` | 路径里没有 `debug` / `release` 段 ⇒ 构建 profile 不可判 |
| `SELF_REV_MISMATCH` | 给了 `-ExpectBuiltFrom` 且自报 rev 不以它为前缀 |
| `SELF_DIRTY` | 给了 `-ExpectBuiltFrom` 且自报 `dirty != 0`（开发件用 `-AllowDirty` 显式放行，输出 `ALLOW_DIRTY …`） |
| `SHA_MISMATCH` | 给了对应 `-ExpectedSha` 且实际 sha256 不符 |

通过时每件一行
`BIN_PROVENANCE name=… path=… sha256=… size=… profile=… rev=… dirty=… built_at=…`，
末尾 `BIN_PROVENANCE_OK <件数>`。

### 2.2 判据与错误码（进程级，起栈后）

`Test-Mir2ProvenanceProcesses` 对已起进程逐件输出
`PROCESS_PATH_OK <name> <path>` / `PROCESS_PATH_MISMATCH <name> plan=… actual=…` /
`PROCESS_PATH_UNAVAILABLE <name> …`（取不到 `Path`）/ `PROCESS_GONE <name> pid=…`（起栈后立刻退出）。
任一红 ⇒ 脚本打印 `RED: 起栈后进程路径核验未通过（见上；用本脚本 -Stop 停栈后复核）` 并 exit 1；
已起进程保留在 pid 文件里，便于 `-Stop` 复核现场。

### 2.3 入口语义（两张脚本对称）

- `-ExpectBuiltFrom <7..40 hex>`：逐件前缀匹配 + `dirty==0`；不给 ⇒ **仍要求**自报可读、profile 可判、路径存在。
- `-ExpectedSha name=<64hex>[,…]`；裸 64hex = 只钉 `game-svr`（被测主件）。未知 name/重复/非法 ⇒ 用法错。
- `-AllowDirty`：开发件显式放行脏树，但 `BIN_PROVENANCE` 行照常打印 `dirty=1`，不隐藏事实。
- `-ProvenanceOnly`：只做文件级核验后退出（不起栈、不查端口、不连库、不读配置），
  rc：`0` 绿 / `1` 红 / `2` 用法错（输出含 `RED usage`）。
- 起栈路径：核验块位于**种子/状态/rng/隔离/布局解析之前**（m2 0a-prov、m5 2a-prov），
  红则 `RED: 被测二进制身份核验未通过 —— 拒绝起栈（fail-closed）`，rc 同上；
  起栈后进程路径核验在写 pid 文件之后、等端口就绪之前。

## 3. 写集

- 新增 `tools/m2-acceptance/bin_provenance.ps1`、`tools/m2-acceptance/bin_provenance_selftest.ps1`
- `tools/m2-acceptance/start_rust_stack.ps1`：4 个参数 + dot-source + `Get-StackRustBins` +
  `-ProvenanceOnly` 块 + 起栈前 0a-prov 块 + 起栈后 4c 块
- `tools/m5-acceptance/start_full_rust_stack.ps1`：同对称实现（经 `Resolve-Mir2Plumb` 复用 helper）
- `tools/hygiene/tool_selftest_gate.py`：REGISTRY 登记 `bin_provenance`
- `tools/m2-acceptance/README.md` §0b、两张脚本头部「判据/退出码」、本卡

不改协议、不改 `mir2-rs/`、不碰现网栈与 C# 件。

## 4. 证据

### 4.1 脚本自测（`bin_provenance_selftest.ps1`）

13 项：sha256("abc") 已知向量；profile debug/Release/无段；`-ExpectBuiltFrom` 合法/短/非 hex；
`-ExpectedSha` 裸/具名/未知名/非法；dummy exe ⇒ `SELF_REV_UNAVAILABLE`；进程路径正/负例
（用 `cmd.exe /c ping -n 8 127.0.0.1 >nul` 起真实进程核 `Get-Process.Path`）。
输出 `BIN_PROVENANCE_SELFTEST pass=13 fail=0`，exit 0。已登记 `tool_selftest_gate`，
`--only bin_provenance` 绿。

### 4.2 端到端场景（真实 exe，`-ProvenanceOnly`，证据在 `E:/UserTemp/accept-stack-prov-evidence/`）

基线：干净构建六件同源 `rev=784011fbb7704b971501770452db18f625ada578 dirty=0`
（`built_at=2026-12-07T14:07:57Z`）；`game-svr` sha256 记在
`accept-stack-prov-evidence/game-svr.sha256` = `016c319c812fbc16e8992fa3f69450239ee0268576ddaf34c8596b0f0df27ba3`。
场景重跑日志在 `accept-stack-prov-evidence/rerun/`（命令即下述，rc 为实际退出码）。

| 场景 | 输入 | rc | 关键输出 |
| --- | --- | --- | --- |
| s1 正例（m2 四件） | fix-good\debug + `-ExpectBuiltFrom 784011fbb` + `-ExpectedSha <game-svr sha>` | **0** | `BIN_PROVENANCE`×4（profile=debug rev=784011fbb… dirty=0）+ `BIN_PROVENANCE_OK 4` |
| s2 错 rev | 同上 + `-ExpectBuiltFrom 1234567` | **1** | `RED <件> SELF_REV_MISMATCH expect=1234567 self=784011fbb…`×4 |
| s3 错 sha | 同上 + `-ExpectedSha 000…0` | **1** | `RED game-svr SHA_MISMATCH expect=000…0 actual=016c319c…` |
| s4 dummy 件 | fix-dummy（无 debug/release 段、无自报） | **1** | 件被拒绝（`PROFILE_UNKNOWN` / `SELF_REV_UNAVAILABLE`），不跳过 |
| s5 无 profile 段 | fix-noprof | **1** | `RED <件> PROFILE_UNKNOWN …（路径无 debug/release 段）`×4 |
| s6 用法错 | `-ExpectBuiltFrom xyz` | **2** | `RED usage -ExpectBuiltFrom 必须是 7..40 位十六进制提交号（收到 'xyz'）` |
| s7 脏树 | fix-dirty\debug（`rev=784011fbb… dirty=1`）+ `-ExpectBuiltFrom` | **1** | `RED game-svr SELF_DIRTY dirty=1（钉了 -ExpectBuiltFrom 就不接受脏树构建；…-AllowDirty…）` |
| s8 显式放行脏树 | s7 + `-AllowDirty` | **0** | `ALLOW_DIRTY game-svr dirty=1（显式 -AllowDirty 放行）` + `BIN_PROVENANCE_OK 4` |
| s9 正例（m5 六件） | fix-good\debug + 同上期望 | **0** | `BIN_PROVENANCE`×6 + `BIN_PROVENANCE_OK 6` |

构建日志：`accept-stack-prov-evidence/build-*.log`；夹具：`fix-good/fix-dummy/fix-noprof/fix-dirty`。

## 5. 门与自测

| 项 | 命令 | 结果 |
| --- | --- | --- |
| 工具自测门（本卡项） | `python -I -B tools/hygiene/tool_selftest_gate.py --only bin_provenance` | GREEN（`BIN_PROVENANCE_SELFTEST pass=13 fail=0`） |
| 脚本自测 | `bin_provenance_selftest.ps1` | exit 0，pass=13 fail=0 |
| 四文件 AST 解析 | `[System.Management.Automation.Language.Parser]::ParseFile` | 四份 PARSE_OK |
| 文档锚门 | `docs_anchor_gate.py --prose --base walgit/master`（本卡与 README/脚本相关路径） | 见 §4/交件报告 |
| cargo 五门 | 不适用改动面（本卡不改 `mir2-rs/`） | 如实记为未跑，见 §6 |

## 6. 未跑 / 边界

- **未在真栈上跑起栈路径**：本批只做了 `-ProvenanceOnly` 离线核验与脚本自测；完整起栈（含
  起栈后进程路径复核）需要 acceptance 窗口，留给下次验收窗口按本卡参数实跑。
- `Test-Mir2ProvenanceProcesses` 的正/负例只在自测里用真实短命进程验证，未在六件长驻进程上实跑。
- C#（DBSrv/LoginSrv）与 MySQL 的版本身份**不在本门**：C# 用 dotnet 戳 + `stamp-binaries.ps1`。
- 环境里其它 Rust 件（`mir2-server` 等）未被两张栈脚本启动，也不在核验清单。
