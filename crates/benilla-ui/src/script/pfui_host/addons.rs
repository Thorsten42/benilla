//! `C_AddOns`' addon argument and the record its functions read (`benilla-pfui`'s
//! `engine_tail.lua` builds each function on [`ADDON_RECORD`]).
//!
//! Every function resolves its addon argument as 3.80.2's `FUN_140b281f0` does: a number is an
//! index into the addon list, truncated, and one outside it raises `Invalid index %d. AddOn index
//! must be in the range of 1 to %d - <usage>` as a first-argument error; a string is a name,
//! matched without case, and an unknown one is no error; any other value raises the function's
//! usage as a first-argument error. The record holds the fields 1.12's own record keeps.
//!
//! Follows ClassicAPI's `addons/Registry.cpp`, `addons/Info.cpp`.

use crate::script::addon::AddonSecurity;
use crate::script::Model;
use mlua::{Lua, MultiValue, Value};

/// Registry key of `record(addon, usage, functionName)`: the name the argument gives (the
/// string as passed, or an index's registered name) and the record's table, or the name and nil
/// for an unknown name; for an argument it refuses, nil, nil and the error's text, which the Lua
/// caller raises with no position, as the DLL's C function does.
pub const ADDON_RECORD: &str = "benilla.pfui.addon_record";

/// 1.12 Lua's `luaL_argerror` text (`bad argument #%d to `%s' (%s)`), as a C function raises it:
/// `luaL_where` adds no position for a C frame.
fn arg_error(slot: u32, function: &str, message: &str) -> String {
    format!("bad argument #{slot} to `{function}' ({message})")
}

fn refused(lua: &Lua, message: &str) -> mlua::Result<MultiValue> {
    Ok(MultiValue::from_vec(vec![
        Value::Nil,
        Value::Nil,
        Value::String(lua.create_string(message)?),
    ]))
}

/// The row of the `index`th listed addon (1-based) or of the listed addon named `name`.
enum Asked {
    Index(i64),
    Name(String),
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let record = lua.create_function(|lua, (arg, usage, function): (Value, String, String)| {
        let asked = match &arg {
            Value::Integer(i) => Asked::Index(*i),
            // `static_cast<int>`: toward zero; NaN and anything outside int is INT_MIN.
            Value::Number(n) => Asked::Index(if n.is_finite() && n.abs() < 2147483648.0 {
                n.trunc() as i64
            } else {
                i64::from(i32::MIN)
            }),
            Value::String(s) => Asked::Name(s.to_string_lossy()),
            _ => return refused(lua, &arg_error(1, &function, &usage)),
        };
        let model = lua.app_data_ref::<Model>().expect("model");
        let count = model.addon_index.len();
        let (name, slot) = match asked {
            Asked::Index(i) => {
                let Some(slot) = usize::try_from(i)
                    .ok()
                    .filter(|i| (1..=count).contains(i))
                    .map(|i| i - 1)
                else {
                    return refused(
                        lua,
                        &arg_error(
                            1,
                            &function,
                            &format!(
                                "Invalid index {i}. AddOn index must be in the range of 1 \
                                     to {count} - {usage}"
                            ),
                        ),
                    );
                };
                (
                    model.addons[model.addon_index[slot]].name.clone(),
                    Some(slot),
                )
            }
            Asked::Name(name) => {
                let slot = model
                    .addon_index
                    .iter()
                    .position(|&row| model.addons[row].name.eq_ignore_ascii_case(&name));
                (name, slot)
            }
        };
        let Some(slot) = slot else {
            return Ok(MultiValue::from_vec(vec![
                Value::String(lua.create_string(&name)?),
                Value::Nil,
            ]));
        };
        let addon = &model.addons[model.addon_index[slot]];
        let t = lua.create_table()?;
        t.set("index", slot + 1)?;
        t.set("name", addon.name.as_str())?;
        t.set("title", addon.title.as_deref())?;
        t.set("notes", addon.notes.as_deref())?;
        t.set(
            "security",
            match addon.security {
                AddonSecurity::Secure => 0,
                AddonSecurity::Insecure => 1,
                AddonSecurity::Banned => 2,
            },
        )?;
        t.set("securityToken", addon.security.token())?;
        t.set("loadOnDemand", addon.load_on_demand)?;
        t.set("defaultState", addon.default_state)?;
        t.set("interface", addon.interface)?;
        t.set("loaded", addon.loaded)?;
        t.set("enabled", addon.enabled)?;
        t.set(
            "dependencies",
            lua.create_sequence_from(addon.dependencies.clone())?,
        )?;
        t.set(
            "optionalDependencies",
            lua.create_sequence_from(addon.optional_dependencies.clone())?,
        )?;
        Ok(MultiValue::from_vec(vec![
            Value::String(lua.create_string(&name)?),
            Value::Table(t),
        ]))
    })?;
    lua.set_named_registry_value(ADDON_RECORD, record)
}
