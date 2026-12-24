//! Slider methods a ClassicAPI client adds to 1.12's:
//!
//! - `SetStepsPerPage(stepsPerPage)` / `GetStepsPerPage()`: how many value steps a press off the
//!   thumb moves the value toward the cursor; 0, the default, jumps the thumb under the cursor and
//!   drags as 1.12 does ([`crate::script::slider::begin_drag`]). The number must be in the int32
//!   range and is kept as its low byte, read back signed, so 200 reads -56 and pages nothing. The
//!   XML `stepsPerPage` sets it.
//! - `IsDraggingThumb()`: whether a press on the slider holds its drag now.
//! - `SetValue(value [, treatAsMouseEvent])`: a true second argument makes the value the player's
//!   own ([`crate::widget::SliderState::store_dragged`]), which `OnValueChanged(self, value,
//!   userInput)` tells ([`changing`]).
//! - A disabled slider (`Disable()`) takes a press as a plain frame does: no drag, no value
//!   ([`set_disabled`]).
//!
//! Follows ClassicAPI's `slider/Value.cpp`, `slider/Enable.cpp`.

use mlua::{Function, Lua, Table, Value};

use crate::script::object::frame_handle_of;
use crate::script::Model;

/// The slider whose `OnValueChanged` runs, and whether the player moved it.
#[derive(Clone, Copy, Default)]
struct Change(Option<(u32, bool)>);

fn change(lua: &Lua) -> Change {
    lua.app_data_ref::<Change>().map(|c| *c).unwrap_or_default()
}

/// Puts an outer change back when the fire ends.
pub(crate) struct Changing<'a> {
    lua: &'a Lua,
    outer: Change,
}

/// Slider `id` is about to run `OnValueChanged`, for the player's own input or a script's change.
pub(crate) fn changing(lua: &Lua, id: u32, user_input: bool) -> Changing<'_> {
    let outer = change(lua);
    lua.set_app_data(Change(Some((id, user_input))));
    Changing { lua, outer }
}

impl Drop for Changing<'_> {
    fn drop(&mut self) {
        self.lua.set_app_data(self.outer);
    }
}

/// `userInput`, for the `OnValueChanged` of slider `id` that is running ([`super::script_args`]).
pub(super) fn user_input(lua: &Lua, id: u32) -> Option<bool> {
    let running = change(lua).0;
    running.filter(|(of, _)| *of == id).map(|(_, input)| input)
}

/// `Disable()` and `Enable()`'s engine half.
pub fn set_disabled(lua: &Lua, slider: &Table, disabled: bool) -> mlua::Result<()> {
    crate::script::slider::with_slider(lua, slider, |s| s.disabled = disabled)
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let methods: Table = lua.named_registry_value("__benilla_slider_methods")?;
    let set_value: Function = methods.get("SetValue")?;
    methods.set(
        "SetValue",
        lua.create_function(move |lua, (this, value, mouse): (Table, Value, Value)| {
            if matches!(mouse, Value::Nil | Value::Boolean(false)) {
                return set_value.call::<()>((this, value));
            }
            crate::script::slider::set_dragged(lua, &this, value)
        })?,
    )?;
    methods.set(
        "SetStepsPerPage",
        lua.create_function(|lua, (this, n): (Table, Value)| {
            let n =
                lua.coerce_number(n.clone()).ok().flatten().filter(|_| {
                    matches!(n, Value::Integer(_) | Value::Number(_) | Value::String(_))
                });
            let Some(n) = n.filter(|n| *n > -2_147_483_649.0 && *n < 2_147_483_648.0) else {
                let name = crate::script::binding_abi::name_of(lua, &this);
                return Err(mlua::Error::runtime(format!(
                    "Usage: {name}:SetStepsPerPage(stepsPerPage)"
                )));
            };
            let byte = (n as i32) as i8;
            crate::script::slider::with_slider(lua, &this, |s| s.steps_per_page = byte)
        })?,
    )?;
    methods.set(
        "GetStepsPerPage",
        lua.create_function(|lua, this: Table| {
            crate::script::slider::with_slider(lua, &this, |s| i64::from(s.steps_per_page))
        })?,
    )?;
    methods.set(
        "IsDraggingThumb",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(model.slider_drag.as_ref().is_some_and(|d| d.slider == h))
        })?,
    )?;
    Ok(())
}
