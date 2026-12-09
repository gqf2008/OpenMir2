# `WorldServer.cs:543` RemoveAt 缺陷修复可行性（C# 负载栈）——复刻纪律判定 + 最小修复与红牙 / 替代口径

> **卡**：`openmir2-world-removeat-oob-fix-feasibility`（issue `a2a3114e`，作者 `openmir2-f9`；总监 `opc-b9` 2026-12-09 派单）
> **分支**：`card/removeat-oob-fix-feasibility`（worktree `.worktrees/clock-source-single`，身份 `openmir2-cc`）
> **基点**：`34319131f`（当前 master；`src/GameSrv/Word/WorldServer.cs` 自 `118c09048` 无 diff，行号未漂）
> **依据**：诊断报告 `docs/issues/openmir2-world-removeat-oob-under-deny.md`（head `c079bcad8`，已 closed）
> **状态**：离线分析完成；**C# 零改动**（本卡只出判定与方案，落地须总监裁 + 白名单登记）；**红牙已于 2026-12-09 13:15:56 执行（14 Check ALL PASS）；R3 sanity、零帧零序归源码审阅、真 spy 由实施卡复核**。

## 0. 结论（TL;DR）

1. **修不违反「复刻 oracle 缺陷」纪律**，但必须按 **S1/T-2 先例**走：`T-*` 预留 + 总监裁 + 改前/改后记录。与本仓既有 oracle 缺陷修复（T-2 网关槽位、B-8 脚本派发）不同：**本缺陷在 Rust 侧无对位**（`LoadPlayList` / `LoadPlayerQueue` 在 `mir2-rs` 无任何实现，grep 0）⇒ 修复**不产生 Rust 复刻/翻转义务，对拍面影响 0**（无 golden/用例覆盖该路径）。
2. **两种落点**：
   - **C（进 oracle 源 `src/`）——推荐**：改 `src/GameSrv/Word/WorldServer.cs` 删除环一处（§3），`T-*` 登记；收益 = 负载臂恢复可用，且保持「部署件 = master 构建」不变量（T-3 教训）；成本 = 冻结面 1 处登记例外（前例 T-2/T-4）。
   - **B（只影响负载栈）——备选**：构建时对 `src/` 的临时副本打同一补丁、产物进 `E:/tmp/conformance/csharp-root`，**不提交**；风险 = 重现 T-3 已登记的「部署件与源码版本漂移」，必须把补丁文件 + sha + 作用行写进窗口证据，且该二进制只允许 churn 窗使用。
   - **A（不修）**：C# 臂在 churn/A3⑤ 类窗口标不可用，A3⑤ 改 Rust 结构证据；成文口径见 §4（窗口执行方可直接套用）。
3. **关键分层（不能混）**：本修复只消除 **D2 越界 / D3 队列永不清 / D1 误删** 这一「列表损坏导致加载段卡死」类；**不修**上游「DBSrv 应答匹配失败导致 `GetPlayData` 恒 false」——后者仍是 A2 形态的登录失败源。因此窗口判据必须分层：L1 异常 0、L2 队列/列表自洽（无静默丢登录）、L3 in_world 目标（**只在 L2 且上游失败率已核的条件下列**）。
4. **最小修复**：D3 `try/finally` 清队列 + 逆序按值删除（`LoadPlayerQueue[j]`）+ 越界守卫；只动删除环，不改加载段其它时序/帧。
5. **红牙（已执行，见 §8）**：仓外独立夹具 `N=Q=2` ⇒ 修前必抛、修后异常 0 且队列清空；R3 为 sanity、零帧零序归源码审阅、真 spy 由实施卡复核。

## 1. 事实与证据

