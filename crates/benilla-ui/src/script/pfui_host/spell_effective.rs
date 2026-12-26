//! The caster's values ClassicAPI's `GetSpellInfo` and `C_Spell.GetSpellInfo` read through the
//! engine's helpers (`spell/Info.cpp`'s `ReadSpellInfo`), for the active player: the cost
//! (`0x6e31b0`), the per-second cost (`0x6e3300`), the cast time (`0x6e3340`, negatives kept) and
//! the range (`GetMinMaxRange 0x6e3480` with no target). The host answers
//! [`SpellEffectiveQuery`] at the call; with no host the getters read the record.
//!
//! Follows ClassicAPI's `spell/Info.cpp`.

use mlua::Lua;

use crate::script::live::{ask, LiveQuery};

/// The active player's values for spell `.0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpellEffectiveQuery(pub u32);

/// A spell's values for the active player, costs on the stored scale (rage in tenths).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpellEffective {
    /// The cost helper's answer, -1 with no caster.
    pub cost: i32,
    pub per_second: i32,
    /// 0 for a passive spell.
    pub cast_ms: i32,
    /// `(0, 0)` for a melee row, no row or the self row.
    pub range: (f32, f32),
}

impl LiveQuery for SpellEffectiveQuery {
    type Answer = Option<SpellEffective>;
}

/// ClassicAPI's `Spell::Range::CastVsUnit` (`spell/Range.cpp`) for `C_Spell.IsSpellInRange`: spell
/// `spell` cast at the unit `guid` resolves to. `pet` is the book a name was found in; `None` for
/// an ID, which takes the pet when the pet's book holds it and the player's does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpellInRangeQuery {
    pub spell: u32,
    pub guid: u64,
    pub pet: Option<bool>,
}

/// In range, out of range, or `None` where the DLL answers nil: no caster or target, a spell with
/// no range, a target the spell cannot be cast at, or no position to compare.
impl LiveQuery for SpellInRangeQuery {
    type Answer = Option<bool>;
}

/// ClassicAPI's `Action::Range` answer (`action/Range.cpp`) for the player's `spell` against the unit
/// `guid` a script names: out of range where the pre-check `0x6e4440` refuses the unit, in range where
/// it passes, the spell's first effect goes to a unit and the unit is held; else none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotRangeQuery {
    pub spell: u32,
    pub guid: u64,
}

impl LiveQuery for SlotRangeQuery {
    type Answer = Option<bool>;
}

/// Spell `id`'s values now; `None` with no host or no such spell.
pub fn spell_effective(lua: &Lua, id: u32) -> Option<SpellEffective> {
    ask(lua, &SpellEffectiveQuery(id)).flatten()
}
