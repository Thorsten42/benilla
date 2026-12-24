//! Which far tiles a view holds, how finely each is drawn, and the fog that covers them.

use benilla_formats::{MAP_CENTER, TILE_SIZE};

use crate::rtin::LEVEL_ERRORS;

/// How far past the horizon distance tiles are kept: past the fog's end they are the outline.
pub const RING_MARGIN: f32 = 2000.0;

/// The error a mesh may show per yard of distance: about two pixels at 2880 across 90 degrees.
/// Only outlines show it, since the light comes from the shading map.
pub const FAR_TAU: f32 = 0.0016;

/// A tile nearer than each takes the colour picture of that size, a farther one the smallest.
pub const PICTURE_REACH: [(f32, usize); 2] = [(2200.0, 512), (4000.0, 256)];

/// How far inside the far-clip wall far terrain starts, yards: the reference's own overlap of its
/// far band with the detailed world, `farclip - 33` (`[0x8101b0]`).
pub const WALL_OVERLAP: f32 = 33.0;

/// The haze thickens with distance up to here, yards, and then hardly any more until the horizon
/// closes: the longest `farclip`, so the detailed world, whose shaders know a straight ramp alone,
/// lies before it.
pub const HAZE_KNEE: f32 = 1277.0;

/// The fog distance most zones are authored with, yards, and the haze it gives at the knee as an
/// optical depth: half the ground's colour comes through.
const CLEAR_ZONE_END: f32 = 417.0;
const CLEAR_ZONE_DEPTH: f32 = std::f32::consts::LN_2;

/// How far past its threshold a distance goes before a tile's mesh or picture changes back.
const HYSTERESIS: f32 = 0.10;

/// A far tile by its ADT name, `Map_<x>_<y>.adt`: column from the west, row from the north.
pub type TileId = (u32, u32);

/// The distance from a raw WoW `(x, y)` to the nearest point of a tile, level; 0 on it.
pub fn tile_distance(at: [f32; 2], (col, row): TileId) -> f32 {
    let north = MAP_CENTER - row as f32 * TILE_SIZE;
    let west = MAP_CENTER - col as f32 * TILE_SIZE;
    let outside = |v: f32, high: f32| (v - high).max(high - TILE_SIZE - v).max(0.0);
    outside(at[0], north).hypot(outside(at[1], west))
}

/// Whether any of a tile lies past the wall, seen from around `at`: the wall is a plane before the
/// eye, and the eye stands off the body, so the tile gets some room.
pub fn reaches_wall(at: [f32; 2], id: TileId, farclip: f32) -> bool {
    const ROOM: f32 = 60.0;
    let (col, row) = id;
    let mid = |v: u32| MAP_CENTER - (v as f32 + 0.5) * TILE_SIZE;
    let far = |v: f32, mid: f32| (v - mid).abs() + TILE_SIZE / 2.0;
    far(at[0], mid(row)).hypot(far(at[1], mid(col))) + ROOM > farclip - WALL_OVERLAP
}

/// The distance to reduce a tile for: a nearer tile shows only from the wall on.
pub fn drawn_distance(d: f32, farclip: f32) -> f32 {
    d.max(farclip - WALL_OVERLAP)
}

/// Every tile position of the map within `reach` yards, nearest first.
pub fn tiles_within(at: [f32; 2], reach: f32) -> Vec<(f32, TileId)> {
    let mut out: Vec<(f32, TileId)> = (0..64)
        .flat_map(|row| (0..64).map(move |col| (col, row)))
        .map(|t| (tile_distance(at, t), t))
        .filter(|(d, _)| *d <= reach)
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    out
}

/// The mesh for a tile `d` yards away: the coarsest whose error stays under [`FAR_TAU`], as an
/// index into [`LEVEL_ERRORS`]. `held` is the level it has now, kept near a threshold.
pub fn mesh_level(d: f32, held: Option<usize>) -> usize {
    let level = |d: f32| {
        LEVEL_ERRORS
            .iter()
            .rposition(|&e| e <= d * FAR_TAU)
            .unwrap_or(0)
    };
    settle(d, held, level)
}

/// The colour picture's size for a tile `d` yards away; `held` as in [`mesh_level`].
pub fn picture_size(d: f32, held: Option<usize>) -> usize {
    let size = |d: f32| {
        PICTURE_REACH
            .iter()
            .find(|(reach, _)| d < *reach)
            .map_or(128, |(_, size)| *size)
    };
    settle(d, held, size)
}

/// `pick(d)`, or `held` while a distance within the band around `d` still picks it.
fn settle(d: f32, held: Option<usize>, pick: impl Fn(f32) -> usize) -> usize {
    match held {
        Some(h) if pick(d * (1.0 - HYSTERESIS)) == h || pick(d * (1.0 + HYSTERESIS)) == h => h,
        _ => pick(d),
    }
}

/// Where the haze stops thickening: [`HAZE_KNEE`], nearer under a near horizon, but never inside
/// the detailed world.
pub fn haze_knee(horizon: f32, farclip: f32) -> f32 {
    HAZE_KNEE.min(horizon / 2.0).max(farclip)
}

/// The scene fog's `(start, end)` under the far view, the ramp every shader of the detailed world
/// draws. A zone authored with less fog distance, or a player's smaller multiplier `scale`, has
/// more haze at `knee`; the zone's own start fraction stays, a storm's negative one, which veils
/// even the nearest ground, included. The end lies past `knee`, and past it the far shaders draw
/// [`far_visibility`] instead.
pub fn far_fog(zone_end: f32, start_fraction: f32, scale: f32, knee: f32) -> (f32, f32) {
    let depth = CLEAR_ZONE_DEPTH * CLEAR_ZONE_END / (zone_end * scale).clamp(1.0, 20_000.0);
    let through = (-depth).exp() * (1.0 - start_fraction.max(0.0));
    let end = knee / (1.0 - through);
    (start_fraction * end, end)
}

