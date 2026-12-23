//! The names a unit token may be written as: the player's, the group's and their pets'.
//!
//! 4.3.4's resolver takes such a name wherever it takes a token, so `UnitHealth("Feral")` and
//! a macro's `[@Feral]` work, with `-target` and `-pet` hops after it (`Feral-target`,
//! `Feral-pet-target`). A token comes first: a string the stock resolver reads as a unit is
//! that unit, so a member named "Target" does not shadow the target.
//!
//! The names are compared whole and without case, with the player first, then the raid in a
//! raid or else the party, then the pets in the same order. The list is built by the first
//! lookup of a frame. A member's name is kept while its slot holds the same unit; a pet's is
//! read again each time, since hunters rename theirs.
//!
//! Follows ClassicAPI's `unit/TokenNames.cpp` and the name parse of `unit/TokenExtensions.cpp`.

use std::borrow::Cow;
use std::collections::HashMap;

use mlua::Lua;

use crate::script::Model;

#[derive(Default)]
struct Slot {
    token: String,
    guid: u64,
    /// Lower case; `None` until the client holds the name.
    name: Option<String>,
    pet_token: String,
}

/// The list as the frame's first lookup built it.
#[derive(Default)]
pub(super) struct Names {
    /// The interface clock's bits at the build.
    stamp: Option<u64>,
    members: Vec<Slot>,
    /// A lower-case name to the stock token of its unit, a member's ahead of a pet's.
    by_name: HashMap<String, String>,
}

fn stock_guid(lua: &Lua, model: &Model, token: &str) -> u64 {
    crate::script::unit::guid_of(lua, model, token)
        .ok()
        .flatten()
        .unwrap_or(0)
}

fn stock_name(lua: &Lua, model: &Model, token: &str) -> Option<String> {
    crate::script::unit::view(lua, model, token)
        .and_then(|unit| unit.name.clone())
        .filter(|name| !name.is_empty())
        .map(|name| name.to_lowercase())
}

fn rebuild(lua: &Lua, names: &mut Names) {
    let Some(model) = lua.app_data_ref::<Model>() else {
        return;
    };
    let stamp = model.now.to_bits();
    if names.stamp == Some(stamp) {
        return;
    }
    names.stamp = Some(stamp);
    names.by_name.clear();
    let old = std::mem::take(&mut names.members);
    // No world, no group.
    let player = stock_guid(lua, &model, "player");
    if player == 0 {
        return;
    }
    let mut tokens = vec![("player".to_string(), "pet".to_string())];
    if stock_guid(lua, &model, "raid1") != 0 {
        tokens.extend((1..=40).map(|i| (format!("raid{i}"), format!("raidpet{i}"))));
    } else {
        tokens.extend((1..=4).map(|i| (format!("party{i}"), format!("partypet{i}"))));
    }
    let mut pets = Vec::new();
    for (token, pet_token) in tokens {
        let guid = stock_guid(lua, &model, &token);
        if guid == 0 {
            continue;
        }
        let name = old
            .iter()
            .find(|slot| slot.guid == guid && slot.token == token)
            .and_then(|slot| slot.name.clone())
            .or_else(|| stock_name(lua, &model, &token));
        if let Some(name) = &name {
            names
                .by_name
                .entry(name.clone())
                .or_insert_with(|| token.clone());
        }
        // A pet only for a slot that holds a member.
        if stock_guid(lua, &model, &pet_token) != 0 {
            if let Some(name) = stock_name(lua, &model, &pet_token) {
                pets.push((name, pet_token.clone()));
            }
        }
        names.members.push(Slot {
            token,
            guid,
            name,
            pet_token,
        });
    }
    for (name, token) in pets {
        names.by_name.entry(name).or_insert(token);
    }
}

/// The name part of `text`: up to the end, or to a `-` that starts a `-target` or `-pet` hop;
/// any other `-` is a realm separator and stays in the name. `None` for a text with a digit,
/// which no name and no hop has, and for an empty name.
fn name_len(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let starts = |at: usize, word: &str| {
        bytes
            .get(at..at + word.len())
            .is_some_and(|part| part.eq_ignore_ascii_case(word.as_bytes()))
    };
    let mut n = 0;
    while n < bytes.len() {
        if bytes[n].is_ascii_digit() {
            return None;
        }
        if bytes[n] == b'-'
            && (text[n..].eq_ignore_ascii_case("-target")
                || text[n..].eq_ignore_ascii_case("-pet")
                || starts(n, "-target-")
                || starts(n, "-pet-"))
        {
            break;
        }
        n += 1;
    }
    (n > 0).then_some(n)
}

/// The stock token of the unit `text`'s name part names, and the hops after it.
fn find<'t>(lua: &Lua, text: &'t str) -> Option<(String, &'t str)> {
    let len = name_len(text)?;
    let (name, hops) = text.split_at(len);
    let name: Cow<str> = if name
        .bytes()
        .all(|b| b.is_ascii() && !b.is_ascii_uppercase())
    {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(name.to_lowercase())
    };
    let mut names = lua.app_data_mut::<Names>()?;
    rebuild(lua, &mut names);
    Some((names.by_name.get(name.as_ref())?.clone(), hops))
}

/// `text` after a leading `word`, compared without case.
fn strip_word<'t>(text: &'t str, word: &str) -> Option<&'t str> {
    let head = text.get(..word.len())?;
    head.eq_ignore_ascii_case(word).then(|| &text[word.len()..])
}

/// The hops after a name, each an optional `-` and then `target`, or `pet` off the player or a
/// group member; `None` for a hop that does not parse or a unit with no pet token.
fn walk_hops(lua: &Lua, mut token: String, mut hops: &str) -> Option<u64> {
    let model = lua.app_data_ref::<Model>()?;
    while !hops.is_empty() {
        let rest = hops.strip_prefix('-').unwrap_or(hops);
        if let Some(after) = strip_word(rest, "target") {
            hops = after;
            token.push_str("target");
        } else {
            hops = strip_word(rest, "pet")?;
            let guid = stock_guid(lua, &model, &token);
            let names = lua.app_data_ref::<Names>()?;
            token = names
                .members
                .iter()
                .find(|slot| guid != 0 && slot.guid == guid)?
                .pet_token
                .clone();
        }
    }
    Some(stock_guid(lua, &model, &token)).filter(|guid| *guid != 0)
}

/// `Name`, `Name-target`, `Name-pet-target`: `Some` when the name part names the player, a
/// group member or one of their pets and the whole string is no stock token naming a unit;
/// the unit, or nobody for a hop that leads nowhere.
pub(super) fn resolve(lua: &Lua, text: &str) -> Option<Option<u64>> {
    let (token, hops) = find(lua, text)?;
    {
        let model = lua.app_data_ref::<Model>()?;
        if stock_guid(lua, &model, text) != 0 {
            return None;
        }
    }
    Some(walk_hops(lua, token, hops))
}

/// Whether `text`'s name part names the player, a group member or one of their pets.
pub(super) fn known(lua: &Lua, text: &str) -> bool {
    find(lua, text).is_some()
}

pub(super) fn install(lua: &Lua) {
    lua.set_app_data(Names::default());
}
