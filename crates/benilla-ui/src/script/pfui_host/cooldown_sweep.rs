//! The shapes a ClassicAPI `Cooldown` frame ([`super::cooldown`]) draws: the swipe, a fan about the
//! frame's centre over a stretch of its outline; the edge, a texture turned with the sweep's hand;
//! and the flash at the end, a star that grows, turns and fades. Each texture is laid over the
//! whole frame.
//!
//! Follows ClassicAPI's `frame/Cooldown.cpp`.

use crate::layout::Rect;
use crate::script::types::ShapePiece;

/// The outline's corners and the middles of its sides, clockwise from the top's middle, as texture
/// coordinates over the frame.
const OUTLINE: [[f32; 2]; 8] = [
    [0.5, 0.0],
    [1.0, 0.0],
    [1.0, 0.5],
    [1.0, 1.0],
    [0.5, 1.0],
    [0.0, 1.0],
    [0.0, 0.5],
    [0.0, 0.0],
];

const CENTER: [f32; 2] = [0.5, 0.5];

/// The point `turns` around the outline. Each half side takes an eighth of a turn whatever its
/// length, so on a frame that is not square the hand is not at a constant angle a second.
fn outline(turns: f32) -> [f32; 2] {
    let eighths = (turns - turns.floor()) * 8.0;
    let k = (eighths as usize).min(7);
    let t = eighths - k as f32;
    let (a, b) = (OUTLINE[k], OUTLINE[(k + 1) % 8]);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// A piece whose corners sit where their own texture coordinates fall over `rect`.
fn over(rect: Rect, uv: [[f32; 2]; 4]) -> ShapePiece {
    let (w, h) = (rect.right - rect.left, rect.top - rect.bottom);
    ShapePiece {
        corners: uv.map(|[u, v]| [rect.left + u * w, rect.top - v * h]),
        uv,
        colors: None,
    }
}

/// The swipe over the outline from turn `from` to turn `to`, at most one turn on: each piece holds
/// the two sectors on either side of a corner, or one, its first corner the frame's centre, so
/// every triangle the renderer cuts it into meets there.
pub(super) fn fan(rect: Rect, from: f32, to: f32) -> Vec<ShapePiece> {
    if to <= from {
        return Vec::new();
    }
    let mut stops = vec![outline(from)];
    let mut corner = from.floor() + 0.125;
    while corner < to {
        if corner > from {
            stops.push(outline(corner));
        }
        corner += 0.25;
    }
    stops.push(outline(to));
    let last = stops.len() - 1;
    (0..last)
        .step_by(2)
        .map(|i| {
            let [a, b, c] = [i, i + 1, i + 2].map(|k| stops[k.min(last)]);
            over(rect, [CENTER, a, b, c])
        })
        .collect()
}

/// The whole frame with its texture turned `angle` radians clockwise about its middle and drawn at
/// `1 / scale` of its size.
fn turned(rect: Rect, angle: f32, scale: f32) -> ShapePiece {
    let (s, c) = (-angle).sin_cos();
    let full = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let mut piece = over(rect, full);
    piece.uv = full.map(|[u, v]| {
        let (x, y) = (u - 0.5, v - 0.5);
        [(x * c - y * s) * scale + 0.5, (x * s + y * c) * scale + 0.5]
    });
    piece
}

/// The edge with the hand at `turns`, its texture coordinates scaled by `scale`.
pub(super) fn edge(rect: Rect, turns: f32, scale: f32) -> ShapePiece {
    turned(rect, turns * std::f32::consts::TAU, scale)
}

/// The flash's keys, a sixth of its length apart: the star's size against the frame, its turn in
/// degrees and its share of the flash's alpha.
const FLASH: [[f32; 3]; 7] = [
    [1.0, 0.0, 0.0],
    [1.43, 7.47, 0.5],
    [1.85, 14.85, 1.0],
    [1.59, 22.5, 0.75],
    [1.33, 29.7, 0.5],
    [1.6, 37.35, 0.25],
    [1.15, 45.0, 0.0],
];

/// The flash when `done` of it, from 0 to 1, has passed, and the share of its alpha it draws at.
/// Between two keys the turn, the alpha and the inverse of the size run evenly.
pub(super) fn flash(rect: Rect, done: f32) -> (ShapePiece, f32) {
    let at = done.clamp(0.0, 1.0) * 6.0;
    let k = (at as usize).min(5);
    let t = at - k as f32;
    let (a, b) = (FLASH[k], FLASH[k + 1]);
    let mix = |x: f32, y: f32| x + (y - x) * t;
    let scale = mix(a[0].recip(), b[0].recip());
    let piece = turned(rect, mix(a[1], b[1]).to_radians(), scale);
    (piece, mix(a[2], b[2]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        // 40 wide, 20 high, its bottom-left corner at (100, 200).
        Rect::new(200.0, 100.0, 220.0, 140.0)
    }

    /// The area of the two triangles the renderer cuts a piece into.
    fn area(piece: &ShapePiece) -> f32 {
        let [a, b, c, d] = piece.corners;
        let triangle = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| {
            ((q[0] - p[0]) * (r[1] - p[1]) - (r[0] - p[0]) * (q[1] - p[1])).abs() / 2.0
        };
        triangle(a, b, c) + triangle(a, c, d)
    }

    fn covered(from: f32, to: f32) -> f32 {
        fan(rect(), from, to).iter().map(area).sum::<f32>() / 800.0
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn a_fan_covers_the_stretch_of_the_outline_it_is_given() {
        assert!(close(covered(0.0, 1.0), 1.0));
        assert!(close(covered(0.25, 1.0), 0.75));
        assert!(close(covered(0.0, 0.5), 0.5));
        // From a turned start past the top.
        assert!(close(covered(0.75, 1.25), 0.5));
        assert!(close(covered(0.3, 1.3), 1.0));
        // An eighth of a turn is an eighth of the frame, wide or high.
        assert!(close(covered(0.0, 0.125), 0.125));
        assert!(close(covered(0.125, 0.25), 0.125));
        assert!(fan(rect(), 0.4, 0.4).is_empty());
    }

    #[test]
    fn a_fans_pieces_start_at_the_centre_and_run_clockwise_with_their_texture_in_place() {
        // From twelve to four thirty: right half of the top, the right side.
        let pieces = fan(rect(), 0.0, 0.375);
        assert_eq!(pieces.len(), 1);
        assert_eq!(
            pieces[0].corners,
            [
                [120.0, 210.0],
                [120.0, 220.0],
                [140.0, 220.0],
                [140.0, 200.0]
            ]
        );
        assert_eq!(
            pieces[0].uv,
            [[0.5, 0.5], [0.5, 0.0], [1.0, 0.0], [1.0, 1.0]]
        );
    }

    #[test]
    fn an_edge_turns_its_texture_with_the_hand() {
        let at = |piece: &ShapePiece, k: usize| piece.uv[k];
        let top = edge(rect(), 0.0, 1.0);
        assert_eq!(top.uv, [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        // At three o'clock the frame's top-right corner shows the texture's top-left one, so its
        // top middle, where the line is, lies at the right.
        let three = edge(rect(), 0.25, 1.0);
        let [u, v] = at(&three, 1);
        assert!(close(u, 0.0) && close(v, 0.0), "{u} {v}");
        // Half the coordinates' scale draws the texture at twice its size.
        let big = edge(rect(), 0.0, 0.5);
        assert_eq!(at(&big, 0), [0.25, 0.25]);
        assert_eq!(top.corners, big.corners);
    }

    #[test]
    fn a_flash_is_brightest_and_largest_a_third_in_and_gone_at_its_end() {
        assert_eq!(flash(rect(), 0.0).1, 0.0);
        let (third, alpha) = flash(rect(), 1.0 / 3.0);
        assert!(close(alpha, 1.0), "{alpha}");
        // The star is 1.85 frames wide there: the coordinates span 1 / 1.85 of it.
        let [a, b] = [third.uv[0], third.uv[1]];
        let span = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        assert!(close(span, 1.0 / 1.85), "{span}");
        assert_eq!(flash(rect(), 1.0).1, 0.0);
        assert_eq!(flash(rect(), 7.0).1, 0.0);
    }
}
