# anchor-freshness-baseline — 白名单锚门四条漂移 + 工具门认树锚的基线红

> 状态：**已合并 master**（2026-12-05，openmir2-7d；派工与裁定：总监 opc-fb）。
> 合并记录：卡面提交 `9e124ad2c820d67ccb70ec8dfc4da5ab1af37e94` 即 master 头（主干快进 2026-12-05 15:13）。
> 车道：`.worktrees/anchor-freshness`，分支 `card/anchor-freshness-baseline`；已 rebase 到
> master `6c2f2617b26fd70e66a771146f402e3c2022ae97`（1e 的 launcher-name-format 合并之后），merge-base 与之相同。
> 范围：纯文档与工具层——`mir2-rs/tests/parity/whitelist.md`、`tools/hygiene/tool_selftest_gate.py`、
> `docs/real-machine-window-plan-20261025.md`，**Rust 面零改动**（§8.6）。合并前由总监在最终头上全量跑总监门禁，那份是合并依据。
> 派工前提订正两条：①worktree 与分支原本都不存在，按派工命名新建；②「第 81 条注册项」在
> `tools/hygiene/tool_selftest_gate.py` 的 `REGISTRY`，不在 `tools/hygiene/docs_anchor_registry.toml`
> （后者是 `docs_anchor_gate` 的 `[[files]]` 登记表，与「N 项」无关）。

## 1. 判据与结果

| 面 | 判据 | 结果 |
| --- | --- | --- |
| A 白名单锚门 | `python -I mir2-rs/tests/parity/m3/whitelist_anchor_gate.py check` ⇒ `RESULT: ALL PASS`、rc=0；任一条改回旧行号仍红 | **ALL PASS（670 条锚）rc=0**；四条逐一改回旧行号均 rc=1 且只红本条（§2.2） |
| B 汇总行 | 汇总行不再出现「红 0 而 rc=2」；配先红后绿的自测 | 修复前 `TOTAL 81 项：绿 81 / 红 0` + `FAIL DOC_ANCHORS` + rc=2 ⇒ 修复后汇总行带「；**认树锚 FAIL**」；牙12c 先红 70/72 → 后绿 72/72（§3） |
| B 认树锚 | 做成「不随 REGISTRY 条数变化而失效」的形式（总监五条条件，§5.1） | 认树锚绑定认树 tip：登记项增减只进 info；三态 PASS / FAIL / NEED；`--sync-doc-anchors` 回填（§5）；rebase 后按结果树实况重钉 82 / 87（§5.5） |
| 工具门自测 | `tool_selftest_gate.py --selftest` | GREEN: tool_selftest_gate selftest 92/92、rc=0（基线 69/69；既有 R3/R4/R5 牙的断言原样保留）。rebase 后由工具门全量复跑：GREEN: tool_selftest_gate selftest 92/92 |
| 门禁 | 工具门全量 + `--inventory`、五门、`t_reservation_gate check`、Rust 面零改动 | 全绿，逐门 rc 与汇总行见 §8 |

## 2. A：四条锚重钉

### 2.1 新旧行号与「锚仍指同一处代码」的核实

只改行号，条目的语义文字一字未动（字符级 diff 只有四个数字）。四个文件都不在白名单文件头的
高 churn 名单里，按文件头约定用行号锚。

| 条目 | 旧锚 | 新锚 | 声明符号 | 核实 |
| --- | --- | --- | --- | --- |
| D-13 | `chat.rs` 194 | `chat.rs` 198 | `hear_targets_at` | 锚写于 `0e4b733da6b062d53afd99cacf6442bfb85457bc`（2026-10-23），当年 194 行就是 `pub fn hear_targets_at(` 的定义行。现因上方 A43g 测试静态块下推 4 行；函数体后由 M53 探针包一层（扫描体拆到 `hear_targets_at_scan`，头注写明谓词/排序/早退逐字不变）。同一函数、同一签名。 |
| T-47 | `ground.rs` 558 | `ground.rs` 606 | `immediate_frames` | **11-24 那次归位钉错了分支。** 原始锚 `0f9fd0f14810db3b6bce4fbcb593603dc568645e`（2026-11-01）写的 547 行是物品支 `add_item_to_bag_with_sink(` 调用行——条目说的「pick_up 的 RM_WEIGHTCHANGED 通知」正是这个站点（`WeightChanged` 经 `PickUpWeightSink` 进 `notices`）；声明的符号 `immediate_frames.push` 在其下 2 行（今 608）。`81304fade30847dc1558c3f3892d238c05ed394d`（2026-11-24）按净位移把 547 改成 558，落在了**金币支**返回处的同名字段上，而当时真目标已在 595 行。本次钉回原始目标。 |
| T-129 | `enter.rs` 167 | `enter.rs` 181 | `recalc_for_session` | 锚写于 `9b1986173182b0b6b57373b8a362e6051ba8e581`（2026-10-20），当年 167 / 168 行是函数体内的 `cur_hp: a.abil.hp` / `cur_mp: a.abil.mp` 实参行（定义在 155）。之后 IT-17b 把函数改成委托 `recalc_for_session_with_skills`，实参行今在该委托函数里（204–205）；登录路径（1449）仍调 `recalc_for_session`。条目的语义链「死亡改写后的记录 HP 经它的 `cur_hp/cur_mp` 进 52 帧」不变 ⇒ 钉定义行。 |
| T-192 | `merchant.rs` 1530 | `merchant.rs` 1539 | `castle_bound` | `a01600cc300dd89ecabdeceb3fd6dee64315800a`（2026-11-13）归位时 1530 行是 `let castle_bound = st.castle_index.is_some();` 绑定声明行（提交说明写明「与 let 绑定声明行逐字一致」）。之后函数泛型化为 `merchant_run_impl`，这个绑定成了元组解构元素（1539；取值表达式在 1553，守卫使用点在 1631）。沿用「绑定声明行」的口径。 |

