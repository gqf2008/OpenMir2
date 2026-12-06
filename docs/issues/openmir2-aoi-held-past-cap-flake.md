# aoi 抖动对：离场标记「超硬上限」计数器在并行测试下互串

> **卡**：`openmir2-aoi-held-past-cap-flake`（作者 `openmir2-d9`；总监 `opc-fb` 2026-12-05 20:10 裁定立卡：
> 「aoi 偶发红单独开一张小卡」；20:58 裁定取 F2、现在就做）
> **分支**：`card/aoi-held-past-cap-flake`，基线 `walgit/master` `9e124ad2c`。**不叠在段 3+4 卡上**，可独立合并。
> **写集**：`mir2-rs/crates/world-bevy/src/aoi.rs` + 本卡面 + `mir2-rs/tests/parity/whitelist.md` 一行（T-192 的行号锚随 aoi.rs 行号平移，§7）。
> **状态**：**交件就绪**（2026-12-06 08:17）：总监的四个条件全部达成——复现器对旧实现必红、修后整包并行 **50/50 全绿（逐名与基线全等）**、
> 生产读点为零、变异让入库的牙变红；工作区级三门待总监窗口（§6）。红绿自证与门禁见 §4 / §6。

## 0. 一句话

world-bevy `--lib` 的两条既有用例共用一个**进程级**静态计数器；libtest 并行下互相复位 / 累加 ⇒ 偶发
`left: 2, right: 1`（或 `left: 0`）。2026-12-05 在段 3+4 卡的 ① 树上，4 次整包里遇到 1 次。
这是测试共享可变状态的问题，不是产品缺陷。**修法（总监取 F2）**：计数器挪进 `DepartureMarks`，每张表各数各的。

## 1. 现象（原样）

```text
assertion `left == right` failed: 超上限被强制丢弃必须计数到 1
  left: 2
 right: 1
assertion `left == right` failed: 超硬上限被强制丢弃必须计数
  left: 2
 right: 1
```

遇到记录（证据目录 `E:/UserTemp/attack-battle-state-evidence/`，段 3+4 卡那时的一批）：

| 跑法 | 结果 | 证据 |
| --- | --- | --- |
| `cargo test -p mir2-world-bevy --lib -j 4`（① 树） | 967 passed / **2 failed** | `s1-worldbevy-lib.txt` |
| 同一份源码重跑 3 次 | 969 / 0 / 0 ×3 | `s1-worldbevy-lib-rerun1.txt` … `rerun3.txt` |
| `aoi::tests` 串行 | 53 / 0 / 0 | `s1-worldbevy-aoi-serial.txt` |

## 2. 机制（读码）

- **计数器**：`aoi.rs` 的 `static DEPARTURE_MARK_HELD_PAST_CAP`（进程级，与用例、与世界实例都无关）。
  读：自由函数 `departure_mark_held_past_cap`；复位：`reset_departure_mark_held_past_cap_for_tests`（置 0）；
  累加：`DepartureMarks::renew_or_drop`——到期标记仍被观察者持有且超过 `DEPARTURE_MARK_HARD_CAP_MS` ⇒ 丢弃并加 1。
- **两条用例**：`aoi::tests::insert_does_not_silently_drop_cap_exceeded_marks` 与 `aoi::tests::departure_mark_hard_cap_drops_and_counts`。
  各自的骨架都是：复位 → 构造夹具 → `AoiStore::sweep_departure_marks` → 断言计数等于 1 → 复位。
- **交错**（与观测到的 `left: 2` 相符，§4.1 用栏栅钉死复现）：A 复位、sweep（计数 1）之后 B 复位（计数 0）⇒ A 断言得 0；
  或者 A 的加 1 落在 B 的「复位之后、断言之前」⇒ B 断言得 2。

## 3. 裁定与做法（F2）

**总监条件（2026-12-05 20:58）**：① 先证——不入库的确定性复现器对着旧实现跑红，留输出；② 修后 world-bevy 包并行至少 50 次全绿；
③ 逐名 diff 无 new / missing、三项计数不变；④ 动手时若发现这个计数器其实有生产读点，改走 F1 并先报。

改动（只在 `aoi.rs`）：

