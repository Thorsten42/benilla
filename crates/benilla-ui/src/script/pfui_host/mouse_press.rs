//! A press in a ClassicAPI client. It goes to the top object under the cursor that takes its
//! button, a frame or a region with clicks on ([`super::pointer_order`]), one that lets the button
//! through (`SetPassThroughButtons`) passed over, and on to the next one while the last one taken
//! propagates clicks (`SetPropagateMouseClicks(true)`). Each gets the press and then the release,
//! top first.
//!
//! A frame that comes first takes the press as the engine gives it one: the raise, its title
//! region, the capture and its press slot. The further ones run their press and release slots
//! alone, so a Button among them clicks and an EditBox takes the focus. Each arms a drag of its own,
//! which starts at the hover pass and whose release runs its `OnDragStop` and no `OnMouseUp`. The
//! world frame among them runs its binding ([`PointerTarget::World`]).
//!
//! A region that comes first keeps the press from the engine: it runs `OnMouseDown(self, button)`,
//! any other button goes to it while one is held, and a release runs `OnMouseUp(self, button,
//! upInside)`.
//!
//! What leaves the press gets no release: a frame out of the mouse index or with its clicks turned
//! off, a region hidden or with its clicks turned off. A press while a button is held goes to the
//! frame already pressed, as the engine routes it, and to the ones its press went on to.
//!
//! `GLOBAL_REGION_MOUSE_DOWN(region, button)` and `GLOBAL_REGION_MOUSE_UP` name what a press or a
//! release goes to first, before its script runs, nil for the world and for nothing; one the engine
//! takes ahead of its target (a layout or title drag, the cursor's own, freelook) tells nothing.
//!
//! Deviation: once the first frame has left the press the further ones still get their release,
//! because the DLL's goes with the frame, which leaves a Button among them pushed and a drag armed
//! with no button held.
//!
//! Deviation: of two sliders, or two colour wheels, in one press the upper one alone follows the
//! cursor, because the engine's state here holds one of each.
//!
//! Follows ClassicAPI's `frame/MouseInput.cpp`, `frame/MotionFocus.cpp`.

use std::cell::Cell;

use mlua::{AppDataRef, AppDataRefMut, Lua, Value};

use super::pointer_order::{takes_point, walk, Target};
use super::{click_events, input_flags, motion_focus, mouse_input, region_input, slider_pages};
use crate::script::cursor::{self, DragGesture};
use crate::script::pointer::{frame_contains, is_world_handle, PointerTarget};
use crate::script::{button, colorselect, editbox, event, protected, slider};
use crate::script::{Model, UiScript};
use crate::widget::{ButtonState, FrameHandle};

const LEFT: &str = "LeftButton";

/// The press whose release is outstanding.
#[derive(Default)]
struct Press {
    /// What it went to first. A region that has left it is none; a frame stays, and is `lost`.
    first: Option<Target>,
    lost: bool,
    /// A region took it, so no frame holds the capture.
    region: bool,
    /// What it went on to, top first, and the drags of the frames among them.
    further: Vec<Target>,
    drags: Vec<DragGesture>,
    /// A frame-first walk on its way to the engine's dispatch.
    pending: Option<(FrameHandle, Vec<Target>)>,
}

/// Where [`UiScript::route_press`] sent a press.
pub(crate) enum Route {
    /// On, to the engine's press of this frame, or of nothing.
    Engine(Option<FrameHandle>),
    /// A region took it.
    Taken(PointerTarget),
}

/// Whether a region holds the press, which then counts as a pressed frame for the engine's hook.
pub(crate) fn region_holds(lua: &Lua) -> bool {
    lua.app_data_ref::<Press>()
        .is_some_and(|press| press.region)
}

fn further(lua: &Lua) -> Vec<Target> {
    lua.app_data_ref::<Press>()
        .map(|press| press.further.clone())
        .unwrap_or_default()
}

