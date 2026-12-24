//! A character pane's own state, the `CGCharacterModelBase` members over a `Model`'s: the subject
//! its copy is built from, the turn latch, and the copy the host builds.

/// The `CGCharacterModelBase` members a character pane adds to a `Model` (`0x505680` zeroes all of
/// them): the subject its copy is built from, the turn latch and deadline, and the copy itself.
/// The copy is a duplicate of the subject's model (`0x5059a0` through `0x707400`) that the host
/// builds and draws; the engine keeps what Lua and the paint decide about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharacterPane {
    /// `+0x3e0`/`+0x3e4`: the GUID `SetUnit` resolved and stored (`0x505b50`); 0 for none.
    pub guid: u64,
    /// `+0x3f0`: a creature display shown in place of a unit (`0x505cb0`, the stable's); 0 for
    /// none. Storing a GUID zeroes it (`0x505b70`), and storing it zeroes the GUID (`0x505cc1`).
    pub display: u32,
    /// `+0x3e8`: a `SetRotation` came since the last paint (`0x505c28`); every paint clears it
    /// (`0x505ca3`).
    pub turn_latch: bool,
    /// `+0x3ec`: the turn's deadline on the millisecond clock, `now + 100` per rotation
    /// (`0x505c37`), 0 after the paint's return to Stand (`0x505c9d`).
    pub turn_deadline_ms: u64,
    /// Builds asked of the host, one per call of the builders `0x5059a0`/`0x505a70` on a visible
    /// pane: `SetUnit` and `RefreshUnit` (`0x505b99`), `SetPetStablePaperdoll` (`0x505cd7`) and
    /// the show hook (`0x505d3c`, `0x505d56`).
    pub builds: u64,
    /// The last request the host answered or a later `SetModel`/`ClearModel` overtook: the
    /// reference builds synchronously, so a file or a clear after a `SetUnit` wins.
    pub answered: u64,
    /// The copy at `+0x318` and what its key bone plays: `None` until the host builds one, and
    /// again after the hide hook drops it (`0x505ce7`).
    pub copy: Option<PaneCopy>,
    /// Arms ever made on this pane's copies, so the host plays each once ([`PaneArm::serial`]).
    pub arms: u64,
    /// The last arm made while a copy is on its way: the reference builds inside `SetUnit` and the
    /// show hook, so an arm in the same chunk lands on the new copy, after its Stand.
    pub queued: Option<QueuedArm>,
    /// The camera the copy draws through (`+0x31c`): every build's ready hook installs the pane's
    /// own, and `SetCamera` on a resident copy a raw one.
    pub camera: CopyCamera,
    /// The last `SetCamera` made while a copy is on its way, installed on it after its ready hook,
    /// as the reference's synchronous build orders them.
    pub queued_camera: Option<CopyCamera>,
    /// ClassicAPI's `SetKeepModelOnHide(true)` (`model/KeepOnHide.cpp`): the hide keeps the
    /// copy, and the show builds none while one stands. Off by default, 1.12's behaviour.
    #[cfg(feature = "pfui")]
    pub keep_on_hide: bool,
    /// ClassicAPI's `SetPortraitZoom` and `SetCamDistanceScale` (`model/Camera.cpp`), applied to
    /// the pane's own camera.
    #[cfg(feature = "pfui")]
    pub zoom: PaneZoom,
    /// ClassicAPI's `SetAnimation` / `FreezeAnimation` (`model/Animation.cpp`): the animation the
    /// copy rests on in place of Stand, until the pane builds a new model.
    #[cfg(feature = "pfui")]
    pub rest: Option<PaneRest>,
    /// ClassicAPI's `SetDoBlend`: the rest's arm blends from the pose it replaces.
    #[cfg(feature = "pfui")]
    pub do_blend: bool,
    /// The animation ids the copy of build `.0` owns (its AnimationLookup rows), as the host read
    /// them once the copy's model loaded; ClassicAPI's `HasAnimation` reads them.
    #[cfg(feature = "pfui")]
    pub owned: Option<(u64, Vec<u16>)>,
    /// ClassicAPI's `SetItem` (`model/ItemDisplay.cpp`): the pane shows one item's own model in
    /// place of a unit or a display; storing either clears it.
    #[cfg(feature = "pfui")]
    pub item: Option<PaneItem>,
    /// ClassicAPI's `ApplySpellVisualKit` (`model/VisualKit.cpp`): the kits on the copy, oldest
    /// first; their effects are children of the model, so a new model drops them.
    #[cfg(feature = "pfui")]
    pub kits: Vec<PaneKit>,
    /// Kits ever applied to this pane, so the host tells each apply from the next.
    #[cfg(feature = "pfui")]
    pub kit_serial: u64,
}

