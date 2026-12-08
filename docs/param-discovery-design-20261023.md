# 对拍台「参数发现」设计（卡 `openmir2-window-param-discovery`）

- 状态：**已落 `tools/probe/param_discovery.py`**（2026-10-23 返工版，worker-64；
  同日按卡 `openmir2-window-discovery-rules` 扩到 5 条规则 + `computed` 第三类，见 §2.3/§2.4）。接线（`card_window.py --discover` 等）
  不在本卡写集，另开卡 `openmir2-window-discovery-wiring`。
- **2026-10-23 晚增补**（卡 `openmir2-discovery-bagitems-201`）：`SM_BAGITEMS(201)` 规则族已落地
  （`make_index` / `item_name` / `takeon_where`，见 §2.5）。正文里「本版不实现 201 规则 / 恒红」的措辞
  是**上一版的历史记录**，已被 §2.5 取代；`combat_hit`（`target_*` / `hit_dir`）仍不可推导。
- 红线（卡 acceptance）：推导不出就 fail-closed（`scenario-error`，rc=2），**绝不**用默认值/猜值；不改任何场景的 `required` 声明。
- 口径纪律（返工后）：**「推导」与「规则」严格分栏**。规则 = 部署经验假设，必须显式标注并写清代价；推导 = 帧语义 + oracle 出处。
- **产物现场缺失登记（2026-12-08，卡 `openmir2-parity-pickup-npc-refresh`）**：本文引用的 `runs/w24-*`（如 `w24-csharp-npc_auto` / `w24-rust-npc_auto`）产物不在 `E:/tmp/conformance/runs/` 现场，仅存于历史/归档；按缺失登记，不再作为可复现证据路径。

## 1. 现状

15 个场景里 9 个声明了 `required` 运行时变量；`--check-scenario` 对它们一律 rc=2（`refusing to send guessed values`）。
`card_window.py` / `run_dual.sh` 目前不传 `--var` ⇒ 参数化 run 起跑即卡住。

## 2. 推导源（每个变量一行：类别 + 来源帧 + 字段 + oracle 出处）

| 变量 | 类别 | 来源 | oracle 出处 / 依据 |
|---|---|---|---|
| `self_x` / `self_y` | **推导** | `SM_LOGON(50)` 的 `param` / `tag` | `src/M2Server/Player/PlayObject.cs:1128-1131` `SendLogon()` 的 `Messages.MakeMessage(SM_LOGON, ActorId, CurrX, CurrY, HUtil32.MakeWord(Dir, Light))`（param=CurrX、tag=CurrY、recog=ActorId）。实测一致性（`50 recog=191 param=7 tag=12` ↔ DB `characters` `B013 CX=7 CY=12`）只作**佐证**，不是出处 |
| `merchant_actor` | **推导** | `SM_MERCHANTSAY(643)` 的 `recog` | 643 是 NPC **应答点击**才发出的说词面板：`NormNpc.Click → GotoLable(@main) → RM_MERCHANTSAY`（`src/M2Server/Npc/NormNpc.cs:68-73,1615`；`src/M2Server/Player/PlayObject.Message.cs:1721-1724`）。点击入口 `PlayObject.Base.cs:674-695 ClientClickNpc` = `FindMerchant(actorId) ?? FindNpc(actorId)` |
| `npc_actor` | **推导**（有 643 时）/ 退化为**规则** | 优先 `SM_MERCHANTSAY(643).recog`；无 643 时 `SM_TURN(10)` 首个 `recog != 自身` | 643 同上一行（实证：该 actor 应答了点击）。退化规则唯一依据是 `PlayObject.Message.cs:1542` `MakeMessage(SM_TURN, ActorId, …)`——那只说明「这个 actor 转了身」，**不说明它是什么**。代价见下方「规则代价」 |
| `king_actor` | **规则**（部署假设） | `SM_MERCHANTSAY(643)` 的 `recog` | 643 只证明「该 actor 应答了本次点击」（`NormNpc.cs:68-73,1615`；`PlayObject.Message.cs:1721-1724`），**不证明是国王**——仓库里全部 643 录制都是赌场庄家（`〖庄〗…@kaiz`）。⇒ `kind=rule`，**不计入**发现能力；点错则 `dlg_select @@buildguildnow` 响亮失败（零帧 ⇒ 末步超时）。见 §2.4 |
| `make_index` / `item_name` | **推导**（§2.5） | `SM_BAGITEMS(201)` 包体里**同一个物品槽**的 `MakeIndex`@100 / `Name`@0 | `PlayObject.Operate.cs:38-64 ClientQueryBagItems()`：`MakeMessage(SM_BAGITEMS, ActorId, 0, 0, ItemList.Count)` + 逐项 `EDCode.EncodeBuffer(ClientItem) + '/'`；记录定长 124B（`ClientItem.WritePacket`）。**帧里没有 StdItem 的 `Index`**；**`item_name` 帧里就有，不查 `StdItems` 表**。上一版「恒红直到有 201 录制」已由 §2.5 取代（真实录制仍待补） |
| `move_x` / `move_y` | **计算**（`kind=computed`） | 场景 `computed` 声明（`derived_from` + `delta`）+ 已推导量 | 目标格是**操作者的选择**而非帧事实（已录帧里没有 `SM_WALK/SM_RUN`）⇒ 由「已推导量 + 场景显式 delta」确定性算出，**不是猜**；oracle `PlayObject.Attack.cs:1365-1428 ClientWalkXY(wIdent, nX, nY)`（`PlayObject.Message.cs:1059-1060`：nParam1=X、nParam2=Y，**绝对**目标格）。见 §2.3 |
| `target_x` / `target_y` | **不可推导** | 目标是**实体**：帧里没有目标格坐标 | fail-closed；**需新帧/新场景**（缺一帧「AOI 出现/实体位置 + 对象类型」）。唯一近似来源 `SM_TURN(10).param/tag` 是**转身者自己**的坐标（`BaseObject.cs:1375`），且不区分怪物/NPC ⇒ 不许冒充 |
| `takeon_where` | **推导**（§2.5） | 同一物品槽的 `StdMode`@15 → `ItemLocation` 槽号 | `M2Share.CheckUserItems`（`src/M2Server/M2Share.cs:376-458`）的逆表；`btWhere` 即 `CM_TAKEONITEM` 的 `nParam2`（`PlayObject.Message.cs:820-821`）。同 StdMode 多槽取最小槽号 |
| `hit_dir` | **不可推导** | 无来源帧 | fail-closed（可由操作者 `--var` 显式给）；还缺「目标实体」一帧 |

