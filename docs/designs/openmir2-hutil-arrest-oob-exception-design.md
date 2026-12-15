# HUtil32.ArrestStringEx 负下标越界异常 — 离线定位 + Design R1

- 卡：`openmir2-hutil-arrest-oob-exception`（card commit `8968d4ea4`；Owner 19:59「排」）
- base/master：`b09c1df1a4c73c1c5939b761b6a0d0de2772500f`；分支 `feat/openmir2-hutil-arrest-oob-exception`；worktree `.worktrees/hutil-arrest-oob`
- 作者：openmir2-f2；状态：**Design R1（只读调查 + 设计；未实现生产代码、未起栈/未占端口/未写 DB、未改 E:/OPC）**
- 依据：P0-1 R2 报告 `E:/OPC/evidence/p01-20261215/PHASE0-P01-REPORT-R2.md` sha256 `81249f0039c8854585216033e01be85b968d88c06c0d62a0135ff82ddbe24713`（§4/§5/§6：tier1000 `mem_exc_top` 末 total=**278,005**、tier2000 **356,798**，唯一类型 `System.IndexOutOfRangeException`，`other_count=0`；`internal_errors=0`、error_census 全 0、bots.err.log 0B；FirstChance 只计 Type 无栈）。下文行号均为 base `b09c1df1a` 代码树实读。

## 1. 结论摘要

1. **真正抛出点已离线核明**：`src/OpenMir2/HUtil32.cs:540` `if (sourceSpan[i - 1].ToString() == searchAfter)`。当 `source` 非空且 `findData == false` 时，循环从 `i = 0` 起步，`sourceSpan[-1]` 立即抛 `System.IndexOutOfRangeException`；被同函数 `:548-552` 的裸 `catch` 吞掉，写回 `arrestStr = ""`、`result = ""` 并返回 `""`。卡文静态候选写 `:538`，实为**循环头行**；`sourceSpan[i - 1]` 在 **`:540`**（受控复现栈已实见 `HUtil32.cs:line 540`）。
2. **BotSrv 生产窗的唯一高频调用路径是 `SM_TURN` 分支 `src/BotSrv/Player/RobotPlayer.Operate.cs:393`**（`HUtil32.ArrestStringEx(Actor.UserName, "(", ")", ref data)`）：普通 `Actor.UserName`（如 `dbotN`、`比奇国王`）不含 `(`，`findData=false`，每帧触发一次。BotSrv 只有 2 个 `ArrestStringEx` 调用点（`:40`、`:393`）；`:40` 只在无 `#` 的畸形 chunk 上触发（P0-1 `chunks_without_hash=1000/2000`、`partial_frames=2000/4000`，上界 ≤1000/≤2000 次），因此两档 **≥99.64% / ≥99.44%** 的异常（≥277,005 / ≥354,798）只能来自 `:393`；时点分布（tier1000 ≤100s 99.53%、tier2000 ≤100s 81.96%，稳态近乎 0）与 `SM_TURN` 洪峰一致。**生产窗 FirstChance 仅存类型未采栈，故生产调用栈未直接采样；行号由离线受控复现 + 源码/IL 锚定，调用点归属由 BotSrv 调用点穷举 + 计数上界推出（未核明处如实标注）。**
3. **oracle C# 等价性**：C# oracle（`src/OpenMir2` 共享库）当前可观测行为：`source` 为空/null ⇒ 早退返回 `""` 且不动 `arrestStr`；`findData=true` 正常截取；**`findData=false`（非空 source）⇒ 必然在 `i=0` 抛异常并落入 catch ⇒ 返回 `""` 且 `arrestStr = ""`（引用数据被清空）**。由于 else 循环在 `i=0` 第一轮必抛，`:541-544` 是死代码，else 分支的全部可观测效果就是「清空 `arrestStr` + 返回空串」。
4. **ref data 影响**：`SM_TURN` 处 `ref data` 被清空；其后 `:397` `string.Compare(data, MySelf.UserName) == 0` 因 `data=""` 为假（不把该 Actor 加 SlaveObject），`:414` `NameColor` 走 `str` 不受影响；**旧行为与保持等价修复后行为完全相同、无玩家可见变化**。其余 C# 调用点（GameSrv/DBSrv/LoginSrv/BotSrv 等共 141 处）只要保持同样「清空 + 返回空」语义即全部零行为变化。
5. **推荐方案（A，行为等价去异常）**：仅改 `HUtil32.cs` else 分支为 `arrestStr = string.Empty; result = string.Empty;`（删除 `i=0` 抛异常的循环；`try/catch` 保留防御），**所有输入的可观测输出/ref 副作用与当前 oracle C# 逐分支一致**，仅消除 FirstChance 异常。**不采用**「按意图修循环边界」的方案 B：它会改变无定界符输入的 `arrestStr` 是否清空及 case-insensitive index0 行为，破坏 oracle 等价并与 Rust `db-srv` 现有 `gbk::arrest` 语义分叉（见 §3）。
6. **性能影响（实测微基准）**：当前 throw+catch 路径两次实测 **8.004–8.593 µs/次**（500k 次 4.002–4.297s，单核 ≈116k–125k 次/s；修复路径 ~0.000 µs/次）。按 P0-1 频次折算（取 8.0–8.6µs）：tier1000 278,005 次 ≈ **2.2–2.4s CPU**（623s 窗 ≈0.36–0.38% 单核；ramp 峰 5,214/s ≈4.2–4.5% 单核）；tier2000 356,798 次 ≈ **2.9–3.1s CPU**（1183s 窗 ≈0.24–0.26% 单核；峰 5,886/s ≈4.7–5.1% 单核）；另每次 throw 分配异常对象（~100B 级瞬态，278k/357k 次/window，不驻留）。收益是消除 FirstChance 异常噪声/少量 CPU，不改变内存主项。

