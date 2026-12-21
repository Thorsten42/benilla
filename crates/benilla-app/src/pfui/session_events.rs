//! Events for things the session reports that the stock client keeps silent: a confirmed
//! hearthstone bind; and the group membership a logout forgets. (The raw mouse buttons are the
//! input dispatch's, [`crate::pfui::input::global_mouse`].)

use crate::net::NetHandlerApp;
use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::{pfui_host, UiScript};
use bevy::prelude::*;

#[derive(Resource, Default)]
struct Bound(bool);

/// `IsLoggingOut`'s read: the session's pending logout byte (`0x5ab0d0`); and the guard's map
/// marker for `C_GossipInfo`'s point of interest (`gossip/Poi.cpp`).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct SessionLive<'w> {
    logout: Option<Res<'w, crate::ui_logout::LogoutState>>,
    poi: Option<Res<'w, crate::poi_marker::PoiMarker>>,
}

impl crate::script_calls::live::LiveFamily for SessionLive<'_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|_: &pfui_host::player_status::LoggingOutQuery| {
            Some(self.logout.as_deref().is_some_and(|l| l.pending()))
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
    }
}

fn feed(
    script: Option<NonSend<UiScript>>,
    mut pending: ResMut<Bound>,
    poi: Option<Res<crate::poi_marker::PoiMarker>>,
    mut last_poi: Local<(u32, u32, u64)>,
) {
    let Some(script) = script else { return };
    if std::mem::take(&mut pending.0) {
        pfui_host::fire_pfui_event(script.lua(), "HEARTHSTONE_BOUND", Vec::new());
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
        app.world_mut().insert_non_send_resource(script);
        app.world_mut().init_resource::<ButtonInput<MouseButton>>();
        let drain = |app: &mut App| {
            app.world_mut().run_system_once(feed).unwrap();
            app.world()
                .non_send_resource::<UiScript>()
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
