//! ClassicAPI's group events, riding the two roster signals 1.12 raises after every roster change,
//! joins and leaves included (`PARTY_MEMBERS_CHANGED`, `RAID_ROSTER_UPDATE`):
//!
//! - `GROUP_JOINED`, then `GROUP_FORMED`, or `GROUP_LEFT`, `(1, nil)`: when the player's membership
//!   (in a party or a raid, `IsInGroup`'s test) differs from the last one seen, ahead of the
//!   signal's own handlers. A 1.12 group holds the player and at least one other, so `FORMED`
//!   follows every `JOINED`. The category is `LE_PARTY_CATEGORY_HOME`; 1.12's group list carries
//!   no group id, so the party GUID is nil and a move from one group straight into another is not
//!   seen. The membership survives a `/reload`; a logout forgets it with no event, so the first
//!   roster signal after the next login joins again ([`logout`]).
//! - `GROUP_ROSTER_UPDATE`, no payload: each roster signal arms it, and the world tick fires it
//!   once ([`frame`]); it is cleared before it fires, so a change a handler makes fires next frame.
//!
//! And the group queries: `IsInGroup`, `IsInRaid` and `GetNumGroupMembers`, whose optional group
//! type 2 (`LE_PARTY_CATEGORY_INSTANCE`) picks the instance group 1.12 has none of, any other or
//! none the player's group; `UnitInAnyGroup([unit [, partyIndex]])`; and the category constants.
//!
//! Follows ClassicAPI's `group/Info.cpp`, `group/Membership.cpp`, `group/Roster.cpp`,
//! `group/RosterUpdate.cpp`.

use mlua::{Lua, Value};

use crate::script::ScriptValue;

/// The engine's roster signals the events ride.
const ROSTER_SIGNALS: [&str; 2] = ["PARTY_MEMBERS_CHANGED", "RAID_ROSTER_UPDATE"];

/// `LE_PARTY_CATEGORY_HOME` and `LE_PARTY_CATEGORY_INSTANCE`.
const PARTY_CATEGORY_HOME: i64 = 1;
const PARTY_CATEGORY_INSTANCE: i64 = 2;

/// The membership the last roster signal found (`g_inGroup`).
#[derive(Default)]
struct InGroup(bool);

/// `GROUP_ROSTER_UPDATE` armed for the next world tick (`g_pending`).
#[derive(Default)]
struct RosterPending(bool);

/// The player's party slots and raid roster as they stand at the call: whether any slot or row is
/// filled, and whether the raid roster is.
pub(crate) fn membership(lua: &Lua) -> (bool, bool) {
    let (raid, party) = counts(lua);
    (raid > 0 || party > 0, raid > 0)
}

/// `RaidCount` and `PartyCount`: the raid roster's, the player included, and the filled party
/// slots', which hold the others.
fn counts(lua: &Lua) -> (u32, u32) {
    let model = lua
        .app_data_ref::<crate::script::Model>()
        .expect("model app_data");
    let cells = crate::script::roster_read::cells(lua, &model.party);
    (cells.raid_count, cells.party_count())
}

/// `Group::Roster::IsMember`: a member of the player's party or raid. The player counts only in a
/// raid, as the party's slots hold the others.
pub fn is_member(lua: &Lua, guid: u64) -> bool {
    let Some(model) = lua.app_data_ref::<crate::script::Model>() else {
        return false;
    };
    let place = crate::script::roster_read::membership(lua, &model.party, guid);
    place.raid || (place.party && guid != model.unit_guids.player)
}

/// `PicksHomeGroup`: the group type argument picks the player's own group unless it is a 2.
fn picks_home(lua: &Lua, group_type: Value) -> bool {
    let number = lua.coerce_number(group_type).ok().flatten();
    number.is_none_or(|n| n as i64 != PARTY_CATEGORY_INSTANCE)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    for (name, value) in [
        ("LE_PARTY_CATEGORY_HOME", PARTY_CATEGORY_HOME),
        ("LE_PARTY_CATEGORY_INSTANCE", PARTY_CATEGORY_INSTANCE),
        ("NUM_LE_PARTY_CATEGORYS", 2),
    ] {
        g.set(name, value)?;
    }
    for (name, raid_only) in [("IsInGroup", false), ("IsInRaid", true)] {
        g.set(
            name,
            lua.create_function(move |lua, group_type: Value| {
                let (grouped, raid) = membership(lua);
                Ok(picks_home(lua, group_type) && if raid_only { raid } else { grouped })
            })?,
        )?;
    }
    // The raid roster holds the player, the party's slots only the others.
    g.set(
        "GetNumGroupMembers",
        lua.create_function(|lua, group_type: Value| {
            Ok(match counts(lua) {
                _ if !picks_home(lua, group_type) => 0,
                (0, 0) => 0,
                (0, party) => party + 1,
                (raid, _) => raid,
            })
        })?,
    )?;
    g.set(
        "UnitInAnyGroup",
        lua.create_function(|lua, (unit, index): (Value, Value)| {
            use super::client_errors::{index_arg, unit_token_arg};
            let usage = "local result = UnitInAnyGroup([unit, partyIndex])";
            let guid = unit_token_arg(lua, &unit, 1, usage)?.unwrap_or(0);
            let home = index.is_nil() || index_arg(lua, index, 2, usage)? == 0;
            if !home || guid == 0 {
                return Ok(false);
            }
            let player = lua
                .app_data_ref::<crate::script::Model>()
                .map_or(0, |model| model.unit_guids.player);
            Ok(if guid == player {
                membership(lua).0
            } else {
                is_member(lua, guid)
            })
        })?,
    )?;
    for signal in ROSTER_SIGNALS {
        super::set_before_walk(
            lua,
            signal,
            lua.create_function(|lua, ()| {
                roster_signalled(lua);
                Ok(())
            })?,
        )?;
    }
    Ok(())
}

/// A roster signal, before its handlers: `GROUP_ROSTER_UPDATE` armed, and the membership edge.
fn roster_signalled(lua: &Lua) {
    super::session::with(lua, |pending: &mut RosterPending| pending.0 = true);
    let (in_group, _) = membership(lua);
    let moved = super::session::with(lua, |last: &mut InGroup| {
        std::mem::replace(&mut last.0, in_group) != in_group
    });
    if !moved {
        return;
    }
    let events: &[&str] = if in_group {
        &["GROUP_JOINED", "GROUP_FORMED"]
    } else {
        &["GROUP_LEFT"]
    };
    for event in events {
        super::fire_pfui_event(
            lua,
            event,
            vec![ScriptValue::Int(PARTY_CATEGORY_HOME), ScriptValue::Nil],
        );
    }
}

/// The world tick's pass: the armed `GROUP_ROSTER_UPDATE`, once.
pub fn frame(lua: &Lua) {
    let armed = super::session::with(lua, |pending: &mut RosterPending| {
        std::mem::take(&mut pending.0)
    });
    if armed {
        super::fire_pfui_event(lua, "GROUP_ROSTER_UPDATE", Vec::new());
    }
}

/// A logout: the membership forgotten, with no event.
pub fn logout(store: &super::session::SessionStore) {
    store.with(|last: &mut InGroup| last.0 = false);
}
