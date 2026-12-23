//! The far view's threads: they read map tiles and reduce them (`benilla_farview`) into meshes and
//! pictures ready to spawn, so the main thread neither reads an archive nor bakes.
//!
//! They hold an archive set of their own, opened by the first thread that needs it: the client's
//! ([`benilla_assets::WorldAssets`]) sits behind a lock the main thread takes too.

use std::collections::HashSet;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;

use benilla_assets::coords::wow_to_bevy;
use benilla_assets::{computed_picture, LockRecover};
use benilla_farview::lattice::{N, STEP};
use benilla_farview::ring::TileId;
use benilla_farview::{water, Baker, FarMesh, FarTile, Want, WaterQuad};
use benilla_formats::{Chain, LiquidKind, MAP_CENTER, TILE_SIZE};

/// A share of the machine that leaves the frame's own threads alone.
fn thread_count() -> usize {
    std::thread::available_parallelism().map_or(1, |n| (n.get() / 4).clamp(1, 4))
}

/// One tile to make, or remake in part.
#[derive(Clone, Debug)]
pub(super) struct Job {
    pub(super) id: TileId,
    pub(super) want: Want,
    /// A position without a tile, where the open sea goes on.
    pub(super) sea: bool,
}

/// A finished tile, as `want` asked for it.
pub(super) struct Baked {
    pub(super) id: TileId,
    pub(super) want: Want,
    /// `None` for a tile that could not be read, which is then not asked for again.
    pub(super) parts: Option<Parts>,
}

pub(super) struct Parts {
    pub(super) mesh: Option<(Mesh, Aabb)>,
    pub(super) pictures: Option<Pictures>,
    pub(super) water: Option<(Mesh, Aabb)>,
}

/// A tile's pictures, as `benilla_farview::Pictures` describes them.
pub(super) struct Pictures {
    pub(super) ground: Image,
    pub(super) glow: Option<Image>,
    pub(super) shading: Image,
}

#[derive(Default)]
struct Desk {
    /// The map's directory. A change drops every job and result of the last map.
    map: Arc<str>,
    /// The next job is the last.
    jobs: Vec<Job>,
    /// Tiles on a thread now.
    running: HashSet<TileId>,
    done: Vec<Baked>,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    desk: Mutex<Desk>,
    wake: Condvar,
}

/// The threads. Dropping it ends them after their current tile.
pub(super) struct Workers(Arc<Shared>);

impl Workers {
    pub(super) fn start() -> Self {
        let shared = Arc::<Shared>::default();
        let chain = Arc::<OnceLock<Option<Arc<Chain>>>>::default();
        for i in 0..thread_count() {
            let (shared, chain) = (shared.clone(), chain.clone());
            let spawned = std::thread::Builder::new()
                .name(format!("far view {i}"))
                .spawn(move || {
                    if let Some(chain) = chain.get_or_init(open_archives) {
                        work(&shared, &mut Baker::new(chain.clone()));
                    }
                });
            if let Err(e) = spawned {
                warn!("far view: no thread: {e}");
            }
        }
        Self(shared)
    }

    /// Replaces the jobs by `jobs`, first to last by their order, and returns the tiles a thread
    /// or the finished pile still holds, which are left out: their results come first.
    pub(super) fn plan(&self, map: &str, jobs: impl IntoIterator<Item = Job>) -> usize {
        let mut desk = self.0.desk.lock_recover();
        if &*desk.map != map {
            desk.map = map.into();
            desk.done.clear();
            desk.running.clear();
        }
        let held: HashSet<TileId> = desk
            .running
            .iter()
            .copied()
            .chain(desk.done.iter().map(|b| b.id))
            .collect();
        desk.jobs = jobs.into_iter().filter(|j| !held.contains(&j.id)).collect();
        desk.jobs.reverse();
        let left = desk.jobs.len() + held.len();
        drop(desk);
        self.0.wake.notify_all();
        left
    }

    /// Up to `most` finished tiles, oldest first.
    pub(super) fn take(&self, most: usize) -> Vec<Baked> {
        let mut desk = self.0.desk.lock_recover();
        let n = desk.done.len().min(most);
        desk.done.drain(..n).collect()
    }
}

