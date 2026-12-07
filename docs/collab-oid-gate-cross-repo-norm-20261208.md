# oid_gate 跨仓引用规范（2026-12-08）

> 卡：`oid_gate-cross-repo-refs`（tier L）。裁定：总监 2026-12-08（经 opc-b9 转达）。
> 工具：`tools/collab/oid_gate.py`；baseline：`tools/collab/oid_gate_baseline.json`。

## 1. 规范（立即生效）

- 跨仓提交 sha **不得写进 commit 位置字段**：`entry.refs.base` / `entry.refs.head`、
  `body.base` / `body.head` / `body.oid` / `body.merged`（裸字段；空串/`false` 按「未合并」跳过，
  不判红，见 `EMPTY_IS_OK`）/ `body.merged.head` / `body.reviewed_head` / `body.merge_oid`。
- 需要引用跨仓提交时，写**文本字段**：`body.cross_repo_refs`（推荐）、`note`、`comment`，
  并注明仓名（如 `walgit:<sha>`，或文字写明「walgit 源仓」）。
- 字段**缺席**不判红；**声称带 oid 却空串**仍判红（空不等于短）。
- 理由：gate 对位置字段里的 7–40 位 hex 一律做对象解析；跨仓值在本仓对象库必然解析不到，
  且与「手补长号」的伪造 oid 无法区分。

## 2. 诊断提示

`check` 判「解析不到」时，若同一值也出现在本条目的**文本字段**，红字会附
「疑似跨仓引用」提示（含文本字段路径）。该提示**只改措辞、不改 rc/判定、不动 baseline**；
selftest 有正/负两臂（`B 臂①/②`）钉住「有同值才有提示」。

## 3. 存量与豁免

- 历史条目是签名事实，**不回写**；跨仓值按 baseline **逐条**登记（键含 `entry_oid`，非通配，
  同值不同条目须分别登记）。
- 当前已登记跨仓豁免共 **7 条**（`696363c2f` 的 base/head 两处、本线程 `f413a1466`/`b11535aaa`/
  `d63989d70` 的另五处），**全部指向同一个外部仓**：walgit 源仓
  （`E:/Users/gxh/Documents/GitHub/walgit`）。
- 历史条目不回改；新条目按第 1 节规范写。

## 4. 设计选项：gate 显式 foreign-repo 解析（本卡不实现）

- 形态：条目写 `walgit:<sha>`，仓库映射（如 `oid_gate_repos.json`）指向本地路径；gate 命中前缀后
  在对应仓执行 `git cat-file ^{commit}`，解析到则放行（仍不许通配）；未配置的仓前缀一律判红。
- **触发条件（事实化，2026-12-08 订正）**：**不同外部仓 ≥ 2**，或**跨仓豁免条目 > 10** 时另开实现卡。
- 当前事实：7 条豁免、1 个外部仓（walgit）⇒ **未触发**。早期口径「跨仓豁免增至 5 条（现 1 条）」
  是假设写早了，且按条数计会把同一类、同一仓的引用重复计入；以本节写法为准。
- 实现卡（若触发）预置牙：伪 sha 红、未配置仓红、通配禁用。
