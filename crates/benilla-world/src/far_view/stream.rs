//! The ring of far tiles around the view: which map tiles are in it, how fine each is drawn, and
//! their entities. A tile not read yet shows the `.wdl` hull in its place.

use std::collections::{HashMap, HashSet};

use bevy::camera::visibility::NoAutoAabb;
use bevy::pbr::ExtendedMaterial;
use bevy::prelude::*;
use bevy::render::render_resource::Buffer;

use benilla_assets::materials::{
    FarTileExt, FarTileMaterial, FarWaterExt, FarWaterMaterial, WdlMaterial,
};
use benilla_assets::{computed_picture, MapCatalogRes, WdtIndex};
use benilla_farview::ring::{self, TileId};
use benilla_farview::Want;

use super::objects::{self, ObjectStores, Objects};
use super::workers::{Baked, Job, Workers};
use super::Horizon;
use crate::lighting::{SharedLightBuffer, WowLighting};
use crate::schedule::WorldLive;
use crate::terrain_stream::{TerrainStreamer, ViewFocus};
use crate::view::{ViewDistance, WorldCamera};
use crate::water_mirror::WaterMirror;
use crate::wdl::WdlStreamer;
use crate::world_map::CurrentMap;

/// Finished tiles taken up per frame: each is a mesh and up to three pictures to upload.
const TILES_PER_FRAME: usize = 4;

/// The view moves this far before the ring is planned again, yards.
const REPLAN_YARDS: f32 = 30.0;

/// While tiles are missing the plan is renewed this often, seconds, for their order.
const REPLAN_SECS: f32 = 0.5;

/// How far past the ring's edge a tile is kept, yards, so a step back costs nothing.
const KEEP_YARDS: f32 = 200.0;

/// Terrain this far past the fog's end is the flat fog colour whatever its picture: it gets none.
const PAST_FOG_YARDS: f32 = 300.0;

/// A tile nobody has drawn yet goes before a finer look at one that stands, as if it were nearer by
/// this many yards.
const FIRST_LOOK_YARDS: f32 = 3000.0;

/// Eastern Kingdoms and Kalimdor lie in a sea that goes on where their tiles end.
const OPEN_SEA_MAPS: [u32; 2] = [0, 1];

const OPEN_SEA: Want = Want {
    level: None,
    picture: None,
    water: true,
    landmarks: false,
};

pub(super) fn add(app: &mut App) {
    app.init_resource::<FarTiles>().add_systems(
        Update,
        stream_far_tiles
            // The map's tile index, and the hull that stands in.
            .after(crate::schedule::WorldStage::Stream)
            .after(crate::wdl::WdlStream)
            // This frame's fog.
            .in_set(crate::lighting::LightingConsumeSet),
    );
}

/// One tile of the ring.
#[derive(Default)]
struct Tile {
    entity: Option<Entity>,
    water: Option<Entity>,
    /// What is drawn; nothing named is the `.wdl` hull.
    has: Want,
    want: Want,
    /// Its ADT could not be read: the hull stays.
    unreadable: bool,
    /// What its entities were last told: whether no detailed tile stands here, and which they were.
    told: Option<(bool, [Option<Entity>; 2])>,
}

impl Tile {
    fn despawn(&self, commands: &mut Commands) {
        for e in [self.entity, self.water].into_iter().flatten() {
            commands.entity(e).despawn();
        }
    }

    /// Takes the tile's ground and water out of the world: the view came so near that all of it
    /// lies inside the wall. Its landmarks stay known, as one of them may reach past the wall.
    fn undraw(&mut self, commands: &mut Commands) {
        self.despawn(commands);
        (self.entity, self.water) = (None, None);
        self.has = Want {
            landmarks: self.has.landmarks,
            ..Want::default()
        };
    }

    /// Tells the shaders whether the tile is `bare` of detailed ground, so that it draws what lies
    /// before the wall too: toward the picture's sides the wall's plane reaches past the square the
    /// detailed world is loaded in, and the sky shone through between them.
    fn tell(&mut self, bare: bool, commands: &mut Commands) {
        let now = Some((bare, [self.entity, self.water]));
        if self.told == now {
            return;
        }
        self.told = now;
        for e in [self.entity, self.water].into_iter().flatten() {
            commands
                .entity(e)
                .insert(bevy::mesh::MeshTag::new(u32::from(bare)));
        }
    }

