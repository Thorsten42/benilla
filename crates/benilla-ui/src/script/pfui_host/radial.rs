//! Radial progress bars: a texture that draws only the wedge of itself a sweep about its centre has
//! filled. The start is a share of a turn clockwise from the bottom, the sweep `percent` of what the
//! end offset leaves of a turn, clockwise on screen or, reversed, counter-clockwise; the feather
//! fades the leading edge, inside the fill, over its share of the sweep.
//!
//! The wedge is a fan of triangles from the centre of the drawn quad, cut to the quad's square: each
//! point's place, coordinates and colour are the blend of the quad's own there, so a turned, moved
//! or cropped texture carries its wedge along and a mask cuts it as it cuts the texture. A radial
//! texture is not sliced ([`super::shape`]).
//!
//! Follows ClassicAPI's `texture/Radial.cpp`.

use mlua::{Lua, Table};

use super::shape::{self, blend};
use crate::script::types::ShapePiece;

/// The feather's ramp, in this many steps (`kFeatherSlices`).
const FEATHER_STEPS: usize = 4;
/// The quad's corners in turns from the bottom, clockwise: bottom left, top left, top right, bottom
/// right (`kCornerTurn`).
const CORNER_TURNS: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
/// Points of the outline closer than this along the sweep are one.
const SAME_POINT: f32 = 1e-6;

/// A texture's radial bar (`State`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Radial {
    /// The texture draws as a bar: any setter or the XML element turns it on, an animation of the
    /// percentage does not.
    pub(crate) on: bool,
    /// The filled share of the sweep, 0 to 1.
    pub(crate) percent: f32,
    /// Where the fill starts, 0 to 1 of a turn from the bottom.
    pub(crate) start: f32,
    /// What the sweep leaves of a turn, 0 to 1.
    pub(crate) end: f32,
    pub(crate) reverse: bool,
    /// The faded share of the filled sweep, 0 to 1.
    pub(crate) feather: f32,
}

impl Default for Radial {
    fn default() -> Self {
        Radial {
            on: false,
            percent: 1.0,
            start: 0.0,
            end: 0.0,
            reverse: false,
            feather: 0.0,
        }
    }
}

/// One point of the outline: how far along the sweep in turns, where on the quad (across, down) and
/// its alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    along: f32,
    at: [f32; 2],
    alpha: f32,
}

fn clamp01(v: f32) -> f32 {
    if v < 0.0 {
        0.0
    } else if v > 1.0 {
        1.0
    } else {
        v
    }
}

/// Where the ray from the centre at `turn` leaves the quad.
fn edge(turn: f32) -> [f32; 2] {
    let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
    let reach = 0.5 / sin.abs().max(cos.abs());
    [0.5 - sin * reach, 0.5 + cos * reach]
}

impl Radial {
    /// The fan's outline in the order the fill reaches it, empty with nothing filled: the start ray,
    /// each corner the sweep passes, the feather's steps, the end ray.
    fn outline(&self) -> Vec<Point> {
        let sweep = clamp01(self.percent) * clamp01(1.0 - self.end);
        if sweep <= 0.0 {
            return Vec::new();
        }
        let turned = if self.reverse { -1.0 } else { 1.0 };
        let faded = clamp01(self.feather) * sweep;
        let corners = CORNER_TURNS
            .iter()
            .map(|turn| (turn - self.start) * turned)
            .map(|along| along - along.floor())
            .filter(|&along| along > 0.0 && along < sweep);
        let steps = (0..FEATHER_STEPS)
            .filter(|_| faded > 0.0)
            .map(|i| sweep - faded + faded * i as f32 / FEATHER_STEPS as f32);
        let mut along: Vec<f32> = std::iter::once(0.0)
            .chain(corners)
            .chain(steps)
            .chain(std::iter::once(sweep))
            .collect();
        along.sort_by(f32::total_cmp);
        let mut out: Vec<Point> = Vec::with_capacity(along.len());
        for along in along {
            if out.last().is_some_and(|p| along - p.along < SAME_POINT) {
                continue;
            }
            out.push(Point {
                along,
                at: edge(self.start + turned * along),
                alpha: if faded > 0.0 {
                    clamp01((sweep - along) / faded)
                } else {
                    1.0
                },
            });
        }
        out
    }

