//! The WoW string globals ClassicAPI adds beside the Lua 5.1 ones ([`super::lua51`]): `strjoin`,
//! `strconcat`, `strreplace`, `strlenutf8` and `strcmputf8i`, and the short globals that name the
//! `string` table's own functions (`strmatch`, `gmatch`, `strrev`, `strjoin`, `strconcat`), one
//! function under two names.
//!
//! Follows ClassicAPI's `baselib/StringLib.cpp` and `text/Utf8.cpp`.

use mlua::benilla_lua::value::{StrRef, V};
use mlua::benilla_lua::vm::{LuaError, Vm};
use mlua::benilla_lua::Value;
use mlua::{Lua, Table};

/// `lua_tostring`: a string, or a number as its text; nothing for any other value.
fn text(vm: &mut Vm, nargs: usize, i: usize) -> Option<StrRef> {
    let value = vm.arg(nargs, i);
    vm.tostr(value)
}

/// `lua_isstring`: a string or a number.
fn is_text(vm: &Vm, nargs: usize, i: usize) -> bool {
    matches!(vm.arg(nargs, i).unpack(), V::Str(_) | V::Num(_))
}

/// A C string's bytes: up to its first NUL.
fn c_string(bytes: &[u8]) -> &[u8] {
    bytes.split(|&b| b == 0).next().unwrap_or_default()
}

/// `strjoin(delimiter, ...)`: the pieces with the delimiter between each, a piece that is no
/// string or number an empty one; the whole length of each, NULs included.
fn strjoin(vm: &mut Vm, nargs: usize) -> Result<usize, LuaError> {
    let Some(delimiter) = text(vm, nargs, 0) else {
        return Err(vm.rt_error("Usage: strjoin(delimiter, ...)"));
    };
    let delimiter = vm.heap.str(delimiter).to_vec();
    let mut out = Vec::new();
    for i in 1..nargs {
        if i > 1 {
            out.extend_from_slice(&delimiter);
        }
        if let Some(piece) = text(vm, nargs, i) {
            out.extend_from_slice(vm.heap.str(piece));
        }
        vm.check_len(&out)?;
    }
    Ok(vm.ret_str(&out))
}

/// `strconcat(...)`: `lua_concat` over every argument, as `..` joins them; `""` for none, and a
/// single argument as it is.
fn strconcat(vm: &mut Vm, nargs: usize) -> Result<usize, LuaError> {
    vm.concat_top(nargs)?;
    Ok(1)
}

/// `strreplace(str, find, replace)`: every occurrence of the plain text `find`, left to right and
/// never overlapping, replaced; the result and the count. An empty `find` changes nothing.
fn strreplace(vm: &mut Vm, nargs: usize) -> Result<usize, LuaError> {
    let (Some(s), Some(find), Some(replace)) =
        (text(vm, nargs, 0), text(vm, nargs, 1), text(vm, nargs, 2))
    else {
        return Err(vm.rt_error("Usage: strreplace(str, find, replace)"));
    };
    let (s, find, replace) = (
        vm.heap.str(s).to_vec(),
        vm.heap.str(find).to_vec(),
        vm.heap.str(replace).to_vec(),
    );
    if find.is_empty() {
        vm.ret_str(&s);
        vm.push(Value::Num(0.0));
        return Ok(2);
    }
    let (mut out, mut count, mut i) = (Vec::with_capacity(s.len()), 0u32, 0);
    while i < s.len() {
        if s[i..].starts_with(&find) {
            out.extend_from_slice(&replace);
            i += find.len();
            count += 1;
        } else {
            out.push(s[i]);
            i += 1;
        }
        vm.check_len(&out)?;
    }
    vm.ret_str(&out);
    vm.push(Value::Num(f64::from(count)));
    Ok(2)
}

/// `strlenutf8(string)`: Storm's `SStrLenUTF8`, every byte of the C string that is no
/// continuation byte (`10xxxxxx`) a character.
fn strlenutf8(vm: &mut Vm, nargs: usize) -> Result<usize, LuaError> {
    if !is_text(vm, nargs, 0) {
        return Err(vm.rt_error("Usage: strlenutf8(string)"));
    }
    let s = text(vm, nargs, 0).expect("a string or number");
    let length = c_string(vm.heap.str(s))
        .iter()
        .filter(|&&b| b & 0xc0 != 0x80)
        .count();
    vm.push(Value::Num(length as f64));
    Ok(1)
}

/// `strcmputf8i(string1, string2)`: Storm's `SStrCmpUTF8I` over the two C strings, the first
/// difference of the folded code points (only its sign carries meaning).
fn strcmputf8i(vm: &mut Vm, nargs: usize) -> Result<usize, LuaError> {
    if !is_text(vm, nargs, 0) || !is_text(vm, nargs, 1) {
        return Err(vm.rt_error("Usage: strcmputf8i(string1, string2)"));
    }
    let a = text(vm, nargs, 0).expect("a string or number");
    let b = text(vm, nargs, 1).expect("a string or number");
    let result = compare_utf8_i(c_string(vm.heap.str(a)), c_string(vm.heap.str(b)));
    vm.push(Value::Num(f64::from(result)));
    Ok(1)
}

