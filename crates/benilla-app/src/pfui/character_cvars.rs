//! The store of the CVars ClassicAPI keeps with the character
//! ([`benilla_pfui::character_cvars`]): account-data section 1, the character's
//! `config-cache.wtf`, of which the server keeps a copy ([`crate::account_data`]). Each one takes
//! its saved value, or its default with none, as an interface loads and whenever the section
//! arrives; every other change writes the file from the values as they stand, a default or an empty
//! one left out. While the section waits for the server the CVars hold their defaults, so a
//! character never starts with the last one's, and a change is not written, as the client drops its
//! own sections' writes then. `config.toml` never holds them.
//!
//! Follows ClassicAPI's `cvar/Character.cpp`.

use benilla_pfui::character_cvars::CHARACTER_CVARS;
use bevy::prelude::*;

use crate::account_data::{AccountData, CONFIG};
use crate::cvars::Cvars;

pub(super) fn register(app: &mut App) {
    // Ahead of the frame's registry sync, which carries what the file gave to the interface.
    app.init_resource::<Character>()
        .add_systems(First, take_arrived)
        .add_systems(Last, save_changed.before(crate::shutdown::OnAppExit));
}

/// Whose file it is, `(realm, name)`: the character the interface loaded for. `None` before the
/// first, and in a run without one.
#[derive(Resource, Default)]
struct Character(Option<(String, String)>);

/// The section's reader registered (`CVar::Character::Register`) as an interface loads, before its
/// CVars are seeded: a settled section's file is read now, a pending one's once it settles
/// ([`take_arrived`]).
pub(crate) fn register_reader(world: &mut World) {
    let character = Character(
        world
            .get_resource::<crate::glue_session::roster::Roster>()
            .and_then(crate::ui_macro::identity),
    );
    let settled = world
        .get_resource::<AccountData>()
        .is_none_or(|data| data.register(CONFIG));
    let text = settled.then(|| read(&character)).flatten();
    world.insert_resource(character);
    if let Some(mut cvars) = world.get_resource_mut::<Cvars>() {
        apply(&mut cvars, text.as_deref());
    }
}

/// The section settled after its reader registered: the login's check, or a newer copy the server
/// sent.
fn take_arrived(
    data: Option<Res<AccountData>>,
    character: Res<Character>,
    cvars: Option<ResMut<Cvars>>,
) {
    let (Some(data), Some(mut cvars)) = (data, cvars) else {
        return;
    };
    if data.take_owed(CONFIG) {
        apply(&mut cvars, read(&character).as_deref());
    }
}

/// `ApplySaved`: every CVar at the file's value, or its default.
fn apply(cvars: &mut Cvars, text: Option<&str>) {
    for (name, default) in CHARACTER_CVARS {
        let saved = text.and_then(|text| saved(text, name));
        cvars.take_character_value(name, default, saved);
    }
}

fn save_changed(
    cvars: Option<ResMut<Cvars>>,
    data: Option<Res<AccountData>>,
    character: Res<Character>,
) {
    if let Some(mut cvars) = cvars.filter(|cvars| cvars.character_changed) {
        write(&mut cvars, data.as_deref(), &character);
    }
}

/// The session's last changes saved, a `PLAYER_LOGOUT` handler's with them, before the character's
/// sections close or the next interface reads the file.
pub(crate) fn save(world: &mut World) {
    let changed = world
        .get_resource::<Cvars>()
        .is_some_and(|cvars| cvars.character_changed);
    if !changed || !world.contains_resource::<Character>() {
        return;
    }
    world.resource_scope(|world, mut cvars: Mut<Cvars>| {
        write(
            &mut cvars,
            world.get_resource::<AccountData>(),
            world.resource::<Character>(),
        );
    });
}

/// `OnChange`'s write: the file from the live values, unless the section is pending.
fn write(cvars: &mut Cvars, data: Option<&AccountData>, character: &Character) {
    cvars.character_changed = false;
    let Some(path) = path(character) else {
        return;
    };
    if data.is_some_and(|data| !data.write(CONFIG)) {
        return;
    }
    if let Err(e) = crate::local_state::write_atomic(&path, &file(cvars)) {
        warn!("config: cannot write {}: {e}", path.display());
    }
}

/// The character's file; `None` with no state folder or no character.
fn path(Character(character): &Character) -> Option<std::path::PathBuf> {
    let (realm, name) = character.as_ref()?;
    crate::local_state::config_cache_character_path(realm, name)
}

fn read(character: &Character) -> Option<String> {
    let path = path(character)?;
    match std::fs::read(&path) {
        Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                warn!("config: cannot read {}: {e}", path.display());
            }
            None
        }
    }
}

/// `WriteValues`: a `SET name "value"` line for each CVar off its default.
fn file(cvars: &Cvars) -> String {
    CHARACTER_CVARS
        .iter()
        .filter_map(|(name, _)| cvars.row(name))
        .filter(|row| !row.value.is_empty() && !row.value.eq_ignore_ascii_case(&row.default))
        .map(|row| format!("SET {} \"{}\"\r\n", row.name, row.value))
        .collect()
}

/// `FindSaved`: the value of `name`'s `SET` line.
fn saved<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.split(['\r', '\n']).find_map(|line| {
        let (set, rest) = line.split_at_checked(4)?;
        let (key, rest) = set.eq_ignore_ascii_case("SET ").then(|| token(rest))?;
        key.eq_ignore_ascii_case(name).then(|| token(rest).0)
    })
}

/// The next token of a console `set` line (delimiters at `0x80e1d4`), a quoted one whole, and the
/// rest.
fn token(text: &str) -> (&str, &str) {
    const DELIMITERS: [char; 4] = [' ', ',', ';', '\t'];
    let text = text.trim_start_matches(DELIMITERS);
    match text.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
        None => {
            let end = text
                .find(|c: char| c == '"' || DELIMITERS.contains(&c))
                .unwrap_or(text.len());
            text.split_at(end)
        }
    }
}

#[cfg(test)]
#[path = "character_cvars_tests.rs"]
mod tests;
