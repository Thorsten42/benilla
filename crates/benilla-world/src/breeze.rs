//! tortoise: the wind in the ground cover. While the `grassWind` CVar is above 0, grass, flowers
//! and bushes lean with gusts that travel over the land, farther in a storm, and part round the
//! player's body and close behind it. The bending is the vertex stage's (`wow_model.wesl`'s
//! `breeze`); this keeps how far the gusts have come and where the body stands. At 0, the
//! default, the rows are zero and every tuft stands where the reference draws it.
//!
//! Deviation (tortoise, the `grassWind` CVar): the reference's detail doodads never move, because
//! it merges them into one still buffer a chunk (`0x6b2b80`).

use bevy::prelude::*;

/// The light buffer's rows of it, between the mist's and the lamps'; `wow_model.wesl`'s `breeze`.
pub(crate) const ROWS: usize = 4;

/// The side of a gust's cells and of the lesser ones in it, yards; the shader's `GUST`.
const CELLS: [f64; 2] = [24.0, 7.0];
/// The lattice of `air.wesl`'s `noise` comes back after this many cells.
const LATTICE: f64 = 1024.0;
/// The yards a second a gust travels in fine weather and in a full storm.
const PACE: [f64; 2] = [5.5, 12.0];
/// How much faster the lesser cells travel, so that a gust changes as it goes.
const RUN_ON: f64 = 1.3;
/// The way it blows on Bevy's x and z: the mist's small clouds' (`benilla_farview::drift`).
const TOWARD: [f32; 2] = [0.885, -0.466];
/// How far the steady wind lays a blade over, as a share of its height, and how much farther a
/// gust does, in fine weather and in a full storm.
const LEAN: [f32; 2] = [0.08, 0.45];
const GUST: [f32; 2] = [0.45, 0.8];
/// The seconds in which the grass closes behind a body.
const CLOSES: f32 = 0.45;
/// A body that moved farther than this in a frame was teleported, yards.
const LEAP: f32 = 20.0;

/// The gusts' way so far and the body among the grass.
#[derive(Resource, Clone, Copy, Default, Debug, PartialEq)]
pub(crate) struct Breeze {
    /// How far each of the two patterns has come, in its own cells.
    come: [[f64; 2]; 2],
    storm: f32,
    /// The body's feet and how far round them it parts the grass, yards.
    body: Option<(Vec3, f32)>,
    /// Where the grass behind it still lies parted.
    wake: Vec3,
}

/// `$WOW_GRASS_TIME=<seconds>` pins the gusts at a moment, for stills.
fn pinned() -> Option<f64> {
    static AT: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
    *AT.get_or_init(|| {
        let v: f64 = std::env::var("WOW_GRASS_TIME").ok()?.trim().parse().ok()?;
        v.is_finite().then_some(v)
    })
}

fn mix(pair: [f32; 2], t: f32) -> f32 {
    pair[0] + (pair[1] - pair[0]) * t
}

impl Breeze {
    /// `dt` seconds on, in a `storm` of 0 to 1, with the body's feet and its height.
    pub(crate) fn step(&mut self, dt: f32, storm: f32, body: Option<(Vec3, f32)>) {
        self.storm = storm.clamp(0.0, 1.0);
        let dt64 = match pinned() {
            Some(at) => {
                self.come = [[0.0; 2]; 2];
                at
            }
            None => f64::from(dt),
        };
        let pace = PACE[0] + (PACE[1] - PACE[0]) * f64::from(self.storm);
        for (i, come) in self.come.iter_mut().enumerate() {
            let cells = pace * dt64 / CELLS[i] * if i == 0 { 1.0 } else { RUN_ON };
            for (c, way) in come.iter_mut().zip(TOWARD) {
                *c = (*c + f64::from(way) * cells).rem_euclid(LATTICE);
            }
        }
        let was = self.body.map(|(at, _)| at);
        self.body = body.map(|(at, height)| (at, (height * 0.6).clamp(0.9, 2.2)));
        if let Some((at, _)) = self.body {
            if was.is_none_or(|was| was.distance(at) > LEAP) {
                self.wake = at;
            } else {
                self.wake += (at - self.wake) * (1.0 - (-dt / CLOSES).exp());
            }
        }
    }

    /// The rows at the setting's `strength`, 0 to 2; all zero at 0.
    pub(crate) fn rows(&self, strength: f32) -> [[f32; 4]; ROWS] {
        if strength <= 0.0 {
            return [[0.0; 4]; ROWS];
        }
        let [broad, fine] = self.come.map(|c| c.map(|v| v as f32));
        let stand = |at: Option<Vec3>| match (at, self.body) {
            (Some(at), Some((_, reach))) => [at.x, at.y, at.z, reach],
            _ => [0.0; 4],
        };
        [
            [broad[0], broad[1], fine[0], fine[1]],
            [
                TOWARD[0],
                TOWARD[1],
                strength * mix(LEAN, self.storm),
                strength * mix(GUST, self.storm),
            ],
            stand(self.body.map(|(at, _)| at)),
            stand(self.body.map(|_| self.wake)),
        ]
    }
}

/// The steps a yard of a vertex's height and of its place over its tuft's foot is kept in, and the
/// yards to either side that fit; `wow_model.wesl`'s `Stalk` unpacks them.
const HEIGHT_STEPS: f32 = 256.0;
const PLACE_STEPS: f32 = 64.0;
const PLACE_REACH: f32 = 16.0;
const PLACE_ROW: f32 = 2048.0;

