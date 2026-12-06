# probe DSL 新增 `walk` 动作：把角色走到指定格（登录落点分路：HP>0 精确格 / HP<=0 死亡改写）

> 状态：**实现已交**（2026-12-07 立卡+改卡，openmir2-f9）。来源：2026-12-07 01:25 pk2 窗口
> `BLOCKED b_login_pos={'x':328,'y':328} want=(332,331)`（零 PK 消耗收窗）——该轮 B 入库 HP=0，
> 登录走的是**死亡改写**路径才落到 `Home±2`；同夜后续代码核死 **HP>0 时落点=记录格、精确无随机**
> （见 §1 第 1 条）。依赖方：`card/pk-window-recipe-v3`（openmir2-48）§3「登录→走位→核位」。

## 1. 机制事实（目标树 `walgit/master` 10bbc48ed 上核过；2026-12-07 补 HP 分路）

1. **登录落点分两条路径，判据是 HP**：
   - `HP > 0`：**原样装载**（`src/GameSrv/Word/WorldServer.cs:1114`），落点 = 记录
     `CurMap/CX/CY` **精确格、无随机**（`WorldServer.cs:1104-1106`；Rust 只在 `home_empty`
     新角色支抽数）。`GetStartPoint()` 仍会把 `Home*` 覆盖为出生点表坐标
     （`src/M2Server/Player/PlayObject.Base.cs:704-722`），但不影响本路径的落点。
   - `HP <= 0`：进入**死亡改写**——`WorldServer.cs:324` 的 `if (playObject.Abil.HP <= 0)`
     门 → `:349` `Abil.HP = 14`，落点 `Home±2`（`:339-340`，`Random(5)`）；`Home*` 已被
     `GetStartPoint()` 覆盖为出生点表坐标 ⇒ 实测 328,328 / 332,331 都是 330±2。
     Rust 同构：`mir2-rs/crates/world-bevy/src/castle.rs` 的 `relocate_on_death`
     （`hp > 0 ⇒ None`）。
   - 存档写回当前 `WAbil.HP`（`WorldServer.cs:1265`/`:1277`）⇒ 死亡登出后库里是 0，
     下一次登录才触发 14。
2. **地形移位环**：落点格**不可走**时每轮 `-3 + Random(6)`（最多 5 轮）再回落 `[Setup] Home`
   （`WorldServer.cs:373-380`；Rust `mapwire::shift_enter_position`）⇒ 目标格必须可走。
3. **走路协议**：`CM_WALK(3011)` 的 `recog` 低 16 位 = 目标格 X、高 16 位 = 目标格 Y
   （Rust 在 `mir2-rs/bins/game-svr/src/lib.rs` 的 `lo_word`/`hi_word` 解码；oracle
   `GetNextDirection(CurrX,CurrY,nX,nY)` `src/M2Server/Player/PlayObject.Attack.cs:1365-1428`）。
   成功 ⇒ 明文 `+GD/<tick>`（`PlayObject.Message.cs:1059-1063` → `src/M2Server/M2Share.cs:205`
   → `src/Modules/SystemModule/MessageSettings.cs:6`）；失败 ⇒ `RM_MOVEFAIL` → `SM_MOVEFAIL(28)`，
   **帧头 param/tag 就是服务端认可的 x/y**（Rust `mir2-rs/bins/game-svr/src/lib.rs` 的
   `send_movefail` + `mir2-rs/bins/game-svr/src/smframe.rs` 的 `movefail_body`）。
4. **自身走路没有回声**：`RM_WALK` 只发给 `ActorId != ActorId` 的旁观者
   （`PlayObject.Message.cs:1403-1412`）⇒ 客户端/探针只能「本地推步 + 逐步 ack」track 位置。
5. **节拍是硬门**：部署 `WalkIntervalTime=600`（`E:/MirServer/M2GameSvr/Server.conf:328`；
   默认值 `src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1813`）；间隔不足 ⇒ movfail，且
   `MaxWalkMsgCount=1`、`KickOverSpeed=1`、`OverSpeedKickCount=2`（`Server.conf:321/406/407`）
   ⇒ 连续超速会被**踢下线**。走位步距不得 `< 600ms`（本卡默认 700）。

## 2. 现状缺口与 walk 的用途

probe 无 `walk` 动作（`ACTION_KEYS` `tools/probe/mir2_probe.py:470-472`）；目前只能在场景里
手写单格 `send 3011`（`tools/probe/scenarios/move_walk.json:38`），且 `send` 的坐标是**编译期
常量/`--var`**，无法按登录后实测落点动态算路径。

walk 的真实用途（按优先级）：
1. **死亡路径兜底**：`HP<=0` 登录必落 `Home±2`（或红名 `RedDieHome+Random(13)`），要到位只能走；
2. **不可走格移位**：落点被地形移位环挪开时，走回目标格；
3. **安全垫**：编排在开窗前用 `hp_preset.py`（只写测试行）把角色 `characters_ablity.Hp` 预置为
   MaxHP ⇒ `HP>0` 登录落点精确到格，walk 为 **0 步**（可选验证/防偏）。

