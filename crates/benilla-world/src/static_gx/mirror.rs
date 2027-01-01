//! tortoise: what the view the water mirrors draws of the retained world (`crate::water_mirror`).
//!
//! The walk of [`super::cull`] from the eye under the water, into lists of its own beside the
//! world view's. It differs in two things. A window of the building the camera stands in bounds
//! the world view and not its mirror image, so there is no exterior gate. And the portal flood
//! says what the real eye sees of a building, so a group it did not reach is drawn all the same
//! if it stands in the open. Land that hides a thing from the eye hides it from the one under the
//! water too, whose way to it runs lower everywhere, so the horizon's verdicts hold for both.

use bevy::camera::primitives::{Frustum, Sphere};
use bevy::prelude::*;

use benilla_assets::WmoModel;

use super::render::{GxDoodadVis, GxSel, GxWorld, StaticGxView};
use super::StaticGx;
use crate::model_render::{kind_index, ModelKind};
use crate::wmo_portal::WmoPortalInstance;

/// The mirrored view's lists, as [`GxWorld`] has the world view's.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct GxMirror {
    pub visible: Vec<GxDoodadVis>,
    pub visible_wmos: Vec<(Entity, GxSel)>,
}

impl GxWorld {
    /// The doodad phase of both views.
    pub(super) fn every_doodad(&self) -> impl Iterator<Item = &GxDoodadVis> {
        self.visible.iter().chain(&self.mirror.visible)
    }

    /// The buildings of both views.
    pub(super) fn every_wmo(&self) -> impl Iterator<Item = &(Entity, GxSel)> {
        self.visible_wmos.iter().chain(&self.mirror.visible_wmos)
    }

    /// What the view marked `of` draws.
    pub(super) fn seen_by(&self, of: StaticGxView) -> (&[GxDoodadVis], &[(Entity, GxSel)]) {
        if of.mirror {
            (&self.mirror.visible, &self.mirror.visible_wmos)
        } else {
            (&self.visible, &self.visible_wmos)
        }
    }
}

/// Whether the mirrored view may draw a group: one the flood reached, or one in the open.
fn may_show(visible: &[bool], open: impl Fn(u16) -> bool, group: u16) -> bool {
    visible.get(usize::from(group)).copied().unwrap_or(true) || open(group)
}

/// The camera under the water. No light is a camera: Bevy fits the spot lights' frusta in no order
/// with this.
type UnderWater = (With<crate::water_mirror::MirrorCamera>, Without<SpotLight>);

