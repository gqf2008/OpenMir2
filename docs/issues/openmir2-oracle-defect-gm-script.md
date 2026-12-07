# openmir2-oracle-defect-gm-script — 原版缺陷修复批（A12 GM 权限 / A20 `DELAYCALL`）

> 状态：**实施中**（2026-12-05，作者 openmir2-orchestrator；分支 `card/oracle-defect-gm-script`，base `90f62ca00` = `walgit/master`（2026-12-05 rebase；切卡时 `ffe340633`））。
> 来源：Owner 2026-12-05 裁定（总监 opc-fb 转达），依据交付件
> `E:/OPC/docs/handoffs/oracle-broken-features-20261205.md` 的 **A12 / A20** 两行。
> 白名单：**T-317（A12）**、**T-318（A20）**，均为「Rust 与 oracle 字面不同（oracle 是缺陷）」的反向登记。

## 0. 为什么会有这张卡

项目硬约束③是「行为等价优先于修 bug」——oracle 自身跑不通的行为默认照搬（BUG-REPLICA）。但 2026-12-05
的「原版不可用玩法」裁定表把这类残废列给了 Owner，Owner 裁定：**A12（GM 权限恒 0）与 A20（脚本
`DELAYCALL` 不执行）要修**，其余原版缺陷（行会/攻城族、丢弃物品、属性点等）另行排期。

两处修复都让 Rust 与 oracle **字面不同**，因此：

- 白名单反向登记（T-317 / T-318），写明「oracle 是缺陷、Rust 有意修掉」；
- 加**单开关** `MIR2_ORACLE_DEFECTS=literal`：对拍/回归需要 oracle 字面行为时回字面臂；
- 两臂各钉一条牙（改回旧实现 ⇒ 指定用例红）。

## 1. 单开关：`MIR2_ORACLE_DEFECTS`

实现：`mir2-rs/crates/shared/src/oracle_defects.rs`（新增，`mir2-shared` 同时被 `game-svr` 与
`mir2-script` 依赖）。

取值口径照既有先例 `MIR2_NAME_TEMPLATE_FORMAT`（白名单 D-22）：

| 取值 | 臂 | 行为 |
| --- | --- | --- |
| 未设 / 空串 / 其它值（含 `Literal`、`literal `） | `Fixed`（默认） | Rust 修掉 A12/A20 |
| **恰等于** `literal` | `Literal` | oracle 字面行为（权限恒 `StartPermission`、`DELAYCALL` 未注册） |

生产启动路径读一次（`install_from_env`，`run_inner` 内与 `MIR2_TEST_PERMISSION` 同形，`OnceLock`
只认第一次）；**非 UTF-8 值 fail-closed 报错**（拒绝静默当未设）。消费面是纯函数（模式随参数传入），
测试直接构造枚举、不依赖进程环境。字面臂启动时会打一行 `MIR2_ORACLE_DEFECTS=literal` 的 INF 日志。

## 2. A12：GM 权限登录回填（T-317）

### 2.1 oracle 事实（修复前）

- `src/M2Server/Player/PlayObject.cs:1188-1195`：登录时 `WorldEngine.GetHumPermission(ChrName, ref sIPaddr,
  ref Permission)` 的整段调用被注释（连 `sIPaddr` 的声明一起）⇒ `PlayObject.Permission` 恒初值 0。
- `src/GameSrv/Word/WorldServer.cs:1023-1035`：`GetHumPermission` 本体可用——先 `btPermission =
  Config.StartPermission`，再逐行比 `AdminList`，命中取该行 `Level`/`IPaddr`。
- `Server.conf:365`：`StartPermission=0`（`src/Modules/SystemModule/Conf/ServerConf.cs:279` 读；`src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1466` 缺省 0）。
- 部署 `Envir/AdminList.txt` 唯一行缺 IP 段 ⇒ 解析时被丢弃（`src/GameSrv/DB/LocalDB.cs:80-82`）⇒ 表恒空。

后果：一切 `perm_min ≥ 10` 的命令（`@ReAlive`、`@LetGuild`、`@TakeOnHorse`、`@BanShout`、传送族……）在
生产用不了。Rust 侧此前与 oracle 同形：`EnterConfig.admin_list` 装载但无消费点，`GmSession.permission`
= `gmcmd::startup_permission()`（测试缝，默认 0）。

### 2.2 修复（修复臂）

- `crates/shared/src/oracle_defects.rs`：单开关（§1）。
- `bins/game-svr/src/config.rs`：新增 `[Setup] StartPermission` 解析（`GateConfig.start_permission`，
  缺省 0、非法 fail-closed）。
