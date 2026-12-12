//! ClassicAPI's group verbs, 4.3.4's spellings of 1.12's token and name pairs: `InviteUnit(name)`,
//! `UninviteUnit(name)` and `PromoteToLeader(name[, exactNameMatch])`. Each ends in the sender
//! the stock verbs reach (`InviteByName`'s, the kick by guid or by name, the leader by guid), as
//! the same host request.
//!
//! - `InviteUnit` takes a name only: a string or a number, else nothing happens; past 48 bytes it
//!   raises "Name too long"; with no active player it does nothing; the player's own name (case
//!   blind) shows `ERR_INVITE_SELF`; anything else goes to the invite sender. The role arguments
//!   have no field in 1.12's packet.
//! - `UninviteUnit` takes a unit token (a GUID literal included) and kicks its guid, or a name and
//!   kicks by name, which the server matches against the group; nil, a non-string or the empty
//!   string does nothing. The reason argument has no field in 1.12's packets.
//! - `PromoteToLeader` raises its usage for a non-string; a token resolves to its guid, a name
//!   goes through the engine's by-name search for a player with `PromoteByName`'s mode (2), whole
//!   names only with `exactNameMatch`.
//!
//! Follows ClassicAPI's `group/Invite.cpp`.

use mlua::{Lua, Value};

use crate::script::unit::by_name::{Filter, Match};
use crate::script::{Model, PartyRequest, ScriptCall};

/// 4.3.4 caps the invited name at 48 bytes before sending.
const MAX_INVITE_NAME: usize = 48;

/// `Game::Lua::IsString(L, 1) ? ToString(L, 1) : nullptr`: a string or a number as its text.
fn string_or_number(lua: &Lua, value: &Value) -> Option<mlua::String> {
    match value {
        Value::String(_) | Value::Integer(_) | Value::Number(_) => {
            lua.coerce_string(value.clone()).ok().flatten()
        }
        _ => None,
    }
}

/// `Unit::Identity::PlayerObject() != nullptr`: the active player's object is held.
fn player_object(lua: &Lua) -> bool {
    lua.app_data_ref::<Model>()
        .is_some_and(|model| model.unit_guids.player != 0)
}

/// The guid a unit token names (`GuidForToken`), 0 for one naming nobody; never raises.
fn token_guid(lua: &Lua, token: &str) -> u64 {
    super::units::guid(lua, token).ok().flatten().unwrap_or(0)
}

/// `Unit::TokenResolve::IsUnitToken`, through the layer's token check.
///
/// Deviation: the DLL's check (`TokenExtensions::IsKnown`) also takes the name of the player, a
/// group member or a pet as a token and resolves it to that guid; the layer's does not, so
/// `UninviteUnit` kicks a member's name by name (the server finds the same member) and
/// `PromoteToLeader` finds it through the by-name search, which misses a member out of view.
fn is_token(lua: &Lua, text: &str) -> bool {
    lua.create_string(text)
        .is_ok_and(|s| super::macro_verbs::is_unit_token(&Value::String(s)))
}

fn party(lua: &Lua, request: PartyRequest) -> mlua::Result<()> {
    crate::script::calls::submit(lua, ScriptCall::Party(request))
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    g.set(
        "InviteUnit",
        lua.create_function(|lua, name: Value| {
            let Some(raw) = string_or_number(lua, &name) else {
                return Ok(());
            };
            if raw.as_bytes().len() > MAX_INVITE_NAME {
                return Err(mlua::Error::runtime("Name too long"));
            }
            if !player_object(lua) {
                return Ok(());
            }
            let name = raw.to_string_lossy();
            let own = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                crate::script::unit::view(lua, &model, "player").and_then(|u| u.name.clone())
            };
            if own.is_some_and(|own| own.eq_ignore_ascii_case(&name)) {
                return crate::script::calls::display_error(lua, "ERR_INVITE_SELF");
            }
            party(lua, PartyRequest::InviteName(name))
        })?,
    )?;
    g.set(
        "UninviteUnit",
        lua.create_function(|lua, name: Value| {
            let Some(name) = string_or_number(lua, &name).map(|s| s.to_string_lossy()) else {
                return Ok(());
            };
            if name.is_empty() || !player_object(lua) {
                return Ok(());
            }
            if is_token(lua, &name) {
                let guid = token_guid(lua, &name);
                if guid != 0 {
                    party(lua, PartyRequest::UninviteGuid(guid))?;
                }
                return Ok(());
            }
            crate::script::calls::submit(lua, ScriptCall::Uninvite(name))
        })?,
    )?;
    g.set(
        "PromoteToLeader",
        lua.create_function(|lua, (name, exact): (Value, Value)| {
            let Some(name) = string_or_number(lua, &name).map(|s| s.to_string_lossy()) else {
                return Err(mlua::Error::runtime("Usage: PromoteToLeader(name)"));
            };
            if !player_object(lua) {
                return Ok(());
            }
            let guid = if is_token(lua, &name) {
                token_guid(lua, &name)
            } else if name.is_empty() {
                // `FindGuidByName`: an empty name names nothing.
                0
            } else {
                let exact = if crate::script::binding_abi::bool_or_default(Some(&exact), false) {
                    Match::ExactOnly
                } else {
                    Match::PrefixOk
                };
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                model
                    .closest_player_matching(lua, &name, Filter::AssistableAlive, exact)
                    .unwrap_or(0)
            };
            if guid != 0 {
                party(lua, PartyRequest::PromoteGuid(guid))?;
            }
            Ok(())
        })?,
    )
}
