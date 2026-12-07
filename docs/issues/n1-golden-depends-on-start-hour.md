# N=1 golden 结论依赖开局小时：本地 4/15 点必然缺「世界时钟 Bright ⇒ SM_DAYCHANGING」行

> 卡 `n1-golden-depends-on-start-hour`（walgit 线程同 id）。判据：`tools/hygiene/n1_stdout_equivalence.ps1`。
> 相关：`docs/issues/n1-stdout-equivalence-procedure.md`（§1c 为本卡新章）、
> 后继卡 `n1-golden-time-seam`（任意小时可比，见 `docs/issues/n1-golden-time-seam.md`）。

## 1. 问题

`enter::game_time_from_hour` 的桶映射把**本地 4 点、15 点**映射到桶 0，其余小时落 1/2/3。
N=1 golden 固定包含一行：

```
[INF] 世界时钟变化：Bright=<n> ⇒ 向 N 个在线玩家各发一条 SM_DAYCHANGING(46)
```

该行只在「世界初值 0 → 首个桶值 ≠ 0」时打。于是：

| 开局本地小时 | 桶 | 该行 | N=1 结论 |
| --- | --- | --- | --- |
| 4 或 15 | 0 | **必然缺失**（0→0 无变化） | 两侧可比 ⇒ 仍可能 GREEN，但 **golden 已不是同一行集合** |
| 其它 | 1/2/3 | 存在 | 可比 |

判定按小时漂移 ⇒ 同一对二进制在 15:59 与 16:01 跑出不同判据面；把它当 `{4,15}` 直接「排除」而不报，
等于用「无结论」冒充通过。

## 2. 裁决（项目总监，2026-12-07）

**③ 立即落地**：判据里把这两个小时显式写成「命中的是哪条判据」——即上面的
「世界时钟变化：Bright=<n> ⇒ … SM_DAYCHANGING(46)」行——脚本在该窗口**直接报
`NOT_COMPARABLE`（非结论级 / rc=2），不静默跳过**；N=1 golden 结论必须带小时戳。

**① 留给后继卡**：测试缝固定 `game_time` 小时、默认关、行为中性、判据在任意小时可比
（卡面见 `n1-golden-time-seam`）。

## 3. 实现

- 纯函数 `Test-N1GoldenComparable -Hour <h>`：桶 ≠ 0 才可比。
- 报告层 `Get-N1ReportedVerdict -Verdict -Hour`：`GREEN / RED / EMPTY_BOTH` 在不可比窗口一律降为
  `NOT_COMPARABLE`；`UNDECIDABLE`（产物缺失 / 解析 0 行）保持原判——环境问题换小时也修不了。
- 判据文案常量 `$script:N1HourGateCriterion` 写死命中的判据行；`NOT_COMPARABLE` 输出引用它。
- 所有结论行带 `hour=<HH> bucket=<B>` 戳；`summary.json.result` 同步写 `NOT_COMPARABLE`。
- 顺序：`UNDECIDABLE` 优先，其次 `NOT_COMPARABLE`，再 `EMPTY_BOTH / GREEN / RED`。
- **失败门修正**：`Invoke-Selftest` 的失败门原在断言中段（⑦段桶断言之后才失败也不改 rc）；
  已移到全部断言之后。副作用证据：变异 M4（把失败门挪回中段）注入失败仍得 `SELFTEST_OK` + rc=0。
- 文档：`docs/issues/n1-stdout-equivalence-procedure.md` 新增 §1c，§2 补自测失败语义。

## 4. 牙（在交付 head 上跑；单文件脚本，原位变异后按备份还原）

| # | 变异 | 期望 | 实测 |
| --- | --- | --- | --- |
| M1 | 删 `Get-N1ReportedVerdict` 里 `NOT_COMPARABLE` 降级行 | 3 条 report 断言红 | `SELFTEST_FAILED count=3`，rc=1 |
| M2 | `Test-N1GoldenComparable` 恒 `$true` | 窗口 2 + 报告 3 共 5 条红 | `SELFTEST_FAILED count=5`，rc=1 |
| M3 | 判据文案去掉 `(46)` | 1 条文案断言红 | `SELFTEST_FAILED count=1`，rc=1 |
| M4 | 失败门挪回中段 + 在其后注入 `$false` | 期望 rc=1（若失败门仍在末段） | **rc=0 + `SELFTEST_OK`**（证明修正前门是哑的；还原后为 rc=1） |

还原后 sha256 与变异前逐字节一致（`1c6abed6…c18880`）。

## 5. 门

- `powershell -File tools/hygiene/n1_stdout_equivalence.ps1 -Selftest` ⇒ `SELFTEST_OK`，rc=0（67 条断言）。
- `python -I -B tools/hygiene/tool_selftest_gate.py`（工具自测门，`n1_stdout_equivalence` 已登记）。
- 散文锚门：`python -I -B tools/hygiene/docs_anchor_gate.py --prose --base walgit/master`。

## 6. 未跑 / 出域

- 真机 N=1 对拍（需两棵树的 game-svr + conf + 独占端口窗口）未跑；本卡只改判据层与自测，
  行为侧零改动。
- 任意小时可比（测试缝）不在本卡；见 `n1-golden-time-seam`。
