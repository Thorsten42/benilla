//! A ClassicAPI frame's alpha gradient on the quads drawn under it (`frame:SetAlphaGradient`):
//! index 0 fades in from the frame's left and top edges, index 1 from its right and bottom, each
//! a clamped linear ramp, and a draw's alpha is the product of the four. The DLL binds a 2x2
//! ramp texture as an extra stage per index, its coordinates generated from the position; here
//! each quad is cut at the ramps' kinks and its corner colours carry the product.
//! Follows ClassicAPI's `frame/AlphaGradient.cpp`.
//!
//! Deviation: the fade is per-corner colour, drawn as the quad's two triangles, so a cell where
//! both a horizontal and a vertical ramp run (a corner of the frame) is interpolated across the
//! diagonal instead of bilinearly; a turned quad (explicit corners, rotation, a circular or
//! masked draw) takes the fade at its four corners only.

use crate::ui_pass::{clip_quad, UiQuad};
use bevy::math::Rect;

/// The fade in screen px (y-down): the frame's rect and its four lengths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScreenFade {
    rect: Rect,
    /// Left, top, right, bottom.
    lengths: [f32; 4],
}

impl ScreenFade {
    /// From the extract's fade, in root units y-up: `s` px per unit, `h` the window height.
    pub(crate) fn new(fade: benilla_ui::script::AlphaFade, s: f32, h: f32) -> Self {
        let r = fade.rect;
        Self {
            rect: Rect::new(r.left * s, h - r.top * s, r.right * s, h - r.bottom * s),
            lengths: fade.lengths.map(|l| l * s),
        }
    }

    /// The alpha at one screen point: the clamped ramps' product.
    fn alpha(&self, x: f32, y: f32) -> f32 {
        let [l, t, r, b] = self.lengths;
        let ramp = |d: f32, len: f32| {
            if len > 0.0 {
                (d / len).clamp(0.0, 1.0)
            } else {
                1.0
            }
        };
        ramp(x - self.rect.min.x, l)
            * ramp(self.rect.max.x - x, r)
            * ramp(y - self.rect.min.y, t)
            * ramp(self.rect.max.y - y, b)
    }

    /// The cut lines along one axis inside `lo..hi`: each ramp's two ends.
    fn cuts(&self, lo: f32, hi: f32, horizontal: bool) -> Vec<f32> {
        let (min, max, a, b) = if horizontal {
            (
                self.rect.min.x,
                self.rect.max.x,
                self.lengths[0],
                self.lengths[2],
            )
        } else {
            (
                self.rect.min.y,
                self.rect.max.y,
                self.lengths[1],
                self.lengths[3],
            )
        };
        let mut at = vec![lo, hi];
        if a > 0.0 {
            at.extend([min, min + a]);
        }
        if b > 0.0 {
            at.extend([max - b, max]);
        }
        at.retain(|v| v.is_finite() && *v >= lo && *v <= hi);
        at.sort_by(f32::total_cmp);
        at.dedup();
        at
    }
}

/// Fades the quads one faded entry produced, cutting each upright quad at the ramps' kinks.
pub(crate) fn apply(quads: &mut Vec<UiQuad>, first: usize, fade: ScreenFade) {
    let tail: Vec<UiQuad> = quads.drain(first..).collect();
    for q in tail {
        let upright = q.corners.is_none() && q.rotation == 0.0 && !q.circular && q.mask.is_none();
        if !upright {
            quads.push(fade_corners(q, &fade));
            continue;
        }
        let rect = match q.clip {
            Some(c) => q.rect.intersect(c),
            None => q.rect,
        };
        if rect.is_empty() {
            continue;
        }
        let xs = fade.cuts(rect.min.x, rect.max.x, true);
        let ys = fade.cuts(rect.min.y, rect.max.y, false);
        let colors = q.vertex_colors();
        for y in ys.windows(2) {
            for x in xs.windows(2) {
                let cell = Rect::new(x[0], y[0], x[1], y[1]);
                let Some((r, uv, c)) = clip_quad(q.rect, q.uv, colors, cell) else {
                    continue;
                };
                let mut piece = q.clone();
                piece.rect = r;
                piece.uv = uv;
                piece.clip = None;
                piece.corner_colors = Some(faded(
                    c,
                    &fade,
                    [
                        [r.min.x, r.min.y],
                        [r.max.x, r.min.y],
                        [r.max.x, r.max.y],
                        [r.min.x, r.max.y],
                    ],
                ));
                quads.push(piece);
            }
        }
    }
}