### 2.2 证据

证据行若含反引号包裹的「源码路径:行号」，在第一个行号锚处截断并以 … 结尾——这些路径多在
game-svr / world-bevy，散文锚门对高 churn 文件的行号锚判红，卡面里不能原样再写；未截断的原文
在证据文件里。

改前（原基线 `0c00069edb91d050680eb9ea55f81015928eb1d6`，文件 `A-before.txt`）：

```text
RESULT: FAILED
  RED ANCHOR_DRIFT D-13：…
  RED ANCHOR_DRIFT T-47：…
  RED ANCHOR_DRIFT T-129：…
  RED ANCHOR_DRIFT T-192：…
rc=1
```

改后（`A-after.txt`）：

```text
RESULT: ALL PASS（670 条锚：行号锚 ±3 命中声明符号；高 churn 文件无行号锚；仓外件登记 EXTERNAL）
rc=0
```

负例——四条逐一改回旧行号，每条只红本条，最后按 sha256 核对已还原（`A-negative.txt`）：

```text
[D-13] 改回旧行号 => rc=1 RED=1 本条命中=True
    RED ANCHOR_DRIFT D-13：…
[T-47] 改回旧行号 => rc=1 RED=1 本条命中=True
    RED ANCHOR_DRIFT T-47：…
[T-129] 改回旧行号 => rc=1 RED=1 本条命中=True
    RED ANCHOR_DRIFT T-129：…
[T-192] 改回旧行号 => rc=1 RED=1 本条命中=True
    RED ANCHOR_DRIFT T-192：…
RESTORED sha256 match = True (85f3415ffd7f36b4)
```

## 3. B-1：汇总行「红 0」与 rc=2 同屏

**是什么**：工具门全量的汇总行 `TOTAL x 项：绿 a / 红 b / 需人工 c / 跳过 d` 只数注册项；
认树锚检查（`DOC_ANCHORS`）是注册项之外的门级检查，判红时门 rc=2，但不进 `红 b`。

**bug 还是口径**：rc 口径本身没错（门级检查决定 rc 是设计），错在汇总行对两类门级红处理不一致——
未分类（inventory）这类门级红早有「；**未分类 N**」后缀，认树锚没有。成因是 R3
（`299636772ef566d67f6b8bd88a96ad807d0dd7d1`，2026-10-27）接入时只加了独立的 `PASS/FAIL/NEED DOC_ANCHORS …` 行与 rc 分支，
没同步汇总行。计数本身是对的（当时 81 个注册项确实全绿），自相矛盾的是「同一行写着红 0 而 rc=2」。

**修法**：汇总行补同构后缀「；**认树锚 FAIL**」/「；**认树锚 NEED**」（与未分类后缀并列）；
**计数口径不动**——TOTAL/绿/红/需人工/跳过仍只数注册项（牙13b/13c 钉着 `红 0`/`需人工 1`）。

**先红后绿**（牙12c，全合成夹具 + 真 `run()`；修复前 `B-selftest-red.txt`）：

```text
FAIL TSG 牙12c 认树锚判红 ⇒ 门 rc=2 且汇总行带「认树锚 FAIL」（注册项红仍 0）（rc=2 / 'TOTAL 1 项：绿 1 / 红 0 / 需人工 0 / 跳过 0'）
FAIL TSG 牙12c-b 认树锚判不了 ⇒ 门 rc=3 且汇总行带「认树锚 NEED」（rc=3 / 'TOTAL 1 项：绿 1 / 红 0 / 需人工 0 / 跳过 0'）
PASS TSG 牙12c-c 认树锚一致 ⇒ rc=0 且汇总行不带门级后缀（'TOTAL 1 项：绿 1 / 红 0 / 需人工 0 / 跳过 0'）
RED: tool_selftest_gate selftest 70/72
rc=1
```

修复后（`B-selftest-green.txt`）：

