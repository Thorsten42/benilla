//! The replay's damage meter. The recording's combat lines are mapped to the meter's events as the
//! live meter maps its entries: the same subevents, the same melee spell, absorbed damage counted, a
//! minion's deeds credited to its owner, creatures keyed by creature ID. Who is an ally and who is
//! an enemy comes from each line's own flags, as the recorder's client set them; the recorder
//! itself is the player whose flags carry `AFFILIATION_MINE`.
//!
//! A stretch is one session: it opens at the hit that would start one live
//! ([`MeterEvent::starts_session`]) and stays open, so the meter at a time shows the fight up to
//! that time. A pet's owner is the player that owned it in the movement file's state at the time,
//! else in its first state; without a movement file a pet stays its own unit.
//!
//! Follows ClassicAPI's `replay/Meter.cpp`.

use std::sync::Arc;

use mlua::Lua;

use super::recording::{appearance_at, state_at, CombatEvent, Recording};
use crate::combat_log::AFFILIATION_MINE;
use crate::damage_meter::totals::{Actor, EventKind, Meter, MeterEvent, MeterUnit};
use crate::damage_meter::{
    AFFILIATION_GROUP, MELEE_SPELL, REACTION_ENEMY, TYPE_GUARDIAN, TYPE_PET,
};

const MINION_FLAGS: u32 = TYPE_PET | TYPE_GUARDIAN;

/// The meter and how far it was fed: the recording, its next event, and the time it was fed up to.
pub(super) struct State {
    meter: Meter,
    fed: Option<Arc<Recording>>,
    next: usize,
    time: i32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            meter: Meter::default(),
            fed: None,
            next: 0,
            time: i32::MIN,
        }
    }
}

impl State {
    /// `Forget`: drops what was fed, as a new replay is loaded.
    pub(super) fn forget(&mut self) {
        *self = Self::default();
    }

    /// `At`: the meter fed with the recording's events up to `t`. A later time feeds on from where
    /// it stopped; an earlier one, or another recording, starts over.
    pub(super) fn at(&mut self, lua: &Lua, r: &Arc<Recording>, t: i32) -> &Meter {
        if !self.fed.as_ref().is_some_and(|fed| Arc::ptr_eq(fed, r)) || t < self.time {
            self.meter.reset();
            self.fed = Some(r.clone());
            self.next = 0;
        }
        self.time = t;
        while let Some(e) = r.events.get(self.next).filter(|e| e.t <= t) {
            self.next += 1;
            let Some(event) = event_of(lua, r, e) else {
                continue;
            };
            if !self.meter.is_open() && event.starts_session() {
                self.meter.open(i64::from(e.t), "");
            }
            self.meter.feed(&event);
        }
        &self.meter
    }
}

fn is_pet_guid(guid: &str) -> bool {
    guid.starts_with("Pet-")
}

/// `DamageMeter::CreatureKey`: one key per creature template, as the live meter keys them.
fn creature_key(creature_id: u32) -> u64 {
    (0xf130u64 << 48) | u64::from(creature_id)
}

/// `UnitOf`: the meter's unit for the recording's unit `index`, by the line's `flags`.
fn unit_of(lua: &Lua, r: &Recording, index: i32, flags: u32, t: i32) -> MeterUnit {
    let Some(u) = usize::try_from(index).ok().and_then(|i| r.units.get(i)) else {
        return MeterUnit::default();
    };
    let is_pet = is_pet_guid(&u.guid) || flags & MINION_FLAGS != 0;
    let mut m = MeterUnit {
        name: super::unit_name(lua, u),
        ally: flags & AFFILIATION_GROUP != 0,
        enemy: flags & REACTION_ENEMY != 0,
        is_player: u.player,
        is_pet,
        is_local_player: u.player && flags & AFFILIATION_MINE != 0,
        ..MeterUnit::default()
    };
    if u.player {
        if let Some(look) = appearance_at(u, t) {
            // `DamageMeter::SetPlayerDetails`.
            m.class_filename = crate::creature::class_token(lua, look.class_id).unwrap_or_default();
            m.faction_group = crate::creature::faction_group(lua, look.race).unwrap_or_default();
        }
    } else if !is_pet {
        m.creature_id = u.creature_id;
    }
    // `DamageMeter::Classification`: the creature cache's rank, rank 0's word without one.
    let rank = (m.creature_id != 0)
        .then(|| benilla_ui::script::pfui_host::data_loads::creature_record(lua, m.creature_id))
        .flatten()
        .map_or(0, |record| record.rank);
    m.classification =
        benilla_ui::script::pfui_host::units::classification_of_rank(rank).to_string();
    if m.creature_id != 0 {
        m.key = creature_key(m.creature_id);
    } else {
        m.key = index as u64 + 1;
        m.guid = u.guid.clone();
    }
    m
}

