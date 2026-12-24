//! `GameTooltip:SetSpellByID` and `AddSpellByID` through the stock spell builder, and the aura
//! setters (`SetUnitAura` and the `ByAuraInstanceID` forms) through the stock aura build, each
//! with the time-left line the DLL adds under an aura with a known end.
//!
//! Follows ClassicAPI's `unit/Tooltip.cpp`, `spell/Tooltip.cpp`.

use crate::script::binding_abi;
use crate::script::pfui_host::auras::{self, Aura};
use mlua::{Function, Lua, MultiValue, Table, Value};

/// `ObjectDisplayName`: the frame's name, else "<unnamed>".
fn display_name(this: &Table) -> mlua::Result<String> {
    let name = match this.get::<Option<Function>>("GetName")? {
        Some(get) => get.call::<Option<String>>(this)?,
        None => None,
    };
    Ok(name.unwrap_or_else(|| "<unnamed>".to_owned()))
}

/// 4.3.4's `Script_SetSpellByID` / `Script_AddSpellByID` (`SetOrAddSpellByID`): a number spell ID
/// from 0 up, else "Invalid spell ID in <name>:SetSpellByID" for both; `isPet` builds against the
/// pet and reads the pet's cooldown, `showSubtext` the rank column; the cooldown left goes to the
/// builder while it runs; 1 when the builder drew a line that changes, else nil.
fn spell_by_id(
    lua: &Lua,
    this: &Table,
    id: Value,
    pet: Value,
    subtext: Value,
    append: bool,
) -> mlua::Result<Value> {
    crate::script::object::frame_handle_of(lua, this)?;
    let spell_id = lua
        .coerce_number(id)
        .ok()
        .flatten()
        .map(binding_abi::ftol)
        .filter(|id| *id >= 0);
    let Some(spell_id) = spell_id else {
        return Err(mlua::Error::runtime(format!(
            "Invalid spell ID in {}:SetSpellByID",
            display_name(this)?
        )));
    };
    let spell_id = spell_id as u32;
    let pet = binding_abi::bool_or_default(Some(&pet), false);
    let show_rank = binding_abi::bool_or_default(Some(&subtext), false);
    let query = if pet {
        crate::script::cooldown_read::CooldownQuery::PetSpell(spell_id)
    } else {
        crate::script::cooldown_read::CooldownQuery::Spell(spell_id)
    };
    let cooldown = crate::script::cooldown_read::read_live(lua, query).flatten();
    let now = crate::script::clock::now(lua);
    let opts = crate::script::tooltip_spell::SpellRenderOpts {
        alt_caster: pet,
        show_rank,
        remaining_ms: crate::script::tooltip_spell::live_remaining_ms(cooldown, now),
        ..Default::default()
    };
    let live = if append {
        crate::script::tooltip_spell::append_spell(lua, this, spell_id, opts)?
    } else {
        crate::script::tooltip_spell::set_spell_flagged(lua, this, spell_id, None, opts)?
    };
    Ok(if live { Value::Integer(1) } else { Value::Nil })
}

/// `Spell::Tooltip::ShowByID`, which a spell link and another class's talent take: the stock
/// builder with the rank column and no cooldown; nothing for an id of 0 or less.
pub(in crate::script) fn show_by_id(lua: &Lua, this: &Table, spell_id: i64) -> mlua::Result<()> {
    let Some(spell_id) = u32::try_from(spell_id).ok().filter(|id| *id > 0) else {
        return Ok(());
    };
    let opts = crate::script::tooltip_spell::SpellRenderOpts {
        show_rank: true,
        ..Default::default()
    };
    crate::script::tooltip_spell::set_spell_flagged(lua, this, spell_id, None, opts)?;
    Ok(())
}

/// `CheckUnitAndNumber`: a table self, a string (or number) unit and a number index, else the
/// usage; the unit token and the index read by `(int)`.
fn unit_and_number(
    lua: &Lua,
    this: &Value,
    unit: Value,
    index: Value,
    usage: &str,
) -> mlua::Result<(String, i64)> {
    let fail = || mlua::Error::runtime(usage.to_owned());
    if !matches!(this, Value::Table(_)) {
        return Err(fail());
    }
    let token = match unit {
        Value::String(_) | Value::Integer(_) | Value::Number(_) => {
            lua.coerce_string(unit)?.ok_or_else(fail)?
        }
        _ => return Err(fail()),
    };
    let index = lua.coerce_number(index)?.ok_or_else(fail)?;
    Ok((
        token.to_string_lossy().to_string(),
        i64::from(binding_abi::ftol(index)),
    ))
}

/// A filter argument read only when it is a string (`FilterArg`).
fn filter_arg(filter: &Value) -> Option<String> {
    match filter {
        Value::String(s) => Some(s.to_string_lossy().to_string()),
        _ => None,
    }
}

