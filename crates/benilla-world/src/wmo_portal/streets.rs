//! tortoise: a city's streets seen over its walls ([`super::SeedFixes::streets`]).
//!
//! With the camera outside, the reference draws a building's `0x8` groups, what their doorways
//! show and the groups flagged `0x10000` (`0x6b3dd0`). A city's open streets carry `0x40` alone.
//! From the air over Stormwind's gate that leaves the roofs and trees flagged for it standing over
//! bare ground, in 1.12.1 itself, where its fog and its flight paths mostly hide it. The long view
//! shows it on every flight, and its far copy of the same city has the streets
//! (`benilla_farview::baker`), so they went missing on the way in.

use super::{group_aabb, room_ceiling, EXTERIOR, EXTERIOR_LIT};
use benilla_assets::{WmoGroupNav, WmoModel};
use bevy::camera::primitives::Frustum;
use bevy::math::{Affine3A, Mat4};

/// Whether a group is an open street: lit as outdoors, and not of the outer shell.
pub(super) fn is_street(nav: &WmoGroupNav) -> bool {
    nav.flags & (EXTERIOR | EXTERIOR_LIT) == EXTERIOR_LIT
}

/// Whether an eye at this height (model space) looks over the walls: three in four of the
/// building's streets end below it. Stormwind's do from about 30 yd over the trade district on; from
/// the road to its gate the walls hide them all, and they cost nothing there.
pub(super) fn over_the_walls(model: &WmoModel, eye_z: f32) -> bool {
    let (mut streets, mut below) = (0, 0);
    for (group, _) in (model.group_nav.iter().enumerate()).filter(|(_, n)| is_street(n)) {
        streets += 1;
        below += usize::from(eye_z > room_ceiling(model, group));
    }
    streets > 0 && 4 * below >= 3 * streets
}

/// The open streets the picture holds, by their boxes.
pub(super) fn in_view<'a>(
    model: &'a WmoModel,
    clip_from_world: &Mat4,
    world_from_local: &'a Affine3A,
) -> impl Iterator<Item = usize> + 'a {
    let frustum = Frustum(bevy::shape::ViewFrustum::from_clip_from_world(
        clip_from_world,
    ));
    (model.group_nav.iter().enumerate())
        .filter(|(_, n)| is_street(n))
        .filter(move |(_, n)| frustum.intersects_obb(&group_aabb(n), world_from_local, true, true))
        .map(|(group, _)| group)
}
