//! ClassicAPI's `GetUnscaledWidth`, `GetUnscaledHeight` and `GetUnscaledSize([ignoreRect])`: a
//! region's size in the units of `GetTop` and `GetBottom`, installed with the layer, so a stock VM
//! keeps 1.12's surface. And `OnSizeChanged`'s width and height in those units, where 1.12 hands
//! the handler the screen rect's size in layout units (a 20 x 10 frame's saw 0.0092, 0.0046).
//!
//! Follows ClassicAPI's `frame/Modern.cpp` and `frame/SizeChanged.cpp`.

use crate::script::object::{classicapi_size_read, frame_handle_of, layout_scale};
use crate::script::region::classicapi_region_size_read;
use crate::script::Model;
use mlua::{Lua, Table, Value};

/// `ignoreRect` is read as `lua_toboolean` reads it: anything but nil and false.
fn truthy(value: &Value) -> bool {
    !matches!(value, Value::Nil | Value::Boolean(false))
}

/// `OnSizeChanged`'s arguments for frame `id`: the rect's `w` and `h` over the frame's layout
/// scale, loaded as `GetWidth` loads a stored width. A stock VM keeps the layout units.
pub(crate) fn size_changed_args(lua: &Lua, id: u32, w: f64, h: f64) -> (f64, f64) {
    if !super::xml::active(lua) {
        return (w, h);
    }
    let model = lua.app_data_ref::<Model>().expect("model");
    let Some(&frame) = model.id_to_frame.get(&id) else {
        return (w, h);
    };
    let units = model.layout_units();
    let scale = layout_scale(&model, frame);
    (units.load(w as f32 / scale), units.load(h as f32 / scale))
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let frames: Table = lua.named_registry_value(super::super::REG_FRAME_METHODS)?;
    for (name, width) in [("GetUnscaledWidth", true), ("GetUnscaledHeight", false)] {
        frames.set(
            name,
            lua.create_function(move |lua, (this, ignore): (Table, Value)| {
                let h = frame_handle_of(lua, &this)?;
                Ok(classicapi_size_read(lua, h, width, truthy(&ignore)))
            })?,
        )?;
    }
    frames.set(
        "GetUnscaledSize",
        lua.create_function(|lua, (this, ignore): (Table, Value)| {
            let h = frame_handle_of(lua, &this)?;
            let ignore = truthy(&ignore);
            Ok((
                classicapi_size_read(lua, h, true, ignore),
                classicapi_size_read(lua, h, false, ignore),
            ))
        })?,
    )?;
    for key in [
        super::super::REG_REGION_METHODS,
        super::super::REG_TEXTURE_METHODS,
        super::super::REG_FONTSTRING_METHODS,
        super::super::REG_TITLE_METHODS,
    ] {
        let methods: Table = lua.named_registry_value(key)?;
        for (name, width) in [("GetUnscaledWidth", true), ("GetUnscaledHeight", false)] {
            methods.set(
                name,
                lua.create_function(move |lua, (this, ignore): (Table, Value)| {
                    classicapi_region_size_read(lua, &this, width, truthy(&ignore))
                })?,
            )?;
        }
        methods.set(
            "GetUnscaledSize",
            lua.create_function(|lua, (this, ignore): (Table, Value)| {
                let ignore = truthy(&ignore);
                Ok((
                    classicapi_region_size_read(lua, &this, true, ignore)?,
                    classicapi_region_size_read(lua, &this, false, ignore)?,
                ))
            })?,
        )?;
    }
    Ok(())
}
