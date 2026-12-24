//! AOI（视野集合）—— 移植源 `src/M2Server/Actor/BaseObject.ViewRange.cs`（逐条照抄）。
//!
//! 规则要点（判据① 钉住的顺序与边界）：
//! 1. `SearchViewRange` 以 `CurrX/CurrY` 为中心扫 **边长 2*ViewRange+1 的正方形**，
//!    **X 外层升序、Y 内层升序**；
//! 2. 每格按 `ObjList` 下标升序；**非玩家观察者**遇到"过期对象"
//!    （`GetTickCount()-AddTime >= 60s`，仅 `ActorObject`）先删该下标，且删后若格内仍有对象则
//!    **不递增下标**（C# 的 `continue`），归零则 `Clear(); break;`。玩家观察者
//!    （`Race == Play`）**跳过**过期块——oracle `PlayObject.SearchViewRange` 把该块注释掉了
//!    （`PlayObject.cs:3114-3123`）；
//! 3. 过滤器（全部满足才可见）：`!Death && !Invisible && !Ghost && !FixedHideMode && !ObMode`
//!    且（观察者 `Master != null || NastyMode || WantRefMsg`，或被观察者 `Master != null` 且
//!    距离 ≤3，或被观察者 `Race == Play`）；
//! 4. 命中后 `UpdateVisibleGay`：已在本列表 ⇒ 标记 `Invisible` 并返回；否则追加 `Show`；
//! 5. 收尾按原下标升序删除仍为 `Hidden` 的条目（保序）。
//!
//! **等价性说明（为什么可以拆成两阶段）**：C# 是"扫描中就地追加/打标"。本实现先按同一顺序
//! 收集候选 id（同时做**同样的**格子过期删除），再按同顺序执行 `UpdateVisibleGay`。
//! 由于 `UpdateVisibleGay` 只改**观察者自己**的 `VisibleActors`，不影响扫描与过滤器所读的
//! 任何字段（过滤器读的是被观察者的 Race/Master/标志位），两阶段与就地等价。

use crate::entity::{
    AiState, AnimalState, EntityRef, EntityStore, MapBinding, Transform, VisibleBaseObject,
    VisibleEvent, VisibleFlag, ACTOR_RACE_MONSTER, ACTOR_RACE_PLAY,
};
use crate::map::{CellType, MapGrid};
use crate::MapsRes;
use bevy_ecs::prelude::Resource;

/// 格子内对象过期阈值（`BaseObject.ViewRange.cs:95`：`60 * 1000` 毫秒）。
pub const CELL_OBJECT_EXPIRE_MS: i64 = 60 * 1000;

/// AOI 扫描所需的实体访问面（S3b）。
///
/// 两个实现：`crates/world-bevy` 的 [`EntityStore`]（facade/测试路径）与 bevy `World` 适配器
/// [`BevyAoiStore`]（`TickStage::OutputAoi` 系统路径）。扫描算法只依赖这三个方法，
/// 因此系统化不复制算法、也不引入第二份真值。
pub trait AoiStore {
    fn get(&self, id: i32) -> Option<EntityRef<'_>>;
    fn ai_mut(&mut self, id: i32) -> Option<&mut AnimalState>;
    fn map_binding_mut(&mut self, id: i32) -> Option<&mut MapBinding>;
    /// **被删实体的离场标记**（见 [`DepartureMark`]）；缺省 `None`（测试桩不参与）。
    fn departure_mark(&self, _id: i32, _now_ms: i64) -> Option<DepartureMark> {
        None
    }

    /// **离场标记维护**（每次扫描入口调一次）：到期标记做「还有没有观察者持有」检查——
    /// 仍被持有 ⇒ 续期；无人持有 ⇒ 丢弃；超过硬上限 ⇒ 丢弃并计数。缺省 no-op。
    fn sweep_departure_marks(&mut self, _now_ms: i64) {}

    /// 本表的「超硬上限仍被持有、强制丢弃」计数（[`DepartureMarks::departure_mark_held_past_cap`]）。
    /// 缺省 0（测试桩不参与）。
    fn departure_mark_held_past_cap(&self) -> u64 {
        0
    }
}

/// 实体**从实体表删除**的瞬间记下的离场位。
///
/// oracle 的消失判定用**保留引用**（`PlayObject.cs:3206-3218`：取 `visibleBaseObject.BaseObject`，
/// **不查环境里还在不在**），守卫只有 `!FixedHideMode && !Ghost`。实体被删后读不到这两个位 ⇒
/// 删除入口把它们记在这里，供观察者的下一次扫描按 oracle 语义判 `RM_DISAPPEAR`。
///
/// **这是 AOI 通用机制，不是镜像专属墓碑**：服务「任意被删实体仍在他人可见集里」的通用情形，
/// 对单 World 也成立。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DepartureMark {
    /// 首次记录时刻（`World.clock_ms`）。
    pub created_ms: i64,
    /// 最近一次续期检查时刻。
    pub checked_ms: i64,
    /// 删除瞬间的 `Ghost`。
    pub ghost: bool,
    /// 删除瞬间的 `FixedHideMode`。
    pub fixed_hide_mode: bool,
}

/// **到期检查间隔（不是删除条件）**：≥ 玩家扫描周期（`SearchTime=1000ms`）。到期时做一次
/// 「还有没有观察者持有」检查——仍被持有就续期。用墙钟直接删会在「观察者扫描被推迟 >2s」
/// （卡顿/低帧/复算）时漏发，而 oracle 的保留引用不会漏。
pub const DEPARTURE_MARK_TTL_MS: i64 = 2 * crate::entity::PLAYER_SEARCH_TIME;

/// **硬上限**：标记最多保留这么久（防脏数据永久留住）。超上限仍被持有 ⇒ 强制丢弃并计数
/// [`DepartureMarks::departure_mark_held_past_cap`]（正常恒 0；真触发 = 观察者冻结 >30s 的已登记差异）。
pub const DEPARTURE_MARK_HARD_CAP_MS: i64 = 30_000;

/// 离场标记表（bevy 资源；实体表与 `OutputAoi` 段共享同一个 bevy `World`）。
#[derive(bevy_ecs::prelude::Resource, Debug, Default)]
pub struct DepartureMarks {
    marks: std::collections::HashMap<i32, DepartureMark>,
    /// 超硬上限仍被持有、被强制丢弃的累计次数。**随表计数，不做进程级计数**：并行的用例、
    /// 多个世界实例各有各的表，读数互不串（见 [`Self::departure_mark_held_past_cap`]）。
    held_past_cap: u64,
}

impl DepartureMarks {
    /// 记一条标记。**不在插入时裁剪**：超硬上限/无人持有的判定必须统一由
    /// [`AoiStore::sweep_departure_marks`] 做（带成员检查与计数）——在 insert 里顺手 `retain`
    /// 会在「观察者冻结恰逢新删除」时静默丢标记且 `departure_mark_held_past_cap` 记不到，
    /// 正是该计数要暴露的场景。
    pub fn insert(&mut self, id: i32, ghost: bool, fixed_hide_mode: bool, now_ms: i64) {
        self.marks.insert(
            id,
            DepartureMark {
                created_ms: now_ms,
                checked_ms: now_ms,
                ghost,
                fixed_hide_mode,
            },
        );
    }

    /// 读标记（有效期由 [`AoiStore::sweep_departure_marks`] 维护）。
    #[must_use]
    pub fn get(&self, id: i32) -> Option<DepartureMark> {
        self.marks.get(&id).copied()
    }

    /// 到期（`now - checked_ms > TTL`）的 id 列表（升序，确定性）。
    #[must_use]
    pub fn expired_ids(&self, now_ms: i64) -> Vec<i32> {
        let mut ids: Vec<i32> = self
            .marks
            .iter()
            .filter(|(_, m)| now_ms.saturating_sub(m.checked_ms) > DEPARTURE_MARK_TTL_MS)
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// 维护到期标记：仍被持有 ⇒（未超硬上限）续期，超上限 ⇒ 丢弃并计数；无人持有 ⇒ 丢弃。
    pub fn renew_or_drop(
        &mut self,
        expired: &[i32],
        held: &std::collections::HashSet<i32>,
        now_ms: i64,
    ) {
        for id in expired {
            let Some(m) = self.marks.get_mut(id) else {
                continue;
            };
            if !held.contains(id) {
                self.marks.remove(id);
                continue;
            }
            if now_ms.saturating_sub(m.created_ms) > DEPARTURE_MARK_HARD_CAP_MS {
                self.marks.remove(id);
                self.held_past_cap = self.held_past_cap.saturating_add(1);
            } else {
                m.checked_ms = now_ms;
            }
        }
    }

    /// 超硬上限仍被持有、被强制丢弃的累计次数（正常恒 0；真触发 = 观察者冻结 >30s 的已登记差异）。
    ///
    /// 读数属于**这张表**：别的表（别的世界实例、别的用例）的强制丢弃不计入这里，也不需要复位。
    #[must_use]
    pub fn departure_mark_held_past_cap(&self) -> u64 {
        self.held_past_cap
    }
}

impl AoiStore for EntityStore {
    fn get(&self, id: i32) -> Option<EntityRef<'_>> {
        EntityStore::get(self, id)
    }
    fn ai_mut(&mut self, id: i32) -> Option<&mut AnimalState> {
        EntityStore::ai_mut(self, id)
    }
    fn map_binding_mut(&mut self, id: i32) -> Option<&mut MapBinding> {
        EntityStore::map_binding_mut(self, id)
    }
    fn departure_mark(&self, id: i32, _now_ms: i64) -> Option<DepartureMark> {
        self.inner_resource_departure_mark(id)
    }
    fn sweep_departure_marks(&mut self, now_ms: i64) {
        self.inner_sweep_departure_marks(now_ms);
    }
    fn departure_mark_held_past_cap(&self) -> u64 {
        self.world()
            .get_resource::<DepartureMarks>()
            .map_or(0, |m| m.departure_mark_held_past_cap())
    }
}

/// 对应 `UpdateVisibleGay`（`BaseObject.ViewRange.cs:12`）。
pub fn update_visible_gay<S: AoiStore>(store: &mut S, viewer_id: i32, target_id: i32) {
    let Some(target) = store.get(target_id) else {
        return;
    };
    let target_is_active = target.race == ACTOR_RACE_PLAY || target.master.is_some();
    let Some(viewer) = store.map_binding_mut(viewer_id) else {
        return;
    };
    if target_is_active {
        viewer.is_visible_active = true;
    }
    for v in viewer.visible_actors.iter_mut() {
        if v.target == target_id {
            v.flag = VisibleFlag::Invisible;
            return;
        }
    }
    viewer.visible_actors.push(VisibleBaseObject {
        target: target_id,
        flag: VisibleFlag::Show,
    });
}

/// 对应 `MonsterObject.UpdateMonsterVisible(actorId)`（`MonsterObject.cs:136-185`）。
///
/// oracle 逐行：
/// ```text
/// if ((GetTickCount() - SearchTick) <= SearchTime) return;   // 严格 > 才更新
/// SearchTick = GetTickCount();
/// baseObject = ActorMgr.Get(acrotId);
/// if (baseObject.Race == Play || baseObject.Master != null) IsVisibleActive = true;
/// 已在本列表 ⇒ flag = Invisible；否则追加 Show。
/// ```
///
/// **投递点**：`PlayObject.SearchViewRange` 末段（`PlayObject.cs:3129-3139`）向满足距离门的
/// 怪物发 `RM_UPDATEVIEWRANGE`；怪物在自己的 `BaseObject.Run()` 消息段消费
/// （`MonsterObject.cs:177-185` 的 `Operate`）。本函数 = 消费那一刻的语义。
///
/// `viewer_id` = 消息的 `wParam`（玩家 actor id）。oracle 在 `SearchTick = now` **之后**才
/// `ActorMgr.Get`；目标已消失时 oracle 会 NRE（消息队列仍已被消费）。本骨架在
/// `SearchTick = now` 之后按「目标不存在 ⇒ 丢弃」返回 `false`（只在玩家扫描后、目标于同 tick
/// 或下一 tick 前被移除时可达；不外抛 panic）。
///
/// 返回 `true` = 过了 `SearchTime` 门并执行了更新（含已存在 ⇒ 打 `Invisible`）。
#[must_use]
pub fn update_monster_visible<S: AoiStore>(
    store: &mut S,
    monster_id: i32,
    viewer_id: i32,
    now_ms: i64,
) -> bool {
    // `if ((HUtil32.GetTickCount() - SearchTick) <= SearchTime) return;`
    {
        let Some(ai) = store.ai_mut(monster_id) else {
            return false;
        };
        if now_ms - ai.search_tick <= ai.search_time {
            return false;
        }
        ai.search_tick = now_ms;
    }
    // `IActor baseObject = SystemShare.ActorMgr.Get(acrotId);`
    let Some(target) = store.get(viewer_id) else {
        return false;
    };
    let target_is_active = target.race == ACTOR_RACE_PLAY || target.master.is_some();
    let Some(monster) = store.map_binding_mut(monster_id) else {
        return false;
    };
    if target_is_active {
        monster.is_visible_active = true;
    }
    for v in monster.visible_actors.iter_mut() {
        if v.target == viewer_id {
            v.flag = VisibleFlag::Invisible;
            return true;
        }
    }
    monster.visible_actors.push(VisibleBaseObject {
        target: viewer_id,
        flag: VisibleFlag::Show,
    });
    true
}

/// 一趟 `SearchViewRange` 的完整产出。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchViewRangeOutcome {
    /// 本趟离开视野（`Hidden` ⇒ `RemoveAt`）的目标 id（保序）。
    pub removed: Vec<i32>,
    /// 本趟玩家扫描向怪物投递的 `RM_UPDATEVIEWRANGE` 事件：`(怪物 id, 玩家 id)`（扫描序）。
    ///
    /// oracle 投递点 = `PlayObject.SearchViewRange` 的「进入附近怪物视野」段
    /// （`PlayObject.cs:3129-3139`）；只由玩家观察者产生。
    pub view_updates: Vec<(i32, i32)>,
}

/// **增量开关（行为层，卡 `openmir2-aoi-incremental-default-on`）**：增量是**默认路径**；
/// 只有 `MIR2_AOI_INCREMENTAL` 取字面 `"0"`（可含空白）才回退 legacy——这是**一键 kill switch**。
///
/// 历史：卡 `openmir2-aoi-incremental` 落地时默认 legacy、`=1` 才开；4k 两轮 + 10k 两轮实测
/// （增量 ns_avg 比 legacy 低一个量级）与差分/矩阵/fuzz 全绿后，由 Owner 拍板翻转默认
/// （2026-11-19）。开关只决定**调用哪条路径**，不允许"两条都跑再挑结果"；legacy 路径不持有
/// 增量索引的任何引用（类型隔离），因此开关切换不会影响 legacy 的状态。运行期不可切换：
/// [`aoi_search_mode`] 用 `OnceLock` 只在进程启动时读一次，**灰度/回退靠重启**。
pub const ENV_AOI_INCREMENTAL: &str = "MIR2_AOI_INCREMENTAL";

/// AOI 搜索路径选择。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AoiSearchMode {
    /// 现有全量窗口扫描（**kill switch 路径**：`MIR2_AOI_INCREMENTAL=0`；不是默认）。
    Legacy,
    /// 增量可见集维护（**默认路径**；entered/left 增量 + 窗口差分 + 窗口内排序）。
    Incremental,
}

/// 环境值解析（纯函数，便于单测）：
///
/// - 未设置 ⇒ [`AoiSearchMode::Incremental`]（**默认**）；
/// - 字面 `"0"`（可含空白）⇒ [`AoiSearchMode::Legacy`]（kill switch）；
/// - 其它任何取值（`"1"`、`"true"`、空串、无法识别的串）⇒ 增量。
///
/// 为什么"其它取值"也走增量：默认已翻转成增量，唯一有语义的取值是"关"。把非法值判成 legacy
/// 等于让一个写错的变量值**偷偷降级**性能路径，与"默认"自相矛盾（`=1` 仍兼容旧配）。
fn parse_search_mode(value: Option<&str>) -> AoiSearchMode {
    match value {
        Some(v) if v.trim() == "0" => AoiSearchMode::Legacy,
        _ => AoiSearchMode::Incremental,
    }
}

/// `[AOI_STATS]` 行的**口径标签**（纯函数，便于单测）。
///
/// 卡 `openmir2-aoi-incremental-default-on` 的硬要求：默认翻转后，行里的 `mode=` 与
/// `cells_sem` / `cand_sem` 必须**如实反映本次搜索实际走的那条路径**——legacy 行不得因为
/// "默认变了"也被标成 incremental，反之亦然。标签从 [`AoiSearchMode`] 单一来源派生。
#[must_use]
fn aoi_mode_labels(mode: AoiSearchMode) -> (&'static str, &'static str, &'static str) {
    match mode {
        AoiSearchMode::Legacy => ("legacy", "real", "visited"),
        AoiSearchMode::Incremental => ("incremental", "na", "touched"),
    }
}

/// 本进程生效的路径（首次调用读一次环境变量）。
#[must_use]
pub fn aoi_search_mode() -> AoiSearchMode {
    static MODE: std::sync::OnceLock<AoiSearchMode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| parse_search_mode(std::env::var(ENV_AOI_INCREMENTAL).ok().as_deref()))
}

/// **可见性谓词（两侧共用）**（卡 `openmir2-aoi-incremental`）：
/// legacy 全量扫描与增量更新**必须调用同一个函数**——否则两份过滤链迟早分叉，
/// 差分绿了也只是"碰巧一致"。
///
/// 语义与 `search_view_range_with_updates` 循环体内原表达式**逐项、短路顺序不变**：
/// `!invisible && !ghost && !fixed_hide_mode && !ob_mode`
/// `&& (viewer_is_play || !death)`
/// `&& (base_pass || (other.master && |dx|<=3 && |dy|<=3) || other.race == Play)`，
/// 其中 `base_pass = viewer_is_play || viewer_has_master || viewer_nasty || viewer_want_ref`。
///
/// 注意：本函数**只判可见性**，不产生任何副作用；扫描侧的副作用（过期对象摘除、
/// `view_updates` 投递）仍留在调用点，顺序不变。
#[allow(clippy::too_many_arguments)]
fn aoi_visible_predicate(
    viewer_is_play: bool,
    viewer_has_master: bool,
    viewer_nasty: bool,
    viewer_want_ref: bool,
    cx: i32,
    cy: i32,
    other: &EntityRef<'_>,
) -> bool {
    let base_pass = viewer_is_play || viewer_has_master || viewer_nasty || viewer_want_ref;
    !other.invisible
        && !other.ghost
        && !other.fixed_hide_mode
        && !other.ob_mode
        && (viewer_is_play || !other.death)
        && (base_pass
            || (other.master.is_some() && (other.x - cx).abs() <= 3 && (other.y - cy).abs() <= 3)
            || other.race == ACTOR_RACE_PLAY)
}

/// `GuardUnit.SearchViewRange`（`src/M2Server/Monster/Monsters/GuardUnit.cs:127-218`）的
/// 可见性口径 —— **仅**守卫族（[`crate::monai::is_guard_unit_race`] = 11/12/20/110/111/112）
/// 使用；其余观察者仍走 [`aoi_visible_predicate`]（基类 `BaseObject.ViewRange.cs:57`）。
///
/// oracle 逐条（`:157-180`）：
/// - `!Death && !Invisible`（`:159-160`）；
/// - `CanPassiveAttack(baseObject)` 为真 ⇒ `continue` 跳过（`:170-173`；实现 `:228-231` =
///   `Race <= 52 || Race == 112`）；
/// - `!Ghost && !FixedHideMode && !ObMode`；
/// - **`|Δx| <= 6 && |Δy| <= 6`**（`:176` 的字面量 6 —— 与外层扫描窗 `ViewRange` 无关；
///   ArcherGuard 的 ViewRange=12 只决定「扫描窗」，加不加入可见集由这里的 6 决定）。
///
/// **玩家不可见是 oracle 既有行为**（`Play=0 <= 52`）：总监裁定「行为等价优先」，本卡照搬、
/// 不修；若将来有「守卫打红名玩家」玩法需求，另开卡（本卡不扩）。
fn guard_visible_predicate(cx: i32, cy: i32, other: &EntityRef<'_>) -> bool {
    !other.death
        && !other.invisible
        && !other.ghost
        && !other.fixed_hide_mode
        && !other.ob_mode
        && !(other.race <= 52 || other.race == 112)
        && (other.x - cx).abs() <= 6
        && (other.y - cy).abs() <= 6
}

/// [`search_view_range_with_updates`] 的兼容包装：只返回「离开视野」的目标（旧签名）。
///
/// 非玩家自我扫描（卫士/宝宝，`BaseObject.SearchViewRange`/`GuardUnit.SearchViewRange`）
/// 不使用 `view_updates` 面。
#[must_use]
pub fn search_view_range<S: AoiStore>(
    map: &mut MapGrid,
    store: &mut S,
    viewer_id: i32,
    now_ms: i64,
) -> Vec<i32> {
    search_view_range_with_updates(map, store, viewer_id, now_ms).removed
}

/// 对应 `BaseObject.SearchViewRange`（`BaseObject.ViewRange.cs:57`）。
///
/// `now_ms` 为虚拟时钟（毫秒）。C# 读 `HUtil32.GetTickCount()`；
/// 骨架里时钟由 `crate::world::World` 统一推进（单线程、可复现），**不在模拟逻辑里读墙钟**。
///
/// 返回值 = 本趟**离开视野**（`VisibleFlag::Hidden` ⇒ 被 `RemoveAt`）的观察目标 id，**按移除顺序**
/// （下标升序，保序）。这些正是 oracle `PlayObject.Run()` 的 Hidden 支发 `SM_DISAPPEAR(30)` 的对象
/// （`src/M2Server/Player/PlayObject.cs:3214-3222`）——本函数只管产出事件，帧面由宿主出。
///
/// **守卫**（oracle `:3214`）：只返回 `!FixedHideMode && !Ghost` 的目标（这两类不发消失帧，
/// 防重复占带宽）；`RemoveAt` 本身对全部 Hidden 项照做（与 oracle 同）。
pub fn search_view_range_with_updates<S: AoiStore>(
    map: &mut MapGrid,
    store: &mut S,
    viewer_id: i32,
    now_ms: i64,
) -> SearchViewRangeOutcome {
    // 离场标记维护（到期检查「还有人看得见吗」；见 `AoiStore::sweep_departure_marks`）。
    store.sweep_departure_marks(now_ms);
    let Some(viewer) = store.get(viewer_id) else {
        return SearchViewRangeOutcome::default();
    };
    let (cx, cy, view_range) = (viewer.x, viewer.y, viewer.view_range);
    let viewer_master = viewer.master;
    let viewer_nasty = viewer.nasty_mode;
    let viewer_want_ref = viewer.want_ref_msg;
    // **viewer 分流（oracle 同形）**：`PlayObject.SearchViewRange`（`PlayObject.cs:3073`）把基类
    // 的 60s 过期块**整段注释掉**（`:3114-3123`）⇒ 玩家观察者**不删格子项**；基类
    // `BaseObject.SearchViewRange`（`BaseObject.ViewRange.cs:57-95`）与 `GuardUnit`（`:155`）仍保留。
    let viewer_is_play = viewer.race == ACTOR_RACE_PLAY;
    // **卡 `openmir2-archer-guard-targeting-rules`**：`GuardUnit` 家族（11/12/20/110/111/112）
    // 覆写 `SearchViewRange`（`src/M2Server/Monster/Monsters/GuardUnit.cs:127-218`）——可见性
    // 口径与基类不同（固定 ±6 + `CanPassiveAttack` 跳过，见 [`guard_visible_predicate`]）。
    let viewer_is_guard_unit = crate::monai::is_guard_unit_race(viewer.race);

    // 置位与打标（C#：IsVisibleActive=false；所有 VisibleActors 标 Hidden）
    {
        let Some(viewer) = store.map_binding_mut(viewer_id) else {
            return SearchViewRangeOutcome::default();
        };
        viewer.is_visible_active = false;
        for v in viewer.visible_actors.iter_mut() {
            v.flag = VisibleFlag::Hidden;
        }
    }

    // 遥测（默认关闭）：起点覆盖「扫描 + UpdateVisibleGay + 差集收尾」。
    let stats_start = aoi_stats_search_begin();
    let stats_cells = if stats_start.is_some() {
        let side = i64::from(view_range) * 2 + 1;
        u64::try_from(side).map_or(0, |s| s.saturating_mul(s))
    } else {
        0
    };
    let mut candidates: Vec<i32> = Vec::new();
    #[cfg(test)]
    let capture_universe = aoi_universe_capture_enabled();
    #[cfg(test)]
    if capture_universe {
        AOI_LAST_SCAN_UNIVERSE.with(|c| c.borrow_mut().clear());
    }
    let mut view_updates: Vec<(i32, i32)> = Vec::new();
    for x in (cx - view_range)..=(cx + view_range) {
        for y in (cy - view_range)..=(cy + view_range) {
            let (cell_len, cell_ok) = {
                let (cell, success) = map.get_cell_info(x, y);
                (cell.count(), success)
            };
            if !cell_ok || cell_len == 0 {
                continue; // C#：cellSuccess && cellInfo.IsAvailable
            }
            let mut idx = 0usize;
            loop {
                let (len, obj) = {
                    let (cell, _) = map.get_cell_info(x, y);
                    (cell.count(), cell.obj_list.get(idx).copied())
                };
                let Some(obj) = obj else { break };
                if obj.actor_object {
                    #[cfg(test)]
                    if capture_universe {
                        AOI_LAST_SCAN_UNIVERSE.with(|c| c.borrow_mut().push(obj.cell_obj_id));
                    }
                    if !viewer_is_play && now_ms - obj.add_time >= CELL_OBJECT_EXPIRE_MS {
                        // C#：Remove(nIdx)；Count>0 ⇒ continue（不递增下标），否则 Clear + break
                        let (cell, _) = map.get_cell_info_mut(x, y);
                        cell.remove_at(idx);
                        if cell.count() > 0 {
                            continue;
                        }
                        cell.clear();
                        break;
                    }
                    if let Some(other) = store.get(obj.cell_obj_id) {
                        // **viewer 分流（oracle 两份 `SearchViewRange` 的过滤器不同）**：
                        // - `PlayObject.SearchViewRange`（`PlayObject.cs:3073-3129`）：
                        //   `!Invisible && !Ghost && !FixedHideMode && !ObMode`，且左项
                        //   `Race < ActorRace.Animal || Master != null || WantRefMsg` —— 玩家
                        //   `Race = 0 < Animal(50)` 恒真；**没有 `Death` 门** ⇒ 尸体仍可见，
                        //   也照走 `RM_UPDATEVIEWRANGE` 投递（`:3130-3139`）与出帧
                        //   （`SM_DEATH`/`SM_SKELETON`，`:3218-3242`）。
                        // - `BaseObject.SearchViewRange`（`BaseObject.ViewRange.cs:57-112`）：
                        //   多一层 `!baseObject.Death`，左项是
                        //   `Master != null || NastyMode || WantRefMsg`。
                        // 其余两支（`baseObject.Master != null && 距离 <= 3`、
                        // `baseObject.Race == Play`）两份相同。
                        let visible = if viewer_is_guard_unit {
                            // **卡 `openmir2-archer-guard-targeting-rules`**：守卫族走
                            // `GuardUnit.SearchViewRange` 口径（±6 + 被动过滤），不套基类过滤器。
                            guard_visible_predicate(cx, cy, &other)
                        } else {
                            aoi_visible_predicate(
                                viewer_is_play,
                                viewer_master.is_some(),
                                viewer_nasty,
                                viewer_want_ref,
                                cx,
                                cy,
                                &other,
                            )
                        };
                        if visible {
                            candidates.push(obj.cell_obj_id);
                            // **`PlayObject.SearchViewRange` 的「进入附近怪物视野」段**
                            // （`PlayObject.cs:3130-3139`）：
                            // ```text
                            // if (baseObject.CellType == CellType.Monster && !ObMode && !FixedHideMode)
                            //   if (|Δx| <= (ViewRange - baseObject.ViewRange)
                            //    && |Δy| <= (ViewRange - baseObject.ViewRange))
                            //     SendMessage(baseObject.ActorId, RM_UPDATEVIEWRANGE, this.ActorId, …);
                            // ```
                            // `ObMode/FixedHideMode` 已在外层可见性过滤里排除了。`CellType` 是
                            // 格子登记类型（`CellObject.CellType`），不是 `Race`；玩家观察者恒进入
                            // 该段（`Race(0) < ActorRace.Animal(50)`）。两轴都满足才投递。
                            if viewer_is_play && obj.cell_type == CellType::Monster {
                                let span = view_range - other.view_range;
                                if (other.x - cx).abs() <= span && (other.y - cy).abs() <= span {
                                    view_updates.push((obj.cell_obj_id, viewer_id));
                                }
                            }
                        }
                    }
                }
                idx += 1;
                if idx >= len {
                    // 下一轮循环会因越界 break；这里显式收敛，语义与 C# 的 while(true) 一致
                    let (cell, _) = map.get_cell_info(x, y);
                    if idx >= cell.count() {
                        break;
                    }
                }
            }
        }
    }

    let stats_candidates = if stats_start.is_some() {
        candidates.len() as u64
    } else {
        0
    };
    for target in candidates {
        update_visible_gay(store, viewer_id, target);
    }

    // 收尾：删除仍为 Hidden 的条目（按下标升序、保序），并记录「消失」事件。
    //
    // oracle `PlayObject.Run()`（`PlayObject.cs:3214-3222`）：
    //   if (VisibleFlag == Hidden) {
    //       if (!baseObject.FixedHideMode && !baseObject.Ghost) SendMsg(baseObject, RM_DISAPPEAR, …);
    //       VisibleActors.RemoveAt(n18); Dispose(visibleBaseObject); continue;
    //   }
    // ⇒ 移除顺序 = 列表下标升序；发帧守卫单独判 `FixedHideMode`/`Ghost`（移除**不**受守卫影响）。
    let mut removed: Vec<i32> = Vec::new();
    if let Some(viewer) = store.map_binding_mut(viewer_id) {
        let mut i = 0;
        while i < viewer.visible_actors.len() {
            if viewer.visible_actors[i].flag == VisibleFlag::Hidden {
                removed.push(viewer.visible_actors[i].target);
                viewer.visible_actors.remove(i);
                continue;
            }
            i += 1;
        }
    }
    let removed: Vec<i32> = removed
        .into_iter()
        .filter(|t| match store.get(*t) {
            Some(e) => !e.fixed_hide_mode && !e.ghost,
            // **被删实体**：oracle 用保留引用（不查环境里还在不在）⇒ 按删除瞬间的两位判；
            // 标记由删除入口写入，TTL 内多个观察者各自消费（见 [`DepartureMark`]）。
            None => store
                .departure_mark(*t, now_ms)
                .is_some_and(|m| !m.fixed_hide_mode && !m.ghost),
        })
        .collect();
    if let Some(start) = stats_start {
        let visible = store
            .get(viewer_id)
            .map_or(0, |e| e.visible_actors.len() as u64);
        aoi_stats_record_search(
            start,
            stats_cells,
            stats_candidates,
            visible,
            removed.len() as u64,
        );
    }
    SearchViewRangeOutcome {
        removed,
        view_updates,
    }
}