| 处 | 旧 | 新 |
| --- | --- | --- |
| 计数器 | 进程级 `static DEPARTURE_MARK_HELD_PAST_CAP`（原子） | `DepartureMarks` 的私有字段 `held_past_cap`（随表；每张表一个） |
| 累加 | `renew_or_drop` 里 `fetch_add` | `renew_or_drop` 里 `saturating_add(1)`（不会溢出 panic，与原来不 panic 一致） |
| 读数 | 自由函数 `departure_mark_held_past_cap` | `DepartureMarks::departure_mark_held_past_cap`；`AoiStore::departure_mark_held_past_cap`（缺省 0，`EntityStore` 的实现读本表资源） |
| 复位 | 自由函数 `reset_departure_mark_held_past_cap_for_tests` | 不需要：夹具每次新建一张表，读数从 0 起 |
| 两条用例 | 首尾各复位一次；读进程级计数 | 去掉复位；读数改读本表。**既有断言的期望值与消息一字未改** |
| 牙 | 无 | `departure_mark_hard_cap_drops_and_counts` 末尾加一条隔离断言：本表丢弃过 1 条之后，另一张新建的表读数仍是 0 |

- **不新增用例名**（条件 ③）：牙放进既有用例，用例数与名字集合不变。
- **公开接口变化**（仓内 `pub` 项）：删两个自由函数，加一个 `pub` 方法与一个带缺省实现的 trait 方法。
  全仓调用面已核：只有 `aoi.rs` 与 `entity.rs` 的一处注释（§4.4）。
- **没动的**：`renew_or_drop` / `AoiStore::sweep_departure_marks` / `EntityStore::inner_sweep_departure_marks` 的判定逻辑（谁续期、谁丢弃）逐字未变。

## 4. 证据（四个条件逐条）

证据目录 `E:/UserTemp/attack-battle-state-evidence/aoi/`。受控状态全部由脚本 `scripts/aoi/aoi_states.py` 从 master 原件确定性生成
（原件 sha256 `27b1e21f2ee7fdb748258e2bc7e539fe34b831268cbcf6ae18ae9b7c859d6ab6`），装进工作树时逐次核 sha256（`states.log`）。

### 4.1 条件 ①：复现器对旧实现跑红

**旧实现（新基 `fd476919f` 的 aoi.rs 原件）+ 不入库的复现器**（状态 `aoi.repro_old.rs`，sha256 `5ad943b1…`）：

- 复现器把两条用例的主体放进两个线程，用 **mpsc 双向同步**（带 30 秒超时）钉死交错：两边都复位之后 A 先 sweep、B 再 sweep，两边才读数。
- 单独跑 `--exact aoi::tests::zz_repro_held_past_cap_crosstalk`：**3 次 3 红**（`aoi-r1-red1/2/3`，rc 都是 101），失败原文与 §1 观测到的一模一样：

```text
thread 'aoi::tests::zz_repro_held_past_cap_crosstalk' (55456) panicked at crates\world-bevy\src\aoi.rs:2875:9:
assertion `left == right` failed: 超上限被强制丢弃必须计数到 1（线程 A）
  left: 2
 right: 1
```

- 同一组交错放到修后的实现上（状态 `aoi.f2_repro.rs`，sha256 `cb42b3bf…`）：**3 次 3 绿**（`aoi-r2-green1/2/3`）——A 读到 1、B sweep 前读到 0、sweep 后读到 1。
- 复现器源码见 §9，**不入库**（没进任何提交；每次装进工作树都核过 sha256，见 `states.log`）。

### 4.2 条件 ②：修后整包并行全绿

干净目录（`E:/UserTemp/d9-aoi-target`）整包并行 `cargo test -p mir2-world-bevy -j 4`，新基 `90f62ca00` 上第 101–150 次。

**已完成 50/50 次；SAME 50，偏离 0。** 单次 23–2794 秒（期间机器有别的车道在跑，时间偏长）。

