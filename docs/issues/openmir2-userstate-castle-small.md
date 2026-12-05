# openmir2-userstate-castle-small — 查看他人资料帧 / 城堡成员折扣 / 过期登记订正（S3 车道）

> 状态：**已实现送审**（2026-12-05，作者 `openmir2-cd`；派工：项目总监 `opc-fb`）。
> 工作令：`E:/OPC/docs/handoffs/server-g2-impl-order-20261205.md`「车道 S3」；缺口总表
> `E:/OPC/docs/handoffs/server-gameplay-gaps-social-20261205.md` §1 #5、§1b P3、§5。
> 车道：`.worktrees/userstate-castle-small`，分支 `card/userstate-castle-small`；基点 `walgit/master` =
> `9e124ad2c820d67ccb70ec8dfc4da5ab1af37e94`（交付前按总监要求 rebase 到当时的 `walgit/master`）。
> 写集：`lib.rs` 的 `handle_query_user_state_cmd` / `shop_context` 及其直接调用点与 `itemwire` 调用；
> `queryuser.rs` / `useitem.rs` 注释订正；`mir2-rs/tests/parity/whitelist.md` 两条订正；本卡面与证据。
> 定向构建：车道私有 `CARGO_TARGET_DIR=E:/UserTemp/s3-userstate-target`（共用 `ntf-merge-gates-target`
> 已归总监门禁单写者——跨 worktree 共用会把 freshness 判给别的车道的产物，见 §5）。工作区级全量门归总监。

## 1. 三块结论

| 缺口 | 结论 | 改动 |
| --- | --- | --- |
| #5 `SM_SENDUSERSTATE` 资料帧 | **真**（三半：会名、封号、装备变换全部缺失） | 生产函数读目标会话行会缓存；逐槽按 oracle 顺序做 `ChangeItemWithLevel`/`ChangeItemByJob` |
| P3 城堡成员价 | **真**（`shop_context` 写死 `castle_member=false`） | 调用方按 `MerchantCastleBinding::member_price_applies` 计算并传入；10 个调用点 |
| §5 过期登记 | 5 条里 4 条真过期、1 条不归本车道 | 逐条加带日期订正（不删行、不改判据）；`chat.rs` 归 S1 |

## 2. #5 `SM_SENDUSERSTATE`（查看他人资料帧）

- **生产点唯一**：`lib.rs::handle_query_user_state_cmd`（区 k 派发 + Local 补臂；全仓 `smframe::sm_senduserstate`
  只此一处）。
- **会名 / 封号**：oracle `ClientQueryUserInformation`（`src/M2Server/Player/PlayObject.Operate.cs:71`）的
  `:82-86`——`MyGuild != null` 才写 `GuildName`，`GuildRankName` 恒写。本侧读**目标**会话的
  `guild_cmd::GuildSession`（`guild_name: Option<String>` / `rank_name: String`；登录 `materialize` 与
  1038/1039/重载维护，与 `PlayObject.MyGuild` 同源缓存），不另读 `GuildManager`。
- **装备展示变换**（同一函数的 `:93-106`）：
  - `ChangeItemWithLevel`（`src/M2Server/Actor/BaseObject.Abil.cs:99`）：仅 `Shape=9` wing 且 `StdMode 10/11`，
    `level>20` 分 20..39 / 40..49 / ≥50 三档加 AC/MAC/DC/MC/SC；
  - `ChangeItemByJob`（`src/M2Server/Player/PlayObject.cs:4711`）：龙系外观（`22/198`、`26/199`、`19/200`、
    `10|11/10`、`15/201`、`5|6/37`）与 `StdMode 53`（棒棒糖/奖牌）按职业裁剪；
  - Rust 顺序：`upgrade_std_item`（`Desc` 差量）→（Dress 槽）`change_item_with_level` →
    `change_item_by_job` → `encode_client_item_prepared`。**不能**用 `encode_client_item`（会在已变换模板上
    二次叠 `Desc` 差量）；与 `enter.rs::send_use_items_tail`（登录装备链）同口径。
  - 入参取**目标**的 `equip.abil.level` / `equip.job`（不是查询者的）。
- `ExistLover` / `LoverName`：oracle 在该函数**不赋值**（`UserStateInfo` ctor 默认 `false` / 空串）⇒ 本侧
  `false` / `""` 正确；原注释「未建模」更正为「oracle 不赋值」。
- 非玩家目标在 C# 触发 `InvalidCastException` ⇒ 不发帧（照旧，登记保留）。

