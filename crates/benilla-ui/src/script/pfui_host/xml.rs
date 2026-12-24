//! The FrameXML a ClassicAPI client reads beyond 1.12's, in pfUI's VM: `mixin` and `<KeyValues>`, a
//! script's `method=`, `function=` and `inherit=`, frame types an XML defines (`<EventFrame>`,
//! `CreateFrame("DropdownButton")`), `inherits` lists, `CreateFrame`'s id, `relativeKey` and a
//! mask's `<MaskedTextures>`; the attributes of one node are `frame_attributes` and
//! `region_attributes`. The loader calls each hook; in a VM the extension is not installed in,
//! every hook does nothing.

use crate::framexml::Element;
use mlua::{Function, Lua, MultiValue, ObjectLike, Table, Value};

/// The handlers' Lua side: two handlers run in order, for `inherit=`.
const HELPERS: &str = r#"
local forwards = ...
local unpack = unpack
local helpers = {}
function helpers.chain(first, second)
  local function joined(...)
    first(unpack(arg, 1, arg.n))
    return second(unpack(arg, 1, arg.n))
  end
  forwards[joined] = { first, second }
  return joined
end
return helpers
"#;

const REG_HELPERS: &str = "benilla.pfui.xml_helpers";

// Deviation: a TOC directive in the `file` value of an `<Include>` or a `<Script>` (a variable,
// `[AllowLoadGameType ...]`) is read as part of the path, where the DLL runs its TOC line
// processor on the value (`xml/FileDirectives.cpp`), because that processor lives with the
// addon loader in the app, which the XML loader cannot call, and no XML of the installed
// addons carries a directive.
pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let helpers: Table = lua
        .load(HELPERS)
        .set_name("@benilla-pfui/xml.lua")
        .call(super::script_args::forwards(lua)?)?;
    lua.set_named_registry_value(REG_HELPERS, helpers)?;
    lua.app_data_ref::<crate::script::Model>()
        .expect("model")
        .framexml_templates
        .borrow_mut()
        .lists = true;
    lua.globals()
        .set("CreateFrame", lua.create_function(create_frame)?)?;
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
            let info = template_info(lua, &name.to_string_lossy())?;
            Ok(info.map_or_else(MultiValue::new, |info| {
                MultiValue::from_vec(vec![Value::Table(info)])
            }))
        })?,
    )?;
    // `GetTemplates()`: `{name, type}` for every registered template.
    util.set(
        "GetTemplates",
        lua.create_function(|lua, ()| {
            let list = {
                let model = lua.app_data_ref::<crate::script::Model>().expect("model");
                let templates = model.framexml_templates.borrow();
                templates.list()
            };
            let out = lua.create_table()?;
            for (i, (name, tag)) in list.into_iter().enumerate() {
                let row = lua.create_table()?;
                row.set("name", name)?;
                row.set("type", tag)?;
                out.raw_set(i + 1, row)?;
            }
            Ok(out)
        })?,
    )?;
    // `DoesTemplateExist(name)`: whether the registry holds `name`, matched without case.
    util.set(
        "DoesTemplateExist",
        lua.create_function(|lua, name: Value| {
            let name = match name {
                Value::String(_) | Value::Integer(_) | Value::Number(_) => {
                    lua.coerce_string(name)?
                }
                _ => None,
            };
            let Some(name) = name else {
                return Err(mlua::Error::runtime(
                    "Usage: C_XMLUtil.DoesTemplateExist(\"name\")",
                ));
            };
            let model = lua.app_data_ref::<crate::script::Model>().expect("model");
            let exists = model
                .framexml_templates
                .borrow()
                .get(&name.to_string_lossy())
                .is_some();
            Ok(exists)
        })?,
    )?;
    lua.globals().set("C_XMLUtil", util)
}

