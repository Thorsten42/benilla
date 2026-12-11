//! The EditBox caret methods a ClassicAPI client backports: `SetCursorPosition(position)` and
//! `GetCursorPosition()`, a byte offset from the start of the text, `GetUTF8CursorPosition()`,
//! the characters before the caret, `ClearHighlightText()`, with `HasFocus()` and the global
//! `GetCurrentKeyBoardFocus()`.
//!
//! Follows ClassicAPI's `editbox/Methods.cpp`, `editbox/Focus.cpp`.
// Deviation: an offset inside a UTF-8 character lands on that character's start and a negative
// one on the start of the text, where the DLL hands the engine's setter the offset as given.

use crate::script::object::frame_handle_of;
use crate::script::Model;
use crate::widget::KindState;
use mlua::{Lua, Table, Value};

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    // ClassicAPI's `GetCurrentKeyBoardFocus()`: the edit box that holds the keyboard focus, nil
    // for none.
    lua.globals().set(
        "GetCurrentKeyBoardFocus",
        lua.create_function(|lua, ()| {
            let id = {
                let mut model = lua.app_data_mut::<Model>().expect("model");
                model.focused_editbox.map(|h| model.frame_id(h))
            };
            match id {
                Some(id) => Ok(Value::Table(crate::script::object::frame_wrapper(lua, id)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;
    let methods: Table = lua.named_registry_value(crate::script::editbox::REG_EDITBOX_METHODS)?;
    // ClassicAPI's `editbox:HasFocus()` (`editbox/Methods.cpp`): whether this box owns the keyboard
    // focus, the one box SetFocus last gave it and ClearFocus has not taken back.
    methods.set(
        "HasFocus",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(model.focused_editbox == Some(h))
        })?,
    )?;
    methods.set(
        "SetCursorPosition",
        lua.create_function(|lua, (this, position): (Table, Value)| {
            let h = frame_handle_of(lua, &this)?;
            let Some(position) = lua.coerce_number(position)? else {
                return Err(mlua::Error::runtime(
                    "Usage: EditBox:SetCursorPosition(position)",
                ));
            };
            // The DLL's `static_cast<int>`, then the text's bounds.
            let byte = if position.is_finite() {
                position.max(0.0) as usize
            } else {
                0
            };
            let mut model = lua.app_data_mut::<Model>().expect("model");
            if let Some(KindState::EditBox(eb)) =
                model.arena.frame_mut(h).map(|f| &mut f.kind_state)
            {
                eb.move_caret_to(byte, false);
            }
            Ok(())
        })?,
    )?;
    methods.set(
        "GetCursorPosition",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(match model.arena.frame(h).map(|f| &f.kind_state) {
                Some(KindState::EditBox(eb)) => eb.cursor.min(eb.text.len()),
                _ => 0,
            })
        })?,
    )?;
    methods.set(
        "GetUTF8CursorPosition",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(match model.arena.frame(h).map(|f| &f.kind_state) {
                Some(KindState::EditBox(eb)) => {
                    eb.text[..eb.cursor.min(eb.text.len())].chars().count()
                }
                _ => 0,
            })
        })?,
    )?;
    // The selection collapses onto the caret, which stays where it is (`HighlightText(0, 0)`
    // would take it to the start).
    methods.set(
        "ClearHighlightText",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            let mut model = lua.app_data_mut::<Model>().expect("model");
            if let Some(KindState::EditBox(eb)) =
                model.arena.frame_mut(h).map(|f| &mut f.kind_state)
            {
                let caret = eb.cursor;
                eb.move_caret_to(caret, false);
            }
            Ok(())
        })?,
    )
}
