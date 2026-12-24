//! A numeric rule formatter's text: the 3.80.2 client's own format reader, filled with the numbers
//! of a breakpoint.
//!
//! - A conversion is `%`, a position `N$` of one digit, flags, a width, a precision and a letter.
//!   `d i o u x X c e E f g G s` are C's, `t F T` write as `f`, and `%%` is a percent sign. Any
//!   other letter, `q` among them, is an error, and so are flags, a width and a precision of more
//!   than 125 characters together.
//! - The format sits at argument 2 and the numbers from 3 on, so a position picks a number and the
//!   next conversion takes the one after it; `%0$` is the format itself.
//! - A whole-number conversion cuts the fraction and keeps the low 32 of its 64 bits; `%c` writes
//!   the low byte and has no width; `%s` writes a number as `%.14g`.
//! - The text stops at 1,023 characters, and at its first NUL.
//!
//! Numbers print as a current C runtime prints them, with exact digits and an exponent of two
//! digits at least, where the 1.12 client's `string.format` prints 17 digits and three.
//!
//! Follows ClassicAPI's `text/NumericFormatter.cpp`.

use mlua::benilla_lua::vm::{LuaError, Vm};
use mlua::benilla_lua::Value;

/// The longest text (`0x400` with its end).
const MAX_TEXT: usize = 1023;
/// The longest flags, width and precision of one conversion.
const MAX_SPEC: usize = 0x7d;
/// A width or precision past the longest text, and past a `double`'s last digit, changes nothing.
const MAX_FIELD: usize = 1100;

#[derive(Clone, Copy, Default)]
struct Spec {
    minus: bool,
    plus: bool,
    space: bool,
    alt: bool,
    zero: bool,
    width: usize,
    precision: Option<usize>,
}

/// The values a conversion reads by argument slot: the format at 2, the numbers from 3 on.
struct Slots<'a> {
    format: &'a [u8],
    numbers: &'a [f64],
}

impl Slots<'_> {
    fn number(&self, slot: usize) -> Result<f64, String> {
        // The format holds the conversion that asks for it, so it never reads as a number.
        slot.checked_sub(3)
            .and_then(|i| self.numbers.get(i).copied())
            .ok_or_else(|| self.refuse(slot, "number"))
    }

    /// `luaL_checkinteger`: the 64-bit truncation's low 32 bits.
    fn integer(&self, slot: usize) -> Result<i32, String> {
        let v = self.number(slot)?;
        let whole = if v > -9_223_372_036_854_775_808.0 && v < 9_223_372_036_854_775_808.0 {
            v as i64
        } else {
            i64::MIN
        };
        Ok(whole as i32)
    }

    fn string(&self, slot: usize) -> Result<Vec<u8>, String> {
        if slot == 2 {
            return Ok(self.format.to_vec());
        }
        let v = self.number(slot).map_err(|_| self.refuse(slot, "string"))?;
        Ok(number(v).into_bytes())
    }

    fn refuse(&self, slot: usize, expected: &str) -> String {
        let got = if slot == 2 { "string" } else { "no value" };
        format!("bad argument #{slot} to '?' ({expected} expected, got {got})")
    }
}

/// `body` after its `prefix`, in the spec's width.
fn pad(out: &mut Vec<u8>, prefix: &str, body: &[u8], zeros: bool, spec: &Spec) {
    let fill = spec.width.saturating_sub(prefix.len() + body.len());
    let (before, inside, after) = match (spec.minus, zeros) {
        (true, _) => (0, 0, fill),
        (false, true) => (0, fill, 0),
        (false, false) => (fill, 0, 0),
    };
    out.extend(std::iter::repeat_n(b' ', before));
    out.extend_from_slice(prefix.as_bytes());
    out.extend(std::iter::repeat_n(b'0', inside));
    out.extend_from_slice(body);
    out.extend(std::iter::repeat_n(b' ', after));
}