| 事实 | 锚 / 证据 | 结论 |
| --- | --- | --- |
| 缺陷本体 D1–D4 | 诊断报告 §0/§3（`docs/issues/openmir2-world-removeat-oob-under-deny.md`） | 位置当索引 / 前向越界 `Q ≥ ⌈N/2⌉+1`（最小 N=Q=2）/ 异常跳 `Clear` ⇒ 进程级永续 / 尾部阶段永久跳过 |
| churn 窗现场（本卡触发面） | `E:/tmp/conformance/csharp-root/logs/GameSvr.out.log`：首条 `09:24:51.459`，快照 `09:29:05.443` 时 **1143 条**同栈异常，均值 **222.4ms**、最大 266ms（= 200ms 加载段门 + 50ms 调度；与 A2 的 220.7ms 同型）；卡面截至派单 **2050 次**、`in_world=19/1000` | 与诊断报告的失效形态逐项一致 |
| 负载臂来源 | 异常栈内源码路径 `…/OpenMir2/src/GameSrv/Word/WorldServer.cs:line 543`；二进制时间戳 2026-12-08 11:47 | 负载臂是**仓内 `src/` 的构建**（不是独立源码副本） |
| 删除环代码 | `src/GameSrv/Word/WorldServer.cs:541-545`（`34319131f` 与 `118c09048` 同） | `for (i < LoadPlayerQueue.Count) RemoveAt(i); LoadPlayerQueue.Clear();`，`Clear` 无 try/finally |
| 队列值无读取点 | `grep -rn LoadPlayerQueue src/`：仅 `:55` 声明、`:508`/`:517` 写、`:541` 取 `.Count`、`:545` 清；`git log -S 'LoadPlayerQueue[i]'` 全历史为空 | 「按记录的索引删」是原意，写法丢了值 |
| Rust 无对位 | `grep -rn "LoadPlayList\|LoadPlayerQueue" mir2-rs --include=*.rs` = 0 | 修复无 Rust 连带面 |

## 2. 复刻纪律判定（交总监裁）

规则出处：

- `docs/AGENTS.project.md`「冻结基线」：`git diff --stat <基线> -- src/ sql/` 为空，**例外仅登记过的 `T-*`**；
  「行为等价优先于修 bug」「确需偏离的走白名单」。
- `mir2-rs/tests/parity/whitelist.md`：`T-*` 编号由 `tools/whitelist/next_t.py --card <卡>` 预约（先取号再登记），
  合并前跑 `tools/whitelist/t_reservation_gate.py check`；「复刻的 C# 已知 bug」节是后续修复批次的索引；S1 节 =
  「oracle 缺陷修复；owner 2026-10-10 决策『修』」先例（T-2 改 `src/M2Server/Net/TCP/TCPNetChannel.cs`，
  纪律=**改前/改后各留记录 + 正常路径逐项不变 + Rust 复刻旧行为**）。

判定：**可修**，理由三条：

1. **不在对拍面**：无 Rust 对位、无 golden 覆盖该路径 ⇒ 修复不产生「Rust 复刻旧行为」义务；T-2 的连带要求在此为零。
2. **是装置可用性问题，不是玩法行为**：D2/D3 让负载臂在「同档处理条目 > 在册一半」时必抛并永续污染（最小 N=Q=2）；
   churn/A3⑤ 的 1000 档 C# 臂因此整窗不可用（本次实证 2050 次、in_world 19/1000）。
3. **正常路径可证不变**：修复只改变删除环「删哪些条目」（从『表头 Q 条』改成『本档处理的 Q 条』= 原意）
   与异常路径的队列清理；加载段其余时序、帧、`SetGateUserList`/`CloseUser`/金币表顺序不动（同 T-2 的论证形态）。

影响面（三选项对比，交总监裁）：

| 选项 | 落点 | 对拍/产品影响 | 装置影响 | 风险 / 代价 |
| --- | --- | --- | --- | --- |
| **C 进 oracle 源** | `src/GameSrv/Word/WorldServer.cs`（1 文件 1 处） | 对拍 0；Rust 0；`src/` 冻结面出现 1 处 `T-*` 例外 | 所有未来窗口的 C# 臂自动修好；保持「部署件 = master 构建」（T-3） | 需 `T-*` 预留 + 总监裁 + 改前/改后记录；「oracle 已修」会改变后续以 C# 为参照时的行为（本路径无参照消费者） |
| **B 只负载栈** | 构建期临时副本补丁 → `E:/tmp/conformance/csharp-root` | `src/` 保持冻结；但负载臂二进制 ≠ `src/` 构建 | 只修 churn 窗可用的那一份 | **重现 T-3 的 provenance 漂移**：必须记录「master@sha + patch-sha + 作用行」，且该二进制禁止用于对拍/其它窗口 |
| **A 不修** | 无 | 无 | C# 臂在 churn/A3⑤ 类窗口**标不可用**；A3⑤ 只能 Rust 结构证据 | C# 侧并发/清理证据永久缺；窗口执行方须按 §4 判 invalid |

