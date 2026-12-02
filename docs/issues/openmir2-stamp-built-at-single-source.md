# openmir2-stamp-built-at-single-source

> 状态：**已登记、待实施（2026-11-19，opc-07 依 QA 复核裁决）**。

## 问题（M9 冻结件实测）

QA 复核 M9 冻结件发现：**二进制自报 `built_at` 与侧车戳的 `built_at` 差 5 秒**——
自报取「编译开始写入」的时刻，戳取「链接完成后文件 mtime」。两个来源各取时间，必然各说各话。

## 裁决

> **戳的 `built_at` 必须等于二进制自报的 `built_at`（单一来源）；文件 mtime 只作元数据，
> 不参与比对；闸门断言"自报 == 戳"，不比 mtime。**

## 要改的

1. **产戳工具**（`tools/orchestration/stamp-binaries.ps1`）：`built_at` 从二进制 `--version`
   自报回读（Rust 四件已有 `MIR2_BUILD_SELF_REV` 自报能力），**不再取 mtime**；
   C# 件没有自报能力 ⇒ 按裁决**删掉戳里的 `built_at`**（不留会撒谎的字段），
   或补等价自报后再说——二者择一，卡面记明。
2. **闸门**（`E:/UserFleet/w-rust-gate.ps1`，**botfleet 写集**）：断言
   `self.built_at == stamp.built_at`，**删掉 mtime 比对**。本卡只出改动说明，由 botfleet 落地。
3. **卡面/交付记录**：写明本条口径；并注明 **M9 四件因 5 秒差异判 `CONDITIONAL`
   （身份可证、语义待统一），不算 FAIL**。

## 连带两条交付格式（QA）

- **卡面禁止手抄测试数字**（QA 实跑 11 passed，卡面曾写 6）——一律引用机器产物/日志路径；
- **`SHA256SUMS` 改为 `sha256sum -c` 兼容格式**：`<sha256>  <相对路径>`，不再带 ` N bytes`
  尾巴；M9 冻结目录需按此格式重新生成（或追加一份 `.sha256` 清单）。

## 边界

- 不改 `src/`、`mir2-rs/bins`、`mir2-rs/crates` 生产代码；
- 闸门脚本属 botfleet 写集，本卡只出说明与验收判据。
