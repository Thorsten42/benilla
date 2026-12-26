//! Loading a stretch of a log (`C_CombatLogReplay.LoadReplay`). The movement file is read from its
//! start, as a unit's look and place at the stretch's start come from lines written any time
//! before it; of those, each unit keeps only its last key, look and time in view. The lines after
//! the stretch's end are read a little way on, so a move that runs past the end has its next key.
//! The combat log gives each unit's name, the units that never came into the recorder's view, and
//! the map when there is no movement file.
//!
//! Follows ClassicAPI's `replay/Load.cpp`.

use super::catalog;
use super::line::{self, Fields};
use super::recording::Appearance;
use super::recording::{
    AuraSpan, Cast, CastState, CombatEvent, GameClock, GameObject, GroundArea, Guild, Health, Key,
    KeyKind, Look, ObjectLook, Recording, Span, Speeds, Spline, Unit, UnitState, Vitals,
    MOVEFLAG_BACKWARD, MOVEFLAG_FALLING, MOVEFLAG_FORWARD, MOVEFLAG_STRAFE_LEFT,
    MOVEFLAG_STRAFE_RIGHT, MOVEFLAG_SWIMMING, MOVEFLAG_WALK_MODE,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// How far past the stretch's end the movement file is read.
const TAIL_MS: i64 = 10_000;
/// A unit's cast this soon after its death is the death's own spell, not the unit acting again.
const DEATH_SPELL_MS: i32 = 1000;
/// A `UNIT_CAST` that begins a cast this close to a `SPELL_CAST_START` of its spell is that
/// cast's: both come from one `SMSG_SPELL_START`, the log line from the message, the `UNIT_CAST`
/// from the frame after it.
const CAST_MATCH_MS: i32 = 500;
/// A cast with no success line that stopped this close to its end went off (a cast whose success
/// the log leaves out, as it does for opening a lock).
const WENT_OFF_MS: i32 = 300;
/// How long after its `SPELL_CAST_SUCCESS` a channel's `UNIT_CAST` can come: the server sends
/// `UNIT_FIELD_CHANNEL_SPELL` up to about a second after the `SMSG_SPELL_GO` that starts it.
const CHANNEL_LAG_MS: i32 = 2000;
/// A `SPELL_AURA_APPLIED` this close to the `UNIT_AURAS` line that first had its aura is that
/// aura's: the log's line comes from the aura handler, the `UNIT_AURAS` line from the walk of the
/// same frame or the next.
const AURA_MATCH_MS: i32 = 500;

const PLAYER_FLAG_HIDE_HELM: u32 = 0x400;
const PLAYER_FLAG_HIDE_CLOAK: u32 = 0x800;
/// A GUID field's "none".
const NO_GUID: &str = "0000000000000000";
const SLOTS: usize = 19;

/// One aura of a `UNIT_AURAS` line.
#[derive(Clone, Copy)]
struct AuraSlot {
    spell_id: u32,
    harmful: bool,
    stacks: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChangeKind {
    Applied,
    Refreshed,
    Removed,
    Dose,
}

/// A combat line's change to a unit's auras.
#[derive(Clone, Copy)]
struct AuraChange {
    t: i32,
    unit: i32,
    kind: ChangeKind,
    spell_id: u32,
    debuff: bool,
    caster: i32,
    /// A dose's.
    stacks: u32,
}

pub(super) fn is_unit_guid(guid: &str) -> bool {
    guid.starts_with("Player-") || guid.starts_with("Creature-") || guid.starts_with("Pet-")
}

/// The ID in `Creature-0-0-<map>-0-<id>-<spawn>` (a game object's the same way).
pub(super) fn creature_id(guid: &str) -> u32 {
    let mut parts = guid.splitn(6, '-');
    for _ in 0..5 {
        if parts.next().is_none() {
            return 0;
        }
    }
    let rest = parts.next().unwrap_or("");
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    rest[..digits].parse().unwrap_or(0)
}

/// Adds a value to a timeline; before the stretch only the last counts.
fn add_at<T>(timeline: &mut Vec<(i32, T)>, t: i32, value: T) {
    match timeline.last_mut() {
        Some(last) if t < 0 && last.0 < 0 => *last = (t, value),
        _ => timeline.push((t, value)),
    }
}

/// A key, with its path for a spline key. Before the stretch only the last key counts, so a key
/// there replaces the one before it (and that key's path, the unit's last).
fn add_key(unit: &mut Unit, mut key: Key, spline: Option<Spline>) {
    let replace = key.t < 0 && unit.keys.last().is_some_and(|last| last.t < 0);
    if replace
        && unit
            .keys
            .last()
            .is_some_and(|last| last.kind == KeyKind::Spline)
    {
        unit.splines.pop();
    }
    if let Some(spline) = spline {
        unit.splines.push(spline);
        key.spline = unit.splines.len() as i32 - 1;
    }
    match unit.keys.last_mut() {
        Some(last) if replace => *last = key,
        _ => unit.keys.push(key),
    }
}

fn add_cast_state(unit: &mut Unit, state: CastState) {
    match unit.cast_states.last_mut() {
        Some(last) if state.t < 0 && last.t < 0 => *last = state,
        _ => unit.cast_states.push(state),
    }
}

/// The unit leaves view, and with it any cast it had under way. A time in view that ended before
/// the stretch is dropped.
fn close(unit: &mut Unit, t: i32) {
    if unit
        .cast_states
        .last()
        .is_some_and(|state| state.spell != 0 || state.channel != 0)
    {
        add_cast_state(
            unit,
            CastState {
                t,
                ..CastState::default()
            },
        );
    }
    let Some(span) = unit.spans.last_mut() else {
        return;
    };
    if span.to != i32::MAX {
        return;
    }
    span.to = t;
    if t < 0 {
        unit.spans.pop();
    }
}

/// Every field from `rest` on, as numbers (more fields than [`Fields`] keeps).
fn numbers<T: std::str::FromStr + Default>(rest: &str) -> Vec<T> {
    if rest.is_empty() {
        return Vec::new();
    }
    rest.split(',')
        .map(|field| field.trim().parse().unwrap_or_default())
        .collect()
}

/// The subevents Era gives an advanced block; it follows the spell prefix, or the unit parts on a
/// line without one (a swing, environmental damage).
fn has_advanced_block(kind: &str) -> bool {
    matches!(
        kind,
        "SPELL_CAST_SUCCESS"
            | "SWING_DAMAGE"
            | "SWING_DAMAGE_LANDED"
            | "SPELL_DAMAGE"
            | "SPELL_PERIODIC_DAMAGE"
            | "RANGE_DAMAGE"
            | "DAMAGE_SHIELD"
            | "ENVIRONMENTAL_DAMAGE"
            | "SPELL_HEAL"
            | "SPELL_PERIODIC_HEAL"
            | "SPELL_ENERGIZE"
            | "SPELL_PERIODIC_ENERGIZE"
            | "SPELL_DRAIN"
            | "SPELL_PERIODIC_DRAIN"
            | "SPELL_LEECH"
            | "SPELL_PERIODIC_LEECH"
    )
}

/// Where a line's suffix starts: after the unit parts, the spell prefix and the advanced block.
/// Environmental damage puts its type first.
fn suffix_at(kind: &str, advanced: bool) -> usize {
    let environmental = kind.starts_with("ENVIRONMENTAL_");
    let spell_prefix = !kind.starts_with("SWING_") && !environmental;
    (if spell_prefix { 12 } else { 9 })
        + if advanced && has_advanced_block(kind) {
            18
        } else {
            0
        }
        + usize::from(environmental)
}

struct Loader<'r> {
    r: &'r mut Recording,
    index: HashMap<String, i32>,
    /// Into `r.objects`.
    object_index: HashMap<String, usize>,
    /// Into `r.areas`, while in view.
    open_areas: HashMap<String, usize>,
    combat_map: i32,
    /// The `SPELL_CAST_START` each caster has open, by spell: an index into the events.
    open_casts: HashMap<u64, usize>,
    /// Each unit's `UNIT_AURAS` lines, by unit index, and the combat lines' aura changes.
    aura_lines: Vec<Vec<(i32, Vec<AuraSlot>)>>,
    aura_changes: Vec<AuraChange>,
    /// `COMBAT_LOG_VERSION`'s `ADVANCED_LOG_ENABLED`.
    advanced: bool,
}

impl<'r> Loader<'r> {
    fn new(r: &'r mut Recording) -> Self {
        Self {
            r,
            index: HashMap::new(),
            object_index: HashMap::new(),
            open_areas: HashMap::new(),
            combat_map: -1,
            open_casts: HashMap::new(),
            aura_lines: Vec::new(),
            aura_changes: Vec::new(),
            advanced: false,
        }
    }

    /// The unit's index, added when it is new.
    fn index_of(&mut self, guid: &str) -> i32 {
        if let Some(&i) = self.index.get(guid) {
            return i;
        }
        let i = self.r.units.len() as i32;
        let player = guid.starts_with("Player-");
        self.r.units.push(Unit {
            guid: guid.to_owned(),
            player,
            creature_id: if player { 0 } else { creature_id(guid) },
            ..Unit::default()
        });
        self.index.insert(guid.to_owned(), i);
        i
    }

    /// A unit GUID's index, -1 for none or not a unit.
    fn unit_or_none(&mut self, guid: &str) -> i32 {
        if is_unit_guid(guid) {
            self.index_of(guid)
        } else {
            -1
        }
    }

    fn get(&mut self, guid: &str) -> &mut Unit {
        let i = self.index_of(guid) as usize;
        &mut self.r.units[i]
    }

    /// The unit's index, or -1 when it is not known yet.
    fn find(&self, guid: &str) -> i32 {
        self.index.get(guid).copied().unwrap_or(-1)
    }

    /// The unit at a combat line's field `i`: before the stretch only a known one (a unit with no
    /// place in it is not added for a line before it).
    fn unit_at(&mut self, f: &Fields, i: usize, before: bool) -> i32 {
        let guid = f.get(i);
        if !is_unit_guid(guid) {
            -1
        } else if before {
            self.find(guid)
        } else {
            self.index_of(guid)
        }
    }

    /// After a header every unit is written again. The map is the one at the stretch's start, or
    /// the first one after it: the movement file opens a frame after the combat log, so a stretch
    /// from the log's start begins before the file's first header.
    fn header(&mut self, f: &Fields, t: i32) {
        for unit in &mut self.r.units {
            close(unit, t);
        }
        let guids: Vec<String> = self.r.objects.iter().map(|o| o.guid.clone()).collect();
        for guid in &guids {
            self.object_gone(guid, t);
        }
        let areas: Vec<String> = self.open_areas.keys().cloned().collect();
        for guid in &areas {
            self.object_gone(guid, t);
        }
        if t <= 0 || self.r.map < 0 {
            self.r.map = f.int(5);
        }
    }

    fn unit_info(&mut self, f: &Fields, t: i32) {
        let unit = self.get(f.get(1));
        if unit.spans.last().is_none_or(|span| span.to != i32::MAX) {
            // Into view: its place. Later UNIT_INFO places are not keys, as a look change
            // mid-path would stop the path.
            unit.spans.push(Span {
                from: t,
                to: i32::MAX,
            });
            let key = Key {
                t,
                kind: KeyKind::Snap,
                x: f.float(2),
                y: f.float(3),
                z: f.float(4),
                facing: f.float(5),
                ..Key::default()
            };
            add_key(unit, key, None);
        }
        let speeds = Speeds {
            walk: f.float(6),
            run: f.float(7),
            run_back: f.float(8),
            swim: f.float(9),
            swim_back: f.float(10),
        };
        add_at(&mut unit.speeds, t, speeds);
        let mut look = Look {
            display: f.int(11) as u32,
            native_display: f.int(12) as u32,
            mount_display: f.int(13) as u32,
            scale: f.float(14),
            bytes1: f.hex(15),
            bytes2: f.hex(16),
            ..Look::default()
        };
        for (i, display) in look.held_display.iter_mut().enumerate() {
            *display = f.int(17 + i) as u32;
        }
        for (i, info) in look.held_info.iter_mut().enumerate() {
            *info = f.hex(20 + i);
        }
        add_at(&mut unit.looks, t, look);
    }

    fn player_info(&mut self, f: &Fields, t: i32) {
        let mut a = Appearance {
            race: f.int(2) as u32,
            class_id: f.int(3) as u32,
            sex: f.int(4) as u32,
            skin: f.int(5) as u32,
            face: f.int(6) as u32,
            hair_style: f.int(7) as u32,
            hair_color: f.int(8) as u32,
            facial_hair: f.int(9) as u32,
            ..Appearance::default()
        };
        let flags = f.hex(10);
        a.hide_helm = flags & PLAYER_FLAG_HIDE_HELM != 0;
        a.hide_cloak = flags & PLAYER_FLAG_HIDE_CLOAK != 0;
        for i in 0..SLOTS {
            a.items[i] = f.int(11 + i * 2) as u32;
            a.enchants[i] = f.int(12 + i * 2) as u32;
        }
        let emblem = 11 + SLOTS * 2;
        for (i, part) in a.emblem.iter_mut().enumerate() {
            *part = f.int(emblem + i);
        }
        let unit = self.get(f.get(1));
        // The same appearance again is no change: the file writes every unit again after a
        // header, and again for a flag the model does not read (AFK, PvP).
        if unit.appearances.last().is_none_or(|(_, last)| *last != a) {
            add_at(&mut unit.appearances, t, a);
        }
        let at = emblem + 5;
        let mut guild = Guild {
            rank: f.int(at),
            name: f.text(at + 1),
            rank_name: f.text(at + 2),
        };
        if guild.rank < 0 || guild.name.is_empty() {
            guild = Guild::default();
        }
        if unit.guilds.last().is_none_or(|(_, last)| *last != guild) {
            add_at(&mut unit.guilds, t, guild);
        }
        let pvp_name = f.text(at + 3);
        if !pvp_name.is_empty()
            && unit
                .pvp_names
                .last()
                .is_none_or(|(_, last)| *last != pvp_name)
        {
            add_at(&mut unit.pvp_names, t, pvp_name);
        }
    }

    fn unit_speed(&mut self, f: &Fields, t: i32) {
        let unit = self.get(f.get(1));
        // Nothing to change before the unit's UNIT_INFO.
        let Some(&(_, mut speeds)) = unit.speeds.last() else {
            return;
        };
        let speed = f.float(3);
        match f.get(2) {
            "WALK" => speeds.walk = speed,
            "RUN" => speeds.run = speed,
            "RUN_BACK" => speeds.run_back = speed,
            "SWIM" => speeds.swim = speed,
            "SWIM_BACK" => speeds.swim_back = speed,
            _ => return, // TURN_RATE
        }
        add_at(&mut unit.speeds, t, speeds);
    }

    fn unit_cast(&mut self, f: &Fields, t: i32) {
        let state = CastState {
            t,
            spell: f.int(2) as u32,
            cast_ms: f.int(3) as u32,
            channel: f.int(4) as u32,
        };
        add_cast_state(self.get(f.get(1)), state);
    }

    fn unit_state(&mut self, f: &Fields, t: i32) {
        let state = UnitState {
            target: self.unit_or_none(f.get(2)),
            owner: self.unit_or_none(f.get(3)),
            flags: f.hex(4),
            level: f.int(5) as u32,
            faction: f.int(6) as u32,
            attack_target: self.unit_or_none(f.get(7)),
            dynamic_flags: f.hex(8),
            reaction: f.int(9) as u32,
            selection: f.int(10) as u32,
            owner_title: f.text(11),
        };
        add_at(&mut self.get(f.get(1)).states, t, state);
    }

    fn unit_power(&mut self, f: &Fields, t: i32) {
        let vitals = Vitals {
            health: f.int(2) as u32,
            max_health: f.int(3) as u32,
            power_type: f.int(4) as u32,
            power: f.int(5) as u32,
            max_power: f.int(6) as u32,
        };
        add_at(&mut self.get(f.get(1)).vitals, t, vitals);
    }

    /// `spellID, harmful, stacks` for each aura, from field 2 on: up to 48 auras, more fields than
    /// [`Fields`] keeps, so read from the rest of the line.
    fn unit_auras(&mut self, f: &Fields, t: i32) {
        let values: Vec<u32> = numbers(f.rest(2));
        let slots = values
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[spell_id, harmful, stacks]| AuraSlot {
                spell_id,
                harmful: harmful != 0,
                stacks,
            })
            .collect();
        let unit = self.index_of(f.get(1)) as usize;
        if self.aura_lines.len() <= unit {
            self.aura_lines.resize_with(unit + 1, Vec::new);
        }
        add_at(&mut self.aura_lines[unit], t, slots);
    }

    fn game_object_info(&mut self, f: &Fields, t: i32) {
        let guid = f.get(1);
        let i = match self.object_index.get(guid) {
            Some(&i) => i,
            None => {
                let i = self.r.objects.len();
                self.r.objects.push(GameObject {
                    guid: guid.to_owned(),
                    object_id: creature_id(guid),
                    ..GameObject::default()
                });
                self.object_index.insert(guid.to_owned(), i);
                i
            }
        };
        let owner = self.unit_or_none(f.get(2));
        let mut look = ObjectLook {
            owner,
            display: f.int(3) as u32,
            kind: f.int(4) as u32,
            state: f.int(5) as u32,
            flags: f.hex(6),
            x: f.float(7),
            y: f.float(8),
            z: f.float(9),
            facing: f.float(10),
            scale: f.float(15),
            ..ObjectLook::default()
        };
        for (k, part) in look.rotation.iter_mut().enumerate() {
            *part = f.float(11 + k);
        }
        let name = f.text(16);
        let object = &mut self.r.objects[i];
        if object.spans.last().is_none_or(|span| span.to != i32::MAX) {
            object.spans.push(Span {
                from: t,
                to: i32::MAX,
            });
        }
        if !name.is_empty() {
            object.name = name;
        }
        add_at(&mut object.looks, t, look);
    }

    fn dynamic_object_info(&mut self, f: &Fields, t: i32) {
        let guid = f.get(1);
        if self.open_areas.contains_key(guid) {
            return;
        }
        let caster = self.unit_or_none(f.get(2));
        let area = GroundArea {
            guid: guid.to_owned(),
            caster,
            spell_id: f.int(3) as u32,
            bytes: f.hex(4),
            radius: f.float(5),
            x: f.float(6),
            y: f.float(7),
            z: f.float(8),
            facing: f.float(9),
            span: Span {
                from: t,
                to: i32::MAX,
            },
        };
        self.open_areas.insert(guid.to_owned(), self.r.areas.len());
        self.r.areas.push(area);
    }

    /// A game object or ground area leaves view. One whose time in view ended before the stretch
    /// is dropped.
    fn object_gone(&mut self, guid: &str, t: i32) {
        if let Some(&i) = self.object_index.get(guid) {
            let object = &mut self.r.objects[i];
            let Some(span) = object.spans.last_mut() else {
                return;
            };
            if span.to != i32::MAX {
                return;
            }
            span.to = t;
            if t < 0 {
                object.spans.pop();
            }
            return;
        }
        let Some(i) = self.open_areas.remove(guid) else {
            return;
        };
        self.r.areas[i].span.to = t;
        if t >= 0 {
            return;
        }
        self.r.areas.remove(i);
        for index in self.open_areas.values_mut() {
            if *index > i {
                *index -= 1;
            }
        }
    }

    fn unit_move(&mut self, f: &Fields, t: i32) {
        let key = Key {
            t,
            // A teleport puts the unit there; it does not walk there.
            kind: if matches!(f.get(2), "TELEPORT" | "TELEPORT_ACK") {
                KeyKind::Snap
            } else {
                KeyKind::Sample
            },
            clocked: true,
            clock: f.get(4).parse().unwrap_or(0),
            flags: f.hex(3),
            fall_time: f.int(10) as u32,
            fall_speed: f.float(11),
            x: f.float(5),
            y: f.float(6),
            z: f.float(7),
            facing: f.float(8),
            ..Key::default()
        };
        add_key(self.get(f.get(1)), key, None);
    }

    fn monster_move(&mut self, f: &Fields, t: i32) {
        // A path on a transport is in the transport's frame, which the file does not place.
        if f.get(2) != NO_GUID {
            return;
        }
        let mut spline = Spline {
            duration_ms: f.int(5),
            face_type: f.int(6),
            face_point: [f.float(7), f.float(8), f.float(9)],
            face_angle: f.float(11),
            ..Spline::default()
        };
        if spline.face_type == 3 && is_unit_guid(f.get(10)) {
            spline.face_unit = self.index_of(f.get(10));
        }
        let count = f.int(12);
        // The points: every field from the 14th, three to a point.
        spline.points = numbers(f.rest(13));
        if count < 2 || spline.points.len() != count as usize * 3 {
            return;
        }
        let mut along = 0.0f32;
        spline.lengths.push(0.0);
        for i in 1..count as usize {
            let a = &spline.points[(i - 1) * 3..i * 3];
            let b = &spline.points[i * 3..i * 3 + 3];
            along += ((b[0] - a[0]) * (b[0] - a[0])
                + (b[1] - a[1]) * (b[1] - a[1])
                + (b[2] - a[2]) * (b[2] - a[2]))
                .sqrt();
            spline.lengths.push(along);
        }
        let mover = self.get(f.get(1));
        let key = Key {
            t,
            kind: KeyKind::Spline,
            x: spline.points[0],
            y: spline.points[1],
            z: spline.points[2],
            facing: mover.keys.last().map_or(0.0, |k| k.facing),
            ..Key::default()
        };
        add_key(mover, key, Some(spline));
    }

    fn monster_stop(&mut self, f: &Fields, t: i32) {
        if f.get(2) != NO_GUID {
            return;
        }
        let unit = self.get(f.get(1));
        let key = Key {
            t,
            kind: KeyKind::Snap,
            x: f.float(4),
            y: f.float(5),
            z: f.float(6),
            facing: unit.keys.last().map_or(0.0, |k| k.facing),
            ..Key::default()
        };
        add_key(unit, key, None);
    }

    fn movement(&mut self, body: &str, t: i32) {
        let f = Fields::new(body);
        match f.get(0) {
            "UNIT_MOVE" => self.unit_move(&f, t),
            "MONSTER_MOVE" => self.monster_move(&f, t),
            "UNIT_INFO" => self.unit_info(&f, t),
            "PLAYER_INFO" => self.player_info(&f, t),
            "UNIT_GONE" => close(self.get(f.get(1)), t),
            "MONSTER_STOP" => self.monster_stop(&f, t),
            "UNIT_SPEED" => self.unit_speed(&f, t),
            "UNIT_CAST" => self.unit_cast(&f, t),
            "UNIT_STATE" => self.unit_state(&f, t),
            "UNIT_POWER" => self.unit_power(&f, t),
            "UNIT_AURAS" => self.unit_auras(&f, t),
            "UNIT_NAME" => self.get(f.get(1)).cached_name = f.text(2),
            "GAMEOBJECT_INFO" => self.game_object_info(&f, t),
            "DYNAMICOBJECT_INFO" => self.dynamic_object_info(&f, t),
            "OBJECT_GONE" => self.object_gone(f.get(1), t),
            "MOVEMENT_LOG_VERSION" => self.header(&f, t),
            "GAME_TIME" => self.r.clock.push(GameClock {
                t,
                time_of_day: f.float(1),
                scale: f.float(2),
            }),
            _ => {}
        }
    }

    /// A `SPELL_AURA_` line's change, kept for [`Self::build_auras`]: spell, auraType, and a dose
    /// line's stacks after them.
    fn aura(&mut self, f: &Fields, t: i32, dest: i32) {
        if dest < 0 {
            return;
        }
        let kind = match f.get(0) {
            "SPELL_AURA_APPLIED" => ChangeKind::Applied,
            "SPELL_AURA_REFRESH" => ChangeKind::Refreshed,
            "SPELL_AURA_REMOVED" => ChangeKind::Removed,
            "SPELL_AURA_APPLIED_DOSE" | "SPELL_AURA_REMOVED_DOSE" => ChangeKind::Dose,
            _ => return,
        };
        self.aura_changes.push(AuraChange {
            t,
            unit: dest,
            kind,
            spell_id: f.int(9) as u32,
            debuff: f.get(12) == "DEBUFF",
            caster: self.find(f.get(1)),
            stacks: f.int(13) as u32,
        });
    }

    /// Before the stretch only the last sample counts.
    fn add_health(&mut self, unit: i32, t: i32, health: Health) {
        if unit >= 0 {
            add_at(&mut self.r.units[unit as usize].health, t, health);
        }
    }

    /// The mark in a line's raid flags (`COMBATLOG_OBJECT_RAIDTARGET1..8`, bits 0 to 7), when it
    /// changes. `0x80000000` is a line's "no unit". Before the stretch only the last counts.
    fn add_mark(&mut self, unit: i32, t: i32, raid_flags: u32) {
        if unit < 0 || raid_flags & 0x8000_0000 != 0 {
            return;
        }
        let mark = (0u8..8)
            .find(|bit| raid_flags & (1 << bit) != 0)
            .map_or(0, |bit| bit + 1);
        let marks = &mut self.r.units[unit as usize].marks;
        if marks.last().is_some_and(|&(_, last)| last == mark) {
            return;
        }
        add_at(marks, t, mark);
    }

    /// The block's unit (infoGUID) and its current and max health; a unit the writer could not
    /// resolve has a block of zeros.
    fn advanced_block(&mut self, f: &Fields, t: i32, before: bool) {
        let kind = f.get(0);
        if !self.advanced || !has_advanced_block(kind) {
            return;
        }
        let at = if kind.starts_with("SWING_") || kind.starts_with("ENVIRONMENTAL_") {
            9
        } else {
            12
        };
        let unit = self.unit_at(f, at, before);
        let health = Health {
            current: f.int(at + 2),
            max: f.int(at + 3),
        };
        if health.max > 0 {
            self.add_health(unit, t, health);
        }
    }

    /// A dead unit that casts or attacks, or is resurrected, lives again.
    fn revive(&mut self, unit: i32, t: i32) {
        if unit < 0 {
            return;
        }
        if let Some(death) = self.r.units[unit as usize].deaths.last_mut() {
            if death.to == i32::MAX {
                death.to = t;
            }
        }
    }

    /// A combat log line at `t` (before the stretch when negative).
    fn combat(&mut self, body: &str, t: i32) {
        let before = t < 0;
        if line::is(body, "ZONE_CHANGE") {
            if before || self.combat_map < 0 {
                self.combat_map = Fields::new(body).int(1);
            }
            return;
        }
        if line::is(body, "COMBAT_LOG_VERSION") {
            let f = Fields::new(body);
            self.advanced = f.get(2) == "ADVANCED_LOG_ENABLED" && f.int(3) == 1;
            return;
        }
        if line::is(body, "ENCOUNTER_START")
            || line::is(body, "ENCOUNTER_END")
            || line::is(body, "MAP_CHANGE")
        {
            return;
        }
        let f = Fields::new(body);
        let source = self.unit_at(&f, 1, before);
        // An EMOTE names its source and its target with no flags between them.
        let emote = f.get(0) == "EMOTE";
        let dest_at = if emote { 3 } else { 5 };
        let dest = self.unit_at(&f, dest_at, before);
        if !before {
            for (i, unit) in [(1, source), (dest_at, dest)] {
                if unit >= 0 && f.quoted(i + 1) && self.r.units[unit as usize].name.is_empty() {
                    self.r.units[unit as usize].name = f.text(i + 1);
                }
            }
        }
        let kind = f.get(0);
        self.advanced_block(&f, t, before);
        if !emote {
            self.add_mark(source, t, f.hex(4));
            self.add_mark(dest, t, f.hex(8));
        }
        if kind == "UNIT_DIED" {
            if dest >= 0 {
                self.revive(dest, t);
                let unit = &mut self.r.units[dest as usize];
                unit.deaths.push(Span {
                    from: t,
                    to: i32::MAX,
                });
                let max = unit.health.last().map_or(0, |(_, h)| h.max);
                self.add_health(dest, t, Health { current: 0, max });
            }
        } else if kind == "SPELL_RESURRECT" {
            self.revive(dest, t);
        } else if kind == "SPELL_CAST_START"
            || kind.starts_with("SWING_")
            || kind.starts_with("RANGE_")
        {
            // Its own cast or attack; not a tick of an aura it left behind.
            self.revive(source, t);
        } else if kind == "SPELL_CAST_SUCCESS" && source >= 0 {
            // A spell the death itself casts from the corpse comes right after it (a Ravaged
            // Cadaver's Summon Broken Cadaver, 2 ms later).
            let deaths = &self.r.units[source as usize].deaths;
            if deaths
                .last()
                .is_none_or(|death| t - death.from >= DEATH_SPELL_MS)
            {
                self.revive(source, t);
            }
        }
        if kind.starts_with("SPELL_AURA_") {
            self.aura(&f, t, dest);
        }
        if before {
            return;
        }
        let mut e = CombatEvent {
            t,
            kind: kind.to_owned(),
            source,
            dest,
            ..CombatEvent::default()
        };
        if !emote {
            e.source_flags = f.hex(3);
            e.dest_flags = f.hex(7);
        }
        if kind.starts_with("SPELL_") || kind.starts_with("RANGE_") || kind.starts_with("DAMAGE_") {
            e.spell_id = f.int(9) as u32;
            e.spell_name = f.text(10);
        }
        e.debuff = kind.starts_with("SPELL_AURA_") && f.get(12) == "DEBUFF";
        if emote {
            e.text = f.rest(5).to_owned();
        }
        // Damage: amount, baseAmount, overkill, school, resisted, blocked, absorbed, critical;
        // heals: amount, baseAmount, overhealing, absorbed, critical; misses: missType,
        // isOffHand, and for an absorb the amount. The damage suffix also follows DAMAGE_SHIELD
        // (Thorns) and DAMAGE_SPLIT, whose names do not end in _DAMAGE.
        let suffix = suffix_at(kind, self.advanced);
        if kind.ends_with("_DAMAGE") || kind == "DAMAGE_SHIELD" || kind == "DAMAGE_SPLIT" {
            e.has_amount = true;
            e.amount = f.int(suffix);
            e.over_amount = f.int(suffix + 2).max(0);
            e.absorbed = f.int(suffix + 6);
            e.critical = f.get(suffix + 7) == "1";
        } else if kind.ends_with("_HEAL") {
            e.has_amount = true;
            e.amount = f.int(suffix);
            e.over_amount = f.int(suffix + 2).max(0);
            e.critical = f.get(suffix + 4) == "1";
        } else if kind.ends_with("_MISSED") {
            e.miss_type = f.get(suffix).to_owned();
            e.off_hand = f.get(suffix + 1) == "1";
            if e.miss_type == "ABSORB" {
                e.absorbed = f.int(suffix + 2);
            }
        }
        // A cast's start is open until the caster's success or failure of the same spell, a
        // SPELL_INTERRUPT of that spell on the caster, or the caster's death.
        let cast_key = |unit: i32, spell: u32| (u64::from(unit as u32) << 32) | u64::from(spell);
        let key = cast_key(source, e.spell_id);
        if kind == "SPELL_CAST_START" && source >= 0 {
            self.open_casts.insert(key, self.r.events.len());
        } else if (kind == "SPELL_CAST_SUCCESS" || kind == "SPELL_CAST_FAILED") && source >= 0 {
            if let Some(open) = self.open_casts.remove(&key) {
                let start = &mut self.r.events[open];
                start.cast_end = t;
                start.cast_failed = kind == "SPELL_CAST_FAILED";
                if !start.cast_failed {
                    start.cast_target = dest;
                }
                e.ends_cast = true;
            }
        } else if kind == "SPELL_INTERRUPT" && dest >= 0 {
            e.extra_spell_id = f.int(suffix) as u32;
            e.extra_spell_name = f.text(suffix + 1);
            if let Some(open) = self.open_casts.remove(&cast_key(dest, e.extra_spell_id)) {
                let start = &mut self.r.events[open];
                start.cast_end = t;
                start.cast_failed = true;
                start.interrupter = source;
            }
        } else if kind == "SPELL_DISPEL" {
            e.extra_spell_id = f.int(suffix) as u32;
            e.extra_spell_name = f.text(suffix + 1);
        } else if kind == "UNIT_DIED" && dest >= 0 {
            let events = &mut self.r.events;
            self.open_casts.retain(|&open_key, &mut open| {
                if (open_key >> 32) as u32 as i32 != dest {
                    return true;
                }
                events[open].cast_end = t;
                events[open].cast_failed = true;
                false
            });
        }
        self.r.events.push(e);
    }

    /// Each unit's aura spans, from both files; after both are read.
    ///
    /// The movement file's `UNIT_AURAS` lines give each unit's auras when it comes into view and
    /// after each change the combat log does not write. Between them the log's `SPELL_AURA_`
    /// lines give the changes. Without a movement file only the log's lines count.
    ///
    /// `SPELL_AURA_APPLIED` opens a span (or names the caster of the one a `UNIT_AURAS` line just
    /// opened), `SPELL_AURA_REMOVED` ends the last open one of that spell, `SPELL_AURA_REFRESH`
    /// opens one only when none is open, and a dose sets the open one's stacks. An application, a
    /// refresh and an added stack start the span's duration again. A `UNIT_AURAS` line ends the
    /// open spans it does not have and opens one for each aura it has with no open span, and the
    /// unit leaving view ends all of them. At one time the log's lines go first: the walk that
    /// writes `UNIT_AURAS` comes after the aura handlers of its frame.
    fn build_auras(&mut self) {
        self.aura_changes.sort_by_key(|c| c.unit);
        let mut change = 0;
        for u in 0..self.r.units.len() {
            let changes_end = self.aura_changes[change..]
                .iter()
                .position(|c| c.unit != u as i32)
                .map_or(self.aura_changes.len(), |p| change + p);
            let lines: &[(i32, Vec<AuraSlot>)] = self.aura_lines.get(u).map_or(&[], Vec::as_slice);
            let unit = &mut self.r.units[u];
            let mut line = 0;
            let mut gone = 0;
            // Indexes into unit.auras.
            let mut open: Vec<usize> = Vec::new();
            loop {
                let t_change = if change < changes_end {
                    self.aura_changes[change].t
                } else {
                    i32::MAX
                };
                let t_gone = unit.spans.get(gone).map_or(i32::MAX, |span| span.to);
                let t_line = lines.get(line).map_or(i32::MAX, |(t, _)| *t);
                if t_change == i32::MAX && t_gone == i32::MAX && t_line == i32::MAX {
                    break;
                }
                if t_change <= t_gone && t_change <= t_line {
                    let c = self.aura_changes[change];
                    change += 1;
                    let at = open
                        .iter()
                        .rposition(|&a| unit.auras[a].spell_id == c.spell_id);
                    match (c.kind, at) {
                        (ChangeKind::Removed, Some(at)) => {
                            close_aura(unit, &mut open, at, c.t, true)
                        }
                        (ChangeKind::Removed, None) | (ChangeKind::Dose, None) => {}
                        (ChangeKind::Dose, Some(at)) => {
                            let aura = &mut unit.auras[open[at]];
                            // A stack added starts the duration again.
                            if aura.stacks.last().is_some_and(|&(_, s)| c.stacks > s) {
                                aura.renewed = c.t;
                            }
                            set_stacks(aura, c.t, c.stacks);
                        }
                        (kind, Some(at))
                            if kind == ChangeKind::Refreshed || {
                                let aura = &unit.auras[open[at]];
                                aura.caster < 0 && c.t - aura.from <= AURA_MATCH_MS
                            } =>
                        {
                            let aura = &mut unit.auras[open[at]];
                            if aura.caster < 0 {
                                aura.caster = c.caster;
                            }
                            aura.renewed = c.t;
                        }
                        (kind, at) if kind == ChangeKind::Applied || at.is_none() => {
                            let aura =
                                open_aura(unit, &mut open, c.spell_id, c.debuff, c.caster, c.t);
                            unit.auras[aura].renewed = c.t;
                        }
                        _ => {}
                    }
                } else if t_gone <= t_line {
                    while !open.is_empty() {
                        close_aura(unit, &mut open, 0, t_gone, false);
                    }
                    gone += 1;
                } else {
                    let (t, slots) = &lines[line];
                    let t = *t;
                    // Each open span keeps the first aura of its spell in the line that no other
                    // open span took.
                    let mut taken = vec![false; slots.len()];
                    let mut at = 0;
                    while at < open.len() {
                        let spell = unit.auras[open[at]].spell_id;
                        match (0..slots.len()).find(|&s| !taken[s] && slots[s].spell_id == spell) {
                            None => close_aura(unit, &mut open, at, t, true),
                            Some(s) => {
                                taken[s] = true;
                                set_stacks(&mut unit.auras[open[at]], t, slots[s].stacks);
                                at += 1;
                            }
                        }
                    }
                    for (s, slot) in slots.iter().enumerate() {
                        if !taken[s] {
                            let aura =
                                open_aura(unit, &mut open, slot.spell_id, slot.harmful, -1, t);
                            set_stacks(&mut unit.auras[aura], t, slot.stacks);
                        }
                    }
                    line += 1;
                }
            }
            change = changes_end;
        }
    }
}

