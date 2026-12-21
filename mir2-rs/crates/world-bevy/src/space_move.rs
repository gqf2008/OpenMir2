//! `BaseObject.SpaceMoveGetRandXY` 的独立模块（`mir2-rs` 侧）。
//!
//! **为什么单独成文件（2026-10-17）**：这条取数被**两个** oracle 函数共用——`BaseObject.RecallSlave`
//! （`BaseObject.cs:1850`，魔号 30 回落）与 `BaseObject.MapRandomMove`（`:1214`，商人随机移动）——而
//! RNG 结构一致性门（`rng-trace-probe/consumer_groups.tsv` 的 `groups --require-closed`）按**站点字符串**
//! 归组。若它留在 `slave.rs`，则只能整文件归组，会把**同文件的另一个 oracle 函数**
//! （`PlayObject.ProcessSlaveMutiny`，`PlayObject.Base.cs:331`）的抽数一并吞进同一组 ⇒ 真实机 trace
//! 在该场景会与 C# 侧分组不一致（假红）。单独成文件后，两侧都按**函数**对齐：
//! `space_move` 组 = 本文件；`slave_mutiny` 组 = `slave.rs`。
//!
//! 公开 API 未变：`crate::slave::space_move_get_rand_xy` 仍可用（`slave.rs` 里 `pub use` 再导出）。

use mir2_shared::rng::RandomSource;

use crate::map::CellType;
use crate::world::World;

/// `BaseObject.SpaceMoveGetRandXY`（`BaseObject.cs:1040-1096`）：从 `(x, y)` 起找可走格；
/// 不可走时**按 oracle 的分段步进/随机跳点**推进，最多 201 次尝试（`n14 >= 201` 即放弃）。
///
/// `n18 = Width < 80 ? 3 : 10`；`n1C = Height < 150 ? (Height < 50 ? 2 : 15) : 50`。
/// `can_walk(x, y)` = oracle `Envir.CanWalk(x, y, true)`（`cellSuccess && Valid`）。
///
/// **取数次序是 Claim B 账本输入**：只有进入 `else` 分支（`x` 已到 `Width-n1C-1` 之后）才抽
/// `Random(Width)` / `Random(Height)`，本函数逐字保留分支位置。
pub fn space_move_get_rand_xy<F>(
    rng: &mut impl RandomSource,
    width: i32,
    height: i32,
    mut x: i32,
    mut y: i32,
    mut can_walk: F,
) -> Option<(i32, i32)>
where
    F: FnMut(i32, i32) -> bool,
{
    let n18 = if width < 80 { 3 } else { 10 };
    let n1c = if height < 150 {
        if height < 50 {
            2
        } else {
            15
        }
    } else {
        50
    };
    let mut attempts = 0;
    loop {
        if can_walk(x, y) {
            return Some((x, y));
        }
        if x < (width - n1c - 1) {
            x += n18;
        } else {
            x = rng.random_below(width);
            if y < (height - n1c - 1) {
                y += n18;
            } else {
                y = rng.random_below(height);
            }
        }
        attempts += 1;
        if attempts >= 201 {
            break;
        }
    }
    None
}

/// `Messages.RM_SPACEMOVE_SHOW`（`mir2-rs/crates/protocol/src/messages.rs:543`；`SpaceMove` `nInt != 1`）。
pub const RM_SPACEMOVE_SHOW: u16 = 8100;
/// `Messages.RM_SPACEMOVE_SHOW2`（`mir2-rs/crates/protocol/src/messages.rs:542`；`SpaceMove` `nInt == 1`）。
pub const RM_SPACEMOVE_SHOW2: u16 = 8099;

/// `SpaceMove` 的 `DeleteFromMap(CurrX, CurrY, CellType, ActorId, this)` 半边（oracle
/// `BaseObject.cs:1114` / `Envirnoment.cs:635-702`）：按 `(cell_type, actor_id)` 精确删格对象，
/// 并把 `AddToMaped` 清 false（仅真的删到时，对应 oracle `CellObject.ActorObject && mapObject != null`）。
///
/// 同时复刻 `VisibleHumanList.Clear()`/`VisibleActors.Clear()`（`:1115-1120`）：清空实体
/// `visible_actors`/`is_visible_active`（成功/失败都清，oracle 在随机移位环之前就清）。
pub(crate) fn space_move_delete_old<A: crate::entity::EntityAccess>(
    access: &mut A,
    sim: &mut crate::world::SimState,
    actor_id: i32,
    map_id: usize,
    x: i32,
    y: i32,
    cell_type: CellType,
) -> bool {
    let removed = sim
        .maps
        .get_mut(map_id)
        .is_some_and(|map| map.delete_from_map(x, y, cell_type, actor_id));
    if removed {
        if let Some(b) = access.map_binding_mut(actor_id) {
            b.add_to_mapped = false;
        }
    }
    if let Some(b) = access.map_binding_mut(actor_id) {
        b.visible_actors.clear();
        b.is_visible_active = false;
    }
    removed
}

