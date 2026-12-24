//! `region:SetToDefaults()` on every frame, texture, font string and title region.
//!
//! Follows ClassicAPI's `frame/Defaults.cpp`.

use mlua::{Function, Lua, Table};

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let clear_attributes: Function = lua.named_registry_value(super::attributes::CLEAR)?;
    let reset: Function = crate::chunk(lua, include_str!("defaults.lua"))?
        .set_name("@benilla-pfui/defaults.lua")
        .call((
            benilla_ui::script::pfui_host::defaults::host(lua)?,
            clear_attributes,
        ))?;
    for kind in ["frame", "texture", "fontstring", "title", "region"] {
        let methods: Table = lua.named_registry_value(&format!("__benilla_{kind}_methods"))?;
        methods.set("SetToDefaults", reset.clone())?;
    }
    Ok(())
}
