//! ClassicAPI's `<Animations>`: the `<AnimationGroup>` elements of a frame, texture or font string,
//! each with its animations and a path's control points, and the templates
//! `CreateAnimationGroup`, `CreateAnimation` and `CreateControlPoint` name. This side walks the
//! nodes and their `inherits`, and loads mixins, key values and scripts; what an attribute sets is
//! the animation classes' own (`benilla-pfui/src/animations.lua`), reached through the table
//! [`host`] makes.
//!
//! Follows ClassicAPI's `animation/Xml.cpp`.

use mlua::{Lua, Table, Value};

use crate::framexml::Element;
use crate::script::pfui_host::{own_methods, xml};

use super::{color_of, Loader};

/// The table both sides share: this side's `exists`, `load` and `warn`, and the classes'
/// functions the walk calls.
const REG_HOST: &str = "benilla.pfui.animation_xml";

/// Deeper than any real chain; stops a template that inherits itself (`xml/Mixin.cpp`'s
/// `kMaxChainDepth`).
///
/// Deviation: ClassicAPI bounds only the mixins' walk, and a group or animation template that
/// inherits itself runs its loader out of stack. Reason: a crash is nothing to follow.
const MAX_CHAIN_DEPTH: usize = 32;

/// The attributes read with `atof`.
const FLOATS: [&str; 21] = [
    "offsetX",
    "offsetY",
    "degrees",
    "radians",
    "offsetU",
    "offsetV",
    "scaleX",
    "scaleY",
    "fromScaleX",
    "fromScaleY",
    "toScaleX",
    "toScaleY",
    "startDelay",
    "endDelay",
    "duration",
    "fromAlpha",
    "toAlpha",
    "fromPercent",
    "toPercent",
    "x",
    "y",
];

/// A flip book's attributes, read with `strtoul`, base 0.
const COUNTS: [&str; 5] = [
    "flipBookRows",
    "flipBookColumns",
    "flipBookFrames",
    "flipBookFrameWidth",
    "flipBookFrameHeight",
];

/// The elements of a group that are animations; any other is passed over.
const ANIMATIONS: [&str; 12] = [
    "Animation",
    "Translation",
    "Rotation",
    "Scale",
    "Alpha",
    "Path",
    "VertexColor",
    "FlipBook",
    "TextureCoordTranslation",
    "LineScale",
    "LineTranslation",
    "RadialProgress",
];

/// What a node is loaded onto.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Group,
    Animation,
    Point,
}

/// The shared table, with this side's functions in it; the classes add theirs as they load.
pub fn host(lua: &Lua) -> mlua::Result<Table> {
    let host = lua.create_table()?;
    host.set(
        "exists",
        lua.create_function(|lua, name: String| Ok(template(lua, &name).is_some()))?,
    )?;
    host.set(
        "warn",
        lua.create_function(|lua, line: String| {
            xml::warn(lua, line);
            Ok(())
        })?,
    )?;
    // load(kind, object, name): the template onto an object a script just made, warnings unsaid,
    // as the DLL loads it with no load status. A group and an animation end with their `OnLoad`.
    host.set(
        "load",
        lua.create_function(|lua, (kind, object, name): (String, Table, String)| {
            let Some(node) = template(lua, &name) else {
                return Ok(());
            };
            let kind = match kind.as_str() {
                "group" => Kind::Group,
                "animation" => Kind::Animation,
                _ => Kind::Point,
            };
            let mut loader = Loader::bare(lua);
            let mut walk = Walk {
                host: lua.named_registry_value(REG_HOST)?,
                dbg: format!("animation template \"{name}\""),
                quiet: true,
            };
            walk.load(&mut loader, kind, &object, &node)?;
            for error in loader.report.errors {
                crate::script::pfui_host::report_error(lua, error);
            }
            Ok(())
        })?,
    )?;
    lua.set_named_registry_value(REG_HOST, &host)?;
    Ok(host)
}

