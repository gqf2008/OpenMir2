# 卡 openmir2-drain-collect-sort-determinism — drain 路径 `keys().cloned().collect()+sort` 的逐处清单与顺序契约

> 卡：`openmir2-drain-collect-sort-determinism`（tier **R**；只读分析件，本卡**不改代码**）
> 认领/作者：`openmir2-50`；来源：`l25-4k-tick-cost-attribution` 与 `l25-per-zone-host-loop-scope` 的遗留条目，
> B4 卡（`card/b4-drain-collect-sort`，merge `27e3c3c7c`）已做过第一轮「顺序牙 9 站 + 表征/无牙 4 站」。
> 本件基线：`walgit/master` = `eba6f5562`（2026-12-08）。**行号仅作定位、会漂移；符号为准。**

## 0. 口径（写死）

- **顺序契约 = 现状可观测序 = ChrName 升序**（`String` UTF-8 字节序），由 B4 总监裁决确定；
  本卡只记录与跟踪，**不提议改变顺序源**。
- 目的：`HashMap` 迭代序不得进入帧叙/日志叙（`docs/frame-drain-order-audit-20261023.md` 条目 #20：
  这些 sort 属「`HashMap`/`HashSet` 迭代确定性」，不是帧排水序本身）。
- 「顺序可复现」的等价形式：对同一会话集合，无论插入序如何，产出序恒等于名字升序（B4 牙统一用
  「升序 ≠ 插入序」的 8 会话构造，见下表「顺序牙」列）。
- 本分析**不含**与 C# oracle 跨侧次序的对拍结论（那是 R 窗口/对拍件的事）；这里只钉「N=1 两树与
  本仓自身可复现」。

## 1. 现状（`eba6f5562`）：13 处 `keys().cloned().collect()` + `sort*()`

每 tick 实际调用 **12 处**（卡面写「约 11」= 当时 `drain_delay_callbacks` 尚未出现）；
`collect_shutdown_zone_saves` 仅关服调用（`collect_shutdown_zone_saves_bounded` 逐区包装）。
全部位于 `mir2-rs/bins/game-svr/src/lib.rs`。

| # | 站点（符号） | 行 | 相位/频率 | sort | 出口（跨会话可观测面） | 顺序牙 / 表征 | 结论 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | `collect_shutdown_zone_saves` | 18587 | 关服一次（bounded 版逐区） | `sort()` | `ZoneSaveRequest` 序列（关服存档请求序；DB/日志可读） | 牙 `shutdown_save_order_is_name_ascending_with_unordered_sessions`（70866） | **需名字升序** |
| 2 | `drain_recovery` | 29095 | 每 tick（RECOVERY） | `sort_unstable()` | 仅 `HealthSpellSlots`，flush 按 actor_id ⇒ 无跨会话序 | 表征 `recovery_outputs_are_stable_characterization_no_tooth`（53831） | **只需集合相等** |
| 3 | `drain_delay_callbacks` | 29195 | 每 tick（RECOVERY 段尾） | `sort_unstable()` | 直发帧（每会话自身网关线）+ **共享 `world.rng` 抽值序** + INF 行序 | **无牙（站点晚于 B4，新增）** | **需名字升序 + 建议补牙** |
| 4 | `drain_stamina` | 29441 | 每 tick | `sort_unstable()` | 53/1101 直发帧的跨会话序 | 牙 `drain_stamina_frame_order_is_name_ascending_with_unordered_sessions`（83991） | **需名字升序** |
| 5 | `collect_due_zone_saves` | 29925 | 每 tick（真正存档按 600s 门） | `sort_unstable()` | 存档请求序（DB 帧到达序）+ 到点 `DealCancelA` 帧序 | 牙 `periodic_save_order_...`（83304）、`deal_tick_frame_order_...`（54510） | **需名字升序** |
| 6 | `process_switch_data` | 34562 | 每 tick（SWITCH；生产 `switch_data` 恒 false ⇒ 零输出） | `sort_unstable()` | 潜在 `SendSwitchData`/`SendChangeServer` | 牙 `switch_data_iteration_order_...`（94373） | **只需集合相等**（生产 inert；整段可跳过） |
| 7 | `drain_player_need_recheck_with_magic`（P21） | 38329 | 每 tick（PLAYER_RUN 首） | `sort_unstable()` | 200→202→622→657 直发帧跨会话序 + **RNG 分配序**（`recalc_session_ability(..., Some(&mut world.rng))`） | 双面牙 `p21_iteration_order_is_name_ascending_with_unordered_sessions`（82889：帧 + RNG 两条都钉） | **需名字升序（最强）** |
| 8 | `drain_player_map_hp`（P25） | 38673 | 每 tick | `sort_unstable()` | 仅 `RunFrames`（按 actor_id flush） | 表征 `map_hp_outputs_are_stable_characterization_no_tooth`（123775） | **只需集合相等** |
| 9 | `drain_player_hunger`（P26） | 38744 | 每 tick | `sort_unstable()` | `RunFrames` + **RNG**（StatusChanged 支 `RandomByte(7-L)`） | 牙 `p26_rng_assignment_is_name_ascending_with_unordered_sessions`（124103） | **需名字升序** |
| 10 | `drain_player_run_rates`（P24/P27 支） | 38846 | 每 tick | `sort()` | 仅 `RunFrames`（按 actor_id）；无 RNG | 无牙 | **只需集合相等** |
| 11 | `drain_player_auto_get_exp`（P31） | 39008 | 每 tick | `sort_unstable()` | `record.exp_awards` Vec 追加序 ⇒ 后续 44/45 帧序 | 牙 `p31_exp_awards_order_is_name_ascending_with_unordered_sessions`（125305） | **需名字升序** |
| 12 | `drain_player_game_gold`（P22） | 39097 | 每 tick | `sort_unstable()` | 653 直发帧跨会话序 | 牙 `p22_gold_frame_order_is_name_ascending_with_unordered_sessions`（126319） | **需名字升序** |
| 13 | `drain_player_revival_with_magic`（P32） | 39307 | 每 tick | `sort_unstable()` | `SM_DELITEM` 直发帧跨会话序 + **RNG**（recalc） | 牙 `p32_delitem_frame_order_is_name_ascending_with_unordered_sessions`（124828） | **需名字升序** |

