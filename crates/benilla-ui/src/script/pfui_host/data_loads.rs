//! ClassicAPI's explicit data loads for items and quests, the asks `AsyncCallbackSystem` (the
//! embedded addon's `Util/AsyncCallbackSystem.lua`) and the `Item`/`Quest` mixins drive.
//!
//! `C_Item.RequestLoadItemDataByID(item)` / `RequestLoadItemData(location)` (`item/Data.cpp`):
//! `ITEM_DATA_LOAD_RESULT(itemID, success)` for each call, at once inside the call when the record
//! is cached or the ID is 0 or less, else when the server's answer lands, once per call made
//! while it waited. `GET_ITEM_INFO_RECEIVED`, the implicit loads' event, stays as it is. The
//! by-ID call raises its usage error for anything but a number or a string; the location call for
//! a malformed location and for one holding no item.
//!
//! `C_QuestLog.RequestLoadQuestByID(questID)` (`quest/Data.cpp`): `QUEST_DATA_LOAD_RESULT(questID,
//! true)` at once for a cached record, else when it lands, whatever the cache said; anything
//! `lua_isnumber` refuses raises the usage error. `C_QuestLog.IsQuestDataCachedByID(questID)`:
//! whether the record is cached, false for anything not a number above 0, never an error.
//!
//! The creature, game object and player caches (`creature/Info.cpp`, `gameobject/Info.cpp`,
//! `player/Info.cpp`, through the DLL's `Cache::QueryLoad`): `GetCreatureInfoByID` and
//! `GetGameObjectInfoByID` peek the host's cache at the call and never ask; the `RequestLoad*`
//! calls answer `false` for an ID below 1 (a GUID that is not a player's), fire their result at
//! once inside the call for a cached record, and otherwise ask the cache and wait. An answer for a
//! waited ID is queued as it lands and reported at the end of the frame (the world tick): a
//! creature or a game object once however many calls waited, a player once per call.
//! `CREATURE_DATA_LOAD_RESULT(creatureID, success)`, `GAMEOBJECT_DATA_LOAD_RESULT(gameObjectID,
//! success)`, `PLAYER_DATA_LOAD_RESULT(guid, success)`; a refusal is `false`.
//!
//! Follows ClassicAPI's `item/Data.cpp`, `quest/Data.cpp`, `creature/Info.cpp`,
//! `gameobject/Info.cpp`, `player/Info.cpp`.
// Deviation: the DLL's queue holds a query back until the world has settled after a loading
// screen, sends it again after a few silent seconds and fails the ID after a few silent sends;
// here the cache asks at once, never again while the query is in flight, and an ID the server
// never answers waits for the session.

use std::collections::{HashMap, HashSet};

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::live::{ask, LiveQuery};
use crate::script::{Model, PlayerNameQuery, RecordAsk, ScriptValue};

#[derive(Default)]
struct Pending {
    /// Calls waiting on each item's record.
    items: HashMap<u32, u32>,
    /// Calls waiting on each quest's record.
    quests: HashMap<u32, u32>,
    /// Creature entries asked for and not answered yet.
    creatures: HashSet<u32>,
    /// Game object entries asked for and not answered yet.
    objects: HashSet<u32>,
    /// Calls waiting on each player's name record, by guid.
    players: HashMap<u64, u32>,
    /// The waited answers that landed this frame, in the order they landed.
    answered: Vec<Answered>,
}

/// One waited answer, reported at the frame's end.
enum Answered {
    Creature(u32, bool),
    Object(u32, bool),
    /// The guid, the result and the calls that waited.
    Player(u64, bool, u32),
}

/// A creature template as the creature cache holds it (`OFF_CREATURE_*`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CreatureRecord {
    pub name: String,
    /// The title under the name; empty for none.
    pub sub_name: String,
    pub creature_type: u32,
    pub family: u32,
    /// The template's rank as stored: 0 normal, 1 elite, 2 rare elite, 3 world boss, 4 rare.
    pub rank: u32,
    pub display_id: u32,
    /// The template's type flags (`OFF_CREATURE_TYPE_FLAGS`); bit 0x8 keeps wound animations off.
    pub type_flags: u32,
}

/// The creature cache's record for an entry at the call, read only: `None` while it is not cached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreatureRecordQuery(pub u32);

impl LiveQuery for CreatureRecordQuery {
    type Answer = Option<CreatureRecord>;
}

/// A game object template as the object cache holds it (`OFF_GAMEOBJECT_*`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameObjectRecord {
    pub name: String,
    pub type_id: u32,
    pub display_id: u32,
}