/// `C_XMLUtil.GetTemplateInfo`: a template's tag, its own `<Size>`, its own `<KeyValues>` as
/// written and its `inherits`; no value for a name the registry lacks.
fn template_info(lua: &Lua, name: &str) -> mlua::Result<Option<Table>> {
    let el = {
        let model = lua.app_data_ref::<crate::script::Model>().expect("model");
        let templates = model.framexml_templates.borrow();
        match templates.get(name) {
            Some(el) => el.clone(),
            None => return Ok(None),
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
    Ok(Some(info))
}

/// C's `strtod`: the longest leading decimal number, 0 for none.
pub(crate) fn strtod(text: &str) -> f64 {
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

pub(crate) use crate::framexml::list_names as names;

/// The type a frame type an XML defined is made of, for a tag or a `CreateFrame` type 1.12 lacks:
/// `<Frame name="EventFrame" intrinsic="true">` makes `EventFrame` a Frame.
pub(crate) fn intrinsic(lua: &Lua, kind: &str) -> Option<String> {
    if !active(lua) {
        return None;
    }
    let model = lua.app_data_ref::<crate::script::Model>().expect("model");
    let templates = model.framexml_templates.borrow();
    templates.intrinsic(kind).map(|el| el.tag.clone())
}

/// The name in `CreateFrame`'s template argument no template answers to: `list`, or the first of its
/// names that is none.
pub(crate) fn unknown_name(lua: &Lua, list: String) -> Option<String> {
    if !active(lua) {
        return Some(list);
    }
    let model = lua.app_data_ref::<crate::script::Model>().expect("model");
    let templates = model.framexml_templates.borrow();
    let unknown = names(&list).find(|name| !templates.contains(name));
    unknown.map(str::to_string)
}

/// The type of the engine's a `CreateFrame` type is made of, and the node the frame loads: a frame
/// type an XML defined has one with no template given too, and so has a frame given an id.
pub(crate) fn frame_node(
    lua: &Lua,
    kind: String,
    node: Option<Element>,
    id: Option<String>,
) -> (String, Option<Element>) {
    let made_of = intrinsic(lua, &kind);
    let mut node = node;
    if made_of.is_some() || id.is_some() {
        let node = node.get_or_insert_with(|| Element::bare(&kind, &[]));
        if let Some(id) = id {
            node.set_attr("id", id);
        }
    }
    (made_of.unwrap_or(kind), node)
}

/// `CreateFrame(type, name, parent, templates, id)`: the usage line has the id, and the id goes on
/// the node the frame loads, so an `OnLoad` reads it (`frame/CreateFrame.cpp`).
#[allow(clippy::type_complexity)]
fn create_frame(
    lua: &Lua,
    (kind, name, parent, inherits, id): (
        Option<Value>,
        Option<Value>,
        Option<Value>,
        Option<Value>,
        Option<Value>,
    ),
) -> mlua::Result<Table> {
    use crate::script::binding_abi::optional_string;
    let string = |value: &Option<Value>| value.as_ref().and_then(|v| optional_string(lua, v));
    let parented = matches!(parent, None | Some(Value::Nil) | Some(Value::Table(_)));
    if string(&kind).is_none() || !parented {
        return Err(mlua::Error::runtime(
            "Usage: CreateFrame(\"frameType\" [, \"name\"] [, parent] [, \"template\"] [, id])",
        ));
    }
    let id = string(&id);
    crate::script::object::create_frame_with_id(lua, (kind, name, parent, inherits), id)
}

/// An object's name in a load's warnings: a frame's, a region's or a script object's.
pub(crate) fn display_name(object: &Table) -> String {
    object
        .call_method::<Option<String>>("GetName", ())
        .ok()
        .flatten()
        .unwrap_or_else(|| "<unnamed>".into())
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
    let owner = || display_name(object);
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
    let owner = || display_name(object);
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

/// A `<MaskTexture>`'s `<MaskedTextures>`, bound once the whole `<Layers>` node is built, so a
/// mask can name a texture of a later layer; a template's ahead of the element's own. `target`,
/// a global name whose leading `$parent` is the parent frame's name, wins over `childKey`, a
/// path from the mask's parent frame with its keys joined by dots, where a `$parent` part steps
/// up to that object's parent (`xml/Layers.cpp`).
pub(crate) fn bind_masked(
    lua: &Lua,
    levels: &[&Element],
    mask: &Table,
    frame: &Table,
    parent_name: &str,
) -> mlua::Result<()> {
    if !active(lua) {
        return Ok(());
    }
    let entries = levels
        .iter()
        .flat_map(|level| &level.children)
        .filter(|child| child.tag.eq_ignore_ascii_case("MaskedTextures"))
        .flat_map(|list| &list.children)
        .filter(|child| child.tag.eq_ignore_ascii_case("MaskedTexture"));
    for entry in entries {
        let masked: Value = if let Some(target) = entry.attr("target") {
            lua.globals()
                .get(crate::framexml::resolve_name(target, parent_name))?
        } else if let Some(path) = entry.attr("childKey") {
            let mut at = Value::Table(frame.clone());
            for key in path.split('.') {
                let Value::Table(object) = at else {
                    at = Value::Nil;
                    break;
                };
                at = if key.eq_ignore_ascii_case("$parent") {
                    object.call_method("GetParent", ())?
                } else {
                    object.get(key)?
                };
            }
            at
        } else {
            continue;
        };
        if let Value::Table(masked) = masked {
            if masked.get::<Value>("AddMaskTexture")?.is_function() {
                masked.call_method::<()>("AddMaskTexture", mask.clone())?;
            }
        }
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

/// How a `<Scripts>` element runs with the handler before it (`inherit=`).
fn chains(handler: &Element) -> bool {
    handler
        .attr("inherit")
        .is_some_and(|m| m.eq_ignore_ascii_case("prepend") || m.eq_ignore_ascii_case("append"))
}

/// The handler of one element of `scripts` as the extension's VM loads it: `method=` or `function=`
/// over the body handler `func`, then `inherit=` over the handler the levels before set. The
/// definition of a frame type (`defining`) reads no `inherit=`.
pub(crate) fn handler(
    lua: &Lua,
    scripts: &Element,
    handler: &Element,
    frame: &Table,
    func: Option<Function>,
    defining: bool,
) -> mlua::Result<Option<Function>> {
    let bound = attr_handler(lua, handler, frame);
    let named = bound.is_some();
    let func = bound.or(func);
    if !active(lua) || defining {
        return Ok(func);
    }
    let script = &handler.tag;
    let chained = scripts
        .children
        .iter()
        .any(|e| e.tag.eq_ignore_ascii_case(script) && chains(e));
    if !named && !chained {
        return Ok(func);
    }
    let before: Option<Function> =
        super::own_methods::call(lua, frame, "GetScript", script.as_str())?;
    warn_inheritance(lua, handler, frame, before.as_ref(), func.as_ref())?;
    inherit(lua, handler, before, func)
}

/// ClassicAPI's debug CVar for the two inheritance warnings (`xml/ScriptInherit.cpp`).
const INHERITANCE_WARNING_CVAR: &str = "frameScriptFunctionInheritanceWarningMode";

/// `ScriptInherit.cpp`'s `WarnHandler` (3.80.2's `0x1405be4f0`), while the CVar is on: a chained
/// element whose handler is the one it chains onto ("Using inheritance but will result in
/// duplicate calls to"), and one whose handler is already the frame type's own handler of that
/// script ("Already has a handler named"), of every element with a `function=` or `method=` and of
/// every one of a script with a chained element; each names the frame and the element's
/// `function=`, else its `method=`, else "External".
fn warn_inheritance(
    lua: &Lua,
    handler: &Element,
    frame: &Table,
    before: Option<&Function>,
    func: Option<&Function>,
) -> mlua::Result<()> {
    let on = crate::script::cvars::cvar_text(lua, INHERITANCE_WARNING_CVAR)
        .is_some_and(|v| v.trim().parse::<f64>().is_ok_and(|n| n as i64 != 0));
    let Some(func) = func.filter(|_| on) else {
        return Ok(());
    };
    let named = |key: &str| handler.attr(key).filter(|n| !n.is_empty());
    let name = named("function")
        .or_else(|| named("method"))
        .unwrap_or("External")
        .to_string();
    let object = super::message_history::display_name(frame)?;
    if chains(handler) && before.is_some_and(|b| b.to_pointer() == func.to_pointer()) {
        warn(
            lua,
            format!(
                "Frame {object}: Using inheritance but will result in duplicate calls to {name}"
            ),
        );
    }
    if super::script_bindings::is_intrinsic(lua, frame, &handler.tag, func)? {
        warn(
            lua,
            format!("Frame {object}: Already has a handler named {name}"),
        );
    }
    Ok(())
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

pub(crate) fn warn(lua: &Lua, line: String) {
    lua.app_data_mut::<crate::script::Model>()
        .expect("model")
        .record_warning(line);
}
