# openmir2-pvp-struck-hitter — 玩家受击登记链（物理 / 魔法 `last_hiter`）

> 卡：`openmir2-pvp-struck-hitter`；分支 `card/pvp-struck-hitter`；作者 openmir2-1d（派工 opc-fb，2026-12-05）。
> 基点：`walgit/master` `90f62ca00`（rebase 目标；交付前已 rebase）。
> 上游设计件：`docs/issues/openmir2-pk-settlement-design.md`（§3.1 的探针结论与 §4.3-7 的裁定）。
> 改动面：仅 `mir2-rs/crates/world-bevy/src/world.rs`（+115/−3，两笔提交）。

## 0. 结论先行

oracle 的 `ExpHitter` 由受害者自己的 `RM_STRUCK` / `RM_STRUCK_MAG` 处理器登记；Rust 此前只对
`race > ActorRace.Play` 的怪物登记，玩家受击**在物理与直接魔法两条链上都不登记** ⇒ 物理 PvP
致死一击的 `last_hiter` / `exp_hitter` 恒为 `None`，`KillFunc` 的 PK 结算、经验归属、击杀者侧
两段 `DropUseItems`、`StruckDamage` 的 `LastHiter` 倍率在生产上全部拿不到攻击者。

本卡把玩家侧两条链都接上，怪物路径逐字不改，不改 PK 结算本身。

## 1. oracle 链（逐环锚点）

1. `_Attack` 命中后对目标发 200ms 延迟的 `SendStruckDelayMsg(RM_REFMESSAGE, …)`：
   `SendStruckDelayMsg`（`src/M2Server/Actor/BaseObject.Attack.cs:57`），门 = `GetHitStruckDamage`
   之后 `nPower > 0`。
2. 到点 `Operate(RM_REFMESSAGE)` 先 `SendRefMsg(RM_STRUCK, …)` 广播，再按 `Race != ActorRace.Play`
   自投：`SendRefMsg`（`src/M2Server/Actor/BaseObject.Base.cs:701-702`）。
3. `SendRefMsg` 的格子扫描**包含受击者自己**（`SendRefMsg`（`src/M2Server/Actor/BaseObject.Message.cs:383`））⇒
   玩家受击者会收到 `ActorId == 自己` 的 `RM_STRUCK`。
4. 玩家处理器在 `wParam > 0` 时 `SetLastHiter(nParam3)`：`SetLastHiter`
   （`src/M2Server/Player/PlayObject.Message.cs:1562-1574`），`RM_STRUCK` 与 `RM_STRUCK_MAG` **同一支**；
   `wParam > 0` 门在 `wParam`（`src/M2Server/Player/PlayObject.Message.cs:1564`）。
5. `SetLastHiter` 首登时同步落 `ExpHitter`：`ExpHitter`（`src/M2Server/Actor/BaseObject.cs:1753-1770`）；
   过期 6s / 30s 在 `ExpHitter`（`src/M2Server/Actor/BaseObject.Base.cs:119-132`）。
6. `Die()` 在 `Run()` 的消息泵之后、`WAbil.HP == 0` 判定里调用：`Die`
   （`src/M2Server/Actor/BaseObject.Base.cs:72`）；`KillFunc` 里**即时**读 `ExpHitter`：
   `KillFunc`（`src/M2Server/Actor/BaseObject.cs:2429-2444`）。
7. 怪物侧是即时链（`_Attack` 直接 `SendMsg(RM_STRUCK)`）：`SetLastHiter`
   （`src/M2Server/Actor/AnimalObject.cs:114-127`）。

## 2. Rust 实现（折叠口径）

- 物理：`crates/world-bevy/src/world.rs` 的 `attack_once_impl` 在结算写回后，对
  `target.race == ACTOR_RACE_PLAY && outcome.struck_power > 0` 调 `e.set_last_hiter(actor_id, now)`；
  `pending_struck` 仍只对 `race > ACTOR_RACE_PLAY` 入队（玩家处理器不跑 `AnimalObject::Struck` 的
  `Random(6)`/`Random(300)`）。
- 魔法：`deliver_mag_struck` 的玩家支（`damage > 0` 内）补 `t.set_last_hiter(msg.caster_id, …)`；
  原 `set_pk_flag_impl` 不动。
- 怪物路径：`race > ACTOR_RACE_PLAY` 分支逐字未改。
- 抽数：两条登记链**都不抽 RNG**（oracle 同）。

## 3. 为什么能折（折叠的合法性）

