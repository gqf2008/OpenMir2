# openmir2-launcher-name-format — 启动器参数 + 发布套件承担部署默认

> 状态：**已合并 master**（2026-12-05，openmir2-1e；总监 opc-fb 派工）。
> 合并记录：车道头 `6c2f2617b26fd70e66a771146f402e3c2022ae97` 由总监快进进 master（2026-12-05 14:32，
> 推 walgit 与 origin），合并前总监在最终头的游离 worktree 上独立复核通过（真机实证的原始输出行逐条对过）。
> 车道：`.worktrees/launcher-name-format`，分支 `card/launcher-name-format`，基线 = master `0c00069ed`。
> 不动引擎默认值，不动开关取值规则（环境变量恰等于 `delphi` 才启用）；不重启现网栈。

## 1. 背景与目标

引擎默认仍是 `dotnet`（参考服务端 C# oracle 口径）。现网靠总监手工设环境变量 `MIR2_NAME_TEMPLATE_FORMAT`
启用 `delphi`：机器重启、或别人照 README 起栈，就会回到字面量 `%s` / `%d`。本卡让「部署默认 = 原版语义」
由**发布套件**承担，并且让「实际生效值」可机判。

| 项 | 范围 |
| --- | --- |
| (a) 启动器 `tools/m2-acceptance/start_mir2_server.ps1` | 新增 `-NameTemplateFormat dotnet\|delphi`，缺省 `dotnet`；取值时向 game-svr 子进程注入 `MIR2_NAME_TEMPLATE_FORMAT`；打印参数值；从 game-svr 启动日志读回生效值，对不上判红；帮助文本写明 `-ServerExe` 与 `-RequireRelease` 互斥 |
| (b) 发布套件 `tools/release-kit/` | 包内启动包装固定传 `-NameTemplateFormat delphi`（可被显式参数覆盖）；README 首条命令是它；部署自检读 game-svr 日志行，不是 delphi 就失败 |

## 2. 设计决定

1. **参数是权威值，不看调用方环境变量**（与 `-Seed` 的「环境变量回退」不同）。理由：总监 B 案的依据是
   「启动器是对拍 / 窗口脚本的公共入口，缺省必须等于 oracle 口径」——若回退到调用方环境，机器级环境变量
   会把对拍轴悄悄带偏，判据 ①「不传参 ⇒ dotnet」也不成立。代价（已向总监点明）：此前靠环境变量 +
   不传参起栈的部署方式，从本卡起不再启用 `delphi`，必须走启动包装或显式传参。
2. **只给 game-svr 注入**：只有它消费该变量（`String.conf` 加载点）。注入借助启动器既有的
   `Start-ChildProcess -ChildEnv`：`Start-Process` 返回后立即恢复启动器自身环境（子进程已拿到自己那份）。
3. **读回在 game-svr 端口就绪之后**：那一行在 game-svr 绑端口之前就已写出；留 5 秒窗口应对落盘 / 被占用的
   瞬时情况。读不到（例如二进制早于头顶名字卡）或与参数不符 ⇒ 走启动器既有的 fail-closed 路径
   （RED + 反向回滚已起角色 + 退出 1）。本次 `-Roles` 不含 game-svr ⇒ 打印 `SKIPPED`。
4. **匹配只用 ASCII 正则**（字母串 + 若干非 ASCII 字符 + 字面 `MIR2_NAME_TEMPLATE_FORMAT=` + 回显值），
   不依赖脚本 / 控制台编码；模式词与回显值都必须逐字符等于期望。
5. **非法取值不猜**：只认字面 `dotnet` / `delphi`（大小写敏感、不 trim、空串也不行）⇒ RED + 退出 2。
   与引擎「恰等于 delphi 才启用」同口径。
6. **启动器缺省不变、包装承担部署默认**：启动器是发布包里的未修改副本（逐字节）；启动包装
   `tools/release-kit/start_server.ps1` 固定传 `delphi`，起栈后调 `tools/release-kit/verify_deploy.ps1`
   （缺省 `-Expect delphi`）。显式改成 `dotnet` 时栈能起来，但部署自检会失败并点名——部署默认被关闭必须可见。
7. **只用 .NET、不用模块命令**（`Get-FileHash` 等）：从 pwsh 7 / Git Bash 起时 `PSModulePath` 可能被污染。
   三个脚本在 Windows PowerShell 5.1 与 pwsh 7 下均通过语法解析。
