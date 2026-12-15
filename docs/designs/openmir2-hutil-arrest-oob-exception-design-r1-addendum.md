# Design R1 评审意见落实 — 实现片测试/变异补强方案（Addendum）

- 卡：`openmir2-hutil-arrest-oob-exception`；针对 Design R1 `6fd3a3b77`（design.md sha256 `32e63237…`）
- 评审输入：7c approve（record `0a994d45e33776031701e0243fc73fc655fc06a9`，评审件 sha256 `cd34ca5a…`）的 P2/P3 + opc-b9 转达
- 状态：实现片方案补强；**未推送实现代码**，待 1d 结论与双审放行后实施

## P2：M3 等价变异替换 + 测试补强

原设计 §6 的 M3（移除 catch）在方案 A 下对 T1–T9 为等价变异（else 已不抛，有无 catch 同结果），**不采用**。替换为可杀变异与异常源测试：

1. **新增 T11 `searchAfter=null` 异常源测试**（杀 M3 移除 catch）：
   - 输入：`ArrestStringEx("dbot1", null, ")", ref d)`，`d` 初值 `"LEFTOVER"`；源长 5≥2，进入 `try` 后 `source.StartsWith(null)` 在 `:509` 抛 `ArgumentNullException`，被 `:548` 裸 `catch` 吞掉 → 返回 `""`、`d = ""`、无异常逃逸。
   - 断言：调用不抛异常（`Assert.DoesNotThrow`/无异常）、返回 `""`、`d == ""`。
   - 旧实现同样走 catch 返回 `""`/`d=""`（本用例非旧实现红牙，是 **守卫测试**）；方案 A 保留 catch 时同样通过；M3（去 catch）下 `ArgumentNullException` 逃逸 → **KILLED**。
   - 另注：`searchAfter=null` 且 `source` 长度 1 时走 `else` 循环的 OOB 路径（不触发 `StartsWith`），不作为异常源用例；T11 固定用长度 ≥2 的 source。
   - `arrestBefore=null` 不纳入本用例（`IndexOf` 空 span 行为与实现相关，避免脆弱断言）。
2. **修订变异集**（替换原 M1–M5；每个变异由指定牙杀死）：
   | 变异 | 改法 | 杀它的牙 |
   |---|---|---|
   | M1 恢复负下标循环 | else 恢复原 `for` + `sourceSpan[i - 1]` | T1/T2/T3/T8/T9（FirstChance OOB 增量 >0） |
   | M2 else 漏清 `arrestStr` | else 只 `result = string.Empty;`，不赋 `arrestStr` | T1/T2/T7(空 source 不动 ref 对照)/T8/T9/T11（ref 应 `""`） |
   | **M3’ 去 catch**（原 M3 取消） | 删除 `try/catch`（保留方案 A else 两行） | **T11**（`ArgumentNullException` 逃逸→测试失败/异常） |
   | M4 改 `findData` 分支条件 | 破坏 `StartsWith`/`IndexOf` 判定或 `arrestBefore` 截取 | T4/T5/T6（`Name(owner)`、`[1234]`、有 `[` 无 `]`） |
   | M5 改 else 返回值 | else 返回 `searchAfter`（或非空串） | T1/T2/T3/T8/T9/T11（ret 应 `""`） |
   | M6 碰 `searchAfter` 复原（可选） | `StartsWith` 前加空值保护提前返回 | 若返回非空/ref 未清 → T11 红（覆盖 null 保护变异） |
3. 实现片回执须同步更新「全部变异 KILLED」清单（逐变异红原文、杀死它的测试名、退出码）；不再声称原 M3 可杀。

## P3：FirstChance 计数牙与提交卫生

- FirstChance 计数实现：`AppDomain.CurrentDomain.FirstChanceException` 注册在测试方法内，handler 仅对 `IndexOutOfRangeException` 计数；调用前取 `before = Volatile.Read(ref count)`，调用后 `after - before` 断言为 0；用 `try { … } finally { AppDomain.CurrentDomain.FirstChanceException -= handler; }` 保证注销（避免跨用例泄漏）。因该事件是进程级，测试类标注不并行/串行执行（或与现有 TestProject1 并行策略对齐），避免其他线程的 OOB 干扰；断言按调用前后增量而非全局绝对值。
- 提交 diff 仅 `src/OpenMir2/HUtil32.cs` 的 `else` 块（不碰 `try/catch`、`findData` 分支、早退行及无关格式），加新 `TestProject1/HUtil32ArrestStringExTest.cs` 与本系列设计文档。
- 窗口/真机若消费新 C# 二进制：由窗口侧按流程重建 C# pinned 根、build stamp、符号配对并重钉 pin（不在本卡实现片内执行；实现合并后在案，由 opc 处置）。

## 验收对照（实现片）

- 旧实现（base）红：T1/T2/T3/T8/T9 FirstChance OOB 增量 ≥1、ref 被清→断言红（旧实现下这些测试失败）。
- 方案 A 绿：T1–T11 全绿，既有 HUtil32/TestProject1 相关测试不回归。
- 变异：M1/M2/M3’/M4/M5（+可选 M6）逐个注入均 KILLED；M3’ 由 T11 杀死。
- 性能/等价性：沿用 Design R1 §2.2/§7（R1–R9 旧/新 ret+ref 一致、8.0–8.6µs/次）。
