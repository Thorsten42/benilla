//! `C_EncodingUtil` as ClassicAPI builds it on the 3.80.2 client's rules: Base64 in both
//! alphabets, raw deflate / zlib / gzip streams, JSON as rapidjson reads and writes it, and CBOR.
//!
//! Arguments: a source is a string or a number read as its string; an enum argument is nil (the
//! default) or a number from 0 to its last value; anything else raises the function's usage as a
//! bad argument. A body's own failure raises `<function>(): <message>` with the taint line.
//!
//! Hex: two lowercase digits a byte; a decode reads its source to the first NUL, refuses an odd
//! length, and stops at a character that is no hex digit, the rest of the output left zero.
//!
//! Follows ClassicAPI's `encoding/Args.h`, `encoding/Base64.cpp`, `encoding/Hex.cpp`,
//! `encoding/Compress.cpp`, `encoding/JSON.cpp`, `encoding/CBOR.cpp`.

use miniz_oxide::inflate::stream::{inflate, InflateState};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};
use mlua::{Lua, MultiValue, Table, Value, Variadic};

/// `Constants.EncodingLimits.EncodingDecompressSizeLimit` (100 MiB).
const DECOMPRESS_LIMIT: usize = 0x640_0000;
/// `Constants.EncodingLimits.EncodingStackSizeLimit`.
const STACK_LIMIT: usize = 100;

fn arg_error(n: usize, function: &str, message: &str) -> mlua::Error {
    mlua::Error::runtime(format!("bad argument #{n} to `{function}' ({message})"))
}

/// `Args::Raise`: a body's failure, prefixed with its function, with the taint line.
fn raise(lua: &Lua, function: &str, message: &str) -> mlua::Error {
    let errors = benilla_ui::script::pfui_host::client_errors::pending_error;
    errors(lua, None, Some(function), message)
}

fn type_name(value: Option<&Value>) -> &'static str {
    match value {
        None => "no value",
        Some(Value::Nil) => "nil",
        Some(Value::Boolean(_)) => "boolean",
        Some(Value::Integer(_) | Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Table(_)) => "table",
        Some(Value::Function(_)) => "function",
        Some(Value::Thread(_)) => "thread",
        _ => "userdata",
    }
}

/// `Args::Source`: a string, or a number read as its string, binary-safe.
fn source(lua: &Lua, args: &[Value], function: &str, usage: &str) -> mlua::Result<Vec<u8>> {
    match args.first() {
        Some(v @ (Value::String(_) | Value::Integer(_) | Value::Number(_))) => lua
            .coerce_string(v.clone())?
            .map(|s| s.as_bytes().to_vec())
            .ok_or_else(|| arg_error(1, function, usage)),
        _ => Err(arg_error(1, function, usage)),
    }
}

/// `luaL_checklstring`'s read of argument 1: a string, or a number read as its string.
fn check_string(lua: &Lua, args: &[Value], function: &str) -> mlua::Result<Vec<u8>> {
    match args.first() {
        Some(v @ (Value::String(_) | Value::Integer(_) | Value::Number(_))) => {
            if let Some(s) = lua.coerce_string(v.clone())? {
                return Ok(s.as_bytes().to_vec());
            }
            Err(arg_error(1, function, "string expected, got number"))
        }
        other => Err(arg_error(
            1,
            function,
            &format!("string expected, got {}", type_name(other)),
        )),
    }
}

/// `Args::Enum`: nil or missing keeps `default`; otherwise a number (a numeric string too)
/// truncated to an int from 0 to `max`.
fn enum_arg(
    lua: &Lua,
    args: &[Value],
    n: usize,
    max: i32,
    default: i32,
    function: &str,
    usage: &str,
) -> mlua::Result<i32> {
    let value = args.get(n - 1).cloned().unwrap_or(Value::Nil);
    if value.is_nil() {
        return Ok(default);
    }
    let number = match value {
        Value::Integer(i) => Some(i as f64),
        Value::Number(f) => Some(f),
        Value::String(_) => lua.coerce_number(value)?,
        _ => None,
    };
    let Some(number) = number else {
        return Err(arg_error(n, function, usage));
    };
    if !(number > -2_147_483_649.0 && number < 2_147_483_648.0) {
        // `lua_error`'s `%f` is the number as Lua prints it.
        let text = lua
            .coerce_string(Value::Number(number))?
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        return Err(mlua::Error::runtime(format!(
            "integer overflow attempting to store {text}"
        )));
    }
    let value = number as i32;
    if value as u32 > max as u32 {
        return Err(arg_error(n, function, usage));
    }
    Ok(value)
}

// --- Base64 ----------------------------------------------------------------------------------

const STANDARD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URL_SAFE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Padded with `=` in both alphabets.
fn encode_base64(src: &[u8], alphabet: &[u8; 64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len().div_ceil(3) * 4);
    let (chunks, rest) = src.as_chunks::<3>();
    for c in chunks {
        let v = u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]);
        out.extend([18, 12, 6, 0].map(|s| alphabet[(v >> s) as usize & 0x3f]));
    }
    if !rest.is_empty() {
        let v = u32::from(rest[0]) << 16 | rest.get(1).map_or(0, |b| u32::from(*b) << 8);
        out.push(alphabet[(v >> 18) as usize & 0x3f]);
        out.push(alphabet[(v >> 12) as usize & 0x3f]);
        out.push(if rest.len() > 1 {
            alphabet[(v >> 6) as usize & 0x3f]
        } else {
            b'='
        });
        out.push(b'=');
    }
    out
}

fn sextet(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    }
}

/// Never fails: both alphabets read, other characters skipped, the first `=` ends the source
/// (writing what its group holds), a group left without `=` is dropped, and a source starting
/// with NUL or a line feed is empty.
fn decode_base64(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    if matches!(src.first(), None | Some(0 | b'\n')) {
        return out;
    }
    let mut group = [0u8; 4];
    let mut pending = 0;
    for &c in src {
        if c == b'=' {
            if pending >= 2 {
                out.push(group[0] << 2 | (group[1] >> 4) & 3);
            }
            if pending == 3 {
                out.push(group[1] << 4 | (group[2] >> 2) & 0xf);
            }
            return out;
        }
        let Some(v) = sextet(c) else { continue };
        group[pending] = v;
        pending += 1;
        if pending == 4 {
            out.push(group[0] << 2 | (group[1] >> 4) & 3);
            out.push(group[1] << 4 | (group[2] >> 2) & 0xf);
            out.push(group[2] << 6 | group[3] & 0x3f);
            pending = 0;
        }
    }
    out
}

// --- Compression -----------------------------------------------------------------------------

const DEFLATE: i32 = 0;
const ZLIB: i32 = 1;
const GZIP: i32 = 2;

