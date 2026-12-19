//! ClassicAPI's soft-target circles (`target/SoftTargetCircle.cpp`): the soft enemy, the soft
//! friend and a soft interact unit get retail's soft circle, `Textures\UnitSelectTexture-Full.blp`
//! (ClassicAPI's own file, served from its addon's `Textures` folder), drawn as the target's ring
//! (`0x608e00`) is but at 0.75 of its radius, in the selector's colour halfway to white and at 140
//! of its 255 alpha. A side whose CVar is off draws none, nor does the target itself; a loose
//! target (`Reason.cpp`) draws the soft circle in place of the target's ring. All of it only with
//! `ObjectSelectionCircle` on, the engine's gate for the target's (`0x614aa5`).

use bevy::prelude::*;

use benilla_assets::WorldAssets;
use benilla_protocol::EntityKind;
use benilla_world::decal::WorldDecal;
use benilla_world::particles::buffer::EffectVertex;
use benilla_world::view::WorldCamera;

use crate::net::{GuidIndex, NetEntity, ObjectStore};
use crate::target::ring::{project_ring, ring_fade_angle, RING_FALLBACK_RADIUS};
use crate::target::{selection_variant, RelationWorld, Selection, SelectionRadius};

/// The soft circle's file.
const TEXTURE: &str = "Textures\\UnitSelectTexture-Full.blp";
/// The soft circle's radius over the target ring's.
const SCALE: f32 = 0.75;
/// The soft circle's alpha over the ring's, 140 of 255.
const ALPHA: f32 = 140.0 / 255.0;

/// One circle this frame: where it is anchored, its projection and its colour.
struct Circle {
    feet: Vec3,
    verts: Vec<EffectVertex>,
    color: LinearRgba,
}

/// This frame's soft circles, and their texture once it has loaded.
#[derive(Resource, Default)]
pub(super) struct SoftCircles {
    circles: Vec<Circle>,
    texture: Option<Handle<Image>>,
}

/// The selector's colour halfway to white (`SoftColor`), its alpha applied at the draw.
fn soft_color(color: Color) -> LinearRgba {
    let c = color.to_linear();
    LinearRgba::new(
        c.red + (1.0 - c.red) / 2.0,
        c.green + (1.0 - c.green) / 2.0,
        c.blue + (1.0 - c.blue) / 2.0,
        1.0,
    )
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)] // a Bevy system's inputs
pub(super) fn update_circles(
    view: Res<super::SoftView>,
    selection: Res<Selection>,
    index: Option<Res<GuidIndex>>,
    world: RelationWorld,
    camera: Query<&GlobalTransform, With<WorldCamera>>,
    decals: WorldDecal,
    units: Query<(
        &Transform,
        Option<&SelectionRadius>,
        Option<&ObjectStore>,
        Option<&NetEntity>,
    )>,
    mut circles: ResMut<SoftCircles>,
    mut fade_angle: Local<f32>,
) {
    circles.circles.clear();
    let Some(index) = index.as_deref() else {
        return;
    };
    let (any, enemy_on, friend_on) = view.circle_switches();
    if !any {
        return;
    }
    let mut guids: Vec<u64> = Vec::new();
    if let Some(picks) = view.picks() {
        let sides = [
            (picks.enemy, enemy_on),
            (picks.friend, friend_on),
            (picks.interact, true),
        ];
        for (guid, enabled) in sides {
            if let Some(guid) = guid.filter(|g| enabled && Some(*g) != selection.guid) {
                if !guids.contains(&guid) {
                    guids.push(guid);
                }
            }
        }
    }
    // A loose target's ring is the soft circle.
    if view.get() {
        if let Some(guid) = selection.guid.filter(|g| !guids.contains(g)) {
            guids.push(guid);
        }
    }
    if guids.is_empty() {
        return;
    }
    *fade_angle = ring_fade_angle(&camera).unwrap_or(*fade_angle);
    let rel = world.get();
    let me = world.me();
    for guid in guids {
        let Some(&entity) = index.0.get(&guid) else {
            continue;
        };
        let Ok((tf, radius, store, net)) = units.get(entity) else {
            continue;
        };
        // Units only: an interact pick that is a game object has no circle.
        let Some(net) = net.filter(|n| matches!(n.kind, EntityKind::Unit | EntityKind::Player))
        else {
            continue;
        };
        let r = SCALE * radius.map_or(RING_FALLBACK_RADIUS, |r| r.0) * tf.scale.x.max(0.01);
        let mut verts = Vec::new();
        if !project_ring(&mut verts, &decals, tf.translation, r, *fade_angle) {
            continue;
        }
        let subject = store.map(|s| world.unit_of(guid, s));
        let color = selection_variant(
            &rel,
            subject.as_ref(),
            me.as_ref(),
            net.kind == EntityKind::Player,
            store.is_some_and(|s| s.0.unit_is_dead()),
            rel.in_party(guid),
        )
        .color();
        circles.circles.push(Circle {
            feet: tf.translation,
            verts,
            color: soft_color(color),
        });
    }
}

/// Draw the soft circles as the ring is drawn: additive, on the ring's rung.
pub(super) fn push_circles(
    mut circles: ResMut<SoftCircles>,
    world_assets: Option<Res<WorldAssets>>,
    mut images: ResMut<Assets<Image>>,
    shadows: Option<Res<crate::blob_shadow::ShadowSettings>>,
    cam: Query<Entity, With<WorldCamera>>,
    mut draw: benilla_world::particles::buffer::WorldEffectDraw,
) {
    if circles.circles.is_empty() {
        return;
    }
    let Ok(cam) = cam.single() else { return };
    // ClassicAPI's file is served from its addon's folder once that is installed, so a miss is
    // asked again on the next draw.
    if circles.texture.is_none() {
        circles.texture = world_assets
            .and_then(|a| a.read_file_or_loose(TEXTURE))
            .and_then(|bytes| benilla_formats::blp_to_rgba(&bytes).ok())
            .map(|(w, h, rgba)| images.add(benilla_assets::sprite_image(w, h, rgba)));
    }
    let Some(texture) = circles.texture.clone() else {
        return;
    };
    for circle in &circles.circles {
        let mut batch = draw
            .batch(cam, texture.id())
            .additive()
            .anchored(circle.feet)
            .rung(
                benilla_world::sky_order::Rung::RING,
                shadows
                    .as_deref()
                    .map_or(benilla_world::sky_order::Rung::DECAL_RASTER, |s| {
                        s.decal_raster()
                    }),
            );
        let c = circle.color;
        batch.extend(circle.verts.iter().map(|v| EffectVertex {
            pos: v.pos,
            uv: v.uv,
            color: [c.red, c.green, c.blue, v.color[3] * ALPHA],
        }));
        batch.tris();
    }
}
