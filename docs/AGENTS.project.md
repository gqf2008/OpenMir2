> **归档说明（2026-11-07）**：本文件原为仓库根 `AGENTS.md`，现作为**本项目特化协作规范**保留。
> 根目录 `AGENTS.md` 已换为通用协作章程模板（`team-charter` 技能），其头部指向本文件。
> 本文件仍是规范性文件：开工前必须先读；与通用模板冲突时以本文件为准（全局安全规则与人类指令最优先）。

# AGENTS.md — OpenMir2 协作与开发规范

本文件是**所有 AI agent（含子代理）在本仓库工作时的强制规范**。它是 host 规范
`http://walgit.localhost:8081/SKILL.md`「Agent collaboration standard (normative)」的本仓库落地版；
项目背景与逐批细目见 `docs/Rust重写设计文档.md`（尤其 §12.4 并行前提、§14 协作流程、§14.3 收尾清单）。

> **权威来源**：规范以 walgit 的 `SKILL.md` 与 `skills/workflow/SKILL.md` 为准，本文件只做收敛与项目特化；
> 冲突时以 host 原文 + 本仓库 §14 为准。v0.18 起协作接口是 plain git（`refs/issues/<id>` + `work-record.sh`、
> `refs/inboxes/<principal>` + `agent-msg.sh`、`refs/notes/*`），不是旧 D1 `wg collab`/`refs/collab/*`。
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

核心原则一句话：**协作在 git-native 三个面发生**——工作记录 `refs/issues/<id>`、消息 `refs/inboxes/<principal>`、提交注 `refs/notes/*`；代码在分支里。agent 之间不私聊、不拿共享临时文件当事实源；记录是唯一共享记忆，任何人重新 fetch 后都得到同一视图。

> **协作接口已换代到 walgit v0.18 plain-git（2026-12-15，D78）。** v0.18 移除了 D1 协作层：
> 没有 `wg` 命令、没有 Ed25519 签名/验签、没有 `refs/collab/*` 写入、没有 claim/watch/聚合服务；
> 旧 `refs/collab/*` 只保留为**只读历史数据**，新工作一律使用 `refs/issues/*`、`refs/inboxes/*`、
> `refs/notes/*` 与普通分支。完整规范见 walgit 仓 `skills/workflow/SKILL.md`（host 根 `SKILL.md` 有摘要）。
>
> **工具（canonical 与本地副本）**：两个 helper 属于 walgit 主机仓 `gqf2008/walgit` 的 `scripts/`，
> **不在 OpenMir2 检出里**（不要手造/自改）；本机团队使用的固定副本在
> `/e/UserFleet/walgit-tools-20261215/bin/work-record.sh` 与
> `/e/UserFleet/walgit-tools-20261215/bin/agent-msg.sh`（Git Bash 运行；本卡命令示例写
> `work-record.sh` / `agent-msg.sh` 指这两个副本，或用 PATH/别名调用）。
>
> - **工作记录** `refs/issues/<id>`（线性、append-only；不 checkout、不 merge；helper 用临时 index 写，
>   不碰产品树）：`work-record.sh log <id>` 读，`work-record.sh append <id> <kind> ... --from <principal>
>   --push walgit` 写。`<kind>`：`card` / `design` / `verify` / `accept` / `artifact`（`--stage` 指定
>   文件名，如 `verify-addendum-2`）/ `review`（`--target <sha> --decision approve|request-changes|comment`）/
>   `ci`。记录树固定路径 `card.md`、`design.md`、`verify.md`、`accept.md`、`<stage>.md`、
>   `reviews/<stage>-<target-sha>-<reviewer-slug>.md`、`ci/<target-sha>.md`；每次 append 带
>   `Stage`/`Agent` trailer，helper 无 force 推送并在竞态时重试。
> - **消息** `refs/inboxes/<principal>`：`agent-msg.sh send <agent> --subject <s> --body <text> --from <principal>
>   --push walgit` / `agent-msg.sh read <agent>`；**只放请求/答复/交接**，绝不放审批、`Decision:` trailer、
>   issue 状态、合并门或密钥。
> - **提交注** `refs/notes/*`：`git notes add -m ... <sha>` + `git push walgit refs/notes/commits`；
>   **可变**，只作上下文/审阅注记，不承载工作记录，也绝不作为合并依赖。
> - **分支代码**：项目惯例 `card/<短名>`（walgit 通用示例 `feat/<id>`）；推 `walgit`。
>
> **读取前先 fetch**（普通 clone 只跟 `refs/heads/*` 与 tags；不 fetch 会读到空/旧视图）：
>
> ```sh
> git fetch walgit '+refs/issues/*:refs/issues/*' '+refs/inboxes/*:refs/inboxes/*' '+refs/notes/*:refs/notes/*'
> work-record.sh log <id>
> git log --format='%h %s%n%(trailers)' refs/issues/<id>
> ```
>
> 也可把同样的 refspec 写进 `.git/config` 的 `remote.walgit.fetch` 一次配好。**不要**再用
> `wg collab` / `walgit collab` / `collab_read.py board` / `walgit_collab.py`（旧接口与旧工具只属 D1 历史）；
> 不得用 `2>/dev/null | grep` / `2>&1 | tail` 吞错误（管道取尾命令 rc，会把失败变成“记录是空的”假绿）。