```text
PASS TSG 牙12c 认树锚判红 ⇒ 门 rc=2 且汇总行带「认树锚 FAIL」（注册项红仍 0）（rc=2 / 'TOTAL 1 项：绿 1 / 红 0 / 需人工 0 / 跳过 0；**认树锚 FAIL**'）
PASS TSG 牙12c-b 认树锚判不了 ⇒ 门 rc=3 且汇总行带「认树锚 NEED」（rc=3 / 'TOTAL 1 项：绿 1 / 红 0 / 需人工 0 / 跳过 0；**认树锚 NEED**'）
PASS TSG 牙12c-c 认树锚一致 ⇒ rc=0 且汇总行不带门级后缀（'TOTAL 1 项：绿 1 / 红 0 / 需人工 0 / 跳过 0'）
GREEN: tool_selftest_gate selftest 72/72
rc=0
```

变异（`B-mutations.txt`）：

```text
[M2 删 rc 接线（doc_rc 不再决定 rc）] selftest rc=1 FAIL=2 | RED: tool_selftest_gate selftest 70/72
    FAIL TSG 牙12c 认树锚判红 ⇒ 门 rc=2 且汇总行带「认树锚 FAIL」（注册项红仍 0）（rc=0 / 'TOTAL 1 项：绿 1 / 红 0 / 需人工 0 / 跳过 0；**认树锚 FAIL**'）
    FAIL TSG 牙12c-b 认树锚判不了 ⇒ 门 rc=3 且汇总行带「认树锚 NEED」（rc=0 / 'TOTAL 1 项：绿 1 / 红 0 / 需人工 0 / 跳过 0；**认树锚 NEED**'）
[M1 删认树锚后缀（保留 rc 接线）] selftest rc=1 FAIL=2 | RED: tool_selftest_gate selftest 70/72
    FAIL TSG 牙12c 认树锚判红 ⇒ 门 rc=2 且汇总行带「认树锚 FAIL」（注册项红仍 0）（rc=2 / 'TOTAL 1 项：绿 1 / 红 0 / 需人工 0 / 跳过 0'）
    FAIL TSG 牙12c-b 认树锚判不了 ⇒ 门 rc=3 且汇总行带「认树锚 NEED」（rc=3 / 'TOTAL 1 项：绿 1 / 红 0 / 需人工 0 / 跳过 0'）
RESTORED sha256 match = True (094c7b263afd349a)
```

改前全量门的实况（原基线上、两处 B 改动临时还原后实跑，`B-gate-before.txt`）：

```text
FAIL DOC_ANCHORS `N 项` 锚写作 80，实况 len(REGISTRY)=81；清点锚写作 85 = 80 + 5 + 0，实况 86 = 81 + 5 + 0；三元组类排除历史 1 处（行 15）；证据 tip `b5930a210170ec0166623195376b00e295482854` 距 HEAD 3441 个提交（info，不判红）
TOTAL 81 项：绿 81 / 红 0 / 需人工 0 / 跳过 0
rc=2
```

## 4. B-2：认树锚写 80/85 而 REGISTRY 有 81 项——三个查证结果

1. **哪个文档钉了「N 项 = 80 / 85」**：`docs/real-machine-window-plan-20261025.md` 的第 11 行（提示行）、第 15 行（表行）、
   第 59 行（正文）——由工具门的常量 `DOC_ANCHOR_REL` 指定。
2. **哪个提交加了第 81 条注册项**：`365834e9300d5ae9baf66d5331d4a594ae422ebf`（2026-11-18，车道
   card/tick-cost-decomposition）把 `tickprof_parse` 登记进 `tools/hygiene/tool_selftest_gate.py` 的
   `REGISTRY`，经 `7f42f596b44aed6f2a8e16bec91c7bf96909207a`（2026-12-02 的合并）进 master。
3. **是有意不更新，还是注册项有问题**：都不是。注册项没问题（自测绿）；车道提交在自己分支上
   同步过认树锚（当时 70/75，自洽）。**丢数发生在合并**：计划文档的三行在两边都被改过，合并结果
   取了 master 侧整份文档，车道那边的 +1 没了。

| 节点 | 提交 | REGISTRY | 文档活锚 | 自洽 |
| --- | --- | --- | --- | --- |
| 合并基点 | `05b2b0d2a3682680f765fafb4f1c1dc75cca6045` | 69 | 69 / 74 | 是 |
| 车道提交（= 车道头） | `365834e9300d5ae9baf66d5331d4a594ae422ebf` | 70 | 70 / 75 | 是 |
| master 父 | `319e96e595836c27669e8b1e135730b0fa0f67e0` | 80 | 80 / 85 | 是 |
| 合并结果 | `7f42f596b44aed6f2a8e16bec91c7bf96909207a` | **81** | 80 / 85 | **否** |
| 原基线（本卡开工时） | `0c00069edb91d050680eb9ea55f81015928eb1d6` | 81 | 80 / 85 | 否 |
| 1e 的同步提交（合并后 master） | `1fabd0fa14b05d9aa6921c5462c16ee0f1b2c46f` | 82 | 82 / 87 | 是（但历史链从 80/85 直接跳到 82/87，缺 81/86 一级） |

