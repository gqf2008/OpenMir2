# HUtil32.ArrestStringEx 实现回执（Verify）

- 卡：`openmir2-hutil-arrest-oob-exception`；Design R1 双审通过：7c record `0a994d45e33776031701e0243fc73fc655fc06a9`（approve，评审件 sha256 `cd34ca5a66d33494b63ed081773fd8ffcdebe22b8d8a8935700679924cc99b69`）、1d record `05b7e507cc5677eb97dfbe17b371e169d11378ce`（approve，评审件 sha256 `a7857baec721aa80266a8f7e5baed6f4c5c467f168ad4fe796d4895879428011`）。
- base：`b09c1df1a4c73c1c5939b761b6a0d0de2772500f`；分支 `feat/openmir2-hutil-arrest-oob-exception`（worktree `.worktrees/hutil-arrest-oob`）
- 实现提交：`7efc03cc7bec3906dcef6eb1b7c64e18ebae3938`
- 约束遵守：未推 master、未改 E:/OPC、未起栈、未占端口、未写 DB；离线测试/构建/变异仅在本 worktree 与 `E:/UserTemp/hutil-impl/` 临时日志/副本中进行。

## 1. 改动文件清单与 diff（仅 HUtil32.cs else 块 + 新测试）

`git show --stat 7efc03cc7`：
```
 TestProject1/HUtil32ArrestStringExTest.cs | 106 ++++++++++++++++++++++++++++++
 src/OpenMir2/HUtil32.cs                   |  12 ++--
 2 files changed, 110 insertions(+), 8 deletions(-)
```
`git diff HEAD~1 -- src/OpenMir2/HUtil32.cs`（完整 diff 原文）：
```
diff --git a/src/OpenMir2/HUtil32.cs b/src/OpenMir2/HUtil32.cs
index b51872d4e..9a221abff 100644
--- a/src/OpenMir2/HUtil32.cs
+++ b/src/OpenMir2/HUtil32.cs
@@ -535,14 +535,10 @@ namespace OpenMir2
                 }
                 else
                 {
-                    for (int i = 0; i < spanLen; i++)
-                    {
-                        if (sourceSpan[i - 1].ToString() == searchAfter)
-                        {
-                            result = sourceSpan.Slice(i - 1, spanLen - i + 1).ToString();
-                            break;
-                        }
-                    }
+                    // 旧实现 for i=0.. 在 sourceSpan[i - 1] 负下标必然抛 IndexOutOfRangeException，
+                    // 被 catch 吞并清空 arrestStr/result；此处直接保持同一可观测结果（无异常）。
+                    arrestStr = string.Empty;
+                    result = string.Empty;
                 }
             }
             catch
```
- 新增 `TestProject1/HUtil32ArrestStringExTest.cs`（NUnit，`[TestFixture] [NonParallelizable]`，T1–T11；FirstChance handler 仅计 `IndexOutOfRangeException`，调用前后增量，`try/finally` 注销）。
- `try/catch` 保留（T11 的 `searchAfter=null` 异常源仍由 catch 吞掉返回 `""`、清空 ref）。
- 未用变量/警告检查：`dotnet build src/OpenMir2/OpenMir2.csproj -c Release --no-restore` → `已成功生成。 6 个警告 0 个错误`；6 个警告均为既有文件（`Base/SystemEnvironment.cs:179`、`Otp/TotpOptions.cs:39/45/55`、`Packets/ClientPackets/Ability.cs:110/115`），**`HUtil32.cs` 0 warning**；`for` 删除后 `sourceSpan`/`spanLen`/`result`/`findData` 仍被其它分支使用，无未用局部变量。
- 调用点口径：`grep -rn --include='*.cs' "ArrestStringEx(" src | wc -l` = **143** 行；减去自身声明 `src/OpenMir2/HUtil32.cs:494` 与文档注释示例 `:487`（2 行）⇒ **141 个调用点**；BotSrv 内 2 处：`src/BotSrv/Player/RobotPlayer.Operate.cs:40`、`:393`。

## 2. 旧实现红（base b09c1df1a + 新测试；`red.txt`）

