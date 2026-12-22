//! Error-bounded meshes of a tile: a right-triangulated irregular network over the lattice. A mesh
//! for a maximum error splits a triangle at its hypotenuse's midpoint wherever the surface leaves
//! it by more. The error is kept per midpoint, so the two triangles on a hypotenuse always split
//! together and no mesh cracks inside its tile.
//!
//! The error is the distance to the triangle's plane, which is what shows from afar: a height
//! difference counts a cliff's sideways shift of a yard as several. On the tile's rim it is the
//! height difference all the same, since a neighbour's mesh meets it there and the skirt that hides
//! the step hangs a fixed depth.

use std::sync::OnceLock;

use crate::lattice::{at, Lattice, N, STEP};

/// The meshes' maximum errors in yards, finest first.
pub const LEVEL_ERRORS: [f32; 5] = [0.75, 1.5, 3.0, 6.0, 12.0];

/// How far a tile's skirt hangs below its edge for a mesh of error `e`: more than two neighbours'
/// surfaces can differ when their levels are one apart.
pub fn skirt_depth(e: f32) -> f32 {
    4.0 * e + 8.0
}

/// One indexed mesh in lattice units, counter-clockwise from above.
#[derive(Debug, Clone, Default)]
pub struct FarMesh {
    /// `(row, column, height)`: lattice steps south and east of the tile's north-west corner, and
    /// yards. A skirt vertex repeats its edge vertex's row and column.
    pub vertices: Vec<(u16, u16, f32)>,
    pub indices: Vec<u32>,
    /// How many of `vertices` and `indices` are the surface; the skirt follows them.
    pub surface_vertices: usize,
    pub surface_indices: usize,
}

impl FarMesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

/// A lattice point, `(row, column)`.
type P = (u16, u16);

fn mid(a: P, b: P) -> P {
    ((a.0 + b.0) / 2, (a.1 + b.1) / 2)
}

fn index(p: P) -> usize {
    at(p.0 as usize, p.1 as usize)
}

/// A right triangle: the hypotenuse's ends and the right-angle corner.
type Tri = [P; 3];

/// The two halves of a triangle. They keep its winding.
fn split([a, b, c]: Tri) -> [Tri; 2] {
    let m = mid(a, b);
    [[c, a, m], [b, c, m]]
}

/// The tile's two halves, counter-clockwise from above (+X north, +Y west).
fn roots() -> [Tri; 2] {
    let e = (N - 1) as u16;
    [[(0, 0), (e, e), (0, e)], [(e, e), (0, 0), (e, 0)]]
}

/// Whether a triangle's hypotenuse midpoint is a lattice point: the smallest triangles' is not.
fn splits([a, b, _]: Tri) -> bool {
    (a.0 + b.0) % 2 == 0 && (a.1 + b.1) % 2 == 0
}

/// Every triangle of the tree that can split, largest first.
fn tree() -> &'static [Tri] {
    static TREE: OnceLock<Vec<Tri>> = OnceLock::new();
    TREE.get_or_init(|| {
        let mut out = roots().to_vec();
        let mut i = 0;
        while i < out.len() {
            let halves = split(out[i]);
            out.extend(halves.into_iter().filter(|t| splits(*t)));
            i += 1;
        }
        out
    })
}

/// The farthest any lattice point inside `tri` lies from its plane; a rim point by its height.
fn deviation(h: &[f32], [a, b, c]: Tri) -> f32 {
    let p = |q: P| (i32::from(q.0), i32::from(q.1));
    let ((ar, ac), (br, bc), (cr, cc)) = (p(a), p(b), p(c));
    // The legs, walked in half steps: a leg along a lattice axis has a point at each even pair of
    // halves, a diagonal one also at each odd pair, the cell centres between its steps.
    let steps = (ar - cr).abs().max((ac - cc).abs());
    let (u, v) = (
        ((ar - cr) / steps, (ac - cc) / steps),
        ((br - cr) / steps, (bc - cc) / steps),
    );
    let diagonal = u.0 != 0 && u.1 != 0;
    let (ha, hb, hc) = (h[index(a)], h[index(b)], h[index(c)]);
    let n = 2 * steps;
    let (du, dv) = ((ha - hc) / n as f32, (hb - hc) / n as f32);
    // The plane's lean, height per yard along the two legs.
    let half = lattice_yards(u) / 2.0;
    let cos = 1.0 / (1.0 + (du / half).powi(2) + (dv / half).powi(2)).sqrt();
    let last = N as i32 - 1;
    let mut worst = 0.0f32;
    for s in 0..=n {
        let odd = s % 2;
        if odd == 1 && !diagonal {
            continue;
        }
        let mut t = odd;
        while t <= n - s {
            let r = cr + (s * u.0 + t * v.0) / 2;
            let col = cc + (s * u.1 + t * v.1) / 2;
            let flat = hc + du * s as f32 + dv * t as f32;
            let rim = r == 0 || col == 0 || r == last || col == last;
            let off = (h[at(r as usize, col as usize)] - flat).abs();
            worst = worst.max(if rim { off } else { off * cos });
            t += 2;
        }
    }
    worst
}

