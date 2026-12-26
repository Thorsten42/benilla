//! Extra unit tokens read the same held-unit projection as stock target chains: the frame's feed of
//! it, whose changes raise the layer's own events, and the getters' answers at the call.

use crate::pfui::units as built;
use benilla_protocol::ObjectFields;
use benilla_ui::script::live::LiveAsk;
use benilla_ui::script::pfui_host::player_stats::{CastSpeedQuery, SchoolDamageQuery};
use benilla_ui::script::{pfui_host::units, UiScript};
use bevy::prelude::*;

pub(crate) fn register(app: &mut App) {
    app.add_systems(Update, feed.in_set(crate::pfui::InputSnapshots));
}

/// A unit's traits, `creature_type` as the engine resolves it.
fn traits(creature_type: u32, fields: &ObjectFields) -> units::Traits {
    units::Traits {
        creature_type,
        created_by_spell: fields.unit_created_by_spell().unwrap_or(0),
        minion_owner: fields
            .unit_charmed_by()
            .or_else(|| fields.unit_created_by())
            .unwrap_or(0),
    }
}

impl super::live::UnitFeedLive<'_, '_> {
    /// The layer's questions about a held unit, off its object as of here.
    pub(super) fn answer_layer(&self, ask: &mut LiveAsk<'_>) -> bool {
        let fields = |guid| self.held(guid).map(|(_, store)| &store.0);
        ask.answer(|q: &units::RawUnitQuery| Some(fields(q.0).map(built::raw)))
            || ask.answer(|q: &units::PowerQuery| {
                Some(fields(q.0).and_then(|fields| built::power(q.0, fields)))
            })
            || ask.answer(|q: &units::TraitsQuery| {
                let names = self.state.names.as_deref()?;
                let types = self.state.tables.types(names);
                let unit = self.held(q.0);
                Some(unit.map(|(_, store)| traits(types.of(store), &store.0)))
            })
            || ask.answer(|q: &units::CreatureEntryQuery| {
                Some(fields(q.0).and_then(|fields| built::entry(q.0, fields)))
            })
            || ask.answer(|q: &units::RaidMarkQuery| {
                let board = &self.state.group.as_deref()?.raid_targets;
                board.get(usize::from(q.0).checked_sub(1)?).copied()
            })
            || ask.answer(|q: &units::MarkedUnitQuery| {
                let board = &self.state.group.as_deref()?.raid_targets;
                let marked = usize::from(q.0)
                    .checked_sub(1)
                    .and_then(|mark| board.get(mark).copied())
                    .filter(|guid| *guid != 0);
                Some(marked.filter(|guid| self.held(*guid).is_some()))
            })
            || ask.answer(|_: &SchoolDamageQuery| {
                Some(
                    self.player()
                        .map_or([0; 7], |(_, store)| built::school_damage(&store.0)),
                )
            })
            || ask.answer(|q: &CastSpeedQuery| {
                Some(fields(q.0).and_then(|fields| fields.unit_mod_cast_speed()))
            })
    }
}

fn feed(
    script: Option<NonSend<UiScript>>,
    tables: super::SnapshotTables,
    stores: Query<(&crate::net::Guid, Ref<crate::net::ObjectStore>)>,
    self_q: Query<&crate::net::ObjectStore, With<crate::net::SelfPlayer>>,
    names: Res<crate::names::NameCache>,
    commands: Res<crate::net::NetCommands>,
    relations: crate::target::RelationWorld,
    group: Res<crate::ui_party::GroupState>,
    guild: Res<crate::ui_guild::GuildState>,
    mut removed: RemovedComponents<crate::net::ObjectStore>,
    mut memo: Local<crate::ui_script::VmMemo<bool>>,
) {
    let Some(script) = script else { return };
    // Cleared against a new VM, which is told everything once.
    let memo = memo.get(&script);
    let despawned = removed.read().count() != 0;
    if *memo
        && !despawned
        && !names.is_changed()
        && !group.is_changed()
        && !guild.is_changed()
        && !stores.iter().any(|(_, store)| store.is_changed())
    {
        return;
    }
    let by_guid = |guid: u64| {
        stores
            .iter()
            .find(|(id, _)| id.0 == guid)
            .map(|(_, store)| store.into_inner())
    };
    // What a held unit's snapshot reads, as the live unit reads build it.
    let held = super::held::HeldUnits {
        names: &names,
        group: &group,
        self_store: self_q.single().ok(),
        unit_names: tables.unit_names(),
        types: tables.types(&names),
        rel: relations.get(),
        me: relations.me(),
        tooltip: super::tooltip_facts::TooltipSources {
            names: &names,
            catalog: tables.catalog(),
            object: &by_guid,
            study: tables.study(),
        },
        guild: &guild,
    };
    units::set_traits(
        script.lua(),
        stores
            .iter()
            .filter(|(_, store)| store.is_unit())
            .map(|(guid, store)| (guid.0, traits(held.types.of(&store), &store.0))),
    );
    units::set_unit_states(
        script.lua(),
        stores
            .iter()
            .filter(|(_, store)| store.is_unit())
            .map(|(guid, store)| {
                // The name `GetUnitName` reads, a miss asked as the stock getter asks it.
                let name = names
                    .resolve_unit(
                        guid.0,
                        Some(&store),
                        crate::query_cache::Ask::New(&commands),
                    )
                    .map(str::to_string);
                (
                    guid.0,
                    held.state_named(&store, guid.0, name),
                    store.0.unit_target().unwrap_or(0),
                )
            }),
    );
    *memo = true;
}
