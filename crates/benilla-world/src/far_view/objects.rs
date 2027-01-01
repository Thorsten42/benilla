//! The far view's landmarks: the large models and buildings the ring's tiles name
//! (`benilla_farview::landmark`), each drawn past the wall as a far copy of its file.
//!
//! A landmark is listed by every tile it touches, so the lists are joined by what a landmark is
//! and where it stands. One far copy of a file serves all its placements; the threads make it
//! ([`super::workers`]), and it is dropped with the last tile that names it. The fire and smoke of
//! a landmark, where they are large enough to show, are its own file's emitters
//! ([`crate::terrain_stream::spawn_far_effects`]).
//!
//! A giant tree far off stands as its card ([`benilla_farview::card`]) and not as its copy: a
//! forest of giants is thousands of parts for the frame to walk and draw one by one, and the
//! cards of a neighbourhood (a [`Grove`]) are one mesh. Which of the two a tree is goes by how
//! far it is from the eye, in its own heights.

use std::collections::{HashMap, HashSet};

use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{NoAutoAabb, NoFrustumCulling};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::pbr::ExtendedMaterial;
use bevy::prelude::*;
use bevy::render::render_resource::{Buffer, Face};

use benilla_assets::coords::{bevy_to_wow, placement_rotation, wow_to_bevy};
use benilla_assets::materials::{FarObjectExt, FarObjectMaterial};
use benilla_assets::{m2_url, texture_url, M2Model};
use benilla_farview::card::Card;
use benilla_farview::gate::{Gate, When};
use benilla_farview::landmark::{self, Blend, Draw, EffectSize, Key, Kind};
use benilla_farview::ring::{TileId, WALL_OVERLAP};
use benilla_farview::Landmark;
use benilla_formats::TILE_SIZE;

use super::workers::{model_part, ModelId, ModelPart, Workers};
use crate::exterior_cull::ExteriorScene;
use crate::sky_order::FAR_OBJECT_BIAS;
use crate::terrain_stream::spawn_far_effects;

/// Finished far copies taken up per frame: each is a few meshes to upload.
const COPIES_PER_FRAME: usize = 2;

/// Frames the primers stand. Each is queued in its first; the rest is slack.
const PRIMER_FRAMES: u8 = 8;

/// `$WOW_FAR_OBJECTS=0` leaves the landmarks out of a far view, to measure what they cost.
pub(super) fn wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("WOW_FAR_OBJECTS").map_or(true, |v| v != "0"))
}

/// A tree stands as its card from this many of its own heights off: there it is a seventh of the
/// picture's height at most, and its card's two flat pictures pass for its crown.
const CARD_HEIGHTS: f32 = 7.0;
/// And never nearer than this, yards: well past the wall of the longest Terrain Distance, so
/// the trees next behind the wall are copies whatever their height.
const CARD_LEAST: f32 = 2000.0;
/// A card is its tree seen from the side: a tree the eye looks up or down at by more than this
/// slope, its rise over its way along the ground, keeps its copy, whose crown has an underside.
const CARD_SLOPE: f32 = 0.2;
/// A grove's cards are blended, the farthest first as its mesh was made; it is made anew when the
/// eye has moved this share of its way to the grove, or the order would show as far crowns
/// painted over near ones.
const GROVE_TURN: f32 = 0.15;
/// A card comes back as its copy only this much nearer, so that a tree at the line does not go
/// to and fro with every step.
const CARD_BACK: f32 = 0.92;
/// A tree taller than this, yards, keeps its copy at any distance: the World Tree is a place of
/// its own, and a card of it would be a card of a whole skyline.
const CARD_TALLEST: f32 = 700.0;
/// The side of a grove's cell, yards: a map tile's.
const GROVE: f32 = TILE_SIZE;

/// `$WOW_FAR_CARDS=0` keeps every tree its far copy, to compare; `$WOW_FAR_CARDS=<heights>` moves
/// the line (0.1 makes cards of all that may be).
fn card_heights() -> Option<f32> {
    static AT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *AT.get_or_init(|| match std::env::var("WOW_FAR_CARDS") {
        Err(_) => Some(CARD_HEIGHTS),
        Ok(v) => v.trim().parse::<f32>().ok().filter(|h| *h > 0.0),
    })
}

/// The distance from the eye, yards, from which a tree `tall` yards high stands as its card;
/// `None` for one that never does.
fn card_from(tall: f32, heights: Option<f32>) -> Option<f32> {
    let heights = heights?;
    (tall > 0.0 && tall <= CARD_TALLEST).then(|| (heights * tall).max(CARD_LEAST))
}

/// The cards of one file in one light and one cell of the map: one mesh.
type GroveKey = (ModelId, bool, [i32; 2]);

/// What one material is made for: a draw of a far copy, in the light of the ground it stands on.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Look {
    kind: Kind,
    shaded: bool,
    draw: Draw,
}

/// One draw of a far copy, uploaded.
struct Part {
    draw: Draw,
    when: When,
    mesh: Handle<Mesh>,
    bounds: Aabb,
}

enum FarCopy {
    /// A thread is making it.
    Asked,
    /// No parts: the file could not be read, or has no surface that shows from afar.
    Ready {
        parts: Vec<Part>,
        effect: EffectSize,
        gate: Option<Gate>,
        card: Option<CardLook>,
    },
}

impl Carded {
    /// Whether the tree stands as its card with its middle `way` from the eye: far enough off,
    /// and seen from the side. One that does comes back as its copy a little later than it
    /// went, so that a tree at the line does not go to and fro with every step.
    fn stands(&self, way: Vec3) -> bool {
        let (near, steep) = if self.shown {
            (CARD_BACK, 1.0 / CARD_BACK)
        } else {
            (1.0, 1.0)
        };
        way.length() > self.from * near && way.y.abs() <= CARD_SLOPE * steep * way.xz().length()
    }
}

/// A file's card, uploaded: its picture and where its quads stand.
struct CardLook {
    picture: Handle<Image>,
    shape: Card,
}

/// A grove that stands: a tile's cards of one file, in one mesh.
struct Grove {
    entity: Entity,
    /// Its middle, and where the eye was when its cards were put in order.
    centre: Vec3,
    seen_from: Vec3,
}

/// A landmark that can stand as its card.
struct Carded {
    grove: GroveKey,
    /// From this far off the eye it does, yards.
    from: f32,
    /// It stands as its card now, and has no parts of its own.
    shown: bool,
}

/// A landmark's fire and smoke past the wall.
enum Effects {
    /// It has none that show.
    None,
    /// Its file is loading, for the emitters.
    Loading(Handle<M2Model>),
    Burning(Vec<Entity>),
}

/// A landmark in the world.
struct Standing {
    id: ModelId,
    at: Transform,
    shaded: bool,
    /// Its far copy's parts; none while it stands as its card.
    entities: Vec<(Entity, When)>,
    card: Option<Carded>,
    effects: Effects,
    /// A ball around all of it, Bevy world space.
    centre: Vec3,
    radius: f32,
    /// All of it lies before the wall, where the detailed model is drawn, or past the far view's
    /// end, where it has faded into the sky: its far copy is not drawn.
    unseen: bool,
    gate: Option<Gate>,
    /// The gate shows the eye its show piece.
    through: bool,
}

