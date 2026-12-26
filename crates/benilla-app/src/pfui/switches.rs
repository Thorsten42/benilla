//! The layer's CVars that the engine's own paths read, mirrored once a frame by the soft-target
//! feed, which holds the VM: the setter and the cast path read them through `Res`, as atomics,
//! without the VM.
//!
//! Follows ClassicAPI's `combat/TargetChange.cpp`, `cursor/Extended.cpp`, `loot/AutoLoot.cpp`,
//! `nameplate/Distance.cpp` and `spell/AutoPrepare.cpp`, and Nampower's `main.cpp`,
//! `spellcast.cpp` and `chat.cpp`.

use std::sync::atomic::{AtomicU32, Ordering};

use benilla_protocol::ObjectFields;
use bevy::prelude::*;

/// `stopAutoAttackOnTargetChange`: a change of target stops auto-repeat and does not swing at the
/// new one.
// Deviation: the DLL also skips the swing at a new target set with the `Auto` reason, whatever
// the CVar says; the target's reason lives in the script VM, which the setter does not hold, so
// an `Auto` select (`TargetAutoEnemy`) still swings when the player was attacking.
pub(crate) const STOP_ON_TARGET_CHANGE: u32 = 0x1;

/// `expandedCursors`: the hover cursor shows what an NPC offers and the bobber's hook.
pub(crate) const EXPANDED_CURSORS: u32 = 0x2;

/// `autoStand`, `autoDismount`, `autoUnshift`: a cast stands, dismounts or leaves the form
/// first (`crate::spell::validator::AutoPrepare`). The DLL's other sites take them too: an NPC's
/// right-click, both loot steps and a unit loot's dismount, an item's use, the attack (Attack
/// action, right-click and the hover sword), a game object's use, the flight map's open, and an
/// action button the form alone refuses stays lit (`crate::creature_anim::AttackSeam`,
/// `crate::ui_items`, `crate::ui_taxi`, `crate::spell::usable`).
pub(crate) const AUTO_STAND: u32 = 0x4;
pub(crate) const AUTO_DISMOUNT: u32 = 0x8;
pub(crate) const AUTO_UNSHIFT: u32 = 0x10;

/// `NP_PreventRightClickTargetChange`, `NP_PreventRightClickPvPAttack` (Nampower's `main.cpp`):
/// a right-click in combat on a unit that is not the target, or on a player flagged for PvP, does
/// nothing.
pub(crate) const KEEP_TARGET_ON_RIGHT_CLICK: u32 = 0x20;
pub(crate) const NO_RIGHT_CLICK_AT_PVP: u32 = 0x40;
/// `NP_PreventMountingWhenBuffCapped`: a mount spell with all 32 buff slots taken is not cast.
pub(crate) const NO_MOUNT_AT_BUFF_CAP: u32 = 0x80;
/// `NP_ChatBubblesWhisper`, `NP_ChatBubblesRaid`, `NP_ChatBubblesBattleground`.
pub(crate) const BUBBLES_WHISPER: u32 = 0x100;
pub(crate) const BUBBLES_RAID: u32 = 0x200;
pub(crate) const BUBBLES_BATTLEGROUND: u32 = 0x400;

/// The hover cursor over a loot is the auto-loot one (`loot/AutoLoot.cpp`'s hover sites): not a
/// CVar's bit but the decision an interaction would make now.
pub(crate) const SHOWS_AUTO_LOOT: u32 = 0x800;

/// The forms the later clients' `SpellShapeshiftForm.dbc` flags `CAN_INTERACT` and 1.12's rows do
/// not (Cat 1, Travel 3, Aquatic 4, Bear 5, Dire Bear 8, Turtle's Swift Travel 11, Ghost Wolf
/// 16): with `autoUnshift` on they talk without leaving the form, as in 4.3.4.
pub(crate) const LATER_CAN_INTERACT: [u8; 7] = [1, 3, 4, 5, 8, 11, 16];

/// Spirit of Redemption, the one 1.12 form the later clients flag `NO_AUTO_UNSHIFT`.
pub(crate) const NO_AUTO_UNSHIFT_FORM: u8 = 32;

/// The switches as the feed last read them.
#[derive(Resource)]
pub(crate) struct LayerSwitches {
    bits: AtomicU32,
    /// The plates' range and `NP_ChatBubbleDistance` in yards, as an `f32`'s bits.
    plates: AtomicU32,
    bubbles: AtomicU32,
    /// `nameplateMaxDistance` and `NP_NameplateDistance` as last read, as an `f32`'s bits, NaN
    /// before the first: both write the one range, so the one set last holds it.
    max_seen: AtomicU32,
    np_seen: AtomicU32,
}

