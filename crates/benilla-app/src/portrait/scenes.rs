//! ClassicAPI's `ModelScene` frames: each shown scene draws its actors in a booth of its own,
//! through the scene's camera, light and fog, as the layer's `model_scene.lua` publishes them
//! ([`benilla_ui::script::pfui_host::model_scene::SceneView`]).
//!
//! An actor stands on a root of its own under the booth's: `T(position·scale) · R(yaw, pitch,
//! roll) · S(scale) · T(−origin)` in the scene's space (`Actor::Place`), its file, creature display
//! or unit copy built onto it, its sequence seeked to the layer's play head each frame.
//!
//! Follows ClassicAPI's `model/Scene.cpp` and `model/SceneActor.cpp`.

use std::collections::HashMap;

use bevy::camera::visibility::RenderLayers;
use bevy::camera::{CameraProjection, Projection, RenderTarget, SubCameraView};
use bevy::ecs::system::SystemParam;
use bevy::math::Vec3A;
use bevy::prelude::*;

use benilla_assets::coords::wow_to_bevy;
use benilla_assets::{m2_url_on, M2Model, MPQ_LOOSE_SOURCE};
use benilla_ui::script::pfui_host::model_scene::{ActorOutfit, ActorSource, ActorView, SceneView};
use benilla_ui::widget::{FrameHandle, ModelFog};
use benilla_world::model_forms::ModelForms;
use benilla_world::model_render::M2BatchMaterials;

use super::super::booth::{
    spawn_booth_model, spawn_booth_own_emitters, BoothInstance, BoothMotion, BoothPart, BoothTwins,
};
use super::super::{new_target_image_sized, wake_booth, Booth, BoothCam, BoothPanes, Booths};
use super::{
    build_into, sync_stand_in, target_size, CopyKit, PaneWorld, Source, StandIn, PANE_CAMERA_ORDER,
    PANE_LAYER_BASE,
};
use crate::ui_models::{PaneLights, PaneScene};
use crate::ui_pass::{UiQuad, UiQuads};

/// The first scene booth layer, past the character panes' block.
const SCENE_LAYER_BASE: usize = PANE_LAYER_BASE + 256;

/// One scene's composite, published by the extract's `ModelScene` arm.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SceneRequest {
    /// The frame's rect in the quad pass's space, y-down logical px.
    pub(crate) rect: Rect,
    pub(crate) z_key: u128,
    pub(crate) clip: Option<Rect>,
    /// The rect in whole device pixels: the target's size.
    pub(crate) size_px: UVec2,
    /// Logical px per unit of the frame's own (its effective scale), for the insets.
    pub(crate) ui_px: f32,
}

/// The extract-to-booth bridge for the scenes, keyed by the VM that published them.
#[derive(Resource, Default)]
pub(crate) struct SceneRequests {
    map: HashMap<FrameHandle, SceneRequest>,
    session: u64,
}

impl SceneRequests {
    /// Forget every request, and key what follows to VM `session`.
    pub(crate) fn reset(&mut self, session: u64) {
        self.map.clear();
        self.session = session;
    }

    pub(crate) fn insert(&mut self, h: FrameHandle, req: SceneRequest) {
        self.map.insert(h, req);
    }

    fn get(&self, session: u64, h: FrameHandle) -> Option<&SceneRequest> {
        (self.session == session)
            .then(|| self.map.get(&h))
            .flatten()
    }
}

/// Every live scene booth, by frame handle, for one VM.
#[derive(Resource, Default)]
pub(crate) struct SceneBooths {
    session: u64,
    scenes: HashMap<FrameHandle, SceneBooth>,
    free_layers: Vec<usize>,
    next_layer: usize,
    /// The scenes composited this frame.
    drawn: Vec<FrameHandle>,
}

/// The outfits the scenes' dressed actors wear, assembled as the dressing room's look
/// (`entities::attach::build_scene_outfits`), one bake per distinct outfit.
#[derive(Resource, Default)]
pub(crate) struct SceneOutfits {
    /// Every outfit a shown actor wears this frame.
    pub(crate) wanted: Vec<ActorOutfit>,
    pub(crate) bakes: Vec<(ActorOutfit, super::super::DressUpBake)>,
}

impl SceneOutfits {
    fn bake(&self, outfit: &ActorOutfit) -> Option<&super::super::DressUpBake> {
        self.bakes.iter().find(|(o, _)| o == outfit).map(|(_, b)| b)
    }
}

/// One scene's booth: its camera, target and actors.
struct SceneBooth {
    key: String,
    layer: usize,
    camera: Entity,
    /// The booth root, the scene's space.
    root: Entity,
    size: UVec2,
    /// The light scene the actors' twins bind; a new one rebuilds them.
    scene: Option<PaneScene>,
    actors: HashMap<u32, Stage>,
}

