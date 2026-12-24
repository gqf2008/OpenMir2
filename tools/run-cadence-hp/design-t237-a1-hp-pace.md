# T-237 正式 A1 体力节拍裁定卡 — 预登记设计（`design`，含全部阈值闭区间与停测条件）

- 卡：`openmir2-t237-a1-hp-pace-adjudication-20261224`；implementer：`openmir2-16`；预登记双审：`openmir2-f2` + `openmir2-s6`。
- 基线/merge-base：master `5c923ba9ecd898505159c4220662e74a1b2fcc4f`；分支 `card/t237-a1-hp-pace`。
- 上游卡面与 Leader scope：`8b75940e5e3683b869e2d673b7796401beb52841` 的 `card.md` 与 `design.md`；上游 spike 设计 `tools/run-cadence-probe/design-t237-a1-spike.md` §5/§8。
- 边界声明：本卡只做**离线构造级基类段**测量工具与裁定数据，不修改 `src/` 任何字节、不触碰 `_tickOverride`（保持 null）、不改 O3-A2、不关闭历史 R 卡 `openmir2-run-gap-player-run-quantification`（T-237 主卡 `tier=R`、`window_required=true` 保持不动）。本工具代码自身建议 `tier=L`（纯离线新工具目录，不改生产 Rust/C# 逻辑）。

## 1. 写集与零写入/禁删红线

1. 写集**仅**新建 `tools/run-cadence-hp/` 下的新文件（全部 `A`，`0 M / 0 D`）：`RunCadenceHp.csproj`、`outside-build.props`、`Program.cs`、`Get-SrcManifest.ps1`、`build-hp.ps1`、`run-hp.ps1`、`run-hp-matrix.ps1`、`verify_hp.py`、`README.md`、`design-t237-a1-hp-pace.md`。
   - 已合 master 的 `tools/run-cadence-probe/` 9 文件**零改动**（代码复制到新目录演进）。
   - 不改 `.sln`、`Directory.Build.*`、`mir2-rs/`、白名单 `whitelist.md`、规则表、`src/`。
2. **源码零写入**：
   - `build-hp.ps1` 强制显式传入仓外 `BuildRoot`；若 `BuildRoot` 在 worktree 内或已存在且非空 → 拒绝 `rc=2`（不清理、不覆盖）。
   - `dotnet build -c Release -m:2 -p:UseSharedCompilation=false -p:DirectoryBuildPropsPath=<新目录>/outside-build.props -p:T237HpBuildRoot=<BuildRoot>` 把全部 `BaseIntermediateOutputPath`、`MSBuildProjectExtensionsPath`、`BaseOutputPath`、`OutputPath`、`IntDir` 定向到仓外 `BuildRoot`。
   - 构建前与构建后、以及整个运行矩阵前与矩阵后，均对 `src/` **全部文件 SHA-256 清单汇总哈希、文件数、`bin`/`obj` 目录数、git porcelain/untracked 数**做相等核对（任一不等即非零失败，且现场原样保留）。
3. **禁删与禁覆盖**（脚本与 C# 代码内均无任何删除命令）：
   - 不含 `Remove-Item`、`shutil.rmtree`、`os.remove`、`File.Delete`、`Directory.Delete`。spike `run-spike.ps1` 的 `Remove-Item $stamp` **未带入**（也不使用 stamp 文件）。
   - C# `--out` 已存在文件 → 在任何写入前拒绝 `rc=2`；正式写 NDJSON 用 `FileMode.CreateNew`（排他创建）；preflight 异常文件也用 `FileMode.CreateNew`。
   - PowerShell `OutDir`/`WorkRoot` 已存在且非空 → 拒绝 `rc=2`；`--out`/`OutDir` 在 worktree 或受保护部署根（`E:\tmp\conformance`、`E:\UserFleet\w-a-conf-20261222`、`E:\MirServer`、`E:\OPC\evidence`）内 → 拒绝 `rc=2`。
   - 所有失败与中间产物（`dotnet-build.log`、`*.preflight-error.json`、`*.stderr.log`、`load-before.json`/`load-after.json`、`run-result.json`、`matrix-results.json`）原样保留，绝不重跑洗绿覆盖。
