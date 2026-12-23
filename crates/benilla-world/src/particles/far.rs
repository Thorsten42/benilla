//! tortoise: the effects of a far view's landmarks ([`crate::far_view`]): a mountain's fire and
//! smoke, the lightning over the Blasted Lands. They are the model's own emitters on an animation
//! host of their own, with the gate turned round: they run where the detailed model's end.
//!
//! Deviation (tortoise, the `horizonDistance` CVar): the reference draws no effect past `farclip`,
//! because its horizon is an outline alone.

use benilla_farview::landmark::LEAST_MODEL_HEIGHT;
use benilla_formats::{ParamsNow, ParticleEmitterDef};
use bevy::prelude::*;

use super::sim::{birth, integrate_particle, StepEnv};
use super::{next_u32, rand01, EmitterFade, Particle, MAX_PARTICLES};

/// The step in which a particle is carried to its age, seconds: the longest frame the sim takes.
const STEP: f32 = 0.1;

impl EmitterFade {
    /// The gate of a landmark's far effects: in the frame where any of its ball lies past the wall.
    pub(crate) fn past_the_wall(radius: f32, center: Vec3) -> Self {
        Self {
            past_wall: true,
            ..Self::sphere(radius, center)
        }
    }

    /// Whether the effect shows as one that has long been burning when it first runs. A landmark's
    /// does on both sides of the wall: it stood in the far view all the while, and a detailed
    /// fire that starts from nothing would put it out where the wall passes. `horizon` is how far
    /// the far view is asked to reach, 0 for none.
    pub(super) fn opens_full(&self, horizon: f32) -> bool {
        let landmark = self.instance.is_none() && self.radius >= LEAST_MODEL_HEIGHT / 2.0;
        self.past_wall || (horizon > 0.0 && landmark)
    }
}

