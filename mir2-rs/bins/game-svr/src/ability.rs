//! 「装备物品 + 基础 `Abil` ⇒ `WAbil`(52) / `SubAbility`(752) / 外形 feature(50/41/213)」的纯函数接缝。
//!
//! # 这条接缝给谁用
//!
//! oracle 的 `52 SM_ABILITY` / `752 SM_SUBABILITY` 载荷来自 `PlayObject.RecalcAbilitys()`
//! （`src/M2Server/Player/PlayObject.cs:2008`）——它从**已装备物品 + buff + 技能**算出派生能力。
//! `openmir2-m2-enter-world-frames` 的入图帧序里有 `52/752`，接线前需要这一层的输入；
//! 同一份 `WAbil` 也用在装备/卸下的成功回帧（`SM_TAKEON_OK`/`SM_TAKEOFF_OK`，`PlayObject.Operate.cs:458/:547`）。
//!
//! # oracle 链（逐行对齐）
//!
//! ```text
//! PlayObject.RecalcAbilitys()                    PlayObject.cs:2008
//!   ├─ BaseObject.RecalcAbilitys()               BaseObject.Abil.cs:15
//!   │    ├─ WAbil = Abil.Clone(); HP/MP 保留旧值；Weight/WearWeight/HandWeight = 0
//!   │    ├─ AntiPoison = 0; AntiMagic = 1
//!   │    └─ RecalcHitSpeed()                     PlayObject.cs:3647  → HitPoint/SpeedPoint 基线
//!   ├─ for i in 0..13: UseItems[i]               称重 + ApplyItemParameters + ApplyItemParametersEx
//!   ├─ （套装/特殊 Shape 的巨型 else-if 块：**部分实现**——魔血/虹魔（Shape 133–138）已建模，其余按 B13 延后，见下"未做清单"）
//!   ├─ WAbil.Weight = RecalcBagWeight()          BaseObject.cs:1356（背包物品重量和）
//!   └─ 尾部合成：SubAbility 7 项 + WAbil MaxHP/MaxMP/AC/MAC/DC/MC/SC
//! ```
//!
//! **等级基础值（`RecalcLevelAbilitys()`，`PlayObject.cs:5254`）在登录/升级时先于上表执行**：
//! `WorldServer.cs:359`（`AbilCopyToWAbil`）→ `PlayObject.cs:1308`（`RecalcLevelAbilitys()` → `RecalcAbilitys()`）。
//! `recalc_abilitys` 内部按该序先用 [`level_ability_base`] 重算 `Abil` 的等级派生字段——
//! `C# DBSrv.GetAbilGetRecord`（`PlayDataStorage.Query.cs:272-308` 的 `Ability` 回读）从不读 `MaxHP/MAxMP` ⇒ 记录里它们是 0。
//!
//! 尾部合成的口径（都会改变结果，别"顺手简化"）：
//!
//! 1. `AntiMagic = 1 + AddAbil.AntiMagic`，其余 6 项基线为 0（`BaseObject.Abil.cs:30-31`）。
//! 2. `HitPoint = RecalcHitSpeed 基线 + AddAbil.HIT`；`SpeedPoint = RecalcHitSpeed 基线 + AddAbil.SPEED`。
//!    `RecalcHitSpeed` 按 `Job`：战士/法师 `DEFHIT(5)+BonusAbil.Hit/tick.Hit`、`DEFSPEED(15)+BonusAbil.Speed/tick.Speed`；
//!    道士只设 `SpeedPoint = DEFSPEED + … + 3`（**不重置 HitPoint**）。
//! 3. `WAbil.MaxHP = Abil.MaxHP + AddAbil.HP`（`HP/MP` 先取**调用前**的当前值，再按 oracle
//!    `PlayObject.cs:2793-2816` 钳位：若 `MoXieSuite>0`（魔血 Shape 133/134/135 的 `AniCount` 累加，
//!    三件另 +50）先临时 `MaxMP -= capped suite; MaxHP += capped suite` 并钳 HP；随后 HP 钳门
//!    `!mhNecklace && !mhBracelet && !mhRing`、MP 钳门无 mh 门；最后 `:2900-2901` 覆盖回
//!    `Abil+AddAbil`，故 `MoXieSuite` 只影响上述 HP/MP 钳位，不改变最终 MaxHP/MaxMP）。
//!    虹魔 Shape 136/137/138 累加 `SuckupEnemyHealthRate`（三件另 `AddAbil.HIT += 2`；见攻击链）。
//! 4. `WAbil.AC/MAC/DC/MC/SC` 是 **word 相加**：低字节 = `Lo(AddAbil)+Lo(Abil)`（**不夹**），
//!    高字节 = `_MIN(255, Hi(AddAbil)+Hi(Abil))`，再 `MakeWord`（低字节溢出会串进高字节——oracle 原样）。
//!    ⚠️ 注意 `ApplyItemParameters` 内部的 `MakeWord((ushort)Lo+Lo, (ushort)Hi+Hi)` 用的是 **ushort 重载**
//!    （两侧都不夹、都不截断到 byte），与尾部合成的 byte 重载**不是一回事**。
//! 5. `WAbil.Weight = Σ GetStdItem(bag[i]).Weight`。
//! 6. `RecalcAdjusBonus()`（`PlayObject.Base.cs:1104` 的 `RecalcAdjusBonus`）在尾部合成**之前**改的是 `WAbil` 的
//!    DC/MC/SC/AC/MAC/MaxHP/MaxMP——随后被尾部合成**逐项覆盖** ⇒ 对最终 `WAbil` **无可观测影响**
//!    （本模块据此不实现它；这是 oracle 的既有形态，不是省事）。
//! 7. **重复调用**：oracle 只把 `AntiPoison` 置 0、`AntiMagic` 置 1（`BaseObject.Abil.cs:30-31`），
//!    **不重置** `PoisonRecover/HealthRecover/SpellRecover`（`PlayObject.cs:2893-2895` 是 `+=`），
//!    道士的 `RecalcHitSpeed` 也**不重置** HitPoint（`PlayObject.cs:3678` 只设 `SpeedPoint`）
//!    ⇒ 在同一对象上**再调一次** `RecalcAbilitys()`（装备/卸下的成功分支）这四项会累加。
//!    [`recalc_abilitys`] = 首次调用语义；重复调用用 [`recalc_abilitys_with_prior`] 显式传调用前的
//!    `SubAbility`（卡内登记的 `T-18` 由此收敛）。
//!
//! # 与 oracle 逐字段相同怎么保证
//!
//! 用例值由 `mir2-rs/tests/parity/m3/ability-probe`（引用 `src/M2Server` 真身、真跑
//! `PlayObject.RecalcAbilitys()`）实测产出，落 `mir2-rs/tests/parity/m3/fixtures/ability_vectors.json`；
//! 本模块的用例回读该夹具逐字段核对（改坏任一映射 ⇒ 必红）。生成命令（**在仓库根运行**）：
//!
//! ```text
//! dotnet build mir2-rs/tests/parity/m3/ability-probe -c Release
//! dotnet mir2-rs/tests/parity/m3/ability-probe/bin/Release/net8.0/ability-probe.dll \
//!   mir2-rs/tests/parity/m3/fixtures/ability_vectors.json
//! ```
//!
//! # 未做清单（本片作用域外，登记在卡 `openmir2-m3-bag-equip-alignment`）
//!
//! - **有效物品 = 模板**：oracle `RecalcAbilitys` 的属性合成用 `GetStdItem` 的**原始模板**
//!   （`ApplyItemParameters(UseItems[i], stdItem)`，`PlayObject.cs:2122`），**不**叠
//!   `GetUpgradeStdItem` 的 `Desc` 差量 ⇒ 本模块保持模板口径（oracle 原样，不是缺口）。
//!   A-09 的差量只作用于 `ClientItem` 展示路径（`bag::upgrade_std_item` / `itemwire::encode_client_item`）。
//! - **套装/特殊 Shape 的巨型 else-if 块**（`PlayObject.cs:2140-2528` 槽位标志、`:2530-2778` 汇总）：B13 旧前提「特殊 Shape 与套装物品无获取来源」已被 2026-12-21 backlog survey 推翻（SQL `stditems` 609–614 + 部署掉落存在魔血/虹魔）；**魔血/虹魔已在本卡 `openmir2-moxie-hongmo-sets-20261221` 建模**（Shape 133–138：`MoXieSuite` 含三件 +50 与尾覆盖怪癖、`SuckupEnemyHealthRate` 含三件 +2 HIT，照 oracle）；其余无获取来源套装（`MuscleRing` 等）仍按 B13 有意延后（`docs/issues/oracle-broken-features-20261205.md` B13）；Revival/Flame/Recovery 戒指标志沿用。`spiritArr[4]` 为 oracle 越界 bug（无 WAbil 输出），不做。
//! - **`RecalcLevelAbilitys()` 尾部的 `Abil.HP > Abil.MaxHP ⇒ 钳`**（`PlayObject.cs:5309-5317`）：未单独建模；
//!   对 `WAbil`/`52`/`752` **无可观测影响**——登录序里 `RecalcAbilitys` 会用 `wOldHP` 把 `WAbil.HP` 复原为
//!   钳前的值，再由上面第 3 条（`2809-2816`）钳一次，终值相同。
//! - **buff**（`M2Share.ActorBuffSystem`）：`BaseObject.Abil.cs:77-84` 的 `GetBuff(DefensePower/MagicDefensePower)` 只改 base `WAbil.AC/MAC`，随后 `PlayObject.cs:2902-2903` 尾部以 `Abil+AddAbil` 覆盖 ⇒ 对最终 `WAbil/SubAbility/HitSpeed` **无可观测影响**；oracle 无 buff 读 HitPoint 点（非缺口，不建模）。
//! - **技能对 HitPoint 的加成**（`MagicList`）：已由 [`crate::skill_ability::recalc_hit_speed_skills`] + [`recalc_abilitys_with_prior_and_skills`] 实现（生产 `lib.rs`/`enter.rs` 接入）。
//! - **`ApplyItemParametersByJob`**（`PlayObject.cs:4889-5096`，由 `ApplyItemParameters:4413` 调用）：已实现 [`apply_item_parameters_by_job`] / [`apply_item_parameters_for_job`]（Dragon 戒/镯/链/衣/盔/武器、StdMode53 Lollipop/Medals、PBKING 衣，含 MakeWord(ushort,ushort) 回绕与 Hi 夹 255）。
//! - `HitSpeed`/`Luck`/`Slowdown`/`Poison`/`UndeadPower`：不影响 `WAbil`/`SubAbility`，未纳入
//!   `AddAbility`。**`WeaponStrong` 已建模**（卡 `openmir2-ability-weaponstrong`）：oracle 在
//!   `ApplyItemParameters` 的 `StdMode 5/6`（`PlayObject.cs:4424-4426`）与 `24/26`（`:4563-4566`）
//!   两支里按 `SpecialPwr ∈ 1..=10` **赋值**（不是累加）⇒ 见 [`AddAbility::weapon_strong`]。

use crate::skill_ability::SkillPassives;
use std::collections::HashMap;

use mir2_data::StdItem;
use mir2_formula::level_ability::{recalc_level_abilitys, LevelValueConfig, PlayerJob};

use crate::feature;

/// `Ability`（= oracle `WAbil` / 角色记录 `Abil`；class：22 个成员，成员顺序 = C# 声明顺序）。
///
/// 定义在 **lib** 侧（不是 `record.rs`）：`ability.rs` 要产出它，而 `record.rs` 是 bin 模块。
/// `record.rs` 用 `pub use game_svr::ability::Ability;` 复用同一类型（线缆编解码仍留在 bin，
/// 因为它依赖那里的 `Reader`/`Writer`）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ability {
    pub level: u8,
    pub reserved1: u8,
    pub ac: u16,
    pub mac: u16,
    pub dc: u16,
    pub mc: u16,
    pub sc: u16,
    pub hp: u16,
    pub mp: u16,
    pub max_hp: u16,
    pub max_mp: u16,
    pub reserved2: i16,
    pub exp_count: u8,
    pub exp_max_count: u8,
    pub exp: i32,
    pub max_exp: i32,
    pub weight: u16,
    pub max_weight: u16,
    pub wear_weight: u8,
    pub max_wear_weight: u8,
    pub hand_weight: u8,
    pub max_hand_weight: u8,
}

/// `NakedAbility`（class：10 个成员）——角色记录 `BonusAbil` / `Config.BonusAbilofXxx`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NakedAbility {
    pub dc: u16,
    pub mc: u16,
    pub sc: u16,
    pub ac: u16,
    pub mac: u16,
    pub hp: u16,
    pub mp: u16,
    pub hit: u8,
    pub speed: i32,
    pub reserved: u8,
}

/// `ItemLocation`（`src/OpenMir2/Enums/ItemLocation.cs`）——`UseItems` 的 13 个槽位。
pub const SLOT_DRESS: usize = 0;
pub const SLOT_WEAPON: usize = 1;
/// 右手（照明物）：与武器同属"腕力"槽。
pub const SLOT_RIGHTHAND: usize = 2;
pub const SLOT_NECKLACE: usize = 3;
pub const SLOT_HELMET: usize = 4;
pub const SLOT_ARMRING_L: usize = 5;
pub const SLOT_ARMRING_R: usize = 6;
pub const SLOT_RING_L: usize = 7;
pub const SLOT_RING_R: usize = 8;
pub const SLOT_BUJUK: usize = 9;
pub const SLOT_BELT: usize = 10;
pub const SLOT_BOOTS: usize = 11;
pub const SLOT_CHARM: usize = 12;
/// `UseItems` 数组长度（oracle `new UserItem[13]`）。
pub const USE_ITEMS_LEN: usize = 13;

/// `ItemShapeConst.NECKLACE_OF_MANATOHEALTH`（`src/M2Server/Actor/ActorConst.cs:114`）——魔血项链。
const SHAPE_NECKLACE_OF_MANATOHEALTH: u8 = 135;
/// `ItemShapeConst.RING_OF_MANATOHEALTH`（`src/M2Server/Actor/ActorConst.cs:109`）——魔血戒指。
const SHAPE_RING_OF_MANATOHEALTH: u8 = 133;
/// `ItemShapeConst.BRACELET_OF_MANATOHEALTH`（`src/M2Server/Actor/ActorConst.cs:110`）——魔血手镯。
const SHAPE_BRACELET_OF_MANATOHEALTH: u8 = 134;
/// `ItemShapeConst.RING_OF_SUCKHEALTH`（`src/M2Server/Actor/ActorConst.cs:115`）——虹魔戒指。
const SHAPE_RING_OF_SUCKHEALTH: u8 = 136;
/// `ItemShapeConst.BRACELET_OF_SUCKHEALTH`（`src/M2Server/Actor/ActorConst.cs:116`）——虹魔手镯。
const SHAPE_BRACELET_OF_SUCKHEALTH: u8 = 137;
/// `ItemShapeConst.NECKLACE_OF_SUCKHEALTH`（`src/M2Server/Actor/ActorConst.cs:120`）——虹魔项链。
const SHAPE_NECKLACE_OF_SUCKHEALTH: u8 = 138;
/// `ItemShapeConst.RING_SPACEMOVE_ITEM`（`src/M2Server/Actor/ActorConst.cs:56`）——传送戒指。
/// 命中即置 `Teleport = true`（`PlayObject.cs:2235-2237`；oracle 无 false 重置点 ⇒ 粘滞）。
const SHAPE_RING_SPACEMOVE_ITEM: u8 = 112;
/// `ItemShapeConst.RING_REVIVAL_ITEM`（`src/M2Server/Actor/ActorConst.cs:64`）——复活戒指。
const SHAPE_RING_REVIVAL_ITEM: u8 = 114;
/// `ItemShapeConst.RING_FIREBALL_ITEM`（`src/M2Server/Actor/ActorConst.cs:68`）——火球戒指。
/// `RecalcAbilitys` 命中即置 `FlameRing = true`（`PlayObject.cs:2244-2246`）。
const SHAPE_RING_FIREBALL_ITEM: u8 = 115;
/// `ItemShapeConst.RING_HEALING_ITEM`（`src/M2Server/Actor/ActorConst.cs:72`）——治愈戒指。
/// 命中即置 `RecoveryRing = true`（`PlayObject.cs:2247-2249`）。
const SHAPE_RING_HEALING_ITEM: u8 = 116;
/// `M2Share.ItemDamageRevivalMap`（`src/M2Server/M2Share.cs:186`）——P32 的耐久扣减命中集合
/// （按 `StdItem.Shape`，或武器/右手位的 `StdItem.AniCount`）。
pub const ITEM_DAMAGE_REVIVAL_MAP: [u8; 4] = [114, 160, 161, 162];

/// `MessageSettings.DEFHIT`（`src/Modules/SystemModule/MessageSettings.cs:10`）。
pub const DEF_HIT: u16 = 5;
/// `MessageSettings.DEFSPEED`（同上 `:11`）。
pub const DEF_SPEED: u16 = 15;