- `bins/game-svr/src/adminlist.rs`：新增纯函数
  `login_permission(admins, chr_name, start_permission, mode) -> u8`
  ——修复臂 = `AdminList` 命中 ⇒ 该行等级，未命中 / 无表 ⇒ `start_permission`；字面臂 = 恒
  `start_permission`。
- `bins/game-svr/src/gmcmd.rs`：新增 `installed_test_permission() -> Option<u8>`（区分「测试缝未装」与
  「装了 0」；未装 ⇒ 回落 `[Setup] StartPermission`）。
- `bins/game-svr/src/lib.rs`：登录块算一次 `login_permission`，同时供
  `enter::WorldFrameInputs.permission`（在线人数门 `Permission < 2` 的既有消费点）与
  `SessionGroundInputs.permission` → `GmSession.permission`（`@` 命令权限门的来源）。

**未建模（登记）**：oracle 注释块里 `PermissionSystem && !CompareIPaddr(LoginIpAddr, sIPaddr)` 的
IP 不匹配踢线分支——Rust 会话没有登录 IP，且部署无 `[Setup] PermissionSystem` 键（oracle 缺省 false）
⇒ 该分支保持未建模。

### 2.3 测试与牙

| 用例（`adminlist::tests`） | 钉住什么 |
| --- | --- |
| `login_permission_fixed_arm_hit_grants_admin_level` | AdminList 命中 ⇒ 非 0（10） |
| `login_permission_fixed_arm_miss_keeps_start_permission` | 未命中 ⇒ `StartPermission` |
| `login_permission_empty_or_missing_admin_list_keeps_zero` | **总监要求的反向用例**：配置为空 ⇒ 权限仍 0 |
| `login_permission_literal_arm_ignores_admin_list` | 字面臂可复现 oracle 缺陷 |
| `login_permission_passes_gm_command_gate` | 端到端：回填后的权限过 `@GuildWar`（perm 10）门；字面臂被拒 |
| `config::tests::parses_setup_start_permission_with_oracle_default` | 配置键缺省/照读/非法三态 |

**牙（已实测）**：把 `login_permission` 的 Fixed 臂改成直接返回 `start_permission`（等于退回 oracle
字面缺陷）⇒ `login_permission_fixed_arm_hit_grants_admin_level`、`login_permission_passes_gm_command_gate`
等必红（证据原文见 §4）。

## 3. A20：`DELAYCALL` 补注册（T-318）

### 3.1 oracle 事实（修复前）

- `src/Modules/ScriptEngine/Consts/ExecutionCode.cs:733`/`:738` `DELAYGOTO`/`DELAYCALL` 两个枚举成员（`[ScriptDefName]` 属性在 `:732`/`:737`）。
- `src/Modules/ScriptEngine/Processings/ExecutionProcessingSys.cs:124`：注册表只把
  `ExecutionCode.DelayGoto` 挂到 `ActionOfDelayCall`；`:174-180` 的 `Execute` 对未注册码直接跳过。
- 解析器（S3/B-8 修复后）存**字段序号本身**（`src/Modules/ScriptEngine/ScriptParsers.cs:517-520`）⇒ `DELAYCALL` 产出
  `nCmdCode=346`，注册表查 346 落空 ⇒ 静默无行为。
- 部署语料 **56 处 / 8 文件**（清单见 §3.3；＝**出现次数**。2026-12-06 复核口径见 §3.3b：
  原文字面 62 行 / 9 文件，过程内位置可达至多 24 处，QManage 另有 9 处加载期被截断）——矿石冶炼、
  项链店任务链、婚礼庆典、假人定时器全断在这一步。

### 3.2 修复（修复臂）

`crates/script/src/engine/dispatch.rs` 新增补注册表：

```rust
pub static ORACLE_DEFECT_EXECUTIONS: &[(i32, &'static str)] = &[(346, "ActionOfDelayCall")];
pub fn execution_handler_for(code: i32, mode: OracleDefects) -> Option<&'static str>;
```

`execution_handler(code)` 改为 `execution_handler_for(code, oracle_defects::current())`；机械注册表
`handlers.rs` 保持不动（它是 `script-tool gen-codes` 的产物，有
`codegen_drift::handlers_rs_matches_csharp_source` 门禁）。修复臂下 `execution_implemented(346)` 为
真 ⇒ `Engine::run_actions` 走 `ActionOfDelayCall`（现有实现，`actions.rs` 的 `"ActionOfDelayCall"` 臂）；
字面臂下 346 仍未注册 ⇒ `run_switch_action` 无该 case ⇒ 静默跳过（oracle 字面）。

