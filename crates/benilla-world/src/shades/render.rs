//! The shadows' picture on the graphics chip ([`super`]): its texture, the list of bodies that
//! cast, and the pass that draws both layers before the world.

use benilla_formats::ModelBlend;
use bevy::core_pipeline::core_3d::main_opaque_pass_3d;
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::diagnostic::FrameCount;
use bevy::mesh::{MeshVertexBufferLayoutRef, VertexAttributeDescriptor, VertexBufferLayout};
use bevy::pbr::{ViewShadowBindings, CORE_3D_SHADOW_MAP_FORMAT};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::mesh::{RenderMesh, RenderMeshBufferInfo};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    storage_buffer_read_only_sized, uniform_buffer_sized,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};

use super::{ShadesFrame, BODIES, ROWS};
use crate::billboard::BillboardCard;
use crate::mesh_tag;
use crate::model_render::{ModelKind, ModelPart};
use crate::rig_palette::{RigPalettes, RigPart};
use crate::static_gx::{self, GxCasters, StaticGxView};

/// The frame's rows and where the light buffer's rig regions begin.
const UNIFORM_BYTES: u64 = (ROWS as u64 + 1) * 16;

/// This frame's casting parts, each a mesh and the rig slot that poses it, sorted by mesh so that
/// equal ones are one draw.
#[derive(Resource, Default)]
struct Bodies(Vec<(AssetId<Mesh>, u32)>);

/// Takes the parts of bodies near the eye off the main world. In extraction, so that no system of
/// the main world has to stand before or after it.
#[allow(clippy::type_complexity)]
fn extract_bodies(
    mut out: ResMut<Bodies>,
    frame: Extract<Option<Res<ShadesFrame>>>,
    palettes: Extract<Option<Res<RigPalettes>>>,
    parts: Extract<
        Query<
            (
                &Mesh3d,
                &bevy::mesh::MeshTag,
                &ModelPart,
                &InheritedVisibility,
            ),
            (With<RigPart>, Without<BillboardCard>),
        >,
    >,
) {
    out.0.clear();
    let (Some(frame), Some(palettes)) = (frame.as_ref(), palettes.as_ref()) else {
        return;
    };
    let Some(step) = frame.step else {
        return;
    };
    for (mesh, tag, part, seen) in &parts {
        // Glows and glass throw no shadow, and a body that is mostly faded out has none either.
        if !seen.get()
            || !matches!(part.blend, ModelBlend::Opaque | ModelBlend::AlphaTest)
            || mesh_tag::alpha_of(tag.value) < 0.5
        {
            continue;
        }
        // A tree that moves stands with the trees; a gate or a chest with the bodies.
        let reach = match part.kind {
            ModelKind::Creature | ModelKind::GameObject => BODIES.min(step.reach),
            ModelKind::Doodad if step.still => step.reach,
            _ => continue,
        };
        let slot = mesh_tag::rig_of(tag.value);
        let Some(at) = palettes.origin(slot) else {
            continue;
        };
        let q = at - frame.centre;
        if q.dot(frame.axes[0]).abs().max(q.dot(frame.axes[1]).abs()) > reach + 6.0 {
            continue;
        }
        out.0.push((mesh.id(), u32::from(slot)));
    }
    out.0.sort_unstable();
}

/// The picture: layer 0 what stands, layer 1 bodies, at the steps that have one layer 2, what
/// stands round the eye, finer ([`super::Step::near`]), and last, at the highest step, what the
/// rays found for each pixel of the eye's own picture ([`super::rays`]).
#[derive(Resource)]
pub(crate) struct ShadesPicture {
    size: u32,
    texture: Texture,
    /// Every layer.
    pub(crate) view: TextureView,
    /// Those drawn from the light alone: for a view that is not the eye's, whose pixels are others.
    plain: TextureView,
    /// Whether the last layer is the rays'.
    rays: bool,
    layers: Vec<TextureView>,
    pub(crate) sampler: Sampler,
    /// What the layers of what stands were last drawn for; `None` = not yet.
    drawn: std::sync::Mutex<Option<(ShadesFrame, GxCasters)>>,
}

