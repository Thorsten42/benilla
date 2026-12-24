//! `CHAT_MSG_*` arg11 (line id) and arg12 (sender GUID), and `GetCurrentChatEvent` and
//! `GetCurrentChatGUID`: the chat event whose handlers run now, with the arguments they got. An event raised inside another one's handlers is the current one
//! until its own handlers are done.
//!
//! Follows ClassicAPI's `chat/EventArgs.cpp` and `chat/SystemMessage.cpp`.

use crate::script::ScriptValue;
use mlua::{Lua, MultiValue, Table, Value};

const REG_STACK: &str = "benilla.pfui.chat_events";

/// The event in progress while it lives: [`enter`] pushes it, the drop pops it.
pub(crate) struct ChatEvent<'a> {
    lua: &'a Lua,
    pushed: bool,
}

impl Drop for ChatEvent<'_> {
    fn drop(&mut self) {
        if !self.pushed {
            return;
        }
        if let Ok(stack) = self.lua.named_registry_value::<Table>(REG_STACK) {
            let _ = stack.raw_remove(stack.raw_len());
        }
    }
}

/// The last line id given (`++g_lineID`, a `uint32` never reset).
#[derive(Default)]
struct LineIds(u32);

/// The sender of the chat line being fired, 0 for none (`g_sender`).
#[derive(Default)]
struct Sender(u64);

/// ClassicAPI's `SenderScope`: names the sender of the chat line fired inside it, a player GUID
/// alone (the caller filters monsters and GM-tagged lines), and puts the outer one back.
pub struct SenderScope {
    lua: Lua,
    outer: u64,
}

impl SenderScope {
    pub fn new(lua: &Lua, guid: u64) -> Self {
        let outer = lua
            .app_data_mut::<Sender>()
            .map_or(0, |mut sender| std::mem::replace(&mut sender.0, guid));
        SenderScope {
            lua: lua.clone(),
            outer,
        }
    }
}

impl Drop for SenderScope {
    fn drop(&mut self) {
        if let Some(mut sender) = self.lua.app_data_mut::<Sender>() {
            sender.0 = self.outer;
        }
    }
}

/// Whether `event` is a chat line from the chat fire site: a `CHAT_MSG_*` event with the ten
/// stock arguments, on a ClassicAPI client.
fn chat_line(lua: &Lua, event: &str, args: &[ScriptValue]) -> bool {
    event.starts_with("CHAT_MSG_") && args.len() == 10 && super::installed(lua).unwrap_or(false)
}

/// ClassicAPI's arg12, taken where the line is raised so a held walk keeps it: the scope's
/// sender as a GUID string, "" for none.
pub(crate) fn name_sender(lua: &Lua, event: &str, args: &mut Vec<ScriptValue>) {
    if !chat_line(lua, event, args) {
        return;
    }
    let guid = lua.app_data_ref::<Sender>().map_or(0, |sender| sender.0);
    args.push(ScriptValue::Str(if guid == 0 {
        String::new()
    } else {
        super::guid_events::guid_string(guid)
    }));
}

/// The next line id for a chat line [`name_sender`] tagged, `None` for any other event.
pub(crate) fn next_line(lua: &Lua, event: &str, args: &[ScriptValue]) -> Option<u32> {
    if !event.starts_with("CHAT_MSG_")
        || args.len() != 11
        || !super::installed(lua).unwrap_or(false)
    {
        return None;
    }
    let mut ids = lua.app_data_mut::<LineIds>()?;
    ids.0 = ids.0.wrapping_add(1);
    Some(ids.0)
}

/// ClassicAPI's `FireSite`: the tagged line takes its line id as arg11, before its arg12, as it
/// fires.
pub(crate) fn number_line(lua: &Lua, event: &str, args: &mut Vec<ScriptValue>) {
    if let Some(line) = next_line(lua, event, args) {
        args.insert(10, ScriptValue::Int(i64::from(line)));
    }
}

pub(crate) fn enter<'a>(lua: &'a Lua, event: &str, args: &[ScriptValue]) -> ChatEvent<'a> {
    let pushed = event.starts_with("CHAT_MSG_")
        && super::installed(lua).unwrap_or(false)
        && push(lua, event, args).is_ok();
    ChatEvent { lua, pushed }
}

fn push(lua: &Lua, event: &str, args: &[ScriptValue]) -> mlua::Result<()> {
    let stack: Table = lua.named_registry_value(REG_STACK)?;
    let entry = lua.create_table()?;
    entry.raw_set(1, event)?;
    for (i, arg) in args.iter().enumerate() {
        entry.raw_set(i + 2, arg.clone().into_lua(lua)?)?;
    }
    entry.raw_set("n", args.len() + 1)?;
    stack.raw_set(stack.raw_len() + 1, entry)
}

fn current(lua: &Lua) -> mlua::Result<Option<Table>> {
    let stack: Table = lua.named_registry_value(REG_STACK)?;
    match stack.raw_get::<Value>(stack.raw_len())? {
        Value::Table(entry) => Ok(Some(entry)),
        _ => Ok(None),
    }
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_named_registry_value(REG_STACK, lua.create_table()?)?;
    lua.set_app_data(LineIds::default());
    lua.set_app_data(Sender::default());
    let globals = lua.globals();
    globals.set(
        "GetCurrentChatEvent",
        lua.create_function(|lua, ()| {
            let Some(entry) = current(lua)? else {
                return Ok(MultiValue::new());
            };
            let n: usize = entry.raw_get("n")?;
            let mut values = Vec::with_capacity(n);
            for i in 1..=n {
                values.push(entry.raw_get::<Value>(i)?);
            }
            Ok(MultiValue::from_vec(values))
        })?,
    )?;
    // The sender's GUID, the event's `arg12` (position 13 after the name); nothing for `""` or
    // outside a chat event.
    globals.set(
        "GetCurrentChatGUID",
        lua.create_function(|lua, ()| {
            let Some(entry) = current(lua)? else {
                return Ok(MultiValue::new());
            };
            match entry.raw_get::<Value>(13)? {
                Value::String(s) if !s.as_bytes().is_empty() => {
                    Ok(MultiValue::from_vec(vec![Value::String(s)]))
                }
                _ => Ok(MultiValue::new()),
            }
        })?,
    )?;
    // SendSystemMessage(msg): a local `CHAT_MSG_SYSTEM` line, as the engine's own system lines
    // reach the chat frames (ClassicAPI's `chat/SystemMessage.cpp`).
    globals.set(
        "SendSystemMessage",
        lua.create_function(|lua, message: Value| {
            let text = match message {
                Value::String(s) => s.to_string_lossy(),
                Value::Integer(n) => n.to_string(),
                Value::Number(n) => crate::script::binding_abi::lua_number_text(n),
                _ => {
                    return Err(mlua::Error::runtime(
                        "Usage: SendSystemMessage(\"message\")",
                    ))
                }
            };
            crate::script::tick::fire_event_into(
                lua,
                "CHAT_MSG_SYSTEM",
                crate::script::tick::system_chat_args(text),
            );
            Ok(())
        })?,
    )
}