impl Standing {
    /// Whether no point of it can lie past a wall `wall` yards before `eye`. The wall is a plane
    /// across the view, so nothing nearer than it in any direction is past it.
    fn within(&self, eye: Vec3, wall: f32) -> bool {
        self.centre.distance(eye) + self.radius < wall - WALL_OVERLAP
    }

    /// Whether all of it lies more than `end` yards from `eye`, where the far view is gone into
    /// the sky (`air.wesl`'s `closing`): no pixel of it would show.
    fn beyond(&self, eye: Vec3, end: f32) -> bool {
        self.centre.distance(eye) - self.radius > end
    }

    /// Whether its gate shows its show piece to an eye at `eye`.
    fn shows_through_gate(&self, eye: Vec3) -> bool {
        self.gate.as_ref().is_some_and(|gate| {
            let local = self.at.compute_affine().inverse().transform_point3(eye);
            gate.shows(bevy_to_wow(local))
        })
    }

    /// Whether a part that is drawn `when` is drawn now.
    fn draws(&self, when: When) -> bool {
        !self.unseen
            && match when {
                When::Always => true,
                When::Through => self.through,
                When::Otherwise => !self.through,
            }
    }

    /// Lights its effects once their file is here; whether it still waits for it. They hide
    /// themselves before the wall ([`crate::particles::EmitterFade`]).
    fn kindle(&mut self, commands: &mut Commands, stores: &ObjectStores, now: f32) -> bool {
        let Effects::Loading(file) = &self.effects else {
            return false;
        };
        self.effects = if let Some(model) = stores.models.get(file) {
            let scale = self.at.scale.max_element();
            let shown = |def: &_| EffectSize::of(def).shows(scale);
            Effects::Burning(spawn_far_effects(commands, model, self.at, now, shown))
        } else if stores.server.load_state(file).is_failed() {
            Effects::None
        } else {
            return true;
        };
        false
    }

    fn despawn(&self, commands: &mut Commands) {
        let effects = match &self.effects {
            Effects::Burning(effects) => &effects[..],
            Effects::None | Effects::Loading(_) => &[],
        };
        let parts = self.entities.iter().map(|(entity, _)| entity);
        for &entity in parts.chain(effects) {
            commands.entity(entity).despawn();
        }
    }
}

/// The landmarks of the ring's tiles and their entities.
#[derive(Default)]
pub(super) struct Objects {
    /// Each tile's list, as it came.
    lists: HashMap<TileId, Vec<Landmark>>,
    standing: HashMap<Key, Standing>,
    copies: HashMap<ModelId, FarCopy>,
    materials: HashMap<Look, Handle<FarObjectMaterial>>,
    /// The groves that stand, and those whose trees changed since their mesh was made.
    groves: HashMap<GroveKey, Grove>,
    stale: HashSet<GroveKey>,
    card_materials: HashMap<(ModelId, bool), Handle<FarObjectMaterial>>,
    /// A list or a far copy came or went since the landmarks were last set up.
    changed: bool,
    /// The effects of a landmark are still loading.
    loading: bool,
    /// The primers and the frames they still stand; `None` before the view has opened.
    primers: Option<(Vec<Entity>, u8)>,
}

/// The asset stores a landmark's parts go to.
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct ObjectStores<'w> {
    materials: ResMut<'w, Assets<FarObjectMaterial>>,
    models: Res<'w, Assets<M2Model>>,
    server: Res<'w, AssetServer>,
}

impl Objects {
    /// Takes the landmarks `tile` names.
    pub(super) fn list(&mut self, tile: TileId, landmarks: Vec<Landmark>) {
        if landmarks.is_empty() && !self.lists.contains_key(&tile) {
            return;
        }
        self.lists.insert(tile, landmarks);
        self.changed = true;
    }

    /// Drops the list of a tile that left the ring.
    pub(super) fn forget(&mut self, tile: TileId) {
        self.changed |= self.lists.remove(&tile).is_some();
    }

    pub(super) fn clear(&mut self, commands: &mut Commands) {
        for (_, standing) in self.standing.drain() {
            standing.despawn(commands);
        }
        for (_, grove) in self.groves.drain() {
            commands.entity(grove.entity).despawn();
        }
        for entity in self
            .primers
            .take()
            .into_iter()
            .flat_map(|(primers, _)| primers)
        {
            commands.entity(entity).despawn();
        }
        *self = Self::default();
    }

