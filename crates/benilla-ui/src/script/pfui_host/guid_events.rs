//! `frame:RegisterGUIDEvent(event, guid, ...)`, `UnregisterGUIDEvent(event)` and
//! `IsGUIDEventRegistered(event)`: unit events by GUID, ClassicAPI's extension
//! (`frame/GuidEvent.cpp`).
//!
//! A GUID registration is kept apart from the frame's event registrations: `RegisterEvent`,
//! `RegisterUnitEvent`, `UnregisterEvent` and `IsEventRegistered` never see it, and the event walk
//! does not reach it. Each unit event for a unit goes to the frames that registered its GUID once,
//! with `arg1` the GUID ([`signal`]): the walk hands its token's unit over after its own listeners
//! ([`crate::script::tick::fire_event_into`]), and the layer's feeds signal the units no token
//! names (auras, powers, visibility). A unit with two tokens fires its event once per token, so a
//! GUID's listeners take one delivery of an event with one payload per frame: two events of a
//! name that differ in their arguments (two `UNIT_COMBAT` hits) both arrive.
//! `UnregisterAllEvents` drops the frame's GUID registrations too.
//!
//! Deviation: the DLL's `Unit::Signal` fires a unit's event to the GUID listeners once and then
//! to each token, where the walk here hands the unit over once per token and the copies are
//! dropped by their payload, so two events of one frame alike in every argument arrive once.

use std::collections::{HashMap, HashSet};

use mlua::{Lua, MultiValue, ObjectLike, Table, Value};

use crate::script::object::frame_handle_of;
use crate::script::{Model, ScriptValue};
use crate::widget::FrameHandle;

#[derive(Default)]
struct GuidEvents {
    /// Each frame's GUIDs for each event, in the order given.
    by_frame: HashMap<(FrameHandle, String), Vec<u64>>,
    /// The fire-time index, `g_byGuid`: each GUID's listeners (frame and event) in the order
    /// they started listening; a changed registration keeps the GUIDs it still names in place.
    listeners: Vec<(u64, FrameHandle, String)>,
    /// The `GetTime()` frame [`Self::delivered`] belongs to.
    delivered_at: f64,
    /// The events that went out this frame: the name, the GUID and the payload's key.
    delivered: HashSet<(String, u64, String)>,
}

/// A payload's key for the frame's delivered set: a scalar by its value, anything else by its
/// identity.
fn payload_key(rest: &[Value]) -> String {
    let mut key = String::new();
    for value in rest {
        match value {
            Value::Nil => key.push('n'),
            Value::Boolean(b) => key.push(if *b { 't' } else { 'f' }),
            Value::Integer(i) => key.push_str(&format!("#{}", *i as f64)),
            Value::Number(n) => key.push_str(&format!("#{n}")),
            Value::String(s) => {
                let bytes = s.as_bytes();
                key.push_str(&format!("s{}:", bytes.len()));
                key.push_str(&String::from_utf8_lossy(&bytes));
            }
            other => key.push_str(&format!("p{:p}", other.to_pointer())),
        }
        key.push('\u{1f}');
    }
    key
}