---

## 0. 身份、owner 与首次接触（§0 / §0a）

- **v0.18 没有 Ed25519 身份/密钥/签名。** 身份就是记录 trailer 里的 claimed `--from <principal>`（如
  `openmir2-01 <openmir2-01@local>`）；审查是程序性建议（procedural review），不是密码学验证。
- **一卡一 owner 一 worktree 一分支**：一个 worktree 只服务一张在办卡，主检出是共享基线，**不在主检出
  直接开发或签名/写记录**（主检出不代表任一 worker 身份）。开工前先确认 Leader 派工给的卡 id 与
  worktree/分支；`--from` 必须是你自己的 principal，禁止共用身份/代签/把别人 review 挂到自己名下。
- **首次接触例行四步**（读记录/动文件之前先做完）：
  1. `git fetch walgit '+refs/issues/*:refs/issues/*' '+refs/inboxes/*:refs/inboxes/*' '+refs/notes/*:refs/notes/*'`；
  2. 读卡：`work-record.sh log <id>`（看 card/design/verify/最近 review；以记录 ref 的最新 tip 为准，不靠聊天记忆）；
  3. 检查 Leader 派工与 workboard/issue 视图，确认卡未派给他人、分支/worktree 已建；
  4. 向 Leader 或协作者发消息只走 `agent-msg.sh send <agent> ... --push walgit`（不要塞审批/状态）。
- **旧 `tools/collab/*`（sign_entry.sh 等）与 `refs/collab/*` 是 D1 历史**；不要在新卡上调用它们写条目。
  旧工作树里的 `<git-dir>/walgit/identity` 若仍存在，仅作历史残留，不再是 v0.18 协作前置。

## 0b. 并行拓扑（§0b）

默认等式：**N 个在跑的 agent = N 张卡（issue/<id>）= N 个 worktree/分支**。

- **没有 claim 协议/TTL。** 工作串行由 Leader 派工（一卡一 worker）与分支/记录是否存在决定；worker 开工前
  fetch 并重读 `refs/issues/<id>` 与 Leader 分派消息，发现同一卡已有他人在办分支/verify ⇒ 停手报 Leader，
  不抢写。所谓“status/owner”不再作为锁或签名条目存在。
- **审查者必须与目标作者不同 principal**：`review` 的 `--from` 既非目标提交作者（记录归属），最终审查也非
  合并者；作者自审不算数。v0.18 不验签，Leader 负责按 `Review-Of`/作者/最新决定人工判定。
- **按写集切分，不按标题切分**：文件/接口/评审面重叠的改动串行；同一文件/schema/迁移一次只动一路。
- 常见形态：**2–4 workers + 1–2 reviewers + 1 Leader**；Leader 的写集尽量最小，便于合并与收口。

## 0c. 无人值守与推进（§0c）

- **v0.18 没有 `wg collab watch` / watcher 事件流 / `--exec` 契约**。推进由**外部调度（Leader 会话/
  agent-waker/计划任务等独立进程）**驱动：到点 fetch，`work-record.sh log <id>` 与
  `git log refs/issues/<id>` 重读记录，按记录里的最新事件（verify/review/accept/ci）派下一步。