/// The object cache's record for an entry at the call, read only: `None` while it is not cached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameObjectRecordQuery(pub u32);

impl LiveQuery for GameObjectRecordQuery {
    type Answer = Option<GameObjectRecord>;
}

/// The creature cache's record for `entry` now; `None` uncached or with no host to read.
pub fn creature_record(lua: &Lua, entry: u32) -> Option<CreatureRecord> {
    ask(lua, &CreatureRecordQuery(entry)).flatten()
}

/// The object cache's record for `entry` now; `None` uncached or with no host to read.
pub fn object_record(lua: &Lua, entry: u32) -> Option<GameObjectRecord> {
    ask(lua, &GameObjectRecordQuery(entry)).flatten()
}

/// Whether the player-name cache holds `guid`'s record now (`Cache::QueryLoad::IsCached`).
fn player_cached(lua: &Lua, guid: u64) -> bool {
    ask(lua, &PlayerNameQuery(guid)).flatten().is_some()
}

fn fire(lua: &Lua, event: &str, id: i64, success: Option<bool>) {
    super::fire_pfui_event(
        lua,
        event,
        vec![
            ScriptValue::Int(id),
            success.map_or(ScriptValue::Nil, ScriptValue::Bool),
        ],
    );
}

fn request_item(lua: &Lua, id: Option<i64>) -> mlua::Result<()> {
    let Some(id) = id else { return Ok(()) };
    let entry = u32::try_from(id).ok().filter(|id| *id > 0);
    let Some(entry) = entry else {
        fire(lua, "ITEM_DATA_LOAD_RESULT", id, Some(false));
        return Ok(());
    };
    let cached = lua
        .app_data_ref::<Model>()
        .expect("model")
        .item_templates
        .contains_key(&entry);
    if cached {
        fire(lua, "ITEM_DATA_LOAD_RESULT", id, Some(true));
        return Ok(());
    }
    *lua.app_data_mut::<Pending>()
        .expect("installed")
        .items
        .entry(entry)
        .or_default() += 1;
    let _ = crate::script::calls::ask(
        lua,
        RecordAsk::Item {
            entry,
            owner: 0,
            callback: crate::script::ItemCallback::Extension,
        },
    );
    Ok(())
}

/// The host's item answer: each call that waited on it gets its result.
pub(crate) fn item_landed(lua: &Lua, item_id: u32, success: bool) {
    let waiting = lua
        .app_data_mut::<Pending>()
        .and_then(|mut pending| pending.items.remove(&item_id))
        .unwrap_or(0);
    for _ in 0..waiting {
        fire(
            lua,
            "ITEM_DATA_LOAD_RESULT",
            i64::from(item_id),
            Some(success),
        );
    }
}

/// Quest records landed: each call that waited on one gets its result.
pub fn quests_landed(lua: &Lua, ids: &[u32]) {
    for &id in ids {
        let waiting = lua
            .app_data_mut::<Pending>()
            .and_then(|mut pending| pending.quests.remove(&id))
            .unwrap_or(0);
        for _ in 0..waiting {
            fire(lua, "QUEST_DATA_LOAD_RESULT", i64::from(id), Some(true));
        }
    }
}

/// The creature cache answered `entry` (a refusal is not `success`): queued for the frame's report
/// when a call waits on it.
pub fn creature_answered(lua: &Lua, entry: u32, success: bool) {
    if let Some(mut pending) = lua.app_data_mut::<Pending>() {
        if pending.creatures.remove(&entry) {
            pending.answered.push(Answered::Creature(entry, success));
        }
    }
}

/// The object cache answered `entry`, as [`creature_answered`].
pub fn object_answered(lua: &Lua, entry: u32, success: bool) {
    if let Some(mut pending) = lua.app_data_mut::<Pending>() {
        if pending.objects.remove(&entry) {
            pending.answered.push(Answered::Object(entry, success));
        }
    }
}

/// The player-name cache answered `guid` (an empty name is a refusal), as [`creature_answered`].
pub fn player_answered(lua: &Lua, guid: u64, success: bool) {
    if let Some(mut pending) = lua.app_data_mut::<Pending>() {
        if let Some(calls) = pending.players.remove(&guid) {
            pending
                .answered
                .push(Answered::Player(guid, success, calls));
        }
    }
}