/// One actor's roots and what stands on them.
struct Stage {
    /// Placed by the actor's view; `model` hangs under it at `−origin`.
    place: Entity,
    model: Entity,
    /// What was built, and at which alpha byte; `None` while it waits on a load.
    built: Option<(ActorSource, u8)>,
    /// A file actor's model, held while it stands.
    file: Option<Handle<M2Model>>,
    /// A display actor's stand-in.
    stand_in: Option<StandIn>,
    /// The sequence the player holds.
    armed: Option<u16>,
    /// The built model's attachment points (bone and offset), read by a child's seat and
    /// `GetAttachmentPosition`.
    points: Vec<benilla_assets::ModelAttachment>,
    /// The actor and attachment the view hangs this one on, this frame.
    wants_seat: Option<(u32, u32)>,
    /// Where it hangs: the seat node under the parent's attachment, which `place` is a child of.
    seat: Option<StageSeat>,
}

/// A seated actor's seat (`M2::Attach`): a node at the attachment's offset under the parent rig's
/// anchor for the attachment's bone, or under the parent's model root for an id it lacks.
struct StageSeat {
    on: (u32, u32),
    node: Entity,
}

impl SceneBooths {
    /// An actor's attachment point as the scene last drew it, in scene units (the booth root's
    /// space, WoW axes): the posed bone of the last composed frame. `None` while the actor or a
    /// parent it hangs on is not built, or for an id its model lacks.
    pub(crate) fn actor_point(
        &self,
        scene: FrameHandle,
        actor: u32,
        attachment: u32,
        poses: &Query<(&benilla_world::rig_anim::RigPose, &GlobalTransform)>,
        globals: &Query<&GlobalTransform>,
    ) -> Option<[f32; 3]> {
        let booth = self.scenes.get(&scene)?;
        let stage = booth.actors.get(&actor)?;
        // The model and every parent it hangs on drawn.
        let mut link = stage;
        for _ in 0..booth.actors.len() {
            link.built.as_ref()?;
            match link.wants_seat {
                None => break,
                Some((parent, _)) => {
                    link.seat.as_ref()?;
                    link = booth.actors.get(&parent)?;
                }
            }
        }
        let id = u16::try_from(attachment).ok()?;
        let point = stage.points.iter().find(|p| p.id == id)?;
        let (pose, model) = poses.get(stage.model).ok()?;
        let at = pose.posed_point(model, point.bone, point.offset)?;
        let root = globals.get(booth.root).ok()?;
        Some(benilla_assets::coords::bevy_to_wow(
            root.affine().inverse().transform_point3(at),
        ))
    }

    /// Whether the scene has built the actor's model (`IsGeoReady`).
    pub(crate) fn actor_ready(&self, scene: FrameHandle, actor: u32) -> bool {
        self.scenes
            .get(&scene)
            .and_then(|b| b.actors.get(&actor))
            .is_some_and(|s| s.built.is_some())
    }
}

/// The 1.12 projection a scene draws through (`0x5c3cc0`) inside the frame (`FitProjection`):
/// `fov` is diagonal over the view's own aspect, the depth finite and reversed, and the view rect
/// (the frame less its insets, moved by the translation) mapped into the target with `clip`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SceneProjection {
    fov: f32,
    near: f32,
    far: f32,
    /// The view rect's width over its height.
    aspect: f32,
    /// The fit: `[sx, sy, tx, ty]` in normalized device units.
    fit: [f32; 4],
}

impl SceneProjection {
    fn fovy(&self) -> f32 {
        self.fov / (self.aspect * self.aspect + 1.0).sqrt()
    }

    /// The fit matrix: the view's unit square into its rect inside the frame.
    fn fit_matrix(&self) -> Mat4 {
        let [sx, sy, tx, ty] = self.fit;
        Mat4::from_cols(
            Vec4::new(sx, 0.0, 0.0, 0.0),
            Vec4::new(0.0, sy, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 1.0, 0.0),
            Vec4::new(tx, ty, 0.0, 1.0),
        )
    }
}

impl CameraProjection for SceneProjection {
    fn get_clip_from_view(&self) -> Mat4 {
        // Reverse-z: near maps to depth 1, far to 0.
        self.fit_matrix() * Mat4::perspective_rh(self.fovy(), self.aspect, self.far, self.near)
    }

    fn get_clip_from_view_for_sub(&self, _sub_view: &SubCameraView) -> Mat4 {
        self.get_clip_from_view()
    }

    fn update(&mut self, _width: f32, _height: f32) {} // the frame's rect sets it, not the target

    fn far(&self) -> f32 {
        self.far
    }

