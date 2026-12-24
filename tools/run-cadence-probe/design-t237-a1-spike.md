# T-237 A1 构造级 C# harness 可行性 spike 设计（Part A 实施 + Part B O3 跟踪）

- 卡：`openmir2-t237-a1-harness-spike-20261224`，卡面钉点 `e106910813d789e442e8af4b52f0a5c7e29b8318`（`card.md`）。
- 上游依据：设计件 `mir2-rs/tests/parity/m3/design-player-run-cadence-evidence-20261018.md`（`e56379b9` §3.2 A1、§7 O3 清单）与历史 R 卡 `openmir2-run-gap-player-run-quantification`（`whitelist.md` T-237，`tier=R`、`window_required=true`）。
- implementer：`openmir2-16`。分支 `card/t237-a1-harness-spike`，base `9718a523889fe1eb56953ccd6ce675c6ba5511eb`（开工前 `git ls-remote walgit refs/heads/master` 复核 = 同值，未发生前进、未 rebase）。
- 选定的唯一新目录：`tools/run-cadence-probe/`（卡面允许二选一，选第一个）。

## 1. 争议与 spike 目标

争议是玩家 `Run` 体力恢复节拍按 oracle 的 ~300ms/Run（名义 ~50/s，实测按 `floor(P/20)` 分布在 [46.3, 50]/s）还是 Rust `stamina.rs` 的 50ms 步重放（40/s，`+2/50ms`）。Part A 只做**离线可行性 spike**（P0 门）：在不改 oracle 源码、不起游戏栈、不占端口的前提下，验证构造级 C# harness 能否稳定非虚驱动 `BaseObject.Run` 基类段、避开未初始化依赖，并用牙齿反例证明门逻辑确实被驱动。

**本卡不等于 T-237 收口**：正式裁定仍需 3×120s A1 测量卡或 B1 真机静置压血窗，T-237 保持原状态与 `window_required`。

## 2. 关键源码事实核查（行号均按本分支 base `9718a523` 实测；与设计件旧基线行号差异已注明）

1. 基类入口：`src/M2Server/Actor/BaseObject.Base.cs:25` `public virtual void Run()`，是 `virtual`；`src/GameSrv/Word/WorldServer.cs:774` 逐玩家门为 `(dwCurTick - playObject.RunTick) > playObject.RunTime`（严格 `>`），`:776` 先把 `playObject.RunTick = dwCurTick` 再于 `:826` 调 `playObject.Run()`（中间还有 `!Ghost`、`LoginNoticeOk`/`RunNotice` 等派生逻辑，故 A1 非虚直调 `BaseObject.Run` 正是为了只驱动基类段）。设计件引的 `:645` 是旧基线 `b2df310f` 行号。
2. 体力/魔力点累加：`src/M2Server/Actor/BaseObject.Base.cs:39` `recoveryTick = (HUtil32.GetTickCount() - AutoRecoveryTick) / 20`，随后 `AutoRecoveryTick = GetTickCount()`，`HealthTick`/`SpellTick` 各加 `recoveryTick`。`HealthFillTime`/`SpellFillTime` 默认 300/800（`SystemShare.Config = new GameSvrConf()` 默认初始化，本机实测 meta 确认 300/800）。
3. **满血清零锯齿（设计 R4 的实测形态）**：`src/M2Server/Actor/BaseObject.Base.cs:74` `if (HealthTick >= SystemShare.Config.HealthFillTime) HealthTick = 0`（不是减 300，是直接置 0，超出的点数丢弃）。本 spike 按卡面设 `HP=MaxHP=20669`（满血），因此 `HealthTick` 每累积到 ≥300 就被清零一次，形成干净的 ~6.4s 锯齿；HP 本身恒为 20669 不增长（`hp_final=20669`、`HP gain=0`），这是卡面指定满血参数的必然结果。
4. 消息队列：`BaseObject.Run` 首段 `while (GetMessage(...)) Operate(...)`，底层 `src/M2Server/Actor/BaseObject.Message.cs:337` `MsgQueue.TryDequeue`；`MsgQueue` 在 `ActorEntity` ctor 中已 `new PriorityQueue<...>()`，新实例队列为空，`GetMessage` 立即返回 false、零副作用。
5. `BaseObject` ctor（`protected`，`src/M2Server/Actor/BaseObject.cs:371`）：
   - `RunTime = 250` 默认在 `src/M2Server/Actor/BaseObject.cs:440`；`RunTick` 初值带 `Random(1500)` 随机相位（故 spike 显式重设 `RunTick = now`）。
   - 末尾 `src/M2Server/Actor/BaseObject.cs:463` 调用 `SystemShare.ActorMgr.Add(this)`——`ActorMgr` 在 `SystemShare` 静态 ctor 已 `new ActorMgr()`，`Add` 仅 `_actorsMap.TryAdd` 内存字典写，无网络/端口副作用。
