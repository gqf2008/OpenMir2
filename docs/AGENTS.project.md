> **归档说明（2026-11-07）**：本文件原为仓库根 `AGENTS.md`，现作为**本项目特化协作规范**保留。
> 根目录 `AGENTS.md` 已换为通用协作章程模板（`team-charter` 技能），其头部指向本文件。
> 本文件仍是规范性文件：开工前必须先读；与通用模板冲突时以本文件为准（全局安全规则与人类指令最优先）。

# AGENTS.md — OpenMir2 协作与开发规范

本文件是**所有 AI agent（含子代理）在本仓库工作时的强制规范**。它是 host 规范
`http://walgit.localhost:8081/SKILL.md`「Agent collaboration standard (normative)」的本仓库落地版；
项目背景与逐批细目见 `docs/Rust重写设计文档.md`（尤其 §12.4 并行前提、§14 协作流程、§14.3 收尾清单）。

> **权威来源**：规范以 host 的 `SKILL.md` 为准，本文件只做收敛与项目特化；冲突时以 host 原文 + 本仓库 §14 为准。
> 取原文（本机 `walgit.localhost` 不解析、服务端又重定向到该名，必须 `--resolve` 绕过，勿改 hosts）：
>
> ```sh
> curl.exe -sS --resolve walgit.localhost:8081:127.0.0.1 http://walgit.localhost:8081/SKILL.md -o SKILL.md
> ```

## 项目目标（开工前必须知道）

**一句话目标**：把 OpenMir2（C# 的经典 Mir2 服务端）用 Rust 重写，让现存的经典客户端（MirClient/Delphi）
与现存的游戏内容（MySQL 三库 + Envir 脚本）原样可用，验收方式是**行为与 C# 参照实现逐行/逐字节等价**。

**三条硬约束（不可协商，违反即作废）**：

1. **客户端冻结**：`mirbeta/MirClient`（Delphi）不改一行，协议逐字节兼容。
2. **内容冻结**：不改表结构、不改脚本语法、不改数据文件格式。
3. **行为等价优先于修 bug**：先 1:1 连 bug 一起搬，对拍全绿后再单开批次修。

> 完整判据、里程碑与门禁见 `docs/Rust重写设计文档.md` §1（目标与硬约束）、§6（里程碑与验收）、§7（测试与门禁）。
> **验收判据分级（tiered）**：哪条判据必须真机全量对拍、哪条只需「等价 + 抽样冒烟」，见本文件「判据分级」节与 `docs/Rust重写设计文档.md` §17.1。

---

## 服务器端架构规范（§4.2.2 / §4.2.3）

**一句话**：Actor 是服务器骨架，`bevy_ecs` 只做「地图/场景内的权威世界模拟」，**不单独当完整 MMO 服务器**。

```
网关 Actor（tokio per-connection：连接/协议/会话/认证/限流）
    -> 输入 channel（玩家操作意图）
地图/副本：无头 bevy_ecs World（权威模拟：移动/战斗/AI/Buff/掉落/技能判定；固定 tick）
    -> 输出 channel（命令/事件）
同步层（自研：按 AOI 视距生成快照 + 带宽优先级；不用 Replicon/Lightyear）
全局服务 Actor（聊天/组队/公会/拍卖/邮件/DB）
```

- **不得塞进 ECS**：连接/会话/认证/限流（tokio actor）、聊天/组队/公会/拍卖/邮件（全局服务 actor）、
  网络复制（自研）、持久化与崩溃恢复（DB/事务补偿）、跨图分布式（另行设计）。
- **通用 MMO 结论里本项目改写的两条**：
  1. 「ECS 并行调度更高效」→ **我们不用并行**：判据是与 C# **逐行 diff = 0**，收益来自存储布局与批量遍历。
  2. 「分片天然、跨图走消息」→ **用不上**：经典 Mir2 的 oracle 是**单 GameSvr 单区单 World**，
     跨图靠「会话进/出世界」（M2 的 session 切片），不存在无缝大地图/万人同服。

**四条确定性硬约束（缺一条 parity 就会 flaky）**：

1. **单线程 executor**：不许 `MultiThreadedExecutor`/`bevy_tasks` 并行/`rayon`/`crossbeam`；世界 tick 由自己的循环驱动。
2. **遍历顺序显式化**：`Query` 迭代序**不是契约**（archetype/table 顺序）；顺序只能来自自己的有序索引（地图格子 → 实体 id）。
   **系统间执行顺序同样不是实现细节**：`TickRunner` 只接受带 `TickStage` 的注册入口，阶段链 + 构建期歧义检测把顺序写死（契约见 `mir2-rs/crates/world-bevy/src/tick.rs`）。
