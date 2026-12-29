//! tortoise: a giant tree's card. Past the wall a far view draws the map's largest models as far
//! copies of their files ([`crate::landmark`]); a forest of giants is thousands of such parts,
//! each a draw. Where a tree stands so far off that its shape no longer shows, the far view draws
//! its card in the copy's place: two pictures of it from the side, at right angles, on two
//! crossed upright quads, and all the cards of a neighbourhood are one mesh.
//!
//! The pictures are drawn here once a file, from the far copy's own parts in the pose the file
//! holds: unlit colour and how much of each pixel the tree covers. The client lights and fogs
//! them as it does the copy.
//!
//! Deviation (tortoise, the `horizonDistance` CVar): the reference draws no model past
//! `farclip`, because its horizon is an outline alone.

use crate::landmark::{Blend, Part};

/// One view's picture, pixels: a tree is taller than wide.
pub const WIDE: usize = 256;
pub const TALL: usize = 512;
/// The whole picture, both views side by side.
pub const EDGE: usize = 2 * WIDE;

/// The picture is drawn at this many times its size and reduced, for soft edges.
const FINE: usize = 2;
/// A texture is read at the first of its levels no larger than this: the picture shows a yard of
/// bark in a pixel or two.
pub const SHEET_EDGE: u32 = 128;
/// The quads are this much wider and taller than the tree, so that no view's edge texel is the
/// other's neighbour.
const MARGIN: f32 = 1.04;
/// A tree's crown is the cut-out parts, at least this share of the copy's surface: a rock or a
/// tower has none, and two crossed quads of a solid body show their cross. And at most this
/// share, for a tree has a trunk: a statue with cut-out wings and nothing else is none. (The
/// giants of the stock maps have 0.56 to 0.97.)
const LEAST_CROWN: f32 = 0.5;
const MOST_CROWN: f32 = 0.985;
/// The narrower side of its footprint is at least this share of the wider: a wall or a bridge is
/// no cross either.
const LEAST_ROUND: f32 = 0.55;
/// The alpha a cut-out's texel is tested at as the picture is drawn, 0 to 255.
const KEY: f32 = 127.5;

/// A texture's level as gamma RGBA bytes, row by row.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// A model's card.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// Gamma RGBA, [`EDGE`] square and each level half the last down to one pixel. The left half
    /// looks along the model's y and shows its x from left to right, the right half looks along
    /// its x and shows its y; the top row is the tree's top.
    pub levels: Vec<Vec<u8>>,
    /// The upright line the two quads cross on, the model's x and y (WoW model space).
    pub axis: [f32; 2],
    /// Half a quad's width, yards of the model.
    pub half: f32,
    /// The quads' lower and upper edge, the model's z.
    pub foot: f32,
    pub top: f32,
}

impl Card {
    /// The corners of the quad of `view` (0 or 1) in model space with their place in the
    /// picture, counter-clockwise from the lower left as the view sees it.
    pub fn quad(&self, view: usize) -> [([f32; 3], [f32; 2]); 4] {
        let across = |side: f32, z: f32| {
            let mut p = [self.axis[0], self.axis[1], z];
            p[view] += side * self.half;
            p
        };
        let (u0, u1) = (0.5 * view as f32, 0.5 * (view + 1) as f32);
        // Half a texel inside its own half of the picture.
        let inset = 0.5 / EDGE as f32;
        [
            (across(-1.0, self.foot), [u0 + inset, 1.0]),
            (across(1.0, self.foot), [u1 - inset, 1.0]),
            (across(1.0, self.top), [u1 - inset, 0.0]),
            (across(-1.0, self.top), [u0 + inset, 0.0]),
        ]
    }

    /// The model's height the card spans, yards of the model.
    pub fn height(&self) -> f32 {
        self.top - self.foot
    }
}

fn area(part: &Part) -> f32 {
    let at = |i: u32| part.positions[i as usize];
    part.indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|tri| {
            let (a, b, c) = (at(tri[0]), at(tri[1]), at(tri[2]));
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let cross = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            0.5 * (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt()
        })
        .sum()
}