4. 测试进程外部默认配置只可能写在其仓外 `AppContext.BaseDirectory`（`BuildRoot\bin\RunCadenceHp\Release\...`）或 `$OutDir\workdir`，全部限定在仓外本卡专用目录；不占端口、不起栈、不连 DB、不读/打印任何密码。

## 2. 两阶段执行与 CLEAN_LOAD_GO 硬锁

- **阶段 1（现在执行）**：`mode=smoke`，**每跑一次计时进程 `--duration-sec <= 20` 秒**（C# 与 PowerShell 双层硬门，超 20s `rc=2` 拒绝且不建文件）。`meta.mode="smoke"`、所有 smoke label 带 `smoke_` 前缀、汇总 `mode_label="smoke_matrix_phase1"`，绝不冒充正式 3×120s。
  - 阶段 1 交付：推分支 + issue 写 `design`（本文）与 `verify`（短烟测矩阵证据、`src/` SHA 前后全等、IL 非虚与陷阱反证、逐行公式与交叉红全中、PID TCP/UDP 监听 0）→ 请 Leader 派 `f2`+`s6` 双审。
- **阶段 2（等 Leader 明确 `CLEAN_LOAD_GO` 后才执行）**：正式 3×120s 共 **2 方式 × 2 HP 组 × 3 次 = 12 个 120s 进程**（无动作主组）。
  - 硬锁 1（C#）：`--mode formal` 必须带非空 `--clean-load-go-token`，否则 `rc=2` 拒绝且不建文件。
  - 硬锁 2（矩阵 PS）：`-IncludeFormal3x120s` 与 `-CleanLoadGoToken <token>` 必须同时给出，缺一 `rc=2`。
  - 优先级：正式模式 C# 与 PowerShell 启动器均把进程设为 `AboveNormal` 并记录开始/结束实际 `PriorityClass`。
  - 负载快照：每个正式进程前后记录 `cargo.exe`、`rustc.exe`、`MSBuild.exe` 计数与 `dotnet.exe` 构建类命令行计数（`load-before.json`/`load-after.json`）。
  - **UNCLEAN 停测条件**：任何正式组开跑前 `HeavyCompileTotal (cargo+rustc+MSBuild) > 0`、或批次运行期间出现外部重编译导致 P90/公式/门过门异常（P90>400、Run 数 <80%）、或 Leader 撤销 GO ⇒ **立即停测**（剩余组不再启动或当前批停止推进），保留全部原始 NDJSON 与结果文件，如实标 `UNCLEAN_LOAD_ABORT` / 对应 `UNDECIDABLE` 项上报 Leader 重新放行；禁止放宽阈值或洗绿重跑。正式前还须在脚本层按 `load-before.json` 确认当组无 `cargo/rustc/MSBuild` 并发编译（若 `load-before` 非零即记入 UNCLEAN 并停止后续正式组）。
- 阶段 2 可在代码评审后、干净负载放行时补齐，用**新提交 + 更新 `verify`** 回填（不覆盖首轮阶段 1 烟测证据，矩阵写全新 `WorkRoot`）。

## 3. 驱动模型、双非虚方式与预检牙齿

- 门复刻（`src/GameSrv/Word/WorldServer.cs:773-776,826`）：
  - `PeriodicTimer(timerMs)` 每 tick 取 `now = Environment.TickCount`。
  - 若 `--action-interval-ms > 0`（默认 0 关闭，仅扰动对照子组开）且 `now - lastActionInject >= actionIntervalMs`：在测试侧执行 `obj.RunTick -= 100`，记 `action_offset_ms=100`、`action_inject_count += 1`（模拟 `WorldServer.cs:1009` 动作包对 `PlayObject.RunTick` 的偏移，**不是** `BaseObject.Run` 内部行为）。
  - 严格 `>` 门：`gated = (now - run_tick_before) > obj.RunTime`；过门先 `obj.RunTick = now`（`:776` 顺序）再非虚调 `BaseObject.Run`，`VerifyTick = now + 600000`（双保险 `DenyRefStatus = true`）。
