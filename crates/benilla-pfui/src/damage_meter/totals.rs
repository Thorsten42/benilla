//! The damage meter's totals: sessions, then sources, then spells, then targets, for each of
//! retail's storages (`Enum.DamageMeterStorageType`), and a list of deaths, fed with neutral
//! events. Nothing here knows where an event comes from; the caller resolves each unit's identity
//! and owner, and the meter applies the rules for which storage an event fills:
//!
//! - Damage: damage an ally did to a unit that is not an ally (friendly fire is left out); Damage
//!   taken: damage an ally took, from anyone; Enemy damage taken: damage an enemy took from an
//!   ally. Absorbed damage counts in all three, overkill in a dungeon or a raid in none.
//! - Healing: effective healing (amount less overhealing) an ally did.
//! - Interrupts and Dispels: one per interrupt or dispel an ally made.
//! - Deaths: one source per ally death, with the hits the ally took before it.
//! - Absorbs and Avoidable damage taken stay empty: 1.12 reports no absorb by a shield's caster and
//!   has no list of avoidable spells.
//!
//! Times are milliseconds on the caller's clock, which only moves forward.
//!
//! Follows ClassicAPI's `damagemeter/Totals.cpp`: the 3.80.2 client's data model, the 1.60.1
//! client's collector.

use std::collections::{BTreeMap, HashMap, VecDeque};

/// `Enum.DamageMeterType`.
pub const TYPE_DAMAGE_DONE: i64 = 0;
pub const TYPE_DPS: i64 = 1;
pub const TYPE_HEALING_DONE: i64 = 2;
pub const TYPE_HPS: i64 = 3;
pub const TYPE_ABSORBS: i64 = 4;
pub const TYPE_INTERRUPTS: i64 = 5;
pub const TYPE_DISPELS: i64 = 6;
pub const TYPE_DAMAGE_TAKEN: i64 = 7;
pub const TYPE_AVOIDABLE_DAMAGE_TAKEN: i64 = 8;
pub const TYPE_DEATHS: i64 = 9;
pub const TYPE_ENEMY_DAMAGE_TAKEN: i64 = 10;
pub const TYPE_COUNT: i64 = 11;

/// `Enum.DamageMeterSessionType`.
pub const SESSION_OVERALL: i64 = 0;
pub const SESSION_CURRENT: i64 = 1;
pub const SESSION_TYPE_COUNT: i64 = 3;

/// `Enum.DamageMeterSourceDisplayType`.
pub const DISPLAY_NONE: i64 = 0;
pub const DISPLAY_ALLY: i64 = 1;
pub const DISPLAY_ENEMY: i64 = 2;

/// `Enum.DamageMeterSpellDetailsDisplayType`: how a source's lines are listed for a type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Details {
    /// DamageDone to Absorbs: one line a spell.
    SpellCasted,
    /// DamageTaken, Avoidable: a line per spell and attacker.
    UnitSpecificSpellCasted,
    /// Interrupts, Dispels: the spell stopped.
    SpellAffected,
    /// Deaths: the hits of one death.
    Deaths,
    /// EnemyDamageTaken: one line an attacker.
    EnemyDamageTaken,
}

/// The lines' kind of a `DamageMeterType`; SpellCasted for a value that is not one.
pub fn details_of(kind: i64) -> Details {
    match kind {
        TYPE_DAMAGE_TAKEN | TYPE_AVOIDABLE_DAMAGE_TAKEN => Details::UnitSpecificSpellCasted,
        TYPE_INTERRUPTS | TYPE_DISPELS => Details::SpellAffected,
        TYPE_DEATHS => Details::Deaths,
        TYPE_ENEMY_DAMAGE_TAKEN => Details::EnemyDamageTaken,
        _ => Details::SpellCasted,
    }
}

