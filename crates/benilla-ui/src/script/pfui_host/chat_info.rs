//! `C_ChatInfo.SendChatMessage(message [, chatType [, languageID [, target]]])`: 1.12's own
//! `SendChatMessage` with the language named by its `Languages.dbc` id. An id with no row sends
//! nothing, and nil leaves the race's language.
//!
//! Follows ClassicAPI's `chat/Send.cpp`.

use mlua::{Function, Lua, Value};

use crate::script::Model;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let send = lua.globals().get::<Function>("SendChatMessage")?;
    super::data_loads::namespace(lua, "C_ChatInfo")?.set(
        "SendChatMessage",
        lua.create_function(
            move |lua, (text, kind, language, target): (Value, Value, Value, Value)| {
                let id = match language {
                    Value::Integer(id) => Some(id as f64),
                    Value::Number(id) => Some(id),
                    _ => None,
                };
                let Some(id) = id else {
                    return send.call::<()>((text, kind, language, target));
                };
                let name = {
                    let model = lua.app_data_ref::<Model>().expect("model app_data");
                    let named = |row: &&(u32, String)| id >= 0.0 && row.0 == id as u32;
                    model
                        .language_table
                        .iter()
                        .find(named)
                        .map(|(_, name)| name.clone())
                };
                match name {
                    Some(name) => send.call::<()>((text, kind, name, target)),
                    None => Ok(()),
                }
            },
        )?,
    )
}
