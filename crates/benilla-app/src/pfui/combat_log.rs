//! Project the session's combat packets into the ClassicAPI combat log
//! ([`benilla_pfui::combat_log`]): melee swings, spell and periodic damage, heals, power gains and
//! drains, damage shields, the environment, misses, casts, interrupts, dispels, kills and
//! summons; from the aura watcher's calls and the stack bytes' edges of each update packet, the
//! units' auras coming, going, stacking and being refreshed; and, from the units' health, deaths.
//! Each end is named with the `COMBATLOG_OBJECT_*` flags a ClassicAPI client gives it.
//!
//! Follows ClassicAPI's `combatlog/Packets.cpp`, `Casts.cpp`, `Execute.cpp`, `Miss.cpp`,
//! `Auras.cpp`, `Deaths.cpp` and `Entry.cpp`, and for the auras' casters and times
//! `aura/Source.cpp` ([`sources`]),
//! `aura/ComboDuration.cpp`, `aura/Data.cpp`'s duration packet and `ResolveTiming` ([`publish`]),
//! `aura/AreaCaster.cpp` and `turtle/Carnage.cpp`. The aura getters read the instance table
//! ([`benilla_ui::script::pfui_host::auras::set_sources`]).
//!

mod sources;

use crate::net::NetHandlerApp;
use benilla_pfui::combat_log::{self as log, Event, Unit};
use benilla_protocol::messages::{ExecuteLog, PeriodicTick};
use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::pfui_host::{self, auras as aura_getters};
use benilla_ui::script::{ScriptValue as V, UiScript};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sources::{Edit, Facts as _, Selector, Sources, SLOTS};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// A combat packet as it arrived: when, and what the unit it strikes or heals showed for health
/// and maximum health then (`None` for a packet with no such unit, or one not in view).
struct Arrived {
    event: SessionEvent,
    health: Option<(u32, u32)>,
    /// A dispel's spells that sat in a harmful slot of the victim's as the message came, which
    /// is before the update that removes them.
    harmful: Vec<u32>,
    at: Instant,
}

/// What the engine's aura handlers are called with (`OnAuraRemoved 0x612320`, `OnAuraAdded
/// 0x6123f0`, `OnAuraStacksChanged 0x612450`), which the DLL hooks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    /// `alive`: the unit's health as the watcher ran, which the loss line tests.
    Removed {
        slot: u8,
        spell: u32,
        alive: bool,
    },
    Added {
        slot: u8,
        spell: u32,
    },
    /// A slot's applications byte moved from `old` to `new`, each a stack count less one;
    /// `spell` is what the slot held once the packet was written, 0 for nothing.
    Stacks {
        slot: u8,
        spell: u32,
        old: u8,
        new: u8,
    },
}

/// What the feed projects, in the order it came.
enum Item {
    Packet(Box<Arrived>),
    Aura {
        unit: u64,
        change: Change,
        at: Instant,
    },
    /// A unit's health field moved from `old` to `new`.
    Health {
        unit: u64,
        old: u32,
        new: u32,
        at: Instant,
    },
    /// `SMSG_UPDATE_AURA_DURATION` for the player's `slot`, which held `spell` as it came.
    Duration {
        slot: u8,
        spell: u32,
        ms: i32,
    },
    /// `MSG_CHANNEL_UPDATE`'s pushback of the player's channel `spell` to `remaining` ms.
    ChannelPushback {
        spell: u32,
        remaining: u32,
        at: Instant,
    },
}

#[derive(Resource, Default)]
struct Events(Vec<Item>);

/// The unit whose health a packet changes: its damage or heal is measured against that health.
fn struck(event: &SessionEvent) -> Option<u64> {
    match event {
        SessionEvent::AttackerState(a) => Some(a.victim),
        SessionEvent::SpellDamageLog(s) => Some(s.target),
        SessionEvent::PeriodicAuraLog(p) => Some(p.target),
        SessionEvent::SpellHealLog(h) => Some(h.target),
        // A shield's damage goes back to the striker.
        SessionEvent::DamageShield(s) => Some(s.attacker),
        SessionEvent::EnvironmentalDamageLog(s) => Some(s.victim),
        SessionEvent::SpellInstaKillLog(k) => Some(k.victim),
        _ => None,
    }
}

/// The messages on a unit that its health field has not answered yet: the `Pending` of ClassicAPI's
/// `combatlog/PredictedHealth.cpp`, which gives 1.12's hits the overkill and its heals the
/// overhealing the server does not send.
///
/// Most damage and heal messages come before the health update that ends their tick, so the health
/// a message finds is the health before it, and a tick's second message on a unit must count its
/// first. A melee kill comes the other way round: the health of 0 arrives before the swing's
/// message, and what the unit had left before that is what the killing blow had to take
/// ([`health_changed`]).
struct Pending {
    /// The field's value the messages came on: they count only while it has it.
    field: i64,
    /// What they do to the unit's health.
    change: i64,
    /// The first of them.
    since: Instant,
}

impl Pending {
    fn stale(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.since) > PENDING_STALE
    }
}

/// `kStaleMs`: messages the field has not answered this long after the first of them cost the unit
/// no health (a game master in god mode, a creature a script holds at 1).
const PENDING_STALE: Duration = Duration::from_millis(1000);
/// `kHiddenMaxHealth`: a server that hides health sends a percentage with this maximum, whose
/// damage would read as overkill, so such a unit gets no prediction.
const HIDDEN_MAX_HEALTH: u32 = 100;

type Predictions = HashMap<u64, Pending>;

/// `Predict`: the unit's health with the messages since its field became `field`.
fn predict(table: &Predictions, guid: u64, field: i64, now: Instant) -> i64 {
    table
        .get(&guid)
        .filter(|p| p.field == field && !p.stale(now))
        .map_or(field, |p| field + p.change)
}

/// `Count`: one more message, as the change it makes to the unit's health.
fn count(table: &mut Predictions, guid: u64, field: i64, change: i64, now: Instant) {
    table.retain(|_, p| !p.stale(now));
    let fresh = || Pending {
        field,
        change: 0,
        since: now,
    };
    let p = table.entry(guid).or_insert_with(fresh);
    if p.field != field {
        *p = fresh();
    }
    p.change += change;
}

/// `OnHealthChanged`, the field's watcher: a changed field already counts the messages before it.
/// The exception is the drop to 0, which the killing blow's message may still follow: the health
/// they left the unit is kept for it, as a change from 0.
fn health_changed(table: &mut Predictions, guid: u64, old: u32, new: u32, now: Instant) {
    let left = predict(table, guid, i64::from(old as i32), now);
    table.remove(&guid);
    if left > 0 && new == 0 {
        count(table, guid, 0, left, now);
    }
}

/// `PredictedHealth::Damage`: the damage past the target's health, and the health before the hit
/// (the death recap's `currentHP`), `None` for a target out of view. A target whose health is
/// hidden keeps its field's value there and has no overkill.
fn overkill(
    table: &mut Predictions,
    guid: u64,
    field: Option<(u32, u32)>,
    now: Instant,
    damage: u32,
) -> (i64, Option<u32>) {
    let Some((field, max)) = field else {
        return (0, None);
    };
    if max == HIDDEN_MAX_HEALTH {
        return (0, Some(field));
    }
    let field = i64::from(field as i32);
    let health = predict(table, guid, field, now).max(0);
    let damage = i64::from(damage);
    let over = (damage - health).max(0);
    if damage > 0 {
        count(table, guid, field, over - damage, now);
    }
    (over, Some(health as u32))
}

/// `PredictedHealth::Heal`: the heal past the health the target is missing.
fn overhealing(
    table: &mut Predictions,
    guid: u64,
    field: Option<(u32, u32)>,
    now: Instant,
    amount: u32,
) -> i64 {
    let Some((field, max)) = field.filter(|(_, max)| amount > 0 && *max != HIDDEN_MAX_HEALTH)
    else {
        return 0;
    };
    let (field, amount) = (i64::from(field as i32), i64::from(amount));
    let missing = i64::from(max as i32) - predict(table, guid, field, now);
    let over = (amount - missing).clamp(0, amount);
    count(table, guid, field, amount - over, now);
    over
}

/// What the feed keeps for one interface: who was alive, so a death is an event, and the messages
/// the health fields have not answered.
#[derive(Default)]
struct Seen {
    alive: HashMap<u64, bool>,
    predicted: Predictions,
    /// What [`publish`] last gave this interface's getters, by unit and slot.
    published: HashMap<u64, HashMap<u8, Published>>,
    /// The last of this interface's spell sends seen ([`pfui_host::casts::sends_after`]).
    send: u64,
}

/// What the packets so far say about the auras, kept through a reload of the interface as the
/// DLL's tables are, and cleared with the session.
#[derive(Default)]
struct Auras {
    sources: Sources,
    recent: RecentCasts,
    /// `g_playerDurationMs` (`aura/Data.cpp`): the time the server last sent for each of the
    /// player's aura slots, kept past the aura.
    player_durations: HashMap<u8, u32>,
    /// `Teachers` (`aura/AreaCaster.cpp`), by party aura.
    teachers: HashMap<u32, Vec<u32>>,
    /// `g_lastMapId`.
    map: Option<u32>,
    swept: Option<Instant>,
    /// Turtle's Carnage, armed by a Ferocious Bite (`turtle/Carnage.cpp`).
    carnage: Option<Carnage>,
}

/// `g_target`, `g_lastCp`, `g_untilMs`: the unit the Bite's points and damage over time belong
/// to, the points last seen, and the window's end.
#[derive(Clone, Copy)]
struct Carnage {
    target: u64,
    points: u8,
    until: Instant,
}

/// `kWindowMs`: long enough for latency, short enough that the Bite's global cooldown rules out
/// an ability as the point's source.
const CARNAGE_WINDOW: Duration = Duration::from_millis(500);

/// One slot's published source, keyed by what it was made from, so a value is converted to
/// `GetTime` once and stays the same number while the instance does.
#[derive(Clone, Copy, PartialEq)]
struct Published {
    caster: u64,
    expires: Option<Instant>,
    ran_out: bool,
    source: aura_getters::Source,
}

/// `kWindowMs` (`combatlog/RecentCasts.cpp`): a cast is of use for the tick that follows its go.
const CAST_WINDOW: Duration = Duration::from_millis(1000);
/// `kRecords`.
const RECENT_CASTS: usize = 16;

struct Cast {
    at: Instant,
    caster: u64,
    spell: u32,
    hits: Vec<u64>,
}

/// ClassicAPI's `RecentCasts`: the last casts with their hit lists, for the messages that follow
/// a cast and do not name it (a dispel's spell, an instakill's caster).
#[derive(Default)]
struct RecentCasts(std::collections::VecDeque<Cast>);

impl RecentCasts {
    fn record(&mut self, caster: u64, spell: u32, hits: &[u64], now: Instant) {
        if spell == 0 || hits.is_empty() {
            return;
        }
        if self.0.len() == RECENT_CASTS {
            self.0.pop_front();
        }
        self.0.push_back(Cast {
            at: now,
            caster,
            spell,
            hits: hits.to_vec(),
        });
    }

    /// The records inside the window, newest first.
    fn recent(&self, now: Instant) -> impl Iterator<Item = &Cast> {
        self.0
            .iter()
            .rev()
            .take_while(move |c| now.saturating_duration_since(c.at) <= CAST_WINDOW)
    }

    /// `SpellByEffect`: `caster`'s newest cast that hit `target` with a spell `has` accepts.
    fn by_effect(
        &self,
        caster: u64,
        target: u64,
        now: Instant,
        has: impl Fn(u32) -> bool,
    ) -> Option<u32> {
        self.recent(now)
            .find(|c| c.caster == caster && c.hits.contains(&target) && has(c.spell))
            .map(|c| c.spell)
    }

    /// `CasterOf`: who last cast `spell` at `target`, 0 for no one seen.
    fn caster_of(&self, spell: u32, target: u64, now: Instant) -> u64 {
        self.recent(now)
            .find(|c| c.spell == spell && c.hits.contains(&target))
            .map_or(0, |c| c.caster)
    }
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<Events>();
    app.net_handler(SessionEventKind::AttackerState, receive);
    app.net_handler(SessionEventKind::SpellDamageLog, receive);
    app.net_handler(SessionEventKind::PeriodicAuraLog, receive);
    app.net_handler(SessionEventKind::SpellHealLog, receive);
    app.net_handler(SessionEventKind::SpellEnergizeLog, receive);
    app.net_handler(SessionEventKind::DamageShield, receive);
    app.net_handler(SessionEventKind::EnvironmentalDamageLog, receive);
    app.net_handler(SessionEventKind::SpellLogMiss, receive);
    app.net_handler(SessionEventKind::PartyKillLog, receive);
    app.net_handler(SessionEventKind::SpellInstaKillLog, receive);
    app.net_handler(SessionEventKind::ProcResist, receive);
    app.net_handler(SessionEventKind::SpellOrDamageImmune, receive);
    app.net_handler(SessionEventKind::SpellDispelLog, receive);
    app.net_handler(SessionEventKind::DispelFailed, receive);
    app.net_handler(SessionEventKind::SpellLogExecute, receive);
    app.net_handler(SessionEventKind::SpellStart, receive);
    app.net_handler(SessionEventKind::SpellGo, receive);
    app.net_handler(SessionEventKind::CastResult, receive);
    app.net_handler(SessionEventKind::AuraDuration, receive);
    app.net_handler(SessionEventKind::ChannelUpdate, receive);
    // After the net plugin's own handler, whose notify pass writes what this one reads.
    app.net_handler(SessionEventKind::ObjectUpdateEnd, watched);
    app.net_handler(SessionEventKind::Disconnected, receive);
    app.net_handler(SessionEventKind::LoggedOut, receive);
    app.add_systems(
        Update,
        feed.in_set(crate::ui_script::UiFeed)
            .after(crate::ui_unit::UnitFeed)
            .run_if(crate::ui_script::ingame_ui_up),
    );
}

fn receive(
    In(event): In<SessionEvent>,
    mut events: ResMut<Events>,
    objects: crate::net::Objects,
    channel: Option<Res<crate::spell::ActiveChannel>>,
) {
    let health = struck(&event)
        .and_then(|guid| objects.object(guid))
        .and_then(|f| Some((f.unit_health()?, f.unit_max_health()?)));
    let harmful = match &event {
        SessionEvent::SpellDispelLog(s) => objects.object(s.victim).map_or_else(Vec::new, |f| {
            f.unit_auras()
                .filter(|a| a.slot >= 32 && s.spell_ids.contains(&a.spell_id))
                .map(|a| a.spell_id)
                .collect()
        }),
        _ => Vec::new(),
    };
    match event {
        // The slot's spell is read as the packet comes: an application's packet is ahead of the
        // update that fills its slot, so a slot holding a spell held it already.
        SessionEvent::AuraDuration { slot, remaining_ms } => {
            let spell = objects
                .player()
                .and_then(|me| objects.store_of(me))
                .and_then(|store| store.0.unit_aura_ids().nth(usize::from(slot)))
                .unwrap_or(0);
            events.0.push(Item::Duration {
                slot,
                spell,
                ms: remaining_ms,
            });
        }
        // `ParseChannelUpdate`: a pushback shortens the channel's auras on its targets too.
        SessionEvent::ChannelUpdate { remaining_ms } if remaining_ms != 0 => {
            let now = Instant::now();
            if let Some(spell) = channel.and_then(|c| c.current(now)) {
                events.0.push(Item::ChannelPushback {
                    spell,
                    remaining: remaining_ms,
                    at: now,
                });
            }
        }
        SessionEvent::AttackerState(_)
        | SessionEvent::SpellDamageLog(_)
        | SessionEvent::PeriodicAuraLog(_)
        | SessionEvent::SpellHealLog(_)
        | SessionEvent::SpellEnergizeLog(_)
        | SessionEvent::DamageShield(_)
        | SessionEvent::EnvironmentalDamageLog(_)
        | SessionEvent::SpellLogMiss(_)
        | SessionEvent::PartyKillLog(_)
        | SessionEvent::SpellInstaKillLog(_)
        | SessionEvent::ProcResist(_)
        | SessionEvent::SpellOrDamageImmune(_)
        | SessionEvent::SpellDispelLog(_)
        | SessionEvent::DispelFailed(_)
        | SessionEvent::SpellLogExecute(_)
        | SessionEvent::SpellStart { .. }
        | SessionEvent::SpellGo { .. }
        | SessionEvent::CastResult { .. }
        | SessionEvent::Disconnected { .. }
        | SessionEvent::LoggedOut => events.0.push(Item::Packet(Box::new(Arrived {
            event,
            health,
            harmful,
            at: Instant::now(),
        }))),
        _ => (),
    }
}