## 2. 离线定位证据（受控复现；不改生产代码）

### 2.1 源码锚（base b09c1df1a）
- `src/OpenMir2/HUtil32.cs:494-554` `ArrestStringEx(string source, string searchAfter, string arrestBefore, ref string arrestStr)`：
  - `:496-499` `IsNullOrEmpty(source)` ⇒ 返回 `""`（不触碰 `arrestStr`）。
  - `:500-501` `sourceSpan = source.AsSpan(); spanLen = sourceSpan.Length`。
  - `:506-522` `spanLen>=2` 时：`StartsWith(searchAfter)` 或 `IndexOf(searchAfter, OrdinalIgnoreCase) > 0` ⇒ 设置 `findData=true` 并切到定界符后。
  - `:523-535` `findData=true`：找 `arrestBefore`，找到则 `arrestStr=之间内容`、`result=之后剩余`；否则 `result=searchAfter+sourceSpan`。
  - `:536-546` **`else`（findData=false）**：`:538` `for (int i = 0; i < spanLen; i++)`；`:540` `if (sourceSpan[i - 1].ToString() == searchAfter)` ⇒ **i=0 时 `sourceSpan[-1]` 抛 `IndexOutOfRangeException`**；`:542` `sourceSpan.Slice(i - 1, spanLen - i + 1)`（`i>=1` 时的本意分支，实际永远到不了）。
  - `:548-552` `catch { arrestStr = string.Empty; result = string.Empty; }`；`:553` `return result;`。
- `src/BotSrv/Player/RobotPlayer.Operate.cs`（BotSrv 内仅两处调用）：
  - `:40` `ProcessPacket`：`str = HUtil32.ArrestStringEx(str, "#", "!", ref data);`（仅当 `:31` `str.IndexOf("!", OrdinalIgnoreCase) > 0` 才进循环；若 chunk 有 `!` 无 `#` ⇒ source 无 `#` ⇒ findData=false ⇒ 抛）。
  - `:369-417` `SM_TURN(10)` 分支：`:374-375` 解码/切 extra；`:387-390` 取 Actor 与 `Actor.m_sDescUserName = GetValidStr3(data, ref Actor.UserName, "\\")`；`:391` `if (Actor.UserName.IndexOf("(", StringComparison.Ordinal) != 0)`（普通名字 `IndexOf=-1` 为真）；`:393` **`HUtil32.ArrestStringEx(Actor.UserName, "(", ")", ref data)`**；`:396-397` 后续如 `data==""` 则 `Compare` 为假。
