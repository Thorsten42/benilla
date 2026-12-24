//! ClassicAPI's modified clicks in the binding files: a set's `modifiedclick BINDING ACTION` lines,
//! after its keys, in the file the set is kept in (`benilla-config/bindings/`, [`crate::bindings`])
//! and in the account-data section beside it, the reference's `bindings-cache.wtf`. A build without
//! the layer passes the lines over, as 1.12's reader does.
//!
//! Follows ClassicAPI's `bindings/ModifiedClick.cpp` (`LoadSet_h`, `SaveSet_h`).

use std::path::PathBuf;

use benilla_ui::script::pfui_host::modified_clicks::file_lines;
use benilla_ui::script::UiScript;

/// Set `set`'s modified clicks from the file its keys were read from.
pub(crate) fn read(script: &mut UiScript, set: u32, path: &Option<PathBuf>) {
    let text = path
        .as_ref()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    script.seed_modified_clicks(set, &file_lines(&text));
}

/// Stored set `set`'s lines, each ended with `end`.
pub(crate) fn stored(script: &UiScript, set: u32, end: &str) -> String {
    text(&script.modified_click_lines(set), end)
}

/// The lines of one binding file's `text`, for its other form.
pub(crate) fn copied(file: &str, end: &str) -> String {
    text(&file_lines(file), end)
}

fn text(lines: &[(String, String)], end: &str) -> String {
    lines
        .iter()
        .map(|(binding, action)| format!("modifiedclick {binding} {action}{end}"))
        .collect()
}
