//! tortoise: what lava gives its surroundings. A sheet of lava is sorted into squares of the
//! world's plan as it is spawned ([`patches`]); with the `lampLight` CVar above 0 each square near
//! the eye is a lamp of the lamps' grid ([`lamps`]), so walls, ground and whoever stands by are lit
//! from below, and sparks rise from the lava itself ([`embers`], drawn by `crate::lamp_halos`).
//!
//! Deviation (tortoise, `lampLight` above 0): the reference lights nothing by its lava, because
//! its light comes from placed lights alone and few pools have one.

use std::collections::HashMap;

use bevy::prelude::*;

use benilla_assets::coords::wow_to_bevy;

use crate::lighting::Lamp;

/// The side of a square in yards. With a lamp's reach ([`END`]) about seven squares light one
/// cell of the lamps' grid, which holds eight.
const SQUARE: f32 = 16.0;
/// Two levels of lava further apart than this are lit apart, yards.
const LEVEL: f32 = 8.0;
/// A square full of lava, in its own cells of 4 1/6 yards a side.
const FULL: f32 = 14.7;
/// How far over the sheet its light hangs, and the yards it ends at.
const RISE: f32 = 1.5;
const END: f32 = 16.0;
/// Where the light would be full, below 0: it eases out from the lamp itself on. The sign also
/// tells `lamps.wesl`'s `waver` that this is no flame: lava swells slowly and does not flicker.
const START: f32 = -4.0;
/// The light's colour, and how bright a square full of lava is.
const COLOUR: [f32; 3] = [1.0, 0.4, 0.1];
const STRENGTH: f32 = 1.0;
/// The places of a square that sparks rise from.
const PLACES: usize = 3;

/// One square's part of a sheet: Bevy space.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Patch {
    /// Which square and which level.
    key: (i32, i32, i32),
    /// The middles of its cells of lava, added up, and how many they are.
    sum: Vec3,
    cells: u32,
    /// Some of those middles, and half a cell's side.
    places: [Vec3; PLACES],
    half: f32,
}

/// The squares of a sheet of lava: a grid of `cols` corners a row in world WoW space, and which
/// of its cells hold any.
pub(super) fn patches(cols: usize, positions: &[[f32; 3]], wet: &[bool]) -> Vec<Patch> {
    let mut squares: HashMap<(i32, i32, i32), Vec<Vec3>> = HashMap::new();
    let mut half = 0.0;
    for cell in (0..wet.len()).filter(|c| wet[*c]) {
        let corner = cell / (cols - 1) * cols + cell % (cols - 1);
        let [a, b] = [corner, corner + cols + 1].map(|i| wow_to_bevy(positions[i]));
        let middle = 0.5 * (a + b);
        half = Vec2::new(a.x - b.x, a.z - b.z).length() * 0.35;
        squares.entry(key(middle)).or_default().push(middle);
    }
    let mut out: Vec<Patch> = squares
        .into_iter()
        .map(|(key, cells)| Patch {
            key,
            sum: cells.iter().sum(),
            cells: cells.len() as u32,
            places: std::array::from_fn(|i| cells[(2 * i + 1) * cells.len() / (2 * PLACES)]),
            half,
        })
        .collect();
    out.sort_by_key(|p| p.key);
    out
}

fn key(at: Vec3) -> (i32, i32, i32) {
    (
        (at.x / SQUARE).floor() as i32,
        (at.z / SQUARE).floor() as i32,
        (at.y / LEVEL).round() as i32,
    )
}

/// The lamps of the lava within `reach` yards of `eye`: one a square, over the middle of all the
/// lava in it, whichever sheets that is of, and the brighter the more there is.
pub(crate) fn lamps<'a>(
    patches: impl Iterator<Item = &'a Patch>,
    eye: Vec3,
    reach: f32,
) -> Vec<Lamp> {
    let mut squares: HashMap<(i32, i32, i32), (Vec3, u32)> = HashMap::new();
    for p in patches {
        if (p.sum / p.cells as f32).distance_squared(eye) < reach * reach {
            let held = squares.entry(p.key).or_default();
            held.0 += p.sum;
            held.1 += p.cells;
        }
    }
    squares
        .into_values()
        .map(|(sum, cells)| Lamp {
            at: sum / cells as f32 + Vec3::Y * RISE,
            colour: COLOUR,
            start: START,
            end: END,
            strength: STRENGTH * (cells as f32 / FULL).sqrt().clamp(0.35, 1.0),
        })
        .collect()
}