/// The click walk for a press of `button` at `at`, `None` while the engine's own pick stands.
///
/// While a frame is moving the hover pass does not run, and the engine's target is the frame it
/// left hovered: what it hovered is hit, and a frame with motion above that was missed.
fn targets(lua: &Lua, at: (f32, f32), button: &str) -> Option<Vec<Target>> {
    let bit = mouse_input::bit(button).unwrap_or(0);
    if mouse_input::idle(lua) && region_input::idle(lua) {
        return None;
    }
    let regions =
        region_input::candidates(lua, at, |region| region.click && region.pass & bit == 0);
    let model = lua.app_data_ref::<Model>().expect("model");
    let left_hovered = model.moving.is_some().then_some(model.mouseover);
    let passed = Cell::new(false);
    let hit = |h: FrameHandle| {
        let Some(hovered) = left_hovered else {
            return takes_point(lua, &model, h, at);
        };
        if hovered.is_none_or(|first| first == h) {
            passed.set(true);
        }
        motion_focus::holds(lua, Target::Frame(h))
            || (passed.get() || mouse_input::of(lua, h).motion_off)
                && takes_point(lua, &model, h, at)
    };
    Some(walk(
        &model,
        |h| {
            model.arena.is_mouse_enabled(h) && {
                let hit = hit(h);
                hit && mouse_input::of(lua, h).takes_click(bit)
            }
        },
        regions,
        |object| match object {
            Target::Frame(h) => mouse_input::of(lua, h).propagates_clicks(),
            Target::Region(rh) => region_input::of(lua, rh).propagates_clicks,
        },
    ))
}

/// `object` leaves the press: no release reaches it.
pub(super) fn forget(lua: &Lua, object: Target) {
    let Some(mut press) = lua.app_data_mut::<Press>() else {
        return;
    };
    press.further.retain(|&held| held != object);
    if let Some((_, further)) = &mut press.pending {
        further.retain(|&held| held != object);
    }
    if let Target::Frame(h) = object {
        press.drags.retain(|gesture| gesture.source != h);
    }
    if press.first == Some(object) {
        match object {
            Target::Region(_) => press.first = None,
            Target::Frame(_) => press.lost = true,
        }
    }
}

/// Frame `h` has its clicks turned off: it leaves the press, and the capture if it holds it.
pub(super) fn cancel(lua: &Lua, h: FrameHandle) {
    forget(lua, Target::Frame(h));
    let mut model = lua.app_data_mut::<Model>().expect("model");
    crate::script::visibility::drop_capture(&mut model, h);
}

/// Frame `h`'s armed or started drag is dropped, whichever state holds it.
pub(super) fn disarm(lua: &Lua, h: FrameHandle) {
    if let Some(mut press) = lua.app_data_mut::<Press>() {
        press.drags.retain(|gesture| gesture.source != h);
    }
    let mut model = lua.app_data_mut::<Model>().expect("model");
    if model.drag.as_ref().is_some_and(|drag| drag.source == h) {
        model.drag = None;
    }
}

pub(crate) fn install(lua: &Lua) {
    lua.set_app_data(Press::default());
}

fn model_ref(lua: &Lua) -> AppDataRef<'_, Model> {
    lua.app_data_ref::<Model>().expect("model")
}

fn model_mut(lua: &Lua) -> AppDataRefMut<'_, Model> {
    lua.app_data_mut::<Model>().expect("model")
}

fn fire_slot(lua: &Lua, id: u32, script: &str, args: Vec<Value>) {
    if let Err(e) = event::fire_widget_handler(lua, id, script, args) {
        model_mut(lua).record_lua_error(&e);
    }
}

fn button_name(lua: &Lua, button: &str) -> Value {
    match lua.create_string(button) {
        Ok(name) => Value::String(name),
        Err(e) => {
            model_mut(lua).record_lua_error(&e);
            Value::Nil
        }
    }
}