oracle 的登记在命中 **+200ms** 之后；`KillFunc` 在 `Die()` 里即时读 `ExpHitter`
（`KillFunc`（`src/M2Server/Actor/BaseObject.cs:2429-2444`）），不可能等这 200ms。**不折叠 = 致死一击
永远拿不到归属者**（探针实测：物理 PvP 击杀后 `deaths` 5 元组第 4 位为 `None`）。因此 Rust 把登记
折叠到结算后立即执行，与怪物侧既有的折叠口径一致（`attack_once_impl` 的同一块，`AttackProbe`
段 spec 已含 `CombatAttribution` 写权）。

## 4. 折叠在 200ms 窗口内与 oracle 的差异（逐读者）

差异窗口 = 一次命中后的约 200ms；按「同一攻击者持续命中」的常态，窗口内两侧读到的是同一人。

| 读取者 | oracle（窗口内） | Rust（折叠后） | 影响 |
| --- | --- | --- | --- |
| `StruckDamage` 的 `LastHiter` 倍率 | 上一次命中者（本次命中者尚未登记） | 本次命中者 | 默认倍率下数值不可分辨；非默认配置且**窗口内换了攻击者**时才可能分叉 |
| `Die()` 的 `KillFunc`（经验/PK/掉落归属） | 200ms 前登记的上一位命中者；一击必杀 ⇒ `None`（不结算） | 致死一击的攻击者 | **本卡的目的**：修掉「一击必杀无归属、换手 200ms 内归错人」 |
| `ExpHitter` 过期（6s） | 命中 +200ms 刷新 | 命中时刻刷新 | 边界最多提前 200ms 过期 |
| `LastHiter` 过期（30s） | 命中 +200ms 刷新 | 命中时刻刷新 | 同上 |
| 快照（`last_hiter` 观测） | 窗口内仍为旧值 | 新值 | 只影响观测/用例，不影响结算 |

登记号：`T-324`（`mir2-rs/tests/parity/whitelist.md`，引 `SetLastHiter`
（`src/M2Server/Player/PlayObject.Message.cs:1562-1574`）与 `SendStruckDelayMsg`
（`src/M2Server/Actor/BaseObject.Attack.cs:57`））。

## 5. 判据与牙（三条，各一颗实测变异）

| # | 判据 | 用例 | 牙（变异 ⇒ 红） |
| --- | --- | --- | --- |
| ① | 玩家被物理主击 ⇒ 受害者 `last_hiter` = 攻击者、`exp_hitter` = 攻击者、死亡结算 5 元组第 4 位 = 攻击者；玩家不入 `pending_struck` | `physical_pvp_registers_player_last_hiter_for_death_settlement` | 删玩家物理支 `e.set_last_hiter` ⇒ 三处断言红 |
| ② | 玩家吃直接魔法伤害 ⇒ `last_hiter`/`exp_hitter` = 施法者 | `mag_struck_registers_player_last_hiter` | 删玩家魔法支 `t.set_last_hiter` ⇒ 红 |
| ③ | 怪物路径逐字节不变（旧用例全绿） | `attack_writeback_last_hiter_and_struck_queue` + world-bevy lib 972 条 | 关怪物登记门（`if false`）⇒ ③ 红且 ①② 仍绿（两侧分支互不依赖） |

变异日志：`E:/UserTemp/s6-pk-evidence/mutation{1,2,3}.log`。

## 6. 门禁与证据

- `cargo fmt --all -- --check` rc=0
- `cargo clippy --workspace --all-targets -- -D warnings` rc=0
- `cargo test --workspace --no-fail-fast`：5060 passed；3 个高负载时序 flake（`clock_inject`
  DB 探活、`a43d` CPU 夹具、`mir2-mcp` 锁等待）各自单跑绿，三轮失败互不重叠且都不碰本改动
- `cargo run -p msgcodegen -- --check` OK（604 条）
- docs 锚门 `--prose --base walgit/master` GREEN

## 7. 不做 / 已知缺口

- **物理 PvP 的 `SetPkFlag` 未做**：oracle 同一处理器 `SetPkFlag`
  （`src/M2Server/Player/PlayObject.Message.cs:1572`）给攻方置 `PvpFlag`；已并入 PK 实现卡第一笔
  （时序：必须在 +200ms 的 `RM_REFMESSAGE` 自投支里做，不能在攻击结算处做，否则 `IsGoodKilling`
  让罚则空转）。
- `AttackDirect`（`BaseObject.Attack.cs:78` 的 500ms 链）Rust 未建模，不涉及。
- 非玩家受击者（怪物/NPC）行为不变。
