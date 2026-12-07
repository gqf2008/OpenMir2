# 宿主 dump 接缝：`MIR2_HOST_DUMP`（2026-12-07；卡 `openmir2-host-dump-seam`，tier L）

## 目的

死亡支真机 A/B（卡 `openmir2-monai-deathbranch-count`）把 RNG 面判为「不可比」、`ProcessRunCount`
判为「未采集」——活体窗口缺一条**默认关闭**的诊断接缝。本接缝每 tick 写一行 NDJSON：
RNG 流位置（累计取数次数 + 算法内部游标）与 `ProcessRunCount` 表快照，供窗口对拍与回归定位。

实现：`mir2-rs/bins/game-svr/src/host_dump.rs`（模块 + 牙）；接线在
`mir2-rs/bins/game-svr/src/lib.rs` 的 `HostLoop::tick_phase_rest` 段尾（区 0 与区 k 共用）。

## 开关

- 环境变量 `MIR2_HOST_DUMP` = 输出文件路径；**未设 / 空串 / 全空白 ⇒ 关闭（默认）**。
- 多区窗口的路径规则：
  - 路径含 `{zone}` ⇒ 替换为区号（例：`dump/z{zone}.ndjson` → `dump/z0.ndjson`、`dump/z3.ndjson`）；
  - 不含占位符且区号 ≠ 0 ⇒ 追加 `.zone<k>` 后缀（例：`dump/nd.json` → `dump/nd.json.zone3`）；
  - 区 0 不含占位符 ⇒ 原样使用。
- 文件以 `File::create` 打开（**截断**；一轮窗口一个文件）。打不开 ⇒ 点名 `WRN` 并关闭，
  不影响游戏逻辑（旁路仪器，不静默降级为「有导出但无产物」）。
- 每个 sim 线程（区 0、各区 k）各持一个实例；只在 game-svr 的 sim 循环里生效。

## 每行格式（NDJSON，一行一个完整 JSON 对象）

| 字段 | 类型 | 口径 |
| --- | --- | --- |
| `tick` | u64 | 宿主 tick 序号（`HostLoop.ticks`，进程启动起算，区 0 与区 k 同一个值域） |
| `zone` | u32 | 区号（区 0 = 宿主区） |
| `rng.draws` | u64 | `world.rng` 自 World 构造以来的**累计取数次数**（`RandomNumber::draws`；`random`/`random_below`/`random_range`/`next_double` 各计 1，转发入口不重复计） |
| `rng.cursor` | `[usize, usize]` | `DotNetRandom` 的算法内部游标 `(inext, inextp)`（只读；与 `draws` 一起构成「流在同一位置」的自证） |
| `rng_attack` | object | **仅在** `MIR2_RNG_ISOLATE_ATTACK` 开启时出现，字段同 `rng`（攻击路径专用流） |
| `process_run_counts` | `[[i32, i32], …]` | 非零条目快照 `[ActorId, count]`，**id 升序**（跨 dense/sparse）；0 = 无条目（与 oracle 构造缺省一致，不入表） |

行尾 `\n`；写入用 `LineWriter`（逐行 flush）⇒ 强杀进程不丢已写出的行。

样例行：

```json
{"tick":123,"zone":0,"rng":{"draws":4567,"cursor":[12,34]},"process_run_counts":[[7,2],[9,1]]}
```

## 默认关闭 ⇒ 零开销（有牙）

关闭态：`HostDump` 只持 `enabled=false` + `None` sink + 空 `String`（`capacity == 0`，无缓冲分配）；
`write_tick` **首行一次 `bool` 判别即返回**——不取时钟、不分配、不碰世界。

- 牙 `host_dump::tests::disabled_gate_short_circuits_before_sink`：关闭态 + 计数 sink，
  调 3 次 `write_tick` 必须**零字节**；把门改恒真 ⇒ 本用例红（已实测）。
- 牙 `host_dump::tests::disabled_instance_allocates_nothing`：关闭态 `sink=None`、缓冲零容量。
- 接线牙 `game_svr::tests::host_dump_tick_call_is_wired_and_both_constructors_init_it`：
  每 tick 调用点必须恰一处、在 `HostLoop::tick_phase_rest` 体内；区 0（`sim_loop` 构造）与
  区 k（`HostLoop::for_zone` 构造）都必须初始化 `host_dump`（删任一 ⇒ 红）。

