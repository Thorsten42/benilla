//! The hyperlink form of the stock compare bindings: the offered item is named by a link or an
//! entry, and the worn candidate is chosen by 4.3.4's walk. With a tooltip that shows an item as
//! the last argument, the lines end with what changes when that item replaces the worn one: the
//! damage per second, then each stat, gains in green and losses in red.
//!
//! Follows ClassicAPI's `tooltip/CompareItem.cpp`.

use super::compare::{equip_slots_for, offered_view, show_worn};
use crate::script::live::ask;
use crate::script::object::frame_handle_of;
use crate::script::pfui_host::items::link_suffix;
use crate::script::pfui_host::spell_state::ItemStatsQuery;
use crate::script::pfui_host::tooltip_subjects::{quietly, shown_entry};
use crate::script::tooltip::REG_TOOLTIP_METHODS;
use mlua::{Function, Lua, Table, Value};

fn entry(lua: &Lua, value: &Value) -> mlua::Result<Option<u32>> {
    if let Value::String(text) = value {
        let text = text.to_string_lossy();
        if let Some((_, tail)) = text.split_once("item:") {
            return Ok(tail
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .and_then(|n| n.parse().ok())
                .filter(|n| *n != 0));
        }
    }
    Ok(lua
        .coerce_number(value.clone())?
        .filter(|n| n.fract() == 0.0 && *n >= 1.0 && *n <= f64::from(u32::MAX))
        .map(|n| n as u32))
}

const MAIN_HAND: usize = 16;
const OFF_HAND: usize = 17;
const INVTYPE_2HWEAPON: u32 = 17;

/// The worn slot a 0-based `offset` compares against (4.3.4's `SetCompareItem`): a type that fits
/// either hand, or a two-hander, compares against both hands when both are filled (offset 0 the
/// off hand, any other the main hand), else the filled one at offset 0; a one-hand-only type
/// compares against its hand, and an off-hand type falls back to a worn two-hander. Any other
/// type walks its slots counting filled ones only.
fn pick_equipped(lua: &Lua, inventory_type: u32, mut offset: i64) -> Option<usize> {
    let model = lua.app_data_ref::<crate::script::Model>().expect("model");
    let worn = |slot: usize| {
        crate::script::char_stats::own_inv_view(lua, &model, slot)
            .map(|s| s.item_id)
            .filter(|id| *id != 0)
    };
    let slots = equip_slots_for(inventory_type);
    let (main_bit, off_bit) = (
        slots.contains(&(MAIN_HAND as u32)),
        slots.contains(&(OFF_HAND as u32)),
    );
    if main_bit || off_bit {
        let (main, off) = (worn(MAIN_HAND), worn(OFF_HAND));
        if (main_bit && off_bit) || inventory_type == INVTYPE_2HWEAPON {
            if main.is_some() && off.is_some() {
                return Some(if offset != 0 { MAIN_HAND } else { OFF_HAND });
            }
            if offset != 0 {
                return None;
            }
            return main.map(|_| MAIN_HAND).or(off.map(|_| OFF_HAND));
        }
        if offset != 0 {
            return None;
        }
        if main_bit {
            return main.map(|_| MAIN_HAND);
        }
        if off.is_some() {
            return Some(OFF_HAND);
        }
        let two_hander = main.is_some_and(|id| {
            model
                .item_templates
                .get(&id)
                .is_some_and(|t| t.inventory_type == INVTYPE_2HWEAPON)
        });
        return two_hander.then_some(MAIN_HAND);
    }
    for &slot in slots {
        if worn(slot as usize).is_none() {
            continue;
        }
        if offset == 0 {
            return Some(slot as usize);
        }
        offset -= 1;
    }
    None
}

/// The item worn in `slot`: its entry and its random suffix, which its link carries.
fn worn_entry(lua: &Lua, slot: usize) -> Option<(u32, i32)> {
    let model = lua.app_data_ref::<crate::script::Model>().expect("model");
    let view = crate::script::char_stats::own_inv_view(lua, &model, slot)?;
    let link = view.link.as_deref().or(view.uncached_link.as_deref());
    Some((view.item_id, link.map_or(0, link_suffix)))
}

