# 卡 openmir2-dbsrv-build-deps — DBSrv 构建产物缺存储策略 DLL 与依赖

> 状态：实现中（分支 `card/dbsrv-build-deps`，基线 master `467a0b046`，2026-12-08）。
> 卡面记录：2026-11-17 起栈实证（登记卡）。tier L（只动构建与文档，不改业务代码/协议）。
> **验收口径更正（2026-12-08，总监 opc-b9 已接受）**：卡面 acceptance 里点名 `NLog.dll`
> 是写卡当时（2026-11-17）的事实；2026-11-19 的 NLog 死依赖清理（merge `67fa1cdc6`）已把
> MySQL 插件的 NLog 包与 using 删除。本卡**不**把 NLog 放回输出（若经 MongoDB 插件的默认
> 引用会把它带回来，故 MongoDB 走 Content 拷贝），验收按
> 「`DBSrv.Storage.MySQL.dll` + `MySqlConnector.dll`（+ 部署集另两件 `DBSrv.Storage.dll`、
> `DBSrv.Storage.MongoDB.dll`）」判——**本条取代卡面 acceptance 的 NLog 一项**。

## 0. 现象与根因

- 现象：`dotnet build src/DBSrv -c Release` 后 `bin/Release` 缺 `DBSrv.Storage.MySQL.dll`
  与它的依赖 `MySqlConnector.dll`；直接起 DBSrv 报「存储策略文件不存在」/ `FileNotFoundException`。
- 根因：`src/DBSrv/DBSrv.csproj` 只引用 `OpenMir2` 与 `DBSrv.Storage`（抽象），MySQL 实现
  项目不在 DBSrv 的依赖图里 ⇒ 构建不产出、也不拷贝插件及其依赖闭包。运行时
  `AppServer.LoadAssembly("MySQL")` 按名从 BaseDirectory 反射加载插件，依赖经
  `AssemblyLoadContext.Resolving` 按名从 BaseDirectory 解析 —— 插件不在输出即启动失败。
- 历史处置：起栈时**手工 cp** 补齐（本卡要消灭的就是这一步）。

## 1. 修复（仅 1 个 csproj）

`src/DBSrv/DBSrv.csproj` 三处：

1. 加 `ProjectReference` 指向 `src/Storeages/DBSvr.Storage.MySQL/DBSvr.Storage.MySQL.csproj`。
   DBSrv **不**静态使用插件类型；引用只为让 MSBuild 把插件本体与其依赖闭包
   （`MySqlConnector` 等）拷进 `bin/<Config>`。
2. 加 MongoDB 插件的 `ProjectReference`，`ReferenceOutputAssembly=false` +
   `OutputItemType=Content` + `CopyToOutputDirectory=PreserveNewest`：部署集/印章组
   有 `DBSrv.Storage.MongoDB.dll`，但该 csproj 仍声明 NLog 死依赖（11-19 约定不动它），
   默认引用会把 NLog 带回输出 ⇒ 只拷 DLL 本体。
3. 加 `VerifyStoragePluginOutputs` 目标（`AfterTargets="Build"`，限 Release）：输出缺
   `DBSrv.Storage.MySQL.dll`、`MySqlConnector.dll`、`DBSrv.Storage.dll`、
   `DBSrv.Storage.MongoDB.dll` 任一 ⇒ **构建失败**。

## 2. 牙与变异（必须清空 bin+obj 后构建，避免旧产物伪装成绿）

| 变异 | 操作 | 期望 |
| --- | --- | --- |
| M1 | 删 MySQL `ProjectReference` | 红：目标报缺 MySQL.dll + MySqlConnector.dll |
| M2 | 删 MongoDB `Content` 引用 | 红：目标报缺 DBSrv.Storage.MongoDB.dll |
| M3 | 删 `DBSrv.Storage` 引用 | 红：编译期 CS0246（先于目标；等价覆盖第四件） |
| 还原 | 三个引用原样恢复 | 绿：四件全在，构建成功 |

- 牙不替代运行时验收：acceptance 2 要求从 `bin/Release` 直接起 DBSrv（指向测试库）通过启动。

## 3. 证据（2026-12-08 实跑，worktree `card/dbsrv-build-deps`）

- **干净构建**：清空 `bin`+`obj` 后 `dotnet build src/DBSrv/DBSrv.csproj -c Release`
  ⇒ `0 个错误`（`29 个警告` 为项目既有）；`bin/Release` 含
  `DBSrv.exe`(151552) / `DBSrv.dll`(69120) / `DBSrv.Storage.MySQL.dll`(64512) /
  `MySqlConnector.dll`(828776) / `DBSrv.Storage.dll`(12288) /
  `DBSrv.Storage.MongoDB.dll`(12288)，且**无 `NLog.dll`**。
- **M1**（删 MySQL 引用，清 bin+obj）：`rc=1`，
  `error : DBSrv 输出缺少存储策略产物：;DBSrv.Storage.MySQL.dll;MySqlConnector.dll。…`
- **M2**（删 MongoDB Content 引用，清 bin+obj）：`rc=1`，
  `error : DBSrv 输出缺少存储策略产物：;DBSrv.Storage.MongoDB.dll。…`
- **M3**（删 `DBSrv.Storage` + MySQL 引用，清 bin+obj）：`rc=1`，46 个
  `error CS0234 … 命名空间“DBSrv”中不存在类型或命名空间名“Storage”`（编译期先红）；
  `bin/Release` 无 `DBSrv.Storage.dll`。
- **还原**：fixed csproj 原样恢复后重跑干净构建 ⇒ `rc=0`、四件齐全（同上）。
- **起栈**（从该 `bin/Release` 直接起，`dbsvr.conf` 指向测试库 `mir2_bf_db`，
  端口改用 27700/27750/27760/27770）：进程存活 12s 后按 PID 停；日志含
  `[MySQL]数据存储初始化成功.`、`服务已启动成功...`；唯一 `[ERR]` 是
  `账号服务器[127.0.0.1:27760]链接失败`（本机未起 LoginSrv，与存储插件无关）；
  stderr 0 字节，无 FileNotFound。
- **docs_anchor 增量**（`--prose --base 467a0b046`）：`RESULT: GREEN`（rc=0）。

## 4. 已知坑（手工拼/影子 runtime）

- **手工 cp 三件套**会漏依赖闭包；修复后用构建输出，不要再手工拼。
- **影子 runtime 不随主构建刷新**：`E:/UserFleet/m1-stack/start-m1-stack.ps1` 的
  `Copy-Runtime` 只在目标不存在时复制 ⇒ 必须显式 `-RefreshRuntime` 并核 sha（本线卡面评论在案）。
- **DBSrv 三产物不在 m1-bin 印章体系内**（无 `DBSrv*.stamp.json`）；来源自证 = exe path +
  文件 sha + 产物内特征字面量（.NET 程序集为 UTF-16LE），mtime/大小/路径都不算证据。
- baseline：默认 m1-bin 起栈 IDS 通（起栈脚本核对口径见卡面评论）。
- 本卡**不改** `stamp-groups.psd1` 覆盖范围（那是 29 的证据面）。

## 5. 边界

- 只改 `src/DBSrv/DBSrv.csproj` 与本 docs；零业务代码、零协议、零配置语义变更。
- 其他插件（Sqlite / LocalFile）不在本卡：`AppServer` 当前只按名加载 MySQL，部署集/印章组
  只含 MongoDB 那一件。
