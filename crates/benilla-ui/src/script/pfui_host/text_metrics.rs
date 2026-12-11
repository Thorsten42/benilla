//! The engine half of ClassicAPI's font string metrics (`benilla-pfui`'s `modern_widgets.lua`):
//! the line cap `SetMaxLines` writes into the string's own `maxLines`, which the XML attribute
//! sets and the ellipsis fit reads (`0x771ec0`), and the laid-out text height `GetStringHeight`
//! answers. Follows ClassicAPI's `fontstring/Metrics.cpp`.

use crate::script::region::region_handle_of;
use crate::script::Model;
use mlua::{Lua, Table};

/// Registry key of the table `modern_widgets.lua` takes: `setMaxLines(fontString, n)`,
/// `maxLines(fontString)` and `stringHeight(fontString)`.
pub const TEXT_ENGINE: &str = "benilla.pfui.text_engine";

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let engine = lua.create_table()?;
    // `setMaxLines(fontString, n)`: the cap, 0 for none; a change re-measures the string.
    engine.set(
        "setMaxLines",
        lua.create_function(|lua, (this, n): (Table, u32)| {
            let rh = region_handle_of(lua, &this)?;
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let data = model.region_data.entry(rh).or_default();
            if data.max_lines != n {
                data.max_lines = n;
                model.touch_measure(rh);
            }
            Ok(())
        })?,
    )?;
    engine.set(
        "maxLines",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.region_data.get(&rh).map_or(0, |d| d.max_lines))
        })?,
    )?;
    // `stringHeight(fontString)`: the text's laid-out height, wrapped in its width and cut at its
    // line cap, in the string's units as `GetStringWidth` answers its width; 0 until measured.
    engine.set(
        "stringHeight",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            crate::script::measure::ensure_measured(lua, rh);
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(d) = model.region_data.get(&rh) else {
                return Ok(0.0);
            };
            let scale = model
                .arena
                .region(rh)
                .and_then(|r| model.arena.frame(r.owner))
                .map(|f| f.effective_scale)
                .unwrap_or(1.0);
            let units = model.layout_units();
            Ok(units.load(
                units.store(
                    d.measured
                        .filter(|m| m.key == d.measure_key(scale, units))
                        .map(|m| m.h)
                        .unwrap_or(0.0),
                ),
            ))
        })?,
    )?;
    lua.set_named_registry_value(TEXT_ENGINE, engine)
}