/// `Enum.DamageMeterStorageType`: what the meter keeps. Two types read one storage (DamageDone and
/// Dps, HealingDone and Hps).
pub const STORAGE_DAMAGE: usize = 0;
pub const STORAGE_HEALING_AND_ABSORBS: usize = 1;
pub const STORAGE_ABSORBS: usize = 2;
pub const STORAGE_INTERRUPTS: usize = 3;
pub const STORAGE_DISPELS: usize = 4;
pub const STORAGE_DAMAGE_TAKEN: usize = 5;
pub const STORAGE_AVOIDABLE_DAMAGE_TAKEN: usize = 6;
pub const STORAGE_DEATHS: usize = 7;
pub const STORAGE_ENEMY_DAMAGE_TAKEN: usize = 8;
pub const STORAGE_COUNT: usize = 9;

/// The storage a `DamageMeterType` reads, `None` for a value that is not one.
pub fn storage_of(kind: i64) -> Option<usize> {
    Some(match kind {
        TYPE_DAMAGE_DONE | TYPE_DPS => STORAGE_DAMAGE,
        TYPE_HEALING_DONE | TYPE_HPS => STORAGE_HEALING_AND_ABSORBS,
        TYPE_ABSORBS => STORAGE_ABSORBS,
        TYPE_INTERRUPTS => STORAGE_INTERRUPTS,
        TYPE_DISPELS => STORAGE_DISPELS,
        TYPE_DAMAGE_TAKEN => STORAGE_DAMAGE_TAKEN,
        TYPE_AVOIDABLE_DAMAGE_TAKEN => STORAGE_AVOIDABLE_DAMAGE_TAKEN,
        TYPE_DEATHS => STORAGE_DEATHS,
        TYPE_ENEMY_DAMAGE_TAKEN => STORAGE_ENEMY_DAMAGE_TAKEN,
        _ => return None,
    })
}

/// A unit as the meter shows it. `key` is the caller's identity for it: two units with one key are
/// one source.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeterUnit {
    /// 0: no unit.
    pub key: u64,
    /// The GUID string to push; empty pushes nil.
    pub guid: String,
    pub name: String,
    /// A player's class token ("MAGE"), else "".
    pub class_filename: String,
    /// `UnitClassification`'s word.
    pub classification: String,
    /// A player's "Alliance" or "Horde", else "".
    pub faction_group: String,
    /// 0 pushes nil.
    pub creature_id: u32,
    pub is_player: bool,
    pub is_pet: bool,
    pub is_local_player: bool,
    /// The player, its group, or a unit one of them controls.
    pub ally: bool,
    /// Hostile or neutral to the player.
    pub enemy: bool,
}

/// One side of an event, its owner resolved: `unit` is who the meter credits (a minion's owner),
/// and `pet_name` the minion that acted when it was one, else "".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Actor {
    pub unit: MeterUnit,
    pub pet_name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Damage,
    Heal,
    Interrupt,
    Dispel,
    Death,
}

/// One combat event, as the caller maps its own to these.
#[derive(Clone, Debug, PartialEq)]
pub struct MeterEvent {
    pub kind: EventKind,
    pub time_ms: i64,
    pub source: Actor,
    pub dest: Actor,
    pub spell_id: u32,
    /// A hit's damage without what was absorbed; 0 when all of it was.
    pub amount: f64,
    pub absorbed: f64,
    pub overkill: f64,
    pub overhealing: f64,
    /// A tick of an aura, which starts no session.
    pub periodic: bool,
    /// In a dungeon or a raid, where overkill is left out.
    pub instanced: bool,
    /// A death's `C_DeathRecap` ID; 0 for none.
    pub death_recap_id: i64,
}

impl MeterEvent {
    pub fn new(kind: EventKind) -> Self {
        Self {
            kind,
            time_ms: 0,
            source: Actor::default(),
            dest: Actor::default(),
            spell_id: 0,
            amount: 0.0,
            absorbed: 0.0,
            overkill: 0.0,
            overhealing: 0.0,
            periodic: false,
            instanced: false,
            death_recap_id: 0,
        }
    }

