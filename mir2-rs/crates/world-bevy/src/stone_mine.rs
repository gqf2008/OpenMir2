//! **卡 `openmir2-mining`**：挖矿链的世界侧——`ET_MINE` 矿脉、`ET_PILESTONES` 脚下矿石堆、
//! `PileStones` / `MakeMine` 的纯逻辑与抽数。宿主攻击支（`handle_hit_cmd` 的镐分支、体力/
//! 攻击间隔、`=DIG` 帧、武器持久扣减、入包）不在本模块。
//!
//! # oracle 口径与裁定（2026-12-05，总监 opc-fb）
//!
//! - **字面 oracle 挖矿全死**：`AddToMapMineEvent`（`Envirnoment.cs:806-843`）的条件
//!   `cellSuccess && !cellInfo.Valid` 恒假——`GetCellInfo`（`:322-337`）只在 in-bounds 且
//!   `Valid` 时 `success=true` ⇒ `!Valid` 永不成立 ⇒ 恒返回 false。`StoneMineEvent` 对
//!   `ET_MINE=2` 走的正是该分支（`StoneMineEvent.cs:20-43`；55/56/57 才走 `AddMineToEvent`），
//!   `Maps.cs:439-443` 对每个 `!AddToMap` 的格 Remove(0)+Dispose ⇒ **0 个矿事件、0 次启动抽数**，
//!   `Envir.GetEvent(front)` 恒 null，挖矿永不出矿。
//! - **默认实现（意图读）**：按格独立 `ET_MINE`；放置判据取该方法的意图——目标格 `!Valid`
//!   且 3×3 内存在可走格（越界 `CellValid` 返回 true，`Envirnoment.cs:307-315`）；每放置格在
//!   ctor 里抽 2 次（`Random(200)+1` = `MineCount`、`Random(80)+1` = 复矿量，
//!   `StoneMineEvent.cs:39/42`）。D401（部署件 200×200）意图臂 = 3516 格 / 7032 抽——这是
//!   **意图臂基线，不是 oracle 实测**。
//! - **开关 `MIR2_MAP_EVENT_SLOT=oracle`**：字面臂——不建任何矿事件（启动零抽、重击镐只是
//!   重击）。两臂的玩家可见差异见卡面 `docs/issues/openmir2-mining.md`。
//! - `MapEvent.Id` 恒 0 导致的 `CellObjectMgr` 全局单槽缺陷不在本卡修（留给其它消费者/单独卡）。
//!
//! # 抽数次序（判据钉这个）
//!
//! 启动（逐放置格，`x` 外层 `y` 内层）：`Random(200)+1` → `Random(80)+1`。
//!
//! 每次重击（宿主先判 `CM_HEAVYHIT` / 武器 `Dura>0` / `Shape==19`，再调 [`World::pile_stones`]）：
//! 1. 前格有 `ET_MINE` 且 `MineCount>0` ⇒ `MineCount -= 1`（`PlayObject.Base.cs:1546`）；
//! 2. `R1 = Random(MakeMineHitRate)`（`:1547`）；非 0 ⇒ 到此为止（尾 `""`、不掉持久）；
//! 3. `R1==0` ⇒ 脚下方格建/刷新 `ET_PILESTONES`（无抽数；重复命中 `EventParam` 1→5）；
//! 4. `R2 = Random(MakeMineRate)`（`:1562`）；非 0 ⇒ 尾 `"1"` + 第 6 抽；
//! 5. `R2==0` 且图带 `MINE` ⇒ `MakeMine`：满包(>=46)先 return 零抽（`:2444`）；否则
//!    `R3=Random(StoneTypeRate)`（`:2448`）→ 分档命名 → `R4=Random(StoneGeneralDuraRate)+StoneMinDura`
//!    → `R5=Random(StoneAddDuraRate)==0` ⇒ `R6=Random(StoneAddDuraMax)`（`MakeMineRandomDrua`
//!    `:2428-2436`）；
//! 6. 最后 `Random(15)+5` → `DoDamageWeapon`（`:1574`）。
//!
//! `MineCount<=0` 时：距 `AddStoneMineTick` > 10 分钟 ⇒ `AddStoneMine()`（`MineCount = _addStoneCount`），
//! **该次命中零抽**（`:1580-1582`）。

use crate::magic::{
    DIR_DOWN, DIR_DOWN_LEFT, DIR_DOWN_RIGHT, DIR_LEFT, DIR_RIGHT, DIR_UP, DIR_UP_LEFT, DIR_UP_RIGHT,
};
use crate::World;

/// `StoneMineEvent`（`src/Modules/SystemModule/MagicEvent/Events/StoneMineEvent.cs`）的最小等价物。
///
/// **按格**（意图读）；`map_event_slot_oracle` 为字面臂时本表恒空。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoneMineEvent {
    pub map_id: usize,
    pub x: i32,
    pub y: i32,
    /// `MineCount`：初值 `Random(200)+1`（`StoneMineEvent.cs:39`），每次命中 `-1`
    /// （`PlayObject.Base.cs:1580-1582`），见底后由 `AddStoneMine()` 回填。
    pub mine_count: i32,
    /// `AddStoneMineTick`（`StoneMineEvent.cs:40/54`，`HUtil32.GetTickCount()`）。
    pub add_stone_mine_tick: i64,
    /// `_addStoneCount`：见底 10 分钟后 `AddStoneMine()` 回填的量（`StoneMineEvent.cs:42/51-55`）。
    pub add_stone_count: i32,
}

/// `PileStones`（`src/M2Server/Event/Events/PileStones.cs`）：脚下矿石堆事件，持续 5 分钟。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PileStoneEvent {
    pub map_id: usize,
    pub x: i32,
    pub y: i32,
    /// `EventParam`：ctor = 1（`PileStones.cs:10`，`EventParam` 置 1），`AddEventParam()` 封顶 5（`:13-19`）。
    pub event_param: i32,
    pub open_start_ms: i64,
    pub continue_ms: i64,
    pub run_start_ms: i64,
    pub run_tick_ms: i64,
    pub closed: bool,
}