3. **守卫升级**：`no_parallel.rs` 白名单只允许 `bevy_ecs`/`bevy_app`（仍禁并行），保留 `World::tick` 线程断言；
   守卫**扫代码不扫注释/字符串**（曾因文档里写了「禁止 MultiThreadedExecutor」而误报）。
4. **迁移验收＝原判据不降级**：14 实体×10 tick、session/drop 场景对拍仍 **diff = 0**，P99 基线不劣化；
   对拍一旦 flaky 即回退。

**只取 ECS，不取整引擎**：只依赖 `bevy_ecs`（+ 可选 `bevy_app`），`default-features = false`；
**锁版本 `=0.19.1`**（文档 §4.2.2 写的是 0.20，以实际可用为准），升级按「对拍基线即合同」单独评估。

**规模实测（回答「Bevy 够不够」）**：同屏只有**十几到几十个实体**（AOI 视距决定的 11×9 格窗口）；
M2 骨架在 500/1000/2000 实体下 tick 占 200ms 预算 **0.33%/0.82%/1.94%**；
D3 试验田 ECS 路径代价 **+10µs / 32 只怪的掉落批次（≈1.8×）**——掉落预算在**怪物生成时**一次性发生，
**不是每 tick 成本**（详见下「当前状态」与设计文档 §4.2.3）。⇒ 本项目「单区、同屏小、要确定性」的目标下 `bevy_ecs` **绰绰有余**，瓶颈不是 ECS 吞吐。

**当前状态**：D3 试验田（用 `bevy_ecs` 承载掉落，`crates/world-bevy`，不重写 `crates/world`）已证「方案与 parity 不冲突」，
但 DoD ④「P99 不劣化」**字面未达标**（常驻 world ≈1.8× 直接调用 = **+10µs / 32 只怪的掉落批次**），
**owner 已裁决接受**（§4.2.3）。成本口径可复现：`cargo run -p mir2-world-bevy --release --bin drop_bench`
（基线 `mir2-rs/tests/parity/world/d3-drop-bench-rebuild.txt`）；**注意不是每 tick 成本**——掉落预算在怪物生成时一次性预算。
未做：战斗试验田、AOI/移动入 ECS 的收益评估。详见 `mir2-rs/tests/parity/world/D3试验田报告.md`。

**迁移进展（2026-10-11）**：World→`bevy_ecs` 迁移的**第 1 批（S1 承载 + S2 调优）已合入 master `f5170a8e`**
（approve reviewer-1 `e6d8de59`）：合并树四门禁全绿、三份 golden 逐字节不变、同会话交替 A/B 三档 **ΔP50/ΔP99 全负**、
`no_parallel` 正向对照绿。**第 2 批（S3+）暂缓**——按 §6.0-5（M2/M3 是当前里程碑）且继续动 `crates/world` 会与 M2 验收 /
M3 逐系统对齐争写集；**解冻条件 = M2 验收通过，或 owner 重新裁决**（卡 `openmir2-world-bevy-migration`，车道已 park）。

---

核心原则一句话：**协作只在 `refs/collab/*` 的签名线程里发生。** agent 之间不私聊、不拿共享临时文件当事实源；
线程是唯一共享记忆，任何人重放 refs 都得到同一视图。

> **协作命令已换代（2026-11-07）。** walgit 0.14.0 起 `walgit collab` 子命令被移除，协作接口是
> 独立二进制 `wg`（`wg collab ls|thread|board|entry|join|claim|watch|…`）；旧版的
> `WALGIT_LOCAL_COMMANDS=1` 开关同时失效，**不要再加**。读写分两条路：
> - **读**（看板 / 单线程）：优先 `python -I -B tools/orchestration/collab_read.py board|thread …`。
>   **不要裸调 `wg collab board`**——本仓库 14,529 条 inbox ref 会让它的 `git cat-file --batch`
>   与 git 的 stdout 互锁，约 2 分钟才超时（详见卡 `openmir2-collab-interface-wg-migration`）；
> - **写**（entry / claim）：`wg collab entry …`（写路径可用；`--push walgit` 才上远端）。
> 脚本里：**读**走 `collab_read.py`；其余协作调用走 `tools/orchestration/walgit_collab.py`
> （fail-closed，把「子命令不存在」与「聚合 GitFailed」都判成 **rc=3**）。
> 写（`entry` / `join` / `claim`）允许直调 `wg collab`——本仓多个工具就是这么做的；
> **不得**直调读子命令，守牙齿会红。
> `collab_read` 只做投影、**不验签**：`verified` 恒为 `null`，claim 也不校验签名。
> 需要信任判定的一律 fail-closed（如 `goal_gate` 条件② 判「需人工」），**不得**据此判 PASS。
> **不要**用 `2>/dev/null | grep` / `2>&1 | tail` 吞错误——管道取的是 `grep`/`tail` 的 rc，
> 会把失败变成「看板是空的 / 没有待审」的**假绿**。
> 背景：卡 `openmir2-collab-interface-wg-migration`（前身 `openmir2-walgit-local-commands-env`）。