/// ClassicAPI's unit-event list (`frame/UnitEvent.cpp`'s `kUnitEvents`): 3.80.2's set, the 1.12
/// unit events it replaced, and ClassicAPI's own. Not every name starts with `UNIT_`; pfUI's
/// party-target frames register `INCOMING_RESURRECT_CHANGED` by GUID.
const UNIT_EVENTS: &[&str] = &[
    "ARENA_CROWD_CONTROL_SPELL_UPDATE",
    "HONOR_XP_UPDATE",
    "INCOMING_RESURRECT_CHANGED",
    "INCOMING_SUMMON_CHANGED",
    "KNOWN_TITLES_UPDATE",
    "LOSS_OF_CONTROL_ADDED",
    "LOSS_OF_CONTROL_UPDATE",
    "NAME_PLATE_UNIT_BEHIND_CAMERA_CHANGED",
    "PARTY_MEMBER_DISABLE",
    "PARTY_MEMBER_ENABLE",
    "PLAYER_DAMAGE_DONE_MODS",
    "PLAYER_FLAGS_CHANGED",
    "PLAYER_GAINS_VEHICLE_DATA",
    "PLAYER_GUILD_UPDATE",
    "PLAYER_LOSES_VEHICLE_DATA",
    "PLAYER_MAX_LEVEL_UPDATE",
    "PLAYER_PVP_KILLS_CHANGED",
    "PLAYER_PVP_RANK_CHANGED",
    "PLAYER_SPECIALIZATION_CHANGED",
    "PLAYER_TARGET_SET_ATTACKING",
    "PLAYER_TRIAL_XP_UPDATE",
    "PLAYER_XP_UPDATE",
    "PVP_TIMER_UPDATE",
    "READY_CHECK_CONFIRM",
    "UNIT_ABSORB_AMOUNT_CHANGED",
    "UNIT_ARENA_COOLDOWNS_UPDATE",
    "UNIT_ATTACK",
    "UNIT_ATTACK_POWER",
    "UNIT_ATTACK_SPEED",
    "UNIT_AURA",
    "UNIT_AURA_BLOCKED",
    "UNIT_AURA_BLOCK_LIST_CLEARED",
    "UNIT_CLASSIFICATION_CHANGED",
    "UNIT_COMBAT",
    "UNIT_CONNECTION",
    "UNIT_CTR_OPTIONS",
    "UNIT_DAMAGE",
    "UNIT_DEFENSE",
    "UNIT_DISPLAYPOWER",
    "UNIT_DISTANCE_CHECK_UPDATE",
    "UNIT_ENTERED_VEHICLE",
    "UNIT_ENTERING_VEHICLE",
    "UNIT_EXITED_VEHICLE",
    "UNIT_EXITING_VEHICLE",
    "UNIT_FACTION",
    "UNIT_FLAGS",
    "UNIT_FORM_CHANGED",
    "UNIT_HAPPINESS",
    "UNIT_HEALTH",
    "UNIT_HEALTH_FREQUENT",
    "UNIT_HEAL_ABSORB_AMOUNT_CHANGED",
    "UNIT_HEAL_PREDICTION",
    "UNIT_INVENTORY_CHANGED",
    "UNIT_IN_RANGE_UPDATE",
    "UNIT_LEVEL",
    "UNIT_MANA",
    "UNIT_MAXHEALTH",
    "UNIT_MAXPOWER",
    "UNIT_MAX_HEALTH_MODIFIERS_CHANGED",
    "UNIT_MODEL_CHANGED",
    "UNIT_NAME_UPDATE",
    "UNIT_OTHER_PARTY_CHANGED",
    "UNIT_PET",
    "UNIT_PET_EXPERIENCE",
    "UNIT_PET_TRAINING_POINTS",
    "UNIT_PHASE",
    "UNIT_PORTRAIT_UPDATE",
    "UNIT_POWER_BAR_HIDE",
    "UNIT_POWER_BAR_SHOW",
    "UNIT_POWER_BAR_TIMER_UPDATE",
    "UNIT_POWER_FREQUENT",
    "UNIT_POWER_UPDATE",
    "UNIT_QUEST_LOG_CHANGED",
    "UNIT_RANGEDDAMAGE",
    "UNIT_RANGED_ATTACK_POWER",
    "UNIT_RESISTANCES",
    "UNIT_SCALING_INFO_UPDATE",
    "UNIT_SPELLCAST_CHANNEL_START",
    "UNIT_SPELLCAST_CHANNEL_STOP",
    "UNIT_SPELLCAST_CHANNEL_UPDATE",
    "UNIT_SPELLCAST_DELAYED",
    "UNIT_SPELLCAST_EMPOWER_START",
    "UNIT_SPELLCAST_EMPOWER_STOP",
    "UNIT_SPELLCAST_EMPOWER_UPDATE",
    "UNIT_SPELLCAST_FAILED",
    "UNIT_SPELLCAST_FAILED_QUIET",
    "UNIT_SPELLCAST_INTERRUPTED",
    "UNIT_SPELLCAST_INTERRUPTIBLE",
    "UNIT_SPELLCAST_NOT_INTERRUPTIBLE",
    "UNIT_SPELLCAST_RETICLE_CLEAR",
    "UNIT_SPELLCAST_RETICLE_TARGET",
    "UNIT_SPELLCAST_SENT",
    "UNIT_SPELLCAST_START",
    "UNIT_SPELLCAST_STOP",
    "UNIT_SPELLCAST_SUCCEEDED",
    "UNIT_SPELL_DIMINISH_CATEGORY_STATE_UPDATED",
    "UNIT_SPELL_HASTE",
    "UNIT_STATS",
    "UNIT_TARGET",
    "UNIT_TARGETABLE_CHANGED",
    "UNIT_THREAT_LIST_UPDATE",
    "UNIT_THREAT_SITUATION_UPDATE",
    "UNIT_DYNAMIC_FLAGS",
    "UNIT_ENERGY",
    "UNIT_FOCUS",
    "UNIT_LOYALTY",
    "UNIT_MAXENERGY",
    "UNIT_MAXFOCUS",
    "UNIT_MAXHAPPINESS",
    "UNIT_MAXMANA",
    "UNIT_MAXRAGE",
    "UNIT_RAGE",
    "UNIT_AURA_DELTA",
    "UNIT_AREA_CHANGED",
    "UNIT_VISIBILITY_CHANGED",
];

