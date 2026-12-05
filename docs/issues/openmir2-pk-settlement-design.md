# openmir2-pk-settlement-design — PK 结算与 PK 值衰减（设计件）

> 状态：**设计件**（只读 + 文档；不写产品代码、不跑编译）。
> 车道 S6 `pk-settlement-design`（作者 openmir2-1d；派工 opc-fb，2026-12-05）。
> 基线：`walgit/master` `fd476919f`（派单写 `ab459eaf2`；之后进了 `87b425ed9`、`fd476919f` 两笔 docs 合并，本车道按最新 master 切）。
> 依据：G1 缺口总表 `E:/OPC/docs/handoffs/server-gameplay-gaps-combat-20261205.md` §1 #3/#5（openmir2-f9）；
> 工作令 `E:/OPC/docs/handoffs/server-g13-impl-order-20261205.md` S6 节；总监裁定 2026-12-05（默认按意图读 + `MIR2_PK_SETTLEMENT=oracle` 复刻字面）。
> 行号口径：oracle `src/**` 是冻结面，行号在本头重核；Rust 侧按项目约定只写符号锚（高 churn 文件不写行号）。

## 0. 结论先行

1. **oracle 字面执行：`IncPkPoint(100)` 作用在【被杀者】身上**，同时被杀者收「你犯了谋杀罪!!!」、掉 500 武运、20% 概率武器被诅咒；击杀者只收「你被<被杀者>杀害了!!!」并掉 `Level*5` 武运。证据链见 §1.1——不是逐行读错，而是这块代码「写法假定的对象」与「实际调度送到的对象」互为镜像（杀宝宝 ⇒ 主人被 +100 PK 是决定性反证）。
2. 仓库其余所有 `PkPoint` 消费者都按「此人是凶手」解释（名字色、守卫打红名、红名死亡全爆背包，§1.1 (9)）。
3. **本仓裁定（§4.2）**：默认按**意图读**——罚击杀者；开关 `MIR2_PK_SETTLEMENT=oracle` 复刻字面行为，供对拍/对照。该偏差登记为已知偏差（§8）。
4. Rust 现状：死亡结算无 PK 块、`DecPkPoint` 未实现、`pk_point` 无生产写点 ⇒ 红名/黄名在生产上**既没有来源也洗不掉**（§3）。GM `@增加PK` 目前是纯文本桩，不写值（§3.2）。

## 1. ① oracle 事实（击杀者 / 被杀者各自的结算项）

### 1.1 调用链与对象绑定（关键事实）

死亡方发起（`this` = 死者）：

- `src/M2Server/Actor/BaseObject.Base.cs:321-343` `KillFunc` —— `Die()` 置 `Death` 后调用 `KillFunc()`。
- `src/M2Server/Actor/BaseObject.cs:2429-2444` `ExpHitter` —— 消息发给**击杀记账方**，参数是**死者** ActorId：

```csharp
private void KillFunc()
{
    if (ExpHitter != null)
    {
        int fightExp = ((AnimalObject)this).FightExp;
        if (ExpHitter.Master != null) //如果是角色下属杀死对象
            ExpHitter.Master.SendMsg(Messages.RM_PLAYERKILLMONSTER, this.ActorId, fightExp, 0, 0);
        if (ExpHitter.Race == ActorRace.Play)
            ExpHitter.SendMsg(Messages.RM_PLAYERKILLMONSTER, this.ActorId, fightExp, 0, 0);
    }
}
```

- `src/M2Server/Player/PlayObject.Message.cs:2110-2111` `KillTargetTrigger` —— 收件人（击杀方）处理该消息。
- `src/M2Server/Player/PlayObject.cs:1632-1634` `killObject` —— `ActorMgr.Get(actorId)` = **死者**。
- `src/M2Server/Player/PlayObject.cs:1702-1704` `targetObject` —— `(IPlayerActor)killObject` = **被杀者**。

罚则块原文（`this` = 击杀方，`targetObject` = 被杀者）：

```csharp
if (!IsGoodKilling(this))            // :1728  this = 击杀方，读击杀方的 PvpFlag
{
    targetObject.IncPkPoint(SystemShare.Config.KillHumanAddPKPoint);                 // :1730 被杀者 +100
    targetObject.SysMsg(MessageSettings.YouMurderedMsg, MsgColor.Red, MsgType.Hint); // :1731 被杀者收「你犯了谋杀罪」
    SysMsg(Format(MessageSettings.YouKilledByMsg, targetObject.ChrName), MsgColor.Red, MsgType.Hint); // :1732 击杀者收「你被<被杀者>杀害」
    targetObject.AddBodyLuck(-SystemShare.Config.KillHumanDecLuckPoint);             // :1733 被杀者 -500 武运
    if (PvpLevel() < 1)                                                              // :1734 击杀方等级门
    {
        if (M2Share.RandomNumber.Random(5) == 0)
            targetObject.MakeWeaponUnlock();                                         // :1738 被杀者武器被诅咒
    }
}
else
{
    targetObject.SysMsg(MessageSettings.YouprotectedByLawOfDefense, MsgColor.Green, MsgType.Hint); // :1744 被杀者收「受到正当规则保护」
}
```

