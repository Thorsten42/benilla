//! A ClassicAPI ScrollingMessageFrame's history: `AddMessage` keeps the arguments after the colour
//! with the message, `GetMessageInfo(index)` reads a message back, the oldest first, with them,
//! `BackFillMessage` adds a message as the oldest (pfUI restores its chat history with it),
//! `RemoveMessagesByPredicate(predicate)` removes the messages the predicate selects, and
//! `TransformMessages(predicate, transform)` rewrites them with what the transform returns, in
//! `AddMessage`'s argument order: the record as a new message's, so it shows and fades from the
//! start. Each function is called with a message's `GetMessageInfo` values, oldest first, and one
//! that raises leaves its message (the error is reported); one that adds, removes or clears
//! messages or sets the line limit ends the walk, with nothing removed and the lines already
//! rewritten kept.
//!
//! Also the frame's insert mode, `SetInsertMode(mode)` / `GetInsertMode()` with the
//! `SCROLLING_MESSAGE_FRAME_INSERT_MODE_TOP` (1) and `_BOTTOM` (2) globals: in TOP mode the lines
//! hang from the top, the newest first; a change lays the lines out again. And
//! `AddOnDisplayRefreshedCallback(callback)`: each callback runs as `callback(frame)`, in the order
//! added, once after the frame's own update when what it shows changed since (a relayout or a
//! message), each under the error handler ([`run_refreshed`]).
//!
//! Follows ClassicAPI's `scrollingmessageframe/MessageInfo.cpp`, `scrollingmessageframe/InsertMode.cpp`,
//! `scrollingmessageframe/DisplayRefreshed.cpp`.

use crate::script::messageframe::{fire_scroll_changes, is_number, message_text};
use crate::script::object::frame_handle_of;
use crate::script::{Model, UiScript};
use crate::widget::{KindState, MessageLine};
use mlua::{Function, Lua, MultiValue, Table, Value};

/// Frame table → { line serial → extra-argument table with its `n` }.
const REG_EXTRAS: &str = "benilla.pfui.message_extras";
/// Frame table → its display-refreshed callbacks, in the order added.
const REG_REFRESHED: &str = "benilla.pfui.message_refreshed";

/// `SCROLLING_MESSAGE_FRAME_INSERT_MODE_TOP` and `_BOTTOM`.
const INSERT_MODE_TOP: i64 = 1;
const INSERT_MODE_BOTTOM: i64 = 2;

/// Whether [`run_refreshed`] has callbacks to consider for the frame `h`: what it shows changed.
pub(crate) fn refresh_owed(model: &Model, h: crate::widget::FrameHandle) -> bool {
    matches!(
        model.arena.frame(h).map(|f| &f.kind_state),
        Some(KindState::ScrollingMessage(smf)) if smf.display_dirty
    )
}

/// After the frame's own update: its callbacks, when what it shows changed, each as
/// `callback(frame)` under the error handler; the mark is cleared after them, so a change a
/// callback makes does not run them again.
pub(crate) fn run_refreshed(lua: &Lua, h: crate::widget::FrameHandle) {
    let dirty = refresh_owed(&lua.app_data_ref::<Model>().expect("model"), h);
    if !dirty {
        return;
    }
    let run = || -> mlua::Result<()> {
        // A VM without the extension has no callbacks.
        let Some(frames) = lua.named_registry_value::<Option<Table>>(REG_REFRESHED)? else {
            return Ok(());
        };
        let id = lua.app_data_mut::<Model>().expect("model").frame_id(h);
        let this = crate::script::object::frame_wrapper(lua, id)?;
        let Value::Table(callbacks) = frames.raw_get::<Value>(&this)? else {
            return Ok(());
        };
        let handler = crate::script::stdlib::error_function(lua);
        for callback in callbacks.sequence_values::<mlua::Function>() {
            let callback = callback?;
            let outcome = match &handler {
                Some(handler) => callback.call_under::<()>(handler, this.clone()),
                None => callback.call::<()>(this.clone()),
            };
            if let Err(e) = outcome {
                lua.app_data_mut::<Model>()
                    .expect("model")
                    .record_lua_error(&e);
            }
        }
        Ok(())
    };
    if let Err(e) = run() {
        lua.app_data_mut::<Model>()
            .expect("model")
            .record_lua_error(&e);
    }
    let mut model = lua.app_data_mut::<Model>().expect("model");
    if let Some(KindState::ScrollingMessage(smf)) =
        model.arena.frame_mut(h).map(|f| &mut f.kind_state)
    {
        smf.display_dirty = false;
    }
}

