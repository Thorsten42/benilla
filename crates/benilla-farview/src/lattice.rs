//! A tile's terrain on one square lattice: 257 × 257 points at half the ADT's vertex spacing, so
//! both of its vertex grids lie on it.

use benilla_formats::{ChunkMesh, TILE_SIZE};

/// Lattice points along a tile's edge, 2^8 + 1.
pub const N: usize = 257;

/// Yards between lattice points.
pub const STEP: f32 = TILE_SIZE / (N as f32 - 1.0);

/// Vertices in a chunk: 9 × 9 corners and 8 × 8 cell centres, 17 to a row pair.
const CHUNK_VERTS: usize = 145;

/// Heights and normals over a tile, row-major: row 0 is the north edge, column 0 the west one.
///
/// Even rows and columns are the ADT's 129 × 129 corner vertices, odd ones its 128 × 128 cell
/// centres; the rest is the mean of its two corner neighbours. Those points lie on the edges of
/// the real four-triangle cells, so the lattice adds no error of its own.
pub struct Lattice {
    pub heights: Vec<f32>,
    /// Unit normals, WoW axes; straight up where the tile authors none.
    pub normals: Vec<[f32; 3]>,
}

/// The index of a lattice point.
pub fn at(row: usize, col: usize) -> usize {
    row * N + col
}

impl Lattice {
    /// Lays a tile's chunks out by their index. A tile that lacks a chunk is level there, at the
    /// mean height of the ones it has.
    pub fn from_chunks(chunks: &[ChunkMesh]) -> Self {
        let mut heights = vec![f32::NAN; N * N];
        let mut normals = vec![[0.0, 0.0, 1.0]; N * N];
        for chunk in chunks {
            let (r0, c0) = (chunk.index_y as usize * 16, chunk.index_x as usize * 16);
            if r0 + 16 >= N || c0 + 16 >= N || chunk.positions.len() < CHUNK_VERTS {
                continue;
            }
            for i in 0..CHUNK_VERTS {
                let (row, col) = (i / 17, i % 17);
                // Nine corners, then the eight centres half a cell south and east.
                let (r, c) = if col < 9 {
                    (row * 2, col * 2)
                } else {
                    (row * 2 + 1, (col - 9) * 2 + 1)
                };
                let k = at(r0 + r, c0 + c);
                heights[k] = chunk.positions[i][2];
                if let Some(n) = chunk.normals.get(i) {
                    normals[k] = *n;
                }
            }
        }
        let (sum, count) = heights
            .iter()
            .filter(|h| h.is_finite())
            .fold((0.0f64, 0u32), |(s, n), &h| (s + f64::from(h), n + 1));
        let level = if count > 0 {
            (sum / f64::from(count)) as f32
        } else {
            0.0
        };
        for r in 0..N {
            for c in 0..N {
                if (r + c) % 2 == 0 && !heights[at(r, c)].is_finite() {
                    heights[at(r, c)] = level;
                }
            }
        }
        let mut lattice = Self { heights, normals };
        lattice.fill_edges();
        lattice
    }

    /// A lattice from heights alone, every point given.
    pub fn from_heights(heights: Vec<f32>) -> Self {
        assert_eq!(heights.len(), N * N, "a lattice is {N} × {N}");
        Self {
            heights,
            normals: vec![[0.0, 0.0, 1.0]; N * N],
        }
    }

    /// The points between two corners, on the edge that joins them.
    fn fill_edges(&mut self) {
        for r in 0..N {
            for c in 0..N {
                let (a, b) = match (r % 2, c % 2) {
                    (0, 1) => (at(r, c - 1), at(r, c + 1)),
                    (1, 0) => (at(r - 1, c), at(r + 1, c)),
                    _ => continue,
                };
                self.heights[at(r, c)] = 0.5 * (self.heights[a] + self.heights[b]);
                let (na, nb) = (self.normals[a], self.normals[b]);
                self.normals[at(r, c)] = normalized([0, 1, 2].map(|i| na[i] + nb[i]));
            }
        }
    }
}

/// `v` at length 1, straight up for a zero vector.
pub(crate) fn normalized(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 1e-6 {
        v.map(|x| x / len)
    } else {
        [0.0, 0.0, 1.0]
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use benilla_formats::CHUNK_SIZE;

    /// A chunk whose vertices take `height(south, east)` in yards from the tile's corner.
    pub(crate) fn chunk(row: u32, col: u32, height: impl Fn(f32, f32) -> f32) -> ChunkMesh {
        let mut positions = Vec::with_capacity(CHUNK_VERTS);
        let unit = CHUNK_SIZE / 8.0;
        for i in 0..CHUNK_VERTS {
            let (r, c) = ((i / 17) as f32, i % 17);
            let (r, c) = if c < 9 {
                (r, c as f32)
            } else {
                (r + 0.5, (c - 9) as f32 + 0.5)
            };
            let south = row as f32 * CHUNK_SIZE + r * unit;
            let east = col as f32 * CHUNK_SIZE + c * unit;
            positions.push([-south, -east, height(south, east)]);
        }
        ChunkMesh {
            positions,
            normals: Vec::new(),
            uvs: Vec::new(),
            indices: Vec::new(),
            holes: 0,
            base_texture: None,
            layer_textures: Vec::new(),
            layer_effect_ids: Vec::new(),
            layer_marks: Vec::new(),
            alpha_map: None,
            shadow: None,
            pred_tex: [0; 64],
            no_effect_doodad: [false; 64],
            index_x: col,
            index_y: row,
            area_id: 0,
            impassable: false,
            liquids: Vec::new(),
            doodad_uids: Vec::new(),
        }
    }

    /// Every chunk of a tile.
    pub(crate) fn tile(height: impl Fn(f32, f32) -> f32 + Copy) -> Vec<ChunkMesh> {
        (0..16)
            .flat_map(|r| (0..16).map(move |c| chunk(r, c, height)))
            .collect()
    }

    #[test]
    fn a_plane_lands_on_every_lattice_point() {
        let plane = |south: f32, east: f32| 100.0 + 0.5 * south - 0.25 * east;
        let lattice = Lattice::from_chunks(&tile(plane));
        for r in 0..N {
            for c in 0..N {
                let want = plane(r as f32 * STEP, c as f32 * STEP);
                let got = lattice.heights[at(r, c)];
                assert!((got - want).abs() < 0.01, "{r},{c}: {got} is not {want}");
            }
        }
    }

    #[test]
    fn a_missing_chunk_is_level_at_the_mean() {
        let mut chunks = tile(|_, _| 40.0);
        chunks.truncate(200);
        let lattice = Lattice::from_chunks(&chunks);
        assert!(lattice.heights.iter().all(|h| (h - 40.0).abs() < 1e-3));
        let none = Lattice::from_chunks(&[]);
        assert!(none.heights.iter().all(|&h| h == 0.0));
    }
}