- `src/M2Server/Player/PlayObject.cs:1730` `IncPkPoint` —— 字面作用对象 = 被杀者。
- `src/M2Server/Player/PlayObject.cs:1808` `AddBodyLuck` —— `AddBodyLuck(-(50 - (50 - WAbil.Level * 5)))` = 击杀者自身 `-Level*5` 武运（`this`，与方向无关）。

**为什么判「变量绑反」而不是逐行读错**（四条互证）：

1. 文案主语：`YouMurderedMsg = "你犯了谋杀罪!!!"` 的主语是凶手；`YouKilledByMsg = "你被{0}杀害了!!!"` 的主语是被杀者、`{0}` 是凶手。实际投递对象刚好相反（`src/Modules/SystemModule/MessageSettings.cs:262-264` `YouMurderedMsg`）。
2. 注释与分支按「`killObject` = 击杀方」写：`src/M2Server/Player/PlayObject.cs:1690` 的 `//允许NPC杀死人物` 挂在 `killObject.Race == Play || NPC`；`src/M2Server/Player/PlayObject.cs:1694-1698` `Master` 把「有玩家主人的宠物」换成主人。
3. 决定性反证：按字面执行，玩家 A 杀掉玩家 B 的宝宝（死者的 `Master` = B，`boPK` 置真）⇒ `targetObject = B` ⇒ **B 被 +100 PK、收「你犯了谋杀罪」、武器被诅咒**；A 收「你被 B 杀害了」。杀宠物陷害主人，不可能是设计意图。
4. 系统语义互证：`src/M2Server/Player/PlayObject.cs:3575-3582` `GetNameColor`（`PvpLevel>=2` → `PKLevel2NameColor`=249、=1 → `PKLevel1NameColor`=251，部署 `Server.conf:744-745`）；`src/M2Server/Monster/Monsters/GuardUnit.cs:115` `PvpLevel`（守卫打 `PvpLevel>=2`）；`src/M2Server/Player/PlayObject.cs:3544` `DieRedScatterBagAll`（`PvpLevel>=2` 死亡全爆背包）。三处都要求「PkPoint 高的是凶手」。

### 1.2 结算项逐项（两臂对象）

| 结算项 | oracle 字面（§1.1） | 默认臂（意图读，§4.2） | 部署值 / 缺省 | oracle 锚 |
| --- | --- | --- | --- | --- |
| PK 值 | **被杀者** `PkPoint += 100` | **击杀者** `+= 100` | `KillHumanAddPKPoint=100`（缺省 100） | `src/M2Server/Player/PlayObject.cs:1730` `IncPkPoint` |
| 红字「你犯了谋杀罪!!!」 | 投给**被杀者**（红） | 投给**击杀者**（红） | `String.conf:248` | `src/M2Server/Player/PlayObject.cs:1731` `YouMurderedMsg` |
| 红字「你被{0}杀害了!!!」 | 投给**击杀者**，`{0}` = 被杀者名 | 投给**被杀者**，`{0}` = 击杀者名 | `String.conf:249` | `src/M2Server/Player/PlayObject.cs:1732` `YouKilledByMsg` |
| 武运 | 被杀者 `AddBodyLuck(-500)` | 击杀者 `AddBodyLuck(-500)` | `KillHumanDecLuckPoint=500`（缺省 500；`BODYLUCKUNIT=5000` ⇒ 0.1 级） | `src/M2Server/Player/PlayObject.cs:1733` `AddBodyLuck` |
| 武器诅咒 | 被杀者武器，`Random(5)==0` | 击杀者武器，同门同抽 | `Desc[3]>0 ⇒ -1`，否则 `Desc[4]<10 ⇒ +1` | `src/M2Server/Player/PlayObject.cs:1738` `MakeWeaponUnlock` |
| 击杀者武运尾 | 击杀者 `-Level*5`（与臂无关） | 同 | — | `src/M2Server/Player/PlayObject.cs:1808` `AddBodyLuck` |
| 名字色重发 | 被 `IncPkPoint` 的那名玩家跨档 | 击杀者跨档 | `IncPkPoint` 内 `RefNameColor` | `src/M2Server/Player/PlayObject.cs:4366-4377` `IncPkPoint` |
| 脚本钩子 | `@PlayKillMob`（击杀者）、`@KILLFUNC`（怪杀玩家） | 同（入口不在本卡范围） | — | `src/M2Server/Player/PlayObject.cs:1632-1640` `KillTargetTrigger` |

> `MakeWeaponUnlock`（`src/M2Server/Player/PlayObject.cs:1601-1631` `MakeWeaponUnlock`）本身**不抽数**：`Desc[3] > 0` 时 `Desc[3]--`，否则 `Desc[4] < 10` 时 `Desc[4]++`；两支都发红字 `TheWeaponIsCursed`，`Desc[3]==0 && Desc[4]>=10` 时静默。之后 `RecalcAbilitys()` + `RM_ABILITY` + `RM_SUBABILITY`。

### 1.3 门的全集（`KillTargetTrigger`）

