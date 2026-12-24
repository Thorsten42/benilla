//! ClassicAPI's `Cooldown` frame type: a frame that draws a sweep over itself
//! ([`super::cooldown_sweep`]), the numbers of the time left and a flash at the end, with the
//! later clients' methods. No model and no Lua drives it: the update walk steps it ([`step`]) and
//! the draw list takes its textures ([`emit`]).
//!
//! What the methods' names do not say:
//! - Times are whole milliseconds on `GetTime`'s clock; a paused frame reads that clock as it
//!   stood at the pause.
//! - `SetCooldown` with a duration of 0 ends a running sweep at once, with the flash and without
//!   `OnCooldownDone`; a start of 0 starts nothing; a modRate not above 0 is 1.
//! - The numbers and `GetCooldownDisplayDuration` read the frame's own clock, real time over
//!   modRate; the flash is a second of it.
//! - A frame shown again after its end, or with no cooldown, hides at its next update.
//! - A reverse frame keeps its whole swipe under the flash.
//! - `SetEdgeScale` and `SetUseCircularEdge` set one factor; until one of them does, the edge is
//!   as large as the frame at an effective scale of 1.
//!
//! Follows ClassicAPI's `frame/Cooldown.cpp`.

use std::f32::consts::TAU;

use mlua::{Function, Lua, MultiValue, ObjectLike, Table, Value};

use super::cooldown_sweep::{edge, fan, flash};
use crate::color::Rgba8;
use crate::framexml::Element;
use crate::layout::Rect;
use crate::order::{DrawLayer, ZKey, ZTarget};
use crate::script::binding_abi::{bool_or_default, is_number, optional_string, s_str_to_float};
use crate::script::object::{decode_id, frame_handle_of, link_methods, new_region};
use crate::script::object::{ERR_NON_TABLE, ERR_NO_OBJECT, ERR_WRONG_TYPE};
use crate::script::region::{region_wrapper, store_text};
use crate::script::types::{AlphaFade, BlendMode, ExtractedQuad, QuadContent, ShapePiece};
use crate::script::Model;
use crate::strings::string_to_bool;
use crate::widget::{FrameHandle, RegionHandle, RegionKind};

/// The metatable every cooldown wears; its `__index` is the type's method table.
const META: &str = "benilla.pfui.cooldown_meta";
/// The layer's number formatters: `formatterOf(value)`, the formatter behind an object or nil;
/// `format(formatter, n)`, whether it formatted and the text; `baseFormatter(formatter)`, a new
/// object of the base class.
const FORMATTERS: &str = "benilla.pfui.cooldown_formatters";
/// The formatter of each frame that has one, by frame id.
const IN_USE: &str = "benilla.pfui.cooldown_formatter_of";

/// The three textures, as [`Cooldown::parts`] holds them.
#[derive(Clone, Copy)]
enum Part {
    Swipe,
    Edge,
    Bling,
}

impl Part {
    /// The XML element that sets it, and the file a frame that was given none starts with.
    const ALL: [(Part, &'static str, &'static str); 3] = [
        (
            Part::Swipe,
            "SwipeTexture",
            "interface\\cooldown\\star4.blp",
        ),
        (Part::Edge, "EdgeTexture", "interface\\cooldown\\edge.blp"),
        (
            Part::Bling,
            "BlingTexture",
            "interface\\cooldown\\star4.blp",
        ),
    ];
}

/// A texture's file, empty for plain colour, and its colour before the frame's alpha.
#[derive(Clone)]
struct Paint {
    file: Option<String>,
    color: Rgba8,
}

/// A cooldown's state.
#[derive(Clone)]
pub(crate) struct Cooldown {
    start: u32,
    duration: u32,
    /// The time since the start as the last update, or the start itself, read it.
    elapsed: u32,
    flashing: bool,
    /// The sweep ended or was cleared, so nothing more ends.
    done: bool,
    paused: bool,
    paused_at: u32,
    mod_rate: f32,
    reverse: bool,
    draw_edge: bool,
    draw_swipe: bool,
    draw_bling: bool,
    parts: [Paint; 3],
    /// Where the sweep starts, in radians clockwise from the top.
    rotation: f32,
    /// One over the edge texture's size against the frame, 0 until set.
    edge_scale: f32,
    countdown: RegionHandle,
    /// The text the countdown was last given.
    text: String,
    hide_numbers: bool,
    /// Below this many seconds left the numbers are `m:ss`, not whole minutes.
    abbreviate_below: f32,
    /// Below this many seconds left they show tenths.
    tenths_below: f32,
    /// A cooldown no longer than this many milliseconds shows none.
    minimum: u32,
    formatted: bool,
}

/// A number of milliseconds as a `u32` holds it.
fn clamp_ms(ms: f64) -> u32 {
    if ms > 0.0 {
        ms.min(f64::from(u32::MAX)) as u32
    } else {
        0
    }
}

/// Seconds as whole milliseconds of the clock, which wraps.
fn clock_ms(seconds: f64) -> u32 {
    (seconds * 1000.0) as i64 as u32
}

