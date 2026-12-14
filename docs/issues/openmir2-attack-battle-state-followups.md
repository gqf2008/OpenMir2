# openmir2-attack-battle-state-followups

> 状态：**已裁定（2026-12-05，总监 `opc-fb`；本卡由草案转裁定记录）**。实现卡：`card/attack-same-batch`（同批语义，J1+J2+§9.3）；J3 只登记，卡面 `docs/issues/openmir2-attack-expiry-frame-order.md`（同分支）。
> 来源：卡 `openmir2-attack-battle-state` 的独立复核（`openmir2-84`，报告
> `E:/OPC/docs/handoffs/attack-battle-state-review-20261205.md`）里的建议级发现 **J1 / J2 / J3**；
> 复核结论「有条件可合并」，阻塞 0 / 应改 2 / 建议 8 / 未核 11，两条应改（Y1 / Y2）已在主卡卡面订正。
> 主卡已 ff 进 master `ab459eaf2`。本卡只写**问题、选项与判据草案**，不改产品代码；是否修、怎么修、定几级见末节。

## 0. 一句话

主卡把「战斗态消费」接进了世界结算与宿主排水，但**同批语义**还有三处与 oracle 的同步语义不等价：
**J1** 同一击「消费 + 重新 arm」时终态与 oracle 相反；**J2** 同批「有目标击 → 空挥击」时充能加成会被空挥抢走；
**J3** 烈火到期时红字与 `+UFIR` 两帧的线上序与 oracle 相反。
三项都只命中窄窗口（J1 / J2）或自见帧（J3），但 J2 是玩家可见的伤害损失。

## 1. 来源与边界

- 主卡 §9.2（消费时刻最多晚 1 tick）、§9.3（同批「先砍后放」）是同一根因的既有登记；本卡不重复裁定它们，
  只在 J2 里说明它与 §9.3 同根、可与它一并修。
- oracle = 仓内 C# 原版服务端源码（`src/`，冻结面）。本卡对 oracle 用 `path:line` 锚；对本仓 Rust **只用符号锚**
  （不写 `.rs:行号`）。
- 本卡是**只读 + 文档**产物：不改代码、不构建、不起停栈。所有「本仓现状」结论来自读码；标「推断」的条目未跑用例验证。
- 主卡已合并的行为一律不回退；三项各自的「保持现状登记」选项都保留。

## 2. J1 同一击「消费 + 重新 arm」的终态相反

### 2.1 oracle 原文行锚

- `src/M2Server/Player/PlayObject.Attack.cs:25-73`：`AttackDir(targetObject, wHitMode, nDir)` 里
  `attackTarget = targetObject ?? GetPoseCreate()`（`:26`），随后 `:73` 调 `GetAttackPowerHit`——**消费发生在这一击之内**。
- 同文件 `:584-603`（有目标支）：3 ⇒ `PowerHit=false; nPower += HitPlus; canHit=true`（`:586-590`）；
  7 ⇒ `FireHitSkill=false; LatestFireHitTick=now; nPower += Round(...)`（`:591-596`）；9 同式（`:597-602`）。
- 同文件 `:941-954`：`ClientHitXY` 的 `switch`（`:907-938`，每条 `CM_*` 一次 `AttackDir`）**之后**的攻杀计数块：
  `AttackSkillCount -= 1; if (AttackSkillPointCount == AttackSkillCount) { PowerHit = true; SendSocket("+PWR"); } ...`（`:943-947`）。
- 语句序：消费（`:73`）在前、重新 arm（`:946-947`）在同一条命令的后半段 ⇒
  **同一击既消费又 arm 时，oracle 的终态是「已充能」**，且 `+PWR` 已发。

### 2.2 本仓现状（符号锚）

- `world-bevy` 的 `World::yedo_attack_tail_impl`：`armed = (point_count == count)`（递减之后比较），与 oracle 同一条件；
  有目标击（`World::attack_once_impl`）与空挥（`World::attack_swing_with_mode`）共用这条尾巴。
- 同一击里，消费结果与攻杀结果分别进两条事件队列：`HitModeEvent`（`power_hit_consumed = true`）与 `YedoEvent`（`armed = true`）。
- 宿主 `game-svr::drain_yedo_events`：`armed` ⇒ 会话 `sg.magic.power_hit = true` + 发 `+PWR`。
- 宿主 `game-svr::drain_skill_train_events`：`power_hit_consumed` ⇒ 会话 `sg.magic.power_hit = false`。
- 排水序是固定的「先 yedo、后 skill_train」：`HostLoop` 的 POST_HEAD 排水点与 `handle_hit_cmd` 空挥支都是这个次序。
- ⇒ 同一击两条事件在同一次排水里落地时，会话终态 = **未充能**（与 oracle 相反），但 `+PWR` 已经发给了客户端。

