//! ClassicAPI's PvP flag readers: `SetPVP` / `C_PvP.SetPVP` (the one-byte `CMSG_TOGGLE_PVP`),
//! `GetPVPDesired`, `GetPVPTimer`, `IsPVPTimerRunning` and `PVP_TIMER_UPDATE`, plus
//! `IsActiveBattlefieldArena` and `UnitInBattleground`.
//!
//! The timer is 3.3.5's: five minutes from the moment the player clears the wish while the server
//! still holds the PvP flag (the engine's "toggle off" notice), stopped by the "toggle on" notice
//! or by the flag dropping. Both notices follow the player's `PLAYER_FLAGS` wish bit, which the
//! layer watches as the unit states arrive.
//!
//! Follows ClassicAPI's `pvp/Flag.cpp`, `pvp/Arena.cpp` and `pvp/Battleground.cpp`.
// Deviation: the timer lives with the VM, so a `/reload` drops a running one; the DLL keeps it
// until the next glue boot.

use mlua::{Lua, Value};

use super::unit_position::{InArenaQuery, OnPvpMapQuery};
use crate::script::live::ask;
use crate::script::pvp::PvpCall;
use crate::script::{Model, ScriptCall};

/// `PLAYER_FLAGS_IN_PVP`, the wish `TogglePVP` flips, and `UNIT_FLAG_PVP`, the flag itself.
const PLAYER_FLAG_PVP_DESIRED: u32 = 0x200;
const UNIT_FLAG_PVP: u32 = 0x1000;
/// `SetPvpCooldownTimestamp`'s span, and `GetPVPToggleTimer`'s answer with no timer running.
const TOGGLE_TIMER_MS: i64 = 300_000;
/// `Script_GetPVPTimer` adds a second to what it gets.
const TIMER_DISPLAY_PAD_MS: i64 = 1000;

#[derive(Default)]
struct PvpTimer {
    /// The player's wish as last seen, `None` before the first state.
    desired: Option<bool>,
    running: bool,
    /// The deadline on the `GetTime` clock, in seconds.
    deadline: f64,
}

fn set_running(lua: &Lua, running: bool) {
    let was = {
        let Some(mut timer) = lua.app_data_mut::<PvpTimer>() else {
            return;
        };
        std::mem::replace(&mut timer.running, running)
    };
    if running || was {
        super::fire_pfui_event(
            lua,
            "PVP_TIMER_UPDATE",
            vec![crate::script::ScriptValue::Str("player".into())],
        );
    }
}

/// The player's state as it stands now: watch the wish bit's edges as the engine's two notices
/// do, and the flag dropping.
pub(super) fn observe(lua: &Lua) {
    if lua.app_data_ref::<PvpTimer>().is_none() {
        return;
    }
    let player = lua
        .app_data_ref::<Model>()
        .map_or(0, |model| model.unit_guids.player);
    let Some(state) = (player != 0)
        .then(|| super::units::unit_state(lua, player))
        .flatten()
        .filter(|s| s.has_object)
    else {
        return;
    };
    let desired = state.player_flags & PLAYER_FLAG_PVP_DESIRED != 0;
    let flagged = state.flags & UNIT_FLAG_PVP != 0;
    let (previous, running) = {
        let mut timer = lua.app_data_mut::<PvpTimer>().expect("checked");
        (timer.desired.replace(desired), timer.running)
    };
    match previous {
        // The "toggle on" notice.
        Some(false) if desired => set_running(lua, false),
        // The "toggle off" notice: the countdown starts while the server still flags us.
        Some(true) if !desired => {
            let now = now(lua);
            if let Some(mut timer) = lua.app_data_mut::<PvpTimer>() {
                timer.deadline = now + TOGGLE_TIMER_MS as f64 / 1000.0;
            }
            set_running(lua, flagged);
        }
        // The flag dropped: the server's own timer ran out.
        _ if running && !flagged => set_running(lua, false),
        _ => {}
    }
}

/// The `GetTime` clock, in seconds.
fn now(lua: &Lua) -> f64 {
    lua.globals()
        .get::<mlua::Function>("GetTime")
        .and_then(|f| f.call::<f64>(()))
        .unwrap_or(0.0)
}

