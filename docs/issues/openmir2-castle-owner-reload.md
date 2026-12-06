# openmir2-castle-owner-reload（攻城 S6：重启后再解析城主）

> 状态：**实现中（2026-12-06，作者 `openmir2-84`，派工 / 裁定 `opc-fb`）**。tier = **L**。
> 上游：设计件 `docs/issues/openmir2-castle-batch-design.md`（D2 裁定 = B「修」）；白名单 T-131 反向登记。
> 基线 `bbe85fee5`（master，已含行会批 S1/S3 与 811 布局）；分支 `card/castle-owner-reload`。

## 0. 一句话

oracle 的 `MasterGuild` 只在 `UserCastle.LoadConfig`（`src/M2Server/Castle/UserCastle.cs:231`）与
`GetCastle(GuildInfo)`（同文件 `:539`）赋值，而 `CastleMgr.Initialize`（`src/GameSrv/GameApp.cs:213`）
早于 `GuildMgr.LoadGuildInfo`（`:245`）⇒ **即使 `SabukW.txt` 的 `OwnGuild` 非空，装载期也解析成
null**（白名单 T-131 登记的相位事实）。本卡按 D2-B 反向：本仓宿主的装载顺序本来就是「行会先、
城堡后」（`guild_runtime::startup` 在城堡装载之前），`hydrate_castle` 结束时按 `OwnGuild` 再解析
`master_guild`（行会存在才挂，id 用稳定哈希）⇒ 重启后城主保留，折扣门（A10）、管理 NPC 掌门门、
`$OWNERGUILD` 变量在重启后与运行期一致。**这是本仓首个「城主可在无运行期授城的情况下存在」的路径，
故必须带反向登记与牙。**

## 1. oracle 事实（冻结面）

- `src/M2Server/Castle/UserCastle.cs:230-232`（`LoadConfig`）：
  `MasterGuild = SystemShare.GuildMgr.FindGuild(OwnGuild)`。
- `src/GameSrv/GameApp.cs:213` `CastleMgr.Initialize()`（内部调 `castle.Initialize()` → `LoadConfig()`）；
  `:245` `GuildMgr.LoadGuildInfo()`；`:246` `CastleMgr.LoadCastleList()`（只跑 ctor，不 `LoadConfig`）。
- ⇒ 两个后果：①`OwnGuild` 为空（部署 `Castle/Castle/SabukW.txt:3` `OwnGuild=`）时 `FindGuild("")`
  为 null；②即使非空，装载期行会表也为空 ⇒ 仍 null。oracle 运行期唯一非 null 路径是
  `GetCastle(GuildInfo)`，而它经接口桩不可达（设计件 §1.2）。
- `FindGuild` 是**精确名字比较**（`src/M2Server/Guild/GuildManager.cs:66-76`）⇒ 行会不存在时返 null，不给幽灵城主。

## 2. 实现（写集：2 个源文件 + 白名单 + 本卡）

- `mir2-rs/bins/game-svr/src/castle.rs`
  - 新增 `pub fn guild_id_of_name(name: &str) -> GuildId`：FNV-1a 64 稳定映射（**不用运行期下标**：
    下标会随装载顺序/重启漂移，城主 id 不稳定）。
  - `hydrate_castle(...)` 新增参数 `guilds: Option<&mir2_world_bevy::GuildManager>`；在函数尾：
    `own_guild` 非空 **且** `guilds.find_guild(own_guild).is_some()` ⇒
    `master_guild = Some(guild_id_of_name(own_guild))`，否则 `None`。
- `mir2-rs/bins/game-svr/src/lib.rs`：城堡装载块把已有的 `Some(&guilds)` 传入
  （`guild_runtime::startup` 的结果，装载顺序已在前）。
- `mir2-rs/tests/parity/whitelist.md`：T-131 条目末句追加 2026-12-06 反向登记（L，本卡）。
- 不改：模型 `UserCastle`（`is_master_guild_name` 名字口径不动）、折扣/菜单判定、落盘路径。

## 3. 判据与牙

