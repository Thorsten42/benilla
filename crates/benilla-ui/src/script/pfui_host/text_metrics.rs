//! The engine half of ClassicAPI's font string metrics (`benilla-pfui`'s `modern_widgets.lua`):
//! the line cap `SetMaxLines` writes into the string's own `maxLines`, which the XML attribute
//! sets and the ellipsis fit reads (`0x771ec0`), and the laid-out text height `GetStringHeight`
//! answers; the wrapped line count and widest line (`GetNumLines`, `GetWrappedWidth`), the line
//! height, the XML `bytes` a string holds (`GetFieldSize`), and the alpha gradient's read and
//! clear. Follows ClassicAPI's `fontstring/Metrics.cpp`, `fontstring/AlphaGradient.cpp`.

use std::collections::HashMap;

use crate::script::region::region_handle_of;
use crate::script::Model;
use crate::widget::RegionHandle;
use mlua::{Lua, Table};

/// Registry key of the table `modern_widgets.lua` takes: `setMaxLines(fontString, n)`,
/// `maxLines(fontString)`, `stringHeight(fontString)`, `numLines(fontString)`,
/// `wrappedWidth(fontString)`, `lineHeight(fontString)`, `fieldSize(fontString)`,
/// `alphaGradient(fontString)` and `clearAlphaGradient(fontString)`.
pub const TEXT_ENGINE: &str = "benilla.pfui.text_engine";

/// The fixed text size of each FontString whose XML names `bytes` (the engine's own field the DLL
/// reads for `GetFieldSize`).
#[derive(Default)]
struct FieldSizes(HashMap<RegionHandle, u32>);

/// Record the XML `bytes` of FontString `rh`.
pub(crate) fn set_field_size(lua: &Lua, rh: RegionHandle, bytes: u32) {
    if lua.app_data_ref::<FieldSizes>().is_none() {
        lua.set_app_data(FieldSizes::default());
    }
    if let Some(mut sizes) = lua.app_data_mut::<FieldSizes>() {
        sizes.0.insert(rh, bytes);
    }
}

/// `rh`'s owner's effective scale and the layout units, the two a metric read converts by.
fn scale_and_units(model: &Model, rh: RegionHandle) -> (f32, crate::layout::LayoutUnits) {
    let scale = model
        .arena
        .region(rh)
        .and_then(|r| model.arena.frame(r.owner))
        .map(|f| f.effective_scale)
        .unwrap_or(1.0);
    (scale, model.layout_units())
}

/// `rh`'s rows and widest row, as the font engine lays its text out in the width it wraps in: the
/// authored width, else its laid-out rect's (the DLL's wrap budget is the rect over the scale),
/// else unwrapped. `None` for no text, no font or no engine.
fn wrapped_rows(lua: &Lua, rh: RegionHandle) -> Option<(usize, f32)> {
    crate::script::measure::ensure_measured(lua, rh);
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    model.measurer.as_ref()?;
    if !crate::script::font_block::has_font(&model, rh) {
        return None;
    }
    let (scale, units) = scale_and_units(&model, rh);
    let d = model.region_data.get(&rh)?;
    let wrap = d.wrap_width(units).or_else(|| {
        model
            .region_rects
            .get(&rh)
            .map(|r| units.span(r.left, r.right) as f32)
            .filter(|w| *w > 0.0)
    });
    let key = d.measure_key_at(d.text.as_deref().unwrap_or(""), wrap, scale);
    let req = crate::script::layout::measure_request_at(&mut model, rh, wrap, key, scale)?;
    let mut engine = model.measurer.take().expect("checked above");
    let rows = crate::script::TextMeasure::wrapped_rows(&mut engine, &req);
    model.measurer = Some(engine);
    rows
}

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
    // `numLines(fontString)`: 0 for no text, else its laid-out rows, cut at the line cap.
    engine.set(
        "numLines",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let empty = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                model
                    .region_data
                    .get(&rh)
                    .is_none_or(|d| d.text.as_deref().is_none_or(str::is_empty))
            };
            if empty {
                return Ok(0);
            }
            Ok(wrapped_rows(lua, rh).map_or(1, |(rows, _)| rows.max(1)))
        })?,
    )?;
    // `wrappedWidth(fontString)`: the widest laid-out row, less the whitespace a wrap consumed.
    engine.set(
        "wrappedWidth",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let w = wrapped_rows(lua, rh).map_or(0.0, |(_, w)| w);
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let units = model.layout_units();
            Ok(units.load(units.store(w)))
        })?,
    )?;
    // `lineHeight(fontString)`: the height the text is drawn at, without the spacing.
    engine.set(
        "lineHeight",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let units = model.layout_units();
            let h = model.region_data.get(&rh).map_or(0.0, |d| {
                d.text_height(units)
                    .or_else(|| d.font_height_script(units))
                    .unwrap_or(0.0)
            });
            Ok(units.load(units.store(h)))
        })?,
    )?;
    // `fieldSize(fontString)`: the XML `bytes` less the terminator's, or infinity with none.
    engine.set(
        "fieldSize",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let size = lua
                .app_data_ref::<FieldSizes>()
                .and_then(|s| s.0.get(&rh).copied())
                .filter(|b| *b > 0);
            Ok(size.map_or(f64::INFINITY, |b| f64::from(b - 1)))
        })?,
    )?;
    // `alphaGradient(fontString)`: the stored start and length as 16-bit values, -1 and 0 with
    // none.
    engine.set(
        "alphaGradient",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model
                .region_data
                .get(&rh)
                .and_then(|d| d.alpha_gradient)
                .map_or((-1, 0), |(start, length)| {
                    (start as i32 as i16, length as i32 as i16)
                }))
        })?,
    )?;
    // `clearAlphaGradient(fontString)`: the fade dropped; the next draw shows the whole text.
    engine.set(
        "clearAlphaGradient",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if let Some(d) = model.region_data.get_mut(&rh) {
                d.alpha_gradient = None;
            }
            Ok(())
        })?,
    )?;
    lua.set_named_registry_value(TEXT_ENGINE, engine)
}
