//! 宝宝 / 下属（slave）**召唤、召回与生命周期** —— 1:1 复刻 C# `BaseObject.MakeSlave` 一族 +
//! `MagicManager.MagMakeSlave` / `MagMakeSinSuSlave` / `MagMakeAngelSlave` 的**选型与门** +
//! `CheckRoyalty` / 死亡清表 / 主人死幽灵 / 诱惑受奴尾 / `GetChrColor`。
//!
//! 交付卡：`openmir2-m3-pet-slave-summon`（M3⑨-实现 2）+ `openmir2-m3-pet-slave-lifecycle`（⑨-3）。
//! 盘点依据：`mir2-rs/tests/parity/m3/M3⑨英雄宠物现状盘点报告-20261013.md` §1.B/§1.D/§1.F。
//!
//! ## 本模块负责 / 不负责
//!
//! - **负责**：召唤的**纯判定层**——技能选型（`SkeletonArray`/`DragonArray`/`Angel`）、
//!   `SlaveList.Count < nMaxMob` 门、`CheckServerMakeSlave` 的 `RM_10401` 门、`MakeSlave` 的
//!   **落库尾**（主人/`IsSlave`/`MasterRoyaltyTick`/`SlaveMakeLevel`/`SlaveExpLevel`/HP 补半/
//!   入 `SlaveList`）、`RecallSlave` 的**选靶 + `SpaceMoveGetRandXY` 取数**。
//! - **不负责**：真怪物的**构造与生成取数**。`RegenMonsterByName`（`WorldServer.MonGen.cs:382`）
//!   → `CreateMonster` 的 RNG 次序由宿主侧 `create_monster_oracle`（`bins/game-svr::mongen`）
//!   驱动；本模块通过 [`World::make_slave_adopt`] 接收**已生成**的怪 id 并落尾。
//!   ——这与 ④-B 的 MonGen 接线同形（刷怪取数在宿主、状态落 `crates/world-bevy`）。
//! - **本模块同时实现 ⑨-3 的生命周期**（卡 `openmir2-m3-pet-slave-lifecycle`）：`SlaveList` 清表
//!   （`src/M2Server/Monster/MonsterObject.cs:363`）、`CheckRoyalty` 叛变/到期（`MonsterObject.cs:363-397`）、
//!   主人死/幽灵的 `ProcessSlaveMutiny`/`ProcessSlaveGhost`（`PlayObject.Base.cs:331-370`）、
//!   诱惑受奴落尾（`src/M2Server/Actor/BaseObject.Base.cs:869`）与 `GetChrColor` 色彩（`BaseObject.Base.cs:869-883`）。
//! - **46 分身**（`MagMakeClone`，`MagicManager.cs:1337-1341`）：`new PlayCloneObject(PlayObject)`
//!   造的是一个**玩家型克隆体**（不入 `SlaveList`、不走 `MakeSlave`），与宝宝系统不同轴。
//!   本模块提供 [`spawn_clone`]（实体 + 格占用门 + 静态可观测面），帧面/展示登记归宿主
//!   （`bins/game-svr::slave::cast_clone_spell` + `handle_spell_cmd` 的 46 支）；
//!   克隆体的 tick/AI 生命周期未建模，登记白名单 `T-51`、真机项 `not_verified`。
//!
//! ## oracle 缺陷照搬（`BUG-REPLICA`）
//!
//! 1. **`MagMakeSlave`（骷髅）选型无 `break`**（`MagicManager.cs:1316-1327`）：循环命中后
//!    **继续扫**，于是 `SkeletonArray` 里最后一个 `nHumLevel != 0 && Abil.Level >= nHumLevel`
//!    的项胜出（不是第一个）。`MagMakeSinSuSlave`（神兽，`:1282-1293`）**有** `break`。
//!    本模块逐字保留这个不对称。
//! 2. **`MagMakeSinSuSlave` 的 `nMakeLevel` 算了不用**（`:1274` `HUtil32._MIN(4, userMagic.Level)`
//!    之后从未引用，实际传的是 `userMagic.Level`）。本模块同样不落 `nMakeLevel`。
//!
//! ## 与 oracle 的建模差异（登记）
//!
//! - `CheckServerMakeSlave` 扫的是 `BaseObject.MsgQueue`（自投递消息队列）。本仓无「自投递
//!   `RM_10401`」的产者（跨服换服面未移植）⇒ [`check_server_make_slave`] 以调用方给的
//!   `pending_rm10401` 为输入，宿主今天恒传 `false`（登记：无产者，门恒放行）。
//! - `SpaceMove` 的**出帧**（`RM_CLEAROBJECTS`/`RM_CHANGEMAP`/`RM_SPACEMOVE_SHOW2`）不在此层；
//!   本模块只做**格子移动 + `SpaceMoveGetRandXY` 取数**（帧面归宿主接线片）。
//! - **⑨-3 的帧面不在本层**：`RefNameColor`（`RM_CHANGENAMECOLOR`）/`RefShowName`（`RM_USERNAME`）/
//!   `MakeGhost` 的 `DisappearA`/`RM_MASTERDIEMUTINY`/`RM_MASTERDIEGHOST`/`RM_SPIRITSUITE` 的**出帧**
//!   归 `CM_SPELL`/宿主接线片；本层实现**自投递队列本体 + 主人死触发点**（卡
//!   `openmir2-m3-pet-slave-masterdie-wire`），只改实体状态。
//! - **`MakeGhost` 的 `CanReAlive` 分支未建模**（`BaseObject.Base.cs:484-497`）：召唤物常态
//!   `Ghost=true`；`CanReAlive ⇒ Invisible=true` 变体（需 `MonGen` 字段）未建模（登记 **T-347**）。
//! - **`CrazyMode` 字段不在骨架**：`MagTamming` 的 `OpenCrazyMode`/`BreakCrazyMode` 与
//!   `MonsterObject.GetChrColor` 的 `CrazyMode/HolySeize` 前置色支未建模（登记 **T-348**；
//!   `mag_tamming` 已把 `crazy_mode` 作为纯输出给出，见 `crate::magic`）。
//! - **诱惑诱饵到期抽数未表面积化**：`mag_tamming` 已按 oracle 位置消费 `Random(caster.Level*2)`
//!   （RNG 账本不变），但该值未随 `TammingOutcome` 返回 ⇒ [`World::tame_adopt`] 需调用方传
//!   `royalty_draw`；把它接到真实 `CM_SPELL(20)` 接线片（登记）。
//! - **`ApplySlaveLevelAbilitys` 尾的 `WAbil.MAC = 0` 未建模**（`BaseObject.Abil.cs:166`）：
//!   本骨架怪物无 MAC 字段、战斗不消费。`MakeSlave` 尾 `RecalcAbilitys` 的 `WAbil.DC` /
//!   `WAbil.MaxHP` 两支与三派生类速度覆写**已落**（见 [`World::make_slave_adopt`] 第 5 步）。

use mir2_data::pet_slave::{PetSlaveConfig, SLAVE_MAX_LEVEL};
use mir2_shared::hutil;
use mir2_shared::rng::RandomNumber;

use crate::combat::{hi_byte, lo_byte};
use crate::entity::{
    EntityMut, PvpView, ACTOR_RACE_ANIMAL, ACTOR_RACE_ELF_MONSTER, ACTOR_RACE_ELF_WARRIORMON,
    ACTOR_RACE_NPC, ACTOR_RACE_PLAY, ACTOR_RACE_WHITE_SKELETON,
};
use crate::magic::{front_position, mag_make_clone, MakeCloneInput};
use crate::world::World;

/// `MagicConst.SKILL_SKELLETON`（`src/Modules/SystemModule/Const/MagicConst.cs:72`）：17 召唤骷髅。
pub const SKILL_SKELLETON: u16 = 17;
/// `MagicConst.SKILL_TAMMING`（`MagicConst.cs:84`）：20 诱惑之光。
pub const SKILL_TAMMING: u16 = 20;
/// `MagicConst.SKILL_SINSU`（`MagicConst.cs:124`）：30 召唤神兽。
pub const SKILL_SINSU: u16 = 30;
/// `MagicConst.SKILL_ANGEL`（`MagicConst.cs:161`）：41 召唤精灵。
pub const SKILL_ANGEL: u16 = 41;
/// `MagicConst.SKILL_46`（`MagicConst.cs:175`）：46 分身（`MagMakeClone`，见模块头「不负责」）。
pub const SKILL_46: u16 = 46;

/// `Messages.RM_MASTERDIEMUTINY`（`src/OpenMir2/Messages.cs:836`）：主人死 1s 后自投递
/// （`PlayObject.Die`/`KickException` 发，`PlayObject.Operate` 收 → `ProcessSlaveMutiny`）。
/// 与 `mir2-rs/crates/protocol/src/messages.rs:579` 的 `RM_MASTERDIEGHOST` 同值（本层不依赖 mir2-protocol，登记数值同源）。
/// `Messages.RM_MAGHEALING`（`src/OpenMir2/Grobal2.cs`；`(byte)8034 = 98`）——
/// 治疗术的**目标自有延时**消息（`MagicManager.cs:216/:66`：`SendSelfDelayMsg(..., nPower, ..., 800)`）。
///
/// P3-B2：载荷 `nParam1 = nPower`（`PlayObject.Message.cs:1619-1629` 累加 `IncHealing`）。
pub const RM_MAGHEALING: u16 = 8034;
/// `Messages.RM_DOOPENHEALTH`（`mir2-rs/crates/protocol/src/messages.rs:518`；28 的 1500ms 自投递）。
/// 与 protocol 同值（本层不依赖 `mir2-protocol`）。
/// `RM_CHANGENAMECOLOR`（S4/MG-48 堆历史面：SetPkFlag 的 656 入统一队列）。
pub const RM_CHANGENAMECOLOR_LOCAL: u16 = 8090;
pub const RM_DOOPENHEALTH: u16 = 8040;
/// `Messages.RM_TRANSPARENT`（`mir2-rs/crates/protocol/src/messages.rs:523`；19 的 800ms 自投递）。
pub const RM_TRANSPARENT: u16 = 8045;
/// `Messages.RM_MAGIC_LVEXP`（`mir2-rs/crates/protocol/src/messages.rs:446`；共享尾的 1000ms 自投递）。
pub const RM_MAGIC_LVEXP: u16 = 10123;
/// `Messages.RM_MAKEHOLYSEIZEMODE`（`mir2-rs/crates/protocol/src/messages.rs:581`；16 的目标自有队列）。
pub const RM_MAKEHOLYSEIZEMODE: u16 = 60005;
/// `Messages.RM_SPACEMOVE_SHOW2`（`mir2-rs/crates/protocol/src/messages.rs:542`；回召 SpaceMove `nInt==1`）。
pub const RM_SPACEMOVE_SHOW2: u16 = 8099;
/// **P3-B4** `Messages.RM_DELAYMAGIC`（`mir2-rs/crates/protocol/src/messages.rs:510`；8021）。
/// 施法者自有延时消息：`BaseObject.Base.cs:711-729`。载荷
/// `wParam = nPower, nParam1 = MakeLong(tx,ty), nParam2 = rage, nParam3 = target.ActorId`。
pub const RM_DELAYMAGIC: u16 = 8021;
/// **`openmir2-rm-delaypushed`** `Messages.RM_DELAYPUSHED`（`mir2-rs/crates/protocol/src/messages.rs:520`；8043）。
/// 施法者自有延时消息（`MagicManager.cs:1053`，仅 44 的推挤门通过且 `push > 0`）：
/// `wParam = nDir, nParam1 = MakeLong(tx,ty)（不读）, nParam2 = push, nParam3 = target.ActorId`。
/// 到点 `Operate`（`src/M2Server/Actor/BaseObject.Base.cs:610`）：`target.CharPushed((byte)wParam, (byte)nParam2)`。
pub const RM_DELAYPUSHED: u16 = 8043;
/// **P3-B4** `Messages.RM_POISON`（`mir2-rs/crates/protocol/src/messages.rs:517`；8037）。
/// 目标自有延时消息：`BaseObject.Base.cs:740-759`。载荷
/// `wParam = PoisonState, nParam1 = nTime, nParam2 = caster.ActorId, nParam3 = nPoint`。
pub const RM_POISON: u16 = 8037;
/// **P3-B5** `Messages.RM_MAGSTRUCK`（`crates/protocol/src/messages.rs`；8044，`(byte)8044 = 108`）。
/// 9/10 穿透命中：`SendStruckDelayMsg(caster.ActorId, RM_MAGSTRUCK, 0, magPwr, 0, 0, "", 600)`
/// （`BaseObject.cs:912`、`BaseObject.Message.cs:234-252`）。
pub const RM_MAGSTRUCK: u16 = 8044;
/// `Messages.RM_STRUCK`（`mir2-rs/crates/protocol/src/messages.rs:511`；8018，`(byte)8018 = 82`）。
///
/// `SendStruckDelayMsg` 的 7 参重载（`BaseObject.Message.cs:211-228`）把它写进
/// `SendMessage.ActorId`（`:225`），到点后 `Operate(RM_REFMESSAGE)` 以它判「是否自投
/// `RM_STRUCK`」（`src/M2Server/Actor/BaseObject.Base.cs:610`）。
pub const RM_STRUCK: u16 = 8018;
/// `Messages.RM_REFMESSAGE`（`mir2-rs/crates/protocol/src/messages.rs:439`；10101）——
/// **7 参** `SendStruckDelayMsg` 的 `wIdent`（`BaseObject.Message.cs:211-228`）。
/// 受击者到点 `Operate` 先 `SendRefMsg(RM_STRUCK, …)` 广播，再在 `Race != Play` 时
/// 自投 `RM_STRUCK` 跑 `AnimalObject.Operate`（`src/M2Server/Actor/BaseObject.Base.cs:610` +
/// `AnimalObject.cs:114-127`）。
pub const RM_REFMESSAGE: u16 = 10101;

pub const RM_MASTERDIEMUTINY: u16 = 60003;
/// `Messages.RM_MASTERDIEGHOST`（`Messages.cs:840`）：主人幽灵 1s 后自投递（→ `ProcessSlaveGhost`）。
/// 与 `crates/protocol/src/messages.rs:579` 同值。
pub const RM_MASTERDIEGHOST: u16 = 60004;
/// `PlayObject.Die()` / `MakeGhost()` 的 `SendSelfDelayMsg(..., 1000)` 延时（`PlayObject.cs:1996/2005/3527`）。
pub const MASTER_DIE_SELF_DELAY_MS: i64 = 1000;

/// `PlayCloneObject.ChrName`（`src/M2Server/Player/PlayCloneObject.cs:11`）：克隆体的名字常量。
///
/// `SendRefMsg(RM_TURN, …, ChrName)`（`:17`）据此带出「Clone」名尾。
pub const CLONE_NAME: &str = "Clone";

/// `PlayObject` 构造器置 `ViewRange`（`PlayObject.cs:904`，`= 12`；`BaseObject` 缺省 5，
/// `BaseObject.cs:383`）。
pub const PLAYER_VIEW_RANGE: i32 = 12;

/// `WorldEngine.RegenMonsterByName`（`WorldServer.MonGen.cs:382-432`）的**宿主侧接缝**。
///
/// oracle 在 `BaseObject.MakeSlave`（`src/M2Server/Actor/BaseObject.cs:1179`）里同步调用 `RegenMonsterByName`
/// → `CreateMonster`，其 RNG 次序（构造链 / `cert.Dir` / 掉落预算 / `CoolEye` / 地形移位）
/// 与 MonGen 刷怪**同一条流**。本 trait 把「造怪 + 取数」留在宿主实现里（`bins/game-svr`
/// 用 `create_monster_oracle`，与 ④-B 同源），[`summon_slave`] 只负责选型/门/落尾。
///
/// 传入 `world` = 允许宿主在同一张地图上查 `CanWalk` 并落实体；传入 `rng` = 宿主必须
/// 用**这条**流抽数（`summon_slave` 从 `world.rng` 移出并原样交回）。
/// `x`/`y` = `GetFrontPosition` 的结果（oracle 的 `short` 口径）。
pub trait SlaveSpawner {
    fn spawn(
        &mut self,
        world: &mut World,
        rng: &mut RandomNumber,
        map_id: usize,
        name: &str,
        x: i16,
        y: i16,
    ) -> Option<i32>;
}

/// [`summon_slave`] 的结果（对应 oracle `MagMakeSlave` 一族的返回值 + 神兽的回召分支）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SummonOutcome {
    /// `MakeSlave` 成功 ⇒ `MagMake*Slave` 返回 `true`。
    Spawned(i32),
    /// 神兽（`SKILL_SINSU`）：`MakeSlave` 返回 null ⇒ oracle 改调 `RecallSlave(sMonName)`。
    Recalled(Option<i32>),
    /// `CheckServerMakeSlave()` 为真（有 `RM_10401`）⇒ oracle 整块跳过。
    Blocked,
    /// `SlaveList.Count >= nMaxMob`（或宿主造怪失败）⇒ `MakeSlave` 返回 null。
    Rejected,
    /// 非召唤技能（调用方不该走到这里）。
    NotSummonSkill,
    /// 主人 actor 不在世界。
    NoCaster,
}

/// `MagicManager.MagMakeSlave`/`MagMakeSinSuSlave`/`MagMakeAngelSlave`（`MagicManager.cs:1269-1352`）
/// 的**完整编排**：`CheckServerMakeSlave` 门 → 选型 → `SlaveList.Count < nMaxMob` 门 →
/// `GetFrontPosition` → `RegenMonsterByName`（经 [`SlaveSpawner`]）→ `MakeSlave` 落尾；
/// 神兽另有 `MakeSlave == null ⇒ RecallSlave` 的回召分支。
///
/// **取数次序契约**：本函数从 `world.rng` 移出随机流交给 `spawner`（[`SlaveSpawner::spawn`]），
/// 宿主在其内按 oracle `CreateMonster` 次序抽数；`summon_slave` 自身不抽任何随机数。
/// `RecallSlave` 的 `SpaceMoveGetRandXY` 取数在 [`World::recall_slave`] 里，走同一条流。
///
/// `caster_dir` = `BaseObject.Dir`（`GetFrontPosition` 的入参）。**玩家在宿主侧的权威 `Dir` 在展示表**
/// （`bins/game-svr` 的 `DisplayTable`，客户端指令维护），`Entity.ai.dir` 只对怪物由 AI 维护
/// —— 故这里**显式传入**，不代宿主猜。
pub fn summon_slave<S: SlaveSpawner>(
    world: &mut World,
    caster_id: i32,
    caster_dir: u8,
    magic_id: u16,
    magic_level: u8,
    cfg: &PetSlaveConfig,
    spawner: &mut S,
) -> SummonOutcome {
    // `MagMake*Slave` 首句：`if (!playObject.CheckServerMakeSlave()) { … }`。
    if check_server_make_slave(false) {
        return SummonOutcome::Blocked;
    }
    let Some(caster_level) = world.entities.get(caster_id).map(|e| i32::from(e.level)) else {
        return SummonOutcome::NoCaster;
    };
    let plan = match magic_id {
        SKILL_SKELLETON => mag_make_slave_plan(cfg, caster_level, magic_level),
        SKILL_SINSU => mag_make_sinsu_slave_plan(cfg, caster_level, magic_level),
        SKILL_ANGEL => mag_make_angel_slave_plan(cfg, magic_level),
        _ => return SummonOutcome::NotSummonSkill,
    };
    // `MakeSlave` 首句门：`if (SlaveList.Count < nMaxMob)`。门不过 ⇒ `MakeSlave` 返回 null，
    // 但神兽仍有 `else { RecallSlave(...) }` 分支（`MagicManager.cs:1300-1304`）。
    let gate_ok = make_slave_gate(world.slave_count(caster_id), plan.count);
    let spawned = if gate_ok {
        let (cx, cy, map_id) = {
            let Some(caster) = world.entities.get(caster_id) else {
                return SummonOutcome::NoCaster;
            };
            (caster.x, caster.y, caster.map_id)
        };
        let Some((width, height)) = world.maps.get(map_id).map(|m| (m.width, m.height)) else {
            return SummonOutcome::Rejected;
        };
        // `GetFrontPosition(ref nX, ref nY)`（`BaseObject.cs:1187`）——oracle 是 `short`。
        let (fx, fy) = front_position(cx, cy, caster_dir, width, height);
        let (fx, fy) = (fx as i16, fy as i16);
        // `RegenMonsterByName`：宿主在**同一条** `world.rng` 上造怪（oracle `M2Share.RandomNumber`）。
        let mut rng = std::mem::replace(&mut world.rng, RandomNumber::with_seed(0));
        let spawned = spawner.spawn(world, &mut rng, map_id, &plan.mon_name, fx, fy);
        world.rng = rng;
        spawned
    } else {
        None
    };
    let Some(mon_id) = spawned else {
        // oracle `MagMakeSinSuSlave`：`MakeSlave` 返回 null ⇒ `playObject.RecallSlave(sMonName)`；
        // `MagMakeSlave`（骷髅）**没有**这个 else 支（`MagicManager.cs:1300-1304` vs `:1329-1333`）。
        if magic_id == SKILL_SINSU {
            let recalled = world.recall_slave(
                caster_id,
                caster_dir,
                &plan.mon_name,
                &cfg.dragon,
                &cfg.dragon1,
            );
            return SummonOutcome::Recalled(recalled);
        }
        return SummonOutcome::Rejected;
    };
    // `MakeSlave` 落尾（`src/M2Server/Magic/MagicManager.cs:22`）。`DwRoyaltySec`（`MagicManager.cs:22`）。
    if world.make_slave_adopt(
        caster_id,
        mon_id,
        plan.make_level,
        plan.exp_level,
        mir2_data::pet_slave::DEFAULT_ROYALTY_SEC,
    ) {
        SummonOutcome::Spawned(mon_id)
    } else {
        SummonOutcome::Rejected
    }
}

/// [`World::tame_adopt`] 的返回读数（oracle `MagicManager.cs:743-770` 受奴落尾）。
///
/// `mongen_branch = Some(表下标)` ⇒ oracle `:749-754` 进了 `if (MonGen != null)` 支：表持有方须
/// `ActiveCount > 0 ⇒ --`、否则 `MonGen = null`（断链写在**实体**上，`game-svr
/// slave::apply_tame_mongen_tail` 一并落）。`None` = 门未过，或门过了但 `MonGen == null`
/// （oracle 此形态同样零动作）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TameAdoptTail {
    pub adopted: bool,
    pub mongen_branch: Option<usize>,
}

impl TameAdoptTail {
    fn refused() -> Self {
        Self {
            adopted: false,
            mongen_branch: None,
        }
    }
}

/// `MagicManager.MagMakeSlave` / `MagMakeSinSuSlave` / `MagMakeAngelSlave` 选出的召唤计划。
///
/// 字段名对应 oracle：`sMonName` / `nExpLevel` / `nCount`（+ 统一传 `userMagic.Level` 的 `nMakeLevel`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MakeSlavePlan {
    /// `sMonName`（`Config.Skeleton`/`Dragon`/`Angel` 或数组项；C# `null` 表示空串）。
    pub mon_name: String,
    /// `nMakeLevel`（三个技能都传 `userMagic.Level`）。
    pub make_level: u8,
    /// `nExpLevel`（`SlaveExpLevel` 初值）。
    pub exp_level: i32,
    /// `nCount`（`MakeSlave` 的 `nMaxMob`）。
    pub count: i32,
}

/// `MagicManager.MagMakeSlave`（`MagicManager.cs:1308-1335`）：召唤骷髅（`SKILL_SKELLETON=17`）。
///
/// 逐字：
/// 1. `sMonName = Config.Skeleton`、`nExpLevel = userMagic.Level`、`nCount = Config.SkeletonCount`；
/// 2. `for i in 0..SkeletonArray.Length`：
///    - `if (SkeletonArray[i].nHumLevel == 0) break;`
///    - `if (Abil.Level >= SkeletonArray[i].nHumLevel) { 覆盖三项 }` —— **无 `break`**（BUG-REPLICA ①）；
/// 3. 返回 `(sMonName, userMagic.Level, nExpLevel, nCount)`。
#[must_use]
pub fn mag_make_slave_plan(
    cfg: &PetSlaveConfig,
    player_level: i32,
    magic_level: u8,
) -> MakeSlavePlan {
    let mut mon_name = cfg.skeleton.clone();
    let mut exp_level = i32::from(magic_level);
    let mut count = cfg.skeleton_count;
    for e in &cfg.skeleton_array {
        if e.n_hum_level == 0 {
            break;
        }
        if player_level >= e.n_hum_level {
            mon_name = e.s_mon_name.clone();
            exp_level = e.n_level;
            count = e.n_count;
            // BUG-REPLICA ①：oracle 此处**没有** `break`。
        }
    }
    MakeSlavePlan {
        mon_name,
        make_level: magic_level,
        exp_level,
        count,
    }
}

/// `MagicManager.MagMakeSinSuSlave`（`MagicManager.cs:1269-1306`）：召唤神兽（`SKILL_SINSU=30`）。
///
/// 逐字：
/// 1. `sMonName = Config.Dragon`、`nExpLevel = userMagic.Level`、`nMakeLevel = MIN(4, userMagic.Level)`
///    （**算了不用**，BUG-REPLICA ②）、`if (nExpLevel > 4) sMonName = Dragon + ((nExpLevel/4)+4)`、
///    `nCount = Config.DragonCount`；
/// 2. `for i in 0..DragonArray.Length`：`break on nHumLevel==0`；命中 `Abil.Level >= nHumLevel`
///    覆盖三项并 **`break`**（与骷髅相反）；
/// 3. 返回计划的 `nMaxMob = nCount`。
#[must_use]
pub fn mag_make_sinsu_slave_plan(
    cfg: &PetSlaveConfig,
    player_level: i32,
    magic_level: u8,
) -> MakeSlavePlan {
    let mut mon_name = cfg.dragon.clone();
    let mut exp_level = i32::from(magic_level);
    // BUG-REPLICA ②：oracle 的 `nMakeLevel` 只算不传（`MakeSlave` 的第二个实参是 `userMagic.Level`）。
    let _n_make_level = i32::from(magic_level).min(4);
    if exp_level > 4 {
        mon_name = format!("{}{}", cfg.dragon, (exp_level / 4) + 4);
    }
    let mut count = cfg.dragon_count;
    for e in &cfg.dragon_array {
        if e.n_hum_level == 0 {
            break;
        }
        if player_level >= e.n_hum_level {
            mon_name = e.s_mon_name.clone();
            exp_level = e.n_level;
            count = e.n_count;
            break;
        }
    }
    MakeSlavePlan {
        mon_name,
        make_level: magic_level,
        exp_level,
        count,
    }
}

/// `MagicManager.MagMakeAngelSlave`（`MagicManager.cs:1343-1352`）：召唤精灵（`SKILL_ANGEL=41`）。
///
/// `MakeSlave(Config.Angel, userMagic.Level, userMagic.Level, 1, DwRoyaltySec)` —— `nMaxMob` 恒 `1`。
#[must_use]
pub fn mag_make_angel_slave_plan(cfg: &PetSlaveConfig, magic_level: u8) -> MakeSlavePlan {
    MakeSlavePlan {
        mon_name: cfg.angel.clone(),
        make_level: magic_level,
        exp_level: i32::from(magic_level),
        count: 1,
    }
}

/// `BaseObject.MakeSlave` 的 `SlaveList.Count < nMaxMob` 门（`BaseObject.cs:1183-1185`）。
///
/// `SlaveList` 懒建（`:1181-1183`）⇒ 空表计数为 0；`nMaxMob` 来自选型计划的 `nCount`
/// （现网默认 `1`）。
#[must_use]
pub fn make_slave_gate(slave_count: usize, n_max_mob: i32) -> bool {
    // oracle `if (SlaveList.Count < nMaxMob)`：`Count` 是 `int`，`nMaxMob` 也是 `int`。
    i32::try_from(slave_count).unwrap_or(i32::MAX) < n_max_mob
}

/// `BaseObject.CheckServerMakeSlave`（`BaseObject.cs:1979-1994`）：`MsgQueue` 里是否有 `RM_10401`
/// （正跨服）⇒ 有则**不许**本服召唤。
///
/// 本仓无 `RM_10401` 产者（跨服换服未移植）⇒ 宿主恒传 `pending_rm10401=false`（门恒放行）；
/// 本函数保留完整判定以便 ⑨ 跨服片接入。
#[must_use]
pub fn check_server_make_slave(pending_rm10401: bool) -> bool {
    pending_rm10401
}

/// `BaseObject.RecallSlave`（`BaseObject.cs:1850-1876`）的**选靶**：
/// 从 `SlaveList` **末尾往前**找第一个匹配者。
///
/// `nFlag = (sSlaveName == Config.Dragon, OrdinalIgnoreCase) ? 1 : -1`；
/// - `nFlag==1`：命中 `ChrName == Config.Dragon` **或** `ChrName == Config.Dragon1`（`==`，区分大小写）；
/// - 否则：命中 `ChrName == sSlaveName`（区分大小写）。
///
/// `slaves` 按 `SlaveList` 原序（[`World`] 的 `Entity::slave_list` 同序）；返回命中的 actor id。
#[must_use]
pub fn recall_slave_target(
    slaves: &[(i32, String)],
    slave_name: &str,
    dragon: &str,
    dragon1: &str,
) -> Option<i32> {
    // C# `string.Compare(a, b, StringComparison.OrdinalIgnoreCase) == 0`。
    let dragon_mode = eq_ordinal_ignore_case(slave_name, dragon);
    for (id, name) in slaves.iter().rev() {
        if dragon_mode {
            if name == dragon || name == dragon1 {
                return Some(*id);
            }
        } else if name == slave_name {
            return Some(*id);
        }
    }
    None
}

