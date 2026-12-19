//! Where ClassicAPI's soft-target icons stand (`target/SoftTargetIcon.cpp`'s `Show` and
//! `WorldPoint`), placed for the layer's draw pass (`soft_target_icons.lua`) once a frame, after
//! this frame's nameplates are seated:
//!
//! - a unit with a nameplate: 1.12's plate point, the overhead anchor raised 2/3 yd and projected
//!   (`GetNamePlateScreenPos` `0x60f7f0`);
//! - any other unit: its name position, raised by the name block and one name scale while the name
//!   shows (`0x6c7071`/`0x6c70d8`), no place at all on a living unit holding a raid marker (the
//!   marker stands there);
//! - a game object: its base raised 1.25 x scale x box height (`GetNamePosition` with no
//!   attachment).
//!
//! A point the projector rejects (behind the camera, off the world frame) has no place, and the
//! icon hides.
// Deviation: the place is read a frame before the pass draws it (the soft driver's next feed hands
// it to the VM), where the DLL reads in the tick that shows it the frame after; both lag the world
// by one frame. A game object whose model has
// not loaded stands 2 yd high, where the DLL's has no model and no place.

use bevy::prelude::*;

use benilla_protocol::messages::ObjectType;
use benilla_ui::script::pfui_host::soft_targets::IconPlace;

use crate::entities::{overhead_anchor, BoneAttach, OverheadFallback};
use crate::nameplates::{height_scale, Nameplates};
use crate::net::{GuidIndex, ObjectStore};
use crate::vplates::VPlates;
use benilla_world::view::WorldCamera;

/// The plate point's lift over the overhead anchor (`[0x80abfc]`).
const PLATE_LIFT: f32 = 2.0 / 3.0;
/// A game object's name height factor over its box (`GetNamePosition`'s no-attachment rule).
const NAME_HEIGHT_FACTOR: f32 = 1.25;
/// A game object's box height until its model loads.
const GAME_OBJECT_BOX_HEIGHT: f32 = 2.0;

#[allow(clippy::too_many_arguments, clippy::type_complexity)] // a Bevy system's inputs
pub(super) fn place_icons(
    view: Res<super::SoftView>,
    index: Option<Res<GuidIndex>>,
    vplates: Res<VPlates>,
    names: Res<Nameplates>,
    mut named: ResMut<crate::nameplates::SoftNamed>,
    group: Option<Res<crate::ui_party::GroupState>>,
    templates: Option<Res<crate::go_templates::GameObjectTemplates>>,
    camera: Query<(&Camera, &Transform), With<WorldCamera>>,
    objects: Query<(&Transform, &ObjectStore), Without<WorldCamera>>,
    anchor_q: (
        Query<&BoneAttach>,
        Query<&benilla_world::rig_anim::RigPose>,
        Query<&OverheadFallback>,
        Query<&GlobalTransform>,
        Query<(), With<crate::entities::mount::MountChild>>,
    ),
) {
    let picks = view.picks();
    let mut places = [None; 3];
    // `SoftTargetName.cpp`: the soft units take the target's name rule, from the next scene on.
    named.0.clear();
    // `SoftTargetTooltip.cpp`'s `Floating`: the soft interact object's tooltip follows the cursor
    // when it is a GENERIC game object whose template sets the floating field, as the hover's.
    let floats = picks
        .and_then(|p| p.interact)
        .zip(index.as_deref())
        .and_then(|(guid, index)| index.0.get(&guid))
        .and_then(|&entity| objects.get(entity).ok())
        .is_some_and(|(_, store)| {
            store.0.gameobject_type_id() == crate::target::GO_TYPE_GENERIC
                && templates
                    .as_deref()
                    .and_then(|t| t.of(&store.0))
                    .is_some_and(|t| t.floating_tooltip)
        });
    if let (Some(picks), Some(index)) = (picks, index.as_deref()) {
        for guid in [picks.enemy, picks.friend, picks.interact]
            .into_iter()
            .flatten()
        {
            if let Some(&entity) = index.0.get(&guid) {
                if !named.0.contains(&entity) {
                    named.0.push(entity);
                }
            }
        }
    }
    if let (Some(picks), Ok((cam, cam_pose)), Some(index)) =
        (picks, camera.single(), index.as_deref())
    {
        let cam_tf = GlobalTransform::from(*cam_pose);
        let viewport = cam.logical_viewport_size();
        let pixels = cam.physical_viewport_size().map_or(0.0, |s| s.y as f32);
        let marked = |guid: u64| {
            group
                .as_deref()
                .is_some_and(|g| g.raid_targets.contains(&guid))
        };
        let place = |guid: u64| -> Option<IconPlace> {
            let viewport = viewport?;
            let entity = *index.0.get(&guid)?;
            let (tf, store) = objects.get(entity).ok()?;
            let anchor = || {
                overhead_anchor(
                    entity,
                    tf,
                    &anchor_q.0,
                    &anchor_q.1,
                    &anchor_q.2,
                    &anchor_q.3,
                    &anchor_q.4,
                )
            };
            let (point, name, plate) = match store.0.object_type() {
                Some(ObjectType::Unit | ObjectType::Player) if vplates.0.contains(&entity) => {
                    let a = anchor();
                    (a + Vec3::Y * PLATE_LIFT, a, true)
                }
                Some(ObjectType::Unit | ObjectType::Player) => {
                    let alive = store.0.unit_health().is_none_or(|h| h != 0);
                    if alive && marked(guid) {
                        return None;
                    }
                    let a = anchor();
                    let lift = names.line_count(entity).map_or(0.0, |lines| {
                        (lines as f32 + 1.0) * height_scale(a.y - tf.translation.y)
                    });
                    (a + Vec3::Y * lift, a, false)
                }
                _ => {
                    // The model's box height (`[+0xC0]`'s top, the overhead fallback's), 2 yd
                    // until the model loads.
                    let scale = store.0.object_scale_x().unwrap_or(1.0).max(0.0);
                    let height = anchor_q
                        .2
                        .get(entity)
                        .map(|f| f.0)
                        .ok()
                        .filter(|h| *h > 0.0)
                        .unwrap_or(GAME_OBJECT_BOX_HEIGHT);
                    let a = tf.translation + Vec3::Y * (scale * height * NAME_HEIGHT_FACTOR);
                    (a, a, false)
                }
            };
            let screen = crate::ui_pass::project_overlay(cam, &cam_tf, point, viewport)?;
            Some(IconPlace {
                guid,
                x: screen.x / viewport.x,
                y: 1.0 - screen.y / viewport.y,
                plate,
                distance: name.distance(cam_pose.translation),
                pixels,
            })
        };
        for (slot, guid) in [picks.enemy, picks.friend, picks.interact]
            .into_iter()
            .enumerate()
        {
            places[slot] = guid.and_then(place);
        }
    }
    view.set_icons(places, floats);
}
