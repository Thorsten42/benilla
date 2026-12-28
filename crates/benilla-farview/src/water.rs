//! A tile's water as a few large quads: cells merge while the surface falls and the water deepens
//! evenly enough across them, which the open sea does over a whole tile.

use benilla_formats::{ChunkMesh, LiquidKind, MAP_CENTER, TILE_SIZE};

use crate::ring::TileId;

/// Liquid cells along a tile's edge, eight to a chunk.
const CELLS: usize = 128;

/// How far a quad may leave the real surface, yards.
const HEIGHT_ERROR: f32 = 0.25;

/// How far it may leave the real depth coordinate, which runs from 0 at the shore to 1.
const DEPTH_ERROR: f32 = 0.1;

/// One quad of liquid in raw WoW coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterQuad {
    pub kind: LiquidKind,
    /// Counter-clockwise from above: north-west, south-west, south-east, north-east.
    pub corners: [[f32; 3]; 4],
    /// The depth coordinate at each corner ([`benilla_formats::LiquidMesh::depths`]).
    pub depths: [f32; 4],
}

/// How far the open sea runs in under the tiles beside it, yards. Its one quad and a tile's many
/// share an edge but not the corners along it, and through the cracks that leaves the sky shone in
/// a dotted line.
const LAP: f32 = 4.0;

/// The sea on a position of the map grid that has no tile: the whole square at sea level.
pub fn open_sea((col, row): TileId) -> WaterQuad {
    let (north, west) = (
        MAP_CENTER - row as f32 * TILE_SIZE + LAP,
        MAP_CENTER - col as f32 * TILE_SIZE + LAP,
    );
    let side = TILE_SIZE + 2.0 * LAP;
    let (south, east) = (north - side, west - side);
    WaterQuad {
        kind: LiquidKind::Ocean,
        corners: [
            [north, west, 0.0],
            [south, west, 0.0],
            [south, east, 0.0],
            [north, east, 0.0],
        ],
        depths: [1.0; 4],
    }
}

/// One wet cell's corners and their depths, in [`WaterQuad::corners`]' order.
#[derive(Clone, Copy)]
struct Cell {
    corners: [[f32; 3]; 4],
    depths: [f32; 4],
}

/// One liquid's cells over a tile, row-major.
struct Layer {
    kind: LiquidKind,
    cells: Vec<Option<Cell>>,
}

/// The tile's liquid, every wet cell in exactly one quad.
pub fn bake(chunks: &[ChunkMesh]) -> Vec<WaterQuad> {
    let mut layers: Vec<Layer> = Vec::new();
    for chunk in chunks {
        let (r0, c0) = (chunk.index_y as usize * 8, chunk.index_x as usize * 8);
        for liquid in chunk
            .liquids
            .iter()
            .filter(|l| l.grid == [9, 9] && r0 < CELLS && c0 < CELLS)
        {
            // A river mouth lists a stream and a sea on one chunk, so each kind has its own grid.
            let slot = layers.iter().position(|l| l.kind == liquid.kind);
            let slot = slot.unwrap_or_else(|| {
                layers.push(Layer {
                    kind: liquid.kind,
                    cells: vec![None; CELLS * CELLS],
                });
                layers.len() - 1
            });
            for (i, _) in liquid.wet.iter().enumerate().take(64).filter(|(_, &w)| w) {
                let (r, c) = (i / 8, i % 8);
                let at = [(r, c), (r + 1, c), (r + 1, c + 1), (r, c + 1)].map(|(r, c)| r * 9 + c);
                layers[slot].cells[(r0 + r) * CELLS + c0 + c] = Some(Cell {
                    corners: at.map(|v| liquid.positions[v]),
                    depths: at.map(|v| liquid.depths[v]),
                });
            }
        }
    }
    let mut out = Vec::new();
    for layer in &mut layers {
        merge(layer, &mut out);
    }
    out
}

fn merge(layer: &mut Layer, out: &mut Vec<WaterQuad>) {
    for i in 0..CELLS * CELLS {
        if layer.cells[i].is_none() {
            continue;
        }
        let (r, c) = (i / CELLS, i % CELLS);
        // Along the row first or down the column first, whichever covers more.
        let fits = |rows, cols| layer.quad(r, c, rows, cols).is_some();
        let wide = |rows| (1..=CELLS - c).take_while(|&n| fits(rows, n)).count();
        let tall = |cols| (1..=CELLS - r).take_while(|&n| fits(n, cols)).count();
        let (along, down) = (wide(1), tall(1));
        let (a, b) = ((tall(along), along), (down, wide(down)));
        let (rows, cols) = if a.0 * a.1 >= b.0 * b.1 { a } else { b };
        out.extend(layer.quad(r, c, rows, cols));
        for row in r..r + rows {
            layer.cells[row * CELLS + c..row * CELLS + c + cols].fill(None);
        }
    }
}