8. **打包脚本的 `--selftest` 登记进工具门**：`tools/hygiene/tool_selftest_gate.py` 的 `REGISTRY` 新增
   `release_kit`（`package_server.py --selftest`）。门内条数因此 81 → 82，清点 86 → 87；
   `docs/real-machine-window-plan-20261025.md` 的两处活锚同步改为 82 / 87 = 82 + 5 + 0。
   （注：基线上这两处写的是 80，与实况 81 不符——总监已另派会话修；本卡按本卡头上的实况写，
   不是放宽判据。合并顺序不同时以合并结果树上的 `len(REGISTRY)` 为准。）
9. **读回无条件；新启动器起不了旧 exe**（总监 2026-12-05 要求写明）：缺省（dotnet）与 `delphi` 都要求从
   日志读到那一行。早于「头顶名字卡」的服务端二进制（master 上早于 `03283f033`、现网线上早于
   `778cb7238` 的构建）不打印这一行 ⇒ 新启动器起它们会 RED + 回滚 + 退出 1。**回滚到旧 exe 必须连同
   旧启动器 / 旧发布包一起回滚。** 实证：判据 ⑤ 的反例就是用 rev `294920562` 的 exe 起栈。
10. **两处判定的数据来源各自写明**：数据源是 game-svr **进程自己**在启动时写的 stdout（加载 `String.conf`
    之后的一行 INF，早于监听端口），由启动器的 `Start-ChildProcess` 重定向到 `<LogDir>\game-svr.out.log`。
    启动器读回 = 启动器自己读该文件、用 `Test-NameTemplateLine` 解析；部署自检 = `verify_deploy.ps1`
    自己读同一文件、用另一份相同的正则解析。两处不互相调用、不共用解析结果——是对同一数据源的两次
    独立读取，不是互为佐证。
11. **自检失败不自动停栈**：启动包装在部署自检失败时保留正在运行的栈并给出停栈命令（停不停由人决定）。
12. **读法必须是 `FileShare.ReadWrite` 的显式打开**（总监 2026-12-05 预审对现网日志实测抓出）：栈还在运行时
    game-svr 的 stdout 句柄仍在被写，`ReadAllText`（`FileShare.Read`）必抛共享冲突。首版两处都用
    `ReadAllText`——离线拿已关闭的文件测是绿的，任何真机起栈却都会 RED + 回滚。已改为 `Read-SharedText`
    （启动器）与同形的显式打开（自检），IO 异常转成明确结论（启动器重试到截止仍读不到 ⇒ RED；自检 ⇒
    明确行 + 退出 2）。离线层补了「子进程持有写句柄时读得出来」的正例与「改回 `ReadAllText` 必红」的牙。

## 3. 写集

| 文件 | 改动 |
| --- | --- |
| `tools/m2-acceptance/start_mir2_server.ps1` | 参数、校验、`Test-NameTemplateLine` / `Get-NameTemplateEffective`、只给 game-svr 的环境注入、就绪后读回、`NAME_TEMPLATE_FORMAT` / `NAME_TEMPLATE_EFFECTIVE` / `WHATIF_NAME_TEMPLATE_FORMAT` 输出行、帮助文本（含互斥说明与示例） |
| `tools/release-kit/start_server.ps1`（新） | 启动包装 |
| `tools/release-kit/verify_deploy.ps1`（新） | 部署自检 |
| `tools/release-kit/package_server.py` | 装配拆成 `build_package` / `write_manifest`；`SCRIPTS` 收两个新脚本；`--selftest`（离线合成夹具，21 条断言） |
| `tools/release-kit/release_readme.md` | 首条启动命令换成启动包装；裸启动器那条标注「不带该参数 = 参考服务端口径，玩家名字会是字面量 `%s`」；关闭方法；部署自检用法；互斥说明；包内容表加一行 |
| `tools/hygiene/tool_selftest_gate.py` | `REGISTRY` 登记 `release_kit` |
| `docs/real-machine-window-plan-20261025.md` | 两处「工具门 N 项」活锚 80 → 82、清点 85 → 87 |

## 4. 判据（每条带反例）

