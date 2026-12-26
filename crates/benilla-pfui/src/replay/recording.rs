//! A stretch of a combat log, loaded for replay: each unit in it, where it was and what it looked
//! like at any time. Times are milliseconds from the stretch's start (negative before it). The
//! units come from the movement file (`movement_file.rs` writes its lines) and the combat log's
//! names.
//!
//! Where a recorded unit is at a time: a player moves in a line from one move message to the
//! next (the client sends one at each start, stop and turn and a heartbeat every 500 ms while
//! moving, so the line between two is the path to within a few yards). A server-driven unit walks
//! its `MONSTER_MOVE` path at one speed over the path's duration, as the client moves it. In the
//! air the line is the client's fall arc from the move's fall time and speed, bent to land where
//! the next move is.
//!
//! Follows ClassicAPI's `replay/Recording.h` and `replay/Recording.cpp`.

/// The movement flags the replay reads (`CMovement`'s).
pub const MOVEFLAG_FORWARD: u32 = 0x1;
pub const MOVEFLAG_BACKWARD: u32 = 0x2;
pub const MOVEFLAG_STRAFE_LEFT: u32 = 0x4;
pub const MOVEFLAG_STRAFE_RIGHT: u32 = 0x8;
pub const MOVEFLAG_WALK_MODE: u32 = 0x100;
pub const MOVEFLAG_FALLING: u32 = 0x2000;
pub const MOVEFLAG_SWIMMING: u32 = 0x20_0000;
/// Slow fall (Feather Fall, Levitate).
pub const MOVEFLAG_SAFE_FALL: u32 = 0x2000_0000;

/// The mover's gravity (yd/s²) and terminal fall speeds, slow fall's too: the values of
/// benilla-app's `player::state` (`[0x87d894]`, `[0x87d898]`), the DLL's `unit/Fall.cpp`.
const GRAVITY: f64 = 19.291_105;
const TERMINAL: f64 = 60.148_003;
const TERMINAL_SLOW: f64 = 7.0;

/// `UNIT_INFO`'s look.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub display: u32,
    pub native_display: u32,
    pub mount_display: u32,
    pub scale: f32,
    /// `UNIT_FIELD_BYTES_1`: stand state, form, stealth.
    pub bytes1: u32,
    /// `UNIT_FIELD_BYTES_2`: sheath state.
    pub bytes2: u32,
    /// A creature's held items, main hand, off hand, ranged: each
    /// `UNIT_VIRTUAL_ITEM_SLOT_DISPLAY` (an `ItemDisplayInfo` id) and its two
    /// `UNIT_VIRTUAL_ITEM_INFO` dwords.
    pub held_display: [u32; 3],
    pub held_info: [u32; 6],
}

/// `PLAYER_INFO`: a player's own body and what it wears. Of its `PLAYER_FLAGS` only the two its
/// model reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Appearance {
    pub race: u32,
    pub class_id: u32,
    pub sex: u32,
    pub skin: u32,
    pub face: u32,
    pub hair_style: u32,
    pub hair_color: u32,
    pub facial_hair: u32,
    pub hide_helm: bool,
    pub hide_cloak: bool,
    /// Inventory slot n at `[n - 1]`.
    pub items: [u32; 19],
    pub enchants: [u32; 19],
    /// Its guild's tabard emblem (style, colour, border, border colour, background); -1 unknown.
    pub emblem: [i32; 5],
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            race: 0,
            class_id: 0,
            sex: 0,
            skin: 0,
            face: 0,
            hair_style: 0,
            hair_color: 0,
            facial_hair: 0,
            hide_helm: false,
            hide_cloak: false,
            items: [0; 19],
            enchants: [0; 19],
            emblem: [-1; 5],
        }
    }
}

/// The speeds the client moves a unit at (`UNIT_INFO`, then `UNIT_SPEED`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Speeds {
    pub walk: f32,
    pub run: f32,
    pub run_back: f32,
    pub swim: f32,
    pub swim_back: f32,
}

/// A `MONSTER_MOVE` path: the unit walks its points at one speed over the duration.
#[derive(Clone, Debug, PartialEq)]
pub struct Spline {
    pub duration_ms: i32,
    /// The server's: 2 a point, 3 a unit, 4 an angle.
    pub face_type: i32,
    pub face_point: [f32; 3],
    pub face_angle: f32,
    /// Index of the unit faced, for type 3.
    pub face_unit: i32,
    /// x, y, z of each point, the start first.
    pub points: Vec<f32>,
    /// The distance along the path to each point.
    pub lengths: Vec<f32>,
}

