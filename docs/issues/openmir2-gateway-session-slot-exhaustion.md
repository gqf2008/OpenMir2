# openmir2-gateway-session-slot-exhaustion —— 四问定性复核

> 状态：**只读定性完成（2026-12-08，分支 `card/gateway-slot-exhaustion`，pin `eba6f5562`）**——未改任何代码/参数。
> 触发：Round B 作废时 botfleet 观测到 login-gate/sel-gate 各「开始连接」恰好 2000 条、`SessionId` 单调到 2000。
> 本文件按卡面 issue 的四问逐条复核（独立读码 + 引 2026-11-17/19 归档）。
> 锚约定：**只写 路径+符号**，不写行号（高 churn 目录禁行号锚）；日志引用按时间戳。

## 0. 结论速览

| 问题 | 结论 | 与卡面 issue 的关系 |
| --- | --- | --- |
| Q1 分配 | login-gate：`sid` 每进程从 1 单调 `fetch_add`、永不重用；槽 = 线性首个空槽（oracle 有回写）。sel-gate：同样分配但**从无写回**（oracle 漏 `SessionArray[nIdx] = sessionInfo;`）⇒ 上限不可达。 | 与 issue 一致 |
| Q2 回收 | login-gate 只有「下行断链 `reset()`」与「空闲超时 `clear()`」两处；**正常客户端断开泄漏一槽**（照抄 oracle）。sel-gate 无占无还。 | 与 issue 一致 |
| Q3 池 | 三池独立、按进程：login 10_000 / sel 2_000（不可达）/ game 10_000（可注入；sid 空间 10⁴ 另有 D-18 fail-closed）。 | 与 issue 一致 |
| Q4 生产影响 | login-gate 确定缺陷：同进程**占槽总数**（泄漏槽 + 在场会话）达容量 10_000 ⇒ 拒绝一切新登录，直到下行断链/重启（常见形态下≈累计 10_000 次正常断开）。**「2000 后不再分配」已可归因**：那是累计连接数 + sid 永不重用的语义，不是槽耗尽。 | **补上 issue 的 unattributable 项** |

## 1. Q1 分配

### login-gate（`mir2-rs/bins/login-gate`）

- `sid`：`lib.rs` 的 `next_sid: AtomicU32::new(1)`，每 `accept` 一次 `fetch_add(1)`；进程内单调、**从不重用**。用 u32 是刻意选择（审计 B-3：避开 u16 回绕把新连接撞进泄漏中的陈旧槽 id）；理论回绕在 2³² 次连接，实际不可达。
- 槽选择：`slots.rs::SlotTable::alloc` = 线性找第一个 `None`；与 oracle `src/LoginGate/Services/ServerService.cs` 的 `ServerSocketClientConnect` 循环 + **回写** `clientThread.SessionArray[nIdx] = sessionInfo` 逐行对应。
- 准入顺序：`lib.rs::admit` = ① 满 ⇒ `Admission::Full`；② 下行未就绪 ⇒ `Admission::NotReady`；③ 否则 `Admission::Slot(table.alloc(..))`。`Full` 打 DBG「获取登陆服务失败。」并走 `rejected_loop`（**socket 留开**、不建会话；oracle 同形）。
- 观测：`record_admission` 每 100 次 accept 打 `LOGIN_GATE_ADMISSION total=… accepted=… full=… not_ready=… sid_max=…`（纯旁路，不改判定；牙 `admission_matches_oracle_branch_order`、`admission_counters_are_exclusive_and_line_every_100`）。

### sel-gate（`mir2-rs/bins/sel-gate`）

- `sid` 同构（`lib.rs` 的 `next_sid`）。
- 槽：`slots.rs::SlotTable::select(&self)` **只读**（类型上禁止写回），照 oracle `src/SelGate/Services/ServerService.cs` 的 `ServerSocketClientConnect` 循环——**该循环漏了 `SessionArray[nIdx] = sessionInfo;`**（与 LoginGate 同段代码的唯一差别）⇒ 运行期数组恒为空、每次都返回 `Fresh`；`MaxSession = 2000` 与「全满取最后陈旧槽」分支**在 oracle 里不可达**（构造级用例 `selection_never_fills_slots_because_oracle_does_not_write_back` 钉住）。

### game-gate（`mir2-rs/bins/game-gate`）