    /// Takes up finished far copies, sets up the landmarks anew when something changed, lights
    /// those whose effects have loaded by `now`, hides those that lie whole before the wall
    /// `wall` yards from `eye` or whole past the view's end `end` yards from it, and shows a
    /// gate's show piece or the part it copies, and makes a card of a tree that is far enough
    /// and a copy of one that came near. `view` is `(eye, wall, end)`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn update(
        &mut self,
        workers: &Workers,
        light: &Buffer,
        view: Option<(Vec3, f32, f32)>,
        now: f32,
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        images: &mut Assets<Image>,
        stores: &mut ObjectStores,
    ) {
        self.prime(light, commands, meshes, stores);
        let eye = view.map(|(eye, ..)| eye);
        self.set_up(workers, light, eye, commands, meshes, images, stores);
        if std::mem::take(&mut self.loading) {
            for standing in self.standing.values_mut() {
                self.loading |= standing.kindle(commands, stores, now);
            }
        }
        if let Some((eye, wall, end)) = view {
            let mut turned = Vec::new();
            for (key, standing) in &mut self.standing {
                let unseen = standing.within(eye, wall) || standing.beyond(eye, end);
                let state = (unseen, standing.shows_through_gate(eye));
                if state != (standing.unseen, standing.through) {
                    // A card that leaves or joins the view leaves or joins its grove's mesh.
                    if let Some(card) = standing.card.as_ref().filter(|card| card.shown) {
                        if unseen != standing.unseen {
                            self.stale.insert(card.grove.clone());
                        }
                    }
                    (standing.unseen, standing.through) = state;
                    for &(entity, when) in &standing.entities {
                        show(&mut commands.entity(entity), standing.draws(when));
                    }
                }
                if let Some(card) = &standing.card {
                    if card.stands(standing.centre - eye) != card.shown {
                        turned.push(key.clone());
                    }
                }
            }
            for key in turned {
                self.turn(&key, light, commands, stores);
            }
            // A grove seen from another side has its cards in the wrong order.
            for (key, grove) in &self.groves {
                let moved = grove.seen_from.distance(eye);
                if moved > GROVE_TURN * grove.centre.distance(eye) {
                    self.stale.insert(key.clone());
                }
            }
        }
        self.plant(eye.unwrap_or(Vec3::ZERO), light, commands, meshes, stores);
    }

    /// Makes a card of a copy, or a copy of a card.
    fn turn(
        &mut self,
        key: &Key,
        light: &Buffer,
        commands: &mut Commands,
        stores: &mut ObjectStores,
    ) {
        let Some(standing) = self.standing.get_mut(key) else {
            return;
        };
        let Some(card) = standing.card.as_mut() else {
            return;
        };
        card.shown = !card.shown;
        self.stale.insert(card.grove.clone());
        if card.shown {
            for (entity, _) in standing.entities.drain(..) {
                commands.entity(entity).despawn();
            }
        } else if let Some(FarCopy::Ready { parts, .. }) = self.copies.get(&standing.id) {
            standing.entities = raise(
                parts,
                (standing.id.kind, standing.shaded, standing.at),
                &mut self.materials,
                (light, commands, stores),
                |when| standing.draws(when),
            );
        }
    }

    /// Makes the mesh of every grove whose trees changed anew: the cards that stand in view, the
    /// farthest from `eye` first.
    fn plant(
        &mut self,
        eye: Vec3,
        light: &Buffer,
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        stores: &mut ObjectStores,
    ) {
        if self.stale.is_empty() {
            return;
        }
        let mut trees: HashMap<&GroveKey, Vec<Transform>> = HashMap::new();
        for standing in self.standing.values().filter(|s| !s.unseen) {
            if let Some(card) = standing.card.as_ref().filter(|card| card.shown) {
                if self.stale.contains(&card.grove) {
                    trees.entry(&card.grove).or_default().push(standing.at);
                }
            }
        }
        for at in trees.values_mut() {
            at.sort_by(|a, b| {
                let far = |t: &Transform| t.translation.distance_squared(eye);
                far(b).total_cmp(&far(a))
            });
        }
        for key in &self.stale {
            let shape = match self.copies.get(&key.0) {
                Some(FarCopy::Ready {
                    card: Some(look), ..
                }) => Some(look),
                _ => None,
            };
            let made = shape
                .zip(trees.get(key))
                .and_then(|(look, trees)| Some((look, grove_mesh(&look.shape, trees)?)));
            let Some((look, (mesh, bounds, centre))) = made else {
                if let Some(grove) = self.groves.remove(key) {
                    commands.entity(grove.entity).despawn();
                }
                continue;
            };
            let mesh = Mesh3d(meshes.add(mesh));
            // The mesh holds its trees round its middle, which is where the grove is sorted by
            // among all that blends.
            let stands = Transform::from_translation(centre);
            if let Some(grove) = self.groves.get_mut(key) {
                commands.entity(grove.entity).insert((mesh, bounds, stands));
                (grove.centre, grove.seen_from) = (centre, eye);
                continue;
            }
            let material = self
                .card_materials
                .entry((key.0.clone(), key.1))
                .or_insert_with(|| {
                    let material = card_material(look.picture.clone(), key.1, light);
                    stores.materials.add(material)
                })
                .clone();
            let entity = commands
                .spawn((
                    mesh,
                    MeshMaterial3d(material),
                    bounds,
                    NoAutoAabb,
                    stands,
                    Visibility::Inherited,
                    ExteriorScene,
                ))
                .id();
            let grove = Grove {
                entity,
                centre,
                seen_from: eye,
            };
            self.groves.insert(key.clone(), grove);
        }
        self.stale.clear();
    }

    /// As the view opens, one empty triangle per pipeline a far copy can need stands for a few
    /// frames. Each pipeline is made then, under the loading cover of a login or a change of map,
    /// and not when the first landmark of its kind comes into the picture, where making it stalls
    /// the frame (`pipe_warm` does the same for the detailed world's materials).
    fn prime(
        &mut self,
        light: &Buffer,
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        stores: &mut ObjectStores,
    ) {
        if !wanted() {
            return;
        }
        match &mut self.primers {
            None => {
                let mut primers: Vec<Entity> = pipelines()
                    .into_iter()
                    .map(|(blend, two_sided, flat, colours)| {
                        let look = Look {
                            kind: Kind::Building,
                            shaded: false,
                            draw: Draw {
                                texture: None,
                                wrap: (true, true),
                                blend,
                                two_sided,
                                unlit: false,
                                cut: [0; 3],
                            },
                        };
                        let part = model_part(&primer(flat, colours));
                        commands
                            .spawn((
                                Mesh3d(meshes.add(part.mesh)),
                                MeshMaterial3d(stores.materials.add(material(
                                    &look,
                                    light,
                                    &stores.server,
                                ))),
                                part.bounds,
                                NoAutoAabb,
                                // It covers no pixel, and is drawn wherever the camera looks.
                                NoFrustumCulling,
                                Transform::default(),
                            ))
                            .id()
                    })
                    .collect();
                // A card's pipeline: a textured part's layout, tested.
                let part = model_part(&primer(false, false));
                let card = card_material(Handle::default(), false, light);
                primers.push(
                    commands
                        .spawn((
                            Mesh3d(meshes.add(part.mesh)),
                            MeshMaterial3d(stores.materials.add(card)),
                            part.bounds,
                            NoAutoAabb,
                            NoFrustumCulling,
                            Transform::default(),
                        ))
                        .id(),
                );
                self.primers = Some((primers, PRIMER_FRAMES));
            }
            Some((primers, left)) => {
                *left = left.saturating_sub(1);
                if *left == 0 {
                    for entity in primers.drain(..) {
                        commands.entity(entity).despawn();
                    }
                }
            }
        }
    }

    /// When a list or a far copy came or went: the landmarks no tile names any more leave, those
    /// new stand once their far copy is made.
    #[allow(clippy::too_many_arguments)]
    fn set_up(
        &mut self,
        workers: &Workers,
        light: &Buffer,
        eye: Option<Vec3>,
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        images: &mut Assets<Image>,
        stores: &mut ObjectStores,
    ) {
        for made in workers.take_copies(COPIES_PER_FRAME) {
            // One no landmark waits for any more is dropped.
            if let Some(copy) = self.copies.get_mut(&made.id) {
                let part = |p: ModelPart| Part {
                    draw: p.draw,
                    when: p.when,
                    mesh: meshes.add(p.mesh),
                    bounds: p.bounds,
                };
                *copy = FarCopy::Ready {
                    parts: made.parts.into_iter().map(part).collect(),
                    effect: made.effect,
                    gate: made.gate,
                    card: made.card.map(|card| CardLook {
                        picture: images.add(card.picture),
                        shape: card.shape,
                    }),
                };
                self.changed = true;
            }
        }
        if !std::mem::take(&mut self.changed) {
            return;
        }
        let wanted = joined(self.lists.values().flatten());
        let stale = &mut self.stale;
        self.standing.retain(|key, standing| {
            let stays = wanted
                .get(key)
                .is_some_and(|l| l.shaded.unwrap_or(false) == standing.shaded);
            if !stays {
                standing.despawn(commands);
                if let Some(card) = standing.card.as_ref().filter(|card| card.shown) {
                    stale.insert(card.grove.clone());
                }
            }
            stays
        });

        let mut ask = Vec::new();
        let mut files = HashSet::new();
        let mut looks = HashSet::new();
        for (key, landmark) in &wanted {
            let id = ModelId {
                kind: landmark.kind,
                file: landmark.file.clone(),
            };
            let shaded = landmark.shaded.unwrap_or(false);
            match self.copies.get(&id) {
                None => {
                    self.copies.insert(id.clone(), FarCopy::Asked);
                    ask.push(id.clone());
                }
                Some(FarCopy::Asked) => {}
                Some(FarCopy::Ready {
                    parts,
                    effect,
                    gate,
                    card,
                }) => {
                    looks.extend(parts.iter().map(|part| Look {
                        kind: landmark.kind,
                        shaded,
                        draw: part.draw.clone(),
                    }));
                    if !self.standing.contains_key(key) {
                        let at = placed(landmark);
                        let (centre, radius) = ball(parts.iter().map(|p| &p.bounds), &at);
                        let card = card.as_ref().and_then(|look| {
                            let tall = look.shape.height() * landmark.scale;
                            let from = card_from(tall, card_heights())?;
                            let mut card = Carded {
                                grove: (id.clone(), shaded, cell(at.translation)),
                                from,
                                shown: false,
                            };
                            // One that is far when it comes never has a copy's parts.
                            card.shown = eye.is_some_and(|eye| card.stands(centre - eye));
                            Some(card)
                        });
                        let entities = match &card {
                            Some(card) if card.shown => {
                                self.stale.insert(card.grove.clone());
                                Vec::new()
                            }
                            _ => raise(
                                parts,
                                (landmark.kind, shaded, at),
                                &mut self.materials,
                                (light, commands, stores),
                                |when| when != When::Through,
                            ),
                        };
                        let effects = if effect.shows(landmark.scale) {
                            self.loading = true;
                            Effects::Loading(stores.server.load(m2_url(&landmark.file)))
                        } else {
                            Effects::None
                        };
                        self.standing.insert(
                            key.clone(),
                            Standing {
                                id: id.clone(),
                                at,
                                shaded,
                                entities,
                                card,
                                effects,
                                centre,
                                radius,
                                unseen: false,
                                gate: gate.clone(),
                                through: false,
                            },
                        );
                    }
                }
            }
            files.insert(id);
        }
        workers.copy(ask);
        // A far copy and a material no landmark uses give their meshes and textures back.
        self.copies.retain(|id, _| files.contains(id));
        self.materials.retain(|look, _| looks.contains(look));
        self.card_materials.retain(|(id, _), _| files.contains(id));
    }
}

