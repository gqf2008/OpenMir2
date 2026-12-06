# openmir2-attack-expiry-frame-order

> 状态：**已裁定：先登记不修（2026-12-05，总监 `opc-fb`）**。tier = **L**。T 号：**T-316**
> （`tools/whitelist/next_t.py` 预约；`T-RESERVATIONS.md` 有「在用」行，`whitelist.md` 有 T-316 登记行——两表 1:1）。
> 来源：跟进卡 `openmir2-attack-battle-state-followups.md` J3；上游主卡 `openmir2-attack-battle-state` 的到期链。
> **现网已带该偏差**：任务主卡合并（`ab459eaf2`）起，烈火到期场景的线上帧序即与本卡描述一致。

## 0. 一句话

oracle 烈火到期（`PlayObject.Run()` 内）：红字 `SysMsg(SpiritsGone, Red, Hint)` 入消息队列，
`SendSocket("+UFIR")` 直写网关缓冲 ⇒ 线上 **`+UFIR` 先、红字后**。本仓先发 `SM_SYSMESSAGE(100)`、再发 `+UFIR`，顺序相反；
双刃侧两边一致（只有 `+UTWN`、没有红字）。

## 1. oracle 锚（冻结面）

- `src/M2Server/Player/PlayObject.Message.cs:54-58`：`FireHitSkill = false; SysMsg(SpiritsGone, Red, Hint); SendSocket("+UFIR");`
- `src/M2Server/Actor/BaseObject.cs:1678`：`SysMsg` 的 Hint 支 → `SendMsg(RM_SYSMESSAGE, ...)`；
  `src/M2Server/Actor/BaseObject.Message.cs:30`：`SendMsg` 是 `MsgQueue.Enqueue`（入队）。
- `src/M2Server/Player/PlayObject.Socket.cs:48-71`：`SendSocket(string)` 直写 `M2Share.NetChannel.AddGateBuffer`。
- `src/M2Server/Player/PlayObject.Message.cs:356-366`：`Run()` 在到期块**之后**才进 `GetMessage` 循环把队列送出
  ⇒ 直写先、队列后。
- `src/M2Server/Player/PlayObject.Message.cs:60-64`（双刃到期）：只有 `SendSocket("+UTWN")`、没有红字。

## 2. 本仓现状（符号锚）

- `world-bevy` 的 `expire_player_run_state_stage_system`：烈火到期按序推 `RunStateExpiry::SpiritsGone`、
  `RunStateExpiry::FireHitSocket` 两条事件（双刃只有 `TwinHitSocket`）。
- `game-svr::drain_run_state_expiries` 按事件序出帧 ⇒ **先 `SM_SYSMESSAGE(100)`、后 `+UFIR`**（与 oracle 相反）；
  双刃侧只发 `+UTWN`（与 oracle 一致）。

## 3. 偏差与玩家可见性

- 两帧都只发给到期者自己、相隔亚 tick；玩家读得到红字，先后不可感。
- 实际影响是**逐帧线缆等价**：若将来给「20 s 到期」做 R 级真机对拍，这一场景会红。
- **现网已带该偏差**（`ab459eaf2` 起）；本卡登记，不修（总监 2026-12-05 裁定）。

## 4. 判据（L 级；留给将来修卡先红后绿）

- 宿主级用例：构造 20 s 到期（世界时钟前进），`tick_head` 后调 `drain_run_state_expiries`，按序捕获两条 `SimToGate`
  ⇒ 断言 `+UFIR` 在 `SM_SYSMESSAGE(100)` 之前。
- 红检：用现序跑该断言必红。
- 本卡状态：**只登记不修**，判据不落地为测试；将来解禁时按此先写红。

## 5. 修法（若解禁）

- 调换出帧序：`drain_run_state_expiries` 里先发 `+UFIR`、后发 `SM_SYSMESSAGE(100)`；或让世界按
  `FireHitSocket` 先、`SpiritsGone` 后推。需要核其它 `SpiritsGone` / `FireHitSocket` 消费点，保证只有到期这一处受影响。

## 6. 裁定

- 总监 `opc-fb`（2026-12-05）：**先登记不修**；L 级判据（线缆序用例即可，不需要 R 级窗口）；走 `next_t.py` 预约 T 号；
  B-120 不动；J1 / J2 不登记（另卡修）。
