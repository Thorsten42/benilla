//! tortoise: the mist, in place of 1.12's outdoor fog while the `mistDensity` CVar is above 0. It
//! lies low, so valleys and the feet of mountains sink into it and peaks stand clear, and it turns
//! warm towards the sun. [`benilla_farview::air`] holds the formulas; here a frame's mist is put
//! together from the zone's own light, the height of the ground round the viewer and the sun. It
//! goes to every world shader with the shared light ([`crate::lighting`]) and to the open sky as a
//! draw of its own ([`sky`]). At 0, the default, none of this runs.
//!
//! The mist does not stand still: banks drift through it with the wind
//! ([`benilla_farview::drift`]), carried on here by the frame's own time, unless the `fogDrift`
//! CVar stills them.
//!
//! Deviation (tortoise): the reference fogs by the distance before the eye alone, the same at
//! every place and moment, because its fixed-function pipeline has no other fog.

mod sky;

use std::collections::HashMap;

use bevy::prelude::*;

use benilla_assets::coords::wow_to_bevy;
use benilla_assets::{AdtTile, AssetSet, LockRecover, WorldAssets};
use benilla_farview::air::{self, Air, Table, Zone};
use benilla_farview::drift::Banks;
use benilla_farview::ring;

use crate::far_view::Horizon;
use crate::ffx_glow::FfxSwitches;
use crate::lighting::{ClockSource, GameClock, LightingConsumeSet, WowLighting};
use crate::schedule::WorldStage;
use crate::terrain_stream::{area_id_under, ground_around, TerrainStreamer, ViewFocus};
use crate::view::{ViewDistance, Viewer, WorldCamera, CAM_FAR};
use crate::world_map::CurrentMap;

pub(crate) struct MistPlugin;

impl Plugin for MistPlugin {
    fn build(&self, app: &mut App) {
        // `$WOW_MIST_TABLE` names a table for the session.
        if let Some(path) = std::env::var_os("WOW_MIST_TABLE") {
            app.insert_resource(MistTable::read(path.as_ref()));
        }
        app.init_resource::<Mist>()
            .init_resource::<crate::breeze::Breeze>()
            .init_resource::<MistTable>()
            .init_resource::<AreaAir>()
            .add_systems(Startup, find_areas.after(AssetSet::Open))
            .add_systems(
                Update,
                resolve_mist
                    // The body as it stands, and the ground under it.
                    .after(WorldStage::Stream)
                    .in_set(LightingConsumeSet),
            );
        sky::add(app);
    }
}

/// The frame's mist; none while 1.12's own fog stands: with the setting at 0, under water, for a
/// ghost, and where there is no ground for it to lie on.
#[derive(Resource, Default)]
pub struct Mist(Option<Air>);

impl Mist {
    pub(crate) fn air(&self) -> Option<&Air> {
        self.0.as_ref()
    }
}

/// The yards over which the two near layers set in ([`Air::near`]): a dock sixty yards off keeps
/// most of its colours in the thickest mist, and the far shore is the wall it was.
const NEAR: f32 = 150.0;

/// How the mist lies for an eye that looks down from a height, and how far the setting reaches.
#[derive(Clone, Copy)]
struct Lie {
    /// [`Air::sink`].
    sink: f32,
    /// [`Air::drop`], yards.
    drop: f32,
    /// [`Air::near`], yards.
    near: f32,
    /// The most of the setting the glow and the far layer take: past it the near mist alone
    /// thickens, or the whole land would drown in the far layer's colour at 200 %.
    haze: f32,
    /// The second the banks stand at for the whole session, for a picture that comes out alike
    /// twice; `None` lets them drift.
    pinned: Option<f32>,
    /// [`Air::puffs`].
    puffs: air::Puffs,
}

