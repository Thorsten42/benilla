//! tortoise: lamp light. Lamps, torches and lit windows light the ground, the walls and whoever
//! stands by them, at every pixel, while the `lampLight` CVar is above 0. Where they stand comes
//! from a player's own table ([`LampTable`], `benilla-config/lamps.txt`): the game's data places
//! no light at a lamp post in the open, only in buildings. At 0, the default, or without a table
//! nothing here runs and the frame is the reference's.
//!
//! The lamps round the eye lie in a grid of cells, in a region of their own in the shared light
//! buffer between the frame's rows and the probes ([`pack_with`]). A pixel reads its cell and adds up
//! to [`SLOTS`] lamps (`lamps.wesl`, and `lamp_light` in the three shaders that draw the near
//! world). The region is written when the eye comes into another cell, not every frame.
//!
//! Deviation (tortoise): the reference lights at a draw's corners from at most three lights, and
//! a lamp post in the open has none, because its fixed-function pipeline can do no more; a night
//! there is lit by the sky alone.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::renderer::RenderQueue;

use benilla_assets::coords::wow_to_bevy;

use super::global_light::SharedLightBuffer;
#[cfg(test)]
use crate::view::{ViewDistance, WorldCamera};
use crate::world_map::CurrentMap;

/// How many lamps the region holds; `lamps.wesl`'s `table` has two rows for each.
pub(crate) const MAX_LAMPS: usize = 512;
/// The grid's cells a side, and a cell's side in yards; `lamps.wesl`'s `cells` has a row a cell.
pub(crate) const CELLS: usize = 40;
pub(super) const CELL: f32 = 16.0;
/// The lamps one cell holds: two to each of a row's four numbers.
pub(crate) const SLOTS: usize = 8;
/// The region's `vec4` rows: two of the grid, the lamps, the cells.
pub(crate) const ROWS: usize = 2 + 2 * MAX_LAMPS + CELLS * CELLS;
/// Yards from the grid's middle at which a lamp is gone, and the yards before it over which it
/// fades, so that none comes on at once as the eye travels. A cell less than half the grid.
const REACH: f32 = (CELLS / 2 - 1) as f32 * CELL;
const EDGE: f32 = 60.0;
/// How far round the eye on the map lights are gathered to be lamps ([`super::brought`]): wherever
/// it stands in its cell, all the grid can hold.
pub(super) const GATHERED: f32 = REACH + CELL;
/// The widest a lamp's light is taken: it bounds the cells one lamp is entered in.
const WIDEST: f32 = 48.0;
/// The share of its reach a lamp's light can be full to at most: the rest is its way down to
/// nothing, and no light has a hard rim.
const FULLEST: f32 = 0.6;
/// The side of the squares a map's lamps are sorted into, for the search round the eye.
const SQUARE: f32 = 128.0;

/// The region's size in bytes; the probes follow it.
pub(super) fn region_bytes() -> u64 {
    (ROWS * 16) as u64
}

/// The byte a shader's `lamps` must start at and how many bytes it has, for the shader tests.
#[cfg(test)]
pub(crate) fn lamp_region() -> (u32, u32) {
    (
        super::global_light::per_frame_blob_bytes() as u32,
        region_bytes() as u32,
    )
}

/// One lamp of a table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lamp {
    /// Where it hangs, Bevy space.
    pub at: Vec3,
    /// Its colour as the frame's bytes are, 0 to 1.
    pub colour: [f32; 3],
    /// The yards its light is full to, and the yards it ends at. Below 0 it is lava's, which
    /// swells slowly where a flame flickers ([`heave`]).
    pub start: f32,
    pub end: f32,
    /// How bright it is against its colour.
    pub strength: f32,
}

/// One map's lamps, and which lie in each square of [`SQUARE`] yards.
#[derive(Default, Debug)]
struct MapLamps {
    lamps: Vec<Lamp>,
    squares: HashMap<(i32, i32), Vec<u32>>,
}

impl MapLamps {
    fn push(&mut self, lamp: Lamp) {
        let square = (
            (lamp.at.x / SQUARE).floor() as i32,
            (lamp.at.z / SQUARE).floor() as i32,
        );
        self.squares
            .entry(square)
            .or_default()
            .push(self.lamps.len() as u32);
        self.lamps.push(lamp);
    }

    /// The lamps within `reach` yards of `middle` on the ground plan.
    fn near(&self, middle: Vec2, reach: f32) -> Vec<Lamp> {
        let lo = ((middle - reach) / SQUARE).floor().as_ivec2();
        let hi = ((middle + reach) / SQUARE).floor().as_ivec2();
        let mut out = Vec::new();
        for z in lo.y..=hi.y {
            for x in lo.x..=hi.x {
                for &i in self.squares.get(&(x, z)).into_iter().flatten() {
                    let lamp = self.lamps[i as usize];
                    if Vec2::new(lamp.at.x, lamp.at.z).distance(middle) < reach {
                        out.push(lamp);
                    }
                }
            }
        }
        out
    }
}

/// A player's own lamps, by map. The file is text: `#` starts a comment, `map <id>` the lamps of
/// a map, and each other line is one lamp, nine numbers: where it hangs in the game's own
/// coordinates (x, y, z as `.gps` tells them), its colour (three of 0 to 255), the yards its light
/// is full to, the yards it ends at, and how bright it is (1 is its colour).
#[derive(Resource, Default, Debug)]
pub struct LampTable {
    maps: HashMap<u32, MapLamps>,
}