/// Puts the parts of a far copy in the world for a landmark of `kind` on `shaded` ground `at`
/// its place, each shown as `shown` says of when it is drawn.
fn raise(
    parts: &[Part],
    (kind, shaded, at): (Kind, bool, Transform),
    materials: &mut HashMap<Look, Handle<FarObjectMaterial>>,
    (light, commands, stores): (&Buffer, &mut Commands, &mut ObjectStores),
    shown: impl Fn(When) -> bool,
) -> Vec<(Entity, When)> {
    parts
        .iter()
        .map(|part| {
            let look = Look {
                kind,
                shaded,
                draw: part.draw.clone(),
            };
            let material = materials
                .entry(look)
                .or_insert_with_key(|look| {
                    stores.materials.add(material(look, light, &stores.server))
                })
                .clone();
            let mut entity = commands.spawn((
                Mesh3d(part.mesh.clone()),
                MeshMaterial3d(material),
                part.bounds,
                NoAutoAabb,
                at,
            ));
            show(&mut entity, shown(part.when));
            (entity.id(), part.when)
        })
        .collect()
}

/// The cell of the map a tree at `at` (Bevy world) belongs to.
fn cell(at: Vec3) -> [i32; 2] {
    [at.x, at.z].map(|v| (v / GROVE).floor() as i32)
}

/// The cards of the trees that stand `at` their places as one mesh in the world's own space,
/// with its bounds: two crossed quads a tree, each with its half of the picture. `None` for no
/// tree.
fn grove_mesh(shape: &Card, at: &[Transform]) -> Option<(Mesh, Aabb, Vec3)> {
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(at.len() * 8);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(at.len() * 8);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(at.len() * 8);
    for tree in at {
        for view in 0..2 {
            let quad = shape
                .quad(view)
                .map(|(p, uv)| (tree.transform_point(wow_to_bevy(p)), uv));
            let across = (quad[1].0 - quad[0].0).normalize_or_zero();
            let up = (quad[3].0 - quad[0].0).normalize_or_zero();
            for (i, (p, uv)) in quad.into_iter().enumerate() {
                // A crown is round and its leaves face every way: its card is lit as one seen
                // from its side, each half from its own side and a little from above. Lit from
                // above as a roof is, a forest of cards stood twice as bright as its copies.
                let side = if i == 0 || i == 3 { -1.0 } else { 1.0 };
                positions.push(p.to_array());
                normals.push((across * side + up * 0.3).normalize_or(up).to_array());
                uvs.push(uv);
            }
        }
    }
    // Round its middle: the grove's entity stands there.
    let centre = Vec3::from(Aabb::enclosing(positions.iter().map(|&p| Vec3::from(p)))?.center);
    for p in &mut positions {
        *p = (Vec3::from(*p) - centre).to_array();
    }
    let bounds = Aabb::enclosing(positions.iter().map(|&p| Vec3::from(p)))?;
    let indices = (0..positions.len() as u32 / 4)
        .flat_map(|q| [0, 1, 2, 0, 2, 3].map(|i| q * 4 + i))
        .collect();
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    Some((mesh, bounds, centre))
}

/// A grove's material: the file's card picture in the light of the ground its trees stand on,
/// blended by its cover and seen from both sides.
fn card_material(picture: Handle<Image>, shaded: bool, light: &Buffer) -> FarObjectMaterial {
    ExtendedMaterial {
        base: StandardMaterial {
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            cull_mode: None,
            ..default()
        },
        extension: FarObjectExt {
            texture: picture,
            // A doodad's share of the sun, as its copy has it ([`drawn`]); 3 = a card.
            kind: Vec4::new(if shaded { 0.5 } else { 1.0 }, 0.0, 0.0, 3.0),
            cut: Vec4::ZERO,
            light_buf: light.clone(),
        },
    }
}

/// Shows or hides a part of a far copy. A hidden one is no exterior scene: the exterior cull writes
/// the visibility of all that is, every frame, and would show it again.
fn show(part: &mut EntityCommands, shown: bool) {
    if shown {
        part.insert((Visibility::Inherited, ExteriorScene));
    } else {
        part.insert(Visibility::Hidden).remove::<ExteriorScene>();
    }
}

/// What selects a far copy's pipeline, each choice once: how the part blends, whether it is
/// two-sided, and its mesh's layout, which is a flat part's second UV set and a building's vertex
/// colours. A cutout is drawn as a blended part is ([`drawn`]), and only opaque surfaces go into
/// a flat part.
fn pipelines() -> Vec<(Blend, bool, bool, bool)> {
    let mut out = Vec::new();
    for two_sided in [false, true] {
        for colours in [false, true] {
            for blend in [Blend::Opaque, Blend::Alpha, Blend::Add] {
                out.push((blend, two_sided, false, colours));
            }
            out.push((Blend::Opaque, two_sided, true, colours));
        }
    }
    out
}

