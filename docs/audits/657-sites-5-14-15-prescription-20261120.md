# #5 / #14 / #15 接线处方（只读；树 `3df3b0202`；口径按 §47）

> §47 口径：队列**每收件人一条** ⇒ 两条同 prio、字节相同的 657 在自己 socket 流里**顺序不可观测**；**可断言面 = 计数**（self/观察者/范围外）。顺序只在"同 socket 流内有其它帧作参照"时可判。

## 1. 现状 + oracle + 伴随帧

| 站点 | 现状代码块 | oracle 锚 | 期望 | 伴随帧（本仓对应）与相对 657 的顺序 |
|---|---|---|---|---|
| **#5** `handle_shop_cmd_inner`（升级武器，`lib.rs:7271` 起） | `slot.index=0`（`:7804-7806`）→ `sync_use_items_to_entity` → `recalc_session_ability(...)`（`:7818-7824`）→ 落实体；**无 657**；`FeatureChanged()` 的 41 输入在 `:7858+` 现算 | `Merchant.cs:569-571`：`Index=0; RecalcAbilitys(); FeatureChanged(); SendMsg(RM_ABILITY)` | **2/1/1** | 41 = `sm_featurechanged`（`:7858+` 之后组装）；52 = `sm_ability`（后续帧）。线上序按低字节：**52(67) → 41(132) → 657(155)** |
| **#14** `drain_player_hunger`（`lib.rs:25289` 起） | `RecalcAbilitys` 等价调用 `:25359-25365` → 落实体；随后 `frames.enqueue(GroupFrame::MyStatus)`（同 arm 内，`:25372+`）；**无 657** | `PlayObject.Base.cs:288-292` `RefMyStatus()`：`RecalcAbilitys(); SendMsg(RM_MYSTATUS)` | **2/1/1** | MyStatus = `GroupFrame::MyStatus`（同 buffer）。657 若也入该 buffer ⇒ 按 prio 排；若直发 ⇒ **先于** buffer flush ⇒ 顺序会与 oracle 相反，须入同一 buffer 或按 prio 插入 |
| **#15** `drain_player_revival_with_magic`（`lib.rs:25831` 起） | 循环内：`SendDelItems` 帧 push 到 `delitem_frames`（`:25930-25937`）→ `it.index=0`（`:25938-25940`）→ `recalc_session_ability`（`:25947-25954`）→ `magic_events` 追加进 `delitem_frames`（`:25967-25971`）；**无 657** | `PlayObject.cs:5371-5378`：`SendDelItems; Index=0; RecalcAbilitys()` | **2/1/1** | delitem = `sm_delitem`（已 push 在 recalc **之前**）。657 产在 recalc 内，应插在 delitem 之后、magic_events 前后之间——具体相对序需按 §47 用计数断言，顺序仅在 delitem 同流可见时判 |

## 2. 可断言 vs 不可断言（§47）

| 站点 | 可断言 | 不可断言（只能靠入队点保证） |
|---|---|---|
| #5 | self 657 = **2**、观察者各 1、范围外 0；**52→41→657 的 ident 序**（同 socket 流，有参照帧） | 两条 self 657 的相对序（同 prio 155、字节相同） |
| #14 | self 2 / 观察者 1 / 范围外 0；**657 与 `MyStatus` 的先后**（有参照） | 两条 self 657 的相对序 |
| #15 | self 2 / 观察者 1 / 范围外 0；**657 与 delitem 的先后**（有参照） | 同上 |

## 3. 改法候选

