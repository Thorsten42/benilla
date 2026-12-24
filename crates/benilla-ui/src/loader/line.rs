//! A ClassicAPI client's `<Line>` in a layer: built as a texture and then made a line, which the
//! `thickness`, `<StartAnchor>` and `<EndAnchor>` of its nodes place. `CreateLine` takes the same
//! from its template, without a warning.
//!
//! Follows ClassicAPI's `texture/Line.cpp` and `xml/Layers.cpp`.

use mlua::{Lua, Table};

use super::{children_named, Loader};
use crate::framexml::{resolve_name, Element};
use crate::layout::{Len, Point};
use crate::script::binding_abi::s_str_to_float;
use crate::script::object::anchor_args::resolve_xml_relative_to;
use crate::script::object::{decode_id, point_from_str};
use crate::script::pfui_host::line::{self, End};
use crate::script::pfui_host::xml::relative_key;
use crate::script::region::region_handle_of;

/// Load onto a line what template `name` says of lines.
pub(crate) fn apply_template(lua: &Lua, line: &Table, name: &str) -> mlua::Result<()> {
    let mut loader = Loader::bare(lua);
    let node = loader.model().framexml_templates.borrow().shared(name);
    let parent_name = crate::script::region_parent_name(lua, line);
    match node {
        Some(node) => loader.line_nodes(&node, line, &parent_name),
        None => Ok(()),
    }
}

impl Loader<'_> {
    /// Make the texture built from `node` a line, an end no node places at its corner of the frame.
    pub(super) fn load_line(
        &mut self,
        node: &Element,
        line: &Table,
        parent_name: &str,
    ) -> mlua::Result<()> {
        line::make(self.lua, line)?;
        self.line_nodes(node, line, parent_name)?;
        line::place_the_rest(self.lua, line)
    }

    fn line_nodes(&mut self, node: &Element, line: &Table, parent_name: &str) -> mlua::Result<()> {
        let inherited = self.listed_levels(node);
        for node in inherited.iter().map(|t| &**t).chain([node]) {
            if let Some(thickness) = node.attr("thickness").filter(|v| !v.is_empty()) {
                line::set_thickness(self.lua, line, s_str_to_float(thickness) as f32)?;
            }
            for (tag, end) in [("StartAnchor", End::Start), ("EndAnchor", End::End)] {
                if let Some(anchor) = children_named(node, tag).next() {
                    self.line_anchor(anchor, line, end, parent_name)?;
                }
            }
        }
        Ok(())
    }

    /// One end from its anchor's attributes: `relativePoint`, else `point`, of what `relativeKey` or
    /// `relativeTo` names, else of the frame. An anchor that names both, something that is not there
    /// or no point leaves the end as it was.
    fn line_anchor(
        &mut self,
        anchor: &Element,
        line: &Table,
        end: End,
        parent_name: &str,
    ) -> mlua::Result<()> {
        let attr = |name: &str| anchor.attr(name).filter(|v| !v.is_empty());
        let name = self.object_name(line);
        let (key, to) = (attr("relativeKey"), attr("relativeTo"));
        if key.is_some() && to.is_some() {
            self.status_warning(format!(
                "{name}: has relativeTo AND relativeKey (bad dog, no biscuit!)"
            ));
            return Ok(());
        }
        let point = attr("point").map_or(Some(Point::TopLeft), point_from_str);
        let Some(point) = point else {
            return Ok(());
        };
        let on = attr("relativePoint").map_or(Some(point), point_from_str);
        let Some(on) = on else {
            return Ok(());
        };
        let rh = region_handle_of(self.lua, line)?;
        let target = match (key, to) {
            (Some(key), _) => match relative_key(self.lua, line, key) {
                Some(object) if self.is_placed(&object) => Some(object),
                // An object of the layer's own, such as an animation, has its class for a metatable.
                Some(object) if object.metatable().is_some() => {
                    let line = format!("{name}: Attempt to anchor to non-region: {key}");
                    self.status_warning(line);
                    return Ok(());
                }
                _ => {
                    self.status_warning(format!("{name}: Couldn't find relative key: {key}"));
                    return Ok(());
                }
            },
            (None, Some(to)) => {
                let found = resolve_xml_relative_to(self.lua, &resolve_name(to, parent_name));
                if found.is_none() {
                    self.status_warning(format!("{name}: Couldn't find relative frame: {to}"));
                    return Ok(());
                }
                found
            }
            (None, None) => None,
        };
        let target = target.map(|object| decode_id(&object)).transpose()?;
        let (me, target) = {
            let mut model = self.model();
            let owner = model.arena.region(rh).map(|r| r.owner);
            let owner = owner.map(|h| model.frame_id(h));
            (model.region_id(rh), target.or(owner))
        };
        let Some(target) = target else {
            return Ok(());
        };
        if target == me {
            let to = key.or(to).unwrap_or_default();
            self.status_warning(format!("{name}: anchored to itself: {to}"));
            return Ok(());
        }
        // The offset's own element, else the anchor where it is written as one.
        let own = || {
            let child = |tag: &str| children_named(anchor, tag).next().is_some();
            attr("x").or(attr("y")).is_some() || child("AbsDimension") || child("RelDimension")
        };
        let offset = children_named(anchor, "Offset")
            .next()
            .or_else(|| own().then_some(anchor));
        let by = offset.map_or([Len::Script(0.0); 2], |el| self.dimension(el).v);
        line::place(&mut self.model(), rh, end, target, on, by);
        Ok(())
    }

    /// Whether an object is a frame or a region.
    fn is_placed(&self, object: &Table) -> bool {
        let model = self.model();
        decode_id(object).is_ok_and(|id| {
            model.id_to_frame.contains_key(&id) || model.id_to_region.contains_key(&id)
        })
    }
}