### 2.1 `merchant_actor` 为什么必须换掉 `SM_TURN` 规则（返工 blocking-1）

旧实现取「首个 `recog != 自身` 的 `SM_TURN`」当商人。这是**部署经验假设**而非帧语义，两个后果：

1. **任意第三方 actor 会被当商人**：夹具（`SM_LOGON` + 自身 turn + 第三方 actor 777，无 643）在旧实现下得到
   `npc_actor=merchant_actor=777`、`check-all` rc=0。现已改为 fail-closed（`merchant_actor` missing，rc=2），
   并固化为一颗回归牙（牙③）。
2. **会静默通过**：`merchant_dialog` 末步 `wait_for [645,643,100]` 对「点了非商人 NPC ⇒ `@main` 回 643 / `@buy` 不存在回 643/100」
   也成立 ⇒ 场景「绿」但没验证商人语义。

**选用的修法**：`merchant_actor` 改为从 `SM_MERCHANTSAY(643).recog` 推导（Leader 裁决给出的选项 (a)），理由：

- 643 是**该 actor 真的应答了本次点击**的实证（而不是「站在那儿并转了身」），任意第三方 actor 不再可能冒充；
- 与 `npc_click`/`npc_click_auto` 已有的 `auto:last_turn` 语义兼容：agent 先点一次可见 NPC，再读 643 的 `recog`；
- **代价（必须登记）**：643 只证明「这是一个应答点击的脚本 NPC」，**不证明**「它是有 `@buy` 的商人」。
  `merchant_dialog` 末步 `[645,643,100]` 的宽松等待仍在，非商人 NPC 仍可能让它「过」。收紧该等待
  （如只等 645，或断言 643 正文含商人特征）**不属本卡写集**（不许改场景 JSON），另开卡跟进。
- **代价 2**：登录期收帧（`login_only`）里没有 643 ⇒ `merchant_actor` fail-closed。所以 discovery run 必须
  **点一次 NPC**（`auto:last_turn`）才能收 643；这条要求写进接线卡（§5）。

### 2.2 `npc_actor` 的规则代价（明标，不冒充推导）

没有 643 时 `npc_actor` 退化为 `SM_TURN` 规则，输出里 `kind="rule"`，来源帧/字段/seq 全量落盘，便于复审区分。
代价：若首个可见 actor 不是目标 NPC，`npc_click` 会**响亮失败**（`wait_for 643` 超时，
实测 `w24-csharp-npc_click` 的 `run.json` 即 `exit.code=1 step-failed`），不存在静默通过。
`dice_chain` 的 `params.npc_actor=119` 硬编码猜值属**另一个问题**（见 §6.2），本卡不改场景 JSON。

### 2.3 第三类：`computed`（场景声明 + 已推导量的算术）

`move_x`/`move_y` 的语义是**可算不必发现**：`CM_WALK(3011)` 的 `recog`/`param` 是**绝对目标格**，而目标格是
操作者的选择，不是帧里的事实。硬造一个「目标格规则」等于猜；但由「已推导量 + 场景显式声明的 delta」算出来是
**确定性的**，可以两侧各自复算并比对。

场景 JSON 顶层新增可选键 `computed`：

```json
"required": ["move_x", "move_y"],
"computed": {
  "move_x": {"derived_from": "self_x", "delta": 1},
  "move_y": {"derived_from": "self_y", "delta": 0}
}
```

判据形态（`validate_computed`，全部 fail-closed）：