/// `PileStones` / `MakeMine` 的配置（宿主从 `Server.conf` 灌入）。
///
/// 字段名对应 oracle `GameSvrConf` 的挖矿段（`GameSvrConf.cs:674-698`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoneMineConfig {
    /// `[Setup] MakeMineHitRate`（缺省 4；部署 2）。
    pub make_mine_hit_rate: i32,
    /// `[Setup] MakeMineRate`（缺省 12；部署 6）。
    pub make_mine_rate: i32,
    /// `[Setup] StoneTypeRate`（缺省/部署 120）。
    pub stone_type_rate: i32,
    /// `[Names] GoldStone`（缺省 `金矿`）。
    pub gold_stone: String,
    pub gold_stone_min: i32,
    pub gold_stone_max: i32,
    /// `[Names] SilverStone`（缺省 `银矿`）。
    pub silver_stone: String,
    pub silver_stone_min: i32,
    pub silver_stone_max: i32,
    /// `[Names] SteelStone`（缺省 `铁矿`）。
    pub steel_stone: String,
    pub steel_stone_min: i32,
    pub steel_stone_max: i32,
    /// `[Names] BlackStone`（缺省 `黑铁矿`；部署 `黑铁矿石`，与武器升级共用同一键）。
    pub black_stone: String,
    pub black_stone_min: i32,
    pub black_stone_max: i32,
    /// `[Names] CopperStone`（缺省 `铜矿`）。
    pub copper_stone: String,
    /// `[Setup] StoneMinDura`（缺省/部署 3000）。
    pub stone_min_dura: i32,
    /// `[Setup] StoneGeneralDuraRate`（缺省/部署 13000）。
    pub stone_general_dura_rate: i32,
    /// `[Setup] StoneAddDuraRate`（缺省/部署 20）。
    pub stone_add_dura_rate: i32,
    /// `[Setup] StoneAddDuraMax`（缺省/部署 10000）。
    pub stone_add_dura_max: i32,
}

impl Default for StoneMineConfig {
    /// `GameSvrConf.cs:1653-1668` 构造缺省（矿名 `GameSvrConf.cs:1306-1310`）。
    fn default() -> Self {
        StoneMineConfig {
            make_mine_hit_rate: 4,
            make_mine_rate: 12,
            stone_type_rate: 120,
            gold_stone: "金矿".to_string(),
            gold_stone_min: 1,
            gold_stone_max: 2,
            silver_stone: "银矿".to_string(),
            silver_stone_min: 3,
            silver_stone_max: 20,
            steel_stone: "铁矿".to_string(),
            steel_stone_min: 21,
            steel_stone_max: 45,
            black_stone: "黑铁矿".to_string(),
            black_stone_min: 46,
            black_stone_max: 56,
            copper_stone: "铜矿".to_string(),
            stone_min_dura: 3000,
            stone_general_dura_rate: 13000,
            stone_add_dura_rate: 20,
            stone_add_dura_max: 10000,
        }
    }
}

/// 事件槽模式（部署开关 `MIR2_MAP_EVENT_SLOT`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MapEventSlotMode {
    /// 默认：意图读（按格独立矿事件）。
    #[default]
    Intent,
    /// `oracle`：字面臂（放置恒失败 ⇒ 不建任何矿事件）。
    Oracle,
}

impl MapEventSlotMode {
    /// 部署开关的环境变量名。
    pub const ENV_KEY: &'static str = "MIR2_MAP_EVENT_SLOT";

    /// 环境变量取值 ⇒ 模式（纯函数）：**恰等于** `oracle` ⇒ [`Self::Oracle`]；
    /// 未设 / 空串 / 其它值 ⇒ [`Self::Intent`]（大小写敏感、不 trim）。
    #[must_use]
    pub fn from_env_value(value: Option<&str>) -> Self {
        if value == Some("oracle") {
            Self::Oracle
        } else {
            Self::Intent
        }
    }
}

/// `MakeMine` 的产物（宿主据此造 `BagItem`：`Index`/名/持久；`MakeIndex` 由宿主计数器消费）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoneDrop {
    /// `StdItem` 1-based Index（`CopyToUserItemFromName` 的 `i+1`：表内首个
    /// `OrdinalIgnoreCase` 命中）。
    pub index: u16,
    pub name: String,
    /// `MakeMineRandomDrua()` 的结果（`PlayObject.Base.cs:2428-2436`）。
    pub dura: u16,
}

/// 镐重击的世界侧结果。宿主攻击支（后续分片）按本结构落地帧/物品/持久/体力。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MineSwingOutcome {
    /// oracle `ClientHitXY` 的镐分支是否成立（`GetFrontPosition && !Envir.CanWalk(...,false)`；
    /// 武器的 `Shape==19` / `Dura>0` 由宿主在调用前判）。`false` ⇒ 宿主回落普通攻击。
    pub branch_taken: bool,
    /// `Envir.GetEvent(front)` 是否取到 `ET_MINE`（字面臂恒 `false`）。
    pub event_found: bool,
    /// `PileStones` 返回值（= `R1==0`）。`true` ⇒ 宿主发 `SendSocket("=DIG")`。
    pub hit: bool,
    /// `RM_HEAVYHIT` 尾标志（`s1C == "1"`，与 `hit` 同源；独立字段以钉字面）。
    pub dug: bool,
    /// `MakeMine` 的产物；`None` = 未过 `R2` / 满包 / 名字未命中 / 非 `MINE` 图。
    pub stone: Option<StoneDrop>,
    /// `DoDamageWeapon(Random(15)+5)` 的损值（只在 `R1` 过时抽）。
    pub weapon_damage: Option<u16>,
    /// oracle 字面臂的强转异常路径（`(PileStones)Envir.GetEvent(foot)` 拿到非 `PileStones`）。
    /// 意图臂按格事件下仅当脚下格本身是矿格（不可走，正常走不到）时为 `true`。
    pub aborted_foreign_event: bool,
}