fn close_aura(unit: &mut Unit, open: &mut Vec<usize>, at: usize, t: i32, ended: bool) {
    let aura = &mut unit.auras[open[at]];
    aura.to = t;
    aura.ended = ended;
    open.remove(at);
}

fn set_stacks(aura: &mut AuraSpan, t: i32, stacks: u32) {
    if aura.stacks.last().is_none_or(|&(_, last)| last != stacks) {
        aura.stacks.push((t, stacks));
    }
}

/// Opens a span; its index in `unit.auras`.
fn open_aura(
    unit: &mut Unit,
    open: &mut Vec<usize>,
    spell_id: u32,
    debuff: bool,
    caster: i32,
    t: i32,
) -> usize {
    open.push(unit.auras.len());
    unit.auras.push(AuraSpan {
        spell_id,
        debuff,
        caster,
        from: t,
        ..AuraSpan::default()
    });
    unit.auras.len() - 1
}

const DIRECTIONS: u32 =
    MOVEFLAG_FORWARD | MOVEFLAG_BACKWARD | MOVEFLAG_STRAFE_LEFT | MOVEFLAG_STRAFE_RIGHT;

/// The speed the client moves a unit at with these movement flags, 0 when it stands:
/// `CMovement::GetCurrentSpeed` (`0x007C4C90`). Swimming takes the swim speed, the slower
/// swim-back one backward; walk mode the slower of walk and run; otherwise the run speed, the
/// slower run-back one backward.
fn speed_for(flags: u32, s: &Speeds) -> f32 {
    if flags & DIRECTIONS == 0 {
        return 0.0;
    }
    let back = flags & MOVEFLAG_BACKWARD != 0;
    if flags & MOVEFLAG_SWIMMING != 0 {
        if back {
            s.swim_back.min(s.swim)
        } else {
            s.swim
        }
    } else if flags & MOVEFLAG_WALK_MODE != 0 {
        s.walk.min(s.run)
    } else if back {
        s.run_back.min(s.run)
    } else {
        s.run
    }
}

