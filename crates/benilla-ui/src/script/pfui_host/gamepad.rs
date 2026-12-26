//! ClassicAPI's gamepad input as its client answers it with no gamepad connected: the frames that
//! take gamepad buttons and sticks, freelook, cursor control, whether the mouse is in use, targeting
//! with the stick, the gamepad action bars' storage, and the unit that shows the gamepad's interact
//! icon. `C_GamePad` itself is `gamepad.lua`'s, as the glue screens have it too.
//!
//! Deviation: no gamepad is ever connected, because this client reads none yet. `GamePadEnable`
//! turns support on and says so, but no device appears: `OnGamePadButtonDown`, `OnGamePadButtonUp`
//! and `OnGamePadStick` never run, and `GAME_PAD_CONNECTED`, `GAME_PAD_DISCONNECTED` and
//! `GAME_PAD_POWER_CHANGED` ([`SILENT`]) never fire.
//!
//! Follows ClassicAPI's `gamepad/Buttons.cpp`, `gamepad/Movement.cpp`, `gamepad/Cursor.cpp`,
//! `gamepad/GamePad.cpp`, `gamepad/Targeting.cpp`, `gamepad/ActionStorage.cpp` and
//! `target/GamepadInteract.cpp`.

use std::collections::HashSet;

use mlua::{Lua, Table, Value};

use super::client_errors::{bad_argument, bool_arg, enum_arg, index_arg, unit_token_arg};
use super::{data_loads::namespace, fire_pfui_event, own_globals};
use crate::script::binding_abi::s_str_to_float;
use crate::script::object::frame_handle_of;
use crate::script::{cvar_text, CvarRows, CvarVerdict, Model, ScriptValue, REG_FRAME_METHODS};
use crate::widget::FrameHandle;

/// The events of a device, known and never fired.
pub const SILENT: [&str; 3] = [
    "GAME_PAD_CONNECTED",
    "GAME_PAD_DISCONNECTED",
    "GAME_PAD_POWER_CHANGED",
];

/// The settings whose change says something of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Setting {
    Enable,
    StickAxisButtons,
    PossessBar,
    StanceBar,
}

impl Setting {
    const ALL: [(Setting, &'static str); 4] = [
        (Setting::Enable, "GamePadEnable"),
        (Setting::StickAxisButtons, "GamePadStickAxisButtons"),
        (Setting::PossessBar, "GamepadPossessBarOverride"),
        (Setting::StanceBar, "GamepadStanceBarOverride"),
    ];

    fn name(self) -> &'static str {
        Self::ALL[self as usize].1
    }
}

/// The action slots of the gamepad bars: three pages of 28 from the first, then a bar of eight for
/// each stance or form.
const FIRST_ACTION_SLOT: i64 = 181;
const LAST_ACTION_SLOT: i64 = 360;
const SLOTS_PER_BAR: i64 = 8;
const FIRST_STANCE_SLOT: i64 = FIRST_ACTION_SLOT + 3 * 28;
/// The pet's slots of the possess bar, one gamepad bar.
const FIRST_PET_SLOT: i64 = 11;
const LAST_PET_SLOT: i64 = FIRST_PET_SLOT + SLOTS_PER_BAR - 1;

/// What one interface state keeps.
#[derive(Default)]
struct Pad {
    buttons: HashSet<FrameHandle>,
    sticks: HashSet<FrameHandle>,
    freelook: bool,
    /// When the mouse last moved.
    mouse_at: Option<f64>,
    /// `SetAllowHoverEventsWithFreeLook(false)`.
    no_hover: bool,
    /// The unit `SetPreferredGamepadInteractTarget` named, 0 for none.
    preferred: u64,
}

fn with<R>(lua: &Lua, f: impl FnOnce(&mut Pad) -> R) -> Option<R> {
    lua.app_data_mut::<Pad>().map(|mut pad| f(&mut pad))
}

/// C's `atoi` as these settings are read.
fn number(text: &str) -> i32 {
    s_str_to_float(text) as i32
}

/// Whether a `GamePadEnable` text turns support on.
fn turns_on(text: &str) -> bool {
    number(text) != 0 || text.eq_ignore_ascii_case("true")
}

fn setting(lua: &Lua, name: &str) -> i32 {
    cvar_text(lua, name).map_or(0, |text| number(&text))
}