fn color_byte(c: f64) -> u8 {
    if c > 0.0 {
        (c.min(1.0) * 255.0 + 0.5) as u8
    } else {
        0
    }
}

/// The text for `ms` left: whole units rounded up, `m:ss` below the first threshold (which counts
/// from one minute to an hour) and tenths below the second.
fn numbers_text(ms: u32, abbreviate_below: f32, tenths_below: f32) -> String {
    if f64::from(ms) / 1000.0 < f64::from(tenths_below) {
        let tenths = ms.div_ceil(100);
        return format!("{}.{}", tenths / 10, tenths % 10);
    }
    let s = ms.div_ceil(1000);
    if s >= 86400 {
        format!("{}d", s.div_ceil(86400))
    } else if s >= 3600 {
        format!("{}h", s.div_ceil(3600))
    } else if s >= 60 && s as f32 >= abbreviate_below.min(3600.0) {
        format!("{}m", s.div_ceil(60))
    } else if s >= 60 {
        format!("{}:{:02}", s / 60, s % 60)
    } else {
        s.to_string()
    }
}

/// One texture as it draws: its place, file, colour and shapes.
struct Strip {
    layer: DrawLayer,
    part: Part,
    alpha: u8,
    pieces: Vec<ShapePiece>,
}

impl Cooldown {
    fn new(countdown: RegionHandle) -> Self {
        let paint = |color| Paint { file: None, color };
        Cooldown {
            start: 0,
            duration: 0,
            elapsed: 0,
            flashing: false,
            done: false,
            paused: false,
            paused_at: 0,
            mod_rate: 1.0,
            reverse: false,
            draw_edge: false,
            draw_swipe: true,
            draw_bling: true,
            parts: [
                paint(Rgba8::rgba(0, 0, 0, 160)),
                paint(Rgba8::WHITE),
                paint(Rgba8::rgba(0x50, 0xa0, 0xff, 0xff)),
            ],
            rotation: 0.0,
            edge_scale: 0.0,
            countdown,
            text: String::new(),
            hide_numbers: false,
            abbreviate_below: 120.0,
            tenths_below: 0.0,
            minimum: 2000,
            formatted: false,
        }
    }

    /// The frame's clock at `now`.
    fn clock(&self, now: u32) -> u32 {
        if self.paused {
            self.paused_at
        } else {
            now
        }
    }

    /// The time since the start at `at` on the frame's clock, 0 before it.
    fn since_start(&self, at: u32) -> u32 {
        let passed = at.wrapping_sub(self.start);
        if passed as i32 >= 0 {
            passed
        } else {
            0
        }
    }

    /// `ms` of real time on the frame's own clock.
    fn scaled(&self, ms: u32) -> u32 {
        clamp_ms(f64::from(ms) / f64::from(self.mod_rate) + 0.5)
    }

    /// End the sweep at `at`. Whether the frame hides, as one without the flash does.
    fn end(&mut self, at: u32) -> bool {
        self.done = true;
        if self.draw_bling {
            self.start = at;
            self.flashing = true;
            self.duration = ((1000.0 * self.mod_rate) as u32).max(1);
            self.elapsed = 0;
        }
        !self.draw_bling
    }

    /// `SetCooldown` at `now`: what becomes of the frame's shown state, if anything.
    ///
    /// Deviation: the sweep draws from the call on, where the DLL draws none until the frame's
    /// next update (`ResetVerts`), because a cooldown restarted from an `OnUpdate` that runs after
    /// the frame's own would blink there, and one restarted that way every frame never show.
    fn set(&mut self, start: u32, duration: u32, mod_rate: f32, now: u32) -> Option<bool> {
        if duration == 0 && self.duration != 0 && !self.done && !self.flashing {
            return self.end(self.clock(now)).then_some(false);
        }
        if start == 0 {
            return None;
        }
        self.start = start;
        self.duration = duration;
        self.mod_rate = if mod_rate >= 2.0 * f32::EPSILON {
            mod_rate
        } else {
            1.0
        };
        self.flashing = false;
        self.done = false;
        if self.paused {
            self.paused_at = now;
        }
        self.elapsed = self.since_start(now);
        for (part, _, file) in Part::ALL {
            let paint = &mut self.parts[part as usize];
            paint.file.get_or_insert_with(|| file.to_string());
        }
        Some(true)
    }

    fn clear(&mut self) {
        (self.start, self.duration, self.elapsed) = (0, 0, 0);
        self.flashing = false;
        self.done = true;
    }

    /// A resume moves the start past the time the frame stood still.
    fn pause(&mut self, paused: bool, now: u32) {
        if paused == self.paused {
            return;
        }
        if paused {
            self.paused_at = now;
        } else {
            self.start = self.start.wrapping_add(now.wrapping_sub(self.paused_at));
        }
        self.paused = paused;
    }

    /// The frame's update at `now`: whether it hides, and whether its sweep ended with it.
    fn update(&mut self, now: u32) -> (bool, bool) {
        let at = self.clock(now);
        self.elapsed = self.since_start(at);
        if self.elapsed < self.duration {
            (false, false)
        } else if self.flashing {
            self.flashing = false;
            (true, false)
        } else if self.done || self.duration == 0 {
            self.done = true;
            (true, false)
        } else {
            (self.end(at), true)
        }
    }