/// The places near `eye` that sparks rise from, the nearest first and at most `most`: where, and
/// how far round it they begin.
pub(crate) fn embers<'a>(
    patches: impl Iterator<Item = &'a Patch>,
    eye: Vec3,
    reach: f32,
    most: usize,
) -> Vec<[f32; 4]> {
    let mut near: Vec<(f32, [f32; 4])> = patches
        .flat_map(|p| p.places.map(|at| (at, p.half)))
        .map(|(at, half)| (at.distance_squared(eye), [at.x, at.y, at.z, half]))
        .filter(|(d2, _)| *d2 < reach * reach)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.truncate(most);
    near.into_iter().map(|(_, e)| e).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet of `n` by `n` cells of 4 yards from the world's corner on, at the height `z`.
    fn sheet(n: usize, z: f32, wet: impl Fn(usize) -> bool) -> Vec<Patch> {
        let positions: Vec<[f32; 3]> = (0..(n + 1) * (n + 1))
            .map(|i| [(i % (n + 1)) as f32 * 4.0, (i / (n + 1)) as f32 * 4.0, z])
            .collect();
        let wet: Vec<bool> = (0..n * n).map(wet).collect();
        patches(n + 1, &positions, &wet)
    }

    /// One lamp a square, over the lava and only where there is some.
    #[test]
    fn a_square_of_lava_is_one_lamp_over_it() {
        let full = sheet(4, 10.0, |_| true);
        assert_eq!(full.len(), 1, "{full:?}");
        let lit = lamps(full.iter(), Vec3::ZERO, 100.0);
        assert_eq!(lit.len(), 1);
        assert!((lit[0].at.y - 10.0 - RISE).abs() < 1e-4, "{:?}", lit[0]);
        assert_eq!(lit[0].strength, STRENGTH);
        assert!(lit[0].start < 0.0, "no flame");
        // A thin stream is dimmer, and hangs over the stream.
        let stream = sheet(4, 10.0, |c| c < 4);
        let thin = lamps(stream.iter(), Vec3::ZERO, 100.0);
        assert!(thin[0].strength < 0.6 * STRENGTH);
        assert!(thin[0].at.distance(lit[0].at) > 4.0);
        assert!(sheet(4, 10.0, |_| false).is_empty());
        assert!(lamps(full.iter(), Vec3::X * 500.0, 100.0).is_empty());
    }

    /// Two sheets that share a square are one lamp, two levels are two.
    #[test]
    fn sheets_share_a_square_and_levels_do_not() {
        let (left, right) = (sheet(4, 0.0, |c| c % 4 < 2), sheet(4, 0.0, |c| c % 4 >= 2));
        let both = lamps(left.iter().chain(&right), Vec3::ZERO, 100.0);
        assert_eq!(both.len(), 1);
        assert_eq!(both[0].strength, STRENGTH);
        let high = sheet(4, 30.0, |_| true);
        assert_eq!(lamps(left.iter().chain(&high), Vec3::ZERO, 100.0).len(), 2);
    }

    /// Sparks rise from cells of lava, the nearest first.
    #[test]
    fn sparks_rise_from_the_lava() {
        let wide = sheet(12, 0.0, |c| c % 12 < 3);
        let eye = Vec3::ZERO;
        let some = embers(wide.iter(), eye, 60.0, 5);
        assert_eq!(some.len(), 5);
        let away = |e: &[f32; 4]| Vec3::new(e[0], e[1], e[2]).length();
        assert!(some.windows(2).all(|w| away(&w[0]) <= away(&w[1])));
        // The cells of lava lie within 12 yards of the sheet's side, WoW x, Bevy -z.
        assert!(some.iter().all(|e| e[2] > -12.0 && e[2] < 0.0), "{some:?}");
    }
}
