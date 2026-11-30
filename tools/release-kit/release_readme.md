# mir2-server 服务器端发布包

包名：`mir2-server-<yyyymmdd>-<master短sha>.zip`（本包构建自 master `0cbab4298`，release profile）。

## 包内容

| 路径 | 内容 |
| --- | --- |
| `mir2-rs/target/release/*.exe` | 全套服务端二进制（release）：mir2-server（单二进制多角色统一入口）、game-svr、db-srv、login-srv、login-gate、sel-gate、game-gate |
| `M2GameSvr/` | game-svr 主配置（Server.conf，生产口径 TestServer=TRUE/TestServerUserLimit=3000/SoftVersionDate=20020522）+ Envir/（脚本与表清单）+ Map/（MapInfo 引用的 314 张地图，最小集）+ Castle/ |
| `DBServer/` | db-srv 配置（dbsvr.conf：6000 取档存档面 / 5100 选角面 / 5700；ConnctionString → mir2_db） |
| `LoginSrv/` | login-srv 配置（config.conf：5500/5600）+ AddrTable.txt（客户端选服路由） |
| `LoginGate/` | login-gate 配置（config.conf） |
| `SelGate/` | sel-gate 配置（config.conf：ServerPort0=5100、GatePort0=7100） |
| `RunGate/` | game-gate（运行网关）配置（config.conf：7200/7201/7202） |
| `sql/` | 三库建表+种子（mir2_account / mir2_data / mir2_db）+ migrations |
| `tools/` | 起停脚本（start/stop/preflight，未修改副本）+ account_provision.ps1（账号供给，account 与 account_protection 两表同写） |
| `MANIFEST.sha256` | 每文件一行 sha256（含自身行）；自身行哈希 = 整文件字节内容中把自身行哈希位替换为 64 个 `0` 后的 sha256（自哈希无不动点的可验证约定）。校验脚本见下 |

角色 exe 与目录对应：game-gate.exe = RunGate（运行网关；同一二进制、独立 config.conf）。
调度器 `mir2-server <role>` 单二进制可拉起全部角色；推荐用随包起停脚本（见下）。

## 前置条件

1. **MySQL / MariaDB**（127.0.0.1:3306，root 空密码或自改 ConnctionString）：
   ```sql
   CREATE DATABASE mir2_account; CREATE DATABASE mir2_data; CREATE DATABASE mir2_db;
   ```
   然后逐库导入：
   ```sh
   mysql mir2_account < sql/mir2_account.sql
   mysql mir2_data   < sql/mir2_data.sql
   mysql mir2_db     < sql/mir2_db.sql
   ```
2. **端口占用**：5000(game-svr)/5100+5700(db-srv 与 sel-gate 上游)/5500+5600(login-srv)/
   7000(login-gate)/7100(sel-gate)/7200-7202(RunGate) 需空闲。
3. **操作系统**：Windows x64（二进制为静态链接 Rust，无需额外运行库）。

## 账号面口径（自包含）

包内 `LoginSrv\config.conf` 的账号库连接已改为**本机 mir2_account**（`server=127.0.0.1;
uid=root;pwd=;database=mir2_account`）——与 Server.conf（mir2_data）/dbsvr.conf（mir2_db）
同一自包含口径；部署件原指共享远端账号库（10.10.0.199/Mir2），分布式部署时改回共享库即可
（登录面 INNER JOIN account_protection 的语义不变）。

## 开号（必读：account_protection）

LoginSrv 用 `account INNER JOIN account_protection` 语义——**只写 account 表不写
protection 表的账号无法登录**（报「获取账号资料出错」）。用随包脚本开号（两表同写、幂等）：

```powershell
powershell -ExecutionPolicy Bypass -File tools\client\account_provision.ps1 -Account <账号名>
# 批量：-Prefix loadbot -Count 2000
```

## 起栈（固定顺序，fail-closed）

```powershell
powershell -ExecutionPolicy Bypass -File tools\m2-acceptance\start_mir2_server.ps1 `
    -Root <本包解包根> -RequireRelease
```

固定启动顺序（MySQL 为外部依赖，脚本不启动）：1 db-srv → 2 login-srv → 3 game-svr →
4 login-gate → 5 sel-gate → 6 game-gate；任一角色未就绪即 RED 并反向回滚已起角色。
日志在 `<LogDir>\<role>.out.log/.err.log`，pid/端口/停止序号在 `mir2-server.pid.json`。

停栈：

```powershell
powershell -ExecutionPolicy Bypass -File tools\m2-acceptance\stop_mir2_server.ps1 -Root <本包解包根>
```

## 完整性校验

```sh
# 内容文件行：sha256sum -c 逐行可验（自行按下方约定单独验）
sha256sum -c MANIFEST.sha256 2>/dev/null | grep -v ': OK$' && echo FAILED || echo CONTENT_OK
python -I -c "
import hashlib
raw = open('MANIFEST.sha256','rb').read()
zero = ('0'*64 + '  MANIFEST.sha256').encode()
mine = ('0'*64 + '  MANIFEST.sha256').encode()
self_sha = [l for l in raw.decode().splitlines() if l.endswith('MANIFEST.sha256')][0].split()[0]
probe = raw.replace(self_sha.encode() + b'  MANIFEST.sha256', zero)
print('SELF_OK' if hashlib.sha256(probe).hexdigest() == self_sha else 'SELF_FAIL')
"
```

PowerShell 5.1（无 sha256sum 时）：

```powershell
Get-Content MANIFEST.sha256 | ForEach-Object {
  $sha, $rel = $_ -split '  ', 2
  $h = [System.Security.Cryptography.SHA256]::Create()
  $fs = [System.IO.File]::OpenRead((Join-Path (Get-Location) $rel))
  $got = ([BitConverter]::ToString($h.ComputeHash($fs)) -replace '-', '').ToLowerInvariant()
  $fs.Dispose()
  if ($got -ne $sha) { Write-Output "MISMATCH $rel"; exit 1 }
}
Write-Output "MANIFEST OK"
```

## 首放建议

- **用户上限**：TestServerUserLimit=3000（生产口径缺省）；首放建议 **2000**，压稳后调 3000
  （改 `M2GameSvr\Server.conf` 的 `TestServerUserLimit` 后重启 game-svr 角色）。
- **分片**：多服分片按 DBServer 的 ConnctionString 拆 `mir2_db`（每分片一库）+ RunGate
  端口段错开（7200 段起步）；选服列表由 `LoginSrv\AddrTable.txt` 指向各分片 7100。
- **版本口径**：SoftVersionDate=20020522（客户端版本门）；改版需与客户端同步。
- GameSvr 直连存档面库名为 **mir2_data**（Server.conf 的 ConnctionString）、db-srv 取档面为
  **mir2_db**（dbsvr.conf）——两个面两个库，勿互改。
