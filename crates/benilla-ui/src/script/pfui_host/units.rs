//! Additional unit metadata belongs to the extension, separate from the stock token resolver.
//!
//! Follows ClassicAPI's `unit/Power.cpp`, `unit/Flags.cpp`, `unit/Range.cpp`, `unit/Identity.cpp`,
//! `unit/CreatureType.cpp`, `unit/Level.cpp`, `unit/Pet.cpp`, `unit/SubName.cpp`, `unit/State.cpp`,
//! `unit/Sheath.cpp`, `unit/ShapeshiftForm.cpp`, `spell/Info.cpp`, `group/Info.cpp`,
//! `combatlog/BossCreatures.cpp`.

use super::own_globals;
use super::unit_position::{UnitCombatReachQuery, UnitPositionQuery};
use crate::script::live::{ask, LiveQuery};
use crate::script::{Model, UnitState};
use mlua::{Lua, Value};
use std::collections::{BTreeSet, HashMap};

#[path = "encounter.rs"]
pub mod encounter;
#[path = "focus.rs"]
pub(super) mod focus;
pub use focus::FocusMemory;

#[derive(Default)]
struct Metadata {
    creatures: HashMap<u64, u32>,
    traits: HashMap<u64, Traits>,
    known_spells: BTreeSet<u32>,
    powers: HashMap<u64, Power>,
    states: HashMap<u64, UnitState>,
    targets: HashMap<u64, u64>,
    focus: Option<u64>,
    restored_focus_pending: bool,
    raw: HashMap<u64, RawUnit>,
    /// The active player's `MOVEMENTFLAGS`, for `IsSwimming`.
    player_move_flags: u32,
    /// The units last reported in view, `None` until the first feed seeds it.
    in_view: Option<std::collections::HashSet<u64>>,
    /// The units of `boss1`..`boss5`, in order ([`focus::resolve`]).
    bosses: Vec<u64>,
    /// The creature IDs addons named bosses (`C_InstanceEncounter`), in the order added.
    boss_creatures: Vec<u32>,
}

/// The character that enters the world, from its row of the character list.
struct Selected {
    guid: u64,
    level: u32,
}

/// Tell a fresh VM which character it loads for: `"player"`'s GUID and level until the player is
/// in the world.
pub fn select_character(lua: &Lua, guid: u64, level: u32) {
    lua.set_app_data(Selected { guid, level });
}

/// `UnitLevel("player")` while addons load: the player has no object yet, and the character's own
/// level answers, as its name, race and class do. The stock client answers 0.
pub(crate) fn level_before_the_object(lua: &Lua, token: Option<&str>) -> Option<i64> {
    if !token?.eq_ignore_ascii_case("player") {
        return None;
    }
    let level = lua.app_data_ref::<Selected>()?.level;
    let in_world = crate::script::unit::read_object(lua, "player", |u, _| u.has_object);
    let layer = lua.app_data_ref::<Model>()?.classicapi;
    (layer && in_world != Some(true)).then_some(i64::from(level))
}

/// Attach before installing the extension in a fresh VM. Only the owning session shares it.
pub fn retain_focus(lua: &Lua, memory: FocusMemory) {
    lua.set_app_data(memory);
}

/// The focus unit's guid, when one is kept.
pub(super) fn focus_guid(lua: &Lua) -> Option<u64> {
    focus::retained(lua)
}

pub fn clear_focus(lua: &Lua) {
    if lua.app_data_ref::<Metadata>().is_some() {
        focus::focus(lua, None);
    }
}

/// ClassicAPI's `UNIT_TARGETABLE_CHANGED` queue (`unit/Targetable.cpp`): each unit whose
/// `UNIT_FLAG_NOT_SELECTABLE` flipped since the last drain, once, in the order of its first flip.
#[derive(Default)]
struct TargetableFlips(Vec<u64>);

/// `Targetable.cpp`'s `OnFlags`: `UNIT_FLAG_NOT_SELECTABLE` flipped on `guid`. A unit that gained
/// it is forgotten first (3.80.2's `0x1405DEBB0`): no longer the target or the focus. Then, in both
/// directions, the unit is queued for the next frame's drain ([`targetable_frame`]).
///
/// Deviation: the last-target slot is not zeroed and the soft targets are not re-picked at once.
/// Reason: benilla keeps the last-target pair in the app's target state, out of the layer's reach,
/// and the soft targets are picked anew every frame from the units in view.
pub fn targetable_changed(lua: &Lua, guid: u64, gained: bool) {
    if guid == 0 {
        return;
    }
    if gained {
        if super::soft_targets::selection_guid(lua) == guid {
            super::soft_targets::request(lua, None, super::soft_targets::Why::Chosen);
        }
        if lua.app_data_ref::<Metadata>().is_some() && focus::retained(lua) == Some(guid) {
            focus::focus(lua, None);
        }
    }
    super::session::with(lua, |flips: &mut TargetableFlips| {
        if !flips.0.contains(&guid) {
            flips.0.push(guid);
        }
    });
}

/// `Targetable.cpp`'s `OnFrameTick`: each queued unit fires `UNIT_TARGETABLE_CHANGED` once per
/// token naming it now, the token alone as its payload. A handler's flip waits for the next drain.
pub fn targetable_frame(lua: &Lua) {
    let fire = super::session::with(lua, |flips: &mut TargetableFlips| {
        std::mem::take(&mut flips.0)
    });
    for guid in fire {
        super::fire_unit_event(lua, "UNIT_TARGETABLE_CHANGED", guid, Vec::new());
    }
}

/// Announce a restored focus after the owning interface and its live snapshot are ready.
pub fn announce_restored_focus(lua: &Lua) {
    focus::announce_restore(lua);
}

/// Values from the engine's creature-type resolver and UNIT_CREATED_BY_SPELL descriptor, and
/// ClassicAPI's `OwnerGuid` (`unit/Pet.cpp`): `UNIT_FIELD_CHARMEDBY`, else `UNIT_FIELD_CREATEDBY`,
/// else 0.
#[derive(Clone, Copy, Default)]
pub struct Traits {
    pub creature_type: u32,
    pub created_by_spell: u32,
    pub minion_owner: u64,
}

pub fn set_traits(lua: &Lua, units: impl IntoIterator<Item = (u64, Traits)>) {
    if let Some(mut metadata) = lua.app_data_mut::<Metadata>() {
        metadata.traits = units.into_iter().collect();
    }
}

/// The descriptor fields [`raw_unit`] reads of the unit held under the guid as of the call, `None`
/// for none held.
///
/// An engine event runs its handlers as its packet lands, ahead of the frame's feed of
/// [`Metadata`], so this and its kin below ask the lent host; the feed's rows answer where none is.
#[derive(Clone, Copy, Debug)]
pub struct RawUnitQuery(pub u64);

impl LiveQuery for RawUnitQuery {
    type Answer = Option<RawUnit>;
}

/// The powers of the unit held under the guid as of the call.
#[derive(Clone, Copy, Debug)]
pub struct PowerQuery(pub u64);

impl LiveQuery for PowerQuery {
    type Answer = Option<Power>;
}

/// The [`Traits`] of the unit held under the guid as of the call.
#[derive(Clone, Copy, Debug)]
pub struct TraitsQuery(pub u64);

impl LiveQuery for TraitsQuery {
    type Answer = Option<Traits>;
}

/// The creature template of the unit held under the guid as of the call.
#[derive(Clone, Copy, Debug)]
pub struct CreatureEntryQuery(pub u64);

impl LiveQuery for CreatureEntryQuery {
    type Answer = Option<u32>;
}

/// The movement flags (`MOVEMENTFLAGS`) of the unit held under the guid as of the call.
#[derive(Clone, Copy, Debug)]
pub struct MoveFlagsQuery(pub u64);

impl LiveQuery for MoveFlagsQuery {
    type Answer = Option<u32>;
}

/// The held unit the raid mark (1 to 8) is on as of the call.
#[derive(Clone, Copy, Debug)]
pub struct MarkedUnitQuery(pub u8);

impl LiveQuery for MarkedUnitQuery {
    type Answer = Option<u64>;
}

#[derive(Clone)]
pub struct RawUnit {
    pub health: Option<u32>,
    pub form: u8,
    pub mount_display: u32,
    /// `UNIT_FIELD_BYTES_2` byte 0, the sheath state: 0 put away, 1 melee, 2 ranged.
    pub sheath: u8,
    /// `UNIT_FIELD_BYTES_1` byte 3 bit `0x2`: stealthed.
    pub stealthed: bool,
    /// `UNIT_FIELD_BYTES_1` byte 0, the stand state: 0 standing, 1 sitting, 3 sleeping, 7 dead.
    pub stand_state: u8,
    /// `UNIT_FIELD_CHANNEL_SPELL` and `UNIT_FIELD_CHANNEL_OBJECT`: the channel and what it is at.
    pub channel_spell: u32,
    pub channel_object: u64,
    /// Each aura slot's spell, 0 for a slot not populated (`AURAFLAGS` clear).
    pub auras: Vec<u32>,
    pub applications: Vec<u8>,
}

