//! Gameplay queries read snapshots built with the engine's stock spell calculations.
//!
//! Follows ClassicAPI's `spell/InRange.cpp`, `spell/Usable.cpp`, `spell/Cooldown.cpp`.

use benilla_ui::script::pfui_host::spell_effective::SpellInRangeQuery;
use benilla_ui::script::pfui_host::{self, units};
use benilla_ui::script::{CooldownQuery, GlobalCooldownQuery};
use mlua::{Lua, Table, Value};
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub struct Cost {
    pub kind: i32,
    /// The engine's cost on the stored scale (rage in tenths).
    pub amount: u32,
    pub percent: u32,
}

pub type Cooldown = (i64, u32, bool);
pub type RangeQuery = Box<dyn Fn(u32, u64) -> Option<bool>>;

#[derive(Default)]
struct Runtime {
    costs: HashMap<u32, Cost>,
    cooldowns: HashMap<u32, Cooldown>,
    /// How often [`set_cooldowns`] replaced the table: it holds a row per catalog spell, so the
    /// host's feed must not rebuild it every frame.
    cooldown_feeds: u64,
    usable: HashMap<u32, (bool, bool)>,
    range: Option<RangeQuery>,
}

/// Whether this VM carries the spell getters: without them nothing reads the snapshots, and the
/// host's feed skips building them.
pub fn installed(lua: &Lua) -> bool {
    lua.app_data_ref::<Runtime>().is_some()
}

pub fn set_costs(lua: &Lua, costs: HashMap<u32, Cost>) {
    if let Some(mut state) = lua.app_data_mut::<Runtime>() {
        state.costs = costs;
    }
}
/// The rows `GetSpellCooldown` answers from where no host is lent to ask, and its list of the
/// spells it knows: with a host it reads the list as of the call, so the rows need not follow it
/// frame by frame.
pub fn set_cooldowns(lua: &Lua, cooldowns: HashMap<u32, Cooldown>) {
    if let Some(mut state) = lua.app_data_mut::<Runtime>() {
        state.cooldowns = cooldowns;
        state.cooldown_feeds += 1;
    }
}
/// [`Runtime::cooldown_feeds`], for the host's tests.
pub fn cooldown_feeds(lua: &Lua) -> u64 {
    lua.app_data_ref::<Runtime>()
        .map_or(0, |state| state.cooldown_feeds)
}
pub fn set_usable(lua: &Lua, usable: HashMap<u32, (bool, bool)>) {
    if let Some(mut state) = lua.app_data_mut::<Runtime>() {
        state.usable = usable;
    }
}
pub fn set_range_query(lua: &Lua, range: Option<RangeQuery>) {
    if let Some(mut state) = lua.app_data_mut::<Runtime>() {
        state.range = range;
    }
}

