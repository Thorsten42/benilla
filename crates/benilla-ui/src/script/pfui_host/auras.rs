//! The modern aura projection, with real descriptor slots kept separately from stock DTOs.
//!
//! Follows ClassicAPI's `aura/Api.cpp`, `aura/Data.cpp`, `aura/Delta.cpp`.

use crate::script::{AuraState, Model};
use mlua::{Lua, MultiValue, Table, Value};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Aura {
    /// The actual zero-based UNIT_FIELD_AURA slot; never the display-list position.
    pub slot: u8,
    pub state: AuraState,
    /// Unknown until a corresponding cast was observed.
    pub source_guid: Option<u64>,
    /// DBC mechanics and the descriptor's active aura effects, supplied by the host.
    pub crowd_control: bool,
    /// Every effect of the spell targets its caster alone, so the unit wearing it cast it.
    pub self_only: bool,
    /// One of the spell's effects applies an aura, which a player who knows it could cast.
    pub applies_aura: bool,
    /// The spell's active immunity effects, which can keep an interrupt or silence off its wearer.
    pub immunities: Vec<super::interrupts::Immunity>,
}

/// An aura's group in the order the modern getters list them: the player's or their pet's, then
/// what the player could apply, then the rest. Slot order holds within each group.
fn aura_rank(aura: &Aura, wearer: u64, units: &crate::script::UnitGuids, known: bool) -> u8 {
    let caster = aura
        .source_guid
        .or(aura.self_only.then_some(wearer))
        .unwrap_or(0);
    if is_ours(caster, units) {
        0
    } else if aura.applies_aura && known {
        1
    } else {
        2
    }
}

fn is_ours(caster: u64, units: &crate::script::UnitGuids) -> bool {
    caster != 0 && (caster == units.player || caster == units.pet)
}

#[derive(Default)]
struct Extras {
    by_guid: HashMap<u64, Vec<Aura>>,
    /// Each player aura's last expiry by `(slot, spell)`, with the full duration it had when that
    /// expiry was first read.
    player_spans: HashMap<(u8, u32), (f64, f64)>,
    /// Each unit's aura instances by slot: the spell the slot held and the ID it was given
    /// (ClassicAPI's `aura/Instance.cpp`).
    instances: HashMap<u64, HashMap<u8, (u32, u32)>>,
    /// Each unit's instance changes since the last `UNIT_AURA_DELTA`.
    pending: HashMap<u64, Delta>,
    /// The last instance ID given out; IDs start at 1.
    last_instance: u32,
    /// What `Aura::Source` says of each unit's slots, as the host last published it.
    sources: HashMap<u64, HashMap<u8, Source>>,
}

/// ClassicAPI's `Aura::Source::Get` for one descriptor slot: the instance the slot holds, its
/// caster, and its applied duration and expiry in `GetTime` seconds (both 0 for an aura with no
/// time, or one whose expiry already passed).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Source {
    pub spell: u32,
    pub caster: u64,
    pub duration: f64,
    pub expires: f64,
}

/// `ResolveTiming` (`aura/Data.cpp`): the caster from the slot's source; another unit's timing
/// from it too, both 0 when it has none. The player's timing is the server's duration packet,
/// which no source overrides.
fn attribute(aura: &mut Aura, source: Option<&Source>, player: bool) {
    let source = source.filter(|s| s.spell == aura.state.spell_id);
    aura.source_guid = source.map(|s| s.caster).filter(|c| *c != 0);
    if !player {
        let (duration, expires) = source.map_or((0.0, 0.0), |s| (s.duration, s.expires));
        aura.state.duration = duration;
        aura.state.expiration_time = expires;
    }
}

/// ClassicAPI's aura instance IDs (`aura/Instance.cpp`): a slot's record follows its aura. A new
/// spell in the slot ends the old instance and starts one with a fresh ID; the same aura with new
/// stacks or timing keeps its ID. Run by a getter too, off the slots it reads, so an ID stands from
/// the first read on; what a sync changes waits in [`Extras::pending`] for the frame's
/// `UNIT_AURA_DELTA`. A unit's first sight is news (`full`) from the feed, not from a getter, whose
/// caller is reading the auras right now.
fn sync_instances(extras: &mut Extras, guid: u64, auras: &[Aura], news: bool) {
    let first = !extras.instances.contains_key(&guid);
    let mut old = extras.instances.remove(&guid).unwrap_or_default();
    let pending = extras.pending.entry(guid).or_default();
    if first && news {
        *pending = Delta {
            full: true,
            ..Delta::default()
        };
    }
    let mut new = HashMap::with_capacity(auras.len());
    for aura in auras {
        let spell = aura.state.spell_id;
        let id = match old.get(&aura.slot) {
            Some(&(held, id)) if held == spell => {
                old.remove(&aura.slot);
                id
            }
            _ => {
                extras.last_instance = extras.last_instance.wrapping_add(1).max(1);
                if !first {
                    pending.add(extras.last_instance);
                }
                extras.last_instance
            }
        };
        new.insert(aura.slot, (spell, id));
    }
    for (_, id) in old.into_values() {
        pending.remove(id);
    }
    extras.instances.insert(guid, new);
}

/// Forgets a unit whose list went away: one seen again is given new IDs.
fn forget_instances(extras: &mut Extras, guid: u64) {
    if let Some(old) = extras.instances.remove(&guid) {
        let pending = extras.pending.entry(guid).or_default();
        for (_, id) in old.into_values() {
            pending.remove(id);
        }
    }
}

/// The feed's half of an update: the instances of `auras` whose stacks or timing moved since the
/// feed before it.
fn note_updates(extras: &mut Extras, guid: u64, auras: &[Aura]) {
    let (Some(previous), Some(held)) = (extras.by_guid.get(&guid), extras.instances.get(&guid))
    else {
        return;
    };
    let pending = extras.pending.entry(guid).or_default();
    for aura in auras {
        let moved = previous.iter().any(|old| {
            old.slot == aura.slot
                && old.state.spell_id == aura.state.spell_id
                && (old.state.count != aura.state.count
                    || old.state.duration != aura.state.duration
                    || old.state.expiration_time != aura.state.expiration_time)
        });
        if let (true, Some(&(_, id))) = (moved, held.get(&aura.slot)) {
            pending.update(id);
        }
    }
}