| 用例 | 断言 | 牙（改坏 ⇒ 红） |
| --- | --- | --- |
| `hydrate_restores_master_guild_from_own_guild` | `OwnGuild="GuildA"` + 会表有 GuildA ⇒ `master_guild = Some(guild_id_of_name("GuildA"))`；`is_master_guild_name(Some("GuildA"))` 真；`MerchantCastleBinding::member_price_applies` 真；`own_guild` 原样 | 删掉再解析块 ⇒ `master_guild=None` 三条全红 |
| `hydrate_master_guild_none_when_empty_or_missing` | `OwnGuild` 空 ⇒ None；`OwnGuild="GuildB"` 但会表无 ⇒ None | 把「行会存在才挂」改成无条件挂 ⇒ 第二条红 |
| `guild_id_is_name_stable_across_manager_order` | 同一会名在两种装载顺序下得到同一 id，且等于 `guild_id_of_name` | FNV 换成运行期下标 ⇒ 两个顺序 id 不同，红 |

分级 = L：装载期一个函数；无 RNG、无帧面、无玩家可达触发（`OwnGuild` 空时不生效）；真机面只有
「手工把 `OwnGuild` 写进 SabukW 后重启」这一运维路径。证据见 §4。

## 4. 证据（红→绿 + 门）

证据目录：`E:/UserTemp/castle-owner-reload-evidence/`（私有 target `E:/UserTemp/att-same-batch-target`）。

### 4.1 牙（变异 → 红 → 还原）

| 变异 | 结果 | 原文摘要 | 日志 |
| --- | --- | --- | --- |
| A：再解析结果改 `None`（= 删掉这一跳） | **红**：`hydrate_restores_master_guild_from_own_guild`、`guild_id_is_name_stable_across_manager_order` 双红（14 passed / 2 failed，rc=101） | `master_guild` 断言（`castle.rs` 用例内 panic） | `red-mut-a.txt` |
| B：FNV → 运行期下标（`guilds.names().position`） | **红**：同上双红（14 passed / 2 failed，rc=101） | 装载顺序不同 ⇒ id 不同 | `red-mut-b.txt` |
| 还原（sha256 与备份逐字节相同）+ 复跑 | **绿**：`castle::persist_tests` 16 passed / 0 failed，rc=0 | sha256 `a6d12389…` | `green-restored.txt` |

### 4.2 基线与门

- `cargo test -p game-svr --lib`：**2782 passed / 0 failed / 250 ignored**，rc=0（`green-lib.txt`；含本卡 3 条新用例）。
- `cargo fmt --all -- --check`：rc=0。
- `clippy --workspace --all-targets -- -D warnings`：首轮本机进程被环境内存杀（截断件 `gate-clippy.txt`）；
  总监统一门跑出唯一红 —— `castle.rs` 的 `hydrate_castle` 8 参触发 `clippy::too_many_arguments`。
  修法按仓内先例（`ShopPriceInputs`）把注入参数收进 `HydrateCastleInputs<'_>`（`castle`/`cfg` 仍按位置传），
  不用 `#[allow]`；行为与测试期望不变。复跑 `cargo clippy -p game-svr --all-targets -- -D warnings`：
  **rc=0**（`gate-clippy-pkg.txt`）；workspace 级仍交总监统一门复核。
- 重构后复跑 `cargo test -p game-svr --lib`：2782 passed / 0 failed / 250 ignored，rc=0
  （`green-lib-after-refactor.txt`）；`cargo fmt --all -- --check` rc=0。

## 5. 明确不做 / 残留

- 不做：运行期授城（S1 另卡）；申请攻城/自动占领（S2/S3）；`GetCastle` 的广播/`RefMemberName`
  副作用（属 S1/S3）；`OwnGuild` 陈旧（行会被删）时的清理策略——按 `FindGuild(null)` 语义**不挂**
  即可（文件里仍留旧名，与 oracle 的「文件值原样」一致）。
- 残留：dirty SabukW（`OwnGuild` 指向已删除行会）⇒ 无主但文件不清理；S1 落地时应复用
  `guild_id_of_name` 保证 id 口径一致。