    /// Whether the event starts a session when none is running: damage between an ally and an
    /// enemy that is no tick (1.60.1's `0x141e67690` leaves its periodic kinds out).
    pub fn starts_session(&self) -> bool {
        self.kind == EventKind::Damage
            && !self.periodic
            && (fights(&self.source.unit, &self.dest.unit)
                || fights(&self.dest.unit, &self.source.unit))
    }

    /// What a hit counts for (1.60.1's `0x141f8c660`, and `0x141f8bfd0` for one absorbed whole):
    /// its damage and what was absorbed, less the overkill in a dungeon or a raid.
    fn dealt(&self) -> f64 {
        let left_out = if self.instanced {
            self.overkill.max(0.0)
        } else {
            0.0
        };
        self.amount + self.absorbed - left_out
    }
}

/// The amount one spell of a source did to, or took from, one other unit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    pub unit: MeterUnit,
    pub amount: f64,
}

/// A spell of a source: its ID and, for a minion's spell credited to its owner, the minion's name.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct SpellKey {
    pub spell_id: u32,
    pub creature_name: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spell {
    pub amount: f64,
    /// By the other unit's key, in key order.
    pub targets: BTreeMap<u64, Target>,
}

/// One hit an ally took, kept for the ally's next death.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeathHit {
    pub time_ms: i64,
    pub attacker: Actor,
    pub spell_id: u32,
    /// With what was absorbed.
    pub amount: f64,
    pub overkill: f64,
    pub deadly: bool,
}

/// A source of a storage, or one death: a death is a source of its own, with its time, its recap
/// ID and the hits before it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub unit: MeterUnit,
    /// A death: 1.
    pub total: f64,
    pub spells: BTreeMap<SpellKey, Spell>,
    pub death_ms: i64,
    pub death_recap_id: i64,
    pub hits: Vec<DeathHit>,
}

/// Every storage's sources by unit key, in key order, and the deaths in the order they came.
#[derive(Clone, Debug, PartialEq)]
pub struct Totals {
    pub storages: [BTreeMap<u64, Source>; STORAGE_COUNT],
    pub deaths: Vec<Source>,
}

impl Default for Totals {
    fn default() -> Self {
        Self {
            storages: std::array::from_fn(|_| BTreeMap::new()),
            deaths: Vec::new(),
        }
    }
}

/// A session's state (3.80.2's and 1.60.1's `+0x04`: 1, 2, 3). Combat that ends leaves its session
/// closing for [`CLOSING_MS`], and combat that starts in that time goes on with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionState {
    #[default]
    Active,
    Closing,
    Ended,
}

pub const CLOSING_MS: i64 = 3_000;

/// A session runs from its start to its last activity: its last event while it is active, and the
/// end of combat once it is closing. While it is active or closing it counts up to now (1.60.1's
/// `0x141e66f10`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub id: u32,
    /// "" until an ally fights an enemy.
    pub name: String,
    pub start_ms: i64,
    pub last_activity_ms: i64,
    pub state: SessionState,
    pub totals: Totals,
}

impl Session {
    /// Closing for longer than [`CLOSING_MS`].
    fn expired(&self, now_ms: i64) -> bool {
        self.state == SessionState::Closing && now_ms - self.last_activity_ms > CLOSING_MS
    }

    /// The time from its start to its last activity.
    pub fn active_ms(&self) -> i64 {
        (self.last_activity_ms - self.start_ms).max(0)
    }

    pub fn duration_ms(&self, now_ms: i64) -> i64 {
        if self.state == SessionState::Ended || self.expired(now_ms) {
            self.active_ms()
        } else {
            (now_ms - self.start_ms).max(0)
        }
    }
}

/// What a query reads: totals over a duration. `totals` `None` is an empty session; a duration of 0
/// pushes `durationSeconds` nil. `timed_deaths` false pushes `deathTimeSeconds` -1 (Overall).
#[derive(Clone, Copy, Debug, Default)]
pub struct View<'a> {
    pub totals: Option<&'a Totals>,
    pub duration_ms: i64,
    pub timed_deaths: bool,
    pub start_ms: i64,
}

