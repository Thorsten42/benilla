//! ClassicAPI's drawn-quad state on textures and font strings, which 1.12 draws as their upright
//! rect: a texture's `SetRotation` turns its four drawn corners about a pivot and
//! `SetVertexOffset` then moves each one (the two compose, in that order); a font string's
//! `SetRotation` turns its glyphs about a point of their box, its measure and anchors upright; a
//! `Line` (`frame:CreateLine`) draws the quad around the segment between its endpoints, its
//! thickness wide; and a texture's nine-slice margins cut it into pieces whose corners keep their
//! image size while the middle stretches or, tiled, repeats.
//!
//! A line's endpoints are the region's own anchors: `TOPLEFT` at the start and `BOTTOMRIGHT` at
//! the end (`benilla-pfui`'s `SetStartPoint`/`SetEndPoint`), as the DLL anchors the line's two
//! corners to its endpoint frames, so the rect's top-left is the start and its bottom-right the
//! end, unnormalized.
//!
//! The extract reads the state at each pass ([`pieces`], [`text_rotation`]) in the root's units
//! (script units at scale 1), where a region's local unit is its effective scale; the renderer
//! draws each piece with its own corners, coordinates and colours.
//!
//! Follows ClassicAPI's `texture/Transform.cpp`, `texture/Line.cpp`, `texture/Slice.cpp`.

// Deviation: a turned texture piece or font string draws uncut by a scroll frame's or a clipping
// parent's rect, and a turned string's link spans stay upright, because benilla's pass clips
// upright quads only (an upright piece, a slice of an unturned texture, is still cut).
// Deviation: a line's rect is its endpoints unnormalized, so `GetLeft` can read more than
// `GetRight` (the DLL swaps them), because the line keeps its endpoints as its own anchors.
// Deviation: `GetCorners` answers the region's own script units, y up; the DLL answers its
// internal layout space, because benilla keeps no corner array.
// Deviation: `GetGlyphVerts` answers the string's rect turned, not its glyphs' corners, because the
// glyphs are laid out by the renderer.
// Deviation: a slice's piece colours blend as floats where the DLL rounds each to a byte, because
// the renderer takes float colours.

use crate::layout::Rect;
use crate::script::region::region_handle_of;
use crate::script::types::{RegionData, ShapePiece, TexCoords};
use crate::script::Model;
use mlua::{Lua, MultiValue, Table, Value};

/// Registry key of the table `modern_widgets.lua` takes.
pub const SHAPE_ENGINE: &str = "benilla.pfui.shape_engine";

/// The DLL's corner slots for vertex offsets: BL, TL, BR, TR (`VertexSlot`).
const BL: usize = 0;
const TL: usize = 1;
const BR: usize = 2;
const TR: usize = 3;
/// The squared length below which a line has no direction: 2^-22 (`kEpsilon`).
const LINE_EPSILON: f32 = 1.0 / 4_194_304.0;
/// The most pieces a tiled texture lays out before it draws stretched (`kMaxQuads`).
const MAX_PIECES: f64 = 4096.0;
/// A line's thickness when made, in script units (`PixelToInternal(4.0f)`).
const LINE_THICKNESS: f32 = 4.0;

/// One region's drawn-quad state ([`RegionData::shape`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RegionShape {
    /// Radians, counter-clockwise on screen; 0 is no rotation.
    pub(crate) angle: f32,
    /// The rotation's pivot as fractions across and up the rect.
    pub(crate) pivot: [f32; 2],
    /// Each corner's offset in the region's own units, +y up, by slot BL, TL, BR, TR.
    pub(crate) offsets: [[f32; 2]; 4],
    /// The region is a `Line`.
    pub(crate) line: Option<LineState>,
    /// Nine-slice margins and mode, present once either was set.
    pub(crate) slice: Option<SliceState>,
}

impl Default for RegionShape {
    fn default() -> Self {
        RegionShape {
            angle: 0.0,
            pivot: [0.5, 0.5],
            offsets: [[0.0; 2]; 4],
            line: None,
            slice: None,
        }
    }
}

impl RegionShape {
    fn offset(&self) -> bool {
        self.offsets.iter().flatten().any(|&v| v != 0.0)
    }

