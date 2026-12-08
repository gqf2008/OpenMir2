# 区 k 软关/断线行会槽清理——设计小稿（卡 `openmir2-zone-k-guild-slot-not-cleared`）

- 日期：2026-12-08
- 卡：`openmir2-zone-k-guild-slot-not-cleared`（P3、L 级、登记→实现）
- 裁定：总监 opc-b9 2026-12-08 —— **投回区 0 受控访问**；**禁止在区 k 复制第二份行会状态机**；
  先出设计小稿再派工（本稿）；不在 1009 卡分支 `d6b33df02` 追加提交（本卡在独立 worktree/branch）。

## 1. 问题

区 k 的两条会话结束路径都不碰行会生命周期：

| 入口 | 现状 | 结果 |
|---|---|---|
| `handle_zone_command_on` 的 `CM_SOFTCLOSE(1009)` 臂 | `handle_soft_close_cmd(..., guild = None, saves)` | 置三标志 + `world.soft_close`，**不清行会槽** |
| `handle_zone_closed`（`GateEvent::Closed`） | 无行会段（文档列在「不在本函数」） | 摘世界/存档/清四容器，**不清行会槽** |

区 0 在同一 `guild_runtime::on_disconnect` 里对**两条路径**都做 `check_save_guild_file` +
`del_human_obj_member`（104/SS_208 仅路径 A）。分片模式下玩家软关/断线后，行会成员槽残留
（成员上限、在线判定、行会频道收件人集合可能受影响）。

根因是结构性的：`HostLoop` 没有 `GuildManager`，区 k 线程拿不到 `guilds/store/sections` 三件套；
而 `GuildManager` 是进程级单份、只由区 0 持 `&mut`。

## 2. 候选与裁定

| 方案 | 说明 | 结论 |
|---|---|---|
| A. 给区 k 线程受控 `GuildManager` 访问（每区 `Arc<Mutex<GuildManager>>`） | 区 k 直接跑 `on_disconnect` | 否：把进程级单份状态机拖进区锁层级，引入跨区锁序/死锁面，且等于让区 k 写行会真源 |
| B. **区 k 登记请求、区 0 执行（本稿）** | 区线程只写「谁/旗标/时刻/会名缓存」；区 0 每 tick 用正式 `GuildManager` 跑 `on_disconnect` | **采纳**（裁定即此向：投回区 0，受控访问） |
| C. 关掉本卡、口径注明「分片行会生命周期未实现面」 | 卡面允许但需总监裁定 | 未采纳：B 的实现面小、无新锁、语义可对拍 |

## 3. 设计（方案 B）

### 3.1 数据面

`HostLoop.guild_disconnect_outbox: Vec<ZoneGuildDisconnectRequest>`（区 0 实例恒空）：

```text
ZoneGuildDisconnectRequest {
    chr_name, bo_reconnection, bo_soft_close, now_tick,
    guild_name: Option<String>,   // 会话缓存 MyGuild?.GuildName
    guild_done: bool,             // 登记时的双门状态（恒 false；留作合成视图的显式输入）
}
```

**为什么捕获 `guild_name`/`guild_done`**：`handle_zone_closed` 的 `close_cleanup_residue` 会摘
`ground_sessions`，而排水发生在区 0 的 DB_POLL 段（下一个 tick 边界）。排水时会话可能已不在
⇒ 用捕获值合成**单条** `GuildSession` 视图喂给 `on_disconnect`，两道门（无会话 / `guild_done`）
与清槽语义与区 0 逐字相同。

### 3.2 登记点（区线程）

1. `handle_zone_closed`：`prepare_closed_guild` 通过后、`close_cleanup_residue` **之前**登记；
2. LOCAL 段执行体（`tick_phase_a` 的 `handle_zone_command_on` 之后）：仅
   `ident == CM_SOFTCLOSE` 且「执行前 `InWorld`、执行后 `Left`」时登记——与区 0
   `handle_soft_close_cmd` 只在 `world.soft_close` 的 `Ok` 臂跑行会生命周期同口径。

