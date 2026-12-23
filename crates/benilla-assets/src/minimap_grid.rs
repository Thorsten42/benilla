//! The WMO interior minimap tile grid: how one group's footprint splits into the
//! `<wmo>_<group>_<X>_<Y>.blp` tiles the client streams inside a building (tile producer
//! `0x6a5270`). Each tile is a power-of-two texel square clamped to 32..256 px at 0.5 yd a texel,
//! and both roundings go up: the round-to-int (`0x73fdf5`) runs round-toward-+∞, so the edge
//! is `2^ceil(log2(extent·2))` px and the count `ceil(extent / 128)`.

use serde::{Deserialize, Serialize};

/// World yards per minimap texel (`0xca7ebc`).
pub const YD_PER_TEXEL: f32 = 0.5;

/// The tile edge clamp in texels; a full 256 px tile spans 128 yd.
const MIN_TILE_PX: u32 = 32;
const MAX_TILE_PX: u32 = 256;

/// World yards a full tile spans, the divisor of the tile count.
const TILE_SPAN_YD: f32 = MAX_TILE_PX as f32 * YD_PER_TEXEL;

/// One axis of a group's footprint `extent` (yd) as `(tile_count, tile_world)`: the tiles across
/// it and the yards each one covers.
pub fn group_axis_grid(extent: f32) -> (u32, f32) {
    let texels = (extent / YD_PER_TEXEL).max(1.0);
    let px = next_pow2(texels.ceil() as u32).clamp(MIN_TILE_PX, MAX_TILE_PX);
    let tile_world = px as f32 * YD_PER_TEXEL;
    let count = (extent / TILE_SPAN_YD).ceil().max(1.0) as u32;
    (count, tile_world)
}

/// One interior tile as its group's grid asks for it, in texels.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct GridTile {
    /// The picture's width and height, along the group's X and Y.
    pub size: [u32; 2],
    /// How much of it the group's own box covers, from the lower left corner.
    pub covered: [u32; 2],
}

impl GridTile {
    /// The tile at `cell` of a group whose box spans `extent` yards.
    pub fn at(extent: [f32; 2], cell: [u32; 2]) -> Self {
        let axis = |i: usize| {
            let size = (group_axis_grid(extent[i]).1 / YD_PER_TEXEL) as u32;
            let texels = (extent[i] / YD_PER_TEXEL).max(0.0).ceil() as u32;
            (size, texels.saturating_sub(cell[i] * size).min(size))
        };
        let (x, y) = (axis(0), axis(1));
        Self {
            size: [x.0, y.0],
            covered: [x.1, y.1],
        }
    }
}

/// The alpha an interior tile's draw keeps (`GL_GEQUAL` 224/255).
const OPAQUE: u8 = 224;

/// An RGBA picture padded past the size its `tile` asks for, cut back to it. The art of a padded
/// picture lies in the lower left corner (columns run along +X, the bottom row is the lowest Y) and
/// ends where the group's box does. `None` leaves the picture whole: it has the size asked for, as
/// every stock tile does, or its art reaches past the box, so the art itself was stretched to the
/// larger picture and the draw shrinks it back.
pub fn cut_padding(
    width: u32,
    height: u32,
    rgba: &[u8],
    tile: GridTile,
) -> Option<(u32, u32, Vec<u8>)> {
    let [w, h] = tile.size;
    if (w, h) == (width, height) || w > width || h > height {
        return None;
    }
    // Where the art may reach on a padded axis: the box, and one texel for its filtered edge.
    let reach = |asked: u32, held: u32, covered: u32| {
        if asked < held {
            (covered + 1).min(held)
        } else {
            held
        }
    };
    let across = reach(w, width, tile.covered[0]);
    let up = reach(h, height, tile.covered[1]);
    let mut cut = Vec::with_capacity(4 * w as usize * h as usize);
    for (row, below) in rgba.chunks_exact(4 * width as usize).zip((0..height).rev()) {
        let art = if below < up { across } else { 0 };
        let past = &row[4 * art as usize..];
        if past.iter().skip(3).step_by(4).any(|&alpha| alpha >= OPAQUE) {
            return None;
        }
        if below < h {
            cut.extend_from_slice(&row[..4 * w as usize]);
        }
    }
    Some((w, h, cut))
}

