//! Mouse input on textures and font strings, as the 3.80.2 client has it: `region:EnableMouse`,
//! `EnableMouseMotion` / `SetMouseMotionEnabled`, `SetMouseClickEnabled`, `EnableMouseWheel`,
//! their getters, `SetPropagateMouseMotion`, `SetPropagateMouseClicks`, `SetPassThroughButtons`
//! and `IsMouseMotionFocus`; and the region scripts' engine half (`benilla-pfui`'s
//! `region_scripts.lua` keeps the handlers).
//!
//! A region with input is a hit candidate of its own beside the frames: the hover, the press and
//! the wheel merge the regions under the cursor with the frame the engine's walk picked, by the
//! draw order key (strata, level, then a frame under every region of its level, then the region's
//! draw layer, a font string over a texture, and the region drawn later on top). The motion focus
//! is a list: each region above the hovered frame joins it while the one before it propagates
//! motion, and a region that does not propagate keeps the frame from the hover; a region that
//! joins runs `OnEnter(self, true)`, one that drops out `OnLeave(self, motion)`, `motion` false
//! when it was taken out (hidden, its motion turned off). A press goes the same way through the
//! click-enabled regions that do not let its button through: each runs `OnMouseDown(self,
//! button)` and its release `OnMouseUp(self, button, upInside)`. A notch is offered to a
//! wheel-enabled region with an `OnMouseWheel` script in the merged order, `OnMouseWheel(self,
//! delta)`.
//!
//! A region takes input only while it draws: its own Show and Hide and its owner's show walk run
//! its `OnShow` / `OnHide` and take it out of the hover and the press, as nothing runs while the
//! owner loads.
//!
//! The setters read the engine's loose flag with none meaning false; the propagate setters
//! require theirs; `SetPassThroughButtons` takes button names only. `IsMouseEnabled` answers a
//! boolean, motion and clicks both on.
//!
//! Deviation: textures of one level and layer are ordered by when they were made, not by their
//! device texture as the draw batches them; frames of one level by nothing (a region over a frame
//! of the same level always wins).
//!
//! Follows ClassicAPI's `frame/RegionInput.cpp`, `frame/RegionScripts.cpp`,
//! `frame/MotionFocus.cpp`.

use std::collections::HashMap;

use mlua::{Function, Lua, MultiValue, Table, Value};

use crate::script::region::region_handle_of;
use crate::script::Model;
use crate::widget::{FrameHandle, RegionHandle, RegionKind};

/// Registry key of the `run(region, script, ...)` and `has(region, script)` pair
/// `region_scripts.lua` returns, as a table.
pub const REGION_SCRIPTS: &str = "benilla.pfui.region_scripts";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct State {
    motion: bool,
    click: bool,
    wheel: bool,
    propagates_motion: bool,
    propagates_clicks: bool,
    pass: u8,
}

impl State {
    fn blank(&self) -> bool {
        *self == State::default()
    }
}

/// The regions with input, the motion focus top-first, and each held button's pressed regions
/// with whether one of them kept the press from the frames.
#[derive(Default)]
struct Regions {
    state: HashMap<RegionHandle, State>,
    focus: Vec<RegionHandle>,
    pressed: HashMap<String, (Vec<RegionHandle>, bool)>,
}

fn state(lua: &Lua, rh: RegionHandle) -> State {
    lua.app_data_ref::<Regions>()
        .and_then(|r| r.state.get(&rh).copied())
        .unwrap_or_default()
}

/// Region `rh`'s wrapper and the script pair, when both exist: a region Lua never touched has
/// no wrapper and so no handler, and a VM without the extension has no pair. Mints nothing.
fn scripted(lua: &Lua, rh: RegionHandle) -> mlua::Result<Option<(Table, Table)>> {
    let Some(id) = lua
        .app_data_ref::<Model>()
        .expect("model")
        .region_to_id
        .get(&rh)
        .copied()
    else {
        return Ok(None);
    };
    let Some(pair) = lua.named_registry_value::<Option<Table>>(REGION_SCRIPTS)? else {
        return Ok(None);
    };
    let wrappers: Table = lua.named_registry_value(crate::script::REG_WRAPPERS)?;
    Ok(wrappers.get::<Option<Table>>(id)?.map(|this| (this, pair)))
}

/// Run `script` on region `rh` with up to two arguments; whether it had a handler.
fn run(lua: &Lua, rh: RegionHandle, script: &str, a1: Value, a2: Value) -> bool {
    let call = || -> mlua::Result<bool> {
        let Some((this, pair)) = scripted(lua, rh)? else {
            return Ok(false);
        };
        let run: Function = pair.get("run")?;
        run.call::<bool>((this, script, a1, a2))
    };
    match call() {
        Ok(ran) => ran,
        Err(e) => {
            lua.app_data_mut::<Model>()
                .expect("model")
                .record_lua_error(&e);
            false
        }
    }
}