/// A part of one triangle without area, in the layout of a flat or a textured part, with or
/// without vertex colours.
fn primer(flat: bool, colours: bool) -> landmark::Part {
    landmark::Part {
        draw: Draw {
            texture: (!flat).then(String::new),
            wrap: (true, true),
            blend: Blend::Opaque,
            two_sided: false,
            unlit: false,
            cut: [0; 3],
        },
        when: When::Always,
        positions: vec![[0.0; 3]; 3],
        normals: vec![[0.0, 0.0, 1.0]; 3],
        uvs: if flat { Vec::new() } else { vec![[0.0; 2]; 3] },
        colors: vec![if colours { [0.5; 4] } else { [1.0; 4] }; 3],
        flat: if flat { vec![[1.0; 3]; 3] } else { Vec::new() },
        indices: vec![0, 1, 2],
    }
}

/// The lists as one: a landmark several tiles name stands once. A model's shade is its ground
/// tile's word, which a neighbour that lists it too does not have.
fn joined<'a>(lists: impl IntoIterator<Item = &'a Landmark>) -> HashMap<Key, Landmark> {
    let mut out: HashMap<Key, Landmark> = HashMap::new();
    for landmark in lists {
        let have = out
            .entry(landmark.key())
            .or_insert_with(|| landmark.clone());
        have.shaded = have.shaded.or(landmark.shaded);
    }
    out
}

/// Where a landmark stands, as the detailed world places it (`terrain_stream`).
fn placed(landmark: &Landmark) -> Transform {
    Transform {
        translation: wow_to_bevy(landmark.position),
        rotation: placement_rotation(landmark.rotation),
        scale: Vec3::splat(landmark.scale),
    }
}

/// A ball around the boxes `bounds` of a far copy placed `at`.
fn ball<'a>(bounds: impl IntoIterator<Item = &'a Aabb>, at: &Transform) -> (Vec3, f32) {
    let (mut min, mut max) = (Vec3::MAX, Vec3::MIN);
    for aabb in bounds {
        min = min.min(aabb.min().into());
        max = max.max(aabb.max().into());
    }
    if min.cmpgt(max).any() {
        return (at.translation, 0.0);
    }
    let centre = at.transform_point((min + max) / 2.0);
    (centre, (max - min).length() / 2.0 * at.scale.max_element())
}

fn material(look: &Look, light: &Buffer, server: &AssetServer) -> FarObjectMaterial {
    let (base, kind, cut) = drawn(look);
    ExtendedMaterial {
        base,
        extension: FarObjectExt {
            texture: match &look.draw.texture {
                Some(texture) => server.load(texture_url(texture, look.draw.wrap)),
                // A flat part's colours are in its mesh: the white picture leaves them as they are.
                None => Handle::default(),
            },
            kind,
            cut,
            light_buf: light.clone(),
        },
    }
}

