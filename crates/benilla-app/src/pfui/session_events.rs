//! Events for things the session reports that the stock client keeps silent: a confirmed
//! hearthstone bind; the group membership a logout forgets; and `UNIT_FACTION("player")` on the
//! reputation paths where 1.12 raises nothing and 3.3.5 does (the at-war and inactive toggles when
//! the flag moved, a standing update that moved a flag byte, and always the login's faction list
//! and the server's at-war write). (The raw mouse buttons are the input dispatch's,
//! [`crate::pfui::input::global_mouse`].)
//!
//! Follows ClassicAPI's `faction/UnitFactionPolyfill.cpp` for the faction event.

use crate::net::NetHandlerApp;
use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::{pfui_host, UiScript};
use bevy::prelude::*;

#[derive(Resource, Default)]
struct Bound(bool);

/// A reputation message owes `UNIT_FACTION("player")`: the feed raises it once.
#[derive(Resource, Default)]
pub(crate) struct FactionSignal(std::sync::atomic::AtomicBool);

impl FactionSignal {
    /// A standing update moved a flag byte (the base handler's own finding).
    /// Through a shared borrow: the session bridge lends it to every handler.
    pub(crate) fn raise(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    fn take(&self) -> bool {
        self.0.swap(false, std::sync::atomic::Ordering::Relaxed)
    }
}

/// `UNIT_FACTION("player")` at once, for a toggle the player's own call made.
pub(crate) fn unit_faction_player(script: &UiScript) {
    pfui_host::fire_pfui_event(
        script.lua(),
        "UNIT_FACTION",
        vec![benilla_ui::script::ScriptValue::Str("player".into())],
    );
}

/// `IsLoggingOut`'s read: the session's pending logout byte (`0x5ab0d0`); `IsChatAFK`'s: the chat
/// module's AFK record; and the guard's map marker for `C_GossipInfo`'s point of interest
/// (`gossip/Poi.cpp`).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct SessionLive<'w> {
    logout: Option<Res<'w, crate::ui_logout::LogoutState>>,
    afk: Option<Res<'w, crate::ui_chat::AfkMirror>>,
    poi: Option<Res<'w, crate::poi_marker::PoiMarker>>,
}

impl crate::script_calls::live::LiveFamily for SessionLive<'_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|_: &pfui_host::player_status::LoggingOutQuery| {
            Some(self.logout.as_deref().is_some_and(|l| l.pending()))
        }) || ask.answer(|_: &pfui_host::player_status::ChatAfkQuery| {
            Some(self.afk.as_deref().is_some_and(|afk| afk.is_afk()))
        }) || ask.answer(|_: &pfui_host::gossip_info::GossipPoiQuery| {
            let poi = self.poi.as_deref()?.poi.as_ref();
            Some(poi.map(|p| pfui_host::gossip_info::GossipPoi {
                x: p.pos[0],
                y: p.pos[1],
                map: p.continent_id,
                icon: p.icon,
                flags: p.flags,
                name: p.name.clone(),
            }))
        })
    }
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<Bound>();
    app.init_resource::<FactionSignal>();
    // `SMSG_INITIALIZE_FACTIONS` and `SMSG_SET_FACTION_ATWAR` always signal.
    app.net_handler(SessionEventKind::Reputations, faction_list);
    app.net_handler(SessionEventKind::ReputationAtWar, faction_list);
    // SMSG_PLAYERBOUND is the innkeeper's confirmation; the bind-point resync on a map change
    // arrives without it.
    app.net_handler(SessionEventKind::PlayerBound, bound);
    app.net_handler(SessionEventKind::Disconnected, bound);
    app.net_handler(SessionEventKind::LoggedOut, bound);
    // ClassicAPI's glue pass: a logout forgets the group membership with no event, so the first
    // roster signal after the next login joins again (`group/Membership.cpp`).
    app.net_handler(SessionEventKind::Disconnected, forget_group);
    app.net_handler(SessionEventKind::LoggedOut, forget_group);
    app.add_systems(
        Update,
        feed.in_set(crate::ui_script::UiFeed)
            .after(crate::ui_unit::UnitFeed)
            .run_if(crate::ui_script::ingame_ui_up),
    );
}

fn bound(In(event): In<SessionEvent>, mut pending: ResMut<Bound>) {
    match event {
        SessionEvent::PlayerBound { .. } => pending.0 = true,
        SessionEvent::Disconnected { .. } | SessionEvent::LoggedOut => pending.0 = false,
        _ => (),
    }
}