| 门 | oracle 原文 | 默认臂处理 |
| --- | --- | --- |
| `VentureServer` | `!SystemShare.Config.VentureServer`（`:1686`） | 部署 `VentureServer=FALSE`；Rust 未建模该键（与 U4 同口径），卡面登记 |
| 战斗图 | `!Envir.Flag.FightZone && !Envir.Flag.Fight3Zone`（`:1686`） | 照抄；Rust 已有 `MapInfo` 的 FIGHT/FIGHT3 灌入 |
| PK 等级 | `PvpLevel() < 2`（`:1688`，`this` = 击杀方） | 击杀者 `pvp_level < 2`（与字面同一对象） |
| 死者类型 | `killObject.Race == Play || NPC`（`:1690`）；主条件 `killObject.Race == Play`（`:1701`） | 被杀者 `Race == PLAY` |
| 宠物归主人 | `killObject.Master != null && killObject.Master.Race == Play`（`:1694-1698`，字面重绑**死者**的主人） | 击杀者侧的主从归属已由 `KillFunc` 完成（消息发给 `ExpHitter.Master`）；**默认臂不再重绑死者**（否则就是杀宝宝陷害主人） |
| 行会战 | `MyGuild != null && targetObject.MyGuild != null ? GetGuildRelation(this, targetObject) == 2 : (城堡战 || InGuildWarArea)`（`:1705-1719`） | 照抄 `GetGuildRelation`（互宣战 = 2；安全区 = 0；`src/M2Server/Player/PlayObject.Base.cs:3529-3559` `GetGuildRelation`） |
| 杀人赢等级/经验 | `IsKillHumanWinLevel || IsKillHumanWinExp || 地图 boPKWINLEVEL/boPKWINEXP ⇒ PvpDie(targetObject)`（`:1722-1724`） | **不可达**（U5：缺省 false、部署无键、地图无 PKWIN/PKLOST）；不为它加生产路径 |
| 正当防卫 | `!IsGoodKilling(this)`（`:1728`），`IsGoodKilling` = `cert.PvpFlag`（`src/M2Server/Player/PlayObject.cs:5394-5397` `IsGoodKilling`） | 读**击杀者**的 `PvpFlag`（与字面同一对象） |
| 被杀者装备惩罚 | `PkDieLostExp / PkDieLostLevel`（`:1745-1770`） | **不可达**（U6：两个属性无写点，恒 0）；不实现 |
| 掉落（邻接，不属 PK 值） | `:1779-1809`：`!FightZone && !Fight3Zone && killObject.Race==Play` ⇒ `DropUseItems` / `ScatterBagItems` / `ScatterGolds` + `AddBodyLuck(-Level*5)` | Rust 死亡结算已实现两段 `drop_use_items`（§3.1）；本卡只补 PK 值与尾段武运 |

### 1.4 RNG

- 罚则块内**唯一**抽数是 `M2Share.RandomNumber.Random(5)`，门 = `PvpLevel() < 1`（`src/M2Server/Player/PlayObject.cs:1736` `Random`）。
- `MakeWeaponUnlock` 不抽数；`AddBodyLuck` 不抽数。
- **两臂抽数相同**（门都在击杀者上，只有「诅咒落在谁身上」不同）⇒ 开关不得改变 RNG 流；这一点要写成用例（§5.4）。

### 1.5 文案原文（缺省与部署一致）

```
TheWeaponIsCursed = "您的武器被诅咒了。";      (MessageSettings.cs:213；String.conf:185 部署为「你的武器被诅咒了!!!」)
YouMurderedMsg = "你犯了谋杀罪!!!";           (MessageSettings.cs:262；String.conf:248)
YouKilledByMsg = "你被{0}杀害了!!!";          (MessageSettings.cs:263；String.conf:249 部署为 "你被%s杀害了!!!"，占位符语义见 D-22)
YouprotectedByLawOfDefense = "[你受到正当规则保护。]"; (MessageSettings.cs:264；String.conf:250)
```

> 注意：部署 `String.conf` 用 Delphi `%s`，oracle C# 的 `Format` 只认 `{0}` ⇒ 击杀者/被杀者看到的是字面 `%s`（D-22 的已知偏差，与本卡无关，照现网行为）。

### 1.6 `PvpDie` 副本（同构、不可达）

- `src/M2Server/Player/PlayObject.Base.cs:1212-1337` `PvpDie` —— 同一个反向绑定：`playObject.IncPkPoint(...)` / `playObject.SysMsg(YouMurderedMsg)` / `SysMsg(YouKilledByMsg, LastHiter.ChrName)` / `playObject.AddBodyLuck(...)` / `playObject.MakeWeaponUnlock()`。
- 可达性：`PvpDie` 唯一调用点是 `:1724`，门 `IsKillHumanWinLevel || IsKillHumanWinExp || 地图 PKWIN/PKLOST`；缺省 false、部署 `Server.conf` 无这两个键、`MapInfo.txt` 抽查无 PKWIN/PKLOST（U5）。
- **裁定**：同样按意图读；**不为它加生产路径**（§4.2）。

## 2. ② `DecPkPoint` 与周期、跨档名字色

### 2.1 周期

`src/M2Server/Player/PlayObject.Message.cs:249-255` `DecPkPoint`（在 `PlayObject.Run()` 内）：