impl LampTable {
    /// The table in a file. No file is no table; one that does not read is named in the log and
    /// leaves the world without lamps.
    pub fn read(path: &std::path::Path) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(e) => {
                warn!("lamp table {}: {e}", path.display());
                return Self::default();
            }
        };
        match Self::parse(&text) {
            Ok(table) => {
                let lamps: usize = table.maps.values().map(|m| m.lamps.len()).sum();
                info!("lamp table: {}, {lamps} lamps", path.display());
                table
            }
            Err(e) => {
                warn!("lamp table {}: {e}", path.display());
                Self::default()
            }
        }
    }

    /// The table a text holds, or the line that does not read.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut table = Self::default();
        let mut map: Option<u32> = None;
        for (n, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let bad = |what: &str| format!("line {}: {what}", n + 1);
            if let Some(id) = line.strip_prefix("map") {
                map = Some(
                    id.trim()
                        .parse()
                        .map_err(|_| bad("a map needs its number"))?,
                );
                continue;
            }
            let v: Vec<f32> = line
                .split_whitespace()
                .map(|w| w.parse::<f32>().ok().filter(|v| v.is_finite()))
                .collect::<Option<_>>()
                .ok_or_else(|| bad("a lamp is nine numbers"))?;
            let [x, y, z, r, g, b, start, end, strength] = v[..] else {
                return Err(bad("a lamp is nine numbers"));
            };
            let map = map.ok_or_else(|| bad("a lamp before any `map` line"))?;
            let (start, end, kept) = ranges(start.max(0.0), end);
            table.maps.entry(map).or_default().push(Lamp {
                at: wow_to_bevy([x, y, z]),
                colour: [r, g, b].map(|c| (c / 255.0).clamp(0.0, 1.0)),
                start,
                end,
                strength: strength.clamp(0.0, 4.0) * kept.sqrt(),
            });
        }
        Ok(table)
    }

    fn is_empty(&self) -> bool {
        self.maps.is_empty()
    }
}

/// A lamp's two ranges as the grid takes them, and the share of its reach that is left. A light
/// wider than [`WIDEST`] shrinks as a whole: cut off at its end alone, the glow of a lava lake,
/// full to 120 yards and gone at 225, was a red disc with a hard rim on the ground.
fn ranges(start: f32, end: f32) -> (f32, f32, f32) {
    let end = end.max(1.0);
    let kept = (WIDEST / end).min(1.0);
    let end = end * kept;
    ((start * kept).min(end * FULLEST), end, kept)
}

/// `x` eased from 0 at `a` to 1 at `b`, WGSL's `smoothstep`.
fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The region's rows for an eye in the cell `cell` (its world x and z over [`CELL`], floored),
/// The look's dials, read once: `$WOW_LAMP_REACH` stretches every lamp's two ranges,
/// `$WOW_LAMP_FALL` is the power its easing-out is raised to (1, the default, eases evenly; 2
/// keeps the light close to the lamp), `$WOW_LAMP_WRAP` how far round a surface turned away the light still
/// comes, `$WOW_LAMP_FLICKER` how far a fire's light wavers (0 to 3 times [`FLICKER`]; 0, every
/// lamp is steady).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Dials {
    reach: f32,
    fall: f32,
    wrap: f32,
    flicker: f32,
}

/// How far a fire's light wavers round its own: a tenth either way at the most.
pub(crate) const FLICKER: f32 = 0.1;

/// How much of a lamp's light counts at the moment `clock` (seconds; 0, every lamp is steady): 1
/// for a lantern, and wavering round 1 by up to `amount` for a lamp whose colour is a fire's,
/// orange or red, each on a beat of its own from where it hangs. `lamps.wesl`'s `waver`, the
/// same sum, so a fire's halo beats with its light on the ground.
pub(crate) fn waver(x: f32, z: f32, colour: [f32; 3], amount: f32, clock: f32) -> f32 {
    if amount <= 0.0 || clock <= 0.0 {
        return 1.0;
    }
    let fire = smooth(0.2, 0.45, (colour[0] - colour[1]) / colour[0].max(1e-4));
    if fire <= 0.0 {
        return 1.0;
    }
    let turn = x * 0.137 + z * 0.291;
    let seed = (turn - turn.floor()) * std::f32::consts::TAU;
    let beat = 0.5 * (clock * 9.1 + seed).sin()
        + 0.3 * (clock * 14.7 + seed * 2.3).sin()
        + 0.2 * (clock * 23.3 + seed * 3.7).sin();
    1.0 + amount * fire * beat
}

/// [`waver`] for lava: a slow swell, seconds long, each square of it on its own. `lamps.wesl`'s
/// `waver` has the same sum for a lamp whose light starts below 0.
pub(crate) fn heave(x: f32, z: f32, amount: f32, clock: f32) -> f32 {
    if amount <= 0.0 || clock <= 0.0 {
        return 1.0;
    }
    let turn = x * 0.137 + z * 0.291;
    let seed = (turn - turn.floor()) * std::f32::consts::TAU;
    1.0 + amount * (0.6 * (clock * 0.9 + seed).sin() + 0.4 * (clock * 0.53 + seed * 2.3).sin())
}

impl Default for Dials {
    fn default() -> Self {
        Self {
            reach: 1.0,
            fall: 1.0,
            wrap: 0.35,
            flicker: 1.0,
        }
    }
}