/// How much of the ground's own colour comes through at `z` yards, 0 to 1: the ramp `(start, end)`
/// up to `knee`, then that share easing out to nothing at `horizon`. This is the eye's own way,
/// where a yard from the eye is a yard before its plane; to its sides the shaders turn `horizon`,
/// a range from the eye, into yards of eye-Z (`air.wgsl`'s `along`).
pub fn far_visibility(z: f32, (start, end): (f32, f32), knee: f32, horizon: f32) -> f32 {
    let ramp = ((end - z.min(knee)) / (end - start).max(0.001)).clamp(0.0, 1.0);
    let t = ((z - knee) / (horizon - knee).max(0.001)).clamp(0.0, 1.0);
    ramp * (1.0 - t * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_s_distance_is_to_its_nearest_point() {
        // Tile (32, 32) runs south and east from the map's centre.
        assert_eq!(tile_distance([-10.0, -10.0], (32, 32)), 0.0);
        assert!((tile_distance([30.0, -10.0], (32, 32)) - 30.0).abs() < 1e-2);
        assert!((tile_distance([30.0, 40.0], (32, 32)) - 50.0).abs() < 1e-2);
        assert!((tile_distance([-TILE_SIZE - 7.0, -1.0], (32, 32)) - 7.0).abs() < 1e-2);
    }

    #[test]
    fn a_ring_is_sorted_and_within_reach() {
        let ring = tiles_within([-10.0, -10.0], 1000.0);
        assert_eq!(ring[0], (0.0, (32, 32)));
        assert!(ring.windows(2).all(|w| w[0].0 <= w[1].0));
        assert!(ring.iter().all(|(d, _)| *d <= 1000.0));
    }

    #[test]
    fn a_tile_whole_inside_the_wall_is_left_out() {
        // The home tile's farthest corner is 740 yd off, its neighbour's 1,180.
        assert!(!reaches_wall([-10.0, -10.0], (32, 32), 1277.0));
        assert!(!reaches_wall([-10.0, -10.0], (32, 33), 1277.0));
        assert!(reaches_wall([-10.0, -10.0], (32, 34), 1277.0));
        assert!(reaches_wall([-10.0, -10.0], (32, 32), 350.0));
        assert_eq!(drawn_distance(0.0, 777.0), 744.0);
        assert_eq!(drawn_distance(2000.0, 777.0), 2000.0);
    }

    #[test]
    fn a_mesh_s_error_stays_under_the_bound() {
        for d in (0..9000).step_by(50) {
            let level = mesh_level(d as f32, None);
            assert!(level == 0 || LEVEL_ERRORS[level] <= d as f32 * FAR_TAU);
        }
        assert_eq!(mesh_level(0.0, None), 0);
        assert_eq!(mesh_level(4000.0, None), 3);
    }

    #[test]
    fn a_level_holds_near_its_threshold() {
        // The step from level 1 to 2 is at 1875 yd.
        assert_eq!(mesh_level(1900.0, Some(1)), 1);
        assert_eq!(mesh_level(1860.0, Some(2)), 2);
        assert_eq!(mesh_level(2150.0, Some(1)), 2);
        assert_eq!(mesh_level(1650.0, Some(2)), 1);
        assert_eq!(picture_size(2300.0, Some(512)), 512);
        assert_eq!(picture_size(2300.0, None), 256);
        assert_eq!(picture_size(9000.0, Some(512)), 128);
    }

    /// The authored percentiles: 5 % of the light rows fog out at 28 yd, half at 333.
    /// The haze at the knee is the zone's own share, whatever its ramp starts at, and the horizon
    /// ends every zone.
    #[test]
    fn the_far_fog_keeps_the_zones_order_and_ends_at_the_horizon() {
        let knee = haze_knee(6000.0, 777.0);
        assert_eq!(knee, HAZE_KNEE);
        let at = |z, zone, start, scale| {
            far_visibility(z, far_fog(zone, start, scale, knee), knee, 6000.0)
        };
        for start in [0.0, 0.25] {
            assert!((at(knee, 417.0, start, 1.0) - 0.5).abs() < 1e-3);
            assert!((at(knee, 181.0, start, 1.0) - 0.2).abs() < 0.01);
            assert!((at(knee, 417.0, start, 4.0) - 0.84).abs() < 0.01);
        }
        assert!((at(4000.0, 417.0, 0.0, 1.0) - 0.33).abs() < 0.01);
        assert_eq!(at(6000.0, 667.0, 0.0, 4.0), 0.0);
        // A storm veils the nearest ground too.
        assert!((at(0.0, 417.0, -0.5, 1.0) - 2.0 / 3.0).abs() < 1e-3);
        assert!((at(knee, 417.0, -0.5, 1.0) - 1.0 / 3.0).abs() < 1e-3);
    }

    #[test]
    fn the_haze_ramp_covers_the_whole_detailed_world() {
        assert_eq!(haze_knee(1000.0, 350.0), 500.0);
        assert_eq!(haze_knee(2000.0, 1277.0), 1277.0);
        let knee = haze_knee(2000.0, 1277.0);
        assert!(far_fog(181.0, 0.25, 1.0, knee).1 > knee);
    }
}