    /// What is still to be made.
    fn missing(&self) -> Option<Want> {
        let differs = |has: Option<usize>, want: Option<usize>| want.filter(|_| has != want);
        let want = Want {
            level: differs(self.has.level, self.want.level),
            picture: differs(self.has.picture, self.want.picture),
            water: self.want.water && !self.has.water,
            landmarks: self.want.landmarks && !self.has.landmarks,
        };
        (!self.unreadable && want != Want::default()).then_some(want)
    }
}

/// What a plan was made for.
#[derive(Clone, Copy, PartialEq)]
struct View {
    at: [f32; 2],
    farclip: f32,
    reach: f32,
    /// Where the ground is fogged out.
    fog_end: f32,
}

impl View {
    /// Whether a plan for `self` no longer serves `now`.
    fn stale(&self, now: &View) -> bool {
        (self.at[0] - now.at[0]).hypot(self.at[1] - now.at[1]) > REPLAN_YARDS
            || self.farclip != now.farclip
            || self.reach != now.reach
            || (self.fog_end - now.fog_end).abs() > PAST_FOG_YARDS / 2.0
    }

    /// What a tile `d` yards away should be drawn with, from what it `has`.
    fn want(&self, d: f32, has: Want) -> Want {
        let drawn = ring::drawn_distance(d, self.farclip);
        Want {
            level: Some(ring::mesh_level(drawn, has.level)),
            // A picture that stands is kept when the fog closes in: the zone may open up again.
            picture: if d < self.fog_end + PAST_FOG_YARDS {
                Some(ring::picture_size(drawn, has.picture))
            } else {
                has.picture
            },
            water: true,
            landmarks: objects::wanted(),
        }
    }

    /// What a tile that lies whole inside the wall is read for: its landmarks alone. The wall is
    /// a plane before the eye, so the top of a giant near by can stand past it.
    fn want_inside() -> Want {
        Want {
            landmarks: objects::wanted(),
            ..Want::default()
        }
    }
}

/// The ring and the threads that fill it.
#[derive(Resource, Default)]
struct FarTiles {
    /// Running while a far view is open; closing it ends them and frees their archives.
    workers: Option<Workers>,
    /// The map directory the tiles are for.
    map: String,
    tiles: HashMap<TileId, Tile>,
    planned: Option<(View, f32)>,
    /// Tiles still to come, as of the last plan.
    left: usize,
    shared: Option<Shared>,
    /// The landmarks the tiles name.
    objects: Objects,
}

/// What every tile's materials share.
struct Shared {
    light: Buffer,
    water: Handle<FarWaterMaterial>,
    grain: Handle<Image>,
    /// The glow of a tile that has none.
    dark: Handle<Image>,
}

impl Shared {
    fn new(light: &Buffer, mirror: &WaterMirror, stores: &mut Stores) -> Self {
        let grain = benilla_farview::grain::rock_grain();
        Self {
            light: light.clone(),
            water: stores.waters.add(ExtendedMaterial {
                base: StandardMaterial {
                    alpha_mode: AlphaMode::Blend,
                    depth_bias: crate::sky_order::FAR_WATER_BIAS,
                    ..opaque_unlit()
                },
                extension: FarWaterExt {
                    light_buf: light.clone(),
                    mirror: mirror.picture(),
                },
            }),
            grain: stores
                .images
                .add(computed_picture(grain.size as u32, grain.levels, true)),
            dark: stores
                .images
                .add(computed_picture(1, vec![vec![0; 4]], false)),
        }
    }
}

impl FarTiles {
    fn clear(&mut self, commands: &mut Commands) {
        for (_, tile) in self.tiles.drain() {
            tile.despawn(commands);
        }
        self.objects.clear(commands);
        self.planned = None;
        self.left = 0;
    }
}

/// What the stream reads: which map is shown, what tiles it has and how it is lit.
#[derive(bevy::ecs::system::SystemParam)]
struct MapTiles<'w> {
    live: Res<'w, WorldLive>,
    current: Option<Res<'w, CurrentMap>>,
    catalog: Option<Res<'w, MapCatalogRes>>,
    streamer: Option<Res<'w, TerrainStreamer>>,
    wdts: Option<Res<'w, Assets<WdtIndex>>>,
    wdl: Option<Res<'w, WdlStreamer>>,
    light: Option<Res<'w, SharedLightBuffer>>,
    mirror: Option<Res<'w, WaterMirror>>,
}