/// C# `string.Compare(a, b, StringComparison.OrdinalIgnoreCase) == 0` 的 ASCII 等价
/// （中文无大小写 ⇒ 与 `==` 同）。
fn eq_ordinal_ignore_case(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// `BaseObject.SpaceMoveGetRandXY`：**已移入 [`crate::space_move`]**（独立模块——理由见该文件头：
/// 该取数被召回落与商人随机移动两个 oracle 函数共用，按站点归组需要函数对齐；本文件只剩
/// `PlayObject.ProcessSlaveMutiny` 的抽数 ⇒ 归 `slave_mutiny` 组）。
pub use crate::space_move::space_move_get_rand_xy;

/// `HUtil32.MakeWord(ushort bLow, ushort bHigh)`（`src/OpenMir2/HUtil32.cs:66-69`）：
/// `(ushort)(bLow | bHigh << 8)` —— 先按 `int` 左移再截 16 位 ⇒ `bHigh` 只有低 8 位生效。
///
/// 注意与 [`mir2_shared::hutil::make_word`]（`MakeWord(byte, byte)`）是**不同重载**：
/// `ApplySlaveLevelAbilitys` 里 `(ushort)` 强转过的 `High` 走的是本重载。
fn make_word_u16(low: u16, high: u16) -> u16 {
    (u32::from(low) | (u32::from(high) << 8)) as u16
}

/// `BaseObject.ApplySlaveLevelAbilitys`（`src/M2Server/Actor/BaseObject.Abil.cs:133-170`）——
/// oracle 在 `BaseObject.RecalcAbilitys()` 末尾 `if (Race >= ActorRace.Animal)`
/// （`BaseObject.Abil.cs:85-88`）调用。
///
/// **为什么 `MakeSlave` 尾的 `RecalcAbilitys` 不是 no-op**：`RecalcAbilitys`（`src/M2Server/Actor/BaseObject.Abil.cs:15`）
/// 先 `WAbil = Abil.Clone()` 再把 `WAbil.HP/MP` 还原为调用前的值（`:19-23`），
/// `AddAbil = new AddAbility()` 全 0 ⇒ `WAbil.MaxHP = Abil.MaxHP + 0`（`:70`）、
/// `WAbil.DC = Abil.DC + 0`（`:75`），最后由本函数按 `SlaveExpLevel` 改写 `WAbil.DC` /
/// `WAbil.MaxHP`。于是 `MakeSlave` 尾的 HP 补半（`WAbil.HP < WAbil.MaxHP ⇒
/// HP += (MaxHP - HP) / 2`，`BaseObject.cs:1198-1201`）用的是**改过**的 `MaxHP`。
/// 本骨架曾按「基类怪 = `WAbil=Abil.Clone()` ⇒ no-op」处理（⑨-2 `slave.rs` 旧注释），
/// 与 oracle 分叉 —— 即 reviewer-5 ⑨-2 `M-1` 所指缺口（⑨-3 未真落）。
///
/// `Abil` 取 [`Entity::abil_snapshot`]（`Abil.DC` / `Abil.MaxHP` 的独立快照）：
/// 生成路径上被落尾的怪是 `RegenMonsterByName` 刚造的
/// （`WorldServer.MonGen.cs:742` `cert.WAbil = cert.Abil`，此后未被任何
/// `RecalcAbilitys`/伤害改过），首次调用时懒取「当前态」即 `Abil`，等价。
///
/// **必须用快照而不是「当前 `dc`/`max_hp`」**：oracle 同一次 `Run` 里会连调两次
/// `RecalcAbilitys` —— `MakeClone`（`src/M2Server/Monster/MonsterObject.cs:100`）一次、`AppearNow`
/// （`ElfWarriorMonster.cs:20` / `ElfMonster.cs:28`）再一次，且 `MonsterObject.cs:115`
/// 已把 `ElfMon.Abil` 换成 `OldMon.Abil`。`RecalcAbilitys` 首行 `WAbil = Abil.Clone()`
/// （`src/M2Server/Actor/BaseObject.Abil.cs:20`）⇒ 第二次是 **`f(Abil)`**；若把当前 `WAbil` 当 `Abil`
/// 就变成 `f(f(初值))`，`dc`/`max_hp` 逐次漂移。复验向量（源 113→克隆 114、
/// `SlaveExpLevel=1`、`OldMon.Abil.dc=0x0905`、`Abil.MaxHP=500`）：oracle 手算
/// `dc=0x0A05(2565)`/`MaxHP=700`，旧实现得 `dc=0x0200(512)`/`MaxHP=980`
/// （`mb7_r15_...` 的钉数断言）。
///
/// **未建模**：else 支尾部的 `WAbil.MAC = 0` —— 本骨架怪物无 MAC 字段、战斗不消费（登记，
/// 不假造）；`RecalcAbilitys` 其余字段（`AntiPoison=0`/`AntiMagic=1`/`Weight*`…）本骨架亦
/// 无对应怪物字段。
/// **可见性（族 M，卡 `openmir2-gm-family-m-spawn-make` review I1）**：`pub` 供宿主
/// `bins/game-svr` 的 `@怪`（`MobCommand.cs:48-54` 的 `monster.RecalcAbilitys()`）直调——
/// 三族支不要求 `Master != null`，新刷怪（Master=null）在 `SlaveExpLevel>0` 时同样改
/// `WAbil.DC/MaxHP`。参数/语义未改。
pub fn apply_slave_level_abilitys(mon: &mut EntityMut) {
    // `if (Race >= ActorRace.Animal)`（`BaseObject.Abil.cs:85-88`，`Animal = 50`）。
    if mon.appearance.race < ACTOR_RACE_ANIMAL {
        return;
    }
    let exp = i32::from(mon.slave.slave_exp_level);
    // `Abil.MaxHP` / `Abil.DC` = 独立快照（见上）。
    let abil = mon.abil_snapshot();
    let abil_max_hp = i32::from(abil.max_hp);
    let abil_dc = abil.dc;
    // `RecalcAbilitys` 的 `WAbil = Abil.Clone()`（`HP/MP` 保留，`BaseObject.Abil.cs:19-23`）：
    // 本骨架只建模 `DC`/`MaxHP` 两项，先按快照重置 ⇒ 重复 `RecalcAbilitys` 不复合。
    mon.vitals.dc = abil_dc;
    mon.vitals.max_hp = abil.max_hp;
    if matches!(
        mon.appearance.race,
        ACTOR_RACE_WHITE_SKELETON | ACTOR_RACE_ELF_MONSTER | ACTOR_RACE_ELF_WARRIORMON
    ) {
        // `WAbil.DC = MakeWord(LoByte(WAbil.DC), HiByte(Abil.DC));` —— 此刻两者相等 ⇒ 恒等。
        // `WAbil.DC = MakeWord(LoByte(WAbil.DC), (ushort)(int)Math.Round(HiByte(WAbil.DC)
        //   + (3 * (0.3 + slaveExpLevel * 0.1) * slaveExpLevel)));`
        let hi = (f64::from(hi_byte(abil_dc))
            + 3.0 * (0.3 + f64::from(exp) * 0.1) * f64::from(exp))
        .round_ties_even();
        // C# `(int)` 截断再 `(ushort)`。
        let hi = hi as i32 as u16;
        let new_dc = make_word_u16(u16::from(lo_byte(abil_dc)), hi);
        // `chp = (ushort)(chp + Math.Round(Abil.MaxHP * (0.3 + slaveExpLevel * 0.1)) * slaveExpLevel);`
        // （`chp` 初值 0）
        let chp = (f64::from(abil_max_hp) * (0.3 + f64::from(exp) * 0.1)).round_ties_even()
            * f64::from(exp);
        // C# `(ushort)double`（unchecked：截断 + 取模）；再 `chp = (ushort)(Abil.MaxHP + chp);`
        let chp = chp as i64 as u16;
        let chp = (i64::from(abil_max_hp) + i64::from(chp)) as u16;
        mon.vitals.dc = i32::from(new_dc);
        // `if (slaveExpLevel > 0) WAbil.MaxHP = chp; else WAbil.MaxHP = Abil.MaxHP;`
        if exp > 0 {
            mon.vitals.max_hp = chp;
        }
    } else if mon.slave.master.is_some() {
        // `if (Master != null) { ... }`：
        // `WAbil.DC = MakeWord(LoByte(WAbil.DC), (ushort)Math.Abs(HiByte(WAbil.DC)
        //   + (2 * slaveExpLevel)));`
        let hi = i32::from(hi_byte(abil_dc)) + 2 * exp;
        let new_dc = make_word_u16(u16::from(lo_byte(abil_dc)), i32::abs(hi) as u16);
        // `chp = (ushort)(chp + Math.Round(Abil.MaxHP * 0.15) * slaveExpLevel);`（`chp = Abil.MaxHP`）
        let chp = (f64::from(abil_max_hp) * 0.15).round_ties_even() * f64::from(exp);
        let chp = (i64::from(abil_max_hp) + chp as i64) as u16;
        // `WAbil.MaxHP = (ushort)HUtil32._MIN(Abil.MaxHP + 60 * slaveExpLevel, chp);`
        let capped = (abil_max_hp + 60 * exp).min(i32::from(chp));
        mon.vitals.dc = i32::from(new_dc);
        mon.vitals.max_hp = capped as u16;
        // `WAbil.MAC = 0;` —— 未建模（登记，见函数文档）。
    }
}

/// 三个派生召唤物 `RecalcAbilitys` 覆写的尾巴（oracle `base.RecalcAbilitys()` 之后调
/// `ResetElfMon()`）：
/// - `WhiteSkeleton.RecalcAbilitys`（`src/M2Server/Monster/Monsters/WhiteSkeleton.cs:21`）：
///   `NextHitTime = 3000 - SlaveMakeLevel*600`、`WalkSpeed = 1200 - SlaveMakeLevel*250`、
///   `WalkTick = GetTickCount() + 2000`；
/// - `ElfMonster.RecalcAbilitys` → `ResetElfMon`（`ElfMonster.cs:31-41`）：
///   `WalkSpeed = 500 - SlaveMakeLevel*50`、`WalkTick = GetTickCount() + 2000`；
/// - `ElfWarriorMonster.RecalcAbilitys` → `ResetElfMon`（`ElfWarriorMonster.cs:35-39,105-110`）：
///   `NextHitTime = 1500 - SlaveMakeLevel*100`、`WalkSpeed = 500 - SlaveMakeLevel*50`、
///   `WalkTick = GetTickCount() + 2000`。
///
/// 顺序：oracle 先 `base.RecalcAbilitys()`（含 [`apply_slave_level_abilitys`]），再本覆写。
/// **可见性（族 M，review I1）**：`pub` 供宿主 `@怪` 在三族 `RecalcAbilitys` 尾巴直调
/// （与 [`apply_slave_level_abilitys`] 同序：先 base 重算，再本覆写）。参数/语义未改。
pub fn apply_derived_slave_recalc(mon: &mut EntityMut, now: i64) {
    let lvl = i64::from(mon.slave.slave_make_level);
    match mon.appearance.race {
        ACTOR_RACE_WHITE_SKELETON => {
            mon.ai.next_hit_time = 3000 - lvl * 600;
            mon.ai.walk_speed = 1200 - lvl * 250;
            mon.ai.walk_tick = now + 2000;
        }
        ACTOR_RACE_ELF_MONSTER => {
            mon.ai.walk_speed = 500 - lvl * 50;
            mon.ai.walk_tick = now + 2000;
        }
        ACTOR_RACE_ELF_WARRIORMON => {
            mon.ai.next_hit_time = 1500 - lvl * 100;
            mon.ai.walk_speed = 500 - lvl * 50;
            mon.ai.walk_tick = now + 2000;
        }
        _ => {}
    }
}

/// **P3b**：`SendSelfDelayMsg` 的 facade/段共用实现（`!Ghost` 门 + 四叉堆入队）。
///
/// 与旧 `World::send_self_delay_msg_full` 逐句相同：`Ghost` 门取实体快照；`deliver_at` =
/// `clock_ms + delay`；`enqueue_seq` = 当前 `msg_order` 并后自增；优先级 `Lowest`。
#[allow(clippy::too_many_arguments)]
pub(crate) fn send_self_delay_msg_full_impl<A: crate::entity::EntityAccess>(
    access: &A,
    sim: &mut crate::world::SimState,
    actor_id: i32,
    ident: u16,
    w_param: i32,
    n_param1: i32,
    n_param2: i32,
    n_param3: i32,
    delay_ms: i64,
) {
    let ghost = access.get(actor_id).is_some_and(|e| e.ghost);
    if ghost {
        return;
    }
    let deliver_at_ms = sim.clock_ms + delay_ms;
    let enqueue_seq = sim.msg_order;
    sim.msg_order += 1;
    sim.self_delay_msgs.push(SelfDelayMsg {
        actor_id,
        ident,
        w_param,
        n_param1,
        n_param2,
        n_param3,
        msg: String::new(),
        actor_ref: 0,
        deliver_at_ms,
        enqueue_seq,
        priority: MESSAGE_PRIORITY_LOWEST,
    });
}

/// **P3b**：`World::send_master_die_mutiny` 的 facade/段共用实现。
pub(crate) fn send_master_die_mutiny_impl<A: crate::entity::EntityAccess>(
    access: &A,
    sim: &mut crate::world::SimState,
    master_id: i32,
) {
    send_self_delay_msg_full_impl(
        access,
        sim,
        master_id,
        RM_MASTERDIEMUTINY,
        0,
        0,
        0,
        0,
        MASTER_DIE_SELF_DELAY_MS,
    );
}

/// **P5-A1**：7 参 `SendStruckDelayMsg` 的 facade/段共用实现（`!Ghost` 门 + 四叉堆入队）。
///
/// 与旧 `World::send_struck_delay_msg_7` 逐句相同：`Ghost` 门取实体快照；`deliver_at` =
/// `clock_ms + delay`；`enqueue_seq` = 当前 `msg_order` 并后自增；优先级 `Lowest`。
#[allow(clippy::too_many_arguments)]
pub(crate) fn send_struck_delay_msg_7_impl<A: crate::entity::EntityAccess>(
    access: &A,
    sim: &mut crate::world::SimState,
    receiver_id: i32,
    ident: u16,
    w_param: i32,
    n_param1: i32,
    n_param2: i32,
    n_param3: i32,
    delay_ms: i64,
) {
    // `BaseObject.Message.cs:213` `if (!Ghost)`。
    let blocked = match access.get(receiver_id) {
        None => true,
        Some(e) => e.ghost,
    };
    if blocked {
        return;
    }
    let deliver_at_ms = sim.clock_ms + delay_ms;
    let enqueue_seq = next_msg_order_impl(sim);
    sim.self_delay_msgs.push(SelfDelayMsg {
        actor_id: receiver_id,
        ident,
        w_param,
        n_param1,
        n_param2,
        n_param3,
        msg: String::new(),
        // `:225` `sendMessage.ActorId = Messages.RM_STRUCK`。
        actor_ref: i32::from(RM_STRUCK),
        deliver_at_ms,
        enqueue_seq,
        // `:228` `MessagePriority.Lowest`。
        priority: MESSAGE_PRIORITY_LOWEST,
    });
}

/// **P5-A1**：7 参 `RM_REFMESSAGE` 特化的 facade/段共用实现（逐句与旧实现相同）。
pub(crate) fn send_struck_delay_msg_refmessage_impl<A: crate::entity::EntityAccess>(
    access: &A,
    sim: &mut crate::world::SimState,
    receiver_id: i32,
    hitter_id: i32,
    damage: i32,
    delay_ms: i64,
) {
    // 卡开关：合成 golden 的 `_Attack` 桩不含该延时消息（见
    // [`crate::world::World::refmessage_delay_enabled`]），缺省关闭以保持既有 golden
    // 逐字节不变；生产宿主显式开启。
    if !sim.refmessage_delay_enabled {
        return;
    }
    let Some(t) = access.get(receiver_id) else {
        return;
    };
    if t.ghost {
        return;
    }
    let hp = i32::from(t.hp);
    let max_hp = i32::from(t.max_hp);
    send_struck_delay_msg_7_impl(
        access,
        sim,
        receiver_id,
        RM_REFMESSAGE,
        damage,
        hp,
        max_hp,
        hitter_id,
        delay_ms,
    );
}

/// **P6b2**：8 参 `SendStruckDelayMsg` 的「目标队列 + `RM_MAGSTRUCK`」特化实现
/// （`src/M2Server/Actor/BaseObject.cs:896` 等调用点；怪物 AI 段的 `MagPassThroughMagic` 走这里）。
pub(crate) fn send_struck_delay_msg_impl<A: crate::entity::EntityAccess>(
    access: &A,
    sim: &mut crate::world::SimState,
    target_id: i32,
    caster_id: i32,
    power: i32,
    delay_ms: i64,
) {
    let ghost = access.get(target_id).is_some_and(|e| e.ghost);
    if ghost || access.get(target_id).is_none() {
        return;
    }
    let deliver_at_ms = sim.clock_ms + delay_ms;
    let enqueue_seq = next_msg_order_impl(sim);
    sim.self_delay_msgs.push(SelfDelayMsg {
        actor_id: target_id,
        ident: RM_MAGSTRUCK,
        w_param: 0,
        n_param1: power,
        n_param2: 0,
        n_param3: 0,
        msg: String::new(),
        actor_ref: caster_id,
        deliver_at_ms,
        enqueue_seq,
        priority: MESSAGE_PRIORITY_LOWEST,
    });
}

/// **P6b2**：3 参 `SendSelfDelayMsg` 的 facade/段共用实现（`wParam/nParam*` 全 0）。
pub(crate) fn send_self_delay_msg_impl<A: crate::entity::EntityAccess>(
    access: &A,
    sim: &mut crate::world::SimState,
    actor_id: i32,
    ident: u16,
    delay_ms: i64,
) {
    send_self_delay_msg_full_impl(access, sim, actor_id, ident, 0, 0, 0, 0, delay_ms);
}

/// **P5-A1**：消息创建序分配（[`SelfDelayMsg::enqueue_seq`]）的 facade/段共用实现。
pub(crate) fn next_msg_order_impl(sim: &mut crate::world::SimState) -> u64 {
    let order = sim.msg_order;
    sim.msg_order += 1;
    order
}

impl World {
    /// `BaseObject.SlaveList.Count`（`src/M2Server/Actor/BaseObject.cs:1185`）——懒建列表的空表 = 0。
    #[must_use]
    pub fn slave_count(&self, caster_id: i32) -> usize {
        self.entities
            .get(caster_id)
            .map_or(0, |e| e.slave_list.len())
    }

    /// `BaseObject.MakeSlave`（`BaseObject.cs:1179-1209`）的**落库尾**。
    ///
    /// 调用于宿主侧 `RegenMonsterByName` 成功之后（`mon_id` = 新生成的怪）：
    /// 1. `monObj.Master = this`；2. `monObj.IsSlave = true`；
    /// 3. `monObj.MasterRoyaltyTick = GetTickCount() + dwRoyaltySec*1000`；
    /// 4. `monObj.SlaveMakeLevel = (byte)nMakeLevel`、`monObj.SlaveExpLevel = (byte)nExpLevel`；
    /// 5. `monObj.RecalcAbilitys()`（`src/M2Server/Actor/BaseObject.cs:1199`）：base 的 `WAbil = Abil.Clone()`
    ///    部分在本骨架落为「按 [`Entity::abil`] 快照重置 `dc`/`max_hp`」（生成路径首次懒取
    ///    = 当前 `dc`/`max_hp`，即 `Abil`），但末尾
    ///    `if (Race >= ActorRace.Animal)` 的 [`apply_slave_level_abilitys`]
    ///    （`BaseObject.Abil.cs:133-170`）会按 `SlaveExpLevel` 改 `WAbil.DC`/`WAbil.MaxHP`；
    ///    三个派生召唤物（变异骷髅/神兽两形态）再由 [`apply_derived_slave_recalc`]
    ///    改 `WalkSpeed`/`NextHitTime`/`WalkTick`；
    /// 6. `if (WAbil.HP < WAbil.MaxHP) HP += (MaxHP - HP) / 2`（用第 5 步改过的 `MaxHP`）；
    /// 7. `RefNameColor()`（`src/M2Server/Actor/BaseObject.cs:732`，发 `RM_CHANGENAMECOLOR`；色彩归 ⑨-3）；
    /// 8. `SlaveList.Add(monObj)`。
    ///
    /// 返回 `true` = 落尾完成（oracle 返回非 null）。
    pub fn make_slave_adopt(
        &mut self,
        caster_id: i32,
        mon_id: i32,
        make_level: u8,
        exp_level: i32,
        royalty_sec: i32,
    ) -> bool {
        let Some(caster) = self.entities.get(caster_id) else {
            return false;
        };
        if caster.race != ACTOR_RACE_PLAY {
            // oracle 里 `MakeSlave` 是 `BaseObject` 方法，实参 playObject 恒为玩家；本骨架只
            // 允许玩家持有 SlaveList（与 `PlayObject.SlaveList` 的语义一致）。
            return false;
        }
        let now = self.clock_ms;
        let Some(mut mon) = self.entities.get_mut(mon_id) else {
            return false;
        };
        mon.slave.master = Some(caster_id);
        mon.slave.is_slave = true;
        // `MasterRoyaltyTick = GetTickCount() + (dwRoyaltySec * 1000)`（`BaseObject.cs:1193`）。
        mon.slave.master_royalty_tick = now + i64::from(royalty_sec) * 1000;
        mon.slave.slave_make_level = make_level;
        // C# `(byte)nExpLevel` 截断。
        mon.slave.slave_exp_level = exp_level as u8;
        // 5. `monObj.RecalcAbilitys()`：base（`WAbil = Abil.Clone()` 的恒等部分 +
        //    `ApplySlaveLevelAbilitys`）→ 派生覆写速度。顺序与 oracle 一致。
        apply_slave_level_abilitys(&mut mon);
        apply_derived_slave_recalc(&mut mon, now);
        // `BaseObject.RecalcAbilitys`（`src/M2Server/Actor/BaseObject.Abil.cs:15` 置 1、`:67` 累加
        // `AddAbil.AntiMagic`）：宝宝/召唤物在此刻才离开 ctor 的 0，变成 `1 + AddAbil.AntiMagic`。
        // 怪物 `AddAbil` 在本骨架内为空 ⇒ **1**。普通 `MonGen` 生成路径不调 `RecalcAbilitys`
        // ⇒ 那边保持 0（`BaseObject.cs:390`）。
        mon.vitals.anti_magic = 1;
        // 6. `if (monObj.WAbil.HP < monObj.WAbil.MaxHP) HP += (MaxHP - HP) / 2;`（`:1198-1201`）。
        if mon.vitals.hp < mon.vitals.max_hp {
            let delta = (i32::from(mon.vitals.max_hp) - i32::from(mon.vitals.hp)) / 2;
            mon.vitals.hp = mon
                .vitals
                .hp
                .saturating_add(u16::try_from(delta).unwrap_or(0));
        }
        // `SlaveList.Add(monObj)`（`:1207`）。
        self.entities
            .get_mut(caster_id)
            .expect("caster 已确认存在")
            .slave
            .slave_list
            .push(mon_id);
        true
    }

    /// `BaseObject.RecallSlave`（`BaseObject.cs:1850-1876`）+ `SpaceMove`（`:1103-1166`）的
    /// **状态/取数**部分：选靶 → `GetFrontPosition` → `SpaceMoveGetRandXY`（消耗 `world.rng`）
    /// → 把目标移格。
    ///
    /// 返回被移动的 slave id（`None` = `SlaveList` 无匹配，oracle 什么都做）。
    /// `RecalcAbilitys`/出帧不在此层（见模块头）。
    ///
    /// `caster_dir` = `BaseObject.Dir`（玩家权威 `Dir` 在宿主展示表，见 [`summon_slave`] 的说明）。
    pub fn recall_slave(
        &mut self,
        caster_id: i32,
        caster_dir: u8,
        slave_name: &str,
        dragon: &str,
        dragon1: &str,
    ) -> Option<i32> {
        let (cx, cy, map_id, slaves) = {
            let caster = self.entities.get(caster_id)?;
            let slaves: Vec<(i32, String)> = caster
                .slave_list
                .iter()
                .filter_map(|id| self.entities.get(*id).map(|e| (*id, e.name.clone())))
                .collect();
            (caster.x, caster.y, caster.map_id, slaves)
        };
        let target = recall_slave_target(&slaves, slave_name, dragon, dragon1)?;
        let (width, height) = {
            let map = self.maps.get(map_id)?;
            (map.width, map.height)
        };
        let (fx, fy) = front_position(cx, cy, caster_dir, width, height);
        // `SpaceMoveGetRandXY(Envir, ref nX, ref nY)`（`BaseObject.cs:1128`）。
        let found = {
            let World { sim, .. } = self;
            let map = sim.maps.get(map_id)?;
            space_move_get_rand_xy(&mut sim.rng, width, height, fx, fy, |x, y| {
                map.get_cell_info(x, y).1
            })
        };
        let (nx, ny) = found?;
        let (from_x, from_y, cert_cell_type) = {
            let e = self.entities.get(target)?;
            (e.x, e.y, crate::world::entity_cell_type(&e))
        };
        // `Envir.DeleteFromMap` + `Envir.AddMapObject`（`BaseObject.cs:1114/1132`）。
        let now = self.clock_ms;
        let moved = {
            let map = self.maps.get_mut(map_id)?;
            map.move_object(
                crate::map::MoveRequest {
                    from_x,
                    from_y,
                    actor_id: target,
                    cert_cell_type,
                    to_x: nx,
                    to_y: ny,
                    ignore_block: true,
                    add_time: now,
                },
                |_| false,
            )
        };
        if !moved {
            return None;
        }
        // **卡 `openmir2-safe-zone-flag-writepoint`（C0）**：宝宝换图写 SAFE 旗标。
        let safe = self.maps.get(map_id).is_some_and(|m| m.safe_area());
        if self.entities.retarget_map(target, map_id, safe) {
            if let Some(e) = self.entities.transform_mut(target) {
                e.x = nx;
                e.y = ny;
            }
        }
        // **MG-41**：`src/M2Server/Actor/BaseObject.cs:1103`（`SpaceMove` `nInt==1` 回召支）——
        // `SendRefMsg(RM_SPACEMOVE_SHOW2, Dir, CurrX, CurrY, 0, "")`；`Dir` = 奴隶自 Dir
        // （迁移不改向）。收件人 = ±SendRefMsgRange（golden cap_hit：caster/target/obs_in 各 1、
        // obs_out 零）。
        let slave_dir = self
            .entities
            .get(target)
            .map(|e| i32::from(e.ai.dir))
            .unwrap_or(0);
        crate::monai::send_ref_msg(self, target, RM_SPACEMOVE_SHOW2, slave_dir, nx, ny, 0);
        Some(target)
    }
}

/// 宝宝实体判据（供 ⑨-3 / 宿主出名字色用）：`AnimalObject.IsSlave`（`AnimalObject.cs:54`）。
#[must_use]
pub fn is_slave(e: &impl PvpView) -> bool {
    e.is_slave()
}

/// `BaseObject.Base.cs:877` 的色表上限（`SlaveExpLevel <= Grobal2.SlaveMaxLevel`）。
#[must_use]
pub fn slave_color_level_index(exp_level: u8) -> Option<usize> {
    if exp_level <= SLAVE_MAX_LEVEL {
        Some(usize::from(exp_level))
    } else {
        None
    }
}

// =====================================================================================
// 生命周期（卡 `openmir2-m3-pet-slave-lifecycle`，⑨-3）
//
// 覆盖 oracle：
// - 死亡/幽灵/换主清表：`BaseObject.Base.cs:208-217`（`BaseObject.Run` 尾）；
// - 叛变到期：`MonsterObject.CheckRoyalty`（`MonsterObject.cs:363-397`，`Run` 尾 `:352` 调）；
// - 主人死 ⇒ `ProcessSlaveMutiny`（`PlayObject.Base.cs:331-357`）；
// - 主人幽灵 ⇒ `ProcessSlaveGhost`（`PlayObject.Base.cs:360-370`）；
// - 诱惑受奴落尾：`MagicManager.MagTamming`（`MagicManager.cs:704-825` 受奴支 `:753-770`）；
// - 名字颜色：`GetChrColor`（`BaseObject.Base.cs:869-883`）。
//
// ## oracle 缺陷照搬（`BUG-REPLICA`）
//
// 1. **色表越界门**：`GetChrColor`（`src/M2Server/Actor/BaseObject.Base.cs:869`）用门 `slaveExpLevel <= SlaveMaxLevel(50)`
//    去索引 15 项色表 `SlaveColor[slaveExpLevel]` ⇒ `15..=50` 会 `IndexOutOfRangeException`（latent）。
//    Rust `get_chr_color` 用 `slice::get` 落到 `GetNameColor` 兜底（见函数注释）；正常数据不可达
//    （召唤 `SlaveExpLevel` 来自 `SkeletonArray/DragonArray.nLevel`；`ProcessSlaveMutiny` 置 15 但
//    同时把 `Master=null` ⇒ `GetChrColor` 走不到色表支）。
// 2. **`MasterDieMutinySpeed == 0` 除零**：`ProcessSlaveMutiny`（`src/M2Server/Player/PlayObject.Base.cs:331`）
//    `WalkSpeed = WalkSpeed / Config.MasterDieMutinySpeed`。C# 配置缺陷（`ServerConf.cs:521` 读的是
//    `MasterDieMutinyPower` 键）下若 `MasterDieMutinyPower=0` ⇒ 除零异常；Rust 侧 `speed != 0` 才除
//    （不可达分支，登记不冒充已实现）。
// 3. **`GainSlaveExp` 是死代码**（`MonsterObject.cs:71-84`，全仓无调用点）⇒ 本片**不实现**宝宝击杀涨级，
//    照搬「击杀不涨 `SlaveExpLevel`」。
// 4. **`RM_MASTERDIEGHOST` 恒不可达**（卡 `openmir2-m3-pet-slave-masterdie-wire`）：
//    `PlayObject.MakeGhost()`（`PlayObject.cs:3524-3527`）在 `base.MakeGhost()`
//    （`BaseObject.Base.cs:484-497`）**之后**判 `if (Ghost) SendSelfDelayMsg(RM_MASTERDIEGHOST,…,1000)`；
//    而 `base.MakeGhost()` 已把 `Ghost = true`（玩家 `CanReAlive == false`），`SendSelfDelayMsg`
//    首行 `if (!Ghost) return;`（`BaseObject.Message.cs:190`）随即拦截 ⇒ **消息永不入队**、
//    `ProcessSlaveGhost`（`PlayObject.Base.cs:361-369`）在 oracle 里是**死代码**。
//    Rust `World::send_master_die_ghost` 逐字保留两道门（进队为空），`deliver_self_delay_msgs`
//    保留 `RM_MASTERDIEGHOST` 支以与 oracle 同形（唯 `RM_MASTERDIEMUTINY` 可达）。

/// `MonsterObject.CheckRoyalty` 的检查间隔（`MonsterObject.cs:365` `> 10000`）。
pub const CHECK_ROYALTY_INTERVAL: i64 = 10_000;

/// `CheckRoyalty` 的诱饵到期（`MonsterObject.cs:390` `12 * 60 * 60 * 1000`）。
pub const MASTER_MUTINY_DEATH_MS: i64 = 12 * 60 * 60 * 1000;

/// `BaseObject.Run` 的宝宝列表清理（`BaseObject.Base.cs:208-217`）：从列表**末尾往前**删掉
/// `Death || Ghost || Master != this` 的项。
///
/// 本骨架 `SlaveList` 存的是 actor id（`Entity::slave_list`）；`entities` 里已不存在的 id
/// 等价于 oracle 的「对象已不是本主人的宝宝」⇒ 一并移除（登记：C# 持有强引用，实体离图仍在表里；
/// 本骨架 `EntityStore::remove` 后 id 可能被代际复用于**另一实体**，故缺失即视为换主）。
impl World {
    /// **P4**：`slave_list_cleanup` 的 facade/段共用实现（逐句与旧方法相同）。
    pub(crate) fn slave_list_cleanup_impl<A: crate::entity::EntityAccess>(
        access: &mut A,
        master_id: i32,
    ) {
        let Some(master) = access.get(master_id) else {
            return;
        };
        if master.slave_list.is_empty() {
            return;
        }
        let mut list = master.slave_list.clone();
        for i in (0..list.len()).rev() {
            let sid = list[i];
            let remove = match access.get(sid) {
                Some(s) => s.death || s.ghost || s.master != Some(master_id),
                None => true,
            };
            if remove {
                list.remove(i);
            }
        }
        if let Some(m) = access.get_mut(master_id) {
            m.slave.slave_list = list;
        }
    }

    /// 对单个主人跑一次清表（空表立即返回）。
    #[allow(dead_code)] // 段路径走 `slave_list_cleanup_impl`；测试/宿主仍可用本入口
    pub fn slave_list_cleanup(&mut self, master_id: i32) {
        Self::slave_list_cleanup_impl(&mut self.entities, master_id);
    }

    /// `MagTamming` 受奴落尾（`MagicManager.cs:753-770`）。
    ///
    /// `royalty_draw` = oracle `Random(playObject.Abil.Level * 2)` 的抽数结果（诱饵到期时刻的随机分量）。
    /// 该抽数的**位置**已在 [`crate::magic::mag_tamming`] 里逐字保留（RNG 账本不变）；把它的值
    /// 表面积化并接到本函数归 `CM_SPELL` 接线片（本卡只做状态落尾，见证据 README「未接」）。
    ///
    /// 逐条对应 oracle：`Master = playObject` → `MasterRoyaltyTick` → `SlaveMakeLevel = magicLevel` →
    /// `if (MasterTick == 0) MasterTick = now` → `BreakHolySeizeMode()` → `WalkSpeed/NextHitTime` 封顶
    /// → `RefShowName()`（帧，不在此层）→ `playObject.SlaveList.Add(targetObject)`。
    /// `BreakCrazyMode`（`:738`）由调用方在进本函数前落（顺序决定 8090 帧序，见
    /// `cast_tamming_spell`）；`CanReAlive`/`MonGen` 落尾见下方签名处注释（`:743-754` 拆实体/表两侧）。
    pub fn tame_adopt(
        &mut self,
        caster_id: i32,
        target_id: i32,
        magic_level: u8,
        royalty_draw: i32,
    ) -> TameAdoptTail {
        let now = self.clock_ms;
        let Some(caster) = self.entities.get(caster_id) else {
            return TameAdoptTail::refused();
        };
        if caster.race != ACTOR_RACE_PLAY {
            return TameAdoptTail::refused();
        }
        let caster_level = i32::from(caster.level);
        let Some(t) = self.entities.get(target_id) else {
            return TameAdoptTail::refused();
        };
        // `if (targetObject.Master != null) HP = HP / 10;`（`:756-759`）。
        let mut hp = t.hp;
        if t.master.is_some() {
            hp /= 10;
        }
        // `:743-754` 门读**术前**态：`CanReAlive && Master == null`（再收服不触发）。
        // 实体侧 `CanReAlive = false` 在下方写段落；**表侧半段**（`ActiveCount > 0 ⇒ --，
        // 否则 ⇒ MonGen = null`）不在此落——`MonGenState` 持于宿主、`World` 不持表 ⇒ 分支入口
        // （`MonGen != null` 的表下标）随 [`TameAdoptTail`] 交回表持有方
        // （`game-svr slave::apply_tame_mongen_tail`；live 派发侧 MongenHost 未接线 ⇒ 恒 `None`，登记）。
        let mongen_gate = t.can_re_alive && t.master.is_none();
        let mongen_branch = if mongen_gate { t.mon_gen } else { None };
        // `if (1500 - magicLevel * 200 < WalkSpeed) WalkSpeed = ...`（`:765-772`）。
        let walk_speed = t.ai.walk_speed.min(1500 - i64::from(magic_level) * 200);
        let next_hit_time = t.ai.next_hit_time.min(2000 - i64::from(magic_level) * 200);
        let master_tick = if t.master_tick == 0 {
            now
        } else {
            t.master_tick
        };
        let royalty_tick = tame_royalty_tick(caster_level, magic_level, royalty_draw, now);
        if let Some(t) = self.entities.get_mut(target_id) {
            t.slave.master = Some(caster_id);
            t.vitals.hp = hp;
            t.slave.master_royalty_tick = royalty_tick;
            // oracle 只写 `SlaveMakeLevel`（**不写 `IsSlave`**，与 `MakeSlave` 不同）。
            t.slave.slave_make_level = magic_level;
            t.slave.master_tick = master_tick;
            t.ai.walk_speed = walk_speed;
            t.ai.next_hit_time = next_hit_time;
            if mongen_gate {
                // `:744` `CanReAlive = false`（实体侧；表侧动作见 `mongen_branch`）。
                t.life_cycle.can_re_alive = false;
            }
        }
        // `MagicManager.cs:765` `BreakHolySeizeMode()`（= `RefNameColor()` ⇒ RM_CHANGENAMECOLOR），
        // 与 `:774` `RefShowName()`（⇒ RM_USERNAME）；**顺序固定**：先 8090 后 8101。
        crate::monai::break_holy_seize_mode(self, target_id);
        crate::monai::send_ref_msg(self, target_id, crate::monai::RM_USERNAME, 0, 0, 0, 0);
        self.entities
            .get_mut(caster_id)
            .expect("caster 已确认存在")
            .slave
            .slave_list
            .push(target_id);
        TameAdoptTail {
            adopted: true,
            mongen_branch,
        }
    }
}

/// 对每个**持有非空 `SlaveList`** 的实体跑一次 [`World::slave_list_cleanup`]（槽位顺序）。
///
/// oracle 里清表在各自主人的 `Run()` 里跑；本骨架玩家无 `Run` ⇒ 在 [`World`] 的 tick 里集中跑。
/// 空表零动作（既有 golden 逐字节不变；无随机数）。
pub(crate) fn slave_list_cleanup_all_impl<A: crate::entity::EntityAccess>(
    access: &mut A,
    candidates: Option<&[i32]>,
) {
    // 槽位顺序收集（与旧 `iter_ref` 同序）；ghost 主人不替它清表（makeghost-lifecycle M-2/B14）。
    // **A43**：索引可用 ⇒ 只复核 `slave_lists` 候选（同一谓词 live 复核）；`None` ⇒ 原全表扫。
    let mut ids: Vec<i32> = Vec::new();
    let mut push_if_owner = |access: &A, id: i32| {
        if let Some(e) = access.get(id) {
            if !e.slave_list.is_empty() && !e.ghost {
                ids.push(id);
            }
        }
    };
    match candidates {
        Some(list) => {
            for &id in list {
                push_if_owner(&*access, id);
            }
        }
        None => {
            for id in access.order_ids() {
                push_if_owner(&*access, id);
            }
        }
    }
    for id in ids {
        World::slave_list_cleanup_impl(access, id);
    }
}

/// 旧入口（facade）：委托 [`slave_list_cleanup_all_impl`]。
pub fn slave_list_cleanup_all(world: &mut World) {
    slave_list_cleanup_all_impl(&mut world.entities, None);
}

/// `MonsterObject.CheckRoyalty`（`MonsterObject.cs:363-397`）。
///
/// 每 ≥10s（`CheckRoyaltyTick`）检查一次；`Master != null` 时：
/// ① `M2Share.SpiritMutinyTick > now && SlaveExpLevel < 5` ⇒ `MasterRoyaltyTick = 0`；
/// ② `now > MasterRoyaltyTick` ⇒ 从 `Master.SlaveList` 移除（首个匹配）+ `Master = null` + `HP /= 10` + `RefShowName`；
/// ③ `MasterTick > 0 && now - MasterTick > 12h` ⇒ `HP = 0`。
///
/// **不消费随机数**。`RefShowName`（重发 `RM_USERNAME`）是帧面，不在此层。
/// 调用点（`MonsterObject.cs:352`）由 [`crate::monai::monster_run`] 在 oracle 的两个提前返回口之外复刻。
pub fn check_royalty(world: &mut World, mon_id: i32) {
    check_royalty_impl(&mut world.entities, &mut world.sim, mon_id);
}

/// **P6b2**：`check_royalty` 的 facade/段共用实现（`EntityAccess` + `SimState` 形态）。
///
/// `SimMonsterAi` 段的 `MonsterObject.Run` 尾段与 facade 共用本函数（一份实现）。
pub(crate) fn check_royalty_impl<A: crate::entity::EntityAccess>(
    access: &mut A,
    sim: &mut crate::world::SimState,
    mon_id: i32,
) {
    let now = sim.clock_ms;
    let Some(e) = access.get(mon_id) else {
        return;
    };
    if (now - e.ai.check_royalty_tick) <= CHECK_ROYALTY_INTERVAL {
        return;
    }
    let exp_level = e.slave_exp_level;
    let master = e.master;
    let master_tick = e.master_tick;
    // oracle 先刷新 `CheckRoyaltyTick`，再判 `Master`。
    if let Some(m) = access.get_mut(mon_id) {
        m.ai.check_royalty_tick = now;
    }
    let Some(master_id) = master else {
        return;
    };
    if sim.spirit_mutiny_tick > now && exp_level < 5 {
        if let Some(m) = access.get_mut(mon_id) {
            m.slave.master_royalty_tick = 0;
        }
    }
    let royalty_deadline = access.get(mon_id).map_or(0, |m| m.master_royalty_tick);
    if now > royalty_deadline {
        if let Some(master) = access.get_mut(master_id) {
            if let Some(i) = master.slave.slave_list.iter().position(|id| *id == mon_id) {
                master.slave.slave_list.remove(i);
            }
        }
        if let Some(m) = access.get_mut(mon_id) {
            m.slave.master = None;
            m.vitals.hp /= 10;
        }
    }
    // 注意：`Master` 已可能置 null，但 `MasterTick` 是自身字段 ⇒ 仍判。
    if master_tick > 0 && (now - master_tick) > MASTER_MUTINY_DEATH_MS {
        if let Some(m) = access.get_mut(mon_id) {
            m.vitals.hp = 0;
        }
    }
}

/// `MagTamming` 的 `MasterRoyaltyTick` 公式（`MagicManager.cs:759`）：
/// `(Random(caster.Level * 2) + (magicLevel << 2) * 5 + 20) * 60 * 1000 + now`。
#[must_use]
pub fn tame_royalty_tick(caster_level: i32, magic_level: u8, draw: i32, now: i64) -> i64 {
    let _ = caster_level; // 抽取范围由调用方在 `mag_tamming` 里消费；此处只用 draw 值。
    (i64::from(draw) + (i64::from(magic_level) << 2) * 5 + 20) * 60 * 1000 + now
}

/// `PlayObject.ProcessSlaveMutiny`（`PlayObject.Base.cs:331-357`）：主人死亡后逐个宝宝掷骰。
///
/// `!Death || !Config.MasterDieMutiny` ⇒ 直接返回（且**不抽数**）。否则从列表**末尾往前**：
/// `Master.LastHiter != null && Random(MasterDieMutinyRate) == 0` ⇒ 叛变（`Master=null`、
/// `SlaveExpLevel = SlaveColor.Length`、`DC × MasterDieMutinyPower`、`WalkSpeed /= MasterDieMutinySpeed`）；
/// 否则 `HP = 0`。
///
/// **取数次序**：`LastHiter == null` 时 C# 短路 ⇒ 不抽；否则每宝宝恰抽 1 次
/// `Random(MasterDieMutinyRate)`（Claim B 账本输入，不许改序）。不返回 `RefNameColor`/`RefShowName` 帧。
///
/// **照搬的 oracle 怪行为（BUG-REPLICA ④）**：`WAbil.DC = (ushort)MakeLong((short)(LoByte*Power),
/// (short)(HiByte*Power))`（`PlayObject.Base.cs:349`）——外层 `(ushort)` 把 `MakeLong` 的高 16 位（= 高字节
/// 缩放值）**截掉** ⇒ `DC` 实际只等于 `(ushort)(short)(LoByte(DC) * Power)`，高字节归零。本实现逐位保留这
/// 个截断（含红检钉住）。
pub fn process_slave_mutiny(world: &mut World, master_id: i32, cfg: &PetSlaveConfig) -> Vec<i32> {
    let World { entities, sim, .. } = world;
    process_slave_mutiny_impl(entities, sim, master_id, cfg)
}

/// **P6a2**：`process_slave_mutiny` 的 facade/段共用实现（`EntityAccess` + `SimState` 形态）。
pub(crate) fn process_slave_mutiny_impl<A: crate::entity::EntityAccess>(
    access: &mut A,
    sim: &mut crate::world::SimState,
    master_id: i32,
    cfg: &PetSlaveConfig,
) -> Vec<i32> {
    let Some(master) = access.get(master_id) else {
        return Vec::new();
    };
    if !master.death || !cfg.master_die_mutiny {
        return Vec::new();
    }
    let last_hiter = master.last_hiter;
    let slave_ids: Vec<i32> = master.slave_list.clone();
    let rate = cfg.master_die_mutiny_rate;
    let power = cfg.master_die_mutiny_power;
    let speed = cfg.master_die_mutiny_speed;
    let color_len = cfg.slave_color.len() as u8; // C# `SlaveColor.Length`（现网 15）
    let mut mutinied = Vec::new();
    for sid in slave_ids.iter().rev() {
        let roll = if last_hiter.is_some() {
            sim.rng.random_below(rate)
        } else {
            1 // `&&` 短路：不抽数、必不走叛变支
        };
        if last_hiter.is_some() && roll == 0 {
            if let Some(s) = access.get_mut(*sid) {
                s.slave.master = None;
                s.slave.slave_exp_level = color_len;
                // `RecalcAbilitys()` 对基类怪 = `WAbil = Abil.Clone()`（本骨架无额外字段）⇒ no-op。
                let low = (crate::combat::lo_byte(s.vitals.dc) as i32 * power) as i16;
                let high = (crate::combat::hi_byte(s.vitals.dc) as i32 * power) as i16;
                let dc = mir2_shared::hutil::make_long_signed(low, high);
                // C# `(ushort)MakeLong(...)` 截断低 16 位 ⇒ 高字节缩放值被丢掉（BUG-REPLICA ④）。
                s.vitals.dc = (dc as u32 & 0xFFFF) as i32;
                // BUG-REPLICA ②：速度 0 时 C# 除零；Rust 跳过除法（不可达分支）。
                if speed != 0 {
                    s.ai.walk_speed /= i64::from(speed);
                }
            }
            mutinied.push(*sid);
        } else if let Some(s) = access.get_mut(*sid) {
            s.vitals.hp = 0;
        }
    }
    mutinied
}

/// `PlayObject.ProcessSlaveGhost`（`PlayObject.Base.cs:360-370`）：`Ghost` 主人逐个宝宝 `MakeGhost()`。
///
/// `!Ghost` ⇒ 直接返回。返回被处理的宝宝 id（末尾往前序）。`MakeGhost` 的 `CanReAlive` 变体未建模（登记 **T-347**）。
pub fn process_slave_ghost(world: &mut World, master_id: i32) -> Vec<i32> {
    let World { entities, sim, .. } = world;
    process_slave_ghost_impl(entities, sim, master_id)
}

/// **P6a2**：`process_slave_ghost` 的 facade/段共用实现（`EntityAccess` + `SimState` 形态）。
pub(crate) fn process_slave_ghost_impl<A: crate::entity::EntityAccess>(
    access: &mut A,
    _sim: &mut crate::world::SimState,
    master_id: i32,
) -> Vec<i32> {
    let Some(master) = access.get(master_id) else {
        return Vec::new();
    };
    if !master.ghost {
        return Vec::new();
    }
    let slave_ids: Vec<i32> = master.slave_list.clone();
    let mut out = Vec::new();
    for sid in slave_ids.iter().rev() {
        if let Some(s) = access.get_mut(*sid) {
            // `MakeGhost`（`BaseObject.Base.cs:484-497`）：`CanReAlive => Invisible=true` 否则 `Ghost=true`。
            // 本骨架未建模 `CanReAlive`/`DisappearA` ⇒ 按召唤物常态置 `ghost`（登记 **T-347**）。
            s.life_cycle.ghost = true;
        }
        out.push(*sid);
    }
    out
}

/// oracle `MessagePriority.Lowest`（`src/OpenMir2/Enums/MessagePriority.cs:8`，`= 255`）。
pub const MESSAGE_PRIORITY_LOWEST: u8 = 255;

/// **四叉堆（.NET 8 `Arity=4`）**：与 .NET 8 `PriorityQueue<TElement, byte>`
/// （`System.Collections.Generic`）逐操作等价的单 actor 消息优先队列。`Enqueue` = 尾插 +
/// sift-up（父节点 `(i-1) >> 2`，**严格小于**才上移）；`Dequeue` = 取根 + **末元素移根** +
/// sift-down（首子 `(i << 2) + 1`，最多四个子中取**首个**严格最小者；相等不上移/不下移）。
///
/// 这套规则产生 oracle 的**不稳定**调度（复验者在 net8.0 实测，见
/// `/e/tmp/pr1-oracle-sim/Program.cs`）：等优先级时重入队的项不再位于根，下一次泵会先
/// 投递堆中的其它已到点项。逐 tick 对表证据见 `slave::tests::pr1_*`。
///
/// 每个 actor 一把（oracle `ActorEntity.MsgQueue`，`ActorEntity.cs:21`）。[`Self::iter`]
/// 按 actor **首次入队序**展开、每 actor 内部按堆数组序（= .NET `UnorderedItems` 序），
/// 只供诊断/断言；投递语义只由 [`Self::peek`] / [`Self::dequeue`] / [`Self::enqueue`] 定义。
#[derive(Clone, Debug, Default)]
pub struct SelfDelayQueue {
    /// 有消息 actor 的首次入队序（保证跨 actor 的诊断顺序确定）。
    order: Vec<i32>,
    /// actor → 四叉堆数组（`.NET PriorityQueue._nodes`，`Arity=4`）。
    queues: std::collections::BTreeMap<i32, Vec<SelfDelayMsg>>,
}

impl SelfDelayQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// `.NET PriorityQueue.Enqueue`（`PriorityQueue.cs` 的 `Enqueue`）：数组尾插后
    /// sift-up；父节点为 `(i-1) >> 2`（四叉堆），父节点**严格大于**自己才交换（相等不动）。
    pub fn enqueue(&mut self, msg: SelfDelayMsg) {
        let actor_id = msg.actor_id;
        if !self.queues.contains_key(&actor_id) {
            self.order.push(actor_id);
        }
        let heap = self.queues.entry(actor_id).or_default();
        heap.push(msg);
        let mut i = heap.len() - 1;
        while i > 0 {
            let parent = (i - 1) >> 2;
            if heap[i].priority >= heap[parent].priority {
                break;
            }
            heap.swap(i, parent);
            i = parent;
        }
    }

    /// [`Self::enqueue`] 的别名（保留旧 `Vec::push` 调用面）。
    pub fn push(&mut self, msg: SelfDelayMsg) {
        self.enqueue(msg);
    }

    pub fn len(&self) -> usize {
        self.queues.values().map(Vec::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.queues.values().all(Vec::is_empty)
    }

    /// 当前有消息的 actor id，按首次入队序（泵按此快照逐个 actor 推进）。
    pub fn actor_ids(&self) -> Vec<i32> {
        self.order.clone()
    }

    /// 该 actor 的队首（堆根）。
    pub fn peek(&self, actor_id: i32) -> Option<&SelfDelayMsg> {
        self.queues.get(&actor_id).and_then(|h| h.first())
    }

    /// `.NET PriorityQueue.Dequeue`：取根；**末元素移到根**；然后 sift-down——首子为
    /// `(i << 2) + 1`，在最多四个子中取**首个**严格最小者（相等保留先出现者）；该子只有
    /// **严格小于**当前节点才上移（当前节点 `<=` 最小子即停）。
    pub fn dequeue(&mut self, actor_id: i32) -> Option<SelfDelayMsg> {
        let heap = self.queues.get_mut(&actor_id)?;
        if heap.is_empty() {
            return None;
        }
        // `swap_remove(0)`：返回根，并把末元素移到根（= .NET 的 last→root）。
        let root = heap.swap_remove(0);
        let n = heap.len();
        let mut i = 0;
        loop {
            let first_child = (i << 2) + 1;
            if first_child >= n {
                break;
            }
            let mut smallest = first_child;
            let mut smallest_priority = heap[first_child].priority;
            let upper = core::cmp::min(first_child + 4, n);
            let mut child = first_child + 1;
            while child < upper {
                // 严格小于才换 ⇒ 并列时保留**首个**最小子（.NET `MoveDownDefaultComparer`）。
                if heap[child].priority < smallest_priority {
                    smallest_priority = heap[child].priority;
                    smallest = child;
                }
                child += 1;
            }
            if heap[i].priority <= smallest_priority {
                break;
            }
            heap.swap(i, smallest);
            i = smallest;
        }
        if heap.is_empty() {
            self.queues.remove(&actor_id);
            self.order.retain(|&x| x != actor_id);
        }
        Some(root)
    }

    /// 诊断用：按 [`Self::iter`] 序的第一条。
    pub fn first(&self) -> Option<&SelfDelayMsg> {
        self.iter().next()
    }

    /// 诊断/断言用展开：actor 首次入队序 → 每 actor 的堆数组序。
    pub fn iter(&self) -> impl Iterator<Item = &SelfDelayMsg> {
        self.order
            .iter()
            .filter_map(move |id| self.queues.get(id))
            .flatten()
    }

    /// oracle `UpdateDelayMsg`（`BaseObject.Message.cs:257-278`）的删除段。
    ///
    /// **逐行语义（`3b` 实测指出本仓曾误实现为"摘光"）**：oracle 的循环是
    /// `i = 0; while (true) { if (MsgQueue.Count <= i) break; if (Peek 匹配) Dequeue; i++; }`
    /// ⇒ 每摘一条 `Count` 减一、而 `i` 照增 ⇒ **队首连续同键 N 条时只摘 `ceil(N/2)`，留
    /// `floor(N/2)` 条陈旧条目**（`TryDequeue` 摘的是队首，`TryPeek` 看的也是队首）。
    /// `N == 1` 与"摘光"同结果；`N >= 2` 分叉。
    ///
    /// 返回删除条数。
    pub fn remove_head_matching(&mut self, actor_id: i32, ident: u16, n_param1: i32) -> usize {
        let mut removed = 0usize;
        let mut i = 0usize;
        loop {
            // oracle 的 `MsgQueue` 是**每个对象自己的队列** ⇒ `Count` 取该 actor 的队列长度。
            let count = self.queues.get(&actor_id).map_or(0, |q| q.len());
            if count <= i {
                break;
            }
            let matches = self
                .peek(actor_id)
                .is_some_and(|h| h.ident == ident && h.n_param1 == n_param1);
            if matches {
                self.dequeue(actor_id);
                removed += 1;
            }
            i += 1;
        }
        removed
    }
}

impl std::ops::Index<usize> for SelfDelayQueue {
    type Output = SelfDelayMsg;

    fn index(&self, mut index: usize) -> &SelfDelayMsg {
        for id in &self.order {
            let heap = &self.queues[id];
            if index < heap.len() {
                return &heap[index];
            }
            index -= heap.len();
        }
        panic!("SelfDelayQueue index out of range");
    }
}

/// `BaseObject.SendSelfDelayMsg`（`BaseObject.Message.cs:188-206`）入队的一条自身延时消息。
///
/// `deliver_at_ms` = oracle 的 `DeliveryTime = GetTickCount() + dwDelay`；`BaseObject.GetMessage`
/// （`:334-352`）在 `GetTickCount() < DeliveryTime` 时重新入队，`now >= DeliveryTime` 时投递
/// ⇒ 本骨架的到点门为 `world.clock_ms >= deliver_at_ms`（同一个 `>=` 边界）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelfDelayMsg {
    /// 收件人（自投递 ⇒ 发件人本人）的 actor id（oracle `SendMessage.ActorId`）。
    pub actor_id: i32,
    /// `SendMessage.wIdent`（`RM_MASTERDIEMUTINY` / `RM_MASTERDIEGHOST` / `RM_MAGHEALING`）。
    pub ident: u16,
    /// `SendMessage.wParam`（B2 扩载荷；当前生产仅 `RM_MAGHEALING` 用 0）。
    pub w_param: i32,
    /// `SendMessage.nParam1`（B2 扩载荷：`RM_MAGHEALING` 的 `nPower`；B3 的 `RM_TRANSPARENT`
    /// 用它传 `nHTime`）。
    pub n_param1: i32,
    /// `SendMessage.nParam2`（B3：`RM_MAGIC_LVEXP` 的 `Level`）。
    pub n_param2: i32,
    /// `SendMessage.nParam3`（B3：`RM_MAGIC_LVEXP` 的 `TranPoint`；B4：`RM_POISON` 的 `nPoint`）。
    pub n_param3: i32,
    /// `SendMessage.Msg`（`BaseObject.Message.cs:351` 的 `string strMsg`）。
    /// B4 的 `RM_POISON`/`RM_DELAYMAGIC` 都传 `""`；保留字段以与 oracle 结构同形（合同 §2.6）。
    pub msg: String,
    /// `SendMessage.ActorId`（`BaseObject.Message.cs:234-252` 的显式 actorId 重载）：
    /// `RM_MAGSTRUCK` 用它传**施法者** id（投递段 `SendRefMsg(RM_STRUCK_MAG, …, ActorId)` 的 `ActorId`）。
    /// 其余自投递恒 0。**P3-B5 新增**。
    pub actor_ref: i32,
    /// 到点时刻（sim 毫秒）。
    pub deliver_at_ms: i64,
    /// **消息创建序**（`World::next_msg_order`）：首次入队时分配，未到点重入队**不重发**。
    /// 仅用于宿主按创建序排水 `pending_mag_struck`（`RM_MAGSTRUCK` 在 oracle 里进的是
    /// 目标自己的队列，宿主这一批处理的顺序不受队列语义约束；钉创建序以保持五批 RNG
    /// trace 基线逐字节不变）。不参与堆比较。
    pub enqueue_seq: u64,
    /// oracle 优先队列的优先级（`ActorEntity.MsgQueue` 的 `byte` 键，`ActorEntity.cs:21`）。
    ///
    /// `SendSelfDelayMsg` / `SendStruckDelayMsg` 一律 [`MESSAGE_PRIORITY_LOWEST`]（255，
    /// `BaseObject.Message.cs:204/:222/:243`）；即时 `SendMsg(int…)` 用 **`(byte)wIdent`**
    /// （`BaseObject.Message.cs:181` 的 `MsgQueue`），即消息号低 8 位。GetMessage 未到点重入队时**强制
    /// 改回 `Lowest`**（`:344/:369`）——泵实现照做。
    pub priority: u8,
}

