//! The terrain streamer, the world's one terrain owner: it loads every ADT tile in range through
//! the `AssetServer`, spawns its cells, collider, placements, MCLQ water and ground clutter, and
//! publishes the residency the loading screen reads.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use benilla_assets::coords::{bevy_to_wow, placement_rotation, wow_to_bevy};
use benilla_assets::{AdtTile, M2Model, WdtIndex, WmoModel};
use benilla_formats::{Doodad, WmoInstance};
use bevy::pbr::ExtendedMaterial;
use bevy::prelude::*;
use bevy::render::render_resource::Face;

use crate::clutter::{scatter_tile_clutter, ClutterConfig, GroundClutter};
use crate::collision::{walk_layers, GroundDecalSurface, PickOccluder};
use crate::interior::WmoResidency;
use crate::lighting::SharedLightBuffer;
use crate::liquid::{spawn_liquids, LiquidAssets};
use crate::model_render::MaterialCache;
use crate::schedule::WorldStage;
use crate::view::WorldCamera;
use crate::vis_chain::VisChainOnly;
use crate::world_map::CurrentMap;
use benilla_assets::materials::{TerrainExtension, TerrainMaterial};
use benilla_assets::MapCatalogRes;
use benilla_assets::RenderConfig;
use benilla_assets::{m2_url, wmo_url};

mod collider;
mod furnish;
mod lod;
pub mod merge;
mod queries;
mod residency;
mod spawn;
mod weld;
pub(crate) mod window;

use collider::{
    attach_inner_colliders, finish_colliders, impassable_wall_data, terrain_collider_data,
    PendingColliders,
};
use furnish::{furnish_tile_cells, CELL_SPAN};
pub use lod::TerrainLod;
use merge::{flush_static_merge, StaticMerge};
use spawn::prop_light::WmoDoodadInst;
use spawn::spawn_loaded_placements;
use weld::{flush_hull_welds, HullWelds};
pub use window::StreamWindow;
// The WMO prop-light items, for the interior classifier and the app's WMO props.
pub use spawn::prop_light::{fold_interior_probe, hex_word, interior_light_up, PropLobeLight};
// The placed-model assembler and off-thread collider build, shared with WMO gameobject props.
pub use collider::{build_collider_task, placement_collider_data, PendingCollider};
pub(crate) use spawn::spawn_far_effects;
pub use spawn::{m2_anim_bound, m2_fade, point_light, spawn_model_entities, SpawnedModel};
// The position queries and the area authority.
pub(crate) use queries::ground_around;
use queries::update_current_area;
pub use queries::{
    area_id_under, doodad_ground_shade, ground_effect_under, terrain_height_under,
    terrain_height_under_cached, AreaAuthoritySet, CurrentArea, ShadeResolve,
};
use residency::publish_terrain_residency;
pub use residency::{TerrainResidency, UnloadedObjectDef};

/// Wall-clock per frame for spawning streamed tiles and placements before the rest waits a frame;
/// uncapped, a cold start spawns the whole ring at once and blocks the main thread for seconds.
const SPAWN_BUDGET: Duration = Duration::from_millis(4);

/// The streamer's residency state: the loaded tiles and the entity each spawned as.
#[derive(Resource, Default)]
pub struct TerrainStreamer {
    /// Loaded tiles by `(tile_x, tile_y)`; each handle keeps its asset resident.
    tiles: HashMap<(i32, i32), TileState>,
    /// The map directory the tiles are for; a change drops every tile.
    map_dir: Option<String>,
    /// The focus tile last streamed around, the furnisher's nearest-first key.
    focus: (i32, i32),
    /// The window's `(inner, outer)` half-widths last frame, logged once per change.
    reach: Option<(i32, i32)>,
    /// The window last streamed around, focus chunk included: the idle skip's key
    /// ([`Self::streamed`]).
    window: Option<StreamWindow>,
    /// The map's WDT tile index: ADT requests wait for it and consult its `MAIN` grid.
    wdt: Option<Handle<WdtIndex>>,
    /// The WDT failed to load: stream every tile ungated rather than show no world.
    wdt_ungated: bool,
    /// This WMO-only map's one building is registered as a placement.
    global_wmo: bool,
    /// The loaded WDT sets `MPHD` bit 0, the client's map-is-one-object flag (`[0xc9e384]`).
    one_object: bool,
    /// [`ViewFocus::paced`] last frame: the residency latch re-arms on the edge into a load, since
    /// a viewer with no avatar is unpaced forever and the level would re-arm it every frame.
    was_paced: bool,
    /// [`ViewFocus::reload`] as last seen.
    reload_seen: u32,
    /// Last frame had nothing to request, drop or spawn and every tile stood furnished, so an
    /// unchanged frame skips the walk.
    settled: bool,
    /// The off-grid focus tile last warned about, so the warning fires once per tile.
    off_grid_reported: Option<(i32, i32)>,
    /// The map id last warned about for having no `Map.dbc` directory, so it warns once per map.
    unknown_map: Option<u32>,
    /// The tiles held resident: the WDT-authored tiles of the inner window while the focus holds
    /// it (a live paced body or a cinematic's camera, [`ViewFocus::holds_inner`]), else none. The tile pass waits for these
    /// and builds them with no limit (`0x698644`–`0x6986a5`).
    inner: Vec<(i32, i32)>,
    /// This frame's plan, from [`stream_terrain`] to [`spawn_streamed_tiles`]; `None` on a frame
    /// with nothing to do.
    plan: Option<StreamPlan>,
}

/// What [`stream_terrain`] decided this frame, for the spawn and the residency publish.
struct StreamPlan {
    /// Every tile the outer window wants that the WDT authors.
    desired: Vec<(i32, i32)>,
    /// Nothing was dropped or requested this frame.
    quiet: bool,
}

/// The map-global WMO's placement id: a WMO-only map has no ADT uniqueIds to collide with, and
/// this is the file's own dead `uniqueId` (the reference overwrites it from a counter, `0xc9a320`).
const GLOBAL_WMO_UID: u32 = u32::MAX;

impl TerrainStreamer {
    /// Whether a far reload was asked for since the last look ([`ViewFocus::reload`]).
    fn take_reload(&mut self, focus: &ViewFocus) -> bool {
        std::mem::replace(&mut self.reload_seen, focus.reload) != focus.reload
    }

    /// The map's tile index, once asked for.
    pub(crate) fn wdt(&self) -> Option<&Handle<WdtIndex>> {
        self.wdt.as_ref()
    }

    /// Whether the loaded map, whose `Map.dbc` directory is `dir`, has its WDT's one-object flag
    /// set; false until that WDT has loaded.
    pub(crate) fn is_one_object_map(&self, dir: &str) -> bool {
        self.one_object && self.map_dir.as_deref() == Some(dir)
    }

    /// Whether `window` is the one last streamed around. The wanted and inner sets move with the
    /// focus chunk, so a step within a tile is a change: keyed on the tile, a body crossing a tile
    /// would find the next row never requested.
    fn streamed(&self, window: &StreamWindow) -> bool {
        self.window.as_ref() == Some(window)
    }

    /// Whether the detailed ground of tile `(col, row)` stands in the world, all of it.
    pub(crate) fn stands(&self, (col, row): (u32, u32)) -> bool {
        self.tiles
            .get(&(col as i32, row as i32))
            .is_some_and(|t| t.furnished)
    }

    /// `(spawned, requested)` tiles for the debug panel: furnished, and all in the window.
    pub fn residency(&self) -> (usize, usize) {
        let spawned = self.tiles.values().filter(|t| t.furnished).count();
        (spawned, self.tiles.len())
    }

    /// The furnished tiles' keys and assets, for the horizon's chunk walk: a hill whose cells are
    /// not all up hides nothing.
    pub(crate) fn spawned_tiles(&self) -> impl Iterator<Item = ((i32, i32), &Handle<AdtTile>)> {
        self.tiles
            .iter()
            .filter(|(_, t)| t.furnished)
            .map(|(k, t)| (*k, &t.handle))
    }

    /// The tiles with any cell up, for the terrain levels: a cell standing beside an unfinished tile
    /// still meets its edge.
    fn rooted_tiles(&self) -> impl Iterator<Item = ((i32, i32), &Handle<AdtTile>)> {
        self.tiles
            .iter()
            .filter(|(_, t)| t.entity.is_some())
            .map(|(k, t)| (*k, &t.handle))
    }

    /// A resident tile's asset.
    #[cfg(test)]
    pub(crate) fn test_handle(&self, key: (i32, i32)) -> Handle<AdtTile> {
        self.tiles[&key].handle.clone()
    }

    /// Put a tile in, its root up and its cells all spawned or not, for the horizon's tests.
    #[cfg(test)]
    pub(crate) fn put_tile(
        &mut self,
        key: (i32, i32),
        handle: Handle<AdtTile>,
        root: Entity,
        furnished: bool,
    ) {
        let mut tile = TileState::requested(handle);
        tile.entity = Some(root);
        tile.furnished = furnished;
        self.tiles.insert(key, tile);
    }
}

/// A furnished terrain cell: its tile and its index, row·4 + column, among the tile's 4×4 cells.
#[derive(Component, Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct TerrainCell {
    pub(crate) tile: (i32, i32),
    pub(crate) cell: u8,
}

impl TerrainCell {
    /// The cell that draws a tile's chunk `i`, in MCIN order (row·16 + column).
    pub(crate) fn of_chunk(tile: (i32, i32), i: usize) -> Self {
        let cell = (i / 16) / CELL_SPAN * (16 / CELL_SPAN) + (i % 16) / CELL_SPAN;
        Self {
            tile,
            cell: cell as u8,
        }
    }
}

/// One loaded tile and everything it owns.
struct TileState {
    handle: Handle<AdtTile>,
    /// The terrain root, spawned once the `AdtTile` loads, when its placements register too.
    entity: Option<Entity>,
    /// The tile's one terrain material, shared by every cell.
    material: Option<Handle<TerrainMaterial>>,
    /// The index of the next cell (4×4 chunks) to furnish; cells land a few per frame while live.
    next_cell: usize,
    /// Every cell is up: the residency bit the loading screen counts.
    furnished: bool,
    /// The uniqueIds of the placements this tile references, released when it unloads.
    placements: Vec<u32>,
    liquid: Vec<Entity>,
    /// The impassable-chunk wall collider, a body of its own since its audience differs.
    wall: Option<Entity>,
    /// The per-chunk `ClutterChunk`s, whose meshes are children and despawn with them.
    clutter: Vec<Entity>,
    /// The welded doodad hull colliders of the placements that registered here first.
    welds: Vec<Entity>,
    /// Those placements' merged static-render blobs, per cell and material (`WOW_STATIC_MERGE`).
    merged: Vec<Entity>,
    /// The inner wait gave up on this request's read ([`INNER_WAIT_CAP`]); it streams on
    /// unwaited, and a fresh request after a drop is waited on again.
    gave_up: bool,
}

/// The counting of the load latches off once fully ready (`complete`); a new load re-arms it. A
/// focus on unfurnished ground is one. So is a snap onto furnished ground, whose buildings and
/// neighbours may still be arriving: on the edge into the load, not the level, and on a far
/// reload's mark ([`ViewFocus::reload`]), which a focus already unpaced (a cinematic's) shows no
/// edge for.
fn rearm_load(p: &mut WorldLoadProgress, was_paced: bool, focus: &ViewFocus, reloaded: bool) {
    if !p.focus_resident || (was_paced && !focus.paced) || reloaded {
        p.complete = false;
    }
}

/// Whether the load counts the tile as in: furnished, or its ADT read failed. The reference's
/// wait-all (`0x443d30`) waits for its reader to go idle, and a failed ADT open never reaches it:
/// `CMap::SafeOpen` ends the process (`0x6c1e85` → `0x694130`). benilla walks on without the tile
/// instead (the residency module's `Deviation:`), so the wait counts it done.
fn tile_done(t: &TileState, server: &AssetServer) -> bool {
    t.furnished
        || (t.entity.is_none()
            && matches!(
                server.load_state(&t.handle),
                bevy::asset::LoadState::Failed(_)
            ))
}

impl TileState {
    /// A tile whose ADT read is in flight, nothing spawned yet.
    fn requested(handle: Handle<AdtTile>) -> Self {
        Self {
            handle,
            entity: None,
            material: None,
            next_cell: 0,
            furnished: false,
            placements: Vec::new(),
            liquid: Vec::new(),
            wall: None,
            clutter: Vec::new(),
            welds: Vec::new(),
            merged: Vec::new(),
            gave_up: false,
        }
    }
}

/// Doodad and WMO placements, spawned once and refcounted across the tiles that list them.
#[derive(Resource, Default)]
pub(crate) struct Placements {
    /// By registry key: the MDDF/MODF uniqueId, or [`Placements::key_for`]'s own key for a
    /// placement whose uniqueId another placement already holds.
    by_id: HashMap<u32, Placement>,
    /// The keys of the WMO placements in [`Self::by_id`], a few among thousands of doodads:
    /// what the interior sync walks each frame. Kept by `register_wmo` and the release.
    wmos: bevy::platform::collections::HashSet<u32>,
    /// Those own keys by the uniqueId they share, so every tile listing such a placement finds
    /// the same one; each leaves with its placement.
    aliases: HashMap<u32, Vec<u32>>,
    /// Every registered placement's key by [`PlacementIdent::spot`], so an exact double listed
    /// under another uniqueId joins it rather than stacking on it.
    spots: HashMap<PlacementSpot, u32>,
    /// The material dedup, so submeshes sharing a look share one handle and batch.
    materials: MaterialCache,
    /// Placements awaiting their model plus WMO props awaiting their M2s; at zero the spawner skips
    /// its [`Self::by_id`] walk. Every register, handoff, release and spawn site keeps it.
    pending_spawns: usize,
    /// The placements not yet latched collidable, which the residency publish looks at each frame
    /// and drops once ready; every register and respawn site adds to it.
    unsettled: bevy::platform::collections::HashSet<u32>,
    /// Map doodads held unspawned for the ground tile they stand on, by that tile
    /// ([`Self::hold_for_ground`]); a tile's list leaves once the window requests the tile.
    awaiting_ground: HashMap<(i32, i32), Vec<u32>>,
}

