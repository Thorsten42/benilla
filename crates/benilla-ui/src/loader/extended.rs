//! What the loader adds around the engine's own load of a node in a ClassicAPI client: the node's
//! further attributes behind each half of a frame's and behind a region's, and what comes ahead of
//! a region's first node and behind its last. In a VM without the extension each does nothing.

use mlua::Table;

use super::{Levels, Loader};
use crate::framexml::Element;
use crate::script::pfui_host::{frame_attributes, region_attributes, source_location, xml};

impl Loader<'_> {
    fn extended(&mut self, dbg: &str, done: mlua::Result<()>) {
        if let Err(e) = done {
            self.report.fault(format!("{dbg}: {e}"));
        }
    }

    /// Behind the part of a frame's node every type shares.
    pub(super) fn extended_base(&mut self, node: &Element, frame: &Table, dbg: &str) {
        let done = frame_attributes::after_base(self.lua, node, frame);
        self.extended(dbg, done);
        self.apply_animations(node, frame, dbg);
    }

    /// Behind the part that is the frame's type's.
    pub(super) fn extended_type(&mut self, node: &Element, frame: &Table, dbg: &str) {
        let done = frame_attributes::after_type(self.lua, node, frame);
        self.extended(dbg, done);
    }

    /// Ahead of a region's first node: where its element `raw` stands, and the `mixin=` of each
    /// level, so that all its load reads has them.
    pub(super) fn extended_region(
        &mut self,
        levels: &Levels,
        raw: &Element,
        region: &Table,
        dbg: &str,
    ) {
        let file = self.status_path(&self.path);
        source_location::region_node(self.lua, region, raw, &file);
        let done = xml::apply_mixins(self.lua, levels, region);
        self.extended(dbg, done);
    }

    /// Behind the engine's load of one of a region's nodes.
    pub(super) fn extended_region_node(&mut self, node: &Element, region: &Table, dbg: &str) {
        let done = region_attributes::after_node(self.lua, node, region);
        self.extended(dbg, done);
        self.apply_animations(node, region, dbg);
    }

    /// Behind a region's last node, ahead of the anchors it is given for having none.
    pub(super) fn extended_region_loaded(&mut self, levels: &Levels, region: &Table, dbg: &str) {
        let done = region_attributes::loaded(self.lua, levels, region);
        self.extended(dbg, done);
    }
}
