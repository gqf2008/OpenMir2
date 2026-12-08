# A2 oracle 臂「获取玩家数据失败」诊断（990 条 WARN / 518 个唯一账号）

- 卡：`openmir2-csharp-gamesvr-db-answer-mismatch`（issue entry `5d104347`，L，window_required=true）
- 执行人：openmir2-29（principal `openmir2-29`）；**只读诊断，C# 零改动**
- 输入：A2 窗口实测（pin master `118c09048`；C# 影子按 `93df6b8e2` 构建；BotSrv 冻结件 `c37f1e5f`），证据根 `E:/UserFleet/evidence-a4-window-20261208/A0-w-a-parity/60-phase2/A2/`
- 源码锚点均取 master `118c09048` 树

## 0. 结论（三选一）

**判定：oracle 行为（C# 实现既定语义，装置以 1000 并发触发）。**

- **不是装置不匹配**：DBSrv 侧 995/995 全回、`load_responded_fail=0`、watchdog `slow=0`（max 426ms）；DB 里 999 个 loadbot 角色在册；MySQL 连接 15/151、`Connection_errors_max_connections=0`。装置（hook 影子、端口、账号、DB 路由）全部按预期。
- **不是应答解码/匹配错配**：`QueryId`、`Sign`（低 16 位 = `queryId ^ 170`）、`Ident=1100`、`Recog=1`、`ChrName` 的 Encode/DeCode、`ServerIndex`（该应答根本不含此字段）逐项核对一致（§1）；且有 18 条同一路径成功穿过全部校验。
- **真实机理**：GameSvr 的 DB 应答**消费端**每 500ms 只处理 **1 条**（`CharacterDataProcessor` 500ms 周期 → `ProcessQueryQueue()` 单条出队），即 **2 条/s 的硬上限**；而 `ProcessHumans` 对每个用户 **50 × 200ms = 10s** 内拿不到 `LoadPlayDataMap` 条目就计「获取玩家数据」失败（WARN 共 **990 条 / 518 个唯一账号**，见 §3）。**连接不是 GameSvr 断的**：`SendOutConnectMsg` 是桩（只打「待实现」、不发断线帧，见 §3/§5）。1000 并发 ⇒ 10s 内最多消化 ≈20 条，实测 **18** 条进世界（§3 时间序）。
- 附带：`WorldServer.cs:543 LoadPlayList.RemoveAt(i)` 越界是**独立的 C# 缺陷**（有 `LoadPlayerQueue` 时每 200ms 抛一次，实测 1271 次），它把主循环打穿、放大故障，但不是进世界失败的首因。

> 结论口径：按本卡三选一 = **oracle 行为**；若项目目标是「C# 参考栈跑 1000 档」，则它同时是一条**容量缺陷**结论（需改消费者批量/频率与放弃阈值口径——本卡不改码）。

## 1. 逐字段对照表

### 1.1 选角段（CM_QUERYCHR → DBSrv → SM_QUERYCHR）
| 项 | DBSrv 产出 | 客户端/网关侧消费 | 一致 |
| --- | --- | --- | --- |
| Iden | `SM_QUERYCHR`（`UserService.cs:515`） | BotSrv 选角场景正常解析 | ✓（1000/1000 选角成功，bots.log「选择服务器/查询角色/选择角色」各 1000/999） |
| Recog | `nChrCount`（每账号 1） | 无校验 | ✓ |
| Body | `EDCode.EncodeString("name/job/hair/level/sex/")` | 正常切分 | ✓ |
| ServerIndex | **不参与**（characters 表 `ServerIndex` 全 0，无过滤） | — | 不适用 |