### 2.3 玩家可见后果

- 触发需要三个条件同时成立：① 会话已充能（`PowerHit` 为真）；② 本击用 `CM_POWERHIT`（模式 3）；③ 本击恰好触发攻杀重新 arm
  （`AttackSkillCount` 递减后等于 `AttackSkillPointCount`）。
- 结果：客户端收到 `+PWR`、显示已充能，但服务端会话是未充能 ⇒ **下一击 `CM_POWERHIT` 没有 `+HitPlus` 加成**
  （少一次加成），直到下一次 arm 才恢复。攻杀周期里 arm 每周期只命中一击，叠加「该击恰为充能模式 3」才触发，窗口很窄。

### 2.4 修法选项

- **(a) 按击合成事件（推荐先评）**：世界给同一击的 `YedoEvent` 与 `HitModeEvent` 带同一击序号（或合成一条事件），
  宿主按 oracle 的语句序落地——**同一击里先应用消费、再应用 arm**。两条事件队列本身不用合并，落地时按击配对即可。
- **(b) 只调换排水序（skill_train 先、yedo 后）**：**不行**。两击同批（第 1 击 arm、第 2 击消费）时，这会得到终态「已充能」，
  而 oracle 是「未充能」（第 1 击 arm 后第 2 击消费）。只改序只能修一半、把另一半修坏。
- **(c) 保持现状登记**（窗口窄、无数据损坏）。
- 说明：(a) 会动 `YedoEvent` / `HitModeEvent` 的接口（世界与宿主两侧），超出主卡写集，需要新写集批准。

### 2.5 判据草案

- 生产路径用例（宿主 + 世界，同一击）：会话预置 `power_hit = true`；攻杀副本预置 `count = 2`、`point_count = 1`
  （递减后 `count = 1 == point_count` ⇒ 本击 armed）；发一记有目标的 `CM_POWERHIT`，走完世界 tick 与排水。
  断言：会话 `power_hit == true`；`+PWR` 恰一帧；本击结算带 `+HitPlus`（世界结算或 `HitModeEvent` 的 `can_hit`）。
- 反例对照（钉住选项 b 的错误）：两击同批、第 1 击 arm、第 2 击模式 3 消费 ⇒ 会话终态 `power_hit == false`。
- 变异：把「同一击内消费与 arm 的落地序」对调 ⇒ 第一条断言红；只改排水序的候选补丁会在反例上红。
- 关联观察（**推断，未跑用例**）：同一 tick 两击时，arm 只以事件形式存在，世界副本要到下一条命令的 `sync_attack_battle_state`
  才见到 ⇒ 第 2 击可能看不到第 1 击的 arm（oracle 是同一对象立即可见）。同属「事件落地时机」根因；若裁定修 J1，建议并入判据。
- tier：建议 **L**（纯函数 + 宿主线缆体断言；不需要真机窗口）。

## 3. J2 同批「有目标击 → 空挥击」抢加成

### 3.1 oracle 原文行锚

- `src/M2Server/Player/PlayObject.Attack.cs:907-938`：`ClientHitXY` 对每条 `CM_*` **同步**走一次 `AttackDir`；
  oracle 没有「同批」概念——前一命令的消费（`:73`）已经生效，后一命令读到的是已清的标志。
- 同文件 `:584-603`（有目标支的加成与清标志）；`:605-622`（目标为空支：3 仍 `nPower += HitPlus; canHit=true`，
  7 / 9 只清标志 + 刷 tick）。
- `src/M2Server/Player/PlayObject.Base.cs:653-664`（`AllowFireHitSkill`，10 s 门）/ `:666-672`（`AllowTwinHitSkill`，无门）。

### 3.2 本仓现状（符号锚）

- `game-svr::handle_hit_cmd` 有目标支：`sync_attack_battle_state`（会话 → 世界副本）+ `push_hit_mode` + `attack_cmd`
  ——**入队，等世界 tick 结算**；消费结果由 `HitModeEvent` 在下一 tick 的 POST_HEAD 排水时落回会话。
- `game-svr::handle_hit_cmd` 空挥支：`sync_attack_battle_state`（读会话，消费尚未落回）→ `attack_swing_with_mode`
  （`World::swing_consume_battle_state` 同步消费世界副本）→ 立即 `drain_yedo_events` / `drain_skill_train_events`（清会话）。
- ⇒ 同一宿主批次里「有目标击 →（走位 / 转向 / 目标消失使前方格清空）→ 空挥击」时，空挥在命令时刻消费了世界副本并清了会话；
  有目标击在 tick 结算时读到的副本已被清 ⇒ **加成丢失**。
- 反向序「空挥 → 有目标击」与 oracle 一致（空挥先消费并立即排水，有目标击随后同步读到已清会话），读码判断、未跑用例。

