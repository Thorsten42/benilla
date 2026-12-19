//! The VM half of ClassicAPI's soft targets (`target/SoftUnit.cpp`, `SoftInteract.cpp`): the
//! units the host picked ([`set`]) behind the tokens `softenemy`, `softfriend` and `softinteract`
//! and their `any…` forms (`anyenemy`, `anyfriend`, `anyinteract`; `anyleftinteract` is
//! `anyinteract`), each with a `target` chain; and the change events
//! `PLAYER_SOFT_ENEMY_CHANGED`, `PLAYER_SOFT_FRIEND_CHANGED` and
//! `PLAYER_SOFT_INTERACT_CHANGED(oldGUID, newGUID)`. With no host feed an `any…` token is the
//! target, as ClassicAPI's is while its soft unit is empty.

use mlua::{IntoLuaMulti, Lua};

use crate::script::ScriptValue;

/// Why the target was set (`target/Reason.h`), by the 3.80.2 client's values. `Auto`,
/// `Force`, `InteractKey` and `AutoSpell` are loose (set by the game); the rest are locked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    #[default]
    None = 0,
    /// Set by the game: the interact key on a unit token.
    Auto = 1,
    /// Stored for `Attack`, and for `Auto` with `TargetAutoLock`.
    Locked = 2,
    /// The melee attack's own select; never stored.
    Attack = 3,
    /// `SoftTargetForce`: hidden from `target`, no `PLAYER_TARGET_CHANGED`.
    Force = 4,
    /// The interact key on a soft or `any…` token.
    InteractKey = 5,
    /// `TargetAutoEnemy` / `TargetAutoFriend`: the player's spell landed on the soft unit.
    AutoSpell = 6,
    /// Every other select: `TargetUnit`, assist, 1.12's own Tab.
    Chosen = 8,
    /// A click on the object in the world.
    Click = 9,
    /// Tab on the scored list.
    Tab = 10,
}

impl Why {
    /// `IsLooseWhy`.
    pub fn loose(self) -> bool {
        matches!(
            self,
            Why::Auto | Why::Force | Why::InteractKey | Why::AutoSpell
        )
    }
}

/// How many host frames a select the layer asked for may take to land before its reason is
/// forgotten: a select the engine refused (a charmed player, an unselectable unit) must not
/// label a later select of the same unit.
const PENDING_FRAMES: u8 = 3;

/// The target's reason (`Reason.cpp`'s `g_guid`, `g_reason`), and the reason of a select the
/// layer asked the host for and that has not landed yet (`g_pending`).
#[derive(Default)]
struct Reasons {
    guid: u64,
    why: Why,
    pending: Option<(u64, Why, u8)>,
    /// The player's attack target is set, as the host last told ([`SoftPicks::attacking`]).
    attacking: bool,
    /// A reason to put back on a unit when it is the target again ([`restore`]).
    restore: Option<(u64, Why, u8)>,
}

/// One frame's picks: the soft units and the `any…` units ClassicAPI's `GetAny` gives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SoftPicks {
    pub enemy: Option<u64>,
    pub friend: Option<u64>,
    pub interact: Option<u64>,
    /// The soft interact object is usable from where the player stands.
    pub interact_now: bool,
    /// The target the `any…` units were judged against.
    pub target: Option<u64>,
    pub any_enemy: Option<u64>,
    pub any_friend: Option<u64>,
    pub any_interact: Option<u64>,
    /// `AnyTarget` (`SoftUnit.cpp`): what a spell of neither side takes with no unit given.
    pub any_target: Option<u64>,
    /// The player's attack target is set, for `ClearTarget`'s answer.
    pub attacking: bool,
}

#[derive(Default)]
struct SoftTargets {
    picks: Option<SoftPicks>,
}

/// A GUID argument: the DLL's `%s` with no object pushes nil (`lua_pushstring(NULL)`).
fn guid_arg(guid: Option<u64>) -> ScriptValue {
    guid.map_or(ScriptValue::Nil, |g| {
        ScriptValue::Str(super::guid_events::guid_string(g))
    })
}