fn template(lua: &Lua, name: &str) -> Option<Element> {
    let model = lua
        .app_data_ref::<crate::script::Model>()
        .expect("model app_data");
    let templates = model.framexml_templates.borrow();
    templates.get(name).cloned()
}

fn child<'a>(node: &'a Element, tag: &str) -> Option<&'a Element> {
    node.children
        .iter()
        .find(|c| c.tag.eq_ignore_ascii_case(tag))
}

fn attr<'a>(node: &'a Element, name: &str) -> Option<&'a str> {
    node.attr(name).filter(|v| !v.is_empty())
}

/// C's `atoi`.
fn atoi(text: &str) -> i64 {
    let text = text.trim_start();
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let value = leading(digits, 10).min(i64::from(i32::MAX) as u64) as i64;
    if negative {
        -value
    } else {
        value
    }
}

/// C's `strtoul` with base 0: `0x` is hexadecimal, a leading 0 octal; past 32 bits the largest.
fn strtoul(text: &str) -> u32 {
    let text = text.trim_start();
    let (negative, text) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .filter(|t| t.starts_with(|c: char| c.is_ascii_hexdigit()));
    let value = match hex {
        Some(digits) => leading(digits, 16),
        None if text.starts_with('0') => leading(text, 8),
        None => leading(text, 10),
    };
    let value = u32::try_from(value).unwrap_or(u32::MAX);
    if negative {
        value.wrapping_neg()
    } else {
        value
    }
}

/// The digits `text` starts with, in `base`; 0 for none, the largest when they overflow.
fn leading(text: &str, base: u32) -> u64 {
    text.chars()
        .map_while(|c| c.to_digit(base))
        .fold(0u64, |sum, digit| {
            sum.saturating_mul(u64::from(base))
                .saturating_add(u64::from(digit))
        })
}

impl Loader<'_> {
    /// `LoadAnimations`: the first `<Animations>` of one node of `region`'s load, a template's
    /// node before the element's own.
    pub(super) fn apply_animations(&mut self, node: &Element, region: &Table, dbg: &str) {
        if !xml::active(self.lua) {
            return;
        }
        let Some(list) = child(node, "Animations") else {
            return;
        };
        if let Err(e) = self.animation_groups(list, region, dbg) {
            self.report.fault(format!("{dbg}: Animations: {e}"));
        }
    }

    /// `LoadScripts`: the first `<Scripts>` of a script object's node, an animation's or an actor's.
    /// A handler is from `function=`, else `method=`, else the body; one that names no function, or a
    /// script the class lacks, leaves what was set.
    pub(super) fn object_scripts(
        &mut self,
        node: &Element,
        object: &Table,
        dbg: &str,
    ) -> mlua::Result<()> {
        let Some(scripts) = child(node, "Scripts") else {
            return Ok(());
        };
        let owner = xml::display_name(object);
        for handler in &scripts.children {
            let known =
                own_methods::call::<Value>(self.lua, object, "HasScript", handler.tag.as_str())
                    .is_ok_and(|v| !v.is_nil());
            if !known {
                continue;
            }
            let bound = attr(handler, "function").is_some() || attr(handler, "method").is_some();
            let func = if bound {
                xml::attr_handler(self.lua, handler, object)
            } else {
                self.compile_handler(handler, &handler.tag, &owner, dbg)
            };
            if let Some(func) = func {
                let args = (handler.tag.as_str(), func);
                own_methods::call::<()>(self.lua, object, "SetScript", args)?;
            }
        }
        Ok(())
    }

    fn animation_groups(&mut self, list: &Element, region: &Table, dbg: &str) -> mlua::Result<()> {
        let Value::Table(host) = self.lua.named_registry_value::<Value>(REG_HOST)? else {
            return Ok(());
        };
        let mut walk = Walk {
            host,
            dbg: dbg.to_string(),
            quiet: false,
        };
        for node in &list.children {
            if !node.tag.eq_ignore_ascii_case("AnimationGroup") {
                continue;
            }
            let group: Table = walk
                .host
                .get::<mlua::Function>("newGroup")?
                .call((region.clone(), node.name()))?;
            walk.load(self, Kind::Group, &group, node)?;
        }
        Ok(())
    }
}