/// The sequence length Storm reads off a lead byte (0 for the terminator): a continuation or
/// invalid lead byte is a sequence of one.
fn sequence_length(lead: u8) -> usize {
    match lead {
        0 => 0,
        0x01..=0xbf => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        0xf8..=0xfb => 5,
        0xfc..=0xff => 6,
    }
}

/// The lead-byte marker bits the shift-and-add decode accumulates, by sequence length.
const OFFSETS: [u32; 7] = [
    0,
    0,
    0x0000_3080,
    0x000e_2080,
    0x03c8_2080,
    0xfa08_2080,
    0x8208_2080,
];

/// `SStrCmpGetNextTextUpper`: the code point at `*at` of the C string `s`, folded to upper case,
/// and `*at` moved past it. A sequence the terminator cuts short folds to 0 and leaves `*at` on
/// the terminator; a code point above U+FFFF is U+FFFD. The fold: ASCII and Latin-1 letters
/// (`÷` with them, as Storm's range takes it), `œ`, and Cyrillic with `А`..`Е` one below their
/// code and `Ё`/`ё` on `Е`'s own, so `Ё` sorts between `Е` and `Ж`.
fn next_upper(s: &[u8], at: &mut usize) -> u32 {
    let byte = |i: usize| s.get(i).copied().unwrap_or(0);
    let length = sequence_length(byte(*at));
    let mut code: u32 = 0;
    for step in 0..length {
        code = code.wrapping_add(u32::from(byte(*at)));
        *at += 1;
        if step + 1 < length {
            if byte(*at) == 0 {
                return 0;
            }
            code = code.wrapping_shl(6);
        }
    }
    code = code.wrapping_sub(OFFSETS[length]);
    if code > 0xffff {
        code = 0xfffd;
    }
    match length {
        1 if (u32::from(b'a')..=u32::from(b'z')).contains(&code) => code - 32,
        2 => match code {
            0xe0..=0xfe => code - 32,
            0x153 => 0x152,
            0x401 | 0x451 => 0x415,
            0x410..=0x415 => code - 1,
            0x430..=0x44f => code - u32::from(code <= 0x435) - 32,
            _ => code,
        },
        _ => code,
    }
}

/// `SStrCmpUTF8I` over two C strings, every code point: while either has one left, the first
/// pair whose folds differ answers their difference, as a 32-bit wrap.
fn compare_utf8_i(a: &[u8], b: &[u8]) -> i32 {
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        let upper_a = next_upper(a, &mut i);
        let upper_b = next_upper(b, &mut j);
        if upper_a != upper_b {
            return upper_a.wrapping_sub(upper_b) as i32;
        }
    }
    0
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    let string: Table = globals.get("string")?;
    string.raw_set("join", lua.create_native("strjoin", strjoin)?)?;
    string.raw_set("concat", lua.create_native("strconcat", strconcat)?)?;
    // 4.3.4's `compat.lua` binds each short global and its `string` twin to one function.
    for (global, field) in [
        ("strjoin", "join"),
        ("strconcat", "concat"),
        ("strmatch", "match"),
        ("gmatch", "gmatch"),
        ("strrev", "reverse"),
    ] {
        globals.set(global, string.raw_get::<mlua::Value>(field)?)?;
    }
    globals.set("strreplace", lua.create_native("strreplace", strreplace)?)?;
    globals.set("strlenutf8", lua.create_native("strlenutf8", strlenutf8)?)?;
    globals.set(
        "strcmputf8i",
        lua.create_native("strcmputf8i", strcmputf8i)?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::compare_utf8_i;

    #[test]
    fn the_utf8_compare_folds_as_storm_does() {
        assert_eq!(compare_utf8_i(b"abc", b"ABC"), 0);
        assert!(compare_utf8_i(b"abc", b"abd") < 0);
        assert!(compare_utf8_i(b"b", b"A") > 0);
        // Latin-1 and Cyrillic folds; `Ё` sorts between `Е` and `Ж`.
        assert_eq!(compare_utf8_i("äöü".as_bytes(), "ÄÖÜ".as_bytes()), 0);
        assert_eq!(compare_utf8_i("ёжа".as_bytes(), "ЁЖА".as_bytes()), 0);
        assert!(compare_utf8_i("е".as_bytes(), "ё".as_bytes()) < 0);
        assert!(compare_utf8_i("ё".as_bytes(), "Ж".as_bytes()) < 0);
        assert_eq!(compare_utf8_i("œ".as_bytes(), "Œ".as_bytes()), 0);
        // `÷` lands on `×`, as Storm's range takes it.
        assert_eq!(compare_utf8_i("÷".as_bytes(), "×".as_bytes()), 0);
        // A prefix sorts first: the terminator reads 0.
        assert!(compare_utf8_i(b"ab", b"abc") < 0);
        // A sequence cut short by the terminator folds to 0, as the terminator does.
        assert_eq!(compare_utf8_i(b"a\xc3", b"a"), 0);
        // Past U+FFFF every code point is U+FFFD.
        assert_eq!(compare_utf8_i("😀".as_bytes(), "😁".as_bytes()), 0);
        assert_eq!(compare_utf8_i(b"", b""), 0);
    }
}