impl ShadesPicture {
    /// The picture for the eye's own view, or for the one the water mirrors.
    pub(crate) fn seen_by(&self, mirror: bool) -> &TextureView {
        if mirror {
            &self.plain
        } else {
            &self.view
        }
    }

    /// The rays' layer, at the step that has one.
    pub(super) fn rays_layer(&self) -> Option<&TextureView> {
        self.layers.last().filter(|_| self.rays)
    }

    fn new(device: &RenderDevice, size: u32, layers: u32, rays: bool) -> Self {
        let layers = layers + u32::from(rays);
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("shades"),
            size: Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: CORE_3D_SHADOW_MAP_FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: Some(TextureViewDimension::D2Array),
        });
        let layer = |i: u32| {
            texture.create_view(&TextureViewDescriptor {
                label: Some("shades_layer"),
                dimension: Some(TextureViewDimension::D2),
                base_array_layer: i,
                array_layer_count: Some(1),
                ..default()
            })
        };
        let array = |layers: u32| {
            texture.create_view(&TextureViewDescriptor {
                label: Some("shades_array"),
                dimension: Some(TextureViewDimension::D2Array),
                aspect: TextureAspect::DepthOnly,
                array_layer_count: Some(layers),
                ..default()
            })
        };
        Self {
            size,
            layers: (0..layers).map(layer).collect(),
            view: array(layers),
            plain: array(layers - u32::from(rays)),
            rays,
            sampler: device.create_sampler(&SamplerDescriptor {
                label: Some("shades_compare"),
                mag_filter: FilterMode::Linear,
                min_filter: FilterMode::Linear,
                compare: Some(CompareFunction::GreaterEqual),
                ..default()
            }),
            texture,
            drawn: std::sync::Mutex::new(None),
        }
    }
}

#[derive(Resource)]
pub(super) struct ShadesPipelines {
    frame_layout: BindGroupLayoutDescriptor,
    bodies_layout: BindGroupLayoutDescriptor,
    shader: Handle<Shader>,
    /// The frame's rows, and those of the finer picture round the eye.
    uniform: [Buffer; 2],
    /// By whether the texture's holes are cut out; queued with the static pass's layout.
    still: Option<[CachedRenderPipelineId; 2]>,
    bodies: HashMap<MeshVertexBufferLayoutRef, Option<CachedRenderPipelineId>>,
}