/// The active player's guid, 0 before the world entry.
pub fn player_guid(lua: &Lua) -> u64 {
    lua.app_data_ref::<Model>()
        .map_or(0, |model| model.unit_guids.player)
}

/// ClassicAPI's `PlayerGuid()` (`unit/Identity.cpp`), who `"player"` is at any time: the active
/// player, else the character the world is entered with, known before any addon loads; 0 with
/// neither. The stock resolver answers nobody until the player is in the world.
pub fn own_guid(lua: &Lua) -> u64 {
    let active = lua.app_data_ref::<Model>().and_then(|model| {
        crate::script::unit::guid_of(lua, &model, "player")
            .ok()
            .flatten()
    });
    active
        .filter(|guid| *guid != 0)
        .or_else(|| Some(lua.app_data_ref::<Selected>()?.guid))
        .unwrap_or(0)
}

/// The player's own descriptor fields ([`raw_unit`]), for the mount, sheath and stealth helpers.
pub fn player_raw(lua: &Lua) -> Option<RawUnit> {
    raw_unit(lua, player_guid(lua))
}

/// The active player's form byte (`UNIT_FIELD_BYTES_1` byte 2) as it stands at the call, as
/// ClassicAPI's `ReadCurrentForm` reads the descriptor; `None` with no active player held.
#[derive(Clone, Copy, Debug)]
pub struct PlayerFormQuery;

impl LiveQuery for PlayerFormQuery {
    type Answer = Option<u8>;
}

/// The active player's form byte: the host's, else the feed's copy.
pub(crate) fn player_form(lua: &Lua) -> Option<u8> {
    match ask(lua, &PlayerFormQuery) {
        Some(form) => form,
        None => player_raw(lua).map(|unit| unit.form),
    }
}

/// The units the feed reported whose name `matches`, for a search by name.
pub(crate) fn named_units(lua: &Lua, matches: impl Fn(&str) -> bool) -> Vec<u64> {
    lua.app_data_ref::<Metadata>()
        .map(|metadata| {
            metadata
                .states
                .iter()
                .filter(|(_, state)| state.exists && state.name.as_deref().is_some_and(&matches))
                .map(|(guid, _)| *guid)
                .collect()
        })
        .unwrap_or_default()
}

/// The active player's `MOVEMENTFLAGS` now, which `IsSwimming` reads.
pub fn set_player_move_flags(lua: &Lua, flags: u32) {
    if let Some(mut metadata) = lua.app_data_mut::<Metadata>() {
        metadata.player_move_flags = flags;
    }
}

/// Every unit in view, as the object table holds it now. A unit that entered or left since the
/// last feed fires ClassicAPI's `UNIT_VISIBILITY_CHANGED: unitTarget, isVisible`
/// (`unit/VisibilityEvent.cpp`): once per token naming it, then to the frames that registered its
/// GUID. The first feed of a VM only seeds what is in view.
pub fn set_raw_units(lua: &Lua, units: impl IntoIterator<Item = (u64, RawUnit)>) {
    let mounted: bool;
    let changed: Vec<(u64, bool)> = {
        let Some(mut metadata) = lua.app_data_mut::<Metadata>() else {
            return;
        };
        let player = lua
            .app_data_ref::<Model>()
            .map_or(0, |model| model.unit_guids.player);
        let mount_before = metadata.raw.get(&player).map(|unit| unit.mount_display);
        metadata.raw = units.into_iter().collect();
        let mount_after = metadata.raw.get(&player).map(|unit| unit.mount_display);
        mounted = matches!((mount_before, mount_after), (Some(a), Some(b)) if a != b);
        let now: std::collections::HashSet<u64> = metadata.raw.keys().copied().collect();
        let changed = match &metadata.in_view {
            None => Vec::new(),
            Some(before) => {
                let mut changed: Vec<(u64, bool)> = now
                    .difference(before)
                    .map(|guid| (*guid, true))
                    .chain(before.difference(&now).map(|guid| (*guid, false)))
                    .collect();
                changed.sort_unstable();
                changed
            }
        };
        metadata.in_view = Some(now);
        changed
    };
    for (guid, visible) in changed {
        crate::script::pfui_host::fire_unit_event(
            lua,
            "UNIT_VISIBILITY_CHANGED",
            guid,
            vec![crate::script::ScriptValue::Bool(visible)],
        );
    }
    // ClassicAPI's `player/MountDisplay.cpp`: the player's UNIT_FIELD_MOUNTDISPLAYID changed
    // (mounted, dismounted or another mount), after the engine's own handling.
    if mounted {
        crate::script::pfui_host::fire_pfui_event(lua, "PLAYER_MOUNT_DISPLAY_CHANGED", Vec::new());
    }
}

pub fn set_unit_states(lua: &Lua, states: impl IntoIterator<Item = (u64, UnitState, u64)>) {
    focus::feed_states(lua, states);
    super::pvp_flag::observe(lua);
}

/// The unit `TargetByName` would find by `name`: the start of a unit's name, all of it with
/// `exact`, any case. A full match wins over a partial one; among equals, the lowest guid.
pub(super) fn guid_by_name(lua: &Lua, name: &str, exact: bool) -> Option<u64> {
    let wanted = name.to_lowercase();
    let metadata = lua.app_data_ref::<Metadata>()?;
    metadata
        .states
        .iter()
        .filter(|(_, state)| state.has_object)
        .filter_map(|(guid, state)| {
            let have = state.name.as_deref()?.to_lowercase();
            if have == wanted {
                Some((false, *guid))
            } else if !exact && have.starts_with(&wanted) {
                Some((true, *guid))
            } else {
                None
            }
        })
        .min()
        .map(|(_, guid)| guid)
}

/// Whether the unit held under `guid` is player-controlled (`UnitPlayerControlled`); false for a
/// unit not held.
pub fn player_controlled(lua: &Lua, guid: u64) -> bool {
    focus::state(lua, guid).is_some_and(|state| state.player_controlled)
}

/// The class file token of the unit held under `guid`, NPCs included.
pub fn class_file_of(lua: &Lua, guid: u64) -> Option<String> {
    focus::state(lua, guid)?.class_file
}

/// The name the client holds for the unit `guid`, a player's out of view the name cache's.
pub fn name_of(lua: &Lua, guid: u64) -> Option<String> {
    focus::state(lua, guid)?.name
}

pub fn custom_guid(lua: &Lua, token: &str) -> Option<Option<u64>> {
    focus::resolve(lua, token)
}

/// A stock token that names the unit `guid` now, if one does.
pub(super) fn stock_token(lua: &Lua, guid: u64) -> Option<String> {
    focus::stock_token(lua, guid)
}

/// The complete token resolver. A string no grammar knows names nobody: 1.12's resolver raises
/// `Unknown unit name` for it, and the DLL asks it under protection and turns the raise into
/// "no unit", as 4.3.4's answers (`unit/TokenExtensions.cpp`, "Unknown strings"). `"player"`,
/// whole and in any case, is [`own_guid`] (`GuidForToken`, `unit/Identity.cpp`).
pub fn guid(lua: &Lua, token: &str) -> mlua::Result<Option<u64>> {
    if let Some(guid) = custom_guid(lua, token) {
        return Ok(guid);
    }
    if token.eq_ignore_ascii_case("player") {
        return Ok(Some(own_guid(lua)).filter(|guid| *guid != 0));
    }
    let model = lua.app_data_ref::<Model>().expect("model");
    Ok(crate::script::unit::guid_of(lua, &model, token).unwrap_or(None))
}

/// Temporarily expose a committed macro selection to synchronous Lua unit queries. The normal
/// frame feed has not run again yet; all aliases unwind even when an addon macro runner errors.
pub(super) fn with_macro_target<R>(
    lua: &Lua,
    guid: Option<u64>,
    run: impl FnOnce() -> mlua::Result<R>,
) -> mlua::Result<R> {
    struct Scope<'a> {
        lua: &'a Lua,
        guids: crate::script::UnitGuids,
        target: Option<UnitState>,
        states: Vec<(u64, Option<UnitState>)>,
    }
    impl Drop for Scope<'_> {
        fn drop(&mut self) {
            let mut model = self.lua.app_data_mut::<Model>().expect("model");
            model.unit_guids = std::mem::take(&mut self.guids);
            if let Some(target) = self.target.take() {
                model.units_by_lower.insert("target".into(), target);
            } else {
                model.units_by_lower.remove("target");
            }
            for (guid, state) in self.states.drain(..) {
                if let Some(state) = state {
                    model.units_by_guid.insert(guid, state);
                } else {
                    model.units_by_guid.remove(&guid);
                }
            }
        }
    }
    let state = guid.and_then(|guid| focus::state(lua, guid));
    let mut scope = {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        let scope = Scope {
            lua,
            guids: model.unit_guids.clone(),
            target: model.units_by_lower.remove("target"),
            states: Vec::new(),
        };
        model.unit_guids.target = guid.unwrap_or(0);
        if let Some(state) = state {
            model.units_by_lower.insert("target".into(), state);
        }
        scope
    };
    let mut current = guid;
    let mut seen = BTreeSet::new();
    while let Some(guid) = current.filter(|guid| *guid != 0) {
        if !seen.insert(guid) {
            break;
        }
        let state = focus::state(lua, guid);
        let next = lua
            .app_data_ref::<Metadata>()
            .and_then(|metadata| metadata.targets.get(&guid).copied())
            .or_else(|| scope.guids.held.get(&guid).copied())
            .unwrap_or(0);
        let mut model = lua.app_data_mut::<Model>().expect("model");
        model.unit_guids.held.insert(guid, next);
        if let Some(state) = state {
            scope
                .states
                .push((guid, model.units_by_guid.insert(guid, state)));
        }
        current = Some(next);
    }
    run()
}

