//! 地图与格子存储 —— 移植源：
//! - `src/M2Server/Maps/Envirnoment.cs`（`AddMapObject` / `GetCellInfo` / `MoveToMovingObject` / `CellMatch` / `CellValid`）
//! - `src/Modules/SystemModule/Data/MapCellInfo.cs`、`CellObject.cs`、`CellType.cs`
//!
//! 逐条保真的点（别"顺手修"）：
//! 1. **列主序**：`CellArray[x * Height + y]`（C# `Envirnoment.cs` 的索引方式）；
//! 2. `GetCellInfo` 失败时 C# 返回 `ref CellArray[0]`——于是 `MoveToMovingObject` 在
//!    "越界/不可走"时会读到**第 0 格**的属性与对象表（`cellSuccess=false` 但后续仍有
//!    `if (canMove && cellInfo.Valid)` 分支）。此处原样保留：失败返回 `Grid::cell0`。
//! 3. `Valid` 即 `Attribute == Walk`；`IsAvailable` 即 `ObjList` 非空。
//! 4. `AddMapObject` 只在"格子在界内且 Valid"时追加；首次加入会置 `add_to_mapped`。

/// `src/Modules/SystemModule/Data/CellType.cs`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CellType {
    Event = 1,
    Play = 2,
    Item = 3,
    MapRoute = 4,
    MapEvent = 5,
    Door = 6,
    Roon = 7,
    Merchant = 8,
    Monster = 9,
    SavleMonster = 10,
    CastleDoor = 11,
}

/// `CellObject.cs` 里的 `CellAttribute`（`Valid` 的判据）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CellAttribute {
    /// 可以走动
    Walk = 0,
    HighWall = 1,
    /// 不能走动
    LowWall = 2,
}

impl Default for CellAttribute {
    /// C# `MapCellInfo` 的字段初始值就是 `CellAttribute.Walk`。
    fn default() -> Self {
        CellAttribute::Walk
    }
}

/// 地面物品的类别（world 侧只读分片，owner §25.1 裁决 (A)）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloorItemKind {
    /// 普通物品（`CellObject.cell_obj_id` = `StdItem` 序号）
    Item,
    /// 金币（`CellObject.cell_obj_id` = 落主 `ActorId`）
    Gold,
}

/// 地面物品的**最小身份**（不掉落"完整 `MapItem`"：只记接线层无法可靠反推的字段）。
///
/// 记账点在**显式落格注入**时（`MapGrid::add_floor_item`；oracle 死亡掉落因
/// `Envir.AddItemToMap` 首行 `MapItem.ItemId == 0` 门而恒不落地，故生产路径不落格），
/// 字段来源见 `owner §25.1`：
/// `kind/index/count` 供 `ground::GroundItem` 装配，`item_id` 是删除格子的唯一键，
/// `of_base_object` = oracle `RM_DIEDROPITEM` 的 `wParam`（`BaseObject.cs:2437/2442`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloorItemMeta {
    pub kind: FloorItemKind,
    /// `StdItem` 序号（1-based）；金币 = 0。
    pub index: u16,
    /// 金币数 / 物品数（物品恒 1）。
    pub count: i32,
    /// 唯一 id（物品 = `UserItem.MakeIndex`；金币 = 落主 `ActorId`）。
    pub item_id: i32,
    /// 掉落归属者（0 = 任何人可拾）。
    pub of_base_object: i32,
}

/// `src/Modules/SystemModule/Data/CellObject.cs`（结构体，按值存放）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellObject {
    /// 唯一 ID（对应 C# 的 `ActorId` / 地图事件 Id）
    pub cell_obj_id: i32,
    /// Cell 类型
    pub cell_type: CellType,
    /// 精灵对象（玩家/怪物/商人）
    pub actor_object: bool,
    /// 添加时间（虚拟时钟，见 `crate::clock`）
    pub add_time: i64,
    /// 地面物品的最小身份（只读分片记账；非物品对象为 `None`）。
    pub item: Option<FloorItemMeta>,
}

/// `src/Modules/SystemModule/Data/MapCellInfo.cs`。
///
/// C# 用 `NativeList<CellObject>`（本仓库内置集合）；语义与 `Vec` 一致（`Remove` 删除首个相等元素、
/// `RemoveAt` 按下标删、`Clear` 清空），故直接用 `Vec`。
#[derive(Clone, Debug, Default)]
pub struct MapCellInfo {
    pub obj_list: Vec<CellObject>,
    pub attribute: CellAttribute,
}

impl MapCellInfo {
    pub fn new() -> Self {
        MapCellInfo {
            obj_list: Vec::new(),
            attribute: CellAttribute::Walk,
        }
    }

    /// 对应 `Count => ObjList == null ? 0 : ObjList.Count`。
    pub fn count(&self) -> usize {
        self.obj_list.len()
    }

    /// 对应 `Valid => Attribute == CellAttribute.Walk`。
    pub fn valid(&self) -> bool {
        self.attribute == CellAttribute::Walk
    }

    /// 对应 `IsAvailable => ObjList?.Count > 0`。
    pub fn is_available(&self) -> bool {
        !self.obj_list.is_empty()
    }

    pub fn add(&mut self, cell: CellObject) {
        self.obj_list.push(cell);
    }

    pub fn remove_at(&mut self, index: usize) {
        self.obj_list.remove(index);
    }

    /// 对应 `Remove(CellObject index)`：删除首个相等元素。
    pub fn remove_value(&mut self, cell: &CellObject) -> bool {
        if let Some(pos) = self.obj_list.iter().position(|c| c == cell) {
            self.obj_list.remove(pos);
            true
        } else {
            false
        }
    }

    pub fn clear(&mut self) {
        self.obj_list.clear();
    }

    pub fn set_attribute(&mut self, attribute: CellAttribute) {
        self.attribute = attribute;
    }
}

/// 一次移动请求（把 `MoveToMovingObject` 的多参数收敛成一个结构体，便于调用点自解释）。
#[derive(Clone, Copy, Debug)]
pub struct MoveRequest {
    pub from_x: i32,
    pub from_y: i32,
    pub actor_id: i32,
    /// 对应 oracle `cert.CellType`。只在 `moveObject.CellObjId == 0` 的初始化支被读
    /// （见 [`MapGrid::move_object`]），其余分支忽略。
    pub cert_cell_type: CellType,
    pub to_x: i32,
    pub to_y: i32,
    /// 对应 C# 的 `boFlag`：true 时跳过阻挡判定
    pub ignore_block: bool,
    pub add_time: i64,
}

/// 一条地图连接点的**落地目标**（`MapRouteItem` 的 `Envir/X/Y` 三元组）。
///
/// 等价于 oracle 的 `MapRouteItem.Envir`（目标图）+ `.X`/`.Y`（目标坐标）；本仓用 `map_id` 而非
/// `IEnvirnoment` 引用（见 `crates/envir` 的 `MapRegistry`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RouteHop {
    pub dst_map_id: usize,
    pub dst_x: i32,
    pub dst_y: i32,
}

/// 启动灌入**一条**连接点所需的最小信息（`map_id` 由调用方按注册表下标给出）。
///
/// `crates/world-bevy` 不依赖 `crates/envir`（避免反向依赖）⇒ 用本中立结构承载
/// `mir2_envir::ResolvedRoute` 的字段，由宿主（`bins/game-svr`）做映射。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapRouteSpec {
    /// 源图 `map_id`。
    pub map_id: usize,
    pub x: i32,
    pub y: i32,
    /// `MapRouteItem.RouteId`（帧不读，仅作格子→hop 的键；唯一即可）。
    pub route_id: i32,
    pub hop: RouteHop,
}

/// `OpenMir2.Data.DoorStatus`（`src/OpenMir2/Data/DoorStatus.cs:3-7`）：**可被同组多门共享**的
/// 可变状态（引用类型 ⇒ 同组门共享同一实例）。
///
/// 与 `mir2-rs/crates/envir/src/mapfile.rs:83-90` 的 `DoorStatus` **逐字段同型**（`open_tick` 是 `i32`
/// 不是 `i64`——对齐 C# `int`；`crates/world-bevy` 不依赖 `crates/envir`，故此处镜像定义，由宿主搬运）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DoorStatus {
    pub opened: bool,
    pub open_tick: i32,
}

/// `src/Modules/SystemModule/Data/MapDoor.cs` 的一条门（镜像 `crates/envir/src/mapfile.rs:92-102`）。
///
/// `status_id` 是 C# `MapDoor.Status` 对象身份的 Rust 表示：两条门 `status_id` 相同 ⇔ C# 里它们
/// 是**同一个** `DoorStatus` 实例。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapDoor {
    pub x: i16,
    pub y: i16,
    /// C# `n08 = btDoorIndex & 0x7F`（> 0）。
    pub n08: u8,
    /// `LoadMapData` 里恒为 0（`MapDoor.DoorId` 默认值）。
    pub door_id: i32,
    pub status_id: usize,
}