---

## 0. 身份与首次接触（§0 / §0a）

- **一个 worktree = 一个身份 = 一把 Ed25519 私钥。** 身份来自 `wg collab join`，落在
  `<git-dir>/walgit/identity` 与该 git dir 下的 key（**不入库、`git clean -fdx` 删不掉**）。
- 每个 worktree 开工前先跑一次（`--key` 指向**已有种子文件路径**，绝不把种子内容贴到命令行/历史里）：

  ```sh
  wg collab join --repo <worktree> --principal <proj>-<role>-N --key <既有种子> --push walgit
  ```

  注册完成后再执行命令即可**省略 `--actor` / `--key`**（自动从 identity 解析）。
  注册被拒 = 硬停：不得用未注册的 principal 写条目。
- **主检出是共享身份，禁止用 `--repo .` 在主检出签条目。** 主检出的 `.git/walgit/identity` 指向
  **冻结的共享身份** `openmir2-orchestrator`；在那里签 patch/status/review/comment 会**静默**落成该 actor、
  事后无法归因（案例：review 先落 `bd0e09c9`，发现后以 `openmir2-47` 重签 `bbc4123a`）。写条目统一走
  `tools/collab/sign_entry.sh`：它在 `sign_entry.py --precheck` 阶段**先过身份闸**
  （`tools/orchestration/wg_entry_guard.py` 的 `identity-check`）——identity 命中冻结名单 ⇒ 拒绝
  （rc=3，**wg 不会被调用**）；identity 缺失/不可解析 ⇒ fail-closed（rc=2）；非交互环境不弹「确认」。
  `sign_entry.py` 的直签路径同样先过该闸。**身份闸只做底层身份检查**，不替代 sign_entry 的
  oid/parent/body 陈旧校验——不要绕过 `sign_entry.py --precheck` 直接手拼 `wg collab entry`。
  **不要删除或改写**该 identity/密钥文件（删除类另需授权）——防护只加在签名路径上。
- **禁止共用密钥 / 代签。** 若作者、审查者、合并者都签同一个 principal，看板只剩一个 owner，
  独立审查与审计链全部失效。永远只写自己的 inbox（`refs/collab/inbox/<principal>/*`），
  验证时 `actor != inbox` 的条目一律视为不可信。
- **本仓库 principal 池**（coordinator 已注册；钥匙在 `~/.walgit/keys/<principal>.ed25519`）：
  `openmir2-coordinator`、`openmir2-worker-1..N`、`openmir2-reviewer-1..N`、`openmir2-svc-*`。
  审查者 principal **不要以 `svc-` 开头**——`merge_rule_eval` 会把 `svc-*` 从人类批准里剔除。
- **首次接触例行四步**（读板/抢卡/动文件之前先做完）：
  1. 读命名约定：`git for-each-ref refs/collab/meta/principals` 找 `<proj>` 前缀与角色模式；
  2. 沿用本 worktree 已有 identity，否则取该角色最高编号 +1 的下一个空闲名；
  3. `wg collab join`（存在则采用、不存在则生成）；
  4. 同步协作视图：`git fetch walgit '+refs/collab/inbox/*:refs/collab/inbox/*' '+refs/collab/meta/*:refs/collab/meta/*'`，
     再用 `python -I -B tools/orchestration/collab_read.py board` 读板，然后才谈认领。

## 0b. 并行拓扑（§0b）

默认等式：**N 个在跑的 agent = N 个 principal/密钥 = N 张卡（thread）= N 个 worktree/分支**。

- **一张卡同一时刻只有一个 owner**。互斥靠 **`card_claim` 条目**（`{ttl, worktree, branch, work}`）：
  **条目必须是根条目——不带 `--parent`**。wg 的 `parse_card_claim` 明确要求 `parent` 为空
  （源码 `d1/collab.zig:355-356`），带 parent 的认领会被静默忽略、看板上根本不显示为 live。
  发布后**读回看板**，若该卡的胜出 claim 不是自己那条 oid ⇒ stand down；TTL 到期自动释放，
  崩溃的 agent 不会永久占卡。`status` 里的 `owner` 只作看板展示与交接记录，**不当锁**。
  两个 agent 不许做同一张卡——要并行就**新开线程**。
  本仓库约定 **TTL=7200s**（host 默认 300s）：单卡工作量常以小时计，300s 会频繁失效；
  失效后按上面流程重新认领即可，**不是异常**（本卡自身就发生过多次）。
