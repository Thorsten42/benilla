//! Observed cast/channel snapshots and the modern lifecycle event projection.
//!
//! Follows ClassicAPI's `spell/CastEvents.cpp`, `spell/Cast.cpp`.

use crate::script::{Model, ScriptValue};
use mlua::{Lua, MultiValue, Table, Value};
use std::collections::HashMap;

#[derive(Clone)]
pub struct Cast {
    pub spell_id: u32,
    pub name: String,
    pub rank: String,
    pub icon: Option<String>,
    /// For a spell with the placeholder icon, the item it was cast from (0 for none), whose icon
    /// the getters show ([`super::spell_icons::cast`]).
    pub cast_item: u32,
    /// For a spell with the placeholder icon, the item it makes (`CreatedItemID`), else 0.
    pub created_item: u32,
    pub start_ms: f64,
    pub end_ms: f64,
    pub tradeskill: bool,
    pub cast_guid: String,
    pub delay_ms: u32,
    pub channel: bool,
    /// An interrupt or a silence can stop it (`PreventionType` silence).
    pub silenceable: bool,
}

#[derive(Default)]
struct Extras(HashMap<u64, Cast>);

/// The channel a unit's `UNIT_CHANNEL_SPELL` shows when no channel of its was seen to begin
/// (`FindUnitChannel`'s field-only answer, `spell/Cast.cpp`): the spell, reported with no times.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldChannelQuery(pub u64);

impl crate::script::live::LiveQuery for FieldChannelQuery {
    type Answer = Cast;
}

/// `MakeCastUID` (`spell/CastEvents.cpp`): a real cast's UID, the UNIX second modulo 2^23 in the
/// low bits and a counter of the casts in that second above them.
fn cast_uid() -> u32 {
    static LAST: std::sync::Mutex<(u32, u32)> = std::sync::Mutex::new((0, 0));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as u32);
    let mut last = LAST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if last.0 == now {
        last.1 = last.1.wrapping_add(1);
    } else {
        *last = (now, 0);
    }
    (last.1 << 23) | (now & 0x7F_FFFF)
}

/// `BuildCastGuid` (`spell/CastEvents.cpp`): `Cast-<type>-0-0-0-<spellID>-<castUID>`, the spell
/// in field 6, which addons split out.
fn build_cast_guid(kind: u8, spell_id: u32, uid: u32) -> String {
    format!("Cast-{kind}-0-0-0-{spell_id}-{uid:010X}")
}

/// A real (type 3) cast's castGUID, with a fresh time-based UID.
pub fn new_cast_guid(spell_id: u32) -> String {
    build_cast_guid(3, spell_id, cast_uid())
}

/// A local-only failure's (type 2) castGUID: `++g_guidCounter`.
pub fn new_local_cast_guid(spell_id: u32) -> String {
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    build_cast_guid(2, spell_id, n)
}

/// Each caster's current cast's unit target, as its `SMSG_SPELL_START` named it.
#[derive(Default)]
struct Targets(HashMap<u64, u64>);

/// Replace the casts' unit targets, beside [`set_casts`].
pub fn set_cast_targets(lua: &Lua, targets: impl IntoIterator<Item = (u64, u64)>) {
    lua.set_app_data(Targets(targets.into_iter().collect()));
}

pub fn player_cast(lua: &Lua) -> Option<Cast> {
    let me = lua.app_data_ref::<Model>()?.unit_guids.player;
    lua.app_data_ref::<Extras>()?.0.get(&me).cloned()
}

pub fn set_casts(lua: &Lua, casts: impl IntoIterator<Item = (u64, Cast)>) {
    // The player's cast shows the castGUID its `UNIT_SPELLCAST_SENT` minted, once its first event
    // took it.
    let casts: Vec<(u64, Cast)> = casts
        .into_iter()
        .map(|(caster, mut cast)| {
            cast.cast_guid = shown_guid(lua, caster, &cast, false);
            (caster, cast)
        })
        .collect();
    if let Some(mut extras) = lua.app_data_mut::<Extras>() {
        extras.0.clear();
        extras.0.extend(casts);
    }
}

/// The unit token of a `(unit)` getter's argument 1 (`UnitArg`): a string or a number, else
/// `usage` is raised.
fn unit_arg(value: &Value, usage: &str) -> mlua::Result<String> {
    match value {
        Value::String(s) => Ok(s.to_string_lossy()),
        Value::Integer(n) => Ok(n.to_string()),
        Value::Number(n) => Ok(n.to_string()),
        _ => Err(mlua::Error::runtime(usage)),
    }
}

