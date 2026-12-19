//! The layer's CVars that the engine's own paths read, mirrored once a frame by the soft-target
//! feed, which holds the VM: the setter and the cast path read them through `Res`, as atomics,
//! without the VM.
//!
//! Follows ClassicAPI's `combat/TargetChange.cpp`, `cursor/Extended.cpp` and
//! `spell/AutoPrepare.cpp`.

use std::sync::atomic::{AtomicU32, Ordering};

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
/// first (`crate::spell::validator::AutoPrepare`).
// Deviation: only the cast path takes them, as the DLL's caster check and send do; its other
// sites (an NPC's right-click and the hover cursor in a form, loot, an item's use, the attack
// leg, a game object's use and the taxi map's open) keep 1.12's refusals, and an action button
// the form refuses still greys though a press would leave the form.
pub(crate) const AUTO_STAND: u32 = 0x4;
pub(crate) const AUTO_DISMOUNT: u32 = 0x8;
pub(crate) const AUTO_UNSHIFT: u32 = 0x10;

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
