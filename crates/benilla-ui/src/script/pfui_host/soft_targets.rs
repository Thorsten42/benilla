//! The VM half of ClassicAPI's soft targets (`target/SoftUnit.cpp`, `SoftInteract.cpp`): the
//! units the host picked ([`set`]) behind the tokens `softenemy`, `softfriend` and `softinteract`
//! and their `any…` forms (`anyenemy`, `anyfriend`, `anyinteract`; `anyleftinteract` is
//! `anyinteract`), each with a `target` chain; and the change events
//! `PLAYER_SOFT_ENEMY_CHANGED`, `PLAYER_SOFT_FRIEND_CHANGED` and
//! `PLAYER_SOFT_INTERACT_CHANGED(oldGUID, newGUID)`. With no host feed an `any…` token is the
//! target, as ClassicAPI's is while its soft unit is empty.

use mlua::Lua;

use crate::script::ScriptValue;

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
        _ => return None,
    })
}

pub(super) fn install(lua: &Lua) {
    lua.set_app_data(SoftTargets::default());
}