/// The first extra argument's position after `self`: text, r, g, b, then the extras (the stock
/// id is the first of them).
const FIRST_EXTRA: usize = 5;

fn lines(lua: &Lua, this: &Table) -> mlua::Result<Vec<MessageLine>> {
    let h = frame_handle_of(lua, this)?;
    let model = lua.app_data_ref::<Model>().expect("model");
    match model.arena.frame(h).map(|f| &f.kind_state) {
        Some(KindState::ScrollingMessage(smf)) => Ok(smf.lines.iter().cloned().collect()),
        _ => Err(mlua::Error::runtime(crate::script::object::ERR_WRONG_TYPE)),
    }
}

/// The serials of the frame's lines, oldest first.
fn serials(lua: &Lua, this: &Table) -> mlua::Result<Vec<u64>> {
    Ok(lines(lua, this)?.iter().map(|l| l.serial).collect())
}

/// `StoreExtras`: the arguments after the colour kept under the line's serial, nothing kept for
/// none; the records of lines the ring has dropped go with them.
fn store_extras(lua: &Lua, this: &Table, serial: u64, args: &[Value]) -> mlua::Result<()> {
    let frames: Table = lua.named_registry_value(REG_EXTRAS)?;
    let records = match frames.raw_get::<Value>(this)? {
        Value::Table(records) => records,
        _ if args.is_empty() => return Ok(()),
        _ => {
            let records = lua.create_table()?;
            frames.raw_set(this, &records)?;
            records
        }
    };
    let live = serials(lua, this)?;
    let mut dropped = Vec::new();
    for pair in records.pairs::<u64, Value>() {
        let (key, _) = pair?;
        if !live.contains(&key) {
            dropped.push(key);
        }
    }
    for key in dropped {
        records.raw_set(key, Value::Nil)?;
    }
    if args.is_empty() {
        return records.raw_set(serial, Value::Nil);
    }
    let extras = lua.create_table()?;
    for (i, value) in args.iter().enumerate() {
        extras.raw_set(i + 1, value.clone())?;
    }
    extras.raw_set("n", args.len())?;
    records.raw_set(serial, extras)
}

/// A line's extra arguments, in order.
fn extras(lua: &Lua, this: &Table, serial: u64) -> mlua::Result<Vec<Value>> {
    let frames: Table = lua.named_registry_value(REG_EXTRAS)?;
    let Value::Table(records) = frames.raw_get::<Value>(this)? else {
        return Ok(Vec::new());
    };
    let Value::Table(extras) = records.raw_get::<Value>(serial)? else {
        return Ok(Vec::new());
    };
    let n: usize = extras.raw_get::<Option<usize>>("n")?.unwrap_or(0);
    (1..=n).map(|i| extras.raw_get::<Value>(i)).collect()
}

/// `ObjectDisplayName`: the frame's name, else "<unnamed>".
pub(super) fn display_name(this: &Table) -> mlua::Result<String> {
    let name = match this.get::<Option<mlua::Function>>("GetName")? {
        Some(get) => get.call::<Option<String>>(this)?,
        None => None,
    };
    Ok(name.unwrap_or_else(|| "<unnamed>".to_owned()))
}

/// A message's `GetMessageInfo` values: its text, r, g and b, then its extra arguments.
fn info(lua: &Lua, this: &Table, line: &MessageLine) -> mlua::Result<MultiValue> {
    let text = match line.no_text {
        true => Value::Nil,
        false => Value::String(lua.create_string(&line.text)?),
    };
    let color = line.color.map(|c| Value::Number(f64::from(c) / 255.0));
    let values = std::iter::once(text).chain(color);
    Ok(values.chain(extras(lua, this, line.serial)?).collect())
}