impl Placements {
    /// Every entity a registered placement owns; a placed part outside it is a doubled prop.
    pub(crate) fn owned(&self) -> std::collections::HashSet<Entity> {
        self.by_id
            .values()
            .flat_map(|p| p.entities.iter().copied())
            .collect()
    }

    /// Hold the unspawned map doodad `key` back for `ground`, the tile under its origin: one the
    /// map authors and the window has not requested. Held, it counts neither as a pending spawn
    /// nor as unsettled, and the load counts it as up: there is nothing to wait for yet.
    ///
    /// Deviation: a map doodad waits unspawned for the ground tile under its origin, because the
    /// reference takes a doodad's ground shade once, as its model lands (`0x698c50` → `0x69b350`),
    /// reads ground whose chunk is not built as lit (`0x69b42d`), and makes the def when the first
    /// chunk that references it is built (`0x6b00f0` → `0x694bc0`; a later reference returns the
    /// def as it is, `0x694c16`). So the original lights a doodad over a chunk border by the side
    /// it is approached from, and benilla, which registers whole tiles, did the same at tile
    /// seams: a tree over the seam spawned lit on shaded ground when walked up to from the
    /// listing tile's side, and shaded from the other. Waiting, the authored shade holds from
    /// every approach. The ground is past the window and so past the far clip, so no doodad in
    /// view is ever held.
    fn hold_for_ground(&mut self, key: u32, ground: (i32, i32)) -> bool {
        let Some(p) = self.by_id.get_mut(&key) else {
            return false;
        };
        if p.spawned || p.awaits_ground.is_some() || !matches!(p.model, ModelHandle::M2(_)) {
            return false;
        }
        p.awaits_ground = Some(ground);
        self.pending_spawns -= 1;
        self.unsettled.remove(&key);
        self.awaiting_ground.entry(ground).or_default().push(key);
        true
    }

    /// Queue every doodad held for a tile `requested` names: from there the spawner waits on the
    /// tile's read as on any other, and a failed read still shades lit. How many it queued.
    fn wake_for_ground(&mut self, requested: impl Fn(&(i32, i32)) -> bool) -> u32 {
        let mut woken = 0;
        let Self {
            by_id,
            awaiting_ground,
            pending_spawns,
            unsettled,
            ..
        } = self;
        awaiting_ground.retain(|ground, keys| {
            let held = |p: &Placement| p.awaits_ground == Some(*ground);
            if !requested(ground) {
                // A released placement's key leaves with the next look.
                keys.retain(|key| by_id.get(key).is_some_and(held));
                return !keys.is_empty();
            }
            for key in keys.drain(..) {
                if let Some(p) = by_id.get_mut(&key).filter(|p| held(p)) {
                    p.awaits_ground = None;
                    *pending_spawns += 1;
                    unsettled.insert(key);
                    woken += 1;
                }
            }
            false
        });
        woken
    }

    /// The registry key for an authored placement, and whether it is already registered.
    ///
    /// tortoise: a uniqueId names one placement across every tile that lists it, so it is the key
    /// — unless a different placement holds it ([`PlacementIdent::same_placement`]). Stock 1.12.1
    /// data never reuses an id (none on either continent), but Turtle WoW's Azeroth does (20k M2
    /// ids), and a residency window wider than the reference's load radius holds both users at
    /// once: the first to register would hide the other for the session. That one takes a key of
    /// its own, counted down from below [`GLOBAL_WMO_UID`] past any key in use.
    ///
    /// Deviates: an exact double under another uniqueId (the same model, spot, turn, scale and
    /// sets) joins the placement already there, where the reference draws both. Stock data has
    /// eight such pairs, all small props; Turtle WoW's two continents 1,075 (trees stacked up to
    /// seven deep). A double is the same pixels twice, darker where it blends and out of step
    /// where it animates. Each copy also takes its ground shade when it spawns, so a tree whose
    /// first copy arrived before its ground tile draws lit under a shaded twin, and the two fight
    /// for every pixel of the trunk (Northshire's oaks, walked in from the south).
    ///
    /// A re-saved tile writes its copy of a double differently, so the double is matched as
    /// [`PlacementIdent::spots`] has it: the turn within one full turn, the scale within one
    /// MDDF unit.
    fn key_for(&mut self, uid: u32, ident: &PlacementIdent) -> (u32, bool) {
        let holds = |key: &u32| {
            self.by_id
                .get(key)
                .is_some_and(|p| p.ident.same_placement(ident))
        };
        if holds(&uid) {
            return (uid, true);
        }
        if let Some(&key) = self
            .aliases
            .get(&uid)
            .and_then(|keys| keys.iter().find(|k| holds(k)))
        {
            return (key, true);
        }
        if let Some(key) = ident
            .spots()
            .into_iter()
            .filter_map(|spot| self.spots.get(&spot).copied())
            .find(|key| self.by_id.contains_key(key))
        {
            return (key, true);
        }
        if !self.by_id.contains_key(&uid) {
            return (uid, false);
        }
        let mut key = GLOBAL_WMO_UID - 1;
        while self.by_id.contains_key(&key) {
            key -= 1;
        }
        self.aliases.entry(uid).or_default().push(key);
        (key, false)
    }

    /// File a new placement under `key`, as [`Self::key_for`] handed it out.
    fn insert(&mut self, key: u32, placement: Placement) {
        self.spots.entry(placement.ident.spot()).or_insert(key);
        self.by_id.insert(key, placement);
    }

    /// Take the placement filed under `key` out of the registry and its indexes.
    fn remove(&mut self, key: u32) -> Option<Placement> {
        let p = self.by_id.remove(&key)?;
        if let Some(keys) = self.aliases.get_mut(&p.uid) {
            keys.retain(|&k| k != key);
            if keys.is_empty() {
                self.aliases.remove(&p.uid);
            }
        }
        let spot = p.ident.spot();
        if self.spots.get(&spot) == Some(&key) {
            self.spots.remove(&spot);
        }
        Some(p)
    }
}

/// A shared placement: its model, transform and spawned entities.
struct Placement {
    /// The authored MDDF/MODF uniqueId, which is also the key unless [`Placements::key_for`]
    /// gave the placement its own.
    uid: u32,
    /// What tells two placements sharing a uniqueId apart, and an exact double from a neighbour.
    ident: PlacementIdent,
    model: ModelHandle,
    transform: Transform,
    /// Spawned submesh entities, WMO prop submeshes included so they despawn together.
    entities: Vec<Entity>,
    /// Spawned, or found to have nothing to spawn.
    spawned: bool,
    /// The MODF doodad set shown beside set 0 (WMOs only).
    doodad_set: u16,
    /// The MODF name set (WMOs only): the placement's `WMOAreaTable.NameSetID`.
    name_set: u16,
    /// WMO doodad props, resolved when the root loads and spawned as each M2 arrives.
    doodads: Vec<WmoDoodadInst>,
    /// The building's portal instance, held so later props cull with the group that owns them.
    portal_instance: Option<Entity>,
    /// How many loaded tiles reference this placement; despawned when it hits zero.
    refs: u32,
    /// The tile owning an M2 doodad's hull weld and merged blobs, first the registering tile;
    /// WMOs never read it.
    owner: (i32, i32),
    /// A WMO's world box `(min, max)`, by which a world query tests whether it must be loaded
    /// (`0x6aaab0`); `None` for an M2.
    map_box: Option<[[f32; 3]; 2]>,
    /// An M2's chunks, the [`residency::chunk_key`]s of every loaded chunk whose MCRF lists it: the
    /// doodad lists a world query's doodad leg walks (`0x6abc40`).
    chunks: Vec<(i32, i32)>,
    /// How many of [`Self::entities`] the root's own spawn made; the props' and their welds follow.
    root_entities: usize,
    /// The ground tile an unspawned map doodad is held for ([`Placements::hold_for_ground`]).
    awaits_ground: Option<(i32, i32)>,
}

/// How much of the world wanted around the view focus is there, read by the loading bar and by
/// the post-snap physics hold, which keys on this and never on ground contact.
#[derive(Resource, Default)]
pub struct WorldLoadProgress {
    /// Units done of [`Self::total`]: desired tiles furnished, focus-neighbourhood placements up.
    pub ready: usize,
    pub total: usize,
    /// The tile under the view focus is furnished; false at startup and whenever the focus lands
    /// on unloaded ground, same map or not. A new load's re-arm and the settle release's map test;
    /// it raises no screen, as the reference's tile pass never does.
    pub focus_resident: bool,
    /// The focus tile and its 8 neighbours are up with every placement they reference; consumers
    /// read [`Self::presentable`], which adds the backlogs.
    pub scene_ready: bool,
    /// Outstanding collider attaches, from `finish_colliders`.
    pub colliders_pending: usize,
    /// Unflushed static-merge accumulators (`WOW_STATIC_MERGE`), holes the reveal must not show.
    pub merge_pending: usize,
    /// Focus-neighbourhood placements not yet spawned.
    pub placements_pending: usize,
    /// Retained-pass regions spawned but not yet drawable (`StaticGx::undrawn_regions`).
    pub gx_pending: usize,
    /// The focus tile these facts are about. The settle release refuses on a mismatch with the
    /// avatar's own tile, so residency for one tile never unfreezes a body on another.
    pub focus_tile: Option<(i32, i32)>,
    /// Latched once the load reads fully ready, freezing the counts until a new load re-arms it;
    /// [`Self::focus_tile`] and [`Self::focus_resident`] stay live every frame regardless.
    pub complete: bool,
}

impl WorldLoadProgress {
    /// The bar's 0..1 fraction, 0 while nothing is wanted yet so the bar starts empty.
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.ready as f32 / self.total as f32).clamp(0.0, 1.0)
        }
    }

    /// Every wanted unit is resident; `total == 0` is a frame before the window, never done.
    pub fn is_ready(&self) -> bool {
        self.total > 0 && self.ready >= self.total
    }

    /// The scene term with no collider, merge or retained-pass backlog: what the loading cover and
    /// the settle release key on.
    pub fn presentable(&self) -> bool {
        self.scene_ready
            && self.colliders_pending == 0
            && self.merge_pending == 0
            && self.gx_pending == 0
    }
}

/// Where the world streams from, written by whatever owns a viewer and read by every streaming
/// lane. The ladder: a live attached avatar, else the picked character's entry row, else the
/// camera, else [`SPAWN_XY`]. A detached eye streams from the camera but keeps the body, which the
/// zone authority follows.
#[derive(Resource, Default, Clone, Copy)]
pub struct ViewFocus {
    /// The avatar's position in wow coords when one is live, even while detached.
    body: Option<[f32; 3]>,
    /// The eye follows the body; false in free-fly.
    attached: bool,
    /// The picked character's map and position, before an avatar exists.
    entry: Option<(u32, [f32; 3])>,
    /// The focus is settled, so spawning is paced; false through entry, a teleport and a world
    /// swap, while the loading cover or the settle hold absorbs the burst.
    pub(crate) paced: bool,
    /// The eye is a cinematic's camera, which the tile pass follows as it follows a body.
    cinematic: bool,
    /// How many far reloads the owners of the view have asked for so far (a teleport's snap past
    /// 30 yards, a cinematic shot's far cut, `0x66fc80`). A change is a new load, whatever the
    /// pacing was: the stream re-arms its latch.
    reload: u32,
}

impl ViewFocus {
    /// No viewer: follow the camera, or the spawn point without one.
    pub fn camera() -> Self {
        Self::default()
    }

    /// A live avatar at `wow` with the eye on it; `paced` is the settled bit.
    pub fn body(wow: [f32; 3], paced: bool) -> Self {
        Self {
            body: Some(wow),
            attached: true,
            entry: None,
            paced,
            cinematic: false,
            reload: 0,
        }
    }

    /// The far reloads asked for so far; only a change from the last frame's matters.
    pub fn with_reload(self, reload: u32) -> Self {
        Self { reload, ..self }
    }

    /// The far reloads asked for so far.
    pub fn reload(&self) -> u32 {
        self.reload
    }

    /// The stream follows the body's own ground, so residency is a fact about the player; a
    /// detached eye streams wherever the camera went.
    pub fn follows_body(&self) -> bool {
        self.attached && self.body.is_some()
    }

    /// A live avatar with the eye detached: the stream follows the camera, the zone the body.
    pub fn detached(wow: [f32; 3], paced: bool) -> Self {
        Self {
            attached: false,
            ..Self::body(wow, paced)
        }
    }

    /// A live avatar watching a cinematic: detached, and the camera's inner window is held.
    pub fn cinematic(wow: [f32; 3], paced: bool) -> Self {
        Self {
            cinematic: true,
            ..Self::detached(wow, paced)
        }
    }

    /// No avatar yet: stream the picked character's map and position, not the parked camera's.
    pub fn entry(map: u32, wow: [f32; 3]) -> Self {
        Self {
            entry: Some((map, wow)),
            ..Self::default()
        }
    }

    /// The point to stream around, wow coords.
    pub(crate) fn resolve(&self, camera: Option<Vec3>) -> [f32; 3] {
        if let (Some(pos), true) = (self.body, self.attached) {
            return pos;
        }
        if self.body.is_none() {
            if let Some((_, pos)) = self.entry {
                return pos;
            }
        }
        match camera {
            Some(t) => bevy_to_wow(t),
            None => [SPAWN_XY.0, SPAWN_XY.1, 0.0],
        }
    }

    /// The map to stream: the picked character's before an avatar exists, else `current`. It must
    /// agree with [`Self::resolve`], or a position names tiles on another map's grid.
    pub(crate) fn map(&self, current: Option<u32>) -> u32 {
        if self.body.is_none() {
            if let Some((map, _)) = self.entry {
                return map;
            }
        }
        current.unwrap_or(0)
    }

    /// The body's position, which the area authority measures from, never the camera's.
    pub(crate) fn body_pos(&self) -> Option<[f32; 3]> {
        self.body
    }

