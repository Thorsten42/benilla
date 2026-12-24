//! ClassicAPI's `Line` (`frame:CreateLine`, XML `<Line>`): a texture that draws the segment between
//! its two endpoints, its thickness wide. Each endpoint sits on a point of another region, whose
//! moves it follows; the line's rect is the upright box around the two. A line with an endpoint
//! that has no place draws nothing.
//!
//! Follows ClassicAPI's `texture/Line.cpp`.

// Deviation: a line's endpoints are its own two anchors, the start its `TOPLEFT` and the end its
// `BOTTOMRIGHT`, so `GetNumPoints` counts the endpoints that are set and `SetPoint` moves one,
// where the DLL's line keeps two points of its own on frames no script reaches, because the layout
// moves a region with its anchors alone.

use std::cell::Cell;

use mlua::{Lua, MultiValue, Table, Value};

use crate::layout::{Anchor, Len, Point, Rect};
use crate::script::binding_abi::is_number;
use crate::script::object::anchor_args::{dependent_name, get_point_values};
use crate::script::object::{
    decode_id, frame_wrapper, prefetch_named_target, resolve_named_target,
};
use crate::script::region::{region_handle_of, region_parent_name, region_wrapper};
use crate::script::types::RegionData;
use crate::script::{Model, SCREEN};
use crate::widget::RegionHandle;

use super::client_errors::{method_error, pending_error};
use super::own_methods;
use super::region_types::RegionType;

/// The thickness a line is made with, in script units.
const THICKNESS: f32 = 4.0;

/// A line's own state ([`super::shape::RegionShape::line`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LineState {
    /// Across the drawn segment, in script units, times the region's scale.
    pub(crate) thickness: f32,
    /// Added to the drawn width for the mouse, never scaled.
    pub(crate) hit: f32,
    /// Whether the start is the right one of the two ends, and whether it is the lower one: which
    /// corners of the rect they are, as the last resolve found them.
    flipped: Cell<[bool; 2]>,
}

impl Default for LineState {
    fn default() -> Self {
        LineState {
            thickness: THICKNESS,
            hit: 0.0,
            flipped: Cell::new([false; 2]),
        }
    }
}

impl LineState {
    /// The start and the end of the segment in the line's rect.
    pub(super) fn segment(&self, rect: Rect) -> [[f32; 2]; 2] {
        let [right, low] = self.flipped.get();
        let (left_x, right_x) = (rect.left, rect.right);
        let (high_y, low_y) = (rect.top, rect.bottom);
        let x = if right {
            [right_x, left_x]
        } else {
            [left_x, right_x]
        };
        let y = if low {
            [low_y, high_y]
        } else {
            [high_y, low_y]
        };
        [[x[0], y[0]], [x[1], y[1]]]
    }
}

fn state(data: &RegionData) -> Option<&LineState> {
    data.shape.as_deref()?.line.as_ref()
}

/// Whether the region is a line, which has no size but its rect's, whatever image it holds.
pub(crate) fn is_line(data: &RegionData) -> bool {
    state(data).is_some()
}

/// A line's rect from the one its anchors give, whose top left is the start and whose bottom right
/// the end: the upright box, the ends it lost kept for the draw. Any other region's as it is.
pub(crate) fn upright(data: &RegionData, rect: Rect) -> Rect {
    let Some(line) = state(data) else {
        return rect;
    };
    line.flipped
        .set([rect.right < rect.left, rect.top < rect.bottom]);
    Rect::new(
        rect.bottom.min(rect.top),
        rect.left.min(rect.right),
        rect.top.max(rect.bottom),
        rect.right.max(rect.left),
    )
}

/// Which end of a line.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum End {
    Start,
    End,
}

impl End {
    /// The line's anchor that holds it.
    fn point(self) -> Point {
        match self {
            End::Start => Point::TopLeft,
            End::End => Point::BottomRight,
        }
    }

    /// The setter as its errors name it, whose parentheses then appear twice.
    fn setter(self) -> &'static str {
        match self {
            End::Start => "SetStartPoint()",
            End::End => "SetEndPoint()",
        }
    }
}

/// Make a texture a line, 4 units thick with neither end placed.
pub(crate) fn make(lua: &Lua, texture: &Table) -> mlua::Result<()> {
    let rh = region_handle_of(lua, texture)?;
    {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        let data = model.region_data.entry(rh).or_default();
        data.shape
            .get_or_insert_with(Default::default)
            .line
            .get_or_insert_with(Default::default);
        unplace(&mut model, rh);
    }
    RegionType::Line.take(lua, texture)
}

