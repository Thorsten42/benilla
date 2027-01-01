//! tortoise: what `static_gx` holds, drawn into the shadows' picture ([`crate::shades`]): the
//! trees, buildings and props whose bounds reach into its frame, whether the eye sees them or not.

use bevy::ecs::system::SystemParam;

use super::*;
use crate::shades::ShadesFrame;

/// The regions that cast into this frame, near or far from the eye's own view, and which bake of
/// each: compared to tell whether the picture still holds.
#[derive(Resource, Clone, Default, PartialEq)]
pub(crate) struct GxCasters {
    pub(super) cells: Vec<((i32, i32), AssetId<Mesh>, u32)>,
    pub(super) wmos: Vec<(Entity, AssetId<Mesh>, u32)>,
    pub(super) props: Vec<(Entity, AssetId<Mesh>, u32)>,
}

/// Whether a region of `half` round `centre` lies in the picture's square; how far toward the
/// light it stands does not matter.
fn reaches(frame: &ShadesFrame, reach: f32, centre: Vec3, half: Vec3) -> bool {
    let q = centre - frame.centre;
    frame.axes[..2]
        .iter()
        .all(|axis| q.dot(*axis).abs() - half.dot(axis.abs()) < reach)
}

impl GxCasters {
    /// This frame's casters out of the published regions; none without a picture of what stands.
    pub(super) fn find(&mut self, gx: &GxWorld, frame: Option<&ShadesFrame>) {
        self.cells.clear();
        self.wmos.clear();
        self.props.clear();
        let Some((frame, step)) = frame.and_then(|f| Some((f, f.step?))) else {
            return;
        };
        if !step.still {
            return;
        }
        let casts = |draw: &GxCellDraw| {
            let centre = draw.origin + Vec3::from(draw.aabb.center);
            reaches(
                frame,
                step.reach,
                centre,
                Vec3::from(draw.aabb.half_extents),
            )
        };
        for (cell, draw) in &gx.cells {
            if casts(draw) {
                self.cells.push((*cell, draw.mesh.id(), draw.killed_rev));
            }
        }
        for (of, to) in [(&gx.wmos, &mut self.wmos), (&gx.props, &mut self.props)] {
            for (entity, draw) in of {
                if casts(draw) {
                    to.push((*entity, draw.mesh.id(), draw.killed_rev));
                }
            }
            to.sort_unstable();
        }
        self.cells.sort_unstable();
    }
}

/// The static pass's regions, for the shadows' pass.
#[derive(SystemParam)]
pub(crate) struct GxCast<'w> {
    pub(crate) casters: Res<'w, GxCasters>,
    gx: Res<'w, GxWorld>,
    cache: Res<'w, GxGpuCache>,
}

impl GxCast<'_> {
    /// Draws every caster, solid batches and those with holes each through their own of the two
    /// `pipelines`, as far as it lies within `reach` of the frame's centre. `false` when a region is not on the chip yet.
    pub(crate) fn draw<'a>(
        &'a self,
        pass: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        (frame, reach): (&ShadesFrame, f32),
        pipelines: [&'a RenderPipeline; 2],
        meshes: &RenderAssets<RenderMesh>,
        allocator: &'a MeshAllocator,
    ) -> bool {
        let mut whole = true;
        let cells = self
            .casters
            .cells
            .iter()
            .map(|(cell, ..)| Some((self.cache.cells.get(cell)?, self.gx.cells.get(cell)?)));
        let wmos =
            self.casters.wmos.iter().map(|(entity, ..)| {
                Some((self.cache.wmos.get(entity)?, self.gx.wmos.get(entity)?))
            });
        let props =
            self.casters.props.iter().map(|(entity, ..)| {
                Some((self.cache.props.get(entity)?, self.gx.props.get(entity)?))
            });
        for region in cells.chain(wmos).chain(props) {
            let Some((gpu, draw)) = region else {
                whole = false;
                continue;
            };
            let id = draw.mesh.id();
            let (Some(mesh), Some(vertices), Some(indices)) = (
                meshes.get(id),
                allocator.mesh_vertex_slice(&id),
                allocator.mesh_index_slice(&id),
            ) else {
                whole = false;
                continue;
            };
            let bevy::render::mesh::RenderMeshBufferInfo::Indexed { index_format, .. } =
                &mesh.buffer_info
            else {
                continue;
            };
            pass.set_vertex_buffer(0, vertices.buffer.slice(..));
            pass.set_index_buffer(indices.buffer.slice(..), *index_format);
            for run in &gpu.runs {
                // A city is one region: only its groups in the picture are drawn.
                let bound = run
                    .group
                    .and_then(|g| draw.groups.iter().find(|(key, _)| *key == g));
                if bound.is_some_and(|(_, aabb)| {
                    let centre = draw.origin + Vec3::from(aabb.center);
                    !reaches(frame, reach, centre, Vec3::from(aabb.half_extents))
                }) {
                    continue;
                }
                pass.set_render_pipeline(pipelines[usize::from(run.cutout)]);
                pass.set_bind_group(1, &gpu.bind_groups[run.slot].1, &[]);
                pass.draw_indexed(
                    (indices.range.start + run.index_range.start)
                        ..(indices.range.start + run.index_range.end),
                    i32::try_from(vertices.range.start).unwrap_or(0),
                    0..1,
                );
            }
        }
        whole
    }
}

