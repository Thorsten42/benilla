//! Mouse input on textures and font strings, as the 3.80.2 client has it: `region:EnableMouse`,
//! `EnableMouseMotion` / `SetMouseMotionEnabled`, `SetMouseClickEnabled`, `EnableMouseWheel`,
//! their getters, `SetPropagateMouseMotion`, `SetPropagateMouseClicks` and
//! `SetPassThroughButtons`; and the region scripts' engine half (`benilla-pfui`'s
//! `region_scripts.lua` keeps the handlers).
//!
//! A region with input is a hit candidate of its own beside the frames, in one order with them
//! ([`super::pointer_order`]): the hover takes it ([`super::motion_focus`]), with
//! `OnEnter(self, motion)` and `OnLeave(self, motion)`; a press does ([`super::mouse_press`]), with
//! `OnMouseDown(self, button)` and `OnMouseUp(self, button, upInside)`; and a notch is offered to
//! a wheel-enabled region with an `OnMouseWheel` script, `OnMouseWheel(self, delta)`.
//!
//! A region takes input only while it draws: whatever starts or stops it (its own Show, Hide and
//! SetParent, its owner's show walk, a button's state, a nameplate) runs its `OnShow` / `OnHide`
//! and takes it out of the hover and the press; nothing runs while the owner loads.
//!
//! Deviation: a region the engine itself shows or hides is told before the next handler runs, or at
//! the end of the frame, where the DLL tells it inside the engine's call, because the engine's
//! state changes are made with the interface's model held, where no script can run.
//!
//! The setters read the engine's loose flag with none meaning false; the propagate setters
//! require theirs; `SetPassThroughButtons` takes button names only. `IsMouseEnabled` answers a
//! boolean, motion and clicks both on.
//!
//! Follows ClassicAPI's `frame/RegionInput.cpp`, `frame/RegionScripts.cpp`,
//! `frame/RegionVisibility.cpp`.

use std::collections::{HashMap, HashSet};

use mlua::{Function, Lua, MultiValue, Table, Value};

use super::pointer_order::{frame_key, region_key, Key, Target};
use super::{addon_times, motion_focus, mouse_input, mouse_press};
use crate::script::region::region_handle_of;
use crate::script::Model;
use crate::widget::{FrameHandle, RegionHandle, RegionKind};

/// Registry key of the `handlerOf(region, script)` that `region_scripts.lua` returns: the handler,
/// or nil.
pub const REGION_SCRIPTS: &str = "benilla.pfui.region_scripts";

/// A region's input, blank for one that takes none.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct State {
    pub motion: bool,
    pub click: bool,
    pub wheel: bool,
    pub propagates_motion: bool,
    pub propagates_clicks: bool,
    /// The buttons it lets through, as a mask ([`mouse_input::bit`]).
    pub pass: u8,
}

impl State {
    fn blank(&self) -> bool {
        *self == State::default()
    }
}

/// The regions with input.
#[derive(Default)]
struct Regions(HashMap<RegionHandle, State>);

/// The regions told when they start or stop drawing, those with input or an `OnShow` or `OnHide`,
/// in the [`Model`], where a region's shown bit is written.
#[derive(Clone, Default)]
pub(crate) struct Watch {
    input: HashSet<RegionHandle>,
    scripted: HashSet<RegionHandle>,
    /// The changes the next [`report`] tells, each with the new state.
    pub(crate) owed: Vec<(RegionHandle, bool)>,
}

impl Watch {
    /// Whether region `rh` is told.
    pub(crate) fn follows(&self, rh: RegionHandle) -> bool {
        self.input.contains(&rh) || self.scripted.contains(&rh)
    }

    fn idle(&self) -> bool {
        self.input.is_empty() && self.scripted.is_empty()
    }
}

/// Region `rh`'s input.
pub(super) fn of(lua: &Lua, rh: RegionHandle) -> State {
    lua.app_data_ref::<Regions>()
        .and_then(|regions| regions.0.get(&rh).copied())
        .unwrap_or_default()
}

/// Whether no region takes any.
pub(super) fn idle(lua: &Lua) -> bool {
    lua.app_data_ref::<Regions>()
        .is_none_or(|regions| regions.0.is_empty())
}

/// Region `rh`'s wrapper and its handler for `script`, when it has one: a region Lua never touched
/// has no wrapper and so none, and a VM without the extension keeps none. Mints nothing.
fn scripted(lua: &Lua, rh: RegionHandle, script: &str) -> mlua::Result<Option<(Table, Function)>> {
    let Some(id) = lua
        .app_data_ref::<Model>()
        .expect("model")
        .region_to_id
        .get(&rh)
        .copied()
    else {
        return Ok(None);
    };
    let Some(handler_of) = lua.named_registry_value::<Option<Function>>(REGION_SCRIPTS)? else {
        return Ok(None);
    };
    let wrappers: Table = lua.named_registry_value(crate::script::REG_WRAPPERS)?;
    let Some(this) = wrappers.get::<Option<Table>>(id)? else {
        return Ok(None);
    };
    let handler = handler_of.call::<Option<Function>>((this.clone(), script))?;
    Ok(handler.map(|handler| (this, handler)))
}