    fn get_frustum_corners(&self, z_near: f32, z_far: f32) -> [Vec3A; 8] {
        // The frame's edges (NDC ±1) back through the fit and the perspective.
        let t = (self.fovy() * 0.5).tan();
        let [sx, sy, tx, ty] = self.fit;
        let x = |ndc: f32| (ndc - tx) / sx * t * self.aspect;
        let y = |ndc: f32| (ndc - ty) / sy * t;
        let at = |z: f32, nx: f32, ny: f32| Vec3A::new(z.abs() * x(nx), z.abs() * y(ny), z);
        [
            at(z_near, 1.0, -1.0),
            at(z_near, 1.0, 1.0),
            at(z_near, -1.0, 1.0),
            at(z_near, -1.0, -1.0),
            at(z_far, 1.0, -1.0),
            at(z_far, 1.0, 1.0),
            at(z_far, -1.0, 1.0),
            at(z_far, -1.0, -1.0),
        ]
    }
}

/// The scene's projection inside a frame of `frame` logical px; `None` when nothing draws (an
/// empty view, `near >= far`).
pub(crate) fn scene_projection(
    view: &SceneView,
    frame: Vec2,
    ui_px: f32,
) -> Option<SceneProjection> {
    if view.near.partial_cmp(&view.far) != Some(std::cmp::Ordering::Less)
        || frame.x <= 0.0
        || frame.y <= 0.0
    {
        return None;
    }
    let [il, ir, it, ib] = [
        view.insets[0] * ui_px / frame.x,
        view.insets[1] * ui_px / frame.x,
        view.insets[2] * ui_px / frame.y,
        view.insets[3] * ui_px / frame.y,
    ];
    let (mx, my) = (
        view.translation[0] * ui_px / frame.x,
        view.translation[1] * ui_px / frame.y,
    );
    let (sx, sy) = (1.0 - il - ir, 1.0 - it - ib);
    if sx <= 0.0 || sy <= 0.0 {
        return None;
    }
    Some(SceneProjection {
        fov: view.fov,
        near: view.near,
        far: view.far,
        aspect: (frame.x * sx) / (frame.y * sy),
        fit: [sx, sy, il - ir + 2.0 * mx, ib - it + 2.0 * my],
    })
}

/// The scene's camera in the booth: at the eye, looking down `forward` with `up`.
pub(crate) fn scene_camera(view: &SceneView) -> Transform {
    let dir = |v: [f32; 3]| wow_to_bevy(v);
    Transform::from_translation(dir(view.eye)).looking_to(dir(view.forward), dir(view.up))
}

/// An actor's placement (`Actor::Place`): translate, yaw about `+z`, pitch about `+y`, roll about
/// `+x`, scale; conjugated into Bevy's axes (`z` → `+Y`, `y` → `−X`, `x` → `−Z`).
pub(crate) fn actor_place(actor: &ActorView) -> Transform {
    Transform {
        translation: wow_to_bevy(actor.position),
        rotation: Quat::from_axis_angle(Vec3::Y, actor.yaw)
            * Quat::from_axis_angle(Vec3::NEG_X, actor.pitch)
            * Quat::from_axis_angle(Vec3::NEG_Z, actor.roll),
        scale: Vec3::splat(actor.scale),
    }
}

/// The model's offset under its place: the origin point brought to the place's centre.
fn actor_origin(actor: &ActorView) -> Transform {
    let [x, y, z] = actor.origin;
    Transform::from_translation(wow_to_bevy([-x, -y, -z]))
}

/// The alpha as the byte a rebuild keys on.
fn alpha_byte(alpha: f32) -> u8 {
    (alpha.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// The file assets an actor's build reads.
#[derive(SystemParam)]
pub(crate) struct SceneFiles<'w> {
    asset_server: Res<'w, AssetServer>,
    m2s: Res<'w, Assets<M2Model>>,
    forms: ResMut<'w, ModelForms>,
    meshes: ResMut<'w, Assets<Mesh>>,
    images: ResMut<'w, Assets<Image>>,
}

/// The render resources an actor's build spends. The batch materials hold the material store.
#[derive(SystemParam)]
pub(crate) struct SceneRender<'w> {
    mats: M2BatchMaterials<'w>,
    palettes: ResMut<'w, benilla_world::rig_palette::RigPalettes>,
    lights: PaneLights<'w>,
    anim_data: Option<Res<'w, crate::creature_anim::AnimData>>,
    displays: ResMut<'w, super::PaneDisplays>,
}

/// An actor's `SetHighlight`: bit 31 of every drawn part's `MeshTag`, which makes the model shader
/// add the light's ambient, the scene's here (the DLL's `FUN_M2MODEL_SET_EMISSIVE` with the scene
/// light's ambient). A part spawned without a tag reads the untagged sentinel, so it takes one.
#[derive(SystemParam)]
pub(crate) struct SceneHighlight<'w, 's> {
    children: Query<'w, 's, &'static Children>,
    tags: Query<'w, 's, &'static mut bevy::mesh::MeshTag>,
    parts: Query<'w, 's, (), With<Mesh3d>>,
}

