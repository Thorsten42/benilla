//! ClassicAPI's Tab on the scored candidate list (`target/Tab.cpp`): `TargetNearestUseNew`, as the
//! 3.80.2 Classic client runs it. With the CVar at 0 (its default) every `TargetNearest*` verb
//! runs stock 1.12's cycling; with 1 the layer's wrappers run 3.80.2's path instead, the verb's mode
//! becoming its candidate mask:
//!
//! - with a soft enemy (an enemy search) or a soft friend (a friend search), Tab targets it unless
//!   it already is the locked target;
//! - a loose target that the search accepts is only locked (reason Tab, no event);
//! - else the chooser walks the tab order from the target's place, skipping what this cycle has
//!   already visited (the history): Tab goes to the best unvisited candidate and Shift-Tab walks
//!   back through the history. Each pick goes into the history right after the target;
//! - a candidate needs to be in view, in line of sight and in range, not excluded and no critter.
//!   With the target combat-locked only combat-locked enemies count (relaxed when none is in the
//!   camera cone, `TargetPriorityCombatLockContextualRelaxation`); when nothing counts the lock is
//!   dropped, and with `TargetPriorityAllowAnyOnScreen` 2 the range and the exclusion too;
//! - the cycle restarts from the best after 3 s, a 20° camera turn or 15 yd of movement since the
//!   target was set; the history is forgotten after 6 s, an 80° turn or 100 yd, and on a clear;
//! - a click seeds the history with the old and the new target, and with
//!   `TargetPriorityContinueFromManualTarget` Tab goes on from it;
//! - a target the game set itself (Auto, Locked) inside `TargetPriorityAutoTargetIgnoreWindow`
//!   does not count as the place; with `TargetPriorityPvpLock` and `TargetPriorityPvp` 2 a PvP
//!   target in a PvP context locks to PvP units the same way.
//!
//! The tab order and each candidate's flags come from the host's priority list
//! ([`set_view`]), published each frame. Follows ClassicAPI's `target/Tab.cpp`.
// Deviation: the DLL rebuilds the list at the press (`Priority::Refresh`); the layer walks the list
// the host last built, at most `TargetPriorityUpdateDelay` (100 ms) old. Whether the search accepts
// a loose target (`Fits`, 1.12's predicate) is read off the list's flags for the verb's mask, and a
// unit's combat and PvP locks are read for candidates only (a unit off the list has none). The
// attack with no target (1.12's attack validator) keeps stock 1.12's cycling.

use mlua::Lua;

use super::soft_targets::{self, Why};

/// The candidate flag bits the chooser reads (`Target::Priority`'s word).
pub mod flag {
    pub const UNIT: u32 = 0x1;
    pub const PLAYER: u32 = 0x2;
    pub const PARTY: u32 = 0x8;
    pub const RAID: u32 = 0x10;
    pub const ENEMY: u32 = 0x40;
    pub const FRIEND: u32 = 0x80;
    pub const PVP_PRIORITY: u32 = 0x4000;
    pub const COMBAT_LOCK: u32 = 0x8000;
    pub const IN_FRUSTUM: u32 = 0x40000;
    pub const VISIBLE: u32 = 0x80000;
    pub const IN_RANGE: u32 = 0x100000;
    pub const EXCLUDED: u32 = 0x200000;
    pub const CRITTER: u32 = 0x2000000;
}

/// The chooser's base filter: in view, in line of sight and in range; not excluded, no critter.
const NEED: u32 = flag::IN_FRUSTUM | flag::VISIBLE | flag::IN_RANGE;
const EXCLUDE: u32 = flag::EXCLUDED | flag::CRITTER;
const LOCKS: u32 = flag::PVP_PRIORITY | flag::COMBAT_LOCK;

/// Bank 1's cycle tables.
const RESTART_SECS: f64 = 3.0;
const FORGET_SECS: f64 = 6.0;
const RESTART_TURN: f32 = 20.0 * std::f32::consts::PI / 180.0;
const FORGET_TURN: f32 = 80.0 * std::f32::consts::PI / 180.0;
const RESTART_MOVE: f32 = 15.0;
const FORGET_MOVE: f32 = 100.0;