/// The list's spelling of `event`, matched without case as `UnitEventName` does; `None` for an
/// event ClassicAPI does not take as a unit event.
pub(crate) fn unit_event_name(event: &str) -> Option<&'static str> {
    UNIT_EVENTS
        .iter()
        .copied()
        .find(|e| e.eq_ignore_ascii_case(event))
}

/// Whether ClassicAPI takes `event` as a unit event.
fn is_unit_event(event: &str) -> bool {
    unit_event_name(event).is_some()
}

/// The key a registration is kept under: the list's spelling, else the name as given.
fn event_key(event: &str) -> String {
    unit_event_name(event).map_or_else(|| event.to_string(), str::to_string)
}

/// A GUID as `UnitGUID` writes it.
pub(crate) fn guid_string(guid: u64) -> String {
    format!("0x{guid:016X}")
}

/// `Guid::Parse`: `0x` and 8 or 16 hex digits; 0 is no GUID.
fn parse_guid(text: &str) -> Option<u64> {
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))?;
    if !matches!(hex.len(), 8 | 16) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(hex, 16).ok().filter(|guid| *guid != 0)
}

impl GuidEvents {
    /// `Set`: makes `guids` the frame's GUIDs for `event` (none drops the registration); true
    /// when that changed anything.
    fn set(&mut self, frame: FrameHandle, event: &str, guids: Vec<u64>) -> bool {
        let key = (frame, event.to_string());
        let old = self.by_frame.get(&key).cloned().unwrap_or_default();
        if old == guids {
            return false;
        }
        self.listeners.retain(|(guid, f, e)| {
            !(*f == frame && e == event && old.contains(guid) && !guids.contains(guid))
        });
        for guid in guids.iter().filter(|guid| !old.contains(guid)) {
            self.listeners.push((*guid, frame, event.to_string()));
        }
        if guids.is_empty() {
            self.by_frame.remove(&key);
        } else {
            self.by_frame.insert(key, guids);
        }
        true
    }

    /// `StillListening`: whether the frame's registration for `event` still names `guid`.
    fn still_listening(&self, frame: FrameHandle, event: &str, guid: u64) -> bool {
        self.by_frame
            .get(&(frame, event.to_string()))
            .is_some_and(|guids| guids.contains(&guid))
    }
}

/// Whether any frame registered a GUID for `event`, so a walk with no listener of its own still
/// runs for them.
pub(crate) fn listened(lua: &Lua, event: &str) -> bool {
    is_unit_event(event)
        && lua
            .app_data_ref::<GuidEvents>()
            .is_some_and(|state| state.by_frame.keys().any(|(_, e)| e == event))
}

/// Whether some frame listens for `event` on `guid`.
pub(crate) fn listens(lua: &Lua, event: &str, guid: u64) -> bool {
    lua.app_data_ref::<GuidEvents>().is_some_and(|state| {
        state
            .by_frame
            .iter()
            .any(|((_, e), guids)| e == event && guids.contains(&guid))
    })
}

/// The unit a walk of `event` names in its first argument, when a frame registered its GUID for
/// the event.
pub(crate) fn unit_of(lua: &Lua, event: &str, arg1: Option<&ScriptValue>) -> Option<u64> {
    if !listened(lua, event) {
        return None;
    }
    let Some(ScriptValue::Str(token)) = arg1 else {
        return None;
    };
    let guid = super::auras::unit_guid(lua, token)?;
    listens(lua, event, guid).then_some(guid)
}