### 3.3 玩家可见后果

- 有目标的那记充能击（烈火 / 双刃 / 攻杀）丢掉加成：烈火 / 双刃少 `Round(nPower/100*HitDouble*10)`，
  攻杀少 `+HitPlus`；空挥本身不掉血。
- 触发窗口 ≤ 1 tick，且要同批内前方格由「有目标」变「无目标」。这是三项里唯一在**正常战斗操作**下可能被玩家看见的
  （伤害数字偏小），虽然概率低。
- 与主卡 §9.3「攻击 → 紧跟着施放」同根（消费要等排水才落回会话）；§9.2 只登记了「会话戳最多晚 1 tick」，
  没有覆盖「同批第二条命令读到消费前的会话」。

### 3.4 修法选项

- **(a) 在途消费标记（推荐先评；可与 §9.3 一并修）**：有目标击入队时在会话记「本击将消费的 mode / 标志」；
  `sync_attack_battle_state` 投影时扣除在途消费（世界副本按已消费值给）；排水落地时清标记，且**不重复**刷新 7 / 9 的戳。
  这一条同时覆盖 §9.3 的「攻击 → 紧跟着施放」窗口。
- **(b) 命令时刻清会话（最贴近 oracle）**：有目标支在入队时按 `:73` 的规则清会话标志并按 oracle 刷 `LatestFireHitTick` /
  `LatestTwinHitTick`；排水只做确认与训练回写。要防「排水再刷一次戳」带来的 10 s 门起点偏差。
- **(c) 保守缩小窗口**：空挥支在 `pending_hit_modes` 非空时不同步——仍会读到世界副本的现值，只缩小窗口、不消缺口。不建议单独用。
- **(d) 保持现状登记**。

### 3.5 判据草案

- 生产路径用例（同一宿主批次、无 tick 边界）：放 26 充能 → 同批 [有目标 `CM_FIREHIT`（前方有怪）, 走位 / 转向使前方格清空,
  空挥 `CM_HIT`] → 断言：有目标那击的结算带加成（伤害 = base + `Round(base/100*4*10)`、`HitModeEvent.fire_hit_consumed = true`）；
  空挥不再消费（`can_hit = false`、无第二次消费事件）；会话终态未充能。
- 反向对照：[空挥, 有目标] 序 ⇒ 空挥消费、有目标不加成（与 oracle 一致；现状即绿，用于防过度修）。
- 变异：去掉在途消费（或恢复现状排水）⇒ 第一条红；命令时刻清会话但空挥支仍无脑 `sync` 的错误修法 ⇒ 反向对照红。
- tier：建议 **L**（宿主级世界结算 + 线缆体断言）。

## 4. J3 烈火到期两帧的线上序相反

### 4.1 oracle 原文行锚

- `src/M2Server/Player/PlayObject.Message.cs:54-58`（`PlayObject.Run()` 内）：
  `FireHitSkill = false; SysMsg(MessageSettings.SpiritsGone, MsgColor.Red, MsgType.Hint); SendSocket("+UFIR");`
- `SysMsg` 的 Hint 支 → `SendMsg(Messages.RM_SYSMESSAGE, ...)`（`src/M2Server/Actor/BaseObject.cs:1678`），
  而 `SendMsg` 是**入消息队列**（`src/M2Server/Actor/BaseObject.Message.cs:30` 的 `MsgQueue.Enqueue`）；
  `+UFIR` 走 `SendSocket(string)`，**直写网关缓冲**（`src/M2Server/Player/PlayObject.Socket.cs:48-71` 的 `AddGateBuffer`）。
- `Run()` 在到期块之后才进入 `GetMessage` 循环（`PlayObject.Message.cs:356-366`）把队列里的 `RM_SYSMESSAGE` 送出
  ⇒ oracle 线上序 = **`+UFIR` 先、红字后**。
- 双刃（`:60-64`）只有 `+UTWN`、没有红字。

### 4.2 本仓现状（符号锚）

- `world-bevy` 的 `expire_player_run_state_stage_system`：烈火到期按序推 `RunStateExpiry::SpiritsGone`、`RunStateExpiry::FireHitSocket`
  两条事件（双刃只有 `TwinHitSocket`）。
- 宿主 `game-svr::drain_run_state_expiries` 按事件序出帧：先发 `SM_SYSMESSAGE(100)`（红字），再发 `+UFIR`。
- 两帧同收件人、同一网关通道（`SimToGate` 顺序保留）⇒ 线上序 = **红字先、`+UFIR` 后**，与 oracle 相反。
- 双刃侧与 oracle 一致（只有 `+UTWN`）。

### 4.3 玩家可见后果