## 行为中性（有牙）

开启态只读三样状态（`rng.draws()` / `rng.cursor()` / `process_run_counts`）：不抽 RNG、不写实体、
不改帧面与存档。

- **编译期**：`write_tick(&mut self, tick: u64, world: &World)` 只收 `&World` ⇒ 实现在类型层面
  拿不到可变世界，"顺手抽一次数 / 写实体"根本编译不过（不是靠自觉）。
- **运行期回归**：`host_dump::tests::dump_is_read_only_and_behavior_neutral`——同种子两世界，
  一遍每 tick 导出、一遍不导出，逐次取数必须逐值相同，`draws`/`cursor` 终值相等。该用例在
  签名为 `&World` 时无法被单行改红（类型即证据）；若将来有人把签名放宽为 `&mut World`，
  它就是第一道拦截。

## 与 `MIR2_RNG_LOG` 的关系

`MIR2_RNG_LOG` 是**逐次取数**的 TSV trace（对拍账本，落 `seq/kind/arg/result/site`）；本导出是
**每 tick 一行**的状态快照，二者互不依赖：本导出的 `draws` 计数器常驻于 `RandomNumber`，trace 关闭时
同样可用；同时开启时互不写对方的文件，本导出也不消耗 RNG。

## 真机样例（8 bot / 60s）

采集：2026-12-07 22:30–22:35，私有 Rust 栈（`mir2-server` debug，构建自本卡 head；15xxx/17xxx 端口；
部署根 = `E:/tmp/conformance/rust-root` 的副本，RunGate `GatePort*` 17600/17601/17602 → 17200/17201/17202
以与 `DBSrv/ServerInfo.txt` 路由一致；审计库 `mir2_test_*_r`）。game-svr 以
`MIR2_HOST_DUMP=E:/UserTemp/host-dump-e2e/host-dump.ndjson` 启动，8 个假人经
`tools/botload/load_gate.ps1 -Tiers 8 -HoldSec 60 -Port 17000` 进世界。

假人侧读数（`load_stats.ndjson`）：`spawned=8 login_ok=8 in_world=8 conn_refused=0 conn_lost=0
internal_errors=0`；`bots.log` 8 行「成功进入游戏」。**注**：收尾前宿主机内存紧张，load_gate 的
报告进程被系统回收（无最终 verdict 行）；dump 与「8 人在世界」时间窗重叠 ≥60s，样例口径仍成立。

dump 读数（`E:/UserTemp/host-dump-e2e/host-dump.ndjson`，sha256
`099c4d3c9d307e6c3b672de8ac7efad43f5808919e0bc44f768d34d208bacef5`）：

- 共 326 行；`tick` 1–326 **连续无缺口**，每 tick 恰一行；
- `rng.draws` 8 843 → 110 139（单调不减）；`rng.cursor` `[43,9]` → `[29,50]`；
- `process_run_counts` 非零条目峰值 1 193 条（id 升序，dense/sparse 跨段）；
- 本次未开 `MIR2_RNG_ISOLATE_ATTACK` ⇒ 各行无 `rng_attack`。

首行（`process_run_counts` 截断）：

```json
{"tick":1,"zone":0,"rng":{"draws":8843,"cursor":[43,9]},"process_run_counts":[[138,1],[139,1],[140,1],...]}
```

末行（截断）：

```json
{"tick":326,"zone":0,"rng":{"draws":110139,"cursor":[29,50]},"process_run_counts":[[138,2],[139,2],[140,2],...]}
```

## 排障

- **文件没生成**：`MIR2_HOST_DUMP` 只对 game-svr 的 sim 进程生效（不是网关/DB 进程）；确认已透传进
  子进程环境（`Start-Process` 默认继承调用方环境）。
- **多区互相覆盖**：路径用了固定名且未写 `{zone}` ⇒ 区 0 用原名、区 k 自动加 `.zone<k>`；
  要单文件可改带占位符的路径。
- **行数比预期少**：本导出在 `HostLoop::tick_phase_rest` 段尾（含 `SLEEP` 段之后）落行；进程被强杀时
  最后一行可能未写出（已 flush 的行不受影响）。