impl Dials {
    fn session() -> Self {
        static DIALS: std::sync::OnceLock<Dials> = std::sync::OnceLock::new();
        *DIALS.get_or_init(|| {
            let dial = |name: &str, lo: f32, hi: f32, default: f32| {
                std::env::var(name)
                    .ok()
                    .and_then(|v| v.trim().parse::<f32>().ok())
                    .map_or(default, |v| v.clamp(lo, hi))
            };
            let d = Dials::default();
            Dials {
                reach: dial("WOW_LAMP_REACH", 0.25, 4.0, d.reach),
                fall: dial("WOW_LAMP_FALL", 0.25, 4.0, d.fall),
                wrap: dial("WOW_LAMP_WRAP", 0.0, 1.0, d.wrap),
                flicker: dial("WOW_LAMP_FLICKER", 0.0, 3.0, d.flicker),
            }
        })
    }
}

/// `lamps.wesl`'s `Lamps`: the grid's two rows, two rows a lamp (where it hangs and the yards its
/// light ends at; its colour times `gain`, its own strength and its fade at the grid's rim, and
/// the yards its light is full to), then a row a cell, its lamps two to a number, counted from 1
/// (one, and 1024 times the other; 0 ends them). Past [`MAX_LAMPS`] the nearest stay, and past
/// [`SLOTS`] in a cell the ones that light it most. All zero without a lamp in reach.
fn pack_with(lamps: &[Lamp], cell: IVec2, gain: f32, dials: Dials) -> Vec<[f32; 4]> {
    let mut rows = vec![[0.0; 4]; ROWS];
    let middle = (cell.as_vec2() + 0.5) * CELL;
    let mut near: Vec<(f32, &Lamp)> = lamps
        .iter()
        .map(|l| (Vec2::new(l.at.x, l.at.z).distance(middle), l))
        .filter(|(d, _)| *d < REACH)
        .collect();
    // Lava last: a lake of it is hundreds of lamps, and a torch counts more than one of them.
    near.sort_by(|a, b| {
        (a.1.start < 0.0, a.0)
            .partial_cmp(&(b.1.start < 0.0, b.0))
            .unwrap()
    });
    near.truncate(MAX_LAMPS);
    if near.is_empty() || gain <= 0.0 {
        return rows;
    }
    let origin = (cell - IVec2::splat(CELLS as i32 / 2)).as_vec2() * CELL;
    rows[0] = [1.0, origin.x, origin.y, 1.0 / CELL];
    rows[1] = [
        CELLS as f32,
        dials.fall,
        dials.wrap,
        FLICKER * dials.flicker,
    ];
    // By cell: how much each lamp entered counts, and its number.
    let mut held = vec![[(0.0f32, 0u32); SLOTS]; CELLS * CELLS];
    for (i, (d, l)) in near.iter().enumerate() {
        let k = gain * l.strength * (1.0 - smooth(REACH - EDGE, REACH, *d));
        let (start, end, _) = ranges(l.start * dials.reach, l.end * dials.reach);
        rows[2 + 2 * i] = [l.at.x, l.at.y, l.at.z, end];
        rows[3 + 2 * i] = [l.colour[0] * k, l.colour[1] * k, l.colour[2] * k, start];
        let mut weight = k * l.colour.iter().fold(0.0f32, |m, c| m.max(*c)) * end;
        if l.start < 0.0 {
            weight *= 0.05;
        }
        if weight <= 0.0 {
            continue;
        }
        let at = Vec2::new(l.at.x, l.at.z) - origin;
        let lo = ((at - end) / CELL).floor().as_ivec2().max(IVec2::ZERO);
        let hi = ((at + end) / CELL)
            .floor()
            .as_ivec2()
            .min(IVec2::splat(CELLS as i32 - 1));
        for cz in lo.y..=hi.y {
            for cx in lo.x..=hi.x {
                // The cell's nearest point to the lamp: a corner cell its circle misses is left.
                let lo_c = IVec2::new(cx, cz).as_vec2() * CELL;
                let nearest = at.clamp(lo_c, lo_c + CELL);
                if nearest.distance(at) >= end {
                    continue;
                }
                let slots = &mut held[cz as usize * CELLS + cx as usize];
                let weakest = (0..SLOTS)
                    .min_by(|a, b| slots[*a].0.total_cmp(&slots[*b].0))
                    .unwrap_or(0);
                if weight > slots[weakest].0 {
                    slots[weakest] = (weight, i as u32 + 1);
                }
            }
        }
    }
    for (c, slots) in held.iter_mut().enumerate() {
        // The lamps that count most first: a reader stops at the first 0.
        slots.sort_by(|a, b| b.0.total_cmp(&a.0));
        for pair in 0..SLOTS / 2 {
            rows[2 + 2 * MAX_LAMPS + c][pair] =
                (slots[2 * pair].1 + 1024 * slots[2 * pair + 1].1) as f32;
        }
    }
    rows
}

/// [`pack_with`] at the dials' defaults.
#[cfg(test)]
fn pack(lamps: &[Lamp], cell: IVec2, gain: f32) -> Vec<[f32; 4]> {
    pack_with(lamps, cell, gain, Dials::default())
}