pub(super) fn call(
    lua: &Lua,
    original: &mlua::Function,
    args: mlua::MultiValue,
) -> mlua::Result<mlua::MultiValue> {
    focus::call(lua, original, args)
}

/// The first token that names `wanted` now, in the order of `Unit::Identity::TokenFromGUID`
/// (`unit/Identity.cpp`): the player, the pet, the group and its pets, the plates, the bosses, then
/// the single tokens. A target's target, a mark and a totem are not among them.
pub fn token_from_guid(lua: &Lua, wanted: u64) -> Option<String> {
    const SINGLE: [&str; 7] = [
        "target",
        "focus",
        "npc",
        "mouseover",
        "softenemy",
        "softfriend",
        "softinteract",
    ];
    if wanted == 0 {
        return None;
    }
    let names = |token: &str| guid(lua, token).ok().flatten() == Some(wanted);
    if names("player") {
        return Some("player".into());
    }
    let in_group =
        |token: &String| token == "pet" || token.starts_with("party") || token.starts_with("raid");
    if let Some(token) = stock_tokens(lua, wanted).into_iter().find(in_group) {
        return Some(token);
    }
    super::super::nameplate::pfui::all_tokens(lua)
        .into_iter()
        .chain((1..=5).map(|index| format!("boss{index}")))
        .chain(SINGLE.map(String::from))
        .find(|token| names(token))
}

/// ClassicAPI's `Spell::Arg::Resolve` with `NameToSpellID` (`spell/Arg.cpp`): a number (or a
/// numeric string, `lua_isnumber`) truncates; a string holding `spell:` reads the digits after it
/// (`atoi`); a string whose `atoi` is positive is that ID; any other string is a name the engine's
/// resolver (`0x4b3bc0`, the macro parser's) finds in the player's book, then the pet's. `.1` is
/// `Some` for a name: whether it came from the pet's book. Any other value, or a name in neither
/// book, is 0.
pub fn spell_arg(lua: &Lua, input: &Value) -> mlua::Result<(i64, Option<bool>)> {
    if let Some(number) = lua.coerce_number(input.clone())? {
        return Ok((number as i64, None));
    }
    let Value::String(input) = input else {
        return Ok((0, None));
    };
    let text = input.to_string_lossy();
    if let Some(at) = text.find("spell:") {
        return Ok((i64::from(crate::crt::atoi(&text[at + 6..])), None));
    }
    let numeric = crate::crt::atoi(&text);
    if numeric > 0 {
        return Ok((i64::from(numeric), None));
    }
    Ok(
        super::spell_named(lua, &text).map_or((0, Some(false)), |spell| {
            (i64::from(spell.spell_id), Some(spell.pet))
        }),
    )
}

/// Modern spell identifiers still choose name/rank through the stock player spellbook.
pub fn spell_identifier(lua: &Lua, input: Value) -> mlua::Result<Option<u32>> {
    if let Some(number) = lua.coerce_number(input.clone())? {
        return Ok(
            (number.is_finite() && number >= 1.0 && number <= f64::from(u32::MAX))
                .then_some(number as u32),
        );
    }
    let Value::String(input) = input else {
        return Ok(None);
    };
    let text = input.to_string_lossy();
    if let Some(link) = text
        .strip_prefix("spell:")
        .or_else(|| text.split_once("|Hspell:").map(|(_, tail)| tail))
    {
        let id = link.bytes().take_while(u8::is_ascii_digit).count();
        return Ok(link[..id].parse::<u32>().ok().filter(|id| *id != 0));
    }
    Ok(super::spell_named(lua, &text)
        .filter(|spell| !spell.pet)
        .map(|spell| spell.spell_id))
}

/// ClassicAPI's legacy metadata overload accepts player/pet slots and exact learned names.
pub fn legacy_spell_identifier(
    lua: &Lua,
    input: Value,
    book: Option<String>,
) -> mlua::Result<Option<u32>> {
    if let Some(book) = book {
        let Some(slot) = lua.coerce_number(input)?.filter(|n| {
            n.is_finite() && n.fract() == 0.0 && *n >= 1.0 && *n <= f64::from(u32::MAX)
        }) else {
            return Ok(None);
        };
        let slots = if book.eq_ignore_ascii_case("spell") {
            super::player_book(lua).slots
        } else if book.eq_ignore_ascii_case("pet") {
            super::pet_book(lua).slots
        } else {
            return Ok(None);
        };
        return Ok(slots.get(slot as usize - 1).map(|slot| slot.spell_id));
    }
    if let Some(number) = lua.coerce_number(input.clone())? {
        return Ok((number.is_finite()
            && number.fract() == 0.0
            && (1.0..=f64::from(u32::MAX)).contains(&number))
        .then_some(number as u32));
    }
    let Value::String(text) = input else {
        return Ok(None);
    };
    let text = text.to_string_lossy();
    if text.starts_with("spell:") || text.contains("|Hspell:") {
        return spell_identifier(lua, Value::String(lua.create_string(&text)?));
    }
    let query = text.trim();
    let (name, rank) = match (query.find('('), query.rfind(')')) {
        (Some(open), Some(close)) if close > open => {
            (query[..open].trim(), Some(query[open + 1..close].trim()))
        }
        _ => (query, None),
    };
    let (book, pets) = (super::player_book(lua), super::pet_book(lua));
    for slots in [&book.slots, &pets.slots] {
        if let Some(slot) = slots
            .iter()
            .filter(|slot| {
                slot.name == name && rank.is_none_or(|rank| slot.rank.as_deref() == Some(rank))
            })
            .enumerate()
            .max_by_key(|(index, slot)| {
                let rank = slot
                    .rank
                    .as_deref()
                    .unwrap_or("")
                    .split(|c: char| !c.is_ascii_digit())
                    .find(|text| !text.is_empty())
                    .and_then(|text| text.parse::<u32>().ok())
                    .unwrap_or(0);
                (rank, *index)
            })
            .map(|(_, slot)| slot)
        {
            return Ok(Some(slot.spell_id));
        }
    }
    Ok(None)
}

/// The layer's tokens naming `guid` now, the DLL's `TokensOf` (`unit/TokenEvents.cpp`).
pub(super) fn custom_tokens(lua: &Lua, guid: u64) -> Vec<String> {
    layer_tokens(lua)
        .into_iter()
        .filter(|(_, named)| *named == guid)
        .map(|(token, _)| token)
        .collect()
}

/// The engine's tokens naming `guid` now, in the order its unit events go out (`0x515c50`): the
/// group rows, the selection and the objects through the lent host, else as last seated
/// ([`seat_guids`]).
pub(super) fn stock_tokens(lua: &Lua, guid: u64) -> Vec<String> {
    use crate::script::unit::{tokens_in, with_live_objects, LiveGlobals};
    let model = lua.app_data_ref::<Model>().expect("model");
    let guids = &model.unit_guids;
    let globals = LiveGlobals::asked(lua, guids);
    with_live_objects(lua, |objects| tokens_in(&globals, objects, guid))
        .unwrap_or_else(|| guids.tokens_of(guid))
}

/// Every token a ClassicAPI unit event goes out for, `Unit::Identity::TokensForGUID`
/// (`unit/Identity.cpp`): the engine's less `mouseover`, then the layer's, in the 3.80.2 client's
/// order.
pub(super) fn event_tokens(lua: &Lua, guid: u64) -> Vec<String> {
    let mut tokens = stock_tokens(lua, guid);
    tokens.retain(|token| token != "mouseover");
    tokens.extend(custom_tokens(lua, guid));
    tokens.sort_by_key(|token| token_rank(token));
    tokens
}