| 候选 | 影响/风险 |
|---|---|
| **① 复用 `89` 的三动作 helper**（`自(广播副本) → 广播他人 → 自(自更新副本)`；当前 helper 只有"自 1 + 广播"，需等 `89` 定稿） | 三处都无本地队列（#5 直发、#14 `GroupFrame` buffer、#15 `delitem_frames` vector）⇒ 换 helper 后 657 的**位置随调用点**变：**#5** 必须放在 `:7824` 之后（41/52 之前入队即可由 prio 定序）；**#14** 必须与 `MyStatus` 同 buffer 才能保序；**#15** 必须插在 `:25954` 之后、`magic_events` 追加之前（或同 buffer） |
| **② 手写内联**（照 `drain_monster_ref_msgs` 的逐收件人写法） | 无 helper 依赖；但须各自复制"逐收件人重编码 Series=收件人 HitSpeed"逻辑，三处重复；且广播面需要各自实现（或调 `broadcast_charstatuschanged_except_self`） |

## 4. 结论

- **三处可以一批做**：互不共享代码块（#5 在 shop handler、#14/#15 在两个 drain 函数），且都**没有本地 `NetPriorityQueue`**（#5 直发、#14 `GroupFrame` buffer、#15 `delitem_frames` vector）⇒ 与 `#3` 的入队序问题无关。
- **与 `89`/`10` 的关系**：若选候选①，需等 `89` 的 helper 定稿（三动作形态）；**与片① `TickFrameQueue` 无强耦合**（三处都不在 tick 队列上，`#14` 的 `GroupFrame` 是另一条 buffer——片① 若统一帧缓冲，`#14` 需要迁移到新队列，届时"657 与 MyStatus 同 buffer"的保证要重验）。
- **风险点**：#14 若把 657 直发而不入 `GroupFrame` buffer，`SM 657` 会先于 `MyStatus` 到达，与 oracle 相反——**必须入同一 buffer**。

### `#15` 行级插入点（2026-11-20 追加，树 `648d545d1`）

- 收集单元：`delitem_frames: Vec<Vec<u8>>`（`lib.rs:25901` 声明）；
- 循环内序：`delitem_frames.push(sm_delitem)`（`:25941`）→ `it.index=0`（`:25938-25940`）→ `recalc_session_ability(...)`（`:25947-25954`）→ `delitem_frames.extend(magic_events→frame)`（`:25973-25977`）；
- 统一发送：`for body in delitem_frames { tx.send(...) }`（`:26003`）；
- **插入点**：657 两个自帧 **append 在 `:25977` 之后**（即 delitem 与 212/210 之后），广播 `broadcast_charstatuschanged_except_self` **在同一循环项内单独调用**；
- 断言：该 socket 的 ident 序列中 657 位于 delitem 之后；self 657 == 2 / 观察者各 1 / 范围外 0；**两条 self 657 相互先后不断言**（§47）。

### `#15` 复查：是否已接 + 两条收集单元（2026-11-20，树 `648d545d1`）

- **六形态自查（函数体 `lib.rs:25848-26060`）**：`tx.send`/`657`/`charstatus`/`DeferredSend`/`push_actor`/`notice_frame` **全 0**；`GroupFrame` 仅 53（`:26024`）、`DuraChange`（`:26025-26034`）、`SysMessage`（`:26030-26042`）⇒ **`#15` 是真缺口**。
- **两条收集单元**：① `delitem_frames`（`:25901` 声明 / `:25941` push / `:25973` extend / **`:26003` 直发**）；② `frames: RunFrames`（`:26024` `health_spell_changed`、`:26025-26034` DuraChange、`:26030-26042` SysMessage，**组边界 flush**）。
- **同一次处理里 `frames` 是否也产 53/642/100：会** —— 复活本体无条件 `frames.health_spell_changed(...)`（`:26024`）+ 无条件 SysMessage（`:26030-26042`）；DuraChange 由 `t_dura != Round(n_dura/1000)`（`:25999-26003`）决定，归零槽同样可能命中。
- **结论**：657 必须进 **`frames`**（按 prio 155 与 53/642/100 同组排序），**不能走 `delitem_frames`**；`#15` 与 `#14` **同型**——都需给 `RunFrames` 加 `CharStatusChanged` 变体 + 逐收件人扇出（`Series` 取收件人自己的 `HitSpeed`）。
