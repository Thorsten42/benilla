//! The FrameXML a ClassicAPI client reads beyond 1.12's, in pfUI's VM: `parentKey` and
//! `parentArray`, `mixin`, `<KeyValues>`, a script's `method=`, `function=` and `inherit=`,
//! intrinsic templates (`<EventFrame>`, `CreateFrame("DropdownButton")`), `inherits` lists,
//! `relativeKey`, `useParentLevel` and a texture's `atlas`. The loader calls each hook; in a VM the
//! extension is not installed in, every hook does nothing.

use crate::framexml::Element;
use mlua::{Function, Lua, ObjectLike, Table, Value};

/// The handlers' Lua side: two handlers run in order, for `inherit=` and the intrinsic scripts.
const HELPERS: &str = r#"
local unpack = unpack
local helpers = {}
function helpers.chain(first, second)
  return function(...)
    first(unpack(arg, 1, arg.n))
    return second(unpack(arg, 1, arg.n))
  end
end
return helpers
"#;

const REG_HELPERS: &str = "benilla.pfui.xml_helpers";
/// Each frame's intrinsic handlers until its levels have loaded: `frame -> { {script, func,
/// postcall}, ... }`.
const REG_INTRINSIC: &str = "benilla.pfui.intrinsic_scripts";

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let helpers: Table = lua.load(HELPERS).set_name("@benilla-pfui/xml.lua").eval()?;
    lua.set_named_registry_value(REG_HELPERS, helpers)?;
    let pending = lua.create_table()?;
    let weak = lua.create_table()?;
    weak.set("__mode", "k")?;
    pending.set_metatable(Some(weak))?;
    lua.set_named_registry_value(REG_INTRINSIC, pending)?;
    let util = lua.create_table()?;
    util.set(
        "GetTemplateInfo",
        lua.create_function(|lua, name: Value| {
            let name = match name {
                Value::String(_) | Value::Integer(_) | Value::Number(_) => {
                    lua.coerce_string(name)?
                }
                _ => None,
            };
            let Some(name) = name else {
                return Err(mlua::Error::runtime(
                    "Usage: C_XMLUtil.GetTemplateInfo(\"name\")",
                ));
            };
            template_info(lua, &name.to_string_lossy())
        })?,
    )?;
    lua.globals().set("C_XMLUtil", util)
}

/// `C_XMLUtil.GetTemplateInfo`: a template's tag, its own `<Size>`, its own `<KeyValues>` as
/// written and its `inherits`, or `nil` for a name the registry lacks.
fn template_info(lua: &Lua, name: &str) -> mlua::Result<Value> {
    let el = {
        let model = lua.app_data_ref::<crate::script::Model>().expect("model");
        let templates = model.framexml_templates.borrow();
        match templates.get(name) {
            Some(el) => el.clone(),
            None => return Ok(Value::Nil),
        }
    };
    let info = lua.create_table()?;
    info.set("type", el.tag.as_str())?;
    let size = el
        .children
        .iter()
        .find(|c| c.tag.eq_ignore_ascii_case("Size"));
    // `ReadSize`: the first child, when it is an `AbsDimension` or `RelDimension`, overrides the
    // `<Size>` attribute it gives a non-empty value; the raw number as `strtod` reads it.
    let axis = |key: &str| -> f64 {
        let Some(size) = size else { return 0.0 };
        let dimension = size.children.first().filter(|d| {
            d.tag.eq_ignore_ascii_case("AbsDimension") || d.tag.eq_ignore_ascii_case("RelDimension")
        });
        dimension
            .and_then(|d| d.attr(key))
            .filter(|v| !v.is_empty())
            .or_else(|| size.attr(key).filter(|v| !v.is_empty()))
            .map_or(0.0, strtod)
    };
    info.set("width", axis("x"))?;
    info.set("height", axis("y"))?;
    let key_values = lua.create_table()?;
    for list in el
        .children
        .iter()
        .filter(|c| c.tag.eq_ignore_ascii_case("KeyValues"))
    {
        // `KeyValues::PushInfo`: `<KeyValue>` entries with a key, the rest skipped.
        for entry in list
            .children
            .iter()
            .filter(|e| e.tag.eq_ignore_ascii_case("KeyValue") && e.attr("key").is_some())
        {
            let row = lua.create_table()?;
            row.set("key", entry.attr("key").unwrap_or(""))?;
            row.set("keyType", entry.attr("keyType").unwrap_or("string"))?;
            row.set("type", entry.attr("type").unwrap_or("string"))?;
            row.set("value", entry.attr("value").unwrap_or(""))?;
            key_values.raw_set(key_values.raw_len() + 1, row)?;
        }
    }
    info.set("keyValues", key_values)?;
    if let Some(inherits) = el.attr("inherits").filter(|i| !i.is_empty()) {
        info.set("inherits", inherits)?;
    }
    Ok(Value::Table(info))
}