impl Lie {
    /// `$WOW_MIST_SINK` (0 to 1), `$WOW_MIST_DROP` (yards, 0 for none), `$WOW_MIST_NEAR` (yards, 0
    /// for a mist that begins before the eye) and `$WOW_MIST_HAZE` (a multiple) set them for the
    /// session, and `$WOW_MIST_TIME` (seconds) the moment the banks
    /// stand at. The small clouds' looks ([`air::Puffs`]) have dials of their own for trying one
    /// out: `$WOW_MIST_PUFF_TONE`, `_NEAR`, `_FAR`, `_GLOW`, `_OPEN` and `_EDGE` (the
    /// height under which a window is open, and how far above it it is shut), `_FAR_OPEN` and
    /// `_FAR_EDGE`, `_THICK` (0 keeps the mist's mean) and `_REACH` (yards).
    fn get() -> Self {
        static LIE: std::sync::OnceLock<Lie> = std::sync::OnceLock::new();
        let dial = |name: &str, usual: f32| {
            std::env::var(name)
                .ok()
                .and_then(|v| v.parse::<f32>().ok())
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(usual)
        };
        *LIE.get_or_init(|| Lie {
            sink: dial("WOW_MIST_SINK", 1.0).min(1.0),
            drop: dial("WOW_MIST_DROP", 300.0),
            near: dial("WOW_MIST_NEAR", NEAR),
            haze: dial("WOW_MIST_HAZE", 1.0),
            pinned: Some(dial("WOW_MIST_TIME", -1.0)).filter(|secs| *secs >= 0.0),
            puffs: {
                let open = dial("WOW_MIST_PUFF_OPEN", 0.8);
                let far_open = dial("WOW_MIST_PUFF_FAR_OPEN", 1.3);
                air::Puffs {
                    spread: 1.0,
                    tone: dial("WOW_MIST_PUFF_TONE", 0.6),
                    near: dial("WOW_MIST_PUFF_NEAR", 0.08),
                    far: dial("WOW_MIST_PUFF_FAR", 0.5),
                    glow: dial("WOW_MIST_PUFF_GLOW", 0.4),
                    far_open: (-far_open, dial("WOW_MIST_PUFF_FAR_EDGE", 1.8) - far_open),
                    open: (-open, dial("WOW_MIST_PUFF_EDGE", 0.8) - open),
                    thick: dial("WOW_MIST_PUFF_THICK", 0.0),
                    reach: dial("WOW_MIST_PUFF_REACH", 1200.0),
                }
            },
        })
    }
}

/// A player's own mist in place of the rule's, where it names one ([`Table`]).
#[derive(Resource, Default)]
pub struct MistTable(Option<Table>);

impl MistTable {
    /// The table in a file. No file is no table; one that does not read is named in the log and
    /// leaves the rule in place.
    pub fn read(path: &std::path::Path) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(e) => {
                warn!("mist table {}: {e}", path.display());
                return Self::default();
            }
        };
        match Table::parse(&text) {
            Ok(table) => {
                info!("mist table: {}", path.display());
                Self(Some(table))
            }
            Err(e) => {
                warn!("mist table {}: {e}", path.display());
                Self::default()
            }
        }
    }
}

/// What hangs in a zone's air.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Hangs {
    /// 1 is the usual ([`Zone::thick`]).
    thick: f32,
    /// 1 is the usual ([`Zone::tall`]).
    tall: f32,
    /// 1 where a sheet of mist lies low over water and marsh, else 0.
    sheet: f32,
}

const USUAL: Hangs = Hangs {
    thick: 1.0,
    tall: 1.0,
    sheet: 0.0,
};
/// Under old trees the mist stands about as high as they do, and climbs the slopes behind them.
const TREES: f32 = 4.0;

/// The zones that differ from the [`USUAL`], by their `AreaTable.dbc` ids.
#[rustfmt::skip]
const ZONES: &[(Hangs, &[u32])] = &[
    // Open plains and heights in the wind: Elwynn, Durotar, the Barrens, Loch Modan, Redridge, the
    // Hinterlands, Mulgore, Thousand Needles, Moonglade, Hyjal, Turtle's Grim Reaches.
    (Hangs { thick: 0.5, ..USUAL }, &[12, 14, 17, 38, 44, 47, 215, 400, 493, 616, 5602]),
    // Marshes, blighted land and deserts full of dust: the Blasted Lands, the Swamp of Sorrows,
    // Dustwallow, Azshara, the Western Plaguelands, Westfall, Deadwind Pass, Tirisfal, Desolace,
    // Stonetalon, Tanaris, Winterspring, Silithus, Turtle's Blackstone Island and Balor.
    (Hangs { thick: 2.0, ..USUAL }, &[4, 8, 15, 16, 28, 40, 41, 85, 405, 406, 440, 618, 1377, 5536, 5561]),
    // Jungles and light forests: Stranglethorn, Feralas, Un'Goro, Turtle's Gillijim's Isle, Lapidis
    // Isle and Tel'Abim.
    (Hangs { tall: TREES, ..USUAL }, &[33, 357, 408, 409, 490, 5121]),
    // Old forests: Teldrassil, Ashenvale, Felwood, Turtle's Moonwhisper Coast.
    (Hangs { thick: 2.0, tall: TREES, ..USUAL }, &[141, 331, 361, 5642]),
    // Duskwood, Darkshore and Turtle's Gilneas.
    (Hangs { thick: 2.0, tall: TREES, sheet: 1.0 }, &[10, 148, 5179]),
];

