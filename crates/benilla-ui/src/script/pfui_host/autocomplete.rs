//! The two lists of ClassicAPI's name autocomplete the VM does not hold: the account's other
//! characters on this realm (the realm's character list, AccountCharacter) and the players in
//! view of the player's faction group (InAOI), read off the host at the call.
//!
//! Follows ClassicAPI's `autocomplete/Names.cpp`.

use crate::script::live::{ask, LiveQuery};
use mlua::Lua;

/// The autocomplete's host lists, read at the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutocompleteListsQuery;

/// The account's characters on this realm (the last `SMSG_CHAR_ENUM`'s names), and the named
/// players in view whose race has the player's faction group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutocompleteLists {
    pub account: Vec<String>,
    pub in_view: Vec<String>,
}

impl LiveQuery for AutocompleteListsQuery {
    type Answer = AutocompleteLists;
}

/// The lists as two sequences of names; both empty with no host.
pub fn lists(lua: &Lua) -> mlua::Result<(mlua::Table, mlua::Table)> {
    let lists = ask(lua, &AutocompleteListsQuery).unwrap_or_default();
    Ok((
        lua.create_sequence_from(lists.account)?,
        lua.create_sequence_from(lists.in_view)?,
    ))
}