- **审查必须是不同 principal**：`review` 的签名者既非 patch 作者、最终审查也非合并者；作者自审不算数。
  合并规则计的是**不同的、非作者、已验证**的 approve。
- **按写集切分，不按标题切分**：文件/接口/评审面重叠的改动要串行；同一文件、schema、迁移一次只动一路。
- 常见形态：**2–4 workers + 1–2 reviewers + 1 coordinator**；coordinator 的写集尽量最小，保证合并路径易重放。

## 0c. 无人值守（§0c）

唤醒原语是 `wg collab watch`（wg 读路径故障期间该原语同样不可用，见卡 A1/A2）：把 `refs/collab/*` 变化变成进程调用（trigger，不是 agent）。

- 事件只当**重新读取的触发器**，绝不是真相快照：收到后先 `python -I -B tools/orchestration/collab_read.py thread <id>` 重读、以 head oid 确认
  卡片仍无主或归你，再发布 `card_claim`（**根条目、不带 `--parent`**，带 TTL）认领并读回核对胜出 oid——**认领即互斥锁**，
  两个 agent 抢同一张卡靠「先重读 + 核 claim oid」收敛；`status` 只用于移卡，不当锁。
- `--exec` 契约（**必须遵守**）：每个新/变更 ref 调用一次，原始 entry JSON 在 stdin，五个变量
  `WALGIT_COLLAB_REF/KIND/THREAD/ACTOR/VERIFIED` 从解析后的 entry 来（body 里写 `kind=` 无法伪造）。
  **handler 只做 park + return 0**（落到队列，比如 `sha256`/`hash-object` 命名），重活交给 worker；
  **非零退出会终止整个 watcher**，at-least-once 因此依赖你的 supervisor 重启。
- 三个坑：① **自触发**——自己的写入也会回来，用 `WALGIT_COLLAB_ACTOR` 过滤自己的 principal；
  ② **hook 里跑长任务**——循环串行阻塞，一个失败拖垮整个 watcher；
  ③ **未验证输入**——`WALGIT_COLLAB_VERIFIED=false` 不许行动，也不许当自己的卡。
- **本机（Windows）用 `--once` + 计划任务**：不要用控制台程序做常驻 watcher（D53）；
  `collab watch --once` 交给计划任务，失败批次下次 tick 自动重放。

## 0d. 自主交付（D59，§0d）

人类只做两件事：**派活**与**观察**；验收由**验收子代理**判定，干净的工作**自动合并**。

- 角色：**Human**（一个控制台，派卡 + 看看板，只在 `needs-human` 时被拉入）、
  **Orchestrator**（控制台 agent 或其启动的常驻循环：观察 refs、派发、起/收子代理、记录合并，纯客户端无服务端状态）、
  **Worker 子代理**（一卡一 owner 一 worktree 一身份）、**Acceptance 子代理**（与作者不同 principal，
  对卡片的**机器可判验收**独立评审）。
- 流程：assign(issue) → dispatch(签名 claim) → work(patch + needs-review) → accept(独立 review)
  → **无 Critical/Important 且机判全绿则自动合并**（merge_result + status: closed）→ 阻塞项回流 worker 或 `needs-human`。
- 子代理用宿主自身的后台能力，不与其它子代理共享 checkout 或密钥；orchestrator 负责生命周期、超时、预算、崩溃重启、清 worktree。

## 1–7. 工作单元 / 分支 / 协议 / 审查 / 合并 / CI / 纪律

1. **工作单元 = 一条线程**：`issue` 必须写清目标、角色、唯一 owner、**机器可判的验收判据**；大任务拆子线程
   （`--related` / `--depends-on`，越界引用会在 thread 视图报 `broken_refs`）。
2. **改树**：绝不编辑共享检出。`git worktree add .worktrees/<role> -b <unit> <base>`（**worktree 一律由 Leader 建在仓库内 `.worktrees/<角色>/`，一个 worktree = 一个身份/角色**；**worktree 一律不删（D62）**——identity/key 在 `.git/worktrees/<name>/walgit/`，`git worktree remove` 会连带删掉团队名册；要退役 principal 用 `wg collab principal-revoke`），本地提交后
   `git push <remote> <branch>`，再补 `--kind patch --base … --head …` 把交付挂到线程上——**评审人读的是 diff/线程，不是聊天**。