- BotSrv 工程只引用 `src/OpenMir2/OpenMir2.csproj`（`src/BotSrv/BotSrv.csproj:72`），无其它模块会调用 `ArrestStringEx`。

### 2.2 受控复现（离线，不占端口/不起栈）
- 使用 base `b09c1df1a` 同源代码：把 `src/OpenMir2` 复制到 `E:/UserTemp/hutil-repro/OpenMir2-instr`（**仅临时副本**，未动仓库/生产产物），只在 `HUtil32.cs` 的 `catch` 内加 `Console.Error.WriteLine(new StackTrace(__ex, true))` 诊断（throw 行与上下文未改，仍为 `:540`），`dotnet build -c Debug` 后由离线进程经反射调用 `OpenMir2.HUtil32.ArrestStringEx`。实测栈原文：
  ```
  ARREST_EX type=System.IndexOutOfRangeException msg=Index was outside the bounds of the array.
  ARREST_EX_STACK:
     at OpenMir2.HUtil32.ArrestStringEx(String source, String searchAfter, String arrestBefore, String& arrestStr) in E:\UserTemp\hutil-repro\OpenMir2-instr\HUtil32.cs:line 540
  ```
- 复现矩阵（旧行为；输入 → 返回 / `ref arrestStr` / FirstChance 异常）：
  | # | 场景（调用点） | source / searchAfter / arrestBefore / init | ret | ref | 异常 |
  |---|---|---|---|---|---|
  | R1 | `SM_TURN` `:393` 普通假人名 | `dbot1` / `(` / `)` / `LEFTOVER` | `""` | `""`（被清） | IndexOutOfRangeException @HUtil32.cs:540 |
  | R2 | `SM_TURN` NPC 名 | `比奇国王` / `(` / `)` / `LEFTOVER` | `""` | `""`（被清） | 同上 |
  | R3 | `ProcessPacket` 无 `#` chunk | `abc!` / `#` / `!` / `""` | `""` | `""` | 同上 |
  | R4 | 正常 `#...#!` 帧 | `#+GD/123!` / `#` / `!` / `""` | `""` | `+GD/123` | 无 |
  | R5 | 含 `(` 的 owner 名 | `Name(owner)` / `(` / `)` / `LEFTOVER` | `""` | `owner` | 无 |
  | R6 | 文档示例 | `[1234]` / `[` / `]` / `LEFTOVER` | `""` | `1234` | 无 |
  | R7 | 单字符无定界符 | `x` / `(` / `)` / `LEFTOVER` | `""` | `""` | 异常 @:540 |
  | R8 | 定界符只在 0 且大小写不匹配（`StartsWith` case-sensitive 假、`IndexOf OrdinalIgnoreCase`=0 不 >0） | `a123` / `A` / `)` / `LEFTOVER` | `""` | `""` | 异常 @:540 |
  | R9 | 有 searchAfter 无 arrestBefore | `[1234` / `[` / `]` / `LEFTOVER` | `[1234` | `LEFTOVER`（不动） | 无 |
- 同一离线测试对 **P0-1 pin 的 Release `OpenMir2.dll`**（`E:/UserFleet/p01-pin-20261215/src/src/BotSrv/bin/Release/OpenMir2.dll`，即 P0-1 pin 根内 Release 构建产物）经反射复测：R1–R3/R7/R8 同样抛 `System.IndexOutOfRangeException`、ret/ref 相同（该 Release 无行号，因为方法被优化/FirstChance 栈裁到 `ThrowHelper`；行号由同源 Debug 临时副本与源码锚证明）。
- 修复后验证（临时副本 `E:/UserTemp/hutil-repro/OpenMir2-fix`，仅把 else 块替换为方案 A 两行）：R1–R9 的 ret/ref 与上表**逐项相同**（`diff capture2-fix.out.txt capture2.out.txt` 仅 FIRSTCHANCE 行与 DLL 路径行不同），全部 FirstChance 异常消失（`FC: <none>`）。上述旧行为对照使用 P0-1 pin 的 Release `OpenMir2.dll` 实测；修复验证为同源临时 Debug 副本，尚未编译修复后的 Release/pinned 根（实现片按窗口流程另办）。

