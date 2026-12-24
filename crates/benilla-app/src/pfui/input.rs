//! The ClassicAPI input the extension's VM sees beside 1.12's: `GLOBAL_MOUSE_DOWN` and
//! `GLOBAL_MOUSE_UP` for every button press and release, the clipboard `CopyToClipboard` fills,
//! the ground under the cursor that the `AtCursor` verbs place at, and the left and right modifier
//! keys (`MODIFIER_STATE_CHANGED`), from each key's record and as the frame leaves them.

use benilla_ui::script::{ScriptValue, UiScript};
use bevy::input::keyboard::KeyboardInput;
use bevy::input::ButtonState;
use bevy::prelude::*;
use bevy::window::{PrimaryWindow, RawHandleWrapper};

pub(super) fn register(app: &mut App) {
    app.add_systems(
        Update,
        (copy_to_clipboard, cursor_point, modifier_sides, held_mouse)
            .in_set(crate::ui_script::UiFeed)
            .run_if(crate::ui_script::ingame_ui_up),
    );
}

/// The modifier keys by side, in the order of the layer's side bits.
const MODIFIER_SIDES: [KeyCode; 6] = [
    KeyCode::ShiftLeft,
    KeyCode::ShiftRight,
    KeyCode::ControlLeft,
    KeyCode::ControlRight,
    KeyCode::AltLeft,
    KeyCode::AltRight,
];

/// A key's record, its modifiers already pushed: a modifier key's side moves and its
/// `MODIFIER_STATE_CHANGED` goes out, ahead of every handler of the key.
pub(crate) fn modifier_key(script: &UiScript, ev: &KeyboardInput) {
    if let Some(side) = MODIFIER_SIDES.iter().position(|key| *key == ev.key_code) {
        let down = ev.state == ButtonState::Pressed;
        benilla_ui::script::pfui_host::modifier_keys::record(script.lua(), side, down);
    }
}

/// The sides held after the frame's records, for what no record told: a window deactivate lets
/// every key go.
fn modifier_sides(keys: Option<Res<ButtonInput<KeyCode>>>, script: Option<NonSend<UiScript>>) {
    let Some(script) = script else { return };
    let down = keys.map_or(0u8, |keys| {
        MODIFIER_SIDES
            .iter()
            .enumerate()
            .filter(|(_, key)| keys.pressed(**key))
            .fold(0, |mask, (side, _)| mask | 1 << side)
    });
    benilla_ui::script::pfui_host::modifier_keys::settle(script.lua(), down);
}

/// The held mouse buttons as the engine's mask, once a frame.
fn held_mouse(buttons: Option<Res<ButtonInput<MouseButton>>>, script: Option<NonSend<UiScript>>) {
    let Some(script) = script else { return };
    let held = buttons.map_or(0u32, |buttons| {
        [
            (MouseButton::Left, 0x01),
            (MouseButton::Middle, 0x02),
            (MouseButton::Right, 0x04),
            // The click names' pairing (`ui_script/input.rs`): Forward is Button4.
            (MouseButton::Forward, 0x08),
            (MouseButton::Back, 0x10),
        ]
        .iter()
        .filter(|(button, _)| buttons.pressed(*button))
        .fold(0, |mask, (_, bit)| mask | bit)
    });
    benilla_ui::script::pfui_host::held_mouse::set_held(script.lua(), held);
}

/// The world point under the cursor as the frame's pick left it, in wire coordinates.
fn cursor_point(
    pick: Option<Res<crate::target::PickOcclusion>>,
    script: Option<NonSend<UiScript>>,
) {
    let Some(script) = script else { return };
    let pick = pick.as_deref();
    let hit = pick
        .and_then(|pick| pick.point)
        .filter(|point| point.is_finite());
    // The ray's origin: the trace puts the hit at `origin + ray·distance`.
    let near = pick.and_then(|pick| Some(hit? - *pick.ray? * pick.distance));
    benilla_ui::script::pfui_host::macro_verbs::set_cursor_point(
        script.lua(),
        hit.map(benilla_assets::coords::bevy_to_wow),
        near.filter(|near| near.is_finite())
            .map(benilla_assets::coords::bevy_to_wow),
    );
}

/// A press or release, named as the UI's handlers get it, before the frame under the cursor gets
/// its `OnMouseDown` or `OnMouseUp`.
pub(crate) fn global_mouse(script: &UiScript, button: &str, down: bool) {
    benilla_ui::script::pfui_host::held_mouse::set_button(script.lua(), button, down);
    let event = if down {
        "GLOBAL_MOUSE_DOWN"
    } else {
        "GLOBAL_MOUSE_UP"
    };
    benilla_ui::script::pfui_host::fire_pfui_event(
        script.lua(),
        event,
        vec![ScriptValue::Str(button.to_string())],
    );
}

/// The text a script copied this frame, written as the EditBox's copy writes it.
fn copy_to_clipboard(
    script: Option<NonSend<UiScript>>,
    window: Query<Option<&RawHandleWrapper>, With<PrimaryWindow>>,
    mut clipboard: NonSendMut<crate::textinput::HostClipboard>,
) {
    let Some(script) = script else { return };
    let Some(text) = benilla_pfui::take_clipboard(&script) else {
        return;
    };
    let handle = window.single().ok().flatten();
    clipboard.write(crate::textinput::wayland_display(handle), &text);
}