    /// The milliseconds the numbers count, none while they do not show.
    fn left(&self) -> Option<u32> {
        let duration = self.scaled(self.duration);
        let left = if self.elapsed < self.duration {
            duration - self.scaled(self.elapsed)
        } else {
            0
        };
        let shown = !self.hide_numbers && !self.flashing && !self.done;
        (shown && duration > self.minimum && left > 0).then_some(left)
    }

    fn edge_factor(&self, frame_scale: f32) -> f32 {
        if self.edge_scale == 0.0 {
            frame_scale
        } else {
            self.edge_scale
        }
    }

    /// What the frame draws over `rect` at the alpha byte `alpha`, in drawing order.
    ///
    /// Deviation: an edge turned on shows at once, where the DLL's has no corners before the next
    /// `SetCooldown` or resize (`ResetVerts`), because the shapes are made as the frame is drawn.
    fn strips(&self, rect: Rect, frame_scale: f32, alpha: u8) -> Vec<Strip> {
        let mut out = Vec::new();
        let mut add = |part: Part, layer, share: f32, pieces: Vec<ShapePiece>| {
            let own = u32::from(self.parts[part as usize].color.a) * u32::from(alpha) / 255;
            let alpha = (own as f32 * share) as u8;
            if alpha > 0 && !pieces.is_empty() {
                out.push(Strip {
                    layer,
                    part,
                    alpha,
                    pieces,
                });
            }
        };
        let part_of = |whole: u32| self.elapsed as f32 / whole as f32;
        let start = self.rotation / TAU;
        let swept = if self.duration > 0 {
            part_of(self.duration).min(1.0)
        } else {
            1.0
        };
        let (from, to) = match (self.flashing, self.reverse) {
            (false, false) => (start + swept, start + 1.0),
            (false, true) => (start, start + swept),
            (true, false) => (start, start),
            (true, true) => (start, start + 1.0),
        };
        if self.draw_swipe {
            add(Part::Swipe, DrawLayer::Artwork, 1.0, fan(rect, from, to));
        }
        if self.flashing {
            let (star, share) = flash(rect, part_of(self.duration));
            add(Part::Bling, DrawLayer::Artwork, share, vec![star]);
        } else if self.draw_edge {
            let hand = edge(rect, start + swept, self.edge_factor(frame_scale));
            add(Part::Edge, DrawLayer::Overlay, 1.0, vec![hand]);
        }
        out
    }
}

/// Add what cooldown `fh` draws over `rect` to the draw list, `key` the frame's own slot.
///
/// Deviation: the swipe draws after its layer's textures and the flash after the swipe, where
/// 1.12's batch sorts a layer's quads by the address of their texture, because that order would
/// change from one start of the client to the next.
pub(crate) fn emit(
    model: &Model,
    fh: FrameHandle,
    rect: Rect,
    key: ZKey,
    (clip, fade): (Option<Rect>, Option<AlphaFade>),
    out: &mut Vec<ExtractedQuad>,
) {
    let (Some(cooldown), Some(frame)) = (model.cooldowns.get(&fh), model.arena.frame(fh)) else {
        return;
    };
    let scale = frame.effective_scale;
    for strip in cooldown.strips(rect, scale, frame.alpha) {
        if !frame.layer_enabled(strip.layer) {
            continue;
        }
        let paint = &cooldown.parts[strip.part as usize];
        // Before the first cooldown there is no texture.
        let Some(file) = &paint.file else {
            continue;
        };
        let color = Rgba8 {
            a: strip.alpha,
            ..paint.color
        };
        out.push(ExtractedQuad {
            target: ZTarget::Frame(fh),
            z: key.own_quad(strip.layer).raw(),
            rect: Some(rect),
            alpha: 1.0,
            content: QuadContent::Texture {
                path: (!file.is_empty()).then(|| file.clone()),
                color: Some(color.to_f32()),
                gradient: None,
                blend: match strip.part {
                    Part::Bling => BlendMode::Add,
                    _ => BlendMode::Blend,
                },
                tex_coords: None,
                wrap: false,
                circular: false,
                portrait_unit: None,
                shape: Some(strip.pieces),
                masks: None,
                desaturated: false,
            },
            clip,
            scale,
            fade,
        });
    }
}

/// `object`, frame `h`, is made of the type: it gets the countdown's font string, its first
/// region, and the type's methods.
pub(super) fn made(lua: &Lua, object: &Table, h: FrameHandle) -> mlua::Result<()> {
    let countdown = new_region(lua, object, RegionKind::FontString, "OVERLAY")?;
    countdown.call_method::<()>("SetFont", ("Fonts\\FRIZQT__.TTF", 16, "OUTLINE"))?;
    countdown.call_method::<()>("SetPoint", ("CENTER", object.clone(), "CENTER", 0, -1))?;
    let countdown = crate::script::region::region_handle_of(lua, &countdown)?;
    lua.app_data_mut::<Model>()
        .expect("model")
        .cooldowns
        .insert(h, Cooldown::new(countdown));
    object.set_metatable(Some(lua.named_registry_value(META)?))
}

