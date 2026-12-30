//! hd: a tile whose ground textures are larger than the game's own 256² keeps them at the size
//! they were drawn at, up to [`largest`]. The reference uploads a texture at its file's size; the
//! game's own files are all 256² or smaller, so a tile of those never comes here.
//!
//! One array has one size and one format, and a decoded 1024² layer takes 5.6 MB, so the array is
//! always `Bc3`: a layer that already is goes in untouched, any other (a road at 256², a `Bc2` or
//! palettized file) is decoded, brought up to size and encoded.

use std::sync::LazyLock;

use benilla_formats::{BlpMipChain, BlpTexels};

use super::{
    block_color_format, extend_nearest, solid_block, PackedLayers, RawLayer, LAYER_TEX_SIZE,
};

/// The largest edge a ground texture is drawn at: 1024, or `$WOW_GROUND_TEX`; 256 draws every one
/// at the game's own size.
fn largest() -> u32 {
    static LARGEST: LazyLock<u32> = LazyLock::new(|| {
        std::env::var("WOW_GROUND_TEX")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .map_or(1024, |v| v.clamp(LAYER_TEX_SIZE, 2048).next_power_of_two())
    });
    *LARGEST
}

/// The tile's layers as one `Bc3` array at the size of its largest texture, or `None` when none is
/// larger than the game's own.
pub(super) fn pack(fallback: [u8; 4], layers: &[RawLayer]) -> Option<PackedLayers> {
    pack_up_to(largest(), fallback, layers)
}

fn pack_up_to(largest: u32, fallback: [u8; 4], layers: &[RawLayer]) -> Option<PackedLayers> {
    let size = layers
        .iter()
        .filter(|l| l.chain.width == l.chain.height && l.chain.width.is_power_of_two())
        .map(|l| l.chain.width.min(largest))
        .max()
        .filter(|&size| size > LAYER_TEX_SIZE)?;
    let mip_count = size.ilog2() + 1;
    let level_bytes = |level: u32| {
        let w = (size >> level).max(1);
        BlpTexels::Bc3.level_bytes(w, w)
    };
    let per_layer: usize = (0..mip_count).map(level_bytes).sum();
    let mut data = Vec::with_capacity((layers.len() + 1) * per_layer);
    let block = solid_block(BlpTexels::Bc3, fallback);
    for _ in 0..per_layer / block.len() {
        data.extend_from_slice(&block);
    }
    for layer in layers {
        match native_levels(layer, size, mip_count) {
            Some(levels) => levels.iter().for_each(|l| data.extend_from_slice(l)),
            None => encode_layer(&mut data, layer, size, mip_count),
        }
    }
    debug_assert_eq!(data.len(), (layers.len() + 1) * per_layer);
    Some(PackedLayers {
        data,
        format: block_color_format(BlpTexels::Bc3),
        mip_count,
        size,
    })
}

/// The levels of a layer that goes in as it is: `Bc3`, at least `size`², every level of the size
/// its form implies, and with a sheen mask of its own.
fn native_levels(layer: &RawLayer, size: u32, mip_count: u32) -> Option<&[Vec<u8>]> {
    let chain = &layer.chain;
    if layer.matte || chain.texels != BlpTexels::Bc3 || chain.width != chain.height {
        return None;
    }
    let first = (chain.width / size).checked_ilog2()? as usize;
    let levels = chain.mips.get(first..first + mip_count as usize)?;
    levels
        .iter()
        .enumerate()
        .all(|(i, bytes)| {
            let w = (size >> i).max(1);
            bytes.len() == BlpTexels::Bc3.level_bytes(w, w)
        })
        .then_some(levels)
}

/// Decode a layer, bring its levels to the array's and append them as `Bc3`.
fn encode_layer(out: &mut Vec<u8>, layer: &RawLayer, size: u32, mip_count: u32) {
    let chain = decoded(&layer.chain);
    for level in 0..mip_count {
        let w = (size >> level).max(1);
        let mut texels = if chain.width < w {
            enlarge(&chain.mips[0], chain.width, chain.height, w)
        } else {
            let src = ((chain.width / w).ilog2() as usize).min(chain.mips.len() - 1);
            let (sw, sh) = chain.mip_size(src as u32);
            let mut level = Vec::with_capacity((w * w * 4) as usize);
            extend_nearest(&mut level, &chain.mips[src], sw, sh, w, w);
            level
        };
        if layer.matte {
            texels.iter_mut().skip(3).step_by(4).for_each(|a| *a = 0);
        }
        encode(out, &texels, w);
    }
}