/// `EfftypeConst.EFFTYPE_TWOHAND_WEHIGHT_ADD`（`src/M2Server/Actor/ActorConst.cs:37`）。
const EFFTYPE_TWOHAND_WEIGHT_ADD: u8 = 1;
/// `EfftypeConst.EFFTYPE_EQUIP_WHEIGHT_ADD`。
const EFFTYPE_EQUIP_WEIGHT_ADD: u8 = 2;
/// `EfftypeConst.EFFTYPE_BAG_WHIGHT_ADD`。
const EFFTYPE_BAG_WEIGHT_ADD: u8 = 4;
/// `EfftypeConst.EFFTYPE_HP_MP_ADD`。
const EFFTYPE_HP_MP_ADD: u8 = 5;

/// `HUtil32.MakeWord(byte low, byte high)` = `high << 8 | low`。
const fn make_word_byte(low: u8, high: u8) -> u16 {
    ((high as u16) << 8) | (low as u16)
}

/// `HUtil32.MakeWord(ushort bLow, ushort bHigh)` = `bLow | bHigh << 8`（**两侧都不夹/不截断**）。
const fn make_word_u16(low: u16, high: u16) -> u16 {
    low | (high << 8)
}

/// `HUtil32.LoByte(ushort)`。
const fn lo_byte(v: u16) -> u8 {
    (v & 0x00FF) as u8
}

/// `HUtil32.HiByte(ushort)`。
const fn hi_byte(v: u16) -> u8 {
    ((v >> 8) & 0x00FF) as u8
}

/// `OpenMir2.Data.StdItem` 的 **Index → 模板**查表接缝（`SystemShare.ItemSystem.GetStdItem`）。
pub trait ItemCatalog {
    /// 物品 Index（>0）→ 模板；缺失返回 `None`（oracle `GetStdItem` 返回 null）。
    fn get(&self, index: u16) -> Option<&StdItem>;

    /// `StdItem.Shape`（`GetFeature`/套装判定用）。
    fn shape(&self, index: u16) -> Option<u8> {
        self.get(index).map(|t| t.shape)
    }

    /// `SystemShare.ItemSystem.GetStdItemName(index)`（= 模板名；`CustomItemSystem.GetItemName` 的非自定义分支）。
    fn name(&self, index: u16) -> Option<&str> {
        self.get(index).map(|t| t.name.as_str())
    }

    /// `CustomItemSystem.GetItemName`（`src/M2Server/Items/CustomItemSystem.cs:122`）的自定义名半边：
    /// `Desc[13] == 1` 时按 `(MakeIndex, Index)` 查 `CustomItemMgr.ItemNameList`。
    ///
    /// 返回 `Some("")` = 查过但**未命中**（oracle `GetCustomItemName` 未命中返回空串；
    /// 见 [`crate::bag::item_display_name`]）；`None` = 本目录没有自定义名片表（默认）。
    fn custom_item_name(&self, _make_index: i32, _index: u16) -> Option<String> {
        None
    }

    /// `GameItemSystem.CopyToUserItemFromName`（`GameItemSystem.cs:113-140`）的名命中：
    /// 表内**最小 Index** 的名字（`OrdinalIgnoreCase`）；无 ⇒ `None`。
    ///
    /// **默认 `None`**：泛型目录（如 `mir2_formula::drop::VecItemCatalog`）不做按名查
    /// （制药 `Merchant.ClientMakeDrugItem` 只走本宿主的 `StdItemCatalog`，见 `shop::make_drug_item`）。
    fn find_by_name(&self, _name: &str) -> Option<u16> {
        None
    }
}

/// `Vec<StdItem>` 的目录实现（下标 = Index，等价于 `ItemSystem` 的数组语义）。
#[derive(Debug, Clone, Default)]
pub struct StdItemCatalog {
    items: HashMap<u16, StdItem>,
    /// `CustomItemSystem.ItemNameList`（`LoadCustomItemName`，`CustomItemSystem.cs:80-112` 的产物）。
    /// 空 = 未装载（或文件缺失）⇒ `GetCustomItemName` 恒空串。
    item_names: Vec<mir2_data::lists::ItemName>,
}

impl StdItemCatalog {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 从 `(index, StdItem)` 列表建目录。
    #[must_use]
    pub fn from_items(items: impl IntoIterator<Item = (u16, StdItem)>) -> Self {
        Self {
            items: items.into_iter().collect(),
            item_names: Vec::new(),
        }
    }

    pub fn insert(&mut self, index: u16, item: StdItem) {
        self.items.insert(index, item);
    }

    /// 装载 `CustomItemSystem.LoadCustomItemName`（`CustomItemSystem.cs:80-112`）解析出的名片表。
    pub fn set_item_names(&mut self, names: Vec<mir2_data::lists::ItemName>) {
        self.item_names = names;
    }

    /// `GameItemSystem.CopyToUserItemFromName` 的名字查找（`src/M2Server/Items/GameItemSystem.cs:113-140`）：
    /// 在 `StdItemList` 里取**首个** `Name` 相等（`OrdinalIgnoreCase`）的模板，返回其 `Index`（1-based）。
    ///
    /// `OrdinalIgnoreCase` 对非 ASCII（中文物品名）等价于精确匹配；`eq_ignore_ascii_case` 同效。
    /// 目录以 `Index` 为键、无表内顺序，故取**最小命中 Index**，等价 oracle 的“表内首条”。
    #[must_use]
    pub fn find_by_name(&self, name: &str) -> Option<u16> {
        if name.is_empty() {
            return None;
        }
        self.items
            .iter()
            .filter(|(_, it)| it.name.eq_ignore_ascii_case(name))
            .map(|(idx, _)| *idx)
            .min()
    }
}

/// `AddAbil.WeaponStrong` 的**装备口径**（`RecalcAbilitys` 的 `ApplyItemParameters`，
/// `PlayObject.cs:4424-4426` / `:4563-4566`）：对已装备物品逐件复用
/// [`apply_item_parameters`] 的赋值规则（`StdMode 5/6/24/26` + `SpecialPwr ∈ 1..=10`，**赋值不累加**），
/// 只读回 [`AddAbility::weapon_strong`]。
///
/// **`Dura == 0` 的槽不参与**：oracle 的装备循环在 `ApplyItemParameters` 之前就
/// `if (UseItems[i].Dura == 0) { …; continue; }`（`PlayObject.cs:2105-2120`，只计重量），
/// 故 [`weapon_strong_of`] 必须在同一层整槽跳过（与 [`recalc_abilitys_with_prior`] 主循环同口径）。
#[must_use]
pub fn weapon_strong_of(
    use_items: &[Option<crate::bag::BagItem>],
    catalog: &dyn ItemCatalog,
) -> u16 {
    let mut add = AddAbility::default();
    for it in use_items.iter().flatten() {
        if it.index == 0 {
            continue;
        }
        // `PlayObject.cs:2105-2120` 的 `Dura == 0` 早退支：oracle 在 `ApplyItemParameters` **之前**对 `Dura == 0`
        // 的槽整槽 `continue`（只计重量，不做任何属性累加）⇒ `AddAbil.WeaponStrong` 不贡献。
        if it.dura == 0 {
            continue;
        }
        let Some(tpl) = ItemCatalog::get(catalog, it.index) else {
            continue;
        };
        apply_item_parameters(&mut add, tpl);
        // `GetUpgradeStdItem` 的升级差量（`GameItemSystem.cs:745-750`，仅 StdMode 5/6）：
        // `if (Desc[7] ∈ 1..=10) { if (clientItem.Item.SpecialPwr >= 0) SpecialPwr = Desc[7]; }`
        // ⇒ 随机升级武器用 `Desc[7]` 覆盖模板 `SpecialPwr`，再做 1..=10 的赋值。
        if matches!(tpl.std_mode, 5 | 6) {
            let d7 = it.desc[7];
            if (1..=10).contains(&d7) && tpl.special_pwr >= 0 {
                add.weapon_strong = d7;
            }
        }
    }
    u16::from(add.weapon_strong)
}

/// `PlayObject.SuckupEnemyHealthRate`（`PlayObject.cs:2182/2268/2347`）的**装备口径**：
/// Shape 136/137/138 按槽位累加 `AniCount`（Ringl/Ringr、ArmRingl/ArmRingr、Necklace 各只认对应槽）。
/// 与 [`crate::ability::recalc_abilitys_with_prior_and_skills`] 的物品循环同门槛：`Index==0`、
/// `Dura==0`、模板缺失的槽跳过；三件虹魔不额外加 rate（只 `AddAbil.HIT += 2`）。
///
/// 宿主 `lib.rs::set_actor_suckup_rate` 在攻击派发前与本 helper 同口径求值并注入 world。
#[must_use]
pub fn suckup_enemy_health_rate_of(
    use_items: &[Option<crate::bag::BagItem>],
    catalog: &dyn ItemCatalog,
) -> i32 {
    let mut rate: i32 = 0;
    for (slot, cell) in use_items.iter().enumerate() {
        let Some(inst) = cell else { continue };
        if inst.index == 0 || inst.dura == 0 {
            continue;
        }
        let Some(tpl) = ItemCatalog::get(catalog, inst.index) else {
            continue;
        };
        let hit = if slot == SLOT_NECKLACE {
            tpl.shape == SHAPE_NECKLACE_OF_SUCKHEALTH
        } else if slot == SLOT_RING_L || slot == SLOT_RING_R {
            tpl.shape == SHAPE_RING_OF_SUCKHEALTH
        } else if slot == SLOT_ARMRING_L || slot == SLOT_ARMRING_R {
            tpl.shape == SHAPE_BRACELET_OF_SUCKHEALTH
        } else {
            false
        };
        if hit {
            rate = rate.wrapping_add(i32::from(tpl.ani_count));
        }
    }
    rate
}

impl ItemCatalog for StdItemCatalog {
    fn get(&self, index: u16) -> Option<&StdItem> {
        self.items.get(&index)
    }

    fn custom_item_name(&self, make_index: i32, index: u16) -> Option<String> {
        // oracle `GetItemName` 只在 `Desc[13] == 1` 时进来；查表语义（倒序首个命中、
        // 未命中空串）由数据层 [`mir2_data::lists::get_custom_item_name`] 1:1 提供。
        Some(mir2_data::lists::get_custom_item_name(
            &self.item_names,
            make_index,
            i32::from(index),
        ))
    }

    fn find_by_name(&self, name: &str) -> Option<u16> {
        // 走固有方法（表内最小 Index 的名命中，`OrdinalIgnoreCase`）。
        StdItemCatalog::find_by_name(self, name)
    }
}

/// `UseItems[i]` 里的一个物品实例（本片只用到 `Index`/`Dura`；`Desc` 升级差量未做，见模块文档）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ItemInstance {
    pub index: u16,
    pub dura: u16,
}

/// `PlayObject.GetFeature(null)` 的**装备集取值口径**：把 `UseItems[Dress/Weapon]` 的
/// `Index` 查表成 `StdItem.Shape` 后交给 [`crate::feature::human_feature`]。
///
/// `Index == 0` / 模板缺失 / 槽为空 ⇒ 该槽按 `None`（oracle 逐行，见 `PlayObject.cs:3393-3420`）。
#[must_use]
pub fn equipped_feature(
    catalog: &dyn ItemCatalog,
    use_items: &[Option<ItemInstance>],
    gender: u8,
    hair: u8,
) -> i32 {
    let shape_of = |slot: usize| -> Option<u8> {
        let inst = use_items.get(slot).and_then(Option::as_ref)?;
        if inst.index == 0 {
            return None;
        }
        catalog.get(inst.index).map(|t| t.shape)
    };
    feature::human_feature(shape_of(SLOT_DRESS), shape_of(SLOT_WEAPON), gender, hair)
}

/// `OpenMir2.Data.AddAbility` 的**本片子集**：只保留会影响 `WAbil`/`SubAbility` 的字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AddAbility {
    pub hp: u16,
    pub mp: u16,
    /// `HIT`（准确）→ `HitPoint`。
    pub hit: u16,
    /// `SPEED`（敏捷）→ `SpeedPoint`。
    pub speed: u16,
    pub ac: u16,
    pub mac: u16,
    pub dc: u16,
    pub mc: u16,
    pub sc: u16,
    pub anti_poison: u16,
    pub anti_magic: u16,
    pub poison_recover: u16,
    pub health_recover: u16,
    pub spell_recover: u16,
    /// `AddAbil.HitSpeed`（`PlayObject.RecalcAbilitys` 尾部 `HitSpeed = AddAbil.HitSpeed`，
    /// `PlayObject.cs:2899` 的 `HitSpeed = AddAbil.HitSpeed`）。来源 = `ApplyItemParameters` 的各 `StdMode` 支。
    pub hit_speed: u16,
    /// `AddAbil.WeaponStrong`（`AddAbility.cs:72`，oracle 是 `byte`）——攻击成功时武器磨损量的
    /// 减项：`nWeaponDamage = (ushort)(Random(5) + 2 - AddAbil.WeaponStrong)`（`PlayObject.Attack.cs:225`）。
    ///
    /// 赋值口径（**赋值不是累加**，后写覆盖）：`ApplyItemParameters` 的 `StdMode 5/6` 支
    /// `if (SpecialPwr >= 1 && SpecialPwr <= 10) AddAbil.WeaponStrong = (byte)SpecialPwr`
    /// （`PlayObject.cs:4424-4426`），`24/26` 支同式（`:4563-4566`）；其余 `StdMode` 不写。
    ///
    /// **有效物品口径**：oracle 读的是 `GetUpgradeStdItem` 后的 `clientItem.Item.SpecialPwr`
    /// （升级武器可由 `Desc[7]` 覆盖，`GameItemSystem.cs:745-750` 的 `SpecialPwr`，仅 `StdMode 5/6` 且模板
    /// `SpecialPwr >= 0`）。本仓**装备口径** [`weapon_strong_of`] 已按同门口径消费 `Desc[7]`；
    /// [`apply_item_parameters`] 本身仍只拿模板（直接传模板的调用方拿到的是模板值）。
    pub weapon_strong: u8,
}

/// `752 SM_SUBABILITY` 的 7 个字段（类型照 oracle：`AntiMagic/PoisonRecover/HealthRecover/SpellRecover`
/// 是 `ushort`，`HitPoint/SpeedPoint/AntiPoison` 是 `byte`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SubAbility {
    pub anti_magic: u16,
    pub hit_point: u8,
    pub speed_point: u8,
    pub anti_poison: u8,
    pub poison_recover: u16,
    pub health_recover: u16,
    pub spell_recover: u16,
}

impl SubAbility {
    /// **首次** `RecalcAbilitys()` 之前的 `SubAbility` 初值（`BaseObject` 构造：`HitPoint = DEFHIT`、
    /// `SpeedPoint = DEFSPEED`；`AntiPoison`/三项 recover 为 0，`AntiMagic` 由 `RecalcAbilitys` 置 1）。
    ///
    /// 用于把 [`recalc_abilitys`] 保持成「首次调用」语义；重复调用见 [`recalc_abilitys_with_prior`]。
    #[must_use]
    pub const fn first_call() -> Self {
        Self {
            anti_magic: 1,
            hit_point: DEF_HIT as u8,
            speed_point: DEF_SPEED as u8,
            anti_poison: 0,
            poison_recover: 0,
            health_recover: 0,
            spell_recover: 0,
        }
    }

    /// 线上 7 个通道（`smframe::sm_subability` 的入参）。
    ///
    /// **G-6**：`AntiMagic` 在 oracle 是 `ushort`，`MakeLong(MakeWord(AntiMagic, 0), 0)` 的实参类型
    /// 让 C# 选中 `MakeWord(ushort, ushort)` ⇒ **完整 16 位**进 `Recog`（i32 不截断）。
    /// 其余 6 项维持低字节语义（`HitPoint/SpeedPoint/AntiPoison` 本就是 `byte`；
    /// `PoisonRecover/HealthRecover/SpellRecover` 的 `MakeWord(ushort, ushort)` 低位部分
    /// 在现代数值域里等价于低字节）。
    #[must_use]
    pub fn to_frame_bytes(self) -> [u16; 7] {
        [
            self.anti_magic,
            u16::from(self.hit_point),
            u16::from(self.speed_point),
            u16::from(self.anti_poison),
            u16::from(lo_byte(self.poison_recover)),
            u16::from(lo_byte(self.health_recover)),
            u16::from(lo_byte(self.spell_recover)),
        ]
    }
}

