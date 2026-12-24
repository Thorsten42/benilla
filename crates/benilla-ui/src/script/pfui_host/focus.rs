//! Resolve extra tokens through live snapshots while reusing the stock read-only query ABI.
//! Aliases are private to one query and restored before addons regain control, including errors.
//!
//! Follows ClassicAPI's `unit/Focus.cpp`.

use super::{Metadata, Model, UnitState};
use crate::script::live::ask;
use crate::script::{ScriptCall, SelectionRequest, UnitStateAnswer, UnitStateQuery};

#[path = "unit_events.rs"]
mod events;
use mlua::{Function, Lua, MultiValue, Value};
use std::sync::{Arc, Mutex};

/// Session-owned focus survives a UI VM replacement, without saved-variable persistence.
#[derive(Clone, Default)]
pub struct FocusMemory(Arc<Mutex<Option<u64>>>);

impl FocusMemory {
    pub fn clear(&self) {
        self.set(None);
    }

    fn get(&self) -> Option<u64> {
        *self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn set(&self, guid: Option<u64>) {
        *self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = guid;
    }
}

pub(super) fn retained(lua: &Lua) -> Option<u64> {
    lua.app_data_ref::<FocusMemory>()
        .and_then(|memory| memory.get())
}

/// The layer's resolver ahead of the stock one: `Some` for a string of the layer's, with its unit
/// or nobody. One of the layer's token families that names a unit is that unit; then a name of
/// the player, the group or their pets ([`crate::script::pfui_host::unit_names`]); then a
/// family's token naming nobody.
pub(super) fn resolve(lua: &Lua, token: &str) -> Option<Option<u64>> {
    let family = family(lua, token);
    if matches!(family, Some(Some(_))) {
        return family;
    }
    crate::script::pfui_host::unit_names::resolve(lua, token).or(family)
}

fn family(lua: &Lua, token: &str) -> Option<Option<u64>> {
    // A Force target is hidden from `target` and every chain built on it
    // (`unit/TokenExtensions.cpp`, ahead of every other family).
    if token
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("target"))
    {
        use crate::script::pfui_host::soft_targets;
        return (soft_targets::target_chain(token) && soft_targets::hidden(lua)).then_some(None);
    }
    if !token
        .get(..2)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("0x"))
        && !token
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("focus"))
        && !token
            .get(..9)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("nameplate"))
        && !token
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("mark"))
        && !token
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("boss"))
        && !token
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("totem"))
        && !token
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("soft"))
        && !token
            .get(..3)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("any"))
    {
        return None;
    }
    let token = token.to_ascii_lowercase();
    if let Some(hex) = token.strip_prefix("0x") {
        return Some(if matches!(hex.len(), 8 | 16) {
            u64::from_str_radix(hex, 16).ok().filter(|guid| *guid != 0)
        } else {
            None
        });
    }
    // ClassicAPI's soft targets and their `any…` forms (`target/SoftUnit.cpp`, `SoftInteract.cpp`),
    // with a `target` chain after the base name.
    let soft = [
        "softenemy",
        "softfriend",
        "softinteract",
        "anyenemy",
        "anyfriend",
        "anyinteract",
        "anytarget",
    ]
    .into_iter()
    .chain(["anyleftinteract"])
    .filter(|name| token.starts_with(name))
    .max_by_key(|name| name.len());
    let (mut guid, mut suffix) = if let Some(name) = soft {
        (
            crate::script::pfui_host::soft_targets::base(lua, name)?,
            &token[name.len()..],
        )
    } else if let Some(rest) = token.strip_prefix("nameplate") {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let index = rest[..digits].parse::<usize>().ok();
        (
            index.and_then(|index| super::super::super::nameplate::pfui::guid(lua, index)),
            &rest[digits..],
        )
    } else if let Some(rest) = token.strip_prefix("boss") {
        // ClassicAPI's `boss1`..`boss5` (`unit/Boss.cpp`): the bosses of the encounter under way,
        // in the order they joined it. Another index is no token.
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let index = rest[..digits]
            .parse::<usize>()
            .ok()
            .filter(|index| (1..=5).contains(index))?;
        (
            lua.app_data_ref::<Metadata>()?
                .bosses
                .get(index - 1)
                .copied(),
            &rest[digits..],
        )
    } else if let Some(rest) = token.strip_prefix("totem") {
        // ClassicAPI's `totem1`..`totem4` (`totem/Tracker.cpp`): the totem bar's units, Fire,
        // Earth, Water, Air. Another index is no token.
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let index = rest[..digits]
            .parse::<usize>()
            .ok()
            .filter(|index| (1..=4).contains(index))?;
        (super::super::totems::guid(lua, index), &rest[digits..])
    } else if let Some(rest) = token.strip_prefix("mark") {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let index = rest[..digits]
            .parse::<u8>()
            .ok()
            .filter(|index| (1..=8).contains(index));
        let guid = index.and_then(|index| {
            ask(lua, &super::MarkedUnitQuery(index)).unwrap_or_else(|| {
                lua.app_data_ref::<Metadata>()?
                    .states
                    .values()
                    .find(|state| state.has_object && state.raid_target == index)
                    .map(|state| state.guid)
            })
        });
        (guid, &rest[digits..])
    } else {
        (
            lua.app_data_ref::<Metadata>()?.focus,
            token.strip_prefix("focus")?,
        )
    };
    if !suffix.len().is_multiple_of(6)
        || !suffix.as_bytes().chunks(6).all(|chunk| chunk == b"target")
    {
        return Some(None);
    }
    while !suffix.is_empty() {
        guid = guid
            .map(|guid| target_of(lua, guid))
            .filter(|guid| *guid != 0);
        suffix = &suffix[6..];
    }
    Some(guid)
}