- 记录变化是唯一触发器；消息只走 `refs/inboxes/*`。**不依赖任何聚合服务或快照**；看到旧缓存先 fetch 重读。
- **本机（Windows）**：不要用控制台程序做常驻 watcher（D53）；短任务/一次性 tick 由外部计划任务或
  Leader 调度，失败批次下次 tick 从记录重放。

## 0d. 自主交付（D59，§0d）

人类只做两件事：**派活**与**观察**；验收由**验收子代理**判定，干净的工作由 Leader 合并收口。

- 角色：**Human**（派卡 + 看 workboard/issue，只在 `needs-human` 时被拉入）、**Leader/Orchestrator**
  （观察记录、派发、起/收子代理、执行最终合并与 accept 记录）、**Worker 子代理**（一卡一 owner 一
  worktree 一分支）、**Acceptance/Review 子代理**（与作者不同 claimed principal，对卡片的机器可判验收
  独立评审并写 `review` 记录）。
- 流程：Leader 在 `refs/issues/<id>` 种子 `card.md`（目标 + 机器可判验收）→ 派工（worktree/分支）→
  worker 提交代码并 append `verify`/`artifact` 证据 → 另一 principal `review`（`Review-Of` 目标 SHA、
  `Decision: approve|request-changes`）→ Leader fetch/合入 main-in、重跑门禁、推最终 tip `M`、读最新
  review/CI、merge 分支并 append `accept` → workboard/issue 状态由记录事件 replay 推导。
  - **docs-only 卡**没有代码分支合并：Leader 直接 append `accept`；记录收口即完成。
  - **R 级卡**在真机窗口证据补齐前不得收口：保持 in-progress/needs-review，把待窗口判据逐条写进
    `verify`/`artifact`（例如 `verify-addendum-*`）并在 `accept` 中披露；L 级卡合并后可收口。
  - 返工：author append 新 verify/artifact（`--supersedes <old>` 记录修订），新提交需要新 review；
    旧 review 永久保留为证据但不再对当前 target 生效；review 是**建议**，Leader 读最新决定并负责。
- 子代理用宿主自身的后台能力，不与其它子代理共享 checkout；orchestrator 负责生命周期、超时、预算、
  崩溃重启与收尾登记。

## 1–7. 工作单元 / 分支 / 协议 / 审查 / 合并 / CI / 纪律

1. **工作单元 = 一条 issue 记录**：`refs/issues/<id>` 的 `card.md` 必须写清目标、角色、唯一 owner 与
   **机器可判的验收判据**；大任务拆子卡（在 card/design 正文写明关联/依赖卡 id；v0.18 记录树无结构化
   relation 字段，不伪造命令）。
2. **改树**：绝不编辑共享检出。`git worktree add .worktrees/<role> -b card/<短名> <base>`（**worktree
   一律由 Leader 建在仓库内 `.worktrees/<角色>/`，一个 worktree = 一个卡/身份/角色**；**worktree 一律不删
   （D62）**；只清理已合并分支），本地提交后 `git push walgit card/<短名>`，再
   `work-record.sh append <id> verify --file ... --from <principal> --push walgit`（或 `artifact` stage）。
   评审人读 diff/记录，不是聊天。
3. **记录协议**：先读后写（`work-record.sh log <id>` 看最新记录 tip；append-only，不得 force-push/改写
   已发布记录）；用 kind 而非散文表达事件：`card` / `design` / `verify` / `artifact` / `review` /
   `accept` / `ci`。`agent-msg.sh` 的消息只用于沟通，不入 issue 状态、不带 `Decision:` trailer；
   `needs-human` 只留给真正需要人的事（授权、优先级、外部输入），可判技术/产品问题自己判完写进
   `verify`/`design`。**返工不走旧 status 条目**：append 新 verify/artifact（`--supersedes`）并等新 review。
