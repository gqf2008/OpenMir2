# W-A 窗口场景缺口台账（2026-12-08）

- **卡**：`openmir2-window-scenario-gaps`（tier L，P3，**仅登记、不派工**；总监 2026-12-08 裁定 R3）。
- **依据**：W-A 执行单 §3.2/§3.4/§8 R3；W-A 窗口判读 `judge-notes.md` / `evidence-index.md` / `close-window.md`
  （pin `93df6b8e2`，2026-12-08 19:53 收窗）；十卡收口注记与 UNJUDGEABLE comment。
- **口径（先读）**：
  1. **登记 ≠ 已覆盖**。本台账只登记「未覆盖项 / 当前覆盖方式 / 处置 / 关联卡」，**不产出任何覆盖证据**；
     离线补出的夹具只算「可跑」，真机复采后才有覆盖证据。
  2. 本台账**不改变任何卡 status**；非 PASS 卡不得据本台账 `closed`（PASS 仅 K5/K6，PASS(替代) 仅 K12）。
  3. 本轮**不新写场景**、不占窗、不起栈、不构建（裁 R3；执行单 §9）。
  4. **编号区分**：本台账的 **K1–K12 是 W-A 执行单 §3.2 的窗口卡片编号**，与
     `docs/issues/openmir2-safe-zone-flag-writepoint.md` 的安全区验收判据项 **K1–K11（另有 K12–K16）同名不同义**；
     引用 K 号时必须带「W-A」限定，勿对号入座（两套 K 编号在 `docs/` 内并存）。
- **判读来源**：`E:/UserFleet/evidence-a4-window-20261208/A0-w-a-parity/30-reconcile/{judge-notes,evidence-index,close-window}.md`；
  执行单 `E:/UserTemp/opc/W-A-EXEC-ORDER-DRAFT.md`（均为仓外存档，本文件只做台账投影）。

## 0. 十卡判读总表（pin `93df6b8e2`）

| # | 卡 | W-A 判读 | 直接判据缺什么（一句话） |
| --- | --- | --- | --- |
| K5 | `openmir2-world-ecs-s4d3-p5` | **PASS** | 无（裁 7 轻量：E0+E1+E3） |
| K6 | `openmir2-world-ecs-s4d3-p5-main` | **PASS** | 无专属场景（裁 7 轻量） |
| K12 | `openmir2-world-ecs-s4d3-p3` | **PASS(替代)**（裁 R1=B） | 同格活人推挤方向无 golden/场景 |
| K1 | `openmir2-clock-source-single` | **UNJUDGEABLE** | idle 过期门未跑；E5 仅剩 14591；oracle 同参不对称 |
| K4 | `openmir2-world-ecs-p7-command-stage` | **UNJUDGEABLE** | Command 族逐命令未全量；E5 仅剩 14591 |
| K7 | `openmir2-world-ecs-s4d3-p5-a1-attack` | **UNJUDGEABLE** | combat_hit/strike 缺夹具；毒/次级/护甲边界未覆盖 |
| K8 | `openmir2-world-ecs-s4d3-p5-a2` | **UNJUDGEABLE** | 进离图细目/推挤/冲刺无探针场景 |
| K9 | `openmir2-world-ecs-s4d3-p5-a3` | **UNJUDGEABLE** | spawn 预算仅旁证；E4 跨侧不可比 |
| K10 | `openmir2-world-ecs-s4d3-p6a-modules` | **UNJUDGEABLE** | npc_click/npc_click_auto 未跑（各 4 MISSING）；spell_cast E5 仅剩 14591 |
| K11 | `openmir2-world-ecs-s4d3-p6b` | **UNJUDGEABLE** | merchant 未跑；monsterAI 全量扫描未覆盖 |

> 计数：PASS 2 + PASS(替代) 1 + UNJUDGEABLE 7 = 10 卡；RED 0。E2（table_counts）单列 `RED(SOURCE-DB MISMATCH)`，
> **不占任何卡判定**（总监 12-08 裁定）。