/// The item the comparison tooltip shows: an item object with its own suffix, another item with
/// the link's when the link names it. Nothing for a value that is no tooltip.
fn compared_entry(lua: &Lua, tooltip: &Value, link: &Value, offered: u32) -> Option<(u32, i32)> {
    let Value::Table(tooltip) = tooltip else {
        return None;
    };
    let (entry, suffix) = shown_entry(lua, frame_handle_of(lua, tooltip).ok()?)?;
    let suffix = suffix.unwrap_or_else(|| match link {
        Value::String(link) if entry == offered => link_suffix(&link.to_string_lossy()),
        _ => 0,
    });
    Some((entry, suffix))
}

type Rgb = (f64, f64, f64);
/// `GlobalColor.dbc`'s `NORMAL_FONT_COLOR`, `INCREASE_STAT_COLOR` and `DECREASE_STAT_COLOR`.
const HEADER: Rgb = (1.0, 210.0 / 255.0, 0.0);
const GAIN: Rgb = (0.0, 1.0, 0.0);
const LOSS: Rgb = (1.0, 32.0 / 255.0, 32.0 / 255.0);

const DAMAGE_PER_SECOND: &str = "ITEM_MOD_DAMAGE_PER_SECOND_SHORT";
const HEADER_LINE: &str = "ITEM_DELTA_DESCRIPTION";

/// The stats 1.12 keeps as percentages: a line's percent sign stands at the number.
const PERCENTAGES: [&str; 9] = [
    "ITEM_MOD_CRIT_MELEE_RATING",
    "ITEM_MOD_CRIT_RANGED_RATING",
    "ITEM_MOD_CRIT_SPELL_RATING",
    "ITEM_MOD_HIT_MELEE_RATING",
    "ITEM_MOD_HIT_RANGED_RATING",
    "ITEM_MOD_HIT_SPELL_RATING",
    "ITEM_MOD_DODGE_RATING",
    "ITEM_MOD_PARRY_RATING",
    "ITEM_MOD_BLOCK_RATING",
];

/// The words for a key no global string names: 1.12's `GlobalStrings.lua` has few of them, and
/// ClassicAPI's addon brings the rest.
const ENGLISH: [(&str, &str); 41] = [
    ("ITEM_MOD_MANA_SHORT", "Mana"),
    ("ITEM_MOD_HEALTH_SHORT", "Health"),
    ("ITEM_MOD_AGILITY_SHORT", "Agility"),
    ("ITEM_MOD_STRENGTH_SHORT", "Strength"),
    ("ITEM_MOD_INTELLECT_SHORT", "Intellect"),
    ("ITEM_MOD_SPIRIT_SHORT", "Spirit"),
    ("ITEM_MOD_STAMINA_SHORT", "Stamina"),
    ("RESISTANCE0_NAME", "Armor"),
    ("RESISTANCE1_NAME", "Holy Resistance"),
    ("RESISTANCE2_NAME", "Fire Resistance"),
    ("RESISTANCE3_NAME", "Nature Resistance"),
    ("RESISTANCE4_NAME", "Frost Resistance"),
    ("RESISTANCE5_NAME", "Shadow Resistance"),
    ("RESISTANCE6_NAME", "Arcane Resistance"),
    ("ITEM_MOD_ATTACK_POWER_SHORT", "Attack Power"),
    ("ITEM_MOD_RANGED_ATTACK_POWER_SHORT", "Ranged Attack Power"),
    ("ITEM_MOD_CRIT_MELEE_RATING", "Melee Crit"),
    ("ITEM_MOD_CRIT_RANGED_RATING", "Ranged Crit"),
    ("ITEM_MOD_HIT_MELEE_RATING", "Melee Hit"),
    ("ITEM_MOD_HIT_RANGED_RATING", "Ranged Hit"),
    ("ITEM_MOD_HIT_SPELL_RATING", "Spell Hit"),
    ("ITEM_MOD_CRIT_SPELL_RATING", "Spell Crit"),
    ("ITEM_MOD_SPELL_DAMAGE_DONE_SHORT", "Spell Damage"),
    ("ITEM_MOD_HOLY_SPELL_DAMAGE_DONE_SHORT", "Holy Spell Damage"),
    ("ITEM_MOD_FIRE_SPELL_DAMAGE_DONE_SHORT", "Fire Spell Damage"),
    (
        "ITEM_MOD_NATURE_SPELL_DAMAGE_DONE_SHORT",
        "Nature Spell Damage",
    ),
    (
        "ITEM_MOD_FROST_SPELL_DAMAGE_DONE_SHORT",
        "Frost Spell Damage",
    ),
    (
        "ITEM_MOD_SHADOW_SPELL_DAMAGE_DONE_SHORT",
        "Shadow Spell Damage",
    ),
    (
        "ITEM_MOD_ARCANE_SPELL_DAMAGE_DONE_SHORT",
        "Arcane Spell Damage",
    ),
    ("ITEM_MOD_SPELL_HEALING_DONE_SHORT", "Spell Healing"),
    ("ITEM_MOD_SPELL_PENETRATION", "Spell Penetration"),
    ("ITEM_MOD_ARMOR_PENETRATION_RATING", "Armor Penetration"),
    ("ITEM_MOD_MANA_REGENERATION", "Mana Regen"),
    ("ITEM_MOD_HEALTH_REGEN", "Health Regen"),
    ("ITEM_MOD_DEFENSE_SKILL_RATING", "Defense"),
    ("ITEM_MOD_DODGE_RATING", "Dodge"),
    ("ITEM_MOD_PARRY_RATING", "Parry"),
    ("ITEM_MOD_BLOCK_RATING", "Block"),
    ("ITEM_MOD_BLOCK_VALUE", "Block Value"),
    (DAMAGE_PER_SECOND, "Damage Per Second"),
    (
        HEADER_LINE,
        "If you replace this item, the following stat changes will occur:",
    ),
];

