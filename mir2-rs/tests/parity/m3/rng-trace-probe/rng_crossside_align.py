#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""rng_crossside_align — C#/Rust RNG trace 的**站点级**对齐比较器（原型）。

卡：`openmir2-rng-crossside-alignment`（tier L）。原型 head `cbda88d82` 已 approve；
接线阶段起由 `tools/conformance/rng_align_step.py` 在对拍流程里经
`run_batch.sh --rng-align off|report|judge` 调用（**默认 off ⇒ 行为不变**）。

## 判据边界（卡面 ④ 的硬要求）

* `SEED_PROBE` 相同 —— **不**构成 PASS（两侧 .NET Random 都正确时它当然相同，
  它只证明 RNG 核可复现，不证明消费者站点/次序一致）；
* 总抽数接近 —— **不**构成 PASS（C# 是多线程无锁全局单例，总抽数是交织日志的行数，
  不是任何契约；见 `docs/rng-divergence-before-weapon-wear-20261029.md`）。
* 只有：站点级映射闭环（无 unmatched / ambiguous / absent）+ 每个配对描述符序列逐条一致
  + 计数一致，才输出 `ALIGNED`（rc=0）。其余一律 `NOT_ALIGNED`（rc=1）；
  输入不可比（文件坏 / 行坏 / stream 模式缺 SCHEDULE 或种子不同）rc=2。

## 术语

* **站点（site）**：trace 第 5 列。C# = `Type.Method@File.cs:line`（Release 行表常到
  **方法级**，如 `RegenMonsters@...:815` 覆盖方法内全部 `Random` 调用）；Rust =
  `path/file.rs:line`（`#[track_caller]` 到**语句级**）。⇒ 一侧一条 C# 站点可能对应
  多条 Rust 语句站点，这种 1:N 不是缺陷，是**必须显式命名的歧义**。
* **描述符（descriptor）**：归一后的 `(kind, arg)`。`Next(0,m)` 归一成 `Next(m)`
  （`crates/shared/src/rng.rs`：`next_range(0,m)` 与 `next_max(m)` 同式，流等价）。
* **配对（pair）**：本文件 `PAIRS` 表的一条 —— C# 站点正则 ↔ Rust 站点正则 + kind +
  代码事实证据。表**只收**读过源码能指到两侧锚点的对；没读过的宁可不收（进 unmatched）。
* **kind**：
  * `exact`：1:1，按 trace seq 序逐条比描述符；
  * `split`：一侧一条逻辑抽取落在多条语句（如 `RegenMonsters` 的 nX/nY、C# 方法级归因），
    该侧多站点按 seq 合并后比；
  * `twin`：一个 oracle 站点由两套 Rust 实现分别承接（不同实体族群/不同模块），
    比描述符**多重集**，不比跨族群的次序。

## 计数类别的定义

* `matched`：站点命中唯一 exact 配对，对侧在本 trace 里也有该配对的抽数；
* `ambiguous`：命中 kind=twin 的配对，或命中 >1 个配对（映射不是函数）；
* `absent`：命中唯一 exact 配对，但对侧本 trace 该配对抽数为 0（映射已知、本次未触发）；
* `unmatched`：不命中任何配对（**设计表缺口**，必须补表或补白名单，不许静默）。

`absent` 与 `unmatched` 分开报：前者是「跑的场景没走到」，后者是「映射没定义」。
**fail-closed 守卫**：某配对一侧有行、另一侧 0 行时，先怀疑**锚漂移**（站点正则
行号随代码移动失效），判 `anchor_unresolved`（rc=2 装置红），不按产品缺失判；
只有 `EXPECTED_ABSENT` 登记过并有证据的 (pid, side) 例外。两侧都 0 行不触发。
**标记行**：`ISOLATE_ATTACK <seed> isolate_sites=<path>`（C# 隔离口径，`StartupHook.cs:303`
写在同 log）是**已知**标记，跳过并记入 `markers`；**未知非 int 首行 rc=2**（fail-closed，
不静默吞坏行）。

## 用法

```sh
python -I -B rng_crossside_align.py --csharp c.tsv --rust r.tsv [--json] [--samples N]
python -I -B rng_crossside_align.py --selftest [--verbose]
python -I -B rng_crossside_align.py --list-pairs
```