/// One slot's aura in the watcher's dwords, the 48 slot ids and the 6 `AURAFLAGS` words: its
/// spell when that is nonzero and the slot's flag nibble has a bit of 0xe (`0x604d5d`).
fn held(span: &[u32; crate::net::AURA_WATCH_SPAN], slot: usize) -> Option<u32> {
    let nibble = (span[SLOTS + slot / 8] >> ((slot % 8) * 4)) & 0xe;
    (span[slot] != 0 && nibble != 0).then_some(span[slot])
}

/// One call of the aura watcher `0x604d00` as the handlers it calls: the removals, then the
/// adds, each by slot ascending. A slot is removed when its old aura is not still there and
/// added when its new one was not.
fn aura_steps(
    old: &[u32; crate::net::AURA_WATCH_SPAN],
    new: &[u32; crate::net::AURA_WATCH_SPAN],
    alive: bool,
) -> Vec<Change> {
    let moved =
        |from, to, slot: usize| held(from, slot).filter(|spell| held(to, slot) != Some(*spell));
    let removed = (0..SLOTS).filter_map(|slot| {
        moved(old, new, slot).map(|spell| Change::Removed {
            slot: slot as u8,
            spell,
            alive,
        })
    });
    let added = (0..SLOTS).filter_map(|slot| {
        moved(new, old, slot).map(|spell| Change::Added {
            slot: slot as u8,
            spell,
        })
    });
    removed.chain(added).collect()
}

/// An update packet's end: the aura watcher's calls and the stack bytes' edges its notify pass
/// wrote, in the pass's order, as the engine calls its aura handlers inside the packet, and the
/// health fields' edges. Each stack byte is its own watch (`0x604ea0`), called on any change with
/// the old byte.
fn watched(
    In(event): In<SessionEvent>,
    mut calls: MessageReader<crate::net::AuraFieldsChanged>,
    mut edges: MessageReader<crate::net::FieldChanged>,
    objects: crate::net::Objects,
    mut events: ResMut<Events>,
) {
    use benilla_protocol::field::{FIELD_UNIT_AURAAPPLICATIONS, FIELD_UNIT_HEALTH};
    let SessionEvent::ObjectUpdateEnd = event else {
        return;
    };
    let at = Instant::now();
    let mut steps: Vec<(crate::lanes::Stamp, u64, Change)> = Vec::new();
    for call in calls.read() {
        let alive = call.health as i32 > 0;
        steps.extend(
            aura_steps(&call.old, &call.new, alive)
                .into_iter()
                .map(|change| (call.at, call.guid, change)),
        );
    }
    for edge in edges.read() {
        if edge.unit_field(FIELD_UNIT_HEALTH) {
            events.0.push(Item::Health {
                unit: edge.guid,
                old: edge.old,
                new: edge.new,
                at,
            });
        }
        let Some(word) = edge.unit_array_slot(FIELD_UNIT_AURAAPPLICATIONS, SLOTS as u16 / 4) else {
            continue;
        };
        for byte in 0..4u16 {
            let (old, new) = (
                (edge.old >> (byte * 8)) as u8,
                (edge.new >> (byte * 8)) as u8,
            );
            if old == new {
                continue;
            }
            let slot = word * 4 + byte;
            let spell = objects
                .object(edge.guid)
                .and_then(|f| f.unit_aura_ids().nth(usize::from(slot)))
                .unwrap_or(0);
            let change = Change::Stacks {
                slot: slot as u8,
                spell,
                old,
                new,
            };
            steps.push((edge.at, edge.guid, change));
        }
    }
    steps.sort_by_key(|step| step.0);
    events.0.extend(
        steps
            .into_iter()
            .map(|(_, unit, change)| Item::Aura { unit, change, at }),
    );
}

/// Everything an event's ends and spells are described with.
#[derive(SystemParam)]
struct Describe<'w, 's> {
    objects: crate::net::Objects<'w, 's>,
    names: Res<'w, crate::names::NameCache>,
    group: Res<'w, crate::ui_party::GroupState>,
    relations: crate::target::RelationWorld<'w, 's>,
    selection: Res<'w, crate::target::Selection>,
    me: Res<'w, crate::net::SelfGuid>,
    spells: Option<Res<'w, crate::ui_action::Spells>>,
    /// The player's talent modifiers, for the time of an aura they cast.
    mods: Option<Res<'w, crate::spell::SpellModifiers>>,
    /// The player's known spells, the DLL's `Spell::Known`.
    actions: Option<Res<'w, crate::ui_action::PlayerActions>>,
    skill_lines: Option<Res<'w, crate::ui_spellbook::SkillLines>>,
    gameobjects: Option<Res<'w, crate::go_templates::GameObjectTemplates>>,
    items: Option<Res<'w, crate::items::Items>>,
    poses: Query<'w, 's, &'static GlobalTransform>,
    map: Option<Res<'w, benilla_world::world_map::CurrentMap>>,
}

/// `HIGHGUID_UNIT`, `HIGHGUID_GAMEOBJECT`, `HIGHGUID_DYNAMICOBJECT` and `HIGHGUID_PET`, the
/// guids' top halves.
const HIGH_CREATURE: u64 = 0xF130;
const HIGH_GAMEOBJECT: u64 = 0xF110;
const HIGH_DYNAMICOBJECT: u64 = 0xF100;
const HIGH_PET: u64 = 0xF140;

impl Describe<'_, '_> {
    fn me(&self) -> u64 {
        self.me.0.unwrap_or(0)
    }

    /// `IsPlayerGuid` (`combatlog/Entry.cpp`): the empty guid is no player's.
    fn is_player(guid: u64) -> bool {
        guid != 0 && guid >> 48 == 0
    }

    /// The fields of a unit the client holds.
    fn held_unit(&self, guid: u64) -> Option<&benilla_protocol::ObjectFields> {
        use benilla_protocol::messages::ObjectType;
        self.objects.object(guid).filter(|fields| {
            matches!(
                fields.object_type(),
                Some(ObjectType::Unit | ObjectType::Player)
            )
        })
    }

    /// `OwnerGuid` (`unit/Identity.cpp`): a held unit's charmer, else its creator.
    fn owner(&self, guid: u64) -> Option<u64> {
        let fields = self.held_unit(guid)?;
        [fields.unit_charmed_by(), fields.unit_created_by()]
            .into_iter()
            .flatten()
            .find(|owner| *owner != 0)
    }

    /// `Controller` (`combatlog/Entry.cpp`): the guid an end answers to, whose side it is on: a
    /// held unit's owner, a held game object's creator (0 for one nobody made), itself for any
    /// other. A minion's minion, a totem's totem, answers to its master's owner.
    fn controller(&self, guid: u64) -> u64 {
        use benilla_protocol::messages::ObjectType;
        let owner = match self.objects.object(guid) {
            Some(fields) if fields.object_type() == Some(ObjectType::GameObject) => {
                fields.gameobject_created_by().unwrap_or(0)
            }
            _ => self.owner(guid).unwrap_or(guid),
        };
        if owner == guid || Self::is_player(owner) {
            return owner;
        }
        self.owner(owner).unwrap_or(owner)
    }

    fn in_party(&self, guid: u64) -> bool {
        self.group.party_slots().any(|m| m.guid == guid)
    }

    fn in_raid(&self, guid: u64) -> bool {
        self.group.raid_rows().any(|g| g == guid)
    }

    /// `ObjectFlags` (`combatlog/Entry.cpp`): what the object is, whether a player controls it,
    /// its controller's group, and how it feels about the player. `controller` is
    /// [`Self::controller`]'s answer for it.
    fn flags(&self, guid: u64, controller: u64, focus: Option<u64>) -> u32 {
        let player = Self::is_player(guid);
        let high = guid >> 48;
        let kind = if !player && !matches!(high, HIGH_CREATURE | HIGH_PET) {
            log::TYPE_OBJECT
        } else if controller != guid {
            // One with a charmer or a summoner is a pet, a charmed player too; another a guardian.
            let mastered = self.held_unit(guid).is_some_and(|fields| {
                [fields.unit_charmed_by(), fields.unit_summoned_by()]
                    .into_iter()
                    .flatten()
                    .any(|master| master != 0)
            });
            if mastered {
                log::TYPE_PET
            } else {
                log::TYPE_GUARDIAN
            }
        } else if player {
            log::TYPE_PLAYER
        } else if high == HIGH_PET {
            log::TYPE_PET
        } else {
            log::TYPE_NPC
        };
        let control = if Self::is_player(controller) {
            log::CONTROL_PLAYER
        } else {
            log::CONTROL_NPC
        };
        // The player's own are friendly; a hostile unit is an outsider whatever its group, and a
        // group's that is not hostile is friendly.
        let felt = reaction_flag(self.held_unit(guid).and_then(|_| self.reaction(guid)));
        let grouped = felt != log::REACTION_HOSTILE;
        let affiliation = if controller == self.me() {
            log::AFFILIATION_MINE
        } else if grouped && self.in_party(controller) {
            log::AFFILIATION_PARTY
        } else if grouped && self.in_raid(controller) {
            log::AFFILIATION_RAID
        } else {
            log::AFFILIATION_OUTSIDER
        };
        let reaction = if affiliation == log::AFFILIATION_OUTSIDER {
            felt
        } else {
            log::REACTION_FRIENDLY
        };
        let mut flags = kind | control | affiliation | reaction;
        if self.selection.guid == Some(guid) {
            flags |= log::TARGET;
        }
        if focus == Some(guid) {
            flags |= log::FOCUS;
        }
        flags
    }

    /// The unit's reaction toward the player on the internal scale, 0 hated to 7 exalted
    /// (`UnitReaction 0x6061e0`); `None` for a unit not in view.
    fn reaction(&self, guid: u64) -> Option<u8> {
        let store = self.objects.store(guid)?;
        let unit = self.relations.unit_of(guid, store);
        let me = self.relations.me()?;
        Some(self.relations.get().reaction(&unit, &me))
    }

    /// `ObjectName` (`combatlog/Entry.cpp`), the steps of the client's own log (`0x6264e0`); `None`
    /// for an object nothing names.
    fn name(&self, guid: u64) -> Option<String> {
        use crate::ui_chat::combat::{object_name, unit_name, NameSources};
        let held = self.objects.store(guid);
        let ask = crate::query_cache::Ask::Read;
        let (Some(gameobjects), Some(items)) = (&self.gameobjects, &self.items) else {
            return unit_name(guid, held, &self.names, ask);
        };
        let sources = NameSources {
            names: &self.names,
            gameobjects,
            items,
        };
        object_name(guid, held, &sources, ask)
    }

    /// `SetItem`'s name: the item cache's record, which a miss does not ask for.
    fn item_name(&self, entry: i32) -> V {
        u32::try_from(entry)
            .ok()
            .zip(self.items.as_ref())
            .and_then(|(entry, items)| items.template(entry, 0, crate::query_cache::Ask::Read))
            .filter(|item| !item.name.is_empty())
            .map_or(V::Nil, |item| V::Str(item.name.clone()))
    }

    fn unit(&self, guid: u64, focus: Option<u64>) -> Option<Unit> {
        (guid != 0).then(|| {
            let controller = self.controller(guid);
            // `RaidFlags`: a mark shows in the log only in a group.
            let mark = self.group.raid_target_index(guid);
            Unit {
                guid,
                name: self.name(guid),
                flags: self.flags(guid, controller, focus),
                raid_flags: if self.group.in_group && (1..=8).contains(&mark) {
                    1 << (mark - 1)
                } else {
                    0
                },
                controller: (controller != 0 && controller != guid)
                    .then(|| (controller, self.name(controller))),
            }
        })
    }

    /// A spell's `spellId, spellName, spellSchool`, the school as a mask.
    fn spell(&self, id: u32) -> [V; 3] {
        let def = self.spells.as_ref().and_then(|s| s.catalog.get(id));
        [
            V::Int(i64::from(id)),
            def.map_or(V::Nil, |d| V::Str(d.name.clone())),
            V::Int(def.map_or(1, |d| 1 << d.school.min(6))),
        ]
    }

    fn def(&self, id: u32) -> Option<&benilla_formats::SpellDisplay> {
        self.spells.as_ref().and_then(|s| s.catalog.get(id))
    }

    /// `Hidden` (`combatlog/Entry.cpp`): no record, no name, or `SPELL_ATTR_DO_NOT_DISPLAY` or
    /// `SPELL_ATTR_DO_NOT_LOG`, the spells 1.12's own log formatters drop.
    fn hidden(&self, id: u32) -> bool {
        self.def(id)
            .is_none_or(|d| d.attributes & 0x180 != 0 || d.name.is_empty())
    }

    /// `Logged` (`combatlog/Casts.cpp`), the rule both cast lines share: not hidden, no
    /// `SPELL_EFFECT_LEARN_SPELL` (36), and `AttributesEx4 0x1` clear.
    fn logged(&self, id: u32) -> bool {
        !self.hidden(id)
            && self
                .def(id)
                .is_some_and(|d| !d.effects.contains(&36) && d.attributes_ex4 & 0x1 == 0)
    }

    fn in_view(&self, guid: u64) -> bool {
        self.objects.object(guid).is_some()
    }

    /// `PlayerControlled`: a unit in view with `UNIT_FLAG_PLAYER_CONTROLLED`.
    fn player_controlled(&self, guid: u64) -> bool {
        self.objects
            .object(guid)
            .is_some_and(|fields| fields.unit_flags() & 0x8 != 0)
    }

    fn spell_name(&self, id: u32) -> Option<String> {
        self.spells
            .as_ref()
            .and_then(|s| s.catalog.get(id))
            .map(|d| d.name.clone())
    }

    /// Auto Shot, Shoot and Throw log as `RANGE_*`.
    /// `Ranged` (`combatlog/Entry.cpp`): `AttributesEx3 0x8000`, the ranged-weapon spells.
    fn ranged(&self, id: u32) -> bool {
        self.def(id).is_some_and(|d| d.attributes_ex3 & 0x8000 != 0)
    }

    /// `LogsAura` (`combatlog/Entry.cpp`): not hidden and not passive.
    fn logs_aura(&self, id: u32) -> bool {
        !self.hidden(id) && self.def(id).is_some_and(|d| !d.passive)
    }

    /// `LogsAuraStacks`: not hidden, and a spell that stacks.
    fn logs_aura_stacks(&self, id: u32) -> bool {
        !self.hidden(id) && self.def(id).is_some_and(|d| d.stack_amount > 1)
    }

    /// `Totem::Owner::OfTotem`: the shaman a totem's auras are named for. A totem is the unit
    /// whose `UNIT_CREATED_BY_SPELL` has a totem-summon effect (87 to 90); its owner is its
    /// `UNIT_FIELD_CREATEDBY`.
    fn totem_owner(&self, guid: u64) -> Option<u64> {
        if Self::is_player(guid) {
            return None;
        }
        let fields = self.objects.object(guid)?;
        let summon = fields.unit_created_by_spell().filter(|id| *id != 0)?;
        self.def(summon)?
            .effects
            .iter()
            .any(|effect| (87..=90).contains(effect))
            .then(|| fields.unit_created_by())
            .flatten()
            .filter(|owner| *owner != 0)
    }