/// One unit's aura change as ClassicAPI's `UNIT_AURA_DELTA` reports it (`aura/Delta.cpp`).
#[derive(Default)]
struct Delta {
    /// The unit was seen for the first time: its IDs are news, and the lists stay empty.
    full: bool,
    added: Vec<u32>,
    updated: Vec<u32>,
    removed: Vec<u32>,
}

impl Delta {
    fn is_empty(&self) -> bool {
        !self.full && self.added.is_empty() && self.updated.is_empty() && self.removed.is_empty()
    }

    fn add(&mut self, id: u32) {
        if !self.full {
            self.added.push(id);
        }
    }

    /// An added aura is not also reported as updated.
    fn update(&mut self, id: u32) {
        if !self.full && !self.added.contains(&id) && !self.updated.contains(&id) {
            self.updated.push(id);
        }
    }

    /// An aura added and removed before the event is never reported.
    fn remove(&mut self, id: u32) {
        if self.full {
            return;
        }
        if let Some(at) = self.added.iter().position(|added| *added == id) {
            self.added.remove(at);
            return;
        }
        self.updated.retain(|updated| *updated != id);
        self.removed.push(id);
    }
}

/// ClassicAPI's `UNIT_AURA_DELTA(unitTarget, updateInfo)`, retail's UNIT_AURA payload under its own
/// name: once per token naming the unit, then to the frames that registered its GUID. The payload
/// carries instance IDs only (`isFullUpdate`, `addedAuraInstanceIDs`, `updatedAuraInstanceIDs`,
/// `removedAuraInstanceIDs`, each list nil when empty); a handler reads the auras by ID.
fn raise_delta(lua: &Lua, guid: u64, delta: Delta) {
    if !delta.is_empty() {
        super::run_hosted(lua, move |lua| {
            let _ = fire_delta(lua, guid, &delta);
        });
    }
}

/// [`raise_delta`]'s walks.
fn fire_delta(lua: &Lua, guid: u64, delta: &Delta) -> mlua::Result<()> {
    let info = lua.create_table()?;
    info.set("isFullUpdate", delta.full)?;
    for (key, ids) in [
        ("addedAuraInstanceIDs", &delta.added),
        ("updatedAuraInstanceIDs", &delta.updated),
        ("removedAuraInstanceIDs", &delta.removed),
    ] {
        if !ids.is_empty() {
            info.set(key, lua.create_sequence_from(ids.iter().copied())?)?;
        }
    }
    // ClassicAPI's `Unit::Signal::FireValues`: each token, then the GUID listeners.
    for token in super::units::event_tokens(lua, guid) {
        let unit = Value::String(lua.create_string(token)?);
        super::fire_pfui_values(
            lua,
            "UNIT_AURA_DELTA",
            vec![unit, Value::Table(info.clone())],
        );
    }
    super::guid_events::signal_values(lua, "UNIT_AURA_DELTA", guid, vec![Value::Table(info)]);
    Ok(())
}

/// The instance ID of the aura in `slot` on `guid`, while it holds `spell`.
fn instance_id(lua: &Lua, guid: u64, slot: u8, spell: u32) -> Option<u32> {
    let extras = lua.app_data_ref::<Extras>()?;
    let &(held, id) = extras.instances.get(&guid)?.get(&slot)?;
    (held == spell).then_some(id)
}

/// The aura on `token` whose instance ID is `id`, with the player's timing read as the getters
/// read it.
pub(crate) fn by_instance(lua: &Lua, token: &str, id: u32) -> Option<Aura> {
    let guid = unit_guid(lua, token)?;
    if !worn(lua, guid).1 {
        return None;
    }
    let slot = {
        let extras = lua.app_data_ref::<Extras>()?;
        extras
            .instances
            .get(&guid)?
            .iter()
            .find(|(_, &(_, held))| held == id)
            .map(|(&slot, _)| slot)?
    };
    self::slot(lua, token, i64::from(slot))
}

/// Whether `token` names a unit whose auras the layer holds, the DLL's live object
/// (`Game::ResolveUnitToken`); a member out of view has none.
pub(crate) fn held(lua: &Lua, token: &str) -> bool {
    unit_guid(lua, token).is_some_and(|guid| worn(lua, guid).1)
}

/// Whether `filter` selects `aura` on `token`, by the list's own rules; a filter naming neither
/// HELPFUL nor HARMFUL accepts both.
pub(crate) fn selects(lua: &Lua, token: &str, aura: &Aura, filter: &str) -> bool {
    list(lua, token, Some(filter))
        .iter()
        .any(|a| a.slot == aura.slot && a.state.spell_id == aura.state.spell_id)
}

/// A player aura's timing as the getters answer it. The stock player list carries none: the
/// expiry is the duration packet's stamp, read through the lent host as `GetPlayerBuffTimeLeft`
/// reads it ([`crate::script::PlayerBuffExpiry`]), and the packet carries only the time left, so
/// the full duration is what was left when a new expiry was first read (the application's packet,
/// unless the first read came later). An observed cast's duration stays.
fn player_timing(lua: &Lua, mut aura: Aura) -> Aura {
    // An aura that lasts until cancelled has no time, whatever its slot's last stamp says
    // (`PlayerBuffUntilCancelled`).
    if aura.state.until_cancelled {
        aura.state.duration = 0.0;
        aura.state.expiration_time = 0.0;
        return aura;
    }
    let expiry =
        crate::script::live::ask(lua, &crate::script::PlayerBuffExpiry { slot: aura.slot })
            .unwrap_or(aura.state.expiration_time);
    if expiry <= 0.0 {
        return aura;
    }
    let now = super::now(lua);
    let key = (aura.slot, aura.state.spell_id);
    // The host joins two clocks at each read, so one stamp's reads differ by a rounding error; the
    // first read stands for them all, as the DLL's tick does.
    let (expiry, duration) = {
        let Some(mut extras) = lua.app_data_mut::<Extras>() else {
            return aura;
        };
        match extras.player_spans.get(&key) {
            Some(&(seen, duration)) if (seen - expiry).abs() < 0.01 => (seen, duration),
            _ => {
                let duration = (expiry - now).max(0.0);
                extras.player_spans.insert(key, (expiry, duration));
                (expiry, duration)
            }
        }
    };
    aura.state.expiration_time = expiry;
    if aura.state.duration <= 0.0 {
        aura.state.duration = duration;
    }
    aura
}