### 3.3 受影响清单（56 处 / 8 文件；GBK 语料 `E:/MirServer/M2GameSvr/Envir`）

| 文件 | 处数 | 行号 |
| --- | --- | --- |
| `Market_Def/盟重土城/铁匠铺-0159.txt` | 15 | 33,43,53,63,73,83,93,103,113,123,133,143,153,163,173 |
| `Market_Def/QFunction-0.txt` | 11 | 26,43,52,54,70,108,115,122,129,136,143 |
| `MapQuest_def/QManage.txt` | 9 | 88,89,96,101,102,118,123,128,137 |
| `Market_Def/封魔谷/月老-M101.txt` | 7 | 156,169,182,195,208,221,234 |
| `Market_Def/QFunction-0 - 副本.txt`（备份件） | 6 | 64,71,78,85,92,99 |
| `Market_Def/比奇城/项链店-0105.txt` | 4 | 64,75,85,97 |
| `Market_Def/盟重土城/手镯店-0158.txt` | 2 | 29,38 |
| `Market_Def/比奇城/不法-DM001.txt` | 2 | 76,86 |

（复现命令：`printf 'DelayCall' > /tmp/dc; grep -rn -i -f /tmp/dc Market_Def MapQuest_def`，在
`E:/MirServer/M2GameSvr/Envir` 下执行。）

### 3.3b 口径订正（2026-12-06，卡 `openmir2-delaycall-followup` 探针 `--reach`）

本节上文「56 处 / 8 文件」是**出现次数**（GBK 原文字面行），不是可达次数。补测（真 `ScriptEngine`
解析 + `ExecutionProcessingSys.IsRegister`）：

- **原文字面 62 行 / 9 文件**：上文 8 文件 56 行 + `QuestDiary/LEGM2.CC假人系统/假人登录脚本.txt` 6 行
  （该文件是 `#CALL` 目标，上文未计入）。
- **过程内位置可达至多 24 处**：`GotoLableQuestActionProcess` 只执行动作表里**第一个已注册动作**后
  立即返回（`src/Modules/ScriptEngine/ScriptEngine.cs:884-894`），`DelayCall` 之前有已注册动作
  （`INC`/`MOV`/`GIVE`…）的位置永远走不到（月老 7 处全灭、QFunction-0 11 处仅 1 处可达等）。
- **QManage 截断再减 9**：同一文件第二次 `#CALL` 时解析器直接 `break` 丢父脚本其余行
  （`src/Modules/ScriptEngine/ScriptParsers.cs:160` 的 `CallScriptDict` 命中支），该文件第 26 行之后
  自写 9 处 `DelayCall` 加载期即消失（已登记 T-325，本卡与后续卡都不修）。
- 逐文件表与原文见 `docs/issues/openmir2-delaycall-followup.md` §1.5b 与
  `mir2-rs/tests/parity/csharp/DelayCallProbe/probe-output-reach-20261206.txt`。

⇒ 本卡的派发修复照旧（注册即派发，不按可达性裁剪），但「玩家可见面」的说法以上表为准。

### 3.4 抽验链（逐条读过原文，≥3 条）

1. **比奇项链店任务链**（`Market_Def/比奇城/项链店-0105.txt`）：`[@0]`→`DelayCall 100 @1`→…→
   `[@3]` 末 `GIVE 祈福项链 1`（`:108`）+ `messagebox`。修复前：打造进度永远停在第一帧、`GIVE`
   永不执行 ⇒ 祈福项链不可得（裁定表 A21 的断点之一）。
2. **盟重铁匠铺矿石冶炼**（`Market_Def/盟重土城/铁匠铺-0159.txt:33`）：`[@rw01]` 先 `Take 银矿 40` +
   `take 铁匠的工钱 40`，再 `DelayCall 1000 @lian1` → 逐帧进度条链。修复前：**材料扣了，冶炼不完成**。
3. **封魔谷月老婚礼庆典**（`Market_Def/封魔谷/月老-M101.txt:156`）：`Marry ResponseMarry ok` 之后
   `DelayCall 2000 @庆典蛋糕1` → 烟花链（6 种 showeffect 逐段）。修复前：婚礼成立但庆典不播放。
4. **`MapQuest_def/QManage.txt` 假人定时器**（`:88-137`）：`@假人指定地图`/`@关闭指定地图`/`@假人延时下地图`
   等 `DelayCall 1000/5000` 链。修复前：假人调度定时器不触发。