注（如实）：
- 这批跨了夜：00:01 系统低内存回收把后台跑批杀了，随后整机睡了 8 小时，08:14 起补跑；`run-113` 在内存危机里卡了 2794 秒但最终 SAME。
- `run-112` 第一次（00:01）以 `0xc0000142`（DLL 初始化失败，内存危机导致）中止，结果是无效的；08:17 重跑 rc=0、46 秒，表里用的是重跑那次。
- `run-101` 在 tsv 里有两行（23:29 那次在旧基 `fd476919f` 上、23:33 那次在新基 `90f62ca00` 上），表里用新基那次。
- 每一行的 `aoi_sha16` 都是 `48d21b369fdab75e`（= 本卡改后的 aoi.rs），每次三元组都是 1178 / 0 / 0、名字多重集 1178、与基线逐名相等。

| 批 | 序号 | 结果 |
| --- | --- | --- |
| 100 | run-101 | rc=0，50 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 100 | run-102 | rc=0，59 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 100 | run-103 | rc=0，61 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 100 | run-104 | rc=0，73 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 100 | run-105 | rc=0，68 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 100 | run-106 | rc=0，58 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 100 | run-107 | rc=0，56 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 100 | run-108 | rc=0，50 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 100 | run-109 | rc=0，65 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 110 | run-110 | rc=0，51 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 110 | run-111 | rc=0，60 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 110 | run-112 | rc=0，46 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 110 | run-113 | rc=0，2794 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 110 | run-114 | rc=0，29 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 110 | run-115 | rc=0，27 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 110 | run-116 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 110 | run-117 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 110 | run-118 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 110 | run-119 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 120 | run-120 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 120 | run-121 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 120 | run-122 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 120 | run-123 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 120 | run-124 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 120 | run-125 | rc=0，25 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 120 | run-126 | rc=0，25 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 120 | run-127 | rc=0，25 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 120 | run-128 | rc=0，25 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 120 | run-129 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 130 | run-130 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 130 | run-131 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 130 | run-132 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 130 | run-133 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 130 | run-134 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 130 | run-135 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 130 | run-136 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 130 | run-137 | rc=0，23 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 130 | run-138 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 130 | run-139 | rc=0，23 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 140 | run-140 | rc=0，23 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 140 | run-141 | rc=0，23 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 140 | run-142 | rc=0，23 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 140 | run-143 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 140 | run-144 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 140 | run-145 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 140 | run-146 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 140 | run-147 | rc=0，24 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 140 | run-148 | rc=0，23 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 140 | run-149 | rc=0，23 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |
| 150 | run-150 | rc=0，23 秒，48d21b369fdab75e，1178 / 0 / 0（SAME） |

### 4.3 条件 ③：逐名 diff 与三项计数

基线 = 新基整包一次（`aoi-b0p-pkg.txt`，1178 / 0 / 0，28 段；旧基 `9e124ad2c` 那次是 1163 / 0 / 0，`aoi-b0-pkg.txt`，差 15 条 = 段 3+4 卡新增）。

逐名比较（多重集，按 `test <名> ... <态>` 行逐份对基线）：**50 份里 SAME 50、偏离 0**；全部跑完要求 new / missing / 同名异态都为 0 且三元组恒 1178 / 0 / 0。

### 4.4 条件 ④：生产读点核查

全 `mir2-rs`（`.rs` / `.md` / `.toml` / `.py`，排除构建目录）按三个旧名字（`DEPARTURE_MARK_HELD_PAST_CAP`、
`departure_mark_held_past_cap`、`reset_departure_mark_held_past_cap_for_tests`）搜，只命中两个文件：`aoi.rs`（定义与两条用例）与
`entity.rs`（`EntityStore::inner_sweep_departure_marks` 的文档注释里一处纯文本字样）。
**生产代码没有读点** ⇒ 不触发 F1。动手前（21:0x）与收尾时（23:1x）各搜一次，结果相同。

### 4.5 牙的红检（变异：计数改回进程级）

变异：在修后的树上把「计数」改回进程级 static（状态 `aoi.f2_repro_mut.rs`，sha256 `fb006db1…`；只用于证明牙咬得住，不入库）。

| 跑法 | 结果 | 证据 |
| --- | --- | --- |
| `--exact aoi::tests::departure_mark_hard_cap_drops_and_counts`（= 入库用例的隔离断言） | **红** `left: 1, right: 0`——「计数必须随表隔离：别的表的强制丢弃不得计入这里」 | `aoi-r3-tooth.txt`（rc=101） |
| `--exact aoi::tests::zz_repro_held_past_cap_crosstalk` | **红** `left: 2, right: 1`（线程 A） | `aoi-r3-repro.txt`（rc=101） |

