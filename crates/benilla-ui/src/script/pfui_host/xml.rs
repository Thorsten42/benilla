//! The FrameXML a ClassicAPI client reads beyond 1.12's, in pfUI's VM: `parentKey` and
//! `parentArray`, `mixin`, `<KeyValues>`, a script's `method=`, `function=` and `inherit=`,
//! intrinsic templates (`<EventFrame>`, `CreateFrame("DropdownButton")`), `inherits` lists,
//! `relativeKey`, `useParentLevel`, `clipChildren`, `propagateKeyboardInput`, a button's
//! `motionScriptsWhileDisabled`, an edit box's `countInvisibleLetters`, a slider's
//! `obeyStepOnDrag` and `stepsPerPage`, a status bar's `rotatesTexture`, `reverseFill` and
//! `fillStyle`, a font string's `wordwrap`, `indented`, `bytes`, `degrees` and `radians`, a
//! texture's `atlas` and `rotation`, a region's `alpha`, a frame's `scale` and
//! `registerForDrag`, and a button's `registerForClicks`. The loader calls each hook; in a VM the
//! extension is not installed in, every hook does nothing.

use crate::framexml::Element;
use mlua::{Function, Lua, MultiValue, ObjectLike, Table, Value};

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

// Deviation: a TOC directive in the `file` value of an `<Include>` or a `<Script>` (a variable,
// `[AllowLoadGameType ...]`) is read as part of the path, where the DLL runs its TOC line
// processor on the value (`xml/FileDirectives.cpp`), because that processor lives with the
// addon loader in the app, which the XML loader cannot call, and no XML of the installed
// addons carries a directive.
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