/// Smallest power of two `>= n` (with `next_pow2(0) == 1`).
fn next_pow2(n: u32) -> u32 {
    if n <= 1 {
        1
    } else {
        1u32 << (32 - (n - 1).leading_zeros())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_pow2_rounds_up() {
        assert_eq!(next_pow2(1), 1);
        assert_eq!(next_pow2(41), 64);
        assert_eq!(next_pow2(64), 64);
        assert_eq!(next_pow2(65), 128);
        assert_eq!(next_pow2(372), 512);
    }

    #[test]
    fn grid_counts_and_sizes_match_ironforge_footprints() {
        // Extents (yd) of Ironforge groups 1, 44 (X, Y), 66 and 89 (X, Y); counts from the trs.
        assert_eq!(group_axis_grid(20.6), (1, 32.0));
        assert_eq!(group_axis_grid(51.3), (1, 64.0));
        assert_eq!(group_axis_grid(201.0), (2, 128.0));
        assert_eq!(group_axis_grid(185.6), (2, 128.0));
        assert_eq!(group_axis_grid(128.4).0, 2);
        assert_eq!(group_axis_grid(107.7).0, 1);
    }

    /// A clear picture with opaque art over its lower left `art` texels, each texel telling where
    /// it lies.
    fn picture(width: u32, height: u32, art: [u32; 2]) -> Vec<u8> {
        (0..height)
            .rev()
            .flat_map(|below| (0..width).map(move |x| (x, below)))
            .flat_map(|(x, below)| {
                let alpha = if x < art[0] && below < art[1] { 255 } else { 0 };
                [x as u8, below as u8, 7, alpha]
            })
            .collect()
    }

    #[test]
    fn a_tile_knows_its_size_and_how_much_of_it_the_group_covers() {
        // Frostmane Hollow's rooms 0 and 2, and the second column of a group 168 yd long.
        assert_eq!(
            GridTile::at([54.8, 66.7], [0, 0]),
            GridTile {
                size: [128, 256],
                covered: [110, 134]
            }
        );
        assert_eq!(
            GridTile::at([53.4, 30.6], [0, 0]),
            GridTile {
                size: [128, 64],
                covered: [107, 62]
            }
        );
        assert_eq!(
            GridTile::at([168.0, 44.5], [1, 0]),
            GridTile {
                size: [256, 128],
                covered: [80, 89]
            }
        );
    }

    #[test]
    fn a_padded_tile_is_cut_to_the_size_its_room_asks_for() {
        // Room 2: art of 106 x 61 texels in the corner of a 128 square.
        let tile = GridTile::at([53.4, 30.6], [0, 0]);
        let padded = picture(128, 128, [106, 61]);
        assert_eq!(
            cut_padding(128, 128, &padded, tile),
            Some((128, 64, picture(128, 64, [106, 61])))
        );
        // Room 0 is padded across.
        let tile = GridTile::at([54.8, 66.7], [0, 0]);
        let padded = picture(256, 256, [109, 133]);
        assert_eq!(
            cut_padding(256, 256, &padded, tile),
            Some((128, 256, picture(128, 256, [109, 133])))
        );
    }

    #[test]
    fn a_tile_stretched_to_a_square_stays_whole() {
        // Shadowfang Keep's room 72, 8.8 x 18.9 yd: 18 texels of art drawn 36 wide.
        let tile = GridTile::at([8.8, 18.9], [0, 0]);
        assert_eq!(tile.size, [32, 64]);
        assert_eq!(cut_padding(64, 64, &picture(64, 64, [36, 38]), tile), None);
        // The Scarlet Monastery library's room 11: stretched, and still within the size asked for.
        let tile = GridTile::at([53.6, 16.1], [0, 0]);
        assert_eq!(tile.size, [128, 64]);
        assert_eq!(
            cut_padding(128, 128, &picture(128, 128, [107, 63]), tile),
            None
        );
    }

    #[test]
    fn a_tile_of_the_size_asked_for_or_smaller_stays_whole() {
        let tile = GridTile::at([53.4, 30.6], [0, 0]);
        assert_eq!(
            cut_padding(128, 64, &picture(128, 64, [107, 62]), tile),
            None
        );
        assert_eq!(
            cut_padding(64, 128, &picture(64, 128, [50, 50]), tile),
            None
        );
    }
}
