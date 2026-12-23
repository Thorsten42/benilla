//! Nampower's unit event fan-out (`NP_EnableUnitEvents*`, the `*_GUID` events, `UNIT_COMBAT_GUID`)
//! and its `KEY_DOWN`/`KEY_UP`.
//!
//! Follows Nampower's `unit.cpp`, `misc_scripts.cpp`.

use crate::bindings::{chord::walk_name, LayoutNames};
use crate::textinput::keymap::Mods;
use crate::ui_unit::UnitCombatFeedback;
use benilla_pfui::nampower as api;
use benilla_ui::script::{pfui_host, ScriptValue as V, UiScript};
use bevy::prelude::KeyCode;

fn guid_text(guid: u64) -> V {
    V::Str(format!("0x{guid:016X}"))
}

fn tokens(script: &UiScript, guid: u64) -> Vec<String> {
    let mut tokens = script.unit_tokens_of(guid);
    tokens.sort_by_key(|token| api::unit_token_rank(token));
    tokens
}

/// `SendUnitSignalHook` in place of the engine's fan-out, `id` the engine's event id. False in a VM
/// without Nampower.
pub(crate) fn signal_unit(script: &mut UiScript, guid: u64, id: u16, event: &str) -> bool {
    if !api::installed(script.lua()) {
        return false;
    }
    let rules = api::unit_rules(script.lua());
    let tokens = tokens(script, guid);
    let named = !tokens.is_empty();
    let flags = api::unit_flags(&tokens);
    for token in tokens.into_iter().filter(|t| rules.passes(t, false)) {
        script.fire_event_for_token(event, vec![V::Str(token)]);
    }
    if guid == 0 {
        return true;
    }
    if rules.raw_guid(id) {
        script.fire_event_for_token(event, vec![guid_text(guid)]);
    }
    api::fire_guid_twin(script.lua(), event, guid, &flags);
    // A ClassicAPI client's GUID listeners take it once, after the fan-out, whatever tokens
    // Nampower's rules passed (`unit/TokenEvents.cpp`'s `Broadcast` ends with `FireGuid`); a unit
    // no engine token names is the layer's feeds' to signal (`fire_custom_token_walks`).
    if named {
        script.fire_guid_turn(event, guid, Vec::new());
    }
    true
}

/// `CGGameUI_ShowCombatFeedbackHook` in place of the engine's `UNIT_COMBAT` fan-out. False in a VM
/// without Nampower.
pub(crate) fn unit_combat(script: &mut UiScript, ev: &UnitCombatFeedback) -> bool {
    if !api::installed(script.lua()) {
        return false;
    }
    let rules = api::unit_rules(script.lua());
    let tokens = tokens(script, ev.guid);
    let flags = api::unit_flags(&tokens);
    for token in tokens.into_iter().filter(|t| rules.passes(t, true)) {
        script.fire_event_for_token(
            "UNIT_COMBAT",
            vec![
                V::Str(token),
                V::Str(ev.action.to_string()),
                V::Str(ev.flags.to_string()),
                V::Int(i64::from(ev.amount)),
                V::Int(i64::from(ev.school)),
            ],
        );
    }
    if ev.guid != 0 {
        pfui_host::fire_pfui_event(
            script.lua(),
            "UNIT_COMBAT_GUID",
            vec![
                guid_text(ev.guid),
                V::Str(ev.action.to_string()),
                V::Int(i64::from(ev.amount)),
                V::Int(i64::from(ev.school)),
                V::Int(i64::from(ev.hit_info)),
                V::Int(flags.pet.into()),
                V::Int(flags.party),
                V::Int(flags.raid),
            ],
        );
        // As [`signal_unit`]: ClassicAPI's `CombatFeedbackSite` ends with `FireGuid`.
        script.fire_guid_turn(
            "UNIT_COMBAT",
            ev.guid,
            vec![
                V::Str(ev.action.to_string()),
                V::Str(ev.flags.to_string()),
                V::Int(i64::from(ev.amount)),
                V::Int(i64::from(ev.school)),
            ],
        );
    }
    true
}

/// `EmitKeyEvent`, after the interface and the world frame had the key: the engine's key code, the
/// held modifiers, whether it repeats, and the time in ms. Nothing before the player is in the
/// world.
pub(crate) fn key(
    script: &UiScript,
    code: KeyCode,
    down: bool,
    repeat: bool,
    mods: Mods,
    layout: &LayoutNames,
) {
    let lua = script.lua();
    let event = if down { "KEY_DOWN" } else { "KEY_UP" };
    if !pfui_host::has_listeners(lua, event) || !api::installed(lua) || api::player(lua) == 0 {
        return;
    }
    let Some(key) = key_number(code, layout) else {
        return;
    };
    let meta = i64::from(mods.shift) | i64::from(mods.ctrl) << 1 | i64::from(mods.alt) << 2;
    pfui_host::fire_pfui_event(
        lua,
        event,
        vec![
            V::Int(key),
            V::Int(meta),
            V::Int(repeat.into()),
            V::Int((api::now(lua) * 1000.0) as i64),
        ],
    );
}

