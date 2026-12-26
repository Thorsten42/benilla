//! The character model panes: each visible `PlayerModel`, `DressUpModel` and `TabardModel` draws
//! its own copy of the subject it stored, in a booth of its own.
//!
//! The copy duplicates a unit's model (`0x5059a0` → `0x707400`) or a creature display (`0x505a70`).
//! The engine keeps the pane's state ([`benilla_ui::widget::CharacterPane`]) and the feed lists the
//! panes ([`crate::ui_panes`]); [`sync_panes`] builds each copy, plays its arms and answers.
//! The camera is the one the copy holds (`0x505b30` → `0x505890`, `SetCamera`,
//! [`super::framing::body_view`]), the light its `CGLight` and fog
//! ([`crate::ui_models::PaneLights`]), the target its size in device pixels.

use std::collections::HashMap;

use bevy::animation::graph::BlendNodeIndex;
use bevy::animation::RepeatAnimation;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{PerspectiveProjection, Projection, RenderTarget};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use benilla_assets::materials::WowModelMaterial;
use benilla_ui::script::CharacterPaneFrame;
use benilla_ui::widget::{FrameHandle, FrameKind, PaneArm, ANIM_STAND};

use super::booth::{
    spawn_booth_effects, spawn_booth_model, BoothBillboardSpec, BoothEffects, BoothInstance,
    BoothMotion, BoothPart, BoothRider, BoothTwins,
};
use super::framing::{zoomed_body_view, BodyView, PaneUnits, PortraitAnchors, PORTRAIT_FOV};
use super::{
    booth_anchors, hand_grip, log_bake, new_target_image_sized, wake_booth, Booth, BoothCam,
    BoothPanes, Booths, DressUpBake, DressedLook, GxAspect, PortraitStandIn, SnapKey,
    BOOTH_SETTLE_FRAMES,
};
use crate::entities::Creatures;
use crate::net::{NetEntity, SelfPlayer};
use crate::ui_models::{PaneLights, PaneScene};
use crate::ui_pass::{UiQuad, UiQuads};

/// The first pane booth layer. The pane block tops the booth ladder ([`super::GLUE_LAYER`]) and
/// grows with the panes on screen: a layer is a camera's identity, for rendering and for the
/// emitter-to-camera match.
pub(crate) const PANE_LAYER_BASE: usize =
    super::UI_MODEL_CAM_LAYER_BASE + super::UI_MODEL_CAM_LAYERS;

/// Every pane booth camera's order: before the tile cameras and the UI pass, which sample them.
/// Each renders its own target, so the shared order is no ambiguity.
const PANE_CAMERA_ORDER: isize = -50;

/// A pane target's largest edge, in device pixels.
const PANE_TARGET_MAX: u32 = 4096;

/// One pane's composite, published by the extract's `ModelPane` arm. An entry can outlive its
/// pane until the next full conversion, as a splice never says one vanished; the engine's paint
/// list decides what draws.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PaneRequest {
    /// The pane's rect in the quad pass's space, y-down logical px.
    pub(crate) rect: Rect,
    /// The pane's paint rank, its own bucket's ARTWORK callback.
    pub(crate) z_key: u128,
    /// The frame's own alpha, which the copy draws at (`0x76d120`).
    pub(crate) alpha: f32,
    /// The enclosing ScrollFrame's clip.
    pub(crate) clip: Option<Rect>,
    /// Drawn inside the ellipse inscribed in the rect alone ([`crate::ui_pass::round`]).
    pub(crate) round: bool,
    /// The rect in whole device pixels: the target's size.
    pub(crate) size_px: UVec2,
    /// The model-unit ladder the live and orthographic legs place the root by.
    pub(crate) units: PaneUnits,
}

/// The extract-to-booth bridge for the character panes, and the VM whose handles key it: a new
/// VM's arena reissues the same handles.
#[derive(Resource, Default)]
pub(crate) struct PaneRequests {
    map: HashMap<FrameHandle, PaneRequest>,
    session: u64,
}

impl PaneRequests {
    /// Forget every request, and key what follows to VM `session`.
    pub(crate) fn reset(&mut self, session: u64) {
        self.map.clear();
        self.session = session;
    }

    /// Publish pane `h`'s composite for this frame.
    pub(crate) fn insert(&mut self, h: FrameHandle, req: PaneRequest) {
        self.map.insert(h, req);
    }

    /// Pane `h`'s request, whichever VM published it.
    #[cfg(test)]
    pub(crate) fn of(&self, h: FrameHandle) -> Option<&PaneRequest> {
        self.map.get(&h)
    }

    /// Pane `h`'s request, if VM `session` published it.
    fn get(&self, session: u64, h: FrameHandle) -> Option<&PaneRequest> {
        (self.session == session)
            .then(|| self.map.get(&h))
            .flatten()
    }
}

/// The creature displays the stand-ins need, which the display cache loads with no wire entity
/// (a stable pane's pet, `0x505a70`), and those a model scene's actors show.
#[derive(Resource, Default)]
pub(crate) struct PaneDisplays {
    pub(crate) panes: Vec<u32>,
    pub(crate) scenes: Vec<u32>,
    /// The display a subject portrait bakes ([`super::subjects`]).
    #[cfg(feature = "pfui")]
    pub(crate) portraits: Vec<u32>,
}

impl PaneDisplays {
    /// Every display wanted, by any list.
    pub(crate) fn all(&self) -> impl Iterator<Item = u32> + '_ {
        let all = self.panes.iter().chain(&self.scenes);
        #[cfg(feature = "pfui")]
        let all = all.chain(&self.portraits);
        all.copied()
    }
}

/// Every live pane booth, by frame handle, for one VM.
#[derive(Resource, Default)]
pub(crate) struct PaneBooths {
    session: u64,
    panes: HashMap<FrameHandle, PaneBooth>,
    /// Released layers, reused before the block grows.
    free_layers: Vec<usize>,
    next_layer: usize,
    /// Each hidden pane's last target and its size, so a re-show draws into it again.
    kept: HashMap<FrameHandle, (UVec2, Handle<Image>)>,
    /// The panes composited this frame, in the engine's registry order.
    drawn: Vec<FrameHandle>,
    /// Copies ever built, so the kit pass sees a copy replaced under its effects.
    #[cfg(feature = "pfui")]
    next_copy: u64,
}

/// One pane's booth: its camera and target, and the copy it holds.
struct PaneBooth {
    /// Its key in [`Booths`] and its camera's [`BoothCam`] token.
    key: String,
    /// The frame's global name, for the instruments.
    name: Option<String>,
    layer: usize,
    camera: Entity,
    /// The target's size in device pixels.
    size: UVec2,
    /// The root's pose and the camera's aim, as last applied.
    view: Option<BodyView>,
    /// The copy standing in the booth.
    built: Option<Built>,
    /// The display stand-in a display subject is mirrored from.
    stand_in: Option<StandIn>,
    /// The item stand-in an item subject is mirrored from.
    #[cfg(feature = "pfui")]
    item_stand_in: Option<ItemStandIn>,
    turn: Turn,
    /// The build whose owned animation ids the engine was told (ClassicAPI's `HasAnimation`).
    #[cfg(feature = "pfui")]
    owned_told: u64,
}

