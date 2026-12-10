//! `CM_QUERYBAGITEMS(81)` → `SM_BAGITEMS(201)` 的**编码层**（owner 追加的卡项 ②，issue `8d07694d`）。
//!
//! # oracle 链（逐行对齐）
//!
//! ```text
//! PlayObject.Message.cs:784  case CM_QUERYBAGITEMS:
//!   if ((GetTickCount() - QueryBagItemsTick) > 30*1000) { QueryBagItemsTick = GetTickCount(); ClientQueryBagItems(); }
//!   else SysMsg(MessageSettings.QUERYBAGITEMS, Red, Hint);
//!
//! PlayObject.Operate.cs:37  public void ClientQueryBagItems()
//!   for i in 0..ItemList.Count:
//!     userItem = ItemList[i]; item = GetStdItem(userItem.Index);
//!     if (item != null) {
//!       ClientItem clientItem = new();
//!       GetUpgradeStdItem(item, userItem, ref clientItem);       // desc 升级差量
//!       clientItem.Item.Name = CustomItemSystem.GetItemName(userItem);
//!       clientItem.Dura = userItem.Dura; clientItem.DuraMax = userItem.DuraMax;
//!       clientItem.MakeIndex = userItem.MakeIndex;
//!       if (item.StdMode == 50) clientItem.Item.Name += " #" + userItem.Dura;
//!       sSendMsg += EDCode.EncodeBuffer(clientItem) + '/';
//!     }
//!   if (!string.IsNullOrEmpty(sSendMsg))
//!     { ClientMsg = MakeMessage(SM_BAGITEMS, ActorId, 0, 0, ItemList.Count); SendSocket(ClientMsg, sSendMsg); }
//! ```
//!
//! `ClientItem.WritePacket`（`src/OpenMir2/Packets/ClientPackets/ClientItem.cs:22-84`）与
//! `EDCode.EncodeBuffer(ClientItem)`（`src/OpenMir2/EDCode.cs:187-206`）= `EncryptUtil.Encode(GetBuffer())`。
//! `WriteAsciiString(v, 14)`（`BinaryWriterExtension.cs`）= 1 字节长度 + 定长 14B（GB2312）。
//!
//! # 本片口径与登记
//!
//! - **`GetUpgradeStdItem` 的 desc 升级差量已实现**（`GameItemSystem.cs:731-1160`）：
//!   [`encode_client_item`] 对每个 `ClientItem` 统一套 [`crate::bag::upgrade_std_item`]
//!   （`CopyItemToClientItem` + 各 `StdMode` 分支），调用方传**原始模板**即可；`Desc` 全 0 ⇒ 恒等。
//!   残余只在「先升级再 `ChangeItemWithLevel/ByJob`」的顺序点（宿主 `SM_UPDATEITEM` 已按 oracle 顺序）。
//! - `CustomItemSystem.GetItemName`（`CustomItemSystem.cs:119-125`）：`Desc[13]==1` 才取自定义名
//!   （`ItemNameList` 未命中 = **空串**，oracle 原样）；名字由调用方经
//!   [`crate::bag::item_display_name`] 生成，本接缝只负责编码。
//! - `StdMode == 50` 的名字后缀 `" #" + Dura` 照抄（`Operate.cs:52-55`）。

use encoding_rs::GBK;
use mir2_data::StdItem;
use mir2_protocol::edcode;

use crate::smframe;

/// `ClientPacketConst.ItemNameLen`（`src/OpenMir2/Packets/ClientPackets/ClientPacketConst.cs:8`）。
pub const ITEM_NAME_LEN: usize = 14;

/// 一个背包物品的**客户端视图输入**：模板 + `UserItem` 三字段 + `Desc`。
pub struct ClientItem<'a> {
    /// `SystemShare.ItemSystem.GetStdItem(userItem.Index)`（模板缺失 ⇒ 调用方不产出该项）。
    pub tpl: &'a StdItem,
    /// `CustomItemSystem.GetItemName(userItem)`（本接缝 = 模板名；`StdMode==50` 会加 `" #" + Dura`）。
    pub name: String,
    pub make_index: i32,
    pub dura: u16,
    pub dura_max: u16,
    pub desc: [u8; ITEM_NAME_LEN],
}

/// `BinaryWriterExtension.WriteAsciiString(value, defaultSize)` 的字节产出（1B 长度 + 定长，GB2312）。
///
/// 口径：空串 ⇒ 长度字节 0；`buffer.len() > defaultSize` ⇒ 长度字节 `defaultSize`、内容截断；
/// 否则长度字节 = `buffer.len()`、内容补零到 `defaultSize`。
pub(crate) fn write_ascii_string(out: &mut Vec<u8>, value: &str, default_size: usize) {
    let (bytes, _, _) = GBK.encode(value);
    let mut buf = bytes.into_owned();
    if buf.len() > default_size {
        buf.truncate(default_size);
        out.push(default_size as u8);
    } else if value.is_empty() {
        buf.resize(default_size, 0);
        out.push(0);
    } else {
        let len = buf.len();
        buf.resize(default_size, 0);
        out.push(len as u8);
    }
    out.extend_from_slice(&buf);
}

/// `ClientItem.WritePacket` 的 1:1 编码（字段序照 `ClientItem.cs:22-84`）。
///
/// **有效物品在这里统一生成**：oracle 每个 `ClientItem` 发射点都先调
/// `GetUpgradeStdItem(stdItem, userItem, ref clientItem)`（`GameItemSystem.cs:731`）再做
/// `Name = CustomItemSystem.GetItemName(...)`/`ChangeItemWithLevel`/`ChangeItemByJob`。
/// 本函数的入参 `ci.tpl` 是**未升级的模板**、`ci.desc` 是实例的 `UserItem.Desc`，内部按
/// [`crate::bag::upgrade_std_item`] 叠加差量后再编码 ⇒ 全部展示路径（背包/仓库/商人/寄售/
/// 地面/交易）自动同口径，不会各写一份。`desc` 全 0 时差量与 oracle 一样退化为恒等。
///
/// ⚠ 调用方若还要做 `ChangeItemWithLevel`/`ChangeItemByJob`（`ClientItem` 的展示层变换），
/// 必须**先**用 [`crate::bag::upgrade_std_item`] 得到有效物品再调用 `change_item_*`——oracle 的
/// 顺序是“升级差量 → 展示层变换”（`PlayObject.Base.cs:1694-1710`）。本函数只负责最后一步编码。
#[must_use]
pub fn encode_client_item(ci: &ClientItem<'_>) -> Vec<u8> {
    // `CopyItemToClientItem` + `/StdMode` 分支的 Desc 差量（`GameItemSystem.cs:731-1160`）。
    // `count`（被 Desc 命中的字段数）在 oracle 的 ClientItem 发射点都被忽略。
    let (upgraded, _count) = crate::bag::upgrade_std_item(ci.tpl, &ci.desc);
    let prepared = ClientItem {
        tpl: &upgraded,
        name: ci.name.clone(),
        make_index: ci.make_index,
        dura: ci.dura,
        dura_max: ci.dura_max,
        desc: ci.desc,
    };
    encode_client_item_prepared(&prepared)
}

