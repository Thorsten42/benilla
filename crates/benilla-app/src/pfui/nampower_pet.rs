//! A greater demon's autocast and reaction, kept over its summons
//! (`NP_PreserveGreaterDemonAutocast`): what the player sets on a felguard, doomguard or infernal
//! goes to the demon's CVar, and the next one of its kind gets it back.
//!
//! Follows Nampower's `pet.cpp`.

use std::collections::BTreeMap;

use benilla_protocol::messages::{PetActionEntry, PET_ACT_DISABLED, PET_ACT_ENABLED};
use benilla_ui::script::UiScript;
use bevy::prelude::*;

/// The CVar a greater demon's settings are kept in, by its display.
fn cvar(display: Option<i32>) -> Option<&'static str> {
    match display? {
        7970 => Some("NP_FelguardAutocastData"),
        1912 => Some("NP_DoomguardAutocastData"),
        169 => Some("NP_InfernalAutocastData"),
        _ => None,
    }
}

fn preserves(script: &UiScript) -> bool {
    script
        .cvar("NP_PreserveGreaterDemonAutocast")
        .and_then(|v| v.trim().parse::<f64>().ok())
        .is_some_and(|v| v.trunc() != 0.0)
}

/// `slot:word,...`; an entry that is no such pair is skipped.
fn parse(text: &str) -> BTreeMap<u32, u32> {
    text.split(',')
        .filter_map(|entry| {
            let (slot, word) = entry.split_once(':')?;
            Some((slot.parse().ok()?, word.parse().ok()?))
        })
        .collect()
}

/// The settings after the player's order `word` on bar slot `slot` (0-based): the four spell
/// slots keep an autocast that is on, and one of the three reactions stands.
fn with_order(mut kept: BTreeMap<u32, u32>, slot: u32, word: u32) -> Option<BTreeMap<u32, u32>> {
    match slot {
        3..=6 => match (word >> 24) as u8 {
            PET_ACT_ENABLED => {
                kept.insert(slot, word);
            }
            PET_ACT_DISABLED => {
                kept.remove(&slot);
            }
            _ => {}
        },
        7..=9 => {
            kept.retain(|slot, _| !(7..=9).contains(slot));
            kept.insert(slot, word);
        }
        _ => return None,
    }
    Some(kept)
}

/// Keep the player's order `word` on slot `slot` of the pet of `display`.
pub(crate) fn save(script: &mut UiScript, display: Option<i32>, slot: u32, word: u32) {
    let Some(name) = cvar(display).filter(|_| preserves(script)) else {
        return;
    };
    let kept = parse(&script.cvar(name).unwrap_or_default());
    if let Some(kept) = with_order(kept, slot, word) {
        let text: Vec<String> = kept.iter().map(|(s, w)| format!("{s}:{w}")).collect();
        script.set_cvar_engine(name, &text.join(","));
    }
}

/// The bar slot of a reaction's word, as the server lays the bar out.
pub(crate) fn reaction_slot(word: u32) -> Option<u32> {
    match word {
        0x0600_0002 => Some(7),
        0x0600_0001 => Some(8),
        0x0600_0000 => Some(9),
        _ => None,
    }
}

/// What a new pet of `display` gets back; empty for none.
pub(crate) fn kept(script: &UiScript, display: Option<i32>) -> Vec<(u32, u32)> {
    let Some(name) = cvar(display).filter(|_| preserves(script)) else {
        return Vec::new();
    };
    parse(&script.cvar(name).unwrap_or_default())
        .into_iter()
        .filter(|(slot, _)| (3..=9).contains(slot))
        .collect()
}

/// Write `kept` to the bar of `pet_guid` and tell the server; nothing when the bar is another
/// pet's by now.
pub(crate) fn restore(world: &mut World, pet_guid: u64, kept: &[(u32, u32)]) {
    use crate::net::ClientCommand;
    let Some(mut bar) = world
        .get_resource_mut::<crate::ui_pet::PetBar>()
        .filter(|bar| bar.spells.pet_guid == pet_guid)
    else {
        return;
    };
    let mut sends = Vec::new();
    for &(slot, word) in kept {
        let entry = PetActionEntry::from(word);
        if let Some(cell) = bar.spells.bar.get_mut(slot as usize) {
            *cell = entry;
        }
        sends.push(if slot >= 7 {
            bar.spells.state = (bar.spells.state & 0xffff_ff00) | (entry.action() & 0xff);
            ClientCommand::PetAction {
                pet_guid,
                packed: word,
                target_guid: 0,
            }
        } else {
            ClientCommand::PetSetAction {
                pet_guid,
                entries: vec![(slot, word)],
            }
        });
    }
    if let Some(commands) = world.get_resource::<crate::net::NetCommands>() {
        for send in sends {
            let _ = commands.0.send(send);
        }
    }
    crate::ui_session::fire(world, |script| {
        script.fire_event("PET_BAR_UPDATE", vec![]);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_order_keeps_an_autocast_that_is_on_and_one_reaction() {
        let on = 0xC100_0000 | 30151;
        let off = 0x8100_0000 | 30151;
        let kept = with_order(BTreeMap::new(), 3, on).unwrap();
        let kept = with_order(kept, 7, 0x0600_0002).unwrap();
        let kept = with_order(kept, 9, 0x0600_0000).unwrap();
        assert_eq!(kept, BTreeMap::from([(3, on), (9, 0x0600_0000)]));
        let kept = with_order(kept, 3, off).unwrap();
        assert_eq!(kept, BTreeMap::from([(9, 0x0600_0000)]));
        assert_eq!(with_order(kept, 1, on), None);
    }

    #[test]
    fn the_kept_text_skips_what_is_no_pair() {
        assert_eq!(parse("3:7,x:1,4,:2,5:9"), BTreeMap::from([(3, 7), (5, 9)]));
        assert!(parse("").is_empty());
    }

    #[test]
    fn a_restored_demon_has_its_bar_and_the_server_is_told() {
        let mut world = World::new();
        let (tx, rx) = crossbeam_channel::unbounded();
        world.insert_resource(crate::net::NetCommands(tx));
        let mut bar = crate::ui_pet::PetBar::default();
        bar.spells.pet_guid = 9;
        bar.spells.state = 0x0101;
        world.insert_resource(bar);
        let on = 0xC100_0000 | 30151;
        restore(&mut world, 8, &[(3, on)]);
        assert!(rx.try_recv().is_err());
        restore(&mut world, 9, &[(3, on), (7, 0x0600_0002)]);
        let bar = world.resource::<crate::ui_pet::PetBar>();
        assert_eq!(bar.spells.bar[3].packed, on);
        assert_eq!(bar.spells.state, 0x0102);
        assert!(matches!(
            rx.try_recv(),
            Ok(crate::net::ClientCommand::PetSetAction { pet_guid: 9, .. })
        ));
        assert!(matches!(
            rx.try_recv(),
            Ok(crate::net::ClientCommand::PetAction {
                packed: 0x0600_0002,
                ..
            })
        ));
    }
}