/// What a booth's copy was built from.
struct Built {
    /// The engine request it answers.
    build: u64,
    look: Look,
    /// The light scene its twins bind.
    scene: Option<PaneScene>,
    anchors: PortraitAnchors,
    /// Which copy of the booth this is ([`PaneBooths::next_copy`]).
    #[cfg(feature = "pfui")]
    copy: u64,
    /// The copy's attachment points, where a kit's effects hang.
    #[cfg(feature = "pfui")]
    points: Vec<benilla_assets::ModelAttachment>,
    /// The alpha byte the pane's kits set on it ([`kits::kit_procs`]).
    #[cfg(feature = "pfui")]
    alpha: u8,
}

/// A copy's subject: a unit's GUID or a creature display.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Subject {
    Unit(u64),
    Display(u32),
    /// ClassicAPI's `SetItem`.
    #[cfg(feature = "pfui")]
    Item(benilla_ui::widget::PaneItem),
}

/// What the copy wears, to see a re-dress.
#[derive(PartialEq)]
enum Look {
    /// A mirror of a live unit or a stand-in: the snapshot key.
    Mirror(SnapKey),
    /// The dressing room's assembly, by revision.
    Assembled(u64),
}

/// A display subject's stand-in entity ([`PortraitStandIn`]), built from the display cache; a
/// scene's display actor keeps one too.
pub(super) struct StandIn {
    pub(super) display: u32,
    pub(super) entity: Entity,
    pub(super) built: bool,
}

/// An item subject's stand-in entity, built from the item model cache, and the framing its model
/// authors; `None` until the record and the model have loaded.
#[cfg(feature = "pfui")]
struct ItemStandIn {
    item: benilla_ui::widget::PaneItem,
    entity: Entity,
    anchors: Option<PortraitAnchors>,
}

/// What the copy's key bone plays, as the booth runs the engine's arms on its player.
#[derive(Default)]
pub(super) struct Turn {
    /// The serial of the engine arm last played.
    played: Option<u64>,
    /// The node the primary runs, either of its clip's two tracks; the spawn's idle Stand until
    /// the first arm (`0x70ebd0`).
    pub(super) playing: Option<BlendNodeIndex>,
    pub(super) fade: Option<Fade>,
    /// When the primary's window closes, `start + span·R` (`0x712692`); `None` once reported.
    ends: Option<f64>,
    /// The completion latch `[+0xc0]`: the primary ran to its end and called back.
    completed: bool,
}

/// The secondary blend slot (`[blk+0xc4]`, `0x7125d6`): the pose an arm replaced, on its own clock
/// and a track the primary is not using, faded out by λ.
#[derive(Clone, Copy)]
pub(super) struct Fade {
    pub(super) node: BlendNodeIndex,
    /// When λ reaches 0 (`[blk+0x100]`).
    pub(super) until: f64,
    /// The incoming clip's `M2Sequence.blendTime` (`0x7125f2`).
    span: f32,
}

/// The fade still to run, 1 to 0: `(blendEnd − now) · blendRate`, recomputed every frame.
fn fade_frac(fade: &Fade, now: f64) -> f32 {
    ((fade.until - now) / f64::from(fade.span)) as f32
}

/// Empty the secondary slot, stopping its track.
fn clear_fade(player: &mut AnimationPlayer, turn: &mut Turn) {
    if let Some(old) = turn.fade.take() {
        player.stop(old.node);
    }
}

/// One engine arm, `0x7121a0(bone −1, id, variation −1, offset, 1.0, blend, 1)`. The id resolves
/// through the model's fallback chain (`0x711bf0` at `0x71245d`); a variation is rolled and the
/// play count drawn (`0x712692`). False only when nothing resolves (`0x712484`).
fn play_arm(
    player: &mut AnimationPlayer,
    anims: &benilla_assets::ModelAnimations,
    catalog: &benilla_formats::AnimDataCatalog,
    rng: &mut benilla_assets::AnimRng,
    turn: &mut Turn,
    id: u16,
    blend: bool,
    offset: f32,
    now: f64,
    hold: Hold,
) -> bool {
    let outgoing = turn.playing;
    let res = anims.resolve(id, catalog);
    let clip = match hold.variation {
        Some(n) => nth_variation(anims, res.id, n),
        None => anims.pick_variation(res.id, rng.draw()),
    };
    let Some(clip) = clip else {
        return false;
    };
    let replays = rng.replay_count(clip.replay);
    let blend_time = clip.blend_time.max(0.0);
    // The primary's record (`[blk+0xa4]`), on either of its clip's tracks.
    let same = outgoing.is_some_and(|n| n == clip.node || Some(n) == clip.blend_node);
    if !blend {
        // No blend: the secondary slot is cleared (`0x712635`, `[blk+0xd0] = −1`).
        clear_fade(player, turn);
    } else if same && turn.completed {
        // The shortcut (`0x712553` → `0x71262d`): the sequence that ran to its end is written
        // again as the primary alone; the secondary and its window stay as they are.
    } else if turn
        .fade
        .is_none_or(|f| crate::creature_anim::select::blend_lambda(fade_frac(&f, now)) <= 0.5)
    {
        // The copy (`0x7125d6`): the outgoing primary becomes the secondary, its clock kept, over
        // the incoming clip's blendTime (`0x7125f2`). A zero blendTime ends it on the next pass.
        clear_fade(player, turn);
        turn.fade = outgoing.filter(|_| blend_time > 0.0).map(|node| Fade {
            node,
            until: now + f64::from(blend_time),
            span: blend_time,
        });
    }
    // Else the half-blend refusal (`0x7125c9`/`0x7125d4`): λ > 0.5 keeps the secondary and its
    // window, and the primary alone is written.
    // The primary runs on the clip's track the secondary is not on, so a re-arm of the sequence
    // the secondary holds leaves that clock alone.
    let node = match (turn.fade, clip.blend_node) {
        (Some(f), Some(twin)) if f.node == clip.node => twin,
        (Some(f), None) if f.node == clip.node => {
            // A model built with one track per clip: the arm takes it, and the secondary ends.
            turn.fade = None;
            clip.node
        }
        _ => clip.node,
    };
    // The primary write replaces the outgoing primary (`0x712692`), unless the copy kept it.
    if let Some(out) = outgoing.filter(|&o| o != node && turn.fade.is_none_or(|f| f.node != o)) {
        player.stop(out);
    }
    let active = player.start(node);
    active.set_repeat(if clip.looping {
        RepeatAnimation::Forever
    } else {
        RepeatAnimation::Never
    });
    active.set_speed(if hold.frozen { 0.0 } else { 1.0 });
    active.seek_to(offset);
    // λ = 1 on a blended arm's first frame, so the pose does not move on the frame it lands.
    active.set_weight(if turn.fade.is_some() { 0.0 } else { 1.0 });
    turn.playing = Some(node);
    turn.completed = false;
    // A frozen arm never ends: ClassicAPI sets the slot's done latch.
    turn.ends = (!hold.frozen)
        .then(|| now - f64::from(offset) + f64::from(clip.duration) * f64::from(replays));
    true
}