/// Take both ends off what they are on. Unlike a texture's cleared points, that costs the line its
/// rect at once.
fn unplace(model: &mut Model, rh: RegionHandle) {
    model.region_data.entry(rh).or_default().anchors.clear();
    model.invalidate_region(rh, true);
}

/// Put an end on a point of the region or frame `to`.
pub(crate) fn place(
    model: &mut Model,
    rh: RegionHandle,
    end: End,
    to: u32,
    at: Point,
    by: [Len; 2],
) {
    let units = model.layout_units();
    let anchor = Anchor {
        x_off: by[0],
        y_off: by[1],
        ..Anchor::new(end.point(), to, at, 0.0, 0.0)
    };
    let data = model.region_data.entry(rh).or_default();
    if data.anchors.set(anchor, units) {
        model.invalidate_region(rh, true);
    }
}

/// An end a template or an element left unplaced goes to its corner of the frame: the start to the
/// top left, the end to the bottom right.
pub(crate) fn place_the_rest(lua: &Lua, line: &Table) -> mlua::Result<()> {
    let rh = region_handle_of(lua, line)?;
    let mut model = lua.app_data_mut::<Model>().expect("model");
    let Some(owner) = model.arena.region(rh).map(|r| r.owner) else {
        return Ok(());
    };
    let owner = model.frame_id(owner);
    for end in [End::Start, End::End] {
        let point = end.point();
        let set = model
            .region_data
            .get(&rh)
            .is_some_and(|d| d.anchors.get(point).is_some());
        if !set {
            place(&mut model, rh, end, owner, point, [Len::Script(0.0); 2]);
        }
    }
    Ok(())
}

pub(crate) fn set_thickness(lua: &Lua, line: &Table, thickness: f32) -> mlua::Result<()> {
    edit(lua, line, |state| state.thickness = thickness)
}

fn edit(lua: &Lua, line: &Table, change: impl FnOnce(&mut LineState)) -> mlua::Result<()> {
    let rh = region_handle_of(lua, line)?;
    let mut model = lua.app_data_mut::<Model>().expect("model");
    let shape = model
        .region_data
        .get_mut(&rh)
        .and_then(|d| d.shape.as_deref_mut());
    if let Some(state) = shape.and_then(|s| s.line.as_mut()) {
        change(state);
    }
    Ok(())
}

fn read<T>(lua: &Lua, line: &Table, get: impl FnOnce(&LineState) -> T) -> mlua::Result<Option<T>> {
    let rh = region_handle_of(lua, line)?;
    let model = lua.app_data_ref::<Model>().expect("model");
    Ok(model.region_data.get(&rh).and_then(state).map(get))
}

fn name_of(lua: &Lua, line: &Table) -> mlua::Result<Option<String>> {
    let rh = region_handle_of(lua, line)?;
    let model = lua.app_data_ref::<Model>().expect("model");
    Ok(model.arena.region(rh).and_then(|r| r.name.clone()))
}

/// `SetStartPoint` and `SetEndPoint(relativePoint [, relativeTo] [, x, y])`: a name or an object,
/// nil the screen; with anything else, or nothing, the frame, the offsets one argument earlier.
fn set_end(lua: &Lua, line: &Table, args: &MultiValue, end: End) -> mlua::Result<()> {
    const ARGUMENTS: &str =
        r#"Arguments: ("relativePoint" [, region or nil] [, offsetX, offsetY])"#;
    let name = name_of(lua, line)?;
    let fail = |message: &str| method_error(name.as_deref(), end.setter(), message);
    let point = args
        .front()
        .and_then(|v| crate::script::binding_abi::optional_string(lua, v))
        .ok_or_else(|| fail(ARGUMENTS))?;
    let point = crate::script::object::point_from_str(&point)
        .ok_or_else(|| fail("Unknown region point"))?;
    let rh = region_handle_of(lua, line)?;
    let (me, owner) = {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        let owner = model.arena.region(rh).map(|r| r.owner);
        let owner = owner.map_or(SCREEN, |h| model.frame_id(h));
        (model.region_id(rh), owner)
    };
    let live = |id: u32| {
        let model = lua.app_data_ref::<Model>().expect("model");
        id == SCREEN || model.id_to_frame.contains_key(&id) || model.id_to_region.contains_key(&id)
    };
    let (to, offsets) = match args.get(1) {
        Some(Value::String(to)) => {
            let to = to.to_string_lossy();
            let target = prefetch_named_target(lua, &to, Some(&region_parent_name(lua, line)));
            let model = lua.app_data_ref::<Model>().expect("model");
            let id = resolve_named_target(&model, &target)
                .ok_or_else(|| fail(&format!("Couldn't find region named '{}'", target.name)))?;
            (id, 2)
        }
        Some(Value::Table(to)) => {
            let id = decode_id(to)
                .map_err(|_| fail("Attempt to find 'this' in non-framescript object"))?;
            if !live(id) {
                return Err(fail("Wrong object type for function"));
            }
            (id, 2)
        }
        Some(Value::Nil) => (SCREEN, 2),
        _ => (owner, 1),
    };
    if to == me {
        return Err(fail("Trying to anchor to itself"));
    }
    let mut model = lua.app_data_mut::<Model>().expect("model");
    if let Some(who) = dependent_name(&model, to, me) {
        return Err(fail(&format!("{who} is dependent on this")));
    }
    let number = |n: usize| args.get(n).and_then(|v| is_number(lua, v.clone()));
    let by = number(offsets).zip(number(offsets + 1));
    let by = by.map_or([0.0; 2], |(x, y)| [x as f32, y as f32]);
    place(&mut model, rh, end, to, point, by.map(Len::Script));
    Ok(())
}