```csharp
if ((HUtil32.GetTickCount() - DecPkPointTick) > SystemShare.Config.DecPkPointTime)// 减少PK值
{
    DecPkPointTick = HUtil32.GetTickCount();
    if (PkPoint > 0)
        DecPkPoint(SystemShare.Config.DecPkPointCount);
}
```

- 部署：`DecPkPointTime=60000`、`DecPkPointCount=1`（`Server.conf:416-417`）；缺省 `DecPkPointTime=120000`、`DecPkPointCount=1`（`src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1393-1397` `DecPkPointTime`）。
- 计时器初值：登录/初始化 `DecPkPointTick = GetTickCount()`（`src/M2Server/Player/PlayObject.cs:1010` `DecPkPointTick`）。
- 语义：`>` 不是 `>=`；到点后**重设**为当前时刻（不是 `+=`）⇒ 周期按实际处理时刻漂移；`PkPoint > 0` 才递减。
- 推算：一次 PK = 100 点 ⇒ 100 分钟（1h40m）从黄名回到 0；红名（200）需 200 分钟。

### 2.2 `DecPkPoint` 本体

`src/M2Server/Player/PlayObject.cs:4379-4391` `DecPkPoint`：

```csharp
private void DecPkPoint(int nPoint)
{
    byte pvpLevel = PvpLevel();
    PkPoint -= nPoint;
    if (PkPoint < 0) PkPoint = 0;
    if ((PvpLevel() != pvpLevel) && (pvpLevel > 0) && (pvpLevel <= 2))
        RefNameColor();
}
```

- 钳到 0；**只有旧等级在 1..=2 且跨档**才重发名字色（0→0、2→1→… 都按此）。
- `IncPkPoint` 的对称规则：新等级 `<= 2` 且跨档才重发（`src/M2Server/Player/PlayObject.cs:4366-4377` `IncPkPoint`）。

### 2.3 跨档名字色

- `PvpLevel()` = `(byte)(PkPoint / 100)`（`src/M2Server/Player/PlayObject.cs:4352-4355` `PvpLevel`）。
- `RefNameColor()` 发 `RM_CHANGENAMECOLOR`；观察者用 `GetChrColor` 重算，自己用 `GetNameColor`（`PvpLevel==1 ⇒ PKLevel1NameColor=251`，`>=2 ⇒ PKLevel2NameColor=249`，`0 ⇒ NameColor=255`）（`src/M2Server/Player/PlayObject.cs:3575-3582` `GetNameColor`；`src/M2Server/Player/PlayObject.cs:3585-3657` `GetChrColor`）。
- 已有的对拍设计件 `mir2-rs/tests/parity/m3/design-castle-war-area-20261021.md` §5.2 已记录：`GetChrColor` **不用** `PKLevel1/2NameColor`（红名色只在自己名色/`GetNameColor` 支出现）；本卡不改变该结论，只要求跨档时**发出 656 重算帧**（与 oracle 的 `RefNameColor` 同相位）。

### 2.4 现网值

- `KillHumanAddPKPoint=100`、`KillHumanDecLuckPoint=500`、`DecPkPointTime=60000`、`DecPkPointCount=1`（`/e/MirServer/M2GameSvr/Server.conf:416-420`）。
- `PKFlagNameColor=47`、`PKLevel1NameColor=251`、`PKLevel2NameColor=249`（`Server.conf:740-745`）。

## 3. ③ Rust 现状

### 3.1 死亡结算

- `mir2-rs/crates/world-bevy/src/world.rs` 的 `settle_deaths_impl`：有 `Death/DeathTick` 置位、经验（`gain_exp_impl`，按 `ExpHitter`）、两段 `drop_use_items_on_death_impl`、退组、`ZilKinZombi`、奴隶自投递；**没有 PK 块、没有两条红字、没有武器诅咒、没有武运尾段、没有 `PkDieLost*`**。
- 注释已逐点对齐 oracle：`KillFunc` 的 `ExpHitter.Master` / `ExpHitter.Race == Play` 两支、第二段 `DropUseItems` 的 `KillTargetTrigger` 尾（`:1787-1798`）都写在结算函数里——PK 块正好接在同一处。
- `mir2-rs/crates/world-bevy/src/death_drop.rs` 的 `settle_deaths_pvp_calls_drop_use_items_twice` 等已有两段掉落的用例；`pvp_level` 用于红名全爆（`death_drop.rs` 的 `pvp` 门）。
- **PK 结算的入口是 `exp_hitter`**（`settle_deaths_impl` 读 `e.exp_hitter`）。**2026-12-05 命令级探针已核实：物理 PvP 击杀后受害玩家的 `last_hiter` / `exp_hitter` 仍为 `None`**（`attack_once` 的 `hit=true / damage=20 / killed=true`；死亡 5 元组第 4 位 `None`；探针与输出留档 `E:/UserTemp/s6-pk-evidence/`）。根因：`attack_once_impl` 的 `set_last_hiter` 只在 `target.race > ACTOR_RACE_PLAY` 块内；`RM_REFMESSAGE` 自投 `RM_STRUCK` 只在 `race != ACTOR_RACE_PLAY` 时发生。oracle 由受害者在自己的 `RM_STRUCK`（`SendRefMsg` 含自己）里 `SetLastHiter`（`src/M2Server/Player/PlayObject.Message.cs:1562-1574` `SetLastHiter`）。同根邻接：`deliver_mag_struck` 的 `set_last_hiter` 也只对怪物；中毒路对玩家会登记。⇒ PK 块在受击登记链修复前不会在生产触发（独立写集，另裁）。

