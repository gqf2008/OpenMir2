# A2 窗口 `WorldServer.ProcessHumans` `WorldServer.cs:543` `List.RemoveAt` 越界 —— 只读诊断

> **卡**：`openmir2-world-removeat-oob-under-deny`（issue `09527a6e`，作者 `openmir2-f9`；总监 `opc-b9`）
> **分支**：`card/removeat-oob-diagnosis`（worktree `.worktrees/clock-source-single`，身份 `openmir2-cc`）
> **基点**：`118c09048ef0f129ae6611e1b1ec8ac345be94a9`（= 当时 master；本文件只新增本篇，不改代码）
> **证据**：`E:/UserFleet/evidence-a4-window-20261208/A0-w-a-parity/60-phase2/A2/conclusion.md`；
> `…/A2/v2-csharp-tier-1000/csharp-logs/GameSvr.out.log`（659,465 B / 7,246 行）；
> A2 C# 影子 pin `93df6b8e2`（本文件 `src/GameSrv/Word/WorldServer.cs` 与 `118c09048` **无 diff**）
> **状态**：只读诊断完成；C# 零改动；真机复现待窗口（§7）。

## 0. 结论（TL;DR）

1. **判定：oracle（C#）既有代码缺陷，不是装置/夹具触发。** 装置（tier-1000 + DBSrv 应答匹配失败）
   只是把缺陷推到**必现**（队列 Q 大、在册表 N 被收缩到小）。缺陷本体四项：
   - **D1 位置当索引**：`WorldServer.cs:541-544`
     `for (int i = 0; i < LoadPlayerQueue.Count; i++) { LoadPlayList.RemoveAt(i); }`
     删的是**列表位置 `0..Q-1`**，不是 `LoadPlayerQueue` 里记录的索引。`LoadPlayerQueue` 的**值从未被读**
     （全仓只有 `:508`/`:517` 写、`:541` 取 `.Count`、`:545` 清；`git log -S 'LoadPlayerQueue[i]'` 为空）。
     于是每一档都会误删「本档未处理、`FailCount<50`」的在册条目 ⇒ **静默丢登录**（无 WARN、无断线帧、无日志）。
   - **D2 前向删除越界**：列表每删一个就缩一，`RemoveAt(i)` 在 `2i >= N` 时抛
     `ArgumentOutOfRangeException`。触发条件 **`Q ≥ ⌈N/2⌉ + 1`**（N = 本档 `LoadPlayList.Count`，
     Q = 本档 `LoadPlayerQueue.Count`）。**最小实例 `N=2, Q=2`**：同一 200ms 加载档里两条在册登录都处理完。
   - **D3 异常后队列永不清**：`LoadPlayerQueue.Clear()`（`:545`）无 try/finally；异常跳过它 ⇒
     队列带着 ~990 个陈旧索引留在字段里；此后每档 `RemoveAt(0)` 在空列表上继续抛 ⇒
     **进程级永续异常（~4.5 次/秒）直到重启**。
   - **D4 加载段尾部永久跳过**：`ProcessHumans` 的 catch（`:575-579`）在加载段内，异常后同档
     `NewHumanList → SetGateUserList`（`:562-567`）、`ListOfGateIdx → CloseUser`（`:568-573`）、
     `ChangeHumanDbGoldList` 处理与 Clear（`:546-556`）全部不执行；因 D3 每档都异常 ⇒
     **首抛之后的新登录不再 `SetGateUserList`（进不了世界）、重复登录踢人失效、金币变更表只增不清**。
2. **最小触发集**：一个加载档里进队列的条目数满足 **Q ≥ ⌈N/2⌉+1**（即「Q > N/2」再加一格；偶数边界 N=2、Q=2 即触发）。绝对最小 `N=Q=2`；
   **不需要任何 hook/影子改动**（§6），C# 源码原样即可复现。
3. **A2 观测与模型逐项吻合**：首异常 `22:46:58.077`；1271 次、`22:46:58–22:51:38`、
   平均间隔 **220.7ms**（= 加载段 200ms 门 `WorldServer.cs:487` + `UserProcessor` 50ms 调度粒度）、
   每秒 4–5 次；WARN 停于 `22:46:59.138` ⇒ 22:47 前后列表已空、队列陈旧（§4/§5）。
