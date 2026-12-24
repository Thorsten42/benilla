//! The player's status readers: `GetCritChance` / `GetRangedCritChance` (the player's crit
//! fields, 0 with no player); `IsLoggedIn` (true once this VM fired `PLAYER_LOGIN`, so false on
//! glue, while the addons load and after a `/reload` until the login fires again);
//! `IsLoggingOut` (a logout request out and unanswered); `IsChatAFK` (the chat module's own
//! record, which `/afk` and a chat line change at once, ahead of the server's flag);
//! `IsPlayerInWorld` (from the world-enter cascade's start to the leave's
//! `PLAYER_LEAVING_WORLD`); and `C_PlayerInfo`'s `PlayerLocation` accessors (`GetName`,
//! `GetClass`, `GetRace`, `GetSex`, `IsConnected`), which resolve a location table's `unit` token
//! or `guid` string and read the unit's own record.
//! And `PLAYER_ENTERING_WORLD(isInitialLogin, isReloadingUi)`, 8.0.1's payload: this VM's first
//! entry says 1 for the one a login built and 1 for the other when a `/reload` built it, nil
//! else; a later entry (a worldport, an instance) says nil twice. 1.12 fires it with no argument.
//!
//! Follows ClassicAPI's `player/CritChance.cpp`, `player/LoginStatus.cpp`,
//! `player/LocationInfo.cpp`, `chat/AwayStatus.cpp` and `event/EnteringWorld.cpp`.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::live::{ask, LiveQuery};
use crate::script::Model;

/// `IsLoggingOut`: the session's pending logout byte.
pub struct LoggingOutQuery;
impl LiveQuery for LoggingOutQuery {
    type Answer = bool;
}

/// `IsChatAFK`: the chat module's record of the player's AFK state (`[0xb6e5cc]`).
pub struct ChatAfkQuery;
impl LiveQuery for ChatAfkQuery {
    type Answer = bool;
}

#[derive(Default)]
struct Status {
    login_fired: bool,
    in_world: bool,
    /// A `/reload` built this VM, not a login from the glue screens.
    reloaded: bool,
    /// This VM fired its first `PLAYER_ENTERING_WORLD`.
    entered: bool,
}

/// A `/reload` built this VM: its first `PLAYER_ENTERING_WORLD` says so.
pub fn built_by_reload(lua: &Lua) {
    if let Some(mut status) = lua.app_data_mut::<Status>() {
        status.reloaded = true;
    }
}

/// `PLAYER_ENTERING_WORLD`'s arguments, which the fire that follows spends: `isInitialLogin` and
/// `isReloadingUi`, each 1 or nil as the DLL's dispatcher pushes them. None in a stock VM.
pub fn entering_world_args(lua: &Lua) -> Vec<crate::script::ScriptValue> {
    use crate::script::ScriptValue;
    let Some(mut status) = lua.app_data_mut::<Status>() else {
        return Vec::new();
    };
    let first = !std::mem::replace(&mut status.entered, true);
    let flag = |on: bool| {
        if on {
            ScriptValue::Int(1)
        } else {
            ScriptValue::Nil
        }
    };
    vec![
        flag(first && !status.reloaded),
        flag(first && status.reloaded),
    ]
}

/// The world-entry event `event` with the layer's two arguments, through the stock walk; false
/// in a stock VM, whose fire the caller makes bare. The caller names the event: the app's
/// event-shape gate holds a literal fire site to 1.12's argument list, and this one is the DLL's.
pub(crate) fn fire_entering_world(lua: &Lua, event: &str) -> bool {
    let args = entering_world_args(lua);
    if args.is_empty() {
        return false;
    }
    crate::script::tick::fire_event_into(lua, event, args);
    true
}

/// The world-enter cascade started: the player is in the world from here on.
pub fn world_entering(lua: &Lua) {
    if let Some(mut status) = lua.app_data_mut::<Status>() {
        status.in_world = true;
    }
}

