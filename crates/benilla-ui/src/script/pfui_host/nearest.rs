//! ClassicAPI's `TargetNearest*` and `TargetDirection*` globals, the ones 4.3.4 has and 1.12
//! lacks: `TargetNearest`, `TargetNearestEnemyPlayer` and `TargetNearestFriendPlayer` are three
//! more modes of the TAB cycle the stock shims run (gate included), and `TargetDirectionEnemy` /
//! `TargetDirectionFriend(facing[, angle])` pick the unit nearest a direction on screen and hold
//! it until `TargetDirectionFinished()`; the app runs both on its TAB scan.
//!
//! Follows ClassicAPI's `target/Nearest.cpp`.

use mlua::{Lua, Value};

use crate::script::calls::{submit, NearestMode, ScriptCall};
use crate::script::SelectionRequest;

/// `DirectionScript`: a numeric facing, else `usage` is raised; the angle when it is a number.
fn direction(lua: &Lua, friend: bool, usage: &'static str) -> mlua::Result<mlua::Function> {
    lua.create_function(move |lua, (facing, angle): (Value, Value)| {
        let number = |v: Value| lua.coerce_number(v).ok().flatten();
        let Some(facing) = number(facing) else {
            return Err(mlua::Error::runtime(usage));
        };
        let angle = number(angle).unwrap_or(0.0);
        // The select binds a spell awaiting its target as any select does.
        let may_cast = crate::script::protected::select_may_cast(lua);
        submit(
            lua,
            ScriptCall::Select {
                request: SelectionRequest::PfuiDirection {
                    friend,
                    facing: (facing as f32).to_bits(),
                    angle: (angle as f32).to_bits(),
                },
                may_cast,
            },
        )
    })
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    for (name, mode) in [
        ("TargetNearest", NearestMode::Any),
        ("TargetNearestEnemyPlayer", NearestMode::EnemyPlayer),
        ("TargetNearestFriendPlayer", NearestMode::FriendPlayer),
    ] {
        g.set(name, crate::script::input_verbs::nearest_verb(lua, mode)?)?;
    }
    g.set(
        "TargetDirectionEnemy",
        direction(lua, false, "Usage: TargetDirectionEnemy(facing)")?,
    )?;
    g.set(
        "TargetDirectionFriend",
        direction(lua, true, "Usage: TargetDirectionFriend(facing)")?,
    )?;
    g.set(
        "TargetDirectionFinished",
        lua.create_function(|lua, ()| {
            submit(
                lua,
                ScriptCall::Select {
                    request: SelectionRequest::PfuiDirectionFinished,
                    may_cast: true,
                },
            )
        })?,
    )?;
    Ok(())
}