/// `GetStartPoint` and `GetEndPoint`: the point, what it is on (nil the screen) and the offsets;
/// nothing for an end with no place.
fn get_end(lua: &Lua, line: &Table, end: End) -> mlua::Result<MultiValue> {
    let rh = region_handle_of(lua, line)?;
    let (anchor, units) = {
        let model = lua.app_data_ref::<Model>().expect("model");
        let data = model.region_data.get(&rh);
        (
            data.and_then(|d| d.anchors.get(end.point())).copied(),
            model.layout_units(),
        )
    };
    let values = get_point_values(lua, anchor, units, |to| {
        let frame = {
            let model = lua.app_data_ref::<Model>().expect("model");
            model.id_to_frame.contains_key(&to)
        };
        Ok(match (to, frame) {
            (SCREEN, _) => Value::Nil,
            (_, true) => Value::Table(frame_wrapper(lua, to)?),
            (_, false) => Value::Table(region_wrapper(lua, to)?),
        })
    })?;
    // The point of what the end is on stands first, where a region's getter has its own corner.
    let mut values: Vec<Value> = values.into_iter().collect();
    if values.len() > 2 {
        values.swap(0, 2);
        values.remove(2);
    }
    Ok(MultiValue::from_vec(values))
}

/// Whether the cursor is in the rectangle around the segment: half its length and half the width
/// along it from the middle, half the width across, the width the scaled thickness and the hit
/// thickness. The offsets the other types take do not apply.
fn is_mouse_over(lua: &Lua, line: &Table) -> mlua::Result<bool> {
    let rh = region_handle_of(lua, line)?;
    crate::script::object::settle_region(lua, rh);
    let model = lua.app_data_ref::<Model>().expect("model");
    let Some(state) = model.region_data.get(&rh).and_then(state) else {
        return Ok(false);
    };
    let Some(rect) = model.region_rect(rh) else {
        return Ok(false);
    };
    let owner = model.arena.region(rh).map(|r| r.owner);
    let scale = owner.map_or(1.0, |h| crate::script::object::layout_scale(&model, h));
    let [[sx, sy], [ex, ey]] = state.segment(rect);
    let (dx, dy) = (ex - sx, ey - sy);
    let length = dx.hypot(dy);
    let (tx, ty) = if length > 0.0 {
        (dx / length, dy / length)
    } else {
        (1.0, 0.0)
    };
    let (px, py) = crate::script::pointer::cursor_position(&model);
    let (rx, ry) = (px as f32 - (sx + ex) * 0.5, py as f32 - (sy + ey) * 0.5);
    let (along, across) = (rx * tx + ry * ty, ry * tx - rx * ty);
    let width = state.thickness * scale + state.hit;
    Ok(along.abs() <= (length + width) * 0.5 && across.abs() <= width * 0.5)
}

/// The size a tiled line's image repeats over, along the segment and across it (`TileSize`); none
/// for a region that is no line.
pub(super) fn tile_size(model: &Model, rh: RegionHandle) -> Option<[f32; 2]> {
    let line = state(model.region_data.get(&rh)?)?;
    let length = model
        .region_rect(rh)
        .map_or(0.0, |r| r.width().hypot(r.height()));
    Some([length, line.thickness])
}