- 字段初始化：
  - 满血组 `full`：`MaxHP = HP = 20669`，`MP = MaxMP = 15`，`HealthTick = SpellTick = 0`，`AutoRecoveryTick = RunTick = now`（覆盖 ctor 的 `Random(1500)` 随机相位），`Death=false`，`Master=null`，`SlaveList=[]`，`TargetCret/LastHiter/ExpHitter=null`，`ShowHp=false`、`SuperMan=false`，`Race` 保持 ctor 默认 `Animal`（`HealthSpellChanged()` 不碰消息/网络链）。
  - 非满血组 `nonfull`：`MaxHP = 20669`，`HP = 20669 - 6000 = 14669`，其余同满血组。`WAbil.Level=255` 照设（`Job` 不在 `BaseObject` 上，与 spike 相同说明）。
  - `RunTime` 默认取基类 ctor 的 `250`（`--run-time` 参数仅供参数开关红检覆盖为 0 等，不改源码）。
- 非虚调用两种方式：
  1. `probe_call`：`ProbeObject : BaseObject` 的 `RunBase() => base.Run()`。IL 解码器遍历真实 IL 字节流，用 `Module.ResolveMethod` 跨程序集解析 token，断言存在指向 `BaseObject.Run` 的 `OpCodes.Call`（0x28）且**不存在**指向它的 `OpCodes.Callvirt`（0x6F）。
     - **IL 解码器负控**：同工程另写 `VirtualControlMethod(ProbeObject o) => o.Run();`（故意 `callvirt`），预检要求同一解码器判它 `FoundCallvirt=true` 且 `Pass=false`（`meta.il_decoder_catches_callvirt_mutation=true`），否则预检 `rc=21` 拒绝起跑——防止解码器形同虚设。
  2. `dynamicmethod_call`：`DynamicMethod` 经唯一发射函数 `BuildNonVirtualDynamicMethod` 依次发 `Ldarg_0`、`OpCodes.Call BaseObject.Run`、`Ret`；同时记录发射轨迹并断言有 `Call BaseObject::Run` 且无 `Callvirt BaseObject::Run`，再由下述真实陷阱实例行为实证。
- `MethodInfo.Invoke` 陷阱反证（真实 oracle 类型 `OverrideTrapObject : ProbeObject` 重写 `Run()` 抛 `VIRTUAL_OVERRIDE_TRAP_HIT`）：
  - `BaseObject.Run` 的 `MethodInfo.Invoke(trap)` 必须捕获 `TargetInvocationException` 且内层消息恰为 `VIRTUAL_OVERRIDE_TRAP_HIT`（证明 `Invoke` 虚分派）。
  - 同一个 `OverrideTrapObject` 上分别调用 `probe_call` 非虚委托与 `dynamicmethod_call` 非虚委托：均**不得触发陷阱异常**，且设置 `AutoRecoveryTick = now - 1000` 后 `HealthTick` 正常累加（断言 `40 <= HealthTick <= 300`），证明两种非虚方式都绕过了派生重写直跑基类段。
  - 本地玩具继承对 `MethodInfo.Invoke` 返回 `"DERIVED"` 作辅助证明。
- 时钟事实：只用 `Environment.TickCount` 真实墙钟；预检测 `|HUtil32.GetTickCount() - Environment.TickCount| <= 50ms` 确认 `_tickOverride` 处于默认 null（未注入时钟钩子）。本机为 int32 负 TickCount（开机 >24.85 天），oracle 有符号 int32 减法语义一致，链式差值用非负短间隔计算。

## 4. 逐行精确公式复核（1 行异常即 UNDECIDABLE，rc=1）

NDJSON 每 timer tick 落 1 行（含全部 `gated=false` 行），末尾 1 行 `kind=summary`、首行 `kind=meta`。复核器 `verify_hp.py` **不信任 summary 汇总值**，直接从逐行重算并对所有行断言下列不变量：

1. **门与 `RunTick` 链式精确**：
   - 每行 `gated == ((t_ms - run_tick_before) > run_time)`（严格 `>` 门本身被核对，改成 `>=` 或漏过门立即被抓）。
   - `run_tick_after == (gated ? t_ms : run_tick_before)`（`WorldServer.cs:776` 赋值核对）。
   - `run_tick_before == prev_run_tick_after - action_offset_ms`（首行比 `meta.initial_run_tick - action_offset_ms`）；`action_offset_ms ∈ {0, 100}` 且 `action_inject_count` 每行恰增 `action_offset_ms/100`（已核 `BaseObject.Run` 内部从不写 `RunTick`，`src/M2Server/Actor/BaseObject*.cs` 仅 ctor 写初值）。