/// The box of a copy's parts, `(min, max)`; `None` for no vertex.
fn bounds(parts: &[Part]) -> Option<([f32; 3], [f32; 3])> {
    let mut all = parts.iter().flat_map(|p| p.positions.iter());
    let first = *all.next()?;
    Some(all.fold((first, first), |(lo, hi), p| {
        (
            std::array::from_fn(|i| lo[i].min(p[i])),
            std::array::from_fn(|i| hi[i].max(p[i])),
        )
    }))
}

/// Whether a far copy of these parts is a tree two crossed pictures can stand for: it has a
/// crown over a trunk, no fire or glow, and a footprint about as long as wide.
pub fn suits(parts: &[Part]) -> bool {
    let Some((lo, hi)) = bounds(parts) else {
        return false;
    };
    let span = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let (narrow, wide) = (span[0].min(span[1]), span[0].max(span[1]));
    if !(span[2] > 0.0 && narrow >= LEAST_ROUND * wide && wide > 0.0) {
        return false;
    }
    if parts
        .iter()
        .any(|p| p.draw.unlit || matches!(p.draw.blend, Blend::Add | Blend::Alpha))
    {
        return false;
    }
    (LEAST_CROWN..=MOST_CROWN).contains(&crown_share(parts))
}

/// The share of a copy's surface that is cut out: a tree's crown.
pub fn crown_share(parts: &[Part]) -> f32 {
    let whole: f32 = parts.iter().map(area).sum();
    let crown: f32 = parts
        .iter()
        .filter(|p| p.draw.blend == Blend::Cutout)
        .map(area)
        .sum();
    if whole > 0.0 {
        crown / whole
    } else {
        0.0
    }
}

/// One view's picture while it is drawn, [`FINE`] times the size.
struct Canvas {
    wide: usize,
    tall: usize,
    /// The colour of what is nearest at each pixel, and how near; `f32::MAX` for nothing.
    colour: Vec<[f32; 3]>,
    near: Vec<f32>,
}

impl Canvas {
    fn new() -> Self {
        let (wide, tall) = (WIDE * FINE, TALL * FINE);
        Self {
            wide,
            tall,
            colour: vec![[0.0; 3]; wide * tall],
            near: vec![f32::MAX; wide * tall],
        }
    }

    /// Draws a triangle of corners `at` (pixels and depth) where `texel` answers a colour for the
    /// weights of its corners, or `None` for a pixel its cut-out leaves open.
    fn triangle(&mut self, at: [[f32; 3]; 3], mut texel: impl FnMut([f32; 3]) -> Option<[f32; 3]>) {
        let [a, b, c] = at;
        let double = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if double.abs() < 1e-9 || !double.is_finite() {
            return;
        }
        let low = |f: fn(f32, f32) -> f32, i: usize| f(f(a[i], b[i]), c[i]);
        let (x0, x1) = (low(f32::min, 0).floor(), low(f32::max, 0).ceil());
        let (y0, y1) = (low(f32::min, 1).floor(), low(f32::max, 1).ceil());
        let (x0, x1) = (x0.max(0.0) as usize, (x1.min(self.wide as f32)) as usize);
        let (y0, y1) = (y0.max(0.0) as usize, (y1.min(self.tall as f32)) as usize);
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let wa = ((b[0] - px) * (c[1] - py) - (b[1] - py) * (c[0] - px)) / double;
                let wb = ((c[0] - px) * (a[1] - py) - (c[1] - py) * (a[0] - px)) / double;
                let wc = 1.0 - wa - wb;
                if wa < 0.0 || wb < 0.0 || wc < 0.0 {
                    continue;
                }
                let depth = wa * a[2] + wb * b[2] + wc * c[2];
                let i = y * self.wide + x;
                if depth >= self.near[i] {
                    continue;
                }
                if let Some(colour) = texel([wa, wb, wc]) {
                    self.near[i] = depth;
                    self.colour[i] = colour;
                }
            }
        }
    }

    /// The picture at its own size: each pixel the mean colour of what covers it and, as alpha,
    /// how much of it is covered.
    fn reduced(&self) -> Vec<[f32; 4]> {
        let mut out = Vec::with_capacity(WIDE * TALL);
        for y in 0..TALL {
            for x in 0..WIDE {
                let (mut sum, mut hit) = ([0.0f32; 3], 0.0f32);
                for fy in 0..FINE {
                    for fx in 0..FINE {
                        let i = (y * FINE + fy) * self.wide + x * FINE + fx;
                        if self.near[i] < f32::MAX {
                            hit += 1.0;
                            for (s, c) in sum.iter_mut().zip(self.colour[i]) {
                                *s += c;
                            }
                        }
                    }
                }
                let mean = sum.map(|s| s / hit.max(1.0));
                out.push([mean[0], mean[1], mean[2], hit / (FINE * FINE) as f32]);
            }
        }
        out
    }
}