/// What a callback can change under a walk of the messages: the line limit and which lines there
/// are.
fn ring(lua: &Lua, this: &Table) -> mlua::Result<(usize, Vec<u64>)> {
    let h = frame_handle_of(lua, this)?;
    let model = lua.app_data_ref::<Model>().expect("model");
    match model.arena.frame(h).map(|f| &f.kind_state) {
        Some(KindState::ScrollingMessage(smf)) => {
            Ok((smf.max_lines, smf.lines.iter().map(|l| l.serial).collect()))
        }
        _ => Err(mlua::Error::runtime(crate::script::object::ERR_WRONG_TYPE)),
    }
}

/// `callback` with a message's values, under the error handler; `None` for one that raised.
fn asked<R: mlua::FromLuaMulti>(lua: &Lua, callback: &Function, values: MultiValue) -> Option<R> {
    let answer = match &crate::script::stdlib::error_function(lua) {
        Some(handler) => callback.call_under::<R>(handler, values),
        None => callback.call::<R>(values),
    };
    answer
        .inspect_err(|e| {
            let mut model = lua.app_data_mut::<Model>().expect("model");
            model.record_lua_error(e);
        })
        .ok()
}

fn truthy(v: &Value) -> bool {
    !matches!(v, Value::Nil | Value::Boolean(false))
}

/// The colour and the id `AddMessage` gives a record for the values after its text (`0x792900`):
/// with r, g and b all numbers those and the value after them, else the frame font's colour and r.
fn color_and_id(
    lua: &Lua,
    h: crate::widget::FrameHandle,
    after_text: &[Value],
) -> (crate::color::Rgba8, u32) {
    let number = |i: usize| after_text.get(i).and_then(|v| is_number(lua, v));
    let id = |i: usize| number(i).map_or(0, |n| crate::script::binding_abi::ftol(n) as u32);
    let (Some(r), Some(g), Some(b)) = (number(0), number(1), number(2)) else {
        let model = lua.app_data_ref::<Model>().expect("model");
        return (UiScript::message_frame_color(&model, h), id(0));
    };
    let [r, g, b] = [r, g, b].map(|channel| color_byte(channel as f32));
    (crate::color::Rgba8::rgba(r, g, b, 255), id(3))
}