/// The names of an `inherits` list (`xml/Inherits.h`).
pub(crate) fn names(list: &str) -> impl Iterator<Item = &str> {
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
    if let Some(parent) = parent {
        link_to_parent(lua, levels, frame, parent)?;
    }
    // Present and not empty, read as the engine's `StringToFlag`, so a node's value overrides its
    // template's (`frame/UseParentLevel.cpp`).
    if let Some(value) = own_attr(levels, "useParentLevel").filter(|v| !v.is_empty()) {
        let on =
            super::frame_extras::loose_flag(Some(&Value::String(lua.create_string(value)?)), false);
        frame.call_method::<()>("SetUsingParentLevel", on)?;
    }
    // `clipChildren`, present and not empty (`frame/ClipChildren.cpp`).
    if let Some(value) = own_attr(levels, "clipChildren").filter(|v| !v.is_empty()) {
        if frame.get::<Value>("SetClipsChildren")?.is_function() {
            let on = string_flag(lua, value)?;
            frame.call_method::<()>("SetClipsChildren", on)?;
        }
    }
    // `propagateKeyboardInput` and a button's `motionScriptsWhileDisabled`, present and not empty
    // (`frame/KeyboardPropagation.cpp`, `frame/MotionScriptsWhileDisabled.cpp`).
    for (attr, setter) in [
        ("propagateKeyboardInput", "SetPropagateKeyboardInput"),
        (
            "motionScriptsWhileDisabled",
            "SetMotionScriptsWhileDisabled",
        ),
    ] {
        if let Some(value) = own_attr(levels, attr).filter(|v| !v.is_empty()) {
            if frame.get::<Value>(setter)?.is_function() {
                let on = string_flag(lua, value)?;
                frame.call_method::<()>(setter, on)?;
            }
        }
    }
    // `enableMouseClicks` and `enableMouseMotion` turn a half on, never off; `propagateMouseInput`
    // ("Motion", "Clicks" or "Both") and `passThroughButtons`, a comma list
    // (`frame/MouseInput.cpp`, `frame/MotionFocus.cpp`).
    for (attr, setter) in [
        ("enableMouseClicks", "SetMouseClickEnabled"),
        ("enableMouseMotion", "SetMouseMotionEnabled"),
    ] {
        if let Some(value) = own_attr(levels, attr) {
            if string_flag(lua, value)? && frame.get::<Value>(setter)?.is_function() {
                frame.call_method::<()>(setter, true)?;
            }
        }
    }
    if let Some(value) = own_attr(levels, "propagateMouseInput") {
        let both = value.eq_ignore_ascii_case("Both");
        if (both || value.eq_ignore_ascii_case("Motion"))
            && frame.get::<Value>("SetPropagateMouseMotion")?.is_function()
        {
            frame.call_method::<()>("SetPropagateMouseMotion", true)?;
        }
        if (both || value.eq_ignore_ascii_case("Clicks"))
            && frame.get::<Value>("SetPropagateMouseClicks")?.is_function()
        {
            frame.call_method::<()>("SetPropagateMouseClicks", true)?;
        }
    }
    // `scale` on a frame other than a Model, which 1.12 reads on a Model alone: a negative
    // scale is refused. And `registerForDrag`, its names split on spaces and commas as
    // `registerForClicks`' are (`xml/NativeSetters.cpp`).
    if let Some(value) = own_attr(levels, "scale").filter(|v| !v.is_empty()) {
        let model = frame
            .call_method::<bool>("IsObjectType", "Model")
            .unwrap_or(false);
        let scale = crate::script::binding_abi::s_str_to_float(value);
        if !model && scale > 0.0 {
            frame.call_method::<()>("SetScale", scale)?;
        }
    }
    if let Some(list) = own_attr(levels, "registerForDrag").filter(|v| !v.is_empty()) {
        if frame.get::<Value>("RegisterForDrag")?.is_function() {
            frame.call_method::<()>(
                "RegisterForDrag",
                MultiValue::from_vec(
                    list.split([' ', ','])
                        .filter(|name| !name.is_empty())
                        .map(|name| lua.create_string(name).map(Value::String))
                        .collect::<mlua::Result<Vec<_>>>()?,
                ),
            )?;
        }
    }
    // A button's `registerForClicks`, its names split the same way: an unknown one adds nothing,
    // and the list replaces the clicks registered before (`frame/ClickMask.cpp`).
    if let Some(list) = own_attr(levels, "registerForClicks").filter(|v| !v.is_empty()) {
        if frame.get::<Value>("RegisterForClicks")?.is_function() {
            let mask = list
                .split([' ', ','])
                .filter_map(super::input_flags::mouse_name_mask)
                .fold(0, |all, bits| all | bits);
            frame.call_method::<()>(
                "RegisterForClicks",
                MultiValue::from_vec(
                    super::input_flags::click_names(mask)
                        .into_iter()
                        .map(|name| lua.create_string(name).map(Value::String))
                        .collect::<mlua::Result<Vec<_>>>()?,
                ),
            )?;
        }
    }
    if let Some(list) = own_attr(levels, "passThroughButtons") {
        if frame.get::<Value>("SetPassThroughButtons")?.is_function() {
            let names: Vec<&str> = list
                .split(',')
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .collect();
            frame.call_method::<()>(
                "SetPassThroughButtons",
                MultiValue::from_vec(
                    names
                        .into_iter()
                        .map(|n| lua.create_string(n).map(Value::String))
                        .collect::<mlua::Result<Vec<_>>>()?,
                ),
            )?;
        }
    }
    // An edit box's `countInvisibleLetters`, present and not empty (`editbox/CountInvisibleLetters.cpp`).
    if let Some(value) = own_attr(levels, "countInvisibleLetters").filter(|v| !v.is_empty()) {
        if frame
            .get::<Value>("SetCountInvisibleLetters")?
            .is_function()
        {
            let on = string_flag(lua, value)?;
            frame.call_method::<()>("SetCountInvisibleLetters", on)?;
        }
    }
    // A slider's `obeyStepOnDrag` and `stepsPerPage` (`slider/Value.cpp`): the page count as
    // `strtod` reads it, out of the int32 range none.
    if frame.get::<Value>("SetStepsPerPage")?.is_function() {
        if let Some(value) = own_attr(levels, "obeyStepOnDrag") {
            let on = string_flag(lua, value)?;
            frame.call_method::<()>("SetObeyStepOnDrag", on)?;
        }
        if let Some(value) = own_attr(levels, "stepsPerPage") {
            let n = strtod(value);
            let n = if n > -2_147_483_649.0 && n < 2_147_483_648.0 {
                n
            } else {
                0.0
            };
            frame.call_method::<()>("SetStepsPerPage", n)?;
        }
    }
    // A status bar's `rotatesTexture` and `reverseFill`, each present and not empty, and
    // `fillStyle`, a name an unknown one of which changes nothing (`statusbar/Fill.cpp`).
    if frame.get::<Value>("SetFillStyle")?.is_function() {
        for (attr, setter) in [
            ("rotatesTexture", "SetRotatesTexture"),
            ("reverseFill", "SetReverseFill"),
        ] {
            if let Some(value) = own_attr(levels, attr).filter(|v| !v.is_empty()) {
                let on = string_flag(lua, value)?;
                frame.call_method::<()>(setter, on)?;
            }
        }
        if let Some(value) = own_attr(levels, "fillStyle").filter(|v| !v.is_empty()) {
            const STYLES: [&str; 4] = ["STANDARD", "STANDARD_NO_RANGE_FILL", "CENTER", "REVERSE"];
            if STYLES.iter().any(|s| value.eq_ignore_ascii_case(s)) {
                frame.call_method::<()>("SetFillStyle", value)?;
            }
        }
    }
    Ok(())
}