| 情形 | 结果 |
|---|---|
| 声明合法，基准量推得出 | `value = base + delta`，`kind="computed"`，`source={kind, computed_from, delta, base_value, base_source}` |
| 缺 `delta` / `delta` 不是 int（`bool` 不算）/ 出现未知键 | `DiscoveryError` ⇒ 该场景 `cls=error`、rc=2（**场景坏掉**，不是「缺变量」） |
| 键不在 `required` 里 | 同上（声明了却不用 = 场景坏掉） |
| `derived_from` 指向另一个 `computed` 变量 | 同上（不支持链式，避免环） |
| 基准量推不出（如没有 `SM_LOGON`） | 该变量**连锁 fail-closed**：进 `missing`，`cls=missing`，rc=2；**绝不拿 0 顶替** |
| 没有 `computed` 声明（单变量推导入口 / 旧接线） | 该类变量照旧 `missing`，**绝不猜 delta** |

**与 `derived`/`rule` 分开计数**：`check_all` 的分类优先级 `rule > computed > derived`，
`computed` 行**不计入**「发现能力已验证」，`SUMMARY` 里单独一栏。

**`mir2_probe` 的可见性**：`computed` 是**声明性注记**，不是步骤 DSL——`mir2_probe` 不读它，无新 step 类型、
不改 send/wait 语义；只是把它加进顶层可选键，否则带声明的场景会被 `unknown key(s)` 拒绝
（`mir2_probe.load_scenario` 的 `_need_keys(optional=…)`）。实测：加声明后 `--check-scenario` rc=0。

### 2.4 `king_actor` 实测结论：**归 rule，不是 derived**（复审 `1e9f6315` 改判）

国王对话与商人同路：`NormNpc.Click → GotoLable(@main) → RM_MERCHANTSAY`，帧是同一个 `SM_MERCHANTSAY(643)`，
`recog` 是**应答本次点击的 actor**。最初据此加 `RULES["king_actor"]（kind="derived"）`，复审指出**证据与分类不匹配**，成立：

- **唯一可引用的「实测」录制 `w24-csharp-npc_auto` 的 643 正文是 `〖庄〗…@kaiz`（赌场庄家）**，不是国王
  ⇒ 它只证明「643.recog = 本次点击的 NPC」，**没有证明国王可推**。
- 复核全仓录制：**所有 643 帧都是 `〖庄〗…`**，没有任何一帧含 `@@buildguildnow` 或国王名。
- 默认 discovery 场景 `npc_click_auto` 点的是「最近的非自己 `SM_TURN`」——录制里就是庄家。**当前 DSL 没有任何
  可执行步骤能让 discovery 点中国王**（`click_npc` 只支持字面 recog / `auto:last_turn`；按正文内容选 NPC 会改 DSL，
  本卡禁止）。
- ⇒ 按本文件自己的分栏定义（`derived` = 帧语义直接推出 ✅ / `rule` = 部署假设 ❌），king 只能记 `rule`。

**为什么没选「正文语义校验」方案（b）**：校验方案需要 (i) 先点中国王拿到 643、(ii) 再断言正文含
`@@buildguildnow`/国王名。仓库里**没有点中国王的路径，也没有任何国王 643 录制** ⇒ 正向路径无法验证，
只能写成一段没有覆盖的代码；而且**默认 discovery 仍会点到庄家**，校验只会把「错值」变成「missing」，
不产生任何新的可跑场景。故按 Leader 给的二选一取 **(a) 改判 `rule`**。

**改判后的行为与代价**：

- `king_actor` 仍从 `RULES` 取值（`kind="rule"`，来源帧/字段/seq 照常落盘），`check_all` 的 `cls` 由
  `rule > computed > derived` 优先级判为 `rule`；`SUMMARY` 由 `derived=5 rule=0` 变为 `derived=3 rule=2`。
- **不计入**「发现能力已验证」（与 `npc_actor` 的 `SM_TURN` 退化规则同栏）。
- 点错国王（默认 discovery 就是庄家）时**响亮失败**：`ClientMerchantDlgSelect → UserSelect → GotoLable`
  查不到 `@@buildguildnow` ⇒ 零帧 ⇒ 末步 `wait_for [643,100]` 超时。**不会静默通过**。
- 真解锁条件（留给后续卡）：一个**能点中国王的 discovery 场景/步骤**（或 `--discovery-scenario` 专门场景 +
  角色预先停在国王身边），再叠加 643 正文校验，才能把 king 提回 `derived`。

### 2.5 `SM_BAGITEMS(201)` 规则族（卡 `openmir2-discovery-bagitems-201`，2026-10-23）

**帧体**：`header = MakeMessage(SM_BAGITEMS(201), ActorId, 0, 0, ItemList.Count)`（`series` = 背包数），
`body = EDCode.EncodeBuffer(ClientItem) + '/'` 逐项拼接。单条 `ClientItem` 记录**定长 124B**
（`src/OpenMir2/Packets/ClientPackets/ClientItem.cs WritePacket`）：

| 偏移 | 字段 | 说明 |
|---:|---|---|
| 0 | `Name` | `WriteAsciiString(ItemNameLen=14)` = 1B 长度 + 14B 定长（GBK）；= `CustomItemSystem.GetItemName(userItem)` |
| 15 | `StdMode` | u8 |
| 18 | `AniCount` | u8（StdMode31 的 QFunction 编号，`@StdModeFunc<AniCount>`） |
| 100 | `MakeIndex` | i32 LE |
| 104 / 106 | `Dura` / `DuraMax` | u16×2 |
| 108 | `Desc[14]` | |