/// `Spell::Usable::Compute`: `(usable, noMana)` for spell `id`. A pet-book slot (`pet`) takes the
/// pet's path (`ComputePet`); a spell the player's book lacks and the pet's holds does too; any
/// other the player's verdict. Both are asked at the call, the feed's row where no host is lent.
pub(crate) fn usable(lua: &Lua, id: u32, pet: bool) -> (bool, bool) {
    if pet || benilla_ui::script::pfui_host::pet_book_spell(lua, id) {
        return benilla_ui::script::live::ask(
            lua,
            &benilla_ui::script::pfui_host::PetSpellUsableQuery(id),
        )
        .unwrap_or((false, false));
    }
    benilla_ui::script::live::ask(lua, &pfui_host::SpellUsableQuery(id)).unwrap_or_else(|| {
        lua.app_data_ref::<Runtime>()
            .expect("spell runtime")
            .usable
            .get(&id)
            .copied()
            .unwrap_or((false, false))
    })
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Runtime::default());
    let api: Table = lua.globals().get("C_Spell")?;
    api.set(
        "GetSpellPowerCost",
        lua.create_function(|lua, input: Value| {
            let Some(id) = units::spell_identifier(lua, input)? else {
                return Ok(None);
            };
            let row = lua
                .app_data_ref::<Runtime>()
                .expect("spell runtime")
                .costs
                .get(&id)
                .copied();
            let Some(mut cost) = row else {
                return Ok(None);
            };
            // The player's cost as of the call; the fed row's where no host is lent.
            if let Some(now) = pfui_host::spell_effective::spell_effective(lua, id) {
                cost.amount = u32::try_from(now.cost).unwrap_or(0);
            }
            // The engine's cost is stored (rage in tenths); the getter shows it on the display
            // scale, `0x6e7130`'s table.
            let divisor = match cost.kind {
                1 => 10,
                4 => 1000,
                _ => 1,
            };
            let amount = cost.amount / divisor;
            if amount == 0 && cost.percent == 0 {
                return Ok(None);
            }
            let entry = lua.create_table()?;
            let kind = units::power_type_of_slot(cost.kind);
            entry.set("type", kind)?;
            entry.set("name", units::power_type_token(kind))?;
            entry.set("cost", amount)?;
            entry.set("minCost", amount)?;
            entry.set("costPercent", cost.percent)?;
            entry.set("costPerSec", 0)?;
            entry.set("requiredAuraID", 0)?;
            entry.set("hasRequiredAura", false)?;
            let result = lua.create_table()?;
            result.set(1, entry)?;
            Ok(Some(result))
        })?,
    )?;
    api.set(
        "GetSpellCooldown",
        lua.create_function(|lua, input: Value| {
            let Some(id) = units::spell_identifier(lua, input)? else {
                return Ok(None);
            };
            // `FindSpellbookSlot`: a spell in the pet's book alone reads the pet's list.
            let pet = benilla_ui::script::pfui_host::pet_book_spell(lua, id);
            let (start, duration, enabled) = if pet {
                // `0x6e2ea0` on the pet's list; a cold spell's empty answer is no cooldown.
                match benilla_ui::script::live::ask(lua, &CooldownQuery::PetSpell(id)) {
                    Some(live) => live.unwrap_or((0, 0, true)),
                    None => return Ok(None),
                }
            } else {
                let fed = lua
                    .app_data_ref::<Runtime>()
                    .expect("spell runtime")
                    .cooldowns
                    .get(&id)
                    .copied();
                // No row: a spell the catalog lacks.
                let Some(fed) = fed else {
                    return Ok(None);
                };
                // The player's list as of this call, as the stock `GetSpellCooldown` reads it
                // (`CooldownQuery::Spell`); the fed row where no host is lent.
                benilla_ui::script::live::ask(lua, &CooldownQuery::Spell(id))
                    .map_or(fed, |live| live.unwrap_or((0, 0, true)))
            };
            let now = pfui_host::now(lua);
            let (start, duration) =
                if enabled && now >= (start as f64 + f64::from(duration)) / 1000.0 {
                    (0.0, 0.0)
                } else {
                    (start as f64 / 1000.0, f64::from(duration) / 1000.0)
                };
            let result = lua.create_table()?;
            result.set("startTime", start)?;
            result.set("duration", duration)?;
            result.set("isEnabled", enabled)?;
            result.set("modRate", 1.0)?;
            // Where no host is lent, no global leg is known.
            let global = duration > 0.0
                && benilla_ui::script::live::ask(lua, &GlobalCooldownQuery(id, pet))
                    .unwrap_or(false);
            result.set("isOnGCD", global)?;
            Ok(Some(result))
        })?,
    )?;
    api.set(
        "IsSpellUsable",
        lua.create_function(|lua, input: Value| {
            let Some(id) = units::spell_identifier(lua, input)? else {
                return Ok((false, false));
            };
            Ok(usable(lua, id, false))
        })?,
    )?;
    api.set(
        "IsSpellInRange",
        lua.create_function(|lua, (input, token): (Value, Value)| {
            // `IsString`: a number names a unit as its text; anything else is no unit, no answer.
            let token = match token {
                Value::String(s) => s.to_str()?.to_string(),
                Value::Integer(n) => n.to_string(),
                Value::Number(n) => n.to_string(),
                _ => return Ok(None),
            };
            let Some(guid) = units::guid(lua, &token)? else {
                return Ok(None);
            };
            // `Spell::Arg::Resolve`: an ID takes its book from the host; a name the book the
            // resolver found it in.
            let (id, pet) = units::spell_arg(lua, &input)?;
            let Some(spell) = u32::try_from(id).ok().filter(|id| *id > 0) else {
                return Ok(None);
            };
            let query = SpellInRangeQuery { spell, guid, pet };
            if let Some(answer) = benilla_ui::script::live::ask(lua, &query) {
                return Ok(answer);
            }
            // With no host lent, the frame's measure from the player, ungated.
            let state = lua.app_data_ref::<Runtime>().expect("spell runtime");
            Ok(state.range.as_ref().and_then(|range| range(spell, guid)))
        })?,
    )
}