## 3. P3 城堡成员价

- oracle `GetUserPrice`（`src/GameSrv/Npc/Merchant.cs:767`）：`CastleMerchant && Castle != null &&
  Castle.IsMasterGuild(MyGuild)` ⇒ `n14 = max(60, round(PriceRate * CastleMemberPriceRate/100))`，
  `result = round(nPrice/100 * n14)`；否则走 `PriceRate`。
- 定价公式本体在 `crates/formula/src/shop.rs`（`castle_merchant && castle_member` 分支，已有对拍）；
  三合取判定有单一实现：`crates/world-bevy/src/castle_tax.rs::MerchantCastleBinding::member_price_applies`。
- 宿主：`handle_shop_cmd_inner` 已有 `mcastle_index`（`merchant_castle_index` + 越界过滤）与会话行会名 ⇒
  算 `castle_member` 传给 `shop_context`。10 个调用点：制药 1（费用不走 `GetUserPrice`，口径一致）+ 商店
  交互 8（选单/卖价查询/卖出/买入/详情/修价查询/修理/制药臂）+ 仓库 1（`mcastle=false` 恒 `false`）。
- **可达性：现网不可达**——无城主（`castle.rs::is_master_guild_name` 生产恒 false，whitelist T-131；
  `GetCastle` 生产无调用者）⇒ 生产值恒 `false`，卡面记录；构造级夹具造城主钉住 `true` 臂（§4）。

## 4. 用例与牙

| 用例 | 调用的生产函数 | 期望值 oracle 锚 | 牙（改坏 ⇒ 红在哪） |
| --- | --- | --- | --- |
| `tests::query_user_state_uses_target_guild_and_item_xforms` | `handle_query_user_state_cmd` | `src/M2Server/Player/PlayObject.Operate.cs:82-86`（会名/封号）、`BaseObject.Abil.cs:99`（45 级 40..50 档）、`PlayObject.cs:4711`（战士龙戒） | 去 `change_item_by_job` ⇒ 龙戒段断言红（`red-A-no-byjob.out`）；禁 `change_item_with_level` ⇒ 衣段红（`red-B-no-withlevel.out`）；读 viewer 会话 ⇒ 会名红（`red-C-viewer-session.out`） |
| `tests::query_user_state_frame_fields_and_non_player_guard`（既有） | 同上 | 字段序/非玩家门（原样） | 保持绿（与 #5 无回归） |
| `zone_command_tests::shop_castle_member_discount_buy_path` | `handle_zone_command_with_tail_and_shared(CM_USERBUYITEM)` → `handle_shop_cmd_inner` | `src/GameSrv/Npc/Merchant.cs:767`（城主 8 折 = 80） | 宿主把 `castle_member` 写死 `false` ⇒ 城主臂 420→400 红（`red-D-member-false.out`）；`member_price_applies` 取反 ⇒ 城主臂红 |

用例 1 显式建**两个不同会话**（viewer `hero` 有 `hero会`/10 级/法师；被查询者 `tgt` 有 `沙巴克`/45 级/战士、
Dress 槽 wing 衣 + 槽 7 龙戒），读错会话必红。

绿跑（证据 `green-*.out`）：`query_user_state` **2 passed**；`shop_castle_member` **1 passed**；
`a34_slice2` **7 passed**（商店五条回归）；`make_drug` **6 passed**（制药调用点回归）；均 0 failed。
每次变异后恢复，`lib.rs` sha256 与基线 `e5ea3a5502ed3946400682089f22af614a5d87c5577e29c4e0f97d6bcc59d507`
逐字节相等（`sha-base.txt`）。

## 5. 共用 target 目录事故（工具面，已上报总监）

2026-12-05 23:11–23:20：在共用 `E:/UserTemp/ntf-merge-gates-target` 下，`game-svr` 单元跨 worktree 命中了
别的车道写下的 fresh 产物（跑出的 exe `--list` 缺本车道新用例；编译期依赖 rmeta 报的是 `fd476919f` 形状的
`set_attack_flags` / `AttackSkillInput.fire_hit_skill`，而本基点树没有这些字段）。结论：同名工具的 freshness
按相对路径 + 记录 mtime 判定，等锁不能解决，定向证据通道失效。总监裁决：共用目录只归门禁单写者，各车道
私有 target；本卡全部定向证据来自 `E:/UserTemp/s3-userstate-target`。

## 6. §5 过期登记订正（只加带日期订正，不删行、不改判据）