/// The region as it stands, and what it was made for. The render world takes it when
/// `generation` has moved.
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub(crate) struct LampRows {
    rows: Arc<Vec<[f32; 4]>>,
    /// The lamps nearest the eye's cell, for their halos ([`crate::lamp_halos`]): where each
    /// hangs and its ball's radius, then its light.
    halos: Arc<Vec<[f32; 8]>>,
    /// The map, the eye's cell, the gain's bits and the buildings' lamps ([`mark`]); `None` for no
    /// lamps at all.
    made_for: Option<(u32, IVec2, u32, u64)>,
    generation: u64,
}

impl Default for LampRows {
    fn default() -> Self {
        Self {
            rows: Arc::new(Vec::new()),
            halos: Arc::new(Vec::new()),
            made_for: None,
            generation: 0,
        }
    }
}

impl LampRows {
    /// The lamps that wear a halo this frame, nearest first.
    pub(crate) fn halos(&self) -> &[[f32; 8]] {
        &self.halos
    }
}

/// The halos of the lamps round `middle`: the nearest [`crate::lamp_halos::MAX_HALOS`] within
/// its reach, each as where it hangs and its ball's radius, then its light.
fn halos(lamps: &[Lamp], middle: Vec2) -> Vec<[f32; 8]> {
    use crate::lamp_halos::{radius, MAX_HALOS, REACH};
    let away = |l: &Lamp| Vec2::new(l.at.x, l.at.z).distance(middle);
    let mut near: Vec<&Lamp> = lamps.iter().filter(|l| away(l) < REACH + CELL).collect();
    near.sort_by(|a, b| away(a).total_cmp(&away(b)));
    near.truncate(MAX_HALOS);
    near.into_iter()
        .map(|l| {
            let light = l.colour.map(|c| c * l.strength.min(2.0));
            [
                l.at.x,
                l.at.y,
                l.at.z,
                radius(l.end),
                light[0],
                light[1],
                light[2],
                0.0,
            ]
        })
        .collect()
}

/// A building's own light as a lamp: the torches, braziers and chandeliers whose place the game's
/// data does know, `colour` as the light pack commits it. The game gives such a light no end
/// ([`HOUSE_END`]), and its `strength` lies in its colour, which may pass 1.
///
/// Deviation (tortoise, `lampLight` above 0): the reference lights a room by such a light at the
/// corners of its walls alone; here it lights every pixel near it too, because a wall's corners
/// lie yards apart and a torch between them left it dark.
pub(crate) fn house_lamp(at: Vec3, colour: [f32; 3]) -> Option<Lamp> {
    let most = colour.iter().fold(0.0f32, |m, c| m.max(*c));
    // A flame's light, no pure yellow: many are authored as red and green alike, which the
    // corners' baked light evens out, and a lamp's pixels turned a brown wall green.
    let [r, g, b] = colour;
    let colour = if b < 0.6 * r {
        [r, g.min(0.78 * r), b]
    } else {
        colour
    };
    (most > 0.02).then(|| Lamp {
        at,
        colour: colour.map(|c| (c / most).clamp(0.0, 1.0)),
        start: 0.0,
        end: HOUSE_END,
        strength: HOUSE_STRENGTH * most.min(1.0),
    })
}

/// A light of a model in the open as a lamp: a torch in the ground, a campfire, a brazier the
/// server set. What [`house_lamp`] is to a room's light, and it reaches farther, as no wall
/// stands near it.
pub(super) fn open_lamp(at: Vec3, colour: [f32; 3]) -> Option<Lamp> {
    house_lamp(at, colour).map(|lamp| Lamp {
        end: OPEN_END,
        ..lamp
    })
}

/// The yards a building's own light reaches: a torch lights its wall and the floor before it, and
/// hardly the room next door, for the lamps know no walls.
const HOUSE_END: f32 = 13.0;
/// The yards a light in the open reaches. `lamps.wesl`'s `carried` has it too, for one that moves:
/// there the ground asks only the lights within 33.6 yards of a chunk's middle
/// (`terrain.wesl`'s `TERRAIN_REACH`), 16.9 of its rim, so a light ends before the next chunk no
/// longer knows it.
const OPEN_END: f32 = 16.0;
/// The light lava gives the air over it, and how far over the sheet it sits, yards.
const LAVA_GLOW: [f32; 3] = [0.9, 0.34, 0.08];
const LAVA_RISE: f32 = 1.5;
/// How much of its colour it adds: the reference's own light of it stays, at the corners.
const HOUSE_STRENGTH: f32 = 0.8;
/// A building's light this near a lamp of the player's table is that lamp.
const SAME_LAMP: f32 = 3.0;

/// A number that changes when the set of `lamps` does, whatever order they come in.
fn mark(lamps: &[Lamp]) -> u64 {
    lamps
        .iter()
        .map(|l| {
            let [x, y, z] = l.at.to_array().map(|v| (v * 4.0).round() as i64 as u64);
            x.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ y.wrapping_mul(0xC2B2_AE3D_27D4_EB4F).rotate_left(21)
                ^ z.wrapping_mul(0x1656_67B1_9E37_79F9).rotate_left(42)
        })
        .fold(lamps.len() as u64, u64::wrapping_add)
}

/// The lamps' part of the light pack: what [`LampWork::resolve`] reads and the rows it writes.
/// One parameter of `build_light_data` and no system of its own, so the lamps bring no new
/// order between systems.
#[derive(SystemParam)]
pub(crate) struct LampWork<'w, 's> {
    map: Option<Res<'w, CurrentMap>>,
    // Both optional: a test app that packs the light alone has neither.
    table: Option<Res<'w, LampTable>>,
    out: Option<ResMut<'w, LampRows>>,
    halo: Option<ResMut<'w, crate::lamp_halos::LampHalosFrame>>,
    lava: Query<'w, 's, &'static crate::liquid::WaterChunkInfo>,
}