/// `SpaceMove` 把旧格对象重新 `AddMapObject` 回旧坐标（201 轮回滚 / 切图失败回滚）：
/// 用 `cell_type` 新建 `CellObject`（新 `AddTime`、追加到旧格 `obj_list` **末尾**），并维护
/// `add_to_mapped` 不变量。oracle 忽略 `AddMapObject` 返回值，这里返回是否真的追加。
#[allow(clippy::too_many_arguments)]
pub(crate) fn space_move_readd_old<A: crate::entity::EntityAccess>(
    access: &mut A,
    sim: &mut crate::world::SimState,
    actor_id: i32,
    map_id: usize,
    x: i32,
    y: i32,
    cell_type: CellType,
    add_time: i64,
) -> bool {
    let added = sim
        .maps
        .get_mut(map_id)
        .is_some_and(|map| map.add_map_object(x, y, cell_type, actor_id, add_time));
    if added {
        if let Some(b) = access.map_binding_mut(actor_id) {
            b.add_to_mapped = true;
        }
    }
    added
}

/// `BaseObject.SpaceMove(sMap, nX, nY, nInt)`（`BaseObject.cs:1103-1180`）的**同服分支**。
///
/// 验收形态是「单 GameSvr 单区单 World」⇒ `M2Share.ServerIndex == envir.ServerIndex` 恒真，
/// 只实现这一支；跨服支（`ChangeSpaceMove`/`KickException`）不建模（登记）。
///
/// 逐句对照：
/// 1. `oldEnvir = Envir; nOldX = CurrX; nOldY = CurrY;`（`:1110-1112`）；
/// 2. `Envir.DeleteFromMap(CurrX, CurrY, CellType, ActorId, this)` ⇒
///    [`space_move_delete_old`]（按 `(CellType, ActorId)` 删格 + 清空 `visible_actors`）；
/// 3. `Envir = envir; MapName = ...; CurrX = nX; CurrY = nY;`（`:1118-1121`）——
///    **在取数之前**就写落地图/坐标（oracle 同序）；
/// 4. `SpaceMoveGetRandXY(Envir, ref tempX, ref tempY)`（`:1128`）⇒
///    [`space_move_get_rand_xy`]（**唯一取数点**；站点仍在本文件 ⇒ `space_move` 组，
///    与 `BaseObject.SpaceMoveGetRandXY@BaseObject.cs:1040` 对齐）；
/// 5. 成功 ⇒ 写临时坐标、`AddMapObject(CurrX, CurrY, CellType, ActorId, this)`（新 `CellObject`，
///    不复制源格的旧 `CellType`/对象字段）、`SpaceMoved = true`；失败（201 轮仍不可走）⇒
///    回滚 `Envir/CurrX/CurrY` 并 `AddMapObject` 旧格（`:1147-1153`）；
/// 6. `OnEnvirnomentChanged()`（`:1173`）：`CanReAlive && MonGen.Envir != Envir` ⇒
///    `CanReAlive = false; MonGen = null; ActiveCount--`（`BaseObject.cs:2747-2760`）。
///
/// **出帧面**：成功时 `SendRefMsg(RM_SPACEMOVE_SHOW2|SHOW, Dir, CurrX, CurrY, 0, "")`
/// （`:1137/1141`）由 [`crate::monai::send_ref_msg_impl_default`] 写入 `pending_monster_ref_msgs`
/// （ident = [`RM_SPACEMOVE_SHOW2`] / [`RM_SPACEMOVE_SHOW`]，`nInt == 1` 分叉），宿主
/// `drain_monster_ref_msgs` 转成 `SM_SPACEMOVE_SHOW2(807)` / `SM_SPACEMOVE_SHOW(801)` 投给
/// ±12 格玩家。`RM_CLEAROBJECTS`/`RM_CHANGEMAP` 是 `SendMsg(this,…)` 只投怪物自己的
/// MsgQueue（非玩家无客户端）⇒ 不产客户端帧。
///
/// **登记（未建模）**：跨服支；`OnEnvirnomentChanged` 的 `MonGen.ActiveCount--`：
/// `MonGenState` 归宿主持有、不在 `World` 内 ⇒ 只复刻实体侧可见效果（`can_re_alive=false;
/// mon_gen=None`）。`mon_gen.is_some()` 期间实体恒在其出生的 MonGen 图上（首次异图移动即清位）
/// ⇒ `old_map_id != dest_map_id` 是 `MonGen.Envir != Envir` 的等价判据。
///
/// 返回 `SpaceMoved`（落点成功）；`false` 表示已回滚到调用前的地图/坐标。
pub(crate) fn monster_space_move(
    world: &mut World,
    actor_id: i32,
    dest_map_id: usize,
    n_x: i32,
    n_y: i32,
) -> bool {
    monster_space_move_with_int(world, actor_id, dest_map_id, n_x, n_y, 0)
}