/// Fills an emitter's pool with what it holds once it has poured `rate` particles a second for a
/// whole lifespan: births spread evenly over that time, each carried to its age. A burst fills
/// itself, and one that throws models or sets its particles on the ground starts as it always does.
pub(super) fn fill(
    def: &ParticleEmitterDef,
    now: &ParamsNow,
    rate: f32,
    emit_place: &Transform,
    env: &StepEnv,
    rng: &mut u32,
    particles: &mut Vec<Particle>,
) {
    if def.burst() || def.geometry_model.is_some() || def.ground_snap() {
        return;
    }
    let births = ((rate * now.lifespan) as usize).min(MAX_PARTICLES);
    // The emitter has not moved yet.
    let step = StepEnv {
        dt: STEP,
        follow: Vec3::ZERO,
        ..*env
    };
    for i in 0..births {
        // The oldest first, the order a pour leaves them in.
        let age = now.lifespan * (1.0 - (i as f32 + rand01(rng)) / births as f32);
        let (pos, vel) = birth(def, now, emit_place, rng);
        let mut p = Particle {
            pos,
            vel,
            age: 0.0,
            life: now.lifespan,
            phase: next_u32(rng),
            fresh: true,
            quat: Quat::IDENTITY,
            angvel: Vec3::ZERO,
        };
        let whole = (age / STEP) as u32;
        let rest = StepEnv {
            dt: age - whole as f32 * STEP,
            ..step
        };
        if (0..whole).all(|_| integrate_particle(&mut p, &step))
            && integrate_particle(&mut p, &rest)
        {
            particles.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::plain_def;
    use super::*;

    fn at_rest(def: &ParticleEmitterDef, gravity: f32) -> StepEnv {
        StepEnv {
            dt: 1.0 / 60.0,
            gravity,
            drag: def.drag,
            anchored: !def.model_space(),
            kill_origin: None,
            follow: Vec3::ZERO,
        }
    }

    fn filled(def: &ParticleEmitterDef, now: &ParamsNow, rate: f32) -> Vec<Particle> {
        let (mut rng, mut pool) = (7, Vec::new());
        let env = at_rest(def, now.gravity);
        fill(
            def,
            now,
            rate,
            &Transform::IDENTITY,
            &env,
            &mut rng,
            &mut pool,
        );
        pool
    }

    /// What a fountain has in the air: `rate · lifespan` particles of every age, the oldest first,
    /// each where its flight has brought it by then.
    #[test]
    fn a_filled_pool_is_one_that_has_long_been_pouring() {
        let def = plain_def();
        let now = ParamsNow {
            emission_speed: 10.0,
            vertical_range: 0.0,
            gravity: 4.0,
            lifespan: 5.0,
            area_length: 0.0,
            area_width: 0.0,
            ..crate::testing::particle_params_now()
        };
        let pool = filled(&def, &now, 20.0);
        assert!((99..=100).contains(&pool.len()), "{}", pool.len());
        let base = benilla_assets::coords::wow_to_bevy(def.position);
        for (i, p) in pool.iter().enumerate() {
            assert!((0.0..5.0).contains(&p.age) && p.life == 5.0);
            assert!(i == 0 || p.age < pool[i - 1].age, "oldest first");
            // Straight up at 10 yd/s under 4 yd/s².
            let up = base.y + 10.0 * p.age - 2.0 * p.age * p.age;
            assert!((p.pos.y - up).abs() < 0.02, "{} {up}", p.pos.y);
            assert!((p.pos.x - base.x).abs() < 1e-3 && (p.pos.z - base.z).abs() < 1e-3);
            assert!(!p.fresh);
        }
        // Every fifth of the lifespan holds about a fifth of them.
        for fifth in 0..5 {
            let of = |p: &&Particle| p.age as usize == fifth;
            assert!(
                (18..=22).contains(&pool.iter().filter(of).count()),
                "{fifth}"
            );
        }
    }

    /// A pool never holds more than the cap, and an emitter that is off or has no lifespan stays
    /// empty.
    #[test]
    fn a_filled_pool_keeps_within_its_bounds() {
        let def = plain_def();
        let now = crate::testing::particle_params_now();
        assert!(filled(&def, &now, 1.0e6).len() <= MAX_PARTICLES);
        assert!(filled(&def, &now, 0.0).is_empty());
        let dead = ParamsNow {
            lifespan: 0.0,
            ..now
        };
        assert!(filled(&def, &dead, 50.0).is_empty());
    }

    /// A burst's puff comes with its rising edge, and a birth that asks the ground where it lands
    /// must be asked for by the sim.
    #[test]
    fn a_burst_and_a_ground_snapped_emitter_start_as_they_always_do() {
        let now = crate::testing::particle_params_now();
        for flags in [0x8000, 0x2000] {
            let def = ParticleEmitterDef {
                flags,
                ..plain_def()
            };
            assert!(filled(&def, &now, 50.0).is_empty(), "{flags:#x}");
        }
    }

    /// The detailed model's gate and the far one's hand over at the wall: the far one ends where
    /// the whole ball is before it, and only a ball across the wall is in both.
    #[test]
    fn the_far_gate_opens_where_the_near_one_ends() {
        let ahead = |d: f32| Vec3::new(0.0, 0.0, -d);
        let drawn =
            |f: EmitterFade| f.in_draw_set(Vec3::ZERO, Vec3::NEG_Z, 777.0, 1.0, true, true, true);
        for (d, near, far) in [
            (400.0, true, false),
            (676.0, true, false),
            (700.0, true, true),
            (860.0, true, true),
            (900.0, false, true),
            (5000.0, false, true),
        ] {
            assert_eq!(drawn(EmitterFade::sphere(100.0, ahead(d))), near, "{d}");
            assert_eq!(
                drawn(EmitterFade::past_the_wall(100.0, ahead(d))),
                far,
                "{d}"
            );
        }
        // A model without a box is never judged by its place.
        assert!(drawn(EmitterFade::past_the_wall(f32::INFINITY, Vec3::ZERO)));
        // Out of the picture, or behind a wall the camera's room has no window in, it rests.
        let far = EmitterFade::past_the_wall(100.0, ahead(5000.0));
        let judged = |seen, outside| {
            far.in_draw_set(Vec3::ZERO, Vec3::NEG_Z, 777.0, 1.0, seen, outside, true)
        };
        assert!(judged(true, true) && !judged(false, true) && !judged(true, false));
    }

    /// Only a far view makes a detailed fire start full, and only a landmark's.
    #[test]
    fn a_landmarks_effects_open_full_with_a_far_view() {
        let giant = EmitterFade::sphere(80.0, Vec3::ZERO);
        assert!(giant.opens_full(6000.0) && !giant.opens_full(0.0));
        assert!(!EmitterFade::sphere(20.0, Vec3::ZERO).opens_full(6000.0));
        let furniture = EmitterFade {
            instance: Entity::from_raw_u32(3),
            ..giant
        };
        assert!(!furniture.opens_full(6000.0));
        assert!(EmitterFade::past_the_wall(20.0, Vec3::ZERO).opens_full(6000.0));
    }
}