6. `M2Share` 静态 ctor 与 `SystemShare` 静态 ctor 的实际 preflight 障碍（本 spike **实测发现并已仅由测试侧初始化解决**，未改任何源码）：
   - `BaseObject` ctor 引用 `M2Share.RandomNumber` 触发 `M2Share` `.cctor`，其中 `new ScriptParsers()` 调 `LogService.Info(...)`。`src/OpenMir2/LogService.cs:8` 是公开静态字段 `public static ILogger Logger;`，裸测试进程默认 `null` 导致 `NullReferenceException`。**测试侧用公开赋值 `LogService.Logger = new Serilog.LoggerConfiguration().CreateLogger()`（无 sink、静默丢弃、零文件写）初始化即解**——纯 BCL/第三方公开 API，非源码钩子、非私有反射。
   - `SystemShare` 静态 ctor `new ServerConf(...)` 走 `ConfigFile.Load()` 读 `Encoding.GetEncoding("GB2312")`，在 .NET Core 裸进程未注册代码页提供器时抛 `ArgumentException`。**测试侧入口调用标准 BCL `Encoding.RegisterProvider(CodePagesEncodingProvider.Instance)` 即解**（与正式服启动相同）。配置缺省文件只创建在仓外 `AppContext.BaseDirectory`（`E:/UserTemp/t237-a1-spike-out/bin/RunCadenceProbe/Release/`），不写 `src/` 或任何部署根。
   - `M2Share` `.cctor` 还构造 `TCPNetChannel`：核对其 ctor 仅 `new TcpService()`（TouchSocket 容器对象）与建内存队列/事件委托，`LoadRunAddr` 只在 `!runaddr.txt` 存在时读文件，**不监听端口、不启动 socket**。
7. `VerifyTick` 30s `VerifyMapTime` 分支：`src/M2Server/Actor/BaseObject.Base.cs:228` `Envir.VerifyMapTime(...)` 前检查 `if (!DenyRefStatus)`。spike 双保险：每次过门把 `VerifyTick` 推到 `now + 600000`（未来 10 分钟）**且**设 `DenyRefStatus = true`（公开属性），彻底绕开 `Envir`。
8. 时钟事实（本机实测补充设计 §1.4 的「未实测」项）：
   - `src/OpenMir2/HUtil32.cs:40` 已有私有静态可空字段 `_tickOverride = null`，`:44` `GetTickCount()` 返回 `_tickOverride ?? Environment.TickCount`。本 spike **不触碰该字段（保持 null）**，用真实墙钟 `Environment.TickCount`。
   - `Environment.TickCount` 返回有符号 int32：本机开机约 47.2 天（>24.8551 天的 `2^31` 翻转点），`t_ms` 实测为负 int32（如约 `-215,655,515`），与 oracle `HUtil32.GetTickCount()`/`WorldServer` 的有符号 int32 减法语义完全一致（短间隔差值不受翻转影响）。
   - 本机 `Environment.TickCount` 实际量化步长约为 **15.625ms**（`delta_ms` 大量落在 265/266、281/282、296/297、312/313ms），`PeriodicTimer(50ms)` 网格间隔中位约 297ms、均值约 290–295ms。