    /// The tile pass holds the inner window resident: it waits for those tiles' reads and builds
    /// them whole within the frame, as the reference's pass does every world frame (`0x6985d0`),
    /// centred on the followed object or else the camera (`0x66fd50` from `0x483297`). Held for a
    /// live paced body and for a cinematic's camera; through entry, a teleport and a world swap
    /// the loading cover or the settle hold waits instead.
    ///
    /// Deviation: the debug free-fly eye holds nothing because it is benilla's own tool with no
    /// reference counterpart, and a stall there only slows the developer.
    pub(crate) fn holds_inner(&self) -> bool {
        (self.follows_body() && self.paced) || self.cinematic
    }

    /// A body stands in a settled world: the area authority's gate. Through entry, a teleport and
    /// a world swap the area under the body is a stale tile's, and publishing it would announce,
    /// play and join the channels of zones the player was never in.
    pub(crate) fn body_settled(&self) -> bool {
        self.body.is_some() && self.paced
    }
}

/// The stream focus when nothing else can say: the Human start in Northshire.
pub const SPAWN_XY: (f32, f32) = (-8949.95, -132.49);

/// A placement's model handle, which keeps the asset resident.
enum ModelHandle {
    M2(Handle<M2Model>),
    Wmo(Handle<WmoModel>),
}

/// What the streamer did this frame, bumped by the `WorldStage::Stream` chain and zeroed by its
/// reader, so a frame spike can be read against what was dropped, requested and spawned.
#[derive(Resource, Default)]
pub struct StreamActivity {
    /// Tiles whose owned entities were despawned.
    pub tiles_dropped: u32,
    /// Shared placements whose refcount hit zero.
    pub placements_dropped: u32,
    /// Entities despawned with those placements.
    pub placement_entities_dropped: u32,
    pub tiles_requested: u32,
    pub tiles_spawned: u32,
    /// Terrain cells (4×4 MCNK chunks each) spawned by the furnisher.
    pub cells_spawned: u32,
    /// Model submesh forms built by the model furnisher.
    pub model_meshes_built: u32,
    /// Placements (or WMO props) whose model landed and spawned.
    pub placements_spawned: u32,
    pub colliders_attached: u32,
    /// Self-times in ms, in order: `stream_terrain`, `furnish_tile_cells`, `furnish_model_forms`,
    /// `spawn_loaded_placements`, `finish_colliders`.
    pub stream_ms: f32,
    pub furnish_ms: f32,
    pub mfurnish_ms: f32,
    pub spawn_ms: f32,
    pub collider_ms: f32,
    /// The inner-window hold's self-time: the wait for the reads and the inner collider attach.
    pub wait_ms: f32,
}

impl StreamActivity {
    /// The streamer did something this frame; the self-timers, which run every frame, do not count.
    pub fn any_event(&self) -> bool {
        self.tiles_dropped
            + self.placements_dropped
            + self.tiles_requested
            + self.tiles_spawned
            + self.cells_spawned
            + self.model_meshes_built
            + self.placements_spawned
            + self.colliders_attached
            > 0
    }
}

pub(crate) struct TerrainPlugin;

impl Plugin for TerrainPlugin {
    fn build(&self, app: &mut App) {
        // Defaulted here, so a program with no game boots and streams around the camera.
        app.init_resource::<ViewFocus>()
            .init_resource::<WorldLoadProgress>()
            .init_resource::<TerrainStreamer>()
            .init_resource::<TerrainLod>()
            .init_resource::<TerrainResidency>()
            .init_resource::<StreamActivity>()
            .init_resource::<Placements>()
            .init_resource::<HullWelds>()
            .init_resource::<StaticMerge>()
            .init_resource::<crate::model_forms::ModelForms>()
            .init_resource::<CurrentArea>()
            .init_resource::<queries::AreaMap>()
            // In `WorldStage::Stream`, between the teleport snap (Input) and the loading cover
            // (Present), so a swap never renders uncovered. Between the requests and the spawn
            // the frame waits for the inner window's tiles and attaches finished colliders, so the
            // collider queue read downstream is this frame's; the inner tiles' colliders attach
            // before the next frame's mover runs, which reads the residency published last.
            .add_systems(
                Update,
                (
                    stream_terrain,
                    await_reads_and_attach,
                    spawn_streamed_tiles,
                    attach_inner_colliders,
                    furnish_tile_cells,
                    // By this frame's view, as the reference's chunk pass.
                    lod::update_terrain_lod.after(crate::view::CameraPoseSet),
                    spawn_loaded_placements,
                    flush_hull_welds,
                    flush_static_merge,
                    sync_interior_volumes,
                    publish_terrain_residency,
                )
                    .chain()
                    .in_set(WorldStage::Stream)
                    // No world, and no chain, until a character is in one.
                    .run_if(crate::schedule::world_is_live),
            )
            // `WOW_BLOB_VIS=1`: the blob-visibility dump.
            .add_systems(
                Update,
                merge::log_blob_vis
                    .run_if(merge::blob_vis_enabled)
                    .run_if(crate::schedule::world_is_live),
            )
            // Ungated: the glue screens' character preview requests forms before any world. Before
            // the spawner, so a form finished this frame lands this frame.
            .add_systems(
                Update,
                crate::model_forms::furnish_model_forms
                    .in_set(WorldStage::Stream)
                    .before(spawn_loaded_placements),
            )
            // Leaving the world releases it; the gate above only stops it being maintained.
            .add_systems(
                Update,
                release_world
                    .run_if(crate::schedule::world_left)
                    // On the frame the world went away: the session publishes its edge before
                    // `Net`, and the release lands ahead of the stream chain. In the stream stage,
                    // so whatever reads the tiles in a declared order against the stage reads
                    // them before or after the release, never beside it.
                    .after(crate::schedule::WorldStage::Net)
                    .in_set(crate::schedule::WorldStage::Stream)
                    .before(stream_terrain)
                    // The forms and the stream activity it clears, which the ungated form
                    // furnisher in the same stage writes.
                    .before(crate::model_forms::furnish_model_forms),
            )
            // Ungated, so the last world's art drains at character select too.
            .add_systems(Update, scope_placement_art)
            // Ungated, so the density tracker never misses a boot-time config apply; ordered
            // before the residency publish, which reads the tiles whose clutter it rewrites.
            .add_systems(
                Update,
                rescatter_clutter
                    .in_set(WorldStage::Stream)
                    .after(lod::update_terrain_lod)
                    .before(publish_terrain_residency),
            )
            .add_systems(
                Update,
                // After the interior claim: the reference resolves leaf, indoor and names from one
                // node state in one pass (`0x67e510`).
                update_current_area
                    .after(crate::wmo_portal::WmoPvsSet)
                    .in_set(AreaAuthoritySet),
            );
    }
}

/// Stream `AdtTile`s around the view focus: drop tiles out of range and request the tiles in
/// range that the WDT `MAIN` grid authors; [`spawn_streamed_tiles`] spawns each as it loads.
#[allow(clippy::type_complexity)] // the bundled tuples
fn stream_terrain(
    mut commands: Commands,
    mut state: ResMut<TerrainStreamer>,
    placements: ResMut<Placements>,
    asset_server: Res<AssetServer>,
    wdts: Res<Assets<WdtIndex>>,
    mut activity: ResMut<StreamActivity>,
    focus: Res<ViewFocus>,
    camera: Query<&Transform, With<WorldCamera>>,
    shared_light: Option<Res<SharedLightBuffer>>,
    cfg: Option<Res<RenderConfig>>,
    // The server's map, the catalog naming its directory, and the view distance the window uses.
    location: (
        Option<Res<CurrentMap>>,
        Option<Res<MapCatalogRes>>,
        Res<crate::view::ViewDistance>,
    ),
    mut load_progress: Option<ResMut<WorldLoadProgress>>,
    // The stream-batch accumulators the map-change drop must clear.
    batchers: (
        ResMut<HullWelds>,
        ResMut<StaticMerge>,
        // `None` only under `WOW_STATIC_GX=0`.
        Option<ResMut<crate::static_gx::StaticGx>>,
    ),
) {
    let (mut welds, mut static_merge, mut staticgx) = batchers;
    let (current_map, map_catalog, view) = location;
    state.plan = None;
    if !focus.holds_inner() {
        state.inner.clear();
    }
    // Idle until other plugins' startup has made the light buffer and the map catalog.
    let (Some(_), Some(map_catalog)) = (shared_light, map_catalog) else {
        return;
    };
    let t0 = Instant::now();
    let placements = placements.into_inner();
    let map_id = focus.map(current_map.map(|m| m.0));
    let Some(dir) = map_catalog.0.directory(map_id).map(str::to_string) else {
        // tortoise: a map Turtle WoW's tables do not name (its dungeon finder ports into such
        // ids) has no world to stream, and the loading cover must not wait on one: the last map
        // is dropped and the focus published resident, the map-edge law (ground that is not
        // there counts as there).
        if state.unknown_map != Some(map_id) {
            warn!("terrain: map {map_id} has no Map.dbc directory — nothing to stream");
            state.unknown_map = Some(map_id);
        }
        if state.map_dir.is_some() || !state.tiles.is_empty() {
            drop_streamed_world(
                &mut commands,
                &mut state,
                placements,
                &mut welds,
                &mut static_merge,
                staticgx.as_deref_mut(),
                &mut activity,
            );
            state.map_dir = None;
        }
        // This map's own focus tile, as the publish below computes it: the settle release keys
        // on it.
        let center = focus.resolve(camera.single().ok().map(|c| c.translation));
        let tile = StreamWindow::at(view.farclip, center[0], center[1]).focus_tile();
        if let Some(p) = load_progress.as_mut() {
            p.focus_tile = Some(tile);
            p.total = 1;
            p.ready = 1;
            p.focus_resident = true;
            p.scene_ready = true;
            p.placements_pending = 0;
            p.complete = true;
        }
        return;
    };

    // A new map directory: drop every tile and request the new map's WDT.
    if state.map_dir.as_deref() != Some(dir.as_str()) {
        info!(
            "terrain: streaming map {dir} (was {:?}, {} tiles released)",
            state.map_dir,
            state.tiles.len()
        );
        drop_streamed_world(
            &mut commands,
            &mut state,
            placements,
            &mut welds,
            &mut static_merge,
            staticgx.as_deref_mut(),
            &mut activity,
        );
        state.map_dir = Some(dir.clone());
        state.wdt = Some(asset_server.load(format!("mpq://World/Maps/{dir}/{dir}.wdt")));
        state.wdt_ungated = false;
    }
    // A failed WDT falls back to ungated probing, warned once per map, never to no world.
    let wdt_index = state.wdt.as_ref().and_then(|h| wdts.get(h));
    let one_object = wdt_index.is_some_and(|w| w.is_one_object());
    if state.one_object != one_object {
        state.one_object = one_object;
    }
    if wdt_index.is_none() && !state.wdt_ungated {
        if let Some(h) = &state.wdt {
            if matches!(
                asset_server.load_state(h),
                bevy::asset::LoadState::Failed(_)
            ) {
                warn!("terrain: no WDT for map {dir} — streaming ungated (every tile probed)");
                state.wdt_ungated = true;
            }
        }
    }

    // A WMO-only map is one building, registered like any ADT WMO, as the reference's WDT branch
    // hands its global MODF entry to the MCRF walk's consumer (`0x695650`). Registered once per
    // map, released on map change.
    if let Some(g) = wdt_index.and_then(|w| w.global_wmo()) {
        if !state.global_wmo {
            info!(
                "terrain: map {dir} has no tiles — its world is one WMO ({})",
                g.model
            );
            register_wmo(placements, &asset_server, &global_wmo_instance(g));
            state.global_wmo = true;
        }
    }

    // The residency window is the reference's, from the live `farclip` in chunk units.
    let center = focus.resolve(camera.single().ok().map(|c| c.translation));
    let window = StreamWindow::at(view.farclip, center[0], center[1]);
    let (cx, cy) = window.focus_tile();
    let same_window = state.streamed(&window);
    // Skip an unchanged frame only in a paced, complete, presentable world, since the tail it
    // bypasses releases a load; even then the undrawn count stays fresh, so a rebake un-skips it.
    if same_window
        && state.settled
        && focus.paced
        && state.was_paced == focus.paced
        && state.reload_seen == focus.reload
        && (wdt_index.is_some() || state.wdt_ungated)
        && load_progress
            .as_ref()
            .is_none_or(|p| p.complete && p.presentable())
    {
        if let (Some(p), Some(gx)) = (load_progress.as_mut(), staticgx.as_deref()) {
            p.gx_pending = crate::static_gx::StaticGx::undrawn_regions(gx);
        }
        return;
    }
    state.focus = (cx, cy);
    state.window = Some(window);
    if state.reach != Some((window.inner, window.outer)) {
        state.reach = Some((window.inner, window.outer));
        info!(
            "terrain: residency window ±{} chunks ({:.0} yd), release past ±{} — farclip {:.0}",
            window.outer,
            window.outer as f32 * benilla_formats::CHUNK_SIZE,
            window.outer + window::KEEP_BAND_CHUNKS,
            view.farclip
        );
    }

    // Every tile the outer window touches on the 64×64 grid, less those the WDT's `MAIN` bit 0
    // says do not exist, as the reference tests (`0x69863c`).
    let mut desired = window.wanted_tiles();
    if let Some(w) = wdt_index {
        desired.retain(|&(tx, ty)| w.has_tile(tx as u32, ty as u32));
    }
    // The inner window's share of them, held resident while the focus holds it.
    state.inner = if focus.holds_inner() {
        let mut inner = window.inner_tiles();
        inner.retain(|t| desired.contains(t));
        inner
    } else {
        Vec::new()
    };

    // A focus off the map's tile grid, usually one written in another map's coordinates, wants no
    // tile, so `total == 0` and the loading cover can never clear. Warned once per focus tile;
    // WMO-only maps author no tiles and are exempt.
    if wdt_index.is_some() && !state.global_wmo && desired.is_empty() {
        let focus_tile = window.focus_tile();
        if state.off_grid_reported != Some(focus_tile) {
            state.off_grid_reported = Some(focus_tile);
            let map_name = state.map_dir.clone().unwrap_or_default();
            warn!(
                "terrain: view focus [{:.1}, {:.1}] is OFF map {map_name}'s tile grid (tile \
                 {focus_tile:?}) — the window wants no tile the WDT authors, so nothing streams \
                 and a loading cover cannot clear. A focus written in another map's coordinates \
                 is the usual cause.",
                center[0], center[1],
            );
        }
    } else if !desired.is_empty() {
        state.off_grid_reported = None;
    }

    // Unload stale tiles, at most `unload_budget` per frame and farthest first, since a whole
    // row's free wave is a frame spike; a cross-map swap is not budgeted, as the cover hides it.
    // Deviation: a tile is released only one chunk past the outer window (`StreamWindow::keeps`),
    // where the reference releases by window membership (`0x6984f0`), because our reload is a
    // re-decode and re-spawn, not a cheap async read.
    let unload_budget = cfg.as_ref().map(|c| c.unload_budget).unwrap_or(1);
    let mut stale: Vec<(i32, i32)> = if tile_drop_disabled() {
        Vec::new()
    } else {
        state
            .tiles
            .keys()
            .copied()
            .filter(|&tile| !window.keeps(tile))
            .collect()
    };
    let stale_empty = stale.is_empty();
    if unload_budget > 0 && stale.len() > unload_budget {
        stale.sort_by_key(|&(tx, ty)| std::cmp::Reverse((tx - cx).abs().max((ty - cy).abs())));
        stale.truncate(unload_budget);
    }
    for c in stale {
        if let Some(t) = state.tiles.remove(&c) {
            despawn_tile_owned(&mut commands, &t);
            activity.tiles_dropped += 1;
            for &uid in &t.placements {
                release_placement(&mut commands, placements, uid, &mut activity);
            }
            handoff_straddlers(
                &mut commands,
                &state.tiles,
                placements,
                c,
                &t.placements,
                merge::merge_enabled(),
                |(x, y)| wdt_index.is_some_and(|w| w.has_tile(x as u32, y as u32)),
            );
            // A retained-pass batch has no entity or blob, so its owner's items leave here or
            // never; the cells re-bake without them.
            if let Some(gx) = staticgx.as_deref_mut() {
                gx.release_owner(c);
            }
        }
    }

    // Request new tiles once the WDT has answered. While paced, the outer ring one per frame and
    // nearest first, so a fresh row's landings stagger; the held inner tiles all at once, and the
    // wait then covers them together, where the reference issues one tile's read and waits on
    // it before the next (`0x698679`, `0x69867e`–`0x698689`). Entry and teleports request all
    // at once.
    let mut fresh_empty = true;
    if wdt_index.is_some() || state.wdt_ungated {
        let live = focus.paced;
        let mut fresh: Vec<(i32, i32)> = desired
            .iter()
            .copied()
            .filter(|c| !state.tiles.contains_key(c))
            .collect();
        fresh_empty = fresh.is_empty();
        if live && fresh.len() > 1 {
            let inner = &state.inner;
            fresh.sort_by_key(|&(tx, ty)| {
                (
                    !inner.contains(&(tx, ty)),
                    (tx - cx).abs().max((ty - cy).abs()),
                )
            });
            let held = fresh.iter().take_while(|t| inner.contains(t)).count();
            fresh.truncate(held + 1);
        }
        for (tx, ty) in fresh {
            activity.tiles_requested += 1;
            state.tiles.insert(
                (tx, ty),
                TileState::requested(
                    asset_server.load(format!("mpq://World/Maps/{dir}/{dir}_{tx}_{ty}.adt")),
                ),
            );
        }
    }
    state.plan = Some(StreamPlan {
        desired,
        quiet: stale_empty && fresh_empty,
    });
    activity.stream_ms += t0.elapsed().as_secs_f32() * 1000.0;
}

