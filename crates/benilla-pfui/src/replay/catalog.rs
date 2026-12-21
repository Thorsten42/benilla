//! The combat logs in the logs folder, and the encounters in one. A log is named by its file name
//! without ".txt" (`WoWCombatLog-111626_111246`); its movement file, when there is one, has the
//! same time in its name.
//!
//! Follows ClassicAPI's `replay/Catalog.cpp`.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use super::line;

const COMBAT_PREFIX: &str = "WoWCombatLog-";
const MOVEMENT_PREFIX: &str = "WoWMovementLog-";

#[derive(Clone, Debug, PartialEq)]
pub struct Log {
    pub name: String,
    pub size: u64,
    /// Seconds since 1970.
    pub modified: i64,
    /// It has a movement file.
    pub movement: bool,
}

/// Whether `name` is a combat log's name, so a path built from it stays in the logs folder.
pub fn valid_name(name: &str) -> bool {
    name.len() > COMBAT_PREFIX.len()
        && name.starts_with(COMBAT_PREFIX)
        && name[COMBAT_PREFIX.len()..]
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

pub fn combat_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.txt"))
}

pub fn movement_path(dir: &Path, name: &str) -> PathBuf {
    let time = name.get(COMBAT_PREFIX.len()..).unwrap_or("");
    dir.join(format!("{MOVEMENT_PREFIX}{time}.txt"))
}

/// The file's size now, 0 when it is missing.
pub fn size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

/// The combat logs, newest first.
pub fn list(dir: &Path) -> Vec<Log> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut logs: Vec<Log> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            if meta.is_dir() {
                return None;
            }
            let file = entry.file_name().into_string().ok()?;
            let name = file.strip_suffix(".txt")?;
            if !valid_name(name) {
                return None;
            }
            let modified = meta
                .modified()
                .ok()
                .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
            Some(Log {
                name: name.to_string(),
                size: meta.len(),
                modified,
                movement: size(&movement_path(dir, name)) != 0,
            })
        })
        .collect();
    logs.sort_by_key(|log| std::cmp::Reverse(log.modified));
    logs
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Encounter {
    pub id: i32,
    pub name: String,
    pub difficulty: i32,
    pub group_size: i32,
    pub map: i32,
    /// `ENCOUNTER_END`'s 1 or 0; -1 when the log has no end.
    pub success: i32,
    /// Stamps, as [`line::stamp`] gives them.
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Index {
    /// The file was read.
    pub ok: bool,
    /// The size it was read at.
    pub size: u64,
    /// Its first and last stamps.
    pub first_ms: i64,
    pub last_ms: i64,
    pub encounters: Vec<Encounter>,
}

/// Reads a log for its encounters: each `ENCOUNTER_START` to its `ENCOUNTER_END`, or to the log's
/// next header or its last line when it has none. Worker thread safe.
pub fn build(dir: &Path, name: &str) -> Index {
    let path = combat_path(dir, name);
    let mut index = Index {
        size: size(&path),
        ..Index::default()
    };
    // The encounter without its end yet, by its place in `encounters`.
    let mut open: Option<usize> = None;
    let mut previous_ms = 0i64;
    let close = |encounters: &mut Vec<Encounter>, open: &mut Option<usize>, end_ms: i64| {
        if let Some(i) = open.take() {
            encounters[i].end_ms = end_ms;
        }
    };
    let ok = line::for_each(&path, |text| {
        let Some((ms, body)) = line::stamp(text) else {
            return true;
        };
        if index.first_ms == 0 {
            index.first_ms = ms;
        }
        index.last_ms = ms;
        // Only the lines below matter; most lines are combat.
        let first = body.as_bytes().first().copied();
        if first != Some(b'E') && first != Some(b'C') {
            previous_ms = ms;
            return true;
        }
        if line::is(body, "ENCOUNTER_START") {
            close(&mut index.encounters, &mut open, previous_ms);
            let f = line::Fields::new(body);
            index.encounters.push(Encounter {
                id: f.int(1),
                name: f.text(2),
                difficulty: f.int(3),
                group_size: f.int(4),
                map: f.int(5),
                success: -1,
                start_ms: ms,
                end_ms: 0,
            });
            open = Some(index.encounters.len() - 1);
        } else if line::is(body, "ENCOUNTER_END") {
            let f = line::Fields::new(body);
            if let Some(i) = open {
                if index.encounters[i].id == f.int(1) {
                    index.encounters[i].success = f.int(5);
                    close(&mut index.encounters, &mut open, ms);
                }
            }
        } else if line::is(body, "COMBAT_LOG_VERSION") {
            close(&mut index.encounters, &mut open, previous_ms);
        }
        previous_ms = ms;
        true
    });
    index.ok = ok;
    let last = index.last_ms;
    close(&mut index.encounters, &mut open, last);
    index
}
