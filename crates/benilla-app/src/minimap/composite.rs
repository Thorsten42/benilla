//! The WMO-interior minimap's offscreen composite, the reference's own pipeline: tiles drawn into
//! a 256 × 256 target (`0x4eda42`/`0x4eda48`) under an ortho half-extent of 1.5 × the view radius
//! (`0x4ec130`, the factor at `0x80308c`), cleared colour-only to opaque black (unpacked at
//! `0x59b910`), blending off and alpha-tested at `GEQUAL 224/255`; the blit shows the middle
//! two-thirds, netting 1.0 × radius on screen.
//!
//! The alpha test and the target's resolution only work together: the test keeps the clear from
//! showing where two tiles meet at a shared wall, and the coarse target (0.703 yd per texel at the
//! default indoor zoom, against the bake's 0.5) minifies before the test, so a one-texel gap in
//! the bake is never sampled. Alpha-tested straight to the screen, those gaps read as black lines.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{ClearColorConfig, RenderTarget, ScalingMode};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};

use crate::portrait::MINIMAP_COMPOSITE_LAYER;
use crate::ui_pass::UiQuadMaterial;

/// The target's edge in texels (`0x4eda42`). A fidelity constant, not a quality knob: a larger
/// target samples the bake's one-texel gaps and draws them as hairlines.
pub(super) const RT_SIZE: u32 = 256;

/// The target's ortho half-extent as a multiple of the on-screen view radius (`0x80308c`).
pub(super) const RT_HALF_EXTENT_SCALE: f32 = 1.5;

/// The fraction of the target's edge the blit shows, netting 1.0 × radius on screen.
pub(super) const RT_BLIT_FRACTION: f32 = 1.0 / RT_HALF_EXTENT_SCALE;

/// One tile in target space: y-up, origin at the target's centre (the player), `RT_SIZE / 2`
/// units to an edge.
pub(super) struct CompositeTile {
    pub(super) texture: Handle<Image>,
    /// Centre, in target units.
    pub(super) center: Vec2,
    /// Size, in target units.
    pub(super) size: Vec2,
    /// The placement yaw, clockwise on screen; negated into the camera's y-up frame.
    pub(super) rotation: f32,
    /// Ascending draws later (on top), matching the group sort.
    pub(super) order: usize,
}

/// This frame's interior composite, filled by [`super::emit_minimap`] for [`drive_composite`].
#[derive(Resource, Default)]
pub(super) struct MinimapComposite {
    /// `false` outdoors or with no minimap widget: the camera is off and the pool empties.
    pub(super) active: bool,
    pub(super) tiles: Vec<CompositeTile>,
}

/// The composite's durable pieces: target, camera, shared quad, material cache and entity pool.
#[derive(Resource)]
pub(super) struct CompositeRig {
    /// The render target, sampled by the blit quad.
    pub(super) image: Handle<Image>,
    camera: Entity,
    quad: Handle<Mesh>,
    /// Materials by tile texture, each with the frame that last drew it. One whose tile left the
    /// target goes: it holds the texture, a bind group and a buffer per uniform, and a city's
    /// tiles run to hundreds.
    materials: bevy::platform::collections::HashMap<AssetId<Image>, (Handle<UiQuadMaterial>, u32)>,
    /// Frames composited, the clock [`Self::materials`] is stamped by.
    frame: u32,
    pool: Vec<Entity>,
}