/// `TokenRank`: a token's place in the 3.80.2 client's unit event list.
fn token_rank(token: &str) -> usize {
    const ORDER: [(&str, bool, usize); 19] = [
        ("player", false, 0),
        ("pet", false, 1),
        ("partypet", true, 2),
        ("party", true, 2),
        ("raidpet", true, 3),
        ("raid", true, 3),
        ("nameplate", true, 4),
        ("boss", true, 5),
        ("target", false, 6),
        ("targettarget", false, 7),
        ("focus", false, 8),
        ("focustarget", false, 9),
        ("npc", false, 10),
        ("softenemy", false, 11),
        ("softfriend", false, 12),
        ("softinteract", false, 13),
        ("pettarget", false, 14),
        ("mark", true, 15),
        ("totem", true, 16),
    ];
    ORDER
        .iter()
        .find(|(name, prefix, _)| {
            if *prefix {
                token.starts_with(name)
            } else {
                token == *name
            }
        })
        .map_or(17, |(_, _, rank)| *rank)
}

/// The layer's tokens that name a unit now, each with it, in `ListTokens`' order
/// (`unit/TokenEvents.cpp`): the plates, the bosses, `targettarget`, the focus and its target, the
/// soft targets, `pettarget`, the marks and the totems.
fn layer_tokens(lua: &Lua) -> Vec<(String, u64)> {
    // `Eligible`: a unit in view, and selectable unless it is a player.
    let eligible = |guid: u64| {
        focus::state(lua, guid)
            .filter(|unit| {
                unit.has_object && (unit.flags & focus::NOT_SELECTABLE == 0 || unit.is_player)
            })
            .map(|_| guid)
    };
    let (player, pet) = {
        let model = lua.app_data_ref::<Model>().expect("model");
        let pet = crate::script::unit::guid_of(lua, &model, "pet");
        (model.unit_guids.player, pet.ok().flatten().unwrap_or(0))
    };
    let target = if super::soft_targets::hidden(lua) {
        0
    } else {
        super::soft_targets::selection_guid(lua)
    };
    let focused = custom_guid(lua, "focus").flatten().unwrap_or(0);
    let mut out: Vec<(String, u64)> = Vec::new();
    let mut add = |token: String, guid: Option<u64>| {
        if let Some(guid) = guid.filter(|guid| *guid != 0) {
            out.push((token, guid));
        }
    };
    let named = |token: &str| custom_guid(lua, token).flatten();
    for token in super::super::nameplate::pfui::all_tokens(lua) {
        let guid = named(&token);
        add(token, guid);
    }
    for index in 1..=5 {
        let token = format!("boss{index}");
        let guid = named(&token);
        add(token, guid);
    }
    // Your target's target, or you when you target yourself.
    let hop = |unit: u64| {
        if unit == player {
            target
        } else {
            focus::target_of(lua, unit)
        }
    };
    if target != 0 {
        add("targettarget".into(), eligible(hop(target)));
    }
    add("focus".into(), Some(focused));
    if focused != 0 {
        add("focustarget".into(), eligible(hop(focused)));
    }
    for token in ["softenemy", "softfriend", "softinteract"] {
        add(token.into(), named(token));
    }
    if pet != 0 {
        add("pettarget".into(), eligible(focus::target_of(lua, pet)));
    }
    for index in 1..=8 {
        let token = format!("mark{index}");
        let guid = named(&token);
        add(token, guid);
    }
    for index in 1..=4 {
        let token = format!("totem{index}");
        let guid = named(&token);
        add(token, guid);
    }
    out
}

/// Seat the units the stock tokens name, as the app reads the client's state ahead of the layer's
/// feeds: the group tables the layer walks, and what a resolve with no host lent reads. The
/// mouseover stays the VM's own ([`mouseover_guid`]).
pub fn seat_guids(lua: &Lua, mut guids: crate::script::UnitGuids) {
    let mut model = lua.app_data_mut::<Model>().expect("model");
    guids.mouseover = model.unit_guids.mouseover;
    if model.unit_guids != guids {
        model.unit_guids = guids;
    }
}

/// The mouseover the VM holds, 0 for none.
pub fn mouseover_guid(lua: &Lua) -> u64 {
    lua.app_data_ref::<Model>()
        .map_or(0, |model| model.unit_guids.mouseover)
}

#[derive(Clone, PartialEq)]
pub struct Power {
    pub kind: u8,
    pub current: [Option<u32>; 5],
    pub maximum: [Option<u32>; 5],
}

pub fn set_powers(lua: &Lua, powers: impl IntoIterator<Item = (u64, Power)>) {
    let powers: HashMap<_, _> = powers.into_iter().collect();
    let mut updates = Vec::new();
    if let Some(mut metadata) = lua.app_data_mut::<Metadata>() {
        for (guid, power) in &powers {
            if let Some(previous) = metadata.powers.get(guid) {
                if previous.kind != power.kind {
                    updates.push((*guid, "UNIT_DISPLAYPOWER", None));
                }
                for (index, (current, maximum, kind)) in [
                    ("UNIT_MANA", "UNIT_MAXMANA", "MANA"),
                    ("UNIT_RAGE", "UNIT_MAXRAGE", "RAGE"),
                    ("UNIT_FOCUS", "UNIT_MAXFOCUS", "FOCUS"),
                    ("UNIT_ENERGY", "UNIT_MAXENERGY", "ENERGY"),
                    ("UNIT_HAPPINESS", "UNIT_MAXHAPPINESS", "HAPPINESS"),
                ]
                .into_iter()
                .enumerate()
                {
                    if previous.current[index] != power.current[index] {
                        updates.push((*guid, current, None));
                        updates.push((*guid, "UNIT_POWER_UPDATE", Some(kind)));
                        // `unit/PowerEvents.cpp`: 1.12 predicts no power, so every change is a
                        // server update and the frequent event comes with it.
                        updates.push((*guid, "UNIT_POWER_FREQUENT", Some(kind)));
                    }
                    if previous.maximum[index] != power.maximum[index] {
                        updates.push((*guid, maximum, None));
                        updates.push((*guid, "UNIT_MAXPOWER", Some(kind)));
                    }
                }
            }
        }
        metadata.powers = powers;
    }
    for (guid, event, kind) in updates {
        let rest: Vec<_> = kind
            .map(|kind| crate::script::ScriptValue::Str(kind.into()))
            .into_iter()
            .collect();
        // The stock engine raises its own power events for the stock tokens; ClassicAPI's generic
        // ones (UNIT_POWER_UPDATE, UNIT_POWER_FREQUENT, UNIT_MAXPOWER) exist only here, so every token takes those.
        if matches!(
            event,
            "UNIT_POWER_UPDATE" | "UNIT_POWER_FREQUENT" | "UNIT_MAXPOWER"
        ) {
            crate::script::pfui_host::fire_unit_event(lua, event, guid, rest);
        } else {
            crate::script::pfui_host::fire_custom_token_walks(lua, event, guid, rest);
        }
    }
}

pub fn set_creature_ids(lua: &Lua, entries: impl IntoIterator<Item = (u64, u32)>) {
    if let Some(mut metadata) = lua.app_data_mut::<Metadata>() {
        metadata.creatures = entries
            .into_iter()
            .filter(|(guid, id)| *guid != 0 && *id != 0)
            .collect();
    }
}

pub fn set_known_spells(lua: &Lua, spells: impl IntoIterator<Item = u32>) {
    if let Some(mut metadata) = lua.app_data_mut::<Metadata>() {
        metadata.known_spells = spells.into_iter().collect();
    }
}

pub fn knows_spell(lua: &Lua, spell: u32) -> bool {
    ask(lua, &crate::script::KnowsSpellQuery(spell)).unwrap_or_else(|| {
        lua.app_data_ref::<Metadata>()
            .is_some_and(|metadata| metadata.known_spells.contains(&spell))
    })
}

/// Every spell the player knows as of the call, the talents and hidden ones included.
#[derive(Clone, Copy, Debug)]
pub struct KnownSpellsQuery;

impl LiveQuery for KnownSpellsQuery {
    type Answer = BTreeSet<u32>;
}

/// [`KnownSpellsQuery`] asked, in ascending order.
pub fn known_spells(lua: &Lua) -> Vec<u32> {
    let known = ask(lua, &KnownSpellsQuery).unwrap_or_else(|| {
        lua.app_data_ref::<Metadata>()
            .map(|metadata| metadata.known_spells.clone())
            .unwrap_or_default()
    });
    known.into_iter().collect()
}

/// The unit `guid`'s state as of the call, `None` for a guid the client knows nothing of: a unit out
/// of view (no [`UnitState::has_object`]) reads the group's record of it, else the name cache's.
pub fn unit_state(lua: &Lua, guid: u64) -> Option<crate::script::UnitState> {
    focus::state(lua, guid)
}

/// Marks a unit on this client's board alone, 0 to clear its mark (Nampower's
/// `SetLocalRaidTargetIndex`).
pub fn mark_locally(lua: &Lua, guid: u64, index: u8) -> mlua::Result<()> {
    let mark = crate::script::PartyRequest::MarkLocally { guid, index };
    crate::script::calls::submit(lua, crate::script::ScriptCall::Party(mark))
}

/// `MOVEFLAG_SWIMMING` of a unit's `MOVEMENTFLAGS`.
pub const MOVEFLAG_SWIMMING: u32 = 0x0020_0000;