/// One candidate of the tab order, as the host's list holds it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TabEntry {
    pub guid: u64,
    pub flags: u32,
    /// `CombatLockedWith`: the unit is combat-locked with the player.
    pub combat_locked: bool,
    /// `PvpLockedWith`: a PvP context, `TargetPriorityPvp` 2, and a PvP or flagged unit.
    pub pvp_locked: bool,
}

/// What the host's priority list gives the chooser, once a frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabView {
    /// The candidates by tab score (the soft score plus the casting term), best first.
    pub order: Vec<TabEntry>,
    /// A combat-locked enemy stands inside the camera cone (the relaxation's input).
    pub locked_in_cone: bool,
    /// The camera's yaw, radians; `None` without a camera.
    pub yaw: Option<f32>,
    /// The player's position, WoW yards.
    pub pos: [f32; 3],
}

/// The chooser's state: the cycle's history and the marks of the last select.
#[derive(Default)]
struct Cycle {
    view: TabView,
    history: Vec<u64>,
    set_at: f64,
    /// The same, for a target the game set (Auto, Locked); `None` for any other.
    auto_set_at: Option<f64>,
    set_yaw: f32,
    set_pos: [f32; 3],
    /// Go on from a clicked target.
    continue_manual: bool,
    /// The lock bits taken from the target.
    locks: u32,
    last_lock_mode: i64,
    last_pvp_lock: bool,
    /// The target before the last one (`[0xb4e2e0]`, `TargetLastTarget`'s).
    last_target: u64,
}

#[derive(Clone, Copy)]
struct Filter {
    need: u32,
    exclude: u32,
}

fn cvar_int(lua: &Lua, name: &str, default: i64) -> i64 {
    crate::script::cvars::cvar_text(lua, name)
        .and_then(|v| v.trim().parse::<f64>().ok())
        .map_or(default, |v| v as i64)
}

fn now(lua: &Lua) -> f64 {
    lua.app_data_ref::<crate::script::Model>()
        .map_or(0.0, |m| m.now)
}

/// The host's tab view for the next press.
pub fn set_view(lua: &Lua, view: TabView) {
    match lua.app_data_mut::<Cycle>() {
        Some(mut cycle) => cycle.view = view,
        None => {
            lua.set_app_data(Cycle {
                view,
                ..Default::default()
            });
        }
    }
}

fn with<R>(lua: &Lua, f: impl FnOnce(&mut Cycle) -> R) -> Option<R> {
    lua.app_data_mut::<Cycle>().map(|mut c| f(&mut c))
}

fn allow_any(lua: &Lua) -> i64 {
    cvar_int(lua, "TargetPriorityAllowAnyOnScreen", 0)
}

fn pvp_lock(lua: &Lua) -> bool {
    cvar_int(lua, "TargetPriorityPvpLock", 0) != 0
}

fn lock_mode(lua: &Lua) -> i64 {
    cvar_int(lua, "TargetPriorityCombatLock", 1)
}

/// `Locks`: CombatLock while the unit is combat-locked; with `TargetPriorityPvpLock`,
/// PvpPriority for a PvP unit.
fn locks(lua: &Lua, cycle: &Cycle, guid: u64) -> u32 {
    let Some(e) = cycle.view.order.iter().find(|e| e.guid == guid) else {
        return 0;
    };
    let mut locks = 0;
    if lock_mode(lua) != 0 && e.combat_locked {
        locks |= flag::COMBAT_LOCK;
    }
    if pvp_lock(lua) && e.pvp_locked {
        locks |= flag::PVP_PRIORITY;
    }
    locks
}

/// One relax step: drop the locks; without any, with AllowAnyOnScreen 2 drop the range and the
/// exclusion. False when nothing changed.
fn relax(allow_any: i64, f: &mut Filter) -> bool {
    if f.need & LOCKS != 0 {
        f.need &= !LOCKS;
        return true;
    }
    if allow_any < 2 {
        return false;
    }
    let before = *f;
    f.need &= !flag::IN_RANGE;
    f.exclude &= !flag::EXCLUDED;
    f.need != before.need || f.exclude != before.exclude
}