/// The sessions, Overall and the hits kept for deaths.
#[derive(Debug)]
pub struct Meter {
    sessions: VecDeque<Session>,
    next_id: u32,
    overall: Totals,
    /// The ended sessions' time since the reset.
    overall_closed_ms: i64,
    last_hits: HashMap<u64, VecDeque<DeathHit>>,
}

impl Default for Meter {
    fn default() -> Self {
        Self {
            sessions: VecDeque::new(),
            next_id: 1,
            overall: Totals::default(),
            overall_closed_ms: 0,
            last_hits: HashMap::new(),
        }
    }
}

/// 30 sessions are kept; the 31st drops the oldest (1.60.1's `0x141e67190`), and Overall keeps what
/// it held.
pub const MAX_SESSIONS: usize = 30;
/// A death lists the last 10 hits its ally took in the 5 seconds before it (1.60.1's
/// `0x141f92720`).
pub const DEATH_HITS: usize = 10;
pub const DEATH_HITS_MS: i64 = 5_000;
/// An encounter takes over a session that has run for this long or less.
const ENCOUNTER_JOIN_MS: i64 = 3_000;

fn fights(a: &MeterUnit, b: &MeterUnit) -> bool {
    a.key != 0 && b.key != 0 && a.ally && b.enemy
}

fn add_to(
    totals: &mut Totals,
    storage: usize,
    subject: &MeterUnit,
    other: &MeterUnit,
    key: &SpellKey,
    amount: f64,
) {
    let source = totals.storages[storage].entry(subject.key).or_default();
    // The latest identity: a name that resolved since, a new owner.
    source.unit = subject.clone();
    source.total += amount;
    let spell = source.spells.entry(key.clone()).or_default();
    spell.amount += amount;
    let target = spell.targets.entry(other.key).or_default();
    target.unit = other.clone();
    target.amount += amount;
}

impl Meter {
    /// Drops every session and Overall; the next session ID is 1 again.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Ends the running session, if any, and starts a new one; returns its ID.
    pub fn open(&mut self, now_ms: i64, name: &str) -> u32 {
        self.end(now_ms);
        let id = self.next_id;
        self.next_id += 1;
        self.sessions.push_back(Session {
            id,
            name: name.to_string(),
            start_ms: now_ms,
            last_activity_ms: now_ms,
            state: SessionState::Active,
            totals: Totals::default(),
        });
        while self.sessions.len() > MAX_SESSIONS {
            self.sessions.pop_front();
        }
        id
    }

    /// The session that is running: active or closing.
    fn running(&mut self) -> Option<&mut Session> {
        self.sessions
            .back_mut()
            .filter(|s| s.state != SessionState::Ended)
    }

    /// Ends the running session at `end_ms`; its time goes to Overall's.
    fn end(&mut self, end_ms: i64) {
        if let Some(s) = self.running() {
            s.last_activity_ms = end_ms;
            s.state = SessionState::Ended;
            let active = s.active_ms();
            self.overall_closed_ms += active;
        }
    }

    pub fn is_open(&self) -> bool {
        self.sessions
            .back()
            .is_some_and(|s| s.state != SessionState::Ended)
    }

    /// Combat ended: an active session closes (1.60.1's `0x141e67640`).
    pub fn begin_closing(&mut self, now_ms: i64) {
        if let Some(s) = self.running().filter(|s| s.state == SessionState::Active) {
            s.state = SessionState::Closing;
            s.last_activity_ms = now_ms;
        }
    }

    /// Combat started again: a session still closing is active again (the head of 1.60.1's
    /// `0x141e67190`, with [`Meter::expire`]).
    pub fn resume(&mut self, now_ms: i64) {
        if let Some(s) = self
            .running()
            .filter(|s| s.state == SessionState::Closing && !s.expired(now_ms))
        {
            s.state = SessionState::Active;
            s.last_activity_ms = now_ms;
        }
    }