fn sign(negative: bool, spec: &Spec) -> &'static str {
    match (negative, spec.plus, spec.space) {
        (true, ..) => "-",
        (_, true, _) => "+",
        (_, _, true) => " ",
        _ => "",
    }
}

/// `%d`, `%i`, `%o`, `%u`, `%x` and `%X` of 32 bits.
fn integer(out: &mut Vec<u8>, v: i32, conv: u8, spec: &Spec) {
    let bits = v as u32;
    let (prefix, mut digits) = match conv {
        b'd' | b'i' => (sign(v < 0, spec), v.unsigned_abs().to_string()),
        b'o' => ("", format!("{bits:o}")),
        b'x' => (
            if spec.alt && v != 0 { "0x" } else { "" },
            format!("{bits:x}"),
        ),
        b'X' => (
            if spec.alt && v != 0 { "0X" } else { "" },
            format!("{bits:X}"),
        ),
        _ => ("", bits.to_string()),
    };
    if spec.precision == Some(0) && v == 0 {
        digits.clear();
    }
    let zeros = spec.precision.unwrap_or(0).saturating_sub(digits.len());
    digits.insert_str(0, &"0".repeat(zeros));
    if conv == b'o' && spec.alt && !digits.starts_with('0') {
        digits.insert(0, '0');
    }
    let zeros = spec.zero && spec.precision.is_none();
    pad(out, prefix, digits.as_bytes(), zeros, spec);
}

fn fixed(v: f64, precision: usize, alt: bool) -> String {
    let point = if alt && precision == 0 { "." } else { "" };
    format!("{v:.precision$}{point}")
}

fn scientific(v: f64, precision: usize, alt: bool) -> (String, i32) {
    let text = format!("{v:.precision$e}");
    let (mantissa, power) = text.split_once('e').unwrap_or((&text, "0"));
    let power = power.parse::<i32>().unwrap_or(0);
    let point = if alt && precision == 0 { "." } else { "" };
    let sign = if power < 0 { '-' } else { '+' };
    (
        format!("{mantissa}{point}e{sign}{:02}", power.unsigned_abs()),
        power,
    )
}

/// The digits of a value that is not negative, for `e`, `f` or `g`.
fn digits(v: f64, conv: u8, spec: &Spec) -> String {
    let precision = spec.precision.unwrap_or(6);
    match conv {
        b'e' => scientific(v, precision, spec.alt).0,
        b'f' => fixed(v, precision, spec.alt),
        _ => {
            let precision = precision.max(1);
            let (mut text, power) = scientific(v, precision - 1, spec.alt);
            if power >= -4 && power < precision as i32 {
                text = fixed(v, (precision as i32 - 1 - power) as usize, spec.alt);
            }
            if spec.alt {
                return text;
            }
            let end = text.find('e').unwrap_or(text.len());
            let (mantissa, exponent) = text.split_at(end);
            if !mantissa.contains('.') {
                return text;
            }
            let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
            format!("{mantissa}{exponent}")
        }
    }
}

/// `%e`, `%E`, `%f`, `%g` and `%G` of a `double`.
fn float(out: &mut Vec<u8>, v: f64, conv: u8, spec: &Spec) {
    let mut body = if v.is_nan() {
        "nan".to_string()
    } else if v.is_infinite() {
        "inf".to_string()
    } else {
        digits(v.abs(), conv.to_ascii_lowercase(), spec)
    };
    if conv.is_ascii_uppercase() {
        body.make_ascii_uppercase();
    }
    let zeros = spec.zero && v.is_finite();
    pad(
        out,
        sign(v.is_sign_negative(), spec),
        body.as_bytes(),
        zeros,
        spec,
    );
}

/// `%.14g`, the text of a number no breakpoint takes.
fn number(v: f64) -> String {
    let spec = Spec {
        precision: Some(14),
        ..Default::default()
    };
    let mut out = Vec::new();
    float(&mut out, v, b'g', &spec);
    String::from_utf8(out).unwrap_or_default()
}

