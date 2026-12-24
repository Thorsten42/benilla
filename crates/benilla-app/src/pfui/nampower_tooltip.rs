//! Nampower's additions to a spell's description (`NP_EnableEnhancedTooltips`): an item's use
//! cooldown, the internal cooldowns it knows and the proc chance.
//!
//! Follows Nampower's `tooltip.cpp`.

use benilla_formats::{SpellDisplay, TokenPart};
use benilla_ui::strings::ENHANCED_TEXT;

/// The spells whose internal cooldown Nampower knows, in seconds.
const KNOWN_ICD: [(u32, u32); 12] = [
    (12322, 3),
    (18137, 3),
    (28780, 1),
    (44096, 2),
    (48003, 1),
    (51061, 18),
    (51272, 3),
    (52864, 1),
    (52987, 8),
    (52998, 5),
    (58182, 20),
    (58226, 4),
];

/// `parts`, `spell`'s expanded description, with the additions behind it; `item_cooldown_ms` is
/// the use cooldown of the item whose tooltip shows it ([`use_cooldown_ms`]), else 0. An empty
/// description stays empty.
pub(crate) fn enhanced(
    mut parts: Vec<TokenPart>,
    spell: &SpellDisplay,
    item_cooldown_ms: u32,
) -> Vec<TokenPart> {
    if parts.is_empty() {
        return parts;
    }
    let mut more = String::new();
    if item_cooldown_ms >= 60_000 {
        more += &format!(" CD: {:.1} min", item_cooldown_ms as f32 / 60_000.0);
    } else if item_cooldown_ms > 0 {
        more += &format!(" CD: {} sec", (item_cooldown_ms + 500) / 1000);
    }
    if let Some((_, seconds)) = KNOWN_ICD.iter().find(|(id, _)| *id == spell.id) {
        more += &format!(" ICD: {seconds}s");
    }
    if (1..100).contains(&spell.proc_chance) {
        let chance = format!("{}%", spell.proc_chance);
        let written: String = parts
            .iter()
            .map(|p| match p {
                TokenPart::Text(t) => t.as_str(),
                TokenPart::Keyed { .. } => "\0",
            })
            .collect();
        if !written.contains(&chance) {
            more += &format!(" Chance: {chance}");
        }
    }
    if !more.is_empty() {
        parts.push(TokenPart::Keyed {
            key: format!("{ENHANCED_TEXT}{}", more.replace('%', "%%")),
            ordinal: None,
            args: Vec::new(),
            raw: String::new(),
        });
    }
    parts
}

/// The longer of an item spell block's two cooldowns when it is used rather than worn or a chance
/// on hit; 0 for none.
pub(crate) fn use_cooldown_ms(s: &benilla_protocol::messages::ItemSpellEntry) -> u32 {
    /// `ITEM_SPELLTRIGGER_ON_EQUIP` and `ITEM_SPELLTRIGGER_CHANCE_ON_HIT`.
    const NOT_USED: [u32; 2] = [1, 2];
    if NOT_USED.contains(&s.trigger) {
        return 0;
    }
    s.cooldown_ms.max(s.category_cooldown_ms).max(0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn added(text: &str, spell: &SpellDisplay, cooldown: u32) -> String {
        let parts = enhanced(vec![TokenPart::Text(text.into())], spell, cooldown);
        benilla_formats::resolve_parts(
            &parts,
            &|key| key.strip_prefix(ENHANCED_TEXT).map(str::to_string),
            &|t, _| t.replace("%%", "%"),
        )
    }

    #[test]
    fn a_description_gains_its_cooldowns_and_a_chance_it_does_not_name() {
        let mut spell = SpellDisplay {
            id: 1,
            proc_chance: 101,
            ..Default::default()
        };
        assert_eq!(added("Heals.", &spell, 0), "Heals.");
        assert_eq!(added("Heals.", &spell, 30_000), "Heals. CD: 30 sec");
        assert_eq!(added("Heals.", &spell, 90_000), "Heals. CD: 1.5 min");
        spell.proc_chance = 5;
        assert_eq!(added("Burns.", &spell, 0), "Burns. Chance: 5%");
        assert_eq!(added("5% to burn.", &spell, 0), "5% to burn.");
        spell.id = 51061;
        assert_eq!(added("5% to burn.", &spell, 0), "5% to burn. ICD: 18s");
        assert!(enhanced(Vec::new(), &spell, 30_000).is_empty());
    }

    /// With the setting off, or no VM to ask, nothing is added.
    #[test]
    fn the_additions_stand_in_as_nothing() {
        let spell = SpellDisplay {
            proc_chance: 5,
            ..Default::default()
        };
        let parts = enhanced(vec![TokenPart::Text("Burns.".into())], &spell, 0);
        let none = benilla_ui::strings::Strings::Host(&|_| None);
        assert_eq!(crate::ui_tooltip::tooltip_text(parts).text(none), "Burns.");
    }
}