/// A sheet's texel at `uv`, 0 to 1 a channel, repeated or held at its edges.
fn sample(sheet: &Sheet, uv: [f32; 2], wrap: (bool, bool)) -> [f32; 4] {
    let place = |v: f32, n: usize, repeat: bool| {
        let v = if repeat {
            v - v.floor()
        } else {
            v.clamp(0.0, 1.0)
        };
        ((v * n as f32) as usize).min(n.saturating_sub(1))
    };
    let (x, y) = (
        place(uv[0], sheet.width, wrap.0),
        place(uv[1], sheet.height, wrap.1),
    );
    let i = (y * sheet.width + x) * 4;
    match sheet.rgba.get(i..i + 4) {
        Some(px) => std::array::from_fn(|ch| f32::from(px[ch]) / 255.0),
        None => [0.5, 0.5, 0.5, 1.0],
    }
}

/// The card of a far copy's parts, or `None` for one that is no tree ([`suits`]). `sheet`
/// answers a texture file's picture; a part whose texture it cannot read is drawn grey.
pub fn card(parts: &[Part], sheet: &mut dyn FnMut(&str) -> Option<Sheet>) -> Option<Card> {
    if !suits(parts) {
        return None;
    }
    let (lo, hi) = bounds(parts)?;
    let axis = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    let half = (hi[0] - lo[0]).max(hi[1] - lo[1]) / 2.0 * MARGIN;
    let rise = (hi[2] - lo[2]) * (MARGIN - 1.0) / 2.0;
    let (foot, top) = (lo[2] - rise, hi[2] + rise);
    let sheets: Vec<Option<Sheet>> = parts
        .iter()
        .map(|p| p.draw.texture.as_deref().and_then(&mut *sheet))
        .collect();

    let mut views = Vec::with_capacity(2);
    for view in 0..2 {
        let mut canvas = Canvas::new();
        let (wide, tall) = (canvas.wide as f32, canvas.tall as f32);
        for (part, sheet) in parts.iter().zip(&sheets) {
            let cut = part.draw.blend != Blend::Opaque;
            for tri in part.indices.as_chunks::<3>().0 {
                let corner = |i: u32| part.positions.get(i as usize).copied();
                let (Some(a), Some(b), Some(c)) = (corner(tri[0]), corner(tri[1]), corner(tri[2]))
                else {
                    continue;
                };
                let on = |p: [f32; 3]| {
                    [
                        (p[view] - (axis[view] - half)) / (2.0 * half) * wide,
                        (top - p[2]) / (top - foot) * tall,
                        p[1 - view],
                    ]
                };
                let of = |list: &[[f32; 2]], i: u32| list.get(i as usize).copied();
                let uvs = [tri[0], tri[1], tri[2]].map(|i| of(&part.uvs, i).unwrap_or([0.0; 2]));
                let tint = part
                    .colors
                    .get(tri[0] as usize)
                    .map_or([1.0; 3], |c| [c[0], c[1], c[2]]);
                // A flat part holds each surface's colour at its vertices.
                let flat = part.flat.get(tri[0] as usize).copied();
                canvas.triangle([on(a), on(b), on(c)], |w| {
                    let texel = match (flat, sheet) {
                        (Some([r, g, b]), _) => [r, g, b, 1.0],
                        (None, Some(sheet)) => {
                            let uv = std::array::from_fn(|k| {
                                w[0] * uvs[0][k] + w[1] * uvs[1][k] + w[2] * uvs[2][k]
                            });
                            sample(sheet, uv, part.draw.wrap)
                        }
                        (None, None) => [0.5, 0.5, 0.5, 1.0],
                    };
                    (!cut || texel[3] * 255.0 >= KEY)
                        .then(|| std::array::from_fn(|ch| texel[ch] * tint[ch]))
                });
            }
        }
        views.push(canvas.reduced());
    }

    // Both views side by side. A pixel nothing covers takes the tree's mean colour, so that a
    // texel between leaf and air is the leaf's colour at half its cover and not a dark rim.
    let (mut mean, mut weight) = ([0.0f32; 3], 0.0f32);
    for px in views.iter().flatten() {
        for (m, c) in mean.iter_mut().zip(px) {
            *m += c * px[3];
        }
        weight += px[3];
    }
    if weight <= 0.0 {
        return None;
    }
    let mean = mean.map(|m| m / weight);
    let mut level: Vec<[f32; 4]> = Vec::with_capacity(EDGE * EDGE);
    for y in 0..EDGE {
        for x in 0..EDGE {
            let px = views[x / WIDE][y * WIDE + x % WIDE];
            level.push(if px[3] > 0.0 {
                px
            } else {
                [mean[0], mean[1], mean[2], 0.0]
            });
        }
    }

    // Every level holds its texels' plain cover: a card is blended by it, as a crown's own
    // leaves are past the wall.
    let mut levels = Vec::new();
    let mut edge = EDGE;
    loop {
        levels.push(
            level
                .iter()
                .flat_map(|px| {
                    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                    [byte(px[0]), byte(px[1]), byte(px[2]), byte(px[3])]
                })
                .collect(),
        );
        if edge == 1 {
            break;
        }
        level = halved(&level, edge, mean);
        edge /= 2;
    }
    Some(Card {
        levels,
        axis,
        half,
        foot,
        top,
    })
}