### 3.2 PK 值 / `PvpFlag`

- `mir2-rs/crates/world-bevy/src/components.rs` 的 `PvpState`：`dear_human` / `pk_point` / `pvp_flag` / `pvp_name_color_tick` / `die_in_fight3_zone`。
- `pk_point` 的**生产写点：没有**。全部非测试出现是读（`combat` 的攻击模式门、`monai` 守卫、`castle` 名字色、`death_drop` 红名全爆、回城点）与存档装载；测试夹具除外。
- `gmcmd.rs` 的 `inc_pk_point`（`@增加PK`）接收 `&GmWorld`（不可变）且只 `noted(...)` 文本，**不写值**；`pk_point`（`@查看PK`）复刻 oracle 的怪门（给了名字就恒红字）。
- 脚本 `CHANGEPKPOINT`：`crates/script/src/engine/actions.rs` 会调 `set_pk_point`，但 `crates/script/src/engine/mod.rs` 的 `ScriptPlayer::set_pk_point` 是**默认空体**；生产宿主 `NpcPlayer` 未覆写（G3 已登记，车道 S4 在接）。
- `PvpFlag`：`World::set_pk_flag` 实现 oracle `SetPkFlag`；本次读到的生产调用点在魔法/中毒路——`cast_mab_mabe_spell`、`deliver_mag_struck`、`slave.rs` 的 RM_POISON 等价路径；过期 `World::check_pk_status` + 宿主 `drain_pk_flag_downlink` 发 656（T-78）。物理主击的灰名挂接不在本卡范围，未重核。

### 3.3 名字色

- `mir2-rs/bins/game-svr/src/castle.rs` 的 `query_user_name_color` 把 `World::pvp_level(target.pk_point)` 喂给 `mir2_world_bevy::castle::get_chr_color`；`World::pvp_level` = `u8::try_from(pk_point / 100).unwrap_or(0)`。
- **Rust 未解析 `PKLevel1NameColor` / `PKLevel2NameColor`**（全仓无符号）；`get_chr_color` 的 `target_pvp_level >= 2` 直接跳过 PK 块（与 `design-castle-war-area` §5.2 一致）。跨档名字色的「自己名色」映射若要在 Rust 可见，需随本卡一起接（见 §4.3）。
- `slave::get_chr_color` 是 NPC/奴隶/驯兽的名字色兜底；玩家观察者走 `castle::get_chr_color`。

### 3.4 配置

- 已解析：`pk_flag_time`（`bins/game-svr/src/config.rs` 的 `pk_flag_time`，缺省 60_000）。
- **未解析**：`DecPkPointTime`、`DecPkPointCount`、`KillHumanAddPKPoint`、`KillHumanDecLuckPoint`（全仓无符号）；`VentureServer` 未建模（U4）。
- 部署值见 §2.4；缺省值见 §2.1 与 `GameSvrConf.cs`。

### 3.5 存档

- `mir2-rs/crates/storage/src/playerdata.rs` 的 `pk_point` 已序列化/反序列化（`bins/db-srv/src/playdata.rs` 绑定同名列）。
- ⇒ 一旦结算写入，存档自动带上；反过来，现在存档里的 `pk_point` 只能来自外部工具/GM（若未来接上）。

### 3.6 净结论

- 生产上**没有任何路径能把 `pk_point` 从 0 抬起来**（脚本 setter 空、GM 桩不写、结算没有），也没有任何路径把它降下去（`DecPkPoint` 未实现）⇒ 红名/黄名既不产生也不消退。
- `PvpFlag`（灰名）已能产生与过期；它与 `PkPoint` 是两条独立机制，本卡不合并。

## 4. ④ 需要总监裁定的清单

### 4.1 四个选项与线缆/玩家可见后果（派单要求先列全，不代定）

| 选项 | 做法 | 线缆后果 | 玩家可见后果 | 备注 |
| --- | --- | --- | --- | --- |
| A. 照搬（BUG-REPLICA） | 字面实现 §1.1 | 与 oracle 逐帧一致（656 的对象、两条 11004 的对象都指向被杀者） | 被杀者变黄/红、被卫士打、被杀者武器被诅咒；杀宝宝陷害主人；PK 玩法整条不可用 | 对拍最省事，但线上不可接受 |
| B. 按意图读 | 罚击杀者 | `IncPkPoint` 的对象、两条 11004 的收件人与 oracle 字面**相反** | 正常 PK：凶手变黄/红、凶手武器被诅咒、受害者收「你被 X 杀害了」 | 与原版「设计意图」一致；与 oracle 二进制不一致 |
| C. 默认照搬 + 开关启用意图读 | 默认 A，`MIR2_PK_SETTLEMENT=intent` 切 B | 默认与 oracle 一致；开开关后对象相反 | 默认线上仍是「受害者涨 PK」 | 开关默认值把不可用行为放到生产 |
| D. 默认意图读 + 开关复刻字面 | 默认 B，`MIR2_PK_SETTLEMENT=oracle` 切 A | 默认与 oracle 字面不同（登记偏差）；对拍窗口可开 oracle 臂逐帧对齐 | 默认正常 PK；对拍时可用 oracle 臂复现原版 | **总监 2026-12-05 裁定**；沿用 `MIR2_NAME_TEMPLATE_FORMAT` 先例 |