- 独立第三套：`SessionSlots`。`SessionId` 是 4 位十进制空间 `SESSION_ID_SPACE = 10_000`，`claim_sid` 撞号顺序避让；空间耗尽 fail-closed（`GAME_SID_EXHAUSTED` + ERR），是相对 oracle「同线撞号覆盖」的**有意偏离 D-18**（另卡 `openmir2-sessionid-exhaustion-fail-closed`）。
- 槽满分支照 oracle：**不拒绝新连接**，借最后一个非空槽的 `SckHandle`。`MAX_SESSION = 10_000`，可用 `MIR2_GAME_GATE_MAX_SESSION` 注入（仅测试面）。

## 2. Q2 回收

### login-gate 只有两条回收路径

1. **下行断链**：`downstream_loop` 退出后 `SlotTable::reset()` 全清（oracle `src/LoginGate/Services/ClientThread.cs` 的 `ClientSocketDisconnect` 把 `SessionArray[i]` 全部置 null）。LoginGate 不自动重连 ⇒ 链路断开是终态。
2. **空闲超时**：`TimeoutAction::SendOutOfConnection` / `TimeoutAction::Close` 分支 `SlotTable::clear(slot_index)` 单槽（oracle `src/LoginGate/TimedService.cs` 的 `ProcessDelayMsg`：`success` 才 `SessionArray[j] = null`）。

### 正常客户端断开**不清槽**（泄漏）

- `client_loop` 尾部注释：「槽位**故意不清**：C# `ServerSocketClientDisconnect` 只 `CloseSession`，从不触碰 `SessionArray`」；`slots` 模块头同述。
- 牙：`normal_disconnect_leaks_slot`（断开后槽仍占；任何「断开即清」改动会红）。
- **为什么超时扫描救不了陈旧槽**：oracle `TimedService.ProcessDelayMsg` 用 `session.ConnectionId` 反查会话，断开后 `GetSession` 返回 null ⇒ `continue` ⇒ 陈旧槽**不进超时扫描**；`RestSessionArray`（下行**重连**时调用）也只把 `ConnectionId`/`ClientIP` 清空、**不置 null**，槽仍算占用。
- 结果：每次正常断开永久占 1 槽，直到**下行断链**（全清）或**进程重启**；空闲超时只能回收「仍活着但超时」的会话。

### sel-gate

- 没有任何写回 ⇒ 既不会占也无需还；`RestSessionArray` 只清 `SocketId`/`ClientIP`；`CleanOutSession` 只改局部变量。

### game-gate

- 客户端断开回收（oracle `src/GameGate/Services/ServerService.cs` 的断开路径）；`RestSessionArray` 只把会话摘出空闲清理面、不清会话本身。

## 3. Q3 池

| 网关 | 槽容量 | SessionId / 键 | 回收 | 备注 |
| --- | --- | --- | --- | --- |
| login-gate | 10_000（`src/LoginGate/GateShare.cs` 的 `MaxSession`；`slots.rs::MAX_SESSION`） | 进程内单调 u32（`next_sid`） | 仅下行断链 / 空闲超时 | 正常断开泄漏 |
| sel-gate | 2_000（`src/SelGate/Services/ClientThread.cs` 的 `MaxSession`；`slots.rs::MAX_SESSION`） | 进程内单调 u32 | —（无占） | 上限不可达（oracle 漏写回） |
| game-gate | 10_000（`lib.rs::MAX_SESSION`；`MIR2_GAME_GATE_MAX_SESSION` 注入） | 4 位空间 10_000（`claim_sid`；D-18） | 客户端断开 | 槽满借宿主（oracle 覆盖语义） |

三池互不共享，且本栈**每角色独立进程**（attempt4 归档 `10-run/stack2b-logs/` 中有 login-gate/sel-gate/game-gate 各自的 `.out.log`）。

## 4. Q4 生产影响与「2000」归因

### 4.1 确定缺陷（照抄 oracle，本卡不改）

