//! Project the session's combat packets into the ClassicAPI combat log
//! ([`benilla_pfui::combat_log`]): melee swings, spell and periodic damage, heals, power gains and
//! drains, damage shields, the environment, misses, casts, interrupts, dispels, kills and
//! summons; and, from the units' own fields, deaths and their auras coming, going and stacking.
//! Each end is named with the `COMBATLOG_OBJECT_*` flags a ClassicAPI client gives it.
//!
//! Follows ClassicAPI's `combatlog/Packets.cpp`, `Casts.cpp`, `Miss.cpp`, `Auras.cpp` and
//! `Entry.cpp`.
//!
//! Deviation: an aura no `SMSG_SPELL_GO` names has no caster: a totem's area aura
//! (`Aura::AreaCaster`), a triggered spell's or a judgement's (the DLL arms those from the
//! trigger's cast). The aura lines come from the units' aura fields once a frame, where the DLL
//! hooks the engine's aura handlers, so an aura applied and lost within one frame is not logged,
//! and a refresh is known from a recast alone, not from the player's duration packet.

use crate::net::NetHandlerApp;
use benilla_pfui::combat_log::{self as log, Event, Unit};
use benilla_protocol::messages::{ExecuteLog, PeriodicTick};
use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::{ScriptValue as V, UiScript};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// A combat packet as it arrived: when, and what the unit it strikes or heals showed for health
/// and maximum health then (`None` for a packet with no such unit, or one not in view).
struct Arrived {
    event: SessionEvent,
    health: Option<(u32, u32)>,
    at: Instant,
}

#[derive(Resource, Default)]
struct Events(Vec<Arrived>);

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
        _ => None,
    }
}

/// ClassicAPI's `Predicted` (`combatlog/Packets.cpp`): the server sends a damage or heal message
/// before the health update that ends its tick, so the health a message finds is the health
/// before it, and a tick's second message on a unit must count its first. The messages since the
/// health field last changed are kept as a change of health.
struct Predicted {
    /// The field's value the change was taken against.
    health: i64,
    /// The messages since, as a change of health.
    delta: i64,
    at: Instant,
}

/// `kPredictedStaleMs`: a prediction older than this starts over.
const PREDICTED_STALE: Duration = Duration::from_millis(2000);
/// `kHiddenMaxHealth`: a server that hides health sends a percentage with this maximum, whose
/// damage would read as overkill, so such a unit gets no prediction.
const HIDDEN_MAX_HEALTH: u32 = 100;

type Predictions = HashMap<u64, Predicted>;

/// `PredictedHealth` over `PredictedFor`: the unit's health as the tick's earlier messages leave
/// it, its maximum, and its entry. A changed field is a fresh snapshot that already counts the
/// messages, except the kill: the server deals the killing damage before it sends its message, so
/// a field at 0 while the messages left the unit alive keeps that health for the killing blow.
/// `None` for a unit out of view or one whose health is hidden.
fn predicted(
    table: &mut Predictions,
    guid: u64,
    field: Option<(u32, u32)>,
    now: Instant,
) -> Option<(i64, i64, &mut Predicted)> {
    let (health, max) = field?;
    if max == HIDDEN_MAX_HEALTH {
        return None;
    }
    let health = i64::from(health);
    let entry = table.entry(guid).or_insert(Predicted {
        health,
        delta: 0,
        at: now,
    });
    let stale = now.duration_since(entry.at) > PREDICTED_STALE;
    if entry.health != health || stale {
        let before = entry.health + entry.delta;
        entry.delta = if health == 0 && !stale && before > 0 {
            before
        } else {
            0
        };
        entry.health = health;
    }
    entry.at = now;
    Some((health + entry.delta, i64::from(max), entry))
}

/// `SetDamage`: the damage past the target's health, counted for the tick's later messages, and
/// the health before the hit (the death recap's `currentHP`). A target whose health is hidden
/// keeps its field's value there and has no overkill.
fn overkill(
    table: &mut Predictions,
    guid: u64,
    field: Option<(u32, u32)>,
    now: Instant,
    damage: u32,
) -> (i64, Option<u32>) {
    let Some((health, _, entry)) = predicted(table, guid, field, now) else {
        return (0, field.map(|(health, _)| health));
    };
    let damage = i64::from(damage);
    let over = (damage - health).max(0);
    if damage > 0 {
        entry.delta -= damage - over;
    }
    (
        if damage > 0 { over } else { 0 },
        Some(health.max(0) as u32),
    )
}