/// One `ApplySpellVisualKit` call on a pane's model ([`CharacterPane::kits`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PaneKit {
    /// The `SpellVisualKit` id.
    pub id: u32,
    /// The effects play their sequence once and stop; else they last until the model goes.
    pub one_shot: bool,
    /// Its place among the pane's applies.
    pub serial: u64,
}

/// The most kits a pane keeps; an apply past it drops the oldest.
///
/// Deviation: the DLL keeps every lasting effect until the model goes; a pane here keeps the
/// newest 64 applies, so a script that re-applies a kit each frame does not grow without bound.
#[cfg(feature = "pfui")]
pub const PANE_KITS_MAX: usize = 64;

/// A pane's resting animation ([`CharacterPane::rest`]): 4.3.4's `m_sequence` and
/// `m_sequenceVariation` in place of Stand, with ClassicAPI's freeze.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneRest {
    pub anim_id: u32,
    /// The variation to play; −1 rolls one.
    pub variation: i32,
    /// `FreezeAnimation`: held at `frame_ms` at speed 0, never ending.
    pub frozen: bool,
    pub frame_ms: u32,
    /// Set since the last arm: the next paint arms it even when it already plays, so a call with
    /// the animation that plays still starts or ends a freeze.
    pub pending: bool,
    /// The serial of the arm that played it last ([`PaneArm::serial`]), 0 for none.
    pub serial: u64,
}

/// An item a pane shows (ClassicAPI's `SetItem`): its entry, and the `ItemVisuals` id its model
/// glows with when the display names none of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PaneItem {
    pub entry: u32,
    pub visual: u32,
}

/// How the host plays one arm of a pane's copy beyond [`PaneArm`]: the rest's variation and
/// freeze, for the arm whose serial it names ([`CharacterPane::hold`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PaneHold {
    /// The arm it applies to; 0 for none.
    pub serial: u64,
    /// The variation to play; −1 rolls one.
    pub variation: i32,
    /// Played at speed 0 from the arm's offset, never ending.
    pub frozen: bool,
}

/// ClassicAPI's two steps after the pane camera's install (4.3.4's `ConfigureCamera`): the eye,
/// target and fov moved toward the model's portrait camera by `portrait`, then the eye's distance
/// from the target scaled by `distance`. The defaults leave 1.12's camera untouched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneZoom {
    pub portrait: f32,
    pub distance: f32,
}

impl Default for PaneZoom {
    fn default() -> Self {
        Self {
            portrait: 0.0,
            distance: 1.0,
        }
    }
}

/// What a character pane's copy is drawn through ([`CharacterPane::camera`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopyCamera {
    /// The ready hook's (`0x505b30` → `0x505890`): a frozen copy of raw camera 1, else the fixed
    /// camera. Every build installs it, over any index `SetCamera` left pending (`0x50589c`).
    #[default]
    Pane,
    /// `SetCamera(n)`'s raw camera `n`, live (`0x76cec0` → `0x713590`); at or past the copy's
    /// camera count, none, the orthographic leg. Held unsigned, as the bound's `jae` compares
    /// (`0x76ceeb`), so a negative `n` is past the count.
    Raw(u32),
}

