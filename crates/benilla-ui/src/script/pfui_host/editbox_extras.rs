//! EditBox methods a ClassicAPI client adds to 1.12's:
//!
//! - `ClearHistory()`: the up/down input history emptied, its line limit kept, so the box records
//!   again afterwards.
//! - `SetHighlightColor(r, g, b [, a])` / `GetHighlightColor()`: the selection's tint, the colour
//!   of the box's three selection quads; each part clamped to 0..1 and truncated to a byte, alpha
//!   1 when absent; the getter answers the bytes over 255.
//! - `SetCountInvisibleLetters(count)` / `IsCountInvisibleLetters()`: whether the letter limit of
//!   `SetMaxLetters` also counts a colour code's and a link's hidden characters
//!   ([`crate::markup::ClassMap::num_letters_with_markup`]); off by default, and the XML
//!   `countInvisibleLetters` sets it. The caret and `GetNumLetters` count as before.
//! - `IsInIMECompositionMode()`: 1 while an input method composes into the box, else nil.
//!
//! And the box keeps its history as retail does: a line equal to the newest one is not added
//! again, though the next Up starts at the newest line as after any add. Only the newest line is
//! compared, letter case included.
//!
//! Deviation: `IsInIMECompositionMode` is always nil and `OnCharComposition` never runs: the
//! host hands the box committed characters only, never an input method's composition.
//!
//! Follows ClassicAPI's `editbox/Methods.cpp`, `editbox/CountInvisibleLetters.cpp`,
//! `editbox/History.cpp`, `editbox/Ime.cpp`.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::object::frame_handle_of;
use crate::script::Model;
use crate::widget::{FrameHandle, KindState};

/// Run `f` over the box's state; a frame that is no EditBox reads `None`.
fn with_box<T>(
    lua: &Lua,
    this: &Table,
    f: impl FnOnce(&mut crate::widget::EditBoxState) -> T,
) -> mlua::Result<Option<T>> {
    let h = frame_handle_of(lua, this)?;
    let mut model = lua.app_data_mut::<Model>().expect("model");
    Ok(match model.arena.frame_mut(h).map(|f| &mut f.kind_state) {
        Some(KindState::EditBox(eb)) => Some(f(eb)),
        _ => None,
    })
}

/// Whether a layer VM keeps `line` out of box `h`'s history, as its newest line again
/// (`editbox/History.cpp`, `IsNewest`). The stock client adds it.
pub(crate) fn repeats_newest(lua: &Lua, h: FrameHandle, line: &str) -> bool {
    let model = lua.app_data_ref::<Model>().expect("model");
    model.classicapi
        && match model.arena.frame(h).map(|f| &f.kind_state) {
            Some(KindState::EditBox(eb)) => eb.history.last().is_some_and(|newest| newest == line),
            _ => false,
        }
}

/// `ColorByte`: a number clamped to 0..1 and truncated to a byte, `absent` for a non-number.
fn color_byte(lua: &Lua, value: Option<&Value>, absent: f64) -> u8 {
    let v = value
        .and_then(|v| lua.coerce_number(v.clone()).ok().flatten())
        .unwrap_or(absent);
    (v.clamp(0.0, 1.0) * 255.0) as u8
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let methods: Table = lua.named_registry_value(crate::script::editbox::REG_EDITBOX_METHODS)?;
    methods.set(
        "ClearHistory",
        lua.create_function(|lua, this: Table| {
            with_box(lua, &this, |eb| {
                eb.history.clear();
                eb.history_pos = None;
                eb.history_draft = None;
            })?;
            Ok(())
        })?,
    )?;
    methods.set(
        "SetHighlightColor",
        lua.create_function(|lua, (this, rest): (Table, MultiValue)| {
            let parts: Vec<Value> = rest.into_iter().collect();
            let number = |i: usize| {
                parts
                    .get(i)
                    .is_some_and(|v| lua.coerce_number(v.clone()).ok().flatten().is_some())
            };
            if !(number(0) && number(1) && number(2)) {
                return Err(mlua::Error::runtime(
                    "Usage: EditBox:SetHighlightColor(r, g, b [, a])",
                ));
            }
            let [r, g, b, a] = [0, 1, 2, 3].map(|i| color_byte(lua, parts.get(i), 1.0));
            crate::script::editbox::set_selection_color(
                lua,
                &this,
                crate::color::Rgba8::rgba(r, g, b, a),
            )
        })?,
    )?;
    methods.set(
        "GetHighlightColor",
        lua.create_function(|lua, this: Table| {
            let color = with_box(lua, &this, |eb| eb.highlight_color)?
                .unwrap_or(crate::color::Rgba8::WHITE);
            let part = |c: u8| f64::from(c) / 255.0;
            Ok((part(color.r), part(color.g), part(color.b), part(color.a)))
        })?,
    )?;
    methods.set(
        "SetCountInvisibleLetters",
        lua.create_function(|lua, (this, count): (Table, Value)| {
            let on = !matches!(count, Value::Nil | Value::Boolean(false));
            with_box(lua, &this, |eb| eb.count_invisible_letters = on)?;
            Ok(())
        })?,
    )?;
    methods.set(
        "IsCountInvisibleLetters",
        lua.create_function(|lua, this: Table| {
            Ok(with_box(lua, &this, |eb| eb.count_invisible_letters)?.unwrap_or(false))
        })?,
    )?;
    methods.set(
        "SetReadOnly",
        lua.create_function(|lua, (this, read_only): (Table, Value)| {
            let on = !matches!(read_only, Value::Nil | Value::Boolean(false));
            with_box(lua, &this, |eb| eb.read_only = on)?;
            Ok(())
        })?,
    )?;
    methods.set(
        "IsReadOnly",
        lua.create_function(|lua, this: Table| {
            Ok(with_box(lua, &this, |eb| eb.read_only)?.unwrap_or(false))
        })?,
    )?;
    methods.set(
        "IsInIMECompositionMode",
        lua.create_function(|lua, this: Table| {
            frame_handle_of(lua, &this)?;
            Ok(Value::Nil)
        })?,
    )?;
    Ok(())
}
