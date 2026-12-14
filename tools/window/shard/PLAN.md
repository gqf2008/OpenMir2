# B5 分片窗口执行计划（卡 openmir2-shard-mapid-ownership 的 R 窗口）
> **状态（2026-12-14 合并时补）**：本窗口已于 2026-12-12 执行，rig = `a71afad1`（B5 卡 status `94967ea3` 引用）；本文件为**当时时点**的执行计划，基线 `cd356ec6d` 是历史值，不作为当前 master 承诺。

> 规则来源：`docs/shard-runtime-20261116.md` §5/§6.4、卡面 acceptance、总监 2026-12-12 派工。
> 本文件是**离线准备**产物；窗口放行前不得起栈、占端口、跑构建。

## 0. 钉住与身份

- 基线 master：`cd356ec6d96aac4a70e4a3a1e3facd780b704744`（prep 时点；起窗前再 `git -C <repo> rev-parse master` 复核，
  若已前进先报总监，不自行换基）。
- 构建（窗口放行后）：`mir2-rs/` 下 `cargo build -p game-svr` 或统一 `mir2-server`（按窗口用栈需要），
  私有 `CARGO_TARGET_DIR=E:/cargo-target-b5` + `CARGO_PROFILE_DEV_DEBUG=0` + `CARGO_BUILD_JOBS=4`。
- 证据根：`E:/UserFleet/evidence-windowB5-shard-20261212/`。

## 1. 判据

1. **N=1 零变化**：同一构建，`MIR2_SHARDS` 未设 与 `MIR2_SHARDS=1` 两条臂的 game-svr stdout，
   剥每行开头 12 位 `HH:MM:SS.mmm` 后：顺序敏感 SHA256 相等 **且** 行多重集 SHA256 相等。
   起窗小时 ∈ {4,15} ⇒ 工具报 `NOT_COMPARABLE`（rc=2），不得当产品差异判红；13:00 段不受影响。
2. **N>1 归属 fail-closed**：`MIR2_SHARDS=2 MIR2_SHARD_MAP_GROUPS="1:<被测图>;0:*"` 下，
   ① 启动行「世界分片：MIR2_SHARDS=2」「shard 1 已划分 …」在场；
   ② 被测角色进图出现「进世界失败 ChrName:<chr>…MapNotInShard」；
   ③ **不得**出现该角色的「进世界 ChrName:<chr> CurMap:…」成功行（stub 上禁止实体）。

## 2. 端口（总监段：db 4000–6000 / game 2000–4000 / login-gate,sel-gate,game-gate 6000–9000 / login-srv 9000–10000）

`tools/window/shard/ports_b5.json`：db-srv 4600/5100/4700；game-svr 2500；login-gate 7000；sel-gate 7100；
game-gate 7200–7202；login-srv 9100/9200（+legacy RunPort 9300、DBSPort 4600）。
客户端入口（7000/7100/7200）与 `E:/MirServer` 路由文件一致，无需改路由；只改六份影子 conf 的服务间端口。

起窗前只读忙检（不起进程）：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools/window/shard/check_ports_b5.ps1
# 0=IDLE 可起；1=BUSY（打印 pid/进程）；2=剖面缺失
```

## 3. 前置门（起栈前，三条全进证据头）

```powershell
python -I -B tools/db/playerid_index_preflight.py --db mir2_test_db_r --explain
# rc=0 才起栈；rc=2 fail-closed（索引/EXPLAIN 不达）⇒ 停，报总监
powershell -NoProfile -ExecutionPolicy Bypass -File tools/window/shard/check_ports_b5.ps1
# rc=0（PORTS_B5_IDLE）才起栈
$n = @(Get-Process cargo,rustc,zig,dotnet -ErrorAction SilentlyContinue).Count
# 期望 0（无残留构建进程）⇒ 记 `BUILD_PROCS n=0`
```

证据头（`E:/UserFleet/evidence-windowB5-shard-20261212/00-preflight.txt`）记：三条命令原文 + rc + 时间戳 +
放行消息里的 `git rev-parse master` 实测值。

## 3b. 2026-12-12 实跑补记（B5 窗）

- 全栈复用 frozen 根自带 alt 剖面（15xxx/17xxx，完全在总监四段之外）⇒ 不改 conf/路由；golden 臂单独用 2500。
- `load_gate.ps1` 必须用主检出路径（worktree 缺 `src/BotSrv/bin/Release/BotSrv.exe`）。
- n2 运行期拒绝形态实际是 `拒绝进图（跨片 fail-closed，P2-2）：ChrName:… 属其它片；累计跨片进图拒绝 N`；
  `进世界失败 …MapNotInShard` 形态保留兼容。断言脚本两种形态都认，且都要求「跨片拒绝计数≥1 + 无进世界成功行」。

## 4. 影子 conf（六份，覆盖层）

```powershell
# 源只读：C# 主检出 src/{DBSrv,LoginSrv}/bin/Release/*.conf + E:/MirServer/{M2GameSvr,LoginGate,SelGate,RunGate}
python -I -B tools/window/shard/make_ports_b5.py --what-if          # 先看映射（已验 rc=0）
python -I -B tools/window/shard/make_ports_b5.py --out-dir <DEPLOY_ROOT>
# --db-mode test（默认）⇒ 三条连接串改 mir2_test_*，写后 fail-closed 扫描生产库名
```

`<DEPLOY_ROOT>` = 窗口私有部署根（`E:/UserTemp/b5-deploy-<ts>/`）：先只读复制六个角色树
（`DBSrv` `LoginSrv` `M2GameSvr` `LoginGate` `SelGate` `RunGate`），再把影子 conf 覆写进去；
或用 `tools/window/alt_port_profile.py generate --deploy` 的复制机械。**不改 `E:/MirServer`。**

## 5. 臂 A/B：N=1 golden（game-svr 单进程，不占客户端端口）

```powershell
# 臂 A：MIR2_SHARDS 未设
Remove-Item Env:MIR2_SHARDS -ErrorAction SilentlyContinue
pwsh -NoProfile -ExecutionPolicy Bypass -File tools/hygiene/n1_stdout_equivalence.ps1 `
  -BaselineExe <game-svr.exe> -FeatureExe <同一个 exe> `
  -Conf <DEPLOY_ROOT>/M2GameSvr/Server.conf -Port 2500 `
  -DurationSeconds 20 -OutDir E:/UserFleet/evidence-windowB5-shard-20261212/armA
# 期望 rc=0（GREEN）或 rc=2 NOT_COMPARABLE（仅小时 4/15）

# 臂 B：MIR2_SHARDS=1
$env:MIR2_SHARDS = '1'
...同命令... -OutDir .../armB
```

