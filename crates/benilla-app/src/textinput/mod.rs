//! The host half of text input: [`keymap`] maps chords per OS and [`clipboard`] holds the OS
//! pasteboard, under the EditBoxes' own dispatcher (`ui_script::input`), which fires Lua handlers.

use bevy::prelude::*;
use bevy::window::{PrimaryWindow, RawHandleWrapper};

pub(crate) mod clipboard;
pub(crate) mod keymap;

pub(crate) use clipboard::{wayland_display, HostClipboard};

/// Adds the process-wide OS pasteboard.
pub(crate) struct TextInputPlugin;

impl Plugin for TextInputPlugin {
    fn build(&self, app: &mut App) {
        // Held for the whole run: on X11 dropping the handle clears the clipboard. `NonSend`: no
        // backend is `Sync`, and NSPasteboard is main-thread-only.
        app.init_non_send_resource::<HostClipboard>();
        app.add_observer(open_for_window);
    }
}

/// Opens the pasteboard as the primary window gets its handle, ahead of the window's focus. A
/// Wayland connection opened by the first Ctrl+C has seen no key press yet, so smithay-clipboard
/// drops that copy with no error; and Mutter offers the selection only to a data device that was
/// there when the window took the focus, so every paste would read an empty one.
fn open_for_window(
    added: On<Add, RawHandleWrapper>,
    windows: Query<&RawHandleWrapper, With<PrimaryWindow>>,
    mut clipboard: NonSendMut<HostClipboard>,
) {
    if let Some(display) = wayland_display(windows.get(added.entity).ok()) {
        clipboard.open(display);
    }
}
