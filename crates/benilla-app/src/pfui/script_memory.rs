//! The interface memory watch is off by default: `scriptMemory` registers at 48 MB, a budget of
//! 2006 that a present addon set passes while working correctly, and a state over it for 15 s
//! quits the client (`crate::ui_memory`). A value that still reads as the registered default
//! becomes 0, which switches the watch off and is saved; any other value is the user's choice
//! and stands, so restoring the watch means choosing a value other than the default.
//!
//! Follows ClassicAPI's `cvar/ScriptMemory.cpp`.

use bevy::prelude::*;

use crate::cvars::{CvarLoad, Cvars};

const CVAR_SCRIPT_MEMORY: &str = "scriptMemory";

/// Deviation: the default is lifted once, as the settings load, where the DLL lifts it at every
/// build of the glue screens, because the row is read-only in the world and so cannot return to
/// its default between two of them without a write from the glue's own dialog.
fn lift_default(mut cvars: ResMut<Cvars>) {
    // The row's default is the same on every locale.
    let untouched = cvars
        .get(CVAR_SCRIPT_MEMORY)
        .zip(crate::cvars::registered_default(CVAR_SCRIPT_MEMORY, 0))
        .is_some_and(|(value, default)| value == default);
    if untouched {
        cvars.set(CVAR_SCRIPT_MEMORY, "0");
    }
}

pub(super) fn register(app: &mut App) {
    app.add_systems(Startup, lift_default.after(CvarLoad));
}
