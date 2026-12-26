//! The engine's plates as ClassicAPI announces them: `NAME_PLATE_CREATED` the first time a frame
//! shows a unit, `NAME_PLATE_UNIT_ADDED` and `_REMOVED` per unit-to-frame binding, and the
//! `nameplateN` tokens in slots that never shift (a new binding takes the lowest free one). Also
//! the plates in use by frame and by GUID, the size every plate takes (which the seat, the hit
//! rect, the health bar and the level text follow), how far in from each edge a friendly or an
//! enemy plate stops taking the mouse, and what an alpha a script writes on a plate stands for.
//! [`stacking`] holds what stacking plates need.
//!
//! Follows ClassicAPI's `nameplate/Info.cpp`, `nameplate/Events.cpp`, `nameplate/Size.cpp`,
//! `nameplate/HitTest.cpp`, `frame/Alpha.cpp`.

use super::{Model, Plate, PlateGeometry, PlateState};
use crate::{script::ScriptValue, widget::FrameHandle};
use mlua::{Lua, Table, Value};
use std::collections::{HashMap, HashSet};

#[path = "plate_stacking.rs"]
pub(crate) mod stacking;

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
    /// The last frame gate's units, farthest from the seat point first, the engine's shown list
    /// order (`NamePlateSort`), which the enumerations walk.
    order: Vec<u64>,
    /// The plates' own size this frame in UI units, before a script's: what
    /// `GetNamePlateSize` answers until a `SetNamePlateSize`.
    own_size: Option<(f32, f32)>,
    /// The last frame gate's geometry, before a script's size.
    own_geometry: Option<PlateGeometry>,
    /// The hit-test insets by plate type, 0 friendly and 1 enemy: left, right, top, bottom in UI
    /// units (`g_insets`), cleared with the VM as a `/reload` clears them.
    insets: [[f32; 4]; 2],
    /// Each bound unit's side for the hit test, friendly or not, while any inset is set.
    friendly: HashMap<u64, bool>,
    /// Each plate's stacking bounds frame (`nameplate/Stacking.cpp`'s `g_bounds`).
    bounds: HashMap<FrameHandle, FrameHandle>,
    /// The plates to order for the draw, none while they do not stack.
    depths: Vec<stacking::PlateDepth>,
}

/// The size a script set for every plate, in UI units (`nameplate/Size.cpp`'s `g_uiWidth`,
/// `g_uiHeight`): it lasts as the process does, a `/reload` included.
#[derive(Default)]
struct ScriptSize(Option<(f32, f32)>);

/// Whether the plate unit `0` takes a friendly plate for the active player (`NamePlate::Side`, the
/// gate's own test `0x60f6b7`-`0x60f6f1`): false with no player or no unit, as the hit test's
/// plate type reads them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlateSideQuery(pub u64);

impl crate::script::live::LiveQuery for PlateSideQuery {
    type Answer = bool;
}

/// The byte a script's alpha on `frame` stands for: on a default nameplate the fade's own two, 0xFF
/// and 0x7F, are the alphas of the target's plate and of the others
/// (`nameplateSelectedAlpha`, `nameplateNotSelectedAlpha`).
pub(crate) fn alpha_written(model: &Model, frame: FrameHandle, alpha: u8) -> u8 {
    let key = match alpha {
        0xff => "nameplateselectedalpha",
        0x7f => "nameplatenotselectedalpha",
        _ => return alpha,
    };
    if !model.arena.frame(frame).is_some_and(|f| f.nameplate) {
        return alpha;
    }
    let set = model
        .cvars
        .get(key)
        .and_then(|slot| slot.value.trim().parse::<f32>().ok());
    set.map_or(alpha, |set| (set.clamp(0.0, 1.0) * 255.0) as u8)
}