/// An attribute's value read as the engine's `StringToFlag`.
pub(crate) fn string_flag(lua: &Lua, value: &str) -> mlua::Result<bool> {
    Ok(super::frame_extras::loose_flag(
        Some(&Value::String(lua.create_string(value)?)),
        false,
    ))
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
    // `alpha` on a texture or a font string, which 1.12 reads on frames only: present and not
    // empty, converted as the frame loader converts its own, clamped and cut to a byte, and set
    // after the node's `<Color>` (`xml/NativeSetters.cpp`).
    if let Some(value) = own_attr(levels, "alpha").filter(|v| !v.is_empty()) {
        let alpha = crate::script::binding_abi::s_str_to_float(value);
        let byte = (alpha.clamp(0.0, 1.0) * 255.0) as u8;
        region.call_method::<()>("SetAlpha", f32::from(byte) / 255.0)?;
    }
    let font_string = region
        .call_method::<String>("GetObjectType", ())
        .is_ok_and(|t| t == "FontString");
    if font_string {
        // `wordwrap` and `indented`, present and not empty (`fontstring/WordWrap.cpp`,
        // `fontstring/IndentedWordWrap.cpp`).
        for (attr, setter) in [
            ("wordwrap", "SetWordWrap"),
            ("indented", "SetIndentedWordWrap"),
        ] {
            if let Some(value) = own_attr(levels, attr).filter(|v| !v.is_empty()) {
                let on = string_flag(lua, value)?;
                region.call_method::<()>(setter, on)?;
            }
        }
        // `bytes`, the text size `GetFieldSize` answers (`fontstring/Metrics.cpp`).
        if let Some(bytes) = own_attr(levels, "bytes").and_then(|b| b.trim().parse::<i64>().ok()) {
            let rh = crate::script::region::region_handle_of(lua, region)?;
            super::text_metrics::set_field_size(
                lua,
                rh,
                bytes.clamp(0, i64::from(u32::MAX)) as u32,
            );
        }
    }
    // A texture's `rotation` in degrees, a font string's `degrees` or `radians` (the latter
    // winning), after the engine's loaders (`texture/Transform.cpp`'s `OnTextureNode`,
    // `OnFontStringNode`).
    let float = |name: &str| own_attr(levels, name).and_then(|v| v.trim().parse::<f32>().ok());
    let angle = if font_string {
        float("radians").or_else(|| float("degrees").map(f32::to_radians))
    } else {
        float("rotation").map(f32::to_radians)
    };
    if let Some(angle) = angle {
        if region.get::<Value>("SetRotation")?.is_function() {
            region.call_method::<()>("SetRotation", angle)?;
        }
    }
    if !font_string {
        texture_wrap(lua, levels, region)?;
    }
    region_scripts(lua, levels, region)?;
    if let Some(atlas) = own_attr(levels, "atlas").filter(|a| !a.is_empty()) {
        let size = own_attr(levels, "useAtlasSize").is_some_and(|v| v.eq_ignore_ascii_case("true"));
        if region.get::<Value>("SetAtlas")?.is_function() {
            region.call_method::<()>("SetAtlas", (atlas, size))?;
        }
    }
    // `desaturated`, applied whenever it is present, an empty value reading as false, and last: a
    // file's load clears the grey (`texture/Desaturation.cpp`).
    if let Some(value) = own_attr(levels, "desaturated").filter(|_| !font_string) {
        let on = string_flag(lua, value)?;
        region.call_method::<()>("SetDesaturated", on)?;
    }
    Ok(())
}