/// Whether `el` is the stock `CooldownFrameTemplate`, the indicator model with its scripts.
pub(crate) fn is_stock_template(el: &Element) -> bool {
    el.tag.eq_ignore_ascii_case("Model")
        && el
            .name()
            .is_some_and(|name| name.eq_ignore_ascii_case("CooldownFrameTemplate"))
}

/// What `object` loads in place of `level`, when it is a cooldown and the level the stock
/// template: the place and the hidden state, all the later clients' template of that name has.
pub(crate) fn level_in_place(lua: &Lua, object: &Table, level: &Element) -> Option<Element> {
    let theirs = is_stock_template(level) && {
        let h = frame_handle_of(lua, object).ok()?;
        let model = lua.app_data_ref::<Model>().expect("model");
        model.cooldowns.contains_key(&h)
    };
    theirs.then(|| Element::bare("Cooldown", &[("setAllPoints", "true"), ("hidden", "true")]))
}

/// What a cooldown reads of an XML level past a frame's own: its flags, the numbers' minimum, the
/// start's rotation in degrees and the three textures' `file` and `<Color>`.
pub(crate) fn load_xml(lua: &Lua, object: &Table, el: &Element) {
    let mut model = lua.app_data_mut::<Model>().expect("model");
    if model.cooldowns.is_empty() {
        return;
    }
    let Ok(id) = decode_id(object) else {
        return;
    };
    let Some(h) = model.id_to_frame.get(&id).copied() else {
        return;
    };
    let Some(cooldown) = model.cooldowns.get_mut(&h) else {
        return;
    };
    for (key, field) in [
        ("reverse", &mut cooldown.reverse),
        ("drawEdge", &mut cooldown.draw_edge),
        ("drawSwipe", &mut cooldown.draw_swipe),
        ("drawBling", &mut cooldown.draw_bling),
        ("hideCountdownNumbers", &mut cooldown.hide_numbers),
    ] {
        if let Some(text) = el.attr(key) {
            *field = string_to_bool(text);
        }
    }
    if let Some(text) = el.attr("minimumCountdownDuration") {
        cooldown.minimum = clamp_ms(super::xml::strtod(text));
    }
    if let Some(text) = el.attr("rotation") {
        cooldown.rotation = (s_str_to_float(text) as f32).to_radians();
    }
    for child in &el.children {
        for (part, tag, _) in Part::ALL {
            if !child.tag.eq_ignore_ascii_case(tag) {
                continue;
            }
            let paint = &mut cooldown.parts[part as usize];
            paint.file = Some(child.attr("file").unwrap_or_default().to_string());
            let color = |c: &&Element| c.tag.eq_ignore_ascii_case("Color");
            if let Some(color) = child.children.iter().find(color) {
                paint.color = crate::loader::color_of(color);
            }
        }
    }
}

/// Frame `h`'s update, after its `OnUpdate`: the sweep, the numbers, and last `OnCooldownDone`,
/// whose handler may start another cooldown on the frame.
pub(crate) fn step(lua: &Lua, h: FrameHandle) -> mlua::Result<()> {
    let (hides, finished) = {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        let now = clock_ms(model.now);
        let Some(cooldown) = model.cooldowns.get_mut(&h) else {
            return Ok(());
        };
        cooldown.update(now)
    };
    if hides {
        crate::script::visibility::set_shown(lua, h, false);
    }
    write_numbers(lua, h);
    if finished {
        let id = lua.app_data_mut::<Model>().expect("model").frame_id(h);
        crate::script::event::fire_widget_handler(lua, id, "OnCooldownDone", vec![])?;
    }
    Ok(())
}

/// Give the countdown its text, when that has changed.
fn write_numbers(lua: &Lua, h: FrameHandle) {
    let text = {
        let model = lua.app_data_ref::<Model>().expect("model");
        let Some(cooldown) = model.cooldowns.get(&h) else {
            return;
        };
        match cooldown.left() {
            None => String::new(),
            Some(ms) if cooldown.formatted => {
                drop(model);
                // A format error shows no numbers.
                format_left(lua, h, f64::from(ms) / 1000.0).unwrap_or_default()
            }
            Some(ms) => numbers_text(ms, cooldown.abbreviate_below, cooldown.tenths_below),
        }
    };
    let countdown = {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        let Some(cooldown) = model.cooldowns.get_mut(&h).filter(|c| c.text != text) else {
            return;
        };
        cooldown.text.clone_from(&text);
        cooldown.countdown
    };
    store_text(lua, countdown, Some(text));
}

/// The text of frame `h`'s formatter for `seconds`, unrounded; none for a format error.
fn format_left(lua: &Lua, h: FrameHandle, seconds: f64) -> Option<String> {
    let formatter = formatter_of(lua, h).ok()?;
    let format: Function = formatters(lua, "format").ok()?;
    let (ok, text): (bool, Value) = format.call((formatter, seconds)).ok()?;
    optional_string(lua, &text).filter(|_| ok)
}

