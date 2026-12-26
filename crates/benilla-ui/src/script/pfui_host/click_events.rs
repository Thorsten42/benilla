//! ClassicAPI's click scripts and `GetMouseButtonClicked()` (`frame/ClickEvents.cpp`).
//!
//! - `PreClick` and `PostClick`, a Button's scripts, run before and after the base click with the
//!   click's own argument ([`click`]): with or without an `OnClick`, and around a scripted click of
//!   a disabled button, whose `OnClick` does not run. A click of the same button from inside them
//!   runs `OnClick` alone. A double click runs neither.
//! - `down`, the value `OnClick`, `PreClick` and `PostClick` get after the button's name: true for
//!   the click of a press, false for a release's, and `Button:Click(name, down)`'s own argument.
//!   The click's caller records it ([`clicking`]); a click nobody recorded reads false.
//! - `upInside`, the value `OnMouseUp` gets after the button's name: whether the cursor is inside
//!   the frame's hit rect at the release.
//!
//!   Deviation: true for a release a script makes (`frame:MouseUp()`), where ClassicAPI asks the
//!   cursor, because such a release is a click on the frame's centre by ClassicAPI's own account,
//!   and a texture's already gets true.
//! - `GetMouseButtonClicked` names the mouse button that started the handler running now:
//!   `OnMouseDown`, `OnMouseUp`, `PreClick`, `OnClick`, `PostClick` or `OnDoubleClick`, on any
//!   frame, and the helpers it calls; nil at any other time. The name is "LeftButton",
//!   "MiddleButton", "RightButton", "Button4" or "Button5"; any other button argument reads
//!   "UNKNOWN". The handler fire marks it around the call ([`enter`]), restoring an outer
//!   handler's.
//!
//! Follows ClassicAPI's `frame/ClickEvents.cpp`.

use std::collections::HashSet;

use mlua::{Lua, Value};

use crate::script::Model;

/// What the running clicks and mouse handlers read; a VM without the layer has none.
#[derive(Default)]
struct Clicks {
    /// The innermost mouse handler's button.
    button: Option<String>,
    /// The innermost `OnMouseUp`'s frame, and whether the cursor is inside it.
    up: Option<(u32, bool)>,
    /// The frame a script releases a button on now, at its centre.
    centred: Option<u32>,
    /// The button a caller is about to click, and its `down`, until the click takes it.
    pending: Option<(u32, bool)>,
    /// The innermost click's button and its `down`.
    click: Option<(u32, bool)>,
    /// The buttons whose `PreClick` and `PostClick` are running.
    bracketing: HashSet<u32>,
}

const HANDLERS: [&str; 6] = [
    "OnMouseDown",
    "OnMouseUp",
    "PreClick",
    "OnClick",
    "PostClick",
    "OnDoubleClick",
];

const BUTTONS: [&str; 5] = [
    "LeftButton",
    "MiddleButton",
    "RightButton",
    "Button4",
    "Button5",
];

/// What the handler around this one had: its button and, for an `OnMouseUp`, its release.
struct Outer {
    button: Option<String>,
    up: Option<(u32, bool)>,
}

/// Restores the outer handler's button and release when the handler's call ends.
pub(crate) struct Mark<'a> {
    lua: &'a Lua,
    outer: Option<Outer>,
}

impl Drop for Mark<'_> {
    fn drop(&mut self) {
        if let Some(outer) = self.outer.take() {
            if let Some(mut clicks) = self.lua.app_data_mut::<Clicks>() {
                clicks.button = outer.button;
                clicks.up = outer.up;
            }
        }
    }
}

/// The button of the innermost mouse handler running (`CurrentButton`); none outside one.
pub(super) fn current_button(lua: &Lua) -> Option<String> {
    lua.app_data_ref::<Clicks>()
        .and_then(|clicks| clicks.button.clone())
}

/// Mark the button of a mouse or click handler of frame `id` about to run (`script`, its first
/// argument), for the length of the returned guard; any other handler marks nothing.
pub(crate) fn enter<'a>(lua: &'a Lua, id: u32, script: &str, first: Option<&Value>) -> Mark<'a> {
    let mut mark = Mark { lua, outer: None };
    if !HANDLERS.contains(&script) || lua.app_data_ref::<Clicks>().is_none() {
        return mark;
    }
    let name = match first {
        Some(Value::String(s)) => {
            let s = s.to_string_lossy();
            if BUTTONS.contains(&s.as_str()) {
                s
            } else {
                "UNKNOWN".to_string()
            }
        }
        _ => "LeftButton".to_string(),
    };
    let up = (script == "OnMouseUp").then(|| {
        let centred = lua
            .app_data_ref::<Clicks>()
            .is_some_and(|c| c.centred == Some(id));
        (id, centred || cursor_inside(lua, id))
    });
    let mut clicks = lua.app_data_mut::<Clicks>().expect("looked up above");
    let up = match up {
        Some(up) => clicks.up.replace(up),
        None => clicks.up,
    };
    let button = clicks.button.replace(name);
    mark.outer = Some(Outer { button, up });
    mark
}