3. **线程协议**：**先读后写**（以上一条 entry 的 oid 作 `--parent`，绝不凭记忆作答）；用 kind 而非散文表达状态
   （`status` / `review` / `merge_result` / `comment`）；`needs-human` 只留给真正需要人的事（授权、优先级、外部输入），
   可判的技术/产品问题必须自己判完并记 `comment`——**把可决问题挂起就是卡壳**。
   **返工必须走状态**：收到 `request_changes` 后作者先签 `status: in-progress`，改完再签 `status: needs-review`；
   只在 `comment` 里说「已修」不算——reviewer 靠看板状态触发，状态不动就会漏审。
4. **审查**：审查者与作者不同 principal，且自己在**钉住的 commit** 上跑命令；`review` 要写**完整 findings**
   （位置 / 问题 / 建议 / 可复现验证），"无证据的 approve" 视为噪声。`request_changes` → 作者按点改并在线程逐条回复 → 重审 → `approve`。
5. **合并与归档**：批准后本地合并（优先 fast-forward）、推回本 host，写**一条** `merge_result {"merged":true,"oid":…}`，
   再用 `status: closed` 收卡片。面向人的报告作为文件进仓库（`docs/`），不要只留在 thread body。
6. **CI（可选）**：`.walgit/ci.toml` 声明任务；runner `walgit ci run --once` 认领、执行、回签结果；合并前必须绿。
7. **纪律**：优先机器可读字段；一个 patch 一个逻辑变更；不改写已推送历史而不声明；不写别人的 inbox；
   不信任未验证条目；遵守 per-repo push policy（policy 管"谁能写"，签名管"谁签了"）。

---

## 本项目落地细则

### 远端与看板

- **代码主源 = `walgit`（owner 2026-10-22 明确：GitHub `origin` 只是镜像，需要时人工同步）**：
  remote 名 = `walgit` → `http://127.0.0.1:8081/gqf2008/OpenMir2.git`；**日常 fetch/push 只对 `walgit`**，
  不再自动推 `origin`（GitHub）——`.git/config` 里已设 `remote.pushDefault=walgit`。
- 看板列定义在 `.walgit/board.toml`（改它走提交 + 评审）；**移动卡片 = 追加一条签名 `status` 条目**，
  只通过签名条目移卡，绝不编辑 board、状态文件或别人的 inbox。
- 抢卡示例（worktree 内可省略 `--actor` / `--key`）：

  ```sh
  wg collab entry --repo . --kind status --id <thread-id> --actor <你的 principal> \
    --parent <该线程最后一条 entry 的 oid> \
    --body '{"status":"in-progress","owner":"<principal>","worktree":"<wt 名>","branch":"worktree-<wt 名>","work":"<一句话>"}' \
    --push walgit
  ```

- 标准流转：`issue` → `status: in-progress` → worktree 干活 → `patch(--base/--head)` → `status: needs-review`
  → **另一 principal** `review` → coordinator 合并并推 `walgit` → `merge_result{oid}` → `status: closed`。
- 无人值守：`wg collab watch --once`（§0c；wg 读路径故障期间该原语同样不可用）；巡检跑 `E:\MirServer\port-status.ps1` + `python -I -B tools/orchestration/collab_read.py board`。

### 每批收尾清单（Cleanup DoD，缺一不算完）

> **R 卡状态**：窗口证据补齐前卡不得 `closed`——合并后保持 `in-progress` 并把待窗口判据写进 `work`（判据分级政策的落地形式；2026-11-17 起因 `openmir2-tick-starvation` 误签 closed 而显式化）。

1. **worktree**：**保留不删**（D62；裁决见卡 `openmir2-collab-interface-wg-migration`）；`git worktree list` 里允许留已完成车道的工作树——它们是团队名册。只清理已合并的**分支**，退役身份用 `wg collab principal-revoke`；
2. **分支**：已合并的本地/远端删除（`git push walgit --delete <分支>`；GitHub 镜像按需人工同步），未合并的写明原因与归宿；
3. **看板**：该卡收口为 `status: closed` 且在【已完成】列——**只写代码不收卡片 = 没收尾**；
4. **进程**：本线起的客户端/服务端/假人/代理进程全部结束，`E:\MirServer` 十端口状态与开工前一致；
5. **临时物**：临时目录/库/抓包中间件/日志清掉或登记到报告（写清路径 + 为何保留）；`E:\tmp` 不留本线专属残留；
6. **冻结基线**：`git status` 干净；`git diff --stat <基线> -- src/ sql/` 为空（例外仅登记过的 `T-*`）；
7. **报告**：patch 带**证据四件套**（命令 + 输出 + 路径 + hash），报告末段列"残留物清单"。

