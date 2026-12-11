//! The gossip getters' reads at the call, the call host's half of
//! [`benilla_ui::script::GossipQuery`]: the message's slots and the drawn text as the handlers and
//! the selects left them (`0xbbbe90`, `0xbb74c0`, `0xbbb678`), which a close leaves for the getters
//! (`0x4e1fa0`).

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use benilla_ui::script::live::LiveAsk;
use benilla_ui::script::GossipQuery;

use super::GossipState;

/// What the gossip getters read as they run; the store absent in a harness without the gossip
/// window, where the getters read the VM's copy.
#[derive(SystemParam)]
pub(crate) struct GossipLive<'w> {
    state: Option<Res<'w, GossipState>>,
    #[cfg(feature = "pfui")]
    giver: Option<Res<'w, crate::ui_quest::QuestGiver>>,
    #[cfg(feature = "pfui")]
    quest_log: Option<Res<'w, crate::ui_quest_log::QuestLog>>,
}

impl crate::script_calls::live::LiveFamily for GossipLive<'_> {
    fn answer(&mut self, ask: &mut LiveAsk<'_>) -> bool {
        #[cfg(feature = "pfui")]
        if ask.answer(
            |_: &benilla_ui::script::pfui_host::gossip_info::GossipInfoQuery| {
                let quest_info = |id: u32| {
                    self.quest_log
                        .as_deref()
                        .and_then(|log| log.template_store().get(id))
                        .map_or(0, |t| t.quest_type)
                };
                Some(
                    self.state
                        .as_deref()
                        .and_then(|state| info(state, &quest_info))
                        .or_else(|| greeting(self.giver.as_deref()?, &quest_info)),
                )
            },
        ) {
            return true;
        }
        ask.answer(|_: &GossipQuery| self.state.as_deref().map(super::menu))
    }
}

/// ClassicAPI's `C_GossipInfo` rows: the window's wire option indices, icons and quest ids, while
/// a window is live (opened, its text no longer pending); each quest with its cached record's
/// `QuestInfo` id, 0 when not cached.
#[cfg(feature = "pfui")]
fn info(
    state: &GossipState,
    quest_info: &dyn Fn(u32) -> u32,
) -> Option<benilla_ui::script::pfui_host::gossip_info::GossipInfo> {
    (state.npc.is_some() && !state.pending).then(|| {
        benilla_ui::script::pfui_host::gossip_info::GossipInfo {
            options: state
                .options
                .iter()
                .filter(|o| (o.index as i32) >= 0)
                .map(|o| (o.index, o.icon, o.message.clone()))
                .collect(),
            quests: state
                .quests
                .iter()
                .map(|(id, icon, level, title)| {
                    (*id, *icon, *level, title.clone(), quest_info(*id))
                })
                .collect(),
            greeting: false,
        }
    })
}

/// A quest greeting's rows while its session is live: the questgiver window is open for the NPC
/// the greeting came from (ClassicAPI's `GreetingSessionActive`), its detail panels included.
#[cfg(feature = "pfui")]
fn greeting(
    giver: &crate::ui_quest::QuestGiver,
    quest_info: &dyn Fn(u32) -> u32,
) -> Option<benilla_ui::script::pfui_host::gossip_info::GossipInfo> {
    let pools = &giver.pools;
    (pools.npc != 0 && giver.npc == Some(pools.npc)).then(|| {
        benilla_ui::script::pfui_host::gossip_info::GossipInfo {
            options: Vec::new(),
            quests: pools
                .rows
                .iter()
                .map(|(id, icon, level, title)| {
                    (*id, *icon, *level, title.clone(), quest_info(*id))
                })
                .collect(),
            greeting: true,
        }
    })
}