| # | 判据 | 反例 | 证据 |
| --- | --- | --- | --- |
| ① | 不传参 ⇒ 日志行是 dotnet | 会话环境变量设了 `delphi` 时仍应是 dotnet（参数是权威值） | 真机：`NAME_TEMPLATE_FORMAT dotnet`，读回 `NAME_TEMPLATE_EFFECTIVE dotnet（…=dotnet）`，rc=0 |
| ② | 传 delphi ⇒ 是 delphi | — | 真机：读回 `NAME_TEMPLATE_EFFECTIVE delphi（…=delphi）`，rc=0；部署自检 rc=0 |
| ③ | 传非法值 ⇒ 报错退出，不猜 | `DELPHI`（大小写不同）⇒ 退出 2，不起任何进程 | 真机：rc=2，点名 `RED: -NameTemplateFormat`；端口全空、无 pid 文件 |
| ④ | 发布套件产出的启动包装默认带 delphi | 显式 `-NameTemplateFormat dotnet` ⇒ 输出 dotnet；包装缺省被改成 dotnet ⇒ selftest A1–A4 红 | selftest 27/27 + 变异 M1 / M4 / M5；真机：真实装配的包（1007 个文件）上启动包装 `-WhatIf` ⇒ delphi，真起 ⇒ `DEPLOY_CHECK OK` |
| ⑤ | 日志行与参数不符 ⇒ 红 | 二进制早于头顶名字卡（rev `294920562`，没有那一行）⇒ 启动器 RED + 回滚 + 退出 1；部署自检对 dotnet 日志 ⇒ 退出 1 | 真机：旧二进制起栈 ⇒ game-svr 端口就绪后读不到 ⇒ RED 点名 ⇒ 启动器回滚，rc=1，端口全空；部署自检对 dotnet 日志 ⇒ rc=1；启动包装显式 dotnet ⇒ 栈起来但 rc=1 + `DEPLOY_CHECK FAILED` |

离线层已跑（证据目录 `E:/UserTemp/launcher-name-format-evidence/`）：

- `python -I -B tools/release-kit/package_server.py --selftest` ⇒ `RELEASE_KIT_SELFTEST PASS 27/27`，rc=0
  （`selftest-release-kit.3.log`）。覆盖：包装缺省 delphi（静态 + `-WhatIf` 行为）、dotnet 覆盖、`DELPHI`
  非法值退出 2、README 首条命令、MANIFEST 逐行可验 + 自指、启动器原样副本且缺省 dotnet、部署自检三态
  （delphi ⇒ 0 / dotnet ⇒ 1 / 无该行 ⇒ 1 / 缺目录或文件 ⇒ 2）、幂等保护；以及 **G：起一个持有写句柄的
  子进程**（`Start-Process -RedirectStandardOutput` 落那一行日志，与启动器留给 game-svr 的句柄同形），
  子进程存活期间部署自检读得出来（G1）、启动器的读回函数（从源码原样抠出）读得出来（G2）、同一行按
  另一个期望判即红（G3）。
- 自测的牙（`teeth-summary.log`）：七组变异各被咬中、还原后 sha256 一致——M1 包装缺省改 dotnet ⇒ A1–A4 红；
  M2 README 把裸启动器放首位 ⇒ B1 / B2 红；M3 自检正则改坏 ⇒ E1 红；M4 `SCRIPTS` 不收包装 ⇒ A0 红；
  M5 包装把传参写死 dotnet ⇒ A3 / A4 / A6 红；**M6a 启动器读法改回 `ReadAllText` ⇒ G2b 红；M6b 自检读法
  改回 `FileShare.Read` ⇒ G1 红**。
- `tool_selftest_gate.py --inventory` ⇒ 清点 87、门禁内 82、出域 5、未分类 0，rc=0。

真机层（私有栈，备用端口 15xxx / 17xxx，测试库）待机器窗口：见 §6。

## 5. 输出行约定（供人工 / 脚本读取）

| 行 | 含义 |
| --- | --- |
| `NAME_TEMPLATE_FORMAT <dotnet\|delphi>` | 启动器将采用的参数值（`-WhatIf` 与实跑都打印） |
| `NAME_TEMPLATE_FORMAT_NOTE …` | 注入对象、权威值口径、恢复时机 |
| `WHATIF_NAME_TEMPLATE_FORMAT game-svr 将注入 MIR2_NAME_TEMPLATE_FORMAT=<值>` | `-WhatIf` 计划行 |
| `NAME_TEMPLATE_EFFECTIVE <mode>（日志回显 MIR2_NAME_TEMPLATE_FORMAT=<值>）` | 实跑读回的生效值 |
| `NAME_TEMPLATE_EFFECTIVE SKIPPED（本次未起 game-svr，无读回）` | 本次 `-Roles` 不含 game-svr |
| `DEPLOY_CHECK OK（game-svr 生效的名字模板占位符语义 = delphi）` | 部署自检通过 |
| `DEPLOY_CHECK FAILED: …` | 部署自检不通过（生效值不是期望，或日志里读不到） |