/// The stock aura feed owns roster fallback even after a member or pet leaves object range.
pub fn has_group_alias(lua: &Lua, guid: u64) -> bool {
    lua.app_data_ref::<Model>().is_some_and(|model| {
        let units = &model.unit_guids;
        units
            .party
            .iter()
            .chain(&units.party_pets)
            .chain(&units.raid)
            .chain(&units.raid_pets)
            .any(|candidate| *candidate == guid && guid != 0)
    })
}

/// The host's word on `guid`'s slots from `Aura::Source` (the combat log's instance table), each
/// frame it changes: the getters read each slot's caster and timing from it. An aura it changes
/// is a `UNIT_AURA`, as the attribution arrives after the descriptor that listed the aura.
pub fn set_sources(lua: &Lua, guid: u64, sources: HashMap<u8, Source>) {
    let player = lua
        .app_data_ref::<Model>()
        .is_some_and(|m| m.unit_guids.player == guid);
    let mut changed = false;
    {
        let Some(mut extras) = lua.app_data_mut::<Extras>() else {
            return;
        };
        if let Some(auras) = extras.by_guid.get_mut(&guid) {
            for aura in auras.iter_mut() {
                let before = aura.clone();
                attribute(aura, sources.get(&aura.slot), player);
                changed |= *aura != before;
            }
        }
        if sources.is_empty() {
            extras.sources.remove(&guid);
        } else {
            extras.sources.insert(guid, sources);
        }
    }
    if changed {
        crate::script::pfui_host::fire_unit_event(lua, "UNIT_AURA", guid, Vec::new());
    }
}

/// Each of `guid`'s slots' caster as the host last published it from `Aura::Source`, as
/// `Aura::Source::CastersForSlots` gives the combat log file's `COMBATANT_INFO`.
pub fn source_casters(lua: &Lua, guid: u64) -> HashMap<u8, u64> {
    lua.app_data_ref::<Extras>()
        .and_then(|e| {
            e.sources
                .get(&guid)
                .map(|s| s.iter().map(|(slot, src)| (*slot, src.caster)).collect())
        })
        .unwrap_or_default()
}

/// Feed before UNIT_AURA dispatch. The host supplies raw slots, including out-of-range roster slots.
pub fn set_auras(lua: &Lua, guid: u64, mut auras: Option<Vec<Aura>>) {
    let player = lua
        .app_data_ref::<Model>()
        .is_some_and(|m| m.unit_guids.player == guid);
    if let (Some(incoming), Some(extras)) = (&mut auras, lua.app_data_ref::<Extras>()) {
        let sources = extras.sources.get(&guid);
        for aura in incoming {
            attribute(aura, sources.and_then(|s| s.get(&aura.slot)), player);
            if let Some(old) = extras.by_guid.get(&guid).and_then(|list| {
                list.iter()
                    .find(|old| old.slot == aura.slot && old.state.spell_id == aura.state.spell_id)
            }) {
                // Joining the two clocks can introduce sub-millisecond rounding drift.
                if (aura.state.duration - old.state.duration).abs() < 0.001 {
                    aura.state.duration = old.state.duration;
                }
                if (aura.state.expiration_time - old.state.expiration_time).abs() < 0.001 {
                    aura.state.expiration_time = old.state.expiration_time;
                }
            }
        }
    }
    // Legacy UnitBuff/UnitDebuff on GUID/focus aliases read this same live list.
    if let Some(mut model) = lua.app_data_mut::<Model>() {
        if guid != model.unit_guids.player {
            match &auras {
                Some(auras) => {
                    let list: Vec<_> = auras.iter().map(|a| a.state.clone()).collect();
                    model.unit_auras.insert(guid, list.into());
                }
                None => {
                    model.unit_auras.remove(&guid);
                }
            }
        }
    }
    let (changed, timing_changed, delta) = if let Some(mut extras) = lua.app_data_mut::<Extras>() {
        let changed = extras.by_guid.get(&guid) != auras.as_ref();
        let timing_changed = player
            && auras
                .as_ref()
                .zip(extras.by_guid.get(&guid))
                .is_some_and(|(incoming, previous)| {
                    incoming.iter().any(|aura| {
                        previous.iter().any(|old| {
                            old.slot == aura.slot
                                && old.state.spell_id == aura.state.spell_id
                                && (old.state.duration != aura.state.duration
                                    || old.state.expiration_time != aura.state.expiration_time)
                        })
                    })
                });
        if let Some(auras) = auras {
            sync_instances(&mut extras, guid, &auras, true);
            note_updates(&mut extras, guid, &auras);
            extras.by_guid.insert(guid, auras);
        } else {
            forget_instances(&mut extras, guid);
            extras.by_guid.remove(&guid);
        }
        let delta = extras.pending.remove(&guid).unwrap_or_default();
        (changed, timing_changed, delta)
    } else {
        (false, false, Delta::default())
    };
    if changed {
        // Stock PLAYER_AURAS_CHANGED deliberately ignores countdown-only refreshes.
        if timing_changed {
            crate::script::pfui_host::fire_unit_event(lua, "UNIT_AURA", guid, Vec::new());
        } else {
            crate::script::pfui_host::fire_custom_token_walks(lua, "UNIT_AURA", guid, Vec::new());
        }
    }
    raise_delta(lua, guid, delta);
}

/// The auras of the unit `.0` as of the call, as `UnitBuff` finds them: ClassicAPI's getters walk
/// the unit's descriptor, or the group record of a member out of view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitAurasQuery(pub u64);