/// What the feed last saw of the focus unit (`unit/Focus.cpp`'s watch): `Unseen` right after a
/// change (its state is accepted as is), `Gone` while a kept group member or pet is out of view
/// (its return counts as a fresh arrival), `Seen` with the last dead and unselectable state.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Watch {
    #[default]
    Unseen,
    Seen,
    Gone,
}

#[derive(Default)]
struct FocusWatch {
    watch: Watch,
    was_dead: bool,
    was_unselectable: bool,
}

/// `UNIT_FLAG_NOT_SELECTABLE`.
pub(super) const NOT_SELECTABLE: u32 = 0x0200_0000;

/// Whether `guid` is the player, the pet, a party or raid member or one of their pets: the engine's
/// rule for keeping a unit that left the object table (`FUN_UNIT_IS_GROUP_MEMBER_OR_PET`).
pub(super) fn group_member_or_pet(model: &Model, guid: u64) -> bool {
    let g = &model.unit_guids;
    guid == g.player
        || guid == g.pet
        || g.party.contains(&guid)
        || g.party_pets.contains(&guid)
        || g.raid.contains(&guid)
        || g.raid_pets.contains(&guid)
}

/// ClassicAPI's world-tick focus watch, 4.3.4's rules: the focus drops when its unit leaves the
/// object table and is no group member or pet, when it dies while not friendly to the player, or
/// when it turns unselectable; a unit already dead or unselectable when focused stays.
fn watch_focus(lua: &Lua) {
    let drop = {
        let Some(metadata) = lua.app_data_ref::<Metadata>() else {
            return;
        };
        let Some(guid) = metadata.focus else {
            return;
        };
        // A focus kept over a reload waits for the first feed before it can be missed.
        if metadata.restored_focus_pending && metadata.states.is_empty() {
            return;
        }
        let Some(mut watch) = lua.app_data_mut::<FocusWatch>() else {
            return;
        };
        match metadata.states.get(&guid).filter(|state| state.has_object) {
            None => {
                let model = lua.app_data_ref::<Model>().expect("model");
                if group_member_or_pet(&model, guid) {
                    watch.watch = Watch::Gone;
                    false
                } else {
                    true
                }
            }
            Some(state) => {
                let dead = state.dead;
                let unselectable = state.flags & NOT_SELECTABLE != 0;
                let arrived = watch.watch == Watch::Gone;
                let was_dead = !arrived && watch.was_dead;
                let was_unselectable = !arrived && watch.was_unselectable;
                // `Script_UnitIsFriend`'s reaction above 3, stored here one higher.
                let friendly = state.player_reaction >= 5;
                let drop = watch.watch != Watch::Unseen
                    && ((dead && !was_dead && !friendly) || (unselectable && !was_unselectable));
                if !drop {
                    watch.watch = Watch::Seen;
                    watch.was_dead = dead;
                    watch.was_unselectable = unselectable;
                }
                drop
            }
        }
    };
    if drop {
        focus(lua, None);
    }
}