### 3.5 测试与牙

| 用例 | 钉住什么 |
| --- | --- |
| `dispatch::tests::delaycall_registered_only_in_fixed_arm` | 修复臂 346 ⇒ `ActionOfDelayCall`；字面臂 ⇒ `None`；345 两臂都在 |
| `dispatch::tests::oracle_defect_overlay_scope_is_pinned` | 补注册表恰一条、不影响其它码 |
| `engine_tests::map_and_timer_actions`（新增断言） | 引擎级：`act(346)` 修复臂真的写 `set_delay_call` |
| `parser_tests::delay_goto_and_delay_call_parse_to_their_own_codes` | 关键字 `DelayGoto`/`DelayCall` ⇒ 345/346（前提） |
| `tests/oracle_defects_literal.rs` | 独立进程：`MIR2_ORACLE_DEFECTS=literal` ⇒ 字面臂（346 未注册） |

**牙（已实测）**：删掉 `ORACLE_DEFECT_EXECUTIONS` 的 `(346, …)` 一行 ⇒ `engine_tests` 的 346 断言、
`dispatch` 的两条用例必红（证据原文见 §4）。

### 3.6 边界（本卡不做的下游）

补注册让 346 从「未注册 ⇒ 静默跳过」变成「走 `ActionOfDelayCall`」。但 oracle 的
`ActionOfDelayCall` 后半段是写 `playerActor.DelayCall/DelayCallLabel/DelayCallTick/IsDelayCall/
DelayCallNpc` 与 `IsTimeGoto/TimeGotoTick/TimeGotoLable/TimeGotoNpc`，由 `PlayObject.Message.cs`
主循环到点回调 `GotoLable`。Rust 侧 `ScriptPlayer::set_delay_call` 仍是**空默认实现**
（`crates/script/src/engine/mod.rs`），生产 `NpcPlayer`（`bins/game-svr/src/npc.rs`）未覆写、
game-svr 也无到点回调驱动 —— 这是**本卡之前就登记过的缺口**
（`docs/script-host-noop-audit-20261023.md` 第 68 行「需开卡（P3）」；
`mir2-rs/tests/parity/m3/audit-baseobject-run-coverage-20261018.md` P13）。
同一条缺口也罩着 **345 `DelayGoto`**（oracle 已注册、Rust 写入端同样是空实现）。

⇒ 本卡交付的是**派发语义**（修复臂：56 处 `DelayCall` 出现点不再被静默跳过，动作确实抵达
`ActionOfDelayCall`）；玩家可见的「到点跳标签」要等 `set_delay_call` 生产接线那张卡。
抽验（§3.4）按脚本链原文 + 引擎级录制玩家（`engine_tests` 的 `MockPlayer`）取证，不声称真机可见。

## 4. 门禁与证据

### 4.1 A12 变异实测（牙）

变异：把 `adminlist::login_permission` 的 `Fixed` 臂改成直接返回 `start_permission`（等于退回 oracle
字面缺陷），跑 `cargo test -p game-svr --lib login_permission`：

```text
test adminlist::tests::login_permission_fixed_arm_hit_grants_admin_level ... FAILED
test adminlist::tests::login_permission_passes_gm_command_gate ... FAILED
thread '...login_permission_fixed_arm_hit_grants_admin_level' panicked at bins/game-svr/src/adminlist.rs:355:9:
assertion `left == right` failed: 命中（ASCII 大小写折叠）⇒ 该行等级
  left: 0
 right: 10
thread '...login_permission_passes_gm_command_gate' panicked at bins/game-svr/src/adminlist.rs:430:9:
perm 10 过门 ⇒ GuildWar 真 no-op：[GmMsg { color: Red, text: "权限不够!!!" }]
test result: FAILED. 3 passed; 2 failed; 0 ignored; 0 measured; 2948 filtered out; finished in 0.00s
```

还原后全绿（见 §4.3）。

### 4.2 A20 变异实测（牙）

变异：把 `dispatch.rs` 的 `ORACLE_DEFECT_EXECUTIONS` 清成 `&[]`（等于退回 oracle 未注册），
`CARGO_TARGET_DIR=E:/UserTemp/a12-a20-target cargo test -p mir2-script --lib`：