/// [`UnitAurasQuery`]'s answer, each aura with no caster and no timing.
#[derive(Clone, Debug, PartialEq)]
pub enum Worn {
    /// The unit's object.
    Object(Vec<Aura>),
    /// No object: a group record's, none without one. They have no instance IDs.
    Record(Vec<Aura>),
}

impl crate::script::live::LiveQuery for UnitAurasQuery {
    type Answer = Worn;
}

/// The auras `guid` wears now and whether its object is in view: the host's at the call, with
/// each slot's caster and timing from its source; the feed's rows where no host is lent.
fn worn(lua: &Lua, guid: u64) -> (Vec<Aura>, bool) {
    let live = crate::script::live::ask(lua, &UnitAurasQuery(guid));
    let player = lua
        .app_data_ref::<Model>()
        .is_some_and(|m| m.unit_guids.player == guid);
    let Some(mut extras) = lua.app_data_mut::<Extras>() else {
        return (Vec::new(), false);
    };
    let (mut auras, object) = match live {
        Some(Worn::Object(auras)) => (auras, true),
        Some(Worn::Record(auras)) => (auras, false),
        None => {
            let fed = extras.by_guid.get(&guid).cloned();
            let object = fed.is_some();
            return (fed.unwrap_or_default(), object);
        }
    };
    let sources = extras.sources.get(&guid);
    for aura in &mut auras {
        attribute(aura, sources.and_then(|s| s.get(&aura.slot)), player);
    }
    if object {
        sync_instances(&mut extras, guid, &auras, false);
    }
    (auras, object)
}

/// The GUID `token` names, itself a GUID string or any unit token; none for no unit.
pub fn unit_guid(lua: &Lua, token: &str) -> Option<u64> {
    super::units::guid(lua, token).ok().flatten()
}

/// `Data::HoldsCancelable` (`aura/Data.cpp`): whether the unit wears an aura of `spell` in a slot that
/// can be cancelled.
pub fn holds_cancelable(lua: &Lua, guid: u64, spell: u32) -> bool {
    worn(lua, guid)
        .0
        .iter()
        .any(|aura| aura.state.spell_id == spell && aura.state.cancelable)
}

/// The auras a unit wears, by GUID.
pub(crate) fn of_guid(lua: &Lua, guid: u64) -> Vec<Aura> {
    worn(lua, guid).0
}

/// `Data::ParseFilter` (`aura/Data.cpp`): the range words, and the match words, a later one
/// overriding an earlier; any case, split at `|`, spaces and tabs.
#[derive(Clone, Copy, Default)]
struct ParsedFilter {
    helpful: bool,
    harmful: bool,
    rule: Rule,
}

/// `Data::Match`: each `None` is "any".
#[derive(Clone, Copy, Default)]
struct Rule {
    /// `PLAYER`: cast by the player or a unit the player owns; `!PLAYER` the opposite.
    caster: Option<bool>,
    /// `RAID`: the raid verdict (`IsRaidAura`); `!RAID` drops the test.
    raid: bool,
    /// `CANCELABLE` / `NOT_CANCELABLE` and their negations: the slot's cancelable flag.
    cancelable: Option<bool>,
    /// `DISPELLABLE`: a Magic, Curse, Disease or Poison aura.
    dispel: Option<bool>,
    crowd_control: Option<bool>,
}

impl ParsedFilter {
    fn parse(filter: &str) -> Self {
        let mut out = Self::default();
        for word in filter.split(['|', ' ', '\t']).filter(|w| !w.is_empty()) {
            let (negate, word) = match word.strip_prefix('!') {
                Some(rest) => (true, rest),
                None => (false, word),
            };
            // A leading `!` on HELPFUL or HARMFUL means nothing for a range.
            match word.to_ascii_uppercase().as_str() {
                "HELPFUL" => out.helpful = true,
                "HARMFUL" => out.harmful = true,
                "PLAYER" => out.rule.caster = Some(!negate),
                "RAID" => out.rule.raid = !negate,
                "CANCELABLE" => out.rule.cancelable = Some(!negate),
                "NOT_CANCELABLE" => out.rule.cancelable = Some(negate),
                "DISPELLABLE" => out.rule.dispel = Some(!negate),
                "CROWD_CONTROL" => out.rule.crowd_control = Some(!negate),
                _ => {}
            }
        }
        out
    }
}

/// What ClassicAPI's aura data reads of the player's and the pet's knowledge, asked at the call
/// (`aura/Data.cpp`): the spell's raid verdict on its polarity (`IsRaidAura`, the engine's
/// `0x4b3870` for a buff, `0x4b3920` for a debuff's dispel type), whether the player or the pet
/// knows it and one of its effects applies an aura (`CanApplyAura`), and whether a buff's dispel
/// type is one the player's or pet's spells remove from an enemy and it is no passive, channeled
/// or area aura (`IsStealable` short of its attack test).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuraKnowledgeQuery {
    pub spell: u32,
    pub helpful: bool,
}

/// [`AuraKnowledgeQuery`]'s answer; all false with no host or no spell row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AuraKnowledge {
    pub raid: bool,
    pub can_apply: bool,
    pub stealable: bool,
}

impl crate::script::live::LiveQuery for AuraKnowledgeQuery {
    type Answer = AuraKnowledge;
}

fn knowledge(lua: &Lua, aura: &Aura) -> AuraKnowledge {
    crate::script::live::ask(
        lua,
        &AuraKnowledgeQuery {
            spell: aura.state.spell_id,
            helpful: aura.state.helpful,
        },
    )
    .unwrap_or_default()
}

/// The display flags `ResolveDisplay` adds to an aura on `unit`: its knowledge, with
/// `IsStealable`'s last leg, the player can attack the unit.
fn display(lua: &Lua, unit: &str, aura: &Aura) -> AuraKnowledge {
    let mut known = knowledge(lua, aura);
    if known.stealable {
        let player = lua
            .app_data_ref::<Model>()
            .map_or(0, |model| model.unit_guids.player);
        let target = unit_guid(lua, unit).unwrap_or(0);
        let attack = crate::script::unit::RelationQuery::CanAttack(player, target);
        known.stealable = player != 0
            && target != 0
            && matches!(
                crate::script::live::ask(lua, &attack),
                Some(crate::script::unit::RelationAnswer::Flag(Some(true)))
            );
    }
    known
}

