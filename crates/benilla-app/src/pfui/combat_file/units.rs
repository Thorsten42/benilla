//! The movement file's unit lines ([`benilla_pfui::unit_lines`]): each frame, while the file is
//! open, a walk over the players, creatures and pets in view writes the look, a player's dress,
//! the name, state, power, auras and cast of a unit new to view or changed, and `UNIT_GONE` for
//! one that left. Out of world (no
//! player object, or under a loading screen) the walk finds nothing, which is not every unit
//! leaving, so it waits; a new header writes every unit again.
//!
//! Follows ClassicAPI's `combatlog/UnitInfo.cpp`.

use std::collections::HashMap;
use std::time::SystemTime;

use benilla_pfui::combat_file::{self as cf, Kind};
use benilla_pfui::unit_lines as ul;
use benilla_protocol::{OwnerFallback, SessionEvent, SessionEventKind};
use benilla_ui::script::UiScript;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use super::movement::{write_movement, MovementLog};
use crate::names::NameCache;
use crate::net::NetHandlerApp;
use crate::net::ObjectStore;
use crate::query_cache::Ask;
use crate::ui_unit::tooltip_facts::{owner_title, StudySources, TooltipSources};

pub(super) fn register(app: &mut App) {
    app.init_resource::<CastStarts>()
        .net_handler(SessionEventKind::SpellStart, note_cast_start)
        .add_systems(Last, write_units.after(write_movement));
}

/// Each caster's last `SMSG_SPELL_START`: its spell and cast time, kept while the file is open.
#[derive(Resource, Default)]
struct CastStarts(HashMap<u64, (u32, u32)>);

fn note_cast_start(
    In(event): In<SessionEvent>,
    mv: Res<MovementLog>,
    mut starts: ResMut<CastStarts>,
) {
    if let SessionEvent::SpellStart {
        caster,
        spell_id,
        cast_time_ms,
        ..
    } = event
    {
        if mv.is_open() {
            starts.0.insert(caster, (spell_id, cast_time_ms));
        }
    }
}

/// The visible item's enchant slots (`CGItem`'s seven).
const ITEM_ENCHANTS: u8 = 7;

/// `UNIT_AURA` slots from which an aura is harmful.
const HARMFUL_SLOTS: usize = 32;

/// A unit in view as its lines read it: its descriptor, speeds and attack target.
type UnitRow = (
    Entity,
    &'static crate::net::Guid,
    &'static ObjectStore,
    Option<&'static crate::net::UnitSpeeds>,
    Option<&'static crate::creature_anim::Engaged>,
);

/// What a unit's lines read beside its own descriptor.
#[derive(SystemParam)]
struct UnitSources<'w, 's> {
    units: Query<'w, 's, UnitRow>,
    position: crate::pfui::unit_position::UnitPositionLive<'w, 's>,
    relations: crate::target::RelationWorld<'w, 's>,
    names: Option<Res<'w, NameCache>>,
    tables: crate::ui_unit::SnapshotTables<'w>,
    loading: Option<Res<'w, crate::loading_screen::LoadingScreen>>,
    map: Option<Res<'w, benilla_world::world_map::CurrentMap>>,
    castings: Query<'w, 's, &'static crate::creature_anim::Casting>,
    starts: ResMut<'w, CastStarts>,
    enchants: Option<Res<'w, crate::items::Enchants>>,
    guild: Option<Res<'w, crate::ui_guild::GuildState>>,
    teams: Option<Res<'w, crate::chr_classes::RacePvpTeams>>,
    filter: Option<Res<'w, crate::text_filter::TextFilter>>,
    switches: Option<Res<'w, crate::text_filter::TextFilterSwitches>>,
}

