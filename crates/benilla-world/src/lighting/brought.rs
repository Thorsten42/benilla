//! tortoise: the lamps that models, buildings and lava bring by themselves, under `lampLight`:
//! every light that stands still is one lamp of the grid ([`super::lamps`]) and counts once. The
//! light pack gathers them ([`Brought::gather`]) and then marks the packed lights that are lamps
//! now ([`Brought::mark`]), so that no shader adds them a second time.
//!
//! Deviation (tortoise, `lampLight` above 0): the reference lights a draw by its three nearest
//! lights, and the ground by the three nearest a chunk's middle. Round a camp of ten torches two
//! neighbouring chunks take different ones, and their common edge cuts the light in a straight
//! line; a lamp of the grid lights every pixel in its reach, whatever chunk it lies in.

use bevy::platform::collections::HashMap;
use bevy::prelude::*;

use super::flames::{flame_lamps, Flame};
use super::global_light::{commit_raw, LightRooms, WorldPointLight};
use super::lamps::{house_lamp, open_lamp, Lamp, CELL, GATHERED};

/// How long a light that something carries has to keep its place to stand, seconds, and the yards
/// it may sway while it does: a brazier the server set stands, and so does the torch of a guard at
/// his post; one in a walking hand does not.
const STILL: f64 = 0.5;
const SWAY: f32 = 0.25;

/// One of the models' own lights as the gathering reads it.
pub(super) type OwnLight = (
    Entity,
    &'static WorldPointLight,
    &'static GlobalTransform,
    Option<&'static LightRooms>,
    Has<ChildOf>,
);

/// A light something carries: where it was last seen to move to and when, and when it was last
/// seen at all.
#[derive(Clone, Copy)]
struct Carried {
    at: Vec3,
    since: f64,
    seen: f64,
}

/// The gathered lamps, kept while nothing round the eye moves.
#[derive(Default)]
pub(super) struct Brought {
    carried: HashMap<Entity, Carried>,
    /// What `lamps` was made of ([`stamp`]); `None` before the first.
    made_of: Option<u64>,
    lamps: Vec<Lamp>,
    /// The places of the packed lights that are lamps, by their bits, and the range each is packed
    /// with from now on.
    ranges: HashMap<[u32; 3], f32>,
    /// The lights in the open that move, this frame: where, and their colour.
    moving: Vec<(Vec3, [f32; 3])>,
}

/// One number more in a running stamp; the order counts.
fn stamp(so_far: u64, value: u64) -> u64 {
    (so_far ^ value)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .rotate_left(27)
}

fn bits(at: Vec3) -> [u32; 3] {
    at.to_array().map(f32::to_bits)
}