impl SceneHighlight<'_, '_> {
    fn apply(&mut self, commands: &mut Commands, root: Entity, on: bool) {
        use benilla_world::mesh_tag::HIGHLIGHT_BIT;
        for e in std::iter::once(root).chain(self.children.iter_descendants(root)) {
            if let Ok(mut tag) = self.tags.get_mut(e) {
                let bits = if on {
                    tag.0 | HIGHLIGHT_BIT
                } else {
                    tag.0 & !HIGHLIGHT_BIT
                };
                if tag.0 != bits {
                    tag.0 = bits;
                }
            } else if on && self.parts.contains(e) {
                commands
                    .entity(e)
                    .try_insert(bevy::mesh::MeshTag(HIGHLIGHT_BIT));
            }
        }
    }
}

/// The per-frame pass over the VM's scenes: a booth per shown scene, its camera aimed, each
/// actor built, placed and posed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_scenes(
    mut commands: Commands,
    feed: Res<crate::pfui::model_scene::SceneFeed>,
    requests: Res<SceneRequests>,
    mut state: ResMut<SceneBooths>,
    mut booths: ResMut<Booths>,
    mut marks: ResMut<BoothPanes>,
    world: PaneWorld,
    mut files: SceneFiles,
    mut render: SceneRender,
    mut cams: Query<&mut RenderTarget, With<BoothCam>>,
    mut rigs: Query<(&mut AnimationPlayer, &benilla_assets::ModelAnimations)>,
    mut highlight: SceneHighlight,
    mut outfits: ResMut<SceneOutfits>,
    mut poses: Query<&mut benilla_world::rig_anim::RigPose>,
) {
    let state = &mut *state;
    state.drawn.clear();
    let new_vm = state.session != feed.session;
    state.session = feed.session;
    let keep: Vec<FrameHandle> = feed
        .rows
        .iter()
        .filter(|_| !new_vm)
        .map(|(h, _)| *h)
        .collect();
    let gone: Vec<FrameHandle> = state
        .scenes
        .keys()
        .filter(|h| !keep.contains(h))
        .copied()
        .collect();
    for h in gone {
        if let Some(scene) = state.scenes.remove(&h) {
            retire(
                &mut commands,
                scene,
                &mut booths,
                &mut marks,
                &mut state.free_layers,
            );
        }
    }
    let mut wanted_displays: Vec<u32> = Vec::new();
    let mut wanted_outfits: Vec<ActorOutfit> = Vec::new();
    for (h, view) in &feed.rows {
        let Some(req) = requests.get(feed.session, *h) else {
            continue; // not extracted yet
        };
        let Some(projection) = scene_projection(view, req.rect.size(), req.ui_px) else {
            continue;
        };
        if req.size_px.x == 0 || req.size_px.y == 0 {
            continue;
        }
        let size = target_size(req.size_px);
        let scene = state.scenes.entry(*h).or_insert_with(|| {
            let layer = state.free_layers.pop().unwrap_or_else(|| {
                let l = SCENE_LAYER_BASE + state.next_layer;
                state.next_layer += 1;
                l
            });
            open(
                &mut commands,
                &mut files.images,
                &mut booths,
                *h,
                layer,
                size,
            )
        });
        let Some(booth) = booths.0.get_mut(&scene.key) else {
            continue;
        };
        if scene.size != size {
            scene.size = size;
            let image = files.images.add(new_target_image_sized(size.x, size.y));
            if let Ok(mut target) = cams.get_mut(scene.camera) {
                *target = RenderTarget::Image(image.clone().into());
            }
            booth.target = image;
        }
        commands
            .entity(scene.camera)
            .try_insert((scene_camera(view), Projection::custom(projection)));

        // The light and fog every actor's twins bind; a change rebuilds them all.
        let fog = ModelFog {
            color: view.fog_color,
            near: view.fog_near,
            far: view.fog_far,
        };
        let light = render.lights.scene(view.light, Some(fog));
        if scene.scene != light {
            scene.scene = light;
            for stage in scene.actors.values_mut() {
                stage.built = None;
            }
        }

        let ids: Vec<u32> = view.actors.iter().map(|a| a.id).collect();
        // The actors that build again this frame. A rider whose seat goes (detached, its parent
        // gone or building again) is taken off first, so the parent's despawn never reaches it.
        let stale: Vec<u32> = view
            .actors
            .iter()
            .filter(|a| {
                scene.actors.get(&a.id).is_none_or(|st| {
                    st.built.as_ref().map(|(s, b)| (s, *b))
                        != Some((&a.source, alpha_byte(a.alpha)))
                })
            })
            .map(|a| a.id)
            .collect();
        for actor in &view.actors {
            let Some(stage) = scene.actors.get_mut(&actor.id) else {
                continue;
            };
            let Some(on) = stage.seat.as_ref().map(|s| s.on) else {
                continue;
            };
            if actor.seat != Some(on) || !ids.contains(&on.0) || stale.contains(&on.0) {
                unseat(&mut commands, scene.root, stage);
            }
        }

        // Actors that left the scene's list (hidden, released, a new model) go.
        let left: Vec<u32> = scene
            .actors
            .keys()
            .filter(|id| !ids.contains(id))
            .copied()
            .collect();
        for id in left {
            if let Some(stage) = scene.actors.remove(&id) {
                retire_stage(&mut commands, stage);
            }
        }
        for actor in &view.actors {
            let stage = scene.actors.entry(actor.id).or_insert_with(|| {
                let place = commands
                    .spawn((
                        Name::new(format!("scene actor {}", actor.id)),
                        Transform::IDENTITY,
                        Visibility::Visible,
                        booth.layer.clone(),
                        ChildOf(booth.root),
                    ))
                    .id();
                let model = commands
                    .spawn((
                        Transform::IDENTITY,
                        Visibility::Inherited,
                        booth.layer.clone(),
                        ChildOf(place),
                    ))
                    .id();
                Stage {
                    place,
                    model,
                    built: None,
                    file: None,
                    stand_in: None,
                    armed: None,
                    points: Vec::new(),
                    wants_seat: None,
                    seat: None,
                }
            });
            stage.wants_seat = actor.seat;
            // A rider shows once it hangs on its parent.
            let shown = if actor.seat.is_some() && stage.seat.is_none() {
                Visibility::Hidden
            } else {
                Visibility::Visible
            };
            commands
                .entity(stage.place)
                .insert((actor_place(actor), shown));
            commands.entity(stage.model).insert(actor_origin(actor));
            let want_display = match actor.source {
                ActorSource::Display(d) => Some(d),
                _ => None,
            };
            sync_stand_in(
                &mut commands,
                &mut stage.stand_in,
                want_display,
                world.creatures.as_deref(),
            );
            wanted_displays.extend(want_display);
            if let ActorSource::Outfit(o) = &actor.source {
                if !wanted_outfits.contains(o) {
                    wanted_outfits.push(o.clone());
                }
            }
            let alpha = alpha_byte(actor.alpha);
            let current = Some((actor.source.clone(), alpha));
            if stage.built != current {
                if build_actor(
                    &mut commands,
                    &mut files,
                    &mut render,
                    booth,
                    &scene.key,
                    &world,
                    stage,
                    actor,
                    light,
                    &outfits,
                ) {
                    stage.built = current;
                    stage.armed = None;
                    booth.wake = booth.wake.max(super::super::BOOTH_SETTLE_FRAMES);
                }
                continue; // the player is up the frame after the spawn
            }
            highlight.apply(&mut commands, stage.model, actor.highlight);
            // The play head the layer keeps (`Actor::Update`), seeked into the file's sequence.
            if let Ok((mut player, anims)) = rigs.get_mut(stage.model) {
                let clip = actor
                    .sequence
                    .and_then(|s| anims.clips.iter().find(|c| c.seq_index == usize::from(s)));
                if stage.armed != actor.sequence {
                    player.stop_all();
                    if let Some(c) = clip {
                        player.play(c.node).pause();
                    }
                    stage.armed = actor.sequence;
                }
                if let Some(c) = clip {
                    if let Some(active) = player.animation_mut(c.node) {
                        active.seek_to(actor.play_ms as f32 / 1000.0);
                    }
                }
            }
        }
        // Riders hang on their parents' attachments once those are built and composed.
        for actor in &view.actors {
            let Some((parent, attachment)) = actor.seat else {
                continue;
            };
            if stale.contains(&parent)
                || scene.actors.get(&actor.id).is_none_or(|s| s.seat.is_some())
            {
                continue;
            }
            let Some(p) = scene.actors.get(&parent).filter(|p| p.built.is_some()) else {
                continue;
            };
            let (pmodel, point) = (
                p.model,
                u16::try_from(attachment)
                    .ok()
                    .and_then(|id| p.points.iter().find(|a| a.id == id))
                    .copied(),
            );
            // `M2::Attach`: the attachment's bone, posed; an id the parent lacks hangs the child at
            // the parent's origin.
            let (host, offset) = point
                .and_then(|pt| {
                    let anchor =
                        poses
                            .get_mut(pmodel)
                            .ok()?
                            .anchor_for(&mut commands, pmodel, pt.bone)?;
                    Some((anchor, pt.offset))
                })
                .unwrap_or((pmodel, Vec3::ZERO));
            let Some(child) = scene.actors.get_mut(&actor.id) else {
                continue;
            };
            let node = commands
                .spawn((
                    Name::new(format!("scene actor {} seat", actor.id)),
                    Transform::from_translation(offset),
                    Visibility::default(),
                    benilla_world::rig_anim::RigFrame(child.model),
                    ChildOf(host),
                ))
                .id();
            commands.entity(child.place).insert(ChildOf(node));
            child.seat = Some(StageSeat {
                on: (parent, attachment),
                node,
            });
        }
        booth.live = true;
        booth.rigged = true;
        booth.parked = false;
        marks
            .0
            .insert(scene.key.clone(), size.x as f32 / size.y as f32);
        state.drawn.push(*h);
    }
    for (h, scene) in &state.scenes {
        if !state.drawn.contains(h) {
            marks.0.remove(&scene.key);
        }
    }
    wanted_displays.sort_unstable();
    wanted_displays.dedup();
    if render.displays.scenes != wanted_displays {
        render.displays.scenes = wanted_displays;
    }
    if outfits.wanted != wanted_outfits {
        outfits.wanted = wanted_outfits;
    }
}