2. **非过门行零副作用**：`gated=false` 行 `HealthTick`、`SpellTick`、`HP`、`MP`、`AutoRecoveryTick` 前后全等，`health_reset=false`。
3. **过门行体力/生命精确公式**（`src/M2Server/Actor/BaseObject.Base.cs:38-80`）：
   - 时钟区间：`ab = auto_recovery_before <= t_ms <= aa = auto_recovery_after`（行 39 时钟读 `t1` 位于读 `t_ms` 之后、行 40 第二次 `GetTickCount()` 读 `t2` 之前，`t2` 写回 `AutoRecoveryTick`）。
   - `AutoRecoveryTick` 链式：本过门行 `ab` 必须等于**上一过门行**的 `aa`（任何漏记的 `Run` 调用都会破坏此链）。
   - `rec = (t1 - ab) // 20`（非负，C# `/20` 与整除一致）。数学上 `t1 ∈ [t_ms, aa]` 等价整数区间 `rec ∈ [(t_ms-ab)//20, (aa-ab)//20]`，对该整数区间逐值存在性搜索精确 `rec`：
     * `HealthTick`：`sum_h = hb + rec`；`exp_h = (sum_h >= hft ? 0 : sum_h)`（`hft = SystemShare.Config.HealthFillTime = 300`，源码行 74–76 **置 0 非减 300**）；且 `health_reset == (exp_h != sum_h)`。
     * `SpellTick`：同理对 `sft = SpellFillTime`（默认 800）核 `sa`。
     * `HP`：`n18 = max_hp // 75 + 1`（`20669 // 75 + 1 = 275 + 1 = 276`）；`exp_hp = (hp_b < max_hp && sum_h >= hft) ? min(hp_b + n18, max_hp) : hp_b`（C# `(hp+n18) < MaxHP` 分支与 `min` 等价）；要求 `ha == exp_h`、`sa == exp_s`、`hp_after == exp_hp` **同时成立**。
   - HP 连续性：`hp_after[i] == hp_before[i+1]`，首行 `hp_before[0] == meta.initial_hp`；`hp_gain == hp_after - hp_before`；非满血组任何非封顶 HP 增量必须恰为 `+276`。
   - `delta_ms` 与非首过门 `t_ms` 差严格相等（首过门为 0）；`t_ms` 单调不减；summary 的 `tick_count`/`gated_count`/`health_reset_count`/`hp_step_count` 与行重算一致；summary median 与重算误差 ≤1ms。
   - **任一异常计数 > 0 → 对应 check 失败且 `verdict="UNDECIDABLE"`、`rc=1`**。

## 5. 预登记全部阈值闭区间（不得事后改阈值）

记号：所有闭区间 `[a, b]` 均含端点（`a <= x <= b`）。`delta_ms` 中位数/P90 取**非首次过门**的相邻过门 `t_ms` 差（与 spike `verify_spike.py` 口径一致，按行重算）。

### 5.1 50/s 侧健康判据（oracle `RunTime=250` 严格 `>` 门）

| Profile | 适用组 | 预登记判据（全部合取） |
|---|---|---|
| `oracle250_full` | 满血组 `HP=MaxHP=20669` | ① 公共完整性/公式/0 端口检查全过（§4 全部不变量 + `fatal=null` + IL/陷阱预检标志为真 + 本 PID TCP 监听 `[]` 且 UDP 绑定端点 `[]` + timer tick 数 ≥ 预期 80% + `hp_initial == max_hp`）；② `delta_ms` 中位 ∈ **`[250, 350]` ms**；③ `delta_ms` P90 ≤ **`400` ms**；④ `gated` 数 ≥ `0.80 × (duration_sec×1000/RunTime)`（20s 时 ≥64 次；120s 时 ≥384 次）；⑤ 稳态 `HealthTick` 清零间隔中位 ∈ **`[5800, 6600]` ms**（=`[5.8s, 6.6s]`）；⑥ 正式模式额外要求稳态间隔样本数 ≥ `10`。 |
| `oracle250_nonfull` | 非满血组 `HP=MaxHP-6000=14669` | ① 同上公共检查 + `hp_initial == 14669`；② `delta_ms` 中位 ∈ **`[250, 350]` ms**；③ P90 ≤ **`400` ms**；④ `gated` 数 ≥ 名义 80%；⑤ 稳态 HP `+276` 台阶间隔中位 ∈ **`[5800, 6600]` ms**（中心 **6.2s**）；⑥ 所有非封顶 HP 增量恰为 `+276` 且至少 1 次；⑦ 正式模式稳态间隔样本数 ≥ `10`。 |

