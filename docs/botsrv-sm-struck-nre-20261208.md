# BotSrv `SM_STRUCK` NRE（`TimerAutoPlay` 未建即受击）— 定位、修复与牙

卡 `openmir2-botsrv-sm-struck-nre-258`（L）。A2 窗口（2026-12-08 22:46:44–22:50:14，tier=1000，
pin `c37f1e5f`）BotSrv `System.NullReferenceException at BotSrv.Player.RobotPlayer.DecodeMessagePacket`
**258 次**，PDB 指 `RobotPlayer.Operate.cs` 第 736 行（pin 的树；本分支在上方加 4 行注释后，同一语句在
`src/BotSrv/Player/RobotPlayer.Operate.cs:740`，SM_STRUCK 处理区）。`internal_errors=258` 使 A2
FIELDS 不能作结论（A3 ④ 同源）。

## 1. null 命中点

**`src/BotSrv/Player/RobotPlayer.Operate.cs:740` 的 `TimerAutoPlay.Enabled`**（`if (MShare.OpenAutoPlay && TimerAutoPlay.Enabled)`），
不是 `Actor.Abil.HP/MaxHP`：

- `Actor` 已在 `if (Actor != null)` 内；`Actor.Abil` 由 `TActor` 构造函数 `Abil = new Ability();` 初始化，不可能为 null。
- `MShare.OpenAutoPlay` 是 `static bool` 字段（`src/BotSrv/MShare.cs:1764`，**默认 true**），不可能为 null，
  且因此 `&&` 会继续求值第二项。
- `TimerAutoPlay` 是 **per-bot 字段**（`src/BotSrv/Player/RobotPlayer.cs:20`，声明无初始化器，默认 null）。创建点三处：
  `ClientGetServerConfig`（SM_SERVERCONFIG 处理，`src/BotSrv/Player/RobotPlayer.cs:6789`，创建在 :6793）；
  `EnsureAutoPlay`（`src/BotSrv/Player/RobotPlayer.cs:3559`，需 `MySelf != null` **且** `_inWorld`；生产唯一调用点
  `src/BotSrv/ClientManager.cs:239` 只对 `InWorld` 的 bot 调用）；`OpenAutoPlay`（`src/BotSrv/Player/RobotPlayer.cs:3581`，需 MySelf 非空，
  压测面没有调用点）。

## 2. 前置条件（A2 实测证据）

触发需要同时满足：

1. 该 RobotPlayer 的 `PlayScene` 里能解析出 `msg.Recog` 的 actor。actor 来源不止 `SM_LOGON(50)`（自己的 actor）：
   `SM_FEATURECHANGED(41)` / `SM_TURN(10)` / `SM_WALK(11)` 等广播在 `!_inWorld` 登录分支之后照常走
   `PlayScene.NewActor` ⇒ **没进过世界的 bot 也可能在场景里“看见”别人**；
2. `TimerAutoPlay == null`：既没处理过 `SM_SERVERCONFIG(11029)`，也没被 `EnsureAutoPlay` 建过
   （后者只对 `InWorld` 的 bot 调用——A2 `autoplay_skipped_pre_world = 271222` 证明绝大多数轮被跳过）；
3. 此时收到一条能解析出 actor 的 `SM_STRUCK(31)` 帧。

A2 运行面（`A2/v2-csharp-tier-1000/tier-1000/load_stats.ndjson` 末行 `ident_counts`）是硬证据：

- `11029 = 0`、`51(SM_NEWMAP) = 0`、`5008(SM_GAMEGOLDNAME) = 0` ⇒ **整轮没有任何 bot 处理过配置帧**
  （同一 RM_LOGON 批里的 NEWMAP/GOLDNAME 也都没到）；
- `50 = 18`、`52 = 18` ⇒ 18 个 bot 只拿到批中间的 SM_LOGON 段（本轮 `world_ok=18`，`in_world_pct=1.8%`，
  2018 次「进入游戏」只有 18 次 `SM_LOGON`）；
- `31 = 872`（SM_STRUCK 解码 872 帧）、`internal_errors = 258`，且 258 条栈**全部**是
  `Operate.cs:line 736`。
- 对照同栈健康轮（`90-w-b-500-360/R1`，500 bot）：`51 = 500`、`11029 = 500`、`5008 = 500`、`31 = 0`、
  `internal_errors = 0` ⇒ 配置帧正常时该行不可能命中；配置帧缺失是本轮 258 次的直接前提。
- 广播面也在场：`41 = 22265`、`10 = 22254`、`11 = 536` —— actor 可以由这些广播进场景，不要求先 `SM_LOGON`。

即：配置帧未到达不是「actor 未绑定/HP 缺失」，而是**自动挂机计时器尚未创建**。未建计时器 = 自动挂机
尚未开启，此时「受击小退」块本就无意义，属「不启用」而不是「必须执行」。

