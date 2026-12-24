//! Keep independently observed quest-template packets across UI reloads, never across realms.
//!
//! Turtle's completed quests (ClassicAPI's `quest/Completed.cpp`), on the Turtle client alone: the
//! list lives in the process's store ([`super::SessionState`]), so it lasts through a `/reload`.
//! `SMSG_LOGIN_VERIFY_WORLD` empties it and asks the server (`.queststatuses`), the earliest
//! request the server answers; each `TWQUEST` addon message from the player adds its IDs, and the
//! last one of an answer replaces the list and raises `QUEST_QUERY_COMPLETE`; a confirmed turn-in
//! adds its quest and asks again. The messages stay addon traffic: the chat frame never prints
//! them and `CHAT_MSG_ADDON` still carries them, as the DLL only reads the packet.
//!
//! Follows ClassicAPI's `quest/Completed.cpp`, `quest/Details.cpp`.

use crate::net::{ChatKind, ClientCommand, NetCommands, NetHandlerApp};
use benilla_protocol::{messages::QuestTemplate, SessionEvent, SessionEventKind};
use benilla_ui::script::{
    pfui_host::quests::{self, CompletedQuests, Detail, Requirement, TWQUEST},
    UiScript,
};
use bevy::prelude::*;
use std::collections::HashMap;

#[derive(Resource, Default)]
struct State {
    templates: HashMap<u32, QuestTemplate>,
    generation: u64,
    completed: Vec<(u32, u32, u32)>,
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<State>();
    app.net_handler(SessionEventKind::QuestTemplate, receive);
    app.net_handler(SessionEventKind::QuestComplete, receive);
    app.net_handler(SessionEventKind::Disconnected, receive);
    app.net_handler(SessionEventKind::LoggedOut, receive);
    app.add_systems(Update, feed.in_set(super::InputSnapshots));
    app.add_systems(
        Update,
        feed_lifecycle
            .after(crate::ui_unit::UnitFeed)
            .in_set(crate::ui_script::UiFeed)
            .run_if(crate::ui_script::ingame_ui_up),
    );
    // `Turtle::Detected()`: elsewhere the request would reach guild chat.
    if cfg!(feature = "pfui-turtle") {
        app.net_handler(SessionEventKind::Worldport, completed_login);
        app.net_handler(SessionEventKind::Chat, completed_answer);
        app.net_handler(SessionEventKind::QuestComplete, completed_turn_in);
    }
}

/// `SendChatMessage(".queststatuses", "GUILD")`'s packet, without that verb's AFK clear and in
/// language 0, as `CGPlayer_C::SetAFK` sends its own: at `SMSG_LOGIN_VERIFY_WORLD` there is no
/// player object to read the race's language from. The server parses a command before it looks up
/// the guild, so it answers a player in none.
pub(crate) fn request(net: &NetCommands) {
    let _ = net.0.send(ClientCommand::Chat {
        kind: ChatKind::Guild,
        target: None,
        text: ".queststatuses".into(),
        language: Some(0),
    });
}

/// `SMSG_LOGIN_VERIFY_WORLD` (a worldport the client does not ack): the list empties and the
/// server is asked. It reads chat only once the player is in the world, which this packet's call
/// does, so this is the earliest request it answers.
fn completed_login(
    In(event): In<SessionEvent>,
    store: Res<super::SessionState>,
    net: Res<NetCommands>,
) {
    if let SessionEvent::Worldport {
        needs_ack: false, ..
    } = event
    {
        store.0.with(CompletedQuests::login);
        request(&net);
    }
}

/// A `TWQUEST` addon message in guild chat from the player (anyone in the guild can send one; the
/// server's answer comes from the player). The last one of an answer raises
/// `QUEST_QUERY_COMPLETE` inside its packet, ahead of the `CHAT_MSG_ADDON` the lanes fire for it,
/// as the DLL's chat hook does.
fn completed_answer(
    In(event): In<SessionEvent>,
    store: Res<super::SessionState>,
    me: Res<crate::net::SelfGuid>,
    script: Option<NonSend<UiScript>>,
) {
    let SessionEvent::Chat(message) = event else {
        return;
    };
    if message.chat_type != benilla_protocol::messages::CHAT_MSG_GUILD
        || message.language != benilla_protocol::messages::LANGUAGE_ADDON
        || message.sender_guid == 0
        || Some(message.sender_guid) != me.0
    {
        return;
    }
    let Some(ids) = message.text.strip_prefix(TWQUEST) else {
        return;
    };
    let answered = store
        .0
        .with(|completed: &mut CompletedQuests| completed.message(ids));
    if let (true, Some(script)) = (answered, script) {
        quests::query_complete(script.lua());
    }
}

