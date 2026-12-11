//! The inline-texture escapes' byte spans, `|T…|t` and the atlas form `|A…|a`, for the callers
//! that must not draw one: an EditBox shows its markup raw, and server-delivered chat has its
//! openers doubled (`Chat::IconFilter::Sanitize`).
//! Deviation: the DLL draws the icons in an edit box too, its caret, mouse and arrow keys taking
//! an icon as one character; here an edit box shows the escape's bytes. The stock decoder ([`crate::markup`]) has neither token, so the scan rides its
//! token walk: an escaped pipe (`||T`) and an escape with no closing tag are ordinary text. An
//! atlas escape draws as the `|T` escape of its atlas's file and rectangle ([`atlas_body`]).
//!
//! Follows ClassicAPI's `text/InlineTexture.cpp`.

use mlua::Lua;
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

/// Each escape's opening and closing tags.
const ESCAPES: [(&str, &str); 2] = [("|T", "|t"), ("|A", "|a")];

/// `ParseField`: C's `atof` over one field, leading blanks skipped and the longest number prefix
/// read; 0 for none.
pub fn atof(field: &str) -> f32 {
    let s = field.trim_start();
    let b = s.as_bytes();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let mut digits = false;
    while b.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
        digits = true;
    }
    if b.get(i) == Some(&b'.') {
        i += 1;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
            digits = true;
        }
    }
    if !digits {
        return 0.0;
    }
    let mut end = i;
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1 + usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
        let first = j;
        while b.get(j).is_some_and(u8::is_ascii_digit) {
            j += 1;
        }
        if j > first {
            end = j;
        }
    }
    s[..end].parse().unwrap_or(0.0)
}

/// Each well-formed escape of `text`, `|T` through `|t` or `|A` through `|a`.
pub fn spans(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    if !text.contains("|T") && !text.contains("|A") {
        return out;
    }
    let mut at = 0usize;
    while let Some(token) = crate::markup::token_at(text, at) {
        let rest = &text[at..];
        // `IconSpanAt`: after the opener the first `|` must start the closer, a NUL ends the
        // scan, and an empty payload is text.
        match ESCAPES
            .iter()
            .find(|(open, _)| rest.starts_with(open))
            .and_then(|(_, close)| {
                let end = rest[2..].find(['|', '\0'])?;
                rest[2 + end..].starts_with(close).then_some(end)
            }) {
            Some(end) if end > 0 => {
                out.push(at..at + end + 4);
                at += end + 4;
            }
            _ => at += token.byte_len,
        }
    }
    out
}

/// Whether the escape at `span` of `text` is the atlas form.
pub fn is_atlas(text: &str, span: &Range<usize>) -> bool {
    text.as_bytes().get(span.start + 1) == Some(&b'A')
}

/// An atlas as `C_Texture.RegisterAtlas` keeps it: its file, its size and its rectangle in the
/// file in texture coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct AtlasPiece {
    pub file: String,
    pub width: f32,
    pub height: f32,
    pub coords: [f32; 4],
}

/// The atlases by lower-cased name, and a count of the changes, which the renderer follows.
#[derive(Default)]
struct Atlases {
    generation: u64,
    pieces: HashMap<String, AtlasPiece>,
}

/// Record an atlas `|A…|a` escapes can name.
pub fn register_atlas(lua: &Lua, name: &str, piece: AtlasPiece) {
    if lua.app_data_ref::<Atlases>().is_none() {
        lua.set_app_data(Atlases::default());
    }
    let mut atlases = lua.app_data_mut::<Atlases>().expect("atlases");
    atlases.generation += 1;
    atlases.pieces.insert(name.to_lowercase(), piece);
}

/// The atlases with their generation, when they changed after `generation`.
pub fn atlases_since(lua: &Lua, generation: u64) -> Option<(u64, HashMap<String, AtlasPiece>)> {
    let atlases = lua.app_data_ref::<Atlases>()?;
    (atlases.generation != generation).then(|| (atlases.generation, atlases.pieces.clone()))
}

/// An atlas escape's body (`:atlas:height:width[:xoff:yoff]`, `ParseAtlasIcon`) as the `|T` body
/// that draws it: the atlas's file cropped to its rectangle, at an explicit size. No height is the
/// atlas's own; no width keeps its aspect. `None` for an unknown atlas or one with no size.
pub fn atlas_body(body: &str, atlases: &HashMap<String, AtlasPiece>) -> Option<String> {
    let mut fields = body.strip_prefix(':').unwrap_or(body).split(':');
    let piece = atlases.get(&fields.next()?.to_lowercase())?;
    let numbers: Vec<f32> = fields.take(4).map(atof).collect();
    let at = |i: usize| numbers.get(i).copied().unwrap_or(0.0);
    // `ParseAtlasIcon`: no height (or 0) is the atlas's own; no width keeps its aspect.
    let height = if at(0) > 0.0 { at(0) } else { piece.height };
    if height <= 0.0 {
        return None;
    }
    let width = if at(1) > 0.0 {
        at(1)
    } else if piece.height > 0.0 && piece.width > 0.0 {
        height * (piece.width / piece.height)
    } else {
        height
    };
    let (size1, size2) = (height, width);
    let [left, right, top, bottom] = piece.coords;
    Some(format!(
        "{}:{size1}:{size2}:{}:{}:1:1:{left}:{right}:{top}:{bottom}",
        piece.file,
        at(2),
        at(3)
    ))
}