/// zlib's CRC-32, for the gzip frame.
fn crc32(bytes: &[u8], crc: u32) -> u32 {
    let mut crc = !crc;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A full stream of `src`: zlib level -1, 1 or 9 for the three `Enum.CompressionLevel`s; a gzip
/// header has every field zero but XFL (zlib's: 2 at level 9, 4 at level 1) and the OS byte 0xFF.
/// Deviation: the deflate bytes are miniz_oxide's, not the engine's zlib 1.2.2's; any inflater
/// reads either.
fn deflate(src: &[u8], method: i32, level: i32) -> Vec<u8> {
    let zlib_level = match level {
        1 => 1u8,
        2 => 9,
        _ => 6,
    };
    match method {
        ZLIB => miniz_oxide::deflate::compress_to_vec_zlib(src, zlib_level),
        GZIP => {
            let xfl = match zlib_level {
                9 => 2,
                1 => 4,
                _ => 0,
            };
            let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, xfl, 0xff];
            out.extend(miniz_oxide::deflate::compress_to_vec(src, zlib_level));
            out.extend(crc32(src, 0).to_le_bytes());
            out.extend((src.len() as u32).to_le_bytes());
            out
        }
        _ => miniz_oxide::deflate::compress_to_vec(src, zlib_level),
    }
}

/// Why a decompression stopped.
enum Inflate {
    Corrupt,
    TooLarge,
}

/// A raw or zlib stream from the start of `src`, and the bytes it took; bytes after its end are
/// left. Input that runs out first, or a zlib check that fails, is corrupt.
fn inflate_stream(src: &[u8], format: DataFormat) -> Result<(Vec<u8>, usize), Inflate> {
    let mut state = InflateState::new_boxed(format);
    let mut out = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut pos = 0;
    loop {
        let r = inflate(&mut state, &src[pos..], &mut buf, MZFlush::None);
        pos += r.bytes_consumed;
        out.extend_from_slice(&buf[..r.bytes_written]);
        if out.len() > DECOMPRESS_LIMIT {
            return Err(Inflate::TooLarge);
        }
        match r.status {
            Ok(MZStatus::StreamEnd) => return Ok((out, pos)),
            Ok(_) | Err(MZError::Buf) if r.bytes_consumed > 0 || r.bytes_written > 0 => {}
            _ => return Err(Inflate::Corrupt),
        }
    }
}

/// A gzip member as zlib's `inflate` reads one (`windowBits` 31): the header's magic, method and
/// flags, its extra field, name, comment and header CRC, then the stream and its CRC and length.
fn inflate_gzip(src: &[u8]) -> Result<Vec<u8>, Inflate> {
    let take = |at: &mut usize, n: usize| -> Result<&[u8], Inflate> {
        let bytes = src.get(*at..*at + n).ok_or(Inflate::Corrupt)?;
        *at += n;
        Ok(bytes)
    };
    let mut at = 0;
    let head = take(&mut at, 10)?;
    let flags = head[3];
    if head[..3] != [0x1f, 0x8b, 8] || flags & 0xe0 != 0 {
        return Err(Inflate::Corrupt);
    }
    if flags & 4 != 0 {
        let len = take(&mut at, 2)?;
        let len = usize::from(u16::from_le_bytes([len[0], len[1]]));
        take(&mut at, len)?;
    }
    for bit in [8, 16] {
        if flags & bit != 0 {
            let end = src[at..]
                .iter()
                .position(|b| *b == 0)
                .ok_or(Inflate::Corrupt)?;
            at += end + 1;
        }
    }
    if flags & 2 != 0 {
        let crc = crc32(&src[..at], 0) & 0xffff;
        let stored = take(&mut at, 2)?;
        if u32::from(u16::from_le_bytes([stored[0], stored[1]])) != crc {
            return Err(Inflate::Corrupt);
        }
    }
    let (out, used) = inflate_stream(&src[at..], DataFormat::Raw)?;
    at += used;
    let trailer = take(&mut at, 8)?;
    let crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    let len = u32::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7]]);
    if crc != crc32(&out, 0) || len != out.len() as u32 {
        return Err(Inflate::Corrupt);
    }
    Ok(out)
}

// --- JSON: writing ---------------------------------------------------------------------------

/// The three counts 3.80.2's table test takes: pairs, keys that are whole numbers from 1 to
/// 2^31 - 1, and the largest of those.
fn count_keys(table: &Table) -> mlua::Result<(usize, usize, usize)> {
    let (mut pairs, mut integers, mut largest) = (0, 0, 0);
    for pair in table.clone().pairs::<Value, Value>() {
        let (key, _) = pair?;
        pairs += 1;
        let k = match key {
            Value::Integer(i) => i as f64,
            Value::Number(n) => n,
            _ => continue,
        };
        if (1.0..=2_147_483_647.0).contains(&k) && k.floor() == k {
            integers += 1;
            largest = largest.max(k as usize);
        }
    }
    Ok((pairs, integers, largest))
}

fn number_of(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        _ => None,
    }
}

/// A whole number written as an integer: between -2^63 and 2^63, not zero or subnormal.
fn as_integer(d: f64) -> Option<i64> {
    (d.is_normal()
        && d.floor() == d
        && d > -9_223_372_036_854_775_808.0
        && d < 9_223_372_036_854_775_808.0)
        .then_some(d as i64)
}

/// rapidjson's `Writer::Double` layout (`dtoa`'s `Prettify`, at 324 decimal places) of a finite,
/// nonzero `d`.
/// Deviation: the digits are the shortest that read back, where rapidjson's Grisu2 now and then
/// writes one more; both read back to the same number.
fn json_double(d: f64, out: &mut Vec<u8>) {
    let text = format!("{:e}", d.abs());
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).collect();
    let length = digits.len() as i32;
    let kk = exponent.parse::<i32>().unwrap_or(0) + 1;
    let k = kk - length;
    if d < 0.0 {
        out.push(b'-');
    }
    if (0..).contains(&k) && kk <= 21 {
        out.extend(&digits);
        out.extend(std::iter::repeat_n(b'0', k as usize));
        out.extend(b".0");
    } else if 0 < kk && kk <= 21 {
        out.extend(&digits[..kk as usize]);
        out.push(b'.');
        out.extend(&digits[kk as usize..]);
    } else if -6 < kk && kk <= 0 {
        out.extend(b"0.");
        out.extend(std::iter::repeat_n(b'0', (-kk) as usize));
        out.extend(&digits);
    } else {
        out.push(digits[0]);
        if length > 1 {
            out.push(b'.');
            out.extend(&digits[1..]);
        }
        out.push(b'e');
        out.extend((kk - 1).to_string().bytes());
    }
}