fn faction_list(In(event): In<SessionEvent>, pending: Res<FactionSignal>) {
    if matches!(
        event,
        SessionEvent::Reputations { .. } | SessionEvent::ReputationAtWar { .. }
    ) {
        pending.raise();
    }
}

fn forget_group(In(event): In<SessionEvent>, state: Option<Res<super::SessionState>>) {
    if !matches!(
        event,
        SessionEvent::Disconnected { .. } | SessionEvent::LoggedOut
    ) {
        return;
    }
    if let Some(state) = state {
        pfui_host::group_events::logout(&state.0);
        // The damage meter's sessions are the character's: the next one starts empty.
        benilla_pfui::damage_meter::logout(&state.0);
        pfui_host::trade_skill_filter::logout(&state.0);
        pfui_host::pet_slots::close(&state.0);
    }
}

fn feed(
    script: Option<NonSend<UiScript>>,
    mut pending: ResMut<Bound>,
    faction: Res<FactionSignal>,
    poi: Option<Res<crate::poi_marker::PoiMarker>>,
    mut last_poi: Local<(u32, u32, u64)>,
) {
    let Some(script) = script else { return };
    if std::mem::take(&mut pending.0) {
        pfui_host::fire_pfui_event(script.lua(), "HEARTHSTONE_BOUND", Vec::new());
    }
    if faction.take() {
        unit_faction_player(&script);
    }
    // ClassicAPI's once-a-frame diff of the marker's record (`gossip/Poi.cpp`, `OnTick`): a set or
    // a clear fires `DYNAMIC_GOSSIP_POI_UPDATED` bare. The last record outlives a `/reload`, so a
    // marker up across one fires nothing.
    let now = poi
        .as_deref()
        .map_or((0, 0, 0), crate::poi_marker::PoiMarker::snapshot);
    if now != *last_poi {
        *last_poi = now;
        pfui_host::fire_pfui_event(script.lua(), "DYNAMIC_GOSSIP_POI_UPDATED", Vec::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    /// `IsChatAFK` reads the chat module's own record: a `/afk` shows in the call that sends it,
    /// and the next clears it, while the server's flag has not moved.
    #[test]
    fn is_chat_afk_follows_the_clients_own_record() {
        let (mut app, _rx) = crate::pfui::test_support::fixture();
        crate::pfui::test_support::run(
            &mut app,
            "assert(IsChatAFK() == false)
             SendChatMessage('', 'AFK')
             assert(IsChatAFK() == true and not UnitIsAFK('player'))
             SendChatMessage('', 'AFK')
             assert(IsChatAFK() == false)",
        );
    }

    #[test]
    fn a_confirmed_bind_reaches_lua_once_and_a_session_end_drops_it_and_no_button_is_raised_here() {
        let mut app = crate::game_plugins::schedule_tests::headless_client();
        let script = UiScript::new().unwrap();
        benilla_pfui::install(&script).unwrap();
        script
            .run(
                r#"
            seen = {}
            local frame = CreateFrame("Frame")
            frame:RegisterEvent("HEARTHSTONE_BOUND")
            frame:RegisterEvent("GLOBAL_MOUSE_DOWN")
            frame:RegisterEvent("GLOBAL_MOUSE_UP")
            frame:SetScript("OnEvent", function(_, name, button)
              seen[#seen + 1] = name .. ":" .. tostring(button)
            end)
        "#,
            )
            .unwrap();
        app.world_mut().insert_non_send(script);
        app.world_mut().init_resource::<ButtonInput<MouseButton>>();
        let drain = |app: &mut App| {
            app.world_mut().run_system_once(feed).unwrap();
            app.world()
                .non_send::<UiScript>()
                .eval::<String>("local text = table.concat(seen, '|') seen = {} return text")
                .unwrap()
        };
        let bind = SessionEvent::PlayerBound {
            binder: 9,
            area: 12,
        };
        app.world_mut()
            .run_system_once_with(bound, bind.clone())
            .unwrap();
        assert_eq!(drain(&mut app), "HEARTHSTONE_BOUND:nil");
        assert_eq!(drain(&mut app), "");
        app.world_mut().run_system_once_with(bound, bind).unwrap();
        app.world_mut()
            .run_system_once_with(bound, SessionEvent::LoggedOut)
            .unwrap();
        assert_eq!(drain(&mut app), "");
        // A press is raised once, by the input dispatch as it routes the button, not here too.
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Right);
        assert_eq!(drain(&mut app), "");
    }
}