/// One load: the classes' side, the name its errors carry and whether warnings are dropped.
struct Walk {
    host: Table,
    dbg: String,
    quiet: bool,
}

impl Walk {
    fn call(&self, name: &str, args: impl mlua::IntoLuaMulti) -> mlua::Result<()> {
        self.host.get::<mlua::Function>(name)?.call(args)
    }

    /// The object's own node and all it inherits, then what ends its load.
    fn load(
        &mut self,
        loader: &mut Loader,
        kind: Kind,
        object: &Table,
        node: &Element,
    ) -> mlua::Result<()> {
        match kind {
            Kind::Group => {
                // The whole chain's mixins first, before any node's key values or scripts.
                let mut chain = vec![node.clone()];
                while chain.len() <= MAX_CHAIN_DEPTH {
                    let base = chain
                        .last()
                        .and_then(|n| attr(n, "inherits"))
                        .and_then(|name| template(loader.lua, name));
                    let Some(base) = base else { break };
                    chain.push(base);
                }
                xml::apply_mixins(loader.lua, chain.iter().rev(), object)?;
                self.group(loader, object, node, 0)?;
                self.call("loadedGroup", object.clone())
            }
            Kind::Animation => {
                self.animation(loader, object, node, 0)?;
                self.call("loadedAnimation", object.clone())
            }
            Kind::Point => self.point(loader, object, node, 0),
        }
    }

    /// The node `node` inherits, one name; a missing one is a warning.
    fn base(&self, loader: &Loader, node: &Element, depth: usize) -> Option<Element> {
        let name = attr(node, "inherits").filter(|_| depth < MAX_CHAIN_DEPTH)?;
        let base = template(loader.lua, name);
        if base.is_none() && !self.quiet {
            xml::warn(loader.lua, format!("Couldn't find inherited node: {name}"));
        }
        base
    }

    /// A node's attributes for the classes' side: each non-empty one by its lower-case name, the
    /// numbers read.
    fn attributes(&self, lua: &Lua, node: &Element) -> mlua::Result<Table> {
        let t = lua.create_table()?;
        t.set("quiet", self.quiet)?;
        for (name, _) in node.attrs() {
            if let Some(value) = attr(node, name) {
                t.set(name.to_ascii_lowercase(), value)?;
            }
        }
        let numbers = lua.create_table()?;
        for name in FLOATS {
            if let Some(value) = attr(node, name) {
                numbers.set(name, xml::strtod(value))?;
            }
        }
        for name in COUNTS {
            if let Some(value) = attr(node, name) {
                numbers.set(name, strtoul(value))?;
            }
        }
        if let Some(value) = attr(node, "order") {
            numbers.set("order", atoi(value))?;
        }
        t.set("numbers", numbers)?;
        Ok(t)
    }

    fn group(
        &mut self,
        loader: &mut Loader,
        group: &Table,
        node: &Element,
        depth: usize,
    ) -> mlua::Result<()> {
        if let Some(base) = self.base(loader, node, depth) {
            self.group(loader, group, &base, depth + 1)?;
        }
        let lua = loader.lua;
        let attributes = self.attributes(lua, node)?;
        if let Some(value) = attr(node, "setToFinalAlpha") {
            attributes.set("finalAlpha", crate::strings::string_to_bool(value))?;
        }
        self.call("group", (group.clone(), attributes))?;
        self.contents(loader, group, node)?;
        for child in &node.children {
            let known = ANIMATIONS
                .iter()
                .any(|tag| child.tag.eq_ignore_ascii_case(tag));
            if !known {
                continue;
            }
            let animation: Table = self.host.get::<mlua::Function>("newAnimation")?.call((
                group.clone(),
                child.tag.as_str(),
                child.name(),
            ))?;
            self.animation(loader, &animation, child, 0)?;
        }
        Ok(())
    }