/// `GetFrontPosition`（`src/M2Server/Actor/BaseObject.cs:977-1036`）的逐支镜像。
///
/// 边界不满足时保持原坐标（返回自身坐标）。
#[must_use]
pub fn front_position(dir: u8, x: i32, y: i32, width: i32, height: i32) -> (i32, i32) {
    match dir {
        DIR_UP if y > 0 => (x, y - 1),
        DIR_UP_RIGHT if x < width - 1 && y > 0 => (x + 1, y - 1),
        DIR_RIGHT if x < width - 1 => (x + 1, y),
        DIR_DOWN_RIGHT if x < width - 1 && y < height - 1 => (x + 1, y + 1),
        DIR_DOWN if y < height - 1 => (x, y + 1),
        DIR_DOWN_LEFT if x > 0 && y < height - 1 => (x - 1, y + 1),
        DIR_LEFT if x > 0 => (x - 1, y),
        DIR_UP_LEFT if x > 0 && y > 0 => (x - 1, y - 1),
        _ => (x, y),
    }
}

/// `MakeMine` 的分档命名（`PlayObject.Base.cs:2449-2523`）：金 → 银 → 铁 → 黑铁 → 其余铜。
fn stone_name_for_draw(cfg: &StoneMineConfig, n: i32) -> &str {
    if n >= cfg.gold_stone_min && n <= cfg.gold_stone_max {
        &cfg.gold_stone
    } else if n >= cfg.silver_stone_min && n <= cfg.silver_stone_max {
        &cfg.silver_stone
    } else if n >= cfg.steel_stone_min && n <= cfg.steel_stone_max {
        &cfg.steel_stone
    } else if n >= cfg.black_stone_min && n <= cfg.black_stone_max {
        &cfg.black_stone
    } else {
        &cfg.copper_stone
    }
}

impl World {
    /// 设某图 `Envir.Flag.Mine` / `boMINE2`（`MapInfo.txt` 的 `MINE`/`MINE2` 段；宿主逐图灌入，
    /// 幂等）。`MakeMine` 在命中时读它（`PlayObject.Base.cs:1564-1571`）。
    pub fn set_map_mine(&mut self, map_id: usize, mine: bool, mine2: bool) {
        if let Some(map) = self.maps.get_mut(map_id) {
            map.set_mine(mine, mine2);
        }
    }

    /// 灌入矿配置（宿主 `config.rs` 的 12 数值键 + 5 矿名；缺省 = C# 缺省）。
    pub fn set_mine_config(&mut self, cfg: StoneMineConfig) {
        self.mine_cfg = cfg;
    }

    /// 设事件槽模式（`MIR2_MAP_EVENT_SLOT`；默认 [`MapEventSlotMode::Intent`]）。
    pub fn set_map_event_slot_mode(&mut self, mode: MapEventSlotMode) {
        self.map_event_slot_oracle = mode == MapEventSlotMode::Oracle;
    }

    /// 当前是否为字面 oracle 臂。
    #[must_use]
    pub fn is_map_event_slot_oracle(&self) -> bool {
        self.map_event_slot_oracle
    }

    /// 启动建矿（oracle `Maps.MakeStoneMines`，`src/GameSrv/Maps/Maps.cs:426-448` 的意图读）。
    ///
    /// **次序硬约束**：必须在格子属性装载之后调用（放置读 `Valid`/`CellValid`）。扫描序 =
    /// `nW`(x) 外层、`nH`(y) 内层（`Maps.cs:434-443`）。
    ///
    /// **字面 oracle 臂**（[`MapEventSlotMode::Oracle`]）：不建任何矿事件（放置恒失败）。
    ///
    /// 返回放置格数。
    pub fn create_stone_mines(&mut self) -> usize {
        self.stone_mines.clear();
        if self.map_event_slot_oracle {
            return 0;
        }
        let mut placed = 0usize;
        let now = self.clock_ms;
        for map_id in 0..self.maps.len() {
            let (width, height, is_mine_map) = {
                let map = &self.maps[map_id];
                (map.width, map.height, map.is_mine() || map.is_mine2())
            };
            if !is_mine_map {
                continue;
            }
            for x in 0..width {
                for y in 0..height {
                    if !Self::mine_cell_placeable(&self.maps[map_id], x, y) {
                        continue;
                    }
                    // `StoneMineEvent.cs:39/42`：ctor 每放置格 2 抽（顺序固定）。
                    let mine_count = self.rng.random_below(200) + 1;
                    let add_stone_count = self.rng.random_below(80) + 1;
                    self.stone_mines.push(StoneMineEvent {
                        map_id,
                        x,
                        y,
                        mine_count,
                        add_stone_mine_tick: now,
                        add_stone_count,
                    });
                    placed += 1;
                }
            }
        }
        placed
    }

    /// `AddToMapMineEvent`（`Envirnoment.cs:806-843`）的**意图**判据：目标格 `!Valid`（不可走）
    /// 且 3×3（含自身）内存在可走格；`CellValid` 对越界返回 `true`（`:307-315`）⇒ 地图边缘
    /// 墙格也放置。
    fn mine_cell_placeable(map: &crate::map::MapGrid, x: i32, y: i32) -> bool {
        if map.cell_valid(x, y) {
            return false;
        }
        for xx in (x - 1)..=(x + 1) {
            for yy in (y - 1)..=(y + 1) {
                if map.cell_valid(xx, yy) {
                    return true;
                }
            }
        }
        false
    }

    /// 某格是否有 `ET_MINE`。
    #[must_use]
    pub fn stone_mine_at(&self, map_id: usize, x: i32, y: i32) -> Option<&StoneMineEvent> {
        self.stone_mines
            .iter()
            .find(|m| m.map_id == map_id && m.x == x && m.y == y)
    }