/// Stand a scene's booth up: a target of the frame's size on a layer of its own, a root and a
/// transparent camera.
fn open(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    booths: &mut Booths,
    h: FrameHandle,
    layer: usize,
    size: UVec2,
) -> SceneBooth {
    let key = format!("scene:{h:?}");
    let image = images.add(new_target_image_sized(size.x, size.y));
    let layers = scene_layers(layer);
    let root = commands
        .spawn((
            Name::new(format!("scene booth root {key}")),
            Transform::IDENTITY,
            Visibility::Visible,
            layers.clone(),
        ))
        .id();
    let camera = commands
        .spawn((
            Name::new(format!("scene booth camera {key}")),
            super::super::booth_view_shape(),
            Camera {
                order: PANE_CAMERA_ORDER,
                // Transparent: the frame's own art shows behind the scene.
                clear_color: ClearColorConfig::Custom(Color::NONE),
                ..default()
            },
            RenderTarget::Image(image.clone().into()),
            benilla_world::ffx_glow::FfxGlow::UI_PANE,
            layers.clone(),
            BoothCam(key.clone()),
        ))
        .id();
    booths
        .0
        .insert(key.clone(), Booth::new(layers, root, image));
    SceneBooth {
        key,
        layer,
        camera,
        root,
        size,
        scene: None,
        actors: HashMap::new(),
    }
}