/// 地图格子网格（`Envirnoment` 的 `CellArray` + `Width`/`Height`）。
///
/// 数组**恒非空**（至少 1 格），以便复刻 `GetCellInfo` 失败时返回 `CellArray[0]` 的行为。
#[derive(Clone, Debug)]
pub struct MapGrid {
    pub width: i32,
    pub height: i32,
    cells: Vec<MapCellInfo>,
    /// `route_id` → 落地目标。替代 oracle 的全局 `M2Share.CellObjectMgr`（帧不读该表）。
    routes: Vec<(i32, RouteHop)>,
    /// `Envirnoment.Flag.boNEEDHOLE`（`MapInfo.txt` 的 `NEEDHOLE` 段）。
    ///
    /// **仅在 `PlayObject.Walk` 的 `MapRoute` 支被读**（`PlayObject.cs:1874`：作为**目标图**的
    /// `mapRoute.Envir.Flag.boNEEDHOLE`）——本图作为 route 的落地目标时才有意义，故由宿主
    /// （`bins/game-svr`）按注册表逐图灌入；缺省 `false`（合成 golden 场景行为不变）。
    need_hole: bool,
    /// `Envir.Flag.FightZone`（`MapInfo.txt` 的 `FIGHT` 段）——`DieDropItems`
    /// （`BaseObject.cs:2452`）的首道地图门。由宿主按注册表逐图灌入；缺省 `false`。
    fight_zone: bool,
    /// `Envir.Flag.Fight3Zone`（`MapInfo.txt` 的 `FIGHT3` 段）——同 `DieDropItems` 的地图门。
    fight3_zone: bool,
    /// `Envir.Flag.NoDropItem`（`MapInfo.txt` 的 `NODROPITEM` 段）——
    /// `KillTargetTrigger` 第二段 `!NoItem || !NoDropItem` 的地图侧门。
    no_drop_item: bool,
    /// `Envir.Flag.SafeArea`（`MapInfo.txt` 的 `SAFE` 段）——无参 `InSafeZone()` 的真值源
    /// （内存事实：无参重载恒等于地图旗标）。由宿主按注册表逐图灌入；缺省 `false`。
    /// 消费方：主击保护 / 22 火墙（卡 `openmir2-safe-zone-flag-writepoint`）、
    /// `GetGuildRelation` 的安全区门（`PlayObject.Base.cs:3531-3541` 的 `GetGuildRelation`；卡 `openmir2-pk-settlement`）。
    safe_area: bool,
    /// `Envir.Flag.Mine`（`MapInfo.txt` 的 `MINE` 段）——`PlayObject.Base.cs:1564`
    /// `PileStones` 里 `MakeMine()` 的地图门。宿主按注册表逐图灌入；缺省 `false`。
    mine: bool,
    /// `Envir.Flag.boMINE2`（`MapInfo.txt` 的 `MINE2` 段）——同处 `MakeMine2()` 的地图门。
    /// 部署无 MINE2 图（唯一 MINE 图 D401）⇒ 生产不可达；本仓只存旗标、不实现 MakeMine2
    /// （卡 `openmir2-mining` 登记）。
    mine2: bool,
    /// 每图门表（`Envirnoment.DoorList`，`:48`/`:64`）。由宿主从注册表
    /// （`MapFile.doors`）灌入；缺省空 ⇒ [`MapGrid::arround_door_opened`] 恒 `true`（改动前行为不变）。
    doors: Vec<MapDoor>,
    /// 门的 `DoorStatus` 实例表（对应 C# 各 `DoorStatus` 对象，`door.status_id` 索引）。
    door_status: Vec<DoorStatus>,
}

impl MapGrid {
    pub fn new(width: i32, height: i32) -> Self {
        assert!(
            width > 0 && height > 0,
            "地图尺寸必须为正（C# 侧由 Map 文件给出）"
        );
        let n = (width as usize) * (height as usize);
        let mut cells = Vec::with_capacity(n);
        for _ in 0..n {
            cells.push(MapCellInfo::new());
        }
        MapGrid {
            width,
            height,
            cells,
            routes: Vec::new(),
            need_hole: false,
            fight_zone: false,
            fight3_zone: false,
            no_drop_item: false,
            safe_area: false,
            mine: false,
            mine2: false,
            doors: Vec::new(),
            door_status: Vec::new(),
        }
    }

    /// 设 `Flag.boNEEDHOLE`（route 落地门的输入；宿主按注册表逐图灌入，幂等）。
    pub fn set_need_hole(&mut self, need_hole: bool) {
        self.need_hole = need_hole;
    }

    /// 读 `Flag.boNEEDHOLE`（`PlayObject.cs:1874` 作为**目标图**读）。
    #[must_use]
    pub fn need_hole(&self) -> bool {
        self.need_hole
    }

    /// 设置 `Envir.Flag.FightZone`/`Fight3Zone`（`DieDropItems` 的地图门；`BaseObject.cs:2452`）。
    pub fn set_fight_zone(&mut self, fight_zone: bool, fight3_zone: bool) {
        self.fight_zone = fight_zone;
        self.fight3_zone = fight3_zone;
    }

    /// `Envir.Flag.FightZone || Envir.Flag.Fight3Zone`（`DieDropItems` 取反门）。
    #[must_use]
    pub fn is_fight_zone(&self) -> bool {
        self.fight_zone || self.fight3_zone
    }

    /// 设置 `Envir.Flag.NoDropItem`（`KillTargetTrigger` 第二段的地图门）。
    pub fn set_no_drop_item(&mut self, no_drop_item: bool) {
        self.no_drop_item = no_drop_item;
    }

    /// 读 `Envir.Flag.NoDropItem`。
    #[must_use]
    pub fn no_drop_item(&self) -> bool {
        self.no_drop_item
    }

    /// 设置 `Envir.Flag.SafeArea`（无参 `InSafeZone()` 的真值源；宿主逐图灌入，幂等）。
    pub fn set_safe_area(&mut self, safe_area: bool) {
        self.safe_area = safe_area;
    }

    /// 读 `Envir.Flag.SafeArea`（无参 `InSafeZone()` 恒等于它）。消费方：主击保护 / 22 火墙
    /// （卡 `openmir2-safe-zone-flag-writepoint`）、`GetGuildRelation` 安全区门
    /// （`PlayObject.Base.cs:3531-3541` 的 `GetGuildRelation`；卡 `openmir2-pk-settlement`）。
    #[must_use]
    pub fn safe_area(&self) -> bool {
        self.safe_area
    }

    /// 设 `Envir.Flag.Mine` / `boMINE2`（`MapInfo.txt` 的 `MINE`/`MINE2` 段；宿主逐图灌入，幂等）。
    pub fn set_mine(&mut self, mine: bool, mine2: bool) {
        self.mine = mine;
        self.mine2 = mine2;
    }

    /// 读 `Envir.Flag.Mine`（`PileStones` 的 `MakeMine()` 门）。
    #[must_use]
    pub fn is_mine(&self) -> bool {
        self.mine
    }

    /// 读 `Envir.Flag.boMINE2`（`MakeMine2()` 门；部署不可达）。
    #[must_use]
    pub fn is_mine2(&self) -> bool {
        self.mine2
    }

    /// 对应 `CellMatch(nX, nY) => nX >= 0 && nX < Width && nY >= 0 && nY < Height`。
    pub fn cell_match(&self, x: i32, y: i32) -> bool {
        x >= 0 && x < self.width && y >= 0 && y < self.height
    }

    /// 对应 `CellValid(nX, nY)`：越界时 C# 返回 `true`（注意这个方向）。
    pub fn cell_valid(&self, x: i32, y: i32) -> bool {
        if self.cell_match(x, y) {
            self.cells[self.index(x, y)].valid()
        } else {
            true
        }
    }

    /// 只读某格属性（**不受 `Valid` 影响**）：越界返回 `None`。
    ///
    /// `get_cell_info` 对「越界或非 Valid」一律返回 `CellArray[0]`，无法读到被门/墙
    /// 掩码置为 `LowWall` 的格子 ⇒ 门/墙通行判据需要这个直读口。
    pub fn cell_attribute(&self, x: i32, y: i32) -> Option<CellAttribute> {
        if self.cell_match(x, y) {
            Some(self.cells[self.index(x, y)].attribute)
        } else {
            None
        }
    }

    /// 对应 `Envirnoment.SetMapXyFlag(nX, nY, boFlag)`（`Envirnoment.cs:1362-1369`）。
    ///
    /// **照搬 oracle 语义**：C# 的 `GetCellInfo` 对「越界**或**非 `Valid`」都返回
    /// `success=false`，而 `SetMapXyFlag` 只在 `success` 时 `SetAttribute` ⇒ 一旦某格被
    /// 置成 `LowWall`，后续 `boFlag=true` 的调用**不会**把它恢复成 `Walk`（门/墙掩码
    /// 的已知 oracle 怪行为，本片照搬，见白名单 **B-15**）。
    ///
    /// 返回 `true` = 实际改了属性（格子当前 `Valid` 且在界内）。
    pub fn set_map_xy_flag(&mut self, x: i32, y: i32, walk: bool) -> bool {
        if self.cell_match(x, y) {
            let idx = self.index(x, y);
            if self.cells[idx].valid() {
                self.cells[idx].set_attribute(if walk {
                    CellAttribute::Walk
                } else {
                    CellAttribute::LowWall
                });
                return true;
            }
        }
        false
    }

    /// 列主序：`x * Height + y`（`Envirnoment.cs`）。
    #[inline]
    fn index(&self, x: i32, y: i32) -> usize {
        (x * self.height + y) as usize
    }