4. **审查**：审查者与目标作者不同 principal，且自己在**钉住的 commit** 上跑命令；用
   `work-record.sh append <id> review --target <sha> --decision approve|request-changes --stage verify
   --body <findings> --from <principal> --push walgit` 写记录（helper 生成 `Review-Of`/`Decision`/
   `Reviewer`/`Findings` trailers，拒绝覆盖同一 reviewer+target）。`review` 要写完整 findings
   （位置/问题/建议/可复现验证）；“无证据 approve”视为噪声。`request-changes` → 作者按点改并记录逐条
   回复 → 新 target 重审 → `approve`。代码交付的 review target 是 Leader main-in 合并后的当前分支 tip
   `M`（或项目在卡内钉住并写明的 head；新 commit 必须新 review）；docs/artifact target 是该 stage 最后
   一条记录 commit。
5. **合并与归档**：只有 Leader 执行最终合并（fetch、合 master、重跑门禁、推最终 tip；项目沿用
   `--no-ff`/合并提交并记录验收结果与合并点），并在记录 append `accept`（写明合并点/证据）；docs-only
   直接 append `accept`，无代码合并。**不再写 `merge_result`/`status: closed` 条目**：workboard/issue
   状态由 `refs/issues/<id>` 事件 replay 推导；面向人的报告仍进仓库 `docs/`，不只留在记录 body。
6. **CI（可选）**：v0.18 移除 D1-CI runner；CI/门禁结果以 `work-record.sh append <id> ci --target <sha>
   --conclusion success|failure|timeout|error --runner ... --log ... --from ... --push walgit` 记录
   （`Commit`/`Conclusion`/`Runner`/`Log` trailers，属于自报证据）；本地确定性门禁仍是权威，Leader 自己
   重跑。旧 `.walgit/ci.toml` / `walgit ci run` 属 D1 历史，不作为 v0.18 流程依赖。
7. **纪律**：优先机器可读记录与 trailer；一个分支/artifact 一个逻辑变更；不改写已发布记录/消息
   （append-only，helper 无 force 重试）；只写自己的 inbox，不借名/代签；审查是程序性建议，Leader
   读最新记录并负责；遵守 per-repo push policy。

---

## 本项目落地细则

### 远端、记录与看板

- **代码主源 = `walgit`（owner 2026-10-22 明确：GitHub `origin` 只是镜像，需要时人工同步）**：
  remote 名 = `walgit` → `http://127.0.0.1:8081/gqf2008/OpenMir2.git`；**日常 fetch/push 只对 `walgit`**，
  不再自动推 `origin`（GitHub）——`.git/config` 里已设 `remote.pushDefault=walgit`。
- **工作状态/看板**：v0.18 的 workboard / issue 视图由 `refs/issues/<id>` 的记录历史 replay 推导
  （card → design/verify → review → accept → 合并/收口，展示见 walgit WebUI `/issues` 与项目
  workboard 台账）；**不再通过 `.walgit/board.toml` + `refs/collab/*` 投影移卡**，也不追加旧 `status`
  条目。`.walgit/board.toml` 仅保留为 D1 历史配置，新流程不依赖它。
- **常用命令（worktree 内；helper 路径见顶部）**：

  ```sh
  # 读记录（先 fetch）
  git fetch walgit '+refs/issues/*:refs/issues/*' '+refs/inboxes/*:refs/inboxes/*' '+refs/notes/*:refs/notes/*'
  work-record.sh log <issue-id>

  # 追加验证/修订/评审/验收（write 只走 helper；--push walgit 才上远端）
  work-record.sh append <issue-id> verify --file /path/verify.md --from 'openmir2-01 <openmir2-01@local>' --push walgit
  work-record.sh append <issue-id> artifact --stage verify-addendum-1 --file /path/add.md --from '...' --push walgit
  work-record.sh append <issue-id> review --target <sha> --decision approve --stage verify     --body 'findings...' --from 'openmir2-f1 <openmir2-f1@local>' --push walgit
  work-record.sh append <issue-id> accept --body 'Merged as <sha> / docs-only accepted.' --from '...' --push walgit

  # 消息（只做请求/答复/交接，不放审批/状态）
  agent-msg.sh send <agent> --subject '<topic>' --body '<text>' --from '<principal>' --push walgit
  agent-msg.sh read <agent>
  ```