    /// Whether the transform moves a corner (`Xf::active`).
    fn transformed(&self) -> bool {
        self.angle != 0.0 || self.offset()
    }
}

/// A line's widths, in script units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LineState {
    /// Drawn across the segment, times the region's scale.
    pub(crate) thickness: f32,
    /// Added to the drawn width for the mouse, never scaled.
    pub(crate) hit: f32,
}

/// A texture's slice block (`Slice.cpp`'s `State`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SliceState {
    /// Image pixels from the coordinates' edges: left, top, right, bottom.
    pub(crate) margins: [u32; 4],
    /// `Enum.UITextureSliceMode`: 0 stretched, 1 tiled.
    pub(crate) mode: u8,
}

/// A font string's glyph rotation for the extract: radians, then the pivot.
pub(crate) fn text_rotation(data: &RegionData) -> Option<[f32; 3]> {
    let shape = data.shape.as_deref()?;
    (shape.angle != 0.0).then_some([shape.angle, shape.pivot[0], shape.pivot[1]])
}

/// The texture's coordinates at its corners `[TL, TR, BR, BL]`.
fn base_uv(coords: Option<TexCoords>) -> [[f32; 2]; 4] {
    match coords {
        None => [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        Some(TexCoords::Rect([l, r, t, b])) => [[l, t], [r, t], [r, b], [l, b]],
        Some(TexCoords::Corners(c)) => c,
    }
}

/// The rect's corners `[TL, TR, BR, BL]`, unnormalized (a line's start is its top-left).
fn rect_corners(r: Rect) -> [[f32; 2]; 4] {
    [
        [r.left, r.top],
        [r.right, r.top],
        [r.right, r.bottom],
        [r.left, r.bottom],
    ]
}

/// The transformed corners `[TL, TR, BR, BL]`: turned about the pivot, then moved by the
/// offsets, `k` root units to a local unit (`Targets`).
fn transformed_corners(shape: &RegionShape, r: Rect, k: f32) -> [[f32; 2]; 4] {
    let cx = r.left + shape.pivot[0] * (r.right - r.left);
    let cy = r.bottom + shape.pivot[1] * (r.top - r.bottom);
    let (s, c) = shape.angle.sin_cos();
    let at = |[x, y]: [f32; 2], slot: usize| {
        let (dx, dy) = (x - cx, y - cy);
        let [ox, oy] = shape.offsets[slot];
        [cx + dx * c - dy * s + ox * k, cy + dx * s + dy * c + oy * k]
    };
    let [tl, tr, br, bl] = rect_corners(r);
    [at(tl, TL), at(tr, TR), at(br, BR), at(bl, BL)]
}

/// A line's corners `[TL, TR, BR, BL]`: the segment from the rect's top-left to its bottom-right
/// widened by half the thickness along its left normal, so the texture's u runs from the start;
/// each offset then moves its corner along the line (x) and to its right (+y) (`WriteQuad`).
fn line_corners(shape: &RegionShape, line: LineState, r: Rect, k: f32) -> [[f32; 2]; 4] {
    let (sx, sy, ex, ey) = (r.left, r.top, r.right, r.bottom);
    let (dx, dy) = (ex - sx, ey - sy);
    let len2 = dx * dx + dy * dy;
    let len = len2.sqrt();
    let (mut nx, mut ny) = (-dy, dx);
    if len2 > LINE_EPSILON {
        nx /= len;
        ny /= len;
    }
    let half = line.thickness * 0.5 * k;
    nx *= half;
    ny *= half;
    let offsets = len2 > LINE_EPSILON && shape.offset();
    let (tx, ty) = if len > 0.0 {
        (dx / len, dy / len)
    } else {
        (1.0, 0.0)
    };
    let at = |x: f32, y: f32, slot: usize| {
        if !offsets {
            return [x, y];
        }
        let [ox, oy] = shape.offsets[slot].map(|v| v * k);
        [x + ox * tx + oy * ty, y + ox * ty - oy * tx]
    };
    [
        at(sx + nx, sy + ny, TL),
        at(ex + nx, ey + ny, TR),
        at(ex - nx, ey - ny, BR),
        at(sx - nx, sy - ny, BL),
    ]
}

/// The quads the texture draws instead of its rect, `None` for the rect itself: `rect` in the
/// root's units, `scale` the region's effective scale (one local unit in root units).
pub(crate) fn pieces(
    model: &Model,
    data: &RegionData,
    rect: Option<Rect>,
    scale: f32,
) -> Option<Vec<ShapePiece>> {
    let shape = data.shape.as_deref()?;
    let r = rect?;
    let uv = base_uv(data.tex_coords);
    let colors = data.gradient.map(|g| g.vertex_colors());
    let corners = match shape.line {
        Some(line) => line_corners(shape, line, r, scale),
        None if shape.transformed() => transformed_corners(shape, r, scale),
        None => rect_corners(r),
    };
    // A texture repeating its file draws unsliced (`Grid`: `Texture::Wrap::Tiles`).
    if let Some(slice) = shape.slice.filter(|_| !data.tex.wrap()) {
        if let Some(cut) = slice_pieces(model, data, slice, corners, uv, colors, scale) {
            return Some(cut);
        }
    }
    if shape.line.is_none() && !shape.transformed() {
        return None;
    }
    Some(vec![ShapePiece {
        corners,
        uv,
        colors,
    }])
}

/// One axis of the slice: screen fractions `s1`, `s2`, image fractions `p1`, `p2`, the middle's
/// repeat as a screen fraction and how many repeats fit (`Cuts`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cuts {
    s1: f32,
    s2: f32,
    p1: f32,
    p2: f32,
    tile: f32,
    repeats: f64,
}