impl LampWork<'_, '_> {
    /// Makes the region anew when the eye has come into another cell, the map has changed, the
    /// setting has moved or another set of `house` lamps ([`house_lamp`]) stands round the eye;
    /// with the setting at 0 or no lamps at all it stays empty.
    pub(crate) fn resolve(&mut self, gain: f32, eye: Option<Vec3>, house: &[Lamp]) {
        let (Some(table), Some(out)) = (self.table.as_ref(), self.out.as_mut()) else {
            return;
        };
        let want = (|| {
            if gain <= 0.0 || (table.is_empty() && house.is_empty()) {
                return None;
            }
            let eye = eye?;
            let cell = (Vec2::new(eye.x, eye.z) / CELL).floor().as_ivec2();
            Some((self.map.as_ref()?.0, cell, gain.to_bits(), mark(house)))
        })();
        if out.made_for == want {
            return;
        }
        let (rows, halos) = match want {
            Some((map, cell, _, _)) => {
                let middle = (cell.as_vec2() + 0.5) * CELL;
                let mut near = table
                    .maps
                    .get(&map)
                    .map(|m| m.near(middle, REACH))
                    .unwrap_or_default();
                let known = near.len();
                for lamp in house {
                    if near[..known]
                        .iter()
                        .all(|l| l.at.distance(lamp.at) > SAME_LAMP)
                    {
                        near.push(*lamp);
                    }
                }
                (
                    pack_with(&near, cell, gain, Dials::session()),
                    halos(&near, middle),
                )
            }
            None => (vec![[0.0; 4]; ROWS], Vec::new()),
        };
        out.rows = Arc::new(rows);
        out.halos = Arc::new(halos);
        out.made_for = want;
        out.generation += 1;
    }
}

impl LampWork<'_, '_> {
    /// How many sheets of liquid the loaded land has, lava or not: a sign that some came or went
    /// which costs no walk over them, and it is asked every frame.
    pub(crate) fn sheets(&self) -> usize {
        self.lava.iter().len()
    }

    /// The lamps of the lava within `reach` yards of `eye` ([`crate::liquid::lava`]).
    pub(crate) fn lava(&self, eye: Vec3, reach: f32) -> Vec<Lamp> {
        let patches = self.lava.iter().flat_map(|w| w.lava_patches());
        crate::liquid::lava::lamps(patches, eye, reach)
    }

    /// The moment a fire's waver is read at, for the light buffer's row 12 `.w`: seconds, never
    /// 0, while there are lamps; 0 without, so the row stays the reference's then.
    pub(crate) fn clock(&self, seconds: f64) -> f32 {
        match self.out.as_ref() {
            Some(out) if out.made_for.is_some() => (seconds.rem_euclid(3600.0) + 1.0) as f32,
            _ => 0.0,
        }
    }

    /// How far a fire's light wavers this session ([`FLICKER`] times its dial).
    pub(crate) fn flicker() -> f32 {
        FLICKER * Dials::session().flicker
    }

    /// The frame's halos: their strength from the setting, the hour and the mist, and beside the
    /// lamps the models' own `lights` in the open (where, colour) and the lava round `eye`.
    pub(crate) fn halo(
        &mut self,
        frame: crate::lamp_halos::LampHalosFrame,
        air: Option<&benilla_farview::air::Air>,
        eye: Vec3,
        lights: impl Iterator<Item = (Vec3, [f32; 3])>,
    ) {
        use crate::lamp_halos::{radius, Other};
        let known = self.out.as_ref().map_or(&[][..], |out| out.halos());
        let lights = lights.filter_map(|(at, colour)| {
            let lamp = house_lamp(at, colour)?;
            Some(Other {
                at,
                colour: lamp.colour.map(|c| c * lamp.strength),
                radius: radius(lamp.end),
                slow: false,
            })
        });
        let lava = self.lava.iter().filter_map(|w| {
            let (at, half) = w.lava()?;
            Some(Other {
                at: at + Vec3::Y * LAVA_RISE,
                colour: LAVA_GLOW,
                radius: (half * 0.6).clamp(2.0, 12.0),
                slow: true,
            })
        });
        let patches = self.lava.iter().flat_map(|w| w.lava_patches());
        let frame = frame
            .with(air, eye, known, lights.chain(lava))
            .sparks(patches, eye);
        if let Some(halo) = self.halo.as_mut() {
            if **halo != frame {
                **halo = frame;
            }
        }
    }
}

/// The lamp step alone, as a test runs it.
#[cfg(test)]
fn resolve_lamps(
    view: Res<ViewDistance>,
    cam: Query<&GlobalTransform, With<WorldCamera>>,
    house: Query<(&super::WorldPointLight, &GlobalTransform)>,
    mut work: LampWork,
) {
    let house: Vec<Lamp> = house
        .iter()
        .filter_map(|(l, t)| house_lamp(t.translation(), l.color))
        .collect();
    work.resolve(
        view.lamp_light,
        cam.single().ok().map(|t| t.translation()),
        &house,
    );
}

