# DBSrv `GetQryChar` 三态化（Found / Missing / Error）—— 决策记录

- 卡：`openmir2-dbsrv-getqrychar-tristate`（派生自 `openmir2-dbsrv-getqrychar-failopen`）
- 日期：2026-12-08
- 层级：R（改 C# 参考实现的数据读取语义并波及 CM_QUERYCHR / CM_DELCHR 两条客户端可见路径，需真机证据）

## 1. 背景（父卡留下的已知限制）

父卡把 `GetQryChar` 从「查不到行仍 `return true`」改为 fail-closed，但 `catch(Exception) return false`
使 **DB 异常与行缺失不可区分**：两者都按「无角色」处理，区别只在日志级别。`DeleteChr` 路径上，
`DelChrSnameToLevel` 在 DB 异常时同样返回 0，`0 < DeleteMinLevel(30)` 成立 ⇒ 落 `Update` 标记删除。
行确实不存在时这是无害的自愈清理；**DB 故障时这是静默放行**。

## 2. 设计（默认不变优先）

| 态 | 触发 | 存储层日志 | 调用方语义 |
| --- | --- | --- | --- |
| `Found` | `dr.Read()` 有行 | 无 | 原路径，逐字节不变 |
| `Missing` | `dr.Read()` 为假 | `Warn "[QueryChr] GetQryChar 无行 id=…"` | 按「无角色」处理（原 warn 文案不变）；DELCHR 保持旧的自愈删除 |
| `Error` | 连接打开失败 / SQL 抛错 | `Error "GetQryChar 打开连接失败…"` / `Error "GetQryChar 异常…"` | QUERYCHR：该候选不计入列表 + Error 日志（协议仍 SM_QUERYCHR）；DELCHR：**拒绝删除**，不落 `Deleted`/`Update`，回 `SM_DELCHR_FAIL` |

API 形态（关键取舍）：

- `IPlayDataStorage` 新增 `QueryChrLookup GetQryCharState(int, ref QueryChr)`，以**默认接口实现**
  把旧 `bool GetQryChar` 映射为 `Found`/`Missing`；
- MySQL `PlayDataStorage` 覆盖该方法，区分 `Error`；旧 `bool GetQryChar` 保留并委托（旧调用方/旧牙零改动）；
- MongoDB 及其它实现**零改动**（继承默认实现，即 Missing）。`GetQryChar` 的旧签名与 SQL、字段口径不变。

为什么枚举放在 `DBSrv.Storage`：`DBSrv.csproj` 只引用 `DBSrv.Storage`，存储实现由
`AppServer.cs` 按配置名反射装载（`DBSrv.Storage.{storageName}.PlayDataStorage`），`UserService`
看不到 MySQL 项目，三态类型必须落在接口项目。

## 3. 同类读法：`PlayRecordStorage` 的 `success + null` 组合

`GetRecord` 原先不重置调用方传入的 `ref bool success`：前一条有行（`success=true`）后遇到
无行/连接失败时留下 `null + true`，调用方 `!record.Deleted` 直接 NRE（`ChrCountOfAccount` 的
`success` 在循环外声明，最易踩中）。本卡在 `GetRecord` 入口置 `success = false`，只在读到行时置真；
无行/连接失败由调用方按 `success=false` 处理。**异常仍向上抛**（未新增吞异常），行为变化仅限
消除 `null+true` 这一病态组合。

## 4. Rust 侧对照（oracle 依据）

- 三态 API 已在 Rust 侧存在：`mir2-rs/bins/db-srv/src/db.rs:705-741`，`get_query_char` 返回
  `Result<Option<QryChar>>` ⇒ `Ok(Some)`=Found、`Ok(None)`=Missing、`Err`=Error。本卡的 C# 三态
  即与之对齐。
- **决策点不一致（本卡不改 Rust）**：`mir2-rs/bins/db-srv/src/handler.rs:679-690`
  `del_chr_sname_to_level` 在 `Err` 时 `log::error` 后 `Ok(0)`，`delete_chr` 继续走「等级 0 < 30 ⇒
  标记删除」⇒ 等价于旧 C# 行为（DB 异常静默放行删除）。本次 C# 收紧为「Error ⇒ 拒绝删除」后，
  两侧在注入 DB 故障时行为将不同。
- 处置建议：为 Rust 侧调用点开 follow-up 卡（或在 parity 白名单登记该差异），本卡不触碰
  `mir2-rs/**`（卡面明示「不改 Rust 侧」）。

## 5. 回归牙与变异

- 存储层（真 MySQL，`TestProject1/DBSrvGetQryCharTristateTest.cs` 的 `…StorageTest`，`[Explicit]`）：
  Found/Missing/Error 三态 + 旧 `bool` 兼容 + 日志级别区分。
- 调用方（同文件 `…CallerTest`，桩注入，无需 DB）：
  - `QueryChr` 桩抛异常 ⇒ 回 `SM_QUERYCHR` 路径、不崩、有 Error、**无**「无角色行」warn；后续请求正常；
  - `QueryChr` 桩 Missing ⇒ 原 warn 保留（父卡牙不回退）；
  - `DeleteChr` 桩抛异常 ⇒ `Update` 调用数 = 0、有「拒绝删除」Error、不崩；换成 Missing 后旧路径照旧；
  - `DeleteChr` 桩 Missing ⇒ 旧行为（标记 `Deleted=true` 并 `Update`）。
- 变异：把 `Error` 并回 `Missing`（存储层或调用方分支）⇒ 调用方两条 Error 牙必红。

## 6. 给后续写牙的人（本机时钟注意）

本机 uptime 已过 2^31 ms，`HUtil32.GetTickCount()` 现为**负 int**。`UserService` 的限速门
（`(GetTickCount() - dwChrTick) > 200/1000`）比较的是差值；牙里构造 `SessionUserInfo` 时
`dwChrTick/dwTick34` 必须取 `HUtil32.GetTickCount()`，写死 0 或正数会被当成「超速」而走 Hacker Attack 分支。
