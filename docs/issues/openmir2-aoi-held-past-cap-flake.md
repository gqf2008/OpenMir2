# aoi 抖动对：离场标记「超硬上限」计数器在并行测试下互串

> **卡**：`openmir2-aoi-held-past-cap-flake`（作者 `openmir2-d9`；总监 `opc-fb` 2026-12-05 20:10 裁定立卡：
> 「aoi 偶发红单独开一张小卡，段 3+4 卡合并后派给作者」）
> **状态**：**卡面阶段（v1，停更）**。
> **迁移（总监 2026-12-05 20:58）**：本卡**现在就做**，从 `walgit/master` 另开分支 `card/aoi-held-past-cap-flake`（不叠在段 3+4 卡上），
> 取 **F2**；卡面随该分支走并继续更新。本分支这一份不再改；两处都合进来时以 `card/aoi-held-past-cap-flake` 上的为准。
> **总监要求**：先证「并行下能红」再修（串行化或拆计数器），带红绿自证。
> **口径**：只读分析，没有改代码、没有跑构建；本卡的机制与使用面都是读码结论，推断标「推断」。

## 0. 一句话

world-bevy `--lib` 的两条既有用例共用一个**进程级**静态计数器；libtest 并行下互相复位 / 累加 ⇒ 偶发
`left: 2, right: 1`（或 `left: 0`）。2026-12-05 在段 3+4 卡的 ① 树上，4 次整包里遇到 1 次。这是测试共享可变状态的问题，
不是产品缺陷；修法是让计数不再跨用例共享（或让这几条用例互斥）。

## 1. 现象（原样）

```text
assertion `left == right` failed: 超上限被强制丢弃必须计数到 1
  left: 2
 right: 1
assertion `left == right` failed: 超硬上限被强制丢弃必须计数
  left: 2
 right: 1
```

遇到记录（证据目录 `E:/UserTemp/attack-battle-state-evidence/`）：

| 跑法 | 结果 | 证据 |
| --- | --- | --- |
| `cargo test -p mir2-world-bevy --lib -j 4`（① 树） | 967 passed / **2 failed** | `s1-worldbevy-lib.txt` |
| 同一份源码重跑 3 次 | 969 / 0 / 0 ×3 | `s1-worldbevy-lib-rerun1.txt` … `rerun3.txt` |
| `aoi::tests` 串行 | 53 / 0 / 0 | `s1-worldbevy-aoi-serial.txt` |
| 之后的非变异整包、工作区全量门、变异重放 | 没再出现 | 段 3+4 卡面 §8.4 |

段 3+4 卡面 §8.4 已按总监 2026-12-05 19:45 的同意写成「已知抖动项，合并时按已知抖动处理，不当新红」。

## 2. 机制（读码）

- **计数器**：`mir2-rs/crates/world-bevy/src/aoi.rs` 的 `static DEPARTURE_MARK_HELD_PAST_CAP: AtomicU64`（进程级，与用例、与世界实例都无关）。
  读：`departure_mark_held_past_cap()`；复位：`reset_departure_mark_held_past_cap_for_tests()`（置 0）；
  累加：`DepartureMarks::renew_or_drop`——到期标记仍被观察者持有且超过 `DEPARTURE_MARK_HARD_CAP_MS` ⇒ 丢弃并加 1。
- **两条用例**：`aoi::tests::insert_does_not_silently_drop_cap_exceeded_marks` 与 `aoi::tests::departure_mark_hard_cap_drops_and_counts`。
  各自的骨架都是：复位 → 构造夹具 → `sweep_departure_marks` → 断言计数等于 1 → 复位。
- **交错**（推断，与观测到的 `left: 2` 相符）：A 复位、sweep（计数 1）之后，B 在此刻复位（计数 0）⇒ A 断言得 0；
  或者 A 的加 1 落在 B 的「复位之后、断言之前」⇒ B 断言得 2。
- **使用面**：全仓只有这两条用例读写这个计数器。生产代码里没有调用 `departure_mark_held_past_cap()` 的地方
  （`entity.rs` 里只有一处文档注释提到它）。

## 3. 修法选项（总监在派工时定；作者倾向 F2）

| 案 | 做法 | 写集 | 牙 | 代价 |
| --- | --- | --- | --- | --- |
| **F1 串行化** | 这两条用例（以及今后凡动这个计数器的用例）共用一把测试专用互斥锁（`std::sync::Mutex`，不引新依赖），持锁期间完成「复位 → … → 断言 → 复位」 | `aoi.rs` 的测试模块 | 去掉任一条的持锁 ⇒ 强制交错复现器重新变红 | 治标：静态还在，下一条新用例忘了持锁就会再犯 |
| **F2 拆计数器** | 计数器从进程级 static 挪进 `DepartureMarks`（每个实例一个），由实例或 `AoiStore` 暴露读数 | `aoi.rs`（产品侧小改）+ 两条用例 | 两个互不相干的 store：A 的 sweep 不得让 B 的读数变 ⇒ `held_past_cap_counter_is_per_store`；改回 static 即红 | 治本。`departure_mark_held_past_cap` 是 `pub` 函数，全仓没有外部调用（已核），但它属于公开接口 ⇒ 改动要在卡面与 CHANGELOG 写明 |

