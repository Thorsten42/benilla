//! `GetAverageItemLevel()` and `PLAYER_AVG_ITEM_LEVEL_UPDATE`: 4.3.4's calculation over what the
//! player carries. The last complete answer stands where a later server sends a player field:
//! every call computes it again, and the event comes at the end of the frame in which it changed,
//! whether a call found the change or the watch over the calculation's inputs did.
//!
//! Follows ClassicAPI's `item/AverageLevel.cpp`.

use std::collections::HashSet;

use mlua::Lua;

use super::spell_state::CarriedItemsQuery;
use crate::script::live::ask;
use crate::script::requirements::{no_player, ProficiencyQuery, ReqHead, ReqHeadQuery};
use crate::script::Model;

const UPDATE: &str = "PLAYER_AVG_ITEM_LEVEL_UPDATE";

/// The last worn slot of the player's list, from 0, the tabard's.
const LAST_WORN: u8 = 18;
/// Dual Wield, which `Spell::Known::CanDualWield` looks for.
const DUAL_WIELD: u32 = 674;

// An item's `InventoryType`.
const CHEST: usize = 5;
const FINGER: usize = 11;
const TRINKET: usize = 12;
const WEAPON: usize = 13;
const SHIELD: usize = 14;
const RANGED: usize = 15;
const TWO_HANDED: usize = 17;
const ROBE: usize = 20;
const MAIN_HAND: usize = 21;
const OFF_HAND: usize = 22;
const HOLDABLE: usize = 23;
const THROWN: usize = 25;
const RANGED_RIGHT: usize = 26;
const RELIC: usize = 28;
const TYPES: usize = 29;
/// The types that count for the place they name alone; a shirt, a tabard, ammunition and a bag
/// count for none.
const PLACES: [usize; 11] = [1, 2, 3, 6, 7, 8, 9, 10, FINGER, TRINKET, 16];

/// The inputs of the calculation that no event tells of: the player's level, honor rank and
/// medals, and the weapon and armor proficiencies.
type QuietInputs = (Option<ReqHead>, [Option<u32>; 2]);

/// The answer and what it waits for, for the life of the process as the DLL's statics are, so a
/// `/reload` finds the answer it left.
#[derive(Default)]
struct State {
    /// The last complete answer, over everything carried and over what is worn.
    total: f32,
    worn: f32,
    /// The items whose records the last calculation asked for and that have not landed.
    waiting: HashSet<u32>,
    /// A load of this wait failed.
    failed: bool,
    /// An input changed since the last calculation.
    dirty: bool,
    /// The answer changed since the event last fired.
    changed: bool,
    quiet: Option<QuietInputs>,
}

fn state<R>(lua: &Lua, f: impl FnOnce(&mut State) -> R) -> R {
    super::session::with(lua, f)
}

/// The best item level per inventory type, and the second best of the types that fill two places.
#[derive(Default)]
struct Levels {
    best: [i32; TYPES],
    second: [i32; TYPES],
}

impl Levels {
    /// `UpdateBestItemLevel`.
    fn add(&mut self, kind: usize, level: i32) {
        let Some(best) = self.best.get_mut(kind) else {
            return;
        };
        let runner_up = level.min(*best);
        *best = level.max(*best);
        if matches!(kind, FINGER | TRINKET | WEAPON) {
            self.second[kind] = self.second[kind].max(runner_up);
        }
    }

    /// The better of 17 places with a main and an off hand and 16 with a two-hander.
    fn average(&self, dual_wield: bool) -> f32 {
        let best = |kinds: &[usize]| kinds.iter().map(|&kind| self.best[kind]).max().unwrap_or(0);
        let (main, off) = if dual_wield {
            let mut weapons = [
                best(&[MAIN_HAND]),
                best(&[SHIELD, OFF_HAND, HOLDABLE]),
                best(&[WEAPON]),
                self.second[WEAPON],
            ];
            weapons.sort_unstable_by(|a, b| b.cmp(a));
            (weapons[0], weapons[1])
        } else {
            (best(&[MAIN_HAND, WEAPON]), best(&[HOLDABLE, SHIELD]))
        };
        let rest = PLACES.iter().map(|&kind| self.best[kind]).sum::<i32>()
            + best(&[CHEST, ROBE])
            + self.second[FINGER]
            + self.second[TRINKET]
            + best(&[RANGED_RIGHT, RELIC, THROWN, RANGED]);
        let one_handed = (rest + main + off) as f32 * (1.0 / 17.0);
        let two_handed = (rest + self.best[TWO_HANDED]) as f32 * (1.0 / 16.0);
        one_handed.max(two_handed)
    }
}

#[derive(Default)]
struct Walk {
    levels: Levels,
    /// A record is missing.
    incomplete: bool,
}

/// What the walk reads of an item's record.
struct Piece {
    /// The player can use it, and it has an inventory type.
    usable: bool,
    kind: usize,
    level: i32,
}