impl MapTiles<'_> {
    /// The map's id, directory and tile index, once all are known.
    fn shown(&self, focus: &ViewFocus) -> Option<(u32, &str, &WdtIndex)> {
        let map = focus.map(Some(self.current.as_ref()?.0));
        let dir = self.catalog.as_ref()?.0.directory(map)?;
        let wdt = self.wdts.as_ref()?.get(self.streamer.as_ref()?.wdt()?)?;
        Some((map, dir, wdt))
    }
}

/// The asset stores a tile's parts go to.
#[derive(bevy::ecs::system::SystemParam)]
struct Stores<'w> {
    meshes: ResMut<'w, Assets<Mesh>>,
    images: ResMut<'w, Assets<Image>>,
    materials: ResMut<'w, Assets<FarTileMaterial>>,
    waters: ResMut<'w, Assets<FarWaterMaterial>>,
}

#[allow(clippy::too_many_arguments)]
fn stream_far_tiles(
    mut commands: Commands,
    time: Res<Time>,
    horizon: Res<Horizon>,
    view: Res<ViewDistance>,
    lighting: Res<WowLighting>,
    focus: Res<ViewFocus>,
    // Last frame's pose: the ring moves in steps of [`REPLAN_YARDS`].
    camera: Query<&GlobalTransform, With<WorldCamera>>,
    map: MapTiles,
    mut stores: Stores,
    mut object_stores: ObjectStores,
    mut far: ResMut<FarTiles>,
) {
    let far_view = horizon.distance().zip(horizon.reach());
    let shown = map.shown(&focus);
    let (Some((distance, reach)), true, Some((map_id, dir, wdt))) = (far_view, map.live.0, shown)
    else {
        if far.workers.is_some() {
            far.clear(&mut commands);
            far.workers = None;
        }
        return;
    };
    let far = &mut *far;
    if far.map != dir {
        far.clear(&mut commands);
        far.map = dir.to_string();
    }
    let workers = far.workers.get_or_insert_with(Workers::start);
    let (Some(light), Some(mirror)) = (map.light.as_ref(), map.mirror.as_ref()) else {
        return;
    };
    let shared = far
        .shared
        .get_or_insert_with(|| Shared::new(&light.0, mirror, &mut stores));

    for baked in workers.take(TILES_PER_FRAME) {
        if let Some(tile) = far.tiles.get_mut(&baked.id) {
            show(
                tile,
                baked,
                shared,
                &mut far.objects,
                &mut commands,
                &mut stores,
            );
        }
    }
    if let Some(detailed) = map.streamer.as_ref() {
        for (id, tile) in &mut far.tiles {
            tile.tell(!detailed.stands(*id), &mut commands);
        }
    }
    let eye = camera.single().ok().map(|c| c.translation());
    far.objects.update(
        workers,
        &shared.light,
        eye.map(|eye| (eye, view.farclip, distance)),
        time.elapsed_secs(),
        &mut commands,
        &mut stores.meshes,
        &mut stores.images,
        &mut object_stores,
    );

    let knee = ring::haze_knee(distance, view.farclip);
    let [north, west, _] = focus.resolve(eye);
    let now = View {
        at: [north, west],
        farclip: view.farclip,
        reach,
        fog_end: if lighting.fog_end > knee || view.mist > 0.0 {
            distance
        } else {
            lighting.fog_end
        },
    };
    let secs = time.elapsed_secs();
    let due = far
        .planned
        .is_none_or(|(at, when)| at.stale(&now) || (far.left > 0 && secs - when > REPLAN_SECS));
    if !due {
        return;
    }
    far.planned = Some((now, secs));

    let mut kept = HashSet::new();
    let mut jobs = Vec::new();
    for (d, id) in ring::tiles_within(now.at, reach + KEEP_YARDS) {
        let sea = !wdt.has_tile(id.0, id.1);
        // Nothing detailed stands on a position without a tile, so its sea starts at the eye.
        if (sea && !OPEN_SEA_MAPS.contains(&map_id)) || (d > reach && !far.tiles.contains_key(&id))
        {
            continue;
        }
        kept.insert(id);
        let tile = far.tiles.entry(id).or_default();
        if !sea && !ring::reaches_wall(now.at, id, now.farclip) {
            // The detailed world draws all of this tile's ground.
            tile.undraw(&mut commands);
            tile.want = View::want_inside();
            if let Some(want) = tile.missing() {
                jobs.push((d, Job { id, want, sea }));
            }
            continue;
        }
        if tile.entity.is_none() && !sea {
            tile.entity = map
                .wdl
                .as_ref()
                .and_then(|w| w.hull_tile(id))
                .map(|(mesh, material)| {
                    commands
                        .spawn((
                            Mesh3d(stores.meshes.add(mesh)),
                            MeshMaterial3d(material),
                            far_tile(),
                        ))
                        .id()
                });
        }
        tile.want = if sea { OPEN_SEA } else { now.want(d, tile.has) };
        if let Some(want) = tile.missing() {
            let first = if tile.has == Want::default() {
                FIRST_LOOK_YARDS
            } else {
                0.0
            };
            jobs.push((d - first, Job { id, want, sea }));
        }
    }
    far.tiles.retain(|id, tile| {
        let keep = kept.contains(id);
        if !keep {
            tile.despawn(&mut commands);
            far.objects.forget(*id);
        }
        keep
    });
    jobs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let before = far.left;
    far.left = workers.plan(dir, jobs.into_iter().map(|(_, job)| job));
    if (before == 0) != (far.left == 0) {
        debug!(
            "far view: {} tiles around, {} to come",
            far.tiles.len(),
            far.left
        );
    }
}

