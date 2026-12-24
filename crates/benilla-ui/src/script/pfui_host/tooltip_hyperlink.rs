//! `GameTooltip:SetHyperlink(link)` takes a full chat link and the `spell:`, `quest:` and
//! `trade:` links of later clients. The stock binding knows `item:` and `enchant:` at the start
//! of its argument and raises "Unknown link type" for the rest, a whole link such as
//! `|cff9d9d9d|Hitem:7073:0:0:0|h[Broken Fang]|h|r` included.
//!
//! - A full link is reduced to its payload, the text between `|H` and `|h`.
//! - `spell:<spellID>` builds the spell's tooltip with its rank; an id of 0 or less clears the
//!   tooltip.
//! - `enchant:<spellID>` of a trade-skill recipe (`SPELL_ATTR_TRADESPELL`) builds the same spell
//!   tooltip; the stock test takes only Enchanting's craft spells. Craft spells stay the stock's.
//! - `quest:<questID>[:level]` shows the quest's title and its objectives text, expanded as the
//!   quest log shows it, from the quest cache; a quest the cache lacks leaves the tooltip empty
//!   and asks the server, and the next call after the answer shows it.
//! - `trade:` goes on to the profession window ([`super::tooltip_subjects`]).
//! - Everything else is the stock binding's, run on the payload.
//!
//! Prefixes match without case, as the stock `item:` test does.
//!
//! Follows ClassicAPI's `tooltip/Hyperlink.cpp`.

use std::rc::Rc;

use mlua::{Function, IntoLuaMulti, Lua, MultiValue, Table, Value};

use crate::script::{Model, RecordAsk};

/// Whether a spell is a trade-skill recipe, from the layer's spell catalog; none until it is
/// seated ([`set_trade_spells`]).
struct TradeSpells(Rc<dyn Fn(u32) -> bool>);

/// Seats the catalog's `SPELL_ATTR_TRADESPELL` test.
pub fn set_trade_spells(lua: &Lua, is_trade_spell: impl Fn(u32) -> bool + 'static) {
    lua.set_app_data(TradeSpells(Rc::new(is_trade_spell)));
}

/// `HIGHLIGHT_FONT_COLOR` and `NORMAL_FONT_COLOR` (`ui/ColorData.h`), the title's and the text's.
const TITLE: (f64, f64, f64) = (1.0, 1.0, 1.0);
const TEXT: (f64, f64, f64) = (1.0, 210.0 / 255.0, 0.0);

/// `len > n` and the first `n` bytes equal without case (`HasPrefix`).
fn has_prefix(payload: &str, prefix: &str) -> bool {
    payload.len() > prefix.len()
        && payload.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// C's `atoi`: blanks, a sign, then digits; 0 with none.
fn atoi(text: &str) -> i64 {
    let text = text.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let value = digits
        .bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0i64, |n, c| {
            n.saturating_mul(10).saturating_add(i64::from(c - b'0'))
        });
    if negative {
        -value
    } else {
        value
    }
}

/// The tooltip class's own `method` on `this`, its returns dropped: a method an addon put on the
/// tooltip does not run, as the DLL calls the engine's functions.
fn call(lua: &Lua, this: &Table, method: &str, args: impl IntoLuaMulti) -> mlua::Result<()> {
    let methods: Table = lua.named_registry_value(crate::script::tooltip::REG_TOOLTIP_METHODS)?;
    let method: Function = methods.get(method)?;
    let mut all = vec![Value::Table(this.clone())];
    all.extend(args.into_lua_multi(lua)?);
    method.call::<MultiValue>(MultiValue::from_vec(all))?;
    Ok(())
}

/// `ShowQuest`: the tooltip cleared, then the cached quest's title and objectives.
fn show_quest(lua: &Lua, this: &Table, quest: u32) -> mlua::Result<()> {
    call(lua, this, "ClearLines", ())?;
    if quest == 0 {
        return Ok(());
    }
    let record = {
        let model = lua.app_data_ref::<Model>().expect("model");
        model
            .quest_store
            .records
            .get(&quest)
            .map(|record| (record.title.clone(), record.objectives_text.clone()))
    };
    let Some((title, objectives)) = record else {
        let _ = crate::script::calls::ask(lua, RecordAsk::QuestRecord(quest));
        return Ok(());
    };
    if title.is_empty() {
        return Ok(());
    }
    call(lua, this, "AddLine", (title, TITLE.0, TITLE.1, TITLE.2))?;
    if !objectives.is_empty() {
        let (_, text) = crate::script::quest_live::text(lua, "", &objectives);
        call(lua, this, "AddLine", (text, TEXT.0, TEXT.1, TEXT.2, 1))?;
    }
    call(lua, this, "Show", ())
}

/// Wraps the tooltip class's `SetHyperlink`, over the subjects' wrapper.
pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let methods: Table = lua.named_registry_value(crate::script::tooltip::REG_TOOLTIP_METHODS)?;
    let original: Function = methods.get("SetHyperlink")?;
    methods.set(
        "SetHyperlink",
        lua.create_function(move |lua, args: MultiValue| {
            // `lua_isstring`: a string or a number; a number names no link of the layer's.
            let link = match args.get(1) {
                Some(Value::String(link)) => link.to_string_lossy(),
                _ => return original.call::<MultiValue>(args),
            };
            let this: Table = match args.front() {
                Some(Value::Table(this)) => this.clone(),
                _ => return original.call::<MultiValue>(args),
            };
            let payload = match link.find("|H") {
                Some(open) => {
                    let rest = &link[open + 2..];
                    &rest[..rest.find("|h").unwrap_or(rest.len())]
                }
                None => link.as_str(),
            };
            if has_prefix(payload, "spell:") {
                let spell = atoi(&payload[6..]);
                if spell > 0 {
                    crate::script::tooltip_spell::pfui::show_by_id(lua, &this, spell)?;
                } else {
                    call(lua, &this, "ClearLines", ())?;
                }
                return Ok(MultiValue::new());
            }
            if has_prefix(payload, "enchant:") {
                let spell = atoi(&payload[8..]);
                let recipe = u32::try_from(spell).is_ok_and(|spell| {
                    lua.app_data_ref::<TradeSpells>()
                        .is_some_and(|test| (test.0)(spell))
                });
                if recipe {
                    crate::script::tooltip_spell::pfui::show_by_id(lua, &this, spell)?;
                    return Ok(MultiValue::new());
                }
            }
            if has_prefix(payload, "quest:") {
                // `strtoul`: a negative id wraps, and names no quest.
                show_quest(lua, &this, atoi(&payload[6..]) as u32)?;
                return Ok(MultiValue::new());
            }
            // The profession window's reader takes the prefix as written in lower case.
            let payload = if has_prefix(payload, "trade:") {
                format!("trade:{}", &payload[6..])
            } else {
                payload.to_owned()
            };
            if payload == link {
                return original.call::<MultiValue>(args);
            }
            let mut args: Vec<Value> = args.into_iter().collect();
            args[1] = Value::String(lua.create_string(&payload)?);
            original.call::<MultiValue>(MultiValue::from_vec(args))
        })?,
    )
}