4. **A2 结论两处勘正**（`conclusion.md`）：①「990 个账号」是 **WARN 行数**，唯一账号 **518**
   （重复行平均 1.9/账号，最多 6）。②「1000 条关闭连接是 GameSvr 按 FailCount 主动发出的」**不成立**：
   `SendOutConnectMsg` 是**桩**——组好 `SM_OUTOFCONNECTION` 后 `AddGateBuffer` 被注释，只打
   `LogService.Info("待实现")`（`src/M2Server/Net/TCP/TCPNetChannel.cs:398-401`；日志中 990 条
   「待实现」与 WARN 1:1）。关闭发生在首抛后 28s（22:47:26–46，bots.log），RunGate 日志该时段
   **无逐连接关闭行** ⇒ 关闭来源是网关侧超时（未定源，不做归因），**不是** GameSvr 发出的断线帧。
5. **Rust 对位：无。** `LoadPlayList` / `LoadPlayerQueue` 在 `mir2-rs` 无等价实现（grep 0）；
   Rust 不照抄该缺陷，无代码动作。

## 1. 代码事实与锚（`118c09048`）

| # | 锚 | 代码/事实 | 语义 |
| --- | --- | --- | --- |
| — | 卡面勘误 | 卡面原文漏了 `Word/`（写成了 `src/GameSrv/` 直下的 `WorldServer.cs`）；正确为 `src/GameSrv/Word/WorldServer.cs:543`（A2 日志栈亦为该路径） | 登记用 |
| 1 | `src/GameSrv/Word/WorldServer.cs:46/55` | `IList<UserOpenInfo> LoadPlayList`；`List<int> LoadPlayerQueue` | 在册登录表 + 本档待删位置表（字段，进程内） |
| 2 | `src/GameSrv/Word/WorldServer.cs:187` | `return LoadPlayList.Count;` | 对外暴露的是**含 null 槽的物理长度** |
| 3 | `src/GameSrv/Word/WorldServer.cs:487-489` | `if ((GetTickCount() - ProcessLoadPlayTick) > 200)` ⇒ 置 tick | 加载段 ~200ms 一档；线程 `UserProcessor` 50ms 调度（`Threads/UserProcessor.cs:7`） |
| 4 | `src/GameSrv/Word/WorldServer.cs:496-498` | 逐条扫 `LoadPlayList`；`null` 跳过 | null 槽永久残留、不再入队（D1 的放大面） |
| 5 | `src/GameSrv/Word/WorldServer.cs:505-511` | `FailCount>=50` ⇒ WARN + `LoadPlayerQueue.Add(i)` + `SendOutConnectMsg(...)` + **`continue`** | **不置 null**；只靠删除环移出（D1/D2 的作用对象） |
| 6 | `src/GameSrv/Word/WorldServer.cs:512-516` | `GetPlayData` 失败 ⇒ `FailCount++` + `continue` | 不置 null、不入队；**可被 D1 误删** |
| 7 | `src/GameSrv/Word/WorldServer.cs:517-539` | 成功 ⇒ 入队、建人、`LoadPlayList[i] = null` | 已处理槽标记 null（物理删除靠删除环） |
| 8 | `src/GameSrv/Word/WorldServer.cs:541-545` | `for (i < LoadPlayerQueue.Count) RemoveAt(i);` + `LoadPlayerQueue.Clear()` | D1/D2/D3 本体；**Clear 无 try/finally** |
| 9 | `src/GameSrv/Word/WorldServer.cs:546-556` | `ChangeHumanDbGoldList` 处理 + Clear | 在删除环之后 ⇒ 永久跳过（D4） |
| 10 | `src/GameSrv/Word/WorldServer.cs:562-573` | `NewHumanList → SetGateUserList`；`ListOfGateIdx → CloseUser` | 在临界区之后、同一 try 内 ⇒ 永久跳过（D4） |
| 11 | `src/GameSrv/Word/WorldServer.cs:575-579` | catch 只打 `sExceptionMsg1` + **`e.StackTrace`** | 所以日志里没有异常**类型/消息**行，只有栈（§2 的解释） |
| 12 | `src/GameSrv/Word/WorldServer.cs:1039-1048` | `AddUserOpenInfo`：`LoadPlaySection` 内 `LoadPlayList.Add` | 唯一入表点（`Threads/CharacterDataProcessor.cs:178`） |
| 13 | `src/GameSrv/Word/Threads/CharacterDataProcessor.cs:165-178` | `QueryCharacterData` 成功才建 `UserOpenInfo` 并入表 | 供 §7 复现用：查询发不出去（`LoadRcd` false）走 `:167`，**不入表** |
| 14 | `src/GameSrv/Services/PlayerDataService.cs:57-67` | `GetPlayData` = 查 `LoadPlayDataMap`，查不到 false、查到即移除 | 应答不落地 ⇒ **恒 false** ⇒ `FailCount` 单调涨 |
| 15 | `src/M2Server/Net/TCP/TCPNetChannel.cs:388-402` | `SendOutConnectMsg`：组 `SM_OUTOFCONNECTION`、`LogService.Info("待实现")`、`//AddGateBuffer(...)` | **桩：断线帧从未发出**（§0-4） |
| 16 | `src/GameSrv/Word/Threads/UserProcessor.cs:7/31/33-36` | 50ms 定时；`ProcessHumans()` 外再包一层 catch（`[Exception] UserProcessor::ExecuteInternal`） | A2 日志里 **0 条**该行 ⇒ 异常全部被 `:577` 吞在 `ProcessHumans` 内，未上抛 |