/// Puts an outer scripted release back when this one ends.
pub(super) struct Centred<'a> {
    lua: &'a Lua,
    outer: Option<u32>,
}

/// A script releases a button on frame `id`, at its centre, until the guard drops.
pub(super) fn release_inside(lua: &Lua, id: u32) -> Centred<'_> {
    let outer = lua
        .app_data_mut::<Clicks>()
        .and_then(|mut clicks| clicks.centred.replace(id));
    Centred { lua, outer }
}

impl Drop for Centred<'_> {
    fn drop(&mut self) {
        if let Some(mut clicks) = self.lua.app_data_mut::<Clicks>() {
            clicks.centred = self.outer;
        }
    }
}

/// Whether the cursor is inside frame `id`'s hit rect (`0x76b020`).
fn cursor_inside(lua: &Lua, id: u32) -> bool {
    let model = lua.app_data_ref::<Model>().expect("model");
    let (x, y) = model.cursor_pos;
    model
        .id_to_frame
        .get(&id)
        .is_some_and(|&h| crate::script::pointer::frame_contains(&model, h, x, y))
}

/// `upInside`, for the `OnMouseUp` of frame `id` that is running.
pub(crate) fn up_inside(lua: &Lua, id: u32) -> Option<bool> {
    let up = lua.app_data_ref::<Clicks>()?.up;
    up.filter(|(of, _)| *of == id).map(|(_, inside)| inside)
}

/// `down`, for a click script of button `id` while its click runs.
pub(crate) fn down(lua: &Lua, id: u32) -> Option<bool> {
    let click = lua.app_data_ref::<Clicks>()?.click;
    click.filter(|(of, _)| *of == id).map(|(_, down)| down)
}

/// The caller is about to click button `id`, for a press (`down`) or a release.
pub(crate) fn clicking(lua: &Lua, id: u32, down: bool) {
    if let Some(mut clicks) = lua.app_data_mut::<Clicks>() {
        clicks.pending = Some((id, down));
    }
}

/// The base click of button `id` (`0x779540`, [`crate::script::button::base_click`]) between its
/// `PreClick` and `PostClick`; `enabled` is the button's state as the click began.
pub(crate) fn click(lua: &Lua, id: u32, button: &str, enabled: bool) {
    let listens = {
        let model = lua.app_data_ref::<Model>().expect("model");
        let scripts = model
            .id_to_frame
            .get(&id)
            .and_then(|h| model.scripts.get(h));
        scripts.is_some_and(|s| s.contains("PreClick") || s.contains("PostClick"))
    };
    let (outer, bracket) = {
        let Some(mut clicks) = lua.app_data_mut::<Clicks>() else {
            return crate::script::button::base_click(lua, id, button, enabled);
        };
        let down = clicks.pending.take().is_some_and(|(of, d)| of == id && d);
        let bracket = listens && clicks.bracketing.insert(id);
        (clicks.click.replace((id, down)), bracket)
    };
    if bracket {
        run(lua, id, "PreClick", button);
        // The base click reads the state `PreClick` left (`0x779552`).
        let enabled = crate::script::button::click_enabled(lua, id);
        crate::script::button::base_click(lua, id, button, enabled);
        run(lua, id, "PostClick", button);
    } else {
        crate::script::button::base_click(lua, id, button, enabled);
    }
    let mut clicks = lua.app_data_mut::<Clicks>().expect("taken above");
    clicks.click = outer;
    if bracket {
        clicks.bracketing.remove(&id);
    }
}

fn run(lua: &Lua, id: u32, script: &str, button: &str) {
    let fired = lua.create_string(button).and_then(|name| {
        crate::script::event::fire_widget_handler(lua, id, script, vec![Value::String(name)])
    });
    if let Err(e) = fired {
        lua.app_data_mut::<Model>()
            .expect("model")
            .record_lua_error(&e);
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Clicks::default());
    lua.globals().set(
        "GetMouseButtonClicked",
        lua.create_function(|lua, ()| Ok(current_button(lua)))?,
    )?;
    Ok(())
}
