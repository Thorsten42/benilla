//! `REGION:GetSourceLocation()`: where a frame, texture or font string was made, as `"file:line"`:
//! the script line of the `CreateFrame`, `CreateTexture` or `CreateFontString` call, or the XML
//! file and opening-tag line of its element.
//!
//! A frame takes the location once, at its first node: the innermost open `CreateFrame` call's
//! when no XML file has been opened since that call began (its template's frames included), else
//! its own element's. A texture or font string takes its own element's, overriding the script
//! line of the loader's create call; one a script makes takes its template's element when it has
//! one, else the calling line. A region with none answers for its frame; a frame only for itself.
//!
//! The calling line is the nearest Lua level above the running function that is not in a file
//! `AddSourceLocationExclude` named, preferring a level loaded from a file (`@` chunk names) to
//! one compiled from a string, with the chunk name as `luaO_chunkid` writes it into 256 bytes.
//!
//! Follows ClassicAPI's `frame/SourceLocation.cpp`.

use std::collections::HashMap;

use mlua::{Lua, Table, Value};

use crate::framexml::Element;
use crate::script::Model;
use crate::widget::{FrameHandle, RegionHandle};

/// The records and the open calls, in their own `app_data` slot: present once the layer
/// installed, so a VM without it records nothing.
#[derive(Default)]
pub(crate) struct SourceLocations {
    frames: HashMap<FrameHandle, String>,
    regions: HashMap<RegionHandle, String>,
    /// The open script `CreateFrame` calls, innermost last: the caller's location and the XML
    /// depth when the call began.
    scopes: Vec<(Option<String>, u32)>,
    /// XML documents being loaded, nested by `<Include>` and by loads an `OnLoad` starts.
    xml_depth: u32,
}

/// Registry key of the `AddSourceLocationExclude` list (`engine.lua`'s, names in insertion
/// order).
const EXCLUDES: &str = "benilla.pfui.source_excludes";

/// Whether `source` (a chunk name) is in a file the excludes name: the part after the last
/// separator, without case.
fn excluded(excludes: &[String], source: &str) -> bool {
    if excludes.is_empty() {
        return false;
    }
    let name = source.rsplit(['\\', '/']).next().unwrap_or(source);
    excludes.iter().any(|e| e.eq_ignore_ascii_case(name))
}

fn excludes(lua: &Lua) -> Vec<String> {
    let Ok(Some(list)) = lua.named_registry_value::<Option<Table>>(EXCLUDES) else {
        return Vec::new();
    };
    list.sequence_values::<String>().flatten().collect()
}

/// `CaptureCaller`: `"file:line"` of the calling script, as the module doc says; `None` with no
/// Lua level on the stack.
pub(crate) fn caller(lua: &Lua) -> Option<String> {
    let excludes = excludes(lua);
    let mut nearest = None;
    for level in 0..32 {
        let Some(step) = lua.inspect_stack(level, |debug| {
            let line = debug.curr_line();
            if line <= 0 {
                return None;
            }
            let source = debug.source().source?.into_owned();
            Some((source, line))
        }) else {
            break;
        };
        let Some((source, line)) = step else {
            continue;
        };
        if excluded(&excludes, &source) {
            continue;
        }
        let name = String::from_utf8_lossy(&mlua::benilla_lua::chunkid_n(source.as_bytes(), 256))
            .into_owned();
        let at = format!("{name}:{line}");
        if source.starts_with('@') {
            return Some(at);
        }
        nearest.get_or_insert(at);
    }
    nearest
}

/// An open script `CreateFrame` call; it closes when dropped.
pub(crate) struct Scope<'a> {
    lua: &'a Lua,
}

impl Drop for Scope<'_> {
    fn drop(&mut self) {
        if let Some(mut s) = self.lua.app_data_mut::<SourceLocations>() {
            s.scopes.pop();
        }
    }
}

/// Open a script `CreateFrame` call (ClassicAPI's `LuaScope`), unless the XML loader is the one
/// calling (`Model::xml_creating`).
pub(crate) fn create_frame_scope(lua: &Lua) -> Option<Scope<'_>> {
    let depth = lua.app_data_ref::<SourceLocations>()?.xml_depth;
    if lua.app_data_ref::<Model>().is_some_and(|m| m.xml_creating) {
        return None;
    }
    let at = caller(lua);
    lua.app_data_mut::<SourceLocations>()?
        .scopes
        .push((at, depth));
    Some(Scope { lua })
}

/// The innermost open call's location, when the frames being built are its own.
fn from_scope(s: &SourceLocations) -> Option<String> {
    let (at, depth) = s.scopes.last()?;
    (*depth == s.xml_depth).then(|| at.clone()).flatten()
}