impl Default for Spline {
    fn default() -> Self {
        Self {
            duration_ms: 0,
            face_type: 0,
            face_point: [0.0; 3],
            face_angle: 0.0,
            face_unit: -1,
            points: Vec::new(),
            lengths: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyKind {
    /// A player's move: the unit goes on to a next sample in a line.
    #[default]
    Sample,
    /// A place the unit is put at (into view, a teleport, a stop).
    Snap,
    /// The start of a path (`Unit::splines`).
    Spline,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub t: i32,
    pub kind: KeyKind,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub facing: f32,
    pub spline: i32,
    /// A `UNIT_MOVE`'s status: its clock, movement flags and fall time. In the air (flag 0x2000)
    /// the fall began `fall_time` ms before at `fall_speed` (a jump's is negative).
    pub clocked: bool,
    pub clock: u32,
    pub flags: u32,
    pub fall_time: u32,
    pub fall_speed: f32,
}

impl Default for Key {
    fn default() -> Self {
        Self {
            t: 0,
            kind: KeyKind::Sample,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            facing: 0.0,
            spline: -1,
            clocked: false,
            clock: 0,
            flags: 0,
            fall_time: 0,
            fall_speed: 0.0,
        }
    }
}

/// While the unit was in view: from `from` until before `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub from: i32,
    pub to: i32,
}

impl Default for Span {
    fn default() -> Self {
        Self {
            from: 0,
            to: i32::MAX,
        }
    }
}

impl Span {
    fn holds(&self, t: i32) -> bool {
        self.from <= t && t < self.to
    }
}

/// A unit's health as an advanced block gives it: a player's as a percent of 100, a creature's
/// raw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Health {
    pub current: i32,
    pub max: i32,
}

/// An aura on a unit, from its `SPELL_AURA_APPLIED` or the `UNIT_AURAS` line that first has it,
/// until before its `SPELL_AURA_REMOVED`, the `UNIT_AURAS` line that no longer has it, or the unit
/// leaving view.
#[derive(Clone, Debug, PartialEq)]
pub struct AuraSpan {
    pub spell_id: u32,
    pub debuff: bool,
    /// The applier's unit index, -1 for none.
    pub caster: i32,
    pub from: i32,
    pub to: i32,
    /// Whether `to` is the aura's own end, not the unit leaving view.
    pub ended: bool,
    /// When its duration last began, as the logs saw it; `i32::MIN` when they did not.
    pub renewed: i32,
    /// Its stacks, each from the time it changed; empty when no line gives them.
    pub stacks: Vec<(i32, u32)>,
}

impl Default for AuraSpan {
    fn default() -> Self {
        Self {
            spell_id: 0,
            debuff: false,
            caster: -1,
            from: 0,
            to: i32::MAX,
            ended: false,
            renewed: i32::MIN,
            stacks: Vec::new(),
        }
    }
}

/// `UNIT_CAST`: the spell a unit casts with its cast time, and the spell it channels; 0 for none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CastState {
    pub t: i32,
    pub spell: u32,
    pub cast_ms: u32,
    pub channel: u32,
}

/// A cast bar: a cast from `start`, due to end at `end`, under way until `stop`. A channel runs
/// from `start` until `stop`; its `end` is -1, as the logs do not give its length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cast {
    pub spell_id: u32,
    pub start: i32,
    pub end: i32,
    pub stop: i32,
    pub channel: bool,
    pub interrupted: bool,
    /// The unit whose interrupt stopped it.
    pub interrupter: i32,
}

impl Default for Cast {
    fn default() -> Self {
        Self {
            spell_id: 0,
            start: 0,
            end: -1,
            stop: i32::MAX,
            channel: false,
            interrupted: false,
            interrupter: -1,
        }
    }
}

/// A player's guild from its `PLAYER_INFO` lines: the guild's and the rank's names, and the rank
/// (0 the guild master, -1 none).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guild {
    pub name: String,
    pub rank_name: String,
    pub rank: i32,
}

impl Default for Guild {
    fn default() -> Self {
        Self {
            name: String::new(),
            rank_name: String::new(),
            rank: -1,
        }
    }
}