fn accept(flags: u32, f: &Filter) -> bool {
    flags & f.exclude == 0 && flags & f.need == f.need && flags & flag::IN_FRUSTUM != 0
}

fn in_history(history: &[u64], guid: u64, limit: usize) -> bool {
    history.iter().take(limit).any(|&g| g == guid)
}

/// `PlaceAt`: puts `guid` at `index` (at most the end), moved there when it is in the history,
/// else replacing the entry there, or appended.
fn place_at(history: &mut Vec<u64>, guid: u64, index: usize) {
    if guid == 0 {
        return;
    }
    let n = history.len();
    let index = index.min(n);
    let found = history.iter().position(|&g| g == guid);
    if found == Some(index) {
        return;
    }
    if index == n {
        history.push(0);
    }
    if let Some(at) = found {
        if index != n {
            if index < at {
                history[index..=at].rotate_right(1);
            } else {
                history[at..=index].rotate_left(1);
            }
        }
    }
    history[index] = guid;
}

/// `Step`: one place on, wrapping at both ends (a place past the end steps to the start).
fn step(i: usize, n: usize, reverse: bool) -> usize {
    match (reverse, i) {
        (true, 0) => n - 1,
        (true, i) if i > n => 0,
        (true, i) => i - 1,
        (false, i) if i + 1 >= n => 0,
        (false, i) => i + 1,
    }
}

/// `Walk`: the first candidate in tab order from `start` (from the one after it unless
/// `inclusive`) that the filter accepts and is not among the history's first `limit`.
fn walk(
    cycle: &Cycle,
    start: usize,
    inclusive: bool,
    limit: usize,
    reverse: bool,
    f: &Filter,
) -> u64 {
    let order = &cycle.view.order;
    let n = order.len();
    if n == 0 {
        return 0;
    }
    let mut i = start;
    let mut count = n;
    if !inclusive || start >= n {
        i = step(i, n, reverse);
        count = n - 1;
    }
    for _ in 0..count {
        let e = &order[i];
        if accept(e.flags, f) && !in_history(&cycle.history, e.guid, limit) {
            return e.guid;
        }
        i = step(i, n, reverse);
    }
    0
}

fn tab_rank(cycle: &Cycle, guid: u64) -> Option<usize> {
    (guid != 0)
        .then(|| cycle.view.order.iter().position(|e| e.guid == guid))
        .flatten()
}

/// `HistStep`: the first history entry from the one after `index` that is still a candidate the
/// filter accepts (combat-locked: in range or excluded alike); entries no longer in view are
/// dropped on the way.
fn hist_step(cycle: &mut Cycle, index: usize, reverse: bool, mut f: Filter) -> u64 {
    if f.need & flag::COMBAT_LOCK != 0 {
        f.exclude &= !flag::EXCLUDED;
        f.need &= !flag::IN_RANGE;
    }
    let mut n = cycle.history.len();
    if n == 0 {
        return 0;
    }
    let mut i = step(index, n, reverse);
    let mut left = n - 1;
    while left > 0 {
        left -= 1;
        let guid = cycle.history[i];
        let rank = tab_rank(cycle, guid);
        let flags = rank.map_or(0, |r| cycle.view.order[r].flags);
        if rank.is_some() && flags & f.exclude == 0 && flags & f.need == f.need {
            return guid;
        }
        // Not a candidate: the DLL keeps an entry whose object is still there, which a unit off
        // the list here cannot tell, so it goes.
        if rank.is_none() {
            cycle.history.remove(i);
            n = cycle.history.len();
            if n == 0 {
                return 0;
            }
            if i >= n {
                i = 0;
            }
            continue;
        }
        i = step(i, n, reverse);
    }
    0
}

