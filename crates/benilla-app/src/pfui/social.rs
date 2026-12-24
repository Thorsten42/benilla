//! Name-query observation adds persistence and resolves late loot identities without new queries.

use crate::net::NetHandlerApp;
use benilla_protocol::{SessionEvent, SessionEventKind};
use bevy::prelude::*;

pub(super) fn register(app: &mut App) {
    app.net_handler(SessionEventKind::PlayerName, receive);
}

/// A name-query answer: the extension's name caches, and the profession links kept for that
/// linker open, with the host lent for their windows.
fn receive(In(event): In<SessionEvent>, mut vm: crate::script_calls::HostedVm) {
    let SessionEvent::PlayerName {
        guid,
        name,
        race,
        class,
        gender,
    } = event
    else {
        return;
    };
    if !benilla_protocol::guid::is_player(guid) || name.is_empty() {
        return;
    }
    let class = u8::try_from(class)
        .ok()
        .and_then(crate::pfui::class_names)
        .map(|(_, token)| token);
    vm.run(|script| {
        let Some(script) = script else { return };
        if let Err(error) =
            benilla_pfui::player_cache::observe_name(script.lua(), guid, &name, class, race, gender)
        {
            benilla_ui::script::pfui_host::report_error(
                script.lua(),
                (format!("pfUI name cache: {error}")).to_string(),
            );
        }
    });
}