/// 一条自身延时消息**到点投递**（`PlayObject.Operate`）的效果记录。
///
/// 帧面（`RefNameColor` ⇒ `RM_CHANGENAMECOLOR` / `RefShowName` ⇒ `RM_USERNAME`）不在本层，
/// 由宿主据本记录出帧（登记）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelfDelayOutcome {
    /// 收件人 id。
    pub actor_id: i32,
    /// 被投递的消息号（当前仅 `RM_MASTERDIEMUTINY` / `RM_MASTERDIEGHOST`）。
    pub ident: u16,
    /// `ProcessSlaveMutiny` 的叛变宝宝 id（末尾往前序；非该支恒空）。
    pub mutinied: Vec<i32>,
    /// `ProcessSlaveGhost` 置 Ghost 的宝宝 id（末尾往前序；非该支恒空）。
    pub ghosted: Vec<i32>,
    /// `RM_MAGHEALING` 的 `nParam1`（`nPower`；非该支恒 `None`）。
    ///
    /// 宿主据它执行 `PlayObject.Message.cs:1619-1629` 的
    /// `if (IncHealing + n < 300) { IncHealing += n; PerHealing = 5; } else { IncHealing = 300; }`
    /// （`PerHealing = 5` **只在 if 分支**）。
    pub mag_healing: Option<i32>,
    /// `RM_TRANSPARENT` 到点投递的 `MagMakePrivateTransparent` 结果（非该支 `None`）。
    pub transparent: Option<TransparentDelivery>,
    /// `RM_DOOPENHEALTH` 到点投递的 `MakeOpenHealth` 结果（非该支 `None`）。
    pub open_health: Option<OpenHealthDelivery>,
    /// `RM_MAGIC_LVEXP` 到点投递的载荷（非该支 `None`）。
    pub magic_lvexp: Option<MagicLvExpDelivery>,
    /// `RM_MAKEHOLYSEIZEMODE` 到点投递的 `RefNameColor` 结果（非该支 `None`）。
    pub name_color: Option<NameColorDelivery>,
    /// **P3-B4**：`RM_DELAYMAGIC` 到点投递的观察值（非该支 `None`）。
    pub delay_magic: Option<DelayMagicDelivery>,
    /// **`openmir2-rm-delaypushed`**：`RM_DELAYPUSHED` 到点投递触发的 `RM_PUSH` 事件
    /// （逐格一条，保序；非该支恒空）。宿主据此出 `SM_BACKSTEP(9)`。
    pub pushes: Vec<crate::action::PushEvent>,
    /// **P3-B4**：`RM_POISON` 到点投递的观察值（非该支 `None`）。
    pub poison: Option<PoisonDelivery>,
    /// **卡 `openmir2-run-gap-monster-specials`**：`RM_ZEN_BEE` 到点投递的产仔请求
    /// （`BeeQueen`/`SpiderHouseMonster`；非该支 `None`）。宿主未接 `SpecialSpawner` 时
    /// 同一条请求也已进 [`crate::world::World::pending_special_spawns`]，可用
    /// [`crate::world::World::flush_special_spawns`] 排水。
    pub zen_bee: Option<crate::special_monster::SpecialSpawnRequest>,
    /// **卡 `openmir2-rm-refmessage-delay-layer`**：`RM_REFMESSAGE` 到点投递
    /// （`BaseObject.Base.cs:699-710`）的观察值（非该支 `None`）。
    pub ref_message: Option<RefMessageDelivery>,
}

/// **(i) 层：per-actor 回合结果**（`deliver_self_delay_msgs_impl` 的返回单元）。
///
/// 组内 = 该 actor 本次泵的投递序（oracle `Run()` 里逐条 `GetMessage` 的顺序）；
/// 组间 = actor **首次入队序**（`SelfDelayQueue::actor_ids()` 快照序）；**空组也产出**
/// （本轮被 Run 但零投递的 actor 仍占一个 turn 下标，`(ii)` 的 per-viewer 判据需要它）。
/// 扁平 API（[`World::deliver_self_delay_msgs`]）按组间→组内展平，与旧扁平 Vec 逐元素同序。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelfDelayTurn {
    pub actor_id: i32,
    pub outcomes: Vec<SelfDelayOutcome>,
}

/// 把 per-actor 回合结果**按组间→组内展平**（旧扁平 API 的兼容形态；保序）。
#[must_use]
pub fn flatten_self_delay_turns(turns: Vec<SelfDelayTurn>) -> Vec<SelfDelayOutcome> {
    turns.into_iter().flat_map(|t| t.outcomes).collect()
}

/// **卡 `openmir2-rm-refmessage-delay-layer`**：`Operate(RM_REFMESSAGE)`
/// （`BaseObject.Base.cs:699-710`）到点投递的观察值。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RefMessageDelivery {
    /// 处理该延时消息的 actor（oracle 的 `this` = 受击者）。
    pub actor_id: i32,
    /// `SendMessage.ActorId`（7 参载体恒为 [`RM_STRUCK`]）。
    pub actor_ref: i32,
    /// `wParam`（`_Attack` 的 `nPower`：`GetHitStruckDamage` 之后、倍率之前）。
    pub damage: i32,
    /// `nParam1`（发送时刻的 `WAbil.HP` 快照）。
    pub hp: i32,
    /// `nParam2`（发送时刻的 `WAbil.MaxHP` 快照）。
    pub max_hp: i32,
    /// `nParam3`（`_Attack` 的 `ActorId` = 命中者）。
    pub hitter_id: i32,
    /// 是否自投 `RM_STRUCK`（`processMsg.ActorId == RM_STRUCK && Race != Play`）。
    pub self_struck: bool,
}

/// **卡 `openmir2-rm-refmessage-delay-layer`**：`Operate(RM_REFMESSAGE)` 的
/// `SendRefMsg(processMsg.ActorId, wParam, nParam1, nParam2, nParam3, Msg)`（`:701`）
/// 广播事件——宿主据此按**到点时刻**出 `SM_STRUCK`（oracle 的 200/300/500ms 广播延时）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefMessageFrame {
    /// 受击者（`this`）actor id。
    pub actor_id: i32,
    /// 广播消息号（7 参载体 `ActorId` = [`RM_STRUCK`]）。
    pub ident: u16,
    /// `wParam`（伤害）。
    pub w_param: i32,
    /// `nParam1`（HP 快照）。
    pub n_param1: i32,
    /// `nParam2`（MaxHP 快照）。
    pub n_param2: i32,
    /// `nParam3`（命中者）。
    pub n_param3: i32,
    /// 消息创建序（诊断/保序）。
    pub order: u64,
}

/// **P3-B4**：`RM_DELAYMAGIC` 投递（`BaseObject.Base.cs:711-729`）的观察值。
///
/// 投递后目标收到的 `RM_MAGSTRUCK` 只**入** [`crate::world::World::pending_mag_struck`]，
/// 由宿主随后调 `World::deliver_mag_struck` 完整处理（目标侧 `R(1000)`/MSD/`StruckDamage`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DelayMagicDelivery {
    /// 处理该延时消息的 actor（oracle 的 `this` = `processMsg.ActorId`）。
    pub caster_id: i32,
    pub target_id: i32,
    /// `(ushort)wParam`（`nPower` 初值）。
    pub power: i32,
    /// 投递者侧 `GetMagStruckDamage(this, nPower)` 的结果（`<= 0` ⇒ 不投递）。
    pub msd: i32,
    /// 是否向目标投递了 `RM_MAGSTRUCK`（距离门 + MSD>0）。
    pub struck: bool,
}

/// **P3-B4**：`RM_POISON` 投递（`BaseObject.Base.cs:740-759` → `BaseObject.cs:1941-1973`）的观察值。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoisonDelivery {
    pub target_id: i32,
    /// `wParam`（`PoisonState`：0=绿毒、1=红毒、5=STONE）。
    pub poison_type: u8,
    /// `(ushort)nParam1`（`MakePosion` 的 `nTime` —— 注意这是**时长**，不是中毒点）。
    pub time: i32,
    /// `nParam3`（`MakePosion` 的 `nPoint`）。
    pub point: i32,
    /// `nOldCharStatus != CharStatus` ⇒ `StatusChanged()`（⇒ 657）。
    pub status_changed: bool,
    /// 投递后的 `GetCharStatus()`（657 的 `nParam1`）。
    pub status: i32,
    /// 目标 `Race == ActorRace.Play` ⇒ `SysMsg(YouPoisoned)`（⇒ 100）。
    pub is_player: bool,
    /// `SetPkFlag(caster)` 是否触发 `RefNameColor`（⇒ 656，由 **caster** 发）。
    pub name_color: Option<NameColorDelivery>,
}

/// `RM_TRANSPARENT` 的投递结果（`MagicManager.cs:673-699` 的 `MagMakePrivateTransparent`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransparentDelivery {
    pub target_id: i32,
    /// helper 是否走到收尾（`StatusTimeArr[STATETRANSPARENT] > 0` ⇒ 早退 ⇒ **无 657**）。
    pub status_changed: bool,
    /// `GetCharStatus()`（657 的 `nParam1`；本仓不读 `StatusTimeArr` ⇒ 通常不变）。
    pub status: i32,
    /// `RM_TRANSPARENT.nParam1`（投递时按 `(ushort)` 截断）。
    pub n_h_time: u16,
}

/// `RM_DOOPENHEALTH` 的投递结果（`BaseObject.cs:944-950` 的 `MakeOpenHealth`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OpenHealthDelivery {
    pub target_id: i32,
    pub hp: u16,
    pub max_hp: u16,
}

/// `RM_MAGIC_LVEXP` 的投递载荷（`MagicManager.cs:666` 的 `SendSelfDelayMsg`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MagicLvExpDelivery {
    pub magic_id: u16,
    pub level: u8,
    pub tran_point: i32,
}

/// `RM_MAKEHOLYSEIZEMODE` 的投递结果（`AnimalObject.cs:322-328`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NameColorDelivery {
    pub target_id: i32,
    /// 接收者侧 `PlayObject.GetChrColor(baseObject)`（`BaseObject.GetChrColor` ⇒ `GetNameColor()`，
    /// 怪的 `name_color` 构造缺省 255）。**不是** `MonsterObject.GetChrColor` 的 0x7D 覆写
    /// （该分支只在怪物自己算色时可达，见 `World::open_holy_seize_mode` 注释）。
    pub color: u8,
}

impl World {
    /// `BaseObject.SendSelfDelayMsg`（`BaseObject.Message.cs:188-206`）：**先判 `!Ghost`**——
    /// `Ghost == true` 的实体不入队（见「生命周期」节 BUG-REPLICA 第 4 条：`RM_MASTERDIEGHOST`
    /// 恒不可达）。
    ///
    /// 入队优先级一律 `MessagePriority.Lowest`（`:204`）；队列为四叉堆（.NET 8 `Arity=4`），
    /// 同优先级**不是**插入序——出队序由堆的 sift 结果决定。
    pub fn send_self_delay_msg(&mut self, actor_id: i32, ident: u16, delay_ms: i64) {
        self.send_self_delay_msg_with(actor_id, ident, 0, 0, delay_ms);
    }

    /// 带 `wParam`/`nParam1` 载荷的 [`World::send_self_delay_msg`]（P3-B2 扩载荷）：
    /// `RM_MAGHEALING` 需要 `nParam1 = nPower`（`MagicManager.cs:216/:66`）。
    ///
    /// oracle `BaseObject.Message.cs:188-206` 的 `!Ghost` 门照旧。
    pub fn send_self_delay_msg_with(
        &mut self,
        actor_id: i32,
        ident: u16,
        w_param: i32,
        n_param1: i32,
        delay_ms: i64,
    ) {
        self.send_self_delay_msg_full(actor_id, ident, w_param, n_param1, 0, 0, delay_ms);
    }

    /// **P3-B3**：带 `nParam2`/`nParam3` 的 `SendSelfDelayMsg`（`RM_MAGIC_LVEXP` 需要
    /// `nParam1=MagicId, nParam2=Level, nParam3=TranPoint`，`MagicManager.cs:666`）。
    ///
    /// oracle `!Ghost` 门照旧（`BaseObject.Message.cs:190`）。
    #[allow(clippy::too_many_arguments)]
    pub fn send_self_delay_msg_full(
        &mut self,
        actor_id: i32,
        ident: u16,
        w_param: i32,
        n_param1: i32,
        n_param2: i32,
        n_param3: i32,
        delay_ms: i64,
    ) {
        // P3b：结算路径（`send_master_die_mutiny`）与段共用 `_impl`；facade 只传实体面 + SimState。
        send_self_delay_msg_full_impl(
            &self.entities,
            &mut self.sim,
            actor_id,
            ident,
            w_param,
            n_param1,
            n_param2,
            n_param3,
            delay_ms,
        );
    }

