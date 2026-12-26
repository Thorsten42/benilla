//! The character's file of the layer's pet action slots 11 to 18
//! ([`benilla_ui::script::pfui_host::pet_slots`]), read at the game entry and written by the slots
//! themselves.
//!
//! Follows ClassicAPI's `pet/ExtendedBar.cpp`.

use std::path::Path;

use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::pfui_host::pet_slots;
use bevy::prelude::*;

use crate::net::NetHandlerApp;

pub(super) fn register(app: &mut App) {
    app.net_handler(SessionEventKind::Connected, on_game_entry);
}

/// The game entry, which knows the character.
fn on_game_entry(
    In(event): In<SessionEvent>,
    state: Option<Res<super::SessionState>>,
    roster: Option<Res<crate::glue_session::roster::Roster>>,
) {
    let (SessionEvent::Connected { .. }, Some(state)) = (event, state) else {
        return;
    };
    let path = roster
        .as_deref()
        .and_then(crate::ui_macro::identity)
        .and_then(|(realm, name)| crate::local_state::pet_action_slots_path(&realm, &name));
    let text = path
        .as_ref()
        .and_then(|path| match std::fs::read_to_string(path) {
            Ok(text) => Some(text),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    warn!("pet action slots: cannot read {}: {e}", path.display());
                }
                None
            }
        });
    let file = path.map(|path| (path, write as pet_slots::Write));
    pet_slots::open(&state.0, file, text.as_deref());
}

fn write(path: &Path, text: &str) {
    if let Err(e) = crate::local_state::write_atomic(path, text) {
        warn!("pet action slots: cannot write {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::PoisonError;

    use benilla_ui::script::pfui_host::{session, units};
    use benilla_ui::script::{PetActionView, UiScript, UnitGuids};

    use super::*;
    use crate::glue_session::roster::{test_character, Roster};
    use crate::local_state::test_env::{EnvGuard, ENV_LOCK};

    const ME: u64 = 0x7;
    const PET: u64 = 0x77;
    const FELHUNTER: u32 = 417;
    const ATTACK: u32 = 0x0700_0002;

    /// A session's packet through its handlers.
    fn packet(app: &mut App, event: SessionEvent) {
        let world = app.world_mut();
        crate::net::handlers::dispatch(world, vec![event]);
        // The entry's interface load is no part of this.
        world
            .resource_mut::<Messages<crate::net::EnteredWorldMessage>>()
            .clear();
    }

    /// The file fills the slots as its character enters the game and takes each change; a logout
    /// forgets the slots and leaves the file.
    #[test]
    fn a_characters_file_fills_the_slots_from_login_to_logout() {
        let _lock = ENV_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let home = std::env::temp_dir().join(format!("benilla-pet-slots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let _env = [
            EnvGuard::unset("WOW_CAPTURE"),
            EnvGuard::set("BENILLA_HOME", home.to_str().expect("utf-8 temp path")),
        ];
        let file = home.join("pet-action-slots").join("Realm-Extra.txt");
        crate::local_state::write_atomic(&file, "417 11 0x07000002\n").expect("the file");

        let mut app = crate::game_plugins::schedule_tests::headless_client_unrun();
        app.insert_resource(Roster::with_pending_pick(
            vec![test_character(ME, "Extra")],
            ME,
        ));
        let store = app
            .world()
            .resource::<crate::pfui::SessionState>()
            .0
            .clone();
        let mut script = UiScript::new().unwrap();
        script.keep_calls();
        session::retain(script.lua(), store);
        benilla_pfui::install(&script).unwrap();
        script.set_unit_guids(&UnitGuids {
            player: ME,
            pet: PET,
            held: [(ME, 0), (PET, 0)].into(),
            ..Default::default()
        });
        units::set_creature_ids(script.lua(), [(PET, FELHUNTER)]);
        let attack = PetActionView {
            name: Some("PET_ACTION_ATTACK".into()),
            is_token: true,
            packed: ATTACK,
            ..Default::default()
        };
        let mut bar = vec![attack];
        bar.resize(10, PetActionView::default());
        script.set_pet_actions(true, true, true, bar);
        let shown = |script: &UiScript| -> (bool, bool) {
            script
                .eval("return GetPetActionInfo(11) ~= nil, GetPetActionInfo(12) ~= nil")
                .unwrap()
        };
        assert_eq!(shown(&script), (false, false), "no character yet");

        packet(
            &mut app,
            SessionEvent::Connected {
                self_guid: ME,
                name: "Extra".into(),
                billing: Default::default(),
                tutorial_flags: None,
                addon_info: None,
            },
        );
        assert_eq!(shown(&script), (true, false));
        script
            .run("PickupPetAction(11) PickupPetAction(12)")
            .unwrap();
        assert_eq!(shown(&script), (false, true));
        let saved = || std::fs::read_to_string(&file).expect("the character's file");
        assert!(saved().ends_with("\n417 12 0x07000002\n"), "{}", saved());

        packet(&mut app, SessionEvent::LoggedOut);
        assert_eq!(shown(&script), (false, false));
        assert!(saved().ends_with("\n417 12 0x07000002\n"), "{}", saved());
        let _ = std::fs::remove_dir_all(&home);
    }
}
