# DelayCallProbe — 脚本延时跳转到点行为探针

卡 `openmir2-delaycall-followup` 阶段 1。用**真** `PlayObject.Run()`、真 `ScriptEngine`、真
`PlayObject` 字段，证实/证伪三件事：

1. 同一 `DelayGoto`/`DelayCall` 动作到点后，目标 label 在一次 `Run` 里跑几次（双触发？）；
2. `ClearDelayGoto` 能否取消 `DelayCall` 半边；
3. `TimeGotoNpc` 不是 `IMerchant` 时（`GuildOfficial`/`NormNpc`），该 tick 的后续检查是否被跳过。

观测手段：目标 label 每次执行 `GIVE 金币 1`（`ActionOfGiveItem` 的金币支），数 `PlayObject.Gold`；
字段直接读 `PlayObject` 公开属性（`IsTimeGoto`/`TimeGotoTick`/`TimeGotoLable`/`DelayCall`/
`IsDelayCall`/`DelayCallTick`/`DelayCallLabel`/`DelayCallNpc`）。

只读：临时目录写合成 `Market_Def` 脚本；不连 MySQL、不起 socket、不碰现网文件、不写仓库。

## 用法（仓库根）

```powershell
dotnet run --project mir2-rs/tests/parity/csharp/DelayCallProbe -c Release
dotnet run --project mir2-rs/tests/parity/csharp/DelayCallProbe -c Release -- --reach
```

默认模式逐用例输出：`pre:`（动作执行后的字段快照）、`post:`（每个 `Run` 后的 Gold 序列 + 字段 +
脚本动作表 + frames + 异常）。2026-12-06 的实测原文见
[`probe-output-20261206.txt`](probe-output-20261206.txt)。

`--reach` 模式只读现网 `Envir`，按「过程内只有第一个已注册动作会执行」的口径逐文件统计
`DelayCall`/`DelayGoto` 的**出现次数 vs 位置可达次数**（2026-12-06 原文见
[`probe-output-reach-20261206.txt`](probe-output-reach-20261206.txt)）：13 文件合计
`DelayCall` 60/24、`DelayGoto` 5/5。其中 `QManage` 自写 9 行 `DelayCall` 只有 0 行进入运行时——
同一文件第二次 `#CALL` 时 `LoadCallScript` 直接 `break` 丢掉父脚本其余行
（`src/Modules/ScriptEngine/ScriptParsers.cs:160-166`），第 26 行之后全部消失。

## 用例与结论（2026-12-06）

| 用例 | 结果 |
| --- | --- |
| `delaycall_unregistered_control` | `DelayCall(346)` 字段全未写 ⇒ **346 在 oracle 未注册** |
| `delaygoto_terminal` | 一次 `Run` **Gold=2** ⇒ **双触发确认** |
| `delaygoto_rearm_first` / `..._two_runs` | 首动作重排可抑制当 tick 第二发；链尾仍双发（Golds=[0,2]） |
| `clear_isolated` / `clear_delaygoto_first` | `ClearDelayGoto` 只清 TimeGoto，**DelayCall 半边仍触发** |
| `timegoto_non_merchant` / `..._next_tick` | 强转异常被 `Run` 的 catch 吞，当 tick 跳过 DelayCall；下一 tick 补触发 |
| `not_due_control` / `direct_y_control` | 未到点零执行；label 本身可跑（对照） |

另注：`GotoLableQuestActionProcess` 执行**第一个已注册动作后立即返回**
（`src/Modules/ScriptEngine/ScriptEngine.cs:884-894`）⇒ label 里第二个及以后的动作（含多数
`DelayCall` 行）在 oracle 不执行；Rust `run_actions` 已 1:1 照搬该行为。