/// The length of a step of `(rows, columns)` along a leg.
fn lattice_yards((r, c): (i32, i32)) -> f32 {
    STEP * ((r * r + c * c) as f32).sqrt()
}

/// Per lattice point, the largest error a mesh makes by not splitting there, over both
/// triangles that share the point's hypotenuse and everything below them.
pub fn error_map(lattice: &Lattice) -> Vec<f32> {
    let h = &lattice.heights;
    let mut errors = vec![0.0f32; N * N];
    // From the smallest up, so a parent reads its children's final values.
    for &tri in tree().iter().rev() {
        let mut worst = deviation(h, tri);
        for half in split(tri) {
            if splits(half) {
                worst = worst.max(errors[index(mid(half[0], half[1]))]);
            }
        }
        let m = index(mid(tri[0], tri[1]));
        errors[m] = errors[m].max(worst);
    }
    errors
}

/// The mesh whose every triangle has the terrain above and below it within `e` yards, with skirts.
pub fn mesh(lattice: &Lattice, errors: &[f32], e: f32) -> FarMesh {
    const NONE: u32 = u32::MAX;
    let mut ids = vec![NONE; N * N];
    let mut out = FarMesh::default();
    let mut stack: Vec<Tri> = roots().to_vec();
    while let Some(tri) = stack.pop() {
        if splits(tri) && errors[index(mid(tri[0], tri[1]))] > e {
            stack.extend(split(tri));
            continue;
        }
        for p in tri {
            let id = &mut ids[index(p)];
            if *id == NONE {
                *id = out.vertices.len() as u32;
                out.vertices.push((p.0, p.1, lattice.heights[index(p)]));
            }
            out.indices.push(*id);
        }
    }
    out.surface_vertices = out.vertices.len();
    out.surface_indices = out.indices.len();
    let depth = skirt_depth(e);
    let last = N - 1;
    // Each edge walked with the tile on the left, so its skirt faces out.
    let edges: [fn(usize) -> (usize, usize); 4] = [
        |i| (0, N - 1 - i),
        |i| (i, 0),
        |i| (N - 1, i),
        |i| (N - 1 - i, N - 1),
    ];
    for edge in edges {
        let mut above: Option<(u32, u32)> = None;
        for i in 0..=last {
            let (r, c) = edge(i);
            let top = ids[at(r, c)];
            if top == NONE {
                continue;
            }
            let bottom = out.vertices.len() as u32;
            out.vertices
                .push((r as u16, c as u16, lattice.heights[at(r, c)] - depth));
            if let Some((top0, bottom0)) = above {
                out.indices
                    .extend_from_slice(&[top0, bottom0, bottom, top0, bottom, top]);
            }
            above = Some((top, bottom));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A rough field from a fixed generator: hills with noise on them.
    fn field(seed: u32, rough: f32) -> Lattice {
        let mut state = seed.wrapping_mul(2_654_435_769) | 1;
        let mut noise = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state as f32 / u32::MAX as f32) - 0.5
        };
        let heights = (0..N * N)
            .map(|i| {
                let (r, c) = ((i / N) as f32, (i % N) as f32);
                60.0 * (r * 0.021).sin() * (c * 0.034).cos() + rough * noise()
            })
            .collect();
        Lattice::from_heights(heights)
    }

    /// The mesh's height at every lattice point off its surface triangles, and the cosine of its
    /// lean there.
    fn surface(mesh: &FarMesh) -> Vec<(f32, f32)> {
        let mut out = vec![(f32::NAN, 1.0); N * N];
        for t in mesh.indices[..mesh.surface_indices].as_chunks::<3>().0 {
            let v = [0, 1, 2].map(|k| {
                let (r, c, h) = mesh.vertices[t[k] as usize];
                (i64::from(r), i64::from(c), h)
            });
            let area = |a: (i64, i64), b: (i64, i64), c: (i64, i64)| {
                (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
            };
            let q = |k: usize| (v[k].0, v[k].1);
            let whole = area(q(0), q(1), q(2));
            assert!(whole > 0, "a triangle is not counter-clockwise from above");
            let p = v.map(|(r, c, h)| [r as f32 * STEP, c as f32 * STEP, h]);
            let (e, f) = (
                [0, 1, 2].map(|i| p[1][i] - p[0][i]),
                [0, 1, 2].map(|i| p[2][i] - p[0][i]),
            );
            let n = crate::lattice::normalized([
                e[1] * f[2] - e[2] * f[1],
                e[2] * f[0] - e[0] * f[2],
                e[0] * f[1] - e[1] * f[0],
            ]);
            let (r0, r1) = (v.iter().map(|x| x.0).min(), v.iter().map(|x| x.0).max());
            let (c0, c1) = (v.iter().map(|x| x.1).min(), v.iter().map(|x| x.1).max());
            for r in r0.unwrap()..=r1.unwrap() {
                for c in c0.unwrap()..=c1.unwrap() {
                    let w = [
                        area(q(1), q(2), (r, c)),
                        area(q(2), q(0), (r, c)),
                        area(q(0), q(1), (r, c)),
                    ];
                    if w.iter().any(|&x| x < 0) {
                        continue;
                    }
                    let h: f64 = (0..3)
                        .map(|k| f64::from(v[k].2) * w[k] as f64 / whole as f64)
                        .sum();
                    out[at(r as usize, c as usize)] = (h as f32, n[2].abs());
                }
            }
        }
        out
    }

    #[test]
    fn every_point_lies_within_the_level_s_error() {
        for (seed, rough) in [(1, 0.0), (2, 4.0), (3, 30.0)] {
            let lattice = field(seed, rough);
            let errors = error_map(&lattice);
            for e in LEVEL_ERRORS {
                let drawn = surface(&mesh(&lattice, &errors, e));
                for (i, (&(got, cos), &want)) in drawn.iter().zip(&lattice.heights).enumerate() {
                    let (r, c) = (i / N, i % N);
                    let rim = [r, c].iter().any(|&v| v == 0 || v == N - 1);
                    let off = (got - want).abs() * if rim { 1.0 } else { cos };
                    assert!(
                        off <= e + 1e-2,
                        "seed {seed}, e {e}, point {i}: {got} against {want}"
                    );
                }
            }
        }
    }

    #[test]
    fn no_mesh_has_a_t_junction() {
        let lattice = field(7, 12.0);
        let errors = error_map(&lattice);
        for e in LEVEL_ERRORS {
            let m = mesh(&lattice, &errors, e);
            let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
            for t in m.indices[..m.surface_indices].as_chunks::<3>().0 {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    *edges.entry((a.min(b), a.max(b))).or_default() += 1;
                }
            }
            let rim = |v: u32, w: u32| {
                let (a, b) = (m.vertices[v as usize], m.vertices[w as usize]);
                let last = (N - 1) as u16;
                (a.0 == b.0 && (a.0 == 0 || a.0 == last))
                    || (a.1 == b.1 && (a.1 == 0 || a.1 == last))
            };
            for (&(a, b), &n) in &edges {
                let want = if rim(a, b) { 1 } else { 2 };
                assert_eq!(n, want, "e {e}: an edge is shared by {n} triangles");
            }
        }
    }

    #[test]
    fn a_mirrored_field_has_a_mirrored_error_map() {
        let lattice = field(5, 9.0);
        // The tree is symmetric across the diagonal its two roots share.
        let mut turned = vec![0.0; N * N];
        for r in 0..N {
            for c in 0..N {
                turned[at(c, r)] = lattice.heights[at(r, c)];
            }
        }
        let (a, b) = (
            error_map(&lattice),
            error_map(&Lattice::from_heights(turned)),
        );
        for r in 0..N {
            for c in 0..N {
                assert!((a[at(r, c)] - b[at(c, r)]).abs() < 1e-3, "{r},{c}");
            }
        }
    }

    #[test]
    fn a_flat_field_is_two_triangles_and_its_skirts() {
        let lattice = Lattice::from_heights(vec![12.0; N * N]);
        let m = mesh(&lattice, &error_map(&lattice), LEVEL_ERRORS[0]);
        assert_eq!(m.surface_indices, 6);
        assert_eq!(m.surface_vertices, 4);
        assert_eq!(m.triangle_count(), 2 + 4 * 2);
    }

    #[test]
    fn a_skirt_hangs_below_each_edge_vertex() {
        let lattice = field(3, 6.0);
        let e = LEVEL_ERRORS[2];
        let m = mesh(&lattice, &error_map(&lattice), e);
        let top: HashMap<(u16, u16), f32> = m.vertices[..m.surface_vertices]
            .iter()
            .map(|v| ((v.0, v.1), v.2))
            .collect();
        for v in &m.vertices[m.surface_vertices..] {
            assert!(
                (top[&(v.0, v.1)] - skirt_depth(e) - v.2).abs() < 1e-3,
                "{v:?} does not repeat its edge vertex"
            );
        }
        // Every rim vertex carries one, the four corners two.
        let last = (N - 1) as u16;
        let rim = top
            .keys()
            .filter(|p| p.0 == 0 || p.1 == 0 || p.0 == last || p.1 == last)
            .count();
        assert_eq!(m.vertices.len() - m.surface_vertices, rim + 4);
    }
}