### 1.2 读人物段（选角后：GameSvr → DBSrv `DB_LOADHUMANRCD` → `DBR_LOADHUMANRCD`）
| 项 | DBSrv 产出（`src/DBSrv/Services/Impl/DataService.cs`） | GameSvr 校验/解码（`src/GameSrv/...`） | 一致 |
| --- | --- | --- | --- |
| `QueryId` | 请求原 id，回包 `requestPacket.QueryId`（`:357`/`:369`） | `respCheckCode = responsePacket.QueryId` 作为 `QueryMap` 键（`DataQueryServer.cs:199/213`） | ✓ |
| `Sign` | `MakeLong(queryId^170, Message+Packet+HeaderLen)`（`:377-380`） | 只比较低 16 位 = `queryId^170`（`DataQueryServer.cs:203-210`） | ✓（长度项两侧同源，比较时被忽略） |
| `Message.Ident` | `DBR_LOADHUMANRCD = 1100`（`:265`/`:273`） | 要求 `== Messages.DBR_LOADHUMANRCD`（`PlayerDataService.cs:150`） | ✓ |
| `Message.Recog` | 成功 `1`、失败 `nCheckCode<0`（`:265`/`:273`） | 成功路径要求 `nRecog == 1`（`:150`） | ✓（995 条 `load_responded_ok` 都是 Recog=1） |
| `Message.Tag` | 成功 `1` | 不读 | — |
| `Packet` | `LoadPlayerDataPacket{ ChrName=EncodeString(name), HumDataInfo }`（`:263-266`） | `DeCodeString(ChrName)` + 反序列化（`:152-154`） | ✓ |
| `ServerIndex` | 该回包**无此字段**；DB `characters.ServerIndex` 全 0 | 不按 ServerIndex 匹配 | ✓（卡面怀疑的 ServerIndex 错配不存在） |
| 编码 | `EncodeBuffer/EncodeString` | `DecodeBuff/DeCodeString` | ✓ |

## 2. 代码路径（master `118c09048`）
```
WorldServer.ProcessHumans()             src/GameSrv/Word/WorldServer.cs:487  每 200ms 一次
  └ GetPlayData(queryId)                :512 → PlayerDataService.cs:57      查 LoadPlayDataMap
     └ 失败 FailCount++                 :497-509，≥50（=10s）记「获取玩家数据失败」，随后 SendOutConnectMsg（桩：不发断线帧）
  └ LoadPlayList.RemoveAt(i)            :543  ← 越界异常（LoadPlayerQueue 非空时每 200ms 一次）

CharacterDataProcessor (PeriodicTimer 500ms)  src/GameSrv/Word/Threads/CharacterDataProcessor.cs:10
  └ ProcessReadStorage → LoadRcd         :166 → 发 DB_LOADHUMANRCD 请求
  └ PlayerDataService.ProcessQueryQueue() :146 → PlayerDataService.cs:136
       └ 每调用**只出队 1 条**（TryDequeue 一次），未就绪则 QueryCount++ 重新入队尾
       └ 就绪 ⇒ LoadPlayerDataMap.TryAdd(queryId, packet)   :152-156

DataQueryServer（DBSrv 回包接收）        src/GameSrv/Services/DataQueryServer.cs:196-221
  └ Sign 低 16 位校验通过 ⇒ PlayerDataService.Enqueue(respCheckCode, …)  :213；否则 LoadDBErrorCount++ :206/217
DBSrv 回包构造/签名                      src/DBSrv/Services/Impl/DataService.cs:263-280, :355-380
```
**吞吐算术**：消费 1 条/500ms = **2/s**；放弃阈值 50 次 × 200ms = **10s** ⇒ 单用户窗口内全服最多消化 ≈20 条。

## 3. 实测与推演对齐（证据）

1. **成功样本时间序**（`tier-1000/bots.log`「成功进入游戏」）：22:46:30.295 → 22:46:40.256，共 **18** 条，间隔 0.5–0.9s ⇒ 与 2/s 单条消费吻合。
   - 成功账号：loadbot 2/3/7/8/11/14/17/18/21/23/26/28/29/33/34/38/47/306（皆窗口最早入队的一批）。
2. **失败样本**：GameSvr 22:46:39.058–22:46:59.138 打印 **990 条**「获取玩家数据[loadbotN]失败」WARN，去重后**唯一账号 518**（重复 1–6 次/账号）；`FailCount` 起算时刻 ≈ 各自请求后 10s（首批请求 22:46:27，首批失败 22:46:39，吻合）。同一日志「待实现」990 条与 WARN 1:1——`SendOutConnectMsg` 是**桩**（`src/M2Server/Net/TCP/TCPNetChannel.cs:388-401`，`AddGateBuffer` 被注释）；bots 侧 1000 条「关闭连接」出现在首抛后 28s（22:47:26–46），RunGate 日志该时段无逐连接关闭行 ⇒ **关闭来源=网关侧超时、未定源，不作归因**。
3. **不是字段/数据差异**：
   - `mir2_test_db.characters` 有 999 个 loadbot 角色（`ServerIndex` 全 0），`characters_indexes` 7340 行。
   - 其中 122 个角色 `Level>0`，但**只有 17 个成功**（成功集里 loadbot306 `Level=0/MapName=NULL`，与多数失败账号同形却成功）⇒ 成功与否不由角色数据形态决定。
   - DBSrv `QueryChr` 对失败账号同样 `GetBy=True`→`GetQryChar=True`（如 loadbot943，`DBSrv.out.log` 22:46:46.043）。