    /// 对应 `GetCellInfo(nX, nY, out bool success)`。
    ///
    /// 返回 `(cell, success)`；失败时按 C# 返回**第 0 格**（不是 None）。
    pub fn get_cell_info(&self, x: i32, y: i32) -> (&MapCellInfo, bool) {
        if self.cell_match(x, y) {
            let cell = &self.cells[self.index(x, y)];
            if cell.valid() {
                return (cell, true);
            }
        }
        (&self.cells[0], false)
    }

    /// 可变版本（`AddMapObject` / `MoveToMovingObject` 需要就地改格子）。
    pub fn get_cell_info_mut(&mut self, x: i32, y: i32) -> (&mut MapCellInfo, bool) {
        if self.cell_match(x, y) {
            let idx = self.index(x, y);
            if self.cells[idx].valid() {
                return (&mut self.cells[idx], true);
            }
        }
        (&mut self.cells[0], false)
    }

    /// 对应 `Envirnoment.AddMapObject`（`Envirnoment.cs:252`）。
    ///
    /// 返回 `true` 表示格子内已追加该对象；`cell_obj_id` 由调用方给出（C# 用 `ActorId`/事件 Id）。
    /// `is_first_add` 由调用方根据实体的 `add_to_mapped` 决定（C# 在这里置位并调用 `AddObject`）。
    pub fn add_map_object(
        &mut self,
        x: i32,
        y: i32,
        cell_type: CellType,
        cell_obj_id: i32,
        add_time: i64,
    ) -> bool {
        self.add_cell_object(x, y, cell_type, cell_obj_id, None, add_time)
    }

    /// `Envirnoment.DeleteFromMap(int nX, int nY, CellType cellType, int cellId, IActor mapObject)`
    /// （`src/M2Server/Maps/Envirnoment.cs:635-702`）的格子簿记半边。
    ///
    /// 逐字复刻 oracle 的筛选与循环：
    /// - 门：`GetCellInfo` 的 `success`（`CellMatch && Valid`）且格内 `ObjList` 非空；
    /// - 只删 **`CellObjId > 0 && CellType == cellType && CellObjId == cellId`** 的对象
    ///   （不是只看 ActorId——`CellType` 是筛选必要条件）；
    /// - 删后仍有对象 ⇒ `continue`（**不递增下标**，重扫前移到当前位的新元素）；空 ⇒ `Clear` + break；
    /// - 遇到 `CellObjId == 0` 的格对象时 oracle 的 `else` 支会把它删掉（`if (nIdx < Count) Remove(nIdx)`），
    ///   照抄该怪癖（不与 actor 删除分支混淆）。
    ///
    /// 返回 `true` = 删到了该 actor 对象（oracle `result == 1`）。
    pub fn delete_from_map(
        &mut self,
        x: i32,
        y: i32,
        cell_type: CellType,
        cell_obj_id: i32,
    ) -> bool {
        if !self.cell_match(x, y) {
            return false;
        }
        let (cell, cell_success) = self.get_cell_info_mut(x, y);
        if !cell_success || cell.count() == 0 {
            return false;
        }
        let mut removed = false;
        let mut n_idx = 0usize;
        loop {
            if cell.count() <= n_idx {
                break;
            }
            let obj = cell.obj_list[n_idx];
            if obj.cell_obj_id > 0 {
                if obj.cell_type == cell_type && obj.cell_obj_id == cell_obj_id {
                    cell.remove_at(n_idx);
                    removed = true;
                    if cell.count() > 0 {
                        continue;
                    }
                    cell.clear();
                    break;
                }
            } else {
                if n_idx < cell.count() {
                    cell.remove_at(n_idx);
                }
                if cell.count() > 0 {
                    continue;
                }
                cell.clear();
                break;
            }
            n_idx += 1;
        }
        removed
    }

    /// **P3-B5**：`Envirnoment.AddMapEvent`（`:220-246`）的格子面。
    ///
    /// 追加 `CellObject { CellType = Event, CellObjId = mapEvent.Id, ActorObject = false,
    /// AddTime = now }`。`MapEvent.Id` 是 `readonly int` 且赋值行被注释 ⇒ **恒 0**
    /// （BUG-REPLICA 1）。`Envir.AddMapEvent` 只在 `CellMatch && success && Valid` 时追加 ⇒
    /// 越界/墙格返回 `false`（事件仍进全局表，见 `World::cast_fire_wall_spell`）。
    pub fn add_event_cell(&mut self, x: i32, y: i32, add_time: i64) -> bool {
        if !self.cell_match(x, y) {
            return false;
        }
        let (cell, success) = self.get_cell_info_mut(x, y);
        if success && cell.valid() {
            cell.add(CellObject {
                cell_obj_id: 0,
                cell_type: CellType::Event,
                actor_object: false,
                add_time,
                item: None,
            });
            true
        } else {
            false
        }
    }

    /// **P3-B5**：`Envirnoment.GetEvent`（`:1344-1360`）的格子门——
    /// 该格 `ObjList` 里是否有 `CellType::Event` 对象（不看它是否在 `CellObjectMgr` 里）。
    #[must_use]
    pub fn has_event_cell(&self, x: i32, y: i32) -> bool {
        let (cell, success) = self.get_cell_info(x, y);
        success && cell.obj_list.iter().any(|o| o.cell_type == CellType::Event)
    }

    /// `Envirnoment.DeleteFromMap(nX, nY, CellType.Event, id=0, null)`（`:635-702`）的格子半边。
    ///
    /// **`MapEvent.Id == 0` 的 else 支（`:676-688`）**：当 `CellObjId <= 0` 时，oracle 不走
    /// 「按 type/id 匹配」的 `:654` 支，而是从**该格**按下标删除这个零号对象，删完若还有对象
    /// 就继续（`continue`），直到遇到正 id 对象（`nIdx++`）；清空时 `cellInfo.Clear()`。
    /// 不碰 `CellObjectMgr`（`:664-667` 的 `Remove` 只在 `CellObjId > 0` 支）⇒ key 0 折叠槽
    /// 关闭后不再替换，但地图格对象必须消失（否则 `Envir.GetEvent` 的格门仍开着）。
    ///
    /// 返回是否至少删掉一个对象。
    pub fn remove_event_cell(&mut self, x: i32, y: i32) -> bool {
        let (cell, success) = self.get_cell_info_mut(x, y);
        if !(success && cell.is_available()) {
            return false;
        }
        let mut removed = false;
        let mut idx = 0usize;
        while idx < cell.obj_list.len() {
            if cell.obj_list[idx].cell_obj_id <= 0 {
                cell.remove_at(idx);
                removed = true;
                if cell.count() > 0 {
                    // oracle `continue`：不 nIdx++，同一位置的新元素继续判。
                    continue;
                }
                cell.clear();
                break;
            }
            idx += 1;
        }
        removed
    }

    /// 地面物品落格（`CellType::Item`）——与 `add_map_object` 同一格子语义，额外记账
    /// [`FloorItemMeta`]（world 侧只读分片，owner §25.1 (A)）。
    pub fn add_floor_item(
        &mut self,
        x: i32,
        y: i32,
        obj_id: i32,
        meta: FloorItemMeta,
        add_time: i64,
    ) -> bool {
        self.add_cell_object(x, y, CellType::Item, obj_id, Some(meta), add_time)
    }

    /// **A24**：把**已成功拾取/删除**的地面物从格子对象表里摘掉——oracle
    /// `Envir.DeleteFromMap(nX, nY, CellType.Item, itemId, null)`（`Envirnoment.cs:635`）的
    /// 格子簿记半边。
    ///
    /// 键 = `FloorItemMeta.item_id`（与 `ground::GroundMap::delete_item` 同口径：
    /// `item_id != 0 && meta.item_id == item_id`）。只删 `CellType::Item` 且携带 `FloorItemMeta`
    /// 的对象；演员/事件/route 格对象一律不碰。返回是否真的删掉（`false` = 该格无此件 ⇒ 调用方留痕）。
    ///
    /// 红检：把 `position` 里的 `m.item_id == item_id` 比较删掉（见 `Item` 即删）⇒
    /// `remove_floor_item_matches_item_id_only` 的「只删键匹配的那一件 / 键不存在 ⇒ false」
    /// 断言红。
    pub fn remove_floor_item(&mut self, x: i32, y: i32, item_id: i32) -> bool {
        if item_id == 0 {
            return false;
        }
        let (cell, success) = self.get_cell_info_mut(x, y);
        if !success {
            return false;
        }
        if let Some(pos) = cell.obj_list.iter().position(|o| {
            o.cell_type == CellType::Item && o.item.is_some_and(|m| m.item_id == item_id)
        }) {
            cell.remove_at(pos);
            return true;
        }
        false
    }

    /// **卡 `openmir2-oracle-defect-drop`**：`Envirnoment.AddItemToMap` 的落格半边
    /// （`:88` 首行 `if (mapItem.ItemId == 0) return false;` + 格子合法性 + 记账）。
    ///
    /// `obj_id` 取 `item_id` —— oracle 落格时 `CellObject.CellObjId = mapItem.ItemId`
    /// （`:156-162`）。literal 臂由调用方传 `item_id = 0` ⇒ 首行即拒绝（字面复刻）；
    /// 默认臂传有效 `ItemId`（物品 = `UserItem.MakeIndex`，金币 = `World::alloc_map_item_id`）。
    pub fn add_item_to_map(
        &mut self,
        x: i32,
        y: i32,
        item_id: i32,
        meta: FloorItemMeta,
        add_time: i64,
    ) -> bool {
        if item_id == 0 {
            return false;
        }
        self.add_floor_item(x, y, item_id, meta, add_time)
    }

