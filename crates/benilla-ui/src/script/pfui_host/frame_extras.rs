//! Frame state a ClassicAPI client keeps beside 1.12's:
//!
//! - `frame:SetUsingParentLevel(using)` / `IsUsingParentLevel()`: a frame that uses its parent's
//!   level draws at it, not one above it; while the flag is on every level the frame is given is
//!   its parent's, so `SetParent`, a parent's level passed down and `SetFrameLevel` all land there
//!   ([`crate::widget::WidgetArena::set_use_parent_level`]). The XML `useParentLevel` sets it
//!   when present and not empty (`pfui_host::xml`).
//! - `SetHyperlinksEnabled([enabled])` / `GetHyperlinksEnabled()` on ScrollingMessageFrame and
//!   SimpleHTML: with links off the frame's `OnHyperlinkEnter` and `OnHyperlinkClick` do not run
//!   ([`hyperlinks_off`]); `OnHyperlinkLeave` always runs, so a tooltip an enter showed is never
//!   stranded. The argument is the engine's loose boolean, none meaning on.
//! - `frame:GetEffectiveAlpha()`: the alpha the frame draws at, its own times its parent's
//!   (`widget::own_alpha`).
//! - `region:IsDragging()`: whether the region is the frame being moved or sized now; a texture or
//!   font string never is.
//! - `SetModernScriptArgs(enabled)` / `GetModernScriptArgs()`: whether handlers also get their
//!   values as arguments (`self, [event,] arg1..argN`), on by default ([`modern_args`]); the setter
//!   answers the new state.
//! - `LE_SCRIPT_BINDING_TYPE_*`: the three script bindings' numbers.
//!
//! Follows ClassicAPI's `frame/UseParentLevel.cpp`, `frame/HyperlinksEnabled.cpp`,
//! `frame/Modern.cpp`, `frame/Alpha.cpp`, `frame/ScriptArgs.cpp`, `frame/ScriptBindings.cpp`.

use std::collections::HashSet;

use mlua::{Lua, Table, Value};

use crate::script::object::{decode_id, frame_handle_of};
use crate::script::Model;
use crate::widget::FrameHandle;

/// The frames whose links are off.
#[derive(Default)]
struct LinksOff(HashSet<FrameHandle>);

/// Whether handlers get positional arguments (`SetModernScriptArgs`).
struct ModernArgs(bool);

/// Whether `frame`'s `OnHyperlinkEnter` and `OnHyperlinkClick` are off.
pub(crate) fn hyperlinks_off(lua: &Lua, frame: FrameHandle) -> bool {
    lua.app_data_ref::<LinksOff>()
        .is_some_and(|off| off.0.contains(&frame))
}

/// Whether handlers get their values as arguments as well as in the globals.
pub(crate) fn modern_args(lua: &Lua) -> bool {
    lua.app_data_ref::<ModernArgs>().is_none_or(|on| on.0)
}

/// `ToFlag(L, index)` of a binding's argument: [`loose_flag`] with false for what reads as neither.
pub fn flag_arg(value: &Value) -> bool {
    loose_flag(Some(value), false)
}

