//! `GetMacroIcons`, `GetMacroItemIcons`, `GetLooseMacroIcons`, `GetLooseMacroItemIcons`: the icon
//! names the chooser's loader walks, archive and loose apart, `Ability_`/`Spell_` and `INV_`
//! apart. Each name is the file's base name up to its first dot, upper case, deduplicated and
//! sorted; a call appends its list to the table at the table's first nil, and raises its usage
//! for anything but a table.
//!
//! Follows ClassicAPI's `macro/Icons.cpp`.

use mlua::{Lua, Value};
use std::collections::BTreeSet;

#[derive(Clone, Default)]
pub struct Catalog {
    pub spells: Vec<String>,
    pub items: Vec<String>,
    pub loose_spells: Vec<String>,
    pub loose_items: Vec<String>,
}

/// `Capture` over the walked paths: the base name (after the last `\` or `/`), sorted by prefix,
/// as `NormalizeIconKey` keys it.
fn names(paths: impl IntoIterator<Item = String>) -> (Vec<String>, Vec<String>) {
    let mut spells = BTreeSet::new();
    let mut items = BTreeSet::new();
    for path in paths {
        let base = path.rsplit(['\\', '/']).next().unwrap_or_default();
        let key = base
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        if key.is_empty() {
            continue;
        }
        if key.starts_with("INV_") {
            items.insert(key);
        } else if key.starts_with("ABILITY_") || key.starts_with("SPELL_") {
            spells.insert(key);
        }
    }
    (spells.into_iter().collect(), items.into_iter().collect())
}

impl Catalog {
    pub fn from_paths(paths: impl IntoIterator<Item = String>) -> Self {
        let (spells, items) = names(paths);
        Self {
            spells,
            items,
            ..Self::default()
        }
    }

    pub fn with_loose_paths(mut self, paths: impl IntoIterator<Item = String>) -> Self {
        (self.loose_spells, self.loose_items) = names(paths);
        self
    }

    pub fn feed(&self, lua: &Lua) {
        lua.set_app_data(self.clone());
    }
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Catalog::default());
    for (name, item, loose) in [
        ("GetMacroIcons", false, false),
        ("GetMacroItemIcons", true, false),
        ("GetLooseMacroIcons", false, true),
        ("GetLooseMacroItemIcons", true, true),
    ] {
        lua.globals().set(
            name,
            lua.create_function(move |lua, buffer: Value| {
                let Value::Table(buffer) = buffer else {
                    return Err(mlua::Error::runtime(format!("Usage: {name}(table)")));
                };
                let catalog = lua.app_data_ref::<Catalog>().expect("icon catalog");
                let names = match (item, loose) {
                    (false, false) => &catalog.spells,
                    (true, false) => &catalog.items,
                    (false, true) => &catalog.loose_spells,
                    (true, true) => &catalog.loose_items,
                };
                if names.is_empty() {
                    return Ok(());
                }
                // `FindAppendIndex`: the first index from 1 whose slot is nil.
                let mut index = 1;
                while !buffer.raw_get::<Value>(index)?.is_nil() {
                    index += 1;
                }
                for name in names {
                    buffer.raw_set(index, name.as_str())?;
                    index += 1;
                }
                Ok(())
            })?,
        )?;
    }
    crate::chunk(lua, include_str!("icons.lua"))?
        .set_name("@benilla-pfui/icons.lua")
        .exec()
}

#[cfg(test)]
mod tests {
    /// `Capture` keys a walked path by its base name up to the first dot, upper case, and files
    /// it by prefix alone.
    #[test]
    fn a_walked_name_is_keyed_by_its_base_name() {
        let (spells, items) = super::names(
            [
                "Interface\\Icons\\Sub\\INV_Other.blp",
                "Interface/Icons/INV_Note.txt",
                "Interface\\Icons\\spell_fire.v2.blp",
                "Interface\\Icons\\Trade_Fishing.blp",
            ]
            .map(str::to_owned),
        );
        assert_eq!(spells, ["SPELL_FIRE"]);
        assert_eq!(items, ["INV_NOTE", "INV_OTHER"]);
    }
}