fn speeds_at(unit: &Unit, t: i32) -> Option<&Speeds> {
    let i = unit.speeds.partition_point(|(at, _)| *at <= t);
    i.checked_sub(1).map(|i| &unit.speeds[i].1)
}

/// How long a player took from move `a` to move `b`, in milliseconds, or -1 when the moves do not
/// say. In the air the fall time says (the mover's own count since the jump). On the ground the
/// unit moved at the speed its flags pick, over the distance on the ground (swimming, through the
/// water). A standing unit says nothing about how long it stood, nor a teleport.
fn duration(unit: &Unit, a: &Key, b: &Key) -> f64 {
    if b.kind != KeyKind::Sample {
        return -1.0;
    }
    if a.flags & MOVEFLAG_FALLING != 0 {
        return if b.fall_time >= a.fall_time {
            f64::from(b.fall_time - a.fall_time)
        } else {
            -1.0
        };
    }
    let speed = speeds_at(unit, a.t).map_or(0.0, |speeds| speed_for(a.flags, speeds));
    if speed <= 0.0 {
        return -1.0;
    }
    let dx = f64::from(b.x - a.x);
    let dy = f64::from(b.y - a.y);
    let dz = if a.flags & MOVEFLAG_SWIMMING != 0 {
        f64::from(b.z - a.z)
    } else {
        0.0
    };
    (dx * dx + dy * dy + dz * dz).sqrt() * 1000.0 / f64::from(speed)
}