两案都**不改** `renew_or_drop` / `sweep_departure_marks` 的产品逻辑，也**不改两条用例的断言**。

## 4. 要求（总监）与本卡的证法

**先证「并行下能红」，再修，带红绿自证。**

1. **修之前先证**：
   - 统计证：同一份源码并行跑 `cargo test -p mir2-world-bevy --lib -j 4 -- aoi::tests` 至少 20 次，记录红次数
     （今天的基线是 4 次整包里 1 次；单跑 `aoi::tests` 的命中率**推断**更高，因为两条用例更可能同时被调度）。
   - 确定性证：一个**不入库**的复现器——两个线程各跑一条用例的主体，在线程 A「sweep 之后、断言之前」放栏栅，
     让线程 B 恰在此刻复位 ⇒ 必红。复现器源码与输出放证据目录。
2. **把牙先写出来对着旧实现跑出红**（F2 的 `held_past_cap_counter_is_per_store`；F1 的复现器红）。
3. **修**：按选定的案改。
4. **绿**：同一并行命令至少 50 次全绿；复现器在修后不再能红（F1：线程 B 被锁挡住；F2：线程 B 复位的是自己那份计数器）；牙转绿；
   两条既有用例的既有红检各复跑一次（`insert` 里加回 `retain` ⇒ 第一条仍红；去掉 sweep 里的计数 ⇒ 第二条仍红），确认没丢牙。

## 5. 判据草案与牙

测试名是草案。

| # | 判据 | 调用的生产函数 | 把实现改坏会红在哪条断言 |
| --- | --- | --- | --- |
| A1 | 计数按实例隔离（F2）/ 两条用例互斥（F1） | `DepartureMarks::renew_or_drop` | F2：计数改回进程 static ⇒ `held_past_cap_counter_is_per_store`。F1：去掉任一条的持锁 ⇒ 复现器红 |
| A2 | 两条既有用例的断言与判据不变 | 同上 | 任何一条变红即红 |
| A3 | 既有红检不丢 | `DepartureMarks::insert`、`AoiStore::sweep_departure_marks` | 加回 `retain` / 去掉计数 ⇒ 对应既有用例仍红（各复跑一次，留证） |
| A4 | 并行稳定 | — | 并行命令至少 50 次全绿；另附串行一次的计数 |

## 6. 验收命令

```sh
cd mir2-rs && cargo fmt --all -- --check
cd mir2-rs && cargo test -p mir2-world-bevy --lib -j 4            # 并行，至少 50 次
cd mir2-rs && cargo test -p mir2-world-bevy --lib -j 4 -- --test-threads=1 aoi::tests
```

clippy 与工作区全量门按总监给的窗口跑（本卡若取 F2 动了产品侧的 `pub` 接口，要跑全量）。

## 7. 不做的事

- 不改 `renew_or_drop` / `sweep_departure_marks` 的产品逻辑与既有判据；不改两条用例的断言；不用重跑掩盖。
- 不为这件事引入第三方串行化依赖（`std::sync::Mutex` 够用）。
- 不在段 3+4 卡合并前动手（总监的开工顺序）。

## 8. 没核到的

- 单跑 `aoi::tests` 时的实际命中率（需要构建，卡面阶段没跑）。
- 除这两条之外，将来是否会新增读这个计数器的用例或指标出口（今天没有）。

## 9. 门禁记录（卡面阶段）

分支 `card/attack-batch-c-design`（与设计件的裁定记录同一提交）。只新增文档 ⇒ 只跑 python 门，每条单独判 rc，不接管道。
证据目录 `E:/UserTemp/attack-battle-state-evidence/c-design/`。

| 门 | rc | 计数 | 证据 |
| --- | --- | --- | --- |
| `docs_anchor_gate.py --prose --base walgit/card/attack-battle-state`（本轮三份文档合计） | 0 | 检查 153 / 悬空 0 / 越界 0 / 符号缺失 0 / 高 churn 0 | `c3d-docs-anchor-vs-card.txt` |
| `docs_anchor_gate.py --prose --base walgit/master`（叠在段 3+4 卡之上） | 0 | 检查 165 / 悬空 0 / 越界 0 / 符号缺失 0 / 高 churn 0 | `c3d-docs-anchor-vs-master.txt` |
| `t_reservation_gate.py check` | 0 | 预约表 299 行 / whitelist 299 号 | `c3b-t-reservation.txt` |
| `whitelist_anchor_gate.py check` | 0 | 672 条锚 ALL PASS | `c4b-whitelist-anchor.txt` |

**红过留痕**：散文锚门本轮首跑 rc=1（`c3a-docs-anchor-vs-card.txt`：检查 153 / 符号缺失 3）——C0 卡面三处把方法名写在了它的调用行上
（那一行里只有被调用的函数名）。换成该行实际出现的符号后复跑绿；没有改判据。

**没跑的**：`cargo` 各门与 `tool_selftest_gate.py` 全量（本轮没有 Rust 改动、没有工具改动）。
