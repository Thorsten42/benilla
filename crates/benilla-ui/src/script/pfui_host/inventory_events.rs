//! Aggregate stock bag events and compare actual equipment instance GUIDs after the stock feeds.
//!
//! Follows ClassicAPI's `bag/UpdateDelayed.cpp`, `player/Equipment.cpp`.

use super::Model;
use crate::script::ScriptValue;
use mlua::Lua;

#[derive(Default)]
struct State {
    owner: u64,
    worn: Option<[u64; 19]>,
    current: Option<[u64; 19]>,
    bags: bool,
    bag_busy: bool,
}

pub(super) fn set_bag_busy(lua: &Lua, busy: bool) {
    if let Some(mut state) = lua.app_data_mut::<State>() {
        state.bag_busy = busy;
    }
}

/// Whether the host still works through queued bag moves.
pub(super) fn bag_busy(lua: &Lua) -> bool {
    lua.app_data_ref::<State>()
        .is_some_and(|state| state.bag_busy)
}

pub(super) fn observe_equipment(lua: &Lua, guids: [u64; 19]) {
    if let Some(mut state) = lua.app_data_mut::<State>() {
        state.current = Some(guids);
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(State::default());
    // Mark only: the host drains this after all ordinary inventory handlers this frame.
    lua.load(
        "local mark=... local f=CreateFrame('Frame') f:RegisterEvent('BAG_UPDATE') \
         f:SetScript('OnEvent',function() mark() end)",
    )
    .set_name("@benilla-pfui/inventory-events.lua")
    .call(lua.create_function(|lua, ()| {
        lua.app_data_mut::<State>().expect("inventory events").bags = true;
        Ok(())
    })?)
}

/// Called after the stock bag and paperdoll snapshots. One bag event per frame; equipment
/// payloads follow ClassicAPI's `(slot, hasCurrent)`, including same-entry instance swaps.
pub(super) fn dispatch(lua: &Lua) {
    // VM creation precedes the optional adapter's staged installation, including at login.
    if lua.app_data_ref::<State>().is_none() {
        return;
    }
    let owner = lua
        .app_data_ref::<Model>()
        .expect("model")
        .unit_guids
        .player;
    let (bags, changed) = {
        let mut state = lua.app_data_mut::<State>().expect("inventory events");
        let Some(current) = state.current else { return };
        let prior = state.worn.replace(current);
        let mut changed = Vec::new();
        if state.owner == owner && owner != 0 {
            if let Some(prior) = prior {
                for (slot, (&was, &now)) in prior.iter().zip(&current).enumerate() {
                    if was != now {
                        changed.push((slot + 1, now != 0));
                    }
                }
            }
        }
        state.owner = owner;
        // Deviation: a pending BAG_UPDATE_DELAYED is held while the layer's bag worker still
        // paces queued moves (`C_Container` sorts and moves run one server round trip at a time
        // here, where the DLL's engine calls finish inside the call), so pfUI's placement phase
        // does not start on the first partial acknowledgement.
        let bags = !state.bag_busy && std::mem::take(&mut state.bags);
        (bags, changed)
    };
    // `hasCurrent` is a real bool (`FireIdSuccess`).
    for (slot, equipped) in changed {
        super::super::fire_pfui_event(
            lua,
            "PLAYER_EQUIPMENT_CHANGED",
            vec![ScriptValue::Int(slot as i64), ScriptValue::Bool(equipped)],
        );
    }
    if bags {
        super::super::fire_pfui_event(lua, "BAG_UPDATE_DELAYED", vec![]);
        // `C_NewItems`' bag-change subscriber, after the event.
        super::new_items::resolve(lua);
    }
}