/// A texture's `hWrapMode`/`vWrapMode` and `horizTile`/`vertTile`, each present and not empty,
/// level by level, so an element's own node wins over its template's (`texture/Wrap.cpp`,
/// `texture/Tile.cpp`). A level whose `<TexCoords>` cut a tiled axis is 4.3.4's error, and the
/// coordinates go back to the whole image.
fn texture_wrap(lua: &Lua, levels: &[&Element], region: &Table) -> mlua::Result<()> {
    let mut modes = [None; 2];
    let mut tiles = [false; 2];
    for level in levels {
        for (axis, attr) in ["hWrapMode", "vWrapMode"].into_iter().enumerate() {
            if let Some(value) = level.attr(attr).filter(|v| !v.is_empty()) {
                modes[axis] = Some(wrap_mode(lua, value, &level.tag));
            }
        }
        for (axis, attr, setter) in [
            (0, "horizTile", "SetHorizTile"),
            (1, "vertTile", "SetVertTile"),
        ] {
            if let Some(value) = level.attr(attr).filter(|v| !v.is_empty()) {
                tiles[axis] = string_flag(lua, value)?;
                region.call_method::<()>(setter, tiles[axis])?;
            }
        }
        if let Some(flag) = tile_conflict(level, tiles) {
            let name = crate::script::binding_abi::name_of(lua, region);
            warn(
                lua,
                format!("Texture {name}: Invalid TexCoords value ({flag} is on)"),
            );
            region.call_method::<()>("SetTexCoord", (0.0, 1.0, 0.0, 1.0))?;
        }
    }
    if modes != [None; 2] {
        super::tiling::mode_from_xml(lua, region, modes.contains(&Some(true)))?;
    }
    Ok(())
}

/// A wrap mode attribute: whether it repeats, warning on a name retail does not have.
fn wrap_mode(lua: &Lua, value: &str, tag: &str) -> bool {
    const CLAMPS: [&str; 5] = [
        "CLAMP",
        "CLAMPTOBLACK",
        "CLAMPTOBLACKADDITIVE",
        "CLAMPTOWHITE",
        "MIRROR",
    ];
    if value.eq_ignore_ascii_case("REPEAT") {
        return true;
    }
    if !CLAMPS.iter().any(|mode| value.eq_ignore_ascii_case(mode)) {
        warn(lua, format!("Unknown wrap mode {value} in element {tag}"));
    }
    false
}

/// The tile attribute a node's `<TexCoords>` break: an edge off the whole image on a tiled axis.
fn tile_conflict(level: &Element, tiles: [bool; 2]) -> Option<&'static str> {
    let off = |coords: &Element, edge: &str, whole: f64| {
        coords
            .attr(edge)
            .is_some_and(|v| crate::script::binding_abi::s_str_to_float(v) != whole)
    };
    level
        .children
        .iter()
        .filter(|child| child.tag.eq_ignore_ascii_case("TexCoords"))
        .find_map(|coords| {
            if tiles[0] && (off(coords, "left", 0.0) || off(coords, "right", 1.0)) {
                Some("horizTile")
            } else if tiles[1] && (off(coords, "top", 0.0) || off(coords, "bottom", 1.0)) {
                Some("vertTile")
            } else {
                None
            }
        })
}

