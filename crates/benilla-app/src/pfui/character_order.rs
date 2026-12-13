//! ClassicAPI's character list order (`charlist/Order.cpp`): the order `SaveCharacterOrder` saved
//! for a realm sorts the next character list before the roster loads, so every index-keyed path
//! (`GetCharacterInfo`, `SelectCharacter`, `EnterWorld`) sees it; characters with no saved slot
//! keep their wire order after the saved ones. `EnterWorld` also stores the character's GUID in
//! `lastCharacterGuid`, and the roster load points `lastCharacterIndex` at that GUID's sorted
//! position, so the last character survives a reorder.
//!
//! The file is Blizzard's `character-list-order.txt` layout: a `Version: 1` header, then one
//! `<realm> <guid> <slot>` line per character, the realm by name (it may hold spaces, so a line
//! parses from the right).
//! Deviation: the file lives in `benilla-config/`, one for every account, as the account-wide
//! files here do; the DLL keeps it in the account's `WTF` folder.

use std::path::PathBuf;

const FILE_NAME: &str = "character-list-order.txt";
const VERSION_LINE: &str = "Version: 1";
/// `lastCharacterGuid`, "Last character selected's guid".
pub(crate) const LAST_GUID_CVAR: &str = "lastCharacterGuid";

#[derive(Clone, Debug, PartialEq, Eq)]
struct Line {
    realm: String,
    guid: u64,
    slot: i64,
}

fn path() -> Option<PathBuf> {
    crate::local_state::home().map(|home| home.join(FILE_NAME))
}

/// `Guid::Parse`: `0x` and 8 or 16 hex digits; 0 is no GUID.
pub(crate) fn parse_guid(text: &str) -> Option<u64> {
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))?;
    if !matches!(hex.len(), 8 | 16) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(hex, 16).ok().filter(|&guid| guid != 0)
}

/// Every well-formed line; a header, a short line or a bad GUID or slot is skipped.
fn parse(contents: &str) -> Vec<Line> {
    contents
        .lines()
        .filter_map(|text| {
            let text = text.trim_end_matches(['\r', ' ']);
            if text.starts_with("Version:") {
                return None;
            }
            let (rest, slot) = text.rsplit_once(' ').filter(|(rest, _)| !rest.is_empty())?;
            let (realm, guid) = rest
                .rsplit_once(' ')
                .filter(|(realm, _)| !realm.is_empty())?;
            let slot = slot.parse::<i64>().ok().filter(|&slot| slot >= 1)?;
            Some(Line {
                realm: realm.to_string(),
                guid: parse_guid(guid)?,
                slot,
            })
        })
        .collect()
}

fn render(lines: &[Line]) -> String {
    let mut out = format!("{VERSION_LINE}\n");
    for line in lines {
        out.push_str(&format!(
            "{} 0x{:016X} {}\n",
            line.realm, line.guid, line.slot
        ));
    }
    out
}

fn read() -> Vec<Line> {
    path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map_or_else(Vec::new, |contents| parse(&contents))
}

/// `realm`'s saved order applied to `roster` in place: a stable sort by each GUID's slot, the
/// unsaved last. Idempotent, as the key is the slot and never the current order.
pub(crate) fn sort_roster<T>(roster: &mut [T], realm: &str, guid: impl Fn(&T) -> u64) {
    if realm.is_empty() || roster.len() < 2 {
        return;
    }
    let slots: std::collections::HashMap<u64, i64> = read()
        .into_iter()
        .filter(|line| line.realm == realm)
        .map(|line| (line.guid, line.slot))
        .collect();
    if slots.is_empty() {
        return;
    }
    roster.sort_by_key(|c| slots.get(&guid(c)).copied().unwrap_or(i64::MAX));
}

/// The position of the `lastCharacterGuid` character in the sorted roster, none for a GUID not
/// in it (deleted, another realm), which leaves the index to the engine's clamp.
pub(crate) fn last_index(last_guid: &str, guids: impl Iterator<Item = u64>) -> Option<usize> {
    let last = parse_guid(last_guid)?;
    guids.into_iter().position(|guid| guid == last)
}

/// `order`, the roster's GUIDs in display order, saved as `realm`'s lines; other realms keep
/// theirs.
pub(crate) fn save(realm: &str, order: &[u64]) {
    let Some(path) = path() else {
        return;
    };
    if realm.is_empty() {
        return;
    }
    let mut lines = read();
    lines.retain(|line| line.realm != realm);
    lines.extend(order.iter().enumerate().map(|(i, &guid)| Line {
        realm: realm.to_string(),
        guid,
        slot: i as i64 + 1,
    }));
    if let Err(error) = crate::local_state::write_atomic(&path, &render(&lines)) {
        bevy::log::warn!("character order: {}: {error}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_parses_from_the_right_and_bad_lines_are_skipped() {
        let lines = parse(
            "Version: 1\nTortoise WoW 0x0000000000000010 2\nshort 3\nRealm 0x10 1\nRealm 0x00000010 0\n",
        );
        assert_eq!(
            lines,
            vec![Line {
                realm: "Tortoise WoW".into(),
                guid: 0x10,
                slot: 2
            }]
        );
        assert_eq!(parse(&render(&lines)), lines);
    }

    #[test]
    fn the_last_guid_names_its_sorted_position() {
        assert_eq!(
            last_index("0x0000000000000003", [1u64, 3, 2].into_iter()),
            Some(1)
        );
        assert_eq!(last_index("", [1u64].into_iter()), None);
        assert_eq!(last_index("0x0000000000000009", [1u64].into_iter()), None);
    }
}
