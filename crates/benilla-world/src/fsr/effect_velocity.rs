//! The effect lane's half of the velocity pass: the world view's merged effect draws
//! (`particles/render.rs`), drawn again into the velocity target with the motion each vertex
//! carries ([`crate::particles::buffer::EffectMotion`]). A draw that covers its pixels as a surface
//! gets the motion; a multiply or a modulate has no surface of its own, so what lies behind it keeps
//! its own motion.
//!
//! From tripleslash's benilla-bourbon.

use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::mesh::VertexBufferLayout;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::TrackedRenderPass;
use bevy::render::render_resource::binding_types::{sampler, texture_2d, uniform_buffer_sized};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::sync_world::MainEntity;
use bevy::render::texture::GpuImage;
use bevy::render::view::ExtractedView;

use super::upscaler::FsrState;
use crate::particles::buffer::EffectBlend;
use crate::particles::render::{EffectMeta, EffectPipeline};

/// The two camera-relative matrices of `effect_velocity.wesl`, and (tortoise) the row with the
/// far-clip wall.
const MATRICES_BYTES: u64 = 144;

/// Texture groups kept before the ones no draw used are dropped.
const TEXTURE_GROUPS: usize = 512;

/// The lane's velocity pipeline: its own raster and depth state, and the motion from each vertex's
/// displacement. Group 0 is the lane's view group.
#[derive(Resource)]
pub struct EffectVelocityPipeline {
    view_layout: BindGroupLayoutDescriptor,
    texture_layout: BindGroupLayoutDescriptor,
    motion_layout: BindGroupLayoutDescriptor,
    shader: Handle<Shader>,
}

/// What varies a draw's pipeline: how it covers its pixels, and its depth state.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct EffectVelocityKey {
    blend: EffectBlend,
    raster_bias: i32,
    raster_slope_bits: u32,
    no_depth_test: bool,
    /// tortoise: the draw lies past the far-clip wall, a far view's landmark fire.
    past_wall: bool,
}

/// The coverage rule of a blend, `effect_velocity.wesl`'s define; `None` for one that only tints
/// what lies behind it.
fn coverage(blend: EffectBlend) -> Option<&'static str> {
    match blend {
        EffectBlend::Add => Some("BLEND_ADD"),
        EffectBlend::Alpha => Some("BLEND_ALPHA"),
        EffectBlend::AlphaKey => Some("BLEND_ALPHAKEY"),
        EffectBlend::Opaque => Some("BLEND_OPAQUE"),
        EffectBlend::Multiply | EffectBlend::Mod2x => None,
    }
}

impl SpecializedRenderPipeline for EffectVelocityPipeline {
    type Key = EffectVelocityKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        let vertices = VertexBufferLayout::from_vertex_formats(
            VertexStepMode::Vertex,
            vec![
                VertexFormat::Float32x3,
                VertexFormat::Float32x2,
                VertexFormat::Float32x4,
            ],
        );
        let mut motion = VertexBufferLayout::from_vertex_formats(
            VertexStepMode::Vertex,
            vec![VertexFormat::Float32x3],
        );
        motion.attributes[0].shader_location = 3;
        let mut shader_defs = Vec::new();
        if let Some(def) = coverage(key.blend) {
            shader_defs.push(def.into());
        }
        if key.raster_bias != 0 {
            shader_defs.push("DECAL_WORLD_CLIP".into());
        }
        if key.past_wall {
            shader_defs.push("PAST_WALL".into());
        }
        RenderPipelineDescriptor {
            label: Some("fsr_effect_velocity".into()),
            layout: vec![
                self.view_layout.clone(),
                self.texture_layout.clone(),
                self.motion_layout.clone(),
            ],
            vertex: VertexState {
                shader: self.shader.clone(),
                shader_defs: shader_defs.clone(),
                buffers: vec![vertices, motion],
                ..default()
            },
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                shader_defs,
                targets: vec![Some(ColorTargetState {
                    format: TextureFormat::Rgba16Float,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            primitive: PrimitiveState {
                cull_mode: None,
                ..default()
            },
            // The lane's own depth state (`particles/render.rs`), never writing.
            depth_stencil: Some(DepthStencilState {
                format: CORE_3D_DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(if key.no_depth_test {
                    CompareFunction::Always
                } else {
                    CompareFunction::GreaterEqual
                }),
                stencil: StencilState::default(),
                bias: DepthBiasState {
                    constant: key.raster_bias,
                    slope_scale: f32::from_bits(key.raster_slope_bits),
                    clamp: 0.0,
                },
            }),
            ..default()
        }
    }
}

pub(super) fn init_pipeline(
    mut commands: Commands,
    effect: Res<EffectPipeline>,
    asset_server: Res<AssetServer>,
) {
    commands.insert_resource(EffectVelocityPipeline {
        view_layout: effect.view_layout().clone(),
        texture_layout: BindGroupLayoutDescriptor::new(
            "fsr_effect_velocity_texture_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::FRAGMENT,
                (
                    texture_2d(TextureSampleType::Float { filterable: true }),
                    sampler(SamplerBindingType::Filtering),
                ),
            ),
        ),
        motion_layout: BindGroupLayoutDescriptor::new(
            "fsr_effect_velocity_motion_layout",
            &BindGroupLayoutEntries::single(
                ShaderStages::VERTEX_FRAGMENT,
                uniform_buffer_sized(false, std::num::NonZero::new(MATRICES_BYTES)),
            ),
        ),
        shader: asset_server.load("embedded://benilla_world/shaders/effect_velocity.wesl"),
    });
}

struct EffectVelocityDraw {
    pipeline: CachedRenderPipelineId,
    index_range: std::ops::Range<u32>,
    texture: AssetId<Image>,
}

/// This frame's effect draws of the upscaled view, their texture groups and the motion matrices.
#[derive(Resource, Default)]
pub struct EffectVelocityFrame {
    view: Option<MainEntity>,
    draws: Vec<EffectVelocityDraw>,
    matrices: Option<Buffer>,
    motion: Option<BindGroup>,
    textures: HashMap<AssetId<Image>, (TextureViewId, BindGroup)>,
}

impl EffectVelocityFrame {
    pub(super) fn draw_count(&self) -> usize {
        self.draws.len()
    }