    /// Ends a session that has been closing for longer than [`CLOSING_MS`], at the time its combat
    /// ended. Returns the storages it holds data in as bits (`1 << storage`), 0 when none ended.
    pub fn expire(&mut self, now_ms: i64) -> u32 {
        let Some(ended) = self
            .running()
            .filter(|s| s.expired(now_ms))
            .map(|s| s.last_activity_ms)
        else {
            return 0;
        };
        self.end(ended);
        let totals = &self.sessions.back().expect("just ended").totals;
        let mut held = u32::from(!totals.deaths.is_empty()) << STORAGE_DEATHS;
        for (i, storage) in totals.storages.iter().enumerate() {
            held |= u32::from(!storage.is_empty()) << i;
        }
        held
    }

    /// An encounter started (1.60.1's `0x141e69460`, whose mark is the "(!) "): a session that has
    /// run for [`ENCOUNTER_JOIN_MS`] or less becomes the encounter's, else that session ends and a
    /// new one starts. True for a new one.
    pub fn start_encounter(&mut self, now_ms: i64, name: &str) -> bool {
        let marked = format!("(!) {name}");
        self.expire(now_ms);
        if let Some(s) = self
            .running()
            .filter(|s| s.duration_ms(now_ms) <= ENCOUNTER_JOIN_MS)
        {
            s.name = marked;
            s.state = SessionState::Active;
            return false;
        }
        self.open(now_ms, &marked);
        true
    }

    /// The sessions kept, oldest first.
    pub fn sessions(&self) -> &VecDeque<Session> {
        &self.sessions
    }

    /// The latest session.
    pub fn current(&self) -> Option<&Session> {
        self.sessions.back()
    }

