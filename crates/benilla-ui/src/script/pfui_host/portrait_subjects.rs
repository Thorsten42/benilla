//! ClassicAPI's portraits of a subject no unit token names: `SetPortraitTextureFromCreatureDisplayID`
//! binds a texture to a creature display's portrait, and a scene actor's `SetPortraitTexture` to
//! its model's (the actor's display, or its unit's). The app bakes each subject once, in a booth of
//! its own, with the model's portrait camera, and every region bound to the subject shows that
//! face; until the bake lands the region draws nothing, as the DLL's callback texture is
//! transparent until baked. Faces are kept until the client leaves the world.
//!
//! Follows ClassicAPI's `model/Portrait.cpp`.

use mlua::{Lua, Value};

use crate::script::live::ask;
use crate::script::Model;

use super::model_scene::DisplayModelQuery;

/// What a subject portrait is baked from.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PortraitSubject {
    /// A creature display, dressed by its extra record.
    Display(u32),
    /// A unit's model, by GUID.
    Unit(u64),
}

/// The binding token's prefixes. Upper case, so no `SetPortraitTexture` token, which is
/// lowercased, can name one.
const DISPLAY: &str = "DISPLAY:";
const UNIT: &str = "GUID:";

impl PortraitSubject {
    /// The portrait key a region bound to this subject carries.
    pub fn token(self) -> String {
        match self {
            Self::Display(d) => format!("{DISPLAY}{d}"),
            Self::Unit(guid) => format!("{UNIT}{guid:016X}"),
        }
    }

    /// The subject a portrait key names; `None` for a unit token.
    pub fn of_token(token: &str) -> Option<Self> {
        if let Some(d) = token.strip_prefix(DISPLAY) {
            return d.parse().ok().map(Self::Display);
        }
        token
            .strip_prefix(UNIT)
            .and_then(|g| u64::from_str_radix(g, 16).ok())
            .map(Self::Unit)
    }
}

/// Point texture `region` at `token`'s portrait, drawn masked to its inscribed circle, or with
/// `None` drop its subject binding. With `previous` given, a region that no longer shows that
/// subject (the script pointed it elsewhere since) is left alone, as the DLL's live texture only
/// reaches a region still holding it. Answers whether the region shows `token` now.
fn bind(
    lua: &Lua,
    region: &Value,
    token: Option<String>,
    previous: Option<&str>,
) -> mlua::Result<bool> {
    let rh = crate::script::region::this_texture(lua, region)?;
    let mut model = lua.app_data_mut::<Model>().expect("model");
    if let Some(previous) = previous {
        let data = model.region_data.entry(rh).or_default();
        if data.portrait_unit.as_deref() != Some(previous) {
            return Ok(false);
        }
    }
    model.set_texel(rh, crate::script::texel::TexSet::Own(None));
    let data = model.region_data.entry(rh).or_default();
    data.circular = token.is_some();
    data.portrait_unit = token;
    model.note_art(rh);
    Ok(true)
}

/// The global, registered in the world state.
pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    // SetPortraitTexture(texture, unit) with one of the layer's unit tokens, which the DLL's
    // resolver reads for the stock binding (`unit/TokenExtensions.cpp`): the unit's face, by the
    // stock token that names it too, else as a subject of its own; nobody blanks the texture.
    if let Value::Function(original) = lua.globals().get::<Value>("SetPortraitTexture")? {
        lua.globals().set(
            "SetPortraitTexture",
            lua.create_function(move |lua, (texture, unit): (Value, Value)| {
                let custom = match &unit {
                    Value::String(token) => {
                        super::units::custom_guid(lua, &token.to_string_lossy())
                    }
                    _ => None,
                };
                let Some(guid) = custom else {
                    return original.call::<()>((texture, unit));
                };
                if let Some(stock) = guid.and_then(|guid| super::units::stock_token(lua, guid)) {
                    return original.call::<()>((texture, stock));
                }
                bind(
                    lua,
                    &texture,
                    guid.map(|guid| PortraitSubject::Unit(guid).token()),
                    None,
                )
                .map(|_| ())
            })?,
        )?;
    }
    // SetPortraitTextureFromCreatureDisplayID(texture, displayID): the texture first, then a
    // non-number display raises the usage line; a display with no model row (`Acquire`'s null)
    // leaves the texture as it was.
    lua.globals().set(
        "SetPortraitTextureFromCreatureDisplayID",
        lua.create_function(|lua, (texture, display): (Value, Value)| {
            crate::script::region::this_texture(lua, &texture)?;
            let display = match display {
                Value::Integer(n) => n as f64,
                Value::Number(n) => n,
                Value::String(s) => s
                    .to_str()
                    .ok()
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .ok_or_else(usage)?,
                _ => return Err(usage()),
            };
            // `static_cast<uint32_t>` of the number: truncated, wrapped.
            let display = display as i64 as u32;
            if ask(lua, &DisplayModelQuery(display)).flatten().is_none() {
                return Ok(());
            }
            bind(
                lua,
                &texture,
                Some(PortraitSubject::Display(display).token()),
                None,
            )
            .map(|_| ())
        })?,
    )
}

fn usage() -> mlua::Error {
    mlua::Error::runtime("Usage: SetPortraitTextureFromCreatureDisplayID(texture, displayID)")
}

/// `portraitToken(kind, display, guid)`: the token of a scene actor's model, or nil for one no
/// portrait is baked of; `bindPortrait(texture, token, previous) -> bound`: [`bind`].
pub fn host(lua: &Lua, host: &mlua::Table) -> mlua::Result<()> {
    host.set(
        "portraitToken",
        lua.create_function(
            |_, (kind, display, guid): (String, Option<u32>, Option<String>)| {
                Ok(match kind.as_str() {
                    "display" => display.map(|d| PortraitSubject::Display(d).token()),
                    "unit" => guid
                        .as_deref()
                        .and_then(super::guid_events::parse_guid)
                        .map(|g| PortraitSubject::Unit(g).token()),
                    _ => None,
                })
            },
        )?,
    )?;
    host.set(
        "bindPortrait",
        lua.create_function(
            |lua, (texture, token, previous): (Value, Option<String>, Option<String>)| {
                bind(lua, &texture, token, previous.as_deref())
            },
        )?,
    )
}

#[cfg(test)]
mod tests {
    use super::PortraitSubject;

    #[test]
    fn a_subject_token_reads_back_and_never_parses_a_unit_token() {
        for s in [
            PortraitSubject::Display(1234),
            PortraitSubject::Unit(0xF130_0000_1234_5678),
        ] {
            assert_eq!(PortraitSubject::of_token(&s.token()), Some(s));
        }
        assert_eq!(PortraitSubject::of_token("player"), None);
        assert_eq!(PortraitSubject::of_token("display:12"), None);
    }
}
