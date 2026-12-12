//! The icon a spell shows apart from its own: the weapon Attack and an auto-repeat shot show, a
//! placeholder spell's item (`GetSpellInfo`'s `iconID`, `C_Spell.GetSpellTexture`), and a cast's
//! (`UnitCastingInfo`'s `textureID`).
//!
//! Follows ClassicAPI's `spell/Lookup.cpp` (`DisplayIconPath`, `CreatedItemIconPath`) and
//! `spell/Cast.cpp` (`PushCastIcon`).

use mlua::Lua;

/// `SpellIcon.dbc` row 1, `Interface\Icons\Temp`: the placeholder icon (`SPELL_ICON_TEMP`).
pub const PLACEHOLDER_ICON: u32 = 1;
/// `SPELL_EFFECT_CREATE_ITEM`, the first effect `CreatedItemID` reads.
pub const EFFECT_CREATE_ITEM: u32 = 24;

/// The item a spell's placeholder icon stands for (`CreatedItemID`): the first effect's item when
/// that effect makes one and the spell has the placeholder icon, else 0.
pub fn created_item(icon_id: u32, first_effect: u32, first_item: u32) -> u32 {
    if icon_id == PLACEHOLDER_ICON && first_effect == EFFECT_CREATE_ITEM {
        first_item
    } else {
        0
    }
}

/// The weapon icon a spell shows (`FUN_ATTACK_ICON_PATH` for Attack, `FUN_RANGED_ICON_PATH` for
/// a ranged auto-repeat spell); `None` for any other spell, or a ranged one with no weapon
/// icon. Asked inside `GetSpellInfo` and `C_Spell.GetSpellTexture`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeaponIconQuery(pub u32);

impl crate::script::live::LiveQuery for WeaponIconQuery {
    type Answer = Option<String>;
}

/// An item's icon path, asking for a record not cached (`Item::Icon::PathForItemIDOrRequest`).
fn item_icon(lua: &Lua, item: u32) -> Option<String> {
    if item == 0 {
        return None;
    }
    super::items::record_or_request(lua, item)
        .and_then(|record| record.icon)
        .filter(|path| !path.is_empty())
}

/// `DisplayIconPath`: the weapon's icon, else the placeholder's item's, else the spell's own.
pub fn display(lua: &Lua, spell: u32, own: Option<&str>, created: u32) -> Option<String> {
    if let Some(Some(weapon)) = crate::script::live::ask(lua, &WeaponIconQuery(spell)) {
        return Some(weapon);
    }
    item_icon(lua, created).or_else(|| own.map(str::to_owned))
}

/// `PushCastIcon`: a placeholder spell shows the icon of the item it was cast from, else of the
/// item it makes, else its own. `cast_item` and `created` are 0 for a spell with its own icon.
pub fn cast(lua: &Lua, own: Option<&str>, cast_item: u32, created: u32) -> Option<String> {
    item_icon(lua, cast_item)
        .or_else(|| item_icon(lua, created))
        .or_else(|| own.map(str::to_owned))
}