/// The GUIDs frames registered for `event`, in first-registered order.
pub(crate) fn guids_for(lua: &Lua, event: &str) -> Vec<u64> {
    let mut guids: Vec<u64> = Vec::new();
    if let Some(state) = lua.app_data_ref::<GuidEvents>() {
        for ((_, e), list) in &state.by_frame {
            if e == event {
                for guid in list {
                    if !guids.contains(guid) {
                        guids.push(*guid);
                    }
                }
            }
        }
    }
    guids.sort_unstable();
    guids
}

/// The GUIDs any frame registered for some event.
pub(crate) fn watched(lua: &Lua) -> Vec<u64> {
    let mut guids: Vec<u64> = lua
        .app_data_ref::<GuidEvents>()
        .map(|state| state.by_frame.values().flatten().copied().collect())
        .unwrap_or_default();
    guids.sort_unstable();
    guids.dedup();
    guids
}

/// The unit event `event` for `guid`, to the frames that registered the GUID: once per frame of
/// the clock, `arg1` the GUID and `rest` after it. `event` is set around the calls as a walk sets
/// it.
pub(crate) fn signal(lua: &Lua, event: &str, guid: u64, rest: &[ScriptValue]) {
    let rest: Vec<Value> = rest
        .iter()
        .filter_map(|value| value.clone().into_lua(lua).ok())
        .collect();
    signal_values(lua, event, guid, rest);
}

/// [`signal`] with a payload a [`ScriptValue`] cannot carry (a table).
pub(crate) fn signal_values(lua: &Lua, event: &str, guid: u64, rest: Vec<Value>) {
    let now = crate::script::clock::now(lua);
    let frames: Vec<FrameHandle> = {
        let Some(mut state) = lua.app_data_mut::<GuidEvents>() else {
            return;
        };
        let frames: Vec<FrameHandle> = state
            .listeners
            .iter()
            .filter(|(g, _, e)| *g == guid && e == event)
            .map(|(_, frame, _)| *frame)
            .collect();
        if frames.is_empty() {
            return;
        }
        if state.delivered_at != now {
            state.delivered_at = now;
            state.delivered.clear();
        }
        if !state
            .delivered
            .insert((event.to_string(), guid, payload_key(&rest)))
        {
            return;
        }
        frames
    };
    let Ok(arg1) = lua.create_string(guid_string(guid)) else {
        return;
    };
    let mut args = Vec::with_capacity(rest.len() + 1);
    args.push(Value::String(arg1));
    args.extend(rest);
    let globals = lua.globals();
    let saved = globals.get::<Value>("event").ok();
    let _ = globals.set("event", event);
    // A snapshot, asked again at each frame's turn: a handler can register and unregister.
    for frame in frames {
        let listening = lua
            .app_data_ref::<GuidEvents>()
            .is_some_and(|state| state.still_listening(frame, event, guid));
        if !listening {
            continue;
        }
        let id = lua
            .app_data_ref::<Model>()
            .and_then(|model| model.frame_to_id.get(&frame).copied());
        if let Some(id) = id {
            if let Err(e) =
                crate::script::event::fire_widget_handler(lua, id, "OnEvent", args.clone())
            {
                lua.app_data_mut::<Model>()
                    .expect("model")
                    .record_lua_error(&e);
            }
        }
    }
    if let Some(saved) = saved {
        let _ = globals.set("event", saved);
    }
}

/// "<name>:<method>(): <message>", the frame's name, else its type, as `RegisterUnitEvent`'s
/// errors read.
fn method_error(frame: &Table, method: &str, message: &str) -> mlua::Error {
    let name = frame
        .call_method::<Option<String>>("GetName", ())
        .ok()
        .flatten()
        .or_else(|| frame.call_method::<String>("GetObjectType", ()).ok())
        .unwrap_or_default();
    mlua::Error::runtime(format!("{name}:{method}(): {message}"))
}

/// A `lua_isstring` argument (a number too) as its text, `None` for anything else.
fn lua_string(lua: &Lua, value: Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.to_string_lossy()),
        Value::Integer(_) | Value::Number(_) => lua
            .coerce_string(value)
            .ok()
            .flatten()
            .map(|s| s.to_string_lossy()),
        _ => None,
    }
}

