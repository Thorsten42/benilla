//! tortoise: the drawn shadows' highest step: whether the sun reaches a place is asked of the trees
//! and buildings themselves, with rays ([`super::ray_scene`]), in place of a picture taken from the
//! sun. Every leaf then throws its own shadow as far as [`REACH`], sharp where it is near what it
//! falls on and soft where it is far, which no picture's texels do.
//!
//! Three passes before the world: `rays_seen` draws the depth and the direction of what the eye
//! sees, `rays_trace` sends two rays a pixel toward the sun's disc, and `rays_smooth` takes
//! neighbours on one surface together and writes the light, with the distance it was found at, into
//! the last layer of [`super::ShadesPicture`]. The materials find it there by their own pixel
//! (`shade.wesl`'s `traced`); what is not in it, the ground cover, bodies and the view the water
//! mirrors, has the light's pictures as at the step below.
//!
//! It takes a chip and a driver with ray queries (`VK_KHR_ray_query` and its like). Without them
//! the step is the one below it.

use bevy::core_pipeline::core_3d::{main_opaque_pass_3d, CORE_3D_DEPTH_FORMAT};
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::ecs::system::SystemParam;
use bevy::mesh::{MeshVertexBufferLayoutRef, VertexBufferLayout};
use bevy::pbr::CORE_3D_SHADOW_MAP_FORMAT;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::mesh::{RenderMesh, RenderMeshBufferInfo};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    acceleration_structure, sampler, storage_buffer_read_only_sized, storage_buffer_sized,
    texture_2d, texture_2d_array, texture_depth_2d, uniform_buffer, uniform_buffer_sized,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Extract, ExtractSchedule, Render, RenderStartup, RenderSystems};

use super::ray_scene::{self, RayScene};
use super::render::shades_pass;
use super::{ShadesFrame, ShadesPicture};
use crate::static_gx::{self, StaticGxView};
use crate::terrain_stream::TerrainCell;

/// How far from the eye shadows are asked of the rays, yards; they fade over the last fifth of it.
/// `shade.wesl`'s `RAYS_REACH` is the same.
pub(super) const REACH: f32 = 500.0;
/// How wide the sun's disc is, the radius for a yard of distance: two thirds of the real one
/// (0.0047). By that one the leaves of a tall crown leave no shape on the ground, and a wood's
/// shade is one even patch.
const DISC: f32 = 0.003;
/// The uniform: nine rows of its own and the light's pictures' ([`super::ROWS`]).
const ROWS: usize = 9 + super::ROWS;
const BYTES: u64 = ROWS as u64 * 16;
const NORMAL: TextureFormat = TextureFormat::Rgba8Unorm;
const TRACED: TextureFormat = TextureFormat::Rg16Float;

/// A dial for a session, `$name`, within `range`.
fn dial(name: &str, otherwise: f32, range: std::ops::RangeInclusive<f32>) -> f32 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .map_or(otherwise, |v| v.clamp(*range.start(), *range.end()))
}

/// The layouts and pipelines; only on a chip with ray queries, so whether this is there says
/// whether the step has its rays.
#[derive(Resource)]
pub(super) struct RayPipelines {
    seen: Handle<Shader>,
    view_layout: BindGroupLayoutDescriptor,
    /// What stands, by whether its texture's holes are cut out and whether both sides show; queued
    /// with the static pass's layout.
    still: Option<[[CachedRenderPipelineId; 2]; 2]>,
    ground: HashMap<MeshVertexBufferLayoutRef, Option<CachedRenderPipelineId>>,
    trace_layout: BindGroupLayoutDescriptor,
    trace: CachedRenderPipelineId,
    smooth_layout: BindGroupLayoutDescriptor,
    smooth: CachedRenderPipelineId,
    pub(super) mask_layout: BindGroupLayoutDescriptor,
    pub(super) mask: CachedRenderPipelineId,
    pub(super) holes_layout: BindGroupLayoutDescriptor,
    pub(super) holes: CachedComputePipelineId,
    /// Repeats along both sides.
    pub(super) sampler: Sampler,
    uniform: Buffer,
    /// [`DISC`], or `$WOW_RAYS_DISC` for the session.
    disc: f32,
    test: f32,
}

