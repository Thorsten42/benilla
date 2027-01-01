//! tortoise: what the view the water mirrors draws of the retained world (`crate::water_mirror`).
//!
//! The walk of [`super::cull`] from the eye under the water, into lists of its own beside the
//! world view's. It differs in two things. A window of the building the camera stands in bounds
//! the world view and not its mirror image, so there is no exterior gate. And the portal flood
//! says what the real eye sees of a building, so a group it did not reach is drawn all the same
//! if it stands in the open or is the next room to one it did: a pool shows the gallery over the
//! picture's upper edge. Land that hides a thing from the eye hides it from the one under the
//! water too, whose way to it runs lower everywhere, so the horizon's verdicts hold for both.

use bevy::camera::primitives::{Frustum, Sphere};
use bevy::prelude::*;

use benilla_assets::WmoModel;

use super::render::{GxDoodadVis, GxSel, GxWorld, StaticGxView};
use super::StaticGx;
use crate::model_render::{kind_index, ModelKind};
use crate::wmo_portal::{in_the_open, room_visible, WmoPortalInstance};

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

/// Whether the mirrored view may draw a group: one the flood reached, the next room to one, or one
/// in the open.
fn may_show(visible: &[bool], model: Option<&WmoModel>, group: u16) -> bool {
    let (nav, refs) = model.map_or((&[][..], &[][..]), |m| (&m.group_nav, &m.portal_refs));
    room_visible(visible, nav, refs, group)
        || nav
            .get(usize::from(group))
            .is_some_and(|nav| in_the_open(nav.flags))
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
    let model_of = |inst: &WmoPortalInstance| models.as_ref()?.get(&inst.handle);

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
            let model = model_of(inst);
            for (set, aabb) in &draw.groups {
                let at = usize::from(*set);
                let Some(rooms) = draw.sets.get(at) else {
                    continue;
                };
                sel.fog[at] = rooms.iter().any(|&g| inst.fogs_group(g));
                let shown = !m.portal_cull
                    || rooms.is_empty()
                    || rooms.iter().any(|&g| may_show(&inst.visible, model, g));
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
            let model = model_of(inst);
            for (group, aabb) in &draw.groups {
                let at = usize::from(*group);
                sel.fog[at] = inst.fogs_group(*group);
                let shown = !m.portal_cull || may_show(&inst.visible, model, *group);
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
    use benilla_assets::{WmoGroupNav, WmoPortalRef};

    /// A room the flood did not reach is drawn in the mirror if it stands in the open or next to
    /// one it reached; a house the eye does not see into keeps its rooms out.
    #[test]
    fn the_next_room_and_a_group_in_the_open_are_mirrored_whatever_the_flood_says() {
        // A hall, the gallery behind its one portal, a street, and a house with a room of its own.
        let nav = [(0, 0, 1), (0, 1, 1), (0x8, 2, 0), (0, 2, 1), (0, 3, 1)].map(
            |(flags, ref_start, ref_count)| WmoGroupNav {
                flags,
                bbox_min: [0.0; 3],
                bbox_max: [0.0; 3],
                ref_start,
                ref_count,
                area_table_id: 0,
                fog_indices: [0; 4],
                group_liquid: 0xf,
            },
        );
        let refs = [1, 0, 4, 3].map(|group| WmoPortalRef {
            portal: 0,
            group,
            side: 1,
        });
        let model = WmoModel {
            group_nav: nav.to_vec(),
            portal_refs: refs.to_vec(),
            ..default()
        };
        let visible = [true, false, false, false, false];
        let shown = [0, 1, 2, 3, 4].map(|g| may_show(&visible, Some(&model), g));
        assert_eq!(shown, [true, true, true, false, false]);
        assert!(may_show(&visible, Some(&model), 9), "no word on it: drawn");
        assert!(may_show(&visible, None, 1), "no model to ask: drawn");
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
