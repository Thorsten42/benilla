//! ClassicAPI's `C_CVar.GetCVarBitfield(name, index)` and `SetCVarBitfield(name, index, value)`
//! (`cvar/Bitfield.cpp`): one bit of a CVar's value, so one CVar holds many switches, in 3.80.2's
//! bit-array text. Its first character is the version, 2; each later one holds six bits over
//! `0x40`, so an empty array is "\2".
//!
//! A name no CVar has, a non-string name, a non-number index or one out of range gets nil from the
//! getter and false from the setter, as does a read-only CVar from the setter. The CVar is read
//! from the registry, never through a script's `GetCVar`, and written through the stock `SetCVar`
//! as it stood at install, so the write runs the CVar's callback as the DLL's `Factory::SetString`
//! does.
//!
//! Follows ClassicAPI's `cvar/Bitfield.cpp`.

use benilla_ui::script::{cvar_read_only, cvar_text};
use mlua::{Function, Lua, Table, Value};

const VERSION: u8 = 2;
const BITS_PER_CHAR: usize = 6;
const BASE: u8 = 0x40;
/// The longest value the writer takes; a bit whose character would reach it is refused.
const MAX_LENGTH: usize = 0xFF;
const MAX_INDEX: usize = BITS_PER_CHAR * (MAX_LENGTH - 1);

/// Where 0-based `bit` stands: its character and its mask there.
fn place(bit: usize) -> (usize, u8) {
    (bit / BITS_PER_CHAR + 1, 1 << (bit % BITS_PER_CHAR))
}

/// Bit `index` (from 1) of a CVar's text; false for an empty one and past its end.
pub fn bit(text: &str, index: usize) -> bool {
    let Some(bit) = index.checked_sub(1) else {
        return false;
    };
    let (at, mask) = place(bit);
    text.as_bytes().get(at).is_some_and(|c| c & mask != 0)
}

/// `text` with 0-based `bit` set or cleared; `None` where the array would grow too long, and
/// `Some(None)` where nothing is written: a cleared bit past the end.
fn with_bit(text: &str, bit: usize, set: bool) -> Option<Option<String>> {
    let (at, mask) = place(bit);
    if text.len() > MAX_LENGTH || at >= MAX_LENGTH {
        return None;
    }
    let mut chars = text.as_bytes().to_vec();
    if set {
        chars.resize(chars.len().max(at + 1), BASE);
        chars[at] |= mask;
    } else {
        if chars.len() <= at {
            return Some(None);
        }
        chars[at] &= !mask;
        while chars.len() > 1 && chars.last() == Some(&BASE) {
            chars.pop();
        }
    }
    chars[0] = VERSION;
    Some(Some(String::from_utf8_lossy(&chars).into_owned()))
}

/// The name and the 0-based bit for a call, or `None` for arguments the calls refuse.
fn args(lua: &Lua, name: &Value, index: &Value) -> mlua::Result<Option<(String, usize)>> {
    let name = match name {
        Value::String(_) | Value::Integer(_) | Value::Number(_) => {
            match lua.coerce_string(name.clone())? {
                Some(s) => s.to_string_lossy(),
                None => return Ok(None),
            }
        }
        _ => return Ok(None),
    };
    let Some(index) = lua.coerce_number(index.clone())? else {
        return Ok(None);
    };
    if !(1.0..=MAX_INDEX as f64).contains(&index) || index.fract() != 0.0 {
        return Ok(None);
    }
    Ok(Some((name, index as usize - 1)))
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let api: Table = lua.globals().get("C_CVar")?;
    let set_cvar: Function = lua.globals().get("SetCVar")?;
    api.set(
        "GetCVarBitfield",
        lua.create_function(|lua, (name, index): (Value, Value)| {
            let Some((name, at)) = args(lua, &name, &index)? else {
                return Ok(None);
            };
            Ok(cvar_text(lua, &name).map(|text| bit(&text, at + 1)))
        })?,
    )?;
    api.set(
        "SetCVarBitfield",
        lua.create_function(move |lua, (name, index, set): (Value, Value, Value)| {
            let Some((name, at)) = args(lua, &name, &index)? else {
                return Ok(false);
            };
            if cvar_read_only(lua, &name) != Some(false) {
                return Ok(false);
            }
            let Some(before) = cvar_text(lua, &name) else {
                return Ok(false);
            };
            let set = set.as_boolean().unwrap_or(!set.is_nil());
            let Some(after) = with_bit(&before, at, set) else {
                return Ok(false);
            };
            if let Some(after) = after {
                set_cvar.call::<()>((name, after))?;
            }
            Ok(true)
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{bit, with_bit};

    /// The text 3.80.2 stores: the version, then six bits a character over `0x40`, grown to the bit
    /// that is set and cut behind the last one left.
    #[test]
    fn the_array_grows_to_its_last_bit_and_shrinks_behind_it() {
        let set = |text: &str, at| with_bit(text, at, true).unwrap().unwrap();
        let clear = |text: &str, at| with_bit(text, at, false).unwrap();
        assert_eq!(set("\u{2}", 0), "\u{2}A");
        assert_eq!(set("\u{2}A", 1), "\u{2}C");
        assert_eq!(set("", 7), "\u{2}@B");
        assert!(bit("\u{2}@B", 8) && !bit("\u{2}@B", 7) && !bit("\u{2}@B", 13));
        assert!(!bit("", 1) && !bit("\u{2}", 1) && !bit("\u{2}A", 0));
        assert_eq!(clear("\u{2}@B", 7), Some("\u{2}".into()));
        assert_eq!(clear("\u{2}AB", 7), Some("\u{2}A".into()));
        assert_eq!(clear("\u{2}A", 40), None, "past the end nothing is written");
        assert_eq!(
            with_bit("\u{2}", 1524, true),
            None,
            "past the last character"
        );
        assert_eq!(set("\u{2}", 1523).len(), 255);
    }
}
