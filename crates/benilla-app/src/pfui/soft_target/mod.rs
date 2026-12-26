//! ClassicAPI's soft targeting (`target/SoftUnit.cpp`, `SoftInteract.cpp`, `Priority.cpp`): the
//! soft enemy, the soft friend and the soft interact object, picked from the priority candidate
//! list ([`priority`]) and fed to the VM's tokens and events
//! ([`benilla_ui::script::pfui_host::soft_targets`]).
//!
//! Every 100 ms (`TargetPriorityUpdateDelay`) the list is rebuilt from the units and GameObjects
//! around the player: a unit within bank 1's far range plus both combat reaches (16 yd dead), a
//! GameObject within 16 yd, never a unit the player possesses; each classified enemy (alive by
//! the tab predicate's dead test and `CanAttack`; outside a PvP context a PvP unit never, while
//! the player is not one), friend (friendly either way, selectable, assistable), critter (the
//! creature type's no-tab bit), boss, party and raid, PvP priority and combat lock, and interact
//! (the cursor over it would offer an interaction, the world classifier's own verdict), the
//! player's channel object (the fishing bobber) its own object. The picks follow ClassicAPI: each
//! side on when its CVar is 2 or 3 and its range above 0; with `SoftTargetMatchLocked` the target
//! stands in for its side, even with the side off; each frame a pick that left its class or its
//! range is dropped. The `any…` units are ClassicAPI's `GetAny`.
//!
//! The target's reason (`target/Reason.cpp`) is the VM's record
//! ([`benilla_ui::script::pfui_host::soft_targets::Why`]): each frame a loose target whose object
//! is gone is cleared, `SoftTargetForce` sets the soft unit as the hidden target after the picks,
//! and on a rebuild a loose target that left its soft role or its view expires. The picks also
//! give the engine its action targets: a spell press with no unit goes to the default spell
//! target ([`SoftView::cast_unit`], `SoftCast.cpp`), an attack with no unit to the action enemy
//! without selecting it ([`SoftView::action_enemy`], `SoftAttack.cpp`), and the player's spell
//! landing on the soft unit of its side sets it as the target for `AutoSpell`.
//!
//! The soft targets are drawn as ClassicAPI draws them: the icons ([`icon`] places them, the
//! layer's `soft_target_icons.lua` draws them), the soft circles ([`circle`],
//! `SoftTargetCircle.cpp`), the soft units' names (`SoftTargetName.cpp`, through the plate pass's
//! target rule), their nameplates undimmed (`NameplateDim.cpp`), the soft interact object's glow
//! while it is in reach (`SoftInteractHighlight.cpp`), and the tooltip
//! (`soft_target_tooltip.lua`, `SoftTargetTooltip.cpp`).
// Deviation: a select the driver makes (`SoftTargetForce`, the expiry's clear, `AutoSpell`) is
// queued for the host's call stream and lands on the next pass, where the DLL's setter runs
// inside the driver, because the selection's writers hold the attack seam; so a Force target
// follows its soft unit one frame late, and the frame-head re-force after a clear is this same
// pass. SoftCast takes the default spell target for the
// spell presses only, not for an item's use (`UseContainerItem`, `UseInventoryItem`, an item on
// the action bar), and the attack validator's nearest-enemy cycle labels its pick `Chosen`
// where the DLL stores `Attack` (both locked). With every soft side off only the target is
// gathered, which is all such a frame's picks read (the locked match).

mod circle;
mod icon;
pub(crate) mod priority;

use std::time::{Duration, Instant};

use benilla_protocol::messages::ObjectType;
use benilla_ui::script::pfui_host::soft_targets::{self, IconPlace, SoftPicks, Why};

/// The icon places and the floating-tooltip flag, from [`icon::place_icons`] to the next feed.
type IconHandoff = ([Option<IconPlace>; 3], bool);
use benilla_ui::script::UiScript;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::target::cursor_mode::{InteractReach, Reach};
use crate::target::relations::RelUnit;
use priority::{flag, Camera, Candidate, List, View, BANK};

/// `TargetPriorityUpdateDelay`.
const UPDATE_DELAY: Duration = Duration::from_millis(100);
const UNIT_FLAG_PLAYER_CONTROLLED: u32 = 0x8;
const UNIT_FLAG_PVP: u32 = 0x1000;
const UNIT_FLAG_POSSESSED: u32 = 0x0100_0000;
const UNIT_FLAG_NOT_SELECTABLE: u32 = 1 << 25;
const UNIT_FLAG_IN_COMBAT: u32 = 0x0008_0000;
const UNIT_FLAG_PET_IN_COMBAT: u32 = 0x0000_0800;
const PLAYER_FLAG_FFA_PVP: u32 = 0x80;
const PLAYER_FLAG_PVP_DESIRED: u32 = 0x200;
/// The creature template's BOSS_MOB bit (`0x612530`).
const CREATURE_TYPE_FLAG_BOSS: u32 = 0x4;
/// `Map.dbc`'s battleground instance type.
const MAP_INSTANCE_TYPE_BATTLEGROUND: u32 = 3;

/// What the feed leaves for the engine's readers, written by the feed and read later, all
/// through `Res`: whether the target is a loose one, for the highlight (a loose target's model is
/// not lit, `Reason.cpp`'s `SyncLight`), the frame's picks, for the spell press's default
/// target (`SoftCast.cpp`), and `ObjectSelectionCircle` for the circles. The icon places go the
/// other way: [`icon::place_icons`] leaves them here and the next feed hands them to the VM.
#[derive(Resource, Default)]
pub(crate) struct SoftView {
    loose: std::sync::atomic::AtomicBool,
    /// The circles' switches: bit 0 `ObjectSelectionCircle` off (the default is on), bits 1 and
    /// 2 `SoftTargetEnemy` and `SoftTargetFriend` on.
    circles: std::sync::atomic::AtomicU8,
    icons: std::sync::Mutex<Option<IconHandoff>>,
    /// The plate CVars, read by the feed for the plates' gates.
    rules: std::sync::Mutex<Option<crate::pfui::plate_rules::PlateRules>>,
    picks: std::sync::Mutex<Option<SoftPicks>>,
}

impl SoftView {
    /// The plates' gates judge by `rules`, as after a frame's feed.
    #[cfg(test)]
    pub(crate) fn seat_rules(&self, rules: crate::pfui::plate_rules::PlateRules) {
        *self.rules.lock().expect("the rules") = Some(rules);
    }