**建议（供裁）**：选 **C**——本缺陷无 Rust 连带面、修复小且可证「正常路径不变」，一次性修好可同时恢复负载臂并守住 T-3 的部署不变量；
若总监坚持 `src/` 绝对冻结，则退 **B**（接受 provenance 漂移但严格限窗 + 记录补丁）；**A** 只在「churn 窗不需要 C# 臂」时成立。

## 3. 最小修复方案（C/B 共用）

对 `src/GameSrv/Word/WorldServer.cs:541-545` 的删除环，最小改动：

```csharp
// 改前：
for (int i = 0; i < LoadPlayerQueue.Count; i++)
{
    LoadPlayList.RemoveAt(i);
}
LoadPlayerQueue.Clear();

// 改后：
try
{
    for (int j = LoadPlayerQueue.Count - 1; j >= 0; j--)   // 逆序：队列值升序，逆删保下标有效
    {
        int idx = LoadPlayerQueue[j];
        if (idx >= 0 && idx < LoadPlayList.Count)          // 越界守卫（正常路径不可达；命中计数并 WRN）
        {
            LoadPlayList.RemoveAt(idx);
        }
    }
}
finally
{
    LoadPlayerQueue.Clear();                               // 异常也清：杜绝 D3 的进程级永续
}
```

- **只动删除环**：不改 `LoadPlayList[i] = null` 的写入点（`:539`）、不改 `FailCount>=50` 分支（`:505-511`）、
  不改 `NewHumanList`/`SetGateUserList`/`CloseUser`/`ChangeHumanDbGoldList` 的顺序与帧。
- **语义**：删除集合 = 本档实际处理的条目（成功/踢人/`FailCount>=50`），与 `LoadPlayList[i] = null` + 队列记录的索引一致；
  未处理（`FailCount<50`）条目不再被误删 ⇒ 消除 D1 的静默丢登录。
- **防御**：守卫命中说明有别的不变量被破坏；`WRN` 计数即可观测（不吞）。
- **不做**：不在此卡实现；不顺手改上游 `GetPlayData` 匹配逻辑（那是另一条根因，见 §0-3）。

红牙（已执行，见 §8）：

| 牙 | 夹具/操作 | 期望 |
| --- | --- | --- |
| R1 最小越界 | 仓外独立控制台（如 `E:/UserTemp/removeat-repro/`，不进 `src/`）逐字节复刻两段循环：`N=Q=2`、`N=4,Q=3`、`N=990,Q=990` | 改前必抛 `ArgumentOutOfRangeException`；**改后异常 0、队列清空**、删除集合=处理集合 |
| R2 误删（D1） | 同夹具 `N=4,Q=2`（表头两条未处理、后面两条处理） | 改前删表头（误删）；改后只删处理的两条；剩余集合断言逐项相等 |
| R3 正常路径（降为 sanity） | 同夹具 `N=1000,Q=5` 成功路（**不**承诺 spy） | 改后删除集合 = 处理集合、剩余 995。**零帧零序不靠夹具**：归 §3 源码审阅（补丁只动删除环，`SetGateUserList`/`CloseUser` 调用在环外且未改）；实施卡红牙须用**真 spy**（包装计数/记录桩）复核 |
| R4 清队列（D3） | 在删环前注入一次异常（夹具开关） | 改前队列残留（后续档继续抛）；改后 `finally` 已清、下一档正常 |

窗口级（若选 C/B 落地）：patched 构建跑 churn 窗，按 §4 的 L1/L2/L3 分层判：
L1 异常 0；L2 `WARN 唯一账号 == 入队条目`（无静默丢登录）；L3 `in_world` 仅在「上游 `GetPlayData` 失败已归零/已核」时才要求 1000。

## 4. 替代口径（选 A 时成文，窗口执行方可直接套用）

