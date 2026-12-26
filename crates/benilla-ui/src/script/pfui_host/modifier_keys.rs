//! ClassicAPI's left and right modifier keys (`input/Modifier.cpp`): `IsLeftShiftKeyDown`,
//! `IsRightShiftKeyDown`, `IsLeftControlKeyDown`, `IsRightControlKeyDown`, `IsLeftAltKeyDown` and
//! `IsRightAltKeyDown`, each 1 or nil, `IsModifierKeyDown` for any of them, and
//! `MODIFIER_STATE_CHANGED(key, down)` for each side that changed, `key` "LSHIFT", "RSHIFT",
//! "LCTRL", "RCTRL", "LALT" or "RALT" and `down` 1 or 0, in that order.
//!
//! The engine's own state, `IsShiftKeyDown` and its kin, says whether a key is held; a key's
//! records add only the side ([`record`]), so no side is held while the engine's key is not. The
//! event comes with the record, ahead of every frame's key handler, and once more after the
//! frame's records for what none of them told ([`settle`]).
//!
//! While a key's direct action runs, the modifiers of its own chord are not held for any reader
//! ([`hide`]).
//!
//! Follows ClassicAPI's `input/Modifier.cpp`.

use mlua::Lua;

use crate::script::{Model, ScriptValue};

const KEYS: [&str; 6] = ["LSHIFT", "RSHIFT", "LCTRL", "RCTRL", "LALT", "RALT"];

/// The names [`parse`] reads, each side bit `i` for `KEYS[i]`, a bare name both sides.
const NAMES: [(&str, u8); 9] = [
    ("LSHIFT", 1),
    ("RSHIFT", 2),
    ("SHIFT", 3),
    ("LCTRL", 4),
    ("RCTRL", 8),
    ("CTRL", 12),
    ("LALT", 16),
    ("RALT", 32),
    ("ALT", 48),
];

#[derive(Default)]
struct Sides {
    /// The sides the key records left down.
    down: u8,
    /// The held sides `MODIFIER_STATE_CHANGED` last told.
    told: u8,
}

/// The held sides, bit `i` for `KEYS[i]`: those down whose key the engine holds.
pub(super) fn held(lua: &Lua) -> u8 {
    let (shift, ctrl, alt) = lua
        .app_data_ref::<Model>()
        .expect("model app_data")
        .modifiers;
    let engine = [(shift, 3), (ctrl, 12), (alt, 48)]
        .into_iter()
        .filter(|(on, _)| *on)
        .fold(0, |mask, (_, pair)| mask | pair);
    lua.app_data_ref::<Sides>().map_or(0, |s| s.down) & engine
}

/// The sides down as the key records left them, a running binding's own among them
/// (`Modifier::HeldMask`).
pub(super) fn down(lua: &Lua) -> u8 {
    lua.app_data_ref::<Sides>().map_or(0, |s| s.down)
}

/// Tell each side that changed, and forget the sides the engine no longer holds.
fn reconcile(lua: &Lua) {
    let now = held(lua);
    let changed = {
        let Some(mut sides) = lua.app_data_mut::<Sides>() else {
            return;
        };
        sides.down = now;
        std::mem::replace(&mut sides.told, now) ^ now
    };
    for (bit, key) in KEYS.iter().enumerate() {
        if changed & (1 << bit) != 0 {
            super::fire_pfui_event(
                lua,
                "MODIFIER_STATE_CHANGED",
                vec![
                    ScriptValue::Str((*key).to_string()),
                    ScriptValue::Int(i64::from((now >> bit) & 1)),
                ],
            );
        }
    }
}

/// A modifier key's own record, the engine's state already the record's: side `KEYS[side]` went
/// `down` or came up.
pub fn record(lua: &Lua, side: usize, down: bool) {
    {
        let Some(mut sides) = lua.app_data_mut::<Sides>() else {
            return;
        };
        if down {
            sides.down |= 1 << side;
        } else {
            sides.down &= !(1 << side);
        }
    }
    reconcile(lua);
}

/// The sides down after a frame's records, bit `i` for `KEYS[i]`.
pub fn settle(lua: &Lua, down: u8) {
    if let Some(mut sides) = lua.app_data_mut::<Sides>() {
        sides.down = down & 0x3f;
    }
    reconcile(lua);
}

/// The engine's modifier keys while a direct action runs (`KeyStateOverride`): what was held comes
/// back as this drops.
pub(super) struct Hidden<'l> {
    lua: &'l Lua,
    before: (bool, bool, bool),
}

/// Hide the modifiers of the running key's chord, the pairs of `sides` ([`parse`]).
pub(super) fn hide(lua: &Lua, sides: u8) -> Hidden<'_> {
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    let before = model.modifiers;
    model.modifiers = (
        before.0 && sides & 3 == 0,
        before.1 && sides & 12 == 0,
        before.2 && sides & 48 == 0,
    );
    drop(model);
    Hidden { lua, before }
}

impl Drop for Hidden<'_> {
    fn drop(&mut self) {
        if let Some(mut model) = self.lua.app_data_mut::<Model>() {
            model.modifiers = self.before;
        }
    }
}

/// `ParseModifiers`: the modifier names `text` starts with, in any case, each with the `-` after it
/// if there is one, and the rest of the text.
pub(super) fn parse(text: &str) -> (u8, &str) {
    let (mut sides, mut rest) = (0, text);
    while let Some((name, bits)) = NAMES.iter().find(|(name, _)| {
        rest.get(..name.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(name))
    }) {
        sides |= bits;
        rest = &rest[name.len()..];
        rest = rest.strip_prefix('-').unwrap_or(rest);
    }
    (sides, rest)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Sides::default());
    for (name, sides) in [
        ("IsLeftShiftKeyDown", 1),
        ("IsRightShiftKeyDown", 2),
        ("IsLeftControlKeyDown", 4),
        ("IsRightControlKeyDown", 8),
        ("IsLeftAltKeyDown", 16),
        ("IsRightAltKeyDown", 32),
        ("IsModifierKeyDown", 0x3f),
    ] {
        lua.globals().set(
            name,
            lua.create_function(move |lua, ()| {
                Ok(crate::script::binding_abi::flag(held(lua) & sides != 0))
            })?,
        )?;
    }
    Ok(())
}