/// rapidjson's `Writer::String`: `"`, `\` and the control characters escaped (`\b \t \n \f \r`,
/// the rest `\u00XX` in upper case); every other byte as it is.
fn json_string(bytes: &[u8], out: &mut Vec<u8>) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.push(b'"');
    for &c in bytes {
        match c {
            b'"' => out.extend(b"\\\""),
            b'\\' => out.extend(b"\\\\"),
            0x08 => out.extend(b"\\b"),
            0x09 => out.extend(b"\\t"),
            0x0a => out.extend(b"\\n"),
            0x0c => out.extend(b"\\f"),
            0x0d => out.extend(b"\\r"),
            0..0x20 => out.extend([
                b'\\',
                b'u',
                b'0',
                b'0',
                HEX[usize::from(c >> 4)],
                HEX[usize::from(c & 15)],
            ]),
            _ => out.push(c),
        }
    }
    out.push(b'"');
}

/// The writers' shared walk state: the tables on the path, sorted, and the options' switch.
struct Walk {
    ignore_errors: bool,
    path: Vec<usize>,
}

impl Walk {
    /// Enter `table`, or the cycle or depth error.
    fn enter(&mut self, table: &Table) -> Result<usize, &'static str> {
        let id = table.to_pointer() as usize;
        let at = self.path.partition_point(|p| *p < id);
        if self.path.get(at) == Some(&id) {
            return Err("attempted to serialize a recursive table structure");
        }
        if self.path.len() >= STACK_LIMIT {
            return Err(
                "attempted to serialize a table structure that is too deep (cannot exceed 100 levels)",
            );
        }
        self.path.insert(at, id);
        Ok(id)
    }

    fn leave(&mut self, id: usize) {
        let at = self.path.partition_point(|p| *p < id);
        self.path.remove(at);
    }
}

/// A value that cannot be written: the error, or what the options write instead.
fn unserializable(
    walk: &Walk,
    out: &mut Vec<u8>,
    stand_in: &[u8],
    message: String,
) -> Result<(), String> {
    if walk.ignore_errors {
        out.extend(stand_in);
        Ok(())
    } else {
        Err(message)
    }
}

fn json_value(
    value: &Value,
    walk: &mut Walk,
    out: &mut Vec<u8>,
) -> mlua::Result<Result<(), String>> {
    Ok(match value {
        Value::Nil => {
            out.extend(b"null");
            Ok(())
        }
        Value::Boolean(b) => {
            out.extend(if *b { &b"true"[..] } else { b"false" });
            Ok(())
        }
        Value::Integer(_) | Value::Number(_) => {
            let d = number_of(value).unwrap_or(0.0);
            if d == 0.0 || d.is_subnormal() {
                out.push(b'0');
                Ok(())
            } else if d.is_infinite() {
                unserializable(
                    walk,
                    out,
                    b"null",
                    "attempted to serialize an infinite numeric value".into(),
                )
            } else if d.is_nan() {
                unserializable(
                    walk,
                    out,
                    b"null",
                    "attempted to serialize an invalid numeric value".into(),
                )
            } else {
                match as_integer(d) {
                    Some(i) => out.extend(i.to_string().bytes()),
                    None => json_double(d, out),
                }
                Ok(())
            }
        }
        Value::String(s) => {
            json_string(&s.as_bytes(), out);
            Ok(())
        }
        Value::Table(table) => {
            let id = match walk.enter(table) {
                Ok(id) => id,
                Err(message) => return Ok(unserializable(walk, out, b"null", message.into())),
            };
            let (pairs, integers, largest) = count_keys(table)?;
            let mut result = Ok(());
            if pairs == integers && integers == largest {
                out.push(b'[');
                for i in 1..=largest {
                    if i > 1 {
                        out.push(b',');
                    }
                    result = json_value(&table.raw_get::<Value>(i)?, walk, out)?;
                    if result.is_err() {
                        break;
                    }
                }
                out.push(b']');
            } else {
                out.push(b'{');
                let mut first = true;
                for pair in table.clone().pairs::<Value, Value>() {
                    let (key, item) = pair?;
                    let Value::String(key) = key else {
                        if !walk.ignore_errors {
                            result = Err("attempted to serialize a table that cannot be represented as a json array or object".into());
                            break;
                        }
                        continue;
                    };
                    if !first {
                        out.push(b',');
                    }
                    first = false;
                    json_string(&key.as_bytes(), out);
                    out.push(b':');
                    result = json_value(&item, walk, out)?;
                    if result.is_err() {
                        break;
                    }
                }
                out.push(b'}');
            }
            walk.leave(id);
            result
        }
        other => unserializable(
            walk,
            out,
            b"null",
            format!("attempted to serialize a {} value", type_name(Some(other))),
        ),
    })
}

// --- JSON: reading ---------------------------------------------------------------------------

/// rapidjson's reader events and failure, as its iterative parser emits them one step at a time.
#[derive(Clone, Debug, PartialEq)]
enum Event {
    Null,
    Bool(bool),
    Number(f64),
    String(Vec<u8>),
    Key(Vec<u8>),
    StartObject,
    EndObject,
    StartArray,
    EndArray,
}

#[derive(Clone, Copy, PartialEq)]
enum Expect {
    /// The root value.
    Root,
    /// After `[`: a value or `]`.
    ArrayFirst,
    /// After `,` in an array: a value.
    Element,
    /// After an element: `,` or `]`.
    ArrayNext,
    /// After `{`: a key or `}`.
    ObjectFirst,
    /// After `,` in an object: a key.
    Member,
    /// After a key: `:` and a value.
    Colon,
    /// After a member's value: `,` or `}`.
    ObjectNext,
    /// After the root value.
    Done,
}

/// rapidjson's `Reader::IterativeParseNext` over an in-situ copy of the source, which ends at its
/// first NUL, with the default flags.
struct Reader<'a> {
    src: &'a [u8],
    at: usize,
    expect: Expect,
    /// The open containers, `true` for an object.
    stack: Vec<bool>,
}