⇒ 「把计数退回进程级」这条回归会让**入库的牙**变红，不只是靠不入库的复现器。

### 4.6 旧实现上的统计证（尽力）

| 树 | 跑法 | 次数 | 红 |
| --- | --- | --- | --- |
| 旧基 `9e124ad2c`（旧实现） | `--lib -j 4 -- aoi::tests` | 20 | 0（`run-801`…`run-820`） |
| 旧基 `9e124ad2c`（旧实现） | `--lib -j 4`（整库 955） | 10 | 0（`run-851`…`run-860`，每次 955 / 0 / 0） |
| 新基 `fd476919f`（旧实现） | `--lib -j 4 -- aoi::tests` | 20 | 0（`run-861`…`run-880`） |

**如实说**：概率抽样没撞上（这 50 次里 0 次），条件 ① 的证明力全部来自 §4.1 的确定性复现器；统计数只当背景。

### 4.7 证据目录污染事件（2026-12-05 23:16–23:2x；已处置）

- **事实**：23:16:31 起有**另一条车道**在用本车道的私有构建目录 `E:/UserTemp/attack-battle-state-target` 构建
  （`cargo test -p game-svr --lib -j 4 <单个测试名>` 的循环，19 个 build 进程、cpu 100%）。第 8 次整包并行（`run-8`，rc=101）
  因此执行的是**别人分支的二进制**：失败用例 `world::weapon_durability_tests::queued_attack_battle_state_is_immune_to_later_flag_sync`
  在本树（= master `fd476919f`）里 grep 0 命中，且那一段是 971 个用例（本树 970）；`run-8` 的 stderr 里是
  「Blocking waiting for file lock on build directory」+「Finished in 21.45s」。就是「同名单元同 fingerprint、最后写入者赢」那类。
- **处置**：那个目录上的 50 次并行**整体作废**；换干净目录 `E:/UserTemp/d9-aoi-target`（全量首编）重跑，
  §4.2 / §4.3 的数**只认干净目录那批**。
- **不受影响**（都在污染窗口 23:16 之前）：基线（旧基 1163 / 新基 1178）、§4.1 复现器红 3/3 与修后绿 3/3、§4.5 变异双红、
  `--lib` 整库 971 / 0 / 0（= 955 + 15 + 1 复现器）。这些跑的二进制是 `mir2_world_bevy-de2e383437bab411.exe`，计数与本树吻合。
- 已报总监（2026-12-05 23:23）；总监 23:24 回：① 换 `E:/UserTemp/d9-aoi-target` 重跑批准；② 已广播该目录归 d9 私有、
  任何人不得再用（并统一要求别从证据文档里抄带 `CARGO_TARGET_DIR=` 的命令，多半是这么进错的）；
  ③ **污染前那批证据（基线 1163 / 1178、复现器红绿、变异双红、lib 971）采信为有效，不重跑**；④ 那条外来红用例转给复核者与各车道自查。

## 5. 判据与牙

| # | 判据 | 调用的生产函数 | 把实现改坏会红在哪条断言 |
| --- | --- | --- | --- |
| A1 | 计数随表隔离 | `DepartureMarks::renew_or_drop`、`AoiStore::departure_mark_held_past_cap` | 计数改回进程级 ⇒ `departure_mark_hard_cap_drops_and_counts` 末尾的隔离断言（§4.5 实测） |
| A2 | 两条既有用例的断言与判据不变 | 同上 | 任何一条变红即红 |
| A3 | 既有红检不丢（加回 `retain` / 去掉计数） | `DepartureMarks::insert`、`EntityStore::inner_sweep_departure_marks` | 既有断言的期望值与消息未改 ⇒ 两个变异仍落在同一批断言上。**本卡没有重跑这两个变异**（§8） |
| A4 | 并行稳定 | — | 整包并行至少 50 次全绿（§4.2） |

## 6. 门禁记录

分支 `card/aoi-held-past-cap-flake`（基 `fd476919f`）。证据目录 `E:/UserTemp/attack-battle-state-evidence/aoi/`。每条单独判 rc，不接管道。

