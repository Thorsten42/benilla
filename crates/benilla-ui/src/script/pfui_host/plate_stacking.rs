//! What stacking nameplates need of the widget layer: the box each plate stacks by, made from what
//! the plate draws or what the frame a script names with `SetStackingBoundsFrame` draws, and the
//! draw order, in which a plate that covers another one is raised above it. The app's seat pass
//! (`benilla_app`'s `pfui::plate_stacking`) moves the plates.
//!
//! The levels are raised for the draw and the mouse alone: a frame's own level, which scripts read
//! and write, stays as it is, as the DLL raises after the last `OnUpdate` and lowers after the
//! draw.
//!
//! Follows ClassicAPI's `nameplate/Stacking.cpp`, `nameplate/DrawOrder.cpp` and
//! `frame/BoundsRect.cpp`.
// Deviation: a raised plate keeps its place among the frames of the level it is raised to, where
// the DLL's level setter links it behind them; only an addon's own frame in the WORLD stratum at
// just that level can tell.

use super::Plates;
use crate::layout::Rect;
use crate::script::{Model, UiScript};
use crate::widget::{FrameHandle, KindState, RegionKind};
use mlua::{Lua, Table, Value};

/// The rect a plate's stacking box is made from: its edges from the plate's top centre, x to the
/// right and y up, in the root's units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlateBox {
    pub left: f32,
    pub right: f32,
    pub bottom: f32,
    pub top: f32,
}

/// One plate's place in the draw order: by focus, then the farthest first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlateDepth {
    pub guid: u64,
    /// 4 the target, 3 the soft enemy, 2 the soft friend, 1 the soft interact unit, 0 any other.
    pub focus: u8,
    /// From the camera to the unit, squared.
    pub distance_sq: f32,
}

/// How one frame stands above its own level for the draw, and where among its level's frames it
/// takes the mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Raised {
    pub(crate) by: u16,
    /// From the front plate back, each plate's frames in the order the level setter reaches them.
    pub(crate) place: u32,
}

impl UiScript {
    /// What `guid`'s plate draws, or what its stacking bounds frame draws while that frame is the
    /// plate's child; `None` while that is nothing, or the plate is not laid out yet.
    pub fn nameplate_box(&self, guid: u64) -> Option<PlateBox> {
        let model = self.model_ref();
        let slot = *model.nameplates.assigned.get(&guid)?;
        let plate = model.nameplates.plates.get(slot)?.frame;
        let bounds = self
            .lua()
            .app_data_ref::<Plates>()
            .and_then(|plates| plates.bounds.get(&plate).copied())
            .filter(|&b| {
                model
                    .arena
                    .frame(b)
                    .is_some_and(|f| f.parent == Some(plate))
            });
        let whole = model.frame_rect(plate)?;
        let drawn = measure(&model, bounds.unwrap_or(plate), true)?;
        let (x, top) = ((whole.left + whole.right) * 0.5, whole.top);
        Some(PlateBox {
            left: drawn.left - x,
            right: drawn.right - x,
            bottom: drawn.bottom - top,
            top: drawn.top - top,
        })
    }

    /// The number in `guid`'s `nameplateN` token, `None` while it has none (`Events::IndexOf`).
    pub fn nameplate_number(&self, guid: u64) -> Option<usize> {
        let plates = self.lua().app_data_ref::<Plates>()?;
        plates.slots.iter().position(|&g| g == guid).map(|i| i + 1)
    }

    /// The plates to order for the draw while they stack; none leaves 1.12's order.
    pub fn order_nameplates(&mut self, depths: Vec<PlateDepth>) {
        if let Some(mut plates) = self.lua().app_data_mut::<Plates>() {
            plates.depths = depths;
        }
    }
}

/// Grows `rect` by `own`.
fn grow(rect: &mut Rect, own: Option<Rect>) {
    let Some(own) = own else { return };
    rect.left = own.left.min(rect.left);
    rect.right = own.right.max(rect.right);
    rect.bottom = own.bottom.min(rect.bottom);
    rect.top = own.top.max(rect.top);
}

fn add_bounds(model: &Model, frame: FrameHandle, content_only: bool, rect: &mut Rect) {
    let Some(f) = model.arena.frame(frame) else {
        return;
    };
    if !content_only {
        grow(rect, model.frame_rect(frame));
    }
    for &rh in &f.regions {
        let Some(region) = model.arena.region(rh).filter(|r| !r.detached) else {
            continue;
        };
        let data = model.region_data.get(&rh);
        if data.is_some_and(|d| d.hidden) {
            continue;
        }
        // `HasContent`: a font string with text or a texture with an image.
        let content = data.is_some_and(|d| match region.kind {
            RegionKind::FontString => d.text.as_deref().is_some_and(|t| !t.is_empty()),
            _ => d.tex.id().is_some() || d.portrait_unit.is_some(),
        });
        if !content_only || content {
            grow(rect, model.region_rect(rh));
        }
    }
    // A scroll frame's scroll child, which draws clipped, is left out.
    let scroll_child = match &f.kind_state {
        KindState::Scroll(s) => s.child,
        _ => None,
    };
    for &child in &f.children {
        if Some(child) != scroll_child && model.arena.frame(child).is_some_and(|c| c.shown) {
            add_bounds(model, child, content_only, rect);
        }
    }
}