### 4.2 总监裁定（2026-12-05，opc-fb）

- **默认方向 = 按意图读（击杀者涨 PK）**，BUG-REPLICA 不照搬字面行为。具体：`IncPkPoint(KillHumanAddPKPoint)`、`AddBodyLuck(-KillHumanDecLuckPoint)`、`Random(5)==0 ⇒ MakeWeaponUnlock()`、两条红字（`YouMurderedMsg` 给击杀者、`YouKilledByMsg` 给被杀者）**都作用/投递给意图对象**；`IsGoodKilling(this)` 的门保持在击杀者上；`:1808` 击杀者 `-Level*5` 运保持原样。
- **开关**：`MIR2_PK_SETTLEMENT=oracle` 复刻**字面**行为（默认不设 = 意图读）；取值判定沿用名字模板卡先例：恰等于 `oracle`（大小写敏感、不 trim），其余值 = 默认。
- **`PvpDie`**：同样按意图读；不可达结论照写；不为它加生产路径。
- **登记**：卡面必须登记为已知偏差（§8），写清 oracle 字面后果、本仓默认、开关名与两臂线缆差异。
- **判据与牙**：两臂各钉一组（默认臂：击杀者 +PK/红字对象正确；oracle 臂：被杀者 +PK、两边文案互换）。

### 4.3 仍待总监确认的实现细节（本卡不替总监定）

1. **`VentureServer` 是否建模**：部署 `VentureServer=FALSE`，Rust 未建模（U4 同口径）。建议：不建模，卡面登记「部署为 FALSE ⇒ 该门恒真」；若总监要求可复制配置键。
2. **`PKLevel1/2NameColor` 是否随卡接**：Rust 未解析这两个键；默认臂下击杀者跨档后，「自己名色」若要走 251/249，需要新增配置解析。建议：本卡接（否则 PK 值变了名字不红，玩家感知不到）；若总监认为属于名字色卡的范围，则本卡只发 656、颜色映射另开卡。
3. **`@增加PK` GM 桩是否随卡接真写**：现为纯文本桩。建议：不随本卡接（GM 面另卡），避免写集扩散；卡面登记。
4. **脚本 `CHANGEPKPOINT` 依赖 S4 车道（`set_pk_point` 覆写）**：本卡不碰 `crates/script`；卡面登记依赖。
5. **开关的读点**：建议由宿主启动时读一次、经 config 传入世界（纯函数消费，测试不读环境），与 `MIR2_NAME_TEMPLATE_FORMAT` 的形态一致；具体落点由实现卡定。
6. **`PvpLevel` 的 >255 边界**：oracle `(byte)(PkPoint/100)` 是截断；Rust `u8::try_from(...).unwrap_or(0)` 在 `>=25600` 时回 0。现网不可达（256 杀），本卡不修，登记边界即可。
7. **物理 PvP 的 `exp_hitter` 登记前置**：**已核实为缺**（2026-12-05 探针，见 §3.1）。请总监裁：先修受击登记链再上 PK，或 PK 先落（生产不触发、夹具人工种 `exp_hitter` 做判据）。

## 5. ⑤ 判据草案与牙

> 本节是实现卡（另开）的判据草案；S6 不写产品代码、不跑编译。所有期望值必须能回溯到 §1/§2 的 oracle 锚。

### 5.1 默认臂（`MIR2_PK_SETTLEMENT` 未设）

1. **击杀者 +PK、被杀者不变**：K 白名（`pvp_level=0`）在非战斗图杀死 V 白名 ⇒ `K.pk_point == 100`、`V.pk_point == 0`；`K` 收 11004「你犯了谋杀罪!!!」（红）、`V` 收 11004「你被 K 杀害了!!!」（红）。
2. **武运与武器**：`K.body_luck` 先 `-500` 再 `-Level*5`（钳位按 `BODYLUCKUNIT=5000`、±5 级）；`K` 的武器 `Desc[3]==0 ⇒ Desc[4]+=1`（`Desc[3]>0 ⇒ Desc[3]-=1`），并发 `TheWeaponIsCursed` 红字 + `RM_ABILITY`/`RM_SUBABILITY`。
3. **门**：FightZone/Fight3Zone 图 ⇒ 无 PK/无红字/无诅咒；击杀者 `pvp_level>=2` ⇒ 无 PK 块；互宣战行会（`GetGuildRelation==2`）⇒ 无 PK；击杀者 `PvpFlag=true` ⇒ 无罚则，`V` 收「你受到正当规则保护」绿字。
4. **杀宠物**：K 杀死玩家 P 的宝宝 ⇒ `K.pk_point` 与 `P.pk_point` 均不变、无红字（意图读；与 oracle 字面相反，见 §5.2）。
5. **RNG 账本**：击杀者 `pvp_level<1` ⇒ 恰 1 次 `Random(5)`；`pvp_level>=1` ⇒ 0 次。两臂抽数相同。
6. **衰减**：`pk_point=100`、`DecPkPointTime=60000` ⇒ 60000ms 内不减、>60000ms 减 1；钳 0；跨档（1→0）发 656；旧等级 0 不减也不发包。
7. **名字色**：跨档（0→1、1→2、2→1、1→0）发 656；2→3 不发（`IncPkPoint` 只在新等级 `<=2` 时发）。