    /// Draw them into the open velocity pass, if `view` is the one they were prepared for.
    pub(super) fn draw<'w>(
        &'w self,
        pass: &mut TrackedRenderPass<'w>,
        pipeline_cache: &'w PipelineCache,
        meta: &'w EffectMeta,
        view: MainEntity,
        view_offset: u32,
    ) {
        if self.view != Some(view) || self.draws.is_empty() {
            return;
        }
        let (Some(motion), Some(view_group), Some([vertices, rows, indices])) = (
            &self.motion,
            meta.view_bind_group(),
            meta.velocity_buffers(),
        ) else {
            return;
        };
        pass.set_bind_group(0, view_group, &[view_offset]);
        pass.set_bind_group(2, motion, &[]);
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.set_vertex_buffer(1, rows.slice(..));
        pass.set_index_buffer(indices.slice(..), IndexFormat::Uint32);
        for draw in &self.draws {
            let (Some(pipeline), Some((_, texture))) = (
                pipeline_cache.get_render_pipeline(draw.pipeline),
                self.textures.get(&draw.texture),
            ) else {
                continue;
            };
            pass.set_render_pipeline(pipeline);
            pass.set_bind_group(1, texture, &[]);
            pass.draw_indexed(draw.index_range.clone(), 0, 0..1);
        }
    }
}

/// After the lane's merge walk: the upscaled view's draws that cover pixels, their pipelines and
/// texture groups, and the motion matrices.
#[allow(clippy::too_many_arguments)] // one system's full input set
pub(super) fn prepare_effect_velocity(
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Option<Res<EffectVelocityPipeline>>,
    mut pipelines: ResMut<SpecializedRenderPipelines<EffectVelocityPipeline>>,
    meta: Res<EffectMeta>,
    images: Res<RenderAssets<GpuImage>>,
    mut frame: ResMut<EffectVelocityFrame>,
    views: Query<(&ExtractedView, &FsrState)>,
    held: Res<super::FsrHeld>,
    light: Option<Res<crate::lighting::WowLightData>>,
) {
    if held.0 {
        return;
    }
    let frame = &mut *frame;
    frame.draws.clear();
    frame.view = None;
    let (Some(pipeline), Some((view, state))) = (pipeline, views.iter().next()) else {
        return;
    };
    let cam = view.retained_view_entity.main_entity;
    let matrices = frame.matrices.get_or_insert_with(|| {
        device.create_buffer(&BufferDescriptor {
            label: Some("fsr_effect_velocity_matrices"),
            size: MATRICES_BYTES,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    });
    let rows = state
        .clip_from_camera_relative()
        .map(|m| m.to_cols_array_2d());
    queue.write_buffer(matrices, 0, bytemuck::cast_slice(&rows));
    // tortoise: the lane cuts a near effect at the far-clip wall and begins a far view's landmark
    // fire there (`wow_effect.wesl`); the motion pass cuts where the picture does.
    let wall = [light.map_or(0.0, |l| l.farclip_wall()), 0.0, 0.0, 0.0];
    queue.write_buffer(matrices, 128, bytemuck::cast_slice(&wall));
    if frame.motion.is_none() {
        frame.motion = Some(device.create_bind_group(
            "fsr_effect_velocity_motion",
            &pipeline_cache.get_bind_group_layout(&pipeline.motion_layout),
            &BindGroupEntries::single(matrices.as_entire_binding()),
        ));
    }
    let texture_layout = pipeline_cache.get_bind_group_layout(&pipeline.texture_layout);
    for merged in meta.merged_for(cam) {
        if coverage(merged.blend).is_none() {
            continue;
        }
        let Some(image) = images.get(merged.texture) else {
            continue;
        };
        let view_id = image.texture_view.id();
        if frame
            .textures
            .get(&merged.texture)
            .is_none_or(|(bound, _)| *bound != view_id)
        {
            let group = device.create_bind_group(
                "fsr_effect_velocity_texture",
                &texture_layout,
                &BindGroupEntries::sequential((&image.texture_view, &image.sampler)),
            );
            frame.textures.insert(merged.texture, (view_id, group));
        }
        let pipeline = pipelines.specialize(
            &pipeline_cache,
            &pipeline,
            EffectVelocityKey {
                blend: merged.blend,
                raster_bias: merged.raster_bias,
                raster_slope_bits: merged.raster_slope.to_bits(),
                no_depth_test: merged.no_depth_test,
                past_wall: merged.past_wall,
            },
        );
        frame.draws.push(EffectVelocityDraw {
            pipeline,
            index_range: merged.index_range.clone(),
            texture: merged.texture,
        });
    }
    if frame.textures.len() > TEXTURE_GROUPS {
        let live: HashSet<AssetId<Image>> = frame.draws.iter().map(|d| d.texture).collect();
        frame.textures.retain(|id, _| live.contains(id));
    }
    frame.view = Some(cam);
}