fn fade_corners(mut q: UiQuad, fade: &ScreenFade) -> UiQuad {
    let at = match q.corners {
        Some(c) => c.map(|p| [p.x, p.y]),
        None => [
            [q.rect.min.x, q.rect.min.y],
            [q.rect.max.x, q.rect.min.y],
            [q.rect.max.x, q.rect.max.y],
            [q.rect.min.x, q.rect.max.y],
        ],
    };
    q.corner_colors = Some(faded(q.vertex_colors(), fade, at));
    q
}

fn faded(mut colors: [[f32; 4]; 4], fade: &ScreenFade, at: [[f32; 2]; 4]) -> [[f32; 4]; 4] {
    for (c, [x, y]) in colors.iter_mut().zip(at) {
        c[3] *= fade.alpha(x, y);
    }
    colors
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_pass::UvRect;

    fn fade(lengths: [f32; 4]) -> ScreenFade {
        ScreenFade {
            rect: Rect::new(0.0, 0.0, 100.0, 50.0),
            lengths,
        }
    }

    #[test]
    fn a_quad_is_cut_at_the_ramps_and_fades_toward_the_edges() {
        let mut quads = vec![UiQuad {
            rect: Rect::new(0.0, 0.0, 100.0, 50.0),
            uv: UvRect::FULL,
            ..Default::default()
        }];
        apply(&mut quads, 0, fade([20.0, 0.0, 0.0, 10.0]));
        // Two columns (0-20, 20-100) times two rows (0-40, 40-50).
        assert_eq!(quads.len(), 4);
        let left_top = &quads[0];
        assert_eq!(left_top.rect, Rect::new(0.0, 0.0, 20.0, 40.0));
        let c = left_top.corner_colors.unwrap();
        assert_eq!(c[0][3], 0.0, "the left edge is clear");
        assert_eq!(c[1][3], 1.0, "20 px in it is opaque");
        // The bottom row fades out toward the bottom edge.
        let right_bottom = &quads[3];
        let c = right_bottom.corner_colors.unwrap();
        assert_eq!(c[1][3], 1.0);
        assert_eq!(c[2][3], 0.0);
        // The UVs follow the cut.
        assert!((left_top.uv.corners[1][0] - 0.2).abs() < 1e-6);
    }

    #[test]
    fn a_turned_quad_fades_at_its_corners() {
        let mut quads = vec![UiQuad {
            rect: Rect::new(0.0, 0.0, 100.0, 50.0),
            rotation: 0.5,
            ..Default::default()
        }];
        apply(&mut quads, 0, fade([50.0, 0.0, 0.0, 0.0]));
        assert_eq!(quads.len(), 1);
        let c = quads[0].corner_colors.unwrap();
        assert_eq!([c[0][3], c[1][3]], [0.0, 1.0]);
    }

    #[test]
    fn a_clipped_quad_is_cut_inside_its_clip() {
        let mut quads = vec![UiQuad {
            rect: Rect::new(0.0, 0.0, 100.0, 50.0),
            clip: Some(Rect::new(10.0, 0.0, 30.0, 50.0)),
            ..Default::default()
        }];
        apply(&mut quads, 0, fade([20.0, 0.0, 0.0, 0.0]));
        assert_eq!(quads.len(), 2);
        assert_eq!(quads[0].rect, Rect::new(10.0, 0.0, 20.0, 50.0));
        assert!(quads.iter().all(|q| q.clip.is_none()));
        assert!((quads[0].corner_colors.unwrap()[0][3] - 0.5).abs() < 1e-6);
    }
}