/// [`recalc_abilitys`] 的输入（一次 `RecalcAbilitys()` 的全部观测输入）。
#[derive(Debug, Clone, Copy)]
pub struct RecalcInputs<'a> {
    /// `PlayerJob`：0 = 战士、1 = 法师、2 = 道士（其余走 `switch` 缺省分支）。
    pub job: u8,
    /// `BaseObject.Abil`（角色记录里的基础能力，`record::CharacterData.abil`）。
    pub abil: &'a Ability,
    /// `PlayObject.BonusAbil`（角色记录 `bonus_abil`）。
    pub bonus_abil: &'a NakedAbility,
    /// `Config.BonusAbilofXxx.Hit`（`RecalcHitSpeed` 的除数）。
    pub bonus_tick_hit: u8,
    /// `Config.BonusAbilofXxx.Speed`（`RecalcHitSpeed` 的除数）。
    pub bonus_tick_speed: i32,
    /// 调用前的 `WAbil.HP`（被保留）。
    pub cur_hp: u16,
    /// 调用前的 `WAbil.MP`（被保留）。
    pub cur_mp: u16,
    /// `UseItems[13]`（未装备的槽传 `None`；装备但 `Index == 0` 的槽按 oracle 忽略）。
    pub use_items: &'a [Option<ItemInstance>],
    /// 背包物品 Index 列表（`ItemList`，只用于 `WAbil.Weight`）。
    pub bag: &'a [u16],
}

/// [`recalc_abilitys`] 的输出。
#[derive(Debug, Clone, PartialEq)]
pub struct RecalcOutput {
    /// oracle `WAbil`（可直接喂 `record::encode_ability`）。
    pub wabil: Ability,
    /// oracle 752 的 7 个字段。
    pub sub: SubAbility,
    /// `AddAbil`（调试/红检用；不进载荷）。
    pub add: AddAbility,
    /// `PlayObject.HitSpeed`（`PlayObject.cs:2899` 的 `HitSpeed = AddAbil.HitSpeed`）——
    /// 657 `SM_CHARSTATUSCHANGED` 末参的**收件人自己**的值（`PlayObject.Message.cs:1846`）。
    pub hit_speed: u16,
    /// **T-169**：本次 `RecalcAbilitys()` 里 Ringr/Ringl 槽（`Dura > 0`）的
    /// `Shape == RING_SPACEMOVE_ITEM(112)` 是否命中（`PlayObject.cs:2235-2237`）。
    ///
    /// oracle 只在命中时写 `Teleport = true`，全仓**没有任何 `Teleport = false`** ⇒ 粘滞
    /// 锁存（同 Revival/FlameRing；新 `PlayObject` 默认 false）。落账方 `sg.gm.teleport |= …`。
    pub teleport: bool,
    /// **PL-1 / P32**：本次 `RecalcAbilitys()` 里 Ringr/Ringl 槽的
    /// `Shape == RING_REVIVAL_ITEM(114)` 是否命中（`PlayObject.cs:2241-2243`）。
    ///
    /// oracle 只在该分支写 `Revival = true`，**全函数没有任何 `Revival = false`** ⇒ 语义是
    /// **粘滞锁存**。本输出只报「本次命中」，落账方必须做 `entity.revival |= out.revival`
    /// （历史为 true 时摘下戒指也不清，照抄 oracle）。
    pub revival: bool,
    /// **Lane B**：本次 `RecalcAbilitys()` 里 Ringr/Ringl 槽的
    /// `Shape == RING_FIREBALL_ITEM(115)` 且 `Dura > 0` 是否命中（`PlayObject.cs:2244-2246`）。
    ///
    /// oracle 的 `FlameRing` 是**粘滞锁存**（顶部只重置 `RecoveryRing`，全仓唯一写入是
    /// `FlameRing = true`）⇒ 落账方必须 `entity.flame_ring |= out.flame_ring`；**不要**每轮覆盖。
    pub flame_ring: bool,
    /// **Lane B**：本次命中的 `Shape == RING_HEALING_ITEM(116)` 且 `Dura > 0`
    /// （`PlayObject.cs:2247-2249`）。oracle 每轮开头 `RecoveryRing = false`（`:2017`）⇒
    /// 语义是**每轮重置**，调用方直接取本次值。
    pub recovery_ring: bool,
    /// **魔血/虹魔套装（卡 `openmir2-moxie-hongmo-sets-20261221`）**：
    /// oracle `PlayObject.MoXieSuite` 在本轮 `RecalcAbilitys` 结束时的终值（`PlayObject.cs:2520-2535`
    /// / `:2793-2805`）。三件魔血 25×3+50=125；`>= WAbil.MaxMP` 时被 cap 为 `MaxMP-1`（`MaxMP=0`
    /// 时为 `-1`，并按 `(ushort)` 回绕参与 `MaxHP/MaxMP` 临时加减）。
    ///
    /// 注意 `:2900-2901` 无条件把 `WAbil.MaxHP/MaxMP` 覆盖回 `Abil + AddAbil`；本字段只是 oracle
    /// 对象上的终值披露，**不是** `WAbil.MaxHP/MaxMP` 的增量（实际可观测仅 HP/MP 钳位，见函数内注释）。
    pub moxie_suite: i32,
    /// **虹魔套装**：oracle `PlayObject.SuckupEnemyHealthRate`（`PlayObject.cs:2021` 清零；
    /// Shape 136/137/138 各 `+= AniCount`，`:2182/2268/2347`）；无尾 cap、无尾覆盖。
    /// 攻击链（`PlayObject.Attack.cs:230-239`）按此 rate 计算 `SuckupEnemyHealth`。
    pub suckup_enemy_health_rate: i32,
}

/// `PlayObject.RecalcLevelAbilitys()`（`PlayObject.cs:5254-5317`）的落库等价物：按 `Job` + `Abil.Level`
/// 重算等级派生字段（`MaxHP/MaxMP/MaxWeight/MaxWearWeight/MaxHandWeight/DC/MC/SC/AC/MAC`）。
///
/// 公式本体复用已合入的 `mir2_formula::level_ability::recalc_level_abilitys`（含道士 `MaxHandWeight`
/// 的 BUG-REPLICA）；`Job ∉ {0,1,2}` 时 oracle 的 `switch` 无 `default` ⇒ **不改** `Abil`，原样返回。
///
/// # 为什么要在 `recalc_abilitys` 里跑它（owner brief §14）
///
/// 登录时 oracle 的顺序是 `AbilCopyToWAbil()` → `RecalcLevelAbilitys()` → `RecalcAbilitys()`
/// （`WorldServer.cs:351` / `PlayObject.cs:1308`）。`C# DBSrv.GetAbilGetRecord`（`PlayDataStorage.Query.cs:268-309`）
/// **不读** `characters_ablity.MaxHP/MAxMP` ⇒ 记录里的 `Abil.MaxHP/MaxMP` 恒为 0，
/// 必须由 `RecalcLevelAbilitys()` 补上；同理 `DC/AC/MAC/MaxWeight/...` 也以等级派生值为准。
/// `recalc_abilitys` 内部按该序先算等级基础值；对于登录之后的状态
///（`Abil` 已是等级派生值）它是幂等的。
#[must_use]
pub(crate) fn level_ability_base(abil: &Ability, job: u8) -> Ability {
    let job = match job {
        0 => PlayerJob::Warrior,
        1 => PlayerJob::Wizard,
        2 => PlayerJob::Taoist,
        _ => return abil.clone(),
    };
    // `SystemShare.Config.nLevelValueOf*`：当前部署 `Server.conf:864-870` 与
    // `GameSvrConf.cs:1888-1894` 的默认值逐字段相同（`Server.conf` 覆盖值未接，登记 `T-23`）。
    let lv = recalc_level_abilitys(job, abil.level, &LevelValueConfig::default());
    Ability {
        max_hp: lv.max_hp,
        max_mp: lv.max_mp,
        max_weight: lv.max_weight,
        max_wear_weight: lv.max_wear_weight,
        max_hand_weight: lv.max_hand_weight,
        dc: lv.dc,
        mc: lv.mc,
        sc: lv.sc,
        ac: lv.ac,
        mac: lv.mac,
        ..abil.clone()
    }
}

/// **Lane B**：只扫戒指标志的轻量等价物（`RecalcAbilitys` 的 `UseItems` 循环里
/// `Dura==0 ⇒ continue` 之后的 Ringl/Ringr Shape 分支，`PlayObject.cs:2224-2249`）。
///
/// 口径与 [`recalc_abilitys_with_prior`] 的主循环**逐条相同**（`Index>0`、模板存在、`Dura>0`、
/// 只认 `SLOT_RING_L/SLOT_RING_R`）；登录期在完整 `Abil` 输入之外需要它来跑 `Del/AddItemSkill`
/// 尾段时使用。返回值 = `(FlameRing 本次命中, RecoveryRing 本次命中)`。
#[must_use]
pub fn ring_flags(catalog: &dyn ItemCatalog, use_items: &[Option<ItemInstance>]) -> (bool, bool) {
    let mut flame_ring = false;
    let mut recovery_ring = false;
    for (slot, cell) in use_items.iter().enumerate() {
        let Some(inst) = cell else { continue };
        if inst.index == 0 || inst.dura == 0 {
            // `Dura == 0` 在 `PlayObject.cs:2107-2120` 就 `continue`，不置标志。
            continue;
        }
        if slot != SLOT_RING_L && slot != SLOT_RING_R {
            continue;
        }
        let Some(tpl) = catalog.get(inst.index) else {
            continue;
        };
        if tpl.shape == SHAPE_RING_FIREBALL_ITEM {
            flame_ring = true;
        }
        if tpl.shape == SHAPE_RING_HEALING_ITEM {
            recovery_ring = true;
        }
    }
    (flame_ring, recovery_ring)
}

/// `PlayObject.RecalcAbilitys()` 的**首次调用**纯函数等价物（本片作用域，见模块文档「未做清单」）。
///
/// 等价于 `recalc_abilitys_with_prior(catalog, inputs, &SubAbility::first_call())`。
#[must_use]
pub fn recalc_abilitys(catalog: &dyn ItemCatalog, inputs: &RecalcInputs<'_>) -> RecalcOutput {
    recalc_abilitys_with_prior(catalog, inputs, &SubAbility::first_call())
}

/// `PlayObject.RecalcAbilitys()` 的**重复调用**等价物（oracle 在装备/卸下成功分支会再调一次）。
///
/// `prior` = 调用前的 `SubAbility`（首次调用传 [`SubAbility::first_call`]）。oracle 只把
/// `AntiPoison` 置 0、`AntiMagic` 置 1（`BaseObject.Abil.cs:30-31`），**不重置**
/// `PoisonRecover/HealthRecover/SpellRecover`；道士的 `RecalcHitSpeed` 也**不重置** `HitPoint`
/// ⇒ 这四项在重复调用时累加（`PlayObject.cs:2890-2895`）。本函数把这层状态显式化，
/// 关掉卡内登记的 `T-18`（原 `recalc_abilitys` 只有首次调用语义）。
#[must_use]
pub fn recalc_abilitys_with_prior(
    catalog: &dyn ItemCatalog,
    inputs: &RecalcInputs<'_>,
    prior: &SubAbility,
) -> RecalcOutput {
    recalc_abilitys_with_prior_and_skills(catalog, inputs, prior, SkillPassives::default())
}

/// [`recalc_abilitys_with_prior`] 的**技能被动**版：`skill` = `RecalcHitSpeed` 的技能循环增量
/// （`PlayObject.cs:3681-3712`；IT-17b）。oracle 把技能增量加进 `HitPoint` 后，尾部再叠
/// `AddAbil.HIT`（`PlayObject.cs:2891`）⇒ 本函数在 `hit_base` 上加 `skill.hit_point` 再叠 `add.hit`。
#[must_use]
pub fn recalc_abilitys_with_prior_and_skills(
    catalog: &dyn ItemCatalog,
    inputs: &RecalcInputs<'_>,
    prior: &SubAbility,
    skill: SkillPassives,
) -> RecalcOutput {
    let mut add = AddAbility::default();

    // 登录/升级时 oracle 先跑 `RecalcLevelAbilitys()` 再 `RecalcAbilitys()`（`PlayObject.cs:1308`）。
    let base = level_ability_base(inputs.abil, inputs.job);

    // `WAbil = Abil.Clone()` + 三个重量清零（`BaseObject.Abil.cs:19-27`）。
    let mut max_weight = base.max_weight;
    let mut max_wear_weight = base.max_wear_weight;
    let mut max_hand_weight = base.max_hand_weight;
    let mut wear_weight: u8 = 0;
    let mut hand_weight: u8 = 0;
    // 魔血三件套标记（`PlayObject.cs:2176/2262/2341`）：HP 尾钳跳门 + MoXieSuite 累加。
    let mut mh_necklace = false;
    let mut mh_ring = false;
    let mut mh_bracelet = false;
    // 虹魔三件套标记（`PlayObject.cs:2180/2266/2345`）：SuckupEnemyHealthRate 累加 + 三件 HIT+2。
    let mut sh_necklace = false;
    let mut sh_ring = false;
    let mut sh_bracelet = false;
    let mut moxie_suite: i32 = 0;
    let mut suckup_enemy_health_rate: i32 = 0;
    // T-169：传送戒指（`PlayObject.cs:2235-2237` 的 `RING_SPACEMOVE_ITEM`）。
    let mut teleport = false;
    // P32：复活戒指（`PlayObject.cs:2241` 的 `RING_REVIVAL_ITEM`）。
    let mut revival = false;
    // Lane B：火球/治愈戒指（`PlayObject.cs:2244/2247`，只在 `Dura > 0` 的 Ringl/Ringr 槽上）。
    let mut flame_ring = false;
    let mut recovery_ring = false;

    for (slot, cell) in inputs.use_items.iter().enumerate() {
        let Some(inst) = cell else { continue };
        if inst.index == 0 {
            continue;
        }
        let Some(tpl) = catalog.get(inst.index) else {
            continue;
        };
        if inst.dura == 0 {
            // `PlayObject.cs:2107-2120`：Dura==0 只计入重量，不参与属性累加。
            add_weight(slot, tpl.weight, &mut wear_weight, &mut hand_weight);
            continue;
        }
        apply_item_parameters_for_job(&mut add, tpl, inputs.job);
        apply_item_parameters_ex(
            tpl,
            &mut max_weight,
            &mut max_wear_weight,
            &mut max_hand_weight,
        );
        // `PlayObject.cs:2176/2180/2262/2266/2341/2345`：魔血/虹魔 Shape 置位 + AniCount 累加
        // （只在 `Dura > 0` 的槽上；oracle 的 `switch(i)` 块位于 `Dura == 0 ⇒ continue` 之后）。
        if slot == SLOT_NECKLACE {
            match tpl.shape {
                SHAPE_NECKLACE_OF_MANATOHEALTH => {
                    mh_necklace = true;
                    moxie_suite = moxie_suite.wrapping_add(i32::from(tpl.ani_count));
                }
                SHAPE_NECKLACE_OF_SUCKHEALTH => {
                    sh_necklace = true;
                    suckup_enemy_health_rate =
                        suckup_enemy_health_rate.wrapping_add(i32::from(tpl.ani_count));
                }
                _ => {}
            }
        }
        if slot == SLOT_RING_L || slot == SLOT_RING_R {
            match tpl.shape {
                SHAPE_RING_OF_MANATOHEALTH => {
                    mh_ring = true;
                    moxie_suite = moxie_suite.wrapping_add(i32::from(tpl.ani_count));
                }
                SHAPE_RING_OF_SUCKHEALTH => {
                    sh_ring = true;
                    suckup_enemy_health_rate =
                        suckup_enemy_health_rate.wrapping_add(i32::from(tpl.ani_count));
                }
                _ => {}
            }
        }
        if slot == SLOT_ARMRING_L || slot == SLOT_ARMRING_R {
            match tpl.shape {
                SHAPE_BRACELET_OF_MANATOHEALTH => {
                    mh_bracelet = true;
                    moxie_suite = moxie_suite.wrapping_add(i32::from(tpl.ani_count));
                }
                SHAPE_BRACELET_OF_SUCKHEALTH => {
                    sh_bracelet = true;
                    suckup_enemy_health_rate =
                        suckup_enemy_health_rate.wrapping_add(i32::from(tpl.ani_count));
                }
                _ => {}
            }
        }
        if (slot == SLOT_RING_L || slot == SLOT_RING_R) && tpl.shape == SHAPE_RING_SPACEMOVE_ITEM {
            teleport = true;
        }
        if (slot == SLOT_RING_L || slot == SLOT_RING_R) && tpl.shape == SHAPE_RING_REVIVAL_ITEM {
            revival = true;
        }
        if (slot == SLOT_RING_L || slot == SLOT_RING_R) && tpl.shape == SHAPE_RING_FIREBALL_ITEM {
            flame_ring = true;
        }
        if (slot == SLOT_RING_L || slot == SLOT_RING_R) && tpl.shape == SHAPE_RING_HEALING_ITEM {
            recovery_ring = true;
        }
        add_weight(slot, tpl.weight, &mut wear_weight, &mut hand_weight);
    }

    // `PlayObject.cs:2532-2539`：三件套汇总（在物品循环之后、HP/MP 钳位之前）。
    if mh_necklace && mh_bracelet && mh_ring {
        moxie_suite = moxie_suite.wrapping_add(50);
    }
    if sh_necklace && sh_bracelet && sh_ring {
        add.hit = add.hit.wrapping_add(2);
    }

    // `PlayObject.cs:2793-2816`（`WAbil.MaxHP/MP` 此时等于 base `Abil.MaxHP/MP`；本子集内
    // 没有其它 in-loop 写 MaxHP/MP 的分支）：
    //   ① `MoXieSuite>0`：cap 到 `MaxMP-1`（`MaxMP=0` 时 MoXieSuite=-1，`(ushort)` 回绕），
    //      `MaxMP -= MoXieSuite`、`MaxHP += MoXieSuite`（均 `(ushort)` 截断），
    //      然后 `Race==Play && HP > MaxHP ⇒ HP=MaxHP`；
    //   ② `HP > MaxHP && !mhNecklace && !mhBracelet && !mhRing ⇒ HP=MaxHP`；
    //   ③ `MP > MaxMP ⇒ MP=MaxMP`（无 mh 门）。
    // `:2900-2901` 随后把最终 `WAbil.MaxHP/MaxMP` 覆盖为 `Abil + AddAbil`，故这里对 MaxHP/MaxMP
    // 的临时修改**不进入最终 WAbil**，只影响本段的 HP/MP 钳位结果（oracle 原样怪癖，照抄）。
    // `PlayObject` 的 `Race` 恒为 `ActorRace.Play`（`PlayObject.cs:872`），故门只剩 mh 与大小比较。
    // HP/MP 的输入是**调用前**的当前值（oracle `wOldHP/wOldMP`，真机里 = 记录 HP/MP），不是 `Abil.MaxHP`。
    let mut pre_max_hp = base.max_hp;
    let mut pre_max_mp = base.max_mp;
    let mut hp = inputs.cur_hp;
    let mut mp = inputs.cur_mp;
    if moxie_suite > 0 {
        if moxie_suite >= i32::from(pre_max_mp) {
            moxie_suite = i32::from(pre_max_mp) - 1;
        }
        pre_max_mp = (i32::from(pre_max_mp) - moxie_suite) as u16;
        pre_max_hp = (i32::from(pre_max_hp) + moxie_suite) as u16;
        if hp > pre_max_hp {
            hp = pre_max_hp;
        }
    }
    if hp > pre_max_hp && !(mh_necklace || mh_bracelet || mh_ring) {
        hp = pre_max_hp;
    }
    if mp > pre_max_mp {
        mp = pre_max_mp;
    }

    let (base_hit, base_speed) = hit_speed_base(inputs);
    // `RecalcHitSpeed`（`PlayObject.cs:3659`）按 `Job` 的赋值面：
    //   战士/法师：`HitPoint`、`SpeedPoint` **都被赋值**（不累加）；
    //   道士：只赋值 `SpeedPoint` ⇒ `HitPoint` 取调用前的值（累加）；
    //   其余 Job：`switch` 无分支 ⇒ 两项都取调用前的值。
    let (hit_base, speed_base) = match inputs.job {
        0 | 1 => (base_hit, base_speed),
        2 => (prior.hit_point, base_speed),
        _ => (prior.hit_point, prior.speed_point),
    };
    let sub = SubAbility {
        anti_magic: 1u16.wrapping_add(add.anti_magic),
        hit_point: hit_base
            .wrapping_add(skill.hit_point)
            .wrapping_add(add.hit as u8),
        speed_point: speed_base.wrapping_add(add.speed as u8),
        anti_poison: add.anti_poison as u8,
        // 这三项 oracle 不重置（`PlayObject.cs:2893-2895` 是 `+=`）⇒ 在 `prior` 上累加（T-18）。
        poison_recover: prior.poison_recover.wrapping_add(add.poison_recover),
        health_recover: prior.health_recover.wrapping_add(add.health_recover),
        spell_recover: prior.spell_recover.wrapping_add(add.spell_recover),
    };

    let wabil = Ability {
        ac: word_add(add.ac, base.ac),
        mac: word_add(add.mac, base.mac),
        dc: word_add(add.dc, base.dc),
        mc: word_add(add.mc, base.mc),
        sc: word_add(add.sc, base.sc),
        hp,
        mp,
        max_hp: base.max_hp.wrapping_add(add.hp),
        max_mp: base.max_mp.wrapping_add(add.mp),
        weight: bag_weight(catalog, inputs.bag),
        max_weight,
        wear_weight,
        max_wear_weight,
        hand_weight,
        max_hand_weight,
        ..base
    };

    // `PlayObject.cs:2899` `HitSpeed = AddAbil.HitSpeed;`（在 `RecalcAbilitys` 尾部）。
    // 注意 `BaseObject.Abil.cs:55-63` 对 `AddAbil.HitSpeed` 的 `/2` + `MIN(15, …)` 发生在
    // `base.RecalcAbilitys()` 返回**之前**、物品槽循环**之前**（此时 `AddAbil` 刚被重置为 0：
    // `BaseObject.Abil.cs:17`）⇒ 该段对终值无可观测影响（oracle 原样，不复制死代码）。
    let hit_speed = add.hit_speed;
    RecalcOutput {
        wabil,
        sub,
        add,
        hit_speed,
        teleport,
        revival,
        flame_ring,
        recovery_ring,
        moxie_suite,
        suckup_enemy_health_rate,
    }
}

