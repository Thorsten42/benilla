//! tortoise: what the rays of the drawn shadows' highest step meet ([`super::rays`]): the trees,
//! buildings and props that [`crate::static_gx`] holds round the eye, one structure on the graphics
//! chip for each of its regions and one over them all that says where each stands.
//!
//! A region's corners and triangles already lie on the chip, in Bevy's mesh buffers. Those cannot
//! be built from as they are, and asking for it would change every mesh buffer of the client, with
//! the setting on or off; so a region is copied aside on the chip, built from the copy, and the
//! copy dropped. Solid triangles are one part of a structure and those whose texture has holes
//! another: a ray asks the shader about the second alone, which reads the texture's alpha from a
//! layer of [`Masks`]. A region stands as it was until its new bake is built, so nothing flickers.

use std::ops::Range;

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::mesh::{RenderMesh, RenderMeshBufferInfo};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;

use super::rays::{RayPipelines, REACH};
use super::ShadesFrame;
use crate::static_gx::{GxCellDraw, GxItemDraw, GxKey, GxRegions};

/// How much farther off than [`REACH`] a region is kept once it is built, yards.
const KEPT: f32 = 100.0;
/// The rays are trusted from the moment every region this near is built, yards: what is missing
/// farther off throws no shadow here that anyone would miss for the second it takes.
const WHOLE_WITHIN: f32 = 250.0;
/// The most corners one frame builds structures from, but for a single region larger than that.
const CORNERS_A_FRAME: u32 = 300_000;
/// The structures one frame packs to their true size.
const PACKED_A_FRAME: usize = 16;
/// The scene's own space begins at whole multiples of this, yards, near the eye, so that a place
/// in it is a small number.
const SPACE: f32 = 1024.0;
/// A corner of [`crate::static_gx`]'s bake, and a packed triangle with holes, bytes.
const CORNER: u64 = 64;
const HOLE: u64 = 16;
/// The side of a layer of [`Masks`], texels: `rays_scene.wesl`'s `fs_mask` has the same.
const MASK: u32 = 256;

/// The parts of a buffer that are free: in order, and never two side by side.
#[derive(Default, Debug)]
struct Spans {
    free: Vec<Range<u32>>,
    /// Where the used part of the buffer ends.
    end: u32,
}

impl Spans {
    /// The first free part that holds `len`, or one past the end.
    fn take(&mut self, len: u32) -> Range<u32> {
        if let Some(i) = self.free.iter().position(|r| r.end - r.start >= len) {
            let at = self.free[i].start;
            self.free[i].start += len;
            if self.free[i].is_empty() {
                self.free.remove(i);
            }
            return at..at + len;
        }
        let at = match self.free.pop_if(|r| r.end == self.end) {
            Some(last) => last.start,
            None => self.end,
        };
        self.end = at + len;
        at..self.end
    }

    fn give(&mut self, span: Range<u32>) {
        if span.is_empty() {
            return;
        }
        let i = self.free.partition_point(|r| r.start < span.start);
        self.free.insert(i, span);
        if i + 1 < self.free.len() && self.free[i].end == self.free[i + 1].start {
            self.free[i].end = self.free.remove(i + 1).end;
        }
        if i > 0 && self.free[i - 1].end == self.free[i].start {
            self.free[i - 1].end = self.free.remove(i).end;
        }
    }
}

/// The alpha of every texture with holes, a layer each, at [`MASK`] texels a side. A layer is given
/// back only with all the others, when they run out ([`gather`]).
struct Masks {
    texture: Texture,
    view: TextureView,
    room: u32,
    layers: HashMap<AssetId<Image>, u32>,
}

impl Masks {
    fn new(device: &RenderDevice, room: u32) -> Self {
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("rays_masks"),
            size: Extent3d {
                width: MASK,
                height: MASK,
                depth_or_array_layers: room,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::R8Unorm,
            usage: TextureUsages::TEXTURE_BINDING
                | TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::COPY_SRC
                | TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: Some(TextureViewDimension::D2Array),
        });
        let view = texture.create_view(&TextureViewDescriptor {
            label: Some("rays_masks"),
            dimension: Some(TextureViewDimension::D2Array),
            ..default()
        });
        Self {
            texture,
            view,
            room,
            layers: HashMap::default(),
        }
    }

    /// Makes room for `need` layers, those there are copied over.
    fn reserve(&mut self, need: u32, device: &RenderDevice, encoder: &mut CommandEncoder) {
        if need <= self.room {
            return;
        }
        let most = device.limits().max_texture_array_layers;
        let mut wider = Self::new(device, need.next_power_of_two().min(most));
        let size = Extent3d {
            width: MASK,
            height: MASK,
            depth_or_array_layers: self.room,
        };
        encoder.copy_texture_to_texture(
            self.texture.as_image_copy(),
            wider.texture.as_image_copy(),
            size,
        );
        std::mem::swap(&mut wider.layers, &mut self.layers);
        *self = wider;
    }
}