/// 对应 `PlayObject.UpdateVisibleEvent`（`PlayObject.cs:5464-5486`）。
///
/// oracle 逐行：
/// ```text
/// for (i = 0; i < VisibleEvents.Count; i++)
///     if (VisibleEvents[i] == MapEvent) { VisibleEvents[i].VisibleFlag = Invisible; return; }
/// MapEvent.VisibleFlag = Show; MapEvent.nX = wX; MapEvent.nY = wY; VisibleEvents.Add(MapEvent);
/// ```
///
/// **已在本列表 ⇒ 只打 `Invisible`、不更新坐标**（早退支不写 ⇒ 同一趟后续格子不覆写）。
///
/// **review `39262b65` F3**：`nX/nY` 是**折叠共享对象**的字段——首见支先写共享镜像 `sight`
/// （oracle `PlayObject.cs:5483-5484`，每个观察者首见都覆写同一份），再把该值快照进观察者
/// 条目。快照只服务 **804**（同一趟扫描内写读无间隔 ⇒ 与共享值恒相等）；**805** 读的是发送
/// 时刻的共享值（`:3278`）——它可能已被**后见者**覆写 ⇒ 由 [`search_view_range_events`]
/// 的收尾支读 `sight`，不读条目快照。
pub fn update_visible_event<S: AoiStore>(
    store: &mut S,
    viewer_id: i32,
    event: usize,
    x: i32,
    y: i32,
    sight: &mut (i32, i32),
) {
    let Some(viewer) = store.map_binding_mut(viewer_id) else {
        return;
    };
    for v in viewer.visible_events.iter_mut() {
        if v.event == event {
            v.flag = VisibleFlag::Invisible;
            return;
        }
    }
    // oracle `:5483-5484`：`MapEvent.VisibleFlag = Show; MapEvent.nX = wX; MapEvent.nY = wY;`
    *sight = (x, y);
    viewer.visible_events.push(VisibleEvent {
        event,
        x,
        y,
        flag: VisibleFlag::Show,
    });
}

/// `PlayObject.SearchViewRange` 的 **`CellType.Event` 支**（卡 `openmir2-map-event-frames`）。
///
/// 扫描段（`PlayObject.cs:3186-3194`）：
/// ```text
/// case CellType.Event:
///     MapEvent mapEvent = M2Share.CellObjectMgr.Get<MapEvent>(cellObject.CellObjId); // 恒 0
///     if (mapEvent == null) continue;
///     if (mapEvent.Visible) UpdateVisibleEvent(nX, nY, mapEvent);
/// ```
/// 差集收尾（`:3271-3287`）：`Hidden` ⇒ `SendMsg(RM_HIDEEVENT, 0, mapEvent.Id, mapEvent.nX,
/// mapEvent.nY)` 并 `RemoveAt`；`Show` ⇒ `SendMsg(RM_SHOWEVENT, …)`（帧面由宿主出）。
///
/// 与 actors 的合并实现拆开的**等价性**：oracle 把两段写在同一格子双层循环里，但事件只写
/// 观察者自己的 `VisibleEvents`、actors 只写 `VisibleActors`，互不读写 ⇒ 拆两趟（同一窗口、
/// 同一「X 外层升序、Y 内层升序」序）结果逐字段相同。
///
/// **只有玩家**走这段：`BaseObject.SearchViewRange` / `GuardUnit.SearchViewRange`
/// （`BaseObject.ViewRange.cs`）**没有** `CellType.Event` 分支——`VisibleEvents` 是
/// `PlayObject` 独有字段（`PlayObject.cs:211`）。非玩家调用 ⇒ 空返回。
///
/// **review `39262b65` F3**：`sight` = 折叠对象共享 `nX/nY` 的镜像（`World::event_sight`）。
/// 首见支覆写它；差集收尾的 `RM_HIDEEVENT` 记录读**发送时刻的共享值**（oracle `:3278`）——
/// 即「最后一次首见」的格子，**不是**本观察者条目里的 add 时刻快照（后见者可能已覆写）。
///
/// **`Id == 0` 折叠（1:1 硬约束）**：`events` 里的查找按 oracle `Get<MapEvent>(0)` 的
/// `TryAdd` 语义取**全进程第一条 `registered` 事件**（key 0 第一条胜、`DeleteFromMap` 对
/// id 0 恒不移除 ⇒ 关闭后**不再替换**）；与格子坐标无关（oracle `CellObjectMgr` 是
/// `M2Share` 的静态全局，跨图共享）。给事件编唯一 id ⇒ 每个事件格各解析各的 ⇒ 折叠用例必红。
///
/// 返回本趟「离开视野」的 `(事件下标, nX, nY)`（`Hidden` ⇒ `RemoveAt`，下标升序保序）——
/// 对应 oracle `RM_HIDEEVENT` 的发送对象。
pub fn search_view_range_events<S: AoiStore>(
    map: &MapGrid,
    store: &mut S,
    viewer_id: i32,
    events: &[crate::world::FireBurnEvent],
    sight: &mut (i32, i32),
) -> Vec<(usize, i32, i32)> {
    let Some(viewer) = store.get(viewer_id) else {
        return Vec::new();
    };
    if viewer.race != ACTOR_RACE_PLAY {
        return Vec::new();
    }
    let (cx, cy, view_range) = (viewer.x, viewer.y, viewer.view_range);
    // 置 Hidden（oracle `:3078-3082`：`for (i = Count - 1; i >= 0; i--) … = Hidden;`——
    // 逆序置位与顺序无关，逐条目结果相同）。
    if let Some(viewer) = store.map_binding_mut(viewer_id) {
        for v in viewer.visible_events.iter_mut() {
            v.flag = VisibleFlag::Hidden;
        }
    }
    // 扫描窗口与 actors 同一（`CurrX ± ViewRange` 的正方形，X 外层升序、Y 内层升序）。
    for x in (cx - view_range)..=(cx + view_range) {
        for y in (cy - view_range)..=(cy + view_range) {
            let (cell, success) = map.get_cell_info(x, y);
            if !success || cell.count() == 0 {
                continue; // C#：cellSuccess && cellInfo.IsAvailable
            }
            for obj in &cell.obj_list {
                if obj.cell_type != CellType::Event {
                    continue;
                }
                // `Get<MapEvent>(0)`：Id==0 折叠——任何事件格都解析到**第一条** registered 事件。
                let Some((event_idx, folded)) =
                    events.iter().enumerate().find(|(_, e)| e.registered)
                else {
                    continue; // oracle `mapEvent == null ⇒ continue`（key 0 还空着）
                };
                if !folded.visible {
                    continue; // oracle `if (mapEvent.Visible)`
                }
                update_visible_event(store, viewer_id, event_idx, x, y, sight);
            }
        }
    }
    // 差集收尾（oracle `:3271-3287`）：`Hidden` ⇒ 记移除（宿主发 `SM_HIDEEVENT`）、下标升序保序。
    // review `39262b65` F3：805 坐标 = **发送时刻共享值**（oracle `:3278` 读 `mapEvent.nX/nY`）
    // —— 本趟无首见支（Hidden 才会移除）⇒ sight 未被本趟覆写，即「最后一次首见」的格子。
    let mut removed: Vec<(usize, i32, i32)> = Vec::new();
    if let Some(viewer) = store.map_binding_mut(viewer_id) {
        let mut i = 0;
        while i < viewer.visible_events.len() {
            if viewer.visible_events[i].flag == VisibleFlag::Hidden {
                let ev = viewer.visible_events.remove(i);
                removed.push((ev.event, sight.0, sight.1));
                continue;
            }
            i += 1;
        }
    }
    removed
}

/// 对应 `BaseObject.SearchViewRangeDeath`（`BaseObject.ViewRange.cs:159`）。
///
/// 差异：只做格子过期清理（含物品清理分支），最后**整体清空** `VisibleActors`。
pub fn search_view_range_death<S: AoiStore>(
    map: &mut MapGrid,
    store: &mut S,
    viewer_id: i32,
    now_ms: i64,
    clear_drop_on_floor_item_time: i64,
) {
    let Some(viewer) = store.get(viewer_id) else {
        return;
    };
    if viewer.visible_actors.is_empty() {
        return;
    }
    let (cx, cy, view_range, death, race) = (
        viewer.x,
        viewer.y,
        viewer.view_range,
        viewer.death,
        viewer.race,
    );
    if let Some(viewer) = store.map_binding_mut(viewer_id) {
        viewer.is_visible_active = false;
        for v in viewer.visible_actors.iter_mut() {
            v.flag = VisibleFlag::Hidden;
        }
    }
    for x in (cx - view_range)..=(cx + view_range) {
        for y in (cy - view_range)..=(cy + view_range) {
            let (cell_len, cell_ok) = {
                let (cell, success) = map.get_cell_info(x, y);
                (cell.count(), success)
            };
            if !cell_ok || cell_len == 0 {
                continue;
            }
            let mut i = 0usize;
            loop {
                let (len, obj) = {
                    let (cell, _) = map.get_cell_info(x, y);
                    (cell.count(), cell.obj_list.get(i).copied())
                };
                let Some(obj) = obj else { break };
                if obj.actor_object && now_ms - obj.add_time >= CELL_OBJECT_EXPIRE_MS {
                    let (cell, _) = map.get_cell_info_mut(x, y);
                    cell.remove_at(i);
                    if cell.count() > 0 {
                        continue;
                    }
                    cell.clear();
                    break;
                }
                if obj.cell_type == CellType::Item
                    && !death
                    && race > ACTOR_RACE_MONSTER
                    && now_ms - obj.add_time > clear_drop_on_floor_item_time
                {
                    let (cell, _) = map.get_cell_info_mut(x, y);
                    cell.remove_at(i);
                    if cell.count() > 0 {
                        continue;
                    }
                    cell.clear();
                }
                i += 1;
                if i >= len {
                    let (cell, _) = map.get_cell_info(x, y);
                    if i >= cell.count() {
                        break;
                    }
                }
            }
        }
    }
    if let Some(viewer) = store.map_binding_mut(viewer_id) {
        viewer.visible_actors.clear();
    }
}

/// 便于对拍/断言：把视野列表规范化成 `(target_id, flag)` 序列（保持列表顺序）。
pub fn visible_snapshot<S: AoiStore>(store: &S, id: i32) -> Vec<(i32, u8)> {
    store
        .get(id)
        .map(|e| {
            e.visible_actors
                .iter()
                .map(|v| (v.target, v.flag as u8))
                .collect()
        })
        .unwrap_or_default()
}

// ===================== AOI 搜索遥测（卡 `openmir2-aoi-incremental` phase 1） =====================
//
// **零行为变更**：只读局部量并累加到线程局部状态；不新增/删除/重排 `visible_actors`，
// 不改 `aoi_order`、不改 `SearchTime` 门。
//
// **开关（默认关闭）**：只有 `MIR2_AOI_STATS=1` 开启；未设 / `0` / 空串 / 其它任何值一律关闭。
// 关闭态每次搜索只做一次 `std::sync::OnceLock` 读取判别：**不取 `Instant`、不写线程局部、
// 不打印**。开启态每趟搜索取两次 `Instant`（起/止），把 5 个计数 + 两组 log2 直方图累加进
// 线程局部；`output_aoi_system` 每 [`AOI_STATS_REPORT_TICKS`] tick 向 stderr 打一行
// `[AOI_STATS]`（字段名固定，供报告机读）。
//
// **字段口径**：
// - `searches`：本窗口完成扫描的 `search_view_range_with_updates` 次数（viewer 不存在的
//   早期返回不计——没有发生扫描）；
// - `cells_per_search`：每趟正方形窗口的格数 `(2*ViewRange+1)^2`（实际循环访问数）；
// - `cand_per_search`：每趟通过可见性过滤的候选数（`candidates.len()`）；
// - `vis_per_search`：本趟结束时 `visible_actors.len()` = 新加入 + 既有保持；
// - `ns_p50/ns_p90/ns_max`：每趟「扫描 + UpdateVisibleGay + 差集收尾」的墙钟 ns，分位为
//   log2 直方图近似（桶 `k` 覆盖 `[2^(k-1), 2^k - 1]`，打印桶上限 `2^k`）；
// - `same_map_p50/same_map_p90/same_map_max`：每 tick `by_map` 各图**实体总数**（全部实体，
//   不只观察者）的分布，只统计实体数 > 0 的图（空图会把分位数退化到 0）。
//
// 另累计 `removed`（每趟离开视野的条数，取返回值长度——已经过 `FixedHideMode`/`Ghost`
// 守卫）：卡要求记录，但行内字段固定，不打印（测试经快照读取）。

/// 遥测环境门（**只有字面 `"1"` 开启**；默认关闭）。
pub const ENV_AOI_STATS: &str = "MIR2_AOI_STATS";

/// 汇总窗口默认长度：每 500 tick 打印一行。
pub const AOI_STATS_REPORT_TICKS: u64 = 500;

/// 汇总窗口的**环境变量覆盖**（正整数；缺失/非法一律回落 [`AOI_STATS_REPORT_TICKS`]）。
/// 用途：360 s 跑批在 200 ms/tick 下默认只有 2 行，做不了时间序列；设小值（如 150 ≈ 30 s）
/// 即可按窗口拿到序列。只在开启态解析一次（`OnceLock`），关闭态零成本。
pub const ENV_AOI_STATS_TICKS: &str = "MIR2_AOI_STATS_TICKS";

/// 解析规则（纯函数，便于单测）：缺省/非法/0 ⇒ 默认值。
fn parse_report_ticks(value: Option<&str>) -> u64 {
    match value {
        Some(v) => v
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .unwrap_or(AOI_STATS_REPORT_TICKS),
        None => AOI_STATS_REPORT_TICKS,
    }
}

/// 本次进程实际使用的窗口长度（首次调用读一次环境变量）。
#[must_use]
pub fn aoi_stats_report_ticks() -> u64 {
    static OVERRIDE: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *OVERRIDE.get_or_init(|| parse_report_ticks(std::env::var(ENV_AOI_STATS_TICKS).ok().as_deref()))
}

/// log2 直方图桶数（`u64` 值域：0 桶 + 1..=64）。
const AOI_HIST_BUCKETS: usize = 65;

/// 值 → log2 直方图桶：`0 => 0`，`v > 0 => floor(log2(v)) + 1`（= `v` 的位宽）。
///
/// 桶 `k >= 1` 覆盖 `[2^(k-1), 2^k - 1]`；[`aoi_hist_upper_bound`] 返回桶上限 `2^k`。
fn aoi_hist_bucket(v: u64) -> usize {
    if v == 0 {
        0
    } else {
        (u64::BITS - v.leading_zeros()) as usize
    }
}

fn aoi_hist_upper_bound(bucket: usize) -> u64 {
    if bucket == 0 {
        0
    } else {
        1u64.checked_shl(bucket as u32).unwrap_or(u64::MAX)
    }
}

/// **ns 直方图：线性桶**（每桶 32 µs；0..=63 覆盖 0–2048 µs，第 64 桶 = ≥2048 µs 溢出）。
///
/// 为什么不用 log2：报告出来会全是 2 的幂边界（131,072 / 524,288 ns），分辨率只有 ±2 倍，
/// 两轮"完全相同"其实只是"落在同一个大桶"，支撑不了收益估算（2026-11-19 AOI 两轮复盘）。
pub const AOI_NS_BUCKET_NS: u64 = 32_000;
/// ns 直方图桶数：64 个线性桶 + 1 个溢出桶。
const AOI_NS_BUCKETS: usize = 65;

fn aoi_ns_bucket(ns: u64) -> usize {
    let idx = ns / AOI_NS_BUCKET_NS;
    usize::try_from(idx)
        .unwrap_or(AOI_NS_BUCKETS - 1)
        .min(AOI_NS_BUCKETS - 1)
}

/// 线性桶的上限（ns）；溢出桶返回 `None`（调用方改用 `ns_max`）。
fn aoi_ns_bucket_upper(bucket: usize) -> Option<u64> {
    if bucket >= AOI_NS_BUCKETS - 1 {
        None
    } else {
        Some((bucket as u64 + 1) * AOI_NS_BUCKET_NS)
    }
}

/// 通用分位：返回覆盖目标分位的最小桶经 `upper` 映射后的值。
fn aoi_percentile(hist: &[u64], pct: u32, upper: impl Fn(usize) -> u64) -> Option<u64> {
    let total: u64 = hist.iter().sum();
    if total == 0 {
        return None;
    }
    let target = (u128::from(total) * u128::from(pct)).div_ceil(100) as u64;
    let mut cumulative = 0u64;
    for (bucket, &count) in hist.iter().enumerate() {
        cumulative = cumulative.saturating_add(count);
        if cumulative >= target {
            return Some(upper(bucket));
        }
    }
    hist.len().checked_sub(1).map(upper)
}

/// `same_map` 用 log2 桶（实体计数跨几个数量级）；分位语义见 [`aoi_percentile`]。
/// 直方图近似分位数：返回覆盖目标分位的最小桶的上限；空直方图 => `None`。
fn aoi_hist_percentile(hist: &[u64; AOI_HIST_BUCKETS], pct: u32) -> Option<u64> {
    aoi_percentile(hist, pct, aoi_hist_upper_bound)
}

/// 本线程一个汇总窗口的累计（**关闭态从不触碰**）。
#[derive(Clone)]
struct AoiStatsState {
    window_ticks: u64,
    /// 本窗口完成的搜索次数（旧字段名 `searches`，行内改名 `searches_in_window`）。
    searches: u64,
    /// **跨窗口累计**的搜索次数（行内 `searches_total`）。与 `searches` 的差值是
    /// 「相邻两行 in_window 之和 == total 增量」这条自洽判据的依据。
    total_searches: u64,
    /// 已输出的窗口序号（1 起；行内 `window_seq`）。
    window_seq: u64,
    /// 累计 tick 序号（1 起；行内 `tick_seq`）——分布要能对齐到 ramp/稳态，光有墙钟不够。
    tick_seq: u64,
    cells: u64,
    candidates: u64,
    visible: u64,
    /// 卡要求记录（行格式固定不打印）；见模块注释。
    #[allow(dead_code)]
    removed: u64,
    ns_max: u64,
    /// ns 样本总和（`ns_avg` 用；桶类指标一律配均值）。
    ns_sum: u64,
    same_map_max: u64,
    /// 非空地图的实体数之和 / 计数 ⇒ `same_map_avg`（桶类分位对一档跳变过敏，均值更稳）。
    same_map_sum: u64,
    same_map_count: u64,
    ns_hist: [u64; AOI_NS_BUCKETS],
    same_map_hist: [u64; AOI_HIST_BUCKETS],
    /// **A43l**：本窗口的**回退计数**（与 `AoiIncremental::counters` 同口径，只为本行可读）；
    /// 四类分别对应 `search_view_range_incremental` 的四条整扫兜底分支。
    fb_first_search: u64,
    fb_window_changed: u64,
    fb_viewer_state_changed: u64,
    fb_non_player: u64,
    /// **索引段**（tick 相：快照重建 + 状态指纹 + feed 派生 + 索引维护）样本数。
    idx_count: u64,
    /// 索引段样本总和（`idx_avg` 用）。
    idx_sum: u64,
    /// 索引段最大值。
    idx_max: u64,
    /// 索引段线性桶（与 `ns_hist` 同桶宽 32 µs）。
    idx_hist: [u64; AOI_NS_BUCKETS],
    /// 子相累计（第 3 步）：快照重建 + 状态指纹（每个 tick 相一次）。
    idx_snap_sum: u64,
    /// 子相累计：feed 派生 + 派发 + 注销（每个 tick 相一次）。
    idx_feed_sum: u64,
    /// 子相累计：窗口差分（每次窗口差分 gate 一次；次数单列）。
    idx_wdiff_sum: u64,
    idx_wdiff_count: u64,
}

impl AoiStatsState {
    const fn new() -> Self {
        Self {
            window_ticks: 0,
            searches: 0,
            total_searches: 0,
            window_seq: 0,
            tick_seq: 0,
            cells: 0,
            candidates: 0,
            visible: 0,
            removed: 0,
            ns_max: 0,
            ns_sum: 0,
            same_map_max: 0,
            same_map_sum: 0,
            same_map_count: 0,
            ns_hist: [0; AOI_NS_BUCKETS],
            same_map_hist: [0; AOI_HIST_BUCKETS],
            fb_first_search: 0,
            fb_window_changed: 0,
            fb_viewer_state_changed: 0,
            fb_non_player: 0,
            idx_count: 0,
            idx_sum: 0,
            idx_max: 0,
            idx_hist: [0; AOI_NS_BUCKETS],
            idx_snap_sum: 0,
            idx_feed_sum: 0,
            idx_wdiff_sum: 0,
            idx_wdiff_count: 0,
        }
    }

    /// 窗口边界重置：**只清窗口量**，累计量（`total_searches` / `window_seq` / `tick_seq`）保留。
    fn reset_window(&mut self) {
        let total_searches = self.total_searches;
        let window_seq = self.window_seq;
        let tick_seq = self.tick_seq;
        *self = Self::new();
        self.total_searches = total_searches;
        self.window_seq = window_seq;
        self.tick_seq = tick_seq;
    }

    /// 取一行报告；字段顺序/名称固定（报告机读）。
    ///
    /// 口径（报告必须照抄）：
    /// - `clock_ms` = 世界时钟（`AoiParams.clock_ms`，同一时刻量）；
    /// - `window_seq` / `tick_seq` = **本线程**已输出窗口序号 / 累计 tick 序号（均 1 起）；
    /// - `ticks` = 本窗口 tick 数（正常 = `AOI_STATS_REPORT_TICKS`）；
    /// - `searches_in_window` = 本窗口搜索次数；`searches_total` = 本线程**跨窗口累计**（含本窗口）；
    /// - 自洽判据：相邻两行 `searches_in_window` 之和 == 后一行的 `searches_total` 增量。
    fn report_line(&self, clock_ms: i64, final_line: bool) -> String {
        let searches = self.searches;
        let ticks = self.window_ticks;
        let per_search = |n: u64| {
            if searches == 0 {
                0.0
            } else {
                n as f64 / searches as f64
            }
        };
        let per_tick = if ticks == 0 {
            0.0
        } else {
            searches as f64 / ticks as f64
        };
        let same_map_pct =
            |hist: &[u64; AOI_HIST_BUCKETS], pct: u32| aoi_hist_percentile(hist, pct).unwrap_or(0);
        let ns_max = self.ns_max;
        let ns_pct = |hist: &[u64; AOI_NS_BUCKETS], pct: u32| {
            aoi_percentile(hist, pct, |b| aoi_ns_bucket_upper(b).unwrap_or(ns_max)).unwrap_or(0)
        };
        let ns_avg = if self.searches == 0 {
            0.0
        } else {
            self.ns_sum as f64 / self.searches as f64
        };
        let final_marker = if final_line { "final=1 " } else { "" };
        // **口径标注**（opc-07 要求）：增量路径不遍历格子 ⇒ `cells_per_search` 恒 0，
        // 不得让读者把它读成「省了 97%」；`cand_per_search` 在增量下是复评数（touched）。
        let (mode, cells_sem, cand_sem) = aoi_mode_labels(aoi_search_mode());
        let line = format!(
            "[AOI_STATS] {final_marker}clock_ms={clock_ms} window_seq={} tick_seq={} ticks={ticks} searches_in_window={searches} searches_total={} searches_per_tick={per_tick:.2} cells_per_search={:.2} cand_per_search={:.2} vis_per_search={:.2} ns_bucket_ns={AOI_NS_BUCKET_NS} ns_avg={ns_avg:.1} ns_p50={} ns_p90={} ns_max={} same_map_p50={} same_map_p90={} same_map_avg={:.2} same_map_max={} mode={} cells_sem={} cand_sem={} fallback_first_search={} fallback_window_changed={} fallback_viewer_state_changed={} fallback_non_player={} fallback_total={}",
            self.window_seq,
            self.tick_seq,
            self.total_searches,
            per_search(self.cells),
            per_search(self.candidates),
            per_search(self.visible),
            ns_pct(&self.ns_hist, 50),
            ns_pct(&self.ns_hist, 90),
            self.ns_max,
            same_map_pct(&self.same_map_hist, 50),
            same_map_pct(&self.same_map_hist, 90),
            if self.same_map_count == 0 {
                0.0
            } else {
                self.same_map_sum as f64 / self.same_map_count as f64
            },
            self.same_map_max,
            mode,
            cells_sem,
            cand_sem,
            self.fb_first_search,
            self.fb_window_changed,
            self.fb_viewer_state_changed,
            self.fb_non_player,
            self.fb_first_search
                .saturating_add(self.fb_window_changed)
                .saturating_add(self.fb_viewer_state_changed)
                .saturating_add(self.fb_non_player),
        );
        // `[AOI_IDX]` 与 `[AOI_STATS]` **同一窗口、同一 `clock_ms`**（opc-07 要求）：
        // 无样本时不追加，保持既有行格式逐字不变。
        match self.idx_report_line(clock_ms, final_marker) {
            Some(idx) => format!("{line}\n{idx}"),
            None => line,
        }
    }

