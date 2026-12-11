//! `C_Macro.CreateMacro` and `C_Macro.EditMacro` through the stock verbs, which already take an
//! icon by file name ([`super::icon_by_name`]), so the table, caps, ids and events stay theirs.
//! The modern signatures differ in their arguments (`CreateMacro(name, icon, body, perCharacter)`
//! has no `local` flag, `EditMacro` also names its macro by name and keeps its local flag), in the
//! icon, which is a texture string only (any other value is none, or unchanged on an edit), and
//! in their failures, which answer nil: an empty name, a full table, a macro that is not there.
//!
//! Follows ClassicAPI's `macro/Edit.cpp`.

use mlua::{Function, Lua, MultiValue, Value};

/// The icon to store: a string's bare file name, which the stock verbs put under
/// `Interface\Icons\`; any other value is none (nil).
// Deviation: a number is no icon, as the DLL's header documents; its code reads the icon with
// `lua_isstring`, so it would store a number's text as the file name.
fn icon(lua: &Lua, value: Value) -> mlua::Result<Value> {
    let texture = match &value {
        Value::String(texture) => texture.to_string_lossy(),
        _ => return Ok(Value::Nil),
    };
    let base = texture.rsplit(['\\', '/']).next().unwrap_or_default();
    Ok(Value::String(lua.create_string(base)?))
}

fn is_string(value: &Value) -> bool {
    matches!(
        value,
        Value::String(_) | Value::Integer(_) | Value::Number(_)
    )
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    let create: Function = g.get("CreateMacro")?;
    let edit: Function = g.get("EditMacro")?;
    let index_by_name: Function = g.get("GetMacroIndexByName")?;
    let info: Function = g.get("GetMacroInfo")?;
    let namespace = lua.create_table()?;
    namespace.set(
        "CreateMacro",
        lua.create_function(move |lua, args: MultiValue| {
            let mut a: Vec<Value> = args.into_iter().collect();
            a.resize(4, Value::Nil);
            if !is_string(&a[0]) {
                return Err(mlua::Error::runtime(
                    "Usage: C_Macro.CreateMacro(name, iconTexture, body, isCharacterMacro)",
                ));
            }
            let per_character = a.pop().unwrap_or(Value::Nil);
            // Deviation: a create with no icon string stores no icon in the DLL; the stock verb
            // needs one, so the layer gives the question mark.
            a[1] = match icon(lua, std::mem::replace(&mut a[1], Value::Nil))? {
                Value::Nil => Value::String(lua.create_string("INV_Misc_QuestionMark")?),
                given => given,
            };
            a.push(Value::Nil);
            a.push(per_character);
            // The stock verb raises on an empty name and a full table; the modern one answers nil.
            Ok(create
                .call::<Value>(MultiValue::from_vec(a))
                .unwrap_or(Value::Nil))
        })?,
    )?;
    namespace.set(
        "EditMacro",
        lua.create_function(move |lua, args: MultiValue| {
            let mut a: Vec<Value> = args.into_iter().collect();
            a.resize(4, Value::Nil);
            a[0] = match &a[0] {
                Value::Integer(_) | Value::Number(_) => a[0].clone(),
                Value::String(s) => match lua.coerce_number(a[0].clone())? {
                    Some(n) => Value::Number(n),
                    None => index_by_name.call(Value::String(s.clone()))?,
                },
                _ => {
                    return Err(mlua::Error::runtime(
                        "Usage: C_Macro.EditMacro(index, name, iconTexture, body)",
                    ))
                }
            };
            // A macro that is not there answers nil, where the stock verb answers the first empty
            // slot's index. The edit keeps the macro's own local flag, which the stock verb
            // writes from its fifth argument.
            let (name, _, _, local): (Value, Value, Value, Value) = info.call(a[0].clone())?;
            if name.is_nil() {
                return Ok(Value::Nil);
            }
            a[2] = icon(lua, std::mem::replace(&mut a[2], Value::Nil))?;
            a.push(local);
            // Deviation: the index after the edit's re-sort, as the stock verb answers it; the
            // DLL answers the index it was given (`CLASSICAPI-FINDINGS.md` 14).
            edit.call::<Value>(MultiValue::from_vec(a))
        })?,
    )?;
    g.set("C_Macro", namespace)
}