- **没有 `Index`（StdItem 索引）**：客户端靠 `Name` 识别物品，服务端 `ClientTakeOnItems` / `ClientUseItems`
  也是「MakeIndex + GetItemName」双匹配 ⇒ 想「把 MakeIndex 取成 Index」**在线上无从发生**；对应的真牙是
  「字段/偏移取错」（取 `StdMode` 或把偏移挪 15 ⇒ 值变 5/10，见 selftest 牙⑨）。
- **`item_name` 不需要查 DB**：名字在帧里，且与服务端匹配用的名字同源。
- **取哪个物品（确定、不随机）**：只看**首条** 201。`required` 含 `takeon_where` ⇒ 首个**可装备**槽
  （`StdMode` 在 `CheckUserItems` 槽表里）；否则 ⇒ 首个**可食用**槽（`StdMode ∈ {0,1,2,3,4,31}`），
  并按**固定价值次序** `StdMode31 & AniCount!=0`（QFunction `@StdModeFunc<N>`）→ `StdMode31 & AniCount==0`
  （解包）→ 药 → 书，同档取最小槽（`AniCount` 在记录偏移 18）。一次 `derive` 只选一次 ⇒
  `make_index` / `item_name` / `takeon_where` **必然同槽**。无候选 ⇒ missing（不退回默认值）。
- **fail-closed**：无 201 ⇒ missing；空包体只有 `series=0` 才合法（否则 error）；记录解码后 ≠124B、
  `series` 与槽数不符、EDCode 越界、Name 非 GBK / 为空 ⇒ `DiscoveryError`（rc=2），**不跳过坏槽继续取**。
- **证据**：`param_discovery.py selftest` 用例 ⑲–㉔ + 牙⑨–⑪；`check-all` 在「真实录制 + 一条合成 201」
  的副本上 `ok=12 → ok=14`、`--allow-missing=3 → =1`。**真实录制仍待补**（`E:/tmp` + `E:/MirServer`
  798 份 `frames.ndjson` 实测 0 条 201）。

## 3. 发现阶段流程（已落 `tools/probe/param_discovery.py`）

```text
discovery run（收帧：login_only 段 + 一次 auto:last_turn 点击）
    → 读 frames.ndjson
    → derive(required_vars)：
         每个变量查「推导表」(RULES)；命中 ⇒ 记 (值, kind, rule, oracle, source{ident,field,seq})
         否则查「规则表」(RULES_FALLBACK, kind=rule)；命中 ⇒ 同上但明确标 rule
         否则查 UNDERIVABLE ⇒ 记 missing（带原因）
    → missing 非空 ⇒ 直接 fail-closed（rc=2），逐个点名
    → 全部命中 ⇒ 生成 --var 列表交给后续场景
```

- **两侧各自发现**：Rust 与 C# 的 ActorId 每会话不同 ⇒ 各自跑 discovery、各用自己的值；比较器已默认掩码 `recog`
  （`tools/conformance/compare_runs.py:25` + `rules.json` global[0]，`:321-335` 生效），不会把两侧不同的 ActorId 当成差异。
  这是卡里「选哪条口径」的答案与理由。
- **发现值要落盘**：`discovered.json`（`{var: {value, kind, rule, oracle, source:{ident, field, seq}}}`）。
  `kind`/`source` 是复审能否核「两侧点的是不是同一类目标」的关键——接线卡必须原样落盘，不许只落 value。
- 输入健壮性：坏行 / 非 JSON 对象 / 字段非整数 ⇒ `DiscoveryError`，打印 `file:lineno` 并 **rc=2**（不是 traceback、不是 rc=1）。

## 4. 构造级用例与牙（`selftest`：18 用例 + 8 颗牙，全离线）

用例：