    /// `ShieldSpell` (`combatlog/Packets.cpp`): the one damage-shield aura (aura effect 15) of
    /// `school` among `owner`'s auras, which the message finds still on it. An owner out of
    /// view, or two shields of one school, name none.
    fn shield_spell(&self, owner: u64, school: u32) -> Option<u32> {
        let fields = self.objects.object(owner)?;
        let mut found = None;
        for aura in fields.unit_auras().filter(|a| a.spell_id != 0) {
            let shield = self
                .def(aura.spell_id)
                .is_some_and(|d| d.school == school && d.effect_apply_aura.contains(&15));
            if !shield {
                continue;
            }
            if found.is_some_and(|other| other != aura.spell_id) {
                return None;
            }
            found = Some(aura.spell_id);
        }
        found
    }

    /// Whether the client holds `guid` as a unit or a game object (`0x6e7d13`), the test the
    /// spell-go miss list picks its caster by.
    fn holds_unit_or_object(&self, guid: u64) -> bool {
        use benilla_protocol::messages::ObjectType;
        self.objects.object(guid).is_some_and(|fields| {
            matches!(
                fields.object_type(),
                Some(ObjectType::Unit | ObjectType::Player | ObjectType::GameObject)
            )
        })
    }

    fn health(&self, guid: u64) -> Option<(u32, u32)> {
        let f = self.objects.object(guid)?;
        Some((f.unit_health()?, f.unit_max_health()?))
    }

    /// `Spell::Known::IsKnown`: the player's known-spell bits.
    fn knows(&self, spell: u32) -> bool {
        self.actions
            .as_ref()
            .is_some_and(|known| known.spells.contains(&spell))
    }

    /// A unit's aura slots as its fields hold them, `None` for one out of view.
    fn aura_ids(&self, unit: u64) -> Option<[u32; SLOTS]> {
        use benilla_protocol::messages::ObjectType;
        let fields = self.objects.object(unit)?;
        if !matches!(
            fields.object_type(),
            Some(ObjectType::Unit | ObjectType::Player)
        ) {
            return None;
        }
        let mut ids = [0; SLOTS];
        for (id, slot) in fields.unit_aura_ids().zip(&mut ids) {
            *slot = id;
        }
        Some(ids)
    }

    /// `TryComboScaledMs` (`aura/ComboDuration.cpp`): the player's finisher lasts
    /// `base + (max - base) * points / 5` for the combo points its send carried, from a
    /// registered override, else its `SpellDuration.dbc` row, else (a row the client's data
    /// lacks) Turtle's known values; the player's duration modifiers apply after. `None` keeps the
    /// regular duration: no points, no combo range, or no row.
    fn combo_duration(&self, lua: &benilla_pfui::Lua, spell: u32) -> Option<Duration> {
        use benilla_pfui::duration_mods as mods;
        let now = pfui_host::now(lua);
        let points = pfui_host::casts::take_combo_points(lua, spell, now);
        let spells = self.spells.as_ref()?;
        let def = spells.catalog.get(spell)?;
        let (base, max) = match mods::combo_override(lua, spell) {
            Some(span) => span,
            None => match spells.durations.get(def.duration_index) {
                Some(row) => (row.base_ms, row.max_ms),
                None if def.duration_index != 0 => mods::turtle_dangling_combo(spell)?,
                None => return None,
            },
        };
        let ms = mods::combo_scaled_ms(base, max, points)?;
        let ms = self.mods.as_deref().map_or(ms, |m| m.apply(def, 1, ms));
        u64::try_from(ms)
            .ok()
            .filter(|ms| *ms > 0)
            .map(Duration::from_millis)
    }

    /// Turtle's Dark Harvest (`turtle/DarkHarvest.cpp`): while a warlock channels it, the time
    /// between the ticks of their Affliction dots on the target is 30 % shorter, and the dots keep
    /// their tick count. The percent is the rank record's second effect, as its tooltip prints
    /// it. `None` without Turtle's record, which `Turtle::Detected()` gates in the DLL.
    fn dark_harvest(&self) -> Option<sources::Compression> {
        const WARLOCK: u32 = 5;
        const DARK_HARVEST: u64 = 0x40_0000_0000;
        // Corruption, Drain Life, Curse of Agony, Drain Soul, Siphon Life, Curse of Doom.
        const AFFLICTION: u64 = 0x2 | 0x8 | 0x400 | 0x4000 | 0x1_0000_0000 | 0x2_0000_0000;
        const RANK_1: u32 = 52550;
        let def = self
            .def(RANK_1)
            .filter(|d| d.spell_family == WARLOCK && d.spell_family_flags & DARK_HARVEST != 0)?;
        let percent = def.effect_base_points[1] + 1;
        Some(sources::Compression {
            trigger: Selector {
                family: WARLOCK,
                mask: DARK_HARVEST,
                icon: 0,
            },
            affected: Selector {
                family: WARLOCK,
                mask: AFFLICTION,
                icon: 0,
            },
            percent: if percent < 0 {
                percent.unsigned_abs()
            } else {
                30
            },
        })
    }

    /// The rule Stinging Nettle gives a trigger of the player's (`turtle/StingingNettle.cpp`):
    /// Mongoose Bite and the fire traps' effects make the server add the hunter's Serpent Sting
    /// at a share of its time, the higher known rank's. The Serpent Stings and that percent.
    fn nettle(&self, trigger: u32) -> Option<(Selector, u32)> {
        const HUNTER: u32 = 9;
        const FIRE_TRAP_EFFECT: u64 = 0x4;
        const SERPENT_STING: u64 = 0x4000;
        // By id: Raptor Strike shares their family bit and triggers nothing.
        const MONGOOSE_BITE: [u32; 4] = [1495, 14269, 14270, 14271];
        // Each rank with the server's own percent, for a record without one.
        const RANKS: [(u32, u32); 2] = [(51580, 40), (51579, 20)];
        let triggers = MONGOOSE_BITE.contains(&trigger)
            || self.def(trigger).is_some_and(|d| {
                d.spell_family == HUNTER && d.spell_family_flags & FIRE_TRAP_EFFECT != 0
            });
        let (rank, fallback) = RANKS
            .into_iter()
            .find(|(rank, _)| triggers && self.knows(*rank))?;
        let percent = self
            .def(rank)
            .map(|d| d.effect_base_points[0] + 1)
            .filter(|percent| *percent > 0)
            .map_or(fallback, |percent| percent as u32);
        let stings = Selector {
            family: HUNTER,
            mask: SERPENT_STING,
            icon: 0,
        };
        Some((stings, percent))
    }

    /// `ArmTargetTriggers`' walk: the auras the player's talents may cast on a unit `spell` hits,
    /// each as `(aura, whether the talent always does, the aura's most stacks)`. A talent is a
    /// known spell with a target-trigger aura (109) whose family is the spell's and whose affect
    /// mask its family flags overlap; its chance is base points plus base dice, a roll when the
    /// die has sides.
    fn target_triggers(&self, spell: u32) -> Vec<(u32, bool, u32)> {
        const APPLY_AURA: u32 = 6;
        const ADD_TARGET_TRIGGER: u32 = 109;
        let (Some(def), Some(known)) = (self.def(spell), self.actions.as_ref()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for talent in known.spells.iter().filter_map(|id| self.def(*id)) {
            for i in 0..3 {
                let aura = talent.effect_trigger_spell[i];
                if talent.effects[i] != APPLY_AURA
                    || talent.effect_apply_aura[i] != ADD_TARGET_TRIGGER
                    || def.spell_family != talent.spell_family
                    || def.spell_family_flags & u64::from(talent.effect_item_type[i]) == 0
                    || !self.applies_aura(aura)
                {
                    continue;
                }
                let certain = talent.effect_die_sides[i] <= 1
                    && talent.effect_base_points[i] + talent.effect_base_dice[i] >= 100;
                let most = self.def(aura).map_or(0, |d| d.stack_amount);
                out.push((aura, certain, most));
            }
        }
        out
    }

    /// `Teachers` (`aura/AreaCaster.cpp`): the spells that teach `spell`, those with a
    /// `SkillLineAbility` row that are the spell or share its name, as Leader of the Pack's aura
    /// has no row and the talent that grants it has.
    fn teachers(&self, spell: u32, name: &str) -> Vec<u32> {
        let (Some(spells), Some(lines)) = (self.spells.as_ref(), self.skill_lines.as_ref()) else {
            return Vec::new();
        };
        spells
            .catalog
            .iter()
            .filter(|(id, d)| *id == spell || d.name == name)
            .map(|(id, _)| id)
            .filter(|id| lines.catalog.first_line(*id).is_some())
            .collect()
    }

    /// `Aura::AreaCaster::OfPartyAura`: who cast a party area aura (effect 35) that `target`
    /// just took, which no packet says. The caster keeps its own copy, so it is a unit in view
    /// carrying an aura of the spell's name (every rank shares it): a totem, named as its
    /// owner; else the player, when they know a spell that teaches it, carry it, and the target
    /// is them or in their party; else another player whose race and class can learn it. Of the
    /// candidates of a kind the target's own wins, then the nearest. 0 for none.
    fn party_aura_caster(
        &self,
        target: u64,
        spell: u32,
        teachers: &mut HashMap<u32, Vec<u32>>,
    ) -> u64 {
        const APPLY_AREA_AURA_PARTY: u32 = 35;
        let Some(def) = self
            .def(spell)
            .filter(|d| d.effects.contains(&APPLY_AREA_AURA_PARTY) && !d.name.is_empty())
        else {
            return 0;
        };
        let place = |entity| {
            self.poses
                .get(entity)
                .ok()
                .map(GlobalTransform::translation)
        };
        let Some(at) = self.objects.entity(target).and_then(place) else {
            return 0;
        };
        let teachers = teachers
            .entry(spell)
            .or_insert_with(|| self.teachers(spell, &def.name));
        let carries = |fields: &benilla_protocol::ObjectFields| {
            fields
                .unit_auras()
                .any(|a| self.def(a.spell_id).is_some_and(|d| d.name == def.name))
        };
        let can_learn = |fields: &benilla_protocol::ObjectFields| {
            let (Some(lines), Some(race), Some(class)) = (
                self.skill_lines.as_ref(),
                fields.unit_race(),
                fields.unit_class(),
            ) else {
                return false;
            };
            teachers
                .iter()
                .any(|id| lines.catalog.ability(*id, race, class).is_some())
        };
        let me = self.me();
        let (mut totems, mut players) = (Nearest::default(), Nearest::default());
        for (guid, entity, fields) in self.objects.iter() {
            let caster = if guid >> 48 == HIGH_CREATURE {
                self.totem_owner(guid).unwrap_or(0)
            } else if Self::is_player(guid) && guid != me && !teachers.is_empty() {
                // The player is decided below, from what they know.
                guid
            } else {
                0
            };
            let totem = caster != guid;
            if caster == 0 || (!totem && !can_learn(fields)) || !carries(fields) {
                continue;
            }
            let best = if totem { &mut totems } else { &mut players };
            best.offer(caster, place(entity), target, at);
            if totems.own {
                break;
            }
        }
        if totems.caster != 0 {
            return totems.caster;
        }
        if (target == me || self.in_party(target))
            && teachers.iter().any(|id| self.knows(*id))
            && self.objects.object(me).is_some_and(carries)
        {
            return me;
        }
        players.caster
    }
}

/// `Best` (`aura/AreaCaster.cpp`): the candidate of one kind, the target's own, else the
/// nearest.
#[derive(Default)]
struct Nearest {
    caster: u64,
    distance: Option<f32>,
    own: bool,
}

impl Nearest {
    fn offer(&mut self, candidate: u64, at: Option<Vec3>, target: u64, target_at: Vec3) {
        if self.own {
            return;
        }
        if candidate == target {
            (self.caster, self.own) = (candidate, true);
            return;
        }
        let Some(distance) = at.map(|at| at.distance_squared(target_at)) else {
            return;
        };
        if self.distance.is_none_or(|best| distance < best) {
            (self.caster, self.distance) = (candidate, Some(distance));
        }
    }
}

impl sources::Facts for Describe<'_, '_> {
    fn applies_aura(&self, spell: u32) -> bool {
        self.def(spell)
            .is_some_and(|d| d.effect_apply_aura.iter().any(|aura| *aura != 0))
    }

    fn duration(&self, spell: u32, caster: u64) -> Option<Duration> {
        let spells = self.spells.as_ref()?;
        let def = spells.catalog.get(spell)?;
        let mods = self.mods.as_deref().filter(|_| caster == self.me());
        let ms = super::casts::duration(spells, def, self.objects.object(caster), mods);
        u64::try_from(ms)
            .ok()
            .filter(|ms| *ms > 0)
            .map(Duration::from_millis)
    }

    fn judgement(&self, spell: u32) -> bool {
        const PALADIN: u32 = 10;
        const ALWAYS_HIT: u32 = 0x4_0000;
        self.def(spell)
            .is_some_and(|d| d.spell_family == PALADIN && d.attributes_ex3 & ALWAYS_HIT != 0)
    }

    fn fits(&self, spell: u32, to: Selector) -> bool {
        self.def(spell).is_some_and(|d| {
            d.spell_family == to.family
                && (to.mask == 0 || d.spell_family_flags & to.mask != 0)
                && (to.icon == 0 || d.icon_id == to.icon)
        })
    }

    fn drains(&self, spell: u32) -> bool {
        const PERIODIC_DAMAGE: u32 = 3;
        const PERIODIC_LEECH: u32 = 53;
        self.def(spell).is_some_and(|d| {
            d.effect_apply_aura
                .iter()
                .any(|aura| matches!(*aura, PERIODIC_DAMAGE | PERIODIC_LEECH))
        })
    }

    /// `Unit::AddSpellAuraHolder`'s rule for a copy from another caster: a persistent area aura and
    /// a channel stand beside it, and so does a spell with `SPELL_ATTR_EX3_DOT_STACKING_RULE` or
    /// one that applies nothing but damage and healing over time, drains and dummies.
    fn one_holder(&self, spell: u32) -> bool {
        const PERSISTENT_AREA_AURA: u32 = 27;
        const CHANNELED: u32 = 0x4 | 0x40;
        const DOT_STACKING_RULE: u32 = 0x80;
        self.def(spell).is_some_and(|d| {
            !d.effects.contains(&PERSISTENT_AREA_AURA)
                && d.attributes_ex & CHANNELED == 0
                && d.attributes_ex3 & DOT_STACKING_RULE == 0
                && d.effect_apply_aura
                    .iter()
                    .any(|aura| !matches!(aura, 0 | 3 | 4 | 8 | 20 | 21 | 53 | 64 | 86 | 89 | 162))
        })
    }

    fn slot_of(&self, unit: u64, spell: u32) -> Option<u8> {
        let at = self.aura_ids(unit)?.iter().position(|id| *id == spell)?;
        u8::try_from(at).ok()
    }

