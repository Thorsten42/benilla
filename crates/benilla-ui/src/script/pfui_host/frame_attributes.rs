//! What a ClassicAPI client reads on a frame's node beyond 1.12's attributes, each node's in turn
//! behind the engine's own part of it, a template's ahead of the element's, for a frame an XML
//! builds and for one `CreateFrame` makes of a template:
//!
//! - `parentKey` and `parentArray`, `useParentLevel`, `clipChildren`, `propagateKeyboardInput`,
//!   `dontSavePosition`, `ignoreParentAlpha`, `scale`, `registerForDrag`, `<Attributes>`;
//! - `enableMouseClicks` and `enableMouseMotion`, `propagateMouseInput` and its mask,
//!   `passThroughButtons`;
//! - a button's `motionScriptsWhileDisabled`, `registerForClicks` and the `style` of its fonts, an
//!   edit box's `countInvisibleLetters` and `readOnly`, a slider's `obeyStepOnDrag` and `stepsPerPage`, a status
//!   bar's `rotatesTexture`, `reverseFill` and `fillStyle`, a scene's layer, fog and insets.
//!
//! Each goes through the method of the frame's type, and a type without the method skips it.
//!
//! Follows ClassicAPI's `xml/ParentKey.cpp`, `xml/NativeSetters.cpp`, `frame/Attributes.cpp`,
//! `frame/IgnoreParentAlpha.cpp`, `frame/MouseInput.cpp`, `frame/ClickMask.cpp`,
//! `slider/Value.cpp`, `statusbar/Fill.cpp`, `editbox/ReadOnly.cpp`.

use mlua::{Lua, Table, Value};

use super::own_methods::{self, split, Node};
use super::xml::{active, display_name, warn};
use crate::framexml::Element;
use crate::script::binding_abi::s_str_to_float;
use crate::strings::string_to_bool;

/// The attributes that are a flag and nothing else, each present and not empty, with its setter.
const FLAGS: [(&str, &str); 6] = [
    ("useParentLevel", "SetUsingParentLevel"),
    ("clipChildren", "SetClipsChildren"),
    ("propagateKeyboardInput", "SetPropagateKeyboardInput"),
    ("dontSavePosition", "SetDontSavePosition"),
    ("ignoreParentAlpha", "SetIgnoreParentAlpha"),
    (
        "motionScriptsWhileDisabled",
        "SetMotionScriptsWhileDisabled",
    ),
];

/// What follows the part of the frame's type: an edit box's two flags, then a status bar's two.
const TYPE_FLAGS: [(&str, &str); 4] = [
    ("countInvisibleLetters", "SetCountInvisibleLetters"),
    ("readOnly", "SetReadOnly"),
    ("rotatesTexture", "SetRotatesTexture"),
    ("reverseFill", "SetReverseFill"),
];

const FILL_STYLES: [&str; 4] = ["STANDARD", "STANDARD_NO_RANGE_FILL", "CENTER", "REVERSE"];

/// A button's font elements whose `style` names a font, with the setter of each.
const FONT_STYLES: [(&str, &str); 3] = [
    ("NormalFont", "SetTextFontObject"),
    ("HighlightFont", "SetHighlightFontObject"),
    ("DisabledFont", "SetDisabledFontObject"),
];

impl Node<'_> {
    /// The mouse: `enableMouseClicks` and `enableMouseMotion` turn their half on and never off, the
    /// propagation only adds, and `passThroughButtons` replaces the set, an empty one clearing it.
    fn mouse(&self) -> mlua::Result<()> {
        for (attr, setter) in [
            ("enableMouseClicks", "SetMouseClickEnabled"),
            ("enableMouseMotion", "SetMouseMotionEnabled"),
        ] {
            if self.el.attr_bool_opt(attr) == Some(true) {
                self.set(setter, true)?;
            }
        }
        let halves = |attr: &str| {
            let is = |word: &str| {
                self.el
                    .attr(attr)
                    .is_some_and(|v| v.eq_ignore_ascii_case(word))
            };
            (is("Clicks") || is("Both"), is("Motion") || is("Both"))
        };
        let (clicks, motion) = halves("propagateMouseInput");
        if clicks {
            self.set("SetPropagateMouseClicks", true)?;
        }
        if motion {
            self.set("SetPropagateMouseMotion", true)?;
        }
        let (clicks, motion) = halves("propagateMouseInputMask");
        if clicks || motion {
            let h = crate::script::object::frame_handle_of(self.lua, self.object)?;
            super::mouse_input::never_propagates(self.lua, h, clicks, motion);
        }
        if let Some(list) = self.el.attr("passThroughButtons") {
            self.set_names("SetPassThroughButtons", split(list, &[',', ' ', '\t']))?;
        }
        Ok(())
    }

    /// `scale` on a frame other than a Model, whose own 1.12 reads as the model's: a negative one is
    /// refused.
    fn scale(&self) -> mlua::Result<()> {
        let Some(scale) = self.attr("scale").map(s_str_to_float) else {
            return Ok(());
        };
        let model: bool =
            own_methods::call(self.lua, self.object, "IsObjectType", "Model").unwrap_or(false);
        if model || scale < 0.0 || scale.is_nan() {
            return Ok(());
        }
        self.set("SetScale", scale)
    }

    /// Every `<Attributes>`: each `<Attribute name type value>` stored as `SetAttributeNoHandler`
    /// stores it, the scripts of the node already in place.
    fn attributes(&self) -> mlua::Result<()> {
        let frame = || display_name(self.object);
        let lists = self.el.children.iter();
        for entry in lists
            .filter(|child| child.tag.eq_ignore_ascii_case("Attributes"))
            .flat_map(|list| &list.children)
        {
            if !entry.tag.eq_ignore_ascii_case("Attribute") {
                let line = format!(
                    "Frame {}: Unknown attributes element {}",
                    frame(),
                    entry.tag
                );
                warn(self.lua, line);
                continue;
            }
            let Some(name) = entry.attr("name") else {
                warn(
                    self.lua,
                    format!("Frame {}: unnamed attribute element", frame()),
                );
                continue;
            };
            let kind = entry.attr("type").unwrap_or("string");
            let is = |word: &str| kind.eq_ignore_ascii_case(word);
            let value = match entry.attr("value") {
                _ if is("nil") => Value::Nil,
                None => {
                    let line = format!(
                        "Frame {}: attribute element named {name} missing value",
                        frame()
                    );
                    warn(self.lua, line);
                    continue;
                }
                Some(value) if is("boolean") => Value::Boolean(string_to_bool(value)),
                Some(value) if is("number") => Value::Number(s_str_to_float(value)),
                Some(value) => Value::String(self.lua.create_string(value)?),
            };
            self.set("SetAttributeNoHandler", (name, value))?;
        }
        Ok(())
    }
}