### 2.3 与 P0-1 观测计数对齐（归属论证）
- tier1000：`mem_exc_top` 末 total=278,005（`u=623,078ms`，首行 `u=5032 total=795`）；tier2000 末 total=356,798（`u=1,182,546ms`）。唯一类型 `System.IndexOutOfRangeException`，`other_count=0`；`internal_errors=0`/error_census 0/bots.err 0B ⇒ 全部被 catch 吞掉、无未处理。
- 两调用点穷举：BotSrv 仅 `Operate.cs:40`（无 `#` chunk，受 `chunks_without_hash=1000/2000` 上界约束）与 `Operate.cs:393`（SM_TURN，`Actor.UserName` 不含 `(`）。算术：tier1000 278,005 − ≤1,000 ⇒ **≥277,005 (≥99.64%)**；tier2000 356,798 − ≤2,000 ⇒ **≥354,798 (≥99.44%)** 来自 `:393`。同窗 `ident_counts` SM_TURN(10) 级别 11.39M/24.03M 条（P0-1 R2 §5）；异常集中 ramp（≤100s 最后样本占 99.53%/81.96%，in_world 满后尾部仅 1,560 / 3,969 次），与 SM_TURN 洪峰吻合。**未核明处**：P0-1 FirstChance 按设计只存 Type，未采生产调用栈；若评审要求「生产栈实锤」，需另一窗在异常率采样/受控重放进 `AppDomain.FirstChanceException` 采栈（读代码已足以排除其它调用点，但本卡不声称生产栈已采样）。

## 3. oracle C# 等价性与 ref data 影响

### 3.1 oracle C# 当前可观测契约（按代码分支穷举）
| 输入域 | 旧 oracle C#（src/OpenMir2）行为 |
|---|---|
| `source` null/空 | 返回 `""`；`arrestStr` 保持调用方传入值（不动） |
| `findData=true`（`StartsWith(searchAfter)` 或 `IndexOf(searchAfter, OrdinalIgnoreCase)>0`）且找到 `arrestBefore` | `arrestStr`=定界符间内容；返回 `arrestBefore` 之后内容 |
| `findData=true` 且未找到 `arrestBefore` | `arrestStr` 不动；返回 `searchAfter + 剩余` |
| `findData=false`（非空 source；含 `spanLen==1`、不含 `searchAfter`、或仅 index0 大小写不匹配） | 循环 i=0 访问 `sourceSpan[-1]` 抛 `IndexOutOfRangeException` → catch → `arrestStr=""`、返回 `""` |

### 3.2 对照 oracle 本尊与 Rust 侧
- **oracle C#（BotSrv 参照实现）= 本仓 `src/OpenMir2/HUtil32.cs`**（BotSrv/GameSrv 等共用的 C# 参照实现本体）；上述 else 分支行为即 oracle 现行可观测行为（「抛出但内部 catch 吞掉 → 截断为空并清 ref」）。修复不得改变任何有输出/副作用差异（行为等价优先于修 bug）。
- Rust `mir2-rs/bins/db-srv/src/gbk.rs:103-146` `arrest()` 注释已按 C# 观测行为实现：`chars.len()<2` 或找不到 `after` ⇒ `return (Vec::new(), Vec::new())`（out/rest 皆空）；即**已与旧 C# 观测行为一致**。方案 A 保持 C#↔Rust 一致；方案 B 会使 C# 与 Rust 分叉。