/// What every far tile's entity carries. It is exterior scene, one object a tile, as the hull it
/// replaces: a room without a window hides it ([`crate::exterior_cull`]).
fn far_tile() -> impl Bundle {
    (Transform::IDENTITY, crate::exterior_cull::ExteriorScene)
}

fn opaque_unlit() -> StandardMaterial {
    StandardMaterial {
        unlit: true,
        ..default()
    }
}

/// Puts a finished tile's parts in the world.
fn show(
    tile: &mut Tile,
    baked: Baked,
    shared: &Shared,
    objects: &mut Objects,
    commands: &mut Commands,
    stores: &mut Stores,
) {
    let Some(parts) = baked.parts else {
        tile.unreadable = true;
        return;
    };
    if let Some(landmarks) = parts.landmarks {
        tile.has.landmarks = true;
        objects.list(baked.id, landmarks);
    }
    // The view came nearer while a thread made the rest: the tile lies inside the wall now.
    if !tile.want.water {
        return;
    }
    if baked.want.water {
        tile.has.water = true;
        tile.water = parts.water.map(|(mesh, bounds)| {
            let mesh = Mesh3d(stores.meshes.add(mesh));
            let material = MeshMaterial3d(shared.water.clone());
            commands
                .spawn((mesh, material, bounds, NoAutoAabb, far_tile()))
                .id()
        });
    }
    if parts.mesh.is_none() && parts.pictures.is_none() {
        return;
    }
    let entity = *tile
        .entity
        .get_or_insert_with(|| commands.spawn(far_tile()).id());
    let mut entity = commands.entity(entity);
    if let Some((mesh, bounds)) = parts.mesh {
        // The bounds are the worker's: reading them off the mesh again would walk its vertices.
        entity.insert((Mesh3d(stores.meshes.add(mesh)), bounds, NoAutoAabb));
        tile.has.level = baked.want.level;
    }
    if let Some(pictures) = parts.pictures {
        let material = stores.materials.add(ExtendedMaterial {
            base: opaque_unlit(),
            extension: FarTileExt {
                ground: stores.images.add(pictures.ground),
                glow: match pictures.glow {
                    Some(glow) => stores.images.add(glow),
                    None => shared.dark.clone(),
                },
                shading: stores.images.add(pictures.shading),
                grain: shared.grain.clone(),
                light_buf: shared.light.clone(),
            },
        });
        entity
            .remove::<MeshMaterial3d<WdlMaterial>>()
            .insert(MeshMaterial3d(material));
        tile.has.picture = baked.want.picture;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: View = View {
        at: [0.0, 0.0],
        farclip: 1277.0,
        reach: 8000.0,
        fog_end: 4000.0,
    };

    #[test]
    fn a_tile_is_drawn_for_its_distance_and_never_finer_than_at_the_wall() {
        let near = VIEW.want(0.0, Want::default());
        assert_eq!(near, VIEW.want(1200.0, Want::default()));
        assert_eq!(near.picture, Some(512));
        let far = VIEW.want(4100.0, Want::default());
        assert!(far.level > near.level);
        assert_eq!(far.picture, Some(128));
    }

    /// Past the fog's end a tile is an outline, but a picture it has is not thrown away.
    #[test]
    fn a_tile_past_the_fog_gets_no_picture_and_keeps_the_one_it_has() {
        assert_eq!(VIEW.want(5000.0, Want::default()).picture, None);
        let has = Want {
            level: Some(3),
            picture: Some(256),
            water: true,
            landmarks: true,
        };
        assert_eq!(VIEW.want(5000.0, has).picture, Some(256));
    }

    #[test]
    fn a_tile_asks_for_what_changed_alone() {
        let mut tile = Tile {
            want: Want {
                level: Some(2),
                picture: Some(256),
                water: true,
                landmarks: true,
            },
            ..default()
        };
        assert_eq!(tile.missing(), Some(tile.want));
        tile.has = tile.want;
        assert_eq!(tile.missing(), None);
        tile.want.level = Some(1);
        let level = Want {
            level: Some(1),
            picture: None,
            water: false,
            landmarks: false,
        };
        assert_eq!(tile.missing(), Some(level));
        tile.unreadable = true;
        assert_eq!(tile.missing(), None);
    }

    /// The shaders hear once of each change: of detailed ground coming or going, and of a part
    /// that is new.
    #[test]
    fn a_tile_tells_its_parts_whether_it_is_bare() {
        let mut world = World::new();
        let parts = [world.spawn_empty().id(), world.spawn_empty().id()];
        let mut tile = Tile {
            entity: Some(parts[0]),
            ..default()
        };
        let tag =
            |world: &World, i: usize| world.get::<bevy::mesh::MeshTag>(parts[i]).map(|t| t.value);
        tile.tell(true, &mut world.commands());
        world.flush();
        assert_eq!((tag(&world, 0), tag(&world, 1)), (Some(1), None));
        tile.water = Some(parts[1]);
        tile.tell(true, &mut world.commands());
        world.flush();
        assert_eq!(tag(&world, 1), Some(1));
        tile.tell(false, &mut world.commands());
        world.flush();
        assert_eq!((tag(&world, 0), tag(&world, 1)), (Some(0), Some(0)));
    }

    /// A tile the view came close to gives its ground back to the detailed world and keeps what
    /// it knows of its landmarks: the top of a giant near by can stand past the wall.
    #[test]
    fn a_tile_inside_the_wall_is_read_for_its_landmarks_alone() {
        let landmarks = Want {
            landmarks: true,
            ..Want::default()
        };
        assert_eq!(View::want_inside(), landmarks);
        let mut tile = Tile {
            want: View::want_inside(),
            ..default()
        };
        assert_eq!(tile.missing(), Some(landmarks));
        tile.has = VIEW.want(0.0, Want::default());
        assert!(tile.has.landmarks && tile.has.level.is_some());
        let mut world = World::new();
        tile.undraw(&mut world.commands());
        assert_eq!(tile.has, landmarks);
        assert_eq!(tile.missing(), None);
    }

    #[test]
    fn a_plan_serves_until_the_view_moves() {
        let mut now = VIEW;
        now.at[0] = 20.0;
        now.fog_end += 100.0;
        assert!(!VIEW.stale(&now));
        now.at[1] = 30.0;
        assert!(VIEW.stale(&now));
        assert!(VIEW.stale(&View {
            fog_end: 3000.0,
            ..VIEW
        }));
        assert!(VIEW.stale(&View {
            farclip: 777.0,
            ..VIEW
        }));
    }

    /// The handover at the wall is the hull's own; only past the wall do the tiles keep their depth,
    /// so far hills hide each other.
    #[test]
    fn the_far_tiles_take_over_at_the_wall_as_the_hull_does() {
        assert_eq!(ring::WALL_OVERLAP, 33.0);
        let ground = benilla_assets::materials::FAR_TILE_WGSL;
        let water = benilla_assets::materials::FAR_WATER_WGSL;
        assert!(ground.contains("const FAR_OVERLAP: f32 = 33.0;"));
        assert!(ground.contains("eye_z < wall - FAR_OVERLAP"));
        // Blended water may not overlap: one side of the wall is the detailed water's alone.
        assert!(water.contains("eye_z <= wall"));
        assert!(benilla_assets::materials::LIQUID_WGSL.contains("clip_z > wow_light.fog_params.w"));
        for line in [
            "depth, air::at_the_wall(w.mist, eye, depth, eye_z, near, wall, FAR_DEPTH_PUSH));",
            "const FAR_DEPTH_PUSH: f32 = 0.999;",
        ] {
            assert!(ground.contains(line) && water.contains(line), "{line}");
        }
    }

    #[test]
    fn far_water_shines_as_the_detailed_water_does() {
        let far = benilla_assets::materials::FAR_WATER_WGSL;
        let shininess = format!(
            "const SHININESS: f32 = {:.1};",
            crate::lighting::WATER_SHININESS
        );
        assert!(far.contains(&shininess));
        // The depth swatch is the same code.
        let code = |src: &str, name: &str| -> Vec<String> {
            let from = src.find(&format!("fn {name}(")).expect("the function");
            let body = &src[from..];
            body[..body.find("\n}").expect("its end")]
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .map(str::to_owned)
                .collect()
        };
        for name in ["swatch_row", "swatch_at"] {
            let near = benilla_assets::materials::LIQUID_WGSL;
            assert_eq!(code(near, name), code(far, name));
        }
        // With `waterDetail` on, the shoals' passage, the look from afar and the glitter's colour
        // are the shared module's, and the detailed water is wholly in that look at the wall.
        let near = benilla_assets::materials::LIQUID_WGSL;
        for call in [
            "water::shelving(",
            "water::from_afar(",
            "water::sun_colour(",
        ] {
            assert!(far.contains(call), "{call}");
        }
        // The detailed water's waves are the module's too, and pass into that look there.
        assert!(near.contains("water::shelving(") && near.contains("water::waved("));
        let shared = benilla_assets::materials::WATER_WGSL;
        for call in ["let far = from_afar(", "sun_colour(sea.spec, sea.diffuse"] {
            assert!(shared.contains(call), "{call}");
        }
        assert!(shared.contains("far, smoothstep(0.5, 0.96, eye_z / wall));"));
    }

    /// Far cliffs begin at the detailed terrain's slope.
    #[test]
    fn far_and_near_cliffs_share_their_slope() {
        for line in [
            "const CLIFF_START: f32 = 0.30;",
            "const CLIFF_FULL: f32 = 0.55;",
        ] {
            assert!(benilla_assets::materials::FAR_TILE_WGSL.contains(line));
            assert!(benilla_assets::materials::TERRAIN_WGSL.contains(line));
        }
    }

    /// The far tiles are lit and fogged by the detailed terrain's own formulas, or a line shows at
    /// the wall.
    #[test]
    fn the_far_tiles_are_lit_and_fogged_as_the_terrain_is() {
        let far = benilla_assets::materials::FAR_TILE_WGSL;
        let near = benilla_assets::materials::TERRAIN_WGSL;
        assert!(near.contains("wow_light.light_ambient.rgb + wow_light.light_diffuse.rgb * ndotl"));
        assert!(far.contains("w.light_ambient.rgb + w.light_diffuse.rgb * max(dot(n, l), 0.0)"));
        // The near ground's shade goes by one law, which far off is the far tiles' own.
        assert!(near.contains("shade::sunlight(wow_light.shade"));
        let shade = include_str!("../../../benilla-assets/src/shaders/shade.wesl");
        assert!(shade.contains("let flat_law = vec3<f32>(0.3 * rest + 0.7);"));
        assert!(far.contains("(color * primary + bright) * (0.3 * s.a + 0.7)"));
        assert!(near.contains("wow_light.light_spec.rgb * pow(ndoth, wow_light.light_spec.w)"));
        assert!(near.contains("in.specular * specmask * shadow_lit"));
        assert!(far.contains("w.light_spec.rgb * pow(max(dot(up, h), 0.0), w.light_spec.w)"));
        assert!(far.contains(" * picture.a * s.a;"));
        assert!(near.contains("air::ramp(wow_light.fog_params.xy, eye_z)"));
        for far in [far, benilla_assets::materials::FAR_WATER_WGSL] {
            assert!(far.contains("air::far_visibility(w.fog_params, eye_z, along)"));
        }
        // The shared function is `ring::far_visibility` on the eye's own way, line for line.
        let air = benilla_assets::materials::AIR_WGSL;
        for line in [
            format!("const HAZE_KNEE: f32 = {:.1};", ring::HAZE_KNEE).as_str(),
            "return max(min(HAZE_KNEE, fog.z * 0.5), fog.w);",
            "let t = clamp((eye_z - bend) / max(fog.z * run - bend, 0.001), 0.0, 1.0);",
            "return 1.0 - t * t;",
            "return ramp(fog.xy, min(eye_z, knee(fog))) * closing(fog, eye_z, run);",
        ] {
            assert!(air.contains(line), "{line}");
        }
    }
}