/// Run `script` on region `rh` with its values, as a frame's script runs
/// ([`super::invoke_handler`]); whether it had a handler.
fn run(lua: &Lua, rh: RegionHandle, script: &str, values: Vec<Value>) -> bool {
    let (outcome, ran) = match scripted(lua, rh, script) {
        Ok(None) => return false,
        Ok(Some((this, handler))) => {
            let of = addon_times::Of::Region(rh);
            let run = super::invoke_handler(lua, of, this, &handler, false, values, None);
            (run, true)
        }
        Err(e) => (Err(e), false),
    };
    if let Err(e) = outcome {
        lua.app_data_mut::<Model>()
            .expect("model")
            .record_lua_error(&e);
    }
    ran
}

/// Whether region `rh` has a handler for `script`.
fn has(lua: &Lua, rh: RegionHandle, script: &str) -> bool {
    scripted(lua, rh, script).is_ok_and(|found| found.is_some())
}

/// Apply `next` to region `rh`: one that loses clicks leaves the press, one that loses motion
/// leaves the hover, one that gains motion is looked for at the next re-pick.
fn set(lua: &Lua, rh: RegionHandle, next: State) {
    let cur = of(lua, rh);
    {
        let Some(mut regions) = lua.app_data_mut::<Regions>() else {
            return;
        };
        let watch = &mut lua.app_data_mut::<Model>().expect("model").region_watch;
        if next.blank() {
            regions.0.remove(&rh);
            watch.input.remove(&rh);
        } else {
            regions.0.insert(rh, next);
            watch.input.insert(rh);
        }
    }
    if cur.click && !next.click {
        mouse_press::forget(lua, Target::Region(rh));
    }
    if cur.motion && !next.motion {
        motion_focus::remove(lua, Target::Region(rh));
    } else if !cur.motion && next.motion {
        mouse_input::repick(lua);
    }
}

/// `<Scripts>` in a region's XML turns its input on, unless a handler says
/// `autoEnableInput="false"`: OnEnter, OnLeave, OnMouseDown and OnMouseUp motion and clicks,
/// OnMouseWheel the wheel.
pub(crate) fn auto_enable(lua: &Lua, rh: RegionHandle, scripts: &[(String, bool)]) {
    let mut next = of(lua, rh);
    for (tag, enable) in scripts {
        if !enable {
            continue;
        }
        let is = |name: &str| tag.eq_ignore_ascii_case(name);
        if is("OnEnter") || is("OnLeave") || is("OnMouseDown") || is("OnMouseUp") {
            next.motion = true;
            next.click = true;
        } else if is("OnMouseWheel") {
            next.wheel = true;
        }
    }
    if next != of(lua, rh) {
        set(lua, rh, next);
    }
}

/// Run region `rh`'s `OnLoad`, after its XML.
pub(crate) fn run_on_load(lua: &Lua, rh: RegionHandle) {
    run(lua, rh, "OnLoad", Vec::new());
}

// ---- Visibility --------------------------------------------------------------------------------

/// Tell the regions that started or stopped drawing since the last call, in order
/// ([`Model::note_region_flip`]). One freed since hears nothing.
pub(crate) fn report(lua: &Lua) {
    loop {
        let flips = {
            let mut model = lua.app_data_mut::<Model>().expect("model");
            if model.region_watch.owed.is_empty() {
                return;
            }
            std::mem::take(&mut model.region_watch.owed)
        };
        for (rh, visible) in flips {
            let lives = {
                let model = lua.app_data_ref::<Model>().expect("model");
                model.arena.region(rh).is_some()
            };
            if lives {
                region_visibility(lua, rh, visible);
            }
        }
    }
}

/// Region `rh` started or stopped drawing: its `OnShow` / `OnHide`, not while its owner loads; then
/// a hidden one leaves the press and the hover (`OnLeave` with `motion` false).
fn region_visibility(lua: &Lua, rh: RegionHandle, visible: bool) {
    let loading = {
        let model = lua.app_data_ref::<Model>().expect("model");
        model
            .arena
            .region(rh)
            .and_then(|r| model.arena.frame(r.owner))
            .is_some_and(|f| f.load_window)
    };
    if !loading {
        let script = if visible { "OnShow" } else { "OnHide" };
        run(lua, rh, script, Vec::new());
    }
    if !visible {
        mouse_press::forget(lua, Target::Region(rh));
        motion_focus::remove(lua, Target::Region(rh));
    } else if of(lua, rh).motion {
        mouse_input::repick(lua);
    }
}