fn get_time_ms(lua: &Lua) -> f64 {
    lua.globals()
        .get::<mlua::Function>("GetTime")
        .and_then(|f| f.call::<f64>(()))
        .unwrap_or(0.0)
        * 1000.0
}

fn info(lua: &Lua, token: &str, channel: bool) -> mlua::Result<MultiValue> {
    let Some(guid) = super::auras::unit_guid(lua, token) else {
        return Ok(MultiValue::new());
    };
    // `ShownCastRecord` / `ShownChannelRecord`: a cast past its end reports nothing, even before
    // its clear lands.
    let now_ms = get_time_ms(lua);
    let tracked = lua.app_data_ref::<Extras>().and_then(|extras| {
        extras
            .0
            .get(&guid)
            .filter(|cast| cast.channel == channel && cast.end_ms > now_ms)
            .cloned()
    });
    let player = super::auras::unit_guid(lua, "player") == Some(guid);
    let (cast, timed) = match tracked {
        Some(cast) => (cast, true),
        // Another unit's channel seen only through its field: the spell, with nil times.
        None if channel && !player => {
            match crate::script::live::ask(lua, &FieldChannelQuery(guid)) {
                Some(cast) => (cast, false),
                None => return Ok(MultiValue::new()),
            }
        }
        None => return Ok(MultiValue::new()),
    };
    let mut values = vec![
        Value::String(lua.create_string(&cast.name)?),
        Value::String(lua.create_string(&cast.name)?),
        super::spell_icons::cast(lua, cast.icon.as_deref(), cast.cast_item, cast.created_item)
            .map(|icon| lua.create_string(icon))
            .transpose()?
            .map_or(Value::Nil, Value::String),
    ];
    if timed {
        values.extend([Value::Number(cast.start_ms), Value::Number(cast.end_ms)]);
    } else {
        values.extend([Value::Nil, Value::Nil]);
    }
    values.push(Value::Boolean(cast.tradeskill));
    if !channel {
        values.push(Value::String(lua.create_string(&cast.cast_guid)?));
    }
    values.push(Value::Boolean(super::interrupts::not_interruptible(
        lua, guid, &cast,
    )));
    values.push(Value::Integer(i64::from(cast.spell_id)));
    if !channel {
        values.extend([Value::Nil, Value::Integer(i64::from(cast.delay_ms))]);
    }
    Ok(MultiValue::from_vec(values))
}

/// The shown target of the unit argument 1 names (`ShownTargetForArg`): a string or a number,
/// else `usage` is raised.
fn shown_arg(lua: &Lua, unit: Value, usage: &str) -> mlua::Result<Option<u64>> {
    let token = match unit {
        Value::String(s) => s.to_string_lossy(),
        Value::Integer(n) => n.to_string(),
        Value::Number(n) => n.to_string(),
        _ => return Err(mlua::Error::runtime(usage)),
    };
    Ok(super::units::guid(lua, &token)?.and_then(|caster| shown_target(lua, caster)))
}

/// The unit target of `caster`'s cast while it runs (a channel with no end runs until cleared),
/// shown only when the target or the caster is player-controlled (`UNIT_FIELD_FLAGS` `0x8`).
fn shown_target(lua: &Lua, caster: u64) -> Option<u64> {
    let now_ms = get_time_ms(lua);
    let running = lua.app_data_ref::<Extras>().is_some_and(|extras| {
        extras
            .0
            .get(&caster)
            .is_some_and(|cast| (cast.channel && cast.end_ms == 0.0) || cast.end_ms > now_ms)
    });
    let target = lua
        .app_data_ref::<Targets>()
        .and_then(|targets| targets.0.get(&caster).copied())
        .filter(|&target| running && target != 0)?;
    (super::units::player_controlled(lua, target) || super::units::player_controlled(lua, caster))
        .then_some(target)
}