/// `Axis`: margins `low` and `high` of an image `image` pixels long drawn `drawn` units long.
fn axis(low: f32, high: f32, image: f32, drawn: f32) -> Cuts {
    if low <= 0.0 && high <= 0.0 {
        return Cuts {
            s1: 0.0,
            s2: 1.0,
            p1: 0.0,
            p2: 1.0,
            tile: 1.0,
            repeats: 1.0,
        };
    }
    let shown_low = low.min(image);
    let shown_high = high.min(image);
    let (mut screen_low, mut screen_high) = (shown_low, shown_high);
    if screen_low + screen_high > drawn {
        let k = drawn / (screen_low + screen_high);
        screen_low *= k;
        screen_high *= k;
    }
    let s1 = screen_low / drawn;
    let s2 = 1.0 - screen_high / drawn;
    let middle_pixels = (image - shown_low - shown_high).abs();
    let tile = middle_pixels / drawn;
    let middle = s2 - s1;
    let one_texel = middle_pixels <= 1.0 + 1e-4;
    let repeats = if !one_texel && tile > 0.0 && middle > 0.0 {
        (f64::from(middle) / f64::from(tile) - 1e-4).ceil().max(1.0)
    } else {
        1.0
    };
    Cuts {
        s1,
        s2,
        p1: shown_low / image,
        p2: 1.0 - shown_high / image,
        tile,
        repeats,
    }
}

/// `Lay`: the axis's segments as `(s0, s1, p0, p1)`, the middle repeated `repeats` times with the
/// last repeat cropped.
fn lay(c: Cuts, repeats: usize) -> Vec<[f32; 4]> {
    let mut out = vec![[0.0, c.s1, 0.0, c.p1]];
    if repeats <= 1 {
        out.push([c.s1, c.s2, c.p1, c.p2]);
    } else {
        for k in 0..repeats {
            let s0 = c.s1 + k as f32 * c.tile;
            let s1 = if k == repeats - 1 { c.s2 } else { s0 + c.tile };
            let share = ((s1 - s0) / c.tile).min(1.0);
            out.push([s0, s1, c.p1, c.p1 + (c.p2 - c.p1) * share]);
        }
    }
    out.push([c.s2, 1.0, c.p2, 1.0]);
    out
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
}

/// The bilinear blend of four values in the DLL's order UL, LL, UR, LR at `u` across and `v`
/// down (`Blend`).
fn blend<const N: usize>(c: &[[f32; N]; 4], u: f32, v: f32) -> [f32; N] {
    let w = [(1.0 - u) * (1.0 - v), (1.0 - u) * v, u * (1.0 - v), u * v];
    std::array::from_fn(|i| (0..4).map(|k| w[k] * c[k][i]).sum())
}

