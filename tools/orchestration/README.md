# tools/orchestration/ —— owner 侧编排运行时与约定

> 与 `AGENTS.md`、host 规范 `SKILL.md` §0c/§0d 配套：**协作发生在 walgit 看板；本目录只放「怎么把 agent 拉起来」的运行时与约定**，随仓库版本化、任何 agent 可复用。

## 模型（谁在跑）
```
外部 supervisor（launchd/systemd/Windows 计划任务/ABB watch）
        │  每 N 分钟一个 tick
        ▼
   supervise.sh ── ① 写状态快照 lane-status.log  ② 死掉的 worker 车道重拉（cap）
        │                                      ③ 有待审/新事件则拉 reviewer
        │                                      ④ 合并检查点车道（role=merge，不入 cap、每 tick 必在）
        ▼
   start-lane.sh <tag> ── 在车道的 worktree 里起一个【无头 agent】（`pi -p` / `codex exec`）
        │
        ▼
   无头 agent：读 brief → 干活 → 走 walgit：`--kind patch` + `status: needs-review`（不 merge、不签 review）
        │
        ▼
   reviewer agent（另一 principal）：自己重跑判据 → `--kind review` approve/request_changes
        │
        ▼
   merge 车道（role=merge，principal=`openmir2-coordinator`）：把「非作者 approve 覆盖当前 head」的卡
   合入 master（准入判据 + 合并树五门禁：4 条 cargo（fmt/clippy/test/msgcodegen）+ 散文锚 `python -I -B tools/hygiene/docs_anchor_gate.py --prose --base <合并目标 ref>`（在待合并分支上跑）；推 walgit，`origin` 仅人工同步镜像）→ 写 `merge_result` + `status`
```

**要点：控制台（交互会话）不在这个循环里。** 它只是人的面（观察 `lane-status.log`/看板、派活、验收）。循环必须由**独立进程**拥有——起在交互会话的进程树里会被误杀，这是本项目反复踩过的坑。

**合并为什么要独立成一条车道（owner 2026-10-13 同意）**：approve 之后就只能等人来合，等于把流水线出口绑在控制台的在场时间上。实测（本日）：【待审】堆到 7 张，人工清一轮的同时车道又交了 6 张 ⇒ 队列只涨不降。把合并判据写成 brief（`briefs/brief-merge.md`）交给一条常驻车道后，出口不再依赖人；合并仍是「非作者 approve + 五门禁（4 条 cargo + 散文锚）全绿」才动，质量下限不变。

## 文件
| 文件 | 作用 |
| --- | --- |
| `lanes.example.conf` | 车道表：`tag\|worktree\|brief\|role\|card`。复制成实际 `lanes.conf` 使用。 |
| `start-lane.sh <tag>` | 按车道起一个无头 agent，输出到 `agent-<tag>.log`。 |
| `lane-run.sh <tag>` | 车道本体（由 `start-lane.sh` 用隐藏控制台拉起）；**按 role 选 prompt**：`merge` 角色的活就是合并，其余角色明令不得 merge。 |
| `supervise.sh` | 一次 tick：状态快照 + worker / reviewer / merge 三类角色重拉。 |
| `status.sh` | 手动看：各车道 alive / HEAD / ahead / 卡片。 |
| `park.sh` | 若用 `wg collab watch --exec`，把事件落盘的 hook（只 park、返回 0）。 |
| `briefs/` | 各车道任务简报（agent 读它干活）；合并车道的准入判据见 `briefs/brief-merge.md`。 |
| `wg_entry_guard.py` | 签名前身份闸（透传 `collab entry` + `identity-check` 只检查两模式）：目标仓库 identity 是冻结共享身份（`openmir2-orchestrator`）或 `--actor` 与 identity 不一致 ⇒ 拒签（rc=3）；已由 `tools/collab/sign_entry.py` 接入，见下节。 |