    fn holds(&self, unit: u64, slot: u8, spell: u32) -> bool {
        self.aura_ids(unit)
            .is_some_and(|ids| ids.get(usize::from(slot)) == Some(&spell))
    }
}

/// The reaction bit of a unit that is no one's of ours (`combatlog/Entry.cpp:195-212`): friendly
/// from rank 4, hostile to rank 1, and neutral between or for a unit not in view.
fn reaction_flag(rank: Option<u8>) -> u32 {
    match rank {
        Some(rank) if rank >= 4 => log::REACTION_FRIENDLY,
        Some(rank) if rank <= 1 => log::REACTION_HOSTILE,
        _ => log::REACTION_NEUTRAL,
    }
}

/// A power amount on its display scale (`DisplayAmount`, the reference's `0x6e7130` divisor).
fn shown(amount: i64, power: u32) -> i64 {
    amount / i64::from(benilla_protocol::messages::power_display_scale(power))
}

/// What a damage message with no damage logs as (`SpellDamage`): the absorb, else the block, else
/// the resist, each with its amount; nothing when all three are 0.
fn spell_miss(absorbed: i64, blocked: i64, resisted: i64) -> Option<(&'static str, i64)> {
    if absorbed != 0 {
        Some(("ABSORB", absorbed))
    } else if blocked != 0 {
        Some(("BLOCK", blocked))
    } else if resisted != 0 {
        Some(("RESIST", resisted))
    } else {
        None
    }
}

/// The miss suffix (`SetMissInfo`, as `Push` hands it out): the miss type and the off-hand flag,
/// then the amount of a resist, a block or an absorb, 0 where the message has none; nothing more
/// after any other miss.
fn miss_suffix(kind: &'static str, off_hand: bool, amount: i64) -> Vec<V> {
    let mut values = vec![V::Str(kind.into()), flag(off_hand)];
    if matches!(kind, "RESIST" | "BLOCK" | "ABSORB") {
        values.push(V::Int(amount));
    }
    values
}

/// One hit's figures, as the damage suffix reads them.
struct Hit {
    amount: u32,
    /// The school mask.
    school: u32,
    resisted: i64,
    blocked: i64,
    absorbed: i64,
    crit: bool,
    glancing: bool,
    crushing: bool,
    off_hand: bool,
}

impl Hit {
    /// A spell's or the environment's hit: no glance, crush or off hand.
    fn spell(amount: u32, school: u32, details: [i64; 3], crit: bool) -> Self {
        Self {
            amount,
            school,
            resisted: details[0],
            blocked: details[1],
            absorbed: details[2],
            crit,
            glancing: false,
            crushing: false,
            off_hand: false,
        }
    }
}

/// A power field as ClassicAPI's combat log writes it: the 1.12 slot's `Enum.PowerType`, happiness
/// (slot 4) as 27 (`combatlog/Entry.cpp`, `Unit::Power::TypeOfSlot`).
fn power_type(slot: impl Into<i64>) -> V {
    V::Int(benilla_ui::script::pfui_host::units::power_type_of_slot(
        slot,
    ))
}

fn int(n: impl Into<i64>) -> V {
    V::Int(n.into())
}

/// `1` or nil, as a flag reads in the log.
fn flag(on: bool) -> V {
    if on {
        V::Int(1)
    } else {
        V::Nil
    }
}

/// `nil` for 0, as a damage suffix's resisted, blocked and absorbed read.
fn nonzero(n: i64) -> V {
    if n == 0 {
        V::Nil
    } else {
        V::Int(n)
    }
}

/// What a swing's message logs.
#[derive(Debug, PartialEq)]
enum Swing {
    Damage,
    /// The miss type and the amount an absorb, a resist or a block carries.
    Missed(&'static str, Option<i64>),
}

/// `AttackerState` (`combatlog/Packets.cpp`): a hit or a block with damage is the damage line;
/// else the hit info's miss, absorb or resist, then the victim state; anything else logs nothing,
/// as does an on-next-swing ability the victim avoided (`ShouldShowFeedback`).
fn swing(a: &benilla_protocol::messages::AttackerState, victim_in_view: bool) -> Option<Swing> {
    const MISS: u32 = 0x10;
    const ABSORB: u32 = 0x20;
    const RESIST: u32 = 0x40;
    const NORMAL: u32 = 1;
    const BLOCKS: u32 = 5;
    let mut state = a.victim_state;
    // `ReadAttackerState` (`0x625e20`): no damage and a blocked amount on a known victim is a
    // block.
    if victim_in_view && a.damage == 0 && a.blocked != 0 {
        state = BLOCKS;
    }
    if a.melee_spell_id != 0 && state != NORMAL {
        return None;
    }
    if matches!(state, NORMAL | BLOCKS) && a.damage != 0 {
        return Some(Swing::Damage);
    }
    if a.hit_info & MISS != 0 {
        return Some(Swing::Missed("MISS", None));
    }
    if a.hit_info & ABSORB != 0 {
        return Some(Swing::Missed("ABSORB", Some(i64::from(a.absorb))));
    }
    if a.hit_info & RESIST != 0 {
        return Some(Swing::Missed("RESIST", Some(i64::from(a.resist))));
    }
    Some(match state {
        2 => Swing::Missed("DODGE", None),
        3 => Swing::Missed("PARRY", None),
        BLOCKS => Swing::Missed("BLOCK", Some(i64::from(a.blocked))),
        6 => Swing::Missed("EVADE", None),
        7 => Swing::Missed("IMMUNE", None),
        8 => Swing::Missed("DEFLECT", None),
        _ => return None,
    })
}

/// `kMissNames` (`combatlog/Entry.cpp`); a code past the table reads as its first.
const MISS_TYPES: [&str; 12] = [
    "NONE", "MISS", "RESIST", "DODGE", "PARRY", "BLOCK", "EVADE", "IMMUNE", "IMMUNE", "DEFLECT",
    "ABSORB", "REFLECT",
];

struct Emit<'a, 'w, 's> {
    lua: &'a benilla_ui::mlua::Lua,
    d: &'a Describe<'w, 's>,
    focus: Option<u64>,
    predicted: RefCell<Predictions>,
    /// The units that died this frame and have no line for it yet ([`Self::claim_death`]).
    held: RefCell<Vec<u64>>,
}

impl Emit<'_, '_, '_> {
    fn push(
        &self,
        subevent: &'static str,
        source: u64,
        dest: u64,
        spell: Option<u32>,
        values: Vec<V>,
    ) {
        let health = self.d.health(dest).map(|(hp, _)| hp);
        self.record(subevent, source, dest, spell, values, health);
    }

    fn record(
        &self,
        subevent: &'static str,
        source: u64,
        dest: u64,
        spell: Option<u32>,
        values: Vec<V>,
        dest_health: Option<u32>,
    ) {
        log::record(
            self.lua,
            Event {
                subevent,
                source: self.d.unit(source, self.focus),
                dest: self.d.unit(dest, self.focus),
                spell: spell.map(|id| (id, self.d.spell_name(id))),
                values,
                // The unit may be gone from view since its packet.
                dest_health: dest_health
                    .map(|hp| (hp, self.d.health(dest).map_or(0, |(_, max)| max))),
            },
        );
    }

    /// One call of the engine's spell-miss writer (`0x62bab0`), as `SpellMiss_h` logs it
    /// (`combatlog/Miss.cpp`): nothing for no miss or a hidden spell; a damage shield's miss when
    /// the caller flags it, else the spell's or the ranged weapon's.
    fn miss_line(&self, source: u64, dest: u64, spell_id: u32, code: u8, shield: bool) {
        if code == 0 || self.d.hidden(spell_id) {
            return;
        }
        let kind = MISS_TYPES
            .get(usize::from(code))
            .copied()
            .unwrap_or(MISS_TYPES[0]);
        let subevent = if shield {
            "DAMAGE_SHIELD_MISSED"
        } else if self.d.ranged(spell_id) {
            "RANGE_MISSED"
        } else {
            "SPELL_MISSED"
        };
        let mut values = self.d.spell(spell_id).to_vec();
        values.extend(miss_suffix(kind, false, 0));
        self.push(subevent, source, dest, Some(spell_id), values);
    }

    /// A damage event (`SendDamage`): `prefix`, then the damage suffix, its overkill and the
    /// target's health before the hit from the health the packet found (`at.health`).
    fn damage(
        &self,
        subevent: &'static str,
        source: u64,
        dest: u64,
        spell: Option<u32>,
        prefix: Vec<V>,
        hit: Hit,
        at: &Arrival,
    ) {
        let (over, before) = overkill(
            &mut self.predicted.borrow_mut(),
            dest,
            at.health,
            at.at,
            hit.amount,
        );
        let mut values = prefix;
        values.extend([
            int(hit.amount),
            V::Int(over),
            int(hit.school),
            nonzero(hit.resisted),
            nonzero(hit.blocked),
            nonzero(hit.absorbed),
            flag(hit.crit),
            flag(hit.glancing),
            flag(hit.crushing),
            flag(hit.off_hand),
        ]);
        self.record(subevent, source, dest, spell, values, before);
        self.claim_death(dest, at);
    }

    /// `Deaths.cpp`'s `Observe`: the server kills before it sends the message of what killed, so a
    /// death waits for that line, the first damage or instakill whose packet found the unit at no
    /// health, and goes right behind it.
    fn claim_death(&self, unit: u64, at: &Arrival) {
        if !matches!(at.health, Some((0, _))) {
            return;
        }
        let claimed = {
            let mut held = self.held.borrow_mut();
            let at = held.iter().position(|died| *died == unit);
            at.map(|at| held.remove(at))
        };
        if claimed.is_some() {
            self.death(unit);
        }
    }

    /// `UNIT_DIED`, or `UNIT_DESTROYED` for a unit its creating spell summoned, as 1.12 words the
    /// death.
    fn death(&self, unit: u64) {
        let summoned = self.d.objects.object(unit).is_some_and(|fields| {
            crate::ui_chat::combat::watch::is_summoned(fields, self.d.spells.as_deref())
        });
        let subevent = if summoned {
            "UNIT_DESTROYED"
        } else {
            "UNIT_DIED"
        };
        self.push(subevent, 0, unit, None, Vec::new());
    }

    /// `SpellDamage`: a spell's damage, or with none the absorb, block or resist that ate it; a
    /// hidden spell logs nothing.
    fn spell_damage(
        &self,
        source: u64,
        dest: u64,
        spell: u32,
        hit: Hit,
        periodic: bool,
        at: &Arrival,
    ) {
        let d = self.d;
        if d.hidden(spell) {
            return;
        }
        let ranged = d.ranged(spell);
        if hit.amount != 0 {
            let subevent = if periodic {
                "SPELL_PERIODIC_DAMAGE"
            } else if ranged {
                "RANGE_DAMAGE"
            } else {
                "SPELL_DAMAGE"
            };
            let prefix = d.spell(spell).to_vec();
            self.damage(subevent, source, dest, Some(spell), prefix, hit, at);
            return;
        }
        let Some((kind, amount)) = spell_miss(hit.absorbed, hit.blocked, hit.resisted) else {
            return;
        };
        let subevent = if periodic {
            "SPELL_PERIODIC_MISSED"
        } else if ranged {
            "RANGE_MISSED"
        } else {
            "SPELL_MISSED"
        };
        let mut values = d.spell(spell).to_vec();
        values.extend(miss_suffix(kind, false, amount));
        self.push(subevent, source, dest, Some(spell), values);
    }

    /// `Heal`: a heal with its overhealing; none for no amount or a hidden spell.
    fn heal(
        &self,
        source: u64,
        dest: u64,
        spell: u32,
        amount: u32,
        crit: bool,
        periodic: bool,
        at: &Arrival,
    ) {
        if amount == 0 || self.d.hidden(spell) {
            return;
        }
        let over = overhealing(
            &mut self.predicted.borrow_mut(),
            dest,
            at.health,
            at.at,
            amount,
        );
        let mut values = self.d.spell(spell).to_vec();
        values.extend([int(amount), V::Int(over), int(0), flag(crit)]);
        let subevent = if periodic {
            "SPELL_PERIODIC_HEAL"
        } else {
            "SPELL_HEAL"
        };
        self.push(subevent, source, dest, Some(spell), values);
    }

    /// `PowerDrain` (`combatlog/Entry.cpp`) as its two messages call it: a leech when the caster
    /// gains a whole point of the drain, on the power's display scale, the gain nil for none;
    /// nothing for no amount or a hidden spell.
    fn drain(
        &self,
        source: u64,
        dest: u64,
        spell: u32,
        power: u32,
        amount: u32,
        multiplier: f32,
        periodic: bool,
    ) {
        if amount == 0 || self.d.hidden(spell) {
            return;
        }
        let gain = (amount as f32 * multiplier) as i64;
        let mut values = self.d.spell(spell).to_vec();
        values.extend([
            V::Int(shown(i64::from(amount), power)),
            power_type(power),
            nonzero(shown(gain, power)),
            V::Nil,
        ]);
        let subevent = match (periodic, gain != 0) {
            (true, true) => "SPELL_PERIODIC_LEECH",
            (true, false) => "SPELL_PERIODIC_DRAIN",
            (false, true) => "SPELL_LEECH",
            (false, false) => "SPELL_DRAIN",
        };
        self.push(subevent, source, dest, Some(spell), values);
    }

    /// `Energize`: a power gain on its display scale; none for no amount or a hidden spell.
    fn energize(
        &self,
        source: u64,
        dest: u64,
        spell: u32,
        power: u32,
        amount: u32,
        periodic: bool,
    ) {
        if amount == 0 || self.d.hidden(spell) {
            return;
        }
        let mut values = self.d.spell(spell).to_vec();
        values.extend([
            V::Int(shown(i64::from(amount), power)),
            power_type(power),
            V::Nil,
        ]);
        let subevent = if periodic {
            "SPELL_PERIODIC_ENERGIZE"
        } else {
            "SPELL_ENERGIZE"
        };
        self.push(subevent, source, dest, Some(spell), values);
    }
}

/// What a packet found as it arrived: its target's health and maximum, and when.
struct Arrival {
    health: Option<(u32, u32)>,
    at: Instant,
}

