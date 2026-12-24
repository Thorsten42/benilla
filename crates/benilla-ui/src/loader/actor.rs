//! A ClassicAPI scene actor's `<Actor>` template, as `CreateActor` loads it: the named virtual
//! node and its `inherits` chain (one name per level, the most distant level first), each level's
//! mixins and key values, then the named level's own attributes and scripts. `OnLoad` is left for
//! the caller to run before the actor joins its scene.
//!
//! Follows ClassicAPI's `model/Scene.cpp` (`CreateActor`, `TemplateRecursive`) and
//! `model/SceneActor.cpp` (`Actor::LoadXml`).

use std::collections::HashSet;

use mlua::{Lua, Table};

use crate::framexml::Element;

use super::{LoadReport, Loader};

/// What `CreateActor`'s template argument resolved to.
pub enum ActorTemplate {
    /// No virtual node of that name: `Couldn't find inherited node "name"`.
    Missing,
    /// The `inherits` chain comes back to a node it passed: `Recursively inherited node "name"`.
    Recursive,
    /// The mixins, key values and keys are on the actor; the named node has the rest.
    Loaded(Element),
}

impl<'a> Loader<'a> {
    /// A loader of no document, for a template a script names: it reads no file.
    pub(super) fn bare(lua: &'a Lua) -> Self {
        fn no_files(_: &str) -> Option<Vec<u8>> {
            None
        }
        Loader {
            lua,
            files: &no_files,
            path: String::new(),
            status_root: "",
            report: LoadReport::default(),
            warned: HashSet::new(),
            late_relative_keys: Vec::new(),
            defining: false,
        }
    }
}

/// The template chain of `name`, the named node first; `Err(true)` for a cycle.
fn chain(lua: &Lua, name: &str) -> Result<Vec<Element>, bool> {
    let model = lua
        .app_data_ref::<crate::script::Model>()
        .expect("model app_data");
    let templates = model.framexml_templates.borrow();
    let first = templates.get(name).ok_or(false)?;
    let mut levels = vec![first.clone()];
    let mut seen: HashSet<String> = HashSet::from([name.to_ascii_lowercase()]);
    let mut node = first;
    while let Some(next) = node.attr("inherits").filter(|n| !n.is_empty()) {
        let Some(found) = templates.get(next) else {
            break;
        };
        if !seen.insert(next.to_ascii_lowercase()) {
            return Err(true);
        }
        levels.push(found.clone());
        node = found;
    }
    Ok(levels)
}

/// Load template `name` onto `actor`, one of `scene`'s, up to the attributes of the named node.
pub fn load_actor_template(
    lua: &Lua,
    scene: &Table,
    actor: &Table,
    name: &str,
) -> mlua::Result<ActorTemplate> {
    let mut levels = match chain(lua, name) {
        Ok(levels) => levels,
        Err(false) => return Ok(ActorTemplate::Missing),
        Err(true) => return Ok(ActorTemplate::Recursive),
    };
    // The base first: each level's mixins, then its key values.
    for level in levels.iter().rev() {
        crate::script::pfui_host::xml::apply_mixins(lua, [level], actor)?;
        for key_values in level
            .children
            .iter()
            .filter(|c| c.tag.eq_ignore_ascii_case("KeyValues"))
        {
            crate::script::pfui_host::xml::apply_key_values(lua, key_values, actor)?;
        }
    }
    let own = levels.swap_remove(0);
    crate::script::pfui_host::frame_attributes::link(lua, &own, scene, actor)?;
    Ok(ActorTemplate::Loaded(own))
}

/// The scripts of template `name`'s own node, once the actor has its model.
pub fn load_actor_scripts(lua: &Lua, actor: &Table, name: &str) -> mlua::Result<LoadReport> {
    let mut loader = Loader::bare(lua);
    if let Some(own) = chain(lua, name).ok().and_then(|l| l.into_iter().next()) {
        loader.object_scripts(&own, actor, &format!("CreateActor(\"{name}\")"))?;
    }
    Ok(loader.report)
}