fn write_units(
    script: Option<NonSend<UiScript>>,
    mut mv: ResMut<MovementLog>,
    mut walk: Local<ul::Units>,
    mut src: UnitSources,
) {
    if !mv.is_open() {
        walk.clear();
        src.starts.0.clear();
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
    let stores: HashMap<u64, &ObjectStore> =
        src.units.iter().map(|(_, g, s, ..)| (g.0, s)).collect();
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
    let global = |key: &str| {
        script
            .as_deref()
            .map(|s| s.global_text(key))
            .filter(|s| !s.is_empty())
    };
    let catalog = src.tables.catalog();
    let mut found = Vec::new();
    for (entity, guid, store, speeds, engaged) in &src.units {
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
        let dress = (cf::kind(guid) == Kind::Player).then(|| {
            dress(
                store,
                &name,
                src.enchants.as_deref(),
                src.guild.as_deref(),
                src.teams.as_deref(),
                &global,
            )
        });
        // Deviation: a slot whose `AURAFLAGS` nibble shows no effect reads empty, as the rest of
        // the layer reads auras, where the DLL takes the raw spell id; and the polarity is the
        // slot range, the DLL's rule off Turtle, where on Turtle it reads the flag nibble.
        // Reason: the layer's descriptor readers keep a cleared slot's stale id out, and this
        // server's nibble polarity is not detected anywhere in the layer.
        let mut auras = ul::Auras::default();
        for a in f.unit_auras() {
            let slot = usize::from(a.slot);
            auras.spell[slot] = a.spell_id;
            auras.harmful[slot] = slot >= HARMFUL_SLOTS;
            auras.stacks[slot] = a.stacks;
        }
        // The cast under way (`CGUnit +0xC8C`) with the cast time its `SMSG_SPELL_START` gave,
        // and the channel.
        let casting = src.castings.get(entity).map_or(0, |c| c.spell_id);
        let mut cast = ul::Cast {
            channel: f.unit_channel_spell(),
            ..ul::Cast::default()
        };
        if let Some(&(spell, ms)) = src.starts.0.get(&guid) {
            if casting != 0 && spell == casting && ms != 0 {
                cast.spell = spell;
                cast.cast_ms = ms;
            }
        }
        found.push(ul::Unit {
            guid,
            place,
            look,
            dress,
            name,
            state,
            vitals,
            auras,
            cast,
        });
    }
    // A caster no longer in view drops its start, as `UNIT_GONE` drops it in the DLL.
    src.starts.0.retain(|guid, _| stores.contains_key(guid));
    // `LogsAura` and `LogsAuraStacks` (`combatlog/Entry.cpp`): not hidden (no record, no name,
    // or `SPELL_ATTR_DO_NOT_DISPLAY`/`DO_NOT_LOG`), and not passive, or a spell that stacks.
    let shown = |id: u32| {
        catalog
            .and_then(|c| c.get(id))
            .filter(|d| d.attributes & 0x180 == 0 && !d.name.is_empty())
    };
    let logs_aura = |id: u32| shown(id).is_some_and(|d| !d.passive);
    let logs_aura_stacks = |id: u32| shown(id).is_some_and(|d| d.stack_amount > 1);
    // `GetGuildInfo`'s rank name through the profanity mask's cache (`0x4c9402`).
    let mask = |text: &str| {
        let mut text = text.to_string();
        if let Some(filter) = src.filter.as_deref() {
            let on = src.switches.as_deref().is_none_or(|s| s.profanity);
            filter.mask_cached(on, &mut text);
        }
        text
    };
    let rules = ul::Rules {
        logs_aura: &logs_aura,
        logs_aura_stacks: &logs_aura_stacks,
        mask: &mask,
    };
    let map = src.map.as_deref().map_or(0, |m| i64::from(m.0));
    let generation = mv.headers();
    let live = |guid: u64| stores.get(&guid).and_then(|s| s.0.object_entry());
    let lines = mv.format(map, &live, |cx| walk.walk(generation, &found, &rules, cx));
    let now = SystemTime::now();
    for line in lines {
        mv.emit(now, &line);
    }
}

/// A player's `PLAYER_INFO` fields (`CGUnit_C::BuildCharacterComponent`'s inputs): race, class
/// and sex, skin, face and hair from `PLAYER_BYTES`/`_2`, the flags, the 19 visible items with the
/// enchant each shows, its guild's tabard, rank and names from the guild cache, and its name with
/// its PvP title.
fn dress(
    store: &ObjectStore,
    name: &str,
    enchants: Option<&crate::items::Enchants>,
    guild: Option<&crate::ui_guild::GuildState>,
    teams: Option<&crate::chr_classes::RacePvpTeams>,
    global: &dyn Fn(&str) -> Option<String>,
) -> ul::Dress {
    let f = &store.0;
    let bytes = f.player_bytes().unwrap_or(0);
    let mut d = ul::Dress {
        race: u32::from(f.unit_race().unwrap_or(0)),
        class: u32::from(f.unit_class().unwrap_or(0)),
        sex: u32::from(f.unit_gender().unwrap_or(0)),
        skin: bytes & 0xff,
        face: (bytes >> 8) & 0xff,
        hair_style: (bytes >> 16) & 0xff,
        hair_color: bytes >> 24,
        facial_hair: f.player_bytes_2().unwrap_or(0) & 0xff,
        flags: f.player_flags(),
        ..ul::Dress::default()
    };
    for (slot, worn) in d.worn.iter_mut().enumerate() {
        let slot = slot as u8;
        worn.item = f.player_visible_item_entry(slot).unwrap_or(0);
        if worn.item == 0 {
            continue;
        }
        // `ShownEnchant`: `GetItemDescVisual`'s walk, the first enchant with an item visual.
        worn.enchant = (0..ITEM_ENCHANTS)
            .filter_map(|j| f.player_visible_item_enchant(slot, j))
            .find(|&id| {
                enchants
                    .and_then(|e| e.0.visual(id))
                    .is_some_and(|v| v != 0)
            })
            .unwrap_or(0);
    }
    let guild_id = f.player_guild_id();
    if guild_id != 0 {
        d.guild_rank = f.player_guild_rank() as i32;
        // Deviation: the guild cache is read without asking, where the DLL asks the server for a
        // guild it lacks (`GetGuildInfo`'s query). Reason: the engine asks for the guild of every
        // player it draws in a tabard, and a peek keeps this walk from queuing a query a frame;
        // the changed dress writes a new line once the record lands.
        if let Some(guild) = guild {
            if let Some(g) = crate::ui_guild::cached_unit_guild(f, guild) {
                d.guild_name = g.name;
                d.rank_name = g.rank_name;
            }
            if let Some(emblem) = guild.own_emblem_record(guild_id) {
                d.emblem = emblem;
            }
        }
    }
    d.pvp_name = pvp_name(store, name, teams, global);
    d
}

/// `GetPvPName` with the rank (`0x609370`'s player legs): a ranked player's title around the
/// name, then its city-protector medal on a line of its own; an unranked player's Turtle title
/// under the name; else the name. A name the cache lacks reads `UNKNOWNOBJECT`.
fn pvp_name(
    store: &ObjectStore,
    name: &str,
    teams: Option<&crate::chr_classes::RacePvpTeams>,
    global: &dyn Fn(&str) -> Option<String>,
) -> String {
    let f = &store.0;
    let name = if name.is_empty() {
        global("UNKNOWNOBJECT").unwrap_or_default()
    } else {
        name.to_string()
    };
    let rank = f.player_pvp_rank().unwrap_or(0);
    let medal = f.player_pvp_medal().unwrap_or(0);
    if rank != 0 {
        let key = benilla_ui::script::RankTitle {
            rank,
            team: f
                .unit_race()
                .zip(teams)
                .map_or(-1, |(race, teams)| teams.team(race)),
            female: f.unit_gender() == Some(1),
        };
        let Some(mut out) = benilla_ui::script::decorated_name(global, key, &name) else {
            return name;
        };
        if medal != 0 {
            if let Some(line) = global(&format!("PVP_MEDAL{medal}")) {
                out.push('\n');
                out.push_str(&line);
            }
        }
        return out;
    }
    match benilla_ui::script::medal_line(global, medal) {
        Some(line) => format!("{name}\n{line}"),
        None => name,
    }
}