/// A region's structure.
struct Built {
    /// The bake it was built from.
    mesh: AssetId<Mesh>,
    origin: Vec3,
    blas: Blas,
    /// Its triangles with holes among [`RayScene::holes`].
    holes: Range<u32>,
    /// Whether the structure is at its true size.
    packed: bool,
}

/// The scene.
#[derive(Resource)]
pub(super) struct RayScene {
    built: HashMap<GxKey, Built>,
    tlas: Option<Tlas>,
    /// How many regions [`Self::tlas`] has room for.
    room: u32,
    origin: Vec3,
    /// Sixteen bytes a triangle with holes (`rays_scene.wesl`'s `cs_holes`).
    holes: Buffer,
    spans: Spans,
    masks: Masks,
    /// Whether everything near the eye has been in it since the eye came here. What comes later
    /// throws no ray's shadow for the frame or two until it is in too, which shows less than every
    /// shadow changing its kind would.
    whole: bool,
}

/// What a frame's trace binds of the scene.
pub(super) struct SceneBindings<'a> {
    pub(super) tlas: &'a Tlas,
    pub(super) holes: &'a Buffer,
    pub(super) masks: &'a TextureView,
    /// Where the scene's own space begins in the world.
    pub(super) origin: Vec3,
}

fn holes_buffer(device: &RenderDevice, triangles: u32) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: Some("rays_holes"),
        size: u64::from(triangles) * HOLE,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl RayScene {
    /// An empty one, which holds next to nothing.
    pub(super) fn new(device: &RenderDevice) -> Self {
        Self {
            built: HashMap::default(),
            tlas: None,
            room: 0,
            origin: Vec3::ZERO,
            holes: holes_buffer(device, 1),
            spans: Spans::default(),
            masks: Masks::new(device, 1),
            whole: false,
        }
    }

    /// `None` until everything near the eye has been in it.
    pub(super) fn bindings(&self) -> Option<SceneBindings<'_>> {
        let tlas = self.tlas.as_ref()?;
        self.whole.then_some(SceneBindings {
            tlas,
            holes: &self.holes,
            masks: &self.masks.view,
            origin: self.origin,
        })
    }

    /// Room for the spans' end, what is there copied over.
    fn reserve_holes(&mut self, device: &RenderDevice, encoder: &mut CommandEncoder) {
        let have = self.holes.size();
        if u64::from(self.spans.end) * HOLE <= have {
            return;
        }
        let wider = holes_buffer(device, self.spans.end.next_power_of_two().max(1 << 16));
        encoder.copy_buffer_to_buffer(&self.holes, 0, &wider, 0, have);
        self.holes = wider;
    }

    /// The structure over all regions, from where each stands now.
    fn place(&mut self, device: &RenderDevice, centre: Vec3) {
        let count = self.built.len() as u32;
        if self.tlas.is_none() || count > self.room {
            self.room = count.next_power_of_two().max(256);
            self.tlas = Some(device.wgpu_device().create_tlas(&CreateTlasDescriptor {
                label: Some("rays_scene"),
                flags: AccelerationStructureFlags::PREFER_FAST_TRACE,
                update_mode: AccelerationStructureUpdateMode::Build,
                max_instances: self.room,
            }));
        }
        self.origin = space(centre);
        let tlas = self.tlas.as_mut().expect("made above");
        for slot in 0..self.room as usize {
            tlas[slot] = None;
        }
        for (slot, built) in self.built.values().enumerate() {
            let at = built.origin - self.origin;
            tlas[slot] = Some(TlasInstance::new(
                &built.blas,
                [
                    1.0, 0.0, 0.0, at.x, //
                    0.0, 1.0, 0.0, at.y, //
                    0.0, 0.0, 1.0, at.z,
                ],
                built.holes.start,
                0xff,
                0,
                // No flags. Bevy does not pass their type on, so it has no name to call it by here.
                std::iter::empty().collect(),
            ));
        }
    }
}