fn hangs_over(zone: u32) -> Hangs {
    let own = ZONES.iter().find(|(_, zones)| zones.contains(&zone));
    own.map_or(USUAL, |(hangs, _)| *hangs)
}

/// Every area of the [`ZONES`].
#[derive(Resource, Default)]
struct AreaAir(HashMap<u32, Hangs>);

fn find_areas(assets: Option<ResMut<WorldAssets>>, mut areas: ResMut<AreaAir>) {
    let Some(assets) = assets else {
        return;
    };
    let table = benilla_formats::load_area_table_catalog(&mut assets.chain.lock_recover());
    match table {
        Ok(table) => {
            areas.0 = table
                .rows_in_order()
                .filter_map(|(id, _)| Some((id, hangs_over(table.top_zone(id)?))))
                .filter(|(_, hangs)| *hangs != USUAL)
                .collect();
        }
        Err(e) => warn!("no zone names for the mist: {e:#}"),
    }
}

/// How far round the viewer the ground counts for the height the mist lies on, yards.
const GROUND_REACH: f32 = 800.0;
/// Up to here it counts in full, and from here on less and less.
const GROUND_NEAR: f32 = 300.0;
/// Seconds between two looks at the ground.
const LOOK_SECS: f32 = 1.0;
/// The same while the world is still arriving.
const LOOK_SECS_LOADING: f32 = 0.1;
/// The mist's height follows the ground this slowly: seconds to a third of the way left.
const SETTLE_SECS: f32 = 2.0;
/// A viewer who is this much farther a frame later was teleported.
const CUT_YARDS: f32 = 60.0;

/// What a look at the ground found.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Look {
    /// The valley floor, `None` over no ground at all.
    floor: Option<f32>,
    hangs: Hangs,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            floor: None,
            hangs: USUAL,
        }
    }
}

/// The ground the mist lies on, eased between the looks at it.
#[derive(Default)]
struct Ground {
    /// The map and place a frame ago.
    was: Option<(u32, [f32; 3])>,
    next_look: f32,
    found: Look,
    shown: Look,
}

impl Ground {
    /// This frame's ground at `at`. `whole` is a frame that shows what was found at once, behind a
    /// loading cover or with no body to follow.
    fn step(
        &mut self,
        (map, at): (u32, [f32; 3]),
        whole: bool,
        (secs, dt): (f32, f32),
        look: impl FnOnce() -> Look,
    ) -> Look {
        let cut = self.was.is_none_or(|(m, was)| {
            m != map || Vec3::from(was).distance(Vec3::from(at)) > CUT_YARDS
        });
        self.was = Some((map, at));
        if cut || secs >= self.next_look {
            self.found = look();
            let arriving = cut || self.found.floor.is_none();
            self.next_look = secs
                + if arriving {
                    LOOK_SECS_LOADING
                } else {
                    LOOK_SECS
                };
        }
        let t = 1.0 - (-dt / SETTLE_SECS).exp();
        // Lands on the value, so the light rests.
        let ease = |from: f32, to: f32| match to - from {
            d if d.abs() < 0.01 => to,
            d => from + d * t,
        };
        self.shown = match (self.shown.floor, self.found.floor) {
            (Some(from), Some(to)) if !cut && !whole => Look {
                floor: Some(ease(from, to)),
                hangs: Hangs {
                    thick: ease(self.shown.hangs.thick, self.found.hangs.thick),
                    tall: ease(self.shown.hangs.tall, self.found.hangs.tall),
                    sheet: ease(self.shown.hangs.sheet, self.found.hangs.sheet),
                },
            },
            _ => self.found,
        };
        self.shown
    }
}