fn init(
    mut commands: Commands,
    device: Res<RenderDevice>,
    assets: Res<AssetServer>,
    fullscreen: Res<FullscreenShader>,
    cache: Res<PipelineCache>,
) {
    if !device
        .features()
        .contains(WgpuFeatures::EXPERIMENTAL_RAY_QUERY)
    {
        info!("no ray queries on this graphics chip: Ultra shadows are drawn as Very High");
        return;
    }
    let load = |name: &str| assets.load(format!("embedded://benilla_world/shaders/{name}.wesl"));
    let (seen, scene, shade) = (load("rays_seen"), load("rays_scene"), load("rays_shade"));
    let uniform = || uniform_buffer_sized(false, std::num::NonZero::new(BYTES));
    let plain = || texture_2d(TextureSampleType::Float { filterable: false });
    let view_layout = BindGroupLayoutDescriptor::new(
        "rays_view_layout",
        &BindGroupLayoutEntries::single(
            ShaderStages::VERTEX_FRAGMENT,
            uniform_buffer::<ViewUniform>(true),
        ),
    );
    let trace_layout = BindGroupLayoutDescriptor::new(
        "rays_trace_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, uniform()),
                (1, texture_depth_2d()),
                (2, plain()),
                (3, acceleration_structure()),
                (4, storage_buffer_read_only_sized(false, None)),
                (
                    5,
                    texture_2d_array(TextureSampleType::Float { filterable: true }),
                ),
                (6, sampler(SamplerBindingType::Filtering)),
                (8, texture_2d_array(TextureSampleType::Depth)),
                (9, sampler(SamplerBindingType::Comparison)),
            ),
        ),
    );
    let smooth_layout = BindGroupLayoutDescriptor::new(
        "rays_smooth_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, uniform()),
                (1, texture_depth_2d()),
                (2, plain()),
                (7, plain()),
            ),
        ),
    );
    let mask_layout = BindGroupLayoutDescriptor::new(
        "rays_mask_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
            ),
        ),
    );
    let read = || storage_buffer_read_only_sized(false, None);
    let holes_layout = BindGroupLayoutDescriptor::new(
        "rays_holes_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer_sized(false, std::num::NonZero::new(16)),
                read(),
                read(),
                read(),
                storage_buffer_sized(false, None),
            ),
        ),
    );
    let whole =
        |label: &'static str, layout: &BindGroupLayoutDescriptor, shader: &Handle<Shader>| {
            RenderPipelineDescriptor {
                label: Some(label.into()),
                layout: vec![layout.clone()],
                vertex: fullscreen.to_vertex_state(),
                fragment: Some(FragmentState {
                    shader: shader.clone(),
                    shader_defs: vec![],
                    entry_point: Some(label.into()),
                    targets: vec![],
                    constants: Vec::new(),
                }),
                ..default()
            }
        };
    let onto = |mut pipeline: RenderPipelineDescriptor, format| {
        pipeline.fragment.as_mut().expect("it has one").targets = vec![Some(ColorTargetState {
            format,
            blend: None,
            write_mask: ColorWrites::ALL,
        })];
        pipeline
    };
    let trace = onto(whole("fs_trace", &trace_layout, &shade), TRACED);
    let mask = onto(
        whole("fs_mask", &mask_layout, &scene),
        TextureFormat::R8Unorm,
    );
    let smooth = RenderPipelineDescriptor {
        depth_stencil: Some(DepthStencilState {
            format: CORE_3D_SHADOW_MAP_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::Always),
            stencil: StencilState::default(),
            bias: DepthBiasState::default(),
        }),
        ..whole("fs_smooth", &smooth_layout, &shade)
    };
    let repeat = AddressMode::Repeat;
    commands.insert_resource(RayScene::new(&device));
    commands.insert_resource(RayPipelines {
        seen,
        view_layout,
        still: None,
        ground: HashMap::default(),
        trace: cache.queue_render_pipeline(trace),
        smooth: cache.queue_render_pipeline(smooth),
        mask: cache.queue_render_pipeline(mask),
        holes: cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("rays_holes".into()),
            layout: vec![holes_layout.clone()],
            shader: scene,
            entry_point: Some("cs_holes".into()),
            ..default()
        }),
        trace_layout,
        smooth_layout,
        mask_layout,
        holes_layout,
        sampler: device.create_sampler(&SamplerDescriptor {
            label: Some("rays_masks"),
            min_filter: FilterMode::Linear,
            mag_filter: FilterMode::Linear,
            mipmap_filter: MipmapFilterMode::Linear,
            address_mode_u: repeat,
            address_mode_v: repeat,
            ..default()
        }),
        uniform: device.create_buffer(&BufferDescriptor {
            label: Some("rays_uniform"),
            size: BYTES,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }),
        disc: dial("WOW_RAYS_DISC", DISC, 0.0..=0.1),
        test: dial("WOW_RAYS_TEST", 0.0, 0.0..=7.0),
    });
}