/// Where the scene's own space begins for a frame round `centre`.
fn space(centre: Vec3) -> Vec3 {
    let near = |v: f32| (v / SPACE).round() * SPACE;
    Vec3::new(near(centre.x), 0.0, near(centre.z))
}

/// How far the box of `half` round `middle` lies from `from`.
fn apart(from: Vec3, middle: Vec3, half: Vec3) -> f32 {
    ((from - middle).abs() - half).max(Vec3::ZERO).length()
}

fn away(centre: Vec3, region: &GxCellDraw) -> f32 {
    apart(
        centre,
        region.origin + Vec3::from(region.aabb.center),
        Vec3::from(region.aabb.half_extents),
    )
}

/// The index ranges of a region's items with holes, or of those without, neighbours joined.
fn runs(draws: &[GxItemDraw], holes: bool) -> Vec<Range<u32>> {
    let mut out: Vec<Range<u32>> = Vec::new();
    for item in draws {
        if (item.cutout && item.texture.is_some()) != holes || item.index_range.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.end == item.index_range.start => last.end = item.index_range.end,
            _ => out.push(item.index_range.clone()),
        }
    }
    out
}

fn count(runs: &[Range<u32>]) -> u32 {
    runs.iter().map(|r| r.end - r.start).sum()
}

/// A region on its way into the scene, and where its copy lies.
struct Job<'a> {
    key: GxKey,
    region: &'a GxCellDraw,
    solid: Vec<Range<u32>>,
    holed: Vec<Range<u32>>,
    first_corner: u32,
    corners: u32,
    first_index: u32,
}

/// What [`gather`] reads of the chip's own buffers and textures.
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct OnChip<'w> {
    meshes: Res<'w, RenderAssets<RenderMesh>>,
    allocator: Res<'w, MeshAllocator>,
    images: Res<'w, RenderAssets<GpuImage>>,
}

impl OnChip<'_> {
    /// How many corners a region has, once all of it is on the chip: before that the world does not
    /// draw it either ([`crate::static_gx`]).
    fn corners(&self, region: &GxCellDraw) -> Option<u32> {
        let id = region.mesh.id();
        let RenderMeshBufferInfo::Indexed {
            index_format: IndexFormat::Uint32,
            ..
        } = self.meshes.get(id)?.buffer_info
        else {
            return None;
        };
        let corners = self.allocator.mesh_vertex_slice(&id)?.range;
        pictures(region)
            .all(|t| self.images.get(t).is_some())
            .then_some(corners.end - corners.start)
    }
}

/// The textures with holes of a region, as often as its items have them.
fn pictures(region: &GxCellDraw) -> impl Iterator<Item = AssetId<Image>> + '_ {
    region
        .draws
        .iter()
        .filter(|item| item.cutout)
        .filter_map(|item| item.texture)
}