pub(super) fn focus(lua: &Lua, guid: Option<u64>) {
    let changed = {
        let mut metadata = lua.app_data_mut::<Metadata>().expect("unit metadata");
        let changed = metadata.focus != guid;
        metadata.focus = guid;
        metadata.restored_focus_pending = false;
        changed
    };
    if changed {
        if let Some(mut watch) = lua.app_data_mut::<FocusWatch>() {
            *watch = FocusWatch::default();
        }
    }
    if let Some(memory) = lua.app_data_ref::<FocusMemory>() {
        memory.set(guid);
    }
    if changed {
        crate::script::pfui_host::fire_pfui_event(lua, "PLAYER_FOCUS_CHANGED", vec![]);
    }
}

/// The unit `guid` as of the call ([`super::unit_state`]): the lent host's reading, as the stock
/// getters take it, and the feed's row where no host is lent.
pub(in crate::script) fn state(lua: &Lua, guid: u64) -> Option<UnitState> {
    let query = UnitStateQuery {
        guid,
        player: false,
    };
    match ask(lua, &query) {
        Some(UnitStateAnswer::Held(state)) => Some(state),
        Some(UnitStateAnswer::Unheld(state)) => {
            (state.exists || state.name.is_some()).then_some(state)
        }
        None => fed(lua, guid),
    }
}

/// The unit `guid` as the frame's feed left it, which the changes that raise the layer's own
/// events are told by.
fn fed(lua: &Lua, guid: u64) -> Option<UnitState> {
    if let Some(state) = lua.app_data_ref::<Metadata>()?.states.get(&guid) {
        return Some(state.clone());
    }
    let model = lua.app_data_ref::<Model>()?;
    model
        .units_by_lower
        .values()
        .find(|state| state.guid == guid)
        .cloned()
        .or_else(|| model.units_by_guid.get(&guid).cloned())
}

/// The unit `guid`'s target as of the call, 0 for none or a unit not held.
pub(in crate::script) fn target_of(lua: &Lua, guid: u64) -> u64 {
    let mut live = None;
    crate::script::host::read_host(lua, |host| {
        host.read_unit_tokens(&mut |objects| live = Some(objects.target_of(guid)))
    });
    if let Some(target) = live {
        return target.unwrap_or(0);
    }
    lua.app_data_ref::<Metadata>()
        .and_then(|metadata| metadata.targets.get(&guid).copied())
        .unwrap_or(0)
}

pub(super) fn feed_states(lua: &Lua, states: impl IntoIterator<Item = (u64, UnitState, u64)>) {
    let guids_before = events::guid_snapshot(lua);
    let before = {
        let Some(mut metadata) = lua.app_data_mut::<Metadata>() else {
            return;
        };
        let before = events::Before {
            states: std::mem::take(&mut metadata.states),
            targets: std::mem::take(&mut metadata.targets),
        };
        for (guid, state, target) in states {
            metadata.states.insert(guid, state);
            metadata.targets.insert(guid, target);
        }
        before
    };
    events::dispatch(lua, &before);
    events::guid_dispatch(lua, guids_before, events::guid_snapshot(lua));
    watch_focus(lua);
}

pub(super) fn announce_restore(lua: &Lua) {
    let restored = {
        let Some(mut metadata) = lua.app_data_mut::<Metadata>() else {
            return;
        };
        let restored = metadata.restored_focus_pending
            && metadata
                .focus
                .and_then(|guid| metadata.states.get(&guid))
                .is_some_and(|state| state.exists);
        if restored {
            metadata.restored_focus_pending = false;
        }
        restored
    };
    if restored {
        crate::script::pfui_host::fire_pfui_event(lua, "PLAYER_FOCUS_CHANGED", vec![]);
    }
}