/// The player's movement flags now, as last streamed with no host lent.
pub fn player_move_flags(lua: &Lua) -> u32 {
    let player = guid(lua, "player").ok().flatten();
    player
        .and_then(|player| ask(lua, &MoveFlagsQuery(player)).flatten())
        .or_else(|| Some(lua.app_data_ref::<Metadata>()?.player_move_flags))
        .unwrap_or(0)
}

/// `MovementFlagsArg`: the movement flags of the unit an optional first argument names, the
/// player's with none; 0 for a unit out of view.
pub(super) fn move_flags_arg(lua: &Lua, unit: &Value, usage: &str) -> mlua::Result<u32> {
    let named = super::client_errors::unit_token_arg(lua, unit, 1, usage)?;
    Ok(match named {
        None => player_move_flags(lua),
        Some(unit) => ask(lua, &MoveFlagsQuery(unit)).flatten().unwrap_or(0),
    })
}

/// The held unit `guid`'s descriptor fields now, `None` for a unit not in view.
pub fn raw_unit(lua: &Lua, guid: u64) -> Option<RawUnit> {
    ask(lua, &RawUnitQuery(guid))
        .unwrap_or_else(|| lua.app_data_ref::<Metadata>()?.raw.get(&guid).cloned())
}

/// The held unit `guid`'s powers now, `None` for a unit not in view.
fn power_of(lua: &Lua, guid: u64) -> Option<Power> {
    ask(lua, &PowerQuery(guid))
        .unwrap_or_else(|| lua.app_data_ref::<Metadata>()?.powers.get(&guid).cloned())
}

/// Whether `guid` is the player's pet now.
fn is_pet(lua: &Lua, guid: Option<u64>) -> bool {
    guid.is_some_and(|guid| guid != 0) && super::auras::unit_guid(lua, "pet") == guid
}

/// The held unit `guid`'s traits now, `None` for a unit not in view.
fn traits_of(lua: &Lua, guid: u64) -> Option<Traits> {
    ask(lua, &TraitsQuery(guid))
        .unwrap_or_else(|| lua.app_data_ref::<Metadata>()?.traits.get(&guid).copied())
}

/// The held creature or pet `guid`'s template now, `None` for a unit not in view.
fn entry_of(lua: &Lua, guid: u64) -> Option<u32> {
    ask(lua, &CreatureEntryQuery(guid))
        .unwrap_or_else(|| {
            lua.app_data_ref::<Metadata>()?
                .creatures
                .get(&guid)
                .copied()
        })
        .filter(|id| *id != 0)
}

/// What the damage meter reads of a unit beside the combat log's own name and flags
/// (`damagemeter/Live.cpp`'s `UnitOf`, `damagemeter/Units.cpp`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeterFacts {
    /// A player's class token ("MAGE"), else "".
    pub class_file: String,
    /// A player's "Alliance" or "Horde", else "".
    pub faction_group: String,
    /// `UnitClassification`'s word for a creature: its rank's.
    pub classification: &'static str,
    /// A creature's template (`Unit::CreatureID::ForGuid`), 0 for a player or a pet.
    pub creature_id: u32,
    /// The name the client knows, for a unit the meter credits that the entry did not name.
    pub name: Option<String>,
}

/// The damage meter's facts of `guid`: a player's class and faction group from its object, else
/// from the name cache's record ([`unit_state`] reads both); a creature's template and rank.
// Deviation: a creature's rank is read off its held object, as the getters keep it, where the DLL
// reads the creature cache by template; a creature out of view reads "normal". The meter takes a
// unit's facts at the entry that names it, which a unit out of view never is but for a minion's
// owner, and an owner is a player or a pet.
pub fn meter_facts(lua: &Lua, guid: u64) -> MeterFacts {
    let state = unit_state(lua, guid);
    let high = guid >> 48;
    let creature_id = if high == 0xf130 {
        creature_id_of_guid(lua, guid)
    } else {
        0
    };
    let player = high == 0;
    MeterFacts {
        class_file: state
            .as_ref()
            .filter(|_| player)
            .and_then(|s| s.class_file.clone())
            .unwrap_or_default(),
        faction_group: state
            .as_ref()
            .filter(|_| player)
            .and_then(|s| s.faction_group.clone())
            .unwrap_or_default(),
        classification: crate::script::unit::classification_word(if creature_id != 0 {
            state.as_ref().map_or(0, |s| s.rank)
        } else {
            0
        }),
        creature_id,
        name: state.and_then(|s| s.name),
    }
}

/// `UnitClassification`'s word for a creature template's stored `rank` (0 "normal").
pub fn classification_of_rank(rank: u32) -> &'static str {
    crate::script::unit::classification_word(rank)
}

/// `UNKNOWNOBJECT`'s text, the name of a unit the client has not named.
pub fn unknown_name(lua: &Lua) -> String {
    crate::script::unit::unknownobject(lua)
        .map(|s| s.to_string_lossy())
        .unwrap_or_else(|_| "Unknown Being".to_string())
}

/// The unit `guid`'s owner (`OwnerGuid`: the charmer, else the creator), 0 for none or not held.
pub fn owner_guid(lua: &Lua, guid: u64) -> u64 {
    traits_of(lua, guid).map_or(0, |traits| traits.minion_owner)
}

/// `Unit::CreatureID::ForGuid`: a creature's or pet's template, the held instance's entry first,
/// else a creature GUID's entry bits (a pet's pack its pet number: none); 0 for any other GUID.
pub fn creature_id_of_guid(lua: &Lua, guid: u64) -> u32 {
    let high = guid >> 48;
    if high != 0xf130 && high != 0xf140 {
        return 0;
    }
    if let Some(id) = entry_of(lua, guid) {
        return id;
    }
    if high == 0xf140 {
        return 0;
    }
    ((guid >> 24) & 0xff_ffff) as u32
}

pub fn creature_id(lua: &Lua, value: Value) -> mlua::Result<Option<u32>> {
    let Value::String(text) = value else {
        return Ok(None);
    };
    let text = text.to_string_lossy();
    let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) else {
        return Ok(None);
    };
    if hex.len() != 16 {
        return Ok(None);
    }
    let Ok(guid) = u64::from_str_radix(hex, 16) else {
        return Ok(None);
    };
    let high = guid >> 48;
    if high != 0xf130 && high != 0xf140 {
        return Ok(None);
    }
    if let Some(id) = entry_of(lua, guid) {
        return Ok(Some(id));
    }
    // A pet's identifier encodes its owner-side pet number, not its creature template.
    if high == 0xf140 {
        return Ok(None);
    }
    let id = ((guid >> 24) & 0xff_ffff) as u32;
    Ok((id != 0).then_some(id))
}

/// 1.12's display divisor per power slot (`0x6e7130`, its table at `0x86f978`): rage 10,
/// happiness 1000, the rest 1.
const POWER_DIVISORS: [u32; 5] = [1, 10, 1, 1, 1000];
/// ClassicAPI's `Enum.PowerType.ComboPoints` and `.Happiness` (`unit/Power.cpp`).
const TYPE_COMBO_POINTS: i64 = 4;
const TYPE_HAPPINESS: i64 = 27;

/// ClassicAPI's power type of a 1.12 power slot: happiness (slot 4) is 27, every other value stays
/// itself, a spell's -2 for health included (`Unit::Power::TypeOfSlot`).
pub fn power_type_of_slot(slot: impl Into<i64>) -> i64 {
    match slot.into() {
        4 => TYPE_HAPPINESS,
        slot => slot,
    }
}

/// A power type's token (`Unit::Power::TypeToken`), as `UnitPowerType` and the `UNIT_POWER_*`
/// events carry it; "UNKNOWN" for a type 1.12 never produces.
pub fn power_type_token(kind: i64) -> &'static str {
    match kind {
        0 => "MANA",
        1 => "RAGE",
        2 => "FOCUS",
        3 => "ENERGY",
        TYPE_COMBO_POINTS => "COMBO_POINTS",
        TYPE_HAPPINESS => "HAPPINESS",
        _ => "UNKNOWN",
    }
}

/// The 1.12 slot of a power type, `None` for a type 1.12 keeps no store for.
fn power_slot_of_type(kind: i64) -> Option<usize> {
    match kind {
        0..=3 => Some(kind as usize),
        TYPE_HAPPINESS => Some(4),
        _ => None,
    }
}

/// `unit/Power.cpp`'s `ReadType`: nil is the display power (`None`); a number's low byte, below 30;
/// anything else raises `usage`.
fn power_type_arg(lua: &Lua, kind: Value, usage: &'static str) -> mlua::Result<Option<i64>> {
    match kind {
        Value::Nil => Ok(None),
        kind => {
            let low = crate::script::binding_abi::number_arg(lua, kind, usage)? as u8;
            if low >= 30 {
                return Err(mlua::Error::runtime(usage));
            }
            Ok(Some(i64::from(low)))
        }
    }
}

/// `Enum.PowerType`'s alternate powers, which pass the current-value gate on any unit.
fn is_alternate_power(kind: i64) -> bool {
    matches!(kind, 10 | 23 | 24 | 25)
}