/// How long the inner wait may block before it gives up and lets the frame go on.
const INNER_WAIT_CAP: Duration = Duration::from_secs(10);

/// A test's override of [`INNER_WAIT_CAP`].
#[derive(Resource)]
struct InnerWaitCap(Duration);

/// The tile pass's wait (`0x698689` → `0x443bd0`, which sleeps 1 ms in a loop until the read
/// completes): the frame does not go on while a held inner tile is still loading. Exclusive,
/// since only the asset server's event pump moves a finished load into [`Assets`].
///
/// Deviation: a read still loading after [`INNER_WAIT_CAP`] is given up on with a warning, once
/// per request, and its tile then streams on unwaited like the outer ring, where the reference
/// waits for ever, because that way a hung read costs one capped stall, not one every frame.
fn await_inner_tiles(world: &mut World) {
    let pending: Vec<((i32, i32), Handle<AdtTile>)> = {
        let state = world.resource::<TerrainStreamer>();
        if state.plan.is_none() {
            return;
        }
        state
            .inner
            .iter()
            .filter_map(|&k| Some((k, state.tiles.get(&k)?)))
            .filter(|(_, t)| t.entity.is_none() && !t.gave_up)
            .map(|(k, t)| (k, t.handle.clone()))
            .collect()
    };
    if pending.is_empty() {
        return;
    }
    let t0 = Instant::now();
    let cap = world
        .get_resource::<InnerWaitCap>()
        .map_or(INNER_WAIT_CAP, |c| c.0);
    let open = |world: &World| -> Vec<(i32, i32)> {
        let (adts, server) = (
            world.resource::<Assets<AdtTile>>(),
            world.resource::<AssetServer>(),
        );
        pending
            .iter()
            .filter(|(_, h)| {
                !adts.contains(h)
                    && !matches!(
                        server.load_state(h),
                        bevy::asset::LoadState::Failed(_) | bevy::asset::LoadState::NotLoaded
                    )
            })
            .map(|(k, _)| *k)
            .collect()
    };
    loop {
        bevy::asset::handle_internal_asset_events(world);
        let left = open(world);
        if left.is_empty() {
            break;
        }
        if t0.elapsed() >= cap {
            warn!(
                "terrain: gave up waiting on inner tile(s) {left:?} after {:.0?}; they stream on \
                 unwaited",
                t0.elapsed()
            );
            let mut state = world.resource_mut::<TerrainStreamer>();
            for k in left {
                if let Some(t) = state.tiles.get_mut(&k) {
                    t.gave_up = true;
                }
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    if let Some(mut activity) = world.get_resource_mut::<StreamActivity>() {
        activity.wait_ms += t0.elapsed().as_secs_f32() * 1000.0;
    }
}

/// The chain's one exclusive stop: the wait for the held inner tiles' reads, then the budgeted
/// collider attach. One barrier, not two, since an exclusive system stalls everything the
/// executor could run beside it.
fn await_reads_and_attach(world: &mut World, colliders: &mut PendingColliders) {
    await_inner_tiles(world);
    finish_colliders(world, colliders);
}

/// Spawn loaded tiles, the held inner ones without a limit and the rest within the frame's
/// budget, then publish residency.
#[allow(clippy::type_complexity)] // the bundled asset_stores tuple
fn spawn_streamed_tiles(
    mut commands: Commands,
    mut state: ResMut<TerrainStreamer>,
    placements: ResMut<Placements>,
    asset_server: Res<AssetServer>,
    tiles: Res<Assets<AdtTile>>,
    // One tuple, under Bevy's 16-param system limit.
    asset_stores: (
        ResMut<Assets<TerrainMaterial>>,
        ResMut<Assets<Mesh>>,
        Res<Assets<WdtIndex>>,
        ResMut<StreamActivity>,
    ),
    liquid_assets: Option<Res<LiquidAssets>>,
    clutter: Option<Res<GroundClutter>>,
    clutter_cfg: Option<Res<ClutterConfig>>,
    focus: Res<ViewFocus>,
    shared_light: Option<Res<SharedLightBuffer>>,
    mut load_progress: Option<ResMut<WorldLoadProgress>>,
    // `None` only under `WOW_STATIC_GX=0`.
    mut staticgx: Option<ResMut<crate::static_gx::StaticGx>>,
) {
    let (mut materials, mut meshes, wdts, mut activity) = asset_stores;
    let Some(shared_light) = shared_light else {
        return;
    };
    let state = state.as_mut();
    let Some(StreamPlan { desired, quiet }) = state.plan.take() else {
        return;
    };
    let t0 = Instant::now();
    let placements = placements.into_inner();
    let wdt_index = state.wdt.as_ref().and_then(|h| wdts.get(h));
    let (cx, cy) = state.focus;

    // Spawn loaded tiles, held inner tiles first and past the budget, the rest nearest first
    // within it. The material binds the shared light buffer, so a new tile is lit and fogged on
    // its first frame.
    let mut landed: Vec<(bool, i32, (i32, i32))> = state
        .tiles
        .iter()
        .filter(|(_, t)| t.entity.is_none() && tiles.contains(&t.handle))
        .map(|(&(tx, ty), _)| {
            (
                !state.inner.contains(&(tx, ty)),
                (tx - cx).abs().max((ty - cy).abs()),
                (tx, ty),
            )
        })
        .collect();
    landed.sort_unstable();
    let tile_deadline = Instant::now() + SPAWN_BUDGET;
    // The doodads a tile lists that stand on another tile, with that tile.
    let mut off_tile: Vec<(u32, (i32, i32))> = Vec::new();
    for (outer, _, (tx, ty)) in landed {
        // Past the budget the outer ring waits a frame; the `entity` guard makes this re-entrant.
        if outer && Instant::now() >= tile_deadline {
            break;
        }
        let Some(tile) = state.tiles.get_mut(&(tx, ty)) else {
            continue;
        };
        let Some(adt) = tiles.get(&tile.handle) else {
            continue;
        };
        let material = materials.add(ExtendedMaterial {
            base: terrain_base_material(),
            extension: TerrainExtension {
                layer_array: adt.layer_array.clone(),
                alpha_array: adt.alpha_array.clone(),
                shadow_array: adt.shadow_array.clone(),
                params: Vec4::new(
                    benilla_formats::TERRAIN_LAYER_TILES,
                    // The moving layers' clock stands in a deterministic run.
                    if crate::dev_state::deterministic_run() {
                        0.0
                    } else {
                        1.0
                    },
                    0.0,
                    0.0,
                ),
                light_buf: shared_light.0.clone(),
            },
        });
        // One static trimesh per tile from the drawn chunks, built off-thread, riding the root.
        let collider_data = terrain_collider_data(&adt.chunks);
        // The impassable-chunk fences are a second collider, on the walk layer only: the reference
        // emits them into the movement box gather alone, never its segment and ray path.
        let wall_data = impassable_wall_data(&adt.chunks);
        // The root draws nothing: it carries the collider and surface roles, and its cells of
        // 4×4 chunks are children, a unit small enough for the exterior and frustum culls.
        // `furnish_tile_cells` spawns them a few per frame; the root keeps the visibility chain.
        let mut tile_ent = commands.spawn((Transform::IDENTITY, Visibility::default()));
        tile_ent.vis_chain_only();
        if let Some((verts, tris)) = collider_data {
            // Terrain takes the selection ring and clamps the pick (the reference's world trace).
            tile_ent.insert((
                PendingCollider::new(build_collider_task(verts, tris), None, true),
                GroundDecalSurface,
                PickOccluder,
            ));
        }
        tile.entity = Some(tile_ent.id());
        tile.wall = wall_data.map(|(verts, tris)| {
            commands
                .spawn(PendingCollider::new(
                    build_collider_task(verts, tris),
                    Some(walk_layers()),
                    true,
                ))
                .id()
        });
        tile.material = Some(material);
        activity.tiles_spawned += 1;

        // Placements register by uniqueId; their ground shade resolves at spawn by a global lookup,
        // since a doodad's origin may lie on another tile.
        let mut doodad_keys = HashMap::new();
        for d in &adt.doodads {
            let key = register_doodad(placements, &asset_server, d, (tx, ty));
            let ground = ground_tile(d.position);
            if ground != (tx, ty) {
                off_tile.push((key, ground));
            }
            tile.placements.push(key);
            doodad_keys.insert(d.unique_id, key);
        }
        for w in &adt.wmos {
            let key = register_wmo(placements, &asset_server, w);
            tile.placements.push(key);
        }
        link_chunk_doodads(placements, &adt.chunks, &doodad_keys);

        let mut liquid_ents = Vec::new();
        spawn_liquids(
            &mut commands,
            adt.chunks.iter().flat_map(|c| c.liquids.iter()),
            liquid_assets.as_deref(),
            state.map_dir.as_deref().map(|dir| (dir, tx, ty)),
            &mut meshes,
            &mut liquid_ents,
        );
        tile.liquid = liquid_ents;

        // Ground clutter per chunk, meshed lazily within ~70 yd by `stream_chunk_clutter`.
        if let (Some(clutter), Some(clutter_cfg)) = (clutter.as_ref(), clutter_cfg.as_ref()) {
            let mut clutter_ents = Vec::new();
            scatter_tile_clutter(
                &mut commands,
                &adt.chunks,
                tx as u32,
                ty as u32,
                &clutter.catalog,
                clutter_cfg.scatter_scale(),
                &mut clutter_ents,
            );
            tile.clutter = clutter_ents;
        }
    }

    // A doodad standing on a tile the map authors but the window has not requested waits for it,
    // and one whose tile is requested by now is queued.
    let mut held = 0u32;
    for (key, ground) in off_tile {
        if !state.tiles.contains_key(&ground)
            && wdt_index.is_some_and(|w| w.has_tile(ground.0 as u32, ground.1 as u32))
        {
            held += u32::from(placements.hold_for_ground(key, ground));
        }
    }
    let woken = placements.wake_for_ground(|ground| state.tiles.contains_key(ground));
    if held + woken > 0 {
        debug!("ground hold: {held} doodad(s) held for an unrequested tile, {woken} queued");
    }

    // Publish residency; the pacing edge is read and advanced once per frame.
    state.settled = quiet
        && state
            .tiles
            .values()
            .all(|t| t.entity.is_some() && t.furnished);
    let was_paced = std::mem::replace(&mut state.was_paced, focus.paced);
    let reloaded = state.take_reload(&focus);
    if let Some(p) = load_progress.as_mut() {
        p.focus_tile = Some((cx, cy));
        // Judged from the desired set, so a desired tile not yet requested is not there; ground
        // the WDT never authors counts as resident, or the wait would never end.
        p.focus_resident = if desired.contains(&(cx, cy)) {
            state
                .tiles
                .get(&(cx, cy))
                .is_some_and(|t| tile_done(t, &asset_server))
        } else {
            true
        };
        // Nothing is resident before the WDT answers, or a WMO-only map would show the void.
        if wdt_index.is_none() && !state.wdt_ungated {
            p.focus_resident = false;
        }
        // A WMO-only map's focus residency is its one building's spawn.
        if state.global_wmo {
            p.focus_resident &= placements
                .by_id
                .get(&GLOBAL_WMO_UID)
                .is_some_and(|p| p.spawned);
        }
        rearm_load(p, was_paced, &focus, reloaded);
        if !p.complete {
            // Spawned means furnished, root and every cell, so a reveal never shows bare ground (or
            // read and failed, which has nothing to show);
            // it lags the root by a frame, as the furnisher runs after this system.
            let spawned = |c: &(i32, i32)| {
                state
                    .tiles
                    .get(c)
                    .is_some_and(|t| tile_done(t, &asset_server))
            };
            p.total = desired.len();
            p.ready = desired.iter().filter(|c| spawned(c)).count();
            // The focus neighbourhood's placements count too, each up once its model and its WMO
            // props have spawned; a tile not yet up holds `scene_ready` down itself.
            let mut near_pending = 0usize;
            let mut near_tile_missing = false;
            for dx in -1..=1i32 {
                for dy in -1..=1i32 {
                    let c = (cx + dx, cy + dy);
                    if !desired.contains(&c) {
                        continue; // no tile to wait for
                    }
                    match state.tiles.get(&c) {
                        // A failed read has no placements to wait for.
                        Some(t) if tile_done(t, &asset_server) => {
                            for uid in &t.placements {
                                if let Some(pl) = placements.by_id.get(uid) {
                                    // A doodad held for ground past the window is not awaited.
                                    let up = pl.awaits_ground.is_some()
                                        || (pl.spawned && pl.doodads.iter().all(|d| d.spawned));
                                    p.total += 1;
                                    p.ready += usize::from(up);
                                    near_pending += usize::from(!up);
                                }
                            }
                        }
                        _ => near_tile_missing = true,
                    }
                }
            }
            p.placements_pending = near_pending;
            // `focus_resident` already folds in the WDT gate and the global WMO's spawn.
            p.scene_ready = p.focus_resident && !near_tile_missing && near_pending == 0;
            // A WMO-only map counts its one placement, props included, which keeps `total > 0`.
            if state.global_wmo {
                let full = placements
                    .by_id
                    .get(&GLOBAL_WMO_UID)
                    .is_some_and(|p| p.spawned && p.doodads.iter().all(|d| d.spawned));
                p.total += 1;
                p.ready += usize::from(full);
                p.scene_ready &= full;
            }
            p.complete = p.scene_ready && p.is_ready();
        }
        // Spawned geometry that cannot draw yet is a hole in the reveal; published every frame.
        p.gx_pending = staticgx
            .as_deref()
            .map_or(0, crate::static_gx::StaticGx::undrawn_regions);
        // During a load, once nothing else is outstanding, flush the pass rather than wait out
        // its quiet window.
        if !focus.paced
            && p.gx_pending > 0
            && p.scene_ready
            && p.colliders_pending == 0
            && p.merge_pending == 0
        {
            if let Some(gx) = staticgx.as_deref_mut() {
                gx.flush_now();
            }
        }
    }
    activity.stream_ms += t0.elapsed().as_secs_f32() * 1000.0;
}

/// `WOW_NO_TILE_DROP=1`: never release stale tiles, so a crossing only adds (dev-only).
fn tile_drop_disabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("WOW_NO_TILE_DROP").is_some())
}

/// A WMO-only map's one building as a placement: its WDT entry's def is made about origin 0
/// (`0x6948a6`-`0x6948c5` → `0x695650`), its box from the entry's extents like any other.
fn global_wmo_instance(g: &benilla_formats::GlobalWmo) -> WmoInstance {
    WmoInstance {
        model: g.model.clone(),
        position: g.position,
        rotation: g.rotation,
        unique_id: GLOBAL_WMO_UID,
        doodad_set: g.doodad_set,
        name_set: g.name_set,
        bounds: benilla_formats::modf_world_box(g.extents, 0.0),
    }
}

/// Files each chunk's doodad list (MCRF, `+0xdc`), which a world query's doodad leg walks
/// (`0x6abc40`), on the doodads it names: the chunk keyed by its centre, half a chunk in from its
/// first vertex, the north-west corner (WoW's greatest x and y). `keys` maps this tile's
/// uniqueIds to their registry keys: a reused uniqueId (Turtle) names this tile's doodad.
fn link_chunk_doodads(
    placements: &mut Placements,
    chunks: &[benilla_formats::ChunkMesh],
    keys: &HashMap<u32, u32>,
) {
    for c in chunks {
        let Some(nw) = c.positions.first() else {
            continue;
        };
        let half = benilla_formats::CHUNK_SIZE * 0.5;
        let key = residency::chunk_key(nw[0] - half, nw[1] - half);
        for uid in &c.doodad_uids {
            let key_of = keys.get(uid).copied().unwrap_or(*uid);
            if let Some(p) = placements.by_id.get_mut(&key_of) {
                if !p.chunks.contains(&key) {
                    p.chunks.push(key);
                }
            }
        }
    }
}

/// The tile a doodad's origin stands on, as [`queries::doodad_ground_shade`] looks it up.
fn ground_tile(wow: [f32; 3]) -> (i32, i32) {
    let (tx, ty) = benilla_formats::world_to_tile(wow[0], wow[1]);
    (tx as i32, ty as i32)
}

/// How far apart (yd) two tiles' copies of one uniqueId may stand and still be one placement. A
/// placement's copies agree, save a custom map's drifted edit (Turtle WoW: Orgrimmar's WMO at
/// 0.23 yd, a Redridge rowboat at 3 yd); a reused id lands far off (none within 200 yd).
const SAME_PLACEMENT_YD: f32 = 32.0;

/// A placement's identity beside its uniqueId: its model, where it stands, how it is turned and
/// scaled and, for a WMO, which doodad and name sets it shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct PlacementIdent {
    /// The model's file, hashed: the path as the model cache names it
    /// ([`benilla_formats::m2_file_name`]: `.mdx` and `.mdl` are `.m2`), case- and
    /// separator-folded. Turtle WoW's re-saved tiles list a straddling tree as `…CANOPY02.M2`
    /// where the neighbour still says `…canopy02.mdx`.
    model: u64,
    /// The authored position (WoW yards).
    at: [f32; 3],
    /// The authored rotation in 1/100 degree, each axis within one full turn: a re-saved tile
    /// writes `232` where its neighbour keeps `-128`.
    turn: [i32; 3],
    /// The scale in 1/1024 (MDDF's own unit).
    scale: i32,
    /// A WMO's doodad set and name set, `(set << 16) | name_set`; 0 for an M2.
    sets: u32,
}