/// A ground cover vertex's second texture coordinate: how high it stands over its tuft's foot with
/// how much the plant gives (0 to 1) behind the point, and where it stands beside the foot. The
/// wind and a passing body move a tuft by its foot, so its picture leans and keeps its size.
pub(crate) fn pack(off: Vec3, give: f32) -> [f32; 2] {
    let high = (off.y.clamp(0.0, 15.9) * HEIGHT_STEPS).round();
    let place = |v: f32| {
        ((v + PLACE_REACH) * PLACE_STEPS)
            .round()
            .clamp(0.0, PLACE_ROW - 1.0)
    };
    [
        high + 0.5 * give.clamp(0.0, 1.0),
        place(off.x) * PLACE_ROW + place(off.z),
    ]
}

/// How much a ground cover model gives in the wind, 0 for what is no plant, read off its file's
/// name: the stock ones end in what they are and a number (`elwgra01`, `barroc02`, `dslbon03`).
pub(crate) fn give(model: &str) -> f32 {
    let name = model.rsplit(['\\', '/']).next().unwrap_or(model);
    let name = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    let kind = name.trim_end_matches(|c: char| c.is_ascii_digit());
    const KINDS: &[(&str, f32)] = &[
        // grass and wheat; flowers, vines and low plants; bushes, brambles, thorns and saplings
        ("gra", 1.0),
        ("igr", 1.0),
        ("wea", 1.0),
        ("wet", 1.0),
        ("flo", 0.8),
        ("ifl", 0.8),
        ("pla", 0.8),
        ("vin", 0.6),
        ("vine", 0.6),
        ("bus", 0.45),
        ("ibu", 0.45),
        ("bra", 0.35),
        ("sap", 0.35),
        ("scr", 0.35),
        ("tho", 0.25),
        ("cre", 0.3),
        // stones, bones, shells, cones, corals and mushrooms
        ("roc", 0.0),
        ("iro", 0.0),
        ("bon", 0.0),
        ("she", 0.0),
        ("shel", 0.0),
        ("shl", 0.0),
        ("con", 0.0),
        ("cor", 0.0),
        ("mus", 0.0),
        ("mush", 0.0),
        ("fun", 0.0),
        ("spo", 0.0),
    ];
    KINDS
        .iter()
        .filter(|(k, _)| kind.ends_with(k))
        .max_by_key(|(k, _)| k.len())
        // A model of another naming may be a stone: it stands.
        .map_or(0.0, |(_, give)| *give)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_nothing_the_rows_are_nothing() {
        let mut b = Breeze::default();
        b.step(3.0, 1.0, Some((Vec3::ONE, 2.0)));
        assert_eq!(b.rows(0.0), [[0.0; 4]; ROWS]);
        assert!(b.rows(1.0)[1][2] > 0.0);
    }

    #[test]
    fn a_storm_blows_faster_and_lays_the_grass_lower() {
        let (mut calm, mut storm) = (Breeze::default(), Breeze::default());
        calm.step(1.0, 0.0, None);
        storm.step(1.0, 1.0, None);
        let (c, s) = (calm.rows(1.0), storm.rows(1.0));
        assert!(s[0][0] > 2.0 * c[0][0], "{} {}", s[0][0], c[0][0]);
        assert!(s[1][2] > c[1][2] && s[1][3] > c[1][3]);
        assert_eq!(c[2], [0.0; 4], "no body parts it");
    }

    #[test]
    fn the_grass_closes_behind_a_body_and_not_across_a_teleport() {
        let mut b = Breeze::default();
        b.step(0.0, 0.0, Some((Vec3::ZERO, 2.0)));
        b.step(0.1, 0.0, Some((Vec3::X, 2.0)));
        let [.., here, behind] = b.rows(1.0);
        assert_eq!(here[0], 1.0);
        assert!(behind[0] > 0.0 && behind[0] < 1.0, "{}", behind[0]);
        for _ in 0..60 {
            b.step(0.1, 0.0, Some((Vec3::X, 2.0)));
        }
        assert!((b.rows(1.0)[3][0] - 1.0).abs() < 1e-3, "closed");
        b.step(0.1, 0.0, Some((Vec3::X * 500.0, 2.0)));
        assert_eq!(b.rows(1.0)[3][0], 500.0);
    }

    /// As the shader reads it back.
    #[test]
    fn a_packed_stalk_comes_back() {
        for (off, give) in [
            (Vec3::ZERO, 0.0),
            (Vec3::new(1.26, 0.73, -2.4), 1.0),
            (Vec3::new(-15.9, 15.9, 15.9), 0.45),
        ] {
            let [a, b] = pack(off, give);
            assert!((a.floor() / HEIGHT_STEPS - off.y).abs() < 0.003);
            assert!((a.fract() * 2.0 - give).abs() < 0.002);
            let row = (b / PLACE_ROW).floor();
            let (x, z) = (row, b - row * PLACE_ROW);
            assert!((x / PLACE_STEPS - PLACE_REACH - off.x).abs() < 0.01);
            assert!((z / PLACE_STEPS - PLACE_REACH - off.z).abs() < 0.01);
        }
    }

    #[test]
    fn grass_gives_and_stones_stand() {
        assert_eq!(give("World\\NoDXT\\Detail\\ElwGra01.mdl"), 1.0);
        assert_eq!(give("world/nodxt/detail/duriGr03.m2"), 1.0);
        assert!(give("ElwFlo02.mdx") > give("ElwBus02.mdx"));
        for stone in [
            "ElwRoc01",
            "DslBon08",
            "AzhShel02",
            "WesShe01",
            "SivCon01",
            "ZmMush01",
        ] {
            assert_eq!(give(stone), 0.0, "{stone}");
        }
        assert_eq!(give("NagrandTest.mdx"), 0.0, "of no known kind");
    }
}
