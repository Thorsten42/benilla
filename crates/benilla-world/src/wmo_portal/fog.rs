//! The camera-in-interior WMO fog: which MFOG record's fog the camera's room wants this frame.
//!
//! The selector `0x69de20` bails when the root has exactly one MFOG record (`0x69de4b`), as five in
//! six shipped roots do, and the room keeps the scene fog; past the bail it seeds with record 0
//! (`0x69ded2`). `select_wmo_fog` then blends over the seed, by the radius falloff and nearest
//! last, every record the group's fog indices name, index 0 included, that holds the camera inside
//! its outer radius with `flags & 1` clear. The 4 s crossfade is `crate::lighting`'s. A
//! portal-less prop runs no flood and never engages; no shipped prop is an enterable room.

use benilla_formats::WmoFog;
use bevy::prelude::*;

/// The MFOG fog target for the camera this frame: `None` when no containing group of the camera is
/// a true interior, or the root has under two records. Written by the PVS pass
/// ([`super::compute_wmo_pvs`]), read by `crate::lighting`.
#[derive(Resource, Default, Clone, Copy, PartialEq)]
pub struct CameraWmoFog(pub Option<WmoFogTarget>);

/// One resolved MFOG fog triple in the record's own units; the staging transform is the consumer's
/// (`end = min(end, farclip)`, `start = end × start_scalar`, `0x6cef43`–`0x6cef62`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct WmoFogTarget {
    /// Fog colour, RGB 0..1 as filed (the MFOG dword reads `0xAARRGGBB`).
    pub(crate) color: [f32; 3],
    /// Fog end distance (yd), unclamped.
    pub(crate) end: f32,
    /// Fog start as a fraction of end: the 1.12 client multiplies, never subtracts (`0x6cef56`).
    pub(crate) start_scalar: f32,
}

impl WmoFogTarget {
    /// tortoise: `k` of the way to `to`; on it once the rest does not show, so a view that stands
    /// still stops changing.
    pub(crate) fn toward(self, to: Self, k: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * k;
        let next = Self {
            color: std::array::from_fn(|i| mix(self.color[i], to.color[i])),
            end: mix(self.end, to.end),
            start_scalar: mix(self.start_scalar, to.start_scalar),
        };
        let near = (0..3).all(|i| (next.color[i] - to.color[i]).abs() < 1.0 / 1024.0)
            && (next.end - to.end).abs() < 0.05
            && (next.start_scalar - to.start_scalar).abs() < 1.0 / 1024.0;
        if near {
            to
        } else {
            next
        }
    }
}