```text
test engine::dispatch::tests::delaycall_registered_only_in_fixed_arm ... FAILED
test engine::dispatch::tests::oracle_defect_overlay_scope_is_pinned ... FAILED
thread 'engine::dispatch::tests::delaycall_registered_only_in_fixed_arm' (35012) panicked at crates\script\src\engine\dispatch.rs:343:9:
assertion `left == right` failed: 修复臂：DELAYCALL 补注册
  left: None
 right: Some("ActionOfDelayCall")
thread 'engine::dispatch::tests::oracle_defect_overlay_scope_is_pinned' (7568) panicked at crates\script\src\engine\dispatch.rs:370:9:
assertion `left == right` failed
  left: []
 right: [(346, "ActionOfDelayCall")]
test result: FAILED. 19 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.04s
```

`cargo test -p mir2-script --test engine_tests map_and_timer_actions`：

```text
test map_and_timer_actions ... FAILED
thread 'map_and_timer_actions' (7436) panicked at crates\script\tests\engine_tests.rs:1741:5:
assertion `left == right` failed: DELAYCALL 修复臂必须执行 ActionOfDelayCall
  left: Some((3, "@lbl", 7, 1003))
 right: Some((4, "@lbl2", 7, 1004))
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 70 filtered out; finished in 0.00s
```

还原（`MUTATION` 标记计数 = 0）后 `cargo test -p mir2-script` 全量绿：122 passed
（lib 21 / engine_tests 71 / parser_tests 16 / oracle_defects_literal 1 / cp936_encode 7 /
gbk_decode 2 / dispatch_map 1 / quest_state_vectors 3），0 failed。

### 4.3 五门

在 rebase 后的树（base `90f62ca00`）上：

| 门 | 命令 | 结果 |
| --- | --- | --- |
| fmt | `cargo fmt --all -- --check` | RC=0 |
| clippy | `cargo clippy --workspace --all-targets -- -D warnings` | RC=0（`Finished dev profile … 1m 44s`；首跑红 1 条 `redundant_static_lifetimes`，已改 `&[(i32, &str)]` 对齐 `handlers.rs`） |
| test | `cargo test --workspace -j 4`（私有 target，总监放行窗口） | **RC=0**；166 个测试段全部 `ok`：5073 passed / 0 failed / 376 ignored |
| msgcodegen | `cargo run -p msgcodegen -- --check` | `msgcodegen --check OK: 604 条常量（Messages.cs 594 条 + Grobal2 白名单 10 条）与 C# 源一致。` |
| docs-anchor | `python -I -B tools/hygiene/docs_anchor_gate.py --prose --base 90f62ca00` | `检查 8 / 悬空 0 / 越界 0 / 符号缺失 0 / 高churn 0`，GREEN |
| T 预约 | `python -I tools/whitelist/t_reservation_gate.py check` | `rows=301 whitelist=301 live=93 landed=208 released=0 malformed=0 wl_dups=0 fence_ok=True/True max=T-318`，GREEN |

workspace 全量原文摘录（`/tmp/ws-test-a12a20.log`，rc=0；最大段 + 本卡新增用例）：

```text
test result: ok. 2703 passed; 0 failed; 250 ignored; 0 measured; 0 filtered out; finished in 10.22s
test adminlist::tests::login_permission_fixed_arm_hit_grants_admin_level ... ok
test adminlist::tests::login_permission_empty_or_missing_admin_list_keeps_zero ... ok
test adminlist::tests::login_permission_passes_gm_command_gate ... ok
test config::tests::parses_setup_start_permission_with_oracle_default ... ok
test engine::dispatch::tests::delaycall_registered_only_in_fixed_arm ... ok
test engine::dispatch::tests::oracle_defect_overlay_scope_is_pinned ... ok
test map_and_timer_actions ... ok
test literal_env_arm_disables_oracle_defect_fixes ... ok
test delay_goto_and_delay_call_parse_to_their_own_codes ... ok
```

A20 相关测试逐个已在私有 target 目录跑绿：`cargo test -p mir2-script` 全量 122 passed（lib 21 /
engine_tests 71 / parser_tests 16 / oracle_defects_literal 1 / cp936_encode 7 / gbk_decode 2 /
dispatch_map 1 / quest_state_vectors 3），0 failed。

## 5. 收尾

- 分支 `card/oracle-defect-gm-script` 从 `ffe340633` 切；交付前 rebase 到最新 `walgit/master` 并重跑门禁。
- 运行 cargo 一律 `CARGO_TARGET_DIR=E:/UserTemp/a12-a20-target`（总监 2026-12-05 规则：共享 target 会串
  fingerprint，`Finished` 不等于编译了自己的单元）。
- 不做：A01/A02（丢弃物品/金币）、A03/A04（喊话/属性点）——总监另开车道；本卡只做 A12/A20。