pub fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Extras::default());
    // ClassicAPI's spell-target functions, one reader shared (`ShownTargetGuid`): the unit target
    // of the unit's running cast, shown only when the target or the caster is player-controlled,
    // so an NPC casting at another NPC shows none.
    lua.globals().set(
        "UnitSpellTargetName",
        lua.create_function(|lua, unit: Value| {
            let target = shown_arg(
                lua,
                unit,
                "Usage: local targetName = UnitSpellTargetName(unit)",
            )?;
            Ok(target.and_then(|target| super::units::name_of(lua, target)))
        })?,
    )?;
    lua.globals().set(
        "UnitShouldDisplaySpellTargetName",
        lua.create_function(|lua, unit: Value| {
            let usage = "Usage: local result = UnitShouldDisplaySpellTargetName(unit)";
            Ok(shown_arg(lua, unit, usage)?.is_some())
        })?,
    )?;
    lua.globals().set(
        "UnitSpellTargetClass",
        lua.create_function(|lua, unit: Value| {
            let usage = "Usage: local classFilename = UnitSpellTargetClass(unit)";
            // Deviation: the DLL falls back to the name cache's class for a player it does not
            // hold; the layer reads the units it holds alone.
            Ok(shown_arg(lua, unit, usage)?
                .and_then(|target| super::units::class_file_of(lua, target)))
        })?,
    )?;
    lua.globals().set(
        "PlayerIsSpellTarget",
        lua.create_function(|lua, unit: Value| {
            let usage = "Usage: local result = PlayerIsSpellTarget(unit)";
            let me = super::auras::unit_guid(lua, "player");
            Ok(shown_arg(lua, unit, usage)?.is_some_and(|target| Some(target) == me))
        })?,
    )?;
    let api: Table = lua.globals().get("C_Spell")?;
    api.set(
        "UnitCastingInfo",
        lua.create_function(|lua, unit: Value| {
            info(
                lua,
                &unit_arg(&unit, "Usage: C_Spell.UnitCastingInfo(\"unit\")")?,
                false,
            )
        })?,
    )?;
    api.set(
        "UnitChannelInfo",
        lua.create_function(|lua, unit: Value| {
            info(
                lua,
                &unit_arg(&unit, "Usage: C_Spell.UnitChannelInfo(\"unit\")")?,
                true,
            )
        })?,
    )?;
    api.set(
        "ChannelInfo",
        lua.create_function(|lua, ()| info(lua, "player", true))?,
    )?;
    Ok(())
}

/// The castGUIDs `UNIT_SPELLCAST_SENT` minted: the last send's spell and GUID, which the player's
/// next cast of that spell takes, and each taken cast's own GUID with the minted one it shows.
#[derive(Default)]
struct SentCasts {
    serial: u64,
    pending: Option<(u32, String)>,
    /// `(cast's own GUID, minted GUID)`, newest last; a few casts back is plenty.
    aliases: std::collections::VecDeque<(String, String)>,
    /// The last sends, newest last.
    sends: std::collections::VecDeque<Send>,
}

/// `kCaptureCount` (`aura/ComboDuration.cpp`): the sends kept for their combo points.
const SENDS: usize = 8;

/// One player spell send: its serial (rising), spell, the combo points and their unit as it
/// left, and its `GetTime` second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Send {
    pub serial: u64,
    pub spell_id: u32,
    pub combo_points: u8,
    pub combo_target: u64,
    pub at: f64,
}

/// The sends after `serial`, oldest first.
pub fn sends_after(lua: &Lua, serial: u64) -> Vec<Send> {
    lua.app_data_ref::<SentCasts>().map_or_else(Vec::new, |s| {
        s.sends
            .iter()
            .filter(|x| x.serial > serial)
            .copied()
            .collect()
    })
}

/// `ConsumeCapturedCP` (`aura/ComboDuration.cpp`): the combo points `spell_id`'s newest send
/// carried, taken once (a re-cast replaces the capture); 0 for none, or for a send older than
/// `kCaptureTtlMs` (2 s) at `now`.
pub fn take_combo_points(lua: &Lua, spell_id: u32, now: f64) -> u8 {
    let Some(mut sent) = lua.app_data_mut::<SentCasts>() else {
        return 0;
    };
    let Some(send) = sent.sends.iter_mut().rev().find(|s| s.spell_id == spell_id) else {
        return 0;
    };
    let points = std::mem::take(&mut send.combo_points);
    if now - send.at >= 2.0 {
        0
    } else {
        points
    }
}

/// How many taken casts keep their minted GUID.
const SENT_ALIASES: usize = 16;

