# 对拍 profile 必须启用布局 pin（2026-12-08）

卡：`openmir2-parity-profile-layout-pin-required`（tier L，装置/流程牙）。base `93df6b8e2`。

**一句话**：任何对拍（`card_window.py`，含 `--dry-run`；`run_batch.sh` 的每一行）都必须跑在
**启用 D-9 布局 pin** 的 profile 上——即 rust 侧 `MIR2_CLIENT_ABILITY_LAYOUT=0`，且当 rust stack
是 WMI 包装（`start-stack-wmi.ps1`）时接上 `-PinChecks`/`-PinLog`。不满足 ⇒ **加载期 rc=2 点名拒绝**。

## 1. 判据（两件都要）

1. `sides.rust.env.MIR2_CLIENT_ABILITY_LAYOUT` 显式为 `0`（或 `false`）。
   Rust 生产默认是**冻结客户端**的 10×Word 布局；C# oracle 是 MemoryPack 布局 ⇒ 不 pin 时
   ident 52/53/811（尤其 `SM_ADJUST_BONUS(811)`）两侧必然不同构。
2. rust stack 是 WMI 包装时，`-PinChecks` 里必须含 `MIR2_CLIENT_ABILITY_LAYOUT=<值>`，并按
   `card_window.RUST_STACK_PIN_LOG` 接 `-PinLog`（起栈后由包装校验 game-svr 日志自证行，
   不一致非零退出）。非 WMI 链不适用（env 由调用方进程直传）。

判据单源：`tools/conformance/card_window.py::profile_layout_pin`。各工具不复制规则。
「生效 profile」同样单源：清单行 = `--profile <行档>` + extra 原样追加，交给 **card_window 的
argparse** 裁决（`--profile 值` 与 `--profile=值` 都认、后出现者胜，与 `run_batch` 的 `run_one`
执行形态一致；`card_window.effective_profile_of`）。预检不再自己扫 token——旧扫描漏等号形式，
`extra=["--profile=alt"]` 时 dry-run 假绿（评审 50 P2-1 的回归牙：run_batch T13、PIN-8/9/10、roster 牙）。

| 位置 | 行为 |
|---|---|
| `card_window.py` 真跑 / `--dry-run` | `main()` 在 `execute()` **之前**加载 profile 并核 pin；未 pin ⇒ stderr 点名 profile（+场景）⇒ **rc=2**，不建 out/不起栈/不写产物 |
| `card_window.py --check-layout-pin` | 只做这一道门：通过 ⇒ stdout `LAYOUT-PIN OK profile=… scenario=… pin=…`，rc=0；未 pin ⇒ rc=2 同一消息 |
| `run_batch.sh` | 密码门之后、**重建/起栈/castle 基线之前**，对每个选中行按**生效 profile**（清单 `profile` 字段被 extra 末尾 `--profile` 覆盖，与 `run_one` 追加语义一致）调 `--check-layout-pin`；任一行未 pin ⇒ 逐行打印 `LAYOUT-PIN FAIL …` 后 `die`（rc=2）。一轮批次数小时，不许跑到第 N 条才发现整轮白跑 |
| `preflight_private_stack.py` 的 `roster` 步 | 清单**每一行**（**含 blocked 行**——blocked 只决定是否入批，不改变身份校验；解封某行时无需再补 pin）的生效 profile 过 `profile_layout_pin`；未 pin ⇒ 该步 FAIL（fail-closed） |
| `tools/window/run3-scenarios.json` | 26 行全部 pinned（24 行 `window-layout`、`spell_cast` 用 `window-magic`、`upgrade_retrieve` 用 `window-layout`；3 个自定义档案行由档案自身 pin），顶层新增 `layout_pin` 声明 |
| `tools/window/profiles/*.json`（6 个） | 补 `sides.rust.env.MIR2_CLIENT_ABILITY_LAYOUT=0` + WMI `-PinChecks/-PinLog` |

### 为什么选「拒绝」而不是「自动切 pinned 档」

- 卡面验收②要求「alt 档 + 含 811 的场景 ⇒ 拒绝」，自动切档会把它变成静默替换，牙就无从钉；
- 自动切档会**改变场景输入而不留痕**（profile 里可能有 `fixtures` / `db` / `timeout` 等语义差异，
  不都是 pin 的干净派生），对拍证据的自描述性反而变差；
- 拒绝消息直接给出修法（改用 `window-layout`/`window-magic`，或补 env + `-PinChecks`），
  成本比「猜哪次被自动换过档」低。

### 例外（有意未 pin）

`alt` 与 `window-testdb` **保持未 pin**：它们是**窗口基线**档案（生产布局观察、DB 预置 dry-run 等），
不是对拍档。`preflight_private_stack.py::check_pin_static` 继续断言 `alt` 的 `rust.env` **不得**出现
该键（防有人「顺手」给 alt 加 pin 把基线污染成对拍档）。

## 2. 为什么（W-A 窗口实锤，2026-12-08）

本窗 `login_only` / `move_walk` / `butch_two_draws` 有行被误用了未 pin 的档，帧面出现**装置伪差**：