/// Brings the scene up to the frame: drops what is gone or far, builds what is new, nearest first,
/// and says anew where all of it stands when anything changed.
pub(super) fn gather(
    frame: Option<Res<ShadesFrame>>,
    gx: GxRegions,
    chip: OnChip,
    pipes: Option<Res<RayPipelines>>,
    scene: Option<ResMut<RayScene>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) {
    let (Some(pipes), Some(mut scene)) = (pipes, scene) else {
        return;
    };
    let scene = &mut *scene;
    let Some(frame) = frame.filter(|f| f.step.is_some_and(|s| s.rays)) else {
        if !scene.built.is_empty() || scene.masks.room > 1 {
            *scene = RayScene::new(&device);
        }
        return;
    };
    let centre = frame.centre;
    let held = scene.built.len();
    let spans = &mut scene.spans;
    scene.built.retain(|key, built| {
        let keep = gx
            .get(key)
            .is_some_and(|region| away(centre, region) < REACH + KEPT);
        if !keep {
            spans.give(built.holes.clone());
        }
        keep
    });
    let mut changed = held != scene.built.len() || scene.origin != space(centre);
    scene.whole &= !scene.built.is_empty();

    let mut due: Vec<(f32, u32, GxKey, &GxCellDraw)> = gx
        .iter()
        .filter(|(key, region)| {
            scene
                .built
                .get(key)
                .is_none_or(|b| b.mesh != region.mesh.id())
        })
        .filter_map(|(key, region)| {
            let away = away(centre, region);
            let corners = (away < REACH).then(|| chip.corners(region))??;
            Some((away, corners, key, region))
        })
        .collect();
    due.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut jobs: Vec<Job> = Vec::new();
    let mut masks: Vec<(u32, &GpuImage)> = Vec::new();
    let (mut corners, mut indices) = (0u32, 0u32);
    for &(_, size, key, region) in &due {
        if corners > 0 && corners + size > CORNERS_A_FRAME {
            break;
        }
        for texture in pictures(region) {
            let next = scene.masks.layers.len() as u32;
            scene.masks.layers.entry(texture).or_insert_with(|| {
                masks.push((next, chip.images.get(texture).expect("it is on the chip")));
                next
            });
        }
        let job = Job {
            key,
            region,
            solid: runs(&region.draws, false),
            holed: runs(&region.draws, true),
            first_corner: corners,
            corners: size,
            first_index: indices,
        };
        corners += size;
        indices += count(&job.solid) + count(&job.holed);
        jobs.push(job);
    }
    // A texture dropped and loaded anew takes another layer, so after hours of play they run out:
    // the scene starts over with those round the eye.
    if scene.masks.layers.len() as u32 > device.limits().max_texture_array_layers {
        *scene = RayScene::new(&device);
        return;
    }
    let (Some(mask_pipe), Some(holes_pipe)) = (
        cache.get_render_pipeline(pipes.mask),
        cache.get_compute_pipeline(pipes.holes),
    ) else {
        // The layers promised above are drawn when the pipelines are there.
        for (layer, _) in &masks {
            scene.masks.layers.retain(|_, l| l != layer);
        }
        return;
    };

    changed |= pack(&mut scene.built, &queue) || !jobs.is_empty();
    let near_ones = |built: &HashMap<GxKey, Built>| {
        !built.is_empty()
            && due
                .iter()
                .all(|(away, _, key, _)| *away > WHOLE_WITHIN || built.contains_key(key))
    };
    if !changed {
        scene.whole |= near_ones(&scene.built);
        return;
    }

    let wgpu = device.wgpu_device();
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
        label: Some("rays_scene"),
    });
    scene
        .masks
        .reserve(scene.masks.layers.len() as u32, &device, &mut encoder);
    for (layer, image) in &masks {
        draw_mask(
            &mut encoder,
            &device,
            &cache,
            &pipes,
            mask_pipe,
            &scene.masks,
            *layer,
            image,
        );
    }

    // The copies, and a structure each.
    let scratch = |label, size: u64| {
        device.create_buffer(&BufferDescriptor {
            label: Some(label),
            size: size.max(4),
            usage: BufferUsages::COPY_DST | BufferUsages::STORAGE | BufferUsages::BLAS_INPUT,
            mapped_at_creation: false,
        })
    };
    let corners_copy = scratch("rays_corners", u64::from(corners) * CORNER);
    let indices_copy = scratch("rays_indices", u64::from(indices) * 4);
    let mut spans = Vec::with_capacity(jobs.len());
    for job in &jobs {
        let id = job.region.mesh.id();
        let (Some(from_corners), Some(from_indices)) = (
            chip.allocator.mesh_vertex_slice(&id),
            chip.allocator.mesh_index_slice(&id),
        ) else {
            unreachable!("a resident mesh has both");
        };
        encoder.copy_buffer_to_buffer(
            from_corners.buffer,
            u64::from(from_corners.range.start) * CORNER,
            &corners_copy,
            u64::from(job.first_corner) * CORNER,
            u64::from(job.corners) * CORNER,
        );
        let mut to = job.first_index;
        for run in job.solid.iter().chain(&job.holed) {
            encoder.copy_buffer_to_buffer(
                from_indices.buffer,
                u64::from(from_indices.range.start + run.start) * 4,
                &indices_copy,
                u64::from(to) * 4,
                u64::from(run.end - run.start) * 4,
            );
            to += run.end - run.start;
        }
        spans.push(scene.spans.take(count(&job.holed) / 3));
    }
    scene.reserve_holes(&device, &mut encoder);
    for (job, span) in jobs.iter().zip(&spans) {
        if !span.is_empty() {
            pack_holes(
                &mut encoder,
                &device,
                &cache,
                &pipes,
                holes_pipe,
                scene,
                job,
                span,
                [&corners_copy, &indices_copy],
            );
        }
    }
    let made: Vec<(Blas, Vec<BlasTriangleGeometrySizeDescriptor>)> = jobs
        .iter()
        .map(|job| {
            let part = |indices: u32, flags| BlasTriangleGeometrySizeDescriptor {
                vertex_format: VertexFormat::Float32x3,
                vertex_count: job.corners,
                index_format: Some(IndexFormat::Uint32),
                index_count: Some(indices),
                flags,
            };
            let parts: Vec<_> = [
                (&job.solid, AccelerationStructureGeometryFlags::OPAQUE),
                (&job.holed, AccelerationStructureGeometryFlags::empty()),
            ]
            .into_iter()
            .map(|(runs, flags)| part(count(runs), flags))
            .filter(|part| part.index_count != Some(0))
            .collect();
            let blas = wgpu.create_blas(
                &CreateBlasDescriptor {
                    label: Some("rays_region"),
                    flags: AccelerationStructureFlags::PREFER_FAST_TRACE
                        | AccelerationStructureFlags::ALLOW_COMPACTION,
                    update_mode: AccelerationStructureUpdateMode::Build,
                },
                BlasGeometrySizeDescriptors::Triangles {
                    descriptors: parts.clone(),
                },
            );
            (blas, parts)
        })
        .collect();
    let entries: Vec<BlasBuildEntry> = jobs
        .iter()
        .zip(&made)
        .map(|(job, (blas, parts))| {
            let mut first = job.first_index;
            let geometries = parts
                .iter()
                .map(|size| {
                    let at = first;
                    first += size.index_count.unwrap_or(0);
                    BlasTriangleGeometry {
                        size,
                        vertex_buffer: &corners_copy,
                        first_vertex: job.first_corner,
                        vertex_stride: CORNER,
                        index_buffer: Some(&indices_copy),
                        first_index: Some(at),
                        transform_buffer: None,
                        transform_buffer_offset: None,
                    }
                })
                .collect();
            BlasBuildEntry {
                blas,
                geometry: BlasGeometries::TriangleGeometries(geometries),
            }
        })
        .collect();
    for ((job, (blas, _)), holes) in jobs.iter().zip(&made).zip(spans) {
        let new = Built {
            mesh: job.region.mesh.id(),
            origin: job.region.origin,
            blas: blas.clone(),
            holes,
            packed: false,
        };
        if let Some(old) = scene.built.insert(job.key, new) {
            scene.spans.give(old.holes);
        }
    }
    scene.place(&device, centre);
    scene.whole |= near_ones(&scene.built);
    encoder.build_acceleration_structures(&entries, scene.tlas.as_ref());
    queue.submit([encoder.finish()]);
    for (blas, _) in &made {
        blas.prepare_compaction_async(|_| {});
    }
    debug!(
        "rays: {} regions in the scene, {} built, {} triangles with holes, {} masks",
        scene.built.len(),
        jobs.len(),
        scene.spans.end,
        scene.masks.layers.len(),
    );
}

