//! Frame attributes as a ClassicAPI client has them: `SetAttribute`, `GetAttribute`,
//! `ClearAttribute`, `SetAttributeNoHandler`, and the `OnAttributeChanged` script they raise.
//!
//! Follows ClassicAPI's `frame/Attributes.cpp`.

use mlua::{Function, Lua, Table};

/// Registry key of `clear(frame)`: every attribute gone, no `OnAttributeChanged` run.
pub(super) const CLEAR: &str = "benilla.pfui.attribute_clear";

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let frames: Table = lua.named_registry_value("__benilla_frame_methods")?;
    let run = benilla_ui::script::pfui_host::extra_scripts::runner(lua)?;
    let actions: Table = lua.named_registry_value("benilla.pfui.attribute_actions")?;
    let methods: Table = lua
        // In the globals themselves: the DLL looks the click's verbs up by name.
        .load(include_str!("attributes.lua"))
        .set_name("@benilla-pfui/attributes.lua")
        .call((
            frames.clone(),
            run,
            actions,
            benilla_ui::script::pfui_host::runner::functions(lua)?.get::<Function>("call")?,
        ))?;
    for name in [
        "SetAttribute",
        "SetAttributeNoHandler",
        "GetAttribute",
        "ClearAttribute",
    ] {
        frames.set(name, methods.get::<Function>(name)?)?;
    }
    lua.set_named_registry_value(CLEAR, methods.get::<Function>("clearAll")?)?;
    lua.set_named_registry_value(
        "benilla.pfui.attribute_hover",
        methods.get::<Function>("hoveredUnit")?,
    )
}