fn decoded(chain: &BlpMipChain) -> BlpMipChain {
    BlpMipChain {
        width: chain.width,
        height: chain.height,
        texels: chain.texels,
        mips: chain.mips.clone(),
    }
    .into_rgba8()
}

/// `src` brought up to `w`² between its texels, as a sampler reads a repeating texture: a plain
/// repeat of texels would show as squares beside its neighbours.
fn enlarge(src: &[u8], sw: u32, sh: u32, w: u32) -> Vec<u8> {
    /// The two source texels one enlarged texel lies between, and how far along in 256ths.
    fn between(i: u32, from: u32, to: u32) -> (usize, usize, u32) {
        let at = ((2 * i + 1) * from * 128) / to + from * 256 - 128;
        let first = at / 256;
        (
            (first % from) as usize,
            ((first + 1) % from) as usize,
            at % 256,
        )
    }
    let across: Vec<_> = (0..w).map(|x| between(x, sw, w)).collect();
    let row_bytes = sw as usize * 4;
    let mut out = Vec::with_capacity((w * w * 4) as usize);
    for y in 0..w {
        let (y0, y1, fy) = between(y, sh, w);
        let (top, bottom) = (&src[y0 * row_bytes..], &src[y1 * row_bytes..]);
        for &(x0, x1, fx) in &across {
            for c in 0..4 {
                let row = |r: &[u8]| {
                    u32::from(r[x0 * 4 + c]) * (256 - fx) + u32::from(r[x1 * 4 + c]) * fx
                };
                out.push(((row(top) * (256 - fy) + row(bottom) * fy + (1 << 15)) >> 16) as u8);
            }
        }
    }
    out
}

/// Append a `w`² RGBA level as `Bc3` blocks; a level under 4×4 fills its block by repeating.
fn encode(out: &mut Vec<u8>, rgba: &[u8], w: u32) {
    let at = |x: u32, y: u32| {
        let i = (((y % w) * w + x % w) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    };
    for by in (0..w).step_by(4) {
        for bx in (0..w).step_by(4) {
            let block: [[u8; 4]; 16] =
                std::array::from_fn(|i| at(bx + i as u32 % 4, by + i as u32 / 4));
            out.extend_from_slice(&encode_alpha(&block));
            out.extend_from_slice(&encode_colour(&block));
        }
    }
}

/// The alpha half: the block's extremes and the six steps between them.
fn encode_alpha(block: &[[u8; 4]; 16]) -> [u8; 8] {
    let (lo, hi) = block
        .iter()
        .fold((255u8, 0u8), |(lo, hi), p| (lo.min(p[3]), hi.max(p[3])));
    let mut bits = 0u64;
    if hi > lo {
        let span = u32::from(hi - lo);
        for (i, p) in block.iter().enumerate() {
            let step = (u32::from(hi - p[3]) * 7 + span / 2) / span;
            // Index 0 is `hi`, 1 is `lo`, 2 to 7 the steps down from `hi`.
            let index = match step {
                0 => 0,
                7 => 1,
                s => u64::from(s) + 1,
            };
            bits |= index << (3 * i);
        }
    }
    let b = bits.to_le_bytes();
    [hi, lo, b[0], b[1], b[2], b[3], b[4], b[5]]
}

/// The colour half: the two texels furthest apart along the block's main direction, and for each
/// texel the nearest of the four colours between them. A block that was decoded from a DXT block
/// has only four such colours, and gets its own back.
fn encode_colour(block: &[[u8; 4]; 16]) -> [u8; 8] {
    let rgb = block.map(|p| [f32::from(p[0]), f32::from(p[1]), f32::from(p[2])]);
    let mean: [f32; 3] = std::array::from_fn(|c| rgb.iter().map(|p| p[c]).sum::<f32>() / 16.0);
    let mut cov = [[0f32; 3]; 3];
    for p in &rgb {
        for (i, row) in cov.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v += (p[i] - mean[i]) * (p[j] - mean[j]);
            }
        }
    }
    let dot = |a: &[f32; 3], b: &[f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // The row of the channel that varies most is never at right angles to the main direction.
    let widest = (0..3).fold(0, |m, c| if cov[c][c] > cov[m][m] { c } else { m });
    let mut axis = cov[widest];
    for _ in 0..4 {
        let next = [
            dot(&cov[0], &axis),
            dot(&cov[1], &axis),
            dot(&cov[2], &axis),
        ];
        let longest = next.iter().fold(0f32, |m, v| m.max(v.abs()));
        if longest <= f32::EPSILON {
            break;
        }
        axis = next.map(|v| v / longest);
    }
    let (mut lo, mut hi) = (0, 0);
    for (i, p) in rgb.iter().enumerate() {
        if dot(p, &axis) < dot(&rgb[lo], &axis) {
            lo = i;
        }
        if dot(p, &axis) > dot(&rgb[hi], &axis) {
            hi = i;
        }
    }
    let (a, b) = (to_565(block[hi]), to_565(block[lo]));
    let (c0, c1) = (a.max(b), a.min(b));
    let (e0, e1) = (from_565(c0), from_565(c1));
    let palette: [[i32; 3]; 4] = [
        e0,
        e1,
        std::array::from_fn(|c| (2 * e0[c] + e1[c]) / 3),
        std::array::from_fn(|c| (e0[c] + 2 * e1[c]) / 3),
    ];
    let mut bits = 0u32;
    if c0 != c1 {
        for (i, p) in block.iter().enumerate() {
            let off = |q: &[i32; 3]| (0..3).map(|c| (i32::from(p[c]) - q[c]).pow(2)).sum::<i32>();
            let nearest = (1..4).fold(0, |m, k| {
                if off(&palette[k]) < off(&palette[m]) {
                    k
                } else {
                    m
                }
            });
            bits |= (nearest as u32) << (2 * i);
        }
    }
    let ([c0l, c0h], [c1l, c1h], b) = (c0.to_le_bytes(), c1.to_le_bytes(), bits.to_le_bytes());
    [c0l, c0h, c1l, c1h, b[0], b[1], b[2], b[3]]
}