- login-gate 的 `is_full` 判据是**占槽总数（泄漏槽 + 在场会话）**达到容量 **10_000** ⇒ 所有新登录走 DBG「获取登陆服务失败。」+ `rejected_loop`（socket 留开），直到下行断链或进程重启。正常断开每次泄漏 1 槽；在「无空闲超时回收」的常见形态下，约等于累计 10_000 次正常登出（在场会话同样占槽，空闲超时回收会推迟阈值）。
- 10k 实验逼近边界：单进程 `accepted = 10_000`、`full = 0`（`LOGIN_GATE_ADMISSION` 末行）；在**占槽保持 10_000、期间无空闲超时回收**的前提下，第 10_001 个才会 `Full`（判定是 `alloc` 之前的 `is_full` 计数逻辑，已有构造级用例覆盖，不需要真机负例）。
- 生产可达性取决于进程寿命内的正常登出次数（即占槽累计速度）；这是 oracle 既定行为，按「行为等价优先于修 bug」不修，仅登记风险。

### 4.2 「2000 后不再分配」——可归因，非耗尽

- **现场**：`E:/UserFleet/evidence-w30-20261117-1455/`（两轮 `summary-1000-w30a/w30b`；同一 login-gate 进程 `已启动` = 1；`logs/login-gate.out.log` 有 **2000 条「开始连接」** + 2000 条 `SessionId=` 断连行，最大 `SessionId=2000`；sel-gate 同日 2000 条）。该轮早于准入观测补丁（`8c418ba60`，2026-11-17 15:00 提交），日志无 `LOGIN_GATE_ADMISSION`，当时看不到 `full`。
- **补丁后同规模 / 更大规模归档**（全部 `full = 0`）：
  - `evidence-w33-20261117-1712`：`LOGIN_GATE_ADMISSION total=2000 accepted=2000 full=0 not_ready=0 sid_max=2000`；sel-gate 2000 条「开始连接」、`禁止连接` 0。
  - `evidence-w34-20261117-2030`：同上（`total=2000 … sid_max=2000`）。
  - `evidence-w35-20261117-2048`：`total=5000 accepted=5000 full=0 not_ready=0 sid_max=5000`（单进程）。
  - `evidence-10k2-exp-1-20261119-1700`、`evidence-10k-m9-r1-20261119-2135`：单进程 `total=10000 accepted=10000 full=0 not_ready=0 sid_max=10000`。
  - 全部 login-gate 日志的「禁止连接 / 获取登陆服务失败」计数为 0；归档内**无任何 `full>0`**。
- **读法**：`sid_max` 是**本进程累计连接数**（`sid` 每连接 +1、永不重用），不是剩余/上限读数。两轮 1000+1000 ⇒ 恰好 `sid_max=2000`；w33/w34 改成一波 2000 ⇒ 同样 `sid_max=2000`；w35 一波 5000 ⇒ `sid_max=5000`。所谓「2000 后不再分配」= **该轮连接结束**，不是分配停止。
- **Round B（w30b）失败相位**：`by_phase.play = 999`、`sel_chr = 1` ⇒ 连接已被 login-gate 接受，失败发生在进入游戏之后的下游（另案），与 login-gate 槽无关。
- 因此卡面 issue 给出的三种定位手段已由现有归档完成：② 准入计数（accepted/full/sid_max）+ ③ fixture 侧总连接数（2000 = 发连总数）；①「第三轮 1000」被 w35 / 10k 的更大规模现场更强地替代。

### 4.3 残余未知（不影响本卡结论）

- 10_000 阈值无生产长跑实测（构造级注入 `SlotTable::with_capacity` 已覆盖边界语义）。
- sel-gate「上限不可达」依赖 oracle 漏写回；若上游 oracle 修复，本仓需按行为等价基线跟随。
- game-gate 的 10⁴ 键 fail-closed 属 D-18 有意偏离，见专卡。

## 5. 复现（只读）

```bash
grep "LOGIN_GATE_ADMISSION" <run>/logs/login-gate.out.log | tail -1
grep -c "开始连接" <run>/logs/login-gate.out.log
grep -c "禁止连接\|获取登陆服务失败" <run>/logs/login-gate.out.log
```

- 归档根：`E:/UserFleet/`；w30 另作「两轮同进程」例证（`已启动` = 1）。
- 本文全部代码锚为 path+symbol；日志按时间戳引用。

## 6. 与卡面 issue 的差异

- Q1–Q3 无差异（复核同意）。
- Q4：issue 的 `unattributable`「2000 无法从代码判定」**现可关闭**——依据 §4.2；建议后续状态条目在卡面注记「已被 w33/w34/w35/10k 归档归因」，不再需要专门的确认轮。