/// C's `strtod`: the longest leading decimal number, 0 for none.
fn strtod(text: &str) -> f64 {
    let text = text.trim_start();
    let bytes = text.as_bytes();
    let mut end = 0;
    let mut best = 0.0;
    while end < bytes.len() {
        end += 1;
        if !text.is_char_boundary(end) {
            break;
        }
        if let Ok(value) = text[..end].parse::<f64>() {
            best = value;
        } else if !matches!(
            bytes[end - 1],
            b'+' | b'-' | b'.' | b'e' | b'E' | b'0'..=b'9'
        ) {
            break;
        }
    }
    best
}

pub(crate) fn active(lua: &Lua) -> bool {
    super::installed(lua).unwrap_or(false)
}

fn helper(lua: &Lua, name: &str) -> mlua::Result<Function> {
    lua.named_registry_value::<Table>(REG_HELPERS)?.get(name)
}

fn names(list: &str) -> impl Iterator<Item = &str> {
    list.split(',').map(str::trim).filter(|n| !n.is_empty())
}

/// An intrinsic template's base type and name, for a tag or `CreateFrame` type 1.12 lacks:
/// `<Frame name="EventFrame" intrinsic="true">` makes `EventFrame` a Frame.
pub(crate) fn intrinsic(lua: &Lua, kind: &str) -> Option<(String, String)> {
    if !active(lua) {
        return None;
    }
    let model = lua.app_data_ref::<crate::script::Model>().expect("model");
    let templates = model.framexml_templates.borrow();
    let el = templates.get(kind)?;
    el.attr_is_true("intrinsic")
        .then(|| (el.tag.clone(), el.name().unwrap_or(kind).to_string()))
}

/// Whether every name of a template list is registered, for `CreateFrame`'s check.
pub(crate) fn all_templates_known(lua: &Lua, list: &str) -> bool {
    let model = lua.app_data_ref::<crate::script::Model>().expect("model");
    let templates = model.framexml_templates.borrow();
    names(list).all(|name| templates.contains(name))
}

/// `mixin` of each level, the template's first (`xml/Mixin.cpp`): each named global table's
/// fields copied onto the object, before anything of the load reads them; a name that is no
/// global table is skipped with a load warning.
pub(crate) fn apply_mixins<'a>(
    lua: &Lua,
    levels: impl IntoIterator<Item = &'a Element>,
    object: &Table,
) -> mlua::Result<()> {
    if !active(lua) {
        return Ok(());
    }
    let owner = || {
        object
            .call_method::<Option<String>>("GetName", ())
            .ok()
            .flatten()
            .unwrap_or_else(|| "<unnamed>".into())
    };
    for level in levels {
        let Some(list) = level.attr("mixin") else {
            continue;
        };
        for name in names(list) {
            match lua.globals().get::<Value>(name)? {
                Value::Table(mixin) => {
                    for pair in mixin.pairs::<Value, Value>() {
                        let (key, value) = pair?;
                        object.set(key, value)?;
                    }
                }
                _ => warn(lua, format!("{}: Couldn't find mixin {name}", owner())),
            }
        }
    }
    Ok(())
}

/// A `<KeyValue>` type, the later clients' `KEYVALUETYPE`; a missing one is `string`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Nil,
    Boolean,
    Number,
    String,
    Global,
}