/// [`encode_client_item`] 的**模板已就绪**版本：不再做 `GetUpgradeStdItem`（`ci.tpl` 必须是
/// 调用方按 oracle 顺序预先算好的有效物品：先升级差量、再 `ChangeItemWithLevel/ByJob`）。
///
/// 只有需要“升级后再做展示层变换”的调用点才走这里（宿主 `SM_UPDATEITEM`，oracle
/// `SendUpdateItemWithLevel/ByJob`，`PlayObject.Base.cs:1688-1728`）；其余路径用
/// [`encode_client_item`] 以免各写一份差量。
#[must_use]
pub fn encode_client_item_prepared(ci: &ClientItem<'_>) -> Vec<u8> {
    let t = ci.tpl;
    let mut out = Vec::with_capacity(128);
    write_ascii_string(&mut out, &ci.name, ITEM_NAME_LEN);
    out.push(t.std_mode);
    out.push(t.shape);
    out.push(t.weight);
    out.push(t.ani_count);
    out.push(t.special_pwr as u8);
    out.push(t.item_desc);
    out.push(0);
    out.extend_from_slice(&t.looks.to_le_bytes());
    out.extend_from_slice(&t.dura_max.to_le_bytes());
    out.extend_from_slice(&t.ac.to_le_bytes());
    out.extend_from_slice(&t.mac.to_le_bytes());
    out.extend_from_slice(&t.dc.to_le_bytes());
    out.extend_from_slice(&t.mc.to_le_bytes());
    out.extend_from_slice(&t.sc.to_le_bytes());
    out.push(t.need);
    out.push(t.need_level);
    out.push(t.need_identify);
    out.push(0);
    out.extend_from_slice(&t.price.to_le_bytes());
    out.extend_from_slice(&t.stock.to_le_bytes());
    out.push(t.atk_spd);
    out.push(t.agility);
    out.push(t.accurate);
    out.push(t.mg_avoid);
    out.push(t.strong);
    out.push(t.undead);
    out.push(0);
    out.push(0);
    out.extend_from_slice(&t.hp_add.to_le_bytes());
    out.extend_from_slice(&t.mp_add.to_le_bytes());
    out.extend_from_slice(&t.exp_add.to_le_bytes());
    out.push(t.eff_type1);
    out.push(t.eff_rate1);
    out.push(t.eff_value1);
    out.push(t.eff_type2);
    out.push(t.eff_rate2);
    out.push(t.eff_value2);
    out.push(t.slowdown);
    out.push(t.tox);
    out.push(t.tox_avoid);
    out.push(t.unique_item);
    out.push(t.overlap_item);
    out.push(t.light);
    out.push(t.item_type);
    out.push(0);
    out.extend_from_slice(&t.item_set.to_le_bytes());
    write_ascii_string(&mut out, &t.reference, ITEM_NAME_LEN);
    out.push(0);
    out.extend_from_slice(&ci.make_index.to_le_bytes());
    out.extend_from_slice(&ci.dura.to_le_bytes());
    out.extend_from_slice(&ci.dura_max.to_le_bytes());
    // `ClientItem.Desc` 在 oracle 里**恒为 14 个 0**：`ClientItem()` 构造 `new byte[14]`
    // （`ClientItem.cs:14-18`），全仓没有任何 clientItem.Desc[...] = 赋值（grep clientItem.Desc
    // 0 命中）⇒ 线上尾部这 14 字节与 `UserItem.Desc` **无关**。`ci.desc` 只用于升级差量
    // （`encode_client_item` 的入参），不落线。
    out.extend_from_slice(&[0u8; ITEM_NAME_LEN]);
    out.push(0);
    out.push(0);
    out
}

// ---------------------------------------------------------------------------
// 652 `SM_SENDDETAILGOODSLIST` 专用：冻结客户端 `TClientItem` 布局（D-16）
// ---------------------------------------------------------------------------

/// 冻结客户端 `ItemNameLen`（`Grobal2.pas:112`，本冻结树**无条件** 20；不是 oracle 的 14）。
///
/// `TClientStdItem.Name` 是 `string[20]` ⇒ 1B 长度 + **20B 定长**（字段占 21B）。
pub const DETAIL_ITEM_NAME_LEN: usize = 20;

/// 冻结客户端 `TClientStdItem` 的字节长度（`Grobal2.pas:1981-2010`，`packed record`）。
pub const DETAIL_CLIENT_STD_LEN: usize = 116;

/// 冻结客户端 `TClientItem` 的总长（`Grobal2.pas:3507-3512`）：116B std + i32 + u16 + u16。
pub const DETAIL_CLIENT_ITEM_LEN: usize = 124;

