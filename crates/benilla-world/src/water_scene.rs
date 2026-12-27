//! tortoise: the water's picture of the scene, for its mirror images and its shore
//! (`waterDetail`, [`crate::view::ViewDistance::water_detail`]).
//!
//! Water is drawn after the solid scene and writes no depth, so its shader cannot ask the frame
//! what stands on the far shore or how deep the ground lies under it. One pass on the world
//! view, between the solid scene and the water, copies the frame's colour and each pixel's
//! distance from the eye into a small target of a fixed size ([`WaterScene`]); every water
//! material binds it, and `liquid.wesl` marches a mirrored ray through it.
//!
//! The copy reads a single-sampled depth: with `gxMultisample` above 1 the target says so (a
//! distance under 0) and the water keeps the sky's colour alone. Off (`waterDetail` 0) the pass
//! does not run and the shader does not read the target.

use bevy::asset::RenderAssetUsages;
use bevy::core_pipeline::core_3d::{main_opaque_pass_3d, main_transparent_pass_3d};
use bevy::core_pipeline::{Core3d, FullscreenShader};
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d, texture_depth_2d, uniform_buffer_sized,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::GpuImage;
use bevy::render::view::{ExtractedView, Msaa, ViewDepthStencilTexture, ViewTarget};
use bevy::render::{RenderApp, RenderStartup};

use crate::ffx_glow::{FfxGlow, FfxState};

/// The target's size. Fixed, so no water material is rebuilt when the window changes; the
/// shader addresses it by the picture's uv.
const SIZE: (u32, u32) = (1024, 640);

/// The uniform's bytes: a `vec4` and a `mat4x4` (`water_scene.wesl`'s `Scene`).
const UNIFORM_BYTES: u64 = 80;

/// The target: rgb the frame's colour before the water, a the surface's distance from the eye
/// in yards (60000 for open sky, under 0 while the copy cannot run).
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub struct WaterScene(pub Handle<Image>);

impl WaterScene {
    /// The image a session's water materials bind, saying "no copy yet".
    pub fn image() -> Image {
        // One texel of half floats: 0, 0, 0 and -1.
        let mut image = Image::new_fill(
            Extent3d {
                width: SIZE.0,
                height: SIZE.1,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            &[0, 0, 0, 0, 0, 0, 0x00, 0xbc],
            TextureFormat::Rgba16Float,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING
            | TextureUsages::RENDER_ATTACHMENT
            | TextureUsages::COPY_DST;
        image.sampler = ImageSampler::linear();
        image
    }
}

/// Whether the frame's water reads the target.
#[derive(Resource, Clone, Copy, Default, PartialEq, Debug, ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub(crate) struct WaterSceneFrame {
    pub(crate) on: bool,
}

#[derive(Resource)]
struct ScenePipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    uniform: Buffer,
    copy: CachedRenderPipelineId,
}