> 范围说明：本表 K 号是 **W-A 窗口编号**，**不是** safe-zone 卡（`docs/issues/openmir2-safe-zone-flag-writepoint.md`）的判据项 K1–K11/K12–K16（见「口径」第 4 条）。
> 证据索引的 K2（`openmir2-admission-queue-not-reject`）/K3（`openmir2-aoi-incremental`）属 W-D/W-E 容量窗，
> **不在本十卡台账范围**；其窗口项见 §4.6 与 `E:/UserTemp/opc/r-window-queue-plan.md`。

## 1. 逐卡未覆盖项台账（卡 × 未覆盖项 × 当前覆盖 × 处置 × 关联卡）

处置取值（四类）：
- **【离线-金标】**：可离线补 world golden 夹具/场景（新增 scenarios JSON + WorldGolden 重生成 + parity 用例），不占窗；
- **【离线-装置】**：可离线修探针/工具缺陷（discover/collector、load_gate 等），修完自测红牙；
- **【窗口】**：离线做不出，必须真机双栈窗（或真机进程）复采；
- **保持注记**：轻量卡/无可补子族，按注记收口、无需补证（关联卡填 `—`/N/A）。

| 卡 | 未覆盖项 | 当前覆盖方式 | 处置 | 关联卡 / 补场景计划 |
| --- | --- | --- | --- | --- |
| K5 `openmir2-world-ecs-s4d3-p5` | 无专属场景（裁 7 轻量）；原 StageQueries 专项未单排 | E0+E1+E3（parity 5344 passed；golden 6/6） | 保持注记 | — |
| K6 `openmir2-world-ecs-s4d3-p5-main` | 无专属场景（裁 7 轻量）；原 StageQueries 专项未单排 | E0+E1+E3 | 保持注记 | — |
| K12 `openmir2-world-ecs-s4d3-p3` | 同格活人推挤方向（dup 推挤方向）；直接判据缺「两名活玩家同格」场景 | 替代判据：`basic` ghost 同格 + `session` settle-deaths/657 去重（E3） | 【离线-金标】已交付；真机探针【窗口】 | `openmir2-window-samecell-fixture`（head `c8ecc750f`，patch `1e779232`，待审） |
| K1 `openmir2-clock-source-single` | ① oracle 同参「会话过期门」装置不对称（C# 15 天写死，无同参对拍）；② idle 过期门未跑；③ E5 仅剩 14591 | E5 login 帧序（fail 仅 14591）；811 已证装置伪差 | ①②【窗口】（跑法已定：Rust 短 idle env）；③14591 已在 master 修复，复跑【窗口】 | `openmir2-rust-querybagitems-cooldown-sysmsg`（已 closed）；W-A2 复跑窗 |
| K4 `openmir2-world-ecs-p7-command-stage` | Command 族**逐命令**未全量（现只有 `gm_batch` 一个探针族 + 段序牙） | E1 `tick_stage_registrations_are_wired_in_order` + E3 + E5 `gm_batch`（fail 仅 14591） | 【离线-金标】补 Command 逐命令 golden/探针；14591 复跑【窗口】 | 新卡（Command 逐命令覆盖，待开）；W-A2 |
| K7 `openmir2-world-ecs-s4d3-p5-a1-attack` | ① `combat_hit` 缺同屏怪物+伤害夹具；② `combat_strike` 缺配装/伤害夹具（DC_min>2·AC-1 且 HitPoint≥SPEED-1 全库无一对）；③ 毒/次级攻击分支；④ 随机护甲伤害边界 | `equip_struck_save` 探针（卡 `[643]`，装置缺陷）+ E3 world `combat` golden（26 tick 攻击链） | ③④【离线-金标】扩 world `combat` 场景；①【离线-金标】placement/怪物夹具；②【离线-金标】配装夹具（较重）；探针复采【窗口】 | `docs/combat-strike-scenario-20261023.md` §6.4（配装/伤害夹具规格）；W-A2 |
| K8 `openmir2-world-ecs-s4d3-p5-a2` | ① 进离图细目；② 推挤；③ 冲刺无探针场景 | E3 `basic`（走位+离图+ghost 同格）/`session`（换图/软关/重进）；`move_walk` E5 走位帧 diff=0（污染=811/14591/ident14） | ②→samecell 夹具【离线-金标】；①③【离线-金标】新 world 场景（enter/leave、rush）；探针复采【窗口】 | `openmir2-window-samecell-fixture`；`openmir2-discover-probe-npc-selection`；W-A2 |
| K9 `openmir2-world-ecs-s4d3-p5-a3` | ① spawn 预算（仅 E3 `combat`/`session` 落格/掉落行佐证）；② E4 跨侧 RNG 不可比 | `butch_two_draws` 参照运行（不作判据）+ E3 | ①【离线-金标】spawn/mongen 落格+掉落预算 world 场景；②E4【窗口】 | `openmir2-rng-crossside-alignment`（原型 `cbda88d82` + 接线 `feedcb949`）；W-A2 |
| K10 `openmir2-world-ecs-s4d3-p6a-modules` | 骨架原句：无场景子族（buff/self-deliver/npc 三族之外，按实际列）。实况：① `npc_click` / `npc_click_auto` 未跑（各 4 项 MISSING，共 8；装置系统性缺陷）；② `self-deliver` 0 抽场景按 grep 佐证；③ `spell_cast` E5 仅剩 14591 | `spell_cast` E5（fail 仅 14591） | ①【离线-装置】修探针 →【窗口】复采；②保持注记（0 抽已 grep 佐证）；③14591 已在 master 修复，复跑【窗口】 | `openmir2-discover-probe-npc-selection`；W-A2 |
| K11 `openmir2-world-ecs-s4d3-p6b` | ① `merchant_dialog` 未跑（6 项 MISSING）；② monsterAI 全量扫描细目（IsVisibleActive/ProcessRunCount 门） | E3 `combat_exp_*` golden + E1 monster-ai 用例 | ①【离线-装置】修后【窗口】复采；②【离线-金标】扩 world golden 或保持注记 | `openmir2-discover-probe-npc-selection`；W-A2 |