/// How much the ground `d` yards away counts.
fn weight(d: f32) -> f32 {
    ((GROUND_REACH - d) / (GROUND_REACH - GROUND_NEAR)).clamp(0.0, 1.0)
}

/// How fast the view's place travels over the map, evened out over some seconds.
#[derive(Default)]
struct Travel {
    last: Option<(u32, [f32; 3])>,
    pace: f32,
}

/// The seconds a change of pace takes to tell for the most part.
const PACE_SECS: f32 = 2.5;
/// A step no traveller makes in a frame, in yards: a teleport, which has no pace.
const LEAP: f32 = 60.0;

impl Travel {
    /// The pace in yards a second, `dt` seconds after the last look, now `at` this place of a map.
    fn step(&mut self, (map, at): (u32, [f32; 3]), dt: f32) -> f32 {
        let last = self.last.replace((map, at));
        let gone = match last {
            Some((m, from)) if m == map => (at[0] - from[0]).hypot(at[1] - from[1]),
            _ => f32::MAX,
        };
        if gone > LEAP {
            self.pace = 0.0;
        } else if dt > 0.0 {
            self.pace += (gone / dt - self.pace) * (1.0 - (-dt / PACE_SECS).exp());
        }
        self.pace
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_mist(
    view: Res<ViewDistance>,
    horizon: Res<Horizon>,
    (light, clock, ffx): (Res<WowLighting>, Res<GameClock>, Res<FfxSwitches>),
    map: Option<Res<CurrentMap>>,
    eye_liquid: crate::liquid::EyeLiquid,
    (viewer, focus): (Res<Viewer>, Res<ViewFocus>),
    cam: Query<&GlobalTransform, With<WorldCamera>>,
    streamer: Res<TerrainStreamer>,
    tiles: Res<Assets<AdtTile>>,
    (areas, table): (Res<AreaAir>, Res<MistTable>),
    time: Res<Time>,
    mut ground: Local<Ground>,
    mut travel: Local<Travel>,
    mut banks: Local<Option<Banks>>,
    mut dumped: Local<u32>,
    (mut mist, mut breeze): (ResMut<Mist>, ResMut<crate::breeze::Breeze>),
) {
    // The wind in the ground cover blows on with the mist's, whatever the mist does.
    if view.grass_wind > 0.0 {
        breeze.step(
            time.delta_secs(),
            light.storm_bcc,
            viewer.at.map(|at| (at, viewer.height)),
        );
    }
    // The banks travel on whether there is mist to see them in or not, faster in a storm.
    let lie = Lie::get();
    // A session's banks start where the game's clock stands once it is known, so two logins at
    // one place do not meet the same ones.
    let banks = match lie.pinned {
        Some(secs) => Banks::at(f64::from(secs * view.drift_speed), 0.0),
        None => {
            if banks.is_none() && clock.source != ClockSource::Fallback {
                *banks = Some(Banks::at(f64::from(clock.minute) * 60.0, 0.0));
            }
            banks.as_mut().map_or_else(Banks::default, |banks| {
                banks.advance(
                    f64::from(time.delta_secs() * view.drift_speed),
                    light.storm_bcc,
                );
                *banks
            })
        }
    };
    if view.mist <= 0.0 || viewer.ghost || eye_liquid.submersion().any() {
        if mist.0.is_some() {
            mist.0 = None;
        }
        return;
    }
    let map = map.map_or(0, |m| m.0);
    let at = focus.resolve(cam.single().ok().map(|c| c.translation()));
    let pace = travel.step((map, at), time.delta_secs());
    let whole = viewer.world_covered || viewer.at.is_none();
    let secs = time.elapsed_secs();
    let found = ground.step((map, at), whole, (secs, time.delta_secs()), || {
        let mut heights = Vec::new();
        ground_around(&streamer, &tiles, [at[0], at[1]], GROUND_REACH, |d, h| {
            heights.push((h, weight(d)));
        });
        let area = area_id_under(&streamer, &tiles, wow_to_bevy(at));
        Look {
            floor: air::floor(&mut heights),
            hangs: area.and_then(|a| areas.0.get(&a)).copied().unwrap_or(USUAL),
        }
    });
    let Some(floor) = found.floor else {
        mist.0 = None;
        return;
    };
    let rule = Zone {
        fog: light.fog_color,
        sunlight: light.diffuse,
        sun_height: light.celestial_dir.y,
        storm: light.storm_bcc,
        thick: found.hangs.thick,
        tall: found.hangs.tall,
        low: found.hangs.sheet,
    }
    .layers();
    // A table knows clear weather only.
    let mut layers = table.0.as_ref().map_or(rule, |own| {
        own.over(&rule, map, [at[0], at[1]], clock.minute as f32)
            .lerp(&rule, light.storm_bcc)
    });
    // By night the mist takes the scene's fog colour, which the far land ends in and the sky has at
    // the horizon (`$WOW_MIST_MEET=<0..1>`, 0 keeps each layer's colour), and stands higher before the
    // open sky (`$WOW_MIST_VEIL=<sine>`, 0.035 the day's).
    static MEET: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let meet = *MEET.get_or_init(|| {
        std::env::var("WOW_MIST_MEET")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(air::MEET_SKY)
    });
    static VEIL: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let veil_by_night = *VEIL.get_or_init(|| {
        std::env::var("WOW_MIST_VEIL")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(air::VEIL_NIGHT)
    });
    let night = air::night(light.celestial_dir.y);
    layers = layers.meet_sky(light.fog_color, night, meet);
    // At a low sun it takes the colour the sky has a few degrees over the horizon, between its
    // rings at 3.7 and 9.8 degrees: the lowest one often still has the fog's own hue
    // (`$WOW_MIST_DUSK=<0..1>`, 0 keeps the zone's own). A storm's sky is grey and has no dusk.
    static DUSK: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let dusk = *DUSK.get_or_init(|| {
        std::env::var("WOW_MIST_DUSK")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(air::MEET_DUSK)
    }) * air::dusk(light.celestial_dir.y)
        * air::calm(light.storm_bcc);
    let over = std::array::from_fn(|i| 0.5 * (light.sky[3][i] + light.sky[2][i]));
    layers = layers.meet_dusk(over, dusk).greyed();
    // The feet of far mountains lie in haze (`$WOW_MIST_FOOT=<0..1>`, 0 leaves the zone's own).
    static FOOT: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let foot = *FOOT.get_or_init(|| {
        std::env::var("WOW_MIST_FOOT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1.0)
    });
    // At dusk a third of it: the sky's own colour in the haze is bright then, and the whole of it
    // took far peaks that stand dark before the evening sky.
    let foot = foot * (1.0 - 0.67 * dusk.clamp(0.0, 1.0));
    layers = layers.footed(foot, (1.0 - night) * (1.0 - dusk));
    // Rain and snow lay the mist evenly: the banks are fine weather's, as the clear spells are.
    layers.banks *= air::calm(light.storm_bcc);
    if ffx.runs(false) {
        layers = layers.under_glow(light.glow);
    }
    // The body in the sky changes at dawn and dusk, when the clouds' own glow has died away.
    // By night it is the moon, which lights nothing once it has set.
    let up = if light.cloud_glow_dir == light.celestial_dir {
        1.0
    } else {
        air::moon_up(light.cloud_glow_dir.normalize_or_zero().y)
    };
    for layer in &mut layers.of {
        layer.strength *= light.cloud_glow_track * up;
    }
    let air = Air {
        layers,
        floor,
        density: view.mist,
        haze: view.mist.min(lie.haze),
        sink: lie.sink,
        drop: lie.drop,
        foot,
        near: lie.near,
        banks,
        drift: view.drift,
        puffs: air::Puffs {
            spread: view.patches * air::puffs_kept(night) * air::puffs_passed(pace),
            ..lie.puffs
        },
        fair: air::calm(light.storm_bcc),
        toward: light.cloud_glow_dir.to_array(),
        sky: horizon.distance().unwrap_or(CAM_FAR),
        veil: air::veil(night, veil_by_night, dusk),
        // A far view ends as it does under the outdoor fog; without one the world ends at the wall.
        ends: match horizon.distance() {
            Some(far) => (ring::haze_knee(far, view.farclip), far),
            None => (0.5 * view.farclip, view.farclip),
        },
    };
    // `WOW_MIST_DUMP=1` prints the mist once a second.
    static DUMP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *dumped != secs as u32 && *DUMP.get_or_init(|| std::env::var_os("WOW_MIST_DUMP").is_some()) {
        *dumped = secs as u32;
        eprintln!(
            "[mist] map {map} at {at:.0?} minute {} sun {:.3} {:?} table {} {air:?}",
            clock.minute,
            light.celestial_dir.y,
            found,
            table.0.is_some(),
        );
    }
    if mist.0 != Some(air) {
        mist.0 = Some(air);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: (u32, [f32; 3]) = (0, [-10500.0, 1075.0, 45.0]);
    const DT: f32 = 1.0 / 60.0;

    fn floor(v: f32) -> Look {
        Look {
            floor: Some(v),
            hangs: USUAL,
        }
    }

    /// The pace follows a flight within some seconds and falls back after it; a teleport and a
    /// change of map have none.
    #[test]
    fn the_pace_follows_the_traveller() {
        let mut travel = Travel::default();
        let dt = 1.0 / 60.0;
        let mut x = 0.0;
        let mut go = |travel: &mut Travel, speed: f32, secs: f32| {
            let mut pace = 0.0;
            for _ in 0..(secs / dt) as usize {
                x += speed * dt;
                pace = travel.step((1, [x, 50.0, 9.0]), dt);
            }
            pace
        };
        assert_eq!(go(&mut travel, 0.0, 1.0), 0.0);
        assert!((go(&mut travel, 32.0, 15.0) - 32.0).abs() < 0.5);
        assert!(go(&mut travel, 7.0, 15.0) < 7.5);
        go(&mut travel, 32.0, 15.0);
        assert_eq!(travel.step((1, [9000.0, 50.0, 9.0]), dt), 0.0);
        assert_eq!(travel.step((0, [9000.0, 50.0, 9.0]), dt), 0.0);
        assert_eq!(travel.step((0, [9000.0, 50.0, 9.0]), 0.0), 0.0);
    }

    /// The mist's height follows the ground without a step, and rests on it in the end.
    #[test]
    fn the_height_eases_and_lands() {
        let mut ground = Ground::default();
        assert_eq!(
            ground.step(HERE, false, (0.0, DT), || floor(40.0)),
            floor(40.0)
        );
        let mut last = 40.0;
        for frame in 1..60 * 30 {
            let secs = frame as f32 * DT;
            let now = ground.step(HERE, false, (secs, DT), || floor(60.0));
            let now = now.floor.unwrap();
            assert!(now >= last && now - last < 0.3, "{frame}: {last} -> {now}");
            last = now;
        }
        assert_eq!(last, 60.0);
    }

    #[test]
    fn a_teleport_a_new_map_and_a_cover_show_it_at_once() {
        let there = (0, [HERE.1[0] + 500.0, HERE.1[1], HERE.1[2]]);
        for (at, whole) in [(there, false), ((1, HERE.1), false), (HERE, true)] {
            let mut ground = Ground::default();
            ground.step(HERE, false, (0.0, DT), || floor(40.0));
            // Past the first look's own second.
            assert_eq!(
                ground.step(at, whole, (2.0, DT), || floor(90.0)),
                floor(90.0)
            );
        }
    }

    /// The ground is looked at once a second, not once a frame, except while it is arriving.
    #[test]
    fn the_ground_is_looked_at_once_a_second() {
        let mut looks = 0;
        let mut ground = Ground::default();
        for frame in 0..60 * 10 {
            ground.step(HERE, false, (frame as f32 * DT, DT), || {
                looks += 1;
                floor(40.0)
            });
        }
        assert!((10..13).contains(&looks), "{looks}");
        assert_eq!(
            Ground::default().step(HERE, false, (0.0, DT), Look::default),
            Look::default(),
            "no ground, no mist"
        );
    }

    /// A zone stands in one row only, or the first would hide the second.
    #[test]
    fn a_zone_has_one_air() {
        let mut all: Vec<u32> = ZONES.iter().flat_map(|(_, z)| z.iter().copied()).collect();
        let named = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), named);
        assert_eq!((hangs_over(148).sheet, hangs_over(36)), (1.0, USUAL));
        assert_eq!((hangs_over(331).tall, hangs_over(12).tall), (TREES, 1.0));
    }

    #[test]
    fn the_ground_counts_less_the_farther_it_lies() {
        assert_eq!(weight(0.0), 1.0);
        assert_eq!(weight(GROUND_NEAR), 1.0);
        assert_eq!(weight(550.0), 0.5);
        assert_eq!(weight(GROUND_REACH + 1.0), 0.0);
    }
}