/// The bind's fractions of the plate's width and height (`0x7cb6d0`): the bar's offset
/// (0.031, 0.125) and size (0.804, 0.281), and the level text's offset (0.092, 0.284), read off
/// the two size floats (`0x87d9cc`, `0x87d9d0`) that `SetNamePlateSize` points at its own.
const BAR_OFF: (f32, f32) = (0.031, 0.125);
const BAR_SIZE: (f32, f32) = (0.804, 0.281);
const LEVEL_OFF: (f32, f32) = (0.092, 0.284);

/// `geometry` with the plate `size` and the bar and the level text placed from it as the bind
/// places them; the name, skull and raid icon keep their own sizes, as the constructor's are.
fn resized(geometry: PlateGeometry, size: Option<(f32, f32)>) -> PlateGeometry {
    let Some((width, height)) = size else {
        return geometry;
    };
    PlateGeometry {
        width,
        height,
        bar_off_x: width * BAR_OFF.0,
        bar_off_y: height * BAR_OFF.1,
        bar_width: width * BAR_SIZE.0,
        bar_height: height * BAR_SIZE.1,
        level_off_x: width * LEVEL_OFF.0,
        level_off_y: height * LEVEL_OFF.1,
        ..geometry
    }
}

fn script_size(lua: &Lua) -> Option<(f32, f32)> {
    crate::script::pfui_host::session::with(lua, |size: &mut ScriptSize| size.0)
}

/// The plate size the seat reads (`0x509ec0` through the layout's slots 7 and 8), in window px:
/// the plates' own `(width, height)`, or a script's size converted by `seam`, the px per UI unit.
/// Keeps the own size for `GetNamePlateSize`.
pub(crate) fn seat_size(lua: &Lua, width: f32, height: f32, seam: f32) -> (f32, f32) {
    if let Some(mut plates) = lua.app_data_mut::<Plates>() {
        plates.own_size = Some((width / seam, height / seam));
    }
    script_size(lua).map_or((width, height), |(w, h)| (w * seam, h * seam))
}

/// The frame gate's `geometry` with a script's size in it, the gate's own kept for a later set.
pub(crate) fn sized(lua: &Lua, geometry: PlateGeometry) -> PlateGeometry {
    if let Some(mut plates) = lua.app_data_mut::<Plates>() {
        plates.own_geometry = Some(geometry);
    }
    resized(geometry, script_size(lua))
}

/// A new size on the plates at once, as the DLL binds each live plate again. Nothing before the
/// first frame gate, whose geometry then carries the size.
/// Deviation: a retired plate in the pool takes the size too, as this client's gate lays every
/// plate out on a geometry change (addons read them in the child list); the DLL binds only the
/// shown plates, so a pooled one keeps the old size until its next bind.
fn relayout(lua: &Lua) {
    let Some(own) = lua.app_data_ref::<Plates>().and_then(|p| p.own_geometry) else {
        return;
    };
    let geometry = resized(own, script_size(lua));
    let mut model = lua.app_data_mut::<Model>().expect("model");
    if model.nameplates.geometry.is_none_or(|g| g == geometry) {
        return;
    }
    model.nameplates.geometry = Some(geometry);
    for i in 0..model.nameplates.plates.len() {
        if model.nameplates.plates[i].laid_out != Some(geometry) {
            Plate::lay_out(&mut model, i, geometry);
        }
    }
}

