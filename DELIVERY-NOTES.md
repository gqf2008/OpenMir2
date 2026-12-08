# DELIVERY-NOTES — 卡 `openmir2-discover-probe-npc-selection`（验收④，L）

分支 `tool/discover-probe-required`；基点 `93df6b8e2`（= master tip）。
提交：
- `0326d5b2c` fix(tools): discovery 按 required 选最小采集场景，不再恒点 NPC（实现面，评审钉这里）
- 本文档所在的增量提交：只加本说明，不改代码。

## selector 的 NPC 变量清单与依据

`select_discovery_scenario` 把 `merchant_actor` / `npc_actor` / `king_actor` 视为
「必须有 NPC 点击（SM_MERCHANTSAY 643）才能推出」的变量，其余 required 变量用
`login_only` 采集。

依据一：变量推导链（`tools/probe/param_discovery.py` `RULES` / `RULES_FALLBACK`）
- `merchant_actor`：`SM_MERCHANTSAY(643).recog`（643 只在 NPC 应答点击时发）。
- `npc_actor`：优先 `SM_MERCHANTSAY(643).recog`；退化规则是 `SM_TURN(10)` 首个非自己
  actor（部署假设，可能是怪物——W-A Phase 1 的失败正是这条退化点中怪物），因此仍归入
  「需要点 NPC」集合，不放宽到 login_only。
- `king_actor`：`SM_MERCHANTSAY(643).recog`（kind=rule，部署假设）。
- 其余可推导变量都不依赖 643：`self_x/self_y` 来自 `SM_LOGON(50)`；
  `make_index/item_name/takeon_where` 来自 `SM_BAGITEMS(201)`（探针进世界即查询背包，
  与场景无关）；`move_x/move_y` 等为 `computed`（基于 self_x/self_y + 场景 delta）。

依据二：场景文件里实际声明了这些 required 的场景
- `merchant_actor`：`castle_merchant_tax.json`、`castle_merchant_tax_potion.json`、
  `castle_merchant_tax_upgrade.json`、`gm_script_level0.json`、`merchant_dialog.json`、
  `upgrade_retrieve.json`
- `npc_actor`：`clearmapmon_t118.json`、`dice_chain.json`、`gamepoint_exchange.json`、
  `npc_click.json`、`npc_script_chain.json`
- `king_actor`：`king_castle_war.json`、`king_dialog.json`

因此改为 `login_only` 的只是「required 不含上述三变量」的场景，例如
`move_walk.json`（move_x/move_y/move_xy）、`combat_hit.json`、`pickup_item.json`、
`bag_equip.json`、`eat_item.json`、`p21_unequip.json`——与「纯走位/装备场景不该被绑
必须点 NPC」的卡面口径一致。`required` 为空（仅 `--discover` 强制）仍回落旧默认
`npc_click_auto`；显式 `--discovery-scenario` 永远优先。

## 验证
- `python -I -B tools/conformance/card_window.py --selftest`：基线 474/474 GREEN →
  本次 **477/477 GREEN rc=0**（新增 DISC-10 三条牙）。
- 变异（selector 恒返回默认 npc_click_auto）：**RED 457/459**，DISC-10 第 1、3 条红；
  恢复后复绿。日志：`E:/UserTemp/dpn-selftest-{baseline,green,red,final}.log`。