**稳态定义（预登记）**：
- `HealthTick` 清零时刻序列 `t_1 < t_2 < ...` 的相邻间隔为 `I = [t_2-t_1, ...]`；当 `|I| >= 2` 时丢弃首个间隔 `I_1`（去首段相位）取其余序列中位数，`|I| == 1` 时用单值并如实报告样本数 `n=1`。正式要求稳态间隔数 `>=10`（120s 预期 ~17–18 个间隔，裕量充足）。
- HP 台阶时刻只取 `hp_gain == 276` 的行（排除理论封顶步），相邻时刻差按同一去首段规则取中位。

**为什么非满血 `+276` 步进间隔与满血 `HealthTick` 清零间隔同带 `[5.8, 6.6]s`（而非拍脑袋另设窄带）**：
- oracle 源码同一 `if (!Death)` 块内：`HealthTick` 先加 `recoveryTick`（`:41`），若 `HP < MaxHP && HealthTick >= HealthFillTime` 则 `HP += 276`（`:44–55`），随后 `if (HealthTick >= HealthFillTime) HealthTick = 0`（`:74–76`）。因此**只要 HP 未满血，每次 HP `+276` 台阶与一次 `HealthTick` 清零发生在同一次 `Run`、同一条件 `HealthTick_before + rec >= 300` 上，物理间隔序列完全相同**。
- 6.0–6.4s 的中心为 **6.2s**；`[5800, 6600]` 的中点恰为 `(5800+6600)/2 = 6200ms = 6.2s`（对称 ±400ms，完整包含 6.0–6.4s 核心带）。
- spike 6 组实测稳态清零间隔 **6343–6500ms**（中位簇 6.34–6.45s），在 `[5800, 6600]` 内有充足上下裕量（下 543ms、上 100–257ms 以上）；spike 推导的 `floor(P/20)` 速率约 47.5/s（对应阈值速率约 47/s）换算 `300 / 47 ≈ 6.38s` 亦落在带内。
- **非满血 6000 缺口在 120s 内不会封顶**：每次 `+276`，填满 6000 需 `ceil(6000/276) = 22` 步（21 步仅回 5796 HP）；按 ~6.4s/步，第 21 步在 ~134s、第 22 步封顶在 ~141s，均 **>120s**。故 120s 内约 18–19 个纯 `+276` 台阶、永不触发 `MaxHP` 封顶截断（20s 短烟测预期 2–3 个台阶，仅够观测机制与复核公式，不据其短样本中位数做正式裁定）。

### 5.2 40/s 侧判据与门绕过解释

| Profile | 适用组 | 预登记判据 |
|---|---|---|
| `hp40_full` | 满血组 | 公共检查全过 + `hp40_full_interval_or_delta_signature`：`(delta_ms 中位 ∈ [40, 60] ms)` **或** `(稳态 HealthTick 清零间隔中位 ∈ [6700, 8200] ms 且样本≥1)` + `hp40_bypass_explained`（见下）。 |
| `hp40_nonfull` | 非满血组 | 公共检查全过 + `hp40_nonfull_interval_or_delta_signature`：`(delta_ms 中位 ∈ [40, 60] ms)` **或** `(稳态 HP +276 台阶间隔中位 ∈ [6700, 8200] ms 且样本≥1)` + `hp40_bypass_explained`。 |