/// [`PlacementIdent::spot`]: model, position to 1/8 yd, turn, scale and sets.
type PlacementSpot = (u64, [i32; 3], [i32; 3], i32, u32);

impl PlacementIdent {
    fn new(model: &str, at: [f32; 3], rotation: [f32; 3], scale: f32, sets: u32) -> Self {
        use std::hash::Hasher;
        let mut h = std::hash::DefaultHasher::new();
        let file =
            benilla_formats::m2_file_name(model).unwrap_or_else(|| model.to_ascii_lowercase());
        for b in file.bytes() {
            h.write_u8(if b == b'\\' { b'/' } else { b });
        }
        Self {
            model: h.finish(),
            at,
            turn: rotation.map(|r| ((r * 100.0).round() as i32).rem_euclid(36_000)),
            scale: (scale * 1024.0).round() as i32,
            sets,
        }
    }

    /// Two tiles' copies of one uniqueId: the same model within [`SAME_PLACEMENT_YD`].
    fn same_placement(&self, other: &Self) -> bool {
        self.model == other.model
            && Vec3::from(self.at).distance(Vec3::from(other.at)) <= SAME_PLACEMENT_YD
    }

    /// The exact-double key: everything that decides the pixels.
    fn spot(&self) -> PlacementSpot {
        self.spot_scaled(self.scale)
    }

    /// [`Self::spot`] and its two neighbours in scale, the exact one first: a re-saved tile's
    /// copy rounds the scale one MDDF unit off (`1049/1024` beside `1048/1024`).
    fn spots(&self) -> [PlacementSpot; 3] {
        [self.scale, self.scale - 1, self.scale + 1].map(|scale| self.spot_scaled(scale))
    }

    fn spot_scaled(&self, scale: i32) -> PlacementSpot {
        (
            self.model,
            self.at.map(|v| (v * 8.0).round() as i32),
            self.turn,
            scale,
            self.sets,
        )
    }
}

/// Register one M2 doodad placement, or bump its refcount if already known; the registry key,
/// which the tile lists and releases.
fn register_doodad(
    placements: &mut Placements,
    asset_server: &AssetServer,
    d: &Doodad,
    tile: (i32, i32),
) -> u32 {
    let ident = PlacementIdent::new(&d.model, d.position, d.rotation, d.scale, 0);
    let (key, known) = placements.key_for(d.unique_id, &ident);
    if known {
        if let Some(p) = placements.by_id.get_mut(&key) {
            p.refs += 1;
        }
        return key;
    }
    let handle: Handle<M2Model> = asset_server.load(m2_url(&d.model));
    placements.insert(
        key,
        Placement {
            uid: d.unique_id,
            ident,
            model: ModelHandle::M2(handle),
            transform: Transform {
                translation: wow_to_bevy(d.position),
                rotation: placement_rotation(d.rotation),
                scale: Vec3::splat(d.scale),
            },
            entities: Vec::new(),
            spawned: false,
            doodad_set: 0, // M2 doodads carry no doodad set
            name_set: 0,
            doodads: Vec::new(),
            portal_instance: None,
            refs: 1,
            owner: tile,
            map_box: None,
            chunks: Vec::new(),
            root_entities: 0,
            awaits_ground: None,
        },
    );
    placements.pending_spawns += 1;
    placements.unsettled.insert(key);
    key
}

/// Register one WMO placement, or bump its refcount; a 1.12 WMO placement has no scale. The
/// registry key, as [`register_doodad`].
fn register_wmo(placements: &mut Placements, asset_server: &AssetServer, w: &WmoInstance) -> u32 {
    let sets = (u32::from(w.doodad_set) << 16) | u32::from(w.name_set);
    let ident = PlacementIdent::new(&w.model, w.position, w.rotation, 1.0, sets);
    let (key, known) = placements.key_for(w.unique_id, &ident);
    if known {
        if let Some(p) = placements.by_id.get_mut(&key) {
            p.refs += 1;
        }
        return key;
    }
    let handle: Handle<WmoModel> = asset_server.load(wmo_url(&w.model));
    placements.insert(
        key,
        Placement {
            uid: w.unique_id,
            ident,
            model: ModelHandle::Wmo(handle),
            transform: Transform {
                translation: wow_to_bevy(w.position),
                rotation: placement_rotation(w.rotation),
                scale: Vec3::ONE,
            },
            entities: Vec::new(),
            spawned: false,
            doodad_set: w.doodad_set,
            name_set: w.name_set,
            doodads: Vec::new(),
            portal_instance: None,
            refs: 1,
            owner: (0, 0), // unread for WMOs: their prop hulls weld per placement
            map_box: Some(w.bounds),
            chunks: Vec::new(),
            root_entities: 0,
            awaits_ground: None,
        },
    );
    placements.pending_spawns += 1;
    placements.unsettled.insert(key);
    placements.wmos.insert(key);
    key
}

/// Drop every streamed tile and the placements they reference, on a cross-map teleport or on
/// leaving the world; the material dedup goes too, or its handles would keep the old map's art.
fn drop_streamed_world(
    commands: &mut Commands,
    state: &mut TerrainStreamer,
    placements: &mut Placements,
    welds: &mut HullWelds,
    merge: &mut StaticMerge,
    staticgx: Option<&mut crate::static_gx::StaticGx>,
    activity: &mut StreamActivity,
) {
    for ((_tx, _ty), t) in state.tiles.drain() {
        despawn_tile_owned(commands, &t);
        activity.tiles_dropped += 1;
        for uid in t.placements {
            release_placement(commands, placements, uid, activity);
        }
    }
    state.inner.clear();
    state.window = None;
    state.settled = false;
    if std::mem::take(&mut state.global_wmo) {
        release_placement(commands, placements, GLOBAL_WMO_UID, activity);
    }
    state.one_object = false;
    placements.materials.clear();
    placements.awaiting_ground.clear();
    // Cleared here, not by the flush's dead-key discard: tile keys repeat across maps, and the
    // new map's tiles are inserted this same frame. The same holds for the merge accumulators,
    // the census tallies and the retained cells.
    welds.clear();
    merge.clear();
    if let Some(gx) = staticgx {
        gx.clear();
    }
    crate::static_merge::reset();
}

/// Expire the placement material dedup by distance, the within-map half of
/// [`drop_streamed_world`]'s clear.
fn scope_placement_art(mut scope: crate::art_scope::ArtScope, mut placements: ResMut<Placements>) {
    scope.apply(
        &mut placements.materials,
        crate::art_scope::ArtSlot::PlaceMats,
    );
}