合并结果的计划文档 blob 与 master 父逐字节相同（git blob `be92952cb67b9ef22377fd61ebbc51952987fd91`），注册项却成了 81。
文档第 11 行当时写着「加/删工具时必须同步更新」，所以这是滞后，不是有意保留。工具门在合并结果
树上本应判红（§3 末的改前实况），说明合并结果树没有过工具门。

## 5. B-3：修法——认树锚绑定认树 tip

### 5.1 为什么不只是把数字改对

到原基线为止，该文件沿 first-parent 历史有 43 个版本，`REGISTRY` 条数有过 36 种取值
（44 → 81，§5.4）。每次都要改同三行；并行车道各加一个自测就撞同三行，§4 的丢数就是这么来的。
总监要求做成「不随 REGISTRY 条数变化而失效」的形式，并附五条条件：

| 条件 | 落实 |
| --- | --- |
| (a) tip 必须是仓内存在的提交；取数只做 `git show <tip>:<门文件>` + AST 数 `REGISTRY`，不执行历史代码 | `registry_counts_at`：hex 校验 → `git show` → `registry_counts_in_source`（`ast.parse`，只认顶层字面量赋值）→ 祖先校验。全程不 import 任何历史代码 |
| (b) 三态：一致 ⇒ PASS 并报 info；不一致 ⇒ FAIL；tip 不存在 / 取不到 / **不是 HEAD 的祖先** ⇒ NEED，不许落成 PASS | `check_doc_anchors`：`anchored is None` 一律进 `missing`（rc=2）；末尾另有兜底 `if anchored is None: return 2`。祖先校验 `git merge-base --is-ancestor <tip> HEAD`。info 行 `HEAD 实况 M 项（认树 tip <短 sha> 之后 +k[：`新增名`]）` |
| (c) 三类计数口径不动，R3 原有的 rc 语义牙必须保留且仍绿 | 汇总行计数只数注册项（未动）；R3a–R3j、R4*、R5* 的断言字符串未改，只给合成夹具补了 tip 标记并注入合成 tip 解析器；全部仍绿 |
| (d) `--sync-doc-anchors` 先看清 diff 再写；写入只改三处数字与 tip，不动历史说明行 | 默认只出 diff（rc=1 表示需要回填）；`--write` 才落盘。`rewrite_doc_anchors` 只在「行内第一个历史标记之前」的活区做替换；活锚没有 tip 标记则整份拒改（不猜插入位置） |
| (e) 范围只限窗口计划文档里的 N 类活锚；goal_gate 类锚只登记不动 | 只改 ①② 两类的判定；④ 断言数类仍是 HEAD 实跑口径（§7 登记） |

### 5.2 行为

- **文档格式**：三处活锚各带一个「认树 tip `<hex>`」标记，且必须指同一个 tip。数字仍是实数值
  （认树能力不变），但它是「认树 tip 那棵树」的实况。
- **门**：N 必须 == tip 的 `len(REGISTRY)`；三元组必须 == `(items + out_scope, items, out_scope, 0)`。
  登记项之后加/删**不判红**，只在行尾报 info。与 ⑤ cargo 三元组锚「标注测量 tip、距 HEAD 只报
  info」同一口径。
- **回填**：`python -I -B tools/hygiene/tool_selftest_gate.py --sync-doc-anchors [--tip <sha>] [--write]`。
  认树 tip 取合并目标的提交（稳定祖先）。
- 伪造历史的对账基准改成认树 tip 的实况（tip 判不了时退回 HEAD 实况，伪造照样抓得到）。
- 判与回填共用同一份模块级正则（`_N_GREEN_RE` / `_N_SLASH_RE` / `_TRI_RE`），门认的锚就是回填改的字。

### 5.3 牙与变异

新增牙：R3k（无标记 ⇒ NEED 并点名行号）、R3l（tip 取不到 ⇒ NEED）、R3m（REGISTRY 比 tip 多 1 项
⇒ 仍 PASS，差额进 info）、R3n（三处 tip 不同 ⇒ FAIL）、R3o–R3r（真解析器：临时 git 仓库里的祖先 /
非祖先 / 坏 tip，以及 AST 计数对本文件 == 导入计数）、牙S1–S9（回填：默认不写盘 / 结果逐字节等于
规范形态 / 幂等 / 换 tip 只变标记 / 缺标记拒改 / 判不了不写 / 默认取 HEAD 全 40 位且不写盘 /
锚所在行的历史叙事逐字节不动且其中的同形数字仍被排除）。

自测（rebase 前在最终门代码上，`C-selftest-7.txt`）：

```text
GREEN: tool_selftest_gate selftest 92/92
rc=0
```

变异（每个变异体只跑 `--selftest`，跑完按 sha256 还原；`C-mutations.txt`）：