/// The walk into [`GxWorld::mirror`]; empty while nothing is mirrored.
pub(super) fn cull_mirror(
    mut gx: ResMut<StaticGx>,
    debug: Res<crate::dev_state::DebugState>,
    view: Res<crate::view::ViewDistance>,
    cam: Query<(&Camera, &GlobalTransform, &Frustum), UnderWater>,
    instances: Query<&WmoPortalInstance>,
    models: Option<Res<Assets<WmoModel>>>,
    horizon: Option<Res<crate::horizon::Horizon>>,
) {
    let world = &mut gx.world;
    let seen = cam.iter().find(|(camera, ..)| camera.is_active);
    let Some((_, cam_t, frustum)) = seen else {
        if world.mirror != GxMirror::default() {
            world.mirror = GxMirror::default();
        }
        return;
    };
    let eye = cam_t.translation();
    let forward = Vec3::from(cam_t.forward());
    let before = |center: Vec3, radius: f32| {
        crate::view::within_farclip(view.farclip, eye, forward, center, radius)
            && frustum.intersects_sphere(
                &Sphere {
                    center: center.into(),
                    radius,
                },
                false,
            )
    };
    let no_horizon = crate::horizon::Horizon::default();
    let horizon = horizon.as_deref().unwrap_or(&no_horizon);
    let hides = horizon.enforced();
    let m = &debug.models;
    let open = |inst: &WmoPortalInstance, group: u16| {
        models
            .as_ref()
            .and_then(|models| models.get(&inst.handle))
            .and_then(|model| model.group_nav.get(usize::from(group)))
            .is_some_and(|nav| crate::wmo_portal::in_the_open(nav.flags))
    };

    let mut doodads: Vec<(u32, GxDoodadVis)> = Vec::new();
    if m.kind_visible[kind_index(ModelKind::Doodad)] {
        for (&cell, draw) in &world.cells {
            let center = draw.origin + Vec3::from(draw.aabb.center);
            let half = Vec3::from(draw.aabb.half_extents);
            if !before(center, half.length())
                || (hides && horizon.hides_box(center - half, center + half))
            {
                continue;
            }
            doodads.push((
                eye.distance_squared(center).to_bits(),
                GxDoodadVis::Cell(cell),
            ));
        }
        for (&entity, draw) in &world.props {
            let Ok(inst) = instances.get(entity) else {
                continue;
            };
            // The fog lane is the world view's word for word, drawn or not: both views read one
            // record table.
            let mut sel = GxSel {
                drawn: vec![false; draw.sets.len()],
                fog: vec![false; draw.sets.len()],
            };
            let mut any = false;
            let building_hidden = horizon.hides_building(entity);
            for (set, aabb) in &draw.groups {
                let at = usize::from(*set);
                let Some(rooms) = draw.sets.get(at) else {
                    continue;
                };
                sel.fog[at] = rooms.iter().any(|&g| inst.fogs_group(g));
                let shown = !m.portal_cull
                    || rooms.is_empty()
                    || rooms
                        .iter()
                        .any(|&g| may_show(&inst.visible, |g| open(inst, g), g));
                let center = draw.origin + Vec3::from(aabb.center);
                if !shown || !before(center, Vec3::from(aabb.half_extents).length()) {
                    continue;
                }
                let hidden = building_hidden
                    || draw.set_spheres.get(at).is_some_and(|s| {
                        !s.is_empty()
                            && s.iter()
                                .all(|&(c, r)| horizon.hides_sphere_in(entity, c, r))
                    });
                if hides && hidden {
                    continue;
                }
                sel.drawn[at] = true;
                any = true;
            }
            if any {
                let center = draw.origin + Vec3::from(draw.aabb.center);
                doodads.push((
                    eye.distance_squared(center).to_bits(),
                    GxDoodadVis::Prop(entity, sel),
                ));
            }
        }
    }

    let mut wmos: Vec<(u32, (Entity, GxSel))> = Vec::new();
    if m.kind_visible[kind_index(ModelKind::Wmo)] {
        for (&entity, draw) in &world.wmos {
            let Ok(inst) = instances.get(entity) else {
                continue;
            };
            let groups = draw.groups.iter().map(|(g, _)| usize::from(*g) + 1);
            let groups = groups.max().unwrap_or(1);
            let mut sel = GxSel {
                drawn: vec![false; groups],
                fog: vec![false; groups],
            };
            let mut any = false;
            let hidden = hides && horizon.hides_building(entity);
            for (group, aabb) in &draw.groups {
                let at = usize::from(*group);
                sel.fog[at] = inst.fogs_group(*group);
                let shown = !m.portal_cull || may_show(&inst.visible, |g| open(inst, g), *group);
                let center = draw.origin + Vec3::from(aabb.center);
                if hidden || !shown || !before(center, Vec3::from(aabb.half_extents).length()) {
                    continue;
                }
                sel.drawn[at] = true;
                any = true;
            }
            if any {
                let center = draw.origin + Vec3::from(draw.aabb.center);
                wmos.push((eye.distance_squared(center).to_bits(), (entity, sel)));
            }
        }
    }

    doodads.sort_unstable_by_key(|(d, _)| *d);
    wmos.sort_unstable_by_key(|(d, _)| *d);
    world.mirror = GxMirror {
        visible: doodads.into_iter().map(|(_, v)| v).collect(),
        visible_wmos: wmos.into_iter().map(|(_, v)| v).collect(),
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A room the flood did not reach is drawn in the mirror if it stands in the open, and the
    /// inside of a house the eye does not see is not.
    #[test]
    fn a_group_in_the_open_is_mirrored_whatever_the_flood_says() {
        let visible = [true, false, false];
        let open = |g: u16| g == 1;
        assert!(may_show(&visible, open, 0));
        assert!(may_show(&visible, open, 1));
        assert!(!may_show(&visible, open, 2));
        assert!(may_show(&visible, open, 9), "no word on it: drawn");
    }

    /// Each view reads its own lists, and what has to be made ready is the two together.
    #[test]
    fn the_two_views_have_lists_of_their_own() {
        let world = GxWorld {
            visible: vec![GxDoodadVis::Cell((1, 1))],
            mirror: GxMirror {
                visible: vec![GxDoodadVis::Cell((2, 2)), GxDoodadVis::Cell((1, 1))],
                visible_wmos: vec![(Entity::PLACEHOLDER, GxSel::default())],
            },
            ..default()
        };
        let (own, none) = world.seen_by(StaticGxView::default());
        assert_eq!((own.len(), none.len()), (1, 0));
        let (under, wmos) = world.seen_by(StaticGxView { mirror: true });
        assert_eq!((under.len(), wmos.len()), (2, 1));
        assert_eq!(world.every_doodad().count(), 3);
        assert_eq!(world.every_wmo().count(), 1);
    }
}