/// How one arm plays beyond the engine's `0x7121a0` defaults: a fixed variation in place of the
/// roll, and a freeze (ClassicAPI's `SetAnimation` / `FreezeAnimation`, [`PaneHold`]).
#[derive(Clone, Copy, Default)]
struct Hold {
    variation: Option<u16>,
    frozen: bool,
}

impl Hold {
    /// The engine's hold for arm `arm`: the pane's rest, when it names that arm.
    fn of(hold: benilla_ui::widget::PaneHold, arm: &PaneArm) -> Self {
        if hold.serial == 0 || hold.serial != arm.serial {
            return Hold::default();
        }
        Hold {
            variation: u16::try_from(hold.variation).ok(),
            frozen: hold.frozen,
        }
    }
}

/// Variation `n` of `anim_id`: `n` steps down the id's variation chain from its head.
fn nth_variation(
    anims: &benilla_assets::ModelAnimations,
    anim_id: u16,
    n: u16,
) -> Option<&benilla_assets::AnimClip> {
    let mut clip = anims.find(anim_id)?;
    for _ in 0..n {
        clip = anims.clips.get(clip.variation_next?)?;
    }
    Some(clip)
}

/// Advance the fade: λ, smoothstep of the window still to run (`0x714880`), weights the secondary
/// and the primary takes `1 − λ`. At the window's end (`0x7147b1`) the secondary alone stops.
fn advance_fade(player: &mut AnimationPlayer, turn: &mut Turn, now: f64) {
    let Some(fade) = turn.fade else {
        return;
    };
    let frac = fade_frac(&fade, now);
    let lambda = if frac <= 0.0 {
        turn.fade = None;
        player.stop(fade.node);
        0.0
    } else {
        let lambda = crate::creature_anim::select::blend_lambda(frac);
        if let Some(out) = player.animation_mut(fade.node) {
            out.set_weight(lambda);
        }
        lambda
    };
    if let Some(cur) = turn.playing.and_then(|n| player.animation_mut(n)) {
        cur.set_weight(1.0 - lambda);
    }
}

/// One frame of a copy's key bone: play the engine's arm if it is new, advance the fade, and
/// return the arm whose window just closed, for the completion callback.
fn step_copy(
    player: &mut AnimationPlayer,
    anims: &benilla_assets::ModelAnimations,
    catalog: &benilla_formats::AnimDataCatalog,
    rng: &mut benilla_assets::AnimRng,
    turn: &mut Turn,
    arm: PaneArm,
    now: f64,
    hold: Hold,
) -> Option<u64> {
    if turn.played != Some(arm.serial) {
        // A fresh copy's arm blends from the idle Stand its load armed (`0x71d5d0` → `0x70ebd0`).
        let offset = arm.offset_ms as f32 / 1000.0;
        if !play_arm(
            player,
            anims,
            catalog,
            rng,
            turn,
            arm.anim_id,
            arm.blend,
            offset,
            now,
            hold,
        ) {
            // Nothing resolved, nothing armed: no end is owed.
            turn.ends = None;
        }
        turn.played = Some(arm.serial);
    }
    advance_fade(player, turn, now);
    let end = turn.ends?;
    (now >= end).then(|| {
        turn.ends = None;
        turn.completed = true;
        arm.serial
    })
}

/// A glue model's Stand chain, on its root: the completion callback its build registers through
/// `0x711bb0`, `0x473090` on a select character (`0x472b87`) and pet (`0x472e99`), and `0x470c90`,
/// the same body, on the create character (`0x470bfa`).
#[derive(Component, Default)]
pub(super) struct StandChain {
    turn: Turn,
    /// The arm it runs, one more at each completion.
    serial: u64,
}

impl StandChain {
    /// The chain of a model as its spawn leaves it, on the idle its load arms, Stand variation 0
    /// (`0x70ebd0`), which the build's first arm blends from (`0x472bda`, `0x472eea`, `0x470c22`).
    pub(super) fn armed(
        anims: &benilla_assets::ModelAnimations,
        catalog: Option<&benilla_formats::AnimDataCatalog>,
    ) -> Self {
        let stand = catalog.map_or(ANIM_STAND, |c| anims.resolve(ANIM_STAND, c).id);
        StandChain {
            turn: Turn {
                playing: anims.find(stand).map(|c| c.node),
                ..Turn::default()
            },
            serial: 0,
        }
    }

    /// Its current arm: `0x7121a0(-1, 0, -1, 0, 1.0, 1, 1)`, a rolled Stand, blended.
    fn arm(&self) -> PaneArm {
        PaneArm {
            anim_id: ANIM_STAND,
            serial: self.serial,
            blend: true,
            offset_ms: 0,
        }
    }
}

/// One frame of a glue model's chain, at its stage's clock `now`.
fn step_stand_chain(
    player: &mut AnimationPlayer,
    anims: &benilla_assets::ModelAnimations,
    catalog: &benilla_formats::AnimDataCatalog,
    rng: &mut benilla_assets::AnimRng,
    chain: &mut StandChain,
    now: f64,
) {
    // A track's rate is the stage clock's, which `pace_glue_clock` wrote before this pass.
    let speed = chain
        .turn
        .playing
        .and_then(|n| player.animation(n))
        .map(|a| a.speed());
    let arm = chain.arm();
    if step_copy(
        player,
        anims,
        catalog,
        rng,
        &mut chain.turn,
        arm,
        now,
        Hold::default(),
    )
    .is_some()
    {
        // The window's end calls back with reason 0 (`0x7194fd`), drained in its frame
        // (`0x7074b0`), and the callback replays Stand with a fresh pick (`0x47309a`, `0x470c9a`).
        chain.serial += 1;
        let arm = chain.arm();
        step_copy(
            player,
            anims,
            catalog,
            rng,
            &mut chain.turn,
            arm,
            now,
            Hold::default(),
        );
    }
    if let (Some(speed), Some(cur)) = (
        speed,
        chain.turn.playing.and_then(|n| player.animation_mut(n)),
    ) {
        cur.set_speed(speed);
    }
}

/// The subjects' world: who a GUID is, what a unit wears, the dressing room's assembly.
#[derive(SystemParam)]
pub(super) struct PaneWorld<'w, 's> {
    index: Res<'w, crate::net::GuidIndex>,
    nets: Query<'w, 's, &'static NetEntity>,
    me: Query<'w, 's, Entity, With<SelfPlayer>>,
    look: DressedLook<'w, 's>,
    creatures: Option<Res<'w, Creatures>>,
    bake: Res<'w, DressUpBake>,
    /// The player's race and sex, which an item pane's head model is named for.
    #[cfg(feature = "pfui")]
    stores: Query<'w, 's, &'static crate::net::ObjectStore>,
}

/// The render resources a pane build spends.
#[derive(SystemParam)]
pub(super) struct PaneRender<'w> {
    images: ResMut<'w, Assets<Image>>,
    mats: ResMut<'w, Assets<WowModelMaterial>>,
    palettes: ResMut<'w, benilla_world::rig_palette::RigPalettes>,
    lights: PaneLights<'w>,
    anim_data: Option<Res<'w, crate::creature_anim::AnimData>>,
    rng: ResMut<'w, benilla_assets::AnimRng>,
    time: Res<'w, Time<bevy::time::Real>>,
    gx: Res<'w, GxAspect>,
    displays: ResMut<'w, PaneDisplays>,
    /// An item pane's record, its model cache and the asset loads they start.
    #[cfg(feature = "pfui")]
    items: PaneItems<'w>,
    /// The kit rows a pane's `ApplySpellVisualKit` names.
    #[cfg(feature = "pfui")]
    visuals: Option<Res<'w, crate::creature_anim::SpellVisuals>>,
}