fn turned(from: f32, to: f32) -> f32 {
    let mut a = to - from;
    while a > std::f32::consts::PI {
        a -= std::f32::consts::TAU;
    }
    while a < -std::f32::consts::PI {
        a += std::f32::consts::TAU;
    }
    a.abs()
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// `Choose`: the pick (reason Tab) goes into the history; `None` leaves the target.
fn choose(lua: &Lua, cycle: &mut Cycle, target: u64, reverse: bool, mask: u32) -> Option<u64> {
    let now = now(lua);
    let mode = lock_mode(lua);
    let any = allow_any(lua);
    let relaxation = cvar_int(lua, "TargetPriorityCombatLockContextualRelaxation", 1) != 0;
    let mut f = Filter {
        need: mask | NEED | cycle.locks,
        exclude: EXCLUDE,
    };
    let mut rank = 0usize;
    let mut inclusive = true;
    let mut relaxed = 0;
    let mut index = 0usize;
    let mut limit = cycle.history.len();
    let mut in_hist = false;
    let mut pick = 0u64;

    let relock = |lua: &Lua, cycle: &mut Cycle, f: &mut Filter, relaxed: i32| {
        cycle.locks = locks(lua, cycle, target);
        f.need = (f.need & !LOCKS) | cycle.locks;
        f.exclude |= flag::EXCLUDED;
        for _ in 0..relaxed {
            relax(any, f);
        }
    };

    if target == 0 {
        cycle.locks = 0;
        f = Filter {
            need: mask | NEED,
            exclude: EXCLUDE,
        };
        cycle.continue_manual = false;
        pick = walk(cycle, 0, !reverse, cycle.history.len(), reverse, &f);
        if pick != 0 {
            cycle.locks = locks(lua, cycle, pick);
        }
    } else {
        let at = tab_rank(cycle, target);
        if let Some(at) = at {
            rank = at;
            if f.need & flag::COMBAT_LOCK != 0
                && !cycle.view.locked_in_cone
                && relaxation
                && relax(any, &mut f)
            {
                relaxed = 1;
            }
            if any != 0 && walk(cycle, rank, true, 0, false, &f) != target {
                let steps = if any > 1 { 2 } else { 1 };
                let start = relaxed;
                for _ in start..steps {
                    if relax(any, &mut f) {
                        relaxed += 1;
                    }
                }
            }
        }
        if let Some(i) = cycle.history.iter().take(limit).position(|&g| g == target) {
            index = i;
            limit = i + 1;
            in_hist = true;
        }
        let mut fresh = false;
        if !reverse {
            fresh = !cycle.continue_manual;
            let mut timed_out = false;
            if now >= cycle.set_at + RESTART_SECS {
                timed_out = true;
                fresh = true;
            }
            let mut forget = now >= cycle.set_at + FORGET_SECS;
            if let Some(yaw) = cycle.view.yaw {
                let turn = turned(cycle.set_yaw, yaw);
                let moved = distance(cycle.set_pos, cycle.view.pos);
                fresh |= turn > RESTART_TURN || moved > RESTART_MOVE;
                forget |= turn > FORGET_TURN || moved > FORGET_MOVE;
            }
            if mode != cycle.last_lock_mode {
                cycle.last_lock_mode = mode;
                timed_out = true;
            }
            let pvp = pvp_lock(lua);
            let pvp_changed = pvp != cycle.last_pvp_lock;
            cycle.last_pvp_lock = pvp;
            if timed_out || forget || pvp_changed {
                relock(lua, cycle, &mut f, relaxed);
            }
            if fresh {
                cycle.continue_manual = false;
            }
            if forget {
                cycle.history.clear();
                place_at(&mut cycle.history, target, 0);
                in_hist = true;
                index = 0;
                limit = 1;
                cycle.continue_manual = false;
            }
        }
        if fresh {
            if rank == 0 {
                fresh = false;
            } else {
                rank = 0;
            }
        }
        if at.is_some() && !fresh {
            inclusive = false;
        }
        let window = cvar_int(lua, "TargetPriorityAutoTargetIgnoreWindow", 500);
        if let Some(auto_at) = cycle.auto_set_at {
            if !inclusive && window != 0 {
                inclusive = now < auto_at + window as f64 / 1000.0;
            }
        }
        if !in_hist {
            index = if reverse { 0 } else { cycle.history.len() };
            place_at(&mut cycle.history, target, index);
            in_hist = true;
            relock(lua, cycle, &mut f, relaxed);
            pick = walk(cycle, rank, inclusive, limit, reverse, &f);
        }
    }

    while pick == 0 {
        if reverse {
            if index != 0 {
                pick = hist_step(cycle, index, reverse, f);
            } else if cycle.history.is_empty() {
                pick = cycle.last_target;
            }
        }
        if pick == 0 {
            pick = walk(cycle, rank, inclusive, limit, reverse, &f);
        }
        if pick == 0 {
            pick = hist_step(cycle, index, reverse, f);
        }
        if pick == 0 {
            pick = walk(cycle, rank, inclusive, 0, reverse, &f);
        }
        if pick == 0 && !relax(any, &mut f) {
            return None;
        }
    }
    let mut at = if reverse { 0 } else { cycle.history.len() };
    if in_hist {
        at = if reverse { index } else { index + 1 };
    }
    if !in_history(&cycle.history, pick, at) {
        place_at(&mut cycle.history, pick, at);
    }
    Some(pick)
}

/// The verb's mode as 3.80.2's candidate mask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Enemy,
    Friend,
    Party,
    Raid,
    Any,
    EnemyPlayer,
    FriendPlayer,
}