/// The type of the power `token`'s unit shows, as the layer's own `UnitPowerType` answers it.
fn display_power_type(lua: &Lua, token: &str) -> mlua::Result<i64> {
    let (kind, _): (i64, Value) = own_globals::call(lua, "UnitPowerType", token)?;
    Ok(kind)
}

/// `UnitHasPowerType`'s answer for `kind` on the unit `token` names.
fn has_power_type(lua: &Lua, token: &str, kind: i64) -> mlua::Result<bool> {
    let guid = super::auras::unit_guid(lua, token);
    let power = guid.and_then(|guid| power_of(lua, guid));
    let Some(power) = power else {
        // Out of view: a group member's one power, as the roster holds it.
        let exists: Option<bool> = own_globals::call(lua, "UnitExists", token)?;
        if !exists.unwrap_or(false) {
            return Ok(false);
        }
        return Ok(display_power_type(lua, token)? == kind);
    };
    let display = power_type_of_slot(power.kind);
    let is_player = guid == Some(player_guid(lua));
    let is_pet = is_pet(lua, guid);
    let has_slot = if kind == TYPE_COMBO_POINTS {
        if !is_player {
            return Ok(false);
        }
        let (_, class): (Value, Option<String>) = own_globals::call(lua, "UnitClass", "player")?;
        matches!(class.as_deref(), Some("ROGUE" | "DRUID"))
    } else {
        match power_slot_of_type(kind) {
            None => false,
            Some(slot) if is_player => power.maximum[slot].unwrap_or(0) != 0,
            Some(_) => kind == display || kind == TYPE_HAPPINESS,
        }
    };
    Ok(has_slot && (is_player || kind == display || is_alternate_power(kind) || is_pet))
}

/// ClassicAPI's `UnitPower` / `UnitPowerMax` (`unit/Power.cpp`, the 3.80.2 client's): `kind` in
/// `Enum.PowerType`, nil for the unit's display power. The player's combo points (type 4, a rogue
/// or druid's, at most 5) live outside the power block; happiness is type 27. Values are divided
/// by the slot's display divisor unless `raw`. Only the current value is gated: a type other
/// than the unit's display power answers 0 unless the unit is the player or its pet. A unit out
/// of view answers through the group roster's one power, any other type 0.
fn unit_power(
    lua: &Lua,
    token: &str,
    kind: Option<i64>,
    raw: bool,
    maximum: bool,
) -> mlua::Result<u32> {
    let guid = super::auras::unit_guid(lua, token);
    let power = guid.and_then(|guid| power_of(lua, guid));
    if let Some(power) = power {
        let display = power_type_of_slot(power.kind);
        let kind = kind.unwrap_or(display);
        let is_player = guid == Some(player_guid(lua));
        if kind == TYPE_COMBO_POINTS {
            if !is_player {
                return Ok(0);
            }
            let (_, class): (Value, Option<String>) =
                own_globals::call(lua, "UnitClass", "player")?;
            if !matches!(class.as_deref(), Some("ROGUE" | "DRUID")) {
                return Ok(0);
            }
            if maximum {
                return Ok(5);
            }
            let points: Option<u32> = own_globals::call(lua, "GetComboPoints", ())?;
            return Ok(points.unwrap_or(0));
        }
        let Some(slot) = power_slot_of_type(kind) else {
            return Ok(0);
        };
        if !maximum && kind != display && !is_player && !is_pet(lua, guid) {
            return Ok(0);
        }
        let value = if maximum {
            power.maximum[slot]
        } else {
            power.current[slot]
        }
        .unwrap_or(0);
        return Ok(if raw {
            value
        } else {
            value / POWER_DIVISORS[slot]
        });
    }
    // Out of view: the roster's one power, which the stock getters read already divided.
    let active = display_power_type(lua, token)?;
    if kind.is_some_and(|kind| kind != active) {
        return Ok(0);
    }
    let stock = if maximum { "UnitManaMax" } else { "UnitMana" };
    let value: u32 = own_globals::call(lua, stock, token)?;
    Ok(if raw {
        value.saturating_mul(power_slot_of_type(active).map_or(1, |slot| POWER_DIVISORS[slot]))
    } else {
        value
    })
}

/// A unit-token argument as `lua_isstring` takes it (a number reads as its text), else `usage`.
pub(super) fn token_arg(value: &Value, usage: &'static str) -> mlua::Result<String> {
    match value {
        Value::String(text) => Ok(text.to_string_lossy()),
        Value::Integer(n) => Ok(n.to_string()),
        Value::Number(n) => Ok(n.to_string()),
        _ => Err(mlua::Error::runtime(usage)),
    }
}

/// `Spell::Lookup::FindSpellbookSlot`: the spell's 1-based slot in the player's book, else the
/// pet's, and whether it is the pet's.
fn book_slot(lua: &Lua, spell: i32) -> Option<(usize, bool)> {
    let spell = u32::try_from(spell).ok().filter(|id| *id > 0)?;
    let (spells, pets) = (super::player_book(lua), super::pet_book(lua));
    let found = [(&spells.slots, false), (&pets.slots, true)]
        .into_iter()
        .find_map(|(slots, pet)| {
            slots
                .iter()
                .position(|slot| slot.spell_id == spell)
                .map(|i| (i + 1, pet))
        });
    found
}

/// ClassicAPI's `Unit::Range::FromUnit`: the active mover, else the player.
fn from_unit(lua: &Lua, player: u64) -> u64 {
    ask(lua, &super::unit_position::ActiveMoverQuery)
        .flatten()
        .filter(|&mover| mover != 0)
        .unwrap_or(player)
}

/// ClassicAPI's `Unit::Range::DistanceSquared`'s answers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Distance {
    /// No mover, or no position for it.
    NoFromUnit,
    /// The unit is not in view and has no member record.
    NoPosition,
    /// The unit's member record names another map than the mover's.
    OtherMap,
    /// The squared x and y distance, rounded half away from zero.
    Measured(f64),
}

/// The squared ground distance from the active mover, else the player, to the unit `guid`: at
/// its position in view, else at its member record's (`Unit::Range::DistanceSquared`).
pub fn distance_squared(lua: &Lua, guid: u64) -> Distance {
    let player = lua
        .app_data_ref::<Model>()
        .expect("model")
        .unit_guids
        .player;
    let from = from_unit(lua, player);
    let Some((from, here)) = (from != 0)
        .then(|| ask(lua, &UnitPositionQuery(from)).flatten())
        .flatten()
    else {
        return Distance::NoFromUnit;
    };
    let Some((at, map)) = (guid != 0)
        .then(|| ask(lua, &UnitPositionQuery(guid)).flatten())
        .flatten()
    else {
        return Distance::NoPosition;
    };
    // A record's map is compared; a unit in view is where it is.
    let in_view = ask(lua, &UnitCombatReachQuery(guid)).flatten().is_some();
    if !in_view && map.zip(here).is_some_and(|(map, here)| map != here) {
        return Distance::OtherMap;
    }
    Distance::Measured(f64::from(
        ((at[0] - from[0]).powi(2) + (at[1] - from[1]).powi(2)).round(),
    ))
}

/// ClassicAPI's `UNIT_DISTANCE_CHECK_UPDATE` answer (`unit/DistanceCheck.cpp`): within 250 yards
/// for the player and group units, a member record on another map out of it; every other unit,
/// and one with no position, in it.
pub fn in_distance(lua: &Lua, guid: u64) -> bool {
    let (player, group) = {
        let model = lua.app_data_ref::<Model>().expect("model");
        (model.unit_guids.player, group_unit(&model, guid))
    };
    if guid != player && !group {
        return true;
    }
    match distance_squared(lua, guid) {
        Distance::OtherMap => false,
        Distance::Measured(squared) => squared < 62_500.0,
        Distance::NoFromUnit | Distance::NoPosition => true,
    }
}