/// 带 `nInt` 的入口：`nInt == 1` ⇒ `RM_SPACEMOVE_SHOW2`（oracle `BaseObject.cs:1137`），否则
/// `RM_SPACEMOVE_SHOW`（`:1141`）。`monster_follow_master`（`MonsterObject.cs:322`）传 1。
pub(crate) fn monster_space_move_with_int(
    world: &mut World,
    actor_id: i32,
    dest_map_id: usize,
    n_x: i32,
    n_y: i32,
    n_int: i32,
) -> bool {
    monster_space_move_impl(
        &mut world.entities,
        &mut world.sim,
        actor_id,
        dest_map_id,
        n_x,
        n_y,
        n_int,
    )
}

/// **P6b2**：`monster_space_move` 的 facade/段共用实现（`EntityAccess` + `SimState` 形态）。
///
/// 与 facade 入口逐句相同；`SimMonsterAi` 段（`MonsterObject.Run` 的跟随/瞬移段）共用本函数。
pub(crate) fn monster_space_move_impl<A: crate::entity::EntityAccess>(
    access: &mut A,
    sim: &mut crate::world::SimState,
    actor_id: i32,
    dest_map_id: usize,
    n_x: i32,
    n_y: i32,
    n_int: i32,
) -> bool {
    let Some(dest_map) = sim.maps.get(dest_map_id) else {
        return false;
    };
    // **P2-3a**：目标图不归本 World（stub）⇒ 不动、不摘旧格、不抽数（必须在任何写入之前）。
    if !sim.is_map_owned(dest_map_id) {
        sim.note_unowned_refusal();
        return false;
    }
    let (width, height) = (dest_map.width, dest_map.height);
    let Some((old_map_id, old_x, old_y, cell_type)) = access
        .get(actor_id)
        .map(|e| (e.map_id, e.x, e.y, crate::world::entity_cell_type(&e)))
    else {
        return false;
    };

    // 2. 摘旧格（oracle `DeleteFromMap(CurrX, CurrY, CellType, ActorId, this)`）+ 清可见列表。
    space_move_delete_old(access, sim, actor_id, old_map_id, old_x, old_y, cell_type);
    // 3. 先写目标图/目标格（oracle 在 `SpaceMoveGetRandXY` 之前写 `CurrX/CurrY`）。
    if let Some(e) = access.transform_mut(actor_id) {
        e.map_id = dest_map_id;
        e.x = n_x;
        e.y = n_y;
    }
    // **卡 `openmir2-safe-zone-flag-writepoint`（C0）**：换图写 SAFE 旗标（成功支）。
    if let Some(f) = access.flags_mut(actor_id) {
        f.in_safe_zone = sim.maps.get(dest_map_id).is_some_and(|m| m.safe_area());
    }

    // 4. `SpaceMoveGetRandXY(Envir, ref tempX, ref tempY)`——取数点。
    let found = {
        let map = &sim.maps[dest_map_id];
        space_move_get_rand_xy(&mut sim.rng, width, height, n_x, n_y, |x, y| {
            map.get_cell_info(x, y).1
        })
    };

    let now = sim.clock_ms;
    let space_moved = found.is_some();
    match found {
        Some((x, y)) => {
            if let Some(e) = access.transform_mut(actor_id) {
                e.x = x;
                e.y = y;
            }
            // 5-success. `AddMapObject(CurrX, CurrY, CellType, ActorId, this)`（新 CellObject；
            // 不复制源格对象，落格类型 = entity_cell_type）。
            let added = sim.maps[dest_map_id].add_map_object(x, y, cell_type, actor_id, now);
            if let Some(b) = access.map_binding_mut(actor_id) {
                b.add_to_mapped = added;
            }
            // 6. `SendRefMsg(RM_SPACEMOVE_SHOW2|SHOW, Dir, CurrX, CurrY, 0, "")`（`:1137/1141`）：
            // 收件人由 `send_ref_msg_impl` 在新坐标处快照（±12 格玩家）。
            let dir = access.get(actor_id).map_or(0, |e| e.ai.dir);
            let ident = if n_int == 1 {
                RM_SPACEMOVE_SHOW2
            } else {
                RM_SPACEMOVE_SHOW
            };
            crate::monai::send_ref_msg_impl_default(
                access,
                sim,
                actor_id,
                ident,
                i32::from(dir),
                x,
                y,
                0,
            );
        }
        None => {
            // 5-fail. 回滚 `Envir/CurrX/CurrY` 并把对象重新登记到旧格（`BaseObject.cs:1147-1153`）。
            if let Some(e) = access.transform_mut(actor_id) {
                e.map_id = old_map_id;
                e.x = old_x;
                e.y = old_y;
            }
            // **卡 `openmir2-safe-zone-flag-writepoint`（C0）**：回滚支同样同步 SAFE 旗标。
            if let Some(f) = access.flags_mut(actor_id) {
                f.in_safe_zone = sim.maps.get(old_map_id).is_some_and(|m| m.safe_area());
            }
            space_move_readd_old(
                access, sim, actor_id, old_map_id, old_x, old_y, cell_type, now,
            );
        }
    }

    // 6. `OnEnvirnomentChanged()`（实体侧可见效果；ActiveCount 登记未建模）。
    if space_moved && old_map_id != dest_map_id {
        if let Some(e) = access.get_mut(actor_id) {
            if e.life_cycle.can_re_alive && e.spawn.mon_gen.is_some() {
                e.life_cycle.can_re_alive = false;
                e.spawn.mon_gen = None;
            }
        }
    }
    space_moved
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::EntitySpawn;
    use crate::map::CellObject;

    /// `monster_space_move_with_int` 成功支：先删旧格、新格 `AddMapObject(CellType)` +
    /// `SendRefMsg(RM_SPACEMOVE_SHOW2|SHOW, Dir, X, Y, 0, "")` 入队（nInt 分叉 807/801）。
    #[test]
    fn monster_space_move_emits_refmsg_show2_or_show_and_registers_cell_object() {
        let mut w = World::new(32, 32);
        w.clock_ms = 100_000;
        w.open_session("p");
        let mut pe = EntitySpawn::new(0, "p", 10, 10);
        pe.race = crate::entity::ACTOR_RACE_PLAY;
        let p = w.enter_map("p", pe, 0).expect("player");
        let mut me = EntitySpawn::new(0, "m", 5, 5);
        me.race = 80;
        let mid = w.add_entity(me);
        assert!(w.maps[0].add_map_object(5, 5, CellType::Monster, mid, 1));
        w.clock_ms += 500;

        assert!(monster_space_move_with_int(&mut w, mid, 0, 10, 10, 1));
        let e = w.entities.get(mid).expect("monster");
        assert_eq!((e.map_id, e.x, e.y), (0, 10, 10));
        assert!(e.add_to_mapped);
        let old = w.maps[0].cell(5, 5);
        assert!(old.obj_list.is_empty(), "旧格对象已删");
        let dst = w.maps[0].cell(10, 10);
        let mo = dst
            .obj_list
            .iter()
            .find(|o| o.cell_obj_id == mid)
            .expect("新格含 monster");
        assert_eq!(mo.cell_type, CellType::Monster);
        assert_eq!(mo.add_time, w.clock_ms);
        assert_eq!(w.pending_monster_ref_msgs.len(), 1);
        let m = &w.pending_monster_ref_msgs[0];
        assert_eq!(m.ident, RM_SPACEMOVE_SHOW2);
        assert_eq!(m.actor_id, mid);
        assert_eq!((m.n_param1, m.n_param2), (10, 10));
        assert_eq!(m.w_param, i32::from(e.ai.dir));
        assert!(m.recipients.contains(&p), "新位置 ±12 内的玩家收 RefMsg");

        // nInt != 1 ⇒ RM_SPACEMOVE_SHOW。
        w.pending_monster_ref_msgs.clear();
        assert!(monster_space_move_with_int(&mut w, mid, 0, 12, 12, 0));
        let m = w.pending_monster_ref_msgs.last().expect("show msg");
        assert_eq!(m.ident, RM_SPACEMOVE_SHOW);
        assert_eq!((m.n_param1, m.n_param2), (12, 12));
        let _ = CellObject {
            cell_obj_id: 0,
            cell_type: CellType::Event,
            actor_object: false,
            add_time: 0,
            item: None,
        };
    }
}
