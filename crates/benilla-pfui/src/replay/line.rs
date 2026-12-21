//! Reading the combat log's and the movement file's lines: the stamp, and the comma-separated
//! fields after it. File work only, no Lua, so it runs on a worker thread.
//!
//! Follows ClassicAPI's `replay/Line.cpp`.

use std::io::{BufRead, BufReader};
use std::path::Path;

/// Calls `f(line)` for each line of the file, without its line end, until `f` returns false.
/// False when the file cannot be opened. A line that is not UTF-8 is read lossily.
pub fn for_each(path: &Path, mut f: impl FnMut(&str) -> bool) -> bool {
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut reader = BufReader::with_capacity(1 << 20, file);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return true,
            Ok(_) => {}
        }
        if buf.last() == Some(&b'\n') {
            buf.pop();
        }
        if buf.last() == Some(&b'\r') {
            buf.pop();
        }
        let line = String::from_utf8_lossy(&buf);
        if !f(&line) {
            return true;
        }
    }
}

/// Reads digits at `*p`, moving past them; `None` when there are none.
fn digits(s: &[u8], p: &mut usize) -> Option<i64> {
    let start = *p;
    let mut value: i64 = 0;
    while *p < s.len() && s[*p].is_ascii_digit() {
        value = value.wrapping_mul(10).wrapping_add(i64::from(s[*p] - b'0'));
        *p += 1;
    }
    (*p > start).then_some(value)
}

fn expect(s: &[u8], p: &mut usize, c: u8) -> Option<()> {
    (*p < s.len() && s[*p] == c).then(|| *p += 1)
}

/// Days from 1970-01-01 to a civil date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The stamp at the start of `line` (`11/16/2026 11:12:48.139-6  BODY`, the combat log's) as UTC
/// milliseconds since 1970, and the body after it; `None` for a line without one.
pub fn stamp(line: &str) -> Option<(i64, &str)> {
    let s = line.as_bytes();
    let mut p = 0;
    let month = digits(s, &mut p)?;
    expect(s, &mut p, b'/')?;
    let day = digits(s, &mut p)?;
    expect(s, &mut p, b'/')?;
    let year = digits(s, &mut p)?;
    expect(s, &mut p, b' ')?;
    let hour = digits(s, &mut p)?;
    expect(s, &mut p, b':')?;
    let minute = digits(s, &mut p)?;
    expect(s, &mut p, b':')?;
    let second = digits(s, &mut p)?;
    expect(s, &mut p, b'.')?;
    let milli = digits(s, &mut p)?;
    let sign = *s.get(p)?;
    p += 1;
    if sign != b'+' && sign != b'-' {
        return None;
    }
    let mut offset = digits(s, &mut p)?;
    if sign == b'-' {
        offset = -offset;
    }
    // Two spaces between the stamp and the body.
    expect(s, &mut p, b' ')?;
    expect(s, &mut p, b' ')?;
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second
        - offset * 3600;
    Some((seconds * 1000 + milli, &line[p..]))
}

/// The fields kept; a longer line keeps its first 64.
const MAX_FIELDS: usize = 64;

/// A body's fields, split at commas outside quotes. A quoted field is given without its quotes;
/// [`Fields::text`] undoes its `\"` and `\\` escapes.
pub struct Fields<'a> {
    body: &'a str,
    /// Each field's byte range in `body`.
    fields: Vec<(usize, usize)>,
    quoted: u64,
}

impl<'a> Fields<'a> {
    pub fn new(body: &'a str) -> Self {
        let b = body.as_bytes();
        let mut fields = Vec::new();
        let mut quoted = 0u64;
        let mut p = 0usize;
        while fields.len() < MAX_FIELDS {
            let next = if p < b.len() && b[p] == b'"' {
                quoted |= 1u64 << fields.len();
                // A quoted field runs to the quote that is not escaped.
                let mut end = p + 1;
                while end < b.len() && b[end] != b'"' {
                    end += if b[end] == b'\\' { 2 } else { 1 };
                }
                let end = end.min(b.len());
                fields.push((p + 1, end));
                b[end.min(b.len())..]
                    .iter()
                    .position(|&c| c == b',')
                    .map(|i| end + i)
            } else {
                let end = b[p.min(b.len())..]
                    .iter()
                    .position(|&c| c == b',')
                    .map(|i| p + i);
                fields.push((p.min(b.len()), end.unwrap_or(b.len())));
                end
            };
            match next {
                Some(comma) => p = comma + 1,
                None => break,
            }
        }
        Self {
            body,
            fields,
            quoted,
        }
    }