/// `GLOBAL_REGION_MOUSE_DOWN` or `GLOBAL_REGION_MOUSE_UP` for a press or release of `button` that
/// goes to `object`.
fn region_mouse(lua: &Lua, object: Option<Target>, button: &str, down: bool) {
    let event = if down {
        "GLOBAL_REGION_MOUSE_DOWN"
    } else {
        "GLOBAL_REGION_MOUSE_UP"
    };
    let object = object.filter(
        |&object| !matches!(object, Target::Frame(h) if is_world_handle(&model_ref(lua), h)),
    );
    let region = match object.map(|object| motion_focus::wrapper(lua, object)) {
        Some(Ok(Some(region))) => Value::Table(region),
        Some(Err(e)) => return model_mut(lua).record_lua_error(&e),
        Some(Ok(None)) | None => Value::Nil,
    };
    super::fire_pfui_values(lua, event, vec![region, button_name(lua, button)]);
}

/// The engine releases `button` on `frame`, or on nothing.
pub(in crate::script) fn released(lua: &Lua, frame: Option<FrameHandle>, button: &str) {
    region_mouse(lua, frame.map(Target::Frame), button, false);
}

/// Run `f` with frame `h`'s own drag in the engine's one place for it.
fn with_gesture<R>(lua: &Lua, h: FrameHandle, f: impl FnOnce(&mut Model) -> R) -> R {
    let own = lua.app_data_mut::<Press>().and_then(|mut press| {
        let at = press.drags.iter().position(|gesture| gesture.source == h)?;
        Some(press.drags.remove(at))
    });
    let (answer, own) = {
        let mut model = model_mut(lua);
        let engine = std::mem::replace(&mut model.drag, own);
        let answer = f(&mut model);
        (answer, std::mem::replace(&mut model.drag, engine))
    };
    if let Some(mut press) = lua.app_data_mut::<Press>() {
        press.drags.extend(own);
    }
    answer
}

/// A press slot past its drag arm, on frame `h`: what a slider or a colour wheel jumps to, the
/// `OnMouseDown`, an EditBox's focus, a Button's Down click and its pushed art.
fn press_parts(lua: &Lua, h: FrameHandle, (x, y): (f32, f32), button: &str) {
    let left = button == LEFT;
    let (id, runs, inside, clicks, jump, color) = {
        let mut model = model_mut(lua);
        let Some(id) = model.frame_to_id.get(&h).copied() else {
            return;
        };
        let runs = input_flags::slot_takes(&model, h, button, true);
        let inside = runs
            && button::is_enabled(&model, h)
            && button::wants_press_visual(&model, h, button)
            && frame_contains(&model, h, x, y);
        let clicks = inside && button::wants_click(&model, h, &format!("{button}Down"));
        let jump = (left && model.slider_drag.is_none())
            .then(|| slider::begin_drag(&mut model, Some(h), x, y))
            .flatten();
        let color = (left && model.color_drag.is_none())
            .then(|| colorselect::begin_drag(&mut model, Some(h), x, y))
            .flatten();
        (id, runs, inside, clicks, jump, color)
    };
    if let Some((id, value)) = jump {
        let dragged = model_ref(lua).slider_drag.is_some();
        let _input = slider_pages::changing(lua, id, dragged);
        fire_slot(
            lua,
            id,
            "OnValueChanged",
            vec![Value::Number(f64::from(value))],
        );
    }
    if let Some((id, r, g, b)) = color {
        if let Err(e) = colorselect::fire_by_id(lua, id, r, g, b) {
            model_mut(lua).record_lua_error(&e);
        }
    }
    if runs {
        fire_slot(lua, id, "OnMouseDown", vec![button_name(lua, button)]);
    }
    if left {
        editbox::click(lua, id, x, y);
    }
    if clicks {
        let _click = protected::raise(lua, protected::Event::Click);
        click_events::clicking(lua, id, true);
        button::click_button(lua, id, button, false);
    }
    if inside {
        button::edge(&mut model_mut(lua), h, ButtonState::on_mouse_down);
    }
}

/// Frame `h`'s press slot (`vtbl+0x68`) as [`UiScript::mouse_button_to`] runs it on the frame it
/// presses, its parts in the same order.
fn press_slot(lua: &Lua, h: FrameHandle, at: (f32, f32), button: &str) {
    if input_flags::slot_takes(&model_ref(lua), h, button, true) {
        with_gesture(lua, h, |model| {
            cursor::press_drag(model, Some(h), button, at, false)
        });
    }
    press_parts(lua, h, at, button);
}