/// ClassicAPI's reticle watch (`spell/CastEvents.cpp`, `PollReticle`): the spell whose reticle
/// was reported, with its name and rank, and whether its send went out since.
#[derive(Default)]
struct Reticle {
    spell: u32,
    name: String,
    rank: String,
    placed: bool,
}

/// `PollReticle`, once a frame: `pending` is the spell the cursor waits on while the targeting
/// word stands (`VAR_SPELL_TARGETING_FLAGS`, `VAR_PENDING_CAST_SPELL`), with its name and rank,
/// `None` when no record names it. A reticle that comes up fires `UNIT_SPELLCAST_RETICLE_TARGET`;
/// one that goes without its spell's send (a cancel) fires `UNIT_SPELLCAST_RETICLE_CLEAR`, and one
/// its send cleared (a placement) fires nothing. Each is `("player", "", spellID, name, rank)`.
pub fn reticle(lua: &Lua, active: bool, pending: Option<(u32, String, String)>) {
    let fire = super::session::with(lua, |r: &mut Reticle| {
        if active {
            if r.spell != 0 {
                return None;
            }
            // The spell read as the reticle comes up; a frame that has none yet tries again.
            let (spell, name, rank) = pending.filter(|(spell, ..)| *spell != 0)?;
            *r = Reticle {
                spell,
                name: name.clone(),
                rank: rank.clone(),
                placed: false,
            };
            Some(("UNIT_SPELLCAST_RETICLE_TARGET", spell, name, rank))
        } else if r.spell != 0 {
            let gone = std::mem::take(r);
            (!gone.placed).then_some((
                "UNIT_SPELLCAST_RETICLE_CLEAR",
                gone.spell,
                gone.name,
                gone.rank,
            ))
        } else {
            None
        }
    });
    let Some((event, spell, name, rank)) = fire else {
        return;
    };
    if super::has_listeners(lua, event) {
        super::fire_pfui_event(
            lua,
            event,
            vec![
                ScriptValue::Str("player".into()),
                ScriptValue::Str(String::new()),
                ScriptValue::Int(i64::from(spell)),
                ScriptValue::Str(name),
                ScriptValue::Str(rank),
            ],
        );
    }
}

/// ClassicAPI's `UNIT_SPELLCAST_SENT` (`spell/CastEvents.cpp`, `OnSend`): the arguments for the
/// player's spell send, `unit, target, castGUID, spellID, spellName, rank`, for [`raise_sent`],
/// which names the target. The castGUID is minted here and pending: the
/// player's next START, CHANNEL_START, SUCCEEDED or FAILED of that spell takes it, and every later
/// event of that cast, and the cast getters, show it (`g_pendingGuid`). `combo` is the player's
/// combo points and their unit the instant the request leaves, before the server spends them, as
/// `Aura::ComboDuration` and Turtle's Carnage see them in `Spell::CastPacket`'s send: the caller
/// reads them, as no call is open here.
pub fn sent(
    lua: &Lua,
    spell_id: u32,
    name: String,
    rank: String,
    combo: (u8, u64),
) -> Vec<ScriptValue> {
    let (combo_points, combo_target) = combo;
    let at = lua
        .globals()
        .get::<mlua::Function>("GetTime")
        .and_then(|f| f.call::<f64>(()))
        .unwrap_or(0.0);
    // The send of the spell whose reticle is up places it: its clear is no cancel (`OnSend`).
    super::session::with(lua, |r: &mut Reticle| {
        if r.spell != 0 && r.spell == spell_id {
            r.placed = true;
        }
    });
    let cast_guid = {
        if lua.app_data_ref::<SentCasts>().is_none() {
            lua.set_app_data(SentCasts::default());
        }
        let mut sent = lua.app_data_mut::<SentCasts>().expect("set above");
        sent.serial += 1;
        let cast_guid = new_cast_guid(spell_id);
        sent.pending = Some((spell_id, cast_guid.clone()));
        let serial = sent.serial;
        sent.sends.push_back(Send {
            serial,
            spell_id,
            combo_points,
            combo_target,
            at,
        });
        if sent.sends.len() > SENDS {
            sent.sends.pop_front();
        }
        cast_guid
    };
    vec![
        ScriptValue::Str("player".into()),
        ScriptValue::Str(String::new()),
        ScriptValue::Str(cast_guid),
        ScriptValue::Int(i64::from(spell_id)),
        ScriptValue::Str(name),
        ScriptValue::Str(rank),
    ]
}