    /// 某格是否有未关闭的 `ET_PILESTONES`。
    #[must_use]
    pub fn pile_stone_at(&self, map_id: usize, x: i32, y: i32) -> Option<&PileStoneEvent> {
        self.pile_stones
            .iter()
            .find(|p| !p.closed && p.map_id == map_id && p.x == x && p.y == y)
    }

    /// `PlayObject.Base.cs:1537-1586` 的 `PileStones`（世界侧）。
    ///
    /// 宿主调用前必须已判：`wIdent == CM_HEAVYHIT`、武器非空 `Dura > 0`、`StdItem.Shape == 19`
    /// （`PlayObject.Attack.cs:887-892`）。本函数自判 `GetFrontPosition && !CanWalk(front,false)`；
    /// **朝向取实体当前 `ai.dir`**（oracle `GetFrontPosition()` 读的是 `Dir`，在 `AttackDir`
    /// 置 `Dir = nDir` **之前** ⇒ 宿主必须在同步本帧朝向前调用，见卡面「宿主攻击支」）。
    ///
    /// `bag_full` = 宿主会话 `ItemList.Count >= MaxBagItem(46)`（`PlayObject.Base.cs:2444`）；
    /// 只在 `R2==0` 之后被读。
    pub fn pile_stones(&mut self, actor_id: i32, bag_full: bool) -> MineSwingOutcome {
        let Some((x, y, dir, map_id)) = self
            .entities
            .get(actor_id)
            .map(|e| (e.x, e.y, e.ai.dir, e.map_id))
        else {
            return MineSwingOutcome::default();
        };
        let Some((width, height)) = self.maps.get(map_id).map(|m| (m.width, m.height)) else {
            return MineSwingOutcome::default();
        };
        let (fx, fy) = front_position(dir, x, y, width, height);
        // oracle `!Envir.CanWalk(n14, n18, false)`：墙/越界或被活体占据都算「前格不可走」。
        if Self::can_walk_at_impl(&self.entities, &self.sim, map_id, fx, fy, false) {
            return MineSwingOutcome::default();
        }
        let now = self.clock_ms;
        let mut out = MineSwingOutcome {
            branch_taken: true,
            ..MineSwingOutcome::default()
        };
        // 字面 oracle 臂：没有任何矿事件 ⇒ `Envir.GetEvent(front)` 恒 null。
        if self.map_event_slot_oracle {
            return out;
        }
        let Some(mi) = self
            .stone_mines
            .iter()
            .position(|m| m.map_id == map_id && m.x == fx && m.y == fy)
        else {
            return out;
        };
        out.event_found = true;
        if self.stone_mines[mi].mine_count > 0 {
            self.stone_mines[mi].mine_count -= 1;
            let hit_rate = self.mine_cfg.make_mine_hit_rate;
            let r1 = self.rng.random_below(hit_rate);
            if r1 != 0 {
                return out;
            }
            // 脚下事件（意图读 = 该格自己的事件）。矿格不可走，正常走不到——若走到，
            // oracle 的 `(PileStones)` 强转会异常：保留同一路径。
            if self
                .stone_mines
                .iter()
                .any(|m| m.map_id == map_id && m.x == x && m.y == y)
            {
                out.aborted_foreign_event = true;
                return out;
            }
            if let Some(pi) = self
                .pile_stones
                .iter()
                .position(|p| !p.closed && p.map_id == map_id && p.x == x && p.y == y)
            {
                if self.pile_stones[pi].event_param < 5 {
                    self.pile_stones[pi].event_param += 1;
                }
            } else if self
                .maps
                .get_mut(map_id)
                .is_some_and(|m| m.add_event_cell(x, y, now))
            {
                // **T-244**：oracle `new PileStones(...)` 的 `MapEvent` ctor（`MapEvent.cs:72-75`）
                // 走 `Envir.AddMapEvent` 在脚下格落 `CellType.Event / CellObjId=0`；只在格可走时
                // 落格成功（不可走格不建 ⇒ `GetEvent` 取不到）。
                self.pile_stones.push(PileStoneEvent {
                    map_id,
                    x,
                    y,
                    event_param: 1,
                    open_start_ms: now,
                    continue_ms: 5 * 60 * 1000,
                    run_start_ms: now,
                    run_tick_ms: 500,
                    closed: false,
                });
            }
            let make_mine_rate = self.mine_cfg.make_mine_rate;
            let r2 = self.rng.random_below(make_mine_rate);
            if r2 == 0 {
                let (is_mine, _is_mine2) = {
                    let map = &self.maps[map_id];
                    (map.is_mine(), map.is_mine2())
                };
                if is_mine {
                    out.stone = self.make_mine(bag_full);
                }
                // `Envir.Flag.boMINE2` ⇒ oracle 走 `MakeMine2()`；部署无 MINE2 图 ⇒ 不实现
                // （卡面登记；将来出现 MINE2 图需补）。
            }
            let dmg = self.rng.random_below(15) + 5;
            out.weapon_damage = Some(u16::try_from(dmg).unwrap_or_default());
            out.hit = true;
            out.dug = true;
            return out;
        }
        // `MineCount <= 0`：距 `AddStoneMineTick` 严格 > 10 分钟才回填（该次命中零抽）。
        let add_stone_mine_tick = self.stone_mines[mi].add_stone_mine_tick;
        if self.clock_ms - add_stone_mine_tick > 10 * 60 * 1000 {
            self.stone_mines[mi].mine_count = self.stone_mines[mi].add_stone_count;
            self.stone_mines[mi].add_stone_mine_tick = self.clock_ms;
        }
        out
    }

