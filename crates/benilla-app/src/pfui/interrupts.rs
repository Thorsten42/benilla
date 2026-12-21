//! The `Spell.dbc` facts behind ClassicAPI's `notInterruptible` (`pfui_host::interrupts`): the
//! schools of the interrupts and silences the player knows, each aura's immunity effects, and
//! what stops a cast. Follows ClassicAPI's `spell/Interruptible.cpp`.

use benilla_formats::{SpellCatalog, SpellDisplay};
use benilla_ui::script::pfui_host::interrupts::{Capability, Immunity};

const EFFECT_APPLY_AURA: u32 = 6;
const EFFECT_INTERRUPT_CAST: u32 = 68;
const EFFECT_TRIGGER_SPELL: u32 = 64;
const AURA_MOD_SILENCE: u32 = 27;
const PREVENTION_TYPE_SILENCE: u32 = 1;

/// Whether an interrupt or a silence can stop a cast of `spell`, as `Cast` carries it.
pub(super) fn silenceable(spell: &SpellDisplay) -> bool {
    spell.prevention_type == PREVENTION_TYPE_SILENCE
}

/// ORs `spell`'s school into `capability` for each stopping effect; `follow` takes one
/// trigger hop (Feral Charge's interrupt is on the Feral Charge Effect it triggers, Spell
/// Lock's silence on the spell it triggers), counted in the triggered spell's school.
fn fold(spell: &SpellDisplay, catalog: &SpellCatalog, capability: &mut Capability, follow: bool) {
    let mask = 1u32.checked_shl(spell.school).unwrap_or(0);
    for i in 0..3 {
        match spell.effects[i] {
            EFFECT_INTERRUPT_CAST => capability.interrupt |= mask,
            EFFECT_APPLY_AURA if spell.effect_apply_aura[i] == AURA_MOD_SILENCE => {
                capability.silence |= mask
            }
            EFFECT_TRIGGER_SPELL if follow => {
                if let Some(triggered) = catalog.get(spell.effect_trigger_spell[i]) {
                    fold(triggered, catalog, capability, false);
                }
            }
            _ => {}
        }
    }
}

/// The schools the spells in `known` can stop a cast with.
///
/// Deviation: `known` holds the pet's book too, so a Felhunter's Spell Lock counts (the DLL walks
/// the player's book only, so for a warlock whose one interrupt is the Felhunter's the value is
/// never reported; `CLASSICAPI-FINDINGS.md` 13).
pub(super) fn capability(
    known: impl IntoIterator<Item = u32>,
    catalog: &SpellCatalog,
) -> Capability {
    let mut capability = Capability::default();
    for id in known {
        if let Some(spell) = catalog.get(id) {
            fold(spell, catalog, &mut capability, true);
        }
    }
    capability
}

/// What the combat log replay reads of the spell table: the spells with an interrupt effect
/// (`Spell::Lookup::HasEffect(spell, SPELL_EFFECT_INTERRUPT_CAST)`), the auras no display shows
/// (`IsAuraDisplayable 0x519860`), and each spell's duration.
///
/// Deviation: the duration is `SpellDuration.dbc`'s base, where the DLL asks the client's
/// `GetSpellDuration` with the player as caster, which adds the per-level part at the player's
/// level; a channel's due end on a spell whose duration grows with level reads the level-1 length.
pub(super) fn replay_facts(spells: &crate::ui_action::Spells) -> benilla_pfui::replay::SpellFacts {
    let mut facts = benilla_pfui::replay::SpellFacts::default();
    for (id, spell) in spells.catalog.iter() {
        if spell.effects.contains(&EFFECT_INTERRUPT_CAST) {
            facts.interrupts.insert(id);
        }
        if spell.hidden_from_aura_bar() || spell.tracking_aura() {
            facts.hidden.insert(id);
        }
        if let Some(duration) = spells.durations.get(spell.duration_index) {
            facts.durations.insert(id, duration.base_ms);
        }
    }
    facts
}

/// An aura's immunity effects, over all three effects as the DLL reads the record.
pub(crate) fn immunities(spell: &SpellDisplay) -> Vec<Immunity> {
    (0..3)
        .filter(|&i| matches!(spell.effect_apply_aura[i], 37 | 38 | 39 | 77))
        .map(|i| Immunity {
            aura: spell.effect_apply_aura[i],
            misc: spell.effect_misc_value[i],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The client's own `Spell.dbc`: the class interrupts and silences, the immunity auras, and
    /// which casts can be stopped. Skips without an install.
    #[test]
    fn spell_data_gives_the_capability_immunities_and_cast_facts() {
        let Some(data) = benilla_formats::wow_data() else {
            return;
        };
        let mut chain = benilla_formats::open_chain(&data).unwrap();
        let catalog = benilla_formats::load_spell_catalog(&mut chain).unwrap();
        let caps = |ids: &[u32]| capability(ids.iter().copied(), &catalog);
        // Kick: a physical interrupt; Counterspell: an arcane one; Silence: a shadow silence;
        // Spell Lock: a shadow interrupt and, through the spell it triggers, a shadow silence;
        // Feral Charge: the physical interrupt of the Feral Charge Effect it triggers.
        assert_eq!(
            caps(&[1766]),
            Capability {
                interrupt: 1,
                silence: 0
            }
        );
        assert_eq!(
            caps(&[2139]),
            Capability {
                interrupt: 64,
                silence: 0
            }
        );
        assert_eq!(
            caps(&[15487]),
            Capability {
                interrupt: 0,
                silence: 32
            }
        );
        assert_eq!(
            caps(&[19244]),
            Capability {
                interrupt: 32,
                silence: 32
            }
        );
        assert_eq!(caps(&[16979]).interrupt, 1);
        let all = |id: u32| immunities(catalog.get(id).unwrap());
        // Divine Shield, Ice Block and Banish: school immunities over every school.
        let schools = |list: &[Immunity]| {
            list.iter()
                .filter(|i| i.aura == 39)
                .fold(0, |mask, i| mask | i.misc)
        };
        assert_eq!(schools(&all(642)), 127);
        assert_eq!(schools(&all(11958)), 127);
        assert_eq!(schools(&all(710)), 127);
        let stoppable = |id: u32| silenceable(catalog.get(id).unwrap());
        // Greater Heal, Arcane Missiles and Healing Ward (whose stock InterruptFlags lack the
        // interrupt bit) can be stopped; First Aid and Hearthstone cannot.
        assert!(stoppable(2060) && stoppable(5143) && stoppable(5605));
        assert!(!stoppable(746) && !stoppable(8690));
    }
}
