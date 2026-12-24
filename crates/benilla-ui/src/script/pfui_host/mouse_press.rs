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
//! Deviation: once the first frame has left the press the further ones still get their release,
//! because the DLL's goes with the frame, which leaves a Button among them pushed and a drag armed
//! with no button held.
//!
//! Deviation: of two sliders, or two colour wheels, in one press the upper one alone follows the
//! cursor, because the engine's state here holds one of each.
//!
//! Follows ClassicAPI's `frame/MouseInput.cpp`, `frame/MotionFocus.cpp`.

use std::cell::Cell;

use mlua::{Lua, Value};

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

impl UiScript {
    fn fire_slot(&mut self, id: u32, script: &str, args: Vec<Value>) {
        if let Err(e) = event::fire_widget_handler(&self.lua, id, script, args) {
            self.push_error(e);
        }
    }

    fn button_name(&mut self, button: &str) -> Value {
        match self.lua.create_string(button) {
            Ok(name) => Value::String(name),
            Err(e) => {
                self.push_error(e);
                Value::Nil
            }
        }
    }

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
        let first = self
            .lua
            .app_data_ref::<Press>()
            .and_then(|press| press.first);
        if let Some(Target::Region(rh)) = first {
            region_input::click(&self.lua, rh, button, up);
        }
    }

    /// The engine presses `frame`: what the walk went on to from there is the press's.
    pub(in crate::script) fn dispatch_press(&mut self, frame: Option<FrameHandle>) {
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
                    self.press_slot(h, at, button);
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
                    self.further_release_slot(h, at, button);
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
            let start = self.with_gesture(h, |model| cursor::maybe_start_drag(model, at));
            if let Some((id, button)) = start {
                ran = true;
                let name = self.button_name(&button);
                self.fire_slot(id, "OnDragStart", vec![name]);
            }
        }
        ran
    }

    /// Run `f` with frame `h`'s own drag in the engine's one place for it.
    fn with_gesture<R>(&mut self, h: FrameHandle, f: impl FnOnce(&mut Model) -> R) -> R {
        let own = self.lua.app_data_mut::<Press>().and_then(|mut press| {
            let at = press.drags.iter().position(|gesture| gesture.source == h)?;
            Some(press.drags.remove(at))
        });
        let (answer, own) = {
            let mut model = self.model_mut();
            let engine = std::mem::replace(&mut model.drag, own);
            let answer = f(&mut model);
            (answer, std::mem::replace(&mut model.drag, engine))
        };
        if let Some(mut press) = self.lua.app_data_mut::<Press>() {
            press.drags.extend(own);
        }
        answer
    }

    /// Frame `h`'s press slot (`vtbl+0x68`) as [`Self::mouse_button_to`] runs it on the frame it
    /// presses, its parts in the same order.
    fn press_slot(&mut self, h: FrameHandle, (x, y): (f32, f32), button: &str) {
        let left = button == LEFT;
        let (id, runs, inside, clicks, jump, color) = {
            let mut model = self.model_mut();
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
        if runs {
            self.with_gesture(h, |model| {
                cursor::press_drag(model, Some(h), button, (x, y), false)
            });
        }
        if let Some((id, value)) = jump {
            let dragged = self.model_ref().slider_drag.is_some();
            let lua = self.lua.clone();
            let _input = slider_pages::changing(&lua, id, dragged);
            self.fire_slot(id, "OnValueChanged", vec![Value::Number(f64::from(value))]);
        }
        if let Some((id, r, g, b)) = color {
            if let Err(e) = colorselect::fire_by_id(&self.lua, id, r, g, b) {
                self.push_error(e);
            }
        }
        if runs {
            let name = self.button_name(button);
            self.fire_slot(id, "OnMouseDown", vec![name]);
        }
        if left {
            editbox::click(&self.lua, id, x, y);
        }
        if clicks {
            let _click = protected::raise(&self.lua, protected::Event::Click);
            click_events::clicking(&self.lua, id, true);
            button::click_button(&self.lua, id, button, false);
        }
        if inside {
            button::edge(&mut self.model_mut(), h, ButtonState::on_mouse_down);
        }
    }

    /// Frame `h`'s release slot (`vtbl+0x6c`): a started drag stops on it and drops on the hovered
    /// frame, else its `OnMouseUp` and a Button's click.
    fn further_release_slot(&mut self, h: FrameHandle, (x, y): (f32, f32), button: &str) {
        let now = self.now();
        let (id, runs, fires) = {
            let model = self.model_ref();
            let Some(id) = model.frame_to_id.get(&h).copied() else {
                return;
            };
            (
                id,
                input_flags::slot_takes(&model, h, button, false),
                input_flags::fires_mouse_up(&model, h, button),
            )
        };
        let drag = runs
            .then(|| self.with_gesture(h, |model| cursor::take_drag(model, button)))
            .flatten();
        if drag.is_some_and(|drag| drag.started) {
            self.fire_drag_stop(h);
            if let Some(hovered) = motion_focus::hovered(&self.lua) {
                self.fire_slot(hovered, "OnReceiveDrag", Vec::new());
            }
            return;
        }
        if button == LEFT && is_world_handle(&self.model_ref(), h) {
            // The world's click drops what the cursor carries, as a release on the world alone.
            let lua = self.lua.clone();
            cursor::world_drop_click(&lua, &mut self.model_mut());
        }
        let name = self.button_name(button);
        if fires {
            self.fire_slot(id, "OnMouseUp", vec![name.clone()]);
        }
        if runs {
            self.release_slot(h, button, (x, y), now, &name);
        }
    }
}