## 7. 已知问题登记（送 Owner 已知问题清单）

**KI：login-gate 正常断开会话槽泄漏 ⇒ 占槽总数达 10_000 后拒绝一切新登录**

- **现象（网关可见事实）**：同一 login-gate 进程的**占槽总数（泄漏槽 + 在场会话）达到 10_000** 之后，**所有后续登录在网关入口被拒**——网关侧可直接观测：DEBUG「获取登陆服务失败。」+ socket 留开但不建会话（`rejected_loop`，后续入站只打 WRN「非法攻击」）。客户端观感（**推断**，本轮未实测）：登录连接反复失败/卡住。
- **触发条件**：单进程的**占槽总数（泄漏槽 + 在场会话）达到 10_000**，且其间没有发生「下行（LoginSrv）断链」或「进程重启」。正常断开每次泄漏 1 槽 ⇒ 常见形态下约等于累计 10_000 次正常登出；空闲超时只能回收「仍存活但超时」的会话（会推迟阈值，不消除泄漏），救不了已断开留下的陈旧槽。
- **根因（oracle 行为，照抄）**：oracle `src/LoginGate/Services/ServerService.cs` 的 `ServerSocketClientDisconnect` 只 `CloseSession`、不写 `SessionArray`；`src/LoginGate/TimedService.cs` 的 `ProcessDelayMsg` 以 `ConnectionId` 反查会话，断开后查不到 ⇒ 陈旧槽永不清理。本仓 `mir2-rs/bins/login-gate/src/slots.rs` 按行为等价照抄，牙 `normal_disconnect_leaks_slot` 钉住。
- **影响面**：仅 login-gate 角色进程；sel-gate 上限不可达、game-gate 断开即回收，不受影响。生产可达性 = 进程寿命内占槽总数是否累计到 10_000（正常登出为主因）。
- **处置**：本卡不改（行为等价优先于修 bug）；运维缓解（周期重启 login-gate 或阈值告警）按总监安排另开卡。
- **证据**：§4.2 的 10k 实验单进程 `accepted=10_000 full=0`（阈值边界现场）；在占槽保持 10_000 且无超时回收时，第 10_001 个走 `Admission::Full` 的分支已有构造级用例覆盖。

## 5. SessionId 空间耗尽 fail-closed（卡 `openmir2-sessionid-exhaustion-fail-closed`，2026-12-11 复核）

实现落在 master `caf4c55bb`（2026-12-07，A1/A3/D-18 订正）；本节是 2026-12-11 的 A1–A6 复核记录与补强，不改行为。

- **A1 不覆盖既有会话**：`SessionSlots::allocate` 在**占槽之前**调 `claim_sid`；10_000 键用尽 ⇒ 返回 `None`，
  `accept_loop` 记录 ERR 后**关闭新连接**（`continue` 发生在路由/键登记之前，`route_owner`/`sessions` 不动）。
- **A2 客户端可见面**（真机确认**待窗口**）：冻结客户端协议没有「服务器已满」消息 ⇒ 新客户端看到的是
  **服务端关闭连接**（不静默：网关两行 ERR，一行带 `占用数/空间/candidate`，一行带 `peer/socket`）。
- **A3 遥测**：`GAME_SID_EXHAUSTED` 并入 `GAME_GATE_ADMISSION` 行（`sid_exhausted=`），ERR 含占用数/上限/被拒 candidate。
- **A4 牙**：`session_slots_sid_exhaustion_fails_closed`（拒绝、不占槽、键集合不变、计数 +1、腾键恢复）；
  2026-12-11 补 `session_slots_exhaustion_rejection_keeps_existing_route_identity`（槽表 handle↔sid 逐项不变、
  既有 sid 仍命中自己的槽 ⇒ 路由身份未错位）。
- **A5 零变化**：2026-12-11 补 `session_slots_non_exhausted_path_unchanged`（非撞号候选原样、常规 allocate 形不变、
  槽满借用不占键、拒绝计数不涨）。
- **A6**：whitelist D-18 行尾的 2026-12-07 订正即本行为；本条不取新号。
- **回退点**：`SessionSlots::claim_sid` 的 `Option` 形——恢复 oracle 覆盖语义 = 耗尽分支改回 `Some(candidate)`。
