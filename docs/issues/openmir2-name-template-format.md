# openmir2-name-template-format — 头顶名字显示成字面量 `%s`：服务端「偏离白名单 + 部署开关」

> 状态：**已合并 master**（2026-12-05，openmir2-1e；总监 opc-fb 裁定，Owner 验收阻塞项）。
> 合并记录：车道头 `778cb723808864b84dc2b5759a43adbba6212edf` 经合并提交
> `03283f033c6b02880f65c6bc720834c3c4e6da0b` 进 master（`--no-ff` 合并，零冲突；主干快进 2026-12-05 09:18）；
> 热修 exe `778cb7238` 于 2026-12-05 07:30 上线、线上 A/B 成立；实现随后随 master `0c00069ed` 的构建在现网运行。
> 白名单条目：**D-22**（`mir2-rs/tests/parity/whitelist.md`）。
> 车道：`.worktrees/name-template-format`，分支 `card/name-template-format`，
> **基线 = 开卡时的现网 rev `2949205624c82182495d7113054cc4c7d41077f2`**（不是 master——部署「现网 rev + 仅本卡」只动一个变量；
> 合并后的现状见上方合并记录）。

## 1. 现象

玩家头顶名字显示成字面量 `%s`（自己头顶就是）。

- Owner 会话帧：`E:\UserFleet\evidence-flash-20261205\pairs\probe-17-f0.png`（放大图
  `E:\UserFleet\evidence-names-20261205\self-label-x5.png`）。
- 无头抓取：`E:\UserFleet\evidence-names-20261205\headless\new-73496f3-loop12.txt` 第 4 行
  `logon {"count": 1, "name": "%s"}`。

## 2. 根因