    /// `[AOI_IDX]` 行：索引维护段（tick 相）单列，**不计入** `ns_*`。
    ///
    /// 口径：tick 相 = 快照重建 + 状态指纹计算 + feed 派生 + 索引维护；桶宽与 `ns_*` 相同
    /// （`AOI_NS_BUCKET_NS` 线性桶）。无样本返回 `None`。
    fn idx_report_line(&self, clock_ms: i64, final_marker: &str) -> Option<String> {
        if self.idx_count == 0 {
            return None;
        }
        let idx_max = self.idx_max;
        let pct = |hist: &[u64; AOI_NS_BUCKETS], p: u32| {
            aoi_percentile(hist, p, |b| aoi_ns_bucket_upper(b).unwrap_or(idx_max)).unwrap_or(0)
        };
        let avg = self.idx_sum as f64 / self.idx_count as f64;
        let snap_avg = self.idx_snap_sum as f64 / self.idx_count as f64;
        let feed_avg = self.idx_feed_sum as f64 / self.idx_count as f64;
        let wdiff_avg = if self.idx_wdiff_count == 0 {
            0.0
        } else {
            self.idx_wdiff_sum as f64 / self.idx_wdiff_count as f64
        };
        Some(format!(
            "[AOI_IDX] {final_marker}clock_ms={clock_ms} window_seq={} tick_seq={} idx_count={} idx_bucket_ns={AOI_NS_BUCKET_NS} idx_avg={avg:.1} idx_p50={} idx_p90={} idx_max={idx_max} idx_snap_avg={snap_avg:.1} idx_feed_avg={feed_avg:.1} idx_wdiff_count={} idx_wdiff_avg={wdiff_avg:.1}",
            self.window_seq,
            self.tick_seq,
            self.idx_count,
            pct(&self.idx_hist, 50),
            pct(&self.idx_hist, 90),
            self.idx_wdiff_count,
        ))
    }
}

/// 环境门的进程级缓存（首次调用时读一次 `MIR2_AOI_STATS`）。
static AOI_STATS_ENV_ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

thread_local! {
    /// 本线程窗口累计（关闭态不触碰）。
    static AOI_STATS_STATE: std::cell::RefCell<AoiStatsState> =
        const { std::cell::RefCell::new(AoiStatsState::new()) };
    /// **测试专用**开关覆盖（`None` = 走环境门缓存）。
    #[cfg(test)]
    static AOI_STATS_TEST_OVERRIDE: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
    /// **测试专用**时钟调用计数（证明关闭态根本没取 `Instant`）。
    #[cfg(test)]
    static AOI_STATS_CLOCK_CALLS: std::cell::Cell<u64> =
        const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// 测试专用：最近一次扫描实际遍历过的 `cell_obj_id`（**过滤前**的候选全集）。
    static AOI_LAST_SCAN_UNIVERSE: std::cell::RefCell<Vec<i32>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// 测试专用：是否开启 universe 捕获（关闭态零开销）。
    static AOI_UNIVERSE_CAPTURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn aoi_universe_capture_enabled() -> bool {
    AOI_UNIVERSE_CAPTURE.with(|c| c.get())
}

/// 测试专用：打开/关闭 universe 捕获。
#[cfg(test)]
pub(crate) fn aoi_universe_capture_set(enabled: bool) {
    AOI_UNIVERSE_CAPTURE.with(|c| c.set(enabled));
}

/// 测试专用：读最近一次扫描的候选全集（**未排序**，按遍历顺序）。
#[cfg(test)]
pub(crate) fn aoi_last_scan_universe() -> Vec<i32> {
    AOI_LAST_SCAN_UNIVERSE.with(|c| c.borrow().clone())
}

/// 环境值口径：只有先去空白后等于 `"1"` 才开启。
fn aoi_stats_env_enabled(value: Option<&str>) -> bool {
    matches!(value, Some(v) if v.trim() == "1")
}

/// 开关判断（**最外层**，每次搜索/tick 先过这里）：关闭态不取时钟、不写线程局部。
#[inline]
fn aoi_stats_enabled() -> bool {
    #[cfg(test)]
    {
        if let Some(overridden) = AOI_STATS_TEST_OVERRIDE.with(|cell| cell.get()) {
            return overridden;
        }
    }
    *AOI_STATS_ENV_ENABLED
        .get_or_init(|| aoi_stats_env_enabled(std::env::var(ENV_AOI_STATS).ok().as_deref()))
}

/// 遥测路径上唯一的时钟入口（测试构建里顺带数调用次数）。
#[inline]
fn aoi_stats_clock_now() -> std::time::Instant {
    #[cfg(test)]
    {
        AOI_STATS_CLOCK_CALLS.with(|cell| cell.set(cell.get().wrapping_add(1)));
    }
    std::time::Instant::now()
}

/// 每趟搜索起点；关闭态 `None`（**不取 `Instant`**）。
#[inline]
fn aoi_stats_search_begin() -> Option<std::time::Instant> {
    aoi_stats_enabled().then(aoi_stats_clock_now)
}

/// 记一趟搜索（只在起点为 `Some` 时调用）。
fn aoi_stats_record_search(
    start: std::time::Instant,
    cells: u64,
    candidates: u64,
    visible: u64,
    removed: u64,
) {
    // 终点也走计数包装：每趟搜索恰好两次时钟调用（起/止）。
    let ns = aoi_stats_clock_now()
        .duration_since(start)
        .as_nanos()
        .min(u128::from(u64::MAX)) as u64;
    AOI_STATS_STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.searches = state.searches.saturating_add(1);
        state.cells = state.cells.saturating_add(cells);
        state.candidates = state.candidates.saturating_add(candidates);
        state.visible = state.visible.saturating_add(visible);
        state.removed = state.removed.saturating_add(removed);
        state.ns_max = state.ns_max.max(ns);
        state.ns_sum = state.ns_sum.saturating_add(ns);
        let bucket = aoi_ns_bucket(ns);
        state.ns_hist[bucket] = state.ns_hist[bucket].saturating_add(1);
    });
}

/// 索引段起点（与 ns 遥测同门：只有 `MIR2_AOI_STATS=1` 才取时钟；关闭态零成本）。
#[inline]
fn aoi_idx_begin() -> Option<std::time::Instant> {
    aoi_stats_enabled().then(aoi_stats_clock_now)
}

/// 记一段索引维护（tick 相）。口径见 [`AoiStatsState::idx_report_line`]。
fn aoi_idx_record(start: std::time::Instant) {
    let ns = aoi_stats_clock_now()
        .duration_since(start)
        .as_nanos()
        .min(u128::from(u64::MAX)) as u64;
    AOI_STATS_STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.idx_count = state.idx_count.saturating_add(1);
        state.idx_sum = state.idx_sum.saturating_add(ns);
        state.idx_max = state.idx_max.max(ns);
        let bucket = aoi_ns_bucket(ns);
        state.idx_hist[bucket] = state.idx_hist[bucket].saturating_add(1);
    });
}

/// 索引段子相（第 3 步 / opc-07 第 5 条）：成本结构分四段看——快照与状态指纹、
/// feed 派生与派发、窗口差分、其余（注册/注销等）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AoiIdxPhase {
    /// 实体口径快照重建 + 谓词相关状态指纹计算。
    Snapshot,
    /// `derive_aoi_change_feed` + 受影响观察者派发 + 离开者注销。
    Feed,
    /// 观察者移动/ViewRange 变化的窗口差分（覆盖表差集 + 进出格实体枚举）。
    WindowDiff,
}

/// 记一段子相耗时（只在 `MIR2_AOI_STATS=1` 时调用；不改变 `idx_*` 总样本口径）。
fn aoi_idx_record_phase(phase: AoiIdxPhase, start: std::time::Instant) {
    let ns = aoi_stats_clock_now()
        .duration_since(start)
        .as_nanos()
        .min(u128::from(u64::MAX)) as u64;
    AOI_STATS_STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        match phase {
            AoiIdxPhase::Snapshot => state.idx_snap_sum = state.idx_snap_sum.saturating_add(ns),
            AoiIdxPhase::Feed => state.idx_feed_sum = state.idx_feed_sum.saturating_add(ns),
            AoiIdxPhase::WindowDiff => {
                state.idx_wdiff_sum = state.idx_wdiff_sum.saturating_add(ns);
                state.idx_wdiff_count = state.idx_wdiff_count.saturating_add(1);
            }
        }
    });
}

/// **进程退出时的终值行**（opc-07 要求）：窗口未满也强制出一行，`final=1` 标记。
///
/// 线程局部 ⇒ 必须由**世界线程**在退出前调用；其它线程调用只会看到自己的空窗口（返回 `None`）。
#[must_use]
pub fn aoi_stats_final_line(clock_ms: i64) -> Option<String> {
    if !aoi_stats_enabled() {
        return None;
    }
    AOI_STATS_STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        if state.window_ticks == 0 {
            return None;
        }
        state.window_seq = state.window_seq.saturating_add(1);
        state.total_searches = state.total_searches.saturating_add(state.searches);
        let line = state.report_line(clock_ms, true);
        state.reset_window();
        Some(line)
    })
}

/// **A43l**：回退分类（纯观察；与 `AoiIncremental::counters` 的四支一一对应）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AoiFallbackKind {
    FirstSearch,
    WindowChanged,
    ViewerStateChanged,
    NonPlayer,
}

/// **A43l**：把一次回退记进**本窗口的行**（关闭态直接返回，不写线程局部）。
fn aoi_stats_note_fallback(kind: AoiFallbackKind) {
    if !aoi_stats_enabled() {
        return;
    }
    AOI_STATS_STATE.with(|cell| {
        note_fallback_on(&mut cell.borrow_mut(), kind);
    });
}

/// **A43l**：把一次回退记进给定状态的纯函数（单测直接调，不依赖 env 开关）。
fn note_fallback_on(state: &mut AoiStatsState, kind: AoiFallbackKind) {
    match kind {
        AoiFallbackKind::FirstSearch => state.fb_first_search += 1,
        AoiFallbackKind::WindowChanged => state.fb_window_changed += 1,
        AoiFallbackKind::ViewerStateChanged => state.fb_viewer_state_changed += 1,
        AoiFallbackKind::NonPlayer => state.fb_non_player += 1,
    }
}

/// 每个 `OutputAoi` tick 调用一次：累计分布；到窗口边界返回一行待打印文本并清零。
/// 关闭态直接返回 `None`（**不写线程局部、不消费迭代器**）。
fn aoi_stats_tick(clock_ms: i64, map_entity_counts: impl Iterator<Item = u64>) -> Option<String> {
    if !aoi_stats_enabled() {
        return None;
    }
    let report_ticks = aoi_stats_report_ticks();
    let mut line = None;
    AOI_STATS_STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.window_ticks = state.window_ticks.saturating_add(1);
        state.tick_seq = state.tick_seq.saturating_add(1);
        for count in map_entity_counts {
            if count == 0 {
                continue; // 空图无信息量，不进入分布
            }
            state.same_map_sum = state.same_map_sum.saturating_add(count);
            state.same_map_count = state.same_map_count.saturating_add(1);
            let bucket = aoi_hist_bucket(count);
            state.same_map_hist[bucket] = state.same_map_hist[bucket].saturating_add(1);
            state.same_map_max = state.same_map_max.max(count);
        }
        if state.window_ticks >= report_ticks {
            state.window_seq = state.window_seq.saturating_add(1);
            // 先把本窗口计入累计，再出行（行里的 total 含本窗口）。
            state.total_searches = state.total_searches.saturating_add(state.searches);
            line = Some(state.report_line(clock_ms, false));
            state.reset_window();
        }
    });
    line
}

#[cfg(test)]
fn aoi_stats_reset_for_test() {
    AOI_STATS_STATE.with(|cell| *cell.borrow_mut() = AoiStatsState::new());
    AOI_STATS_CLOCK_CALLS.with(|cell| cell.set(0));
}

#[cfg(test)]
fn aoi_stats_snapshot_for_test() -> AoiStatsState {
    AOI_STATS_STATE.with(|cell| cell.borrow().clone())
}

#[cfg(test)]
fn aoi_stats_clock_calls_for_test() -> u64 {
    AOI_STATS_CLOCK_CALLS.with(|cell| cell.get())
}

/// RAII 测试开关：`Drop` 时恢复 `None` 并清零，保证同线程后续测试不受影响。
#[cfg(test)]
struct AoiStatsTestGuard;

#[cfg(test)]
impl AoiStatsTestGuard {
    fn enabled() -> Self {
        Self::set(true)
    }

    fn disabled() -> Self {
        Self::set(false)
    }

    fn set(enabled: bool) -> Self {
        AOI_STATS_TEST_OVERRIDE.with(|cell| cell.set(Some(enabled)));
        aoi_stats_reset_for_test();
        Self
    }
}

#[cfg(test)]
impl Drop for AoiStatsTestGuard {
    fn drop(&mut self) {
        AOI_STATS_TEST_OVERRIDE.with(|cell| cell.set(None));
        aoi_stats_reset_for_test();
    }
}

// ===================== AOI 增量变更馈送（phase 2 契约，卡 openmir2-aoi-incremental） =====================
//
// 增量可见集维护需要**变更事件**：实体跨格、进入/离开世界（或换图）。本结构是 tick 边界上
// 「移动/生命周期系统 → AOI 索引」的唯一接缝，**第一步只定契约**（保守馈送：本 tick 位置或
// 存在性变过的实体全进 feed），不做批量化/缓存优化——语义先拿证，优化另起提交。
//
// 注意：`moved` 只记**跨格**（格坐标变化）；同格内微动不影响可见关系，不产生条目。

/// 实体的格坐标（地图格，不是像素坐标）。
pub type AoiCell = (i32, i32);

/// tick 边界的位置/存在性快照：`id -> 格坐标`（**只收参与世界/存活的实体**）。
///
/// 用 `BTreeMap` 而不是 `HashMap`：迭代顺序确定 ⇒ 派生出的 feed 顺序也确定（差分可复现）。
pub type AoiCellSnapshot = std::collections::BTreeMap<i32, AoiCell>;

/// 与 legacy 扫描**同源**的世界快照：遍历地图格子里所有 `actor_object` 对象
/// （Ghost / 刚死未清 也在内——它们同样是 legacy 候选集的一部分）。
///
/// **对齐判据**（卡 `openmir2-aoi-incremental`，opc-07 要求）：派生 feed 的输入全集必须与
/// legacy 每 tick 实际遍历的候选集相等；否则两侧在解不同的问题，差分绿了也不证明等价。
#[must_use]
pub fn aoi_snapshot_from_map(map: &MapGrid) -> AoiCellSnapshot {
    let mut snap = AoiCellSnapshot::new();
    for x in 0..map.width {
        for y in 0..map.height {
            let (cell, ok) = map.get_cell_info(x, y);
            if !ok {
                continue;
            }
            for obj in &cell.obj_list {
                if obj.actor_object {
                    snap.insert(obj.cell_obj_id, (x, y));
                }
            }
        }
    }
    snap
}

/// **派生 feed**（opc-07 定稿的第一步口径）：由相邻两个 tick 的快照比对得出，
/// 完备性**由构造保证**——不依赖任何调用方"记得喂事件"。
///
/// 语义：
/// - 新出现的 id ⇒ `entered`；
/// - 消失的 id ⇒ `left`；
/// - 两 tick 都在且格坐标变化 ⇒ `moved(id, 旧格, 新格)`；
/// - 同格微动**不产生**条目（不影响可见关系）。
#[must_use]
pub fn derive_aoi_change_feed(prev: &AoiCellSnapshot, curr: &AoiCellSnapshot) -> AoiChangeFeed {
    let mut feed = AoiChangeFeed::default();
    for (id, curr_cell) in curr {
        match prev.get(id) {
            None => feed.entered.push(*id),
            Some(prev_cell) => {
                if prev_cell != curr_cell {
                    feed.moved.push((*id, *prev_cell, *curr_cell));
                }
            }
        }
    }
    for id in prev.keys() {
        if !curr.contains_key(id) {
            feed.left.push(*id);
        }
    }
    feed
}

/// 一个 tick 的 AOI 变更馈送。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AoiChangeFeed {
    /// 跨格移动：`(id, 旧格, 新格)`。
    pub moved: Vec<(i32, AoiCell, AoiCell)>,
    /// 进入世界/进入某图。
    pub entered: Vec<i32>,
    /// 离开世界/离开某图。
    pub left: Vec<i32>,
}

impl AoiChangeFeed {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.moved.is_empty() && self.entered.is_empty() && self.left.is_empty()
    }

    pub fn clear(&mut self) {
        self.moved.clear();
        self.entered.clear();
        self.left.clear();
    }

    /// 总变更条数（日志/仪器用）。
    #[must_use]
    pub fn len(&self) -> usize {
        self.moved.len() + self.entered.len() + self.left.len()
    }
}

// ===================== AOI 增量可见集（phase 2；卡 openmir2-aoi-incremental） =====================
//
// 设计：`docs/designs/aoi-phase2-design.md` §3 / `docs/designs/aoi-phase2-impl-handoff.md` §六。
//
// 触发面：
// - `entered` / `left`：新进/消失（派生 feed）；
// - `moved`（跨格）：受影响观察者 = `cell_viewers[旧格] ∪ cell_viewers[新格]`，逐实体复评；
// - 状态指纹变化（Ghost/Death/…/格内微动）：两 tick 都在的实体逐实体复评；
// - 观察者移动 / ViewRange 变化：**窗口差分**（只重扫进/出新窗口的格子），一次平移超过
//   `AOI_WINDOW_DIFF_MAX_SHIFT` 格才整扫兜底。
//
// 性能口径（4k 两轮实测后重写，2026-11-19）：
// - 观察者相**不再每趟重建/排序全量可见集**：成员表缓存（`visible_set`）、`view_updates`
//   只在「怪物 + 距离门内」的小集合上排序、`is_visible_active` 直接读 tick 快照指纹；
// - tick 相按**实体集合**重建快照（O(实体)），容器用 `HashMap` + 双缓冲复用容量；
// - 可见性判断一律复用 [`aoi_visible_predicate`]（两侧同源），不另写过滤链。
//
// 等价目标：与 `search_view_range_with_updates` 的可观测面**逐项一致**——有序可见集、离开集
// （含 `FixedHideMode/Ghost` 守卫）、`view_updates` 顺序、条目 `VisibleFlag`、`is_visible_active`。

use std::collections::{BTreeSet, HashMap, HashSet};

/// 谓词相关状态指纹（**字段写死**，逐项对应过滤链与投递段读到的字段；任何一项变化都必须触发复评）。
///
/// 为什么需要它：派生 feed 只记录「格子坐标变化」，而 `Ghost`/`Death`/`Invisible`/`FixedHideMode`/
/// `ObMode`/`Master`/`Race`/坐标微动都会**不换格**地改变可见性——不把这些折算成 touched，
/// `state_toggle` 矩阵与含 ghost 操作的 fuzz 会与 legacy 分歧。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AoiEntityKey {
    /// `!other.invisible`（过滤链第一组）
    invisible: bool,
    /// `!other.ghost`
    ghost: bool,
    /// `!other.fixed_hide_mode`
    fixed_hide_mode: bool,
    /// `!other.ob_mode`
    ob_mode: bool,
    /// 非玩家观察者的 `!other.death` 门
    death: bool,
    /// `other.master.is_some()`（过滤链两支 + `IsVisibleActive`）
    has_master: bool,
    /// `other.race == ACTOR_RACE_PLAY` 支
    race: u8,
    /// 主人距离门 `|dx|<=3` 与投递距离门（**格内微动也会变**）
    x: i32,
    /// 同 `x`
    y: i32,
    /// 投递距离门 `span = viewer.view_range - other.view_range`
    view_range: i32,
}

impl AoiEntityKey {
    fn of(e: &EntityRef<'_>) -> Self {
        Self {
            invisible: e.invisible,
            ghost: e.ghost,
            fixed_hide_mode: e.fixed_hide_mode,
            ob_mode: e.ob_mode,
            death: e.death,
            has_master: e.master.is_some(),
            race: e.race,
            x: e.x,
            y: e.y,
            view_range: e.view_range,
        }
    }
}

/// tick 快照里每个实体的记录（格坐标 + 谓词相关指纹 + 格内序）。
///
/// **合并成一张表**（4k 实测：原先 `id->cell` 与 `id->meta` 两张表，每实体两次 HashMap 插入
/// ≈ 每 tick 0.7ms；合表后一次插入即可，feed 与复评都从同一条记录取）。
#[derive(Clone, Copy, Debug)]
struct AoiEntityMeta {
    /// 实体所在格（= 当前坐标；legacy 候选全集按格子枚举）
    cell: AoiCell,
    /// 谓词相关状态指纹
    key: AoiEntityKey,
    /// 格子登记类型（`PlayObject.SearchViewRange` 投递段的 `CellType == Monster` 门）
    cell_type: CellType,
    /// 在格子 `obj_list` 里的下标（扫描序：x 外层升序、y 内层升序、同格按下标）
    pos: usize,
}

impl AoiEntityMeta {
    /// **状态等价**：`pos` 只参与排序，不算状态变化（同格新增/删除会让其余对象下标整体平移）。
    fn state_eq(&self, other: &Self) -> bool {
        self.key == other.key && self.cell_type == other.cell_type
    }
}

/// 观察者自身指纹（窗口矩形 + 过滤链里读到的观察者字段）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AoiViewerKey {
    cx: i32,
    cy: i32,
    view_range: i32,
    is_play: bool,
    has_master: bool,
    nasty: bool,
    want_ref: bool,
}

impl AoiViewerKey {
    fn of(e: &EntityRef<'_>) -> Self {
        Self {
            cx: e.x,
            cy: e.y,
            view_range: e.view_range,
            is_play: e.race == ACTOR_RACE_PLAY,
            has_master: e.master.is_some(),
            nasty: e.nasty_mode,
            want_ref: e.want_ref_msg,
        }
    }
}

/// 增量路径执行统计（opc-07 要求：证明增量确实被执行，而不是所有用例都回退成 legacy-vs-legacy）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AoiIncCounters {
    /// 真正走增量复评的搜索次数（**必须 ≥ 1** 才证明对拍有意义）。
    pub inc_path_used: u64,
    /// 回退原因①：该观察者首次搜索（窗口覆盖尚未注册）。
    pub fallback_first_search: u64,
    /// 回退原因②：窗口一次平移超过 `AOI_WINDOW_DIFF_MAX_SHIFT`（整扫兜底）。
    /// 阈值内的移动/ViewRange 变化走窗口差分，计入 `inc_path_used`。
    pub fallback_window_changed: u64,
    /// 回退原因③：观察者自身谓词相关字段变化（race/master/nasty/want_ref）。
    pub fallback_viewer_state_changed: u64,
    /// 回退原因④：非玩家观察者（保留 legacy 的 60s 过期副作用）。
    pub fallback_non_player: u64,
    /// 观察者不在 store（与 legacy 的早退同形）。
    pub viewer_missing: u64,
    /// 增量入口收到的总搜索数（含回退与观察者缺失）——`inc_rate` 的分母。
    pub searches_total: u64,
}

impl AoiIncCounters {
    /// 回退总次数。
    #[must_use]
    pub fn fallback_total(&self) -> u64 {
        self.fallback_first_search
            .saturating_add(self.fallback_window_changed)
            .saturating_add(self.fallback_viewer_state_changed)
            .saturating_add(self.fallback_non_player)
    }

    /// 增量覆盖率 `inc_used / searches_total`（回退率高 ⇒ 增量没有收益）。
    #[must_use]
    pub fn inc_rate(&self) -> f64 {
        if self.searches_total == 0 {
            0.0
        } else {
            self.inc_path_used as f64 / self.searches_total as f64
        }
    }

    /// 合并多个图的状态（生产行按窗口汇总用）。
    fn merge(&mut self, other: &Self) {
        self.inc_path_used = self.inc_path_used.saturating_add(other.inc_path_used);
        self.fallback_first_search = self
            .fallback_first_search
            .saturating_add(other.fallback_first_search);
        self.fallback_window_changed = self
            .fallback_window_changed
            .saturating_add(other.fallback_window_changed);
        self.fallback_viewer_state_changed = self
            .fallback_viewer_state_changed
            .saturating_add(other.fallback_viewer_state_changed);
        self.fallback_non_player = self
            .fallback_non_player
            .saturating_add(other.fallback_non_player);
        self.viewer_missing = self.viewer_missing.saturating_add(other.viewer_missing);
        self.searches_total = self.searches_total.saturating_add(other.searches_total);
    }

    /// 单行描述（测试 `[AOI_INC]` / `[AOI_MATRIX]` 行直接嵌入）。
    #[must_use]
    pub fn describe(&self) -> String {
        format!(
            "inc_used={} searches_total={} inc_rate={:.3} fallback(first={} window={} viewer_state={} non_player={} missing={})",
            self.inc_path_used,
            self.searches_total,
            self.inc_rate(),
            self.fallback_first_search,
            self.fallback_window_changed,
            self.fallback_viewer_state_changed,
            self.fallback_non_player,
            self.viewer_missing,
        )
    }
}

/// 观察者窗口一次平移超过该格数（切比雪夫距离）就整扫兜底。
///
/// 理由：窗口差分的成本 ≈ 新旧矩形对称差内的格子数 + 格内实体数；平移 `s` 格时要枚举的
/// 条带约 `2*s*(2R+1)` 格（R=12、s=4 时已占窗口约 29%，R=5 时约 60%），再大就不比整窗
/// 便宜；而瞬移/回城/大跳本来就偶发，整扫也更容易验证。阈值内一律走差分（默认 4）。
const AOI_WINDOW_DIFF_MAX_SHIFT: i32 = 4;

/// 每图一份的增量索引（`AoiScratch.incremental[map_id]`，跨 tick 复用）。
///
/// **类型隔离**：legacy 路径不持有本结构；开关只决定 `output_aoi_system` 调哪条路径。
///
/// 容器选择：**顺序无语义的容器一律 `HashMap`/`HashSet`**（4k 实测 BTreeMap 的插入/查找
/// 常数是这里的瓶颈）；需要确定性顺序的只有 feed 的产出，它按入口给的 `ids` 顺序生成。
#[derive(Default)]
pub struct AoiIncremental {
    /// `cell -> 窗口覆盖该格的观察者集合`（只含已注册的**玩家**观察者；非玩家恒回退 legacy）。
    cell_viewers: HashMap<AoiCell, HashSet<i32>>,
    /// 上一次处理过的 tick 的快照（`id -> 记录`）：派生 feed 与逐实体复评的唯一输入。
    last_entity: HashMap<i32, AoiEntityMeta>,
    /// 上一次快照里**成功入册**的 id 顺序（= 入口 `ids` 顺序；`left` 判定按它扫）。
    last_ids: Vec<i32>,
    /// 同 tick 的 `非空格子 -> 实体列表`（窗口差分「新进入窗口的格子」按格枚举实体用）。
    last_by_grid: HashMap<AoiCell, Vec<i32>>,
    /// 双缓冲（复用 HashMap/Vec 容量，避免每 tick 重建分配）。
    spare_entity: HashMap<i32, AoiEntityMeta>,
    spare_by_grid: HashMap<AoiCell, Vec<i32>>,
    /// `观察者 -> 待复评实体`（跨 tick 累积；到该观察者搜索门到期那一趟才生效，
    /// 保证 `SearchTime` 门时点与 legacy 相同）。
    pending: HashMap<i32, HashSet<i32>>,
    /// 已注册观察者的窗口/自身指纹（未注册 = 首搜未发生 ⇒ 整条回退全量扫）。
    viewer_reg: HashMap<i32, AoiViewerKey>,
    /// **缓存成员表**：观察者当前可见集（与 `visible_actors` 同步维护，回退时标脏重建）。
    /// 增量 gate 用它做 O(1) 成员判定，不再每趟从 `visible_actors` 重建 `BTreeSet`。
    visible_set: HashMap<i32, HashSet<i32>>,
    /// 需要从 `visible_actors` 重建成员表的观察者（首搜/回退/整扫之后）。
    visible_dirty: HashSet<i32>,
    /// 本 tick 已处理的时钟（懒触发：一图一 tick 至多一次）。
    tick_ms: Option<i64>,
    /// 本 tick 内是否有非玩家观察者的 legacy 全量扫（会在快照之后从格子里摘过期对象）；
    /// 只有它为真时，玩家的增量 gate 才需要回查「可见集成员是否仍登记在格子里」。
    pruned_after_snapshot: bool,
    /// 增量/回退计数。
    counters: AoiIncCounters,
    /// 测试专用：每观察者累计复评条数——证明 `moved` 只通知 `cell_viewers[旧格] ∪ [新格]`
    /// 的覆盖者（第三格观察者必须为 0；「通知所有观察者」的保守实现会让它变正）。
    #[cfg(test)]
    pub(crate) touched_per_viewer: HashMap<i32, u64>,
}

