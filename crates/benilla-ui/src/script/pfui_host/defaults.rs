//! The engine's half of `region:SetToDefaults()` (`benilla-pfui`'s `defaults.lua`), what no method
//! expresses: a frame's scripts all empty, those of its type with them; a string's text gone,
//! whatever font it has; and a string with no font, as its constructor leaves one, so that the next
//! font object it is given lands whole.
//!
//! Deviation: a frame of an intrinsic type loses the type's handlers for good, because ClassicAPI
//! empties the slot alone and the next `SetScript` brings them back.
//!
//! Deviation: a string takes the next font object's justify too, because ClassicAPI gives back the
//! bit of the group but not the two axes' own (`+0x124`), which its `SetJustifyH` and `SetJustifyV`
//! cleared.
//!
//! Follows ClassicAPI's `frame/Defaults.cpp`.

use mlua::{Lua, Table};

use crate::script::font::link_region;
use crate::script::object::{decode_id, frame_handle_of, set_script};
use crate::script::region::region_handle_of;
use crate::script::types::RegionData;
use crate::script::Model;

fn clear_scripts(lua: &Lua, frame: Table) -> mlua::Result<()> {
    let h = frame_handle_of(lua, &frame)?;
    super::script_bindings::forget(lua, decode_id(&frame)?)?;
    let held: Vec<&'static str> = {
        let model = lua.app_data_ref::<Model>().expect("model");
        let scripts = model.scripts.get(&h);
        scripts.map_or_else(Vec::new, |held| held.iter().copied().collect())
    };
    for script in held {
        set_script(lua, &frame, script, None)?;
    }
    Ok(())
}

fn clear_font(lua: &Lua, string: Table) -> mlua::Result<()> {
    let rh = region_handle_of(lua, &string)?;
    let mut model = lua.app_data_mut::<Model>().expect("model");
    link_region(&mut model, rh, None);
    let new = RegionData::default();
    let data = model.region_data.entry(rh).or_default();
    data.font_path = new.font_path;
    data.font_height = new.font_height;
    data.text_scaled = new.text_scaled;
    data.outline = new.outline;
    data.monochrome = new.monochrome;
    data.font_mask = new.font_mask;
    data.justify_mask = new.justify_mask;
    model.touch_measure(rh);
    Ok(())
}

/// `{ method(object, name), clearScripts(frame), clearText(string), clearFont(string) }`.
pub fn host(lua: &Lua) -> mlua::Result<Table> {
    let host = lua.create_table()?;
    host.set(
        "method",
        lua.create_function(|lua, (object, name): (Table, String)| {
            super::own_methods::find(lua, &object, &name)
        })?,
    )?;
    host.set("clearScripts", lua.create_function(clear_scripts)?)?;
    host.set(
        "clearText",
        lua.create_function(|lua, string: Table| {
            crate::script::region::store_text_of(lua, &string, None)
        })?,
    )?;
    host.set("clearFont", lua.create_function(clear_font)?)?;
    Ok(host)
}