struct SavedAlias {
    token: &'static str,
    guid: u64,
    state: Option<UnitState>,
    added_held: Option<u64>,
}
struct Aliases<'a> {
    lua: &'a Lua,
    saved: Vec<SavedAlias>,
    /// The stock tokens borrowed, in turn.
    order: [&'static str; 2],
}
impl Drop for Aliases<'_> {
    fn drop(&mut self) {
        let mut model = self.lua.app_data_mut::<Model>().expect("model");
        for saved in self.saved.drain(..).rev() {
            match saved.state {
                Some(state) => {
                    model.units_by_lower.insert(saved.token.into(), state);
                }
                None => {
                    model.units_by_lower.remove(saved.token);
                }
            }
            if saved.token == "npc" {
                model.unit_guids.npc = saved.guid;
            } else {
                model.unit_guids.mouseover = saved.guid;
            }
            if let Some(guid) = saved.added_held {
                model.unit_guids.held.remove(&guid);
            }
        }
    }
}

impl Aliases<'_> {
    fn token(&mut self, guid: Option<u64>) -> String {
        let Some(guid) = guid else {
            return String::new();
        };
        if let Some(token) = stock_token(self.lua, guid) {
            return token;
        }
        // `mouseover` reads the VM's own global (`LiveGlobals::mouseover`); `npc` reads the
        // client's interaction global whenever a host is lent, so it serves only as the second.
        let token = self.order[self.saved.len().min(1)];
        let replacement = state(self.lua, guid);
        let mut model = self.lua.app_data_mut::<Model>().expect("model");
        let old = model.units_by_lower.remove(token);
        if let Some(state) = replacement {
            model.units_by_lower.insert(token.into(), state);
        }
        let old_guid = if token == "npc" {
            std::mem::replace(&mut model.unit_guids.npc, guid)
        } else {
            std::mem::replace(&mut model.unit_guids.mouseover, guid)
        };
        let added_held = if let std::collections::hash_map::Entry::Vacant(entry) =
            model.unit_guids.held.entry(guid)
        {
            entry.insert(0);
            Some(guid)
        } else {
            None
        };
        self.saved.push(SavedAlias {
            token,
            guid: old_guid,
            state: old,
            added_held,
        });
        token.into()
    }
}

/// A stock token that names the unit `guid` now, if one does.
pub(super) fn stock_token(lua: &Lua, guid: u64) -> Option<String> {
    let tokens = super::stock_tokens(lua, guid);
    let model = lua.app_data_ref::<Model>().expect("model");
    // A group row names its member in view or not; the others are read as a unit.
    tokens.into_iter().find(|token| {
        token.starts_with("party")
            || token.starts_with("raid")
            || crate::script::unit::view(lua, &model, token).is_some()
    })
}

/// The stock token to queue for the host in place of the layer token `token`: one that names the
/// same unit, else the empty token, which names nobody. `None` for a token the stock resolver
/// reads itself.
fn queued_token(lua: &Lua, token: &Value) -> Option<String> {
    let Value::String(token) = token else {
        return None;
    };
    let guid = resolve(lua, &token.to_string_lossy())?;
    Some(
        guid.and_then(|guid| stock_token(lua, guid))
            .unwrap_or_default(),
    )
}

/// The token of a stock `Unknown unit name` raise.
fn unknown_unit(err: &mlua::Error) -> Option<String> {
    const RAISE: &str = "Unknown unit name: ";
    let text = err.to_string();
    let at = text.find(RAISE)? + RAISE.len();
    Some(text[at..].lines().next().unwrap_or_default().to_string())
}

/// A verb's stock call for a string no grammar knows: 1.12's resolver raises `Unknown unit name`,
/// and the DLL asks it under protection and turns the raise into "no unit"
/// (`unit/TokenExtensions.cpp`, "Unknown strings"), where the verb does nothing.
fn quiet(outcome: mlua::Result<()>) -> mlua::Result<()> {
    match outcome {
        Err(err) if unknown_unit(&err).is_some() => Ok(()),
        outcome => outcome,
    }
}