/// `UNIT_STATE`: whom the unit targets and who owns it (unit indexes, -1 for none), its flags,
/// level, faction template, dynamic flags, and from the recording player's view its reaction and
/// selection type.
#[derive(Clone, Debug, PartialEq)]
pub struct UnitState {
    pub target: i32,
    pub owner: i32,
    /// The unit it swings at.
    pub attack_target: i32,
    pub flags: u32,
    pub level: u32,
    pub faction: u32,
    pub dynamic_flags: u32,
    pub reaction: u32,
    pub selection: u32,
    /// The tooltip's owner line, empty for none.
    pub owner_title: String,
}

impl Default for UnitState {
    fn default() -> Self {
        Self {
            target: -1,
            owner: -1,
            attack_target: -1,
            flags: 0,
            level: 0,
            faction: 0,
            dynamic_flags: 0,
            reaction: 3,
            selection: 2,
            owner_title: String::new(),
        }
    }
}

/// `UNIT_POWER`: health, and the power of the unit's own type in stored units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Vitals {
    pub health: u32,
    pub max_health: u32,
    pub power_type: u32,
    pub power: u32,
    pub max_power: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unit {
    /// As the logs write it.
    pub guid: String,
    /// From the combat log, empty when it is not in it.
    pub name: String,
    /// The recorder's own name for it (`UNIT_NAME`).
    pub cached_name: String,
    pub player: bool,
    pub creature_id: u32,
    pub keys: Vec<Key>,
    pub splines: Vec<Spline>,
    /// Empty when the movement file has no `UNIT_INFO` for it.
    pub spans: Vec<Span>,
    pub looks: Vec<(i32, Look)>,
    /// A player's.
    pub appearances: Vec<(i32, Appearance)>,
    pub guilds: Vec<(i32, Guild)>,
    /// A player's name with its PvP rank title, each from the time it changed.
    pub pvp_names: Vec<(i32, String)>,
    pub auras: Vec<AuraSpan>,
    /// Its health at each advanced block that describes it, and 0 at its `UNIT_DIED`.
    pub health: Vec<(i32, Health)>,
    /// While it was dead: from its `UNIT_DIED` until it next cast or attacked, was resurrected,
    /// or left view.
    pub deaths: Vec<Span>,
    pub speeds: Vec<(i32, Speeds)>,
    pub cast_states: Vec<CastState>,
    /// In start order.
    pub casts: Vec<Cast>,
    /// Its raid target mark (1 star to 8 skull, 0 none), each time it changes.
    pub marks: Vec<(i32, u8)>,
    pub states: Vec<(i32, UnitState)>,
    pub vitals: Vec<(i32, Vitals)>,
}

/// A game object's `GAMEOBJECT_INFO` fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjectLook {
    /// Its creator's unit index, -1 for none.
    pub owner: i32,
    pub display: u32,
    pub kind: u32,
    pub state: u32,
    pub flags: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub facing: f32,
    /// The quaternion x, y, z, w.
    pub rotation: [f32; 4],
    pub scale: f32,
}