退出码：0 ALIGNED；1 NOT_ALIGNED；2 输入不可比 / **锚漂移 anchor_unresolved** / 用法错；
--selftest：0 全过，1 有用例失败。
"""

from __future__ import annotations

import argparse
import collections
import json
import os
import re
import sys
import tempfile

# ---------------------------------------------------------------------------
# 配对表：C# 站点正则 ↔ Rust 站点正则。证据字段是人工读源码的结论，不许凭计数猜。
# 正则匹配前把 site 的 `\` 归一成 `/`；C# 站点没有斜杠，不受影响。
# ---------------------------------------------------------------------------
PAIRS = [
    # ---- startup -----------------------------------------------------------
    dict(
        pid="startup.item_number", group="startup", kind="exact",
        csharp=[r"ServerConf\.LoadConfig@ServerConf\.cs:114"],
        rust=[r"bins/game-svr/src/lib\.rs:43977"],
        evidence="ServerConf.cs:114 Random(10000) / lib.rs:43977 fold_ctor_draw_item_number_barrier_a（#[track_caller]；2026-12-13 2bc4955ac 源行，原锚 43949 漂移 28 行）",
        note="启动期 ItemNumber += Random(10000)，两侧各 1 抽",
    ),
    # ---- spawn：InitializeMonster 线程分片 --------------------------------
    dict(
        pid="spawn.thread.map", group="spawn", kind="exact",
        csharp=[r"InitializeMonster@WorldServer\.MonGen\.cs:66"],
        rust=[r"crates/world-bevy/src/mongen\.rs:578"],
        evidence="MonGen.cs:66 Random(ProcessMonsterMultiThreadLimit) / world-bevy mongen.rs:578 random_below(limit)",
        note="按怪名建线程表，每怪名 1 抽",
    ),
    dict(
        pid="spawn.thread.list", group="spawn", kind="exact",
        csharp=[r"InitializeMonster@WorldServer\.MonGen\.cs:94"],
        rust=[r"crates/world-bevy/src/mongen\.rs:603"],
        evidence="MonGen.cs:94 同上（MonsterList.Values 循环）/ world-bevy mongen.rs:603",
        note="对 MonsterList.Values 再各 1 抽",
    ),
    # ---- spawn：RegenMonsters（C# 方法级归因 ⇒ split） --------------------
    dict(
        pid="spawn.regen", group="spawn", kind="split",
        csharp=[r"RegenMonsters@WorldServer\.MonGen\.cs:815"],
        rust=[r"crates/world-bevy/src/mongen\.rs:(881|882|883|885|886|899|900)"],
        evidence="MonGen.cs:815 覆盖 RegenMonsters 方法内 :823(mission)/:825,:826(nX,nY)/:829(x,y)/:849,:850(else nX,nY)；Rust 拆到 mongen.rs:881..886/899,900",
        note="C# Release 行表到方法级；Rust 语句级 ⇒ 1:N split。本窗仅 899/900（mission=0）",
    ),
    # ---- spawn：CreateMonster 逐只 ---------------------------------------
    dict(
        pid="spawn.create.dir", group="spawn", kind="exact",
        csharp=[r"CreateMonster@WorldServer\.MonGen\.cs:740"],
        rust=[r"bins/game-svr/src/mongen\.rs:498"],
        evidence="MonGen.cs:740 RandomByte(8)（Dir）/ bins mongen.rs:498 random_byte(8)",
        note="",
    ),
    dict(
        pid="spawn.create.cool_eye", group="spawn", kind="exact",
        csharp=[r"CreateMonster@WorldServer\.MonGen\.cs:744"],
        rust=[r"bins/game-svr/src/mongen\.rs:501"],
        evidence="MonGen.cs:744 Random(100) < CoolEyeCode / bins mongen.rs:501 random_below(100)",
        note="",
    ),
    dict(
        pid="spawn.create.pos_x", group="spawn", kind="exact",
        csharp=[r"CreateMonster@WorldServer\.MonGen\.cs:771"],
        rust=[r"bins/game-svr/src/mongen\.rs:525"],
        evidence="MonGen.cs:771 Random(Envir.Width/2) / bins mongen.rs:526（trace 记 :525）",
        note="落地格循环里的 x 重抽；arg 随地图宽度变化",
    ),
    dict(
        pid="spawn.create.pos_y", group="spawn", kind="exact",
        csharp=[r"CreateMonster@WorldServer\.MonGen\.cs:778"],
        rust=[r"bins/game-svr/src/mongen\.rs:529"],
        evidence="MonGen.cs:778 Random(Envir.Height/2) / bins mongen.rs:530（trace 记 :529）",
        note="落地格循环里的 y 重抽",
    ),
    dict(
        pid="spawn.create.deer_branch", group="spawn", kind="exact",
        csharp=[r"CreateMonster@WorldServer\.MonGen\.cs:527"],
        rust=[r"bins/game-svr/src/mongen\.rs:332"],
        evidence="MonGen.cs:527 race 52 的 Random(30) / bins mongen.rs:332 deer_zero",
        note="早于任何 new 的一次抽",
    ),
    dict(
        pid="spawn.create.deer_meat", group="spawn", kind="exact",
        csharp=[r"CreateMonster@WorldServer\.MonGen\.cs:529"],
        rust=[r"bins/game-svr/src/mongen\.rs:442"],
        evidence="站点 MonGen.cs:529（调用在 :532）Random(20000)+10000（ChickenDeer 支）/ bins mongen.rs:442",
        note="",
    ),
    dict(
        pid="spawn.create.deer_else_meat", group="spawn", kind="exact",
        csharp=[r"CreateMonster@WorldServer\.MonGen\.cs:538"],
        rust=[r"bins/game-svr/src/mongen\.rs:444"],
        evidence="站点 MonGen.cs:538（调用在 :541）Random(8000)+8000（Deer else 支）/ bins mongen.rs:444",
        note="",
    ),
    dict(
        pid="spawn.create.chicken_meat", group="spawn", kind="exact",
        csharp=[r"CreateMonster@WorldServer\.MonGen\.cs:519"],
        rust=[r"bins/game-svr/src/mongen\.rs:434"],
        evidence="站点 MonGen.cs:519（调用在 :522）Random(3500)+3000（AnimalChicken）/ bins mongen.rs:434",
        note="",
    ),
    dict(
        pid="spawn.create.wolf_meat", group="spawn", kind="exact",
        csharp=[r"CreateMonster@WorldServer\.MonGen\.cs:547"],
        rust=[r"bins/game-svr/src/mongen\.rs:451"],
        evidence="站点 MonGen.cs:547（调用在 :550）Random(8000)+8000（AnimalWolf）/ bins mongen.rs:451",
        note="",
    ),
    dict(
        pid="spawn.create.digout_fear", group="spawn", kind="exact",
        csharp=[r"CreateMonster@WorldServer\.MonGen\.cs:604"],
        rust=[r"bins/game-svr/src/mongen\.rs:380"],
        evidence="MonGen.cs:604 DigOutZombi 的 Random(2) ⇒ BoFearFire / bins mongen.rs:380",
        note="",
    ),
    dict(
        pid="spawn.create.cow_fear", group="spawn", kind="exact",
        csharp=[r"CreateMonster@WorldServer\.MonGen\.cs:620"],
        rust=[r"bins/game-svr/src/mongen\.rs:418"],
        evidence="MonGen.cs:620 CowMonster 的 Random(2) ⇒ BoFearFire / bins mongen.rs:418",
        note="",
    ),
    # ---- drop：MonGetRandomItems -----------------------------------------
    dict(
        pid="drop.item_chance", group="drop", kind="exact",
        csharp=[r"MonGetRandomItems@WorldServer\.MonGen\.cs:451"],
        rust=[r"crates/formula/src/drop\.rs:660"],
        evidence="MonGen.cs:451 Random(monItem.MaxPoint) / drop.rs:660 random_below(mon_item.max_point)",
        note="",
    ),
    dict(
        pid="drop.gold_count", group="drop", kind="exact",
        csharp=[r"MonGetRandomItems@WorldServer\.MonGen\.cs:453"],
        rust=[r"crates/formula/src/drop\.rs:662"],
        evidence="MonGen.cs:453 Random(monItem.Count)（金币）/ drop.rs:662",
        note="",
    ),
    dict(
        pid="drop.dura", group="drop", kind="exact",
        csharp=[r"MonGetRandomItems@WorldServer\.MonGen\.cs:467"],
        rust=[r"crates/formula/src/drop\.rs:672"],
        evidence="MonGen.cs:467 Random(80)（持久 20+）/ drop.rs:672",
        note="",
    ),
    dict(
        pid="drop.rare", group="drop", kind="exact",
        csharp=[r"MonGetRandomItems@WorldServer\.MonGen\.cs:474"],
        rust=[r"crates/formula/src/drop\.rs:678"],
        evidence="MonGen.cs:474 Random(MonRandomAddValue)（极品率）/ drop.rs:678",
        note="",
    ),
    # ---- drop：装备升级 ---------------------------------------------------
    dict(
        pid="drop.get_upgrade", group="drop", kind="exact",
        csharp=[r"GameItemSystem\.GetUpgrade@GameItemSystem\.cs:147"],
        rust=[r"crates/formula/src/drop\.rs:178"],
        evidence="GameItemSystem.cs:147 get_upgrade 公共抽数点 / drop.rs:178（两侧都折在 helper 行）",
        note="UpgradeRandom* 的连续成功计数都从这里抽",
    ),
    dict(
        pid="drop.upgrade_weapon", group="drop", kind="exact",
        csharp=[r"UpgradeRandomWeapon@GameItemSystem\.cs:(185|190|206|211|216|221|228)"],
        rust=[r"crates/formula/src/drop\.rs:(190|194|205|209|213|217|223)"],
        evidence="GameItemSystem.cs:185..228 七抽 / drop.rs:190..223 七抽，逐个参数一致(15,20,15,15,24,3,10)",
        note="按 seq 合并后比；单件升级内次序固定",
    ),
    dict(
        pid="drop.upgrade_necklace", group="drop", kind="exact",
        csharp=[r"UpgradeRandomNecklace@GameItemSystem\.cs:(273|278|283|288|293|298)"],
        rust=[r"crates/formula/src/drop\.rs:(261|265|269|273|277|281)"],
        evidence="GameItemSystem.cs:273..298 六抽 / drop.rs:261..281 六抽，参数一致(60,60,30,30,30,20)",
        note="",
    ),
    dict(
        pid="drop.upgrade_rings", group="drop", kind="exact",
        csharp=[r"UpgradeRandomRings@GameItemSystem\.cs:(381|386|391|396)"],
        rust=[r"crates/formula/src/drop\.rs:(351|355|359|363)"],
        evidence="GameItemSystem.cs:381..396 四抽 / drop.rs:351..363 四抽，参数一致(30,30,30,4)",
        note="",
    ),
    # ---- monster_ai ------------------------------------------------------
    dict(
        pid="ai.wondering.gate", group="monster_ai", kind="exact",
        csharp=[r"AnimalObject\.Wondering@AnimalObject\.cs:427"],
        rust=[r"crates/world-bevy/src/monai\.rs:293"],
        evidence="AnimalObject.cs:427 Random(20) / monai.rs:293 random_below(20)",
        note="",
    ),
    dict(
        pid="ai.wondering.turn", group="monster_ai", kind="exact",
        csharp=[r"AnimalObject\.Wondering@AnimalObject\.cs:432"],
        rust=[r"crates/world-bevy/src/monai\.rs:296"],
        evidence="AnimalObject.cs:432 Random(4) / monai.rs:296 random_below(4)",
        note="",
    ),
    dict(
        pid="ai.wondering.dir", group="monster_ai", kind="exact",
        csharp=[r"AnimalObject\.Wondering@AnimalObject\.cs:434"],
        rust=[r"crates/world-bevy/src/monai\.rs:297"],
        evidence="AnimalObject.cs:434 RandomByte(8) / monai.rs:297 random_byte(8)",
        note="",
    ),
    dict(
        pid="ai.think.dir", group="monster_ai", kind="exact",
        csharp=[r"MonsterObject\.Think@MonsterObject\.cs:208"],
        rust=[r"crates/world-bevy/src/monai\.rs:640"],
        evidence="MonsterObject.cs:208 WalkTo(RandomByte(8), ...)（DupMode 恐惧火）/ monai.rs:640",
        note="",
    ),
    # ---- merchant（一个 oracle 站点，两套 Rust 实现） ----------------------
    dict(
        pid="merchant.turn_gate", group="merchant", kind="twin",
        csharp=[r"Merchant\.Run@Merchant\.cs:132"],
        rust=[r"crates/world-bevy/src/merchant\.rs:1602", r"crates/world-bevy/src/npc\.rs:595"],
        evidence="Merchant.cs:132 Random(50) / merchant.rs:1602（可移动商人）+ npc.rs:595（固定 NPC 等价体）",
        note="oracle 一个 Run 覆盖两类商人；Rust 按实体族拆两处 ⇒ twin（比多重集）",
    ),
    dict(
        pid="merchant.turn_dir", group="merchant", kind="twin",
        csharp=[r"Merchant\.Run@Merchant\.cs:134"],
        rust=[r"crates/world-bevy/src/merchant\.rs:1603", r"crates/world-bevy/src/npc\.rs:596"],
        evidence="Merchant.cs:134 RandomByte(8) / merchant.rs:1603 + npc.rs:596",
        note="",
    ),
    dict(
        pid="merchant.hit_gate", group="merchant", kind="twin",
        csharp=[r"Merchant\.Run@Merchant\.cs:138"],
        rust=[r"crates/world-bevy/src/merchant\.rs:1612", r"crates/world-bevy/src/npc\.rs:601"],
        evidence="Merchant.cs:138 Random(50) / merchant.rs:1612 + npc.rs:601",
        note="",
    ),
    # ---- npc_ai ----------------------------------------------------------
    dict(
        pid="guild.turn_gate", group="npc_ai", kind="exact",
        csharp=[r"GuildOfficial\.Run@GuildOfficial\.cs:41"],
        rust=[r"crates/world-bevy/src/npc\.rs:563"],
        evidence="GuildOfficial.cs:41 Random(40) / npc.rs:563",
        note="",
    ),
    dict(
        pid="guild.turn_dir", group="npc_ai", kind="exact",
        csharp=[r"GuildOfficial\.Run@GuildOfficial\.cs:43"],
        rust=[r"crates/world-bevy/src/npc\.rs:564"],
        evidence="GuildOfficial.cs:43 RandomByte(8) / npc.rs:564",
        note="",
    ),
    dict(
        pid="guild.hit_gate", group="npc_ai", kind="exact",
        csharp=[r"GuildOfficial\.Run@GuildOfficial\.cs:47"],
        rust=[r"crates/world-bevy/src/npc\.rs:569"],
        evidence="GuildOfficial.cs:47 Random(30) / npc.rs:569",
        note="",
    ),
    # ---- construct -------------------------------------------------------
    dict(
        pid="ctor.base_animal.host", group="construct", kind="twin",
        csharp=[
            r"BaseObject\.\.ctor@BaseObject\.cs:(438|441)",
            r"AnimalObject\.\.ctor@AnimalObject\.cs:75",
        ],
        rust=[r"bins/game-svr/src/mongen\.rs:(291|292|294|295)"],
        evidence="站点 BaseObject..ctor@BaseObject.cs:438（调用在 :439）/:441 + AnimalObject..ctor@AnimalObject.cs:75（调用在 :76/:77）/ bins mongen.rs:291,292,294,295（1500,2000,3000,3000）",
        note="oracle 实体的 4 抽基础 ctor；Rust 宿主生成路径一套（split 到 4 语句），世界层另一套见 ctor.base_animal.world",
    ),
    dict(
        pid="ctor.base_animal.world", group="construct", kind="twin",
        csharp=[
            r"BaseObject\.\.ctor@BaseObject\.cs:(438|441)",
            r"AnimalObject\.\.ctor@AnimalObject\.cs:75",
        ],
        rust=[r"crates/world-bevy/src/entity\.rs:(175|176|178|179)"],
        evidence="同一 oracle ctor 链（站点 BaseObject..ctor@:438/:441、AnimalObject..ctor@:75）/ entity.rs:175..179 BaseAnimalCtorDraws::draw（固定 NPC/商人构造链）",
        note="与 ctor.base_animal.host 同一批 C# 站点 ⇒ 站点级 ambiguous（两个 Rust 实现分族）",
    ),
    dict(
        pid="ctor.monster_object", group="construct", kind="exact",
        csharp=[r"MonsterObject\.\.ctor@MonsterObject\.cs:65"],
        rust=[r"bins/game-svr/src/mongen\.rs:300"],
        evidence="MonsterObject.cs:65 3000+Random(2000) / bins mongen.rs:300 draw_monster_object",
        note="",
    ),
    dict(
        pid="ctor.at_monster", group="construct", kind="exact",
        csharp=[r"AtMonster\.\.ctor@ATMonster\.cs:10"],
        rust=[r"bins/game-svr/src/mongen\.rs:305"],
        evidence="ATMonster.cs:10 Random(1500)+1500 / bins mongen.rs:305 draw_at_monster",
        note="",
    ),
    dict(
        pid="ctor.derived_search", group="construct", kind="twin",
        csharp=[r"M2Server\.Monster\.Monsters\.(?!AtMonster)\w+\.\.ctor@"],
        rust=[r"bins/game-svr/src/mongen\.rs:310"],
        evidence="StickMonster.cs:17 / SpitSpider.cs:14 / GasAttackMonster.cs:11 / CowMonster.cs:7 / CowKingMonster.cs:19 / DigOutZombi.cs:13 等 1500 抽 / bins mongen.rs:310 draw_search_over（一处承接全部派生）",
        note="多个 oracle 派生 ctor 站点 → 一个 Rust helper 站点（N:1）",
    ),
    dict(
        pid="ctor.play_random_no", group="construct", kind="exact",
        csharp=[r"PlayObject\.\.ctor@PlayObject\.cs:1046"],
        rust=[r"crates/world-bevy/src/ctor_fold\.rs:619"],
        evidence="站点 PlayObject..ctor@PlayObject.cs:1046（调用在 :1047）Random(999999) / ctor_fold.rs:619（PLAYER_CTOR_RANDOM_NO_MOD=999_999）",
        note="登录构造第 5 抽",
    ),
    # ---- combat ----------------------------------------------------------
    dict(
        pid="combat.hit_struck.rnd", group="attack", kind="exact",
        csharp=[r"GetHitStruckDamage@BaseObject\.Base\.cs:792"],
        rust=[r"crates/world-bevy/src/combat\.rs:1005"],
        evidence="BaseObject.Base.cs:792 Random(|Hi(AC)-Lo(AC)|+1) / combat.rs:1005 random_range(0, |hi-lo|+1)",
        note="",
    ),
    dict(
        pid="combat.hit_struck.armor", group="attack", kind="exact",
        csharp=[r"GetHitStruckDamage@BaseObject\.Base\.cs:793"],
        rust=[r"crates/world-bevy/src/combat\.rs:1007"],
        evidence="BaseObject.Base.cs:793 Random(nRnd) / combat.rs:1007 random_range(0, n_rnd)",
        note="",
    ),
    dict(
        pid="combat.attack_power", group="attack", kind="exact",
        csharp=[r"GetAttackPower@BaseObject\.Base\.cs:892"],
        rust=[r"crates/world-bevy/src/combat\.rs:67"],
        evidence="BaseObject.Base.cs:892 Random(power+1) / combat.rs:68 random_range(0, power+1)",
        note="本窗 Rust 侧未触发（可能走 get_attack_power_hit 分支），absent 不等于缺失",
    ),
    dict(
        pid="combat.attack_hit_check", group="attack", kind="twin",
        csharp=[r"_Attack@BaseObject\.Attack\.cs:41"],
        rust=[
            r"crates/world-bevy/src/combat\.rs:1286",
            r"crates/world-bevy/src/monai\.rs:1864",
        ],
        evidence="BaseObject.Attack.cs:41 RandomByte(target.SpeedPoint) / combat.rs:1286（玩家）+ monai.rs:1864（怪）",
        note="oracle 一个 _Attack 覆盖所有攻击者；Rust 按玩家/怪拆两处 ⇒ twin",
    ),
    dict(
        pid="combat.archer_guard.power", group="attack", kind="exact",
        csharp=[r"ArcherGuard\.AttackTarger@ArcherGuard\.cs:24"],
        rust=[r"crates/world-bevy/src/monai\.rs:4925"],
        evidence="ArcherGuard.cs:24 Random(|Hi(DC)-Lo(DC)|+1) / monai.rs:4925 archer_guard_attack_targer_impl",
        note="本窗两侧均未触发（无弓箭守卫）",
    ),
    # ---- mining ----------------------------------------------------------
    dict(
        pid="mine.mine_count", group="spawn", kind="exact",
        csharp=[r"StoneMineEvent\.\.ctor@StoneMineEvent\.cs:39"],
        rust=[r"crates/world-bevy/src/stone_mine\.rs:289"],
        evidence="StoneMineEvent.cs:39 Random(200)+1 / stone_mine.rs:289 random_below(200)+1",
        note="oracle 字面臂该 ctor 全死（AddToMapMineEvent 恒 false）⇒ C# 0 行；Rust 意图臂 3516 行。见 docs/issues/openmir2-mining.md",
    ),
    dict(
        pid="mine.add_stone_count", group="spawn", kind="exact",
        csharp=[r"StoneMineEvent\.\.ctor@StoneMineEvent\.cs:42"],
        rust=[r"crates/world-bevy/src/stone_mine\.rs:290"],
        evidence="StoneMineEvent.cs:42 Random(80)+1 / stone_mine.rs:290 random_below(80)+1",
        note="同上：oracle 字面臂 0 行",
    ),

    # ---- combat：玩家攻方 / 受击 / 干肉（butch_two_draws 场景补表） --------
    dict(
        pid="combat.attack_power.player.power", group="attack", kind="exact",
        csharp=[r"PlayObject\.GetAttackPower@PlayObject\.cs:2929"],
        rust=[r"crates/world-bevy/src/combat\.rs:109"],
        evidence="PlayObject.cs:2929 Random(nPower+1)（Luck<=0 支）/ combat.rs:109",
        note="玩家 override：Base 版之外多 Luck 两段，不能拿 base 代替",
    ),
    dict(
        pid="combat.attack_power.player.luck", group="attack", kind="exact",
        csharp=[r"PlayObject\.GetAttackPower@PlayObject\.cs:2934"],
        rust=[r"crates/world-bevy/src/combat\.rs:111"],
        evidence="PlayObject.cs:2932 Random(10-max(0,-Luck))（归因到 :2934）/ combat.rs:111",
        note="C# 站点行是调用后的语句行，不是 Random 调用行",
    ),
    dict(
        pid="combat.attack_success.poison", group="attack", kind="exact",
        csharp=[r"AttackSuccess@PlayObject\.Attack\.cs:223"],
        rust=[r"crates/world-bevy/src/combat\.rs:1571"],
        evidence="PlayObject.Attack.cs:221 Random(AntiPoison+AttackPosionRate)（归因到 :223）/ combat.rs:1571",
        note="同一 C# 归因行被 :221 毒抽与 :225 武器耐久抽共用 ⇒ 站点级 ambiguous（见同 pid 前缀另一条）",
    ),
    dict(
        pid="combat.attack_success.weapon", group="attack", kind="exact",
        csharp=[r"AttackSuccess@PlayObject\.Attack\.cs:223"],
        rust=[r"crates/world-bevy/src/combat\.rs:1426"],
        evidence="PlayObject.Attack.cs:225 Random(5)+2 / combat.rs:1426 attack_success_weapon_damage",
        note="与 poison 共用 C# 站点 ⇒ 两条配对同时命中 ⇒ ambiguous（必须靠更细归因或调度器消除）",
    ),
    dict(
        pid="combat.struck.wear_damage", group="attack", kind="exact",
        csharp=[r"PlayObject\.StruckDamage@PlayObject\.cs:2957"],
        rust=[r"crates/world-bevy/src/combat\.rs:978"],
        evidence="PlayObject.cs:2957 Random(10)+5 / combat.rs:978",
        note="受击扣装备耐久的基础伤害",
    ),
    dict(
        pid="combat.struck.wear_slot", group="attack", kind="exact",
        csharp=[r"PlayObject\.StruckDamage@PlayObject\.cs:3000"],
        rust=[r"crates/world-bevy/src/combat\.rs:986"],
        evidence="PlayObject.cs:3000 每格 Random(8)==0 / combat.rs:986",
        note="",
    ),
    dict(
        pid="combat.struck.meat", group="attack", kind="exact",
        csharp=[r"AnimalObject\.Struck@AnimalObject\.cs:352"],
        rust=[r"crates/world-bevy/src/monai\.rs:813"],
        evidence="AnimalObject.cs:352 Random(300) 肉品质 / monai.rs:813",
        note="",
    ),
    dict(
        pid="butch.item_leathery", group="player_run", kind="exact",
        csharp=[r"ClientGetButchItem@PlayObject\.Operate\.cs:722"],
        rust=[r"crates/world-bevy/src/world\.rs:14381"],
        evidence="PlayObject.Operate.cs:722 Random(16)+5 / world.rs:14381",
        note="屠宰尸体：BodyLeathery 扣减（第 1 抽）",
    ),
    dict(
        pid="butch.meat_quality", group="player_run", kind="exact",
        csharp=[r"ClientGetButchItem@PlayObject\.Operate\.cs:723"],
        rust=[r"crates/world-bevy/src/world\.rs:14382"],
        evidence="PlayObject.Operate.cs:723 Random(201)+100 / world.rs:14382",
        note="屠宰尸体：MeatQuality 扣减（第 2 抽）",
    ),
    dict(
        pid="space_move.dup_push_dir", group="space_move", kind="exact",
        csharp=[r"PlayObject\.Run@PlayObject\.Message\.cs:283"],
        rust=[r"crates/world-bevy/src/run_gap\.rs:26"],
        evidence="PlayObject.Message.cs:283 CharPushed(RandomByte(8),1) / run_gap.rs:26 dup_push_dir",
        note="重叠推挤方向；C# 侧本窗未触发",
    ),
    dict(
        pid="drop.upgrade_helmet", group="drop", kind="exact",
        csharp=[r"UpgradeRandomHelmet@GameItemSystem\.cs:(443|448|453|458|463|468)"],
        rust=[r"crates/formula/src/drop\.rs:(403|407|411|415|419|423)"],
        evidence="GameItemSystem.cs:443..468 六抽 / drop.rs:403..423 六抽，参数一致(40,30,30,30,30,4)",
        note="gm_batch 场景补表",
    ),
]


# ---------------------------------------------------------------------------
# 已知非对称缺失（**产品事实**，不是锚失效）
# ---------------------------------------------------------------------------
# fail-closed 守卫：某配对一侧有行、另一侧 0 行 ⇒ 默认判 `anchor_unresolved`
#（装置红，rc=2），因为最常见的原因是站点正则里的行号随代码移动漂移、匹配静默失效。
# 只有这里登记过的 (pid, side) 才允许单侧 0 行而不触发装置红 —— 每条都必须带
# 代码/窗口证据；新增条目先在本卡落证据评论，**不许**为了把红变绿现场加。
EXPECTED_ABSENT = {
    ("mine.mine_count", "csharp"): (
        "oracle 矿事件 ctor 字面臂全死（AddToMapMineEvent 恒 false）⇒ C# 0 抽；"
        "Rust stone_mine.rs:289 意图臂每 200ms 1 抽。"
        "证据：docs/issues/openmir2-mining.md；W3 窗口 csharp 0 行 / rust 3516 行"
    ),
    ("mine.add_stone_count", "csharp"): (
        "同上（stone_mine.rs:290 第二抽）；证据同 mine.mine_count"
    ),
    ("drop.upgrade_rings", "csharp"): (
        "C# 本窗未触发 StdMode22 升级：源锚正确 GameItemSystem.cs:381/386/391/396（方法 :378，调用 :1210）；"
        "W3A-1 csharp/rng-stream.tsv 64 sites 无 UpgradeRandomRings；Rust drop.rs:351/355/359/363 各 1（4 抽）。"
        "证据：W3A-ANCHOR-TRIAGE.md §2.1（sha 67eb8781）；归 ③ 驱动/夹具基线，非锚漂移。"
    ),
    ("combat.attack_success.poison", "rust"): (
        "C# 4 行 PlayObject.Attack.cs:223 均 Next(max)=5（seq 117152/124801/132549/138589），系 :225 武器耐久抽共享归因，非毒抽；"
        "Rust 源锚正确 combat.rs:1571，但外层 !un_paralysis && paralysis 本窗未满足 ⇒ 毒门 0 行；Rust 武器抽 combat.rs:1426 2 行均 Next(5)。"
        "证据：W3A-ANCHOR-TRIAGE.md §2.2（sha 67eb8781）；属 pair 歧义 + 场景未触发。"
    ),
    ("space_move.dup_push_dir", "csharp"): (
        "C# 本窗未触发 CheckDupObj：源锚正确 PlayObject.Message.cs:283（CharPushed(RandomByte(8),1)）；"
        "W3A-1 csharp/rng-stream.tsv 64 sites 无该行；Rust run_gap.rs:26 3 行。"
        "证据：W3A-ANCHOR-TRIAGE.md §2.3（sha 67eb8781）；归 ③ 驱动/场景，非锚漂移。"
    ),
    ("drop.upgrade_helmet", "csharp"): (
        "C# 本窗未触发 StdMode15 升级：源锚正确 GameItemSystem.cs:443/448/453/458/463/468（方法 :440，调用 :1216）；"
        "W3A-1 csharp/rng-stream.tsv 无 UpgradeRandomHelmet；Rust drop.rs:403/407/411/415/419/423 各 1（6 抽）。"
        "证据：W3A-ANCHOR-TRIAGE.md §2.4（sha 67eb8781）；与 rings 同族 ③ 驱动/夹具，非锚漂移。"
    ),
}


# ---------------------------------------------------------------------------
# trace 解析
# ---------------------------------------------------------------------------
class InputError(Exception):
    """输入不可比（文件坏 / 行坏 / 两侧不可对齐）。rc=2。"""


#: trace 里允许与抽数行混排的**已知**标记行首 token（首列非 int）。
#: 只收真实存在的：`ISOLATE_ATTACK` 由 C# hook 隔离口径写入（StartupHook.cs:303）。
#: 按**首 token**匹配（空格 / tab / 裸 token 都认，不依赖尾随分隔符）。
#: 未知非 int 行一律 rc=2（fail-closed）：宁可判不了，不静默吞坏行。
KNOWN_MARKER_TOKENS = ("ISOLATE_ATTACK",)


class Row(object):
    __slots__ = ("seq", "kind", "arg", "value", "site", "nkind", "narg", "value_int")

    def __init__(self, seq, kind, arg, value, site):
        self.seq = seq
        self.kind = kind
        self.arg = arg
        self.value = value
        self.site = site
        self.nkind, self.narg = norm_desc(kind, arg)
        try:
            self.value_int = int(value)
        except (TypeError, ValueError):
            self.value_int = None

    def desc(self):
        return (self.nkind, self.narg)

    def __repr__(self):
        return "Row(seq=%d, %s, %s, site=%s)" % (self.seq, self.nkind, self.narg, self.site)


class Trace(object):
    def __init__(self, path):
        self.path = path
        self.rows = []
        self.sites = collections.Counter()
        self.markers = []
        self.seed = None
        self.probe = None
        self.schedule = None
        self.dropped = 0
        self._parse()

    def _parse(self):
        try:
            fh = open(self.path, "r", encoding="utf-8-sig", errors="replace")
        except OSError as exc:
            raise InputError("打不开 trace %s: %s" % (self.path, exc))
        with fh:
            for lineno, line in enumerate(fh, 1):
                line = line.rstrip("\r\n")
                if not line:
                    continue
                if line.startswith("SEED_PROBE"):
                    parts = line.split()
                    try:
                        self.probe = tuple(int(x) for x in parts[1:])
                    except ValueError:
                        raise InputError("%s:%d: SEED_PROBE 不是整数序列: %r"
                                         % (self.path, lineno, line))
                    continue
                if "INJECT_OK" in line:
                    parts = line.split("\t")
                    try:
                        self.seed = int(parts[2])
                    except (IndexError, ValueError):
                        raise InputError("%s:%d: INJECT_OK 行缺 seed: %r"
                                         % (self.path, lineno, line))
                    continue
                if line.startswith("SCHEDULE "):
                    self.schedule = line.split()[1]
                    continue
                parts = line.split("\t")
                try:
                    seq = int(parts[0])
                except ValueError:
                    # 已知标记行（如 `ISOLATE_ATTACK <seed> isolate_sites=<path>`）不进抽数表；
                    # 按首 token 匹配（空格/tab/裸 token 都认）；未知非 int 首列是坏行 ⇒ rc=2。
                    first = parts[0].split(None, 1)
                    if first and first[0] in KNOWN_MARKER_TOKENS:
                        self.markers.append(line)
                        continue
                    raise InputError(
                        "%s:%d: 未知非 int 首行（已知标记只有 %s）: %r"
                        % (self.path, lineno, ", ".join(KNOWN_MARKER_TOKENS),
                           line[:160]))
                if len(parts) < 5:
                    raise InputError("%s:%d: 数据行不足 5 列（seq/kind/arg/result/site）: %r"
                                     % (self.path, lineno, line[:160]))
                row = Row(seq, parts[1].strip(), parts[2].strip(), parts[3].strip(), parts[4].strip())
                self.rows.append(row)
                self.sites[row.site] += 1
        if not self.rows:
            raise InputError("%s: trace 没有抽数行" % self.path)
        seqs = [r.seq for r in self.rows]
        if seqs != sorted(seqs):
            raise InputError("%s: seq 不是单调递增（文件被重排过？）" % self.path)
        if len(set(seqs)) != len(seqs):
            raise InputError("%s: seq 有重复" % self.path)


def norm_site(site):
    return (site or "").replace("\\", "/")


def norm_desc(kind, arg):
    """`(kind, arg)` → 可跨侧比较的描述符；`Next(0,m)` 归一成 `Next(m)`。"""
    if kind == "Next(min,max)":
        try:
            v = int(arg)
        except (TypeError, ValueError):
            raise InputError("Next(min,max) 的 arg 不是整数: %r" % (arg,))
        mn = v >> 32
        mx = v & 0xFFFFFFFF
        if mn == 0:
            return ("Next(max)", str(mx))
        return ("Next(min,max)", "%d,%d" % (mn, mx))
    if kind == "Next(max)":
        try:
            return ("Next(max)", str(int(arg)))
        except (TypeError, ValueError):
            raise InputError("Next(max) 的 arg 不是整数: %r" % (arg,))
    return (kind, arg)


# ---------------------------------------------------------------------------
# 配对匹配
# ---------------------------------------------------------------------------
class Pair(object):
    __slots__ = ("pid", "group", "kind", "csharp", "rust", "evidence", "note")

    def __init__(self, d):
        self.pid = d["pid"]
        self.group = d["group"]
        self.kind = d["kind"]
        self.csharp = [re.compile(p) for p in d["csharp"]]
        self.rust = [re.compile(p) for p in d["rust"]]
        self.evidence = d["evidence"]
        self.note = d.get("note", "")

    def rx(self, side):
        return self.csharp if side == "csharp" else self.rust

    def matches(self, site, side):
        s = norm_site(site)
        return any(rx.search(s) for rx in self.rx(side))


def build_pairs(rows=None):
    pairs = [Pair(d) for d in (rows if rows is not None else PAIRS)]
    seen = set()
    for p in pairs:
        if p.pid in seen:
            raise InputError("PAIRS 里 pid 重复: %s" % p.pid)
        seen.add(p.pid)
        if p.kind not in ("exact", "split", "twin"):
            raise InputError("pair %s 的 kind 非法: %s" % (p.pid, p.kind))
        if not p.csharp or not p.rust:
            raise InputError("pair %s 少一侧正则" % p.pid)
    return pairs


SIDE_OTHER = {"csharp": "rust", "rust": "csharp"}


def classify_site(site, side, pairs, other_sites):
    """返回 (class, [pair_id...])。class ∈ matched/ambiguous/absent/unmatched。

    * 命中 >1 个配对 ⇒ ambiguous（映射不是函数）；
    * 命中 1 个 `twin` 配对 ⇒ ambiguous（同一 oracle 站点按实体族拆给两套实现）；
    * 命中 1 个 `exact`/`split` 配对、对侧本 trace 有该配对的站点 ⇒ matched；
    * 对侧没有 ⇒ absent。
    """
    hits = [p for p in pairs if p.matches(site, side)]
    if not hits:
        return "unmatched", []
    if len(hits) > 1:
        return "ambiguous", [p.pid for p in hits]
    p = hits[0]
    if p.kind == "twin":
        return "ambiguous", [p.pid]
    if any(p.matches(s, SIDE_OTHER[side]) for s in other_sites):
        return "matched", [p.pid]
    return "absent", [p.pid]


# ---------------------------------------------------------------------------
# 比较核心
# ---------------------------------------------------------------------------
def index_rows(trace, side, pairs):
    """每行记住它命中的 pair_id 列表；返回 pid → [Row]（保 seq 序）。"""
    by_pair = collections.defaultdict(list)
    for row in trace.rows:
        for p in pairs:
            if p.matches(row.site, side):
                by_pair[p.pid].append(row)
    return by_pair


def first_desc_divergence(a, b):
    n = min(len(a), len(b))
    for i in range(n):
        if a[i] != b[i]:
            return i
    if len(a) != len(b):
        return n
    return None


def evaluate_pair(pair, cs_rows, rs_rows):
    res = {
        "pid": pair.pid,
        "group": pair.group,
        "kind": pair.kind,
        "evidence": pair.evidence,
        "note": pair.note,
        "sites_csharp": sorted(collections.Counter(r.site for r in cs_rows).items()),
        "sites_rust": sorted(collections.Counter(r.site for r in rs_rows).items()),
        "n_csharp": len(cs_rows),
        "n_rust": len(rs_rows),
    }
    if not cs_rows or not rs_rows:
        res["observed"] = False
        res["ok"] = False
        res["reason"] = "absent"
        return res
    res["observed"] = True
    res["count_equal"] = len(cs_rows) == len(rs_rows)
    if pair.kind == "twin":
        cs_ms = collections.Counter(r.desc() for r in cs_rows)
        rs_ms = collections.Counter(r.desc() for r in rs_rows)
        res["descriptor_equal"] = cs_ms == rs_ms
        res["shape_equal"] = set(cs_ms) == set(rs_ms)
        only_cs = sorted((cs_ms - rs_ms).items())
        only_rs = sorted((rs_ms - cs_ms).items())
        res["only_csharp_desc"] = [("%s:%s" % k, v) for k, v in only_cs[:10]]
        res["only_rust_desc"] = [("%s:%s" % k, v) for k, v in only_rs[:10]]
        res["first_divergence"] = None
        # 多重集相等才算 ok：集合相等 + 总数相等不够——{8x2,9x1} vs {8x1,9x2} 必须红。
        res["ok"] = res["descriptor_equal"]
        if not res["shape_equal"]:
            res["reason"] = "shape_mismatch"
        elif not res["descriptor_equal"]:
            res["reason"] = "count_delta"
        else:
            res["reason"] = "ok"
        return res
    # exact / split：按 seq 合并后逐条比描述符
    cs_desc = [r.desc() for r in cs_rows]
    rs_desc = [r.desc() for r in rs_rows]
    idx = first_desc_divergence(cs_desc, rs_desc)
    res["first_divergence"] = idx
    res["descriptor_equal"] = idx is None
    if idx is not None:
        res["sample_csharp"] = ["%s:%s" % cs_desc[i] for i in range(idx, min(idx + 3, len(cs_desc)))]
        res["sample_rust"] = ["%s:%s" % rs_desc[i] for i in range(idx, min(idx + 3, len(rs_desc)))]
    res["ok"] = res["descriptor_equal"] and res["count_equal"]
    if not res["descriptor_equal"]:
        # 前缀内逐条一致、只是长度不同 ⇒ 只报 length_only（形状没差，差的是调用次数）。
        if idx == min(len(cs_desc), len(rs_desc)):
            res["reason"] = "length_only"
        else:
            res["reason"] = "descriptor_mismatch"
    elif not res["count_equal"]:
        res["reason"] = "count_delta"
    else:
        res["reason"] = "ok"
    return res


def compare_traces(cs, rs, pairs=None, mode="structure"):
    pairs = pairs or build_pairs()
    report = {
        "mode": mode,
        "csharp": {"path": cs.path, "rows": len(cs.rows), "sites": len(cs.sites),
                   "seed": cs.seed, "probe": list(cs.probe or []),
                   "markers": list(cs.markers)},
        "rust": {"path": rs.path, "rows": len(rs.rows), "sites": len(rs.sites),
                 "seed": rs.seed, "probe": list(rs.probe or []),
                 "markers": list(rs.markers)},
        "diagnostics": {
            "seed_equal": cs.seed == rs.seed if (cs.seed is not None and rs.seed is not None) else None,
            "probe_equal": (list(cs.probe) == list(rs.probe)) if (cs.probe and rs.probe) else None,
            "total_rows_csharp": len(cs.rows),
            "total_rows_rust": len(rs.rows),
            "total_rows_delta": len(cs.rows) - len(rs.rows),
            "markers": {"csharp": len(cs.markers), "rust": len(rs.markers)},
            "note": "seed/probe/总数只作诊断，不进入 verdict（卡面 ④）",
        },
        "classes": {},
        "reasons": [],
    }
    # 输入不可比：两侧都有 seed/probe 时必须一致，否则值流没有同一注入，判不了。
    if cs.seed is not None and rs.seed is not None and cs.seed != rs.seed:
        raise InputError("两侧 seed 不同（%r != %r）：不是同一注入，不可比" % (cs.seed, rs.seed))
    if cs.probe and rs.probe and list(cs.probe) != list(rs.probe):
        raise InputError("两侧 SEED_PROBE 不同：RNG 核就不是同一个，不可比")

    if mode == "stream":
        return _compare_stream(cs, rs, pairs, report)

    # ---- structure 模式：站点级映射 + 每对描述符序列 ----
    cs_rows_by_pair = index_rows(cs, "csharp", pairs)
    rs_rows_by_pair = index_rows(rs, "rust", pairs)

    # 装置红守卫：一侧有行、另一侧 0 行 ⇒ 先怀疑锚漂移（正则行号失效），判
    # `anchor_unresolved`（rc=2），**不**评成产品缺失。EXPECTED_ABSENT 登记过的
    # (pid, side) 例外（已用证据确认的产品事实）。两侧都 0 行属「场景未触发」，
    # 不是锚漂移，不触发。
    anchor_unresolved = []
    expected_absent_hits = []
    for p in pairs:
        cs_rows = cs_rows_by_pair.get(p.pid, [])
        rs_rows = rs_rows_by_pair.get(p.pid, [])
        if bool(cs_rows) == bool(rs_rows):
            continue
        side = "rust" if cs_rows else "csharp"
        trace = rs if side == "rust" else cs
        other_rows = cs_rows if side == "rust" else rs_rows
        if (p.pid, side) in EXPECTED_ABSENT:
            expected_absent_hits.append({"pair": p.pid, "side": side,
                                         "why": EXPECTED_ABSENT[(p.pid, side)]})
            continue
        anchor_unresolved.append({
            "pair": p.pid,
            "side": side,
            "expected_regex": " | ".join(rx.pattern for rx in p.rx(side)),
            "actual_hits": 0,
            "other_side_hits": len(other_rows),
            "searched_sites": len(trace.sites),
            "stream": trace.path,
            "hint": "核对 --list-pairs 的行号与当前源文件（代码移动后锚会漂移）",
        })
    if anchor_unresolved:
        report["anchor_unresolved"] = anchor_unresolved
    if expected_absent_hits:
        report["expected_absent_hits"] = expected_absent_hits

    cs_site_class = {site: classify_site(site, "csharp", pairs, rs.sites) for site in cs.sites}
    rs_site_class = {site: classify_site(site, "rust", pairs, cs.sites) for site in rs.sites}

    classes = {}
    for side, site_class, site_counts in (
            ("csharp", cs_site_class, cs.sites),
            ("rust", rs_site_class, rs.sites)):
        buckets = collections.defaultdict(list)
        for site, (cls, pids) in sorted(site_class.items()):
            buckets[cls].append({"site": site, "rows": site_counts[site],
                                 "pairs": pids})
        classes[side] = {k: {"sites": len(v), "rows": sum(x["rows"] for x in v), "samples": v[:8]}
                         for k, v in buckets.items()}
    report["classes"] = classes

    pair_results = []
    for p in pairs:
        cs_rows = cs_rows_by_pair.get(p.pid, [])
        rs_rows = rs_rows_by_pair.get(p.pid, [])
        if not cs_rows and not rs_rows:
            continue
        pr = evaluate_pair(p, cs_rows, rs_rows)
        pair_results.append(pr)
        if not pr["ok"]:
            if pr["reason"] == "descriptor_mismatch":
                report["reasons"].append("descriptor_mismatch:%s@%d" % (p.pid, pr["first_divergence"]))
            elif pr["reason"] == "length_only":
                report["reasons"].append("length_only:%s(%d!=%d)" % (p.pid, pr["n_csharp"], pr["n_rust"]))
            elif pr["reason"] == "shape_mismatch":
                report["reasons"].append("shape_mismatch:%s" % p.pid)
            elif pr["reason"] == "count_delta":
                report["reasons"].append("count_delta:%s(%d!=%d)" % (p.pid, pr["n_csharp"], pr["n_rust"]))
            elif pr["reason"] == "absent":
                anchor_side = next((u["side"] for u in anchor_unresolved
                                    if u["pair"] == p.pid), None)
                if anchor_side is not None:
                    report["reasons"].append(
                        "anchor_unresolved:%s:%s" % (p.pid, anchor_side))
                else:
                    report["reasons"].append("pair_absent:%s" % p.pid)
    report["pairs"] = pair_results

    for side in ("csharp", "rust"):
        for cls in ("ambiguous", "unmatched", "absent"):
            n = classes[side].get(cls, {}).get("sites", 0)
            if n:
                report["reasons"].append("%s_sites:%s=%d" % (cls, side, n))

    report["verdict"] = "ALIGNED" if not report["reasons"] else "NOT_ALIGNED"
    return report


def _compare_stream(cs, rs, pairs, report):
    """公共注入序列模式：两侧必须声明同一个 SCHEDULE，按全局序逐行比
    (pair_id, descriptor, value)。"""
    if cs.schedule is None or rs.schedule is None:
        raise InputError("stream 模式要求两侧 trace header 都有 `SCHEDULE <id>`"
                         "（本窗 trace 没有；见设计文档 §公共注入序列）")
    if cs.schedule != rs.schedule:
        raise InputError("两侧 SCHEDULE 不同（%r != %r）" % (cs.schedule, rs.schedule))
    if len(cs.rows) != len(rs.rows):
        report["reasons"].append("stream_count_delta(%d!=%d)" % (len(cs.rows), len(rs.rows)))
    pid_cache = {"csharp": {}, "rust": {}}

    def pid_of(row, side):
        cache = pid_cache[side]
        if row.site not in cache:
            hits = [p.pid for p in pairs if p.matches(row.site, side)]
            cache[row.site] = hits[0] if len(hits) == 1 else None
        return cache[row.site]

    n = min(len(cs.rows), len(rs.rows))
    value_mismatch = 0
    desc_mismatch = 0
    site_mismatch = 0
    first = None
    for i in range(n):
        a = cs.rows[i]
        b = rs.rows[i]
        pa, pb = pid_of(a, "csharp"), pid_of(b, "rust")
        bad = None
        if pa is None or pb is None or pa != pb:
            site_mismatch += 1
            bad = "site"
        elif a.desc() != b.desc():
            desc_mismatch += 1
            bad = "descriptor"
        elif a.value_int is None or b.value_int is None or a.value_int != b.value_int:
            value_mismatch += 1
            bad = "value"
        if bad and first is None:
            first = {"index": i, "what": bad,
                     "csharp": {"site": a.site, "desc": "%s:%s" % a.desc(), "value": a.value},
                     "rust": {"site": b.site, "desc": "%s:%s" % b.desc(), "value": b.value}}
    report["stream"] = {
        "schedule": cs.schedule,
        "compared": n,
        "site_mismatch": site_mismatch,
        "descriptor_mismatch": desc_mismatch,
        "value_mismatch": value_mismatch,
        "first": first,
    }
    for key, cnt in (("stream_site_mismatch", site_mismatch),
                     ("stream_descriptor_mismatch", desc_mismatch),
                     ("stream_value_mismatch", value_mismatch)):
        if cnt:
            report["reasons"].append("%s=%d" % (key, cnt))
    report["verdict"] = "ALIGNED" if not report["reasons"] else "NOT_ALIGNED"
    return report


# ---------------------------------------------------------------------------
# 输出
# ---------------------------------------------------------------------------
def render_text(report, samples=5, out=sys.stdout):
    w = out.write
    w("== rng_crossside_align（%s）==\n" % report["mode"])
    for side in ("csharp", "rust"):
        d = report[side]
        w("%-6s %s\n       rows=%d sites=%d\n" % (side, d["path"], d["rows"], d["sites"]))
    dg = report["diagnostics"]
    w("\n[DIAGNOSTICS — 只作诊断，不进入 verdict（卡面 ④）]\n")
    w("  seed  : %r / %r  equal=%r\n" % (
        report["csharp"]["seed"], report["rust"]["seed"], dg["seed_equal"]))
    w("  probe : equal=%r\n" % (dg["probe_equal"],))
    w("  rows  : %d / %d  delta=%d\n" % (
        dg["total_rows_csharp"], dg["total_rows_rust"], dg["total_rows_delta"]))
    w(("  markers: csharp=%d rust=%d（已知标记行，如 ISOLATE_ATTACK）" + chr(92) + "n") % (
        dg["markers"]["csharp"], dg["markers"]["rust"]))
    w("  note  : %s\n" % dg["note"])

    w("\n[站点级分类]\n")
    w("  %-7s %8s %10s %7s %10s\n" % ("side", "matched", "ambiguous", "absent", "unmatched"))
    for side in ("csharp", "rust"):
        c = report["classes"].get(side, {})
        w("  %-7s %8d %10d %7d %10d\n" % (
            side, c.get("matched", {}).get("sites", 0),
            c.get("ambiguous", {}).get("sites", 0),
            c.get("absent", {}).get("sites", 0),
            c.get("unmatched", {}).get("sites", 0)))
    for side in ("csharp", "rust"):
        for cls in ("unmatched", "ambiguous", "absent"):
            bucket = report["classes"].get(side, {}).get(cls)
            if not bucket or not bucket["samples"]:
                continue
            w("\n  %s / %s 样例（站点数=%d，抽数=%d）:\n"
              % (side, cls, bucket["sites"], bucket["rows"]))
            for s in bucket["samples"][:max(1, samples)]:
                w("    %6d 抽  %s  %s\n" % (s["rows"], s["site"], ",".join(s["pairs"])))

    w("\n[配对评估]（只列至少一侧有抽数的配对；reason=ok 才绿）\n")
    w("  %-30s %-6s %8s %8s %-20s %s\n" % ("pid", "kind", "n_cs", "n_rs", "reason", "first@"))
    for pr in report.get("pairs", []):
        first = "" if pr.get("first_divergence") is None else str(pr["first_divergence"])
        w("  %-30s %-6s %8d %8d %-20s %s\n" % (
            pr["pid"], pr["kind"], pr["n_csharp"], pr["n_rust"], pr["reason"], first))
        if pr["reason"] == "descriptor_mismatch":
            w("      C# %s\n      RS %s\n" % (" | ".join(pr.get("sample_csharp", [])),
                                              " | ".join(pr.get("sample_rust", []))))
        elif pr["reason"] == "length_only":
            w(("      （前 %d 条描述符一致，仅长度不同）" + chr(10))
              % min(pr["n_csharp"], pr["n_rust"]))
        elif pr["reason"] == "shape_mismatch":
            w("      only C#: %s\n      only RS: %s\n" % (
                pr.get("only_csharp_desc", []), pr.get("only_rust_desc", [])))

    if "stream" in report:
        st = report["stream"]
        w("\n[stream]\n  schedule=%s compared=%d site=%d desc=%d value=%d\n" % (
            st["schedule"], st["compared"], st["site_mismatch"],
            st["descriptor_mismatch"], st["value_mismatch"]))
        if st["first"]:
            w("  first divergence: %s\n" % json.dumps(st["first"], ensure_ascii=False))

    if report.get("anchor_unresolved"):
        w("\n[ANCHOR_UNRESOLVED — 装置红：配对锚可能已漂移]\n")
        for u in report["anchor_unresolved"]:
            w("  %s side=%s hits=%d/%d sites stream=%s\n" % (
                u["pair"], u["side"], u["actual_hits"], u["searched_sites"], u["stream"]))
            w("      expected: %s\n" % u["expected_regex"])
            w("      %s\n" % u["hint"])
        w("  处置：改锚后重跑；**不许**当作产品缺失。\n")
    if report.get("expected_absent_hits"):
        w("\n[EXPECTED_ABSENT — 已登记的产品事实，单侧 0 行不触发装置红]\n")
        for u in report["expected_absent_hits"]:
            w("  %s side=%s：%s\n" % (u["pair"], u["side"], u["why"]))

    w("\n[结论] %s%s\n" % (
        report["verdict"],
        "（anchor_unresolved ⇒ rc=2 装置红）" if report.get("anchor_unresolved") else ""))
    if report["reasons"]:
        w("  原因（%d 条）：\n" % len(report["reasons"]))
        for r in report["reasons"]:
            w("    - %s\n" % r)
    else:
        w("  站点映射闭环 + 每个配对描述符序列/计数一致。\n")
        w("  注意：这只证明**本 trace 的结构对齐**；语义等价仍要看值与真机窗口。\n")


def verdict_rc(report):
    # 装置红优先：锚漂移下「缺失」结论不可信，rc=2（不可比），不能混进 NOT_ALIGNED。
    if report.get("anchor_unresolved"):
        return 2
    return 0 if report["verdict"] == "ALIGNED" else 1


# ---------------------------------------------------------------------------
# selftest
# ---------------------------------------------------------------------------
def _trace_text(rows, seed=42, probe=(1434747710, 302596119, 269548474, 1122627734,
                                      361709742, 563913476, 1555655117, 1101493307),
                schedule=None):
    lines = ["1\tINJECT_OK\t%d\t0" % seed]
    if probe is not None:
        lines.append("SEED_PROBE " + " ".join(str(x) for x in probe))
    if schedule:
        lines.append("SCHEDULE " + schedule)
    for r in rows:
        lines.append("\t".join(str(x) for x in r))
    return "\n".join(lines) + "\n"


def _run_case(tmpdir, name, cs_text, rs_text, mode="structure"):
    cs_path = os.path.join(tmpdir, name + ".csharp.tsv")
    rs_path = os.path.join(tmpdir, name + ".rust.tsv")
    with open(cs_path, "w", encoding="utf-8", newline="\n") as fh:
        fh.write(cs_text)
    with open(rs_path, "w", encoding="utf-8", newline="\n") as fh:
        fh.write(rs_text)
    try:
        cs = Trace(cs_path)
        rs = Trace(rs_path)
        report = compare_traces(cs, rs, mode=mode)
        return verdict_rc(report), report, None
    except InputError as exc:
        return 2, None, str(exc)


def selftest(verbose=False, out=sys.stdout):
    cases = []
    _tmpdir_obj = tempfile.TemporaryDirectory(prefix="rng-align-selftest-")
    tmpdir = _tmpdir_obj.name

    def expect(name, cs_text, rs_text, want_rc, want_reason=None, mode="structure"):
        rc, report, err = _run_case(tmpdir, name, cs_text, rs_text, mode)
        reasons = (report or {}).get("reasons", []) if report else []
        ok = rc == want_rc and (want_reason is None or any(want_reason in r for r in reasons))
        cases.append((name, ok, rc, want_rc, reasons, err))

    dir_site_cs = "GameSrv.Word.WorldServer.CreateMonster@WorldServer.MonGen.cs:740"
    dir_site_rs = "bins\\game-svr\\src\\mongen.rs:498"

    # 1. 绿：一个 exact 配对，描述符/计数一致。
    expect(
        "green_exact",
        _trace_text([(1, "Next(max)", 8, 3, dir_site_cs), (2, "Next(max)", 8, 5, dir_site_cs)]),
        _trace_text([(1, "Next(max)", 8, 3, dir_site_rs), (2, "Next(max)", 8, 5, dir_site_rs)]),
        0,
    )

    # 2. 红：twin 配对（一个 oracle 站点两套 Rust 实现）⇒ ambiguous。
    expect(
        "ambiguous_twin",
        _trace_text([(1, "Next(max)", 50, 0, "GameSrv.Npc.Merchant.Run@Merchant.cs:132"),
                     (2, "Next(max)", 50, 0, "GameSrv.Npc.Merchant.Run@Merchant.cs:134")]),
        _trace_text([(1, "Next(max)", 50, 0, "crates\\world-bevy\\src\\merchant.rs:1603"),
                     (2, "Next(max)", 50, 0, "crates\\world-bevy\\src\\npc.rs:595")]),
        1, "ambiguous_sites",
    )

    # 3. 红：unknown 站点（配对表没有）⇒ unmatched。
    expect(
        "unknown_site",
        _trace_text([(1, "Next(max)", 7, 0, "Acme.Foo.Bar@Foo.cs:1")]),
        _trace_text([(1, "Next(max)", 7, 0, "crates/acme/src/foo.rs:1")]),
        1, "unmatched_sites",
    )

    # 4. 卡面 ④：SEED_PROBE 相同、总抽数相同，但描述符不同 ⇒ 必须红。
    expect(
        "false_green_seed_probe_and_totals_equal",
        _trace_text([(1, "Next(max)", 8, 0, dir_site_cs), (2, "Next(max)", 8, 0, dir_site_cs)]),
        _trace_text([(1, "Next(max)", 8, 0, dir_site_rs), (2, "Next(max)", 9, 0, dir_site_rs)]),
        1, "descriptor_mismatch",
    )

    # 5. 红（装置）：配对在一侧有行、对侧 0 行 ⇒ anchor_unresolved/rc=2（fail-closed）；
    #    不再判 pair_absent —— 单侧缺失先怀疑锚漂移，白名单见 EXPECTED_ABSENT。
    expect(
        "absent_counterpart_is_anchor_red",
        _trace_text([(1, "Next(max)", 8, 0, dir_site_cs)]),
        _trace_text([(1, "Next(max)", 50, 0, "crates\\world-bevy\\src\\merchant.rs:1603")]),
        2, "anchor_unresolved:spawn.create.dir:rust",
    )

    # 6. 输入不可比：SEED_PROBE 不同 ⇒ rc=2（判不了，不是证伪）。
    expect(
        "seed_probe_mismatch",
        _trace_text([(1, "Next(max)", 8, 0, dir_site_cs)]),
        _trace_text([(1, "Next(max)", 8, 0, dir_site_rs)], probe=(1, 2, 3, 4, 5, 6, 7, 9)),
        2,
    )

    # 7. 绿：split 配对（C# 方法级一条站点 ↔ Rust 两条语句站点，按 seq 合并）。
    expect(
        "green_split",
        _trace_text([(1, "Next(max)", 7, 0, "GameSrv.Word.WorldServer.RegenMonsters@WorldServer.MonGen.cs:815"),
                     (2, "Next(max)", 7, 0, "GameSrv.Word.WorldServer.RegenMonsters@WorldServer.MonGen.cs:815"),
                     (3, "Next(max)", 9, 0, "GameSrv.Word.WorldServer.RegenMonsters@WorldServer.MonGen.cs:815"),
                     (4, "Next(max)", 9, 0, "GameSrv.Word.WorldServer.RegenMonsters@WorldServer.MonGen.cs:815")]),
        _trace_text([(1, "Next(max)", 7, 0, "crates\\world-bevy\\src\\mongen.rs:899"),
                     (2, "Next(max)", 7, 0, "crates\\world-bevy\\src\\mongen.rs:900"),
                     (3, "Next(max)", 9, 0, "crates\\world-bevy\\src\\mongen.rs:899"),
                     (4, "Next(max)", 9, 0, "crates\\world-bevy\\src\\mongen.rs:900")]),
        0,
    )

    # 8. 绿：Next(0,m) 与 Next(m) 归一后等价（流等价，不是"计数接近"）。
    expect(
        "green_range_zero_normalization",
        _trace_text([(1, "Next(max)", 8, 3, dir_site_cs)]),
        _trace_text([(1, "Next(min,max)", (0 << 32) | 8, 3, dir_site_rs)]),
        0,
    )

    # 9. 绿：stream 模式，同一 SCHEDULE，值与描述符逐条一致。
    expect(
        "green_stream",
        _trace_text([(1, "Next(max)", 8, 3, dir_site_cs), (2, "Next(max)", 8, 5, dir_site_cs)],
                    schedule="s1"),
        _trace_text([(1, "Next(max)", 8, 3, dir_site_rs), (2, "Next(max)", 8, 5, dir_site_rs)],
                    schedule="s1"),
        0, mode="stream",
    )

    # 10. 红：stream 模式值不同（同 site/同描述符/同计数）⇒ value_mismatch。
    expect(
        "stream_value_mismatch",
        _trace_text([(1, "Next(max)", 8, 3, dir_site_cs), (2, "Next(max)", 8, 5, dir_site_cs)],
                    schedule="s1"),
        _trace_text([(1, "Next(max)", 8, 3, dir_site_rs), (2, "Next(max)", 8, 6, dir_site_rs)],
                    schedule="s1"),
        1, "stream_value_mismatch", mode="stream",
    )

    # 11. 输入不可比：stream 模式缺 SCHEDULE ⇒ rc=2。
    expect(
        "stream_without_schedule",
        _trace_text([(1, "Next(max)", 8, 3, dir_site_cs)]),
        _trace_text([(1, "Next(max)", 8, 3, dir_site_rs)]),
        2, mode="stream",
    )


    # 12. 红：twin 同集合、同总数、不同分布 ⇒ 必须是多重集比较，不能只比集合。
    expect(
        "twin_distribution_mismatch",
        _trace_text([(1, "Next(max)", 50, 0, "GameSrv.Npc.Merchant.Run@Merchant.cs:132"),
                     (2, "Next(max)", 50, 0, "GameSrv.Npc.Merchant.Run@Merchant.cs:132"),
                     (3, "Next(max)", 51, 0, "GameSrv.Npc.Merchant.Run@Merchant.cs:132")]),
        _trace_text([(1, "Next(max)", 50, 0, "crates/world-bevy/src/merchant.rs:1602"),
                     (2, "Next(max)", 51, 0, "crates/world-bevy/src/merchant.rs:1602"),
                     (3, "Next(max)", 51, 0, "crates/world-bevy/src/merchant.rs:1602")]),
        1, "count_delta",
    )

    # 13. 红：exact 配对前缀逐条一致、仅长度不同 ⇒ length_only（不是 descriptor_mismatch）。
    expect(
        "length_only",
        _trace_text([(1, "Next(max)", 8, 0, dir_site_cs), (2, "Next(max)", 8, 0, dir_site_cs),
                     (3, "Next(max)", 8, 0, dir_site_cs)]),
        _trace_text([(1, "Next(max)", 8, 0, dir_site_rs), (2, "Next(max)", 8, 0, dir_site_rs)]),
        1, "length_only",
    )

    # 14. 红：stream 模式两侧行数不同 ⇒ stream_count_delta。
    expect(
        "stream_count_delta",
        _trace_text([(1, "Next(max)", 8, 3, dir_site_cs), (2, "Next(max)", 8, 5, dir_site_cs)],
                    schedule="s1"),
        _trace_text([(1, "Next(max)", 8, 3, dir_site_rs)], schedule="s1"),
        1, "stream_count_delta", mode="stream",
    )


    # 15. 绿：ISOLATE_ATTACK 标记行与抽数行同 log ⇒ 跳过标记，不判 rc=2。
    expect(
        "marker_isolate_attack",
        _trace_text([(1, "Next(max)", 8, 3, dir_site_cs)])
        + "ISOLATE_ATTACK 123 isolate_sites=x" + chr(10),
        _trace_text([(1, "Next(max)", 8, 3, dir_site_rs)]),
        0,
    )


    # 16. 红：未知非 int 首行（不是已知标记）⇒ rc=2，不静默吞坏行。
    expect(
        "unknown_marker_line",
        _trace_text([(1, "Next(max)", 8, 0, dir_site_cs)]) + "BOGUS_MARKER x" + chr(10),
        _trace_text([(1, "Next(max)", 8, 0, dir_site_rs)]),
        2,
    )

    # 17. 绿：标记行用 tab 分隔 ⇒ 仍跳过，rc=0（不依赖尾随空格）。
    expect(
        "marker_isolate_tab",
        _trace_text([(1, "Next(max)", 8, 3, dir_site_cs)])
        + "ISOLATE_ATTACK" + chr(9) + "123" + chr(9) + "isolate_sites=x" + chr(10),
        _trace_text([(1, "Next(max)", 8, 3, dir_site_rs)]),
        0,
    )

    # 18. 绿：裸 token（无参数）的已知标记行同样跳过，rc=0。
    expect(
        "marker_isolate_bare",
        _trace_text([(1, "Next(max)", 8, 3, dir_site_cs)])
        + "ISOLATE_ATTACK" + chr(10),
        _trace_text([(1, "Next(max)", 8, 3, dir_site_rs)]),
        0,
    )

    # 19. 红（装置）：Rust 侧 dir 站点行号漂移 ⇒ anchor_unresolved，rc=2（不是 rc=1）。
    expect(
        "anchor_unresolved_rust_line_drift",
        _trace_text([(1, "Next(max)", 8, 3, dir_site_cs), (2, "Next(max)", 8, 5, dir_site_cs)]),
        _trace_text([(1, "Next(max)", 8, 3, "bins\\game-svr\\src\\mongen.rs:9999"),
                     (2, "Next(max)", 8, 5, "bins\\game-svr\\src\\mongen.rs:9999")]),
        2, "anchor_unresolved:spawn.create.dir:rust",
    )

    # 20. 红（装置）：C# 侧行号漂移同样要红（对称护锚，不只护 Rust）。
    expect(
        "anchor_unresolved_csharp_line_drift",
        _trace_text([(1, "Next(max)", 8, 3,
                      "GameSrv.Word.WorldServer.CreateMonster@WorldServer.MonGen.cs:9999")]),
        _trace_text([(1, "Next(max)", 8, 3, dir_site_rs)]),
        2, "anchor_unresolved:spawn.create.dir:csharp",
    )

    # 21. 绿：其余配对两侧都 0 行（对称缺失＝场景未触发）⇒ 不触发装置红；
    #     由用例 1（rc=0）覆盖，此处只留说明，不重复造用例。

    # 22. 绿（白名单）：mine.mine_count 在 EXPECTED_ABSENT 里 ⇒ Rust 有行、C# 0 行
    #     仍按产品缺失报 pair_absent，rc=1（不是装置红 rc=2）。
    expect(
        "expected_absent_allowlisted",
        _trace_text([(1, "Next(max)", 8, 3, dir_site_cs)]),
        _trace_text([(1, "Next(max)", 8, 3, dir_site_rs),
                     (2, "Next(max)", 200, 5, "crates/world-bevy/src/stone_mine.rs:289")]),
        1, "pair_absent:mine.mine_count",
    )

    w = out.write
    w("rng_crossside_align --selftest\n")
    failed = 0
    for name, ok, rc, want_rc, reasons, err in cases:
        status = "PASS" if ok else "FAIL"
        if not ok:
            failed += 1
        w("  %-4s %-42s rc=%d want=%d" % (status, name, rc, want_rc))
        if err:
            w("  err=%s" % err)
        elif verbose or not ok:
            w("  reasons=%s" % (reasons,))
        w("\n")
    w("res: %d/%d passed, %d failed\n" % (len(cases) - failed, len(cases), failed))
    return 0 if failed == 0 else 1


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------
def list_pairs(out=sys.stdout):
    w = out.write
    w("%-30s %-6s %-12s %s\n" % ("pid", "kind", "group", "evidence"))
    for p in build_pairs():
        w("%-30s %-6s %-12s %s\n" % (p.pid, p.kind, p.group, p.evidence))


def main(argv=None):
    ap = argparse.ArgumentParser(
        prog="rng_crossside_align.py",
        description="C#/Rust RNG trace 站点级对齐比较器（原型；不接生产流程）")
    ap.add_argument("--csharp", help="C# 侧 rng-stream.tsv")
    ap.add_argument("--rust", help="Rust 侧 rng-stream.tsv")
    ap.add_argument("--mode", choices=("structure", "stream"), default="structure",
                    help="structure=站点级结构对齐（本卡）；stream=公共注入序列逐条比")
    ap.add_argument("--json", action="store_true", help="输出 JSON 报告")
    ap.add_argument("--samples", type=int, default=5, help="文本输出每类样例数（默认 5）")
    ap.add_argument("--selftest", action="store_true", help="跑红/绿自测")
    ap.add_argument("--verbose", action="store_true", help="selftest 打印全部用例")
    ap.add_argument("--list-pairs", action="store_true", help="打印配对表")
    args = ap.parse_args(argv)

    if args.list_pairs:
        list_pairs()
        return 0
    if args.selftest:
        return selftest(verbose=args.verbose)
    if not args.csharp or not args.rust:
        ap.print_usage(sys.stderr)
        sys.stderr.write("需要 --csharp 与 --rust（或 --selftest / --list-pairs）\n")
        return 2
    try:
        cs = Trace(args.csharp)
        rs = Trace(args.rust)
        report = compare_traces(cs, rs, mode=args.mode)
    except InputError as exc:
        sys.stderr.write("INCOMPARABLE: %s\n" % exc)
        return 2
    if args.json:
        sys.stdout.write(json.dumps(report, ensure_ascii=False, indent=1) + "\n")
    else:
        render_text(report, samples=args.samples)
    return verdict_rc(report)


if __name__ == "__main__":
    sys.exit(main())