/// How much slower than the clocks a stretch's durations run (`along`, from the stretch's first
/// move), when a long stretch shows it: the client can hold a stale speed for a unit. The clocks
/// are only ever late, so the true times lie on a line under all of them; the one that fits best
/// is the lower hull's edge over the middle distance. 1 for a short stretch, or one within 10%.
fn speed_scale(along: &[f64], times: &[f64], first: usize, last: usize) -> f64 {
    const MIN_MS: f64 = 3000.0;
    const MIN_MOVES: usize = 6;
    if last - first + 1 < MIN_MOVES || along[last] < MIN_MS {
        return 1.0;
    }
    // (along, time), lower.
    let mut hull: Vec<(f64, f64)> = Vec::new();
    let mut mean = 0.0;
    for m in first..=last {
        let p = (along[m], times[m]);
        mean += along[m];
        while hull.len() >= 2 {
            let a = hull[hull.len() - 2];
            let b = hull[hull.len() - 1];
            if (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0) > 0.0 {
                break;
            }
            hull.pop();
        }
        hull.push(p);
    }
    mean /= (last - first + 1) as f64;
    for pair in hull.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a.0 <= mean && mean <= b.0 && b.0 > a.0 {
            let scale = (b.1 - a.1) / (b.0 - a.0);
            return if scale > 0.5 && scale < 2.0 && (scale - 1.0).abs() > 0.1 {
                scale
            } else {
                1.0
            };
        }
    }
    1.0
}

