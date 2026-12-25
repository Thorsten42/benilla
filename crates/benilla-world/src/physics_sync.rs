//! The transform-to-physics sync over the transforms that moved.
//!
//! avian's own `transform_to_position` walks every body and collider each physics tick, takes its
//! `GlobalTransform` apart into scale, rotation and translation, and compares the two with its
//! `Position` and `Rotation`. This world is static colliders by the thousand and a handful of
//! movers, so that walk is spent on bodies whose transform has not changed since it last ran.
//! [`moved_transforms_to_position`] is the same sync behind a `Changed<GlobalTransform>` filter.
//!
//! The two agree wherever a `Position` only ever differs from its `GlobalTransform` after one of
//! them changed, which holds here: a mover that writes `Position` writes its `Transform` with it
//! (`transport::write_deck_pose`), and avian's collider hook writes the `GlobalTransform` of a body
//! it initialises, so a collider attached to a long-standing entity is visited on the next tick.

use avian3d::prelude::*;
use avian3d::schedule::LastPhysicsTick;
use bevy::ecs::change_detection::{DetectChanges, Tick};
use bevy::ecs::system::SystemChangeTick;
use bevy::prelude::*;

/// Copies each moved `GlobalTransform` to its `Position` and `Rotation`, as avian's
/// `transform_to_position` does for every body: a `Position` or `Rotation` written since the last
/// physics step stands, and a difference under avian's tolerances is left alone.
pub(crate) fn moved_transforms_to_position(
    mut moved: Query<(&GlobalTransform, &mut Position, &mut Rotation), Changed<GlobalTransform>>,
    length_unit: Res<PhysicsLengthUnit>,
    last_physics_tick: Res<LastPhysicsTick>,
    system_tick: SystemChangeTick,
) {
    // avian's own first-tick rule: both ticks start at 0, and the system's must be the larger.
    let this_run = if last_physics_tick.0.get() == 0 {
        Tick::new(1)
    } else {
        system_tick.this_run()
    };
    // avian's tolerances: 0.01 mm at its length unit, and a tenth of a degree.
    let distance_tolerance = length_unit.0 * 1e-5;
    let rotation_tolerance = 0.1_f32.to_radians();
    let written_since_step = |added: bool, changed: bool, at: Tick| {
        !added && changed && at.is_newer_than(last_physics_tick.0, this_run)
    };
    for (global, mut position, mut rotation) in &mut moved {
        let transform = global.compute_transform();
        let held = written_since_step(
            position.is_added(),
            position.is_changed(),
            position.last_changed(),
        );
        if !held
            && !position
                .0
                .abs_diff_eq(transform.translation, distance_tolerance)
        {
            position.0 = transform.translation;
        }
        let turned = Rotation::from(transform.rotation);
        let held = written_since_step(
            rotation.is_added(),
            rotation.is_changed(),
            rotation.last_changed(),
        );
        if !held && rotation.angle_between(turned).abs() > rotation_tolerance {
            *rotation = turned;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::SystemId;

    /// A world with the sync registered, so its change window runs from one call to the next as
    /// it does in the schedule, and a physics step that has just ended.
    fn world() -> (World, SystemId) {
        let mut world = World::new();
        world.insert_resource(PhysicsLengthUnit(1.0));
        world.insert_resource(LastPhysicsTick::default());
        let sync = world.register_system(moved_transforms_to_position);
        (world, sync)
    }

    fn body(world: &mut World, at: Vec3) -> Entity {
        world
            .spawn((
                GlobalTransform::from_translation(at),
                Position(at),
                Rotation::default(),
            ))
            .id()
    }

    /// The physics step ends: what is written from here on is newer than it.
    fn step_ends(world: &mut World) {
        let now = world.change_tick();
        world.resource_mut::<LastPhysicsTick>().0 = now;
        world.increment_change_tick();
    }

    #[test]
    fn a_moved_transform_takes_its_position_and_rotation_along() {
        let (mut world, sync) = world();
        let e = body(&mut world, Vec3::new(1.0, 2.0, 3.0));
        world.run_system(sync).unwrap();
        step_ends(&mut world);

        let turned = Quat::from_rotation_y(1.0);
        *world.get_mut::<GlobalTransform>(e).unwrap() =
            GlobalTransform::from(Transform::from_xyz(4.0, 5.0, 6.0).with_rotation(turned));
        world.increment_change_tick();
        world.run_system(sync).unwrap();
        assert_eq!(
            world.get::<Position>(e).unwrap().0,
            Vec3::new(4.0, 5.0, 6.0)
        );
        assert!(world.get::<Rotation>(e).unwrap().0.angle_between(turned) < 1e-4);
    }

    /// A mover that wrote `Position` since the last step keeps it, though its transform moved
    /// elsewhere: avian's rule, by which a deck's pose written this frame is not undone.
    #[test]
    fn a_position_written_since_the_step_stands() {
        let (mut world, sync) = world();
        let e = body(&mut world, Vec3::ZERO);
        world.run_system(sync).unwrap();
        step_ends(&mut world);

        *world.get_mut::<GlobalTransform>(e).unwrap() =
            GlobalTransform::from_translation(Vec3::new(9.0, 0.0, 0.0));
        world.get_mut::<Position>(e).unwrap().0 = Vec3::new(7.0, 0.0, 0.0);
        world.increment_change_tick();
        world.run_system(sync).unwrap();
        assert_eq!(
            world.get::<Position>(e).unwrap().0,
            Vec3::new(7.0, 0.0, 0.0)
        );
    }

    /// A body whose transform did not move is not visited: its `Position` is not read against
    /// its transform again. Shown by a `Position` set apart with no change flag, which avian's
    /// walk over every body would pull back.
    #[test]
    fn a_standing_transform_is_not_visited() {
        let (mut world, sync) = world();
        let e = body(&mut world, Vec3::ZERO);
        world.run_system(sync).unwrap();
        step_ends(&mut world);

        world
            .get_mut::<Position>(e)
            .unwrap()
            .bypass_change_detection()
            .0 = Vec3::new(3.0, 0.0, 0.0);
        world.increment_change_tick();
        world.run_system(sync).unwrap();
        assert_eq!(
            world.get::<Position>(e).unwrap().0,
            Vec3::new(3.0, 0.0, 0.0)
        );
    }

    /// A difference under avian's tolerance writes nothing, so a propagated transform that lands
    /// a float's width off does not mark every collider moved.
    #[test]
    fn a_move_under_the_tolerance_marks_nothing() {
        let (mut world, sync) = world();
        let e = body(&mut world, Vec3::new(100.0, 0.0, 0.0));
        world.run_system(sync).unwrap();
        step_ends(&mut world);
        let before = world
            .entity(e)
            .get_ref::<Position>()
            .unwrap()
            .last_changed();

        *world.get_mut::<GlobalTransform>(e).unwrap() =
            GlobalTransform::from_translation(Vec3::new(100.000_001, 0.0, 0.0));
        world.increment_change_tick();
        world.run_system(sync).unwrap();
        let after = world
            .entity(e)
            .get_ref::<Position>()
            .unwrap()
            .last_changed();
        assert_eq!(before, after);
    }
}