/// What an item pane (ClassicAPI's `SetItem`) builds its model from.
#[cfg(feature = "pfui")]
#[derive(SystemParam)]
pub(super) struct PaneItems<'w> {
    records: Option<Res<'w, crate::items::Items>>,
    net: Option<Res<'w, crate::net::NetCommands>>,
    models: Option<ResMut<'w, crate::entities::ItemDisplays>>,
    assets: Option<Res<'w, AssetServer>>,
}

/// The per-frame pass over the engine's character panes: a booth per visible pane, the copy the
/// engine asked for built into it, its arms played and its ends reported.
pub(super) fn sync_panes(
    mut commands: Commands,
    feed: Res<crate::ui_panes::CharacterPanes>,
    mut answers: ResMut<crate::ui_panes::PaneAnswers>,
    mut state: ResMut<PaneBooths>,
    requests: Res<PaneRequests>,
    mut booths: ResMut<Booths>,
    mut marks: ResMut<BoothPanes>,
    world: PaneWorld,
    mut render: PaneRender,
    mut cams: Query<(&mut Transform, &mut Projection, &mut RenderTarget), With<BoothCam>>,
    mut rigs: Query<(&mut AnimationPlayer, &benilla_assets::ModelAnimations)>,
    mut emitters: Query<(
        &mut benilla_world::particles::ParticleEmitter,
        &RenderLayers,
    )>,
    mut stands: Query<(
        Entity,
        &mut StandChain,
        &benilla_world::rig_anim::SceneClock,
    )>,
) {
    // The glue models' Stand chains, each on its stage's clock.
    if let Some(anim_data) = render.anim_data.as_deref() {
        for (root, mut chain, clock) in &mut stands {
            if let Ok((mut player, anims)) = rigs.get_mut(root) {
                step_stand_chain(
                    &mut player,
                    anims,
                    &anim_data.0,
                    &mut render.rng,
                    &mut chain,
                    clock.0,
                );
            }
        }
    }
    let state = &mut *state;
    state.drawn.clear();
    let (session, panes) = (feed.session, &feed.rows);
    answers.session = session;
    // A pane that left the list (hidden, destroyed) or draws a file drops its booth: the hide hook
    // drops the copy (`0x505ce0`), and a `SetModel` file replaces it. A file pane keeps one while
    // a `SetUnit` over it is pending, whose copy replaces the file. A new VM drops them all: its
    // arena reissues the old one's handles.
    let new_vm = state.session != session;
    state.session = session;
    if new_vm {
        state.kept.clear();
    }
    let wanted = |p: &CharacterPaneFrame| !p.file || p.pending;
    let keep: Vec<FrameHandle> = panes
        .iter()
        .filter(|p| !new_vm && wanted(p))
        .map(|p| p.handle)
        .collect();
    let gone: Vec<FrameHandle> = state
        .panes
        .keys()
        .filter(|h| !keep.contains(h))
        .copied()
        .collect();
    for h in gone {
        if let Some(pane) = state.panes.remove(&h) {
            if let (false, Some(booth)) = (new_vm, booths.0.get(&pane.key)) {
                state.kept.insert(h, (pane.size, booth.target.clone()));
            }
            retire(
                &mut commands,
                pane,
                &mut booths,
                &mut marks,
                &mut state.free_layers,
            );
        }
    }
    let now = render.time.elapsed_secs_f64();
    let me = world.me.single().ok();
    let mut wanted_displays: Vec<u32> = Vec::new();
    for pane in panes.iter().filter(|p| wanted(p)) {
        let Some(req) = requests.get(session, pane.handle) else {
            continue; // not extracted yet: next frame
        };
        if req.size_px.x == 0 || req.size_px.y == 0 {
            continue;
        }
        let size = target_size(req.size_px);
        let kept = state
            .kept
            .remove(&pane.handle)
            .filter(|(s, _)| *s == size)
            .map(|(_, image)| image);
        let booth_pane = state.panes.entry(pane.handle).or_insert_with(|| {
            let layer = state.free_layers.pop().unwrap_or_else(|| {
                let l = PANE_LAYER_BASE + state.next_layer;
                state.next_layer += 1;
                l
            });
            open(
                &mut commands,
                &mut render.images,
                &mut booths,
                pane,
                layer,
                size,
                kept,
            )
        });
        let Some(booth) = booths.0.get_mut(&booth_pane.key) else {
            continue;
        };
        // The target follows the pane's size.
        if booth_pane.size != size {
            booth_pane.size = size;
            let image = render.images.add(new_target_image_sized(size.x, size.y));
            if let Ok((_, _, mut target)) = cams.get_mut(booth_pane.camera) {
                *target = RenderTarget::Image(image.clone().into());
            }
            booth.target = image;
            booth.wake = booth.wake.max(BOOTH_SETTLE_FRAMES);
        }
        let aspect = size.x as f32 / size.y as f32;
        // The view through the copy's camera; the target's pixels per device pixel scale the
        // orthographic ladder of a capped target.
        let display_aspect = render.gx.0;
        let view_of = move |anchors: &PortraitAnchors| {
            zoomed_body_view(
                anchors,
                pane.camera,
                pane.zoom,
                pane.facing,
                display_aspect,
                &req.units,
                size.as_vec2(),
                size.x as f32 / req.size_px.x as f32,
            )
        };

        // ── The subject the latest request names ────────────────────────────────────────
        let subject = if pane.guid != 0 {
            Some(Subject::Unit(pane.guid))
        } else if pane.display != 0 {
            Some(Subject::Display(pane.display))
        } else {
            #[cfg(feature = "pfui")]
            {
                pane.item.map(Subject::Item)
            }
            #[cfg(not(feature = "pfui"))]
            {
                None
            }
        };
        // A display subject is mirrored off a stand-in the display cache builds.
        let want_display = match subject {
            Some(Subject::Display(d)) => Some(d),
            _ => None,
        };
        sync_stand_in(
            &mut commands,
            &mut booth_pane.stand_in,
            want_display,
            world.creatures.as_deref(),
        );
        wanted_displays.extend(want_display);
        #[cfg(feature = "pfui")]
        sync_item_stand_in(
            &mut commands,
            &mut booth_pane.item_stand_in,
            match subject {
                Some(Subject::Item(item)) => Some(item),
                _ => None,
            },
            &mut render.items,
            &world,
        );

        // ── Build: a new request, or a re-dress of the copy that stands ─────────────────
        let fresh_request =
            pane.pending && booth_pane.built.as_ref().map_or(0, |b| b.build) < pane.builds;
        // A copy spawned this frame has no player yet: the root still holds the old one until
        // the commands apply, so its arms wait a frame.
        let mut spawned = false;
        let scene = render.lights.scene(pane.light, pane.fog);
        if let Some(subject) = subject.filter(|_| pane.builds > 0) {
            // A GUID the client holds no unit for builds nothing, and the request is spent
            // (`0x468460` at `0x505b8d`, `0x505d30`): the old copy stays until the next one.
            if fresh_request {
                if let Subject::Unit(guid) = subject {
                    if !world.index.0.contains_key(&guid) {
                        answers.missed.push((pane.handle, pane.builds));
                    }
                }
            }
            let source = resolve(&world, subject, pane.kind, me, booth_pane);
            let current = source.as_ref().map(|s| look_key(&world, s));
            // The alpha a kit's procedure sets on the model (`M2::SetAlpha`), drawn as a scene
            // actor's.
            #[cfg(feature = "pfui")]
            let alpha = render
                .visuals
                .as_deref()
                .and_then(|v| kits::kit_procs(&v.0, &pane.kits).1)
                .map_or(255, |a| (a.clamp(0.0, 1.0) * 255.0).round() as u8);
            #[cfg(feature = "pfui")]
            let new_alpha = |b: &Built| b.alpha != alpha;
            #[cfg(not(feature = "pfui"))]
            let new_alpha = |_: &Built| false;
            let stale = match (&booth_pane.built, &current) {
                // The copy stands for this request: a re-dress (benilla's stand-in for the stock
                // windows' `UNIT_MODEL_CHANGED` → `SetUnit`), a new light or a kit's alpha
                // rebuilds it.
                (Some(b), Some(look)) if b.build == pane.builds => {
                    b.look != *look || b.scene != scene || new_alpha(b)
                }
                // A copy the engine kept through a hide (ClassicAPI's `SetKeepModelOnHide`)
                // whose booth went with it: drawn again, with no answer, as a re-dress.
                (None, Some(_))
                    if !pane.pending && pane.copy.is_some_and(|c| c.build == pane.builds) =>
                {
                    true
                }
                _ => fresh_request,
            };
            if let (true, Some(source), Some(look)) = (stale, source, current) {
                #[cfg(feature = "pfui")]
                let instance = BoothInstance {
                    alpha: f32::from(alpha) / 255.0,
                };
                #[cfg(not(feature = "pfui"))]
                let instance = BoothInstance::default();
                if let Some(anchors) = build(
                    &mut commands,
                    &mut render,
                    booth,
                    booth_pane,
                    &world,
                    &source,
                    scene,
                    instance,
                ) {
                    booth_pane.view = None;
                    place(&mut commands, booth_pane, booth, view_of(&anchors));
                    #[cfg(feature = "pfui")]
                    let copy = {
                        state.next_copy += 1;
                        state.next_copy
                    };
                    booth_pane.built = Some(Built {
                        build: pane.builds,
                        look,
                        scene,
                        anchors,
                        #[cfg(feature = "pfui")]
                        copy,
                        #[cfg(feature = "pfui")]
                        points: copy_points(&world, &source),
                        #[cfg(feature = "pfui")]
                        alpha,
                    });
                    spawned = true;
                    // The copy goes to `+0x318` with Stand armed (`0x5059a0`). A re-dress or a
                    // new light keeps the engine's copy, whose arm the fresh player replays.
                    if fresh_request {
                        answers.built.push((pane.handle, pane.builds));
                    }
                }
            }
        }

        // ── Draw: the copy the engine holds, posed, played and composited ───────────────────
        let Some((built_for, view)) = booth_pane
            .built
            .as_ref()
            .map(|b| (b.build, view_of(&b.anchors)))
        else {
            continue;
        };
        let Some(copy) = pane.copy.filter(|c| c.build <= built_for) else {
            continue; // the engine holds no copy (`ClearModel`): nothing at `+0x318`
        };
        // The root, the widget's `T(pos)·R(facing)·S(s)`, and the camera it is seen through.
        place(&mut commands, booth_pane, booth, view);
        // The arms, once the copy's player is up (the frame after its spawn).
        if let (false, Ok((mut player, anims)), Some(anim_data)) = (
            spawned,
            rigs.get_mut(booth.root),
            render.anim_data.as_deref(),
        ) {
            let finished = step_copy(
                &mut player,
                anims,
                &anim_data.0,
                &mut render.rng,
                &mut booth_pane.turn,
                copy.arm,
                now,
                Hold::of(pane.hold, &copy.arm),
            );
            if let Some(serial) = finished {
                answers.finished.push((pane.handle, copy.build, serial));
            }
            // The copy's model has loaded: the ids its AnimationLookup owns, once per build.
            #[cfg(feature = "pfui")]
            if booth_pane.owned_told != copy.build {
                booth_pane.owned_told = copy.build;
                let owned = (0..anims.animation_lookup.len())
                    .filter(|&i| anims.animation_lookup[i] != 0xffff)
                    .filter_map(|i| u16::try_from(i).ok())
                    .collect();
                answers.owned.push((pane.handle, copy.build, owned));
            }
        }
        marks.0.insert(booth_pane.key.clone(), aspect);
        state.drawn.push(pane.handle);
    }
    // The panes that hold a booth but drew nothing this frame keep their camera asleep.
    for (h, pane) in &state.panes {
        if !state.drawn.contains(h) {
            marks.0.remove(&pane.key);
        }
    }
    // A particle's half-extent unit follows the leg its pane draws through, for the emitters of
    // the copy that stands and of any spawned since (`0x7b2a50`).
    let stars: Vec<(usize, f32)> = state
        .panes
        .values()
        .filter_map(|p| Some((p.layer, p.view.as_ref()?.star)))
        .collect();
    if !stars.is_empty() {
        for (mut emitter, layers) in &mut emitters {
            let star = stars
                .iter()
                .find(|(layer, _)| layers.intersects(&pane_layers(*layer)))
                .map(|&(_, star)| star);
            if let Some(star) = star.filter(|&s| s != emitter.size_scale()) {
                emitter.set_size_scale(star);
            }
        }
    }
    wanted_displays.sort_unstable();
    wanted_displays.dedup();
    if render.displays.panes != wanted_displays {
        render.displays.panes = wanted_displays;
    }
}