/// **P3-B5**：`RecalcAbilitys()` 尾部的 `ExtraAbil` 应用（`PlayObject.cs:2815-2846`）。
///
/// 只对 `ExtraAbil[i] > 0` 的槽生效：
/// - `EABIL_DCUP(0)/MCUP(1)/SCUP(2)` ⇒ `MakeWord(Lo, (ushort)(Hi + extra))`
///   （`HUtil32.MakeWord(ushort,ushort)` ⇒ 高字节 **mod 256 截断**，不是饱和）；
/// - `EABIL_HITSPEEDUP(3)` ⇒ `HitSpeed`（本函数只回 `WAbil`；调用方无该字段，登记）；
/// - `EABIL_HPUP(4)/MPUP(5)` ⇒ `MaxHP/MaxMP` 的 `ushort` 回绕加；
/// - `EABIL_PWRRATE(6)` ⇒ DC/MC/SC 的逐字节 `(byte * rate) / 100`。
///
/// **⚠ 不得在生产路径调用（裁定 `qa-extraabil-adjudication-20261120`，2026-11-20）**：
/// oracle 的这段折算（`PlayObject.cs:2818-2846`）随后被**同方法体、无 early return** 的
/// `:2899-2906`（`WAbil = Abil + AddAbil`、`HitSpeed = AddAbil.HitSpeed`）**整体覆盖**
/// ⇒ 对最终 `WAbil`/`HitSpeed` **永远没有影响**。本仓曾由 `recalc_session_ability` 在
/// 最终值之后调用它（顺序与 oracle 相反、叠加**留存**），已停用。
/// 保留本函数仅为对照历史与算术单测；`ExtraAbil` 状态本身仍保留（存档 / 机器人 AI 读）。
/// 修正卡：`docs/issues/openmir2-extraabil-wabil-fix-20261120.md`。
#[allow(dead_code)]
pub fn apply_extra_abil(wabil: &mut Ability, extra: &[u16; 7]) {
    if extra[0] > 0 {
        wabil.dc = make_word_u16(
            u16::from(lo_byte(wabil.dc)),
            u16::from(hi_byte(wabil.dc)).wrapping_add(extra[0]),
        );
    }
    if extra[1] > 0 {
        wabil.mc = make_word_u16(
            u16::from(lo_byte(wabil.mc)),
            u16::from(hi_byte(wabil.mc)).wrapping_add(extra[1]),
        );
    }
    if extra[2] > 0 {
        wabil.sc = make_word_u16(
            u16::from(lo_byte(wabil.sc)),
            u16::from(hi_byte(wabil.sc)).wrapping_add(extra[2]),
        );
    }
    if extra[4] > 0 {
        wabil.max_hp = wabil.max_hp.wrapping_add(extra[4]);
    }
    if extra[5] > 0 {
        wabil.max_mp = wabil.max_mp.wrapping_add(extra[5]);
    }
    if extra[6] > 0 {
        let r = extra[6];
        wabil.dc = make_word_u16(
            (u16::from(lo_byte(wabil.dc)) * r) / 100,
            (u16::from(hi_byte(wabil.dc)) * r) / 100,
        );
        wabil.mc = make_word_u16(
            (u16::from(lo_byte(wabil.mc)) * r) / 100,
            (u16::from(hi_byte(wabil.mc)) * r) / 100,
        );
        wabil.sc = make_word_u16(
            (u16::from(lo_byte(wabil.sc)) * r) / 100,
            (u16::from(hi_byte(wabil.sc)) * r) / 100,
        );
    }
}

/// 尾部合成的 word 相加（byte 重载：两侧都夹 255）。
const fn word_add(a: u16, b: u16) -> u16 {
    let low = clamp_u8((lo_byte(a) as u16) + (lo_byte(b) as u16));
    let high = clamp_u8((hi_byte(a) as u16) + (hi_byte(b) as u16));
    make_word_byte(low, high)
}

const fn clamp_u8(v: u16) -> u8 {
    if v > 255 {
        255
    } else {
        v as u8
    }
}

/// `ApplyItemParameters` 内部的 word 相加（ushort 重载：两侧都不夹/不截断）。
const fn word_add_raw(a: u16, b: u16) -> u16 {
    make_word_u16(
        (lo_byte(a) as u16) + (lo_byte(b) as u16),
        (hi_byte(a) as u16) + (hi_byte(b) as u16),
    )
}

fn add_weight(slot: usize, weight: u8, wear: &mut u8, hand: &mut u8) {
    if slot == SLOT_WEAPON || slot == SLOT_RIGHTHAND {
        *hand = hand.wrapping_add(weight);
    } else {
        *wear = wear.wrapping_add(weight);
    }
}

/// `RecalcHitSpeed`（`PlayObject.cs:3647-3679`）的基线：`HitPoint`/`SpeedPoint`。
fn hit_speed_base(inputs: &RecalcInputs<'_>) -> (u8, u8) {
    // `MessageSettings.DEFHIT/DEFSPEED` 在构造里已写进 HitPoint/SpeedPoint（`BaseObject.cs:388-389`）。
    let mut hit = DEF_HIT as u8;
    let mut speed = DEF_SPEED as u8;
    match inputs.job {
        0 | 1 => {
            hit = (u32::from(DEF_HIT)
                + u32::from(inputs.bonus_abil.hit) / u32::from(inputs.bonus_tick_hit))
                as u8;
            speed = (u32::from(DEF_SPEED)
                + (inputs.bonus_abil.speed / inputs.bonus_tick_speed) as u32)
                as u8;
        }
        2 => {
            speed = (u32::from(DEF_SPEED)
                + (inputs.bonus_abil.speed / inputs.bonus_tick_speed) as u32
                + 3) as u8;
        }
        _ => {}
    }
    (hit, speed)
}

fn bag_weight(catalog: &dyn ItemCatalog, bag: &[u16]) -> u16 {
    let mut result: u16 = 0;
    for &index in bag {
        if let Some(tpl) = catalog.get(index) {
            result = result.wrapping_add(u16::from(tpl.weight));
        }
    }
    result
}

/// `PlayObject.ApplyItemParametersByJob`（`PlayObject.cs:4889-5096`）：在 `ApplyItemParameters`
/// （`PlayObject.cs:4413`）内、`GetUpgradeStdItem` 之后按 `Job` 改写有效物品副本。
///
/// 纯函数；本仓有效物品=模板口径（probe `GetUpgradeStdItem` 为恒等拷贝），故按模板字段改写副本。
/// `MakeWord(ushort, ushort)` 为 `lo | (hi << 8)`（低 16 位 OR，不截 8 位）——`Lo+1/Lo+2/Lo-2`
/// 照 C# `(ushort)` 强转回绕（Lo=255 时 +1 溢入高字节；Lo<2 时 -2 回绕 0xFFFE OR 高字节）。
/// `Job ∉ {0,1,2}` 时 oracle switch 无分支 ⇒ 原样返回。
#[must_use]
pub fn apply_item_parameters_by_job(item: &StdItem, job: u8) -> StdItem {
    let mut it = item.clone();
    let cw = |lo: u16, hi: u16| make_word_u16(lo, hi);
    let cap = |v: u16| if v > 255 { 255 } else { v };
    match job {
        0 => match (item.std_mode, item.shape) {
            (22, 198) => {
                it.dc = cw(
                    u16::from(lo_byte(item.dc)),
                    cap(u16::from(hi_byte(item.dc)) + 4),
                );
                it.mc = 0;
                it.sc = 0;
            }
            (26, 199) => {
                it.dc = cw(
                    u16::from(lo_byte(item.dc)) + 1,
                    cap(u16::from(hi_byte(item.dc)) + 2),
                );
                it.mc = 0;
                it.sc = 0;
                it.ac = cw(
                    u16::from(lo_byte(item.ac)),
                    cap(u16::from(hi_byte(item.ac)) + 1),
                );
            }
            (19, 200) | (10 | 11, 10) | (15, 201) => {
                it.mc = 0;
                it.sc = 0;
            }
            (5 | 6, 37) => {
                it.dc = cw(
                    u16::from(lo_byte(item.dc)) + 1,
                    cap(u16::from(hi_byte(item.dc)) + 28),
                );
                it.mc = 0;
                it.sc = 0;
                it.ac = cw(
                    u16::from(lo_byte(item.ac)).wrapping_sub(2),
                    u16::from(hi_byte(item.ac)),
                );
            }
            (53, 1) => {
                it.dc = cw(
                    u16::from(lo_byte(item.dc)),
                    cap(u16::from(hi_byte(item.dc)) + 2),
                );
                it.mc = 0;
                it.sc = 0;
            }
            (53, 2..=4) => {
                it.dc = cw(
                    u16::from(lo_byte(item.dc)),
                    cap(u16::from(hi_byte(item.dc))),
                );
                it.mc = 0;
                it.sc = 0;
            }
            (10 | 11, 11) => {
                it.dc = cw(
                    u16::from(lo_byte(item.dc)),
                    cap(u16::from(hi_byte(item.dc)) + 2),
                );
                it.mc = 0;
                it.sc = 0;
                it.ac = cw(
                    u16::from(lo_byte(item.ac)) + 2,
                    cap(u16::from(hi_byte(item.ac)) + 4),
                );
                it.mp_add = item.mp_add + 30;
            }
            _ => {}
        },
        1 => match (item.std_mode, item.shape) {
            (22, 198) => {
                it.dc = 0;
                it.sc = 0;
            }
            (26, 199) => {
                it.dc = 0;
                it.sc = 0;
                it.ac = cw(
                    u16::from(lo_byte(item.ac)),
                    cap(u16::from(hi_byte(item.ac)) + 1),
                );
            }
            (19, 200) | (10 | 11, 10) | (15, 201) => {
                it.dc = 0;
                it.sc = 0;
            }
            (5 | 6, 37) => {
                it.sc = 0;
                let hi = u16::from(hi_byte(item.mac));
                it.mac = if hi > 12 {
                    cw(u16::from(lo_byte(item.mac)), hi - 12)
                } else {
                    cw(u16::from(lo_byte(item.mac)), 0)
                };
            }
            (53, 1) => {
                it.dc = 0;
                it.mc = cw(
                    u16::from(lo_byte(item.mc)),
                    cap(u16::from(hi_byte(item.mc)) + 2),
                );
                it.sc = 0;
            }
            (53, 2..=4) => {
                it.dc = 0;
                it.mc = cw(
                    u16::from(lo_byte(item.mc)),
                    cap(u16::from(hi_byte(item.mc))),
                );
                it.sc = 0;
            }
            (10 | 11, 11) => {
                it.dc = 0;
                it.sc = 0;
                it.mac = cw(
                    u16::from(lo_byte(item.mac)) + 1,
                    cap(u16::from(hi_byte(item.mac)) + 2),
                );
                it.hp_add = item.hp_add + 30;
            }
            _ => {}
        },
        2 => match (item.std_mode, item.shape) {
            (22, 198) | (26, 199) => {
                it.mc = 0;
            }
            (19, 200) | (10 | 11, 10) | (15, 201) => {
                it.dc = 0;
                it.mc = 0;
            }
            (5 | 6, 37) => {
                it.dc = cw(
                    u16::from(lo_byte(item.dc)) + 2,
                    cap(u16::from(hi_byte(item.dc)) + 10),
                );
                it.mc = 0;
                it.ac = cw(
                    u16::from(lo_byte(item.ac)).wrapping_sub(2),
                    u16::from(hi_byte(item.ac)),
                );
            }
            (53, 1) => {
                it.dc = 0;
                it.mc = 0;
                it.sc = cw(
                    u16::from(lo_byte(item.sc)),
                    cap(u16::from(hi_byte(item.sc)) + 2),
                );
            }
            (53, 2..=4) => {
                it.dc = 0;
                it.mc = 0;
                it.sc = cw(
                    u16::from(lo_byte(item.sc)),
                    cap(u16::from(hi_byte(item.sc))),
                );
            }
            (10 | 11, 11) => {
                it.dc = cw(
                    u16::from(lo_byte(item.dc)) + 1,
                    cap(u16::from(hi_byte(item.dc))),
                );
                it.mc = 0;
                it.ac = cw(
                    u16::from(lo_byte(item.ac)) + 1,
                    cap(u16::from(hi_byte(item.ac))),
                );
                it.mac = cw(
                    u16::from(lo_byte(item.mac)) + 1,
                    cap(u16::from(hi_byte(item.mac))),
                );
                it.hp_add = item.hp_add + 20;
                it.mp_add = item.mp_add + 10;
            }
            _ => {}
        },
        _ => {}
    }
    it
}