/// Build the target, its camera and the shared quad once, at startup.
///
/// The target is float and un-encoded, like the portrait booths': the UI pass does its one sRGB
/// encode at the end, and un-encoded 8-bit values band. The tile draw writes the texel un-encoded
/// (the [`UiQuad::alpha_test`](crate::ui_pass::UiQuad::alpha_test) arm in `ui_quad.wesl`) and the
/// blit quad encodes it like any other UI texture.
pub(super) fn setup_composite(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let mut image = Image::new_fill(
        Extent3d {
            width: RT_SIZE,
            height: RT_SIZE,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0; 8],
        TextureFormat::Rgba16Float,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    let image = images.add(image);

    // A 1×1 quad at the origin, every tile a Transform of it. `pipe_warm` warms this same mesh (its
    // layout is a pipeline key axis), so both take it from one builder.
    let quad = meshes.add(crate::ui_pass::tile_quad_mesh());

    let camera = commands
        .spawn((
            Name::new("minimap composite camera"),
            Camera2d,
            // No tone curve: the bake writes the tiles' values. Named because `Camera2d` requires
            // `Linear`.
            bevy::core_pipeline::tonemapping::Tonemapping::None,
            // No MSAA, like the reference's plain RGBA8 target: multisampling an alpha-tested edge
            // gives partial coverage over the black clear, the grey seam this target removes.
            bevy::render::view::Msaa::Off,
            RenderLayers::layer(MINIMAP_COMPOSITE_LAYER),
            RenderTarget::Image(image.clone().into()),
            Camera {
                // The reference's clear: colour only, opaque black (`0x4ec8ef`, mask 1). Anything
                // the bake leaves uncovered reads black, the exterior group's footprint included.
                clear_color: ClearColorConfig::Custom(Color::BLACK),
                // Off until indoors; `drive_composite` owns the switch.
                is_active: false,
                ..default()
            },
            // One target unit = one target texel, origin at the centre.
            Projection::Orthographic(OrthographicProjection {
                scaling_mode: ScalingMode::Fixed {
                    #[allow(clippy::cast_precision_loss)] // 256 is exact in f32
                    width: RT_SIZE as f32,
                    #[allow(clippy::cast_precision_loss)]
                    height: RT_SIZE as f32,
                },
                ..OrthographicProjection::default_2d()
            }),
        ))
        .id();

    commands.insert_resource(CompositeRig {
        image,
        camera,
        quad,
        materials: bevy::platform::collections::HashMap::default(),
        frame: 0,
        pool: Vec::new(),
    });
}

/// Draw [`MinimapComposite`] on the composite camera: one pooled entity per tile, the shared quad
/// under a Transform with its texture's cached material.
pub(super) fn drive_composite(
    mut composite: ResMut<MinimapComposite>,
    rig: Option<ResMut<CompositeRig>>,
    mut commands: Commands,
    mut materials: ResMut<Assets<UiQuadMaterial>>,
    mut cameras: Query<&mut Camera>,
) {
    let Some(mut rig) = rig else { return };
    let rig = &mut *rig;
    if let Ok(mut cam) = cameras.get_mut(rig.camera) {
        let want = composite.active;
        if cam.is_active != want {
            cam.is_active = want;
        }
    }
    if !composite.active {
        for e in rig.pool.drain(..) {
            commands.entity(e).despawn();
        }
        rig.materials.clear();
        composite.tiles.clear();
        return;
    }
    rig.frame = rig.frame.wrapping_add(1);
    let frame = rig.frame;

    // Ascending order draws later; z stays within -50..50 whatever the tile count.
    let count = composite.tiles.len().max(1);
    for (i, tile) in composite.tiles.iter().enumerate() {
        let (material, drawn) = rig.materials.entry(tile.texture.id()).or_insert_with(|| {
            let material =
                UiQuadMaterial::interior_tile(tile.texture.clone(), super::INTERIOR_TILE_ALPHA_REF);
            (materials.add(material), frame)
        });
        *drawn = frame;
        let material = material.clone();
        #[allow(clippy::cast_precision_loss)] // tile counts are in the tens
        let z = -50.0 + (tile.order as f32 / count as f32) * 100.0;
        let transform = Transform {
            translation: tile.center.extend(z),
            // The screen path's angle is clockwise-on-screen; the camera's frame is y-up.
            rotation: Quat::from_rotation_z(-tile.rotation),
            scale: tile.size.extend(1.0),
        };
        match rig.pool.get(i) {
            Some(&e) => {
                commands.entity(e).insert((
                    Mesh2d(rig.quad.clone()),
                    MeshMaterial2d(material),
                    transform,
                ));
            }
            None => {
                let e = commands
                    .spawn((
                        Mesh2d(rig.quad.clone()),
                        MeshMaterial2d(material),
                        transform,
                        RenderLayers::layer(MINIMAP_COMPOSITE_LAYER),
                    ))
                    .id();
                rig.pool.push(e);
            }
        }
    }
    let used = composite.tiles.len();
    for e in rig.pool.drain(used..) {
        commands.entity(e).despawn();
    }
    rig.materials.retain(|_, (_, drawn)| *drawn == frame);
    composite.tiles.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn composite_app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<Image>()
            .init_asset::<UiQuadMaterial>()
            .init_resource::<MinimapComposite>()
            .add_systems(Startup, setup_composite)
            .add_systems(Update, drive_composite);
        app.update();
        app
    }

    /// Draw one frame of `textures`, a tile each, then two for the assets to settle: a freed
    /// material may let its texture go a frame later. Answers the live materials.
    fn draw(app: &mut App, active: bool, textures: &[Handle<Image>]) -> usize {
        for _ in 0..3 {
            let mut composite = app.world_mut().resource_mut::<MinimapComposite>();
            composite.active = active;
            composite.tiles = textures
                .iter()
                .enumerate()
                .map(|(order, texture)| CompositeTile {
                    texture: texture.clone(),
                    center: Vec2::ZERO,
                    size: Vec2::splat(8.0),
                    rotation: 0.0,
                    order,
                })
                .collect();
            app.update();
        }
        app.world().resource::<Assets<UiQuadMaterial>>().len()
    }

    fn textures(app: &mut App, n: usize) -> Vec<Handle<Image>> {
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        (0..n).map(|_| images.add(Image::default())).collect()
    }

    /// Every material holds its tile's texture and GPU buffers, so a walk through building after
    /// building holds the ones in the target and no more.
    #[test]
    fn a_tile_out_of_the_target_lets_its_material_and_texture_go() {
        let mut app = composite_app();
        let images = app.world().resource::<Assets<Image>>().len();
        for _ in 0..5 {
            let building = textures(&mut app, 8);
            assert_eq!(draw(&mut app, true, &building), 8, "a material a tile");
            assert_eq!(draw(&mut app, true, &building[..3]), 3, "five tiles left");
        }
        assert_eq!(draw(&mut app, false, &[]), 0, "outdoors holds none");
        assert_eq!(app.world().resource::<Assets<Image>>().len(), images);
    }

    /// A tile that stays keeps its material, so a still map re-prepares none.
    #[test]
    fn a_tile_that_stays_keeps_its_material() {
        let mut app = composite_app();
        let building = textures(&mut app, 4);
        draw(&mut app, true, &building);
        let ids = |app: &App| -> bevy::platform::collections::HashSet<_> {
            let materials = app.world().resource::<Assets<UiQuadMaterial>>();
            materials.ids().collect()
        };
        let first = ids(&app);
        draw(&mut app, true, &building);
        assert_eq!(ids(&app), first);
    }
}