/// A release slot past its drag leg, on frame `h`: its `OnMouseUp` and a Button's click.
fn release_parts(lua: &Lua, h: FrameHandle, at: (f32, f32), button: &str) {
    let (id, runs, fires, now) = {
        let model = model_ref(lua);
        let Some(id) = model.frame_to_id.get(&h).copied() else {
            return;
        };
        (
            id,
            input_flags::slot_takes(&model, h, button, false),
            input_flags::fires_mouse_up(&model, h, button),
            model.now,
        )
    };
    let name = button_name(lua, button);
    if fires {
        fire_slot(lua, id, "OnMouseUp", vec![name.clone()]);
    }
    if runs {
        UiScript::release_slot(lua, h, button, at, now, &name);
    }
}

/// A press of `button` on frame `h` that a script makes, at the centre of its mouse rect. It arms
/// no drag, which only the pressed frame could start.
pub(super) fn scripted_press(lua: &Lua, h: FrameHandle, button: &str) {
    let at = centre(&model_ref(lua), h);
    press_parts(lua, h, at, button);
}

/// The release of a [`scripted_press`]: a drag of the frame's own that has started stops, as the
/// slot has it, else the `OnMouseUp` and the click.
pub(super) fn scripted_release(lua: &Lua, h: FrameHandle, button: &str) {
    let at = centre(&model_ref(lua), h);
    let drag = {
        let mut model = model_mut(lua);
        if model.slider_drag.as_ref().is_some_and(|d| d.slider == h) {
            slider::end_drag(&mut model);
        }
        if model.color_drag.as_ref().is_some_and(|d| d.frame == h) {
            colorselect::end_drag(&mut model);
        }
        let own = model.drag.as_ref().is_some_and(|d| d.source == h);
        (own && input_flags::slot_takes(&model, h, button, false))
            .then(|| cursor::take_drag(&mut model, button))
            .flatten()
    };
    if drag.is_some_and(|drag| drag.started) {
        return drag_released(lua, h);
    }
    let id = model_ref(lua).frame_to_id.get(&h).copied();
    let _inside = id.map(|id| click_events::release_inside(lua, id));
    release_parts(lua, h, at, button);
    if model_ref(lua).focused_editbox == Some(h) {
        editbox::drag_end(lua);
    }
}

/// The centre of frame `h`'s mouse rect.
fn centre(model: &Model, h: FrameHandle) -> (f32, f32) {
    model.frame_rect(h).map_or((0.0, 0.0), |r| {
        let r = crate::script::clip::hit_rect(model, h, r);
        ((r.left + r.right) * 0.5, (r.bottom + r.top) * 0.5)
    })
}

/// Frame `h`'s started drag ends: its `OnDragStop`, then the hovered frame's `OnReceiveDrag`.
fn drag_released(lua: &Lua, h: FrameHandle) {
    drag_stop(lua, h);
    if let Some(hovered) = motion_focus::hovered(lua) {
        fire_slot(lua, hovered, "OnReceiveDrag", Vec::new());
    }
}

/// `OnDragStop` on a drag's frame; one that died since the press runs nothing.
fn drag_stop(lua: &Lua, h: FrameHandle) {
    let id = {
        let model = model_ref(lua);
        let lives = model.arena.frame(h).is_some();
        lives.then(|| model.frame_to_id.get(&h).copied()).flatten()
    };
    if let Some(id) = id {
        fire_slot(lua, id, "OnDragStop", Vec::new());
    }
}