/// `Overhealing`: the heal past the health the target is missing, counted for the tick's later
/// messages.
fn overhealing(
    table: &mut Predictions,
    guid: u64,
    field: Option<(u32, u32)>,
    now: Instant,
    amount: u32,
) -> i64 {
    let amount = i64::from(amount);
    let Some((health, max, entry)) = predicted(table, guid, field, now).filter(|_| amount > 0)
    else {
        return 0;
    };
    let over = (amount - (max - health).max(0)).max(0);
    entry.delta += amount - over;
    over
}

/// What the units looked like at the last frame: alive or not, and their auras by slot as
/// `(spell, stacks)`, so the next frame's differences are events.
#[derive(Default)]
struct Seen {
    alive: HashMap<u64, bool>,
    /// Each unit's auras as `(slot, spell, stacks)`, in the descriptor's slot order.
    auras: HashMap<u64, Vec<(u8, u32, u8)>>,
    predicted: Predictions,
    sources: Sources,
    recent: RecentCasts,
}

/// `kSeatWindowMs` (`aura/Source.cpp`): how long a cast's capture waits for its application, a
/// server tick for an instant and a missile's flight for one that travels.
const SEAT_WINDOW: Duration = Duration::from_millis(3000);

/// One aura instance, identified as the server identifies one: target, spell and caster. A cast
/// captures it without a slot; its application seats it in one.
struct Instance {
    target: u64,
    spell: u32,
    /// 0 for an aura no cast named.
    caster: u64,
    slot: Option<u8>,
    at: Instant,
}

/// ClassicAPI's `Aura::Source` as the combat log needs it: who cast the aura a slot holds.
/// `SMSG_SPELL_GO` names the caster and no slot, the aura's arrival in the unit's fields the slot
/// and no caster, in that order.
#[derive(Default)]
struct Sources(Vec<Instance>);

impl Sources {
    /// `FindSole`: the one instance of `spell` on `target`, none when there are several.
    fn sole(&self, target: u64, spell: u32) -> Option<usize> {
        let mut of = self
            .0
            .iter()
            .enumerate()
            .filter(|(_, i)| i.target == target && i.spell == spell);
        let (first, _) = of.next()?;
        of.next().is_none().then_some(first)
    }

    /// `FindInstance`: the instance seated in `slot`, else the unit's sole one of the spell.
    fn instance(&self, target: u64, spell: u32, slot: u8) -> Option<usize> {
        self.0
            .iter()
            .position(|i| i.target == target && i.spell == spell && i.slot == Some(slot))
            .or_else(|| self.sole(target, spell))
    }

    /// `StoreFromCast`: a cast's hit. A second caster of the spell opens its own instance; a
    /// recast by the same caster, or the first cast seen on a lone instance without a caster,
    /// refreshes that one, and its slot (if seated) is the answer.
    fn cast(&mut self, target: u64, spell: u32, caster: u64, now: Instant) -> Option<Option<u8>> {
        if target == 0 || spell == 0 {
            return None;
        }
        let found = self
            .0
            .iter()
            .position(|i| i.target == target && i.spell == spell && i.caster == caster)
            .or_else(|| self.sole(target, spell).filter(|&i| self.0[i].caster == 0));
        match found {
            Some(i) => {
                let instance = &mut self.0[i];
                (instance.caster, instance.at) = (caster, now);
                Some(instance.slot)
            }
            None => {
                self.0.push(Instance {
                    target,
                    spell,
                    caster,
                    slot: None,
                    at: now,
                });
                None
            }
        }
    }

    /// `StoreFromApplication`: `spell` arrived in `slot`. It seats the instance already there,
    /// else the oldest capture still waiting inside the seat window (the server gives slots in
    /// cast order), else an instance with no caster. The caster, 0 for none.
    fn seat(&mut self, target: u64, spell: u32, slot: u8, now: Instant) -> u64 {
        // Whatever else was seated there is gone.
        self.0
            .retain(|i| !(i.target == target && i.slot == Some(slot) && i.spell != spell));
        let found = self
            .0
            .iter()
            .position(|i| i.target == target && i.spell == spell && i.slot == Some(slot))
            .or_else(|| {
                self.0
                    .iter()
                    .enumerate()
                    .filter(|(_, i)| {
                        i.target == target
                            && i.spell == spell
                            && i.slot.is_none()
                            && now.saturating_duration_since(i.at) <= SEAT_WINDOW
                    })
                    .min_by_key(|(_, i)| i.at)
                    .map(|(at, _)| at)
            });
        match found {
            Some(i) => {
                let instance = &mut self.0[i];
                (instance.slot, instance.at) = (Some(slot), now);
                instance.caster
            }
            None => {
                self.0.push(Instance {
                    target,
                    spell,
                    caster: 0,
                    slot: Some(slot),
                    at: now,
                });
                0
            }
        }
    }