    /// **P3-B5**：`BaseObject.SendStruckDelayMsg` 的显式 actorId 重载
    /// （`BaseObject.Message.cs:234-252`）——入**被击中者自己**的队列，`DeliveryTime = now+600`、
    /// 优先级 `Lowest`，`Ghost` 门在被击中者上。9/10 的穿透命中用它。
    ///
    /// 与 [`World::send_self_delay_msg`] **共用同一队列**（oracle 同为 `MsgQueue` + `Lowest`）
    /// ⇒ 同样受 [`World::deliver_self_delay_msgs`] 的队列语义约束。
    ///
    /// **R19 订正**：`FireballMonster.cs:41` 的真实生产路径是 **7 参**
    /// `SendStruckDelayMsg(RM_DELAYMAGIC, …, 600)`——入**怪自己**的队列（`this`），
    /// 不是本入口（8 参、目标队列、`RM_MAGSTRUCK`，对应 `BaseObject.cs:912` 等调用点）。
    /// 生产者接线归 **MB-9**；本层只保证队列时序一致。
    pub fn send_struck_delay_msg(
        &mut self,
        target_id: i32,
        caster_id: i32,
        power: i32,
        delay_ms: i64,
    ) {
        send_struck_delay_msg_impl(
            &self.entities,
            &mut self.sim,
            target_id,
            caster_id,
            power,
            delay_ms,
        );
    }

    /// **卡 `openmir2-rm-refmessage-delay-layer`**：`BaseObject.SendStruckDelayMsg` 的
    /// **7 参**重载（`BaseObject.Message.cs:211-228`）。
    ///
    /// 逐行：
    /// ```text
    /// :213 if (!Ghost)
    /// :215   SendMessage { wIdent, wParam, nParam1, nParam2, nParam3,
    /// :220                   DeliveryTime = GetTickCount() + dwDelay,
    /// :221                   LateDelivery = true, Buff = sMsg }
    /// :225   sendMessage.ActorId = Messages.RM_STRUCK      // 语义载体，不是收件人 id
    /// :228   MsgQueue.Enqueue(sendMessage, (byte)MessagePriority.Lowest)
    /// ```
    ///
    /// **收件队列**是调用方 `this`（`SendStruckDelayMsg` 是 `targetObject.…` 调用的）；
    /// `ActorId` 固定写 [`RM_STRUCK`]，到点后由 `Operate(RM_REFMESSAGE)` 判「自投」。
    /// `!Ghost` 门在**收件者**上（与 `SendSelfDelayMsg` 同门）。
    #[allow(clippy::too_many_arguments)]
    pub fn send_struck_delay_msg_7(
        &mut self,
        receiver_id: i32,
        ident: u16,
        w_param: i32,
        n_param1: i32,
        n_param2: i32,
        n_param3: i32,
        delay_ms: i64,
    ) {
        send_struck_delay_msg_7_impl(
            &self.entities,
            &mut self.sim,
            receiver_id,
            ident,
            w_param,
            n_param1,
            n_param2,
            n_param3,
            delay_ms,
        );
    }

    /// 7 参 `SendStruckDelayMsg(RM_REFMESSAGE, nPower, target.WAbil.HP,
    /// target.WAbil.MaxHP, ActorId, "", dwDelay)` 的特化——三条生产调用点
    /// （`_Attack` 200ms、`GasAttackMonster.GasAttack` 300ms、
    /// `AnimalObject.HitMagAttackTarget` 200ms、`ArcherGuard.AttackTarger`
    /// `max(|Δx|,|Δy|)*50+600`）共用。
    ///
    /// HP/MaxHP 是**发送时刻的快照**（oracle 在调用行读该调用点所写的对象：多数为收件人，
    /// `DoubleCriticalMonster`/`SpitSpider` 为攻方——见 `send_struck_delay_msg_attacker_hp_impl`），
    /// 到点广播的 `SM_STRUCK` 用的就是它们，不是到点时的实时值。
    ///
    /// **oracle 7 参调用点清单**（`src/**` 全扫；2026-12-21 T-251 复核：全部已接）：
    /// - `_Attack` 200ms（`BaseObject.Attack.cs:57`）；
    /// - `AnimalObject.HitMagAttackTarget` 200ms（`AnimalObject.cs:377`；ScultureKing 102 与
    ///   BoneKing 134 共用）；`GasAttackMonster.GasAttack` 300ms（`:30`）；`ArcherGuard.AttackTarger`
    ///   （`:34`）与 `DualAxeMonster.FlyAxeAttack`（`:27`）的 `max(|Δx|,|Δy|)*50+600`；
    /// - `AttackDirect` 500ms（`BaseObject.Attack.cs:78`，`world.rs::skill_attack_damage_impl`）；
    /// - `ExplosionSpider.DoSelfExplosion` 700ms（`ExplosionSpider.cs:40`）；
    /// - `DoubleCriticalMonster.DoubleAttack` 300ms（`:67`，攻方 HP 快照）、
    ///   `SpitSpider.SpitAttack` 300ms（`SpitSpider.cs:43`，攻方 HP 快照）、
    ///   `MagCowMonster.MagicAttack` 300ms（`MagCowMonster.cs:27`，收件人 HP 快照）；
    /// - `ElectronicScolpionMon.LightingAttack` 200ms（`ElectronicScolpionMon.cs:28`）；
    /// - `CowKingMonster.Attack` 200ms（经 `HitMagAttackTarget`）；
    /// - `FireballMonster.cs:41`（ident = `RM_DELAYMAGIC`，600ms，入怪自己队列，走
    ///   `send_struck_delay_msg_7_impl`，不是本函数）。
    pub fn send_struck_delay_msg_refmessage(
        &mut self,
        receiver_id: i32,
        hitter_id: i32,
        damage: i32,
        delay_ms: i64,
    ) {
        send_struck_delay_msg_refmessage_impl(
            &self.entities,
            &mut self.sim,
            receiver_id,
            hitter_id,
            damage,
            delay_ms,
        );
    }

    /// **P3-B3**：`BaseObject.UpdateDelayMsg`（`BaseObject.Message.cs:257-278`）的等价物。
    ///
    /// oracle 先删队列里的同名项，再 `SendStruckDelayMsg(..., dwDelay)`（末行
    /// `MsgQueue.Enqueue(..., Lowest)`）。删除段逐字照搬 `:257-278` 的循环：反复 `TryPeek`
    /// **队首**，只有 `wIdent == ident && nParam1 == lParam1` 才 `TryDequeue`；队首一旦不匹配
    /// 就退出（循环里的 `i` 自增到 `Count` 后结束）⇒ 实际是「删**队首连续**同键」，
    /// 不是「删全队列同键」。本骨架用 [`SelfDelayQueue::remove_head_matching`] 同构实现。
    #[allow(clippy::too_many_arguments)]
    pub fn update_self_delay_msg_full(
        &mut self,
        actor_id: i32,
        ident: u16,
        w_param: i32,
        n_param1: i32,
        n_param2: i32,
        n_param3: i32,
        delay_ms: i64,
    ) {
        self.self_delay_msgs
            .remove_head_matching(actor_id, ident, n_param1);
        self.send_self_delay_msg_full(
            actor_id, ident, w_param, n_param1, n_param2, n_param3, delay_ms,
        );
    }

    /// **S4/MG-48 判别面**：统一队列的延迟 RM 入队（[`Self::send_self_delay_msg_full`]
    /// 的 unified 承载版）——ghost 门 / `msg_order` 分配 / `Lowest(255)` / `deliver_at`
    /// 逐字同源，只改**承载**（`self_delay_msgs` → `refmsg_queues`：与即时项共堆 =
    /// oracle 堆历史判别条件，即时项占队列位）。生产者 = mabmabe 系（50）。
    #[allow(clippy::too_many_arguments)]
    pub fn send_delayed_via_unified_queue(
        &mut self,
        actor_id: i32,
        ident: u16,
        w_param: i32,
        n_param1: i32,
        n_param2: i32,
        n_param3: i32,
        delay_ms: i64,
    ) {
        // `BaseObject.Message.cs:190` 的 `!Ghost` 门（与 `send_self_delay_msg_full_impl` 同源）。
        let blocked = match self.entities.get(actor_id) {
            None => true,
            Some(e) => e.ghost,
        };
        if blocked {
            return;
        }
        let enqueue_seq = self.next_msg_order();
        let now = self.clock_ms;
        self.sim.refmsg_queues.enqueue_delayed(
            actor_id,
            SelfDelayMsg {
                actor_id,
                ident,
                w_param,
                n_param1,
                n_param2,
                n_param3,
                msg: String::new(),
                actor_ref: 0,
                deliver_at_ms: 0,
                enqueue_seq,
                priority: MESSAGE_PRIORITY_LOWEST,
            },
            now,
            delay_ms,
        );
    }

    /// 统一队列的 `UpdateDelayMsg` 等价（oracle `:257-278`：先删队首连续同键延迟项，
    /// 再按 `delay_ms` 重投）——升级支 640 用。删/投都在 `refmsg_queues`。
    #[allow(clippy::too_many_arguments)]
    pub fn update_delayed_via_unified_queue(
        &mut self,
        actor_id: i32,
        ident: u16,
        w_param: i32,
        n_param1: i32,
        n_param2: i32,
        n_param3: i32,
        delay_ms: i64,
    ) {
        self.sim
            .refmsg_queues
            .remove_head_matching_delayed(actor_id, ident, n_param1);
        self.send_delayed_via_unified_queue(
            actor_id, ident, w_param, n_param1, n_param2, n_param3, delay_ms,
        );
    }

    /// **S4/MG-48 判别面的延迟交付泵**（生产调用点 = 交付段每步；t=0 面由施法尾的
    /// 同位泵承担——同一堆、同插入序、同轮换语义，见卡 §MG-48 判别分析）。
    ///
    /// 按 `refmsg_queues.delayed_actor_ids()`（**首次入队序** = oracle `actor_ids()`
    /// 同口径）逐 actor `pump_due(now, rotate_on_not_due)`：真机泵 `true`
    /// （GetMessage：出队 + `Lowest` 重入队 + 停——等键轮换正是 MG-48 的机制本体）/
    /// 装置泵 `false`（peek-and-stop，bigcloak 口径）。到期 `Params` 按 ident 分派
    /// 生产效果体（`deliver_delay_magic_impl` / `deliver_poison_impl` / 640 直通），
    /// 产 `SelfDelayTurn`——宿主消费与 self_delay 交付**同一管线**
    /// （`TickRecord::slave_self_deliveries` → `drain_b4_self_deliveries`）。
    ///
    /// 非 S4 三 ident（`RM_DELAYMAGIC`/`RM_POISON`/`RM_MAGIC_LVEXP`）出现 = 统一队列
    /// 延迟生产者漏改——debug 断言，release 直通裸 outcome（少帧被驱动红，不静默）。
    pub fn deliver_refmsg_delayed_turns(&mut self, rotate_on_not_due: bool) -> Vec<SelfDelayTurn> {
        let now = self.sim.clock_ms;
        let actors = self.sim.refmsg_queues.delayed_actor_ids();
        let mut turns = Vec::new();
        for actor_id in actors {
            let msgs = self
                .sim
                .refmsg_queues
                .pump_delayed_params(actor_id, now, rotate_on_not_due);
            if msgs.is_empty() {
                continue;
            }
            let mut outcomes = Vec::new();
            for msg in msgs {
                let outcome = match msg.ident {
                    RM_DELAYMAGIC => {
                        let World { entities, sim, .. } = self;
                        let d = deliver_delay_magic_impl(entities, sim, &msg);
                        SelfDelayOutcome {
                            actor_id: msg.actor_id,
                            ident: msg.ident,
                            delay_magic: Some(d),
                            ..SelfDelayOutcome::default()
                        }
                    }
                    RM_POISON => {
                        let World { entities, sim, .. } = self;
                        let d = deliver_poison_impl(entities, sim, &msg);
                        SelfDelayOutcome {
                            actor_id: msg.actor_id,
                            ident: msg.ident,
                            poison: Some(d),
                            ..SelfDelayOutcome::default()
                        }
                    }
                    RM_MAGIC_LVEXP => SelfDelayOutcome {
                        actor_id: msg.actor_id,
                        ident: msg.ident,
                        magic_lvexp: Some(MagicLvExpDelivery {
                            magic_id: u16::try_from(msg.n_param1).unwrap_or(0),
                            level: u8::try_from(msg.n_param2).unwrap_or(0),
                            tran_point: msg.n_param3,
                        }),
                        ..SelfDelayOutcome::default()
                    },
                    other => {
                        debug_assert!(
                            false,
                            "统一队列延迟面出现非 S4 ident（{other}）——生产者漏改（slave.rs）"
                        );
                        SelfDelayOutcome {
                            actor_id: msg.actor_id,
                            ident: other,
                            ..SelfDelayOutcome::default()
                        }
                    }
                };
                outcomes.push(outcome);
            }
            turns.push(SelfDelayTurn { actor_id, outcomes });
        }
        turns
    }

    /// **P3-B3**：`BaseObject.SendMsg(int wIdent, int wParam, …)`（`BaseObject.Message.cs:34-96`）
    /// 的**即时入队**等价物。
    ///
    /// `:80` 的 `if (boSend && !Ghost)` 与 `SendSelfDelayMsg`（`:190`）、`SendMsg(IActor)`
    /// （`:144`）同门 ⇒ **Ghost 实体不入队**（P3-B3 must_fix：原注释「无 `!Ghost` 门」有误；
    /// 只是 16 的调用面前置了 `mag_objects_in_range` 的 `!ghost`，把它掩盖了）。
    ///
    /// 16 的 `targetObject.SendMsg(RM_MAKEHOLYSEIZEMODE, nPower*1000, 0,0,0)`（`MagicManager.cs:1168`）
    /// 用它落到目标自己的队列：`DeliveryTime = 0`（即时），优先级 **`(byte)wIdent`**
    /// （`BaseObject.Message.cs:181` 的 `MsgQueue`），不是 Lowest。
    pub fn send_msg_now(
        &mut self,
        actor_id: i32,
        ident: u16,
        w_param: i32,
        n_param1: i32,
        n_param2: i32,
        n_param3: i32,
    ) {
        // `:80` `boSend && !Ghost`；实体缺失（oracle 不可达）按不入队处理。
        let blocked = match self.entities.get(actor_id) {
            None => true,
            Some(e) => e.ghost,
        };
        if blocked {
            return;
        }
        let enqueue_seq = self.next_msg_order();
        let now = self.clock_ms;
        self.self_delay_msgs.push(SelfDelayMsg {
            actor_id,
            ident,
            w_param,
            n_param1,
            n_param2,
            n_param3,
            msg: String::new(),
            actor_ref: 0,
            deliver_at_ms: now,
            enqueue_seq,
            // `BaseObject.Message.cs:181` 的 `MsgQueue`：`Enqueue(sendMessage, (byte)wIdent)`。
            priority: ident as u8,
        });
    }

    /// `PlayObject.Die()` / `KickException()` 尾（`PlayObject.cs:1996/2005`）：
    /// `SendSelfDelayMsg(RM_MASTERDIEMUTINY, 0,0,0,0,"",1000)`。
    #[allow(dead_code)] // 段路径走 `send_master_die_mutiny_impl`
    pub fn send_master_die_mutiny(&mut self, master_id: i32) {
        // P3b：与 `SimSettleDeaths`/`TailPlayerDeaths` 段共用 `_impl`。
        send_master_die_mutiny_impl(&self.entities, &mut self.sim, master_id);
    }

    /// `PlayObject.MakeGhost()` 尾（`PlayObject.cs:3524-3527`）：`base.MakeGhost()` 后若 `Ghost`
    /// 则 `SendSelfDelayMsg(RM_MASTERDIEGHOST, …, 1000)`。
    ///
    /// **照搬的 oracle 缺陷（生命周期 BUG-REPLICA 第 4 条）**：`base.MakeGhost()`（`BaseObject.Base.cs:484-497`）
    /// 已把 `Ghost = true`（`CanReAlive == false`，玩家恒如此），而 `SendSelfDelayMsg` 首行的
    /// `if (!Ghost)` 门（`src/OpenMir2/Messages.cs:840`）随即拦截 ⇒ `RM_MASTERDIEGHOST` **永不入队**、
    /// `ProcessSlaveGhost` 是死代码。本方法逐字保留两道门（`Ghost` 已是 true ⇒ 入队为空）。
    pub fn send_master_die_ghost(&mut self, master_id: i32) {
        self.send_self_delay_msg(master_id, RM_MASTERDIEGHOST, MASTER_DIE_SELF_DELAY_MS);
    }

    /// 分配一个消息创建序（[`SelfDelayMsg::enqueue_seq`] / [`crate::world::PendingMagStruck::order`]）。
    fn next_msg_order(&mut self) -> u64 {
        next_msg_order_impl(&mut self.sim)
    }

    /// [`World::deliver_self_delay_msgs_with`] 的无 `spawner` 版本（`RM_ZEN_BEE` 只入
    /// [`crate::world::World::pending_special_spawns`]）。
    pub fn deliver_self_delay_msgs(&mut self) -> Vec<SelfDelayOutcome> {
        self.deliver_self_delay_msgs_with(None)
    }

    /// **MG-12 阶段 1（装置语义泵）**：未到期项不轮换的排干——对齐 C# 装置 `DrainRaw`
    /// 全量出队口径（金标源）；真机泵语义仍走 [`Self::deliver_self_delay_msgs`]。
    pub fn drain_due_self_delay_msgs(&mut self) -> Vec<SelfDelayOutcome> {
        let turns = {
            let World { entities, sim, .. } = self;
            crate::slave::deliver_self_delay_msgs_impl_with(entities, sim, false)
        };
        flatten_self_delay_turns(turns)
    }

    /// **(i) 层**：per-actor 有序结果（组间 = actor 首次入队序；组内 = 投递序）。
    ///
    /// 供宿主 (ii) 层判「消息入给已跑过/未跑过 actor」；行为面与
    /// [`Self::deliver_self_delay_msgs`] 完全一致（后者 = 本函数按组展平）。
    pub fn deliver_self_delay_msgs_turns(&mut self) -> Vec<SelfDelayTurn> {
        let World { entities, sim, .. } = self;
        deliver_self_delay_msgs_impl(entities, sim)
    }

    /// 到点投递自身延时消息（oracle `PlayObject.Message.cs:360-364` 的消息段）：对每个
    /// 有消息的 actor，按 [`SelfDelayQueue`]（四叉堆，.NET 8 `Arity=4`）**逐条泵出**并按
    /// `ident` 调生产效果体。
    ///
    /// **泵的逐字语义**（`BaseObject.GetMessage`，`BaseObject.Message.cs:334-378`）：
    /// ```text
    /// while (TryDequeue(out msg)) {
    ///     if (msg.DeliveryTime > 0 && now < msg.DeliveryTime) {
    ///         MsgQueue.Enqueue(msg, Lowest);   // 重新入队
    ///         return false;                    // 只结束本次泵
    ///     }
    ///     deliver(msg);
    /// }
    /// ```
    /// 关键点（复验实测，见 `/e/tmp/pr1-oracle-sim`）：
    /// - 「重新入队 + `return false`」只结束**本次**调用，**没有跨调用的 blocked 状态**；
    /// - `.NET PriorityQueue` **不稳定**：重入队后该项不再位于根，**下一次**泵会先投递堆中
    ///   其它已到点项（两项场景 tick2 投次项、到点才投首项）；
    /// - `MsgQueue` 每 actor 一把（`ActorEntity.cs:21`），一个 actor 的未到点队首不影响其它 actor。
    ///
    /// 借道 oracle `Operate`（`PlayObject.Message.cs:2123`）：`RM_MASTERDIEMUTINY` ⇒
    /// [`process_slave_mutiny`]，`RM_MASTERDIEGHOST` ⇒ [`process_slave_ghost`]。
    pub fn deliver_self_delay_msgs_with(
        &mut self,
        spawner: Option<&mut dyn crate::special_monster::SpecialSpawner>,
    ) -> Vec<SelfDelayOutcome> {
        // **P6a2**：泵的实体/状态访问面统一到 [`deliver_self_delay_msgs_impl`]（段系统与
        // facade 共用同一份实现）。
        let base = self.pending_special_spawns.len();
        let turns = {
            let World { entities, sim, .. } = self;
            deliver_self_delay_msgs_impl(entities, sim)
        };
        let mut out = flatten_self_delay_turns(turns);
        let Some(sp) = spawner else {
            return out;
        };
        // **facade 独占支**（仓库内无调用方；保留 API）：`SpecialSpawner` 的
        // `RegenMonsterByName` 取 `&mut World`，段访问器无法提供 ⇒ 本入口把本次泵**新入队**的
        // `RM_ZEN_BEE` 请求按入队序同步造怪（outcome 仍按旧形状置 `zen_bee: None`）。与旧内联
        // 形态的唯一差异 = 同一次泵内「造怪抽数」相对其它消息的 RNG 交错位置（旧 = 投递点，
        // 新 = 泵尾）；`None` 路径（tick 生产路径）逐字节不变。
        let reqs = self.pending_special_spawns.split_off(base);
        let mut rng = std::mem::replace(&mut self.rng, RandomNumber::with_seed(0));
        for req in reqs {
            let child = sp.regen_monster_by_name(
                self,
                &mut rng,
                req.map_id,
                &req.name,
                req.x as i16,
                req.y as i16,
            );
            if let Some(child) = child {
                crate::special_monster::adopt_special_child(self, req.owner_id, child);
            }
        }
        self.rng = rng;
        // 旧 Some 路径的 outcome 不带队列载荷（`operate_special` 同步消费、不登记请求）⇒
        // 保持 `zen_bee: None` 的对外形状（`special_monster_vectors` 钉住这一条）。
        for o in out.iter_mut() {
            if o.ident == crate::special_monster::RM_ZEN_BEE {
                o.zen_bee = None;
            }
        }
        out
    }
}

/// **P3-B4**：`RM_DELAYMAGIC` 到点投递（`BaseObject.Base.cs:711-729`）。
///
/// 逐行：
/// ```text
/// :712 nPower = (ushort)wParam; tx = LoWord(nParam1); ty = HiWord(nParam1); rage = nParam2
/// :716 target = ActorMgr.Get(nParam3)
/// :717 if (target != null && target.GetMagStruckDamage(this, nPower) > 0)   ← 1 抽
/// :719   SetTargetCreat(target)
/// :720   if (target.Race >= Animal) nPower = Round(nPower / 1.2)
/// :724   if (|tx-target.CurrX| <= rage && |ty-target.CurrY| <= rage)
/// :726     target.SendMsg(this, RM_MAGSTRUCK, 0, nPower, 0, 0)
/// ```
///
/// **`GetMagStruckDamage(this, …)`** 的 `baseObject` 是 `this`（施法者）⇒ 不死系加成生效
/// （`src/M2Server/Actor/BaseObject.Base.cs:620`）。与目标处理 `RM_MAGSTRUCK` 时传 `null` 的那一抽不同。
pub(crate) fn deliver_delay_magic_impl<A: crate::entity::EntityAccess>(
    access: &mut A,
    sim: &mut crate::world::SimState,
    msg: &SelfDelayMsg,
) -> DelayMagicDelivery {
    let n_power = i32::from(msg.w_param as u16);
    let tx = i32::from((msg.n_param1 & 0xFFFF) as u16 as i16);
    let ty = i32::from(((msg.n_param1 >> 16) & 0xFFFF) as u16 as i16);
    let rage = msg.n_param2;
    let target_id = msg.n_param3;
    let mut out = DelayMagicDelivery {
        caster_id: msg.actor_id,
        target_id,
        power: n_power,
        msd: 0,
        struck: false,
    };
    let Some(t) = access.spawn_cloned(target_id) else {
        return out;
    };
    // `this` 在 oracle 里恒存在；缺失时按 0 处理（不改变取数次数）。
    let undead = access.get(msg.actor_id).map_or(0, |c| c.undead_power);
    let msd = crate::combat::get_mag_struck_damage(&mut sim.rng, t.mac, n_power, Some(undead));
    out.msd = msd;
    if msd > 0 {
        if let Some(c) = access.get_mut(msg.actor_id) {
            c.ai.target_creature = Some(target_id);
        }
        let mut power = n_power;
        if t.race >= crate::entity::ACTOR_RACE_ANIMAL {
            power = hutil::round(f64::from(power) / 1.2);
        }
        // 目标侧 `SendMsg(IActor, …)`（`BaseObject.Message.cs:105-113`）同样有 `!Ghost` 门。
        if !t.ghost && (tx - t.x).abs() <= rage && (ty - t.y).abs() <= rage {
            sim.pending_mag_struck.push(crate::world::PendingMagStruck {
                target_id,
                caster_id: msg.actor_id,
                power,
                mine: false,
                order: msg.enqueue_seq,
            });
            out.struck = true;
        }
    }
    out
}

/// **P3-B4**：`RM_POISON` 到点投递（`BaseObject.Base.cs:740-759` + `MakePosion`
/// `BaseObject.cs:1941-1973`）。
///
/// ```text
/// :741 caster = ActorMgr.Get(nParam2)
/// :742 if (caster != null) {
/// :744   if (IsProperTarget(caster)) { SetTargetCreat(caster);
/// :747     if (this.Race==Play && caster.Race==Play) SetPkFlag(caster);  // ⇒ 656（由 caster 发）
/// :751     SetLastHiter(caster); }
/// :753   MakePosion(wParam, (ushort)nParam1, nParam3);
/// :757 } else MakePosion(...)
/// ```
///
/// **零 RNG**。`nOldCharStatus != CharStatus` ⇒ `StatusChanged()`（⇒ 657）；
/// `Race == Play` ⇒ `SysMsg(YouPoisoned)`（⇒ 100）。两者都由宿主据本记录出帧。
pub(crate) fn deliver_poison_impl<
    A: crate::entity::EntityAccess + crate::entity::PvpStateAccess,
>(
    access: &mut A,
    sim: &mut crate::world::SimState,
    msg: &SelfDelayMsg,
) -> PoisonDelivery {
    let target_id = msg.actor_id;
    let caster_id = msg.n_param2;
    let poison_type = msg.w_param as u8;
    let time = i32::from((msg.n_param1 & 0xFFFF) as u16);
    let point = msg.n_param3;
    let mut out = PoisonDelivery {
        target_id,
        poison_type,
        time,
        point,
        ..PoisonDelivery::default()
    };
    // S4a：目标判定链需要 `PvpState` ⇒ 用生成期载体（`EntitySpawn`）的只读快照。
    let target = access.spawn_cloned(target_id);
    let caster = access.spawn_cloned(caster_id);
    if let (Some(t), Some(c)) = (target.as_ref(), caster.as_ref()) {
        // `IsProperTarget` 的 `this` 是**中毒目标** t ⇒ `IsGroupMember` 读 **t 的团长**
        // （`PlayObject.cs:5158-5175`）的成员表，不是 t 自己的 `group_members`（非团长恒空）。
        // HAM_GUILD：同样带上 t/c 的 `GuildRelation`（`openmir2-guild-friend-gates`）。
        let guild = crate::world::World::guild_relation_impl(&*access, &*sim, target_id, caster_id);
        let master =
            crate::world::World::master_relation_impl(&*access, &*sim, target_id, caster_id);
        if crate::combat::is_proper_target_grouped_guild_master(
            t,
            c,
            &crate::world::World::attacker_group_members_impl(access, t),
            guild,
            master,
        ) {
            if let Some(tm) = access.get_mut(target_id) {
                tm.ai.target_creature = Some(caster_id);
            }
            if t.race == crate::entity::ACTOR_RACE_PLAY && c.race == crate::entity::ACTOR_RACE_PLAY
            {
                out.name_color =
                    crate::world::World::set_pk_flag_impl(access, sim, target_id, caster_id);
            }
            let now = sim.clock_ms;
            if let Some(mut tm) = access.get_mut(target_id) {
                tm.set_last_hiter(caster_id, now);
            }
        }
    }
    let Some(t) = target else {
        return out;
    };
    let old = crate::world::World::get_char_status_impl(access, sim, target_id);
    let ok =
        crate::world::World::make_posion_impl(access, sim, target_id, poison_type, time, point);
    let new = crate::world::World::get_char_status_impl(access, sim, target_id);
    out.status = new;
    out.status_changed = ok && old != new;
    out.is_player = t.race == crate::entity::ACTOR_RACE_PLAY;
    out
}

/// **P6a2 段 #5 `SimSelfDeliver`** 的 facade/段共用实现：到点投递自身延时消息
/// （`PlayObject.Message.cs:360-364` 的消息段）。
///
/// 与 [`World::deliver_self_delay_msgs_with`] 共用**同一份**实现（段系统
/// [`crate::world::sim_self_deliver_stage_system`] 走本函数，facade 无 spawner 入口也走本函数）。
/// 段内借用形状按 Dv5：owned `SimState` + `StageEntities`。
///
/// **`spawner` 支（`RM_ZEN_BEE` 的宿主同步产仔）不在本函数**：`SpecialSpawner::regen_monster_by_name`
/// 取 `&mut World`（`bins/game-svr` 的 `WorldMonsterSink`），段访问器无法提供 ⇒ 本函数恒按
/// **入队**形态（`pending_special_spawns`）投递，宿主用 [`World::flush_special_spawns`] 排水。
/// facade 的 `_with(Some(spawner))` 兼容入口在泵返回后同步处理本次新入队的请求。
pub(crate) fn deliver_self_delay_msgs_impl<
    A: crate::entity::EntityAccess + crate::entity::PvpStateAccess,
>(
    access: &mut A,
    sim: &mut crate::world::SimState,
) -> Vec<SelfDelayTurn> {
    deliver_self_delay_msgs_impl_with(access, sim, true)
}

/// **MG-12 阶段 1（装置语义泵，E3 裁定"修产品/装置"的装置半边）**：与
/// [`deliver_self_delay_msgs_impl`] 唯一差异 = **未到期项不轮换**——peek 到
/// `deliver_at_ms > now` 直接停（该项保持队根），不做出队+Lowest 重入队。
///
/// 依据：oracle 真 `Run` 的 `GetMessage`（`PlayObject.Message.cs:360-364`）确实轮换
/// （未到期出队 + Lowest 重入队），B17 已按 .NET 逐操作复刻为
/// [`deliver_self_delay_msgs_impl`]（rotate=true）——那是**真机泵语义**；
/// 而金标（C# 装置）的排水走 `DrainRaw` **全量出队**（未到期项入 `pending` 记录、
/// **不回队**）⇒ 装置侧无轮换 ⇒ 驱动（对拍装置）应使用本泵（rotate=false），
/// 否则每步一次的轮换会在到期拍上把队根轮换成未到期项、交付晚一拍
/// （bigcloak 双 657 实测：金标 800/800 vs 台账 900/900，E1/E2 N=12 双侧确定）。
pub(crate) fn deliver_self_delay_msgs_impl_with<
    A: crate::entity::EntityAccess + crate::entity::PvpStateAccess,