/// Packs some structures to their true size, about half of what they are built at; whether any.
fn pack(built: &mut HashMap<GxKey, Built>, queue: &RenderQueue) -> bool {
    let mut any = false;
    for region in built
        .values_mut()
        .filter(|b| !b.packed && b.blas.ready_for_compaction())
        .take(PACKED_A_FRAME)
    {
        region.blas = queue.compact_blas(&region.blas);
        region.packed = true;
        any = true;
    }
    any
}

/// Draws the alpha of `image` into its layer.
#[allow(clippy::too_many_arguments)]
fn draw_mask(
    encoder: &mut CommandEncoder,
    device: &RenderDevice,
    cache: &PipelineCache,
    pipes: &RayPipelines,
    pipeline: &RenderPipeline,
    masks: &Masks,
    layer: u32,
    image: &GpuImage,
) {
    let bind = device.create_bind_group(
        "rays_mask",
        &cache.get_bind_group_layout(&pipes.mask_layout),
        &BindGroupEntries::sequential((&image.texture_view, &pipes.sampler)),
    );
    let view = masks.texture.create_view(&TextureViewDescriptor {
        label: Some("rays_mask"),
        dimension: Some(TextureViewDimension::D2),
        base_array_layer: layer,
        array_layer_count: Some(1),
        ..default()
    });
    let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some("rays_mask"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Clear(default()),
                store: StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind, &[]);
    pass.draw(0..3, 0..1);
}

