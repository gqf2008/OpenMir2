# openmir2-itemlist-element-compare

> 状态：**已实现（2026-11-20，`card/itemlist-elements`；第二方待签）**。
> 来源：IT-17 复评的"记录而不比"审计；**卡面前提已纠正**（见 §0 表）——IT-16 的吃物品路径
> 早已逐件比，真缺口在 `readbook` 与 `eat_move` 三处。

## 0. 现状盘点（master `da63bae28`，动作前）

| 位置 | 动作前比了什么 | 漏了什么（夹具已记录） |
| --- | --- | --- |
| `readbook.rs`（IT-17a 对拍器，`run_readbook_parity`） | **只比件数** | 元素全漏：`make_index/index/dura/dura_max`（夹具记录这 4 字段，**无 `desc`**） |
| `eat_move.rs`（IT-09/10/11 `run_move_parity`） | 件数 + **仅首件 `make_index`**（且仅 golden 非空时） | `index/dura/dura_max/desc` 以及"非首件"全漏（夹具记录完整 5 字段） |
| `eat_move.rs`（IT-13 对照器） | **只比件数** | 元素全漏（夹具记录完整 5 字段） |
| `useitem.rs`（IT-16 吃物品路径） | **已逐件比**：前段整 `BagItem` 含 `make_index`；解包尾段排除墙钟 `make_index` 后比 `(index,dura,dura_max,desc)` | **无缺口**（本卡以此为写法样板，**不动**） |

"记录而不比"比"未覆盖"更危险：夹具里明明有值，看起来像在比。

## 1. 实现（2026-11-20）

- `eat_move.rs` 两处：golden `item_list` → `Vec<BagItem>`（新 helper `golden_bag_items`，5 字段全取），
  **整 `Vec` 相等**（这些路径无解包、无墙钟 `make_index` 生成 ⇒ 不需要排除项）。
- `readbook.rs`：逐件比 `(make_index, index, dura, dura_max)`；**夹具未记录 `desc` ⇒ 该字段本卡不覆盖**
  （若要覆盖，先扩 `readbook-probe` 的记录面，另开）。
- **IT-16 未动**（其比较器已是标准形态）。

## 2. 牙（§50：三处各一颗，且必须证明"只红对应的那一条"）

每颗都把**该处期望的 `dura` + 1**（`MUTATION` 标记，§31 还原后 sha 相等、`grep MUTATION`=0）：

| 牙 | 变异点（**具体调用点**） | 红 | 同变异下仍绿（隔离证明） |
| --- | --- | --- | --- |
| T1 readbook | `readbook.rs` 的 `run_readbook_parity` 内**该测试自己的**比较元组：`want["dura"]` 期望表达式 `+1` | `it17a_*`：6 条里 **4 failed**（带件的 4 条门） | `it09_` 1 passed |
| T2 eat_move 对拍器（IT-09/10/11） | `eat_move.rs` 的 `run_move_parity` 内、`let mut want_items = golden_bag_items(...)` **之后的调用点**：`want_items.first_mut().unwrap().dura += 1`。**不是改共用助手 `golden_bag_items` 本身** | `it10_` **2 failed**（唯一保留件的例 `eat_fail_shape2_norandommap_no_eat`；it09/it11 的例均已吃空 ⇒ `first_mut` 不触发） | `it13_` 6 passed、`it17a` 6 passed |
| T3 eat_move IT-13 对拍器 | `eat_move.rs` 的 **IT-13 对照器**内自身那一处 `golden_bag_items(...)` 调用点：`want_items.first_mut().unwrap().dura += 1` | `it13_` **3 failed**（`eat_fail_shape5_no_guild` 等保留件的例） | `it09_` 1 passed、`it17a` 6 passed |

> **复现路径注意**：若直接改**共用助手** `golden_bag_items()` 本身（例如在里面给 `dura` 加 1），
> `it10_` 与 `it13_` 会**同时红**——那是**预期结果**，不代表两者不独立。本表所说的"独立性"指
> **改各自调用点时互不影响**（T2 的调用点只被 IT-09/10/11 的对拍器用；T3 的调用点只在 IT-13 对照器内）。