pub(crate) fn list(lua: &Lua, token: &str, filter: Option<&str>) -> Vec<Aura> {
    let Some(guid) = unit_guid(lua, token) else {
        return Vec::new();
    };
    let auras = worn(lua, guid).0;
    let model = lua.app_data_ref::<Model>().expect("model");
    let player = guid == model.unit_guids.player;
    let parsed = ParsedFilter::parse(filter.unwrap_or("HELPFUL"));
    let harmful = parsed.harmful || !parsed.helpful;
    let helpful = parsed.helpful || !parsed.harmful;
    let rule = parsed.rule;
    let mut result: Vec<_> = auras
        .iter()
        .filter(|aura| {
            let state = &aura.state;
            if (state.helpful && !helpful) || (!state.helpful && !harmful) {
                return false;
            }
            let ours = aura_rank(aura, guid, &model.unit_guids, false) == 0;
            let dispellable = state
                .debuff_type
                .as_deref()
                .is_some_and(|ty| matches!(ty, "Magic" | "Curse" | "Disease" | "Poison"));
            rule.caster.is_none_or(|want| want == ours)
                && rule.dispel.is_none_or(|want| want == dispellable)
                && rule
                    .crowd_control
                    .is_none_or(|want| want == aura.crowd_control)
                && rule.cancelable.is_none_or(|want| want == state.cancelable)
                && (!rule.raid || knowledge(lua, aura).raid)
        })
        .cloned()
        .collect();
    // Each polarity by group, then descriptor order, ordinary harmful slots before overflow slots.
    result.sort_by_cached_key(|aura| {
        let known = super::units::knows_spell(lua, aura.state.spell_id);
        (
            !aura.state.helpful,
            aura_rank(aura, guid, &model.unit_guids, known),
            !aura.state.helpful && aura.slot < 32,
            aura.slot,
        )
    });
    drop(model);
    if player {
        result = result
            .into_iter()
            .map(|aura| player_timing(lua, aura))
            .collect();
    }
    result
}

/// The player's harmful auras' descriptor slots, in `UnitDebuff`'s order: the key of ClassicAPI's
/// loss-of-control entries (`lossofcontrol/Info.cpp`).
pub fn player_harmful_slots(lua: &Lua) -> Vec<u8> {
    list(lua, "player", Some("HARMFUL"))
        .iter()
        .map(|aura| aura.slot)
        .collect()
}

fn slot(lua: &Lua, token: &str, slot: i64) -> Option<Aura> {
    let guid = unit_guid(lua, token)?;
    let aura = worn(lua, guid)
        .0
        .into_iter()
        .find(|aura| i64::from(aura.slot) == slot)?;
    let player = lua
        .app_data_ref::<Model>()
        .is_some_and(|model| model.unit_guids.player == guid);
    Some(if player {
        player_timing(lua, aura)
    } else {
        aura
    })
}

fn source(lua: &Lua, aura: &Aura) -> Option<String> {
    super::units::token_from_guid(lua, aura.source_guid?)
}

/// The tuple's `castByPlayer`: any player cast it (a zero high word), 4.3.4's `UnitAura`.
fn cast_by_player(aura: &Aura) -> bool {
    aura.source_guid
        .is_some_and(|guid| guid != 0 && guid >> 48 == 0)
}

/// The table's `isFromPlayerOrPlayerPet`: any player or a pet (`HIGHGUID_PET`) cast it.
fn from_player_or_pet(aura: &Aura) -> bool {
    cast_by_player(aura) || aura.source_guid.is_some_and(|guid| guid >> 48 == 0xf140)
}

/// The instance ID of `aura` as `unit` wears it.
fn aura_instance(lua: &Lua, unit: &str, aura: &Aura) -> Option<u32> {
    instance_id(lua, unit_guid(lua, unit)?, aura.slot, aura.state.spell_id)
}

fn data(lua: &Lua, unit: &str, aura: Option<Aura>) -> mlua::Result<Option<Table>> {
    let Some(aura) = aura else { return Ok(None) };
    let state = &aura.state;
    let known = display(lua, unit, &aura);
    // `BuildTable` (`aura/Data.cpp`): strings are "" when missing (`SetFieldString`); the
    // caster's token and GUID and the instance ID are left out when unknown.
    let table = lua.create_table()?;
    table.set("name", state.name.as_deref().unwrap_or(""))?;
    table.set("icon", state.icon.as_deref().unwrap_or(""))?;
    table.set("applications", state.count)?;
    table.set("spellId", state.spell_id)?;
    table.set("dispelName", state.debuff_type.as_deref().unwrap_or(""))?;
    table.set("isHelpful", state.helpful)?;
    table.set("isHarmful", !state.helpful)?;
    table.set("duration", state.duration)?;
    table.set("expirationTime", state.expiration_time)?;
    table.set("sourceUnit", source(lua, &aura))?;
    table.set(
        "sourceGUID",
        aura.source_guid
            .filter(|guid| *guid != 0)
            .map(|guid| format!("0x{guid:016X}")),
    )?;
    table.set("auraInstanceID", aura_instance(lua, unit, &aura))?;
    table.set("timeMod", 1)?;
    table.set("isFromPlayerOrPlayerPet", from_player_or_pet(&aura))?;
    table.set("canApplyAura", known.can_apply)?;
    // 3.80.2's halves of the RAID filter: a debuff the player can dispel, and that or a buff
    // the player can cast.
    let dispel = !state.helpful && known.raid;
    table.set("isRaid", if state.helpful { known.raid } else { dispel })?;
    table.set("canActivePlayerDispel", dispel)?;
    table.set("isStealable", known.stealable)?;
    for name in [
        "isBossAura",
        "isNameplateOnly",
        "nameplateShowAll",
        "nameplateShowPersonal",
    ] {
        table.set(name, false)?;
    }
    Ok(Some(table))
}

