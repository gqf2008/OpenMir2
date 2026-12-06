# openmir2-bonus-abil-writeback（P1）：A04 加点后存档不回写 `BonusAbil` —— 点数已扣、重登丢加成

> 卡：`openmir2-bonus-abil-writeback`（P1；作者 `openmir2-48`）。
> 起点：`walgit/master` = `45647332b`（2026-12-06）。判级：**tier=L**（存档构造器可单测钉住；
> 真机复核可选，见 §6）。
> 白名单：**T-330** 已由唯一取号入口预约（`python -I tools/whitelist/next_t.py --card
> openmir2-bonus-abil-writeback` ⇒ `T-330`，2026-12-06T12:24:43Z「在用」；见
> `mir2-rs/tests/parity/T-RESERVATIONS.md`）。处理口径见 §7。
> 关联：A03/A04 车道卡 `openmir2-oracle-defect-chat-abil`（已合 master `a1e9a7a9e`）。
> **本卡不属于 A04 的返工**：A04 只改 inbound 解码与会话内应用，未动存档路径；总监
> 2026-12-06 窗口复盘确认「A04 未触及存档路径，不判 A04 失败」。

## 1. 结论（P1）

真机窗口（2026-12-06 20:05–20:10，栈 `3af12b199`，角色 `t290hair0`/账号 `mir2test`）实测：

- 会话内加点**生效**：`CM_ADJUST_BONUS(1043)` 两批各出 `[752, 52, 657]`；52 的
  `DC@10/MaxHP@30/MaxMP@34` 与加点前逐字段相同（1541/413/498，oracle 尾段覆盖）；
  非法支恰一条红字（`param=14591`，正文「非法数据调整!!!」），无 752/52/657。
- **存档不回写加成**：`characters.BonusPoint` 已扣（15 → 9 ✓），但
  `characters_bonusability.*` **一行未变**（仍 AC=1 MAC=2 DC=3 MC=4 SC=5 HP=6 MP=7
  HIT=8 SPEED=9 RESERVED=10；预期 DC 3→6、HP 6→8、MP 7→8）✗。

**影响**：玩家加掉的 6 点已经记账扣减，而加成没有落库 ⇒ 下次登录读回旧 `BonusAbil`
（点数与加成不一致），**已分配点数丢失**；同一账号可反复复现、反复丢。属数据正确性 P1。

## 2. oracle 依据（逐条引原文，master tip `45647332b`）

- oracle 存档体（`MakeSaveRcd`）**有**这一笔——
  `src/GameSrv/Word/WorldServer.cs:1284` `BonusAbil` 原文：
  `playerInfo.BonusAbil = playObject.BonusAbil;`
  （下一行 `:1285` 是 `playerInfo.BonusPoint = playObject.BonusPoint;`。）
- Rust 存档构造器**缺**这一笔——
  `mir2-rs/bins/game-svr/src/lib.rs` 的 `build_save_record_with_map_name`（tip 第 17047 行起）
  在 `rec.data.bonus_point = sg.bonus_point;`（tip 第 17115 行；注释只引 `MakeSaveRcd :1285`）
  回写点数，**全仓没有 `rec.data.bonus_abil` 赋值**：
  `git grep -n "rec.data.bonus_abil" -- mir2-rs` 为空。构造器从 `saved.record.clone()`
  起步、只覆盖列出的字段 ⇒ `bonus_abil` 停在**登录载入值**。
- 记录字段类型：`mir2-rs/crates/storage/src/playerdata.rs:640` `bonus_abil` 为
  `Option<NakedAbility>`（`CharacterData`）。
- 会话侧真值写点（A04 已落地）：`mir2-rs/bins/game-svr/src/lib.rs` 的
  `bonus_abil_delta` 分支把增量逐字段 `wrapping_add` 进 `sg.equip.bonus_abil`（tip 第 8193 行起）。
- db-srv 写点（**不是缺陷点**）：`mir2-rs/bins/db-srv/src/playdata.rs:728` `save_bonusability`
  是 UPDATE-only（与 C# `SaveBonusability` 1:1）；编排处
  `mir2-rs/bins/db-srv/src/playdata.rs:853` `bonus_abil` ——`d.bonus_abil` 有值就按**传入值**
  UPDATE，`None` 时只记 `[Exception] PlayDataStorage.SaveBonusability: BonusAbil 缺失`
  且不动表。⇒ 本次 UPDATE 写回的正是旧值，缺陷在上游存档体。

## 3. 根因

`MakeSaveRcd` 两笔（`:1284` BonusAbil、`:1285` BonusPoint）在 Rust 构造器里只落了后一笔；
`sg.bonus_point` 与 `sg.equip.bonus_abil` 在加点成功支是同时更新的（§2 两写点），存档只取其一
⇒ 重登读回「点数已扣、加成未变」。

## 4. 修复建议

