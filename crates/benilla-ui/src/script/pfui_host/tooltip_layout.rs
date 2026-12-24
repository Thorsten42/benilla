//! GameTooltip methods a ClassicAPI client adds to 1.12's:
//!
//! - `GetMinimumWidth()`: the width `SetMinimumWidth` set, then nil for 4.3.4's force flag, which
//!   1.12 lacks.
//! - `GetPadding()`: the padding as it is kept, in layout units: `SetPadding` converts on the way
//!   in, so this is not the number it was given.
//! - `AddTexture(texture)`: a texture at the start of the tooltip's last line, from the template's
//!   `<name>Texture1..3`, laid out by 1.12's own unreached routine (`0x5303d0`, in
//!   `modern_widgets.lua`): the last line moves right by the texture's width and the line under
//!   it back; it answers whether a texture was placed. Three per tooltip, never on the first line,
//!   and never on a line with a texture on it or on the line above, whose anchors the routine
//!   would overwrite. The tooltip's sizer adds the texture's width to its line's
//!   ([`pin_texture`]). The clear takes them off ([`clear_textures`]), the line under each back at
//!   the template's gap.
//! - More lines than the template declares: 1.12 drops every line past the template's 30
//!   (`0x530291`); a pair of font strings is made as a line is about to take the last one
//!   ([`grow_lines`]), so a tooltip keeps one spare.
//!
//! And two anchors `SetOwner` and `SetAnchorType` take beside 1.12's, `ANCHOR_TOP` and
//! `ANCHOR_BOTTOM` ([`anchor_by_name`]), which 1.12 reads as `ANCHOR_LEFT`.
//!
//! Follows ClassicAPI's `tooltip/Layout.cpp`, `tooltip/AddTexture.cpp`, `tooltip/Clear.cpp`,
//! `tooltip/LinePool.cpp`.

use mlua::{Function, Lua, Table, Value};

use crate::script::object::frame_handle_of;
use crate::script::Model;
use crate::widget::{FrameHandle, KindState, TooltipAnchor};

/// Registry key of `modern_widgets.lua`'s texture clear, `clear(tooltip)`.
pub const TEXTURE_CLEAR: &str = "benilla.pfui.tooltip_texture_clear";

/// Registry key of `modern_widgets.lua`'s line growth,
/// `grow(tooltip, name, lastLeft, lastRight, number)`.
pub const LINE_GROWTH: &str = "benilla.pfui.tooltip_line_growth";

/// The next pairs of tooltip `h`, made while the line about to be written would take its last one:
/// named, anchored and in the fonts as the pair before, hidden. A tooltip whose template declares
/// no line gets none, and neither does one of a VM without the layer.
pub(crate) fn grow_lines(lua: &Lua, this: &Table, h: FrameHandle) -> mlua::Result<()> {
    loop {
        let (name, held, last) = {
            let mut model = lua.app_data_mut::<Model>().expect("model");
            let Some(KindState::Tooltip(t)) = model.arena.frame(h).map(|f| &f.kind_state) else {
                return Ok(());
            };
            let held = t.left_lines.len();
            let (Some(&left), Some(&right)) = (t.left_lines.last(), t.right_lines.last()) else {
                return Ok(());
            };
            if t.num_lines + 1 < held {
                return Ok(());
            }
            let last = (model.region_id(left), model.region_id(right));
            let name = crate::script::binding_abi::frame_name(&model, h);
            (name, held, last)
        };
        let Some(grow) = lua.named_registry_value::<Option<Function>>(LINE_GROWTH)? else {
            return Ok(());
        };
        let left = crate::script::region::region_wrapper(lua, last.0)?;
        let right = crate::script::region::region_wrapper(lua, last.1)?;
        grow.call::<()>((this, name, left, right, held + 1))?;
        // The pair could not be made: the line writer drops what does not fit, as 1.12 does.
        if with_tip(lua, this, |t| t.left_lines.len())? <= held {
            return Ok(());
        }
    }
}

/// `AddTexture`'s half in the sizer: `texture` counts in the width of the line whose left text is
/// `line`.
pub fn pin_texture(lua: &Lua, this: &Table, line: &Table, texture: &Table) -> mlua::Result<()> {
    let h = frame_handle_of(lua, this)?;
    let line = crate::script::region::region_handle_of(lua, line)?;
    let texture = crate::script::region::region_handle_of(lua, texture)?;
    let mut model = lua.app_data_mut::<Model>().expect("model");
    if let Ok(t) = crate::script::tooltip::tip_mut(&mut model, h) {
        t.textures.push((line, texture));
    }
    Ok(())
}

/// The clear's half for `AddTexture`: each texture hidden and its line and the one under it
/// anchored back at the template's gap, before `OnTooltipCleared`, which may add textures again.
pub(crate) fn clear_textures(lua: &Lua, h: FrameHandle) {
    {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        if let Ok(t) = crate::script::tooltip::tip_mut(&mut model, h) {
            t.textures.clear();
        }
    }
    let Ok(Some(clear)) = lua.named_registry_value::<Option<Function>>(TEXTURE_CLEAR) else {
        return;
    };
    let id = lua.app_data_mut::<Model>().expect("model").frame_id(h);
    let run = crate::script::object::frame_wrapper(lua, id).and_then(|w| clear.call::<()>(w));
    if let Err(e) = run {
        lua.app_data_mut::<Model>()
            .expect("model")
            .record_lua_error(&e);
    }
}

/// The anchor of a name in any case: the two ClassicAPI adds, then 1.12's.
pub(crate) fn anchor_by_name(name: &str) -> Option<TooltipAnchor> {
    if name.eq_ignore_ascii_case("ANCHOR_TOP") {
        return Some(TooltipAnchor::Top);
    }
    if name.eq_ignore_ascii_case("ANCHOR_BOTTOM") {
        return Some(TooltipAnchor::Bottom);
    }
    crate::script::tooltip::anchor_by_name(name)
}

fn with_tip<T>(
    lua: &Lua,
    this: &Table,
    f: impl FnOnce(&crate::widget::TooltipState) -> T,
) -> mlua::Result<T> {
    let h = frame_handle_of(lua, this)?;
    let model = lua.app_data_ref::<Model>().expect("model");
    match model.arena.frame(h).map(|f| &f.kind_state) {
        Some(KindState::Tooltip(t)) => Ok(f(t)),
        _ => Err(mlua::Error::runtime(crate::script::object::ERR_WRONG_TYPE)),
    }
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let methods: Table = lua.named_registry_value("__benilla_tooltip_methods")?;
    methods.set(
        "GetMinimumWidth",
        lua.create_function(|lua, this: Table| {
            let w = with_tip(lua, &this, |t| t.min_width)?;
            Ok((f64::from(w), Value::Nil))
        })?,
    )?;
    methods.set(
        "GetPadding",
        lua.create_function(|lua, this: Table| {
            Ok(f64::from(with_tip(lua, &this, |t| t.padding)?))
        })?,
    )?;
    Ok(())
}