impl Mode {
    fn mask(self) -> u32 {
        match self {
            Mode::Friend => flag::FRIEND,
            Mode::Party => flag::PARTY,
            Mode::Raid => flag::RAID,
            Mode::Any => flag::UNIT,
            Mode::EnemyPlayer => flag::ENEMY | flag::PLAYER,
            Mode::FriendPlayer => flag::FRIEND | flag::PLAYER,
            Mode::Enemy => flag::ENEMY,
        }
    }
}

/// Whether the layer's Tab runs for a press: `TargetNearestUseNew` on and a player in the world.
pub fn active(lua: &Lua) -> bool {
    cvar_int(lua, "TargetNearestUseNew", 0) != 0
        && lua
            .app_data_ref::<crate::script::Model>()
            .is_some_and(|m| m.unit_guids.player != 0)
        && lua.app_data_ref::<Cycle>().is_some()
}

/// `Run`: one press of `mode`, forward or back.
pub fn run(lua: &Lua, reverse: bool, mode: Mode) {
    let mask = mode.mask();
    let target = soft_targets::selection_guid(lua);
    let loose = soft_targets::is_loose(lua);
    let soft = |token| soft_targets::base(lua, token).flatten().unwrap_or(0);
    let (soft_enemy, soft_friend) = (soft("softenemy"), soft("softfriend"));
    if mask & flag::ENEMY != 0 && soft_enemy != 0 && (loose || target != soft_enemy) {
        soft_targets::request(lua, Some(soft_enemy), Why::Tab);
        return;
    }
    if mask & flag::FRIEND != 0 && soft_friend != 0 {
        if loose || target != soft_friend {
            soft_targets::request(lua, Some(soft_friend), Why::Tab);
            return;
        }
    } else if loose && fits(lua, target, mask) {
        soft_targets::promote(lua, Why::Tab);
        return;
    }
    let pick = with(lua, |cycle| choose(lua, cycle, target, reverse, mask)).flatten();
    if let Some(pick) = pick {
        soft_targets::request(lua, Some(pick), Why::Tab);
    }
}

/// `Fits`: the search accepts the loose target, read as the list's flags for the mask.
fn fits(lua: &Lua, guid: u64, mask: u32) -> bool {
    lua.app_data_ref::<Cycle>().is_some_and(|c| {
        c.view
            .order
            .iter()
            .any(|e| e.guid == guid && e.flags & mask == mask)
    })
}