/// One XML document starts (`true`) or ends loading.
pub(crate) fn xml_document(lua: &Lua, entering: bool) {
    if let Some(mut s) = lua.app_data_mut::<SourceLocations>() {
        if entering {
            s.xml_depth += 1;
        } else {
            s.xml_depth = s.xml_depth.saturating_sub(1);
        }
    }
}

fn frame_of(lua: &Lua, wrapper: &Table) -> Option<FrameHandle> {
    let id = crate::script::object::decode_id(wrapper).ok()?;
    lua.app_data_ref::<Model>()?.id_to_frame.get(&id).copied()
}

fn region_of(lua: &Lua, wrapper: &Table) -> Option<RegionHandle> {
    let id = crate::script::object::decode_id(wrapper).ok()?;
    lua.app_data_ref::<Model>()?.id_to_region.get(&id).copied()
}

/// A frame's first node (`OnFrameNode`): the open call's location when it is the call's, else
/// `element`'s (`file` the document being loaded, for an element that names none). Kept once set.
pub(crate) fn frame_node(lua: &Lua, wrapper: &Table, element: Option<&Element>, file: &str) {
    let Some(h) = frame_of(lua, wrapper) else {
        return;
    };
    let Some(mut s) = lua.app_data_mut::<SourceLocations>() else {
        return;
    };
    if s.frames.contains_key(&h) {
        return;
    }
    if let Some(at) = from_scope(&s).or_else(|| element.and_then(|e| e.location(file))) {
        s.frames.insert(h, at);
    }
}

/// A texture's or font string's own element (`OnRegionNode`), which wins over any earlier
/// record.
pub(crate) fn region_node(lua: &Lua, wrapper: &Table, element: &Element, file: &str) {
    let Some(h) = region_of(lua, wrapper) else {
        return;
    };
    let Some(at) = element.location(file) else {
        return;
    };
    if let Some(mut s) = lua.app_data_mut::<SourceLocations>() {
        s.regions.insert(h, at);
    }
}

/// A script `CreateTexture` / `CreateFontString`: its template's element when it names a
/// registered one, else the calling line.
pub(crate) fn script_region(lua: &Lua, wrapper: &Table, template: Option<&str>) {
    if lua.app_data_ref::<SourceLocations>().is_none() {
        return;
    }
    let Some(h) = region_of(lua, wrapper) else {
        return;
    };
    let from_template = template.and_then(|names| {
        let model = lua.app_data_ref::<Model>()?;
        let templates = model.framexml_templates.borrow();
        names
            .split(',')
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .find_map(|n| templates.get(n).and_then(|el| el.location("")))
    });
    let Some(at) = from_template.or_else(|| caller(lua)) else {
        return;
    };
    if let Some(mut s) = lua.app_data_mut::<SourceLocations>() {
        s.regions.entry(h).or_insert(at);
    }
}

/// `Frame::SourceLocation::Get`: the object's record, a region's frame's when it has none.
pub(crate) fn location_of(lua: &Lua, wrapper: &Table) -> Option<String> {
    let id = crate::script::object::decode_id(wrapper).ok()?;
    let model = lua.app_data_ref::<Model>()?;
    let s = lua.app_data_ref::<SourceLocations>()?;
    if let Some(&h) = model.id_to_frame.get(&id) {
        return s.frames.get(&h).cloned();
    }
    let rh = *model.id_to_region.get(&id)?;
    if let Some(at) = s.regions.get(&rh) {
        return Some(at.clone());
    }
    let owner = model.arena.region(rh)?.owner;
    s.frames.get(&owner).cloned()
}

/// Install the records and `GetSourceLocation` on every region kind's method table; `excludes`
/// is `AddSourceLocationExclude`'s list.
pub fn install(lua: &Lua, excludes: Table) -> mlua::Result<()> {
    lua.set_app_data(SourceLocations::default());
    lua.set_named_registry_value(EXCLUDES, excludes)?;
    let get = lua.create_function(|lua, this: Value| {
        let Value::Table(this) = this else {
            return Ok(None);
        };
        Ok(location_of(lua, &this))
    })?;
    for registry in [
        "__benilla_frame_methods",
        "__benilla_texture_methods",
        "__benilla_fontstring_methods",
        "__benilla_title_methods",
        "__benilla_region_methods",
    ] {
        let methods: Table = lua.named_registry_value(registry)?;
        if methods.raw_get::<Value>("GetSourceLocation")?.is_nil() {
            methods.raw_set("GetSourceLocation", get.clone())?;
        }
    }
    Ok(())
}