fn feed(
    script: Option<NonSend<UiScript>>,
    mut events: ResMut<Events>,
    d: Describe,
    mut missile_misses: MessageReader<crate::entities::MissileMiss>,
    guids: Query<&crate::net::Guid>,
    mut seen: Local<crate::ui_script::VmMemo<Seen>>,
    mut auras: Local<Auras>,
) {
    let auras = &mut *auras;
    let Some(script) = script else {
        events.0.clear();
        *auras = Auras::default();
        missile_misses.clear();
        return;
    };
    let seen = seen.get(&script);
    let lua = script.lua();
    let focus = benilla_ui::script::pfui_host::units::custom_guid(lua, "focus").flatten();
    let e = Emit {
        lua,
        d: &d,
        focus,
        predicted: RefCell::new(std::mem::take(&mut seen.predicted)),
        held: RefCell::new(died(&d, seen)),
    };
    let me = d.me();
    // `OnWorldTick`: another map's units are gone with their auras, and no handler said so.
    let map = d.map.as_ref().map(|map| map.0);
    if auras.map.is_some() && auras.map != map {
        auras.sources = Sources::default();
    }
    auras.map = map;
    auras.sources.leaving(events.0.iter().filter_map(|item| {
        let Item::Aura {
            unit,
            change: Change::Removed { slot, spell, .. },
            ..
        } = item
        else {
            return None;
        };
        Some((*unit, *spell, *slot))
    }));
    for item in events.0.drain(..) {
        let Arrived {
            event,
            health,
            harmful,
            at,
        } = match item {
            Item::Packet(arrived) => *arrived,
            Item::Aura { unit, change, at } => {
                aura_change(&e, &d, auras, unit, change, at);
                continue;
            }
            Item::Health { unit, old, new, at } => {
                health_changed(&mut e.predicted.borrow_mut(), unit, old, new, at);
                continue;
            }
            // `aura/Data.cpp`: a duration for a slot that held its aura already, and had a
            // duration before, is the server setting the aura's time again.
            Item::ChannelPushback {
                spell,
                remaining,
                at,
            } => {
                auras.sources.restamp_channel(
                    me,
                    spell,
                    Duration::from_millis(u64::from(remaining)),
                    at,
                );
                continue;
            }
            Item::Duration { slot, spell, ms } => {
                if usize::from(slot) < SLOTS {
                    let span = u32::try_from(ms).unwrap_or(0);
                    let previous = auras.player_durations.insert(slot, span).unwrap_or(0);
                    if spell != 0 && previous != 0 && span != 0 {
                        auras.sources.refreshed(me, spell, Some(slot));
                    }
                }
                continue;
            }
        };
        let at = Arrival { health, at };
        // `Aura::JudgementRefresh`: a swing that dealt damage sets the attacker's judgements on
        // its victim back to their full time, and the swing's packet is all that says so.
        if let SessionEvent::AttackerState(a) = &event {
            if a.damage != 0 {
                auras
                    .sources
                    .judgements(a.victim, a.attacker, false, at.at, &d);
            }
        }
        match event {
            // Who `AttackerState` logs for: a known attacker, or a player-controlled victim.
            SessionEvent::AttackerState(a)
                if d.in_view(a.attacker) || d.player_controlled(a.victim) =>
            {
                const CRIT: u32 = 0x80;
                const LEFT: u32 = 0x4;
                const GLANCING: u32 = 0x4000;
                const CRUSHING: u32 = 0x8000;
                let off_hand = a.hit_info & LEFT != 0;
                match swing(&a, d.in_view(a.victim)) {
                    Some(Swing::Missed(kind, amount)) => {
                        let values = miss_suffix(kind, off_hand, amount.unwrap_or(0));
                        e.push("SWING_MISSED", a.attacker, a.victim, None, values);
                    }
                    Some(Swing::Damage) => {
                        let hit = Hit {
                            amount: a.damage,
                            school: 1 << a.school.min(6),
                            resisted: i64::from(a.resist.max(0)),
                            blocked: i64::from(a.blocked),
                            absorbed: i64::from(a.absorb),
                            crit: a.hit_info & CRIT != 0,
                            glancing: a.hit_info & GLANCING != 0,
                            crushing: a.hit_info & CRUSHING != 0,
                            off_hand,
                        };
                        e.damage(
                            "SWING_DAMAGE",
                            a.attacker,
                            a.victim,
                            None,
                            Vec::new(),
                            hit,
                            &at,
                        );
                    }
                    None => {}
                }
            }
            SessionEvent::SpellDamageLog(s) => {
                // `SPELLNONMELEEDAMAGELOG`'s hit flags (`0x5e85e0`).
                const CRITICAL: u32 = 0x2;
                const SPLIT: u32 = 0x8;
                let hit = Hit::spell(
                    s.damage,
                    1 << u32::from(s.school).min(6),
                    [
                        i64::from(s.resist.max(0)),
                        i64::from(s.blocked),
                        i64::from(s.absorb),
                    ],
                    s.hit_info & CRITICAL != 0,
                );
                if s.hit_info & SPLIT != 0 {
                    // `UnitCombatLogSplitDamage`: the share a link such as Soul Link moved.
                    if !d.hidden(s.spell_id) {
                        let prefix = d.spell(s.spell_id).to_vec();
                        e.damage(
                            "DAMAGE_SPLIT",
                            s.attacker,
                            s.target,
                            Some(s.spell_id),
                            prefix,
                            hit,
                            &at,
                        );
                    }
                } else {
                    e.spell_damage(s.attacker, s.target, s.spell_id, hit, s.periodic, &at);
                }
            }
            // `PeriodicAuraLog`: nothing for a spell with no record or a target out of view.
            SessionEvent::PeriodicAuraLog(p)
                if d.def(p.spell_id).is_some() && d.in_view(p.target) =>
            {
                for tick in p.ticks {
                    match tick {
                        PeriodicTick::Damage {
                            amount,
                            school,
                            absorb,
                            resist,
                        } => {
                            let hit = Hit::spell(
                                amount,
                                1 << school.min(6),
                                [i64::from(resist.max(0)), 0, i64::from(absorb)],
                                false,
                            );
                            e.spell_damage(p.caster, p.target, p.spell_id, hit, true, &at);
                        }
                        PeriodicTick::Heal { amount } => {
                            e.heal(p.caster, p.target, p.spell_id, amount, false, true, &at);
                        }
                        PeriodicTick::Energize { power, amount } => {
                            e.energize(p.caster, p.target, p.spell_id, power, amount, true);
                        }
                        PeriodicTick::ManaLeech {
                            power,
                            amount,
                            multiplier,
                        } => e.drain(
                            p.caster, p.target, p.spell_id, power, amount, multiplier, true,
                        ),
                    }
                }
            }
            SessionEvent::SpellHealLog(h) => {
                e.heal(
                    h.healer, h.target, h.spell_id, h.amount, h.critical, false, &at,
                );
            }
            SessionEvent::SpellEnergizeLog(s) => {
                e.energize(s.caster, s.target, s.spell_id, s.power, s.amount, false);
            }
            SessionEvent::DamageShield(s) => {
                let school = 1 << s.school.min(6);
                // The shield's owner is the one struck, and its damage goes back to the striker.
                let shield = d
                    .shield_spell(s.victim, s.school)
                    .filter(|id| !d.hidden(*id));
                let prefix = match shield {
                    Some(id) => {
                        let [id, name, _] = d.spell(id);
                        vec![id, name, int(school)]
                    }
                    None => vec![int(0), V::Nil, int(school)],
                };
                e.damage(
                    "DAMAGE_SHIELD",
                    s.victim,
                    s.attacker,
                    shield,
                    prefix,
                    Hit::spell(s.damage, school, [0, 0, 0], false),
                    &at,
                );
            }
            // `EnvironmentalDamage`: nothing for a victim out of view or an empty message.
            SessionEvent::EnvironmentalDamageLog(s)
                if d.in_view(s.victim) && (s.damage != 0 || s.absorb != 0 || s.resist != 0) =>
            {
                // `kEnvironmentalNames` and `s_environmentalDamageSchools`: physical three
                // times, fire, nature, fire.
                const TYPES: [(&str, u32); 6] = [
                    ("Fatigue", 0),
                    ("Drowning", 0),
                    ("Falling", 0),
                    ("Lava", 2),
                    ("Slime", 3),
                    ("Fire", 2),
                ];
                let (kind, school) = TYPES
                    .get(usize::from(s.damage_type))
                    .copied()
                    .unwrap_or(TYPES[0]);
                e.damage(
                    "ENVIRONMENTAL_DAMAGE",
                    0,
                    s.victim,
                    None,
                    vec![V::Str(kind.into())],
                    Hit::spell(
                        s.damage,
                        1 << school,
                        [i64::from(s.resist.max(0)), 0, i64::from(s.absorb)],
                        false,
                    ),
                    &at,
                );
            }
            // `SMSG_SPELLLOGMISS` (`0x5e7e00`): its caller hands the miss writer the damage-shield
            // flag as 1 (`0x5e7f31`), so every line off this packet is a damage shield's; an
            // extended packet writes nothing (`0x5e7ec1`).
            SessionEvent::SpellLogMiss(m) if !m.extended => {
                for (target, reason) in m.misses {
                    e.miss_line(m.caster, target, m.spell_id, reason, true);
                }
            }
            // `ProcResist`: a resisted proc is a spell miss.
            SessionEvent::ProcResist(o) if !d.hidden(o.spell_id) => {
                let mut values = d.spell(o.spell_id).to_vec();
                values.extend(miss_suffix("RESIST", false, 0));
                e.push("SPELL_MISSED", o.caster, o.target, Some(o.spell_id), values);
            }
            // `SpellOrDamageImmune`: a target immune to a damage shield's damage, or with the
            // debug byte set to a periodic tick's; the server sends the byte as 0.
            SessionEvent::SpellOrDamageImmune(o) if !d.hidden(o.spell_id) => {
                let subevent = if o.log_format != 0 {
                    "SPELL_PERIODIC_MISSED"
                } else {
                    "DAMAGE_SHIELD_MISSED"
                };
                let mut values = d.spell(o.spell_id).to_vec();
                values.extend(miss_suffix("IMMUNE", false, 0));
                e.push(subevent, o.caster, o.target, Some(o.spell_id), values);
            }
            SessionEvent::PartyKillLog(k) => {
                e.push("PARTY_KILL", k.killer, k.victim, None, Vec::new());
            }
            SessionEvent::SpellInstaKillLog(k) if !d.hidden(k.spell_id) => {
                // `InstakillLog`: the packet names no caster; the cast before it does.
                e.push(
                    "SPELL_INSTAKILL",
                    auras.recent.caster_of(k.spell_id, k.victim, at.at),
                    k.victim,
                    Some(k.spell_id),
                    d.spell(k.spell_id).to_vec(),
                );
                e.claim_death(k.victim, &at);
            }
            // `SendDispel` (`combatlog/Auras.cpp`): 1.12's dispel messages name no dispelling
            // spell; it is the caster's newest cast at the target with a dispel effect (38, or
            // 108 for a mechanic), and none for a dispel that came from an aura.
            SessionEvent::SpellDispelLog(s) => {
                let by = dispelled_by(&d, &auras.recent, s.caster, s.victim, at.at);
                for removed in s.spell_ids.into_iter().filter(|id| !d.hidden(*id)) {
                    let mut values = dispel_prefix(&d, by);
                    values.extend(d.spell(removed));
                    // `Harmful`: the slot the dispelled aura held as the message came.
                    let harmful = harmful.contains(&removed);
                    values.push(V::Str(if harmful { "DEBUFF" } else { "BUFF" }.into()));
                    e.push("SPELL_DISPEL", s.caster, s.victim, by, values);
                }
            }
            SessionEvent::DispelFailed(s) => {
                let by = dispelled_by(&d, &auras.recent, s.caster, s.victim, at.at);
                for kept in s.spell_ids.into_iter().filter(|id| !d.hidden(*id)) {
                    let mut values = dispel_prefix(&d, by);
                    values.extend(d.spell(kept));
                    e.push("SPELL_DISPEL_FAILED", s.caster, s.victim, by, values);
                }
            }
            SessionEvent::SpellLogExecute(x) => {
                for (effect, logs) in x.effects {
                    for entry in logs {
                        execute(&e, &d, x.caster, x.spell_id, effect, entry);
                    }
                }
            }
            // `SpellStart`: a cast with a cast time, by a caster in view.
            SessionEvent::SpellStart {
                caster,
                spell_id,
                cast_flags,
                cast_time_ms,
                ..
            } if cast_logged(&d, cast_flags, spell_id) && cast_time_ms > 0 && d.in_view(caster) => {
                e.push(
                    "SPELL_CAST_START",
                    caster,
                    0,
                    Some(spell_id),
                    d.spell(spell_id).to_vec(),
                );
            }
            SessionEvent::SpellGo {
                caster,
                spell_id,
                cast_flags,
                target,
                hits,
                misses,
                item_caster,
                unit_caster,
                ..
            } => {
                // `RecentCasts::Record`: every cast's hit list, for the messages after it.
                auras.recent.record(caster, spell_id, &hits, at.at);
                if caster != 0 && spell_id != 0 {
                    let landed = &hits[..hits.len().min(16)];
                    spell_go_auras(&d, lua, &mut auras.sources, caster, spell_id, landed, at.at);
                }
                // `SpellGo` (`combatlog/Casts.cpp`): every finished cast, at its target, but an
                // opened lock's.
                if cast_logged(&d, cast_flags, spell_id)
                    && d.def(spell_id)
                        .is_some_and(|def| !def.effects.contains(&33))
                {
                    e.push(
                        "SPELL_CAST_SUCCESS",
                        caster,
                        target.unwrap_or(0),
                        Some(spell_id),
                        d.spell(spell_id).to_vec(),
                    );
                }
                // The packet's miss list (`0x6e7d65`), for a spell with a record and no Speed: a
                // travelling spell's misses wait for its missile. The caster is the packet's
                // first guid when the client holds it as a unit or a game object, else the
                // second; a reflect with an outcome adds that outcome's line on the second.
                if d.def(spell_id).is_some_and(|def| def.speed == 0.0) {
                    let first = item_caster.unwrap_or(caster);
                    let from = if d.holds_unit_or_object(first) {
                        first
                    } else {
                        unit_caster
                    };
                    for miss in misses {
                        e.miss_line(from, miss.target, spell_id, miss.info, false);
                        if miss.info == 11 && miss.reflect_result != 0 {
                            e.miss_line(from, unit_caster, spell_id, miss.reflect_result, false);
                        }
                    }
                }
            }
            SessionEvent::CastResult {
                spell_id,
                success: false,
                reason,
                ..
            } => {
                let mut values = d.spell(spell_id).to_vec();
                values.push(V::Str(cast_failed_text(&script, reason)));
                e.push("SPELL_CAST_FAILED", me, 0, Some(spell_id), values);
            }
            SessionEvent::Disconnected { .. } | SessionEvent::LoggedOut => {
                log::clear(lua);
                seen.alive.clear();
                e.held.borrow_mut().clear();
                auras.sources = Sources::default();
                auras.recent = RecentCasts::default();
                auras.player_durations.clear();
                e.predicted.borrow_mut().clear();
            }
            _ => {}
        }
    }
    // A travelling spell's missed arrival (`0x61dd50`): the same writer, from the missile's
    // caster to its target; a caster gone mid-flight is the line's unresolved end.
    for miss in missile_misses.read() {
        let Ok(&crate::net::Guid(target)) = guids.get(miss.anchor) else {
            continue;
        };
        let caster = guids.get(miss.caster).map_or(0, |guid| guid.0);
        e.miss_line(caster, target, miss.spell_id, miss.code, false);
    }
    let now = Instant::now();
    // `ReleaseAll`: the deaths no line claimed.
    for unit in e.held.take() {
        e.death(unit);
    }
    // The tick compressions run first, so the sweep and the publish below see a drained end.
    auras.sources.compress(now, d.dark_harvest().as_slice(), &d);
    if auras
        .swept
        .is_none_or(|at| now.duration_since(at) >= SWEEP_EVERY)
    {
        auras.swept = Some(now);
        auras.sources.sweep(now, |unit| d.aura_ids(unit));
    }
    // `FlushRefreshes`: a refresh is reported when the unit still holds the aura, in the slot
    // that was named if that still holds the spell, else wherever it is now.
    for (unit, spell, slot) in auras.sources.take_refreshed() {
        let Some(ids) = d.aura_ids(unit) else {
            continue;
        };
        let Some(slot) = slot
            .filter(|slot| ids[usize::from(*slot)] == spell)
            .or_else(|| {
                ids.iter()
                    .position(|id| *id == spell)
                    .map(|slot| slot as u8)
            })
        else {
            continue;
        };
        if d.logs_aura(spell) {
            let mut values = d.spell(spell).to_vec();
            values.push(V::Str(if slot < 32 { "BUFF" } else { "DEBUFF" }.into()));
            let caster = auras.sources.caster(unit, spell, slot);
            e.push("SPELL_AURA_REFRESH", caster, unit, Some(spell), values);
        }
    }
    carnage(lua, &d, auras, &mut seen.send, now);
    publish(lua, &d, &auras.sources, &mut seen.published, now);
    let mut predicted = e.predicted.into_inner();
    predicted.retain(|_, p| !p.stale(now));
    seen.predicted = predicted;
}

/// Turtle's Carnage (`turtle/Carnage.cpp`): a Ferocious Bite may refresh the druid's Rip and Rake
/// on the unit its points were on and give one point back; nothing says so but the point. A Bite
/// send arms the watch with that unit and the points before the spend; the first change of the
/// points inside the window that leaves some is the refund, and both auras go back to their own
/// applied time. A change to none is the spend, and the watch stays for the refund. The layer runs
/// on Turtle's data alone, which `Turtle::Detected()` gates in the DLL.
fn carnage(lua: &benilla_pfui::Lua, d: &Describe, auras: &mut Auras, seen: &mut u64, now: Instant) {
    const DRUID: u32 = 7;
    const RIP: Selector = Selector {
        family: DRUID,
        mask: 0x80_0000,
        icon: 108,
    };
    const RAKE: Selector = Selector {
        family: DRUID,
        mask: 0x1000,
        icon: 494,
    };
    const SCHOOL_DAMAGE: u32 = 2;
    let bite = |spell: u32| {
        d.def(spell).is_some_and(|def| {
            def.spell_family == DRUID
                && def.spell_family_flags & RIP.mask != 0
                && def.effects.contains(&SCHOOL_DAMAGE)
        })
    };
    for send in pfui_host::casts::sends_after(lua, *seen) {
        *seen = send.serial;
        if bite(send.spell_id) {
            auras.carnage = Some(Carnage {
                target: send.combo_target,
                points: send.combo_points,
                until: now + CARNAGE_WINDOW,
            });
        }
    }
    let Some(armed) = auras.carnage.as_mut() else {
        return;
    };
    if now >= armed.until {
        auras.carnage = None;
        return;
    }
    let Some(points) = d
        .objects
        .object(d.me())
        .and_then(|o| o.player_combo_points())
    else {
        return;
    };
    if points == armed.points {
        return;
    }
    armed.points = points;
    if points > 0 {
        let (unit, me) = (armed.target, d.me());
        auras.sources.refresh_family(unit, RIP, me, now, d);
        auras.sources.refresh_family(unit, RAKE, me, now, d);
        auras.carnage = None;
    }
}

