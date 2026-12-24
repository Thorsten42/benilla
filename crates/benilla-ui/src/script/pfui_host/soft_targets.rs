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
    /// `Engaged`: the player attacks or an auto-repeat spell runs.
    pub engaged: bool,
    /// The target is no candidate in the frustum, or an excluded one (`Admit`'s view test).
    pub target_left_view: bool,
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
    let target = || Some(selection(lua)).filter(|g| *g != 0);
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

/// The target, 0 for none: the client's selection through the lent host, else the VM's copy.
fn selection(lua: &Lua) -> u64 {
    if let Some(now) = crate::script::unit::live_selection(lua) {
        return now.target;
    }
    lua.app_data_ref::<crate::script::Model>()
        .map_or(0, |m| m.unit_guids.target)
}

/// `Reason::Selection`: the selected guid, 0 for none.
pub(crate) fn selection_guid(lua: &Lua) -> u64 {
    selection(lua)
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
    let (old, why) = (reasons.guid, reasons.why);
    reasons.guid = selection;
    reasons.pending = None;
    drop(reasons);
    // The setter's tail: Tab's cycle marks the new target or forgets on a clear.
    if selection == 0 {
        super::tab::on_clear(lua, old);
    } else {
        super::tab::on_set(lua, old, selection, why);
    }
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

/// `Admit`, 3.80.2's loose-reason gate: a loose reason takes an empty target, never a locked one;
/// over a loose target Force, InteractKey and AutoSpell always take it, and Auto only replaces
/// another Auto target, with another unit, while the player is not engaged and the old target has
/// left the view.
pub fn admit(lua: &Lua, why: Why, guid: u64) -> bool {
    let target = selection(lua);
    if !why.loose() || target == 0 {
        return true;
    }
    let now = current(lua);
    if !now.loose() {
        return false;
    }
    if why != Why::Auto {
        return true;
    }
    let picks = lua
        .app_data_ref::<SoftTargets>()
        .and_then(|s| s.picks)
        .unwrap_or_default();
    // A target the picks were not judged against has not been seen in view since.
    let left_view = picks.target != Some(target) || picks.target_left_view;
    why >= now && guid != target && !picks.engaged && left_view
}

/// The reason `Select_h` stores for `why`: Force over a target keeps the target's, Attack is
/// stored as Locked, and so is Auto with `TargetAutoLock` on (its default).
fn stored(lua: &Lua, why: Why) -> Why {
    let target = selection(lua);
    match why {
        Why::Force if target != 0 => current(lua),
        Why::Attack => Why::Locked,
        Why::Auto
            if crate::script::cvars::cvar_text(lua, "TargetAutoLock")
                .is_none_or(|v| v.trim().parse::<f64>().unwrap_or(0.0) as i64 != 0) =>
        {
            Why::Locked
        }
        why => why,
    }
}

/// `Reason::SelectFor` around a click the host makes: the click's select of `guid` lands with
/// `why`'s stored reason; a select of the target itself is the setter's early-out, which raises
/// the reason here; a select the gate refuses (`Admit`) is dropped. Whether the click still has a
/// select to make.
pub fn select_for(lua: &Lua, guid: u64, why: Why) -> bool {
    if !admit(lua, why, guid) {
        return false;
    }
    let why = stored(lua, why);
    if guid == selection(lua) {
        raise(lua, guid, why);
        return false;
    }
    if let Some(mut reasons) = lua.app_data_mut::<Reasons>() {
        reasons.pending = Some((guid, why, PENDING_FRAMES));
    }
    true
}

/// `Target::AutoTarget` (`AutoTarget.cpp`): an attacker's swing at the player, or a cast at the
/// player by a living unit that cannot assist it, sets it as the target for the reason Auto, which
/// [`admit`] judges, while `TargetEnemyAttacker` is on (its default). The layer stands in for 1.12's
/// own two acquires, so with the CVar off a struck character takes no target. `None` while the
/// layer is not installed, for the stock acquire to run.
pub fn enemy_attacker(lua: &Lua, guid: u64) -> Option<()> {
    lua.app_data_ref::<Reasons>()?;
    let on = crate::script::cvars::cvar_text(lua, "TargetEnemyAttacker")
        .is_none_or(|v| v.trim().parse::<f64>().unwrap_or(0.0) as i64 != 0);
    if on && guid != 0 {
        request(lua, Some(guid), Why::Auto);
    }
    Some(())
}

/// `Reason::Set` for a select the layer makes: the gate ([`admit`]), the stored reason, and the
/// select queued for the host. A select of the target itself only raises its reason, with
/// `PLAYER_TARGET_CHANGED`. Whether it was admitted.
pub fn request(lua: &Lua, guid: Option<u64>, why: Why) -> bool {
    let target = selection(lua);
    if !admit(lua, why, guid.unwrap_or(0)) {
        return false;
    }
    let guid = guid.unwrap_or(0);
    let why = stored(lua, why);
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
    if crate::script::host::open(lua) {
        // Inside a verb (Tab, the interact key) the select applies before the verb returns.
        let _ = crate::script::calls::submit(lua, call);
    } else {
        let Some(mut model) = lua.app_data_mut::<crate::script::Model>() else {
            return false;
        };
        // The host takes it at its next pass; a harness with no host keeps it at once.
        match model.kept_calls.as_mut() {
            Some(kept) => kept.push(call),
            None => {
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

/// Where one soft unit's icon stands this frame (`SoftTargetIcon.cpp`'s `Show`): `x` and `y` are
/// fractions of the screen from its bottom-left corner. On a unit with a nameplate it is the
/// plate's seat point (`plate`); otherwise the world point above the name, `distance` yards from
/// the camera, on a screen `pixels` render pixels high.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IconPlace {
    pub guid: u64,
    pub x: f32,
    pub y: f32,
    pub plate: bool,
    pub distance: f32,
    pub pixels: f32,
}

/// The icons' places by role: enemy, friend, interact. `None` hides the role's icon.
#[derive(Default)]
struct IconPlaces([Option<IconPlace>; 3]);

/// The host's icon places for the next draw pass, by role: enemy, friend, interact.
pub fn set_icon_places(lua: &Lua, places: [Option<IconPlace>; 3]) {
    match lua.app_data_mut::<IconPlaces>() {
        Some(mut held) => held.0 = places,
        None => {
            lua.set_app_data(IconPlaces(places));
        }
    }
}

/// The place of role `role` (1 enemy, 2 friend, 3 interact) for the icon chunk: the GUID, the
/// screen fractions, whether it is a plate's, the camera distance and the screen's pixel height;
/// nothing when the role has no place.
pub fn icon_place(lua: &Lua, role: usize) -> mlua::Result<mlua::MultiValue> {
    let place = lua.app_data_ref::<IconPlaces>().and_then(|p| {
        role.checked_sub(1)
            .and_then(|i| p.0.get(i).copied().flatten())
    });
    match place {
        Some(p) => (
            super::guid_events::guid_string(p.guid),
            f64::from(p.x),
            f64::from(p.y),
            p.plate,
            f64::from(p.distance),
            f64::from(p.pixels),
        )
            .into_lua_multi(lua),
        None => Ok(mlua::MultiValue::new()),
    }
}

/// Whether the soft interact object's tooltip follows the cursor, as the host last told: a
/// GENERIC game object whose template sets its floating-tooltip field (`[vtbl+0x5c]`).
#[derive(Default)]
struct InteractFloats(bool);

/// The host's word on the soft interact object's tooltip seat, for [`tooltip_show`].
pub fn set_interact_floats(lua: &Lua, floats: bool) {
    match lua.app_data_mut::<InteractFloats>() {
        Some(mut held) => held.0 = floats,
        None => {
            lua.set_app_data(InteractFloats(floats));
        }
    }
}

/// The soft-target tooltip's sources (`SoftTargetTooltip.cpp`), in its order: the soft interact
/// object, the selection, the soft enemy, the soft friend; nil for one that is not set.
fn tooltip_sources(lua: &Lua) -> mlua::Result<mlua::MultiValue> {
    let picks = lua
        .app_data_ref::<SoftTargets>()
        .and_then(|s| s.picks)
        .unwrap_or_default();
    let target = Some(selection(lua)).filter(|g| *g != 0);
    let arg = |g: Option<u64>| g.map(super::guid_events::guid_string);
    (
        arg(picks.interact),
        arg(target),
        arg(picks.enemy),
        arg(picks.friend),
    )
        .into_lua_multi(lua)
}

/// `Hovered`: a mouseover owns the tooltip, unless it names the object the soft tooltip shows and
/// the world frame did not publish it (an addon took it from this tooltip).
fn tooltip_hovered(lua: &Lua, shown: Option<u64>) -> bool {
    let Some(model) = lua.app_data_ref::<crate::script::Model>() else {
        return false;
    };
    let mouseover = model.world_mouseover.unwrap_or(model.unit_guids.mouseover);
    if mouseover == 0 {
        return false;
    }
    if Some(mouseover) != shown {
        return true;
    }
    model.world_mouseover == Some(mouseover)
}

/// `StillOurs`: `GameTooltip` still shows the unit or game object the soft tooltip set.
fn tooltip_ours(lua: &Lua, shown: u64) -> bool {
    let Some(model) = lua.app_data_ref::<crate::script::Model>() else {
        return false;
    };
    let Some(h) = model.arena.lookup("GameTooltip") else {
        return false;
    };
    match model.arena.frame(h).map(|f| &f.kind_state) {
        Some(crate::script::KindState::Tooltip(t)) => {
            t.unit_guid == Some(shown) || t.object_guid == Some(shown)
        }
        _ => false,
    }
}

/// `Unit::Identity::TokenFromGUID`'s order for the tooltip's binding: `target`, then the soft
/// enemy, friend and interact tokens.
fn token_of(lua: &Lua, guid: u64) -> Option<&'static str> {
    if selection(lua) == guid && !hidden(lua) {
        return Some("target");
    }
    ["softenemy", "softfriend", "softinteract"]
        .into_iter()
        .find(|token| base(lua, token).flatten() == Some(guid))
}

/// `Show`: a unit's tooltip bound to its token, else a game object's, seated at the cursor when
/// it floats. The unit's token, for the name's colour; nothing for a game object or nothing found.
fn tooltip_show(lua: &Lua, guid: u64) -> Option<&'static str> {
    let unit = lua
        .app_data_ref::<crate::script::Model>()
        .is_some_and(|m| crate::script::unit::view_of_guid(lua, &m, guid).exists);
    if !unit {
        let floats = lua.app_data_ref::<InteractFloats>().is_some_and(|f| f.0)
            && lua
                .app_data_ref::<SoftTargets>()
                .and_then(|s| s.picks)
                .and_then(|p| p.interact)
                == Some(guid);
        crate::script::tooltip_unit::object_tooltip(lua, guid, floats);
        return None;
    }
    let token = token_of(lua, guid)?;
    crate::script::tooltip_unit::unit_tooltip(lua, token).then_some(token)
}

/// The soft-target tooltip's bridge for `soft_target_icons.lua`'s pass.
pub fn tooltip_bridge(lua: &Lua) -> mlua::Result<mlua::Table> {
    let bridge = lua.create_table()?;
    bridge.set(
        "sources",
        lua.create_function(|lua, ()| tooltip_sources(lua))?,
    )?;
    bridge.set(
        "hovered",
        lua.create_function(|lua, shown: Option<String>| {
            Ok(tooltip_hovered(
                lua,
                shown.as_deref().and_then(super::guid_events::parse_guid),
            ))
        })?,
    )?;
    bridge.set(
        "ours",
        lua.create_function(|lua, shown: String| {
            Ok(super::guid_events::parse_guid(&shown).is_some_and(|g| tooltip_ours(lua, g)))
        })?,
    )?;
    bridge.set(
        "show",
        lua.create_function(|lua, guid: String| {
            Ok(super::guid_events::parse_guid(&guid).and_then(|g| tooltip_show(lua, g)))
        })?,
    )?;
    Ok(bridge)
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
    lua.set_app_data(IconPlaces::default());
    lua.set_app_data(InteractFloats::default());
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