fn init(mut commands: Commands, device: Res<RenderDevice>, assets: Res<AssetServer>) {
    commands.insert_resource(ShadesPicture::new(&device, 1, 2, false));
    commands.insert_resource(ShadesPipelines {
        frame_layout: BindGroupLayoutDescriptor::new(
            "shades_frame_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::VERTEX_FRAGMENT,
                (
                    uniform_buffer_sized(false, std::num::NonZero::new(UNIFORM_BYTES)),
                    storage_buffer_read_only_sized(false, None),
                ),
            ),
        ),
        bodies_layout: BindGroupLayoutDescriptor::new(
            "shades_bodies_layout",
            &BindGroupLayoutEntries::single(
                ShaderStages::VERTEX,
                storage_buffer_read_only_sized(false, None),
            ),
        ),
        shader: assets.load("embedded://benilla_world/shaders/shades_cast.wesl"),
        uniform: ["shades_frame", "shades_frame_near"].map(|label| {
            device.create_buffer(&BufferDescriptor {
                label: Some(label),
                size: UNIFORM_BYTES,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        }),
        still: None,
        bodies: HashMap::default(),
    });
}

/// A depth-only pipeline of the picture. Both sides cast: a wall has often one side alone.
fn pipeline(
    label: &'static str,
    shader: &Handle<Shader>,
    layout: Vec<BindGroupLayoutDescriptor>,
    buffer: VertexBufferLayout,
    (entry, defs): (&'static str, Vec<bevy::shader::ShaderDefVal>),
    holes: bool,
) -> RenderPipelineDescriptor {
    RenderPipelineDescriptor {
        label: Some(label.into()),
        layout,
        vertex: VertexState {
            shader: shader.clone(),
            shader_defs: defs.clone(),
            entry_point: Some(entry.into()),
            buffers: vec![buffer],
            constants: Vec::new(),
        },
        fragment: holes.then(|| FragmentState {
            shader: shader.clone(),
            shader_defs: defs,
            entry_point: Some("holes".into()),
            targets: vec![],
            constants: Vec::new(),
        }),
        primitive: PrimitiveState {
            cull_mode: None,
            ..default()
        },
        depth_stencil: Some(DepthStencilState {
            format: CORE_3D_SHADOW_MAP_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::GreaterEqual),
            stencil: StencilState::default(),
            bias: DepthBiasState::default(),
        }),
        ..default()
    }
}

/// The frame's bodies on the chip: the rows, and one draw a mesh.
#[derive(Resource, Default)]
pub(super) struct BodyDraws {
    bind: Option<BindGroup>,
    draws: Vec<(AssetId<Mesh>, CachedRenderPipelineId, std::ops::Range<u32>)>,
}

#[allow(clippy::too_many_arguments)]
fn prepare(
    frame: Option<Res<ShadesFrame>>,
    bodies: Res<Bodies>,
    meshes: Res<RenderAssets<RenderMesh>>,
    mut picture: ResMut<ShadesPicture>,
    mut pipes: ResMut<ShadesPipelines>,
    mut out: ResMut<BodyDraws>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    eye: super::rays::RaysEye,
) {
    out.draws.clear();
    let step = frame.as_ref().and_then(|f| f.step);
    let near = step.and_then(|s| s.near());
    let layers = 2 + u32::from(near.is_some());
    // The rays' layer holds the eye's own picture, a texel a pixel.
    let eye = step.and_then(|s| eye.size(s));
    let size = step.map_or(1, |s| s.size.max(eye.map_or(0, |e| e.max_element())));
    let has = layers + u32::from(eye.is_some());
    if (picture.size, picture.layers.len()) != (size, has as usize) {
        *picture = ShadesPicture::new(&device, size, layers, eye.is_some());
    }
    let (Some(frame), Some(_)) = (frame, step) else {
        out.bind = None;
        return;
    };
    let mut rows = [[0.0; 4]; ROWS + 1];
    rows[..ROWS].copy_from_slice(&frame.rows());
    rows[ROWS] = frame.gaps();
    rows[ROWS - 1] = [
        crate::rig_palette::rig_table_region_offset(),
        crate::rig_palette::rig_origin_region_offset(),
        crate::rig_palette::palette_region_offset(),
        0,
    ]
    .map(|bytes| f32::from_bits(u32::try_from(bytes / 16).expect("a row of the light buffer")));
    queue.write_buffer(&pipes.uniform[0], 0, bytemuck::cast_slice(&rows));
    if let Some(finer) = near {
        // The same centre and depth, the two sides wider: what lies outside is cut away.
        for row in &mut rows[..2] {
            for v in &mut row[..3] {
                *v *= finer;
            }
        }
        queue.write_buffer(&pipes.uniform[1], 0, bytemuck::cast_slice(&rows));
    }

    let mut table: Vec<u32> = Vec::with_capacity(bodies.0.len());
    let mut at = 0;
    while at < bodies.0.len() {
        let mesh = bodies.0[at].0;
        let end = at
            + bodies.0[at..]
                .iter()
                .take_while(|(m, _)| *m == mesh)
                .count();
        if let Some(render_mesh) = meshes.get(mesh) {
            let layout = &render_mesh.layout;
            if !pipes.bodies.contains_key(layout) {
                let id = body_buffer(layout).map(|buffer| {
                    cache.queue_render_pipeline(pipeline(
                        "shades_body",
                        &pipes.shader,
                        vec![pipes.frame_layout.clone(), pipes.bodies_layout.clone()],
                        buffer,
                        ("body", vec!["SHADE_BODY".into()]),
                        false,
                    ))
                });
                pipes.bodies.insert(layout.clone(), id);
            }
            if let Some(Some(id)) = pipes.bodies.get(layout) {
                let first = table.len() as u32;
                table.extend(bodies.0[at..end].iter().map(|(_, slot)| *slot));
                out.draws.push((mesh, *id, first..table.len() as u32));
            }
        }
        at = end;
    }
    out.bind = (!table.is_empty()).then(|| {
        let buffer = device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("shades_bodies"),
            contents: bytemuck::cast_slice(&table),
            usage: BufferUsages::STORAGE,
        });
        device.create_bind_group(
            "shades_bodies",
            &cache.get_bind_group_layout(&pipes.bodies_layout),
            &BindGroupEntries::single(buffer.as_entire_binding()),
        )
    });
}

