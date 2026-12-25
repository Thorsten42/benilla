//! The upscaler in the engine binary, with no login: `WOW_UPSCALER=fsr` renders the world at
//! `window × WOW_RENDER_SCALE` (0.25 to 1) and FSR reconstructs the window's size;
//! `WOW_UPSCALER=off` keeps the scale and stretches it bilinearly, for comparison. Either one moves
//! the world camera onto a size-carrier image and adds a backdrop camera that grounds on it through
//! the FFXGlow combine, the shape of the client's player-UI camera (`benilla-app`'s
//! `world_backdrop.rs`). Unset, the viewer keeps its swapchain path unchanged.
//!
//! From tripleslash's benilla-bourbon.

use bevy::asset::RenderAssetUsages;
use bevy::camera::{CameraOutputMode, ImageRenderTarget, RenderTarget};
use bevy::prelude::*;
use bevy::render::camera::MipBias;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use bevy::window::PrimaryWindow;

use crate::ffx_glow::FfxBackdrop;
use crate::fsr::{resolve_upscaler, FsrView, UpscalerKind};
use crate::view::WorldCamera;

/// The mode's two knobs.
#[derive(Resource, Clone, Copy, Debug)]
struct FsrViewConfig {
    scale: f32,
    /// `None`: the bilinear stretch.
    upscaler: Option<UpscalerKind>,
}

impl FsrViewConfig {
    /// `None` while `WOW_UPSCALER` is unset: the viewer's own path.
    fn from_env() -> Option<Self> {
        let upscaler = resolve_upscaler(&std::env::var("WOW_UPSCALER").ok()?);
        let scale = std::env::var("WOW_RENDER_SCALE")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(1.0)
            .clamp(0.25, 1.0);
        Some(Self { scale, upscaler })
    }

    /// The upscaler that runs: none at 1:1.
    fn active(self) -> Option<UpscalerKind> {
        self.upscaler.filter(|_| self.scale < 1.0)
    }
}

/// The size-carrier the world camera targets and the size it was built at.
#[derive(Resource)]
struct Carrier {
    image: Handle<Image>,
    size: UVec2,
}

fn carrier_image(size: UVec2) -> Image {
    let mut image = Image::new_fill(
        Extent3d {
            width: size.x.max(1),
            height: size.y.max(1),
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0],
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.usage = TextureUsages::RENDER_ATTACHMENT;
    image
}

fn render_size(px: UVec2, scale: f32) -> UVec2 {
    (px.as_vec2() * scale).round().as_uvec2().max(UVec2::ONE)
}

/// Spawn the backdrop camera over the world camera.
fn spawn_backdrop(
    mut commands: Commands,
    config: Res<FsrViewConfig>,
    world: Query<Entity, With<WorldCamera>>,
) {
    commands.spawn((
        Name::new("worldview upscaler backdrop"),
        Camera2d,
        // A `Camera2d`'s default runs Bevy's colour grading in its 2D shaders.
        bevy::core_pipeline::tonemapping::Tonemapping::None,
        bevy::core_pipeline::tonemapping::DebandDither::Disabled,
        Msaa::Off,
        // The combine decodes itself: no UI gamma lane follows it here.
        FfxBackdrop {
            source: world.iter().next(),
            decode: true,
        },
        Camera {
            order: 1,
            clear_color: ClearColorConfig::Custom(Color::BLACK),
            ..default()
        },
    ));
    info!(
        "worldview: render scale {:.3}, upscaler {:?}",
        config.scale,
        config.active()
    );
}

/// Keep the carrier at `window × scale` and the world camera on it, with the window's logical
/// viewport, FSR's view and its mip bias.
#[allow(clippy::type_complexity)]
fn track(
    mut commands: Commands,
    config: Res<FsrViewConfig>,
    mut images: ResMut<Assets<Image>>,
    carrier: Option<ResMut<Carrier>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut cameras: Query<
        (Entity, &mut Camera, &mut RenderTarget, Option<&FsrView>),
        With<WorldCamera>,
    >,
) {
    let Ok(window) = windows.single() else {
        return;
    };
    let px = UVec2::new(
        window.physical_width().max(1),
        window.physical_height().max(1),
    );
    let size = render_size(px, config.scale);
    let rebuilt = match carrier {
        Some(c) if c.size == size => None,
        Some(mut c) => {
            let old = std::mem::replace(&mut c.image, images.add(carrier_image(size)));
            images.remove(&old);
            c.size = size;
            Some(c.image.clone())
        }
        None => {
            let image = images.add(carrier_image(size));
            commands.insert_resource(Carrier {
                image: image.clone(),
                size,
            });
            Some(image)
        }
    };
    let factor = window.resolution.scale_factor() * size.x as f32 / px.x as f32;
    for (entity, mut camera, mut target, view) in &mut cameras {
        if let Some(image) = &rebuilt {
            *target = RenderTarget::Image(ImageRenderTarget {
                handle: image.clone(),
                scale_factor: factor,
            });
            // The client's world camera's output (`benilla-app`'s `player/setup.rs`): `Write`, as
            // bevy drops the `ViewTarget` of a clearing camera with no output.
            camera.output_mode = CameraOutputMode::Write {
                blend_state: None,
                clear_color: ClearColorConfig::Custom(Color::NONE),
            };
            // FSR's bias is one level sharper than the render scale owes the bilinear stretch.
            let sharper = if config.active().is_some() { 1.0 } else { 0.0 };
            commands
                .entity(entity)
                .insert(MipBias(config.scale.log2() - sharper));
        }
        if let Some(kind) = config.active() {
            if view.is_none_or(|v| v.display != px) {
                let epoch = view.map_or(0, |v| v.epoch.wrapping_add(1));
                commands
                    .entity(entity)
                    .insert(FsrView::new(px, epoch, kind));
            }
        }
    }
}

/// The mode, when its knob is set.
pub(super) fn plugin(app: &mut App) {
    let Some(config) = FsrViewConfig::from_env() else {
        return;
    };
    app.insert_resource(config)
        .add_systems(Startup, spawn_backdrop.after(super::spawn_view_camera))
        .add_systems(Update, track);
}
