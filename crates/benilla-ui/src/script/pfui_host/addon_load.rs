//! What an addon's load leaves behind for the 3.80.2 verbs: `C_AddOns.DoesAddOnHaveLoadError`,
//! `C_AddOns.GetAddOnLocalTable`, and the `ADDONS_UNLOADING` signal as the interface unloads.
//!
//! An addon is marked as having a load error when, while it is the innermost addon loading
//! ([`Model::addons_loading`]), a script error reaches the error function (a file's compile or
//! run error, an `OnLoad` or `OnEvent` script run by the load, its saved variables) or one of its
//! files fails to load ([`super::super::diagnostics::record_load_failure`]). A dependency loads
//! inside the addon that needs it, so an error while it loads marks the dependency. The marks
//! live as long as the VM: a reload or a login starts with none.
//!
//! Follows ClassicAPI's `addons/LoadError.cpp`, `addons/LocalTable.cpp` and
//! `addons/Unloading.cpp`.

use std::cell::Cell;

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::Model;

thread_local! {
    /// Script errors that reached the error function on this thread, as a running count.
    static RAISED: Cell<u64> = const { Cell::new(0) };
}

/// One script error reached the error function (`0x703b40`, which ClassicAPI hooks).
pub(crate) fn raised() {
    RAISED.with(|c| c.set(c.get().wrapping_add(1)));
}

/// Mark the innermost addon loading, if any, by its registered name.
pub(crate) fn mark(model: &mut Model) {
    let Some(&row) = model.addons_loading.last() else {
        return;
    };
    let Some(name) = model.addons.get(row).map(|a| a.name.clone()) else {
        return;
    };
    if !model.addon_load_errors.contains(&name) {
        model.addon_load_errors.push(name);
    }
}

/// Charge the errors counted since the loading stack last changed to its top.
fn flush(model: &mut Model) {
    let now = RAISED.with(Cell::get);
    if now != model.addon_load_raised {
        model.addon_load_raised = now;
        mark(model);
    }
}

/// Row `row` starts its load (ClassicAPI's `AddOns::LoadState`).
pub(crate) fn enter(model: &mut Model, row: usize) {
    flush(model);
    model.addons_loading.push(row);
    if let (Some(times), Some(addon)) = (&model.addon_times, model.addons.get(row)) {
        times.enter(&addon.name, addon.security);
    }
}

/// The innermost load ends.
pub(crate) fn leave(model: &mut Model) {
    flush(model);
    model.addons_loading.pop();
    if let Some(times) = &model.addon_times {
        times.leave();
    }
}

/// Install the bridge functions `engine_tail.lua`'s `C_AddOns` verbs call.
pub fn install(lua: &Lua, bridge: &Table) -> mlua::Result<()> {
    // `load_error(name)`: the name as the argument gave it (an index's registered name),
    // compared with the marks' registered spelling case and all, as the DLL compares.
    bridge.set(
        "load_error",
        lua.create_function(|lua, name: Option<String>| {
            let Some(name) = name else {
                return Ok(false);
            };
            Ok(lua
                .app_data_ref::<Model>()
                .is_some_and(|m| m.addon_load_errors.contains(&name)))
        })?,
    )?;
    // `local_table(registeredName)`: the private table the addon's files ran with, when the addon
    // is loaded and its TOC allows it ([`crate::script::AddOnInfo::table_access`]); nothing
    // otherwise.
    bridge.set(
        "local_table",
        lua.create_function(|lua, name: String| {
            let allowed = lua.app_data_ref::<Model>().is_some_and(|m| {
                m.addons
                    .iter()
                    .any(|a| a.name == name && a.loaded && a.table_access)
            });
            if !allowed {
                return Ok(MultiValue::new());
            }
            let privates: Table = lua.named_registry_value("benilla.pfui.addon_privates")?;
            Ok(match privates.raw_get::<Value>(name)? {
                Value::Table(t) => MultiValue::from_vec(vec![Value::Table(t)]),
                _ => MultiValue::new(),
            })
        })?,
    )?;
    Ok(())
}

/// `ADDONS_UNLOADING(closingClient)`, right after `PLAYER_LOGOUT` in the UI shutdown and before
/// any saved file is written: `closing` is true when the client quits, false for a reload or a
/// logout to the character screen. Fired only to listeners, as the DLL fires it.
pub fn fire_unloading(script: &mut crate::script::UiScript, closing: bool) {
    let listened = script
        .lua()
        .app_data_ref::<Model>()
        .and_then(|m| {
            m.event_to_frames
                .get("ADDONS_UNLOADING")
                .map(|l| !l.is_empty())
        })
        .unwrap_or(false);
    if listened {
        script.fire_event(
            "ADDONS_UNLOADING",
            vec![crate::script::ScriptValue::Bool(closing)],
        );
    }
}