### 编排运行时（拉起 agent 的约定）

把「无头 agent 车道」跑起来的运行时与踩坑约定在 **`tools/orchestration/README.md`**（车道表 `lanes.conf`、`supervise.sh`/`start-lane.sh`/`status.sh`、各车道 `briefs/`）。
**脚本里读协作状态一律走 `tools/orchestration/walgit_collab.py` 或 `collab_read.py`**（前者把「子命令不存在」与「聚合 GitFailed」判成 rc=3 硬失败；后者是 wg 读路径故障期间的分块只读投影），
不得裸调 `wg collab` 再靠 `2>/dev/null | grep` 收尾——那会把错误吞成「看板为空」的假绿（卡 `openmir2-collab-interface-wg-migration`）。
要点：**控制台（交互会话）不在无人值守循环里**——循环必须由独立外部进程（watch/计划任务）拥有；无头 agent 是一次性的，交付只到 `needs-review`，不自行 merge、不自签 review。

### 本地门禁（合并前全绿；reviewer 自己重跑，不采信作者自述）

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p msgcodegen -- --check   # 消息号表与 C# 源漂移门禁
```

工具链身份头（**每个门禁/批树日志开头必打**；卡 `openmir2-rust-toolchain-drift-gate-pin`）：

```sh
export RUSTUP_TOOLCHAIN=1.99.0-x86_64-pc-windows-gnu     # 当前合并树口径；换版本先改这里并写明理由
python -I -B tools/hygiene/toolchain_identity.py --require 1.99.0 --require-pin 1.99.0 \
    >> gate.log 2>&1 || exit 2