/// Packs the triangles with holes of `job` into their `span` of [`RayScene::holes`].
#[allow(clippy::too_many_arguments)]
fn pack_holes(
    encoder: &mut CommandEncoder,
    device: &RenderDevice,
    cache: &PipelineCache,
    pipes: &RayPipelines,
    pipeline: &ComputePipeline,
    scene: &RayScene,
    job: &Job,
    span: &Range<u32>,
    [corners, indices]: [&Buffer; 2],
) {
    let triangles = span.end - span.start;
    let uniform = device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some("rays_holes_job"),
        contents: bytemuck::cast_slice(&[
            job.first_index + count(&job.solid),
            triangles,
            job.first_corner,
            span.start,
        ]),
        usage: BufferUsages::UNIFORM,
    });
    let layers: Vec<u32> = job
        .region
        .draws
        .iter()
        .map(|item| {
            item.texture
                .and_then(|t| scene.masks.layers.get(&t).copied())
                .unwrap_or(0)
        })
        .collect();
    let layers = device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some("rays_holes_layers"),
        contents: bytemuck::cast_slice(&layers),
        usage: BufferUsages::STORAGE,
    });
    let bind = device.create_bind_group(
        "rays_holes",
        &cache.get_bind_group_layout(&pipes.holes_layout),
        &BindGroupEntries::sequential((
            uniform.as_entire_binding(),
            corners.as_entire_binding(),
            indices.as_entire_binding(),
            layers.as_entire_binding(),
            scene.holes.as_entire_binding(),
        )),
    );
    let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
        label: Some("rays_holes"),
        timestamp_writes: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind, &[]);
    pass.dispatch_workgroups(triangles.div_ceil(64), 1, 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_span_given_back_is_taken_again_and_neighbours_join() {
        let mut spans = Spans::default();
        let (a, b, c) = (spans.take(10), spans.take(20), spans.take(5));
        assert_eq!((a.clone(), b.clone(), c.clone()), (0..10, 10..30, 30..35));
        spans.give(a);
        spans.give(c);
        assert_eq!(spans.free, [0..10, 30..35]);
        // Too long for either: the last free part ends the buffer, so it grows from there.
        assert_eq!(spans.take(12), 30..42);
        assert_eq!(spans.end, 42);
        spans.give(b);
        assert_eq!((spans.free.len(), spans.free[0].clone()), (1, 0..30));
        assert_eq!(spans.take(30), 0..30);
        assert!(spans.free.is_empty());
        // Nothing has a place and takes none.
        spans.give(7..7);
        assert!(spans.free.is_empty() && spans.take(0).is_empty());
    }

    fn item(index_range: Range<u32>, cutout: bool, textured: bool) -> GxItemDraw {
        GxItemDraw {
            index_range,
            texture: textured.then(AssetId::default),
            cutout,
            two_sided: false,
            vertex_range: 0..0,
            group: None,
            order: 0,
            sidn: [0; 3],
            slot: 0,
        }
    }

    /// Every triangle is in one of the two parts, and one without a texture has no holes.
    #[test]
    fn a_region_falls_into_solid_triangles_and_those_with_holes() {
        let draws = [
            item(0..6, false, true),
            item(6..9, false, true),
            item(9..30, true, true),
            item(30..33, true, false),
            item(33..36, true, true),
            item(36..36, false, true),
        ];
        assert_eq!(runs(&draws, false), [0..9, 30..33]);
        assert_eq!(runs(&draws, true), [9..30, 33..36]);
        assert_eq!(count(&runs(&draws, false)) + count(&runs(&draws, true)), 36);
    }

    #[test]
    fn a_region_round_the_eye_is_no_way_off() {
        let (middle, half) = (Vec3::new(100.0, 0.0, 0.0), Vec3::new(50.0, 20.0, 50.0));
        assert_eq!(apart(Vec3::new(120.0, 5.0, -30.0), middle, half), 0.0);
        assert_eq!(apart(Vec3::new(0.0, 0.0, 0.0), middle, half), 50.0);
        assert_eq!(apart(Vec3::new(20.0, 60.0, 0.0), middle, half), 50.0);
    }

    /// A place keeps its small number while the eye walks about, and is never far from its space.
    #[test]
    fn the_scenes_own_space_begins_near_the_eye() {
        let at = Vec3::new(-9407.0, 60.0, 92.0);
        assert_eq!(space(at), space(at + Vec3::new(40.0, 300.0, -50.0)));
        assert!((at - space(at)).xz().abs().max_element() <= 0.5 * SPACE);
    }
}