/// The frame's end (the DLL's world tick): each answer that landed since, in landing order.
pub fn frame(lua: &Lua) {
    let answered = lua
        .app_data_mut::<Pending>()
        .map(|mut pending| std::mem::take(&mut pending.answered))
        .unwrap_or_default();
    for answer in answered {
        match answer {
            Answered::Creature(id, success) => fire(
                lua,
                "CREATURE_DATA_LOAD_RESULT",
                i64::from(id),
                Some(success),
            ),
            Answered::Object(id, success) => fire(
                lua,
                "GAMEOBJECT_DATA_LOAD_RESULT",
                i64::from(id),
                Some(success),
            ),
            Answered::Player(guid, success, calls) => {
                for _ in 0..calls {
                    fire_player(lua, guid, success);
                }
            }
        }
    }
}

fn fire_player(lua: &Lua, guid: u64, success: bool) {
    super::fire_pfui_event(
        lua,
        "PLAYER_DATA_LOAD_RESULT",
        vec![
            ScriptValue::Str(super::guid_events::guid_string(guid)),
            ScriptValue::Bool(success),
        ],
    );
}

/// An ID argument as `IsNumber` and `(int)ToNumber` read it: `None` for a non-number, else the
/// truncated value.
fn id_arg(lua: &Lua, value: Value) -> Option<i32> {
    crate::script::binding_abi::is_number(lua, value).map(crate::script::binding_abi::ftol)
}

/// `Cache::QueryLoad::Track(kind, id, true)` for a creature or a game object: its result at once
/// for a cached record, else the cache asked and the entry waited on.
fn request_entry(lua: &Lua, entry: u32, creature: bool) -> mlua::Result<()> {
    let (cached, event) = if creature {
        (
            creature_record(lua, entry).is_some(),
            "CREATURE_DATA_LOAD_RESULT",
        )
    } else {
        (
            object_record(lua, entry).is_some(),
            "GAMEOBJECT_DATA_LOAD_RESULT",
        )
    };
    if cached {
        fire(lua, event, i64::from(entry), Some(true));
        return Ok(());
    }
    {
        let mut pending = lua.app_data_mut::<Pending>().expect("installed");
        if creature {
            pending.creatures.insert(entry);
        } else {
            pending.objects.insert(entry);
        }
    }
    crate::script::calls::ask(
        lua,
        if creature {
            RecordAsk::ExtensionCreature(entry)
        } else {
            RecordAsk::ExtensionObject(entry)
        },
    )
}

/// `C_CreatureInfo`'s cache calls, into the table the creature catalog builds.
pub fn install_creatures(lua: &Lua, api: &Table) -> mlua::Result<()> {
    if lua.app_data_ref::<Pending>().is_none() {
        lua.set_app_data(Pending::default());
    }
    api.set(
        "GetCreatureInfoByID",
        lua.create_function(|lua, id: Value| {
            let Some(id) = id_arg(lua, id).filter(|id| *id > 0) else {
                return Ok(MultiValue::new());
            };
            let Some(record) = creature_record(lua, id as u32) else {
                return Ok(MultiValue::new());
            };
            let info = lua.create_table()?;
            info.set("creatureID", id)?;
            info.set("name", record.name)?;
            info.set("subName", record.sub_name)?;
            info.set("type", record.creature_type)?;
            info.set("family", record.family)?;
            info.set("rank", record.rank)?;
            info.set("displayID", record.display_id)?;
            Ok(MultiValue::from_vec(vec![Value::Table(info)]))
        })?,
    )?;
    api.set(
        "RequestLoadCreatureByID",
        lua.create_function(|lua, id: Value| {
            let Some(id) = id_arg(lua, id).filter(|id| *id > 0) else {
                return Ok(false);
            };
            request_entry(lua, id as u32, true)?;
            Ok(true)
        })?,
    )
}

/// The player GUID argument as its load ID (`LoadIdArg`): a GUID string naming a player, whose
/// high dword is 0; `None` for anything else.
fn player_arg(value: &Value) -> Option<u64> {
    let Value::String(text) = value else {
        return None;
    };
    super::guid_events::parse_guid(&text.to_string_lossy()).filter(|guid| guid >> 32 == 0)
}