1. 含 643 + 含自身坐标 ⇒ `self_x/self_y/npc_actor/merchant_actor` 的**值与来源帧**（ident/field/seq）逐项断言，`--var` 渲染有序；
2. 缺目标 NPC（只有自身 turn）⇒ `npc_actor` missing ⇒ fail-closed；
3. 缺自身坐标（无 `SM_LOGON`）⇒ `self_x/self_y` missing ⇒ fail-closed；
4. 只有自己的 `SM_TURN` ⇒ 不得把自己当 NPC；
5. 无 `SM_BAGITEMS(201)` ⇒ `make_index/item_name` **恒** missing（本版不实现 201 规则；**[已被 §2.5 取代]**：有 201 时现在会推导，无 201 仍 missing）；
6. 同夹具两次跑 ⇒ 同结果（确定性）；
7. 混合：可推导的照样给出、不可推导的逐个点名；
8. `check-all` 接线口径：可推导场景 rc=0（`cls=derived`）/ 缺变量场景 rc=2 且 detail 由**本模块**报 `missing:`（`cls=missing`）；
9. 分类诚实：只有 `params` 默认值的场景（`dice_chain` 形态）算 `params_default`，**不计入**「发现能力已验证」；
10. `--allow-missing`：只放行 `missing`；`error` 行仍 rc=2；`--allow-missing=N` 与实际 missing 数不符也 rc=2；
11. 坏行 ⇒ 干净 rc=2（`DiscoveryError`）；
12. 单场景推导路径的空判据：空 `--var` 列表 / 只有分隔符 ⇒ rc=2（「一个变量都没要求」不算通过）；空 frames + 有 required ⇒ rc=2；
13. 场景分类的 `rule` 分栏（见牙⑥）；
14. `computed` 正例：`move_x = self_x + 1`、`move_y = self_y + 0` 的值/`kind`/`source`（含 `base_source` 追到 `SM_LOGON`）与 `--var` 渲染；
15. `computed` 未声明 `delta` ⇒ `DiscoveryError`（`derive` 与 `check-all` 双路径，后者 `cls=error`）；
16. 基准量推不出 ⇒ `computed` **连锁 fail-closed**（`missing`，不是 `error`，也不拿 0 顶替）；
17. `computed` 行的 `cls` 必须是 `computed`（不混算成 `derived`）；边界声明（不在 `required`/未知键/`bool` delta/链式）一律场景坏掉。
18. `king_actor` 归 `rule`：有 643 ⇒ 给值但 `kind=rule`、场景 `cls=rule`；无 643 ⇒ `missing`；断言 `cls != derived`（复审 `1e9f6315` 的改判回归）。

牙（逐字节还原 + sha256 见 §6.3）：

- ① `self_x` 错取 `tag` ⇒ 值从 7 变 12，与用例①断言冲突 ⇒ 红；
- ② **`check_all` 行为断言**：断言缺变量行 `cls == "missing"` 且 detail 以 `missing:` 开头。
  把 `check_all` 的 `if missing:` 改成 `if False:` ⇒ 该行变成 `cls=error` / `scenario-error:` ⇒ 红。
  （旧版这颗牙只断言 `derive()` 的 `missing`，是**空牙**：变异后 selftest 仍全绿。）
- ③ **reviewer blocking-1 回归牙**：只有第三方 actor 转身、**无 643** 的帧 ⇒ `merchant_actor` 必须 missing、
  `check-all` 该场景 rc=2（旧规则此处 rc=0 且值 777）。
- ④ **零场景 fail-open（reviewer C-1）**：`scenarios_dir` 不存在 / 空目录 / 加 `--allow-missing` / `--allow-missing=0`
  ⇒ 一律 rc=2。删掉 `check_all` 的 `isdir` 检查与 `check_all_main` 的 `if not rows: return 2` ⇒ 红。
- ⑤ **场景文件坏掉（reviewer C-2）**：坏 JSON / 顶层数组 / `required` 是字符串 / `required: [123]`
  ⇒ 每行 `cls=error`、detail 以 `scenario-load:` 开头、整体 rc=2（`--allow-missing` 也不放行）。
  把 `_load_scenario` 退回裸 `json.load` ⇒ 红（traceback / 按字符拆 missing）。
- ⑥ **推导与规则分栏（reviewer A-1）**：无 643 时 `npc_actor` 走 `SM_TURN` 规则 ⇒ `cls=rule`；有 643 ⇒ `cls=derived`。
  把 `kind == "rule"` 判定改坏 ⇒ 红。
- ⑦ **computed delta 方向**：`self_x=7`，`delta=+1` ⇒ 8、`delta=-2` ⇒ 5；同时断言 ≠ `base-delta`（6/9）。
  把 `base + delta` 改成 `base - delta` ⇒ 红。
- ⑧ **computed 混算成 derived**：`check_all` 的分类改成不看 `kind`、一律 `CLS_DERIVED` ⇒ 红（`computed` 会被计入「发现能力已验证」）。

## 5. 与 `card_window.py` 的接线（卡 `openmir2-window-discovery-wiring`，已落地）

`card_window.py` 的发现阶段（每个场景的编排顺序）：

```text
restore -> 起栈 -> 等就绪 -> discover（每侧各自一次 probe run）
        -> 从**本侧** discovery 帧推导 required -> 拼 --var -> probe（真正的场景）-> 抓库 -> 停栈
```

- **触发**：场景声明了 `required` 就**自动**启用；`--discover` 可对无 required 的场景强制开
  （只多一份发现证据，不会生成 `--var`）。不声明 required 的场景**不跑** discovery（不增加窗口成本）。
- **discovery 场景**：默认 `tools/probe/scenarios/npc_click_auto.json`（`click_npc: "auto:last_turn"`
  + 等 643/100），可用 `--discovery-scenario` 覆盖。**必须点击一次 NPC**：登录期收帧没有 643，
  `merchant_actor` 会永远 fail-closed（§2.1 代价 2）。发现 run 的产物落 `<out>/<side>/discovery/`，
  与真正场景的 `frames.ndjson` 分开，**不污染比较输入**。
- **两侧各自发现**：每侧跑自己的 discovery、从本侧帧推导、用本侧的值拼 `--var`；
  ActorId 每会话不同属于正常（比较器掩码 `recog`），两侧**绝不共享**推导结果。