/// `CastDurationMs` (`aura/Source.cpp`): the facts with the player's finisher timed by the combo
/// points its send carried ([`Describe::combo_duration`]).
struct CastFacts<'a, 'w, 's> {
    d: &'a Describe<'w, 's>,
    spell: u32,
    combo: Option<Duration>,
}

impl sources::Facts for CastFacts<'_, '_, '_> {
    fn applies_aura(&self, spell: u32) -> bool {
        self.d.applies_aura(spell)
    }

    fn duration(&self, spell: u32, caster: u64) -> Option<Duration> {
        match self.combo {
            Some(span) if spell == self.spell && caster == self.d.me() => Some(span),
            _ => self.d.duration(spell, caster),
        }
    }

    fn judgement(&self, spell: u32) -> bool {
        self.d.judgement(spell)
    }

    fn fits(&self, spell: u32, to: Selector) -> bool {
        self.d.fits(spell, to)
    }

    fn drains(&self, spell: u32) -> bool {
        self.d.drains(spell)
    }

    fn one_holder(&self, spell: u32) -> bool {
        self.d.one_holder(spell)
    }

    fn slot_of(&self, unit: u64, spell: u32) -> Option<u8> {
        self.d.slot_of(unit, spell)
    }

    fn holds(&self, unit: u64, slot: u8, spell: u32) -> bool {
        self.d.holds(unit, slot, spell)
    }
}

/// `UnitAura`'s caster and timing (`aura/Data.cpp`'s `ResolveTiming` over `Aura::Source::Get`):
/// each unit in view gets, slot by slot, the instance its slot holds, with the instance's time in
/// `GetTime` seconds. An expiry that passed reads as no time, as `ExpirationElapsed` makes it.
fn publish(
    lua: &benilla_pfui::Lua,
    d: &Describe,
    sources: &Sources,
    published: &mut HashMap<u64, HashMap<u8, Published>>,
    now: Instant,
) {
    let vm_now = pfui_host::now(lua);
    let mut units = sources.units();
    units.extend(published.keys().copied());
    for unit in units {
        let old = published.remove(&unit).unwrap_or_default();
        let mut fresh = HashMap::new();
        if let Some(ids) = d.aura_ids(unit) {
            for (slot, &spell) in ids.iter().enumerate() {
                let slot = slot as u8;
                let Some((caster, duration, expires)) = sources.get(unit, spell, slot) else {
                    continue;
                };
                let ran_out = expires.is_some_and(|end| now >= end);
                let kept = old.get(&slot).filter(|p| {
                    p.source.spell == spell
                        && p.caster == caster
                        && p.expires == expires
                        && p.ran_out == ran_out
                });
                let published = kept.copied().unwrap_or_else(|| {
                    let timed = duration.zip(expires).filter(|_| !ran_out);
                    let (duration, expires_at) = timed.map_or((0.0, 0.0), |(span, end)| {
                        let left = end.saturating_duration_since(now).as_secs_f64();
                        (span.as_secs_f64(), vm_now + left)
                    });
                    Published {
                        caster,
                        expires,
                        ran_out,
                        source: aura_getters::Source {
                            spell,
                            caster,
                            duration,
                            expires: expires_at,
                        },
                    }
                });
                fresh.insert(slot, published);
            }
        }
        if fresh != old {
            aura_getters::set_sources(
                lua,
                unit,
                fresh.iter().map(|(slot, p)| (*slot, p.source)).collect(),
            );
        }
        if !fresh.is_empty() {
            published.insert(unit, fresh);
        }
    }
}

/// The cast that dispelled, a dispel entry's own spell: `None` when none was seen or it is hidden.
fn dispelled_by(
    d: &Describe,
    recent: &RecentCasts,
    caster: u64,
    target: u64,
    now: Instant,
) -> Option<u32> {
    recent
        .by_effect(caster, target, now, |spell| {
            d.def(spell)
                .is_some_and(|def| def.effects.contains(&38) || def.effects.contains(&108))
        })
        .filter(|spell| !d.hidden(*spell))
}

/// A dispel entry's spell prefix, spell 0 with no name and no school when the message names none.
fn dispel_prefix(d: &Describe, by: Option<u32>) -> Vec<V> {
    by.map_or_else(
        || vec![int(0), V::Nil, int(0)],
        |spell| d.spell(spell).to_vec(),
    )
}

/// The test both cast lines share (`combatlog/Casts.cpp`): the cast is not flagged hidden from
/// the combat log (`CAST_FLAG_HIDDEN_COMBATLOG`) and its spell is [`Describe::logged`].
fn cast_logged(d: &Describe, cast_flags: u16, spell_id: u32) -> bool {
    cast_flags & 0x1 == 0 && d.logged(spell_id)
}

/// The error text a failed cast of ours showed: the `SPELL_FAILED_*` string of the reason code.
fn cast_failed_text(script: &UiScript, reason: Option<u8>) -> String {
    reason
        .and_then(|r| crate::ui_action::CAST_FAIL_KEYS.get(usize::from(r)))
        .and_then(|key| script.lua().globals().get::<String>(*key).ok())
        .unwrap_or_default()
}

/// `SPELL_EFFECT_*` ids whose execute log names the event (`combatlog/Execute.cpp`): the
/// resurrections, and the summons, of a unit or an object by the summoned guid.
const RESURRECT: [u32; 2] = [18, 113];
const SUMMON: [u32; 18] = [
    28, 41, 42, 50, 56, 73, 74, 76, 87, 88, 89, 90, 97, 104, 105, 106, 107, 112,
];

/// `SpellLogExecute` (`combatlog/Execute.cpp`): one target of one of the cast's effects, nothing
/// for a hidden spell.
fn execute(e: &Emit, d: &Describe, caster: u64, spell: u32, effect: u32, entry: ExecuteLog) {
    /// `ATTR_EX3_TREAT_AS_PERIODIC`: a drain that logs as a periodic one.
    const TREAT_AS_PERIODIC: u32 = 0x0200_0000;
    if d.hidden(spell) {
        return;
    }
    let prefix = d.spell(spell).to_vec();
    match entry {
        ExecuteLog::PowerDrain {
            target,
            amount,
            power,
            multiplier,
        } => {
            let periodic = d
                .def(spell)
                .is_some_and(|def| def.attributes_ex3 & TREAT_AS_PERIODIC != 0);
            e.drain(caster, target, spell, power, amount, multiplier, periodic);
        }
        ExecuteLog::ExtraAttacks { count: 0, .. } => {}
        ExecuteLog::ExtraAttacks { target, count } => {
            let mut values = prefix;
            values.push(int(count));
            e.push("SPELL_EXTRA_ATTACKS", caster, target, Some(spell), values);
        }
        ExecuteLog::InterruptCast { spell_id, .. } if d.hidden(spell_id) => {}
        ExecuteLog::InterruptCast { target, spell_id } => {
            let mut values = prefix;
            values.extend(d.spell(spell_id));
            e.push("SPELL_INTERRUPT", caster, target, Some(spell), values);
        }
        ExecuteLog::DurabilityDamage {
            target,
            item_entry: -1,
            slot: -1,
        } => {
            e.push(
                "SPELL_DURABILITY_DAMAGE_ALL",
                caster,
                target,
                Some(spell),
                prefix,
            );
        }
        ExecuteLog::DurabilityDamage {
            target, item_entry, ..
        } => {
            let mut values = prefix;
            values.extend([V::Int(i64::from(item_entry)), d.item_name(item_entry)]);
            e.push(
                "SPELL_DURABILITY_DAMAGE",
                caster,
                target,
                Some(spell),
                values,
            );
        }
        ExecuteLog::Target { target } => {
            let subevent = if RESURRECT.contains(&effect) {
                "SPELL_RESURRECT"
            } else if !SUMMON.contains(&effect) || target == 0 {
                return;
            } else if matches!(target >> 48, HIGH_GAMEOBJECT | HIGH_DYNAMICOBJECT) {
                "SPELL_CREATE"
            } else {
                "SPELL_SUMMON"
            };
            e.push(subevent, caster, target, Some(spell), prefix);
        }
        // Heals and power gains have their own logs; the rest names no combat event.
        ExecuteLog::Heal { .. }
        | ExecuteLog::Energize { .. }
        | ExecuteLog::CreateItem { .. }
        | ExecuteLog::FeedPet { .. } => {}
    }
}

/// How often the instances are swept; their grace is two seconds.
const SWEEP_EVERY: Duration = Duration::from_millis(500);

/// `HandleSpellGo` (`aura/Source.cpp`): what a finished cast says about the auras on the units
/// it hit, in the DLL's order. The duration rules it triggers edit the caster's auras there; a
/// Judgement sets the paladin's debuffs back and arms the one that follows; the player's
/// triggers arm what the server adds for them; the spells the cast triggers are armed; and a
/// cast that applies an aura itself is captured for each unit, or for the caster when the
/// packet lists none. A totem's auras are its owner's.
fn spell_go_auras(
    d: &Describe,
    lua: &benilla_pfui::Lua,
    sources: &mut Sources,
    caster: u64,
    spell: u32,
    hits: &[u64],
    now: Instant,
) {
    /// `SPELL_PALADIN_JUDGEMENT`, the one spell every seal judges through.
    const JUDGEMENT: u32 = 20271;
    const TRIGGER_SPELL: u32 = 64;
    let me = d.me();
    duration_rules(d, lua, sources, caster, spell, hits, now);
    if spell == JUDGEMENT {
        for &unit in hits {
            sources.judgements(unit, caster, true, now, d);
            sources.arm_judgement(unit, caster, now);
        }
    }
    if caster == me {
        if let Some((stings, percent)) = d.nettle(spell) {
            for &unit in hits {
                sources.scaled_trigger(unit, me, stings, percent, now, d);
            }
        }
        for (aura, certain, most) in d.target_triggers(spell) {
            for &unit in hits {
                let held = |slot: u8| {
                    let fields = d.objects.object(unit)?;
                    let aura = fields.unit_auras().find(|a| a.slot == slot)?;
                    Some((aura.spell_id, u32::from(aura.stacks)))
                };
                sources.target_trigger(unit, aura, me, certain, most, held, now, d);
            }
        }
    }
    let own = [caster];
    let landed = if hits.is_empty() { &own } else { hits };
    let from = d.totem_owner(caster).unwrap_or(caster);
    // `ApplyTriggeredAuras`: a hit by the trigger does not prove its aura landed, so the aura
    // is armed and its application names the caster.
    if let Some(def) = d.def(spell) {
        for i in 0..3 {
            let aura = def.effect_trigger_spell[i];
            if def.effects[i] != TRIGGER_SPELL || aura == spell || !d.applies_aura(aura) {
                continue;
            }
            for &unit in landed {
                let listed = d.aura_ids(unit).is_some_and(|ids| ids.contains(&aura));
                sources.triggered(unit, aura, from, listed, now, d);
            }
        }
    }
    if !d.applies_aura(spell) {
        return;
    }
    let combo = (from == me).then(|| d.combo_duration(lua, spell)).flatten();
    let facts = CastFacts { d, spell, combo };
    if from == me {
        sources.player_cast(spell, now);
    }
    for &unit in landed {
        sources.cast(unit, spell, from, now, &facts);
    }
}

/// `ApplyDurationModifiers`: the layer's duration rules ([`benilla_pfui::duration_mods`]),
/// Turtle's and those addons registered, as the instances see them.
fn duration_rules(
    d: &Describe,
    lua: &benilla_pfui::Lua,
    sources: &mut Sources,
    caster: u64,
    spell: u32,
    hits: &[u64],
    now: Instant,
) {
    use benilla_pfui::duration_mods::{self as mods, Op};
    if hits.is_empty() {
        return;
    }
    let facts = |id: u32| {
        d.def(id).map(|def| mods::Facts {
            family: def.spell_family,
            flags: def.spell_family_flags,
            icon: def.icon_id,
            school: def.school,
        })
    };
    let trigger = facts(spell);
    // Bestial Wrath's own duration, as the server writes it onto Scent of Blood.
    let bestial_wrath = d
        .duration(mods::BESTIAL_WRATH, 0)
        .map_or(18.0, |span| span.as_secs_f64());
    let seconds = |s: f64| Duration::try_from_secs_f64(s).unwrap_or_default();
    let rules = mods::turtle(bestial_wrath)
        .into_iter()
        .chain(mods::registered(lua))
        .filter(|rule| rule.triggered_by(spell, trigger) && rule.live(|id| d.knows(id)));
    for rule in rules {
        let auras = Selector {
            family: rule.family,
            mask: rule.mask,
            icon: rule.icon,
        };
        let edit = match rule.op {
            Op::Refresh => Edit::Refresh,
            Op::Reduce(by) => Edit::Reduce(seconds(by)),
            Op::Set(to) => Edit::Set(seconds(to)),
            Op::Remove => Edit::Remove,
        };
        for &unit in hits {
            sources.rule(unit, caster, auras, edit, now, d);
        }
    }
}

/// `OnAuraChange` (`combatlog/Auras.cpp`) behind the DLL's hooks on the engine's aura handlers:
/// an arrival and a stack change stamp the instance (`StampApplication`), a loss evicts it, and
/// each writes its line from the caster the instance names. 1.12's own rules decide the line:
/// none for a passive spell, no loss on a dead unit (`0x62b480`), stacks only for a spell that
/// stacks.
fn aura_change(e: &Emit, d: &Describe, auras: &mut Auras, unit: u64, change: Change, at: Instant) {
    let me = d.me();
    let line = |subevent: &'static str, caster: u64, spell: u32, slot: u8, stacks: Option<i64>| {
        let mut values = d.spell(spell).to_vec();
        values.push(V::Str(if slot < 32 { "BUFF" } else { "DEBUFF" }.into()));
        values.extend(stacks.map(V::Int));
        e.push(subevent, caster, unit, Some(spell), values);
    };
    let Auras {
        sources, teachers, ..
    } = auras;
    let mut stamp = |spell: u32, slot: u8| {
        sources.apply(unit, spell, slot, me, at, d, || {
            d.party_aura_caster(unit, spell, teachers)
        });
        sources.caster(unit, spell, slot)
    };
    match change {
        Change::Removed { slot, spell, alive } => {
            let caster = sources.caster(unit, spell, slot);
            sources.remove(unit, spell, slot, at, d);
            if alive && d.logs_aura(spell) {
                line("SPELL_AURA_REMOVED", caster, spell, slot, None);
            }
        }
        Change::Added { slot, spell } => {
            let caster = stamp(spell, slot);
            if d.logs_aura(spell) {
                line("SPELL_AURA_APPLIED", caster, spell, slot, None);
            }
        }
        // A slot with no spell has nothing to stack.
        Change::Stacks { spell: 0, .. } => {}
        Change::Stacks {
            slot,
            spell,
            old,
            new,
        } => {
            let caster = stamp(spell, slot);
            if d.logs_aura_stacks(spell) {
                let subevent = if new > old {
                    "SPELL_AURA_APPLIED_DOSE"
                } else {
                    "SPELL_AURA_REMOVED_DOSE"
                };
                line(subevent, caster, spell, slot, Some(i64::from(new) + 1));
            }
        }
    }
}