/// `frame:CreateLine([name, drawLayer, templateName, subLevel])`.
fn create(lua: &Lua, frame: &Table, args: &MultiValue) -> mlua::Result<Table> {
    const USAGE: &str =
        "Usage: local line = self:CreateLine([name, drawLayer, templateName, subLevel])";
    let bad = |n: usize, detail: &str| {
        mlua::Error::runtime(format!(
            "bad argument #{n} to `CreateLine' ({detail}{USAGE})"
        ))
    };
    let arg = |n: usize| args.get(n).filter(|v| !matches!(v, Value::Nil));
    let is_text = |v: &Value| matches!(v, Value::String(_) | Value::Number(_) | Value::Integer(_));
    if arg(0).is_some_and(|v| !is_text(v)) {
        return Err(bad(1, ""));
    }
    let known_layer = |v: &Value| match v {
        Value::String(s) => {
            crate::script::object::draw_layer_from_str(&s.to_string_lossy()).is_some()
        }
        _ => false,
    };
    if arg(1).is_some_and(|v| !known_layer(v)) {
        return Err(bad(2, ""));
    }
    if arg(2).is_some_and(|v| !is_text(v)) {
        return Err(bad(3, ""));
    }
    if let Some(level) = arg(3) {
        let level = is_number(lua, level.clone()).ok_or_else(|| bad(4, ""))?;
        if !(-128.0..=127.0).contains(&level) {
            return Err(bad(4, "outside of expected range -128 to 127 - "));
        }
        if !(-8..=7).contains(&(level as i32)) {
            let name = {
                let h = crate::script::object::frame_handle_of(lua, frame)?;
                let model = lua.app_data_ref::<Model>().expect("model");
                model.arena.frame(h).and_then(|f| f.name.clone())
            };
            let message = "Sublevel must be between -8 and 7";
            let method = Some("CreateLine");
            return Err(pending_error(lua, name.as_deref(), method, message));
        }
    }
    let nth = |n: usize| args.get(n).cloned().unwrap_or(Value::Nil);
    let line: Table = own_methods::call(lua, frame, "CreateTexture", (nth(0), nth(1), nth(2)))?;
    make(lua, &line)?;
    let template = match arg(2) {
        Some(v) => crate::script::binding_abi::optional_string(lua, v).filter(|t| !t.is_empty()),
        None => None,
    };
    if let Some(template) = template {
        crate::loader::line::apply_template(lua, &line, &template)?;
        place_the_rest(lua, &line)?;
    }
    Ok(line)
}

/// The number a thickness setter takes.
fn thickness_arg(lua: &Lua, value: Value, method: &str) -> mlua::Result<f32> {
    match is_number(lua, value) {
        Some(n) => Ok(n as f32),
        None => Err(mlua::Error::runtime(format!(
            "bad argument #1 to `{method}' (Usage: self:{method}(thickness))"
        ))),
    }
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let methods = RegionType::Line.methods(lua)?;
    for (name, end) in [("SetStartPoint", End::Start), ("SetEndPoint", End::End)] {
        let set = lua.create_function(move |lua, (line, args): (Table, MultiValue)| {
            set_end(lua, &line, &args, end)?;
            Ok(MultiValue::new())
        })?;
        methods.set(name, set)?;
    }
    for (name, end) in [("GetStartPoint", End::Start), ("GetEndPoint", End::End)] {
        let get = lua.create_function(move |lua, line: Table| get_end(lua, &line, end))?;
        methods.set(name, get)?;
    }
    for (setter, getter, hit) in [
        ("SetThickness", "GetThickness", false),
        ("SetHitRectThickness", "GetHitRectThickness", true),
    ] {
        let set = lua.create_function(move |lua, (line, value): (Table, Value)| {
            let value = thickness_arg(lua, value, setter)?;
            edit(lua, &line, |state| {
                *(if hit {
                    &mut state.hit
                } else {
                    &mut state.thickness
                }) = value;
            })?;
            Ok(MultiValue::new())
        })?;
        methods.set(setter, set)?;
        let get = lua.create_function(move |lua, line: Table| {
            read(lua, &line, |s| if hit { s.hit } else { s.thickness })
        })?;
        methods.set(getter, get)?;
    }
    let clear = lua.create_function(|lua, line: Table| {
        let rh = region_handle_of(lua, &line)?;
        unplace(&mut lua.app_data_mut::<Model>().expect("model"), rh);
        Ok(MultiValue::new())
    })?;
    methods.set("ClearAllPoints", clear)?;
    let over = lua.create_function(|lua, line: Table| is_mouse_over(lua, &line))?;
    methods.set("IsMouseOver", over)?;
    let frames: Table = lua.named_registry_value(crate::script::REG_FRAME_METHODS)?;
    let create =
        lua.create_function(|lua, (frame, args): (Table, MultiValue)| create(lua, &frame, &args))?;
    frames.set("CreateLine", create)
}