>(
    access: &mut A,
    sim: &mut crate::world::SimState,
    rotate_on_not_due: bool,
) -> Vec<SelfDelayTurn> {
    let now = sim.clock_ms;
    let mut turns: Vec<SelfDelayTurn> = Vec::new();
    // 每 actor 独立队列；按 actor 首次入队序泵（oracle 每个 actor 的 `Run()` 各泵自己的）。
    // `actors` 只是**本轮起点的快照**：本轮投递中新入队的消息留到下一次调用
    // （oracle 同一 actor 的 `Run()` 一轮只泵一次）。
    let actors = sim.self_delay_msgs.actor_ids();
    for actor_id in actors {
        let mut out: Vec<SelfDelayOutcome> = Vec::new();
        while let Some(head) = sim.self_delay_msgs.peek(actor_id) {
            let ident = head.ident;
            // Rust 侧登记门（oracle 没有对应的泵调用/开关）：
            // - Ghost actor 的 `RM_ZEN_BEE`：oracle `ProcessMonsters` 整只跳过 Ghost ⇒
            //   其消息泵根本不跑 ⇒ 消息保留。
            // - `slave_self_delay_enabled == false` 的主人死族：Rust 侧开关（oracle 无此门），
            //   消息保留。
            if ident == crate::special_monster::RM_ZEN_BEE
                && !access.get(actor_id).is_some_and(|e| !e.ghost)
            {
                break;
            }
            if matches!(ident, RM_MASTERDIEMUTINY | RM_MASTERDIEGHOST)
                && !sim.slave_self_delay_enabled
            {
                break;
            }
            if head.deliver_at_ms > now {
                if !rotate_on_not_due {
                    // **MG-12 阶段 1**：装置语义（rotate=false）——未到期项**保持队根**原地停：
                    // C# 装置排水走 `DrainRaw` 全量出队（未到期入 `pending` 不回队）⇒ 无轮换；
                    // 驱动若用 rotate=true 的真机泵，每步一次的轮换会在到期拍上把队根轮换成
                    // 未到期项 ⇒ 交付晚一拍（bigcloak 实测，本卡 §6）。
                    break;
                }
                // oracle `GetMessage`：`TryDequeue` 后发现未到点 ⇒ **以 `Lowest` 重新入队**
                // 并 `return false`。必须真做「出队 + 入队」：.NET 堆布局因此改变（末元素
                // 移到根、sift-down），下一次泵才能先投递其它已到点项。
                let mut msg = sim
                    .self_delay_msgs
                    .dequeue(actor_id)
                    .expect("peek 成功 ⇒ 队非空");
                msg.priority = MESSAGE_PRIORITY_LOWEST;
                sim.self_delay_msgs.enqueue(msg);
                break;
            }
            let msg = sim
                .self_delay_msgs
                .dequeue(actor_id)
                .expect("peek 成功 ⇒ 队非空");
            // `CloneMonster.Operate`（`Clone.cs:14-30`）：**任意** `wIdent` 都 `return false`
            // ⇒ `base.Operate` 的**全部**投递效果对 Clone 不生效（`RM_POISON` 的中毒、
            // `RM_MAKEHOLYSEIZEMODE` 的神圣、`RM_DOOPENHEALTH` 的开血、`RM_MAGHEALING`、
            // `RM_TRANSPARENT`、`RM_MAGIC_LVEXP`、`RM_DELAYMAGIC`、`RM_MAGSTRUCK`、
            // `RM_REFMESSAGE`（→ `RM_STRUCK`）、`RM_RANDOMSPACEMOVE`、`RM_DELAYPUSHED` …）。
            // 只有 `RM_STRUCK`/`RM_MAGSTRUCK`/`RM_SPELL` 的 `Master.WAbil.MP` 支生效——
            // 统一走 [`crate::special_monster::clone_operate`]（非这三条 ident 是纯 no-op）。
            if access
                .get(msg.actor_id)
                .is_some_and(|e| e.race == crate::special_monster::RACE_CLONE_MONSTER)
            {
                crate::special_monster::clone_operate_impl(
                    access,
                    msg.actor_id,
                    msg.ident,
                    msg.w_param,
                    msg.n_param3,
                );
                out.push(SelfDelayOutcome {
                    actor_id: msg.actor_id,
                    ident: msg.ident,
                    ..SelfDelayOutcome::default()
                });
                continue;
            }
            // `RM_ZEN_BEE`（`BeeQueen.cs:30` / `SpiderHouseMonster.cs:28`）：投递点 =
            // `Operate`。Ghost actor 的分支已在出队前处理（整泵不跑 ⇒ 保留）。
            if msg.ident == crate::special_monster::RM_ZEN_BEE {
                // **P6a2**：段与 facade 共用「入队」形态（`spawner` 的宿主同步造怪需要
                // `&mut World`，段访问器无法提供）；`_with(Some(spawner))` 在泵返回后
                // 同步处理**本次新入队**的请求，见该入口的 doc。
                let zen_bee =
                    crate::special_monster::special_spawn_request_impl(access, sim, msg.actor_id);
                if let Some(req) = zen_bee.clone() {
                    sim.pending_special_spawns.push(req);
                }
                out.push(SelfDelayOutcome {
                    actor_id: msg.actor_id,
                    ident: msg.ident,
                    zen_bee,
                    ..SelfDelayOutcome::default()
                });
                continue;
            }

            match msg.ident {
                RM_MAGHEALING => {
                    // `src/M2Server/Actor/AnimalObject.cs:169-170`：交付段 0 抽，只把 `nPower` 交宿主累加
                    // `IncHealing`（`SessionGround.recovery`）。
                    out.push(SelfDelayOutcome {
                        actor_id: msg.actor_id,
                        ident: msg.ident,
                        mutinied: Vec::new(),
                        ghosted: Vec::new(),
                        mag_healing: Some(msg.n_param1),
                        ..SelfDelayOutcome::default()
                    });
                }
                RM_MASTERDIEMUTINY => {
                    // 只在真正有到点的叛变消息时才克隆配置（避免每 tick 无谓 clone）。
                    let cfg = sim.pet_slave_cfg.clone();
                    let mutinied = process_slave_mutiny_impl(access, sim, msg.actor_id, &cfg);
                    out.push(SelfDelayOutcome {
                        actor_id: msg.actor_id,
                        ident: msg.ident,
                        mutinied,
                        ghosted: Vec::new(),
                        mag_healing: None,
                        ..SelfDelayOutcome::default()
                    });
                }
                RM_MASTERDIEGHOST => {
                    let ghosted = process_slave_ghost_impl(access, sim, msg.actor_id);
                    out.push(SelfDelayOutcome {
                        actor_id: msg.actor_id,
                        ident: msg.ident,
                        mutinied: Vec::new(),
                        ghosted,
                        mag_healing: None,
                        ..SelfDelayOutcome::default()
                    });
                }
                // **P3-B3**：19 的 800ms 投递——投递时才重读 `StatusTimeArr[8]` 并逐怪抽 `R(2)`。
                RM_TRANSPARENT => {
                    let d = crate::world::World::mag_make_private_transparent_impl(
                        access,
                        sim,
                        msg.actor_id,
                        msg.n_param1 as u16,
                    );
                    out.push(SelfDelayOutcome {
                        actor_id: msg.actor_id,
                        ident: msg.ident,
                        transparent: Some(d),
                        ..SelfDelayOutcome::default()
                    });
                }
                // **P3-B3**：28 的 1500ms 投递——`MakeOpenHealth()`。
                RM_DOOPENHEALTH => {
                    let h = crate::world::World::make_open_health_impl(access, sim, msg.actor_id);
                    out.push(SelfDelayOutcome {
                        actor_id: msg.actor_id,
                        ident: msg.ident,
                        open_health: Some(h),
                        ..SelfDelayOutcome::default()
                    });
                }
                // **P3-B3**：共享尾的 1000ms 训练帧
                // （`nParam1=MagicId, nParam2=Level, nParam3=TranPoint`）。
                RM_MAGIC_LVEXP => {
                    out.push(SelfDelayOutcome {
                        actor_id: msg.actor_id,
                        ident: msg.ident,
                        magic_lvexp: Some(MagicLvExpDelivery {
                            magic_id: u16::try_from(msg.n_param1).unwrap_or(0),
                            level: u8::try_from(msg.n_param2).unwrap_or(0),
                            tran_point: msg.n_param3,
                        }),
                        ..SelfDelayOutcome::default()
                    });
                }
                // **P3-B3**：16 的 `RM_MAKEHOLYSEIZEMODE`（`wParam = nPower*1000`）。
                RM_MAKEHOLYSEIZEMODE => {
                    let n = crate::world::World::open_holy_seize_mode_impl(
                        access,
                        sim,
                        msg.actor_id,
                        msg.w_param,
                    );
                    out.push(SelfDelayOutcome {
                        actor_id: msg.actor_id,
                        ident: msg.ident,
                        name_color: Some(n),
                        ..SelfDelayOutcome::default()
                    });
                }
                // **P3-B4**：`RM_DELAYMAGIC`（`BaseObject.Base.cs:711-729`）——施法者侧
                // 1 抽 MSD，命中则把 `RM_MAGSTRUCK` 入**目标**队列（由宿主随后
                // `World::deliver_mag_struck` 完整处理）。
                RM_DELAYMAGIC => {
                    let d = deliver_delay_magic_impl(access, sim, &msg);
                    out.push(SelfDelayOutcome {
                        actor_id: msg.actor_id,
                        ident: msg.ident,
                        delay_magic: Some(d),
                        ..SelfDelayOutcome::default()
                    });
                }
                // **`openmir2-rm-delaypushed`**：`RM_DELAYPUSHED`
                // （`BaseObject.Base.cs:733-739`）。
                //
                // ```text
                // :735 targetBaseObject = ActorMgr.Get(processMsg.nParam3);
                // :736 if (targetBaseObject != null)
                // :738   targetBaseObject.CharPushed((byte)processMsg.wParam, (byte)processMsg.nParam2);
                // ```
                // `nParam1`（`MakeLong(tx,ty)`）在本支**不读**。`CharPushed` 零 RNG。
                RM_DELAYPUSHED => {
                    let target_id = msg.n_param3;
                    let pushes = if access.get(target_id).is_some() {
                        crate::world::World::char_pushed_core(
                            access,
                            sim,
                            target_id,
                            msg.w_param as u8,
                            msg.n_param2 as u8,
                        )
                    } else {
                        Vec::new()
                    };
                    out.push(SelfDelayOutcome {
                        actor_id: msg.actor_id,
                        ident: msg.ident,
                        pushes,
                        ..SelfDelayOutcome::default()
                    });
                }
                // **P3-B4**：`RM_POISON`（`BaseObject.Base.cs:740-759` → `MakePosion`）。
                // 投毒本身**零 RNG**；只落 buff / CharStatus / 帧事件。
                RM_POISON => {
                    let d = deliver_poison_impl(access, sim, &msg);
                    out.push(SelfDelayOutcome {
                        actor_id: msg.actor_id,
                        ident: msg.ident,
                        poison: Some(d),
                        ..SelfDelayOutcome::default()
                    });
                }
                // **P3-B5**：`RM_MAGSTRUCK` 到点 ⇒ 进入本对象的 `RM_MAGSTRUCK` 处理器
                // （`BaseObject.Base.cs:618-686`）。本层只负责「入队 → 到点」；处理器主体
                // （`R(1000)` + MSD + `StruckDamage`）由宿主随后调 `World::deliver_mag_struck`。
                RM_MAGSTRUCK => {
                    sim.pending_mag_struck.push(crate::world::PendingMagStruck {
                        target_id: msg.actor_id,
                        caster_id: msg.actor_ref,
                        power: msg.n_param1,
                        mine: false,
                        order: msg.enqueue_seq,
                    });
                    out.push(SelfDelayOutcome {
                        actor_id: msg.actor_id,
                        ident: msg.ident,
                        ..SelfDelayOutcome::default()
                    });
                }
                // **卡 `openmir2-rm-refmessage-delay-layer`**：
                // `Operate(RM_REFMESSAGE)`（`BaseObject.Base.cs:699-710`）。
                //
                // ```text
                // :701 SendRefMsg(processMsg.ActorId, wParam, nParam1, nParam2, nParam3, Msg);
                // :702 if ((processMsg.ActorId == Messages.RM_STRUCK) && (Race != ActorRace.Play))
                // :704   SendMsg(processMsg.ActorId, wParam, nParam1, nParam2, nParam3, Msg);
                // ```
                //
                // ① `SendRefMsg` 的广播帧事件按**到点时刻**入
                //    [`crate::world::World::pending_refmessage_frames`]（宿主出 `SM_STRUCK`）。
                // ② `Race != Play` 时自投 `RM_STRUCK`：`SendMsg(int wIdent, …)`
                //    （`BaseObject.Message.cs:34-96`）入**自己**的队列，`DeliveryTime = 0`、
                //    优先级 `(byte)wIdent`（`(byte)8018 = 82`）、`ActorId = this.ActorId`。
                //    随后由本泵在同一轮里按堆序处理（见下方 `RM_STRUCK` 支）。
                RM_REFMESSAGE => {
                    // 只有 7 参 `SendStruckDelayMsg` 载体（`ActorId == Messages.RM_STRUCK`）
                    // 是 oracle 的真实生产路径；其它 `actor_ref` 的合成自投保持既有
                    // `_ => {}` 语义（不产出 outcome，零帧面）。
                    if msg.actor_ref == i32::from(RM_STRUCK) {
                        let mut self_struck = false;
                        let mut pk_name_color = None;
                        if let Some((race, ghost)) =
                            access.get(msg.actor_id).map(|e| (e.race, e.ghost))
                        {
                            // **复验 F2**：oracle 的 `ProcessMonsters`/`ProcessHumans` 对 `Ghost` actor
                            // **整只跳过**（`WorldServer.MonGen.cs:278`、`WorldServer.cs:648`）⇒ 其队列里的
                            // `RM_REFMESSAGE` 永不被处理：既不自投、也不广播。这里同口径不产帧。
                            if !ghost {
                                // `:701` `SendRefMsg(RM_STRUCK, wParam, nParam1, nParam2, nParam3, Msg)`。
                                sim.pending_refmessage_frames.push(RefMessageFrame {
                                    actor_id: msg.actor_id,
                                    ident: msg.actor_ref as u16,
                                    w_param: msg.w_param,
                                    n_param1: msg.n_param1,
                                    n_param2: msg.n_param2,
                                    n_param3: msg.n_param3,
                                    order: msg.enqueue_seq,
                                });
                            }
                            // 卡 `openmir2-pk-settlement`（第一笔）：`RM_STRUCK` / `RM_STRUCK_MAG`
                            // 共用同一个受害者处理器（`PlayObject.Message.cs:1564-1574`），
                            // `wParam > 0` 时除了 `SetLastHiter`（已在攻击结算折叠）还会
                            // `SetPkFlag(攻方)`（`PlayObject.Message.cs:1572`）。置位必须在
                            // **本 +200ms 到点支**：`Die()` 的 `KillFunc` 读 `IsGoodKilling` 时
                            // flag 仍为 false（罚则生效）；同 tick 置位会让罚则空转。见
                            // `docs/issues/openmir2-pk-settlement.md` §1。攻方非 Play / 已 flag /
                            // 任一方 `pvp_level >= 2` / 战斗图 ⇒ impl 自身返回 `None`（零写零帧）。
                            if race == crate::entity::ACTOR_RACE_PLAY && !ghost && msg.w_param > 0 {
                                pk_name_color = crate::world::World::set_pk_flag_impl(
                                    access,
                                    sim,
                                    msg.actor_id,
                                    msg.n_param3,
                                );
                            }
                            // `:702` `ActorId == RM_STRUCK && Race != ActorRace.Play`。
                            if race != crate::entity::ACTOR_RACE_PLAY && !ghost {
                                let enqueue_seq = next_msg_order_impl(sim);
                                sim.self_delay_msgs.push(SelfDelayMsg {
                                    actor_id: msg.actor_id,
                                    ident: RM_STRUCK,
                                    w_param: msg.w_param,
                                    n_param1: msg.n_param1,
                                    n_param2: msg.n_param2,
                                    n_param3: msg.n_param3,
                                    msg: String::new(),
                                    // `SendMsg(int)` 的 `ActorId = this.ActorId`。
                                    actor_ref: msg.actor_id,
                                    deliver_at_ms: now,
                                    enqueue_seq,
                                    // `(byte)wIdent`（`BaseObject.Message.cs:80`）。
                                    priority: RM_STRUCK as u8,
                                });
                                self_struck = true;
                            }
                        }
                        out.push(SelfDelayOutcome {
                            actor_id: msg.actor_id,
                            ident: msg.ident,
                            ref_message: Some(RefMessageDelivery {
                                actor_id: msg.actor_id,
                                actor_ref: msg.actor_ref,
                                damage: msg.w_param,
                                hp: msg.n_param1,
                                max_hp: msg.n_param2,
                                hitter_id: msg.n_param3,
                                self_struck,
                            }),
                            name_color: pk_name_color,
                            ..SelfDelayOutcome::default()
                        });
                    }
                }
                // **卡 `openmir2-rm-refmessage-delay-layer`**：
                // `AnimalObject.Operate(RM_STRUCK)`（`AnimalObject.cs:114-127`）的
                // **延时载体**路径（由 `Operate(RM_REFMESSAGE)` 自投；`ActorId == ActorId`
                // 校验见 `:118`）。`CloneMonster.Operate` 覆写已在循环头的 Clone 门处理。
                //
                // `SetLastHiter(struckObject); Struck(struckObject);`（`:121-122`）——
                // `Struck` 的 `Random(6)`/`Random(300)` 与既有时序面同点数、同次序。
                RM_STRUCK => {
                    // `if (processMsg.ActorId == ActorId && struckObject != null)`
                    if msg.actor_ref == msg.actor_id {
                        let hitter_id = msg.n_param3;
                        if access.get(msg.actor_id).is_some() && access.get(hitter_id).is_some() {
                            if let Some(mut v) = access.get_mut(msg.actor_id) {
                                v.set_last_hiter(hitter_id, now);
                            }
                            crate::monai::animal_struck_impl(access, sim, msg.actor_id, hitter_id);
                        }
                    }
                    out.push(SelfDelayOutcome {
                        actor_id: msg.actor_id,
                        ident: msg.ident,
                        ..SelfDelayOutcome::default()
                    });
                }
                // 本层只承载这些自投递（登记：其他 `RM_*` 自投递未建模）。
                _ => {}
            }
        }
        // **(ii) pilot**：空组也产出——turn 边界 = "本 tick 被 Run 过的 actor"（oracle 每个
        // actor 每 tick 跑一次 `Run`；即便本轮零投递也占一个 turn 下标）。消费方按 turn
        // 判定收件人是否已跑；`flatten` 对空组无影响。
        turns.push(SelfDelayTurn {
            actor_id,
            outcomes: out,
        });
    }
    turns
}

/// `BaseObject.GetChrColor`（`BaseObject.Base.cs:869-883`）的**宝宝色支** + 兜底：
/// ① `Race == NPC` ⇒ `npn_name_color`；② `Master != null` 且 `SlaveExpLevel <= SlaveMaxLevel`
/// ⇒ `slave_color[SlaveExpLevel]`；③ 否则 `GetNameColor()`（= `Entity::name_color`）。
///
/// `MonsterObject.GetChrColor`（`MonsterObject.cs:479-490`）的 `CrazyMode`(0xF9)/`HolySeize`(0x7D) 前置支
/// 未建模（登记 **T-348**）；调用方可先判这两支再落本函数。
#[must_use]
pub fn get_chr_color(e: &impl PvpView, slave_color: &[u8], npc_name_color: u8) -> u8 {
    if e.race() == ACTOR_RACE_NPC {
        return npc_name_color;
    }
    if e.master().is_some() {
        let lvl = e.slave_exp_level();
        if lvl <= SLAVE_MAX_LEVEL {
            if let Some(c) = slave_color.get(usize::from(lvl)) {
                return *c;
            }
            // BUG-REPLICA ①：oracle 15 项表 + 门 `<= 50` ⇒ 越界异常；Rust 落到兜底。
        }
    }
    e.name_color()
}

/// [`spawn_clone`] 的结果（宿主据此登记展示表并发 `RM_TURN`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloneSpawn {
    pub clone_id: i32,
    pub x: i32,
    pub y: i32,
    /// `PlayCloneObject.Dir = GetBackDir(playObject.Dir)`（`PlayCloneObject.cs:12`）。
    pub dir: u8,
    /// `Envir.AddMapObject` 的返回（格子已追加该对象）；oracle 侧返回值不上抛。
    pub created: bool,
}

/// `MagMakeClone`（`MagicManager.cs:1337-1341`）`new PlayCloneObject(playObject)`
/// （`PlayCloneObject.cs:5-23`）的骨架等价物：造一个**玩家型**克隆体实体并落格。
///
/// 逐字段锚点：
/// - `ChrName = "Clone"`（`:9`）⇒ [`CLONE_NAME`]；
/// - `CurrX/CurrY = playObject.CurrX/CurrY`（`:10-11`）⇒ 与主人同格；
/// - `Dir = GetBackDir(playObject.Dir)`（`:12`）⇒ 取 `caster_dir` 的背面（[`mag_make_clone`]
///   内的 `back_dir` 落，`GetBackDir` = `(dir + 4) % 8`），并**写进实体** `Entity.ai.dir`
///   （oracle `PlayCloneObject` 的 `Dir` 就是 `BaseObject.Dir`；AOI 出现帧读实体）；
/// - `Envir = playObject.Envir`（`:13`）⇒ `map_id` 取主人所在图；
/// - `Gender`/`Hair = playObject.Gender/Hair`（`:14-15`）：骨架 `Entity` 不存这两个展示层字段
///   （它们编码在 `bins/game-svr::downlink::ActorDisplay.feature` 的位域里）⇒ 宿主登记展示时
///   从主人的 `feature` 反解 `gender = byte1 & 1` / `hair = byte2 >> 1`（见 `clone_display`）；
/// - `Envir.AddMapObject(CurrX, CurrY, CellType.Play, ActorId, this)`（`:16`）⇒
///   [`mag_make_clone`] 的 `created`（格占用门）；
/// - `SendRefMsg(RM_TURN, Dir, CurrX, CurrY, 0, ChrName)`（`:17`）⇒ 帧面归宿主。
///
/// **不入 `SlaveList`**（oracle `PlayCloneObject` 非 `MonsterObject`）。
///
/// **构造期消费 5 次随机数**（[`consume_clone_ctor_draws`]）：oracle `new PlayCloneObject` 走
/// `PlayObject → CharacterObject → AnimalObject → BaseObject` 的 ctor 链，依次抽
/// `Random(1500)`/`Random(2000)`（`BaseObject` 的 `RunTick`/`SearchTime`）、`Random(3000)`×2
/// （`AnimalObject` 的 `AttackTick`/`WalkTick`）、`Random(999999)`（`PlayObject` 的 `RandomNo`）。
/// 本骨架不建模这 5 个字段，**只为对齐 RNG 流**（漏抽会让后续所有取数错位）。
/// （2026-11-21 更正：此前这里写「oracle 构造器无 `Random`，RNG 账本不变」——与 golden 的
/// `Rng` 和 C# 调用栈实测相反，且该错误断言曾被单测钉住。）
///
/// oracle 里 `PlayCloneObject` 是完整 `PlayObject` 子类，会走基类 `Run`/AOI/buff/tick；
/// 本骨架的克隆体是**静态可观测实体**（存在/名字/坐标/朝向/格占用/展示），tick 生命周期
/// 登记白名单 `T-51`、`not_verified`。
///
/// 主人不在世界 / 地图 id 越界 ⇒ `None`（oracle 侧这两个前置在 `PlayObject`/`Envir` 上不可达）。
/// `PlayCloneObject` 构造链的 5 次取数（**值本身 Rust 不建模，只为对齐 RNG 流**）。
///
/// 顺序按 oracle 的**基类先行**构造链（C# 调用栈实测，seed=46 抽值
/// `1136/629/2764/1129/974376`）：
/// 1. `BaseObject..ctor`：`RunTick += Random(1500)`；
/// 2. `BaseObject..ctor`：`SearchTime = Random(2000) + 2000`；
/// 3. `AnimalObject..ctor`：`AttackTick -= Random(3000)`；
/// 4. `AnimalObject..ctor`：`WalkTick -= Random(3000)`；
/// 5. `PlayObject..ctor`：`RandomNo = Random(999999)`。
pub fn consume_clone_ctor_draws(rng: &mut impl mir2_shared::rng::RandomSource) {
    let _run_tick = rng.random_below(1500);
    let _search_time = rng.random_below(2000);
    let _attack_tick = rng.random_below(3000);
    let _walk_tick = rng.random_below(3000);
    let _random_no = rng.random_below(999_999);
}

