//! The four-element totem bar: the player's totem summons the host saw cast, the creature each
//! one found, and the totem tools carried.
//!
//! Follows ClassicAPI's `totem/Tracker.cpp`.

use crate::script::{ScriptCall, ScriptValue, SelectionRequest};
use mlua::{Lua, MultiValue, Table, Value};

#[derive(Clone, PartialEq)]
pub struct Totem {
    pub spell_id: u32,
    pub guid: Option<u64>,
    /// The totem creature's name, `None` until the creature is seen and its record cached.
    pub name: Option<String>,
    pub icon: Option<String>,
    pub start: f64,
    pub duration: f64,
}
#[derive(Default)]
struct State {
    active: [Option<Totem>; 4],
    tools: [bool; 4],
}

pub fn set(lua: &Lua, active: [Option<Totem>; 4], tools: [u32; 4]) {
    let tools = std::array::from_fn(|slot| {
        lua.app_data_ref::<super::items::Extras>()
            .is_some_and(|extras| {
                tools[slot] != 0
                    && extras.instances.iter().any(|((bag, _), item)| {
                        (*bag == -100 || (0..=4).contains(bag))
                            && item.item_id == tools[slot]
                            && item.count > 0
                    })
            })
    });
    let changed = {
        let Some(mut state) = lua.app_data_mut::<State>() else {
            return;
        };
        let changed: Vec<_> = (0..4)
            .filter(|&slot| state.active[slot] != active[slot] || state.tools[slot] != tools[slot])
            .collect();
        state.active = active;
        state.tools = tools;
        changed
    };
    for slot in changed {
        crate::script::pfui_host::fire_pfui_event(
            lua,
            "PLAYER_TOTEM_UPDATE",
            vec![ScriptValue::Int(slot as i64 + 1)],
        );
    }
}

/// The unit of `totem<slot>` (1 to 4), ClassicAPI's extension token over the totem bar's GUIDs.
pub(crate) fn guid(lua: &Lua, slot: usize) -> Option<u64> {
    let state = lua.app_data_ref::<State>()?;
    state.active.get(slot.checked_sub(1)?)?.as_ref()?.guid
}

/// The 0-based slot of argument `slot` as the DLL's `CheckSlot` reads it: `usage` when it is no
/// number, a range error outside 1 to 4.
fn check_slot(lua: &Lua, slot: Value, usage: &str) -> mlua::Result<usize> {
    let Some(slot) = lua.coerce_number(slot)? else {
        return Err(mlua::Error::runtime(usage));
    };
    let index = slot as i64 - 1;
    if !(0..4).contains(&index) {
        return Err(mlua::Error::runtime(
            "Totem slot must be in range of 1 to 4",
        ));
    }
    Ok(index as usize)
}