impl<'a> Reader<'a> {
    fn peek(&self) -> u8 {
        self.src.get(self.at).copied().unwrap_or(0)
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), b' ' | b'\n' | b'\r' | b'\t') {
            self.at += 1;
        }
    }

    /// After a value: the state its container expects next, or the root's end.
    fn after_value(&mut self) -> Option<()> {
        self.expect = match self.stack.last() {
            None => Expect::Done,
            Some(true) => Expect::ObjectNext,
            Some(false) => Expect::ArrayNext,
        };
        if self.expect == Expect::Done {
            // With no stop-when-done flag, text after the root value is an error.
            self.skip_whitespace();
            if self.peek() != 0 {
                return None;
            }
        }
        Some(())
    }

    /// The next event, or `None` for an error or the end.
    fn next(&mut self) -> Option<Event> {
        loop {
            self.skip_whitespace();
            let c = self.peek();
            if c == 0 {
                return None;
            }
            match self.expect {
                Expect::Done => return None,
                Expect::ArrayNext | Expect::ObjectNext => {
                    let close = if self.expect == Expect::ArrayNext {
                        b']'
                    } else {
                        b'}'
                    };
                    if c == b',' {
                        self.at += 1;
                        self.expect = if close == b']' {
                            Expect::Element
                        } else {
                            Expect::Member
                        };
                        continue;
                    }
                    if c != close {
                        return None;
                    }
                    self.at += 1;
                    let event = if close == b']' {
                        Event::EndArray
                    } else {
                        Event::EndObject
                    };
                    self.stack.pop();
                    self.after_value()?;
                    return Some(event);
                }
                Expect::ObjectFirst | Expect::Member => {
                    if c == b'}' && self.expect == Expect::ObjectFirst {
                        self.at += 1;
                        self.stack.pop();
                        self.after_value()?;
                        return Some(Event::EndObject);
                    }
                    if c != b'"' {
                        return None;
                    }
                    self.at += 1;
                    let key = self.string()?;
                    self.expect = Expect::Colon;
                    return Some(Event::Key(key));
                }
                Expect::Colon => {
                    if c != b':' {
                        return None;
                    }
                    self.at += 1;
                    self.skip_whitespace();
                    return self.value();
                }
                Expect::ArrayFirst if c == b']' => {
                    self.at += 1;
                    self.stack.pop();
                    self.after_value()?;
                    return Some(Event::EndArray);
                }
                Expect::Root | Expect::ArrayFirst | Expect::Element => return self.value(),
            }
        }
    }

    fn value(&mut self) -> Option<Event> {
        let event = match self.peek() {
            b'{' => {
                self.at += 1;
                self.stack.push(true);
                self.expect = Expect::ObjectFirst;
                return Some(Event::StartObject);
            }
            b'[' => {
                self.at += 1;
                self.stack.push(false);
                self.expect = Expect::ArrayFirst;
                return Some(Event::StartArray);
            }
            b'n' => self.literal(b"null", Event::Null)?,
            b't' => self.literal(b"true", Event::Bool(true))?,
            b'f' => self.literal(b"false", Event::Bool(false))?,
            b'"' => {
                self.at += 1;
                Event::String(self.string()?)
            }
            _ => Event::Number(self.number()?),
        };
        self.after_value()?;
        Some(event)
    }

    fn literal(&mut self, word: &[u8], event: Event) -> Option<Event> {
        if self.src.get(self.at..self.at + word.len()) != Some(word) {
            return None;
        }
        self.at += word.len();
        Some(event)
    }

    fn hex4(&mut self) -> Option<u32> {
        let mut v = 0;
        for _ in 0..4 {
            let d = char::from(self.peek()).to_digit(16)?;
            self.at += 1;
            v = v << 4 | d;
        }
        Some(v)
    }

    /// `ParseStringToStream`, after the opening quote: the escapes, a surrogate pair from two
    /// `\u` escapes (a lone one is an error), no unescaped control character, no UTF-8 check.
    fn string(&mut self) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        loop {
            let c = self.peek();
            match c {
                b'"' => {
                    self.at += 1;
                    return Some(out);
                }
                b'\\' => {
                    self.at += 1;
                    let e = self.peek();
                    self.at += 1;
                    let plain = match e {
                        b'"' => b'"',
                        b'\\' => b'\\',
                        b'/' => b'/',
                        b'b' => 0x08,
                        b'f' => 0x0c,
                        b'n' => b'\n',
                        b'r' => b'\r',
                        b't' => b'\t',
                        b'u' => {
                            let mut cp = self.hex4()?;
                            if (0xd800..=0xdfff).contains(&cp) {
                                if cp > 0xdbff || self.peek() != b'\\' {
                                    return None;
                                }
                                self.at += 1;
                                if self.peek() != b'u' {
                                    return None;
                                }
                                self.at += 1;
                                let low = self.hex4()?;
                                if !(0xdc00..=0xdfff).contains(&low) {
                                    return None;
                                }
                                cp = ((cp - 0xd800) << 10 | (low - 0xdc00)) + 0x10000;
                            }
                            let mut buf = [0u8; 4];
                            out.extend(char::from_u32(cp)?.encode_utf8(&mut buf).bytes());
                            continue;
                        }
                        _ => return None,
                    };
                    out.push(plain);
                }
                0..0x20 => return None,
                _ => {
                    out.push(c);
                    self.at += 1;
                }
            }
        }
    }

    /// `ParseNumber` with the default flags: the integer part in 32, then 64 bits, then a
    /// double; at most 17 significant fraction digits; the exponent applied by
    /// `StrtodNormalPrecision`; a result past the largest double is an error.
    fn number(&mut self) -> Option<f64> {
        let digit = |r: &Self| r.peek().is_ascii_digit();
        let minus = self.peek() == b'-';
        if minus {
            self.at += 1;
        }
        let (mut i, mut i64, mut use64, mut significand) = (0u32, 0u64, false, 0i32);
        if self.peek() == b'0' {
            self.at += 1;
        } else if matches!(self.peek(), b'1'..=b'9') {
            i = u32::from(self.peek() - b'0');
            self.at += 1;
            let (limit, last) = if minus {
                (214_748_364, b'8')
            } else {
                (429_496_729, b'5')
            };
            while digit(self) {
                if i >= limit && (i != limit || self.peek() > last) {
                    i64 = u64::from(i);
                    use64 = true;
                    break;
                }
                i = i * 10 + u32::from(self.peek() - b'0');
                self.at += 1;
                significand += 1;
            }
        } else {
            return None;
        }
        let mut d = 0.0;
        let mut use_double = false;
        if use64 {
            let (limit, last) = if minus {
                (0x0ccc_cccc_cccc_cccc_u64, b'8')
            } else {
                (0x1999_9999_9999_9999_u64, b'5')
            };
            while digit(self) {
                if i64 >= limit && (i64 != limit || self.peek() > last) {
                    d = i64 as f64;
                    use_double = true;
                    break;
                }
                i64 = i64 * 10 + u64::from(self.peek() - b'0');
                self.at += 1;
                significand += 1;
            }
        }
        if use_double {
            while digit(self) {
                d = d * 10.0 + f64::from(self.peek() - b'0');
                self.at += 1;
            }
        }
        let mut exp_frac = 0i32;
        if self.peek() == b'.' {
            self.at += 1;
            if !digit(self) {
                return None;
            }
            if !use_double {
                if !use64 {
                    i64 = u64::from(i);
                }
                while digit(self) {
                    if i64 > 0x1f_ffff_ffff_ffff {
                        break;
                    }
                    i64 = i64 * 10 + u64::from(self.peek() - b'0');
                    self.at += 1;
                    exp_frac -= 1;
                    if i64 != 0 {
                        significand += 1;
                    }
                }
                d = i64 as f64;
                use_double = true;
            }
            while digit(self) {
                if significand < 17 {
                    d = d * 10.0 + f64::from(self.peek() - b'0');
                    exp_frac -= 1;
                    if d > 0.0 {
                        significand += 1;
                    }
                }
                self.at += 1;
            }
        }
        let mut exp = 0i32;
        if matches!(self.peek(), b'e' | b'E') {
            self.at += 1;
            if !use_double {
                d = if use64 { i64 as f64 } else { f64::from(i) };
                use_double = true;
            }
            let exp_minus = match self.peek() {
                b'+' => {
                    self.at += 1;
                    false
                }
                b'-' => {
                    self.at += 1;
                    true
                }
                _ => false,
            };
            if !digit(self) {
                return None;
            }
            exp = i32::from(self.peek() - b'0');
            self.at += 1;
            if exp_minus {
                let max = (exp_frac + 2_147_483_639) / 10;
                while digit(self) {
                    exp = exp * 10 + i32::from(self.peek() - b'0');
                    self.at += 1;
                    if exp > max {
                        while digit(self) {
                            self.at += 1;
                        }
                    }
                }
                exp = -exp;
            } else {
                let max = 308 - exp_frac;
                while digit(self) {
                    exp = exp * 10 + i32::from(self.peek() - b'0');
                    self.at += 1;
                    if exp > max {
                        return None;
                    }
                }
            }
        }
        if use_double {
            let d = strtod_normal_precision(d, exp + exp_frac);
            if d > f64::MAX {
                return None;
            }
            return Some(if minus { -d } else { d });
        }
        Some(match (use64, minus) {
            (true, true) => (!i64).wrapping_add(1) as i64 as f64,
            (true, false) => i64 as f64,
            (false, true) => f64::from((!i).wrapping_add(1) as i32),
            (false, false) => f64::from(i),
        })
    }
}

