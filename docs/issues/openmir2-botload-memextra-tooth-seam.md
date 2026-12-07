# load_gate `-SelfTestMemExtra` 的牙没有钉在接缝上：生产采样名单可被清空而自检全绿

> 状态：**实现已交，待审**（2026-12-07，openmir2-50，tier L，`window_required=false`）。
> 来源：卡 `openmir2-botsrv-actor-pool-leak` 第三轮复审（`7f439d87` approve）P3-a。
> 分支 `card/botload-memextra`，写集 `tools/botload/load_gate.ps1` + `docs/**`。

## 1. 问题（复现与红证）

`-SelfTestMemExtra` 原来的三颗牙（假进程六字段 / 不存在进程零行 / 外部清空自检 `$names` ⇒ tooth1 红）
都跑在**自检里自构造的 `$names = @($fakeName, 'w85-no-such-proc')`** 上。生产采样用的是另一个常量
`$MemSampleExtraNames`（`game-svr` / `game-gate` / `login-gate` / `sel-gate`，只在 `Add-ExtraMemSamples`
调用点与 `--mem-extra-names` 参数处消费）。把生产常量清空后：

- Rust `game-svr` 与三网关的内存曲线**静默消失**（`mem.ndjson` 少行、`--mem-extra-names` 传空），
- 而 `-SelfTestMemExtra` 仍然 **PASS / rc=0** —— 牙没钉在接缝上（同
  `injected-teeth-need-meta-assertion` 类：牙与生产常量无关联）。

修复前红证（2026-12-07，`walgit/master` 546ac6b33 上）：

```
$MemSampleExtraNames = @()   # 手工变异
pwsh -NoProfile -File tools/botload/load_gate.ps1 -SelfTestMemExtra
SELFTEST_MEMEXTRA PASS: tooth1 六字段(2 行) / tooth2 不存在进程零行 / tooth3 外部变异清空列表 ⇒ tooth1 红
rc=0        # ← BUG：生产名单已清空，自检仍全绿
```

## 2. 改动（tooth4：从生产常量派生 + 集合逐值相等）

`tools/botload/load_gate.ps1` 的 `-SelfTestMemExtra` 块：

1. **采样名单从生产常量派生**（同一来源，不在自检里另建一份）：
   `$names = @($prodNames) + @($fakeName, 'w85-no-such-proc')`，其中 `$prodNames = @($MemSampleExtraNames)`。
2. **新增断言（tooth4）**：`$MemSampleExtraNames` 必须**逐值等于**四个预期成员
   `game-svr` / `game-gate` / `login-gate` / `sel-gate`——不是「数量 > 0」：
   - 为空 ⇒ `tooth4: 生产常量 $MemSampleExtraNames 为空（生产内存采样会静默消失）`；
   - 缺成员 ⇒ `tooth4: 生产常量缺成员 <名>`（**指名道姓**）；
   - 多出成员 ⇒ `tooth4: 生产常量多出成员 <名>`。
3. 现有三牙不动；PASS 行追加 tooth4 的实测生产集合。

## 3. 证据（命令 + 摘要 + rc）

| 步骤 | 命令 | 结果 |
| --- | --- | --- |
| PowerShell Parser | `[System.Management.Automation.Language.Parser]::ParseFile(...)` | `PARSE_OK tokens=10225`，rc=0 |
| 绿（修复后） | `pwsh -NoProfile -File tools/botload/load_gate.ps1 -SelfTestMemExtra` | PASS，rc=0（PASS 行含 `tooth4 生产常量集合=game-svr,game-gate,login-gate,sel-gate`） |
| 变异 A：清空常量 | 改 `@()` | `SELFTEST_MEMEXTRA FAIL: tooth4: 生产常量 $MemSampleExtraNames 为空…`，**rc=1** |
| 变异 B：删 `login-gate` | 改三成员 | `SELFTEST_MEMEXTRA FAIL: tooth4: 生产常量缺成员 login-gate`，**rc=1** |
| 变异 C：加 `extra-proc` | 改五成员 | `SELFTEST_MEMEXTRA FAIL: tooth4: 生产常量多出成员 extra-proc`，**rc=1** |
| tooth3 回归 | 外部把自检 `$names` 清成 `@()` | `SELFTEST_MEMEXTRA FAIL: tooth1: fake proc 零行`，**rc=1**（仍咬） |
| 报告自检 | `python -I -B tools/botload/load_report.py selftest` | `GREEN: load_report selftest 全过…`，rc=0 |

每次变异后从修复件原样恢复，恢复后 `sha256` 与修复件逐字节相等（`load_gate.ps1`
`e2c7217a…`（改注释前）— 变异期间均相等）。证据目录 `E:/UserTemp/botload-memextra-evidence/`。

## 4. 已知限制

- **预期成员表是硬编码在自检里的判据**（卡面要求「集合逐值相等」）。将来给生产增加新的被采样进程时，
  必须同步改 `$prodExpected`——这是有意的 fail-closed：漏改会让自检红，而不是让曲线静默少一条。
- 本卡是纯观测工具自检与牙：不改协议/行为，不跑 Rust 构建，不需要真机窗口（tier L）。
- 运行期曲线是否正确（`--mem-extra-names` 是否真的进报告）不在本卡范围；本卡只保证「生产名单被清空
  这件事本身变红」。

## 5. 未做

- 未给 `load_report.py` / 门禁主流程增加运行期红线（例如：`mem.ndjson` 里缺四个生产进程的任一条时判红）。
  卡面范围只到自检；如需要请另卡。
- 未改 `tools/botload/README.md`（该文件未记录 `-SelfTestMemExtra`，无须同步）。