`LoadPlayerQueue` 全仓引用（`grep -rn`）：`:55` 声明、`:508`/`:517` 写、`:541` 取 `.Count`、`:545` 清。
**没有任何读值点**；`git log -S 'LoadPlayerQueue[i]'` 全历史为空。`git log -L 541,545` 显示该形态自
`12463dd63` 起就是 `RemoveAt(i)`（更早名 `tempList`，同一写法），不是近期引入。

## 2. 证据重读（`GameSvr.out.log`，逐项实测）

| 观测 | 实测值 | 出处 |
| --- | --- | --- |
| `[Exception] WorldServer::ProcessHumans -> Ready, Save, Load...` | **1271** 行 | `grep -c` |
| 与其配对的栈 `List'1.RemoveAt(Int32 index)` + `WorldServer.cs:line 543` | **1271** 行，**全部相同** | `grep -c "WorldServer.cs:line 543"` |
| 其他异常（含 `[Exception] UserProcessor::ExecuteInternal`） | **0** | `grep -c` |
| 首/末次异常 | `22:46:58.077` / `22:51:38.425`（= 全日志最后一行） | 文件尾 |
| 总跨/平均间隔 | 280.3s / **220.7ms**；每秒分布 4 次 129 秒、5 次 150 秒、2 次 1 秒、3 次 1 秒；最大间隔 0.50s | 时间戳直算 |
| WARN `获取玩家数据[...]失败.` | **990 行 / 518 个唯一账号**（loadbot 编号），`22:46:39.058–22:46:59.138`，~52/s；重复最多 6 次/账号 | `grep`+`sort` |
| `[INF] 待实现`（`SendOutConnectMsg` 桩） | **990** 行，与 WARN **1:1 同刻** | `grep -c` |
| RunGate `断开链接` | **897 条，全部落在停栈毫秒段**（首条 22:50:16.989，22:50:16–17 段内，不是逐连接关闭）；`22:47:2x/3x` **0 条** | `RunGate.out.log` |

解读（全部由上文代码锚推出，不引入额外假设）：

- 220.7ms 的均匀节拍 = 加载段门 `>200`ms（`:487`）在 50ms 调度上的量化；**一次异常/档**。
- 首条 WARN `22:46:39.058` 与「50 档 × 220ms ≈ 11.0s」自洽：首批登录在 `22:46:26–28` 完成、
  首档 `GetPlayData` 失败 ⇒ 50 档时正好 `22:46:37–39`。
- catch 只打 `e.StackTrace`（`:578`）⇒ 日志没有 `ArgumentOutOfRangeException` 字样，**只有栈**；
  异常类型由 `List<T>.RemoveAt` 契约（`index ≥ Count` 必抛）确定。

## 3. 越界机制推导（两个列表的不变量）

设某档进入删除环时 `N = LoadPlayList.Count`、`Q = LoadPlayerQueue.Count`（正常档 Q 全部为本档新增；
异常档 Q 还含残量）。