/// The host's picks now; each soft unit that changed fires its event, in the DLL's order:
/// interact (also when it turns usable or unusable), enemy, friend.
pub fn set(lua: &Lua, picks: SoftPicks) {
    if let Some(mut reasons) = lua.app_data_mut::<Reasons>() {
        reasons.attacking = picks.attacking;
        // A select asked for and not landed ages out.
        let age = |held: Option<(u64, Why, u8)>| {
            held.and_then(|(guid, why, left)| left.checked_sub(1).map(|left| (guid, why, left)))
        };
        reasons.pending = age(reasons.pending);
        reasons.restore = age(reasons.restore);
    }
    let old = {
        let Some(mut state) = lua.app_data_mut::<SoftTargets>() else {
            return;
        };
        let old = state.picks.unwrap_or_default();
        state.picks = Some(picks);
        old
    };
    fire_changes(lua, old, picks);
}

fn fire_changes(lua: &Lua, old: SoftPicks, new: SoftPicks) {
    if old.interact != new.interact || old.interact_now != new.interact_now {
        super::fire_pfui_event(
            lua,
            "PLAYER_SOFT_INTERACT_CHANGED",
            vec![guid_arg(old.interact), guid_arg(new.interact)],
        );
    }
    if old.enemy != new.enemy {
        super::fire_pfui_event(lua, "PLAYER_SOFT_ENEMY_CHANGED", vec![]);
    }
    if old.friend != new.friend {
        super::fire_pfui_event(lua, "PLAYER_SOFT_FRIEND_CHANGED", vec![]);
    }
}

/// No player (out of the world): no picks, so each `any…` token is the live target again (as
/// with no host feed), and each soft unit that was set fires its change.
pub fn clear(lua: &Lua) {
    let old = {
        let Some(mut state) = lua.app_data_mut::<SoftTargets>() else {
            return;
        };
        state.picks.take()
    };
    if let Some(old) = old {
        fire_changes(lua, old, SoftPicks::default());
    }
}

/// The unit a soft or `any…` token names (its base, before any `target` chain); `None` when
/// `token` is none of them. `GetAny` reads the target at the call: a target changed since the
/// picks takes the soft unit's place by the rules that need no candidate list (none, the same
/// unit), else the soft unit stands until the next frame judges it.
pub(crate) fn base(lua: &Lua, token: &str) -> Option<Option<u64>> {
    let picks = lua.app_data_ref::<SoftTargets>().and_then(|s| s.picks);
    let target = || {
        lua.app_data_ref::<crate::script::Model>()
            .map(|m| m.unit_guids.target)
            .filter(|g| *g != 0)
    };
    let any = |soft: fn(&SoftPicks) -> Option<u64>, pick: fn(&SoftPicks) -> Option<u64>| {
        let Some(p) = picks else { return target() };
        let live = target();
        if live == p.target {
            return pick(&p);
        }
        match (soft(&p), live) {
            (None, t) => t,
            (Some(s), _) => Some(s),
        }
    };
    Some(match token {
        "softenemy" => picks.and_then(|p| p.enemy),
        "softfriend" => picks.and_then(|p| p.friend),
        "softinteract" => picks.and_then(|p| p.interact),
        "anyenemy" => any(|p| p.enemy, |p| p.any_enemy),
        "anyfriend" => any(|p| p.friend, |p| p.any_friend),
        "anyinteract" | "anyleftinteract" => any(|p| p.interact, |p| p.any_interact),
        // `AnyTarget` reads no candidate list, so it is judged at the call.
        "anytarget" => {
            let live = target();
            match (live, picks) {
                (Some(t), _) if !is_loose(lua) => Some(t),
                (t, Some(p)) => p
                    .enemy
                    .or(p.friend)
                    .or(if t.is_none() { p.interact } else { t }),
                (t, None) => t,
            }
        }
        _ => return None,
    })
}

/// The VM's target, 0 for none.
fn selection(lua: &Lua) -> u64 {
    lua.app_data_ref::<crate::script::Model>()
        .map_or(0, |m| m.unit_guids.target)
}