/// The duration engine's `totem_span(slot)`: the active totem's start and duration in unrounded
/// seconds, for `GetTotemDuration` (the DLL's `Script_GetTotemDuration` reads the slot's
/// milliseconds, never `GetTotemInfo`'s whole seconds); nothing for an empty slot.
pub(crate) fn span(lua: &Lua, slot: usize) -> Option<(f64, f64)> {
    let state = lua.app_data_ref::<State>()?;
    let totem = state.active.get(slot.checked_sub(1)?)?.as_ref()?;
    Some((totem.start, totem.duration))
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(State::default());
    // `GetTotemTimeLeft(slot)` (`Script_GetTotemTimeLeft`): the active totem's whole seconds left,
    // 0 for an empty slot.
    lua.globals().set(
        "GetTotemTimeLeft",
        lua.create_function(|lua, slot: Value| {
            let slot = check_slot(lua, slot, "Usage: GetTotemTimeLeft(slot)")?;
            let now = crate::script::clock::now(lua);
            let state = lua.app_data_ref::<State>().expect("totem state");
            Ok(state.active[slot]
                .as_ref()
                .map_or(0.0, |t| (t.start + t.duration - now).max(0.0).floor()))
        })?,
    )?;
    // `GetTotemInfo(slot)` (`Script_GetTotemInfo`): with a totem down `true`, the creature's name
    // (nil until seen), start and duration in whole seconds, the icon, 1 and the summon spell;
    // with none whether the slot's totem tool is carried, then `"", 0, 0, "", 1, 0`.
    lua.globals().set(
        "GetTotemInfo",
        lua.create_function(|lua, slot: Value| {
            let slot = check_slot(lua, slot, "Usage: GetTotemInfo(slot)")?;
            let state = lua.app_data_ref::<State>().expect("totem state");
            let string = |text: Option<&str>| -> mlua::Result<Value> {
                text.map_or(Ok(Value::Nil), |text| {
                    lua.create_string(text).map(Value::String)
                })
            };
            Ok(MultiValue::from_vec(match &state.active[slot] {
                Some(totem) => vec![
                    Value::Boolean(true),
                    string(totem.name.as_deref())?,
                    Value::Number(totem.start.floor()),
                    Value::Number(totem.duration.floor()),
                    string(totem.icon.as_deref())?,
                    Value::Number(1.0),
                    Value::Number(f64::from(totem.spell_id)),
                ],
                None => vec![
                    Value::Boolean(state.tools[slot]),
                    string(Some(""))?,
                    Value::Number(0.0),
                    Value::Number(0.0),
                    string(Some(""))?,
                    Value::Number(1.0),
                    Value::Number(0.0),
                ],
            }))
        })?,
    )?;
    // `TargetTotem(slot)` (`Script_TargetTotem`): targets the slot's creature; nothing until it is
    // seen.
    lua.globals().set(
        "TargetTotem",
        lua.create_function(|lua, slot: Value| {
            let slot = check_slot(lua, slot, "Usage: TargetTotem(slot)")?;
            let guid = lua
                .app_data_ref::<State>()
                .and_then(|state| state.active[slot].as_ref()?.guid);
            if let Some(guid) = guid {
                // The gate's tag 2, which the selection's bind asks while the cursor is up.
                let may_cast =
                    crate::script::protected::gate(lua, crate::script::protected::Tag::CAST);
                crate::script::calls::submit(
                    lua,
                    ScriptCall::Select {
                        request: SelectionRequest::PfuiGuid(guid),
                        may_cast,
                    },
                )?;
            }
            Ok(())
        })?,
    )?;
    // `GameTooltip:SetTotem(slot)` (`Script_GameTooltipSetTotem`): for a totem down, the tooltip
    // cleared, the creature's name in NORMAL_FONT_COLOR, the time left in white
    // (`SPELL_TIME_REMAINING_SEC` floored under a minute, `SPELL_TIME_REMAINING_MIN` rounded up
    // above), then shown; nothing for a slot outside 1 to 4 or empty. A non-table self or a
    // non-number slot raises the usage.
    let methods: Table = lua.named_registry_value(crate::script::tooltip::REG_TOOLTIP_METHODS)?;
    methods.set(
        "SetTotem",
        lua.create_function(|lua, (this, slot): (Value, Value)| {
            let usage = || mlua::Error::runtime("Usage: GameTooltip:SetTotem(slot)");
            let Value::Table(this) = this else {
                return Err(usage());
            };
            let Some(slot) = lua.coerce_number(slot)? else {
                return Err(usage());
            };
            let slot = slot as i64;
            if !(1..=4).contains(&slot) {
                return Ok(());
            }
            let (name, left) = {
                let state = lua.app_data_ref::<State>().expect("totem state");
                let Some(totem) = state.active[slot as usize - 1].as_ref() else {
                    return Ok(());
                };
                let now = crate::script::clock::now(lua);
                let left_ms = ((totem.start + totem.duration - now) * 1000.0).max(0.0) as u64;
                (totem.name.clone().unwrap_or_default(), left_ms)
            };
            let globals = lua.globals();
            let text = |key: &str, fallback: &str| -> String {
                match globals.get::<Value>(key) {
                    Ok(Value::String(s)) => s.to_string_lossy(),
                    _ => fallback.to_string(),
                }
            };
            let line = if left < 60_000 {
                crate::strings::fill(
                    &text("SPELL_TIME_REMAINING_SEC", "%d Sec"),
                    &[crate::strings::Arg::D((left / 1000) as i64)],
                )
            } else {
                crate::strings::fill(
                    &text("SPELL_TIME_REMAINING_MIN", "%d Min"),
                    &[crate::strings::Arg::D(((left - 1) / 60_000 + 1) as i64)],
                )
            };
            // The tooltip's own primitives, as the DLL calls the engine's: the stock methods,
            // never an addon's hook on the frame.
            let methods: Table =
                lua.named_registry_value(crate::script::tooltip::REG_TOOLTIP_METHODS)?;
            let call = |name: &str, args: MultiValue| -> mlua::Result<()> {
                let f: mlua::Function = methods.get(name)?;
                f.call::<()>(args)
            };
            let color = |name: &str| -> (f64, f64, f64) {
                globals
                    .get::<Option<Table>>(name)
                    .ok()
                    .flatten()
                    .map_or((1.0, 1.0, 1.0), |c| {
                        (
                            c.get("r").unwrap_or(1.0),
                            c.get("g").unwrap_or(1.0),
                            c.get("b").unwrap_or(1.0),
                        )
                    })
            };
            call(
                "ClearLines",
                MultiValue::from_vec(vec![Value::Table(this.clone())]),
            )?;
            for (text, (r, g, b)) in [
                (name, color("NORMAL_FONT_COLOR")),
                (line, color("HIGHLIGHT_FONT_COLOR")),
            ] {
                call(
                    "AddLine",
                    MultiValue::from_vec(vec![
                        Value::Table(this.clone()),
                        Value::String(lua.create_string(&text)?),
                        Value::Number(r),
                        Value::Number(g),
                        Value::Number(b),
                    ]),
                )?;
            }
            let show: mlua::Function = this.get("Show")?;
            show.call::<()>(this)
        })?,
    )?;
    Ok(())
}