fn formatters(lua: &Lua, name: &str) -> mlua::Result<Function> {
    lua.named_registry_value::<Table>(FORMATTERS)?.get(name)
}

/// Frame `h`'s formatter, nil for none.
fn formatter_of(lua: &Lua, h: FrameHandle) -> mlua::Result<Value> {
    let id = lua.app_data_mut::<Model>().expect("model").frame_id(h);
    lua.named_registry_value::<Table>(IN_USE)?.raw_get(id)
}

/// A method's receiver and its other arguments.
struct Call<'a> {
    lua: &'a Lua,
    this: &'a Table,
    h: FrameHandle,
    args: &'a [Value],
}

impl Call<'_> {
    /// Argument `i`, from 0, as a number.
    fn number(&self, i: usize) -> Option<f64> {
        is_number(self.lua, self.args.get(i)?.clone())
    }

    fn flag(&self, default: bool) -> bool {
        bool_or_default(self.args.first(), default)
    }

    /// `Usage: <frame>:<line>`.
    fn usage(&self, line: &str) -> mlua::Error {
        crate::script::binding_abi::usage(self.lua, self.this, line)
    }

    fn with<R>(&self, f: impl FnOnce(&mut Cooldown, u32) -> R) -> R {
        let mut model = self.lua.app_data_mut::<Model>().expect("model");
        let now = clock_ms(model.now);
        f(
            model.cooldowns.get_mut(&self.h).expect("the receiver test"),
            now,
        )
    }

    fn start(&self, start: u32, duration: u32, mod_rate: Option<f64>) {
        let mod_rate = mod_rate.map_or(1.0, |rate| rate as f32);
        if let Some(shown) = self.with(|c, now| c.set(start, duration, mod_rate, now)) {
            crate::script::visibility::set_shown(self.lua, self.h, shown);
        }
    }

    /// The colour at argument `i` and the two after it, with the alpha after those if there is
    /// one; none unless all three are numbers.
    fn color(&self, i: usize) -> Option<Rgba8> {
        let byte = |k| self.number(i + k).map(color_byte);
        Some(Rgba8 {
            r: byte(0)?,
            g: byte(1)?,
            b: byte(2)?,
            a: byte(3).unwrap_or(255),
        })
    }

    fn set_color(&self, name: &str, part: Part) -> mlua::Result<()> {
        let color = self
            .color(0)
            .ok_or_else(|| self.usage(&format!("{name}(r, g, b[, a])")))?;
        self.with(|c, _| c.parts[part as usize].color = color);
        Ok(())
    }

    /// `(texture[, r, g, b[, a]])`; without a colour the texture keeps the one it had.
    fn set_texture(&self, name: &str, part: Part) -> mlua::Result<()> {
        let file = self
            .args
            .first()
            .and_then(|v| optional_string(self.lua, v))
            .ok_or_else(|| self.usage(&format!("{name}(texture[, r, g, b, a])")))?;
        let color = self.color(1);
        self.with(|c, _| {
            let paint = &mut c.parts[part as usize];
            paint.file = Some(file);
            paint.color = color.unwrap_or(paint.color);
        });
        Ok(())
    }
}

/// Add `name` to the type's methods, behind the receiver test each method of the engine's own
/// types opens with.
fn method<R, F>(lua: &Lua, methods: &Table, name: &str, f: F) -> mlua::Result<()>
where
    R: mlua::IntoLuaMulti,
    F: Fn(Call) -> mlua::Result<R> + 'static,
{
    let plain = lua.create_function(move |lua, (this, args): (Table, MultiValue)| {
        let h = frame_handle_of(lua, &this)?;
        f(Call {
            lua,
            this: &this,
            h,
            args: &args.into_vec(),
        })
    })?;
    let guarded = lua.guard_receiver(&plain, |lua, receiver| {
        let id = match receiver {
            mlua::Receiver::NotTable => return Err(mlua::Error::runtime(ERR_NON_TABLE)),
            mlua::Receiver::NoObject => return Err(mlua::Error::runtime(ERR_NO_OBJECT)),
            mlua::Receiver::Object(p) => p as u32,
        };
        let model = lua.app_data_ref::<Model>().expect("model");
        match model.id_to_frame.get(&id) {
            Some(h) if model.cooldowns.contains_key(h) => Ok(()),
            _ => Err(mlua::Error::runtime(ERR_WRONG_TYPE)),
        }
    })?;
    methods.raw_set(name, guarded.unwrap_or(plain))
}

/// A `Set<name>([on])`, true with no argument, and its `Get<name>()`.
fn flag_pair(
    lua: &Lua,
    methods: &Table,
    name: &str,
    field: fn(&mut Cooldown) -> &mut bool,
) -> mlua::Result<()> {
    method(lua, methods, &format!("Set{name}"), move |call| {
        let on = call.flag(true);
        call.with(|c, _| *field(c) = on);
        Ok(())
    })?;
    method(lua, methods, &format!("Get{name}"), move |call| {
        Ok(call.with(|c, _| *field(c)))
    })
}