/// 快速派生 feed：语义与 [`derive_aoi_change_feed`] 完全相同（`entered`/`left`/`moved`），
/// 但用 `HashMap` + 入口 `ids` 顺序，**不做 O(n log n) 的 BTreeMap 重建**。
///
/// 顺序约定：`entered` / `moved` 按 `ids` 顺序；`left` 按 `prev_ids` 顺序。
fn derive_feed_fast(
    prev: &HashMap<i32, AoiEntityMeta>,
    prev_ids: &[i32],
    curr: &HashMap<i32, AoiEntityMeta>,
    ids: &[i32],
) -> AoiChangeFeed {
    let mut feed = AoiChangeFeed::default();
    for &id in ids {
        let Some(cur) = curr.get(&id) else { continue };
        match prev.get(&id) {
            None => feed.entered.push(id),
            Some(old) if old.cell != cur.cell => feed.moved.push((id, old.cell, cur.cell)),
            _ => {}
        }
    }
    for &id in prev_ids {
        if !curr.contains_key(&id) {
            feed.left.push(id);
        }
    }
    feed
}

impl AoiIncremental {
    /// 计数器快照（测试与报告用）。
    #[must_use]
    pub fn counters(&self) -> AoiIncCounters {
        self.counters
    }

    /// 测试专用：某观察者累计复评条数。
    #[cfg(test)]
    pub(crate) fn touched_for_test(&self, viewer: i32) -> u64 {
        self.touched_per_viewer.get(&viewer).copied().unwrap_or(0)
    }

    /// 测试专用：本 tick 快照里的实体 id（**实体集合口径**），用于与
    /// [`aoi_snapshot_from_map`]（格子口径）对齐。
    #[cfg(test)]
    pub(crate) fn snapshot_ids_for_test(&self) -> Vec<i32> {
        let mut ids: Vec<i32> = self.last_entity.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// tick 相（懒触发）：重建**实体口径**快照 → 派生 feed → 把「受影响实体」派给覆盖其格子的观察者。
    ///
    /// 快照源 = `ids`（本图实体集合），复杂度 **O(实体)**；每个 id 只做一次 `store.get` 取
    /// 状态指纹，再核对它确实登记在 `(x, y)` 格的 `obj_list` 里（legacy 的候选全集是格子里的
    /// `actor_object`，只在 store 里、没进格子的实体不是候选）。
    fn begin_tick<S: AoiStore>(&mut self, map: &MapGrid, store: &S, ids: &[i32], now_ms: i64) {
        if self.tick_ms == Some(now_ms) {
            return;
        }
        self.tick_ms = Some(now_ms);
        self.pruned_after_snapshot = false;
        let idx_start = aoi_idx_begin();
        let snap_start = idx_start;
        // 双缓冲：复用上一代容器的容量（clear 保留 capacity）。
        let mut curr = std::mem::take(&mut self.spare_entity);
        curr.clear();
        curr.reserve(ids.len());
        // `by_grid` 的内层 `Vec` 也复用（只清空、不丢容量），空格在收尾统一摘掉。
        let mut by_grid = std::mem::take(&mut self.spare_by_grid);
        for v in by_grid.values_mut() {
            v.clear();
        }
        let mut curr_ids: Vec<i32> = Vec::with_capacity(ids.len());
        for &id in ids {
            let Some(e) = store.get(id) else { continue };
            let (cell, ok) = map.get_cell_info(e.x, e.y);
            if !ok {
                continue;
            }
            let Some(pos) = cell
                .obj_list
                .iter()
                .position(|o| o.actor_object && o.cell_obj_id == id)
            else {
                continue;
            };
            let cell_type = cell.obj_list[pos].cell_type;
            curr_ids.push(id);
            by_grid.entry((e.x, e.y)).or_default().push(id);
            curr.insert(
                id,
                AoiEntityMeta {
                    cell: (e.x, e.y),
                    key: AoiEntityKey::of(&e),
                    cell_type,
                    pos,
                },
            );
        }
        by_grid.retain(|_, v| !v.is_empty());
        if let Some(start) = snap_start {
            aoi_idx_record_phase(AoiIdxPhase::Snapshot, start);
        }
        let feed_start = aoi_idx_begin();
        let feed = derive_feed_fast(&self.last_entity, &self.last_ids, &curr, &curr_ids);
        let mut touched: Vec<(i32, AoiCell)> = Vec::new();
        for id in &feed.entered {
            if let Some(m) = curr.get(id) {
                touched.push((*id, m.cell));
            }
        }
        for id in &feed.left {
            if let Some(m) = self.last_entity.get(id) {
                touched.push((*id, m.cell));
            }
        }
        for (id, old, new) in &feed.moved {
            // 跨格移动：受影响观察者 = 旧格 ∪ 新格的覆盖者，**逐实体**复评——
            // 旧窗口的观察者在其 gate 掉出可见集，新窗口的观察者按扫描序加入。
            touched.push((*id, *old));
            touched.push((*id, *new));
        }
        // 状态指纹变化（Ghost/Death/Invisible/坐标微动/格子类型…）没有格子层面的 feed，
        // 必须单独折算成 touched；否则 matrix ④ state_toggle 与 fuzz 的 ghost 开关必红。
        //
        // **只覆盖两 tick 都在的实体**（`is_some_and`）：新进/消失由 `entered` / `left` 两支
        // 负责——否则那两支会被这里兜住变成死代码，删掉也全绿（触发牙失效）。
        for &id in &curr_ids {
            let Some(meta) = curr.get(&id) else {
                continue;
            };
            if self.last_entity.get(&id).is_some_and(|m| !m.state_eq(meta)) {
                touched.push((id, meta.cell));
            }
        }
        for (id, cell) in touched {
            let Some(viewers) = self.cell_viewers.get(&cell) else {
                continue;
            };
            for viewer in viewers {
                self.pending.entry(*viewer).or_default().insert(id);
            }
        }
        // 离开整张图的已注册观察者：注销覆盖（否则陈旧覆盖会持续往 pending 里塞更新）。
        for id in &feed.left {
            self.unregister(*id);
        }
        self.spare_entity = std::mem::replace(&mut self.last_entity, curr);
        self.spare_by_grid = std::mem::replace(&mut self.last_by_grid, by_grid);
        self.last_ids = curr_ids;
        if let Some(start) = feed_start {
            aoi_idx_record_phase(AoiIdxPhase::Feed, start);
        }
        if let Some(start) = idx_start {
            aoi_idx_record(start);
        }
    }

    /// 把观察者加入窗口覆盖的每格。
    fn cover(&mut self, viewer: i32, key: AoiViewerKey) {
        for x in (key.cx - key.view_range)..=(key.cx + key.view_range) {
            for y in (key.cy - key.view_range)..=(key.cy + key.view_range) {
                self.cell_viewers.entry((x, y)).or_default().insert(viewer);
            }
        }
    }

    /// 从窗口覆盖的每格摘除观察者（空格顺手删表项，避免空集合常驻）。
    fn uncover(&mut self, viewer: i32, key: AoiViewerKey) {
        for x in (key.cx - key.view_range)..=(key.cx + key.view_range) {
            for y in (key.cy - key.view_range)..=(key.cy + key.view_range) {
                let cell = (x, y);
                let empty = match self.cell_viewers.get_mut(&cell) {
                    Some(set) => {
                        set.remove(&viewer);
                        set.is_empty()
                    }
                    None => false,
                };
                if empty {
                    self.cell_viewers.remove(&cell);
                }
            }
        }
    }

    /// 注册/刷新观察者窗口覆盖；清空其待复评集合（紧接着的全量扫已覆盖一切）。
    fn register(&mut self, viewer: i32, key: AoiViewerKey) {
        match self.viewer_reg.get(&viewer).copied() {
            Some(prev) if prev == key => {}
            Some(prev) => {
                self.uncover(viewer, prev);
                self.viewer_reg.insert(viewer, key);
                self.cover(viewer, key);
            }
            None => {
                self.viewer_reg.insert(viewer, key);
                self.cover(viewer, key);
            }
        }
        self.pending.remove(&viewer);
        // 缓存成员表与刚跑完的全量扫同步：标记脏，下一次 gate 从 `visible_actors` 重建。
        self.visible_dirty.insert(viewer);
    }

    /// 注销观察者（离开世界/换图/降级为非玩家）。
    fn unregister(&mut self, viewer: i32) {
        if let Some(prev) = self.viewer_reg.remove(&viewer) {
            self.uncover(viewer, prev);
        }
        self.pending.remove(&viewer);
        self.visible_set.remove(&viewer);
        self.visible_dirty.remove(&viewer);
    }

    /// 窗口差分（第 3 步）：观察者移动 / ViewRange 变化时**不再整扫全窗**。
    ///
    /// 只枚举新旧矩形的差集：
    /// - **离开新窗口**：可见集里落在新窗口外的实体塞进待复评集（gate 时判为不可见 ⇒ 移除），
    ///   同时把它从离开格的 `cell_viewers` 摘掉；
    /// - **进入新窗口**：把它加入新格的 `cell_viewers`，并把格内实体塞进待复评集
    ///   （gate 时按当前状态判定是否加入）；
    /// - **交集内实体不动**：玩家观察者的可见性谓词与观察者中心无关（`base_pass = viewer_is_play`，
    ///   `(viewer_is_play || !death)` 恒真），唯一与中心有关的 `view_updates` 距离门在每趟 gate
    ///   都按最终可见集全量重算，天然跟随新中心。
    ///
    /// `cell_viewers` 也只动差集（进入的格加我、离开的格删我），不做整窗重建。
    fn window_diff<S: AoiStore>(
        &mut self,
        viewer_id: i32,
        old: AoiViewerKey,
        new: AoiViewerKey,
        store: &S,
        pending: &mut HashSet<i32>,
    ) {
        let in_old = |x: i32, y: i32| {
            (x - old.cx).abs() <= old.view_range && (y - old.cy).abs() <= old.view_range
        };
        let in_new = |x: i32, y: i32| {
            (x - new.cx).abs() <= new.view_range && (y - new.cy).abs() <= new.view_range
        };
        // ① 可见集里已经离开新窗口的（含快照里已不存在的）→ 复评。
        if let Some(viewer) = store.get(viewer_id) {
            for v in viewer.visible_actors.iter() {
                match self.last_entity.get(&v.target).map(|m| m.cell) {
                    Some((x, y)) if in_new(x, y) => {}
                    _ => {
                        pending.insert(v.target);
                    }
                }
            }
        }
        // ② 离开新窗口的格子：只动覆盖表差集。
        for x in (old.cx - old.view_range)..=(old.cx + old.view_range) {
            for y in (old.cy - old.view_range)..=(old.cy + old.view_range) {
                if in_new(x, y) {
                    continue;
                }
                let cell = (x, y);
                let empty = match self.cell_viewers.get_mut(&cell) {
                    Some(set) => {
                        set.remove(&viewer_id);
                        set.is_empty()
                    }
                    None => false,
                };
                if empty {
                    self.cell_viewers.remove(&cell);
                }
            }
        }
        // ③ 进入新窗口的格子：加我 + 格内实体全部复评。
        for x in (new.cx - new.view_range)..=(new.cx + new.view_range) {
            for y in (new.cy - new.view_range)..=(new.cy + new.view_range) {
                if in_old(x, y) {
                    continue;
                }
                self.cell_viewers
                    .entry((x, y))
                    .or_default()
                    .insert(viewer_id);
                if let Some(ids) = self.last_by_grid.get(&(x, y)) {
                    for id in ids {
                        pending.insert(*id);
                    }
                }
            }
        }
    }

    /// 实体是否**仍登记**在它快照格子的 `obj_list` 里。
    ///
    /// 必要性：非玩家观察者的 legacy 全量扫会在**本 tick 内**把过期对象从格子里摘掉
    /// （`CELL_OBJECT_EXPIRE_MS`），而 tick 快照在那之前建立 ⇒ 玩家的增量 gate 必须回查格子，
    /// 否则过期对象会晚一整 tick 才离开可见集（与 legacy 不同）。
    fn in_cell(&self, map: &MapGrid, id: i32) -> bool {
        let Some(meta) = self.last_entity.get(&id) else {
            return false;
        };
        let (x, y) = meta.cell;
        let (cell, ok) = map.get_cell_info(x, y);
        ok && cell
            .obj_list
            .iter()
            .any(|o| o.actor_object && o.cell_obj_id == id)
    }

    /// 实体此刻对某观察者是否可见：窗口包含（闭区间）+ 格子登记 + [`aoi_visible_predicate`]。
    fn entity_visible<S: AoiStore>(
        &self,
        map: &MapGrid,
        store: &S,
        id: i32,
        key: &AoiViewerKey,
    ) -> bool {
        if !self.in_cell(map, id) {
            return false;
        }
        let Some(meta) = self.last_entity.get(&id) else {
            return false;
        };
        let (x, y) = meta.cell;
        if (x - key.cx).abs() > key.view_range || (y - key.cy).abs() > key.view_range {
            return false;
        }
        let Some(other) = store.get(id) else {
            return false;
        };
        aoi_visible_predicate(
            key.is_play,
            key.has_master,
            key.nasty,
            key.want_ref,
            key.cx,
            key.cy,
            &other,
        )
    }

    /// 扫描序键：x 外层升序、y 内层升序、同格按 `obj_list` 下标（tick 快照的当前值）。
    fn scan_key(&self, id: i32) -> (i32, i32, usize) {
        self.last_entity
            .get(&id)
            .map_or((i32::MAX, i32::MAX, usize::MAX), |m| {
                (m.cell.0, m.cell.1, m.pos)
            })
    }
}

/// 增量搜索入口（phase 2）。
///
/// `ids` = 本图实体集合（生产：`by_map[map_id]`；测试：`store.order_index()`），用来**按实体**
/// （而非按格子）重建 tick 快照。`state` 每图一份、跨 tick 复用。
///
/// 整条回退 legacy 全量扫（行为逐字节等价）的情形：观察者不在 store / 非玩家观察者 /
/// 首次搜索 / 观察者自身谓词相关字段变化 / 窗口一次平移超过 `AOI_WINDOW_DIFF_MAX_SHIFT`。
/// 其余窗口变化走**窗口差分**，不整扫。
pub fn search_view_range_incremental<S: AoiStore>(
    map: &mut MapGrid,
    store: &mut S,
    viewer_id: i32,
    now_ms: i64,
    ids: &[i32],
    state: &mut AoiIncremental,
) -> SearchViewRangeOutcome {
    state.counters.searches_total = state.counters.searches_total.saturating_add(1);
    // 离场标记维护（到期检查「还有人看得见吗」）。
    store.sweep_departure_marks(now_ms);
    state.begin_tick(map, store, ids, now_ms);
    let Some(viewer) = store.get(viewer_id) else {
        state.counters.viewer_missing = state.counters.viewer_missing.saturating_add(1);
        return SearchViewRangeOutcome::default();
    };
    let key = AoiViewerKey::of(&viewer);
    if !key.is_play {
        // 非玩家观察者：保留 legacy 的 60s 过期副作用 ⇒ 整条回退。
        // 该扫会在快照之后从格子里摘过期对象 ⇒ 本 tick 的玩家 gate 需回查格子成员。
        state.counters.fallback_non_player = state.counters.fallback_non_player.saturating_add(1);
        aoi_stats_note_fallback(AoiFallbackKind::NonPlayer);
        state.unregister(viewer_id);
        state.pruned_after_snapshot = true;
        return search_view_range_with_updates(map, store, viewer_id, now_ms);
    }
    match state.viewer_reg.get(&viewer_id).copied() {
        None => {
            state.counters.fallback_first_search =
                state.counters.fallback_first_search.saturating_add(1);
            aoi_stats_note_fallback(AoiFallbackKind::FirstSearch);
            let out = search_view_range_with_updates(map, store, viewer_id, now_ms);
            state.register(viewer_id, key);
            out
        }
        Some(reg) if reg == key => {
            // —— 增量路径 ——
            state.counters.inc_path_used = state.counters.inc_path_used.saturating_add(1);
            let stats_start = aoi_stats_search_begin();
            let (outcome, touched) = incremental_gate(map, store, viewer_id, &key, state, now_ms);
            if let Some(start) = stats_start {
                let visible = store
                    .get(viewer_id)
                    .map_or(0, |e| e.visible_actors.len() as u64);
                // 增量 gate 不遍历格子 ⇒ `cells = 0`；`candidates` = 本趟复评的 touched 数。
                // 行内另有 `mode=` / `cells_sem=` 标注，避免把 0 读成「省了 97%」。
                aoi_stats_record_search(start, 0, touched, visible, outcome.removed.len() as u64);
            }
            outcome
        }
        Some(reg) => {
            let viewer_state_changed = reg.is_play != key.is_play
                || reg.has_master != key.has_master
                || reg.nasty != key.nasty
                || reg.want_ref != key.want_ref;
            let shift = (key.cx - reg.cx).abs().max((key.cy - reg.cy).abs());
            if viewer_state_changed {
                // 观察者自身谓词字段变化（race/master/nasty/want_ref）：整窗整扫兜底。
                state.counters.fallback_viewer_state_changed = state
                    .counters
                    .fallback_viewer_state_changed
                    .saturating_add(1);
                aoi_stats_note_fallback(AoiFallbackKind::ViewerStateChanged);
                let out = search_view_range_with_updates(map, store, viewer_id, now_ms);
                state.register(viewer_id, key);
                out
            } else if shift > AOI_WINDOW_DIFF_MAX_SHIFT {
                // 窗口一次平移超过阈值（瞬移/回城/大跳）：整扫兜底（见常量注释）。
                state.counters.fallback_window_changed =
                    state.counters.fallback_window_changed.saturating_add(1);
                aoi_stats_note_fallback(AoiFallbackKind::WindowChanged);
                let out = search_view_range_with_updates(map, store, viewer_id, now_ms);
                state.register(viewer_id, key);
                out
            } else {
                // —— 窗口差分（第 3 步）：不整扫，只处理进/出窗口的格子 ——
                state.counters.inc_path_used = state.counters.inc_path_used.saturating_add(1);
                let wdiff_start = aoi_idx_begin();
                let mut extra: HashSet<i32> = HashSet::new();
                state.window_diff(viewer_id, reg, key, store, &mut extra);
                state.viewer_reg.insert(viewer_id, key);
                state.pending.entry(viewer_id).or_default().extend(extra);
                if let Some(start) = wdiff_start {
                    aoi_idx_record_phase(AoiIdxPhase::WindowDiff, start);
                }
                let stats_start = aoi_stats_search_begin();
                let (outcome, touched) =
                    incremental_gate(map, store, viewer_id, &key, state, now_ms);
                if let Some(start) = stats_start {
                    let visible = store
                        .get(viewer_id)
                        .map_or(0, |e| e.visible_actors.len() as u64);
                    aoi_stats_record_search(
                        start,
                        0,
                        touched,
                        visible,
                        outcome.removed.len() as u64,
                    );
                }
                outcome
            }
        }
    }
}

/// **增量覆盖率行**（opc-07 第 4 条）：与 `[AOI_STATS]` **同一窗口边界**打印。
///
/// 口径：`searches_total` = 增量入口收到的全部搜索（含回退与观察者缺失）；
/// `inc_rate = inc_used / searches_total`。回退率高 ⇒ 增量改动没有收益（玩家频繁移动时
/// `window_changed` 会吃掉大部分搜索，将来 4k 跑批必须看这条）。
#[must_use]
pub fn aoi_inc_counters_line(states: &[AoiIncremental], clock_ms: i64) -> Option<String> {
    let mut total = AoiIncCounters::default();
    for state in states {
        total.merge(&state.counters());
    }
    if total.searches_total == 0 {
        return None;
    }
    Some(format!(
        "[AOI_INC_STATS] clock_ms={clock_ms} searches_total={} inc_used={} inc_rate={:.3} fallback_total={} first={} window={} viewer_state={} non_player={} missing={}",
        total.searches_total,
        total.inc_path_used,
        total.inc_rate(),
        total.fallback_total(),
        total.fallback_first_search,
        total.fallback_window_changed,
        total.fallback_viewer_state_changed,
        total.fallback_non_player,
        total.viewer_missing,
    ))
}

/// 观察者相（增量）：只对「自上次搜索以来变过」的实体复评，产出与 legacy 同形的可观测面。
///
/// 性能约束（4k 两轮实测后重写）：**不重建/排序全量可见集**。
/// - 成员判定走缓存 `visible_set`（仅在注册/回退时从 `visible_actors` 重建一次）；
/// - 移除用 `retain`（保序、O(V)），不做逐项 `Vec::remove`；
/// - `view_updates` 只对「怪物 + 距离门内」的小集合取扫描键排序（全量枚举但零 `store.get`，
///   字段全部来自 tick 快照 `last_entity`）；
/// - `is_visible_active` 同源取指纹，不再逐目标 `store.get`。
///
/// 返回 `(结果, 复评条数)`。
fn incremental_gate<S: AoiStore>(
    map: &MapGrid,
    store: &mut S,
    viewer_id: i32,
    key: &AoiViewerKey,
    state: &mut AoiIncremental,
    now_ms: i64,
) -> (SearchViewRangeOutcome, u64) {
    // 0) 缓存成员表（回退之后首趟重建一次）。
    let dirty = state.visible_dirty.remove(&viewer_id);
    let mut visible_set = match state.visible_set.remove(&viewer_id) {
        Some(set) if !dirty => set,
        _ => store.get(viewer_id).map_or_else(HashSet::new, |e| {
            e.visible_actors.iter().map(|v| v.target).collect()
        }),
    };
    let mut to_remove: BTreeSet<i32> = BTreeSet::new();
    let mut to_add: Vec<i32> = Vec::new();
    // ① 陈旧成员核对：本 tick 若已有非玩家 legacy 扫摘掉了过期对象，可见集必须立刻同步。
    //    只在「快照之后真的发生过这种扫」时做——常驻核对会把 `left` 支兜成死代码（触发牙失效）。
    if state.pruned_after_snapshot {
        for &t in &visible_set {
            if !state.in_cell(map, t) {
                to_remove.insert(t);
            }
        }
    }
    // ② pending 复评（跨 tick 累积的 touched；复评用**当前**状态，不是事件时刻状态）。
    let touched = state.pending.remove(&viewer_id).unwrap_or_default();
    let touched_count = touched.len() as u64;
    #[cfg(test)]
    {
        *state.touched_per_viewer.entry(viewer_id).or_default() += touched_count;
    }
    for &id in &touched {
        if state.entity_visible(map, store, id, key) {
            if !visible_set.contains(&id) {
                to_add.push(id);
            }
        } else if visible_set.contains(&id) {
            to_remove.insert(id);
        }
    }
    // ③ 移除：`retain` 保序收集（legacy 收尾也是按下标升序）。
    let mut removed_raw: Vec<i32> = Vec::new();
    if let Some(viewer) = store.map_binding_mut(viewer_id) {
        viewer.visible_actors.retain(|v| {
            if to_remove.contains(&v.target) {
                removed_raw.push(v.target);
                false
            } else {
                true
            }
        });
        // 幸存者 flag 语义与 legacy 一致：全标 `Hidden` 后被本趟扫描命中 ⇒ `Invisible`；
        // 新加入者由 `update_visible_gay` 追加为 `Show`。
        for v in viewer.visible_actors.iter_mut() {
            if v.flag != VisibleFlag::Invisible {
                v.flag = VisibleFlag::Invisible;
            }
        }
    }
    for &t in &removed_raw {
        visible_set.remove(&t);
    }
    let removed: Vec<i32> = removed_raw
        .into_iter()
        .filter(|t| match store.get(*t) {
            Some(e) => !e.fixed_hide_mode && !e.ghost,
            None => store
                .departure_mark(*t, now_ms)
                .is_some_and(|m| !m.fixed_hide_mode && !m.ghost),
        })
        .collect();
    // ④ 新进按**扫描序**追加（与 legacy 的追加顺序一致，不是事件到达顺序）。数量小，直接排。
    to_add.sort_unstable_by_key(|id| state.scan_key(*id));
    for id in to_add {
        update_visible_gay(store, viewer_id, id);
        visible_set.insert(id);
    }
    // ⑤ `view_updates`：legacy 每趟对**所有**可见怪按扫描序投递。这里全量枚举可见集，
    //    但只对「怪物 + 距离门内」的候选取扫描键排序（字段全部来自 tick 快照，零 store.get）。
    let mut updates: Vec<((i32, i32, usize), i32)> = Vec::new();
    let mut active = false;
    if let Some(viewer) = store.get(viewer_id) {
        for v in viewer.visible_actors.iter() {
            let Some(meta) = state.last_entity.get(&v.target) else {
                // 快照缺失（极端边界）：退回 store 检查，保证与 legacy 同判。
                if let Some(e) = store.get(v.target) {
                    if e.race == ACTOR_RACE_PLAY || e.master.is_some() {
                        active = true;
                    }
                }
                continue;
            };
            if meta.key.race == ACTOR_RACE_PLAY || meta.key.has_master {
                active = true;
            }
            if meta.cell_type != CellType::Monster {
                continue;
            }
            let span = key.view_range - meta.key.view_range;
            if (meta.key.x - key.cx).abs() <= span && (meta.key.y - key.cy).abs() <= span {
                updates.push((state.scan_key(v.target), v.target));
            }
        }
    }
    updates.sort_unstable_by_key(|(k, _)| *k);
    let view_updates: Vec<(i32, i32)> =
        updates.into_iter().map(|(_, id)| (id, viewer_id)).collect();
    // ⑥ `is_visible_active` 按最终可见集重算（legacy 每趟重算；不能沿用上一趟的值）。
    if let Some(binding) = store.map_binding_mut(viewer_id) {
        binding.is_visible_active = active;
    }
    state.visible_set.insert(viewer_id, visible_set);
    (
        SearchViewRangeOutcome {
            removed,
            view_updates,
        },
        touched_count,
    )
}

// ============================ S3b：OutputAoi 系统 ============================

/// `OutputAoi` 系统的输入快照（时钟 / 掉落清理门 / 事件与 sight 镜像）。
#[derive(Resource, Default)]
pub struct AoiParams {
    pub clock_ms: i64,
    pub clear_drop_on_floor_item_time: i64,
    pub event_sight: (i32, i32),
    pub events: Vec<crate::world::FireBurnEvent>,
}

/// AOI 分组复用缓冲（替代 `World::by_map_scratch`；跨 tick 复用，避免每 tick 分配）。
#[derive(Resource, Default)]
pub struct AoiScratch {
    pub by_map: Vec<Vec<i32>>,
    /// **T10 Top2**：全组件读视图的缓存 `QueryState`（跨 tick 复用）。
    ///
    /// `Option` 的原因：`world.query::<Q>()` 需要 `&mut World`，只能在系统里首次建表；
    /// 之后每 tick 用 `get_manual`（共享借用）按显式句柄取数，不迭代 Query 求顺序。
    pub view: Option<bevy_ecs::query::QueryState<crate::entity::EntityRefData>>,
    /// 分桶用的 `Transform` 只读视图（只取 `map_id`，不构造完整 `EntityRef`）。
    pub map_view: Option<bevy_ecs::query::QueryState<(&'static Transform,)>>,
    /// **phase 2 第 1 步**：每图一份的增量索引（跨 tick 复用；legacy 分支不读它）。
    pub incremental: Vec<AoiIncremental>,
}

impl AoiScratch {
    /// 外部（`OutputAoi` 之外，如玩家 post-AOI `base.Run` `TargetCret` 清理 `ClearTargetCreat`）
    /// 从观察者 `visible_actors` 静默移除条目后调用：注销该观察者的增量索引项，使其下一次
    /// `SearchViewRange` 搜索门到期时命中 `search_view_range_incremental` 的 `None` 分支，自动
    /// 回退一次完整 legacy `search_view_range_with_updates` 并由 `state.register` 重建索引。
    ///
    /// 为什么不能只标 `visible_dirty`：增量 `to_add` 只枚举 `pending`（目标侧状态/格子变化），
    /// 而 `ClearTargetCreat` 移出的是**尸体**——尸体在 `aoi_visible_predicate` 下仍 `entity_visible=true`
    /// 且移除后未必再有目标侧变化，永远不会进 `pending`；同时 `visible_set` 缓存仍残留该目标。
    /// 注销后下一趟完整 legacy 扫描与 C# `SearchViewRange` 逐字节等价（重入 `Show` 出 `32`，
    /// 已不在 `visible_actors` 故不进 legacy `removed`，不产 `RM_DISAPPEAR(30)`），只多一次窗口全扫。
    pub(crate) fn note_external_visible_remove(&mut self, map_id: usize, viewer: i32) {
        if let Some(inc) = self.incremental.get_mut(map_id) {
            inc.unregister(viewer);
        }
    }
}

/// `OutputAoi` 系统的输出（facade 跑完 schedule 后转抄进 `TickRecord`）。
#[derive(Resource, Default)]
pub struct AoiOut {
    pub aoi_order: Vec<i32>,
    pub hides: Vec<(i32, i32)>,
    pub hide_observer_kinds: Vec<(i32, i32, crate::world::HideObserverKind)>,
    pub event_hides: Vec<(i32, usize, i32, i32)>,
}

/// bevy `World` 侧的 [`AoiStore`] 实现：按显式句柄取三组件，**不迭代 Query 求顺序**。
struct BevyAoiStore<'a> {
    world: &'a mut bevy_ecs::world::World,
    /// 槽位表（本段期间从 bevy `World` **移出**后借用；段内无结构变更 ⇒ 顺序/解析恒定）。
    ///
    /// 这样 `id -> bevy 实体` 走 [`crate::ecs::SlotTable::entity_of`] 的 O(1)
    /// 稠密索引，不再每 tick 建 11k 项 `HashMap`（T10 Top2）。
    table: &'a crate::ecs::SlotTable,
    /// 全组件读视图（跨 tick 缓存的 `QueryState`；见 [`AoiScratch::view`]）。
    view: &'a bevy_ecs::query::QueryState<crate::entity::EntityRefData>,
}

impl AoiStore for BevyAoiStore<'_> {
    fn get(&self, id: i32) -> Option<EntityRef<'_>> {
        let e = self.table.entity_of(id)?;
        // 一次组合视图取齐（T10 Top2）：旧实现逐组件 `world.get::<C>` = 24 次
        // `TypeId → ComponentId` + archetype 解析；现在一次 `get_manual`。组件缺失的跳过
        // 语义不变（任一列缺失 ⇒ `Err` ⇒ `None`），S4a 的「缺组件是插入期硬断言」意不变。
        let (
            (
                entity,
                transform,
                binding,
                vitals,
                ability,
                progression,
                spawn,
                drop,
                attribution,
                recovery,
                pvp,
                flags,
                life_cycle,
                appearance,
                monster_class,
            ),
            (player_run, group, revival, buff),
            (slave, inventory, merchant, npc, ai),
        ) = self.view.get_manual(&*self.world, e).ok()?;
        Some(EntityRef::from_components(
            entity,
            transform,
            binding,
            vitals,
            ability,
            progression,
            spawn,
            drop,
            attribution,
            recovery,
            pvp,
            flags,
            life_cycle,
            appearance,
            monster_class,
            player_run,
            group,
            revival,
            buff,
            slave,
            inventory,
            merchant,
            npc,
            ai,
        ))
    }

    fn ai_mut(&mut self, id: i32) -> Option<&mut AnimalState> {
        let e = self.table.entity_of(id)?;
        self.world
            .get_mut::<AiState>(e)
            .map(|m| &mut bevy_ecs::change_detection::Mut::into_inner(m).ai)
    }

    fn map_binding_mut(&mut self, id: i32) -> Option<&mut MapBinding> {
        let e = self.table.entity_of(id)?;
        self.world
            .get_mut::<MapBinding>(e)
            .map(bevy_ecs::change_detection::Mut::into_inner)
    }
    fn departure_mark(&self, id: i32, _now_ms: i64) -> Option<DepartureMark> {
        self.world
            .get_resource::<DepartureMarks>()
            .and_then(|m| m.get(id))
    }
    fn sweep_departure_marks(&mut self, now_ms: i64) {
        let expired = match self.world.get_resource::<DepartureMarks>() {
            Some(m) => m.expired_ids(now_ms),
            None => return,
        };
        if expired.is_empty() {
            return;
        }
        // 成员检查：无反向索引 ⇒ 遍历可见集（标记很少、到期才扫）。
        let mut held = std::collections::HashSet::new();
        for id in self.table.ids_sorted() {
            if let Some(v) = self.get(id) {
                for vb in v.visible_actors {
                    if expired.binary_search(&vb.target).is_ok() {
                        held.insert(vb.target);
                    }
                }
            }
        }
        if let Some(mut marks) = self.world.get_resource_mut::<DepartureMarks>() {
            marks.renew_or_drop(&expired, &held, now_ms);
        }
    }
}

