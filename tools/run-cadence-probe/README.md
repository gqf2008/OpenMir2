# T-237 A1 构造级 C# Run 节拍 spike（离线、不改 oracle 源、不占端口）

本目录是卡 `openmir2-t237-a1-harness-spike-20261224` 的 **Part A** 唯一写集（全部为新建文件）。
Part B（O3-A2 / O3-B0）**只登记跟踪、未实施**，见 `design-t237-a1-spike.md` §6。

## 安全边界

- 不修改 `src/**`、`.sln`、`Directory.Build.*`、规则或白名单等任何既有仓库文件；不进 oracle 部署包。
- 编译输出与中间文件（含 NuGet `project.assets.json`、`bin`、`obj`）通过 `outside-build.props`
  作为 `-p:DirectoryBuildPropsPath=<abs path>` 传入，**全部重定向到仓外**
  （默认 `E:\UserTemp\t237-a1-spike-out`，按 `$(MSBuildProjectName)` 分目录）。
- `build-spike.ps1` 在构建前后对 `src/` **所有文件做 SHA-256 清单汇总哈希比对**，并核对 `src/` 下
  `bin`/`obj` 目录数前后相等、`git status --porcelain -- src/` 为 0（有 `.git` 时）。
- 不启动游戏栈、不 bind socket、不占端口、不连数据库；NDJSON 输出路径带硬检查，拒绝写进
  `--repo-root`、`E:\tmp\conformance`、`E:\UserFleet\w-a-conf-20261222`、`E:\MirServer`。

## 复现命令（PowerShell 7）

```powershell
# 1. 仅构建并做 src/ 字节级卫生检查（dotnet build -m:2，输出全在仓外）
pwsh -NoProfile -ExecutionPolicy Bypass -File tools/run-cadence-probe/build-spike.ps1 -BuildRoot E:\UserTemp\t237-a1-spike-out

# 2. 单次运行（--method probe_call | dynamicmethod_call；不加 -RunTime 则用 oracle 默认 250）
pwsh -NoProfile -ExecutionPolicy Bypass -File tools/run-cadence-probe/run-spike.ps1 -Method probe_call -DurationSec 20 -Label my-probe -OutDir E:\UserTemp\t237-a1-spike-runs

# 3. 独立 NDJSON 复核（不轻信 summary，从原始行重算中位/P90 与逐行 HealthTick 精确不变量）
python -B tools/run-cadence-probe/verify_spike.py E:\UserTemp\t237-a1-spike-runs\my-probe.ndjson --profile oracle250

# 4. 一键完整矩阵（10 个场景 profile + 3 个交叉反向红检，约 3.5 分钟）
pwsh -NoProfile -ExecutionPolicy Bypass -File tools/run-cadence-probe/run-spike-matrix.ps1 -OutDir E:\UserTemp\t237-a1-spike-matrix-run -BuildRoot E:\UserTemp\t237-a1-spike-out
```

`verify_spike.py` profile 档位：`oracle250`（默认 `RunTime=250`，50/s 区间门）、`rt300`（`RunTime=300`）、
`run0_red`（`RunTime=0` 门塌缩红检，~50ms 周期 / ~40–44/s 签名）、`timer200_red`（`timer=200ms` 红检，~400ms 周期）。

## 文件说明

| 文件 | 作用 |
| --- | --- |
| `RunCadenceProbe.csproj` | net8.0 控制台工程，`ProjectReference` 引用 `src/M2Server/M2Server.csproj`（传递引用 `OpenMir2`/`SystemModule`） |
| `outside-build.props` | 通过 `DirectoryBuildPropsPath` 注入所有工程，把 `obj`/`bin`/`IntDir`/`MSBuildProjectExtensionsPath` 全部改到 `E:\UserTemp` |
| `Program.cs` | `ProbeObject`/`DynamicMethod` 两种非虚 `BaseObject.Run` 驱动、IL `call` 自检、`OverrideTrap` 虚分派反证、字段初始化、门循环、NDJSON 与摘要、PID 监听端口审计 |
| `build-spike.ps1` | 重定向构建 + `src/` 全量 SHA-256 前后清单不变证明 |
| `run-spike.ps1` | 单场景运行器（工作目录在仓外、禁 `--out` 指仓内/部署根、核进程退出与 `src/` 未触碰） |
| `run-spike-matrix.ps1` | 完整场景矩阵 + 3 个交叉红检（错档判据必须 rc=1 且失败项精确对应目标牙） |
| `verify_spike.py` | 独立只读 NDJSON 复核器（stdlib，rc=0 PASS / rc=1 牙红 / rc=2 输入损坏） |
| `design-t237-a1-spike.md` | Part A 设计与源码依据、实测分析、Part B O3 跟踪登记、正式 3×120s A1 建议规格 |