/// **仅 652 明细**用的编码器：冻结客户端 `TClientItem` 布局（D-16）。
///
/// 与 [`encode_client_item`] 的 oracle/C# 124B 内部布局**总长相同、排布不同**；645/200/201 等
/// 其它 `ClientItem` 帧仍走 [`encode_client_item`]，**不得切换**（D-16 影响面仅 652）。
///
/// # 冻结源（逐字段，不靠猜偏移）
///
/// `E:/Users/gxh/Documents/GitHub/MirClient/Source/Common/Grobal2.pas`：
///
/// | 偏移 | 字段 | 宽度 | 本接缝写入 |
/// | --- | --- | --- | --- |
/// | 0 | `Name` | `string[20]` = 21B | `ci.name` |
/// | 21 | `StdMode` | Byte | `t.std_mode` |
/// | 22 | `Shape` | Byte | `t.shape` |
/// | 23 | `Weight` | Byte | `t.weight` |
/// | 24 | `AniCount` | **Word** | `t.ani_count`（零扩展） |
/// | 26 | `Source` | shortint | `t.special_pwr` |
/// | 27 | `Reserved` | Byte | `t.item_desc` |
/// | 28 | `NeedIdentify` | Byte | `t.need_identify` |
/// | 29 | `looks` | Word | `t.looks` |
/// | 31 | `DuraMax` | Word | `t.dura_max`（模板） |
/// | 33 | `AC` | **Integer** | `i32::from(t.ac)`（零扩展） |
/// | 37 | `MAC` | Integer | `i32::from(t.mac)` |
/// | 41 | `DC` | Integer | `i32::from(t.dc)` |
/// | 45 | `MC` | Integer | `i32::from(t.mc)` |
/// | 49 | `SC` | Integer | `i32::from(t.sc)` |
/// | 53 | `Need` | Integer | `i32::from(t.need)` |
/// | 57 | `NeedLevel` | Integer | `i32::from(t.need_level)` |
/// | 61 | `Price` | Integer | `t.price` |
/// | 65 | `UniqueItem` | Byte | `t.unique_item` |
/// | 66 | `Overlap` | Byte | `t.overlap_item` |
/// | 67 | `ItemType` | Byte | `t.item_type` |
/// | 68 | `ItemSet` | Word | `t.item_set` |
/// | 70 | `Binded` | Byte | 0（C# 模型无对应字段） |
/// | 71 | `reserve[0..8]` | 9B | 0 |
/// | 80 | `AddOn[0..9]` | 10B | 0 |
/// | 90 | `Eva: TEvaluation` | 26B | 0（`Grobal2.pas:1962-1978`：6×Byte + 8×`TEvaAbil`(2B)=16 + 4×Byte） |
/// | 116 | `MakeIndex` | Integer | `ci.make_index` |
/// | 120 | `Dura` | Word | `ci.dura` |
/// | 122 | `DuraMax` | Word | `ci.dura_max`（652 传的是 `GetUserPrice` 结果） |
///
/// 交叉验证：MirClientZig 真机读者 `src/proto/gui_msgs.zig` 的 `parseClientItemBytes`
/// 正是 `std_mode@21 / shape@22 / need_identify@28 / looks@29 / price@61 / overlap@66 /
/// make_index@116 / dura@120 / dura_max@122`，与本表逐项一致。
///
/// # 字段映射依据
///
/// - `Source`/`Reserved` 分别取 C# 的 `SpecialPwr`/`ItemDesc`：C# 这两字段的装载来源就是
///   DB 的 `SOURCE`/`RESERVED` 列（`src/GameSrv/DB/MySqlDB.cs:36-37`），与冻结端字段名同义。
/// - 冻结结构里 `AC/MAC/DC/MC/SC/Need/NeedLevel` 是 **Integer**，C# 是 `ushort`/`byte`
///   ⇒ 按零扩展写 4B；`AniCount` 是 Word，C# 是 `byte` ⇒ 零扩展写 2B。
/// - C# `ClientItem` 独有的 `Stock/AtkSpd/Agility/Accurate/MgAvoid/Strong/Undead/HpAdd/MpAdd/
///   ExpAdd/Eff*/Slowdown/Tox/ToxAvoid/Light/Reference` 在冻结 `TClientStdItem` 里**没有对应
///   字段**（该区是 `Binded/reserve/AddOn/Eva`）⇒ 写 0。652 客户端只消费
///   `Name/MakeIndex/Dura/DuraMax`（消费赋值行 `ClMain.pas:13628-13632`：`pcg.Name /
///   Stock=MakeIndex / price=DuraMax / Grade=Dura/1000`；其前的 13606-13620 为两层解码
///   （外层 DecodeString + 内层逐件 DecodeBuffer），旧引文 13617-13625 落在其尾部；
///   handler 区间 13594-13639），不受影响。
///
/// `GetUpgradeStdItem` 差量口径与 [`encode_client_item`] 相同（先升级、再编码）。
#[must_use]
pub fn encode_client_detail_item(ci: &ClientItem<'_>) -> Vec<u8> {
    let (upgraded, _count) = crate::bag::upgrade_std_item(ci.tpl, &ci.desc);
    let prepared = ClientItem {
        tpl: &upgraded,
        name: ci.name.clone(),
        make_index: ci.make_index,
        dura: ci.dura,
        dura_max: ci.dura_max,
        desc: ci.desc,
    };
    encode_client_detail_item_prepared(&prepared)
}

/// [`encode_client_detail_item`] 的模板已就绪版本（不重复叠加差量）。
#[must_use]
pub fn encode_client_detail_item_prepared(ci: &ClientItem<'_>) -> Vec<u8> {
    let t = ci.tpl;
    let mut out = Vec::with_capacity(DETAIL_CLIENT_ITEM_LEN);
    // `TClientStdItem`（`Grobal2.pas:1981-2010`，packed，无对齐填充）—— 116B。
    write_ascii_string(&mut out, &ci.name, DETAIL_ITEM_NAME_LEN); // @0..20
    out.push(t.std_mode); // @21
    out.push(t.shape); // @22
    out.push(t.weight); // @23
    out.extend_from_slice(&u16::from(t.ani_count).to_le_bytes()); // AniCount: Word @24
    out.push(t.special_pwr as u8); // Source: shortint @26
    out.push(t.item_desc); // Reserved @27
    out.push(t.need_identify); // @28
    out.extend_from_slice(&t.looks.to_le_bytes()); // @29
    out.extend_from_slice(&t.dura_max.to_le_bytes()); // @31
    out.extend_from_slice(&i32::from(t.ac).to_le_bytes()); // AC: Integer @33
    out.extend_from_slice(&i32::from(t.mac).to_le_bytes()); // @37
    out.extend_from_slice(&i32::from(t.dc).to_le_bytes()); // @41
    out.extend_from_slice(&i32::from(t.mc).to_le_bytes()); // @45
    out.extend_from_slice(&i32::from(t.sc).to_le_bytes()); // @49
    out.extend_from_slice(&i32::from(t.need).to_le_bytes()); // Need: Integer @53
    out.extend_from_slice(&i32::from(t.need_level).to_le_bytes()); // @57
    out.extend_from_slice(&t.price.to_le_bytes()); // @61
    out.push(t.unique_item); // @65
    out.push(t.overlap_item); // Overlap @66
    out.push(t.item_type); // @67
    out.extend_from_slice(&t.item_set.to_le_bytes()); // ItemSet: Word @68
    out.push(0); // Binded @70
    out.extend_from_slice(&[0u8; 9]); // reserve[0..8] @71..79
    out.extend_from_slice(&[0u8; 10]); // AddOn[0..9] @80..89
    out.extend_from_slice(&[0u8; 26]); // Eva: TEvaluation @90..115
    debug_assert_eq!(out.len(), DETAIL_CLIENT_STD_LEN);
    // `TClientItem` 的实例尾（`Grobal2.pas:3507-3512`）—— 8B。
    out.extend_from_slice(&ci.make_index.to_le_bytes()); // @116
    out.extend_from_slice(&ci.dura.to_le_bytes()); // @120
    out.extend_from_slice(&ci.dura_max.to_le_bytes()); // @122
    debug_assert_eq!(out.len(), DETAIL_CLIENT_ITEM_LEN);
    out
}