/// Whether the plate hit test (`0x7cba30`, which ClassicAPI follows) keeps the point `(x, y)` the
/// base probe took on `frame`: anything but a plate, and any plate while its type's insets are
/// all 0; else the point lies in the plate's hit rect with each edge moved in by its type's inset
/// times the plate's scale, edges included. The type is 0 for a unit the player cannot attack,
/// else 1.
/// Deviation: a plate's hit-test type is the gate's side as the frame's plate pass last asked it
/// ([`PlateSideQuery`], with the host lent there), where the DLL asks at each cursor test; a
/// plate bound inside a packet since reads enemy until that pass.
pub(crate) fn takes_hit(lua: &Lua, model: &Model, frame: FrameHandle, x: f32, y: f32) -> bool {
    let Some(&slot) = model.nameplates.by_frame.get(&frame) else {
        return true;
    };
    let Some(plates) = lua.app_data_ref::<Plates>() else {
        return true;
    };
    let guid = model.nameplates.plates[slot].guid;
    let side = usize::from(!plates.friendly.get(&guid).copied().unwrap_or(false));
    let [left, right, top, bottom] = plates.insets[side];
    if [left, right, top, bottom] == [0.0; 4] {
        return true;
    }
    let Some(rect) = model.frame_rect(frame) else {
        return true;
    };
    let rect = crate::script::clip::hit_rect(model, frame, rect);
    let scale = crate::script::object::eff_scale(model, frame);
    x >= rect.left + left * scale
        && x <= rect.right - right * scale
        && y >= rect.bottom + bottom * scale
        && y <= rect.top - top * scale
}

/// The bound plates, unit and frame, in the engine's list order; a plate bound inside a packet
/// since the last frame gate, which has not been sorted yet, last.
/// Deviation: a plate a packet bound since the last frame gate is listed last, where the DLL's
/// list holds it sorted by the point its bind stored; benilla's packet bind has no point until the
/// next frame gate seats it.
fn bound(lua: &Lua) -> Vec<(u64, FrameHandle)> {
    let model = lua.app_data_ref::<Model>().expect("model");
    let order = lua
        .app_data_ref::<Plates>()
        .map(|p| p.order.clone())
        .unwrap_or_default();
    let mut bound: Vec<(usize, u64, FrameHandle)> = model
        .nameplates
        .plates
        .iter()
        .enumerate()
        .filter_map(|(slot, plate)| {
            let guid = plate.key()?;
            (model.nameplates.assigned.get(&guid) == Some(&slot)).then_some((
                slot,
                guid,
                plate.frame,
            ))
        })
        .collect();
    bound.sort_by_key(|&(slot, guid, _)| {
        (
            order.iter().position(|&g| g == guid).unwrap_or(usize::MAX),
            slot,
        )
    });
    bound
        .into_iter()
        .map(|(_, guid, frame)| (guid, frame))
        .collect()
}

/// `lua_isnumber` then `lua_tonumber`: a number, or a string that reads as one.
fn number(lua: &Lua, value: &Value) -> Option<f64> {
    match value {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        Value::String(_) => lua.coerce_number(value.clone()).ok().flatten(),
        _ => None,
    }
}