    /// `LoadAnim`: the class's own values, then the inherited node, the shared attributes,
    /// scripts and key values, and last the class's reads that follow the base's.
    fn animation(
        &mut self,
        loader: &mut Loader,
        animation: &Table,
        node: &Element,
        depth: usize,
    ) -> mlua::Result<()> {
        let lua = loader.lua;
        let attributes = self.attributes(lua, node)?;
        self.call("classValues", (animation.clone(), attributes.clone()))?;
        if let Some(base) = self.base(loader, node, depth) {
            self.animation(loader, animation, &base, depth + 1)?;
        }
        self.call("animation", (animation.clone(), attributes.clone()))?;
        self.contents(loader, animation, node)?;
        if let Some(origin) = child(node, "Origin") {
            let t = lua.create_table()?;
            t.set("point", origin.attr("point"))?;
            if let Some(offset) = child(origin, "Offset") {
                let dimension = child(offset, "AbsDimension").unwrap_or(offset);
                for axis in ["x", "y"] {
                    if let Some(value) = attr(dimension, axis) {
                        t.set(axis, xml::strtod(value))?;
                    }
                }
            }
            attributes.set("origin", t)?;
        }
        for (tag, key) in [("StartColor", "startColor"), ("EndColor", "endColor")] {
            if let Some(color) = child(node, tag) {
                let c = color_of(color);
                attributes.set(key, vec![c.r, c.g, c.b, c.a])?;
            }
        }
        self.call("classEnds", (animation.clone(), attributes))?;
        let is_path: bool = self
            .host
            .get::<mlua::Function>("isPath")?
            .call(animation.clone())?;
        let Some(points) = child(node, "ControlPoints").filter(|_| is_path) else {
            return Ok(());
        };
        for child in &points.children {
            if !child.tag.eq_ignore_ascii_case("ControlPoint") {
                if !self.quiet {
                    let owner = xml::display_name(animation);
                    xml::warn(lua, format!("Path {owner}: Error loading Origin element"));
                }
                continue;
            }
            let point: Table = self
                .host
                .get::<mlua::Function>("newPoint")?
                .call((animation.clone(), child.name()))?;
            self.point(loader, &point, child, 0)?;
        }
        Ok(())
    }

    fn point(
        &mut self,
        loader: &mut Loader,
        point: &Table,
        node: &Element,
        depth: usize,
    ) -> mlua::Result<()> {
        if let Some(base) = self.base(loader, node, depth) {
            self.point(loader, point, &base, depth + 1)?;
        }
        let attributes = self.attributes(loader.lua, node)?;
        self.call("point", (point.clone(), attributes))
    }

    /// The first `<Scripts>` of a node, then its `<KeyValues>`.
    fn contents(
        &mut self,
        loader: &mut Loader,
        object: &Table,
        node: &Element,
    ) -> mlua::Result<()> {
        let lua = loader.lua;
        loader.object_scripts(node, object, &self.dbg)?;
        for key_values in node
            .children
            .iter()
            .filter(|c| c.tag.eq_ignore_ascii_case("KeyValues"))
        {
            xml::apply_key_values(lua, key_values, object)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{atoi, strtoul};

    #[test]
    fn whole_numbers_read_as_the_c_library_reads_them() {
        assert_eq!(atoi(" 12abc"), 12);
        assert_eq!(atoi("-3"), -3);
        assert_eq!(atoi("1e2"), 1);
        assert_eq!(atoi("x"), 0);
        assert_eq!(strtoul("0x10"), 16);
        assert_eq!(strtoul("010"), 8);
        assert_eq!(strtoul("0xg"), 0);
        assert_eq!(strtoul("99999999999"), u32::MAX);
        assert_eq!(strtoul("-1"), u32::MAX);
    }
}