## 2. 跨卡共性缺口

| 缺口 | 影响卡 | 现状 / 处置 | 关联卡 |
| --- | --- | --- | --- |
| **E4 跨侧 RNG 逐点不可比**（SEED_PROBE 8 值相同但首抽样即不同、kind 集合不同） | K9/K10/K11（及所有取 RNG 片） | **不得判 PASS/产品 RED**；判 `UNJUDGEABLE(跨侧不可比)`。离线原型+接线已交，窗口验证待排 | `openmir2-rng-crossside-alignment` |
| **探针 discover/collector 缺陷**（点击后 5s `[643,100]` 零回帧；点中非 NPC；recog 抖动） | K7/K8/K10/K11 | 装置侧 UNJUDGEABLE，非产品红；需离线修探针后窗口复采 | `openmir2-discover-probe-npc-selection`（已合并；W-A 窗内 `[643]` 零回帧/点击非 NPC 的残余装置缺陷归其后续） |
| **ident 811 body@20 装置伪差** | K8 等 | 未 pin `MIR2_CLIENT_ABILITY_LAYOUT=0`（D-9）；**非编码器缺陷**，pin 后消失 | `openmir2-edcode-811-layout-byteswap` / `openmir2-rust-edcode-811-byte-order`（已 closed） |
| **ident 100 param=14591 缺帧** | K1/K4/K7/K9/K10 | 产品缺口；**已在 master 修复**（`5fb3666db`，pin `93df6b8e2` 不含） | `openmir2-rust-querybagitems-cooldown-sysmsg`（已 closed） |
| **ident 14 `332,317,2`** | K8 | 沙巴克铁匠随机 idle 挥击展示帧；oracle=1/rust=0，「事件未发生」非「未发包」；**良性不可对齐，不扩白名单** | 2e 报告 `E:/UserTemp/opc/ident14-2e.md` |
| **pin_smoke 活文件假红** | 全部窗口 | **已在 master 修复**（`f4f7c8cc6`）：读专属 smoke 件并校验溯源 | `openmir2-pin-smoke-log-fragility`（已 closed） |

## 3. 处置分类汇总

- **【离线-金标】可补夹具/场景（不占窗，先补后复采）**：
  same_cell_push（已交付，K12）；rush 冲刺、enter/leave 进离图细目（K8）；spawn 预算/mongen 落格+掉落（K9）；
  Command 逐命令（K4）；monsterAI 全量扫描（K11）；毒/次级攻击、随机护甲伤害边界（K7③④）；
  combat_hit 同屏怪物夹具、combat_strike 配装夹具（K7①②，较重）。