/// Release the world on leaving it; `map_dir` and `wdt` clear too, so re-entering the same map
/// streams afresh.
fn release_world(
    mut commands: Commands,
    mut state: ResMut<TerrainStreamer>,
    mut placements: ResMut<Placements>,
    mut forms: ResMut<crate::model_forms::ModelForms>,
    mut progress: Option<ResMut<WorldLoadProgress>>,
    mut activity: ResMut<StreamActivity>,
    // The stream-batch accumulators the drop must clear, bundled under clippy's argument count.
    batchers: (
        ResMut<HullWelds>,
        ResMut<StaticMerge>,
        Option<ResMut<crate::static_gx::StaticGx>>,
    ),
) {
    let (mut welds, mut static_merge, mut staticgx) = batchers;
    if state.tiles.is_empty() && state.map_dir.is_none() {
        return;
    }
    info!(
        "terrain: leaving the world — releasing {} tiles",
        state.tiles.len()
    );
    // Drop the whole model-form cache, or an entry another holder keeps would pin its meshes.
    forms.clear();
    drop_streamed_world(
        &mut commands,
        &mut state,
        &mut placements,
        &mut welds,
        &mut static_merge,
        staticgx.as_deref_mut(),
        &mut activity,
    );
    state.map_dir = None;
    state.wdt = None;
    state.wdt_ungated = false;
    // Reset residency, or the next entry could clear its cover on this world's counts.
    if let Some(p) = progress.as_mut() {
        **p = WorldLoadProgress::default();
    }
}

fn despawn_tile_owned(commands: &mut Commands, t: &TileState) {
    for e in t.entity.into_iter().chain(t.wall) {
        commands.entity(e).try_despawn();
    }
    for &e in t
        .liquid
        .iter()
        .chain(&t.clutter)
        .chain(&t.welds)
        .chain(&t.merged)
    {
        commands.entity(e).try_despawn();
    }
}

/// Re-scatter the loaded tiles when `WorldDetail` (or tortoise's `grassDensity`) changes, as the reference's setter tail-calls
/// the chunk rebuild (`0x6725a0` → `0x6b1d20`). It watches the density value, since
/// `ClutterConfig` also holds the detail-doodad cutout; the first sight only arms.
fn rescatter_clutter(
    mut commands: Commands,
    mut streamer: ResMut<TerrainStreamer>,
    adts: Res<Assets<AdtTile>>,
    clutter: Option<Res<GroundClutter>>,
    cfg: Res<ClutterConfig>,
    mut last: Local<Option<f32>>,
) {
    let prev = last.replace(cfg.scatter_scale());
    let (Some(prev), Some(clutter)) = (prev, clutter) else {
        return;
    };
    if prev == cfg.scatter_scale() {
        return;
    }
    let mut n = 0;
    for (&(tx, ty), tile) in streamer.tiles.iter_mut() {
        if tile.entity.is_none() {
            continue;
        }
        let Some(adt) = adts.get(&tile.handle) else {
            continue;
        };
        for e in tile.clutter.drain(..) {
            commands.entity(e).try_despawn();
        }
        scatter_tile_clutter(
            &mut commands,
            &adt.chunks,
            tx as u32,
            ty as u32,
            &clutter.catalog,
            cfg.scatter_scale(),
            &mut tile.clutter,
        );
        n += 1;
    }
    if n > 0 {
        info!(
            "clutter: world detail x{} — re-scattered {n} tiles",
            cfg.scatter_scale()
        );
    }
}

/// Mirror the spawned WMO placements into [`WmoResidency`] each frame, so the interior classifier
/// re-tests when a building streams in or out; rebuilt whole, as few WMOs are resident. It walks
/// [`Placements::wmos`], not the whole registry, which is doodads but for a few dozen.
fn sync_interior_volumes(placements: Res<Placements>, mut vols: ResMut<WmoResidency>) {
    vols.update(spawned_wmos(&placements));
}

/// The portal instances of the WMO placements that are in the world: what a room is named by. One
/// with none, a portal-less building without an area, is no room's.
fn spawned_wmos(placements: &Placements) -> impl Iterator<Item = Entity> + '_ {
    placements
        .wmos
        .iter()
        .filter_map(|uid| placements.by_id.get(uid))
        .filter(|p| p.spawned)
        .filter_map(|p| p.portal_instance)
}

/// Hand the dead tile's surviving M2 placements to a still-loaded referrer and queue a respawn:
/// their merged batches and welded hulls live with the owner tile and died with it. Only with the
/// merge on; a WMO's prop blobs ride its own entity list. One whose ground tile is gone too, and is
/// `authored` by the map, waits for it ([`Placements::hold_for_ground`]): its spawn reads the ground
/// shade again, and would read the missing ground as lit.
fn handoff_straddlers(
    commands: &mut Commands,
    tiles: &HashMap<(i32, i32), TileState>,
    placements: &mut Placements,
    dead: (i32, i32),
    uids: &[u32],
    merge_on: bool,
    authored: impl Fn((i32, i32)) -> bool,
) {
    if !merge_on {
        return;
    }
    // The dead tile's M2 placements with refs left, then one pass over each neighbour's list.
    let mut straddlers: HashMap<u32, Option<(i32, i32)>> = uids
        .iter()
        .copied()
        .filter(|uid| {
            placements
                .by_id
                .get(uid)
                .is_some_and(|p| p.owner == dead && matches!(p.model, ModelHandle::M2(_)))
        })
        .map(|uid| (uid, None))
        .collect();
    if straddlers.is_empty() {
        return; // every one released outright
    }
    // Another referrer shares the MDDF row across a tile seam, so it is an 8-neighbour; the full
    // scan is the fallback.
    let neighbours = [-1i32, 0, 1]
        .iter()
        .flat_map(|dx| [-1i32, 0, 1].map(|dy| (dead.0 + dx, dead.1 + dy)))
        .filter(|c| *c != dead);
    for c in neighbours {
        let Some(t) = tiles.get(&c) else {
            continue;
        };
        for uid in &t.placements {
            if let Some(slot) = straddlers.get_mut(uid) {
                if slot.is_none() {
                    *slot = Some(c);
                }
            }
        }
    }
    if straddlers.values().any(Option::is_none) {
        for (c, t) in tiles {
            if *c == dead {
                continue;
            }
            for uid in &t.placements {
                if let Some(slot) = straddlers.get_mut(uid) {
                    if slot.is_none() {
                        *slot = Some(*c);
                    }
                }
            }
        }
    }
    let mut handed = 0u32;
    for (uid, new_owner) in straddlers {
        let Some(new_owner) = new_owner else {
            warn!("straddler handoff: uid {uid} holds refs but no loaded tile references it");
            continue;
        };
        let Some(p) = placements.by_id.get_mut(&uid) else {
            continue;
        };
        p.owner = new_owner;
        let ground = ground_tile(bevy_to_wow(p.transform.translation));
        if p.spawned {
            for e in p.entities.drain(..) {
                commands.entity(e).try_despawn();
            }
            p.spawned = false;
            placements.pending_spawns += 1;
            placements.unsettled.insert(uid);
        }
        if !tiles.contains_key(&ground) && authored(ground) {
            placements.hold_for_ground(uid, ground);
        }
        handed += 1;
    }
    if handed > 0 {
        debug!(
            "straddler handoff: {handed} placement(s) re-owned off dead tile ({},{})",
            dead.0, dead.1
        );
    }
}

/// Drop one ref of a placement, despawning its entities, collider included, at zero.
fn release_placement(
    commands: &mut Commands,
    placements: &mut Placements,
    uid: u32,
    activity: &mut StreamActivity,
) {
    let drop_it = match placements.by_id.get_mut(&uid) {
        Some(p) => {
            p.refs -= 1;
            p.refs == 0
        }
        None => false,
    };
    if drop_it {
        if let Some(p) = placements.remove(uid) {
            placements.wmos.remove(&uid);
            // Its unspawned model and props leave the pending count with it.
            placements.pending_spawns -= usize::from(!p.spawned && p.awaits_ground.is_none())
                + p.doodads.iter().filter(|d| !d.spawned).count();
            activity.placements_dropped += 1;
            activity.placement_entities_dropped += p.entities.len() as u32;
            for e in p.entities {
                commands.entity(e).try_despawn();
            }
        }
    }
}

/// The terrain base material, backface-culled so the ground is see-through from below, as in the
/// reference: its terrain pass (`0x684510`/`0x6beb50`) never sets `EGxRs 0x14` and keeps the
/// device baseline cull on (`0x593bf0`); only the liquid passes and the WDL mesh clear it
/// (`0x6bd780`, at `0x6bd79d`). Front faces point up only while the winding tests
/// `terrain_fans_wind_ccw_seen_from_above` and `transform_is_a_proper_rotation` hold.
fn terrain_base_material() -> StandardMaterial {
    StandardMaterial {
        base_color: Color::WHITE,
        perceptual_roughness: 1.0,
        double_sided: false,
        cull_mode: Some(Face::Back),
        ..default()
    }
}

#[cfg(test)]
mod focus_tests {
    use super::*;

    /// A far reload (a teleport's snap, a cinematic's far shot) is a new load whatever the pacing:
    /// the latch that froze the last load's counts re-arms, so the new spot's neighbours that are
    /// not requested yet are waited for. A focus that just stands there re-arms nothing.
    #[test]
    fn a_reload_mark_re_arms_a_latched_load_once() {
        let at = [SPAWN_XY.0, SPAWN_XY.1, 100.0];
        let mut state = TerrainStreamer::default();
        // A cinematic's focus is unpaced throughout, so no pacing edge ever shows between shots,
        // and the focus tile stays furnished.
        let steady = ViewFocus::cinematic(at, false);
        let latched = || WorldLoadProgress {
            complete: true,
            focus_resident: true,
            ..Default::default()
        };

        let mut p = latched();
        let reloaded = state.take_reload(&steady);
        rearm_load(&mut p, false, &steady, reloaded);
        assert!(p.complete, "nothing asked for a new load");

        let marked = steady.with_reload(1);
        let mut p = latched();
        let reloaded = state.take_reload(&marked);
        assert!(reloaded, "the mark is seen");
        rearm_load(&mut p, false, &marked, reloaded);
        assert!(
            !p.complete,
            "a furnished focus tile does not keep the old counts"
        );

        let mut p = latched();
        let reloaded = state.take_reload(&marked);
        assert!(!reloaded, "and it is seen once");
        rearm_load(&mut p, false, &marked, reloaded);
        assert!(p.complete);
    }

    /// The edge into a load and a focus on unfurnished ground still re-arm, as before.
    #[test]
    fn the_pacing_edge_and_bare_ground_still_re_arm() {
        let at = [SPAWN_XY.0, SPAWN_XY.1, 100.0];
        let latched = |resident| WorldLoadProgress {
            complete: true,
            focus_resident: resident,
            ..Default::default()
        };
        let mut p = latched(true);
        rearm_load(&mut p, true, &ViewFocus::body(at, false), false);
        assert!(!p.complete, "paced to unpaced");
        let mut p = latched(true);
        rearm_load(&mut p, false, &ViewFocus::body(at, true), false);
        assert!(p.complete, "a settled body stays complete");
        let mut p = latched(false);
        rearm_load(&mut p, false, &ViewFocus::body(at, true), false);
        assert!(!p.complete, "unfurnished ground");
    }

    /// Stratholme's map and position.
    const PICK: (u32, [f32; 3]) = (329, [3398.9, -3381.8, 142.7]);
    fn cam_at_northshire() -> Option<Vec3> {
        Some(wow_to_bevy([SPAWN_XY.0, SPAWN_XY.1, 100.0]))
    }

    #[test]
    fn the_pick_outranks_the_camera_until_the_avatar_exists() {
        let idle = ViewFocus::entry(PICK.0, PICK.1);
        assert_eq!(
            idle.map(Some(0)),
            329,
            "the map must be the picked character's, not the boot default"
        );
        assert_eq!(idle.resolve(cam_at_northshire()), PICK.1);
    }

    #[test]
    fn the_avatar_outranks_the_pick_once_it_is_in_the_world() {
        // The entry row survives world entry, so it must never pull the focus off an avatar.
        let walking = ViewFocus::body([100.0, 200.0, 30.0], true);
        assert_eq!(walking.map(Some(1)), 1);
        let f = walking.resolve(cam_at_northshire());
        assert!(
            (f[0] - 100.0).abs() < 0.01 && (f[1] - 200.0).abs() < 0.01,
            "{f:?}"
        );
    }

    /// The tile pass runs every world frame on the followed object or else the camera
    /// (`0x66fd50`), so a cinematic's camera holds its inner window even through the body's settle
    /// hold; the debug free-fly eye and a body still settling do not.
    #[test]
    fn a_cinematic_holds_the_inner_window_and_free_flight_does_not() {
        let at = [100.0, 200.0, 30.0];
        assert!(ViewFocus::body(at, true).holds_inner());
        assert!(!ViewFocus::body(at, false).holds_inner());
        assert!(ViewFocus::cinematic(at, false).holds_inner());
        assert!(!ViewFocus::detached(at, true).holds_inner());
        // The cinematic still streams from the camera.
        assert!(!ViewFocus::cinematic(at, false).follows_body());
    }

    #[test]
    fn free_flight_follows_the_camera_and_a_server_less_run_still_has_one() {
        let flying = ViewFocus::detached([100.0, 200.0, 30.0], true);
        let f = flying.resolve(cam_at_northshire());
        assert!((f[0] - SPAWN_XY.0).abs() < 0.01, "{f:?}");
        // The body is still published: the zone authority follows the character.
        assert_eq!(flying.body_pos(), Some([100.0, 200.0, 30.0]));
        // No avatar: the camera, else the spawn point, never the origin.
        assert!((ViewFocus::camera().resolve(cam_at_northshire())[0] - SPAWN_XY.0).abs() < 0.01);
        assert_eq!(
            ViewFocus::camera().resolve(None),
            [SPAWN_XY.0, SPAWN_XY.1, 0.0]
        );
    }
}