/// An arm held for the copy on its way ([`CharacterPane::queued`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueuedArm {
    pub anim_id: u16,
    pub blend: bool,
    pub offset_ms: u32,
}

/// A character pane's model copy, as the host built it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneCopy {
    /// The [`CharacterPane::builds`] request it answers.
    pub build: u64,
    /// What key bone 0 plays (`[bone + 0xf8]`, read by `0x712090(−1)`).
    pub arm: PaneArm,
}

/// One `0x7121a0(−1, id, −1, 0, 1.0, blend, 1)` arm on a character copy: a whole-body arm with a
/// frequency-weighted variation roll, which the host plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneArm {
    /// The `AnimationData.dbc` id.
    pub anim_id: u16,
    /// Its place among the pane's arms; the host plays an arm whose serial it has not seen.
    pub serial: u64,
    /// Cross-faded from the pose it replaces: every arm the pane makes (`0x505a2f`, `0x505c23`,
    /// `0x505c98`, `0x5062e4`), but not `SetSequence`'s (`0x76cf60` pushes blend 0).
    pub blend: bool,
    /// Where the track starts, ms in: `SetSequenceTime`'s offset, 0 for every other arm.
    pub offset_ms: u32,
}

/// The ids the character panes arm, from the client's name table (`0x8686a8`).
pub const ANIM_STAND: u16 = 0;
pub const ANIM_SHUFFLE_LEFT: u16 = 11;
pub const ANIM_SHUFFLE_RIGHT: u16 = 12;

/// How long one `SetRotation` holds its shuffle: `[+0x3ec] = clock() + 100` ms (`0x505c32`).
pub const TURN_HOLD_MS: u64 = 100;

impl CharacterPane {
    /// The subject a build reads: a stored GUID, else a stored display; `None` builds nothing
    /// (`0x505d1d`, `0x505d51`).
    pub fn has_subject(&self) -> bool {
        #[cfg(feature = "pfui")]
        if self.item.is_some() {
            return true;
        }
        self.guid != 0 || self.display != 0
    }

    /// The item the pane shows in place of a unit or a display (ClassicAPI's `SetItem`).
    pub fn pane_item(&self) -> Option<PaneItem> {
        #[cfg(feature = "pfui")]
        {
            self.item
        }
        #[cfg(not(feature = "pfui"))]
        {
            None
        }
    }

    /// Ask the host for a fresh copy of the subject, as a builder call on a visible pane does. A
    /// pane with no subject asks nothing: the lookup of GUID 0 finds no unit (`0x505b8d`), and the
    /// old copy stays. A new build is a new copy: what was held for the one it replaces (an arm,
    /// a `SetCamera`) is dropped, since the new copy arrives with Stand (`0x505a2f`) and the
    /// pane's own camera (`0x505b30` → `0x50589c`).
    pub fn request_build(&mut self) {
        if self.has_subject() {
            self.builds += 1;
            self.queued = None;
            self.queued_camera = None;
            self.drop_rest();
        }
    }

    /// The pane's model is replaced or dropped (ClassicAPI's `SetModelInstance` hook): its resting
    /// animation and its kits' effects go with it.
    fn drop_rest(&mut self) {
        #[cfg(feature = "pfui")]
        {
            self.rest = None;
            self.kits.clear();
        }
    }

    /// ClassicAPI's `ApplySpellVisualKit` on the pane's model: false, keeping nothing, with no
    /// model (`Pane::Model` null: no copy stands and none is on its way).
    #[cfg(feature = "pfui")]
    pub fn apply_kit(&mut self, id: u32, one_shot: bool) -> bool {
        if self.copy.is_none() && !self.pending() {
            return false;
        }
        if self.kits.len() >= PANE_KITS_MAX {
            self.kits.remove(0);
        }
        self.kit_serial += 1;
        self.kits.push(PaneKit {
            id,
            one_shot,
            serial: self.kit_serial,
        });
        true
    }

