//! Nampower's functions over the player's own state: movement, casts and the running channel,
//! range and usability of a spell, raid marks, the mouseover, talents, auras and quests.
//!
//! Follows Nampower's `player_scripts.cpp`, `spell_scripts.cpp`, `unit_scripts.cpp`,
//! `quest_scripts.cpp`, `auras.cpp` and `misc_scripts.cpp`.

use super::nampower_records::{
    copies, guid_text, integer, result_table, spell_record, text, unit_guid, usage,
};
use benilla_ui::script::{
    live,
    pfui_host::{self, casts, frame_mouseover, quests, spell_state, units},
};
use mlua::{Lua, Value};

/// The questions the functions ask the host.
pub mod query {
    use benilla_ui::script::live::LiveQuery;

    /// The raid marks' units by mark, 0 for a free one.
    pub struct RaidBoard;
    impl LiveQuery for RaidBoard {
        type Answer = [u64; 8];
    }

    /// Whether a strike awaits its swing.
    pub struct StrikePending;
    impl LiveQuery for StrikePending {
        type Answer = bool;
    }

    /// The range pre-check `0x6e4440` for the player's spell on `target`, 0 for the selection: a
    /// target the spell's targets do not name passes.
    pub struct RangeCheck {
        pub spell: u32,
        pub target: u64,
    }
    impl LiveQuery for RangeCheck {
        type Answer = bool;
    }
}

const MOVING: u32 = 0x1 | 0x2 | 0x4 | 0x8 | 0x40 | 0x80 | 0x2000 | 0x4000 | 0x0400_0000;
const ROOTED: u32 = 0x1000;
const SWIMMING: u32 = 0x20_0000;

/// `Spell.dbc`'s words the functions read.
const ATTRIBUTES: usize = 6;
const ATTRIBUTES_EX: usize = 7;
const IMPLICIT_TARGET_A: usize = 82;
const APPLY_AURA: usize = 91;

const HIDDEN_CLIENTSIDE: u32 = 0x80;
const NO_AURA_ICON: u32 = 0x1000_0000;
/// The auras tracking creatures, resources and the stealthed.
const TRACKING: [u32; 3] = [44, 45, 151];

/// The first implicit targets a unit can be measured for; another answers -1.
const UNIT_TARGETS: [u32; 13] = [1, 5, 6, 21, 23, 25, 26, 35, 45, 53, 57, 61, 63];

/// The start of the channel `ChannelStopCastingNextTick` ends at its next tick, in ms.
struct StoppedChannel(f64);

/// Ends the running channel at its next tick for the queue, which releases into it from then on.
pub fn stop_channel(lua: &Lua) {
    if let Some(cast) = casts::player_cast(lua).filter(|cast| cast.channel) {
        lua.set_app_data(StoppedChannel(cast.start_ms));
    }
}

/// Whether the running channel, begun at `start_ms`, was told to end at its next tick.
pub fn channel_stopped(lua: &Lua, start_ms: f64) -> bool {
    lua.app_data_ref::<StoppedChannel>()
        .is_some_and(|stopped| stopped.0 == start_ms)
}

fn flag(on: bool) -> Option<i64> {
    on.then_some(1)
}

fn install_movement(lua: &Lua) -> mlua::Result<()> {
    for (name, mask) in [
        ("PlayerIsMoving", MOVING),
        ("PlayerIsRooted", ROOTED),
        ("PlayerIsSwimming", SWIMMING),
    ] {
        lua.globals().set(
            name,
            lua.create_function(move |lua, ()| {
                Ok(flag(units::player_move_flags(lua) & mask != 0))
            })?,
        )?;
    }
    Ok(())
}

/// The spell an ID or a book spell's name is; `verb` is the function the error advises.
fn spell_of(lua: &Lua, spell: &Value, verb: &str) -> mlua::Result<u32> {
    if let Some(id) = integer(lua, spell)? {
        return match u32::try_from(id) {
            Ok(0) => usage("Unable to parse spell id"),
            id => Ok(id.unwrap_or(u32::MAX)),
        };
    }
    let name = text(lua, spell, &format!("Usage: {verb}(spellName)"))?;
    match pfui_host::spell_named(lua, &name) {
        Some(spell) if spell.spell_id != 0 => Ok(spell.spell_id),
        _ => usage(&format!(
            "Unable to determine spell id from spell name, possibly because it isn't in your \
             spell book.  Try {verb}(SPELL_ID) instead"
        )),
    }
}