/// The slice grid (`Plan` and `Fill`), `None` when the texture draws unsliced: no image size
/// known yet, coordinates turned a quarter, no margins left on either axis.
fn slice_pieces(
    model: &Model,
    data: &RegionData,
    slice: SliceState,
    corners: [[f32; 2]; 4],
    uv: [[f32; 2]; 4],
    colors: Option<[[f32; 4]; 4]>,
    unit: f32,
) -> Option<Vec<ShapePiece>> {
    let path = data.tex.path().as_deref()?;
    let (fw, fh) = model
        .texture_size_probe
        .as_ref()
        .and_then(|probe| probe(path))
        .filter(|(w, h)| *w > 0 && *h > 0)?;
    // Ours run TL, TR, BR, BL; the DLL's UL, LL, UR, LR.
    let order = |q: [[f32; 2]; 4]| [q[0], q[3], q[1], q[2]];
    let (c4, u4) = (order(corners), order(uv));
    // A NaN span counts as none, as the DLL's `!(span > eps)`.
    let spans = |d: f32| d.abs() > 1e-6;
    if !spans(u4[2][0] - u4[0][0]) || !spans(u4[1][1] - u4[0][1]) {
        return None;
    }
    let image_w = fw as f32 * distance(u4[0], u4[2]);
    let image_h = fh as f32 * distance(u4[0], u4[1]);
    let mut drawn_w = distance(c4[0], c4[2]) / unit;
    let mut drawn_h = distance(c4[0], c4[1]) / unit;
    if !(image_w > 0.0 && image_h > 0.0 && drawn_w > 0.0 && drawn_h > 0.0) {
        return None;
    }
    let [mut left, mut top, mut right, mut bottom] = slice.margins.map(|m| m as f32);
    if drawn_w <= image_w {
        left = 0.0;
        right = 0.0;
    }
    if drawn_h <= image_h {
        top = 0.0;
        bottom = 0.0;
    }
    if left == 0.0 && right == 0.0 {
        drawn_h *= image_w / drawn_w;
    }
    if top == 0.0 && bottom == 0.0 {
        drawn_w *= image_h / drawn_h;
    }
    if left == 0.0 && right == 0.0 && top == 0.0 && bottom == 0.0 {
        return None;
    }
    let x = axis(left, right, image_w, drawn_w);
    let y = axis(top, bottom, image_h, drawn_h);
    let (mut across, mut down) = (1, 1);
    if slice.mode == 1 && (x.repeats + 2.0) * (y.repeats + 2.0) <= MAX_PIECES {
        across = x.repeats as usize;
        down = y.repeats as usize;
    }
    let colors4 = colors.map(|c| [c[0], c[3], c[1], c[2]]);
    let mut out = Vec::new();
    for row in lay(y, down) {
        for col in lay(x, across) {
            // Zero-width pieces draw nothing; the DLL keeps their records.
            if col[1] <= col[0] || row[1] <= row[0] {
                continue;
            }
            // UL, LL, UR, LR of the piece.
            let xs = [col[0], col[0], col[1], col[1]];
            let ys = [row[0], row[1], row[0], row[1]];
            let xp = [col[2], col[2], col[3], col[3]];
            let yp = [row[2], row[3], row[2], row[3]];
            let pos: [[f32; 2]; 4] = std::array::from_fn(|v| blend(&c4, xs[v], ys[v]));
            let tex: [[f32; 2]; 4] = std::array::from_fn(|v| blend(&u4, xp[v], yp[v]));
            let tint = colors4.map(|c| {
                let each: [[f32; 4]; 4] = std::array::from_fn(|v| blend(&c, xs[v], ys[v]));
                [each[0], each[2], each[3], each[1]]
            });
            out.push(ShapePiece {
                corners: [pos[0], pos[2], pos[3], pos[1]],
                uv: [tex[0], tex[2], tex[3], tex[1]],
                colors: tint,
            });
        }
    }
    Some(out)
}