/// The posed part's place, joints and weights out of its interleaved vertices; `None` for a mesh
/// without joints, which casts nothing.
fn body_buffer(layout: &MeshVertexBufferLayoutRef) -> Option<VertexBufferLayout> {
    let at = |a: bevy::mesh::MeshVertexAttribute, location| -> VertexAttributeDescriptor {
        a.at_shader_location(location)
    };
    layout
        .0
        .get_layout(&[
            at(Mesh::ATTRIBUTE_POSITION, 0),
            at(benilla_assets::ATTRIBUTE_WOW_JOINT_INDEX, 1),
            at(benilla_assets::ATTRIBUTE_WOW_JOINT_WEIGHT, 2),
        ])
        .ok()
}

/// Puts the picture in the place of Bevy's own shadow maps, of which the world has none: every
/// mesh material then has it in its view's bind group, and none needs a binding of its own.
fn seat_picture(
    frame: Option<Res<ShadesFrame>>,
    picture: Res<ShadesPicture>,
    mut views: Query<(&mut ViewShadowBindings, &StaticGxView)>,
) {
    if frame.is_none_or(|f| f.step.is_none()) {
        return;
    }
    for (mut view, marker) in &mut views {
        view.directional_light_depth_texture = picture.texture.clone();
        view.directional_light_depth_texture_view = picture.seen_by(marker.mirror).clone();
    }
}