fn kind_of(name: Option<&str>) -> Option<Kind> {
    let Some(name) = name else {
        return Some(Kind::String);
    };
    [
        ("string", Kind::String),
        ("nil", Kind::Nil),
        ("boolean", Kind::Boolean),
        ("number", Kind::Number),
        ("global", Kind::Global),
    ]
    .into_iter()
    .find(|(n, _)| name.eq_ignore_ascii_case(n))
    .map(|(_, kind)| kind)
}

/// A `<KeyValue>` text as its kind reads it: booleans through the client's string-to-bool
/// (`0x6f1b30`), numbers through `SStrToFloat`, a global as `_G` walked a dotted field at a time
/// (a step that is no table gives nil).
fn key_value(lua: &Lua, kind: Kind, text: &str) -> mlua::Result<Value> {
    Ok(match kind {
        Kind::Nil => Value::Nil,
        Kind::Boolean => Value::Boolean(crate::strings::string_to_bool(text)),
        Kind::Number => Value::Number(crate::script::binding_abi::s_str_to_float(text)),
        Kind::String => Value::String(lua.create_string(text)?),
        Kind::Global => {
            let mut at = Value::Table(lua.globals());
            for part in text.split('.') {
                let Value::Table(table) = at else {
                    return Ok(Value::Nil);
                };
                at = table.get(part)?;
            }
            at
        }
    })
}

/// One `<KeyValues>` element (`xml/KeyValues.cpp`'s `ApplyBlock`): each `<KeyValue key value
/// type keyType>` as `object[key] = value`. An entry with another tag, no key, an unknown type,
/// no value (but for type `nil`) or a key that reads nil is skipped with a warning.
pub(crate) fn apply_key_values(
    lua: &Lua,
    key_values: &Element,
    object: &Table,
) -> mlua::Result<()> {
    let owner = || {
        object
            .call_method::<Option<String>>("GetName", ())
            .ok()
            .flatten()
            .unwrap_or_else(|| "<unnamed>".into())
    };
    for entry in &key_values.children {
        if !entry.tag.eq_ignore_ascii_case("KeyValue") {
            warn(
                lua,
                format!("{}: Unknown KeyValues element {}", owner(), entry.tag),
            );
            continue;
        }
        let Some(key) = entry.attr("key") else {
            warn(lua, format!("{}: KeyValue element missing key", owner()));
            continue;
        };
        let key_type = entry.attr("keyType");
        let value_type = entry.attr("type");
        let (Some(key_kind), Some(kind)) = (kind_of(key_type), kind_of(value_type)) else {
            let bad = if kind_of(key_type).is_none() {
                key_type
            } else {
                value_type
            };
            warn(
                lua,
                format!(
                    "{}: KeyValue {key} has unknown type {}",
                    owner(),
                    bad.unwrap_or("")
                ),
            );
            continue;
        };
        let value = entry.attr("value");
        if value.is_none() && kind != Kind::Nil {
            warn(lua, format!("{}: KeyValue {key} missing value", owner()));
            continue;
        }
        let key_value_read = key_value(lua, key_kind, key)?;
        if key_value_read.is_nil() {
            warn(lua, format!("{}: KeyValue {key} has a nil key", owner()));
            continue;
        }
        let value = key_value(lua, kind, value.unwrap_or(""))?;
        object.set(key_value_read, value)?;
    }
    Ok(())
}

/// The last level's value of `attr`, the object's own node first.
fn own_attr<'a>(levels: &[&'a Element], attr: &str) -> Option<&'a str> {
    levels.iter().rev().find_map(|level| level.attr(attr))
}

/// A frame just made under `parent`: its `parentKey` and `parentArray` on the parent, and
/// `useParentLevel`, before its contents and its `OnLoad`.
pub(crate) fn frame_created(
    lua: &Lua,
    levels: &[&Element],
    frame: &Table,
    parent: Option<&Table>,
) -> mlua::Result<()> {
    if !active(lua) {
        return Ok(());
    }
    let Some(parent) = parent else {
        return Ok(());
    };
    link_to_parent(lua, levels, frame, parent)?;
    if own_attr(levels, "useParentLevel").is_some_and(|v| v.eq_ignore_ascii_case("true")) {
        let level: Value = parent.call_method("GetFrameLevel", ())?;
        frame.call_method::<()>("SetFrameLevel", level)?;
    }
    Ok(())
}