```powershell
python -I -B tools/window/shard/golden_compare.py `
  --a E:/UserFleet/evidence-windowB5-shard-20261212/armA/feature.stdout.txt `
  --b E:/UserFleet/evidence-windowB5-shard-20261212/armB/feature.stdout.txt `
  --json
# rc=0 逐字节等价；rc=2 不等价（打印 first_diff/context/multiset 差异）
```

> n1 工具产物固定为 `<OutDir>/baseline.stdout.txt` 与 `<OutDir>/feature.stdout.txt`（pid 差异由工具自身掩码）；
> 两条臂必须用**同一个 exe**、同一份 conf；`MIR2_SHARDS` 通过父进程环境继承。
> 臂内 baseline/feature 是同 exe 的两次运行——臂间对照取各臂的 `feature.stdout.txt`。

## 6. 臂 C：N>1 归属 fail-closed（全栈）

1. 查被测角色的地图名（只读 DB：`mir2_test_db` 的 `characters` 表 `Map` 列；或直接取 bot 起始图）。
   `MIR2_SHARD_MAP_GROUPS="1:<该图>;0:*"`（显式名先分；`*` 拿其余）。
2. 起栈（环境继承 `MIR2_SHARDS`）：
   `start_mir2_server.ps1 -Root <DEPLOY_ROOT> -PortsProfile tools/window/shard/ports_b5.json`
   （`$env:MIR2_SHARDS='2'`，`$env:MIR2_SHARD_MAP_GROUPS='1:<图>;0:*'`）。
3. 驱动一个假人登录并尝试进图（`tools/botload/load_gate.ps1 -Tiers 1` 或窗口约定驱动），
   收 game-svr 日志（`<LogDir>/game-svr.*.log`/`out.log`）。
4. 断言：
   ```powershell
   python -I -B tools/window/shard/assert_shard_ownership.py `
     --log <game-svr log> --mode n2 --chr <角色名> --json
   # rc=0 过；2 失败（拒绝缺失 / 出现进世界成功行 / 启动行缺失）
   ```
5. 对照臂：拆栈后 `MIR2_SHARDS` 未设重起同样的登录（或复用臂 A 的 game-svr 日志 + 假人），
   `--mode n1` 断言「无分片行 + 正常进世界」，证明拒绝不是登录坏了。

## 7. 时间预算（窗口 12:20–13:10，约 40–50 分钟）

| 段 | 预计 |
| --- | --- |
| 构建/身份复核（private target） | 8–12 min（复用已有二进制则 1 min） |
| 前置门 + 忙检 + 影子 conf | 3 min |
| 臂 A + 臂 B（各 20s 起栈 + 30s 关服 + 复制） | 4 min |
| golden_compare | <1 min |
| 臂 C 起栈 + 假人 + 断言 | 8–12 min |
| 对照臂 + 收尾/证据/回执 | 10 min |

窗口档（总监 2026-12-12 顺延）：f1 的 pre 栈冻结占 11:45–12:15，B5 改为 12:20–13:10；放行单 12:15 前后发（附 master rev 实测）。驱动 = `tools/botload/load_gate.ps1 -Tiers 1`；
地图名只从 `mir2_test_db.characters.Map` 只读取用、写进证据，不整表导出。

事故分支：N=1 不等价 ⇒ 保留两侧 stdout + `golden_compare --json`，报差异行，不强行判绿；
N>1 未出现拒绝 ⇒ 保留启动行/会话行/进图行全量日志，报总监，不补写实现。

## 8. 收尾（无删除）

`stop_mir2_server.ps1 -Root <DEPLOY_ROOT>` 停栈；证据树保留；临时部署根保留（总监指令前不删除）。