/// A turn-in the server confirmed (`SMSG_QUESTGIVER_QUEST_COMPLETE`): its quest joins the list at
/// once, then the server is asked, whose answer drops a repeatable one again.
fn completed_turn_in(
    In(event): In<SessionEvent>,
    store: Res<super::SessionState>,
    net: Res<NetCommands>,
) {
    let SessionEvent::QuestComplete(complete) = event else {
        return;
    };
    if complete.quest_id == 0 {
        return;
    }
    store
        .0
        .with(|completed: &mut CompletedQuests| completed.turned_in(complete.quest_id));
    request(&net);
}

fn receive(In(event): In<SessionEvent>, mut state: ResMut<State>) {
    match event {
        SessionEvent::QuestTemplate(template) => {
            state.templates.insert(template.quest_id, *template);
        }
        SessionEvent::QuestComplete(complete) => {
            state
                .completed
                .push((complete.quest_id, complete.xp, complete.money));
            return;
        }
        SessionEvent::Disconnected { .. } | SessionEvent::LoggedOut => {
            state.templates.clear();
            state.completed.clear();
        }
        _ => return,
    }
    state.generation = state.generation.wrapping_add(1);
}

fn feed_lifecycle(
    script: Option<NonSend<UiScript>>,
    mut state: ResMut<State>,
    player: Query<&crate::net::ObjectStore, With<crate::net::SelfPlayer>>,
) {
    let Some(script) = script else { return };
    let Ok(player) = player.single() else { return };
    // A confirmation precedes the removal event, even when both land in the same frame.
    for (id, xp, copper) in std::mem::take(&mut state.completed) {
        quests::turned_in(script.lua(), id, xp, copper);
    }
    let slots = (0..benilla_protocol::messages::PLAYER_QUEST_LOG_SLOTS)
        .map(|slot| {
            player
                .0
                .player_quest_log(slot)
                .map(|quest| (quest.quest_id, quest.state))
                .unwrap_or_default()
        })
        .collect();
    quests::observe_log_slots(script.lua(), slots);
    quests::dispatch_log_events(script.lua());
}

fn project(template: &QuestTemplate, tag: Option<&str>) -> Detail {
    let mut requirements = Vec::new();
    for objective in &template.objectives {
        let raw = objective.creature_or_go;
        if raw != 0 {
            let game_object = raw & quests::GO_OBJECTIVE_BIT != 0;
            requirements.push(Requirement {
                kind: if game_object { "object" } else { "monster" }.into(),
                // A GameObject's entry with the wire's top bit, which the engine masks off
                // (`0x4e0390`).
                // Deviation: the DLL negates the signed field (`-npcOrGo`), answering
                // `0x80000000 - entry`; the layer answers the entry (CLASSICAPI-FINDINGS 19).
                id: if game_object {
                    raw & !quests::GO_OBJECTIVE_BIT
                } else {
                    raw
                },
                count: objective.required_count,
                text: objective.text.clone(),
            });
        }
    }
    for objective in &template.objectives {
        if objective.item_id != 0 {
            requirements.push(Requirement {
                kind: "item".into(),
                id: objective.item_id,
                count: objective.item_count,
                text: String::new(),
            });
        }
    }
    Detail {
        quest_id: template.quest_id,
        title: template.title.clone(),
        level: template.level,
        tag: tag.map(str::to_string),
        money: template.money,
        money_max_level: template.money_max_level,
        reward_spell: template.reward_spell,
        src_item: template.src_item_id,
        flags: template.flags,
        description: template.details.clone(),
        objectives: template.objectives_text.clone(),
        completion: template.end_text.clone(),
        poi: (template.point_map_id != 0).then_some((
            template.point_map_id,
            template.point_x,
            template.point_y,
            template.point_opt,
        )),
        rewards: template.rewards.to_vec(),
        choices: template.choices.to_vec(),
        requirements,
    }
}

fn feed(
    script: Option<NonSend<UiScript>>,
    state: Res<State>,
    tags: Option<Res<crate::ui_quest_log::QuestTagNamesRes>>,
    mut memo: Local<crate::ui_script::VmMemo<Option<u64>>>,
) {
    let Some(script) = script else { return };
    let last = memo.get(&script);
    if *last == Some(state.generation) {
        return;
    }
    quests::set_details(
        script.lua(),
        state.templates.values().map(|template| {
            project(
                template,
                tags.as_ref()
                    .and_then(|tags| tags.0.resolve(template.quest_type)),
            )
        }),
    );
    *last = Some(state.generation);
}