运行目录（不入库）：`E:\tmp\openmir2-watch\`（日志、快照、pid、queue 等临时物）。

## 关键约定（踩坑沉淀）
1. **一个 worktree 一个身份**；agent 一卡一 worktree，交付只到 `needs-review`，**不自行 merge、不自签 review**。
   （唯一例外 = `role=merge` 的合并检查点车道：它不写代码、不签 review，只消费别人的 approve。）
2. **存活判定**：无头 `pi -p` 是**一次性**的，跑完即退。判存活按「进程命令行含 `Tag: <lane>`」；`alive=no` 但有新 commit（`AHEAD>0`）= 本轮已交活、不是没干。别用 pid 文件（npm shim 的 `$!` 是短命壳进程）。
3. **启动必须独立进程**：从交互 shell 直接 `… &` 起 agent，会让宿主等待其子进程而挂住；用外部 supervisor / `Start-Process` 起。
4. **路径用正斜杠**：`ABB watch` 等 busybox 工具会吃掉反斜杠（`C:\PROGRA~1\…` → `C:PROGRA~1…`），导致 tick 全失败。
5. **守卫扫代码不扫注释**：任何「禁止某 API/某写法」的文本扫描都要先剥注释与字符串，否则文档里的字样会假红。
6. **循环与状态可观测**：每 tick 先写 `lane-status.log`（alive 数 + 各分支 HEAD/AHEAD），这是「有几个 worker 在工作」的权威答案。

## 签名身份闸（wg_entry_guard）

主检出的 `.git/walgit/identity` 指向**冻结的共享身份** `openmir2-orchestrator`。任何会话在主检出
`wg collab entry --repo .` 都会**静默**以它落库（案例 `bd0e09c9`，后以 `openmir2-47` 重签 `bbc4123a`）。
`tools/orchestration/wg_entry_guard.py` 是**身份闸**（只检查、不改 identity/密钥），两种模式：

```sh
# 既有签名入口（推荐）——已接线，无需手工调用：
tools/collab/sign_entry.sh --repo <你的 worktree> --kind review --id <card> …
#   → sign_entry.py --precheck 第一步就调 identity-check；identity 命中冻结名单 ⇒ rc=3 且 wg 不会被调用。

# 只核身份（判据工具 / CI 可直接用）：
python -I -B tools/orchestration/wg_entry_guard.py identity-check --repo <repo>
# 透传模式（直接包 wg；检查后原样转交）：
python -I -B tools/orchestration/wg_entry_guard.py collab entry --kind review --id <card> …
# 自测（离线；假 wg 只记录 argv，不签真条目；含 sign_entry.sh 两臂端到端牙）
python -I -B tools/orchestration/wg_entry_guard.py selftest
```

判据：identity principal 或显式 `--actor` 命中冻结名单（默认 `openmir2-orchestrator`，可 `--deny-shared`
追加）⇒ **rc=3** 拒绝并打印 repo/identity/principal 与改法；`--allow-shared-identity` 只在 **stdin 是 TTY**
且逐字输入 principal 名称时才放行；`--actor` 与 identity 不一致 ⇒ rc=3；identity 缺失/坏 JSON 或用法错 ⇒
**rc=2**（判不了，不代签）。放行时 `identity-check` 打一行 `IDENTITY_OK principal=… identity=… repo=…`；
透传模式打 `SIGN_IDENTITY …`，随后把**原样参数**交给 `wg`（`--wg-cmd` 或 `WALGIT_COLLAB_BIN`，缺省 `wg`），
退出码原样透传。

**分工**：身份闸只做**底层身份**检查；oid/parent/body 陈旧等写侧校验仍由 `sign_entry.py` 负责，两者
互补、不要互相替代。本仓的签名入口（`tools/collab/sign_entry.sh` 与其 `--precheck`、`sign_entry.py`
直签路径）都已接线，主检出 + `sign_entry.sh` 的 `bd0e09c9` 原始命令形态现在 rc=3 且 wg 零调用。
walgit 主机自身的 `sign_entry`（若有）不在本仓控制范围——跨仓部分仍建议 host 侧对
`actor == openmir2-orchestrator` 直接拒签（登记在卡面），本仓只能覆盖本仓入口 + 文档禁令。

## 触发
Windows 上按 §0c：用 `watch --once`（ABB busybox `watch -t -n 600 …`）或计划任务调 `supervise.sh`，**`MultipleInstances=IgnoreNew`** 防叠加。