- **证据**：每侧 `<out>/<side>/discovered.json`（`format=param-discovery/1`：`values{value,kind,rule,
  oracle,source{ident,field,seq}}` / `argv` / `missing` / `missing_reasons` / `frames_sha256` /
  `discovery_probe_argv`），两侧汇总 `<out>/discovered.json`（`format=discovered/1`：`sides` /
  `complete` / `consistent` / `checks[]`）。两份都进 `artifacts` 的 sha256 清单与 README。
- **fail-closed**（任一 => 该次 rc=2）：
  1. 推导失败：该侧**点名缺哪个变量**（`missing_reasons` 复用本模块 `REASONS`/`UNDERIVABLE`），
     该侧**不跑场景**、不抓库（命令序列到 `stop` 为止）；
  2. discovery probe 本身失败 / 帧坏行（`DiscoveryError`）：同样 rc=2；
  3. 跨侧不一致（`cross_side_consistency`）：同一变量两侧 `kind` 不同（一侧 `derived`、
     另一侧落到 `rule` 部署假设）**或**非会话变量（`self_x/self_y` 等）取值不同 => rc=2。
     会话作用域变量 `king_actor/merchant_actor/npc_actor` 取值不同**允许**，在 `checks` 里记
     `differs_expected(session_scoped)`。
- **离线预览**：`--dry-run` 会打印 `discover` + 带 `--var` 的 `probe` 命令序列。加
  `--discovery-frames '<已录 frames>'`（支持 `{side}` 占位符）用回放推导**真实值**；回放推不出
  => 预览 rc=2 且不打印场景命令。不给 `--discovery-frames` 时值渲染成
  `<discovered:NAME>` 占位符（只预览接线，**绝不发明数值**）。
- **`computed` 透传**（扩展卡补）：`scenario_computed()` 读场景声明 → `discovery_cfg`/`side_ctx` →
  `derive_from_frames(frames, required, computed)` → 真跑与 `--dry-run` 两处调用点。校验口径只认
  `param_discovery.validate_computed`（本工具不另造一套）；缺 `delta` 在**加载期**就是 `ConfigError`(rc=2)。
  证据：`card_window --selftest` DISC-9（两侧 `--var move_x=8/move_y=12`、`discovered.json` 记 `kind=computed`）。
- **`run_dual.sh` 不改**（0 字节 diff）：它是底层语义参照，窗口批处理统一走 `card_window.py`；
  接线不在 shell 里做，避免同一逻辑两套实现。
- 仍不可推导的场景（`make_index/item_name`、`target_*`）继续 fail-closed 并点名变量——等 201 录制/新场景另卡。
  （**[已被 §2.5 取代]**：`make_index/item_name/takeon_where` 已由 201 规则族覆盖；仅剩 `target_*`/`hit_dir`。）
  （`move_*` 后来由 `computed` 声明计算、`king_actor` 记 `rule`，见 §2.3/§2.4；本接线卡当时未含这两条。）

## 6. 返工实测账目（2026-10-23，worker-64，master `14864309e`）

### 6.1 两条真实录制

```text
$ python -I -B tools/probe/param_discovery.py check-all E:/tmp/conformance/runs/w24-rust-login/frames.ndjson
param_discovery: 7 scenario(s) fail-closed on missing vars （登记后可 --allow-missing=N 放行）
bag_equip.json               rc=2  missing        missing: make_index,takeon_where,item_name
combat_hit.json              rc=2  missing        missing: target_x,target_y,hit_dir
dice_chain.json              rc=0  params_default scenario OK: dice_chain (8 steps, params=npc_actor=119)
dice_chain_auto.json         rc=0  no_required    scenario OK: dice_chain_auto (8 steps, params=-)
eat_item.json                rc=2  missing        missing: make_index,item_name
gm_batch.json                rc=0  no_required    scenario OK: gm_batch (10 steps, params=-)
gm_time.json                 rc=0  no_required    scenario OK: gm_time (2 steps, params=-)
king_castle_war.json         rc=2  missing        missing: king_actor
king_dialog.json             rc=2  missing        missing: king_actor
login_only.json              rc=0  no_required    scenario OK: login_only (1 steps, params=-)
merchant_dialog.json         rc=2  missing        missing: merchant_actor
move_walk.json               rc=2  missing        missing: move_x,move_y
npc_click.json               rc=0  rule           scenario OK: npc_click (2 steps, params=npc_actor=119)
npc_click_auto.json          rc=0  no_required    scenario OK: npc_click_auto (2 steps, params=-)
pickup_item.json             rc=0  derived        scenario OK: pickup_item (2 steps, params=self_x=7,self_y=12)
SUMMARY scenarios=15 ok=8 rc2=7 derived=1 rule=1 no_required=5 params_default=1 missing=7 error=0
rc=2（默认 fail-closed）；`--allow-missing=7` ⇒ rc=0
```

```text
$ python -I -B tools/probe/param_discovery.py check-all E:/tmp/conformance/runs/w24-rust-npc_auto/frames.ndjson
param_discovery: 6 scenario(s) fail-closed on missing vars （登记后可 --allow-missing=N 放行）
merchant_dialog.json         rc=0  derived        scenario OK: merchant_dialog (4 steps, params=merchant_actor=119)
SUMMARY scenarios=15 ok=9 rc2=6 derived=3 rule=0 no_required=5 params_default=1 missing=6 error=0
rc=2（默认）；`--allow-missing=6` ⇒ rc=0
```