```text
[MA 祖先校验失效（非祖先也当祖先）] selftest rc=1 红=1 ['R3q'] | RED: tool_selftest_gate selftest 91/92 | 计划文档未被改动=True
[MB 活锚缺 tip 标记不报] selftest rc=1 红=1 ['R3k'] | RED: tool_selftest_gate selftest 91/92 | 计划文档未被改动=True
[MC 退回旧口径：按 HEAD 实况判红] selftest rc=1 红=1 ['R3m'] | RED: tool_selftest_gate selftest 91/92 | 计划文档未被改动=True
[MD 回填不看 --write、默认就写盘] selftest rc=1 红=2 ['TSG 牙S1', 'FAIL TSG 牙S8b 不带 --write ⇒ 只出 diff（rc=1）、文档逐字节未动'] | RED: tool_selftest_gate selftest 90/92 | 计划文档未被改动=True
[ME 回填改到整行（连历史说明一起改）] selftest rc=1 红=2 ['TSG 牙S9', 'TSG 牙S9'] | RED: tool_selftest_gate selftest 90/92 | 计划文档未被改动=True
[MF 三处 tip 不一致不报] selftest rc=1 红=1 ['R3n'] | RED: tool_selftest_gate selftest 91/92 | 计划文档未被改动=True
RESTORED sha256 match = True (a4a87722ec5dcf80) | plan doc unchanged = True
```

### 5.4 两项离线验证

- **AST 计数对全部历史版本成立**：到原基线 `0c00069edb91d050680eb9ea55f81015928eb1d6`，沿 first-parent 历史的每个版本
  逐一比较「AST 计数」与「导入计数」（脚本 `hist_check.py`，输出 `C-hist.txt`）：

```text
file added in: f888793255f417c2012a7adeb28149f00de4fed4 2026-10-25
first-parent versions of tools/hygiene/tool_selftest_gate.py up to 0c00069ed: 43
AST == import for 43 of 43 versions; mismatches: 0
distinct (REGISTRY, OUT_OF_SCOPE) values: 36  (i.e. 35 changes)
oldest -> newest: 44/5 45/5 46/5 47/5 48/5 51/5 52/5 53/5 54/5 55/5 56/5 57/5 58/5 59/5 60/5 61/5 62/5 63/5 64/5 65/5 66/5 67/5 68/5 69/5 70/5 71/5 72/5 73/5 74/5 75/5 76/5 77/5 78/5 79/5 80/5 81/5
first value 44/5 on 2026-10-25 ; last value 81/5 on 2026-12-02
hist_rc=0
```

- **真实 git 历史上的「增减只进 info」**：把认树 tip 指到 `19568189c44c68d177930afd68ab7a2b807c90d0`（2026-11-26，
  上一次同步认树锚的提交，当时 80 项），HEAD 是 81 项（`C-demo.txt`）：

```text
older tip 实况: items=80 out_scope=5 | 
认树 tip = 19568189c（80 项那棵树），HEAD = 0c00069edb
rc = 0
认树锚一致：认树 tip `19568189c` ⇒ 80 项 / 清点 85 = 80 + 5 + 0（N 活 3/共 3、三元组活 2/共 3、断言数活 1/共 1=实跑 87、cargo 活 1/共 1）；三元组类排除历史 1 处（行 15）；证据 tip `b5930a210170ec0166623195376b00e295482854` 距 HEAD 3444 个提交（info，不判红）；HEAD 实况 81 项（认树 tip 19568189c 之后 +1：`tickprof_parse`）；认树 tip `19568189c44c68d177930afd68ab7a2b807c90d0` 距 HEAD 342 个提交（info，不判红）
```

### 5.5 rebase 后按结果树实况重钉

1e 的卡先并（master `6c2f2617b26fd70e66a771146f402e3c2022ae97`，`REGISTRY` 加了 `release_kit`）。计划文档三行在本卡与 master
两侧都改过，rebase 时冲突。按总监裁定解：结构取 tip 绑定形式；历史链做真实的三方合并——保留 1e
的「2026-12-05 起 82/87，含 release_kit」，并接回被合并丢掉的那一级「2026-12-02 起 81/86，含
tickprof_parse」。数字不照抄，由工具从新 master tip 数出来（`D-sync-dry.txt`，默认只出 diff）：