## 3. 需求（DSL）

```json
{"walk": {"to": [332, 331]}, "timeout_ms": 180000, "note": "…"}
{"walk": {"waypoints": [[331,329],[331,330],[331,331]]}, "interval_ms": 700, "max_steps": 64}
```

- `to` 与 `waypoints` **二选一**；坐标 i32、必须 0..65535；waypoints 非空。
- `interval_ms` 可选 600..5000（默认 700，必须 ≥ 部署 `WalkIntervalTime`）。
- `max_steps` 可选 1..512（默认 64，防盗死循环）。
- 自身位置来源（fail-closed）：当前连接里**最新** `SM_LOGON(50)`/`SM_NEWMAP(51)`
  （`recog == self_actor`，`param=x`、`tag=y`）；无则退回场景 `placement`（self_pos/self_x/self_y）；
  两者都没有 ⇒ `ScenarioError`。
- 每步：8 向 `sign(tx-x),sign(ty-y)` 走一格，`recog=(dy<<16)|(dx&0xFFFF)` 发 `CM_WALK(3011)`，
  等「本步之后的第一帧」`+GD` ack（`frame_class=server_ack_time` 且 body 以 `+GD/` 开头）
  或 `SM_MOVEFAIL(28)`：
  - ack ⇒ 本地位置 = 目标格；
  - movfail ⇒ **StepFailure**（卡面口径：障碍失败即失败），错误里带 `(from)->(dest)`、
    服务端认可位 `(param,tag)`、body hex；
  - 等待超时 ⇒ StepFailure。
- 步间节流 ≥ `interval_ms`；`run.json` 里每步记 `{index, kind:"walk", from, waypoints, interval_ms,
  steps:[{from,to,ack_seq,ack_body_hex}], t_ms, note}`。
- 到达校验：最后一步后本地位置必须 == 最后 waypoint（构造保证），并把最终格写进记录。

**同批附带（pk2 配方依赖）**：`wait_for` 增加**可选**帧头精确过滤 `param` / `tag`（整数 i32，与
`idents`/`recog`/`recog_is`/`frame_class` 同时满足才算命中）。**缺省行为不变**：不写这两个键时
plan 里不出现它们、`compile_frame_predicate` 仍返回 `None`（旧路径零开销、旧场景逐字节同语义）。动机：pk2 的 kill2 必须等
`SM_CHANGENAMECOLOR(656).param == 47`（灰名），排除 B 重登时服务端补发的 255 白名帧；
不带 `param` 时先到的 255 会被命中（selftest 用两条同 ident 帧证伪/证实）。

## 4. 反例牙（必须三颗，外加节拍/形状）

1. **多格走**：假连接（fixture）发 4 格路径，断言 4 条 3011、recog 打包值逐条正确、每步只认
   本步之后的第一帧 ack、终格正确。
2. **障碍失败**：中途插 `SM_MOVEFAIL(28)`（param/tag=服务端位）⇒ `StepFailure`，错误含服务端位，
   且**后续不再发 3011**（不猜）。
3. **ack 丢失**：某步无 ack ⇒ 超时 `StepFailure`（不是静默当成功）。
4. **节拍/形状**：`interval_ms=500` 构造被拒；`to` 与 `waypoints` 同写被拒；两者都不写被拒；
   waypoints 超 `max_steps` 被拒（或运行期 fail-closed）。

## 5. 编排接线（`E:/OPC/docs/handoffs/window-20261206-tools/run_window.py`，仓外）

- B（受害者）：`登录 → wait_for 51(self) → walk V(332,331) → [回血门 100s] → turn+2 刀打诱饵 →
  wait 34 → relogin → wait_for 51 → walk V → [回血门 100s] → turn+2 刀`。
- 诱饵：`登录 → wait_for 51 → walk (331,331) → 站桩 dwell`（零攻击不变）。
- F1：`登录 → wait_for 51 → walk (332,332) → kill1 → [单次 656(param=47) 灰#2 等待] → kill2`。
- 位置门改为「walk 成功即到位」：walk 失败 = StepFailure = BLOCKED，不再用 `b_login_pos` 静态判。
- 沿用：**回血门**（100s；首刀 HP 用 `SM_STRUCK(31).param + series` 反推；首帧 0 ⇒ BLOCKED
  `event1_first_hit_fatal_no_exphitter`）、**单次 656(param=47) 等待**。

## 6. 验收

- `python -I -B tools/probe/mir2_probe.py --selftest` 全绿（含上面 3+2 颗牙；红检：删 `movfail ⇒
  StepFailure` 分支 / 把节流下限改 0 ⇒ rc=2）。
- `--check-scenario`：`walk` 计为发帧动作（R1/R3 走 `CM_WALK`），非法形状全拒。
- 离线：fake 连接自测 + `run_window.py --selftest`（含 pk2 三场景形状牙）。
- 真机窗口另排（需总监窗口；本卡不占产品栈）。

## 7. 范围外

- 不做 A*/绕障寻路（waypoints 由编排给定；失败即报）。
- 不改服务端、不新增依赖。