**读法**：登录期收帧没有 643 ⇒ `merchant_actor` 正确 fail-closed（这也是旧版拿第三方 actor 蒙过去的那个位置）；
点过一次 NPC 的 run 里，`merchant_actor=119` **由 643 推导**（`source.ident=643, seq=30`），`merchant_dialog` 转绿。

### 6.2 「绿」的分类（`cls`），指标名实相符

> 本节是 2026-10-23 返工时的账目（规则表 4 条）；扩展后（5 条规则 + computed）的口径见 §2.3/§2.4 与 runbook §4.5。

| cls | 含义 | 登录期 / 点击 run |
|---|---|---|
| `derived` | required 全部由本模块**推导**（帧语义，**唯一**算「发现能力已验证」的绿） | 1 / 3 |
| `rule` | required 里有变量来自退化**规则**（`SM_TURN` 部署假设，`kind=rule`）⇒ **不计入**发现能力 | 1 / 0 |
| `no_required` | 场景本就不需要变量 | 5 / 5 |
| `params_default` | **绿来自场景 `params` 硬编码默认值，不是发现值** | 1 / 1（`dice_chain`） |
| `missing` | 本模块 fail-closed（不可推导，已登记） | 7 / 6 |
| `error` | 场景本身坏了（`--allow-missing` 也不放行） | 0 / 0 |

`dice_chain` 的绿来自 `params.npc_actor=119`（e0ddbe200 起就有），**不能**计入「发现能力已验证」；
同目录 `dice_chain_auto.json` 自己的注释也写着「庄家 ActorId 每会话不同，用 auto」。把该默认值改成
`required` + 发现值属另卡（本卡禁止改场景 `required`）。

### 6.3 牙的变异实测与逐字节还原

三颗牙都用「源变异 → `selftest` 必须红 → 还原 → sha256 逐字节一致」验证：

| 牙 | 变异 | selftest | 红的用例 |
|---|---|---|---|
| ① | `RULES["self_x"].field`: `param` → `tag` | FAIL rc=1 | ① / ⑦ / 牙① |
| ② | `check_all` 的 `if missing:` → `if False:`（reviewer 的变异 M2） | FAIL rc=1 | ⑧ / ⑩ / 牙②（`cls=error`，detail 变 `scenario-error:`）/ 牙③ |
| ③ | `if var == "npc_actor"` → `if var in ("npc_actor","merchant_actor")`（退回旧规则） | FAIL rc=1 | 牙③（`merchant_actor=777`、`missing=[]` 被抓） |
| ④ | 删掉 `check_all` 的 `isdir` 检查 + `check_all_main` 的 `if not rows: return 2`（reviewer C-1） | FAIL rc=1 | 牙④（空目录/缺目录返回 0） |
| ⑤ | `_load_scenario` 退回裸 `json.load`（reviewer C-2） | FAIL rc=1（`AttributeError: 'list' object has no attribute 'get'`） | 牙⑤（顶层数组/非字符串 required 不再落 `cls=error`） |
| ⑥ | `v["kind"] == "rule"` → `"ruleX"`（reviewer A-1） | FAIL rc=1 | 牙⑥（规则绿被算成 `derived`） |

还原后 `python -I -B tools/probe/param_discovery.py selftest` ⇒ `OK (13 cases + 6 teeth)` rc=0；
`sha256sum tools/probe/param_discovery.py` = `87291f3686057930ce4beed1778833f6979bfb566a1215c5aaa74bad9c7f55ce`，
与提交树 blob 逐字节一致（`git show HEAD:tools/probe/param_discovery.py | sha256sum` 复核）。

### 6.4 与旧版的差异清单（返工）