/// `PLAYER_LOGIN` goes out next: `IsLoggedIn` answers true from its own handlers on.
pub fn login_firing(lua: &Lua) {
    if let Some(mut status) = lua.app_data_mut::<Status>() {
        status.login_fired = true;
    }
}

/// `PLAYER_LEAVING_WORLD` went out: the world is left.
pub fn world_left(lua: &Lua) {
    if let Some(mut status) = lua.app_data_mut::<Status>() {
        status.in_world = false;
    }
}

/// A `PlayerLocation`'s GUID: its `unit` token through the token table, else its `guid` string;
/// `None` for any other kind, an empty field, or a token naming nobody.
fn location_guid(lua: &Lua, location: &Table) -> Option<u64> {
    let field = |key: &str| -> Option<String> {
        match location.get::<Value>(key).ok()? {
            Value::String(s) => Some(s.to_string_lossy()),
            Value::Integer(n) => Some(n.to_string()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
        .filter(|s| !s.is_empty())
    };
    if let Some(token) = field("unit") {
        return super::auras::unit_guid(lua, &token).filter(|g| *g != 0);
    }
    field("guid")
        .and_then(|text| super::guid_events::parse_guid(&text))
        .filter(|g| *g != 0)
}

/// The unit the GUID names, only while it is held (`Object::ByGuid` with the unit mask).
fn held_unit(lua: &Lua, guid: u64) -> Option<crate::script::UnitState> {
    super::units::unit_state(lua, guid).filter(|state| state.has_object)
}

/// The ID of the `C_CreatureInfo` row whose file string is `file`: `getter`'s rows, by `field`.
fn row_id(lua: &Lua, getter: &str, field: &str, file: &str) -> Option<u8> {
    let info = lua
        .globals()
        .get::<Table>("C_CreatureInfo")
        .and_then(|t| t.get::<mlua::Function>(getter))
        .ok()?;
    (1..=31u8).find(|id| {
        info.call::<Option<Table>>(*id)
            .ok()
            .flatten()
            .and_then(|row| row.get::<String>(field).ok())
            .is_some_and(|row| row == file)
    })
}

/// The unit a location's class, race and sex are read from: a held one, and the player at any
/// time, from the record of the character the world is entered with while the player is not in it
/// (`UnitByte`, `player/LocationInfo.cpp`).
fn identity(lua: &Lua, guid: u64) -> Option<crate::script::UnitState> {
    if guid != super::units::own_guid(lua) {
        return held_unit(lua, guid);
    }
    if let Some(state) = super::units::unit_state(lua, guid) {
        return Some(state);
    }
    let record = lua.app_data_ref::<Model>()?.player_record.clone();
    let (class, class_file) = record.class.unzip();
    let race_id = record
        .race
        .and_then(|(_, file)| row_id(lua, "GetRaceInfo", "clientFileString", &file));
    Some(crate::script::UnitState {
        class,
        class_file,
        race_id: race_id.unwrap_or(0),
        sex: record.sex,
        ..Default::default()
    })
}

fn location_arg(lua: &Lua, value: Value) -> Option<u64> {
    match value {
        Value::Table(t) => location_guid(lua, &t),
        _ => None,
    }
}

/// The glue state's `IsLoggedIn`: no `PLAYER_LOGIN` fires there, so false.
pub(super) fn install_glue(lua: &Lua) -> mlua::Result<()> {
    lua.globals()
        .set("IsLoggedIn", lua.create_function(|_, ()| Ok(false))?)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Status::default());
    let g = lua.globals();
    g.set(
        "GetCritChance",
        lua.create_function(|lua, ()| {
            Ok(crate::script::stat_read::read_own_stats(lua, |s| {
                s.map_or(0.0, |s| f64::from(s.crit_percent()))
            }))
        })?,
    )?;
    g.set(
        "GetRangedCritChance",
        lua.create_function(|lua, ()| {
            Ok(crate::script::stat_read::read_own_stats(lua, |s| {
                s.map_or(0.0, |s| f64::from(s.ranged_crit_percent()))
            }))
        })?,
    )?;
    g.set(
        "IsLoggedIn",
        lua.create_function(|lua, ()| {
            Ok(lua
                .app_data_ref::<Status>()
                .is_some_and(|status| status.login_fired))
        })?,
    )?;
    g.set(
        "IsLoggingOut",
        lua.create_function(|lua, ()| Ok(ask(lua, &LoggingOutQuery).unwrap_or(false)))?,
    )?;
    g.set(
        "IsChatAFK",
        lua.create_function(|lua, ()| Ok(ask(lua, &ChatAfkQuery).unwrap_or(false)))?,
    )?;
    g.set(
        "IsPlayerInWorld",
        lua.create_function(|lua, ()| {
            Ok(lua
                .app_data_ref::<Status>()
                .is_some_and(|status| status.in_world))
        })?,
    )?;

    let info = match g.get::<Value>("C_PlayerInfo")? {
        Value::Table(t) => t,
        _ => {
            let t = lua.create_table()?;
            g.set("C_PlayerInfo", t.clone())?;
            t
        }
    };
    info.set(
        "GetName",
        lua.create_function(|lua, location: Value| {
            nothing_or(
                lua,
                location_arg(lua, location)
                    .and_then(|guid| held_unit(lua, guid))
                    .and_then(|state| state.name)
                    .filter(|name| !name.is_empty()),
            )
        })?,
    )?;
    info.set(
        "GetClass",
        lua.create_function(|lua, location: Value| {
            let Some(guid) = location_arg(lua, location) else {
                return Ok(MultiValue::new());
            };
            let Some((name, file)) =
                identity(lua, guid).and_then(|s| Some((s.class, s.class_file?)))
            else {
                return Ok(MultiValue::new());
            };
            let Some(id) = row_id(lua, "GetClassInfo", "classFile", &file) else {
                return Ok(MultiValue::new());
            };
            Ok(MultiValue::from_iter([
                name.map_or(Ok(Value::Nil), |n| lua.create_string(n).map(Value::String))?,
                Value::String(lua.create_string(file)?),
                Value::Integer(i64::from(id)),
            ]))
        })?,
    )?;
    info.set(
        "GetRace",
        lua.create_function(|lua, location: Value| {
            let Some(guid) = location_arg(lua, location) else {
                return Ok(MultiValue::new());
            };
            nothing_or(
                lua,
                identity(lua, guid)
                    .map(|s| s.race_id)
                    .filter(|race| *race > 0),
            )
        })?,
    )?;
    info.set(
        "GetSex",
        lua.create_function(|lua, location: Value| {
            let Some(guid) = location_arg(lua, location) else {
                return Ok(MultiValue::new());
            };
            // Deviation: a creature with neither sex answers `UnitSex`'s 1, because ClassicAPI's
            // 4 (the byte plus 2) is a value its documentation, which says "the same as UnitSex",
            // does not know. An unfilled 0 is that function's 2.
            nothing_or(
                lua,
                identity(lua, guid).map(|s| if s.sex == 0 { 2 } else { s.sex }),
            )
        })?,
    )?;
    info.set(
        "IsConnected",
        lua.create_function(|lua, location: Value| {
            let guid = match location {
                Value::Table(t) => match location_guid(lua, &t) {
                    Some(guid) => guid,
                    None => return Ok(MultiValue::new()),
                },
                _ => super::units::own_guid(lua),
            };
            if guid == 0 {
                return Ok(MultiValue::new());
            }
            // A held unit is online; else the roster's status, as `UnitIsConnected` reads it.
            nothing_or(
                lua,
                Some(
                    super::units::unit_state(lua, guid)
                        .is_some_and(|s| s.has_object || s.is_connected),
                ),
            )
        })?,
    )?;
    Ok(())
}

/// The DLL's readers push their one value or return 0: nothing at all, never a nil.
fn nothing_or<T: mlua::IntoLua>(lua: &Lua, value: Option<T>) -> mlua::Result<MultiValue> {
    Ok(match value {
        Some(v) => MultiValue::from_vec(vec![v.into_lua(lua)?]),
        None => MultiValue::new(),
    })
}