/// Frame `h`'s show or hide notify: each of its regions whose own shown bit is set starts or stops
/// drawing with it.
pub(crate) fn frame_visibility(lua: &Lua, h: FrameHandle, visible: bool) {
    let regions: Vec<RegionHandle> = {
        let model = lua.app_data_ref::<Model>().expect("model");
        if model.region_watch.idle() {
            return;
        }
        let Some(f) = model.arena.frame(h) else {
            return;
        };
        f.regions
            .iter()
            .copied()
            .filter(|&rh| model.region_watch.follows(rh))
            .filter(|&rh| {
                model.arena.region(rh).is_some_and(|r| {
                    !r.detached && matches!(r.kind, RegionKind::Texture | RegionKind::FontString)
                }) && model.region_data.get(&rh).is_none_or(|d| !d.hidden)
            })
            .collect()
    };
    for rh in regions {
        region_visibility(lua, rh, visible);
    }
}

// ---- The pointer -------------------------------------------------------------------------------

/// Whether region `rh` draws and its rect, every edge inside, holds `(x, y)`, through the scroll
/// clip of its owner.
fn hit(model: &Model, rh: RegionHandle, x: f32, y: f32) -> bool {
    if !model.region_draws(rh) {
        return false;
    }
    let Some(owner) = model.arena.region(rh).map(|r| r.owner) else {
        return false;
    };
    let Some(clip) = crate::script::clip::hit_clip(model, owner) else {
        return false;
    };
    model
        .region_rect(rh)
        .is_some_and(|r| crate::script::pointer::point_in_rect(r, x, y))
        && clip.is_none_or(|c| crate::script::pointer::point_in_rect(c, x, y))
}

/// The regions `takes` admits that are hit at the cursor `at`, top first with their keys.
pub(super) fn candidates(
    lua: &Lua,
    (x, y): (f32, f32),
    takes: impl Fn(&State) -> bool,
) -> Vec<(Key, RegionHandle)> {
    let Some(regions) = lua.app_data_ref::<Regions>() else {
        return Vec::new();
    };
    if regions.0.is_empty() {
        return Vec::new();
    }
    let model = lua.app_data_ref::<Model>().expect("model");
    let mut out: Vec<(Key, RegionHandle)> = regions
        .0
        .iter()
        .filter(|(_, s)| takes(s))
        .filter(|(&rh, _)| hit(&model, rh, x, y))
        .filter_map(|(&rh, _)| region_key(&model, rh).map(|k| (k, rh)))
        .collect();
    out.sort_by_key(|e| std::cmp::Reverse(e.0));
    out
}

/// Region `rh` joins or leaves the hover: `OnEnter(self, motion)` or `OnLeave(self, motion)`.
pub(super) fn motion(lua: &Lua, rh: RegionHandle, script: &str, motion: bool) {
    run(lua, rh, script, vec![Value::Boolean(motion)]);
}

/// A press of `button` on region `rh`, or with the cursor at `up` its release: `OnMouseDown(self,
/// button)`, `OnMouseUp(self, button, upInside)`.
pub(super) fn click(lua: &Lua, rh: RegionHandle, button: &str, up: Option<(f32, f32)>) {
    let name = lua
        .create_string(button)
        .map(Value::String)
        .unwrap_or(Value::Nil);
    match up {
        None => run(lua, rh, "OnMouseDown", vec![name]),
        Some((x, y)) => {
            let inside = hit(&lua.app_data_ref::<Model>().expect("model"), rh, x, y);
            run(lua, rh, "OnMouseUp", vec![name, Value::Boolean(inside)])
        }
    };
}

/// A press or release of `button` a script makes on region `rh`: `OnMouseDown(self, button)`,
/// `OnMouseUp(self, button, true)`.
pub(super) fn scripted_click(lua: &Lua, rh: RegionHandle, button: &str, down: bool) {
    let name = lua
        .create_string(button)
        .map(Value::String)
        .unwrap_or(Value::Nil);
    if down {
        run(lua, rh, "OnMouseDown", vec![name]);
    } else {
        run(lua, rh, "OnMouseUp", vec![name, Value::Boolean(true)]);
    }
}

/// The wheel regions under `(x, y)` with an `OnMouseWheel` handler, top first with their keys.
pub(crate) fn wheel_candidates(lua: &Lua, x: f32, y: f32) -> Vec<(Key, RegionHandle)> {
    candidates(lua, (x, y), |s| s.wheel)
        .into_iter()
        .filter(|&(_, rh)| has(lua, rh, "OnMouseWheel"))
        .collect()
}

/// Frame `h`'s place in the merged order, for the wheel walk.
pub(crate) fn frame_order_key(lua: &Lua, h: FrameHandle) -> Option<Key> {
    frame_key(&lua.app_data_ref::<Model>().expect("model"), h)
}