/// The next smaller level of a square one of the side `edge`: each texel the mean of four, its
/// colour by their cover, or `mean` where none of them is covered.
fn halved(level: &[[f32; 4]], edge: usize, mean: [f32; 3]) -> Vec<[f32; 4]> {
    let half = edge / 2;
    let mut out = Vec::with_capacity(half * half);
    for y in 0..half {
        for x in 0..half {
            let (mut sum, mut alpha) = ([0.0f32; 3], 0.0f32);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let px = level[(2 * y + dy) * edge + 2 * x + dx];
                for (s, c) in sum.iter_mut().zip(px) {
                    *s += c * px[3];
                }
                alpha += px[3];
            }
            let colour = if alpha > 0.0 {
                sum.map(|s| s / alpha)
            } else {
                mean
            };
            out.push([colour[0], colour[1], colour[2], alpha / 4.0]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::When;
    use crate::landmark::Draw;

    fn part(blend: Blend, texture: &str, quad: [[f32; 3]; 4]) -> Part {
        Part {
            draw: Draw {
                texture: Some(texture.into()),
                wrap: (false, false),
                blend,
                two_sided: true,
                unlit: false,
                cut: [0; 3],
            },
            when: When::Always,
            positions: quad.to_vec(),
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            colors: vec![[1.0; 4]; 4],
            flat: Vec::new(),
            indices: vec![0, 1, 2, 0, 2, 3],
        }
    }

    /// A trunk 4 yd wide and 60 tall under a crown of two crossed cards 40 yd wide.
    fn tree() -> Vec<Part> {
        let upright = |along: usize, half: f32, z0: f32, z1: f32| {
            let p = |side: f32, z: f32| {
                let mut p = [0.0, 0.0, z];
                p[along] = side * half;
                p
            };
            [p(-1.0, z0), p(1.0, z0), p(1.0, z1), p(-1.0, z1)]
        };
        vec![
            part(Blend::Opaque, "bark", upright(0, 2.0, 0.0, 60.0)),
            part(Blend::Opaque, "bark", upright(1, 2.0, 0.0, 60.0)),
            part(Blend::Cutout, "leaves", upright(0, 20.0, 50.0, 100.0)),
            part(Blend::Cutout, "leaves", upright(1, 20.0, 50.0, 100.0)),
        ]
    }

    /// Brown bark, and leaves that are green in a disc and cut away round it.
    fn sheet(name: &str) -> Option<Sheet> {
        let n = 32;
        let mut rgba = Vec::new();
        for y in 0..n {
            for x in 0..n {
                let (dx, dy) = (x as f32 - 15.5, y as f32 - 15.5);
                let leaf = dx * dx + dy * dy < 12.0 * 12.0;
                rgba.extend(match name {
                    "bark" => [100, 60, 20, 255],
                    _ if leaf => [20, 200, 40, 255],
                    _ => [0, 0, 0, 0],
                });
            }
        }
        Some(Sheet {
            width: n,
            height: n,
            rgba,
        })
    }

    fn texel(card: &Card, level: usize, x: usize, y: usize) -> [u8; 4] {
        let edge = EDGE >> level;
        let i = (y * edge + x) * 4;
        card.levels[level][i..i + 4].try_into().expect("a texel")
    }

    /// The card shows the trunk and the crown from both sides, cut where the leaves are, and its
    /// quads span the tree with a margin.
    #[test]
    fn a_tree_is_drawn_from_two_sides() {
        let card = card(&tree(), &mut sheet).expect("a tree");
        assert_eq!(card.axis, [0.0, 0.0]);
        assert!((card.half - 20.0 * MARGIN).abs() < 1e-3);
        assert!(card.foot < 0.0 && card.top > 100.0 && card.height() < 105.0);
        assert_eq!(card.levels.len(), 10);
        assert_eq!(card.levels[0].len(), EDGE * EDGE * 4);
        assert_eq!(card.levels[9].len(), 4);
        for view in 0..2 {
            let x = view * WIDE + WIDE / 2;
            // The trunk in the middle near the foot, bark all through.
            let trunk = texel(&card, 0, x, TALL - 40);
            assert_eq!(trunk, [100, 60, 20, 255], "view {view}");
            // The crown's middle is leaf, its corner is cut away, beside the trunk is air.
            let crown = texel(&card, 0, x, TALL / 4 + 8);
            assert!(crown[1] > 150 && crown[3] == 255, "{crown:?}");
            assert_eq!(texel(&card, 0, view * WIDE + 16, 16)[3], 0);
            let air = texel(&card, 0, view * WIDE + 40, TALL - 40);
            assert_eq!(air[3], 0);
            // Air holds the tree's mean colour, not black.
            assert!(air[0] > 0 && air[1] > 0);
        }
    }

    /// A level far down still covers what the picture covers: a card is blended by its cover,
    /// so a crown far off is as thick as near.
    #[test]
    fn a_small_level_keeps_the_crown() {
        let card = card(&tree(), &mut sheet).expect("a tree");
        let share = |level: usize| {
            let texels = card.levels[level].as_chunks::<4>().0;
            texels
                .iter()
                .map(|px| f32::from(px[3]) / 255.0)
                .sum::<f32>()
                / texels.len() as f32
        };
        let whole = share(0);
        assert!(whole > 0.05 && whole < 0.5, "{whole}");
        for level in 1..7 {
            let small = share(level);
            assert!((small - whole).abs() < 0.01, "level {level}: {small}");
        }
    }

    /// The quads cross on the axis, upright, each with its half of the picture.
    #[test]
    fn the_quads_cross_on_the_trunk() {
        let card = card(&tree(), &mut sheet).expect("a tree");
        let a = card.quad(0);
        let b = card.quad(1);
        assert_eq!(a[0].0, [-card.half, 0.0, card.foot]);
        assert_eq!(a[2].0, [card.half, 0.0, card.top]);
        assert_eq!(b[0].0, [0.0, -card.half, card.foot]);
        assert!(a[0].1[0] > 0.0 && a[1].1[0] < 0.5 && b[0].1[0] > 0.5 && b[1].1[0] < 1.0);
        assert_eq!((a[0].1[1], a[3].1[1]), (1.0, 0.0));
    }

    /// What is no tree keeps its far copy: a rock without a crown, a wall, a lava fall.
    #[test]
    fn only_a_tree_gets_a_card() {
        assert!(suits(&tree()));
        let rock: Vec<Part> = tree().into_iter().take(2).collect();
        assert!(!suits(&rock));
        let mut wall = tree();
        for p in &mut wall {
            for v in &mut p.positions {
                v[1] *= 0.2;
            }
        }
        assert!(!suits(&wall));
        let mut fall = tree();
        fall[3].draw.blend = Blend::Add;
        assert!(!suits(&fall));
        let mut lamp = tree();
        lamp[0].draw.unlit = true;
        assert!(!suits(&lamp));
        assert!(!suits(&[]));
        // Cut-out wings and no trunk: a statue.
        let statue: Vec<Part> = tree().into_iter().skip(2).collect();
        assert!(!suits(&statue));
        assert_eq!(card(&rock, &mut sheet), None);
    }
}