/// A texture's or font string's `<Scripts>`, each level's in turn so the node's own handler wins
/// over its template's: the input the handlers ask for turned on, each handler from `function=`,
/// `method=` or its body, and then its `OnLoad` (`frame/RegionScripts.cpp`).
fn region_scripts(lua: &Lua, levels: &[&Element], region: &Table) -> mlua::Result<()> {
    if !region.get::<Value>("HasScript")?.is_function() {
        return Ok(());
    }
    let rh = crate::script::region::region_handle_of(lua, region)?;
    let owner = crate::script::binding_abi::name_of(lua, region);
    for level in levels {
        let Some(scripts) = level
            .children
            .iter()
            .find(|c| c.tag.eq_ignore_ascii_case("Scripts"))
        else {
            continue;
        };
        let enables: Vec<(String, bool)> = scripts
            .children
            .iter()
            .map(|e| {
                let on = match e.attr("autoEnableInput") {
                    Some(flag) => string_flag(lua, flag)?,
                    None => true,
                };
                Ok((e.tag.clone(), on))
            })
            .collect::<mlua::Result<_>>()?;
        super::region_input::auto_enable(lua, rh, &enables);
        for e in &scripts.children {
            let known = region
                .call_method::<Value>("HasScript", e.tag.as_str())
                .is_ok_and(|v| !v.is_nil());
            if !known {
                continue;
            }
            let bound = e.attr("function").is_some_and(|n| !n.is_empty())
                || e.attr("method").is_some_and(|n| !n.is_empty());
            let func = if bound {
                match attr_handler(lua, e, region) {
                    Some(func) => func,
                    None => continue,
                }
            } else if e.body.is_empty() {
                continue;
            } else {
                match lua
                    .load(format!("local self = ...; {}", e.body))
                    .set_name(format!("{owner}:{}", e.tag))
                    .set_mode(mlua::ChunkMode::Text)
                    .into_function()
                {
                    Ok(func) => func,
                    Err(_) => crate::script::object::broken_handler(lua)?,
                }
            };
            region.call_method::<()>("SetScript", (e.tag.as_str(), func))?;
        }
    }
    super::region_input::run_on_load(lua, rh);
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
    let before: Option<Function> = frame.call_method("GetScript", handler.tag.as_str())?;
    warn_inheritance(lua, handler, frame, before.as_ref(), func.as_ref())?;
    inherit(lua, handler, before, func)
}

/// ClassicAPI's debug CVar for the two inheritance warnings (`xml/ScriptInherit.cpp`).
const INHERITANCE_WARNING_CVAR: &str = "frameScriptFunctionInheritanceWarningMode";

/// `ScriptInherit.cpp`'s `WarnHandler` (3.80.2's `0x1405be4f0`), while the CVar is on: a chained
/// element whose handler is the one it chains onto ("Using inheritance but will result in
/// duplicate calls to"), and one whose handler is already an intrinsic handler of that script
/// ("Already has a handler named"); each names the frame and the element's `function=`, else its
/// `method=`, else "External".
///
/// Deviation: only an element with an `inherit` attribute is checked. Reason: the DLL checks
/// every element of a script that has one chained element; here each element is loaded on its
/// own, and the plain elements of such a script do not reach this step.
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
    let chains = handler
        .attr("inherit")
        .is_some_and(|m| m.eq_ignore_ascii_case("prepend") || m.eq_ignore_ascii_case("append"));
    if chains && before.is_some_and(|b| b.to_pointer() == func.to_pointer()) {
        warn(
            lua,
            format!(
                "Frame {object}: Using inheritance but will result in duplicate calls to {name}"
            ),
        );
    }
    if is_intrinsic(lua, frame, &handler.tag, func)? {
        warn(
            lua,
            format!("Frame {object}: Already has a handler named {name}"),
        );
    }
    Ok(())
}

/// `ScriptBindings::IsIntrinsicHandler`: `func` is one of the frame's intrinsic handlers for
/// `script`, still waiting for the frame's levels to load ([`capture_intrinsic`]).
fn is_intrinsic(lua: &Lua, frame: &Table, script: &str, func: &Function) -> mlua::Result<bool> {
    let pending: Table = lua.named_registry_value(REG_INTRINSIC)?;
    let Value::Table(list) = pending.raw_get::<Value>(frame.clone())? else {
        return Ok(false);
    };
    for entry in list.sequence_values::<Table>() {
        let entry = entry?;
        let tag: String = entry.raw_get(1)?;
        let intrinsic: Function = entry.raw_get(2)?;
        if tag.eq_ignore_ascii_case(script) && intrinsic.to_pointer() == func.to_pointer() {
            return Ok(true);
        }
    }
    Ok(false)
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

pub(crate) fn warn(lua: &Lua, line: String) {
    lua.app_data_mut::<crate::script::Model>()
        .expect("model")
        .record_warning(line);
}