| 门 | rc | 计数 / 结果 | 证据 |
| --- | --- | --- | --- |
| `cargo fmt --all -- --check`（在 `mir2-rs/` 下） | 0 | 无输出 | `aoi-b4-fmt.txt` |
| `cargo clippy -p mir2-world-bevy --all-targets -j 4 -- -D warnings` | 0 | 0 warning / 0 error（21.7 s） | `aoi-b4-clippy.txt`、`logs/aoi-b4-clippy.err` |
| `docs_anchor_gate.py --prose --base walgit/master`（**红过一次**） | 0 | 检查 0 / 悬空 0 / 越界 0（本卡没有 `path:line` 锚；0 ≠ 全部锚干净）。首跑红：我把 T-192 的行号写成带行号的反引号锚（高 churn 文件必须写符号锚）⇒ 改成不带行号的写法后复绿，判据没动 | `c1b-docs-anchor.txt`（红）、`c1d-docs-anchor.txt`（绿） |
| `t_reservation_gate.py check` | 0 | 预约表 299 行 / whitelist 299 号 | `c2-t-reservation.txt` |
| `mir2-rs/tests/parity/m3/whitelist_anchor_gate.py check`（**首跑红**） | **1** | RED ANCHOR_DRIFT：T-192 的行号锚（本卡改前是 `aoi.rs` 第 556 行，±3 行）内不含 `fixed_hide_mode`（本卡在 aoi.rs 顶部净增 8 行） | `c3-whitelist-anchor.txt` |
| 同上，把锚移到同一行代码的新行号 564 之后复跑 | 0 | 672 条锚 ALL PASS | `c3b-whitelist-anchor.txt` |
| `cargo clippy --workspace --all-targets -j 4 -- -D warnings` | 〈放行后〉 | | |
| `cargo test --workspace -j 4` | 〈放行后〉 | | |
| `cargo run -p msgcodegen -- --check` | 〈放行后〉 | | |

**合 master 后（head `01d9827d3`，合入 `6a2d5adc9`）**：三条 python 门在合并树上复跑——散文锚门 rc=0（0 锚）、t_reservation rc=0（302 / 302）、
whitelist 锚门 rc=0（680 条 ALL PASS，含 master 侧新登记的卡）；merge-tree 无冲突，`aoi.rs` 仍是本卡改后的内容（sha256 `48d21b369f…`）。
§4.2 的 50 次并行证据跑在合并前的基 `90f62ca00` 上；本卡只动 AOI 计数，与 master 带进来的 `world.rs` / 白名单改动无交集，
合并树上的工作区级三门由总监按他的口径直接跑。

**红过留痕**：白名单锚门的红是**本卡自己造成的**（改 aoi.rs 导致行号平移）；处置只把 T-192 的行号锚从 556 移到 564（仍是同一行代码），没有改判据、没有放宽门槛、没有关任何检查。
**没跑的**：`tool_selftest_gate.py`（本卡没碰工具）；A3 的两个既有红检变异（§8）；真机 / 对拍（§8）。

## 7. 写集与残留

- **写集**：`mir2-rs/crates/world-bevy/src/aoi.rs`、本卡面，以及 **`mir2-rs/tests/parity/whitelist.md` 一行**——T-192 的行号锚（`aoi.rs` 第 556 行 → 第 564 行）：
  本卡在 aoi.rs 顶部净增 8 行，锚点行漂了（第一跑红：`c3-whitelist-anchor.txt` 的 `RED ANCHOR_DRIFT`，见 §6）。
  只改数字，T 号 / 判据 / 文字原样未动；锚门复跑 672 条 ALL PASS（`c3b-whitelist-anchor.txt`）。
- **顺手核见的一处旧漂移（没动，如实报）**：T-192 同一格里的「增量路径同款守卫在 `:2286-2289`」在**我改之前**就已经不对——
  新基原件里那对守卫在 2337–2340（`git show HEAD:…` 核过）。它不带声明符号 ⇒ 锚门不判；我没改它（不在本卡要修的红里），
  要不要顺手订正请总监定。