/// A getter's stock call with the same rule: the string the stock resolver raised for is passed
/// again as the empty token, which names nobody, so the getter gives its own answer for no unit.
///
/// Deviation: a number passed as a unit still raises, where the DLL's hook sees its text and
/// answers "no unit", because the retry only replaces a string argument.
fn quiet_call(lua: &Lua, original: &Function, args: MultiValue) -> mlua::Result<MultiValue> {
    use crate::script::{parse_unit_token, UnitTokenParse};
    let suspect = args.iter().any(|value| match value {
        Value::String(text) => matches!(
            parse_unit_token(&text.to_string_lossy()),
            UnitTokenParse::Unknown
        ),
        _ => false,
    });
    if !suspect {
        return original.call::<MultiValue>(args);
    }
    let mut args: Vec<Value> = args.into_iter().collect();
    for _ in 0..args.len() {
        let err = match original.call::<MultiValue>(MultiValue::from_vec(args.clone())) {
            Err(err) => err,
            outcome => return outcome,
        };
        let Some(token) = unknown_unit(&err) else {
            return Err(err);
        };
        let Some(slot) = args
            .iter_mut()
            .find(|value| matches!(value, Value::String(text) if text.to_string_lossy() == token))
        else {
            return Err(err);
        };
        *slot = Value::String(lua.create_string("")?);
    }
    original.call::<MultiValue>(MultiValue::from_vec(args))
}

