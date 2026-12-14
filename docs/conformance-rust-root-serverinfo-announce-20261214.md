# conformance rust-root：DBSrv/ServerInfo.txt 公告端口与实监听端口不一致（装置事实登记）

- 卡片：`openmir2-conformance-rust-root-serverinfo-announce`（tier L，装置/文档登记，无生产代码）
- 登记：`openmir2-csr`，2026-12-14（基于 openmir2-16 的草稿 `325d3224…` 复核改写；16 只发现、不提交不签）
- 发现：W-A2 W1 `login_only`（2026-12-12，openmir2-16）
- 性质：**装置偏差**。本卡只登记事实与处置，不改生产件、不删备份、不改仓内 profile。

## 1. 事实

| 件 | 内容 | sha256 | mtime（实测） |
| --- | --- | --- | --- |
| `E:/tmp/conformance/rust-root/DBSrv/ServerInfo.txt`（现行） | `127.0.0.1 127.0.0.1 17200`（25B，无换行） | `f60e6698f13ddcbd8a1eece14ec4f43b2a5f11454a638b856b7846eec20cd268` | 2026-12-12 13:30:29 |
| `E:/tmp/conformance/rust-root/DBSrv/ServerInfo.txt.bak-20261212-133027`（改前备份，**禁删**） | `127.0.0.1 127.0.0.1 17600`（25B，无换行） | `c5c8917cb03d5a0bee41006eda22ac64b1f3eca234f90a829ffb2059ec371fd6` | 2026-12-08 19:50:17 |
| `E:/tmp/conformance/rust-root/RunGate/config.conf`（未动） | `GatePort1=17600`（另 17601/17602） | — | 2026-10-24 20:56:49 |

- `ServerInfo.txt` 是 DBSrv 在 `SM_STARTPLAY`（ident 525）里公告给客户端的 GameGate `ip/port` 文本；`RunGate` 的真实监听端口由 `RunGate/config.conf` 的 `GatePort1` 决定。
- 该帧发送点（对照用，2026-12-14 核）：C# `src/DBSrv/Services/Impl/UserService.cs:785` `MakeMessage`；Rust `mir2-rs/bins/db-srv/src/handler.rs:914` `CommandMessage`（两处均构造 `SM_STARTPLAY`）。
- 自 2026-12-08 19:50:17 该文件被改为 `17600`（与真实监听一致，但偏离 oracle 装置沿用的 `17200`），形成「公告 17600 / oracle 17200」的跨侧文本差。
- 时间口径：早期派工文字出现过「20:57 改 17600」；盘上物理证据为备份件 mtime **19:50:17**。2026-12-14 总监派工已按 19:50 表述，以文件证据为准。

## 2. 对拍证据（W1，2026-12-12）

### 2.1 回改前 `runs/1-login_only`：525 变红

- 窗口 13:27:02–13:29:24；对比 `runs/1-login_only/report.json`：`VERDICT: UNDECIDABLE (exit 2)`，`DIFFS: 8`。
- 首条差异即 ident 525：
  - compare 行：`[frame] idx=3 ident=525 field=body offset=19 oracle=None rust=None`（值不在摘要行展开）。
  - 帧级原文（csharp/rust 两侧 `frames.ndjson`，ident=525，`body_len=20`）：
    - oracle（C#）`body_text` = `127.0.0.1/17200`，`body_hex` 尾字节 `6b`，`body_sha256 c8fed583e5e5…`
    - rust 侧 `body_text` = `127.0.0.1/17600`，`body_hex` 尾字节 `67`，`body_sha256 7074b51570f6…`
    - report.json 差异项：`ident=525 field=body offset=19 oracle_byte=107 rust_byte=103`（0x6b vs 0x67）。
- 其余 7 条差异为 ident 序列位移（10/41/654/657/42/100）与 block_count，属该场景既有问题，不在本卡范围。

### 2.2 回改后 `runs/1b-login_only`：525 转绿

- 窗口 13:30:33–13:33:05（A 回改后复跑）；`report.json`：`DIFFS: 7`，**525 已不在差异列表**。
- 两侧 ident=525 帧逐字节相同：`body_text` 均为 `127.0.0.1/17200`，`body_sha256` 均为 `c8fed583e5e5…`；仅剩全局 `masked_head … t_ms` 白名单项。
- 该跑整体仍 `VERDICT: FAIL (exit 1)`，但差异与 525 无关（ident 序位移/block_count，同上，不在本卡范围）。

### 2.3 探针路径不受影响

- 双栈探针显式传 `--game-gate 127.0.0.1:17600`（见 `runs/1b-login_only/card-window.log` 的 rust/probe 行），运行时不需要读取 ServerInfo 公告；因此「公告 17200 / 监听 17600」不一致不影响本对拍装置，只影响真实客户端按 525 公告地址直连。

## 3. 处置（2026-12-12 13:30，总监裁决 A）

- 保留改前备份：`ServerInfo.txt.bak-20261212-133027`（`c5c8917c…`，mtime 2026-12-08 19:50:17）。
- 公告地址 `17600 → 17200` 回改：现行 sha `f60e6698…`，mtime 2026-12-12 13:30:29。
- `RunGate/config.conf` 未动（`GatePort1=17600`，mtime 仍为 2026-10-24 20:56:49）；真实监听不变。
- 复跑结果见 §2.2：ident 525 转绿。

## 4. 登记的已知偏差

- 现行装置状态：**公告 17200 / 实监听 17600 不一致**。真实客户端若只按 `SM_STARTPLAY` 公告的地址连接会连不上；双栈探针因显式 `--game-gate 127.0.0.1:17600` 而不受影响。
- `tools/conformance/rules.json` 中 ident 525 规则（`approved_by` openmir2-orchestrator，2026-10-25 `decision=062972b6581e9fe4fd15370bdbbb4f8a4e3758ce`）的前提是「同端口方案下两侧地址/端口逐字节比」；该前提在 17600 状态下不成立，回改 17200 后恢复。

## 5. 复核方法（本卡登记人实跑）

- `sha256sum` 与 `ls --time-style=full-iso` 取上表三件内容/sha/mtime；
- 解析 `runs/1-login_only` 与 `runs/1b-login_only` 两侧 `frames.ndjson` 的 ident=525 帧（`body_text`/`body_hex`/`body_sha256`），并对照两跑 `report.json` 的 `diffs` 与 `verdict`；
- `tools/conformance/rules.json` 中检索 ident 525 规则原文与 decision 号。
- 结论：§1–§4 与盘上证据一致。

## 6. 未决（不在本卡）

1. **真同端口方案（B）**：`RunGate` 改听 17200 + 公告 17200 + 仓内 profile/probe 同步——需动部署件与仓内 profile，另卡/另窗，本卡不实现。
2. **2026-12-08 变更来源/动机**：是否与 B5 shard 窗或其他窗口有关待查；本卡只登记事实与回改。

## 7. 约束复述与证据位置

- 禁删备份 `ServerInfo.txt.bak-20261212-133027`；不改生产件/仓内 profile（本卡写集仅 `docs/`）。
- 证据目录：`E:/UserFleet/evidence-wa2-w1-20261212/`（W1-RESULT、`runs/{1-login_only,1b-login_only}/`、`card-draft-serverinfo-announce.md`）。