/// `text` with each escape's opening pipe doubled, so it draws as the bytes it is written with.
pub fn raw(text: &str) -> Cow<'_, str> {
    let spans = spans(text);
    if spans.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + spans.len());
    let mut copied = 0usize;
    for span in spans {
        out.push_str(&text[copied..span.start]);
        out.push('|');
        copied = span.start;
    }
    out.push_str(&text[copied..]);
    Cow::Owned(out)
}

/// `text` without its escapes.
pub fn strip(text: &str) -> Cow<'_, str> {
    let spans = spans(text);
    if spans.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut copied = 0usize;
    for span in spans {
        out.push_str(&text[copied..span.start]);
        copied = span.end;
    }
    out.push_str(&text[copied..]);
    Cow::Owned(out)
}

/// What a copy keeps of `text` (ClassicAPI's strip co-hook with the copy mask `0x1500`, which
/// it also patches into an edit box's Ctrl+C): each escape and each stray `|t` or `|a` closer
/// removed (an escaped pipe kept as written), cut at a NUL, then `GxuStripControlCodes` with the
/// colour and link bits.
pub fn strip_copy(text: &str) -> String {
    let spans = spans(text);
    let bytes = text.as_bytes();
    let mut kept = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < bytes.len() && bytes[i] != 0 {
        if bytes[i] == b'|' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'|' {
                kept.push_str("||");
                i += 2;
                continue;
            }
            if let Some(span) = spans.iter().find(|span| span.start == i) {
                i = span.end;
                continue;
            }
            if matches!(bytes[i + 1], b't' | b'a') {
                i += 2;
                continue;
            }
        }
        let c = text[i..].chars().next().unwrap_or('\0');
        kept.push(c);
        i += c.len_utf8();
    }
    crate::markup::strip_control_codes(&kept, crate::markup::strip::CLIPBOARD)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_drops_escapes_stray_closers_colours_and_links() {
        assert_eq!(strip_copy("a|Tfoo:16|tb|Abar|a!"), "ab!");
        assert_eq!(strip_copy("x|ty|az"), "xyz");
        assert_eq!(strip_copy("a||Tb|nc"), "a|Tb\nc");
        assert_eq!(
            strip_copy("|cff00ff00|Hitem:1|h[Sword]|h|r ok"),
            "[Sword] ok"
        );
        assert_eq!(strip_copy("cut\0here"), "cut");
    }

    #[test]
    fn spans_follow_the_token_walk() {
        assert_eq!(spans("a|Tfoo:16|tb"), vec![1..11]);
        assert_eq!(spans("|Ta|t|Tb|t"), vec![0..5, 5..10]);
        // `IconSpanAt`: the first `|` after the opener must start the closer.
        for text in [
            "a||Tfoo|t",
            "a|Tfoo:16",
            "a|T|tb",
            "plain",
            "|Tfoo|cffffffff|t",
            "|Ta\0|t",
        ] {
            assert!(spans(text).is_empty(), "{text:?}");
        }
    }

    #[test]
    fn an_atlas_escape_spans_as_a_texture_escape_does() {
        let text = "a|A:Gem:16:0|ab|Tfoo|t";
        let found = spans(text);
        assert_eq!(found, vec![1..14, 15..22]);
        assert!(is_atlas(text, &found[0]) && !is_atlas(text, &found[1]));
        assert_eq!(strip(text), "ab");
        assert!(spans("a|A:Gem:16:0").is_empty());
    }

    #[test]
    fn an_atlas_body_is_its_files_texture_escape() {
        let atlases = HashMap::from([(
            "gem".to_string(),
            AtlasPiece {
                file: "Interface\\Gems".into(),
                width: 32.0,
                height: 16.0,
                coords: [0.0, 0.5, 0.25, 0.75],
            },
        )]);
        assert_eq!(
            atlas_body(":GEM:16:0", &atlases).as_deref(),
            Some("Interface\\Gems:16:32:0:0:1:1:0:0.5:0.25:0.75")
        );
        // `ParseAtlasIcon`: no height is the atlas's own, no width keeps its aspect, and fields
        // past the offsets are not read.
        assert_eq!(
            atlas_body(":Gem:0:0:2:-1:255:0:0", &atlases).as_deref(),
            Some("Interface\\Gems:16:32:2:-1:1:1:0:0.5:0.25:0.75")
        );
        assert_eq!(
            atlas_body(":Gem:8:4", &atlases).as_deref(),
            Some("Interface\\Gems:8:4:0:0:1:1:0:0.5:0.25:0.75")
        );
        assert_eq!(atlas_body(":Missing:16:16", &atlases), None);
    }

    #[test]
    fn raw_text_draws_the_bytes_and_stripped_text_drops_them() {
        assert_eq!(raw("a|Tfoo:16|tb"), "a||Tfoo:16|tb");
        assert!(spans(&raw("a|Tfoo:16|tb|Tc|t")).is_empty());
        assert_eq!(strip("a|Tfoo:16|tb|Tc|t!"), "ab!");
        assert!(matches!(raw("a||Tfoo|t"), Cow::Borrowed(_)));
        assert!(matches!(strip("plain"), Cow::Borrowed(_)));
    }
}