impl UiScript {
    /// Where a press of `button` at `at` goes, `target` the engine's own pick. One that a frame
    /// holds already stays the engine's.
    pub(in crate::script) fn route_press(
        &mut self,
        at: (f32, f32),
        button: &str,
        target: Option<FrameHandle>,
    ) -> Route {
        {
            let Some(mut press) = self.lua.app_data_mut::<Press>() else {
                return Route::Engine(target);
            };
            // Left by a press its first frame's title region took.
            press.pending = None;
        }
        let (captured, held) = {
            let model = self.model_ref();
            (
                model.mouse_capture.is_some(),
                !model.mouse_down_on.is_empty(),
            )
        };
        if captured {
            return Route::Engine(target);
        }
        if !held {
            self.abandon_press();
        }
        if region_holds(&self.lua) {
            return Route::Taken(self.press_region(at, button));
        }
        let Some(list) = targets(&self.lua, at, button) else {
            return Route::Engine(target);
        };
        let mut list = list.into_iter();
        let first = list.next();
        if let Some(Target::Frame(h)) = first {
            let mut press = self.lua.app_data_mut::<Press>().expect("installed");
            press.pending = Some((h, list.collect()));
            return Route::Engine(Some(h));
        }
        if first.is_none() {
            return Route::Engine(None);
        }
        self.lua.set_app_data(Press {
            first,
            region: true,
            further: list.collect(),
            ..Press::default()
        });
        Route::Taken(self.press_region(at, button))
    }

    /// A press of `button` on the region that holds the press and on what it went on to.
    fn press_region(&mut self, at: (f32, f32), button: &str) -> PointerTarget {
        {
            let mut model = self.model_mut();
            model.cursor_pos = at;
            // A held button with no frame to its name.
            model.mouse_down_on.insert(button.to_string(), None);
        }
        self.region_slot(button, None);
        if self.press_further(at, button) {
            PointerTarget::World
        } else {
            PointerTarget::Ui
        }
    }

    /// The first region's `OnMouseDown`, or with a cursor its `OnMouseUp`.
    fn region_slot(&mut self, button: &str, up: Option<(f32, f32)>) {
        let first = |lua: &Lua| lua.app_data_ref::<Press>().and_then(|press| press.first);
        region_mouse(&self.lua, first(&self.lua), button, up.is_none());
        // The event's handlers may have hidden it.
        if let Some(Target::Region(rh)) = first(&self.lua) {
            region_input::click(&self.lua, rh, button, up);
        }
    }

    /// The engine presses `button` on `frame`, or on nothing: what the walk went on to from there
    /// is the press's.
    pub(in crate::script) fn dispatch_press(&mut self, frame: Option<FrameHandle>, button: &str) {
        self.note_press(frame);
        region_mouse(&self.lua, frame.map(Target::Frame), button, true);
    }

    fn note_press(&mut self, frame: Option<FrameHandle>) {
        let Some(pending) = self
            .lua
            .app_data_mut::<Press>()
            .map(|mut press| press.pending.take())
        else {
            return;
        };
        let Some(frame) = frame else {
            return;
        };
        let first = Some(Target::Frame(frame));
        let further = match pending {
            Some((walked, further)) if walked == frame => further,
            _ => {
                let press = self.lua.app_data_ref::<Press>().expect("installed");
                // Another button on the frame already pressed.
                if press.first == first && !press.lost {
                    return;
                }
                Vec::new()
            }
        };
        self.abandon_press();
        self.lua.set_app_data(Press {
            first,
            further,
            ..Press::default()
        });
    }

    /// A press of `button` at `at` on each object past the first that is still in the press as its
    /// turn comes. Answers whether the world frame was one of them.
    pub(in crate::script) fn press_further(&mut self, at: (f32, f32), button: &str) -> bool {
        let mut world = false;
        for object in further(&self.lua) {
            if !further(&self.lua).contains(&object) {
                continue;
            }
            match object {
                Target::Region(rh) => region_input::click(&self.lua, rh, button, None),
                Target::Frame(h) => {
                    world |= is_world_handle(&self.model_ref(), h);
                    press_slot(&self.lua, h, at, button);
                }
            }
        }
        world
    }

    /// The release of `button` at `at` with a region holding the press; `None` with none.
    pub(in crate::script) fn release_region(
        &mut self,
        at: (f32, f32),
        button: &str,
    ) -> Option<PointerTarget> {
        if !region_holds(&self.lua) {
            return None;
        }
        {
            let mut model = self.model_mut();
            model.cursor_pos = at;
            model.mouse_down_on.remove(button);
            if button == LEFT {
                slider::end_drag(&mut model);
                colorselect::end_drag(&mut model);
            }
        }
        self.region_slot(button, Some(at));
        let world = self.releases(at, button);
        if button == LEFT {
            editbox::drag_end(&self.lua);
        }
        self.end_press();
        Some(if world {
            PointerTarget::World
        } else {
            PointerTarget::Ui
        })
    }