    /// `Envirnoment.GetItemEx(nX, nY, ref nCount)`（`:723`）→ `(nResult, nCount, ChFlag)`。
    ///
    /// `is_live` 供 `CellType::Play/Monster/Merchant` 的活体判定（oracle 的
    /// `ActorMgr.Get(id) != null && !baseObject.Death`）；调用方传「该 id 存在且未 Death」。
    /// 越界/非 `Valid` 格 ⇒ `ChFlag = false`（`GetCellInfo` 的 `cellSuccess=false` 支）。
    fn get_item_ex(&self, x: i32, y: i32, is_live: impl Fn(i32) -> bool) -> (i32, i32, bool) {
        if !self.cell_match(x, y) || self.cell_attribute(x, y) != Some(CellAttribute::Walk) {
            return (0, 0, false);
        }
        let cell = &self.cells[self.index(x, y)];
        let mut result = 0i32;
        let mut count = 0i32;
        let mut ch_flag = true;
        for o in &cell.obj_list {
            match o.cell_type {
                CellType::Item => {
                    result = o.cell_obj_id;
                    count += 1;
                }
                CellType::MapRoute => ch_flag = false,
                // oracle `baseObject != null && !baseObject.Death` ⇒ actor 占格视为「有物」。
                CellType::Play | CellType::Monster | CellType::Merchant
                    if is_live(o.cell_obj_id) =>
                {
                    ch_flag = false;
                }
                _ => {}
            }
        }
        (result, count, ch_flag)
    }

    /// `BaseObject.GetDropPosition(nOrgX, nOrgY, nRange, ref pX, ref pY)`（`BaseObject.cs:459-524`）：
    /// 螺旋扫格——第一个 `GetItemEx == 0 && ChFlag` 的格；否则落到「物品数最少（<8）」的格，
    /// 再否则原坐标。**纯格子扫描、零 RNG**。
    pub fn get_drop_position(
        &self,
        org_x: i32,
        org_y: i32,
        range: i32,
        is_live: impl Fn(i32) -> bool,
    ) -> (i32, i32) {
        let mut n24 = 999i32;
        let (mut n28, mut n2c) = (0i32, 0i32);
        for i in 0..range {
            for ii in -i..=i {
                for iii in -i..=i {
                    let px = org_x + iii + 1;
                    let py = org_y + ii + 1;
                    let (id, count, ch_flag) = self.get_item_ex(px, py, &is_live);
                    if id == 0 {
                        if ch_flag {
                            return (px, py);
                        }
                    } else if ch_flag && n24 > count {
                        n24 = count;
                        n28 = px;
                        n2c = py;
                    }
                }
            }
        }
        if n24 < 8 {
            (n28, n2c)
        } else {
            (org_x, org_y)
        }
    }

    /// 对应 `Envirnoment.AddMapRoute(nX, nY, mapRoute)`（`Envirnoment.cs:169-193`）：
    /// `CellMatch` 且在界内 `cell.Valid` 时，往该格 `ObjList` 追加
    /// `CellObject{CellType=MapRoute, CellObjId=route_id}`，并把 `route_id → hop` 记进本图表。
    ///
    /// 与 `add_map_object` 的差别：oracle 的 route `CellObject.ActorObject` 取**结构体默认 `false`**
    /// （`CellObject.cs` 的 `bool ActorObject` 零值）⇒ 这里不能沿用 `add_cell_object`（它硬置
    /// `actor_object = true`，会让 route 格被 `cell_free`/`move_object` 当活体读 `entities`）。
    ///
    /// **红检（变异牙）**：把 `if cell_success && cell.valid()` 支改成恒真（`if true`，即不查格子可否走）
    /// ⇒ 「墙格不落 route」的断言必红。
    pub fn add_map_route(&mut self, x: i32, y: i32, route_id: i32, hop: RouteHop) -> bool {
        // `if (!CellMatch(nX, nY)) return;` —— 注意 oracle 失败时**不**记 route 表。
        if !self.cell_match(x, y) {
            return false;
        }
        let added = {
            let (cell, cell_success) = self.get_cell_info_mut(x, y);
            if cell_success && cell.valid() {
                cell.add(CellObject {
                    cell_obj_id: route_id,
                    cell_type: CellType::MapRoute,
                    actor_object: false,
                    add_time: 0,
                    item: None,
                });
                true
            } else {
                false
            }
        };
        if added {
            // `M2Share.CellObjectMgr.Add(cellObject.CellObjId, mapRoute)`（在 Valid 支内）。
            if !self.routes.iter().any(|(id, _)| *id == route_id) {
                self.routes.push((route_id, hop));
            }
        }
        added
    }

    /// 读 `route_id` → 落地目标（`M2Share.CellObjectMgr.Get<MapRouteItem>` 的等价物）。
    #[must_use]
    pub fn route_hop(&self, route_id: i32) -> Option<&RouteHop> {
        self.routes
            .iter()
            .find_map(|(id, hop)| (*id == route_id).then_some(hop))
    }

    /// **静态装载**：批量灌入格子属性（`Envirnoment.LoadMapData` 的
    /// `CellArray[nW * Height + nH].Attribute`，`src/M2Server/Maps/Envirnoment.cs:903`/`943-951`）。
    ///
    /// `attrs` 的顺序 = `k = x * Height + y`（与 `.map` 文件序**同序**，也与本结构的列主序
    /// 索引同序 ⇒ 宿主可直接把 `mir2_envir::MapFile` 里同序的 `attribute()` 序列递进来）。
    ///
    /// **fail-closed**：`attrs.len() != W * H`（尺寸不匹配/错位）⇒ **一格都不改**并返回 0
    /// ——宁可整图保持 `Walk`，也不写出一张错位的地图（错位比全开更危险：它会让墙与坐标解耦，
    /// 而 parity 判据正是「格子可用性与 oracle 逐格一致」）。
    ///
    /// 只写 `Attribute`，**不碰** `ObjList`（oracle 的 `CellArray[i] = new MapCellInfo()` 也是
    /// 「属性全量重写 + 对象表重建」；本仓装载发生在任何实体落图之前 ⇒ 空表重建等价于不动。
    /// 见 `crates/envir/src/mapfile.rs` 模块头第 8 条）。
    ///
    /// 返回实际写入的格子数（= `W * H`）。
    pub fn set_cell_attributes(&mut self, attrs: &[CellAttribute]) -> usize {
        if attrs.len() != self.cells.len() {
            return 0;
        }
        for (cell, attr) in self.cells.iter_mut().zip(attrs.iter()) {
            cell.set_attribute(*attr);
        }
        attrs.len()
    }

    /// 属性直方图：`Walk` 格数（对照 `mir2_envir::MapFile::walk_count`）。
    #[must_use]
    pub fn walk_count(&self) -> usize {
        self.count_attribute(CellAttribute::Walk)
    }

    /// 属性直方图：`HighWall` 格数（对照 `mir2_envir::MapFile::high_count`）。
    #[must_use]
    pub fn high_wall_count(&self) -> usize {
        self.count_attribute(CellAttribute::HighWall)
    }

    /// 属性直方图：`LowWall` 格数（对照 `mir2_envir::MapFile::low_count`）。
    #[must_use]
    pub fn low_wall_count(&self) -> usize {
        self.count_attribute(CellAttribute::LowWall)
    }

    fn count_attribute(&self, attribute: CellAttribute) -> usize {
        self.cells
            .iter()
            .filter(|c| c.attribute == attribute)
            .count()
    }

    /// 宿主 `bins/game-svr` 把注册表 `MapFile.doors`/`door_status` 搬进来
    /// （`Envirnoment.cs:934-991` 加载即建 `DoorList`）。缺省空 ⇒
    /// [`MapGrid::arround_door_opened`] 恒 `true`（改动前行为逐字节不变）。幂等（重复调用覆盖）。
    pub fn set_doors(&mut self, doors: Vec<MapDoor>, status: Vec<DoorStatus>) {
        self.doors = doors;
        self.door_status = status;
    }

    /// 只读门表（`Envirnoment.DoorList`，`:48`/`:64`）。顺序 = `.map` 文件序。
    #[must_use]
    pub fn doors(&self) -> &[MapDoor] {
        &self.doors
    }

    /// 按 `MapDoor.status_id` 读门状态（C# 的 `MapDoor.Status.Opened/OpenTick`）；越界 ⇒ `None`。
    #[must_use]
    pub fn door_status(&self, status_id: usize) -> Option<DoorStatus> {
        self.door_status.get(status_id).copied()
    }

    /// `DoorStatus` 实例数（同组门共享后；oracle 的「不同 StatusRef 数」）。
    #[must_use]
    pub fn door_status_len(&self) -> usize {
        self.door_status.len()
    }

    /// `Envirnoment.GetDoor(nX, nY, ref door)`（`Envirnoment.cs:1241-1254`）：坐标**精确**匹配。
    #[must_use]
    pub fn get_door(&self, x: i32, y: i32) -> Option<MapDoor> {
        self.doors
            .iter()
            .find(|d| i32::from(d.x) == x && i32::from(d.y) == y)
            .copied()
    }

