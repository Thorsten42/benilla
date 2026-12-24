//! What the pointer can hit in a ClassicAPI client, a frame or a region with input, and the one
//! order both are walked in. The later client sorts them all by one draw order key: strata, then
//! level, then the frame under every region of its level, then the region's draw layer, a font
//! string over a texture, and the region drawn later on top.
//!
//! Deviation: two textures of one level and layer are ordered by when they were made, not by their
//! device texture as the draw batches them, because the device texture is the renderer's and not
//! known here.
//!
//! Follows ClassicAPI's `frame/RegionInput.cpp`, `frame/MotionFocus.cpp`, `frame/MouseInput.cpp`.

use mlua::Lua;

use crate::order;
use crate::script::pointer::frame_contains;
use crate::script::Model;
use crate::widget::{FrameHandle, RegionHandle, RegionKind};

/// A frame or a region the pointer can hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Frame(FrameHandle),
    Region(RegionHandle),
}

/// The draw order key, higher on top: strata, level, 0 for a frame or the draw layer + 1 for a
/// region, a font string over a texture, then the region made later.
pub(crate) type Key = (u8, u16, u8, u8, u32);

pub(super) fn frame_key(model: &Model, h: FrameHandle) -> Option<Key> {
    let f = model.arena.frame(h)?;
    Some((f.strata as u8, f.level, 0, 0, 0))
}

pub(super) fn region_key(model: &Model, rh: RegionHandle) -> Option<Key> {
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

/// Whether frame `h` takes the point `at`, as the hover sweep asks each frame of the mouse index.
pub(super) fn takes_point(lua: &Lua, model: &Model, h: FrameHandle, (x, y): (f32, f32)) -> bool {
    model.arena.is_mouse_enabled(h)
        && !model.nameplates.vetoes(h)
        && frame_contains(model, h, x, y)
        && crate::script::nameplate::pfui::takes_hit(lua, model, h, x, y)
}

/// The objects that take an event at the cursor, top first: the next one taken is the region of
/// `regions` (hit ones, top first) that draws over the next frame `takes` admits, or that frame,
/// and the walk goes on while the last one taken propagates the event.
pub(super) fn walk(
    model: &Model,
    takes: impl Fn(FrameHandle) -> bool,
    regions: Vec<(Key, RegionHandle)>,
    propagates: impl Fn(Target) -> bool,
) -> Vec<Target> {
    let sorted = order::pick_order(&model.arena);
    let mut frames = order::probe_order(&sorted).filter(|&h| takes(h));
    let mut regions = regions.into_iter().peekable();
    let mut frame = frames.next();
    let mut list = Vec::new();
    loop {
        let under = frame.and_then(|h| frame_key(model, h));
        let over = regions.next_if(|&(key, _)| under.is_none_or(|under| key > under));
        let taken = match (over, frame) {
            (Some((_, rh)), _) => Target::Region(rh),
            (None, Some(h)) => Target::Frame(h),
            (None, None) => return list,
        };
        list.push(taken);
        if !propagates(taken) {
            return list;
        }
        if let Target::Frame(_) = taken {
            frame = frames.next();
        }
    }
}