/// `GamePadEnable`'s change callback says what it did, also for a value that changes nothing.
pub fn check_enable(value: &str, _applied: &str, _rows: CvarRows<'_>) -> CvarVerdict {
    let state = if turns_on(value) {
        "enabled"
    } else {
        "disabled"
    };
    CvarVerdict {
        accept: true,
        lines: vec![format!("GamePad input {state}.")],
    }
}

/// `GamePadSingleActiveID` is 0, every device together, to 5.
pub fn check_active_device(value: &str, _applied: &str, _rows: CvarRows<'_>) -> CvarVerdict {
    CvarVerdict {
        accept: (0..=5).contains(&number(value)),
        lines: Vec::new(),
    }
}

/// A setting's value moved from `before`: one of these four is noted for the next frame, with the
/// value it had before its first change.
pub(crate) fn moved(model: &mut Model, registered: &str, before: &str) {
    let Some((setting, _)) = (Setting::ALL.iter())
        .find(|(_, name)| name.eq_ignore_ascii_case(registered))
        .copied()
    else {
        return;
    };
    if !model.gamepad_moves.iter().any(|(kept, _)| *kept == setting) {
        model.gamepad_moves.push((setting, before.to_string()));
    }
}

/// The frame's part: the moved settings' events, and freelook ends, as support that is on finds no
/// gamepad to hold it.
pub fn frame(lua: &Lua) {
    let moves = lua
        .app_data_mut::<Model>()
        .map(|mut model| std::mem::take(&mut model.gamepad_moves))
        .unwrap_or_default();
    let on = || cvar_text(lua, "GamePadEnable").is_some_and(|text| turns_on(&text));
    for (moved, before) in moves {
        match moved {
            Setting::Enable if on() == turns_on(&before) => {}
            Setting::Enable | Setting::StickAxisButtons => {
                if on() {
                    fire_pfui_event(lua, "GAME_PAD_CONFIGS_CHANGED", vec![]);
                }
            }
            Setting::PossessBar | Setting::StanceBar => {
                let (before, now) = (number(&before), setting(lua, moved.name()));
                if before != now {
                    let event = if moved == Setting::PossessBar {
                        "GAMEPAD_POSSESS_BAR_OVERRIDE_CHANGED"
                    } else {
                        "GAMEPAD_STANCE_BAR_OVERRIDE_CHANGED"
                    };
                    let values = [before, now].map(|n| ScriptValue::Int(i64::from(n)));
                    fire_pfui_event(lua, event, values.to_vec());
                }
            }
        }
    }
    if with(lua, |pad| pad.freelook) == Some(true) && on() {
        set_freelook(lua, false);
    }
}

/// The mouse moved: it is in use, and it ends freelook.
pub fn mouse_moved(lua: &Lua) {
    let now = lua.app_data_ref::<Model>().map(|model| model.now);
    with(lua, |pad| pad.mouse_at = now);
    set_freelook(lua, false);
}

fn set_freelook(lua: &Lua, on: bool) {
    if with(lua, |pad| std::mem::replace(&mut pad.freelook, on) != on) == Some(true) {
        fire_pfui_event(lua, "GAME_PAD_ACTIVE_CHANGED", vec![ScriptValue::Bool(on)]);
    }
}

/// Whether the mouse moved within `GamePadOverlapMouseMs`.
fn using_mouse(lua: &Lua) -> bool {
    let window = f64::from(setting(lua, "GamePadOverlapMouseMs").max(0)) / 1000.0;
    let now = lua.app_data_ref::<Model>().map_or(0.0, |model| model.now);
    with(lua, |pad| pad.mouse_at)
        .flatten()
        .is_some_and(|at| now - at < window)
}

/// `SetScript` or `HookScript` set a function: a gamepad script turns its input on for the frame. An
/// XML handler does not.
pub(crate) fn handler_set(lua: &Lua, frame: &Table, script: &str) -> mlua::Result<()> {
    let is = |name: &str| script.eq_ignore_ascii_case(name);
    let button = is("OnGamePadButtonDown") || is("OnGamePadButtonUp");
    if button || is("OnGamePadStick") {
        let h = frame_handle_of(lua, frame)?;
        with(lua, |pad| set(pad, button).insert(h));
    }
    Ok(())
}