命令：`dotnet test TestProject1/GameSrvTest.csproj --filter "FullyQualifiedName~HUtil32ArrestStringExTest" --logger "console;verbosity=normal"`（RC=1）
输出摘要原文：
```
  失败 T1_SmTurnPlainName_NoOob_ClearsRef [16 ms]
  失败 T10_NoDelimiter_NoOob_ClearsRef [< 1 ms]
  已通过 T11_NullSearchAfter_ExceptionIsCaught_ReturnsEmpty_ClearsRef [< 1 ms]
  失败 T2_SmTurnChineseName_NoOob_ClearsRef [< 1 ms]
  失败 T3_ProcessPacketNoHash_NoOob_ClearsRef [< 1 ms]
  已通过 T4_WithParen_ReturnsEmptyAndExtractsOwner [< 1 ms]
  已通过 T5_BracketExample_ExtractsInner [< 1 ms]
  已通过 T6_StartsDelimiterNoArrestBefore_ReturnsSearchAfterPlusSpan [< 1 ms]
  已通过 T7_EmptyOrNullSource_ReturnsEmpty_KeepsRef [< 1 ms]
  失败 T8_SingleChar_NoOob_ClearsRef [< 1 ms]
  失败 T9_Index0CaseMismatch_NoOob_ClearsRef [< 1 ms]
测试总数: 11
     通过数: 5
     失败数: 6
```
失败断言均同形（FirstChance 增量 1，旧负下标循环所致）：
```
     不得产生 FirstChance IndexOutOfRangeException
Assert.That(result.OobDelta, Is.EqualTo(0))
  Expected: 0
  But was:  1
```
（T4/T5/T6/T7 旧实现亦通过；T11 旧实现走 catch 通过，作为异常源守卫用于杀 M3'。）

## 3. 方案 A 实现绿（`green.txt`，RC=0）

命令同 §2（实现提交 7efc03cc7）：
```
  已通过 T1_SmTurnPlainName_NoOob_ClearsRef [5 ms]
  已通过 T10_NoDelimiter_NoOob_ClearsRef [< 1 ms]
  已通过 T11_NullSearchAfter_ExceptionIsCaught_ReturnsEmpty_ClearsRef [< 1 ms]
  已通过 T2_SmTurnChineseName_NoOob_ClearsRef [< 1 ms]
  已通过 T3_ProcessPacketNoHash_NoOob_ClearsRef [< 1 ms]
  已通过 T4_WithParen_ReturnsEmptyAndExtractsOwner [< 1 ms]
  已通过 T5_BracketExample_ExtractsInner [< 1 ms]
  已通过 T6_StartsDelimiterNoArrestBefore_ReturnsSearchAfterPlusSpan [< 1 ms]
  已通过 T7_EmptyOrNullSource_ReturnsEmpty_KeepsRef [< 1 ms]
  已通过 T8_SingleChar_NoOob_ClearsRef [< 1 ms]
  已通过 T9_Index0CaseMismatch_NoOob_ClearsRef [< 1 ms]
测试总数: 11
     通过数: 11
```
既有 HUtil32 相关测试回归（`related.txt`，RC=0）：`GateUtf8BodyLengthTest|MonsterTickGateTest|TickGateTest|HUtil32ArrestStringExTest` → 测试总数 28 / 通过 28 / 失败 0。

## 4. 变异测试（实际运行输出原文；每个变异须 KILLED）

- 变异点：在固定 HUtil32.cs 上逐个注入（`E:/UserTemp/hutil-impl/mut_M*.cs`），每个变异跑同一 `--filter FullyQualifiedName~HUtil32ArrestStringExTest`，记录 RC 与失败测试后恢复固定版本。
- **原 Design R1 的 M3（移除 catch）在方案 A 下为等价变异**（else 已不抛，T1–T10 同结果）**已取消**；按 7c/opc P2 改为 **M3'（删除 try/catch）并用 T11 异常源测试杀死**（`searchAfter=null` 时 `StartsWith(null)` 抛 `ArgumentNullException`，旧 catch 吞掉返 `""`/清 ref；去 catch 后异常逃逸）。另补 **M6（null 提前返回 guard）** 由 T11 杀死。

| 变异 | 注入内容 | 结果 | 杀死测试（实际失败清单） |
|---|---|---|---|
| M1 恢复负下标循环 | else 恢复原 `for` + `sourceSpan[i - 1]` | **KILLED** RC=1 | T1, T2, T3, T8, T9, T10（OobDelta 0→1） |
| M2 else 漏清 arrestStr | else 仅 `result = string.Empty;` | **KILLED** RC=1 | T1, T2, T8, T9, T10（Ref 应 "" 实 "LEFTOVER"） |
| M3' 去 catch | 删除 `try/catch`（保留方案 A else） | **KILLED** RC=1 | **T11**（ArgumentNullException 逃逸） |
| M4 改 findData 条件 | `if (spanLen < 0 && source.StartsWith(searchAfter))` | **KILLED** RC=1 | T5, T6 |
| M5 else 返回 searchAfter | else `result = searchAfter;` | **KILLED** RC=1 | T1, T2, T3, T8, T9, T10 |
| M6 提前 null guard | `if (searchAfter == null) return string.Empty;` | **KILLED** RC=1 | **T11**（ref 未清） |