pub(super) fn call(lua: &Lua, original: &Function, args: MultiValue) -> mlua::Result<MultiValue> {
    if !args.iter().any(|value| match value {
        Value::String(token) => resolve(lua, &token.to_string_lossy()).is_some(),
        _ => false,
    }) {
        return quiet_call(lua, original, args);
    }
    // A call that names the mouseover itself keeps it; its custom token borrows `npc`.
    let names_mouseover = args.iter().any(|value| match value {
        Value::String(token) => {
            let token = token.to_string_lossy();
            resolve(lua, &token).is_none()
                && token
                    .get(..9)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("mouseover"))
        }
        _ => false,
    });
    let mut aliases = Aliases {
        lua,
        saved: vec![],
        order: if names_mouseover {
            ["npc", "mouseover"]
        } else {
            ["mouseover", "npc"]
        },
    };
    let mut replaced = Vec::new();
    for arg in args {
        let custom = if let Value::String(token) = &arg {
            resolve(lua, &token.to_string_lossy())
        } else {
            None
        };
        replaced.push(if let Some(guid) = custom {
            Value::String(lua.create_string(aliases.token(guid))?)
        } else {
            arg
        });
    }
    quiet_call(lua, original, MultiValue::from_vec(replaced))
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(FocusWatch::default());
    let globals = lua.globals();
    for name in [
        "UnitExists",
        "UnitIsVisible",
        "UnitIsTapped",
        "UnitIsTappedByPlayer",
        "UnitIsPartyLeader",
        "UnitName",
        "UnitHealth",
        "UnitHealthMax",
        "UnitLevel",
        "UnitIsCorpse",
        "UnitCanAttack",
        "UnitCanAssist",
        "UnitIsDead",
        "UnitIsGhost",
        "UnitIsDeadOrGhost",
        "UnitReaction",
        "UnitIsEnemy",
        "UnitIsFriend",
        "UnitIsCivilian",
        "UnitPlayerControlled",
        "UnitIsPlayer",
        "UnitIsPlusMob",
        "UnitIsUnit",
        "UnitAffectingCombat",
        "UnitInRaid",
        "UnitInParty",
        "UnitCanCooperate",
        "UnitIsConnected",
        "UnitIsPVP",
        "UnitIsPVPFreeForAll",
        "UnitPVPName",
        "UnitPVPRank",
        "UnitFactionGroup",
        "UnitRace",
        "UnitClass",
        "UnitHasRelicSlot",
        "UnitSex",
        "UnitCreatureType",
        "UnitClassification",
        "UnitPowerType",
        "UnitMana",
        "UnitManaMax",
        "UnitIsCharmed",
        "UnitBuff",
        "UnitDebuff",
        "GetComboPoints",
        "GetGuildInfo",
        "GetRaidTargetIndex",
        // The rest of the bindings that read a unit token: the DLL extends the resolver itself
        // (`unit/TokenExtensions.cpp`), so each of them takes the new tokens.
        "UnitXP",
        "UnitXPMax",
        "UnitStat",
        "UnitArmor",
        "UnitDefense",
        "UnitDamage",
        "UnitAttackSpeed",
        "UnitAttackPower",
        "UnitAttackBothHands",
        "UnitRangedAttack",
        "UnitRangedDamage",
        "UnitRangedAttackPower",
        "UnitResistance",
        "UnitCharacterPoints",
        "UnitCreatureFamily",
        "UnitIsTrivial",
        "UnitOnTaxi",
        "UnitPlayerOrPetInParty",
        "UnitPlayerOrPetInRaid",
        "CheckInteractDistance",
        "CanInspect",
        "NotifyInspect",
        "GetInventoryItemTexture",
        "GetInventoryItemLink",
        "GetInventoryItemCount",
        "GetInventoryItemQuality",
        "GetInventoryItemBroken",
        "GetInventoryItemCooldown",
        "GetPlayerMapPosition",
        "SpellCanTargetUnit",
        // The verbs that resolve their unit inside the call.
        "InitiateTrade",
        "InviteToParty",
        "UninviteFromParty",
        "PromoteToPartyLeader",
        "StartDuelUnit",
        "SetRaidTarget",
    ] {
        let original: Function = globals.get(name)?;
        if name == "UnitName" {
            // A token that names a unit by guid has a name on the reference even when no object
            // is held for it: the name cache's, else `UNKNOWNOBJECT` (`0x517216`); nil is for
            // GUID 0 alone. The stock binding answers nil there, and pfUI, having resolved a
            // token from a tooltip's guid, passes the name straight to `gsub`.
            globals.set(
                name,
                lua.create_function(move |lua, args: MultiValue| {
                    let token = match args.front() {
                        Some(Value::String(token)) => Some(token.to_string_lossy()),
                        _ => None,
                    };
                    let results = call(lua, &original, args)?;
                    if !matches!(results.front(), None | Some(Value::Nil)) {
                        return Ok(results);
                    }
                    let named = token.is_some_and(|token| {
                        super::guid(lua, &token).is_ok_and(|g| g.is_some_and(|g| g != 0))
                    });
                    if !named {
                        return Ok(results);
                    }
                    let unknown = lua.globals().get::<Value>("UNKNOWNOBJECT")?;
                    Ok(match unknown {
                        Value::String(_) => MultiValue::from_vec(vec![unknown, Value::Nil]),
                        _ => results,
                    })
                })?,
            )?;
            continue;
        }
        globals.set(
            name,
            lua.create_function(move |lua, args: MultiValue| call(lua, &original, args))?,
        )?;
    }
    // The verbs whose token the host reads after the call, when an alias is gone.
    let original: Function = globals.get("AssistUnit")?;
    globals.set(
        "AssistUnit",
        lua.create_function(move |lua, token: Value| {
            let custom = match &token {
                Value::String(token) => {
                    let token = token.to_string_lossy();
                    // A name takes its hop after a dash (`Feral-target`).
                    resolve(lua, &token).map(|_| {
                        resolve(lua, &format!("{token}target"))
                            .or_else(|| resolve(lua, &format!("{token}-target")))
                            .flatten()
                    })
                }
                _ => None,
            };
            let Some(assisted) = custom else {
                return quiet(original.call::<()>(token));
            };
            // Deviation: a layer token naming no unit shows no "You have no target." line, which
            // the host writes for a stock token.
            if let Some(guid) = assisted {
                let may_cast =
                    crate::script::protected::gate(lua, crate::script::protected::Tag::CAST);
                crate::script::calls::submit(
                    lua,
                    ScriptCall::Select {
                        request: SelectionRequest::PfuiGuid(guid),
                        may_cast,
                    },
                )?;
            }
            Ok(())
        })?,
    )?;
    let original: Function = globals.get("SpellTargetUnit")?;
    globals.set(
        "SpellTargetUnit",
        lua.create_function(move |lua, token: Value| {
            let custom = match &token {
                Value::String(token) => resolve(lua, &token.to_string_lossy()),
                _ => None,
            };
            match custom {
                None => quiet(original.call::<()>(token)),
                // The stock checks, in their order, then the selection's bind: with the cursor
                // up it hands the unit to the waiting spell and the selection stays.
                Some(Some(guid))
                    if crate::script::protected::gate(lua, crate::script::protected::Tag::CAST)
                        && crate::script::action::spell_targeting(lua) =>
                {
                    crate::script::calls::submit(
                        lua,
                        ScriptCall::Select {
                            request: SelectionRequest::PfuiGuid(guid),
                            may_cast: true,
                        },
                    )
                }
                Some(Some(_)) => Ok(()),
                // Nobody: the stock verb ends the cast with "Out of range.".
                Some(None) => original.call::<()>(""),
            }
        })?,
    )?;
    // Deviation: `FollowUnit` and `DropItemOnUnit` reach a layer token's unit only while a stock
    // token names it too (the target, a group member, the mouseover); the host takes these two by
    // token after the call, and another unit reads as nobody.
    for name in ["FollowUnit", "DropItemOnUnit"] {
        let original: Function = globals.get(name)?;
        globals.set(
            name,
            lua.create_function(move |lua, token: Value| match queued_token(lua, &token) {
                Some(stock) => original.call::<()>(stock),
                None => quiet(original.call::<()>(token)),
            })?,
        )?;
    }
    // The widget methods that read a unit token.
    let tooltip: mlua::Table =
        lua.named_registry_value(crate::script::tooltip::REG_TOOLTIP_METHODS)?;
    for name in ["SetUnitBuff", "SetUnitDebuff", "SetInventoryItem"] {
        let original: Function = tooltip.get(name)?;
        tooltip.set(
            name,
            lua.create_function(move |lua, args: MultiValue| call(lua, &original, args))?,
        )?;
    }
    for table in [
        crate::script::modelframe::REG_PLAYERMODEL_METHODS,
        crate::script::dressup::REG_DRESSUPMODEL_METHODS,
    ] {
        let Some(methods) = lua.named_registry_value::<Option<mlua::Table>>(table)? else {
            continue;
        };
        if let Value::Function(original) = methods.raw_get::<Value>("SetUnit")? {
            methods.set(
                "SetUnit",
                lua.create_function(move |lua, args: MultiValue| call(lua, &original, args))?,
            )?;
        }
    }
    globals.set(
        "FocusUnit",
        lua.create_function(|lua, token: Value| {
            // `lua_isstring` (a number too), else "target", as `/focus` does.
            let token = match &token {
                Value::String(s) => Some(s.to_string_lossy()),
                Value::Integer(_) | Value::Number(_) => {
                    lua.coerce_string(token)?.map(|s| s.to_string_lossy())
                }
                _ => None,
            };
            // Whatever the token names, a group member out of view included.
            let guid = super::super::auras::unit_guid(lua, token.as_deref().unwrap_or("target"))
                .filter(|guid| *guid != 0);
            focus(lua, guid);
            Ok(())
        })?,
    )?;
    globals.set(
        "ClearFocus",
        lua.create_function(|lua, ()| {
            focus(lua, None);
            Ok(())
        })?,
    )?;
    let original: Function = globals.get("TargetUnit")?;
    globals.set(
        "TargetUnit",
        lua.create_function(move |lua, token: String| {
            if let Some(guid) = resolve(lua, &token) {
                if let Some(guid) = guid {
                    // The gate's tag 2, which the selection's bind asks while the cursor is up.
                    let may_cast =
                        crate::script::protected::gate(lua, crate::script::protected::Tag::CAST);
                    crate::script::calls::submit(
                        lua,
                        ScriptCall::Select {
                            request: SelectionRequest::PfuiGuid(guid),
                            may_cast,
                        },
                    )?;
                }
                Ok(())
            } else {
                quiet(original.call::<()>(token))
            }
        })?,
    )
}