/// `parentKey` and `parentArray` of one node: the object under that key of its parent, and at the
/// end of the array the parent has there, made when there is none (`xml/ParentKey.cpp`).
pub(crate) fn link_to_parent(lua: &Lua, el: &Element, object: &Table) -> mlua::Result<()> {
    let named = |attr: &str| el.attr(attr).is_some_and(|key| !key.is_empty());
    if !named("parentKey") && !named("parentArray") {
        return Ok(());
    }
    let Value::Table(parent) = own_methods::call(lua, object, "GetParent", ())? else {
        return Ok(());
    };
    link(lua, el, &parent, object)
}

/// [`link_to_parent`] onto `parent`.
pub(crate) fn link(lua: &Lua, el: &Element, parent: &Table, object: &Table) -> mlua::Result<()> {
    let named = |attr: &str| el.attr(attr).filter(|key| !key.is_empty());
    let (key, array) = (named("parentKey"), named("parentArray"));
    if let Some(key) = key {
        parent.set(key, object.clone())?;
    }
    if let Some(key) = array {
        let list = match parent.raw_get::<Value>(key)? {
            Value::Table(list) => list,
            _ => {
                let list = lua.create_table()?;
                parent.raw_set(key, list.clone())?;
                list
            }
        };
        let mut end = 1;
        while !list.raw_get::<Value>(end)?.is_nil() {
            end += 1;
        }
        list.raw_set(end, object.clone())?;
    }
    Ok(())
}

/// Behind the engine's load of one node of `frame` that every type shares.
pub(crate) fn after_base(lua: &Lua, el: &Element, frame: &Table) -> mlua::Result<()> {
    if !active(lua) {
        return Ok(());
    }
    let node = Node::new(lua, el, frame);
    // A parent's `__newindex` may raise, which must not cost the frame the rest.
    let linked = link_to_parent(lua, el, frame);
    node.set_flags(&FLAGS)?;
    node.mouse()?;
    node.scale()?;
    if let Some(list) = node.attr("registerForDrag") {
        node.set_names("RegisterForDrag", split(list, &[' ', ',']))?;
    }
    node.attributes()?;
    linked
}

/// Behind the part of the node that is the frame's type's.
pub(crate) fn after_type(lua: &Lua, el: &Element, frame: &Table) -> mlua::Result<()> {
    if !active(lua) {
        return Ok(());
    }
    let node = Node::new(lua, el, frame);
    node.set_flags(&TYPE_FLAGS)?;
    // An unknown name adds nothing, and the list replaces the clicks registered before.
    if let Some(list) = node.attr("registerForClicks") {
        let mask = split(list, &[' ', ','])
            .filter_map(super::input_flags::mouse_name_mask)
            .fold(0, |all, bits| all | bits);
        let names = super::input_flags::click_names(mask);
        node.set_names("RegisterForClicks", names.iter().map(String::as_str))?;
    }
    for (tag, setter) in FONT_STYLES {
        for font in el
            .children
            .iter()
            .filter(|c| c.tag.eq_ignore_ascii_case(tag))
        {
            let named = |attr: &str| font.attr(attr).filter(|name| !name.is_empty());
            let (Some(style), None) = (named("style"), named("inherits")) else {
                continue;
            };
            let object = lua.globals().get::<Value>(style)?;
            if !object.is_nil() {
                node.set(setter, object)?;
            }
        }
    }
    if let Some(on) = el.attr("obeyStepOnDrag").map(string_to_bool) {
        node.set("SetObeyStepOnDrag", on)?;
    }
    // A page count out of the int32 range is none.
    if let Some(steps) = el.attr("stepsPerPage").map(super::xml::strtod) {
        let fits = steps > -2_147_483_649.0 && steps < 2_147_483_648.0;
        node.set("SetStepsPerPage", if fits { steps } else { 0.0 })?;
    }
    if let Some(style) = node
        .attr("fillStyle")
        .filter(|style| FILL_STYLES.iter().any(|s| style.eq_ignore_ascii_case(s)))
    {
        node.set("SetFillStyle", style)?;
    }
    if super::extra_scripts::is_scene(lua, frame) {
        super::model_scene::after_node(&node)?;
    }
    Ok(())
}