```text
需要回填：认树 tip `6c2f2617b26fd70e66a771146f402e3c2022ae97` ⇒ 82 项 / 清点 87 = 82 + 5 + 0（未写盘：看过下面的 diff 没问题再加 --write）
--- docs/real-machine-window-plan-20261025.md
+++ docs/real-machine-window-plan-20261025.md（回填后）
@@ -11 +11 @@
-> **认树锚（开窗当天照抄）**：下文第 1 行与「开窗当天用它认树」里的工具门数字（**81 项 / 清点 86 = 81 + 5 + 0**，认树 tip `0c00069edb91d050680eb9ea55f81015928eb1d6`）是**故意保留的实数值**——它们是**认树 tip 那棵树**的实况（工具门 `DOC_ANCHORS` 按 tip 复核），用于确认「开的就是预期那棵树」。**加/删工具不必改本文**（工具门只在行尾报 `HEAD 实况 M 项（认树 tip <短 sha> 之后 +k）`）；**开窗前**用 `python -I -B tools/hygiene/tool_selftest_gate.py --sync-doc-anchors --tip <sha> --write` 把数字与 tip 刷到开窗那棵树（先看不带 `--write` 的 diff），不要改成「详见实跑」而失去认树能力。
+> **认树锚（开窗当天照抄）**：下文第 1 行与「开窗当天用它认树」里的工具门数字（**82 项 / 清点 87 = 82 + 5 + 0**，认树 tip `6c2f2617b26fd70e66a771146f402e3c2022ae97`）是**故意保留的实数值**——它们是**认树 tip 那棵树**的实况（工具门 `DOC_ANCHORS` 按 tip 复核），用于确认「开的就是预期那棵树」。**加/删工具不必改本文**（工具门只在行尾报 `HEAD 实况 M 项（认树 tip <短 sha> 之后 +k）`）；**开窗前**用 `python -I -B tools/hygiene/tool_selftest_gate.py --sync-doc-anchors --tip <sha> --write` 把数字与 tip 刷到开窗那棵树（先看不带 `--write` 的 diff），不要改成「详见实跑」而失去认树能力。
@@ -15 +15 @@
-| 1 | 工具门 | `python -I -B tools/hygiene/tool_selftest_gate.py` ⇒ **81 项全绿**（认树 tip `0c00069edb91d050680eb9ea55f81015928eb1d6`）；`--inventory` rc=0（2026-12-05 起 **82/87**，含 `release_kit`；此前 2026-12-02 起 **81/86**，含 `tickprof_parse`；此前 2026-11-26 起 **80/85**，含 `manifest_merge_audit`；此前 2026-11-23 起 **79/84**，含 `zone_frame_order_check`；此前 **78/83**，含 `zone_align_check`；此前 **77/82**，含 `tsv_recompute_legacy`；此前 76/81 含 `perf_tsv_summary`；此前 75/80 含 `n1_stdout_equivalence` 与 `finish_login_move_diff`） | **已绿**（历史：`8b7c9c281` 当时 47/47；`26ba230ea` 起 48 项；2026-10-27 起 **53 项**（含 entryrefs）（含 C7 的 `mir_flow.selftest.ps1` 与 run_batch 的 `run_batch_selftest.py`），`--inventory` **60=55+5+0**；2026-11-01 起 **60 项**（含 merge_without_review_audit），`--inventory` **65=60+5+0**；同日再并入 **wl_status_audit** ⇒ **61 项**，`--inventory` **66=61+5+0**。原始记录：`--inventory` rc=0 清点 52=47+5+0；并用「假未分类工具在场 ⇒ `--selftest` 仍 18/18 绿、`--inventory` rc=2 点名、删掉后 rc=0」独立复验） |
+| 1 | 工具门 | `python -I -B tools/hygiene/tool_selftest_gate.py` ⇒ **82 项全绿**（认树 tip `6c2f2617b26fd70e66a771146f402e3c2022ae97`）；`--inventory` rc=0（2026-12-05 起 **82/87**，含 `release_kit`；此前 2026-12-02 起 **81/86**，含 `tickprof_parse`；此前 2026-11-26 起 **80/85**，含 `manifest_merge_audit`；此前 2026-11-23 起 **79/84**，含 `zone_frame_order_check`；此前 **78/83**，含 `zone_align_check`；此前 **77/82**，含 `tsv_recompute_legacy`；此前 76/81 含 `perf_tsv_summary`；此前 75/80 含 `n1_stdout_equivalence` 与 `finish_login_move_diff`） | **已绿**（历史：`8b7c9c281` 当时 47/47；`26ba230ea` 起 48 项；2026-10-27 起 **53 项**（含 entryrefs）（含 C7 的 `mir_flow.selftest.ps1` 与 run_batch 的 `run_batch_selftest.py`），`--inventory` **60=55+5+0**；2026-11-01 起 **60 项**（含 merge_without_review_audit），`--inventory` **65=60+5+0**；同日再并入 **wl_status_audit** ⇒ **61 项**，`--inventory` **66=61+5+0**。原始记录：`--inventory` rc=0 清点 52=47+5+0；并用「假未分类工具在场 ⇒ `--selftest` 仍 18/18 绿、`--inventory` rc=2 点名、删掉后 rc=0」独立复验） |
@@ -59 +59 @@
-- `python -I -B tools/hygiene/tool_selftest_gate.py` ⇒ **81 项全绿**；`--inventory` ⇒ 清点 **86 = 81 + 5 + 0**（认树 tip `0c00069edb91d050680eb9ea55f81015928eb1d6`；2026-12-05 起 82/87（含 release_kit）；此前 2026-12-02 起 81/86（含 tickprof_parse）；此前 2026-11-26 起 80/85（含 manifest_merge_audit）；此前 2026-11-23 起 79/84（含 zone_frame_order_check）；此前 78/83（含 zone_align_check）；此前 77/82（含 tsv_recompute_legacy）；此前 76/81（含 perf_tsv_summary；此前 75/80 含 n1_stdout_equivalence 与 finish_login_move_diff；同日更早 74/79）；2026-11-20 起 71/76，含 oracle_source_sha；2026-11-17 起 69/74（含 assert_three_way_aligned）；此前 68/73，补齐未登记的 REGISTRY 增量；2026-11-02 起含 stop_rust 与 rng_stream_shape；含 start_stack_wmi；2026-11-01 起，含 merge_without_review_audit 与 wl_status_audit；2026-10-28 起曾为 59/64，含 sign_entry 与 equip_struck_dura_triage；2026-10-27 起曾为 57/62，含 C7 / run_batch / entryrefs / rng_consumer_groups；此前 56/61、52/57、51/56、50/55、48/53、47/52）
+- `python -I -B tools/hygiene/tool_selftest_gate.py` ⇒ **82 项全绿**；`--inventory` ⇒ 清点 **87 = 82 + 5 + 0**（认树 tip `6c2f2617b26fd70e66a771146f402e3c2022ae97`；2026-12-05 起 82/87（含 release_kit）；此前 2026-12-02 起 81/86（含 tickprof_parse）；此前 2026-11-26 起 80/85（含 manifest_merge_audit）；此前 2026-11-23 起 79/84（含 zone_frame_order_check）；此前 78/83（含 zone_align_check）；此前 77/82（含 tsv_recompute_legacy）；此前 76/81（含 perf_tsv_summary；此前 75/80 含 n1_stdout_equivalence 与 finish_login_move_diff；同日更早 74/79）；2026-11-20 起 71/76，含 oracle_source_sha；2026-11-17 起 69/74（含 assert_three_way_aligned）；此前 68/73，补齐未登记的 REGISTRY 增量；2026-11-02 起含 stop_rust 与 rng_stream_shape；含 start_stack_wmi；2026-11-01 起，含 merge_without_review_audit 与 wl_status_audit；2026-10-28 起曾为 59/64，含 sign_entry 与 equip_struck_dura_triage；2026-10-27 起曾为 57/62，含 C7 / run_batch / entryrefs / rng_consumer_groups；此前 56/61、52/57、51/56、50/55、48/53、47/52）
rc=1
```