/// A pane booth's layer set. The block grows with the panes on screen and passes layer 63 once
/// some 35 draw at once, where `RenderLayers::layer` (one inline block, const) panics, so it is
/// built on the heap.
fn pane_layers(layer: usize) -> RenderLayers {
    RenderLayers::from_layers(&[layer])
}

/// A pane's target size: its device-pixel rect, scaled down whole to fit [`PANE_TARGET_MAX`].
fn target_size(px: UVec2) -> UVec2 {
    let longest = px.max_element();
    if longest <= PANE_TARGET_MAX {
        return px;
    }
    let k = PANE_TARGET_MAX as f32 / longest as f32;
    (px.as_vec2() * k).round().as_uvec2().max(UVec2::ONE)
}

/// Stand a pane's booth up: a target of the pane's size on a layer of its own, a model root and a
/// transparent camera.
fn open(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    booths: &mut Booths,
    pane: &CharacterPaneFrame,
    layer: usize,
    size: UVec2,
    kept: Option<Handle<Image>>,
) -> PaneBooth {
    let key = format!("pane:{:?}", pane.handle);
    let image = kept.unwrap_or_else(|| images.add(new_target_image_sized(size.x, size.y)));
    let layers = pane_layers(layer);
    let root = commands
        .spawn((
            Name::new(format!("pane booth root {key}")),
            Transform::IDENTITY,
            Visibility::Visible,
            layers.clone(),
        ))
        .id();
    let camera = commands
        .spawn((
            Name::new(format!("pane booth camera {key}")),
            super::booth_view_shape(),
            Camera {
                order: PANE_CAMERA_ORDER,
                // Transparent: a pane draws only its model; the window's art shows behind it.
                clear_color: ClearColorConfig::Custom(Color::NONE),
                ..default()
            },
            RenderTarget::Image(image.clone().into()),
            // No glow: the reference paints a model frame after the WorldFrame's FFX.
            benilla_world::ffx_glow::FfxGlow::UI_PANE,
            // A placeholder until the first copy aims it.
            Projection::from(PerspectiveProjection {
                fov: PORTRAIT_FOV,
                near: 0.02,
                far: 100.0,
                ..default()
            }),
            layers.clone(),
            BoothCam(key.clone()),
        ))
        .id();
    booths
        .0
        .insert(key.clone(), Booth::new(layers, root, image));
    PaneBooth {
        key,
        name: pane.name.clone(),
        layer,
        camera,
        size,
        view: None,
        built: None,
        stand_in: None,
        #[cfg(feature = "pfui")]
        item_stand_in: None,
        turn: Turn::default(),
        #[cfg(feature = "pfui")]
        owned_told: 0,
    }
}