- **写集之外的一处旧字样（没动，如实报）**：`entity.rs` 的 `EntityStore::inner_sweep_departure_marks` 文档注释里写着
  `` `aoi::departure_mark_held_past_cap` ``（纯文本，不是 rustdoc 链接，`cargo doc` 不会报警）。本卡写集不含该文件 ⇒ 没动；
  建议随 C0（那张卡会动注释）或由总监指定顺手改成新读法。
- **同路径的另一份卡面**：设计分支 `card/attack-batch-c-design` 上有本卡的 v1 卡面（已标「停更」）。两处先后合进 master 时
  同一文件是 add/add ⇒ 建议合并时取本分支的版本，或由总监授权把设计分支上那一份移除（删除类操作，我没有自行处理）。
- **残留物**：证据目录保留；构建目录 `E:/UserTemp/attack-battle-state-target/` 仍在「待 Owner 授权的清理项」里，不删。

## 8. 没做 / 没核到的

- **A3 的两个既有红检变异没有重跑**（把 `insert` 的 `retain` 加回去 ⇒ 第一条红；去掉 sweep 里的计数 ⇒ 第二条红）：
  两条断言的期望值与消息逐字未改，只是读数来源换成 `AoiStore::departure_mark_held_past_cap`，同一组变异仍落在同一条断言上；
  按总监的四条件，本卡没有为此再起两次编译（如实记在这里）。
- **「50 次全绿」只当条件 ② 的表面证据**：机制证明在 §4.1（旧实现必红）与 §4.5（退回进程级必红），不靠概率。
- **没核**：仓库之外有没有下游把这两个 `pub` 自由函数当 API 用（本仓无；这是内部 workspace crate，没有发布）。
- **没测**：别的平台上 libtest 的调度（只在本机 Windows 跑过）。
- **没做的**：没动 `entity.rs` 那处旧字样（写集外，§7）；没改 `CHANGELOG.md`（仓内那份是 C# 时代 standard-version 的产物，Rust 侧各卡都不维护它）；
  没跑真机 / 对拍（本卡是测试基础设施改动，L 级候选；判级留给 review）。

## 9. 复现器源码（不入库）

两版复现器只在「读数从哪来」上不同（旧接口 vs 本表），交错顺序相同：两边都复位 / 建表之后，A 先 sweep、B 再 sweep，两边才读数。
同步用 `mpsc` 双向通道（带 30 秒超时），对端线程若提前 panic，这边不会永远挂着。

### 9.1 旧实现上的版本（放进 `aoi.rs` 的测试模块；状态 `aoi.repro_old.rs`）

```rust
    /// **复现器（不入库）**：把两条既有用例的主体放到两个线程里，用带超时的双向同步钉死交错——
    /// 两边都复位之后 A 先 sweep、B 再 sweep，然后两边才读数。
    ///
    /// 旧实现（进程级计数）下必红：A 读到 2、B 读到 2。实际观察到的 `left: 2, right: 1` 就是这个交错。
    #[test]
    fn zz_repro_held_past_cap_crosstalk() {
        fn sync(tx: &std::sync::mpsc::Sender<()>, rx: &std::sync::mpsc::Receiver<()>) {
            tx.send(()).expect("同步发送失败");
            rx.recv_timeout(std::time::Duration::from_secs(30))
                .expect("同步超时：对端线程没有到达");
        }
        let (tx_a, rx_a) = std::sync::mpsc::channel::<()>();
        let (tx_b, rx_b) = std::sync::mpsc::channel::<()>();
        // 线程 A = `insert_does_not_silently_drop_cap_exceeded_marks` 的主体（断言换成回传导出）。
        let a = std::thread::spawn(move || -> u64 {
            reset_departure_mark_held_past_cap_for_tests();
            let (mut map, mut store, t) = departure_fixture();
            legacy_first_scan(&mut map, &mut store);
            store.record_departure(t, false, false, 1100);
            store.remove(t);
            let past_cap = 1100 + DEPARTURE_MARK_HARD_CAP_MS + 1;
            store.record_departure(999, false, false, past_cap);
            assert!(store.departure_mark(t, 0).is_some());
            sync(&tx_a, &rx_a); // 1：两边都已复位
            store.sweep_departure_marks(past_cap); // 计数：+1
            sync(&tx_a, &rx_a); // 2：B 此刻才开始 sweep
            sync(&tx_a, &rx_a); // 3：B 的 sweep 完成后两边才读数
            departure_mark_held_past_cap()
        });
        // 线程 B = `departure_mark_hard_cap_drops_and_counts` 的主体。
        let b = std::thread::spawn(move || -> u64 {
            reset_departure_mark_held_past_cap_for_tests();
            let (mut map, mut store, t) = departure_fixture();
            legacy_first_scan(&mut map, &mut store);
            store.record_departure(t, false, false, 1100);
            store.remove(t);
            let past_cap = 1100 + DEPARTURE_MARK_HARD_CAP_MS + 1;
            sync(&tx_b, &rx_b); // 1
            sync(&tx_b, &rx_b); // 2：A 已 sweep
            store.sweep_departure_marks(past_cap); // 计数：再 +1
            sync(&tx_b, &rx_b); // 3
            departure_mark_held_past_cap()
        });
        let a_got = a.join().unwrap();
        let b_got = b.join().unwrap();
        reset_departure_mark_held_past_cap_for_tests();
        assert_eq!(a_got, 1, "超上限被强制丢弃必须计数到 1（线程 A）");
        assert_eq!(b_got, 1, "超硬上限被强制丢弃必须计数（线程 B）");
    }
```