/// Which of the retained regions: a cell of the map's doodads, a building, or a building's props.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum GxKey {
    Cell((i32, i32)),
    Wmo(Entity),
    Prop(Entity),
}

/// The retained world itself, for the scene the rays meet ([`crate::shades`]).
#[derive(SystemParam)]
pub(crate) struct GxRegions<'w>(Res<'w, GxWorld>);

impl GxRegions<'_> {
    /// Every published region, wherever it stands.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (GxKey, &GxCellDraw)> {
        let cells = self.0.cells.iter();
        let wmos = self.0.wmos.iter();
        let props = self.0.props.iter();
        cells
            .map(|(k, d)| (GxKey::Cell(*k), &**d))
            .chain(wmos.map(|(k, d)| (GxKey::Wmo(*k), &**d)))
            .chain(props.map(|(k, d)| (GxKey::Prop(*k), &**d)))
    }

    pub(crate) fn get(&self, key: &GxKey) -> Option<&GxCellDraw> {
        match key {
            GxKey::Cell(k) => self.0.cells.get(k),
            GxKey::Wmo(k) => self.0.wmos.get(k),
            GxKey::Prop(k) => self.0.props.get(k),
        }
        .map(|d| &**d)
    }
}

impl GxCast<'_> {
    /// Draws what the eye sees, the list [`static_gx_pass`] draws, through `pipelines`, by whether
    /// a texture's holes are cut out and whether both sides show.
    pub(crate) fn draw_seen<'a>(
        &'a self,
        pass: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        pipelines: [[&'a RenderPipeline; 2]; 2],
        meshes: &RenderAssets<RenderMesh>,
        allocator: &'a MeshAllocator,
    ) {
        let (gx, cache) = (&self.gx, &self.cache);
        let wmos = gx
            .visible_wmos
            .iter()
            .map(|(e, sel)| (cache.wmos.get(e), gx.wmos.get(e), Some(sel)));
        let doodads = gx.visible.iter().map(|vis| match vis {
            GxDoodadVis::Cell(c) => (cache.cells.get(c), gx.cells.get(c), None),
            GxDoodadVis::Prop(e, sel) => (cache.props.get(e), gx.props.get(e), Some(sel)),
        });
        for region in wmos.chain(doodads) {
            let (Some(gpu), Some(draw), sel) = region else {
                continue;
            };
            let id = draw.mesh.id();
            let (Some(mesh), Some(vertices), Some(indices)) = (
                meshes.get(id),
                allocator.mesh_vertex_slice(&id),
                allocator.mesh_index_slice(&id),
            ) else {
                continue;
            };
            let bevy::render::mesh::RenderMeshBufferInfo::Indexed { index_format, .. } =
                &mesh.buffer_info
            else {
                continue;
            };
            pass.set_vertex_buffer(0, vertices.buffer.slice(..));
            pass.set_index_buffer(indices.buffer.slice(..), *index_format);
            for run in &gpu.runs {
                if let (Some(sel), Some(group)) = (sel, run.group) {
                    if !sel.drawn.get(usize::from(group)).copied().unwrap_or(false) {
                        continue;
                    }
                }
                let pipeline = pipelines[usize::from(run.cutout)][usize::from(run.two_sided)];
                pass.set_render_pipeline(pipeline);
                pass.set_bind_group(1, &gpu.bind_groups[run.slot].1, &[]);
                pass.draw_indexed(
                    (indices.range.start + run.index_range.start)
                        ..(indices.range.start + run.index_range.end),
                    i32::try_from(vertices.range.start).unwrap_or(0),
                    0..1,
                );
            }
        }
    }
}

/// The layout of a region's bind group, once the static pass has made it.
#[derive(SystemParam)]
pub(crate) struct GxCastLayout<'w>(Option<Res<'w, GxPipelines>>);

impl GxCastLayout<'_> {
    pub(crate) fn get(&self) -> Option<&BindGroupLayoutDescriptor> {
        self.0.as_ref().map(|p| &p.cell_layout)
    }
}