## 3. 非虚调用方案（两种均实现并实测，不用 `MethodInfo.Invoke`）

1. **`probe_call`（方式①，卡面优先项）**：`public sealed class ProbeObject : BaseObject { public void RunBase() { base.Run(); } }`（`BaseObject` 是具体类，ctor 为 protected，见上）。预检用自写完整 IL 操作码解码器遍历 `RunBase` 方法体，对 `InlineMethod` token 用 `helper.Module.ResolveMethod` 跨程序集解析，断言存在 `OpCodes.Call`（0x28）指向 `BaseObject.Run` 且不存在指向它的 `OpCodes.Callvirt`（0x6F）——通过后才开始计时驱动。
2. **`dynamicmethod_call`（方式②，卡面优先项）**：`DynamicMethod` + `ILGenerator.Emit(OpCodes.Ldarg_0); Emit(OpCodes.Call, typeof(BaseObject).GetMethod("Run")); Emit(OpCodes.Ret)`，委托签名为 `Action<ProbeObject>`（非 `callvirt`），同样直调基类实现。
3. **`MethodInfo.Invoke` 虚分派反证（双层实证）**：
   - 本地玩具继承对：`MethodInfo.Invoke` 在派生实例上返回 `"DERIVED"`（证明 `Invoke` 对 `virtual` 方法走虚分派）；
   - **真实 oracle 方法反证**：本工程定义 `OverrideTrapObject : BaseObject` 重写 `Run()` 抛 `InvalidOperationException("VIRTUAL_OVERRIDE_TRAP_HIT")`。对其实例调用 `typeof(BaseObject).GetMethod("Run").Invoke(trap, null)` **必然捕获 `TargetInvocationException` 且内层消息为陷阱串**；而 `DynamicMethod + OpCodes.Call` 直调 `BaseObject.Run` 在同一陷阱实例上**不触发陷阱**且把 `HealthTick` 从 0 正常加上 ~50 点——从真实 `BaseObject.Run` 上证明 `OpCodes.Call` 绕过了派生重写。

## 4. 字段初始化与门驱动细节（与卡面一处差异的说明）

- 设置：`WAbil.Level=255`、`WAbil.HP=WAbil.MaxHP=20669`、`WAbil.MP=WAbil.MaxMP=15`、`HealthTick=SpellTick=0`、`AutoRecoveryTick=RunTick=now`、`Death=false`、`Master=null`、`SlaveList=new List<IMonsterActor>()`（空表，基类尾部 `SlaveList != null && SlaveList.Any()` 短路跳过）、`TargetCret/LastHiter/ExpHitter=null`、`VerifyTick` 前推、`DenyRefStatus=true`、`ShowHp=false`、`SuperMan=false`。
- **`Job=0` 在 `BaseObject` 上的适用性**：`Job` 属性在 `PlayObject`（`public PlayerJob Job`）而不在 `BaseObject`/`Ability`（`Ability` 无 `Job` 字段），且 `BaseObject.Run` 全文不读 `Job` 也不读 `WAbil.Level`（等级只被 `PlayObject.Run` 药品池段用）。因本 harness 明确驱动 `BaseObject` 基类段，`Job` 不适用、未设（`ProbeObject` 上无该成员），不影响基类段语义；`WAbil.Level` 仍按要求设为 255。
- `Race` 保持基类 ctor 默认 `Animal`（不设 `Play`），使 `HealthSpellChanged()` 既不满足 `Race == ActorRace.Play` 也不满足 `ShowHp`，不会触碰 `SendUpdateMsg` 消息队列或 `SendRefMsg` 网络引用链，零外部副作用。
- 每轮 `PeriodicTimer(timerMs)` tick：`now = Environment.TickCount`，复刻严格 `>` 门 `(now - RunTick) > RunTime`；过门时先把 `RunTick = now`（对齐 `WorldServer.cs:776` 顺序），再调非虚 `RunBase`；`VerifyTick` 同步前推。每条 timer tick 都落一行 NDJSON（含 `gated=false` 行，附录 B 全字段 + `health_reset`/`auto_recovery_before/after` 辅助字段），末尾附一行 `kind=summary` 汇总。
- **NDJSON 与源码数值口径**：`recovery_tick` 字段按附录 B 记为 `delta_ms/20`（首条过门 `delta_ms=0` 所以该行 `recovery_tick=0`，但 `HealthTick` 因首 Run 距预检初始化已过数百 ms 而实际增加 `floor((t_or-AutoRecoveryTick_before)/20)`）；`verify_spike.py` 因此**不用 `delta_ms` 近似**，而是对每条 `gated=true` 行在 `[t_ms, auto_recovery_after]` 区间搜索精确 `t_or` 验证 `HealthTick`/`SpellTick` 的「`hb+r >= FillTime ? 0 : hb+r`」精确公式（含 `health_reset` 标志一致性）以及 `gated=false` 行全部内存字段零变化、`delta_ms` 与非首过门 `t_ms` 差严格相等。实测 10 组全部 0 异常。

