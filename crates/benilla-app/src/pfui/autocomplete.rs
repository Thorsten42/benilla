//! The host's half of ClassicAPI's name autocomplete lists
//! ([`benilla_ui::script::pfui_host::autocomplete`]): the account's characters from the roster the
//! session keeps from the last `SMSG_CHAR_ENUM`, and every player in view whose race has the
//! player's faction group, by the name cache's name (one not cached yet has no name to match).
//! The roster's names are copied as it changes: the glue manager writes the roster in the same
//! system that answers live reads.

use benilla_ui::script::pfui_host::autocomplete::{AutocompleteLists, AutocompleteListsQuery};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use benilla_ui::script::live::LiveAsk;

/// The roster's character names, the AccountCharacter list.
#[derive(Resource, Default)]
pub(crate) struct AccountNames(Vec<String>);

pub(crate) fn register(app: &mut App) {
    app.init_resource::<AccountNames>().add_systems(
        // After the frame: the roster changes at the character screen, and the next frame's reads
        // see the copy; every system that answers a live read reads it.
        PostUpdate,
        copy_account_names
            .run_if(resource_exists_and_changed::<crate::glue_session::roster::Roster>),
    );
}

fn copy_account_names(
    roster: Res<crate::glue_session::roster::Roster>,
    mut names: ResMut<AccountNames>,
) {
    names.0 = roster.chars.iter().map(|c| c.name.clone()).collect();
}

#[derive(SystemParam)]
pub(crate) struct AutocompleteLive<'w, 's> {
    roster: Option<Res<'w, AccountNames>>,
    names: Option<Res<'w, crate::names::NameCache>>,
    teams: Option<Res<'w, crate::chr_classes::RacePvpTeams>>,
    me: Query<'w, 's, &'static crate::net::ObjectStore, With<crate::net::SelfPlayer>>,
    units: Query<
        'w,
        's,
        (&'static crate::net::Guid, &'static crate::net::ObjectStore),
        Without<crate::net::SelfPlayer>,
    >,
}

impl crate::script_calls::live::LiveFamily for AutocompleteLive<'_, '_> {
    fn answer(&mut self, ask: &mut LiveAsk<'_>) -> bool {
        ask.answer(|_: &AutocompleteListsQuery| Some(self.lists()))
    }
}

impl AutocompleteLive<'_, '_> {
    fn lists(&self) -> AutocompleteLists {
        let account = self
            .roster
            .as_deref()
            .map(|r| r.0.clone())
            .unwrap_or_default();
        // `FactionMaskForRace`: the side a race's faction template names; none lists nobody.
        let side = |race: Option<u8>| {
            let team = self.teams.as_deref()?.team(race?);
            (team >= 0).then_some(team)
        };
        let mut in_view = Vec::new();
        if let (Some(own), Some(names)) = (
            self.me.single().ok().and_then(|me| side(me.0.unit_race())),
            self.names.as_deref(),
        ) {
            for (guid, store) in &self.units {
                if benilla_protocol::guid::is_player(guid.0)
                    && store.is_unit()
                    && side(store.0.unit_race()) == Some(own)
                {
                    if let Some(name) = names.resolve_player(guid.0, crate::query_cache::Ask::Read)
                    {
                        in_view.push(name.to_string());
                    }
                }
            }
        }
        AutocompleteLists { account, in_view }
    }
}