/// `ShowSlot`: the aura's stock build, then the time-left line while its end is known, the
/// `GetTime` instant `UnitAura` reports (`SlotExpiration`).
fn show(lua: &Lua, this: &Table, aura: &Aura) -> mlua::Result<()> {
    let state = &aura.state;
    let remaining = (state.expiration_time > 0.0).then(|| {
        let now = crate::script::clock::now(lua);
        ((state.expiration_time - now) * 1000.0)
            .round()
            .clamp(0.0, f64::from(u32::MAX)) as u32
    });
    crate::script::tooltip_aura::set_unit_aura(lua, this, state, remaining)
}

/// Whether the filter's range is HARMFUL alone (`ParsedFilter::Range`); no filter is HELPFUL.
fn harmful_range(filter: Option<&str>) -> bool {
    let tokens = || {
        filter
            .unwrap_or("HELPFUL")
            .split(['|', ' '])
            .filter(|t| !t.is_empty())
    };
    tokens().any(|t| t.eq_ignore_ascii_case("HARMFUL"))
        && !tokens().any(|t| t.eq_ignore_ascii_case("HELPFUL"))
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let methods: Table = lua.named_registry_value(crate::script::tooltip::REG_TOOLTIP_METHODS)?;
    for (name, append) in [("SetSpellByID", false), ("AddSpellByID", true)] {
        methods.set(
            name,
            lua.create_function(
                move |lua, (this, id, pet, subtext): (Table, Value, Value, Value)| {
                    spell_by_id(lua, &this, id, pet, subtext, append)
                },
            )?,
        )?;
    }
    // 3.80.2's `SetUnitAura` (`FUN_141b45360`): the index counts the auras the whole filter
    // selects, in `GetAuraDataByIndex`'s order, so an index from `C_UnitAuras` opens the same
    // aura; no filter is HELPFUL; an index naming no aura leaves the tooltip as it was. A unit
    // with no live object hands the index to the stock setter of the filter's range.
    methods.set(
        "SetUnitAura",
        lua.create_function(
            |lua, (this, unit, index, filter): (Value, Value, Value, Value)| {
                let (token, index) = unit_and_number(
                    lua,
                    &this,
                    unit.clone(),
                    index,
                    "Usage: GameTooltip:SetUnitAura(\"unit\", index [, \"filter\"])",
                )?;
                let Value::Table(this) = this else {
                    unreachable!("checked")
                };
                let filter = filter_arg(&filter);
                if !auras::held(lua, &token) {
                    let method = if harmful_range(filter.as_deref()) {
                        "SetUnitDebuff"
                    } else {
                        "SetUnitBuff"
                    };
                    this.get::<Function>(method)?.call::<MultiValue>((
                        this.clone(),
                        unit,
                        index,
                    ))?;
                    return Ok(());
                }
                let nth = usize::try_from(index).ok().and_then(|i| i.checked_sub(1));
                let aura = nth.and_then(|nth| {
                    auras::list(lua, &token, filter.as_deref())
                        .into_iter()
                        .nth(nth)
                });
                if let Some(aura) = aura {
                    show(lua, &this, &aura)?;
                }
                Ok(())
            },
        )?,
    )?;
    // The `ByAuraInstanceID` forms (3.80.2's `FUN_141b45400` / `45680` / `45910`): the aura with
    // that instance ID, when the filter selects it. `SetUnitAura…`'s filter defaults to both
    // ranges; the Buff and Debuff forms put their range in place of the filter's and keep the
    // rest. An ID the filter rejects, or one no aura has, leaves the tooltip as it was.
    for (name, forced) in [
        ("SetUnitAuraByAuraInstanceID", None),
        ("SetUnitBuffByAuraInstanceID", Some("HELPFUL")),
        ("SetUnitDebuffByAuraInstanceID", Some("HARMFUL")),
    ] {
        let usage = format!("Usage: GameTooltip:{name}(\"unit\", auraInstanceID [, \"filter\"])");
        methods.set(
            name,
            lua.create_function(
                move |lua, (this, unit, id, filter): (Value, Value, Value, Value)| {
                    let (token, id) = unit_and_number(lua, &this, unit, id, &usage)?;
                    let Value::Table(this) = this else {
                        unreachable!("checked")
                    };
                    let mut filter = filter_arg(&filter).unwrap_or_default();
                    if let Some(range) = forced {
                        let rest: Vec<&str> = filter
                            .split(['|', ' '])
                            .filter(|t| {
                                !t.is_empty()
                                    && !t.eq_ignore_ascii_case("HELPFUL")
                                    && !t.eq_ignore_ascii_case("HARMFUL")
                            })
                            .collect();
                        filter = std::iter::once(range)
                            .chain(rest)
                            .collect::<Vec<_>>()
                            .join("|");
                    }
                    let Some(aura) = u32::try_from(id)
                        .ok()
                        .and_then(|id| auras::by_instance(lua, &token, id))
                    else {
                        return Ok(());
                    };
                    if !auras::selects(lua, &token, &aura, &filter) {
                        return Ok(());
                    }
                    show(lua, &this, &aura)
                },
            )?,
        )?;
    }
    Ok(())
}
