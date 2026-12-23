//! The host's half of Nampower's item and cooldown getters ([`benilla_pfui::nampower_items`]): the
//! item objects the player holds, another player's visible items, and the player's cooldown legs.
//!
//! Follows Nampower's `item_scripts.cpp` and `cooldown_scripts.cpp`.

use benilla_pfui::nampower_items::{
    query::{Ammo, Buyback, Container, Cooldown, Visible, Worn},
    Bag, CooldownLegs, HeldItem,
};
use benilla_protocol::ObjectFields;
use benilla_ui::script::EQUIPMENT_BAG;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::ui_items::{slot_guid, ItemObjects};

/// Every resource optional, so a harness without one keeps the other answers.
#[derive(SystemParam)]
pub(crate) struct NampowerItemsLive<'w, 's> {
    objects: Option<crate::net::Objects<'w, 's>>,
    stores: crate::ui_unit::views::ViewStores<'w, 's>,
    cooldowns: Option<Res<'w, crate::spell::Cooldowns>>,
    spells: Option<Res<'w, crate::ui_action::Spells>>,
    clock: Option<Res<'w, crate::ui_script::HostClock>>,
}

fn held(objects: &dyn ItemObjects, guid: Option<u64>) -> Option<HeldItem> {
    let guid = guid.filter(|guid| *guid != 0)?;
    let item = objects.object(guid)?;
    let enchant = |slot| item.item_enchant(slot).unwrap_or(0) as u32;
    Some(HeldItem {
        guid,
        entry: item.object_entry()?,
        stack: item.item_stack_count().unwrap_or(0),
        duration: item.item_duration().unwrap_or(0),
        charges: std::array::from_fn(|i| item.item_spell_charges(i as u8).unwrap_or(0)),
        flags: item.item_flags().unwrap_or(0),
        random_property: item.item_random_properties_id(),
        permanent_enchant: enchant(0),
        temporary_enchant: enchant(1),
        temporary_ms: item.item_enchant_duration(1),
        temporary_charges: item.item_enchant_charges(1),
        durability: item.item_durability().unwrap_or(0),
        max_durability: item.item_max_durability().unwrap_or(0),
    })
}

/// Bag `bag`'s slots; none where no bag is worn.
fn container(me: &ObjectFields, objects: &dyn ItemObjects, bag: i64) -> Option<Bag> {
    let worn = |guid: Option<u64>| {
        let guid = guid.filter(|guid| *guid != 0)?;
        let slots = objects.object(guid)?.container_num_slots().unwrap_or(0);
        Some(slots.min(36) as u8)
    };
    let slots = match bag {
        0 | -2 => 16,
        -1 => 24,
        1..=4 => worn(me.player_inv_slot(18 + bag as u8))?,
        5..=10 => worn(me.player_bank_bag_slot(bag as u8 - 5))?,
        _ => return None,
    };
    Some(Bag {
        items: (0..slots)
            .map(|slot| held(objects, slot_guid(me, bag, slot, objects)))
            .collect(),
    })
}

/// A player's worn items as every client sees them.
fn visible(unit: &ObjectFields) -> Vec<Option<[u32; 4]>> {
    (0..19)
        .map(|slot| {
            Some([
                unit.player_visible_item_entry(slot)?,
                unit.player_visible_item_enchant(slot, 0).unwrap_or(0),
                unit.player_visible_item_enchant(slot, 1).unwrap_or(0),
                unit.player_visible_item_properties(slot),
            ])
        })
        .collect()
}

impl NampowerItemsLive<'_, '_> {
    /// `read` over the player's descriptor and the item objects; none without a player.
    fn with_player<T>(&self, read: impl FnOnce(&ObjectFields, &dyn ItemObjects) -> T) -> Option<T> {
        let objects = self.objects.as_ref()?;
        let me = self.stores.get(objects.player()?).ok()?;
        Some(read(&me.0, &self.stores.item_objects(objects)))
    }

    fn cooldown(&self, q: &Cooldown) -> Option<CooldownLegs> {
        let spell = self.spells.as_deref()?.catalog.get(q.spell)?;
        let clock = &self.clock.as_deref()?.0;
        Some(
            self.cooldowns
                .as_deref()?
                .nampower_legs(q.spell, q.item, q.category, spell, clock),
        )
    }
}

impl crate::script_calls::live::LiveFamily for NampowerItemsLive<'_, '_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|_: &Worn| {
            self.with_player(|me, objects| {
                (0..19)
                    .map(|slot| held(objects, slot_guid(me, EQUIPMENT_BAG, slot, objects)))
                    .collect()
            })
        }) || ask
            .answer(|q: &Container| self.with_player(|me, objects| container(me, objects, q.0)))
            || ask.answer(|_: &Buyback| {
                self.with_player(|me, objects| {
                    (0..12)
                        .map(|slot| held(objects, me.player_buyback_slot(slot)))
                        .collect()
                })
            })
            || ask.answer(|_: &Ammo| self.with_player(|me, _| me.player_ammo_id().unwrap_or(0)))
            || ask.answer(|q: &Visible| {
                let entity = self.objects.as_ref()?.entity(q.0)?;
                Some(visible(&self.stores.get(entity).ok()?.0))
            })
            || ask.answer(|q: &Cooldown| self.cooldown(q))
    }
}