## 6. 真机证据与门禁（2026-12-05，证据目录 `E:/UserTemp/launcher-name-format-evidence/`）

**环境**：备用端口私有栈——`alt_port_profile.py generate --deploy`（默认 `--db-mode test`，连 `mir2_test_*`
测试库）从现网部署根只读复制出 `E:\UserTemp\launcher-name-format-private-root\alt-deploy-root`
（15xxx / 17xxx）；启动器一律带 `-PortsProfile` 指向该根里的 `alt-port-profile.json`（不带就按标准端口判忙检，
看到现网栈即 fail-closed 拒起）。现网端口与现网库未被触碰；私有根用完保留（不删）。
驱动是 `window_ab.ps1`（每次调用一个独立的 Windows PowerShell 5.1 子进程，rc 取进程退出码），逐条判据在
`window-summary.txt`。

| 判据 | 实际输出摘录 | rc |
| --- | --- | --- |
| ① 不传参（会话环境变量设 `delphi`） | `NAME_TEMPLATE_FORMAT dotnet`；`NAME_TEMPLATE_EFFECTIVE dotnet（日志回显 MIR2_NAME_TEMPLATE_FORMAT=dotnet）`；六角色 `CORE_UP` | 0 |
| ① 的部署自检（反例） | `DEPLOY_CHECK FAILED: … = dotnet（回显 dotnet），期望 delphi` | 1 |
| ② `-NameTemplateFormat delphi` | `NAME_TEMPLATE_EFFECTIVE delphi（日志回显 MIR2_NAME_TEMPLATE_FORMAT=delphi）`；自检 `DEPLOY_CHECK OK` | 0 / 0 |
| ③ `-NameTemplateFormat DELPHI` | `RED: -NameTemplateFormat 非法：'DELPHI'（…不猜）`；未起任何进程 | 2 |
| ⑤ 旧二进制（rev `294920562`）+ delphi | game-svr 端口就绪后 `RED: 读不到 game-svr 的「名字模板占位符语义」生效行（… -NameTemplateFormat delphi）` ⇒ `RED: 回滚已启动角色`；该二进制的日志里确无那一行 | 1 |
| ④ 发布包启动包装 `-WhatIf` | `NAME_TEMPLATE_FORMAT delphi`；`WHATIF_NAME_TEMPLATE_FORMAT game-svr 将注入 MIR2_NAME_TEMPLATE_FORMAT=delphi` | 0 |
| ④ 发布包启动包装真起（缺省） | `LAUNCHER_RC 0`；读回 delphi；`DEPLOY_CHECK OK（game-svr 生效的名字模板占位符语义 = delphi）` | 0 |
| ⑤ 启动包装显式 `-NameTemplateFormat dotnet` | 栈起来（读回 dotnet）但 `DEPLOY_CHECK FAILED`（包装不自动停栈，由驱动停） | 1 |

- 运行时判据 33 条通过 30 条；3 条红（①-c / ②-c / ④-e）是**驱动的整行匹配没算上行尾括注**，产品输出本身正确
  （见上表摘录）；用修正后的判据对同一批日志重判 3/3（`window-eval.txt`）。原判据表 `window-summary.txt` 原样保留。
- 起停：私有栈起 6 次、停 5 次、启动器自己回滚 1 次。其中一次是驱动读输出时踩了同一个共享冲突
  （驱动自己也持有重定向句柄）崩了、没走到停栈——栈随后用停栈脚本按 pid 文件正常停掉（game-svr graceful）。
- 发布包：从该私有根真实装配（`package_server.py`，1007 个文件，含启动包装与部署自检；装配根用目录联接
  把 `DBSrv` 对齐成打包脚本要求的 `DBServer`）。包内 login-srv 实际选用的是 `logsrv.conf`（测试库；启动器
  候选序在前），未被用到的 `config.conf` 保持打包脚本的原样口径。
- 实证过程中夹具暴露并补掉的一个真实缺口：启动包装原先不透传 `-PortsProfile`（已补，见提交）。

**门禁（车道头）**：fmt / msgcodegen / `cargo test --workspace` / clippy / 文档锚门、预约门、whitelist 锚门
（基线既有 4 条）、工具门全量——各 rc 与计数在交件报告里给；本卡只动 `tools/` 与 `docs/`，Rust 源与
master `0c00069ed` 逐字节相同。
