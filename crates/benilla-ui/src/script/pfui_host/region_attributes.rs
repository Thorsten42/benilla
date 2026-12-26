//! What a ClassicAPI client reads on a texture's or a font string's node beyond 1.12's attributes,
//! each node's in turn behind the engine's own load of it, a template's ahead of the element's, for
//! every region an XML builds, a button's label and state textures included:
//!
//! - `<KeyValues>`, `parentKey` and `parentArray`, `alpha`, `ignoreParentAlpha`, `<Scripts>`;
//! - a font string's `wordwrap`, `indented`, `bytes`, `degrees` and `radians`;
//! - a texture's `rotation`, `hWrapMode` and `vWrapMode`, `horizTile` and `vertTile`, `mask`,
//!   `atlas` with `useAtlasSize` and the node's `<Color>` as its tint, `<RadialProgressBar>`, and
//!   `desaturated`.
//!
//! Each goes through the method of the region's type, past a mixin's of the same name.
//!
//! Follows ClassicAPI's `xml/TypeLoad.cpp`, `xml/NativeSetters.cpp`, `fontstring/WordWrap.cpp`,
//! `fontstring/IndentedWordWrap.cpp`, `texture/Transform.cpp`, `texture/Wrap.cpp`,
//! `texture/Tile.cpp`, `texture/Atlas.cpp`, `texture/Radial.cpp`, `frame/IgnoreParentAlpha.cpp`,
//! `frame/RegionScripts.cpp`.

use mlua::{Lua, Table, Value};

use super::own_methods::{self, Node};
use super::xml::{active, apply_key_values, attr_handler, warn};
use super::{handler_names, radial, region_input, tiling};
use crate::framexml::Element;
use crate::script::binding_abi::{name_of, s_str_to_float};
use crate::script::region::region_handle_of;
use crate::script::Model;
use crate::strings::string_to_bool;
use crate::widget::{RegionHandle, RegionKind};

const TEXT_FLAGS: [(&str, &str); 2] = [
    ("wordwrap", "SetWordWrap"),
    ("indented", "SetIndentedWordWrap"),
];

const TILES: [(&str, &str); 2] = [("horizTile", "SetHorizTile"), ("vertTile", "SetVertTile")];

/// Behind the engine's load of one node of `region`.
pub(crate) fn after_node(lua: &Lua, el: &Element, region: &Table) -> mlua::Result<()> {
    if !active(lua) {
        return Ok(());
    }
    let node = Node::new(lua, el, region);
    let rh = region_handle_of(lua, region)?;
    let font_string = lua
        .app_data_ref::<Model>()
        .expect("model")
        .arena
        .region(rh)
        .is_some_and(|r| r.kind == RegionKind::FontString);
    // Either may raise from a table's `__newindex`, which must not cost the region the rest.
    let keyed = el
        .children
        .iter()
        .filter(|child| child.tag.eq_ignore_ascii_case("KeyValues"))
        .try_for_each(|list| apply_key_values(lua, list, region));
    let linked = super::frame_attributes::link_to_parent(lua, el, region);
    // As the frame loader converts its own `alpha`: clamped, NaN to 0, and cut to a byte.
    if let Some(alpha) = node.attr("alpha").map(s_str_to_float) {
        let alpha = if alpha > 0.0 { alpha.min(1.0) } else { 0.0 };
        node.set("SetAlpha", f64::from((alpha * 255.0) as u8) / 255.0)?;
    }
    node.set_flags(&[("ignoreParentAlpha", "SetIgnoreParentAlpha")])?;
    if font_string {
        node.text(rh)?;
    } else {
        node.picture(rh)?;
    }
    node.scripts(rh)?;
    keyed.and(linked)
}

/// Behind the last of a region's nodes: a texture's `desaturated`, the last node's that has one, an
/// empty one off; then the region's `OnLoad`.
///
/// Deviation: a template's `desaturated` holds for an element with a `file` of its own, as 4.3.4's
/// flag does, because ClassicAPI sets it at the template's node and 1.12 clears the grey as the
/// element's file loads (`0x7702c0`).
pub(crate) fn loaded<'a>(
    lua: &Lua,
    nodes: impl IntoIterator<Item = &'a Element>,
    region: &Table,
) -> mlua::Result<()> {
    if !active(lua) {
        return Ok(());
    }
    let nodes = nodes.into_iter();
    if let Some((node, grey)) = nodes
        .filter_map(|el| Some((el, el.attr("desaturated")?)))
        .last()
    {
        Node::new(lua, node, region).set("SetDesaturated", string_to_bool(grey))?;
    }
    region_input::run_on_load(lua, region_handle_of(lua, region)?);
    Ok(())
}