/// The engine's loose flag reader (`0x6F1C10`, ClassicAPI's `ToFlag`), as `modern_widgets.lua`'s
/// `looseFlag`: no argument is `absent`, nil false, a boolean itself, a number nonzero once
/// truncated, a string by its first character (0, f, n false; 1-9, t, y true, in any case) or the
/// words off/disabled and on/enabled in any case; anything else `absent`.
pub(crate) fn loose_flag(value: Option<&Value>, absent: bool) -> bool {
    match value {
        None => absent,
        Some(Value::Nil) => false,
        Some(Value::Boolean(b)) => *b,
        Some(Value::Integer(i)) => *i != 0,
        Some(Value::Number(n)) => n.is_nan() || *n >= 1.0 || *n <= -1.0,
        Some(Value::String(s)) => {
            let s = s.to_string_lossy().to_ascii_lowercase();
            match s.bytes().next() {
                Some(b'1'..=b'9' | b't' | b'y') => true,
                Some(b'0' | b'f' | b'n') => false,
                _ => match s.as_str() {
                    "off" | "disabled" => false,
                    "on" | "enabled" => true,
                    _ => absent,
                },
            }
        }
        Some(_) => absent,
    }
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(LinksOff::default());
    lua.set_app_data(ModernArgs(true));
    let frames: Table = lua.named_registry_value(super::super::REG_FRAME_METHODS)?;
    frames.set(
        "SetUsingParentLevel",
        lua.create_function(|lua, (this, using): (Table, mlua::MultiValue)| {
            let h = frame_handle_of(lua, &this)?;
            let on = loose_flag(using.front(), false);
            lua.app_data_mut::<Model>()
                .expect("model")
                .arena
                .set_use_parent_level(h, on);
            Ok(())
        })?,
    )?;
    frames.set(
        "IsUsingParentLevel",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(model.arena.frame(h).is_some_and(|f| f.use_parent_level))
        })?,
    )?;
    frames.set(
        "GetEffectiveAlpha",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            let drawn = model.arena.frame(h).map_or(255, |f| f.alpha);
            Ok(crate::color::alpha_f64(drawn))
        })?,
    )?;
    for registry in [
        crate::script::messageframe::REG_SCROLLINGMESSAGEFRAME_METHODS,
        "__benilla_simplehtml_methods",
    ] {
        let methods: Table = lua.named_registry_value(registry)?;
        methods.set(
            "SetHyperlinksEnabled",
            lua.create_function(|lua, (this, enabled): (Table, mlua::MultiValue)| {
                let h = frame_handle_of(lua, &this)?;
                let mut off = lua.app_data_mut::<LinksOff>().expect("installed");
                if loose_flag(enabled.front(), true) {
                    off.0.remove(&h);
                } else {
                    off.0.insert(h);
                }
                Ok(())
            })?,
        )?;
        methods.set(
            "GetHyperlinksEnabled",
            lua.create_function(|lua, this: Table| {
                let h = frame_handle_of(lua, &this)?;
                Ok(!hyperlinks_off(lua, h))
            })?,
        )?;
    }
    // The drag target is a frame, so a texture's or a font string's answer is false.
    let is_dragging = lua.create_function(|lua, this: Table| {
        let id = decode_id(&this)?;
        let model = lua.app_data_ref::<Model>().expect("model");
        let Some(&h) = model.id_to_frame.get(&id) else {
            if model.id_to_region.contains_key(&id) {
                return Ok(false);
            }
            return Err(mlua::Error::runtime(crate::script::object::ERR_WRONG_TYPE));
        };
        Ok(model.moving.is_some_and(|m| m.frame() == h))
    })?;
    for registry in [
        super::super::REG_FRAME_METHODS,
        super::super::REG_TEXTURE_METHODS,
        super::super::REG_FONTSTRING_METHODS,
        super::super::REG_REGION_METHODS,
    ] {
        let methods: Table = lua.named_registry_value(registry)?;
        methods.set("IsDragging", is_dragging.clone())?;
    }
    let g = lua.globals();
    g.set(
        "SetModernScriptArgs",
        // `lua_toboolean`: only nil and false are off.
        lua.create_function(|lua, enabled: Value| {
            let on = !matches!(enabled, Value::Nil | Value::Boolean(false));
            lua.app_data_mut::<ModernArgs>().expect("installed").0 = on;
            Ok(on)
        })?,
    )?;
    g.set(
        "GetModernScriptArgs",
        lua.create_function(|lua, ()| Ok(modern_args(lua)))?,
    )?;
    g.set("LE_SCRIPT_BINDING_TYPE_INTRINSIC_PRECALL", 0)?;
    g.set("LE_SCRIPT_BINDING_TYPE_EXTRINSIC", 1)?;
    g.set("LE_SCRIPT_BINDING_TYPE_INTRINSIC_POSTCALL", 2)?;
    Ok(())
}