/// Offer a notch to region `rh`: `OnMouseWheel(self, delta)` with the notch's sign.
pub(crate) fn wheel(lua: &Lua, rh: RegionHandle, delta: f32) -> bool {
    let sign = if delta >= 0.0 { 1.0 } else { -1.0 };
    run(lua, rh, "OnMouseWheel", vec![Value::Number(sign)])
}

// ---- Lua ---------------------------------------------------------------------------------------

fn flag_setter(lua: &Lua, apply: fn(&mut State, bool)) -> mlua::Result<Function> {
    lua.create_function(move |lua, (this, args): (Table, MultiValue)| {
        let rh = region_handle_of(lua, &this)?;
        let mut next = of(lua, rh);
        apply(
            &mut next,
            crate::script::binding_abi::bool_or_default(args.front(), false),
        );
        set(lua, rh, next);
        Ok(())
    })
}

fn flag_getter(lua: &Lua, read: fn(&State) -> bool) -> mlua::Result<Function> {
    lua.create_function(move |lua, this: Table| {
        let rh = region_handle_of(lua, &this)?;
        Ok(read(&of(lua, rh)))
    })
}

fn propagate_setter(
    lua: &Lua,
    usage: &'static str,
    apply: fn(&mut State, bool),
) -> mlua::Result<Function> {
    lua.create_function(move |lua, (this, args): (Table, MultiValue)| {
        let rh = region_handle_of(lua, &this)?;
        let on = mouse_input::propagate_arg(&args, usage)?;
        let mut next = of(lua, rh);
        apply(&mut next, on);
        set(lua, rh, next);
        Ok(())
    })
}

/// `follow(region, on)` for `region_scripts.lua`: whether the region has an `OnShow` or `OnHide`. The
/// changes made before are told first, to the handlers there were.
pub fn follow(lua: &Lua) -> mlua::Result<Function> {
    lua.create_function(|lua, (this, on): (Table, bool)| {
        let rh = region_handle_of(lua, &this)?;
        report(lua);
        let scripted = &mut lua
            .app_data_mut::<Model>()
            .expect("model")
            .region_watch
            .scripted;
        if on {
            scripted.insert(rh);
        } else {
            scripted.remove(&rh);
        }
        Ok(())
    })
}

/// What a region's XML handler that does not compile leaves in its slot, for `region_scripts.lua`.
pub fn broken(lua: &Lua) -> mlua::Result<Function> {
    crate::script::object::broken_handler(lua)
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Regions::default());
    for registry in [
        super::super::REG_TEXTURE_METHODS,
        super::super::REG_FONTSTRING_METHODS,
    ] {
        let m: Table = lua.named_registry_value(registry)?;
        m.set(
            "EnableMouse",
            flag_setter(lua, |s, on| {
                s.motion = on;
                s.click = on;
            })?,
        )?;
        m.set("IsMouseEnabled", flag_getter(lua, |s| s.motion && s.click)?)?;
        m.set(
            "EnableMouseMotion",
            flag_setter(lua, |s, on| s.motion = on)?,
        )?;
        m.set(
            "SetMouseMotionEnabled",
            flag_setter(lua, |s, on| s.motion = on)?,
        )?;
        m.set("IsMouseMotionEnabled", flag_getter(lua, |s| s.motion)?)?;
        m.set(
            "SetMouseClickEnabled",
            flag_setter(lua, |s, on| s.click = on)?,
        )?;
        m.set("IsMouseClickEnabled", flag_getter(lua, |s| s.click)?)?;
        m.set("EnableMouseWheel", flag_setter(lua, |s, on| s.wheel = on)?)?;
        m.set("IsMouseWheelEnabled", flag_getter(lua, |s| s.wheel)?)?;
        m.set(
            "SetPropagateMouseMotion",
            propagate_setter(lua, mouse_input::PROPAGATE_MOTION, |s, on| {
                s.propagates_motion = on
            })?,
        )?;
        m.set(
            "CanPropagateMouseMotion",
            flag_getter(lua, |s| s.propagates_motion)?,
        )?;
        m.set(
            "SetPropagateMouseClicks",
            propagate_setter(lua, mouse_input::PROPAGATE_CLICKS, |s, on| {
                s.propagates_clicks = on
            })?,
        )?;
        m.set(
            "CanPropagateMouseClicks",
            flag_getter(lua, |s| s.propagates_clicks)?,
        )?;
        m.set(
            "SetPassThroughButtons",
            lua.create_function(|lua, (this, buttons): (Table, MultiValue)| {
                let rh = region_handle_of(lua, &this)?;
                let mask = mouse_input::pass_mask(buttons)?;
                let mut next = of(lua, rh);
                next.pass = mask;
                set(lua, rh, next);
                Ok(())
            })?,
        )?;
    }
    Ok(())
}