/// The game's own range for both, in yards (`[0xc4d988]`, `[0x806798]`), which Nampower's CVars
/// default to.
const STOCK_RANGE: f32 = 20.0;
/// `nameplateMaxDistance`'s default and its bounds, in yards.
const PLATE_RANGE: f32 = 41.0;
const PLATE_RANGE_MOST: f32 = 1000.0;

impl Default for LayerSwitches {
    fn default() -> Self {
        Self {
            bits: AtomicU32::new(0),
            plates: AtomicU32::new(STOCK_RANGE.to_bits()),
            bubbles: AtomicU32::new(STOCK_RANGE.to_bits()),
            max_seen: AtomicU32::new(f32::NAN.to_bits()),
            np_seen: AtomicU32::new(f32::NAN.to_bits()),
        }
    }
}

impl LayerSwitches {
    pub(crate) fn has(&self, bit: u32) -> bool {
        self.bits.load(Ordering::Relaxed) & bit != 0
    }

    pub(crate) fn store(&self, bits: u32) {
        self.bits.store(bits, Ordering::Relaxed);
    }

    /// The nameplates' and the chat bubbles' range, squared.
    pub(crate) fn plate_range_sq(&self) -> f32 {
        f32::from_bits(self.plates.load(Ordering::Relaxed)).powi(2)
    }

    pub(crate) fn bubble_range_sq(&self) -> f32 {
        f32::from_bits(self.bubbles.load(Ordering::Relaxed)).powi(2)
    }

    /// Keep both ranges as `cvar` reads them, the bubbles' as the integer Nampower takes it for;
    /// the game's own where there is no such CVar or it is no number. Answers what
    /// `nameplateMaxDistance` has to be set to, when a range set through Nampower is to be kept.
    pub(crate) fn store_ranges(&self, cvar: impl Fn(&str) -> Option<String>) -> Option<String> {
        let yards = |name| {
            cvar(name).map(|v| {
                let number = v.trim().parse::<f32>().ok().filter(|n| n.is_finite());
                (number, v)
            })
        };
        let bubbles = yards("NP_ChatBubbleDistance").and_then(|(n, _)| n);
        let bubbles = bubbles.unwrap_or(STOCK_RANGE).trunc();
        self.bubbles.store(bubbles.to_bits(), Ordering::Relaxed);
        let np = yards("NP_NameplateDistance").map(|(n, v)| (n.unwrap_or(STOCK_RANGE), v));
        // `atof` reads no number as 0.
        let max = yards("nameplateMaxDistance").map(|(n, _)| n.unwrap_or(0.0));
        self.plate_range(max, np)
    }

    /// `nameplate/Distance.cpp`: `nameplateMaxDistance` applies as it is first seen in a process,
    /// or, while it stands at its default and Nampower's does not, takes Nampower's value, which is
    /// the answer to save; after that the one set last wins, and a reload applies nothing.
    fn plate_range(&self, max: Option<f32>, np: Option<(f32, String)>) -> Option<String> {
        let moved = |seen: &AtomicU32, now: f32| {
            let before = f32::from_bits(seen.swap(now.to_bits(), Ordering::Relaxed));
            (before.is_nan(), before != now)
        };
        let (np_first, np_moved) = np
            .as_ref()
            .map_or((false, false), |(n, _)| moved(&self.np_seen, *n));
        if let (Some((range, _)), true) = (&np, np_moved) {
            // Its first value is the range the plates had anyway, or one the player saved.
            if !np_first || max.is_none() {
                self.plates.store(range.to_bits(), Ordering::Relaxed);
            }
        }
        let max = max?;
        let (first, changed) = moved(&self.max_seen, max);
        if first && max == PLATE_RANGE {
            if let Some((range, text)) = np.filter(|(n, _)| *n != STOCK_RANGE) {
                self.max_seen.store(range.to_bits(), Ordering::Relaxed);
                self.plates.store(range.to_bits(), Ordering::Relaxed);
                return Some(text);
            }
        }
        if changed {
            let range = max.clamp(0.0, PLATE_RANGE_MOST);
            self.plates.store(range.to_bits(), Ordering::Relaxed);
        }
        None
    }

    /// Whether Nampower's guards drop a right-click on `unit` (`OnSpriteRightClickHook`), the
    /// player's own fields `me`, `target` the selection.
    pub(crate) fn drops_right_click(
        &self,
        me: Option<&ObjectFields>,
        target: Option<u64>,
        guid: u64,
        unit: &ObjectFields,
    ) -> bool {
        use benilla_protocol::messages::ObjectType;
        /// `UNIT_FLAG_IN_COMBAT` and `UNIT_FLAG_PVP`.
        const IN_COMBAT: u32 = 0x8_0000;
        const PVP: u32 = 0x1000;
        let player = unit.object_type() == Some(ObjectType::Player);
        if !player && unit.object_type() != Some(ObjectType::Unit) {
            return false;
        }
        (self.has(KEEP_TARGET_ON_RIGHT_CLICK)
            && target.is_some_and(|t| t != 0 && t != guid)
            && me.is_some_and(|me| me.unit_flags() & IN_COMBAT != 0))
            || (self.has(NO_RIGHT_CLICK_AT_PVP) && player && unit.unit_flags() & PVP != 0)
    }