/// `ClientMagic.WritePacket`（`src/OpenMir2/Packets/ClientPackets/ClientMagic.cs:23-31`）：
/// `Key(byte) + Level + 0 + 0 + CurTrain(i32) + MagicInfo.GetBuffer()`。
///
/// `MagicInfo.WritePacket`（`src/OpenMir2/Data/MagicInfo.cs:79-123`）= 76B：
/// `MagicId(u16) + WriteAsciiString(Name,14) + EffectType + Effect + 0 + Spell(u16) + Power(u16)
///  + TrainLevel[4] + MaxTrain[4]×i32 + TrainLv + Job + 0 + 0 + DelayTime(i32)
///  + DefSpell + DefPower + MaxPower(u16) + DefMaxPower + WriteAsciiString(Desc,15) + 0×3`。
/// ⇒ `ClientMagic` 固定 84B。
#[must_use]
pub fn encode_client_magic(
    key: u16,
    level: u8,
    cur_train: i32,
    def: &mir2_data::MagicInfo,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(84);
    // `writer.Write((byte)Key)`：C# `char` 的**低 8 位**。
    out.push(key as u8);
    out.push(level);
    out.push(0);
    out.push(0);
    out.extend_from_slice(&cur_train.to_le_bytes());
    out.extend_from_slice(&encode_magic_info(def));
    out
}