/// A texture or font string just loaded in `frame`: its `parentKey` and `parentArray`, then a
/// texture's `atlas`, after the rest of the element.
pub(crate) fn region_created(
    lua: &Lua,
    levels: &[&Element],
    region: &Table,
    frame: &Table,
) -> mlua::Result<()> {
    if !active(lua) {
        return Ok(());
    }
    link_to_parent(lua, levels, region, frame)?;
    if let Some(atlas) = own_attr(levels, "atlas").filter(|a| !a.is_empty()) {
        let size = own_attr(levels, "useAtlasSize").is_some_and(|v| v.eq_ignore_ascii_case("true"));
        if region.get::<Value>("SetAtlas")?.is_function() {
            region.call_method::<()>("SetAtlas", (atlas, size))?;
        }
    }
    Ok(())
}

fn link_to_parent(
    lua: &Lua,
    levels: &[&Element],
    object: &Table,
    parent: &Table,
) -> mlua::Result<()> {
    if let Some(key) = own_attr(levels, "parentKey").filter(|k| !k.is_empty()) {
        parent.set(key, object.clone())?;
    }
    if let Some(key) = own_attr(levels, "parentArray").filter(|k| !k.is_empty()) {
        let list = match parent.get::<Value>(key)? {
            Value::Table(list) => list,
            _ => {
                let list = lua.create_table()?;
                parent.set(key, list.clone())?;
                list
            }
        };
        list.raw_set(list.raw_len() + 1, object.clone())?;
    }
    Ok(())
}

/// A script element's handler from `function=` (a global) or else `method=` (the object's
/// field), bound once at load as `xml/ParentKey.cpp`'s `BindScriptFunctions` binds it: a name
/// that is no function then binds nothing, and the element's body handler stays. `None` for no
/// such attribute or no function.
pub(crate) fn attr_handler(lua: &Lua, handler: &Element, object: &Table) -> Option<Function> {
    if !active(lua) {
        return None;
    }
    let found = if let Some(name) = handler.attr("function").filter(|n| !n.is_empty()) {
        lua.globals().get::<Value>(name)
    } else {
        let name = handler.attr("method").filter(|n| !n.is_empty())?;
        object.get::<Value>(name)
    };
    match found {
        Ok(Value::Function(func)) => Some(func),
        _ => None,
    }
}

/// A level's handler as the extension's VM loads it: `method=` or `function=` over the body
/// handler `func`, then `inherit=` over the handler the levels before set.
pub(crate) fn handler(
    lua: &Lua,
    handler: &Element,
    frame: &Table,
    func: Option<Function>,
) -> mlua::Result<Option<Function>> {
    let func = attr_handler(lua, handler, frame).or(func);
    if !active(lua) || handler.attr("inherit").is_none() {
        return Ok(func);
    }
    let before = frame.call_method("GetScript", handler.tag.as_str())?;
    inherit(lua, handler, before, func)
}

/// `inherit="prepend"` runs the handler the levels before set, then this one; `"append"` the
/// other way round. Without it, this one replaces it, as in 1.12.
fn inherit(
    lua: &Lua,
    handler: &Element,
    before: Option<Function>,
    func: Option<Function>,
) -> mlua::Result<Option<Function>> {
    let (Some(before), Some(func)) = (before, func.clone()) else {
        return Ok(func);
    };
    let chain = helper(lua, "chain")?;
    match handler
        .attr("inherit")
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("prepend") => chain.call((before, func)).map(Some),
        Some("append") => chain.call((func, before)).map(Some),
        _ => Ok(Some(func)),
    }
}