fn tuple(lua: &Lua, unit: &str, aura: Option<Aura>) -> mlua::Result<MultiValue> {
    let Some(aura) = aura else {
        return Ok(MultiValue::from_vec(vec![Value::Nil]));
    };
    let id = aura_instance(lua, unit, &aura);
    let known = display(lua, unit, &aura);
    let string = |text: Option<&str>| -> mlua::Result<Value> {
        match text {
            Some(text) => Ok(Value::String(lua.create_string(text)?)),
            None => Ok(Value::Nil),
        }
    };
    let state = &aura.state;
    // `PushPositional` (`aura/Data.cpp`): name, icon and dispel type "" when missing, the source
    // nil.
    Ok(MultiValue::from_vec(vec![
        string(Some(state.name.as_deref().unwrap_or("")))?,
        string(Some(state.icon.as_deref().unwrap_or("")))?,
        Value::Integer(i64::from(state.count)),
        string(Some(state.debuff_type.as_deref().unwrap_or("")))?,
        Value::Number(state.duration),
        Value::Number(state.expiration_time),
        string(source(lua, &aura).as_deref())?,
        Value::Boolean(known.stealable),
        Value::Boolean(false),
        Value::Integer(i64::from(state.spell_id)),
        Value::Boolean(known.can_apply),
        Value::Boolean(false),
        Value::Boolean(cast_by_player(&aura)),
        Value::Boolean(false),
        Value::Number(1.0),
        // ClassicAPI's 16th value: the aura's instance ID, nil where the table has none.
        id.map_or(Value::Nil, |id| Value::Integer(i64::from(id))),
    ]))
}

/// A by-index getter's filter with its one range (ClassicAPI's `ParsedFilter::Range`): HARMFUL
/// only when the filter names it without HELPFUL, else HELPFUL, where a listing with neither
/// takes both.
fn ranged(filter: Option<&str>) -> String {
    let tokens = || {
        filter
            .unwrap_or_default()
            .split(['|', ' ', '\t'])
            .filter(|token| !token.is_empty())
    };
    let is = |token: &str, name: &str| {
        token
            .strip_prefix('!')
            .unwrap_or(token)
            .eq_ignore_ascii_case(name)
    };
    let names = |name: &str| tokens().any(|token| is(token, name));
    let mut kept: Vec<&str> = if names("HARMFUL") && !names("HELPFUL") {
        tokens().collect()
    } else {
        tokens().filter(|token| !is(token, "HARMFUL")).collect()
    };
    if !names("HARMFUL") && !names("HELPFUL") {
        kept.push("HELPFUL");
    }
    kept.join("|")
}

/// `ArgUnit` / `ArgOptString` (`aura/Api.cpp`): a string, or a number as its text; anything
/// else is none.
fn arg_string(lua: &Lua, value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.to_string_lossy()),
        Value::Integer(_) | Value::Number(_) => lua
            .coerce_string(value.clone())
            .ok()
            .flatten()
            .map(|text| text.to_string_lossy()),
        _ => None,
    }
}

/// `ArgInt`: a number or a numeric string, truncated; anything else is 0.
fn arg_int(lua: &Lua, value: &Value) -> i64 {
    match value {
        Value::Integer(n) => *n,
        Value::Number(_) | Value::String(_) => lua
            .coerce_number(value.clone())
            .ok()
            .flatten()
            .map_or(0, |n| n as i32 as i64),
        _ => 0,
    }
}

/// The by-index getters' common head: nil for a unit that is no string or an index below 1,
/// else the `index`-th aura `filter` selects.
fn nth(
    lua: &Lua,
    unit: &Value,
    index: &Value,
    filter: impl FnOnce() -> String,
) -> Option<(String, Aura)> {
    let unit = arg_string(lua, unit)?;
    let index = usize::try_from(arg_int(lua, index)).ok()?.checked_sub(1)?;
    let aura = list(lua, &unit, Some(&filter())).get(index).cloned()?;
    Some((unit, aura))
}

fn nil() -> MultiValue {
    MultiValue::from_vec(vec![Value::Nil])
}

/// `GetAuraDispelTypeColor`'s fallback rows, the `DEBUFF_TYPE_*_COLOR` entries of
/// ClassicAPI's `ui/ColorData.h` as AARRGGBB.
const DISPEL_COLORS: [(&str, u32); 7] = [
    ("DEBUFF_TYPE_MAGIC_COLOR", 0xff00_81ff),
    ("DEBUFF_TYPE_POISON_COLOR", 0xff7b_c700),
    ("DEBUFF_TYPE_CURSE_COLOR", 0xff9f_06e4),
    ("DEBUFF_TYPE_BLEED_COLOR", 0xffb8_000f),
    ("DEBUFF_TYPE_DISEASE_COLOR", 0xfff1_6a09),
    ("DEBUFF_TYPE_NONE_COLOR", 0xffcc_0000),
    ("DEBUFF_TYPE_ENRAGE_COLOR", 0xffff_8c00),
];