    /// The kits on the copy ([`Self::kits`]); none outside the layer.
    pub fn pane_kits(&self) -> &[PaneKit] {
        #[cfg(feature = "pfui")]
        {
            &self.kits
        }
        #[cfg(not(feature = "pfui"))]
        {
            &[]
        }
    }

    /// The rest's arm, for the host ([`PaneHold`]); none outside the layer.
    pub fn hold(&self) -> PaneHold {
        #[cfg(feature = "pfui")]
        if let Some(r) = self.rest.filter(|r| r.serial != 0) {
            return PaneHold {
                serial: r.serial,
                variation: r.variation,
                frozen: r.frozen,
            };
        }
        PaneHold::default()
    }

    /// ClassicAPI's `HasRestingAnimation`: a rest other than Stand, which a turn does not shuffle
    /// over.
    fn resting(&self) -> bool {
        #[cfg(feature = "pfui")]
        {
            self.rest.is_some_and(|r| r.anim_id != 0)
        }
        #[cfg(not(feature = "pfui"))]
        {
            false
        }
    }

    /// A build is asked and not yet answered.
    pub fn pending(&self) -> bool {
        self.builds > self.answered
    }

    /// The host built the copy for request `build`: the copy goes to `+0x318` with Stand armed on
    /// it (`0x505a2f`), then whatever was armed while it was on its way. A stale answer, for a
    /// request a later one replaced or a file overtook, is dropped, and so is a second answer.
    pub fn copy_built(&mut self, build: u64) -> bool {
        if build != self.builds || build <= self.answered {
            return false;
        }
        self.answered = build;
        self.arms += 1;
        self.copy = Some(PaneCopy {
            build,
            arm: PaneArm {
                anim_id: ANIM_STAND,
                serial: self.arms,
                blend: true,
                offset_ms: 0,
            },
        });
        if let Some(q) = self.queued.take() {
            self.arm(q.anim_id, q.blend, q.offset_ms);
        }
        self.camera = self.queued_camera.take().unwrap_or(CopyCamera::Pane);
        true
    }

    /// The host found no unit for request `build`: the lookup at the call (`0x505b8d`,
    /// `0x505d30`) found none, so nothing was built, the old copy stays, and nothing builds until
    /// the next request.
    pub fn copy_missed(&mut self, build: u64) {
        if build == self.builds && build > self.answered {
            self.answered = build;
            self.queued = None;
            // With no build, a `SetCamera` after the call reached the copy that stays.
            if let Some(camera) = self.queued_camera.take().filter(|_| self.copy.is_some()) {
                self.camera = camera;
            }
        }
    }

    /// `+0x318` was released or taken by a file: the copy is gone, and the request in flight with
    /// it.
    pub(super) fn overtake(&mut self) {
        self.copy = None;
        self.answered = self.builds;
        self.queued = None;
        self.queued_camera = None;
        self.drop_rest();
    }

    /// `SetCamera(idx)` on the copy (`0x76cec0` with the model resident): installed on the copy
    /// that stands, or held for the copy on its way. False with neither: `+0x318` is empty, so
    /// the call only stores the index, which the next build's ready hook overwrites.
    pub fn set_camera(&mut self, idx: i32) -> bool {
        let camera = CopyCamera::Raw(idx as u32);
        if self.pending() {
            self.queued_camera = Some(camera);
        } else if self.copy.is_some() {
            self.camera = camera;
        } else {
            return false;
        }
        true
    }

    /// The pane camera's zoom ([`PaneZoom`]); the defaults outside the layer.
    pub fn pane_zoom(&self) -> PaneZoom {
        #[cfg(feature = "pfui")]
        {
            self.zoom
        }
        #[cfg(not(feature = "pfui"))]
        {
            PaneZoom::default()
        }
    }

