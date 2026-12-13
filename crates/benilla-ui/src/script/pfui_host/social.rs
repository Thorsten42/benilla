//! Real social GUIDs and the list-update event used by extension-owned friend notes.
//!
//! Follows ClassicAPI's `friendlist/Notes.cpp`, `friendlist/GetFriendInfo.cpp` and
//! `friendlist/Who.cpp`.

use mlua::{Lua, Table};

const FRIEND_GUIDS: &str = "benilla.pfui.friend_guids";

/// The pass `C_FriendList`'s pending count runs once an `SMSG_WHO` answer was handled.
const WHO_ANSWER: &str = "SMSG_WHO";

/// ClassicAPI's hook on the `SMSG_WHO` handler (`0x5adf60`), past the handler's own work (its
/// `WHO_LIST_UPDATE` or its chat lines): one answer counted.
pub fn who_answered(lua: &Lua) {
    super::after_walk(lua, WHO_ANSWER);
}

pub fn set_friend_guids<'a>(
    lua: &Lua,
    rows: impl IntoIterator<Item = (&'a str, u64)>,
) -> mlua::Result<()> {
    let table = lua.create_table()?;
    for (name, guid) in rows {
        if !name.is_empty() && guid != 0 {
            table.set(name.to_ascii_lowercase(), format!("0x{guid:016X}"))?;
        }
    }
    lua.set_named_registry_value(FRIEND_GUIDS, table)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_named_registry_value(FRIEND_GUIDS, lua.create_table()?)?;
    let bridge = lua.create_table()?;
    bridge.set(
        "guid",
        lua.create_function(|lua, name: String| {
            let guids: Table = lua.named_registry_value(FRIEND_GUIDS)?;
            guids.get::<Option<String>>(name.to_ascii_lowercase())
        })?,
    )?;
    bridge.set(
        "updated",
        lua.create_function(|lua, ()| {
            crate::script::pfui_host::fire_pfui_event(lua, "FRIENDLIST_UPDATE", Vec::new());
            Ok(())
        })?,
    )?;
    // `SetWhoToUI`'s flag, which `C_FriendList.SendWhoQueryByName` sets for its own query and
    // puts back once the answers are in.
    bridge.set(
        "whoToUI",
        lua.create_function(|lua, ()| {
            Ok(lua
                .app_data_ref::<crate::script::Model>()
                .is_some_and(|model| model.who_to_ui))
        })?,
    )?;
    // `Guid::Parse`'s GUID as `UnitGUID` writes it, nil for no GUID.
    bridge.set(
        "parseGuid",
        lua.create_function(|_, text: mlua::Value| {
            Ok(match text {
                mlua::Value::String(s) => super::guid_events::parse_guid(&s.to_string_lossy())
                    .map(super::guid_events::guid_string),
                _ => None,
            })
        })?,
    )?;
    // The ignore list's 25 GUID slots, holes skipped, each with its cached name (`GetIgnoreName`'s
    // read, no callback) or nil: `{ {guid, name}, ... }`.
    bridge.set(
        "ignores",
        lua.create_function(|lua, ()| {
            use crate::script::social_read::{read_live, SocialAnswer, SocialRead};
            let list = lua.create_table()?;
            for index in 1..=25u32 {
                let Some(SocialAnswer::Guid(guid)) = read_live(lua, SocialRead::IgnoreGuid(index))
                else {
                    continue;
                };
                if guid == 0 {
                    continue;
                }
                let name =
                    crate::script::live::ask(lua, &crate::script::PlayerNameQuery(guid)).flatten();
                let row = lua.create_table()?;
                row.set(1, super::guid_events::guid_string(guid))?;
                row.set(2, name)?;
                list.push(row)?;
            }
            Ok(list)
        })?,
    )?;
    bridge.set(
        "afterWhoAnswer",
        lua.create_function(|lua, pass: mlua::Function| {
            super::set_after_walk(lua, WHO_ANSWER, pass)
        })?,
    )?;
    lua.set_named_registry_value("benilla.pfui.social_bridge", bridge)
}