### 3.3 ref data（`ref arrestStr`）被清除与玩家可见后果
- `SM_TURN`（`Operate.cs:393`）：`ref data` 为上一段 decode/`GetValidStr3` 的剩余串；旧行为在 `catch` 把 `data` 清为 `""`、返回 `""` 被丢弃；后续 `:397` `Compare(data, MySelf.UserName)` 为假（不向 `SlaveObject` 加该 Actor）。玩家看到的是帧内容/NameColor 等：`NameColor` 用 `str`（`:414`），不依赖 `data`；`SM_TURN` 的 `:384` `PlayScene.SendMsg(...)` 已先执行。故旧行为下**无玩家可见变化**；方案 A 保持同一 `data=""`，逐指令一致。
- 其余 C# 调用点（共 141 处：GameSrv 地图/脚本/DB、DBSrv/LoginSrv 协议解析、BotSrv `ProcessPacket` 等）：对 findData=false 输入，旧行为均把传引用的输出变量清空并返回 `""`；方案 A 原样保持。**不清理 ref 的「意图修复」(B) 会改变这些调用点后续分支（例如残留旧值被当结果使用）——本卡不做。**
- 卡文「ref data 是否被清除」结论：**是，旧 oracle 会清空 `ref arrestStr`；方案 A 明确保留该清除语义**（不是忽略/修掉该副作用）。

## 4. 修复方案与取舍

### 方案 A（推荐；本卡设计）：可观测等价去异常
改 `src/OpenMir2/HUtil32.cs:536-546` else 分支：
```csharp
else
{
    // 旧实现 for i=0.. 在 sourceSpan[i-1] 负下标必然抛 IndexOutOfRangeException，
    // 被 catch 吞并清空 arrestStr/result；此处直接保持同一可观测结果（无异常）。
    arrestStr = string.Empty;
    result = string.Empty;
}
```
- `findData=false` 时 `result` 在 `:502` 已为 `""`；显式赋值便于阅读。保留 `try/catch`（防御，不改变语义）。删除死循环 `:538-545`。
- 可观测语义：对所有输入（含 null/空、length1、找不到定界符、index0 大小写不匹配、正常 `Name(owner)`、`[1234]`、无 arrestBefore 等）返回值与 `ref arrestStr` 与旧 oracle **逐一相同**（§2.2 实测旧/新矩阵一致）；唯一变化是不再产生 FirstChance `IndexOutOfRangeException`。

### 方案 B（不采用；仅记录以说明边界）
把循环改成意图边界（`for (int i = 0; i < spanLen; i++) if (sourceSpan[i].ToString() == searchAfter) { result = sourceSpan.Slice(i, spanLen - i).ToString(); break; }`，或 `i=1..spanLen` 配原 Slice）：
- 对无定界符输入：不再抛/清理 `arrestStr`，而是保留调用方旧值并返回 `""`（若 index0 case-insensitive 命中则返回整串）——与 oracle 现行可观测行为不同，可能改变 141 个调用点中依赖清空的逻辑；且与 Rust `gbk::arrest` 分叉。
- 结论：属「改 oracle 语义」需独立评估/独立卡；本 P1 缺陷卡以等价去异常为准，不做 B。

### 方案 C（不采用）：保持现状
维持 278k/356k 次/窗 FirstChance 异常（约 2.2–2.9s CPU/窗、异常计数噪声持续污染 telemetry）；无崩溃但不满足消除异常噪声目标。

## 5. 写集（实现阶段预期）

| 文件 | 改动 |
|---|---|
| `src/OpenMir2/HUtil32.cs` | 仅 `ArrestStringEx` else 分支替换为方案 A（删 `:538-545` 循环，写 `arrestStr = string.Empty; result = string.Empty;`）；其余行不动 |
| `TestProject1/HUtil32ArrestStringExTest.cs`（新增） | NUnit 离线测试（TestProject1 已引用 OpenMir2）：输出/ref 等价矩阵 + FirstChance 无异常断言 + 边界/大小写/空串 + 变异可达的牙（见 §6） |
| `docs/designs/openmir2-hutil-arrest-oob-exception-design.md` | 本设计文档（design R1） |