impl Drop for Workers {
    fn drop(&mut self) {
        self.0.desk.lock_recover().closed = true;
        self.0.wake.notify_all();
    }
}

fn open_archives() -> Option<Arc<Chain>> {
    let data = benilla_formats::wow_data()?;
    match Chain::open(&data) {
        Ok(chain) => Some(Arc::new(chain)),
        Err(e) => {
            warn!("far view: the archives did not open: {e:#}");
            None
        }
    }
}

fn work(shared: &Shared, baker: &mut Baker) {
    loop {
        let (map, job) = {
            let mut desk = shared.desk.lock_recover();
            loop {
                if desk.closed {
                    return;
                }
                if let Some(job) = desk.jobs.pop() {
                    desk.running.insert(job.id);
                    break (desk.map.clone(), job);
                }
                desk = shared
                    .wake
                    .wait(desk)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        };
        let parts = if job.sea {
            let quad = water::open_sea(job.id);
            Some(Parts {
                mesh: None,
                pictures: None,
                water: water_mesh(&[quad], true, |kind| baker.sheet(kind)),
            })
        } else {
            match baker.tile(&map, job.id, job.want) {
                Ok(tile) => Some(finish(job.id, tile, baker)),
                Err(e) => {
                    debug!("far view: tile {:?} of {map}: {e:#}", job.id);
                    None
                }
            }
        };
        let mut desk = shared.desk.lock_recover();
        // The map changed meanwhile: its tiles are gone.
        if desk.map == map {
            desk.running.remove(&job.id);
            desk.done.push(Baked {
                id: job.id,
                want: job.want,
                parts,
            });
        }
    }
}

fn finish(id: TileId, tile: FarTile, baker: &mut Baker) -> Parts {
    Parts {
        mesh: tile.mesh.map(|m| render_mesh(id, &m)),
        pictures: tile.pictures.map(|p| {
            let image =
                |p: benilla_farview::Picture| computed_picture(p.size as u32, p.levels, false);
            Pictures {
                ground: image(p.colour),
                glow: p.glow.map(image),
                shading: image(p.shading),
            }
        }),
        water: water_mesh(&tile.water, false, |kind| baker.sheet(kind)),
    }
}

/// A tile's water in Bevy space with its bounds, or `None` for a dry tile. `far_water.wgsl` reads
/// a quad's liquid and depth off its UV and that liquid's mean `sheet` texel off its colour; the
/// `open_sea` has no detailed water inside the wall to hand over to.
fn water_mesh(
    quads: &[WaterQuad],
    open_sea: bool,
    mut sheet: impl FnMut(LiquidKind) -> [f32; 4],
) -> Option<(Mesh, Aabb)> {
    let positions: Vec<[f32; 3]> = quads
        .iter()
        .flat_map(|q| q.corners.map(|p| wow_to_bevy(p).to_array()))
        .collect();
    let bounds = Aabb::enclosing(positions.iter().map(|&p| Vec3::from(p)))?;
    let mut kinds = Vec::with_capacity(positions.len());
    let mut sheets = Vec::with_capacity(positions.len());
    for quad in quads {
        let kind = match quad.kind {
            _ if open_sea => 3.0,
            LiquidKind::Still | LiquidKind::Rapids => 0.0,
            LiquidKind::Ocean => 1.0,
            LiquidKind::Magma | LiquidKind::Slime => 2.0,
        };
        kinds.extend(quad.depths.map(|depth| [kind, depth]));
        sheets.extend([sheet(quad.kind); 4]);
    }
    let indices = (0..quads.len() as u32)
        .flat_map(|q| [0, 1, 2, 0, 2, 3].map(|i| q * 4 + i))
        .collect();
    let mut out = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    out.insert_attribute(
        Mesh::ATTRIBUTE_NORMAL,
        vec![[0.0f32, 1.0, 0.0]; positions.len()],
    );
    out.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    out.insert_attribute(Mesh::ATTRIBUTE_UV_0, kinds);
    out.insert_attribute(Mesh::ATTRIBUTE_COLOR, sheets);
    out.insert_indices(Indices::U32(indices));
    Some((out, bounds))
}

/// A far mesh in Bevy space at its place in the world, with its bounds, skirts included.
fn render_mesh((col, row): TileId, mesh: &FarMesh) -> (Mesh, Aabb) {
    let (north, west) = (
        MAP_CENTER - row as f32 * TILE_SIZE,
        MAP_CENTER - col as f32 * TILE_SIZE,
    );
    let positions: Vec<[f32; 3]> = mesh
        .vertices
        .iter()
        .map(|&(r, c, h)| {
            wow_to_bevy([north - f32::from(r) * STEP, west - f32::from(c) * STEP, h]).to_array()
        })
        .collect();
    let uvs: Vec<[f32; 2]> = mesh
        .vertices
        .iter()
        .map(|&(r, c, _)| [c, r].map(|v| f32::from(v) / (N - 1) as f32))
        .collect();
    let (low, high) = mesh
        .vertices
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), v| {
            (lo.min(v.2), hi.max(v.2))
        });
    let bounds = Aabb::from_min_max(
        Vec3::new(-west, low, -north),
        Vec3::new(TILE_SIZE - west, high, TILE_SIZE - north),
    );
    let mut out = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    // The normal comes off the shading map; a constant one satisfies the `StandardMaterial`
    // pipeline.
    out.insert_attribute(
        Mesh::ATTRIBUTE_NORMAL,
        vec![[0.0f32, 1.0, 0.0]; positions.len()],
    );
    out.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    out.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    out.insert_indices(Indices::U32(mesh.indices.clone()));
    (out, bounds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_assets::coords::bevy_to_wow;

    /// Tile (32, 32) runs 533 yd south and east from the map's centre, which is Bevy +Z and +X.
    #[test]
    fn a_far_mesh_lies_on_its_tile() {
        let mesh = FarMesh {
            vertices: vec![(0, 0, 5.0), (256, 256, 9.0), (256, 256, -20.0)],
            indices: vec![0, 1, 2],
            surface_vertices: 2,
            surface_indices: 0,
        };
        let (out, bounds) = render_mesh((32, 32), &mesh);
        let positions = out
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|a| a.as_float3())
            .expect("positions");
        let far = bevy_to_wow(Vec3::from(positions[1]));
        assert!((far[0] + TILE_SIZE).abs() < 0.01 && (far[1] + TILE_SIZE).abs() < 0.01);
        let (min, max) = (Vec3::from(bounds.min()), Vec3::from(bounds.max()));
        assert!((min - Vec3::new(0.0, -20.0, 0.0)).length() < 0.01, "{min}");
        assert!((max - Vec3::new(TILE_SIZE, 9.0, TILE_SIZE)).length() < 0.01);
    }

    #[test]
    fn a_quad_of_water_tells_its_liquid_and_its_depths() {
        let sea = water::open_sea((32, 32));
        let lava = WaterQuad {
            kind: LiquidKind::Magma,
            depths: [0.0, 0.0, 0.0, 0.5],
            ..sea
        };
        let sheet = |kind| {
            if kind == LiquidKind::Magma {
                [1.0, 0.5, 0.0, 1.0]
            } else {
                [0.0, 0.0, 0.0, 0.2]
            }
        };
        assert!(water_mesh(&[], false, sheet).is_none());
        let uv = |mesh: &Mesh, v| match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
            Some(bevy::mesh::VertexAttributeValues::Float32x2(uvs)) => uvs[v],
            other => panic!("{other:?}"),
        };
        let (open, _) = water_mesh(&[sea], true, sheet).expect("one quad");
        assert_eq!(uv(&open, 0), [3.0, 1.0]);
        let (mesh, bounds) = water_mesh(&[sea, lava], false, sheet).expect("two quads");
        assert_eq!(bounds.half_extents.y, 0.0);
        assert_eq!((uv(&mesh, 0), uv(&mesh, 7)), ([1.0, 1.0], [2.0, 0.5]));
        // Counter-clockwise from above: the front face looks up.
        let positions = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|a| a.as_float3())
            .expect("positions");
        let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[i]));
        assert!((b - a).cross(c - a).y > 0.0);
    }
}