/// A scene booth's layers. The scene block sits past the panes' and past the 64 layers
/// `RenderLayers::layer` builds inline, so it is built on the heap.
fn scene_layers(layer: usize) -> RenderLayers {
    RenderLayers::from_layers(&[layer])
}

/// Take a scene's booth down: its root and actors, its camera, its stand-ins and its layer.
fn retire(
    commands: &mut Commands,
    scene: SceneBooth,
    booths: &mut Booths,
    marks: &mut BoothPanes,
    free_layers: &mut Vec<usize>,
) {
    for (_, stage) in scene.actors {
        if let Some(stand_in) = stage.stand_in {
            commands.entity(stand_in.entity).despawn();
        }
    }
    if let Some(booth) = booths.0.remove(&scene.key) {
        commands.entity(booth.root).despawn();
    }
    commands.entity(scene.camera).despawn();
    marks.0.remove(&scene.key);
    free_layers.push(scene.layer);
}

/// Take a rider off its seat, back onto the booth root.
fn unseat(commands: &mut Commands, root: Entity, stage: &mut Stage) {
    if let Some(seat) = stage.seat.take() {
        commands.entity(stage.place).insert(ChildOf(root));
        commands.entity(seat.node).try_despawn();
    }
}

/// Take one actor down.
fn retire_stage(commands: &mut Commands, stage: Stage) {
    commands.entity(stage.place).despawn();
    if let Some(seat) = stage.seat {
        commands.entity(seat.node).try_despawn();
    }
    if let Some(stand_in) = stage.stand_in {
        commands.entity(stand_in.entity).despawn();
    }
}

/// Build `actor`'s model onto its stage; `false`, touching nothing, while what it shows loads.
#[allow(clippy::too_many_arguments)]
fn build_actor(
    commands: &mut Commands,
    files: &mut SceneFiles,
    render: &mut SceneRender,
    booth: &mut Booth,
    key: &str,
    world: &PaneWorld,
    stage: &mut Stage,
    actor: &ActorView,
    scene: Option<PaneScene>,
    outfits: &SceneOutfits,
) -> bool {
    let instance = BoothInstance {
        alpha: actor.alpha.clamp(0.0, 1.0),
    };
    let display = match &actor.source {
        ActorSource::Path(path) => {
            return build_file(commands, files, render, booth, stage, path, scene, instance);
        }
        ActorSource::Display(d) => Some(*d),
        ActorSource::Unit(guid) => world
            .index
            .0
            .get(guid)
            .and_then(|&u| world.nets.get(u).ok()?.display_id),
        ActorSource::Outfit(outfit) => outfits.bake(outfit).map(|b| b.display_id),
    };
    let source = match &actor.source {
        ActorSource::Path(_) => return false,
        ActorSource::Display(_) => match stage.stand_in.as_ref().filter(|s| s.built) {
            Some(s) => Source::Mirror(s.entity),
            None => return false,
        },
        ActorSource::Unit(guid) => match world.index.0.get(guid) {
            Some(&unit) => Source::Mirror(unit),
            None => return false,
        },
        ActorSource::Outfit(outfit) => match outfits.bake(outfit) {
            Some(bake) => Source::Assembled(bake),
            None => return false, // assembling
        },
    };
    stage.file = None;
    let mut kit = CopyKit {
        palettes: &mut render.palettes,
        lights: &mut render.lights,
        mats: render.mats.materials(),
        anim_data: render.anim_data.as_deref().map(|a| &a.0),
    };
    let built = build_into(
        commands,
        &mut kit,
        booth,
        stage.model,
        key,
        world,
        &source,
        scene,
        instance,
    )
    .is_some();
    if built {
        stage.points = display
            .zip(world.creatures.as_deref())
            .map(|(d, c)| c.display_attachments(d).to_vec())
            .unwrap_or_default();
    }
    built
}