    /// Whether `spell` is a mount the buff cap keeps the player on foot for: no free slot among
    /// the 32 buffs, and not mounted already.
    pub(crate) fn refuses_mount(
        &self,
        me: &ObjectFields,
        spell: &benilla_formats::SpellDisplay,
    ) -> bool {
        self.has(NO_MOUNT_AT_BUFF_CAP)
            && (0..3).any(|i| spell.effects[i] == 6 && spell.effect_apply_aura[i] == 78)
            && me.unit_mount_display_id() == 0
            && me.unit_aura_ids().take(32).all(|id| id != 0)
    }

    /// `AutoStands`: seated, with `autoStand` on.
    pub(crate) fn auto_stands(&self, me: &ObjectFields) -> bool {
        self.has(AUTO_STAND) && me.unit_stand_state() != 0
    }

    /// `AutoDismounts`: mounted, not on a taxi, with `autoDismount` on.
    pub(crate) fn auto_dismounts(&self, me: &ObjectFields) -> bool {
        self.has(AUTO_DISMOUNT) && !on_taxi(me) && me.unit_mount_display_id() > 0
    }

    /// `CanAutoUnshift`: not on a taxi, not in Spirit of Redemption, with `autoUnshift` on.
    pub(crate) fn can_auto_unshift(&self, me: &ObjectFields) -> bool {
        self.has(AUTO_UNSHIFT) && !on_taxi(me) && me.unit_shapeshift_form() != NO_AUTO_UNSHIFT_FORM
    }

    /// `FormCanInteract`'s later flag: a form [`LATER_CAN_INTERACT`] names, with `autoUnshift` on.
    pub(crate) fn form_talks(&self, me: &ObjectFields) -> bool {
        self.has(AUTO_UNSHIFT) && LATER_CAN_INTERACT.contains(&me.unit_shapeshift_form())
    }

    /// `UnshiftsForInteraction`: a form 1.12 bars from interaction (`barred`), not one the later
    /// clients let interact, and one the switch may leave.
    pub(crate) fn unshifts_for_interaction(&self, me: &ObjectFields, barred: bool) -> bool {
        barred && !self.form_talks(me) && self.can_auto_unshift(me)
    }
}

/// On a taxi (`UNIT_FLAG_TAXI_FLIGHT`), where no auto-prepare runs.
fn on_taxi(me: &ObjectFields) -> bool {
    me.unit_flags() & crate::player::UNIT_FLAG_TAXI_FLIGHT != 0
}

/// The first aura on `me` whose spell applies aura `kind` (`SPELL_AURA_MOUNTED` 78,
/// `SPELL_AURA_MOD_SHAPESHIFT` 36), as `Spell::Cancel::CancelPlayerAura` looks it up.
pub(crate) fn aura_of(
    me: &ObjectFields,
    spells: Option<&crate::ui_action::Spells>,
    kind: u32,
) -> Option<u32> {
    me.unit_aura_ids().filter(|&id| id != 0).find(|&id| {
        spells
            .and_then(|s| s.catalog.get(id))
            .is_some_and(|d| d.effect_apply_aura.contains(&kind))
    })
}

/// `Dismount`: `CMSG_CANCEL_AURA` for the mount aura (1.12 has no `CMSG_CANCEL_MOUNT_AURA`).
pub(crate) fn dismount(
    me: &ObjectFields,
    spells: Option<&crate::ui_action::Spells>,
    net: &crate::net::NetCommands,
) {
    if let Some(spell_id) = aura_of(me, spells, 78) {
        let _ = net
            .0
            .send(crate::net::ClientCommand::CancelAura { spell_id });
    }
}

/// `CancelForm`: `CMSG_CANCEL_AURA` for the form's aura.
pub(crate) fn cancel_form(
    me: &ObjectFields,
    spells: Option<&crate::ui_action::Spells>,
    net: &crate::net::NetCommands,
) {
    if let Some(spell_id) = aura_of(me, spells, 36) {
        let _ = net
            .0
            .send(crate::net::ClientCommand::CancelAura { spell_id });
    }
}