    /// The triangles the texture draws instead of its quad, each a piece whose last two corners are
    /// one point; the quad's corners, coordinates and colours run `[TL, TR, BR, BL]`.
    pub(super) fn pieces(
        &self,
        corners: [[f32; 2]; 4],
        uv: [[f32; 2]; 4],
        colors: Option<[[f32; 4]; 4]>,
    ) -> Vec<ShapePiece> {
        // `blend` takes the DLL's order UL, LL, UR, LR.
        let corners = [corners[0], corners[3], corners[1], corners[2]];
        let uv = [uv[0], uv[3], uv[1], uv[2]];
        let tinted = colors.is_some() || self.feather > 0.0;
        let colors = colors.map_or([[1.0; 4]; 4], |c| [c[0], c[3], c[1], c[2]]);
        self.outline()
            .windows(2)
            .map(|pair| {
                let (a, c) = (pair[0], pair[1]);
                let fan = [
                    ([0.5, 0.5], (a.alpha + c.alpha) * 0.5),
                    (a.at, a.alpha),
                    (c.at, c.alpha),
                    (c.at, c.alpha),
                ];
                ShapePiece {
                    corners: fan.map(|([u, v], _)| blend(&corners, u, v)),
                    uv: fan.map(|([u, v], _)| blend(&uv, u, v)),
                    colors: tinted.then(|| {
                        fan.map(|([u, v], alpha)| {
                            let mut color = blend(&colors, u, v);
                            color[3] *= alpha;
                            color
                        })
                    }),
                }
            })
            .collect()
    }
}

/// Turns the texture's bar on and edits it.
pub(super) fn turn_on(lua: &Lua, texture: &Table, f: impl FnOnce(&mut Radial)) -> mlua::Result<()> {
    shape::edit(lua, texture, |s| {
        s.radial.on = true;
        f(&mut s.radial);
    })
}