    pub(crate) fn get(&self) -> bool {
        self.loose.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// `AnyTarget` in place of the selection, for a pet action or an emote with no unit given
    /// (`target/AnyTargetFallback.cpp`): while the target is empty or loose, the soft enemy,
    /// else the soft friend, else, with no target only, the soft interact. `None` when that is
    /// the selection itself, which the caller's own fallback takes.
    pub(crate) fn any_target(&self, selection: Option<u64>) -> Option<u64> {
        let picks = (*self.picks.lock().ok()?)?;
        let any = match selection {
            Some(target) if !self.get() => Some(target),
            target => picks.enemy.or(picks.friend).or(if target.is_none() {
                picks.interact
            } else {
                target
            }),
        };
        any.filter(|unit| Some(*unit) != selection)
    }

    fn publish(&self, loose: bool, picks: Option<SoftPicks>) {
        self.loose
            .store(loose, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut held) = self.picks.lock() {
            *held = picks;
        }
    }

    /// `NameplateDim.cpp`'s answer for a plate: no dimming under a loose target or on a soft
    /// unit's own plate, as 3.80.2 dims only under a locked target and counts the soft units as
    /// selected.
    pub(crate) fn undims(&self, guid: u64) -> bool {
        self.get()
            || self
                .picks()
                .is_some_and(|p| [p.enemy, p.friend, p.interact].contains(&Some(guid)))
    }

    /// Whether the soft circles draw (`ObjectSelectionCircle`), and for which sides:
    /// `(any, enemy, friend)`.
    pub(crate) fn circle_switches(&self) -> (bool, bool, bool) {
        let bits = self.circles.load(std::sync::atomic::Ordering::Relaxed);
        (bits & 1 == 0, bits & 2 != 0, bits & 4 != 0)
    }

    /// The icon places and the interact object's floating tooltip, for the next feed.
    pub(crate) fn set_icons(&self, places: [Option<IconPlace>; 3], floats: bool) {
        if let Ok(mut held) = self.icons.lock() {
            *held = Some((places, floats));
        }
    }

    fn take_icons(&self) -> Option<IconHandoff> {
        self.icons.lock().ok()?.take()
    }

    /// The plate CVars as the feed last read them; `None` before the first feed.
    pub(crate) fn plate_rules(&self) -> Option<crate::pfui::plate_rules::PlateRules> {
        *self.rules.lock().ok()?
    }

    /// The frame's picks, as the feed published them.
    pub(crate) fn picks(&self) -> Option<SoftPicks> {
        *self.picks.lock().ok()?
    }

    /// How far a plate's unit stands above the others (`nameplate/Focus.h`): 4 the target, 3 the
    /// soft enemy, 2 the soft friend, 1 the soft interact unit, 0 any other.
    pub(crate) fn focus_rank(&self, guid: u64, target: Option<u64>) -> u8 {
        let unit = Some(guid);
        if unit == target {
            return 4;
        }
        self.picks().map_or(0, |p| {
            if unit == p.enemy {
                3
            } else if unit == p.friend {
                2
            } else {
                u8::from(unit == p.interact)
            }
        })
    }

    /// `GetAny(Enemy)` against the selection at the call: the action enemy an attack with no unit
    /// goes to (`SoftAttack.cpp`).
    pub(crate) fn action_enemy(&self, selection: Option<u64>) -> Option<u64> {
        let picks = (*self.picks.lock().ok()?)?;
        if selection == picks.target {
            picks.any_enemy
        } else {
            picks.enemy.or(selection)
        }
    }

    /// `SoftCast.cpp`'s `Pick`, 3.80.2's default spell target for a cast of `def` with no unit
    /// given: the side's any-unit, and when that is empty, or for a spell of neither side,
    /// `AnyTarget`; `None` when it is the selection, which the attempt takes itself. Judged
    /// against the selection at the call, as `GetAny` and `AnyTarget` are.
    pub(crate) fn cast_unit(
        &self,
        def: &benilla_formats::SpellDisplay,
        selection: Option<u64>,
    ) -> Option<u64> {
        let picks = (*self.picks.lock().ok()?)?;
        let loose = self.get();
        let any = |soft: Option<u64>, pick: Option<u64>| {
            if selection == picks.target {
                pick
            } else {
                soft.or(selection)
            }
        };
        let side = match hostility(def) {
            HARMFUL => any(picks.enemy, picks.any_enemy),
            HELPFUL => any(picks.friend, picks.any_friend),
            _ => None,
        };
        let any_target = || match selection {
            Some(t) if !loose => Some(t),
            t => picks
                .enemy
                .or(picks.friend)
                .or(if t.is_none() { picks.interact } else { t }),
        };
        side.or_else(any_target).filter(|u| Some(*u) != selection)
    }
}

/// The player's spells that went since the feed last ran, each with its first hit unit
/// (`SoftCast.cpp`'s `OnCastGo` reads `hits[0]`).
#[derive(Resource, Default)]
pub(crate) struct CastGoes(Vec<(u32, u64)>);

fn receive_go(
    In(event): In<benilla_protocol::SessionEvent>,
    me: Res<crate::net::SelfGuid>,
    mut goes: ResMut<CastGoes>,
) {
    if let benilla_protocol::SessionEvent::SpellGo {
        caster,
        spell_id,
        hits,
        ..
    } = event
    {
        if let (Some(&hit), true) = (hits.first(), me.0 == Some(caster) && caster != 0) {
            goes.0.push((spell_id, hit));
        }
    }
}

/// `GetSpellHostility`'s answers.
const HELPFUL: u8 = 1;
const HARMFUL: u8 = 2;

/// `GetSpellHostility 0x6ea280`, which SoftCast sides a spell by: the ally flag `0x100` is
/// helpful, the enemy flag `0x80` harmful, then an enemy implicit target in any effect's A or B
/// harmful (tables `0x6ea338`/`0x6ea378`), then an ally one helpful (tables `0x6ea3bc`/`0x6ea408`,
/// the same bytes; their first entry, the caster, only for an aura other than the dummy, 4);
/// else neither (0).
pub(crate) fn hostility(def: &benilla_formats::SpellDisplay) -> u8 {
    /// The ally table for implicit targets 1-62: 0 the caster's aura test, 1 helpful, 2 neither.
    const ALLY: [u8; 62] = [
        0, 2, 1, 1, 1, 2, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 2, 2, 2, 2, 2, 1, 2, 1, 1,
        1, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 2,
        1, 1,
    ];
    /// `SPELL_AURA_DUMMY`.
    const DUMMY: u32 = 4;
    if def.targets & 0x100 != 0 {
        return HELPFUL;
    }
    if def.is_harmful() {
        return HARMFUL;
    }
    for i in 0..3 {
        for target in [
            def.effect_implicit_target_a[i],
            def.effect_implicit_target_b[i],
        ] {
            let arm = target
                .checked_sub(1)
                .and_then(|t| ALLY.get(t as usize).copied())
                .unwrap_or(2);
            if arm == 1 || (arm == 0 && def.effect_apply_aura[i] != DUMMY) {
                return HELPFUL;
            }
        }
    }
    0
}

/// How often `SetSelection` was asked for the guid it already holds (its dedup, `0x493617`):
/// ClassicAPI raises a loose target's reason there (`Reason.cpp`'s `Select_h`). Counted by the
/// setter and read by the feed, both through `Res`.
#[derive(Resource, Default)]
pub(crate) struct Reselects(std::sync::atomic::AtomicU32);

impl Reselects {
    pub(crate) fn count(&self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    fn get(&self) -> u32 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// The feed's set, for a reader of the same poses to order behind.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct SoftTargetFeed;

pub(super) fn register(app: &mut App) {
    app.init_resource::<SoftView>();
    app.init_resource::<CastGoes>();
    {
        use crate::net::NetHandlerApp;
        app.net_handler(benilla_protocol::SessionEventKind::SpellGo, receive_go);
    }
    app.init_resource::<Reselects>();
    app.add_systems(
        Update,
        feed.in_set(super::InputSnapshots)
            .in_set(SoftTargetFeed)
            .run_if(crate::ui_script::ingame_ui_up),
    );
    // The soft circles, off the frame's final selection, and their push after the stream clear.
    app.init_resource::<circle::SoftCircles>();
    app.add_systems(
        Update,
        circle::update_circles
            .after(SoftTargetFeed)
            .after(crate::target::TargetUpdate)
            .run_if(crate::ui_script::ingame_ui_up),
    );
    app.add_systems(
        PostUpdate,
        circle::push_circles.after(benilla_world::particles::buffer::begin_effect_frame),
    );
    // The icons' places, once this frame's nameplates are seated and the names laid out.
    app.add_systems(
        Update,
        icon::place_icons
            .after(SoftTargetFeed)
            .after(crate::vplates::VPlateSet)
            .after(crate::nameplates::drive_nameplates)
            .run_if(crate::ui_script::ingame_ui_up),
    );
}

/// The CVars the picks read, each frame.
#[derive(Clone, Copy, PartialEq)]
struct Settings {
    enemy: bool,
    enemy_arc: i32,
    enemy_range: f32,
    friend: bool,
    friend_arc: i32,
    friend_range: f32,
    interact: bool,
    interact_arc: i32,
    interact_range: f32,
    interact_range_hard: bool,
    match_locked: i32,
    with_locked: i32,
    force: i32,
    relaxation: bool,
    combat_lock: i32,
    pvp: i32,
    /// `TargetNearestUseNew`: Tab walks the list, so it holds every candidate.
    use_new: bool,
}

impl Settings {
    fn read(script: &UiScript) -> Self {
        let get = |name: &str, default: f32| -> f32 {
            script
                .cvar(name)
                .and_then(|v| v.trim().parse::<f32>().ok())
                .unwrap_or(default)
        };
        // `SoftTarget::Enabled`: bit 2 is the keyboard and mouse, bit 1 a game pad steering the
        // camera, which there is none of.
        let on = |name: &str| get(name, 0.0) as i32 & 2 != 0;
        Self {
            enemy: on("SoftTargetEnemy"),
            enemy_arc: get("SoftTargetEnemyArc", 2.0) as i32,
            enemy_range: get("SoftTargetEnemyRange", 45.0),
            friend: on("SoftTargetFriend"),
            friend_arc: get("SoftTargetFriendArc", 2.0) as i32,
            friend_range: get("SoftTargetFriendRange", 45.0),
            interact: on("SoftTargetInteract"),
            interact_arc: get("SoftTargetInteractArc", 0.0) as i32,
            interact_range: get("SoftTargetInteractRange", 10.0),
            interact_range_hard: get("SoftTargetInteractRangeIsHard", 0.0) != 0.0,
            match_locked: get("SoftTargetMatchLocked", 1.0) as i32,
            with_locked: get("SoftTargetWithLocked", 1.0) as i32,
            force: get("SoftTargetForce", 1.0) as i32,
            relaxation: get("TargetPriorityCombatLockContextualRelaxation", 1.0) != 0.0,
            combat_lock: get("TargetPriorityCombatLock", 1.0) as i32,
            pvp: get("TargetPriorityPvp", 1.0) as i32,
            use_new: get("TargetNearestUseNew", 0.0) != 0.0,
        }
    }

    /// Some side can pick a candidate of the list's own: the rest only match the target.
    fn any_side(&self) -> bool {
        self.enemy || self.friend || self.interact
    }

    /// The interact CVars, a change of which drops the list (`SoftInteract.cpp`'s
    /// `SettingChanged`).
    fn interact_key(&self) -> (bool, i32, u32, bool) {
        (
            self.interact,
            self.interact_arc,
            self.interact_range.to_bits(),
            self.interact_range_hard,
        )
    }
}

#[derive(Default)]
struct State {
    built: Option<Instant>,
    list: List,
    enemy: Option<u64>,
    friend: Option<u64>,
    interact: Option<u64>,
    /// The soft interact object is usable now (in reach), not only out of reach.
    interact_now: bool,
    interact_key: Option<(bool, i32, u32, bool)>,
    /// [`Reselects`] as the feed last saw it.
    reselects: u32,
}

impl State {
    /// `Priority::Invalidate`: no list, rebuilt on the next frame.
    fn invalidate(&mut self) {
        self.list = List::default();
        self.built = None;
    }
}

/// The classification's inputs past the relation functions: the creature records and types, the
/// group and the map.
#[derive(SystemParam)]
pub(crate) struct Classify<'w> {
    names: Option<Res<'w, crate::names::NameCache>>,
    creature_types: Option<Res<'w, crate::target::CreatureTypes>>,
    group: Option<Res<'w, crate::ui_party::GroupState>>,
    map: Option<Res<'w, benilla_world::world_map::CurrentMap>>,
    maps: Option<Res<'w, benilla_assets::MapCatalogRes>>,
}

impl Classify<'_> {
    fn record_flags(&self, store: &crate::net::ObjectStore) -> Option<u32> {
        let entry = store.0.object_entry().filter(|&e| e != 0)?;
        Some(self.names.as_deref()?.creature_record(entry)?.type_flags)
    }