/// The bits the CVars set, as `cvar` reads them.
pub(crate) fn read(cvar: impl Fn(&str) -> bool) -> u32 {
    [
        ("stopAutoAttackOnTargetChange", STOP_ON_TARGET_CHANGE),
        ("expandedCursors", EXPANDED_CURSORS),
        ("autoStand", AUTO_STAND),
        ("autoDismount", AUTO_DISMOUNT),
        ("autoUnshift", AUTO_UNSHIFT),
        (
            "NP_PreventRightClickTargetChange",
            KEEP_TARGET_ON_RIGHT_CLICK,
        ),
        ("NP_PreventRightClickPvPAttack", NO_RIGHT_CLICK_AT_PVP),
        ("NP_PreventMountingWhenBuffCapped", NO_MOUNT_AT_BUFF_CAP),
        ("NP_ChatBubblesWhisper", BUBBLES_WHISPER),
        ("NP_ChatBubblesRaid", BUBBLES_RAID),
        ("NP_ChatBubblesBattleground", BUBBLES_BATTLEGROUND),
    ]
    .into_iter()
    .filter(|(name, _)| cvar(name))
    .fold(0, |bits, (_, bit)| bits | bit)
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<LayerSwitches>();
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_protocol::field::{
        FIELD_UNIT_BYTES_1, FIELD_UNIT_FLAGS, FIELD_UNIT_MOUNTDISPLAYID,
    };

    fn me(pairs: &[(u16, u32)]) -> ObjectFields {
        ObjectFields::from_pairs(pairs)
    }

    /// The two range CVars as `nameplate/Distance.cpp` lets them share one range, `np` and `max`
    /// being what each holds in a frame.
    #[test]
    fn the_plates_range_is_the_one_set_last() {
        let frame = |sw: &LayerSwitches, max: &str, np: &str| {
            let save = sw.store_ranges(|name| match name {
                "nameplateMaxDistance" => Some(max.to_string()),
                "NP_NameplateDistance" => Some(np.to_string()),
                _ => None,
            });
            (sw.plate_range_sq().sqrt(), save)
        };
        let sw = LayerSwitches::default();
        assert_eq!(frame(&sw, "41", "20.000000"), (41.0, None), "its default");
        assert_eq!(frame(&sw, "41", "30"), (30.0, None), "set through Nampower");
        assert_eq!(frame(&sw, "41", "30"), (30.0, None), "and it stays");
        assert_eq!(frame(&sw, "60", "30"), (60.0, None), "set after it");
        assert_eq!(frame(&sw, "5000", "30"), (1000.0, None), "clamped");
        assert_eq!(frame(&sw, "far", "30"), (0.0, None), "no number is 0");
        // A range the player saved through Nampower before there was the other CVar.
        let sw = LayerSwitches::default();
        assert_eq!(frame(&sw, "41", "55"), (55.0, Some("55".to_string())));
        assert_eq!(frame(&sw, "55", "55"), (55.0, None), "saved");
        // Its own value, once set, stands over Nampower's saved one.
        let sw = LayerSwitches::default();
        assert_eq!(frame(&sw, "80", "55"), (80.0, None));
        // No layer CVar (the character screen): Nampower's, else the game's own.
        let sw = LayerSwitches::default();
        assert_eq!(sw.store_ranges(|_| None), None);
        assert_eq!(sw.plate_range_sq(), STOCK_RANGE * STOCK_RANGE);
    }

    /// `AutoDismounts`, `CanAutoUnshift` and `FormCanInteract` as `spell/AutoPrepare.cpp` has
    /// them: each needs its switch, a taxi stops both, and Spirit of Redemption is never left.
    #[test]
    fn the_auto_prepare_tests_follow_the_dll() {
        let sw = LayerSwitches::default();
        let mounted = me(&[(FIELD_UNIT_MOUNTDISPLAYID, 2402)]);
        let taxi = me(&[
            (FIELD_UNIT_MOUNTDISPLAYID, 2402),
            (FIELD_UNIT_FLAGS, crate::player::UNIT_FLAG_TAXI_FLIGHT),
        ]);
        let bear = me(&[(FIELD_UNIT_BYTES_1, 5 << 16)]);
        let moonkin = me(&[(FIELD_UNIT_BYTES_1, 31 << 16)]);
        let redemption = me(&[(FIELD_UNIT_BYTES_1, 32 << 16)]);
        assert!(!sw.auto_dismounts(&mounted));
        assert!(!sw.can_auto_unshift(&moonkin));
        sw.store(AUTO_DISMOUNT | AUTO_UNSHIFT);
        assert!(sw.auto_dismounts(&mounted));
        assert!(!sw.auto_dismounts(&taxi), "on a taxi");
        assert!(!sw.auto_dismounts(&me(&[])), "on foot");
        assert!(sw.form_talks(&bear) && !sw.form_talks(&moonkin));
        assert!(sw.unshifts_for_interaction(&moonkin, true));
        assert!(
            !sw.unshifts_for_interaction(&bear, true),
            "bear interacts in form"
        );
        assert!(
            !sw.unshifts_for_interaction(&moonkin, false),
            "1.12 lets it interact"
        );
        assert!(!sw.unshifts_for_interaction(&redemption, true));
    }
}