- **【离线-装置】可离线修、修完窗口复采**：
  探针 discover/collector（K7/K8/K10/K11 的探针腿）；load_gate oracle 臂（A2/A3，`a48d1f0be` 已并，端到端仍待窗口）。
- **【窗口】纯真机项（离线做不出）**：
  idle 过期门 oracle 同参不对称（K1）；E4 RNG 跨侧对齐验证（K9/K10/K11）；探针场景真机复采；
  以及**非场景缺口**：镜像离世帧、periodic-guild A/B、W-C/W-D/W-E 容量窗（drain 非零臂已执行收口：tombstone/skip 成立、pending>0 UNJUDGEABLE，见 §4.3）。

## 4. 后续窗口补场景顺序（建议；排期由总监定）

> 前置事实：现 master `118c09048` 已含 14591（`5fb3666db`）、loadgate oracle 臂（`a48d1f0be`）、
> pin_smoke 修复（`f4f7c8cc6`）；W-A 复跑窗的 pin 必须 ≥ `118c09048`，否则 14591 仍会污染 E5。

1. **离线批（不占窗，可并行）**：补齐 §3【离线-金标】的 world golden 夹具/场景 + 修 §3【离线-装置】的探针缺陷，
   每件自带红牙（改坏生产 → 金标/用例必红）。这是所有窗口的前置，不与任何窗口争机器。
2. **W-A2 双栈复跑窗**：pin ≥ `118c09048` + 上述离线件；复跑 9 条探针场景 + samecell 真机探针；
   强制 pin `MIR2_CLIENT_ABILITY_LAYOUT=0`（消 811）。目标把 K1/K4/K7/K8/K9/K10/K11 的 UNJUDGEABLE 收敛为 PASS 或定位新产品缺口。
3. **W-Drain（慢消费臂）—已执行/已收口**：`openmir2-drain-stopped-nonzero-branch` 的 trial3 已由 47 于 12-08 23:06–23:20 执行，判 **FAIL-PENDING**：
   C4 拆分后 **tombstone/skip 分支成立**（gate=0 `sessions_alive=500` / `pending=0` / `skipped=81032` / `dead=11851` / `close=500`；gate=1/2 `alive=0`）；
   **`pending>0` 子分支 UNJUDGEABLE**（NtSuspendProcess 不产生 drain pending，装置上限、机制已定位）；**总监裁定不跑 fallback B**；f9 已按裁定收口（卡 closed）。
   纪律不变：`pending>0` 子分支**不得写 PASS**，R 卡在证据未回填前不得宣 PASS/closed。
4. **W-Mirror（镜像离世帧）**：`openmir2-zone-mirror-depart-frames`，执行人 29，排在明早 A2/A3 之后；窗口未跑不得 closed。
5. **A2/A3 重做窗**：load_gate oracle 臂已并，重做 C# 1000@380 进世界速率（A2）+ login-srv A3 六项；
   A3 仍可能因装置不支持登出 churn 保持「部分覆盖」，不得静默 closed。
6. **容量/功能窗**：W-C（1000@360 干净 tick）、W-D（5000 准入）、W-E（AOI 4k/10k）、periodic-guild A/B——**非场景缺口**，
   排期与判据见 `E:/UserTemp/opc/r-window-queue-plan.md` §三/§五；本 §4 只排「**场景补证**」顺序，全局窗口排期以该 plan §三/§五 为准；本台账只登记其与场景复跑的机器互斥关系。

## 5. 收口与禁止

- 本台账是「补证入口」：W-A 判读表（`evidence-index.md` / `judge-notes.md`）引用本卡；
  各卡收口注记须含本卡链接或本表行，**不得以注记代替补证后宣称已覆盖**。
- 复采纪律：同一场景重跑不刷计数（洗绿禁止）；811 必须 pin 布局；跨 pin 证据不得混引（裁 5 同原则）。
- 本卡 P3、tier L、blocking=false：**阻塞任何合并都不是本卡的职责**；卡面无产品代码改动。