/// `MagicInfo.WritePacket` 的字节体（见 [`encode_client_magic`]；固定 76B）。
#[must_use]
pub fn encode_magic_info(m: &mir2_data::MagicInfo) -> Vec<u8> {
    let mut out = Vec::with_capacity(76);
    out.extend_from_slice(&m.magic_id.to_le_bytes());
    write_ascii_string(&mut out, &m.magic_name, ITEM_NAME_LEN);
    out.push(m.effect_type);
    out.push(m.effect);
    out.push(0);
    out.extend_from_slice(&m.spell.to_le_bytes());
    out.extend_from_slice(&m.power.to_le_bytes());
    out.extend_from_slice(&m.train_level);
    for v in m.max_train {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.push(m.train_lv);
    out.push(m.job);
    out.push(0);
    out.push(0);
    out.extend_from_slice(&m.delay_time.to_le_bytes());
    out.push(m.def_spell);
    out.push(m.def_power);
    out.extend_from_slice(&m.max_power.to_le_bytes());
    out.push(m.def_max_power);
    write_ascii_string(&mut out, &m.desc, 15);
    out.push(0);
    out.push(0);
    out.push(0);
    out
}

// ---------------------------------------------------------------------------
// `ChangeItemWithLevel` / `ChangeItemByJob`（`ClientItem` 的展示层变换）
// ---------------------------------------------------------------------------

const DRAGON_RING_SHAPE: u8 = 198;
const DRAGON_BRACELET_SHAPE: u8 = 199;
const DRAGON_NECKLACE_SHAPE: u8 = 200;
const DRAGON_DRESS_SHAPE: u8 = 10;
const DRAGON_HELMET_SHAPE: u8 = 201;
const DRAGON_WEAPON_SHAPE: u8 = 37;
const DRESS_SHAPE_WING: u8 = 9;
const LOLLIPOP_SHAPE: u8 = 1;
const GOLDMEDAL_SHAPE: u8 = 2;
const SILVERMEDAL_SHAPE: u8 = 3;
const BRONZEMEDAL_SHAPE: u8 = 4;

fn lo_byte(v: u16) -> u16 {
    v & 0xFF
}

fn hi_byte(v: u16) -> u16 {
    v >> 8
}

/// `HUtil32.MakeWord(ushort, ushort)`（`HUtil32.cs:66-69`）：`(ushort)(low | (high << 8))`。
///
/// **不是** byte 重载：`low` 的第 8 位会串进高字节（`MakeWord(256, h)` ⇒ 高字节 `|1`），
/// `low == 0xFFFE` 时整值就是 `0xFFFE`（`MakeWord(65534, 0)`）。`ChangeItemWithLevel/ByJob`
/// 里的 `(ushort)(LoByte+1)` / `(ushort)(LoByte-2)` 正是这两类边界。
fn make_word16(low: u16, high: u16) -> u16 {
    low | (high << 8)
}

/// `BaseObject.Abil.ChangeItemWithLevel`（`BaseObject.Abil.cs:99-129`）：**只**对
/// `Shape==DRESS_SHAPE_WING(9)` 且 `StdMode 10/11` 的衣服按等级加 AC/MAC/DC/MC/SC。
pub fn change_item_with_level(t: &mut mir2_data::StdItem, level: u8) {
    if t.shape != DRESS_SHAPE_WING || (t.std_mode != 10 && t.std_mode != 11) {
        return;
    }
    if level > 20 {
        let (dc, mc, sc, ac, mac) = if level < 40 {
            (
                make_word16(0, 1),
                make_word16(0, 2),
                make_word16(0, 2),
                make_word16(2, 3),
                make_word16(0, 2),
            )
        } else if level < 50 {
            (
                make_word16(0, 3),
                make_word16(0, 4),
                make_word16(0, 4),
                make_word16(5, 5),
                make_word16(1, 2),
            )
        } else {
            (
                make_word16(0, 5),
                make_word16(0, 6),
                make_word16(0, 6),
                make_word16(9, 7),
                make_word16(2, 4),
            )
        };
        t.dc = t.dc.wrapping_add(dc);
        t.mc = t.mc.wrapping_add(mc);
        t.sc = t.sc.wrapping_add(sc);
        t.ac = t.ac.wrapping_add(ac);
        t.mac = t.mac.wrapping_add(mac);
    }
}

/// `PlayObject.ChangeItemByJob`（`PlayObject.cs:4711-4878`）的 1:1 移植。
///
/// 只在龙系外观（`Shape 198/199/200/201/37`）与 `StdMode 53` 的棒棒糖/奖牌上按职业裁剪数值；
/// `Job` 取 `PlayerJob`（0 战士 / 1 法师 / 2 道士），其它值不命中任何 `switch` 支。
pub fn change_item_by_job(t: &mut mir2_data::StdItem, job: u8) {
    if t.std_mode == 22 && t.shape == DRAGON_RING_SHAPE {
        match job {
            0 => {
                t.dc = make_word16(lo_byte(t.dc), 255.min(hi_byte(t.dc) + 4));
                t.mc = 0;
                t.sc = 0;
            }
            1 => {
                t.dc = 0;
                t.sc = 0;
            }
            2 => t.mc = 0,
            _ => {}
        }
    } else if t.std_mode == 26 && t.shape == DRAGON_BRACELET_SHAPE {
        match job {
            0 => {
                t.dc = make_word16(lo_byte(t.dc) + 1, 255.min(hi_byte(t.dc) + 2));
                t.mc = 0;
                t.sc = 0;
                t.ac = make_word16(lo_byte(t.ac), 255.min(hi_byte(t.ac) + 1));
            }
            1 => {
                t.dc = 0;
                t.sc = 0;
                t.ac = make_word16(lo_byte(t.ac), 255.min(hi_byte(t.ac) + 1));
            }
            2 => t.mc = 0,
            _ => {}
        }
    } else if (t.std_mode == 19 && t.shape == DRAGON_NECKLACE_SHAPE)
        || ((t.std_mode == 10 || t.std_mode == 11) && t.shape == DRAGON_DRESS_SHAPE)
        || (t.std_mode == 15 && t.shape == DRAGON_HELMET_SHAPE)
    {
        // oracle 的三个分支（项链/衣服/头盔）**逐字相同** ⇒ 合并（行为不变）。
        match job {
            0 => {
                t.mc = 0;
                t.sc = 0;
            }
            1 => {
                t.dc = 0;
                t.sc = 0;
            }
            2 => {
                t.dc = 0;
                t.mc = 0;
            }
            _ => {}
        }
    } else if (t.std_mode == 5 || t.std_mode == 6) && t.shape == DRAGON_WEAPON_SHAPE {
        match job {
            0 => {
                t.dc = make_word16(lo_byte(t.dc) + 1, 255.min(hi_byte(t.dc) + 28));
                t.mc = 0;
                t.sc = 0;
                // `(ushort)(LoByte(AC) - 2)`：byte→int→ushort 回绕。
                t.ac = make_word16(lo_byte(t.ac).wrapping_sub(2), hi_byte(t.ac));
            }
            1 => {
                t.sc = 0;
                t.mac = if hi_byte(t.mac) > 12 {
                    make_word16(lo_byte(t.mac), hi_byte(t.mac) - 12)
                } else {
                    make_word16(lo_byte(t.mac), 0)
                };
            }
            2 => {
                t.dc = make_word16(lo_byte(t.dc) + 2, 255.min(hi_byte(t.dc) + 10));
                t.mc = 0;
                t.ac = make_word16(lo_byte(t.ac).wrapping_sub(2), hi_byte(t.ac));
            }
            _ => {}
        }
    } else if t.std_mode == 53 {
        if t.shape == LOLLIPOP_SHAPE {
            match job {
                0 => {
                    t.dc = make_word16(lo_byte(t.dc), 255.min(hi_byte(t.dc) + 2));
                    t.mc = 0;
                    t.sc = 0;
                }
                1 => {
                    t.dc = 0;
                    t.mc = make_word16(lo_byte(t.mc), 255.min(hi_byte(t.mc) + 2));
                    t.sc = 0;
                }
                2 => {
                    t.dc = 0;
                    t.mc = 0;
                    t.sc = make_word16(lo_byte(t.sc), 255.min(hi_byte(t.sc) + 2));
                }
                _ => {}
            }
        } else if t.shape == GOLDMEDAL_SHAPE
            || t.shape == SILVERMEDAL_SHAPE
            || t.shape == BRONZEMEDAL_SHAPE
        {
            match job {
                0 => {
                    t.dc = make_word16(lo_byte(t.dc), 255.min(hi_byte(t.dc)));
                    t.mc = 0;
                    t.sc = 0;
                }
                1 => {
                    t.dc = 0;
                    t.mc = make_word16(lo_byte(t.mc), 255.min(hi_byte(t.mc)));
                    t.sc = 0;
                }
                2 => {
                    t.dc = 0;
                    t.mc = 0;
                    t.sc = make_word16(lo_byte(t.sc), 255.min(hi_byte(t.sc)));
                }
                _ => {}
            }
        }
    }
}

/// `ClientQueryBagItems` 的**尾**：每件 `EncodeBuffer(clientItem) + '/'`（`Operate.cs:56`）。
#[must_use]
pub fn bagitems_tail(items: &[ClientItem<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    for ci in items {
        out.extend_from_slice(&edcode::encode(&encode_client_item(ci)));
        out.push(b'/');
    }
    out
}

/// `SM_BAGITEMS`（`PlayObject.Operate.cs:59-62`）：`MakeMessage(SM_BAGITEMS, ActorId, 0, 0, ItemList.Count)` + 尾原样。
#[must_use]
pub fn sm_bagitems(actor_id: i32, count: usize, tail: &[u8]) -> Vec<u8> {
    let series = u16::try_from(count).unwrap_or(u16::MAX);
    let header =
        smframe::command_header(actor_id, mir2_protocol::messages::SM_BAGITEMS, 0, 0, series);
    smframe::gm_data_body(header, tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tpl() -> StdItem {
        StdItem {
            name: "木剑".into(),
            std_mode: 5,
            shape: 1,
            weight: 3,
            ani_count: 0,
            looks: 100,
            dura_max: 20,
            ac: 0,
            mac: 0,
            dc: 3,
            mc: 0,
            sc: 0,
            price: 10,
            reference: String::new(),
            ..StdItem::default()
        }
    }

    /// `WriteAsciiString` 三态：定长 14 + 1B 长度；空串长度字节 0；超长截断且长度字节 = 14。
    #[test]
    fn write_ascii_string_matches_oracle_semantics() {
        let mut out = Vec::new();
        write_ascii_string(&mut out, "木剑", 14);
        assert_eq!(out.len(), 15, "1B 长度 + 14B 定长");
        assert_eq!(out[0], 4, "GBK 两字 = 4 字节");
        assert_eq!(&out[1..5], &GBK.encode("木剑").0[..]);
        assert!(out[5..].iter().all(|&b| b == 0), "补零到 14");

        let mut empty = Vec::new();
        write_ascii_string(&mut empty, "", 14);
        assert_eq!(empty.len(), 15);
        assert_eq!(empty[0], 0);
        assert!(empty[1..].iter().all(|&b| b == 0));

        let mut long = Vec::new();
        write_ascii_string(&mut long, "0123456789ABCDEFGH", 14);
        assert_eq!(long.len(), 15);
        assert_eq!(long[0], 14, "超长 ⇒ 长度字节 = 14（截断）");
        assert_eq!(&long[1..], b"0123456789ABCD");
    }

    /// `encode_client_item` 的总长固定 124B（`ClientItem.WritePacket` 字段序逐项），并校验几处关键偏移。
    #[test]
    fn encode_client_item_layout_is_stable() {
        let t = tpl();
        let ci = ClientItem {
            tpl: &t,
            name: t.name.clone(),
            make_index: 29_033_301,
            dura: 20,
            dura_max: 20,
            desc: [0; 14],
        };
        let b = encode_client_item(&ci);
        assert_eq!(b.len(), 124, "ClientItem 定长 124B");
        // Name(15B) → StdMode@15 / Shape@16 / Weight@17 / AniCount@18 / SpecialPwr@19 / ItemDesc@20 / pad@21
        // → Looks@22..24 → DuraMax@24..26.
        assert_eq!(b[15], 5, "StdMode");
        assert_eq!(b[22..24], 100u16.to_le_bytes(), "Looks");
        assert_eq!(b[24..26], 20u16.to_le_bytes(), "DuraMax");
        // 尾部：MakeIndex@100 / Dura@104 / DuraMax@106 / Desc@108..122 / 2B pad。
        assert_eq!(b[100..104], 29_033_301i32.to_le_bytes(), "MakeIndex");
        assert_eq!(b[104..106], 20u16.to_le_bytes(), "Dura");
        assert_eq!(b[106..108], 20u16.to_le_bytes(), "DuraMax");
        assert!(b[108..].iter().all(|&x| x == 0), "Desc+2 pad 全 0");
    }

    /// 652 专用编码器 = 冻结客户端 `TClientItem`（D-16）：`TClientStdItem` 116B
    /// （`Grobal2.pas:1981-2010`，Name `string[20]`）+ `MakeIndex@116 / Dura@120 / DuraMax@122`。
    ///
    /// 牙：把 Name 长度改回 14 ⇒ Name 字段/后续偏移与总长断言红；把 MakeIndex 偏移改回 100
    /// ⇒ `@116` 断言红。旧 oracle 编码器（200/201）同一入参仍 124B 且 `MakeIndex@100`，不受影响。
    #[test]
    fn encode_client_detail_item_uses_frozen_116b_std_layout() {
        let t = StdItem {
            name: "木剑".into(),
            std_mode: 5,
            shape: 1,
            weight: 3,
            ani_count: 7,
            special_pwr: 2,
            item_desc: 9,
            looks: 100,
            dura_max: 20,
            ac: 0x0201,
            mac: 0x0403,
            dc: 0x0605,
            mc: 0x0807,
            sc: 0x0A09,
            need: 11,
            need_level: 12,
            need_identify: 1,
            price: 1200,
            unique_item: 1,
            overlap_item: 2,
            item_type: 3,
            item_set: 4,
            ..StdItem::default()
        };
        let ci = ClientItem {
            tpl: &t,
            name: "木剑".into(),
            make_index: 55_432,
            dura: 20,
            dura_max: 99,
            desc: [0; 14],
        };
        let b = encode_client_detail_item(&ci);
        assert_eq!(b.len(), 124, "TClientItem = 116B std + 8B 实例尾");
        // Name: `string[20]` ⇒ 1B 长度 + 20B 定长（占 21B）。
        assert_eq!(b[0], 4, "GBK 木剑 = 4 字节长度前缀");
        assert_eq!(&b[1..5], &GBK.encode("木剑").0[..], "名字字节");
        assert!(b[5..21].iter().all(|&x| x == 0), "Name 定长 20 补零");
        // `TClientStdItem` 逐字段偏移。
        assert_eq!(b[21], 5, "StdMode@21");
        assert_eq!(b[22], 1, "Shape@22");
        assert_eq!(b[23], 3, "Weight@23");
        assert_eq!(&b[24..26], &7u16.to_le_bytes(), "AniCount Word@24");
        assert_eq!(b[26], 2, "Source@26 = SpecialPwr");
        assert_eq!(b[27], 9, "Reserved@27 = ItemDesc");
        assert_eq!(b[28], 1, "NeedIdentify@28");
        assert_eq!(&b[29..31], &100u16.to_le_bytes(), "looks Word@29");
        assert_eq!(&b[31..33], &20u16.to_le_bytes(), "DuraMax Word@31");
        assert_eq!(&b[33..37], &0x0201i32.to_le_bytes(), "AC Integer@33");
        assert_eq!(&b[37..41], &0x0403i32.to_le_bytes(), "MAC Integer@37");
        assert_eq!(&b[41..45], &0x0605i32.to_le_bytes(), "DC Integer@41");
        assert_eq!(&b[45..49], &0x0807i32.to_le_bytes(), "MC Integer@45");
        assert_eq!(&b[49..53], &0x0A09i32.to_le_bytes(), "SC Integer@49");
        assert_eq!(&b[53..57], &11i32.to_le_bytes(), "Need Integer@53");
        assert_eq!(&b[57..61], &12i32.to_le_bytes(), "NeedLevel Integer@57");
        assert_eq!(&b[61..65], &1200i32.to_le_bytes(), "Price Integer@61");
        assert_eq!(b[65], 1, "UniqueItem@65");
        assert_eq!(b[66], 2, "Overlap@66");
        assert_eq!(b[67], 3, "ItemType@67");
        assert_eq!(&b[68..70], &4u16.to_le_bytes(), "ItemSet Word@68");
        assert!(
            b[70..116].iter().all(|&x| x == 0),
            "Binded/reserve/AddOn/Eva @70..116 全零"
        );
        // 冻结 `TClientItem` 实例尾。
        assert_eq!(&b[116..120], &55_432i32.to_le_bytes(), "MakeIndex@116");
        assert_eq!(&b[120..122], &20u16.to_le_bytes(), "Dura@120");
        assert_eq!(&b[122..124], &99u16.to_le_bytes(), "DuraMax@122");
        // 旧 oracle 布局不回归（200/201 继续走它）：同入参 124B、`MakeIndex@100`。
        let old = encode_client_item(&ci);
        assert_eq!(old.len(), 124, "oracle ClientItem 仍 124B");
        assert_eq!(
            &old[100..104],
            &55_432i32.to_le_bytes(),
            "oracle MakeIndex@100（不得回归）"
        );
        assert_eq!(&old[104..106], &20u16.to_le_bytes(), "oracle Dura@104");
        assert_eq!(&old[106..108], &99u16.to_le_bytes(), "oracle DuraMax@106");
        assert_ne!(
            &old[116..120],
            &b[116..120],
            "两种布局的尾部偏移不同 ⇒ 不是同一编码器"
        );
    }

    /// 652 编码器同样先做 `GetUpgradeStdItem` 差量（与 [`encode_client_item`] 同口径），
    /// 再按冻结偏移落字节。
    #[test]
    fn encode_client_detail_item_applies_upgrade_delta() {
        let t = StdItem {
            std_mode: 5,
            special_pwr: 1,
            ac: w(1, 2),
            slowdown: 1,
            ..StdItem::default()
        };
        let desc = [1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 1, 1, 0];
        let ci = ClientItem {
            tpl: &t,
            name: "x".into(),
            make_index: 1,
            dura: 1,
            dura_max: 2,
            desc,
        };
        let b = encode_client_detail_item(&ci);
        assert_eq!(b[26], 8, "Source@26 = 升级后的 SpecialPwr（Desc[7]=8）");
        assert_eq!(
            &b[33..37],
            &i32::from(w(5, 8)).to_le_bytes(),
            "AC@33 已叠加差量（基值 w(1,2)）"
        );
        assert_eq!(b[74], 0, "Binded/reserve 区恒 0（C# Slowdown 无冻结字段）");
    }

    /// 尾：每件 `Encode(ClientItem) + '/'`，件数与长度随 `ItemList.Count`。
    #[test]
    fn bagitems_tail_joins_encoded_items_with_slash() {
        let t = tpl();
        let one = ClientItem {
            tpl: &t,
            name: t.name.clone(),
            make_index: 1,
            dura: 5,
            dura_max: 20,
            desc: [0; 14],
        };
        let tail = bagitems_tail(&[one]);
        assert_eq!(tail.last(), Some(&b'/'));
        // 去掉末尾 '/' 后应等于 `edcode::encode(encode_client_item(...))`。
        let expect = edcode::encode(&encode_client_item(&ClientItem {
            tpl: &t,
            name: t.name.clone(),
            make_index: 1,
            dura: 5,
            dura_max: 20,
            desc: [0; 14],
        }));
        assert_eq!(&tail[..tail.len() - 1], &expect[..]);
    }

    /// `ClientMagic` 固定 84B（`ClientMagic.WritePacket` 4 + `MagicInfo.GetBuffer` 76 + i32 4）。
    /// 偏移逐项钉死（G-3）。
    #[test]
    fn encode_client_magic_is_84_bytes_with_oracle_offsets() {
        let m = mir2_data::MagicInfo {
            magic_id: 17,
            magic_name: "heal".into(),
            effect_type: 3,
            effect: 4,
            spell: 5,
            power: 6,
            train_level: [1, 2, 3, 4],
            max_train: [10, 20, 30, 40],
            train_lv: 3,
            job: 1,
            delay_time: 100,
            def_spell: 7,
            def_power: 8,
            max_power: 9,
            def_max_power: 10,
            desc: "d".into(),
        };
        let b = encode_client_magic(0x41, 2, 100, &m);
        assert_eq!(b.len(), 84);
        assert_eq!(
            &b[0..8],
            &[0x41, 2, 0, 0, 100, 0, 0, 0],
            "Key/Level/pad/CurTrain"
        );
        assert_eq!(u16::from_le_bytes([b[8], b[9]]), 17, "MagicId");
        assert_eq!(b[10], 4, "名前缀长度");
        assert_eq!(&b[11..15], b"heal");
        assert_eq!(&b[15..25], &[0u8; 10], "定长 14 补零");
        assert_eq!((b[25], b[26], b[27]), (3, 4, 0));
        assert_eq!(u16::from_le_bytes([b[28], b[29]]), 5, "Spell");
        assert_eq!(u16::from_le_bytes([b[30], b[31]]), 6, "Power");
        assert_eq!(&b[32..36], &[1, 2, 3, 4], "TrainLevel[4]");
        assert_eq!(
            i32::from_le_bytes(b[36..40].try_into().unwrap()),
            10,
            "MaxTrain[0]"
        );
        assert_eq!((b[52], b[53], b[54], b[55]), (3, 1, 0, 0));
        assert_eq!(i32::from_le_bytes(b[56..60].try_into().unwrap()), 100);
        assert_eq!((b[60], b[61]), (7, 8));
        assert_eq!(u16::from_le_bytes([b[62], b[63]]), 9, "MaxPower");
        assert_eq!(b[64], 10);
        assert_eq!(b[65], 1, "Desc 前缀长度");
        assert_eq!(b[66], b'd');
        assert_eq!(&b[81..84], &[0, 0, 0]);
        assert_eq!(encode_magic_info(&m).len(), 76);
    }

    /// `ChangeItemWithLevel`（G-2）：`Shape 9` + `StdMode 10/11` 且 `level>20` 才加值。
    #[test]
    fn change_item_with_level_only_for_wing_dress() {
        let mut t = mir2_data::StdItem {
            std_mode: 10,
            shape: 9,
            dc: 0x0100,
            mc: 0,
            sc: 0,
            ac: 0x0202,
            mac: 0,
            ..mir2_data::StdItem::default()
        };
        change_item_with_level(&mut t, 45); // 40..50 档
        assert_eq!(t.dc, 0x0100 + 0x0300);
        assert_eq!(t.mc, 0x0400);
        assert_eq!(t.sc, 0x0400);
        assert_eq!(t.ac, 0x0202 + 0x0505);
        assert_eq!(t.mac, 0x0201);
        // 等级 <=20：不变。
        let mut t2 = t.clone();
        change_item_with_level(&mut t2, 20);
        assert_eq!(t2, t);
        // 非 wing / 非衣服：不变。
        let mut t3 = mir2_data::StdItem {
            std_mode: 10,
            shape: 8,
            ..mir2_data::StdItem::default()
        };
        change_item_with_level(&mut t3, 60);
        assert_eq!(
            t3,
            mir2_data::StdItem {
                std_mode: 10,
                shape: 8,
                ..Default::default()
            }
        );
    }

    /// `ChangeItemByJob`（G-2）：龙系外观按职业裁剪；武器战士支的 AC 低位 `0-2` 按 ushort 回绕。
    #[test]
    fn change_item_by_job_dragon_branches() {
        let mut ring = mir2_data::StdItem {
            std_mode: 22,
            shape: 198,
            dc: 0x0503,
            mc: 0x1111,
            sc: 0x2222,
            ..mir2_data::StdItem::default()
        };
        change_item_by_job(&mut ring, 0);
        assert_eq!(ring.dc, 0x0903, "Lo=3, Hi=5+4");
        assert_eq!((ring.mc, ring.sc), (0, 0));

        let mut weapon = mir2_data::StdItem {
            std_mode: 5,
            shape: 37,
            dc: 0x0100,
            ac: 0x0000,
            ..mir2_data::StdItem::default()
        };
        change_item_by_job(&mut weapon, 0);
        assert_eq!(weapon.dc, 0x1D01, "Lo=0+1, Hi=1+28");
        // `(ushort)(LoByte(AC) - 2)`：0-2 回绕成 0xFFFE；`MakeWord(0xFFFE, Hi)` = 0xFFFE
        // （bit8 串进高字节，但高字节本就是 0）。
        assert_eq!(weapon.ac, 0xFFFE);

        // 边界（ushort 重载）：`LoByte(DC)=255` ⇒ `(ushort)(255+1)=0x0100` ⇒ 高字节 `|1`。
        let mut brace = mir2_data::StdItem {
            std_mode: 26,
            shape: 199,
            dc: 0x04FF,
            ac: 0,
            ..mir2_data::StdItem::default()
        };
        change_item_by_job(&mut brace, 0);
        // low=(0xFF+1)=0x0100；high=min(255, 4+2)=6 ⇒ `6<<8 | 0x0100` = 0x0700（bit8 串入）。
        assert_eq!(brace.dc, 0x0700, "ushort 重载：low 的 bit8 串进高字节");

        let mut dress = mir2_data::StdItem {
            std_mode: 11,
            shape: 10,
            dc: 0x1111,
            mc: 0x2222,
            sc: 0x3333,
            ..mir2_data::StdItem::default()
        };
        change_item_by_job(&mut dress, 1);
        assert_eq!((dress.dc, dress.mc, dress.sc), (0, 0x2222, 0));
    }

    fn w(lo: u8, hi: u8) -> u16 {
        u16::from(lo) | (u16::from(hi) << 8)
    }

    /// A-09：`encode_client_item` 统一做 `GetUpgradeStdItem`（模板 + `desc` ⇒ 有效物品），
    /// 且线上 `ClientItem.Desc` 恒 14 个 0（oracle 从不给 `clientItem.Desc` 赋值）。
    ///
    /// 牙：恢复成“直接用 `ci.tpl`” ⇒ DC/MAC/AC/`SpecialPwr` 断言红；把尾部改回写 `ci.desc`
    /// ⇒ `Desc` 全 0 断言红。
    #[test]
    fn encode_client_item_applies_upgrade_delta_and_writes_zero_desc() {
        let t = mir2_data::StdItem {
            name: "木剑".into(),
            std_mode: 5,
            ac: w(1, 2),
            mac: w(3, 4),
            dc: w(5, 6),
            mc: w(7, 8),
            sc: w(9, 10),
            slowdown: 1,
            special_pwr: 1,
            ..mir2_data::StdItem::default()
        };
        let desc = [1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 1, 1, 0];
        let ci = ClientItem {
            tpl: &t,
            name: t.name.clone(),
            make_index: 9,
            dura: 1,
            dura_max: 2,
            desc,
        };
        let b = encode_client_item(&ci);
        assert_eq!(b.len(), 124, "ClientItem 定长 124B");
        // 偏移：SpecialPwr@19 / ItemDesc@20 / AC@26 / MAC@28 / DC@30 / MC@32 / SC@34 /
        // Slowdown@74 / Tox@75 / Desc@108..122。
        assert_eq!(b[19], 8, "Desc[7]=8 ⇒ SpecialPwr=8");
        assert_eq!(b[20], 0, "Desc[10]=0 ⇒ ItemDesc 不变");
        assert_eq!(u16::from_le_bytes([b[26], b[27]]), w(5, 8), "AC");
        assert_eq!(
            u16::from_le_bytes([b[28], b[29]]),
            w(3, 11),
            "MAC（Desc[4] 丢弃）"
        );
        assert_eq!(u16::from_le_bytes([b[30], b[31]]), w(5, 7), "DC");
        assert_eq!(u16::from_le_bytes([b[32], b[33]]), w(7, 10), "MC");
        assert_eq!(u16::from_le_bytes([b[34], b[35]]), w(9, 13), "SC");
        assert_eq!(b[74], 2, "Slowdown = 1 + Desc[12]");
        assert_eq!(b[75], 0, "Tox = 0 + Desc[13]");
        assert!(
            b[108..122].iter().all(|&x| x == 0),
            "线上 ClientItem.Desc 恒 0（与 UserItem.Desc 无关）"
        );
        assert!(b[122..].iter().all(|&x| x == 0), "尾部 2 pad");
    }

    /// 已升级模板走 `encode_client_item_prepared` 时**不得二次叠加**差量。
    #[test]
    fn encode_client_item_prepared_does_not_reapply_upgrade() {
        let t = mir2_data::StdItem {
            std_mode: 5,
            dc: w(5, 6),
            mac: w(3, 4),
            ..mir2_data::StdItem::default()
        };
        let desc = [1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 1, 1, 0];
        let (upgraded, _) = crate::bag::upgrade_std_item(&t, &desc);
        let raw = ClientItem {
            tpl: &t,
            name: "x".into(),
            make_index: 1,
            dura: 0,
            dura_max: 0,
            desc,
        };
        let prepared = ClientItem {
            tpl: &upgraded,
            name: "x".into(),
            make_index: 1,
            dura: 0,
            dura_max: 0,
            desc,
        };
        assert_eq!(
            encode_client_item(&raw),
            encode_client_item_prepared(&prepared),
            "prepared 对已升级模板原样编码"
        );
        assert_eq!(
            u16::from_le_bytes([
                encode_client_item_prepared(&prepared)[30],
                encode_client_item_prepared(&prepared)[31]
            ]),
            w(5, 7),
            "DC 只叠加一次（叠加两次会变成 w(5,8)）"
        );
    }
}