/// `TickStage::OutputAoi` 的系统：AOI 刷新的唯一生产实现。
///
/// 输入（资源，facade 在 tick 边界一次性移入）：[`AoiParams`] + [`MapsRes<MapGrid>`] +
/// [`AoiScratch`]；输出：[`AoiOut`]。扫描顺序 = **本段自己借用的 [`SlotTable`] 槽位顺序**
///（T10 Top2：此前是 facade 每 tick `slot_order()` 克隆进 `AoiIds` 资源），
/// **从不迭代 `Query` 求顺序**。
pub fn output_aoi_system(world: &mut bevy_ecs::world::World) {
    // S3b 评审 P3：输入资源由 facade 在 tick 边界**无条件**移入（见 `World::tick` 的
    // `OutputAoi` 段）⇒ 缺失是接线错误，用 `expect` 立即失败，而不是静默按空表跑
    //（`unwrap_or_default` 会让 AOI 静默不出/漏出，golden 仍可能绿）。
    let mut params = world
        .remove_resource::<AoiParams>()
        .expect("OutputAoi 前必须插入 AoiParams（facade tick 边界）");
    let mut maps = world
        .remove_resource::<MapsRes<MapGrid>>()
        .expect("OutputAoi 前必须插入 MapsRes（facade tick 边界）");
    // `AoiScratch` 是本段**跨 tick 复用**的资源：系统每 tick 把它从 `World` 取出、段尾原样
    // 放回（资源本身跨 tick 存活，`by_map` 缓冲与两个 `QueryState` 都复用）。缺省构造是
    // 合法初始态（含两个未建表的视图缓存）⇒ 保持 `unwrap_or_default`（首 tick 建表）。
    let mut scratch = world.remove_resource::<AoiScratch>().unwrap_or_default();
    // **T10 Top2/Top4**：槽位表就是「id → 实体 + 槽位序」的唯一真值。本段把它从 bevy
    // `World` 移出后借用：既得到 O(1) 的 `entity_of`（替代每 tick 重建的 11k 项
    // `HashMap`），又直接按槽位序迭代（替代 facade 每 tick 的 `slot_order()` 克隆）。
    // 段内无结构变更（AOI 只改组件），段尾原样放回。
    let table = world
        .remove_resource::<crate::ecs::SlotTable>()
        .expect("OutputAoi 前必须已插入 SlotTable（ECS 内核不变量）");
    let mut out = AoiOut::default();

    // 两个缓存视图：建表（首次）与 archetype 刷新（结构变更发生在其它段）。
    scratch
        .view
        .get_or_insert_with(|| world.query::<crate::entity::EntityRefData>())
        .update_archetypes(world);
    scratch
        .map_view
        .get_or_insert_with(|| world.query::<(&'static Transform,)>())
        .update_archetypes(world);
    let view = scratch
        .view
        .as_ref()
        .expect("view 刚由 get_or_insert_with 建立");
    let map_view = scratch
        .map_view
        .as_ref()
        .expect("map_view 刚由 get_or_insert_with 建立");

    // **phase 2 第 1 步**：增量索引与 `by_map` 一样从 `AoiScratch` 移出后使用——
    // `scratch.view` 的共享借用已被 `store` 持有，不能再可变借用 `scratch` 的其它字段。
    let mut incremental = std::mem::take(&mut scratch.incremental);
    incremental.resize_with(maps.0.len(), AoiIncremental::default);

    let mut by_map = std::mem::take(&mut scratch.by_map);
    by_map.clear();
    by_map.resize_with(maps.0.len(), Vec::new);
    for v in by_map.iter_mut() {
        v.clear();
    }
    // 分桶只读 `Transform`（地图 id）——旧实现为拿 `map_id` 构造完整 24 组件 `EntityRef`。
    for (id, entity) in table.order_iter() {
        if let Ok((transform,)) = map_view.get_manual(&*world, entity) {
            if let Some(v) = by_map.get_mut(transform.map_id) {
                v.push(id);
            }
        }
    }
    {
        let mut store = BevyAoiStore {
            world: &mut *world,
            table: &table,
            view,
        };
        for (map_id, map_ids) in by_map.iter().enumerate() {
            let Some(map) = maps.0.get_mut(map_id) else {
                continue;
            };
            for id in map_ids {
                // **T10 Top2**：death/race/ghost/搜索门在同一快照里取一次（旧实现为这三项
                // 各构造一次完整 `EntityRef`；三项都是只读字段，且本段内 race/death 不变）。
                let snap = match store.get(*id) {
                    Some(e) => (
                        e.death,
                        e.race,
                        e.ghost,
                        e.ai.search_tick,
                        e.ai.search_time,
                        e.is_clone,
                        e.mirror,
                        crate::monai::monster_self_scans(&e),
                    ),
                    None => continue,
                };
                let (death, race, ghost, search_tick, search_time, is_clone, mirror, self_scans) =
                    snap;
                // **card/aoi-skip-mirror**：镜像**不是** AOI 观察者。
                //
                // c2-A（`card/mirror-aoi-observer-fixture`）实测：不排除时镜像会扫描
                // （`visible_actors` 非空）、会在出视野后产 `rec.hides`、且被分类成
                // `HideObserverKind::Player`（分类只看 race/ghost/is_clone）⇒ 每条 hide 都
                // 落 `drain_aoi_disappear_with_counts` 的 online-miss 分支（`missing_online`
                // 洪泛）且帧被丢弃。镜像的出现/离世帧面本来就走 ⑤ 邮箱（appear 按
                // `world.sessions` 迭代、depart 有镜像分支），镜像扫描对帧面无贡献。
                // 只跳过扫描：仍在 `aoi_order` 里（其它系统按该列表取实体，语义不变）。
                if mirror {
                    out.aoi_order.push(*id);
                    continue;
                }
                if death {
                    search_view_range_death(
                        map,
                        &mut store,
                        *id,
                        params.clock_ms,
                        params.clear_drop_on_floor_item_time,
                    );
                } else {
                    let (scan, observer_kind) = if race == crate::entity::ACTOR_RACE_PLAY {
                        (
                            !ghost && params.clock_ms - search_tick > search_time,
                            if is_clone {
                                crate::world::HideObserverKind::Clone
                            } else {
                                crate::world::HideObserverKind::Player
                            },
                        )
                    } else if !ghost && self_scans {
                        (
                            params.clock_ms - search_tick > search_time,
                            crate::world::HideObserverKind::NonPlayer,
                        )
                    } else {
                        (false, crate::world::HideObserverKind::Player)
                    };
                    if !scan {
                        out.aoi_order.push(*id);
                        continue;
                    }
                    if let Some(ai) = store.ai_mut(*id) {
                        ai.search_tick = params.clock_ms;
                    }
                    let outcome = match aoi_search_mode() {
                        AoiSearchMode::Legacy => {
                            search_view_range_with_updates(map, &mut store, *id, params.clock_ms)
                        }
                        AoiSearchMode::Incremental => search_view_range_incremental(
                            map,
                            &mut store,
                            *id,
                            params.clock_ms,
                            map_ids,
                            &mut incremental[map_id],
                        ),
                    };
                    for target in outcome.removed {
                        out.hides.push((*id, target));
                        out.hide_observer_kinds.push((*id, target, observer_kind));
                    }
                    for (monster_id, player_id) in outcome.view_updates {
                        if store
                            .get(monster_id)
                            .is_some_and(|e| crate::monai::consumes_view_range_update(&e))
                        {
                            if let Some(ai) = store.ai_mut(monster_id) {
                                ai.pending_view_updates.push(player_id);
                            }
                        }
                    }
                    if race == crate::entity::ACTOR_RACE_PLAY {
                        for (idx, x, y) in search_view_range_events(
                            map,
                            &mut store,
                            *id,
                            &params.events,
                            &mut params.event_sight,
                        ) {
                            out.event_hides.push((*id, idx, x, y));
                        }
                    }
                }
                out.aoi_order.push(*id);
            }
        }
    }
    // AOI 搜索遥测（默认关闭）：每 500 tick 汇总一行 `[AOI_STATS]`（stderr）。
    if let Some(line) = aoi_stats_tick(params.clock_ms, by_map.iter().map(|v| v.len() as u64)) {
        eprintln!("{line}");
        // 同一窗口、同一 `clock_ms`：增量覆盖率（opc-07 第 4 条）。
        if let Some(inc_line) = aoi_inc_counters_line(&incremental, params.clock_ms) {
            eprintln!("{inc_line}");
        }
    }
    scratch.by_map = by_map;
    scratch.incremental = incremental;
    world.insert_resource(table);
    world.insert_resource(maps);
    world.insert_resource(params);
    world.insert_resource(scratch);
    world.insert_resource(out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::{EntitySpawn, EntityStore};

    fn put(map: &mut MapGrid, id: i32, x: i32, y: i32, add_time: i64) {
        assert!(map.add_map_object(x, y, CellType::Play, id, add_time));
    }

    /// **判据④ 牙①**：玩家观察者**不执行** 60s 过期（oracle `PlayObject.cs:3114-3123` 注释块）。
    ///
    /// 格子项已过期（`now - add_time >= 60s`），但 viewer 是玩家 ⇒ 项仍在、仍可见。
    /// 红检：把 `!viewer_is_play &&` 去掉（恢复基类过期）⇒ 本用例必红（格子被清、可见集空）。
    #[test]
    fn player_viewer_skips_cell_expiry() {
        let mut map = MapGrid::new(32, 32);
        let mut store = EntityStore::new();
        let mut viewer = crate::EntitySpawn::new(1, "p", 10, 10);
        viewer.race = ACTOR_RACE_PLAY;
        viewer.want_ref_msg = true;
        viewer.view_range = 5;
        store.insert(viewer);
        put(&mut map, 1, 10, 10, 60_000);
        let mut target = crate::EntitySpawn::new(2, "guard", 11, 10);
        target.race = ACTOR_RACE_MONSTER;
        store.insert(target);
        put(&mut map, 2, 11, 10, 0); // 过期（now - 0 >= 60s）

        let _ = search_view_range(&mut map, &mut store, 1, 60_000);

        assert_eq!(
            map.cell(11, 10).count(),
            1,
            "玩家 viewer 不得删除过期格子项（oracle 注释块）"
        );
        let snap = visible_snapshot(&store, 1);
        assert!(
            snap.contains(&(2, VisibleFlag::Show as u8)),
            "过期项仍应进入玩家可见集：{snap:?}"
        );
    }

    /// 非玩家观察者（怪物/守卫/NPC）**保留**基类的 60s 过期（`BaseObject.ViewRange.cs:95`，
    /// `GuardUnit.cs:155`）。红检：把 `!viewer_is_play` 去掉后玩家分支也会清理 ⇒ 本用例不受影响；
    /// 把过期块整段删掉 ⇒ 本用例红（格子项未被删）。
    #[test]
    fn non_player_viewer_still_expires_cell_objects() {
        let mut map = MapGrid::new(32, 32);
        let mut store = EntityStore::new();
        let mut viewer = crate::EntitySpawn::new(1, "guard", 10, 10);
        viewer.race = ACTOR_RACE_MONSTER;
        viewer.view_range = 5;
        store.insert(viewer);
        put(&mut map, 1, 10, 10, 60_000);
        let mut target = crate::EntitySpawn::new(2, "stale", 11, 10);
        target.race = ACTOR_RACE_MONSTER;
        store.insert(target);
        put(&mut map, 2, 11, 10, 0);

        let _ = search_view_range(&mut map, &mut store, 1, 60_000);

        assert_eq!(map.cell(11, 10).count(), 0, "非玩家 viewer 必须删除过期项");
        assert!(visible_snapshot(&store, 1).is_empty());
    }

    // ---------------------------------------------------------------------------------------
    // 卡 `openmir2-archer-guard-targeting-rules`（tier=R）：守卫可见性 = GuardUnit 口径。
    // oracle `GuardUnit.SearchViewRange`（GuardUnit.cs:127-218）：±6 + CanPassiveAttack。
    // ---------------------------------------------------------------------------------------

    fn guard_viewer(id: i32, x: i32, y: i32) -> EntitySpawn {
        let mut e = crate::EntitySpawn::new(id, "g", x, y);
        e.race = 112; // ArcherGuard（ArcherGuard.cs:12）
        e.view_range = 12; // ArcherGuard ctor（ArcherGuard.cs:14）
        e.want_ref_msg = true; // ctor（ArcherGuard.cs:16）
        e
    }

    fn race_entity(id: i32, x: i32, y: i32, race: u8) -> EntitySpawn {
        let mut e = crate::EntitySpawn::new(id, "t", x, y);
        e.race = race;
        e
    }

    /// **守卫可见集牙**：`±6` 且非被动（`Race <= 52 || Race == 112`）。
    /// 期望可见 = ±6 内的普通怪（含 (6,6) 对角边界）；不可见 = 7 格怪物、鸡(51)、鹿(52)、
    /// 同族弓箭守卫(112)、**玩家(0)**。
    ///
    /// 变异必红：删 `viewer_is_guard_unit` 分支 ⇒ 玩家/鸡/鹿/7 格怪全部可见 ⇒ 红；
    /// 把字面量 6 改成 `view_range` ⇒ 7 格怪可见 ⇒ 红；删 `CanPassiveAttack` 判定 ⇒
    /// 玩家/鸡/鹿/112 可见 ⇒ 红。
    #[test]
    fn guard_viewer_sees_only_nonpassive_within_six() {
        let mut map = MapGrid::new(40, 40);
        let mut store = EntityStore::new();
        let g = store.insert(guard_viewer(1, 20, 20));
        put_typed(&mut map, g, 20, 20, CellType::Monster, 0);
        // 可见：±6 内含边界。
        let near = store.insert(race_entity(2, 26, 20, ACTOR_RACE_MONSTER)); // Δx=6
        put_typed(&mut map, near, 26, 20, CellType::Monster, 0);
        let corner = store.insert(race_entity(3, 14, 14, ACTOR_RACE_MONSTER)); // Δ=(6,6)
        put_typed(&mut map, corner, 14, 14, CellType::Monster, 0);
        // 不可见：7 格 / 鸡 / 鹿 / 112 / 玩家。
        let far = store.insert(race_entity(4, 27, 20, ACTOR_RACE_MONSTER)); // Δx=7
        put_typed(&mut map, far, 27, 20, CellType::Monster, 0);
        let chicken = store.insert(race_entity(5, 22, 20, 51));
        put_typed(&mut map, chicken, 22, 20, CellType::Monster, 0);
        let deer = store.insert(race_entity(6, 20, 23, 52));
        put_typed(&mut map, deer, 20, 23, CellType::Monster, 0);
        let guard2 = store.insert(race_entity(7, 20, 17, 112));
        put_typed(&mut map, guard2, 20, 17, CellType::Monster, 0);
        let player = store.insert(race_entity(8, 21, 20, ACTOR_RACE_PLAY));
        put_typed(&mut map, player, 21, 20, CellType::Play, 0);

        let _ = search_view_range(&mut map, &mut store, g, 1_000);

        let ids: Vec<i32> = visible_snapshot(&store, g)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(
            ids,
            vec![corner, near],
            "守卫只可见 ±6 内的普通怪（扫描序 X 外层升序）：{ids:?}"
        );
        assert!(
            !ids.contains(&player),
            "玩家 race=0 不得进守卫可见集（oracle 字面语义；总监裁定照搬、不修）"
        );
    }

    /// **隔离对照牙**：非守卫观察者（普通怪，`WantRefMsg=true` 走基类 `base_pass`）**不受**
    /// guard 分支影响——鸡、玩家、7–12 格怪仍可见。
    ///
    /// 变异红：把 guard 分支改成按「非玩家」分流（误扩到普通怪）⇒ 本用例红。
    #[test]
    fn non_guard_viewer_keeps_base_visibility() {
        let mut map = MapGrid::new(40, 40);
        let mut store = EntityStore::new();
        let mut v = monster_entity(1, 20, 20, 12);
        v.want_ref_msg = true;
        let vid = store.insert(v);
        let chicken = store.insert(race_entity(2, 22, 20, 51));
        put_typed(&mut map, chicken, 22, 20, CellType::Monster, 0);
        let player = store.insert(race_entity(3, 21, 20, ACTOR_RACE_PLAY));
        put_typed(&mut map, player, 21, 20, CellType::Play, 0);
        let far = store.insert(race_entity(4, 27, 20, ACTOR_RACE_MONSTER));
        put_typed(&mut map, far, 27, 20, CellType::Monster, 0);

        let _ = search_view_range(&mut map, &mut store, vid, 1_000);

        let ids: Vec<i32> = visible_snapshot(&store, vid)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(
            ids,
            vec![player, chicken, far],
            "普通怪观察者维持基类可见集（含鸡/玩家/7–12 格）：{ids:?}"
        );
    }

    // ---------------------------------------------------------------------------------------
    // 卡 `openmir2-monster-view-throttle`（tier=R）：`RM_UPDATEVIEWRANGE` 投递/消费。
    // oracle：`PlayObject.cs:3129-3139`、`MonsterObject.cs:136-185`。
    // ---------------------------------------------------------------------------------------

    fn put_typed(map: &mut MapGrid, id: i32, x: i32, y: i32, t: CellType, add_time: i64) {
        assert!(map.add_map_object(x, y, t, id, add_time));
    }

    fn play_viewer(id: i32, x: i32, y: i32, view_range: i32) -> EntitySpawn {
        let mut e = crate::EntitySpawn::new(id, "p", x, y);
        e.race = ACTOR_RACE_PLAY;
        // `PlayObject` ctor `WantRefMsg = true`（`PlayObject.cs:889`）。
        e.want_ref_msg = true;
        e.view_range = view_range;
        e
    }

    fn monster_entity(id: i32, x: i32, y: i32, view_range: i32) -> EntitySpawn {
        let mut e = crate::EntitySpawn::new(id, "m", x, y);
        e.race = ACTOR_RACE_MONSTER;
        e.view_range = view_range;
        e
    }

    // ---------------- 本卡：AOI 离场标记（oracle 保留引用语义） ----------------

    fn departure_fixture() -> (MapGrid, EntityStore, i32) {
        let mut map = MapGrid::new(32, 32);
        let mut store = EntityStore::new();
        store.insert(play_viewer(1, 10, 10, 6));
        let t = store.insert(monster_entity(2, 11, 10, 5));
        put_typed(&mut map, 2, 11, 10, CellType::Monster, 0);
        (map, store, t)
    }

    fn legacy_first_scan(map: &mut MapGrid, store: &mut EntityStore) {
        let out = search_view_range_with_updates(map, store, 1, 1000);
        assert!(out.removed.is_empty(), "首扫无离开");
        assert!(
            store
                .get(1)
                .unwrap()
                .visible_actors
                .iter()
                .any(|v| v.target == 2),
            "首扫必须看见目标"
        );
    }

    /// **非 ghost 被删 ⇒ 下一次扫描照发**（oracle 用保留引用，不查环境）。
    ///
    /// 红检：删 legacy 过滤器里的 `None => store.departure_mark(..)` 分支 ⇒ 本用例红。
    #[test]
    fn departure_mark_emits_hide_for_deleted_non_ghost_legacy() {
        let (mut map, mut store, t) = departure_fixture();
        legacy_first_scan(&mut map, &mut store);
        store.record_departure(t, false, false, 1100);
        store.remove(t);
        let out = search_view_range_with_updates(&mut map, &mut store, 1, 2200);
        assert_eq!(
            out.removed,
            vec![t],
            "被删非 ghost 实体必须在下一次扫描出消失"
        );
    }

    /// **ghost 被删 ⇒ 不发**（oracle 守卫 `!Ghost` 同判）。
    ///
    /// 红检：把标记判据里的 `!m.ghost` 删掉 ⇒ 本用例红。
    #[test]
    fn departure_mark_suppresses_deleted_ghost_legacy() {
        let (mut map, mut store, t) = departure_fixture();
        legacy_first_scan(&mut map, &mut store);
        store.record_departure(t, true, false, 1100);
        store.remove(t);
        let out = search_view_range_with_updates(&mut map, &mut store, 1, 2200);
        assert!(out.removed.is_empty(), "ghost 被删：oracle 守卫同样不发");
    }

    /// **`FixedHideMode` 被删 ⇒ 不发**（守卫另一半）。
    #[test]
    fn departure_mark_suppresses_deleted_fixed_hide_legacy() {
        let (mut map, mut store, t) = departure_fixture();
        legacy_first_scan(&mut map, &mut store);
        store.record_departure(t, false, true, 1100);
        store.remove(t);
        let out = search_view_range_with_updates(&mut map, &mut store, 1, 2200);
        assert!(out.removed.is_empty(), "FixedHideMode 被删：不发");
    }

    /// **到期且无人持有 ⇒ 丢弃、不发**（TTL 只是最早检查时刻，不是删除条件）。
    #[test]
    fn departure_mark_dropped_when_nobody_holds_it() {
        let (mut map, mut store, t) = departure_fixture();
        // 从未扫描 ⇒ 观察者没持有 t。
        store.record_departure(t, false, false, 1100);
        store.remove(t);
        let out = search_view_range_with_updates(
            &mut map,
            &mut store,
            1,
            1100 + DEPARTURE_MARK_TTL_MS + 1,
        );
        assert!(out.removed.is_empty(), "无人持有且过 TTL ⇒ 标记丢弃、不发");
        assert!(store.departure_mark(t, 0).is_none(), "标记必须已丢弃");
    }

    /// **扫描被推迟到 > TTL 仍恰收一条**（续期语义的牙）。
    ///
    /// 观察者在标记到期后 2.5s 才扫（卡顿/低帧/复算场景）：到期检查发现「仍被持有」⇒ 续期
    /// ⇒ 本次扫描照发；再下一次扫描不重复。
    ///
    /// 红检：把 `renew_or_drop` 的「仍被持有 ⇒ 续期」改成直接丢 ⇒ 本用例红。
    #[test]
    fn departure_mark_survives_delayed_scan_beyond_ttl() {
        let (mut map, mut store, t) = departure_fixture();
        legacy_first_scan(&mut map, &mut store);
        store.record_departure(t, false, false, 1100);
        store.remove(t);
        let delayed = 1100 + DEPARTURE_MARK_TTL_MS + 500;
        let out = search_view_range_with_updates(&mut map, &mut store, 1, delayed);
        assert_eq!(
            out.removed,
            vec![t],
            "扫描推迟到 {delayed}ms（> TTL）仍必须恰好收到一条消失"
        );
        let again = search_view_range_with_updates(&mut map, &mut store, 1, delayed + 500);
        assert!(again.removed.is_empty(), "同一次离开只能发一条");
    }

    /// **insert 不得静默丢超上限标记**（裁剪统一交给 sweep，计数才看得见）。
    ///
    /// 场景：观察者冻结（仍持有）时恰有新删除插入标记 —— 旧实现在 `insert` 的 `retain` 里把
    /// 超上限标记悄悄丢掉，`departure_mark_held_past_cap` 记不到。
    ///
    /// 红检：把 `insert` 的 `retain` 加回去 ⇒ 第一条断言红（标记已被静默丢弃）。
    #[test]
    fn insert_does_not_silently_drop_cap_exceeded_marks() {
        let (mut map, mut store, t) = departure_fixture();
        legacy_first_scan(&mut map, &mut store);
        store.record_departure(t, false, false, 1100);
        store.remove(t);
        let past_cap = 1100 + DEPARTURE_MARK_HARD_CAP_MS + 1;
        // 超上限时刻再插入一条新标记：旧实现会在这里静默丢掉 t。
        store.record_departure(999, false, false, past_cap);
        assert!(
            store.departure_mark(t, 0).is_some(),
            "insert 不得静默丢弃超上限标记（裁剪必须统一走 sweep）"
        );
        // 统一由 sweep 处理：t 仍被持有且超上限 ⇒ 丢弃 + 计数。
        store.sweep_departure_marks(past_cap);
        // 计数随表：夹具是新建的表，读数从 0 起，不需要复位。
        assert_eq!(
            store.departure_mark_held_past_cap(),
            1,
            "超上限被强制丢弃必须计数到 1"
        );
        assert!(store.departure_mark(t, 0).is_none(), "sweep 必须丢弃它");
    }

    /// **硬上限**：超 `DEPARTURE_MARK_HARD_CAP_MS` 仍被持有 ⇒ 强制丢弃 + 计数（防脏数据永久留住）。
    ///
    /// 计数随表（卡 `openmir2-aoi-held-past-cap-flake`）：末尾的隔离断言是牙——把计数改回进程级
    /// static 即红（另一张表的读数会被本表那一次污染）。两条既有断言的期望值与消息不变。
    #[test]
    fn departure_mark_hard_cap_drops_and_counts() {
        let (mut map, mut store, t) = departure_fixture();
        legacy_first_scan(&mut map, &mut store);
        store.record_departure(t, false, false, 1100);
        store.remove(t);
        let past_cap = 1100 + DEPARTURE_MARK_HARD_CAP_MS + 1;
        // 直接跑维护（不扫描）：观察者仍持有 ⇒ 本会被续期，但超硬上限 ⇒ 丢弃并计数。
        store.sweep_departure_marks(past_cap);
        assert_eq!(
            store.departure_mark_held_past_cap(),
            1,
            "超硬上限被强制丢弃必须计数"
        );
        assert!(store.departure_mark(t, 0).is_none(), "超上限标记必须丢弃");
        let out = search_view_range_with_updates(&mut map, &mut store, 1, past_cap);
        assert!(
            out.removed.is_empty(),
            "标记已丢弃 ⇒ 不发（登记为已知差异）"
        );
        // 牙：计数随表隔离。本表刚丢弃过 1 条超上限标记；此后新建的另一张表从没丢弃过，读数必须仍是 0。
        let (_map_b, store_b, _t_b) = departure_fixture();
        assert_eq!(
            store_b.departure_mark_held_past_cap(),
            0,
            "计数必须随表隔离：别的表的强制丢弃不得计入这里"
        );
    }

    /// **无标记（未走删除入口）⇒ 维持旧口径**（负对照：证明牙来自标记，不是别的路径）。
    #[test]
    fn no_departure_mark_keeps_old_behavior_legacy() {
        let (mut map, mut store, t) = departure_fixture();
        legacy_first_scan(&mut map, &mut store);
        store.remove(t);
        let out = search_view_range_with_updates(&mut map, &mut store, 1, 2200);
        assert!(out.removed.is_empty(), "无标记 ⇒ 旧口径（不发）");
    }

    /// **增量路径同口径**：非 ghost 被删 ⇒ 下一次扫描照发；ghost 被删 ⇒ 不发。
    ///
    /// 红检：删 `incremental_gate` 里的 `None => store.departure_mark(..)` 分支 ⇒ 第一条红。
    #[test]
    fn departure_mark_incremental_both_directions() {
        let run = |ghost: bool| -> Vec<i32> {
            let (mut map, mut store, t) = departure_fixture();
            let mut state = AoiIncremental::default();
            let ids = vec![1, t];
            let _ = search_view_range_incremental(&mut map, &mut store, 1, 1000, &ids, &mut state);
            assert!(store
                .get(1)
                .unwrap()
                .visible_actors
                .iter()
                .any(|v| v.target == t));
            store.record_departure(t, ghost, false, 1100);
            store.remove(t);
            search_view_range_incremental(&mut map, &mut store, 1, 2200, &[1], &mut state).removed
        };
        assert_eq!(run(false), vec![2], "增量：非 ghost 被删必须出消失");
        assert!(run(true).is_empty(), "增量：ghost 被删不发");
    }

    /// **判据③：距离门 `|Δ| <= ViewRange(玩家) - ViewRange(怪)` 的精确边界（差 1 格）**。
    ///
    /// 两轴是**矩形门**（逐轴比较，不是欧氏/Chebyshev 半径）；目标 ViewRange 大于观察者时
    /// 差为负 ⇒ 同格也不投递。
    ///
    /// 牙：把 `<= span` 写成 `< span`（或删掉任一轴）⇒ 7 格通过侧/对角通过侧必红。
    #[test]
    fn player_scan_view_update_distance_gate_exact_boundary() {
        let run = |dx: i32, dy: i32, viewer_range: i32, target_range: i32| {
            let mut map = MapGrid::new(32, 32);
            let mut store = EntityStore::new();
            store.insert(play_viewer(1, 10, 10, viewer_range));
            store.insert(monster_entity(2, 10 + dx, 10 + dy, target_range));
            put_typed(&mut map, 2, 10 + dx, 10 + dy, CellType::Monster, 0);
            search_view_range_with_updates(&mut map, &mut store, 1, 0).view_updates
        };
        // `ViewRange(12) - ViewRange(5) = 7`。
        assert_eq!(run(7, 0, 12, 5), vec![(2, 1)], "x 轴恰好 7 格：通过");
        assert!(run(8, 0, 12, 5).is_empty(), "x 轴 8 格：超出 1 格");
        assert_eq!(run(0, 7, 12, 5), vec![(2, 1)], "y 轴恰好 7 格：通过");
        assert!(run(0, 8, 12, 5).is_empty(), "y 轴 8 格：超出 1 格");
        assert_eq!(run(7, 7, 12, 5), vec![(2, 1)], "两轴同时恰好 7 格：通过");
        assert!(run(8, 7, 12, 5).is_empty(), "任一轴超出：不投递");
        assert!(
            run(0, 0, 5, 12).is_empty(),
            "目标 ViewRange > 观察者 ⇒ span 为负 ⇒ 同格也不投递"
        );
    }

    /// **判据①/②：`SearchTime` 严格大于门 + 已存在项打 `Invisible`**。
    ///
    /// `(now - SearchTick) <= SearchTime` ⇒ 丢弃且**不写** `SearchTick`（oracle return 在赋值前）。
    ///
    /// 牙：去掉门 ⇒ 3000ms 那条必红；把 `<=` 改 `<` ⇒ 3000ms 会错误更新。
    #[test]
    fn monster_view_update_throttle_strictly_greater() {
        let mut store = EntityStore::new();
        store.insert(play_viewer(1, 10, 10, 12));
        let mut m = monster_entity(2, 10, 11, 5);
        m.ai.search_tick = 0;
        m.ai.search_time = 3000;
        store.insert(m);

        assert!(
            !update_monster_visible(&mut store, 2, 1, 3000),
            "3000 - 0 <= 3000 ⇒ 丢弃"
        );
        assert_eq!(store.get(2).unwrap().ai.search_tick, 0);
        assert!(store.get(2).unwrap().visible_actors.is_empty());

        assert!(
            update_monster_visible(&mut store, 2, 1, 3001),
            "3001 - 0 > 3000 ⇒ 更新"
        );
        assert_eq!(store.get(2).unwrap().ai.search_tick, 3001);
        assert_eq!(
            visible_snapshot(&store, 2),
            vec![(1, VisibleFlag::Show as u8)]
        );

        assert!(
            !update_monster_visible(&mut store, 2, 1, 6001),
            "6001 - 3001 <= 3000 ⇒ 丢弃"
        );
        assert_eq!(store.get(2).unwrap().ai.search_tick, 3001);
        assert!(update_monster_visible(&mut store, 2, 1, 6002));
        assert_eq!(store.get(2).unwrap().ai.search_tick, 6002);
        assert_eq!(
            visible_snapshot(&store, 2),
            vec![(1, VisibleFlag::Invisible as u8)],
            "已在列表 ⇒ 只打 Invisible，不重复追加"
        );
    }

    /// **D-25 牙①：`search_tick=0` 在 unix ms 钟下不节流**（D-24 `MonsterObject.cs:138` 修后语义）。
    ///
    /// 生产钟 = `mir2_shared::clock::unix_millis()`（2026 年约 1.7e12），tick 初值 0
    /// 等价「极久以前」。若给门补 `search_tick == 0 ⇒ return false` 的负钟补丁，
    /// 或改成 `search_tick != 0 && ...`，本牙必红。
    #[test]
    fn d25_search_throttle_zero_tick_scans() {
        let now = 1_700_000_000_000i64; // 生产域 unix ms（恒大于 2^31，远离 0/5s 边界）
        assert!(now > 5000);

        let mut store = EntityStore::new();
        store.insert(play_viewer(1, 10, 10, 12));
        let mut m = monster_entity(2, 10, 11, 5);
        m.ai.search_tick = 0;
        m.ai.search_time = 3000;
        store.insert(m);

        assert!(
            update_monster_visible(&mut store, 2, 1, now),
            "search_tick=0（未发生）⇒ now-0 远大于 SearchTime ⇒ 必须扫描"
        );
        assert_eq!(store.get(2).unwrap().ai.search_tick, now);
        assert_eq!(
            visible_snapshot(&store, 2),
            vec![(1, VisibleFlag::Show as u8)]
        );

        assert!(
            !update_monster_visible(&mut store, 2, 1, now + 1),
            "对照：search_tick=now ⇒ 1ms ≤ SearchTime ⇒ 节流"
        );
    }

    /// **判据④：`IsVisibleActive` 置位条件**（`MonsterObject.cs:145-149`）：
    /// `viewer.Race == Play || viewer.Master != null`。
    #[test]
    fn monster_view_update_sets_visible_active_for_player_and_baby() {
        let mut store = EntityStore::new();
        store.insert(play_viewer(1, 10, 10, 12));
        let mut baby = crate::EntitySpawn::new(3, "baby", 10, 11);
        baby.race = ACTOR_RACE_MONSTER;
        baby.master = Some(1);
        store.insert(baby);
        let mut plain = crate::EntitySpawn::new(4, "plain", 10, 12);
        plain.race = ACTOR_RACE_MONSTER;
        store.insert(plain);

        for id in 5..=7 {
            let mut m = monster_entity(id, 15, 10, 5);
            m.ai.search_tick = 0;
            m.ai.search_time = 0;
            store.insert(m);
        }
        assert!(update_monster_visible(&mut store, 5, 1, 1));
        assert!(
            store.get(5).unwrap().is_visible_active,
            "玩家 ⇒ IsVisibleActive = true"
        );
        assert!(update_monster_visible(&mut store, 6, 3, 2));
        assert!(
            store.get(6).unwrap().is_visible_active,
            "宝宝（Master != null）⇒ true"
        );
        assert!(update_monster_visible(&mut store, 7, 4, 3));
        assert!(
            !store.get(7).unwrap().is_visible_active,
            "普通怪（无 Master）⇒ false"
        );
    }

    /// **判据⑥：死亡目标仍投递（`PlayObject` 无 `Death` 门），Ghost 目标被过滤器排除。**
    #[test]
    fn player_scan_updates_dead_monster_but_skips_ghost() {
        let mut map = MapGrid::new(32, 32);
        let mut store = EntityStore::new();
        store.insert(play_viewer(1, 10, 10, 12));
        let mut dead = monster_entity(2, 11, 10, 5);
        dead.death = true;
        store.insert(dead);
        let mut ghost = monster_entity(3, 9, 10, 5);
        ghost.ghost = true;
        store.insert(ghost);
        put_typed(&mut map, 2, 11, 10, CellType::Monster, 0);
        put_typed(&mut map, 3, 9, 10, CellType::Monster, 0);

        let out = search_view_range_with_updates(&mut map, &mut store, 1, 0);
        assert_eq!(
            out.view_updates,
            vec![(2, 1)],
            "死亡怪收到投递；Ghost 怪被 `!Ghost` 过滤"
        );
        let snap = visible_snapshot(&store, 1);
        assert!(snap.iter().any(|(t, _)| *t == 2), "尸体可见：{snap:?}");
        assert!(!snap.iter().any(|(t, _)| *t == 3), "Ghost 不可见：{snap:?}");
    }

    /// **投递只由玩家观察者产生**：非玩家自扫（`BaseObject.SearchViewRange`）没有
    /// `SendMessage(RM_UPDATEVIEWRANGE, …)` 段（`PlayObject.cs:3130-3139` 仅在 override 里）。
    #[test]
    fn view_range_update_only_emitted_by_player_viewer() {
        let mut map = MapGrid::new(32, 32);
        let mut store = EntityStore::new();
        let mut guard = crate::EntitySpawn::new(1, "g", 10, 10);
        guard.race = 11;
        guard.view_range = 5;
        guard.want_ref_msg = true;
        store.insert(guard);
        store.insert(monster_entity(2, 11, 10, 5));
        put_typed(&mut map, 2, 11, 10, CellType::Monster, 0);

        let out = search_view_range_with_updates(&mut map, &mut store, 1, 0);
        assert!(out.view_updates.is_empty(), "非玩家观察者不投递");
        assert!(
            visible_snapshot(&store, 1).iter().any(|(t, _)| *t == 2),
            "但其自身可见集照常更新"
        );
    }

    /// oracle 在 `SearchTick = now` **之后**才 `ActorMgr.Get`：目标已消失时 `SearchTick`
    /// 仍被推进（消息已消费），只是不产生可见项。本骨架不抛 NRE，按丢弃处理。
    #[test]
    fn update_with_missing_viewer_still_refreshes_search_tick() {
        let mut store = EntityStore::new();
        let mut m = monster_entity(2, 10, 11, 5);
        m.ai.search_tick = 0;
        m.ai.search_time = 0;
        store.insert(m);
        assert!(!update_monster_visible(&mut store, 2, 999, 42));
        assert_eq!(
            store.get(2).unwrap().ai.search_tick,
            42,
            "oracle 先写 SearchTick 再 ActorMgr.Get"
        );
        assert!(store.get(2).unwrap().visible_actors.is_empty());
    }

    /// **M-3 A3 ②：ghost 不进他人 AOI 可见集**（oracle `BaseObject.ViewRange.cs:105-112` 的
    /// `!baseObject.Ghost`，对应当前 `search_view_range_with_updates` 的 `!other.ghost`）。
    ///
    /// 牙：删掉可见判定里的 `&& !other.ghost` ⇒ ghost 进可见集 ⇒ 红。
    /// 规则 19 退化对照：把同一目标清掉 ghost 位、重扫 ⇒ 立刻可见。
    #[test]
    fn m3_ghost_player_is_not_in_others_view_set() {
        let mut map = MapGrid::new(32, 32);
        let mut store = EntityStore::new();
        let mut viewer = crate::EntitySpawn::new(1, "p", 10, 10);
        viewer.race = ACTOR_RACE_PLAY;
        viewer.want_ref_msg = true;
        viewer.view_range = 5;
        store.insert(viewer);
        put(&mut map, 1, 10, 10, 0);
        let mut ghost = crate::EntitySpawn::new(2, "g", 11, 10);
        ghost.race = ACTOR_RACE_PLAY;
        ghost.ghost = true;
        store.insert(ghost);
        put(&mut map, 2, 11, 10, 0);

        let _ = search_view_range(&mut map, &mut store, 1, 1_000);
        let snap = visible_snapshot(&store, 1);
        assert!(
            !snap.iter().any(|(id, _)| *id == 2),
            "ghost 不得进他人可见集：{snap:?}"
        );

        // 退化对照：清 ghost 位 ⇒ 同一夹具立刻可见。
        store.get_mut(2).unwrap().life_cycle.ghost = false;
        let _ = search_view_range(&mut map, &mut store, 1, 1_000);
        let snap = visible_snapshot(&store, 1);
        assert!(
            snap.iter().any(|(id, _)| *id == 2),
            "非 ghost ⇒ 必进可见集（门只挡 ghost）：{snap:?}"
        );
    }

    // ---------------------------------------------------------------------------------------
    // 卡 `openmir2-aoi-incremental` phase 1：AOI 搜索遥测（tier=R）。
    // 牙①关闭态零写/无行；②已知搜索计数；③行为等价（可见集 + aoi_order）；④直方图分位。
    // ---------------------------------------------------------------------------------------

    /// 牙①：默认关闭（只有 `MIR2_AOI_STATS=1` 开启）。关闭态：不取时钟、搜索不计数、
    /// 500 tick 不出行。
    ///
    /// 红检：把 `aoi_stats_enabled` 写死 `true`（无视覆盖/环境）=> 本用例第一个快照
    /// `searches == 1` 或时钟调用数 > 0 或 500 tick 后拿到 `Some(line)` => 红。
    #[test]
    fn aoi_stats_disabled_has_zero_counters_and_no_report() {
        // 环境门口径：只有字面 "1" 开启。
        assert!(!aoi_stats_env_enabled(None));
        assert!(!aoi_stats_env_enabled(Some("0")));
        assert!(!aoi_stats_env_enabled(Some("")));
        assert!(!aoi_stats_env_enabled(Some("true")));
        assert!(aoi_stats_env_enabled(Some("1")));
        assert!(aoi_stats_env_enabled(Some(" 1 ")));

        let _guard = AoiStatsTestGuard::disabled();
        let mut map = MapGrid::new(32, 32);
        let mut store = EntityStore::new();
        store.insert(play_viewer(1, 10, 10, 5));
        store.insert(monster_entity(2, 11, 10, 5));
        put_typed(&mut map, 2, 11, 10, CellType::Monster, 0);
        let _ = search_view_range_with_updates(&mut map, &mut store, 1, 0);

        let snap = aoi_stats_snapshot_for_test();
        assert_eq!(snap.searches, 0, "关闭态不得累加搜索");
        assert_eq!(snap.window_ticks, 0, "关闭态不得累加 tick");
        assert!(snap.ns_hist.iter().all(|&count| count == 0));
        assert_eq!(
            aoi_stats_clock_calls_for_test(),
            0,
            "关闭态不得取 Instant（零开销）"
        );
        for _ in 0..AOI_STATS_REPORT_TICKS {
            assert!(
                aoi_stats_tick(0, std::iter::empty()).is_none(),
                "关闭态 500 tick 也不得产生 `[AOI_STATS]` 行"
            );
        }
        assert_eq!(aoi_stats_snapshot_for_test().window_ticks, 0);
    }

    /// 牙②：已知搜索的计数正确性（小地图、ViewRange=5、3 个候选）。
    ///
    /// 红检：把 `stats_cells` 写成 `2*R+1`（漏平方）或候选数从 `candidates.len()` 改成
    /// 其它量 => 断言必红。
    #[test]
    fn aoi_stats_counts_known_search() {
        let _guard = AoiStatsTestGuard::enabled();
        let mut map = MapGrid::new(32, 32);
        let mut store = EntityStore::new();
        store.insert(play_viewer(1, 10, 10, 5));
        for (id, x, y) in [(2, 11, 10), (3, 9, 10), (4, 10, 11)] {
            store.insert(monster_entity(id, x, y, 5));
            put_typed(&mut map, id, x, y, CellType::Monster, 0);
        }
        let outcome = search_view_range_with_updates(&mut map, &mut store, 1, 0);
        assert!(outcome.removed.is_empty());

        let snap = aoi_stats_snapshot_for_test();
        assert_eq!(snap.searches, 1);
        assert_eq!(snap.cells, 121, "(2*5+1)^2 = 121");
        assert_eq!(snap.candidates, 3, "三只可见怪");
        assert_eq!(snap.visible, 3, "新加入 3 条");
        assert_eq!(snap.removed, 0);
        assert!(snap.ns_max > 0, "每趟搜索耗时必须 > 0 ns");
        assert_eq!(snap.ns_hist.iter().sum::<u64>(), 1);
        assert_eq!(
            aoi_stats_clock_calls_for_test(),
            2,
            "每趟搜索两次 Instant（起/止）"
        );
        // 行内平均口径 = 窗口总和 / 搜索数。
        let line = snap.report_line(0, false);
        assert!(
            line.contains(" cells_per_search=121.00 cand_per_search=3.00 vis_per_search=3.00 "),
            "报告行字段/均值不符：{line}"
        );
    }

    /// 牙③：行为等价——同一输入（实体 + 移动）开/关遥测各跑一次，可见集逐项相等、
    /// `aoi_order` 与 `hides` 相同。
    #[test]
    fn aoi_stats_behavior_equivalent() {
        type VisibleRows = Vec<(i32, Vec<(i32, u8)>)>;

        fn run() -> (Vec<crate::TickRecord>, VisibleRows) {
            let mut w = crate::World::new(32, 32);
            let mut player = crate::EntitySpawn::new(1, "p", 10, 10);
            player.race = ACTOR_RACE_PLAY;
            player.want_ref_msg = true;
            player.view_range = 8;
            w.add_entity(player);
            for (id, x, y) in [(2, 12, 10), (3, 14, 12), (4, 20, 20)] {
                let mut monster = crate::EntitySpawn::new(id, "m", x, y);
                monster.race = ACTOR_RACE_MONSTER;
                monster.view_range = 5;
                w.add_entity(monster);
            }
            let mut records = Vec::new();
            // 玩家 SearchTime=1000ms、tick=200ms => 第 6 tick(1200ms) 才发生首趟搜索。
            for _ in 0..8 {
                w.walk(1, 1, 0);
                records.push(w.tick());
            }
            let visible = w
                .entities
                .order_index()
                .iter()
                .map(|id| (*id, visible_snapshot(&w.entities, *id)))
                .collect();
            (records, visible)
        }

        let (on_records, on_visible) = {
            let _guard = AoiStatsTestGuard::enabled();
            let out = run();
            let snap = aoi_stats_snapshot_for_test();
            assert!(
                snap.searches > 0,
                "开启态必须真的记录到搜索（否则等价性没有意义）"
            );
            out
        };
        let (off_records, off_visible) = {
            let _guard = AoiStatsTestGuard::disabled();
            let out = run();
            assert_eq!(aoi_stats_snapshot_for_test().searches, 0);
            out
        };

        assert_eq!(
            on_visible, off_visible,
            "可见集（含 flag/顺序）必须逐项相等"
        );
        let on_order: Vec<Vec<i32>> = on_records.iter().map(|r| r.aoi_order.clone()).collect();
        let off_order: Vec<Vec<i32>> = off_records.iter().map(|r| r.aoi_order.clone()).collect();
        assert_eq!(on_order, off_order, "aoi_order 必须相同");
        let on_hides: Vec<Vec<(i32, i32)>> = on_records.iter().map(|r| r.hides.clone()).collect();
        let off_hides: Vec<Vec<(i32, i32)>> = off_records.iter().map(|r| r.hides.clone()).collect();
        assert_eq!(on_hides, off_hides, "hides 必须相同");
    }

    /// 牙④：log2 直方图分位——已知样本 1..=1000 落在正确桶。
    #[test]
    fn aoi_stats_histogram_percentiles_land_in_expected_buckets() {
        assert_eq!(aoi_hist_bucket(0), 0);
        assert_eq!(aoi_hist_bucket(1), 1);
        assert_eq!(aoi_hist_bucket(2), 2);
        assert_eq!(aoi_hist_bucket(3), 2);
        assert_eq!(aoi_hist_bucket(500), 9);
        assert_eq!(aoi_hist_bucket(1000), 10);

        // ns 用**线性桶**（每桶 32 µs）：边界必须落在正确桶。
        assert_eq!(aoi_ns_bucket(0), 0);
        assert_eq!(aoi_ns_bucket(AOI_NS_BUCKET_NS - 1), 0);
        assert_eq!(aoi_ns_bucket(AOI_NS_BUCKET_NS), 1);
        assert_eq!(
            aoi_ns_bucket(2_048_000),
            AOI_NS_BUCKETS - 1,
            "≥2048µs 进溢出桶"
        );
        assert_eq!(aoi_ns_bucket_upper(0), Some(AOI_NS_BUCKET_NS));
        assert_eq!(
            aoi_ns_bucket_upper(AOI_NS_BUCKETS - 1),
            None,
            "溢出桶无上限"
        );

        let mut state = AoiStatsState::new();
        state.window_ticks = 1;
        for ns in 1..=1000u64 {
            state.searches += 1;
            state.ns_sum += ns;
            state.ns_max = state.ns_max.max(ns);
            state.ns_hist[aoi_ns_bucket(ns)] += 1;
        }
        // 1000 个样本都 < 32 µs ⇒ 全在桶 0；p50/p90 都报桶 0 上限 32,000 ns；
        // 均值 = (1+…+1000)/1000 = 500.5。
        let line = state.report_line(0, false);
        assert!(
            line.contains(
                " ns_bucket_ns=32000 ns_avg=500.5 ns_p50=32000 ns_p90=32000 ns_max=1000 "
            ),
            "ns 线性桶/均值不符：{line}"
        );
        assert!(
            line.contains(" same_map_p50=0 same_map_p90=0 same_map_avg=0.00 same_map_max=0"),
            "same_map 无样本应为 0：{line}"
        );

        // 退化形态：空样本 => 分位 None、行内打 0（不 panic、不除零）。
        let empty = AoiStatsState::new();
        assert_eq!(aoi_percentile(&empty.ns_hist, 50, |_b| 0), None);
        let empty_line = empty.report_line(0, false);
        assert!(
            empty_line.contains(
                "clock_ms=0 window_seq=0 tick_seq=0 ticks=0 searches_in_window=0 searches_total=0 searches_per_tick=0.00"
            ),
            "空窗口行格式不符：{empty_line}"
        );
    }
    /// 牙⑤（opc-07 要求）：**累计口径自洽** + 序号单调 + `clock_ms` 透传。
    /// - 相邻两行 `searches_in_window` 之和 == 后一行 `searches_total`；
    /// - `window_seq` 每窗 +1、`tick_seq` 每 tick +1（满窗 = 500）；
    /// - 行内 `clock_ms` 就是调用方传入的世界时钟（不是墙钟/Instant）。
    #[test]
    fn aoi_stats_totals_and_sequences_are_self_consistent() {
        let _guard = AoiStatsTestGuard::enabled();

        for _ in 0..2 {
            let start = aoi_stats_search_begin().expect("开启态必须有起点");
            aoi_stats_record_search(start, 25, 3, 3, 0);
        }
        let mut line1 = None;
        for _ in 0..AOI_STATS_REPORT_TICKS {
            if let Some(l) = aoi_stats_tick(1_000, std::iter::empty::<u64>()) {
                line1 = Some(l);
            }
        }
        let line1 = line1.expect("满一窗必须出行");
        assert!(
            line1.contains(
                " clock_ms=1000 window_seq=1 tick_seq=500 ticks=500 searches_in_window=2 searches_total=2 "
            ),
            "第一窗口径不符：{line1}"
        );

        for _ in 0..3 {
            let start = aoi_stats_search_begin().expect("开启态必须有起点");
            aoi_stats_record_search(start, 25, 3, 3, 0);
        }
        let mut line2 = None;
        for _ in 0..AOI_STATS_REPORT_TICKS {
            if let Some(l) = aoi_stats_tick(2_000, std::iter::empty::<u64>()) {
                line2 = Some(l);
            }
        }
        let line2 = line2.expect("第二窗必须出行");
        assert!(
            line2.contains(
                " clock_ms=2000 window_seq=2 tick_seq=1000 ticks=500 searches_in_window=3 searches_total=5 "
            ),
            "第二窗口径不符（total 必须 = 前窗 2 + 本窗 3）：{line2}"
        );
        assert!(line2.contains(" searches_total=5 "), "累计自洽：2 + 3 == 5");
    }

    /// 牙⑥：`MIR2_AOI_STATS_TICKS` 解析——缺省/非法/0 一律回落默认值，合法正整数生效。
    #[test]
    fn aoi_stats_report_ticks_env_parse_is_safe() {
        assert_eq!(parse_report_ticks(None), AOI_STATS_REPORT_TICKS);
        assert_eq!(parse_report_ticks(Some("100")), 100);
        assert_eq!(parse_report_ticks(Some(" 100 ")), 100);
        for bad in ["", "0", "-5", "abc", "1.5"] {
            assert_eq!(
                parse_report_ticks(Some(bad)),
                AOI_STATS_REPORT_TICKS,
                "非法值 {bad:?} 必须回落默认"
            );
        }
    }

    /// 牙⑦：`same_map_avg` 是**非空地图**的实体数均值；终值行带 `final=1` 且窗口未满也出行。
    #[test]
    fn aoi_stats_same_map_avg_and_final_line() {
        let _guard = AoiStatsTestGuard::enabled();
        // 两 tick：第一 tick 两张图（1、3 个实体），第二 tick 一张图（0 个 = 空图跳过）。
        assert!(aoi_stats_tick(500, [1u64, 3].into_iter()).is_none());
        assert!(aoi_stats_tick(1_000, [0u64].into_iter()).is_none());
        let line = aoi_stats_final_line(1_500).expect("窗口未满也必须出终值行");
        assert!(line.contains("final=1 "), "终值行必须带 final 标记：{line}");
        assert!(
            line.contains(" same_map_avg=2.00 "),
            "非空地图均值 (1+3)/2 = 2.00：{line}"
        );
        assert!(line.contains(" clock_ms=1500 "), "clock 透传：{line}");
        // 终值行后窗口已清空，再取一次应为 None。
        assert!(aoi_stats_final_line(2_000).is_none());
    }

    // ================= 差分骨架（phase 2 前置，卡 openmir2-aoi-incremental） =================
    //
    // 目的：给"增量实现 vs legacy 全量扫描"提供**可复用的快照 + 比较器**，并先用两颗前置牙证明
    // 骨架本身不假绿：
    //   ① 确定性牙：同一实现对同一输入跑两遍，逐项相等；
    //   ② 检出力牙：比较器必须能**自己报出**"哪一 tick、哪个观察者、少了谁"。
    // 快照里的可见集/离开集都是**有序**的——顺序本身是语义（出帧顺序受影响）。

    /// 一个 (tick, viewer) 的可观测快照。
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct TickSnapshot {
        tick: usize,
        viewer: i32,
        /// 观察者当前可见集（**有序**，来自 `visible_actors.target`）。
        visible: Vec<i32>,
        /// 本趟离开视野（**有序**）。
        removed: Vec<i32>,
        /// 本趟 `RM_UPDATEVIEWRANGE` 投递（扫描序）。
        view_updates: Vec<(i32, i32)>,
    }

    fn visible_of(store: &EntityStore, viewer: i32) -> Vec<i32> {
        match store.get(viewer) {
            Some(e) => e.visible_actors.iter().map(|v| v.target).collect(),
            None => Vec::new(),
        }
    }

    /// 比较器：**自己**产出带上下文的分歧描述（不靠 `assert!` 的裸消息）。
    ///
    /// **检查顺序（写死，保证"报第一条分歧"可复现）**：
    /// 1. `SNAPSHOT_COUNT_MISMATCH` —— **必须最先**：长度不等时 zip 会静默截断，
    ///    "先集合后计数"的实现会把"少了一整个快照"错报成集合差异；
    /// 2. `TICK_VIEWER_MISMATCH`（快照对齐校验）；
    /// 3. `VISIBLE_SET_MISMATCH`（集合成员：missing / extra）——集合先于顺序；
    /// 4. `VISIBLE_ORDER_MISMATCH`（集合相同、顺序不同）；
    /// 5. `REMOVED_SET_MISMATCH`；
    /// 6. `VIEW_UPDATES_MISMATCH`。
    ///
    /// 顺序一旦改动，同一对输入可能报出不同类别 ⇒ 报告不可复现，故写进本注释并由测试钉住。
    fn compare_snapshots(a: &[TickSnapshot], b: &[TickSnapshot]) -> Result<(), String> {
        if a.len() != b.len() {
            return Err(format!(
                "SNAPSHOT_COUNT_MISMATCH a={} b={}",
                a.len(),
                b.len()
            ));
        }
        for (x, y) in a.iter().zip(b.iter()) {
            if x.tick != y.tick || x.viewer != y.viewer {
                return Err(format!(
                    "TICK_VIEWER_MISMATCH a=({}, {}) b=({}, {})",
                    x.tick, x.viewer, y.tick, y.viewer
                ));
            }
            if x.visible != y.visible {
                let missing: Vec<i32> = x
                    .visible
                    .iter()
                    .copied()
                    .filter(|e| !y.visible.contains(e))
                    .collect();
                let extra: Vec<i32> = y
                    .visible
                    .iter()
                    .copied()
                    .filter(|e| !x.visible.contains(e))
                    .collect();
                if missing.is_empty() && extra.is_empty() {
                    return Err(format!(
                        "VISIBLE_ORDER_MISMATCH tick={} viewer={} a={:?} b={:?}",
                        x.tick, x.viewer, x.visible, y.visible
                    ));
                }
                return Err(format!(
                    "VISIBLE_SET_MISMATCH tick={} viewer={} missing={:?} extra={:?}",
                    x.tick, x.viewer, missing, extra
                ));
            }
            if x.removed != y.removed {
                return Err(format!(
                    "REMOVED_SET_MISMATCH tick={} viewer={} a={:?} b={:?}",
                    x.tick, x.viewer, x.removed, y.removed
                ));
            }
            if x.view_updates != y.view_updates {
                return Err(format!(
                    "VIEW_UPDATES_MISMATCH tick={} viewer={} a={:?} b={:?}",
                    x.tick, x.viewer, x.view_updates, y.view_updates
                ));
            }
        }
        Ok(())
    }

    /// 统一搜索入口：`Legacy` / `Incremental` 各跑一份状态副本时只差这一处。
    #[allow(clippy::too_many_arguments)]
    fn run_search(
        mode: AoiSearchMode,
        map: &mut MapGrid,
        store: &mut EntityStore,
        viewer: i32,
        now_ms: i64,
        ids: &[i32],
        inc: &mut AoiIncremental,
    ) -> SearchViewRangeOutcome {
        match mode {
            AoiSearchMode::Legacy => search_view_range_with_updates(map, store, viewer, now_ms),
            AoiSearchMode::Incremental => {
                search_view_range_incremental(map, store, viewer, now_ms, ids, inc)
            }
        }
    }

    /// 双实现驱动返回的 flag 面（每快照一份 `(target, flag)` 有序快照）。
    type FlagsVec = Vec<Vec<(i32, u8)>>;
    /// fuzz 双实现的完整返回。
    type FuzzRun = (Vec<TickSnapshot>, Vec<String>, FlagsVec, AoiIncCounters);
    /// 矩阵驱动的完整返回。
    type DriveRun = (Vec<TickSnapshot>, usize, AoiIncCounters, FlagsVec);
    /// 场景级别的完整返回。
    type DiffRun = (Vec<TickSnapshot>, FlagsVec, AoiIncCounters);

    /// 确定性场景（既有牙用的 legacy 入口）。
    fn run_diff_scenario() -> Vec<TickSnapshot> {
        run_diff_scenario_mode(AoiSearchMode::Legacy).0
    }

    /// 确定性场景：3 个玩家（view_range=5）+ 一片怪；每 tick 加一只怪、切一只怪的 Ghost 标记，
    /// 再让每个玩家扫一遍。`mode` 决定走哪条实现 —— 双实现对拍的核心驱动。
    fn run_diff_scenario_mode(mode: AoiSearchMode) -> DiffRun {
        let mut map = MapGrid::new(32, 32);
        let mut store = EntityStore::new();
        store.insert(play_viewer(1, 10, 10, 5));
        store.insert(play_viewer(2, 14, 10, 5));
        store.insert(play_viewer(3, 28, 28, 5));
        let mut next_id = 100;
        for dy in -3..=3 {
            for dx in -3..=3 {
                let (x, y) = (10 + dx, 10 + dy);
                store.insert(monster_entity(next_id, x, y, 5));
                put_typed(&mut map, next_id, x, y, CellType::Monster, 0);
                next_id += 1;
            }
        }
        let mut inc = AoiIncremental::default();
        let mut snaps = Vec::new();
        let mut flags = Vec::new();
        for tick in 0..12i64 {
            // 新怪逐步进入视野（位置随 tick 变化）。
            let x = 10 + i32::try_from(tick % 4).unwrap_or(0);
            let y = 13;
            store.insert(monster_entity(next_id, x, y, 5));
            put_typed(&mut map, next_id, x, y, CellType::Monster, tick);
            next_id += 1;
            // Ghost 标记来回切（影响可见性过滤）。
            let ghost_id = 100 + i32::try_from(tick % 5).unwrap_or(0);
            if let Some(e) = store.get_mut(ghost_id) {
                e.life_cycle.ghost = tick % 2 == 0;
            }
            let ids = store.order_index();
            for viewer in [1, 2, 3] {
                let out = run_search(
                    mode,
                    &mut map,
                    &mut store,
                    viewer,
                    tick * 1000,
                    &ids,
                    &mut inc,
                );
                snaps.push(TickSnapshot {
                    tick: usize::try_from(tick).unwrap_or(0),
                    viewer,
                    visible: visible_of(&store, viewer),
                    removed: out.removed.clone(),
                    view_updates: out.view_updates.clone(),
                });
                flags.push(visible_snapshot(&store, viewer));
            }
        }
        (snaps, flags, inc.counters())
    }

    /// 固定种子 fuzz：LCG 生成操作序列（加怪 / 切 Ghost / 什么都不做），逐步重扫全部玩家。
    /// 返回 (快照, 操作日志)——**日志用于分歧时复现**。
    fn run_fuzz_mode(seed: u64, steps: usize, mode: AoiSearchMode) -> FuzzRun {
        let mut state = seed;
        let mut next = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as u32
        };
        let mut map = MapGrid::new(32, 32);
        let mut store = EntityStore::new();
        store.insert(play_viewer(1, 10, 10, 5));
        store.insert(play_viewer(2, 15, 12, 5));
        let mut next_id = 200;
        let mut ops = Vec::new();
        let mut snaps = Vec::new();
        let mut flags = Vec::new();
        let mut inc = AoiIncremental::default();
        for step in 0..steps {
            let op = next() % 3;
            match op {
                0 => {
                    let x = 6 + i32::try_from(next() % 12).unwrap_or(0);
                    let y = 6 + i32::try_from(next() % 12).unwrap_or(0);
                    store.insert(monster_entity(next_id, x, y, 5));
                    put_typed(&mut map, next_id, x, y, CellType::Monster, step as i64);
                    ops.push(format!("step={step} add id={next_id} at=({x},{y})"));
                    next_id += 1;
                }
                1 => {
                    let id = 200 + i32::try_from(next() % 8).unwrap_or(0);
                    let flag = next() % 2 == 0;
                    if let Some(e) = store.get_mut(id) {
                        e.life_cycle.ghost = flag;
                        ops.push(format!("step={step} ghost id={id} flag={flag}"));
                    } else {
                        ops.push(format!("step={step} ghost id={id} skipped(absent)"));
                    }
                }
                _ => ops.push(format!("step={step} nop")),
            }
            let ids = store.order_index();
            for viewer in [1, 2] {
                let out = run_search(
                    mode,
                    &mut map,
                    &mut store,
                    viewer,
                    i64::try_from(step).unwrap_or(0) * 1000,
                    &ids,
                    &mut inc,
                );
                snaps.push(TickSnapshot {
                    tick: step,
                    viewer,
                    visible: visible_of(&store, viewer),
                    removed: out.removed.clone(),
                    view_updates: out.view_updates.clone(),
                });
                flags.push(visible_snapshot(&store, viewer));
            }
        }
        (snaps, ops, flags, inc.counters())
    }

    /// 既有确定性牙用的 legacy 入口。
    fn run_fuzz(seed: u64, steps: usize) -> (Vec<TickSnapshot>, Vec<String>) {
        let (snaps, ops, _, _) = run_fuzz_mode(seed, steps, AoiSearchMode::Legacy);
        (snaps, ops)
    }

    /// 牙①（确定性）：同一实现对同一场景跑两遍 ⇒ 逐项相等。
    #[test]
    fn aoi_diff_skeleton_is_deterministic() {
        let a = run_diff_scenario();
        let b = run_diff_scenario();
        match compare_snapshots(&a, &b) {
            Ok(()) => println!(
                "[AOI_DIFF] DETERMINISM_OK snapshots={} sample={:?}",
                a.len(),
                a.get(a.len() / 2)
            ),
            Err(e) => panic!("确定性牙红（同实现两遍不一致）：{e}"),
        }
        assert!(a.len() >= 30, "场景至少 12 tick × 3 viewer");
        assert!(
            a.iter().any(|s| s.visible.len() >= 2),
            "场景必须产生非平凡可见集（否则检出力牙没有靶子）"
        );
    }

    /// 牙②（检出力）：一侧故意丢一个可见实体 ⇒ 比较器必须报出 tick / viewer / 少了谁。
    #[test]
    fn aoi_diff_harness_detects_a_dropped_entity() {
        let a = run_diff_scenario();
        let mut b = run_diff_scenario();
        let (tick, viewer, dropped) = {
            let target = b
                .iter_mut()
                .find(|s| s.visible.len() >= 2)
                .expect("场景里必须有一个可见集 ≥2 的快照");
            let dropped = target.visible.remove(0);
            (target.tick, target.viewer, dropped)
        };
        let err = compare_snapshots(&a, &b).expect_err("丢掉一个可见实体后比较器必须报红");
        println!(
            "[AOI_DIFF] DETECTION_RED tick={} viewer={} dropped={} msg={}",
            tick, viewer, dropped, err
        );
        assert!(err.contains("VISIBLE_SET_MISMATCH"), "{err}");
        assert!(err.contains(&format!("tick={tick}")), "{err}");
        assert!(err.contains(&format!("viewer={viewer}")), "{err}");
        assert!(err.contains(&format!("missing=[{dropped}]")), "{err}");
    }

    /// 牙③：**顺序**类分歧必须被抓到（集合相同、顺序不同）。
    #[test]
    fn aoi_diff_harness_detects_order_mismatch() {
        let a = run_diff_scenario();
        let mut b = run_diff_scenario();
        let (tick, viewer) = {
            let target = b
                .iter_mut()
                .find(|s| s.visible.len() >= 2)
                .expect("需要可见集 ≥2 的快照");
            target.visible.swap(0, 1);
            (target.tick, target.viewer)
        };
        let err = compare_snapshots(&a, &b).expect_err("顺序不同必须报红");
        println!("[AOI_DIFF] ORDER_RED tick={tick} viewer={viewer} msg={err}");
        assert!(err.contains("VISIBLE_ORDER_MISMATCH"), "{err}");
    }

    /// 牙④：**removed** 分歧必须被抓到。
    #[test]
    fn aoi_diff_harness_detects_removed_mismatch() {
        let a = run_diff_scenario();
        let mut b = run_diff_scenario();
        let idx = b.len() / 2;
        b[idx].removed.push(999_999);
        let err = compare_snapshots(&a, &b).expect_err("removed 不同必须报红");
        println!(
            "[AOI_DIFF] REMOVED_RED tick={} viewer={} msg={err}",
            b[idx].tick, b[idx].viewer
        );
        assert!(err.contains("REMOVED_SET_MISMATCH"), "{err}");
    }

    /// 牙⑤：**view_updates** 分歧必须被抓到。
    #[test]
    fn aoi_diff_harness_detects_view_updates_mismatch() {
        let a = run_diff_scenario();
        let mut b = run_diff_scenario();
        let idx = b.len() / 3;
        b[idx].view_updates.push((-1, -1));
        let err = compare_snapshots(&a, &b).expect_err("view_updates 不同必须报红");
        println!(
            "[AOI_DIFF] VIEW_UPDATES_RED tick={} viewer={} msg={err}",
            b[idx].tick, b[idx].viewer
        );
        assert!(err.contains("VIEW_UPDATES_MISMATCH"), "{err}");
    }

    /// 牙⑥：**快照数量**分歧必须被抓到（少一个快照）。
    #[test]
    fn aoi_diff_harness_detects_count_mismatch() {
        let a = run_diff_scenario();
        let mut b = run_diff_scenario();
        b.pop();
        let err = compare_snapshots(&a, &b).expect_err("快照数量不同必须报红");
        println!("[AOI_DIFF] COUNT_RED msg={err}");
        assert!(err.contains("SNAPSHOT_COUNT_MISMATCH"), "{err}");
    }

    /// 牙⑦：固定种子 fuzz——**同种子两遍完全一致**（确定性延伸）；分歧时 dump 操作日志。
    #[test]
    fn aoi_diff_fuzz_same_seed_is_deterministic() {
        const SEED: u64 = 0x5EED_1234;
        const STEPS: usize = 120;
        let (a, ops_a) = run_fuzz(SEED, STEPS);
        let (b, ops_b) = run_fuzz(SEED, STEPS);
        assert_eq!(ops_a, ops_b, "同种子的操作序列必须一致");
        match compare_snapshots(&a, &b) {
            Ok(()) => println!(
                "[AOI_DIFF] FUZZ_OK seed=0x{SEED:X} steps={STEPS} snapshots={} ops={}",
                a.len(),
                ops_a.len()
            ),
            Err(e) => panic!(
                "fuzz 同种子两遍不一致：{e}\n操作日志（前 20 条）：{:?}",
                &ops_a[..ops_a.len().min(20)]
            ),
        }
        assert!(a.len() == STEPS * 2, "每 step 两个观察者各一条快照");
    }

    // ================= 覆盖矩阵（设计 §4.2 六类）：先只验"场景良构 + 确定性" =================
    //
    // 这些场景函数同时是增量实现的对照输入：现阶段的绿只证明"同实现两遍一致"，
    // 等增量实现接上后，同一批场景必须 legacy-vs-incremental 也全绿（等价性的唯一标准）。

    /// 从地图格子里摘掉一个对象（按 `cell_obj_id` 定位，保留其余对象顺序）。
    fn remove_from_cell(map: &mut MapGrid, id: i32, x: i32, y: i32) {
        let (cell, ok) = map.get_cell_info_mut(x, y);
        if ok {
            if let Some(i) = cell.obj_list.iter().position(|c| c.cell_obj_id == id) {
                cell.remove_at(i);
            }
        }
    }

    /// 每 tick、每观察者做一次**集合对齐**（opc-07 要求"随矩阵走"）：
    /// legacy 实际遍历的候选 id 集合 必须 == `aoi_snapshot_from_map` 在该观察者窗口内的 id 集合。
    /// 不相等 ⇒ 该场景的差分结论无效，**立即停**。
    fn assert_candidate_universe_aligned(
        scenario: &str,
        map: &MapGrid,
        store: &EntityStore,
        viewer: i32,
        tick: usize,
    ) {
        let (vx, vy, _) = store.pos(viewer).expect("观察者必须在 store 里");
        let range = store.get(viewer).map_or(0, |e| e.view_range);
        let mut got = aoi_last_scan_universe();
        got.sort_unstable();
        got.dedup();
        let snap = aoi_snapshot_from_map(map);
        let mut expected: Vec<i32> = snap
            .iter()
            .filter(|(_, (x, y))| (*x - vx).abs() <= range && (*y - vy).abs() <= range)
            .map(|(id, _)| *id)
            .collect();
        expected.sort_unstable();
        if got != expected {
            let snap_only: Vec<i32> = expected
                .iter()
                .copied()
                .filter(|i| !got.contains(i))
                .collect();
            let legacy_only: Vec<i32> = got
                .iter()
                .copied()
                .filter(|i| !expected.contains(i))
                .collect();
            panic!(
                "CANDIDATE_SET_MISMATCH tick={tick} scenario={scenario} viewer={viewer} snapshot_only={snap_only:?} legacy_only={legacy_only:?}"
            );
        }
    }

    /// **peer 第 2 条**：快照必须从**实体集合**构造（O(实体)，不是 O(格)）。这里证明实体口径的
    /// 快照与格子口径的候选全集（`aoi_snapshot_from_map`）逐 id 相等，否则只是换了个来源。
    fn assert_entity_snapshot_equals_cell_snapshot(
        scenario: &str,
        map: &MapGrid,
        inc: &AoiIncremental,
        tick: usize,
    ) {
        let entity_based: Vec<i32> = inc.snapshot_ids_for_test();
        let mut cell_based: Vec<i32> = aoi_snapshot_from_map(map).keys().copied().collect();
        cell_based.sort_unstable();
        assert_eq!(
            entity_based, cell_based,
            "ENTITY_SNAPSHOT_MISMATCH tick={tick} scenario={scenario}"
        );
    }

    /// 通用驱动：每 tick 先执行 `step(tick)` 变更世界，再让每个观察者扫一遍、记快照，
    /// 并**逐 tick 做对齐断言**（对齐不过直接 panic，该场景结论作废）。
    ///
    /// `mode` 决定实现：legacy 档核对「legacy 实际遍历的候选全集 == 格子口径快照」；
    /// 增量档核对「实体口径快照 == 格子口径候选全集」。
    fn drive(
        scenario: &str,
        ticks: usize,
        viewers: &[i32],
        mode: AoiSearchMode,
        mut step: impl FnMut(&mut MapGrid, &mut EntityStore, usize),
    ) -> DriveRun {
        aoi_universe_capture_set(true);
        let mut map = MapGrid::new(32, 32);
        let mut store = EntityStore::new();
        for viewer in viewers {
            store.insert(play_viewer(*viewer, 10, 10, 5));
        }
        let mut inc = AoiIncremental::default();
        let mut snaps = Vec::new();
        let mut flags = Vec::new();
        let mut aligned = 0usize;
        for tick in 0..ticks {
            step(&mut map, &mut store, tick);
            let now = i64::try_from(tick).unwrap_or(0) * 1000;
            let ids = store.order_index();
            for viewer in viewers {
                let out = run_search(mode, &mut map, &mut store, *viewer, now, &ids, &mut inc);
                match mode {
                    AoiSearchMode::Legacy => {
                        assert_candidate_universe_aligned(scenario, &map, &store, *viewer, tick);
                    }
                    AoiSearchMode::Incremental => {
                        assert_entity_snapshot_equals_cell_snapshot(scenario, &map, &inc, tick);
                    }
                }
                aligned += 1;
                snaps.push(TickSnapshot {
                    tick,
                    viewer: *viewer,
                    visible: visible_of(&store, *viewer),
                    removed: out.removed.clone(),
                    view_updates: out.view_updates.clone(),
                });
                flags.push(visible_snapshot(&store, *viewer));
            }
        }
        aoi_universe_capture_set(false);
        (snaps, aligned, inc.counters(), flags)
    }

    /// 场景判据（opc-07）：① legacy 自身两遍逐项相等（既有确定性牙）；
    /// ② **legacy vs incremental 逐项相等**（含 `view_updates` 顺序与 flag 面）；
    /// ③ 增量路径**确实被执行**（`inc_used >= 1`，否则"相等"只是 legacy-vs-legacy）。
    fn assert_scenario_equivalent(name: &str, run: impl FnMut(AoiSearchMode) -> DriveRun) {
        assert_scenario_equivalent_with_rate(name, None, run);
    }

    /// 同上，另加 `inc_rate ≥ min_inc_rate` 的验收线（opc-07 第 3 步：窗口移动场景 ≥ 0.8）。
    fn assert_scenario_equivalent_min_inc_rate(
        name: &str,
        min_inc_rate: f64,
        run: impl FnMut(AoiSearchMode) -> DriveRun,
    ) {
        assert_scenario_equivalent_with_rate(name, Some(min_inc_rate), run);
    }

    fn assert_scenario_equivalent_with_rate(
        name: &str,
        min_inc_rate: Option<f64>,
        mut run: impl FnMut(AoiSearchMode) -> DriveRun,
    ) {
        let (a, aligned_a, _, flags_a) = run(AoiSearchMode::Legacy);
        let (b, aligned_b, _, _) = run(AoiSearchMode::Legacy);
        match compare_snapshots(&a, &b) {
            Ok(()) => {}
            Err(e) => panic!("[AOI_MATRIX] {name} 非确定：{e}"),
        }
        assert_eq!(aligned_a, aligned_b, "{name}: 对齐检查次数必须一致");
        assert!(aligned_a >= a.len(), "{name}: 每个快照都应对齐检查过");
        assert!(!a.is_empty(), "{name}: 场景必须产生快照");

        let (inc, aligned_inc, counters, flags_inc) = run(AoiSearchMode::Incremental);
        if let Err(e) = compare_snapshots(&a, &inc) {
            panic!("[AOI_MATRIX] {name} legacy != incremental：{e}");
        }
        assert_eq!(aligned_a, aligned_inc, "{name}: 两档对齐检查次数必须一致");
        assert_eq!(
            flags_a, flags_inc,
            "{name}: flag 面（target+flag 有序）必须逐项相等"
        );
        assert!(
            counters.inc_path_used >= 1,
            "{name}: 增量路径必须真的被执行（否则只是 legacy-vs-legacy）：{}",
            counters.describe()
        );
        if let Some(min) = min_inc_rate {
            assert!(
                counters.inc_rate() + 1e-9 >= min,
                "{name}: inc_rate 必须 ≥ {min:.2}（当前 {:.3}）：{}",
                counters.inc_rate(),
                counters.describe()
            );
        }
        println!(
            "[AOI_MATRIX] {name} OK snapshots={} aligned_checks={} nonzero_visible={} legacy_vs_incremental=EQ {}",
            a.len(),
            aligned_a,
            a.iter().filter(|s| !s.visible.is_empty()).count(),
            counters.describe()
        );
    }

    /// 矩阵①：实体**进入格子**（窗内中心 / 边界格 x=15 / 窗外 x=20 三种位置各来一只）。
    #[test]
    fn aoi_matrix_entity_enters_cell() {
        assert_scenario_equivalent("entity_enters_cell", |mode| {
            drive("entity_enters_cell", 6, &[1], mode, |map, store, tick| {
                if (2..=4).contains(&tick) {
                    let x = 10 + i32::try_from(tick).unwrap_or(0) + 2;
                    let id = 300 + i32::try_from(tick).unwrap_or(0);
                    store.insert(monster_entity(id, x, 10, 5));
                    put_typed(map, id, x, 10, CellType::Monster, tick as i64);
                }
            })
        });
    }

    /// 矩阵②：实体**离开格子**（先在场、随后从 store 与地图同时摘除）。
    #[test]
    fn aoi_matrix_entity_leaves_cell() {
        assert_scenario_equivalent("entity_leaves_cell", |mode| {
            drive("entity_leaves_cell", 6, &[1], mode, |map, store, tick| {
                if tick == 0 {
                    store.insert(monster_entity(400, 13, 10, 5));
                    put_typed(map, 400, 13, 10, CellType::Monster, 0);
                }
                if tick == 3 {
                    remove_from_cell(map, 400, 13, 10);
                    store.remove(400);
                }
            })
        });
    }

    /// 矩阵③：**观察者移动**（set_xy 平移；窗口随之平移）。
    #[test]
    fn aoi_matrix_viewer_moves() {
        assert_scenario_equivalent_min_inc_rate("viewer_moves", 0.8, |mode| {
            drive("viewer_moves", 6, &[1, 2], mode, |map, store, tick| {
                if tick == 0 {
                    for id in 500..510 {
                        let x = 12 + (id - 500);
                        store.insert(monster_entity(id, x, 10, 5));
                        put_typed(map, id, x, 10, CellType::Monster, 0);
                    }
                }
                let _ = store.set_xy(1, 10 + i32::try_from(tick).unwrap_or(0), 10);
            })
        });
    }

    /// 矩阵④：**状态变化**（Ghost 来回切）。
    #[test]
    fn aoi_matrix_state_toggle() {
        assert_scenario_equivalent("state_toggle", |mode| {
            drive("state_toggle", 6, &[1], mode, |map, store, tick| {
                if tick == 0 {
                    for id in 600..606 {
                        store.insert(monster_entity(id, 11 + (id - 600), 11, 5));
                        put_typed(map, id, 11 + (id - 600), 11, CellType::Monster, 0);
                    }
                }
                if let Some(e) = store.get_mut(600 + i32::try_from(tick % 3).unwrap_or(0)) {
                    e.life_cycle.ghost = tick % 2 == 0;
                }
            })
        });
    }

    /// 矩阵⑤：**上下线**（候选实体上线/下线 + 观察者中途加入）。
    #[test]
    fn aoi_matrix_online_offline() {
        assert_scenario_equivalent("online_offline", |mode| {
            drive("online_offline", 6, &[1, 2], mode, |map, store, tick| {
                if tick == 1 {
                    store.insert(monster_entity(700, 12, 12, 5));
                    put_typed(map, 700, 12, 12, CellType::Monster, 1);
                }
                if tick == 3 {
                    remove_from_cell(map, 700, 12, 12);
                    store.remove(700);
                }
            })
        });
    }

    /// 矩阵⑥：**触发时机**（搜索间隔门）：同 now_ms 连续两趟扫描必须记录可复现的快照序列。
    /// 矩阵⑦（第 2 步）：**实体跨格换观察者**——旧格只被观察者 1 覆盖、新格只被观察者 2
    /// 覆盖。删掉 `moved` 支后观察者 1 收不到更新（可见集会留着已走远的怪）⇒ 本用例红。
    #[test]
    fn aoi_matrix_entity_crosses_cell() {
        assert_scenario_equivalent_min_inc_rate("entity_crosses_cell", 0.8, |mode| {
            let mut map = MapGrid::new(32, 32);
            let mut store = EntityStore::new();
            store.insert(play_viewer(1, 10, 10, 5));
            store.insert(play_viewer(2, 25, 10, 5));
            // 第三格观察者：窗口 (5..=15, 23..=33)，既不含旧格 (13,10) 也不含新格 (22,10)。
            store.insert(play_viewer(3, 10, 28, 5));
            aoi_universe_capture_set(true);
            let mut inc = AoiIncremental::default();
            let mut snaps = Vec::new();
            let mut flags = Vec::new();
            let mut aligned = 0usize;
            for tick in 0..5usize {
                if tick == 0 {
                    store.insert(monster_entity(900, 13, 10, 5));
                    put_typed(&mut map, 900, 13, 10, CellType::Monster, 0);
                }
                if tick == 2 || tick == 3 {
                    // tick 2：旧格 -> 新格（观察者 1 掉出、观察者 2 加入）；
                    // tick 3：**再移回来**（钉住缓存成员表：离开时必须从 `visible_set` 摘掉，
                    //         否则回来时会被当成"已在列表"而漏加 —— visible-set-remove 牙）。
                    let (from_x, to_x) = if tick == 2 { (13, 22) } else { (22, 13) };
                    let moved = map.move_object(
                        crate::map::MoveRequest {
                            from_x,
                            from_y: 10,
                            actor_id: 900,
                            to_x,
                            to_y: 10,
                            ignore_block: true,
                            add_time: i64::try_from(tick).unwrap_or(0),
                            cert_cell_type: CellType::Monster,
                        },
                        |_| false,
                    );
                    assert!(moved, "跨格移动必须成功");
                    let _ = store.set_xy(900, to_x, 10);
                }
                let ids = store.order_index();
                for viewer in [1, 2, 3] {
                    let out = run_search(
                        mode,
                        &mut map,
                        &mut store,
                        viewer,
                        i64::try_from(tick).unwrap_or(0) * 1000,
                        &ids,
                        &mut inc,
                    );
                    match mode {
                        AoiSearchMode::Legacy => {
                            assert_candidate_universe_aligned(
                                "entity_crosses_cell",
                                &map,
                                &store,
                                viewer,
                                tick,
                            );
                        }
                        AoiSearchMode::Incremental => {
                            assert_entity_snapshot_equals_cell_snapshot(
                                "entity_crosses_cell",
                                &map,
                                &inc,
                                tick,
                            );
                        }
                    }
                    aligned += 1;
                    snaps.push(TickSnapshot {
                        tick,
                        viewer,
                        visible: visible_of(&store, viewer),
                        removed: out.removed.clone(),
                        view_updates: out.view_updates.clone(),
                    });
                    flags.push(visible_snapshot(&store, viewer));
                }
            }
            aoi_universe_capture_set(false);
            if mode == AoiSearchMode::Incremental {
                // **opc-07 第 2 条**：moved 只通知 `cell_viewers[旧格] ∪ [新格]` 的覆盖者。
                // 第三格观察者若被保守实现「通知所有观察者」，它的复评计数会变正；
                // 它的可观测面（可见集/`view_updates`）在两种实现下相同，所以必须用计数区分。
                assert_eq!(
                    inc.touched_for_test(3),
                    0,
                    "第三格观察者不得被 moved 通知：{}",
                    inc.counters().describe()
                );
                assert!(
                    inc.touched_for_test(1) > 0,
                    "旧格覆盖者必须收到 moved 更新：{}",
                    inc.counters().describe()
                );
                assert!(
                    inc.touched_for_test(2) > 0,
                    "新格覆盖者必须收到 moved 更新：{}",
                    inc.counters().describe()
                );
                // 第三格观察者的 `view_updates` / 可见集全程为空（显式钉住，别只看计数）。
                assert!(
                    snaps
                        .iter()
                        .filter(|s| s.viewer == 3)
                        .all(|s| s.visible.is_empty() && s.view_updates.is_empty()),
                    "第三格观察者的可观测面必须全程为空"
                );
            }
            (snaps, aligned, inc.counters(), flags)
        });
    }

    /// 第 3 步兜底（opc-07 第 3 条）：窗口一次平移 **超过阈值** ⇒ 整扫（counter 可证）；
    /// 阈值内（恰好 = 阈值）⇒ 窗口差分。两条路都覆盖，否则兜底分支等于没测。
    #[test]
    fn aoi_incremental_window_jump_falls_back() {
        let run = |mode: AoiSearchMode| {
            let mut map = MapGrid::new(64, 64);
            let mut store = EntityStore::new();
            store.insert(play_viewer(1, 10, 10, 5));
            for id in 1..=6 {
                let x = 8 + id;
                store.insert(monster_entity(100 + id, x, 10, 5));
                put_typed(&mut map, 100 + id, x, 10, CellType::Monster, 0);
            }
            let mut inc = AoiIncremental::default();
            let mut snaps = Vec::new();
            let mut flags = Vec::new();
            for tick in 0..3usize {
                if tick == 1 {
                    // 恰好 = 阈值：走窗口差分。
                    let _ = store.set_xy(1, 10 + AOI_WINDOW_DIFF_MAX_SHIFT, 10);
                }
                if tick == 2 {
                    // 超过阈值 1 格：必须走整扫兜底。
                    let _ = store.set_xy(1, 10 + AOI_WINDOW_DIFF_MAX_SHIFT + 1 + 5, 10);
                }
                let ids = store.order_index();
                let out = run_search(
                    mode,
                    &mut map,
                    &mut store,
                    1,
                    i64::try_from(tick).unwrap_or(0) * 1000,
                    &ids,
                    &mut inc,
                );
                snaps.push(TickSnapshot {
                    tick,
                    viewer: 1,
                    visible: visible_of(&store, 1),
                    removed: out.removed.clone(),
                    view_updates: out.view_updates.clone(),
                });
                flags.push(visible_snapshot(&store, 1));
            }
            (snaps, flags, inc.counters())
        };
        let (legacy, flags_legacy, _) = run(AoiSearchMode::Legacy);
        let (inc, flags_inc, counters) = run(AoiSearchMode::Incremental);
        if let Err(e) = compare_snapshots(&legacy, &inc) {
            panic!("[AOI_INC] 窗口跳变兜底与 legacy 不等：{e}");
        }
        assert_eq!(flags_legacy, flags_inc, "flag 面必须逐项相等");
        assert_eq!(
            counters.fallback_window_changed,
            1,
            "跨阈值平移必须整扫兜底：{}",
            counters.describe()
        );
        assert_eq!(
            counters.inc_path_used,
            1,
            "阈值内的平移必须走窗口差分：{}",
            counters.describe()
        );
        println!(
            "[AOI_INC] WINDOW_JUMP_OK fallback_window={} {}",
            counters.fallback_window_changed,
            counters.describe()
        );
    }

    /// 窗口差分的**离开项**牙：观察者移走后，旧窗口里仍然可见的实体必须从其可见集移除。
    /// 删掉 `window_diff` 的「可见集里已离开新窗口的 → 复评」这一步 ⇒ 本用例红。
    #[test]
    fn aoi_incremental_window_diff_removes_leaving_entities() {
        let run = |mode: AoiSearchMode| {
            let mut map = MapGrid::new(64, 64);
            let mut store = EntityStore::new();
            store.insert(play_viewer(1, 10, 10, 3));
            store.insert(monster_entity(7, 7, 10, 3));
            put_typed(&mut map, 7, 7, 10, CellType::Monster, 0);
            let mut inc = AoiIncremental::default();
            let mut snaps = Vec::new();
            for tick in 0..3usize {
                if tick == 1 {
                    // 窗口 (7..=13) -> (11..=17)：x=7 的怪离开视野。
                    let _ = store.set_xy(1, 14, 10);
                }
                let ids = store.order_index();
                let out = run_search(
                    mode,
                    &mut map,
                    &mut store,
                    1,
                    i64::try_from(tick).unwrap_or(0) * 1000,
                    &ids,
                    &mut inc,
                );
                snaps.push(TickSnapshot {
                    tick,
                    viewer: 1,
                    visible: visible_of(&store, 1),
                    removed: out.removed.clone(),
                    view_updates: out.view_updates.clone(),
                });
            }
            (snaps, inc.counters())
        };
        let (legacy, _) = run(AoiSearchMode::Legacy);
        let (inc, counters) = run(AoiSearchMode::Incremental);
        if let Err(e) = compare_snapshots(&legacy, &inc) {
            panic!("[AOI_INC] 窗口差分的离开项缺失：{e}");
        }
        assert!(
            !inc.last().is_some_and(|s| s.visible.contains(&7)),
            "移出窗口的实体必须离开可见集"
        );
        assert_eq!(legacy[1].removed, vec![7], "legacy 必须报 7 离开");
        println!("[AOI_INC] WDIFF_LEAVE_OK {}", counters.describe());
    }

    /// 窗口差分的**覆盖表维护**牙：观察者移动后，新覆盖格子里后续出现的实体必须能被派发到。
    /// 删掉 `window_diff` 里「进入新窗口的格子 → `cell_viewers` 加我」这一步 ⇒ 本用例红。
    #[test]
    fn aoi_incremental_window_diff_updates_coverage() {
        let run = |mode: AoiSearchMode| {
            let mut map = MapGrid::new(64, 64);
            let mut store = EntityStore::new();
            store.insert(play_viewer(1, 10, 10, 3));
            let mut inc = AoiIncremental::default();
            let mut snaps = Vec::new();
            for tick in 0..4usize {
                if tick == 1 {
                    // 窗口 (7..=13) -> (10..=16)：新覆盖 x=14..16。
                    let _ = store.set_xy(1, 13, 10);
                }
                if tick == 2 {
                    // 该格只有移动后的窗口才覆盖（x=15）。
                    store.insert(monster_entity(900, 15, 10, 3));
                    put_typed(&mut map, 900, 15, 10, CellType::Monster, 2);
                }
                let ids = store.order_index();
                let out = run_search(
                    mode,
                    &mut map,
                    &mut store,
                    1,
                    i64::try_from(tick).unwrap_or(0) * 1000,
                    &ids,
                    &mut inc,
                );
                snaps.push(TickSnapshot {
                    tick,
                    viewer: 1,
                    visible: visible_of(&store, 1),
                    removed: out.removed.clone(),
                    view_updates: out.view_updates.clone(),
                });
            }
            (snaps, inc.counters())
        };
        let (legacy, _) = run(AoiSearchMode::Legacy);
        let (inc, counters) = run(AoiSearchMode::Incremental);
        if let Err(e) = compare_snapshots(&legacy, &inc) {
            panic!("[AOI_INC] 窗口覆盖表维护不足：{e}");
        }
        assert!(
            inc.last().is_some_and(|s| s.visible.contains(&900)),
            "移动后新覆盖的格子里出现的实体必须可见"
        );
        println!("[AOI_INC] WDIFF_COVERAGE_OK {}", counters.describe());
    }

    /// `[AOI_IDX]` 分桶（opc-07 第 5 条）：快照 / feed / 窗口差分各自单独累计；
    /// 窗口差分只在发生移动的那一趟计数。
    #[test]
    fn aoi_idx_reports_sub_phase_buckets() {
        let _guard = AoiStatsTestGuard::enabled();
        let mut map = MapGrid::new(32, 32);
        let mut store = EntityStore::new();
        store.insert(play_viewer(1, 10, 10, 5));
        store.insert(monster_entity(2, 12, 10, 5));
        put_typed(&mut map, 2, 12, 10, CellType::Monster, 0);
        let mut inc = AoiIncremental::default();
        for tick in 0..3i64 {
            if tick == 2 {
                let _ = store.set_xy(1, 11, 10);
            }
            let ids = store.order_index();
            let _ =
                search_view_range_incremental(&mut map, &mut store, 1, tick * 1000, &ids, &mut inc);
        }
        assert!(aoi_stats_tick(2_000, std::iter::empty::<u64>()).is_none());
        let line = aoi_stats_final_line(2_000).expect("有样本必须出终值行");
        assert!(line.contains("[AOI_IDX]"), "必须带索引行：{line}");
        assert!(line.contains(" idx_snap_avg="), "{line}");
        assert!(line.contains(" idx_feed_avg="), "{line}");
        assert!(
            line.contains(" idx_wdiff_count=1 "),
            "窗口差分只应发生一次：{line}"
        );
        println!("[AOI_IDX] SUBPHASE_OK {line}");
    }

    #[test]
    fn aoi_matrix_search_gate() {
        assert_scenario_equivalent("search_gate", |mode| {
            let mut map = MapGrid::new(32, 32);
            let mut store = EntityStore::new();
            store.insert(play_viewer(1, 10, 10, 5));
            store.insert(monster_entity(800, 12, 10, 5));
            put_typed(&mut map, 800, 12, 10, CellType::Monster, 0);
            aoi_universe_capture_set(true);
            let mut inc = AoiIncremental::default();
            let mut snaps = Vec::new();
            let mut flags = Vec::new();
            let mut aligned = 0usize;
            // 同一 now_ms 连扫三趟（间隔门未到期）——逐趟记录并逐趟做集合对齐。
            for pass in 0..3usize {
                let ids = store.order_index();
                let out = run_search(mode, &mut map, &mut store, 1, 0, &ids, &mut inc);
                match mode {
                    AoiSearchMode::Legacy => {
                        assert_candidate_universe_aligned("search_gate", &map, &store, 1, pass);
                    }
                    AoiSearchMode::Incremental => {
                        assert_entity_snapshot_equals_cell_snapshot(
                            "search_gate",
                            &map,
                            &inc,
                            pass,
                        );
                    }
                }
                aligned += 1;
                snaps.push(TickSnapshot {
                    tick: pass,
                    viewer: 1,
                    visible: visible_of(&store, 1),
                    removed: out.removed.clone(),
                    view_updates: out.view_updates.clone(),
                });
                flags.push(visible_snapshot(&store, 1));
            }
            aoi_universe_capture_set(false);
            (snaps, aligned, inc.counters(), flags)
        });
    }

    /// phase 2 契约：`AoiChangeFeed` 的判空/清空/计数语义（实现与馈送方共同依赖）。
    #[test]
    fn aoi_change_feed_basic_contract() {
        let mut feed = AoiChangeFeed::default();
        assert!(feed.is_empty());
        assert_eq!(feed.len(), 0);
        feed.moved.push((7, (1, 2), (1, 3)));
        feed.entered.push(8);
        feed.left.push(9);
        assert!(!feed.is_empty());
        assert_eq!(feed.len(), 3);
        feed.clear();
        assert!(feed.is_empty());
        assert_eq!(feed.len(), 0);
    }

    /// 派生 feed 的完备性语义：进/出/跨格/同格微动四类各一条，且顺序确定。
    #[test]
    fn aoi_derived_feed_covers_all_transitions() {
        let mut prev = AoiCellSnapshot::new();
        prev.insert(1, (0, 0));
        prev.insert(2, (1, 1));
        prev.insert(4, (5, 5));
        let mut curr = AoiCellSnapshot::new();
        curr.insert(1, (0, 1)); // 跨格
        curr.insert(3, (2, 2)); // 新进
        curr.insert(4, (5, 5)); // 同格微动（不在快照层面体现）
        let feed = derive_aoi_change_feed(&prev, &curr);
        assert_eq!(feed.moved, vec![(1, (0, 0), (0, 1))]);
        assert_eq!(feed.entered, vec![3]);
        assert_eq!(feed.left, vec![2]);
        assert_eq!(feed.len(), 3);

        // 空对空 ⇒ 空 feed（退化形态）。
        let empty = derive_aoi_change_feed(&AoiCellSnapshot::new(), &AoiCellSnapshot::new());
        assert!(empty.is_empty());
    }

    /// **集合对齐牙**（opc-07 要求，卡 `openmir2-aoi-incremental`）：
    /// 派生 feed 的输入全集（`aoi_snapshot_from_map`）必须与 legacy 每 tick 实际遍历的候选集相等。
    /// 场景特意包含 **Ghost**、**已死未清（store 已移除但格子里还在）**——这两类最容易被"只收存活"
    /// 的快照漏掉，进而让两侧解不同的问题。
    #[test]
    fn aoi_candidate_universe_aligns_with_legacy_scan() {
        aoi_universe_capture_set(true);
        let mut map = MapGrid::new(32, 32);
        let mut store = EntityStore::new();
        store.insert(play_viewer(1, 10, 10, 5));
        store.insert(monster_entity(900, 12, 10, 5));
        put_typed(&mut map, 900, 12, 10, CellType::Monster, 0);
        store.insert(monster_entity(901, 13, 10, 5));
        put_typed(&mut map, 901, 13, 10, CellType::Monster, 0);
        store.get_mut(901).expect("ghost 怪").life_cycle.ghost = true;
        store.insert(monster_entity(902, 14, 10, 5));
        put_typed(&mut map, 902, 14, 10, CellType::Monster, 0);
        store.remove(902); // 已死未清：地图里还在

        let _ = search_view_range_with_updates(&mut map, &mut store, 1, 0);
        let mut got = aoi_last_scan_universe();
        got.sort_unstable();

        let snap = aoi_snapshot_from_map(&map);
        let in_window = |x: i32, y: i32| (5..=15).contains(&x) && (5..=15).contains(&y);
        let mut expected: Vec<i32> = snap
            .iter()
            .filter(|(_, (x, y))| in_window(*x, *y))
            .map(|(id, _)| *id)
            .collect();
        expected.sort_unstable();

        if got != expected {
            let snap_only: Vec<i32> = expected
                .iter()
                .copied()
                .filter(|i| !got.contains(i))
                .collect();
            let legacy_only: Vec<i32> = got
                .iter()
                .copied()
                .filter(|i| !expected.contains(i))
                .collect();
            panic!(
                "CANDIDATE_SET_MISMATCH tick=0 viewer=1 snapshot_only={snap_only:?} legacy_only={legacy_only:?}"
            );
        }
        assert!(got.contains(&901), "Ghost 必须在候选全集里");
        assert!(
            got.contains(&902),
            "已死未清对象必须仍在候选全集里（legacy 会遍历到）"
        );
        println!("[AOI_ALIGN] OK viewer=1 universe={got:?}");
        aoi_universe_capture_set(false);
    }

    /// 卡 `openmir2-aoi-incremental-default-on`：两种路径的标签必须各自如实，
    /// 把任一支改成另一支的标签 ⇒ 本用例红（删除该支同理）。
    #[test]
    fn aoi_mode_labels_follow_effective_mode() {
        assert_eq!(
            aoi_mode_labels(AoiSearchMode::Legacy),
            ("legacy", "real", "visited"),
            "legacy 行必须标 legacy/real/visited（不得因默认翻转而改口径）"
        );
        assert_eq!(
            aoi_mode_labels(AoiSearchMode::Incremental),
            ("incremental", "na", "touched"),
            "增量行必须标 incremental/na/touched"
        );
    }

    /// 汇总行里的 `mode=`/`cells_sem`/`cand_sem` 必须取**本进程生效模式**，不得写死：
    /// 把标签写死成 legacy（或反之）⇒ 本用例红。
    #[test]
    fn aoi_stats_line_reports_effective_mode_labels() {
        let (mode, cells_sem, cand_sem) = aoi_mode_labels(aoi_search_mode());
        let line = AoiStatsState::new().report_line(0, false);
        let needle = format!("mode={mode} cells_sem={cells_sem} cand_sem={cand_sem}");
        assert!(
            line.contains(&needle),
            "汇总行必须如实标注生效模式（缺 {needle}）：{line}"
        );
    }

    /// 开关解析（卡 `openmir2-aoi-incremental-default-on`）：未设置 ⇒ 增量；只有字面 `0`
    /// 回退 legacy；其余取值（含旧配 `1` 与非法值）一律增量。
    #[test]
    fn aoi_search_mode_parses_safely() {
        // 卡 `openmir2-aoi-incremental-default-on`：未设置 ⇒ **增量**（此断言即默认翻转的牙）。
        assert_eq!(parse_search_mode(None), AoiSearchMode::Incremental);
        // kill switch：只有字面 `0`（可含空白）回退 legacy。
        for off in ["0", " 0 ", "0 ", "0  "] {
            assert_eq!(
                parse_search_mode(Some(off)),
                AoiSearchMode::Legacy,
                "kill switch 取值 {off:?} 必须回退 legacy"
            );
        }
        // 其余取值一律增量：`1` 兼容旧配；非法值不得偷偷降级性能路径。
        for on in ["1", " 1 ", "true", "yes", "2", "", "  ", "off", "legacy"] {
            assert_eq!(
                parse_search_mode(Some(on)),
                AoiSearchMode::Incremental,
                "取值 {on:?} 必须走增量（默认）"
            );
        }
    }

    /// **双实现逐 tick 对拍**（替代旧 `STAGE1_EQ` 委托相等）：同一构造序列跑两份状态副本，
    /// 每 tick 比较可见集（含 flag）、离开集、`view_updates`；并断言增量路径确实被执行。
    #[test]
    fn aoi_incremental_matches_legacy_across_ticks() {
        let (legacy, flags_legacy, _) = run_diff_scenario_mode(AoiSearchMode::Legacy);
        let (inc, flags_inc, counters) = run_diff_scenario_mode(AoiSearchMode::Incremental);
        match compare_snapshots(&legacy, &inc) {
            Ok(()) => println!(
                "[AOI_INC] EQ snapshots={} flags_eq={} {}",
                legacy.len(),
                flags_legacy == flags_inc,
                counters.describe()
            ),
            Err(e) => panic!("[AOI_INC] 双实现逐 tick 不等：{e}"),
        }
        assert_eq!(
            flags_legacy, flags_inc,
            "flag 面（target+flag 有序）必须逐项相等"
        );
        assert!(
            counters.inc_path_used >= 1,
            "增量路径必须被执行：{}",
            counters.describe()
        );
        assert_eq!(
            counters.fallback_first_search,
            3,
            "三个观察者各首搜一次：{}",
            counters.describe()
        );
    }

    /// **fuzz 双实现对拍**（含 ghost 开关）：同种子两份状态副本逐 tick 相等，增量路径必须被执行。
    #[test]
    fn aoi_diff_fuzz_legacy_vs_incremental() {
        const SEED: u64 = 0x5EED_1234;
        const STEPS: usize = 120;
        let (legacy, ops, flags_legacy, _) = run_fuzz_mode(SEED, STEPS, AoiSearchMode::Legacy);
        let (inc, ops_inc, flags_inc, counters) =
            run_fuzz_mode(SEED, STEPS, AoiSearchMode::Incremental);
        assert_eq!(ops, ops_inc, "同种子操作序列必须一致");
        match compare_snapshots(&legacy, &inc) {
            Ok(()) => println!(
                "[AOI_INC] FUZZ_EQ seed=0x{SEED:X} steps={STEPS} snapshots={} flags_eq={} {}",
                legacy.len(),
                flags_legacy == flags_inc,
                counters.describe()
            ),
            Err(e) => panic!(
                "[AOI_INC] fuzz 双实现不等：{e}\n操作日志（前 20 条）：{:?}",
                &ops[..ops.len().min(20)]
            ),
        }
        assert_eq!(flags_legacy, flags_inc, "fuzz flag 面必须逐项相等");
        assert!(
            counters.inc_path_used >= 1,
            "增量路径必须被执行：{}",
            counters.describe()
        );
    }

    /// **`view_updates` 顺序牙**（opc-07 第 4 条）：两只怪跨 tick 进入窗口，后进的扫描序在前；
    /// legacy 每趟按扫描序投递 ⇒ 增量必须连顺序一起相等（不能按事件到达序）。
    #[test]
    fn aoi_incremental_view_updates_follow_scan_order() {
        let run = |mode: AoiSearchMode| {
            let mut map = MapGrid::new(32, 32);
            let mut store = EntityStore::new();
            store.insert(play_viewer(1, 10, 10, 5));
            let mut inc = AoiIncremental::default();
            let mut updates = Vec::new();
            for tick in 0..3i64 {
                // 怪 ViewRange=3 ⇒ 投递距离门 span = 5 - 3 = 2；两只都在门内。
                if tick == 1 {
                    store.insert(monster_entity(501, 12, 10, 3));
                    put_typed(&mut map, 501, 12, 10, CellType::Monster, 1);
                }
                if tick == 2 {
                    store.insert(monster_entity(502, 11, 10, 3));
                    put_typed(&mut map, 502, 11, 10, CellType::Monster, 2);
                }
                let ids = store.order_index();
                let out = run_search(mode, &mut map, &mut store, 1, tick * 1000, &ids, &mut inc);
                updates.push(out.view_updates.clone());
            }
            updates
        };
        let legacy = run(AoiSearchMode::Legacy);
        let inc = run(AoiSearchMode::Incremental);
        assert_eq!(legacy, inc, "view_updates 必须连顺序一起相等");
        assert_eq!(
            legacy[2],
            vec![(502, 1), (501, 1)],
            "legacy 末趟必须按扫描序（x 升序：502 在 501 之前）投递"
        );
        println!("[AOI_INC] VIEW_UPDATES_ORDER_OK legacy={legacy:?} incremental={inc:?}");
    }

    /// **混跑牙**：非玩家观察者的 legacy 扫会在**同一 tick 内**把过期对象从格子里摘掉；
    /// 随后玩家的增量 gate 必须立刻同步（不能晚一整 tick）。
    #[test]
    fn aoi_incremental_expiry_matches_legacy_in_same_tick() {
        let run = |mode: AoiSearchMode| {
            let mut map = MapGrid::new(32, 32);
            let mut store = EntityStore::new();
            store.insert(play_viewer(1, 10, 10, 5));
            store.insert(monster_entity(2, 11, 10, 5));
            put_typed(&mut map, 2, 11, 10, CellType::Monster, 0);
            // 非玩家观察者（守卫）：不落格，只负责用自己的 legacy 扫摘掉过期对象。
            store.insert(monster_entity(3, 10, 10, 5));
            let mut inc = AoiIncremental::default();
            // tick 0：玩家先扫（首搜/legacy），必须看到 2。
            let ids = store.order_index();
            let first = run_search(mode, &mut map, &mut store, 1, 0, &ids, &mut inc);
            assert!(visible_of(&store, 1).contains(&2), "首搜必须看到 2");
            // tick 60000：非玩家观察者先扫（legacy 全量扫 → 摘掉 add_time=0 的过期对象）……
            let ids = store.order_index();
            let _ = run_search(mode, &mut map, &mut store, 3, 60_000, &ids, &mut inc);
            // ……随后玩家扫描：必须与 legacy 一样看不到 2，并把 2 记进离开集。
            let ids = store.order_index();
            let out = run_search(mode, &mut map, &mut store, 1, 60_000, &ids, &mut inc);
            (visible_of(&store, 1), out.removed, first.view_updates)
        };
        let legacy = run(AoiSearchMode::Legacy);
        let inc = run(AoiSearchMode::Incremental);
        assert_eq!(
            legacy, inc,
            "同一 tick 内过期摘除后，增量可见集必须与 legacy 一致"
        );
        assert!(!legacy.0.contains(&2), "过期对象必须已不可见");
        assert_eq!(legacy.1, vec![2], "离开集必须含 2");
        println!("[AOI_INC] EXPIRY_SAME_TICK_OK legacy={legacy:?} incremental={inc:?}");
    }
}

/// **A43l 牙**：四类回退必须**进 `[AOI_STATS]` 行**（追加在既有字段之后、不重排），
/// 且 `fallback_total` = 四者之和。关闭态（env 未开）`aoi_stats_note_fallback` 直接返回，
/// 不写线程局部——本牙直接调纯函数 `note_fallback_on`，不依赖 env。
#[cfg(test)]
mod a43l_aoi_stats_fallback_tests {
    use super::*;

    #[test]
    fn aoi_stats_line_carries_fallback_counters_appended_last() {
        let mut st = AoiStatsState::new();
        note_fallback_on(&mut st, AoiFallbackKind::FirstSearch);
        note_fallback_on(&mut st, AoiFallbackKind::FirstSearch);
        note_fallback_on(&mut st, AoiFallbackKind::WindowChanged);
        note_fallback_on(&mut st, AoiFallbackKind::ViewerStateChanged);
        note_fallback_on(&mut st, AoiFallbackKind::NonPlayer);
        let line = st.report_line(0, false);
        assert!(line.starts_with("[AOI_STATS] "), "{line}");
        assert!(line.contains("fallback_first_search=2"), "{line}");
        assert!(line.contains("fallback_window_changed=1"), "{line}");
        assert!(line.contains("fallback_viewer_state_changed=1"), "{line}");
        assert!(line.contains("fallback_non_player=1"), "{line}");
        assert!(line.contains("fallback_total=5"), "{line}");
        // 既有字段顺序不变：`cand_sem=` 之后才出现 `fallback_*`。
        let cand = line.find(" cand_sem=").expect("既有字段 cand_sem 必须在");
        let fb = line
            .find(" fallback_first_search=")
            .expect("fallback_* 必须存在");
        assert!(cand < fb, "fallback_* 必须追加在既有字段之后（不重排）");
    }
}