实际输出摘要原文（`mut-M*.txt`）：
```
M1: RC=1; 失败 T1/T2/T3/T8/T9/T10; Assert.That(result.OobDelta, Is.EqualTo(0)) Expected: 0 But was: 1; 测试总数: 11 通过数: 5 失败数: 6
M2: RC=1; 失败 T1/T2/T8/T9/T10; Assert.That(result.RefValue, Is.EqualTo(expectedRef)) Expected: <string.Empty> But was: "LEFTOVER"; 测试总数: 11 通过数: 6 失败数: 5
M3': RC=1; 失败 T11_NullSearchAfter_ExceptionIsCaught_ReturnsEmpty_ClearsRef [6 ms]
   System.ArgumentNullException : Value cannot be null. (Parameter 'value')
     at System.ArgumentNullException.Throw(String paramName)
   测试总数: 11 通过数: 10 失败数: 1
M4: RC=1; 失败 T5_BracketExample_ExtractsInner (Expected: "1234" But was: <string.Empty>); T6_StartsDelimiterNoArrestBefore_ReturnsSearchAfterPlusSpan (Expected: "[1234" But was: <string.Empty>; Expected: "LEFTOVER" But was: <string.Empty>); 测试总数: 11 通过数: 9 失败数: 2
M5: RC=1; 失败 T1/T2/T3/T8/T9/T10; Assert.That(result.Ret, Is.EqualTo(expectedRet)) Expected: <string.Empty> But was: "("/"#"/"A"; 测试总数: 11 通过数: 5 失败数: 6
M6: RC=1; 失败 T11_NullSearchAfter_ExceptionIsCaught_ReturnsEmpty_ClearsRef [12 ms]; Assert.That(result.RefValue, Is.EqualTo(expectedRef)) Expected: <string.Empty> But was: "LEFTOVER"; 测试总数: 11 通过数: 10 失败数: 1
```
- 结论：M1/M2/M3'/M4/M5/M6 全部 **KILLED**（非等价、可复现）；无 surviving 变异；原 M3 等价变异已取消并记录。执行完成后已恢复固定版本，`git diff --stat` 仅 `src/OpenMir2/HUtil32.cs | 12 ++----` 与新增测试（已入 7efc03cc7）。

## 5. 旧/新矩阵 diff 原文（`matrix-diff.txt`）

对照：旧 = P0-1 pin Release `OpenMir2.dll`（`capture2.out.txt`）；新 = 同源临时 Debug 副本方案 A（`capture2-fix.out.txt`，R1–R9 九组用例）；`diff` 输出原文（RC=1）：
```
1c1
< DLL=E:/UserFleet/p01-pin-20261215/src/src/BotSrv/bin/Release/OpenMir2.dll
---
> DLL=E:/UserTemp/hutil-repro/OpenMir2-fix/bin/Debug/net8.0/OpenMir2.dll
3,4c3
<   FIRSTCHANCE: System.IndexOutOfRangeException | Index was outside the bounds of the array.
<        at Internal.Runtime.CompilerHelpers.ThrowHelpers.ThrowIndexOutOfRangeException()
---
>   FIRSTCHANCE: <none>
6,7c5
<   FIRSTCHANCE: System.IndexOutOfRangeException | Index was outside the bounds of the array.
<        at Internal.Runtime.CompilerHelpers.ThrowHelpers.ThrowIndexOutOfRangeException()
---
>   FIRSTCHANCE: <none>
9,10c7
<   FIRSTCHANCE: System.IndexOutOfRangeException | Index was outside the bounds of the array.
<        at Internal.Runtime.CompilerHelpers.ThrowHelpers.ThrowIndexOutOfRangeException()
---
>   FIRSTCHANCE: <none>
18,19c15
<   FIRSTCHANCE: System.IndexOutOfRangeException | Index was outside the bounds of the array.
<        at Internal.Runtime.CompilerHelpers.ThrowHelpers.ThrowIndexOutOfRangeException()
---
>   FIRSTCHANCE: <none>
21,22c17
<   FIRSTCHANCE: System.IndexOutOfRangeException | Index was outside the bounds of the array.
<        at Internal.Runtime.CompilerHelpers.ThrowHelpers.ThrowIndexOutOfRangeException()
---
>   FIRSTCHANCE: <none>
```
- 所有 `CASE=... ret=[...] ref=[...] invokeErr=[]` 行**零差异**（仅 DLL 路径行与 5 处 FIRSTCHANCE 由 IndexOutOfRangeException 变 `<none>`）；R4/R5/R6/R9 原本无异常行为亦逐项一致。注：旧为 Release、新为 Debug 临时副本，ret/ref 等价性一致；实现提交的 Release 构建已通过（§1），尚未重编 pinned C# 根（窗口侧按案重钉，不在本卡执行）。

## 6. 复现命令与日志位置