不改：Rust 代码、协议/帧、配置、DB、rules/whitelist、Envir、其它 C# 类；如评审要求将 C# oracle 新版本用于后续窗口，按窗口流程重建 C# pinned 根/戳/符号配对并重钉 pin（不在本卡 design R1 内实施）。

## 6. 红牙与离线自测（实现片交付；可复现、变异可达）

测试方式：`TestProject1` 增加 `HUtil32ArrestStringExTest`（NUnit），调用 `HUtil32.ArrestStringEx` 时注册 `AppDomain.CurrentDomain.FirstChanceException` 仅统计 `IndexOutOfRangeException`（不吞、不改变异常传播），调用后断言计数为 0（旧实现必为 1）；同时断言 ret/ref。执行：`dotnet test TestProject1/GameSrvTest.csproj --filter FullyQualifiedName~HUtil32ArrestStringEx`（或实现片确认离线可跑的等价入口；不连 DB/不占端口）。

| 牙 | 断言 | 旧实现（红） | 变异（必红） |
|---|---|---|---|
| T1 SM_TURN 普通名 | `("dbot1","(",")",ref d="LEFTOVER")` ⇒ ret `""`, d `""`, FirstChance OOB 计数 0 | OOB 计数 1 ⇒ FAIL | 恢复旧循环/负下标 ⇒ OOB 1 红；d 未清空 ⇒ d 断言红 |
| T2 NPC 中文名 | `("比奇国王","(",")",ref d="LEFTOVER")` 同上 | 同上 | 同上 |
| T3 ProcessPacket 无 # | `("abc!","#","!",ref d="")` ⇒ ret `""`, d `""`, OOB 0 | OOB 1 ⇒ FAIL | 同上 |
| T4 正常 owner 名 | `("Name(owner)","(",")",ref d="LEFTOVER")` ⇒ ret `""`, d `"owner"`, OOB 0 | PASS（无异常） | 改坏 `findData`/截取 ⇒ ret/ref 红 |
| T5 文档示例 | `("[1234]","[","]")` ⇒ ret `""`, ref `"1234"`, OOB 0 | PASS | 同上 |
| T6 缺 arrestBefore | `("[1234","[","]")` ⇒ ret `"[1234"`, ref 保持 `"LEFTOVER"`, OOB 0 | PASS | 改坏 `else` `findData=true` 分支 ⇒ 红 |
| T7 空/null source | `("",...)`/`(null,...)` ⇒ ret `""`, ref 保持原值, OOB 0 | PASS | 早退门挪动/清 ref ⇒ 红 |
| T8 单字符 | `("x","(",")")` ⇒ ret `""`, ref `""`, OOB 0 | OOB 1 ⇒ FAIL | 恢复循环 ⇒ 红 |
| T9 index0 大小写不匹配 | `("a123","A",")")` ⇒ ret `""`, ref `""`, OOB 0 | OOB 1 ⇒ FAIL | 换用 `Index` 起点或改 StartsWith ⇒ ref/ret 红 |
| T10 变异集 M1–M5 | M1 恢复 `sourceSpan[i-1]`；M2 else 中不赋 `arrestStr`；M3 移除 catch；M4 改 `findData` 分支条件；M5 改返回 `searchAfter` | M1/M2 必红（T1/T2/T8/T9）；M4/M5 必红（T4/T5/T6） | 全部由上述断言捕获 |

- 实现片须交：旧实现下 `dotnet test` 红原文（T1/T2/T3/T8/T9 FirstChance OOB=1）、方案 A 下全绿、每个变异红原文、既有 `TestProject1` 测试（至少与 HUtil32 相关）不回归。
- 离线对拍补充（可选）：同一矩阵在旧/新 OpenMir2.dll 上输出逐项 diff 应为零（除 FirstChance 计数）；实现片可用 §2.2 形式复核。

## 7. 频率与性能影响（实测）