/// `TypeIndex`: the C cast of the type, 1 for an enemy plate and any other the friendly entry.
fn type_index(n: f64) -> usize {
    usize::from(n as i32 == 1)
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
    api.set(
        "GetNamePlateForGUID",
        lua.create_function(|lua, guid: Value| {
            let guid = match guid {
                Value::String(_) | Value::Integer(_) | Value::Number(_) => {
                    lua.coerce_string(guid)?
                }
                _ => None,
            };
            // `Guid::Parse` reads a C string.
            let guid = guid.and_then(|text| {
                let bytes = text.as_bytes();
                let text = bytes.split(|&b| b == 0).next().unwrap_or_default();
                crate::script::pfui_host::guid_events::parse_guid(std::str::from_utf8(text).ok()?)
            });
            guid.and_then(|guid| frame_for(lua, guid))
                .map(|frame| wrapper(lua, frame))
                .transpose()
        })?,
    )?;
    // `includeForbidden` is ignored; the `buf` forms are the layer's (`engine_tail.lua`).
    api.set(
        "GetNamePlates",
        lua.create_function(|lua, ()| {
            let list = lua.create_table()?;
            for (i, (_, frame)) in bound(lua).into_iter().enumerate() {
                list.raw_set(i + 1, wrapper(lua, frame)?)?;
            }
            Ok(list)
        })?,
    )?;
    api.set(
        "GetNamePlateGUIDs",
        lua.create_function(|lua, ()| {
            let list = lua.create_table()?;
            for (i, (guid, _)) in bound(lua).into_iter().enumerate() {
                list.raw_set(
                    i + 1,
                    crate::script::pfui_host::guid_events::guid_string(guid),
                )?;
            }
            Ok(list)
        })?,
    )?;
    // The script's size, else the plates' own, in UI units: 0 before the first frame knows the
    // screen, as the DLL's conversion reads 0 there.
    api.set(
        "GetNamePlateSize",
        lua.create_function(|lua, ()| {
            let (width, height) = script_size(lua)
                .or_else(|| lua.app_data_ref::<Plates>().and_then(|p| p.own_size))
                .unwrap_or_default();
            Ok((f64::from(width), f64::from(height)))
        })?,
    )?;
    // Stored as given, unclamped, as floats; a new size lays the plates out at once.
    api.set(
        "SetNamePlateSize",
        lua.create_function(|lua, args: mlua::Variadic<Value>| {
            let arg = |i: usize| args.get(i).and_then(|v| number(lua, v));
            let (Some(width), Some(height)) = (arg(0), arg(1)) else {
                return Err(mlua::Error::runtime(
                    "Usage: C_NamePlate.SetNamePlateSize(width, height)",
                ));
            };
            let size = (width as f32, height as f32);
            let changed = crate::script::pfui_host::session::with(lua, |set: &mut ScriptSize| {
                let changed = set.0 != Some(size);
                set.0 = Some(size);
                changed
            });
            if changed {
                relayout(lua);
            }
            Ok(())
        })?,
    )?;
    lua.globals().set("C_NamePlate", api)?;
    let manager = lua.create_table()?;
    manager.set(
        "GetNamePlateHitTestInsets",
        lua.create_function(|lua, kind: Value| {
            let Some(kind) = number(lua, &kind) else {
                return Err(mlua::Error::runtime(
                    "Usage: local left, right, top, bottom = \
                     C_NamePlateManager.GetNamePlateHitTestInsets(type)",
                ));
            };
            let [left, right, top, bottom] = lua
                .app_data_ref::<Plates>()
                .map_or([0.0; 4], |p| p.insets[type_index(kind)])
                .map(f64::from);
            Ok((left, right, top, bottom))
        })?,
    )?;
    manager.set(
        "SetNamePlateHitTestInsets",
        lua.create_function(|lua, args: mlua::Variadic<Value>| {
            let mut values = [0.0; 5];
            for (i, value) in values.iter_mut().enumerate() {
                *value = args.get(i).and_then(|v| number(lua, v)).ok_or_else(|| {
                    mlua::Error::runtime(
                        "Usage: C_NamePlateManager.SetNamePlateHitTestInsets(type, left, right, \
                         top, bottom)",
                    )
                })?;
            }
            if let Some(mut plates) = lua.app_data_mut::<Plates>() {
                plates.insets[type_index(values[0])] = [1, 2, 3, 4].map(|i| values[i] as f32);
            }
            Ok(())
        })?,
    )?;
    lua.globals().set("C_NamePlateManager", manager)?;
    stacking::install(lua)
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
    // The gate hands its units nearest the seat point first; the engine's list runs farthest
    // first.
    if let Some(mut plates) = lua.app_data_mut::<Plates>() {
        plates.order = states.iter().rev().map(|state| state.key).collect();
    }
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
    // The hit test's plate types, asked while the host is lent, only while an inset is set.
    let insets = lua.app_data_ref::<Plates>().expect("plates").insets;
    let friendly: HashMap<u64, bool> = if insets == [[0.0; 4]; 2] {
        HashMap::new()
    } else {
        current
            .iter()
            .map(|&(guid, _)| {
                let side = crate::script::live::ask(lua, &PlateSideQuery(guid)).unwrap_or(false);
                (guid, side)
            })
            .collect()
    };
    let mut plates = lua.app_data_mut::<Plates>().expect("plates");
    plates.friendly = friendly;
    plates.last = current
        .into_iter()
        .filter(|(guid, _)| !deferred.contains(guid))
        .collect();
}