加 `--write` 落盘（`D-sync-write.txt`），再让门复核（`D-check.txt`）：

```text
已回填：认树 tip `6c2f2617b26fd70e66a771146f402e3c2022ae97` ⇒ 82 项 / 清点 87 = 82 + 5 + 0（docs/real-machine-window-plan-20261025.md）
rc=0
rc = 0
认树锚一致：认树 tip `6c2f2617b` ⇒ 82 项 / 清点 87 = 82 + 5 + 0（N 活 3/共 3、三元组活 2/共 3、断言数活 1/共 1=实跑 87、cargo 活 1/共 1）；三元组类排除历史 1 处（行 15）；证据 tip `b5930a210170ec0166623195376b00e295482854` 距 HEAD 3451 个提交（info，不判红）；HEAD 实况 82 项（认树 tip 6c2f2617b 之后 +0）；认树 tip `6c2f2617b26fd70e66a771146f402e3c2022ae97` 距 HEAD 4 个提交（info，不判红）
```

相对 master 的净差异只有三行：两处 tip 标记、行 11 的维护规则改写、历史链接回 81/86 一级。
（过程留痕：第一次 rebase 时解冲突脚本因断言失败没有写盘，而同一行命令里的 `git add` 与
`rebase --continue` 没被门住，提交了一个带冲突标记的文档；发现后从 ORIG_HEAD 重做，上面的结果是
重做后的。车道当时未推送。）

## 6. 本卡提交（master 之后，按时间顺序）

| 提交 | 内容 |
| --- | --- |
| `1a40726b96613f2d15ac6d9b3697f8dab8e1849d` | docs(whitelist): 四条锚漂移重钉——D-13/T-47/T-129/T-192（卡 anchor-freshness-baseline，作者 openmir2-7d） |
| `c4b808f7b6c6fef1cc52d5d405c933ed3064e1d3` | fix(tools): tool_selftest_gate——汇总行补「认树锚 FAIL/NEED」后缀 + 认树锚绑定认树 tip + --sync-doc-anchors 回填（卡 a… |
| `640c6050d58aebe2612ca76df21e2c6dd32303a3` | docs(window-plan): 认树锚绑定认树 tip——三处活锚 81/86 + 维护规则改写（卡 anchor-freshness-baseline，作者 openmir2-7d） |
| `61f8c0fad50b5ba7aa4d0a28c9abea6aa59e8ac8` | fix(tools): R3o 临时仓库自清理 + 牙S8 移入临时仓库（卡 anchor-freshness-baseline，作者 openmir2-7d） |
| `5d92666a5193ab5e55bf4ecc6d6c22884f7bce65` | docs(window-plan): rebase 后按结果树实况回填认树锚——tip = master 6c2f2617b26fd70e66a771146f402e3c2022ae97、8… |
| （本文件所在提交） | docs(issues)：本卡面（含 §8 的门禁证据） |