/// Whether region `rh` has a handler for `script`.
fn has(lua: &Lua, rh: RegionHandle, script: &str) -> bool {
    let ask = || -> mlua::Result<bool> {
        let Some((this, pair)) = scripted(lua, rh)? else {
            return Ok(false);
        };
        let has: Function = pair.get("has")?;
        has.call::<bool>((this, script))
    };
    ask().unwrap_or(false)
}

/// Take region `rh` out of every press it is in; it gets no `OnMouseUp`.
fn drop_press(lua: &Lua, rh: RegionHandle) {
    if let Some(mut regions) = lua.app_data_mut::<Regions>() {
        for (list, _) in regions.pressed.values_mut() {
            list.retain(|&r| r != rh);
        }
    }
}

/// Take region `rh` out of the motion focus: `OnLeave(self, false)`.
fn drop_focus(lua: &Lua, rh: RegionHandle) {
    let held = lua.app_data_mut::<Regions>().is_some_and(|mut regions| {
        let before = regions.focus.len();
        regions.focus.retain(|&r| r != rh);
        regions.focus.len() != before
    });
    if held {
        lua.app_data_mut::<Model>().expect("model").hover_repick = true;
        run(lua, rh, "OnLeave", Value::Boolean(false), Value::Nil);
    }
}

/// Apply `next` to region `rh`: one that loses clicks leaves the presses, one that loses motion
/// leaves the hover, one that gains motion is looked for at the next re-pick.
fn set(lua: &Lua, rh: RegionHandle, next: State) {
    let cur = state(lua, rh);
    {
        let Some(mut regions) = lua.app_data_mut::<Regions>() else {
            return;
        };
        if next.blank() {
            regions.state.remove(&rh);
        } else {
            regions.state.insert(rh, next);
        }
    }
    if cur.click && !next.click {
        drop_press(lua, rh);
    }
    if cur.motion && !next.motion {
        drop_focus(lua, rh);
    } else if !cur.motion && next.motion {
        lua.app_data_mut::<Model>().expect("model").hover_repick = true;
    }
}

/// `<Scripts>` in a region's XML turns its input on, unless a handler says
/// `autoEnableInput="false"`: OnEnter, OnLeave, OnMouseDown and OnMouseUp motion and clicks,
/// OnMouseWheel the wheel.
pub(crate) fn auto_enable(lua: &Lua, rh: RegionHandle, scripts: &[(String, bool)]) {
    let mut next = state(lua, rh);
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
    if next != state(lua, rh) {
        set(lua, rh, next);
    }
}

/// Run region `rh`'s `OnLoad`, after its XML.
pub(crate) fn run_on_load(lua: &Lua, rh: RegionHandle) {
    run(lua, rh, "OnLoad", Value::Nil, Value::Nil);
}

// ---- Visibility --------------------------------------------------------------------------------

/// Region `rh` started or stopped drawing: its `OnShow` / `OnHide`, and a hidden one leaves the
/// press and the hover. Nothing runs while its owner loads.
pub(crate) fn region_visibility(lua: &Lua, rh: RegionHandle, visible: bool) {
    if lua.app_data_ref::<Regions>().is_none() {
        return;
    }
    let loading = {
        let model = lua.app_data_ref::<Model>().expect("model");
        model
            .arena
            .region(rh)
            .and_then(|r| model.arena.frame(r.owner))
            .is_some_and(|f| f.load_window)
    };
    let s = state(lua, rh);
    if visible {
        if s.motion {
            lua.app_data_mut::<Model>().expect("model").hover_repick = true;
        }
    } else {
        drop_press(lua, rh);
        if s.motion {
            drop_focus(lua, rh);
        }
    }
    if !loading {
        let script = if visible { "OnShow" } else { "OnHide" };
        run(lua, rh, script, Value::Nil, Value::Nil);
    }
}