fn set(pad: &mut Pad, buttons: bool) -> &mut HashSet<FrameHandle> {
    if buttons {
        &mut pad.buttons
    } else {
        &mut pad.sticks
    }
}

/// The icon that stands for the gamepad's interact button over the unit
/// `SetPreferredGamepadInteractTarget` named, in the label style of no device.
pub(super) fn glyph(lua: &Lua, guid: u64) -> Option<&'static str> {
    let preferred = with(lua, |pad| pad.preferred).unwrap_or(0);
    (guid != 0 && guid == preferred).then_some("Interface\\Cursor\\xbox_x.blp")
}

/// The first action slot of the stance bar for a bonus bar of the pager.
fn stance_slot(bonus_bar: i64) -> Option<i64> {
    let bars = (LAST_ACTION_SLOT - FIRST_STANCE_SLOT + 1) / SLOTS_PER_BAR;
    (1..=bars)
        .contains(&bonus_bar)
        .then(|| FIRST_STANCE_SLOT + (bonus_bar - 1) * SLOTS_PER_BAR)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Pad::default());
    install_frames(lua)?;
    install_cursor(lua)?;
    install_storage(lua)?;
    let targeting = namespace(lua, "C_GamepadTargeting")?;
    targeting.set("Enable", lua.create_function(|_, ()| Ok(()))?)?;
    // Whether the stick picked the unit that was the target already.
    targeting.set("Disable", lua.create_function(|_, ()| Ok(false))?)?;
    targeting.set(
        "SetFilter",
        lua.create_function(|lua, filter: Value| {
            const USAGE: &str = "C_GamepadTargeting.SetFilter(filter)";
            enum_arg(lua, filter, 1, 2, USAGE)?
                .ok_or_else(|| bad_argument(1, None, None, USAGE))?;
            Ok(())
        })?,
    )?;
    lua.globals().set(
        "SetPreferredGamepadInteractTarget",
        lua.create_function(|lua, unit: Value| {
            let usage = "SetPreferredGamepadInteractTarget([unit])";
            let guid = unit_token_arg(lua, &unit, 1, usage)?.unwrap_or(0);
            with(lua, |pad| pad.preferred = guid);
            Ok(())
        })?,
    )
}

/// The four methods every frame has. No argument enables.
fn install_frames(lua: &Lua) -> mlua::Result<()> {
    let methods: Table = lua.named_registry_value(REG_FRAME_METHODS)?;
    for (buttons, enable, enabled) in [
        (true, "EnableGamePadButton", "IsGamePadButtonEnabled"),
        (false, "EnableGamePadStick", "IsGamePadStickEnabled"),
    ] {
        methods.set(
            enable,
            lua.create_function(move |lua, (frame, on): (Table, Value)| {
                let h = frame_handle_of(lua, &frame)?;
                let on = !matches!(on, Value::Boolean(false));
                with(lua, |pad| {
                    let frames = set(pad, buttons);
                    if on {
                        frames.insert(h);
                    } else {
                        frames.remove(&h);
                    }
                });
                Ok(())
            })?,
        )?;
        methods.set(
            enabled,
            lua.create_function(move |lua, frame: Table| {
                let h = frame_handle_of(lua, &frame)?;
                Ok(with(lua, |pad| set(pad, buttons).contains(&h)).unwrap_or(false))
            })?,
        )?;
    }
    Ok(())
}