    /// The camera the copy at `+0x318` draws through: a copy on its way first, the one queued
    /// for it else the pane's own it arrives with.
    pub fn view_camera(&self) -> CopyCamera {
        if self.pending() {
            return self.queued_camera.unwrap_or(CopyCamera::Pane);
        }
        self.camera
    }

    /// What key bone 0 of the copy plays (`0x712090(−1)`): a copy on its way first, its queued arm
    /// else the Stand it arrives with; `None` with no copy.
    pub fn key_bone(&self) -> Option<u16> {
        if self.pending() {
            return Some(self.queued.map_or(ANIM_STAND, |q| q.anim_id));
        }
        self.copy.map(|c| c.arm.anim_id)
    }

    /// Arm `anim_id` on the copy's key bone (`0x7121a0`), or hold it for the copy on its way;
    /// nothing with neither (`0x76cf50` reads `+0x318`).
    pub fn arm(&mut self, anim_id: u16, blend: bool, offset_ms: u32) {
        if self.pending() {
            self.queued = Some(QueuedArm {
                anim_id,
                blend,
                offset_ms,
            });
            return;
        }
        let Some(copy) = &mut self.copy else {
            return;
        };
        self.arms += 1;
        copy.arm = PaneArm {
            anim_id,
            serial: self.arms,
            blend,
            offset_ms,
        };
    }

    /// The copy's completion callback (`0x5062a0`) for the arm `serial` of copy `build`: a
    /// whole-body track arms Stand again (`0x5062aa`, `0x5062e4`). An arm a later one replaced is
    /// not a completion: only natural ends call back.
    pub fn finished(&mut self, build: u64, serial: u64) {
        if self
            .copy
            .is_some_and(|c| c.build == build && c.arm.serial == serial)
            && !self.pending()
        {
            self.arm(ANIM_STAND, true, 0);
        }
    }
}

/// The turn a character pane makes on whatever `+0x318` holds: its copy, a copy on its way, or a
/// file `SetModel` put there (`0x505bb0` and `0x505c50` read the slot, not its kind).
impl super::ModelState {
    /// What key bone 0 of `+0x318` plays (`0x712090(−1)`); `None` with the slot empty.
    fn key_bone(&self) -> Option<i32> {
        let c = self.character.as_ref()?;
        if c.pending() || c.copy.is_some() {
            return c.key_bone().map(i32::from);
        }
        self.path.as_ref()?;
        self.armed.map(|a| a.anim_id)
    }

    /// Arm key bone 0 of whatever `+0x318` holds or is about to: a copy takes the blend flag, a
    /// file its own arm ([`Self::arm`]). An id past the sequence table arms nothing (`0x712484`).
    pub fn arm_key_bone(
        &mut self,
        id: i32,
        ms: i64,
        blend: bool,
        facts: Option<&super::ModelFileFacts>,
    ) {
        self.sequence = id;
        if let Some(c) = self
            .character
            .as_mut()
            .filter(|c| c.pending() || c.copy.is_some())
        {
            if let Ok(id) = u16::try_from(id) {
                c.arm(id, blend, u32::try_from(ms).unwrap_or(0));
            }
            return;
        }
        self.arm(id, ms, facts);
    }

    /// `SetRotation`'s turn (`0x505bb0`) toward `angle` from the current facing: ShuffleRight when
    /// the facing is below it, ShuffleLeft above, else Stand (equal or NaN), unless key bone 0
    /// already plays that id; then, on every path, the latch and a deadline `now + 100`.
    pub fn rotate(&mut self, angle: f32, now_ms: u64, facts: Option<&super::ModelFileFacts>) {
        // A pane at rest on an animation other than Stand turns without a shuffle, and its paint
        // waits for no turn (`Model::Rotation`).
        if self.character.as_ref().is_none_or(CharacterPane::resting) {
            return;
        }
        let id = if self.facing < angle {
            ANIM_SHUFFLE_RIGHT
        } else if self.facing > angle {
            ANIM_SHUFFLE_LEFT
        } else {
            ANIM_STAND
        };
        if self.key_bone().is_some_and(|k| k != i32::from(id)) {
            self.arm_key_bone(i32::from(id), 0, true, facts);
        }
        if let Some(c) = &mut self.character {
            c.turn_latch = true;
            c.turn_deadline_ms = now_ms + TURN_HOLD_MS;
        }
    }