/// A file actor: the file's batches, rig and emitters under the scene's light, as a glue scene's
/// backdrop is built.
///
/// Deviation: a file actor's texture transforms, colour tracks and global sequences stand still;
/// its bones, batch alpha and emitters run.
#[allow(clippy::too_many_arguments)]
fn build_file(
    commands: &mut Commands,
    files: &mut SceneFiles,
    render: &mut SceneRender,
    booth: &mut Booth,
    stage: &mut Stage,
    path: &str,
    scene: Option<PaneScene>,
    instance: BoothInstance,
) -> bool {
    let handle = match &stage.file {
        Some(h) => h.clone(),
        None => {
            let h = files
                .asset_server
                .load::<M2Model>(m2_url_on(MPQ_LOOSE_SOURCE, path));
            stage.file = Some(h.clone());
            h
        }
    };
    let Some(model) = files.m2s.get(&handle) else {
        return false;
    };
    if !render.mats.ready() {
        return false;
    }
    stage.points = model.attachments.clone();
    files
        .forms
        .ensure_now_rigged(&handle, &model.submeshes, &mut files.meshes);
    let built = files.forms.slices(&handle);
    let (stat_forms, skin_forms) = (built.stat, built.skin.unwrap_or(&[]));
    let mut parts: Vec<BoothPart> = Vec::with_capacity(model.submeshes.len());
    for (i, sub) in model.submeshes.iter().enumerate() {
        let order = u16::try_from(i + 1).unwrap_or(u16::MAX);
        let Some(world) = render.mats.steady(sub, sub.texture.clone(), order) else {
            return false;
        };
        let Some(material) = render.lights.twin(scene, &world, render.mats.materials()) else {
            return false;
        };
        parts.push(BoothPart {
            skinned: skin_forms.get(i).cloned(),
            static_mesh: stat_forms
                .get(i)
                .map(|(h, _)| h.clone())
                .unwrap_or_default(),
            material,
            alpha_anim: sub.alpha_anim.clone(),
            twins: BoothTwins::default(),
            mat_anim: false,
        });
    }
    commands.entity(stage.model).despawn_related::<Children>();
    let mut rig = spawn_booth_model(
        commands,
        &mut render.palettes,
        stage.model,
        booth.layer.clone(),
        &parts,
        &[],
        Some((
            &model.skeleton,
            &model.inverse_bindposes,
            model.animations.as_ref(),
        )),
        render.anim_data.as_deref().map(|a| &a.0),
        // The layer's play head drives the player.
        BoothMotion::Frozen,
        [false, false],
        &[],
        instance,
    );
    spawn_booth_own_emitters(
        commands,
        &mut rig,
        stage.model,
        &booth.layer,
        render.lights.buffer(scene).as_ref(),
        &model.emitters,
        benilla_world::particles::EmitClock::Host(stage.model),
    );
    rig.finish(commands);
    booth.live = true;
    booth.parked = false;
    wake_booth(
        booth,
        render.mats.materials(),
        parts.iter().map(|p| &p.material),
    );
    true
}