const REGISTER_USAGE: &str = "Usage: (\"event\", \"guid1\" [, \"guid2\", ...])";

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(GuidEvents::default());
    let frames: Table = lua.named_registry_value(super::super::REG_FRAME_METHODS)?;
    // The GUIDs replace the frame's earlier ones for the event; true when that changed them.
    frames.set(
        "RegisterGUIDEvent",
        lua.create_function(|lua, (this, args): (Table, MultiValue)| {
            let mut args = args.into_iter();
            let Some(event) = args.next().and_then(|v| lua_string(lua, v)) else {
                return Err(method_error(&this, "RegisterGUIDEvent", REGISTER_USAGE));
            };
            let Some(event) = unit_event_name(&event).map(str::to_string) else {
                return Err(method_error(
                    &this,
                    "RegisterGUIDEvent",
                    &format!("Attempt to register unknown event \"{event}\""),
                ));
            };
            // GUIDs up to the first value that is not a string, each once; a string that is no
            // GUID is dropped.
            let mut guids = Vec::new();
            for value in args {
                let text = match &value {
                    Value::String(s) => s.to_string_lossy(),
                    Value::Integer(_) | Value::Number(_) => value.to_string()?,
                    _ => break,
                };
                if let Some(guid) = parse_guid(&text).filter(|g| !guids.contains(g)) {
                    guids.push(guid);
                }
            }
            if guids.is_empty() {
                return Err(method_error(&this, "RegisterGUIDEvent", REGISTER_USAGE));
            }
            let frame = frame_handle_of(lua, &this)?;
            let mut state = lua.app_data_mut::<GuidEvents>().expect("installed");
            Ok(state.set(frame, &event, guids))
        })?,
    )?;
    frames.set(
        "UnregisterGUIDEvent",
        lua.create_function(|lua, (this, event): (Table, Value)| {
            let Some(event) = lua_string(lua, event) else {
                return Err(mlua::Error::runtime(
                    "bad argument #2 to 'UnregisterGUIDEvent' (Usage: self:UnregisterGUIDEvent(eventName))",
                ));
            };
            let frame = frame_handle_of(lua, &this)?;
            if let Some(event) = unit_event_name(&event) {
                lua.app_data_mut::<GuidEvents>()
                    .expect("installed")
                    .set(frame, event, Vec::new());
            }
            Ok(())
        })?,
    )?;
    // isRegistered, then the GUIDs in their order, or a nil second return.
    frames.set(
        "IsGUIDEventRegistered",
        lua.create_function(|lua, (this, event): (Table, Value)| {
            let Some(event) = lua_string(lua, event) else {
                return Err(mlua::Error::runtime(
                    "bad argument #2 to 'IsGUIDEventRegistered' (Usage: local isRegistered, (guids)* = self:IsGUIDEventRegistered(eventName))",
                ));
            };
            let frame = frame_handle_of(lua, &this)?;
            let guids = lua
                .app_data_ref::<GuidEvents>()
                .expect("installed")
                .by_frame
                .get(&(frame, event_key(&event)))
                .cloned();
            let Some(guids) = guids else {
                return Ok(MultiValue::from_vec(vec![Value::Boolean(false), Value::Nil]));
            };
            let mut out = vec![Value::Boolean(true)];
            for guid in guids {
                out.push(Value::String(lua.create_string(guid_string(guid))?));
            }
            Ok(MultiValue::from_vec(out))
        })?,
    )?;
    // UnregisterAllEvents drops the GUID registrations too.
    let unregister_all: mlua::Function = frames.get("UnregisterAllEvents")?;
    frames.set(
        "UnregisterAllEvents",
        lua.create_function(move |lua, (this, rest): (Table, MultiValue)| {
            unregister_all.call::<()>((this.clone(), rest))?;
            let frame = frame_handle_of(lua, &this)?;
            let mut state = lua.app_data_mut::<GuidEvents>().expect("installed");
            state.by_frame.retain(|(f, _), _| *f != frame);
            state.listeners.retain(|(_, f, _)| *f != frame);
            Ok(())
        })?,
    )?;
    Ok(())
}