- `hp40_bypass_explained`（满足其一）：`run_time < 50`（如 `RunTime=0` 红例直接拆掉 `WorldServer.cs:774` 的 `>250ms` 严格门，下一 timer tick 即过门）**或** `meta.action_simulation == true`（动作 `RunTick -= 100` 偏移使 `now - RunTick` 提前 +100ms 触发严格 `>`，解释见 meta `action_simulation_note` 与本文 §3）**或** 预置非空 `bypass_note`（正式若主张绕过需随数据写明机制）。`run_time=250` 且无动作模拟的健康数据 `hp40_bypass_explained` 必为假。
- **`[6700, 8200]` 区间依据**：下界 6700ms 既给理论 7.5s 充足覆盖，又兼容本机 15.625ms 量化下 `RunTime=0`（`timer=50ms`）实测首清零 ~6.8s 的真实形态（spike `red_run0` 首清零 6797ms、模型速率 43.81/s 对应 `300/43.81 ≈ 6.85s`，因 46.875ms 主格 `floor(/20)=2` 而 62.5ms 偶发格 `floor=3` 拉高均值速率）；上界 8200ms 覆盖 7.5s 名义值 ±9% 与负载抖动，但不包含 50/s 侧 ~6.4s 稳态区。离散性判别由 `delta_ms` 中位 `[40,60]` 支路与区间支路 `或` 连接（卡面 §5 原文即为「或」），非满血健康数据两支路均不命中。

### 5.3 非满血 40/s 与 50/s 闭区间不重叠证明（重点核对项）

1. 非满血 50/s 台阶闭区间 **`S50 = [5800, 6600]` ms**；非满血 40/s 台阶闭区间 **`S40 = [6700, 8200]` ms**：
   - 交集：`max(5800, 6700) = 6700 > min(6600, 8200) = 6600` ⇒ **`S50 ∩ S40 = ∅`（数学上不重叠）**。
   - 最小间距：`6700 − 6600 = 100 ms`（两闭集之间存在宽 **100ms** 的空隙 `(6600, 6700)`，空隙内任何数值不属于任一闭区间）。
2. 名义代表值间距：
   - 50/s 中心 **6200 ms**（6.2s）到 40/s 名义 **7500 ms**（7.5s）相距 **`1300 ms`**；40/s 名义点 7500ms 高于 50/s 上界 `6600` **900ms**，且在 40/s 下界 `6700` 之内 **800ms**（位于 40/s 带内部而非擦边）。
   - 实测锚点：50/s 稳态簇 **~6.4s**（离 40/s 下界 6700 尚差 300ms 以上，离 50/s 上界 6600 余 200ms）；40/s `RunTime=0` 主簇 **~6.85–7.5s**（在 S40 内、在 S50 外，且 `delta_ms` 中位 ~47ms ∈ `[40,60]` 独立支路亦强烈区分）。
3. 满血侧同理：`[5800, 6600]`（50/s 清零带）与 `[6700, 8200]`（40/s 清零带）亦不相交。
4. 机器强制防重叠：`verify_hp.py` 每次运行先跑 `find_band_overlaps` 比对全部 50s 带与 40s 带，若有人日后改带造成重叠，立即令 `threshold_bands_nonoverlap` 失败、`verdict="UNDECIDABLE"`、`rc=1`（`--selftest` 已注入重叠带实证此牙变红）；同时 `--selftest` 实证健康非满血数据套 `hp40_nonfull` 必 `rc=1`、健康满血套 `hp40_full` 必 `rc=1`。

### 5.4 动作流扰动对照子组（单独成节，绝不混入主判据）

- 参数：`--action-interval-ms 2000`（每 2s 在测试侧把 `RunTick -= 100` 一次，其余门参数 `RunTime=250`、`timer=50ms` 不变），跑 `probe_call` 与 `dynamicmethod_call` 非满血短烟测（阶段 1 各 14s；正式阶段若 Leader 要求可加做对应时长对照）。
- 该子组 NDJSON 的 `meta.action_simulation = true` 并写明「测试侧复刻 `WorldServer.cs:1009`、非 `BaseObject.Run` 内行为」。
- 矩阵把它的结果写入**独立文件 `action-disturbance-report.json`** 和 `matrix-results.json` 的**独立字段 `action_disturbance_results`**，并在控制台以 `ACTION_DISTURBANCE_SECTION` 单独打印；主判据组结果只统计无动作 4 组，**从不合并动作组中位数**。它同样受 §4 逐行精确公式复核（含 `action_offset_ms` 链式不变量），仅把公式/链式正确性作为硬门，不把它的间隔阈值混入 50/s vs 40/s 主判据。

## 6. 正反交叉红检与参数拒绝守卫（硬断言 `expect_rc=1`）

矩阵脚本对下列 7 条交叉红使用**未加任何放宽开关的正式 profile** 复核，硬断言 `rc == 1`（注意 `rc=2` 输入错误、`rc=0` SURVIVED 或 `failed_checks` 未命中指定判别项均判矩阵失败 `exit 11/12`）：