/// Times a unit's moves. Their stamps are bunched: the server sends relayed moves in batches, so
/// two sent 500 ms apart can arrive 1 ms apart. Their clock is bunched too, less. Neither is ever
/// early, only late. What is exact is the place in each, and while the unit moves, how long it
/// took from one to the next ([`duration`]). So each stretch of moves with known durations has a
/// fixed shape in time, and only its start is open: the start that puts no move before its clock
/// and one exactly on it ([`speed_scale`] corrects a stale speed first). A stretch also ends
/// before the next one starts, so one that would overlap the next moves earlier whole. A key that
/// is not the unit's own move ends a stretch. The clock wraps at 2^32 ms, so it is unwrapped from
/// the unit's first move on.
fn retime(unit: &mut Unit) {
    // The clocked keys, in order.
    let mut moves: Vec<usize> = Vec::new();
    let mut clocks: Vec<i64> = Vec::new();
    let mut clock: i64 = 0;
    let mut offset = i64::MAX;
    for (i, key) in unit.keys.iter().enumerate() {
        if !key.clocked {
            continue;
        }
        if let Some(&prev) = moves.last() {
            clock += i64::from(key.clock.wrapping_sub(unit.keys[prev].clock) as i32);
        }
        moves.push(i);
        clocks.push(clock);
        offset = offset.min(i64::from(key.t) - clock);
    }
    if moves.is_empty() {
        return;
    }
    // The clock, on the stamps' time.
    let mut times: Vec<f64> = clocks.iter().map(|c| (c + offset) as f64).collect();
    // Each stretch with known durations, placed by its soonest move: (first, last, start).
    let mut stretches: Vec<(usize, usize, f64)> = Vec::new();
    let mut along = vec![0.0f64; moves.len()];
    let mut first = 0;
    while first < moves.len() {
        let mut last = first;
        along[first] = 0.0;
        let mut start = times[first];
        while last + 1 < moves.len() && moves[last + 1] == moves[last] + 1 {
            let d = duration(unit, &unit.keys[moves[last]], &unit.keys[moves[last + 1]]);
            if d < 0.0 {
                break;
            }
            last += 1;
            along[last] = along[last - 1] + d;
        }
        let scale = speed_scale(&along, &times, first, last);
        for m in first..=last {
            along[m] *= scale;
            start = start.min(times[m] - along[m]);
        }
        stretches.push((first, last, start));
        first = last + 1;
    }
    // From the last back, each ends by the time the next starts.
    let mut next = f64::INFINITY;
    for (first, last, start) in stretches.iter_mut().rev() {
        *start = start.min(next - along[*last]);
        next = *start;
        for m in *first..=*last {
            times[m] = *start + along[m];
        }
    }
    for (m, &i) in moves.iter().enumerate() {
        unit.keys[i].t = times[m].round() as i32;
    }
    // A move can now come before a key without a clock (the unit's coming into view, a path) that
    // was stamped after it.
    unit.keys.sort_by_key(|key| key.t);
}

