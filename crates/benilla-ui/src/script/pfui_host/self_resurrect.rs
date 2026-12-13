//! `C_DeathInfo.GetSelfResurrectOptions()` and `C_DeathInfo.UseSelfResurrectOption(optionType,
//! id)`: the one self-resurrection 1.12 offers, as `HasSoulstone` picks it (the player's
//! `PLAYER_SELF_RES_SPELL`, else the first carried item whose use spell self-resurrects), under
//! its dead gate; using it calls `UseSoulstone` itself. Every option can be used and none is
//! limited.
//!
//! Follows ClassicAPI's `death/SelfResurrect.cpp`.

use mlua::{Lua, Table, Value};

use crate::script::live::{ask, LiveQuery};
use crate::script::Model;

/// `Enum.SelfResurrectOptionType`.
const OPTION_TYPE_SPELL: i64 = 0;
const OPTION_TYPE_ITEM: i64 = 1;

/// `HasSoulstone`'s option as of the call: the spell's or the item's name, whether it is the item,
/// and the spell ID or item entry; `None` while the player lives or has none.
#[derive(Clone, Debug, PartialEq)]
pub struct SelfResOption {
    pub name: String,
    pub item: bool,
    pub id: u32,
}

pub struct SelfResOptionQuery;
impl LiveQuery for SelfResOptionQuery {
    type Answer = Option<SelfResOption>;
}

fn option(lua: &Lua) -> Option<SelfResOption> {
    ask(lua, &SelfResOptionQuery).flatten()
}

fn player_held(lua: &Lua) -> bool {
    lua.app_data_ref::<Model>()
        .is_some_and(|model| model.unit_guids.player != 0)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    let death = match g.get::<Value>("C_DeathInfo")? {
        Value::Table(t) => t,
        _ => {
            let t = lua.create_table()?;
            g.set("C_DeathInfo", t.clone())?;
            t
        }
    };
    death.set(
        "GetSelfResurrectOptions",
        lua.create_function(|lua, ()| {
            if !player_held(lua) {
                return Ok(None);
            }
            let list = lua.create_table()?;
            if let Some(option) = option(lua) {
                let row: Table = lua.create_table()?;
                row.set("name", option.name)?;
                row.set(
                    "optionType",
                    if option.item {
                        OPTION_TYPE_ITEM
                    } else {
                        OPTION_TYPE_SPELL
                    },
                )?;
                row.set("id", option.id)?;
                row.set("canUse", true)?;
                row.set("isLimited", false)?;
                row.set("priority", 0)?;
                list.raw_set(1, row)?;
            }
            Ok(Some(list))
        })?,
    )?;
    death.set(
        "UseSelfResurrectOption",
        lua.create_function(|lua, (kind, id): (Value, Value)| {
            const USAGE: &str = "Usage: C_DeathInfo.UseSelfResurrectOption(optionType, id)";
            let (Some(kind), Some(id)) = (lua.coerce_number(kind)?, lua.coerce_number(id)?) else {
                return Err(mlua::Error::runtime(USAGE));
            };
            let (kind, id) = (kind as i64, id as i64);
            let matches = option(lua).is_some_and(|option| {
                let own = if option.item {
                    OPTION_TYPE_ITEM
                } else {
                    OPTION_TYPE_SPELL
                };
                own == kind && i64::from(option.id) == id
            });
            if matches {
                lua.globals()
                    .get::<mlua::Function>("UseSoulstone")?
                    .call::<()>(())?;
            }
            Ok(())
        })?,
    )?;
    Ok(())
}