impl Walk {
    /// `RecordOrWait`: item `id`'s record, or none once it is asked for and the wait noted.
    fn piece(&mut self, lua: &Lua, id: u32) -> Option<Piece> {
        if id == 0 {
            return None;
        }
        if super::items::record_or_request(lua, id).is_none() {
            self.incomplete = true;
            state(lua, |s| s.waiting.insert(id));
            return None;
        }
        let model = lua.app_data_ref::<Model>()?;
        let record = model.item_templates.get(&id)?;
        Some(Piece {
            usable: record.inventory_type != 0
                && crate::script::item_stats::record_refusal(lua, &model, record).is_none(),
            kind: record.inventory_type as usize,
            level: record.item_level as i32,
        })
    }

    fn add(&mut self, piece: &Piece) {
        if piece.usable {
            self.levels.add(piece.kind, piece.level);
        }
    }
}

/// `CalculateAverageItemLevel` over what is worn or everything carried; `None` while a record is
/// missing. A container counts by what it holds, and one whose own record is still out is looked
/// into all the same, so that its contents' records are asked for in the same pass.
fn calculate(lua: &Lua, carried: &[(u8, u32, Option<Vec<u32>>)], worn_only: bool) -> Option<f32> {
    let mut walk = Walk::default();
    for (slot, id, contents) in carried {
        if worn_only && *slot > LAST_WORN {
            continue;
        }
        let own = walk.piece(lua, *id);
        match (own, contents) {
            (Some(own), None) => walk.add(&own),
            (own, Some(contents)) if own.as_ref().is_none_or(|own| own.usable) => {
                for id in contents {
                    if let Some(piece) = walk.piece(lua, *id) {
                        walk.add(&piece);
                    }
                }
            }
            _ => {}
        }
    }
    let dual_wield = super::units::knows_spell(lua, DUAL_WIELD);
    (!walk.incomplete).then(|| walk.levels.average(dual_wield))
}

/// Compute again. A complete answer is stored, and noted for the event when it differs; while
/// records are out nothing is computed, and a change waits for them.
fn refresh(lua: &Lua) {
    if no_player(lua) || state(lua, |s| !s.waiting.is_empty()) {
        return;
    }
    let Some(carried) = ask(lua, &CarriedItemsQuery) else {
        return;
    };
    state(lua, |s| s.dirty = false);
    let Some(total) = calculate(lua, &carried, false) else {
        return;
    };
    let Some(worn) = calculate(lua, &carried, true) else {
        return;
    };
    state(lua, |s| {
        s.changed |= (total, worn) != (s.total, s.worn);
        (s.total, s.worn) = (total, worn);
    });
}

/// An input of the calculation changed.
pub(super) fn mark(lua: &Lua) {
    state(lua, |s| s.dirty = true);
}

/// A record landed, or the server refused it. The last one of a wait computes again; a wait with
/// a refusal in it does not, because it would only ask for the refused one once more, every time.
pub(super) fn landed(lua: &Lua, item: u32, success: bool) {
    state(lua, |s| {
        if !s.waiting.remove(&item) {
            return;
        }
        s.failed |= !success;
        if s.waiting.is_empty() {
            s.dirty |= !std::mem::take(&mut s.failed);
        }
    });
}

/// The world tick's end (`OnWorldTick`): compute again after an input changed, then tell of a
/// changed answer.
pub fn frame(lua: &Lua) {
    let head = ask(lua, &ReqHeadQuery);
    if head == Some(None) {
        return;
    }
    let quiet = (
        head.flatten(),
        [2, 4].map(|class| ask(lua, &ProficiencyQuery(class)).flatten()),
    );
    let dirty = state(lua, |s| {
        s.dirty |= s.quiet.replace(quiet).is_some_and(|was| was != quiet);
        s.dirty
    });
    if dirty {
        refresh(lua);
    }
    if state(lua, |s| std::mem::take(&mut s.changed)) {
        super::fire_pfui_event(lua, UPDATE, Vec::new());
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    // A new interface asks for the records anew, so a wait the last one left holds nothing up.
    state(lua, |s| {
        s.waiting.clear();
        s.failed = false;
    });
    lua.globals().set(
        "GetAverageItemLevel",
        lua.create_function(|lua, _: mlua::MultiValue| {
            refresh(lua);
            // The third is the PvP average: 1.12's items have no PvP level of their own.
            Ok(state(lua, |s| {
                (f64::from(s.total), f64::from(s.worn), f64::from(s.total))
            }))
        })?,
    )?;
    // The inputs an event tells of; the bags and the worn slots call [`mark`] themselves.
    lua.load(
        "local mark=... local f=CreateFrame('Frame') f:RegisterEvent('PLAYER_ENTERING_WORLD') \
         f:RegisterEvent('SKILL_LINES_CHANGED') f:RegisterEvent('SPELLS_CHANGED') \
         f:RegisterEvent('UPDATE_FACTION') f:SetScript('OnEvent',function() mark() end)",
    )
    .set_name("@benilla-pfui/average-level.lua")
    .call(lua.create_function(|lua, ()| {
        mark(lua);
        Ok(())
    })?)
}