- 第 `i` 次迭代前列表长度 `N - i`（每轮必删 1 个）。`RemoveAt(i)` 合法 ⇔ `i < N - i` ⇔ `2i < N`。
- 循环跑到 `i = Q-1` 为止 ⇒ 越界 ⇔ 存在 `i` 使 `2i ≥ N` 且 `i ≤ Q-1`
  ⇔ **`Q ≥ ⌈N/2⌉ + 1`**。
  - `N=1`：`Q ≤ 1`（每条最多入队一次）⇒ 不可达；
  - **`N=2, Q=2` ⇒ 在 `i=1` 抛（最小实例）**；
  - `N=3`：需 `Q=3`；`N=4`：需 `Q ≥ 3`；
  - A2 形状 `N≈990, Q≈990` ⇒ 在 `i=495` 抛，前 495 条已被删。
- **D1 与是否越界无关**：只要 `Q ≥ 1`，被删的就是位置 `0..Q-1`。当被处理条目不在表头时
  （例如 `0..k` 还在 `FailCount<50` 的 `continue` 分支、第 `k+1` 条处理成功），
  `RemoveAt(0)` 删掉的是**尚未处理的第 0 条** ⇒ 该登录从在册表消失，`QueryId` 的应答即使后来到了
  也再没人消费，客户端只能等网关超时。**无日志、无帧**——这是 A2 里「1000 登录 − 18 进世界 −
  518 被 WARN」之间那部分去向的最可能解释（数量级吻合：990 WARN 行−518 唯一=472 行重复，
  与「被误删/被当成 null 处理」的混合一致；进一步拆分需要进程内快照，见 §8）。
- **D3 的永久性**：`Clear`（`:545`）在异常路径上不可达 ⇒ 残量队列 `Q≈990+` 永久保留；
  之后每档在 `i=0` 就满足 `2·0 ≥ N`（`N=0` 时直接 `index 0 ≥ Count 0`）⇒ 每 220ms 必抛一条，
  直到进程重启。**两条列表都是字段（`:46/:55`），无任何磁盘状态** ⇒ 重启即复位。
- **D4 的作用面**：`NewHumanList` / `ListOfGateIdx` / `ListOfSocket` / `ChangeHumanDbGoldList` 的
  消费与清空都排在删除环之后或临界区之后 ⇒ 首抛之后每档都被跳过；它们只增不减（若期间有新登录/踢人/
  金币变更），且**新登录永远进不了网关用户表**。

## 4. 越界前后两列表状态推断（逐阶段）

| 阶段 | `LoadPlayList` | `LoadPlayerQueue` | 观测对应 |
| --- | --- | --- | --- |
| P0 稳态（22:46:39 前） | ~1000 条，`FailCount` 逐档 +1（<50），无入队 | 每档空（Clear 正常执行） | 无 WARN、无异常 |
| P1 FailCount 波（22:46:39–58） | N 每档减少 ≈ 本档 Q（~11–13 条）；尾部持续有新条目达到 50 | 每档 `Q≈11–13`，`Q < N/2` ⇒ 不抛，但**按位置删**（D1） | WARN ~52/s、`待实现` 1:1、518 唯一账号 |
| P2 首个越界档（22:46:58.077） | 由 P1 收缩到 `N ≤ 2Q−2`（按本档 Q≈11–13 ⇒ **N ≲ 21**） | 本档 Q 满足 `Q ≥ ⌈N/2⌉+1` ⇒ 删掉 ⌈N/2⌉ 条后抛 | 首条 `:543` 栈；前 3ms 仍有 WARN |
| P3 收缩（22:46:58–~22:47:00） | 因残量 Q≈990+，此后每档在 `i≈⌈N/2⌉` 再抛，N 几何式减半 ⇒ **空** | 残量只增（新到 50 的条目继续 Add），**永不清** | WARN 在 `22:46:59.138` 后消失（无 50 级条目）= 列表已无可处理项 |
| P4 永续（~22:47:00–22:51:38） | **空** | `Q≈990+` 恒定 | 每 220ms 一条同栈异常，直到停栈；末行即异常 |

可证伪预测（给未来只读探针/窗口用）：若在 P4 取进程内字段，应看到 `LoadPlayList.Count == 0`、
`LoadPlayerQueue.Count` 保持 ~10³ 量级且单调不减、异常消息为 `ArgumentOutOfRangeException`
（`index` 参数 = 0）；重启进程后两者同时归零、异常消失。