fn init_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    fullscreen_shader: Res<FullscreenShader>,
    asset_server: Res<AssetServer>,
    pipeline_cache: Res<PipelineCache>,
) {
    let shader: Handle<Shader> =
        asset_server.load("embedded://benilla_world/shaders/water_scene.wesl");
    let layout = BindGroupLayoutDescriptor::new(
        "water_scene_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                texture_depth_2d(),
                uniform_buffer_sized(false, std::num::NonZero::new(UNIFORM_BYTES)),
            ),
        ),
    );
    let sampler = render_device.create_sampler(&SamplerDescriptor {
        min_filter: FilterMode::Linear,
        mag_filter: FilterMode::Linear,
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        ..Default::default()
    });
    let uniform = render_device.create_buffer(&BufferDescriptor {
        label: Some("water_scene_uniform"),
        size: UNIFORM_BYTES,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let copy = pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("water_scene_copy".into()),
        layout: vec![layout.clone()],
        vertex: fullscreen_shader.to_vertex_state(),
        fragment: Some(FragmentState {
            shader,
            shader_defs: vec![],
            entry_point: Some("fs_copy".into()),
            targets: vec![Some(ColorTargetState {
                format: TextureFormat::Rgba16Float,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
            constants: Vec::new(),
        }),
        ..default()
    });
    commands.insert_resource(ScenePipeline {
        layout,
        sampler,
        uniform,
        copy,
    });
}

/// What the pass reads of a world view.
type SceneView = (
    &'static ViewTarget,
    &'static ViewDepthStencilTexture,
    &'static ExtractedView,
    &'static Msaa,
    &'static FfxGlow,
);

/// Between the solid scene and the water: the copy, or where it cannot run a clear that says
/// so. Not on a held frame of frame generation, which draws no world.
fn water_scene_pass(
    view: ViewQuery<SceneView>,
    frame: Option<Res<WaterSceneFrame>>,
    scene: Option<Res<WaterScene>>,
    images: Res<RenderAssets<GpuImage>>,
    held: Option<Res<crate::fsr::FsrHeld>>,
    pipeline: Option<Res<ScenePipeline>>,
    pipeline_cache: Res<PipelineCache>,
    queue: Res<RenderQueue>,
    mut render_context: RenderContext,
) {
    let (Some(frame), Some(scene), Some(pipeline)) = (frame, scene, pipeline) else {
        return;
    };
    if !frame.on || held.is_some_and(|h| h.0) {
        return;
    }
    let (target, depth, view, msaa, glow) = view.into_inner();
    // The world view alone: a booth or a pane draws no water worth a mirror image.
    if glow.state != FfxState::Player {
        return;
    }
    let Some(image) = images.get(scene.0.id()) else {
        return;
    };
    let copy = pipeline_cache
        .get_render_pipeline(pipeline.copy)
        .filter(|_| {
            msaa.samples() == 1
                && depth
                    .texture()
                    .usage()
                    .contains(TextureUsages::TEXTURE_BINDING)
        });
    let bind = copy.map(|_| {
        let world_from_view = view.world_from_view.to_matrix();
        let eye = view.world_from_view.translation();
        let clip_from_world = view.clip_from_view * world_from_view.inverse();
        let mut uniform = [0.0f32; 20];
        uniform[0..3].copy_from_slice(&[eye.x, eye.y, eye.z]);
        uniform[4..20].copy_from_slice(&clip_from_world.inverse().to_cols_array());
        queue.write_buffer(&pipeline.uniform, 0, bytemuck::cast_slice(&uniform));
        render_context.render_device().create_bind_group(
            "water_scene",
            &pipeline_cache.get_bind_group_layout(&pipeline.layout),
            &BindGroupEntries::sequential((
                target.main_texture_view(),
                &pipeline.sampler,
                depth.attachment.depth_stencil_views().attachment_view(),
                pipeline.uniform.as_entire_binding(),
            )),
        )
    });
    let diagnostics = render_context.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut pass = render_context
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("water_scene_copy"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &image.texture_view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    // No copy this frame (multisampling, or the pipeline still compiling): a
                    // distance under 0 tells the water to do without.
                    load: LoadOp::Clear(LinearRgba::new(0.0, 0.0, 0.0, -1.0).into()),
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    if let (Some(copy), Some(bind)) = (copy, bind.as_ref()) {
        let span = diagnostics.pass_span(&mut pass, "water_scene_copy");
        pass.set_pipeline(copy);
        pass.set_bind_group(0, bind, &[]);
        pass.draw(0..3, 0..1);
        span.end(&mut pass);
    }
}

pub(crate) struct WaterScenePlugin;

impl Plugin for WaterScenePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WaterSceneFrame>().add_plugins((
            ExtractResourcePlugin::<WaterSceneFrame>::default(),
            ExtractResourcePlugin::<WaterScene>::default(),
        ));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .add_systems(RenderStartup, init_pipeline)
            .add_systems(
                Core3d,
                water_scene_pass
                    .after(main_opaque_pass_3d)
                    .before(main_transparent_pass_3d),
            );
    }
}