/// The global table `name`, made when the interface has none.
pub(super) fn namespace(lua: &Lua, name: &str) -> mlua::Result<Table> {
    let g = lua.globals();
    match g.get::<Value>(name)? {
        Value::Table(t) => Ok(t),
        _ => {
            let t = lua.create_table()?;
            g.set(name, t.clone())?;
            Ok(t)
        }
    }
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Pending::default());
    let item = namespace(lua, "C_Item")?;
    item.set(
        "RequestLoadItemDataByID",
        lua.create_function(|lua, value: Value| {
            // The DLL's `IsItemInfoArg`: a number or a string, else the usage error; an ID that
            // reads 0 or less (an unparsable string too) answers `false` at once.
            let id = match &value {
                Value::Integer(_) | Value::Number(_) => lua
                    .coerce_number(value)?
                    .filter(|n| n.is_finite())
                    .map_or(0, |n| n.trunc() as i64),
                Value::String(_) => super::items::item_id(lua, value)?.map_or(0, i64::from),
                _ => {
                    return Err(mlua::Error::runtime(
                        "Usage: C_Item.RequestLoadItemDataByID(itemInfo)",
                    ));
                }
            };
            request_item(lua, Some(id))
        })?,
    )?;
    item.set(
        "RequestLoadItemData",
        lua.create_function(|lua, location: Value| {
            let id = super::items::location_item_or_usage(
                lua,
                &location,
                "Usage: C_Item.RequestLoadItemData(itemLocation)",
            )?;
            request_item(lua, Some(i64::from(id)))
        })?,
    )?;
    let quest = namespace(lua, "C_QuestLog")?;
    quest.set(
        "RequestLoadQuestByID",
        lua.create_function(|lua, id: Value| {
            // `lua_isnumber`: a number or a numeric string, else the usage error.
            let number = match &id {
                Value::Integer(_) | Value::Number(_) | Value::String(_) => lua.coerce_number(id)?,
                _ => None,
            };
            let Some(number) = number else {
                return Err(mlua::Error::runtime(
                    "Usage: C_QuestLog.RequestLoadQuestByID(questID)",
                ));
            };
            let Some(id) = (number.is_finite() && number >= 1.0).then(|| number.trunc() as u32)
            else {
                return Ok(());
            };
            let cached = lua
                .app_data_ref::<Model>()
                .expect("model")
                .quest_store
                .records
                .contains_key(&id);
            if cached {
                fire(lua, "QUEST_DATA_LOAD_RESULT", i64::from(id), Some(true));
                return Ok(());
            }
            *lua.app_data_mut::<Pending>()
                .expect("installed")
                .quests
                .entry(id)
                .or_default() += 1;
            let _ = crate::script::calls::ask(lua, RecordAsk::QuestRecord(id));
            Ok(())
        })?,
    )?;
    quest.set(
        "IsQuestDataCachedByID",
        lua.create_function(|lua, id: Value| {
            let id = crate::script::binding_abi::is_number(lua, id)
                .map_or(0, crate::script::binding_abi::ftol);
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(u32::try_from(id)
                .ok()
                .filter(|id| *id > 0)
                .is_some_and(|id| model.quest_store.records.contains_key(&id)))
        })?,
    )?;
    let objects = namespace(lua, "C_GameObjectInfo")?;
    objects.set(
        "GetGameObjectInfoByID",
        lua.create_function(|lua, id: Value| {
            let Some(id) = id_arg(lua, id).filter(|id| *id > 0) else {
                return Ok(MultiValue::new());
            };
            let Some(record) = object_record(lua, id as u32) else {
                return Ok(MultiValue::new());
            };
            let info = lua.create_table()?;
            info.set("gameObjectID", id)?;
            info.set("name", record.name)?;
            info.set("type", record.type_id)?;
            info.set("displayID", record.display_id)?;
            Ok(MultiValue::from_vec(vec![Value::Table(info)]))
        })?,
    )?;
    objects.set(
        "RequestLoadGameObjectByID",
        lua.create_function(|lua, id: Value| {
            let Some(id) = id_arg(lua, id).filter(|id| *id > 0) else {
                return Ok(false);
            };
            request_entry(lua, id as u32, false)?;
            Ok(true)
        })?,
    )?;
    let player = namespace(lua, "C_PlayerInfo")?;
    player.set(
        "RequestLoadPlayerDataByGUID",
        lua.create_function(|lua, guid: Value| {
            let Some(guid) = player_arg(&guid) else {
                return Ok(false);
            };
            if player_cached(lua, guid) {
                fire_player(lua, guid, true);
                return Ok(true);
            }
            *lua.app_data_mut::<Pending>()
                .expect("installed")
                .players
                .entry(guid)
                .or_default() += 1;
            crate::script::calls::ask(lua, RecordAsk::ExtensionPlayer(guid))?;
            Ok(true)
        })?,
    )?;
    player.set(
        "IsPlayerDataCachedByGUID",
        lua.create_function(|lua, guid: Value| {
            Ok(player_arg(&guid).is_some_and(|guid| player_cached(lua, guid)))
        })?,
    )?;
    Ok(())
}