| 层 | 事实 |
| --- | --- |
| 现网配置 | `String.conf`（`E:\MirServer\M2GameSvr\String.conf`，228-233 行）：`RankLevelName=%s\`、`ManDearName=[%s 的丈夫]`、`WoManDearName=[%s 的妻子]`、`MasterName=%s的师父`、`NoMasterName=%s的徒弟`、`HumanShowName=%chrname\%guildname\%dearname`；`Server.conf`（826 行）`ShowRankLevelName=1` |
| C# oracle | `src/M2Server/Player/PlayObject.cs` 的 `GetShowName`（3300-3388 行）五处 `Format(模板, 名字)`；`Format` = `string.Format(str, par)`（`src/M2Server/Actor/BaseObject.cs`，2851-2854 行，`{0}` 语法）⇒ **`%s` 不是占位符，原样输出** |
| Rust（改前） | `mir2-rs/bins/game-svr/src/enter.rs` 的 `show_name` 对上述五模板 1:1 复刻（`dotnet_format_1`），金标准钉死（`show_name_matches_deployed_config_and_golden_42`，#7 seq 21） |
| 原版服务端（Delphi） | `E:\Users\gxh\Documents\GitHub\MirServer-Delphi\EM2Engine\ObjBase.pas` 的 `TPlayObject.GetShowName`（23975 / 23981 / 23984 / 23990 / 23992 行）五处 `format(模板, [名字])`，`ObjBase.pas` 的 `uses` 含 `SysUtils`、无本地 `Format` 重载 ⇒ Delphi `SysUtils.Format` ⇒ **`%s` 是占位符，原版显示真名** |
| 范围 | 不止自己：玩家展示名在登录时由 `enter::show_name` 算出并登记进展示表（`lib.rs` 的 `run_inner` 登录段），帧 42 `SM_USERNAME`、AOI 出现帧 / `SM_TURN` 名尾、行会与城堡的 `RefShowName` 全部同源 ⇒ 现网**每个玩家**的名字都是 `%s`。怪物 / NPC 走 `downlink::filter_show_name`，不受影响 |

## 3. 裁定与契约（总监锁定）

- **定性**：复刻 C# oracle 的缺陷，玩家可见（每个玩家），且不是原版行为 ⇒ **修，修在服务端**
  （只有服务端能修「别的玩家」的名字）。先例：客户端 P2（名字切 16 字符）同理改判为修。
- **默认行为一个字节都不变**：不设开关时就是今天的 .NET 语义；修复经环境开关启用；登记白名单。
- 开关 `MIR2_NAME_TEMPLATE_FORMAT`：**恰等于** `delphi` = 启用修复；未设 / 空串 / 其它值 = 现状。
  进程启动时读一次并进入配置；`show_name` 保持纯函数（模式经 `cfg` 入参，不读进程环境；
  测试不依赖环境变量）；game-svr 启动日志打一行生效模式。
- `delphi` 语义 = 原版五处 `format(模板, [单个字符串实参])`；五模板**同一规则**。
- release-kit 的部署默认不在本卡（该工具 12-02 才入 master，现网 rev 上没有）。

## 4. 实现（写集：3 个 Rust 文件）

| 文件 | 符号 | 改动 |
| --- | --- | --- |
| `mir2-rs/bins/game-svr/src/strings.rs` | `NameTemplateFormat`（新枚举：`DotNet` 默认 / `Delphi`）、`ENV_KEY`、`from_env_value`、`StringConf::name_template_format` / `set_name_template_format` / `with_name_template_format` | 模式是 `StringConf` 的**启动期字段**（「进入配置」）；`parse` / `defaults` 恒为 `DotNet`。它不是 `String.conf` 的键 |
| `mir2-rs/bins/game-svr/src/enter.rs` | `delphi_format_1`（新）、`show_name` | `show_name` 按 `cfg.name_template_format()` 选格式器，三处调用点（覆盖五模板）同源分派；签名不变 |
| `mir2-rs/bins/game-svr/src/lib.rs` | `run_inner`（`String.conf` 加载点） | 读一次环境变量 → `set_name_template_format` → 一行 INF 日志 `头顶名字模板占位符语义：<mode>（MIR2_NAME_TEMPLATE_FORMAT=<原值>）` |

`show_name(cfg, input)` 的签名与纯函数性不变：生产两处调用点（`enter.rs` 的登录帧装配、`lib.rs`
的展示表登记）本来就传 `&enter_cfg.string_conf` ⇒ 模式随配置自然到位，**调用点零改动**。
T1 用例源码零改动（`git diff` 不含其任何一行）。

### 4.1 `delphi` 模式的边界语义（`SysUtils.FormatBuf`，单字符串实参）

说明符语法：`% [index ':'] ['-'] [width] ['.' prec] conv`。

| 输入模板 | 结果 | 说明 |
| --- | --- | --- |
| `%s\` | `bot\` | 首个 `%s` 替换为实参 |
| `[%s 的丈夫]` | `[娘子 的丈夫]` | 模板其余部分原样 |
| `%%%s` | `%bot` | `%%` ⇒ 字面 `%` |
| `{0}%s` / `{{%s` | `{0}bot` / `{{bot` | `{` `}` **不是**占位符 |
| `<%6s>` / `<%-6s>` | `<   bot>` / `<bot   >` | 宽度：默认右对齐（左补空格），`-` 左对齐 |
| `[%.2s]` / `x%.0s` | `[bo]` / `x` | 精度：截到前 N 个字符 |
| `%0:s` | `bot` | 索引 0 合法 |
| 无 `%` 的模板 | 原样 | 实参未被消费不报错 |
| `%d` `%u` `%x` `%X` `%e` `%f` `%g` `%n` `%m` `%p` `%S` `%D` | **空串** | 整数/浮点/指针转换符（含大写）配字符串实参 ⇒ 类型错；转换符大小写敏感 |
| `%*s` | **空串** | 宽度取自实参：Delphi 侧读变体整数槽＝未定义行为，不复刻，按异常分支同效 |
| `%1:s` `%2:s` | **空串** | 实参索引越界（只有一个实参） |
| `%s%s` `%s %s` `%s%d` | **空串** | 第二个需要实参的说明符 ⇒ 越界 |
| `%` `%-` `%5` `%.%10000s` | **空串** | 说明符残缺 / 数字 > 9999 |

「空串」= 原版 `GetShowName` 的 `except` 分支同效（`Result` 保持空串）。

**登记不改的边界**（落白名单 D-22，不在本卡五模板范围）：

1. 原版是 AnsiString（GBK 字节），精度截断 / 宽度补白按**字节**计；本实现按 Unicode 字符计——
   只在「带显式精度/宽度 **且** 名字含多字节字符」时分叉（原版会把一个汉字截成半个字节，属垃圾
   输出，不复刻；现网五模板无宽度/精度 ⇒ 不可达）。
2. 原版 `HumanShowName` 的拼装用大小写不敏感的 `AnsiReplaceText`，.NET 是大小写敏感的
   `Replace`——`HumanShowName` 的 `%chrname` 等是 `Replace` 不是 `Format`，两种模式都保持
   现行 `.replace` 语义。
3. 原版先算师徒再算亲爱的、C# 相反——只在「两者同时抛错」时影响哪条异常先触发，结果同为空串。

## 5. 验收（证据目录 `E:/UserTemp/name-template-format-evidence/`）

| 项 | 判据 | 用例 / 证据 | 结果 |
| --- | --- | --- | --- |
| T1 默认模式 | `show_name_matches_deployed_config_and_golden_42` 原样不动且绿 | 源码零改动（`git diff` 不含其行）；`green-name-tests.log` | 绿 |
| T2 delphi 模式 | 现网五模板 + `ShowRankLevelName=1`，`show_name("bot")` == 手写期望 | `show_name_delphi_mode_matches_original_server_semantics`（期望是字面量，不取自被测函数输出） | 绿 |
| T2 帧面 | `sm_username` 线缆体、玩家 `turn_pair` 名尾随之变化 | `delphi_mode_name_flows_into_sm_username_and_turn_name_tail`（期望帧由独立写出的名字字面量直接喂帧构造器） | 绿 |
| T3 牙 | 同一用例两种模式都断言；红检 | 变异 A（模式写死 `dotnet_format_1`）⇒ 四颗 delphi 牙全红 rc=101（`mutA-dotnet-hardcoded.log`）；变异 B（写死 `delphi_format_1`）⇒ T1 + 默认面牙红 rc=101（`mutB-delphi-hardcoded.log`）；还原后 rc=0 | 绿 |
| T4 异常模板 | `%d` 配字符串实参、第二个 `%s` 等 ⇒ 空串，五模板同一规则 | `show_name_delphi_mode_abnormal_templates_yield_empty_name`（21+4 个异常模板 × 五个位置） | 绿 |
| 边界 | `%%` / 花括号 / 宽度 / 精度 / 索引 0 / 无说明符，对照默认模式 | `delphi_mode_format_boundaries_and_dotnet_contrast` | 绿 |
| 开关取值 | 未设 / 空串 / 其它值 = 现状；恰等于 `delphi` 才启用 | `name_template_format_switch_value_mapping`（纯函数 `from_env_value`，不碰进程环境） | 绿 |
| 普查 | 全仓对字面 `%s` 玩家名的依赖 | 见 §6 | 既有用例改动 0 |
| 门禁 | fmt / clippy -D warnings / msgcodegen / 全量 workspace | 见 §7 | — |

## 6. 普查：对字面 `%s` 玩家名的依赖（结论：无影响，既有用例改动 0）

| 命中 | 归类 | 结论 |
| --- | --- | --- |
| `enter.rs` 的 T1（`show_name_matches_deployed_config_and_golden_42`） | 断言**默认模式**输出 `%s\\\` | 无影响（默认逐字节不变；源码未改） |
| `strings.rs` 的 `parses_deployed_get_show_name_keys` | 断言配置**值**（`rank_level_name() == "%s\\"`） | 无影响（配置键值不变） |
| `lib.rs` / `crates/script` 的 `SENDMSG` / `LINEMSG`：`%s`→玩家名、`%d`→NPC 名 | NPC 文本模板，用的是原始 `ChrName`，不是展示名 | 无影响（另一套机制） |
| `gmcmd.rs` 的 `Q_SHOW_USE_ITEM_LITERAL`（`%s[%s]IDX[%d]…`） | 字面格式串（.NET 不认识 `%s`） | 无影响 |
| `db.rs` 的 `DATE_FORMAT('%Y-%m-%d %H:%i:%s')`、login-gate/sel-gate 的 `%scope` 注释 | SQL / 注释 | 无影响 |
| 金标与夹具 | 全仓帧比较金标**无**内嵌 `%s\` 名字节；只有 `fixtures/serverconf/nondefault/String.conf` 的 `RankLevelName=%s\` 是配置数据（+ 两张无关截图 PNG 的巧合字节序） | 无影响 |
| `tools/probe/mir2_probe.py` 的 `actor_show_name`、`tests/parity/world/client-e2e-enter-gaps-20261013/check_appearance_pairs.py --expect-names` | 消费怪 / NPC 名（`filter_show_name` 路径） | 无影响 |
| `tests/parity/m3/window-20261023/judge_login.py` | 只数帧 42/657 条数，不看名内容 | 无影响 |
| `src/BotSrv` | 无名模板依赖（`boShowName` 是掉落物标志） | 无影响 |
| 总监证据里的 `logon {"name": "%s"}` | 打印方不在服务端仓（客户端无头探针侧） | 不属本仓；开关生效后其输出变为真名 |

## 7. 门禁与交付件（证据目录 `E:/UserTemp/name-template-format-evidence/`，rc 一律落日志文件、不接管道）

| 门 | 命令（在车道 head、`mir2-rs/` 下） | 结果 |
| --- | --- | --- |
| fmt | `cargo fmt --all -- --check` | rc=0（`fmt-pre.log`） |
| msgcodegen | `cargo run -p msgcodegen -- --check` | `OK: 604 条常量`，rc=0（`msgcodegen.log`） |
| 全量测试 | `cargo test --workspace -j 4` | **rc=0**：165 个套件全 ok、`passed=4950 failed=0 ignored=279`（`cargo-test-workspace.log`） |
| clippy（本卡写集） | `cargo clippy --workspace --all-targets -j 4 -- -D warnings` | **rc=101，但红点全部是 db-srv 的既有问题**（见下），本卡写集的 `game-svr`（lib + lib test + 集成测试目标）与 `mir2-world-bevy` 等**零告警** |

**clippy 的既有红（不是本卡引入，如实登记）**：现网 rev 上 `bins/db-srv/` 本身过不了
`clippy -D warnings`——`db-srv (lib)` 与 `(lib test)` 各 12 个 error，共 6 类 lint
（`dead-code`、`clippy::too-many-lines`、`clippy::cast-possible-truncation`、
`clippy::redundant-closure-for-method-calls`、`clippy::needless-option-as-deref`、
`clippy::manual-checked-ops`）。取证：

- `git diff --stat <现网 rev> -- mir2-rs/bins/db-srv` 为空 ⇒ db-srv 源码与基线逐字节相同；
- `--keep-going` 跑法下（`clippy-keepgoing.log`）除 db-srv 外的工作区成员全部被 lint 且零告警；
- `mir2-server` 依赖 db-srv、上面两种跑法都到不了它 ⇒ 另做了一次 scratch 检查：临时在 db-srv
  加一行只降上述 6 类的 crate 级 allow，再跑 `cargo clippy -p mir2-server --all-targets -- -D warnings`
  ⇒ rc=0（`clippy-mir2-server-scratch-dbsrv-allowed.log`），随后还原（db-srv 零 diff）。
  为确认该调用确实 lint 了 mir2-server，先放过一个必中的 style 违例做探针 ⇒ clippy 报在
  `mir2-server (bin "mir2-server")` 与 `(bin test)`（`probe2-mir2-server-linted.log`），探针已还原。
- 本卡**不动 db-srv**：车道要交付「现网 rev + 仅本卡」的 `mir2-server.exe`，改 db-srv 会破坏单变量。
  db-srv 的 clippy 清理建议另立一笔（master 侧是否已清，并入时顺带核对）。

**附带跑的三道登记类门**（不在派工单清单内，供参考）：

- `tools/whitelist/t_reservation_gate.py check` ⇒ GREEN（`T_RESERVATION_GATE GREEN`，rc=0）；
- `tools/hygiene/docs_anchor_gate.py --prose --base <现网 rev>` ⇒ GREEN（新增行无 `path:line` 锚，rc=0）；
- `tests/parity/m3/whitelist_anchor_gate.py check` ⇒ rc=1，红点是**基线既有**的 3 条行号锚漂移
  （D-13 / T-47 / T-192）——拿现网 rev 的 `whitelist.md` 原件跑同一门得到同样 3 条
  （`whitelist_anchor_gate.base.log`）；D-22 条目零命中（本条只用符号锚）。

**交付件**：release `mir2-server.exe` 由**车道最终 head**（含本卡的提交）构建，
`CARGO_TARGET_DIR` 用车道自己的目录（不写主检出共享的 `target\release`——现网栈正在那里运行）。
构建戳取 `git rev-parse HEAD` 与 `git status --porcelain` 非空行数 ⇒ exe 自报
`rev=<车道 head 40 位> dirty=0`。`--version` 原文与启动日志探针证据见
`version.txt` / `startup-probe-*.log`，exe 路径在交件消息里给（exe 留在原处不删）。

**启动日志探针的做法**（不碰现网栈）：把现网 `Server.conf` / `String.conf` 复制到隔离目录，
`Server.conf` 的全部网络端点改指**关闭的本机端口**（DBPort / IDSPort / MsgSrvPort / GatePort /
MySQL 连接串），再分别以「未设开关」「`delphi`」「`DELPHI`」起 `mir2-server.exe game-svr <conf>`，
抓启动日志后按 PID 终止（终止前核对 PID 的可执行文件路径是车道的 exe）。

## 8. 并入 master 的说明

车道基于现网 rev（master 的祖先，落后 310 提交）。master 的 `enter.rs` 自现网 rev 起有增量；
并入是否干净以总监合并时的 merge 结果为准（本卡只动 `show_name` 函数体三行调用、其上方新增
一个私有函数、文件头一行 `use`、测试模块新增；`strings.rs` 的 `StringConf` 尾部加一个字段；
`lib.rs` 的 `String.conf` 加载点）。master 上若 `show_name` / `StringConf` 结构有变，需复核
模式分派仍覆盖全部 `Format` 调用点。

**合并结果（2026-12-05）**：上述并入已发生——合并提交 `03283f033c6b02880f65c6bc720834c3c4e6da0b`
（`--no-ff`，零冲突），其树与合并前的试并树逐哈希相同；合并头五门禁全绿（`cargo test --workspace`
165 套件，passed=5019 failed=0 ignored=376），09:18 快进进 master 并推 walgit 与 origin。试并时核过：
`show_name` 三处调用点全被模式分派覆盖、`StringConf` 无遗漏构造。