impl Node<'_> {
    fn float(&self, attr: &str) -> Option<f64> {
        self.attr(attr).map(s_str_to_float)
    }

    fn text(&self, rh: RegionHandle) -> mlua::Result<()> {
        self.set_flags(&TEXT_FLAGS)?;
        // `bytes`, the text size `GetFieldSize` answers.
        if let Some(bytes) = self.el.attr("bytes").and_then(|b| b.trim().parse().ok()) {
            let bytes: i64 = bytes;
            let bytes = bytes.clamp(0, i64::from(u32::MAX)) as u32;
            super::text_metrics::set_field_size(self.lua, rh, bytes);
        }
        let degrees = self.float("degrees").map(f64::to_radians);
        match self.float("radians").or(degrees) {
            Some(angle) => self.set("SetRotation", angle),
            None => Ok(()),
        }
    }

    fn picture(&self, rh: RegionHandle) -> mlua::Result<()> {
        if let Some(degrees) = self.float("rotation") {
            self.set("SetRotation", degrees.to_radians())?;
        }
        self.wrap(rh)?;
        if let Some(mask) = self.attr("mask") {
            self.set("SetMask", mask)?;
        }
        self.radial_bars()?;
        self.atlas()
    }

    /// Each `<RadialProgressBar>` turns the bar on and sets the values it gives.
    fn radial_bars(&self) -> mlua::Result<()> {
        let nodes = self.el.children.iter();
        for bar in nodes.filter(|child| child.tag.eq_ignore_ascii_case("RadialProgressBar")) {
            let given = |attr: &str| bar.attr(attr).filter(|value| !value.is_empty());
            let share =
                |attr: &str| given(attr).map(|v| (s_str_to_float(v) as f32).clamp(0.0, 1.0));
            radial::turn_on(self.lua, self.object, |state| {
                state.percent = share("barFillPercent").unwrap_or(state.percent);
                state.start = share("startOffset").unwrap_or(state.start);
                state.end = share("endOffset").unwrap_or(state.end);
                state.feather = share("feather").unwrap_or(state.feather);
                state.reverse = given("reverse").map_or(state.reverse, string_to_bool);
            })?;
        }
        Ok(())
    }

    /// The wrap modes and tiled axes, a node leaving the axis it does not name as the one before set
    /// it. A node whose `<TexCoords>` cut a tiled axis is 4.3.4's error, and the coordinates go back
    /// to the whole image.
    fn wrap(&self, rh: RegionHandle) -> mlua::Result<()> {
        let mode = |attr: &str| {
            self.attr(attr)
                .map(|name| wrap_mode(self.lua, name, &self.el.tag))
        };
        tiling::modes_from_xml(self.lua, rh, [mode("hWrapMode"), mode("vWrapMode")]);
        self.set_flags(&TILES)?;
        let Some(tile) = tile_conflict(self.el, tiling::tiled(self.lua, rh)) else {
            return Ok(());
        };
        let name = name_of(self.lua, self.object);
        let line = format!("Texture {name}: Invalid TexCoords value ({tile} is on)");
        warn(self.lua, line);
        self.set("SetTexCoord", (0.0, 1.0, 0.0, 1.0))
    }

    /// `atlas`, a name no atlas has leaving the texture as it was. The engine filled the texture with
    /// the node's `<Color>` before the atlas took its place, so the last one tints the atlas, with
    /// the alpha the node's own `alpha` set.
    fn atlas(&self) -> mlua::Result<()> {
        let Some(atlas) = self.attr("atlas") else {
            return Ok(());
        };
        self.set("SetAtlas", (atlas, self.el.attr_bool("useAtlasSize")))?;
        let shown: Value = own_methods::call(self.lua, self.object, "GetAtlas", ())?;
        let mut colors = self.el.children.iter().rev();
        let Some(color) = colors.find(|c| c.tag.eq_ignore_ascii_case("Color")) else {
            return Ok(());
        };
        if shown.is_nil() {
            return Ok(());
        }
        let (r, g, b, mut a) = crate::loader::color_of(color).fractions();
        if self.attr("alpha").is_some() {
            a = own_methods::call(self.lua, self.object, "GetAlpha", ())?;
        }
        self.set("SetVertexColor", (r, g, b, a))
    }

    /// The node's first `<Scripts>`: the input its handlers ask for turned on, then each handler from
    /// `function=`, `method=` or its body; a name that is no function leaves the handler there was.
    fn scripts(&self, rh: RegionHandle) -> mlua::Result<()> {
        let (lua, region) = (self.lua, self.object);
        let mut children = self.el.children.iter();
        let Some(scripts) = children.find(|c| c.tag.eq_ignore_ascii_case("Scripts")) else {
            return Ok(());
        };
        let enables: Vec<(String, bool)> = scripts
            .children
            .iter()
            .map(|e| {
                let on = e.attr("autoEnableInput").is_none_or(string_to_bool);
                (e.tag.clone(), on)
            })
            .collect();
        region_input::auto_enable(lua, rh, &enables);
        for e in &scripts.children {
            let known: Value = own_methods::call(lua, region, "HasScript", e.tag.as_str())?;
            if known.is_nil() {
                continue;
            }
            let named = |attr: &str| e.attr(attr).is_some_and(|name| !name.is_empty());
            let func = if named("function") || named("method") {
                match attr_handler(lua, e, region) {
                    Some(func) => func,
                    None => continue,
                }
            } else if e.body.is_empty() {
                continue;
            } else {
                match handler_names::compile(lua, e, &name_of(lua, region)) {
                    Ok(func) => {
                        crate::script::taint::tag_for_load(lua, &func);
                        func
                    }
                    Err(_) => crate::script::object::broken_handler(lua)?,
                }
            };
            self.set("SetScript", (e.tag.as_str(), func))?;
        }
        Ok(())
    }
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
fn tile_conflict(el: &Element, tiled: [bool; 2]) -> Option<&'static str> {
    let off = |coords: &Element, edge: &str, whole: f64| {
        let edge = coords.attr(edge).filter(|v| !v.is_empty());
        edge.is_some_and(|v| s_str_to_float(v) != whole)
    };
    el.children
        .iter()
        .filter(|child| child.tag.eq_ignore_ascii_case("TexCoords"))
        .find_map(|coords| {
            if tiled[0] && (off(coords, "left", 0.0) || off(coords, "right", 1.0)) {
                Some("horizTile")
            } else if tiled[1] && (off(coords, "top", 0.0) || off(coords, "bottom", 1.0)) {
                Some("vertTile")
            } else {
                None
            }
        })
}