/// An intrinsic template's handlers wait until the levels after it have loaded: each then runs
/// before the frame's own (`intrinsicOrder="precall"`, the default) or after it (`"postcall"`).
pub(crate) fn capture_intrinsic(
    lua: &Lua,
    scripts: &Element,
    frame: &Table,
    compile: &mut dyn FnMut(&Element, &str) -> Option<Function>,
) -> mlua::Result<()> {
    let pending: Table = lua.named_registry_value(REG_INTRINSIC)?;
    let list = match pending.raw_get::<Value>(frame.clone())? {
        Value::Table(list) => list,
        _ => {
            let list = lua.create_table()?;
            pending.raw_set(frame.clone(), list.clone())?;
            list
        }
    };
    for handler in &scripts.children {
        let func = attr_handler(lua, handler, frame).or_else(|| compile(handler, &handler.tag));
        let Some(func) = func else {
            continue;
        };
        let post = handler
            .attr("intrinsicOrder")
            .is_some_and(|o| o.eq_ignore_ascii_case("postcall"));
        let entry = lua.create_table()?;
        entry.raw_set(1, handler.tag.as_str())?;
        entry.raw_set(2, func)?;
        entry.raw_set(3, post)?;
        list.raw_set(list.raw_len() + 1, entry)?;
    }
    Ok(())
}

/// Join the captured intrinsic handlers with the frame's own, once its levels have loaded and
/// before its `OnLoad` fires.
pub(crate) fn join_intrinsic(
    lua: &Lua,
    frame: &Table,
    onload: &mut Option<Function>,
) -> mlua::Result<()> {
    if !active(lua) {
        return Ok(());
    }
    let pending: Table = lua.named_registry_value(REG_INTRINSIC)?;
    let Value::Table(list) = pending.raw_get::<Value>(frame.clone())? else {
        return Ok(());
    };
    pending.raw_set(frame.clone(), Value::Nil)?;
    let chain = helper(lua, "chain")?;
    for entry in list.sequence_values::<Table>() {
        let entry = entry?;
        let script: String = entry.raw_get(1)?;
        let intrinsic: Function = entry.raw_get(2)?;
        let post: bool = entry.raw_get(3)?;
        let is_load = script.eq_ignore_ascii_case("OnLoad");
        let own: Option<Function> = if is_load {
            onload.take()
        } else {
            frame.call_method("GetScript", script.as_str())?
        };
        let joined = match own {
            None => intrinsic,
            Some(own) if post => chain.call((own, intrinsic))?,
            Some(own) => chain.call((intrinsic, own))?,
        };
        if is_load {
            *onload = Some(joined);
        } else {
            frame.call_method::<()>("SetScript", (script.as_str(), joined))?;
        }
    }
    Ok(())
}

/// The object a `relativeKey` names from the anchored `object`: `$parent` steps to the parent,
/// any other part reads that field, so `$parent.ScrollBar` is the sibling under that key.
pub(crate) fn relative_key(lua: &Lua, object: &Table, key: &str) -> Option<Table> {
    if !active(lua) {
        return None;
    }
    let mut at = object.clone();
    for part in key.split('.').map(str::trim).filter(|p| !p.is_empty()) {
        let next: Value = if part.eq_ignore_ascii_case("$parent") {
            at.call_method("GetParent", ()).ok()?
        } else {
            at.get(part).ok()?
        };
        match next {
            Value::Table(t) => at = t,
            _ => return None,
        }
    }
    Some(at)
}

/// An `<Anchor>` that gives its offset as its own `x` and `y`, without an `<Offset>`.
pub(crate) fn anchor_offset(lua: &Lua, anchor: &Element) -> Option<Element> {
    (active(lua) && (anchor.attr("x").is_some() || anchor.attr("y").is_some()))
        .then(|| anchor.clone())
}

/// Whether a length node gives only some of its keys, which ClassicAPI reads with the rest 0
/// where 1.12 refuses the node.
pub(crate) fn partial_length(lua: &Lua, el: &Element, keys: &[&str]) -> bool {
    active(lua) && keys.iter().any(|k| el.attr(k).is_some())
}

fn warn(lua: &Lua, line: String) {
    lua.app_data_mut::<crate::script::Model>()
        .expect("model")
        .record_warning(line);
}