| 场景 / 轮 | 生效档 | 811（body 83B） | 52（线缆） | 其他 diff |
|---|---|---|---|---|
| `login_only` 首轮（mis-pinned，已归档 `_stale-20261208T193017-27316/`） | `alt` | oracle `8c1ee3318e99…` vs rust `505ca56786e2…`（body offset 20 起差 2B） | oracle 54B `23bf9b4ce219…` vs rust **78B** `c2fd88c926d3…` | ident 100 param=14591 缺帧（产品缺口，见下） |
| `login_only` 更正轮（19:30） | `window-magic` | **两侧都 `8c1ee3318e99…`（83B 逐字节相等）** | 两侧都 54B `23bf9b4ce219…` | 只剩 ident 100 param=14591（oracle 多 1 帧，44B）|
| `move_walk` | `alt` | body offset 20 差 2B（同一伪差） | — | + 14591；+ ident 14 白名单外形态（见 reconcile） |
| `butch_two_draws` | `butch_monsters`（未 pin） | body offset 20 差 2B | 按序对齐 ident 不同（帧错位） | 共 105 条 diff（参照运行，不作判据）|

- 证据根：`E:/UserFleet/evidence-a4-window-20261208/A0-w-a-parity/`；
- **更正后 `login_only` 的 E5 指路**：`30-reconcile/login_only-corrected.md` —— verdict=FAIL、
  compare_rc=1、compared=30（oracle 31 / rust 30），**唯一 diff = ident 100 param=14591**
  （oracle 多 1 帧，44B；产品缺口卡 dbca0fc4），811/52 已两侧逐字节相等；
- 811 伪差的机制旁证：`E:/UserTemp/opc/811-edcode-locate-2e.md`（布局表差异，非编码器缺陷）。

**纪律**：以上误用档的旧证据保留为 mis-pinned 证据，**不得**据此判产品红；也不得为「刷到相等」重跑。

## 3. 窗口执行单模板（开窗时把这一段抄进当次执行单）

```text
布局 pin（卡 openmir2-parity-profile-layout-pin-required）
- 清单：tools/window/run3-scenarios.json（顶层 layout_pin 声明；26 行全部 pinned）
- 生效 profile：window-layout / window-magic（rust env MIR2_CLIENT_ABILITY_LAYOUT=0 + WMI
  -PinChecks/-PinLog 自证）；alt / window-testdb 是未 pin 的窗口基线，不进对拍
- 开窗前判据：run_batch 日志里 LAYOUT-PIN ok 行数 == 入批场景数（任一行 FAIL ⇒ 批次 rc=2，不许开跑）
- 单场景自查：python -I -B tools/conformance/card_window.py --profile <档> \
    --scenario tools/probe/scenarios/<场景>.json --check-layout-pin   ⇒ LAYOUT-PIN OK
- 证据要求：报告/执行单写明本次每行的生效 profile；出现 811/52/53 diff 时先核 pin，再谈产品
```

## 4. 新增 / 修改 profile 时怎么做

- 首选直接复用 `window-layout`（= alt + rust pin）或 `window-magic`（= alt + magic 夹具 + rust pin）；
- 需要自定义档案时，最小改动：

```json
"sides": { "rust": {
  "env": {"MIR2_CLIENT_ABILITY_LAYOUT": "0"},
  "stack": ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
            "{repo}/tools/window/start-stack-wmi.ps1", "-Script", "{repo}/tools/window/start-rust.ps1",
            "-ReadyPorts", "15000,17000,17100,17600",
            "-InnerArgs", "-Root \"{conformance_root}/rust-root\" -LogDir \"{conformance_root}/rust-logs\"",
            "-PinChecks", "MIR2_CLIENT_ABILITY_LAYOUT=0",
            "-PinLog", "{conformance_root}/rust-logs/game-svr.out.log"]
}}
```

- 自检：`--check-layout-pin` 必须 `LAYOUT-PIN OK`；直接进 `run_batch --dry-run` 时日志里该行应为
  `LAYOUT-PIN ok`。

## 5. 自检牙（离线，随 `--selftest` 跑）

- `card_window.py --selftest` 新增 PIN-1..PIN-7：
  PIN-1 alt + 含 811/52 场景 ⇒ 加载期 rc=2 且报错点名 profile 与场景（**构造未 pin 场景必须先红**）；
  PIN-2 `window-layout` / `window-magic` ⇒ rc=0；PIN-3 `--dry-run` 同门 rc=2；
  PIN-4 `window-testdb` ⇒ 拒绝；PIN-5 内置 `window-layout` 实档 pin 齐全（含 `-PinChecks`）；
  PIN-6 `env=1`（且 `-PinChecks` 同步为 1，WMI 接线通过）⇒ **只由值判据**拒绝并命中「不是 0/false」
  （钉「值分支」；M2 变异——去掉值判据——据此可红）；
  PIN-7 清单每行**生效** profile 均 pinned；PIN-8/9/10 两种 `--profile` 写法都按 argparse 裁决、
  等号形式覆盖成 alt ⇒ 该行判据拒绝（P2-1 回归）。
- `preflight_private_stack.py --selftest` 新增 roster 牙：某行 `profile=alt` ⇒ FAIL 点名；
  extra 覆盖成未 pin 自定义档案 ⇒ FAIL 点名生效档案；覆盖成已 pin 档案 ⇒ OK（不误红）。
- 红→绿证据：删掉 `main()` 的加载期核 pin 一行，PIN-1/PIN-3 由绿转红；恢复后全绿
  （命令与输出见交付报告，证据落 `E:/UserTemp/layout-pin-gate-evidence/`）。

## 6. 边界

- pin 只改 ident 52/53/811 的编码布局（D-9），不影响其它帧的判定口径；
- 本卡不改 `alt` 语义、不改 `window-testdb`、不改比较器规则表；
- `run_dual.sh` 的语义不受影响（它不吃 profile）。