    /// `MakeMine`（`PlayObject.Base.cs:2441-2527`）：`R2==0` 且图带 `MINE` 时调用。
    ///
    /// 抽数次序与门：满包 `return`（零抽）→ `R3=Random(StoneTypeRate)` → 名字表内首个
    /// `OrdinalIgnoreCase` 命中（未命中 ⇒ 无后续抽数）→ `R4/R5(/R6)` 持久。
    fn make_mine(&mut self, bag_full: bool) -> Option<StoneDrop> {
        if bag_full {
            return None;
        }
        let cfg = self.mine_cfg.clone();
        let n = self.rng.random_below(cfg.stone_type_rate);
        let name = stone_name_for_draw(&cfg, n).to_string();
        let index = self
            .item_catalog
            .iter()
            .position(|it| it.name.eq_ignore_ascii_case(&name))? as u16
            + 1;
        let mut dura = self.rng.random_below(cfg.stone_general_dura_rate) + cfg.stone_min_dura;
        if self.rng.random_below(cfg.stone_add_dura_rate) == 0 {
            dura += self.rng.random_below(cfg.stone_add_dura_max);
        }
        Some(StoneDrop {
            index,
            name,
            dura: u16::try_from(dura).unwrap_or_default(),
        })
    }
}

/// `MapEvent.Run`（`src/Modules/SystemModule/MagicEvent/MapEvent.cs:96-98`）的到期判据：`now - OpenStart > ContinueTime`（严格 `>`）。
#[must_use]
pub fn pile_stone_expired(ev: &PileStoneEvent, now: i64) -> bool {
    now - ev.open_start_ms > ev.continue_ms
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::{EntitySpawn, ACTOR_RACE_PLAY};
    use mir2_shared::rng::RandomNumber;

    /// 5×5 全可走地图 + 0 号图 `MINE` 旗标。
    fn test_world() -> World {
        let mut w = World::new(5, 5);
        w.set_map_mine(0, true, false);
        w
    }

    fn block(w: &mut World, x: i32, y: i32) {
        assert!(w.maps[0].set_map_xy_flag(x, y, false), "置墙必须成功");
    }

    fn add_hero(w: &mut World, x: i32, y: i32, dir: u8) -> i32 {
        let mut e = EntitySpawn::new(0, "hero", x, y);
        e.race = ACTOR_RACE_PLAY;
        e.ai.dir = dir;
        e.hp = 100;
        e.max_hp = 100;
        w.add_entity(e)
    }

    fn catalog(names: &[&str]) -> Vec<mir2_data::StdItem> {
        names
            .iter()
            .map(|n| mir2_data::StdItem {
                name: (*n).to_string(),
                dura_max: 5000,
                ..mir2_data::StdItem::default()
            })
            .collect()
    }

    /// 在 `(x, y)` 放一个矿事件（绕过建矿，专测命中路径）。
    fn add_mine(w: &mut World, x: i32, y: i32, count: i32, add_count: i32) {
        w.stone_mines.push(StoneMineEvent {
            map_id: 0,
            x,
            y,
            mine_count: count,
            add_stone_mine_tick: 0,
            add_stone_count: add_count,
        });
    }

    /// 找一个满足谓词的种子（确定性判据用）。
    fn seed_where(mut pred: impl FnMut(&mut RandomNumber) -> bool) -> i32 {
        for seed in 1..10_000 {
            let mut r = RandomNumber::with_seed(seed);
            if pred(&mut r) {
                return seed;
            }
        }
        panic!("10000 个种子里没有满足谓词的（谓词写错了？）");
    }

    /// **意图臂建矿**：放置判据（`!Valid` + 3×3 有可走格、越界可走）、扫描序与每格 2 抽。
    ///
    /// 牙：把 `mine_cell_placeable` 的「越界 CellValid=true」改成 false ⇒ (0,0) 不再放置 ⇒ 红；
    /// 把 3×3 邻格检查删掉 ⇒ 3×3 中心 (2,2) 也会放置 ⇒ 红；把两抽对调 ⇒ 抽数点位/值断言红。
    #[test]
    fn placement_predicate_scan_order_and_two_draws_per_placed_cell() {
        let mut w = test_world();
        // 3×3 实心墙 (1..=3, 1..=3)：中心 (2,2) 无任何可走邻格 ⇒ 不放置；环 8 格放置。
        for x in 1..=3 {
            for y in 1..=3 {
                block(&mut w, x, y);
            }
        }
        // 角 (0,0)：墙格，邻格里越界算可走 ⇒ 放置。
        block(&mut w, 0, 0);
        w.rng = RandomNumber::with_seed(7);
        let before = w.rng.draws();
        let placed = w.create_stone_mines();
        assert_eq!(placed, 9, "环 8 格 + 角 (0,0) = 9；中心 (2,2) 不算");
        assert_eq!(
            w.rng.draws() - before,
            18,
            "每放置格 2 抽（先 MineCount 后复矿量）"
        );
        assert!(w.stone_mine_at(0, 2, 2).is_none(), "封闭中心不得放置");
        assert!(
            w.stone_mine_at(0, 0, 0).is_some(),
            "越界邻格算可走 ⇒ 角墙格放置"
        );
        // 抽数点位：首格 = 扫描序第一个放置格 (0,0)。用同种子重放核对。
        let mut replay = RandomNumber::with_seed(7);
        let expect_count = replay.random_below(200) + 1;
        let expect_add = replay.random_below(80) + 1;
        let first = w.stone_mine_at(0, 0, 0).unwrap();
        assert_eq!(first.mine_count, expect_count, "MineCount = 第 1 抽 + 1");
        assert_eq!(first.add_stone_count, expect_add, "复矿量 = 第 2 抽 + 1");
    }

    /// **字面 oracle 臂**：放置恒失败 ⇒ 0 矿 / 0 抽 / 重击镐只是重击（不出矿）。
    ///
    /// 牙：删掉 `create_stone_mines` 的 `if self.map_event_slot_oracle { return 0 }` ⇒ 建出矿 ⇒ 红；
    /// 删掉 `pile_stones` 的字面臂早退 ⇒ `event_found` 变 true ⇒ 红。
    #[test]
    fn oracle_arm_creates_no_mines_and_draws_nothing() {
        let mut w = test_world();
        block(&mut w, 1, 2);
        w.set_map_event_slot_mode(MapEventSlotMode::Oracle);
        w.rng = RandomNumber::with_seed(11);
        let before = w.rng.draws();
        assert_eq!(w.create_stone_mines(), 0);
        assert_eq!(w.rng.draws() - before, 0, "字面臂启动零抽");
        let hero = add_hero(&mut w, 2, 2, DIR_LEFT);
        let out = w.pile_stones(hero, false);
        assert!(
            out.branch_taken,
            "前格不可走 ⇒ 镐分支成立（宿主随后回 RM_HEAVYHIT 尾空）"
        );
        assert!(
            !out.event_found && !out.hit && !out.dug,
            "无矿事件 ⇒ 无命中/无尾标"
        );
        assert!(out.stone.is_none() && out.weapon_damage.is_none());
        assert_eq!(w.rng.draws() - before, 0, "命中路径不得抽任何数");
    }

    /// `R1` 未命中：`MineCount` 已扣、只抽 1 次、无 pile、无掉持久。
    ///
    /// 牙：把 `MineCount -= 1` 挪到 `R1` 之后（或删掉）⇒ 扣减断言红；删掉 `R1 != 0` 早退 ⇒ 抽数变多 ⇒ 红。
    #[test]
    fn r1_miss_decrements_count_and_consumes_one_draw() {
        let seed = seed_where(|r| r.random_below(2) != 0);
        let mut w = test_world();
        block(&mut w, 1, 2);
        add_mine(&mut w, 1, 2, 50, 10);
        w.mine_cfg.make_mine_hit_rate = 2;
        w.rng = RandomNumber::with_seed(seed);
        let hero = add_hero(&mut w, 2, 2, DIR_LEFT);
        let before = w.rng.draws();
        let out = w.pile_stones(hero, false);
        assert!(out.branch_taken && out.event_found);
        assert!(!out.hit && !out.dug);
        assert!(out.stone.is_none() && out.weapon_damage.is_none());
        assert_eq!(
            w.stone_mine_at(0, 1, 2).unwrap().mine_count,
            49,
            "命中判定前已扣 1"
        );
        assert_eq!(w.rng.draws() - before, 1, "只有 R1 一抽");
        assert!(w.pile_stone_at(0, 2, 2).is_none(), "未命中不建 pile");
    }

    /// `R1` 命中、`R2` 未命中：建 pile（EventParam=1）、尾标 `1`、抽 R1+R2+damage 共 3 次。
    ///
    /// 牙：`s1C`（`dug`）改成只在 `R2==0` 时置位 ⇒ 红；把 `Random(15)+5` 挪到 R2 前 ⇒ 抽数序断言红。
    #[test]
    fn r1_hit_r2_miss_creates_pile_and_consumes_three_draws() {
        let seed = seed_where(|r| r.random_below(1) == 0 && r.random_below(2) != 0);
        let mut w = test_world();
        block(&mut w, 1, 2);
        add_mine(&mut w, 1, 2, 50, 10);
        w.mine_cfg.make_mine_hit_rate = 1;
        w.mine_cfg.make_mine_rate = 2;
        w.rng = RandomNumber::with_seed(seed);
        let hero = add_hero(&mut w, 2, 2, DIR_LEFT);
        let before = w.rng.draws();
        let out = w.pile_stones(hero, false);
        assert!(out.hit && out.dug, "R1 过 ⇒ PileStones true 且尾标 1");
        let pile = w.pile_stone_at(0, 2, 2).expect("脚下必须建 pile");
        assert_eq!(pile.event_param, 1, "ctor = 1");
        let dmg = out.weapon_damage.expect("R1 过必抽损值");
        assert!((5..=19).contains(&dmg));
        assert_eq!(w.rng.draws() - before, 3, "R1 + R2 + damage");
        assert!(out.stone.is_none(), "R2 未命中无矿");
    }

    /// 意图读下「R1 命中但脚下已有 pile」= `EventParam` 1→5 递增（**不是** oracle 的强转异常）。
    ///
    /// 牙：删掉 `event_param += 1`（或上限判断写反）⇒ 红。
    #[test]
    fn repeated_hits_increment_event_param_up_to_five() {
        let mut w = test_world();
        block(&mut w, 1, 2);
        add_mine(&mut w, 1, 2, 100, 10);
        w.mine_cfg.make_mine_hit_rate = 1;
        w.mine_cfg.make_mine_rate = 999;
        w.rng = RandomNumber::with_seed(13);
        let hero = add_hero(&mut w, 2, 2, DIR_LEFT);
        for expected in 1..=6 {
            let _ = w.pile_stones(hero, false);
            let param = w.pile_stone_at(0, 2, 2).unwrap().event_param;
            assert_eq!(
                param,
                expected.min(5),
                "第 {expected} 次命中后 EventParam 封顶 5"
            );
        }
        assert_eq!(
            w.stone_mine_at(0, 1, 2).unwrap().mine_count,
            94,
            "6 次各扣 1"
        );
    }

    /// `R2` 命中且图带 `MINE`：分档命名 + `MakeMineRandomDrua` 抽数（逐抽重放核对）。
    ///
    /// 牙：把分档顺序改成「铜在前」⇒ 名断言红；把 `+StoneMinDura` 丢掉 ⇒ 持久断言红；
    /// 把 `R5==0` 的追加抽删掉 ⇒ 抽数断言在 `R5==0` 的种子上红。
    #[test]
    fn make_mine_draws_name_and_dura_in_order() {
        let seed = seed_where(|r| r.random_below(1) == 0 && r.random_below(1) == 0);
        let mut w = test_world();
        block(&mut w, 1, 2);
        add_mine(&mut w, 1, 2, 50, 10);
        w.mine_cfg.make_mine_hit_rate = 1;
        w.mine_cfg.make_mine_rate = 1;
        w.set_item_catalog(catalog(&["金矿", "银矿", "铁矿", "黑铁矿", "铜矿"]));
        w.rng = RandomNumber::with_seed(seed);
        let hero = add_hero(&mut w, 2, 2, DIR_LEFT);
        let before = w.rng.draws();
        let out = w.pile_stones(hero, false);
        let drop = out.stone.expect("R1/R2 都过且有 MINE 旗标 ⇒ 必须出矿");
        // 逐抽重放：R1(1)、R2(1)、R3(type)、R4(dura)、R5(add-roll)[、R6]、damage(15)。
        let mut e = RandomNumber::with_seed(seed);
        let _ = e.random_below(1);
        let _ = e.random_below(1);
        let r3 = e.random_below(120);
        let expect_name = stone_name_for_draw(&w.mine_cfg, r3);
        let mut expect_dura = e.random_below(13000) + 3000;
        let add_roll_zero = e.random_below(20) == 0;
        if add_roll_zero {
            expect_dura += e.random_below(10000);
        }
        let expect_dmg = e.random_below(15) + 5;
        assert_eq!(drop.name, expect_name);
        assert_eq!(drop.dura, u16::try_from(expect_dura).unwrap());
        assert_eq!(out.weapon_damage, Some(u16::try_from(expect_dmg).unwrap()));
        let expected_index = ["金矿", "银矿", "铁矿", "黑铁矿", "铜矿"]
            .iter()
            .position(|n| *n == expect_name)
            .unwrap() as u16
            + 1;
        assert_eq!(drop.index, expected_index, "Index = 表内首个命中 + 1");
        let expect_total = if add_roll_zero { 7 } else { 6 };
        assert_eq!(
            w.rng.draws() - before,
            expect_total,
            "抽数次序（R6 视 R5 而定）"
        );
    }

    /// 满包：`ItemList.Count >= MaxBagItem` ⇒ `MakeMine` 零抽（R3 起全不抽）。
    ///
    /// 牙：把 `bag_full` 门挪到 R3 之后 ⇒ 抽数变多 ⇒ 红。
    #[test]
    fn bag_full_skips_make_mine_draws() {
        let seed = seed_where(|r| r.random_below(1) == 0 && r.random_below(1) == 0);
        let mut w = test_world();
        block(&mut w, 1, 2);
        add_mine(&mut w, 1, 2, 50, 10);
        w.mine_cfg.make_mine_hit_rate = 1;
        w.mine_cfg.make_mine_rate = 1;
        w.set_item_catalog(catalog(&["金矿", "银矿", "铁矿", "黑铁矿", "铜矿"]));
        w.rng = RandomNumber::with_seed(seed);
        let hero = add_hero(&mut w, 2, 2, DIR_LEFT);
        let before = w.rng.draws();
        let out = w.pile_stones(hero, true);
        assert!(out.stone.is_none(), "满包不出矿");
        assert!(out.hit && out.dug, "命中与尾标不受满包影响");
        assert_eq!(w.rng.draws() - before, 3, "R1 + R2 + damage（R3 起不抽）");
    }

    /// 名字未命中：只抽 R3，不抽 R4/R5/R6（`CopyToUserItemFromName` 返回 false）。
    ///
    /// 牙：把名字查找挪到持久抽数之后 ⇒ 抽数红。
    #[test]
    fn name_miss_skips_dura_draws() {
        let seed = seed_where(|r| r.random_below(1) == 0 && r.random_below(1) == 0);
        let mut w = test_world();
        block(&mut w, 1, 2);
        add_mine(&mut w, 1, 2, 50, 10);
        w.mine_cfg.make_mine_hit_rate = 1;
        w.mine_cfg.make_mine_rate = 1;
        w.set_item_catalog(Vec::new()); // 空目录 ⇒ 名必未命中
        w.rng = RandomNumber::with_seed(seed);
        let hero = add_hero(&mut w, 2, 2, DIR_LEFT);
        let before = w.rng.draws();
        let out = w.pile_stones(hero, false);
        assert!(out.stone.is_none());
        assert_eq!(w.rng.draws() - before, 4, "R1 + R2 + R3 + damage");
    }

    /// 见底 10 分钟回填：回填当次零抽；回填后下一次命中才恢复 R1 抽数。
    ///
    /// 牙：把 `> 10*60*1000` 改成 `>=` 或删掉门 ⇒ 断言红；回填时顺手抽 R1 ⇒ 零抽断言红。
    #[test]
    fn depleted_mine_recharges_after_ten_minutes_without_draws() {
        let seed = seed_where(|r| {
            let _ = r.random_below(1);
            r.random_below(2) != 0
        });
        let mut w = test_world();
        block(&mut w, 1, 2);
        add_mine(&mut w, 1, 2, 0, 30);
        w.mine_cfg.make_mine_hit_rate = 1;
        w.mine_cfg.make_mine_rate = 2;
        w.clock_ms = 0;
        w.rng = RandomNumber::with_seed(seed);
        let hero = add_hero(&mut w, 2, 2, DIR_LEFT);
        let before = w.rng.draws();
        // 0 分钟：不回填、零抽、仍 0。
        let out = w.pile_stones(hero, false);
        assert!(
            out.event_found && !out.hit,
            "见底分支仍算 GetEvent 命中，但无 PileStones 命中"
        );
        assert_eq!(w.stone_mine_at(0, 1, 2).unwrap().mine_count, 0);
        assert_eq!(w.rng.draws() - before, 0, "见底且未到 10 分钟：零抽");
        // 10 分钟 + 1ms：回填（当次零抽）。
        w.clock_ms = 10 * 60 * 1000 + 1;
        let out = w.pile_stones(hero, false);
        assert!(!out.hit);
        assert_eq!(
            w.stone_mine_at(0, 1, 2).unwrap().mine_count,
            30,
            "回填 _addStoneCount"
        );
        assert_eq!(w.rng.draws() - before, 0, "回填当次零抽");
        // 下一次：正常扣 1 并抽 R1+R2+damage（R2 选过非 0）。
        let out = w.pile_stones(hero, false);
        assert!(out.hit);
        assert_eq!(w.stone_mine_at(0, 1, 2).unwrap().mine_count, 29);
        assert_eq!(w.rng.draws() - before, 3);
    }

    /// 石种分档边界（`PlayObject.Base.cs:2449-2523`）。
    ///
    /// 牙：把任一 `<=` 改成 `<`/把顺序改掉 ⇒ 边界断言红。
    #[test]
    fn stone_bands_follow_oracle_ranges() {
        let cfg = StoneMineConfig::default();
        assert_eq!(stone_name_for_draw(&cfg, 0), "铜矿", "0 不在任何区间 ⇒ 铜");
        assert_eq!(stone_name_for_draw(&cfg, 1), "金矿");
        assert_eq!(stone_name_for_draw(&cfg, 2), "金矿");
        assert_eq!(stone_name_for_draw(&cfg, 3), "银矿");
        assert_eq!(stone_name_for_draw(&cfg, 20), "银矿");
        assert_eq!(stone_name_for_draw(&cfg, 21), "铁矿");
        assert_eq!(stone_name_for_draw(&cfg, 45), "铁矿");
        assert_eq!(stone_name_for_draw(&cfg, 46), "黑铁矿");
        assert_eq!(stone_name_for_draw(&cfg, 56), "黑铁矿");
        assert_eq!(stone_name_for_draw(&cfg, 57), "铜矿");
        assert_eq!(stone_name_for_draw(&cfg, 119), "铜矿");
    }

    /// `GetFrontPosition` 边界（`BaseObject.cs:977-1036`）：贴边不越界，回自身坐标。
    #[test]
    fn front_position_matches_engine_border_clamp() {
        assert_eq!(front_position(DIR_UP, 0, 0, 5, 5), (0, 0), "上边界保持");
        assert_eq!(front_position(DIR_LEFT, 0, 2, 5, 5), (0, 2), "左边界保持");
        assert_eq!(front_position(DIR_RIGHT, 4, 2, 5, 5), (4, 2), "右边界保持");
        assert_eq!(front_position(DIR_DOWN, 2, 4, 5, 5), (2, 4), "下边界保持");
        assert_eq!(
            front_position(DIR_UP_RIGHT, 4, 0, 5, 5),
            (4, 0),
            "右上角保持"
        );
        assert_eq!(
            front_position(DIR_DOWN_LEFT, 0, 4, 5, 5),
            (0, 4),
            "左下角保持"
        );
        assert_eq!(front_position(DIR_RIGHT, 2, 2, 5, 5), (3, 2));
    }

    /// 前格可走 ⇒ 镐分支不成立（宿主回落普通攻击），零抽。
    #[test]
    fn walkable_front_takes_no_mining_branch() {
        let mut w = test_world();
        add_mine(&mut w, 1, 2, 50, 10);
        w.rng = RandomNumber::with_seed(19);
        let hero = add_hero(&mut w, 2, 2, DIR_LEFT);
        let before = w.rng.draws();
        let out = w.pile_stones(hero, false);
        assert!(!out.branch_taken, "前格可走 ⇒ 不进入镐分支");
        assert!(!out.event_found);
        assert_eq!(w.rng.draws() - before, 0);
    }

    /// `MIR2_MAP_EVENT_SLOT` 取值映射（纯函数）。
    #[test]
    fn slot_mode_env_value_mapping() {
        assert_eq!(
            MapEventSlotMode::from_env_value(None),
            MapEventSlotMode::Intent
        );
        assert_eq!(
            MapEventSlotMode::from_env_value(Some("")),
            MapEventSlotMode::Intent
        );
        assert_eq!(
            MapEventSlotMode::from_env_value(Some("oracle")),
            MapEventSlotMode::Oracle
        );
        assert_eq!(
            MapEventSlotMode::from_env_value(Some("Oracle")),
            MapEventSlotMode::Intent,
            "大小写敏感（恰等于 oracle）"
        );
    }

    /// 5 分钟到期判据（`MapEvent.Run`：`now - OpenStart > ContinueTime`）。
    #[test]
    fn pile_expiry_is_strictly_greater_than_five_minutes() {
        let ev = PileStoneEvent {
            map_id: 0,
            x: 1,
            y: 1,
            event_param: 1,
            open_start_ms: 0,
            continue_ms: 5 * 60 * 1000,
            run_start_ms: 0,
            run_tick_ms: 500,
            closed: false,
        };
        assert!(!pile_stone_expired(&ev, 5 * 60 * 1000), "等于不算到期");
        assert!(pile_stone_expired(&ev, 5 * 60 * 1000 + 1));
    }

    /// **T-244**：`PileStones` 构造时按 oracle `MapEvent` ctor 落 `CellType.Event` 格对象；
    /// 5 分钟到期经 EventProcessor 关闭后 `DeleteFromMap` 摘格。
    #[test]
    fn pile_creates_event_cell_and_close_removes_it() {
        let seed = seed_where(|r| r.random_below(1) == 0 && r.random_below(2) != 0);
        let mut w = test_world();
        block(&mut w, 1, 2);
        add_mine(&mut w, 1, 2, 50, 10);
        w.mine_cfg.make_mine_hit_rate = 1;
        w.mine_cfg.make_mine_rate = 2;
        w.rng = RandomNumber::with_seed(seed);
        let hero = add_hero(&mut w, 2, 2, DIR_LEFT);
        let out = w.pile_stones(hero, false);
        assert!(out.hit && out.dug);
        assert!(w.pile_stone_at(0, 2, 2).is_some(), "命中后建 pile");
        assert!(
            w.maps[0].has_event_cell(2, 2),
            "new PileStones ⇒ Envir.AddMapEvent 必须落 CellType.Event 格"
        );
        // 5 分钟 + 1ms：单拍 ExecuteInternal 过 RunTick(500) 门并关闭 ⇒ 摘格 + 移表。
        w.clock_ms = 5 * 60 * 1000 + 1;
        w.run_map_events();
        assert!(w.pile_stone_at(0, 2, 2).is_none(), "到期关闭后移出表");
        assert!(
            !w.maps[0].has_event_cell(2, 2),
            "MapEvent.Close ⇒ DeleteFromMap 摘格"
        );
    }
}
