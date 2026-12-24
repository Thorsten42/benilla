//! The cache answers ClassicAPI's data loads wait on: a creature, game object or player-name
//! answer (or refusal) is handed to the VM, which reports the waited ones at the frame's end
//! ([`benilla_ui::script::pfui_host::data_loads`]).
//!
//! Follows ClassicAPI's `creature/Info.cpp`, `gameobject/Info.cpp`, `player/Info.cpp`.

use crate::net::NetHandlerApp;
use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::pfui_host::data_loads;
use bevy::prelude::*;

pub(super) fn register(app: &mut App) {
    app.net_handler(SessionEventKind::CreatureName, receive);
    app.net_handler(SessionEventKind::GameObjectInfo, receive);
    app.net_handler(SessionEventKind::GameObjectUnknown, receive);
    app.net_handler(SessionEventKind::PlayerName, receive);
}

/// One cache answer, the VM told whether it filled the record.
fn receive(In(event): In<SessionEvent>, mut vm: crate::script_calls::HostedVm) {
    vm.run(|script| {
        let Some(script) = script else { return };
        let lua = script.lua();
        match &event {
            SessionEvent::CreatureName { entry, name, .. } => {
                data_loads::creature_answered(lua, *entry, name.is_some());
            }
            SessionEvent::GameObjectInfo { entry, .. } => {
                data_loads::object_answered(lua, *entry, true);
            }
            SessionEvent::GameObjectUnknown { entry } => {
                data_loads::object_answered(lua, *entry, false);
            }
            SessionEvent::PlayerName { guid, name, .. } => {
                data_loads::player_answered(lua, *guid, !name.is_empty());
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use benilla_protocol::SessionEvent;
    use benilla_ui::script::UiScript;
    use bevy::prelude::*;

    use crate::net::ClientCommand;
    use crate::pfui::test_support::{fixture, run, ME};

    fn eval(app: &mut App, lua: &str) -> String {
        crate::script_calls::with_hosted_vm(app.world_mut(), |script| {
            script.expect("a VM").eval(lua).unwrap()
        })
    }

    /// The frame's end: the VM reports the loads answered since.
    fn frame(app: &mut App) {
        crate::script_calls::with_hosted_vm(app.world_mut(), |script| {
            benilla_ui::script::pfui_host::data_loads::frame(script.expect("a VM").lua());
        });
    }

    /// A load asks the cache's own query, the answer fills the cache the getters peek, and the
    /// waited ID reports at the frame's end: a creature, a game object, a player once per call.
    #[test]
    fn the_cache_answers_report_the_loads_that_waited_on_them() {
        let (mut app, commands) = fixture();
        benilla_pfui::creature::Catalog::default()
            .install(app.world().non_send_resource::<UiScript>().lua())
            .unwrap();
        run(
            &mut app,
            r#"
            got = {}
            local f = CreateFrame('Frame')
            f:RegisterEvent('CREATURE_DATA_LOAD_RESULT')
            f:RegisterEvent('GAMEOBJECT_DATA_LOAD_RESULT')
            f:RegisterEvent('PLAYER_DATA_LOAD_RESULT')
            f:SetScript('OnEvent', function()
              table.insert(got, event .. ' ' .. tostring(arg1) .. ' ' .. tostring(arg2))
            end)
            assert(C_CreatureInfo.GetCreatureInfoByID(299) == nil)
            assert(C_CreatureInfo.RequestLoadCreatureByID(299))
            assert(C_GameObjectInfo.RequestLoadGameObjectByID(1731))
            assert(C_GameObjectInfo.RequestLoadGameObjectByID(1732))
            assert(C_PlayerInfo.RequestLoadPlayerDataByGUID('0x0000000000000011'))
            assert(C_PlayerInfo.RequestLoadPlayerDataByGUID('0x0000000000000011'))
            "#,
        );
        let sent: Vec<ClientCommand> = commands.try_iter().collect();
        assert!(sent
            .iter()
            .any(|c| matches!(c, ClientCommand::CreatureQuery { entry: 299, .. })));
        assert!(sent
            .iter()
            .any(|c| matches!(c, ClientCommand::GameObjectQuery { entry: 1731, .. })));
        assert!(sent
            .iter()
            .any(|c| matches!(c, ClientCommand::NameQuery { guid: 0x11 })));
        crate::net::handlers::dispatch(
            app.world_mut(),
            vec![
                SessionEvent::CreatureName {
                    entry: 299,
                    name: Some("Diseased Young Wolf".into()),
                    subname: None,
                    creature_type: Some(1),
                    pet_family: 1,
                    rank: 0,
                    type_flags: 0,
                    pet_spell_list: 0,
                    display_id: 447,
                    civilian: false,
                    racial_leader: false,
                },
                SessionEvent::GameObjectInfo {
                    entry: 1731,
                    type_id: 3,
                    display_id: 310,
                    name: "Copper Vein".into(),
                    data: [0; 24],
                },
                SessionEvent::GameObjectUnknown { entry: 1732 },
                SessionEvent::PlayerName {
                    guid: 0x11,
                    name: "Bob".into(),
                    race: 1,
                    gender: 0,
                    class: 1,
                },
            ],
        );
        assert_eq!(eval(&mut app, "return table.concat(got, ';')"), "");
        frame(&mut app);
        assert_eq!(
            eval(&mut app, "return table.concat(got, ';')"),
            "CREATURE_DATA_LOAD_RESULT 299 true;GAMEOBJECT_DATA_LOAD_RESULT 1731 true;\
             GAMEOBJECT_DATA_LOAD_RESULT 1732 false;\
             PLAYER_DATA_LOAD_RESULT 0x0000000000000011 true;\
             PLAYER_DATA_LOAD_RESULT 0x0000000000000011 true"
        );
        run(
            &mut app,
            r#"
            local wolf = C_CreatureInfo.GetCreatureInfoByID(299)
            assert(wolf.name == 'Diseased Young Wolf' and wolf.subName == '' and wolf.displayID == 447)
            local vein = C_GameObjectInfo.GetGameObjectInfoByID(1731)
            assert(vein.name == 'Copper Vein' and vein.type == 3 and vein.displayID == 310)
            assert(C_GameObjectInfo.GetGameObjectInfoByID(1732) == nil)
            assert(C_PlayerInfo.IsPlayerDataCachedByGUID('0x0000000000000011'))
            got = {}
            assert(C_CreatureInfo.RequestLoadCreatureByID(299))
            assert(got[1] == 'CREATURE_DATA_LOAD_RESULT 299 true', 'cached: inside the call')
            "#,
        );
    }

    /// The player's display fields and race, read off the descriptor at the call.
    #[test]
    fn the_display_getters_read_the_players_descriptor() {
        let (mut app, _commands) = fixture();
        benilla_pfui::creature::Catalog {
            display_races: [(55, 4), (60, 1)].into(),
            ..Default::default()
        }
        .install(app.world().non_send_resource::<UiScript>().lua())
        .unwrap();
        let me = app.world().resource::<crate::net::GuidIndex>().0[&ME];
        let set = |app: &mut App, display: u32| {
            app.world_mut()
                .get_mut::<crate::net::ObjectStore>(me)
                .unwrap()
                .0 = benilla_protocol::ObjectFields::from_pairs(&[
                (22, 100),
                (28, 100),
                (36, 4),
                (131, display),
                (132, 55),
            ]);
        };
        set(&mut app, 892);
        run(
            &mut app,
            r#"assert(C_PlayerInfo.GetDisplayID() == 892 and C_PlayerInfo.GetNativeDisplayID() == 55)
            assert(C_PlayerInfo.IsDisplayRaceNative(), 'a form')"#,
        );
        set(&mut app, 60);
        run(
            &mut app,
            "assert(C_PlayerInfo.IsDisplayRaceNative() == false)",
        );
        set(&mut app, 55);
        run(&mut app, "assert(C_PlayerInfo.IsDisplayRaceNative())");
    }
}