    /// The turn timer each paint runs (`0x505c50`): with no rotation since the last paint, the
    /// deadline passed (strictly, `0x505c70`) and anything but Stand on key bone 0, back to Stand
    /// and the deadline to 0. The latch clears on every path.
    pub fn turn_paint(&mut self, now_ms: u64, facts: Option<&super::ModelFileFacts>) {
        let Some(c) = &self.character else {
            return;
        };
        #[cfg(feature = "pfui")]
        if c.rest.is_some() {
            self.rest_paint(now_ms);
            return;
        }
        let due = !c.turn_latch && now_ms > c.turn_deadline_ms;
        if due && self.key_bone().is_some_and(|k| k != i32::from(ANIM_STAND)) {
            self.arm_key_bone(i32::from(ANIM_STAND), 0, true, facts);
            if let Some(c) = &mut self.character {
                c.turn_deadline_ms = 0;
            }
        }
        if let Some(c) = &mut self.character {
            c.turn_latch = false;
        }
    }

    /// ClassicAPI's `UpdateModel` for a pane with a rest, 4.3.4's `CGCharacterModelBase` paint:
    /// with no turn since the last paint, the deadline reached (or none) and a loaded copy, the
    /// rest is armed when it was just set or the key bone plays anything else (Stand after its
    /// end included, so it loops); the deadline goes to 0. The latch clears on every path.
    #[cfg(feature = "pfui")]
    fn rest_paint(&mut self, now_ms: u64) {
        let Some(c) = &mut self.character else {
            return;
        };
        if let Some(mut rest) = c.rest {
            let ready = !c.turn_latch
                && (c.turn_deadline_ms == 0 || now_ms >= c.turn_deadline_ms)
                && !c.pending()
                && c.copy.is_some();
            let plays = c.key_bone().map(u32::from);
            if ready && (rest.pending || plays != Some(rest.anim_id)) {
                // An id past the table plays nothing, and the key bone keeps what it had.
                if let Ok(id) = u16::try_from(rest.anim_id) {
                    let offset = if rest.frozen { rest.frame_ms } else { 0 };
                    c.arm(id, c.do_blend, offset);
                    rest.serial = c.arms;
                }
                rest.pending = false;
                c.rest = Some(rest);
                c.turn_deadline_ms = 0;
            }
        }
        c.turn_latch = false;
    }

    /// The hide hook (`0x505ce0`): slot 36 with null releases whatever `+0x318` holds, a file
    /// included (`0x505ce7`); the stored subject stays for the next show. A pane that keeps its
    /// model runs only the base hide (ClassicAPI's `Hide_h`).
    pub fn release_on_hide(&mut self) {
        if self.character.is_some() && !self.keeps_model() {
            self.clear_file();
        }
    }

    /// The show hook's build (`0x505d3c`) is due: always, unless the pane keeps its model and
    /// `+0x318` still holds one (ClassicAPI's `Show_h`).
    pub(crate) fn show_builds(&self) -> bool {
        !(self.keeps_model()
            && (self.path.is_some()
                || self
                    .character
                    .as_ref()
                    .is_some_and(|c| c.copy.is_some() || c.pending())))
    }

    /// The pane keeps its model through a hide (`SetKeepModelOnHide(true)`).
    pub fn keeps_model(&self) -> bool {
        #[cfg(feature = "pfui")]
        {
            self.character.as_ref().is_some_and(|c| c.keep_on_hide)
        }
        #[cfg(not(feature = "pfui"))]
        {
            false
        }
    }
}
