//! A mouseover a frame or a script publishes in place of the world's pick: the unit of a hovered
//! frame with a `unit` attribute, and Nampower's `SetMouseoverUnit`. Both hand the unit to the
//! engine's publisher (`0x492890`). The world publishes only when its own pick changes
//! (`0x4820ad`), so the unit stays until the pick names something, the frame is left or the
//! script clears it.
//!
//! Follows ClassicAPI's `frame/Attributes.cpp` (`MouseoverTick`) and Nampower's `unit_scripts.cpp`
//! (`Script_SetMouseoverUnit`).

use mlua::Lua;

use super::units::focus;
use crate::script::{mouseover, tooltip_unit, Model};

/// What the world pick names: a unit, a corpse and an object.
pub type WorldPick = [Option<u64>; 3];

#[derive(Clone, Copy, Default)]
struct Published {
    /// The hovered attribute frame's unit, which wins while there is one.
    frame: Option<u64>,
    /// `SetMouseoverUnit`'s.
    set: Option<u64>,
    /// The world's pick as last seen; none of a window's.
    pick: WorldPick,
}

fn published(lua: &Lua) -> Published {
    lua.app_data_ref::<Published>()
        .map(|p| *p)
        .unwrap_or_default()
}

/// The unit a frame or a script holds as the mouseover.
pub fn held(lua: &Lua) -> Option<u64> {
    let now = published(lua);
    now.frame.or(now.set)
}

/// The hovered frame's unit, once a frame. A frame left clears the mouseover, a set one included.
pub fn frame_unit(lua: &Lua, guid: Option<u64>) {
    let mut now = published(lua);
    if now.frame == guid {
        return;
    }
    now.frame = guid;
    now.set = None;
    lua.set_app_data(now);
}

/// The world's pick this frame, all none where a window holds the cursor: a pick that changed to
/// something is the world's to publish.
pub fn world_pick(lua: &Lua, pick: WorldPick) {
    let mut now = published(lua);
    if now.pick == pick {
        return;
    }
    now.pick = pick;
    if pick.iter().any(Option::is_some) {
        now.set = None;
    }
    lua.set_app_data(now);
}

/// `SetMouseoverUnit`: publishes `guid` at once, `None` for nobody, with the tooltip and
/// `UPDATE_MOUSEOVER_UNIT` of a unit in view. Answers whether there is a mouseover after it.
pub fn set(lua: &Lua, guid: Option<u64>) -> bool {
    let mut now = published(lua);
    now.set = guid;
    lua.set_app_data(now);
    // The publisher shows the unit again even when it names the same one.
    mouseover::publish(lua, None);
    let Some(guid) = guid else {
        return false;
    };
    mouseover::publish(lua, Some(guid));
    let Some(state) = focus::state(lua, guid) else {
        return true;
    };
    let target = focus::target_of(lua, guid);
    {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        model.unit_guids.mouseover = guid;
        model.unit_guids.held.insert(guid, target);
        model.units_by_lower.insert("mouseover".into(), state);
    }
    tooltip_unit::show_world_unit(lua, "mouseover");
    true
}
