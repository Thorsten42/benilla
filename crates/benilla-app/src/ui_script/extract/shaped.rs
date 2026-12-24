//! A texture the pfUI layer has turned, sliced, drawn as a line or masked
//! ([`benilla_ui::script::ShapePiece`], [`benilla_ui::script::TextureMasks`]): the quads it draws.

use benilla_ui::script::ShapePiece;
use bevy::math::{Rect, Vec2};

use super::{thin_edge, uv_bounds};
use crate::ui_pass::{UiQuad, UvRect};

/// Where the interface's units lie on the screen: `s` logical pixels to one, up from `h`.
#[derive(Clone, Copy)]
pub(super) struct Seat {
    pub s: f32,
    pub h: f32,
    /// The device's pixels to a logical one.
    pub dpi: f32,
}

impl Seat {
    fn point(self, [x, y]: [f32; 2]) -> Vec2 {
        Vec2::new(x * self.s, self.h - y * self.s)
    }
}

/// Push `quad`, or in its place each of `pieces` with its own corners, coordinates and colours. They
/// share one window, `clamp`'s for them all: pieces that meet in the texture filter across the seam.
pub(super) fn push(
    out: &mut Vec<UiQuad>,
    quad: UiQuad,
    pieces: Option<Vec<ShapePiece>>,
    seat: Seat,
    clamp: impl Fn(&UvRect) -> Option<[f32; 4]>,
) {
    let Some(pieces) = pieces else {
        out.push(quad);
        return;
    };
    let uv_clamp = clamp(&uv_bounds(&pieces));
    let color = quad.color;
    for piece in pieces {
        let screen = piece.corners.map(|corner| seat.point(corner));
        let upright = piece.is_upright();
        let rect = if upright {
            thin_edge::seat(Rect::from_corners(screen[0], screen[2]), seat.dpi)
        } else {
            let first = Rect::from_corners(screen[0], screen[0]);
            screen.iter().fold(first, |r, &p| r.union_point(p))
        };
        let tint = |v: [f32; 4]| std::array::from_fn(|i| v[i] * color[i]);
        out.push(UiQuad {
            rect,
            uv: UvRect::from_corners(piece.uv),
            uv_clamp,
            corner_colors: piece.colors.map(|corners| corners.map(tint)),
            corners: (!upright).then_some(screen),
            ..quad.clone()
        });
    }
}