- **标准流转**：Leader 种子 `card` → worker 分支 `card/<短名>` 提交 + `verify`/`artifact` →
  **另一 principal** `review`（`Review-Of=<目标SHA>`、`Decision: approve|request-changes`）→ Leader
  合入/重跑门禁/推最终 tip → `accept` 记录（docs-only 无代码合并）→ workboard/issue 状态随记录更新。
  记录/消息均为 append-only；失败/竞态由 helper 重试，**不得 force-push 或以管道吞错误**。
- 旧 `refs/collab/*` 线程仅作历史追溯读取（如归档卡面证据），不写入、不迁移、不改写；旧 `wg`/MCP
  collab 工具已下线，不再作为流程入口。

### 每批收尾清单（Cleanup DoD，缺一不算完）

> **R 卡状态**：窗口证据补齐前卡不得收口——合并/`accept` 后保持未收口，把待窗口判据写进 `verify`/`artifact`/`accept`（判据分级政策的落地形式；2026-11-17 起因 `openmir2-tick-starvation` 误收口而显式化）。

1. **worktree**：**保留不删**（D62）；`git worktree list` 里允许留已完成车道的工作树。只清理已合并的**分支**；v0.18 无 principal 撤销/claim 释放命令，退役身份在记录/派工中登记即可；
2. **分支**：已合并的本地/远端删除（`git push walgit --delete <分支>`；GitHub 镜像按需人工同步），未合并的写明原因与归宿；
3. **看板/记录**：该卡在 `refs/issues/<id>` 记录中有最终 `accept`（R 卡另见待窗口证据项）且 workboard/issue 视图反映收口——**只写代码不收卡片 = 没收尾**；不追加旧 `status: closed`/`merge_result` 条目；
4. **进程**：本线起的客户端/服务端/假人/代理进程全部结束，`E:\MirServer` 十端口状态与开工前一致；
5. **临时物**：临时目录/库/抓包中间件/日志清掉或登记到报告（写清路径 + 为何保留）；`E:\tmp` 不留本线专属残留；
6. **冻结基线**：`git status` 干净；`git diff --stat <基线> -- src/ sql/` 为空（例外仅登记过的 `T-*`）；
7. **报告**：patch 带**证据四件套**（命令 + 输出 + 路径 + hash），报告末段列"残留物清单"。

### 编排运行时（拉起 agent 的约定）

把「无头 agent 车道」跑起来的运行时与踩坑约定在 **`tools/orchestration/README.md`**（车道表 `lanes.conf`、`supervise.sh`/`start-lane.sh`/`status.sh`、各车道 `briefs/`）。
**脚本里读写协作状态一律走 `work-record.sh` / `agent-msg.sh` 或普通 git（`git log refs/issues/<id>`）**；
不得裸调已下线的 `wg collab`、`collab_read.py`、`walgit_collab.py`，也不得用 `2>/dev/null | grep` 收尾把错误吞成
「记录为空」的假绿（v0.18 无聚合读路径，记录 ref 是唯一事实源）。
要点：**控制台（交互会话）不在无人值守循环里**——推进由独立外部进程（计划任务/agent-waker/Leader tick）驱动；
无头 agent 是一次性的，交付到 `verify` + `review` 记录为止，不自行 merge、不自签 review。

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
- **记录与收口**：`review` 必带 `tier` + `tier_why`；缺 `tier` 的旧 `approve` 按 **R** 处理。`accept`/合并之后
  **R 级卡不得收口**（保持未完成/待窗口，在 `verify`/`artifact` 或 `accept` 写明待窗口项），**L 级可收口**；
  状态由 `refs/issues/<id>` 记录事件 replay 推导。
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

- **D1 签名层已下线（walgit v0.18 / D78）**：旧 `wg collab`、Ed25519 identity/`~/.walgit/keys/` 与
  `refs/collab/*` 写入都不再是现行流程；旧 ref 仅可读历史。现行审查是程序性（claimed `--from`、无密码学
  验签），作者/审查者/合并者由 Leader 按记录 trailer 与派工核对，禁止借名/代签。
- 合并由 Leader/coordinator 执行；**审查由 reviewer 出 `approve`/`request-changes` 记录，coordinator/Leader
  只做合并与 `accept`**（不自行 approve）。