/// A global string that is not empty.
fn global_string(lua: &Lua, name: &str) -> mlua::Result<Option<String>> {
    Ok(match lua.globals().get::<Value>(name)? {
        Value::String(text) => Some(text.to_string_lossy()).filter(|text| !text.is_empty()),
        _ => None,
    })
}

/// `text` takes values, as a stat's description does (`+%d Strength`): a `%` that is no unit, so
/// neither doubled, at the end nor before a space.
fn takes_values(text: &str) -> bool {
    let mut rest = text;
    while let Some(at) = rest.find('%') {
        let after = &rest[at + 1..];
        match after.chars().next() {
            Some('%') => rest = &after[1..],
            None | Some(' ') => rest = after,
            Some(_) => return true,
        }
    }
    false
}

/// What a line calls the stat `key`: the short global string beside it, its own, or the English
/// word. The rating keys' own strings are descriptions with a value in them, and are passed over.
fn label(lua: &Lua, key: &str) -> mlua::Result<String> {
    let short = (!key.ends_with("_SHORT")).then(|| format!("{key}_SHORT"));
    for name in short.as_deref().into_iter().chain([key]) {
        if let Some(text) = global_string(lua, name)?.filter(|text| !takes_values(text)) {
            return Ok(text);
        }
    }
    let word = ENGLISH
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, word)| *word);
    Ok(word.unwrap_or(key).to_owned())
}

/// `amount` as a percentage in the client's own form, `PERCENTAGE_STRING`, whose first conversion
/// takes it as it stands, sign included.
fn percentage(form: Option<&str>, amount: &str) -> String {
    let Some(form) = form else {
        return format!("{amount}%");
    };
    let (mut out, mut placed) = (String::new(), false);
    let mut chars = form.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('%', Some('%')) => {
                chars.next();
                out.push('%');
            }
            ('%', Some(_)) if !placed => {
                chars.next();
                out.push_str(amount);
                placed = true;
            }
            _ => out.push(c),
        }
    }
    out
}