| 位置 | 订正 |
| --- | --- |
| `lib.rs::handle_query_user_state_cmd` 文档注释 | 会名/封号与两个装备变换已接；`ExistLover`/`LoverName` 措辞更正为「oracle 不赋值」 |
| `lib.rs::shop_context` 的 `castle_member` 注释 | 已由调用方按三合取计算；「城堡/行会未建模」更正；现网不可达（T-131） |
| `queryuser.rs::build_user_state_buffer` 文档注释 | 变换在调用方按 oracle 顺序施加，缓冲构造只拼字段 |
| `useitem.rs` 模块头 IT-09/IT-10/IT-11/IT-13 | 「未实现，T-17」已过时——实现在 `eat_move.rs` move 组（带日期订正行；原行保留） |
| `mir2-rs/tests/parity/whitelist.md` T-47 | 「残余：`SM_SENDUSERSTATE` 仍缺变换」已补齐（同日订正，**不取新号**） |
| `mir2-rs/tests/parity/whitelist.md` T-138 | 「`@@requestcastlewarnow` 未派发」已过时——`guild_official.rs::request_castle_war` 已有派发调用（`:782`）与实现（`:914`） |

不归本车道：`chat.rs` 模块头「仍未接…`@` 命令系统」属 S1 写集，总监已转 S1 顺手订正。
会名/封号那一半按符号名扫过 `docs/issues` 与 `whitelist.md`，**没有既有登记行**（命中的 T-98 是
`DelGuild` 会话清残留，不同条）⇒ 以带日期注释订正 + 本卡记录。

## 7. 已知限制 / 未做

- P3 生产不可达（无城主）：只有构造级证据，真机窗口不可观测（与 T-131 同族）。判级（R/L）由 reviewer
  在 `review` 里写；本卡不代替判级。
- 行会名/封号取**目标会话缓存**（与 oracle `PlayObject.MyGuild` 同源）。T-98 的 GM `DelGuild`/`ReloadGuild`
  后 bound 会话会名残留问题按原登记处理，不在本卡。
- `ExistLover`/`LoverName` 保持默认（oracle 不赋值）。
- 未跑工作区级全量门（归总监）；未跑真机对拍（#5 为展示层字节、P3 不可达）。
- 未取新 `T-*`/`D-*`/`B-*` 号——本卡无偏离，全部照 oracle。

## 8. 证据目录与复跑

`docs/issues/evidence-userstate-castle-small-20261205/`：

- `sha-base.txt`（变异前 `lib.rs` sha256）
- `red-A-no-byjob.out` / `red-B-no-withlevel.out` / `red-C-viewer-session.out` / `red-D-member-false.out`
- `green-query-user-state.out` / `green-shop-castle-member.out` / `green-a34-slice2.out` / `green-make-drug.out`

复跑（在 `mir2-rs/`）：

```sh
CARGO_TARGET_DIR=E:/UserTemp/s3-userstate-target cargo test -p game-svr --lib -j 4 query_user_state
CARGO_TARGET_DIR=E:/UserTemp/s3-userstate-target cargo test -p game-svr --lib -j 4 shop_castle_member
CARGO_TARGET_DIR=E:/UserTemp/s3-userstate-target cargo test -p game-svr --lib -j 4 a34_slice2
CARGO_TARGET_DIR=E:/UserTemp/s3-userstate-target cargo test -p game-svr --lib -j 4 make_drug
```

**rebase 到 `walgit/master 90f62ca00` 后的回放**（代码树 = 交付 head 的树；输出 `green-rebased-*.out`）：

| 过滤 | 结果 |
| --- | --- |
| `query_user_state` | 2 passed / 0 failed |
| `shop_castle_member` | 1 passed / 0 failed |
| `a34_slice2` | 7 passed / 0 failed |
| `make_drug` | 6 passed / 0 failed |

文档 / 格式门（在交付 head 上）：`cargo fmt --check` rc=0；散文锚门 GREEN（检查 8 / 悬空 0 / 越界 0 /
符号缺失 0 / 高churn 0）；预约门 GREEN（299 行）；白名单锚门 ALL PASS（671 条）。

## 9. 残留物清单

- 车道私有 target `E:/UserTemp/s3-userstate-target`（保留供复跑，不删）。
- worktree `.worktrees/userstate-castle-small`（D62：保留，是身份/名册）。
- 插入/变异脚本在 `E:/UserTemp/`（`s3_insert_tests.py` 等，非仓库文件；不删也不入库）。
- 本线未起停任何服务端/客户端，未登账号。