/// The unit that interrupted `caster`'s cast stopped at `stop`: the source of a spell with an
/// interrupt effect that went off on the caster as the cast stopped, the nearest. The server
/// writes no execute log, so no `SPELL_INTERRUPT`, for an interrupt that also deals damage: Kick,
/// Pummel, Shield Bash and Earth Shock leave only their success line, on the same stamp as the
/// stop. -1 for none. `interrupts` holds the spells with `SPELL_EFFECT_INTERRUPT_CAST`.
fn interrupter(events: &[CombatEvent], caster: i32, stop: i32, interrupts: &HashSet<u32>) -> i32 {
    let mut found = -1;
    let mut nearest = CAST_MATCH_MS + 1;
    let from = events.partition_point(|e| e.t < stop.saturating_sub(CAST_MATCH_MS));
    for e in events[from..]
        .iter()
        .take_while(|e| e.t <= stop.saturating_add(CAST_MATCH_MS))
    {
        if e.kind != "SPELL_CAST_SUCCESS"
            || e.dest != caster
            || e.source < 0
            || (e.t - stop).abs() >= nearest
        {
            continue;
        }
        if interrupts.contains(&e.spell_id) {
            found = e.source;
            nearest = (e.t - stop).abs();
        }
    }
    found
}

/// The units' cast bars. A cast is a `SPELL_CAST_START` until its caster's success or failure of
/// the spell, a `SPELL_INTERRUPT` of it, or the caster's death. With no such line the cast stopped
/// when `UNIT_CAST` says the unit stopped casting it: before its end it was interrupted, and the
/// start gets that stop as its end. A channel is a `UNIT_CAST`'s channel spell, from the
/// `SPELL_CAST_SUCCESS` that began it until the spell goes.
fn build_casts(r: &mut Recording, interrupts: &HashSet<u32>) {
    let Recording { units, events, .. } = r;
    // The UNIT_CAST lines a SPELL_CAST_START matched, by unit.
    let mut matched: Vec<Vec<bool>> = units
        .iter()
        .map(|unit| vec![false; unit.cast_states.len()])
        .collect();
    for ei in 0..events.len() {
        let e = &events[ei];
        if e.kind != "SPELL_CAST_START" || e.source < 0 {
            continue;
        }
        let source = e.source as usize;
        let states = &units[source].cast_states;
        let mut begun = states.partition_point(|s| s.t < e.t - CAST_MATCH_MS);
        while begun < states.len()
            && states[begun].t <= e.t + CAST_MATCH_MS
            && states[begun].spell != e.spell_id
        {
            begun += 1;
        }
        let mut cast_ms = 0;
        let mut stopped = -1;
        if begun < states.len() && states[begun].t <= e.t + CAST_MATCH_MS {
            matched[source][begun] = true;
            cast_ms = states[begun].cast_ms;
            if let Some(stop) = states[begun + 1..].iter().find(|s| s.spell != e.spell_id) {
                stopped = stop.t;
            }
        }
        let mut cast = Cast {
            spell_id: e.spell_id,
            start: e.t,
            ..Cast::default()
        };
        // Deviation: an end the log gives only by the caster's death (or a failure line) yields to
        // an earlier stop its UNIT_CAST gives. The DLL takes the log's end first, so a cast stopped
        // by an interrupt the log does not name (Kick, Pummel, Shield Bash, Earth Shock: no
        // SPELL_INTERRUPT line) stays open until the caster dies, a minute later as easily as at
        // once, and its bar runs to the death (CLASSICAPI-FINDINGS.md).
        let log_end_by_death = e.cast_failed && e.interrupter < 0;
        if e.cast_end >= 0 && !(log_end_by_death && stopped >= 0 && stopped < e.cast_end) {
            cast.stop = e.cast_end;
            cast.end = if e.cast_failed && cast_ms != 0 {
                e.t + cast_ms as i32
            } else {
                e.cast_end
            };
            cast.interrupted = e.cast_failed;
            cast.interrupter = e.interrupter;
        } else if stopped >= 0 {
            cast.stop = stopped;
            cast.end = e.t + cast_ms as i32;
            if stopped >= cast.end - WENT_OFF_MS {
                cast.end = stopped;
            } else {
                cast.interrupted = true;
            }
            let e = &mut events[ei];
            e.cast_end = stopped;
            e.cast_failed = cast.interrupted;
        } else {
            continue; // the logs do not say when it stopped
        }
        if cast.interrupted && cast.interrupter < 0 {
            cast.interrupter = interrupter(events, source as i32, cast.stop, interrupts);
        }
        units[source].casts.push(cast);
    }
    for (i, unit) in units.iter_mut().enumerate() {
        // A cast the combat log leaves out, such as Opening: from its UNIT_CAST to the line that
        // ends it. It went off when it lasted its cast time.
        let states = &unit.cast_states;
        for (s, state) in states.iter().enumerate() {
            if state.spell == 0 || matched[i][s] || (s > 0 && states[s - 1].spell == state.spell) {
                continue;
            }
            let mut cast = Cast {
                spell_id: state.spell,
                start: state.t,
                end: state.t + state.cast_ms as i32,
                ..Cast::default()
            };
            if let Some(stop) = states[s + 1..].iter().find(|o| o.spell != state.spell) {
                cast.stop = stop.t;
                if cast.stop >= cast.end - WENT_OFF_MS {
                    cast.end = cast.stop;
                } else {
                    cast.interrupted = true;
                }
            }
            if cast.interrupted {
                cast.interrupter = interrupter(events, i as i32, cast.stop, interrupts);
            }
            unit.casts.push(cast);
        }
        let channel = |spell: u32, from: i32, to: i32| {
            let mut cast = Cast {
                spell_id: spell,
                start: from,
                stop: to,
                channel: true,
                ..Cast::default()
            };
            let first = events.partition_point(|e| e.t < from - CHANNEL_LAG_MS);
            for e in events[first..].iter().take_while(|e| e.t <= from) {
                if e.kind == "SPELL_CAST_SUCCESS" && e.source == i as i32 && e.spell_id == spell {
                    cast.start = e.t;
                }
            }
            cast
        };
        let mut channels = Vec::new();
        let mut open = 0;
        let mut from = 0;
        for state in &unit.cast_states {
            if state.channel == open {
                continue;
            }
            if open != 0 {
                channels.push(channel(open, from, state.t));
            }
            open = state.channel;
            from = state.t;
        }
        if open != 0 {
            channels.push(channel(open, from, i32::MAX));
        }
        unit.casts.extend(channels);
        unit.casts.sort_by_key(|cast| cast.start);
    }
}