/// [`apply_item_parameters`] 的 job 版：按 `PlayObject.cs:4413` 先 `ApplyItemParametersByJob`
/// 改写有效物品副本，再走同一 `StdMode` 累加。`recalc_abilitys*` 主循环使用本函数；
/// `ApplyItemParametersEx` 在 oracle 中不调 `ByJob`，仍直接吃模板。
pub fn apply_item_parameters_for_job(add: &mut AddAbility, item: &StdItem, job: u8) {
    let eff = apply_item_parameters_by_job(item, job);
    apply_item_parameters(add, &eff);
}

/// `PlayObject.ApplyItemParameters`（`PlayObject.cs:4407`）的本片子集：把有效物品的属性累加进 `AddAbil`。
///
/// 累加影响 `WAbil`/`SubAbility` 的字段与 `HitSpeed`；`WeaponStrong` 按 oracle 的**赋值**语义
/// 落 [`AddAbility::weapon_strong`]（`StdMode 5/6/24/26` + `SpecialPwr ∈ 1..=10`）；`Luck`/`Slowdown`/
/// `Poison`/`UndeadPower` 仍略。
pub fn apply_item_parameters(add: &mut AddAbility, item: &StdItem) {
    match item.std_mode {
        5 | 6 => {
            add.hit = add.hit.wrapping_add(u16::from(hi_byte(item.ac)));
            // `PlayObject.cs:4419` `AddAbil.HitSpeed += RealAttackSpeed(HiByte(Item.MAC))`。
            add_hit_speed(add, real_attack_speed(i32::from(hi_byte(item.mac))));
            // `PlayObject.cs:4424-4426`：`SpecialPwr ∈ 1..=10` ⇒ **赋值**（后写覆盖）。
            if (1..=10).contains(&item.special_pwr) {
                add.weapon_strong = item.special_pwr as u8;
            }
        }
        10 | 11 => {
            add.ac = word_add_raw(add.ac, item.ac);
            add.mac = word_add_raw(add.mac, item.mac);
            add.speed = add.speed.wrapping_add(u16::from(item.agility));
            add.anti_magic = add.anti_magic.wrapping_add(u16::from(item.mg_avoid));
            add.anti_poison = add.anti_poison.wrapping_add(u16::from(item.tox_avoid));
            add.hp = add.hp.wrapping_add(item.hp_add as u16);
            add.mp = add.mp.wrapping_add(item.mp_add as u16);
            apply_eff_hp_mp(add, item.eff_type1, item.eff_rate1, item.eff_value1);
            apply_eff_hp_mp(add, item.eff_type2, item.eff_rate2, item.eff_value2);
        }
        15 => {
            add.ac = word_add_raw(add.ac, item.ac);
            add.mac = word_add_raw(add.mac, item.mac);
            add.hit = add.hit.wrapping_add(u16::from(item.accurate));
            add.anti_magic = add.anti_magic.wrapping_add(u16::from(item.mg_avoid));
            add.anti_poison = add.anti_poison.wrapping_add(u16::from(item.tox_avoid));
        }
        19 => {
            add.anti_magic = add.anti_magic.wrapping_add(u16::from(hi_byte(item.ac)));
            // `PlayObject.cs:4520`。
            add_hit_speed(add, i32::from(item.atk_spd));
            add.hit = add.hit.wrapping_add(u16::from(item.accurate));
        }
        20 => {
            add.hit = add.hit.wrapping_add(u16::from(hi_byte(item.ac)));
            add.speed = add.speed.wrapping_add(u16::from(hi_byte(item.mac)));
            // `PlayObject.cs:4528`。
            add_hit_speed(add, i32::from(item.atk_spd));
            add.anti_magic = add.anti_magic.wrapping_add(u16::from(item.mg_avoid));
        }
        21 => {
            add.health_recover = add.health_recover.wrapping_add(u16::from(hi_byte(item.ac)));
            add.spell_recover = add.spell_recover.wrapping_add(u16::from(hi_byte(item.mac)));
            // `PlayObject.cs:4536-4538`：`+Lo(AC) -Lo(MAC) +AtkSpd`，每步按 `ushort` 回绕。
            add_hit_speed(add, i32::from(lo_byte(item.ac)));
            add_hit_speed(add, -i32::from(lo_byte(item.mac)));
            add_hit_speed(add, i32::from(item.atk_spd));
            add.hit = add.hit.wrapping_add(u16::from(item.accurate));
            add.anti_magic = add.anti_magic.wrapping_add(u16::from(item.mg_avoid));
        }
        22 => {
            add.ac = word_add_raw(add.ac, item.ac);
            add.mac = word_add_raw(add.mac, item.mac);
            // `PlayObject.cs:4547`。
            add_hit_speed(add, i32::from(item.atk_spd));
            add.hit = add.hit.wrapping_add(u16::from(item.accurate));
            add.hp = add.hp.wrapping_add(item.hp_add as u16);
        }
        23 => {
            add.anti_poison = add.anti_poison.wrapping_add(u16::from(hi_byte(item.ac)));
            add.poison_recover = add
                .poison_recover
                .wrapping_add(u16::from(hi_byte(item.mac)));
            // `PlayObject.cs:4556-4558`：`+Lo(AC) -Lo(MAC) +AtkSpd`。
            add_hit_speed(add, i32::from(lo_byte(item.ac)));
            add_hit_speed(add, -i32::from(lo_byte(item.mac)));
            add_hit_speed(add, i32::from(item.atk_spd));
        }
        24 => {
            add.hit = add.hit.wrapping_add(u16::from(hi_byte(item.ac)));
            add.speed = add.speed.wrapping_add(u16::from(hi_byte(item.mac)));
            // `PlayObject.cs:4563-4566`（`case 24: case 26:` 公共前置）：同式赋值。
            if (1..=10).contains(&item.special_pwr) {
                add.weapon_strong = item.special_pwr as u8;
            }
        }
        26 => {
            add.ac = word_add_raw(add.ac, item.ac);
            add.mac = word_add_raw(add.mac, item.mac);
            add.hit = add.hit.wrapping_add(u16::from(item.accurate));
            add.speed = add.speed.wrapping_add(u16::from(item.agility));
            add.mp = add.mp.wrapping_add(item.mp_add as u16);
            // `PlayObject.cs:4563-4566`（`case 24: case 26:` 公共前置）：同式赋值。
            if (1..=10).contains(&item.special_pwr) {
                add.weapon_strong = item.special_pwr as u8;
            }
        }
        52 => {
            add.ac = word_add_raw(add.ac, item.ac);
            add.mac = word_add_raw(add.mac, item.mac);
            add.speed = add.speed.wrapping_add(u16::from(item.agility));
        }
        53 => {
            add.hp = add.hp.wrapping_add(item.hp_add as u16);
            add.mp = add.mp.wrapping_add(item.mp_add as u16);
        }
        54 => {
            add.ac = word_add_raw(add.ac, item.ac);
            add.mac = word_add_raw(add.mac, item.mac);
            add.hit = add.hit.wrapping_add(u16::from(item.accurate));
            add.speed = add.speed.wrapping_add(u16::from(item.agility));
            add.anti_poison = add.anti_poison.wrapping_add(u16::from(item.tox_avoid));
        }
        _ => {
            add.ac = word_add_raw(add.ac, item.ac);
            add.mac = word_add_raw(add.mac, item.mac);
        }
    }
    // 无条件（`PlayObject.cs:4599-4601`）：DC/MC/SC 的高字节夹 255、低字节不夹。
    add.dc = add_word_capped(add.dc, item.dc);
    add.mc = add_word_capped(add.mc, item.mc);
    add.sc = add_word_capped(add.sc, item.sc);
}

/// `GameItemSystem.RealAttackSpeed(short)`（`GameItemSystem.cs:1140-1152`）：
/// `<= 10 ⇒ -v`，否则 `v - 10`。oracle 的调用点传入 `byte`（0..=255），返回 `int`。
const fn real_attack_speed(w_atk_spd: i32) -> i32 {
    if w_atk_spd <= 10 {
        -w_atk_spd
    } else {
        w_atk_spd - 10
    }
}

/// `AddAbil.HitSpeed = (ushort)(AddAbil.HitSpeed + v)` 的逐次回绕（oracle 每步都转 `ushort`）。
const fn add_hit_speed(add: &mut AddAbility, v: i32) {
    add.hit_speed = add.hit_speed.wrapping_add(v as u16);
}

/// `ApplyItemParameters` 尾部的 DC/MC/SC 相加：高字节 `_MIN(255, …)`。
const fn add_word_capped(a: u16, b: u16) -> u16 {
    make_word_u16(
        (lo_byte(a) as u16) + (lo_byte(b) as u16),
        clamp_u8((hi_byte(a) as u16) + (hi_byte(b) as u16)) as u16,
    )
}

/// `EfftypeConst.EFFTYPE_HP_MP_ADD` 分支（`PlayObject.cs:4440-4478`）：`HealthRecover += EffRate`、
/// `SpellRecover += EffValue`，各自夹到 65000。
fn apply_eff_hp_mp(add: &mut AddAbility, eff_type: u8, eff_rate: u8, eff_value: u8) {
    if eff_type != EFFTYPE_HP_MP_ADD {
        return;
    }
    add.health_recover = add
        .health_recover
        .saturating_add(u16::from(eff_rate))
        .min(65000);
    add.spell_recover = add
        .spell_recover
        .saturating_add(u16::from(eff_value))
        .min(65000);
}

/// `PlayObject.ApplyItemParametersEx`（`PlayObject.cs:4610`）的本片子集：mode 52/54 对最大重量的加成。
fn apply_item_parameters_ex(
    item: &StdItem,
    max_weight: &mut u16,
    max_wear_weight: &mut u8,
    max_hand_weight: &mut u8,
) {
    match item.std_mode {
        52 => {
            apply_hand_weight_eff(max_hand_weight, item.eff_type1, item.eff_value1);
            apply_hand_weight_eff(max_hand_weight, item.eff_type2, item.eff_value2);
            apply_wear_weight_eff(max_wear_weight, item.eff_type1, item.eff_value1);
            apply_wear_weight_eff(max_wear_weight, item.eff_type2, item.eff_value2);
        }
        54 => {
            apply_bag_weight_eff(max_weight, item.eff_type1, item.eff_value1);
            apply_bag_weight_eff(max_weight, item.eff_type2, item.eff_value2);
        }
        _ => {}
    }
}

fn apply_hand_weight_eff(target: &mut u8, eff_type: u8, eff_value: u8) {
    if eff_type == EFFTYPE_TWOHAND_WEIGHT_ADD {
        // `_MIN(255, …)` 对 u8 就是饱和加法。
        *target = target.saturating_add(eff_value);
    }
}

fn apply_wear_weight_eff(target: &mut u8, eff_type: u8, eff_value: u8) {
    if eff_type == EFFTYPE_EQUIP_WEIGHT_ADD {
        *target = target.saturating_add(eff_value);
    }
}