/// Draws the picture, once a frame and for every view of the world: the first of them, which is
/// the one the water mirrors while there is one.
#[allow(clippy::too_many_arguments)]
pub(super) fn shades_pass(
    _view: ViewQuery<&StaticGxView>,
    (count, mut done): (Res<FrameCount>, Local<Option<u32>>),
    frame: Option<Res<ShadesFrame>>,
    picture: Res<ShadesPicture>,
    pipes: Res<ShadesPipelines>,
    bodies: Res<BodyDraws>,
    light: Option<Res<crate::lighting::SharedLightBuffer>>,
    still: static_gx::GxCast,
    meshes: Res<RenderAssets<RenderMesh>>,
    allocator: Res<MeshAllocator>,
    cache: Res<PipelineCache>,
    mut context: RenderContext,
) {
    let (Some(frame), Some(light)) = (frame, light) else {
        return;
    };
    let Some(step) = frame.step else {
        return;
    };
    if done.replace(count.0) == Some(count.0) {
        return;
    }
    let [bind, near_bind] = [0, 1].map(|i| {
        context.render_device().create_bind_group(
            "shades_frame",
            &cache.get_bind_group_layout(&pipes.frame_layout),
            &BindGroupEntries::sequential((
                pipes.uniform[i].as_entire_binding(),
                light.0.as_entire_binding(),
            )),
        )
    });
    let diagnostics = context.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let attachment = |view| RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(Operations {
            // 0 is farthest from the light.
            load: LoadOp::Clear(0.0),
            store: StoreOp::Store,
        }),
        stencil_ops: None,
    };
    let mut drawn = picture.drawn.lock().expect("the pass alone holds it");
    if step.still {
        let pipelines = pipes
            .still
            .map(|ids| ids.map(|id| cache.get_render_pipeline(id)));
        let same = drawn
            .as_ref()
            .is_some_and(|(f, casters)| *f == *frame && *casters == *still.casters);
        if let (false, Some([Some(solid), Some(holes)])) = (same, pipelines) {
            let finer = step.near();
            let near = finer.map(|f| ("shades_near", 2, &near_bind, step.reach / f));
            let mut whole = true;
            for (label, layer, bind, reach) in [("shades_still", 0, &bind, step.reach)]
                .into_iter()
                .chain(near)
            {
                let mut pass = context.begin_tracked_render_pass(RenderPassDescriptor {
                    label: Some(label),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(attachment(&picture.layers[layer])),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                let span = diagnostics.pass_span(&mut pass, label);
                pass.set_bind_group(0, bind, &[]);
                whole &= still.draw(
                    &mut pass,
                    (&frame, reach),
                    [solid, holes],
                    &meshes,
                    &allocator,
                );
                span.end(&mut pass);
            }
            // A region whose textures are still on their way is drawn as soon as they are here.
            *drawn = whole.then(|| (*frame, still.casters.clone()));
        }
    } else {
        *drawn = None;
    }
    let mut pass = context.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("shades_bodies"),
        color_attachments: &[],
        depth_stencil_attachment: Some(attachment(&picture.layers[1])),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let Some(rows) = &bodies.bind else {
        return;
    };
    let span = diagnostics.pass_span(&mut pass, "shades_bodies");
    pass.set_bind_group(0, &bind, &[]);
    pass.set_bind_group(1, rows, &[]);
    for (id, pipeline, range) in &bodies.draws {
        let (Some(mesh), Some(pipeline), Some(vertices)) = (
            meshes.get(*id),
            cache.get_render_pipeline(*pipeline),
            allocator.mesh_vertex_slice(id),
        ) else {
            continue;
        };
        pass.set_render_pipeline(pipeline);
        pass.set_vertex_buffer(0, vertices.buffer.slice(..));
        match &mesh.buffer_info {
            RenderMeshBufferInfo::Indexed { index_format, .. } => {
                let Some(indices) = allocator.mesh_index_slice(id) else {
                    continue;
                };
                pass.set_index_buffer(indices.buffer.slice(..), *index_format);
                pass.draw_indexed(
                    indices.range.clone(),
                    i32::try_from(vertices.range.start).unwrap_or(0),
                    range.clone(),
                );
            }
            RenderMeshBufferInfo::NonIndexed => {
                pass.draw(vertices.range.clone(), range.clone());
            }
        }
    }
    span.end(&mut pass);
}

/// Queues the two pipelines of the first layer once the static pass has its layout, whatever the
/// setting: moved up in play, it then has its picture in the same frame, and no frame stands
/// without shadows between the baked ones and these.
fn queue_still(
    mut pipes: ResMut<ShadesPipelines>,
    layout: static_gx::GxCastLayout,
    cache: Res<PipelineCache>,
) {
    if pipes.still.is_some() {
        return;
    }
    let Some(cell) = layout.get() else {
        return;
    };
    let ids = [false, true].map(|holes| {
        cache.queue_render_pipeline(pipeline(
            "shades_still",
            &pipes.shader,
            vec![pipes.frame_layout.clone(), cell.clone()],
            static_gx::vertex_layout(),
            ("still", vec![]),
            holes,
        ))
    });
    pipes.still = Some(ids);
}

pub(super) fn build(app: &mut App) {
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app
        .init_resource::<Bodies>()
        .init_resource::<BodyDraws>()
        .init_resource::<GxCasters>()
        .add_systems(RenderStartup, init)
        .add_systems(ExtractSchedule, extract_bodies)
        .add_systems(
            Render,
            (
                (prepare, queue_still)
                    .chain()
                    .in_set(RenderSystems::PrepareResources),
                seat_picture
                    .in_set(RenderSystems::PrepareBindGroups)
                    .before(bevy::pbr::prepare_mesh_view_bind_groups),
            ),
        )
        .add_systems(
            Core3d,
            shades_pass
                .in_set(Core3dSystems::MainPass)
                .before(static_gx::static_gx_pass)
                .before(main_opaque_pass_3d),
        );
    super::rays::build(render_app);
}