/// The number of up to [`MAX_FIELD`] at `i`, and where it ends.
fn field(at: impl Fn(usize) -> u8, mut i: usize) -> (usize, usize) {
    let mut n = 0usize;
    while at(i).is_ascii_digit() {
        n = (n * 10 + (at(i) - b'0') as usize).min(MAX_FIELD);
        i += 1;
    }
    (n, i)
}

/// The text of `format` over `numbers`, or the format's error.
fn write(format: &[u8], numbers: &[f64]) -> Result<Vec<u8>, String> {
    let slots = Slots { format, numbers };
    let at = |i: usize| format.get(i).copied().unwrap_or(0);
    let mut out = Vec::new();
    let mut slot = 2;
    let mut i = 0;
    while i < format.len() && out.len() < MAX_TEXT {
        if at(i) != b'%' {
            out.push(at(i));
            i += 1;
            continue;
        }
        i += 1;
        if at(i) == b'%' {
            out.push(b'%');
            i += 1;
            continue;
        }
        if at(i).is_ascii_digit() && at(i + 1) == b'$' {
            slot = (at(i) - b'0') as usize + 1;
            i += 2;
        }
        slot += 1;
        let start = i;
        let mut spec = Spec::default();
        loop {
            match at(i) {
                b'-' => spec.minus = true,
                b' ' => spec.space = true,
                b'#' => spec.alt = true,
                b'+' => spec.plus = true,
                b'0' => spec.zero = true,
                _ => break,
            }
            i += 1;
        }
        (spec.width, i) = field(at, i);
        let point = at(i) == b'.';
        i += point as usize;
        // A negative precision is none, as in C.
        let negative = at(i) == b'-';
        i += negative as usize;
        let (precision, end) = field(at, i);
        i = end;
        spec.precision = (point && !negative).then_some(precision);
        if i - start > MAX_SPEC {
            return Err("invalid format (width or precision too long)".to_string());
        }
        let conv = at(i);
        i += 1;
        match conv {
            b'e' | b'E' | b'f' | b'g' | b'G' => float(&mut out, slots.number(slot)?, conv, &spec),
            b't' | b'F' | b'T' => float(&mut out, slots.number(slot)?, b'f', &spec),
            b'd' | b'i' | b'o' | b'u' | b'x' | b'X' => {
                integer(&mut out, slots.integer(slot)?, conv, &spec);
            }
            b'c' => out.push(slots.integer(slot)? as u8),
            b's' => {
                let text = slots.string(slot)?;
                let text = text.split(|&b| b == 0).next().unwrap_or_default();
                let cut = text.len().min(spec.precision.unwrap_or(text.len()));
                pad(&mut out, "", &text[..cut], spec.zero, &spec);
            }
            _ => return Err("invalid option in `format'".to_string()),
        }
        out.truncate(MAX_TEXT);
    }
    if let Some(end) = out.iter().position(|&b| b == 0) {
        out.truncate(end);
    }
    Ok(out)
}

