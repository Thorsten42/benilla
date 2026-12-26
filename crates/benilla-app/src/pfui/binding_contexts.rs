//! The keys of ClassicAPI's context commands in the binding files: a set's file holds them as it
//! holds every command's, and the command's context, declared by a `Bindings.xml` read before the
//! sets are, tells its line apart (`benilla_ui::script`'s `pfui_host::binding_contexts`).
//!
//! Deviation: a set that comes from the server keeps one command for a key, the last its file
//! names, because it is turned into ours before the interface loads and so before any command has a
//! context; the DLL reads the server's file itself, after the interface's.
//!
//! Follows ClassicAPI's `bindings/Context.cpp` (`SetKey_h`, `SaveSet`).

use benilla_ui::script::keybind::KeyBinding;
use benilla_ui::script::UiScript;

use crate::bindings::store;

/// A set's lines, `(command, keys)` each.
type Lines = Vec<(String, Vec<String>)>;

/// Stored set `set` takes its file's context commands; the other lines come back.
pub(crate) fn seed(script: &mut UiScript, set: u32, mut lines: Lines) -> Lines {
    let own = script.take_context_bindings(&mut lines);
    script.seed_context_bindings(set, &own);
    lines
}

/// [`store::to_cache`] with the context commands' lines after the others', as the DLL writes them.
pub(crate) fn to_cache(script: &UiScript, mut lines: Lines, defaults: &[KeyBinding]) -> String {
    let own = script.take_context_bindings(&mut lines);
    let mut table = store::to_cache(&lines, defaults);
    for (key, command) in own {
        table.push_str(&format!("bind {key} {command}\r\n"));
    }
    table
}
