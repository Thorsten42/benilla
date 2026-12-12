//! The host half of ClassicAPI's `C_LootHistory` ([`benilla_pfui::loot`]): the four roll packets,
//! each after the stock roll list took it (its handlers are registered first), with the group at
//! the start and the item's record; and the records that land for rolls that started without
//! them.
//!
//! Follows ClassicAPI's `loot/History.cpp`.

use crate::net::NetHandlerApp;
use benilla_pfui::loot::{self, Key};
use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::UiScript;
use bevy::prelude::*;

pub(super) fn register(app: &mut App) {
    app.add_systems(Update, records_landed.in_set(super::InputSnapshots));
    app.net_handler(SessionEventKind::LootStartRoll, receive);
    app.net_handler(SessionEventKind::LootRoll, receive);
    app.net_handler(SessionEventKind::LootRollWon, receive);
    app.net_handler(SessionEventKind::LootAllPassed, receive);
    app.net_handler(SessionEventKind::Disconnected, receive);
    app.net_handler(SessionEventKind::LoggedOut, receive);
}

/// An item record as the roll frame links it: the name with its random suffix, the quality's
/// colour, the suffix and seed (`Item::Link::FromIDSuffixUnique`).
struct Record<'a> {
    item_id: u32,
    info: &'a benilla_protocol::messages::ItemInfo,
    catalogs: crate::items::RollCatalogs<'a>,
}

impl loot::Record for Record<'_> {
    fn link(&self, suffix: i32, seed: u32) -> String {
        crate::ui_items::item_link_full(
            self.item_id,
            0,
            suffix as u32,
            seed,
            &self.catalogs.name(&self.info.name, suffix as u32),
            self.info.quality,
        )
    }

    fn bind_on_pickup(&self) -> bool {
        self.info.bonding == 1
    }
}

/// The group at a roll start, in group order (`CollectGroup`): the raid roster, else you and your
/// party; nothing out of a group.
fn group(state: Option<&crate::ui_party::GroupState>, me: Option<u64>) -> Vec<u64> {
    let Some(cells) = state.map(|s| s.as_of_now().cells) else {
        return Vec::new();
    };
    let raid: Vec<u64> = cells.raid_rows().collect();
    if !raid.is_empty() {
        return raid;
    }
    let party: Vec<u64> = cells.party_slots().map(|m| m.guid).collect();
    if party.is_empty() {
        return Vec::new();
    }
    me.into_iter().chain(party).collect()
}

#[allow(clippy::too_many_arguments)] // a Bevy system's inputs
fn receive(
    In(event): In<SessionEvent>,
    script: Option<NonSend<UiScript>>,
    me: Res<crate::net::SelfGuid>,
    rolls: Option<Res<crate::ui_loot_roll::LootRolls>>,
    party: Option<Res<crate::ui_party::GroupState>>,
    items: Res<crate::items::Items>,
    catalogs: crate::items::Rolls,
) {
    let Some(script) = script else { return };
    let lua = script.lua();
    match event {
        SessionEvent::LootStartRoll(p) => {
            let key = Key {
                target: p.looted_target,
                slot: p.item_slot,
            };
            // The stock list took the start first; a start it never listed adds nothing.
            let Some(roll_id) = rolls
                .as_deref()
                .and_then(|r| r.roll_id(p.looted_target, p.item_slot))
            else {
                return;
            };
            let info = items.template(p.item_id, 0, crate::query_cache::Ask::Read);
            let record = info.map(|info| Record {
                item_id: p.item_id,
                info,
                catalogs: catalogs.get(),
            });
            loot::started(
                lua,
                key,
                roll_id,
                p.item_id,
                p.random_property_id as i32,
                p.suffix_factor,
                &group(party.as_deref(), me.0),
                record.as_ref().map(|r| r as &dyn loot::Record),
            );
        }
        SessionEvent::LootRoll(p) => loot::rolled(
            lua,
            Key {
                target: p.looted_target,
                slot: p.item_slot,
            },
            p.roller,
            p.roll_number,
            p.roll_type,
        ),
        SessionEvent::LootRollWon(p) => loot::decided(
            lua,
            Key {
                target: p.looted_target,
                slot: p.item_slot,
            },
            p.winner,
        ),
        SessionEvent::LootAllPassed(p) => loot::decided(
            lua,
            Key {
                target: p.looted_target,
                slot: p.item_slot,
            },
            0,
        ),
        SessionEvent::Disconnected { .. } | SessionEvent::LoggedOut => {
            loot::clear(lua);
            benilla_ui::script::pfui_host::item_search::clear(lua);
        }
        _ => {}
    }
}

/// The records that landed for rolls that started without them (ClassicAPI's `OnItemLoaded`).
fn records_landed(
    script: Option<NonSend<UiScript>>,
    items: Res<crate::items::Items>,
    catalogs: crate::items::Rolls,
) {
    let Some(script) = script else { return };
    let mut waiting = loot::awaiting(script.lua());
    waiting.sort_unstable();
    waiting.dedup();
    for item_id in waiting {
        if let Some(info) = items.template(item_id, 0, crate::query_cache::Ask::Read) {
            let record = Record {
                item_id,
                info,
                catalogs: catalogs.get(),
            };
            loot::item_loaded(script.lua(), item_id, &record);
        }
    }
}