- 红：`dotnet test TestProject1/GameSrvTest.csproj --filter "FullyQualifiedName~HUtil32ArrestStringExTest" --logger "console;verbosity=normal"` → `E:/UserTemp/hutil-impl/red.txt`（base 源码 + 新测试，RC=1）
- 绿：同命令（实现 7efc03cc7）→ `E:/UserTemp/hutil-impl/green.txt`（RC=0，11/11）
- 相关回归：`--filter "FullyQualifiedName~GateUtf8BodyLengthTest|FullyQualifiedName~MonsterTickGateTest|FullyQualifiedName~TickGateTest|FullyQualifiedName~HUtil32ArrestStringExTest"` → `related.txt`（28/28）
- 构建：`dotnet build src/OpenMir2/OpenMir2.csproj -c Release --no-restore` → `openmir2-build.txt`（0 error；HUtil32.cs 0 warning）
- 变异：`E:/UserTemp/hutil-impl/mut-M{1,2,3p,4,5,6}.txt`、`mut_M{1,2,3p,4,5,6}.cs`；固定版备份 `HUtil32.fixed.cs`
- 矩阵 diff：`E:/UserTemp/hutil-impl/matrix-diff.txt`（§5）
- P2/P3 对照：P2 已换 M3' + T11 + M6 并更新「全部变异必红」回执（§4）；P3 已用前后增量 + try/finally 注销（测试文件 Invoke）、矩阵 diff 入回执（§5）、141 口径（§1）、删循环后无未用变量/无 HUtil32.cs 新 warning（§1）。

## 7. 已知限制/后续

1. 本轮未重编 C# pinned 根/窗口二进制（按 opc：实现合并后在案，窗口侧重钉 pin）；真机/窗口复验除外。
2. 生产 FirstChance 未采栈的原始限制仍如 Design R1 §2.3；本卡不改 Rust `db-srv/gbk.rs`（已与旧 C# 观测行为一致）。
3. 测试中的 FirstChance 计数按增量 + `[NonParallelizable]` 防进程级事件串扰。

## 8. P3 口径补记（p3-cleanup-b2：HUTIL-2 / HUTIL-3）

- **HUTIL-2（文档口径）**：实现提交 `7efc03cc7` 仅 2 文件（`src/OpenMir2/HUtil32.cs` +
  `TestProject1/HUtil32ArrestStringExTest.cs`）；配套设计/说明文档物化在独立文档提交
  `81e80fd6c`/`37c4a8750`，不计入 `7efc03cc7` 的文件数。verify 中“文档 3”指文档数量口径，
  不是实现提交的改动文件数；以此口径为准。
- **HUTIL-3（证据追溯摘要；文件均位于 `E:/UserTemp/hutil-impl/`）**：

  | 证据 | 摘要 | sha256 |
  | --- | --- | --- |
  | `red.txt` | base 旧实现 + 新测试：11 总数 / 5 通过 / 6 失败（T1/T2/T3/T8/T9/T10，`OobDelta=1`） | `36136680bddf812019d5974c4356a2851059d55795fabcd76c0f17144daec681` |
  | `green.txt` | 方案 A 实现：11/11 通过 | `9ee7fc15dfddbc6b893ef09e1403686894b67aaae3503d190baf5cd922ce4fcf` |
  | `related.txt` | 相关回归 28/28 通过（含既有 TickGate/MonsterTick/GateUtf8） | `7aa8cd803ff0f8630563ad07625aad74b00c5f6121fc4916729e36a180f8da25` |
  | `matrix-diff.txt` | 旧/新矩阵仅 5 处 FIRSTCHANCE 行差异；ret/ref 零差异 | `bb555c048b5ca5dace3f331e691553768d5fa74de838f7bacce9d4f30c2ffdb5` |
  | `mut-M1.txt` | M1 恢复负下标循环：KILLED | `03b1a2d512407793c3050236520a362b177e1ab53820f2150a36e7c0e9a9a5e3` |
  | `mut-M2.txt` | M2 else 漏清 arrestStr：KILLED | `715c0454e9d2183e387a3e1f5a415daedf5a3f3b2dd15b44a4680dba2febe781` |
  | `mut-M3p.txt` | M3' 去 catch：KILLED（T11） | `fcfabe9949f655f50344682a4b06273183354f4bc5761509766c18c94582bf0c` |
  | `mut-M4.txt` | M4 findData 分支：KILLED | `ca316c57007945fdf31c59e7d0504bc9a53634c16dbbcec04b365f7502cac4d1` |
  | `mut-M5.txt` | M5 else 返回值：KILLED | `e384b30709363b0dec6c764c531f4d12dfb8bd1862c9b721756d5010bc1c883d` |
  | `mut-M6.txt` | M6 null 提前返回：KILLED（T11） | `684a472a49bb2cfefce25e93c1ffaf03b57c7ac9ec1d7e0d8c31086d52bcdb0c` |

- HUTIL-1（窗口重钉 pin 后 Release 矩阵复跑）属窗口项，保留登记不做。
