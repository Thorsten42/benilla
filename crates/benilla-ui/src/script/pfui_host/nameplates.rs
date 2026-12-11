//! The engine's plates as ClassicAPI announces them: `NAME_PLATE_CREATED` the first time a frame
//! shows a unit, `NAME_PLATE_UNIT_ADDED` and `_REMOVED` per unit-to-frame binding, and the
//! `nameplateN` tokens in slots that never shift (a new binding takes the lowest free one).
//!
//! Follows ClassicAPI's `nameplate/Info.cpp`, `nameplate/Events.cpp`.

use super::{Model, PlateState};
use crate::{script::ScriptValue, widget::FrameHandle};
use mlua::{Lua, Table, Value};
use std::collections::HashSet;

#[derive(Default)]
struct Plates {
    /// The last pass's bindings, unit and frame, in pool order (`g_lastTickPlates`).
    last: Vec<(u64, FrameHandle)>,
    /// Slot `i` holds `nameplate(i+1)`'s GUID, 0 when free; trailing free slots are trimmed
    /// (`g_slots`).
    slots: Vec<u64>,
    /// Every frame `NAME_PLATE_CREATED` went out for (`g_seenPlates`).
    seen: HashSet<FrameHandle>,
    /// The binding being torn down, readable for its `NAME_PLATE_UNIT_REMOVED` alone.
    removing: Option<(u64, FrameHandle)>,
}

/// The GUID in `nameplateN`'s slot, `None` for a free or missing one.
pub(crate) fn guid(lua: &Lua, index: usize) -> Option<u64> {
    lua.app_data_ref::<Plates>()?
        .slots
        .get(index.checked_sub(1)?)
        .copied()
        .filter(|&guid| guid != 0)
}

/// The tokens of the taken slots.
pub(crate) fn all_tokens(lua: &Lua) -> Vec<String> {
    lua.app_data_ref::<Plates>()
        .map(|plates| {
            plates
                .slots
                .iter()
                .enumerate()
                .filter(|(_, &guid)| guid != 0)
                .map(|(index, _)| format!("nameplate{}", index + 1))
                .collect()
        })
        .unwrap_or_default()
}

fn wrapper(lua: &Lua, handle: FrameHandle) -> mlua::Result<Table> {
    let id = lua.app_data_mut::<Model>().expect("model").frame_id(handle);
    crate::script::object::frame_wrapper(lua, id)
}

/// The frame showing `guid` now, else the one it is losing while its removal runs.
fn frame_for(lua: &Lua, guid: u64) -> Option<FrameHandle> {
    let live = lua
        .app_data_ref::<Model>()
        .expect("model")
        .nameplates
        .plates
        .iter()
        .find(|plate| plate.key() == Some(guid))
        .map(|plate| plate.frame);
    live.or_else(|| {
        lua.app_data_ref::<Plates>()?
            .removing
            .filter(|(id, _)| *id == guid)
            .map(|(_, frame)| frame)
    })
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Plates::default());
    let api = lua.create_table()?;
    // `IsString` or nil.
    api.set(
        "GetNamePlateForUnit",
        lua.create_function(|lua, token: Value| {
            let token = match token {
                Value::String(_) | Value::Integer(_) | Value::Number(_) => {
                    lua.coerce_string(token)?
                }
                _ => None,
            };
            let Some(token) = token else {
                return Ok(None);
            };
            let guid = crate::script::pfui_host::auras::unit_guid(lua, &token.to_string_lossy());
            guid.and_then(|guid| frame_for(lua, guid))
                .map(|frame| wrapper(lua, frame))
                .transpose()
        })?,
    )?;
    lua.globals().set("C_NamePlate", api)
}