/// Raise `UNIT_SPELLCAST_SENT` with [`sent`]'s arguments, its `target` the first token naming the
/// cast's unit target as the event goes out, "" for none.
pub fn raise_sent(lua: &Lua, target: Option<u64>, mut args: Vec<ScriptValue>) {
    super::run_hosted(lua, move |lua| {
        let token =
            target.and_then(|guid| super::units::event_tokens(lua, guid).into_iter().next());
        if let (Some(token), Some(at)) = (token, args.get_mut(1)) {
            *at = ScriptValue::Str(token);
        }
        super::fire_pfui_event(lua, "UNIT_SPELLCAST_SENT", args);
    });
}

/// Whether a cast failure's `SpellCastResult` is one ClassicAPI reports as
/// `UNIT_SPELLCAST_FAILED_QUIET` rather than `UNIT_SPELLCAST_FAILED` (`spell/CastEvents.cpp`,
/// `IsQuietResult`): CHARMED (0x14), DONT_REPORT (0x17) and SPELL_IN_PROGRESS (0x61), the failures
/// the client shows no text for.
pub fn quiet_failure(reason: u8) -> bool {
    matches!(reason, 0x14 | 0x17 | 0x61)
}

/// The event and arguments of the player's cast refused before it left the client
/// (`Spell_C_SpellFailed` with nothing in flight, `CastEvents.cpp`): `UNIT_SPELLCAST_FAILED`, or
/// `_QUIET` for a quiet reason, with `unit, castGUID, spellID, spellName, rank` and a castGUID of
/// its own, since no send minted one.
pub fn refused(
    spell_id: u32,
    reason: u8,
    name: String,
    rank: String,
) -> (&'static str, Vec<ScriptValue>) {
    let cast_guid = new_local_cast_guid(spell_id);
    let event = if quiet_failure(reason) {
        "UNIT_SPELLCAST_FAILED_QUIET"
    } else {
        "UNIT_SPELLCAST_FAILED"
    };
    (
        event,
        vec![
            ScriptValue::Str("player".into()),
            ScriptValue::Str(cast_guid),
            ScriptValue::Int(i64::from(spell_id)),
            ScriptValue::Str(name),
            ScriptValue::Str(rank),
        ],
    )
}

/// The castGUID the player's cast shows: its minted one once taken, taking the pending one on a
/// cast's first event (`claim`).
fn shown_guid(lua: &Lua, caster: u64, cast: &Cast, claim: bool) -> String {
    if super::auras::unit_guid(lua, "player") != Some(caster) {
        return cast.cast_guid.clone();
    }
    let Some(mut sent) = lua.app_data_mut::<SentCasts>() else {
        return cast.cast_guid.clone();
    };
    if let Some((_, minted)) = sent.aliases.iter().find(|(own, _)| *own == cast.cast_guid) {
        return minted.clone();
    }
    if !claim
        || !sent
            .pending
            .as_ref()
            .is_some_and(|(spell, _)| *spell == cast.spell_id)
    {
        return cast.cast_guid.clone();
    }
    let (_, minted) = sent.pending.take().expect("checked");
    if sent.aliases.len() == SENT_ALIASES {
        sent.aliases.pop_front();
    }
    sent.aliases
        .push_back((cast.cast_guid.clone(), minted.clone()));
    minted
}

/// Fire once for each current stock token naming the caster, preserving legacy argN values.
pub fn event(lua: &Lua, caster: u64, kind: &str, cast: &Cast) {
    // `NextCastGuid`'s callers: a quiet failure takes a local GUID of its own instead.
    let claim = matches!(
        kind,
        "UNIT_SPELLCAST_START"
            | "UNIT_SPELLCAST_CHANNEL_START"
            | "UNIT_SPELLCAST_SUCCEEDED"
            | "UNIT_SPELLCAST_FAILED"
            | "UNIT_SPELLCAST_INTERRUPTED"
    );
    let cast_guid = shown_guid(lua, caster, cast, claim);
    crate::script::pfui_host::fire_unit_event(
        lua,
        kind,
        caster,
        vec![
            ScriptValue::Str(cast_guid),
            ScriptValue::Int(i64::from(cast.spell_id)),
            ScriptValue::Str(cast.name.clone()),
            ScriptValue::Str(cast.rank.clone()),
        ],
    );
}