| # | 数据文件（smoke） | 套用判据 profile | `expect_rc` | 必含的 `failed_checks` 判别项（至少命中其一） |
|---|---|---|---|---|
| 1 | `smoke_red_run0_full`（`RunTime=0` 满血） | `oracle250_full` | **1** | `median_in_250_350` |
| 2 | `smoke_red_timer200_full`（`timer=200ms` 满血） | `oracle250_full` | **1** | `median_in_250_350` 或 `p90_le_400` |
| 3 | `smoke_red_run0_nonfull`（`RunTime=0` 非满血） | `oracle250_nonfull` | **1** | `median_in_250_350` |
| 4 | `smoke_probe_full_main`（健康满血） | `hp40_full` | **1** | `hp40_full_interval_or_delta_signature` |
| 5 | `smoke_probe_nonfull_main`（健康非满血） | `hp40_nonfull` | **1** | `hp40_nonfull_interval_or_delta_signature` |
| 6 | `smoke_dyn_nonfull_main`（健康非满血 dyn 方式） | `hp40_nonfull` | **1** | `hp40_nonfull_interval_or_delta_signature` |
| 7 | `smoke_dyn_full_main`（健康满血 dyn 方式） | `hp40_full` | **1** | `hp40_full_interval_or_delta_signature` |

- 注：第 2 条 `timer200` 因 P90 ~406 > 400，JSON `verdict` 按 §7 规则为 `UNDECIDABLE`（`rc` 仍为 **1**）——卡面 §5 明确把 `P90 > 400ms` 列为 UNDECIDABLE，§6 硬断言 `expect_rc=1`；两者在本设计中由「`rc=1` + JSON `verdict` 区分 FAIL/UNDECIDABLE」同时满足，交叉红检查的是退出码与 `failed_checks` 判别项、且显式允许 `verdict` 为 FAIL 或 UNDECIDABLE（绝不为 PASS）。
- 第 5、6 条即卡面「非满血 40/s 阈值带判据交叉核对非满血健康数据不得误判为 40/s」：健康非满血 `delta_ms` 中位 ~297ms 不在 `[40,60]`、`+276` 台阶中位 ~6.4s 不在 `[6700,8200]`、且 `run_time=250` 无动作使 `hp40_bypass_explained=false`，三重独立理由必红。
- 此外矩阵起跑前先实测 5 个参数守卫（任一不过 `exit 13`）：
  1. C# `--help` → `rc=0`；
  2. 预先存在的非空 `--out` 文件（哨兵文本）→ `rc=2` 且哨兵 SHA-256 前后不变；
  3. `--mode smoke --duration-sec 21` → `rc=2` 且目标 NDJSON **未被创建**；
  4. `--mode formal` 不带 `--clean-load-go-token` → `rc=2` 且目标 NDJSON **未被创建**；
  5. `--out` 指向 worktree 内路径 → `rc=2` 且仓库内该文件 **不存在**。
- `verify_hp.py --selftest`（纯内存、零落盘）另以确定性 oracle 仿真独立验证：50/s 仿真组过 `oracle250_full`/`oracle250_nonfull`、40/s 精确 25ms 门仿真组产生 **7500ms** 台阶中位并过 `hp40_full`/`hp40_nonfull`、正反交叉 `rc=1`、单行 `HealthTick` 篡改 → `UNDECIDABLE`、非过门行篡改、`RunTick` 链篡改、UDP 端口泄漏与人为带重叠注入 `UNDECIDABLE` 全部被牙抓住。

## 7. UNDECIDABLE / FAIL / UNCLEAN 判定与 500 次过门说明

- 进程退出码（唯一权威）：
  - `verify_hp.py`：`0` 全过；`1` 未全过（stdout JSON `verdict ∈ {"PASS","FAIL","UNDECIDABLE"}` 区分性质，`failed_checks` 给出精确失败项与实测值）；`2` NDJSON 结构损坏/参数用法错误。
  - `run-hp-matrix.ps1`：全部硬门过（5 守卫 + 全部 smoke 进程 `rc=0` + 全部 smoke 组 `smoke_integrity` `rc=0` + 7 交叉红 `expect_rc=1` 全中且命中判别项 + `src/` SHA 前后全等）→ 打印 `HP_PACE_SMOKE_MATRIX_ALL_GREEN_AND_CROSS_RED_CONFIRMED` 并 `exit 0`；交叉红 SURVIVED 等 → 非零（`12`/`13` 或构建失败码）退出，原档全留。