/// `BoundsRect::Of`, or with `content_only` `OfContent`: the smallest rect that holds `frame`, its
/// shown regions and its shown child frames, or what they draw, in the root's units, from a seed of
/// {FLT_MAX, FLT_MAX, 0, 0}; `None` when that is empty.
fn measure(model: &Model, frame: FrameHandle, content_only: bool) -> Option<Rect> {
    let mut rect = Rect {
        left: f32::MAX,
        bottom: f32::MAX,
        right: 0.0,
        top: 0.0,
    };
    add_bounds(model, frame, content_only, &mut rect);
    (rect.top > rect.bottom && rect.right > rect.left).then_some(rect)
}

/// The levels `frame` and its shown children draw at (`AddLevels`): a child of another stratum does
/// not follow its parent's level, so it does not count.
fn add_levels(model: &Model, frame: FrameHandle, low: &mut i32, high: &mut i32) {
    let Some(f) = model.arena.frame(frame) else {
        return;
    };
    let level = i32::from(f.level);
    *low = level.min(*low);
    *high = level.max(*high);
    for &child in &f.children {
        let follows = model
            .arena
            .frame(child)
            .is_some_and(|c| c.effective_visible && c.strata == f.strata);
        if follows {
            add_levels(model, child, low, high);
        }
    }
}

/// One plate of the draw order, back to front.
struct Drawn {
    frame: FrameHandle,
    rect: Rect,
    low: i32,
    high: i32,
    by: i32,
}

fn intersects(a: &Rect, b: &Rect) -> bool {
    a.left < b.right && b.left < a.right && a.bottom < b.top && b.bottom < a.top
}

/// The frames to raise and by how much, back to front: each plate that covers another just above
/// every one it covers, by its whole range of levels; the bottom plate of a pile by one, which
/// puts it behind the others for the mouse too; and past the highest every chat bubble.
fn raises(model: &Model, plates: &Plates) -> Vec<(FrameHandle, u16)> {
    let mut order: Vec<_> = plates
        .depths
        .iter()
        .filter_map(|depth| {
            let slot = *model.nameplates.assigned.get(&depth.guid)?;
            let frame = model.nameplates.plates.get(slot)?.frame;
            let rect = measure(model, frame, false)?;
            let number = plates.slots.iter().position(|&g| g == depth.guid);
            Some((depth, number.map_or(0, |i| i + 1), frame, rect))
        })
        .collect();
    order.sort_by(|a, b| {
        (a.0.focus.cmp(&b.0.focus))
            .then(b.0.distance_sq.total_cmp(&a.0.distance_sq))
            .then(a.1.cmp(&b.1))
    });
    let mut drawn: Vec<Drawn> = order
        .into_iter()
        .map(|(_, _, frame, rect)| {
            let (mut low, mut high) = (i32::MAX, i32::MIN);
            add_levels(model, frame, &mut low, &mut high);
            Drawn {
                frame,
                rect,
                low,
                high,
                by: 0,
            }
        })
        .collect();
    let mut top = 0;
    for i in 0..drawn.len() {
        let by = (0..drawn.len())
            .filter(|&k| k != i && intersects(&drawn[i].rect, &drawn[k].rect))
            .map(|k| {
                if k < i {
                    drawn[k].high + drawn[k].by + 1 - drawn[i].low
                } else {
                    1
                }
            })
            .fold(0, i32::max);
        drawn[i].by = by;
        top = top.max(drawn[i].high + by);
    }
    let level = |by: i32| u16::try_from(by).unwrap_or(u16::MAX);
    let mut out: Vec<(FrameHandle, u16)> = drawn
        .iter()
        .filter(|p| p.by > 0)
        .map(|p| (p.frame, level(p.by)))
        .collect();
    if out.is_empty() {
        return out;
    }
    // The first bubble is the farthest, at the lowest level (`RaiseBubbles`).
    let bubbles = crate::script::chat_bubble::active_frames(model);
    let lowest = bubbles.first().and_then(|&b| model.arena.frame(b));
    if let Some(by) = lowest.map(|f| top + 1 - i32::from(f.level)) {
        if by > 0 {
            out.extend(bubbles.into_iter().map(|b| (b, level(by))));
        }
    }
    out
}

/// Ahead of the draw list's walk (`BeforeDraw`): the raises for this frame's rects.
pub(crate) fn before_draw(lua: &Lua) {
    let Some(plates) = lua.app_data_ref::<Plates>() else {
        return;
    };
    let mut model = lua.app_data_mut::<Model>().expect("model");
    let raised = if plates.depths.is_empty() {
        Vec::new()
    } else {
        raises(&model, &plates)
    };
    model.arena.set_raised(&raised);
}

const BOUNDS_USAGE: &str = "Usage: self:SetStackingBoundsFrame(frame)";

/// `plate:SetStackingBoundsFrame(frame)`, a method of every button as a plate has no method table
/// of its own: the plate keeps the frame until it is given another, also when it goes on to show
/// another unit.
pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.named_registry_value::<Table>(crate::script::button::REG_BUTTON_METHODS)?
        .set(
            "SetStackingBoundsFrame",
            lua.create_function(|lua, (this, frame): (Table, Value)| {
                let plate = crate::script::object::frame_handle_of(lua, &this)?;
                let bounds = match &frame {
                    Value::Table(t) => crate::script::object::frame_handle_of(lua, t).ok(),
                    _ => None,
                };
                let is_plate = lua
                    .app_data_ref::<Model>()
                    .expect("model")
                    .nameplates
                    .is_plate(plate);
                let Some(bounds) = bounds.filter(|_| is_plate) else {
                    return Err(mlua::Error::runtime(BOUNDS_USAGE));
                };
                if let Some(mut plates) = lua.app_data_mut::<Plates>() {
                    plates.bounds.insert(plate, bounds);
                }
                Ok(())
            })?,
        )
}
