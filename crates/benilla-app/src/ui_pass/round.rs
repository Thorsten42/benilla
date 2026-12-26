//! A model pane cut to the ellipse inscribed in its rect, a ClassicAPI client's
//! `Model:SetPortraitClip` ([`benilla_ui::widget::ModelState::round`]). The cut is in the quad's
//! shape: a pane's picture may be a cell of an atlas, where the material's own circle, which reads
//! the texture coordinate, would land elsewhere.
//!
//! Follows ClassicAPI's `model/PortraitClip.cpp`.

use bevy::prelude::*;

use super::{UiQuad, UvRect};

/// The slabs of the ellipse from top to bottom. Their outline's 96 edges stay within a twentieth
/// of a pixel of a circle 200 px across.
const SLABS: usize = 48;

/// The quads that draw a pane's picture: `quad` itself, or its ellipse in slabs.
pub(crate) fn pane_quads(quad: UiQuad, round: bool) -> Vec<UiQuad> {
    if !round {
        return vec![quad];
    }
    let [tl, tr, _, bl] = quad.uv.corners.map(Vec2::from);
    // A point of the rect, both ways from 0 to 1, on the screen and in the texture.
    let at = |x: f32, y: f32| {
        (
            quad.rect.min + quad.rect.size() * Vec2::new(x, y),
            tl + (tr - tl) * x + (bl - tl) * y,
        )
    };
    // The outline's left, right and height at a slab's edge.
    let edge = |i: usize| {
        let (sin, cos) = (std::f32::consts::PI * i as f32 / SLABS as f32).sin_cos();
        (0.5 - 0.5 * sin, 0.5 + 0.5 * sin, 0.5 - 0.5 * cos)
    };
    (0..SLABS)
        .map(|i| {
            let ((left, right, top), (low_left, low_right, bottom)) = (edge(i), edge(i + 1));
            let corners = [
                at(left, top),
                at(right, top),
                at(low_right, bottom),
                at(low_left, bottom),
            ];
            UiQuad {
                rect: Rect::from_corners(
                    at(left.min(low_left), top).0,
                    at(right.max(low_right), bottom).0,
                ),
                uv: UvRect::from_corners(corners.map(|(_, uv)| uv.to_array())),
                corners: Some(corners.map(|(point, _)| point)),
                ..quad.clone()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane() -> UiQuad {
        UiQuad {
            rect: Rect::new(10.0, 20.0, 110.0, 70.0),
            uv: UvRect::from_tex_coords([0.25, 0.75, 0.5, 1.0]),
            z_key: 7,
            premultiplied: true,
            clip: Some(Rect::new(0.0, 0.0, 60.0, 60.0)),
            ..default()
        }
    }

    /// Every slab's corner lies on the ellipse and samples the picture where the whole quad does
    /// there, and the slabs together are as large as the ellipse.
    #[test]
    fn a_round_pane_fills_the_ellipse_in_its_rect() {
        let quad = pane();
        let slabs = pane_quads(quad.clone(), true);
        let mut area = 0.0;
        for slab in &slabs {
            let corners = slab.corners.expect("corners of its own");
            for (p, uv) in corners.iter().zip(slab.uv.corners) {
                let from_center = (*p - Vec2::new(60.0, 45.0)) / Vec2::new(50.0, 25.0);
                assert!(
                    (from_center.length() - 1.0).abs() < 1e-4,
                    "{p} is off the ellipse"
                );
                assert!((uv[0] - (0.25 + 0.5 * (p.x - 10.0) / 100.0)).abs() < 1e-5);
                assert!((uv[1] - (0.5 + 0.5 * (p.y - 20.0) / 50.0)).abs() < 1e-5);
                assert!(
                    slab.rect.inflate(1e-3).contains(*p),
                    "{p} is outside its bounds"
                );
            }
            let turn = |a: Vec2, b: Vec2, c: Vec2| (b - a).perp_dot(c - a) * 0.5;
            let [a, b, c, d] = corners;
            area += turn(a, b, c) + turn(a, c, d);
            assert_eq!((slab.z_key, slab.clip), (quad.z_key, quad.clip));
            assert!(slab.premultiplied);
        }
        let ellipse = std::f32::consts::PI * 50.0 * 25.0;
        assert!((area / ellipse - 1.0).abs() < 1e-3, "{area} of {ellipse}");
    }

    #[test]
    fn a_pane_that_is_not_round_keeps_its_quad() {
        assert!(pane_quads(pane(), false) == vec![pane()]);
    }
}
