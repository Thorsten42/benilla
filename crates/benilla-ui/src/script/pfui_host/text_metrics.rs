//! The engine half of ClassicAPI's font string metrics (`benilla-pfui`'s `modern_widgets.lua`):
//! the line cap `SetMaxLines` writes into the string's own `maxLines`, which the XML attribute
//! sets and the ellipsis fit reads (`0x771ec0`), and the laid-out text height `GetStringHeight`
//! answers; the wrapped line count and widest line (`GetNumLines`, `GetWrappedWidth`), the line
//! height, the XML `bytes` a string holds (`GetFieldSize`), and the alpha gradient's read and
//! clear, and the word wrap switch (`SetWordWrap`). Follows ClassicAPI's `fontstring/Metrics.cpp`,
//! `fontstring/AlphaGradient.cpp`, `fontstring/WordWrap.cpp`.

use std::collections::HashMap;

use crate::script::region::region_handle_of;
use crate::script::{MeasureRequest, Model, TextMeasure};
use crate::widget::RegionHandle;
use mlua::{Lua, Table};

/// Registry key of the table `modern_widgets.lua` takes: `setMaxLines(fontString, n)`,
/// `maxLines(fontString)`, `setWordWrap(fontString, wrap)`, `canWordWrap(fontString)`,
/// `stringHeight(fontString)`, `numLines(fontString)`, `uncappedLines(fontString)`,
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
    rows_with(lua, rh, false)
}

/// [`wrapped_rows`], with the line cap lifted when `uncapped`.
fn rows_with(lua: &Lua, rh: RegionHandle, uncapped: bool) -> Option<(usize, f32)> {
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
    let mut req = crate::script::layout::measure_request_at(&mut model, rh, wrap, key, scale)?;
    if uncapped {
        req.max_lines = 0;
    }
    let mut engine = model.measurer.take().expect("checked above");
    let rows = crate::script::TextMeasure::wrapped_rows(&mut engine, &req);
    model.measurer = Some(engine);
    rows
}

/// The height `rh`'s font draws one line at (`0x7727b0(fs, 1)`): the measure of any one line, which
/// steps with the screen's pixels; the set height for a string in scaled-text mode, one with no
/// font, or with no engine to ask.
fn line_height(lua: &Lua, rh: RegionHandle) -> f64 {
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    let (scale, units) = scale_and_units(&model, rh);
    let has_font = crate::script::font_block::has_font(&model, rh);
    let id = model.region_to_id.get(&rh).copied().unwrap_or(0);
    let Some(d) = model.region_data.get(&rh) else {
        return 0.0;
    };
    let scaled = d.text_height(units);
    let set = scaled.or_else(|| d.font_height_script(units));
    let request = (scaled.is_none() && has_font).then(|| MeasureRequest {
        id,
        font: d.font_path.clone(),
        height: d.font_height_script(units),
        text_height: None,
        wrap_width: None,
        outline: d.outline,
        spacing: d.line_gap(),
        shadow_x: d.shadow_x(units),
        non_space_wrap: false,
        max_lines: 0,
        scale,
        text: "0".to_string(),
        key: d.measure_key_of("0", scale, units),
    });
    let measured = request.and_then(|request| {
        // Taken out and put back, as `ensure_measured` does: the engine cannot re-enter the VM.
        let mut engine = model.measurer.take()?;
        let (_, height, _) = engine.measure(&request);
        model.measurer = Some(engine);
        Some(height)
    });
    units.load(units.store(measured.or(set).unwrap_or(0.0)))
}

/// Whether `rh` holds no text.
fn text_empty(lua: &Lua, rh: RegionHandle) -> bool {
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    model
        .region_data
        .get(&rh)
        .is_none_or(|d| d.text.as_deref().is_none_or(str::is_empty))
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
    // `setWordWrap(fontString, wrap)` (`fontstring/WordWrap.cpp`): wrap off cuts the text to its
    // first line, as the line layout (`0x5cdc20`) and the line count (`0x5c2070`) stop after one
    // line on the text flag the style bit becomes; a change re-measures the string.
    // Deviation: a no-wrap string is cut as `maxLines` 1, so its one line is ellipsized where the
    // reference's fit (`0x5c21c0`, which never reads that flag) finds room for more lines in a box
    // taller than one line, or under a larger `maxLines`, and draws the first line unmarked; and a
    // string with no width to wrap in keeps its hard line breaks, which the reference stops at.
    engine.set(
        "setWordWrap",
        lua.create_function(|lua, (this, wrap): (Table, bool)| {
            let rh = region_handle_of(lua, &this)?;
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let data = model.region_data.entry(rh).or_default();
            if data.no_word_wrap == wrap {
                data.no_word_wrap = !wrap;
                model.touch_measure(rh);
            }
            Ok(())
        })?,
    )?;
    engine.set(
        "canWordWrap",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(!model.region_data.get(&rh).is_some_and(|d| d.no_word_wrap))
        })?,
    )?;
    // `uncappedLines(fontString)`: as `numLines`, with neither the line cap nor no-wrap cutting.
    engine.set(
        "uncappedLines",
        lua.create_function(|lua, this: Table| {
            let rh = region_handle_of(lua, &this)?;
            if text_empty(lua, rh) {
                return Ok(0);
            }
            Ok(rows_with(lua, rh, true).map_or(1, |(rows, _)| rows.max(1)))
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
            if text_empty(lua, rh) {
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
    // `lineHeight(fontString)`: the height one line is drawn at, without the spacing.
    engine.set(
        "lineHeight",
        lua.create_function(|lua, this: Table| {
            Ok(line_height(lua, region_handle_of(lua, &this)?))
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
