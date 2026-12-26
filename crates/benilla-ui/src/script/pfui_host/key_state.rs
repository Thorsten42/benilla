//! ClassicAPI's `IsKeyDown(keyOrMouseName [, excludeBindingState])`: whether a key, a mouse button or
//! a gamepad button is held, a boolean, and nothing for a name that is none of them; and
//! `IsBindingForGamePad("KEY")`.
//!
//! A key goes by its binding name in any case but the `F` of `F1` to `F19`, one character as it
//! stands: "a" is no key, as a letter's key is "A". The six sided modifiers are `LSHIFT` to `RALT`;
//! while a binding runs, its own chord's modifiers read up unless the second argument is true.
//! `LMETA`, `RMETA`, `OEMCOMMA`, `OEMPERIOD` and `OEM1` to `OEM8` are known and never held. A gamepad
//! button is never held: no gamepad is ever connected here.
//!
//! Follows ClassicAPI's `input/KeyState.cpp`, `gamepad/Names.cpp`, `gamepad/Buttons.cpp`.

use mlua::{Lua, MultiValue, Value};

use super::{held_mouse, modifier_keys, mouse_input};
use crate::script::binding_abi::string_arg;
use crate::script::live::{ask, LiveQuery};

/// Whether the key of this binding name is down as of the call (the engine's held-key list,
/// `EventIsKeyDown`).
pub struct KeyHeldQuery(pub String);

impl LiveQuery for KeyHeldQuery {
    type Answer = bool;
}

/// The gamepad's buttons past `PAD`, by their index (`kButtonBinding`).
const PAD_BUTTONS: [&str; 32] = [
    "DUP",
    "DRIGHT",
    "DDOWN",
    "DLEFT",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "LSTICK",
    "RSTICK",
    "LSHOULDER",
    "RSHOULDER",
    "LTRIGGER",
    "RTRIGGER",
    "LSTICKUP",
    "LSTICKRIGHT",
    "LSTICKDOWN",
    "LSTICKLEFT",
    "RSTICKUP",
    "RSTICKRIGHT",
    "RSTICKDOWN",
    "RSTICKLEFT",
    "PADDLE1",
    "PADDLE2",
    "PADDLE3",
    "PADDLE4",
    "FORWARD",
    "BACK",
    "SYSTEM",
    "SOCIAL",
];

/// The keys named by a word of their own that 1.12 can hold.
const WORDS: [&str; 24] = [
    "SPACE",
    "NUMPADPLUS",
    "NUMPADMINUS",
    "NUMPADMULTIPLY",
    "NUMPADDIVIDE",
    "NUMPADDECIMAL",
    "NUMPADEQUALS",
    "ESCAPE",
    "ENTER",
    "BACKSPACE",
    "TAB",
    "LEFT",
    "UP",
    "RIGHT",
    "DOWN",
    "INSERT",
    "DELETE",
    "HOME",
    "END",
    "PAGEUP",
    "PAGEDOWN",
    "CAPSLOCK",
    "NUMLOCK",
    "PRINTSCREEN",
];

/// Whether `name` is a gamepad button's binding name, any case (`BindingToIndex`).
pub(crate) fn pad_button(name: &str) -> bool {
    name.get(..3)
        .is_some_and(|pad| pad.eq_ignore_ascii_case("PAD"))
        && PAD_BUTTONS
            .iter()
            .any(|button| button.eq_ignore_ascii_case(&name[3..]))
}

/// What a name says (`Parse`).
#[derive(Debug, PartialEq)]
enum Key {
    /// Not a key.
    Unknown,
    /// A sided modifier, its bit.
    Side(u8),
    /// A key this client never holds.
    Never,
    /// The key of this binding name.
    Named(String),
}

/// C's `strtol(text, 0, 10)`: the number `text` starts with, 0 for none.
fn strtol(text: &str) -> i64 {
    let text = text.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let n = digits
        .bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0i64, |n, b| {
            n.saturating_mul(10).saturating_add(i64::from(b - b'0'))
        });
    if negative {
        -n
    } else {
        n
    }
}