/// The composite: each drawn scene's target at its frame's rect, premultiplied. The actors' own
/// alpha is in their draw ([`ActorView::alpha`]), so the quad is opaque.
pub(crate) fn compose_scenes(
    state: Res<SceneBooths>,
    requests: Res<SceneRequests>,
    booths: Res<Booths>,
    mut quads: ResMut<UiQuads>,
) {
    for h in &state.drawn {
        let (Some(req), Some(scene)) = (requests.get(state.session, *h), state.scenes.get(h))
        else {
            continue;
        };
        let Some(booth) = booths.0.get(&scene.key) else {
            continue;
        };
        quads.overlays.push(UiQuad {
            rect: req.rect,
            z_key: req.z_key,
            texture: Some(booth.target.clone()),
            color: [1.0; 4],
            premultiplied: true,
            clip: req.clip,
            ..default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_ui::widget::ModelLight;

    fn view(eye: [f32; 3]) -> SceneView {
        SceneView {
            eye,
            forward: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            fov: 0.9424778,
            near: 0.2,
            far: 100.0,
            insets: [0.0; 4],
            translation: [0.0; 2],
            light: ModelLight::default(),
            fog_color: 0xFFFF_FFFF,
            fog_near: 1e7,
            fog_far: 1e8,
            overlapped: false,
            layer: benilla_ui::order::DrawLayer::Artwork,
            clock_ms: 0,
            actors: Vec::new(),
        }
    }

    /// Where a scene point lands in the frame, in px from its bottom-left.
    fn project(view: &SceneView, frame: Vec2, ui_px: f32, p: [f32; 3]) -> Vec2 {
        let proj = scene_projection(view, frame, ui_px).unwrap();
        let cam = scene_camera(view);
        let clip =
            proj.get_clip_from_view() * cam.to_matrix().inverse() * wow_to_bevy(p).extend(1.0);
        let ndc = clip.truncate() / clip.w;
        Vec2::new((ndc.x + 1.0) * 0.5 * frame.x, (ndc.y + 1.0) * 0.5 * frame.y)
    }

    #[test]
    fn the_scene_projects_as_classicapis_probe() {
        // ClassicAPI's retail probe: a 400×200 frame at an effective scale of 0.7111 (284.4 by
        // 142.2 px), the camera at (−10, 0, 0) looking down +x.
        let v = view([-10.0, 0.0, 0.0]);
        let frame = Vec2::new(400.0, 200.0) * 0.7111;
        let centre = project(&v, frame, 0.7111, [0.0, 0.0, 0.0]);
        assert!((centre - frame * 0.5).length() < 0.01, "{centre}");
        // (0, 2, 1): two yards to the scene's left, one up.
        let off = project(&v, frame, 0.7111, [0.0, 2.0, 1.0]) - frame * 0.5;
        assert!((off.x + 66.49).abs() < 0.05, "{off}");
        assert!((off.y - 33.25).abs() < 0.05, "{off}");
    }

    #[test]
    fn insets_and_translation_move_the_view_inside_the_frame() {
        let mut v = view([-10.0, 0.0, 0.0]);
        let frame = Vec2::new(400.0, 200.0);
        // A left inset of 100 units moves the centre right by half of it.
        v.insets = [100.0, 0.0, 0.0, 0.0];
        let c = project(&v, frame, 1.0, [0.0, 0.0, 0.0]);
        assert!((c - Vec2::new(250.0, 100.0)).length() < 0.01, "{c}");
        // A translation moves it by its own amount.
        v.insets = [0.0; 4];
        v.translation = [20.0, -10.0];
        let c = project(&v, frame, 1.0, [0.0, 0.0, 0.0]);
        assert!((c - Vec2::new(220.0, 90.0)).length() < 0.01, "{c}");
    }

    #[test]
    fn a_scene_booth_takes_a_layer_past_the_inline_block() {
        let layers = scene_layers(SCENE_LAYER_BASE + 3);
        assert!(layers.intersects(&scene_layers(SCENE_LAYER_BASE + 3)));
        assert!(!layers.intersects(&RenderLayers::layer(0)));
        assert!(!layers.intersects(&scene_layers(SCENE_LAYER_BASE)));
    }

    #[test]
    fn a_scene_with_near_past_far_draws_nothing() {
        let mut v = view([-10.0, 0.0, 0.0]);
        v.near = 5.0;
        v.far = 5.0;
        assert!(scene_projection(&v, Vec2::new(10.0, 10.0), 1.0).is_none());
    }

    #[test]
    fn an_actor_turns_about_the_scenes_axes() {
        let mut a = ActorView {
            id: 1,
            source: ActorSource::Display(1),
            position: [1.0, 2.0, 3.0],
            yaw: std::f32::consts::FRAC_PI_2,
            pitch: 0.0,
            roll: 0.0,
            scale: 1.0,
            origin: [0.0; 3],
            alpha: 1.0,
            desaturation: 0.0,
            sequence: None,
            play_ms: 0,
            highlight: false,
            seat: None,
        };
        let t = actor_place(&a);
        assert_eq!(t.translation, wow_to_bevy([1.0, 2.0, 3.0]));
        // A yaw of 90° turns the model's +x onto the scene's +y.
        let x = t.rotation * wow_to_bevy([1.0, 0.0, 0.0]);
        assert!((x - wow_to_bevy([0.0, 1.0, 0.0])).length() < 1e-5);
        // A pitch of 90° turns +x onto −z (a right-handed turn about +y).
        a.yaw = 0.0;
        a.pitch = std::f32::consts::FRAC_PI_2;
        let x = actor_place(&a).rotation * wow_to_bevy([1.0, 0.0, 0.0]);
        assert!((x - wow_to_bevy([0.0, 0.0, -1.0])).length() < 1e-5);
    }
}
