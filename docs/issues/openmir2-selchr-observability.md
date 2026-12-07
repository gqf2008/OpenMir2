# 卡 openmir2-selchr-observability — CM_SELCHR→SM_STARTPLAY 可观测性

- 状态：已交付待审（tier L；分支 `card/selchr-observability`，基线 `walgit/master 4a65bdaa4`）
- 写集：`src/DBSrv/**`、`mir2-rs/bins/sel-gate/**`、`docs/**`
- 不动协议、回包种类、业务分支；只加旁路计数与汇总行。

## 1. 目标

把「发出去多少 SELCHR / 有多少没回 525 / 卡在哪一阶段」变成可从日志直接机判的数，
且 1000 档下日志增量有上界（每 N 条一行，N 可配）。

判读口径（写死）：

- `DBSrv selchr_seen − (startplay_sent + startplay_fail)` = 无 525/526
  （= `selchr_no_reply`：会话失效支回踢线帧、双发支完全无回包，`selchr_no_reply` 单列）；
- `gate selchr_uplink − DBSrv selchr_seen` = 上行没到 DBSrv；
- `DBSrv (startplay_sent + startplay_fail) − gate (downlink_525 + downlink_526)` = 下行没到客户端。

## 2. DBSrv（C#）

`EntryTelemetry`（`src/DBSrv/Services/Impl/EntryTelemetry.cs`）新增五桶：

- `SelchrSeen()`：收到 `CM_SELCHR(103)`（含双发/会话失效）；
- `SelchrNoSession()`：会话校验失败 ⇒ `OutOfConnect`（回 `SM_OUTOFCONNECTION`），**不回 525/526**；
- `SelchrDoubleSend()`：`boChrQueryed == false` 的双发，**完全无回包**；
- `StartPlaySent()` / `StartPlayFail()`：`SM_STARTPLAY(525)` / `SM_STARTFAIL(526)` 发出数
  （原 `UserService` 私有计数迁入，原日志行 `525_sent=… 525_fail=…` 口径不变）。

汇总：`selchr_seen % N == 0` 时打一行
`[EntryTelemetry] selchr_seen=… startplay_sent=… startplay_fail=… selchr_no_reply=…`；
`SummaryLine()`/终值行同步带 `selchr_seen / startplay_sent / startplay_fail / selchr_no_reply`。
`N` = 环境变量 `MIR2_SELCHR_SUMMARY_EVERY`，缺省 100，非法/0 ⇒ 100，上限 1_000_000。

接线：`UserService` 的 `CM_SELCHR` 分支（收到 + 两个无回复分支）与 `SelectChr` 的 525/526 发送点。

## 3. SelGate（Rust）

新模块 `mir2-rs/bins/sel-gate/src/selchr_telemetry.rs`：

- 上行 `selchr_uplink`：`CM_SELCHR` 帧**通过全部丢弃门后、真正 `downstream.send` 前** +1；
- 下行 `downlink_525` / `downlink_526`：writer 任务对 DBSrv 回帧解码后按 ident 计数
  （写出的字节不变）；
- 汇总：每 N 条 SELCHR 相关事件一行 `[SelchrTelemetry] selchr_uplink=… downlink_525=… downlink_526=…`；
  N 来自 conf `[SelGate] SelchrSummaryEvery`（可选键，缺省 100；非法/0 ⇒ 100；上限 1_000_000）。

## 4. 牙

- C# `TestProject1/DBSrvEntryTelemetryTest.cs`：五桶互不串、`selchr_no_reply = no_session + double_send`、
  间隔解析边界、以及**源码接线牙**（五个调用点在 `UserService.cs` 各恰好一个；两个无回复桶各挂在
  `OutOfConnect` / `Double send SELCHR` 分支里）。`dotnet test --filter DBSrvEntryTelemetryTest`：
  15/15 通过，rc=0。
- Rust `selchr_telemetry` 模块单测：上行/下行分别计数、每 N 条汇总、非 SELCHR 帧不计数。
- Rust `forward_tests::observes_selchr_uplink_and_downlink`：真 `run_inner` + 假 DBSrv——
  `CM_SELCHR` 以 Data 到达 DBSrv ⇒ `selchr_uplink=1`；假 DBSrv 回 525 ⇒ 客户端收到且 `downlink_525=1`
  （删上行/下行 hook 必红）。

## 5. 未做

- 真机 1000 档读数（验收第 1 条）属下一轮窗口：本卡只交付仪器与离线牙。
- `CM_QUERYCHR/CM_NEWCHR/CM_DELCHR` 未加同款计数（卡面无要求；需要时另开）。
- DBSrv 侧未新增逐条 INFO；只有每 N 条一行与既有 525 行。