fn player_held(lua: &Lua) -> bool {
    let player = lua
        .app_data_ref::<Model>()
        .map_or(0, |model| model.unit_guids.player);
    player != 0 && super::units::unit_state(lua, player).is_some_and(|state| state.has_object)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(PvpTimer::default());
    let g = lua.globals();
    // SetPVP(state): a number counts by value, anything else by Lua truth.
    let set_pvp = lua.create_function(|lua, state: Value| {
        let on = match lua.coerce_number(state.clone())? {
            Some(n) if !matches!(state, Value::String(_)) => n != 0.0,
            _ => !matches!(state, Value::Nil | Value::Boolean(false)),
        };
        crate::script::calls::submit(lua, ScriptCall::Pvp(PvpCall::Set(on)))
    })?;
    g.set("SetPVP", set_pvp.clone())?;
    let c_pvp = match g.get::<Value>("C_PvP")? {
        Value::Table(t) => t,
        _ => {
            let t = lua.create_table()?;
            g.set("C_PvP", t.clone())?;
            t
        }
    };
    c_pvp.set("SetPVP", set_pvp)?;
    g.set(
        "GetPVPDesired",
        lua.create_function(|lua, ()| {
            let player = lua
                .app_data_ref::<Model>()
                .map_or(0, |model| model.unit_guids.player);
            Ok(super::units::unit_state(lua, player)
                .filter(|s| s.has_object)
                .is_some_and(|s| s.player_flags & PLAYER_FLAG_PVP_DESIRED != 0))
        })?,
    )?;
    g.set(
        "GetPVPTimer",
        lua.create_function(|lua, ()| {
            if !player_held(lua) {
                return Ok(0);
            }
            let (running, deadline) = {
                let timer = lua.app_data_ref::<PvpTimer>().expect("installed");
                (timer.running, timer.deadline)
            };
            let timer = if !running {
                TOGGLE_TIMER_MS
            } else {
                let left = ((deadline - now(lua)) * 1000.0).ceil() as i64;
                if left > 0 {
                    left
                } else {
                    -1
                }
            };
            Ok(timer + TIMER_DISPLAY_PAD_MS)
        })?,
    )?;
    g.set(
        "IsPVPTimerRunning",
        lua.create_function(|lua, ()| {
            let running = lua
                .app_data_ref::<PvpTimer>()
                .is_some_and(|timer| timer.running);
            Ok(running && player_held(lua))
        })?,
    )?;
    // IsActiveBattlefieldArena() → isArena, isRegistered: on an arena map; never rated.
    g.set(
        "IsActiveBattlefieldArena",
        lua.create_function(|lua, ()| Ok((ask(lua, &InArenaQuery).unwrap_or(false), false)))?,
    )?;
    // UnitInBattleground([unit, partyIndex]): on a PvP map, the unit's raid slot (raidN's N), else
    // nil; group 2 (an instance group) does not exist in 1.12.
    g.set(
        "UnitInBattleground",
        lua.create_function(|lua, (token, group): (Value, Value)| {
            const USAGE: &str = "Usage: local result = UnitInBattleground([unit, partyIndex])";
            let token = match &token {
                Value::Nil => None,
                Value::String(t) => Some(t.to_string_lossy()),
                Value::Integer(n) => Some(n.to_string()),
                Value::Number(n) => Some(n.to_string()),
                _ => return Err(mlua::Error::runtime(USAGE)),
            };
            let home = match group {
                Value::Nil => true,
                group => match lua.coerce_number(group)? {
                    Some(n) => n as i64 == 1,
                    None => return Err(mlua::Error::runtime(USAGE)),
                },
            };
            let guid = token
                .and_then(|t| super::auras::unit_guid(lua, &t))
                .unwrap_or(0);
            if !home || guid == 0 || !ask(lua, &OnPvpMapQuery).unwrap_or(false) {
                return Ok(None);
            }
            Ok((1..=40).find(|i| super::auras::unit_guid(lua, &format!("raid{i}")) == Some(guid)))
        })?,
    )?;
    Ok(())
}