```

输出一行 `TOOLCHAIN cargo=<路径> [<版本>] rustc=<路径> [<版本>] clippy=[<版本>] RUSTUP_TOOLCHAIN=<值|unset>`；
`--require`/`--require-pin` 不符 ⇒ `TOOLCHAIN_MISMATCH`/`TOOLCHAIN_UNPINNED` + rc=2（**漂移不静默**）。
只打头行（不加硬门）用于**漂移对照**记录；批量脚本（run-bXX）照抄这两行即可。

散文锚（增量，**在待合并分支上**跑、`--base` 取**合并目标 ref**）：

```sh
python -I -B tools/hygiene/docs_anchor_gate.py --prose --base walgit/master
```

只核 `git diff $(git merge-base <base> HEAD) <worktree>` 的**新增行**（域：`docs/` 下 `.md` 新增行里、反引号内的 `.rs`/`.cs`
`path:line` 锚）；干净树与 `...HEAD` 等价，**工作树有未提交改动会一并纳入**。
输出五档计数：检查 N（域内锚总数）/ 悬空 M（文件不存在）/ 越界 K（行号超文件长度）/ 符号缺失 S
（锚紧邻声明的反引号符号不在锚定行/区间内）/ 高churn H（锚指向高 churn 文件：`mir2-rs/crates/world-bevy/**`、
`mir2-rs/bins/game-svr/**`、`mir2-rs/tests/parity/csharp/**`，该档**独立判红**）；
**M+K+S+H>0 ⇒ rc=1**，检查 0 ⇒ rc=0，`git`/`--base` 解析失败 ⇒ rc=2（判不了）。
**为什么必须在待合并分支上、`--base` 取合并目标 ref**：合并之后再在 master 上以 `--base master` 跑，
`merge-base(master, HEAD) = master` ⇒ 空 diff ⇒「检查 0」，**什么都没扫**。
该门是**增量**口径（只看新增行），对历史悬空锚无感；历史清理仍归 `stale_pointer_gate`，二者不可互相替代。

### 门禁声称纪律（2026-11-17 定，卡 `openmir2-gate-claim-discipline`）

**宣称「门禁全绿」必须指名门禁集合与总数**，否则一律按「没跑」处理：

- **集合**：DoD 五门（`fmt` / `clippy` / `cargo test --workspace` / `msgcodegen --check` / 散文锚门）
  **+ 工具门全量**（`python -I -B tools/hygiene/tool_selftest_gate.py`）；
- **总数**：工具门贴 `TOTAL x 项：绿 a / 红 b / 需人工 c / 跳过 d` 与 rc；测试贴 `passed/failed/ignored`
  三元组（多二进制时报合计与组数）；
- **`--only <一项>` 只许用于调试，不得作为交付证据**；单文件、单用例、单个子命令的通过同样不算该门通过；
- **红过必须留痕**：首次红的 rc、用例名、断言原句原样保留；复跑只能补充，不能覆盖首红记录；
- **总墙钟耗尽（BUDGET_EXHAUSTED）单独贴**（卡 `openmir2-tool-gate-budget-under-load`，2026-12-08）：
  工具门打印结构化行 `BUDGET_EXHAUSTED total_timeout_s=… clipped=… not_run=…` 且 **rc=2**；
  预算吃尽后的 NOT-RUN 项与「被残余预算钳断的 124」计入 `需人工` 桶（不是红，也不是绿），
  真工具 124（未被钳断）仍是红。**只贴 TOTAL 行不贴 BUDGET_EXHAUSTED 行 = 隐瞒预算形态**；
- **工具链身份纪律（2026-12-10 定，卡 `openmir2-rust-toolchain-drift-gate-pin`）**：门禁/批树日志**开头**必须打
  `TOOLCHAIN …` 行（`tools/hygiene/toolchain_identity.py`；含 cargo/rustc/clippy 的**路径与版本**与
  `RUSTUP_TOOLCHAIN` 取值），能钉版本时再带 `--require <ver> --require-pin <ver>` 作硬门（不符 ⇒ rc=2），
  否则「门禁全绿」无法归因到工具链身份、跨树不可比。背景：2026-12-10 00:01 rustup 漂移让 detached 门禁落到
  1.98.1，其 clippy 对**已写 `const {}` 初值**的 thread_local 报 `missing_const_for_thread_local` 假阳性
  （6l 批假红一次）；处置 = 两处 scoped `#[allow(clippy::missing_const_for_thread_local)]`
  （`crates/shared/src/{itemnum_trace,rng_trace}.rs`，初值本就是 const），**不**全仓钉 `rust-toolchain.toml`。
- **量化背景（为什么立这条）**：`butch_ledger` 的工具门自提交 `c5e36783b`（2026-11-13 13:53 +0800，
  world.rs 引入字符串行连接）起一直红，至 2026-11-17 修复共 **4 天 6 小时**；期间 master 合入
  **85 个 first-parent merge**、**61 张卡**、**214 条签名条目**在它红着时宣告过「门禁全绿」。
  唯一写出工具门结果的 merge_result 用的是 `tool_selftest_gate --only stamp_binaries PASS`（1/69 项）。
  ⇒ 这是「**较弱判据被当成完整判据**」，与「`-Check` GREEN ≠ 三处对齐」「戳 head ≠ 二进制内嵌 revision」
  同族；修工具只是恢复能力，**口径**要靠这条规矩。

### 判据分级（tiered acceptance，owner 2026-10-13 裁决，卡 `openmir2-tiered-acceptance-policy`）

「逐字节/逐字段等价」仍是**质量下限**，但**哪些片必须占用独占窗口**按级判定；**判级在审查时显式写进 `review`**，
据此决定是否必须等窗口。**判不准 ⇒ 按 R（保守）**。

- **R 级 = 必须真机全量对拍（占窗口）**：任何触及 ① **RNG 抽数序列 / 随机播种**；② **时序**（tick 顺序、出队序、
  `settle`/延迟、竞态）；③ **持久化落库**（DB 写入 / 存档 / 字段级 diff）；④ **战斗数值**（伤害、命中、躲闪、
  经验曲线、属性重算、负重上限）的片。真机判据**未跑/未绿**时，`review` 写 `request_changes`，或 `approve` 但
  必须显式写 `"window_required": true` + 缺什么证据；**绝不许**用「语义等价 / 代码看起来一样 / 与 oracle 同构」
  盖掉这类差异。
- **L 级 = 等价即放行，真机只做小比例抽样冒烟（不占窗口）**：纯逻辑分支、纯重构、文档、夹具与工具、
  编译期常量与配置项等**不可能**只在真机暴露差异的片。审查者在**钉住的 commit** 上自证逐行/语义等价
  （写清方法：逐行比 oracle 行号 / 等价替换证明 / selftest + 单测覆盖），再补**至少 1 条抽样冒烟**
  （构造级或进程级，抽 1 个场景跑通即可）⇒ 可 `approve`。
- **记录与收口**：`review` 必带 `tier` + `tier_why`；缺 `tier` 的旧 `approve` 按 **R** 处理。`merge_result` 之后
  **R 级卡 `status ≠ closed`**（保持 `in-progress` 并在 `work` 写明待窗口项），**L 级可 `closed`**。
- 反例（明确不许）：把 `characters_ablity.Hp` 这类数值列差、RNG 逐次流水的 `site`/`order` 差、落库字段差
  说成「语义等价」。

> 判据正文存档见 `TIER-POLICY.md`（owner 侧 `E:/tmp/openmir2-watch/`）；运行时落地在 `brief-review.md` /
> `brief-review2.md` / `brief-merge.md`；里程碑判据表的分级标注见 `docs/Rust重写设计文档.md` §6 / §17.1 与
> `mir2-rs/tests/parity/M3-report.md` §2。

### 跨区投递口径（唯一锚：`cross_recipient_delivered` = 目标邮箱入队，不是到端送达）

卡 `openmir2-cross-delivered-semantics`（tier R；真机两区对账属待窗口项，见卡面 `window_missing`）。
报告/验收里凡写「投递成功」，按本节口径读；没有第二种定义。

- **`cross_recipient_delivered`（TICKPROF/TSV 字段；perf 摘要里的 `delivered=` 同义）= 目标邮箱入队**：
  `cross_zone_frames::note_mirror_recipient` 只在 route=Some 且入目标区邮箱成功后记一票；三桶恒等式
  `delivered + unroutable + overflow = seven_total`（=`六面小计 + 第七面 depart_frames`；⑤ 代无第七面
  列时等于六面小计）的构造见 `perf_counters::note_cross_recipient_outcome` 的文档注释。**它不表示
  客户端可见/收到**——队列排空才走 gate，gate 侧失败不回收进该列。
- **到端失败的两类证据**（两者都不自带 cross 归属，除非按下一节的窄归因）：
  ① gate 死槽 WRN「下发 SM_* 帧时 socket=N 的槽不存在，丢弃 L 字节」（game-svr 下发记账 helper，
  原文另带「该会话后续落空不再逐条告警」）；② 进程级 `downlink_dead_socket_total`（全局、无 origin
  标记，**不得**当作跨区专属丢弃数）。
- **机械对账（parity 装置 `tools/parity/zone_align_check.py`，判据 D）**：sidecar 是跨区帧在 `tx.send`
  之前写的旁路行，比较器默认把未被本地消费的行算 `unconsumed`。启用 `--dead-socket-bucket --gate-log
  <本次 test 的 game-svr.out.log>` 后，sidecar 行与**同 socket、同字节数**的 gate 死槽 WRN 成对命中，
  才把该行记 `dropped_at_gate_dead_socket` 并从 `unconsumed` 扣除；匹配是 per (sha, 字节长度) 的
  `min(池内数, sidecar 行数, WRN 次数)`，**一条 WRN 只抵一行**；缺 WRN / 长度不符 / socket 不符任一
  ⇒ 仍算 `unconsumed`（D 红）。**禁止**用 downlink 计数本身作为归因条件。`dead_socket_attributed_count`
  在启用 bucket 时**恒输出（含 0）**，逐行明细最多列 20 条；关闭 bucket ⇒ 字段不出现。
- **三时刻算例（2026-11-23 head `e63b8395` 两区 walkaway）**：09:47:37.024 第 4 个走位帧入队
  （`cross_recipient_delivered` +1）→ 37.060 收件客户端关闭 → 排水 tick 68 于 37.230 gate 查无槽、
  丢弃 23 字节（WRN；`downlink_dead_socket_total` +1）。对账：该帧 sidecar 行（同 socket、长度 23）与
  WRN 配对 ⇒ `dead_socket_attributed_count=1`、该行不再算 `unconsumed`；只有 sidecar 行没有 WRN ⇒
  D 红，属「未归因丢弃」，不得写成「已送达」。
- **读法**：`delivered` 与客户端实收的差额由 gate 侧证据（WRN / 计数 / 窄归因）解释；两类数不允许
  互相冒充。

### 编码约定

- **行为等价优先于修 bug**：Rust 侧默认复刻 C#（oracle）旧行为以便对拍；确需偏离的走白名单
  （`T-*` / `D-*` / `B-*`）登记，并记录改前/改后行为。
- 协议层一律按**原始字节**处理文本（线上是 GB2312/GBK 字节流），本层不做 UTF-8 转换；
  展示时由上层显式解码（参照 `HUtil32.GetString` 的 gb2312 语义）。
- 接口冻结线：`crates/protocol`、`crates/storage` 的改动必须通知受影响的线（见 §12.4）。
- 一线一判据、一模块一 owner。

### 已知偏差（记录在案，非忽略）

- 种子实际集中在 `~/.walgit/keys/`，identity 指过去；本项目身份需跨 worktree 复用而 worktree 合并后会删。
  明文规定的红线（一个目录堆多把私钥、agent 互相借用）**未违反**：每条线的 identity 只指向自己那把。
- 合并由 coordinator 执行；**审查自本批起改为 reviewer-1/2 出 `approve`，coordinator 只做 merge**。