/// rapidjson's `Pow10`: the correctly rounded double of 10^n, 0 to 308.
fn pow10(n: i32) -> f64 {
    format!("1e{n}").parse().unwrap_or(f64::INFINITY)
}

fn fast_path(significand: f64, exp: i32) -> f64 {
    if exp < -308 {
        0.0
    } else if exp >= 0 {
        significand * pow10(exp)
    } else {
        significand / pow10(-exp)
    }
}

fn strtod_normal_precision(d: f64, p: i32) -> f64 {
    if p < -308 {
        fast_path(fast_path(d, -308), p + 308)
    } else {
        fast_path(d, p)
    }
}

/// rapidjson's `LookaheadParser` example as 3.80.2 has it: one event of lookahead, and any failed
/// step, the end included, the error state.
struct Lookahead<'a> {
    reader: Reader<'a>,
    /// The current event; `None` is the error state.
    current: Option<Event>,
}

impl<'a> Lookahead<'a> {
    fn new(src: &'a [u8]) -> Self {
        let mut reader = Reader {
            src,
            at: 0,
            expect: Expect::Root,
            stack: Vec::new(),
        };
        let current = reader.next();
        Self { reader, current }
    }

    fn advance(&mut self) {
        self.current = self.reader.next();
    }

    /// `NextObjectKey`: the key, or none at the object's end or on an error.
    fn next_object_key(&mut self) -> Option<Vec<u8>> {
        match self.current.take() {
            Some(Event::Key(key)) => {
                self.advance();
                Some(key)
            }
            Some(Event::EndObject) => {
                self.advance();
                None
            }
            _ => None,
        }
    }

    /// `NextArrayValue`: whether a value follows.
    fn next_array_value(&mut self) -> bool {
        match self.current {
            Some(Event::EndArray) => {
                self.advance();
                false
            }
            None | Some(Event::EndObject | Event::Key(_)) => {
                self.current = None;
                false
            }
            _ => true,
        }
    }
}

/// The deserializer's next value, pushed as a Lua value; the error message when none can be.
fn json_read(
    lua: &Lua,
    parser: &mut Lookahead,
    depth: usize,
) -> mlua::Result<Result<Value, &'static str>> {
    if depth > STACK_LIMIT - 1 {
        return Ok(Err(
            "attempted to deserialize a value that is too deep (cannot exceed 100 levels)",
        ));
    }
    let value = match parser.current.clone() {
        Some(Event::Null) => {
            parser.advance();
            Value::Nil
        }
        Some(Event::Bool(b)) => {
            parser.advance();
            Value::Boolean(b)
        }
        Some(Event::Number(n)) => {
            parser.advance();
            Value::Number(n)
        }
        Some(Event::String(s)) => {
            parser.advance();
            Value::String(lua.create_string(s)?)
        }
        Some(Event::StartObject) => {
            parser.advance();
            let table = lua.create_table()?;
            while let Some(key) = parser.next_object_key() {
                let item = match json_read(lua, parser, depth + 1)? {
                    Ok(item) => item,
                    Err(message) => return Ok(Err(message)),
                };
                // A key is read as a C string: it ends at its first NUL.
                let end = key.iter().position(|b| *b == 0).unwrap_or(key.len());
                table.raw_set(lua.create_string(&key[..end])?, item)?;
            }
            Value::Table(table)
        }
        Some(Event::StartArray) => {
            parser.advance();
            let table = lua.create_table()?;
            let mut i = 1;
            while parser.next_array_value() {
                let item = match json_read(lua, parser, depth + 1)? {
                    Ok(item) => item,
                    Err(message) => return Ok(Err(message)),
                };
                table.raw_set(i, item)?;
                i += 1;
            }
            Value::Table(table)
        }
        _ => return Ok(Err("attempted to deserialize an unknown json value")),
    };
    Ok(Ok(value))
}

// --- CBOR ------------------------------------------------------------------------------------

fn cbor_head(out: &mut Vec<u8>, major: u8, v: u64) {
    let m = major << 5;
    if v < 24 {
        out.push(m | v as u8);
    } else if v <= 0xff {
        out.extend([m | 24, v as u8]);
    } else if v <= 0xffff {
        out.push(m | 25);
        out.extend((v as u16).to_be_bytes());
    } else if v <= 0xffff_ffff {
        out.push(m | 26);
        out.extend((v as u32).to_be_bytes());
    } else {
        out.push(m | 27);
        out.extend(v.to_be_bytes());
    }
}

/// The half float equal to `f`, when there is one.
fn half_of(f: f32) -> Option<u16> {
    let bits = f.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32 - 127;
    let mant = bits & 0x7f_ffff;
    if (-14..=15).contains(&exp) {
        if mant & 0x1fff != 0 {
            return None;
        }
        return Some(sign | ((exp + 15) as u16) << 10 | (mant >> 13) as u16);
    }
    if (-24..-14).contains(&exp) {
        let full = mant | 0x80_0000;
        let shift = (-1 - exp) as u32;
        if full & ((1 << shift) - 1) != 0 {
            return None;
        }
        return Some(sign | (full >> shift) as u16);
    }
    None
}

