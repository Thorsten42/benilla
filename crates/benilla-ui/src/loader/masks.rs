//! The `<MaskedTextures>` of a ClassicAPI client's `<MaskTexture>`s: the textures each mask cuts,
//! bound once the whole `<Layers>` is built, so that a mask can name a texture of a later layer. A
//! template's bind ahead of the element's own.
//!
//! Follows ClassicAPI's `xml/Layers.cpp`.

use mlua::{Lua, Table, Value};

use super::{children_named, Loader};
use crate::framexml::{resolve_name, Element};
use crate::script::object::decode_id;
use crate::script::pfui_host::{mask, own_methods};
use crate::script::region::region_handle_of;
use crate::widget::{RegionHandle, RegionKind};

impl Loader<'_> {
    pub(super) fn bind_masks(
        &mut self,
        masks: &[(Table, &Element)],
        frame: &Table,
        parent_name: &str,
    ) {
        for (object, node) in masks {
            let Ok(rh) = region_handle_of(self.lua, object) else {
                continue;
            };
            let inherited = self.listed_levels(node);
            let nodes = inherited.iter().map(|t| &**t).chain([*node]);
            for list in nodes.flat_map(|node| children_named(node, "MaskedTextures")) {
                for entry in &list.children {
                    if entry.tag.eq_ignore_ascii_case("MaskedTexture") {
                        self.bind_masked(entry, (object, rh), frame, parent_name);
                    } else {
                        self.unknown_child_node(frame, &list.tag, &entry.tag);
                    }
                }
            }
        }
    }

    /// One `<MaskedTexture>`: `target`, a global name whose leading `$parent` is the frame's, before
    /// `childKey`, a path from the frame.
    fn bind_masked(
        &mut self,
        entry: &Element,
        (object, rh): (&Table, RegionHandle),
        frame: &Table,
        parent_name: &str,
    ) {
        let attr = |name: &str| entry.attr(name).filter(|v| !v.is_empty());
        let (found, missing) = if let Some(target) = attr("target") {
            let name = resolve_name(target, parent_name);
            let found = self.lua.globals().get::<Value>(name).ok();
            (found, format!("texture to be masked {target}"))
        } else if let Some(key) = attr("childKey") {
            let found = child(self.lua, frame, key);
            (found, format!("child texture to be masked {key}"))
        } else {
            return;
        };
        let Some((texture, masked)) = found.and_then(|found| self.texture_of(found)) else {
            let name = self.object_name(object);
            self.status_warning(format!("Texture {name}: Can't find {missing}"));
            return;
        };
        let room = mask::add(&mut self.model(), masked, rh);
        if !room {
            let name = self.object_name(&texture);
            self.status_warning(format!("{name}:AddMaskTexture(): {}", mask::FULL));
        }
    }

    /// A texture's object and its handle; nothing for any other value.
    fn texture_of(&self, value: Value) -> Option<(Table, RegionHandle)> {
        let Value::Table(object) = value else {
            return None;
        };
        let id = decode_id(&object).ok()?;
        let model = self.model();
        let rh = *model.id_to_region.get(&id)?;
        let texture = model.arena.region(rh)?.kind == RegionKind::Texture;
        texture.then_some((object, rh))
    }
}

/// What a path of keys, joined by dots, leads to from a frame. A `$parent` part steps up to the
/// parent; the last one is always a key.
fn child(lua: &Lua, frame: &Table, path: &str) -> Option<Value> {
    let mut at = frame.clone();
    let mut parts = path.split('.').peekable();
    while let Some(part) = parts.next() {
        let last = parts.peek().is_none();
        let up = part.eq_ignore_ascii_case("$parent");
        if part.is_empty() || (up && last) {
            return None;
        }
        let next: Value = if up {
            own_methods::call(lua, &at, "GetParent", ()).ok()?
        } else {
            at.get(part).ok()?
        };
        match next {
            next if last => return Some(next),
            Value::Table(object) => at = object,
            _ => return None,
        }
    }
    None
}