/// Bring the recorded reason up to the selection: a target the record does not name was set by
/// a select the layer asked for (its pending reason) or by the engine, which is a choice
/// (`EngineWhy`'s `Chosen`; a world click is told through [`raise`]).
fn observe(lua: &Lua) {
    let selection = selection(lua);
    let Some(mut reasons) = lua.app_data_mut::<Reasons>() else {
        return;
    };
    if selection == reasons.guid {
        return;
    }
    reasons.why = match (reasons.pending, reasons.restore) {
        _ if selection == 0 => Why::None,
        (Some((guid, why, _)), _) if guid == selection => why,
        (_, Some((guid, why, _))) if guid == selection => {
            reasons.restore = None;
            why
        }
        _ => Why::Chosen,
    };
    reasons.guid = selection;
    reasons.pending = None;
}

/// `Reason::Current`: the target's reason, `None` with no target.
pub fn current(lua: &Lua) -> Why {
    observe(lua);
    lua.app_data_ref::<Reasons>().map_or(Why::None, |r| r.why)
}

/// `Reason::IsLoose`: the target was set by soft targeting, not chosen.
pub fn is_loose(lua: &Lua) -> bool {
    current(lua).loose()
}

/// `Reason::Hidden`: a `SoftTargetForce` target, for which `target` resolves nothing.
pub fn hidden(lua: &Lua) -> bool {
    current(lua) == Why::Force
}

/// Whether an event's walk is dropped for a hidden target: `PLAYER_TARGET_CHANGED`
/// (`Combat::TargetChange`'s fire runs it only while the target is not a Force one), and a unit
/// event told for a `target` chain (`unit/TokenEvents.cpp`'s `TargetGuid` names no unit then).
/// The reason is brought up to the new selection first, as the DLL's is in place before the
/// setter fires.
pub(crate) fn drops_event(lua: &Lua, event: &str, args: &[ScriptValue]) -> bool {
    let told_for_target = || match args.first() {
        Some(ScriptValue::Str(unit)) => event.starts_with("UNIT_") && target_chain(unit),
        _ => false,
    };
    (event == "PLAYER_TARGET_CHANGED" || told_for_target()) && hidden(lua)
}

/// `Reason::Set` for a select the layer makes: the gate, the stored reason, and the select
/// queued for the host.
///
/// Deviation: `Admit`'s `Auto` leg (an `Auto` target gives way only to another `Auto` unit once
/// it has left the view) is not judged here, because no caller selects for `Auto` until the
/// interact key's reasons are built; an `Auto` request passes as any loose reason does. A select of
/// the target itself only raises its reason, with `PLAYER_TARGET_CHANGED`. Whether it was
/// admitted.
pub fn request(lua: &Lua, guid: Option<u64>, why: Why) -> bool {
    let target = selection(lua);
    let now = current(lua);
    if why.loose() && target != 0 && !now.loose() {
        return false;
    }
    let guid = guid.unwrap_or(0);
    let why = if why == Why::Force && target != 0 {
        now
    } else if why == Why::Attack {
        Why::Locked
    } else {
        why
    };
    if guid == target {
        if guid != 0 {
            raise(lua, guid, why);
        }
        return true;
    }
    // Asked already and not landed: the same select is not queued twice.
    if guid != 0
        && lua
            .app_data_ref::<Reasons>()
            .is_some_and(|r| r.pending.is_some_and(|(asked, ..)| asked == guid))
    {
        return true;
    }
    let call = if guid == 0 {
        crate::script::ScriptCall::ClearTarget
    } else {
        crate::script::ScriptCall::Select {
            request: crate::script::SelectionRequest::PfuiGuid(guid),
            may_cast: false,
        }
    };
    {
        let Some(mut model) = lua.app_data_mut::<crate::script::Model>() else {
            return false;
        };
        // The host takes it at its next pass; a harness with no host keeps it at once.
        match model.kept_calls.as_mut() {
            Some(kept) if !crate::script::host::open(lua) => kept.push(call),
            _ => {
                model.queue_call(call);
            }
        }
    }
    if guid != 0 {
        if let Some(mut reasons) = lua.app_data_mut::<Reasons>() {
            reasons.pending = Some((guid, why, PENDING_FRAMES));
        }
    }
    true
}