/// `ruleText(format, ...)`: the text of the format over the numbers, or nil and the error.
pub(super) fn rule_text(vm: &mut Vm, nargs: usize) -> Result<usize, LuaError> {
    let format = vm.arg(nargs, 0);
    let format = match vm.tostr(format) {
        Some(format) => vm.heap.str(format).to_vec(),
        None => Vec::new(),
    };
    let numbers: Vec<f64> = (1..nargs)
        .map(|i| vm.arg(nargs, i).as_num().unwrap_or(0.0))
        .collect();
    match write(&format, &numbers) {
        Ok(text) => Ok(vm.ret_str(&text)),
        Err(message) => {
            vm.push(Value::Nil);
            let message = vm.str(message.as_bytes());
            vm.push(message);
            Ok(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{number, write};

    fn text(format: &str, numbers: &[f64]) -> String {
        match write(format.as_bytes(), numbers) {
            Ok(text) => String::from_utf8_lossy(&text).into_owned(),
            Err(message) => format!("error: {message}"),
        }
    }

    #[test]
    fn each_conversion_writes_as_c_does() {
        for (format, value, want) in [
            ("%d", 4.7, "4"),
            ("%d", -4.7, "-4"),
            ("%i", 5e9, "705032704"),
            ("%d", 1e300, "0"),
            ("%u", -1.0, "4294967295"),
            ("%x", 255.9, "ff"),
            ("%X", 255.0, "FF"),
            ("%#x", 255.0, "0xff"),
            ("%#x", 0.0, "0"),
            ("%o", 8.0, "10"),
            ("%#o", 8.0, "010"),
            ("%.0d", 0.0, ""),
            ("%5.3d|", 7.0, "  007|"),
            ("%05d", -7.0, "-0007"),
            ("%-5d|", 7.0, "7    |"),
            ("%+d", 7.0, "+7"),
            ("% d", 7.0, " 7"),
            ("%f", 1.5, "1.500000"),
            ("%.2t", 1.5, "1.50"),
            ("%.1F", 1.25, "1.2"),
            ("%.0T", 2.5, "2"),
            ("%#.0f", 2.0, "2."),
            ("%08.2f", -1.5, "-0001.50"),
            ("%e", 12345.678, "1.234568e+04"),
            ("%.0E", 1500.0, "2E+03"),
            ("%.3e", 1e-120, "1.000e-120"),
            ("%g", 0.0001, "0.0001"),
            ("%g", 0.00001, "1e-05"),
            ("%g", 1e6, "1e+06"),
            ("%g", 100000.0, "100000"),
            ("%#g", 1.0, "1.00000"),
            ("%.3G", 1234.0, "1.23E+03"),
            ("%s", 1e15, "1e+15"),
            ("%s", 0.1, "0.1"),
            ("%.1s|%%", 12.0, "1|%"),
            ("%c", 65.0, "A"),
            ("a%cb", 0.0, "a"),
        ] {
            assert_eq!(text(format, &[value]), want, "{format} of {value}");
        }
        assert_eq!(number(1e15), "1e+15");
        assert_eq!(number(-0.7000000000000001), "-0.7");
    }

    #[test]
    fn a_position_moves_the_count_and_the_format_is_slot_two() {
        let two = [10.0, 5.0];
        assert_eq!(text("%2$d %1$d", &two), "5 10");
        assert_eq!(text("%1$d %d", &two), "10 5");
        assert_eq!(
            text("%d %d", &[1.0]),
            "error: bad argument #4 to '?' (number expected, got no value)"
        );
        assert_eq!(
            text("%2$d %d", &two),
            "error: bad argument #5 to '?' (number expected, got no value)"
        );
        assert_eq!(
            text("%0$d", &two),
            "error: bad argument #2 to '?' (number expected, got string)"
        );
        assert_eq!(text("%0$.3s", &two), "%0$");
        assert_eq!(
            text("%3$s", &two),
            "error: bad argument #5 to '?' (string expected, got no value)"
        );
    }

    #[test]
    fn an_unknown_letter_and_a_long_field_are_errors() {
        for format in ["%q", "%z", "%", "%5", "%ld", "%*d"] {
            assert_eq!(
                text(format, &[1.0]),
                "error: invalid option in `format'",
                "{format}"
            );
        }
        let long = format!("%{}d", "0".repeat(126));
        assert_eq!(
            text(&long, &[1.0]),
            "error: invalid format (width or precision too long)"
        );
        assert_eq!(text(&"x".repeat(2000), &[]).len(), 1023);
        assert_eq!(text("%2000d", &[1.0]).len(), 1023);
        assert_eq!(text("%.999999999f", &[0.5]).len(), 1023);
        // What the text holds already leaves no room for the letter's error.
        assert_eq!(text(&format!("{}%q", "x".repeat(1023)), &[]).len(), 1023);
    }
}