## 5. 与断连的因果时序（口径：谁先谁后、谁导致谁）

| 时刻（2026-12-08） | 事件 | 证据 |
| --- | --- | --- |
| 22:46:25–26 | tier-1000 起；1000/1000 登录在 ~20s 内完成 | `conclusion.md` §2 |
| 22:46:26–28 | 首批 `QueryCharacterData` 成功、`AddUserOpenInfo` 入表；`GetPlayData` 起逐档失败 | 代码 `CharacterDataProcessor.cs:165-178` + `src/GameSrv/Services/PlayerDataService.cs:57-67` |
| 22:46:30–31 | 18 个账号应答匹配成功、进世界 | `conclusion.md` §2 |
| **22:46:39.058** | 首条 `FailCount≥50` WARN（loadbot19） | 日志 |
| 22:46:39–59 | 990 行 WARN / 518 唯一账号；每档 ~11–13 条入队（D1 误删同步进行） | 日志 |
| **22:46:58.077** | **首个 `:543` 越界**（`Q ≥ ⌈N/2⌉+1` 首次成立，N≲21） | 日志 |
| 22:46:59.138 | 最后一条 WARN ⇒ 列表已空 | 日志 |
| **22:46:58–22:51:38** | 1271 次同栈异常、220.7ms 节拍、全程无其他异常 | 日志 |
| 22:47:26–46 | bots.log 侧 1000 条「游戏服务器[127.0.0.1:17000]关闭连接」 | `conclusion.md` §2（bots.log） |
| 22:50:16.989 | RunGate 897 条 `断开链接`（停栈） | `RunGate.out.log` |
| 22:51:38.425 | 最后一条异常 = GameSvr 日志末行（停栈） | 日志尾 |

因果结论：

- **上游同源**：DBSrv「获取玩家记录」应答匹配失败（A2 结论 §3）⇒ `GetPlayData` 恒 false ⇒
  `FailCount` 在 220ms 档上单调到 50 ⇒ **同一批条目**既产生 WARN 波，也把 Q/N 推到 D2 条件。
  断连的**观测**（22:47:26–46）比首抛晚 28s，是网关侧对已死会话的超时收尾，**不是** OOB 的后果，
  **也不是** GameSvr 发出的（`SendOutConnectMsg` 是桩，§0-4）。
- **OOB 不依赖断连**：触发只需 Q 与 N 的比例；本案断连只是上游失败的平行结果。
- **OOB 的独立后果**从 22:46:58 持续到停栈：每档加载段中断、D4 的尾部阶段全跳。

## 6. 判定：oracle 缺陷 vs 装置触发；hook 影子是否必需

- **oracle 缺陷（主判定）**：D1–D4 全在 `src/GameSrv/Word/WorldServer.cs` 内，与装置无关；
  最小实例 `N=Q=2` 在**安静服**（同时两人登录、恰两人在册）即可触发，日常风险真实存在。
- **装置的角色（放大器，非触发源）**：tier-1000 + 应答匹配失败制造了「大批条目同档到 50 +
  在册表被 D1 收缩到小于 2Q」的组合，使 D2 从「小概率」变「必现」；即使没有装置，
  D1 的静默丢登录也在每个处理档发生（只是通常无异常、不易察觉）。
- **hook/影子是否必需：不需要。** A2 的 C# 影子 pin `93df6b8e2` 与 `118c09048` 在本文件上
  **无 diff**（`git diff 93df6b8e2 118c09048 -- src/GameSrv/Word/WorldServer.cs` 空），
  本缺陷路径不经过任何对拍 hook / golden 装置 ⇒ A2 现象可原样归到 oracle 源码。

## 7. 复现方案（窗口项，标注「待排」）

> C# 零改动；下面三案都只在**装置层**（脚本/独立工程/已有栈）动手。窗口期纪律照旧：
> 排队等窗口、独占端口、结束后杀进程并核端口。