/// How a look is drawn: its pipeline state and `far_object.wesl`'s `kind` and `cut`.
fn drawn(look: &Look) -> (StandardMaterial, Vec4, Vec4) {
    let draw = &look.draw;
    let (alpha_mode, blend) = match draw.blend {
        Blend::Opaque => (AlphaMode::Opaque, 0.0),
        // A cutout blends: far out its texel holds a card's cover, which no test can show.
        Blend::Cutout | Blend::Alpha => (AlphaMode::Blend, 1.0),
        Blend::Add => (AlphaMode::Add, 2.0),
    };
    // A doodad's share of the sun (`wow_model.wesl`'s `intensity`): 1 on lit ground, 0.5 on
    // shadowed. A building takes the plain light sum.
    let sun = match look.kind {
        Kind::Building => 0.0,
        Kind::Model if look.shaded => 0.5,
        Kind::Model => 1.0,
    };
    let cutout = f32::from(u8::from(draw.blend == Blend::Cutout));
    let [r, g, b] = draw.cut.map(|v| f32::from(v) / 255.0);
    let base = StandardMaterial {
        unlit: true,
        alpha_mode,
        cull_mode: (!draw.two_sided).then_some(Face::Back),
        // A part that blends is drawn after the far water it stands before.
        depth_bias: if blend > 0.0 { FAR_OBJECT_BIAS } else { 0.0 },
        ..default()
    };
    let unlit = f32::from(u8::from(draw.unlit));
    (
        base,
        Vec4::new(sun, unlit, cutout, blend),
        Vec4::new(r, g, b, 0.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_formats::{EmitParams, EmitTiming, ParamsNow, ParticleEmitterDef};

    fn giant() -> ModelId {
        ModelId {
            kind: Kind::Model,
            file: "world\\giant.m2".into(),
        }
    }

    fn tree(position: [f32; 3], shaded: Option<bool>) -> Landmark {
        Landmark {
            kind: Kind::Model,
            file: "world\\giant.m2".into(),
            position,
            rotation: [0.0, 90.0, 0.0],
            scale: 2.0,
            shaded,
        }
    }

    /// A giant on a tile border is listed by both tiles, and Turtle's re-saved tiles list it a
    /// yard's fraction off: it stands once, in the shade its own ground tile reads.
    #[test]
    fn a_landmark_two_tiles_name_stands_once() {
        let neighbour = [
            tree([100.2, 50.0, 10.0], None),
            tree([900.0, 0.0, 0.0], None),
        ];
        let ground = [tree([100.0, 50.1, 9.9], Some(true))];
        for lists in [[&neighbour[..], &ground[..]], [&ground[..], &neighbour[..]]] {
            let all = joined(lists.into_iter().flatten());
            assert_eq!(all.len(), 2);
            let key = ("world\\giant.m2".to_string(), [100, 50, 10]);
            assert_eq!(all[&key].shaded, Some(true));
        }
    }

    /// The far copy stands where the detailed model does.
    #[test]
    fn a_landmark_is_placed_as_the_detailed_world_places_it() {
        let at = placed(&tree([10.0, 20.0, 30.0], None));
        assert_eq!(at.translation, Vec3::new(-20.0, 30.0, -10.0));
        assert_eq!(at.rotation, placement_rotation([0.0, 90.0, 0.0]));
        assert_eq!(at.scale, Vec3::splat(2.0));
    }

    /// The far copy of a model is lit and cut as `wow_model.wesl` does it at the wall, or a line
    /// shows across a giant that stands in it.
    #[test]
    fn a_far_copy_is_lit_as_its_detailed_model_is() {
        let far = benilla_assets::materials::FAR_OBJECT_WGSL;
        let near = benilla_assets::materials::WOW_MODEL_WGSL;
        // The doodads' lobe, at the intensity of the ground the model stands on.
        assert!(near.contains("let sun_dc = wow_light.grade.yzw * intensity;"));
        assert!(far.contains("let sun_dc = w.grade.yzw * intensity;"));
        for channel in ["r", "g", "b"] {
            let lobe = |light: &str, n: &str| {
                format!(
                    "dot({light}.sh_c10_{channel}.xyz, {n}) + dot({light}.sh_c13_{channel}, quad)"
                )
            };
            assert!(near.contains(&lobe("wow_light", "n_lit")), "{channel}");
            assert!(far.contains(&lobe("w", "n")), "{channel}");
        }
        assert!(near
            .contains("let e_exterior = select(sum_nl, sun_lobe, wow_light.light_sun.w > 0.5);"));
        assert!(far.contains("if (intensity <= 0.0 || w.light_sun.w <= 0.5) {"));
        // At the wall a cutout is tested at the detailed models' reference.
        let key = format!("{:.7}", benilla_assets::materials::VANILLA_ALPHA_KEY_REF);
        assert!(far.contains(&format!("const ALPHA_KEY_NEAR: f32 = {key};")));
        assert!(far.contains("let keyed = step(ALPHA_KEY_NEAR, texel.a);"));
        // One plane cuts both: the detailed model ends where its far copy begins.
        assert!(near.contains("clip_z > wow_light.fog_params.w"));
        assert!(far.contains("eye_z <= wall - overlap"));
        let tile = benilla_assets::materials::FAR_TILE_WGSL;
        for line in [
            "const FAR_OVERLAP: f32 = 33.0;",
            "depth, air::at_the_wall(w.mist, eye, depth, eye_z, near, wall, FAR_DEPTH_PUSH));",
            "air::far_visibility(w.fog_params, eye_z, along)",
        ] {
            assert!(far.contains(line) && tile.contains(line), "{line}");
        }
    }

    /// Leaves and glow are drawn after the far water they stand before; a model on shadowed
    /// ground takes half the sun and a building the plain light sum.
    #[test]
    fn a_look_is_drawn_by_its_blend_and_its_ground() {
        let look = |kind, shaded, blend| Look {
            kind,
            shaded,
            draw: Draw {
                texture: Some("tree\\leaf.blp".into()),
                wrap: (true, true),
                blend,
                two_sided: blend == Blend::Cutout,
                unlit: blend == Blend::Add,
                cut: [51, 0, 255],
            },
        };
        let (leaves, kind, cut) = drawn(&look(Kind::Model, true, Blend::Cutout));
        assert!(matches!(leaves.alpha_mode, AlphaMode::Blend));
        assert_eq!(leaves.cull_mode, None);
        assert_eq!(leaves.depth_bias, FAR_OBJECT_BIAS);
        assert_eq!(kind, Vec4::new(0.5, 0.0, 1.0, 1.0));
        assert_eq!(cut, Vec4::new(0.2, 0.0, 1.0, 0.0));

        let (bark, kind, _) = drawn(&look(Kind::Model, false, Blend::Opaque));
        assert!(matches!(bark.alpha_mode, AlphaMode::Opaque));
        assert_eq!(bark.cull_mode, Some(Face::Back));
        assert_eq!(bark.depth_bias, 0.0);
        assert_eq!(kind, Vec4::new(1.0, 0.0, 0.0, 0.0));

        let (glow, kind, _) = drawn(&look(Kind::Building, false, Blend::Add));
        assert!(matches!(glow.alpha_mode, AlphaMode::Add));
        assert_eq!(glow.depth_bias, FAR_OBJECT_BIAS);
        assert_eq!(kind, Vec4::new(0.0, 1.0, 0.0, 2.0));

        let (veil, kind, _) = drawn(&look(Kind::Building, false, Blend::Alpha));
        assert!(matches!(veil.alpha_mode, AlphaMode::Blend));
        assert_eq!(kind, Vec4::new(0.0, 0.0, 0.0, 1.0));
        assert!(leaves.unlit && bark.unlit && glow.unlit && veil.unlit);
    }

    /// A far copy's pipeline goes by its blend, its sides and its mesh's layout. Each has a primer,
    /// whose mesh is laid out as a copy's part of that kind.
    #[test]
    fn every_pipeline_of_a_far_copy_has_a_primer() {
        let all = pipelines();
        assert_eq!(all.len(), 16);
        for (i, a) in all.iter().enumerate() {
            assert!(!all[..i].contains(a), "{a:?} twice");
        }
        // A cutout takes a blended part's pipeline, so it needs no primer of its own.
        let state = |blend| {
            let (base, _, _) = drawn(&Look {
                kind: Kind::Model,
                shaded: false,
                draw: Draw {
                    texture: None,
                    wrap: (true, true),
                    blend,
                    two_sided: false,
                    unlit: false,
                    cut: [0; 3],
                },
            });
            (base.alpha_mode, base.depth_bias, base.cull_mode)
        };
        assert_eq!(state(Blend::Cutout), state(Blend::Alpha));
        for (flat, colours) in [(false, false), (false, true), (true, false), (true, true)] {
            let mesh = model_part(&primer(flat, colours)).mesh;
            assert_eq!(mesh.attribute(Mesh::ATTRIBUTE_UV_1).is_some(), flat);
            assert_eq!(mesh.attribute(Mesh::ATTRIBUTE_COLOR).is_some(), colours);
            assert_eq!(mesh.count_vertices(), 3);
        }
    }

    /// A fire whose particles grow to `size` yards across half, on `bone`; `scaled` where the file
    /// lets a placement's scale at them.
    fn fire(size: f32, scaled: bool, bone: u16) -> ParticleEmitterDef {
        let mut def = crate::testing::plain_particle_def();
        def.flags = if scaled { 0x20 } else { 0 };
        def.bone = bone;
        def.texture = Some("fire.blp".into());
        def.over_life.scale = [0.5, size, 0.1];
        def
    }

    /// Lightning eleven yards across half burns past the wall and a lamp's flame does not. A
    /// placement's scale counts where the file lets it, and what draws no particle of its own has
    /// no size.
    #[test]
    fn an_effect_burns_past_the_wall_by_its_size() {
        let shows = |defs: &[ParticleEmitterDef], scale| EffectSize::largest(defs).shows(scale);
        assert!(shows(&[fire(0.4, false, 0), fire(11.1, false, 0)], 0.5));
        assert!(!shows(&[fire(3.0, false, 0)], 20.0));
        assert!(!shows(&[fire(3.0, true, 0)], 1.0));
        assert!(shows(&[fire(0.4, false, 0), fire(3.0, true, 0)], 20.0));
        assert!(!shows(&[], 1000.0));
        let nothing: [fn(&mut ParticleEmitterDef); 4] = [
            |def| def.texture = None,
            |def| def.geometry_model = Some("rock.m2".into()),
            |def| def.timing = EmitTiming::constant(0.0),
            |def| {
                def.params = EmitParams::constant(ParamsNow {
                    lifespan: 0.0,
                    ..crate::testing::particle_params_now()
                });
            },
        ];
        for change in nothing {
            let mut def = fire(50.0, true, 0);
            assert_eq!(EffectSize::of(&def).at(2.0), 100.0);
            change(&mut def);
            assert!(!shows(&[def], 20.0));
        }
    }

    /// A burning mountain eighty yards about: a large fire on a bone that pulses, and a lamp.
    fn volcano() -> M2Model {
        let emitter = |def: ParticleEmitterDef| benilla_assets::ModelEmitter {
            def,
            texture: Some(Handle::default()),
            bone_pivot: [0.0; 3],
            billboard: None,
            recursion: None,
            geometry: None,
            owner_reach: 0.0,
            water_bound: (Vec3::ZERO, 0.0),
            idle_seq: 0,
        };
        let joint = benilla_assets::ModelJoint {
            parent: -1,
            local_translation: Vec3::ZERO,
            billboard: None,
            parent_arm: None,
        };
        let pulse = benilla_assets::GlobalSeqChannel {
            period: 2.0,
            keys: vec![(0.0, Vec3::ONE), (1.0, Vec3::splat(1.5))],
        };
        M2Model {
            submeshes: Vec::new(),
            bounds: Some(benilla_formats::M2Bounds {
                sphere_radius: 80.0,
                bbox_min: [-40.0, -40.0, 0.0],
                bbox_max: [40.0, 40.0, 100.0],
                vert_max_from_origin: 80.0,
                ring_footprint: 0.0,
                collision_z: 0.0,
                posture_pivot_drops: [0.0; 9],
                mounted_pivot_drop: 0.0,
                seat_z: None,
                fly_seat_drop: 0.0,
                pivot_z: None,
                stand_box_z: 100.0,
                stand_box: [[-40.0, -40.0, 0.0], [40.0, 40.0, 100.0]],
                swim_pivot_drop: 0.0,
                collision_min: [0.0; 3],
                collision_max: [0.0; 3],
            }),
            collision: None,
            emitters: vec![emitter(fire(0.3, false, 2)), emitter(fire(9.0, false, 1))],
            ribbons: Vec::new(),
            lights: Vec::new(),
            skeleton: benilla_assets::ModelSkeleton {
                joints: vec![joint; 3],
                spine_bone: None,
                head_bone: None,
            },
            inverse_bindposes: Handle::default(),
            animations: Some(benilla_assets::ModelAnimations {
                graph: Handle::default(),
                clips: Vec::new(),
                playable_animation_lookup: Vec::new(),
                animation_lookup: Vec::new(),
                hand_close: [None, None],
                global_bones: vec![benilla_assets::GlobalBone {
                    bone: 1,
                    translation: None,
                    rotation: None,
                    scale: Some(pulse),
                }],
                first_seq: None,
                pose: Default::default(),
            }),
            first_seq_span: None,
            sequences: Vec::new(),
            attachments: Vec::new(),
            markers: Vec::new(),
            portrait_camera: None,
            cameras: Vec::new(),
            string_anchors: None,
            cch_marker: None,
            global_flags: 0,
        }
    }

    /// A landmark burns from the frame its file is here: the fires that show from afar, on the
    /// bones they ride, all behind the gate past the wall and without a sound. They go with it.
    #[test]
    fn a_landmark_burns_once_its_file_is_here() {
        use crate::doodad_anim::DoodadAnimHost;
        use crate::particles::{EmitterFade, ParticleEmitter};
        use bevy::ecs::system::RunSystemOnce;

        #[derive(Resource)]
        struct Hill(Standing);
        fn kindle(mut hill: ResMut<Hill>, mut commands: Commands, stores: ObjectStores) -> bool {
            hill.0.kindle(&mut commands, &stores, 3.0)
        }
        fn despawn(hill: Res<Hill>, mut commands: Commands) {
            hill.0.despawn(&mut commands);
        }

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<M2Model>()
            .init_asset::<FarObjectMaterial>();
        let world = app.world_mut();
        let file = world.resource::<Assets<M2Model>>().reserve_handle();
        world.insert_resource(Hill(Standing {
            at: Transform {
                translation: Vec3::new(100.0, 50.0, 0.0),
                scale: Vec3::splat(2.0),
                ..default()
            },
            id: giant(),
            shaded: false,
            entities: Vec::new(),
            card: None,
            effects: Effects::Loading(file.clone()),
            centre: Vec3::ZERO,
            radius: 0.0,
            unseen: false,
            gate: None,
            through: false,
        }));

        assert!(world.run_system_once(kindle).unwrap(), "it waits");
        world
            .resource_mut::<Assets<M2Model>>()
            .insert(&file, volcano())
            .expect("the reserved handle is live");
        assert!(!world.run_system_once(kindle).unwrap(), "it burns");
        assert!(!world.run_system_once(kindle).unwrap(), "and is lit once");

        let mut hosts = world.query::<&mut DoodadAnimHost>();
        let mut host = hosts.single_mut(world).expect("one host");
        assert!(host.meshes.is_empty() && host.fade.past_wall);
        host.active = true;
        assert!(!host.audible());
        host.fade.past_wall = false;
        assert!(host.audible());

        let mut fires = world.query::<(&ParticleEmitter, &EmitterFade)>();
        let (large, fade) = fires.single(world).expect("the lamp stays out");
        assert_eq!(large.bone(), 1);
        assert!(fade.past_wall);
        assert_eq!(fade.radius, 160.0);
        assert_eq!(fade.center, Vec3::new(100.0, 150.0, 0.0));
        let mut anchors = world.query::<&crate::rig_anim::RigAnchor>();
        let ridden: Vec<u16> = anchors.iter(world).map(|a| a.bone).collect();
        assert_eq!(ridden, [1]);

        world.run_system_once(despawn).unwrap();
        let mut left = world.query::<&Transform>();
        assert_eq!(left.iter(world).count(), 0);
    }

    /// A far copy whose every point is nearer than the wall is the detailed model's to draw; one
    /// that reaches the wall, in whatever direction, is not hidden.
    #[test]
    fn a_far_copy_whole_before_the_wall_is_hidden() {
        let boxes = [
            Aabb::from_min_max(Vec3::new(-10.0, 0.0, -10.0), Vec3::new(10.0, 40.0, 10.0)),
            Aabb::from_min_max(Vec3::new(-30.0, 40.0, -30.0), Vec3::new(30.0, 100.0, 30.0)),
        ];
        let at = Transform {
            translation: Vec3::new(1000.0, 5.0, 0.0),
            scale: Vec3::splat(2.0),
            ..default()
        };
        let (centre, radius) = ball(&boxes, &at);
        assert_eq!(centre, Vec3::new(1000.0, 105.0, 0.0));
        assert!((radius - Vec3::new(60.0, 100.0, 60.0).length()).abs() < 1e-3);
        let tree = Standing {
            id: giant(),
            at,
            shaded: false,
            entities: Vec::new(),
            card: None,
            effects: Effects::None,
            centre,
            radius,
            unseen: false,
            gate: None,
            through: false,
        };
        let eye = Vec3::new(600.0, 105.0, 0.0);
        // 400 yd to its centre and 131 yd of tree: whole before a wall 777 yd out,
        assert!(tree.within(eye, 777.0));
        // within the overlap of one 560 yd out, where both copies draw,
        assert!(!tree.within(eye, 560.0));
        // and through one 500 yd out.
        assert!(!tree.within(eye, 500.0));
        // Its nearest point is 269 yd off: gone with a view that ends before it, and no sooner.
        assert!(tree.beyond(eye, 260.0));
        assert!(!tree.beyond(eye, 280.0));
        // A copy without parts is a point.
        assert_eq!(ball(std::iter::empty(), &at), (at.translation, 0.0));
    }

    /// A hidden part leaves the exterior cull, which shows whatever it owns that a window admits;
    /// one shown again is the cull's once more.
    #[test]
    fn a_hidden_part_is_not_the_exterior_culls_to_show() {
        let mut world = World::new();
        let part = world.spawn(ExteriorScene).id();
        for shown in [false, true, false] {
            show(&mut world.commands().entity(part), shown);
            world.flush();
            let now = world.entity(part);
            assert_eq!(now.contains::<ExteriorScene>(), shown);
            let hidden = now.get::<Visibility>() == Some(&Visibility::Hidden);
            assert_eq!(hidden, !shown);
        }
    }

    /// A tree is its card from a few of its heights off and never before the longest wall; the
    /// tallest keeps its copy, and with the cards off every tree does.
    #[test]
    fn a_tree_is_its_card_from_a_few_heights_off() {
        let on = Some(CARD_HEIGHTS);
        assert_eq!(card_from(200.0, on), Some(CARD_LEAST));
        assert_eq!(card_from(460.0, on), Some(CARD_HEIGHTS * 460.0));
        assert_eq!(card_from(1255.0, on), None);
        assert_eq!(card_from(0.0, on), None);
        assert_eq!(card_from(460.0, None), None);
        // A card that comes back as its copy does so past the longest wall, where a copy is.
        let back = card_from(100.0, on).map(|from| from * CARD_BACK);
        assert!(back.is_some_and(|back| back > 1277.0 + WALL_OVERLAP));
        // Far off and seen from the side it is its card; looked up at from below it is not.
        let carded = |shown| Carded {
            grove: (giant(), false, [0, 0]),
            from: 2000.0,
            shown,
        };
        assert!(carded(false).stands(Vec3::new(3000.0, 100.0, 0.0)));
        assert!(!carded(false).stands(Vec3::new(1900.0, 0.0, 0.0)));
        assert!(!carded(false).stands(Vec3::new(3000.0, 900.0, 0.0)));
        assert!(!carded(false).stands(Vec3::new(0.0, -900.0, 3000.0)));
        // A card stays one a little nearer and a little steeper than it became one.
        assert!(carded(true).stands(Vec3::new(1900.0, 0.0, 0.0)));
        assert!(carded(true).stands(Vec3::new(3000.0, 640.0, 0.0)));
        assert!(!carded(false).stands(Vec3::new(3000.0, 640.0, 0.0)));
    }

    /// A grove's mesh holds two crossed quads a tree where the tree stands, upright, each with
    /// its half of the picture and lit as a round crown is.
    #[test]
    fn a_grove_is_two_crossed_quads_a_tree() {
        let shape = Card {
            levels: Vec::new(),
            axis: [0.0, 0.0],
            half: 20.0,
            foot: 0.0,
            top: 100.0,
        };
        assert!(grove_mesh(&shape, &[]).is_none());
        let at = [
            Transform::from_xyz(1000.0, 50.0, -200.0).with_scale(Vec3::splat(2.0)),
            Transform::from_xyz(1400.0, 60.0, -300.0),
        ];
        let (mesh, bounds, centre) = grove_mesh(&shape, &at).expect("two trees");
        // The mesh holds its trees round its middle.
        assert!((Vec3::from(bounds.center)).length() < 1e-2);
        let positions: Vec<[f32; 3]> = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|a| a.as_float3())
            .expect("positions")
            .iter()
            .map(|&p| (Vec3::from(p) + centre).to_array())
            .collect();
        assert_eq!(positions.len(), 16);
        assert_eq!(mesh.indices().map(|i| i.len()), Some(24));
        // The first tree, twice the size: 80 yd wide and 200 tall, its foot on its place.
        let first: Vec<Vec3> = positions[..8].iter().map(|&p| Vec3::from(p)).collect();
        let (low, high) = first.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| {
            (lo.min(*p), hi.max(*p))
        });
        assert!(
            (low - Vec3::new(960.0, 50.0, -240.0)).length() < 1e-2,
            "{low}"
        );
        assert!(
            (high - Vec3::new(1040.0, 250.0, -160.0)).length() < 1e-2,
            "{high}"
        );
        // The two quads cross: one runs along one ground axis, the other along the other.
        let run = |quad: &[Vec3]| (quad[1] - quad[0]).normalize();
        assert!(run(&first[..4]).dot(run(&first[4..])).abs() < 1e-4);
        // The bounds hold both trees.
        let (least, most) = (
            Vec3::from(bounds.min()) + centre,
            Vec3::from(bounds.max()) + centre,
        );
        assert!(
            (least - Vec3::new(960.0, 50.0, -320.0)).length() < 1e-2,
            "{least}"
        );
        assert!(
            (most - Vec3::new(1420.0, 250.0, -160.0)).length() < 1e-2,
            "{most}"
        );
        let uvs = match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
            Some(bevy::mesh::VertexAttributeValues::Float32x2(uvs)) => uvs.clone(),
            other => panic!("{other:?}"),
        };
        assert!(uvs[0][0] < 0.01 && uvs[1][0] > 0.49 && uvs[1][0] < 0.5);
        assert!(uvs[4][0] > 0.5 && uvs[5][0] > 0.99);
        assert_eq!((uvs[0][1], uvs[3][1]), (1.0, 0.0));
        let normals = mesh
            .attribute(Mesh::ATTRIBUTE_NORMAL)
            .and_then(|a| a.as_float3())
            .expect("normals");
        // Its sides look outwards and a little up, the top as the foot.
        let (foot, top) = (Vec3::from(normals[0]), Vec3::from(normals[3]));
        assert!(foot.dot(run(&first[..4])) < 0.0 && foot.y > 0.0);
        assert!((top.y - foot.y).abs() < 1e-4 && foot.y < 0.5);
        assert!(Vec3::from(normals[1]).dot(run(&first[..4])) > 0.0);
    }

    /// Trees a tile apart are two groves, and the shader blends a card by its cover.
    #[test]
    fn a_grove_is_a_tile_s_trees_and_a_card_is_blended() {
        assert_eq!(cell(Vec3::new(10.0, 0.0, 10.0)), [0, 0]);
        assert_eq!(cell(Vec3::new(-10.0, 900.0, GROVE + 1.0)), [-1, 1]);
        let far = benilla_assets::materials::FAR_OBJECT_WGSL;
        assert!(far.contains("let card = o.kind.w > 2.5;"));
        assert!(far.contains("} else if (o.kind.w > 0.5) {\n        alpha = cover;"));
    }
}