/// `Script_GetAuraDispelTypeColor`: the global `DEBUFF_TYPE_<TYPE>_COLOR` when it is a table
/// (ClassicAPI's `Util/Color.lua` publishes them as ColorMixins), else a plain `{r, g, b, a}`
/// from the embedded row, else the NONE row's.
fn dispel_color(lua: &Lua, kind: Option<String>) -> mlua::Result<Table> {
    let tag = match kind.as_deref() {
        Some(kind) if !kind.is_empty() => {
            // The DLL copies at most 45 bytes of the type into its 64-byte tag.
            let upper: String = kind
                .bytes()
                .take(45)
                .map(|b| b.to_ascii_uppercase() as char)
                .collect();
            format!("DEBUFF_TYPE_{upper}_COLOR")
        }
        _ => "DEBUFF_TYPE_NONE_COLOR".to_owned(),
    };
    if let Value::Table(color) = lua.globals().raw_get::<Value>(tag.as_str())? {
        return Ok(color);
    }
    let argb = DISPEL_COLORS
        .iter()
        .find(|(name, _)| *name == tag)
        .or(DISPEL_COLORS
            .iter()
            .find(|(name, _)| *name == "DEBUFF_TYPE_NONE_COLOR"))
        .map_or(0, |(_, argb)| *argb);
    let channel = |shift: u32| f64::from((argb >> shift) & 0xff) / 255.0;
    let color = lua.create_table()?;
    color.set("r", channel(16))?;
    color.set("g", channel(8))?;
    color.set("b", channel(0))?;
    color.set("a", channel(24))?;
    Ok(color)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Extras::default());
    let api = lua.create_table()?;
    // `Script_GetAuraDataByIndex` / `Script_UnitAura`: arguments are read softly (`ArgUnit`,
    // `ArgInt`, `ArgOptString`), a bad one answers nil.
    api.set(
        "GetAuraDataByIndex",
        lua.create_function(|lua, (unit, index, filter): (Value, Value, Value)| {
            let filter = arg_string(lua, &filter);
            match nth(lua, &unit, &index, || ranged(filter.as_deref())) {
                Some((unit, aura)) => data(lua, &unit, Some(aura)),
                None => Ok(None),
            }
        })?,
    )?;
    api.set(
        "UnitAura",
        lua.create_function(|lua, (unit, index, filter): (Value, Value, Value)| {
            let filter = arg_string(lua, &filter);
            match nth(lua, &unit, &index, || ranged(filter.as_deref())) {
                Some((unit, aura)) => tuple(lua, &unit, Some(aura)),
                None => Ok(nil()),
            }
        })?,
    )?;
    // `UnitBuff` / `UnitDebuff`: `UnitAura` with the range locked; the filter's other words
    // still select.
    for (name, range) in [("UnitBuff", "HELPFUL"), ("UnitDebuff", "HARMFUL")] {
        api.set(
            name,
            lua.create_function(move |lua, (unit, index, filter): (Value, Value, Value)| {
                let filter = arg_string(lua, &filter);
                match nth(lua, &unit, &index, || forced(filter.as_deref(), range)) {
                    Some((unit, aura)) => tuple(lua, &unit, Some(aura)),
                    None => Ok(nil()),
                }
            })?,
        )?;
    }
    // `PushAuraBySlot`: a unit string and a number slot, else nil.
    let by_slot = |lua: &Lua, unit: &Value, id: &Value| -> Option<(String, Aura)> {
        let unit = arg_string(lua, unit)?;
        if !matches!(id, Value::Integer(_) | Value::Number(_))
            && lua.coerce_number(id.clone()).ok().flatten().is_none()
        {
            return None;
        }
        let aura = slot(lua, &unit, arg_int(lua, id))?;
        Some((unit, aura))
    };
    api.set(
        "GetAuraDataBySlot",
        lua.create_function(move |lua, (unit, id): (Value, Value)| {
            match by_slot(lua, &unit, &id) {
                Some((unit, aura)) => data(lua, &unit, Some(aura)),
                None => Ok(None),
            }
        })?,
    )?;
    api.set(
        "UnitAuraBySlot",
        lua.create_function(move |lua, (unit, id): (Value, Value)| {
            match by_slot(lua, &unit, &id) {
                Some((unit, aura)) => tuple(lua, &unit, Some(aura)),
                None => Ok(nil()),
            }
        })?,
    )?;
    // `Script_GetAuraDataBySpellName`: the first aura of that exact name; the filter's range
    // narrows the search only when it names one (`NamesRange`), its match words always apply.
    api.set(
        "GetAuraDataBySpellName",
        lua.create_function(|lua, (unit, name, filter): (Value, Value, Value)| {
            let (Some(unit), Some(name)) = (arg_string(lua, &unit), arg_string(lua, &name)) else {
                return Ok(None);
            };
            if name.is_empty() {
                return Ok(None);
            }
            let filter = arg_string(lua, &filter).unwrap_or_default();
            let parsed = ParsedFilter::parse(&filter);
            let filter = if parsed.helpful || parsed.harmful {
                ranged(Some(&filter))
            } else {
                format!("HELPFUL|HARMFUL|{filter}")
            };
            let aura = list(lua, &unit, Some(&filter))
                .into_iter()
                .find(|aura| aura.state.name.as_deref() == Some(&name));
            data(lua, &unit, aura)
        })?,
    )?;
    // `Script_GetAuraSlots`: the token is the 1-based ordinal to resume at (`start + n + 1`),
    // nil when the batch reached the end; with a table fifth, the slots go into it (`t.n = n`,
    // the stale tail cleared) and the call returns the token and `n`.
    api.set(
        "GetAuraSlots",
        lua.create_function(
            |lua, (unit, filter, max, token, output): (Value, Value, Value, Value, Value)| {
                let filter = arg_string(lua, &filter);
                let auras = arg_string(lua, &unit)
                    .map(|unit| list(lua, &unit, Some(&ranged(filter.as_deref()))))
                    .unwrap_or_default();
                let max = arg_int(lua, &max);
                let token = arg_int(lua, &token);
                let start = usize::try_from(token - 1).unwrap_or(0).min(auras.len());
                let mut count = auras.len() - start;
                if max > 0 {
                    count = count.min(max as usize);
                }
                let next = if start + count < auras.len() {
                    Value::Integer((start + count + 1) as i64)
                } else {
                    Value::Nil
                };
                let batch = &auras[start..start + count];
                if let Value::Table(output) = output {
                    for (index, aura) in batch.iter().enumerate() {
                        output.raw_set(index + 1, aura.slot)?;
                    }
                    // `ClearArrayFrom`: every entry after the batch up to the first nil.
                    let mut index = batch.len() + 1;
                    while !output.raw_get::<Value>(index)?.is_nil() {
                        output.raw_set(index, Value::Nil)?;
                        index += 1;
                    }
                    output.raw_set("n", batch.len())?;
                    return Ok(MultiValue::from_vec(vec![
                        next,
                        Value::Integer(batch.len() as i64),
                    ]));
                }
                let mut values = vec![next];
                values.extend(
                    batch
                        .iter()
                        .map(|aura| Value::Integer(i64::from(aura.slot))),
                );
                Ok(MultiValue::from_vec(values))
            },
        )?,
    )?;
    // The aura with that instance ID, or nil; with `buf`, its fields go into that table (cleared
    // of any this aura lacks), which is returned.
    api.set(
        "GetAuraDataByAuraInstanceID",
        lua.create_function(
            |lua, (unit, id, buf): (String, Option<f64>, Option<Table>)| {
                // A number past the ID's 32 bits names no aura.
                let aura = id
                    .filter(|id| (0.0..=f64::from(u32::MAX)).contains(id))
                    .and_then(|id| by_instance(lua, &unit, id as u32));
                let Some(table) = data(lua, &unit, aura)? else {
                    return Ok(Value::Nil);
                };
                let Some(buf) = buf else {
                    return Ok(Value::Table(table));
                };
                let keys: Vec<Value> = buf
                    .pairs::<Value, Value>()
                    .filter_map(|pair| pair.ok().map(|(key, _)| key))
                    .collect();
                for key in keys {
                    buf.raw_set(key, Value::Nil)?;
                }
                for pair in table.pairs::<Value, Value>() {
                    let (key, value) = pair?;
                    buf.raw_set(key, value)?;
                }
                Ok(Value::Table(buf))
            },
        )?,
    )?;
    // True when no aura on the unit has the ID, or the filter does not select it.
    api.set(
        "IsAuraFilteredOutByInstanceID",
        lua.create_function(
            |lua, (unit, id, filter): (String, Option<u32>, Option<String>)| {
                Ok(id
                    .and_then(|id| by_instance(lua, &unit, id))
                    .is_none_or(|aura| {
                        !selects(lua, &unit, &aura, filter.as_deref().unwrap_or(""))
                    }))
            },
        )?,
    )?;
    api.set(
        "GetAuraDispelTypeColor",
        lua.create_function(|lua, kind: Value| dispel_color(lua, arg_string(lua, &kind)))?,
    )?;
    lua.globals().set("C_UnitAuras", api)?;
    lua.globals().set(
        "CancelUnitBuff",
        lua.create_function(
            |lua, (unit, index, filter): (Value, Value, Option<String>)| {
                let index = match index {
                    Value::Integer(n) => Some(n),
                    Value::Number(n) => Some(n as i64),
                    Value::String(s) => s.to_str()?.trim().parse::<f64>().ok().map(|n| n as i64),
                    _ => None,
                };
                let (Value::String(unit), Some(index)) = (unit, index) else {
                    return Err(mlua::Error::runtime(
                        "Usage: CancelUnitBuff(\"unit\", index[, \"filter\"])",
                    ));
                };
                cancel_unit_buff(lua, &unit.to_str()?, index, filter.as_deref())
            },
        )?,
    )
}