### 5.2 oracle 臂（`MIR2_PK_SETTLEMENT=oracle`）

1. **字面对照**：K 杀死 V ⇒ `V.pk_point == 100`、`K.pk_point == 0`；`V` 收「你犯了谋杀罪」、`K` 收「你被 V 杀害了」；`V` 掉 500 武运、`V` 武器被诅咒；`K` 掉 `Level*5` 武运。
2. **杀宝宝陷害主人**：K 杀死 P 的宝宝 ⇒ `P.pk_point == 100`、`P` 收「你犯了谋杀罪」、`P` 武器被诅咒；`K` 收「你被 P 杀害了」。——这条是 oracle 字面的荒谬后果，必须能复现，才能证明开关两臂真的分叉。
3. **门照字面**：其余门（Fight 图、`PvpLevel<2`、行会战、`IsGoodKilling`）保持与默认臂相同的判定对象（击杀者/`this`），只有罚则对象按字面。

### 5.3 负例与边界

- 击杀者 `PvpLevel>=2`：不 `IncPkPoint`、不抽 `Random(5)`、不诅咒。
- `Desc[3]==0 && Desc[4]>=10`：`MakeWeaponUnlock` 两支都不进 ⇒ **零 SysMsg**（与祝福油的既有夹具同口径）。
- 衰减 `PkPoint==0`：不调 `DecPkPoint`（`PkPoint > 0` 门）。
- 衰减 `>` 边界：恰好 60000ms 不减，60001ms 减。

### 5.4 牙（每块至少一颗可达变异，把实现改坏 ⇒ 对应用例红）

| # | 变异 | 期望红 |
| --- | --- | --- |
| T1 | 默认臂把 `kill_trigger.inc_pk_point` 改回 `victim.inc_pk_point` | 5.1-1 |
| T2 | 默认臂对调两条红字收件人 | 5.1-1 |
| T3 | 默认臂把 `-KillHumanDecLuckPoint` 改到 victim | 5.1-2 |
| T4 | 默认臂把 `MakeWeaponUnlock` 改到 victim（或删 `PvpLevel<1` 门） | 5.1-2 / 5.1-5 |
| T5 | 默认臂删掉「杀宠物不罚主人」的门（按字面重绑死者） | 5.1-4 |
| T6 | oracle 臂把 victim 改回 killer | 5.2-1 |
| T7 | oracle 臂删掉死者主人重绑 | 5.2-2 |
| T8 | 衰减去掉 `PkPoint < 0 ⇒ 0` 钳位 | 5.1-6 |
| T9 | 衰减把 `>` 改 `>=` | 5.3 边界 |
| T10 | `IncPkPoint` 无条件 `RefNameColor`（不看新等级<=2） | 5.1-7 |
| T11 | 开关解析：把 `oracle` 判成默认（或反过来） | 5.1/5.2 各一组 |
| T12 | 开关臂改变 RNG 抽数（如在 victim 侧加抽） | 5.1-5 |

## 6. ⑥ 玩家可见变化清单

### 6.1 默认臂（生产默认）

- **击杀者**：PK 值 +100（一次击杀即黄名；两次红名）；收红字「你犯了谋杀罪!!!」；武运 -500（约 0.1 级，10 次击杀掉 1 级，钳 ±5）；白名时 20% 武器被诅咒（`Desc[3]` 减幸运 / `Desc[4]` 加诅咒，满 10 静默）；每次 PK 另按 `Level*5` 掉武运。
- **被杀者**：收红字「你被<击杀者>杀害了!!!」；PK 值、武运、武器不变。
- **旁观者**：击杀者跨档时收到 656 名字色重算（黄 251 / 红 249，前提是 §4.3-2 接上）。
- **衰减**：每 60s PK 值 -1；一次击杀需 100 分钟洗白；跨档时 656 重算。
- **杀宠物**：无 PK 结算（击杀者与主人都不会涨 PK）。

### 6.2 oracle 臂（仅对拍/对照）

- **被杀者**：PK 值 +100、收「你犯了谋杀罪」、武运 -500、20% 武器被诅咒；变黄/红后被卫士攻击、死亡全爆背包。
- **击杀者**：收「你被<被杀者>杀害了」；武运 -Level*5。
- **杀宠物**：主人被 +100 PK、收「你犯了谋杀罪」、武器被诅咒。

### 6.3 线缆差异

- 两臂发出的**帧类型集合相同**（11004 红/绿字、`RM_ABILITY`/`RM_SUBABILITY`、656 名字色）；差异只在**收件人与被改对象**。
- 默认臂与 oracle 字面**不是逐帧一致**（登记偏差）；对拍窗口开 `MIR2_PK_SETTLEMENT=oracle` 才能逐帧对齐。