/// A `Set<name>(seconds)` and its `Get<name>()`.
fn seconds_pair(
    lua: &Lua,
    methods: &Table,
    name: &'static str,
    field: fn(&mut Cooldown) -> &mut f32,
) -> mlua::Result<()> {
    method(lua, methods, &format!("Set{name}"), move |call| {
        let seconds = call
            .number(0)
            .ok_or_else(|| call.usage(&format!("Set{name}(seconds)")))?;
        call.with(|c, _| *field(c) = seconds as f32);
        Ok(())
    })?;
    method(lua, methods, &format!("Get{name}"), move |call| {
        Ok(f64::from(call.with(|c, _| *field(c))))
    })
}

/// Add the type to the VM; `shared` holds the number formatters' functions ([`FORMATTERS`]).
pub fn install(lua: &Lua, shared: Table) -> mlua::Result<()> {
    lua.set_named_registry_value(FORMATTERS, shared)?;
    lua.set_named_registry_value(IN_USE, lua.create_table()?)?;
    let methods = lua.create_table()?;
    let m = &methods;

    method(lua, m, "SetCooldown", |call| {
        let (Some(start), Some(duration)) = (call.number(0), call.number(1)) else {
            return Err(call.usage("SetCooldown(start, duration[, modRate])"));
        };
        call.start(clock_ms(start), clock_ms(duration), call.number(2));
        Ok(())
    })?;
    method(lua, m, "SetCooldownDuration", |call| {
        let Some(duration) = call.number(0) else {
            return Err(call.usage("SetCooldownDuration(duration[, modRate])"));
        };
        let now = call.with(|_, now| now);
        call.start(now, clock_ms(duration), call.number(1));
        Ok(())
    })?;
    method(lua, m, "SetCooldownFromExpirationTime", |call| {
        let (Some(expires), Some(duration)) = (call.number(0), call.number(1)) else {
            return Err(
                call.usage("SetCooldownFromExpirationTime(expirationTime, duration[, modRate])")
            );
        };
        call.start(
            clock_ms(expires - duration),
            clock_ms(duration),
            call.number(2),
        );
        Ok(())
    })?;
    method(lua, m, "Clear", |call| {
        call.with(|c, _| c.clear());
        crate::script::visibility::set_shown(call.lua, call.h, false);
        Ok(())
    })?;
    method(lua, m, "GetCooldownTimes", |call| {
        Ok(call.with(|c, _| (f64::from(c.start), f64::from(c.duration))))
    })?;
    method(lua, m, "GetCooldownDuration", |call| {
        Ok(call.with(|c, _| f64::from(c.duration)))
    })?;
    method(lua, m, "GetCooldownDisplayDuration", |call| {
        Ok(call.with(|c, _| f64::from(c.scaled(c.duration))))
    })?;
    method(lua, m, "Pause", |call| {
        call.with(|c, now| c.pause(true, now));
        Ok(())
    })?;
    method(lua, m, "Resume", |call| {
        call.with(|c, now| c.pause(false, now));
        Ok(())
    })?;
    method(lua, m, "SetPaused", |call| {
        let paused = call.flag(true);
        call.with(|c, now| c.pause(paused, now));
        Ok(())
    })?;
    method(lua, m, "IsPaused", |call| Ok(call.with(|c, _| c.paused)))?;

    flag_pair(lua, m, "Reverse", |c| &mut c.reverse)?;
    flag_pair(lua, m, "DrawEdge", |c| &mut c.draw_edge)?;
    flag_pair(lua, m, "DrawSwipe", |c| &mut c.draw_swipe)?;
    flag_pair(lua, m, "DrawBling", |c| &mut c.draw_bling)?;
    flag_pair(lua, m, "HideCountdownNumbers", |c| &mut c.hide_numbers)?;

    method(lua, m, "SetSwipeColor", |call| {
        call.set_color("SetSwipeColor", Part::Swipe)
    })?;
    method(lua, m, "SetEdgeColor", |call| {
        call.set_color("SetEdgeColor", Part::Edge)
    })?;
    method(lua, m, "SetSwipeTexture", |call| {
        call.set_texture("SetSwipeTexture", Part::Swipe)
    })?;
    method(lua, m, "SetEdgeTexture", |call| {
        call.set_texture("SetEdgeTexture", Part::Edge)
    })?;
    method(lua, m, "SetBlingTexture", |call| {
        call.set_texture("SetBlingTexture", Part::Bling)
    })?;

    method(lua, m, "SetRotation", |call| {
        let radians = call
            .number(0)
            .ok_or_else(|| call.usage("SetRotation(radians)"))?;
        call.with(|c, _| c.rotation = radians as f32);
        Ok(())
    })?;
    method(lua, m, "GetRotation", |call| {
        Ok(f64::from(call.with(|c, _| c.rotation)))
    })?;
    // The texture coordinates' scale is the inverse of the edge's, held to 0.001 or more both ways.
    method(lua, m, "SetEdgeScale", |call| {
        let scale = call
            .number(0)
            .ok_or_else(|| call.usage("SetEdgeScale(scale)"))?;
        call.with(|c, _| c.edge_scale = (scale as f32).max(0.001).recip());
        Ok(())
    })?;
    method(lua, m, "GetEdgeScale", |call| {
        let model = call.lua.app_data_ref::<Model>().expect("model");
        let scale = model.arena.frame(call.h).map_or(1.0, |f| f.effective_scale);
        let factor = model.cooldowns[&call.h].edge_factor(scale);
        Ok(f64::from(factor.max(0.001).recip()))
    })?;
    method(lua, m, "SetUseCircularEdge", |call| {
        let circular = call.flag(false);
        call.with(|c, _| {
            c.edge_scale = if circular {
                1.0
            } else {
                std::f32::consts::FRAC_1_SQRT_2
            };
        });
        Ok(())
    })?;

    method(lua, m, "GetCountdownFontString", |call| {
        let id = {
            let mut model = call.lua.app_data_mut::<Model>().expect("model");
            let countdown = model.cooldowns[&call.h].countdown;
            model.region_id(countdown)
        };
        region_wrapper(call.lua, id)
    })?;
    seconds_pair(lua, m, "CountdownAbbrevThreshold", |c| {
        &mut c.abbreviate_below
    })?;
    seconds_pair(lua, m, "CountdownMillisecondsThreshold", |c| {
        &mut c.tenths_below
    })?;
    method(lua, m, "SetMinimumCountdownDuration", |call| {
        let ms = call
            .number(0)
            .ok_or_else(|| call.usage("SetMinimumCountdownDuration(milliseconds)"))?;
        call.with(|c, _| c.minimum = clamp_ms(ms));
        Ok(())
    })?;
    method(lua, m, "GetMinimumCountdownDuration", |call| {
        Ok(call.with(|c, _| f64::from(c.minimum)))
    })?;
    // The frame shares the formatter: a later change to its breakpoints shows.
    method(lua, m, "SetCountdownFormatter", |call| {
        let given = call.args.first().cloned().unwrap_or(Value::Nil);
        let formatter = if given.is_nil() {
            Value::Nil
        } else {
            match formatters(call.lua, "formatterOf")?.call(given)? {
                Value::Nil => return Err(call.usage("SetCountdownFormatter([formatter])")),
                formatter => formatter,
            }
        };
        let formatted = !formatter.is_nil();
        let id = {
            let mut model = call.lua.app_data_mut::<Model>().expect("model");
            model.frame_id(call.h)
        };
        call.lua
            .named_registry_value::<Table>(IN_USE)?
            .raw_set(id, formatter)?;
        call.with(|c, _| c.formatted = formatted);
        Ok(())
    })?;
    method(
        lua,
        m,
        "GetCountdownFormatter",
        |call| match formatter_of(call.lua, call.h)? {
            Value::Nil => Ok(Value::Nil),
            formatter => formatters(call.lua, "baseFormatter")?.call(formatter),
        },
    )?;

    let frames: Table = lua.named_registry_value(crate::script::REG_FRAME_METHODS)?;
    link_methods(lua, m, frames)?;
    let meta = lua.create_table()?;
    meta.set("__index", methods)?;
    lua.set_named_registry_value(META, meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cooldown() -> Cooldown {
        let mut arena = crate::widget::WidgetArena::new();
        let owner = arena.create(crate::widget::FrameKind::Frame, None, None);
        let countdown = arena.create_region(owner, RegionKind::FontString, DrawLayer::Overlay, 0);
        Cooldown::new(countdown.expect("a live owner"))
    }

    /// `(hides, finished)` of an update at each time.
    fn updates(c: &mut Cooldown, at: &[u32]) -> Vec<(bool, bool)> {
        at.iter().map(|&now| c.update(now)).collect()
    }

    #[test]
    fn a_sweep_ends_in_a_flash_and_the_flash_in_a_hide() {
        let mut c = cooldown();
        assert_eq!(c.set(1000, 4000, 1.0, 1000), Some(true));
        let quiet = (false, false);
        assert_eq!(
            updates(&mut c, &[1000, 4999, 5000, 5999, 6000]),
            [quiet, quiet, (false, true), quiet, (true, false)]
        );
        // The flash was the timer as it stood: a second from the end.
        assert_eq!((c.start, c.duration), (5000, 1000));
        // Shown again it hides without another flash.
        assert_eq!(c.update(9000), (true, false));
        // Without the bling the end hides the frame itself.
        c.draw_bling = false;
        c.set(10_000, 1000, 1.0, 10_000);
        assert_eq!(c.update(11_000), (true, true));
    }

    #[test]
    fn a_mod_rate_shortens_the_flash_and_scales_the_numbers() {
        let mut c = cooldown();
        c.set(1000, 4000, 0.5, 1000);
        assert_eq!(c.scaled(c.duration), 8000);
        c.update(3000);
        assert_eq!(c.left(), Some(4000));
        assert_eq!(c.update(5000), (false, true));
        assert_eq!(c.duration, 500);
        for bad in [0.0, -2.0, f32::NAN, 1e-8] {
            c.set(1000, 4000, bad, 1000);
            assert_eq!(c.mod_rate, 1.0, "{bad}");
        }
    }

    #[test]
    fn a_duration_of_none_ends_a_running_sweep_and_a_start_of_none_starts_nothing() {
        let mut c = cooldown();
        assert_eq!(c.set(0, 4000, 1.0, 1000), None);
        assert_eq!(c.duration, 0);
        c.set(1000, 4000, 1.0, 1000);
        assert_eq!(c.set(0, 0, 1.0, 2000), None, "the flash shows");
        assert!(c.flashing && c.done);
        assert_eq!(c.start, 2000);
        // A second one finds the flash, so it is a start of 0.
        assert_eq!(c.set(0, 0, 1.0, 2500), None);
        assert_eq!(c.start, 2000);
        // A zero-length timer hides at its update without a flash.
        c.set(3000, 0, 1.0, 3000);
        assert_eq!(c.update(3000), (true, false));
        assert!(!c.flashing);
    }

    #[test]
    fn a_pause_holds_the_clock_and_a_resume_moves_the_start() {
        let mut c = cooldown();
        c.set(1000, 4000, 1.0, 1000);
        c.pause(true, 2000);
        c.update(60_000);
        assert_eq!(c.elapsed, 1000);
        c.pause(false, 60_000);
        assert_eq!(c.start, 59_000);
        c.update(60_500);
        assert_eq!(c.elapsed, 1500);
        // A cooldown set on a paused frame holds at the call.
        c.pause(true, 61_000);
        c.set(60_000, 4000, 1.0, 62_000);
        c.update(90_000);
        assert_eq!(c.elapsed, 2000);
    }

    #[test]
    fn a_start_ahead_of_the_clock_waits_and_the_clock_may_wrap() {
        let mut c = cooldown();
        c.set(5000, 4000, 1.0, 1000);
        assert_eq!((c.update(1000), c.elapsed), ((false, false), 0));
        c.set(u32::MAX - 999, 4000, 1.0, u32::MAX);
        c.update(500);
        assert_eq!(c.elapsed, 1500);
    }

    #[test]
    fn the_numbers_round_up_and_change_their_unit_at_the_thresholds() {
        let text = |ms| numbers_text(ms, 120.0, 0.0);
        for (ms, want) in [
            (1, "1"),
            (2000, "2"),
            (6490, "7"),
            (59_400, "1:00"),
            (116_000, "1:56"),
            (123_000, "3m"),
            (3_698_000, "2h"),
            (86_399_500, "1d"),
            (89_998_000, "2d"),
        ] {
            assert_eq!(text(ms), want, "{ms}");
        }
        let tenths = |ms| numbers_text(ms, 120.0, 5.0);
        for (ms, want) in [(4973, "5.0"), (3240, "3.3"), (700, "0.7"), (39, "0.1")] {
            assert_eq!(tenths(ms), want, "{ms}");
        }
        assert_eq!(tenths(5014), "6");
        // The first threshold never reaches past an hour, and 0 abbreviates from a minute on.
        assert_eq!(numbers_text(3_500_000, 9999.0, 0.0), "58:20");
        assert_eq!(numbers_text(61_000, 0.0, 0.0), "2m");
    }

    #[test]
    fn numbers_show_only_while_a_long_enough_sweep_runs() {
        let mut c = cooldown();
        c.set(1000, 2000, 1.0, 1000);
        assert_eq!(c.left(), None, "not above the minimum");
        c.minimum = 1999;
        assert_eq!(c.left(), Some(2000));
        c.hide_numbers = true;
        assert_eq!(c.left(), None);
        c.hide_numbers = false;
        c.update(3000);
        assert_eq!(c.left(), None, "the flash has none");
    }

    fn rect() -> Rect {
        Rect::new(0.0, 0.0, 40.0, 40.0)
    }

    #[test]
    fn the_strips_follow_the_sweep_and_the_flash() {
        let of = |c: &Cooldown| -> Vec<(u8, u8, usize)> {
            c.strips(rect(), 1.0, 255)
                .iter()
                .map(|s| (s.part as u8, s.alpha, s.pieces.len()))
                .collect()
        };
        let mut c = cooldown();
        c.set(1000, 4000, 1.0, 1000);
        c.update(2000);
        // Three quarters left: the outline from three o'clock on, two corners to a piece.
        assert_eq!(of(&c), [(0, 160, 2)]);
        c.draw_edge = true;
        assert_eq!(of(&c), [(0, 160, 2), (1, 255, 1)]);
        c.draw_swipe = false;
        assert_eq!(of(&c), [(1, 255, 1)]);
        c.draw_swipe = true;
        c.update(5000);
        c.update(5333);
        // The flash near its brightest; swipe and edge are gone.
        let flash = of(&c);
        assert_eq!(flash.len(), 1);
        assert!(flash[0].0 == 2 && flash[0].1 > 250, "{flash:?}");
        // A reverse frame keeps its whole swipe under it.
        c.reverse = true;
        assert_eq!(of(&c)[0], (0, 160, 3));
        // The frame's alpha scales each colour's, rounded down.
        let half: Vec<u8> = c.strips(rect(), 1.0, 127).iter().map(|s| s.alpha).collect();
        assert_eq!(half[0], 79);
    }
}