/// Edits the region's shape, then drops a transform that moves nothing (pivot included, as the
/// DLL erases the record) and a shape left empty.
fn edit(lua: &Lua, region: &Table, f: impl FnOnce(&mut RegionShape)) -> mlua::Result<()> {
    let rh = region_handle_of(lua, region)?;
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    let data = model.region_data.entry(rh).or_default();
    let shape = data.shape.get_or_insert_with(Default::default);
    f(shape);
    if !shape.transformed() {
        shape.angle = 0.0;
        shape.pivot = [0.5, 0.5];
    }
    if **shape == RegionShape::default() {
        data.shape = None;
    }
    Ok(())
}

fn read<T>(lua: &Lua, region: &Table, f: impl FnOnce(&RegionShape) -> T) -> mlua::Result<T> {
    let rh = region_handle_of(lua, region)?;
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let default = RegionShape::default();
    let shape = model
        .region_data
        .get(&rh)
        .and_then(|d| d.shape.as_deref())
        .unwrap_or(&default);
    Ok(f(shape))
}

fn numbers(values: impl IntoIterator<Item = f64>) -> MultiValue {
    values.into_iter().map(Value::Number).collect()
}

/// The region's resolved rect in its own script units (the root's over its scale), settled
/// first as `GetLeft` is; `None` while it has none.
fn local_rect(lua: &Lua, region: &Table) -> mlua::Result<Option<(Rect, f32)>> {
    let rh = region_handle_of(lua, region)?;
    crate::script::object::settle_region(lua, rh);
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let scale = model
        .arena
        .region(rh)
        .map(|r| crate::script::object::layout_scale(&model, r.owner))
        .unwrap_or(1.0);
    Ok(model.region_rect(rh).map(|r| (r, scale)))
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let engine = lua.create_table()?;
    // `setRotation(region, angle [, cx, cy])`: the pivot only with both.
    engine.set(
        "setRotation",
        lua.create_function(
            |lua, (region, angle, cx, cy): (Table, f32, Option<f32>, Option<f32>)| {
                edit(lua, &region, |s| {
                    s.angle = angle;
                    if let (Some(x), Some(y)) = (cx, cy) {
                        s.pivot = [x, y];
                    }
                })
            },
        )?,
    )?;
    engine.set(
        "rotation",
        lua.create_function(|lua, region: Table| read(lua, &region, |s| s.angle))?,
    )?;
    // `setVertexOffset(texture, slot, x, y)`, the slot BL 0, TL 1, BR 2, TR 3.
    engine.set(
        "setVertexOffset",
        lua.create_function(|lua, (texture, slot, x, y): (Table, usize, f32, f32)| {
            edit(lua, &texture, |s| s.offsets[slot.min(3)] = [x, y])
        })?,
    )?;
    engine.set(
        "vertexOffset",
        lua.create_function(|lua, (texture, slot): (Table, usize)| {
            read(lua, &texture, |s| {
                let [x, y] = s.offsets[slot.min(3)];
                (x, y)
            })
        })?,
    )?;
    // `corners(texture)`: the drawn corners BL, TL, BR, TR as x, y, then the rect's bottom,
    // left, top and right, in the region's units; zeros while it has no rect.
    engine.set(
        "corners",
        lua.create_function(|lua, texture: Table| {
            let Some((r, scale)) = local_rect(lua, &texture)? else {
                return Ok(numbers([0.0; 12]));
            };
            let drawn = read(lua, &texture, |s| match s.line {
                Some(line) => line_corners(s, line, r, scale),
                None if s.transformed() => transformed_corners(s, r, scale),
                None => rect_corners(r),
            })?;
            let [tl, tr, br, bl] = drawn;
            let local = |v: f32| f64::from(v / scale);
            Ok(numbers(
                [bl, tl, br, tr]
                    .into_iter()
                    .flat_map(|[x, y]| [local(x), local(y)])
                    .chain([r.bottom, r.left, r.top, r.right].map(local)),
            ))
        })?,
    )?;
    // `glyphBox(fontString)`: the string's rect turned by its rotation, as the first glyph's
    // corners BL, TL, BR, TR, then the box around them.
    engine.set(
        "glyphBox",
        lua.create_function(|lua, fs: Table| {
            let Some((r, scale)) = local_rect(lua, &fs)? else {
                return Ok(numbers([0.0; 12]));
            };
            let [tl, tr, br, bl] = read(lua, &fs, |s| {
                let turned = RegionShape {
                    offsets: [[0.0; 2]; 4],
                    line: None,
                    slice: None,
                    ..s.clone()
                };
                transformed_corners(&turned, r, scale)
            })?;
            let all = [bl, tl, br, tr];
            let min = |i: usize| all.iter().map(|p| p[i]).fold(f32::INFINITY, f32::min);
            let max = |i: usize| all.iter().map(|p| p[i]).fold(f32::NEG_INFINITY, f32::max);
            let local = |v: f32| f64::from(v / scale);
            Ok(numbers(
                all.into_iter()
                    .flat_map(|[x, y]| [local(x), local(y)])
                    .chain([min(0), min(1), max(0), max(1)].map(local)),
            ))
        })?,
    )?;
    // `imageSize(texture)`: the loaded file's width and height in pixels, nothing for no file
    // or an unknown size (a flip book's cell size, `Region.cpp`'s `ImageSize`).
    engine.set(
        "imageSize",
        lua.create_function(|lua, texture: Table| {
            let rh = region_handle_of(lua, &texture)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let size = model
                .region_data
                .get(&rh)
                .and_then(|d| d.tex.path().clone())
                .and_then(|path| model.texture_size_probe.as_ref()?(&path))
                .filter(|(w, h)| *w > 0 && *h > 0);
            Ok(match size {
                Some((w, h)) => numbers([f64::from(w), f64::from(h)]),
                None => MultiValue::new(),
            })
        })?,
    )?;
    // `makeLine(texture)`: the region becomes a line, 4 units thick.
    engine.set(
        "makeLine",
        lua.create_function(|lua, texture: Table| {
            edit(lua, &texture, |s| {
                s.line.get_or_insert(LineState {
                    thickness: LINE_THICKNESS,
                    hit: 0.0,
                });
            })
        })?,
    )?;
    engine.set(
        "isLine",
        lua.create_function(|lua, region: Table| read(lua, &region, |s| s.line.is_some()))?,
    )?;
    // `setThickness(line, value, hit)` and `thickness(line, hit)`.
    engine.set(
        "setThickness",
        lua.create_function(|lua, (line, value, hit): (Table, f32, bool)| {
            edit(lua, &line, |s| {
                if let Some(l) = s.line.as_mut() {
                    if hit {
                        l.hit = value;
                    } else {
                        l.thickness = value;
                    }
                }
            })
        })?,
    )?;
    engine.set(
        "thickness",
        lua.create_function(|lua, (line, hit): (Table, bool)| {
            read(lua, &line, |s| {
                s.line.map(|l| if hit { l.hit } else { l.thickness })
            })
        })?,
    )?;
    // `lineOver(line, x, y)`: the cursor, in script units at scale 1, inside the rectangle
    // around the segment, `(L + T) / 2` along it from its middle and `T / 2` across, with `T`
    // the thickness times the scale plus the hit thickness (`Script_IsMouseOver`).
    engine.set(
        "lineOver",
        lua.create_function(|lua, (line, px, py): (Table, f32, f32)| {
            let Some(state) = read(lua, &line, |s| s.line)? else {
                return Ok(false);
            };
            let Some((r, scale)) = local_rect(lua, &line)? else {
                return Ok(false);
            };
            let (dx, dy) = (r.right - r.left, r.bottom - r.top);
            let len = (dx * dx + dy * dy).sqrt();
            let (tx, ty) = if len > 0.0 {
                (dx / len, dy / len)
            } else {
                (1.0, 0.0)
            };
            let rx = px - (r.left + r.right) * 0.5;
            let ry = py - (r.top + r.bottom) * 0.5;
            let along = rx * tx + ry * ty;
            let across = ry * tx - rx * ty;
            let t = state.thickness * scale + state.hit;
            Ok(along.abs() <= (len + t) * 0.5 && across.abs() <= t * 0.5)
        })?,
    )?;
    // `setSlice(texture, l, t, r, b)` and `setSliceMode(texture, mode)` make the block;
    // `slice(texture)` answers its margins and mode, nothing without one; `clearSlice` frees it.
    engine.set(
        "setSlice",
        lua.create_function(|lua, (texture, l, t, r, b): (Table, u32, u32, u32, u32)| {
            edit(lua, &texture, |s| {
                s.slice.get_or_insert_with(Default::default).margins = [l, t, r, b];
            })
        })?,
    )?;
    engine.set(
        "setSliceMode",
        lua.create_function(|lua, (texture, mode): (Table, u8)| {
            edit(lua, &texture, |s| {
                s.slice.get_or_insert_with(Default::default).mode = mode;
            })
        })?,
    )?;
    engine.set(
        "slice",
        lua.create_function(|lua, texture: Table| {
            read(lua, &texture, |s| match s.slice {
                Some(SliceState { margins, mode }) => numbers(
                    margins
                        .iter()
                        .map(|&m| f64::from(m))
                        .chain([f64::from(mode)]),
                ),
                None => MultiValue::new(),
            })
        })?,
    )?;
    engine.set(
        "clearSlice",
        lua.create_function(|lua, texture: Table| edit(lua, &texture, |s| s.slice = None))?,
    )?;
    lua.set_named_registry_value(SHAPE_ENGINE, engine)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: f32, bottom: f32, right: f32, top: f32) -> Rect {
        Rect::new(bottom, left, top, right)
    }

    fn close(a: [[f32; 2]; 4], b: [[f32; 2]; 4]) -> bool {
        a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .all(|(x, y)| (x - y).abs() < 1e-4)
    }

    #[test]
    fn a_quarter_turn_moves_each_corner_counter_clockwise_about_the_pivot() {
        let shape = RegionShape {
            angle: std::f32::consts::FRAC_PI_2,
            ..Default::default()
        };
        // TL (0, 2) of a 2x2 rect about its centre (1, 1) lands on the bottom-left.
        let got = transformed_corners(&shape, rect(0.0, 0.0, 2.0, 2.0), 1.0);
        assert!(
            close(got, [[0.0, 0.0], [0.0, 2.0], [2.0, 2.0], [2.0, 0.0]]),
            "{got:?}"
        );
    }

    #[test]
    fn a_vertex_offset_moves_its_corner_up_in_local_units_after_the_turn() {
        let mut shape = RegionShape::default();
        shape.offsets[TL] = [1.0, 2.0];
        let got = transformed_corners(&shape, rect(0.0, 0.0, 10.0, 10.0), 0.5);
        assert!(
            close(got, [[0.5, 11.0], [10.0, 10.0], [10.0, 0.0], [0.0, 0.0]]),
            "{got:?}"
        );
    }

    #[test]
    fn a_line_widens_along_its_left_normal_with_u_from_the_start() {
        let shape = RegionShape::default();
        let line = LineState {
            thickness: 4.0,
            hit: 0.0,
        };
        // Start (0, 0) at the top-left, end (10, 0): the quad's top edge is 2 above.
        let got = line_corners(&shape, line, rect(0.0, 0.0, 10.0, 0.0), 1.0);
        assert!(
            close(got, [[0.0, 2.0], [10.0, 2.0], [10.0, -2.0], [0.0, -2.0]]),
            "{got:?}"
        );
        // An offset moves along the line in x and to its right in +y.
        let mut shifted = shape;
        shifted.offsets[TL] = [1.0, 1.0];
        let got = line_corners(&shifted, line, rect(0.0, 0.0, 10.0, 0.0), 1.0);
        assert!(
            (got[0][0] - 1.0).abs() < 1e-4 && (got[0][1] - 1.0).abs() < 1e-4,
            "{got:?}"
        );
    }

    #[test]
    fn slice_axes_keep_their_margins_and_repeat_the_middle_when_tiled() {
        // 32 image pixels, margins 8 and 8, drawn 64: the middle 16 pixels fit three times.
        let cuts = axis(8.0, 8.0, 32.0, 64.0);
        assert_eq!(
            (cuts.s1, cuts.s2, cuts.p1, cuts.p2),
            (0.125, 0.875, 0.25, 0.75)
        );
        assert_eq!(cuts.repeats, 3.0);
        let segments = lay(cuts, 3);
        assert_eq!(segments.len(), 5);
        assert_eq!(segments[3], [0.625, 0.875, 0.25, 0.75]);
        // Margins wider than the drawn size shrink in proportion.
        let tight = axis(20.0, 20.0, 64.0, 20.0);
        assert_eq!((tight.s1, tight.s2), (0.5, 0.5));
    }
}