⇒ 三处**彼此独立**（无共享比较函数/状态），"一条用例钉住 A 支不代表 B 支"的反例在 T2 的 it10 上可见
（同组内只有"有件"的例能咬）。

## 3. 门

- `cargo test -p game-svr --lib -- it09_/it10_/it11_/it13_/it17a` → 1/3/6/6/6 全 passed，rc=0；
- 全量 `cargo test -p game-svr --lib` → `running 2228`，**2155 passed / 0 failed / 73 ignored**，rc=0；
- `cargo fmt --all -- --check` rc=0；`clippy --all-targets` 待窗口（未起）。

## 4. 边界

- 不改 `use_item` / `readbook` / `eat_move` 语义；只改测试侧比较器。
- readbook 的 `desc` 字段不覆盖（夹具未记录）；`magic_arr_*`（17b）与 `char_status/hit_speed`
  （经 657 payload 间接比）不在本卡。

## 5. 第二方签收（2026-11-29，openmir2-05 @ master `f9a4448f2` 独立复核）

**结论：AGREE（附两条精度注记，均不阻塞签收）。** IT-17 升满解锁条件就此满足。

复核证据（独立 worktree `card/itemlist-verify-2nd`，基线 master `f9a4448f2`，定向 `-p` 构建）：

1. **实现声明与提交一致**：合并 `59b70e78b`（分支 `card/itemlist-elements`：实现 `f0f097a02`
   + docs `d8737d6cc`/`3873a80c0`；改动仅 `eat_move.rs`/`readbook.rs` 两文件）。三比较器现状
   逐一对上卡面 §1：readbook 逐件四元组 `(make_index,index,dura,dura_max)` 且注明 desc 不覆盖；
   eat_move 两处 `golden_bag_items`（5 字段全取）整 `Vec` 相等、调用点各自独立（`run_move_parity`
   与 `run_guild_parity` 各一处）；IT-16 比较器未动（现状=墙钟排除逐件比，与 §0 描述吻合）。
2. **牙基线绿**：`it09_/it10_/it11_/it13_/it17a` = **23 passed / 0 failed，rc=0**（较卡面
   22 多 1 = IT-17 weight 面批次 it17a 6→7，manifest 有记载，非本卡偏差）。
3. **变异抽验（T2 组）**：守卫式 `if let Some(w) = want_items.first_mut() { w.dura += 1 }`
   ⇒ 恰复现卡面预测：**it10_ 2 failed**（`it10_norandom_branch_no_eat` +
   `it10_random_scroll_host_parity`）、it09_/it11_/it13_/it17a 全绿（21 passed，rc=101）；
   还原后 sha 相等（`34b6db89…` 前=后）、`grep MUTATION`=0。
   - **注记 A（P3，卡面文本）**：卡面字面片段 `want_items.first_mut().unwrap().dura += 1`
     对空 golden 清单会 panic ⇒ 实测 10 failed（it09/it10/it11 全组）——卡面「2 failed」
     数字对应守卫式。建议把 §2 T2 变异文本改守卫式（实现与隔离声明不受影响）。
4. **缺口与后续批次**：desc 覆盖为条件句（「若要…另开」），无未闭合引用；IT-16 样板口径与现状一致。
5. **manifest 口径**：IT-17 条目（`parity-gap-items.json`）「残留 item_list ③-B 归本卡、
   签收后升满」与本卡状态一致 ⇒ 本签收即解锁 IT-17 升满。
   - **注记 B（口径澄清，对派工语）**：MG-48 的阻塞卡是 `refmsg-queue-model`（magic 域 scope
     + triage「保持 scope 键——残留…refmsg-queue-model 卡阻塞」），非本卡——「签收解锁
     IT-17/MG-48 两条」按 manifest 实际口径应为「IT-17 一条」。

签收人：openmir2-05（独立复核，未参与原实现；实现问题零发现）。