#[cfg(test)]
mod straddler_tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    fn tile_listing(uids: &[u32]) -> TileState {
        TileState {
            placements: uids.to_vec(),
            ..TileState::requested(Default::default())
        }
    }

    /// A WMO-only map's building is boxed by its WDT entry's extents about origin 0
    /// (`0x6948a6`-`0x6948c5`), not the map centre an ADT's placements take.
    #[test]
    fn the_global_wmo_takes_its_entrys_box_about_origin_zero() {
        let g = benilla_formats::GlobalWmo {
            model: "w.wmo".into(),
            position: [0.0; 3],
            rotation: [0.0; 3],
            doodad_set: 0,
            name_set: 0,
            extents: [[-4.0, -1.0, -6.0], [8.0, 3.0, 9.0]],
        };
        assert_eq!(
            super::global_wmo_instance(&g).bounds,
            [[-9.0, -8.0, -1.0], [6.0, 4.0, 3.0]]
        );
    }

    fn straddler(owner: (i32, i32), entities: Vec<Entity>) -> Placement {
        Placement {
            uid: 0,
            ident: PlacementIdent::default(),
            model: ModelHandle::M2(Default::default()),
            transform: Transform::IDENTITY,
            entities,
            spawned: true,
            doodad_set: 0,
            name_set: 0,
            doodads: Vec::new(),
            portal_instance: None,
            refs: 1,
            owner,
            map_box: None,
            chunks: Vec::new(),
            root_entities: 0,
            awaits_ground: None,
        }
    }

    /// tortoise: a reused uniqueId splits into two placements, every copy of one placement shares
    /// its key (a drifted copy included, and after the id's first holder is released), and an
    /// exact double under another uniqueId joins the placement it would stack on.
    #[test]
    fn placements_key_by_what_they_are_not_only_by_unique_id() {
        let mut placements = Placements::default();
        let m2 = |model: &str, at: [f32; 3], turn: f32| {
            PlacementIdent::new(model, at, [0.0, turn, 0.0], 1.0, 0)
        };
        let fence = m2("world/elwynn/fence.m2", [-8937.0, -107.0, 83.0], 90.0);
        let file = |placements: &mut Placements, uid: u32, ident: PlacementIdent| {
            let (key, known) = placements.key_for(uid, &ident);
            if !known {
                let mut p = straddler((0, 0), Vec::new());
                (p.uid, p.ident) = (uid, ident);
                placements.insert(key, p);
            }
            (key, known)
        };
        assert_eq!(file(&mut placements, 7, fence), (7, false));
        assert_eq!(
            file(&mut placements, 7, fence),
            (7, true),
            "a straddler's copy"
        );
        let drifted = m2(r"WORLD\ELWYNN\FENCE.M2", [-8937.0, -107.0, 83.23], 90.0);
        assert_eq!(
            file(&mut placements, 7, drifted),
            (7, true),
            "a copy whose height drifted, in another case and separator, is the same placement"
        );
        let far = m2("world/elwynn/fence.m2", [-9548.0, -1412.0, 56.0], 90.0);
        let (other, known) = file(&mut placements, 7, far);
        assert!(
            !known && other != 7,
            "a different placement under the same id"
        );
        assert_eq!(file(&mut placements, 7, far), (other, true));
        assert_eq!(
            file(&mut placements, 9, fence),
            (7, true),
            "an exact double under another id joins the first"
        );
        let as_mdx = m2(r"world\elwynn\fence.mdx", [-8937.0, -107.0, 83.0], 90.0);
        assert_eq!(
            file(&mut placements, 11, as_mdx),
            (7, true),
            "a double another tile names by the model's .mdx path is the same file"
        );
        let a_turn_on = m2("world/elwynn/fence.m2", [-8937.0, -107.0, 83.0], 450.0);
        let a_turn_back = m2("world/elwynn/fence.m2", [-8937.0, -107.0, 83.0], -270.0);
        assert_eq!(file(&mut placements, 12, a_turn_on), (7, true));
        assert_eq!(
            file(&mut placements, 13, a_turn_back),
            (7, true),
            "a double written a full turn on or back faces the same way"
        );
        let mut resaved = fence;
        resaved.scale += 1;
        assert_eq!(
            file(&mut placements, 14, resaved),
            (7, true),
            "a re-saved double's scale is one MDDF unit off"
        );
        resaved.scale += 1;
        assert_eq!(
            file(&mut placements, 15, resaved),
            (15, false),
            "two units off is another size"
        );
        placements.remove(15);
        let turned = m2("world/elwynn/fence.m2", [-8937.0, -107.0, 83.0], 0.0);
        assert_eq!(
            file(&mut placements, 10, turned),
            (10, false),
            "a second fence on the same spot, turned, is its own placement"
        );
        placements.remove(7);
        assert_eq!(
            file(&mut placements, 7, far),
            (other, true),
            "the alias outlives the id's first holder"
        );
        placements.remove(other);
        assert!(
            placements.aliases.is_empty(),
            "each alias leaves with its placement"
        );
        assert!(!placements.spots.values().any(|&k| k == 7 || k == other));
    }

    fn run_handoff(world: &mut World, dead: (i32, i32), uids: Vec<u32>, merge_on: bool) {
        world
            .run_system_once(
                move |mut commands: Commands,
                      streamer: Res<TerrainStreamer>,
                      mut placements: ResMut<Placements>| {
                    handoff_straddlers(
                        &mut commands,
                        &streamer.tiles,
                        &mut placements,
                        dead,
                        &uids,
                        merge_on,
                        |ground| ground == dead,
                    );
                },
            )
            .unwrap();
    }

    #[test]
    fn a_dead_owner_hands_its_straddler_to_a_loaded_referrer() {
        let mut world = World::new();
        let doodad_ent = world.spawn_empty().id();
        let mut streamer = TerrainStreamer::default();
        streamer.tiles.insert((3, 5), tile_listing(&[7]));
        let mut placements = Placements::default();
        placements
            .by_id
            .insert(7, straddler((3, 4), vec![doodad_ent]));
        world.insert_resource(streamer);
        world.insert_resource(placements);
        run_handoff(&mut world, (3, 4), vec![7], true);
        let placements = world.resource::<Placements>();
        let p = placements.by_id.get(&7).unwrap();
        assert_eq!(
            p.owner,
            (3, 5),
            "ownership must move to the loaded referrer"
        );
        assert!(!p.spawned, "the placement must queue for respawn");
        assert!(p.entities.is_empty());
        assert!(
            world.get_entity(doodad_ent).is_err(),
            "the stale entities must despawn ahead of the respawn"
        );
    }

    #[test]
    fn non_owned_and_merge_off_placements_stay_untouched() {
        let mut world = World::new();
        let e1 = world.spawn_empty().id();
        let e2 = world.spawn_empty().id();
        let mut streamer = TerrainStreamer::default();
        streamer.tiles.insert((3, 5), tile_listing(&[7, 8]));
        let mut placements = Placements::default();
        placements.by_id.insert(7, straddler((3, 5), vec![e1])); // owned by the survivor
        placements.by_id.insert(8, straddler((3, 4), vec![e2])); // owned by the dead tile
        world.insert_resource(streamer);
        world.insert_resource(placements);
        // Merge off: nothing moves, even for the dead tile's own straddler.
        run_handoff(&mut world, (3, 4), vec![7, 8], false);
        {
            let placements = world.resource::<Placements>();
            assert_eq!(placements.by_id.get(&8).unwrap().owner, (3, 4));
            assert!(placements.by_id.get(&8).unwrap().spawned);
        }
        // Merge on: uid 8 hands off, uid 7 (not owned by the dead tile) is untouched.
        run_handoff(&mut world, (3, 4), vec![7, 8], true);
        let placements = world.resource::<Placements>();
        let p7 = placements.by_id.get(&7).unwrap();
        assert_eq!(p7.owner, (3, 5));
        assert!(
            p7.spawned,
            "a placement the dead tile did not own keeps its entities"
        );
        let p8 = placements.by_id.get(&8).unwrap();
        assert_eq!(p8.owner, (3, 5));
        assert!(!p8.spawned);
        assert!(world.get_entity(e1).is_ok());
        assert!(world.get_entity(e2).is_err());
    }

    /// A handed-off straddler respawns, so it holds the world query again until it can collide.
    #[test]
    fn a_handed_off_straddler_is_unsettled_again() {
        let mut world = World::new();
        let e = world.spawn_empty().id();
        let mut streamer = TerrainStreamer::default();
        streamer.tiles.insert((3, 5), tile_listing(&[7]));
        let mut placements = Placements::default();
        placements.by_id.insert(7, straddler((3, 4), vec![e]));
        world.insert_resource(streamer);
        world.insert_resource(placements);
        run_handoff(&mut world, (3, 4), vec![7], true);
        assert!(world.resource::<Placements>().unsettled.contains(&7));
    }

    /// A straddler standing on the dead tile waits for that tile's next request, whether it was up
    /// or still queued: a spawn before it would read the missing ground as lit.
    #[test]
    fn a_straddler_handed_off_its_ground_tile_waits_for_it() {
        for was_up in [true, false] {
            let mut world = World::new();
            let e = world.spawn_empty().id();
            let mut streamer = TerrainStreamer::default();
            streamer.tiles.insert((3, 5), tile_listing(&[7]));
            let mut placements = Placements::default();
            let mut p = straddler((3, 4), vec![e]);
            // `tile_to_world` gives the tile's north-west corner; step into the tile.
            let (x, y) = benilla_formats::tile_to_world(3, 4);
            p.transform.translation = wow_to_bevy([x - 10.0, y - 10.0, 0.0]);
            if !was_up {
                p.spawned = false;
                p.entities.clear();
                placements.pending_spawns = 1;
                placements.unsettled.insert(7);
            }
            placements.by_id.insert(7, p);
            world.insert_resource(streamer);
            world.insert_resource(placements);
            run_handoff(&mut world, (3, 4), vec![7], true);

            let mut placements = world.resource_mut::<Placements>();
            assert_eq!(placements.by_id[&7].owner, (3, 5));
            assert_eq!(placements.by_id[&7].awaits_ground, Some((3, 4)));
            assert_eq!(placements.pending_spawns, 0, "was up: {was_up}");
            assert!(placements.unsettled.is_empty());
            assert_eq!(placements.wake_for_ground(|ground| *ground == (3, 4)), 1);
            assert_eq!(placements.pending_spawns, 1);
            assert!(placements.unsettled.contains(&7));
        }
    }

    /// A doodad held for the ground tile it stands on is neither a pending spawn nor unsettled;
    /// that tile's request queues it, and a release while it is held leaves the count alone.
    #[test]
    fn a_doodad_held_for_its_ground_tile_is_not_counted() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()))
            .init_asset::<M2Model>()
            .init_asset::<WmoModel>();
        let server = app.world().resource::<AssetServer>().clone();
        let mut placements = Placements::default();
        let d = Doodad {
            model: "d.mdx".into(),
            position: [1.0, 2.0, 3.0],
            rotation: [0.0; 3],
            scale: 1.0,
            unique_id: 7,
        };
        register_doodad(&mut placements, &server, &d, (3, 4));
        assert!(placements.hold_for_ground(7, (3, 3)));
        assert!(!placements.hold_for_ground(7, (3, 3)), "held once");
        assert_eq!(placements.pending_spawns, 0);
        assert!(placements.unsettled.is_empty());
        assert_eq!(placements.by_id[&7].awaits_ground, Some((3, 3)));

        assert_eq!(placements.wake_for_ground(|ground| *ground == (9, 9)), 0);
        assert_eq!(placements.pending_spawns, 0, "another tile's request");
        assert_eq!(placements.wake_for_ground(|ground| *ground == (3, 3)), 1);
        assert_eq!(placements.pending_spawns, 1, "its own tile's request");
        assert!(placements.unsettled.contains(&7));
        assert_eq!(placements.by_id[&7].awaits_ground, None);
        assert!(placements.awaiting_ground.is_empty());

        // A building is never held, and nor is a doodad already up.
        let w = WmoInstance {
            model: "w.wmo".into(),
            position: [0.0; 3],
            rotation: [0.0; 3],
            unique_id: 9,
            doodad_set: 0,
            name_set: 0,
            bounds: [[0.0; 3], [1.0; 3]],
        };
        register_wmo(&mut placements, &server, &w);
        assert!(!placements.hold_for_ground(9, (3, 3)));
        assert_eq!(placements.by_id[&9].awaits_ground, None);
        assert_eq!(placements.pending_spawns, 2);

        // Released while held: the count is the building's alone, and the key leaves the list.
        assert!(placements.hold_for_ground(7, (3, 3)));
        assert_eq!(placements.pending_spawns, 1);
        let mut world = World::new();
        world.insert_resource(placements);
        world
            .run_system_once(
                |mut commands: Commands, mut placements: ResMut<Placements>| {
                    release_placement(
                        &mut commands,
                        &mut placements,
                        7,
                        &mut StreamActivity::default(),
                    );
                },
            )
            .unwrap();
        let mut placements = world.remove_resource::<Placements>().unwrap();
        assert!(!placements.by_id.contains_key(&7));
        assert_eq!(placements.pending_spawns, 1);
        placements.wake_for_ground(|_| false);
        assert!(placements.awaiting_ground.is_empty());
    }

    /// A newly registered doodad or building is unsettled until it can collide; a second referrer
    /// only adds a ref.
    #[test]
    fn a_registered_placement_is_unsettled() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()))
            .init_asset::<M2Model>()
            .init_asset::<WmoModel>();
        let server = app.world().resource::<AssetServer>().clone();
        let mut placements = Placements::default();
        let d = Doodad {
            model: "d.mdx".into(),
            position: [1.0, 2.0, 3.0],
            rotation: [0.0; 3],
            scale: 1.0,
            unique_id: 7,
        };
        register_doodad(&mut placements, &server, &d, (3, 4));
        let w = WmoInstance {
            model: "w.wmo".into(),
            position: [0.0; 3],
            rotation: [0.0; 3],
            unique_id: 9,
            doodad_set: 0,
            name_set: 0,
            bounds: [[0.0; 3], [1.0; 3]],
        };
        register_wmo(&mut placements, &server, &w);
        assert!(placements.unsettled.contains(&7), "the doodad");
        assert!(placements.unsettled.contains(&9), "the building");
        assert_eq!(placements.pending_spawns, 2, "one pending spawn each");
        placements.unsettled.clear();
        register_doodad(&mut placements, &server, &d, (3, 5));
        assert!(placements.unsettled.is_empty(), "a second referrer");
        assert_eq!(placements.by_id[&7].refs, 2);
        assert_eq!(
            placements.pending_spawns, 2,
            "a second referrer spawns nothing"
        );
    }

    /// The interior sync walks the buildings' own list: a building is in it from its registration
    /// to its release, reads as resident once it has spawned, and no doodad is ever in it.
    #[test]
    fn the_interior_sync_walks_the_buildings_alone() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()))
            .init_asset::<M2Model>()
            .init_asset::<WmoModel>();
        let server = app.world().resource::<AssetServer>().clone();
        let mut placements = Placements::default();
        let d = Doodad {
            model: "d.mdx".into(),
            position: [1.0, 2.0, 3.0],
            rotation: [0.0; 3],
            scale: 1.0,
            unique_id: 7,
        };
        register_doodad(&mut placements, &server, &d, (3, 4));
        let w = WmoInstance {
            model: "w.wmo".into(),
            position: [0.0; 3],
            rotation: [0.0; 3],
            unique_id: 9,
            doodad_set: 0,
            name_set: 0,
            bounds: [[0.0; 3], [1.0; 3]],
        };
        register_wmo(&mut placements, &server, &w);
        register_wmo(&mut placements, &server, &w);
        assert_eq!(placements.wmos.iter().copied().collect::<Vec<_>>(), [9]);
        assert_eq!(spawned_wmos(&placements).count(), 0, "not in the world yet");
        placements.by_id.get_mut(&7).unwrap().spawned = true;
        placements.by_id.get_mut(&9).unwrap().spawned = true;
        let instance = app.world_mut().spawn_empty().id();
        placements.by_id.get_mut(&9).unwrap().portal_instance = Some(instance);
        assert_eq!(spawned_wmos(&placements).collect::<Vec<_>>(), [instance]);

        // A second copy of the same model is another building: the units it streams in under look
        // for their room again.
        let mut residency = WmoResidency::default();
        residency.update(spawned_wmos(&placements));
        let one = residency.generation();
        residency.update(spawned_wmos(&placements));
        assert_eq!(residency.generation(), one, "nothing changed");
        let copy = WmoInstance {
            unique_id: 10,
            // tortoise: on the first one's very spot it would be a re-saved tile's copy, and join it.
            position: [50.0, 0.0, 0.0],
            ..w.clone()
        };
        register_wmo(&mut placements, &server, &copy);
        let second = app.world_mut().spawn_empty().id();
        let p = placements.by_id.get_mut(&10).unwrap();
        (p.spawned, p.portal_instance) = (true, Some(second));
        residency.update(spawned_wmos(&placements));
        assert_ne!(residency.generation(), one, "the copy counts");
        placements.by_id.remove(&10);
        placements.wmos.remove(&10);

        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut commands = Commands::new(&mut queue, app.world());
        let mut activity = StreamActivity::default();
        release_placement(&mut commands, &mut placements, 9, &mut activity);
        assert_eq!(
            spawned_wmos(&placements).count(),
            1,
            "its second referrer holds it"
        );
        release_placement(&mut commands, &mut placements, 9, &mut activity);
        assert!(placements.wmos.is_empty());
        assert_eq!(spawned_wmos(&placements).count(), 0);
    }

    /// A chunk's MCRF files its doodads under the chunk its vertices cover: the key of a point
    /// inside it, half a chunk in from its first vertex, not of a neighbour.
    #[test]
    fn a_chunks_doodads_are_filed_under_its_own_key() {
        let mut placements = Placements::default();
        placements.by_id.insert(7, straddler((3, 4), Vec::new()));
        // A chunk whose first vertex, its greatest x and y, lies a hair north-west of its grid line,
        // as a float position can: its own key is half a chunk in, not at the vertex.
        let size = benilla_formats::CHUNK_SIZE;
        let (x, y) = (500.01, 300.01);
        let mut positions = vec![[x, y, 0.0]; 145];
        positions[144] = [x - size, y - size, 0.0];
        let chunk = benilla_formats::ChunkMesh {
            positions,
            normals: Vec::new(),
            uvs: Vec::new(),
            indices: Vec::new(),
            holes: 0,
            base_texture: None,
            layer_textures: Vec::new(),
            layer_effect_ids: Vec::new(),
            layer_marks: Vec::new(),
            alpha_map: None,
            shadow: None,
            pred_tex: [0; 64],
            no_effect_doodad: [false; 64],
            index_x: 0,
            index_y: 0,
            area_id: 0,
            impassable: false,
            liquids: Vec::new(),
            doodad_uids: vec![7],
        };
        link_chunk_doodads(&mut placements, &[chunk], &HashMap::new());
        let inside = residency::chunk_key(x - 1.0, y - 1.0);
        assert_eq!(placements.by_id[&7].chunks, vec![inside]);
        assert_ne!(
            inside,
            residency::chunk_key(x, y),
            "the vertex's own key is the neighbour's"
        );
        assert_ne!(inside, residency::chunk_key(x + 1.0, y + 1.0));
        assert_ne!(inside, residency::chunk_key(x - size - 1.0, y - size - 1.0));
    }
}

