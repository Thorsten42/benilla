//! The host half of ClassicAPI's `UnitInLineOfSight`
//! ([`benilla_ui::script::pfui_host::line_of_sight`]): at the call ([`LineOfSightLive`]), and,
//! for a VM with no host lent, every 100 ms for each unit it asked about lately (none asked, no
//! ray): one segment from the player to the unit, false past 150 yards and true within 0.05
//! (ClassicAPI's guards), each end raised by its own unit's collision
//! height ([`CollisionHeight`], the reference's `CMovement+0xb4`, as ClassicAPI reads it),
//! traced through the world's line-of-sight geometry ([`WorldCollision::clear_line`]).
//!
//! [`WorldCollision::clear_line`]: benilla_world::collision::WorldCollision::clear_line
//! [`CollisionHeight`]: crate::entities::CollisionHeight

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use benilla_protocol::messages::ObjectType;
use benilla_ui::script::pfui_host::line_of_sight::{self, LineOfSightQuery};
use benilla_ui::script::UiScript;
use benilla_world::collision::WorldCollision;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

const UPDATE_DELAY: Duration = Duration::from_millis(100);
/// ClassicAPI's `kMaxTraceYards`: past it a unit reads as blocked.
const MAX_TRACE: f32 = 150.0;
/// ClassicAPI's `kSamePointYards`: ends this close are clear without a trace.
const SAME_POINT: f32 = 0.05;

/// ClassicAPI's `SegmentClear`: the eye-to-eye segment, blocked past [`MAX_TRACE`], clear within
/// [`SAME_POINT`], else as the world's line-of-sight geometry answers.
fn segment_clear(collision: &WorldCollision, from: Vec3, to: Vec3) -> bool {
    let distance = from.distance(to);
    if distance > MAX_TRACE {
        return false;
    }
    distance <= SAME_POINT || collision.clear_line(from, to)
}

/// A unit's eye: its position raised by its collision height (ClassicAPI's `EyeHeight`, 0 with
/// none).
fn eye(place: &Transform, height: Option<&crate::entities::CollisionHeight>) -> Vec3 {
    place.translation + Vec3::Y * height.copied().unwrap_or_default().0
}

pub(crate) fn is_unit(store: &crate::net::ObjectStore) -> bool {
    matches!(
        store.0.object_type(),
        Some(ObjectType::Unit | ObjectType::Player)
    )
}

/// The live half: [`LineOfSightQuery`] traced at the call, as ClassicAPI's `InSight` does.
#[derive(SystemParam)]
pub(crate) struct LineOfSightLive<'w, 's> {
    index: Res<'w, crate::net::GuidIndex>,
    me: Query<'w, 's, Entity, With<crate::net::SelfPlayer>>,
    units: Query<
        'w,
        's,
        (
            &'static crate::net::ObjectStore,
            &'static Transform,
            Option<&'static crate::entities::CollisionHeight>,
        ),
    >,
    collision: WorldCollision<'w, 's>,
}

impl LineOfSightLive<'_, '_> {
    fn in_sight(&self, guid: u64) -> Option<bool> {
        let me = self.me.single().ok()?;
        let unit = *self.index.0.get(&guid)?;
        let (me_store, me_place, me_height) = self.units.get(me).ok()?;
        let (store, place, height) = self.units.get(unit).ok()?;
        if !is_unit(me_store) || !is_unit(store) {
            return None;
        }
        if unit == me {
            return Some(true);
        }
        Some(segment_clear(
            &self.collision,
            eye(me_place, me_height),
            eye(place, height),
        ))
    }
}

impl crate::script_calls::live::LiveFamily for LineOfSightLive<'_, '_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|q: &LineOfSightQuery| Some(self.in_sight(q.0)))
    }
}

pub(super) fn register(app: &mut App) {
    app.add_systems(
        Update,
        // Behind the soft-target feed, which reads the same poses and collision after the movers.
        trace
            .in_set(super::InputSnapshots)
            .after(super::soft_target::SoftTargetFeed)
            .run_if(crate::ui_script::ingame_ui_up),
    );
}

#[allow(clippy::type_complexity)] // a Bevy system's inputs
fn trace(
    script: Option<NonSend<UiScript>>,
    mut last: Local<Option<Instant>>,
    me: Query<
        (
            &crate::net::Guid,
            &Transform,
            Option<&crate::entities::CollisionHeight>,
        ),
        With<crate::net::SelfPlayer>,
    >,
    units: Query<(
        &crate::net::Guid,
        &crate::net::ObjectStore,
        &Transform,
        Option<&crate::entities::CollisionHeight>,
    )>,
    collision: WorldCollision,
) {
    let Some(script) = script else { return };
    let now = Instant::now();
    if last.is_some_and(|at| now.duration_since(at) < UPDATE_DELAY) {
        return;
    }
    *last = Some(now);
    // Only the units the VM asked about lately: nothing asked, no ray.
    let wanted: HashSet<u64> = line_of_sight::wanted(script.lua()).into_iter().collect();
    let Some((me_guid, me_place, me_height)) = me.single().ok().filter(|_| !wanted.is_empty())
    else {
        line_of_sight::set(script.lua(), HashMap::new());
        return;
    };
    let from = eye(me_place, me_height);
    let mut clear = HashMap::new();
    for (guid, store, place, collision_height) in &units {
        if !wanted.contains(&guid.0) || guid.0 == me_guid.0 || !is_unit(store) {
            continue;
        }
        let to = eye(place, collision_height);
        clear.insert(guid.0, segment_clear(&collision, from, to));
    }
    line_of_sight::set(script.lua(), clear);
}