- **阶段 1 短烟测与正式判据的关系**：20s 短烟测只承担「构建、`src/` 零写入、IL 非虚、陷阱反证、逐行精确公式、双方式双 HP 组机制、参数守卫与 7 条交叉红全中」的硬验证（用 `smoke_integrity` 把关，每组 ≤20s）。短烟测数据同时用 `oracle250_full`/`oracle250_nonfull` 做**观察性试算**并在结果 JSON 记 `formal_profile_rc_on_smoke_observational`，如实披露中位/P90/间隔实测值——因为 20s 内稳态间隔样本只有 1–2 个且当前机器有 f1 在途 cargo 负载，短窗试算不作为正式 50/s/40/s 裁定（正式裁定只在 `CLEAN_LOAD_GO` 后的 3×120s 上进行）。
- **UNDECIDABLE（`verdict="UNDECIDABLE"`，`rc=1`）触发条件（正式预登记）**：任一逐行精确公式异常；`P90 > 400ms`；`oracle250_*` 组总 `gated` 数 `< 80%` 名义值；阈值带重叠（预登记带已数学证明不相交，且机器每次复核）。出现即停测披露，不洗绿、不改阈值。
- **FAIL（`verdict="FAIL"`，`rc=1`）触发条件**：完整性/公式检查全过，但正式组某条预登记阈值（`delta_ms` 中位带、`+276` 步/清零稳态中位带、非满血步长 `276` 精确、正式稳态间隔样本 ≥10 等）不在带内。如实判 FAIL 停测披露。
- **正式 3×120s 的 Run 数口径与「≥500」算术说明（诚实披露供双审/Leader 裁决）**：
  - 卡面 §4 写「不足 120s 前过门次数须 ≥500 的名义下限按 §8.2 核对；总名义 Run 数 < 80% 直接判 UNDECIDABLE」。
  - 算术事实：`WorldServer.cs:774` 严格 `>` `RunTime=250` 且过门即 `RunTick = now` 时，无动作 `RunTick` 偏移下相邻两次过门间隔**严格 > 250ms**，故 120s 内过门次数理论上 **严格 < `120000/250 = 480` 次**（50ms 网格上典型为每 6 tick=300ms 一次即 ~400 次，5 tick 恰 250ms 因严格 `>` 不成立，仅真实 tick 漂移使差值 >250ms 时偶发 5 tick——spike 实测 20s 过门 68–69 次，折算 120s 约 408–414 次）。因此在无动作、严格 `>250ms` 下 120s 达到 **500 次**需要平均间隔 **<240ms**，与严格 `>250ms` 数学矛盾（只有动作 `RunTick -= 100` 偏移使门提前打开才可能突破 480）。
  - 本设计预登记：`oracle250_*` 的硬 UNDECIDABLE Run 数门采用卡面明确的「总名义 Run 数 < 80%」（`0.80 × (duration_sec×1000/RunTime)`，120s 对应 **≥384** 次，与 spike 实测 ~408–414 次留有合理裕量），同时在结果中完整报告 `recomputed_gated_count` 与 `gated_ratio_of_nominal`，并在正式 `verify` 中单独列出实测 `gated_count` 是否达到 500，供 f2/s6/Leader 对该算术张力作明确裁定，不隐瞒也不暗改数字。

## 8. 判级与 T-237 边界

- 本卡只新增 `tools/run-cadence-hp/` 离线测量工具，不改 Rust/C# 生产代码、不改协议/规则/白名单 → 建议本工具合并判级 **`tier: L`**（由双审 reviewer 独立判级）。
- **T-237 主卡 `openmir2-run-gap-player-run-quantification` 保持 `tier=R`、`window_required: true` 不收口、不关闭**。即使阶段 2 正式 A1 数据支持某一侧，也须由双审与 Leader 依 `docs/AGENTS.project.md` 裁定 A1 + B1 真机 53 帧窗互证是否足以关闭主卡，绝不借本卡合并自动关闭 R 卡。
