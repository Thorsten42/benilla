//! Retail's player events that ride on 1.12's own: `PLAYER_IN_COMBAT_CHANGED(inCombat)` on
//! `PLAYER_REGEN_DISABLED` and `_ENABLED`, and `PLAYER_LEVEL_CHANGED(oldLevel, newLevel, real)` on
//! the player's `UNIT_LEVEL`, with the level the player had before, kept from world entry and
//! from each change. `PLAYER_LEVEL_UP` comes before the field changes, so it fires first. `real`
//! is retail's false for a level that only scales; 1.12 has no such level, so it is always true.
//!
//! Follows ClassicAPI's `unit/InCombatChanged.cpp`, `unit/LevelChanged.cpp`.

use benilla_ui::script::pfui_host::{self, session, units};
use benilla_ui::script::ScriptValue;
use mlua::{Lua, Value};

/// The player's level as last seen; 0 before world entry.
#[derive(Default)]
struct Level(u32);

fn player_level(lua: &Lua) -> u32 {
    units::unit_state(lua, units::player_guid(lua)).map_or(0, |state| state.level)
}

/// The engine's event `event` (with `arg1`) as the layer's listener heard it.
fn heard(lua: &Lua, event: &str, arg1: &Value) {
    match event {
        "PLAYER_ENTERING_WORLD" => {
            let level = player_level(lua);
            session::with::<Level, _>(lua, |seen| seen.0 = level);
        }
        "UNIT_LEVEL" => {
            if !matches!(arg1, Value::String(s) if s.to_string_lossy() == "player") {
                return;
            }
            let level = player_level(lua);
            let old = session::with::<Level, _>(lua, |seen| std::mem::replace(&mut seen.0, level));
            if old == 0 || level == 0 || level == old {
                return;
            }
            pfui_host::fire_pfui_event(
                lua,
                "PLAYER_LEVEL_CHANGED",
                vec![
                    ScriptValue::Int(i64::from(old)),
                    ScriptValue::Int(i64::from(level)),
                    ScriptValue::Bool(true),
                ],
            );
        }
        "PLAYER_REGEN_DISABLED" | "PLAYER_REGEN_ENABLED" => pfui_host::fire_pfui_event(
            lua,
            "PLAYER_IN_COMBAT_CHANGED",
            vec![ScriptValue::Bool(event == "PLAYER_REGEN_DISABLED")],
        ),
        _ => {}
    }
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    crate::chunk(
        lua,
        r#"local heard = ...
        local f = CreateFrame("Frame")
        f:RegisterEvent("PLAYER_ENTERING_WORLD")
        f:RegisterEvent("UNIT_LEVEL")
        f:RegisterEvent("PLAYER_REGEN_DISABLED")
        f:RegisterEvent("PLAYER_REGEN_ENABLED")
        f:SetScript("OnEvent", function() heard(event, arg1) end)"#,
    )?
    .set_name("@benilla-pfui/player_events")
    .call::<()>(lua.create_function(|lua, (event, arg1): (String, Value)| {
        heard(lua, &event, &arg1);
        Ok(())
    })?)
}

#[cfg(test)]
mod tests {
    use benilla_ui::script::{UiScript, UnitGuids, UnitState};

    fn player(level: u32) -> UnitState {
        UnitState {
            guid: 3,
            exists: true,
            name: Some("Tester".into()),
            level,
            ..Default::default()
        }
    }

    #[test]
    fn combat_and_level_changes_ride_on_the_engines_events() {
        let mut script = UiScript::new().unwrap();
        crate::install(&script).unwrap();
        script.set_unit_guids(&UnitGuids {
            player: 3,
            ..Default::default()
        });
        script.set_unit("player", Some(player(14)));
        script
            .run(
                "SEEN = {}
                local f = CreateFrame('Frame')
                f:RegisterEvent('PLAYER_IN_COMBAT_CHANGED')
                f:RegisterEvent('PLAYER_LEVEL_CHANGED')
                f:SetScript('OnEvent', function()
                  table.insert(SEEN, event .. ' ' .. tostring(arg1) .. ' ' .. tostring(arg2)
                    .. ' ' .. tostring(arg3))
                end)",
            )
            .unwrap();
        // A level change before world entry has no old level to name.
        script.set_unit("player", Some(player(15)));
        script.fire_event(
            "UNIT_LEVEL",
            vec![benilla_ui::script::ScriptValue::Str("player".into())],
        );
        script.fire_event("PLAYER_ENTERING_WORLD", vec![]);
        script.fire_event("PLAYER_REGEN_DISABLED", vec![]);
        script.fire_event("PLAYER_REGEN_ENABLED", vec![]);
        script.set_unit("player", Some(player(16)));
        script.fire_event(
            "UNIT_LEVEL",
            vec![benilla_ui::script::ScriptValue::Str("target".into())],
        );
        script.fire_event(
            "UNIT_LEVEL",
            vec![benilla_ui::script::ScriptValue::Str("player".into())],
        );
        script.fire_event(
            "UNIT_LEVEL",
            vec![benilla_ui::script::ScriptValue::Str("player".into())],
        );
        script
            .run(
                "assert(table.getn(SEEN) == 3, table.concat(SEEN, '; '))
                assert(SEEN[1] == 'PLAYER_IN_COMBAT_CHANGED true nil nil', SEEN[1])
                assert(SEEN[2] == 'PLAYER_IN_COMBAT_CHANGED false nil nil', SEEN[2])
                assert(SEEN[3] == 'PLAYER_LEVEL_CHANGED 15 16 true', SEEN[3])",
            )
            .unwrap();
    }
}