    /// `Nearest::NotTabTarget`: the creature type's no-tab bit; a player's type never has it.
    fn critter(&self, store: &crate::net::ObjectStore) -> bool {
        let Some(entry) = store.0.object_entry().filter(|&e| e != 0) else {
            return false;
        };
        let (Some(types), Some(ty)) = (
            self.creature_types.as_deref(),
            self.names.as_deref().and_then(|n| n.creature_type(entry)),
        ) else {
            return false;
        };
        types.0.no_tab_target(ty)
    }

    fn battleground(&self) -> bool {
        let (Some(map), Some(maps)) = (self.map.as_deref(), self.maps.as_deref()) else {
            return false;
        };
        maps.0.instance_type(map.0) == Some(MAP_INSTANCE_TYPE_BATTLEGROUND)
    }

    /// `Group::Roster::IsPartyMember` / `IsRaidMember`.
    fn group_flags(&self, guid: u64) -> u32 {
        let Some(group) = self.group.as_deref() else {
            return 0;
        };
        if group.party_slots().any(|m| m.guid == guid) {
            flag::PARTY | flag::RAID
        } else if group.party_or_raid_member(guid) {
            flag::RAID
        } else {
            0
        }
    }
}

/// `PvpContext`: the player duels, is free-for-all PvP, or stands on a battleground map.
fn pvp_context(me: &RelUnit, battleground: bool) -> bool {
    me.duel_team != 0 || me.player_flags & PLAYER_FLAG_FFA_PVP != 0 || battleground
}

/// `PvpUnit`: a creature player-controlled and PvP flagged; a player PvP flagged, free-for-all,
/// wanting PvP, or in a duel with the player.
fn pvp_unit(me: &RelUnit, unit: &RelUnit) -> bool {
    if !unit.is_player {
        return unit.flags & UNIT_FLAG_PLAYER_CONTROLLED != 0 && unit.flags & UNIT_FLAG_PVP != 0;
    }
    if unit.flags & UNIT_FLAG_PVP != 0
        || unit.player_flags & (PLAYER_FLAG_FFA_PVP | PLAYER_FLAG_PVP_DESIRED) != 0
    {
        return true;
    }
    unit.guid != me.guid
        && me.flags & UNIT_FLAG_PLAYER_CONTROLLED != 0
        && unit.flags & UNIT_FLAG_PLAYER_CONTROLLED != 0
        && me.duel_team != 0
        && unit.duel_team != 0
        && me.duel_team != unit.duel_team
        && me.duel_arbiter == unit.duel_arbiter
}

/// `Admit`'s distance for an object of the gather: 16 yd for a game object or a dead unit, 51 yd
/// past both reaches for a living one; `None` for what is never a candidate, a unit the player
/// possesses included.
pub(crate) fn gather_range(
    fields: &benilla_protocol::messages::ObjectFields,
    me: u64,
    my_reach: f32,
) -> Option<f32> {
    match fields.object_type() {
        Some(ObjectType::GameObject) => Some(BANK.interact_range),
        Some(ObjectType::Unit | ObjectType::Player) => {
            if fields.unit_flags() & UNIT_FLAG_POSSESSED != 0
                && fields.unit_charmed_by() == Some(me)
            {
                None
            } else if fields.unit_health() == Some(0) {
                Some(BANK.interact_range)
            } else {
                Some(BANK.range_far + my_reach + fields.unit_combat_reach())
            }
        }
        _ => None,
    }
}

fn wow(v: Vec3) -> [f32; 3] {
    benilla_assets::coords::bevy_to_wow(v)
}

/// A direction in WoW's frame.
fn wow_dir(at: Vec3, dir: Vec3) -> [f32; 3] {
    let (a, b) = (wow(at), wow(at + dir));
    [b[0] - a[0], b[1] - a[1], b[2] - a[2]]
}

fn dist_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

/// [`model_box`] for a game object; one whose model has not loaded (an empty box) stands as
/// 1 x 2 yd.
// Deviation: the DLL leaves a game object with no model out of the list; a GameObject's model
// loads after its entity here, so until then it is a candidate with that box.
pub(super) fn game_object_box(
    model: Option<&crate::entities::ModelBox>,
    scale: f32,
) -> (f32, f32, f32) {
    match model_box(model, scale) {
        (radius, base, height) if height > 0.0 => (radius, base, height),
        _ => (1.0, 0.0, 2.0),
    }
}

/// `ReadBox`: the half width about the position, the bottom and the height, times the scale.
fn model_box(model: Option<&crate::entities::ModelBox>, scale: f32) -> (f32, f32, f32) {
    let [min, max] = model.map_or([[0.0; 3]; 2], |m| m.0);
    (
        0.5 * (max[0] - min[0]).max(max[1] - min[1]) * scale,
        min[2] * scale,
        (max[2] - min[2]) * scale,
    )
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)] // a Bevy system's inputs
fn feed(
    script: Option<NonSend<UiScript>>,
    mut state: Local<State>,
    player: Option<Res<crate::player::Player>>,
    selection: Res<crate::target::Selection>,
    view: Res<SoftView>,
    mut goes: ResMut<CastGoes>,
    spells: Option<Res<crate::ui_action::Spells>>,
    (reselects, auto_repeat, switches, action_cam, latch): (
        Res<Reselects>,
        Option<Res<crate::spell::AutoRepeatActive>>,
        Res<crate::pfui::switches::LayerSwitches>,
        Res<crate::pfui::action_cam::Feed>,
        Option<Res<crate::ui_session::InteractLatch>>,
    ),
    me: Query<
        (
            Entity,
            &crate::net::Guid,
            &crate::net::ObjectStore,
            &Transform,
            Option<&crate::entities::ModelBox>,
        ),
        With<crate::net::SelfPlayer>,
    >,
    objects: Query<(
        Entity,
        &crate::net::Guid,
        &crate::net::ObjectStore,
        &Transform,
        Option<&crate::entities::ModelBox>,
    )>,
    edits: Option<Res<crate::creature_anim::UnitEdits>>,
    camera: Query<
        (&GlobalTransform, &bevy::camera::Camera),
        With<benilla_world::view::WorldCamera>,
    >,
    relations: crate::target::RelationWorld,
    classify: Classify,
    reach: InteractReach,
    collision: benilla_world::collision::WorldCollision,
) {
    let Some(script) = script else { return };
    if let Some((places, floats)) = view.take_icons() {
        soft_targets::set_icon_places(script.lua(), places);
        soft_targets::set_interact_floats(script.lua(), floats);
    }
    // The plate CVars, with last frame's soft units for their exemption.
    if let Ok(mut rules) = view.rules.lock() {
        let picks = view.picks();
        *rules = Some(crate::pfui::plate_rules::PlateRules::read(&script, picks));
    }
    {
        let circles = script
            .cvar("ObjectSelectionCircle")
            .and_then(|v| v.trim().parse::<f32>().ok())
            .is_none_or(|v| v != 0.0);
        let sides = Settings::read(&script);
        let bits = u8::from(!circles) | u8::from(sides.enemy) << 1 | u8::from(sides.friend) << 2;
        view.circles
            .store(bits, std::sync::atomic::Ordering::Relaxed);
    }
    let Ok((me_entity, me_guid, me_store, me_place, me_box)) = me.single() else {
        // `Object::RegistryReady` false: no picks and no list.
        if state.built.is_some() || state.enemy.is_some() || state.friend.is_some() {
            *state = State {
                reselects: reselects.get(),
                ..Default::default()
            };
        }
        soft_targets::clear(script.lua());
        view.publish(false, None);
        goes.0.clear();
        action_cam.store_focus(Default::default());
        action_cam.store_lock(None);
        return;
    };
    let settings = Settings::read(&script);
    // The layer's switches the engine's own paths read, for the frames until the next one.
    let on = |name: &str| {
        script
            .cvar(name)
            .and_then(|v| v.trim().parse::<f64>().ok())
            .is_some_and(|v| v != 0.0)
    };
    let mut bits = crate::pfui::switches::read(on);
    if script.shows_auto_loot(on("autoLootDefault")) == Some(true) {
        bits |= crate::pfui::switches::SHOWS_AUTO_LOOT;
    }
    switches.store(bits);
    if let Some(range) = switches.store_ranges(|name| script.cvar(name)) {
        benilla_ui::script::set_extension_cvar(script.lua(), "nameplateMaxDistance", &range);
    }
    let camera_settings = crate::pfui::action_cam::Settings::read(|name| script.cvar(name));
    action_cam.store_settings(camera_settings);
    if state.interact_key != Some(settings.interact_key()) {
        state.interact_key = Some(settings.interact_key());
        state.invalidate();
    }
    let target = selection.guid;
    // ActionCam's target focus candidates (`camera/TargetFocus.cpp`'s `Focus`): the open window's
    // object (the interaction latch), and the selection with its aim only when the player can
    // attack it. The aim is 0.6 of the model box's height above the position.
    {
        let found = |guid: u64| objects.iter().find(|(_, g, ..)| g.0 == guid);
        let aim_of = |store: &crate::net::ObjectStore,
                      place: &Transform,
                      model: Option<&crate::entities::ModelBox>| {
            let scale = store.0.object_scale_x().unwrap_or(1.0).max(0.0);
            place.translation
                + Vec3::Y * model_box(model, scale).2 * crate::pfui::action_cam::AIM_HEIGHT
        };
        let interaction = latch.as_deref().and_then(|l| l.guid()).map(|guid| {
            let aim = found(guid).map(|(_, _, store, place, model)| aim_of(store, place, model));
            (guid, aim)
        });
        let focus_target = target.filter(|t| *t != me_guid.0).map(|guid| {
            let aim = found(guid).and_then(|(_, _, store, place, model)| {
                let unit = matches!(
                    store.0.object_type(),
                    Some(ObjectType::Unit | ObjectType::Player)
                );
                (unit
                    && relations.get().can_attack(
                        &relations.unit_of(me_guid.0, me_store),
                        &relations.unit_of(guid, store),
                    ))
                .then(|| aim_of(store, place, model))
            });
            (guid, aim)
        });
        action_cam.store_focus(crate::pfui::action_cam::FocusFeed {
            interaction,
            target: focus_target,
            self_selected: target == Some(me_guid.0),
        });
    }
    let now = Instant::now();
    // A select of the target itself since the last frame raises its reason (`Select_h`): the
    // engine's selects are choices. Deviation: a world click raises to `Chosen`, not `Click`,
    // because the setter's dedup does not tell its callers apart; the two differ only for Tab's
    // cycle seed.
    if state.reselects != reselects.get() {
        state.reselects = reselects.get();
        if let Some(t) = target {
            soft_targets::raise(script.lua(), t, Why::Chosen);
        }
    }
    // `SoftCast.cpp`'s `OnCastGo`: the player's spell whose first hit is the soft unit of its
    // side (a harmful spell with `TargetAutoEnemy`, a helpful one with `TargetAutoFriend`) sets
    // it as the target for `AutoSpell`, by the frame's picks the packet arrived under.
    for (spell, hit) in goes.0.drain(..) {
        let Some(def) = spells.as_deref().and_then(|s| s.catalog.get(spell)) else {
            continue;
        };
        let auto = |name: &str, default: i32| {
            script
                .cvar(name)
                .and_then(|v| v.trim().parse::<f32>().ok())
                .map_or(default, |v| v as i32)
                != 0
        };
        let side = match hostility(def) {
            HARMFUL => auto("TargetAutoEnemy", 1) && Some(hit) == state.enemy,
            HELPFUL => auto("TargetAutoFriend", 0) && Some(hit) == state.friend,
            _ => false,
        };
        if side {
            soft_targets::request(script.lua(), Some(hit), Why::AutoSpell);
        }
    }
    // The target's reason (`Target::Reason`), as the VM records it.
    let why = soft_targets::current(script.lua());
    let loose = why.loose();
    // `Reason::DropVanished`: a loose target whose object is gone is cleared.
    if loose && target.is_some_and(|t| !objects.iter().any(|(_, g, ..)| g.0 == t)) {
        soft_targets::request(script.lua(), None, Why::Chosen);
    }
    // `Attacking`: the unit's attack target (`[+0xc48]`) is set, read as the pass's queued edits
    // leave it.
    let attacking = |entity: Entity| {
        edits
            .as_deref()
            .and_then(|edits| edits.attack_target(entity))
            .is_some_and(|target| target != 0)
    };
    let me_attacking = attacking(me_entity);
    // The follow camera's locked target (`camera/AutoFollow.cpp`'s `LockedTarget`).
    action_cam.store_lock(
        target
            .filter(|_| camera_settings.follow_target && !loose)
            .and_then(|guid| objects.iter().find(|(_, g, ..)| g.0 == guid))
            .filter(|(_, _, store, ..)| {
                matches!(
                    store.0.object_type(),
                    Some(ObjectType::Unit | ObjectType::Player)
                )
            })
            .map(|(_, guid, store, place, _)| {
                let me = relations.unit_of(me_guid.0, me_store);
                let fights = UNIT_FLAG_PET_IN_COMBAT | UNIT_FLAG_IN_COMBAT;
                crate::pfui::action_cam::Lock {
                    guid: guid.0,
                    at: place.translation,
                    in_combat: me_attacking || me_store.0.unit_flags() & fights != 0,
                    pvp: pvp_context(&me, classify.battleground())
                        || pvp_unit(&me, &relations.unit_of(guid.0, store)),
                }
            }),
    );
    let me_pos = wow(me_place.translation);
    let reach_of = |guid: u64| -> Reach {
        objects.iter().find(|(_, g, ..)| g.0 == guid).map_or(
            Reach::None,
            |(entity, _, store, ..)| {
                reach.of(
                    entity,
                    guid,
                    store.0.object_type() == Some(ObjectType::GameObject),
                )
            },
        )
    };
    let pos_of = |guid: u64| {
        objects
            .iter()
            .find(|(_, g, ..)| g.0 == guid)
            .map(|(_, _, _, place, _)| wow(place.translation))
    };
    // ── The rebuild, every 100 ms (`Priority::Update`) ──
    let due = state
        .built
        .is_none_or(|at| now.duration_since(at) >= UPDATE_DELAY);
    if due {
        state.built = Some(now);
        state.list = List::default();
        if let Ok((camera_place, camera)) = camera.single() {
            let only_target = !settings.any_side() && !settings.use_new;
            let castings: Vec<Entity> = edits
                .as_deref()
                .map(|e| e.castings().into_iter().map(|(entity, _)| entity).collect())
                .unwrap_or_default();
            let rel = relations.get();
            let me_rel = relations.unit_of(me_guid.0, me_store);
            let my_reach = me_store.0.unit_combat_reach();
            let me_engaged = me_store.0.unit_flags() & UNIT_FLAG_PET_IN_COMBAT != 0 || me_attacking;
            let context = pvp_context(&me_rel, classify.battleground());
            let pvp_self = context || pvp_unit(&me_rel, &me_rel);
            let channel = me_store.0.unit_channel_object().unwrap_or(0);
            let mut entries = Vec::new();
            for (entity, guid, store, place, model) in &objects {
                if entity == me_entity || guid.0 == me_guid.0 {
                    continue;
                }
                if only_target && Some(guid.0) != target {
                    continue;
                }
                let pos = wow(place.translation);
                if gather_range(&store.0, me_guid.0, my_reach)
                    .is_none_or(|range| dist_sq(pos, me_pos) > range * range)
                {
                    continue;
                }
                let scale = store.0.object_scale_x().unwrap_or(1.0).max(0.0);
                let mut e = Candidate {
                    guid: guid.0,
                    pos,
                    ..Default::default()
                };
                match store.0.object_type() {
                    Some(ObjectType::GameObject) => {
                        e.flags = flag::GAME_OBJECT;
                        if reach.of(entity, guid.0, true) == Reach::None {
                            continue;
                        }
                        e.flags |= flag::INTERACT;
                        if guid.0 == channel {
                            e.flags |= flag::OWN_OBJECT;
                        }
                        (e.radius, e.base, e.height) = game_object_box(model, scale);
                    }
                    Some(ObjectType::Unit | ObjectType::Player) => {
                        let unit_flags = store.0.unit_flags();
                        let it_reach = store.0.unit_combat_reach();
                        let dead = store.0.unit_health().is_some_and(|h| h == 0);
                        e.flags = flag::UNIT;
                        if dead {
                            e.flags |= flag::DEAD;
                        }
                        let is_player = store.0.object_type() == Some(ObjectType::Player);
                        if is_player {
                            e.flags |= flag::PLAYER;
                            if !dead {
                                e.flags |= classify.group_flags(guid.0);
                            }
                        } else if !dead
                            && classify
                                .record_flags(store)
                                .is_some_and(|f| f & CREATURE_TYPE_FLAG_BOSS != 0)
                        {
                            e.flags |= flag::BOSS;
                        }
                        let unit = relations.unit_of(guid.0, store);
                        // `FUN_1405e6cf0`: in a PvP context, by `TargetPriorityPvp`.
                        let pvp = pvp_unit(&me_rel, &unit);
                        e.pvp_locked = context
                            && settings.pvp == 2
                            && (pvp || unit_flags & UNIT_FLAG_PVP != 0);
                        // `CombatLocked`: the player engaged, the unit by the lock's mode.
                        let engaged =
                            unit_flags & UNIT_FLAG_PET_IN_COMBAT != 0 || attacking(entity);
                        let in_combat = unit_flags & UNIT_FLAG_IN_COMBAT != 0;
                        e.combat_locked = me_engaged
                            && if settings.combat_lock == 1 {
                                engaged || in_combat
                            } else {
                                engaged && in_combat
                            };
                        // `Casting`: a cast in progress, or a channel.
                        e.casting = castings.contains(&entity) || store.0.unit_channel_spell() != 0;
                        if context {
                            if settings.pvp == 2 && (pvp || unit_flags & UNIT_FLAG_PVP != 0) {
                                e.flags |= flag::PVP_PRIORITY;
                            }
                            if matches!(settings.pvp, 1 | 2) && e.flags & flag::BOSS != 0 {
                                e.flags |= flag::PVP_PRIORITY | flag::COMBAT_LOCK;
                            }
                            if (1..=3).contains(&settings.pvp) && is_player && pvp {
                                e.flags |= flag::PVP_PRIORITY | flag::COMBAT_LOCK;
                            }
                        }
                        if !dead {
                            // The tab predicate's enemy mode: the reads-dead triple, then
                            // `CanAttack`.
                            if (pvp_self || !pvp)
                                && !store.0.unit_reads_dead()
                                && rel.can_attack(&me_rel, &unit)
                            {
                                e.flags |= flag::ENEMY;
                                if e.combat_locked {
                                    e.flags |= flag::COMBAT_LOCK;
                                }
                            }
                            let friendly = rel.reaction(&me_rel, &unit) >= 4
                                || rel.reaction(&unit, &me_rel) >= 4;
                            if friendly
                                && unit_flags & UNIT_FLAG_NOT_SELECTABLE == 0
                                && rel.can_assist(&me_rel, &unit)
                            {
                                e.flags |= flag::FRIEND;
                            }
                        }
                        if classify.critter(store) {
                            e.flags |= flag::CRITTER;
                        }
                        if reach.of(entity, guid.0, false) != Reach::None {
                            e.flags |= flag::INTERACT;
                        }
                        if e.flags & (flag::ENEMY | flag::FRIEND | flag::INTERACT) == 0 {
                            continue;
                        }
                        e.reach = it_reach;
                        (e.radius, e.base, e.height) = model_box(model, scale);
                        let melee = (it_reach + my_reach + 1.333_33).max(5.0);
                        e.hits_me = store.0.unit_target() == Some(me_guid.0)
                            && dist_sq(pos, me_pos) < melee * melee;
                    }
                    _ => continue,
                }
                entries.push(e);
            }
            let forward = camera_place.forward().as_vec3();
            let left = camera_place.left().as_vec3();
            let camera_pos = camera_place.translation();
            let cam = Camera {
                pos: wow(camera_pos),
                forward: wow_dir(camera_pos, forward),
                left: wow_dir(camera_pos, left),
                yaw: 0.0,
            };
            let cam = Camera {
                yaw: cam.forward[1].atan2(cam.forward[0]),
                ..cam
            };
            let facing_dir = player.as_ref().map_or(Vec3::NEG_Z, |p| {
                Quat::from_rotation_y(p.facing()) * Vec3::NEG_Z
            });
            let f = wow_dir(me_place.translation, facing_dir);
            let in_frustum = |e: &Candidate| {
                let mut outside = 0x1f_u32;
                for i in 0..8 {
                    let corner = [
                        e.pos[0] + if i & 1 != 0 { e.radius } else { -e.radius },
                        e.pos[1] + if i & 2 != 0 { e.radius } else { -e.radius },
                        e.pos[2] + e.base + if i & 4 != 0 { e.height } else { 0.0 },
                    ];
                    let point = benilla_assets::coords::wow_to_bevy(corner);
                    let out = match camera.world_to_ndc(camera_place, point) {
                        Some(ndc) if ndc.z >= 0.0 => {
                            let k = 0.8;
                            (u32::from(ndc.x < -k))
                                | (u32::from(ndc.x > k) << 1)
                                | (u32::from(ndc.y < -k) << 2)
                                | (u32::from(ndc.y > k) << 3)
                        }
                        _ => 0x10,
                    };
                    outside &= out;
                    if outside == 0 {
                        return true;
                    }
                }
                false
            };
            let clear = |a: [f32; 3], b: [f32; 3]| {
                collision.clear_line(
                    benilla_assets::coords::wow_to_bevy(a),
                    benilla_assets::coords::wow_to_bevy(b),
                )
            };
            let me_scale = me_store.0.object_scale_x().unwrap_or(1.0).max(0.0);
            let (_, player_base, player_height) = model_box(me_box, me_scale);
            let view = View {
                player: me_pos,
                player_base,
                player_height,
                player_reach: my_reach,
                facing: f[1].atan2(f[0]),
                camera: cam,
                in_frustum: &in_frustum,
                clear: &clear,
            };
            let target_pos = target.and_then(pos_of);
            state.list = List::build(&view, target_pos, settings.relaxation, entries);
            // Tab's view of the list (`TabGuid`, `LockedInCone`, `CameraYaw`, the player's place).
            benilla_ui::script::pfui_host::tab::set_view(
                script.lua(),
                benilla_ui::script::pfui_host::tab::TabView {
                    order: state.list.tab_order(),
                    locked_in_cone: state.list.locked_in_cone,
                    yaw: Some(cam.yaw),
                    pos: me_pos,
                },
            );
        }
    }
    // ── The picks (SoftUnit::OnFrameTick) ──
    let allowed = target.is_none() || settings.with_locked != 0;
    if !allowed {
        // The list stays (3.80.2's `FUN_1405e2120`).
        state.enemy = None;
        state.friend = None;
        state.interact = None;
    } else if due {
        // `LockedFlags`: with `SoftTargetMatchLocked` 1 a locked target, with 2 also one the
        // player's spell set.
        let matches = match settings.match_locked {
            1 => !loose,
            2 => !loose || why == Why::AutoSpell,
            _ => false,
        };
        let locked = match target {
            Some(t) if matches => state.list.flags_of(t),
            _ => 0,
        };
        let pick = |on: bool, range: f32, kind: u32, arc: i32| {
            if locked & kind != 0 {
                return target;
            }
            if !on || range <= 0.0 {
                return None;
            }
            state.list.first(kind, arc)
        };
        let enemy = pick(
            settings.enemy,
            settings.enemy_range,
            flag::ENEMY,
            settings.enemy_arc,
        );
        let friend = pick(
            settings.friend,
            settings.friend_range,
            flag::FRIEND,
            settings.friend_arc,
        );
        let interact_on =
            settings.interact && (settings.interact_range > 0.0 || !settings.interact_range_hard);
        let interact = if !interact_on {
            None
        } else {
            target
                .filter(|t| locked & flag::INTERACT != 0 && !loose && reach_of(*t) == Reach::Now)
                .or_else(|| state.list.first(flag::INTERACT | flag::OWN_OBJECT, 2))
                .or_else(|| state.list.first(flag::INTERACT, settings.interact_arc))
        };
        (state.enemy, state.friend, state.interact) = (enemy, friend, interact);
    }
    // Validate: a pick that left its class or its range is dropped, every frame.
    let within =
        |guid: u64, range: f32| pos_of(guid).is_some_and(|p| dist_sq(p, me_pos) <= range * range);
    let mut interact_now = false;
    let interact = state.interact.filter(|g| {
        let r = reach_of(*g);
        if state.list.flags_of(*g) & flag::INTERACT == 0 || r == Reach::None {
            return false;
        }
        interact_now = r == Reach::Now;
        let keep =
            within(*g, settings.interact_range) || (!settings.interact_range_hard && interact_now);
        if !keep {
            interact_now = false;
        }
        keep
    });
    let keep_side = |guid: Option<u64>, kind: u32, range: f32| {
        guid.filter(|g| {
            state.list.flags_of(*g) & (kind | flag::CRITTER) == kind && within(*g, range)
        })
    };
    let mut enemy = keep_side(state.enemy, flag::ENEMY, settings.enemy_range);
    if enemy.is_some() && enemy == target && !loose && settings.with_locked != 2 && me_attacking {
        enemy = None;
    }
    let friend = keep_side(state.friend, flag::FRIEND, settings.friend_range);
    (
        state.enemy,
        state.friend,
        state.interact,
        state.interact_now,
    ) = (enemy, friend, interact, interact_now);
    // `Reason::ApplyForce`: `SoftTargetForce` (1 enemies, 2 friends) makes the soft unit the
    // target while there is none or a loose one; with no soft unit and that side's arc 0 it
    // clears the loose target instead. The friend side runs whenever the enemy side set nothing.
    let mut forced = false;
    if allowed && (target.is_none() || loose) {
        let side = |soft: Option<u64>, arc: i32| {
            if soft == target {
                return false;
            }
            if soft.is_some() {
                soft_targets::request(script.lua(), soft, Why::Force);
                return true;
            }
            if arc != 0 {
                return false;
            }
            if target.is_some() {
                soft_targets::request(script.lua(), None, Why::Force);
            }
            true
        };
        forced = settings.force & 1 != 0 && side(enemy, settings.enemy_arc);
        if !forced && settings.force & 2 != 0 {
            forced = side(friend, settings.friend_arc);
        }
    }
    // `Reason::Expire`, on a frame that rebuilt the list: a Force target that is no longer a soft
    // target is cleared; any other loose target is kept while it is a candidate in view and
    // range (in combat lock: in melee, or in the frustum too). A select `ApplyForce` asked for
    // this frame has not landed yet, so the target it replaces is not judged.
    if due && loose && !forced {
        if let Some(t) = target {
            let keep = if why == Why::Force {
                [enemy, friend, interact].contains(&Some(t))
            } else {
                let flags = state.list.flags_of(t);
                let need = if flags & flag::COMBAT_LOCK != 0 {
                    flag::IN_FRUSTUM | flag::VISIBLE | flag::IN_RANGE
                } else {
                    flag::VISIBLE | flag::IN_RANGE
                };
                flags & (flag::COMBAT_LOCK | flag::IN_MELEE) == flag::COMBAT_LOCK | flag::IN_MELEE
                    || flags & need == need
            };
            if !keep {
                soft_targets::request(script.lua(), None, Why::Chosen);
            }
        }
    }
    // `GetAny`: with no soft unit the target; the soft unit while there is no target or it is the
    // target; the target when it is a candidate of the side (`Priority::Has`, where the friend
    // side counts the player too); else the soft unit.
    let has = |t: u64, kind: u32| {
        state.list.flags_of(t) & kind == kind || (kind & flag::FRIEND != 0 && t == me_guid.0)
    };
    let any = |soft: Option<u64>, kind: u32| match (soft, target) {
        (None, t) => t,
        (Some(s), None) => Some(s),
        (Some(s), Some(t)) if s == t || loose => Some(s),
        (Some(s), Some(t)) => Some(if has(t, kind) { t } else { s }),
    };
    let any_interact = match (interact, target) {
        (Some(s), Some(t)) if s != t && !loose && has(t, flag::INTERACT) => {
            Some(if reach_of(t) == Reach::Now { t } else { s })
        }
        (None, t) => t,
        (Some(s), _) => Some(s),
    };
    let picks = SoftPicks {
        enemy,
        friend,
        interact,
        interact_now,
        target,
        any_enemy: any(enemy, flag::ENEMY),
        any_friend: any(friend, flag::FRIEND),
        any_interact,
        // `AnyTarget`: while the target is empty or loose, the soft enemy, else the soft
        // friend, else, with no target only, the soft interact; otherwise the target.
        any_target: if target.is_none() || loose {
            enemy
                .or(friend)
                .or(if target.is_none() { interact } else { target })
        } else {
            target
        },
        attacking: me_attacking,
        engaged: me_attacking || auto_repeat.is_some_and(|a| a.0.is_some()),
        target_left_view: target.is_some_and(|t| {
            state.list.flags_of(t) & (flag::IN_FRUSTUM | flag::EXCLUDED) != flag::IN_FRUSTUM
        }),
    };
    view.publish(loose, Some(picks));
    soft_targets::set(script.lua(), picks);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(guid: u64) -> RelUnit {
        RelUnit {
            guid,
            is_player: true,
            flags: UNIT_FLAG_PLAYER_CONTROLLED,
            ..Default::default()
        }
    }

    /// `PvpUnit`: a flagged creature only when player-controlled; a player by its flag, its
    /// free-for-all or wanted PvP, or a running duel with us (one arbiter, two teams).
    #[test]
    fn pvp_units_follow_the_dlls_rules() {
        let me = player(1);
        let mut npc = RelUnit {
            guid: 2,
            flags: UNIT_FLAG_PVP,
            ..Default::default()
        };
        assert!(!pvp_unit(&me, &npc));
        npc.flags |= UNIT_FLAG_PLAYER_CONTROLLED;
        assert!(pvp_unit(&me, &npc));
        let mut other = player(3);
        assert!(!pvp_unit(&me, &other));
        other.player_flags = PLAYER_FLAG_PVP_DESIRED;
        assert!(pvp_unit(&me, &other));
        other.player_flags = 0;
        let (mut me, mut other) = (me, other);
        (me.duel_arbiter, other.duel_arbiter) = (9, 9);
        (me.duel_team, other.duel_team) = (1, 1);
        assert!(!pvp_unit(&me, &other), "one team is no duel between us");
        other.duel_team = 2;
        assert!(pvp_unit(&me, &other));
        assert!(!pvp_unit(&me, &me), "the player is no duel with itself");
        assert!(pvp_context(&me, false));
        assert!(!pvp_context(&player(1), false));
        assert!(pvp_context(&player(1), true));
    }

    /// `SoftTarget::Enabled`: bit 2 is the keyboard and mouse; bit 1 alone is a game pad's.
    #[test]
    fn a_side_is_on_by_its_keyboard_bit() {
        let script = UiScript::new().unwrap();
        benilla_pfui::install(&script).unwrap();
        for (value, on) in [("0", false), ("1", false), ("2", true), ("3", true)] {
            script
                .run(&format!(
                    "for _, side in ipairs({{'Enemy', 'Friend', 'Interact'}}) do \
                     SetCVar('SoftTarget' .. side, '{value}') end"
                ))
                .unwrap();
            let read = Settings::read(&script);
            assert_eq!([read.enemy, read.friend, read.interact], [on; 3], "{value}");
            assert_eq!(read.any_side(), on);
        }
    }

    /// `Admit`: 16 yd to a game object or a body, 51 yd past both reaches to the living, and a
    /// unit the player possesses is no candidate.
    #[test]
    fn a_candidates_reach_follows_what_it_is() {
        use benilla_protocol::field::{FIELD_UNIT_FLAGS, FIELD_UNIT_HEALTH};
        const TYPE: u16 = 2;
        const CHARMED_BY: u16 = 10;
        const COMBAT_REACH: u16 = 130;
        const ME: u64 = 7;
        let reach = |pairs: &[(u16, u32)]| {
            gather_range(&benilla_protocol::ObjectFields::from_pairs(pairs), ME, 1.5)
        };
        assert_eq!(reach(&[(TYPE, 0x21)]), Some(16.0), "a game object");
        let living = [
            (TYPE, 0x9),
            (FIELD_UNIT_HEALTH, 10),
            (COMBAT_REACH, 2f32.to_bits()),
        ];
        assert_eq!(reach(&living), Some(51.0 + 1.5 + 2.0));
        assert_eq!(
            reach(&[living[0], (FIELD_UNIT_HEALTH, 0), living[2]]),
            Some(16.0),
            "a body"
        );
        let held_by = |guid: u64| {
            let flags = (FIELD_UNIT_FLAGS, UNIT_FLAG_POSSESSED);
            let holder = (CHARMED_BY, guid as u32);
            reach(&[living[0], living[1], living[2], flags, holder])
        };
        assert_eq!(held_by(ME), None);
        assert_eq!(held_by(8), Some(54.5), "someone else's");
        assert_eq!(reach(&[(TYPE, 0x81)]), None, "a corpse object");
    }

    /// `ReadBox`: half the wider ground side, the bottom and the height, times the scale; no
    /// model is a point.
    #[test]
    fn the_box_is_the_models_bounds_times_the_scale() {
        let m = crate::entities::ModelBox([[-0.5, -0.25, 0.25], [0.5, 0.25, 2.25]]);
        assert_eq!(model_box(Some(&m), 2.0), (1.0, 0.5, 4.0));
        assert_eq!(model_box(None, 1.0), (0.0, 0.0, 0.0));
    }

    /// `GetSpellHostility 0x6ea280`: the flags first, then an enemy implicit target, then an ally
    /// one, the caster's only with a real aura.
    #[test]
    fn spell_hostility_follows_the_client_classifier() {
        use benilla_formats::SpellDisplay;
        let spell = |targets: u32, a: u32, aura: u32| SpellDisplay {
            targets,
            effect_implicit_target_a: [a, 0, 0],
            effect_apply_aura: [aura, 0, 0],
            ..Default::default()
        };
        // The ally flag beats the enemy flag and an enemy target.
        assert_eq!(hostility(&spell(0x180, 6, 0)), HELPFUL);
        assert_eq!(hostility(&spell(0x80, 0, 0)), HARMFUL);
        // TARGET_CHAIN_DAMAGE (6) is an enemy, TARGET_SINGLE_FRIEND (21) an ally.
        assert_eq!(hostility(&spell(0, 6, 0)), HARMFUL);
        assert_eq!(hostility(&spell(0, 21, 0)), HELPFUL);
        // The caster: helpful with an aura, neither with the dummy or none of the tables.
        assert_eq!(hostility(&spell(0, 1, 8)), HELPFUL);
        assert_eq!(hostility(&spell(0, 1, 4)), 0);
        assert_eq!(hostility(&spell(0, 0, 0)), 0);
        assert_eq!(hostility(&spell(0, 99, 0)), 0);
        // An ally B target counts too.
        let mut b = spell(0, 0, 0);
        b.effect_implicit_target_b[2] = 21;
        assert_eq!(hostility(&b), HELPFUL);
    }

    /// `SoftCast.cpp`'s `Pick` and `GetAny(Enemy)` at the call: the side's any-unit while the
    /// selection is the one the picks were judged against, else the soft unit before the
    /// selection; `AnyTarget` for a spell of neither side; never the selection itself.
    #[test]
    fn the_default_spell_target_is_judged_at_the_call() {
        use benilla_formats::SpellDisplay;
        let harmful = SpellDisplay {
            targets: 0x80,
            ..Default::default()
        };
        let helpful = SpellDisplay {
            targets: 0x100,
            ..Default::default()
        };
        let neither = SpellDisplay::default();
        let view = SoftView::default();
        assert_eq!(view.cast_unit(&harmful, None), None);
        view.publish(
            false,
            Some(SoftPicks {
                enemy: Some(9),
                friend: Some(11),
                target: Some(5),
                any_enemy: Some(5),
                any_friend: Some(11),
                ..Default::default()
            }),
        );
        // Judged against 5: the any-unit stands, and 5 is the selection, so the attempt takes it.
        assert_eq!(view.cast_unit(&harmful, Some(5)), None);
        assert_eq!(view.cast_unit(&helpful, Some(5)), Some(11));
        assert_eq!(view.action_enemy(Some(5)), Some(5));
        // The selection changed since: the soft unit, else the selection.
        assert_eq!(view.cast_unit(&harmful, Some(7)), Some(9));
        assert_eq!(view.cast_unit(&harmful, None), Some(9));
        assert_eq!(view.action_enemy(None), Some(9));
        // Neither side: `AnyTarget`, the locked target, else the soft enemy.
        assert_eq!(view.cast_unit(&neither, Some(5)), None);
        assert_eq!(view.cast_unit(&neither, None), Some(9));
        // A loose target gives way to the soft enemy.
        view.publish(
            true,
            Some(SoftPicks {
                enemy: Some(9),
                target: Some(5),
                any_enemy: Some(9),
                ..Default::default()
            }),
        );
        assert_eq!(view.cast_unit(&neither, Some(5)), Some(9));
    }
}
