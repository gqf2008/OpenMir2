# botsrv-recv-null-nre —— 独立复验（openmir2-2e，2026-12-08）

> 状态：**基线已含修复 ⇒ 本卡转独立复验**（只读码 + 门禁实跑，未改产品代码；docs-only 交付）。
> pin `467a0b046`（= walgit master tip），分支 `card/botsrv-recv-null-nre`。
> 锚约定：path+symbol，不写行号；日志引用按时间戳/行范围。

## 0. 结论速览

- 卡面 NRE（`SM_MOVEFAIL` → `ActionFailed` 首行 `MShare.MySelf.m_boUseCboLib`）**在 master 已被两笔修复覆盖**：
  - `e9cd15dbf`（2026-11-23 11:30）：`RobotPlayer.Operate.cs` 的 `SM_MOVEFAIL` 分支入口加 `if (MShare.MySelf == null) break;`（与「丢弃该帧」等价）；`--selftest-recv-null-context` 新增 movefail 用例。提交内红→绿：撤门控 2 FAIL/rc=1，恢复 42 PASS/rc=0。
  - `3c20e9847`（2026-11-23 12:04）：per-bot `_leftWorld` 类级门禁——`AppLogout` 置位、`DecodeMessagePacket` 世界 `switch` 之前单点 `return`，把「软关/小退后的残留世界帧」整段丢弃；新自检 `--selftest-leftworld-gate`（L1–L7b；L7c 为注释级位置约束）。
  - 本卡 issue 建于 2026-11-22，早于两笔修复；同族卡名 `openmir2-botsrv-movefail-recv-null` / `openmir2-botsrv-recv-null-residual` / `openmir2-botsrv-recv-null-leftworld-gate`。
- **根因（对本卡归档的解释）不是显式软关**：1z-2350 的 bots.log 无「软关 / M1SOFTCLOSE / AppLogout」行；实际触发面是 **`SM_STRUCK` 自己受击 → `AppLogout()`**：`MShare.OpenAutoPlay` 默认 true（`MShare.cs` 的 `OpenAutoPlay`；服务器配置处理 `ClientGetServerConfig` 里再置 true），`RobotPlayer.Operate.cs` 的 `SM_STRUCK` 分支在自受击时调用 `AppLogout()`（同点已计 `relog_on_struck`）；`AppLogout → PlayScene.ClearActors()` 把本 bot 的 `MyActor` 置 null（并清 `MShare.MySelf`）⇒ 紧随其后的残留/在途 `SM_MOVEFAIL`（ident 28；「跑向目标怪物」期间最高频的自身帧）进世界分支时 `MShare.MySelf == null` ⇒ `ActionFailed` 首行 NRE。攻击波次越多、受击小退越多 ⇒ 6→37→145 的单调上升与窗口内受击密度一致（机制级解释；当时尚无 `relog_on_struck` 观测面，11-23 才加）。
- **负 TickCount 同族排除**：NRE 路径无 tick 哨兵比较——`ActionFailed` 仅在 `ActionFailLockTime = MShare.GetTickCount()` 处读时钟，解码/门禁无 tick 门。同族负 tick 自锁分别在软关武装（`4f5c0897b`）、动作探针（`b33be897c`）、loadgate rtime（`088147522`）修复，与本次 NRE 无因果。
- **玩家可见后果**：BotSrv 是压测夹具（非对外服务）。修复前：该 bot 的 MoveFail / 锁时间 / `ActionLock` 复位被 NRE 截断（`RunPacketGuard` 丢帧并计 `recv_packet_null`），两臂 NRE 量级不等时 tick/RSS 不可直接比。修复后：残留帧等价丢弃（零副作用、零计数）。

## 1. 复验依据（基线证据）

- 代码位置（symbol）：
  - `RobotPlayer.Operate.cs` 的 `SM_MOVEFAIL` 分支：`MShare.MySelf == null ⇒ break`，注释注明「改坏必红：--selftest-recv-null-context 的 movefail 用例」。
  - `RobotPlayer.Operate.cs` 的 `_leftWorld` 门禁（世界 `switch` 之前，L7c 位置约束：登录分支之后、换图块与 5 个 M3 只读钩子之后）。
  - `RobotPlayer.AppLogout()`：`PlayScene.ClearActors()` 之后 `_leftWorld = true`；`PlayScene.ClearActors()` 内 `RobotClient.MyActor = null` 与 `MShare.MySelf = null`。
  - `ClientManager.ProcessOnePacket`：per-packet 设置/恢复 `MShare.MySelf = client.MyActor`（卡 `openmir2-botsrv-myself-wiring-tooth` 的接线牙）。
- 自检用例名（可复核）：`null-movefail-direct-no-throw`、`null-movefail-no-recv-error`、`nonull-movefail-side-effects-and-send`；`L6-relog-on-struck-counts-and-clears-actor`（drelog=1、myActorNull=True、census=(0,0,0)）、`L6b-applogout-sets-leftworld`。
- 归档：`E:/UserTemp/l25-slice/1z-20261122-2350/tier-1000/bots.log`（NRE 栈 71242–71247；全文件「软关」0 行）；1z/4a/2z 计数见 issue。

## 2. 门禁实跑（2026-12-08，本机，窗口已全解）

- `dotnet build src/BotSrv/BotSrv.csproj -c Release`：**0 个错误**；13 个警告（既有 CS0164/CS0169/CS0414/CS8632/CA1416，与本卡无关）；用时 ~4.3s。
- `BotSrv.exe --selftest-recv-null-context`：**rc=0，42 条 PASS**，末行 `RECVNULL SELFTEST PASS`；关键三条：
  - `RECVNULL PASS null-movefail-direct-no-throw no-exception`
  - `RECVNULL PASS null-movefail-no-recv-error delta null=0 other=0 index=0`
  - `RECVNULL PASS nonull-movefail-side-effects-and-send tx=-1 ty=-1 cbolib=False sent=True`
- `BotSrv.exe --selftest-leftworld-gate`：**rc=0，`LEFTWORLD SELFTEST PASS`**（L1–L7b，共 11 PASS；L7c 为注释级位置约束、无运行用例；L6 即「受击小退清 actor + census 零增长」）。
- 两个自检均**不起服务/不连端口**。

## 3. 遗留（建议另卡，不在本卡改）

1. 卡面方向③「`DecodeMessagePacket` 入口的包 id/长度观测缝」未实现：`RunPacketGuard` 的异常日志只有堆栈。NRE 已门控后其价值降为诊断增强，建议并入 BotSrv 错误普查改进卡。
2. 其余世界分支并非全部有分支级 null 门控，软关/小退族靠 `_leftWorld` 类级门禁兜住；**若将来新增「MyActor 置空但不走 AppLogout」的路径**，需同步扩门禁或补守卫（e9/3c 提交内的约束原文）。
3. 1z vs 2z 差异（145 vs 0）未做逐窗归因；`relog_on_struck` 自 11-23 起可量化，建议后续窗口顺带采集。

## 4. 处置建议

本卡**不新增代码**：基线已修（`e9cd15dbf` + `3c20e9847`），独立复验全绿（build 0 err、两自检 rc=0）。建议以「已修复 + 本复验」收口；若需保留交付物，即本文档。
