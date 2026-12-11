//! A ClassicAPI ScrollingMessageFrame's history: `AddMessage` keeps the arguments after the colour
//! with the message, `GetMessageInfo(index)` reads a message back, the oldest first, with them,
//! and `BackFillMessage` adds a message as the oldest (pfUI restores its chat history with it).
//!
//! Follows ClassicAPI's `scrollingmessageframe/MessageInfo.cpp`.

use crate::script::messageframe::{channel, fire_scroll_changes, is_number, message_text};
use crate::script::object::frame_handle_of;
use crate::script::{Model, UiScript};
use crate::widget::{KindState, MessageLine};
use mlua::{Lua, MultiValue, Table, Value};

/// Frame table → { line serial → extra-argument table with its `n` }.
const REG_EXTRAS: &str = "benilla.pfui.message_extras";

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
        return Ok(());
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
fn display_name(this: &Table) -> mlua::Result<String> {
    let name = match this.get::<Option<mlua::Function>>("GetName")? {
        Some(get) => get.call::<Option<String>>(this)?,
        None => None,
    };
    Ok(name.unwrap_or_else(|| "<unnamed>".to_owned()))
}

/// The newest line's serial, 0 for none.
fn newest(lua: &Lua, this: &Table) -> mlua::Result<u64> {
    Ok(lines(lua, this)?.last().map_or(0, |l| l.serial))
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_named_registry_value(REG_EXTRAS, lua.create_table()?)?;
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
            let line = &lines[index as usize - 1];
            let [r, g, b] = line.color.map(|c| Value::Number(f64::from(c) / 255.0));
            let mut values = vec![Value::String(lua.create_string(&line.text)?), r, g, b];
            values.extend(extras(lua, &this, line.serial)?);
            Ok(MultiValue::from_vec(values))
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
            let (r, g, b) = (arg(2), arg(3), arg(4));
            let color = if [&r, &g, &b]
                .into_iter()
                .all(|v| is_number(lua, v).is_some())
            {
                crate::color::Rgba8::rgba(
                    color_byte(channel(lua, &r)),
                    color_byte(channel(lua, &g)),
                    color_byte(channel(lua, &b)),
                    255,
                )
            } else {
                let model = lua.app_data_ref::<Model>().expect("model");
                UiScript::message_frame_color(&model, h)
            };
            let stored = {
                let mut model = lua.app_data_mut::<Model>().expect("model");
                let viewport = UiScript::message_viewport(&model, h);
                let Some(KindState::ScrollingMessage(smf)) =
                    model.arena.frame_mut(h).map(|f| &mut f.kind_state)
                else {
                    return Err(mlua::Error::runtime(crate::script::object::ERR_WRONG_TYPE));
                };
                smf.back_fill(text, color, viewport)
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