/// A texture's masks on the screen, `image` the picture of a file; none while one has no picture,
/// which leaves the texture whole.
#[cfg(feature = "pfui")]
pub(super) fn masks(
    masks: Option<benilla_ui::script::TextureMasks>,
    seat: Seat,
    mut image: impl FnMut(&str, bool) -> Option<bevy::asset::Handle<bevy::image::Image>>,
) -> Option<std::sync::Arc<crate::ui_pass::masked::QuadMasks>> {
    use crate::ui_pass::masked::{QuadMask, QuadMasks};
    let masks = masks?;
    let mut drawn = Vec::with_capacity(masks.pieces.len());
    for piece in masks.pieces {
        let texture = match &piece.path {
            Some(path) => Some(image(path, piece.wrap)?),
            None => None,
        };
        drawn.push(QuadMask {
            texture,
            color: piece.color.unwrap_or([1.0; 4]),
            corners: piece.corners.map(|corner| seat.point(corner)),
        });
    }
    Some(std::sync::Arc::new(QuadMasks {
        file: masks.file,
        masks: drawn,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEAT: Seat = Seat {
        s: 2.0,
        h: 600.0,
        dpi: 1.0,
    };

    fn piece(corners: [[f32; 2]; 4], colors: Option<[[f32; 4]; 4]>) -> ShapePiece {
        ShapePiece {
            corners,
            uv: [[0.0, 0.0], [0.5, 0.0], [0.5, 1.0], [0.0, 1.0]],
            colors,
        }
    }

    /// An upright piece is a plain rect, a turned one draws by its corners; both keep what the
    /// texture's quad says of the rest.
    #[test]
    fn a_shaped_texture_draws_its_pieces_under_its_own_state() {
        let quad = UiQuad {
            color: [1.0, 0.5, 1.0, 0.5],
            premultiplied: true,
            z_key: 7,
            ..Default::default()
        };
        let upright = [[10.0, 40.0], [30.0, 40.0], [30.0, 20.0], [10.0, 20.0]];
        let turned = [[20.0, 40.0], [30.0, 30.0], [20.0, 20.0], [10.0, 30.0]];
        let half = [[1.0, 1.0, 1.0, 0.5]; 4];
        let mut pieces = vec![piece(upright, None), piece(turned, Some(half))];
        // The right half of the image, where the first piece shows the left.
        pieces[1].uv = pieces[1].uv.map(|[u, v]| [u + 0.5, v]);
        let mut out = Vec::new();
        push(&mut out, quad.clone(), Some(pieces), SEAT, |uv| {
            Some([uv.corners[0][0], 0.0, uv.corners[2][0], 1.0])
        });
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].rect, Rect::new(20.0, 520.0, 60.0, 560.0));
        assert!(out[0].corners.is_none() && out[0].corner_colors.is_none());
        let corners = out[1].corners.expect("a turned piece draws by its corners");
        assert_eq!(corners[0], Vec2::new(40.0, 520.0));
        assert_eq!(corners[3], Vec2::new(20.0, 540.0));
        assert_eq!(out[1].corner_colors, Some([[1.0, 0.5, 1.0, 0.25]; 4]));
        for quad in &out {
            assert!(quad.premultiplied && quad.z_key == 7);
            assert_eq!(
                quad.uv_clamp,
                Some([0.0, 0.0, 1.0, 1.0]),
                "one window for both"
            );
        }
        out.clear();
        push(&mut out, quad.clone(), None, SEAT, |_| None);
        assert!(out == [quad]);
    }

    #[cfg(feature = "pfui")]
    #[test]
    fn masks_lie_where_the_interface_has_them() {
        use benilla_ui::script::{MaskPiece, TextureMasks};
        let of = |path: Option<&str>| TextureMasks {
            pieces: vec![
                MaskPiece {
                    path: path.map(str::to_string),
                    color: path.is_none().then_some([1.0, 0.5, 0.0, 0.5]),
                    wrap: true,
                    corners: [[10.0, 20.0], [30.0, 20.0], [10.0, 40.0]],
                },
                MaskPiece {
                    path: Some("Round".into()),
                    color: None,
                    wrap: false,
                    corners: [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                },
            ],
            file: true,
        };
        let mut asked = Vec::new();
        let mut image = |path: &str, wrap: bool| {
            asked.push((path.to_string(), wrap));
            (path != "Missing").then(bevy::asset::Handle::default)
        };
        let cut = masks(Some(of(Some("Square"))), SEAT, &mut image).expect("both have a picture");
        assert!(cut.file && cut.masks.len() == 2);
        assert!(cut.masks[0].texture.is_some() && cut.masks[0].color == [1.0; 4]);
        let want = [(20.0, 560.0), (60.0, 560.0), (20.0, 520.0)].map(Vec2::from);
        assert_eq!(cut.masks[0].corners, want);
        let solid = masks(Some(of(None)), SEAT, &mut image).expect("a colour is a picture");
        assert!(solid.masks[0].texture.is_none());
        assert_eq!(solid.masks[0].color, [1.0, 0.5, 0.0, 0.5]);
        assert!(
            masks(Some(of(Some("Missing"))), SEAT, &mut image).is_none(),
            "one mask without a picture leaves the texture whole"
        );
        assert!(masks(None, SEAT, &mut image).is_none());
        assert_eq!(asked[0], ("Square".to_string(), true));
        assert_eq!(asked[1], ("Round".to_string(), false));
    }
}