/// The engine's half of the methods, on the table the shapes' own are in.
pub(super) fn install(lua: &Lua, engine: &Table) -> mlua::Result<()> {
    // `setRadial(texture, field, value)`: the percentage, an offset or the feather, clamped, a bar
    // from then on; `setRadialReverse(texture, reverse)` likewise.
    engine.set(
        "setRadial",
        lua.create_function(|lua, (texture, field, value): (Table, String, f32)| {
            turn_on(lua, &texture, |bar| {
                let value = clamp01(value);
                match field.as_str() {
                    "percent" => bar.percent = value,
                    "start" => bar.start = value,
                    "end" => bar.end = value,
                    _ => bar.feather = value,
                }
            })
        })?,
    )?;
    engine.set(
        "setRadialReverse",
        lua.create_function(|lua, (texture, reverse): (Table, bool)| {
            turn_on(lua, &texture, |bar| bar.reverse = reverse)
        })?,
    )?;
    // `radial(texture)`: percent, start, end, feather, reverse; the defaults before anything set
    // them.
    engine.set(
        "radial",
        lua.create_function(|lua, texture: Table| {
            shape::read(lua, &texture, |s| {
                let bar = s.radial;
                (bar.percent, bar.start, bar.end, bar.feather, bar.reverse)
            })
        })?,
    )?;
    engine.set(
        "clearRadial",
        lua.create_function(|lua, texture: Table| {
            shape::edit(lua, &texture, |s| s.radial = Radial::default())
        })?,
    )?;
    // `animateRadial(texture, percent)`: an animation's percentage, which leaves a texture that is
    // no bar drawn whole (`Radial::SetPercent`).
    engine.set(
        "animateRadial",
        lua.create_function(|lua, (texture, percent): (Table, f32)| {
            shape::edit(lua, &texture, |s| s.radial.percent = clamp01(percent))
        })?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar() -> Radial {
        Radial {
            on: true,
            ..Default::default()
        }
    }

    fn places(bar: Radial) -> Vec<[f32; 2]> {
        bar.outline().iter().map(|p| p.at).collect()
    }

    fn close(a: &[[f32; 2]], b: &[[f32; 2]]) -> bool {
        a.len() == b.len()
            && a.iter()
                .flatten()
                .zip(b.iter().flatten())
                .all(|(x, y)| (x - y).abs() < 1e-5)
    }

    #[test]
    fn the_fill_runs_clockwise_from_the_bottom_through_the_corners_it_passes() {
        // Half a turn: the bottom's middle, both left corners, the top's middle.
        let half = Radial {
            percent: 0.5,
            ..bar()
        };
        let left = [[0.5, 1.0], [0.0, 1.0], [0.0, 0.0], [0.5, 0.0]];
        assert!(close(&places(half), &left), "{:?}", places(half));
        // Reversed it takes the right side; the start stays where the offset puts it.
        let right = [[0.5, 1.0], [1.0, 1.0], [1.0, 0.0], [0.5, 0.0]];
        let reversed = Radial {
            reverse: true,
            ..half
        };
        assert!(close(&places(reversed), &right), "{:?}", places(reversed));
        let from_the_left = Radial {
            start: 0.25,
            percent: 0.25,
            ..bar()
        };
        assert!(
            close(
                &places(from_the_left),
                &[[0.0, 0.5], [0.0, 0.0], [0.5, 0.0]]
            ),
            "{:?}",
            places(from_the_left)
        );
    }

    #[test]
    fn a_full_bar_closes_and_the_end_offset_trims_its_sweep() {
        let full = places(bar());
        assert_eq!(full.len(), 6);
        assert!(close(&full[..1], &full[5..]), "{full:?}");
        let trimmed = Radial { end: 0.5, ..bar() };
        assert!(close(
            &places(trimmed),
            &places(Radial {
                percent: 0.5,
                ..bar()
            })
        ));
        assert!(places(Radial {
            percent: 0.0,
            ..bar()
        })
        .is_empty());
        assert!(places(Radial { end: 1.0, ..bar() }).is_empty());
    }

    #[test]
    fn the_feather_fades_the_leading_edge_inside_the_fill() {
        // A quarter turn, faded over its second half.
        let faded = Radial {
            percent: 0.25,
            feather: 0.5,
            ..bar()
        };
        let outline = faded.outline();
        let alphas: Vec<f32> = outline.iter().map(|p| p.alpha).collect();
        assert_eq!(outline.first().map(|p| p.alpha), Some(1.0));
        assert_eq!(outline.last().map(|p| p.alpha), Some(0.0));
        assert!(alphas.windows(2).all(|w| w[1] <= w[0]), "{alphas:?}");
        // The corner at an eighth of a turn is where the fade starts, one point of both.
        assert_eq!(outline.len(), 6);
        assert_eq!(outline[1].alpha, 1.0);
        let quad = [[0.0, 10.0], [10.0, 10.0], [10.0, 0.0], [0.0, 0.0]];
        let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let pieces = faded.pieces(quad, uv, None);
        assert_eq!(pieces.len(), 5);
        assert!(close(&pieces[0].corners[..1], &[[5.0, 5.0]]));
        assert_eq!(pieces[0].corners[2], pieces[0].corners[3]);
        let last = pieces[4].colors.expect("faded");
        assert!((last[0][3] - 0.125).abs() < 1e-6 && last[2][3] == 0.0);
        // Unfaded and untinted, the pieces take the texture's own colour.
        assert!(bar().pieces(quad, uv, None)[0].colors.is_none());
    }
}