pub fn spawn_clone(world: &mut World, caster_id: i32, caster_dir: u8) -> Option<CloneSpawn> {
    let (x, y, map_id) = {
        let c = world.entities.get(caster_id)?;
        (c.x, c.y, c.map_id)
    };
    if map_id >= world.maps.len() {
        return None;
    }
    // **P2-3a**：stub 上禁止实体（主人所在图必须归本 World）。
    if !world.is_map_owned(map_id) {
        world.note_unowned_refusal();
        return None;
    }
    // ctor 链取数（oracle `new PlayCloneObject` 在早退分支不会执行 ⇒ 只能放在两道门之后）。
    consume_clone_ctor_draws(&mut world.rng);
    let clone_id = world.entities.alloc_id();
    // `Envir.AddMapObject(...)`：`mag_make_clone` 已把「格子能否放下」这一门落成 `created`。
    let out = mag_make_clone(
        &mut world.maps[map_id],
        &MakeCloneInput {
            x,
            y,
            dir: caster_dir,
            clone_id,
        },
    );
    let mut e = crate::EntitySpawn::new(0, CLONE_NAME.to_string(), x, y);
    e.id = clone_id;
    e.race = ACTOR_RACE_PLAY;
    // **卡 `openmir2-aoi-disappear-observer-scope`（N1）**：显式标记 PlayCloneObject
    // （race=PLAY、!ghost、无真实会话）——AOI 消失帧观察者分类据此与真玩家区分。
    e.is_clone = true;
    e.map_id = map_id;
    // `BaseObject.cs:444` ctor `VerifyTick = GetTickCount()`（克隆体走 PlayObject ctor）。
    e.map_binding.verify_tick = world.clock_ms;
    // `BaseObject.cs:442` ctor `SearchTick = GetTickCount()`（克隆体走 PlayObject ctor）；
    // 克隆体绕开 `World::add_entity` 直接 `entities.insert`，这里补同点，否则首扫会在下一个 tick 立刻发生
    // （复验 F-1：oracle 首扫在创建后约一个 `SearchTime`）。
    e.ai.search_tick = world.clock_ms;
    e.view_range = PLAYER_VIEW_RANGE;
    // `PlayObject` 构造器置 `WantRefMsg = true`（`PlayObject.cs:889`）。
    e.want_ref_msg = true;
    // oracle `AddMapObject`（`src/M2Server/Maps/Envirnoment.cs:252`）：成功才 `AddObject` + 置 `AddToMaped`；
    // 失败时对象仍在 `ActorMgr`（= 本骨架 `EntityStore`）但不在图上 ⇒ `add_to_mapped` 跟 `created`。
    e.map_binding.add_to_mapped = out.created;
    // `src/M2Server/Player/PlayCloneObject.cs:14` `Dir = GetBackDir(playObject.Dir)` 写的是**实体** `BaseObject.Dir`
    // ⇒ `Entity.ai.dir`（AOI 出现帧/后续 `Turn`/存档都读它）；展示表只是投影。
    // **MG-55（面① AOI/隐藏）**：`FixedHideMode = true`（oracle `PlayObject.cs:993` ctor 置位；
    // 链：BaseObject ctor `:402` false → PlayObject ctor `:993` true → 真玩家经进图序列清除
    // （`src/M2Server/Actor/BaseObject.cs:1372` 等）→ **克隆体 ctor 直 `AddMapObject` 绕过清除 ⇒ 保持 true**）。
    // 生产 AOI 门（`aoi.rs:337/357/556/2286` = oracle `:3127`/:3214 同构）据此把克隆体从
    // 旁观者视野剔除；出生 RM_TURN 自投递零帧是同一机制（golden 负向牙已有）。
    e.fixed_hide_mode = true;
    // `src/M2Server/Player/PlayCloneObject.cs:14` `Dir = GetBackDir(playObject.Dir)` 写的是**实体** `BaseObject.Dir`
    // ⇒ `Entity.ai.dir`（AOI 出现帧/后续 `Turn`/存档都读它）；展示表只是投影。
    e.ai.dir = out.dir;
    world.entities.insert(e);
    Some(CloneSpawn {
        clone_id,
        x,
        y,
        dir: out.dir,
        created: out.created,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mir2_data::pet_slave::RecallMigic;

    fn recall(hum: i32, name: &str, count: i32, level: i32) -> RecallMigic {
        RecallMigic {
            n_hum_level: hum,
            s_mon_name: name.to_string(),
            n_count: count,
            n_level: level,
        }
    }

    /// 按需改 `PetSlaveConfig`（避开 clippy `field_reassign_with_default`）。
    fn pet_cfg(edit: impl FnOnce(&mut PetSlaveConfig)) -> PetSlaveConfig {
        let mut c = PetSlaveConfig::default();
        edit(&mut c);
        c
    }

    /// 红检①（骷髅选型无 `break`）：多个命中项时取**最后一个**（`MagicManager.cs:1316-1327`）。
    #[test]
    fn skeleton_selection_keeps_last_match_no_break() {
        let cfg = pet_cfg(|c| {
            c.skeleton = "变异骷髅".into();
            c.skeleton_count = 1;
            c.skeleton_array[0] = recall(1, "骷髅A", 2, 1);
            c.skeleton_array[1] = recall(1, "骷髅B", 3, 2);
            c.skeleton_array[2] = recall(1, "骷髅C", 4, 3);
            c.skeleton_array[3] = recall(0, "", 0, 0);
        });
        let plan = mag_make_slave_plan(&cfg, 10, 3);
        assert_eq!(plan.mon_name, "骷髅C", "无 break ⇒ 最后一个命中项胜出");
        assert_eq!(plan.count, 4);
        assert_eq!(plan.exp_level, 3);
        assert_eq!(plan.make_level, 3);
    }

    /// 骷髅选型的 `nHumLevel == 0` 早停：0 之后的项不参与（oracle `break`）。
    #[test]
    fn skeleton_selection_stops_at_zero_hum_level() {
        let cfg = pet_cfg(|c| {
            c.skeleton_array[0] = recall(1, "骷髅A", 2, 1);
            c.skeleton_array[1] = recall(0, "", 0, 0);
            c.skeleton_array[2] = recall(1, "骷髅C", 4, 3);
        });
        let plan = mag_make_slave_plan(&cfg, 99, 1);
        assert_eq!(plan.mon_name, "骷髅A");
        assert_eq!(plan.count, 2);
    }

    /// 神兽选型**有** `break`（取第一个命中），并保留 `nExpLevel>4` 的 Dragon 名拼接。
    #[test]
    fn sinsu_selection_breaks_on_first_match() {
        let cfg = pet_cfg(|c| {
            c.dragon = "神兽".into();
            c.dragon_count = 1;
            c.dragon_array[0] = recall(1, "神兽A", 2, 1);
            c.dragon_array[1] = recall(1, "神兽B", 3, 2);
            c.dragon_array[2] = recall(0, "", 0, 0);
        });
        let plan = mag_make_sinsu_slave_plan(&cfg, 10, 3);
        assert_eq!(plan.mon_name, "神兽A", "有 break ⇒ 第一个命中项胜出");
        assert_eq!(plan.count, 2);
        assert_eq!(plan.exp_level, 1);
        assert_eq!(
            plan.make_level, 3,
            "oracle 传 userMagic.Level（nMakeLevel 算了不用）"
        );
    }

    /// 神兽选型无命中：回 `Config.Dragon`/`DragonCount`；`nExpLevel>4` 拼后缀。
    #[test]
    fn sinsu_selection_falls_back_to_dragon_name() {
        let cfg = pet_cfg(|c| {
            c.dragon = "神兽".into();
            c.dragon_count = 7;
            c.dragon_array[0] = recall(0, "", 0, 0);
        });
        let plan = mag_make_sinsu_slave_plan(&cfg, 10, 5);
        assert_eq!(plan.mon_name, "神兽5", "exp_level=5 ⇒ Dragon + ((5/4)+4)=5");
        assert_eq!(plan.count, 7);
    }

    /// 精灵：`nMaxMob` 恒 1、`SlaveExpLevel = SlaveMakeLevel = userMagic.Level`。
    #[test]
    fn angel_uses_magic_level_for_both() {
        let cfg = PetSlaveConfig::default();
        let plan = mag_make_angel_slave_plan(&cfg, 2);
        assert_eq!(plan.mon_name, cfg.angel);
        assert_eq!(plan.count, 1);
        assert_eq!(plan.exp_level, 2);
        assert_eq!(plan.make_level, 2);
    }

    /// 上限门：`SlaveList.Count < nMaxMob` 才放行（`BaseObject.cs:1185`）。
    #[test]
    fn make_slave_gate_is_strictly_less() {
        assert!(make_slave_gate(0, 1));
        assert!(!make_slave_gate(1, 1), "count == nMaxMob ⇒ 拒绝");
        assert!(!make_slave_gate(2, 1));
        assert!(make_slave_gate(4, 5));
        assert!(!make_slave_gate(5, 5));
    }

    /// `RM_10401` 门（`BaseObject.cs:1979-1994`）。
    #[test]
    fn check_server_make_slave_blocks_only_on_pending() {
        assert!(!check_server_make_slave(false));
        assert!(check_server_make_slave(true));
    }

    /// `RecallSlave` 选靶：普通名区分大小写、从末尾往前；Dragon 模式匹配 `Dragon`/`Dragon1`。
    #[test]
    fn recall_slave_target_scans_from_tail() {
        let slaves = vec![
            (1, "神兽".to_string()),
            (2, "骷髅".to_string()),
            (3, "神兽1".to_string()),
        ];
        assert_eq!(
            recall_slave_target(&slaves, "骷髅", "神兽", "神兽1"),
            Some(2)
        );
        // 末尾优先：两个同名时取靠后的那个。
        let dup = vec![(1, "骷髅".to_string()), (2, "骷髅".to_string())];
        assert_eq!(recall_slave_target(&dup, "骷髅", "神兽", "神兽1"), Some(2));
        // Dragon 模式：匹配 Dragon 或 Dragon1，末尾优先（神兽1 在神兽之后）。
        assert_eq!(
            recall_slave_target(&slaves, "神兽", "神兽", "神兽1"),
            Some(3)
        );
        // 无匹配 ⇒ None。
        assert_eq!(recall_slave_target(&slaves, "天使", "神兽", "神兽1"), None);
    }

    /// `SpaceMoveGetRandXY`：起点可走 ⇒ 不抽任何数（`BaseObject.cs:1067-1071`）。
    #[test]
    fn space_move_returns_start_without_rng_when_walkable() {
        let mut rng = RandomNumber::with_seed(7);
        let before = rng.random_below(1000);
        let mut rng2 = RandomNumber::with_seed(7);
        let got = space_move_get_rand_xy(&mut rng2, 300, 300, 5, 5, |_, _| true);
        assert_eq!(got, Some((5, 5)));
        // 同种子的下一抽应与「先抽一次再抽一次」的路径不同：这里直接断言未消费。
        let _ = before;
        let next_via_loop = rng2.random_below(1000);
        let mut rng3 = RandomNumber::with_seed(7);
        let expected = rng3.random_below(1000);
        assert_eq!(
            next_via_loop, expected,
            "起点可走 ⇒ SpaceMoveGetRandXY 零取数"
        );
    }

    /// `SpaceMoveGetRandXY`：不可走时按 `x += n18` 前进直到可走（不抽数）。
    #[test]
    fn space_move_steps_by_n18_when_blocked() {
        let mut rng = RandomNumber::with_seed(1);
        // 300x300 ⇒ n18=10、n1C=50；只在 x >= 25 时放行。
        let got = space_move_get_rand_xy(&mut rng, 300, 300, 5, 5, |x, _| x >= 25);
        assert_eq!(got, Some((25, 5)));
    }

    /// `World::make_slave_adopt` 落尾：master/is_slave/royalty/levels/HP 补半/入表。
    #[test]
    fn make_slave_adopt_writes_oracle_tail() {
        let mut w = World::new(32, 32);
        let caster = w.add_entity(crate::EntitySpawn::new(0, "主人".to_string(), 10, 10));
        let mon = {
            let mut e = crate::EntitySpawn::new(0, "变异骷髅".to_string(), 11, 9);
            e.race = crate::entity::ACTOR_RACE_MONSTER;
            e.hp = 30;
            e.max_hp = 100;
            w.add_entity(e)
        };
        w.clock_ms = 5_000;
        assert!(w.make_slave_adopt(caster, mon, 3, 4, 86_400));
        let m = w.entities.get(mon).unwrap();
        assert_eq!(m.master, Some(caster));
        assert!(m.is_slave);
        assert_eq!(m.slave_make_level, 3);
        assert_eq!(m.slave_exp_level, 4);
        assert_eq!(m.master_royalty_tick, 5_000 + 86_400_000);
        // `RecalcAbilitys`（`BaseObject.Abil.cs:30/67`）：宝宝离开 ctor 的 0 ⇒ 1（AddAbil 空）。
        assert_eq!(m.anti_magic, 1, "宝宝召唤走 RecalcAbilitys ⇒ anti_magic=1");
        // `ApplySlaveLevelAbilitys`（race=80、exp=4）：
        // `MaxHP = _MIN(100 + 60*4, 100 + round(100*0.15)*4) = _MIN(340, 160) = 160`
        // ⇒ HP 补半 `30 + (160-30)/2 = 95`（旧实现按 no-op 会给 65）。
        assert_eq!(m.max_hp, 160, "宝宝级 MaxHP（非三类支）");
        assert_eq!(m.hp, 95, "HP 补半用改过的 MaxHP");
        assert_eq!(w.entities.get(caster).unwrap().slave_list, &vec![mon]);
        assert_eq!(w.slave_count(caster), 1);
    }

    /// HP 已满且 `SlaveExpLevel == 0`（`MaxHP` 不变）⇒ 不补（oracle `if (HP < MaxHP)`）。
    #[test]
    fn make_slave_adopt_keeps_full_hp() {
        let mut w = World::new(32, 32);
        let caster = w.add_entity(crate::EntitySpawn::new(0, "主人".to_string(), 10, 10));
        let mon = {
            let mut e = crate::EntitySpawn::new(0, "怪".to_string(), 11, 9);
            e.race = crate::entity::ACTOR_RACE_MONSTER;
            e.hp = 100;
            e.max_hp = 100;
            w.add_entity(e)
        };
        // exp=0 ⇒ `ApplySlaveLevelAbilitys` 的 `MaxHP` 不变（非三类支 `chp = 100 + 15*0`）。
        assert!(w.make_slave_adopt(caster, mon, 1, 0, 1));
        assert_eq!(w.entities.get(mon).unwrap().max_hp, 100);
        assert_eq!(w.entities.get(mon).unwrap().hp, 100);
    }

    /// `ApplySlaveLevelAbilitys` **非三类支**（`BaseObject.Abil.cs:151-167`，`Master != null`）：
    /// `DC` 高字节 `+= 2*SlaveExpLevel`、`MaxHP = _MIN(Abil.MaxHP + 60*exp, Abil.MaxHP + round(Abil.MaxHP*0.15)*exp)`。
    #[test]
    fn make_slave_adopt_applies_slave_level_abilitys_else_branch() {
        let mut w = World::new(32, 32);
        let caster = w.add_entity(crate::EntitySpawn::new(0, "主人".to_string(), 10, 10));
        let mon = {
            let mut e = crate::EntitySpawn::new(0, "怪".to_string(), 11, 9);
            e.race = crate::entity::ACTOR_RACE_MONSTER; // 80 ≥ Animal(50)
            e.hp = 100;
            e.max_hp = 100;
            e.dc = i32::from(make_word_u16(5, 15)); // DC=5，MaxDC=15
            w.add_entity(e)
        };
        assert!(w.make_slave_adopt(caster, mon, 3, 4, 1));
        let m = w.entities.get(mon).unwrap();
        // 高字节 = 15 + 2*4 = 23（低字节不变）。
        assert_eq!(m.dc, i32::from(make_word_u16(5, 23)), "DC 高字节 +2*exp");
        // `round(100*0.15) = 15`（精确）⇒ chp = 100 + 15*4 = 160；上界 100 + 240 = 340。
        assert_eq!(m.max_hp, 160);
        assert_eq!(m.hp, 100 + (160 - 100) / 2);
    }

    /// `Math.Round(double)` 是**银行家舍入**（`MidpointRounding.ToEven`）：`round(110*0.15) =
    /// round(16.5) = 16`（不是 17）。`MaxHP = 110 + 16*1 = 126`（若按四舍五入会得 127）。
    #[test]
    fn make_slave_adopt_uses_bankers_rounding() {
        let mut w = World::new(32, 32);
        let caster = w.add_entity(crate::EntitySpawn::new(0, "主人".to_string(), 10, 10));
        let mon = {
            let mut e = crate::EntitySpawn::new(0, "怪".to_string(), 11, 9);
            e.race = crate::entity::ACTOR_RACE_MONSTER;
            e.hp = 110;
            e.max_hp = 110;
            w.add_entity(e)
        };
        assert!(w.make_slave_adopt(caster, mon, 1, 1, 1));
        assert_eq!(w.entities.get(mon).unwrap().max_hp, 126);
    }

    /// `Race < ActorRace.Animal(50)` ⇒ `ApplySlaveLevelAbilitys` 不跑（oracle `:85-88` 的门）。
    #[test]
    fn make_slave_adopt_skips_slave_level_abilitys_below_animal() {
        let mut w = World::new(32, 32);
        let caster = w.add_entity(crate::EntitySpawn::new(0, "主人".to_string(), 10, 10));
        let mon = {
            let mut e = crate::EntitySpawn::new(0, "NPC".to_string(), 11, 9);
            e.race = 49; // < Animal
            e.hp = 100;
            e.max_hp = 100;
            e.dc = i32::from(make_word_u16(5, 15));
            w.add_entity(e)
        };
        assert!(w.make_slave_adopt(caster, mon, 3, 4, 1));
        let m = w.entities.get(mon).unwrap();
        assert_eq!(m.max_hp, 100, "门不过 ⇒ MaxHP 不动");
        assert_eq!(m.dc, i32::from(make_word_u16(5, 15)), "门不过 ⇒ DC 不动");
        assert_eq!(m.hp, 100);
    }

    /// 变异骷髅（race=100）：`ApplySlaveLevelAbilitys` 三类支（DC/MaxHP 公式）+ `WhiteSkeleton.RecalcAbilitys`
    /// 的 `NextHitTime/WalkSpeed/WalkTick`（`WhiteSkeleton.cs:21-27`）。
    #[test]
    fn make_slave_adopt_white_skeleton_branch_and_speed() {
        let mut w = World::new(32, 32);
        let caster = w.add_entity(crate::EntitySpawn::new(0, "主人".to_string(), 10, 10));
        let mon = {
            let mut e = crate::EntitySpawn::new(0, "变异骷髅".to_string(), 11, 9);
            e.race = crate::entity::ACTOR_RACE_WHITE_SKELETON;
            e.hp = 100;
            e.max_hp = 100;
            e.dc = i32::from(make_word_u16(5, 15));
            w.add_entity(e)
        };
        w.clock_ms = 7_000;
        assert!(w.make_slave_adopt(caster, mon, 3, 2, 1));
        let m = w.entities.get(mon).unwrap();
        // 高字节 = round(15 + 3*(0.3+0.2)*2) = round(18) = 18。
        assert_eq!(m.dc, i32::from(make_word_u16(5, 18)));
        // MaxHP = 100 + round(100*0.5)*2 = 200。
        assert_eq!(m.max_hp, 200);
        assert_eq!(m.hp, 100 + (200 - 100) / 2);
        assert_eq!(m.ai.next_hit_time, 3000 - 3 * 600);
        assert_eq!(m.ai.walk_speed, 1200 - 3 * 250);
        assert_eq!(m.ai.walk_tick, 7_000 + 2000);
    }

    /// 神兽跟随形态（race=113）：`ElfMonster.RecalcAbilitys`→`ResetElfMon` 只改 `WalkSpeed`/`WalkTick`
    /// （`ElfMonster.RecalcAbilitys`，`ElfMonster.cs:31-35`）；exp=0 ⇒ MaxHP/DC 不变。
    #[test]
    fn make_slave_adopt_elf_monster_speed() {
        let mut w = World::new(32, 32);
        let caster = w.add_entity(crate::EntitySpawn::new(0, "主人".to_string(), 10, 10));
        let mon = {
            let mut e = crate::EntitySpawn::new(0, "神兽".to_string(), 11, 9);
            e.race = crate::entity::ACTOR_RACE_ELF_MONSTER;
            e.hp = 100;
            e.max_hp = 100;
            e.dc = i32::from(make_word_u16(5, 15));
            w.add_entity(e)
        };
        w.clock_ms = 9_000;
        assert!(w.make_slave_adopt(caster, mon, 4, 0, 1));
        let m = w.entities.get(mon).unwrap();
        assert_eq!(m.ai.walk_speed, 500 - 4 * 50);
        assert_eq!(m.ai.walk_tick, 9_000 + 2000);
        // `ElfMonster` 不改 `NextHitTime`（保持 ctor 默认 2000）。
        assert_eq!(m.ai.next_hit_time, 2000);
        assert_eq!(m.max_hp, 100, "exp=0 ⇒ MaxHP 不变");
        assert_eq!(m.dc, i32::from(make_word_u16(5, 15)), "exp=0 ⇒ DC 不变");
    }

    /// 神兽攻击形态（race=114）：`ElfWarriorMonster.RecalcAbilitys`→`ResetElfMon` 改
    /// `NextHitTime`/`WalkSpeed`/`WalkTick`（`ElfWarriorMonster.cs:35-39,105-110`）。
    #[test]
    fn make_slave_adopt_elf_warrior_speed() {
        let mut w = World::new(32, 32);
        let caster = w.add_entity(crate::EntitySpawn::new(0, "主人".to_string(), 10, 10));
        let mon = {
            let mut e = crate::EntitySpawn::new(0, "强化神兽".to_string(), 11, 9);
            e.race = crate::entity::ACTOR_RACE_ELF_WARRIORMON;
            e.hp = 100;
            e.max_hp = 100;
            w.add_entity(e)
        };
        w.clock_ms = 11_000;
        assert!(w.make_slave_adopt(caster, mon, 3, 0, 1));
        let m = w.entities.get(mon).unwrap();
        assert_eq!(m.ai.next_hit_time, 1500 - 3 * 100);
        assert_eq!(m.ai.walk_speed, 500 - 3 * 50);
        assert_eq!(m.ai.walk_tick, 11_000 + 2000);
    }

    /// 红检②（上限/入表）：`make_slave_gate` 用 `<=` ⇒ 本用例必红。
    #[test]
    fn redcheck_gate_must_be_strict() {
        // 直接断言 oracle 语义：count==nMaxMob ⇒ false。改成 <= 会让本断言失败。
        assert!(!make_slave_gate(1, 1), "门必须是严格小于；改成 <= 即红");
    }

    /// `World::recall_slave`：找到末位同名 slave 并把它移到主人前一格。
    #[test]
    fn recall_slave_moves_tail_match_to_front() {
        let mut w = World::new(300, 300);
        let caster = {
            let mut e = crate::EntitySpawn::new(0, "主人".to_string(), 10, 10);
            e.ai.dir = crate::magic::DIR_RIGHT;
            w.add_entity(e)
        };
        let slave = {
            let mut e = crate::EntitySpawn::new(0, "骷髅".to_string(), 50, 50);
            e.race = crate::entity::ACTOR_RACE_MONSTER;
            w.add_entity(e)
        };
        assert!(w.make_slave_adopt(caster, slave, 1, 1, 1));
        let moved = w.recall_slave(caster, crate::magic::DIR_RIGHT, "骷髅", "神兽", "神兽1");
        assert_eq!(moved, Some(slave));
        let s = w.entities.get(slave).unwrap();
        assert_eq!((s.x, s.y), (11, 10), "GetFrontPosition(dir=右) ⇒ (11,10)");
    }

    /// `World::recall_slave` 无匹配 ⇒ `None` 且不消耗 RNG（oracle 循环直接结束）。
    #[test]
    fn recall_slave_no_match_is_noop() {
        fn world_with_slave() -> (World, i32) {
            let mut w = World::new(300, 300);
            w.rng = RandomNumber::with_seed(0);
            let caster = w.add_entity(crate::EntitySpawn::new(0, "主人".to_string(), 10, 10));
            let slave = {
                let mut e = crate::EntitySpawn::new(0, "骷髅".to_string(), 50, 50);
                e.race = crate::entity::ACTOR_RACE_MONSTER;
                w.add_entity(e)
            };
            assert!(w.make_slave_adopt(caster, slave, 1, 1, 1));
            (w, caster)
        }
        let (mut a, caster) = world_with_slave();
        let (mut b, _) = world_with_slave();
        assert_eq!(
            a.recall_slave(caster, crate::magic::DIR_RIGHT, "没有", "神兽", "神兽1"),
            None
        );
        // 无匹配 ⇒ 一次数都不抽：与未调用的对照 world 的下一抽相同。
        assert_eq!(a.rng.random_below(1000), b.rng.random_below(1000));
    }

    // ---- `summon_slave` 编排（构造级，用 mock spawner 代替 `RegenMonsterByName`）----------------

    /// mock 宿主：按 oracle `MakeSlave` 的入参造一只 HP<MaxHP 的怪并落库（不抽数）。
    #[derive(Default)]
    struct MockSpawner {
        last: Option<(String, i16, i16)>,
        fail: bool,
    }

    impl SlaveSpawner for MockSpawner {
        fn spawn(
            &mut self,
            world: &mut World,
            _rng: &mut RandomNumber,
            _map_id: usize,
            name: &str,
            x: i16,
            y: i16,
        ) -> Option<i32> {
            self.last = Some((name.to_string(), x, y));
            if self.fail {
                return None;
            }
            let map_id = 0; // `World::new(32,32)` 单图；测试主人与宝宝同图。
            let mut e = crate::EntitySpawn::new(0, name.to_string(), i32::from(x), i32::from(y));
            e.race = crate::entity::ACTOR_RACE_MONSTER;
            e.map_id = map_id;
            e.hp = 40;
            e.max_hp = 100;
            Some(world.add_entity(e))
        }
    }

    fn summon_world() -> (World, i32) {
        let mut w = World::new(32, 32);
        let caster = {
            let mut e = crate::EntitySpawn::new(0, "主人".to_string(), 10, 10);
            e.race = crate::entity::ACTOR_RACE_PLAY;
            e.level = 20;
            e.ai.dir = crate::magic::DIR_RIGHT;
            w.add_entity(e)
        };
        (w, caster)
    }

    /// 骷髅召唤：选型 + 前排位置 + 落尾（master/royalty/HP 补半/入表）。
    #[test]
    fn summon_slave_skeleton_end_to_end() {
        let (mut w, caster) = summon_world();
        let cfg = pet_cfg(|c| {
            c.skeleton = "变异骷髅".into();
            c.skeleton_count = 1;
            c.skeleton_array[0] = recall(10, "强化骷髅", 1, 2);
        });
        let mut sp = MockSpawner::default();
        w.clock_ms = 1_000;
        let out = summon_slave(
            &mut w,
            caster,
            crate::magic::DIR_RIGHT,
            SKILL_SKELLETON,
            3,
            &cfg,
            &mut sp,
        );
        let SummonOutcome::Spawned(mon) = out else {
            panic!("应召唤成功，得 {out:?}");
        };
        assert_eq!(
            sp.last,
            Some(("强化骷髅".to_string(), 11, 10)),
            "RegenMonsterByName 用 GetFrontPosition(dir=右)=(11,10)"
        );
        let m = w.entities.get(mon).unwrap();
        assert_eq!(m.master, Some(caster));
        assert!(m.is_slave);
        assert_eq!(m.slave_make_level, 3);
        assert_eq!(m.slave_exp_level, 2, "SkeletonArray 的 nLevel 覆盖初值");
        assert_eq!(
            m.master_royalty_tick,
            1_000 + i64::from(mir2_data::pet_slave::DEFAULT_ROYALTY_SEC) * 1000
        );
        // `ApplySlaveLevelAbilitys`（mock race=80、exp=2）：`MaxHP = _MIN(100+120, 100+15*2) = 130`
        // ⇒ HP 补半 `40 + (130-40)/2 = 85`。
        assert_eq!(m.max_hp, 130);
        assert_eq!(m.hp, 85, "HP 补半用宝宝级 MaxHP");
    }

    /// 上限门：已有 1 只、`nCount=1` ⇒ 第二次召唤被拒（且不调 spawner）。
    #[test]
    fn summon_slave_rejected_when_slave_list_full() {
        let (mut w, caster) = summon_world();
        let cfg = PetSlaveConfig::default();
        let mut sp = MockSpawner::default();
        assert!(matches!(
            summon_slave(
                &mut w,
                caster,
                crate::magic::DIR_RIGHT,
                SKILL_SKELLETON,
                1,
                &cfg,
                &mut sp
            ),
            SummonOutcome::Spawned(_)
        ));
        sp.last = None;
        let out = summon_slave(
            &mut w,
            caster,
            crate::magic::DIR_RIGHT,
            SKILL_SKELLETON,
            1,
            &cfg,
            &mut sp,
        );
        assert_eq!(out, SummonOutcome::Rejected);
        assert!(sp.last.is_none(), "门拒 ⇒ 不调 RegenMonsterByName");
    }

    /// 神兽回召分支：spawner 失败 ⇒ `RecallSlave(plan.mon_name)`（骷髅无此分支）。
    #[test]
    fn summon_slave_sinsu_falls_back_to_recall() {
        let (mut w, caster) = summon_world();
        let cfg = pet_cfg(|c| {
            c.dragon = "神兽".into();
            c.dragon_array[0] = recall(10, "神兽", 1, 1);
        });
        // 先真召一只（spawner 成功），作为回召目标。
        let mut ok = MockSpawner::default();
        let SummonOutcome::Spawned(slave) = summon_slave(
            &mut w,
            caster,
            crate::magic::DIR_RIGHT,
            SKILL_SINSU,
            1,
            &cfg,
            &mut ok,
        ) else {
            panic!("首次神兽召唤应成功");
        };
        // 把目标挪远，再用失败的 spawner 触发回召。
        w.entities.transform_mut(slave).unwrap().x = 20;
        w.entities.transform_mut(slave).unwrap().y = 20;
        let mut fail = MockSpawner {
            fail: true,
            ..Default::default()
        };
        let out = summon_slave(
            &mut w,
            caster,
            crate::magic::DIR_RIGHT,
            SKILL_SINSU,
            1,
            &cfg,
            &mut fail,
        );
        assert_eq!(
            out,
            SummonOutcome::Recalled(Some(slave)),
            "神兽 null ⇒ RecallSlave"
        );
        let s = w.entities.get(slave).unwrap();
        assert_eq!((s.x, s.y), (11, 10), "回召到主人前排");
    }

    // ---- 装载后**新增可达**路径：`RecallSlave` → `SpaceMoveGetRandXY` 移位支（R 级：RNG 流水） ----
    //
    // 触发条件（oracle 与 Rust 同构）：魔号 30（`SKILL_SINSU`）且 `MakeSlave` 返回 null
    // （宝宝数已满 `SlaveList.Count >= nMaxMob`，或宿主 `RegenMonsterByName` 失败）**且**
    // 主人正前方 `(fx,fy)` 是墙格。装载前每格皆 `Walk` ⇒ `CanWalk(fx,fy,true)` 恒真 ⇒
    // **首轮返回、零抽数**；装载后进移位支 ⇒ 消耗 `world.rng` 且落点变。
    //
    // 逐行同构核对（本次在 9121f5936 上复读行号）：
    //
    // | oracle | 语义 | Rust（`crates/world-bevy/src/slave.rs`） |
    // |---|---|---|
    // | `BaseObject.RecallSlave`（`BaseObject.cs:1850-1876`） | `GetFrontPosition` → `nFlag=(sSlaveName==Config.Dragon, OrdinalIgnoreCase)?1:-1` → 从 `SlaveList` **末尾往前**找（Dragon 模式匹配 `Dragon`/`Dragon1`，普通名匹配 `sSlaveName`）→ `SpaceMove(Envir.MapName, nX, nY, 1)` | `World::recall_slave`（`slave.rs:432`）+ `recall_slave_target`（`:362`）|
    // | `BaseObject.GetFrontPosition`（`:977-1038`） | 按 `Dir` 取前一格；越界时**原样保留**（clamp） | `magic::front_position`（`crates/world-bevy/src/magic.rs:963-989`）|
    // | `BaseObject.SpaceMove`（`:1103-1166`）本地图支 | `tempX/tempY = 正前方`；`SpaceMoveGetRandXY(Envir, ref tempX, ref tempY)` 成功 ⇒ `CurrX/Y = tempX/tempY` + `AddMapObject`；失败 ⇒ 回滚 | `recall_slave`（`:653-684`）：`found?`（失败 ⇒ `None`）；成功才 `move_object` 并回填实体 `x/y/map_id` |
    // | `BaseObject.SpaceMoveGetRandXY`（`:1040-1096`） | `n18 = Width<80 ? 3 : 10`；`n1C = Height<150 ? (Height<50 ? 2 : 15) : 50`；循环首行 `CanWalk(nX,nY,true)` 命中即返回；`nX < Width-n1C-1` ⇒ `nX += n18`，否则 `nX = Random(Width)`，且 `nY` 同段推进/`Random(Height)`；`n14++ >= 201` 放弃 | `crate::space_move::space_move_get_rand_xy`（`crates/world-bevy/src/space_move.rs:23`）逐句同构（含**自增后**判 201；2026-10-17 由 slave.rs 迁入独立模块）|
    // | `Envirnoment.CanWalk(x,y,true)`（`Envirnoment.cs:442-486`） | `cellSuccess && cellInfo.Valid`（`boFlag=true` 不查格上对象） | `map.get_cell_info(x,y).1`（`map.rs:630`）：**界内且 `valid()`** 才返回 `true`，与 oracle 的 `success` 同义 |
    //
    // 取数式：oracle `M2Share.RandomNumber.Random(Width/Height)` = `.NET Random.Next(int)` =
    // Rust `RandomNumber::random_below(width/height)`。
    // **首轮成功 ⇒ 不进移位支**：两边都是循环首行判 `CanWalk`，命中即返回 ⇒ 零抽数。
    //
    // 期望值**独立复算**（不引用实现）：按 .NET Framework `System.Random(int)` 的
    // Knuth 减法算法 + 上述 oracle 顺序，seed=42 的 `Next(10)` 序列 = `[6, 1, 1, 5, …]`。
    // ⇒ 10x10 图（`n18=3`、`n1C=2`）从 `(2,8)` 起、`(2,8)/(5,8)/(8,8)` 为墙时：
    //   probe (2,8) 墙 → x=5；probe (5,8) 墙 → x=8；probe (8,8) 墙 →
    //   `8 < 10-2-1=7` 假 ⇒ `x = Next(10) = 6`（第 1 抽）；`8 < 7` 假 ⇒ `y = Next(10) = 1`（第 2 抽）；
    //   probe (6,1) 可走 ⇒ 落点 `(6,1)`；第 3 抽 = `1`（序列第 3 项）。

    /// 10x10 世界：主人 `(1,8)`（面朝右 ⇒ 正前方 `(2,8)`）+ 已在 `SlaveList` 的神兽宝宝 `(0,0)`。
    /// `walls` 中的格子置 `LowWall`，其余保持默认 `Walk`。
    fn wall_recall_world(walls: &[(i32, i32)]) -> (World, i32, i32) {
        let mut w = World::new(10, 10);
        let caster = {
            let mut e = crate::EntitySpawn::new(0, "主人".to_string(), 1, 8);
            e.race = crate::entity::ACTOR_RACE_PLAY;
            e.level = 20;
            w.add_entity(e)
        };
        let slave = {
            let mut e = crate::EntitySpawn::new(0, "神兽".to_string(), 0, 0);
            e.race = crate::entity::ACTOR_RACE_MONSTER;
            w.add_entity(e)
        };
        w.entities
            .get_mut(caster)
            .unwrap()
            .slave
            .slave_list
            .push(slave);
        for &(x, y) in walls {
            assert!(
                w.maps[0].set_map_xy_flag(x, y, false),
                "置墙角失败 ({x},{y})"
            );
        }
        (w, caster, slave)
    }

    /// **阳性（宝宝数已满）**：`gate_ok == false` ⇒ `MakeSlave` 返回 null ⇒ 神兽回召；
    /// 主人正前方是墙 ⇒ **进入移位支**，`world.rng` 逐项抽数为 oracle 期望 `[6, 1]`，落点 `(6,1)`。
    #[test]
    fn recall_shift_when_front_wall_and_slave_list_full() {
        let (mut w, caster, slave) = wall_recall_world(&[(2, 8), (5, 8), (8, 8)]);
        assert!(
            !w.maps[0].get_cell_info(2, 8).1,
            "前置：主人正前方 (2,8) 必须是墙格（否则首轮即返回）"
        );
        // `PetSlaveConfig::default()`：dragon=神兽、dragon_count=1；已有 1 只 ⇒ 门拒。
        let cfg = PetSlaveConfig::default();
        let mut sp = MockSpawner::default();
        let out = summon_slave(
            &mut w,
            caster,
            crate::magic::DIR_RIGHT,
            SKILL_SINSU,
            1,
            &cfg,
            &mut sp,
        );
        assert_eq!(
            out,
            SummonOutcome::Recalled(Some(slave)),
            "宝宝满 ⇒ MakeSlave null ⇒ RecallSlave"
        );
        assert!(sp.last.is_none(), "门拒 ⇒ 不调 RegenMonsterByName");
        let s = w.entities.get(slave).unwrap();
        assert_eq!(
            (s.x, s.y),
            (6, 1),
            "oracle 期望落点 = (Next(10)=6, Next(10)=1)"
        );
        // 前两抽已由落点逐项核过。**证「恰好 2 抽」必须看随后连续三抽**：只断第 3 抽 = 1 **不具判别力**
        // （seed=42 的 `Next(10)` 在索引 1/2/4/8/21/28/32 上都是 1 ⇒ 多抽 2 次 / 多抽 6 次的实现仍会通过；
        // 独立复验用变异实测过：落点不变、共 4 抽时旧断言全绿）。
        // `Next(10)` 序列：[6, 1, **1, 5, 1**, …] ⇒ 已耗 2 抽 ⇒ 随后三抽 = [1, 5, 1]。
        assert_eq!(
            (
                w.rng.random_below(10),
                w.rng.random_below(10),
                w.rng.random_below(10)
            ),
            (1, 5, 1),
            "恰好 2 抽：随后三抽 = [1,5,1]"
        );
    }

    /// **阳性（造怪失败）**：门放行（1 < 2）但宿主 spawner 失败 ⇒ 同样走神兽回召；
    /// `MockSpawner` 失败不抽数 ⇒ 期望与阳性①完全一致（`[6, 1]`、落点 `(6,1)`）。
    #[test]
    fn recall_shift_when_front_wall_and_spawn_fails() {
        let (mut w, caster, slave) = wall_recall_world(&[(2, 8), (5, 8), (8, 8)]);
        let cfg = pet_cfg(|c| c.dragon_count = 2); // 1 < 2 ⇒ 门放行，走到 spawner
        let mut fail = MockSpawner {
            fail: true,
            ..Default::default()
        };
        let out = summon_slave(
            &mut w,
            caster,
            crate::magic::DIR_RIGHT,
            SKILL_SINSU,
            1,
            &cfg,
            &mut fail,
        );
        assert_eq!(
            out,
            SummonOutcome::Recalled(Some(slave)),
            "spawn 失败 ⇒ MakeSlave null ⇒ RecallSlave"
        );
        assert!(
            fail.last.is_some(),
            "spawner 确实被调用（证明是失败支而非门拒）"
        );
        let s = w.entities.get(slave).unwrap();
        assert_eq!((s.x, s.y), (6, 1), "期望落点 (Next(10)=6, Next(10)=1)");
        // 同阳性①：随后三抽 = [1,5,1]（只断第 3 抽不具判别力，见上）。
        assert_eq!(
            (
                w.rng.random_below(10),
                w.rng.random_below(10),
                w.rng.random_below(10)
            ),
            (1, 5, 1),
            "恰好 2 抽：随后三抽 = [1,5,1]"
        );
    }

    /// **阴性对照**：正前方可走 ⇒ oracle `SpaceMoveGetRandXY` 首轮命中、**不进移位支、零抽数**。
    /// 落点 = 正前方 `(2,8)`；下一抽仍是 seed=42 的第 1 抽 `6`（未被消耗）。
    #[test]
    fn recall_first_round_walkable_consumes_zero_draws() {
        let (mut w, caster, slave) = wall_recall_world(&[]);
        assert!(w.maps[0].get_cell_info(2, 8).1, "前置：正前方可走");
        let cfg = PetSlaveConfig::default();
        let mut sp = MockSpawner::default();
        let out = summon_slave(
            &mut w,
            caster,
            crate::magic::DIR_RIGHT,
            SKILL_SINSU,
            1,
            &cfg,
            &mut sp,
        );
        assert_eq!(out, SummonOutcome::Recalled(Some(slave)));
        let s = w.entities.get(slave).unwrap();
        assert_eq!((s.x, s.y), (2, 8), "首轮 CanWalk 真 ⇒ 落点 = 正前方");
        // 零抽数 ⇒ 随后三抽 = seed=42 `Next(10)` 的最初三项 [6, 1, 1]（比只断第 1 项更有判别力）。
        assert_eq!(
            (
                w.rng.random_below(10),
                w.rng.random_below(10),
                w.rng.random_below(10)
            ),
            (6, 1, 1),
            "零抽数 ⇒ 随后三抽 = [6,1,1]"
        );
    }

    /// 非召唤技能 ⇒ `NotSummonSkill`（不抽数、不造怪）。
    #[test]
    fn summon_slave_ignores_other_skills() {
        let (mut w, caster) = summon_world();
        let cfg = PetSlaveConfig::default();
        let mut sp = MockSpawner::default();
        assert_eq!(
            summon_slave(
                &mut w,
                caster,
                crate::magic::DIR_RIGHT,
                SKILL_TAMMING,
                1,
                &cfg,
                &mut sp
            ),
            SummonOutcome::NotSummonSkill
        );
        assert!(sp.last.is_none());
    }

    // ---- ⑨-3 生命周期：清表 / CheckRoyalty / 主人死幽灵 / 诱惑受奴 / 色彩 -----------------------

    /// 主人 + 一只宝宝的合成世界（返回 (world, master_id, slave_id)）。
    fn slave_world(hp: u16) -> (World, i32, i32) {
        let mut w = World::new(32, 32);
        let master = {
            let mut e = crate::EntitySpawn::new(0, "主人".to_string(), 10, 10);
            e.race = crate::entity::ACTOR_RACE_PLAY;
            w.add_entity(e)
        };
        let slave = {
            let mut e = crate::EntitySpawn::new(0, "变异骷髅".to_string(), 11, 10);
            e.race = crate::entity::ACTOR_RACE_MONSTER;
            e.master = Some(master);
            e.is_slave = true;
            e.hp = hp;
            e.max_hp = 100;
            w.add_entity(e)
        };
        w.entities
            .get_mut(master)
            .unwrap()
            .slave
            .slave_list
            .push(slave);
        (w, master, slave)
    }

    /// `CheckRoyalty` 到期：从主人表移除 + `Master=null` + `HP/=10`（`MonsterObject.cs:374-383`）。
    #[test]
    fn check_royalty_removes_and_halves_hp() {
        let (mut w, master, slave) = slave_world(90);
        w.clock_ms = 20_000; // > 10s 门；> MasterRoyaltyTick=0（未设）
        check_royalty(&mut w, slave);
        assert!(w.entities.get(master).unwrap().slave_list.is_empty());
        let s = w.entities.get(slave).unwrap();
        assert_eq!(s.master, None);
        assert_eq!(s.hp, 9, "HP/10");
    }

    /// `CheckRoyalty` 10s 门未到 ⇒ 不做任何事（也不刷新 `CheckRoyaltyTick`）。
    #[test]
    fn check_royalty_respects_interval() {
        let (mut w, master, slave) = slave_world(90);
        w.clock_ms = 5_000;
        w.entities.get_mut(slave).unwrap().ai.check_royalty_tick = 0;
        check_royalty(&mut w, slave); // now - 0 = 5000 ≤ 10000 ⇒ 早退
        assert_eq!(w.entities.get(master).unwrap().slave_list.len(), 1);
        assert_eq!(w.entities.get(slave).unwrap().master, Some(master));
    }

    /// 神之祈祷窗口内且 `SlaveExpLevel < 5` ⇒ `MasterRoyaltyTick=0` ⇒ 立即叛变
    /// （`MonsterObject.cs:370-372`）。
    #[test]
    fn check_royalty_spirit_window_forces_zero_deadline() {
        let (mut w, master, slave) = slave_world(50);
        w.clock_ms = 20_000;
        let now = w.clock_ms;
        let s = w.entities.get_mut(slave).unwrap();
        s.slave.slave_exp_level = 3;
        s.slave.master_royalty_tick = now + 1_000_000; // 未到期
        s.ai.check_royalty_tick = 0;
        w.spirit_mutiny_tick = now + 60_000; // 窗口未过期
        check_royalty(&mut w, slave);
        assert!(w.entities.get(master).unwrap().slave_list.is_empty());
        assert_eq!(w.entities.get(slave).unwrap().master, None);
    }

    /// 神之祈祷窗口内但 `SlaveExpLevel >= 5` ⇒ 不置零、未到期 ⇒ 不动（`< 5` 门）。
    #[test]
    fn check_royalty_spirit_window_gated_by_level() {
        let (mut w, master, slave) = slave_world(50);
        w.clock_ms = 20_000;
        let now = w.clock_ms;
        let s = w.entities.get_mut(slave).unwrap();
        s.slave.slave_exp_level = 5;
        s.slave.master_royalty_tick = now + 1_000_000;
        s.ai.check_royalty_tick = 0;
        w.spirit_mutiny_tick = now + 60_000;
        check_royalty(&mut w, slave);
        assert_eq!(w.entities.get(master).unwrap().slave_list.len(), 1);
    }

    /// `MasterTick > 0` 且超 12h ⇒ `HP=0`（`MonsterObject.cs:387-393`，诱饵到期）。
    #[test]
    fn check_royalty_master_tick_12h_kills() {
        let (mut w, master, slave) = slave_world(80);
        w.clock_ms = 100_000_000;
        let now = w.clock_ms;
        let s = w.entities.get_mut(slave).unwrap();
        s.slave.master_royalty_tick = now + 1_000_000; // 未到期
        s.slave.master_tick = now - (MASTER_MUTINY_DEATH_MS + 1);
        s.ai.check_royalty_tick = 0;
        check_royalty(&mut w, slave);
        let s = w.entities.get(slave).unwrap();
        assert_eq!(s.hp, 0, "12h 诱饵到期 ⇒ HP=0");
        assert_eq!(s.master, Some(master), "未到期 ⇒ 主人不变");
    }

    /// **D-25 牙②：MasterRoyaltyTick=0（未设）在 unix ms 钟下立即叛变**（D-24 `MonsterObject.cs:374`）。
    ///
    /// 生产钟恒为 2023 年之后的 unix ms；0 表示「未设」⇒ `now > 0` 立即到期。
    /// 若给门补 `royalty_deadline != 0 &&`，本牙必红。
    #[test]
    fn d25_royalty_zero_deadline_mutinies() {
        let now = 1_700_000_000_000i64;
        let (mut w, master, slave) = slave_world(90);
        w.clock_ms = now;
        {
            let s = w.entities.get_mut(slave).unwrap();
            assert_eq!(s.slave.master_royalty_tick, 0, "未设 deadline");
            s.ai.check_royalty_tick = 0;
        }
        assert!(now > CHECK_ROYALTY_INTERVAL, "生产域钟必须越过 10s 节拍门");
        check_royalty(&mut w, slave);
        assert!(w.entities.get(master).unwrap().slave_list.is_empty());
        let s = w.entities.get(slave).unwrap();
        assert_eq!(s.master, None);
        assert_eq!(s.hp, 9, "HP/10");

        // 对照：已设未来 deadline ⇒ 不叛变。
        let (mut w, master, slave) = slave_world(90);
        w.clock_ms = now;
        {
            let s = w.entities.get_mut(slave).unwrap();
            s.slave.master_royalty_tick = now + 1_000_000;
            s.ai.check_royalty_tick = 0;
        }
        check_royalty(&mut w, slave);
        assert_eq!(w.entities.get(master).unwrap().slave_list.len(), 1);
        assert_eq!(w.entities.get(slave).unwrap().master, Some(master));
        assert_eq!(w.entities.get(slave).unwrap().hp, 90);
    }

    /// **D-25 牙③：MasterTick=0（未入魔）在 unix ms 钟下不判死**（D-24 `MonsterObject.cs:388`）。
    ///
    /// 若把 `master_tick > 0 &&` 门去掉，`now - 0` 恒大于 12h ⇒ `HP=0`，本牙必红。
    #[test]
    fn d25_master_tick_zero_no_death() {
        let now = 1_700_000_000_000i64;
        let (mut w, _master, slave) = slave_world(80);
        w.clock_ms = now;
        {
            let s = w.entities.get_mut(slave).unwrap();
            s.slave.master_royalty_tick = now + 1_000_000; // 未到期
            s.slave.master_tick = 0; // 未入魔
            s.ai.check_royalty_tick = 0;
        }
        check_royalty(&mut w, slave);
        assert_eq!(
            w.entities.get(slave).unwrap().hp,
            80,
            "MasterTick=0 ⇒ 不判死"
        );

        // 对照：已入魔且超 12h ⇒ 判死。
        let (mut w, _master, slave) = slave_world(80);
        w.clock_ms = now;
        {
            let s = w.entities.get_mut(slave).unwrap();
            s.slave.master_royalty_tick = now + 1_000_000;
            s.slave.master_tick = now - (MASTER_MUTINY_DEATH_MS + 1);
            s.ai.check_royalty_tick = 0;
        }
        check_royalty(&mut w, slave);
        assert_eq!(w.entities.get(slave).unwrap().hp, 0);
    }

    /// 清表（`BaseObject.Base.cs:208-217`）：删死亡/幽灵/换主，保序保留合法宝宝。
    #[test]
    fn slave_list_cleanup_removes_dead_ghost_and_mismaster() {
        let mut w = World::new(32, 32);
        let master = w.add_entity(crate::EntitySpawn::new(0, "主人".to_string(), 10, 10));
        let other = w.add_entity(crate::EntitySpawn::new(0, "别人".to_string(), 12, 12));
        let mut add = |dead: bool, ghost: bool, owner: i32| {
            let mut e = crate::EntitySpawn::new(0, "宝宝".to_string(), 11, 10);
            e.race = crate::entity::ACTOR_RACE_MONSTER;
            e.death = dead;
            e.ghost = ghost;
            e.master = Some(owner);
            w.add_entity(e)
        };
        let dead = add(true, false, master);
        let ghost = add(false, true, master);
        let stray = add(false, false, other);
        let alive = add(false, false, master);
        w.entities.get_mut(master).unwrap().slave.slave_list = vec![dead, ghost, stray, alive];
        w.slave_list_cleanup(master);
        assert_eq!(w.entities.get(master).unwrap().slave_list, &vec![alive]);
    }

    /// tick 集成：死亡结算后清表把死亡宝宝从主人表里移除。
    #[test]
    fn tick_cleanup_drops_dead_slave() {
        let (mut w, master, slave) = slave_world(10);
        w.kill(slave);
        w.tick();
        assert!(
            !w.entities.get(master).unwrap().slave_list.contains(&slave),
            "死亡宝宝应在同 tick 清表后消失"
        );
    }

    /// `ProcessSlaveMutiny`：`Random(rate)==0` ⇒ 叛变（Master=null / exp=色表长 / DC×power / 速度/speed）。
    #[test]
    fn process_slave_mutiny_mutinies_on_zero_roll() {
        let (mut w, master, slave) = slave_world(100);
        {
            let s = w.entities.get_mut(slave).unwrap();
            // dc 低字节=10、高字节=20。
            s.vitals.dc = 10 | (20 << 8);
            s.ai.walk_speed = 400;
        }
        w.entities.get_mut(master).unwrap().life_cycle.death = true;
        w.entities.get_mut(master).unwrap().attribution.last_hiter = Some(slave);
        let cfg = pet_cfg(|c| {
            c.master_die_mutiny = true;
            c.master_die_mutiny_rate = 1; // Random(1) 恒 0 ⇒ 必叛变
            c.master_die_mutiny_power = 2;
            c.master_die_mutiny_speed = 2;
        });
        let out = process_slave_mutiny(&mut w, master, &cfg);
        assert_eq!(out, vec![slave]);
        let s = w.entities.get(slave).unwrap();
        assert_eq!(s.master, None);
        assert_eq!(s.slave_exp_level, 15, "SlaveColor.Length");
        assert_eq!(
            s.dc, 20,
            "oracle (ushort) 截断丢掉高字节 ⇒ 只剩 LoByte(10)*power"
        );
        assert_eq!(s.ai.walk_speed, 200, "WalkSpeed / speed");
    }

    /// `ProcessSlaveMutiny` 无 `LastHiter`：`&&` 短路 ⇒ 不抽数、全 `HP=0`。
    #[test]
    fn process_slave_mutiny_no_rng_without_last_hiter() {
        let (mut a, master_a, _) = slave_world(100);
        a.entities.get_mut(master_a).unwrap().life_cycle.death = true;
        let cfg = pet_cfg(|c| {
            c.master_die_mutiny = true;
            c.master_die_mutiny_rate = 7;
        });
        let out_a = process_slave_mutiny(&mut a, master_a, &cfg);
        assert!(out_a.is_empty(), "无 LastHiter ⇒ 无叛变");
        // 未抽数：与同种子对照世界的下一抽相同。
        let mut b = World::new(32, 32);
        assert_eq!(a.rng.random_below(1000), b.rng.random_below(1000));
    }

    /// `ProcessSlaveMutiny` 提前返回（非死亡 / 开关关）⇒ 不抽数、不置 HP。
    #[test]
    fn process_slave_mutiny_early_return() {
        let (mut w, master, slave) = slave_world(100);
        let cfg = pet_cfg(|c| {
            c.master_die_mutiny = true;
            c.master_die_mutiny_rate = 1;
        });
        assert!(process_slave_mutiny(&mut w, master, &cfg).is_empty()); // Death = false
        w.entities.get_mut(master).unwrap().life_cycle.death = true;
        let off = pet_cfg(|c| c.master_die_mutiny = false);
        assert!(process_slave_mutiny(&mut w, master, &off).is_empty());
        assert_eq!(w.entities.get(slave).unwrap().hp, 100);
    }

    /// `ProcessSlaveGhost`：`Ghost` 主人 ⇒ 逐宝宝 `MakeGhost`（末尾往前序）。
    #[test]
    fn process_slave_ghost_marks_all() {
        let mut w = World::new(32, 32);
        let master = w.add_entity(crate::EntitySpawn::new(0, "主人".to_string(), 10, 10));
        let mut mk = || {
            let mut e = crate::EntitySpawn::new(0, "宝宝".to_string(), 11, 10);
            e.race = crate::entity::ACTOR_RACE_MONSTER;
            e.master = Some(master);
            w.add_entity(e)
        };
        let s1 = mk();
        let s2 = mk();
        w.entities.get_mut(master).unwrap().slave.slave_list = vec![s1, s2];
        // 主人未幽灵 ⇒ 无动作。
        assert!(process_slave_ghost(&mut w, master).is_empty());
        w.entities.get_mut(master).unwrap().life_cycle.ghost = true;
        assert_eq!(process_slave_ghost(&mut w, master), vec![s2, s1]);
        assert!(w.entities.get(s1).unwrap().ghost);
        assert!(w.entities.get(s2).unwrap().ghost);
    }

    /// 卡 `openmir2-m3-pet-slave-masterdie-wire`：主人死 ⇒ `SendSelfDelayMsg(...,1000)`（
    /// `src/M2Server/Player/PlayObject.Base.cs:344`）⇒ **+1000ms（虚拟时钟）**才到点投递 ⇒ 倒序逐宝宝、`Random(rate)==0`
    /// 支叛变（`PlayObject.Base.cs:331-357`）。
    #[test]
    fn master_die_self_delays_1000ms_then_mutinies_in_reverse() {
        let (mut w, master, s1) = slave_world(100);
        let s2 = {
            let mut e = crate::EntitySpawn::new(0, "变异骷髅2".to_string(), 12, 10);
            e.race = crate::entity::ACTOR_RACE_MONSTER;
            e.master = Some(master);
            e.is_slave = true;
            e.hp = 100;
            e.max_hp = 100;
            e.dc = 10 | (20 << 8);
            e.ai.walk_speed = 400;
            w.add_entity(e)
        };
        for id in [s1, s2] {
            let s = w.entities.get_mut(id).unwrap();
            s.vitals.dc = 10 | (20 << 8);
            s.ai.walk_speed = 400;
        }
        w.entities.get_mut(master).unwrap().slave.slave_list = vec![s1, s2];
        // oracle `SlaveList[i].Master.LastHiter != null` 门：置个活着的命中者。
        w.entities.get_mut(master).unwrap().attribution.last_hiter = Some(s1);
        w.enable_slave_self_delay(pet_cfg(|c| {
            c.master_die_mutiny = true;
            c.master_die_mutiny_rate = 1; // Random(1) 恒 0 ⇒ 必叛变
            c.master_die_mutiny_power = 2;
            c.master_die_mutiny_speed = 2;
        }));

        w.kill(master);
        let rec = w.tick(); // clock 0 -> 200：死亡结算 + 入队
        assert!(
            rec.deaths.iter().any(|(id, ..)| *id == master),
            "死亡应已结算"
        );
        assert!(w.entities.get(master).unwrap().death);
        assert_eq!(w.self_delay_msgs.len(), 1, "Die() 尾应入队一条自投递");
        assert_eq!(w.self_delay_msgs[0].ident, RM_MASTERDIEMUTINY);
        assert_eq!(
            w.self_delay_msgs[0].deliver_at_ms,
            200 + MASTER_DIE_SELF_DELAY_MS,
            "DeliveryTime = GetTickCount() + 1000"
        );
        assert!(
            rec.slave_self_deliveries.is_empty(),
            "本 tick 未到点 ⇒ 不投递"
        );

        // 到点前 4 个 tick（200ms 步进 ⇒ clock 400/600/800/1000）仍未投递。
        for _ in 0..4 {
            let r = w.tick();
            assert!(
                r.slave_self_deliveries.is_empty(),
                "clock {} 未到点",
                r.clock_ms
            );
        }
        assert_eq!(w.clock_ms, 1_000);
        assert_eq!(
            w.entities.get(s1).unwrap().master,
            Some(master),
            "未到点不变"
        );

        // 第 5 个 tick：clock = 1200 == deliver_at ⇒ 到点（`>=` 门，与 `GetMessage` 同）。
        let r = w.tick();
        assert_eq!(r.clock_ms, 1_200);
        assert_eq!(r.slave_self_deliveries.len(), 1, "到点应投递一条");
        let d = &r.slave_self_deliveries[0];
        assert_eq!(d.ident, RM_MASTERDIEMUTINY);
        assert_eq!(d.mutinied, vec![s2, s1], "倒序遍历 SlaveList");
        assert!(w.self_delay_msgs.is_empty(), "到点后出队");
        for id in [s1, s2] {
            let s = w.entities.get(id).unwrap();
            assert_eq!(s.master, None);
            assert_eq!(s.slave_exp_level, 15, "SlaveColor.Length");
            assert_eq!(s.dc, 20, "(ushort) 截断 ⇒ 只剩 LoByte(10)*power");
            assert_eq!(s.ai.walk_speed, 200, "WalkSpeed / speed");
        }
    }

    /// 主人死但 `LastHiter == null` ⇒ `&&` 短路：不抽数、逐宝宝 `HP = 0`（else 支）。
    #[test]
    fn master_die_self_delay_else_branch_zeros_hp() {
        let (mut w, master, slave) = slave_world(100);
        w.entities.get_mut(master).unwrap().attribution.last_hiter = None;
        w.enable_slave_self_delay(pet_cfg(|c| {
            c.master_die_mutiny = true;
            c.master_die_mutiny_rate = 1;
        }));
        w.kill(master);
        w.tick(); // 死亡 tick（clock 200）
        for _ in 0..5 {
            w.tick(); // 到点 tick（clock 1200）
        }
        let s = w.entities.get(slave).unwrap();
        assert_eq!(s.hp, 0, "else 支置 HP=0");
        assert_eq!(s.master, Some(master), "未叛变 ⇒ Master 不变");
    }

    /// BUG-REPLICA 第 4 条：`MakeGhost` 后 `Ghost == true`，`SendSelfDelayMsg` 首行的 `!Ghost` 门
    /// 随即拦截 ⇒ `RM_MASTERDIEGHOST` **永不入队**（`ProcessSlaveGhost` 在 oracle 里是死代码）。
    /// 本测试同时反证「投递支本身已接线」（手工入队可触发 `ProcessSlaveGhost`）。
    #[test]
    fn master_die_ghost_self_delay_is_blocked_by_ghost_gate() {
        let (mut w, master, slave) = slave_world(100);
        w.enable_slave_self_delay(pet_cfg(|_| {}));
        // `base.MakeGhost()` 的结果（玩家 `CanReAlive == false` ⇒ `Ghost = true`）。
        w.entities.get_mut(master).unwrap().life_cycle.ghost = true;
        w.send_master_die_ghost(master);
        assert!(
            w.self_delay_msgs.is_empty(),
            "Ghost 实体不入队（oracle `if (!Ghost)` 门）"
        );
        // 反证：绕过入口门手工入队，到点后 `Operate` 支确实调 `ProcessSlaveGhost`。
        let now = w.clock_ms;
        w.self_delay_msgs.push(SelfDelayMsg {
            actor_id: master,
            ident: RM_MASTERDIEGHOST,
            w_param: 0,
            n_param1: 0,
            n_param2: 0,
            n_param3: 0,
            msg: String::new(),
            actor_ref: 0,
            deliver_at_ms: now,
            enqueue_seq: 0,
            priority: MESSAGE_PRIORITY_LOWEST,
        });
        let r = w.tick();
        assert_eq!(r.slave_self_deliveries.len(), 1);
        assert_eq!(r.slave_self_deliveries[0].ghosted, vec![slave]);
        assert!(w.entities.get(slave).unwrap().ghost);
    }

    /// **P3-B3 must_fix 6**：`BaseObject.Message.cs:34` 的 `SendMsg` 同样有 `if (boSend && !Ghost)`
    /// ⇒ [`World::send_msg_now`]（即时入队）对 Ghost 实体不入队（与 `SendSelfDelayMsg` 的 `:190` 同门）。
    #[test]
    fn send_msg_now_is_blocked_by_ghost_gate() {
        let (mut w, _master, slave) = slave_world(100);
        w.entities.get_mut(slave).unwrap().life_cycle.ghost = true;
        w.send_msg_now(slave, RM_MAKEHOLYSEIZEMODE, 1000, 0, 0, 0);
        assert!(w.self_delay_msgs.is_empty(), "Ghost 实体不入队（`:80`）");
        // 对照：非 Ghost 照常入队（投递时刻 = 当前时钟）。
        w.entities.get_mut(slave).unwrap().life_cycle.ghost = false;
        w.send_msg_now(slave, RM_MAKEHOLYSEIZEMODE, 1000, 0, 0, 0);
        assert_eq!(w.self_delay_msgs.len(), 1);
        assert_eq!(w.self_delay_msgs[0].deliver_at_ms, w.clock_ms);
        assert_eq!(w.self_delay_msgs[0].w_param, 1000);
    }

    // ═════ PR-1：自延时泵的 oracle 语义（`GetMessage` + .NET `PriorityQueue`，每 actor 独立）═════
    //
    // oracle `BaseObject.Message.cs:334-378`：`TryDequeue` 取堆根；未到点 ⇒ 以 `Lowest`
    // **重新入队**并 `return false`（只结束本次泵）。队列是**四叉堆（.NET 8 `Arity=4`）**；
    // 堆**不稳定**：重入队
    // 后该项不再位于根，下一次泵会先投递堆中其它已到点项。`MsgQueue` 每 actor 一把
    // （`ActorEntity.cs:21`）。以下逐 tick 期望来自 net8.0 实测（`/e/tmp/pr1-oracle-sim/Program.cs`，
    // runtime 8.0.26）；每个用例头部的「实测」行即模拟器输出。

    fn delay_entity(w: &mut World, name: &str) -> i32 {
        let mut e = crate::EntitySpawn::new(0, name.to_string(), 10, 10);
        e.race = crate::entity::ACTOR_RACE_MONSTER;
        w.add_entity(e)
    }

    /// 某 actor 当前**堆数组序**的 `n_param1`（诊断；= .NET `UnorderedItems` 序）。
    fn queue_order(w: &World, actor_id: i32) -> Vec<i32> {
        w.self_delay_msgs
            .iter()
            .filter(|m| m.actor_id == actor_id)
            .map(|m| m.n_param1)
            .collect()
    }

    /// 某 actor 当前堆数组序的到点时刻（用延时区分各项）。
    fn queue_due(w: &World, actor_id: i32) -> Vec<i64> {
        w.self_delay_msgs
            .iter()
            .filter(|m| m.actor_id == actor_id)
            .map(|m| m.deliver_at_ms)
            .collect()
    }

    /// 实测（两项，入队序 A(+1000)、B(0)）：
    /// `tick1 不投，remaining B,A；tick2 投 B；tick3 不投；t=1000 投 A`。
    ///
    /// tick1 的「不投」是**本次泵**内遇未到点即停；B 在 tick2 被投是 .NET 堆重排的结果，
    /// **不是**跨 tick 的持久阻塞。
    #[test]
    fn pr1_a_head_not_due_blocks_later_due_item() {
        let mut w = World::new(16, 16);
        let a = delay_entity(&mut w, "a");
        w.clock_ms = 0;
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 1, 1000);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 2, 0);
        // tick1：根 A 未到点 ⇒ 出队、以 Lowest 重入队、结束本次泵。
        let outs = w.deliver_self_delay_msgs();
        assert!(outs.is_empty(), "tick1：未到点 ⇒ 本次泵不投任何消息");
        assert_eq!(w.self_delay_msgs.len(), 2, "两项都还在队列");
        assert_eq!(
            queue_order(&w, a),
            vec![2, 1],
            ".NET 堆：重入队后 A 不再位于根（remaining B,A）"
        );
        // tick2：根已是 B（已到点）⇒ 投 B；A 仍未到点 ⇒ 再停。
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(
            outs.len(),
            1,
            "tick2 必须投 B（跨 tick 持久阻塞是错误语义）"
        );
        assert_eq!(outs[0].mag_healing, Some(2));
        // tick3：只剩未到点的 A ⇒ 不投。
        assert!(w.deliver_self_delay_msgs().is_empty(), "tick3 不投");
        // t=1000：A 到点。
        w.clock_ms = 1000;
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 1);
        assert_eq!(outs[0].mag_healing, Some(1), "t=1000 投 A");
        assert!(w.self_delay_msgs.is_empty());
    }

    /// 实测（两项）：tick2 投**尾项** B。
    #[test]
    fn pr1_two_items_tick2_delivers_tail() {
        let mut w = World::new(16, 16);
        let a = delay_entity(&mut w, "a");
        w.clock_ms = 0;
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 1, 1000);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 2, 0);
        let seq: Vec<Vec<i32>> = (0..3)
            .map(|_| {
                w.deliver_self_delay_msgs()
                    .into_iter()
                    .map(|o| o.mag_healing.unwrap())
                    .collect()
            })
            .collect();
        assert_eq!(seq, vec![vec![], vec![2], vec![]], "tick1/2/3");
        assert_eq!(queue_order(&w, a), vec![1], "tick3 后只剩 A");
        w.clock_ms = 1000;
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 1);
        assert_eq!(outs[0].mag_healing, Some(1));
    }

    /// 实测（三项 A(+1000)、B(0)、C(0)）：`tick1 不投，remaining C,B,A；tick2 投 C；
    /// tick3 投 B；tick4 不投；t=1000 投 A`——**堆序，不是插入序**。
    #[test]
    fn pr1_three_items_heap_order() {
        let mut w = World::new(16, 16);
        let a = delay_entity(&mut w, "a");
        w.clock_ms = 0;
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 1, 1000);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 2, 0);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 3, 0);
        assert!(w.deliver_self_delay_msgs().is_empty(), "tick1 不投");
        assert_eq!(queue_order(&w, a), vec![3, 2, 1], "remaining C,B,A");
        let tick = |w: &mut World| -> Vec<i32> {
            w.deliver_self_delay_msgs()
                .into_iter()
                .map(|o| o.mag_healing.unwrap())
                .collect()
        };
        assert_eq!(tick(&mut w), vec![3], "tick2 投 C");
        assert_eq!(queue_order(&w, a), vec![2, 1]);
        assert_eq!(tick(&mut w), vec![2], "tick3 投 B");
        assert_eq!(queue_order(&w, a), vec![1]);
        assert!(w.deliver_self_delay_msgs().is_empty(), "tick4 不投");
        w.clock_ms = 1000;
        assert_eq!(tick(&mut w), vec![1], "t=1000 投 A");
    }

    /// PR-1c：混合优先级四叉堆（net8.0.26 实测，模拟器 `/e/tmp/impl-pr1c-oracle`）。
    ///
    /// 入队序：A/B/C = `SendSelfDelayMsg(RM_MAGHEALING, 1/2/3, 1000ms)`（`Lowest` = 255），
    /// D = `SendMsg(RM_MAKEHOLYSEIZEMODE)`（`(byte)60005 = 101`，即时）。
    /// net8 数组序 `D,B,C,A`；`pump(0) = [D]`；`pump(1000) = [C,A,B]`。
    /// 旧 2 叉实现同输入会给 `pump(1000) = [C,B,A]` ⇒ 本用例即**叉数判据**。
    #[test]
    fn pr1_mixed_priority_quaternary_heap_order() {
        let mut w = World::new(16, 16);
        let a = delay_entity(&mut w, "a");
        w.clock_ms = 0;
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 1, 1000);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 2, 1000);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 3, 1000);
        w.send_msg_now(a, RM_MAKEHOLYSEIZEMODE, 1000, 0, 0, 0);
        assert_eq!(queue_order(&w, a), vec![0, 2, 3, 1], "net8 数组序 D,B,C,A");
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 1);
        assert_eq!(outs[0].ident, RM_MAKEHOLYSEIZEMODE, "pump(0) 只投即时 D");
        assert_eq!(
            queue_order(&w, a),
            vec![3, 2, 1],
            "重入队后 net8 remaining C,B,A"
        );
        w.clock_ms = 1000;
        let seq: Vec<i32> = w
            .deliver_self_delay_msgs()
            .into_iter()
            .filter_map(|o| o.mag_healing)
            .collect();
        assert_eq!(seq, vec![3, 1, 2], "net8: pump(1000) = C,A,B");
        assert!(w.self_delay_msgs.is_empty());
    }

    /// PR-1c：≥5 条混合优先级堆序（net8.0.26 实测）。
    ///
    /// 入队序：A = `RM_DELAYMAGIC` 即时（`(byte)8021 = 85`；目标缺失 ⇒ 零效果）、
    /// B = `RM_MAGHEALING` 0ms（255）、C = `RM_MAKEHOLYSEIZEMODE` 即时（101）、
    /// D = `RM_MAGHEALING` 0ms（255）、E = `RM_MAGHEALING` 1000ms（255）。
    /// net8 数组序 `A,B,C,D,E`；`pump(0) = [A,C,D]`，remaining `B,E`；
    /// `pump(1000) = [B,E]`。若**相等也上浮**，重入队后堆变为 `E,B` ⇒ 本用例必红。
    #[test]
    fn pr1_five_item_mixed_priority_heap_order() {
        let mut w = World::new(16, 16);
        let a = delay_entity(&mut w, "a");
        w.clock_ms = 0;
        w.send_msg_now(a, RM_DELAYMAGIC, 1, 1, 0, 9999);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 2, 0);
        w.send_msg_now(a, RM_MAKEHOLYSEIZEMODE, 3, 0, 0, 0);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 4, 0);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 5, 1000);
        assert_eq!(
            queue_order(&w, a),
            vec![1, 2, 0, 4, 5],
            "net8 数组序 A,B,C,D,E"
        );
        let seq: Vec<(u16, Option<i32>)> = w
            .deliver_self_delay_msgs()
            .iter()
            .map(|o| (o.ident, o.mag_healing))
            .collect();
        assert_eq!(
            seq,
            vec![
                (RM_DELAYMAGIC, None),
                (RM_MAKEHOLYSEIZEMODE, None),
                (RM_MAGHEALING, Some(4)),
            ],
            "net8: pump(0) = A,C,D"
        );
        assert_eq!(queue_order(&w, a), vec![2, 5], "net8 remaining B,E");
        w.clock_ms = 1000;
        let seq: Vec<i32> = w
            .deliver_self_delay_msgs()
            .into_iter()
            .filter_map(|o| o.mag_healing)
            .collect();
        assert_eq!(seq, vec![2, 5], "net8: pump(1000) = B,E");
        assert!(w.self_delay_msgs.is_empty());
    }

    /// PR-1c：sift-down 在最多四个子中取**首个**严格最小者（net8.0.26 实测）。
    ///
    /// 入队序：A = `RM_DELAYMAGIC` 即时（85）、B = `RM_MAKEHOLYSEIZEMODE` 即时（101）、
    /// C = `RM_POISON` 即时（`(byte)8037 = 101`）、D = `RM_MAGHEALING` 1000ms（n=4）、
    /// E = `RM_MAGHEALING` 0ms（n=5）、F = `RM_MAGHEALING` 1000ms（n=6）。
    /// 出 A 后根的子为 `101(B)、101(C)、255(D)、255(E)`：net8 取**首个**最小 B ⇒
    /// `pump(0) = [A,B,C]`；若取**最后**最小则 `pump(0) = [A,C,B]`（本用例必红）。
    /// `pump(1000) = [E,D,F]`（net8 remaining `E,F,D`）。
    #[test]
    fn pr1_six_item_sift_down_first_min_tie() {
        let mut w = World::new(16, 16);
        let a = delay_entity(&mut w, "a");
        w.clock_ms = 0;
        w.send_msg_now(a, RM_DELAYMAGIC, 1, 1, 0, 9999);
        w.send_msg_now(a, RM_MAKEHOLYSEIZEMODE, 2, 0, 0, 0);
        w.send_msg_now(a, RM_POISON, 0, 0, 0, 0);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 4, 1000);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 5, 0);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 6, 1000);
        assert_eq!(
            queue_order(&w, a),
            vec![1, 0, 0, 4, 5, 6],
            "net8 数组序 A,B,C,D,E,F"
        );
        let idents: Vec<u16> = w
            .deliver_self_delay_msgs()
            .iter()
            .map(|o| o.ident)
            .collect();
        assert_eq!(
            idents,
            vec![RM_DELAYMAGIC, RM_MAKEHOLYSEIZEMODE, RM_POISON],
            "net8: pump(0) = A,B,C（并列 101 取首个 B）"
        );
        assert_eq!(queue_order(&w, a), vec![5, 6, 4], "net8 remaining E,F,D");
        w.clock_ms = 1000;
        let seq: Vec<i32> = w
            .deliver_self_delay_msgs()
            .into_iter()
            .filter_map(|o| o.mag_healing)
            .collect();
        assert_eq!(seq, vec![5, 4, 6], "net8: pump(1000) = E,D,F");
        assert!(w.self_delay_msgs.is_empty());
    }

    /// 两项：tick1（now=0）不投；直接推进到 t=1000 ⇒ 两项都到点，按**堆序**先 B 后 A
    /// （实测 remaining 在 tick1 后是 B,A）。
    #[test]
    fn pr1_b_advance_to_head_due_processes_both_in_order() {
        let mut w = World::new(16, 16);
        let a = delay_entity(&mut w, "a");
        w.clock_ms = 0;
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 1, 1000);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 2, 0);
        assert!(w.deliver_self_delay_msgs().is_empty(), "tick1 不投");
        w.clock_ms = 1000;
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 2, "两项都到点");
        assert_eq!(outs[0].mag_healing, Some(2), "堆根 B 先投");
        assert_eq!(outs[1].mag_healing, Some(1), "再投 A");
        assert!(w.self_delay_msgs.is_empty());
    }

    /// 到点项先投，随后未到点项成为根 ⇒ 本次泵停（它等到点后下一次泵再投）。
    #[test]
    fn pr1_c_due_head_processed_then_stop_before_not_due_tail() {
        let mut w = World::new(16, 16);
        let a = delay_entity(&mut w, "a");
        w.clock_ms = 0;
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 5, 0);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 6, 1000);
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 1, "只投到点的 5");
        assert_eq!(outs[0].mag_healing, Some(5));
        assert_eq!(w.self_delay_msgs.len(), 1, "6 未到点 ⇒ 保留");
        assert_eq!(w.self_delay_msgs.first().unwrap().n_param1, 6);
        w.clock_ms = 1000;
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 1);
        assert_eq!(outs[0].mag_healing, Some(6));
        assert!(w.self_delay_msgs.is_empty());
    }

    /// 每 actor 独立队列：A 的未到点根不影响 B 的到点项；A 自己到点后按堆序投
    /// （tick1 后 A 的队列是 B,A ⇒ 先 2 后 1）。
    #[test]
    fn pr1_d_head_block_is_per_actor() {
        let mut w = World::new(16, 16);
        let a = delay_entity(&mut w, "a");
        let b = delay_entity(&mut w, "b");
        w.clock_ms = 0;
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 1, 1000);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 2, 0);
        w.send_self_delay_msg_with(b, RM_MAGHEALING, 0, 3, 0);
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 1, "只有 B 的到点项被投");
        assert_eq!((outs[0].actor_id, outs[0].mag_healing), (b, Some(3)));
        assert_eq!(w.self_delay_msgs.len(), 2, "A 的两项都保留");
        assert!(w.self_delay_msgs.iter().all(|m| m.actor_id == a));
        w.clock_ms = 1000;
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 2);
        assert_eq!(outs[0].mag_healing, Some(2), "A 的堆根 2 先投");
        assert_eq!(outs[1].mag_healing, Some(1));
        assert!(w.self_delay_msgs.is_empty());
    }

    /// 空队列零动作（任意时钟、重复调用都不产出、不改变状态）。
    #[test]
    fn pr1_e_empty_queue_is_noop() {
        let mut w = World::new(16, 16);
        w.clock_ms = 123_456;
        assert!(w.deliver_self_delay_msgs().is_empty());
        assert!(w.deliver_self_delay_msgs_with(None).is_empty());
        assert!(w.self_delay_msgs.is_empty());
        assert!(w.pending_special_spawns.is_empty());
    }

    /// **(i) 层**：`deliver_self_delay_msgs_turns` 的**组间序**与**组内序**。
    ///
    /// 组间 = actor 首次入队序；组内 = 该 actor 本次泵的投递序；展平必须与旧扁平 API 同序
    /// （本步是纯重构）。
    #[test]
    fn self_delay_turns_keep_actor_and_inner_order() {
        let mut w = World::new(16, 16);
        let a = delay_entity(&mut w, "a");
        let b = delay_entity(&mut w, "b");
        w.clock_ms = 0;
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 1, 100);
        w.send_self_delay_msg_with(b, RM_MAGHEALING, 0, 2, 100);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 3, 200);
        w.clock_ms = 200;
        let turns = w.deliver_self_delay_msgs_turns();
        assert_eq!(turns.len(), 2, "两个 actor 各一组：{turns:?}");
        assert_eq!(turns[0].actor_id, a, "组间序 = actor 首次入队序");
        assert_eq!(turns[1].actor_id, b, "组间序 = actor 首次入队序");
        let a_vals: Vec<_> = turns[0].outcomes.iter().map(|o| o.mag_healing).collect();
        assert_eq!(a_vals, vec![Some(1), Some(3)], "组内序 = 投递序");
        let flat = flatten_self_delay_turns(turns);
        let flat_vals: Vec<_> = flat.iter().map(|o| (o.actor_id, o.mag_healing)).collect();
        assert_eq!(
            flat_vals,
            vec![(a, Some(1)), (a, Some(3)), (b, Some(2))],
            "展平 = 组间→组内（与旧扁平 API 同序）"
        );
    }

    /// 实测（四生产者、同一 actor、入队序 D200,Z500,D600,R700）：
    /// `now=0 不投；now=200 不投；now=500 投 D200；now=600 投 D600；
    ///  now=700 投 Z500 与 R700`。
    #[test]
    fn pr1_four_producers_schedule() {
        let mut w = World::new(16, 16);
        let bee = {
            let mut e = crate::EntitySpawn::new(0, "bee".to_string(), 3, 3);
            e.race = crate::special_monster::RACE_BEE_QUEEN;
            e.hp = 100;
            e.max_hp = 100;
            w.add_entity(e)
        };
        w.clock_ms = 0;
        // R04（BigHeartMonster）：RM_DELAYMAGIC 200ms（目标不存在 ⇒ 零效果）。
        w.send_self_delay_msg_full(bee, RM_DELAYMAGIC, 200, 0, 0, 9999, 200);
        // BeeQueen/SpiderHouse：RM_ZEN_BEE 500ms。
        w.send_self_delay_msg(bee, crate::special_monster::RM_ZEN_BEE, 500);
        // R07（CentipedeKingMonster）：RM_DELAYMAGIC 600ms。
        w.send_self_delay_msg_full(bee, RM_DELAYMAGIC, 600, 0, 0, 9999, 600);
        // R17（ExplosionSpider）：RM_REFMESSAGE 700ms。
        w.send_self_delay_msg_full(bee, crate::special_monster::RM_REFMESSAGE, 0, 0, 0, 0, 700);

        // now=0：根 D200 未到点 ⇒ 本次泵停；堆重排为 R700,Z500,D600,D200。
        assert!(w.deliver_self_delay_msgs().is_empty(), "now=0 不投");
        assert_eq!(w.self_delay_msgs.len(), 4);
        assert_eq!(queue_due(&w, bee), vec![700, 500, 600, 200]);
        // now=200：根是 R700（未到点）⇒ 仍不投；堆恢复为 D200,Z500,D600,R700。
        w.clock_ms = 200;
        assert!(w.deliver_self_delay_msgs().is_empty(), "now=200 不投");
        assert_eq!(queue_due(&w, bee), vec![200, 500, 600, 700]);
        // now=500：投 D200。
        w.clock_ms = 500;
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 1);
        assert_eq!(outs[0].ident, RM_DELAYMAGIC);
        assert_eq!(outs[0].delay_magic.map(|d| d.power), Some(200));
        // now=600：投 D600。
        w.clock_ms = 600;
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 1);
        assert_eq!(outs[0].delay_magic.map(|d| d.power), Some(600));
        // now=700：Z500 与 R700 都到点（堆序）；`RM_REFMESSAGE` 本层无投递效果体
        // （`_ => {}`，归 MB-6），故 outcome 只有 ZEN_BEE，但两项都必须出队。
        w.clock_ms = 700;
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 1);
        assert_eq!(outs[0].ident, crate::special_monster::RM_ZEN_BEE);
        assert!(w.self_delay_msgs.is_empty(), "Z500 与 R700 都出队");
    }

    /// 没有跨调用状态：tick1 停泵后，**同一时钟**的 tick2 必须投 B；再加一个只含
    /// 已到点项的 actor 也不受影响。
    #[test]
    fn pr1_no_cross_call_blocking() {
        let mut w = World::new(16, 16);
        let a = delay_entity(&mut w, "a");
        w.clock_ms = 0;
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 1, 1000);
        w.send_self_delay_msg_with(a, RM_MAGHEALING, 0, 2, 0);
        assert!(w.deliver_self_delay_msgs().is_empty(), "tick1 停泵");
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 1, "tick2 必须投 B（无跨调用 blocked）");
        assert_eq!(outs[0].mag_healing, Some(2));
        assert!(w.deliver_self_delay_msgs().is_empty(), "tick3 不投");
        let b = delay_entity(&mut w, "b");
        w.send_self_delay_msg_with(b, RM_MAGHEALING, 0, 3, 0);
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 1);
        assert_eq!((outs[0].actor_id, outs[0].mag_healing), (b, Some(3)));
    }

    /// R19（`FireballMonster`）：真实生产路径是 `FireballMonster.cs:41` 的 **7 参**
    /// `SendStruckDelayMsg(RM_DELAYMAGIC, …, 600)`——入**怪自己**的队列（`this`），优先级
    /// `Lowest`。8 参目标队列重载（`BaseObject.cs:912` → `RM_MAGSTRUCK`）由
    /// [`World::send_struck_delay_msg`] 建模，二者队列语义相同；**生产者接线归 MB-9**。
    /// 本用例只钉 600ms 自延时与 0ms 项的逐 tick 调度（实测：tick1 不投、tick2 投 0ms 项、
    /// tick3 不投、t=600 投 600ms 项）。
    #[test]
    fn pr1_r19_struck_delay_600_self_queue_schedule() {
        let mut w = World::new(16, 16);
        let monster = delay_entity(&mut w, "fireball");
        w.clock_ms = 0;
        // 7 参重载的等价物：入 `this` 的队列，ident = RM_DELAYMAGIC，600ms。
        w.send_self_delay_msg_full(monster, RM_DELAYMAGIC, 33, 0, 0, 9999, 600);
        w.send_self_delay_msg_with(monster, RM_MAGHEALING, 0, 9, 0);
        assert!(w.deliver_self_delay_msgs().is_empty(), "tick1 不投");
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 1);
        assert_eq!(outs[0].ident, RM_MAGHEALING, "tick2 投 0ms 项");
        assert!(w.deliver_self_delay_msgs().is_empty(), "tick3 不投");
        w.clock_ms = 600;
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 1);
        assert_eq!(outs[0].ident, RM_DELAYMAGIC, "t=600 投 600ms 项");
        assert_eq!(outs[0].delay_magic.map(|d| d.power), Some(33));
        assert!(
            w.pending_mag_struck.is_empty(),
            "7 参重载投的是 RM_DELAYMAGIC，不直接产 RM_MAGSTRUCK"
        );
    }

    /// 诱惑受奴落尾（`MagicManager.cs:753-770`）。
    #[test]
    fn tame_adopt_writes_oracle_tail() {
        let mut w = World::new(32, 32);
        let caster = {
            let mut e = crate::EntitySpawn::new(0, "道士".to_string(), 10, 10);
            e.race = crate::entity::ACTOR_RACE_PLAY;
            e.level = 10;
            w.add_entity(e)
        };
        let target = {
            let mut e = crate::EntitySpawn::new(0, "鸡".to_string(), 11, 10);
            e.race = crate::entity::ACTOR_RACE_MONSTER;
            e.hp = 100;
            e.can_re_alive = true; // 野刷怪态（`MonGen` 刷出的怪 oracle 恒 true）
            e.ai.walk_speed = 2000;
            e.ai.next_hit_time = 3000;
            e.ai.holy_seize = true;
            w.add_entity(e)
        };
        w.clock_ms = 1_000;
        let tail = w.tame_adopt(caster, target, 2, 5);
        assert!(tail.adopted);
        assert_eq!(
            tail.mongen_branch, None,
            "无 `MonGen` ⇒ 分支入口 None（oracle `MonGen == null` 零动作）"
        );
        let t = w.entities.get(target).unwrap();
        assert_eq!(t.master, Some(caster));
        assert_eq!(t.hp, 100, "原本无主 ⇒ 不 /10");
        assert_eq!(t.slave_make_level, 2);
        assert!(!t.is_slave, "诱惑不置 IsSlave（与 MakeSlave 不同）");
        assert_eq!(t.master_tick, 1_000, "MasterTick==0 ⇒ 记 now");
        assert_eq!(t.master_royalty_tick, tame_royalty_tick(10, 2, 5, 1_000));
        assert_eq!(t.ai.walk_speed, 1100, "min(2000, 1500-400)");
        assert_eq!(t.ai.next_hit_time, 1600, "min(3000, 2000-400)");
        assert!(!t.ai.holy_seize, "BreakHolySeizeMode");
        assert!(
            !t.can_re_alive,
            "`:744` 门过（术前无主+CanReAlive）⇒ 实体侧清除"
        );
        assert_eq!(w.entities.get(caster).unwrap().slave_list, &vec![target]);
    }

    /// 门过且 `MonGen` 非空 ⇒ 分支入口（表下标）随返回值交回宿主（表侧动作归
    /// `game-svr slave::apply_tame_mongen_tail`，此处只验入口与实体侧清除）。
    #[test]
    fn tame_adopt_surfaces_mongen_branch() {
        let mut w = World::new(32, 32);
        let caster = {
            let mut e = crate::EntitySpawn::new(0, "道士".to_string(), 10, 10);
            e.race = crate::entity::ACTOR_RACE_PLAY;
            e.level = 10;
            w.add_entity(e)
        };
        let target = {
            let mut e = crate::EntitySpawn::new(0, "骷髅".to_string(), 11, 10);
            e.race = crate::entity::ACTOR_RACE_MONSTER;
            e.hp = 100;
            e.can_re_alive = true;
            e.mon_gen = Some(0);
            w.add_entity(e)
        };
        w.clock_ms = 1_000;
        let tail = w.tame_adopt(caster, target, 2, 5);
        assert!(tail.adopted);
        assert_eq!(
            tail.mongen_branch,
            Some(0),
            "`MonGen != null` 支入口交回宿主"
        );
        let t = w.entities.get(target).unwrap();
        assert!(!t.can_re_alive);
        assert_eq!(t.master, Some(caster));
    }

    /// 诱惑受奴：目标已有别的 `Master` ⇒ 先 `HP/10`；`MasterTick` 已非 0 ⇒ 不覆盖。
    #[test]
    fn tame_adopt_halves_hp_and_keeps_master_tick() {
        let mut w = World::new(32, 32);
        let caster = w.add_entity(crate::EntitySpawn::new(0, "道士".to_string(), 10, 10));
        let other = w.add_entity(crate::EntitySpawn::new(0, "旧主".to_string(), 12, 12));
        let target = {
            let mut e = crate::EntitySpawn::new(0, "半兽人".to_string(), 11, 10);
            e.race = crate::entity::ACTOR_RACE_MONSTER;
            e.master = Some(other);
            e.hp = 100;
            e.master_tick = 555;
            e.can_re_alive = true; // 术前有主 ⇒ 门（`:743`）不过 ⇒ 不得清除（负例卫队）
            w.add_entity(e)
        };
        let tail = w.tame_adopt(caster, target, 3, 0);
        assert!(tail.adopted);
        let t = w.entities.get(target).unwrap();
        assert_eq!(t.hp, 10);
        assert_eq!(t.master_tick, 555);
        assert!(t.can_re_alive, "术前有主 ⇒ 门不过 ⇒ 不清除（`:743` 负例）");
        assert_eq!(tail.mongen_branch, None);
    }

    /// `MasterRoyaltyTick` 公式（`MagicManager.cs:759`）。
    #[test]
    fn tame_royalty_tick_formula() {
        // (5 + (2<<2)*5 + 20) * 60000 + 1000 = 65 * 60000 + 1000
        assert_eq!(tame_royalty_tick(10, 2, 5, 1_000), 3_901_000);
    }

    /// `GetChrColor`：NPC/宝宝色表/兜底（含 oracle latent 越界回落到兜底）。
    #[test]
    fn get_chr_color_branches() {
        let slave_color = [0xFF, 0xFE, 0x93, 0x9A];
        let mut s = crate::EntitySpawn::new(0, "宝宝".to_string(), 0, 0);
        s.race = crate::entity::ACTOR_RACE_MONSTER;
        s.master = Some(1);
        s.slave_exp_level = 2;
        s.name_color = 200;
        assert_eq!(get_chr_color(&s, &slave_color, 77), 0x93);
        // 非宝宝 ⇒ 兜底 NameColor。
        s.master = None;
        assert_eq!(get_chr_color(&s, &slave_color, 77), 200);
        // NPC ⇒ NpcNameColor。
        s.race = ACTOR_RACE_NPC;
        assert_eq!(get_chr_color(&s, &slave_color, 77), 77);
        // 宝宝但等级越色表界（oracle latent OOB）⇒ 兜底，不 panic。
        s.race = crate::entity::ACTOR_RACE_MONSTER;
        s.master = Some(1);
        s.slave_exp_level = 20;
        assert_eq!(get_chr_color(&s, &slave_color, 77), 200);
    }

    /// **⑨-2 残余判据（46 分身）**：`spawn_clone` 造玩家型克隆体并落格——名字/坐标/
    /// 朝向=`GetBackDir(主人)`/格被占/不入 `SlaveList`/**构造期恰 5 抽**（见
    /// [`consume_clone_ctor_draws`]）。
    ///
    /// 红检（改坏必红）：① `dir` 改成主人的正向 `caster_dir`（不用 `back_dir`）⇒ 朝向断言必红；
    /// ② 不 `insert` 实体（只落格）⇒ `entities.get` 必红；③ 把 `e.race` 改成 `MONSTER`
    /// ⇒ race 断言必红。
    #[test]
    fn spawn_clone_creates_player_clone_and_occupies_cell() {
        let mut w = World::new(32, 32);
        let caster = {
            let mut e = crate::EntitySpawn::new(0, "主人".to_string(), 7, 9);
            e.race = ACTOR_RACE_PLAY;
            w.add_entity(e)
        };
        w.tick(); // 让 `Enter` 生效（主人落图）。
                  // 判据用固定 seed，抽值来自 oracle（golden `Rng` + C# 调用栈），不是 Rust 自比。
        w.rng = mir2_shared::rng::RandomNumber::with_seed(46);
        let mut reference = mir2_shared::rng::RandomNumber::with_seed(46);
        let out = spawn_clone(&mut w, caster, 2).expect("主人在世界 ⇒ 应造出克隆体");
        // `Dir = GetBackDir(2)` = (2 + 4) % 8 = 6。
        assert_eq!(out.dir, 6, "PlayCloneObject.Dir = GetBackDir(主人.Dir)");
        assert_eq!((out.x, out.y), (7, 9), "坐标 = 主人坐标");
        assert!(out.created, "同格可放 ⇒ AddMapObject 成功");
        let c = w.entities.get(out.clone_id).expect("克隆体实体应存在");
        assert_eq!(c.name, CLONE_NAME);
        assert_eq!(c.race, ACTOR_RACE_PLAY, "玩家型克隆体");
        assert_eq!((c.x, c.y), (7, 9));
        // `PlayCloneObject.cs:12` 写的是实体 `BaseObject.Dir`（`Entity.ai.dir`）；
        // 只放进 `CloneSpawn.dir`/展示表会让 AOI 出现帧读实体时方向变 0（I1）。
        assert_eq!(c.ai.dir, out.dir, "Dir 必须写进实体（= GetBackDir(主人)）");
        assert_eq!(c.ai.dir, 6);
        assert!(c.add_to_mapped, "格占用成功 ⇒ AddToMaped");
        // `BaseObject.cs:442` ctor `SearchTick = GetTickCount()` + `PlayObject.cs:900` `SearchTime = 1000`：
        // 克隆体绕开 `World::add_entity`，这里必须补同一初始化，否则首扫发生在下一个 tick。
        assert_eq!(
            c.ai.search_tick, w.clock_ms,
            "克隆体 SearchTick = 创建时刻（ctor 同点）"
        );
        assert_eq!(c.ai.search_time, 1000, "玩家型 SearchTime = 1000");
        assert!(c.slave_list.is_empty(), "克隆体不入 SlaveList");
        assert!(
            w.entities.get(caster).unwrap().slave_list.is_empty(),
            "主人的 SlaveList 不被触碰"
        );
        // 格占用：同格 cell 里有该克隆体对象。
        let (cell, ok) = w.maps[0].get_cell_info(7, 9);
        assert!(ok);
        assert!(
            cell.obj_list
                .iter()
                .any(|o| o.cell_obj_id == out.clone_id && o.actor_object),
            "克隆体应进同格 obj_list"
        );
        // **构造期恰 5 抽**（seed=46 的 oracle 值 1136/629/2764/1129/974376）。
        // 原断言 `assert_eq!(w.rng.random(), fresh.random(), "构造克隆体不消费 RNG")`
        // 是 Rust 跟 Rust 比（`fresh` 是构造前 `w.rng` 的克隆）⇒ 对 oracle 无约束力，
        // 反而把"不抽"钉成预期。2026-11-21 依 golden `Rng` 与 C# ctor 调用栈更正。
        // 红检：删任一抽 ⇒ 下一次取数与参照流不等。
        let vals = [
            reference.random_below(1500),
            reference.random_below(2000),
            reference.random_below(3000),
            reference.random_below(3000),
            reference.random_below(999_999),
        ];
        assert_eq!(
            vals,
            [1136, 629, 2764, 1129, 974_376],
            "oracle ctor 链的 5 抽（seed=46）"
        );
        assert_eq!(
            w.rng.random(),
            reference.random(),
            "克隆体构造后两流同源（恰 5 抽；少/多一抽都会红）"
        );
    }

    /// **⑨-2 残余判据（46 分身）**：主人不在世界 ⇒ `None`（不造实体、不抽数）。
    #[test]
    fn spawn_clone_absent_caster_returns_none() {
        let mut w = World::new(8, 8);
        assert!(spawn_clone(&mut w, 999, 0).is_none());
    }

    // ═══════════════════════════════════════════════════════════════════════════════════════
    // 卡 `openmir2-rm-refmessage-delay-layer`（tier=R）：
    // 7 参 `SendStruckDelayMsg`（`BaseObject.Message.cs:211-228`）的入队/到点语义。
    // ═══════════════════════════════════════════════════════════════════════════════════════

    /// 情景：受击怪（`race=90` 动物）+ 命中者 + 一个**不相邻**的当前目标
    /// （让 `Struck` 的 `TargetCret != null && !GetAttackDir(...)` 门成立，抽 `Random(6)`）。
    fn refmsg_scene(race: u8) -> (World, i32, i32) {
        let mut w = World::new(16, 16);
        w.enable_refmessage_delay();
        let mut victim = crate::EntitySpawn::new(0, "victim".to_string(), 10, 10);
        victim.race = race;
        victim.hp = 70;
        victim.max_hp = 100;
        let victim_id = w.add_entity(victim);
        let mut hitter = crate::EntitySpawn::new(0, "hitter".to_string(), 11, 10);
        hitter.race = crate::entity::ACTOR_RACE_PLAY;
        let hitter_id = w.add_entity(hitter);
        let mut far = crate::EntitySpawn::new(0, "far".to_string(), 15, 15);
        far.race = crate::entity::ACTOR_RACE_MONSTER;
        let far_id = w.add_entity(far);
        w.entities.get_mut(victim_id).unwrap().ai.target_creature = Some(far_id);
        (w, victim_id, hitter_id)
    }

    /// RNG 末态回放：从 `before` 按 `maxes` 逐抽取数后应与 `after` 逐字节同态。
    fn refmsg_replay(before: &mir2_shared::rng::RandomNumber, maxes: &[i32]) -> String {
        let mut probe = before.clone();
        for &m in maxes {
            let _ = probe.random_below(m);
        }
        format!("{probe:?}")
    }

    /// **判据 1**：7 参入队的**参数字段**（ident / ActorId 语义载体 / 5 个载荷 / 到点 / 优先级）。
    #[test]
    fn refmsg_7param_enqueue_fields() {
        let (mut w, victim, hitter) = refmsg_scene(crate::entity::ACTOR_RACE_MONSTER);
        w.clock_ms = 1000;
        w.send_struck_delay_msg_7(victim, RM_REFMESSAGE, 9, 70, 100, hitter, 250);
        let m = w
            .self_delay_msgs
            .peek(victim)
            .expect("7 参 SendStruckDelayMsg 必须入受击者队列");
        assert_eq!(m.actor_id, victim, "收件队列 = 调用方 this（受击者）");
        assert_eq!(m.ident, RM_REFMESSAGE, "wIdent = RM_REFMESSAGE");
        assert_eq!(
            m.actor_ref,
            i32::from(RM_STRUCK),
            "SendMessage.ActorId = Messages.RM_STRUCK（语义载体，不是收件人 id）"
        );
        assert_eq!(m.w_param, 9, "wParam = nPower");
        assert_eq!(m.n_param1, 70, "nParam1 = WAbil.HP 快照");
        assert_eq!(m.n_param2, 100, "nParam2 = WAbil.MaxHP 快照");
        assert_eq!(m.n_param3, hitter, "nParam3 = 命中者 ActorId");
        assert_eq!(m.deliver_at_ms, 1250, "DeliveryTime = now + dwDelay");
        assert_eq!(
            m.priority, MESSAGE_PRIORITY_LOWEST,
            "7 参重载固定 MessagePriority.Lowest"
        );
    }

    /// **判据 2**：到点前不投；到点后**自投一次**（`RM_REFMESSAGE → RM_STRUCK`），再投为空。
    #[test]
    fn refmsg_not_delivered_before_due_delivers_once() {
        let (mut w, victim, hitter) = refmsg_scene(crate::entity::ACTOR_RACE_MONSTER);
        w.clock_ms = 0;
        w.send_struck_delay_msg_refmessage(victim, hitter, 9, 200);
        assert!(w.deliver_self_delay_msgs().is_empty(), "t=0 未到点");
        w.clock_ms = 199;
        assert!(w.deliver_self_delay_msgs().is_empty(), "t=199 未到点");
        assert_eq!(w.self_delay_msgs.len(), 1, "未到点 ⇒ 仍在队列");
        w.clock_ms = 200;
        let outs = w.deliver_self_delay_msgs();
        // 一次泵内两条消息：`RM_REFMESSAGE` 本体 + 它自投的即时 `RM_STRUCK`。
        assert_eq!(outs.len(), 2, "到点：RM_REFMESSAGE + 自投 RM_STRUCK");
        assert_eq!(
            outs.iter().filter(|o| o.ref_message.is_some()).count(),
            1,
            "RM_REFMESSAGE 只到点一次"
        );
        assert_eq!(
            outs.iter().filter(|o| o.ident == RM_STRUCK).count(),
            1,
            "自投 RM_STRUCK 恰好一次"
        );
        let d = outs[0].ref_message.expect("RM_REFMESSAGE 投递记录");
        assert_eq!(d.actor_id, victim);
        assert_eq!(d.damage, 9);
        assert_eq!((d.hp, d.max_hp), (70, 100), "HP/MaxHP 是发送时刻快照");
        assert_eq!(d.hitter_id, hitter);
        assert!(d.self_struck, "Race != Play ⇒ 自投 RM_STRUCK");
        assert!(
            w.deliver_self_delay_msgs().is_empty(),
            "同一条消息不得二次投递"
        );
        assert_eq!(
            w.entities.get(victim).unwrap().last_hiter,
            Some(hitter),
            "自投 RM_STRUCK 必须 SetLastHiter"
        );
    }

    /// **判据 3**：`Race == Play` ⇒ 只广播（`SendRefMsg(RM_STRUCK, …)`）**不自投**、不抽数。
    #[test]
    fn refmsg_player_target_no_self_struck() {
        let (mut w, victim, hitter) = refmsg_scene(crate::entity::ACTOR_RACE_PLAY);
        w.clock_ms = 0;
        w.send_struck_delay_msg_refmessage(victim, hitter, 9, 200);
        let before = w.rng.clone();
        w.clock_ms = 200;
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 1);
        let d = outs[0].ref_message.expect("投递记录");
        assert!(!d.self_struck, "Race == Play ⇒ 不自投 RM_STRUCK");
        assert!(w.self_delay_msgs.is_empty(), "不得残留自投消息");
        assert_eq!(
            w.pending_refmessage_frames.len(),
            1,
            "广播帧事件仍必须产生（SendRefMsg 在判 Race 之前）"
        );
        assert_eq!(
            format!("{:?}", w.rng),
            format!("{before:?}"),
            "Race == Play 路径零抽数"
        );
        assert_eq!(
            w.entities.get(victim).unwrap().last_hiter,
            None,
            "不自投 ⇒ 不 SetLastHiter"
        );
    }

    /// **判据 4**：`Struck` 的抽数次数与顺序（固定种子）——`Random(6)` 后 `Random(300)`。
    ///
    /// 场景：`TargetCret` 不相邻（`Random(6)` 门成立）+ `Animal`（race 90）⇒ `Random(300)`。
    #[test]
    fn refmsg_struck_draws_random6_then_random300() {
        let (mut w, victim, hitter) = refmsg_scene(90);
        w.clock_ms = 0;
        w.send_struck_delay_msg_refmessage(victim, hitter, 9, 200);
        let before = w.rng.clone();
        w.clock_ms = 200;
        let outs = w.deliver_self_delay_msgs();
        assert_eq!(outs.len(), 2, "RM_REFMESSAGE + 自投 RM_STRUCK");
        assert!(outs[0].ref_message.unwrap().self_struck);
        let expect = refmsg_replay(&before, &[6, 300]);
        assert_eq!(
            format!("{:?}", w.rng),
            expect,
            "Struck 取数序必须是 Random(6) → Random(300)（同点同次）"
        );
        // 阴性对照：同场景再抽一次会分叉（证明上面的等式确实钉住了 2 次抽取）。
        let mut probe = before.clone();
        let _ = probe.random_below(6);
        assert_ne!(format!("{probe:?}"), expect, "只抽 Random(6) 不得同态");
    }

    /// **复验 F2 回归**：入队后、到点前变 Ghost 的 actor —— oracle 的 `ProcessMonsters`/`ProcessHumans`
    /// 整只跳过 Ghost ⇒ 其队列里的 `RM_REFMESSAGE` 永不被处理，**既不广播也不自投**。
    ///
    /// 牙：去掉到点处的 `if !ghost` 门 ⇒ 本用例红。
    #[test]
    fn refmsg_ghost_at_due_produces_no_frame() {
        let (mut w, victim, hitter) = refmsg_scene(crate::entity::ACTOR_RACE_MONSTER);
        w.send_struck_delay_msg_refmessage(victim, hitter, 9, 200);
        assert_eq!(w.self_delay_msgs.len(), 1, "入队时未 Ghost ⇒ 正常入队");
        // 到点前变 Ghost。
        w.entities.get_mut(victim).unwrap().life_cycle.ghost = true;
        w.clock_ms += 200;
        let _ = w.deliver_self_delay_msgs();
        assert!(
            w.pending_refmessage_frames.is_empty(),
            "到点时已 Ghost ⇒ 不得产广播帧（oracle 整只跳过）"
        );
    }

    /// **判据 5**：Ghost 收件者不入队（`SendStruckDelayMsg` 的 `if (!Ghost)`）。
    #[test]
    fn refmsg_ghost_receiver_not_enqueued() {
        let (mut w, victim, hitter) = refmsg_scene(crate::entity::ACTOR_RACE_MONSTER);
        w.entities.get_mut(victim).unwrap().life_cycle.ghost = true;
        w.send_struck_delay_msg_refmessage(victim, hitter, 9, 200);
        assert!(w.self_delay_msgs.is_empty(), "Ghost ⇒ 不入队");
    }

    /// **M-2（矩阵 §6#5）`slave_list_cleanup_all` 跳过 ghost 主人**：oracle 的清表跑在各自主人的
    /// `Run()` 里（`src/M2Server/Actor/BaseObject.Base.cs:25`），ghost 不 `Run` ⇒ 集中扫描不得替 ghost 清表。
    ///
    /// 牙：删 `.filter(|e| … && !e.ghost)` ⇒ ghost 主人的表被清（1→0）⇒ 红。
    /// 规则 19 退化输入：同场活主人必须照常清掉幽灵宝宝（`slave_list_cleanup` 本体不变）。
    #[test]
    fn m2_slave_list_cleanup_all_skips_ghost_master() {
        let mut w = World::new(16, 16);
        let mut gm = crate::EntitySpawn::new(1, "gm", 1, 1);
        gm.ghost = true;
        let gmid = w.add_entity(gm);
        let mut gs = crate::EntitySpawn::new(2, "gs", 2, 2);
        gs.ghost = true;
        let gsid = w.add_entity(gs);
        w.entities
            .get_mut(gmid)
            .unwrap()
            .slave
            .slave_list
            .push(gsid);
        // 对照：活主人 + 幽灵宝宝（cleanup 该摘）
        let lm = w.add_entity(crate::EntitySpawn::new(3, "lm", 3, 3));
        let mut ls = crate::EntitySpawn::new(4, "ls", 4, 4);
        ls.ghost = true;
        let lsid = w.add_entity(ls);
        w.entities.get_mut(lm).unwrap().slave.slave_list.push(lsid);
        slave_list_cleanup_all(&mut w);
        assert_eq!(
            w.entities.get(gmid).unwrap().slave_list,
            &vec![gsid],
            "ghost 主人的宝宝表不得被集中扫描清掉"
        );
        assert!(
            w.entities.get(lm).unwrap().slave_list.is_empty(),
            "活主人照常清表（门只挡 ghost 主人）"
        );
    }

    /// **卡 `openmir2-guild-friend-gates`（A 段）**：`RM_POISON` 到点投递的
    /// `IsProperTarget(caster)` 门必须带 `GuildRelation`：`this`（中毒目标）为 `HAM_GUILD`
    /// 时，同会施毒者被判非 proper（不设 `TargetCret`/不记 PK），异会施毒者 proper（照设）。
    ///
    /// 牙：改回 `is_proper_target_grouped`（NONE）⇒ 同会也设 `TargetCret` ⇒ 红。
    #[test]
    fn poison_delivery_uses_guild_relation_for_ham_guild() {
        let mut w = World::new(16, 16);
        let mut target = crate::EntitySpawn::new(10, "target", 5, 5);
        target.race = crate::entity::ACTOR_RACE_PLAY;
        target.attack_mode = crate::combat::ATTACK_MODE_HAM_GUILD;
        target.hp = 100;
        target.max_hp = 100;
        let target_id = w.add_entity(target);
        let mut caster = crate::EntitySpawn::new(11, "caster", 6, 5);
        caster.race = crate::entity::ACTOR_RACE_PLAY;
        caster.hp = 100;
        caster.max_hp = 100;
        let caster_id = w.add_entity(caster);
        let g1 = crate::castle::GuildId(1);
        let g2 = crate::castle::GuildId(2);
        w.set_actor_guild(target_id, g1);
        w.set_actor_guild(caster_id, g1);
        let msg = SelfDelayMsg {
            actor_id: target_id,
            ident: RM_POISON,
            w_param: 0,
            n_param1: 10,
            n_param2: caster_id,
            n_param3: 0,
            msg: String::new(),
            actor_ref: 0,
            deliver_at_ms: 0,
            enqueue_seq: 0,
            priority: 255,
        };
        let out = w.deliver_refmsg_slot_param(&msg);
        assert!(out.poison.is_some(), "RM_POISON 必须投递");
        assert!(
            w.entities
                .get(target_id)
                .unwrap()
                .ai
                .target_creature
                .is_none(),
            "同会 + HAM_GUILD ⇒ IsProperTarget(caster) 假，不得 SetTargetCreat"
        );
        // 异会：proper ⇒ SetTargetCreat(caster)。
        w.set_actor_guild(caster_id, g2);
        let out = w.deliver_refmsg_slot_param(&msg);
        assert!(out.poison.is_some());
        assert_eq!(
            w.entities.get(target_id).unwrap().ai.target_creature,
            Some(caster_id),
            "异会 + HAM_GUILD ⇒ proper，必须 SetTargetCreat(caster)"
        );
    }
}
