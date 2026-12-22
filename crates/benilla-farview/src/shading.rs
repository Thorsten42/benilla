//! A tile's shading map: the authored normals and the baked shadow, averaged over each pixel.

use benilla_formats::{ChunkMesh, SHADOW_MAP_SIZE};

use crate::colour::{box_mean, Picture};
use crate::lattice::{at, Lattice, N};

/// Bakes the map at `size` pixels an edge, a power of two up to 256.
///
/// RGB is the mean normal in Bevy axes (east, up, south) as `n · 0.5 + 0.5`. It is the ADT's own
/// (MCNR), which the detailed terrain is lit by, so the two agree where they meet. The mean keeps
/// its length: a dot product with it is the mean of the dot products under the pixel, where a
/// renormalized one would light rough ground as if it were smooth. Alpha is the lit share of the
/// chunk's baked shadow map (MCSH), 255 fully lit.
pub fn bake(lattice: &Lattice, chunks: &[ChunkMesh], size: usize) -> Picture {
    let k = (N - 1) / size;
    assert!(k >= 1 && k * size == N - 1, "no shading size {size}");
    let mut out = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0.0f32; 3];
            for r in y * k..(y + 1) * k {
                for c in x * k..(x + 1) * k {
                    for p in [at(r, c), at(r, c + 1), at(r + 1, c), at(r + 1, c + 1)] {
                        for (s, n) in sum.iter_mut().zip(lattice.normals[p]) {
                            *s += n;
                        }
                    }
                }
            }
            let [north, west, up] = sum.map(|s| s / (4 * k * k) as f32);
            for v in [-west, up, -north] {
                out.push(((v * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8);
            }
            out.push(255);
        }
    }
    let edge = size / 16;
    for chunk in chunks {
        let (row, col) = (chunk.index_y as usize, chunk.index_x as usize);
        let Some(shadow) = chunk.shadow.as_ref().filter(|_| row < 16 && col < 16) else {
            continue;
        };
        for y in 0..edge {
            for x in 0..edge {
                let [dark, ..] = box_mean(shadow, SHADOW_MAP_SIZE as usize, 1, edge, x, y);
                let px = ((row * edge + y) * size + col * edge + x) * 4;
                out[px + 3] = (255.0 - dark).round() as u8;
            }
        }
    }
    Picture::with_mips(size, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lattice::normalized;
    use crate::lattice::tests::tile;

    #[test]
    fn a_tilted_plane_is_its_normal_everywhere() {
        // Falling to the south and to the east: the normal leans north-west... away from up.
        let n = normalized([-0.4, -0.2, 1.0]);
        let mut chunks = tile(|_, _| 0.0);
        for c in &mut chunks {
            c.normals = vec![n; c.positions.len()];
        }
        let lattice = Lattice::from_chunks(&chunks);
        for size in [256, 128, 64] {
            let map = bake(&lattice, &chunks, size);
            for px in map.levels.iter().flat_map(|l| l.as_chunks::<4>().0) {
                for (got, want) in px.iter().zip([-n[1], n[2], -n[0]]) {
                    let got = f32::from(*got) / 255.0 * 2.0 - 1.0;
                    assert!((got - want).abs() < 0.02, "size {size}: {got}, not {want}");
                }
                assert_eq!(px[3], 255, "no shadow map is fully lit");
            }
        }
    }

    #[test]
    fn a_chunk_s_shadow_is_its_lit_share() {
        let mut chunks = tile(|_, _| 0.0);
        // The west half of chunk (0, 1) in shadow.
        chunks[1].shadow = Some(
            (0..64 * 64)
                .map(|i| if i % 64 < 32 { 255 } else { 0 })
                .collect(),
        );
        let lattice = Lattice::from_chunks(&chunks);
        let map = bake(&lattice, &chunks, 256);
        let lit = |x: usize| map.levels[0][(3 * 256 + x) * 4 + 3];
        assert_eq!((lit(15), lit(16), lit(23)), (255, 0, 0));
        assert_eq!((lit(24), lit(32)), (255, 255));
        // Half dark once a chunk is one pixel.
        assert_eq!(map.levels[4][4 + 3], 128);
    }
}