    /// How many fields the line has (up to the cap); the tests read it.
    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.fields.len()
    }

    /// Field `i` as written (a quoted one without its quotes); empty past the last.
    pub fn get(&self, i: usize) -> &'a str {
        self.fields
            .get(i)
            .and_then(|&(a, b)| self.body.get(a..b))
            .unwrap_or("")
    }

    /// Whether the field was quoted (a name, not nil).
    pub fn quoted(&self, i: usize) -> bool {
        i < self.fields.len() && (self.quoted >> i) & 1 != 0
    }

    /// A field as a number: its leading integer, 0 when it is none (`std::from_chars`).
    pub fn int(&self, i: usize) -> i32 {
        let f = self.get(i).as_bytes();
        let (neg, rest) = match f.first() {
            Some(b'-') => (true, &f[1..]),
            _ => (false, f),
        };
        let n = rest.iter().take_while(|c| c.is_ascii_digit()).count();
        if n == 0 {
            return 0;
        }
        let text = std::str::from_utf8(&rest[..n]).unwrap_or("0");
        let value = text.parse::<i64>().unwrap_or(0);
        let value = if neg { -value } else { value };
        // `from_chars` leaves the value alone on overflow.
        i32::try_from(value).unwrap_or(0)
    }

    /// A field as hex, `0x1f` or `1f`; 0 when it is none.
    pub fn hex(&self, i: usize) -> u32 {
        let f = self.get(i);
        let f = f
            .strip_prefix("0x")
            .or_else(|| f.strip_prefix("0X"))
            .filter(|rest| !rest.is_empty())
            .unwrap_or(f);
        let n = f.bytes().take_while(u8::is_ascii_hexdigit).count();
        u32::from_str_radix(&f[..n], 16).unwrap_or(0)
    }

    /// A field as a float: its leading number, 0 when it is none.
    pub fn float(&self, i: usize) -> f32 {
        let f = self.get(i);
        let b = f.as_bytes();
        let mut n = usize::from(b.first() == Some(&b'-'));
        while n < b.len() && b[n].is_ascii_digit() {
            n += 1;
        }
        if n < b.len() && b[n] == b'.' {
            n += 1;
            while n < b.len() && b[n].is_ascii_digit() {
                n += 1;
            }
        }
        if n < b.len() && (b[n] == b'e' || b[n] == b'E') {
            let mut m = n + 1;
            if m < b.len() && (b[m] == b'-' || b[m] == b'+') {
                m += 1;
            }
            if m < b.len() && b[m].is_ascii_digit() {
                while m < b.len() && b[m].is_ascii_digit() {
                    m += 1;
                }
                n = m;
            }
        }
        f[..n].parse().unwrap_or(0.0)
    }

    /// A quoted field, unescaped; empty for nil.
    pub fn text(&self, i: usize) -> String {
        let f = self.get(i);
        if f == "nil" {
            return String::new();
        }
        let mut text = String::with_capacity(f.len());
        let mut chars = f.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(next) = chars.next() {
                    text.push(next);
                    continue;
                }
            }
            text.push(c);
        }
        text
    }

    /// The body from field `i` on, for a list longer than the fields kept (a path's points).
    pub fn rest(&self, i: usize) -> &'a str {
        let Some(&(start, _)) = self.fields.get(i) else {
            return "";
        };
        // A quoted field's range starts after its quote.
        let at = if self.quoted(i) { start - 1 } else { start };
        &self.body[at..]
    }
}

/// Whether a line's body starts with `kind` and a comma.
pub fn is(body: &str, kind: &str) -> bool {
    body.len() > kind.len() && body.starts_with(kind) && body.as_bytes()[kind.len()] == b','
}
