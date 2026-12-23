//! A tile's colour picture: its ground textures alone, blended as the terrain shader blends them,
//! at a size that suits its distance, with their sheen mask in the alpha. Ground that shines by
//! itself, a lava stream's, is a picture of its own. Everything is in gamma space, as that shader's
//! mixes are.

use benilla_formats::{BlpMipChain, ChunkMesh, ALPHA_MAP_SIZE, TERRAIN_LAYER_TILES};

use crate::landmark::Texel;

/// The colour picture's edges, by distance (`crate::ring::picture_size`).
pub const PICTURE_SIZES: [usize; 3] = [512, 256, 128];

/// The colour of a ground texture that is not in the archives, the terrain loader's own.
pub const MISSING: [u8; 3] = [107, 133, 82];

/// The mark of a layer no light falls on (`ChunkMesh::layer_marks`).
const UNLIT: u8 = 0x80;

/// A square RGBA8 picture with its mips, level 0 first, each half the last.
#[derive(Debug, Clone)]
pub struct Picture {
    pub size: usize,
    pub levels: Vec<Vec<u8>>,
}

impl Picture {
    /// Level 0 and every box-filtered level below it, down to one pixel.
    pub fn with_mips(size: usize, level0: Vec<u8>) -> Self {
        assert_eq!(level0.len(), size * size * 4);
        let mut levels = vec![level0];
        let mut edge = size;
        while edge > 1 {
            let above = &levels[levels.len() - 1];
            let half = edge / 2;
            let mut next = Vec::with_capacity(half * half * 4);
            for y in 0..half {
                for x in 0..half {
                    for ch in 0..4 {
                        let t = |dx: usize, dy: usize| {
                            u32::from(above[((2 * y + dy) * edge + 2 * x + dx) * 4 + ch])
                        };
                        next.push(((t(0, 0) + t(1, 0) + t(0, 1) + t(1, 1) + 2) / 4) as u8);
                    }
                }
            }
            levels.push(next);
            edge = half;
        }
        Self { size, levels }
    }

    /// The bytes of all levels.
    pub fn bytes(&self) -> usize {
        self.levels.iter().map(Vec::len).sum()
    }
}

/// The edge of the level a texture's [`Texel`] is measured on: small enough to read at once, large
/// enough that its alpha still tells a leaf from the gap beside it.
const TEXEL_EDGE: u32 = 64;

/// What a far landmark needs of one of its textures (`crate::landmark::far_copy`).
pub fn texel(chain: BlpMipChain) -> Texel {
    let mut chain = chain;
    let level = (0..chain.mips.len())
        .find(|&i| {
            let (w, h) = chain.mip_size(i as u32);
            w.max(h) <= TEXEL_EDGE
        })
        .unwrap_or(chain.mips.len() - 1);
    let (w, h) = chain.mip_size(level as u32);
    let one = BlpMipChain {
        width: w,
        height: h,
        texels: chain.texels,
        mips: vec![chain.mips.swap_remove(level)],
    }
    .into_rgba8();
    let mut all = [0.0f64; 3];
    let mut cut = [0.0f64; 3];
    let (mut count, mut cut_weight) = (0.0f64, 0.0f64);
    for px in one.mips[0].as_chunks::<4>().0.iter().take((w * h) as usize) {
        let gone = f64::from(255 - px[3]);
        for ch in 0..3 {
            all[ch] += f64::from(px[ch]);
            cut[ch] += f64::from(px[ch]) * gone;
        }
        count += 1.0;
        cut_weight += gone;
    }
    Texel {
        mean: all.map(|sum| (sum / count.max(1.0) / 255.0) as f32),
        cut: cut.map(|sum| (sum / cut_weight.max(1.0)).round() as u8),
    }
}

/// A ground texture reduced to 4 × 4, 2 × 2 and one pixel: one repeat of it at the three picture
/// sizes, whose chunks are 32, 16 and 8 pixels for its eight repeats.
#[derive(Debug, Clone)]
pub struct LayerPalette {
    /// Row-major colour and sheen mask, edges 4, 2 and 1.
    levels: [Vec<[f32; 4]>; 3],
}

impl LayerPalette {
    /// One matte colour.
    pub fn solid([r, g, b]: [u8; 3]) -> Self {
        let c = [r, g, b, 0].map(f32::from);
        Self {
            levels: [vec![c; 16], vec![c; 4], vec![c]],
        }
    }