/// The units whose health fell to 0 this frame, as the packets left them: what 1.12 presents a
/// death for (`0x6058ae`). One first seen dead did not die here.
fn died(d: &Describe, seen: &mut Seen) -> Vec<u64> {
    let mut present = HashSet::new();
    let mut died = Vec::new();
    for (guid, _, fields) in d.objects.iter() {
        if guid >> 48 == HIGH_GAMEOBJECT || fields.unit_max_health().is_none_or(|m| m == 0) {
            continue;
        }
        present.insert(guid);
        let alive = fields.unit_health().is_some_and(|h| h > 0);
        if seen.alive.insert(guid, alive) == Some(true) && !alive {
            died.push(guid);
        }
    }
    seen.alive.retain(|g, _| present.contains(g));
    died
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Deaths.cpp`: a death stands right behind its killing blow, whose message comes after the
    /// death itself; one that no line claims comes last; and a totem is destroyed, by the spell
    /// that made it, whoever owns it.
    #[test]
    fn a_death_follows_its_killing_blow() {
        use crate::pfui::test_support::{fixture, ME};
        use benilla_protocol::messages::AttackerState;
        const PREY: u64 = 0xF130_0000_0100_0001;
        const TOTEM: u64 = 0xF130_0000_0100_0002;
        const OTHER: u64 = 0xF130_0000_0100_0003;
        const TOTEM_SPELL: u32 = 8071;
        // `UNIT_FIELD_HEALTH`, `UNIT_FIELD_MAXHEALTH`, `UNIT_CREATED_BY_SPELL`.
        let store = |health: u32, spell: u32| {
            crate::net::ObjectStore(benilla_protocol::ObjectFields::from_pairs(&[
                (22, health),
                (28, 100),
                (146, spell),
            ]))
        };
        let (mut app, _commands) = fixture();
        let world = app.world_mut();
        world.resource_mut::<crate::ui_action::Spells>().catalog =
            benilla_formats::SpellCatalog::from_displays(
                [(
                    TOTEM_SPELL,
                    benilla_formats::SpellDisplay {
                        effects: [87, 0, 0],
                        ..Default::default()
                    },
                )]
                .into(),
            );
        let [prey, totem, _] =
            [(PREY, 0), (TOTEM, TOTEM_SPELL), (OTHER, 0)].map(|(guid, spell)| {
                let unit = world
                    .spawn((
                        crate::net::Guid(guid),
                        store(100, spell),
                        Transform::default(),
                        GlobalTransform::default(),
                    ))
                    .id();
                world
                    .resource_mut::<crate::net::GuidIndex>()
                    .0
                    .insert(guid, unit);
                unit
            });
        let script = world.non_send::<UiScript>();
        script
            .run(
                r#"
            lines = ""
            local f = CreateFrame("Frame")
            f:RegisterEvent("COMBAT_LOG_EVENT_UNFILTERED")
            f:SetScript("OnEvent", function()
                local _, subevent, _, _, _, _, _, dest = CombatLogGetCurrentEventInfo()
                lines = lines .. subevent .. " " .. string.sub(dest, -1) .. "\n"
            end)
        "#,
            )
            .unwrap();
        world.run_system_cached(feed).unwrap();

        *world
            .entity_mut(prey)
            .get_mut::<crate::net::ObjectStore>()
            .unwrap() = store(0, 0);
        *world
            .entity_mut(totem)
            .get_mut::<crate::net::ObjectStore>()
            .unwrap() = store(0, TOTEM_SPELL);
        let hit = |victim: u64, health: u32| {
            Item::Packet(Box::new(Arrived {
                event: SessionEvent::AttackerState(AttackerState {
                    attacker: ME,
                    victim,
                    hit_info: 0,
                    damage: 10,
                    victim_state: 1,
                    absorb: 0,
                    resist: 0,
                    blocked: 0,
                    melee_spell_id: 0,
                    school: 0,
                }),
                health: Some((health, 100)),
                harmful: Vec::new(),
                at: Instant::now(),
            }))
        };
        // The first hit still found the prey alive.
        world
            .resource_mut::<Events>()
            .0
            .extend([hit(PREY, 40), hit(PREY, 0), hit(OTHER, 90)]);
        world.run_system_cached(feed).unwrap();
        world.run_system_cached(feed).unwrap();
        assert_eq!(
            world
                .non_send::<UiScript>()
                .eval::<String>("return lines")
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            [
                "SWING_DAMAGE 1",
                "SWING_DAMAGE 1",
                "UNIT_DIED 1",
                "SWING_DAMAGE 3",
                "UNIT_DESTROYED 2",
            ]
        );
    }

    /// A client that holds `held`, each a guid with its fields, and has `spells` in its catalog,
    /// with a frame that adds each combat event to `lines`: the subevent, its target's last digit
    /// and the values after the common eleven.
    fn logging(
        held: &[(u64, &[(u16, u32)])],
        spells: Vec<(u32, benilla_formats::SpellDisplay)>,
    ) -> App {
        let (mut app, _commands) = crate::pfui::test_support::fixture();
        let world = app.world_mut();
        world.resource_mut::<crate::ui_action::Spells>().catalog =
            benilla_formats::SpellCatalog::from_displays(spells.into_iter().collect());
        for (guid, fields) in held {
            let store = crate::net::ObjectStore(benilla_protocol::ObjectFields::from_pairs(fields));
            let known = world.resource::<crate::net::GuidIndex>().0.get(guid);
            if let Some(unit) = known.copied() {
                world.entity_mut(unit).insert(store);
                continue;
            }
            let unit = world
                .spawn((
                    crate::net::Guid(*guid),
                    store,
                    Transform::default(),
                    GlobalTransform::default(),
                ))
                .id();
            world
                .resource_mut::<crate::net::GuidIndex>()
                .0
                .insert(*guid, unit);
        }
        world
            .non_send::<UiScript>()
            .run(
                r#"
            lines = ""
            local f = CreateFrame("Frame")
            f:RegisterEvent("COMBAT_LOG_EVENT_UNFILTERED")
            f:SetScript("OnEvent", function()
                local _, subevent, _, _, _, _, _, dest = CombatLogGetCurrentEventInfo()
                local line = subevent .. " " .. string.sub(dest, -1) .. ":"
                for i = 12, select('#', CombatLogGetCurrentEventInfo()) do
                    line = line .. " " .. tostring((select(i, CombatLogGetCurrentEventInfo())))
                end
                lines = lines .. line .. "\n"
            end)
        "#,
            )
            .unwrap();
        app
    }

    /// The lines `events` log, run through the feed in one frame.
    fn lines(app: &mut App, events: Vec<SessionEvent>) -> Vec<String> {
        let world = app.world_mut();
        world
            .resource_mut::<Events>()
            .0
            .extend(events.into_iter().map(|event| {
                Item::Packet(Box::new(Arrived {
                    event,
                    health: None,
                    harmful: Vec::new(),
                    at: Instant::now(),
                }))
            }));
        world.run_system_cached(feed).unwrap();
        let script = world.non_send::<UiScript>();
        let lines = script.eval::<String>("local l = lines lines = '' return l");
        lines.unwrap().lines().map(str::to_string).collect()
    }

    fn named(name: &str) -> benilla_formats::SpellDisplay {
        benilla_formats::SpellDisplay {
            name: name.into(),
            ..Default::default()
        }
    }

    const MOB: u64 = 0xF130_0000_0100_0009;
    const BURN: u32 = 101;
    const KICK: u32 = 102;
    const SECRET: u32 = 103;

    /// `SPELL_ATTR_DO_NOT_LOG`: a spell the log never names.
    fn secret() -> benilla_formats::SpellDisplay {
        benilla_formats::SpellDisplay {
            attributes: 0x100,
            ..named("Secret")
        }
    }

    /// `Execute.cpp`: each effect's line, a drain on its power's display scale with the caster's
    /// gain nil for none; nothing for a hidden spell, an empty drain, no attacks, a hidden
    /// interrupted spell, a summon that made nothing or an effect that names no event.
    #[test]
    fn a_spells_effects_log_by_the_dlls_rules() {
        use crate::pfui::test_support::ME;
        use benilla_protocol::messages::SpellLogExecute;
        const CHEST: u64 = 0xF110_0000_0100_0008;
        const SIPHON: u32 = 104;
        let siphon = benilla_formats::SpellDisplay {
            attributes_ex3: 0x0200_0000,
            ..named("Siphon")
        };
        let mut app = logging(
            &[],
            vec![
                (BURN, named("Burn")),
                (KICK, named("Kick")),
                (SECRET, secret()),
                (SIPHON, siphon),
            ],
        );
        app.world_mut()
            .resource_mut::<crate::items::Items>()
            .insert_template(2589, Some(crate::items::test_template("Linen Cloth")));
        let drain = |power, amount, multiplier| ExecuteLog::PowerDrain {
            target: MOB,
            amount,
            power,
            multiplier,
        };
        let worn = |item_entry, slot| ExecuteLog::DurabilityDamage {
            target: MOB,
            item_entry,
            slot,
        };
        let stopped = |spell_id| ExecuteLog::InterruptCast {
            target: MOB,
            spell_id,
        };
        let attacks = |count| ExecuteLog::ExtraAttacks { target: MOB, count };
        let on = |target| ExecuteLog::Target { target };
        let casts = [
            (BURN, 8, drain(0, 40, 0.5)),
            (BURN, 8, drain(0, 40, 0.0)),
            // A gain below a point of rage shown is still a leech.
            (BURN, 8, drain(1, 250, 0.03)),
            (BURN, 8, drain(0, 0, 1.0)),
            (SIPHON, 8, drain(0, 40, 1.0)),
            (SIPHON, 8, drain(0, 40, 0.0)),
            (SECRET, 8, drain(0, 40, 1.0)),
            (KICK, 19, attacks(2)),
            (KICK, 19, attacks(0)),
            (KICK, 68, stopped(BURN)),
            (KICK, 68, stopped(SECRET)),
            (KICK, 111, worn(-1, -1)),
            (KICK, 111, worn(2589, 4)),
            (KICK, 111, worn(7, -1)),
            (KICK, 18, on(MOB)),
            (KICK, 56, on(MOB)),
            (KICK, 50, on(CHEST)),
            // The guid says what came, not the effect.
            (KICK, 104, on(MOB)),
            (KICK, 56, on(0)),
            (KICK, 63, on(MOB)),
            (SECRET, 56, on(MOB)),
        ];
        let events = casts.map(|(spell_id, effect, log)| {
            SessionEvent::SpellLogExecute(SpellLogExecute {
                caster: ME,
                spell_id,
                effects: vec![(effect, vec![log])],
            })
        });
        assert_eq!(
            lines(&mut app, events.into()),
            [
                "SPELL_LEECH 9: 101 Burn 1 40 0 20 nil",
                "SPELL_DRAIN 9: 101 Burn 1 40 0 nil nil",
                "SPELL_LEECH 9: 101 Burn 1 25 1 nil nil",
                "SPELL_PERIODIC_LEECH 9: 104 Siphon 1 40 0 40 nil",
                "SPELL_PERIODIC_DRAIN 9: 104 Siphon 1 40 0 nil nil",
                "SPELL_EXTRA_ATTACKS 9: 102 Kick 1 2",
                "SPELL_INTERRUPT 9: 102 Kick 1 101 Burn 1",
                "SPELL_DURABILITY_DAMAGE_ALL 9: 102 Kick 1",
                "SPELL_DURABILITY_DAMAGE 9: 102 Kick 1 2589 Linen Cloth",
                "SPELL_DURABILITY_DAMAGE 9: 102 Kick 1 7 nil",
                "SPELL_RESURRECT 9: 102 Kick 1",
                "SPELL_SUMMON 9: 102 Kick 1",
                "SPELL_CREATE 8: 102 Kick 1",
                "SPELL_SUMMON 9: 102 Kick 1",
            ]
        );
    }

    /// A dispel no cast was seen for is spell 0 with no name and no school, and a filter by spell
    /// asks for the dispelling one, never the removed (`SendDispel`); an instakill by a hidden
    /// spell is no line (`InstakillLog`).
    #[test]
    fn a_dispels_spell_is_its_cast_and_a_hidden_instakill_says_nothing() {
        use crate::pfui::test_support::ME;
        use benilla_protocol::messages::{SpellDispelLog, SpellInstaKillLog};
        let mut app = logging(
            &[],
            vec![
                (BURN, named("Burn")),
                (KICK, named("Kick")),
                (SECRET, secret()),
            ],
        );
        let kill = |spell_id| {
            SessionEvent::SpellInstaKillLog(SpellInstaKillLog {
                victim: MOB,
                spell_id,
            })
        };
        let dispel = SessionEvent::SpellDispelLog(SpellDispelLog {
            victim: MOB,
            caster: ME,
            spell_ids: vec![BURN, SECRET],
        });
        assert_eq!(
            lines(&mut app, vec![dispel, kill(SECRET), kill(KICK)]),
            [
                "SPELL_DISPEL 9: 0 nil 0 101 Burn 1 BUFF",
                "SPELL_INSTAKILL 9: 102 Kick 1",
            ]
        );
        let script = app.world().non_send::<UiScript>();
        script
            .run(
                r#"
            CombatLogAddFilter(nil, nil, nil, 101)
            assert(CombatLogGetNumEntries() == 0, CombatLogGetNumEntries())
            CombatLogAddFilter(nil, nil, nil, 102)
            assert(CombatLogGetNumEntries() == 1, CombatLogGetNumEntries())
        "#,
            )
            .unwrap();
    }

    /// `SpellMiss_h` (`combatlog/Miss.cpp`): a damage shield's packet names each end that missed,
    /// and says nothing for one that did not or for a hidden spell.
    #[test]
    fn a_miss_of_no_kind_or_by_a_hidden_spell_says_nothing() {
        use benilla_protocol::messages::SpellLogMiss;
        let mut app = logging(&[], vec![(BURN, named("Burn")), (SECRET, secret())]);
        let missed = |spell_id, reason, extended| {
            SessionEvent::SpellLogMiss(SpellLogMiss {
                spell_id,
                caster: MOB,
                extended,
                misses: vec![(MOB, reason)],
            })
        };
        let packets = vec![
            missed(BURN, 0, false),
            missed(SECRET, 2, false),
            missed(BURN, 2, true),
            missed(BURN, 2, false),
        ];
        assert_eq!(
            lines(&mut app, packets),
            ["DAMAGE_SHIELD_MISSED 9: 101 Burn 1 RESIST nil 0"]
        );
    }

    /// `ObjectFlags`, `RaidFlags` and `Controller` (`combatlog/Entry.cpp`): an end's side is its
    /// controller's, a minion's minion answers to its master's, and a raid mark shows only in a
    /// group.
    #[test]
    fn an_ends_flags_follow_the_guid_that_controls_it() {
        use crate::pfui::test_support::ME;
        use bevy::ecs::system::RunSystemOnce;
        const FRIEND: u64 = 5;
        const CHARMED: u64 = 6;
        const TOTEM: u64 = 0xF130_0000_0200_0001;
        const SPRITE: u64 = 0xF130_0000_0200_0002;
        const SUMMONED: u64 = 0xF130_0000_0200_0003;
        const WOLF: u64 = 0xF140_0000_0200_0004;
        const STRAY: u64 = 0xF140_0000_0200_0005;
        const TRAP: u64 = 0xF110_0000_0200_0006;
        const DOOR: u64 = 0xF110_0000_0200_0007;
        // `UNIT_FIELD_CHARMEDBY`, `_SUMMONEDBY`, `_CREATEDBY` and `OBJECT_FIELD_CREATED_BY`.
        const CHARMED_BY: u16 = 10;
        const SUMMONED_BY: u16 = 12;
        const CREATED_BY: u16 = 14;
        const MADE_BY: u16 = 6;
        let object = |mask: u32, links: &[(u16, u64)]| {
            let mut fields = vec![(2, mask), (22, 100), (28, 100)];
            for &(field, guid) in links {
                fields.extend([(field, guid as u32), (field + 1, (guid >> 32) as u32)]);
            }
            fields
        };
        let made = |guid: u64| vec![(2, 0x21), (6, guid as u32), (7, (guid >> 32) as u32)];
        let mut door = made(0);
        door.push((benilla_protocol::field::FIELD_OBJECT_ENTRY, 1731));
        assert_eq!(made(ME)[1].0, MADE_BY);
        let held = [
            (ME, object(0x19, &[])),
            (CHARMED, object(0x19, &[(CHARMED_BY, ME)])),
            (TOTEM, object(0x9, &[(CREATED_BY, ME)])),
            (SPRITE, object(0x9, &[(CREATED_BY, TOTEM)])),
            (SUMMONED, object(0x9, &[(SUMMONED_BY, ME)])),
            (WOLF, object(0x9, &[(SUMMONED_BY, ME), (CREATED_BY, ME)])),
            (TRAP, made(ME)),
            (DOOR, door),
        ];
        let held: Vec<(u64, &[(u16, u32)])> = held
            .iter()
            .map(|(guid, fields)| (*guid, fields.as_slice()))
            .collect();
        let mut app = logging(&held, Vec::new());
        let world = app.world_mut();
        world
            .resource_mut::<crate::go_templates::GameObjectTemplates>()
            .insert(1731, 0, "Iron Door".into(), &[0; 24]);
        {
            let mut group = world.resource_mut::<crate::ui_party::GroupState>();
            group.raid_targets[7] = ME;
            group.members = vec![benilla_protocol::messages::GroupMemberEntry {
                name: "Friend".into(),
                guid: FRIEND,
                status: 1,
                flags: 0,
            }];
        }
        let unit = |world: &mut World, guid: u64| -> Unit {
            world
                .run_system_once(move |d: Describe| d.unit(guid, None))
                .unwrap()
                .unwrap()
        };
        assert_eq!(unit(world, ME).raid_flags, 0, "a mark out of a group");
        world.resource_mut::<crate::ui_party::GroupState>().in_group = true;
        assert_eq!(unit(world, ME).raid_flags, 0x80);

        let mine = log::CONTROL_PLAYER | log::AFFILIATION_MINE | log::REACTION_FRIENDLY;
        for (guid, kind) in [
            (ME, log::TYPE_PLAYER),
            (CHARMED, log::TYPE_PET),
            (TOTEM, log::TYPE_GUARDIAN),
            (SPRITE, log::TYPE_GUARDIAN),
            (WOLF, log::TYPE_PET),
            (TRAP, log::TYPE_OBJECT),
        ] {
            let end = unit(world, guid);
            assert_eq!(end.flags, kind | mine, "{guid:#x}");
            let controller = end.controller.map(|(guid, _)| guid);
            assert_eq!(controller, (guid != ME).then_some(ME), "{guid:#x}");
        }
        let friend = unit(world, FRIEND);
        assert_eq!(
            friend.flags,
            log::TYPE_PLAYER
                | log::CONTROL_PLAYER
                | log::AFFILIATION_PARTY
                | log::REACTION_FRIENDLY
        );
        let nobodys = log::CONTROL_NPC | log::AFFILIATION_OUTSIDER;
        let stray = unit(world, STRAY);
        assert_eq!(
            stray.flags,
            log::TYPE_PET | nobodys | log::REACTION_NEUTRAL,
            "a pet out of view"
        );
        // Its summoner alone is no controller; how it feels is the faction data's.
        let summoned = unit(world, SUMMONED);
        assert_eq!(summoned.flags & !0xF0, log::TYPE_NPC | nobodys);
        let door = unit(world, DOOR);
        assert_eq!(
            door.flags,
            log::TYPE_OBJECT | nobodys | log::REACTION_NEUTRAL
        );
        assert_eq!(door.name.as_deref(), Some("Iron Door"));
        for end in [stray, summoned, door, friend] {
            assert_eq!(end.controller, None);
        }
    }

    /// `RecentCasts`: the newest cast inside the window that hit the target answers.
    #[test]
    fn a_dispel_and_an_instakill_take_their_cast_from_the_recent_ones() {
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        let mut recent = RecentCasts::default();
        let dispels = |spell: u32| matches!(spell, 527 | 4987);
        recent.record(1, 527, &[9], ms(0));
        recent.record(1, 589, &[9], ms(100));
        recent.record(2, 4987, &[9], ms(200));
        // A cast with no hit list is not recorded.
        recent.record(1, 4987, &[], ms(300));
        assert_eq!(recent.by_effect(1, 9, ms(400), dispels), Some(527));
        assert_eq!(recent.by_effect(2, 9, ms(400), dispels), Some(4987));
        assert_eq!(
            recent.by_effect(1, 8, ms(400), dispels),
            None,
            "another target"
        );
        assert_eq!(
            recent.by_effect(1, 9, ms(1100), dispels),
            None,
            "past the window"
        );
        assert_eq!(recent.caster_of(589, 9, ms(400)), 1);
        assert_eq!(recent.caster_of(589, 7, ms(400)), 0);
        // Sixteen records are kept.
        for n in 0..20 {
            recent.record(3, 100 + n, &[9], ms(500));
        }
        assert_eq!(recent.0.len(), RECENT_CASTS);
        assert_eq!(recent.caster_of(589, 9, ms(600)), 0, "pushed out");
    }

    /// `AttackerState`'s order: damage on a hit or a block, the hit info's miss, absorb and
    /// resist before the victim state, and nothing for an avoided on-next-swing ability.
    #[test]
    fn a_swing_is_its_damage_then_the_hit_infos_miss_then_the_victims_state() {
        use benilla_protocol::messages::AttackerState;
        let with = |edit: fn(&mut AttackerState)| {
            let mut a = AttackerState {
                attacker: 1,
                victim: 2,
                hit_info: 0,
                damage: 0,
                victim_state: 1,
                absorb: 0,
                resist: 0,
                blocked: 0,
                melee_spell_id: 0,
                school: 0,
            };
            edit(&mut a);
            a
        };
        assert_eq!(swing(&with(|a| a.damage = 40), true), Some(Swing::Damage));
        // A partial block still deals its damage.
        assert_eq!(
            swing(
                &with(|a| (a.damage, a.blocked, a.victim_state) = (25, 15, 5)),
                true
            ),
            Some(Swing::Damage)
        );
        // No damage and a blocked amount is a block on a victim in view, whatever the state says.
        let blocked = with(|a| a.blocked = 30);
        assert_eq!(
            swing(&blocked, true),
            Some(Swing::Missed("BLOCK", Some(30)))
        );
        assert_eq!(swing(&blocked, false), None);
        assert_eq!(
            swing(&with(|a| a.hit_info = 0x10), true),
            Some(Swing::Missed("MISS", None))
        );
        assert_eq!(
            swing(&with(|a| (a.hit_info, a.absorb) = (0x20, 55)), true),
            Some(Swing::Missed("ABSORB", Some(55)))
        );
        assert_eq!(
            swing(&with(|a| (a.hit_info, a.resist) = (0x40, 12)), true),
            Some(Swing::Missed("RESIST", Some(12)))
        );
        assert_eq!(
            swing(&with(|a| a.victim_state = 2), true),
            Some(Swing::Missed("DODGE", None))
        );
        assert_eq!(
            swing(&with(|a| a.victim_state = 7), true),
            Some(Swing::Missed("IMMUNE", None))
        );
        // An absorb the hit info does not flag, and a state with no line, log nothing.
        assert_eq!(swing(&with(|a| a.absorb = 55), true), None);
        assert_eq!(swing(&with(|a| a.victim_state = 4), true), None);
        // A dodged Heroic Strike logs nothing; one that lands is a swing.
        assert_eq!(
            swing(
                &with(|a| (a.melee_spell_id, a.victim_state) = (78, 2)),
                true
            ),
            None
        );
        assert_eq!(
            swing(&with(|a| (a.melee_spell_id, a.damage) = (78, 60)), true),
            Some(Swing::Damage)
        );
    }

    /// A tick's second message counts its first, and a changed field already counts both.
    #[test]
    fn overkill_counts_the_ticks_earlier_messages() {
        let mut table = Predictions::new();
        let t = Instant::now();
        // Two hits of 300 on 400 health in one tick.
        assert_eq!(
            overkill(&mut table, 7, Some((400, 1000)), t, 300),
            (0, Some(400))
        );
        assert_eq!(
            overkill(&mut table, 7, Some((400, 1000)), t, 300),
            (200, Some(100))
        );
        // The field answers them; so does a value no watcher told of (a unit back in view).
        health_changed(&mut table, 7, 400, 250, t);
        assert!(table.is_empty());
        assert_eq!(
            overkill(&mut table, 7, Some((250, 1000)), t, 50),
            (0, Some(250))
        );
        assert_eq!(
            overkill(&mut table, 7, Some((220, 1000)), t, 50),
            (0, Some(220))
        );
        // A message with no damage reads the health and predicts nothing.
        assert_eq!(
            overkill(&mut table, 8, Some((90, 500)), t, 0),
            (0, Some(90))
        );
        assert_eq!(
            overkill(&mut table, 8, Some((90, 500)), t, 100),
            (10, Some(90))
        );
    }

    /// The server sends a melee kill's health of 0 before the swing: the swing finds what the unit
    /// had left, however long ago the last message was, and a second one finds nothing.
    #[test]
    fn a_killing_swing_is_measured_against_the_health_before_the_kill() {
        let mut table = Predictions::new();
        let t = Instant::now();
        health_changed(&mut table, 7, 120, 0, t);
        assert_eq!(
            overkill(&mut table, 7, Some((0, 1000)), t, 500),
            (380, Some(120))
        );
        assert_eq!(
            overkill(&mut table, 7, Some((0, 1000)), t, 50),
            (50, Some(0))
        );
        // The tick's earlier messages count against what was left.
        assert_eq!(
            overkill(&mut table, 9, Some((400, 1000)), t, 300),
            (0, Some(400))
        );
        health_changed(&mut table, 9, 400, 0, t);
        assert_eq!(
            overkill(&mut table, 9, Some((0, 1000)), t, 150),
            (50, Some(100))
        );
        // A proc that already took all of it leaves the swing nothing.
        overkill(&mut table, 11, Some((400, 1000)), t, 400);
        health_changed(&mut table, 11, 400, 0, t);
        assert_eq!(
            overkill(&mut table, 11, Some((0, 1000)), t, 60),
            (60, Some(0))
        );
    }

    /// A killing swing through the feed: the update that takes the unit's last 120 health, then
    /// the swing's packet, which finds the field at 0.
    #[test]
    fn the_feed_logs_a_killing_swings_overkill() {
        use crate::pfui::test_support::ME;
        use benilla_protocol::field::{FIELD_UNIT_HEALTH, FIELD_UNIT_MAXHEALTH};
        use benilla_protocol::messages::AttackerState;
        let fields = [(FIELD_UNIT_HEALTH, 0), (FIELD_UNIT_MAXHEALTH, 1000)];
        let mut app = logging(&[(MOB, &fields)], Vec::new());
        let at = Instant::now();
        app.world_mut().resource_mut::<Events>().0.extend([
            Item::Health {
                unit: MOB,
                old: 120,
                new: 0,
                at,
            },
            Item::Packet(Box::new(Arrived {
                event: SessionEvent::AttackerState(AttackerState {
                    attacker: ME,
                    victim: MOB,
                    hit_info: 0,
                    damage: 500,
                    victim_state: 1,
                    absorb: 0,
                    resist: 0,
                    blocked: 0,
                    melee_spell_id: 0,
                    school: 0,
                }),
                health: Some((0, 1000)),
                harmful: Vec::new(),
                at,
            })),
        ]);
        assert_eq!(
            lines(&mut app, Vec::new()),
            ["SWING_DAMAGE 9: 500 380 1 nil nil nil nil nil nil nil"]
        );
    }

    #[test]
    fn a_hidden_or_unseen_health_has_no_overkill_and_unanswered_messages_are_dropped() {
        let mut table = Predictions::new();
        let t = Instant::now();
        // A percentage out of 100 is no health to measure damage against.
        assert_eq!(
            overkill(&mut table, 7, Some((40, 100)), t, 900),
            (0, Some(40))
        );
        assert_eq!(overkill(&mut table, 7, None, t, 900), (0, None));
        assert!(table.is_empty());
        assert_eq!(
            overkill(&mut table, 9, Some((400, 1000)), t, 300),
            (0, Some(400))
        );
        // The second counts from the first, so a steady stream of hits does run out.
        let second = t + PENDING_STALE;
        assert_eq!(
            overkill(&mut table, 9, Some((400, 1000)), second, 50),
            (0, Some(100))
        );
        let later = second + Duration::from_millis(1);
        assert_eq!(
            overkill(&mut table, 9, Some((400, 1000)), later, 300),
            (0, Some(400)),
            "a second after the first the field did not move: they cost no health"
        );
    }

    #[test]
    fn overhealing_is_the_heal_past_the_missing_health_counting_the_ticks_heals() {
        let mut table = Predictions::new();
        let t = Instant::now();
        assert_eq!(overhealing(&mut table, 7, Some((900, 1000)), t, 60), 0);
        assert_eq!(overhealing(&mut table, 7, Some((900, 1000)), t, 100), 60);
        assert_eq!(overhealing(&mut table, 7, Some((900, 1000)), t, 10), 10);
        // Damage and heals share the unit's prediction.
        assert_eq!(
            overkill(&mut table, 7, Some((900, 1000)), t, 300),
            (0, Some(1000))
        );
        assert_eq!(overhealing(&mut table, 7, Some((900, 1000)), t, 400), 100);
        assert_eq!(overhealing(&mut table, 7, None, t, 400), 0);
    }

    /// `combatlog/Entry.cpp:195-212`.
    #[test]
    fn reaction_flags_follow_the_dlls_bounds() {
        for (rank, flag) in [
            (Some(0), log::REACTION_HOSTILE),
            (Some(1), log::REACTION_HOSTILE),
            (Some(2), log::REACTION_NEUTRAL),
            (Some(3), log::REACTION_NEUTRAL),
            (Some(4), log::REACTION_FRIENDLY),
            (Some(7), log::REACTION_FRIENDLY),
            (None, log::REACTION_NEUTRAL),
        ] {
            assert_eq!(reaction_flag(rank), flag, "{rank:?}");
        }
    }

    #[test]
    fn a_hit_with_no_damage_is_the_absorb_then_the_block_then_the_resist() {
        assert_eq!(spell_miss(40, 30, 20), Some(("ABSORB", 40)));
        assert_eq!(spell_miss(0, 30, 20), Some(("BLOCK", 30)));
        assert_eq!(spell_miss(0, 0, 20), Some(("RESIST", 20)));
        assert_eq!(spell_miss(0, 0, 0), None);
        assert_eq!(shown(250, 1), 25, "rage");
        assert_eq!(shown(250, 0), 250, "mana");
    }

    /// pfUI formats a resist's amount after `amountMissed ~= 0`: a resist from the spell-go miss
    /// list or a resisted proc carries 0, never nothing.
    #[test]
    fn a_resist_block_or_absorb_miss_always_carries_its_amount() {
        let n = |v: &[V]| v.len();
        assert_eq!(n(&miss_suffix("RESIST", false, 0)), 3);
        assert!(matches!(miss_suffix("RESIST", false, 0)[2], V::Int(0)));
        assert_eq!(n(&miss_suffix("BLOCK", true, 30)), 3);
        assert!(matches!(
            miss_suffix("ABSORB", false, 55)[2..],
            [V::Int(55)]
        ));
        assert_eq!(n(&miss_suffix("DODGE", false, 0)), 2);
        assert_eq!(n(&miss_suffix("IMMUNE", false, 0)), 2);
    }

    /// The watcher's call as the engine's handlers: a slot's lost aura is removed and its new
    /// one added, the removals first, each by slot; a slot whose flags hold no bit of 0xe holds
    /// no aura, whatever its spell.
    #[test]
    fn a_watcher_call_is_its_removals_then_its_adds_by_slot() {
        let span = |auras: &[(usize, u32)]| {
            let mut span = [0u32; crate::net::AURA_WATCH_SPAN];
            for &(slot, spell) in auras {
                span[slot] = spell;
                span[SLOTS + slot / 8] |= 0x9 << ((slot % 8) * 4);
            }
            span
        };
        let old = span(&[(0, 1126), (1, 21562), (33, 172)]);
        assert!(aura_steps(&old, &old, true).is_empty());
        let mut new = span(&[(0, 1126), (2, 467), (33, 980)]);
        assert_eq!(
            aura_steps(&old, &new, false),
            [
                Change::Removed {
                    slot: 1,
                    spell: 21562,
                    alive: false
                },
                Change::Removed {
                    slot: 33,
                    spell: 172,
                    alive: false
                },
                Change::Added {
                    slot: 2,
                    spell: 467
                },
                Change::Added {
                    slot: 33,
                    spell: 980
                },
            ]
        );
        // Slot 2's flags cleared with its spell still written: the aura is gone.
        new[SLOTS] &= !(0xf << 8);
        assert_eq!(
            aura_steps(&span(&[(2, 467)]), &new, true)[0],
            Change::Removed {
                slot: 2,
                spell: 467,
                alive: true
            }
        );
    }
}
