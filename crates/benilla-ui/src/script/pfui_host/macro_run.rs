//! ClassicAPI's macro runner: every macro body (an action-bar macro, the secure button's `macro`
//! verb, `RunMacroText`) runs line by line as `EXECUTE_CHAT_LINE`, each line from its first
//! character past the leading blanks; a line starting `#` (`#showtooltip`, `#show`, a comment) is
//! never sent, and `StopMacro()` (`/stopmacro`) ends the body running now after its line. The run
//! keeps the macro and the button it was started with: `GetRunningMacro()` is the saved macro's
//! index (nil for text), `GetRunningMacroButton()` the button. A body that runs another macro
//! (a `/click` on a macro button) nests: the inner run keeps its own stop flag, macro and button
//! and restores the outer ones when it ends.
//!
//! Follows ClassicAPI's `macro/RunBody.cpp` and `macro/Execute.cpp`.

use mlua::{Lua, Value};

use crate::script::{Model, ScriptValue};

#[derive(Default)]
struct Running {
    stop: bool,
    macro_id: Option<u32>,
    button: Option<String>,
}

fn with_running<T>(lua: &Lua, f: impl FnOnce(&mut Running) -> T) -> T {
    if lua.app_data_ref::<Running>().is_none() {
        lua.set_app_data(Running::default());
    }
    let mut running = lua.app_data_mut::<Running>().expect("running");
    f(&mut running)
}

/// Run `body` as the macro `macro_id` (none for text) started with `button`.
pub fn run_body(lua: &Lua, body: &str, macro_id: Option<u32>, button: Option<String>) {
    let outer = with_running(lua, |running| {
        std::mem::replace(
            running,
            Running {
                stop: false,
                macro_id,
                button,
            },
        )
    });
    // The engine's tokenizer splits on `\r` and `\n` and skips the empty pieces.
    for line in body.split(['\r', '\n']) {
        let text = line.trim_start_matches([' ', '\t']);
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        super::fire_pfui_event(
            lua,
            "EXECUTE_CHAT_LINE",
            vec![ScriptValue::Str(text.to_string())],
        );
        if with_running(lua, |running| running.stop) {
            break;
        }
    }
    with_running(lua, |running| *running = outer);
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    // StopMacro(): the body running now ends after its line; nothing when none runs.
    g.set(
        "StopMacro",
        lua.create_function(|lua, ()| {
            with_running(lua, |running| running.stop = true);
            Ok(())
        })?,
    )?;
    g.set(
        "GetRunningMacroButton",
        lua.create_function(|lua, ()| Ok(with_running(lua, |running| running.button.clone())))?,
    )?;
    g.set(
        "GetRunningMacro",
        lua.create_function(|lua, ()| {
            let id = with_running(lua, |running| running.macro_id);
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(id
                .filter(|id| model.macros.by_id(*id).is_some())
                .and_then(|id| model.macros.index_of_id(id)))
        })?,
    )?;
    // RunMacroText(text [, button]): the text as a macro body of its own, with no saved macro.
    g.set(
        "RunMacroText",
        lua.create_function(|lua, (text, button): (Value, Value)| {
            let text = match text {
                Value::String(s) => s.to_string_lossy(),
                Value::Integer(n) => n.to_string(),
                Value::Number(n) => lua
                    .coerce_string(Value::Number(n))?
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default(),
                _ => {
                    return Err(mlua::Error::runtime(
                        "Usage: RunMacroText(\"text\" [, \"button\"])",
                    ))
                }
            };
            let button = match button {
                Value::String(s) => Some(s.to_string_lossy()),
                _ => None,
            };
            // The engine's copy keeps the body's last byte for the NUL.
            let mut end = text.len().min(crate::script::macros::BODY_COPY_BYTES);
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            run_body(lua, &text[..end], None, button);
            Ok(())
        })?,
    )?;
    Ok(())
}