/// A number that is not a small whole one: infinity and NaN as half floats, else the shortest
/// float that holds it exactly.
fn cbor_float(d: f64, out: &mut Vec<u8>) {
    if d.is_nan() {
        out.extend([0xf9, 0x7e, 0x00]);
    } else if d.is_infinite() {
        out.extend(if d > 0.0 {
            [0xf9, 0x7c, 0x00]
        } else {
            [0xf9, 0xfc, 0x00]
        });
    } else if f64::from(d as f32) == d {
        let f = d as f32;
        match half_of(f) {
            Some(half) => {
                out.push(0xf9);
                out.extend(half.to_be_bytes());
            }
            None => {
                out.push(0xfa);
                out.extend(f.to_bits().to_be_bytes());
            }
        }
    } else {
        out.push(0xfb);
        out.extend(d.to_bits().to_be_bytes());
    }
}

fn cbor_value(
    value: &Value,
    walk: &mut Walk,
    out: &mut Vec<u8>,
) -> mlua::Result<Result<(), String>> {
    Ok(match value {
        Value::Nil => {
            out.push(0xf6);
            Ok(())
        }
        Value::Boolean(b) => {
            out.push(if *b { 0xf5 } else { 0xf4 });
            Ok(())
        }
        Value::Integer(_) | Value::Number(_) => {
            let d = number_of(value).unwrap_or(0.0);
            if d == 0.0 || d.is_subnormal() {
                out.push(0x00);
            } else if let Some(i) = as_integer(d) {
                if i >= 0 {
                    cbor_head(out, 0, i as u64);
                } else {
                    cbor_head(out, 1, !i as u64);
                }
            } else {
                cbor_float(d, out);
            }
            Ok(())
        }
        Value::String(s) => {
            let bytes = s.as_bytes();
            cbor_head(out, 2, bytes.len() as u64);
            out.extend(&*bytes);
            Ok(())
        }
        Value::Table(table) => {
            let id = match walk.enter(table) {
                Ok(id) => id,
                Err(message) => return Ok(unserializable(walk, out, &[0xf7], message.into())),
            };
            let (pairs, integers, largest) = count_keys(table)?;
            let mut result = Ok(());
            if pairs == integers && largest as f64 * 0.5 <= pairs as f64 {
                cbor_head(out, 4, largest as u64);
                for i in 1..=largest {
                    result = cbor_value(&table.raw_get::<Value>(i)?, walk, out)?;
                    if result.is_err() {
                        break;
                    }
                }
            } else {
                cbor_head(out, 5, pairs as u64);
                for pair in table.clone().pairs::<Value, Value>() {
                    let (key, item) = pair?;
                    result = cbor_value(&key, walk, out)?;
                    if result.is_ok() {
                        result = cbor_value(&item, walk, out)?;
                    }
                    if result.is_err() {
                        break;
                    }
                }
            }
            walk.leave(id);
            result
        }
        other => unserializable(
            walk,
            out,
            &[0xf7],
            format!("attempted to serialize a {} value", type_name(Some(other))),
        ),
    })
}

fn half_to_float(h: u16) -> f32 {
    let sign = u32::from(h & 0x8000) << 16;
    let exp = i32::from((h >> 10) & 0x1f);
    let mut mant = u32::from(h & 0x3ff);
    let bits = if exp == 0x1f {
        sign | 0x7f80_0000 | mant << 13
    } else if exp != 0 {
        sign | ((exp - 15 + 127) as u32) << 23 | mant << 13
    } else if mant == 0 {
        sign
    } else {
        let mut e = -14;
        while mant & 0x400 == 0 {
            mant <<= 1;
            e -= 1;
        }
        sign | ((e + 127) as u32) << 23 | (mant & 0x3ff) << 13
    };
    f32::from_bits(bits)
}

/// 3.80.2's CBOR item reader over `src`.
struct Decoder<'a> {
    src: &'a [u8],
    at: usize,
}

/// A head's kind, as 3.80.2's head reader sets it.
enum Item {
    Nil,
    Bool(bool),
    Number(f64),
    Bytes(u64),
    Array(u64),
    Map(u64),
    Unsupported,
    Unknown,
}

const INDEFINITE: u64 = u64::MAX;

impl Decoder<'_> {
    fn bytes(&mut self, n: usize) -> Option<u64> {
        let bytes = self.src.get(self.at..self.at + n)?;
        self.at += n;
        Some(bytes.iter().fold(0, |v, b| v << 8 | u64::from(*b)))
    }

    /// Additional info 28 to 30 reads as 0 and 31 as an indefinite length; a one-byte simple
    /// value (F8 nn) is the simple value nn.
    fn head(&mut self) -> Option<Item> {
        let first = self.bytes(1)? as u8;
        let (major, info) = (first >> 5, first & 0x1f);
        let v = match info {
            0..24 => u64::from(info),
            24..=27 => self.bytes(1 << (info - 24))?,
            31 => INDEFINITE,
            _ => 0,
        };
        Some(match major {
            0 => Item::Number(v as i64 as f64),
            1 => Item::Number(!(v as i64) as f64),
            2 | 3 => Item::Bytes(v),
            4 => Item::Array(v),
            5 => Item::Map(v),
            6 => Item::Unknown,
            _ => match if info == 24 { v } else { u64::from(info) } {
                20 => Item::Bool(false),
                21 => Item::Bool(true),
                22 | 23 => Item::Nil,
                25 => Item::Number(f64::from(half_to_float(v as u16))),
                26 => Item::Number(f64::from(f32::from_bits(v as u32))),
                27 => Item::Number(f64::from_bits(v)),
                31 => Item::Unsupported,
                _ => Item::Unknown,
            },
        })
    }

    fn count(v: u64, what: &str, unit: &str) -> mlua::Result<usize> {
        if v == INDEFINITE {
            return Err(mlua::Error::runtime(format!(
                "attempted to deserialize {what} that has an indefinite length"
            )));
        }
        if v > 0x7fff_ffff {
            return Err(mlua::Error::runtime(format!(
                "attempted to deserialize {what} that is too large (cannot exceed 2147483647 {unit})"
            )));
        }
        Ok(v as usize)
    }

    fn value(&mut self, lua: &Lua, depth: usize) -> mlua::Result<Value> {
        if depth > STACK_LIMIT - 1 {
            return Err(mlua::Error::runtime(
                "attempted to deserialize a value that is too deep (cannot exceed 100 levels)",
            ));
        }
        let item = self.head().ok_or_else(|| {
            mlua::Error::runtime("attempted to deserialize an incomplete or ill-formed data item")
        })?;
        Ok(match item {
            Item::Nil => Value::Nil,
            Item::Bool(b) => Value::Boolean(b),
            Item::Number(n) => Value::Number(n),
            Item::Bytes(v) => {
                let len = Self::count(v, "a string", "bytes")?;
                let bytes = self.src.get(self.at..self.at + len).ok_or_else(|| {
                    mlua::Error::runtime("attempted to deserialize an incomplete string")
                })?;
                self.at += len;
                Value::String(lua.create_string(bytes)?)
            }
            Item::Array(v) => {
                let n = Self::count(v, "an array", "elements")?;
                let table = lua.create_table()?;
                for i in 1..=n {
                    table.raw_set(i, self.value(lua, depth + 1)?)?;
                }
                Value::Table(table)
            }
            Item::Map(v) => {
                let n = Self::count(v, "a map", "elements")?;
                let table = lua.create_table()?;
                for _ in 0..n {
                    let key = self.value(lua, depth + 1)?;
                    let item = self.value(lua, depth + 1)?;
                    match &key {
                        Value::Nil => return Err(mlua::Error::runtime("table index is nil")),
                        Value::Number(k) if k.is_nan() => {
                            return Err(mlua::Error::runtime("table index is NaN"))
                        }
                        _ => table.raw_set(key, item)?,
                    }
                }
                Value::Table(table)
            }
            Item::Unsupported => {
                return Err(mlua::Error::runtime(
                    "attempted to deserialize an unsupported cbor value",
                ))
            }
            Item::Unknown => {
                return Err(mlua::Error::runtime(
                    "attempted to deserialize an unknown cbor value",
                ))
            }
        })
    }
}