- 微基准：`E:/UserTemp/hutil-repro/bench`（net8.0 Release，`<Reference>` 指向 P0-1 pin Release `OpenMir2.dll`；本机实测两次）：`HUtil32.ArrestStringEx("dbot1","(",")",ref d)` N=500,000 ⇒ **4002.1 ms / 4296.5 ms → 8.004 / 8.593 µs/次**（单核 ≈116k–125k 次/s）；同形无异常本地分支 0.1 ms（~0.0002 µs/次）。含预热 1000 次；结果随机器/JIT 波动，量级由异常 throw+catch 主导。
- 按 P0-1 频次外推（仅估算，不改判据）：
  - tier1000：278,005 次 × 8.0–8.6µs ≈ **2.2–2.4s CPU**（窗 623s 墙钟 ≈0.36–0.38% 单核；峰值 ~5,214 次/s ≈4.2–4.5% 单核，ramp 期）。
  - tier2000：356,798 次 × 8.0–8.6µs ≈ **2.9–3.1s CPU**（窗 1183s ≈0.24–0.26% 单核；峰值 ~5,886 次/s ≈4.7–5.1% 单核）。
  - 每次 throw 分配异常对象（~100B 级、瞬态、不驻留；两档 ~28/36 MB 累计分配，对 GC 影响很小）。
- 影响结论：**收益为消除 ramp 期 FirstChance 异常噪声（exception telemetry/dump/诊断）及 ~0.2–2.9s CPU 级开销；对 5000 内存问题无实质影响**（不改变 P0-1 R2 的 live/LOH/actor 结论）。

## 8. 验收判据（design R1 / 实现片）

- Design R1（本件）：抛出点证据（栈/行号/输入：§2.2 `HUtil32.cs:line 540` + 受控矩阵）、oracle 等价性结论（§3）、ref data 影响结论（§3.3）、方案取舍与 write-set（§4/§5）、红牙与离线自测（§6）、频率性能（§7）。
- 实现片：write-set 仅 `src/OpenMir2/HUtil32.cs` + 新测试（+ 设计文档提交）；旧实现红→新实现绿；变异可达红；`TestProject1`（或对应测试工程）离线测试通过；生产行为等价证据（V2 矩阵 diff=0/无 FirstChance）；不改变 Rust/其它 C# 分支/协议/配置/DB；评审由非作者的 1d/7c 双审。

## 9. 风险、限制与未核明项

1. **生产窗未直接采栈**：P0-1 `MIR2_BOT_MEM_EXC_TOP` 只记 Type（按设计不存 Exception/栈）。行号由 base 源 + 临时 Debug 受控复现（栈实见 `HUtil32.cs:line 540`）核明；调用点归属由 BotSrv 仅有两调用点 + `chunks_without_hash` 计数上界 + SM_TURN 时点分布论证（≥99.6%/99.4%）。若评审坚持生产栈，需另窗受控采栈；本 design 不把推断写成「已采生产栈」。
2. **行号勘误**：卡文静态候选 `HUtil32.cs:538` 是 `for` 行；`sourceSpan[i - 1]` 实际 `:540`。实现与评审以 base 树 `:540` 为准。
3. **oracle 语义 vs 意图语义**：本卡只做可观测等价去异常；若产品希望让无定界符路径不清空 `arrestStr`（方案 B 意图），会改变 141 个调用点行为且与 Rust `db-srv/gbk.rs` 当前实现分叉，需另立卡评估（不阻塞本 P1）。
4. **C# 二进制/窗口影响**：改 `OpenMir2.dll` 影响 C# GameSrv/DBSrv/LoginSrv/BotSrv；若用于后续窗口/对拍，需按窗口流程重编 C# 根、重写 build stamps、符号配对并重钉 pin；本卡 design 不涉及 Rust 二进制。
5. **性能数**：微基准为本机单线程微基准估算（8.0–8.6µs/次），真实 BotSrv 多线程/GC 环境下会波动；不将其作为硬判据，仅作量级说明。
6. **ref 清空**：旧行为 `SM_TURN` 清 `data` 对玩家不可见（§3.3）；若未来有调用点依赖不清空，必须改调用点而非本函数（本卡不做）。