    /// The authored 4 × 4 mip, as the detailed terrain samples it from afar; a chain without one is
    /// averaged down from its last level. The two smaller levels are averages of it, as an
    /// authored 2 × 2 or 1 × 1 level is sometimes junk. A `matte` texture's alpha is no sheen.
    pub fn from_chain(chain: BlpMipChain, matte: bool) -> Self {
        let mut chain = chain;
        let level = (0..chain.mips.len())
            .find(|&i| chain.mip_size(i as u32).0 <= 4)
            .unwrap_or(chain.mips.len() - 1);
        let (w, h) = chain.mip_size(level as u32);
        // The one level alone is decoded: a chain of blocks is mostly levels nothing here reads.
        let one = BlpMipChain {
            width: w,
            height: h,
            texels: chain.texels,
            mips: vec![chain.mips.swap_remove(level)],
        }
        .into_rgba8();
        let px = &one.mips[0];
        let (w, h) = (w as usize, h as usize);
        let mut four = Vec::with_capacity(16);
        for y in 0..4 {
            for x in 0..4 {
                // The source texels under this one; a level smaller than 4 repeats them.
                let (y0, y1) = span(y, h);
                let (x0, x1) = span(x, w);
                let mut sum = [0.0f32; 4];
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        for (ch, s) in sum.iter_mut().enumerate() {
                            *s += f32::from(px.get((sy * w + sx) * 4 + ch).copied().unwrap_or(0));
                        }
                    }
                }
                if matte {
                    sum[3] = 0.0;
                }
                let n = ((y1 - y0) * (x1 - x0)) as f32;
                four.push(sum.map(|s| s / n));
            }
        }
        let two = halve(&four, 4);
        let one = halve(&two, 2);
        Self {
            levels: [four, two, one],
        }
    }

    /// The colour at a pixel of a chunk whose picture shows a repeat in `edge` pixels.
    fn at(&self, edge: usize, x: usize, y: usize) -> [f32; 4] {
        let level = match edge {
            4 => 0,
            2 => 1,
            _ => 2,
        };
        self.levels[level][(y % edge) * edge + x % edge]
    }
}

/// The source texels `[from, to)` under texel `i` of 4 across an edge of `n`.
fn span(i: usize, n: usize) -> (usize, usize) {
    let from = (i * n / 4).min(n - 1);
    (from, ((i + 1) * n / 4).max(from + 1).min(n))
}

fn halve(px: &[[f32; 4]], edge: usize) -> Vec<[f32; 4]> {
    let half = edge / 2;
    (0..half * half)
        .map(|i| {
            let (y, x) = (2 * (i / half), 2 * (i % half));
            let t = [(0, 0), (0, 1), (1, 0), (1, 1)].map(|(dy, dx)| px[(y + dy) * edge + x + dx]);
            [0, 1, 2, 3].map(|ch| t.iter().map(|c| c[ch]).sum::<f32>() / 4.0)
        })
        .collect()
}

/// A tile's ground, `size` pixels an edge, north up and west left. Per pixel it is the terrain
/// shader's chain: layer 0, then a mix with each further layer by its alpha. The first picture is
/// the lit layers' share of it, the second the unlit ones', which only a tile that has any gets.
pub fn bake(
    chunks: &[ChunkMesh],
    size: usize,
    palette: &mut dyn FnMut(&str) -> LayerPalette,
) -> (Picture, Option<Picture>) {
    assert!(PICTURE_SIZES.contains(&size), "no picture size {size}");
    let edge = size / 16;
    let repeat = edge / TERRAIN_LAYER_TILES as usize;
    let mut out: Vec<u8> = [MISSING[0], MISSING[1], MISSING[2], 0].repeat(size * size);
    let mut glow: Option<Vec<u8>> = None;
    for chunk in chunks {
        let (row, col) = (chunk.index_y as usize, chunk.index_x as usize);
        if row >= 16 || col >= 16 {
            continue;
        }
        // Each layer with its share of the lit picture, all or nothing.
        let share = |i: usize| match chunk.layer_marks.get(i) {
            Some(marks) if marks & UNLIT != 0 => 0.0,
            _ => 1.0,
        };
        let mut layers: Vec<(LayerPalette, f32)> = chunk
            .layer_textures
            .iter()
            .take(4)
            .enumerate()
            .map(|(i, name)| (palette(name), share(i)))
            .collect();
        if layers.is_empty() {
            layers.push((LayerPalette::solid(MISSING), 1.0));
        }
        let mut glow = layers
            .iter()
            .any(|(_, lit)| *lit == 0.0)
            .then(|| glow.get_or_insert_with(|| vec![0; size * size * 4]));
        for y in 0..edge {
            for x in 0..edge {
                let alpha = chunk.alpha_map.as_ref().map_or([0.0; 3], |alpha| {
                    box_mean(alpha, ALPHA_MAP_SIZE as usize, 4, edge, x, y)
                });
                // Layer 0 lies over nothing.
                let weights = [255.0, alpha[0], alpha[1], alpha[2]];
                let mix = |part: fn(f32) -> f32| {
                    let mut c = [0.0f32; 4];
                    for ((layer, lit), weight) in layers.iter().zip(weights) {
                        for (c, over) in c.iter_mut().zip(layer.at(repeat, x, y)) {
                            *c += (over * part(*lit) - *c) * (weight / 255.0);
                        }
                    }
                    c
                };
                let at = ((row * edge + y) * size + col * edge + x) * 4;
                put(&mut out[at..at + 4], mix(|lit| lit));
                if let Some(glow) = &mut glow {
                    // No light, no sheen.
                    put(&mut glow[at..at + 3], mix(|lit| 1.0 - lit));
                }
            }
        }
    }
    (
        Picture::with_mips(size, out),
        glow.map(|glow| Picture::with_mips(size, glow)),
    )
}