#[cfg(test)]
mod inner_hold_tests {
    use std::path::Path;

    use super::*;
    use benilla_assets::ChunkShading;
    use benilla_formats::ChunkMesh;
    use bevy::asset::io::memory::{Dir, MemoryAssetReader};
    use bevy::asset::io::{AssetSourceBuilder, Reader};
    use bevy::asset::{AssetLoader, LoadContext};
    use bevy::ecs::system::RunSystemOnce;

    /// How long the test loader takes over a tile: far longer than a frame.
    const SLOW_READ: Duration = Duration::from_millis(150);

    /// A tile with `chunks` and nothing else.
    fn tile_of(chunks: Vec<ChunkMesh>) -> AdtTile {
        AdtTile {
            shading: vec![ChunkShading::default(); chunks.len()],
            layer_array: Handle::default(),
            alpha_array: Handle::default(),
            shadow_array: Handle::default(),
            doodads: Vec::new(),
            wmos: Vec::new(),
            chunks,
        }
    }

    /// A slow disk: every `.adt` read takes [`SLOW_READ`] and yields an empty tile.
    #[derive(Default, TypePath)]
    struct SlowAdtLoader;

    impl AssetLoader for SlowAdtLoader {
        type Asset = AdtTile;
        type Settings = ();
        type Error = std::io::Error;

        async fn load(
            &self,
            reader: &mut dyn Reader,
            _settings: &(),
            _ctx: &mut LoadContext<'_>,
        ) -> Result<AdtTile, Self::Error> {
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).await?;
            std::thread::sleep(SLOW_READ);
            Ok(tile_of(Vec::new()))
        }

        fn extensions(&self) -> &[&str] {
            &["adt"]
        }
    }

    /// A hung disk: every `.hung` read stays loading for ever.
    #[derive(Default, TypePath)]
    struct HungAdtLoader;

    impl AssetLoader for HungAdtLoader {
        type Asset = AdtTile;
        type Settings = ();
        type Error = std::io::Error;

        async fn load(
            &self,
            _reader: &mut dyn Reader,
            _settings: &(),
            _ctx: &mut LoadContext<'_>,
        ) -> Result<AdtTile, Self::Error> {
            std::future::pending::<()>().await;
            unreachable!("a pending future never resolves")
        }

        fn extensions(&self) -> &[&str] {
            &["hung"]
        }
    }

    /// The wait alone, over a memory source and the slow and hung loaders, with tile (32, 44)
    /// just requested from `file` and held inner when `held`.
    fn waiting_app(held: bool) -> (App, Handle<AdtTile>) {
        waiting_app_on("t_32_44.adt", held)
    }

    fn waiting_app_on(file: &str, held: bool) -> (App, Handle<AdtTile>) {
        let dir = Dir::default();
        dir.insert_asset(Path::new(file), vec![0u8; 4]);
        let mut app = App::new();
        app.register_asset_source(
            "mem",
            AssetSourceBuilder::new(move || Box::new(MemoryAssetReader { root: dir.clone() })),
        );
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()));
        app.init_asset::<AdtTile>();
        app.register_asset_loader(SlowAdtLoader);
        app.register_asset_loader(HungAdtLoader);
        app.init_resource::<StreamActivity>();
        app.add_systems(Update, await_inner_tiles);
        let handle: Handle<AdtTile> = app
            .world()
            .resource::<AssetServer>()
            .load(format!("mem://{file}"));
        let mut state = TerrainStreamer::default();
        state
            .tiles
            .insert((32, 44), TileState::requested(handle.clone()));
        state.inner = if held { vec![(32, 44)] } else { Vec::new() };
        state.plan = Some(StreamPlan {
            desired: vec![(32, 44)],
            quiet: false,
        });
        app.insert_resource(state);
        (app, handle)
    }

    /// The frame does not go on while a held inner tile is still being read (`0x698689`): after
    /// one update the tile is in `Assets`, where a frame that only requests it would not have it.
    #[test]
    fn the_frame_waits_for_a_held_inner_tile() {
        let (mut app, handle) = waiting_app(false);
        let t0 = Instant::now();
        app.update();
        assert_eq!(app.world().resource::<StreamActivity>().wait_ms, 0.0);
        // The read takes SLOW_READ, so a frame faster than that has no tile without the wait;
        // a slower machine may already have it.
        if t0.elapsed() < SLOW_READ {
            assert!(!app.world().resource::<Assets<AdtTile>>().contains(&handle));
        }

        let (mut app, handle) = waiting_app(true);
        app.update();
        assert!(
            app.world().resource::<Assets<AdtTile>>().contains(&handle),
            "a held inner tile is loaded by the end of the frame that requested it"
        );
        assert!(app.world().resource::<StreamActivity>().wait_ms > 0.0);
    }

    /// The idle skip follows the focus chunk: one chunk's step inside a tile is a new window, so
    /// the row ahead is requested and held before the body reaches it.
    #[test]
    fn a_step_within_a_tile_is_a_new_window() {
        let at = |wow_x: f32| StreamWindow::at(177.0, wow_x, -3752.2);
        // Shimmering Flats, tile row 42 (x −5333.3 to −5866.7), heading south.
        let (here, ahead) = (at(-5560.0), at(-5560.0 - benilla_formats::CHUNK_SIZE));
        assert_eq!(here.focus_tile(), ahead.focus_tile());
        let state = TerrainStreamer {
            window: Some(here),
            ..Default::default()
        };
        assert!(state.streamed(&here));
        assert!(
            !state.streamed(&ahead),
            "a chunk's step moves the window, though the focus tile is the same"
        );
    }

    /// A read that never finishes is waited on for one capped stall, then streams on unwaited:
    /// the next frame does not wait again, though the tile is still unspawned and the world
    /// never settles.
    #[test]
    fn a_hung_inner_read_costs_one_capped_wait() {
        const CAP: Duration = Duration::from_millis(60);
        let (mut app, handle) = waiting_app_on("t_32_44.hung", true);
        app.insert_resource(InnerWaitCap(CAP));

        let t0 = Instant::now();
        app.update();
        assert!(t0.elapsed() >= CAP, "the first frame waits out the cap");
        assert!(app.world().resource::<TerrainStreamer>().tiles[&(32, 44)].gave_up);

        // Every frame that waits adds its wait, however short, so none added is none waited.
        app.world_mut().resource_mut::<StreamActivity>().wait_ms = 0.0;
        app.update();
        assert_eq!(
            app.world().resource::<StreamActivity>().wait_ms,
            0.0,
            "a given-up read is not waited on again"
        );
        assert!(!app.world().resource::<Assets<AdtTile>>().contains(&handle));
    }

    /// A flat chunk with one drawn triangle, enough for a cell mesh.
    fn drawn_chunk() -> ChunkMesh {
        ChunkMesh {
            positions: (0..145).map(|i| [i as f32, 0.0, 0.0]).collect(),
            normals: Vec::new(),
            uvs: vec![[0.0, 0.0]; 145],
            indices: vec![0, 1, 17],
            holes: 0,
            base_texture: None,
            layer_textures: Vec::new(),
            layer_effect_ids: Vec::new(),
            layer_marks: Vec::new(),
            alpha_map: None,
            shadow: None,
            pred_tex: [0; 64],
            no_effect_doodad: [false; 64],
            index_x: 0,
            index_y: 0,
            area_id: 0,
            impassable: false,
            liquids: Vec::new(),
            doodad_uids: Vec::new(),
        }
    }

    /// While paced the furnisher caps an outer-ring tile at four cells a frame, but builds a held
    /// inner tile whole first, as the reference builds an inner chunk with no limit (`0x6986a5`),
    /// even when the outer tile sorts nearer.
    #[test]
    fn a_held_inner_tile_furnishes_whole_in_one_frame() {
        let mut world = World::new();
        let mut adts = Assets::<AdtTile>::default();
        let mut state = TerrainStreamer {
            focus: (32, 44),
            ..Default::default()
        };
        // Both a tile from the focus; the outer one sorts first by key.
        for tile in [(31, 44), (33, 44)] {
            let handle = adts.add(tile_of((0..256).map(|_| drawn_chunk()).collect()));
            let root = world.spawn_empty().id();
            state.tiles.insert(
                tile,
                TileState {
                    entity: Some(root),
                    material: Some(Handle::default()),
                    ..TileState::requested(handle)
                },
            );
        }
        state.inner = vec![(33, 44)];
        world.insert_resource(state);
        world.insert_resource(adts);
        world.insert_resource(Assets::<Mesh>::default());
        world.init_resource::<StreamActivity>();
        world.insert_resource(ViewFocus::body([0.0; 3], true));
        world.run_system_once(furnish_tile_cells).unwrap();

        let state = world.resource::<TerrainStreamer>();
        let inner = &state.tiles[&(33, 44)];
        assert!(
            inner.furnished && inner.next_cell == 16,
            "the inner tile builds all 16 cells in its frame (got {})",
            inner.next_cell
        );
        let outer = &state.tiles[&(31, 44)];
        assert!(
            !outer.furnished && outer.next_cell == 0,
            "the outer ring waits: the frame's cap went on the inner tile (got {})",
            outer.next_cell
        );
    }
}
