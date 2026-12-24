//! The layer's events for player state the stock client changes without an event of its own,
//! each raised where the DLL raises it: `UPDATE_SHAPESHIFT_FORM` after the bonus bar's update
//! when the form byte moved, `UPDATE_INVENTORY_DURABILITY` after every run of the inventory-alerts
//! recompute, and `FACTION_STANDING_CHANGED` after each reputation line the engine prints.
//!
//! Follows ClassicAPI's `unit/ShapeshiftForm.cpp`, `player/Equipment.cpp`, `faction/StandingChanged.cpp`.

use crate::script::ScriptValue;
use mlua::Lua;

/// The layer is installed in this VM.
struct State;

/// The form the last bonus-bar update read (`s_lastForm`); `None` before the first. A static in
/// the DLL, so it lives in the session store, past reloads and characters.
#[derive(Default)]
struct LastForm(Option<u8>);

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(State);
    // `BonusActionBarUpdate_h`: after the engine's `0x4e4fc0`, whose event is
    // `UPDATE_BONUS_ACTIONBAR` (the form watch and the world entry), the form byte read again.
    super::super::set_after_walk(
        lua,
        "UPDATE_BONUS_ACTIONBAR",
        lua.create_function(|lua, ()| {
            form_changed(lua);
            Ok(())
        })?,
    )?;
    // `AlertsRecompute_h`: after every run of the recompute `0x4c7ee0`, whose event is
    // `UPDATE_INVENTORY_ALERTS`, with no change check.
    // Deviation: it rides the alerts' walk, so a recompute that finds no active player
    // (`0x4c7f06`) raises neither; the DLL's co-hook raises it after that bail too. Every caller
    // runs with the player held.
    super::super::set_after_walk(
        lua,
        "UPDATE_INVENTORY_ALERTS",
        lua.create_function(|lua, ()| {
            crate::script::tick::fire_event_into(lua, "UPDATE_INVENTORY_DURABILITY", Vec::new());
            Ok(())
        })?,
    )
}

/// The form byte after a bonus-bar update: `UPDATE_SHAPESHIFT_FORM` when it differs from the last
/// one read, nothing while no active player is held.
fn form_changed(lua: &Lua) {
    let Some(form) = super::super::units::player_form(lua) else {
        return;
    };
    let moved = super::super::session::with(lua, |last: &mut LastForm| {
        last.0.replace(form) != Some(form)
    });
    if moved {
        crate::script::tick::fire_event_into(lua, "UPDATE_SHAPESHIFT_FORM", Vec::new());
    }
}

/// The engine printed a reputation line (`0x62c5f0`, its chat event fired): ClassicAPI's
/// `FireNotify_h` raises `FACTION_STANDING_CHANGED` with the faction, its standing now (base plus
/// stored) and the signed change.
///
/// `C_Reputation.GetLastStandingChange` answers the same three values while the event's handlers
/// run, and nil outside them (ClassicAPI's `faction/StandingChanged.cpp`).
// Deviation: the DLL's window also covers the reputation chat line's handlers, which run first
// inside the same hook; here that line is written from the chat queue just before, outside it.
pub fn standing_changed(lua: &Lua, faction_id: u32, standing: i32, delta: i32) {
    if lua.app_data_ref::<State>().is_none() {
        return;
    }
    lua.set_app_data(LastStandingChange(Some((faction_id, standing, delta))));
    super::super::fire_pfui_event(
        lua,
        "FACTION_STANDING_CHANGED",
        vec![
            ScriptValue::Int(i64::from(faction_id)),
            ScriptValue::Int(i64::from(standing)),
            ScriptValue::Int(i64::from(delta)),
        ],
    );
    lua.set_app_data(LastStandingChange(None));
}

/// The change `FACTION_STANDING_CHANGED` is firing for, `None` outside it.
#[derive(Default)]
struct LastStandingChange(Option<(u32, i32, i32)>);

/// `C_Reputation.GetLastStandingChange()` → factionID, newStanding, delta; nothing outside the
/// event.
pub(crate) fn last_standing_change(lua: &Lua) -> Option<(u32, i32, i32)> {
    lua.app_data_ref::<LastStandingChange>()
        .and_then(|last| last.0)
}