## 5. 实测矩阵摘要（`E:/UserTemp/t237-a1-spike-matrix-1`，10 场景全绿 + 3 交叉红检全中，rc=0）

非虚驱动用了 **两种都验证**：`probe_call`（`ProbeObject.RunBase()` 非虚 `call`）与 `dynamicmethod_call`（`DynamicMethod + OpCodes.Call`），各跑 3×20s 默认 `RunTime=250`：

| 场景 | 方式 | `RunTime` | `timer` | 时长 | `gated` 次数 | `delta_ms` 中位 / P90 (ms) | 模型恢复点速率 (/s)* | `HealthTick` 稳态清零间隔 (ms) |
|---|---|---|---|---|---|---|---|---|
| `probe_rt250_r1` | probe_call | 250 | 50 | 20s | 69 | 297 / 297 | 47.58 | 6375（序列 6343/6407） |
| `probe_rt250_r2` | probe_call | 250 | 50 | 20s | 68 | 297 / 297 | 47.72 | 6375（6406/6344） |
| `probe_rt250_r3` | probe_call | 250 | 50 | 20s | 68 | 297 / 297 | 47.51 | 6453（6406/6484） |
| `dyn_rt250_r1` | dynamicmethod_call | 250 | 50 | 20s | 68 | 297 / 312 | 47.89 | 6422（6406/6438） |
| `dyn_rt250_r2` | dynamicmethod_call | 250 | 50 | 20s | 68 | 297 / 297 | 47.45 | 6453（6406/6500） |
| `dyn_rt250_r3` | dynamicmethod_call | 250 | 50 | 20s | 68 | 297 / 303 | 47.49 | 6453（6453/6453） |
| `probe_rt300` | probe_call | 300 | 50 | 16s | 47 | 344 / 359 | 48.90 | 6406（单间隔） |
| `dyn_rt300` | dynamicmethod_call | 300 | 50 | 16s | 46 | 344 / 359 | 49.07 | 6156（单间隔） |
| `red_run0`（反例） | probe_call | 0 | 50 | 12s | 240 | 47 / 62 | 43.81 | 首清零距首 Run 6797ms |
| `red_timer200`（反例） | probe_call | 250 | 200 | 12s | 29 | 406 / 407 | 49.01 | 首清零 6000ms |

\* `model_rate_per_sec` 为相邻过门 `delta_ms` 经 `floor(d/20)` 后对窗长平均（设计 `R(P)=floor(P/20)/P` 的逐样本估计）；按 `AutoRecoveryTick` 相邻差分 `e_i` 求 `sum(floor(e_i/20))/win_s` 在 `RunTime=250` 六组为 **47.53–47.88/s**（上表与 verify 详列两种口径）。所有 10 组 `owned_listening_ports_at_end=[]`（P/Invoke `GetExtendedTcpTable` 按本进程 PID 实测 0 监听端口）、`fatal=null`、进程全部正常退出（`PROCESS_EXITED=True`）。