// --- the functions ---------------------------------------------------------------------------

/// The serializers' arguments: a value (none is an error) and an options table or nil.
fn serialize_args(args: &[Value], function: &str, usage: &str) -> mlua::Result<Walk> {
    if args.is_empty() {
        return Err(arg_error(1, function, "value expected"));
    }
    let ignore_errors = match args.get(1) {
        None | Some(Value::Nil) => false,
        Some(Value::Table(options)) => !matches!(
            options.get::<Value>("ignoreSerializationErrors")?,
            Value::Nil | Value::Boolean(false)
        ),
        Some(_) => return Err(mlua::Error::runtime(usage)),
    };
    Ok(Walk {
        ignore_errors,
        path: Vec::new(),
    })
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let api = lua.create_table()?;
    api.set(
        "EncodeBase64",
        lua.create_function(|lua, args: Variadic<Value>| {
            const USAGE: &str =
                "Usage: local output = C_EncodingUtil.EncodeBase64(source [, variant])";
            let src = source(lua, &args, "EncodeBase64", USAGE)?;
            let variant = enum_arg(lua, &args, 2, 1, 0, "EncodeBase64", USAGE)?;
            let alphabet = if variant == 1 { URL_SAFE } else { STANDARD };
            lua.create_string(encode_base64(&src, alphabet))
        })?,
    )?;
    api.set(
        "DecodeBase64",
        lua.create_function(|lua, args: Variadic<Value>| {
            const USAGE: &str =
                "Usage: local output = C_EncodingUtil.DecodeBase64(source [, variant])";
            let src = source(lua, &args, "DecodeBase64", USAGE)?;
            enum_arg(lua, &args, 2, 1, 0, "DecodeBase64", USAGE)?;
            lua.create_string(decode_base64(&src))
        })?,
    )?;
    api.set(
        "CompressString",
        lua.create_function(|lua, args: Variadic<Value>| {
            const USAGE: &str =
                "Usage: local output = C_EncodingUtil.CompressString(source [, method, level])";
            let src = source(lua, &args, "CompressString", USAGE)?;
            let method = enum_arg(lua, &args, 2, GZIP, DEFLATE, "CompressString", USAGE)?;
            let level = enum_arg(lua, &args, 3, 2, 0, "CompressString", USAGE)?;
            lua.create_string(deflate(&src, method, level))
        })?,
    )?;
    api.set(
        "DecompressString",
        lua.create_function(|lua, args: Variadic<Value>| {
            const USAGE: &str =
                "Usage: local output = C_EncodingUtil.DecompressString(source [, method])";
            let src = source(lua, &args, "DecompressString", USAGE)?;
            let method = enum_arg(lua, &args, 2, GZIP, DEFLATE, "DecompressString", USAGE)?;
            let result = match method {
                GZIP => inflate_gzip(&src),
                ZLIB => inflate_stream(&src, DataFormat::Zlib).map(|(out, _)| out),
                _ => inflate_stream(&src, DataFormat::Raw).map(|(out, _)| out),
            };
            match result {
                Ok(out) => lua.create_string(out),
                Err(Inflate::TooLarge) => Err(raise(
                    lua,
                    "DecompressString",
                    &format!(
                        "internal decompression size limit reached (cannot exceed {DECOMPRESS_LIMIT} bytes)"
                    ),
                )),
                Err(Inflate::Corrupt) => Err(raise(
                    lua,
                    "DecompressString",
                    "internal decompression error",
                )),
            }
        })?,
    )?;
    api.set(
        "SerializeJSON",
        lua.create_function(|lua, args: Variadic<Value>| {
            let mut walk = serialize_args(
                &args,
                "SerializeJSON",
                "Usage: C_EncodingUtil.SerializeJSON(value[, options])",
            )?;
            let mut out = Vec::new();
            json_value(&args[0], &mut walk, &mut out)?.map_err(mlua::Error::runtime)?;
            lua.create_string(out)
        })?,
    )?;
    api.set(
        "DeserializeJSON",
        lua.create_function(|lua, args: Variadic<Value>| {
            let src = check_string(lua, &args, "DeserializeJSON")?;
            // The in-situ copy ends at its first NUL.
            let end = src.iter().position(|b| *b == 0).unwrap_or(src.len());
            let mut parser = Lookahead::new(&src[..end]);
            json_read(lua, &mut parser, 0)?.map_err(mlua::Error::runtime)
        })?,
    )?;
    api.set(
        "SerializeCBOR",
        lua.create_function(|lua, args: Variadic<Value>| {
            let mut walk = serialize_args(
                &args,
                "SerializeCBOR",
                "Usage: C_EncodingUtil.SerializeCBOR(value[, options])",
            )?;
            let mut out = Vec::new();
            cbor_value(&args[0], &mut walk, &mut out)?.map_err(mlua::Error::runtime)?;
            lua.create_string(out)
        })?,
    )?;
    api.set(
        "DeserializeCBOR",
        lua.create_function(|lua, args: Variadic<Value>| {
            let src = check_string(lua, &args, "DeserializeCBOR")?;
            // The values follow the arguments on the stack, and every slot past the source is
            // returned; at most 100 slots before each item.
            let mut results: Vec<Value> = args.iter().skip(1).cloned().collect();
            let mut decoder = Decoder { src: &src, at: 0 };
            while decoder.at < src.len() {
                if results.len() + 1 > STACK_LIMIT {
                    return Err(mlua::Error::runtime(
                        "attempted to deserialize too many values (cannot exceed 100 values)",
                    ));
                }
                results.push(decoder.value(lua, 0)?);
            }
            Ok(MultiValue::from_iter(results))
        })?,
    )?;
    api.set(
        "EncodeHex",
        lua.create_function(|lua, args: Variadic<Value>| {
            const USAGE: &str = "Usage: local output = C_EncodingUtil.EncodeHex(source)";
            let src = source(lua, &args, "EncodeHex", USAGE)?;
            lua.create_string(encode_hex(&src))
        })?,
    )?;
    api.set(
        "DecodeHex",
        lua.create_function(|lua, args: Variadic<Value>| {
            const USAGE: &str = "Usage: local output = C_EncodingUtil.DecodeHex(source)";
            let src = source(lua, &args, "DecodeHex", USAGE)?;
            let end = src.iter().position(|b| *b == 0).unwrap_or(src.len());
            let out = decode_hex(&src[..end]).ok_or_else(|| {
                raise(
                    lua,
                    "DecodeHex",
                    "attempted to decode a string that does not have an even number of bytes",
                )
            })?;
            lua.create_string(out)
        })?,
    )?;
    lua.globals().set("C_EncodingUtil", api)
}