/// What wearing `compared` in place of `worn` changes, under the tooltip's lines: nothing while a
/// record is not cached, nor for two items with the same stats.
fn add_changes(
    lua: &Lua,
    this: &Table,
    compared: (u32, i32),
    worn: (u32, i32),
) -> mlua::Result<()> {
    let Some((stats, damage)) = ask(lua, &ItemStatsQuery(compared, Some(worn))).flatten() else {
        return Ok(());
    };
    let damage = Some(damage).filter(|d| d.abs() > 1e-4);
    if stats.is_empty() && damage.is_none() {
        return Ok(());
    }
    // The engine's own line, whatever an addon put over the frame's method.
    let add: Function = lua
        .named_registry_value::<Table>(REG_TOOLTIP_METHODS)?
        .get("AddLine")?;
    let line = |text: String, (r, g, b): Rgb, wrap: bool| {
        add.call::<()>((this.clone(), text, r, g, b, wrap))
    };
    let shown = |gain: bool| if gain { ("+", GAIN) } else { ("", LOSS) };
    line(" ".to_owned(), HEADER, false)?;
    line(label(lua, HEADER_LINE)?, HEADER, true)?;
    if let Some(damage) = damage {
        let (sign, color) = shown(damage > 0.0);
        let name = label(lua, DAMAGE_PER_SECOND)?;
        line(format!("{sign}{damage:.1} {name}"), color, false)?;
    }
    for (key, value) in stats {
        let (sign, color) = shown(value > 0);
        let mut amount = format!("{sign}{value}");
        if PERCENTAGES.contains(&key) {
            let form = global_string(lua, "PERCENTAGE_STRING")?;
            amount = percentage(form.as_deref(), &amount);
        }
        line(format!("{amount} {}", label(lua, key)?), color, false)?;
    }
    Ok(())
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let methods: Table = lua.named_registry_value(REG_TOOLTIP_METHODS)?;
    // One value: 1 once the worn item is drawn under its header, nil when the offered item is
    // unknown, not equippable or has no worn counterpart at this offset. `shiftButton` selects
    // nothing in 1.12.
    methods.set(
        "SetHyperlinkCompareItem",
        lua.create_function(
            |lua, (this, link, offset, _shift, comparison): (Value, Value, Value, Value, Value)| {
                const USAGE: &str = "Usage: GameTooltip:SetHyperlinkCompareItem(\"itemLink\" [, offset, shiftButton, comparisonTooltip])";
                let Value::Table(this) = this else {
                    return Err(mlua::Error::runtime(USAGE));
                };
                if !matches!(link, Value::String(_) | Value::Integer(_) | Value::Number(_)) {
                    return Err(mlua::Error::runtime(USAGE));
                }
                let handle = frame_handle_of(lua, &this)?;
                let offered = entry(lua, &link)?;
                // 0-based, a number only; offset 3 is the merchant's scaling item, which 1.12
                // has none of.
                let offset = match offset {
                    Value::Integer(n) => n as f64,
                    Value::Number(n) => n,
                    _ => 1.0,
                };
                let offset = offset.trunc() as i64 - 1;
                if offset == 2 {
                    return Ok(Value::Nil);
                }
                let Some((id, view)) =
                    offered.and_then(|id| Some((id, offered_view(lua, handle, id)?)))
                else {
                    return Ok(Value::Nil);
                };
                let Some(slot) = pick_equipped(lua, view.inventory_type, offset) else {
                    return Ok(Value::Nil);
                };
                // Read before the build, which may clear the very tooltip compared.
                let compared = compared_entry(lua, &comparison, &link, id);
                let worn = worn_entry(lua, slot);
                let filled = quietly(lua, || show_worn(lua, &this, handle, slot))?;
                if let (Some(compared), Some(worn)) = (compared, worn) {
                    add_changes(lua, &this, compared, worn)?;
                }
                Ok(filled)
            },
        )?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_is_told_from_a_label() {
        for label in ["Agility", "Dodge %", "% more", "100%% Dodge"] {
            assert!(!takes_values(label), "{label}");
        }
        for text in ["+%d Strength", "%1$s", "50%% and %s"] {
            assert!(takes_values(text), "{text}");
        }
    }

    #[test]
    fn a_percentage_takes_the_amount_as_it_stands() {
        assert_eq!(percentage(Some("%s%%"), "-5"), "-5%");
        assert_eq!(percentage(Some("%d %%"), "+5"), "+5 %");
        assert_eq!(percentage(None, "+5"), "+5%");
    }
}
