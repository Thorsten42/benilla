//! The layer's CVars that the engine's own paths read, mirrored once a frame by the soft-target
//! feed, which holds the VM: the setter and the cast path read them through `Res`, as atomics,
//! without the VM.
//!
//! Follows ClassicAPI's `combat/TargetChange.cpp`, `cursor/Extended.cpp` and
//! `spell/AutoPrepare.cpp`.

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

/// The forms the later clients' `SpellShapeshiftForm.dbc` flags `CAN_INTERACT` and 1.12's rows do
/// not (Cat 1, Travel 3, Aquatic 4, Bear 5, Dire Bear 8, Turtle's Swift Travel 11, Ghost Wolf
/// 16): with `autoUnshift` on they talk without leaving the form, as in 4.3.4.
pub(crate) const LATER_CAN_INTERACT: [u8; 7] = [1, 3, 4, 5, 8, 11, 16];

/// Spirit of Redemption, the one 1.12 form the later clients flag `NO_AUTO_UNSHIFT`.
pub(crate) const NO_AUTO_UNSHIFT_FORM: u8 = 32;

/// The switches as the feed last read them.
#[derive(Resource, Default)]
pub(crate) struct LayerSwitches(AtomicU32);

impl LayerSwitches {
    pub(crate) fn has(&self, bit: u32) -> bool {
        self.0.load(Ordering::Relaxed) & bit != 0
    }

    pub(crate) fn store(&self, bits: u32) {
        self.0.store(bits, Ordering::Relaxed);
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