impl Layer {
    /// The quad over `rows` by `cols` cells from cell (`r`, `c`), if they are all wet and it stays
    /// close to them.
    fn quad(&self, r: usize, c: usize, rows: usize, cols: usize) -> Option<WaterQuad> {
        let cell = |row: usize, col: usize| self.cells[(r + row) * CELLS + c + col].as_ref();
        // Each corner of the quad is the same corner of the cell that holds it.
        let ends = [
            cell(0, 0)?,
            cell(rows - 1, 0)?,
            cell(rows - 1, cols - 1)?,
            cell(0, cols - 1)?,
        ];
        let corner = |k: usize| (ends[k].corners[k], ends[k].depths[k]);
        let [nw, sw, se, ne] = [0, 1, 2, 3].map(|k| (corner(k).0[2], corner(k).1));
        let close = |row: usize, col: usize| {
            cell(row, col).is_some_and(|cell| {
                // The south-east corner; the first row and column have their own outer edges.
                let (down, along) = (
                    (row + 1) as f32 / rows as f32,
                    (col + 1) as f32 / cols as f32,
                );
                let expected = |of: fn((f32, f32)) -> f32, down: f32, along: f32| {
                    let north = of(nw) + (of(ne) - of(nw)) * along;
                    let south = of(sw) + (of(se) - of(sw)) * along;
                    north + (south - north) * down
                };
                let near = |k: usize, down: f32, along: f32| {
                    (cell.corners[k][2] - expected(|v| v.0, down, along)).abs() <= HEIGHT_ERROR
                        && (cell.depths[k] - expected(|v| v.1, down, along)).abs() <= DEPTH_ERROR
                };
                near(2, down, along)
                    && (row > 0 || near(3, 0.0, along))
                    && (col > 0 || near(1, down, 0.0))
            })
        };
        (0..rows)
            .all(|row| (0..cols).all(|col| close(row, col)))
            .then(|| WaterQuad {
                kind: self.kind,
                corners: [0, 1, 2, 3].map(|k| corner(k).0),
                depths: [0, 1, 2, 3].map(|k| corner(k).1),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lattice::tests::chunk;
    use benilla_formats::LiquidMesh;

    /// A chunk's liquid at `height(row, column)`, wet where `wet` says.
    fn liquid(
        c: &ChunkMesh,
        kind: LiquidKind,
        height: impl Fn(usize, usize) -> f32,
        wet: impl Fn(usize, usize) -> bool,
    ) -> LiquidMesh {
        let corner = c.positions[0];
        let unit = benilla_formats::CHUNK_SIZE / 8.0;
        LiquidMesh {
            grid: [9, 9],
            wet: (0..64).map(|i| wet(i / 8, i % 8)).collect(),
            drawn: (0..64).map(|i| wet(i / 8, i % 8)).collect(),
            shared: vec![false; 64],
            positions: (0..81)
                .map(|i| {
                    let (r, k) = (i / 9, i % 9);
                    [
                        corner[0] - r as f32 * unit,
                        corner[1] - k as f32 * unit,
                        height(r, k),
                    ]
                })
                .collect(),
            uvs: Vec::new(),
            depths: vec![1.0; 81],
            indices: Vec::new(),
            sound_nibble: 0,
            material_id: None,
            kind,
        }
    }

    #[test]
    fn a_level_sea_is_one_quad_across_chunks() {
        let mut chunks: Vec<_> = (0..4).map(|i| chunk(i / 2, i % 2, |_, _| -9.0)).collect();
        for c in &mut chunks {
            c.liquids = vec![liquid(c, LiquidKind::Ocean, |_, _| 0.0, |_, _| true)];
        }
        let quads = bake(&chunks);
        assert_eq!(quads.len(), 1);
        let size = 2.0 * benilla_formats::CHUNK_SIZE;
        let want = [[0.0, 0.0], [-size, 0.0], [-size, -size], [0.0, -size]];
        for (got, want) in quads[0].corners.iter().zip(want) {
            assert!((got[0] - want[0]).abs() < 0.01 && (got[1] - want[1]).abs() < 0.01);
        }
    }

    #[test]
    fn only_wet_cells_are_covered_and_each_once() {
        let mut c = chunk(0, 0, |_, _| 0.0);
        let shore = |r: usize, k: usize| r + k < 9 && (r, k) != (2, 2);
        c.liquids = vec![liquid(&c, LiquidKind::Still, |_, _| 3.0, shore)];
        let unit = benilla_formats::CHUNK_SIZE / 8.0;
        let mut seen = [0u32; 64];
        for q in bake(&[c]) {
            let (nw, se) = (q.corners[0], q.corners[2]);
            let cell = |v: f32| (-v / unit).round() as usize;
            for r in cell(nw[0])..cell(se[0]) {
                for k in cell(nw[1])..cell(se[1]) {
                    seen[r * 8 + k] += 1;
                }
            }
        }
        for (i, n) in seen.iter().enumerate() {
            assert_eq!(*n, u32::from(shore(i / 8, i % 8)), "cell {i}");
        }
    }

    #[test]
    fn a_falling_river_keeps_its_slope() {
        let mut c = chunk(0, 0, |_, _| 0.0);
        c.liquids = vec![liquid(
            &c,
            LiquidKind::Still,
            |_, k| 8.0 - k as f32,
            |_, _| true,
        )];
        let quads = bake(&[c]);
        assert_eq!(quads.len(), 1);
        assert_eq!(quads[0].corners.map(|p| p[2]), [8.0, 8.0, 0.0, 0.0]);
    }

    #[test]
    fn a_shore_keeps_its_depths_and_the_deep_is_one_quad() {
        let mut c = chunk(0, 0, |_, _| 0.0);
        let mut sea = liquid(&c, LiquidKind::Ocean, |_, _| 0.0, |_, _| true);
        // Shallow in the west, full depth from the fourth column on.
        for (i, d) in sea.depths.iter_mut().enumerate() {
            *d = (0.1 + 0.3 * (i % 9) as f32).min(1.0);
        }
        c.liquids = vec![sea];
        let quads = bake(&[c]);
        let depth_at = |r: usize, k: usize| {
            let unit = benilla_formats::CHUNK_SIZE / 8.0;
            let (north, west) = (-(r as f32) * unit, -(k as f32) * unit);
            quads.iter().find_map(|q| {
                let (nw, se) = (q.corners[0], q.corners[2]);
                let inside = |v: f32, hi: f32, lo: f32| v <= hi + 0.01 && v >= lo - 0.01;
                (inside(north, nw[0], se[0]) && inside(west, nw[1], se[1])).then(|| {
                    let t = (nw[1] - west) / (nw[1] - se[1]);
                    q.depths[0] + (q.depths[3] - q.depths[0]) * t
                })
            })
        };
        for k in 0..9 {
            let want = (0.1 + 0.3 * k as f32).min(1.0);
            let got = depth_at(4, k).expect("wet");
            assert!(
                (got - want).abs() <= DEPTH_ERROR,
                "column {k}: {got} for {want}"
            );
        }
        assert!(quads.len() <= 3, "{} quads", quads.len());
    }

    #[test]
    fn a_stream_and_a_sea_on_one_chunk_both_stay() {
        let mut c = chunk(0, 0, |_, _| 0.0);
        c.liquids = vec![
            liquid(&c, LiquidKind::Still, |_, _| 1.0, |_, _| true),
            liquid(&c, LiquidKind::Ocean, |_, _| 0.0, |_, _| true),
        ];
        let kinds: Vec<_> = bake(&[c]).iter().map(|q| q.kind).collect();
        assert_eq!(kinds, [LiquidKind::Still, LiquidKind::Ocean]);
    }

    /// Position (32, 33) is the second square south of the map's centre.
    #[test]
    fn the_open_sea_fills_its_square_at_sea_level() {
        let quad = open_sea((32, 33));
        assert_eq!(quad.kind, LiquidKind::Ocean);
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 0.01);
        assert!(near(quad.corners[0], [LAP - TILE_SIZE, LAP, 0.0]));
        assert!(near(
            quad.corners[2],
            [-2.0 * TILE_SIZE - LAP, -TILE_SIZE - LAP, 0.0]
        ));
        assert_eq!(quad.corners[1][0], quad.corners[2][0]);
        assert_eq!(quad.corners[3][1], quad.corners[2][1]);
    }
}