/// The engine's `KEY` number for a key (the name table `0x64b3c0` prints from), `None` for one the
/// client drops.
fn key_number(code: KeyCode, layout: &LayoutNames) -> Option<i64> {
    match code {
        KeyCode::ScrollLock => return Some(528),
        KeyCode::Pause => return Some(529),
        _ => (),
    }
    let name = walk_name(code, layout)?;
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return Some(match c {
            '`' | '~' => 256,
            '+' | '=' => 272,
            '-' => 273,
            '[' => 274,
            ']' => 275,
            '/' => 276,
            '\\' => 277,
            ';' => 278,
            '\'' => 279,
            ',' => 280,
            '.' => 281,
            c => i64::from(u32::from(c)),
        });
    }
    if let Some(n) = name
        .strip_prefix("NUMPAD")
        .and_then(|n| n.parse::<i64>().ok())
    {
        return Some(257 + n);
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<i64>().ok()) {
        return (1..=12).contains(&n).then_some(767 + n);
    }
    Some(match name.as_str() {
        "SHIFT" => 0,
        "CTRL" => 1,
        "ALT" => 2,
        "SPACE" => 32,
        "NUMPADPLUS" => 267,
        "NUMPADMINUS" => 268,
        "NUMPADMULTIPLY" => 269,
        "NUMPADDIVIDE" => 270,
        "NUMPADDECIMAL" => 271,
        "ESCAPE" => 512,
        "ENTER" => 513,
        "BACKSPACE" => 514,
        "TAB" => 515,
        "LEFT" => 516,
        "UP" => 517,
        "RIGHT" => 518,
        "DOWN" => 519,
        "INSERT" => 520,
        "DELETE" => 521,
        "HOME" => 522,
        "END" => 523,
        "PAGEUP" => 524,
        "PAGEDOWN" => 525,
        "CAPSLOCK" => 526,
        "NUMLOCK" => 527,
        "PRINTSCREEN" => 530,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_ui::script::UnitGuids;

    fn vm() -> UiScript {
        let mut script = UiScript::new().unwrap();
        benilla_pfui::install(&script).unwrap();
        script.set_unit_guids(&UnitGuids {
            player: 3,
            target: 9,
            ..Default::default()
        });
        script
            .run(
                r#"
                rows = {}
                f = CreateFrame("Frame")
                f:SetScript("OnEvent", function()
                  table.insert(rows, event .. ":" .. table.concat({arg1, arg2, arg3, arg4, arg5,
                    arg6, arg7, arg8}, ","))
                end)
                for _, name in {"UNIT_HEALTH", "UNIT_HEALTH_GUID", "UNIT_COMBAT",
                  "UNIT_COMBAT_GUID", "KEY_DOWN", "KEY_UP"} do f:RegisterEvent(name) end
                "#,
            )
            .unwrap();
        script
    }

    fn rows(script: &UiScript) -> String {
        script
            .lua()
            .load("local r = table.concat(rows, ' '); rows = {}; return r")
            .eval()
            .unwrap()
    }

    /// A unit event goes to each token, to the raw GUID, then to its `_GUID` twin with the flags; a
    /// unit no token names has the last two alone.
    #[test]
    fn a_unit_event_goes_out_by_token_guid_and_twin() {
        let mut script = vm();
        assert!(signal_unit(&mut script, 9, 16, "UNIT_HEALTH"));
        assert_eq!(
            rows(&script),
            "UNIT_HEALTH:target UNIT_HEALTH:0x0000000000000009 \
             UNIT_HEALTH_GUID:0x0000000000000009,0,1,0,0,0,0"
        );
        script.run("SetCVar('NP_EnableUnitEventsGuid', 0)").unwrap();
        signal_unit(&mut script, 77, 16, "UNIT_HEALTH");
        assert_eq!(
            rows(&script),
            "UNIT_HEALTH_GUID:0x000000000000004D,0,0,0,0,0,0"
        );
    }

    #[test]
    fn combat_feedback_carries_its_hit_flags_by_guid() {
        let mut script = vm();
        let ev = UnitCombatFeedback {
            guid: 9,
            action: "WOUND",
            flags: "CRITICAL",
            amount: 40,
            school: 2,
            hit_info: 0x80,
        };
        assert!(unit_combat(&mut script, &ev));
        assert_eq!(
            rows(&script),
            "UNIT_COMBAT:target,WOUND,CRITICAL,40,2 \
             UNIT_COMBAT_GUID:0x0000000000000009,WOUND,40,2,128,0,0,0"
        );
    }

    #[test]
    fn a_key_event_carries_the_engines_code_and_the_modifiers() {
        let script = vm();
        let layout = LayoutNames::default();
        let mods = Mods {
            shift: true,
            ctrl: false,
            alt: true,
            sup: false,
        };
        key(&script, KeyCode::F12, true, true, mods, &layout);
        key(
            &script,
            KeyCode::ShiftLeft,
            false,
            false,
            Mods::default(),
            &layout,
        );
        key(&script, KeyCode::SuperLeft, true, false, mods, &layout);
        assert_eq!(rows(&script), "KEY_DOWN:779,5,1,0 KEY_UP:0,0,0,0");
        for (code, number) in [
            (KeyCode::Numpad7, 264),
            (KeyCode::NumpadDecimal, 271),
            (KeyCode::Pause, 529),
            (KeyCode::PageDown, 525),
            (KeyCode::Space, 32),
        ] {
            assert_eq!(key_number(code, &layout), Some(number), "{code:?}");
        }
    }
}