/// Take a pane's booth down: its root and everything on it, its camera, its stand-in and layer.
fn retire(
    commands: &mut Commands,
    pane: PaneBooth,
    booths: &mut Booths,
    marks: &mut BoothPanes,
    free_layers: &mut Vec<usize>,
) {
    if let Some(booth) = booths.0.remove(&pane.key) {
        commands.entity(booth.root).despawn();
    }
    commands.entity(pane.camera).despawn();
    if let Some(stand_in) = pane.stand_in {
        commands.entity(stand_in.entity).despawn();
    }
    #[cfg(feature = "pfui")]
    if let Some(stand_in) = pane.item_stand_in {
        commands.entity(stand_in.entity).despawn();
    }
    marks.0.remove(&pane.key);
    free_layers.push(pane.layer);
}

/// Keep a booth's stand-in on the display its subject names, rebuilding it when that changes.
pub(super) fn sync_stand_in(
    commands: &mut Commands,
    slot: &mut Option<StandIn>,
    want: Option<u32>,
    creatures: Option<&Creatures>,
) {
    if slot.as_ref().map(|s| s.display) != want {
        if let Some(old) = slot.take() {
            commands.entity(old.entity).despawn();
        }
        *slot = want.map(|display| StandIn {
            display,
            entity: commands
                .spawn((
                    PortraitStandIn(display),
                    // Hidden: the booth draws its own copies.
                    Transform::default(),
                    Visibility::Hidden,
                ))
                .id(),
            built: false,
        });
    }
    let Some(stand_in) = slot.as_mut().filter(|s| !s.built) else {
        return;
    };
    // An NPC's look is hung dressed, by `entities::attach::build_scene_outfits`; the copy waits
    // for its parts.
    #[cfg(feature = "pfui")]
    if creatures.is_some_and(|c| c.npc_look(stand_in.display).is_some()) {
        stand_in.built = true;
        return;
    }
    // `None` while the display's model loads.
    let Some((parts, cards)) = creatures.and_then(|c| c.display_mirror(stand_in.display)) else {
        return;
    };
    #[cfg(feature = "pfui")]
    let mut fades = creatures
        .map(|c| c.display_fades(stand_in.display))
        .unwrap_or_default()
        .into_iter();
    commands.entity(stand_in.entity).with_children(|kids| {
        for part in parts {
            let _kid = kids.spawn((Transform::default(), Visibility::Inherited, part));
            #[cfg(feature = "pfui")]
            insert_fades(_kid, fades.next().flatten());
        }
        for card in cards {
            kids.spawn((Transform::default(), Visibility::Inherited, card));
        }
    });
    stand_in.built = true;
}

/// Give a stand-in's part its blend record, as a live unit's part carries one: a translucent copy
/// draws through it ([`fade_twins`]).
#[cfg(feature = "pfui")]
pub(crate) fn insert_fades(
    mut kid: EntityCommands,
    fades: Option<benilla_world::model_fade::FadeMaterials>,
) {
    if let Some(fades) = fades {
        kid.insert(fades);
    }
}

/// Keep a booth's item stand-in on the item its subject names: the record is asked once while it
/// is not cached (`Item::Data::WarmCache`), and the stand-in stays empty until the record and its
/// model have loaded, so the pane shows nothing until then.
/// Deviation: the item's glow (its display's `ItemVisuals`, else the `itemVisualID` given), which
/// the DLL draws, is not drawn on the pane.
#[cfg(feature = "pfui")]
fn sync_item_stand_in(
    commands: &mut Commands,
    slot: &mut Option<ItemStandIn>,
    want: Option<benilla_ui::widget::PaneItem>,
    items: &mut PaneItems,
    world: &PaneWorld,
) {
    if slot.as_ref().map(|s| s.item) != want {
        if let Some(old) = slot.take() {
            commands.entity(old.entity).despawn();
        }
        *slot = want.map(|item| ItemStandIn {
            item,
            // Hidden: the booth draws its own copies.
            entity: commands
                .spawn((Transform::default(), Visibility::Hidden))
                .id(),
            anchors: None,
        });
    }
    let Some(stand_in) = slot.as_mut().filter(|s| s.anchors.is_none()) else {
        return;
    };
    let (Some(records), Some(models), Some(assets)) = (
        items.records.as_deref(),
        items.models.as_deref_mut(),
        items.assets.as_deref(),
    ) else {
        return;
    };
    let ask = match items.net.as_deref() {
        Some(net) => crate::query_cache::Ask::New(net),
        None => crate::query_cache::Ask::Read,
    };
    let Some(record) = records.template(stand_in.item.entry, 0, ask) else {
        return;
    };
    let me = world
        .me
        .single()
        .ok()
        .and_then(|e| world.stores.get(e).ok());
    let race = me.and_then(|s| s.0.unit_race()).unwrap_or(0);
    let sex = me.and_then(|s| s.0.unit_gender()).unwrap_or(0);
    let Some(mirror) = crate::entities::item_mirror(
        models,
        record.display_info_id,
        record.inventory_type,
        race,
        sex,
        assets,
    ) else {
        return;
    };
    commands.entity(stand_in.entity).with_children(|kids| {
        for part in mirror.parts {
            kids.spawn((Transform::default(), Visibility::Inherited, part));
        }
        for card in mirror.cards {
            kids.spawn((Transform::default(), Visibility::Inherited, card));
        }
    });
    stand_in.anchors = Some(mirror.anchors);
}

/// Where a copy's look comes from.
enum Source<'a> {
    /// A unit or stand-in entity whose dressed look is mirrored.
    Mirror(Entity),
    /// An assembly of a look nobody in the world wears: the dressing room's (`DressUpModel` on the
    /// player), or a scene actor's outfit.
    Assembled(&'a DressUpBake),
}