1. 在 `build_save_record_with_map_name` 的 `rec.data.bonus_point = sg.bonus_point;` 同段，
   按 oracle `:1284` 回写：`rec.data.bonus_abil = Some(<sg.equip.bonus_abil 的对应类型>.clone())`
   （会话侧 `game_svr::ability::NakedAbility` 与记录侧 `storage::playerdata::NakedAbility`
   若不同型，按仓内既有转换点取一实现，不新造复制语义）。
   注释引 `MakeSaveRcd :1284`，与相邻 `:1285` 注释成对。
2. 回归测试（tier=L）：
   - 存档构造器单测：构造会话 → 走 `CM_ADJUST_BONUS` 成功支（或等价地直接改
     `sg.equip.bonus_abil`/`sg.bonus_point`）→ `build_save_record_with_map_name` →
     断言 `rec.data.bonus_abil` 等于会话值、`rec.data.bonus_point` 同点数值。
     **红牙**：删掉回写行 ⇒ 断言红（记录仍是载入值）。
   - db-srv 侧若尚无「记录带新值 ⇒ 表行变」的往返用例，补一条（现有 `save_bonusability`
     的 UPDATE 语义用例可复用）。
3. 不改变任何线上帧面：52/752/657 的 A04 判据须原样回归（本卡不应触碰帧路径）。

## 5. 验收判据

- [ ] 存档构造器单测红→绿（删回写行必红；红→绿留痕）。
- [ ] `cd mir2-rs && cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、
      `cargo test --workspace`、`cargo run -p msgcodegen -- --check` 全绿（五门在待合并分支上跑）。
- [ ] 52/752/657 现有 A04 判据零回归。
- [ ] 白名单 T-330 按 §7 处理；合并结果树上跑 `python -I tools/whitelist/t_reservation_gate.py check`。

## 6. 可选真机复核（非 R 必需）

同 §8 窗口路径重跑一次：加点 → 退出 → 直连 MySQL 读 `characters_bonusability`，
期望 DC 3→6、HP 6→8、MP 7→8（`BonusPoint` 15→9 不变）。若走真机，建议与下次窗口并批。

## 7. 白名单登记（T-330）

- 现状：该偏差**不在** `mir2-rs/tests/parity/whitelist.md` 任何登记行——
  `B-118` 是「加点永不生效」本体（C# 侧缺陷复刻索引，已由 A04 修复臂）；
  `S4B-1` 是取档附属表异常吞错；`T-201` 是加点成功支的 657/戒指残余；
  `T-320` 是 A03/A04 修复臂登记。均不覆盖「存档不回写 BonusAbil」。
- 已按唯一取号入口预约 **T-330**（`mir2-rs/tests/parity/T-RESERVATIONS.md`，状态「在用」）。
- 修复合入时二选一（总监口径）：① 在 whitelist 增 T-330 行并标记「已收敛/修复」留痕；
  ② 把预约行改「已释放」（号不回收）。合并在结果树上跑 `t_reservation_gate.py check`。
- 注：`next_t.py` 只管理 `T-*` 空间；`S-*`/`S4B-*`/`B-*` 是分节序号（无预约器），故采用 T-330。

## 8. 复现（窗口原样）

1. 栈 ≥ `3af12b199`；角色 `t290hair0`（Id 13586，Lv42，账号 `mir2test`），`BonusPoint=15`。
2. 发 `CM_ADJUST_BONUS(1043)` 两批：`recog=12`（DC+3，body DC 位 `0300`）与
   `recog=9`（HP+2/MP+1）；body = 20B = 10×u16 LE（DC MC SC AC MAC HP MP Hit Speed X2）。
3. 正常退出 → 直连 MySQL 只读：`characters.BonusPoint` 与 `characters_bonusability.*` 前后对比。
   实测：15→9；bonusability 未变（应 3/6/7 → 6/8/8）。

## 9. 证据（2026-12-06 窗口）

- `E:/UserTemp/window-20261206/s3/RESULT.log`（§3 全文：快照、帧面判读、四段判定表）
- `E:/UserTemp/window-20261206/s3/before-20261206T120218Z.json`、
  `after-20261206T120705Z.json`、`after-20261206T120714Z.json`
- `E:/UserTemp/window-20261206/s3/{invalid,ok}/frames.ndjson`（帧面判读输入）
- 判读工具：`E:/OPC/docs/handoffs/window-20261206-tools/db48_read.py`（只读快照）、
  `frames48_read.py`（§3 帧面）。DB 口令运行时从 `E:/MirServer/DBServer/dbsvr.conf` 读取，
  不打印、不落盘。

## 10. 不在本卡范围

- A03/A04 本体行为与判据（已合 `a1e9a7a9e`，勿回归）。
- 取档异常吞错（`S4B-1` 残余）、657/戒指残余（`T-201`）。
- 客户端面板预览/回落（GUI 口径，窗口记 N/A）。
