//! The open profession windows, as the extension's profession links (`|Htrade:…|h`) read them.
//!
//! Follows ClassicAPI's `tradeskill/Link.cpp` and `tradeskill/Window.cpp`.

use crate::script::live::{ask, LiveQuery};
use crate::script::{Model, SkillSlotWords, SkillWords};
use mlua::Lua;

/// The spell that opened the TradeSkill window, the Craft window with `.0`: the player's cast of
/// a profession or a link's opener, ClassicAPI's `Window::TradeSkillSpell` / `CraftSpell`; 0 while
/// the window is closed.
#[derive(Clone, Copy, Debug)]
pub struct TradeSkillOpenerQuery;

impl LiveQuery for TradeSkillOpenerQuery {
    type Answer = u32;
}

/// The race and class ids the player-name cache's record holds for the linker `.0`, read only,
/// as ClassicAPI's link reader takes them (`Cache::Record::GetPlayer`): `None` for a miss.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TradeLinkerQuery(pub u64);

impl LiveQuery for TradeLinkerQuery {
    type Answer = Option<(u32, u32)>;
}

/// The linker's race and class from the host's name cache, `Some(None)` for a miss; `None` with
/// no host to ask.
pub fn linker(lua: &Lua, guid: u64) -> Option<Option<(u32, u32)>> {
    ask(lua, &TradeLinkerQuery(guid))
}

/// Ask the name cache for a linker it misses ([`crate::script::RecordAsk::TradeLinker`]).
pub fn ask_linker(lua: &Lua, guid: u64) -> mlua::Result<()> {
    crate::script::calls::ask(lua, crate::script::RecordAsk::TradeLinker(guid))
}

/// The Craft window's [`TradeSkillOpenerQuery`].
#[derive(Clone, Copy, Debug)]
pub struct CraftOpenerQuery;

impl LiveQuery for CraftOpenerQuery {
    type Answer = u32;
}

/// The spell that opened the TradeSkill window, or the Craft window with `craft`, 0 while it is
/// closed: the host's answer, else the opener [`set_opener`] left on a window the VM holds open.
pub fn opener(lua: &Lua, craft: bool) -> u32 {
    let asked = if craft {
        ask(lua, &CraftOpenerQuery)
    } else {
        ask(lua, &TradeSkillOpenerQuery)
    };
    if let Some(spell) = asked {
        return spell;
    }
    let open = lua.app_data_ref::<Model>().is_some_and(|m| {
        if craft {
            m.craft_open
        } else {
            m.trade_skill_open
        }
    });
    let shown = lua.app_data_ref::<Linked>();
    match shown {
        Some(shown) if open => {
            if craft {
                shown.craft_opener
            } else {
                shown.trade_skill_opener
            }
        }
        _ => 0,
    }
}

/// The opener of the TradeSkill window, or the Craft window with `craft`, for a VM with no host
/// to ask.
pub fn set_opener(lua: &Lua, craft: bool, spell: u32) {
    if lua.app_data_ref::<Linked>().is_none() {
        lua.set_app_data(Linked::default());
    }
    let mut shown = lua.app_data_mut::<Linked>().expect("linked");
    if craft {
        shown.craft_opener = spell;
    } else {
        shown.trade_skill_opener = spell;
    }
}

/// The player's own rank and maximum in `line`, each plus the permanent bonus where it is not 0,
/// both 0 for a line no slot holds (ClassicAPI's `Link.cpp` `PlayerRank`, 3.3.5's
/// `GetSkillValue` / `GetSkillMaxRank`): the slot as it stands, else the VM's copy.
pub fn player_rank(lua: &Lua, line: u32) -> (u32, u32) {
    let words = ask(lua, &SkillWords(line)).unwrap_or_else(|| {
        lua.app_data_ref::<Model>().and_then(|m| {
            m.skills_live
                .entries
                .iter()
                .find(|e| e.skill_id == line)
                .map(|e| SkillSlotWords {
                    value: e.value,
                    max: e.max,
                    temp_bonus: e.temp_bonus,
                    perm_bonus: e.perm_bonus,
                    step: e.step,
                })
        })
    });
    let Some(words) = words else {
        return (0, 0);
    };
    // The slot's permanent half, read unsigned.
    let bonus = u32::from(words.perm_bonus as u16);
    let with_bonus = |half: u32| if half == 0 { 0 } else { half + bonus };
    (with_bonus(words.value), with_bonus(words.max))
}

/// The players whose links the TradeSkill and Craft windows show, as the app opened them, and
/// the windows' openers for a VM with no host to ask.
#[derive(Default)]
struct Linked {
    trade_skill: Option<u64>,
    craft: Option<u64>,
    trade_skill_opener: u32,
    craft_opener: u32,
}

/// The app opened (`Some`) or dropped (`None`) a link in the TradeSkill window, or the Craft
/// window with `craft`.
pub fn set_linked(lua: &Lua, craft: bool, guid: Option<u64>) {
    if lua.app_data_ref::<Linked>().is_none() {
        lua.set_app_data(Linked::default());
    }
    let mut linked = lua.app_data_mut::<Linked>().expect("linked");
    if craft {
        linked.craft = guid;
    } else {
        linked.trade_skill = guid;
    }
}

/// The linker whose book the window shows, `None` for the player's own.
pub fn linked(lua: &Lua, craft: bool) -> Option<u64> {
    let linked = lua.app_data_ref::<Linked>()?;
    if craft {
        linked.craft
    } else {
        linked.trade_skill
    }
}

/// The extension's reader of a `trade:` link, which `SetHyperlink` hands one to.
const OPEN_TRADE_LINK: &str = "benilla.pfui.open_trade_link";

/// Install the reader a `trade:` link clicked in chat goes to.
pub fn set_link_reader(lua: &Lua, reader: mlua::Function) -> mlua::Result<()> {
    lua.set_named_registry_value(OPEN_TRADE_LINK, reader)
}

/// A `trade:` link the tooltip was handed, read by the extension's reader when it has one.
pub(super) fn open_link(lua: &Lua, link: &str) -> mlua::Result<()> {
    if let Some(reader) = lua.named_registry_value::<Option<mlua::Function>>(OPEN_TRADE_LINK)? {
        reader.call::<()>(link)?;
    }
    Ok(())
}

/// Ask the host to show another player's book: `opener`'s window lists `spells` at the linker
/// `guid`'s `rank` and `max_rank`.
pub fn request_link(
    lua: &Lua,
    opener: u32,
    guid: u64,
    spells: Vec<u32>,
    rank: u32,
    max_rank: u32,
) -> mlua::Result<()> {
    crate::script::calls::submit(
        lua,
        crate::script::ScriptCall::PfuiClick(super::attributes::ClickAction::OpenTradeLink {
            opener,
            guid,
            spells,
            rank,
            max_rank,
        }),
    )
}