**为什么中位 297ms 而速率约 47.5–47.9/s 而不是整数 50/s（诚实分析，非凑数）**：
- 本机 `PeriodicTimer(50ms)` 实际平均 tick 周期约 49ms 且 `Environment.TickCount` 按 15.625ms 量化，过门间隔大量落在 **266ms（`floor(266/20)=13`）与 297ms（`floor(297/20)=14`）**，312ms 才得 `15`（20×15=300ms，而 297<300）。逐区间 `floor` 平均自然在 47.5–47.9/s，仍稳稳落在设计闭式 `P≥250ms` 的 **[46.3, 50.0]/s** 理论带内，并与 `40/s` 红检（间隔 ~50ms）拉开清晰间距。
- 直接由 oracle 自身 `HealthTick` 计数器量出的**稳态清零（等价 HP 填充阈值 300）间隔**在 6 组 `RunTime=250` 中为 **6343–6500ms**（对应 `300/6.34–6.50s ≈ 46.2–47.3/s` 的有效阈值速率，与 `floor` 锯齿口径一致），而纯 40/s 假说需 **7500ms**（`300/40`）才满 300——两者相差 **>1.0s（约 17%）**，区分度很大。
- `RunTime=300` 卡面例：理论严格 `>` 在精确 50ms 网格首过点应为 350ms。实测两次间隔 **7 个 timer tick**（`probe_rt300` 中 36 次 7 tick、11 次 6 tick；`delta_ms` 主簇在 **344ms**=22×15.625ms，少数 6 tick 因真实墙钟略超 300ms 且量化后读到 **312/313ms > 300** 提前过门），中位 **344ms**、P90 **359ms**（另见少量 359/360ms），如实记录原值不硬写死期望。同理 `RunTime=250` 六组中以 **6 tick 过门为主**（如 `probe_rt250_r1` 55 次 6 tick、14 次 5 tick——5 tick 真实墙钟约 250ms，15.625ms 量化差值取到 265/266ms 时严格 `>250` 成立而提前一 tick），解释了 297ms 主簇旁的 265/281ms 次簇。
- `RunTime=0` 红检：中位 **47ms**（15.625ms 量化下 3 个 tick ≈46.875ms 取整为 47ms）、均值 **49.95ms**（精确贴合 ~50ms 间隔），且非首次间隔中 **239/239（100%）都是隔 1 个 timer tick 下一 tick 即过门**；模型速率 **43.81/s**（部分 62ms 量化步使 `floor(62/20)=3`），充分贴近 40/s 而非 50/s 区间。

## 6. 最小牙齿与交叉红检证据（证明 harness 驱动的是门逻辑而非空转）

参数开关红检（卡面 §2.5 明确允许的「参数开关」方式，仓内源码零修改、零临时改源码副本）：

1. 红检 A `red_run0`（`--run-time 0`，即 `RunTime<=49`）：harness 本身跑出 ~50ms 间隔（中位 47ms、均值 49.95ms）；再用健康判据 `--profile oracle250` 去复核它，**rc=1（红）**，失败项精确为 `median_in_250_350 (got 47)` 与 `model_rate_in_46_50p5_band (got 43.81)`——证明「默认 RunTime=250 应落在 250–350ms / 46–50.5/s」这条牙在红例上必红，同时证明门确实被 `RunTime` 参数控制（改成 0 立刻塌缩到 ~50ms）。
2. 红检 B `red_timer200`（`--timer-ms 200`，`RunTime=250`）：首过门周期由 ~300ms 变为 ~400ms（中位 **406ms**、P90 **407ms**，对应严格 `>` 200<250 不通过、400>250 通过），用 `oracle250` 判据复核 **rc=1（红）**，失败项精确为 `median_in_250_350 (406)` 与 `p90_le_400 (407)`。
3. 反向对称红检 `healthy_rt250_vs_run0_red_profile`：拿健康 `RunTime=250` 数据去套 `run0_red`（40/s 签名）判据，**rc=1（红）**，三条 `run0_red` 判据全部失败——证明判据双向可区分，没有哪边永远 PASS 的假绿。