/// Freelook, cursor control and which input is in use. Cursor control needs a connected gamepad, so
/// it never comes on.
fn install_cursor(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    let truth = |value: &Value| !matches!(value, Value::Nil | Value::Boolean(false));
    for name in [
        "CanGamePadControlCursor",
        "IsGamePadCursorControlEnabled",
        "IsUsingGamepad",
    ] {
        g.set(name, lua.create_function(|_, ()| Ok(false))?)?;
    }
    g.set(
        "SetGamePadCursorControl",
        lua.create_function(|_, ()| Ok(()))?,
    )?;
    g.set(
        "CanAutoSetGamePadCursorControl",
        lua.create_function(move |lua, enable: Value| {
            let freelook = with(lua, |pad| pad.freelook).unwrap_or(false);
            Ok(truth(&enable) && freelook && setting(lua, "GamePadCursorAutoEnable") != 0)
        })?,
    )?;
    g.set(
        "IsUsingMouse",
        lua.create_function(|lua, ()| Ok(using_mouse(lua)))?,
    )?;
    g.set(
        "IsGamePadFreelookEnabled",
        lua.create_function(|lua, ()| Ok(with(lua, |pad| pad.freelook).unwrap_or(false)))?,
    )?;
    g.set(
        "SetGamePadFreeLook",
        lua.create_function(move |lua, enable: Value| {
            set_freelook(lua, truth(&enable));
            Ok(())
        })?,
    )?;
    let pad = namespace(lua, "C_GamePad")?;
    pad.set(
        "GetAllowHoverEventsWithFreeLook",
        lua.create_function(|lua, ()| Ok(!with(lua, |pad| pad.no_hover).unwrap_or(false)))?,
    )?;
    pad.set(
        "SetAllowHoverEventsWithFreeLook",
        lua.create_function(|lua, enable: Value| {
            let usage = "C_GamePad.SetAllowHoverEventsWithFreeLook(enable)";
            let on = bool_arg(&enable, 1, usage)?;
            if with(lua, |pad| std::mem::replace(&mut pad.no_hover, !on) == on) == Some(true) {
                fire_pfui_event(
                    lua,
                    "GAME_PAD_ALLOW_HOVER_EVENTS_WITH_FREE_LOOK_CHANGED",
                    vec![ScriptValue::Bool(on)],
                );
            }
            Ok(())
        })?,
    )
}

/// `C_GamepadUI`: where the gamepad action bars keep their buttons.
fn install_storage(lua: &Lua) -> mlua::Result<()> {
    let ui = namespace(lua, "C_GamepadUI")?;
    for (name, slot) in [
        ("GetFirstGamepadActionStorageSlotIndex", FIRST_ACTION_SLOT),
        ("GetFirstGamepadPetActionStorageSlotIndex", FIRST_PET_SLOT),
    ] {
        ui.set(name, lua.create_function(move |_, ()| Ok(slot))?)?;
    }
    ui.set(
        "GetFirstGamepadActionBarStorageSlotIndexForActiveStance",
        lua.create_function(|lua, ()| {
            let bonus: Option<f64> = own_globals::call(lua, "GetBonusBarOffset", ())?;
            Ok(stance_slot(bonus.unwrap_or(0.0) as i64))
        })?,
    )?;
    for (name, argument, first, last) in [
        (
            "IsValidGamepadActionStorageSlotIndex",
            "gamepadActionStorageSlotIndex",
            FIRST_ACTION_SLOT,
            LAST_ACTION_SLOT,
        ),
        (
            "IsValidGamepadPossessBarStorageSlotIndex",
            "gamepadPossessBarStorageSlotIndex",
            FIRST_PET_SLOT,
            LAST_PET_SLOT,
        ),
    ] {
        ui.set(
            name,
            lua.create_function(move |lua, index: Value| {
                let usage = format!("local isValid = C_GamepadUI.{name}({argument})");
                let index = i64::from(index_arg(lua, index, 1, &usage)?) + 1;
                Ok((first..=last).contains(&index))
            })?,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_are_listed_in_their_own_order() {
        for (at, (setting, name)) in Setting::ALL.into_iter().enumerate() {
            assert_eq!(setting as usize, at);
            assert_eq!(setting.name(), name);
        }
    }

    #[test]
    fn a_stance_bar_follows_the_three_pages() {
        assert_eq!(stance_slot(0), None);
        assert_eq!(stance_slot(1), Some(265));
        assert_eq!(stance_slot(4), Some(289));
        assert_eq!(stance_slot(12), Some(353));
        assert_eq!(stance_slot(13), None);
    }

    #[test]
    fn support_is_on_for_a_number_or_the_word() {
        for (text, on) in [
            ("1", true),
            ("2", true),
            ("TRUE", true),
            ("0", false),
            ("", false),
            ("yes", false),
        ] {
            assert_eq!(turns_on(text), on, "{text:?}");
        }
        let rows: CvarRows = &|_| None;
        assert!(!check_active_device("6", "0", rows).accept);
        assert!(!check_active_device("-1", "0", rows).accept);
        assert!(check_active_device("5", "0", rows).accept);
        assert_eq!(
            check_enable("1", "0", rows).lines,
            ["GamePad input enabled."]
        );
    }
}