- 只发给到期者自己、两帧相隔亚 tick；玩家基本无感（红字在前在后都读得到）。
- 真正的后果是**逐帧线缆等价**：若将来给「20 s 到期」做 R 级真机对拍，这一场景会红。

### 4.4 修法选项

- **(a) 调换出帧序**：先 `+UFIR`、后 `SM_SYSMESSAGE(100)`（改 `drain_run_state_expiries` 里的发送序，或让世界按
  `FireHitSocket` 先、`SpiritsGone` 后推）。要核其他 `SpiritsGone` / `FireHitSocket` 消费点，保证只有到期这一处受影响。
- **(b) 保持现状登记**（自见帧、玩家不可感；R 级对拍尚未覆盖到期场景）。

### 4.5 判据草案

- 宿主级用例：构造 20 s 到期（世界时钟前进），`tick_head` 后调 `drain_run_state_expiries`，按序捕获两条 `SimToGate` 消息
  ⇒ 断言 `+UFIR` 在 `SM_SYSMESSAGE` 之前（若选 a）。
- 红检：用现序（`SM_SYSMESSAGE` 先）跑该断言必红——红过留痕后再改。
- tier：建议 **L**（宿主线缆体逐帧断言，不依赖真机）；若总监要求 R 级窗口，挂「20 s 到期」对拍场景。

## 5. 三项的关系

- J1 / J2 同根：**「消费与 arm 的结果只以事件形式存在，要等排水才落回会话 / 被下一条命令看到」**。
  J1 是事件落地序，J2 是命令时刻读到消费前的会话。J2 与主卡 §9.3 是同一根因的两个面。
- J3 独立：纯出帧顺序，与战斗态语义无关。
- 若总监决定修 J1 / J2，建议同一写集合批做（都要动 `sync_attack_battle_state` 与 `drain_*` 一侧）；
  J3 可以单独一张小卡。

## 6. 未核项（如实列出）

1. J2 反向序「空挥 → 有目标击」与 oracle 一致：读码判断，未跑用例。
2. J2 触发所需的「同批内前方格由有目标变无目标」的具体命令组合（走位 / 转向 / 其他）与真实发生率：未统计。
3. J1 的「同一 tick 两击 arm 可见性」关联观察：推断，未跑用例。
4. J3 的 oracle 队列出队时机：由 `Run()` 结构判断（直写先、队列后），未在真机逐帧复测。
5. 三项在生产流量下的实际发生率：无数据。

## 7. 裁定（总监 `opc-fb`，2026-12-05，对 head `0ff5fcae`）

| # | 项 | 裁定 | 落点 |
| --- | --- | --- | --- |
| 1 | **J1** | **修**：允许改 `YedoEvent` / `HitModeEvent` 接口（按击带序号合成事件）。依据：同一击「消费 + 重新 arm」的终态与 oracle 相反（oracle = 充能、本仓 = 未充能），攻杀加成会丢，属玩家可见 | 实现卡 J1 |
| 2 | **J2** | **修，最高优先级**：与主卡 §9.3 同根，**三者（§9.3 + J1 + J2）合成一张卡** `card/attack-same-batch`（从 `fd476919f` 切），标题「攻击批同批语义：在途消费与事件落地序」 | `docs/issues/openmir2-attack-same-batch.md` |
| 3 | **J3** | **先登记不修**：单独小卡 `openmir2-attack-expiry-frame-order`，L 级判据（线缆序用例即可，不需要 R 级窗口）；按仓库规矩走 `next_t.py` 预约 T 号，卡面写 T 号与「现网已带该偏差」 | `docs/issues/openmir2-attack-expiry-frame-order.md` |
| 4 | **拆卡** | 两张（同批语义一张 + J3 一张），不要三项各开 | — |
| 5 | **定级** | 均 **L** | — |
| 6 | **登记号** | J3 走 T 预约；J1 / J2 不登记；B-120 不动 | — |

实现要求（摘要；以同批语义卡为准）：先补 §6 未核项 2（同批内「前方格由有目标变无目标」的真实命令组合）——
用命令级用例造出来，别靠推断；造不出可见触发就回来找总监改判。判据三条缺一不可：
① oracle 正向序（有目标击 → 空挥击）不再丢加成；② J1 同击「消费 + 重新 arm」终态 = 充能；
③ 主卡 §9.3 的「先砍后放」窗口关掉（烈火 10 s 门、双刃终态）。每条都要有能红的牙
（改回旧实现 ⇒ 指定用例红），并给共用块其它叶仍绿的证据。每步单独提交；工作区级全量门前
核空内存 ≥ 5 GB（`E:/UserTemp/claude-load.ps1`）并报总监窗口；交付前 rebase 到最新 `walgit/master`；
推 `walgit`，交件回 head + 门 rc + 用例清单。