## 7. 登记（范围外，不动）

- **goal_gate 断言数类锚有同样的滞后问题**：`**N 条断言 N 通过**` 比的是 `goal_gate selftest`
  的 HEAD 实跑值，每给 goal_gate 加一颗牙，计划文档就要再改一次（总监裁定 e：本卡只登记）。
- **T-47 的 11-24 归位钉错了分支**（§2.1）：当时门是绿的（558 ±3 行里有同名字段），所以没被发现。
  行号锚只核「±3 行内出现声明的符号」，同名符号多处出现时挡不住这种错位。
- **工具门自测每次都在 `%TEMP%` 留下 `tsg-*` 临时目录且不清理**：既有行为，不在本卡范围
  （此刻 `E:\UserTemp` 里有 256 个 `tsg-docanchor-*`）。本卡新增的 R3o 牙会建临时 git 仓库，
  已自建自清（Windows 下 git 对象是只读文件，要先去只读位再删）。
- **本卡的残留物**（未删，等总监裁定）：证据目录 `E:/UserTemp/s6-7d-anchor/`（`A-*`/`B-*`/`C-*`/`D-*`
  证据、补丁脚本、提交信息、`build_card.py`、`hist_check.py`、`resolve_plan.py`、`mut.py`，保留到合并）；
  自清理修好之前的运行留下的 20 个 `tsg-tiprepo-*` 与 2 个 `tsg-demo-*` 临时目录。

## 8. 门禁证据（rebase 后的头上）

全部在车道头（merge-base = `6c2f2617b26fd70e66a771146f402e3c2022ae97`）上实跑。cargo 四门用
`CARGO_TARGET_DIR=E:/UserTemp/ntf-merge-gates-target`、`-j 4`；测试带 `--no-fail-fast`（只为一次看全，
rc 口径不变）。

### 8.1 工具门全量

```text
PASS DOC_ANCHORS 认树锚一致：认树 tip `6c2f2617b` ⇒ 82 项 / 清点 87 = 82 + 5 + 0（N 活 3/共 3、三元组活 2/共 3、断言数活 1/共 1=实跑 87、cargo 活 1/共 1）；三元组类排除历史 1 处（行 15）；证据 tip `b5930a210170ec0166623195376b00e295482854` 距 HEAD 3452 个提交（info，不判红）；HEAD 实况 82 项（认树 tip 6c2f2617b 之后 +0）；认树 tip `6c2f2617b26fd70e66a771146f402e3c2022ae97` 距 HEAD 5 个提交（info，不判红）
TOTAL 82 项：绿 82 / 红 0 / 需人工 0 / 跳过 0
rc=0
```

逐项计数：PASS 83（82 个注册项 + 1 行 DOC_ANCHORS）/ FAIL 0 / NEED 0 / SKIP 0。

### 8.2 `--inventory`、白名单锚门、预约门

```text
清点：87 个带 selftest 的工具；门禁内 82；已分类出域 5；未分类 0
rc=0
```

```text
RESULT: ALL PASS（670 条锚：行号锚 ±3 命中声明符号；高 churn 文件无行号锚；仓外件登记 EXTERNAL）
rc=0
```

```text
T_RESERVATION_GATE table=E:\Users\gxh\Documents\GitHub\OpenMir2\.worktrees\anchor-freshness\mir2-rs\tests\parity\T-RESERVATIONS.md
T_RESERVATION_GATE GREEN（①-⑤ 与 ⓪ 全过：预约表 299 行 / whitelist 299 号）
rc=0
```

### 8.3 cargo fmt

`cargo fmt --all -- --check`：无输出，rc=0。

### 8.4 clippy、test、msgcodegen

```text
cargo clippy -j 4 --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 32.75s
rc=0
```

`cargo test -j 4 --workspace --no-fail-fast`：165 个测试二进制，合计 passed 5024 / failed 0 / ignored 376，rc=0。
失败的测试：无

```text
msgcodegen --check OK: 604 条常量（Messages.cs 594 条 + Grobal2 白名单 10 条）与 C# 源一致。
rc=0
```

### 8.5 散文锚门

`python -I -B tools/hygiene/docs_anchor_gate.py --prose --base walgit/master`：prose-anchor gate：检查 0 / 悬空 0 / 越界 0（新增行里没有任何 path:line 锚；仅反引号内 .rs/.cs，检查 0 ≠ 全部锚干净） RESULT: GREEN

### 8.6 Rust 面零改动

```
git diff --name-only walgit/master HEAD -- '*.rs' Cargo.toml Cargo.lock mir2-rs/Cargo.lock build.rs .cargo
```
输出为空（0 行）。