## 7. ⑦ 工作量与切分

建议实现卡（另开，S6 不写代码）拆 4 个提交：

1. **配置与开关**：解析 `DecPkPointTime`/`DecPkPointCount`/`KillHumanAddPKPoint`/`KillHumanDecLuckPoint`（缺省 120000/1/100/500）；`PkSettlementMode`（默认 `Intent`，`oracle` 切 `OracleLiteral`）；宿主启动读一次、传世界；纯函数消费。
2. **死亡结算 PK 块**：在 `settle_deaths_impl` 的 exp/掉落同点接 `KillTargetTrigger` 等价块（门 + 两臂罚则 + 尾段 `-Level*5` + 名字色 656）；`MakeWeaponUnlock` 复用 `wepmake_luck` 的 Desc 迁移与宿主帧序（不新增 RNG）。
3. **`DecPkPoint` 周期**：`World` 侧按 `SimState.clock_ms` 每 60000ms 减 1（`>` 门、重设 tick、钳 0）；登录初始化 tick；跨档 656。
4. **判据与牙**：§5 的两臂用例 + T1–T12 变异。

工作量估计：**中**（一个宿主/世界卡，约 3–4 个提交；R 级窗口证据：1 次真机 PK 观察 656 + 红字 + 武器 Desc 变化）。风险点：`settle_deaths_impl` 与 `card/attack-battle-state` 的死亡/掉落改动可能同文件（对齐时按总监通知处理）；`MakeWeaponUnlock` 的 `RecalcAbilitys` 帧链与 657 族（G1 #13）相交，需按既有 oil 路径的帧序复用。另：物理 PvP 的 `exp_hitter` 登记若缺，PK 块不会触发（§3.1 / §4.3-7）。

## 8. 已知偏差登记（deviation from oracle literal）

### 8.1 登记行

| 项 | 内容 |
| --- | --- |
| 偏差 id | `PK-SETTLEMENT-INTENT`（实现卡落地时用 `python -I tools/whitelist/next_t.py --card <卡 id>` 取正式 T 号，本卡不手写） |
| 偏离面 | oracle 字面：`PlayObject.cs:1730-1738` 把 PK 值/武运/武器诅咒/谋杀红字落在**被杀者**；本仓默认落在**击杀者** |
| 开关 | `MIR2_PK_SETTLEMENT=oracle` 复刻字面；默认不设 = 意图读 |
| 可达性 | 默认臂：生产可达（部署 `VentureServer=FALSE`、非战斗图、双方白名）；oracle 臂：仅开关显式启用 |
| 玩家可见差异 | 默认臂：凶手变黄/红、受害者不被罚；oracle 臂：受害者变黄/红、被卫士打、杀宝宝陷害主人 |

### 8.2 理由

字面行为让 PK 值语义反转、PK 玩法整条不可用；oracle 自身注释/文案/副本 `PvpDie` 都按击杀者写，判为变量绑反。

### 8.3 实现卡落地时的动作

- 用 `next_t.py --card <实现卡 id>` 取号，在 `mir2-rs/tests/parity/whitelist.md` 追加一行（带日期、开关名、两臂差异）；不删行、不改既有判据。
- 若 §4.3-2 未接（`PKLevel1/2NameColor` 不解析），同卡再登记「默认臂跨档后自己名色不变化」的玩家可见差异。

## 9. 未做清单与边界

- 不写产品代码、不跑编译、不改 `mir2-rs/**`。
- 不做 `PvpDie` 的生产路径（U5 不可达）。
- 不做 `PkDieLostExp/PkDieLostLevel`（U6 恒 0）。
- 不做 `VentureServer` 建模（部署 FALSE）。
- 不接 GM `@增加PK` 真写、不接脚本 `CHANGEPOKPOINT` 生产宿主（S4 车道）。
- 不改 `PvpFlag`（灰名）机制；只在其上补 `PkPoint`。
- 不做 `PvpLevel > 255` 的边界修正（现网不可达）。
- 不修「玩家受击自收支 / 命中者登记」链（物理与直接魔法都缺；独立写集，等总监另裁）。

## 10. 交付与门禁记录

- 分支：`card/pk-settlement-design`，worktree `.worktrees/pk-settlement-design`。
- 起点：`walgit/master` `fd476919f`（派单写 `ab459eaf2`；fetch 后已前进两笔 docs 合并）。
- 文档门（head 上跑，rc 见下）：

```
python -I -B tools/hygiene/docs_anchor_gate.py --prose --base fd476919f --paths docs/issues/openmir2-pk-settlement-design.md
```

- 第 7 条探针（2026-12-05）：`E:/UserTemp/s6-pk-evidence/`，结论 = 物理 PvP 不写 `exp_hitter`（见 §3.1）。
- 结果：首跑 **RED**——`PvpDie` 锚沿用了工作令给的 `:1231-1268`，实际函数从 `:1212` 起（`PROSE_ANCHOR_SYMBOL_MISSING`）；订正为 `:1212-1337` 后复跑 **GREEN**：
  `检查 35 / 悬空 0 / 越界 0 / 符号缺失 0 / 高churn 0`，rc=0。