fn apply_bag_weight_eff(target: &mut u16, eff_type: u8, eff_value: u8) {
    if eff_type == EFFTYPE_BAG_WEIGHT_ADD {
        *target = target.saturating_add(u16::from(eff_value)).min(65000);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn fixture() -> Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/parity/m3/fixtures/ability_vectors.json"
        );
        let raw = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("oracle 向量夹具缺失/不可读：{path}（{e}）—— 不许静默跳过"));
        serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{path} 不是合法 JSON：{e}"))
    }

    fn u8v(v: &Value) -> u8 {
        v.as_u64().unwrap() as u8
    }
    fn u16v(v: &Value) -> u16 {
        v.as_u64().unwrap() as u16
    }
    fn i16v(v: &Value) -> i16 {
        v.as_i64().unwrap() as i16
    }
    fn i32v(v: &Value) -> i32 {
        v.as_i64().unwrap() as i32
    }

    fn template(v: &Value) -> StdItem {
        StdItem {
            name: v["name"].as_str().unwrap().to_string(),
            std_mode: u8v(&v["std_mode"]),
            shape: u8v(&v["shape"]),
            weight: u8v(&v["weight"]),
            ani_count: u8v(&v["ani_count"]),
            special_pwr: v["special_pwr"].as_i64().unwrap() as i8,
            item_desc: 0,
            looks: 0,
            dura_max: 0,
            ac: u16v(&v["ac"]),
            mac: u16v(&v["mac"]),
            dc: u16v(&v["dc"]),
            mc: u16v(&v["mc"]),
            sc: u16v(&v["sc"]),
            need: 0,
            need_level: 0,
            need_identify: 0,
            price: 0,
            stock: 0,
            atk_spd: u8v(&v["atk_spd"]),
            agility: u8v(&v["agility"]),
            accurate: u8v(&v["accurate"]),
            mg_avoid: u8v(&v["mg_avoid"]),
            strong: 0,
            undead: 0,
            hp_add: i32v(&v["hp_add"]),
            mp_add: i32v(&v["mp_add"]),
            exp_add: 0,
            eff_type1: u8v(&v["eff_type1"]),
            eff_rate1: u8v(&v["eff_rate1"]),
            eff_value1: u8v(&v["eff_value1"]),
            eff_type2: u8v(&v["eff_type2"]),
            eff_rate2: u8v(&v["eff_rate2"]),
            eff_value2: u8v(&v["eff_value2"]),
            slowdown: u8v(&v["slowdown"]),
            tox: u8v(&v["tox"]),
            tox_avoid: u8v(&v["tox_avoid"]),
            unique_item: 0,
            overlap_item: 0,
            light: u8v(&v["light"]),
            item_type: 0,
            item_set: 0,
            reference: String::new(),
        }
    }

    fn catalog(doc: &Value) -> StdItemCatalog {
        let mut c = StdItemCatalog::new();
        for (k, v) in doc["templates"].as_object().unwrap() {
            c.insert(k.parse::<u16>().unwrap(), template(v));
        }
        c
    }

    fn ability(v: &Value) -> Ability {
        Ability {
            level: u8v(&v["level"]),
            reserved1: u8v(&v["reserved1"]),
            ac: u16v(&v["ac"]),
            mac: u16v(&v["mac"]),
            dc: u16v(&v["dc"]),
            mc: u16v(&v["mc"]),
            sc: u16v(&v["sc"]),
            hp: u16v(&v["hp"]),
            mp: u16v(&v["mp"]),
            max_hp: u16v(&v["max_hp"]),
            max_mp: u16v(&v["max_mp"]),
            reserved2: i16v(&v["reserved2"]),
            exp_count: u8v(&v["exp_count"]),
            exp_max_count: u8v(&v["exp_max_count"]),
            exp: i32v(&v["exp"]),
            max_exp: i32v(&v["max_exp"]),
            weight: u16v(&v["weight"]),
            max_weight: u16v(&v["max_weight"]),
            wear_weight: u8v(&v["wear_weight"]),
            max_wear_weight: u8v(&v["max_wear_weight"]),
            hand_weight: u8v(&v["hand_weight"]),
            max_hand_weight: u8v(&v["max_hand_weight"]),
        }
    }

    fn bonus_tick(doc: &Value, job: u8) -> (u8, i32) {
        let key = match job {
            1 => "bonus_tick_wizard",
            2 => "bonus_tick_taos",
            _ => "bonus_tick_warr",
        };
        let t = &doc["defaults"][key];
        (u8v(&t["hit"]), i32v(&t["speed"]))
    }

    /// A. 夹具里每条用例的 `WAbil`(22 字段) + `SubAbility`(7 字段) + `feature` 都必须逐字段相同。
    #[test]
    fn matches_oracle_ability_fixture() {
        let doc = fixture();
        let cat = catalog(&doc);
        let cases = doc["cases"].as_array().expect("cases 数组");
        assert!(cases.len() >= 20, "夹具用例数异常：{}", cases.len());
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let job = u8v(&case["job"]);
            let abil = ability(&case["abil"]);
            let ba = &case["bonus_abil"];
            let bonus = NakedAbility {
                dc: u16v(&ba["dc"]),
                mc: u16v(&ba["mc"]),
                sc: u16v(&ba["sc"]),
                ac: u16v(&ba["ac"]),
                mac: u16v(&ba["mac"]),
                hp: u16v(&ba["hp"]),
                mp: u16v(&ba["mp"]),
                hit: u8v(&ba["hit"]),
                speed: i32v(&ba["speed"]),
                reserved: u8v(&ba["reserved"]),
            };
            let (tick_hit, tick_speed) = bonus_tick(&doc, job);
            let mut use_items = vec![None; USE_ITEMS_LEN];
            for it in case["items"].as_array().unwrap() {
                let slot = it["slot"].as_u64().unwrap() as usize;
                use_items[slot] = Some(ItemInstance {
                    index: u16v(&it["index"]),
                    dura: u16v(&it["dura"]),
                });
            }
            let bag: Vec<u16> = case["bag"].as_array().unwrap().iter().map(u16v).collect();
            let inputs = RecalcInputs {
                job,
                abil: &abil,
                bonus_abil: &bonus,
                bonus_tick_hit: tick_hit,
                bonus_tick_speed: tick_speed,
                cur_hp: u16v(&case["hp_before"]),
                cur_mp: u16v(&case["mp_before"]),
                use_items: &use_items,
                bag: &bag,
            };
            let got = recalc_abilitys(&cat, &inputs);
            let expect = &case["expect_wabil"];
            assert_eq!(got.wabil, ability(expect), "{name}: WAbil 与 oracle 不符");
            assert_eq!(
                got.moxie_suite,
                i32v(&case["expect_moxie_suite"]),
                "{name}: MoXieSuite 与 oracle 不符"
            );
            assert_eq!(
                got.suckup_enemy_health_rate,
                i32v(&case["expect_suckup_enemy_health_rate"]),
                "{name}: SuckupEnemyHealthRate 与 oracle 不符"
            );

            let es = &case["expect_sub"];
            assert_eq!(
                got.sub.anti_magic,
                u16v(&es["anti_magic"]),
                "{name}: AntiMagic"
            );
            assert_eq!(got.sub.hit_point, u8v(&es["hit_point"]), "{name}: HitPoint");
            assert_eq!(
                got.sub.speed_point,
                u8v(&es["speed_point"]),
                "{name}: SpeedPoint"
            );
            assert_eq!(
                got.sub.anti_poison,
                u8v(&es["anti_poison"]),
                "{name}: AntiPoison"
            );
            assert_eq!(
                got.sub.poison_recover,
                u16v(&es["poison_recover"]),
                "{name}: PoisonRecover"
            );
            assert_eq!(
                got.sub.health_recover,
                u16v(&es["health_recover"]),
                "{name}: HealthRecover"
            );
            assert_eq!(
                got.sub.spell_recover,
                u16v(&es["spell_recover"]),
                "{name}: SpellRecover"
            );

            // 重复调用（装备/卸下成功分支）：oracle 不重置三项 recover 与道士 HitPoint ⇒ 累加（T-18）。
            let repeat = recalc_abilitys_with_prior(&cat, &inputs, &got.sub);
            let esr = &case["expect_sub_repeat"];
            assert_eq!(
                repeat.sub.anti_magic,
                u16v(&esr["anti_magic"]),
                "{name}: 重复调用 AntiMagic"
            );
            assert_eq!(
                repeat.sub.hit_point,
                u8v(&esr["hit_point"]),
                "{name}: 重复调用 HitPoint"
            );
            assert_eq!(
                repeat.sub.speed_point,
                u8v(&esr["speed_point"]),
                "{name}: 重复调用 SpeedPoint"
            );
            assert_eq!(
                repeat.sub.anti_poison,
                u8v(&esr["anti_poison"]),
                "{name}: 重复调用 AntiPoison"
            );
            assert_eq!(
                repeat.sub.poison_recover,
                u16v(&esr["poison_recover"]),
                "{name}: 重复调用 PoisonRecover"
            );
            assert_eq!(
                repeat.sub.health_recover,
                u16v(&esr["health_recover"]),
                "{name}: 重复调用 HealthRecover"
            );
            assert_eq!(
                repeat.sub.spell_recover,
                u16v(&esr["spell_recover"]),
                "{name}: 重复调用 SpellRecover"
            );

            let feature =
                equipped_feature(&cat, &use_items, u8v(&case["gender"]), u8v(&case["hair"]));
            assert_eq!(
                i64::from(feature),
                case["expect_feature"].as_i64().unwrap(),
                "{name}: feature 与 oracle 不符"
            );
        }
    }

    /// B. 金标准锚点：`naked_warr_golden` 必须逐字段等于 M0 抓包 ident=52/752
    ///（`tests/golden/session-20261010-c2-hook`）——把"接缝 ↔ 真机帧"钉在一起。
    #[test]
    fn naked_case_reproduces_m0_golden() {
        let doc = fixture();
        let cat = catalog(&doc);
        let case = doc["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "naked_warr_golden")
            .expect("夹具必须含 naked_warr_golden");
        let abil = ability(&case["abil"]);
        let bonus = NakedAbility {
            dc: 0,
            mc: 0,
            sc: 0,
            ac: 0,
            mac: 0,
            hp: 0,
            mp: 0,
            hit: 0,
            speed: 0,
            reserved: 0,
        };
        let use_items = vec![None; USE_ITEMS_LEN];
        let bag = vec![1201u16; 14];
        let inputs = RecalcInputs {
            job: 0,
            abil: &abil,
            bonus_abil: &bonus,
            bonus_tick_hit: 20,
            bonus_tick_speed: 35,
            cur_hp: 15,
            cur_mp: 15,
            use_items: &use_items,
            bag: &bag,
        };
        let got = recalc_abilitys(&cat, &inputs);
        // 金标准 52（`SM_ABILITY` 体 decode）：level=1 / ac=0 / mac=0 / dc=0x0101 / mc=0 / sc=0 /
        // hp=15 / mp=15 / max_hp=19 / max_mp=15 / exp=0 / max_exp=10 / weight=14 / max_weight=50 /
        // max_wear_weight=15 / max_hand_weight=12。
        assert_eq!(got.wabil.level, 1);
        assert_eq!((got.wabil.ac, got.wabil.mac, got.wabil.dc), (0, 0, 0x0101));
        assert_eq!((got.wabil.mc, got.wabil.sc), (0, 0));
        assert_eq!((got.wabil.hp, got.wabil.mp), (15, 15));
        assert_eq!((got.wabil.max_hp, got.wabil.max_mp), (19, 15));
        assert_eq!((got.wabil.weight, got.wabil.max_weight), (14, 50));
        assert_eq!(
            (got.wabil.max_wear_weight, got.wabil.max_hand_weight),
            (15, 12)
        );
        assert_eq!(
            got.sub.to_frame_bytes(),
            [1, 5, 15, 0, 0, 0, 0],
            "金标准 752：AntiMagic=1 / HitPoint=5 / SpeedPoint=15 / 其余 0"
        );
    }

    /// C. 位/字节原语锚点：`MakeWord` 的两个重载语义不同（改坏必红）。
    #[test]
    fn make_word_overloads_are_distinct() {
        // byte 重载：两者都已是 byte，不会有溢出。
        assert_eq!(make_word_byte(0x12, 0x34), 0x3412);
        // ushort 重载：低字节 0x190 的第 8 位会串进高字节（oracle 的原样行为）。
        assert_eq!(make_word_u16(0x0190, 0x0002), 0x0390);
        assert_ne!(
            word_add_raw(0x00C8, 0x00C8),
            word_add(0x00C8, 0x00C8),
            "ApplyItemParameters 的 ushort 相加与尾部合成的 byte 相加必须不同"
        );
    }

    /// D. `AntiMagic` 基线必须来自 `AddAbil`（基线 1）——把 1 改成 0 必红。
    #[test]
    fn anti_magic_baseline_is_one() {
        let doc = fixture();
        let cat = catalog(&doc);
        let case = doc["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "naked_wizard")
            .unwrap();
        let abil = ability(&case["abil"]);
        let bonus = NakedAbility {
            dc: 0,
            mc: 0,
            sc: 0,
            ac: 0,
            mac: 0,
            hp: 0,
            mp: 0,
            hit: 0,
            speed: 0,
            reserved: 0,
        };
        let use_items = vec![None; USE_ITEMS_LEN];
        let inputs = RecalcInputs {
            job: 1,
            abil: &abil,
            bonus_abil: &bonus,
            bonus_tick_hit: 25,
            bonus_tick_speed: 35,
            cur_hp: abil.hp,
            cur_mp: abil.mp,
            use_items: &use_items,
            bag: &[],
        };
        assert_eq!(recalc_abilitys(&cat, &inputs).sub.anti_magic, 1);
    }

    /// E. owner brief §14：登录时的**原始记录** `Abil`（`C# DBSrv.GetAbilGetRecord`，
    /// `PlayDataStorage.Query.cs:268-309` 不读 `characters_ablity.MaxHP/MAxMP` ⇒ 记录里它们是 0）
    /// 必须由等级公式（`RecalcLevelAbilitys()`）补出非 0 的 `MaxHP/MaxMP` 与等级 `DC`
    /// —— 这就是真机 ③ 的 `52 max_hp/max_mp=0` 缺陷。
    /// 红检：把 [`level_ability_base`] 改成不改写 `Abil`（等价于等级输入为 0）⇒ 本用例必红。
    #[test]
    fn login_record_derives_max_hp_and_mp_from_level() {
        let doc = fixture();
        let cat = catalog(&doc);
        for (name, exp_max_hp, exp_max_mp, exp_dc) in [
            ("login_record_warr", 19u16, 15u16, 257u16),
            ("login_record_wizard", 16, 18, 256),
            ("login_record_taos", 17, 13, 256),
        ] {
            let case = doc["cases"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["name"] == name)
                .unwrap_or_else(|| panic!("夹具必须含 {name}"));
            let abil = ability(&case["abil"]);
            assert_eq!(
                (abil.max_hp, abil.max_mp, abil.dc),
                (0, 0, 0),
                "{name}: 夹具输入的原始记录必须是 MaxHP/MaxMP/DC=0（DBSrv 不读 MaxHP/MAxMP）"
            );
            let bonus = NakedAbility {
                dc: 0,
                mc: 0,
                sc: 0,
                ac: 0,
                mac: 0,
                hp: 0,
                mp: 0,
                hit: 0,
                speed: 0,
                reserved: 0,
            };
            let use_items = vec![None; USE_ITEMS_LEN];
            let inputs = RecalcInputs {
                job: u8v(&case["job"]),
                abil: &abil,
                bonus_abil: &bonus,
                bonus_tick_hit: 20,
                bonus_tick_speed: 35,
                cur_hp: u16v(&case["hp_before"]),
                cur_mp: u16v(&case["mp_before"]),
                use_items: &use_items,
                bag: &[],
            };
            let got = recalc_abilitys(&cat, &inputs);
            assert_eq!(got.wabil.max_hp, exp_max_hp, "{name}: MaxHP 须由等级派生");
            assert_eq!(got.wabil.max_mp, exp_max_mp, "{name}: MaxMP 须由等级派生");
            assert_eq!(got.wabil.dc, exp_dc, "{name}: DC 须由等级派生");
            assert_ne!(got.wabil.max_hp, 0, "{name}: MaxHP 不许为 0");
            assert_ne!(got.wabil.max_mp, 0, "{name}: MaxMP 不许为 0");
            // 与探针实测的整字段一致（不只这 3 项）。
            assert_eq!(
                got.wabil,
                ability(&case["expect_wabil"]),
                "{name}: WAbil 与 oracle 不符"
            );
        }
    }

    /// F. `PlayObject.cs:2809-2816` 尾钳（owner rule；reviewer-6 在 `3434f219` 上标出未建模）：
    /// HP 钳到当时的 `WAbil.MaxHP`（= `Abil.MaxHP`）但**穿魔血三件套任一件时跳过**；MP 钳到
    /// `Abil.MaxMP`（无门）。输入取 `hp_before/mp_before`（oracle `wOldHP/wOldMP` = 记录 HP/MP），
    /// 不是 `cur_hp/cur_mp`（后者是钳后的输出）。
    ///
    /// 红检（逐条改坏必红）：
    /// ① 去掉/旁路 HP 钳 ⇒ `login_record_wizard` 出 19≠16 ⇒ 本用例 + 用例 A 必红；
    /// ② 去掉 mh 门（永远钳 HP）⇒ `clamp_hp_skipped_by_mh_necklace` 出 16≠19 ⇒ 本用例必红。
    #[test]
    fn hp_clamp_gated_by_mh_set_and_mp_clamped_unconditionally() {
        let doc = fixture();
        let cat = catalog(&doc);
        // (用例名, hp, mp, max_hp, max_mp) —— 期望值全部来自 C# 探针实测（`fixtures/ability_vectors.json`）。
        for (name, exp_hp, exp_mp, exp_max_hp, exp_max_mp) in [
            ("login_record_wizard", 16u16, 15u16, 16u16, 18u16),
            ("login_record_taos", 17, 13, 17, 13),
            ("clamp_mp_above_max_naked", 16, 18, 16, 18),
            ("clamp_hp_skipped_by_mh_necklace", 19, 18, 16, 18),
        ] {
            let case = doc["cases"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["name"] == name)
                .unwrap_or_else(|| panic!("夹具必须含 {name}"));
            assert_eq!(
                u16v(&case["hp_before"]),
                u16v(&case["abil"]["hp"]),
                "{name}: 输入 HP 必须取原始记录 HP（oracle wOldHP）"
            );
            let abil = ability(&case["abil"]);
            let ba = &case["bonus_abil"];
            let bonus = NakedAbility {
                dc: u16v(&ba["dc"]),
                mc: u16v(&ba["mc"]),
                sc: u16v(&ba["sc"]),
                ac: u16v(&ba["ac"]),
                mac: u16v(&ba["mac"]),
                hp: u16v(&ba["hp"]),
                mp: u16v(&ba["mp"]),
                hit: u8v(&ba["hit"]),
                speed: i32v(&ba["speed"]),
                reserved: u8v(&ba["reserved"]),
            };
            let (tick_hit, tick_speed) = bonus_tick(&doc, u8v(&case["job"]));
            let mut use_items = vec![None; USE_ITEMS_LEN];
            for it in case["items"].as_array().unwrap() {
                let slot = it["slot"].as_u64().unwrap() as usize;
                use_items[slot] = Some(ItemInstance {
                    index: u16v(&it["index"]),
                    dura: u16v(&it["dura"]),
                });
            }
            let inputs = RecalcInputs {
                job: u8v(&case["job"]),
                abil: &abil,
                bonus_abil: &bonus,
                bonus_tick_hit: tick_hit,
                bonus_tick_speed: tick_speed,
                cur_hp: u16v(&case["hp_before"]),
                cur_mp: u16v(&case["mp_before"]),
                use_items: &use_items,
                bag: &[],
            };
            let got = recalc_abilitys(&cat, &inputs);
            assert_eq!(got.wabil.hp, exp_hp, "{name}: HP 尾钳不符");
            assert_eq!(got.wabil.mp, exp_mp, "{name}: MP 尾钳不符");
            assert_eq!(got.wabil.max_hp, exp_max_hp, "{name}: MaxHP 不符");
            assert_eq!(got.wabil.max_mp, exp_max_mp, "{name}: MaxMP 不符");
            assert_eq!(
                got.wabil,
                ability(&case["expect_wabil"]),
                "{name}: WAbil 与 oracle 不符"
            );
        }
    }

    /// G. `T-18` 的**重复调用**必须有牙齿：夹具里至少 2 条用例的三项 recover 非 0，且
    /// `recalc_abilitys_with_prior(prior = 首次输出)` 必须**比 `prior` 多出** `AddAbil` 那一份（累加），
    /// 并与探针在同一对象上再调一次实测的 `expect_sub_repeat` 逐字段相同。
    ///
    /// 红检：把 [`recalc_abilitys_with_prior`] 的 `prior.*_recover` 改回 0（= 首次调用语义）
    /// ⇒ `charm_mode21`/`bracelet_mode23`/`dress_mode10`/`full_plain_set` 等用例必红。
    #[test]
    fn repeat_call_accumulation_has_teeth() {
        let doc = fixture();
        let cat = catalog(&doc);
        let mut seen = 0usize;
        for case in doc["cases"].as_array().unwrap() {
            let es = &case["expect_sub"];
            let recover = u16v(&es["poison_recover"])
                + u16v(&es["health_recover"])
                + u16v(&es["spell_recover"]);
            if recover == 0 {
                continue;
            }
            let name = case["name"].as_str().unwrap();
            let job = u8v(&case["job"]);
            let abil = ability(&case["abil"]);
            let ba = &case["bonus_abil"];
            let bonus = NakedAbility {
                dc: u16v(&ba["dc"]),
                mc: u16v(&ba["mc"]),
                sc: u16v(&ba["sc"]),
                ac: u16v(&ba["ac"]),
                mac: u16v(&ba["mac"]),
                hp: u16v(&ba["hp"]),
                mp: u16v(&ba["mp"]),
                hit: u8v(&ba["hit"]),
                speed: i32v(&ba["speed"]),
                reserved: u8v(&ba["reserved"]),
            };
            let (tick_hit, tick_speed) = bonus_tick(&doc, job);
            let mut use_items = vec![None; USE_ITEMS_LEN];
            for it in case["items"].as_array().unwrap() {
                let slot = it["slot"].as_u64().unwrap() as usize;
                use_items[slot] = Some(ItemInstance {
                    index: u16v(&it["index"]),
                    dura: u16v(&it["dura"]),
                });
            }
            let bag: Vec<u16> = case["bag"].as_array().unwrap().iter().map(u16v).collect();
            let inputs = RecalcInputs {
                job,
                abil: &abil,
                bonus_abil: &bonus,
                bonus_tick_hit: tick_hit,
                bonus_tick_speed: tick_speed,
                cur_hp: u16v(&case["hp_before"]),
                cur_mp: u16v(&case["mp_before"]),
                use_items: &use_items,
                bag: &bag,
            };
            let first = recalc_abilitys(&cat, &inputs);
            let repeat = recalc_abilitys_with_prior(&cat, &inputs, &first.sub);
            let esr = &case["expect_sub_repeat"];
            assert_eq!(
                repeat.sub,
                {
                    SubAbility {
                        anti_magic: u16v(&esr["anti_magic"]),
                        hit_point: u8v(&esr["hit_point"]),
                        speed_point: u8v(&esr["speed_point"]),
                        anti_poison: u8v(&esr["anti_poison"]),
                        poison_recover: u16v(&esr["poison_recover"]),
                        health_recover: u16v(&esr["health_recover"]),
                        spell_recover: u16v(&esr["spell_recover"]),
                    }
                },
                "{name}: 重复调用 SubAbility 与 oracle 不符"
            );
            assert!(
                repeat.sub.poison_recover > first.sub.poison_recover
                    || repeat.sub.health_recover > first.sub.health_recover
                    || repeat.sub.spell_recover > first.sub.spell_recover,
                "{name}: 第二次调用必须比第一次多（累加），否则本用例不构成 T-18 的牙齿"
            );
            seen += 1;
        }
        assert!(
            seen >= 2,
            "夹具必须含 ≥ 2 条 recover 非 0 的用例（实得 {seen}）——否则 T-18 是白测"
        );
    }

    /// **PL-1 / P32**：复活戒指的 `Shape==114` 命中只来自 **Ringr/Ringl** 槽，且 `Dura==0`
    /// 的槽被跳过（`PlayObject.cs:2105` 的 `Dura == 0 ⇒ continue` 早于 `case Ringr/Ringl` 的
    /// `switch (Shape)`）。红检：把 slot 门去掉（任意槽命中）⇒ 第二段必红；
    /// 把 `revival` 恒 false ⇒ 第一段必红。
    #[test]
    fn recalc_reports_revival_ring_only_from_durable_ring_slots() {
        let ring = StdItem {
            name: "RevivalRing".to_string(),
            std_mode: 22,
            shape: 114,
            dura_max: 5000,
            ..StdItem::default()
        };
        let cat = StdItemCatalog::from_items([(1u16, ring.clone())]);
        let abil = Ability {
            level: 1,
            ..Ability::default()
        };
        let bonus = NakedAbility {
            dc: 0,
            mc: 0,
            sc: 0,
            ac: 0,
            mac: 0,
            hp: 0,
            mp: 0,
            hit: 0,
            speed: 0,
            reserved: 0,
        };

        let mut slots = vec![None; USE_ITEMS_LEN];
        slots[SLOT_RING_L] = Some(ItemInstance {
            index: 1,
            dura: 5000,
        });
        let inputs = RecalcInputs {
            job: 0,
            abil: &abil,
            bonus_abil: &bonus,
            bonus_tick_hit: 25,
            bonus_tick_speed: 35,
            cur_hp: 0,
            cur_mp: 0,
            use_items: &slots,
            bag: &[],
        };
        assert!(
            recalc_abilitys(&cat, &inputs).revival,
            "Ringl + Shape 114 + Dura>0 ⇒ revival=true"
        );

        slots[SLOT_RING_L] = None;
        slots[SLOT_RING_R] = Some(ItemInstance { index: 1, dura: 1 });
        let inputs = RecalcInputs {
            job: 0,
            abil: &abil,
            bonus_abil: &bonus,
            bonus_tick_hit: 25,
            bonus_tick_speed: 35,
            cur_hp: 0,
            cur_mp: 0,
            use_items: &slots,
            bag: &[],
        };
        assert!(recalc_abilitys(&cat, &inputs).revival, "Ringr 同样命中");

        // 放在非戒指槽 ⇒ 不命中（oracle 的 `switch (i)` 只到 Ringr/Ringl）。
        slots[SLOT_RING_R] = None;
        slots[SLOT_DRESS] = Some(ItemInstance {
            index: 1,
            dura: 5000,
        });
        let inputs = RecalcInputs {
            job: 0,
            abil: &abil,
            bonus_abil: &bonus,
            bonus_tick_hit: 25,
            bonus_tick_speed: 35,
            cur_hp: 0,
            cur_mp: 0,
            use_items: &slots,
            bag: &[],
        };
        assert!(
            !recalc_abilitys(&cat, &inputs).revival,
            "非戒指槽的 Shape 114 不置 Revival"
        );

        // Dura==0 的戒指被 `continue` 跳过 ⇒ 不置位。
        slots[SLOT_DRESS] = None;
        slots[SLOT_RING_L] = Some(ItemInstance { index: 1, dura: 0 });
        let inputs = RecalcInputs {
            job: 0,
            abil: &abil,
            bonus_abil: &bonus,
            bonus_tick_hit: 25,
            bonus_tick_speed: 35,
            cur_hp: 0,
            cur_mp: 0,
            use_items: &slots,
            bag: &[],
        };
        assert!(
            !recalc_abilitys(&cat, &inputs).revival,
            "Dura==0 的戒指不置 Revival（oracle 在 Shape 分支前 continue）"
        );
    }

    /// **T-169**：传送戒指 `Shape==112`（`PlayObject.cs:2235-2237`）派生：只认 Ringl/Ringr
    /// 且 `Dura > 0`（Dura==0 在 Shape 分支前 `continue`）；其它槽/其它 Shape 不置位。
    #[test]
    fn recalc_reports_teleport_ring_only_from_durable_ring_slots() {
        let ring = StdItem {
            name: "TeleportRing".to_string(),
            std_mode: 22,
            shape: 112,
            dura_max: 5000,
            ..StdItem::default()
        };
        let cat = StdItemCatalog::from_items([(1u16, ring)]);
        let abil = Ability {
            level: 1,
            ..Ability::default()
        };
        let bonus = NakedAbility {
            dc: 0,
            mc: 0,
            sc: 0,
            ac: 0,
            mac: 0,
            hp: 0,
            mp: 0,
            hit: 0,
            speed: 0,
            reserved: 0,
        };
        let run = |slots: &[Option<ItemInstance>]| {
            recalc_abilitys(
                &cat,
                &RecalcInputs {
                    job: 0,
                    abil: &abil,
                    bonus_abil: &bonus,
                    bonus_tick_hit: 25,
                    bonus_tick_speed: 35,
                    cur_hp: 0,
                    cur_mp: 0,
                    use_items: slots,
                    bag: &[],
                },
            )
            .teleport
        };
        let mut slots = vec![None; USE_ITEMS_LEN];
        slots[SLOT_RING_L] = Some(ItemInstance {
            index: 1,
            dura: 5000,
        });
        assert!(run(&slots), "Ringl + Shape 112 + Dura>0 ⇒ teleport=true");
        slots[SLOT_RING_L] = None;
        slots[SLOT_RING_R] = Some(ItemInstance { index: 1, dura: 1 });
        assert!(run(&slots), "Ringr 同样命中");
        slots[SLOT_RING_R] = None;
        slots[SLOT_DRESS] = Some(ItemInstance {
            index: 1,
            dura: 5000,
        });
        assert!(!run(&slots), "非戒指槽的 Shape 112 不置 Teleport");
        slots[SLOT_DRESS] = None;
        slots[SLOT_RING_L] = Some(ItemInstance { index: 1, dura: 0 });
        assert!(
            !run(&slots),
            "Dura==0 的传送戒指不置 Teleport（oracle Shape 分支前 continue）"
        );
        let other = StdItem {
            name: "RevivalRing".to_string(),
            std_mode: 22,
            shape: 114,
            dura_max: 5000,
            ..StdItem::default()
        };
        let cat_other = StdItemCatalog::from_items([(1u16, other)]);
        slots[SLOT_RING_L] = Some(ItemInstance {
            index: 1,
            dura: 5000,
        });
        let out = recalc_abilitys(
            &cat_other,
            &RecalcInputs {
                job: 0,
                abil: &abil,
                bonus_abil: &bonus,
                bonus_tick_hit: 25,
                bonus_tick_speed: 35,
                cur_hp: 0,
                cur_mp: 0,
                use_items: &slots,
                bag: &[],
            },
        );
        assert!(!out.teleport, "其它戒指 Shape(114) 不置 Teleport");
    }

    /// **Lane B**：`Shape 115/116` 戒指标志（`PlayObject.cs:2244-2249`）：
    /// 只认 Ringl/Ringr、只认 `Dura > 0`；且轻量 [`ring_flags`] 与完整 `recalc_abilitys` 同口径。
    #[test]
    fn recalc_reports_flame_and_recovery_rings_only_from_durable_ring_slots() {
        let fire = StdItem {
            name: "FireRing".to_string(),
            std_mode: 22,
            shape: 115,
            dura_max: 5000,
            ..StdItem::default()
        };
        let heal = StdItem {
            name: "HealRing".to_string(),
            std_mode: 22,
            shape: 116,
            dura_max: 5000,
            ..StdItem::default()
        };
        let cat = StdItemCatalog::from_items([(1u16, fire), (2u16, heal)]);
        let abil = Ability {
            level: 1,
            ..Ability::default()
        };
        let bonus = NakedAbility {
            dc: 0,
            mc: 0,
            sc: 0,
            ac: 0,
            mac: 0,
            hp: 0,
            mp: 0,
            hit: 0,
            speed: 0,
            reserved: 0,
        };
        let run = |slots: &[Option<ItemInstance>]| {
            let inputs = RecalcInputs {
                job: 0,
                abil: &abil,
                bonus_abil: &bonus,
                bonus_tick_hit: 25,
                bonus_tick_speed: 35,
                cur_hp: 0,
                cur_mp: 0,
                use_items: slots,
                bag: &[],
            };
            let out = recalc_abilitys(&cat, &inputs);
            assert_eq!(
                (out.flame_ring, out.recovery_ring),
                ring_flags(&cat, slots),
                "ring_flags 必须与 RecalcAbilitys 主循环同口径"
            );
            (out.flame_ring, out.recovery_ring)
        };

        let mut slots = vec![None; USE_ITEMS_LEN];
        slots[SLOT_RING_L] = Some(ItemInstance { index: 1, dura: 1 });
        assert_eq!(
            run(&slots),
            (true, false),
            "Ringl + 115 + Dura>0 ⇒ FlameRing"
        );

        slots[SLOT_RING_L] = None;
        slots[SLOT_RING_R] = Some(ItemInstance { index: 2, dura: 1 });
        assert_eq!(
            run(&slots),
            (false, true),
            "Ringr + 116 + Dura>0 ⇒ RecoveryRing"
        );

        // 牙 3：Dura==0 不置标志（`PlayObject.cs:2107-2120` 的 continue 在 Shape 分支之前）。
        slots[SLOT_RING_R] = Some(ItemInstance { index: 2, dura: 0 });
        assert_eq!(
            run(&slots),
            (false, false),
            "Dura==0 的治愈戒指不置 RecoveryRing"
        );

        // 非戒指槽（Dress）上的 115/116 不置标志。
        slots[SLOT_RING_R] = None;
        slots[SLOT_DRESS] = Some(ItemInstance { index: 1, dura: 1 });
        assert_eq!(run(&slots), (false, false), "非 Ringl/Ringr 槽不置标志");

        // 两个戒指同时命中。
        slots[SLOT_DRESS] = None;
        slots[SLOT_RING_L] = Some(ItemInstance { index: 1, dura: 1 });
        slots[SLOT_RING_R] = Some(ItemInstance { index: 2, dura: 1 });
        assert_eq!(run(&slots), (true, true), "两枚戒指同时命中");
    }
    /// **Desc[7] 升级差量**（`GameItemSystem.cs:745-750`，仅 StdMode 5/6）：`Desc[7] ∈ 1..=10`
    /// 且模板 `SpecialPwr >= 0` 时覆盖模板值；`24/26` 不受 Desc[7] 影响（oracle 无该支）。
    #[test]
    fn weapon_strong_of_consumes_upgrade_desc7_for_weapons() {
        let mut catalog = StdItemCatalog::new();
        let mk_tpl = |std_mode: u8, special_pwr: i8| StdItem {
            std_mode,
            special_pwr,
            ..Default::default()
        };
        catalog.insert(10, mk_tpl(5, 3));
        catalog.insert(20, mk_tpl(6, 0));
        catalog.insert(30, mk_tpl(24, 2));
        // `Dura > 0`：oracle 对 `Dura == 0` 的槽整槽跳过（`PlayObject.cs:2105-2120`），
        // 本用例只验 `Desc[7]` 覆盖口径，必须落在会被计入的分支上。
        let mk_item = |index: u16, d7: u8| {
            let mut desc = [0u8; 14];
            desc[7] = d7;
            Some(crate::bag::BagItem {
                make_index: 1,
                index,
                dura: 1,
                dura_max: 0,
                desc,
            })
        };
        assert_eq!(
            weapon_strong_of(&[mk_item(10, 0)], &catalog),
            3,
            "无升级 ⇒ 模板值"
        );
        assert_eq!(
            weapon_strong_of(&[mk_item(10, 5)], &catalog),
            5,
            "Desc[7]=5 覆盖模板 3"
        );
        assert_eq!(
            weapon_strong_of(&[mk_item(20, 7)], &catalog),
            7,
            "模板 0 且 Desc[7] 命中 ⇒ 7"
        );
        assert_eq!(
            weapon_strong_of(&[mk_item(10, 11)], &catalog),
            3,
            "Desc[7] 越界 ⇒ 不覆盖"
        );
        assert_eq!(
            weapon_strong_of(&[mk_item(30, 5)], &catalog),
            2,
            "StdMode 24 不走 Desc[7]"
        );
    }

    /// 卡 `openmir2-weaponstrong-dura-zero-skip` ①：`Dura > 0` 且 `SpecialPwr = k`
    /// ⇒ `weapon_strong == k`（与既有口径一致，防回归）。
    #[test]
    fn weapon_strong_of_counts_slot_when_dura_positive() {
        let mut catalog = StdItemCatalog::new();
        catalog.insert(
            10,
            StdItem {
                std_mode: 5,
                special_pwr: 4,
                ..Default::default()
            },
        );
        let item = crate::bag::BagItem {
            make_index: 1,
            index: 10,
            dura: 1,
            dura_max: 100,
            desc: [0; 14],
        };
        assert_eq!(
            weapon_strong_of(&[Some(item)], &catalog),
            4,
            "Dura>0 ⇒ 计入 AddAbil.WeaponStrong（未命中 PlayObject.cs:2105 的跳过）"
        );
    }

    /// 卡 `openmir2-weaponstrong-dura-zero-skip` ②：`Dura == 0` 且 `SpecialPwr = k`
    /// ⇒ **不贡献**（0）。oracle `PlayObject.cs:2105-2120` 的 `Dura == 0` 早退支在 `ApplyItemParameters` 之前
    /// 整槽 `continue`；本仓必须同层同口径，否则 `AddAbil.WeaponStrong` 分叉。
    #[test]
    fn weapon_strong_of_skips_slot_when_dura_zero() {
        let mut catalog = StdItemCatalog::new();
        catalog.insert(
            10,
            StdItem {
                std_mode: 5,
                special_pwr: 4,
                ..Default::default()
            },
        );
        // `Index > 0 & Dura == 0` 在 Rust 里可直接构造（DB/异常档案/夹具同一形态）。
        let item = crate::bag::BagItem {
            make_index: 1,
            index: 10,
            dura: 0,
            dura_max: 100,
            desc: [0; 14],
        };
        assert_eq!(
            weapon_strong_of(&[Some(item)], &catalog),
            0,
            "Dura==0 ⇒ 整槽跳过，模板 SpecialPwr 不贡献"
        );
        // `Desc[7]` 覆盖支同样不能越过该跳过：即便 `Desc[7]=7` 也不贡献。
        let mut desc = [0u8; 14];
        desc[7] = 7;
        let upgraded = crate::bag::BagItem {
            make_index: 2,
            index: 10,
            dura: 0,
            dura_max: 100,
            desc,
        };
        assert_eq!(
            weapon_strong_of(&[Some(upgraded)], &catalog),
            0,
            "Dura==0 ⇒ Desc[7] 覆盖支也不贡献"
        );
    }

    /// 卡 `openmir2-ability-weaponstrong`：`AddAbil.WeaponStrong` 的赋值口径
    /// （`StdMode 5/6/24/26` + `SpecialPwr ∈ 1..=10`，**赋值不累加**；其余 StdMode 不写）。
    ///
    /// 部署数据（`mir2_data.stditems`，2026-10-24 实测）：`Source<>0` 217 行，其中
    /// `StdMode ∈ {5,6,24,26} AND Source ∈ 1..=10` **38 行** ⇒ 这条路径**可达**，不是死代码。
    #[test]
    fn weapon_strong_follows_item_mode_matrix_and_last_write_wins() {
        let mk = |std_mode: u8, special_pwr: i8| StdItem {
            std_mode,
            special_pwr,
            ..Default::default()
        };
        let mut add = AddAbility::default();
        apply_item_parameters(&mut add, &mk(5, 3));
        assert_eq!(
            add.weapon_strong, 3,
            "StdMode 5 + SpecialPwr 3 ⇒ 赋值（PlayObject.cs:4424-4426）"
        );
        apply_item_parameters(&mut add, &mk(10, 7));
        assert_eq!(add.weapon_strong, 3, "StdMode 10 不写 WeaponStrong");
        apply_item_parameters(&mut add, &mk(6, 2));
        assert_eq!(add.weapon_strong, 2, "StdMode 6 同支覆盖");
        apply_item_parameters(&mut add, &mk(26, 9));
        assert_eq!(
            add.weapon_strong, 9,
            "StdMode 26 覆盖（PlayObject.cs:4563-4566）"
        );
        apply_item_parameters(&mut add, &mk(24, 0));
        assert_eq!(add.weapon_strong, 9, "SpecialPwr 0 不在 1..=10 ⇒ 不写");
        apply_item_parameters(&mut add, &mk(24, 11));
        assert_eq!(add.weapon_strong, 9, "SpecialPwr 11 越界 ⇒ 不写");
        apply_item_parameters(&mut add, &mk(24, 1));
        assert_eq!(add.weapon_strong, 1, "后写覆盖（赋值不累加）");
        apply_item_parameters(&mut add, &mk(5, -5));
        assert_eq!(
            add.weapon_strong, 1,
            "负 SpecialPwr（部署 8 把武器 -1..-8）不写"
        );
    }

    /// `ApplyItemParametersByJob` 龙武器（`PlayObject.cs:4991-5015`）：`Lo±` 按 ushort 强转回绕 +
    /// `MakeWord(ushort,ushort)` OR 语义；MAC Hi>12 减法；三职业分支（oracle 真实值见 byjob_1407/1408）。
    #[test]
    fn byjob_dragon_weapon_wrap_and_mac_hi() {
        let tpl = StdItem {
            std_mode: 5,
            shape: 37,
            ac: 0x0100,
            mac: 0x0F02,
            dc: 0x0320,
            mc: 0x0506,
            sc: 0x0708,
            ..Default::default()
        };
        let w = apply_item_parameters_by_job(&tpl, 0);
        assert_eq!(w.dc, 0x1F21, "Warr DC Lo+1, Hi+28 capped");
        assert_eq!((w.mc, w.sc), (0, 0), "Warr 清 MC/SC");
        assert_eq!(
            w.ac, 0xFFFE,
            "Lo=0-2→0xFFFE OR Hi=1<<8(已含于FFFE)；不截 8 位"
        );
        let wiz = apply_item_parameters_by_job(&tpl, 1);
        assert_eq!(wiz.sc, 0);
        assert_eq!(wiz.mac, 0x0302, "HiMAC=15>12 ⇒ Hi-12=3");
        let mut low = tpl.clone();
        low.mac = 0x0A03; // Hi=10 <= 12
        assert_eq!(
            apply_item_parameters_by_job(&low, 1).mac,
            0x0003,
            "Hi<=12 ⇒ Hi=0"
        );
        let t = apply_item_parameters_by_job(&tpl, 2);
        assert_eq!(t.dc, 0x0D22, "Taos DC Lo+2, Hi+10");
        assert_eq!((t.mc, t.ac), (0, 0xFFFE), "Taos 清 MC + AC 回绕");
        let mut overflow = tpl.clone();
        overflow.dc = 0x01FF; // Lo=255 +1 → 0x100 OR Hi<<8 保持低字节 0、高字节 OR
        assert_eq!(
            apply_item_parameters_by_job(&overflow, 0).dc,
            0x1D00,
            "Lo+1=0x100 OR (Hi+28=0x1D)<<8"
        );
        overflow.dc = 0x02FF;
        assert_eq!(
            apply_item_parameters_by_job(&overflow, 2).dc,
            0x0D01,
            "Lo+2=0x101 溢位 OR 高字节"
        );
    }

    /// `ApplyItemParametersByJob` PBKING 衣（`PlayObject.cs:5059-5094`）：三职业零化 + 属性增量 +
    /// HpAdd/MpAdd 增量；独立 `if` 不依赖 dragon else-if。
    #[test]
    fn byjob_pbking_dress_jobs() {
        let tpl = StdItem {
            std_mode: 10,
            shape: 11,
            ac: 0x02FF,
            mac: 0x0405,
            dc: 0x0A0B,
            mc: 0x0102,
            sc: 0x0304,
            hp_add: 10,
            mp_add: 20,
            ..Default::default()
        };
        let w = apply_item_parameters_by_job(&tpl, 0);
        assert_eq!(w.dc, 0x0C0B);
        assert_eq!((w.mc, w.sc), (0, 0));
        assert_eq!(
            w.ac, 0x0701,
            "LoAC=255+2=0x101 OR Hi(Cap? HiAC=2+4=6)<<8 → 0x0701"
        );
        assert_eq!(w.mp_add, 50, "Warr MpAdd+30");
        let z = apply_item_parameters_by_job(&tpl, 1);
        assert_eq!((z.dc, z.sc), (0, 0));
        assert_eq!(z.mac, 0x0606, "LoMAC 5+1=6; Hi=4+2=6");
        assert_eq!(z.hp_add, 40, "Wiz HpAdd+30");
        let t = apply_item_parameters_by_job(&tpl, 2);
        assert_eq!(t.dc, 0x0A0C, "Taos DC Lo+1, Hi cap");
        assert_eq!(
            (t.mc, t.hp_add, t.mp_add),
            (0, 30, 30),
            "Taos MC=0 + Hp/Mp 增量"
        );
        assert_eq!((t.ac, t.mac), (0x0300, 0x0406), "Taos AC/MAC Lo+1, Hi cap");
        assert_eq!(
            apply_item_parameters_by_job(&tpl, 7).dc,
            tpl.dc,
            "未知职业原样"
        );
    }

    /// `ApplyItemParametersByJob` 其余 7 支（龙戒/镯/链/衣/盔 + Lollipop + Medals）矩阵（含零化与 Hi cap）。
    #[test]
    fn byjob_dragon_armor_and_symbol_matrix() {
        let base = StdItem {
            ac: 0x0203,
            mac: 0x0405,
            dc: 0x05FE,
            mc: 0x0607,
            sc: 0x0809,
            ..Default::default()
        };
        let mk = |mode: u8, shape: u8| StdItem {
            std_mode: mode,
            shape,
            ..base.clone()
        };
        // Dragon ring 22/198
        let r = mk(22, 198);
        let rw = apply_item_parameters_by_job(&r, 0);
        assert_eq!((rw.dc, rw.mc, rw.sc), (0x09FE, 0, 0));
        assert_eq!(apply_item_parameters_by_job(&r, 1).dc, 0);
        assert_eq!(apply_item_parameters_by_job(&r, 1).sc, 0);
        assert_eq!(apply_item_parameters_by_job(&r, 2).mc, 0);
        // Dragon bracelet 26/199
        let b = mk(26, 199);
        let bw = apply_item_parameters_by_job(&b, 0);
        assert_eq!((bw.mc, bw.sc), (0, 0));
        assert_eq!(bw.ac, 0x0303, "AC Lo=3 Hi=2+1=3 → 0x0303");
        let bz = apply_item_parameters_by_job(&b, 1);
        assert_eq!((bz.dc, bz.sc, bz.ac), (0, 0, 0x0303));
        assert_eq!(apply_item_parameters_by_job(&b, 2).mc, 0);
        // Dragon necklace 19/200, dress 10/10, helmet 15/201 zeroing
        for (mode, shape) in [(19, 200), (10, 10), (15, 201)] {
            let x = mk(mode, shape);
            assert_eq!(
                (
                    apply_item_parameters_by_job(&x, 0).mc,
                    apply_item_parameters_by_job(&x, 0).sc
                ),
                (0, 0)
            );
            assert_eq!(
                (
                    apply_item_parameters_by_job(&x, 1).dc,
                    apply_item_parameters_by_job(&x, 1).sc
                ),
                (0, 0)
            );
            assert_eq!(
                (
                    apply_item_parameters_by_job(&x, 2).dc,
                    apply_item_parameters_by_job(&x, 2).mc
                ),
                (0, 0)
            );
        }
        // Lollipop 53/1
        let l = mk(53, 1);
        let lw = apply_item_parameters_by_job(&l, 0);
        assert_eq!((lw.mc, lw.sc), (0, 0));
        assert_eq!(lw.dc, 0x07FE, "base DC Lo=254 Hi=5+2=7 → 0x07FE");
        let lz = apply_item_parameters_by_job(&l, 1);
        assert_eq!((lz.dc, lz.sc), (0, 0));
        assert_eq!(lz.mc, 0x0807, "base MC Lo=7 Hi=6+2=8 → 0x0807");
        let lt = apply_item_parameters_by_job(&l, 2);
        assert_eq!((lt.dc, lt.mc), (0, 0));
        assert_eq!(lt.sc, 0x0A09, "base SC Lo=9 Hi=8+2=10 → 0x0A09");
        // Medals 53/2,3,4
        for shape in [2, 3, 4] {
            let m = mk(53, shape);
            let mw = apply_item_parameters_by_job(&m, 0);
            assert_eq!((mw.mc, mw.sc, mw.dc), (0, 0, l.dc), "mask cap 255 无变化");
            let mz = apply_item_parameters_by_job(&m, 1);
            assert_eq!((mz.dc, mz.sc, mz.mc), (0, 0, l.mc));
            let mt = apply_item_parameters_by_job(&m, 2);
            assert_eq!((mt.dc, mt.mc, mt.sc), (0, 0, l.sc));
        }
    }
    #[test]
    fn suckup_rate_helper_matches_shapes_slots_and_durability() {
        let mut catalog = StdItemCatalog::new();
        for (idx, shape, ani) in [
            (10u16, SHAPE_RING_OF_SUCKHEALTH, 5u8),
            (11, SHAPE_BRACELET_OF_SUCKHEALTH, 5),
            (12, SHAPE_NECKLACE_OF_SUCKHEALTH, 5),
            (13, SHAPE_RING_OF_MANATOHEALTH, 25),
        ] {
            catalog.insert(
                idx,
                StdItem {
                    shape,
                    ani_count: ani,
                    ..Default::default()
                },
            );
        }
        let mk = |idx: u16, dura: u16| {
            Some(crate::bag::BagItem {
                make_index: 1,
                index: idx,
                dura,
                dura_max: 0,
                desc: [0u8; 14],
            })
        };
        let mut slots = vec![None; USE_ITEMS_LEN];
        slots[SLOT_RING_L] = mk(10, 10);
        assert_eq!(suckup_enemy_health_rate_of(&slots, &catalog), 5, "戒指");
        slots[SLOT_RING_R] = mk(10, 10);
        assert_eq!(
            suckup_enemy_health_rate_of(&slots, &catalog),
            10,
            "两戒指叠加"
        );
        slots[SLOT_ARMRING_L] = mk(11, 10);
        slots[SLOT_NECKLACE] = mk(12, 10);
        assert_eq!(
            suckup_enemy_health_rate_of(&slots, &catalog),
            20,
            "全槽累加"
        );
        slots[SLOT_NECKLACE] = mk(13, 10);
        assert_eq!(
            suckup_enemy_health_rate_of(&slots, &catalog),
            15,
            "魔血不入虹魔 rate"
        );
        slots[SLOT_NECKLACE] = mk(10, 0);
        assert_eq!(
            suckup_enemy_health_rate_of(&slots, &catalog),
            15,
            "Dura==0 跳过"
        );
        slots[SLOT_NECKLACE] = mk(12, 10);
        slots[SLOT_RING_L] = mk(10, 10);
        slots[SLOT_RING_R] = None;
        slots[SLOT_ARMRING_L] = None;
        let mut bad_slot = vec![None; USE_ITEMS_LEN];
        bad_slot[SLOT_NECKLACE] = mk(10, 10);
        assert_eq!(
            suckup_enemy_health_rate_of(&bad_slot, &catalog),
            0,
            "戒指 Shape 放项链槽不计"
        );
        slots[SLOT_NECKLACE] = mk(12, 10);
        slots[SLOT_RING_L] = mk(10, 10);
        assert_eq!(
            suckup_enemy_health_rate_of(&slots, &catalog),
            10,
            "单戒+项链"
        );
    }

    #[test]
    fn recalc_moxie_tail_overwrite_and_hongmo_hit_bonus() {
        let mut catalog = StdItemCatalog::new();
        for (idx, shape, ani) in [
            (20u16, SHAPE_RING_OF_MANATOHEALTH, 25u8),
            (21, SHAPE_BRACELET_OF_MANATOHEALTH, 25),
            (22, SHAPE_NECKLACE_OF_MANATOHEALTH, 25),
            (23, SHAPE_RING_OF_SUCKHEALTH, 5),
            (24, SHAPE_BRACELET_OF_SUCKHEALTH, 5),
            (25, SHAPE_NECKLACE_OF_SUCKHEALTH, 5),
        ] {
            catalog.insert(
                idx,
                StdItem {
                    shape,
                    ani_count: ani,
                    ..Default::default()
                },
            );
        }
        let bonus = NakedAbility {
            dc: 0,
            mc: 0,
            sc: 0,
            ac: 0,
            mac: 0,
            hp: 0,
            mp: 0,
            hit: 0,
            speed: 0,
            reserved: 0,
        };
        let abil = Ability {
            level: 1,
            hp: 50,
            mp: 200,
            max_hp: 100,
            max_mp: 200,
            ..Default::default()
        };
        let mut use_items = vec![None; USE_ITEMS_LEN];
        use_items[SLOT_RING_L] = Some(ItemInstance {
            index: 20,
            dura: 10,
        });
        use_items[SLOT_ARMRING_L] = Some(ItemInstance {
            index: 21,
            dura: 10,
        });
        use_items[SLOT_NECKLACE] = Some(ItemInstance {
            index: 22,
            dura: 10,
        });
        let inputs = RecalcInputs {
            job: 3,
            abil: &abil,
            bonus_abil: &bonus,
            bonus_tick_hit: 20,
            bonus_tick_speed: 35,
            cur_hp: 50,
            cur_mp: 200,
            use_items: &use_items,
            bag: &[],
        };
        let mh = recalc_abilitys(&catalog, &inputs);
        assert_eq!(mh.moxie_suite, 125, "25*3 + 50");
        assert_eq!(mh.wabil.max_hp, 100, "尾覆盖：MaxHP 回 Abil+Add");
        assert_eq!(mh.wabil.max_mp, 200, "尾覆盖：MaxMP 回 Abil+Add");
        assert_eq!(mh.wabil.mp, 75, "MP 被 :2814 钳到 200-125");
        assert_eq!(mh.wabil.hp, 50);

        // 虹魔三件：rate=15；AddAbil.HIT+2 ⇒ HitPoint 5+2=7；不触发魔血。
        let mut hongmo_items = vec![None; USE_ITEMS_LEN];
        hongmo_items[SLOT_RING_L] = Some(ItemInstance {
            index: 23,
            dura: 10,
        });
        hongmo_items[SLOT_ARMRING_L] = Some(ItemInstance {
            index: 24,
            dura: 10,
        });
        hongmo_items[SLOT_NECKLACE] = Some(ItemInstance {
            index: 25,
            dura: 10,
        });
        let hinputs = RecalcInputs {
            use_items: &hongmo_items,
            ..inputs
        };
        let hm = recalc_abilitys(&catalog, &hinputs);
        assert_eq!(hm.moxie_suite, 0);
        assert_eq!(hm.suckup_enemy_health_rate, 15);
        assert_eq!(hm.sub.hit_point, 7, "三件虹魔 AddAbil.HIT+2");
        assert_eq!(hm.wabil.mp, 200, "无 MoXieSuite 时 MP 不钳");

        // MaxMP=0 的 oracle `(ushort)` 回绕怪癖：MoXieSuite cap 成 -1，HP/MP 临时值回绕但尾覆盖。
        let mut abil_zero = abil.clone();
        abil_zero.max_mp = 0;
        let zero_mp = recalc_abilitys(
            &catalog,
            &RecalcInputs {
                abil: &abil_zero,
                cur_hp: 5,
                cur_mp: 0,
                ..inputs
            },
        );
        assert_eq!(zero_mp.moxie_suite, -1);
        assert_eq!((zero_mp.wabil.max_hp, zero_mp.wabil.max_mp), (100, 0));
        assert_eq!((zero_mp.wabil.hp, zero_mp.wabil.mp), (5, 0));
    }
}