impl Default for ObjectLook {
    fn default() -> Self {
        Self {
            owner: -1,
            display: 0,
            kind: 0,
            state: 0,
            flags: 0,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            facing: 0.0,
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: 1.0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameObject {
    pub guid: String,
    /// From its record, empty when the recorder had none.
    pub name: String,
    pub object_id: u32,
    pub spans: Vec<Span>,
    pub looks: Vec<(i32, ObjectLook)>,
}

/// The game clock from a `GAME_TIME` line: at `t`, the time of day (0 midnight, 0.5 noon), moving
/// on at `scale` game minutes a real second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GameClock {
    pub t: i32,
    pub time_of_day: f32,
    pub scale: f32,
}

/// A spell's ground area (`DYNAMICOBJECT_INFO`), for one time in view.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroundArea {
    pub guid: String,
    pub caster: i32,
    pub spell_id: u32,
    pub bytes: u32,
    pub radius: f32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub facing: f32,
    pub span: Span,
}

/// A combat log line of the stretch, as the replay plays it.
#[derive(Clone, Debug, PartialEq)]
pub struct CombatEvent {
    pub t: i32,
    /// The subevent as the log names it.
    pub kind: String,
    /// Unit indexes, -1 for none or not a unit.
    pub source: i32,
    pub dest: i32,
    /// The line's source and dest flags; 0 on an `EMOTE`.
    pub source_flags: u32,
    pub dest_flags: u32,
    /// A `SPELL_`, `RANGE_` or `DAMAGE_` event's, else 0.
    pub spell_id: u32,
    pub spell_name: String,
    /// An aura event's type.
    pub debuff: bool,
    /// A `SPELL_CAST_START`: when its success or failure came, or -1; and whether it failed.
    pub cast_end: i32,
    pub cast_failed: bool,
    pub interrupter: i32,
    /// A `SPELL_CAST_START`: the destination of the success that ended it; -1 for none.
    pub cast_target: i32,
    /// A `SPELL_CAST_SUCCESS` or `_FAILED` that ends a `SPELL_CAST_START`.
    pub ends_cast: bool,
    /// A `SPELL_INTERRUPT`'s interrupted or a `SPELL_DISPEL`'s removed spell.
    pub extra_spell_id: u32,
    pub extra_spell_name: String,
    /// A damage or heal event's amount (`has_amount`) and whether it was critical; a `_MISSED`
    /// event's miss type and whether the off hand made it.
    pub has_amount: bool,
    pub amount: i32,
    /// A damage event's overkill or a heal's overhealing, 0 for none.
    pub over_amount: i32,
    /// What was absorbed of a damage event, or of a hit that was absorbed whole (a `_MISSED` event
    /// whose miss type is ABSORB).
    pub absorbed: i32,
    pub critical: bool,
    pub miss_type: String,
    pub off_hand: bool,
    /// An `EMOTE`'s text, as the chat frame showed it.
    pub text: String,
}

impl Default for CombatEvent {
    fn default() -> Self {
        Self {
            t: 0,
            kind: String::new(),
            source: -1,
            dest: -1,
            source_flags: 0,
            dest_flags: 0,
            spell_id: 0,
            spell_name: String::new(),
            debuff: false,
            cast_end: -1,
            cast_failed: false,
            interrupter: -1,
            cast_target: -1,
            ends_cast: false,
            extra_spell_id: 0,
            extra_spell_name: String::new(),
            has_amount: false,
            amount: 0,
            over_amount: 0,
            absorbed: 0,
            critical: false,
            miss_type: String::new(),
            off_hand: false,
            text: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub log: String,
    /// The log's first stamp.
    pub log_start_ms: i64,
    /// The stretch, as stamps.
    pub start_ms: i64,
    pub end_ms: i64,
    pub map: i32,
    /// A movement file was read.
    pub movement: bool,
    /// When the first unit is in view.
    pub first_unit_ms: i32,
    pub units: Vec<Unit>,
    /// In time order.
    pub events: Vec<CombatEvent>,
    pub objects: Vec<GameObject>,
    /// In the order they came into view.
    pub areas: Vec<GroundArea>,
    /// In time order.
    pub clock: Vec<GameClock>,
}

impl Default for Recording {
    fn default() -> Self {
        Self {
            log: String::new(),
            log_start_ms: 0,
            start_ms: 0,
            end_ms: 0,
            map: -1,
            movement: false,
            first_unit_ms: 0,
            units: Vec::new(),
            events: Vec::new(),
            objects: Vec::new(),
            areas: Vec::new(),
            clock: Vec::new(),
        }
    }
}

/// Where a unit is, which way it faces, and how fast it moves, in yards a second; and whether it
/// is in the air, and got there by a jump.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub facing: f32,
    pub speed: f32,
    pub falling: bool,
    pub jumped: bool,
}

const PI: f32 = std::f32::consts::PI;
/// Yards: closer points give no direction.
const MIN_STEP: f32 = 0.01;

/// The fall's drop after `seconds` from `fall_speed`, capped at the terminal speed (`0x7c5d40`).
fn fall_distance(seconds: f32, fall_speed: f32, slow_fall: bool) -> f64 {
    let cap = if slow_fall { TERMINAL_SLOW } else { TERMINAL };
    let v = if f64::from(fall_speed) > cap {
        cap
    } else {
        f64::from(fall_speed)
    };
    let dt = f64::from(seconds);
    let end = dt * GRAVITY + v;
    if end > cap || end.is_nan() {
        let t_t = (cap - v) / GRAVITY;
        return (v + GRAVITY / 2.0 * t_t) * t_t + (dt - t_t) * cap;
    }
    (dt * GRAVITY / 2.0 + v) * dt
}

fn present(unit: &Unit, t: i32) -> bool {
    if unit.spans.is_empty() {
        return unit.keys.first().is_some_and(|k| k.t <= t);
    }
    unit.spans.iter().any(|s| s.holds(t))
}

/// The angle from `a` toward `b` in the game's facing (0 along +x, counter-clockwise), or
/// `fallback` when they are too close.
fn heading(ax: f32, ay: f32, bx: f32, by: f32, fallback: f32) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    if dx * dx + dy * dy < MIN_STEP * MIN_STEP {
        return fallback;
    }
    let angle = dy.atan2(dx);
    if angle < 0.0 {
        angle + 2.0 * PI
    } else {
        angle
    }
}

/// C's `fmod`: the remainder with the dividend's sign.
fn fmod(a: f32, b: f32) -> f32 {
    a % b
}

/// The facing a fraction `f` of the way from `a` to `b`, the short way round.
fn lerp_angle(a: f32, b: f32, f: f32) -> f32 {
    let mut d = fmod(b - a, 2.0 * PI);
    if d > PI {
        d -= 2.0 * PI;
    } else if d < -PI {
        d += 2.0 * PI;
    }
    let angle = fmod(a + d * f, 2.0 * PI);
    if angle < 0.0 {
        angle + 2.0 * PI
    } else {
        angle
    }
}

/// The index of the first element whose time is after `t` (`std::upper_bound`).
fn upper_bound<T>(items: &[T], t: i32, time: impl Fn(&T) -> i32) -> usize {
    items.partition_point(|item| time(item) <= t)
}

/// The place from the key in effect at `t` (the last at or before it).
fn key_place(recording: &Recording, unit: &Unit, t: i32, depth: u32) -> Option<Place> {
    let at = upper_bound(&unit.keys, t, |k| k.t);
    let key = unit.keys.get(at.checked_sub(1)?)?;
    let mut place = Place {
        x: key.x,
        y: key.y,
        z: key.z,
        facing: key.facing,
        ..Place::default()
    };
    if key.kind == KeyKind::Spline {
        spline_at(recording, unit, key, t, depth, &mut place);
        return Some(place);
    }
    // A move goes on in a line to the next move; a snap, a stop or a path after it holds the
    // place until then.
    let Some(next) = unit.keys.get(at) else {
        return Some(place);
    };
    if next.kind != KeyKind::Sample || next.t <= key.t {
        return Some(place);
    }
    let span = (next.t - key.t) as f32;
    let f = (t - key.t) as f32 / span;
    place.x = key.x + (next.x - key.x) * f;
    place.y = key.y + (next.y - key.y) * f;
    place.z = key.z + (next.z - key.z) * f;
    place.facing = lerp_angle(key.facing, next.facing, f);
    let (dx, dy, dz) = (next.x - key.x, next.y - key.y, next.z - key.z);
    if key.clocked && key.flags & MOVEFLAG_FALLING != 0 {
        // The client moves an airborne unit at one ground speed along its jump's heading while it
        // falls the arc. The arc's start is where the key's fall time puts it; the error at the
        // next key is spread along the way, so the unit lands where that key is.
        let slow = key.flags & MOVEFLAG_SAFE_FALL != 0;
        let drop = |ms: i32| {
            fall_distance(
                (key.fall_time as f32 + ms as f32) / 1000.0,
                key.fall_speed,
                slow,
            ) as f32
        };
        let start = key.z + drop(0);
        let miss = next.z - (start - drop(next.t - key.t));
        place.z = start - drop(t - key.t) + miss * f;
        place.falling = true;
        place.jumped = key.fall_speed < 0.0;
        place.speed = (dx * dx + dy * dy).sqrt() * 1000.0 / span;
        return Some(place);
    }
    place.speed = (dx * dx + dy * dy + dz * dz).sqrt() * 1000.0 / span;
    Some(place)
}

fn spline_at(recording: &Recording, unit: &Unit, key: &Key, t: i32, depth: u32, place: &mut Place) {
    let Some(spline) = usize::try_from(key.spline)
        .ok()
        .and_then(|i| unit.splines.get(i))
    else {
        return;
    };
    let n = spline.lengths.len();
    let total = spline.lengths.last().copied().unwrap_or(0.0);
    let elapsed = t - key.t;
    let moving = spline.duration_ms > 0 && elapsed < spline.duration_ms && total > MIN_STEP;
    let f = if spline.duration_ms > 0 {
        (elapsed as f32 / spline.duration_ms as f32).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let along = f * total;
    // The segment the unit is on.
    let mut i = 1;
    while i < n - 1 && spline.lengths[i] < along {
        i += 1;
    }
    let a = &spline.points[(i - 1) * 3..i * 3];
    let b = &spline.points[i * 3..i * 3 + 3];
    let segment = spline.lengths[i] - spline.lengths[i - 1];
    let s = if segment > 0.0 {
        (along - spline.lengths[i - 1]) / segment
    } else {
        1.0
    };
    place.x = a[0] + (b[0] - a[0]) * s;
    place.y = a[1] + (b[1] - a[1]) * s;
    place.z = a[2] + (b[2] - a[2]) * s;
    place.facing = heading(a[0], a[1], b[0], b[1], key.facing);
    place.speed = if moving {
        total * 1000.0 / spline.duration_ms as f32
    } else {
        0.0
    };
    if moving {
        return;
    }
    // At the end the unit turns as the path says.
    match spline.face_type {
        4 => place.facing = spline.face_angle,
        2 => {
            place.facing = heading(
                place.x,
                place.y,
                spline.face_point[0],
                spline.face_point[1],
                place.facing,
            );
        }
        3 if depth == 0 => {
            let faced = usize::try_from(spline.face_unit)
                .ok()
                .and_then(|i| recording.units.get(i));
            if let Some(target) = faced
                .filter(|faced| present(faced, t))
                .and_then(|faced| key_place(recording, faced, t, depth + 1))
            {
                place.facing = heading(place.x, place.y, target.x, target.y, place.facing);
            }
        }
        _ => {}
    }
}

/// The unit's place at `t`; `None` while it is not in view, or not yet placed.
pub fn place_at(recording: &Recording, unit: &Unit, t: i32) -> Option<Place> {
    if !present(unit, t) {
        return None;
    }
    key_place(recording, unit, t, 0)
}

/// The last of a timeline's values that began by `t`, `None` before the first.
fn at<T>(timeline: &[(i32, T)], t: i32) -> Option<&T> {
    let i = upper_bound(timeline, t, |(time, _)| *time);
    i.checked_sub(1).map(|i| &timeline[i].1)
}

/// The unit's look at `t`, `None` before its first.
pub fn look_at(unit: &Unit, t: i32) -> Option<&Look> {
    at(&unit.looks, t)
}

/// The player's appearance at `t`: the last that began by then, else its first.
pub fn appearance_at(unit: &Unit, t: i32) -> Option<&Appearance> {
    at(&unit.appearances, t).or_else(|| unit.appearances.first().map(|(_, a)| a))
}

/// Whether the unit is dead at `t`.
pub fn dead_at(unit: &Unit, t: i32) -> bool {
    unit.deaths.iter().any(|s| s.holds(t))
}

/// The unit's health at `t`, `None` before the log first gives it.
pub fn health_at(unit: &Unit, t: i32) -> Option<&Health> {
    at(&unit.health, t)
}

/// The cast the unit began last by `t`.
pub fn cast_at(unit: &Unit, t: i32) -> Option<&Cast> {
    let i = upper_bound(&unit.casts, t, |c| c.start);
    i.checked_sub(1).map(|i| &unit.casts[i])
}

/// The unit's raid target mark at `t`, 0 for none.
pub fn mark_at(unit: &Unit, t: i32) -> u8 {
    at(&unit.marks, t).copied().unwrap_or(0)
}

pub fn guild_at(unit: &Unit, t: i32) -> Option<&Guild> {
    at(&unit.guilds, t)
}

pub fn pvp_name_at(unit: &Unit, t: i32) -> Option<&String> {
    at(&unit.pvp_names, t)
}

pub fn state_at(unit: &Unit, t: i32) -> Option<&UnitState> {
    at(&unit.states, t)
}

pub fn vitals_at(unit: &Unit, t: i32) -> Option<&Vitals> {
    at(&unit.vitals, t)
}

/// The aura's stacks at `t`, `None` when the logs do not give them by then.
pub fn stacks_at(aura: &AuraSpan, t: i32) -> Option<u32> {
    at(&aura.stacks, t).copied()
}

/// The game object's fields at `t`; `None` while it is not in view.
pub fn object_look_at(object: &GameObject, t: i32) -> Option<&ObjectLook> {
    if !object.spans.iter().any(|s| s.holds(t)) {
        return None;
    }
    at(&object.looks, t)
}

/// The time of day at `t` (0 midnight, 0.5 noon), from the clock line before it (else the first)
/// moved on at its scale; `None` with no clock lines.
pub fn time_of_day_at(recording: &Recording, t: i32) -> Option<f32> {
    let clock = &recording.clock;
    let after = upper_bound(clock, t, |c| c.t);
    let c = clock.get(after.saturating_sub(1))?;
    let ahead = f64::from(t) - f64::from(c.t);
    let day = f64::from(c.time_of_day) + ahead * 0.001 * f64::from(c.scale) / 1440.0;
    Some((day - day.floor()) as f32)
}