/// `CancelUnitBuff` (`aura/Api.cpp`, 4.3.4's `Script_CancelUnitBuff`): the player's own aura
/// at `index` in the getters' order for `filter`, cancelled when its slot is cancelable or its
/// spell is a channel's, the DLL's gate; any other unit does nothing.
fn cancel_unit_buff(lua: &Lua, unit: &str, index: i64, filter: Option<&str>) -> mlua::Result<()> {
    let player = lua
        .app_data_ref::<Model>()
        .map_or(0, |m| m.unit_guids.player);
    if player == 0 || unit_guid(lua, unit) != Some(player) {
        return Ok(());
    }
    let Some(aura) = index
        .checked_sub(1)
        .and_then(|i| usize::try_from(i).ok())
        .and_then(|i| list(lua, unit, Some(&ranged(filter))).get(i).cloned())
    else {
        return Ok(());
    };
    if aura.state.cancelable || aura.state.channeled {
        crate::script::aura::cancel_aura(lua, aura.state.spell_id)?;
    }
    Ok(())
}

/// `filter` with its range replaced by `range`, as `UnitBuff` and `UnitDebuff` lock it.
fn forced(filter: Option<&str>, range: &str) -> String {
    let mut kept: Vec<&str> = filter
        .unwrap_or("")
        .split(['|', ' ', '\t'])
        .filter(|token| !token.is_empty())
        .filter(|token| {
            let bare = token.strip_prefix('!').unwrap_or(token);
            !bare.eq_ignore_ascii_case("HELPFUL") && !bare.eq_ignore_ascii_case("HARMFUL")
        })
        .collect();
    kept.insert(0, range);
    kept.join("|")
}

/// Registry key of the spell catalog's row check, `fn(id) -> bool`, which the cancel reads.
const SPELL_ROW: &str = "benilla.pfui.spell_row";

/// ClassicAPI's `C_Spell.CancelSpellByID(spellID)` (`spell/Cancel.cpp`): a number, truncated;
/// anything else does nothing. `has_row` answers whether `Spell.dbc` holds an id.
pub fn install_spell_cancel(
    lua: &Lua,
    has_row: impl Fn(u32) -> bool + 'static,
) -> mlua::Result<()> {
    lua.set_named_registry_value(
        SPELL_ROW,
        lua.create_function(move |_, id: u32| Ok(has_row(id)))?,
    )?;
    let api: Table = lua.globals().get("C_Spell")?;
    api.set(
        "CancelSpellByID",
        lua.create_function(|lua, spell: Value| {
            let id = match spell {
                Value::Integer(_) | Value::Number(_) | Value::String(_) => {
                    lua.coerce_number(spell)?
                }
                _ => None,
            };
            match id.map(f64::trunc) {
                Some(id) if id >= 1.0 && id <= f64::from(u32::MAX) => {
                    cancel_player_spell(lua, id as u32)
                }
                _ => Ok(()),
            }
        })?,
    )
}

/// ClassicAPI's `SendCancel` (`spell/Cancel.cpp`): `CMSG_CANCEL_AURA` straight away for a spell
/// id with a `Spell.dbc` row, without the stock buff button's cancelable gate; the server
/// refuses what it will not cancel.
pub fn cancel_player_spell(lua: &Lua, spell: u32) -> mlua::Result<()> {
    let has_row = lua
        .named_registry_value::<Option<mlua::Function>>(SPELL_ROW)?
        .map_or(Ok(false), |f| f.call::<bool>(spell))?;
    if !has_row {
        return Ok(());
    }
    crate::script::aura::cancel_aura(lua, spell)
}