以上 3 条交叉红检在 `run-spike-matrix.ps1` 中被硬性断言 `rc == 1`（脚本注释明确 `expect_rc=1`），若 SURVIVED（返回 0）整个矩阵脚本会以 rc=11 失败退出。本次实测 `MATRIX_ALL_GREEN_AND_CROSS_RED_CONFIRMED`、进程退出码 **0**。

## 7. 红线符合性与编译输出重定向

- `src/**` 零字节改动、零新增 `internal`/测试钩子/时钟注入代码；所有依赖解决（无 sink Serilog Logger 公开字段、BCL `Encoding.RegisterProvider`、公开 `DenyRefStatus`/`VerifyTick` 属性、非虚 `call`）都在测试进程/测试子类内完成。**不需要 `FAIL_NEEDS_SOURCE_HOOK`**，结论为 **`SPIKE_FEASIBLE`**。
- 未改 `.sln`、`Directory.Build.*`、`whitelist.md`、规则表；未合并 master；未派生子代理；未使用 `git checkout` 还原未提交改动。
- `outside-build.props` 通过 `-p:DirectoryBuildPropsPath=` 传入所有工程，把 `BaseIntermediateOutputPath`、`MSBuildProjectExtensionsPath`、`BaseOutputPath`、`OutputPath`、`IntDir` 全部定向到 `E:\UserTemp` 下并按 `$(MSBuildProjectName)` 隔离（避免多工程共享 `obj` 冲突）。构建参数含 `-m:2` 与 `-p:UseSharedCompilation=false`（避免残留 `VBCSCompiler` 常驻编译服务）。
- `build-spike.ps1` 实测构建前后 `src/` 全部文件的 SHA-256 汇总清单哈希完全相等；交付前 `git status --porcelain -- src/` 0 行、`git status --porcelain` 除白名单新文件外 0 行（未跟踪构建目录被 `.gitignore` 忽略且从不 `git add`，仅 `git add` 明确列出的新文件）。
- 注：首次试构建时 `outside-build.props` 因注释含 `--` 触发 MSB4024 XML 语法错，那次失败 restore 在 `src/{M2Server,OpenMir2,Modules/ScriptEngine,Modules/SystemModule}/obj/` 写过默认 NuGet 中间文件（gitignored）。随后修好 props 的所有构建对 `src/` 均为 **0 文件写入、0 目录新增、SHA 清单全等**。为遵守「不删任何文件」纪律未删除那批缓存目录，并另用 `git archive` 导出**完全纯净的提交树**在仓外重跑构建与运行，证明纯净树上 `src/` 连 1 个 `bin`/`obj` 目录都不会产生（完整证据见 `verify` 记录）。全程未触碰 `E:/tmp/conformance` 或 `E:/UserFleet/w-a-conf-20261222`。

## 8. 正式 3×120s A1 测量卡的建议规格（Part A spike 之后的正式卡，非本卡交付）