| # | 项 | 旧 | 新 |
|---|---|---|---|
| 1 | `merchant_actor` | `SM_TURN` 首个非自身（部署假设，任意第三方 actor 可冒充） | `SM_MERCHANTSAY(643).recog`（真应答过点击的 NPC）；无 643 ⇒ missing |
| 2 | 牙② | 空牙（只断言 `derive` 的 missing，变异后 selftest 仍绿） | 对 `check_all` 行为断言（`cls=missing` + `missing:` 前缀） |
| 3 | `self_x/self_y` oracle | 只写实测 ↔ DB | `PlayObject.cs:1128-1131 SendLogon()` |
| 4 | 201 / `make_index` | 设计 §4 承诺「有 201 就能推」，代码硬编码 UNDERIVABLE（矛盾） | 统一为「本版不实现 201 规则；`bag_equip`/`eat_item` 恒红直到有 201 录制」（**[已由 §2.5 实现]**） |
| 5 | `dice_chain` 的绿 | 混在「9 绿」里 | 单列 `params_default`，不计入发现能力 |
| 6 | 坏行 | traceback / rc=1 | `DiscoveryError`，`file:lineno` + rc=2 |
| 7 | `check-all` 门禁 | 任一 fail-closed ⇒ 恒 rc=2，无法机判 | `--allow-missing[=N]`（默认仍 rc=2；`error` 行永不放行；钉住的 N 不符也 rc=2） |
| 8 | 输出 | `{value, source(字符串), seq, ident}` | `{value, kind, rule, oracle, source:{ident, field, seq}}`（`kind` 区分推导/规则） |
| 9 | 零场景（reviewer C-1） | 缺目录 / 空目录 ⇒ `rows=[]` ⇒ **rc=0**（「检查了零个场景」判绿，fail-open） | `scenarios_dir` 不是目录 ⇒ `DiscoveryError`；`rows` 为空 ⇒ 点名 + rc=2；`--allow-missing`/`=0` 也不放行 |
| 10 | 场景文件坏掉（reviewer C-2） | 坏 JSON / 顶层数组 / `required:[123]` ⇒ traceback **rc=1**；`required:"npc_actor"` ⇒ 按字符拆成 `missing: n,p,c,…` | `_load_scenario` 统一校验 ⇒ 该行 `cls=error`、`scenario-load: …`、整体 rc=2 |
| 11 | `rule` 分栏（reviewer A-1） | 登录期 `npc_click` 的规则绿被算进 `derived=2`，与 §6.2 自己的定义矛盾 | 新增 `cls=rule` / `rule` 计数；登录期 `derived=1 rule=1`，点击期 `derived=3 rule=0` |

### 6.5 空判据 / 空输入审计（reviewer 提醒的同族形状）

「空集合判绿」是本轮反复堵的病根（goal_gate 缺 `counts` 键、recon 唯一 `tracked`、`--post-comment` 假 PASS）。
逐条清点本工具的入口，结论：

| 入口 | 空输入 | 行为 | 兜底 |
|---|---|---|---|
| `check-all` 目录不存在 / 不是目录 | `rows=[]` | **rc=2**（`scenarios dir does not exist or is not a directory`） | 牙④ |
| `check-all` 目录存在但 0 个 `.json` | `rows=[]` | **rc=2**（`no scenarios found under …`） | 牙④ |
| `check-all --allow-missing`（不带 N） | 同上 | **rc=2**（先判空，再谈放行） | 牙④ |
| `check-all --allow-missing=0` | 同上 | **rc=2**（先判空：零场景永远红，`=0` 不能把它变绿） | 牙④ |
| `check-all` 场景文件坏 | 该行无法校验 | 该行 `cls=error` ⇒ 整体 **rc=2** | 牙⑤ |
| 单场景 `derive`：空/空白 `--var` 列表 | 一个变量都没要求 | **rc=2**（「空判据不算通过」） | 用例⑫ |
| 单场景 `derive`：空 `frames` + 非空 required | 全部 missing | **rc=2** | 用例⑫（回归） |
| frames 坏行 / 行非对象 / 字段非整数 | 输入坏 | `DiscoveryError` + `file:lineno` ⇒ **rc=2** | 用例⑪ |
| required 含规则表外的变量名 | 推不出 | 记 missing ⇒ **rc=2**（不猜） | 用例②③ |

仍存在但**不是** fail-open 的一处：`check-all` 只匹配 `*.json`——若场景文件改成别的扩展名，
表现为 `scenarios=0` ⇒ **rc=2（红）**，不会静默判绿。

## 7. 验收口径改判（Leader 裁决 `ed60a40f`）

acceptance[6]「15 个场景全绿」**不可达**，改判为「**可推导的全绿 + 不可推导的逐条登记原因**」。必须同时承认：

1. `bag_equip` / `eat_item` 的 `make_index`/`item_name` 在拿到 `SM_BAGITEMS(201)` 录制前**恒红**（本版未实现 201 规则）
   ——**[已由 §2.5 实现]**，但真机仍要等一次**非空背包**的录制；
2. `combat_hit`（`target_x/target_y/hit_dir`）需要新帧或新场景才可能推导；`move_walk`（`move_x/move_y`）后由
   `computed` 声明计算，`king_dialog`/`king_castle_war`（`king_actor`）后记 `rule`（部署假设，仍需「点中国王」的场景才可能升回 `derived`）；
3. `dice_chain` 的绿来自 `params.npc_actor=119` 硬编码默认值，**不是**发现值。

据此，机判口径：

```sh
# 登录期收帧：1 derived（pickup_item）+ 1 rule（npc_click 的 npc_actor 走 SM_TURN 退化规则）
#             + 5 no_required；7 条已登记 fail-closed
python -I -B tools/probe/param_discovery.py check-all <login frames> --allow-missing=7   # rc=0
# 点击收帧：3 derived（pickup_item / npc_click / merchant_dialog，全部来自 643+SM_LOGON 帧语义）
#           + 5 no_required；6 条已登记 fail-closed
python -I -B tools/probe/param_discovery.py check-all <click frames>  --allow-missing=6   # rc=0
```

「发现能力已验证」只认 `derived`（`rule` / `params_default` / `no_required` 都不算）；
规范 discovery run 必须**点一次 NPC 收 643**，这样 `merchant_actor`/`npc_actor` 才是推导而非规则。