/// A select of `guid` for `why` reached the setter while `guid` already is the target: the
/// setter's own early-out stands, and a higher reason is stored with `PLAYER_TARGET_CHANGED`
/// (`Select_h`'s raise), which is how a click on a Force target makes it the visible, locked
/// target.
pub fn raise(lua: &Lua, guid: u64, why: Why) {
    if guid == 0 || guid != selection(lua) || why <= current(lua) {
        return;
    }
    if let Some(mut reasons) = lua.app_data_mut::<Reasons>() {
        reasons.guid = guid;
        reasons.why = why;
    }
    super::fire_pfui_event(lua, "PLAYER_TARGET_CHANGED", vec![]);
}

/// `Reason::Promote`: the target's reason changed in place, with no select and no event.
pub fn promote(lua: &Lua, why: Why) {
    let selection = selection(lua);
    if selection == 0 {
        return;
    }
    if let Some(mut reasons) = lua.app_data_mut::<Reasons>() {
        reasons.guid = selection;
        reasons.why = why;
        reasons.pending = None;
    }
}

/// `Reason::Restore`'s second half, for a caller that selects another unit for one cast and the
/// target again after it: the target's reason now, which goes back on when that select lands.
/// `None` for a Force target, which `Restore` clears instead (the next frame forces it again,
/// with no event).
pub fn restore(lua: &Lua) -> Option<Why> {
    let why = current(lua);
    if why == Why::Force {
        return None;
    }
    let selection = selection(lua);
    if selection != 0 {
        if let Some(mut reasons) = lua.app_data_mut::<Reasons>() {
            reasons.restore = Some((selection, why, PENDING_FRAMES));
        }
    }
    Some(why)
}

/// `Reason::IsSoftTarget`: `guid` is the soft enemy, friend or interact.
pub fn is_soft_target(lua: &Lua, guid: u64) -> bool {
    guid != 0
        && lua
            .app_data_ref::<SoftTargets>()
            .and_then(|s| s.picks)
            .is_some_and(|p| [p.enemy, p.friend, p.interact].contains(&Some(guid)))
}

/// `ClearTarget_h`'s answer, read before the clear: true only for a target that is not a loose
/// soft target, or while the player attacks, so Escape opens the game menu over a
/// `SoftTargetForce` target.
fn clear_answers(lua: &Lua) -> bool {
    let target = selection(lua);
    let attacking = lua.app_data_ref::<Reasons>().is_some_and(|r| r.attacking);
    (target != 0 && !(is_loose(lua) && is_soft_target(lua, target))) || attacking
}

/// Whether `token` is `target` followed only by `target`s (`IsTargetChain` on the whole token).
pub(crate) fn target_chain(token: &str) -> bool {
    let bytes = token.as_bytes();
    !bytes.is_empty()
        && bytes.len().is_multiple_of(6)
        && bytes.chunks(6).all(|c| c.eq_ignore_ascii_case(b"target"))
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(SoftTargets::default());
    lua.set_app_data(Reasons::default());
    let globals = lua.globals();
    // `IsTargetLoose()`.
    globals.set(
        "IsTargetLoose",
        lua.create_function(|lua, ()| Ok(is_loose(lua)))?,
    )?;
    // `ClearTarget` clears as 1.12's does and answers by `ClearTarget_h`'s rule.
    if let Ok(original) = globals.get::<mlua::Function>("ClearTarget") {
        globals.set(
            "ClearTarget",
            lua.create_function(move |lua, args: mlua::MultiValue| {
                let cleared = clear_answers(lua);
                original.call::<()>(args)?;
                Ok(cleared.then_some(1.0_f64))
            })?,
        )?;
    }
    // `GetComboPoints()` reads no points off a hidden Force target (`ComboPoints.cpp`); the call
    // with a unit is the layer's own form, installed after this.
    if let Ok(original) = globals.get::<mlua::Function>("GetComboPoints") {
        globals.set(
            "GetComboPoints",
            lua.create_function(move |lua, args: mlua::MultiValue| {
                let unit_given = args.get(1).is_some_and(|v| !v.is_nil());
                if !unit_given && hidden(lua) {
                    return (0.0_f64,).into_lua_multi(lua);
                }
                original.call::<mlua::MultiValue>(args)
            })?,
        )?;
    }
    Ok(())
}