/// The newest line's serial, 0 for none.
fn newest(lua: &Lua, this: &Table) -> mlua::Result<u64> {
    Ok(lines(lua, this)?.last().map_or(0, |l| l.serial))
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_named_registry_value(REG_EXTRAS, lua.create_table()?)?;
    lua.set_named_registry_value(REG_REFRESHED, lua.create_table()?)?;
    lua.globals()
        .set("SCROLLING_MESSAGE_FRAME_INSERT_MODE_TOP", INSERT_MODE_TOP)?;
    lua.globals().set(
        "SCROLLING_MESSAGE_FRAME_INSERT_MODE_BOTTOM",
        INSERT_MODE_BOTTOM,
    )?;
    let methods: Table =
        lua.named_registry_value(crate::script::messageframe::REG_SCROLLINGMESSAGEFRAME_METHODS)?;
    // The stock method, then the arguments after the colour kept with the message it stored.
    let stock: mlua::Function = methods.get("AddMessage")?;
    methods.set(
        "AddMessage",
        lua.create_function(move |lua, args: MultiValue| {
            let args: Vec<Value> = args.into_iter().collect();
            let Some(Value::Table(this)) = args.first().cloned() else {
                return stock.call::<()>(MultiValue::from_vec(args));
            };
            let before = newest(lua, &this)?;
            stock.call::<()>(MultiValue::from_vec(args.clone()))?;
            let after = newest(lua, &this)?;
            if after != before {
                store_extras(lua, &this, after, args.get(FIRST_EXTRA..).unwrap_or(&[]))?;
            }
            Ok(())
        })?,
    )?;
    methods.set(
        "GetMessageInfo",
        lua.create_function(|lua, (this, index): (Table, Value)| {
            let lines = lines(lua, &this)?;
            let Some(index) = lua.coerce_number(index)? else {
                let name = display_name(&this)?;
                return Err(mlua::Error::runtime(format!(
                    "Usage: {name}:GetMessageInfo(index)"
                )));
            };
            // An index that is no whole number in 1..=count reads nothing.
            if !(index >= 1.0 && index <= lines.len() as f64) || index.fract() != 0.0 {
                return Ok(MultiValue::new());
            }
            info(lua, &this, &lines[index as usize - 1])
        })?,
    )?;
    methods.set(
        "SetInsertMode",
        lua.create_function(|lua, (this, mode): (Table, Value)| {
            let h = frame_handle_of(lua, &this)?;
            lines(lua, &this)?;
            let mode = is_number(lua, &mode).unwrap_or(0.0);
            if mode != INSERT_MODE_TOP as f64 && mode != INSERT_MODE_BOTTOM as f64 {
                let name = display_name(&this)?;
                return Err(mlua::Error::runtime(format!(
                    "Usage: {name}:SetInsertMode(SCROLLING_MESSAGE_FRAME_INSERT_MODE_TOP or \
                     SCROLLING_MESSAGE_FRAME_INSERT_MODE_BOTTOM)"
                )));
            }
            let top = mode == INSERT_MODE_TOP as f64;
            let mut model = lua.app_data_mut::<Model>().expect("model");
            let viewport = UiScript::message_viewport(&model, h);
            if let Some(KindState::ScrollingMessage(smf)) =
                model.arena.frame_mut(h).map(|f| &mut f.kind_state)
            {
                if smf.insert_top != top {
                    smf.insert_top = top;
                    smf.relayout(viewport);
                }
            }
            Ok(())
        })?,
    )?;
    methods.set(
        "GetInsertMode",
        lua.create_function(|lua, this: Table| {
            let h = frame_handle_of(lua, &this)?;
            lines(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(match model.arena.frame(h).map(|f| &f.kind_state) {
                Some(KindState::ScrollingMessage(smf)) if smf.insert_top => INSERT_MODE_TOP,
                _ => INSERT_MODE_BOTTOM,
            })
        })?,
    )?;
    methods.set(
        "AddOnDisplayRefreshedCallback",
        lua.create_function(|lua, (this, callback): (Table, Value)| {
            lines(lua, &this)?;
            let Value::Function(callback) = callback else {
                let name = display_name(&this)?;
                return Err(mlua::Error::runtime(format!(
                    "Usage: {name}:AddOnDisplayRefreshedCallback(callback)"
                )));
            };
            let frames: Table = lua.named_registry_value(REG_REFRESHED)?;
            let list = match frames.raw_get::<Value>(&this)? {
                Value::Table(list) => list,
                _ => {
                    let list = lua.create_table()?;
                    frames.raw_set(&this, &list)?;
                    list
                }
            };
            list.raw_set(list.raw_len() + 1, callback)
        })?,
    )?;
    methods.set(
        "RemoveMessagesByPredicate",
        lua.create_function(|lua, (this, predicate): (Table, Value)| {
            let h = frame_handle_of(lua, &this)?;
            let all = lines(lua, &this)?;
            let Value::Function(predicate) = predicate else {
                let name = display_name(&this)?;
                return Err(mlua::Error::runtime(format!(
                    "Usage: {name}:RemoveMessagesByPredicate(predicate)"
                )));
            };
            let walked = ring(lua, &this)?;
            let mut remove = Vec::with_capacity(all.len());
            for line in &all {
                let answer = asked::<Value>(lua, &predicate, info(lua, &this, line)?);
                remove.push(answer.is_some_and(|v| truthy(&v)));
                if ring(lua, &this)? != walked {
                    return Ok(());
                }
            }
            let changed = {
                let mut model = lua.app_data_mut::<Model>().expect("model");
                let viewport = UiScript::message_viewport(&model, h);
                match model.arena.frame_mut(h).map(|f| &mut f.kind_state) {
                    Some(KindState::ScrollingMessage(smf)) => smf.remove_lines(&remove, viewport),
                    _ => false,
                }
            };
            if changed {
                // The extra arguments of the lines that left go with them.
                store_extras(lua, &this, 0, &[])?;
                fire_scroll_changes(lua, h);
            }
            Ok(())
        })?,
    )?;
    methods.set(
        "TransformMessages",
        lua.create_function(|lua, (this, predicate, transform): (Table, Value, Value)| {
            let h = frame_handle_of(lua, &this)?;
            let all = lines(lua, &this)?;
            let (Value::Function(predicate), Value::Function(transform)) = (predicate, transform)
            else {
                let name = display_name(&this)?;
                return Err(mlua::Error::runtime(format!(
                    "Usage: {name}:TransformMessages(predicate, transformFunction)"
                )));
            };
            let walked = ring(lua, &this)?;
            let mut changed = false;
            for line in &all {
                let selected = asked::<Value>(lua, &predicate, info(lua, &this, line)?);
                if ring(lua, &this)? != walked {
                    break;
                }
                if !selected.is_some_and(|v| truthy(&v)) {
                    continue;
                }
                let made = asked::<MultiValue>(lua, &transform, info(lua, &this, line)?);
                if ring(lua, &this)? != walked {
                    break;
                }
                let Some(made) = made else { continue };
                let made: Vec<Value> = made.into_iter().collect();
                let text = made
                    .first()
                    .and_then(|v| crate::script::binding_abi::optional_string(lua, v));
                let (color, id) = color_and_id(lua, h, made.get(1..).unwrap_or(&[]));
                let mut model = lua.app_data_mut::<Model>().expect("model");
                if let Some(KindState::ScrollingMessage(smf)) =
                    model.arena.frame_mut(h).map(|f| &mut f.kind_state)
                {
                    smf.rewrite(line.serial, text, color, id);
                }
                drop(model);
                store_extras(lua, &this, line.serial, made.get(4..).unwrap_or(&[]))?;
                changed = true;
            }
            if changed {
                let mut model = lua.app_data_mut::<Model>().expect("model");
                let viewport = UiScript::message_viewport(&model, h);
                if let Some(KindState::ScrollingMessage(smf)) =
                    model.arena.frame_mut(h).map(|f| &mut f.kind_state)
                {
                    smf.relayout(viewport);
                }
            }
            Ok(())
        })?,
    )?;
    // A frame at its line limit drops the message: it is older than every one kept.
    methods.set(
        "BackFillMessage",
        lua.create_function(|lua, args: MultiValue| {
            let args: Vec<Value> = args.into_iter().collect();
            let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Nil);
            let Value::Table(this) = arg(0) else {
                return Err(mlua::Error::runtime(crate::script::object::ERR_WRONG_TYPE));
            };
            let h = frame_handle_of(lua, &this)?;
            lines(lua, &this)?;
            let Some(text) = message_text(lua, &arg(1)) else {
                return Ok(());
            };
            let (color, id) = color_and_id(lua, h, args.get(2..).unwrap_or(&[]));
            let stored = {
                let mut model = lua.app_data_mut::<Model>().expect("model");
                let viewport = UiScript::message_viewport(&model, h);
                let Some(KindState::ScrollingMessage(smf)) =
                    model.arena.frame_mut(h).map(|f| &mut f.kind_state)
                else {
                    return Err(mlua::Error::runtime(crate::script::object::ERR_WRONG_TYPE));
                };
                smf.back_fill(text, color, id, viewport)
                    .then(|| smf.lines.front().map(|l| l.serial))
                    .flatten()
            };
            if let Some(serial) = stored {
                store_extras(lua, &this, serial, args.get(FIRST_EXTRA..).unwrap_or(&[]))?;
            }
            fire_scroll_changes(lua, h);
            Ok(())
        })?,
    )
}

/// AddMessage's colour byte (`0x792a1b`-`0x792acc`): the value clamped to 0..1, NaN to 1, then
/// `trunc(v * 255 + 0.5)`.
fn color_byte(v: f32) -> u8 {
    let v = if v < 0.0 {
        0.0
    } else if v < 1.0 {
        v
    } else {
        1.0
    };
    (v * 255.0 + 0.5) as u8
}