### 9.2 修后版本（状态 `aoi.f2_repro.rs`；只用于证明「同一组交错不再红」）

```rust
    /// **复现器（不入库）**：与旧实现上的复现器同一组交错——两边都准备好之后 A 先 sweep、B 再 sweep，
    /// 然后两边才读数；计数随表之后，B 在自己 sweep 之前先读一次本表（A 的那一次不得计入）。
    #[test]
    fn zz_repro_held_past_cap_crosstalk() {
        fn sync(tx: &std::sync::mpsc::Sender<()>, rx: &std::sync::mpsc::Receiver<()>) {
            tx.send(()).expect("同步发送失败");
            rx.recv_timeout(std::time::Duration::from_secs(30))
                .expect("同步超时：对端线程没有到达");
        }
        let (tx_a, rx_a) = std::sync::mpsc::channel::<()>();
        let (tx_b, rx_b) = std::sync::mpsc::channel::<()>();
        // 线程 A = `insert_does_not_silently_drop_cap_exceeded_marks` 的主体（断言换成回传导出）。
        let a = std::thread::spawn(move || -> u64 {
            let (mut map, mut store, t) = departure_fixture();
            legacy_first_scan(&mut map, &mut store);
            store.record_departure(t, false, false, 1100);
            store.remove(t);
            let past_cap = 1100 + DEPARTURE_MARK_HARD_CAP_MS + 1;
            store.record_departure(999, false, false, past_cap);
            assert!(store.departure_mark(t, 0).is_some());
            sync(&tx_a, &rx_a); // 1
            store.sweep_departure_marks(past_cap); // A 的表：计数 1
            sync(&tx_a, &rx_a); // 2
            sync(&tx_a, &rx_a); // 3
            store.departure_mark_held_past_cap()
        });
        // 线程 B = `departure_mark_hard_cap_drops_and_counts` 的主体；回传（sweep 前读数, sweep 后读数）。
        let b = std::thread::spawn(move || -> (u64, u64) {
            let (mut map, mut store, t) = departure_fixture();
            legacy_first_scan(&mut map, &mut store);
            store.record_departure(t, false, false, 1100);
            store.remove(t);
            let past_cap = 1100 + DEPARTURE_MARK_HARD_CAP_MS + 1;
            sync(&tx_b, &rx_b); // 1
            sync(&tx_b, &rx_b); // 2：A 已 sweep
            let pre = store.departure_mark_held_past_cap(); // A 的那一次不得计入 B 的表
            store.sweep_departure_marks(past_cap);
            sync(&tx_b, &rx_b); // 3
            (pre, store.departure_mark_held_past_cap())
        });
        let a_got = a.join().unwrap();
        let (b_pre, b_post) = b.join().unwrap();
        assert_eq!(a_got, 1, "线程 A：本表计数必须是 1");
        assert_eq!(b_pre, 0, "线程 B：别的表的强制丢弃不得计入本表");
        assert_eq!(b_post, 1, "线程 B：本表计数必须是 1");
    }
```