**合并与去重**：`queue_zone_guild_disconnect` 对同 `chr` **合并为一条**（旗标/时刻取最新，
非空会名覆盖）；会话已 `guild_done` ⇒ **不登记**。⇒「软关 + 随后 Closed」两条路各来一次也
只执行一次，行会槽**恰好清一次**。

### 3.3 排水点（区 0 线程）

`drain_zone_guild_disconnects`（DB_POLL 段，紧跟 `drain_zone_saves`）：按区号升序逐区加区状态锁
（与 `drain_zone_saves` 同一锁序，无新锁），取走出队后调用 `drain_zone_guild_disconnects_in_host`：

- 会话还在 ⇒ 对**活会话表**跑 `on_disconnect`（`guild_done` 落在真会话上）；
- 会话已被摘 ⇒ 捕获值合成单条视图；
- 收件人闭包与 104 投递用**本区** `online`/`gates`（跨区成员按 A34 口径视为离线）；
- `SS_208` 与区 0 一样只落日志；`check_save` 落盘走同一 `save_one`。

### 3.4 区 0 路径不变

区 0 的 `sim_loop` `Closed` 臂与 `dispatch_inbound_p0` 的 1009 支**不读**该队列、不经该排水
（区 0 实例的 `guild_disconnect_outbox` 恒空，`zone_states[0]` 恒 `None`）⇒ 逐字节不变。
排水遍历 `zone_states.iter().flatten()`（下标 0 = `None`）。

## 4. 与区 0 的已知差异（登记，非静默）

1. **落盘时刻**：区 0 在断线同 tick 跑 `check_save_guild_file`；区 k 的请求在下一个 tick 边界
   由 DB_POLL 排水执行（`now_tick` 仍用**断线时刻**，10s/30s 门判据不变；实际写文件时刻晚
   ≤1 tick）。分片模式的存档链本来就按 tick 边界异步，量级内。
2. **104 收件范围**：只在本区 `online` 解析（区 0 的收件人也是本进程 `online`；分片下跨区
   成员在各自区，A34 已裁定跨区行会行为面未实现）。软关路径 `BoReconnection=true` 不发 104，
   不受影响。

## 5. 判据与牙（本轮已实现）

| 牙 | 覆盖 | 变异必红点 |
|---|---|---|
| `zone_k_soft_close_then_closed_clears_guild_slot_once` | 软关经生产 LOCAL 执行体 → 排水（活会话）→ `Closed` | 删执行体登记 / 删 `guild_done` 早退 / 删排水 `already_done` 门 |
| `zone_k_soft_close_and_closed_merge_into_one_request` | 软关 → `Closed`（排水前） | 删同 chr 合并 / 删合成视图的会名捕获 |
| `zone_k_closed_queues_and_drains_path_a_notice` | 仅 `Closed`：路径 A 104/SS_208、断线时刻捕获 | 删 `handle_zone_closed` 登记 / `now_tick` 不取世界钟 |
| `soft_close_note_requires_in_world_transition` | 软关判定的 InWorld→Left 门 | 删 `pre_stage == InWorld` 门 |
| `zone_k_guild_disconnect_wiring_is_pinned` | 两条区 k 入口 + 区 0 排水站位（源码级） | 删任一接线（行为牙可能因夹具巧合仍绿） |

> **语义注（oracle 复刻，1d 接管构建时补齐）**：`GuildState::del_human_obj_member` 照搬 oracle
> `GuildInfo.DelHumanObj` 的 `string.Compare(member, chr, OrdinalIgnoreCase) == 1` 附注——
> **等值成员名不清槽**，只有差 1 码位的槽命中。行为牙据此用 `herp`/`hero` 夹具验证「清一次」，
> 并对等值名显式断言「不清」（与区 0 逐字一致；本卡不得顺手修该 quirk）。

## 6. 窗口项 / 遗留

- 分片模式真机（`MIR2_ZONE_SLICING=1`）软关/断线后行会成员列表的**端到端**观测，属 R 级窗口项
  （本卡 tier=L，构造级牙已覆盖；窗口另排）。
- `rank_no`/`rank_name` 等会话侧字段在合成视图里取默认值：`on_disconnect` 只读
  `guild_name`/`guild_done`（104 收件人走管理器 rank 表），不影响清槽/落盘。
