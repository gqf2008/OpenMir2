# mir2-rs — OpenMir2 → Rust 重写

施工图：仓库根 [`docs/Rust重写设计文档.md`](../docs/Rust重写设计文档.md)。本目录是唯一 Rust 工作区。

## 布局

`Cargo.toml` workspace 成员与主要目录：

```
crates/protocol/     # 消息号表 + 帧 + EDCode（接口已冻结，改动须评审）
crates/storage/      # 存储接口与记录字段
crates/shared/       # 公共时钟/RNG/数值工具
crates/logfmt/       # 日志格式
crates/world-bevy/   # 世界模拟/战斗/脚本宿主对接（Bevy ECS）
crates/envir/        # *.map 加载、地图名→map_id、点位表
crates/data/         # 物品/魔法/怪物等静态表
crates/formula/      # 公式/数值
crates/planes/       # 跨服 Planes 协议编解码
crates/encoding/     # cp936/GBK 与 BOM 编码
crates/build-meta/   # 构建元数据
crates/script/       # 脚本引擎
crates/script-tool/  # 脚本覆盖率/解析工具
bins/db-srv/         # DBSrv
bins/login-srv/      # LoginSrv
bins/login-gate/     # LoginGate
bins/sel-gate/       # SelGate
bins/game-svr/       # GameSvr 世界宿主
bins/game-gate/      # GameGate
bins/mir2-server/    # 单二进制多角色入口（argv[1] 选六个角色之一）
bins/mir2-mcp/       # GM 命令目录与配置 MCP（stdio）
bins/res-svr/        # 资产补齐下载服务
tools/msgcodegen/    # 从 src/OpenMir2/Messages.cs 生成 messages.rs（含 --check 门禁）
tools/replay/        # 金标准抓包/测试向量回放门禁（逐字节 decode→encode 比对）
tests/golden/        # 金标准抓包（C 线产出，格式见其中 README）
tests/parity/        # 对拍资产：oracle 向量、whitelist.md
```

## 本地门禁

完整合并门禁见仓库根 [`docs/merge-gate-checklist.md`](../docs/merge-gate-checklist.md)。在 `mir2-rs/` 下运行：

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p msgcodegen -- --check   # 消息号表与 C# 源漂移门禁
```

在仓库根（`mir2-rs/` 的上一级）运行：

```sh
python -I -B tools/hygiene/docs_anchor_gate.py --prose --base walgit/master
python -I -B tools/whitelist/t_reservation_gate.py check
python -I -B mir2-rs/tests/parity/m3/m3_whitelist_registry_audit.py audit
python -I -B tools/hygiene/tool_selftest_gate.py --inventory
python -I -B tools/hygiene/tool_selftest_gate.py
```

工具门全量耗时长，记录 `TOTAL` 行与 rc（口径见 [`docs/AGENTS.project.md`](../docs/AGENTS.project.md)「门禁声称纪律」）。

## 编码约定

协议层一律按**原始字节**处理文本（线上是 GB2312/GBK 字节流），不在本层做 UTF-8 转换；
需要展示时由上层显式解码（参照 `HUtil32.GetString` 的 gb2312 语义）。
