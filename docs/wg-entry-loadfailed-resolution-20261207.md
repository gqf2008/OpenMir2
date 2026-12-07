# wg 带 parent 写路径 LoadFailed：两类失败模式的复核（卡 `wg-collab-entry-parent-loadfailed`）

- 卡：`wg-collab-entry-parent-loadfailed`（tier **L**，`window_required` 未标；本卡只复现/取证/写文档）
- 复核者：`openmir2-47`（worktree `.worktrees/selfjudge-followups`，分支 `card/wg-entry-loadfailed-verify`）
- 日期：2026-12-07
- 边界：**不改 wg 源码**（`gitx.zig` 的 prune 修复由 18 在做）；不降低签名校验；
  不用 `git update-ref` 代替签名发布；不删除任何远端 collab ref。
- 证据目录：`E:/UserTemp/wg-loadfailed-evidence/`

## 0. 结论（两类失败模式必须分开读）

1. **CHUNK 互锁型（本卡收口）——已修复**：旧 wg（sha256 `ce417d19…`，见卡
   `openmir2-wg-catfile-chunk64-deadlock` 的回滚件）对既有线程 `login-srv-test-fixed-ports-collide`
   的读路径**挂死 ≥240s 后被杀（rc=124，零输出）**；修复后 wg（sha256 `a1f3ffca…`）同一线程
   **3.9s、rc=0、5995B 输出**。根因是 cat-file `--batch` 分块写入超过 Windows 匿名管道缓冲造成
   双向互锁——带 parent 的条目需要加载线程（及看板聚合），根条目不需要，因此表现为
   「`--root` 成功、`--parent` 间歇失败」。
2. **parent 读空型——仍未修，本卡不主张已修**：本地 `refs/collab/inbox/*` 被并发 gc/prune
   清掉后，条目里写进去的 parent 可能已不可解析，而读取路径**不拒绝空/悬空 parent**，于是
   「父条目=空」的条目会被当成正常条目发布（f9 当日因此误发过一条，见幽灵卡
   `l25-s4-capacity-smoke`）。修复在 18 的 `gitx.zig` prune 路径，另见 f9 开的空 parent 卡。

> 卡 `wg-collab-entry-parent-loadfailed` 的 A1/A2/A3 只针对第 1 类；第 2 类是复核中
> 由总监点名的独立缺陷，不能混为一条结论。

## 1. A/B 证据（第 1 类）

| 项 | 旧 wg | 新 wg |
| --- | --- | --- |
| 可执行文件 sha256 | `ce417d190fa48bddf171c912b22065fe349ad166cf4014a2038152b5ee3dfebf`（`wg.bak-20261207`） | `a1f3ffcae7ca46f954a6f03fa06a58d245f3acfbdbd35ba0e5f3854973298d28` |
| 命令 | `wg collab thread login-srv-test-fixed-ports-collide` | 同左 |
| 结果 | **挂死，240s 超时被杀，rc=124，输出 0B** | **3.9s，rc=0，输出 5995B，stderr 0B** |
| 本地 inbox ref 数 | 13,561（`env.txt` `refs_inbox_corrected`；同轮 `refs_inbox=0` 是 glob 写错的值，弃用） | 13,561（同左，同一采集） |

复现条件（最小）：本仓 `git fetch` 出上万条 `refs/collab/inbox/*`（本例 13,561 条；2026-12-08 复核时同一仓库已增至 16,123，两次采集不同口径不宜互抄），然后在
**已有线程**上做需要线程/看板加载的读或写（`wg collab thread|board`、`wg collab entry --kind status --parent <oid>`）；
`--root` 建卡/认领不触发该路径。

## 2. A3：带 parent 的连续发布（新 wg，5 条，全在 2026-12-07）

| # | 条目 oid | kind | 卡 | parent | 父对象可解析 | 远端 oid |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | `266c1fa9…` | patch | `openmir2-loadgate-selfjudge-followups` | `658deff8…`（claim） | OK | 一致 |
| 2 | `ed7ba3b4…` | status | `openmir2-loadgate-selfjudge-followups` | `266c1fa9…` | OK | 一致 |
| 3 | `d68b8879…` | patch | `openmir2-botsrv-mousetimer-firstindex-aoore` | `c49cb0d2…`（claim） | OK | 一致 |
| 4 | `48761b6b…` | comment | `openmir2-botsrv-mousetimer-firstindex-aoore` | `d68b8879…` | OK | 一致 |
| 5 | `1076dd14…` | status | `openmir2-botsrv-mousetimer-firstindex-aoore` | `48761b6b…` | OK | 一致 |

- 每条均 `--push walgit`；本地 ref→对象 oid 与 `git ls-remote walgit 'refs/collab/inbox/openmir2-47/*'`
  逐一相同（`five-entries.txt`、`local-refs.txt`、`remote-refs.txt`）。
- 前 3 条发布时**尚未**意识到第 2 类缺陷；本表只证明「5 条带非空 parent 且 parent 可解析」，
  不证明读取侧会拒绝悬空 parent（第 2 类管这一点）。

## 3. A4：端口卡 status 回填的处置

- 目标卡 `login-srv-test-fixed-ports-collide` 已被 `l25-zone-loop-0c` 以 `status=closed`
  关账（status 条目 `997325e5…`）。再补发 `status=done` 会改写已关闭卡的状态语义，故不补 status。
- payload（`E:/UserTemp/l25-port-card-status.json`，作者 `l25-step5-5b`：端口探针根因订正、
  `port_bindable_for_child` 修法、无合成牙说明、验收依赖真实环境）以**带署名 comment** 原文
  归档到该卡，核对 `collab_read thread` 可见；内容不再只存在于本地 JSON。

## 4. 复现命令与产物

```text
# 读路径 A/B（旧 vs 新）
timeout 240 "C:/Users/gxh/AppData/Local/Programs/walgit/wg.bak-20261207" collab thread login-srv-test-fixed-ports-collide   # rc=124, 4m34s
time  wg collab thread login-srv-test-fixed-ports-collide                                                             # rc=0, 3.9s

# 五条带 parent 发布的核对
git for-each-ref 'refs/collab/inbox/openmir2-47/' --format='%(objectname)\t%(refname)'
git ls-remote walgit 'refs/collab/inbox/openmir2-47/*'
git cat-file -p <entry-oid>   # 看 parent 非空
git cat-file -e <parent-oid>  # 父对象存在
```

产物：`env.txt`（wg sha/版本、ref 数）、`wg-old-thread.{time,out,err}`、`wg-thread.{time,out,err}`、
`five-entries.txt`、`local-refs.txt`、`remote-refs.txt`。

## 5. 未做与边界

- 未改 wg 源码；未动 `gitx.zig`/prune 路径（18 负责）。
- 第 2 类（parent 读空）未复现出「可控的最小失败样例」：本地 gc/prune 是并发行为，
  今天没有再次触发；本卡只登记其存在与去向，不冒充修复。
- 未对 `login-srv-test-fixed-ports-collide` 的关闭状态做任何改写。