fn install_casts(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    // The cast slot, the spell awaiting its target, the auto-repeat spell, then 1 or 0 each:
    // casting, channeling, a strike awaiting its swing, attacking.
    globals.set(
        "GetCurrentCastingInfo",
        lua.create_function(|lua, ()| {
            let state = spell_state::cast_cells(lua);
            let cast = casts::player_cast(lua);
            let channeling = cast.as_ref().is_some_and(|cast| cast.channel);
            Ok((
                state.slot.unwrap_or(0),
                state.targeting.unwrap_or(0),
                state.auto_repeat.unwrap_or(0),
                i32::from(cast.is_some() && !channeling),
                i32::from(channeling),
                i32::from(live::ask(lua, &query::StrikePending).unwrap_or(false)),
                i32::from(state.attacking),
            ))
        })?,
    )?;
    globals.set(
        "ChannelStopCastingNextTick",
        lua.create_function(|lua, ()| {
            stop_channel(lua);
            Ok(())
        })?,
    )?;
    globals.set(
        "IsSpellInRange",
        lua.create_function(|lua, (spell, unit): (Value, Value)| {
            let spell = spell_of(lua, &spell, "IsSpellInRange")?;
            let Some(record) = spell_record(lua, spell) else {
                return usage("Spell not found");
            };
            if !UNIT_TARGETS.contains(&record.word(IMPLICIT_TARGET_A)) {
                return Ok(-1);
            }
            let unit = text(lua, &unit, "").unwrap_or_else(|_| "target".into());
            let target = unit_guid(lua, &unit)?.unwrap_or(0);
            match live::ask(lua, &query::RangeCheck { spell, target }) {
                Some(passes) => Ok(i32::from(passes)),
                None => usage("IsSpellInRange: active player not available"),
            }
        })?,
    )?;
    // Deviation: a spell the player does not know answers 0, 0, because the client keeps the
    // usable walk's verdict (`0x6e3d60`) for the known spells only.
    globals.set(
        "IsSpellUsable",
        lua.create_function(|lua, spell: Value| {
            let spell = spell_of(lua, &spell, "IsSpellUsable")?;
            if spell_record(lua, spell).is_none() {
                return usage("Spell not found");
            }
            let (usable, no_mana) = super::spell::usable(lua, spell, false);
            Ok((i32::from(usable), i32::from(no_mana)))
        })?,
    )
}

fn install_units(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    // Marks 1 to 8; a free one is no key.
    globals.set(
        "GetRaidTargets",
        lua.create_function(|lua, ()| {
            let marks = lua.create_table()?;
            let board = live::ask(lua, &query::RaidBoard).unwrap_or_default();
            for (mark, guid) in (1..).zip(board).filter(|(_, guid)| *guid != 0) {
                marks.raw_set(mark, guid_text(guid))?;
            }
            Ok(marks)
        })?,
    )?;
    // Deviation: the mark shows a frame later and fires `RAID_TARGET_UPDATE`, because the marks
    // are the group's, which takes a change once a frame and tells the unit frames of it by that
    // event; Nampower writes the client's array and redraws the nameplates alone. Index 0 clears
    // the unit's mark only: Nampower also reads and clears the word before its array.
    globals.set(
        "SetLocalRaidTargetIndex",
        lua.create_function(|lua, (unit, index): (Value, Value)| {
            const USAGE: &str = "Usage: SetLocalRaidTargetIndex(unitStr, raidTargetIndex)";
            let unit = text(lua, &unit, USAGE)?;
            let Some(index) = integer(lua, &index)? else {
                return usage(USAGE);
            };
            let Some(guid) =
                unit_guid(lua, &unit)?.filter(|guid| units::raw_unit(lua, *guid).is_some())
            else {
                return Ok(None);
            };
            let Some(mark) = u8::try_from(index).ok().filter(|mark| *mark <= 8) else {
                return usage("SetLocalRaidTargetIndex: raidTargetIndex must be in range 0-8");
            };
            units::mark_locally(lua, guid, mark)?;
            Ok(Some(index))
        })?,
    )?;
    globals.set(
        "SetMouseoverUnit",
        lua.create_function(|lua, unit: Value| {
            let unit = text(lua, &unit, "").ok();
            let guid = unit.and_then(|unit| pfui_host::auras::unit_guid(lua, &unit));
            Ok(flag(frame_mouseover::set(
                lua,
                guid.filter(|guid| *guid != 0),
            )))
        })?,
    )
}