## 3. 修复（夹具侧，1 行）

`RobotPlayer.Operate.cs` SM_STRUCK 分支：

```csharp
if (MShare.OpenAutoPlay && TimerAutoPlay != null && TimerAutoPlay.Enabled) //  自己受人攻击,小退
```

- 等价性：`TimerAutoPlay != null` 时逐字节等价（只多一次非空判断）；`null`（配置帧未处理/丢失）时
  跳过小退块，但**受击的其余副作用照旧**——`GetMoveHPShow`（受 `g_gcGeneral[13]` 门）、
  `CanCancelAction/CancelAction`、`UpdateMsg(SM_STRUCK…)`、`Actor.Abil.HP/MaxHP` 落盘全部保留。
- 未把 `TimerAutoPlay` 提前到构造函数创建：那会把「自动挂机计时器已存在」的语义提前，属于另一处行为面
  （`src/BotSrv/Scenes/Scene/PlayScene.cs:1258` 等站点同族），本卡只收口 736 这一个命中点（既有先例 e9cd15dbf 同样按点位最小修）。

## 4. 红牙与证据

自检入口 `--selftest-recv-null-context` 新增 ⑦ 节（`src/BotSrv/RecvNullContextSelfCheck.cs`）：

- `null-struck-preconfig-no-recv-error` / `null-struck-preconfig-direct-no-throw`：SM_LOGON 已处理、
  `TimerAutoPlay == null` 时喂 `SM_STRUCK` ⇒ 不抛、census 三类全 0（修复前 = NRE，自检红）。
- `struck-config-enabled-relog`（防掩蔽）：配置已处理且 `Enabled` ⇒ `relog_on_struck +1`、
  `MyActor` 清空、`g_nAPReLogon=1` 照旧。
- `struck-config-disabled-hp-only`：配置已处理但 `Enabled=false` ⇒ 不小退、不抛，`HP/MaxHP` 仍落盘。

红→绿（同一交付树，先撤门控重建再恢复，恢复后 `cmp` 字节一致）：

- 撤门控：`FAIL null-struck-preconfig-no-recv-error delta null=1`、
  `FAIL null-struck-preconfig-direct-no-throw NullReferenceException @ …RobotPlayer.Operate.cs:line 740`
  （本分支注释占 4 行，同一语句在 A2 pin `c37f1e5f` 的 PDB 里是 `736`），`RECVNULL SELFTEST FAIL (2)`，rc=1；
  两个等价臂仍 PASS ⇒ 红只落在被修点位。
- 恢复：4 条新用例全 PASS，`RECVNULL SELFTEST PASS`，rc=0。
- 相邻自检全绿：`--selftest-leftworld-gate` / `--selftest-error-census` / `--selftest-decode-compat` /
  `--selftest-shared-state` / `--selftest-loadmetrics` / `--selftest-dispatch` 各 rc=0。

证据目录 `E:/UserTemp/botsrv-struck-evidence/`（`green.log`、`red-mutation.log`、`green2.log`、`adj-*.log`）。

## 5. 与 `openmir2-botsrv-recv-null-nre` 既有修复不重叠

- `e9cd15dbf`：只在 **SM_MOVEFAIL 分支入口**加 `MShare.MySelf == null` 门控（+ 对应自检用例）；
- `3c20e9847`：软关残留帧改 **per-bot `_leftWorld`** 类级门禁 + `relog_on_struck` 观测；
- 本条：**SM_STRUCK 分支的 `TimerAutoPlay` 字段**、前提是 **SM_SERVERCONFIG 未处理**（首次进世界前，
  `_leftWorld` 仍为 false，类级门禁不覆盖）；A2 二进制已含两笔前修（pin `c37f1e5f` 祖先校验通过）
  仍 258 次命中 ⇒ 实测不重叠。`git log -- src/BotSrv/Player/RobotPlayer.Operate.cs` 无任何提交触碰该行。

## 6. 窗口项与遗留

- 真机复验（窗口）：同负载（tier=1000，oracle 栈）下 `internal_errors → 0` 且 `SM_STRUCK` 量不变；
  若复跑仍出现 `11029 = 0`（配置帧缺失），那属于**另一个**夹具/链路缺陷（帧丢失），需另卡，
  不在本卡内掩盖。
- `TimerAutoPlay` 同族的其它未门控读点（`src/BotSrv/Scenes/Scene/PlayScene.cs:1258`、`src/BotSrv/Player/RobotPlayer.cs:4576/4626/4651`，
  行号按合并 `36cebcfa4` 后的树）当前都有前置（`TimerAutoMove != null`、`EnsureAutoPlay` 先建、或挂机循环）；
  本轮 A2 日志未命中它们，保持现状。
