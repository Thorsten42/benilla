//! `C_GossipInfo` and the gossip counts, as ClassicAPI serves them over 1.12's gossip state
//! (`gossip/Info.cpp`): the open window's options and quest rows as 3.80.2's tables, and selectors
//! by option or quest id that hand the stock selectors the row's place.
//!
//! The rows are the gossip message's own (`0xbbbe90` options, `0xbb74c0` quests), which the host
//! answers at the call ([`GossipInfoQuery`]): the stock getters' [`super::super::GossipQuery`]
//! drops the wire option index, the icon number and the quest id these tables carry. A window is
//! live from its message until its close, and not while its text query is still out (the
//! engine's pending latch, which its own option selector tests); outside one every list is empty
//! and every selector does nothing.
//!
//! A quest greeting (`SMSG_QUESTGIVER_QUEST_LIST`) is served too while no gossip window is live
//! and the questgiver window is open for the greeting's NPC: its quest lists, `GetText` (the
//! greeting's text) and the quest selectors (the stock greeting selectors); it has no options.
//! `questInfoID` is the cached quest record's `QuestInfo` id, 0 when not cached. The gossip point
//! of interest is the guard's marker ([`GossipPoiQuery`]); its getters are the layer crate's,
//! which holds the map rows.
//!
//! Follows ClassicAPI's `gossip/Info.cpp` and `gossip/Poi.cpp`.

use mlua::{Lua, Table, Value};

use crate::script::live::{ask, LiveQuery};

/// The open gossip window's rows as the message wrote them, `None` with no live window.
pub struct GossipInfoQuery;

/// One live gossip window or quest greeting.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GossipInfo {
    /// `(wire index, icon, label)` per used slot, in slot order; none for a greeting.
    pub options: Vec<(u32, u8, String)>,
    /// `(quest id, dialog-status icon, level, title, QuestInfo id)` per row, in packet order.
    pub quests: Vec<(u32, u32, u32, String, u32)>,
    /// A quest greeting's session, not a gossip window's.
    pub greeting: bool,
}

impl LiveQuery for GossipInfoQuery {
    type Answer = Option<GossipInfo>;
}

/// The live gossip marker (`SMSG_GOSSIP_POI`'s static blip, `gossip/Poi.cpp`), `None` while none
/// is set.
pub struct GossipPoiQuery;

/// The marker's record: world `x`, `y`, the map it was given on, its icon, the wire's flags and
/// its name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GossipPoi {
    pub x: f32,
    pub y: f32,
    pub map: u32,
    pub icon: u32,
    pub flags: u32,
    pub name: String,
}

impl LiveQuery for GossipPoiQuery {
    type Answer = Option<GossipPoi>;
}

/// The live marker at the call.
pub fn gossip_poi(lua: &Lua) -> Option<GossipPoi> {
    ask(lua, &GossipPoiQuery).flatten()
}

fn live(lua: &Lua) -> Option<GossipInfo> {
    ask(lua, &GossipInfoQuery).flatten()
}

/// `IsActiveQuest` (`0x4e2430`'s filter): icons 3 and 4 are active, the rest available.
fn is_active(icon: u32) -> bool {
    icon == 3 || icon == 4
}

/// The quest log's grey test: the player is more than `GetQuestGreenRange()` levels above it.
fn is_trivial(lua: &Lua, level: u32) -> mlua::Result<bool> {
    let g = lua.globals();
    let player: i64 = g
        .get::<mlua::Function>("UnitLevel")?
        .call::<Option<i64>>("player")?
        .unwrap_or(0);
    let gap: i64 = g
        .get::<mlua::Function>("GetQuestGreenRange")?
        .call::<Option<i64>>(())?
        .unwrap_or(0);
    Ok(player - i64::from(level) > gap)
}

fn quest_list(lua: &Lua, active: bool) -> mlua::Result<Table> {
    let out = lua.create_table()?;
    let Some(info) = live(lua) else {
        return Ok(out);
    };
    for (id, icon, level, title, quest_info) in
        info.quests.iter().filter(|q| is_active(q.1) == active)
    {
        let row = lua.create_table()?;
        row.set("title", title.as_str())?;
        row.set("questLevel", *level)?;
        row.set("isTrivial", is_trivial(lua, *level)?)?;
        row.set("frequency", 0)?;
        row.set("repeatable", false)?;
        // Only an active row carries it: icon 4 is the server's "ready to turn in".
        if active {
            row.set("isComplete", *icon == 4)?;
        }
        row.set("isLegendary", false)?;
        row.set("isIgnored", false)?;
        row.set("questID", *id)?;
        row.set("isImportant", false)?;
        row.set("isMeta", false)?;
        row.set("questInfoID", *quest_info)?;
        out.raw_set(out.raw_len() + 1, row)?;
    }
    Ok(out)
}

fn count_quests(lua: &Lua, active: bool) -> usize {
    live(lua).map_or(0, |info| {
        info.quests
            .iter()
            .filter(|q| is_active(q.1) == active)
            .count()
    })
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        Value::String(s) => s.to_str().ok()?.trim().parse().ok(),
        _ => None,
    }
}

/// Call the stock selector `name` with the row's 1-based place and the rest of the arguments.
fn select(lua: &Lua, name: &str, place: usize, code: Value) -> mlua::Result<()> {
    lua.globals()
        .get::<mlua::Function>(name)?
        .call::<()>((place, code))
}