fn to_565(p: [u8; 4]) -> u16 {
    let q = |v: u8, top: u16| (u16::from(v) * top + 127) / 255;
    (q(p[0], 31) << 11) | (q(p[1], 63) << 5) | q(p[2], 31)
}

fn from_565(c: u16) -> [i32; 3] {
    let (r, g, b) = (
        i32::from(c >> 11),
        i32::from((c >> 5) & 63),
        i32::from(c & 31),
    );
    [
        (r << 3) | (r >> 2),
        (g << 2) | (g >> 4),
        (b << 3) | (b >> 2),
    ]
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::*;

    const FALLBACK: [u8; 4] = [107, 133, 82, 0];

    /// A pattern that repeats without a seam, as the game's ground does, with a sheen of its own;
    /// all its levels.
    fn painted(size: u32) -> BlpMipChain {
        let mips = (0..=size.ilog2())
            .map(|i| {
                let w = (size >> i).max(1);
                (0..w * w)
                    .flat_map(|t| {
                        let (x, y) = (t % w, t / w);
                        let v = |k: f32| {
                            let at =
                                (x as f32 / w as f32 * k).sin() + (y as f32 / w as f32 * k).cos();
                            (128.0 + at * 50.0) as u8
                        };
                        [v(TAU), v(2.0 * TAU), v(TAU), v(3.0 * TAU)]
                    })
                    .collect()
            })
            .collect();
        BlpMipChain {
            width: size,
            height: size,
            texels: BlpTexels::Rgba8Unorm,
            mips,
        }
    }

    fn as_bc3(chain: &BlpMipChain) -> BlpMipChain {
        let mips = (0u32..)
            .zip(&chain.mips)
            .map(|(i, m)| {
                let mut out = Vec::new();
                encode(&mut out, m, (chain.width >> i).max(1));
                out
            })
            .collect();
        BlpMipChain {
            width: chain.width,
            height: chain.height,
            texels: BlpTexels::Bc3,
            mips,
        }
    }

    fn layer(chain: BlpMipChain, matte: bool) -> RawLayer {
        RawLayer { chain, matte }
    }

    /// Layer `n` of a packed array, decoded.
    fn unpacked(packed: &PackedLayers, n: usize) -> BlpMipChain {
        let bytes = |i: u32| {
            let w = (packed.size >> i).max(1);
            BlpTexels::Bc3.level_bytes(w, w)
        };
        let per_layer: usize = (0..packed.mip_count).map(bytes).sum();
        let mut at = n * per_layer;
        let mips = (0..packed.mip_count)
            .map(|i| {
                let level = packed.data[at..at + bytes(i)].to_vec();
                at += bytes(i);
                level
            })
            .collect();
        BlpMipChain {
            width: packed.size,
            height: packed.size,
            texels: BlpTexels::Bc3,
            mips,
        }
        .into_rgba8()
    }

    fn worst(a: &[u8], b: &[u8]) -> u8 {
        assert_eq!(a.len(), b.len());
        a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap()
    }

    #[test]
    fn a_tile_of_the_game_s_own_sizes_is_left_to_the_stock_path() {
        let tile = [layer(painted(256), false), layer(painted(128), true)];
        assert!(pack_up_to(1024, FALLBACK, &tile).is_none());
        // Held to the game's size, a larger one is too.
        assert!(pack_up_to(256, FALLBACK, &[layer(painted(512), false)]).is_none());
        assert!(pack_up_to(1024, FALLBACK, &[]).is_none());
    }

    #[test]
    fn a_bc3_layer_of_the_array_s_size_goes_in_untouched() {
        let chain = as_bc3(&painted(512));
        let tile = [layer(as_bc3(&painted(512)), false)];
        let packed = pack_up_to(1024, FALLBACK, &tile).unwrap();
        assert_eq!((packed.size, packed.mip_count), (512, 10));
        let all: Vec<u8> = chain.mips.concat();
        assert_eq!(packed.data.len(), 2 * all.len());
        assert_eq!(packed.data[all.len()..], all);
        // A larger file gives the levels from the array's size down.
        let packed = pack_up_to(512, FALLBACK, &[layer(as_bc3(&painted(1024)), false)]).unwrap();
        assert_eq!(packed.size, 512);
        assert_eq!(
            packed.data[all.len()..],
            as_bc3(&painted(1024)).mips[1..].concat()
        );
    }

    #[test]
    fn a_smaller_layer_beside_a_large_one_keeps_its_look_and_its_sheen() {
        let small = painted(256);
        let tile = [
            layer(as_bc3(&painted(1024)), false),
            layer(painted(256), false),
            layer(painted(256), true),
        ];
        let packed = pack_up_to(1024, FALLBACK, &tile).unwrap();
        assert_eq!((packed.size, packed.mip_count), (1024, 11));
        let got = unpacked(&packed, 2);
        // Its own levels come after the two it was brought up by.
        assert!(worst(&got.mips[2], &small.mips[0]) <= 8);
        let top = enlarge(&small.mips[0], 256, 256, 1024);
        assert!(worst(&got.mips[0], &top) <= 8);
        assert!(unpacked(&packed, 3).mips.iter().all(|m| m
            .iter()
            .skip(3)
            .step_by(4)
            .all(|&a| a == 0)));
        assert!(unpacked(&packed, 0).mips[0]
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[3] == 0 && p[1].abs_diff(133) <= 8));
    }

    /// Every level of a chain that stops early is filled from the last it has.
    #[test]
    fn a_short_chain_still_fills_the_array() {
        let mut short = as_bc3(&painted(512));
        short.mips.truncate(3);
        let packed = pack_up_to(1024, FALLBACK, &[layer(short, false)]).unwrap();
        assert_eq!(unpacked(&packed, 1).mips.len(), 10);
    }

    #[test]
    fn enlarging_keeps_a_flat_colour_and_wraps_at_the_edge() {
        assert!(enlarge(&[77; 4 * 4 * 4], 4, 4, 16).iter().all(|&v| v == 77));
        // One bright column: the texels at both edges lie between it and the last one.
        let src: Vec<u8> = (0..16)
            .flat_map(|t| [if t % 4 == 0 { 200 } else { 0 }; 4])
            .collect();
        let out = enlarge(&src, 4, 4, 16);
        let row: Vec<u8> = out[..16 * 4].iter().step_by(4).copied().collect();
        assert_eq!(row[..4], [125, 175, 175, 125]);
        assert_eq!(row[12..], [0, 0, 25, 75]);
    }

    #[test]
    fn a_decoded_block_encodes_back_to_itself() {
        let mut first = Vec::new();
        encode(&mut first, &painted(64).mips[0], 64);
        let once = BlpMipChain {
            width: 64,
            height: 64,
            texels: BlpTexels::Bc3,
            mips: vec![first],
        }
        .into_rgba8();
        let mut second = Vec::new();
        encode(&mut second, &once.mips[0], 64);
        let twice = BlpMipChain {
            width: 64,
            height: 64,
            texels: BlpTexels::Bc3,
            mips: vec![second],
        }
        .into_rgba8();
        assert!(worst(&once.mips[0], &twice.mips[0]) <= 9);
    }
}