fn put(px: &mut [u8], colour: [f32; 4]) {
    for (px, c) in px.iter_mut().zip(colour) {
        *px = c.round().clamp(0.0, 255.0) as u8;
    }
}

/// The mean of the first three channels of a square `src` map under pixel `(x, y)` of `edge`.
pub(crate) fn box_mean(
    src: &[u8],
    src_edge: usize,
    channels: usize,
    edge: usize,
    x: usize,
    y: usize,
) -> [f32; 3] {
    let k = src_edge / edge;
    let mut sum = [0u32; 3];
    for sy in y * k..(y + 1) * k {
        for sx in x * k..(x + 1) * k {
            for (ch, s) in sum.iter_mut().enumerate().take(channels) {
                *s += u32::from(
                    src.get((sy * src_edge + sx) * channels + ch)
                        .copied()
                        .unwrap_or(0),
                );
            }
        }
    }
    sum.map(|s| s as f32 / (k * k) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lattice::tests::chunk;
    use benilla_formats::BlpTexels;

    const LAYERS: [[u8; 3]; 4] = [[200, 40, 10], [20, 180, 60], [90, 90, 240], [250, 250, 30]];

    fn four_layers(alpha: [u8; 3]) -> ChunkMesh {
        let mut c = chunk(2, 5, |_, _| 0.0);
        c.layer_textures = (0..4).map(|i| i.to_string()).collect();
        c.alpha_map = Some([alpha[0], alpha[1], alpha[2], 255].repeat(64 * 64));
        c
    }

    fn solid(name: &str) -> LayerPalette {
        LayerPalette::solid(LAYERS[name.parse::<usize>().unwrap()])
    }

    /// `terrain.wgsl`: `color = s0; mix(color, s1, a.r); mix(color, s2, a.g); mix(color, s3, a.b)`.
    #[test]
    fn a_chunk_is_the_terrain_shader_s_mix_chain() {
        let alpha = [128u8, 64, 200];
        let mut want = LAYERS[0].map(f32::from);
        for (i, a) in alpha.iter().enumerate() {
            let a = f32::from(*a) / 255.0;
            for (w, l) in want.iter_mut().zip(LAYERS[i + 1]) {
                *w = *w * (1.0 - a) + f32::from(l) * a;
            }
        }
        for size in PICTURE_SIZES {
            let (pic, glow) = bake(&[four_layers(alpha)], size, &mut |n| solid(n));
            let edge = size / 16;
            let at = ((2 * edge + 1) * size + 5 * edge + 3) * 4;
            for (ch, w) in want.iter().enumerate() {
                let got = f32::from(pic.levels[0][at + ch]);
                assert!((got - w).abs() <= 1.0, "size {size}: {got} is not {w}");
            }
            assert_eq!(pic.levels[0][at + 3], 0, "matte");
            assert!(glow.is_none(), "no layer of it shines by itself");
        }
    }

    /// `terrain.wgsl`'s `color` and `bright`: an unlit layer leaves a dark gap in the lit picture and
    /// lies alone in the other one, and both together are the whole blend. A neighbour's lit layers
    /// have no part in the glow.
    #[test]
    fn an_unlit_layer_is_a_picture_of_its_own() {
        let alpha = [128u8, 64, 200];
        let mut lava = four_layers(alpha);
        lava.layer_marks = vec![0, 0xd2, 0x40, 0x80];
        let mut rock = four_layers(alpha);
        (rock.index_y, rock.index_x) = (3, 5);
        let (whole, _) = bake(&[four_layers(alpha)], 256, &mut |n| solid(n));
        let (lit, glow) = bake(&[lava, rock.clone()], 256, &mut |n| solid(n));
        let glow = glow.expect("a layer of it shines by itself");
        let at = |row: usize| ((row * 16 + 1) * 256 + 5 * 16 + 3) * 4;
        // Layer 1 under what of it layers 2 and 3 leave, and layer 3 over it.
        let [a1, a2, a3] = alpha.map(|a| f32::from(a) / 255.0);
        for ch in 0..3 {
            let [_, one, _, three] = LAYERS.map(|l| f32::from(l[ch]));
            let want = one * a1 * (1.0 - a2) * (1.0 - a3) + three * a3;
            let got = f32::from(glow.levels[0][at(2) + ch]);
            assert!((got - want).abs() <= 1.0, "{got} is not {want}");
            let both = got + f32::from(lit.levels[0][at(2) + ch]);
            assert!((both - f32::from(whole.levels[0][at(2) + ch])).abs() <= 1.0);
        }
        assert_eq!(glow.levels[0][at(3)..at(3) + 4], [0; 4]);
        let (alone, _) = bake(&[rock], 256, &mut |n| solid(n));
        assert_eq!(
            lit.levels[0][at(3)..at(3) + 4],
            alone.levels[0][at(3)..at(3) + 4]
        );
    }

    #[test]
    fn a_chunk_with_no_layer_and_a_missing_chunk_take_the_loader_s_colour() {
        let (pic, _) = bake(&[chunk(0, 0, |_, _| 0.0)], 128, &mut |n| solid(n));
        assert!(pic.levels[0]
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[..3] == MISSING));
    }

    #[test]
    fn a_picture_s_mips_run_down_to_one_pixel() {
        let pic = Picture::with_mips(8, [[0, 0, 0, 255], [200, 100, 50, 255]].concat().repeat(32));
        assert_eq!(pic.levels.len(), 4);
        assert_eq!(pic.levels[3], vec![100, 50, 25, 255]);
    }

    /// The pattern of one repeat survives at 512 and averages out at 128.
    #[test]
    fn a_palette_takes_the_4_x_4_mip() {
        let level = |edge: u32| {
            (0..edge * edge)
                .flat_map(|i| {
                    let v = if i % edge < edge / 2 { 40 } else { 80 };
                    [v, v, v, 200]
                })
                .collect::<Vec<u8>>()
        };
        for (width, mips) in [(16u32, vec![16, 8, 4, 2]), (8, vec![8])] {
            let chain = BlpMipChain {
                width,
                height: width,
                texels: BlpTexels::Rgba8Unorm,
                mips: mips.into_iter().map(level).collect(),
            };
            let p = LayerPalette::from_chain(chain.clone(), true);
            assert_eq!(p.at(4, 1, 0), [40.0, 40.0, 40.0, 0.0]);
            assert_eq!(p.at(4, 6, 3), [80.0, 80.0, 80.0, 0.0]);
            assert_eq!(p.at(2, 0, 0), [40.0, 40.0, 40.0, 0.0]);
            assert_eq!(p.at(1, 9, 9), [60.0, 60.0, 60.0, 0.0]);
            let shiny = LayerPalette::from_chain(chain, false);
            assert_eq!(shiny.at(1, 0, 0), [60.0, 60.0, 60.0, 200.0]);
        }
    }

    /// `specmask = mix(specmask, s1.a, a.r)`, as the colours.
    #[test]
    fn the_sheen_mask_is_mixed_as_the_colours_are() {
        let mut c = four_layers([64, 0, 0]);
        c.layer_textures.truncate(2);
        let (pic, _) = bake(&[c], 256, &mut |n| LayerPalette {
            levels: [16, 4, 1]
                .map(|len| vec![[9.0, 9.0, 9.0, if n == "1" { 200.0 } else { 0.0 }]; len]),
        });
        let at = (2 * 16 * 256 + 5 * 16) * 4;
        assert_eq!(pic.levels[0][at..at + 4], [9, 9, 9, 50]);
    }
}