/// The fog target for a camera at `eye_local` (WMO model space, WoW axes) in a group with
/// `fog_indices`; `None` on the one-record bail.
pub(super) fn select_wmo_fog(
    fogs: &[WmoFog],
    fog_indices: [u8; 4],
    eye_local: [f32; 3],
) -> Option<WmoFogTarget> {
    // The one-record bail (`0x69de4b`): the room keeps the scene fog.
    if fogs.len() < 2 {
        return None;
    }
    // Candidates from the group's fog indices: radius-tested, `flags & 1` excluded, sorted so the
    // nearest blends last (the client folds its up-to-4-nearest array).
    let mut cands: Vec<(f32, &WmoFog)> = fog_indices
        .iter()
        .filter_map(|&i| fogs.get(i as usize))
        .filter(|rec| rec.flags & 1 == 0)
        .filter_map(|rec| {
            let d = dist(eye_local, rec.pos);
            (d <= rec.radius_outer).then_some((d, rec))
        })
        .collect();
    cands.sort_by(|a, b| b.0.total_cmp(&a.0)); // farthest first, nearest folds last
    let mut acc = triple(&fogs[0]); // seed: the WMO default fog
    for (d, rec) in cands {
        let span = rec.radius_outer - rec.radius_inner;
        let w = if span > 0.0 {
            (1.0 - (d - rec.radius_inner) / span).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let t = triple(rec);
        for (a, b) in acc.color.iter_mut().zip(t.color) {
            *a += (b - *a) * w;
        }
        acc.end += (t.end - acc.end) * w;
        acc.start_scalar += (t.start_scalar - acc.start_scalar) * w;
    }
    Some(acc)
}

/// The haze at `at`, the player's place in model space, of every record the rooms round them name
/// (`rooms`, each room's four indices): the building's own record 0, and over it the mean of the
/// records that reach here, each by how far inside it the place lies. `None` on the one-record bail.
///
/// Deviation (tortoise, because the haze jumped from room to room): the reference takes the records
/// of one room and folds them nearest last ([`select_wmo_fog`]). Two rooms of Wailing Caverns name
/// different ones, amber and teal, and two records that change places in the order swap the
/// colour, so a step through a cave changed the whole view. A mean has no order and no border.
pub(super) fn haze_at(
    fogs: &[WmoFog],
    rooms: impl IntoIterator<Item = [u8; 4]>,
    at: [f32; 3],
) -> Option<WmoFogTarget> {
    if fogs.len() < 2 {
        return None;
    }
    let mut named = vec![false; fogs.len()];
    for i in rooms.into_iter().flatten() {
        if let Some(n) = named.get_mut(usize::from(i)) {
            *n = true;
        }
    }
    let (mut sum, mut bare) = (0.0, 1.0);
    let mut mean = WmoFogTarget {
        color: [0.0; 3],
        end: 0.0,
        start_scalar: 0.0,
    };
    // A record of no reach is a room's filler (index 0, the building's own): it holds nowhere.
    for (rec, _) in fogs
        .iter()
        .zip(&named)
        .filter(|(rec, n)| **n && rec.flags & 1 == 0 && rec.radius_outer > 0.0)
    {
        let d = dist(at, rec.pos);
        let span = rec.radius_outer - rec.radius_inner;
        let w = if span > 0.0 {
            (1.0 - (d - rec.radius_inner) / span).clamp(0.0, 1.0)
        } else {
            f32::from(d <= rec.radius_outer)
        };
        let t = triple(rec);
        for (a, b) in mean.color.iter_mut().zip(t.color) {
            *a += b * w;
        }
        mean.end += t.end * w;
        mean.start_scalar += t.start_scalar * w;
        sum += w;
        bare *= 1.0 - w;
    }
    let seed = triple(&fogs[0]);
    if sum <= 0.0 {
        return Some(seed);
    }
    // Where no record holds in full, the building's own shows through.
    let mix = |seed: f32, sum_of: f32| seed + (sum_of / sum - seed) * (1.0 - bare);
    Some(WmoFogTarget {
        color: std::array::from_fn(|i| mix(seed.color[i], mean.color[i])),
        end: mix(seed.end, mean.end),
        start_scalar: mix(seed.start_scalar, mean.start_scalar),
    })
}

fn triple(rec: &WmoFog) -> WmoFogTarget {
    WmoFogTarget {
        color: unpack_argb(rec.color),
        end: rec.fog_end,
        start_scalar: rec.fog_start_scalar,
    }
}

/// MFOG colour dword to RGB 0..1: B,G,R,A in memory (`CImVector`) reads as LE `0xAARRGGBB`.
fn unpack_argb(c: u32) -> [f32; 3] {
    [
        ((c >> 16) & 0xff) as f32 / 255.0,
        ((c >> 8) & 0xff) as f32 / 255.0,
        (c & 0xff) as f32 / 255.0,
    ]
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(flags: u32, pos: [f32; 3], r_in: f32, r_out: f32, end: f32, color: u32) -> WmoFog {
        WmoFog {
            flags,
            pos,
            radius_inner: r_in,
            radius_outer: r_out,
            fog_end: end,
            fog_start_scalar: 0.25,
            color,
            uw_fog_end: 0.0,
            uw_fog_start_scalar: 0.0,
            uw_color: 0,
        }
    }

    /// tortoise: a walk from one record into the next, past the place where they change order and
    /// past their rims, never jumps; well inside one alone, it is that one.
    #[test]
    fn the_haze_along_a_walk_has_no_jump() {
        let fogs = [
            rec(0, [0.0; 3], 0.0, 0.0, 278.0, 0xff003d3e),
            rec(0, [0.0; 3], 20.0, 60.0, 278.0, 0xff3e2f00),
            rec(0, [70.0, 0.0, 0.0], 20.0, 60.0, 111.0, 0xff002c45),
            rec(1, [35.0, 0.0, 0.0], 50.0, 60.0, 10.0, 0xffffffff),
        ];
        let at = |x: f32| haze_at(&fogs, [[1, 0, 0, 0], [2, 3, 0, 0]], [x, 0.0, 0.0]).unwrap();
        assert!((at(0.0).end - 278.0).abs() < 1e-3);
        assert!((at(70.0).end - 111.0).abs() < 1e-3);
        let blue = triple(&fogs[2]).color[2];
        assert!((at(70.0).color[2] - blue).abs() < 1e-5);
        assert_eq!(
            at(400.0),
            triple(&fogs[0]),
            "past every rim it is the building's own"
        );
        let mut was = at(-80.0);
        for i in -799..=2000 {
            let now = at(i as f32 * 0.1);
            assert!((now.end - was.end).abs() < 2.0, "{i}: {was:?} {now:?}");
            assert!((now.color[0] - was.color[0]).abs() < 0.01, "{i}");
            was = now;
        }
        assert!(haze_at(&fogs[..1], [[0; 4]], [0.0; 3]).is_none());
    }

    #[test]
    fn single_record_keeps_the_scene_fog() {
        let fogs = [rec(0, [0.0; 3], 0.0, 0.0, 444.4, 0xffffffff)];
        assert!(select_wmo_fog(&fogs, [0; 4], [0.0; 3]).is_none());
    }

    #[test]
    fn out_of_radius_and_flagged_records_leave_the_seed() {
        // The Goldshire inn's shape: the groups point at record 1, which carries `flags & 1`.
        let fogs = [
            rec(0, [0.0; 3], 0.0, 3.36, 194.4, 0xfffad890),
            rec(1, [12.3, -0.6, 2.8], 0.0, 3.36, 83.3, 0xfffdcf9e),
        ];
        let t = select_wmo_fog(&fogs, [1, 0, 0, 0], [12.3, -0.6, 2.8]).expect("engaged");
        assert!((t.end - 194.4).abs() < 1e-3, "seed wins: {t:?}");
        // The dword decodes as ARGB: warm cream.
        assert!((t.color[0] - 250.0 / 255.0).abs() < 1e-4);
        assert!((t.color[2] - 144.0 / 255.0).abs() < 1e-4);
    }

    #[test]
    fn candidate_blends_toward_the_room_fog_by_radius_weight() {
        let fogs = [
            rec(0, [0.0; 3], 0.0, 0.0, 200.0, 0xff000000),
            rec(0, [10.0, 0.0, 0.0], 5.0, 25.0, 80.0, 0xffffffff),
        ];
        // At the record's centre (d = 0 ≤ inner): full weight, the room fog verbatim.
        let t = select_wmo_fog(&fogs, [1, 0, 0, 0], [10.0, 0.0, 0.0]).unwrap();
        assert!((t.end - 80.0).abs() < 1e-4);
        // Half-way through the falloff band (d = 15, w = 0.5): the midpoint.
        let t = select_wmo_fog(&fogs, [1, 0, 0, 0], [25.0, 0.0, 0.0]).unwrap();
        assert!((t.end - 140.0).abs() < 1e-3, "got {t:?}");
        // Beyond the outer radius: the seed alone.
        let t = select_wmo_fog(&fogs, [1, 0, 0, 0], [40.0, 0.0, 0.0]).unwrap();
        assert!((t.end - 200.0).abs() < 1e-4);
    }
}