    /// The caster of the instance `slot` holds, 0 for none.
    fn caster(&self, target: u64, spell: u32, slot: u8) -> u64 {
        self.instance(target, spell, slot)
            .map_or(0, |i| self.0[i].caster)
    }

    /// The aura left `slot`: its instance goes, and its caster is the answer.
    fn remove(&mut self, target: u64, spell: u32, slot: u8) -> u64 {
        self.instance(target, spell, slot)
            .map_or(0, |i| self.0.swap_remove(i).caster)
    }

    /// Units out of view take their instances with them, and a capture no application seated
    /// inside the window never will be.
    fn prune(&mut self, present: &HashSet<u64>, now: Instant) {
        self.0.retain(|i| {
            present.contains(&i.target)
                && (i.slot.is_some() || now.saturating_duration_since(i.at) <= SEAT_WINDOW)
        });
    }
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
    app.net_handler(SessionEventKind::Disconnected, receive);
    app.net_handler(SessionEventKind::LoggedOut, receive);
    app.add_systems(
        Update,
        feed.in_set(crate::ui_script::UiFeed)
            .after(crate::ui_unit::UnitFeed)
            .run_if(crate::ui_script::ingame_ui_up),
    );
}

fn receive(In(event): In<SessionEvent>, mut events: ResMut<Events>, objects: crate::net::Objects) {
    let health = struck(&event)
        .and_then(|guid| objects.object(guid))
        .and_then(|f| Some((f.unit_health()?, f.unit_max_health()?)));
    match event {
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
        | SessionEvent::LoggedOut => events.0.push(Arrived {
            event,
            health,
            at: Instant::now(),
        }),
        _ => (),
    }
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
}

/// `HIGHGUID_GAMEOBJECT` and `HIGHGUID_PET`, the guids' top halves.
const HIGH_GAMEOBJECT: u64 = 0xF110;
const HIGH_PET: u64 = 0xF140;

impl Describe<'_, '_> {
    fn me(&self) -> u64 {
        self.me.0.unwrap_or(0)
    }

    fn is_player(guid: u64) -> bool {
        guid >> 48 == 0
    }

    fn owner(&self, guid: u64) -> Option<u64> {
        let fields = self.objects.object(guid)?;
        [
            fields.unit_charmed_by(),
            fields.unit_summoned_by(),
            fields.unit_created_by(),
        ]
        .into_iter()
        .flatten()
        .find(|g| *g != 0)
    }

    fn in_party(&self, guid: u64) -> bool {
        self.group.party_slots().any(|m| m.guid == guid)
    }

    fn in_raid(&self, guid: u64) -> bool {
        self.group.raid_rows().any(|g| g == guid)
    }