4. **DBSrv 侧全好**：`load_request_seen=995 / load_responded_ok=995 / load_responded_fail=0 / db_conn_loadhumanrcd_decoded=995`，`slow_requests=0 slow_max_ms=0 conn_acquire_ms_max=49 query_exec_ms_max=426`（22:50:05 / 22:51:04 两行）。

## 4. 最小复现方案（真机窗口，不依赖 1000 假人）

装置：oracle 臂 + C# 私栈，单栈独占；参数 `-StackKind oracle -StackRoot E:/tmp/conformance/csharp-root -Port 17000 -SkipBuild -HoldSec 60 -Criteria "login,conn"`。

| 臂 | 参数 | 预期（2/s 上限判据） |
| --- | --- | --- |
| R0 对照 | `-Tiers 10` | 10/10 进世界（10×0.5s=5s < 10s 放弃窗） |
| R1 判别 | `-Tiers 40` | 进世界 ≈20（实测 18–20），其余 ≈20 记「获取玩家数据失败」WARN（连接关闭来源见 §5：网关侧超时、未定源）；DBSrv `load_request_seen/responded_ok≈40/40、fail=0` |
| R2（可选，需诊断构建） | 打开 GameSvr Debug 日志 | 「查询玩家数据任务ID」与「执行任务Id」速率 ≈2/s 直接可数 |

判定：R0 全进 + R1 ≈20 进/20 失败 ⇒ 「2/s 串行消费 × 10s 放弃」成立；R1 若全进或全败则回到本报告 §1 复核。
纪律：失败先取证（loadgate 输出、bots.log、DBSrv EntryTelemetry 行、GameSvr 日志尾部）再停栈，不重试刷绿；产物 `certification_eligible=false` 仅作卡面证据。

## 5. 建议（供总监裁）
1. 本卡按 **oracle 行为 + 容量上限** 收口：C# 参考栈在 1000 并发下的进世界上限 ≈2/s（10s 放弃窗内 ≈20 人）。
2. 若要让 C# 跑容量档，另开 **C# 修复卡**（消费者批量出队/提高频率；`FailCount/超时` 口径与「排队中」区分），C# 只读纪律不变、由具资格的改动线执行。
3. `WorldServer.cs:543 LoadPlayList.RemoveAt(i)` 越界另开 **C# 缺陷卡**（有 `LoadPlayerQueue` 时每 200ms 抛一次，实测 1271 次）。
4. 可选可观测性小卡：把 `LoadDBErrorCount` 周期打到日志（本轮无法直接证「签名丢弃=0」，只能由 18 条全路径成功反证）。

## 6. 证据索引
- `A2/conclusion.md`（§2 时间线、§3 根因证据链）
- `A2/v2-csharp-tier-1000/loadgate.out.log`、`loadgate.rc.txt=2`、`load_gate_summary.json`
- `A2/v2-csharp-tier-1000/tier-1000/{bots.log,bots_runtime.json,load_stats.ndjson}`
- `A2/v2-csharp-tier-1000/csharp-logs/{GameSvr.out.log,DBSrv.out.log,LoginSrv.out.log,LoginGate.out.log,SelGate.out.log}`
- DB 只读核对：`mir2_test_db.characters`（999 loadbot 角色 / 122 Level>0）、`characters_indexes`（7340 行）


## 7. 勘正（2026-12-08，依据 cc 只读诊断）

- 依据：`docs/issues/openmir2-world-removeat-oob-under-deny.md`（branch `card/removeat-oob-diagnosis` @ `43714af2e`；卡 `openmir2-world-removeat-oob-under-deny`，issue `09527a6e`）。
- ① 旧稿把 WARN 行数（990）当账号数；实为 **990 条 WARN、518 个唯一账号**（重复 1–6 次/账号）。
- ② 旧稿称连接由 GameSvr 发出断线帧；**不成立**：`SendOutConnectMsg` 是桩（`src/M2Server/Net/TCP/TCPNetChannel.cs:388-401`，只打「待实现」、`AddGateBuffer` 被注释）；关闭来源=**网关侧超时、未定源**。
- 不勘正：DBSrv 995/995/0、DB 999 个 loadbot 角色、GameSvr 消费端 2/s 硬上限（实测 18 人/10s）、`WorldServer.cs:543 RemoveAt` 越界 1271 次（cc 报告 D1–D4 为其本因，本装置把缺陷推到必现）。
