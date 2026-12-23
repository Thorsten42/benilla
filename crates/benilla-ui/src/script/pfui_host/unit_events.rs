//! The unit events the engine fires for its own tokens, for the layer's too: a unit's change since
//! the last feed goes out once for each layer token naming it. A token that moves to another unit
//! raises nothing, as in the DLL, which adds its tokens to the engine's own fan-out. The two the
//! engine has no name for, `UNIT_TARGET` and `UNIT_CONNECTION`, go out for the engine's tokens
//! here as well ([`engine_token_events`]).
//!
//! Follows ClassicAPI's `unit/TokenEvents.cpp`, `frame/GuidEvent.cpp`.

use super::{state, UnitState};
use mlua::Lua;
use std::collections::{BTreeMap, HashMap};

/// The units and their targets as the feed before this one left them.
pub(super) struct Before {
    pub(super) states: HashMap<u64, UnitState>,
    pub(super) targets: HashMap<u64, u64>,
}

/// The unit events a unit's change from `before` to `after` raises, its target from `old_target`
/// to `target`.
fn changes(
    before: Option<&UnitState>,
    old_target: Option<u64>,
    after: Option<&UnitState>,
    target: Option<u64>,
) -> Vec<&'static str> {
    let mut events = Vec::new();
    if old_target != target {
        events.push("UNIT_TARGET");
    }
    macro_rules! changed {
        ($field:ident, $event:literal) => {
            if before.map(|state| &state.$field) != after.map(|state| &state.$field) {
                events.push($event);
            }
        };
    }
    changed!(name, "UNIT_NAME_UPDATE");
    changed!(health, "UNIT_HEALTH");
    changed!(max_health, "UNIT_MAXHEALTH");
    changed!(level, "UNIT_LEVEL");
    changed!(flags, "UNIT_FLAGS");
    changed!(dynamic_flags, "UNIT_DYNAMIC_FLAGS");
    changed!(player_flags, "PLAYER_FLAGS_CHANGED");
    changed!(is_connected, "UNIT_CONNECTION");
    changed!(quest_log, "UNIT_QUEST_LOG_CHANGED");
    let faction = |state: &UnitState| {
        (
            state.reaction,
            state.pvp,
            state.tapped,
            state.tapped_by_player,
            state.faction_group.clone(),
        )
    };
    if before.map(faction) != after.map(faction) {
        events.push("UNIT_FACTION");
    }
    events
}

/// What `event` carries after its unit: `UNIT_CONNECTION`'s `isConnected` (`group/MemberEvents.cpp`'s
/// `SignalConnection`), nothing for the others.
fn payload(event: &str, after: Option<&UnitState>) -> Vec<crate::script::ScriptValue> {
    match (event, after) {
        ("UNIT_CONNECTION", Some(state)) => {
            vec![crate::script::ScriptValue::Bool(state.is_connected)]
        }
        _ => Vec::new(),
    }
}

/// The two events of [`changes`] the engine has no name for, for the engine's own tokens:
/// ClassicAPI names the target field's bridge slot `UNIT_TARGET` (`unit/TargetEvent.cpp`), so the
/// engine's fan-out signals it for `player`, `target`, the pet and the group as for any unit field,
/// and `UNIT_CONNECTION` goes out through `Unit::Signal` for every token of the member
/// (`group/MemberEvents.cpp`). A unit seen for the first time signals nothing here, as a first
/// create runs no field watch.
fn engine_token_events(lua: &Lua, before: &Before) {
    type Told = (u64, Vec<(&'static str, Vec<crate::script::ScriptValue>)>);
    let told: Vec<Told> = {
        let Some(data) = lua.app_data_ref::<super::Metadata>() else {
            return;
        };
        data.states
            .iter()
            .filter_map(|(guid, after)| {
                let was = before.states.get(guid)?;
                let mut events = Vec::new();
                if let (Some(old), Some(new)) = (before.targets.get(guid), data.targets.get(guid)) {
                    if old != new {
                        events.push(("UNIT_TARGET", Vec::new()));
                    }
                }
                if was.is_connected != after.is_connected {
                    events.push(("UNIT_CONNECTION", payload("UNIT_CONNECTION", Some(after))));
                }
                (!events.is_empty()).then_some((*guid, events))
            })
            .collect()
    };
    for (guid, events) in told {
        let tokens = super::super::stock_tokens(lua, guid);
        for (event, rest) in events {
            // `Unit::Identity::TokensForGUID` leaves the mouseover out; the engine's own fan-out,
            // which `UNIT_TARGET` rides, keeps it.
            let tokens = tokens
                .iter()
                .filter(|token| event == "UNIT_TARGET" || token.as_str() != "mouseover");
            for token in tokens {
                let mut args = vec![crate::script::ScriptValue::Str(token.clone())];
                args.extend(rest.iter().cloned());
                crate::script::pfui_host::fire_pfui_walk(lua, event, args, false);
            }
        }
    }
}

pub(super) fn dispatch(lua: &Lua, before: &Before) {
    engine_token_events(lua, before);
    for (token, guid) in super::super::layer_tokens(lua) {
        let after = state(lua, guid);
        let target = lua
            .app_data_ref::<super::Metadata>()
            .and_then(|data| data.targets.get(&guid).copied());
        for event in changes(
            before.states.get(&guid),
            before.targets.get(&guid).copied(),
            after.as_ref(),
            target,
        ) {
            // The GUID listeners' turn is [`guid_dispatch`]'s, once, after every token.
            let mut args = vec![crate::script::ScriptValue::Str(token.clone())];
            args.extend(payload(event, after.as_ref()));
            crate::script::pfui_host::fire_pfui_walk(lua, event, args, false);
        }
    }
}

/// The units frames registered by GUID ([`crate::script::pfui_host::guid_events`]).
pub(super) type GuidSnapshot = BTreeMap<u64, (Option<UnitState>, Option<u64>)>;

pub(super) fn guid_snapshot(lua: &Lua) -> GuidSnapshot {
    crate::script::pfui_host::guid_events::watched(lua)
        .into_iter()
        .map(|guid| {
            let target = lua
                .app_data_ref::<super::Metadata>()
                .and_then(|data| data.targets.get(&guid).copied());
            (guid, (state(lua, guid), target))
        })
        .collect()
}

/// Each watched unit's changes to the frames that registered its GUID, whether or not a token
/// names it, once, after [`dispatch`]'s token walks.
pub(super) fn guid_dispatch(lua: &Lua, before: GuidSnapshot, after: GuidSnapshot) {
    for (guid, (after, target)) in after {
        let (before, old_target) = before.get(&guid).cloned().unwrap_or_default();
        // A unit a stock token names had its field events signalled by the engine's own fan-out,
        // GUID listeners included (`tick::fire_guid_turn`); this diff adds only the two the
        // engine signals to no GUID ([`engine_token_events`]). So each listener hears one.
        let named = !super::super::stock_tokens(lua, guid).is_empty();
        for event in changes(before.as_ref(), old_target, after.as_ref(), target) {
            if named && !matches!(event, "UNIT_TARGET" | "UNIT_CONNECTION") {
                continue;
            }
            let rest = payload(event, after.as_ref());
            crate::script::pfui_host::guid_events::signal(lua, event, guid, &rest);
        }
    }
}