impl Brought {
    /// The lamps round `eye` at the moment `now`: the buildings' own lights and the standing ones
    /// in the open from `lights`, the `flames` whose models carry no light, and what `lava` gives
    /// (asked for only when they are made anew; `sheets` counts the land's sheets of liquid).
    pub(super) fn gather<'a>(
        &mut self,
        eye: Vec3,
        now: f64,
        lights: impl Iterator<
            Item = (
                Entity,
                &'a WorldPointLight,
                &'a GlobalTransform,
                Option<&'a LightRooms>,
                bool,
            ),
        >,
        flames: impl Iterator<Item = (Entity, &'a Flame, &'a GlobalTransform)>,
        (sheets, lava): (usize, impl FnOnce() -> Vec<Lamp>),
    ) -> &[Lamp] {
        let near =
            |at: Vec3| Vec2::new(at.x - eye.x, at.z - eye.z).length_squared() < GATHERED * GATHERED;
        let cell = (Vec2::new(eye.x, eye.z) / CELL).floor().as_ivec2();
        let mut made_of = stamp(
            sheets as u64,
            (cell.x as u32 as u64) << 32 | cell.y as u32 as u64,
        );
        self.ranges.clear();
        self.moving.clear();
        // Where each standing light hangs, its colour, and whether a room has it.
        let mut standing: Vec<(Vec3, [f32; 3], bool)> = Vec::new();
        for (entity, light, place, rooms, carried) in lights {
            let at = place.translation();
            if !near(at) {
                continue;
            }
            let s = light.intensity / (4.0 * std::f32::consts::PI);
            let colour = commit_raw(light.color.map(|c| c * s));
            let stands = if carried && rooms.is_none() {
                self.stands(entity, at, now)
            } else {
                Some(at)
            };
            let Some(stands) = stands else {
                self.moving.push((at, colour));
                continue;
            };
            made_of = stamp(made_of, entity.to_bits());
            for b in bits(stands) {
                made_of = stamp(made_of, u64::from(b));
            }
            standing.push((stands, colour, rooms.is_some()));
            // A room's light still lights its walls' corners, as the reference has it; the sign
            // tells the ground alone that it is a lamp. One in the open reaches no corner.
            let range = if rooms.is_some() { -light.range } else { 0.0 };
            self.ranges.insert(bits(at), range);
        }
        if self.carried.len() > 256 {
            self.carried.retain(|_, c| now - c.seen < 5.0);
        }
        // Every flame of the loaded world comes by here each frame: one far off costs its distance
        // alone, and a near one is taken apart only when the lamps are made anew.
        let flames: Vec<(&GlobalTransform, Flame)> = flames
            .filter(|(_, _, place)| near(place.translation()))
            .map(|(entity, flame, place)| {
                made_of = stamp(made_of, entity.to_bits());
                (place, *flame)
            })
            .collect();
        if self.made_of != Some(made_of) {
            self.made_of = Some(made_of);
            self.lamps.clear();
            self.lamps
                .extend(standing.iter().filter_map(|(at, colour, room)| {
                    if *room {
                        house_lamp(*at, *colour)
                    } else {
                        open_lamp(*at, *colour)
                    }
                }));
            let lit: Vec<Vec3> = standing.iter().map(|(at, ..)| *at).collect();
            let flames = flames.into_iter().map(|(place, flame)| {
                let (scale, _, at) = place.to_scale_rotation_translation();
                (at, scale.max_element(), flame)
            });
            flame_lamps(flames, &lit, &mut self.lamps);
            self.lamps.extend(lava());
        }
        &self.lamps
    }

    /// Where the light `entity` stands if it has kept its place long enough, `at` being where it
    /// is now.
    fn stands(&mut self, entity: Entity, at: Vec3, now: f64) -> Option<Vec3> {
        let own = self.carried.entry(entity).or_insert(Carried {
            at,
            since: now,
            seen: now,
        });
        if own.at.distance_squared(at) > SWAY * SWAY {
            (own.at, own.since) = (at, now);
        }
        own.seen = now;
        (now - own.since >= STILL).then_some(own.at)
    }

    /// The lights in the open that move, where and what colour: no lamps of the grid.
    pub(super) fn moving(&self) -> &[(Vec3, [f32; 3])] {
        &self.moving
    }

    /// Marks the packed lights that are lamps (two rows a light in `points`, the first its place
    /// and its range): a range below 0 is a room's, which the ground leaves out, and 0 one in the
    /// open, which every draw leaves out.
    pub(super) fn mark(&self, points: &mut [[f32; 4]]) {
        if self.ranges.is_empty() {
            return;
        }
        for pair in points.as_chunks_mut::<2>().0 {
            let [x, y, z, _] = pair[0];
            if let Some(range) = self.ranges.get(&bits(Vec3::new(x, y, z))) {
                pair[0][3] = *range;
            }
        }
    }

    /// With the setting at 0 nothing is kept.
    pub(super) fn forget(&mut self) {
        if self.made_of.is_some() || !self.ranges.is_empty() {
            *self = Self::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WARM: WorldPointLight = WorldPointLight {
        color: [1.4, 0.87, 0.4],
        intensity: 4.0 * std::f32::consts::PI,
        range: 48.0,
    };

    type Row<'a> = (
        Entity,
        &'a WorldPointLight,
        &'a GlobalTransform,
        Option<&'a LightRooms>,
        bool,
    );

    fn gather(own: &mut Brought, now: f64, lights: &[Row]) -> usize {
        let no_flames = std::iter::empty::<(Entity, &Flame, &GlobalTransform)>();
        own.gather(
            Vec3::ZERO,
            now,
            lights.iter().copied(),
            no_flames,
            (0, Vec::new),
        )
        .len()
    }

    /// A placed torch is a lamp from the first moment; a carried one once it has stood for half a
    /// second, and no longer than that; and a packed light that is a lamp is marked as one.
    #[test]
    fn a_light_is_a_lamp_while_it_stands() {
        let (a, b) = (
            Entity::from_raw_u32(1).unwrap(),
            Entity::from_raw_u32(2).unwrap(),
        );
        let (here, there) = (
            GlobalTransform::from_xyz(5.0, 2.0, 1.0),
            GlobalTransform::from_xyz(9.0, 2.0, 1.0),
        );
        let moved = GlobalTransform::from_xyz(10.0, 2.0, 1.0);
        let swayed = GlobalTransform::from_xyz(9.1, 2.0, 1.0);
        let mut own = Brought::default();
        let placed: Row = (a, &WARM, &here, None, false);
        assert_eq!(
            gather(&mut own, 0.0, &[placed, (b, &WARM, &there, None, true)]),
            1
        );
        assert_eq!(own.moving().len(), 1);
        assert_eq!(
            gather(&mut own, 0.4, &[placed, (b, &WARM, &swayed, None, true)]),
            1
        );
        assert_eq!(
            gather(&mut own, 0.6, &[placed, (b, &WARM, &swayed, None, true)]),
            2
        );
        assert!(own.moving().is_empty());
        // The lamp keeps the place it stood at; the packed light is known by where it is.
        assert_eq!(own.lamps[1].at, there.translation());
        let mut points = [
            [5.0, 2.0, 1.0, 48.0],
            [1.4, 0.87, 0.4, 0.0],
            [9.1, 2.0, 1.0, 48.0],
            [1.4, 0.87, 0.4, 0.0],
            [70.0, 2.0, 1.0, 48.0],
            [1.4, 0.87, 0.4, 0.0],
        ];
        own.mark(&mut points);
        assert_eq!([points[0][3], points[2][3], points[4][3]], [0.0, 0.0, 48.0]);
        assert_eq!(
            gather(&mut own, 0.7, &[placed, (b, &WARM, &moved, None, true)]),
            1
        );
        assert_eq!(own.moving(), &[(moved.translation(), [1.4, 0.87, 0.4])]);
    }

    /// The lamps are made anew only when something round the eye has changed.
    #[test]
    fn a_still_world_gathers_its_lamps_once() {
        let a = Entity::from_raw_u32(1).unwrap();
        let here = GlobalTransform::from_xyz(5.0, 2.0, 1.0);
        let mut own = Brought::default();
        let asked = std::cell::Cell::new(0);
        let run = |own: &mut Brought, eye: Vec3, sheets: usize| {
            let lava = || {
                asked.set(asked.get() + 1);
                Vec::new()
            };
            let no_flames = std::iter::empty::<(Entity, &Flame, &GlobalTransform)>();
            let lights: [Row; 1] = [(a, &WARM, &here, None, false)];
            own.gather(eye, 0.0, lights.into_iter(), no_flames, (sheets, lava));
            asked.get()
        };
        assert_eq!(run(&mut own, Vec3::ZERO, 0), 1);
        assert_eq!(
            run(&mut own, Vec3::new(3.0, 9.0, 3.0), 0),
            1,
            "the same square"
        );
        assert_eq!(
            run(&mut own, Vec3::new(3.0, 9.0, 3.0), 4),
            2,
            "lava came into reach"
        );
        assert_eq!(
            run(&mut own, Vec3::new(40.0, 9.0, 3.0), 4),
            3,
            "the next square"
        );
    }
}