/// A line's time from the stretch's start.
///
/// Deviation: held to the `i32` range; the DLL's cast wraps a line more than 24 days from the
/// stretch's start into the wrong side of it.
fn offset(ms: i64, start_ms: i64) -> i32 {
    (ms - start_ms).clamp(i64::from(i32::MIN), i64::from(i32::MAX - 1)) as i32
}

/// Loads `[start_ms, end_ms]` of log `name` in `dir`; `None` when the combat log cannot be read.
/// `interrupts`: the spells with an interrupt effect (`Spell::Lookup::HasEffect` in the DLL, read
/// on the main thread before the job starts).
pub(super) fn load(
    dir: &Path,
    name: &str,
    start_ms: i64,
    end_ms: i64,
    interrupts: &HashSet<u32>,
) -> Option<Recording> {
    let mut recording = Recording {
        log: name.to_owned(),
        start_ms,
        end_ms,
        ..Recording::default()
    };
    let mut loader = Loader::new(&mut recording);

    // A movement file in another format is not read.
    let movement_path = catalog::movement_path(dir, name);
    let mut version = 0;
    line::for_each(&movement_path, |line| {
        if let Some((_, body)) = line::stamp(line) {
            if line::is(body, "MOVEMENT_LOG_VERSION") {
                version = Fields::new(body).int(1);
            }
        }
        false
    });
    let movement = i64::from(version) == i64::from(crate::movement_file::VERSION)
        && line::for_each(&movement_path, |line| {
            let Some((ms, body)) = line::stamp(line) else {
                return true;
            };
            if ms > end_ms + TAIL_MS {
                return false;
            }
            loader.movement(body, offset(ms, start_ms));
            true
        });
    loader.r.movement = movement;

    let mut first = i32::MAX;
    for unit in &mut loader.r.units {
        retime(unit);
        if let Some(span) = unit.spans.first() {
            first = first.min(span.from.max(0));
        }
    }
    loader.r.first_unit_ms = if first == i32::MAX { 0 } else { first };
    // Objects that left view before the stretch.
    loader.r.objects.retain(|object| !object.spans.is_empty());
    loader.object_index.clear();

    let read = line::for_each(&catalog::combat_path(dir, name), |line| {
        let Some((ms, body)) = line::stamp(line) else {
            return true;
        };
        if loader.r.log_start_ms == 0 {
            loader.r.log_start_ms = ms;
        }
        if ms > end_ms {
            return false;
        }
        loader.combat(body, offset(ms, start_ms));
        true
    });
    if loader.r.map < 0 {
        loader.r.map = loader.combat_map;
    }
    loader.build_auras();
    drop(loader);
    build_casts(&mut recording, interrupts);
    // A corpse leaving view ends its death: a creature can come back under its GUID (a respawn),
    // new to view.
    for unit in &mut recording.units {
        let Unit { deaths, spans, .. } = unit;
        for death in deaths.iter_mut() {
            for seen in spans.iter() {
                if seen.from <= death.from && death.from < seen.to && seen.to < death.to {
                    death.to = seen.to;
                }
            }
        }
    }
    read.then_some(recording)
}