    /// `Envirnoment.ArroundDoorOpened(nX, nY)`（`Envirnoment.cs:1185-1203`）：**±1 Chebyshev 邻域**内
    /// 有门且该门 `!Status.Opened` ⇒ `false`（挡住 MapRoute 换图；`PlayObject.cs:1872`）。
    ///
    /// 逐行照 oracle 的 `for`：`|door.nX - nX| <= 1 && |door.nY - nY| <= 1` 命中即查该门
    /// `Status.Opened`，**未开即 `result = false; break`**。oracle 门恒未开（`CM_OPENDOOR` 结构性
    /// no-op，见 `tests/parity/m3/design-door-and-mapevent-20261016.md` §2.2）⇒ 与门相邻的 route 格
    /// **恒被挡**；无门表（合成场景）⇒ 恒 `true`。
    #[must_use]
    pub fn arround_door_opened(&self, x: i32, y: i32) -> bool {
        // oracle 的 `for` + `break`：存在「±1 邻域内且未开」的门 ⇒ `false`；否则 `true`。
        !self.doors.iter().any(|door| {
            (i32::from(door.x) - x).abs() <= 1
                && (i32::from(door.y) - y).abs() <= 1
                && !self
                    .door_status
                    .get(door.status_id)
                    .is_some_and(|s| s.opened)
        })
    }

    /// 某格 `ObjList` 是否含 `CellType::MapRoute`（`BaseObject.Walk` 的非玩家支读 `CurrX/CurrY` 格，
    /// `BaseObject.cs:1540-1541`）。`cellSuccess=false`（越界/非 `Valid`）⇒ 恒 `false`（oracle 不进 `for`）。
    #[must_use]
    pub fn has_map_route(&self, x: i32, y: i32) -> bool {
        let (cell, success) = self.get_cell_info(x, y);
        success
            && cell
                .obj_list
                .iter()
                .any(|o| o.cell_type == CellType::MapRoute)
    }

    fn add_cell_object(
        &mut self,
        x: i32,
        y: i32,
        cell_type: CellType,
        cell_obj_id: i32,
        item: Option<FloorItemMeta>,
        add_time: i64,
    ) -> bool {
        if !self.cell_match(x, y) {
            return false;
        }
        let (cell, success) = self.get_cell_info_mut(x, y);
        if success && cell.valid() {
            cell.add(CellObject {
                cell_obj_id,
                cell_type,
                actor_object: true,
                add_time,
                item,
            });
            return true;
        }
        false
    }

    /// 对应 `Envirnoment.MoveToMovingObject(nCx, nCy, cert, nX, nY, boFlag)` 的
    /// **格子簿记部分**（不含 `Walk` 回调与坐标更新，那在 `crate::world`）。
    ///
    /// **oracle 怪癖（`src/M2Server/Maps/Envirnoment.cs:383-424`，勿修）**：
    /// `moveObject` 是源格 `for` 循环里的**循环变量**，不是"被移动的 cert"。找到 cert 后
    /// `RemoveAt(i)`；若源格仍有对象，oracle `continue` 交给 `for` 的 `i++`，于是
    /// **跳过前移进 `i` 的那个元素**继续扫。循环结束时 `moveObject` 里留的是"最后一次赋值的
    /// 元素"（通常不是 cert，而是源格靠后的某个元素），目标格追加的就是它——于是同一
    /// `CellObjId` 可能同时出现在源格与目标格。只有 `moveObject.CellObjId == 0`
    /// （循环从未执行/最后读到的对象 id 为 0）才按 `cert` 初始化。
    ///
    /// 返回 `true` = 格子簿记完成（调用方再更新坐标）。
    pub fn move_object(&mut self, req: MoveRequest, is_blocking: impl Fn(i32) -> bool) -> bool {
        let MoveRequest {
            from_x,
            from_y,
            actor_id,
            cert_cell_type,
            to_x,
            to_y,
            ignore_block,
            add_time,
        } = req;
        if !self.cell_match(to_x, to_y) {
            return false;
        }
        let mut can_move = true;
        let cell_success;
        let cell_valid;
        {
            let (cell, success) = self.get_cell_info(to_x, to_y);
            cell_success = success;
            cell_valid = cell.valid();
            if !ignore_block && success {
                if cell.valid() && cell.is_available() {
                    for obj in &cell.obj_list {
                        if obj.actor_object && is_blocking(obj.cell_obj_id) {
                            // C# 此处对 CastleDoor 还有 HoldPlace 分支，随后一律 can_move=false; break
                            can_move = false;
                            break;
                        }
                    }
                } else {
                    can_move = true;
                }
            }
        }
        if !can_move || !cell_valid {
            return false;
        }
        // `CellObject moveObject = default;`。C# 的 `default(CellType)` 是 0（无枚举项）；
        // 本仓枚举没有 0 值，用 `Event` 占位——只有 `CellObjId == 0` 的初始化支会读
        // `cell_type`，而该支立即用 `cert_cell_type` 覆盖它，故占位值不可观测。
        let mut move_object = CellObject {
            cell_obj_id: 0,
            cell_type: CellType::Event,
            actor_object: false,
            add_time: 0,
            item: None,
        };
        // 源格循环：**逐字复刻** `Envirnoment.cs:387-401`（含 `i++` 跳过前移项）。
        {
            let (old, old_success) = self.get_cell_info_mut(from_x, from_y);
            if old_success && old.is_available() {
                let mut i = 0usize;
                while i < old.obj_list.len() {
                    move_object = old.obj_list[i];
                    if move_object.cell_obj_id == actor_id && move_object.actor_object {
                        old.remove_at(i);
                        if old.count() > 0 {
                            // C# `continue` → for 的 `i++`：跳过已前移到 `i` 的元素。
                            i += 1;
                            continue;
                        }
                        old.clear();
                        break;
                    }
                    i += 1;
                }
            }
        }
        // `if (cellSuccess)`：目标格不可用 ⇒ 源格已删（oracle 先删后判）。
        if !cell_success {
            return false;
        }
        let (cell, _) = self.get_cell_info_mut(to_x, to_y);
        if move_object.cell_obj_id == 0 {
            move_object.cell_type = cert_cell_type;
            move_object.cell_obj_id = actor_id;
            move_object.actor_object = matches!(
                cert_cell_type,
                CellType::Play | CellType::Monster | CellType::Merchant
            );
        }
        move_object.add_time = add_time;
        cell.add(move_object);
        true
    }

    /// 只读遍历辅助（AOI 扫描需要按 X 外/Y 内访问格子）。
    pub fn cell(&self, x: i32, y: i32) -> &MapCellInfo {
        self.get_cell_info(x, y).0
    }

    /// `Envirnoment.GetNextPosition`（`src/M2Server/Maps/Envirnoment.cs:1097-1158`）逐行移植。
    ///
    /// 返回 `Some((nx, ny))` 表示位置实际改变（oracle 返回值 = 坐标是否变化）；
    /// **按 oracle 的边界判断照抄**——含 `Down` 支用 `Width`（而不是 `Height`）这一处怪行为：
    /// ```text
    /// Up        sny > nFlag - 1
    /// Down      sny < Width  - nFlag
    /// Left      snx > nFlag - 1
    /// Right     snx < Width  - nFlag
    /// UpLeft    snx > nFlag - 1 && sny > nFlag - 1
    /// UpRight   snx > nFlag - 1 && sny < Height - nFlag
    /// DownLeft  snx < Width - nFlag && sny > nFlag - 1
    /// DownRight snx < Width - nFlag && sny < Height - nFlag
    /// ```
    #[must_use]
    pub fn get_next_position(&self, sx: i32, sy: i32, ndir: u8, n_flag: i32) -> Option<(i32, i32)> {
        let (mut snx, mut sny) = (sx, sy);
        match ndir {
            crate::magic::DIR_UP if sny > n_flag - 1 => sny -= n_flag,
            crate::magic::DIR_DOWN if sny < self.width - n_flag => sny += n_flag,
            crate::magic::DIR_LEFT if snx > n_flag - 1 => snx -= n_flag,
            crate::magic::DIR_RIGHT if snx < self.width - n_flag => snx += n_flag,
            crate::magic::DIR_UP_LEFT if snx > n_flag - 1 && sny > n_flag - 1 => {
                snx -= n_flag;
                sny -= n_flag;
            }
            crate::magic::DIR_UP_RIGHT if snx > n_flag - 1 && sny < self.height - n_flag => {
                snx += n_flag;
                sny -= n_flag;
            }
            crate::magic::DIR_DOWN_LEFT if snx < self.width - n_flag && sny > n_flag - 1 => {
                snx -= n_flag;
                sny += n_flag;
            }
            crate::magic::DIR_DOWN_RIGHT
                if snx < self.width - n_flag && sny < self.height - n_flag =>
            {
                snx += n_flag;
                sny += n_flag;
            }
            _ => {}
        }
        if snx == sx && sny == sy {
            None
        } else {
            Some((snx, sny))
        }
    }

