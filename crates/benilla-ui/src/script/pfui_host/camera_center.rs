//! ClassicAPI's `CenterCamera()`: the follow camera eases back behind its unit, 15 degrees down. The
//! client moves the camera (`benilla-app`'s `player/camera_center.rs`) on its next step, which takes
//! the request here.
//!
//! Follows ClassicAPI's `camera/Center.cpp`.

use mlua::Lua;

#[derive(Default)]
struct Asked(bool);

/// Whether a call asked for it since the last time.
pub fn take(lua: &Lua) -> bool {
    lua.app_data_mut::<Asked>()
        .is_some_and(|mut asked| std::mem::take(&mut asked.0))
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Asked::default());
    lua.globals().set(
        "CenterCamera",
        lua.create_function(|lua, ()| {
            if let Some(mut asked) = lua.app_data_mut::<Asked>() {
                asked.0 = true;
            }
            Ok(())
        })?,
    )
}