fn select_quest(lua: &Lua, id: Value, active: bool, usage: &str) -> mlua::Result<()> {
    let Some(target) = number(&id) else {
        return Err(mlua::Error::runtime(usage));
    };
    let Some(info) = live(lua) else {
        return Ok(());
    };
    let place = info
        .quests
        .iter()
        .filter(|q| is_active(q.1) == active)
        .position(|q| f64::from(q.0) == target.trunc());
    if let Some(place) = place {
        let name = match (info.greeting, active) {
            (false, true) => "SelectGossipActiveQuest",
            (false, false) => "SelectGossipAvailableQuest",
            (true, true) => "SelectActiveQuest",
            (true, false) => "SelectAvailableQuest",
        };
        select(lua, name, place + 1, Value::Nil)?;
    }
    Ok(())
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    let ns = match g.get::<Value>("C_GossipInfo")? {
        Value::Table(t) => t,
        _ => {
            let t = lua.create_table()?;
            g.set("C_GossipInfo", t.clone())?;
            t
        }
    };
    // The greeting buffer the stock getter reads, kept past the close: the quest greeting's while
    // only its session is live, else the gossip window's.
    ns.set(
        "GetText",
        lua.create_function(|lua, ()| {
            let getter = if live(lua).is_some_and(|info| info.greeting) {
                "GetGreetingText"
            } else {
                "GetGossipText"
            };
            lua.globals()
                .get::<mlua::Function>(getter)?
                .call::<Value>(())
        })?,
    )?;
    ns.set(
        "GetOptions",
        lua.create_function(|lua, ()| {
            let out = lua.create_table()?;
            for (i, (index, icon, label)) in live(lua)
                .map(|info| info.options)
                .unwrap_or_default()
                .into_iter()
                .enumerate()
            {
                let row = lua.create_table()?;
                row.set("gossipOptionID", index)?;
                row.set("name", label)?;
                // The wire's icon type, not a file id.
                row.set("icon", icon)?;
                row.set("status", 0)?;
                row.set("flags", 0)?;
                row.set("selectOptionWhenOnlyOption", false)?;
                row.set("orderIndex", i + 1)?;
                out.raw_set(i + 1, row)?;
            }
            Ok(out)
        })?,
    )?;
    let num_options =
        lua.create_function(|lua, ()| Ok(live(lua).map_or(0, |info| info.options.len())))?;
    ns.set("GetNumOptions", num_options.clone())?;
    g.set("GetNumGossipOptions", num_options)?;
    ns.set(
        "GetAvailableQuests",
        lua.create_function(|lua, ()| quest_list(lua, false))?,
    )?;
    ns.set(
        "GetActiveQuests",
        lua.create_function(|lua, ()| quest_list(lua, true))?,
    )?;
    let available = lua.create_function(|lua, ()| Ok(count_quests(lua, false)))?;
    let active = lua.create_function(|lua, ()| Ok(count_quests(lua, true)))?;
    ns.set("GetNumAvailableQuests", available)?;
    ns.set("GetNumActiveQuests", active)?;
    // The 2.0 globals count the gossip window's lists only.
    let gossip_count = |active: bool| {
        move |lua: &Lua, ()| {
            Ok(if live(lua).is_some_and(|info| info.greeting) {
                0
            } else {
                count_quests(lua, active)
            })
        }
    };
    g.set(
        "GetNumGossipAvailableQuests",
        lua.create_function(gossip_count(false))?,
    )?;
    g.set(
        "GetNumGossipActiveQuests",
        lua.create_function(gossip_count(true))?,
    )?;
    // By the option's wire index; a stale id or a closed window sends nothing. `text` is the code
    // a coded option asks for, `confirmed` answers a box 1.12 options do not have.
    ns.set(
        "SelectOption",
        lua.create_function(|lua, (id, text): (Value, Value)| {
            let Some(target) = number(&id) else {
                return Err(mlua::Error::runtime(
                    "Usage: C_GossipInfo.SelectOption(optionID [, text, confirmed])",
                ));
            };
            let Some(info) = live(lua) else {
                return Ok(());
            };
            if let Some(place) = info
                .options
                .iter()
                .position(|o| f64::from(o.0) == target.trunc())
            {
                select(lua, "SelectGossipOption", place + 1, text)?;
            }
            Ok(())
        })?,
    )?;
    ns.set(
        "SelectOptionByIndex",
        lua.create_function(|lua, (order, text): (Value, Value)| {
            let Some(order) = number(&order) else {
                return Err(mlua::Error::runtime(
                    "Usage: C_GossipInfo.SelectOptionByIndex(optionID [, text, confirmed])",
                ));
            };
            let Some(info) = live(lua) else {
                return Ok(());
            };
            let order = order.trunc();
            if order >= 1.0 && order <= info.options.len() as f64 {
                select(lua, "SelectGossipOption", order as usize, text)?;
            }
            Ok(())
        })?,
    )?;
    ns.set(
        "SelectAvailableQuest",
        lua.create_function(|lua, id: Value| {
            select_quest(
                lua,
                id,
                false,
                "Usage: C_GossipInfo.SelectAvailableQuest(optionID)",
            )
        })?,
    )?;
    ns.set(
        "SelectActiveQuest",
        lua.create_function(|lua, id: Value| {
            select_quest(
                lua,
                id,
                true,
                "Usage: C_GossipInfo.SelectActiveQuest(optionID)",
            )
        })?,
    )?;
    ns.set(
        "CloseGossip",
        lua.create_function(|lua, ()| {
            lua.globals()
                .get::<mlua::Function>("CloseGossip")?
                .call::<()>(())
        })?,
    )?;
    Ok(())
}
