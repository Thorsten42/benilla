//! ClassicAPI's `notInterruptible`, relative to the local player: whether none of the interrupts
//! and silences the player knows can stop a cast. The player's capability is two school masks,
//! one for spells with an interrupt effect and one for spells applying a silence aura; with both
//! empty the value is never reported. A cast whose `PreventionType` is not silence cannot be
//! stopped; otherwise the caster's immunity auras strip the masks, and the cast reads not
//! interruptible when nothing is left. Interrupt flags are not read: the server tests its own
//! spell table, which may differ from the client's `Spell.dbc` (stock 1.12's Healing Ward). A
//! creature's own immunities are server data the client never sees, so such a cast reads
//! interruptible. Follows ClassicAPI's `spell/Interruptible.cpp`.

use super::auras::Aura;
use super::casts::Cast;
use mlua::Lua;

const SPELL_EFFECT_INTERRUPT_CAST: i32 = 68;
const SPELL_AURA_MOD_SILENCE: i32 = 27;
const MECHANIC_SILENCE: i32 = 9;
const MECHANIC_INTERRUPT: i32 = 26;

/// The schools (`1 << School`) of what the player can stop a cast with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capability {
    /// Schools of the known spells with an interrupt effect.
    pub interrupt: u32,
    /// Schools of the known spells applying a silence aura.
    pub silence: u32,
}

impl Capability {
    fn any(self) -> bool {
        self.interrupt | self.silence != 0
    }
}

/// One immunity effect of an aura: its aura type (37 effect, 38 state, 39 school, 77 mechanic)
/// and misc value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Immunity {
    pub aura: u32,
    pub misc: i32,
}

/// Replace the player's capability.
pub fn set_capability(lua: &Lua, capability: Capability) {
    lua.set_app_data(capability);
}

/// `capability` less what a caster wearing `auras` is immune to.
pub fn strip(mut capability: Capability, auras: &[Aura]) -> Capability {
    for immunity in auras.iter().flat_map(|aura| &aura.immunities) {
        if !capability.any() {
            break;
        }
        match (immunity.aura, immunity.misc) {
            (37, SPELL_EFFECT_INTERRUPT_CAST) => capability.interrupt = 0,
            (38, SPELL_AURA_MOD_SILENCE) => capability.silence = 0,
            (39, schools) => {
                capability.interrupt &= !(schools as u32);
                capability.silence &= !(schools as u32);
            }
            (77, MECHANIC_INTERRUPT) => capability.interrupt = 0,
            (77, MECHANIC_SILENCE) => capability.silence = 0,
            _ => {}
        }
    }
    capability
}

/// `notInterruptible` of `cast` on `caster`: `false` when the player knows no way to stop a cast.
pub fn not_interruptible(lua: &Lua, caster: u64, cast: &Cast) -> bool {
    let Some(capability) = lua.app_data_ref::<Capability>().map(|c| *c) else {
        return false;
    };
    if !capability.any() {
        return false;
    }
    if !cast.silenceable {
        return true;
    }
    !strip(capability, &super::auras::of_guid(lua, caster)).any()
}