**C# 臂可用性判据（启动即判）**：任一 `ProcessHumans` 加载档内，若待加载条目 `N` 与同档处理条目 `Q` 满足
**`Q ≥ ⌈N/2⌉+1`**（最小 `N=Q=2`）⇒ 必抛。观测签名 = 日志出现
`[Exception] WorldServer::ProcessHumans -> Ready, Save, Load...` + `WorldServer.cs:line 543`，其后每 ~220ms 一条直到进程重启。

**作废规则**：出现上述签名 ⇒ **该窗 C# 臂数据整窗作废**（`in_world` 等指标不可用），窗口记录标
`csharp_arm: invalid`，并写 trigger：首次异常时间、当时 `N` 估计（由 WARN 速率反推）、WARN 行数/唯一账号、
本窗是否有「首抛后新登录进不了世界」旁证。

**A3⑤ 回填（Rust 结构证据）**——三个证据面：

| 面 | 内容 | 判据 |
| --- | --- | --- |
| E1 缺陷类不可达 | `grep -rn "LoadPlayList\|LoadPlayerQueue" mir2-rs --include=*.rs` = 0（附命令输出 sha256） | 输出为空且 hash 入证据 |
| E2 并发行为 | Rust 栈 churn 窗的 load_gate 计数：`login_ok/login_fail/no_resp/internal_errors`、登出/重登轮次、10ms SessionClearKick 窗内清理计数 | 全部对账（`login_ok + login_fail = 尝试数`；无泄漏/无重复会话断言） |
| E3 结构牙 | 针对 SessionClearKick 清理窗的单元/集成用例（清理窗内 login/logout 交错 ⇒ 无会话残留、无重复会话） | 用例名 + 结果（passed）入证据 |

**窗口记录格式（建议字段）**：`stack, pin, churn_params(周期/并发/hold), e1_hash, e2_counters, e3_case, csharp_arm=valid|invalid(reason), first_exception_ts, in_world`。

**本轮 churn 窗**：已触发该签名（§1）⇒ 按此口径 **C# 臂数据标 invalid**；Rust 侧证据按 E1–E3 另采。

## 5. 未核 / 限制

- 红牙已于 13:15:56 执行（§8）；其「零帧零序」不构成夹具证据（R3 已降 sanity），以源码审阅为准，真 spy 由实施卡复核。
- 本窗 `in_world=19/1000` 与上游 `GetPlayData` 失败率的拆分未做（需要该窗 loadgate 明细；修复后按 §3 的 L1/L2/L3 分层再判）。
- 负载臂二进制的构建 pin 未记录（栈内源码路径指向仓内 `src/`；具体 commit 需从构建时间戳/溯源件反查）——建议后续窗口身份文件补记 `src` pin。
- 「Rust 无对位」由 grep 证明；若 84 复核发现遗漏（例如别的包名/宏封装），需回填。

## 6. 复核方法（可重放）

- 缺陷与证据：诊断报告 §1–§5；churn 窗日志按 `grep -c "WorldServer.cs:line 543"` + 时间戳直方图复算（§1 数字可逐位重放）。
- 纪律：`docs/AGENTS.project.md`「冻结基线」节；`mir2-rs/tests/parity/whitelist.md` 的 S1/T-2、B-8 两处先例；
  `tools/whitelist/next_t.py --card <卡>`（若裁 C 才取号）。
- 代码锚：`sed -n '535,580p' src/GameSrv/Word/WorldServer.cs`（`34319131f`）；`git diff 118c09048 34319131f -- src/GameSrv/Word/WorldServer.cs`（空）。
- Rust 无对位：上述 grep 命令原样重跑。

## 7. 总监裁定（opc-b9，2026-12-09）

**选 C（进 `src/`，`T-*` 白名单登记）**。理由：缺陷在 Rust 无对位、无 golden 覆盖；C 保持「部署件 = master 构建」
不变量，避免 B 的 provenance 漂移；C# 臂是 churn 的权威臂，需要耐久修复而不是窗内贴补丁。

随裁定的四条约束：