/// The look a subject's copy is built from; `None` for a GUID the client holds no unit for, or a
/// model still loading.
fn resolve<'a>(
    world: &'a PaneWorld,
    subject: Subject,
    kind: FrameKind,
    me: Option<Entity>,
    pane: &PaneBooth,
) -> Option<Source<'a>> {
    match subject {
        Subject::Unit(guid) => {
            let unit = *world.index.0.get(&guid)?;
            // The dressing room on the player wears the room's try-ons, an assembly of the
            // player's own look, not a mirror of the player.
            if kind == FrameKind::DressUpModel && Some(unit) == me {
                return (!world.bake.parts.is_empty()).then_some(Source::Assembled(&world.bake));
            }
            Some(Source::Mirror(unit))
        }
        Subject::Display(display) => pane
            .stand_in
            .as_ref()
            .filter(|s| s.display == display && s.built)
            .map(|s| Source::Mirror(s.entity)),
        #[cfg(feature = "pfui")]
        Subject::Item(item) => pane
            .item_stand_in
            .as_ref()
            .filter(|s| s.item == item && s.anchors.is_some())
            .map(|s| Source::Mirror(s.entity)),
    }
}

/// The look key of `source`.
fn look_key(world: &PaneWorld, source: &Source) -> Look {
    match source {
        Source::Mirror(unit) => {
            let (parts, riders, billboards, effects) = world.look.collect(*unit);
            let (dress, rev) = world.look.snapshot_inputs(*unit);
            Look::Mirror(SnapKey::build(
                *unit,
                &parts,
                &riders,
                &billboards,
                &effects,
                dress,
                rev,
            ))
        }
        Source::Assembled(bake) => Look::Assembled(bake.revision),
    }
}

/// Spawn `source`'s copy into the booth; `None`, touching nothing, while its display or a
/// material is not ready, so it retries next frame.
fn build(
    commands: &mut Commands,
    render: &mut PaneRender,
    booth: &mut Booth,
    pane: &mut PaneBooth,
    world: &PaneWorld,
    source: &Source,
    scene: Option<PaneScene>,
    instance: BoothInstance,
) -> Option<PortraitAnchors> {
    let mut kit = CopyKit {
        palettes: &mut render.palettes,
        lights: &mut render.lights,
        mats: &mut render.mats,
        anim_data: render.anim_data.as_deref().map(|a| &a.0),
    };
    let root = booth.root;
    // An item's framing is its own file's: it has no creature display to read it from.
    #[cfg(feature = "pfui")]
    let framing = pane.item_stand_in.as_ref().and_then(|s| {
        matches!(source, Source::Mirror(u) if *u == s.entity)
            .then(|| s.anchors.clone())
            .flatten()
    });
    #[cfg(not(feature = "pfui"))]
    let framing = None;
    let (anchors, turn) = build_into(
        commands, &mut kit, booth, root, &pane.key, world, source, scene, instance, framing,
    )?;
    pane.turn = turn;
    Some(anchors)
}

/// The attachment points of `source`'s model: its display's, or none for a copy with no display
/// (an item's).
#[cfg(feature = "pfui")]
fn copy_points(world: &PaneWorld, source: &Source) -> Vec<benilla_assets::ModelAttachment> {
    let display = match source {
        Source::Mirror(unit) => world
            .nets
            .get(*unit)
            .ok()
            .and_then(|n| n.display_id)
            .or_else(|| world.look.stand_in_display(*unit)),
        Source::Assembled(bake) => (bake.display_id != 0).then_some(bake.display_id),
    };
    display
        .zip(world.creatures.as_deref())
        .map(|(d, c)| c.display_attachments(d).to_vec())
        .unwrap_or_default()
}

/// What a copy's build spends: the palette slots, the light pool, the material store and the
/// animation catalog.
pub(super) struct CopyKit<'a, 'w> {
    pub(super) palettes: &'a mut benilla_world::rig_palette::RigPalettes,
    pub(super) lights: &'a mut PaneLights<'w>,
    pub(super) mats: &'a mut Assets<WowModelMaterial>,
    pub(super) anim_data: Option<&'a benilla_formats::AnimDataCatalog>,
}