/// `OwnerOf`: the player that owns minion `index` at `t`, `None` for none.
fn owner_of(r: &Recording, index: usize, flags: u32, t: i32) -> Option<usize> {
    let u = &r.units[index];
    if flags & MINION_FLAGS == 0 && !is_pet_guid(&u.guid) {
        return None;
    }
    let state = state_at(u, t).or_else(|| u.states.first().map(|(_, s)| s))?;
    let owner = usize::try_from(state.owner).ok()?;
    (owner != index && r.units.get(owner).is_some_and(|o| o.player)).then_some(owner)
}

/// `ActorOf`: the side of an event as the meter credits it, a minion's to its owner with the
/// minion's name kept.
fn actor_of(lua: &Lua, r: &Recording, index: i32, flags: u32, t: i32) -> Actor {
    let owner = usize::try_from(index)
        .ok()
        .filter(|&i| i < r.units.len())
        .and_then(|i| owner_of(r, i, flags, t).map(|o| (i, o)));
    match owner {
        None => Actor {
            unit: unit_of(lua, r, index, flags, t),
            pet_name: String::new(),
        },
        Some((minion, owner)) => Actor {
            unit: unit_of(lua, r, owner as i32, flags & !MINION_FLAGS, t),
            pet_name: super::unit_name(lua, &r.units[minion]),
        },
    }
}

/// `EventOf`: the meter's event for a line, `None` for one it does not count. Environmental damage
/// has no source and is left out, as live.
fn event_of(lua: &Lua, r: &Recording, e: &CombatEvent) -> Option<MeterEvent> {
    let mut out = match e.kind.as_str() {
        "SWING_DAMAGE"
        | "RANGE_DAMAGE"
        | "SPELL_DAMAGE"
        | "SPELL_PERIODIC_DAMAGE"
        | "DAMAGE_SHIELD"
        | "DAMAGE_SPLIT" => {
            let mut out = MeterEvent::new(EventKind::Damage);
            out.spell_id = if e.kind == "SWING_DAMAGE" {
                MELEE_SPELL
            } else {
                e.spell_id
            };
            out.amount = f64::from(e.amount);
            out.overkill = f64::from(e.over_amount);
            out.absorbed = f64::from(e.absorbed);
            out
        }
        // A hit that was absorbed whole is logged as a miss.
        _ if e.miss_type == "ABSORB" => {
            let mut out = MeterEvent::new(EventKind::Damage);
            out.spell_id = if e.kind == "SWING_MISSED" {
                MELEE_SPELL
            } else {
                e.spell_id
            };
            out.absorbed = f64::from(e.absorbed);
            out
        }
        "SPELL_HEAL" | "SPELL_PERIODIC_HEAL" => {
            let mut out = MeterEvent::new(EventKind::Heal);
            out.spell_id = e.spell_id;
            out.amount = f64::from(e.amount);
            out.overhealing = f64::from(e.over_amount);
            out
        }
        "SPELL_INTERRUPT" => {
            let mut out = MeterEvent::new(EventKind::Interrupt);
            out.spell_id = e.extra_spell_id;
            out
        }
        "SPELL_DISPEL" => {
            let mut out = MeterEvent::new(EventKind::Dispel);
            out.spell_id = e.extra_spell_id;
            out
        }
        "UNIT_DIED" => {
            let mut out = MeterEvent::new(EventKind::Death);
            out.spell_id = e.spell_id;
            out
        }
        _ => return None,
    };
    let needed = if out.kind == EventKind::Death {
        e.dest
    } else {
        e.source
    };
    if needed < 0 {
        return None;
    }
    out.time_ms = i64::from(e.t);
    out.periodic = e.kind.starts_with("SPELL_PERIODIC_");
    out.instanced =
        out.kind == EventKind::Damage && crate::map_info::is_dungeon_or_raid(lua, r.map);
    // Only the source is credited to its owner: a pet that takes a hit or dies is its own unit,
    // as live.
    out.source = actor_of(lua, r, e.source, e.source_flags, e.t);
    out.dest.unit = unit_of(lua, r, e.dest, e.dest_flags, e.t);
    Some(out)
}