/// `EncodeHex`: two lowercase digits a byte.
fn encode_hex(src: &[u8]) -> Vec<u8> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    src.iter()
        .flat_map(|b| [DIGITS[usize::from(b >> 4)], DIGITS[usize::from(b & 0xf)]])
        .collect()
}

/// `DecodeHex` over a source already cut at its first NUL: `None` for an odd length; a pair that
/// is not two hex digits ends the decode, the bytes from it left zero.
fn decode_hex(src: &[u8]) -> Option<Vec<u8>> {
    if !src.len().is_multiple_of(2) {
        return None;
    }
    let nibble = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = vec![0u8; src.len() / 2];
    for (i, pair) in src.chunks(2).enumerate() {
        let (Some(hi), Some(lo)) = (nibble(pair[0]), nibble(pair[1])) else {
            break;
        };
        out[i] = hi << 4 | lo;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Hex.cpp`: lowercase out; either case in, an odd length refused, a stranger ends the decode
    /// with the rest zero.
    #[test]
    fn hex_follows_the_dll() {
        assert_eq!(encode_hex(&[0x00, 0xab, 0x7f]), b"00ab7f");
        assert_eq!(decode_hex(b"00AB7f"), Some(vec![0x00, 0xab, 0x7f]));
        assert_eq!(decode_hex(b"abc"), None);
        assert_eq!(decode_hex(b"41zz42"), Some(vec![0x41, 0, 0]));
    }

    /// `Base64.cpp`: padded in both alphabets; decoding skips strangers, stops at `=`, drops an
    /// unpadded tail.
    #[test]
    fn base64_follows_the_dll() {
        assert_eq!(encode_base64(b"hello", STANDARD), b"aGVsbG8=");
        assert_eq!(encode_base64(&[0xfb, 0xff], URL_SAFE), b"-_8=");
        assert_eq!(decode_base64(b"aGVs bG8="), b"hello");
        assert_eq!(decode_base64(b"-_8="), [0xfb, 0xff]);
        assert_eq!(
            decode_base64(b"aGVsbG"),
            b"hel",
            "an unpadded tail is dropped"
        );
        assert_eq!(decode_base64(b"\naGVs"), b"");
        assert_eq!(decode_base64(b"??"), b"");
    }

    /// Each method reads back what it wrote; the gzip header is zlib's with OS 0xFF; a truncated
    /// stream is corrupt; bytes after a stream are ignored.
    #[test]
    fn the_three_methods_round_trip() {
        let text = b"pfUI profile pfUI profile pfUI profile".repeat(20);
        for method in [DEFLATE, ZLIB, GZIP] {
            for level in 0..3 {
                let packed = deflate(&text, method, level);
                let back = match method {
                    GZIP => inflate_gzip(&packed).ok(),
                    ZLIB => inflate_stream(&packed, DataFormat::Zlib).ok().map(|r| r.0),
                    _ => inflate_stream(&packed, DataFormat::Raw).ok().map(|r| r.0),
                };
                assert_eq!(
                    back.as_deref(),
                    Some(&text[..]),
                    "method {method} level {level}"
                );
            }
        }
        let gz = deflate(b"x", GZIP, 2);
        assert_eq!(gz[..10], [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 2, 0xff]);
        let raw = deflate(&text, DEFLATE, 0);
        assert!(inflate_stream(&raw[..raw.len() / 2], DataFormat::Raw).is_err());
        let mut tailed = raw.clone();
        tailed.extend(b"tail");
        assert_eq!(
            inflate_stream(&tailed, DataFormat::Raw).ok().map(|r| r.0),
            Some(text)
        );
        assert!(inflate_gzip(&raw).is_err(), "raw data is not gzip");
    }

    /// rapidjson's layout: integers plain, doubles in `Prettify`'s four shapes.
    #[test]
    fn doubles_take_rapidjsons_layout() {
        let write = |d: f64| {
            let mut out = Vec::new();
            json_double(d, &mut out);
            String::from_utf8(out).unwrap()
        };
        assert_eq!(write(0.5), "0.5");
        assert_eq!(write(-12.25), "-12.25");
        assert_eq!(write(0.000_001_5), "0.0000015");
        assert_eq!(write(1.5e-7), "1.5e-7");
        assert_eq!(write(1e20 + 0.0), "100000000000000000000.0");
        assert_eq!(write(1e22), "1e22");
        assert_eq!(write(1.25e300), "1.25e300");
    }

    /// `ParseNumber`'s reading, number by number.
    #[test]
    fn numbers_read_as_rapidjson_reads_them() {
        let read = |s: &str| {
            let mut r = Reader {
                src: s.as_bytes(),
                at: 0,
                expect: Expect::Root,
                stack: Vec::new(),
            };
            r.number()
        };
        assert_eq!(read("0"), Some(0.0));
        assert_eq!(read("-2147483648"), Some(-2_147_483_648.0));
        assert_eq!(
            read("18446744073709551615"),
            Some(18_446_744_073_709_551_615.0)
        );
        assert_eq!(read("1.5e3"), Some(1500.0));
        assert_eq!(read("0.1"), Some(0.1));
        assert_eq!(read("1e400"), None);
        assert_eq!(read("1e-400"), Some(0.0));
        assert_eq!(read("1."), None);
        assert_eq!(read("-"), None);
        assert_eq!(read("1e"), None);
    }
}
