//! Raid-target marker tags in chat: `{rt1}`..`{rt8}`, `{star}`, `{skull}` and their other
//! names show as the marker's icon, as later clients show them. Each tag becomes an inline
//! texture escape that crops the marker sheet `Interface\TargetingFrame\UI-RaidTargetingIcons`
//! (256 x 256, 64-pixel cells, marker N at column (N-1) % 4, row (N-1) / 4) and sizes itself to
//! the line's font. Two readers take it, both after the chat line's escapes were defanged, so
//! only these fixed escapes are added: the `CHAT_MSG_*` event's text, and the speech bubble after
//! its own escape strip. The line itself keeps the tag.
//!
//! Follows ClassicAPI's `chat/RaidMarkers.cpp` and `chatbubble/RaidIcons.cpp`.

use std::borrow::Cow;

/// The tags without braces, matched without case: the modern client's names, `coin` for the
/// circle and `x` for the cross.
const TOKENS: [(&str, u32); 18] = [
    ("rt1", 1),
    ("star", 1),
    ("rt2", 2),
    ("circle", 2),
    ("coin", 2),
    ("rt3", 3),
    ("diamond", 3),
    ("rt4", 4),
    ("triangle", 4),
    ("rt5", 5),
    ("moon", 5),
    ("rt6", 6),
    ("square", 6),
    ("rt7", 7),
    ("cross", 7),
    ("x", 7),
    ("rt8", 8),
    ("skull", 8),
];

/// The engine's message buffer, which both readers write into.
const BUF: usize = 0x800;
/// A `{` with no `}` this near is text: the longest name has 8 characters.
const REACH: usize = 12;
/// The chat line's language for an addon message, which is data and passes untouched.
const ADDON: u32 = u32::MAX;

fn marker(name: &[u8]) -> Option<u32> {
    TOKENS
        .iter()
        .find(|(token, _)| token.as_bytes().eq_ignore_ascii_case(name))
        .map(|(_, marker)| *marker)
}

/// The `CHAT_MSG_*` event's text for a line in `language`.
pub(crate) fn event_text(language: u32, text: &str) -> Cow<'_, str> {
    if language == ADDON {
        return Cow::Borrowed(text);
    }
    substitute(text)
}

/// `Substitute`: `text` with each known tag written as its icon. A tag is only expanded while
/// the expansion and the whole rest of the line still fit the buffer, so a line dense with tags
/// keeps its text and loses icons, never the other way.
pub(crate) fn substitute(text: &str) -> Cow<'_, str> {
    let b = text.as_bytes();
    if !b.contains(&b'{') {
        return Cow::Borrowed(text);
    }
    let mut out: Vec<u8> = Vec::with_capacity(b.len() + 96);
    let mut i = 0;
    while i < b.len() && out.len() + 1 < BUF {
        if b[i] == b'{' {
            let mut k = i + 1;
            while k < b.len() && b[k] != b'}' && k - i <= REACH {
                k += 1;
            }
            if b.get(k) == Some(&b'}') {
                if let Some(marker) = marker(&b[i + 1..k]) {
                    let (col, row) = ((marker - 1) % 4, (marker - 1) / 4);
                    let (left, top) = (col * 64, row * 64);
                    let markup = format!(
                        "|TInterface\\TargetingFrame\\UI-RaidTargetingIcons:0:0:0:0:256:256:\
                         {left}:{}:{top}:{}|t",
                        left + 64,
                        top + 64
                    );
                    let tail = b.len() - (k + 1);
                    if out.len() + markup.len() + tail < BUF {
                        out.extend_from_slice(markup.as_bytes());
                        i = k + 1;
                        continue;
                    }
                }
            }
        }
        out.push(b[i]);
        i += 1;
    }
    Cow::Owned(String::from_utf8_lossy(&out).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAR: &str =
        "|TInterface\\TargetingFrame\\UI-RaidTargetingIcons:0:0:0:0:256:256:0:64:0:64|t";
    const SKULL: &str =
        "|TInterface\\TargetingFrame\\UI-RaidTargetingIcons:0:0:0:0:256:256:192:256:64:128|t";

    #[test]
    fn a_marker_tag_becomes_its_cell_of_the_sheet() {
        assert_eq!(
            substitute("kill {skull} first"),
            format!("kill {SKULL} first")
        );
        assert_eq!(substitute("{rt1}{STAR}"), format!("{STAR}{STAR}"));
        assert_eq!(substitute("{Skull}"), SKULL);
        // Text with no tag, an unknown name and an open brace are left as written.
        assert!(matches!(substitute("no tags here"), Cow::Borrowed(_)));
        assert_eq!(substitute("{rt9} {star"), "{rt9} {star");
        assert_eq!(substitute("{a very long name}"), "{a very long name}");
        assert_eq!(event_text(ADDON, "{skull}"), "{skull}");
        assert_eq!(event_text(0, "{skull}"), SKULL);
    }

    #[test]
    fn a_line_dense_with_tags_keeps_its_text_and_loses_icons() {
        let line = "{rt1}".repeat(60);
        let out = substitute(&line);
        assert!(out.len() < BUF);
        let icons = out.matches("|T").count();
        let literal = out.matches("{rt1}").count();
        assert_eq!(icons + literal, 60);
        assert!(icons > 0 && literal > 0);
    }
}
