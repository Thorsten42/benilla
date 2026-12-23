//! ClassicAPI's font queries, as the 3.80.2 client has them:
//!
//! - `GetFonts()`: the names of every named font (`<Font name>`, `CreateFont`) in creation order,
//!   nil with none.
//! - `GetFontInfo(font or name)`: a Font object or a named font's name (an unknown one answers
//!   nil) as a plain table `{height, outline, color = {r, g, b, a}, shadow = {x, y, color}}`: the
//!   height `GetFont` answers truncated, the flags as `GetFont` writes them, each colour byte over
//!   255, and no shadow while both offsets are 0. Any other argument is the usage error.
//!
//! Follows ClassicAPI's `font/Info.cpp`.

use mlua::{Lua, Table, Value};

use crate::color::Rgba8;
use crate::script::Model;

/// A colour as the DLL pushes it: each byte times `1/255` in single precision.
fn color_table(lua: &Lua, c: Rgba8) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    let channel = |b: u8| f64::from(f32::from(b) * (1.0f32 / 255.0f32));
    t.set("r", channel(c.r))?;
    t.set("g", channel(c.g))?;
    t.set("b", channel(c.b))?;
    t.set("a", channel(c.a))?;
    Ok(t)
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    g.set(
        "GetFonts",
        lua.create_function(|lua, ()| {
            let names: Vec<String> = {
                let model = lua.app_data_ref::<Model>().expect("model");
                model.fonts.names().map(str::to_string).collect()
            };
            if names.is_empty() {
                return Ok(Value::Nil);
            }
            Ok(Value::Table(lua.create_sequence_from(names)?))
        })?,
    )?;
    g.set(
        "GetFontInfo",
        lua.create_function(|lua, font: Value| {
            let id = match &font {
                Value::Table(t) => {
                    let handle = crate::script::object::decode_id(t)?;
                    let model = lua.app_data_ref::<Model>().expect("model");
                    model.fonts.of_handle(handle).ok_or_else(|| {
                        mlua::Error::runtime(crate::script::object::ERR_WRONG_TYPE)
                    })?
                }
                Value::String(name) => {
                    let model = lua.app_data_ref::<Model>().expect("model");
                    match model.fonts.id(&name.to_string_lossy()) {
                        Some(id) => id,
                        None => return Ok(Value::Nil),
                    }
                }
                _ => return Err(mlua::Error::runtime("Usage: GetFontInfo(font or name);")),
            };
            let (block, units) = {
                let model = lua.app_data_ref::<Model>().expect("model");
                (model.fonts.get(id).block.clone(), model.layout_units())
            };
            let info = lua.create_table()?;
            // Truncated as the DLL's `CVTTSS2SI` does.
            let height = block.height.map_or(0.0, |h| h.get(units));
            info.set("height", height.trunc() as i64)?;
            info.set("outline", block.outline.flags_text(block.monochrome))?;
            info.set(
                "color",
                color_table(lua, block.color.unwrap_or(Rgba8::WHITE))?,
            )?;
            let shadow = block
                .shadow
                .filter(|s| s.offset[0].get(units) != 0.0 || s.offset[1].get(units) != 0.0);
            if let Some(s) = shadow {
                let t = lua.create_table()?;
                t.set("x", s.offset[0].get(units))?;
                t.set("y", s.offset[1].get(units))?;
                t.set("color", color_table(lua, s.color)?)?;
                info.set("shadow", t)?;
            }
            Ok(Value::Table(info))
        })?,
    )?;
    Ok(())
}
