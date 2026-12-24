//! The casts ClassicAPI's verbs, click frames and key bindings dispatch, each through its book slot
//! as the cast dispatcher `0x4b3300` takes it, and what becomes of the targeting cursor one brings
//! up: the host settles it as the call ends and tells the verb whether the cast landed.
//!
//! Follows ClassicAPI's `spell/Placement.cpp` and `spell/AtUnit.cpp`.

use super::attributes::{ClickAction, Finish};
use crate::script::protected::{self, Tag};
use crate::script::spellbook::{cast_head, BOOKTYPE_PET, BOOKTYPE_SPELL};
use crate::script::{NamedSpell, ScriptCall, SpellSlotView};
use mlua::{Lua, Value};

/// Whether the cast of the running call landed, by the host's word ([`settled`]).
struct Landed(bool);

/// The host's word on the running call, for the verb that made it: whether the targeting cursor it
/// brought up landed, false as well for a call that began no cast, `None` when no cursor came up.
pub fn settled(lua: &Lua, landed: Option<bool>) {
    match landed {
        Some(landed) => {
            lua.set_app_data(Landed(landed));
        }
        None => {
            lua.remove_app_data::<Landed>();
        }
    }
}

/// Make `call`; the host's word on it ([`settled`]): `None` when no targeting cursor came up, the
/// cast having gone out or into a queue, or having been refused.
pub(super) fn submit(lua: &Lua, call: ScriptCall) -> mlua::Result<Option<bool>> {
    // A listener's own cast inside the call settles its own cursor.
    let outer = lua.remove_app_data::<Landed>();
    let made = crate::script::calls::submit(lua, call);
    let landed = lua.remove_app_data::<Landed>().map(|landed| landed.0);
    if let Some(outer) = outer {
        lua.set_app_data(outer);
    }
    made.map(|()| landed)
}

/// Whether the protected-action gate lets the call applying now start a cast (`TryCast`, `0x6e4bc1`).
/// The extension's calls carry no answer of their own: each applies inside its verb, with the code
/// that made it still on the stack, and a cast a queue releases has none there and passes.
pub fn may_cast(lua: &Lua) -> bool {
    protected::gate(lua, Tag::CAST)
}

/// `Stop`: an older targeting cursor comes down, so the one the call settles is its own.
fn stop(lua: &Lua) -> mlua::Result<()> {
    if crate::script::action::spell_targeting(lua) {
        crate::script::calls::submit(lua, ScriptCall::SpellStopTargeting)?;
    }
    Ok(())
}

/// Whether the client holds the unit `guid`, as a cast at it needs its position
/// (`Unit::Position::Read`).
pub(super) fn held(lua: &Lua, guid: u64) -> bool {
    crate::script::live::ask(lua, &super::unit_position::UnitFacingQuery(guid)) != Some(None)
}

/// `IsCursorTarget`: whether a target argument is the "cursor" that names no unit.
pub(super) fn is_cursor(target: Option<&str>) -> bool {
    target.is_some_and(|target| target.eq_ignore_ascii_case("cursor"))
}

/// `FindSpellbookSlot`: the rank `id` itself, in the player's book, else in the pet's.
pub(super) fn by_id(lua: &Lua, id: f64) -> Option<NamedSpell> {
    // An `int`: a fraction is cut off, and nothing at 0 or below is a spell.
    let id = u32::try_from(id as i64).ok().filter(|id| *id != 0)?;
    let find = |slots: &[SpellSlotView], pet| {
        let at = slots.iter().position(|slot| slot.spell_id == id)?;
        Some(NamedSpell {
            slot: at as u32 + 1,
            spell_id: id,
            pet,
            passive: slots[at].passive,
        })
    };
    find(&super::player_book(lua).slots, false).or_else(|| find(&super::pet_book(lua).slots, true))
}

/// A verb's spell argument: a number, or a string that reads as one, is that very rank, any other
/// string the spell `CastSpellByName` finds. `None` for anything else, and for a spell neither book
/// holds.
pub(super) fn book_spell(lua: &Lua, spell: Value) -> mlua::Result<Option<NamedSpell>> {
    if let Some(id) = lua.coerce_number(spell.clone())? {
        return Ok(by_id(lua, id));
    }
    Ok(match spell {
        Value::String(name) if !name.as_bytes().is_empty() => {
            super::spell_named(lua, &name.to_string_lossy())
        }
        _ => None,
    })
}

/// The dispatcher's head ([`cast_head`]) and `TryCast`'s silent refusal of a passive (`0x6e4bb2`):
/// whether the slot is cast at all.
fn casts(lua: &Lua, spell: NamedSpell) -> bool {
    let book = if spell.pet {
        BOOKTYPE_PET
    } else {
        BOOKTYPE_SPELL
    };
    !cast_head(lua, spell.slot, book) && (spell.pet || !spell.passive)
}

/// `CastCore`, `DispatchSlot` and `FinishAtUnit`: `spell` at `target`, its targeting cursor settled
/// as `finish` says, or with no target as a cast by hand aims it. False for a unit out of view or
/// one that does not take the spell, and for a spell neither book holds; a cast refused for another
/// reason shows its line, and is true.
pub(super) fn cast_at(
    lua: &Lua,
    spell: Option<NamedSpell>,
    target: Option<u64>,
    finish: Finish,
) -> mlua::Result<bool> {
    if let Some(guid) = target {
        if !held(lua, guid) {
            return Ok(false);
        }
        if finish == Finish::Place {
            stop(lua)?;
        }
    }
    let Some(spell) = spell else {
        return Ok(false);
    };
    if !casts(lua, spell) {
        return Ok(true);
    }
    let spell_id = spell.spell_id;
    let call = match (spell.pet, target) {
        (true, None) => ScriptCall::CastPetSpell {
            spell_id,
            on_self: false,
        },
        (true, Some(target)) => ScriptCall::PfuiClick(ClickAction::PetSpell { spell_id, target }),
        (false, None) => ScriptCall::CastSpell {
            spell_id,
            on_self: false,
            may_cast: may_cast(lua),
        },
        (false, Some(target)) => ScriptCall::PfuiClick(ClickAction::CastAt {
            spell_id,
            target,
            finish,
        }),
    };
    Ok(submit(lua, call)? != Some(false))
}

/// `CastAtCursor`: `spell` on the ground under the cursor, any other spell as a cast by hand aims
/// it. Whether it landed on that ground; a spell the queue took has not yet.
pub(super) fn cast_at_cursor(lua: &Lua, spell: Option<NamedSpell>) -> mlua::Result<bool> {
    stop(lua)?;
    let Some(spell) = spell.filter(|spell| casts(lua, *spell)) else {
        return Ok(false);
    };
    let spell_id = spell.spell_id;
    let call = if spell.pet {
        ScriptCall::CastPetSpell {
            spell_id,
            on_self: false,
        }
    } else {
        ScriptCall::PfuiClick(ClickAction::GroundSpell {
            spell_id,
            point: super::macro_verbs::cursor_point(lua),
            quick: false,
        })
    };
    Ok(submit(lua, call)? == Some(true))
}