1. **写集**：新建独立工具目录复用本 spike 工程（或复制演进），仍不改 `src/`；运行窗需外部负载干净（无其它 `dotnet build`/`cargo` 并发编译），并在 3 次测量期间固定进程优先级（如 `AboveNormal`）或记录负载背景。
2. **样本量**：每种非虚方式跑 **3×120s**（或 ≥500 次过门 Run，先到者外补足 120s），报告逐组及合并的 `gated` 数、`delta_ms` 中位数/P50/P90/均值、`floor(delta/20)` 分布直方图（13/14/15 各自占比）与 `HealthTick` 清零间隔序列（去掉首段非稳态相位后再算间隔中位数）。
3. **HP 初值改非满血以直接观测填充量（建议正式卡显式选择）**：本 spike 按卡面设 `HP=MaxHP=20669` 时 HP 永不满涨（靠 `HealthTick` 清零锯齿观测）；正式裁定 50/s vs 40/s 建议同时跑两组初值——(a) 卡面满血组看 `HealthTick` 清零周期，(b) `HP = MaxHP - 6000` 组看真实 `HP` 台阶（`HP += MaxHP/75+1` = +276/次）间隔：50/s 侧预期约 6.0–6.4s，40/s 侧预期约 **7.5s**（差 1.1–1.5s，且没有 50ms `RunTime` 门量化歧义）。
4. **门驱动与判据**：
   - 50/s 侧判据（非硬凑单值，按设计 `[46.3,50.0]` 闭式）：`delta_ms` 中位 ∈ [250, 350]ms、P90 ≤ 400ms；非首过门 `delta_ms` 落在 `15.625ms` 量化网格上；稳态 `HealthTick` 清零间隔中位落在 **[5.8s, 6.6s]**（排除 7.5s 的 40/s 假说）；`gated` 调用占 `timer` tick 比例 ≈ 1/6（~16.7%，与 6 个 50ms tick 一 Run 对应）。
   - 40/s 侧判据：`delta_ms` 中位 ∈ [40, 60]ms 且 `HealthTick` 清零间隔 ≈ 7.5s（或 25ms 网格下 `RunTime=50` 对应的 75ms 间隔），且必须解释为何 `WorldServer.cs:774` 严格 `>` 门被绕过（如 `RunTick -= 100` 高频动作消息）。
   - flaky/不可判：P90 > 400ms、Run 数 < 名义 80%、或 `HealthTick` 逐行公式复核出现任何 1 行异常 ⇒ 判不可判、停卡不洗绿。
5. **本 spike 附带结论供 Leader/Owner 参考（仅为 10–20s 构造级基类段证据，不替代正式 A1 或真机 B1）**：`BaseObject.Run` 基类体力段在 oracle 默认 `RunTime=250`、50ms `PeriodicTimer` 驱动下，实测 Run 周期中位 ~297ms（均值 ~290–295ms）、`HealthTick` 阈值清零周期 ~6.38–6.45s，方向明确指向 **~47–50/s（接近 50/s 名义值）而非 40/s**；40/s 只出现在 `RunTime=0` 红检塌缩下。但 Rust 线上是否处于 40/s，还取决于动作消息 `RunTick -= 100` 频率（设计 §1.2），本 spike 未模拟动作消息流，正式裁定仍建议 A1 正式窗与 B1 真机 53 帧窗互证。

## 9. Part B —— O3 裁决项登记（仅登记跟踪，未获 Owner 裁决严禁实施）

- **O3-A2**（oracle 源码面三处注入：`HUtil32.GetTickCount`、`TimerScheduledService` `PeriodicTimer` 虚拟调度、`WorldServer.cs` `ProcessPlayObjectData`/`BaseObject.Run` 探针或 `internal` 事件）：本 spike 未实施、未触碰。当前 `mir2-rs/tests/parity/whitelist.md` 无对应覆盖条目（T-2 为另一处 TCP 源码先例）。Leader 倾向暂不批准 O3-A2、优先 A1（若正式窗可行）或 B1 真机窗；本 spike 证明 A1 基类段在零源码钩子下可跑，支持「优先走不改 oracle 源码的 A1/B1」判断。
- **O3-B0**（`M3ATTSEQ`/`SERVER_STATE` 行加 `ts_ms` 字段，BotSrv/hook 工具侧）：本 spike 未实施。按 Leader 建议方向，作为工具侧字段扩展走 T-* 小卡登记评审即可，无需在本卡捆绑。
- 追踪入口：本 issue `openmir2-t237-a1-harness-spike-20261224` 保持开放或按 Leader 指示管理 Part B 后续卡；历史 R 卡 `openmir2-run-gap-player-run-quantification` 的 T-237 / `window_required` 状态不因本 L spike 卡改变。