/// `Group::Roster::IsGroupUnit`: in a party or raid, the player, a member or one of their pets.
fn group_unit(model: &Model, guid: u64) -> bool {
    let guids = &model.unit_guids;
    guid != 0
        && guids.party.iter().chain(&guids.raid).any(|g| *g != 0)
        && focus::group_member_or_pet(model, guid)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    // ClassicAPI's `UnitInRange(unit)` (`unit/Range.cpp`): for a group member or pet only (else
    // false, false), within 40 yards plus both units' combat reach of the active mover, else the
    // player ([`from_unit`]), measured in 3D; a member out of view is checked and out of range
    // (false, true).
    lua.globals().set(
        "UnitInRange",
        lua.create_function(|lua, unit: Value| {
            let token = token_arg(
                &unit,
                "Usage: local inRange, checkedRange = UnitInRange(unit)",
            )?;
            let Some(guid) = guid(lua, &token)? else {
                return Ok((false, false));
            };
            let player = lua
                .app_data_ref::<Model>()
                .expect("model")
                .unit_guids
                .player;
            let group = {
                let model = lua.app_data_ref::<Model>().expect("model");
                group_unit(&model, guid)
            };
            if player == 0 || !group {
                return Ok((false, false));
            }
            let held = |guid| {
                let reach = ask(lua, &UnitCombatReachQuery(guid)).flatten()?;
                let (position, _) = ask(lua, &UnitPositionQuery(guid)).flatten()?;
                Some((position, reach))
            };
            let (Some((at, reach)), Some((from, own))) = (held(guid), held(from_unit(lua, player)))
            else {
                return Ok((false, true));
            };
            let range = 40.0 + own + reach;
            let squared: f32 = (0..3).map(|i| (at[i] - from[i]).powi(2)).sum();
            Ok((squared <= range * range, true))
        })?,
    )?;
    // ClassicAPI's `C_InstanceEncounter` (`combatlog/BossCreatures.cpp`): the creature IDs an addon
    // names bosses, one ID or a table of them read from [1] to the first nil; a bad entry raises
    // the field error before any is applied. The list lives as long as the VM.
    let encounter = lua.create_table()?;
    fn creature_ids(lua: &Lua, value: Value, name: &str) -> mlua::Result<Vec<u32>> {
        use super::client_errors::uint32_arg;
        let usage = format!("C_InstanceEncounter.{name}(creatureID or creatureIDs)");
        let list = match value {
            Value::Table(list) => list,
            v => return Ok(vec![uint32_arg(lua, v, 1, None, &usage)?]),
        };
        let mut ids = Vec::new();
        for i in 1.. {
            match list.raw_get::<Value>(i)? {
                Value::Nil => break,
                // An entry is read from the stack slot after the list.
                v => ids.push(uint32_arg(lua, v, 2, Some(&i.to_string()), &usage)?),
            }
        }
        Ok(ids)
    }
    encounter.set(
        "AddBossCreatureID",
        lua.create_function(|lua, value: Value| {
            let ids = creature_ids(lua, value, "AddBossCreatureID")?;
            let mut metadata = lua.app_data_mut::<Metadata>().expect("unit metadata");
            for id in ids {
                if !metadata.boss_creatures.contains(&id) {
                    metadata.boss_creatures.push(id);
                }
            }
            Ok(())
        })?,
    )?;
    encounter.set(
        "RemoveBossCreatureID",
        lua.create_function(|lua, value: Value| {
            let ids = creature_ids(lua, value, "RemoveBossCreatureID")?;
            lua.app_data_mut::<Metadata>()
                .expect("unit metadata")
                .boss_creatures
                .retain(|id| !ids.contains(id));
            Ok(())
        })?,
    )?;
    encounter.set(
        "GetBossCreatureIDs",
        lua.create_function(|lua, ()| {
            let ids = lua
                .app_data_ref::<Metadata>()
                .expect("unit metadata")
                .boss_creatures
                .clone();
            lua.create_sequence_from(ids)
        })?,
    )?;
    lua.globals().set("C_InstanceEncounter", encounter)?;
    // ClassicAPI's `UnitDistanceSquared(unit)` (`unit/Range.cpp`): the squared ground distance
    // ([`distance_squared`]) and whether it was checked: measured, or the player or a group unit
    // with the mover's position known.
    lua.globals().set(
        "UnitDistanceSquared",
        lua.create_function(|lua, unit: Value| {
            let token = token_arg(
                &unit,
                "Usage: local distance, checkedDistance = UnitDistanceSquared(unit)",
            )?;
            let guid = guid(lua, &token)?.unwrap_or(0);
            let (player, group) = {
                let model = lua.app_data_ref::<Model>().expect("model");
                (model.unit_guids.player, group_unit(&model, guid))
            };
            Ok(match distance_squared(lua, guid) {
                Distance::Measured(squared) => (squared, true),
                Distance::NoFromUnit => (0.0, false),
                Distance::NoPosition | Distance::OtherMap => {
                    (0.0, guid != 0 && (guid == player || group))
                }
            })
        })?,
    )?;
    // The inverse of GetSpellName(slot, bookType); the player's book answers before the pet's.
    // `spell/Info.cpp`: a number (truncated), else the usage; nothing when neither book holds it.
    lua.globals().set(
        "FindSpellBookSlotByID",
        lua.create_function(|lua, id: Value| {
            let id = crate::script::binding_abi::number_arg(
                lua,
                id,
                "Usage: FindSpellBookSlotByID(spellID)",
            )?;
            Ok(match book_slot(lua, id) {
                Some((slot, pet)) => mlua::MultiValue::from_vec(vec![
                    Value::Integer(slot as i64),
                    Value::String(lua.create_string(if pet { "pet" } else { "spell" })?),
                ]),
                None => mlua::MultiValue::new(),
            })
        })?,
    )?;
    lua.globals().set(
        "GetShapeshiftFormID",
        lua.create_function(|lua, ()| Ok(player_form(lua).unwrap_or(0)))?,
    )?;
    // ClassicAPI's `IsSwimming([unit])` (`unit/State.cpp`): the unit's `MOVEFLAG_SWIMMING`.
    lua.globals().set(
        "IsSwimming",
        lua.create_function(|lua, unit: Value| {
            let flags = move_flags_arg(lua, &unit, "local result = IsSwimming([unit])")?;
            Ok(flags & MOVEFLAG_SWIMMING != 0)
        })?,
    )?;
    // ClassicAPI's `GetSheathState()` (`unit/Sheath.cpp`): the player's sheath state plus one, 1
    // (put away) before the world and for a value past 2.
    lua.globals().set(
        "GetSheathState",
        lua.create_function(|lua, ()| {
            let state = player_raw(lua).map_or(0, |unit| unit.sheath);
            Ok(if state > 2 { 1 } else { state + 1 })
        })?,
    )?;
    lua.globals().set(
        "IsMounted",
        lua.create_function(|lua, ()| {
            Ok(player_raw(lua).is_some_and(|unit| unit.mount_display != 0))
        })?,
    )?;
    // ClassicAPI's `unit/Flags.cpp`: `PLAYER_FLAGS` AFK (0x2) and DND (0x4) of a player object;
    // a creature or an unresolved token has neither; a token that is no string raises the usage.
    for (name, mask, usage) in [
        ("UnitIsAFK", 0x2, "Usage: UnitIsAFK(\"unit\")"),
        ("UnitIsDND", 0x4, "Usage: UnitIsDND(\"unit\")"),
    ] {
        lua.globals().set(
            name,
            lua.create_function(move |lua, token: Value| {
                let token = token_arg(&token, usage)?;
                let state = guid(lua, &token)?.and_then(|guid| focus::state(lua, guid));
                Ok(state.is_some_and(|state| state.is_player && state.player_flags & mask != 0))
            })?,
        )?;
    }
    let retained_focus = focus::retained(lua);
    lua.set_app_data(Metadata {
        focus: retained_focus,
        restored_focus_pending: retained_focus.is_some(),
        ..Default::default()
    });
    // ClassicAPI's `unit/Identity.cpp`: a GUID string, `0x` and 8 or 16 hex digits (`Guid::Parse`),
    // else nothing; a value that is no string raises the usage.
    lua.globals().set(
        "UnitTokenFromGUID",
        lua.create_function(|lua, text: Value| {
            let text = token_arg(&text, "Usage: UnitTokenFromGUID(\"unitGUID\")")?;
            let token =
                super::guid_events::parse_guid(&text).and_then(|guid| token_from_guid(lua, guid));
            Ok(match token {
                Some(token) => {
                    mlua::MultiValue::from_vec(vec![Value::String(lua.create_string(token)?)])
                }
                None => mlua::MultiValue::new(),
            })
        })?,
    )?;
    // ClassicAPI's `unit/CreatureType.cpp` (a string, else the usage; nothing for no type) and
    // `unit/Pet.cpp`'s `UnitCreatedBySpell` (anything else than a string is no unit: nil).
    for (name, creature_type) in [("UnitCreatureTypeID", true), ("UnitCreatedBySpell", false)] {
        lua.globals().set(
            name,
            lua.create_function(move |lua, token: Value| {
                let token = match token_arg(&token, "Usage: UnitCreatureTypeID(\"unit\")") {
                    Ok(token) => token,
                    Err(error) if creature_type => return Err(error),
                    Err(_) => return Ok(mlua::MultiValue::from_vec(vec![Value::Nil])),
                };
                let value = super::auras::unit_guid(lua, &token)
                    .and_then(|guid| traits_of(lua, guid))
                    .map(|traits| {
                        if creature_type {
                            traits.creature_type
                        } else {
                            traits.created_by_spell
                        }
                    })
                    .filter(|value| *value != 0)
                    .map(|value| Value::Integer(i64::from(value)));
                Ok(match (value, creature_type) {
                    (Some(value), _) => mlua::MultiValue::from_vec(vec![value]),
                    (None, true) => mlua::MultiValue::new(),
                    (None, false) => mlua::MultiValue::from_vec(vec![Value::Nil]),
                })
            })?,
        )?;
    }
    // ClassicAPI's `unit/Flags.cpp` `UnitIsFeignDeath`: `UNIT_DYNAMIC_FLAGS` dead (0x20), the bit
    // the server sets for a feign; a value that is no string raises the usage.
    lua.globals().set(
        "UnitIsFeignDeath",
        lua.create_function(|lua, token: Value| {
            let token = token_arg(&token, "Usage: UnitIsFeignDeath(\"unit\")")?;
            let state =
                super::auras::unit_guid(lua, &token).and_then(|guid| focus::state(lua, guid));
            Ok(state.is_some_and(|state| state.dynamic_flags & 0x20 != 0))
        })?,
    )?;
    // ClassicAPI's `unit/Pet.cpp` `UnitIsMinion`: the owner (`OwnerGuid`: the charmer, else the
    // creator; [`Traits::minion_owner`]) is a player, or the unit is player-controlled and no
    // player itself; false for anything but a string.
    lua.globals().set(
        "UnitIsMinion",
        lua.create_function(|lua, token: Value| {
            let Value::String(token) = token else {
                return Ok(false);
            };
            let Some(guid) = super::auras::unit_guid(lua, &token.to_string_lossy()) else {
                return Ok(false);
            };
            let Some(state) = focus::state(lua, guid) else {
                return Ok(false);
            };
            let owner = owner_guid(lua, guid);
            let player_guid = |guid: u64| guid != 0 && guid >> 48 == 0;
            Ok(player_guid(owner) || (state.player_controlled && !state.is_player))
        })?,
    )?;
    // ClassicAPI's addon (`Util/PlayerUtil.lua`): `UnitGUID("player")`.
    lua.globals().set(
        "GetPlayerGuid",
        lua.create_function(|lua, ()| own_globals::call::<Value>(lua, "UnitGUID", "player"))?,
    )?;
    lua.globals().set(
        "GetUnitField",
        lua.create_function(|lua, (token, field): (String, String)| {
            let Some(raw) =
                super::auras::unit_guid(lua, &token).and_then(|guid| raw_unit(lua, guid))
            else {
                return Ok(Value::Nil);
            };
            match field.as_str() {
                "health" => Ok(raw
                    .health
                    .map_or(Value::Nil, |value| Value::Integer(i64::from(value)))),
                "aura" => Ok(Value::Table(
                    lua.create_sequence_from(raw.auras.iter().copied())?,
                )),
                "auraApplications" => Ok(Value::Table(
                    lua.create_sequence_from(raw.applications.iter().copied())?,
                )),
                _ => Err(mlua::Error::runtime(format!(
                    "unsupported pfUI unit field: {field}"
                ))),
            }
        })?,
    )?;
    // `spell/Info.cpp`: a number, else the usage; known when the first book holding the spell
    // (the player's before the pet's) is the one asked for.
    lua.globals().set(
        "IsSpellKnown",
        lua.create_function(|lua, (spell, pet): (Value, Value)| {
            let spell = crate::script::binding_abi::number_arg(
                lua,
                spell,
                "Usage: IsSpellKnown(spellID, [isPet])",
            )?;
            let pet = !matches!(pet, Value::Nil | Value::Boolean(false));
            Ok(book_slot(lua, spell).is_some_and(|(_, in_pet)| in_pet == pet))
        })?,
    )?;
    // `group/Info.cpp`: the party slots and the raid count as they stand at the call; the group
    // type argument is ignored.
    for (name, raid_only) in [("IsInGroup", false), ("IsInRaid", true)] {
        lua.globals().set(
            name,
            lua.create_function(move |lua, _: mlua::MultiValue| {
                let (grouped, raid) = super::group_events::membership(lua);
                Ok(if raid_only { raid } else { grouped })
            })?,
        )?;
    }
    // ClassicAPI's `unit/SubName.cpp`: the creature record's subname; nothing for a player, no
    // record or an empty one; a value that is no string raises the usage.
    lua.globals().set(
        "UnitSubName",
        lua.create_function(|lua, token: Value| {
            let token = token_arg(&token, "Usage: UnitSubName(\"unit\")")?;
            let guid = super::auras::unit_guid(lua, &token);
            let title = guid
                .and_then(|guid| focus::state(lua, guid))
                .and_then(|state| {
                    (!state.is_player)
                        .then_some(state.subtitle)
                        .flatten()
                        .filter(|title| !title.is_empty())
                });
            Ok(match title {
                Some(title) => {
                    mlua::MultiValue::from_vec(vec![Value::String(lua.create_string(&title)?)])
                }
                None => mlua::MultiValue::new(),
            })
        })?,
    )?;
    focus::install(lua)?;
    // `UnitPowerType(unit)` answers `powerType, powerToken`: the stock answer, a 1.12 slot, as its
    // type, then the type's token, which names the power in the `UNIT_POWER_*` events' payload. A
    // unit that does not resolve answers the stock 0, so "MANA".
    let stock: mlua::Function = lua.globals().get("UnitPowerType")?;
    lua.globals().set(
        "UnitPowerType",
        lua.create_function(move |lua, args: mlua::MultiValue| {
            let slot: Value = stock.call(args)?;
            let kind = power_type_of_slot(lua.coerce_number(slot)?.unwrap_or(0.0) as i32);
            Ok((kind, power_type_token(kind)))
        })?,
    )?;
    // `unit/Power.cpp`'s `ReadArgs`: a string token; the type nil (the display power) or a number
    // whose low byte is below 30; `unmodified` by truth; anything else raises the usage.
    for (name, maximum, usage) in [
        (
            "UnitPower",
            false,
            "Usage: local power = UnitPower(unitToken [, powerType, unmodified])",
        ),
        (
            "UnitPowerMax",
            true,
            "Usage: local maxPower = UnitPowerMax(unitToken [, powerType, unmodified])",
        ),
    ] {
        lua.globals().set(
            name,
            lua.create_function(move |lua, (token, kind, raw): (Value, Value, Value)| {
                let token = token_arg(&token, usage)?;
                let kind = power_type_arg(lua, kind, usage)?;
                let raw = !matches!(raw, Value::Nil | Value::Boolean(false));
                unit_power(lua, &token, kind, raw, maximum)
            })?,
        )?;
    }
    // `UnitPowerMissing`: `UnitPowerMax` minus the gated `UnitPower`, never clamped (3.80.2's);
    // `UnitPartialPower`: 1.12 keeps no partial power, 0 after the same argument checks.
    for (name, partial, usage) in [
        (
            "UnitPowerMissing",
            false,
            "Usage: local result = UnitPowerMissing(unitToken [, powerType, unmodified])",
        ),
        (
            "UnitPartialPower",
            true,
            "Usage: local partialPower = UnitPartialPower(unitToken [, powerType, unmodified])",
        ),
    ] {
        lua.globals().set(
            name,
            lua.create_function(move |lua, (token, kind, raw): (Value, Value, Value)| {
                let token = token_arg(&token, usage)?;
                let kind = power_type_arg(lua, kind, usage)?;
                if partial {
                    return Ok(0.0);
                }
                let raw = !matches!(raw, Value::Nil | Value::Boolean(false));
                let maximum = unit_power(lua, &token, kind, raw, true)?;
                let current = unit_power(lua, &token, kind, raw, false)?;
                Ok(f64::from(maximum) - f64::from(current))
            })?,
        )?;
    }
    // `UnitHasPowerType(unit, type)`: the type is required. A unit in view has it when the type has
    // a store on it (the player's: a nonzero maximum; any other unit's: its display power or
    // happiness; combo points: a rogue or druid player) and passes the current-value gate; a unit
    // out of view through the roster's one power.
    lua.globals().set(
        "UnitHasPowerType",
        lua.create_function(|lua, (token, kind): (Value, Value)| {
            const USAGE: &str = "Usage: local hasPower = UnitHasPowerType(unitToken, powerType)";
            let token = token_arg(&token, USAGE)?;
            let Some(kind) = power_type_arg(lua, kind, USAGE)? else {
                return Err(mlua::Error::runtime(USAGE));
            };
            has_power_type(lua, &token, kind)
        })?,
    )?;
    // `UnitPowerDisplayMod(type)`: the slot's display divisor, 1 for a type with no 1.12 store.
    lua.globals().set(
        "UnitPowerDisplayMod",
        lua.create_function(|lua, kind: Value| {
            let slot = lua
                .coerce_number(kind)?
                .and_then(|n| power_slot_of_type(n as i32 as i64));
            Ok(f64::from(slot.map_or(1, |slot| POWER_DIVISORS[slot])))
        })?,
    )?;
    // ClassicAPI's addon (`Util/PlayerUtil.lua`): `guid == GetPlayerGuid()`, a GUID string
    // compared as Lua compares it (a token is no GUID; nil matches nil before the world).
    lua.globals().set(
        "IsPlayerGuid",
        lua.create_function(|lua, guid: Value| {
            let player: Value = own_globals::call(lua, "GetPlayerGuid", ())?;
            Ok(guid == player)
        })?,
    )
}