    /// `Envirnoment.IsValidCell`（`src/M2Server/Maps/Envirnoment.cs:1422-1430`）逐行移植。
    ///
    /// oracle 原式：`GetCellInfo(...); if (cellSuccess && Attribute == LowWall) return false;
    /// return true;`。由于 `MapCellInfo.Valid` 恰是 `Attribute == Walk`，而 `GetCellInfo` 只在
    /// `Valid` 时 `success = true` ⇒ `success && LowWall` **恒假** ⇒ 本函数**恒返回 true**
    /// （越界/墙格都不拦）。这是 oracle 的既有怪行为，照搬（不"修正"）。
    #[must_use]
    pub fn is_valid_cell(&self, x: i32, y: i32) -> bool {
        let (cell, success) = self.get_cell_info(x, y);
        !(success && cell.attribute == CellAttribute::LowWall)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_major_indexing() {
        // 列主序：x*Height + y。取 2x3 地图，(1,0) 与 (0,1) 必须落在不同格。
        let mut g = MapGrid::new(2, 3);
        g.add_map_object(1, 0, CellType::Play, 7, 0);
        assert_eq!(g.cell(1, 0).count(), 1);
        assert_eq!(g.cell(0, 1).count(), 0);
        assert_eq!(g.cell(1, 1).count(), 0);
    }

    #[test]
    fn get_cell_info_returns_cell0_on_failure() {
        // 复刻 C#：越界/不可走时返回 CellArray[0]（这是"看起来像 bug 的行为"，必须一致）
        let mut g = MapGrid::new(4, 4);
        g.get_cell_info_mut(0, 0).0.add(CellObject {
            cell_obj_id: 999,
            cell_type: CellType::Play,
            actor_object: true,
            add_time: 0,
            item: None,
        });
        let (cell, success) = g.get_cell_info(99, 99);
        assert!(!success);
        assert_eq!(cell.count(), 1, "失败时应返回第 0 格（含其对象）");
        assert_eq!(cell.obj_list[0].cell_obj_id, 999);
    }

    #[test]
    fn get_next_position_matches_oracle_bounds_and_width_quirk() {
        // 图 10×4（Width=10, Height=4）。
        let g = MapGrid::new(10, 4);
        // 上/左/左上边界：坐标不变 ⇒ None。
        assert_eq!(g.get_next_position(0, 0, crate::magic::DIR_UP, 1), None);
        assert_eq!(g.get_next_position(0, 0, crate::magic::DIR_LEFT, 1), None);
        assert_eq!(
            g.get_next_position(0, 0, crate::magic::DIR_UP_LEFT, 1),
            None
        );
        assert_eq!(
            g.get_next_position(5, 0, crate::magic::DIR_DOWN, 1),
            Some((5, 1))
        );
        // oracle 怪行为：`Down` 的边界判断用 **Width**（10），不是 Height（4）⇒ y=3 仍可下走。
        assert_eq!(
            g.get_next_position(5, 3, crate::magic::DIR_DOWN, 1),
            Some((5, 4))
        );
        // Right 用 Width；9 是最后一列 ⇒ 不移动。
        assert_eq!(g.get_next_position(9, 0, crate::magic::DIR_RIGHT, 1), None);
        assert_eq!(
            g.get_next_position(8, 0, crate::magic::DIR_RIGHT, 1),
            Some((9, 0))
        );
        // UpRight 的 y 用 Height：y=3 是最后一行的边界 ⇒ 不能右上。
        assert_eq!(
            g.get_next_position(5, 3, crate::magic::DIR_UP_RIGHT, 1),
            None
        );
    }

    #[test]
    fn is_valid_cell_replicates_always_true_quirk() {
        // oracle `IsValidCell` = `!(success && Attribute == LowWall)`；而
        // `success = Valid = (Attribute == Walk)` ⇒ 合取恒假 ⇒ **恒 true**（越界/墙格都不拦）。
        let mut g = MapGrid::new(4, 4);
        g.get_cell_info_mut(1, 1)
            .0
            .set_attribute(CellAttribute::LowWall);
        assert!(g.is_valid_cell(1, 1), "LowWall 时 success=false ⇒ 仍 true");
        assert!(g.is_valid_cell(99, 99), "越界 ⇒ success=false ⇒ true");
        assert!(g.is_valid_cell(0, 0));
    }

    #[test]
    fn move_blocked_by_any_actor_in_target_cell() {
        let mut g = MapGrid::new(8, 8);
        g.add_map_object(2, 2, CellType::Play, 1, 0);
        g.add_map_object(3, 2, CellType::Play, 2, 0);
        let blocked = |_id: i32| true;
        let moved = g.move_object(
            MoveRequest {
                from_x: 2,
                from_y: 2,
                actor_id: 1,
                cert_cell_type: CellType::Play,
                to_x: 3,
                to_y: 2,
                ignore_block: false,
                add_time: 0,
            },
            blocked,
        );
        assert!(!moved, "目标格有活体 ⇒ 不可移动");
        assert_eq!(g.cell(2, 2).count(), 1);
        assert_eq!(g.cell(3, 2).count(), 1);
    }

    #[test]
    fn move_ignores_block_when_flag_set() {
        let mut g = MapGrid::new(8, 8);
        g.add_map_object(2, 2, CellType::Play, 1, 0);
        g.add_map_object(3, 2, CellType::Play, 2, 0);
        let blocked = |_id: i32| true;
        let moved = g.move_object(
            MoveRequest {
                from_x: 2,
                from_y: 2,
                actor_id: 1,
                cert_cell_type: CellType::Play,
                to_x: 3,
                to_y: 2,
                ignore_block: true,
                add_time: 0,
            },
            blocked,
        );
        assert!(moved, "boFlag=true 时跳过阻挡判定");
        assert_eq!(g.cell(3, 2).count(), 2);
    }

    // ==== `MoveToMovingObject` oracle 怪癖（`Envirnoment.cs:383-424`）构造级判据 ====
    //
    // 目标格追加的是源格 `for` 循环**最后一次赋值**的 CellObject（通常不是 cert），
    // 源格只删 cert；`Count > 0` 时 `continue` 走 `i++`，跳过前移进 `i` 的元素。

    fn seed(g: &mut MapGrid, x: i32, y: i32, ids: &[i32]) {
        for id in ids {
            g.add_map_object(x, y, CellType::Play, *id, 0);
        }
    }

    fn ids(g: &MapGrid, x: i32, y: i32) -> Vec<i32> {
        g.cell(x, y)
            .obj_list
            .iter()
            .map(|o| o.cell_obj_id)
            .collect()
    }

    fn req(
        from: (i32, i32),
        to: (i32, i32),
        actor_id: i32,
        cert_cell_type: CellType,
    ) -> MoveRequest {
        MoveRequest {
            from_x: from.0,
            from_y: from.1,
            actor_id,
            cert_cell_type,
            to_x: to.0,
            to_y: to.1,
            ignore_block: true,
            add_time: 7,
        }
    }

    #[test]
    fn mto_quirk_one_object_moves_cert() {
        let mut g = MapGrid::new(8, 8);
        seed(&mut g, 2, 2, &[1]);
        assert!(g.move_object(req((2, 2), (3, 2), 1, CellType::Play), |_| false));
        assert_eq!(ids(&g, 2, 2), Vec::<i32>::new(), "源格清空");
        assert_eq!(ids(&g, 3, 2), vec![1], "目标格 = cert 副本");
    }

    #[test]
    fn mto_quirk_two_objects_cert_last_is_equivalence_path() {
        let mut g = MapGrid::new(8, 8);
        seed(&mut g, 2, 2, &[1, 2]);
        assert!(g.move_object(req((2, 2), (3, 2), 2, CellType::Play), |_| false));
        assert_eq!(ids(&g, 2, 2), vec![1], "源格删 cert");
        assert_eq!(ids(&g, 3, 2), vec![2], "cert 在末 ⇒ 循环变量仍是 cert");
    }

    #[test]
    fn mto_quirk_three_objects_cert_first_duplicates_last() {
        let mut g = MapGrid::new(8, 8);
        seed(&mut g, 2, 2, &[1, 2, 3]);
        assert!(g.move_object(req((2, 2), (3, 2), 1, CellType::Play), |_| false));
        assert_eq!(ids(&g, 2, 2), vec![2, 3]);
        assert_eq!(
            ids(&g, 3, 2),
            vec![3],
            "跳过前移的 2，最终读到 3 ⇒ 3 同时在两格"
        );
    }

    #[test]
    fn mto_quirk_three_objects_cert_middle_keeps_cert() {
        let mut g = MapGrid::new(8, 8);
        seed(&mut g, 2, 2, &[1, 2, 3]);
        assert!(g.move_object(req((2, 2), (3, 2), 2, CellType::Play), |_| false));
        assert_eq!(ids(&g, 2, 2), vec![1, 3]);
        assert_eq!(ids(&g, 3, 2), vec![2], "i++ 后越界 ⇒ moveObject 仍为 cert");
    }

    #[test]
    fn mto_quirk_three_objects_cert_last_keeps_cert() {
        let mut g = MapGrid::new(8, 8);
        seed(&mut g, 2, 2, &[1, 2, 3]);
        assert!(g.move_object(req((2, 2), (3, 2), 3, CellType::Play), |_| false));
        assert_eq!(ids(&g, 2, 2), vec![1, 2]);
        assert_eq!(ids(&g, 3, 2), vec![3]);
    }

    #[test]
    fn mto_quirk_four_objects_cert_first_duplicates_last() {
        let mut g = MapGrid::new(8, 8);
        seed(&mut g, 2, 2, &[1, 2, 3, 4]);
        assert!(g.move_object(req((2, 2), (3, 2), 1, CellType::Play), |_| false));
        assert_eq!(ids(&g, 2, 2), vec![2, 3, 4]);
        assert_eq!(ids(&g, 3, 2), vec![4]);
    }

    #[test]
    fn mto_quirk_four_objects_cert_middle_duplicates_last() {
        let mut g = MapGrid::new(8, 8);
        seed(&mut g, 2, 2, &[1, 2, 3, 4]);
        assert!(g.move_object(req((2, 2), (3, 2), 2, CellType::Play), |_| false));
        assert_eq!(ids(&g, 2, 2), vec![1, 3, 4]);
        assert_eq!(ids(&g, 3, 2), vec![4], "跳过前移的 3，读到 4");
    }

    #[test]
    fn mto_quirk_four_objects_cert_last_keeps_cert() {
        let mut g = MapGrid::new(8, 8);
        seed(&mut g, 2, 2, &[1, 2, 3, 4]);
        assert!(g.move_object(req((2, 2), (3, 2), 4, CellType::Play), |_| false));
        assert_eq!(ids(&g, 2, 2), vec![1, 2, 3]);
        assert_eq!(ids(&g, 3, 2), vec![4]);
    }

    #[test]
    fn mto_quirk_copies_source_celltype_actor_and_refreshes_addtime() {
        let mut g = MapGrid::new(8, 8);
        for id in [1, 2, 3] {
            // 源格对象是怪（Monster）——非 0 的 moveObject 必须沿用源对象的 CellType，
            // 而不是旧的「恒 Play」。
            g.add_map_object(2, 2, CellType::Monster, id, 0);
        }
        assert!(g.move_object(req((2, 2), (3, 2), 1, CellType::Play), |_| false));
        let copied = g.cell(3, 2).obj_list[0];
        assert_eq!(copied.cell_obj_id, 3);
        assert_eq!(copied.cell_type, CellType::Monster, "沿用源对象 CellType");
        assert!(copied.actor_object, "沿用源对象 ActorObject");
        assert_eq!(copied.add_time, 7, "副本 AddTime 刷成 now");
        assert_eq!(
            g.cell(2, 2).obj_list[1].add_time,
            0,
            "源格里的同一对象不被改 AddTime（moveObject 是值拷贝）"
        );
    }

    #[test]
    fn mto_quirk_cell_success_false_removes_source_but_adds_nothing() {
        let mut g = MapGrid::new(8, 8);
        seed(&mut g, 2, 2, &[1]);
        g.get_cell_info_mut(3, 2)
            .0
            .set_attribute(CellAttribute::LowWall);
        assert!(!g.move_object(req((2, 2), (3, 2), 1, CellType::Play), |_| false));
        assert_eq!(
            ids(&g, 2, 2),
            Vec::<i32>::new(),
            "oracle 先删源格再判 cellSuccess"
        );
        assert_eq!(ids(&g, 3, 2), Vec::<i32>::new(), "目标格不变");
    }

    #[test]
    fn mto_quirk_old_success_false_initializes_from_cert() {
        let mut g = MapGrid::new(8, 8);
        assert!(g.move_object(req((-1, 2), (3, 2), 9, CellType::Monster), |_| false));
        assert_eq!(ids(&g, 3, 2), vec![9]);
        let o = g.cell(3, 2).obj_list[0];
        assert_eq!(
            o.cell_type,
            CellType::Monster,
            "CellObjId==0 ⇒ CellType=cert.CellType"
        );
        assert!(o.actor_object, "Monster ⇒ ActorObject=true");
        assert_eq!(o.add_time, 7, "AddTime 刷成 now");
    }

    #[test]
    fn mto_quirk_last_read_id_zero_initializes_from_cert() {
        let mut g = MapGrid::new(8, 8);
        seed(&mut g, 2, 2, &[1, 2]);
        assert!(
            g.add_event_cell(2, 2, 0),
            "事件 CellObjId=0（oracle MapEvent.Id 恒 0）"
        );
        // 源格 [1,2,0]；cert=1 ⇒ 删 1 后 continue 跳过 2，最后读到 id=0 的事件。
        assert!(g.move_object(req((2, 2), (3, 2), 1, CellType::Play), |_| false));
        assert_eq!(ids(&g, 2, 2), vec![2, 0]);
        assert_eq!(
            ids(&g, 3, 2),
            vec![1],
            "moveObject.CellObjId==0 ⇒ 按 cert 初始化"
        );
    }

    /// **L1 TransMap 世界侧落格**：`AddMapRoute` 的 `cell.valid` 门照抄——
    /// 墙格（`LowWall`）与越界格**不落** route，可走格落 `CellType::MapRoute` 且记进 route 表。
    ///
    /// 红检（变异牙）：去掉 `add_map_route` 的 `success && cell.valid()` 门 ⇒ 墙格/越界断言必红。
    #[test]
    fn add_map_route_requires_valid_in_bounds_cell() {
        let mut g = MapGrid::new(8, 8);
        g.set_map_xy_flag(1, 1, false); // → LowWall（不可走）
        let hop = RouteHop {
            dst_map_id: 0,
            dst_x: 7,
            dst_y: 9,
        };
        assert!(!g.add_map_route(1, 1, 7, hop), "墙格不落 route");
        assert!(!g.add_map_route(-1, 0, 8, hop), "越界不落 route");
        assert!(g.add_map_route(2, 2, 9, hop), "可走格落 route");
        assert_eq!(g.cell(2, 2).count(), 1);
        assert_eq!(g.cell(2, 2).obj_list[0].cell_type, CellType::MapRoute);
        assert_eq!(g.cell(2, 2).obj_list[0].cell_obj_id, 9);
        assert!(
            !g.cell(2, 2).obj_list[0].actor_object,
            "route CellObject 不是活体（oracle ActorObject 默认 false）"
        );
        assert_eq!(g.route_hop(9), Some(&hop));
        assert_eq!(g.route_hop(7), None, "被丢弃的 route 不入表");
    }

    /// `MapGrid::has_map_route` 只对**在界且 Valid** 的 route 格为 `true`。
    ///
    /// 红检（变异牙）：把 `success &&` 去掉（对越界/墙格也读 cell0）⇒ 越界断言必红。
    #[test]
    fn has_map_route_only_true_for_valid_route_cell() {
        let mut g = MapGrid::new(8, 8);
        let hop = RouteHop {
            dst_map_id: 0,
            dst_x: 1,
            dst_y: 1,
        };
        assert!(!g.has_map_route(2, 2), "空格无 route");
        assert!(g.add_map_route(2, 2, 9, hop));
        assert!(g.has_map_route(2, 2), "route 格命中");
        assert!(!g.has_map_route(3, 3), "普通格不命中");
        assert!(!g.has_map_route(99, 99), "越界不命中（oracle 不进 for）");
    }

    /// `arround_door_opened` ≡ oracle `ArroundDoorOpened`（`Envirnoment.cs:1185-1203`）：±1 Chebyshev 邻域内有**未开**门 ⇒
    /// `false`；门开 ⇒ `true`；距离 2 的门不影响。
    ///
    /// 红检（变异牙）：把 `<= 1` 改成 `< 1`（只判同格）⇒ `(5,4)` 门对 `(5,5)` 的断言必红；
    /// 把 `!s.opened` 判据反过来 ⇒ opened=true 的断言必红。
    #[test]
    fn arround_door_opened_chebyshev_one() {
        let mut g = MapGrid::new(8, 8);
        let door = |x, y| MapDoor {
            x,
            y,
            n08: 1,
            door_id: 0,
            status_id: 0,
        };
        // 未开门。
        g.set_doors(
            vec![door(5, 4), door(1, 1)],
            vec![
                DoorStatus {
                    opened: false,
                    open_tick: 0,
                },
                DoorStatus {
                    opened: false,
                    open_tick: 0,
                },
            ],
        );
        // (5,5) 与门 (5,4) Chebyshev 距离 1 ⇒ 未开 ⇒ 挡。
        assert!(!g.arround_door_opened(5, 5), "±1 内有未开门 ⇒ false");
        assert!(!g.arround_door_opened(5, 4), "同格门 ⇒ false");
        assert!(!g.arround_door_opened(4, 5), "对角 (±1,±1) ⇒ false");
        // (3,3) 与门 (5,4) 距离 (2,1) ⇒ 邻域外 ⇒ true（(1,1) 也不在邻域）。
        assert!(g.arround_door_opened(3, 3), "距离 2 的门不影响 ⇒ true");
        // 门开 ⇒ true。
        g.set_doors(
            vec![door(5, 4)],
            vec![DoorStatus {
                opened: true,
                open_tick: 0,
            }],
        );
        assert!(g.arround_door_opened(5, 5), "门开 ⇒ true");
    }

    /// `get_door`：坐标**精确**匹配（`Envirnoment.cs:1241-1254`）；无门 ⇒ `None`。
    #[test]
    fn get_door_exact_match() {
        let mut g = MapGrid::new(8, 8);
        let d = MapDoor {
            x: 3,
            y: 4,
            n08: 2,
            door_id: 0,
            status_id: 0,
        };
        g.set_doors(vec![d], vec![DoorStatus::default()]);
        assert_eq!(g.get_door(3, 4), Some(d));
        assert_eq!(g.get_door(3, 5), None, "邻格不命中");
        assert_eq!(g.get_door(4, 4), None);
    }

    /// **静态装载牙（本片 `openmir2-mapcell-attributes-loading`）**：`set_cell_attributes`
    /// 按 `k = x * Height + y` 逐格落属性、直方图与计数一致；长度不符 ⇒ **一格都不改**（fail-closed）。
    ///
    /// 红检（变异牙）：① 把 `attrs.len() != self.cells.len()` 的 fail-closed 门去掉（改成
    /// `zip` 截断）⇒ 长度不符的断言必红；② 把 `cell.set_attribute(*attr)` 删掉 ⇒ 直方图断言必红。
    #[test]
    fn set_cell_attributes_fills_in_column_major_order_and_is_fail_closed() {
        // 2 宽 × 3 高：k = x*Height + y ⇒ 序列 [W,H,L,W,H,L] 对应
        // (0,0)=Walk (0,1)=HighWall (0,2)=LowWall (1,0)=Walk (1,1)=HighWall (1,2)=LowWall。
        let mut g = MapGrid::new(2, 3);
        let attrs = [
            CellAttribute::Walk,
            CellAttribute::HighWall,
            CellAttribute::LowWall,
            CellAttribute::Walk,
            CellAttribute::HighWall,
            CellAttribute::LowWall,
        ];
        assert_eq!(g.set_cell_attributes(&attrs), 6, "写入 6 格");
        assert_eq!(g.cell_attribute(0, 0), Some(CellAttribute::Walk));
        assert_eq!(g.cell_attribute(0, 1), Some(CellAttribute::HighWall));
        assert_eq!(g.cell_attribute(0, 2), Some(CellAttribute::LowWall));
        assert_eq!(g.cell_attribute(1, 0), Some(CellAttribute::Walk));
        assert_eq!(g.cell_attribute(1, 1), Some(CellAttribute::HighWall));
        assert_eq!(g.cell_attribute(1, 2), Some(CellAttribute::LowWall));
        assert_eq!(
            (g.walk_count(), g.high_wall_count(), g.low_wall_count()),
            (2, 2, 2)
        );
        // 墙格 ⇒ `get_cell_info` 的 `ok` = false（oracle `Valid == Attribute == Walk`）。
        assert!(!g.get_cell_info(0, 1).1, "HighWall 格 ok=false");
        assert!(!g.get_cell_info(0, 2).1, "LowWall 格 ok=false");
        assert!(g.get_cell_info(0, 0).1, "Walk 格 ok=true");

        // fail-closed：长度不符 ⇒ 一格都不改（此时 2×3 应是全 Walk 的新图）。
        let mut g2 = MapGrid::new(2, 3);
        let short = [CellAttribute::LowWall; 5];
        assert_eq!(g2.set_cell_attributes(&short), 0, "长度不符 ⇒ 写入 0 格");
        assert_eq!(
            (g2.walk_count(), g2.high_wall_count(), g2.low_wall_count()),
            (6, 0, 0),
            "长度不符 ⇒ 整图保持 Walk（不去动任何格）"
        );
        let long = [CellAttribute::HighWall; 7];
        assert_eq!(g2.set_cell_attributes(&long), 0, "长度不符 ⇒ 写入 0 格");
        assert_eq!(
            (g2.walk_count(), g2.high_wall_count(), g2.low_wall_count()),
            (6, 0, 0)
        );
    }

    /// `set_doors` 空表 ⇒ `arround_door_opened` 恒 `true`（回归保护：改动前行为不变）。
    #[test]
    fn arround_door_opened_true_without_doors() {
        let g = MapGrid::new(8, 8);
        assert!(g.arround_door_opened(5, 5));
        assert!(g.arround_door_opened(0, 0));
    }

    /// **A24**：`remove_floor_item` 按 `FloorItemMeta.item_id` 删格——只删键匹配的那一件；
    /// 键不存在 / `item_id == 0` / 越界一律 `false` 且不动格子。
    ///
    /// 变异：`position` 里去掉 `m.item_id == item_id`（见 Item 即删）⇒
    /// 「键不存在 ⇒ false」与「失败调用不得动格子」两条断言红。
    #[test]
    fn remove_floor_item_matches_item_id_only() {
        let mut g = MapGrid::new(8, 8);
        let meta = |item_id: i32| FloorItemMeta {
            kind: FloorItemKind::Item,
            index: 1,
            count: 1,
            item_id,
            of_base_object: 0,
        };
        assert!(g.add_floor_item(3, 3, 1, meta(1), 0));
        assert!(g.add_floor_item(3, 3, 2, meta(2), 0));
        assert!(g.remove_floor_item(3, 3, 2), "键命中 ⇒ 删除");
        let left: Vec<i32> = g
            .cell(3, 3)
            .obj_list
            .iter()
            .filter(|o| o.cell_type == CellType::Item)
            .map(|o| o.item.map_or(0, |m| m.item_id))
            .collect();
        assert_eq!(left, vec![1], "只删键匹配的那一件");
        assert!(!g.remove_floor_item(3, 3, 2), "已删 ⇒ false");
        assert!(!g.remove_floor_item(3, 3, 999), "键不存在 ⇒ false");
        assert!(
            !g.remove_floor_item(3, 3, 0),
            "item_id == 0 ⇒ false（不得按 0 匹配）"
        );
        assert_eq!(g.cell(3, 3).obj_list.len(), 1, "失败调用不得动格子");
    }

    /// **卡 `openmir2-oracle-defect-drop-id-namespace`**：同格「金币堆 + 普通物品」并存时，
    /// 拾取侧的 `remove_floor_item` 只按 `item_id` 命中目标件——金币 id 在新号段
    /// （[`crate::world::MAP_ITEM_ID_BASE`] 起），物品 id 在 `MakeIndex` 段，两段结构不相交
    /// ⇒ 任何情况下都不会互相误命中。
    ///
    /// 牙：把 `position` 的 `m.item_id == item_id` 删掉（见 Item 即删）⇒
    /// 「删物品后金币仍在」的两条断言红。
    #[test]
    fn gold_and_item_share_cell_with_disjoint_ids_remove_hits_exact_target() {
        let mut g = MapGrid::new(8, 8);
        let gold = FloorItemMeta {
            kind: FloorItemKind::Gold,
            index: 0,
            count: 300,
            item_id: crate::world::MAP_ITEM_ID_BASE,
            of_base_object: 0,
        };
        let item = FloorItemMeta {
            kind: FloorItemKind::Item,
            index: 1,
            count: 1,
            item_id: 42,
            of_base_object: 0,
        };
        assert!(g.add_floor_item(5, 5, gold.item_id, gold, 0));
        assert!(g.add_floor_item(5, 5, item.item_id, item, 0));
        assert!(g.remove_floor_item(5, 5, 42), "按物品 id 命中");
        let left: Vec<i32> = g
            .cell(5, 5)
            .obj_list
            .iter()
            .filter(|o| o.cell_type == CellType::Item)
            .map(|o| o.item.map_or(0, |m| m.item_id))
            .collect();
        assert_eq!(
            left,
            vec![crate::world::MAP_ITEM_ID_BASE],
            "删物品只命中物品；金币堆仍在（id 在金币号段）"
        );
        assert!(!g.remove_floor_item(5, 5, 42), "物品已删 ⇒ false");
        assert!(
            g.remove_floor_item(5, 5, crate::world::MAP_ITEM_ID_BASE),
            "金币按自身 id 命中"
        );
        assert!(g.cell(5, 5).obj_list.is_empty(), "两件都删完 ⇒ 空格");
    }
}

#[cfg(test)]
mod delete_from_map_tests {
    use super::*;