    /// The release of `button` at `at` on what its press went on to past the frame `released`, the
    /// engine's own release done. Answers where that went, `None` with nothing past it.
    pub(in crate::script) fn release_further(
        &mut self,
        at: (f32, f32),
        button: &str,
        released: Option<FrameHandle>,
    ) -> Option<PointerTarget> {
        let runs = self.lua.app_data_ref::<Press>().is_some_and(|press| {
            !press.further.is_empty()
                && (press.lost || released.is_some_and(|h| press.first == Some(Target::Frame(h))))
        });
        let world = runs && self.releases(at, button);
        self.end_press();
        runs.then_some(if world {
            PointerTarget::World
        } else {
            PointerTarget::Ui
        })
    }

    fn releases(&mut self, at: (f32, f32), button: &str) -> bool {
        let mut world = false;
        for object in further(&self.lua) {
            if !further(&self.lua).contains(&object) {
                continue;
            }
            match object {
                Target::Region(rh) => region_input::click(&self.lua, rh, button, Some(at)),
                Target::Frame(h) => {
                    world |= is_world_handle(&self.model_ref(), h);
                    further_release_slot(&self.lua, h, at, button);
                }
            }
        }
        world
    }

    /// The press is over once no button is held.
    fn end_press(&mut self) {
        if self.model_ref().mouse_down_on.is_empty() {
            self.lua.set_app_data(Press::default());
        }
    }

    /// A press that ends without its release, as a new one replaces it or the pointer left the
    /// window: a button of it comes back unpushed and a started drag stops, as the engine's own.
    pub(in crate::script) fn abandon_press(&mut self) {
        let Some(press) = self
            .lua
            .app_data_mut::<Press>()
            .map(|mut press| std::mem::take(&mut *press))
        else {
            return;
        };
        for object in press.further {
            if let Target::Frame(h) = object {
                button::edge(&mut self.model_mut(), h, ButtonState::on_mouse_up);
            }
        }
        for gesture in press.drags.into_iter().filter(|gesture| gesture.started) {
            self.fire_drag_stop(gesture.source);
        }
    }

    /// The hover pass asks each further frame as the engine asks its pressed one, so each may
    /// start its drag. Answers whether one did.
    pub(in crate::script) fn probe_further(&mut self, at: (f32, f32)) -> bool {
        let armed: Vec<FrameHandle> = self
            .lua
            .app_data_ref::<Press>()
            .map(|press| {
                let armed = press.drags.iter().filter(|gesture| !gesture.started);
                armed.map(|gesture| gesture.source).collect()
            })
            .unwrap_or_default();
        let mut ran = false;
        for h in armed {
            let start = with_gesture(&self.lua, h, |model| cursor::maybe_start_drag(model, at));
            if let Some((id, button)) = start {
                ran = true;
                let name = button_name(&self.lua, &button);
                fire_slot(&self.lua, id, "OnDragStart", vec![name]);
            }
        }
        ran
    }
}

/// Frame `h`'s release slot (`vtbl+0x6c`): a started drag stops on it and drops on the hovered
/// frame, else its `OnMouseUp` and a Button's click.
fn further_release_slot(lua: &Lua, h: FrameHandle, at: (f32, f32), button: &str) {
    let takes = input_flags::slot_takes(&model_ref(lua), h, button, false);
    let drag = takes
        .then(|| with_gesture(lua, h, |model| cursor::take_drag(model, button)))
        .flatten();
    if drag.is_some_and(|drag| drag.started) {
        return drag_released(lua, h);
    }
    if button == LEFT && is_world_handle(&model_ref(lua), h) {
        // The world's click drops what the cursor carries, as a release on the world alone.
        cursor::world_drop_click(lua, &mut model_mut(lua));
    }
    release_parts(lua, h, at, button);
}