    fn flags(&self, guid: u64, focus: Option<u64>) -> u32 {
        let me = self.me();
        let owner = self.owner(guid);
        let high = guid >> 48;
        let player_owned = owner.is_some_and(Self::is_player);
        let kind = if Self::is_player(guid) {
            log::TYPE_PLAYER
        } else if high == HIGH_GAMEOBJECT {
            log::TYPE_OBJECT
        } else if high == HIGH_PET
            || (player_owned
                && self
                    .objects
                    .object(guid)
                    .and_then(|f| f.unit_summoned_by())
                    .is_some_and(|g| g != 0))
        {
            log::TYPE_PET
        } else if owner.is_some() {
            log::TYPE_GUARDIAN
        } else {
            log::TYPE_NPC
        };
        let control = if Self::is_player(guid) || player_owned {
            log::CONTROL_PLAYER
        } else {
            log::CONTROL_NPC
        };
        let anchor = if player_owned {
            owner.unwrap_or(guid)
        } else {
            guid
        };
        // `combatlog/Entry.cpp`: the player's own are friendly; a hostile unit is an outsider
        // whatever its group, and a group member that is not hostile is friendly.
        let felt = reaction_flag(self.reaction(guid));
        let grouped = felt != log::REACTION_HOSTILE;
        let affiliation = if anchor == me {
            log::AFFILIATION_MINE
        } else if grouped && self.in_party(anchor) {
            log::AFFILIATION_PARTY
        } else if grouped && self.in_raid(anchor) {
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

    fn unit(&self, guid: u64, focus: Option<u64>) -> Option<Unit> {
        (guid != 0).then(|| {
            let store = self.objects.store(guid);
            let name = crate::ui_chat::combat::unit_name(
                guid,
                store,
                &self.names,
                crate::query_cache::Ask::Read,
            );
            let mark = self.group.raid_target_index(guid);
            Unit {
                guid,
                name,
                flags: self.flags(guid, focus),
                raid_flags: if (1..=8).contains(&mark) {
                    1 << (mark - 1)
                } else {
                    0
                },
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

    /// `SpellAppliesAura` (`aura/Source.cpp`): one of the three effects names an aura.
    fn applies_aura(&self, id: u32) -> bool {
        self.def(id)
            .is_some_and(|d| d.effect_apply_aura.iter().any(|aura| *aura != 0))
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
    let slot = slot.into();
    V::Int(u32::try_from(slot).map_or(
        slot,
        benilla_ui::script::pfui_host::units::power_type_of_slot,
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

const MISS_TYPES: [&str; 12] = [
    "", "MISS", "RESIST", "DODGE", "PARRY", "BLOCK", "EVADE", "IMMUNE", "IMMUNE", "DEFLECT",
    "ABSORB", "REFLECT",
];

struct Emit<'a, 'w, 's> {
    lua: &'a benilla_ui::mlua::Lua,
    d: &'a Describe<'w, 's>,
    focus: Option<u64>,
    predicted: RefCell<Predictions>,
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
                dest_health,
            },
        );
    }

    /// One call of the engine's spell-miss writer (`0x62bab0`), as `SpellMiss_h` logs it
    /// (`combatlog/Miss.cpp`): nothing for no miss or a hidden spell; a damage shield's miss when
    /// the caller flags it, else the spell's or the ranged weapon's.
    fn miss_line(&self, source: u64, dest: u64, spell_id: u32, code: u8, shield: bool) {
        let kind = MISS_TYPES.get(usize::from(code)).copied().unwrap_or("MISS");
        if kind.is_empty() || self.d.hidden(spell_id) {
            return;
        }
        let subevent = if shield {
            "DAMAGE_SHIELD_MISSED"
        } else if self.d.ranged(spell_id) {
            "RANGE_MISSED"
        } else {
            "SPELL_MISSED"
        };
        let mut values = self.d.spell(spell_id).to_vec();
        values.extend([V::Str(kind.into()), flag(false)]);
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
        values.extend([V::Str(kind.into()), flag(false), V::Int(amount)]);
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
) {
    let Some(script) = script else {
        events.0.clear();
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
    };
    let me = d.me();
    // The frame's recasts, `(target, spell, slot)`: `SignalRefreshed`'s list, reported once the
    // units' auras are read.
    let mut refreshes: Vec<(u64, u32, Option<u8>)> = Vec::new();
    for Arrived { event, health, at } in events.0.drain(..) {
        let at = Arrival { health, at };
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
                        let mut values = vec![V::Str(kind.into()), flag(off_hand)];
                        values.extend(amount.map(int));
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
                        // `Drain`: a leech when the caster gains a whole point of it.
                        PeriodicTick::ManaLeech {
                            power,
                            amount,
                            multiplier,
                        } => {
                            if amount == 0 || d.hidden(p.spell_id) {
                                continue;
                            }
                            let extra = (amount as f32 * multiplier) as i64;
                            let mut values = d.spell(p.spell_id).to_vec();
                            values.extend([
                                V::Int(shown(i64::from(amount), power)),
                                power_type(power),
                                V::Int(shown(extra, power)),
                                V::Nil,
                            ]);
                            let subevent = if extra != 0 {
                                "SPELL_PERIODIC_LEECH"
                            } else {
                                "SPELL_PERIODIC_DRAIN"
                            };
                            e.push(subevent, p.caster, p.target, Some(p.spell_id), values);
                        }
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
                values.extend([V::Str("RESIST".into()), flag(false)]);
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
                values.extend([V::Str("IMMUNE".into()), flag(false)]);
                e.push(subevent, o.caster, o.target, Some(o.spell_id), values);
            }
            SessionEvent::PartyKillLog(k) => {
                e.push("PARTY_KILL", k.killer, k.victim, None, Vec::new());
            }
            SessionEvent::SpellInstaKillLog(k) => {
                // `InstakillLog`: the packet names no caster; the cast before it does.
                e.push(
                    "SPELL_INSTAKILL",
                    seen.recent.caster_of(k.spell_id, k.victim, at.at),
                    k.victim,
                    Some(k.spell_id),
                    d.spell(k.spell_id).to_vec(),
                );
            }
            // `SendDispel` (`combatlog/Auras.cpp`): 1.12's dispel messages name no dispelling
            // spell; it is the caster's newest cast at the target with a dispel effect (38, or
            // 108 for a mechanic), and none for a dispel that came from an aura.
            SessionEvent::SpellDispelLog(s) => {
                let prefix = dispel_prefix(&d, &seen.recent, s.caster, s.victim, at.at);
                for removed in s.spell_ids.into_iter().filter(|id| !d.hidden(*id)) {
                    let mut values = prefix.clone();
                    values.extend(d.spell(removed));
                    // `Harmful`: the slot the dispelled aura held before this frame's updates.
                    let harmful = seen.auras.get(&s.victim).is_some_and(|auras| {
                        auras
                            .iter()
                            .any(|&(slot, spell, _)| spell == removed && slot >= 32)
                    });
                    values.push(V::Str(if harmful { "DEBUFF" } else { "BUFF" }.into()));
                    e.push("SPELL_DISPEL", s.caster, s.victim, Some(removed), values);
                }
            }
            SessionEvent::DispelFailed(s) => {
                let prefix = dispel_prefix(&d, &seen.recent, s.caster, s.victim, at.at);
                for kept in s.spell_ids.into_iter().filter(|id| !d.hidden(*id)) {
                    let mut values = prefix.clone();
                    values.extend(d.spell(kept));
                    e.push(
                        "SPELL_DISPEL_FAILED",
                        s.caster,
                        s.victim,
                        Some(kept),
                        values,
                    );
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
                seen.recent.record(caster, spell_id, &hits, at.at);
                // `HandleSpellGo` (`aura/Source.cpp`): an aura-applying cast is captured for
                // each unit it hit, or for the caster when the packet lists none; a totem's cast
                // is its owner's. A cast on an instance already there is a refresh.
                if caster != 0 && d.applies_aura(spell_id) {
                    let from = d.totem_owner(caster).unwrap_or(caster);
                    let own = [caster];
                    let landed: &[u64] = if hits.is_empty() { &own } else { &hits };
                    for &unit in landed.iter().take(16) {
                        let Some(slot) = seen.sources.cast(unit, spell_id, from, at.at) else {
                            continue;
                        };
                        match refreshes
                            .iter_mut()
                            .find(|(u, s, _)| (*u, *s) == (unit, spell_id))
                        {
                            Some(known) => known.2 = known.2.or(slot),
                            None => refreshes.push((unit, spell_id, slot)),
                        }
                    }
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
                seen.auras.clear();
                seen.sources = Sources::default();
                seen.recent = RecentCasts::default();
                refreshes.clear();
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
    deaths_and_auras(&e, &d, seen, now);
    // `FlushRefreshes`: a recast is reported when the unit still holds the aura, in the slot the
    // instance was seated in if that still holds the spell, else wherever it is now.
    for (unit, spell, slot) in refreshes {
        let Some(auras) = seen.auras.get(&unit) else {
            continue;
        };
        let holds = |slot: u8| auras.iter().any(|&(s, id, _)| s == slot && id == spell);
        let Some(slot) = slot
            .filter(|slot| holds(*slot))
            .or_else(|| auras.iter().find(|a| a.1 == spell).map(|a| a.0))
        else {
            continue;
        };
        if d.logs_aura(spell) {
            let mut values = d.spell(spell).to_vec();
            values.push(V::Str(if slot < 32 { "BUFF" } else { "DEBUFF" }.into()));
            let caster = seen.sources.caster(unit, spell, slot);
            e.push("SPELL_AURA_REFRESH", caster, unit, Some(spell), values);
        }
    }
    let mut predicted = e.predicted.into_inner();
    predicted.retain(|_, p| now.duration_since(p.at) <= PREDICTED_STALE);
    seen.predicted = predicted;
}

/// A dispel entry's spell prefix: the cast that dispelled, when one was seen and is not hidden,
/// else spell 0 with no name, as a damage shield's.
fn dispel_prefix(
    d: &Describe,
    recent: &RecentCasts,
    caster: u64,
    target: u64,
    now: Instant,
) -> Vec<V> {
    recent
        .by_effect(caster, target, now, |spell| {
            d.def(spell)
                .is_some_and(|def| def.effects.contains(&38) || def.effects.contains(&108))
        })
        .filter(|spell| !d.hidden(*spell))
        .map_or_else(
            || vec![int(0), V::Nil, int(1)],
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

/// `SPELL_EFFECT_*` ids whose execute log names the event.
const RESURRECT: [u32; 2] = [18, 113];
const SUMMON: [u32; 12] = [28, 41, 42, 56, 73, 74, 87, 88, 89, 90, 97, 112];
const CREATE: [u32; 6] = [50, 76, 104, 105, 106, 107];

fn execute(e: &Emit, d: &Describe, caster: u64, spell: u32, effect: u32, entry: ExecuteLog) {
    let prefix = d.spell(spell).to_vec();
    match entry {
        ExecuteLog::PowerDrain {
            target,
            amount,
            power,
            multiplier,
        } => {
            let mut values = prefix;
            values.extend([
                int(amount),
                power_type(power),
                V::Int((amount as f32 * multiplier) as i64),
                V::Nil,
            ]);
            let subevent = if multiplier > 0.0 {
                "SPELL_LEECH"
            } else {
                "SPELL_DRAIN"
            };
            e.push(subevent, caster, target, Some(spell), values);
        }
        ExecuteLog::ExtraAttacks { target, count } => {
            let mut values = prefix;
            values.push(int(count));
            e.push("SPELL_EXTRA_ATTACKS", caster, target, Some(spell), values);
        }
        ExecuteLog::InterruptCast { target, spell_id } => {
            let mut values = prefix;
            values.extend(d.spell(spell_id));
            e.push("SPELL_INTERRUPT", caster, target, Some(spell), values);
        }
        ExecuteLog::DurabilityDamage {
            target,
            item_entry,
            slot,
        } => {
            if slot < 0 {
                e.push(
                    "SPELL_DURABILITY_DAMAGE_ALL",
                    caster,
                    target,
                    Some(spell),
                    prefix,
                );
            } else {
                let mut values = prefix;
                values.extend([V::Int(i64::from(item_entry)), V::Nil]);
                e.push(
                    "SPELL_DURABILITY_DAMAGE",
                    caster,
                    target,
                    Some(spell),
                    values,
                );
            }
        }
        ExecuteLog::Target { target } => {
            let subevent = if RESURRECT.contains(&effect) {
                "SPELL_RESURRECT"
            } else if SUMMON.contains(&effect) {
                "SPELL_SUMMON"
            } else if CREATE.contains(&effect) {
                "SPELL_CREATE"
            } else {
                return;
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

/// One unit's auras, `(slot, spell, stacks)` in slot order.
type Auras = [(u8, u32, u8)];

/// What changed between two reads of a unit's auras, as `(subevent, slot, spell, stacks)`: a slot
/// holding a new spell applied it, the same spell with another stack count changed its dose (the
/// only two that carry the stacks), and a slot that lost its spell removed it.
fn aura_changes(before: &Auras, now: &Auras) -> Vec<(&'static str, u8, u32, Option<u8>)> {
    let at = |list: &Auras, slot: u8| {
        list.iter()
            .find(|(s, ..)| *s == slot)
            .map(|&(_, spell, stacks)| (spell, stacks))
    };
    let mut out = Vec::new();
    for &(slot, spell, stacks) in now {
        match at(before, slot) {
            Some((old, old_stacks)) if old == spell => {
                if stacks > old_stacks {
                    out.push(("SPELL_AURA_APPLIED_DOSE", slot, spell, Some(stacks)));
                } else if stacks < old_stacks {
                    out.push(("SPELL_AURA_REMOVED_DOSE", slot, spell, Some(stacks)));
                }
            }
            _ => out.push(("SPELL_AURA_APPLIED", slot, spell, None)),
        }
    }
    for &(slot, spell, _) in before {
        if at(now, slot).is_none_or(|(s, _)| s != spell) {
            out.push(("SPELL_AURA_REMOVED", slot, spell, None));
        }
    }
    out
}

/// The frame's deaths (a unit whose health fell to 0: `UNIT_DIED`, or `UNIT_DESTROYED` for one a
/// player summoned) and aura changes by slot (`SPELL_AURA_APPLIED` / `_REMOVED` /
/// `_APPLIED_DOSE` / `_REMOVED_DOSE`), each from the caster its instance was captured with
/// (`OnAuraChange`, `combatlog/Auras.cpp`).
fn deaths_and_auras(e: &Emit, d: &Describe, seen: &mut Seen, at: Instant) {
    let mut present = HashSet::new();
    for (guid, _, fields) in d.objects.iter() {
        if guid >> 48 == HIGH_GAMEOBJECT || fields.unit_max_health().is_none_or(|m| m == 0) {
            continue;
        }
        present.insert(guid);
        let alive = fields.unit_health().is_some_and(|h| h > 0);
        if let Some(was) = seen.alive.insert(guid, alive) {
            if was && !alive {
                let summoned = d.owner(guid).is_some_and(Describe::is_player);
                let subevent = if summoned && !Describe::is_player(guid) {
                    "UNIT_DESTROYED"
                } else {
                    "UNIT_DIED"
                };
                e.push(subevent, 0, guid, None, Vec::new());
            }
        }
        let now: Vec<(u8, u32, u8)> = fields
            .unit_auras()
            .filter(|a| a.spell_id != 0)
            .map(|a| (a.slot, a.spell_id, a.stacks))
            .collect();
        let before = seen.auras.get(&guid);
        // Nearly every unit on nearly every frame: nothing moved, nothing to say.
        if before == Some(&now) {
            continue;
        }
        let Some(before) = before else {
            // A unit's first sight: its auras are seated without a line, so a later recast
            // finds its instance.
            for &(slot, spell, _) in now.iter().filter(|a| d.applies_aura(a.1)) {
                seen.sources.seat(guid, spell, slot, at);
            }
            seen.auras.insert(guid, now);
            continue;
        };
        for (subevent, slot, spell, dose) in aura_changes(before, &now) {
            // The instance moves whether or not its line is written.
            let (caster, logged) = match subevent {
                "SPELL_AURA_APPLIED" => (
                    if d.applies_aura(spell) {
                        seen.sources.seat(guid, spell, slot, at)
                    } else {
                        0
                    },
                    d.logs_aura(spell),
                ),
                // No loss is written for a dead unit (`0x62b480`).
                "SPELL_AURA_REMOVED" => (
                    seen.sources.remove(guid, spell, slot),
                    d.logs_aura(spell) && alive,
                ),
                _ => (
                    seen.sources.caster(guid, spell, slot),
                    d.logs_aura_stacks(spell),
                ),
            };
            if !logged {
                continue;
            }
            let mut values = d.spell(spell).to_vec();
            values.push(V::Str(if slot < 32 { "BUFF" } else { "DEBUFF" }.into()));
            values.extend(dose.map(int));
            e.push(subevent, caster, guid, Some(spell), values);
        }
        seen.auras.insert(guid, now);
    }
    seen.alive.retain(|g, _| present.contains(g));
    seen.auras.retain(|g, _| present.contains(g));
    seen.sources.prune(&present, at);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Aura::Source`: a cast's capture is seated by the aura's arrival, two casters' captures
    /// in cast order, and a recast refreshes its own instance.
    #[test]
    fn an_aura_is_bound_to_the_cast_that_applied_it() {
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        let mut sources = Sources::default();
        // Two warlocks' Corruption (172) on one mob: two captures, seated first cast first.
        assert_eq!(sources.cast(9, 172, 1, ms(0)), None);
        assert_eq!(sources.cast(9, 172, 2, ms(50)), None);
        assert_eq!(sources.seat(9, 172, 32, ms(100)), 1);
        assert_eq!(sources.seat(9, 172, 33, ms(100)), 2);
        assert_eq!(sources.caster(9, 172, 33), 2);
        // The second warlock's recast refreshes the instance in slot 33; nothing new waits.
        assert_eq!(sources.cast(9, 172, 2, ms(5000)), Some(Some(33)));
        assert_eq!(sources.0.len(), 2);
        // Each loss names its own caster.
        assert_eq!(sources.remove(9, 172, 32), 1);
        assert_eq!(sources.remove(9, 172, 33), 2);
        assert!(sources.0.is_empty());
    }

    /// An aura no cast named has no caster until a cast adopts its lone instance; a capture
    /// past the seat window is not the one an arriving aura belongs to.
    #[test]
    fn an_unnamed_aura_is_adopted_by_a_recast_and_a_stale_capture_seats_nothing() {
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        let mut sources = Sources::default();
        // Seen at first sight: no caster.
        assert_eq!(sources.seat(9, 1126, 0, ms(0)), 0);
        // The recast adopts it, a refresh in its slot.
        assert_eq!(sources.cast(9, 1126, 4, ms(100)), Some(Some(0)));
        assert_eq!(sources.caster(9, 1126, 0), 4);
        // A cast whose aura never came (immune at the effect) leaves a capture; the same
        // spell arriving four seconds later, from a cast out of sight, is not its aura.
        assert_eq!(sources.cast(8, 339, 5, ms(0)), None);
        assert_eq!(sources.seat(8, 339, 32, ms(4000)), 0);
        // Another spell arriving in a seated slot replaces what was there.
        assert_eq!(sources.seat(9, 467, 0, ms(200)), 0);
        assert_eq!(sources.caster(9, 1126, 0), 0);
        // A unit out of view takes its instances along; so does the window a waiting capture.
        let present: HashSet<u64> = [9].into();
        sources.prune(&present, ms(9000));
        assert!(sources.0.iter().all(|i| i.target == 9 && i.slot.is_some()));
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

    /// ClassicAPI's `Predicted`: a tick's second message counts its first, a changed field is a
    /// fresh snapshot, and a field already at 0 keeps the health the messages left for the
    /// killing blow.
    #[test]
    fn overkill_counts_the_ticks_earlier_messages_and_the_kill() {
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
        // The next tick's field counts them: a fresh snapshot.
        assert_eq!(
            overkill(&mut table, 7, Some((250, 1000)), t, 50),
            (0, Some(250))
        );
        // The kill: the field reads 0 when the killing blow's message comes.
        assert_eq!(
            overkill(&mut table, 7, Some((0, 1000)), t, 500),
            (300, Some(200))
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

    #[test]
    fn a_hidden_or_unseen_health_has_no_overkill_and_a_stale_prediction_starts_over() {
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
        let later = t + PREDICTED_STALE + Duration::from_millis(1);
        assert_eq!(
            overkill(&mut table, 9, Some((400, 1000)), later, 300),
            (0, Some(400)),
            "the same field after two seconds is a new reading"
        );
        // A stale reading is no kill either.
        let last = later + PREDICTED_STALE + Duration::from_millis(1);
        assert_eq!(
            overkill(&mut table, 9, Some((0, 1000)), last, 50),
            (50, Some(0))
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

    /// A slot's new spell applies, its lost one is removed, the same spell with more or fewer
    /// stacks changes its dose, and a spell replaced in its slot is both; nothing else speaks.
    #[test]
    fn aura_changes_name_what_moved_by_slot() {
        let before = [(0, 1126, 1), (1, 21562, 1), (32, 589, 2), (33, 172, 1)];
        assert!(aura_changes(&before, &before).is_empty());
        let now = [(0, 1126, 1), (2, 467, 1), (32, 589, 3), (33, 980, 1)];
        assert_eq!(
            aura_changes(&before, &now),
            [
                ("SPELL_AURA_APPLIED", 2, 467, None),
                ("SPELL_AURA_APPLIED_DOSE", 32, 589, Some(3)),
                ("SPELL_AURA_APPLIED", 33, 980, None),
                ("SPELL_AURA_REMOVED", 1, 21562, None),
                ("SPELL_AURA_REMOVED", 33, 172, None),
            ]
        );
        assert_eq!(
            aura_changes(&now, &before)[1],
            ("SPELL_AURA_REMOVED_DOSE", 32, 589, Some(2))
        );
        assert_eq!(
            aura_changes(&[], &[(0, 1126, 1)]),
            [("SPELL_AURA_APPLIED", 0, 1126, None)]
        );
    }
}