/// `OnSet`: a new target (`old` the one it replaced) set for `why`. A click or an AutoSpell select
/// seeds the history with both and lets Tab go on from it; every set marks the time, the camera's
/// yaw and the player's place the cycle measures from.
pub(crate) fn on_set(lua: &Lua, old: u64, guid: u64, why: Why) {
    let continue_manual = cvar_int(lua, "TargetPriorityContinueFromManualTarget", 1) != 0;
    let now = now(lua);
    with(lua, |cycle| {
        let seed = matches!(why, Why::Click | Why::AutoSpell);
        if seed || old == 0 {
            cycle.locks = locks(lua, cycle, guid);
        }
        if seed {
            place_at(&mut cycle.history, guid, 0);
            place_at(&mut cycle.history, old, 0);
            cycle.continue_manual = continue_manual;
        }
        cycle.set_at = now;
        cycle.auto_set_at = matches!(why, Why::Auto | Why::Locked).then_some(now);
        if let Some(yaw) = cycle.view.yaw {
            cycle.set_yaw = yaw;
            cycle.set_pos = cycle.view.pos;
        }
        if old != 0 {
            cycle.last_target = old;
        }
    });
}

/// `OnClear`: the target is cleared, and the cycle with it.
pub(crate) fn on_clear(lua: &Lua, old: u64) {
    with(lua, |cycle| {
        cycle.history.clear();
        cycle.continue_manual = false;
        if old != 0 {
            cycle.last_target = old;
        }
    });
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Cycle::default());
    let globals = lua.globals();
    for (name, mode) in [
        ("TargetNearestEnemy", Mode::Enemy),
        ("TargetNearestFriend", Mode::Friend),
        ("TargetNearestPartyMember", Mode::Party),
        ("TargetNearestRaidMember", Mode::Raid),
        ("TargetNearest", Mode::Any),
        ("TargetNearestEnemyPlayer", Mode::EnemyPlayer),
        ("TargetNearestFriendPlayer", Mode::FriendPlayer),
    ] {
        let Ok(original) = globals.get::<mlua::Function>(name) else {
            continue;
        };
        globals.set(
            name,
            lua.create_function(move |lua, args: mlua::MultiValue| {
                if !active(lua) {
                    return original.call::<mlua::MultiValue>(args);
                }
                // The cycler opens on the gate's tag 4, as the stock verb's (`0x493f9b`).
                if !crate::script::protected::gate(lua, crate::script::protected::Tag::TARGET) {
                    return Ok(mlua::MultiValue::new());
                }
                let reverse = crate::script::binding_abi::bool_or_default(args.front(), false);
                run(lua, reverse, mode);
                Ok(mlua::MultiValue::new())
            })?,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_at_moves_replaces_and_appends() {
        let mut h = vec![1, 2, 3];
        place_at(&mut h, 3, 0);
        assert_eq!(h, [3, 1, 2]);
        place_at(&mut h, 3, 2);
        assert_eq!(h, [1, 2, 3]);
        place_at(&mut h, 9, 1);
        assert_eq!(h, [1, 9, 3]);
        place_at(&mut h, 7, 5);
        assert_eq!(h, [1, 9, 3, 7]);
        place_at(&mut h, 0, 0);
        assert_eq!(h, [1, 9, 3, 7]);
    }

    #[test]
    fn relax_drops_the_locks_then_range_and_exclusion_with_allow_any_2() {
        let mut f = Filter {
            need: flag::ENEMY | NEED | flag::COMBAT_LOCK,
            exclude: EXCLUDE,
        };
        assert!(relax(2, &mut f));
        assert_eq!(f.need & LOCKS, 0);
        assert!(relax(2, &mut f));
        assert_eq!(f.need & flag::IN_RANGE, 0);
        assert_eq!(f.exclude & flag::EXCLUDED, 0);
        assert!(!relax(2, &mut f));
        let mut g = Filter {
            need: flag::ENEMY | NEED,
            exclude: EXCLUDE,
        };
        assert!(!relax(1, &mut g));
    }
}