/// Frame `h`'s show or hide notify: each of its regions whose own shown bit is set starts or stops
/// drawing with it.
pub(crate) fn frame_visibility(lua: &Lua, h: FrameHandle, visible: bool) {
    if lua.app_data_ref::<Regions>().is_none() {
        return;
    }
    let regions: Vec<RegionHandle> = {
        let model = lua.app_data_ref::<Model>().expect("model");
        let Some(f) = model.arena.frame(h) else {
            return;
        };
        f.regions
            .iter()
            .copied()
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

/// The regions destroyed since: out of every list, with no script.
fn prune(lua: &Lua) {
    let model = lua.app_data_ref::<Model>().expect("model");
    if let Some(mut regions) = lua.app_data_mut::<Regions>() {
        let live = |rh: &RegionHandle| model.arena.region(*rh).is_some();
        regions.state.retain(|rh, _| live(rh));
        regions.focus.retain(live);
        for (list, _) in regions.pressed.values_mut() {
            list.retain(live);
        }
    }
}

/// The regions in the motion focus, top first, as their wrappers (`GetMouseFoci`).
pub(crate) fn focus_wrappers(lua: &Lua) -> mlua::Result<Vec<Table>> {
    let focus = lua
        .app_data_ref::<Regions>()
        .map(|r| r.focus.clone())
        .unwrap_or_default();
    let mut out = Vec::with_capacity(focus.len());
    for rh in focus {
        let id = lua.app_data_mut::<Model>().expect("model").region_id(rh);
        out.push(crate::script::region::region_wrapper(lua, id)?);
    }
    Ok(out)
}

// ---- Hit test and order ------------------------------------------------------------------------

/// The draw order key, higher on top: strata, level, 0 for a frame or the draw layer + 1 for a
/// region, a font string over a texture, then the region made later.
pub(crate) type Key = (u8, u16, u8, u8, u32);

fn frame_key(model: &Model, h: FrameHandle) -> Option<Key> {
    let f = model.arena.frame(h)?;
    Some((f.strata as u8, f.level, 0, 0, 0))
}

fn region_key(model: &Model, rh: RegionHandle) -> Option<Key> {
    let r = model.arena.region(rh)?;
    let f = model.arena.frame(r.owner)?;
    Some((
        f.strata as u8,
        f.level,
        r.draw_layer.index() + 1,
        u8::from(matches!(r.kind, RegionKind::FontString)),
        r.decl_seq,
    ))
}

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

/// The regions `takes` admits that are hit at `(x, y)`, top first.
fn candidates(
    lua: &Lua,
    x: f32,
    y: f32,
    takes: impl Fn(&State) -> bool,
) -> Vec<(Key, RegionHandle)> {
    let Some(regions) = lua.app_data_ref::<Regions>() else {
        return Vec::new();
    };
    if regions.state.is_empty() {
        return Vec::new();
    }
    let model = lua.app_data_ref::<Model>().expect("model");
    let mut out: Vec<(Key, RegionHandle)> = regions
        .state
        .iter()
        .filter(|(_, s)| takes(s))
        .filter(|(&rh, _)| hit(&model, rh, x, y))
        .filter_map(|(&rh, _)| region_key(&model, rh).map(|k| (k, rh)))
        .collect();
    out.sort_by_key(|e| std::cmp::Reverse(e.0));
    out
}

/// The regions above `frame` that take the event, top first, as far as each propagates, and
/// whether the last one kept it from the frame.
fn merged(
    lua: &Lua,
    found: Vec<(Key, RegionHandle)>,
    frame: Option<FrameHandle>,
    propagates: impl Fn(&State) -> bool,
) -> (Vec<RegionHandle>, bool) {
    let under = frame.and_then(|h| frame_key(&lua.app_data_ref::<Model>().expect("model"), h));
    let mut list = Vec::new();
    for (key, rh) in found {
        if under.is_some_and(|fk| key <= fk) {
            break;
        }
        list.push(rh);
        if !propagates(&state(lua, rh)) {
            return (list, true);
        }
    }
    (list, false)
}

// ---- The pointer -------------------------------------------------------------------------------

/// The hover pass's merge: the motion focus's regions for the cursor at `(x, y)` over `frame`, the
/// frame the engine's walk picked. The regions that drop out leave, the ones that join enter, each
/// top first. Answers the frame the engine hovers: none while a region keeps the motion from it.
pub(crate) fn hover(lua: &Lua, x: f32, y: f32, frame: Option<FrameHandle>) -> Option<FrameHandle> {
    let idle = lua
        .app_data_ref::<Regions>()
        .is_none_or(|r| r.state.is_empty() && r.focus.is_empty());
    if idle {
        return frame;
    }
    prune(lua);
    let found = candidates(lua, x, y, |s| s.motion);
    let (list, blocked) = merged(lua, found, frame, |s| s.propagates_motion);
    let old = {
        let mut regions = lua.app_data_mut::<Regions>().expect("installed");
        std::mem::replace(&mut regions.focus, list.clone())
    };
    for &rh in old.iter().filter(|rh| !list.contains(rh)) {
        run(lua, rh, "OnLeave", Value::Boolean(true), Value::Nil);
    }
    for &rh in list.iter().filter(|rh| !old.contains(rh)) {
        // A script may have taken it out meanwhile.
        let held = lua
            .app_data_ref::<Regions>()
            .is_some_and(|r| r.focus.contains(&rh));
        if held {
            run(lua, rh, "OnEnter", Value::Boolean(true), Value::Nil);
        }
    }
    if blocked {
        None
    } else {
        frame
    }
}

/// A press of `button` at `(x, y)` over `frame`: the click regions above it run `OnMouseDown`.
/// Answers whether one kept the press from the frame.
pub(crate) fn press(lua: &Lua, x: f32, y: f32, button: &str, frame: Option<FrameHandle>) -> bool {
    let bit = super::mouse_pass::bit(button).unwrap_or(0);
    let found = candidates(lua, x, y, |s| s.click && s.pass & bit == 0);
    let (list, blocked) = merged(lua, found, frame, |s| s.propagates_clicks);
    if list.is_empty() {
        return false;
    }
    lua.app_data_mut::<Regions>()
        .expect("installed")
        .pressed
        .insert(button.to_string(), (list.clone(), blocked));
    let name = lua
        .create_string(button)
        .map(Value::String)
        .unwrap_or(Value::Nil);
    for rh in list {
        run(lua, rh, "OnMouseDown", name.clone(), Value::Nil);
    }
    blocked
}

/// The release of `button` at `(x, y)`: each region its press went to runs `OnMouseUp(self,
/// button, upInside)`. Answers whether the press had been kept from the frames.
pub(crate) fn release(lua: &Lua, x: f32, y: f32, button: &str) -> bool {
    let Some((list, blocked)) = lua
        .app_data_mut::<Regions>()
        .and_then(|mut r| r.pressed.remove(button))
    else {
        return false;
    };
    let name = lua
        .create_string(button)
        .map(Value::String)
        .unwrap_or(Value::Nil);
    for rh in list {
        let inside = hit(&lua.app_data_ref::<Model>().expect("model"), rh, x, y);
        run(lua, rh, "OnMouseUp", name.clone(), Value::Boolean(inside));
    }
    blocked
}

/// The wheel regions under `(x, y)` with an `OnMouseWheel` handler, top first with their keys.
pub(crate) fn wheel_candidates(lua: &Lua, x: f32, y: f32) -> Vec<(Key, RegionHandle)> {
    candidates(lua, x, y, |s| s.wheel)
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
    run(lua, rh, "OnMouseWheel", Value::Number(sign), Value::Nil)
}

// ---- Lua ---------------------------------------------------------------------------------------

fn flag_setter(lua: &Lua, apply: fn(&mut State, bool)) -> mlua::Result<Function> {
    lua.create_function(move |lua, (this, args): (Table, MultiValue)| {
        let rh = region_handle_of(lua, &this)?;
        let mut next = state(lua, rh);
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
        Ok(read(&state(lua, rh)))
    })
}

fn propagate_setter(
    lua: &Lua,
    usage: &'static str,
    apply: fn(&mut State, bool),
) -> mlua::Result<Function> {
    lua.create_function(move |lua, (this, args): (Table, MultiValue)| {
        let rh = region_handle_of(lua, &this)?;
        if matches!(args.front(), None | Some(Value::Nil)) {
            return Err(mlua::Error::runtime(usage));
        }
        let mut next = state(lua, rh);
        apply(
            &mut next,
            crate::script::binding_abi::bool_or_default(args.front(), false),
        );
        set(lua, rh, next);
        Ok(())
    })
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
            propagate_setter(
                lua,
                "Usage: self:SetPropagateMouseMotion(propagate)",
                |s, on| s.propagates_motion = on,
            )?,
        )?;
        m.set(
            "CanPropagateMouseMotion",
            flag_getter(lua, |s| s.propagates_motion)?,
        )?;
        m.set(
            "SetPropagateMouseClicks",
            propagate_setter(
                lua,
                "Usage: self:SetPropagateMouseClicks(propagate)",
                |s, on| s.propagates_clicks = on,
            )?,
        )?;
        m.set(
            "CanPropagateMouseClicks",
            flag_getter(lua, |s| s.propagates_clicks)?,
        )?;
        m.set(
            "SetPassThroughButtons",
            lua.create_function(|lua, (this, buttons): (Table, MultiValue)| {
                let rh = region_handle_of(lua, &this)?;
                let mut mask = 0u8;
                for button in buttons {
                    let Value::String(name) = button else {
                        return Err(mlua::Error::runtime(
                            "Usage: self:SetPassThroughButtons([button1, ...])",
                        ));
                    };
                    mask |= super::mouse_pass::bit(&name.to_string_lossy()).unwrap_or(0);
                }
                let mut next = state(lua, rh);
                next.pass = mask;
                set(lua, rh, next);
                Ok(())
            })?,
        )?;
        m.set(
            "IsMouseMotionFocus",
            lua.create_function(|lua, this: Table| {
                let rh = region_handle_of(lua, &this)?;
                Ok(lua
                    .app_data_ref::<Regions>()
                    .is_some_and(|r| r.focus.contains(&rh)))
            })?,
        )?;
    }
    Ok(())
}