**同族非克隆站点（不计入 13）**：`drain_login_tail`（27428）用 `pending.keys().collect::<Vec<&String>>()`
+ `keys.sort()`（借用键，不 clone），契约同为名字升序，牙
`drain_login_tail_frame_order_is_name_ascending_with_unordered_pending`（54675）。

## 2. 成本形态

每处 = **n 次 `String` 克隆**（n = 该区 `ground_sessions` 长度）+ **O(n log n) 字节序比较**；
每 tick 12 处 ⇒ 约 **12n 次分配 + 12 次排序**，且被遍历的会话多数随后被「到期门」挡掉。

已归档测量（4k 档，`docs/issues/l25-4k-tick-cost-attribution-20261123.md`）：
- `HostPlayerRun 45.72 ms/tick（27.0%）`，其中 7 个 per-player drain 各做一次 collect+sort（7×O(n log n) + 7n 分配）；
- `HostPersist 4.52 ms（2.7%）`：`collect_due_zone_saves` 每 tick collect+sort，而真实存档 600s 才一次；
- `HostAoiStamina 6.39 ms`（`drain_stamina` 每会话全量扫）；
- 500 档 Command 桶（2026-12-08 W-B 窗口）不在本表范围（那是命令侧，不是 drain 侧）。

## 3. 结论

1. **9 处必须保名字升序**（1/3/4/5/7/9/11/12/13），因为跨会话可观测面至少有一个：
   直发帧序、`RunFrames` 之外的 Vec 结果序、存档请求序、或 **共享 RNG 抽值分配序**。
   其中 **7 / 9 / 13 / 3 四处连 RNG** —— 改这些站的遍历序会推移 `world.rng` 流，穿透到之后所有抽值（攻击/掉落/脚本）。
2. **4 处只需集合相等**（2/6/8/10）：出口只经按 actor_id flush 的 `RunFrames` 或生产 inert 路径。
   保持名字升序仍最省事（与其它站共用一份有序名单），但不构成契约。
3. **降本的安全边界**：可以「**每 tick 收集+排序一次、12 站共用同一有序 `Vec<String>`**」，各站内部
   相位序与名字序都不变 ⇒ 语义零变化，省约 11n 次分配与 11 次排序/tick。
   **收集点不变式（实现卡硬约束）**：共用名单是一次**快照**，必须取在**全部命令/登录写点之后**
   —— host loop 的命令处理（`handle_deal_cmd`）与登录补偿（`pay_selloff_on_login`），
   以及各 handler 内部的会话插入点；即「取点之后到最后一个消费者之间，`sessions` 不得再有插入」。
   现状逐站各自收集时，两个相位之间的插入对后一相位可见；改成共享快照后这一点必须由取点位置保证，
   否则新登录/新会话会被整 tick 漏掉。实现卡必须为此提供**行为牙**（构造取点后插入被抓住：
   断言/测试证明取点之后的插入不可达或必被调试断言拦下，而不是只写注释）。
   **不建议**「合并成单趟 per-player 全相位」——那会把「相位主序」改成「玩家主序」，即使每站内部名字升序
   不变，**跨相位的 RNG 抽取交错与同网关多 socket 的帧序都会变**，属语义变更，需另立 R 级卡与真机证据。
4. **零风险跳过的候选**：`process_switch_data`（生产 `switch_data` 恒 false ⇒ 整段可跳过，含 collect+sort）；
   `collect_due_zone_saves`（按「全局下一次到期」门在非到期 tick 整段跳过 —— 卡面注释已登记此方向）。
5. **缺口**：`drain_delay_callbacks`（新站）无顺序牙，但它消费共享 RNG 并直发帧 ⇒ 应补一枚
   `名字升序 ≠ 插入序` 的行为牙（后继卡，非本分析件范围）。
6. 「顺序可复现」的等价形式已由上表 9 站牙钉住（B4 口径）；`HashMap` 迭代序不入帧叙仍成立。

## 4. 可观测代理（复跑入口）

- 顺序牙（9）：上表「顺序牙」列，统一构造 = 8 会话按「升序 ≠ 插入序」放入 `HashMap`，断言网关
  收到的 socket 序 = 名字升序；P21/P26 两处同时断言 RNG 抽值按名字升序分配。
- 表征（2）：`recovery_...`、`map_hp_...`（无牙，锁当前输出稳定）。
- 审计引用：`docs/frame-drain-order-audit-20261023.md` #20；B4 merge `27e3c3c7c`（口径与 9+4+2 分站）。

## 5. 不做 / 边界

- 不改任何代码；不改排序源/键/口味；不合并相位。
- 不与 C# oracle 跨侧次序对拍（R 窗口另案）。
- 未在新的 500/1000 档重新取 TICKPROF 分项（4k 数据为归档值，500 档 Command 数据不覆盖本表）。