    pub fn find(&self, id: u32) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == id)
    }

    fn add(
        &mut self,
        storage: usize,
        subject: &Actor,
        other: &Actor,
        spell_id: u32,
        minion: &str,
        amount: f64,
    ) {
        let key = SpellKey {
            spell_id,
            creature_name: minion.to_string(),
        };
        if let Some(s) = self.sessions.back_mut() {
            add_to(
                &mut s.totals,
                storage,
                &subject.unit,
                &other.unit,
                &key,
                amount,
            );
        }
        add_to(
            &mut self.overall,
            storage,
            &subject.unit,
            &other.unit,
            &key,
            amount,
        );
    }

    /// The running session takes the first enemy an ally fights in it as its name.
    fn name(&mut self, e: &MeterEvent) {
        let Some(s) = self.sessions.back_mut() else {
            return;
        };
        if !s.name.is_empty() || e.kind != EventKind::Damage {
            return;
        }
        if fights(&e.source.unit, &e.dest.unit) {
            s.name = e.dest.unit.name.clone();
        } else if fights(&e.dest.unit, &e.source.unit) {
            s.name = e.source.unit.name.clone();
        }
    }

    /// Adds the event to the running session and to Overall; returns the storages it changed as
    /// bits (`1 << storage`), 0 while no session runs or when it fills none. Each ally's last hits
    /// are kept also between sessions, for its next death.
    pub fn feed(&mut self, e: &MeterEvent) -> u32 {
        let (src, dst) = (&e.source.unit, &e.dest.unit);
        if e.kind == EventKind::Damage && dst.key != 0 && dst.ally && e.amount > 0.0 {
            let hits = self.last_hits.entry(dst.key).or_default();
            hits.push_back(DeathHit {
                time_ms: e.time_ms,
                attacker: e.source.clone(),
                spell_id: e.spell_id,
                amount: e.amount + e.absorbed,
                overkill: e.overkill,
                deadly: false,
            });
            if hits.len() > DEATH_HITS {
                hits.pop_front();
            }
        }
        if !self.is_open() {
            return 0;
        }
        self.name(e);
        let mut changed = 0u32;
        let minion = e.source.pet_name.as_str();
        let mut add = |meter: &mut Self, storage: usize, subject: &Actor, other: &Actor, amount| {
            meter.add(storage, subject, other, e.spell_id, minion, amount);
            changed |= 1 << storage;
        };
        match e.kind {
            EventKind::Damage => {
                let dealt = e.dealt();
                let counts = dealt > 0.0;
                if counts && src.key != 0 && src.ally && !dst.ally {
                    add(self, STORAGE_DAMAGE, &e.source, &e.dest, dealt);
                }
                if counts && dst.key != 0 && dst.ally {
                    add(self, STORAGE_DAMAGE_TAKEN, &e.dest, &e.source, dealt);
                }
                if counts && dst.key != 0 && dst.enemy && src.key != 0 && src.ally {
                    add(self, STORAGE_ENEMY_DAMAGE_TAKEN, &e.dest, &e.source, dealt);
                }
            }
            EventKind::Heal => {
                let effective = e.amount - e.overhealing;
                if src.key != 0 && src.ally && effective > 0.0 {
                    add(
                        self,
                        STORAGE_HEALING_AND_ABSORBS,
                        &e.source,
                        &e.dest,
                        effective,
                    );
                }
            }
            EventKind::Interrupt => {
                if src.key != 0 && src.ally {
                    add(self, STORAGE_INTERRUPTS, &e.source, &e.dest, 1.0);
                }
            }
            EventKind::Dispel => {
                if src.key != 0 && src.ally {
                    add(self, STORAGE_DISPELS, &e.source, &e.dest, 1.0);
                }
            }
            EventKind::Death => {
                if dst.key != 0 && dst.ally {
                    let mut death = Source {
                        unit: dst.clone(),
                        total: 1.0,
                        death_ms: e.time_ms,
                        death_recap_id: e.death_recap_id,
                        ..Source::default()
                    };
                    if let Some(hits) = self.last_hits.remove(&dst.key) {
                        death.hits = hits
                            .into_iter()
                            .filter(|hit| e.time_ms - hit.time_ms <= DEATH_HITS_MS)
                            .collect();
                        // Our reading of the DLL's choice: the last hit before the death is the
                        // deadly one (the killing blow is logged before the death).
                        if let Some(last) = death.hits.last_mut() {
                            last.deadly = true;
                        }
                    }
                    if let Some(s) = self.sessions.back_mut() {
                        s.totals.deaths.push(death.clone());
                    }
                    self.overall.deaths.push(death);
                    changed |= 1 << STORAGE_DEATHS;
                }
            }
        }
        // What lands while the session is closing (a killing blow after the death, a last tick)
        // counts, but does not put its end off.
        if changed != 0 {
            if let Some(s) = self.running().filter(|s| s.state == SessionState::Active) {
                s.last_activity_ms = s.last_activity_ms.max(e.time_ms);
            }
        }
        changed
    }

    /// Overall: the ended sessions' time and the running one's up to its last activity. Current:
    /// the latest session. Expired holds nothing (3.80.2 keeps no Expired session).
    pub fn view_of_type(&self, session_type: i64, now_ms: i64) -> View<'_> {
        match session_type {
            SESSION_OVERALL => View {
                totals: Some(&self.overall),
                duration_ms: self.overall_closed_ms
                    + self
                        .current()
                        .filter(|s| s.state != SessionState::Ended)
                        .map_or(0, Session::active_ms),
                ..View::default()
            },
            SESSION_CURRENT => self
                .current()
                .map_or_else(View::default, |s| self.view_of_session(s.id, now_ms)),
            _ => View::default(),
        }
    }

    pub fn view_of_session(&self, id: u32, now_ms: i64) -> View<'_> {
        let Some(s) = self.find(id) else {
            return View::default();
        };
        View {
            totals: Some(&s.totals),
            duration_ms: s.duration_ms(now_ms),
            timed_deaths: true,
            start_ms: s.start_ms,
        }
    }
}
