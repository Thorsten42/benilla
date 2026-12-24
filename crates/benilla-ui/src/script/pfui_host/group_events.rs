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
//! Follows ClassicAPI's `group/Membership.cpp`, `group/RosterUpdate.cpp`.

use mlua::Lua;

use crate::script::ScriptValue;

/// The engine's roster signals the events ride.
const ROSTER_SIGNALS: [&str; 2] = ["PARTY_MEMBERS_CHANGED", "RAID_ROSTER_UPDATE"];

/// `LE_PARTY_CATEGORY_HOME`.
const PARTY_CATEGORY_HOME: i64 = 1;

/// The membership the last roster signal found (`g_inGroup`).
#[derive(Default)]
struct InGroup(bool);

/// `GROUP_ROSTER_UPDATE` armed for the next world tick (`g_pending`).
#[derive(Default)]
struct RosterPending(bool);

/// The player's party slots and raid roster as they stand at the call: whether any slot or row is
/// filled, and whether the raid roster is.
pub(crate) fn membership(lua: &Lua) -> (bool, bool) {
    let model = lua
        .app_data_ref::<crate::script::Model>()
        .expect("model app_data");
    let cells = crate::script::roster_read::cells(lua, &model.party);
    let raid = cells.raid_count > 0;
    (raid || cells.party_count() > 0, raid)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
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
