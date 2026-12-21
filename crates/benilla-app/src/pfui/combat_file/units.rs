//! The movement file's unit lines ([`benilla_pfui::unit_lines`]): each frame, while the file is
//! open, a walk over the players, creatures and pets in view writes the look, name, state and
//! power of a unit new to view or changed, and `UNIT_GONE` for one that left. Out of world (no
//! player object, or under a loading screen) the walk finds nothing, which is not every unit
//! leaving, so it waits; a new header writes every unit again.
//!
//! Follows ClassicAPI's `combatlog/UnitInfo.cpp`.

use std::collections::HashMap;
use std::time::SystemTime;

use benilla_pfui::combat_file::{self as cf, Kind};
use benilla_pfui::unit_lines as ul;
use benilla_protocol::OwnerFallback;
use benilla_ui::script::UiScript;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use super::movement::{write_movement, MovementLog};
use crate::names::NameCache;
use crate::net::ObjectStore;
use crate::query_cache::Ask;
use crate::ui_unit::tooltip_facts::{owner_title, StudySources, TooltipSources};

pub(super) fn register(app: &mut App) {
    app.add_systems(Last, write_units.after(write_movement));
}

/// What a unit's lines read beside its own descriptor.
#[derive(SystemParam)]
struct UnitSources<'w, 's> {
    units: Query<
        'w,
        's,
        (
            &'static crate::net::Guid,
            &'static ObjectStore,
            Option<&'static crate::net::UnitSpeeds>,
            Option<&'static crate::creature_anim::Engaged>,
        ),
    >,
    position: crate::pfui::unit_position::UnitPositionLive<'w, 's>,
    relations: crate::target::RelationWorld<'w, 's>,
    names: Option<Res<'w, NameCache>>,
    tables: crate::ui_unit::SnapshotTables<'w>,
    loading: Option<Res<'w, crate::loading_screen::LoadingScreen>>,
    map: Option<Res<'w, benilla_world::world_map::CurrentMap>>,
}

fn write_units(
    script: Option<NonSend<UiScript>>,
    mut mv: ResMut<MovementLog>,
    mut walk: Local<ul::Units>,
    src: UnitSources,
) {
    if !mv.is_open() {
        walk.clear();
        return;
    }
    if src.loading.as_deref().is_some_and(|l| l.covering()) {
        return;
    }
    let Some(me) = src.relations.me() else {
        return;
    };
    let fallback = NameCache::default();
    let names = src.names.as_deref().unwrap_or(&fallback);
    let relations = src.relations.get();
    let types = src.tables.types(names);
    let stores: HashMap<u64, &ObjectStore> = src.units.iter().map(|(g, s, ..)| (g.0, s)).collect();
    let object = |guid: u64| stores.get(&guid).copied();
    let tooltip = TooltipSources {
        names,
        catalog: src.tables.catalog(),
        object: &object,
        study: StudySources::default(),
    };
    // The tooltip's owner line as the client words it (`FUN_UNIT_OWNER_TITLE`): its template
    // filled with the owner's name, `UNKNOWNOBJECT` for an owner the name cache lacks.
    let title = |store: &ObjectStore| -> String {
        let Some(owner) = owner_title(store, types.of(store), &tooltip) else {
            return String::new();
        };
        let Some(script) = script.as_deref() else {
            return String::new();
        };
        let name = owner
            .name
            .unwrap_or_else(|| script.global_text("UNKNOWNOBJECT"));
        script
            .global_text(owner.kind.key())
            .replacen("%s", &name, 1)
    };
    let mut found = Vec::new();
    for (guid, store, speeds, engaged) in &src.units {
        let guid = guid.0;
        // Most objects are items: the GUID's type skips them.
        if !matches!(cf::kind(guid), Kind::Player | Kind::Creature | Kind::Pet) || !store.is_unit()
        {
            continue;
        }
        let f = &store.0;
        let speeds = speeds.map_or([0.0; 5], |s| {
            let s = &s.0;
            [s.walk, s.run, s.run_back, s.swim, s.swim_back]
        });
        let place = ul::Place {
            position: src.position.in_view(guid).map_or([0.0; 3], |(p, _)| p),
            facing: src.position.facing(guid).unwrap_or(0.0),
            speeds,
        };
        let look = ul::Look {
            display: f.unit_displayid().unwrap_or(0) as u32,
            native_display: f.unit_native_displayid().unwrap_or(0) as u32,
            mount_display: f.unit_mount_display_id(),
            scale: f.object_scale_x().unwrap_or(0.0),
            bytes1: f.unit_bytes_1().unwrap_or(0),
            bytes2: f.unit_bytes_2().unwrap_or(0),
            held_display: [0, 1, 2].map(|i| f.unit_virtual_item_display(i).unwrap_or(0)),
            held_info: [0, 1, 2, 3, 4, 5].map(|i| f.unit_virtual_item_info_word(i).unwrap_or(0)),
        };
        let unit = src.relations.unit_of(guid, store);
        let relation = ul::Relation {
            player_controlled: unit.player_controlled(),
            reaction: u32::from(relations.reaction(&unit, &me)) & 7,
            attacks_player: relations.can_attack(&unit, &me),
            attackable: relations.can_attack(&me, &unit),
            pvp: relations.is_pvp(&unit),
        };
        let state = ul::State {
            target: f.unit_target().unwrap_or(0),
            owner: f.unit_owner(OwnerFallback::CreatedBy).unwrap_or(0),
            attack_target: engaged.map_or(0, |e| e.0),
            flags: f.unit_flags(),
            level: f.unit_level().unwrap_or(0),
            faction: f.unit_faction_template().unwrap_or(0),
            dynamic_flags: f.unit_dynamic_flags(),
            reaction: relation.reaction,
            selection: ul::selection(&relation),
            owner_title: title(store),
        };
        let power_type = f.unit_power_type();
        let vitals = ul::Vitals {
            health: f.unit_health().unwrap_or(0),
            max_health: f.unit_max_health().unwrap_or(0),
            power_type: u32::from(power_type),
            power: f.unit_power(power_type).unwrap_or(0),
            max_power: f.unit_max_power(power_type).unwrap_or(0),
        };
        // The namer's passive peek: the name cache, the pet's or the creature record's; no ask.
        let name = names
            .resolve_unit(guid, Some(store), Ask::Read)
            .unwrap_or_default()
            .to_string();
        found.push(ul::Unit {
            guid,
            place,
            look,
            name,
            state,
            vitals,
        });
    }
    let map = src.map.as_deref().map_or(0, |m| i64::from(m.0));
    let generation = mv.headers();
    let live = |guid: u64| stores.get(&guid).and_then(|s| s.0.object_entry());
    let lines = mv.format(map, &live, |cx| walk.walk(generation, &found, cx));
    let now = SystemTime::now();
    for line in lines {
        mv.emit(now, &line);
    }
}
