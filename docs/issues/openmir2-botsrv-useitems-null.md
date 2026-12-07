# 卡 openmir2-botsrv-useitems-null — UseItems 全 null 与 202/203 消费点判空

- 状态：已交付待审（tier L；分支 `card/botsrv-useitems`，基线 `546ac6b33`）
- 写集：`src/BotSrv/**`、`docs/**`（BotSrv 是客户端夹具；服务端与 oracle 未动）

## 1. 缺陷

`MShare.UseItems = new ClientItem[14]` 初始化成全 null，而 202（SM_DELITEM）/203（SM_UPDATEITEM）
处理分支遍历全部 14 槽直接解引用 `.Item.Name`。服务端只发非空槽，所以「没发过的槽」恒为 null：
任一 202/203 帧都会在第一个 null 槽 NRE，被 `RunPacketGuard` 计进 `recv_packet_null`
（每帧 1 条、不构成计数回归），物品交互流程实际不可用。

## 2. 对照与根因

- 冻结客户端在 ClMain.pas:12588-12608 先对 14 槽 FillChar：空槽是**零值记录**（Name 为零长串），
  不是 nil；
- oracle 服务端 `src/M2Server/Player/PlayObject.Base.cs:1019` 的 SendUseItems 只发 `Index > 0` 的非空槽，
  空槽永远不会从线上补回；
- BotSrv 侧 `InitClientItems`（`src/BotSrv/MShare.cs:2432`）是空壳（FillChar 全注释），
  202/203 消费点无判空：`src/BotSrv/Player/RobotPlayer.cs:5476`（203）、
  `src/BotSrv/Player/RobotPlayer.cs:5524`（202）、`src/BotSrv/Player/RobotPlayer.cs:5565`（709）。

## 3. 修复

1. **初始化对齐 FillChar**：`UseItems`（`src/BotSrv/MShare.cs:1672`）、`g_TIItems`、`g_spItems`
   用空槽工厂初始化——非 null、`Item.Name` 恰为空串（`Name != ""` 是既有「有物品」口径，
   null 会被误判成有物品）。
2. **幂等填充**：`InitClientItems` 每次 `new RobotPlayer()` 都会跑，而这几张表是跨假人共享的
   进程级静态表 ⇒ 只补 null 槽、不重建（重建会冲掉别的 bot 已穿上的物品）。
3. **消费点判空**：202/203/709 的槽循环加 `!= null`；203 分支对 `MShare.g_SellDlgItem`
   补判空（默认 null，原样解引用同样 NRE）。

## 4. 牙与证据（`BotSrv.exe --selftest-useitems-null`）

走真实收包链路 `ClientManager.ProcessOnePacket` ⇒ `RobotPlayer.ProcessPacket`：

- ① 初始化后 14 槽 / 2×2 临时槽均为非 null 空串；`InitClientItems` 幂等（已有物品槽不被冲掉）；
- ② 空槽帧：202/203 到达时 UseItems 全 null（旧形态）⇒ 不抛、`recv_packet_null/other/index` 不涨；
- ③ 空 621 帧（空 body / 只有 index）⇒ 不抛、槽不变；
- ④ 真实 621 帧 ⇒ 只写发来的槽（slot 3），其余保持空槽；
- ⑤ 真实 203 帧 ⇒ 命中槽替换；`g_SellDlgItem` 为 null 时走判空；非 null 时照旧替换；
- ⑥ 真实 202 帧 ⇒ 命中槽 Name 清空、槽对象仍在。

红→绿（原文在 `E:/UserTemp/botsrv-useitems-evidence/`）：

- 修复前：`USEITEMSNULL SELFTEST FAIL (11)`，rc=1；空槽 202/203 帧 `delta null=1`；
- 修复后：`USEITEMSNULL SELFTEST PASS`，rc=0；全部 `delta null=0 other=0 index=0`。
- 变异（改坏必红，逐个还原后复绿）：删 FillChar 填充 ⇒ 12 FAIL；删槽判空 ⇒ 2 FAIL（②）；
  删 `g_SellDlgItem` 判空 ⇒ 2 FAIL；删 `g_TIItems` 填充 ⇒ 6 FAIL。
- 邻近自检无回归：scene-null / recv-null-context / decode-compat / shared-state / leftworld-gate 全 PASS。

## 5. 未做 / 遗留

- `ItemArr`、`DealItems` 等其它槽位本卡不 Fill（202/203/621 分支不消费）；需要时另开卡。
- 真机 A4（空载 200 档 `recv_packet_null=0`）属窗口批；本 L 级卡未占窗口。
- 观察（未改）：`src/BotSrv/Player/RobotPlayer.cs` 的 MouseTimerTimer 耐久告警循环
  以 `UseItems.Length` 作首下标（14 越界）⇒ 打开 `g_gcGeneral[1]/[9]` 时首轮 AOORE；
  与判空无关，建议另开卡。