**方案 C（离线确定性，先做）**：在仓外新建独立控制台工程（如 `E:/UserTemp/removeat-repro/`，
不进 `src/`），逐字节复刻 `WorldServer.cs:496-545` 的两段循环与 `List<UserOpenInfo>`/`List<int>`
类型，用可观察的整数表代替真实对象：
- `N=2, Q=2` ⇒ 期望 `ArgumentOutOfRangeException`（`index=1 ≥ Count=1`）；
- `N=4, Q=3` ⇒ 同（`index=2 ≥ Count=2`）；
- `N=4, Q=2` ⇒ 不抛，但断言「被删的是表头两条而不是队列记录的索引」⇒ 证明 D1；
- `N=990, Q=990` ⇒ 断言「恰好删 ⌈N/2⌉ 条后抛」，与 §3 公式逐位吻合。
产出：退出码 + 四组断言输出，作为最小触发集的机检证据。

**方案 A（真机最小，安静栈）**：空栈起 C# 服务端，用两个已有角色、**同一加载档**完成
`QueryCharacterData → GetPlayData`（两条查询在同一个 200ms 档内都成功），使 `N=Q=2`：
- 判据 1：`GameSvr.out.log` 出现 `[Exception] WorldServer::ProcessHumans -> Ready, Save, Load...`
  + `RemoveAt` + `WorldServer.cs:line 543`；
- 判据 2：首条之后以 ~220ms 节拍持续（每档一条），直到停进程；
- 判据 3（玩家可见后果）：首抛之后**再登录一个新账号**，它不会进入世界（`SetGateUserList` 被跳过；
  客户端/网关侧表现为进图无响应、随后被网关超时关闭）；
- 判据 4：重启 GameSvr 后异常消失、登录恢复正常（证明状态是进程内字段，D3 复位）。
- 风险：两条登录若跨档完成（`N=1,Q=1` 两次）不会抛，需重试或用方案 B。

**方案 B（A2 形状，恒触发）**：3–5 个账号，构造「查询发出但应答匹配不上」的既有失败形态
（A2 的 DBSrv 应答匹配失败；**不要**用「停 DBSrv」，那会走 `CharacterDataProcessor.cs:167`
的 `LoadRcd` false 分支、根本不建 `UserOpenInfo`、进不了本缺陷）。等 ≥3 条同档到 50（约 11s）
⇒ `N=Q≥3` ⇒ 抛。判据同方案 A 1/2/3/4。

三案的窗口产物登记：`GameSvr.out.log` 首/末异常行 + 节拍分布 + 新登录失败证据 + 重启对照。

## 8. 登记与后续

- **登记「原版不可用/缺陷」表（A29）**：已在
  `E:/OPC/docs/handoffs/oracle-broken-features-20261205.md` 末尾追加 §6（2026-12-08 追加，
  A 类第 29 项：`ProcessHumans` 删除环位置当索引 + 越界 + 异常后队列永不清；玩家可见 = 静默丢登录、
  首抛后新登录进不了世界、踢人/金币表失效）。原表 12-05 的「28 项」计数按历史保留不改。
- **A2 结论勘正建议**（`conclusion.md` §2/§3，不改历史文件时以本文件为准）：
  ① 990 = WARN 行数、518 唯一账号；② 断线帧是桩、1000 条关闭不是 GameSvr 发出。
- **Rust**：无对位、无动作（§0-5）。
- **未核 / 限制**：未做进程内只读探针（card 允许「加只读探针或从日志推断」，本卡取后者，
  以满足 C# 零改动；若需直接快照，窗口内用 `dotnet-dump` 取两字段值，属装置层另排）；
  断连来源（网关侧超时）未定源；真机复现未做（窗口项）。

## 9. 复核方法（可重放）

- 代码锚：`sed -n` 逐段重读 `WorldServer.cs:481-579`、`Threads/UserProcessor.cs:1-40`、
  `Threads/CharacterDataProcessor.cs:120-180`、`src/GameSrv/Services/PlayerDataService.cs:55-90`、
  `src/M2Server/Net/TCP/TCPNetChannel.cs:388-402`。
- 日志：`grep -c` 计数；`awk` 提取时间戳算间隔/每秒分布；`grep -o 'loadbot[0-9]*' | sort -u` 去重；
  `RunGate.out.log` 按分钟直方图。
- 影子一致性：`git diff 93df6b8e2 118c09048 -- src/GameSrv/Word/WorldServer.cs`（空）。
- 历史：`git log -L 541,545:src/GameSrv/Word/WorldServer.cs`；`git log -S 'LoadPlayerQueue[i]'`（空）。