/// `NAME_PLATE_UNIT_REMOVED` for a binding: the slot's token while it still names the unit, the
/// frame readable when no other unit has it yet, then the slot freed and the trailing free slots
/// trimmed. A binding without a slot (its add never went out) fires nothing.
fn remove(lua: &Lua, binding: (u64, FrameHandle)) {
    let (guid, frame) = binding;
    let Some(index) = lua
        .app_data_ref::<Plates>()
        .and_then(|plates| plates.slots.iter().position(|&g| g == guid))
    else {
        return;
    };
    let reassigned = lua
        .app_data_ref::<Model>()
        .expect("model")
        .nameplates
        .plates
        .iter()
        .any(|plate| plate.frame == frame && plate.key().is_some_and(|key| key != guid));
    if !reassigned {
        lua.app_data_mut::<Plates>().expect("plates").removing = Some(binding);
    }
    crate::script::pfui_host::fire_pfui_event(
        lua,
        "NAME_PLATE_UNIT_REMOVED",
        vec![ScriptValue::Str(format!("nameplate{}", index + 1))],
    );
    let mut plates = lua.app_data_mut::<Plates>().expect("plates");
    plates.removing = None;
    plates.slots[index] = 0;
    while plates.slots.last() == Some(&0) {
        plates.slots.pop();
    }
}

/// Before the pool takes `states`: every unit that no longer has a plate loses its binding
/// while its frame still shows it.
pub(crate) fn before_sync(lua: &Lua, states: &[PlateState]) {
    let Some(plates) = lua.app_data_ref::<Plates>() else {
        return;
    };
    let present: HashSet<_> = states.iter().map(|state| state.key).collect();
    let gone: Vec<_> = plates
        .last
        .iter()
        .copied()
        .filter(|(guid, _)| !present.contains(guid))
        .collect();
    drop(plates);
    for binding in gone {
        remove(lua, binding);
        lua.app_data_mut::<Plates>()
            .expect("plates")
            .last
            .retain(|b| *b != binding);
    }
}

/// After the pool's sync (`OnWorldTick`): a binding that moved to another frame is removed, then
/// per binding in pool order the frame's `NAME_PLATE_CREATED` the first time it shows a unit and
/// a new binding's `NAME_PLATE_UNIT_ADDED` in the lowest free slot. A binding whose frame could
/// not be announced waits for the next pass, with no slot.
pub(crate) fn after_sync(lua: &Lua) {
    if lua.app_data_ref::<Plates>().is_none() {
        return;
    }
    let current: Vec<(u64, FrameHandle)> = lua
        .app_data_ref::<Model>()
        .expect("model")
        .nameplates
        .plates
        .iter()
        .filter_map(|plate| plate.key().map(|guid| (guid, plate.frame)))
        .collect();
    let gone: Vec<_> = {
        let plates = lua.app_data_ref::<Plates>().expect("plates");
        plates
            .last
            .iter()
            .copied()
            .filter(|binding| !current.contains(binding))
            .collect()
    };
    for binding in gone {
        remove(lua, binding);
    }
    let mut deferred = Vec::new();
    for &(guid, frame) in &current {
        let seen = lua
            .app_data_ref::<Plates>()
            .expect("plates")
            .seen
            .contains(&frame);
        let mut announced = seen;
        if !seen {
            match wrapper(lua, frame) {
                Ok(table) => {
                    lua.app_data_mut::<Plates>()
                        .expect("plates")
                        .seen
                        .insert(frame);
                    crate::script::event::pfui::fire(lua, "NAME_PLATE_CREATED", table);
                    announced = true;
                }
                Err(error) => lua
                    .app_data_mut::<Model>()
                    .expect("model")
                    .record_error(error.to_string()),
            }
        }
        let new = !lua
            .app_data_ref::<Plates>()
            .expect("plates")
            .last
            .contains(&(guid, frame));
        if !new {
            continue;
        }
        if !announced {
            deferred.push(guid);
            continue;
        }
        let slot = {
            let mut plates = lua.app_data_mut::<Plates>().expect("plates");
            match plates.slots.iter().position(|&g| g == 0) {
                Some(free) => {
                    plates.slots[free] = guid;
                    free
                }
                None => {
                    plates.slots.push(guid);
                    plates.slots.len() - 1
                }
            }
        };
        crate::script::pfui_host::fire_pfui_event(
            lua,
            "NAME_PLATE_UNIT_ADDED",
            vec![ScriptValue::Str(format!("nameplate{}", slot + 1))],
        );
    }
    lua.app_data_mut::<Plates>().expect("plates").last = current
        .into_iter()
        .filter(|(guid, _)| !deferred.contains(guid))
        .collect();
}