fn install_talents(lua: &Lua) -> mlua::Result<()> {
    lua.globals().set(
        "LearnTalentRank",
        lua.create_function(|lua, (page, index, rank): (Value, Value, Value)| {
            const USAGE: &str = "Usage: LearnTalentRank(talentPage, talentIndex, rank)";
            let (Some(page), Some(index), Some(rank)) = (
                integer(lua, &page)?,
                integer(lua, &index)?,
                integer(lua, &rank)?,
            ) else {
                return usage(USAGE);
            };
            for (value, name, last) in [
                (page, "talentPage", 3),
                (index, "talentIndex", 32),
                (rank, "rank", 5),
            ] {
                if !(1..=last).contains(&value) {
                    return usage(&format!(
                        "LearnTalentRank: {name} must be in range 1-{last}"
                    ));
                }
            }
            let Some(talent) = spell_state::talent_at(lua, page as usize, index as usize) else {
                return usage("LearnTalentRank: talent index not present in selected tab");
            };
            spell_state::learn_talent(lua, talent.talent_id, rank as u32 - 1)?;
            Ok(1)
        })?,
    )
}

fn aura_hidden(lua: &Lua, spell: u32) -> bool {
    spell == 0
        || spell_record(lua, spell).is_some_and(|record| {
            record.word(ATTRIBUTES) & HIDDEN_CLIENTSIDE != 0
                || record.word(ATTRIBUTES_EX) & NO_AURA_ICON != 0
                || (0..3).any(|i| TRACKING.contains(&record.word(APPLY_AURA + i)))
        })
}

fn install_auras(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    globals.set(
        "IsAuraHidden",
        lua.create_function(|lua, spell: Value| {
            let Some(spell) = integer(lua, &spell)? else {
                return usage("Usage: IsAuraHidden(spellId)");
            };
            Ok(flag(aura_hidden(
                lua,
                u32::try_from(spell).unwrap_or(u32::MAX),
            )))
        })?,
    )?;
    globals.set(
        "CancelPlayerAuraSlot",
        lua.create_function(|lua, slot: Value| {
            let Some(slot) = integer(lua, &slot)? else {
                return usage("Usage: CancelPlayerAuraSlot(auraSlot)");
            };
            let Some(spell) = super::nampower::player_aura_at(lua, slot).filter(|_| slot < 32)
            else {
                return Ok(0);
            };
            let api: mlua::Table = lua.globals().get("C_Spell")?;
            api.get::<mlua::Function>("CancelSpellByID")?
                .call::<()>(spell)?;
            Ok(1)
        })?,
    )
}

fn install_quests(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    globals.set(
        "GetQuestLogQuestIds",
        lua.create_function(|lua, copy: Value| {
            let table = result_table(lua, "GetQuestLogQuestIds", "", copies(lua, &copy)?)?;
            let ids = quests::displayed_quests(lua);
            for stale in ids.len() + 1..=table.raw_len() {
                table.raw_set(stale, Value::Nil)?;
            }
            for (i, id) in (1..).zip(ids) {
                table.raw_set(i, id)?;
            }
            Ok(table)
        })?,
    )?;
    globals.set(
        "GetQuestDialogQuestId",
        lua.create_function(|lua, ()| Ok(quests::dialog_quest(lua)))?,
    )
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    install_movement(lua)?;
    install_casts(lua)?;
    install_units(lua)?;
    install_talents(lua)?;
    install_auras(lua)?;
    install_quests(lua)?;
    // The combat log's file takes each line unbuffered, so there is nothing to flush.
    lua.globals()
        .set("CombatLogFlush", lua.create_function(|_, ()| Ok(()))?)
}

#[cfg(test)]
#[path = "nampower_player_tests.rs"]
mod tests;