1. `T-*` 条目写清**改前/改后行为**（异常日志、队列清空语义、正常路径**零帧零序**变化；**改前行为必须含「无异常档的静默丢登录」**——D1 是隔位误删 0,2,4,…，小 Q 正常档同样在丢，见 §8）与影响面
   「oracle 源；对拍面 0 覆盖」。
2. 最小补丁**只动删除环 + `finally` 清队列 + 越界守卫**；不改 `LoadPlayList[i] = null` 写入点、不改
   `FailCount` 分支、不改 `SetGateUserList`/`CloseUser` 顺序。
3. 红牙 R1–R4 按 §3，`N=Q=2` 仓外夹具，**13:15 后**跑。
4. 判据分层 **L1/L2/L3 写死**：修复只消列表损坏卡死；上游 `GetPlayData` 应答匹配失败率单独核；
   `in_world` 1000 只在 L1+L2 且上游失败率已核时才列。

**边界**：本卡以「可行性 + 裁定 + 红牙」收口；**实现（`T-*` 与 C# 代码）另开实施卡，本卡不擅改 C#**。

## 8. 红牙执行结果（R1–R4，2026-12-09 13:15）

- **夹具**（仓外，不进 `src/`）：`E:/UserTemp/removeat-repro/` 独立控制台（.NET 9.0.15）；
  `Program.cs` sha256 `fd861aa3…`、`repro.csproj` sha256 `d0e3863c…`；逐字节复刻
  `src/GameSrv/Word/WorldServer.cs:541-545` 两段循环（「改前」原样 / 「改后」§3 补丁形态）。
- **运行**：`dotnet run` ⇒ **14 条 Check** 全部 PASS，`RESULT: ALL PASS`，rc=0（复核 P3：早前「15 条」是把 `RESULT: ALL PASS` 行也计入；patch 里写的「171 行」是中途快照——行数以 git 为准，均留档）；
  原始输出 `run-20261209-1315.txt` sha256 `c1d13be4…`（可直接重跑复核）。
- **数字直录**：

| 牙 | N, Q | 改前 | 改后 |
| --- | --- | --- | --- |
| R1a | 2, 2 | 抛 `ArgumentOutOfRangeException`（removed=1、queue 残留=2） | 0 异常、queue=0、删光 2 |
| R1b | 4, 3 | 抛（已删 [E0,E2] 后越界） | 0 异常、queue=0、剩余 [E3] |
| R1c | 990, 990 | 抛且**恰删 495 条（=⌈N/2⌉）**、queue 残留 990 | 0 异常、queue=0、全删 990 |
| R2 | 4, 2（处理 2,3） | **误删未处理 E0**（removed=[E0,E2]） | 只删 [E3,E2]，剩余 [E0,E1] |
| R3 | 1000, 5（处理 0..4） | **stride 误删 [E0,E2,E4,E6,E8]** | 删 [E4..E0]=处理集合；剩余 995（sanity；零帧零序不由此表证，见下） |
| R4 | 4, 3 注入异常 | 异常后 **queue 残留 3** | 异常后 **queue=0**（finally） |

- **新发现（比原诊断更重）**：D1 的删除集合是**隔位**——`RemoveAt(i)` 在收缩的列表上依次删原位置
  0,2,4,6,8…，因此**小 Q（=5）的正常档也在静默误删**；「越界」只是 D1/D2 最响的一面，
  没有异常的档同样在丢登录（R2/R3 实证）。
- **零帧零序的口径修正（复核 47 P2-1）**：§8 早期以夹具 `StageLog` 为证，但该字段在两版里都是**硬编码常量**、从未调用/包装 `SetGateUserList`/`CloseUser` ⇒ 该断言恒真、**不构成证据**。本版判据改为：①**源码审阅**（补丁只动删除环；`SetGateUserList`/`CloseUser`/金币表的调用与顺序都在环外、未被触碰——见 §3 与 §7 约束 2）；②R3 降为 sanity（只验删除集合与剩余集合）；③**实施卡红牙必须用真 spy**（把两个阶段调用包成计数/记录桩，断言调用序列与次数相同）。
- **边界**：夹具只复刻删除环语义（`Entry` 代 `UserOpenInfo`），不含 `GetPlayData`/帧层；
  窗口级判据仍按 §7 的 L1/L2/L3。