/// [`build`] onto any `root` of the booth: a pane's own, or one actor's of a scene. Returns the
/// anchors and the idle the spawn plays.
#[allow(clippy::too_many_arguments)]
fn build_into(
    commands: &mut Commands,
    render: &mut CopyKit,
    booth: &mut Booth,
    root: Entity,
    key: &str,
    world: &PaneWorld,
    source: &Source,
    scene: Option<PaneScene>,
    instance: BoothInstance,
    framing: Option<PortraitAnchors>,
) -> Option<(PortraitAnchors, Turn)> {
    let creatures = world.creatures.as_deref();
    let mut relight = |m: &Handle<WowModelMaterial>, ok: &mut bool| {
        render
            .lights
            .twin(scene, m, render.mats)
            .unwrap_or_else(|| {
                *ok = false;
                m.clone()
            })
    };
    let mut ok = true;
    let (display_id, parts, riders, billboards, effects, grip) = match source {
        Source::Mirror(unit) => {
            let (parts, riders, billboards, effects) = world.look.collect(*unit);
            if parts.is_empty() {
                return None; // the unit's model has not attached
            }
            let display_id = world
                .nets
                .get(*unit)
                .ok()
                .and_then(|n| n.display_id)
                .or_else(|| world.look.stand_in_display(*unit));
            let grip = hand_grip(&riders, &billboards, &effects);
            log_bake(key, "pane", &parts, &riders, &billboards, &effects);
            // A translucent copy draws each batch through its world part's blend twin, as a
            // stealthed unit does; an opaque one needs none.
            let (part_fades, rider_fades) = match instance.feathering() {
                true => world.look.collect_fades(*unit),
                false => (Vec::new(), Vec::new()),
            };
            let booth_parts: Vec<BoothPart> = parts
                .iter()
                .enumerate()
                .map(|(i, p)| BoothPart {
                    skinned: p.skinned_mesh.clone(),
                    static_mesh: p.static_mesh.clone(),
                    material: relight(&p.material, &mut ok),
                    alpha_anim: None,
                    twins: fade_twins(part_fades.get(i).copied().flatten(), &mut relight, &mut ok),
                    mat_anim: false,
                })
                .collect();
            let booth_riders: Vec<BoothRider> = riders
                .iter()
                .enumerate()
                .map(|(i, r)| BoothRider {
                    mesh: r.static_mesh.clone(),
                    material: relight(&r.material, &mut ok),
                    bone: r.bone,
                    offset: r.offset,
                    twins: fade_twins(rider_fades.get(i).copied().flatten(), &mut relight, &mut ok),
                    mat_anim: false,
                })
                .collect();
            let booth_billboards: Vec<BoothBillboardSpec> = billboards
                .iter()
                .map(|b| BoothBillboardSpec {
                    mesh: b.mesh.clone(),
                    material: relight(&b.material, &mut ok),
                    bone: b.bone,
                    offset: b.seat.offset(),
                    kind: b.kind,
                    twins: BoothTwins::default(),
                    mat_anim: false,
                })
                .collect();
            let booth_effects: Vec<BoothEffects> = effects
                .iter()
                .map(|fx| BoothEffects {
                    bone: fx.bone,
                    offset: fx.offset,
                    emitters: fx.emitters.clone(),
                    rig: fx.rig.clone(),
                })
                .collect();
            (
                display_id,
                booth_parts,
                booth_riders,
                booth_billboards,
                booth_effects,
                grip,
            )
        }
        Source::Assembled(bake) => {
            let booth_parts: Vec<BoothPart> = bake
                .parts
                .iter()
                .map(|p| BoothPart {
                    skinned: p.skinned_mesh.clone(),
                    static_mesh: p.static_mesh.clone(),
                    material: relight(&p.material, &mut ok),
                    alpha_anim: None,
                    twins: BoothTwins::default(),
                    mat_anim: false,
                })
                .collect();
            let booth_riders: Vec<BoothRider> = bake
                .riders
                .iter()
                .map(|r| BoothRider {
                    mesh: r.mesh.clone(),
                    material: relight(&r.material, &mut ok),
                    bone: r.bone,
                    offset: r.offset,
                    twins: BoothTwins::default(),
                    mat_anim: false,
                })
                .collect();
            let booth_billboards: Vec<BoothBillboardSpec> = bake
                .billboards
                .iter()
                .map(|b| BoothBillboardSpec {
                    mesh: b.mesh.clone(),
                    material: relight(&b.material, &mut ok),
                    bone: b.bone,
                    offset: b.offset,
                    kind: b.kind,
                    twins: BoothTwins::default(),
                    mat_anim: false,
                })
                .collect();
            let booth_effects: Vec<BoothEffects> = bake
                .effects
                .iter()
                .map(|fx| BoothEffects {
                    bone: fx.bone,
                    offset: fx.offset,
                    emitters: fx.emitters.clone(),
                    rig: fx.rig.clone(),
                })
                .collect();
            (
                // 0 is no display: an empty bake.
                (bake.display_id != 0).then_some(bake.display_id),
                booth_parts,
                booth_riders,
                booth_billboards,
                booth_effects,
                bake.grip,
            )
        }
    };
    // Anchors and materials before any teardown: a still-loading display or a twin on the world
    // light would latch wrong.
    let anchors = match framing {
        Some(anchors) => anchors,
        None => booth_anchors(creatures, display_id)?,
    };
    if !ok {
        booth.wake = booth.wake.max(BOOTH_SETTLE_FRAMES);
        return None;
    }
    let rig = creatures
        .zip(display_id)
        .and_then(|(c, d)| c.display_rig(d));
    commands.entity(root).despawn_related::<Children>();
    let mut booth_rig = spawn_booth_model(
        commands,
        render.palettes,
        root,
        booth.layer.clone(),
        &parts,
        &riders,
        rig.as_ref().and_then(|r| {
            r.inverse_bindposes
                .as_ref()
                .map(|ibp| (r.skeleton, ibp, r.animations))
        }),
        render.anim_data,
        // The copy animates: the reference's pane renders live.
        BoothMotion::Loop,
        grip,
        &billboards,
        instance,
    );
    // The worn items' effects, a live pane's alone.
    spawn_booth_effects(
        commands,
        &mut booth_rig,
        &booth.layer,
        render.lights.buffer(scene).as_ref(),
        &effects,
        instance,
    );
    // The spawn plays the idle the load arms, Stand variation 0 (`0x70ebd0`); the engine's first
    // arm blends from it.
    let turn = Turn {
        playing: rig.as_ref().and_then(|r| r.animations).and_then(|a| {
            let stand = render
                .anim_data
                .map_or(ANIM_STAND, |d| a.resolve(ANIM_STAND, d).id);
            a.find(stand).map(|c| c.node)
        }),
        ..Turn::default()
    };
    booth.live = true;
    booth.rigged = booth_rig.rigged();
    booth_rig.finish(commands);
    booth.parked = false;
    wake_booth(
        booth,
        render.mats,
        parts
            .iter()
            .map(|p| &p.material)
            .chain(riders.iter().map(|r| &r.material))
            .chain(billboards.iter().map(|b| &b.material)),
    );
    Some((anchors, turn))
}

/// A mirrored batch's twins from its world part's material record: the blend twin under the
/// booth's light, and the depth prime as the world built it.
fn fade_twins(
    fade: Option<&benilla_world::model_fade::FadeMaterials>,
    relight: &mut impl FnMut(&Handle<WowModelMaterial>, &mut bool) -> Handle<WowModelMaterial>,
    ok: &mut bool,
) -> BoothTwins {
    fade.map_or_else(BoothTwins::default, |f| BoothTwins {
        blend: Some(relight(&f.blend, ok)),
        zfill: f.zfill.clone(),
    })
}

/// Pose a pane's root and aim its camera at `view`, unless they hold it. The aim goes in as a
/// command, so a camera spawned through `Commands` this pass takes it with its spawn and the pane's
/// first frame composites an aimed view; `try_insert` leaves a camera already despawned alone.
fn place(commands: &mut Commands, pane: &mut PaneBooth, booth: &mut Booth, view: BodyView) {
    if pane.view.as_ref() == Some(&view) {
        return;
    }
    commands.entity(booth.root).insert(view.root);
    commands
        .entity(pane.camera)
        .try_insert((view.camera, view.bevy_projection()));
    booth.wake = booth.wake.max(BOOTH_SETTLE_FRAMES);
    pane.view = Some(view);
}

/// The composite: each drawn pane's target at the pane's rect, premultiplied, at the frame's own
/// alpha (`0x76d120`).
pub(super) fn compose_panes(
    state: Res<PaneBooths>,
    requests: Res<PaneRequests>,
    booths: Res<Booths>,
    mut quads: ResMut<UiQuads>,
) {
    quads
        .overlays
        .extend(pane_quads(&state, &requests, &booths));
}

/// [`compose_panes`]'s pure half.
fn pane_quads(state: &PaneBooths, requests: &PaneRequests, booths: &Booths) -> Vec<UiQuad> {
    state
        .drawn
        .iter()
        .filter_map(|h| {
            let req = requests.get(state.session, *h)?;
            let booth = booths.0.get(&state.panes.get(h)?.key)?;
            let quad = UiQuad {
                rect: req.rect,
                z_key: req.z_key,
                texture: Some(booth.target.clone()),
                color: [1.0, 1.0, 1.0, req.alpha],
                // A render target is premultiplied.
                premultiplied: true,
                clip: req.clip,
                ..default()
            };
            Some(crate::ui_pass::round::pane_quads(quad, req.round))
        })
        .flatten()
        .collect()
}

impl PaneBooths {
    /// The booth key of the pane the global `name` names, for the dump instrument.
    pub(super) fn key_named(&self, name: &str) -> Option<&str> {
        self.panes
            .values()
            .find(|p| p.name.as_deref() == Some(name))
            .map(|p| p.key.as_str())
    }

    /// The target the pane `h` draws, while its booth stands.
    #[cfg(test)]
    pub(crate) fn target(&self, h: FrameHandle, booths: &Booths) -> Option<Handle<Image>> {
        Some(booths.0.get(&self.panes.get(&h)?.key)?.target.clone())
    }
}

#[cfg(feature = "pfui")]
#[path = "scenes.rs"]
pub(super) mod scenes;

#[cfg(feature = "pfui")]
#[path = "pane_kits.rs"]
pub(super) mod kits;

#[cfg(test)]
#[path = "panes_tests.rs"]
mod tests;