/// A pipeline of `rays_seen`.
fn seen_pipeline(
    pipes: &RayPipelines,
    layout: Vec<BindGroupLayoutDescriptor>,
    buffer: VertexBufferLayout,
    (entry, defs): (&'static str, &[&'static str]),
    two_sided: bool,
) -> RenderPipelineDescriptor {
    let defs: Vec<bevy::shader::ShaderDefVal> = defs.iter().map(|&d| d.into()).collect();
    RenderPipelineDescriptor {
        label: Some("rays_seen".into()),
        layout,
        vertex: VertexState {
            shader: pipes.seen.clone(),
            shader_defs: defs.clone(),
            entry_point: Some(entry.into()),
            buffers: vec![buffer],
            constants: Vec::new(),
        },
        fragment: Some(FragmentState {
            shader: pipes.seen.clone(),
            shader_defs: defs,
            entry_point: Some("seen".into()),
            targets: vec![Some(ColorTargetState {
                format: NORMAL,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
            constants: Vec::new(),
        }),
        primitive: PrimitiveState {
            cull_mode: (!two_sided).then_some(Face::Back),
            ..default()
        },
        depth_stencil: Some(DepthStencilState {
            format: CORE_3D_DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::GreaterEqual),
            stencil: StencilState::default(),
            bias: DepthBiasState::default(),
        }),
        ..default()
    }
}

/// The land the eye sees: the near ground's pieces, whose corners are places in the world.
#[derive(Resource, Default)]
struct Ground(Vec<AssetId<Mesh>>);

fn extract_ground(
    mut out: ResMut<Ground>,
    frame: Extract<Option<Res<ShadesFrame>>>,
    cells: Extract<Query<(&Mesh3d, &ViewVisibility), With<TerrainCell>>>,
) {
    out.0.clear();
    if !frame
        .as_ref()
        .is_some_and(|f| f.step.is_some_and(|s| s.rays))
    {
        return;
    }
    out.0.extend(
        cells
            .iter()
            .filter(|(_, seen)| seen.get())
            .map(|(m, _)| m.id()),
    );
}

/// What the eye sees and what the rays found there, as large as the eye's own picture.
struct Targets {
    size: UVec2,
    depth: TextureView,
    normal: TextureView,
    traced: TextureView,
}

impl Targets {
    fn new(device: &RenderDevice, size: UVec2) -> Self {
        let view = |label, format| {
            device
                .create_texture(&TextureDescriptor {
                    label: Some(label),
                    size: Extent3d {
                        width: size.x,
                        height: size.y,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format,
                    usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&TextureViewDescriptor::default())
        };
        Self {
            size,
            depth: view("rays_seen_depth", CORE_3D_DEPTH_FORMAT),
            normal: view("rays_seen_normal", NORMAL),
            traced: view("rays_traced", TRACED),
        }
    }
}

#[derive(Resource, Default)]
struct RayTargets(Option<Targets>);

/// The eye's picture, while the step has rays and the chip can send them.
#[derive(SystemParam)]
pub(super) struct RaysEye<'w, 's> {
    pipes: Option<Res<'w, RayPipelines>>,
    views: Query<'w, 's, (&'static ViewTarget, &'static StaticGxView)>,
}

impl RaysEye<'_, '_> {
    /// Its size, pixels.
    pub(super) fn size(&self, step: super::Step) -> Option<UVec2> {
        if !step.rays || self.pipes.is_none() {
            return None;
        }
        let (target, _) = self.views.iter().find(|(_, view)| !view.mirror)?;
        let size = target.main_texture().size();
        Some(UVec2::new(size.width, size.height))
    }
}

/// Makes the textures and queues the pipelines the frame's own meshes ask for.
fn prepare(
    frame: Option<Res<ShadesFrame>>,
    eye: RaysEye,
    mut targets: ResMut<RayTargets>,
    device: Res<RenderDevice>,
) {
    let size = frame.and_then(|f| eye.size(f.step?));
    if targets.0.as_ref().map(|t| t.size) != size {
        targets.0 = size.map(|size| Targets::new(&device, size));
    }
}

fn queue_seen(
    frame: Option<Res<ShadesFrame>>,
    pipes: Option<ResMut<RayPipelines>>,
    ground: Res<Ground>,
    meshes: Res<RenderAssets<RenderMesh>>,
    layout: static_gx::GxCastLayout,
    cache: Res<PipelineCache>,
) {
    let Some(mut pipes) = pipes else {
        return;
    };
    if !frame.is_some_and(|f| f.step.is_some_and(|s| s.rays)) {
        return;
    }
    if let (None, Some(cell)) = (pipes.still, layout.get()) {
        let still = [&[][..], &["GX_CUTOUT"]].map(|defs| {
            [false, true].map(|two_sided| {
                cache.queue_render_pipeline(seen_pipeline(
                    &pipes,
                    vec![pipes.view_layout.clone(), cell.clone()],
                    static_gx::vertex_layout(),
                    ("still", defs),
                    two_sided,
                ))
            })
        });
        pipes.still = Some(still);
    }
    for mesh in ground.0.iter().filter_map(|id| meshes.get(*id)) {
        if pipes.ground.contains_key(&mesh.layout) {
            continue;
        }
        let buffer = mesh.layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_NORMAL.at_shader_location(1),
        ]);
        let id = buffer.ok().map(|buffer| {
            cache.queue_render_pipeline(seen_pipeline(
                &pipes,
                vec![pipes.view_layout.clone()],
                buffer,
                ("ground", &["RAYS_GROUND"]),
                false,
            ))
        });
        pipes.ground.insert(mesh.layout.clone(), id);
    }
}

/// `rays_shade.wesl`'s `Rays`.
fn rows(
    clip_from_view: Mat4,
    turn: Quat,
    eye: Vec3,
    size: UVec2,
    origin: Vec3,
    frame: &ShadesFrame,
    disc: f32,
) -> [[f32; 4]; ROWS] {
    let p = clip_from_view;
    let size = size.as_vec2();
    let corner = Vec3::new(
        (p.z_axis.x - 1.0) / p.x_axis.x,
        (p.z_axis.y + 1.0) / p.y_axis.y,
        -1.0,
    );
    let across = Vec3::X * (2.0 / (size.x * p.x_axis.x));
    let down = Vec3::NEG_Y * (2.0 / (size.y * p.y_axis.y));
    let row = |v: Vec3, w: f32| [v.x, v.y, v.z, w];
    let [side, over, to] = frame.axes;
    let own = [
        row(turn * corner, 0.0),
        row(turn * across, p.z_axis.z),
        row(turn * down, p.w_axis.z),
        row(eye - origin, REACH),
        row(to, disc),
        row(side, 0.0),
        row(over, 0.0),
        frame.gaps(),
        row(origin, 0.0),
    ];
    let mut rows = [[0.0; 4]; ROWS];
    rows[..own.len()].copy_from_slice(&own);
    rows[own.len()..].copy_from_slice(&frame.rows());
    rows
}

/// What the passes read of the world.
#[derive(SystemParam)]
struct Seen<'w> {
    ground: Res<'w, Ground>,
    still: static_gx::GxCast<'w>,
    meshes: Res<'w, RenderAssets<RenderMesh>>,
    allocator: Res<'w, MeshAllocator>,
}

impl Seen<'_> {
    /// Draws it; the view's bind group is set.
    fn draw<'a>(
        &'a self,
        pass: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        pipes: &RayPipelines,
        still: [[&'a RenderPipeline; 2]; 2],
        cache: &'a PipelineCache,
    ) {
        self.still
            .draw_seen(pass, still, &self.meshes, &self.allocator);
        for id in &self.ground.0 {
            let Some(mesh) = self.meshes.get(*id) else {
                continue;
            };
            let pipeline = pipes.ground.get(&mesh.layout).copied().flatten();
            let (Some(pipeline), Some(vertices)) = (
                pipeline.and_then(|id| cache.get_render_pipeline(id)),
                self.allocator.mesh_vertex_slice(id),
            ) else {
                continue;
            };
            pass.set_render_pipeline(pipeline);
            pass.set_vertex_buffer(0, vertices.buffer.slice(..));
            match &mesh.buffer_info {
                RenderMeshBufferInfo::Indexed { index_format, .. } => {
                    let Some(indices) = self.allocator.mesh_index_slice(id) else {
                        continue;
                    };
                    pass.set_index_buffer(indices.buffer.slice(..), *index_format);
                    pass.draw_indexed(
                        indices.range.clone(),
                        i32::try_from(vertices.range.start).unwrap_or(0),
                        0..1,
                    );
                }
                RenderMeshBufferInfo::NonIndexed => pass.draw(vertices.range.clone(), 0..1),
            }
        }
    }
}

/// The three passes, for the eye's own view. Until all they need is there the layer stays empty,
/// and the materials read the light's pictures.
#[allow(clippy::too_many_arguments)]
fn rays_pass(
    view: ViewQuery<(&StaticGxView, &ExtractedView, &ViewUniformOffset)>,
    frame: Option<Res<ShadesFrame>>,
    picture: Res<ShadesPicture>,
    targets: Res<RayTargets>,
    pipes: Option<Res<RayPipelines>>,
    scene: Option<Res<RayScene>>,
    seen: Seen,
    views: Res<ViewUniforms>,
    cache: Res<PipelineCache>,
    queue: Res<RenderQueue>,
    mut context: RenderContext,
) {
    let (marker, view, offset) = view.into_inner();
    let (Some(frame), Some(targets), Some(layer)) = (frame, &targets.0, picture.rays_layer())
    else {
        return;
    };
    if marker.mirror {
        return;
    }
    let light = |load| RenderPassDepthStencilAttachment {
        view: layer,
        depth_ops: Some(Operations {
            load,
            store: StoreOp::Store,
        }),
        stencil_ops: None,
    };
    let ready = (|| {
        let (pipes, scene) = (pipes.as_deref()?, scene.as_deref()?.bindings()?);
        let [[a, b], [c, d]] = pipes.still?;
        let get = |id| cache.get_render_pipeline(id);
        let still = [[get(a)?, get(b)?], [get(c)?, get(d)?]];
        Some((
            pipes,
            scene,
            still,
            get(pipes.trace)?,
            get(pipes.smooth)?,
            views.uniforms.binding()?,
        ))
    })();
    let Some((pipes, scene, still, trace, smooth, view_binding)) = ready else {
        context.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("rays_none"),
            color_attachments: &[],
            depth_stencil_attachment: Some(light(LoadOp::Clear(0.0))),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        return;
    };
    let mut rows = rows(
        view.clip_from_view,
        view.world_from_view.rotation(),
        view.world_from_view.translation(),
        targets.size,
        scene.origin,
        &frame,
        pipes.disc,
    );
    rows[0][3] = pipes.test;
    queue.write_buffer(&pipes.uniform, 0, bytemuck::cast_slice(&rows));

    let device = context.render_device().clone();
    let layout = |l: &BindGroupLayoutDescriptor| cache.get_bind_group_layout(l);
    let view_bind = device.create_bind_group(
        "rays_view",
        &layout(&pipes.view_layout),
        &BindGroupEntries::single(view_binding),
    );
    let trace_bind = device.create_bind_group(
        "rays_trace",
        &layout(&pipes.trace_layout),
        &BindGroupEntries::with_indices((
            (0, pipes.uniform.as_entire_binding()),
            (1, &targets.depth),
            (2, &targets.normal),
            (3, scene.tlas.as_binding()),
            (4, scene.holes.as_entire_binding()),
            (5, scene.masks),
            (6, &pipes.sampler),
            (8, picture.seen_by(true)),
            (9, &picture.sampler),
        )),
    );
    let smooth_bind = device.create_bind_group(
        "rays_smooth",
        &layout(&pipes.smooth_layout),
        &BindGroupEntries::with_indices((
            (0, pipes.uniform.as_entire_binding()),
            (1, &targets.depth),
            (2, &targets.normal),
            (7, &targets.traced),
        )),
    );
    let diagnostics = context.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let colour = |view, clear: LinearRgba| RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: Operations {
            load: LoadOp::Clear(clear.into()),
            store: StoreOp::Store,
        },
    };

    let mut pass = context.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("rays_seen"),
        color_attachments: &[Some(colour(&targets.normal, LinearRgba::NONE))],
        depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
            view: &targets.depth,
            depth_ops: Some(Operations {
                load: LoadOp::Clear(0.0),
                store: StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let span = diagnostics.pass_span(&mut pass, "rays_seen");
    pass.set_bind_group(0, &view_bind, &[offset.offset]);
    seen.draw(&mut pass, pipes, still, &cache);
    span.end(&mut pass);
    drop(pass);

    let all = LinearRgba::new(1.0, 0.0, 0.0, 0.0);
    let mut pass = context.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("rays_trace"),
        color_attachments: &[Some(colour(&targets.traced, all))],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let span = diagnostics.pass_span(&mut pass, "rays_trace");
    pass.set_render_pipeline(trace);
    pass.set_bind_group(0, &trace_bind, &[]);
    pass.draw(0..3, 0..1);
    span.end(&mut pass);
    drop(pass);

    let mut pass = context.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("rays_smooth"),
        color_attachments: &[],
        depth_stencil_attachment: Some(light(LoadOp::Clear(0.0))),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let span = diagnostics.pass_span(&mut pass, "rays_smooth");
    let size = targets.size.as_vec2();
    pass.set_viewport(0.0, 0.0, size.x, size.y, 0.0, 1.0);
    pass.set_render_pipeline(smooth);
    pass.set_bind_group(0, &smooth_bind, &[]);
    pass.draw(0..3, 0..1);
    span.end(&mut pass);
}

pub(super) fn build(render_app: &mut SubApp) {
    render_app
        .init_resource::<Ground>()
        .init_resource::<RayTargets>()
        .add_systems(RenderStartup, init)
        .add_systems(ExtractSchedule, extract_ground)
        .add_systems(
            Render,
            (prepare, queue_seen, ray_scene::gather).in_set(RenderSystems::PrepareResources),
        )
        .add_systems(
            Core3d,
            rays_pass
                .in_set(Core3dSystems::MainPass)
                .after(shades_pass)
                .before(static_gx::static_gx_pass)
                .before(main_opaque_pass_3d),
        );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shader finds a surface again from its pixel and its depth: a place in the world goes
    /// through the eye's projection to both, and the rows lead back to it.
    #[test]
    fn a_pixel_and_its_depth_lead_back_to_the_place() {
        let size = UVec2::new(1920, 1200);
        let proj = bevy::math::proj::perspective_infinite_reverse(1.1, 1.6, 0.2);
        // Off the middle too, as a view has it that is shifted by a part of a pixel.
        let mut shifted = proj;
        shifted.z_axis.x = 0.013;
        shifted.z_axis.y = -0.021;
        let eye = Vec3::new(-9407.0, 60.0, 92.0);
        let origin = Vec3::new(-9216.0, 0.0, 0.0);
        let view = Transform::from_translation(eye)
            .looking_to(Vec3::new(0.3, -0.2, 0.9), Vec3::Y)
            .rotation;
        let frame = ShadesFrame::of(5.0, eye, Vec3::new(0.6, -0.5, 0.6), 1.0);
        for proj in [proj, shifted] {
            let rows = rows(proj, view, eye, size, origin, &frame, DISC);
            let xyz = |i: usize| Vec3::from_slice(&rows[i][..3]);
            for local in [
                Vec3::new(0.0, 0.0, -3.0),
                Vec3::new(4.0, -2.0, -17.0),
                Vec3::new(-90.0, 55.0, -300.0),
            ] {
                let clip = proj * local.extend(1.0);
                let ndc = clip.truncate() / clip.w;
                let px = Vec2::new(0.5 + 0.5 * ndc.x, 0.5 - 0.5 * ndc.y) * size.as_vec2();
                let way = xyz(0) + xyz(1) * px.x + xyz(2) * px.y;
                let deep = rows[2][3] / (ndc.z + rows[1][3]);
                let found = xyz(3) + way * deep + origin;
                let at = eye + view * local;
                assert!(found.distance(at) < 0.02, "{found} for {at}");
            }
        }
    }

    /// The rows the shader reads beside the eye's: the way to the sun and two across its disc.
    #[test]
    fn the_disc_lies_across_the_way_to_the_sun() {
        let frame = ShadesFrame::of(5.0, Vec3::ZERO, Vec3::new(0.6, -0.5, 0.6), 1.0);
        let proj = bevy::math::proj::perspective_infinite_reverse(1.1, 1.6, 0.2);
        let rows = rows(
            proj,
            Quat::IDENTITY,
            Vec3::ZERO,
            UVec2::splat(64),
            Vec3::ZERO,
            &frame,
            DISC,
        );
        let [to, side, over] = [4, 5, 6].map(|i| Vec3::from_slice(&rows[i][..3]));
        for v in [to, side, over] {
            assert!((v.length() - 1.0).abs() < 1e-4);
        }
        assert!(to.dot(side).abs() < 1e-4 && to.dot(over).abs() < 1e-4);
        assert!(side.dot(over).abs() < 1e-4 && to.y > 0.0);
        assert_eq!((rows[3][3], rows[4][3]), (REACH, DISC));
    }
}
