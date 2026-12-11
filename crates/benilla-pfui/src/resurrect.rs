//! `UnitHasIncomingResurrection`: whether a resurrection cast at the unit (or the corpse of a
//! released player) is under way, as the client sees the casts. The host keeps the casts and
//! names the units they aim at ([`set`]) and raises the change for a unit ([`changed`]).
//!
//! Follows ClassicAPI's `unit/IncomingResurrection.cpp`.

use benilla_ui::script::pfui_host;
use mlua::{Lua, Value};
use std::collections::HashSet;

/// The units a resurrection is being cast at: the target itself, or a corpse's owner.
#[derive(Default)]
struct Incoming(HashSet<u64>);

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Incoming::default());
    lua.globals().set(
        "UnitHasIncomingResurrection",
        lua.create_function(|lua, unit: Value| {
            // `IsString` else the usage, raised without a position (`Lua::Error`).
            let text = match unit {
                Value::String(_) | Value::Integer(_) | Value::Number(_) => {
                    lua.coerce_string(unit)?
                }
                _ => None,
            };
            let Some(unit) = text.map(|s| s.to_string_lossy()) else {
                return Err(mlua::Error::runtime(
                    "Usage: UnitHasIncomingResurrection(\"unit\")",
                ));
            };
            let guid = pfui_host::units::guid(lua, &unit).ok().flatten();
            Ok(guid.is_some_and(|guid| {
                lua.app_data_ref::<Incoming>()
                    .is_some_and(|incoming| incoming.0.contains(&guid))
            }))
        })?,
    )
}

/// The units the casts in progress aim at, replacing the last set.
pub fn set(lua: &Lua, units: impl IntoIterator<Item = u64>) {
    if let Some(mut incoming) = lua.app_data_mut::<Incoming>() {
        incoming.0 = units.into_iter().collect();
    }
}

/// A cast at `unit` began or ended: `INCOMING_RESURRECT_CHANGED` to every token naming it, then to
/// the frames that registered its GUID (`Unit::Signal::Fire`).
pub fn changed(lua: &Lua, unit: u64) {
    pfui_host::fire_unit_event(lua, "INCOMING_RESURRECT_CHANGED", unit, Vec::new());
}

/// Forget every cast: a logout.
pub fn clear(lua: &Lua) {
    set(lua, []);
}