/// Render world, in `PrepareResources`: writes the region when it was made anew; the per-frame
/// upload writes only the rows before it, so it stays between changes.
pub(super) fn upload_lamps(
    queue: Res<RenderQueue>,
    buffer: Option<Res<SharedLightBuffer>>,
    rows: Option<Res<LampRows>>,
    mut seen: Local<u64>,
) {
    let (Some(buffer), Some(rows)) = (buffer, rows) else {
        return;
    };
    if rows.generation == *seen || rows.rows.len() != ROWS {
        return;
    }
    *seen = rows.generation;
    queue.write_buffer(
        &buffer.0,
        super::global_light::per_frame_blob_bytes(),
        bytemuck::cast_slice(&rows.rows),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fire_wavers_and_a_lantern_is_steady() {
        let (fire, lantern, moonwell) = ([1.0, 0.54, 0.07], [1.0, 0.83, 0.47], [0.4, 0.7, 1.0]);
        let mut seen = (f32::MAX, f32::MIN);
        for step in 0..600 {
            let clock = 1.0 + step as f32 * 0.05;
            assert_eq!(waver(10.0, -7.0, lantern, FLICKER, clock), 1.0);
            assert_eq!(waver(10.0, -7.0, moonwell, FLICKER, clock), 1.0);
            let w = waver(10.0, -7.0, fire, FLICKER, clock);
            seen = (seen.0.min(w), seen.1.max(w));
        }
        // Round 1, by a tenth at the most, and it does move.
        assert!(
            seen.0 >= 1.0 - FLICKER - 1e-5 && seen.1 <= 1.0 + FLICKER + 1e-5,
            "{seen:?}"
        );
        assert!(seen.1 - seen.0 > FLICKER, "{seen:?}");
        // Steady with the dial at 0, and before the clock runs.
        assert_eq!(waver(10.0, -7.0, fire, 0.0, 5.0), 1.0);
        assert_eq!(waver(10.0, -7.0, fire, FLICKER, 0.0), 1.0);
        // Two fires beat apart.
        assert_ne!(
            waver(10.0, -7.0, fire, FLICKER, 5.0),
            waver(31.0, 12.0, fire, FLICKER, 5.0)
        );
    }

    fn lamp(x: f32, z: f32, end: f32) -> Lamp {
        Lamp {
            at: Vec3::new(x, 5.0, z),
            colour: [1.0, 0.75, 0.35],
            start: 2.0,
            end,
            strength: 0.8,
        }
    }

    /// `lamps.wesl`'s `cell`, `glow` and the shaders' `lamp_light`, line for line, over the rows.
    fn lit(rows: &[[f32; 4]], at: Vec3, n: Vec3) -> Vec3 {
        let state = rows[0];
        if state[0] < 0.5 {
            return Vec3::ZERO;
        }
        let c = ((Vec2::new(at.x, at.z) - Vec2::new(state[1], state[2])) * state[3]).floor();
        let side = rows[1][0];
        if c.x < 0.0 || c.y < 0.0 || c.x >= side || c.y >= side {
            return Vec3::ZERO;
        }
        let row = rows[2 + 2 * MAX_LAMPS + (c.y * side + c.x) as usize];
        let mut sum = Vec3::ZERO;
        for k in 0..SLOTS {
            let pair = row[k / 2] as u32;
            let i = if k % 2 == 1 { pair >> 10 } else { pair & 1023 };
            if i == 0 {
                break;
            }
            let place = rows[2 * i as usize];
            let light = rows[2 * i as usize + 1];
            let to = Vec3::new(place[0], place[1], place[2]) - at;
            let d = to.length();
            let (power, wrap) = (rows[1][1], rows[1][2]);
            let fall = (1.0 - smooth(light[3], place[3], d)).powf(power);
            let facing = ((n.dot(to / d.max(1e-3)) + wrap) / (1.0 + wrap)).clamp(0.0, 1.0);
            sum += Vec3::new(light[0], light[1], light[2]) * (fall * facing);
        }
        sum
    }

    /// Every lamp's own light, with no grid.
    fn lit_plain(lamps: &[Lamp], gain: f32, at: Vec3, n: Vec3) -> Vec3 {
        lamps
            .iter()
            .map(|l| {
                let to = l.at - at;
                let d = to.length();
                let dials = Dials::default();
                let fall = (1.0 - smooth(l.start, l.end, d)).powf(dials.fall);
                let facing =
                    ((n.dot(to / d.max(1e-3)) + dials.wrap) / (1.0 + dials.wrap)).clamp(0.0, 1.0);
                Vec3::from(l.colour) * (gain * l.strength * fall * facing)
            })
            .sum()
    }

    /// Through the grid a point takes what the lamps round it give, wherever it lies in its cell
    /// and whichever cells a lamp's reach crosses.
    #[test]
    fn the_grid_gives_a_point_the_light_of_the_lamps_round_it() {
        let lamps = [
            lamp(3.0, 4.0, 15.0),
            lamp(17.0, -2.0, 15.0),
            lamp(-30.0, 40.0, 20.0),
            lamp(100.0, 100.0, 6.0),
        ];
        let rows = pack(&lamps, IVec2::new(0, 0), 1.0);
        let up = Vec3::Y;
        let mut lit_any = 0;
        for xi in -60..=120 {
            for zi in -40..=120 {
                let at = Vec3::new(xi as f32 * 1.1, 0.0, zi as f32 * 1.1);
                let (got, want) = (lit(&rows, at, up), lit_plain(&lamps, 1.0, at, up));
                assert!((got - want).length() < 1e-5, "{at}: {got} against {want}");
                lit_any += u32::from(want.length() > 0.01);
            }
        }
        assert!(lit_any > 500, "the lamps light the ground: {lit_any}");
    }

    /// Past eight in a cell the lamps that light it most stay, and a cell names no lamp twice.
    #[test]
    fn a_crowded_cell_keeps_its_brightest_lamps() {
        let mut lamps: Vec<Lamp> = (0..12)
            .map(|i| lamp(4.0 + i as f32 * 0.5, 4.0, 10.0))
            .collect();
        for (i, l) in lamps.iter_mut().enumerate() {
            l.strength = 0.1 + i as f32 * 0.1;
        }
        let rows = pack(&lamps, IVec2::new(0, 0), 1.0);
        let c = (CELLS / 2) * CELLS + CELLS / 2;
        let row = rows[2 + 2 * MAX_LAMPS + c];
        let mut named: Vec<u32> = row
            .iter()
            .flat_map(|v| [(*v as u32) & 1023, (*v as u32) >> 10])
            .collect();
        assert!(named.iter().all(|i| *i != 0), "eight lamps: {named:?}");
        let weakest_kept = named
            .iter()
            .map(|i| rows[2 * *i as usize + 1][0])
            .fold(f32::MAX, f32::min);
        named.sort_unstable();
        named.dedup();
        assert_eq!(named.len(), SLOTS);
        // The four dimmest of the twelve are the ones left out.
        assert!((weakest_kept - 0.5).abs() < 1e-5, "{weakest_kept}");
    }

    /// A lamp fades out before the grid's rim and is gone at it, so none comes on at once; with
    /// the setting at 0 or nothing in reach the region is all zero, and the shaders read no cell.
    #[test]
    fn lamps_fade_at_the_rim_and_an_empty_region_is_zero() {
        let far = [lamp(REACH - EDGE / 2.0, 8.0, 15.0), lamp(8.0, 8.0, 15.0)];
        let rows = pack(&far, IVec2::new(0, 0), 1.0);
        // Nearest first: the lamp by the eye, at its whole strength, then the fading one.
        assert!((rows[3][0] - 0.8).abs() < 1e-5);
        assert!(rows[5][0] > 0.05 && rows[5][0] < 0.75, "{}", rows[5][0]);
        let gone = [lamp(8.0 + REACH + 1.0, 8.0, 15.0)];
        assert!(pack(&gone, IVec2::new(0, 0), 1.0)
            .iter()
            .all(|r| *r == [0.0; 4]));
        assert!(pack(&far, IVec2::new(0, 0), 0.0)
            .iter()
            .all(|r| *r == [0.0; 4]));
    }

    /// A table reads its maps and lamps in the game's coordinates and names a line that is not
    /// one.
    #[test]
    fn a_table_reads_its_lamps_by_map() {
        let table = LampTable::parse(
            "# Goldshire\nmap 0\n-9460.5 62.25 58.0  255 193 86  2 15 0.8\n\nmap 1\n1 2 3 255 255 255 1 400 9 # wide\n",
        )
        .unwrap();
        let l = table.maps[&0].lamps[0];
        assert_eq!(l.at, wow_to_bevy([-9460.5, 62.25, 58.0]));
        assert_eq!((l.start, l.end, l.strength), (2.0, 15.0, 0.8));
        assert!((l.colour[1] - 193.0 / 255.0).abs() < 1e-6);
        let wide = table.maps[&1].lamps[0];
        // A light wider than the grid takes: smaller as a whole, and dimmer.
        assert_eq!((wide.end, wide.start), (WIDEST, 48.0 / 400.0));
        assert!((wide.strength - 4.0 * (48.0f32 / 400.0).sqrt()).abs() < 1e-5);
        assert_eq!(table.maps[&0].near(Vec2::new(l.at.x, l.at.z), 5.0).len(), 1);
        assert!(table.maps[&0]
            .near(Vec2::new(l.at.x + 300.0, l.at.z), 5.0)
            .is_empty());
        assert!(LampTable::parse("1 2 3 4 5 6 7 8 9")
            .unwrap_err()
            .contains("line 1"));
        assert!(LampTable::parse("map 0\n1 2 3")
            .unwrap_err()
            .contains("line 2"));
    }

    /// However wide a table has a lamp, its light eases out over two fifths of its reach at least.
    #[test]
    fn no_lamp_has_a_hard_rim() {
        for (start, end) in [
            (120.0, 225.0),
            (45.0, 75.0),
            (9.0, 33.0),
            (20.0, 20.0),
            (0.0, 0.0),
        ] {
            let (from, to, kept) = ranges(start, end);
            assert!(
                from <= FULLEST * to + 1e-4 && to <= WIDEST,
                "{start} {end}: {from} {to}"
            );
            assert!((to - end.max(1.0) * kept).abs() < 1e-3);
        }
        assert_eq!(
            ranges(2.0, 15.0),
            (2.0, 15.0, 1.0),
            "a street lamp stays as it is"
        );
        assert_eq!(ranges(-4.0, 16.0).0, -4.0, "lava keeps its mark");
    }

    /// A light that moves is lit by the same law as one that stands: `lamps.wesl`'s `carried` has
    /// the numbers of [`open_lamp`].
    #[test]
    fn a_carried_light_has_a_standing_ones_numbers() {
        let src = include_str!("../../../benilla-assets/src/shaders/lamps.wesl");
        let number = |name: &str| -> f32 {
            let (_, rest) = src.split_once(&format!("const {name}: f32 = ")).unwrap();
            rest.split(';').next().unwrap().parse().unwrap()
        };
        assert_eq!(number("OPEN_END"), OPEN_END);
        assert_eq!(number("OPEN_STRENGTH"), HOUSE_STRENGTH);
        assert_eq!(number("OPEN_WRAP"), Dials::default().wrap);
        assert!(src.contains("min(own.g, 0.78 * own.r), own.b < 0.6 * own.r)"));
        let ground = include_str!("../../../benilla-assets/src/shaders/terrain.wesl");
        let reach = ground.split_once("const TERRAIN_REACH: f32 = ").unwrap().1;
        let reach: f32 = reach.split(';').next().unwrap().parse().unwrap();
        assert!(OPEN_END < reach - 533.333_3 / 32.0);
    }

    /// A torch in a hall is a lamp with no table at all, and one the table has too counts once.
    #[test]
    fn a_buildings_own_lights_are_lamps() {
        for (table, lamps) in [("", 1), ("map 0\n0 0 0 255 200 100 2 15 1", 1)] {
            let mut app = App::new();
            app.insert_resource(ViewDistance {
                own: crate::view::own::OwnView {
                    lamp_light: 1.0,
                    ..crate::view::own::OwnView::classic()
                },
                ..default()
            })
            .insert_resource(CurrentMap(0))
            .insert_resource(LampTable::parse(table).unwrap())
            .init_resource::<LampRows>()
            .add_systems(Update, resolve_lamps);
            app.world_mut()
                .spawn((WorldCamera, GlobalTransform::from_xyz(1.0, 2.0, 1.0)));
            app.update();
            let before = app.world().resource::<LampRows>().generation;
            app.world_mut().spawn((
                super::super::WorldPointLight {
                    color: [1.0, 0.6, 0.2],
                    intensity: 1.0,
                    range: 48.0,
                },
                GlobalTransform::from_xyz(0.5, 0.5, 0.0),
            ));
            app.update();
            let rows = app.world().resource::<LampRows>();
            assert_eq!(rows.generation, before + 1, "{table:?}");
            let lit = (0..MAX_LAMPS)
                .filter(|i| rows.rows[2 + 2 * i][3] > 0.0)
                .count();
            assert_eq!(lit, lamps, "{table:?}");
            app.update();
            assert_eq!(app.world().resource::<LampRows>().generation, before + 1);
        }
    }

    /// A lake of lava round a torch does not put the torch out, in a cell or in the region.
    #[test]
    fn a_torch_outlasts_the_lava_round_it() {
        let lava = Lamp {
            start: -4.0,
            ..lamp(0.0, 0.0, 15.0)
        };
        let mut lamps: Vec<Lamp> = (0..900)
            .map(|i| Lamp {
                at: Vec3::new(
                    (i % 30) as f32 * 4.0 - 60.0,
                    0.0,
                    (i / 30) as f32 * 4.0 - 60.0,
                ),
                ..lava
            })
            .collect();
        let torch = Vec3::new(70.0, 5.0, 70.0);
        lamps.push(Lamp {
            strength: 0.3,
            ..lamp(torch.x, torch.z, 13.0)
        });
        let rows = pack(&lamps, IVec2::new(0, 0), 1.0);
        assert_eq!(rows[2][..3], torch.to_array(), "the torch comes first");
        let cell = |v: f32| (v / CELL).floor() as usize + CELLS / 2;
        let held = rows[2 + 2 * MAX_LAMPS + cell(torch.z) * CELLS + cell(torch.x)];
        assert_eq!(held[0] as u32 & 1023, 1, "{held:?}");
    }

    /// The region is made anew only when the eye's cell, the map or the setting moves.
    #[test]
    fn the_region_is_made_anew_only_when_its_cell_moves() {
        let mut app = App::new();
        app.insert_resource(ViewDistance {
            own: crate::view::own::OwnView {
                lamp_light: 1.0,
                ..crate::view::own::OwnView::classic()
            },
            ..default()
        })
        .insert_resource(CurrentMap(0))
        .insert_resource(LampTable::parse("map 0\n0 0 0 255 200 100 2 15 1").unwrap())
        .init_resource::<LampRows>()
        .add_systems(Update, resolve_lamps);
        let cam = app
            .world_mut()
            .spawn((WorldCamera, GlobalTransform::from_xyz(1.0, 2.0, 1.0)))
            .id();
        let generation = |app: &App| app.world().resource::<LampRows>().generation;
        app.update();
        assert_eq!(generation(&app), 1);
        assert_eq!(app.world().resource::<LampRows>().rows[0][0], 1.0);
        *app.world_mut().get_mut::<GlobalTransform>(cam).unwrap() =
            GlobalTransform::from_xyz(9.0, 2.0, 3.0);
        app.update();
        assert_eq!(generation(&app), 1, "the same cell");
        *app.world_mut().get_mut::<GlobalTransform>(cam).unwrap() =
            GlobalTransform::from_xyz(17.0, 2.0, 3.0);
        app.update();
        assert_eq!(generation(&app), 2, "the next cell");
        app.world_mut().resource_mut::<ViewDistance>().lamp_light = 0.0;
        app.update();
        assert_eq!(generation(&app), 3);
        assert!(app
            .world()
            .resource::<LampRows>()
            .rows
            .iter()
            .all(|r| *r == [0.0; 4]));
    }
}