    fn obj(id: i32, ty: CellType) -> CellObject {
        CellObject {
            cell_obj_id: id,
            cell_type: ty,
            actor_object: true,
            add_time: 1,
            item: None,
        }
    }

    /// `Envirnoment.DeleteFromMap`：按 `(CellType, CellObjId)` 精确过滤，删中间对象后保持其余顺序，
    /// 且同 id 不同 CellType 的对象不被误删。
    #[test]
    fn delete_from_map_matches_cell_type_and_id_and_preserves_other_entries() {
        let mut g = MapGrid::new(4, 4);
        g.add_map_object(2, 2, CellType::Monster, 7, 10);
        g.add_map_object(2, 2, CellType::Play, 7, 11);
        g.add_map_object(2, 2, CellType::Monster, 8, 12);
        assert!(g.delete_from_map(2, 2, CellType::Play, 7));
        let left: Vec<(CellType, i32, i64)> = g
            .cell(2, 2)
            .obj_list
            .iter()
            .map(|o| (o.cell_type, o.cell_obj_id, o.add_time))
            .collect();
        assert_eq!(
            left,
            vec![(CellType::Monster, 7, 10), (CellType::Monster, 8, 12)],
            "只删同 CellType+Id 的 Play/7；顺序不变"
        );
        assert!(!g.delete_from_map(2, 2, CellType::Play, 7), "再删 ⇒ false");
    }

    /// oracle `DeleteFromMap` 的 `CellObjId == 0` else 支会删掉零 id 对象并继续扫描；照抄该怪癖。
    #[test]
    fn delete_from_map_zero_id_else_branch_is_copied() {
        let mut g = MapGrid::new(4, 4);
        g.add_map_object(1, 1, CellType::Event, 0, 1);
        g.add_map_object(1, 1, CellType::Play, 5, 2);
        g.add_map_object(1, 1, CellType::Play, 6, 3);
        assert!(g.delete_from_map(1, 1, CellType::Play, 6));
        let ids: Vec<i32> = g
            .cell(1, 1)
            .obj_list
            .iter()
            .map(|o| o.cell_obj_id)
            .collect();
        assert_eq!(
            ids,
            vec![5],
            "零 id 对象在扫描中按 oracle else 支被移除；目标 6 删除"
        );
        let _ = obj(1, CellType::Play);
    }
}