fn parse(name: &str) -> Key {
    let bytes = name.as_bytes();
    // One byte above a space, as a signed character.
    if let [c] = bytes {
        return match c {
            0x21..=0x7f => Key::Named(name.to_string()),
            _ => Key::Unknown,
        };
    }
    if let Some(side) = ["LSHIFT", "RSHIFT", "LCTRL", "RCTRL", "LALT", "RALT"]
        .iter()
        .position(|side| side.eq_ignore_ascii_case(name))
    {
        return Key::Side(1 << side);
    }
    if ["LMETA", "RMETA", "OEMCOMMA", "OEMPERIOD"]
        .iter()
        .any(|never| never.eq_ignore_ascii_case(name))
    {
        return Key::Never;
    }
    if let Some(word) = WORDS.iter().find(|word| word.eq_ignore_ascii_case(name)) {
        return Key::Named((*word).to_string());
    }
    let after = |prefix: &str| {
        name.get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
            .then(|| &name[prefix.len()..])
    };
    // The character after it alone counts, and one past '9' is no key.
    if let Some(rest) = after("NUMPAD") {
        return match rest.as_bytes().first() {
            Some(c @ b'0'..=b'9') => Key::Named(format!("NUMPAD{}", char::from(*c))),
            Some(c) if *c > b'9' => Key::Unknown,
            _ => Key::Never,
        };
    }
    if after("OEM").is_some_and(|rest| (1..=8).contains(&strtol(rest))) {
        return Key::Never;
    }
    if bytes.first() == Some(&b'F') {
        let n = strtol(&name[1..]);
        if (1..=19).contains(&n) {
            return Key::Named(format!("F{n}"));
        }
    }
    Key::Unknown
}

/// The engine's mask of a mouse button's name, 0 for any other name and for the buttons past the
/// fifth, which have no bit (`MaskForButtonName`).
fn button_mask(name: &str) -> u32 {
    match mouse_input::bit(name) {
        Some(2) => 0x04,
        Some(4) => 0x02,
        Some(bit) => u32::from(bit),
        None => 0,
    }
}

/// Whether a chord is a gamepad's (`IsPadKey`): the first "PAD" in it starts the text or follows a
/// '-', so "NUMPAD1" is none.
fn pad_key(key: &str) -> bool {
    key.find("PAD")
        .is_some_and(|at| at == 0 || key.as_bytes()[at - 1] == b'-')
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    g.set(
        "IsKeyDown",
        lua.create_function(|lua, (name, exclude): (Value, Value)| {
            let name = string_arg(
                lua,
                name,
                "Usage: IsKeyDown(keyOrMouseName [, excludeCurrentBindingState])",
            )?;
            let exclude = !matches!(exclude, Value::Nil | Value::Boolean(false));
            let held = match parse(&name) {
                Key::Side(bit) if exclude => modifier_keys::down(lua) & bit != 0,
                Key::Side(bit) => modifier_keys::held(lua) & bit != 0,
                Key::Never => false,
                Key::Named(key) => ask(lua, &KeyHeldQuery(key)).unwrap_or(false),
                Key::Unknown if pad_button(&name) => false,
                Key::Unknown => match button_mask(&name) {
                    0 => return Ok(MultiValue::new()),
                    mask => held_mouse::held(lua) & mask != 0,
                },
            };
            Ok(MultiValue::from_vec(vec![Value::Boolean(held)]))
        })?,
    )?;
    g.set(
        "IsBindingForGamePad",
        lua.create_function(|lua, key: Value| {
            Ok(pad_key(&string_arg(
                lua,
                key,
                "Usage: IsBindingForGamePad(\"KEY\")",
            )?))
        })?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> Key {
        Key::Named(name.to_string())
    }

    /// The names the key table takes, one of each kind, and those it does not.
    #[test]
    fn a_key_goes_by_its_binding_name() {
        assert_eq!(parse("A"), named("A"));
        assert_eq!(
            parse("a"),
            named("a"),
            "its own character, which no key holds"
        );
        assert_eq!(parse(" "), Key::Unknown);
        assert_eq!(parse("rctrl"), Key::Side(8));
        assert_eq!(parse("SHIFT"), Key::Unknown, "no bare modifier");
        assert_eq!(parse("PageUp"), named("PAGEUP"));
        assert_eq!(parse("numpad7"), named("NUMPAD7"));
        assert_eq!(parse("NUMPADX"), Key::Unknown);
        assert_eq!(parse("NUMPAD"), Key::Never);
        assert_eq!(parse("F12"), named("F12"));
        assert_eq!(parse("f12"), Key::Unknown, "the F alone keeps its case");
        assert_eq!(parse("F20"), Key::Unknown);
        assert_eq!(parse("oem8"), Key::Never);
        assert_eq!(parse("OEM9"), Key::Unknown);
        assert_eq!(parse("LeftButton"), Key::Unknown);
    }

    #[test]
    fn a_mouse_button_takes_the_engines_bit() {
        let names = [
            "leftbutton",
            "Button2",
            "MiddleButton",
            "Button4",
            "Button5",
            "Button6",
            "A",
        ];
        assert_eq!(names.map(button_mask), [1, 4, 2, 8, 16, 0, 0]);
    }

    #[test]
    fn a_gamepad_chord_is_told_from_the_number_pad() {
        assert!(pad_button("padlshoulder") && pad_button("PAD1"));
        assert!(!pad_button("PAD7") && !pad_button("NUMPAD1") && !pad_button("PA"));
        assert!(pad_key("PAD1") && pad_key("SHIFT-PAD1"));
        assert!(!pad_key("NUMPAD1") && !pad_key("CTRL-A"));
    }
}
