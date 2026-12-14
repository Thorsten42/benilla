//! The host's half of ClassicAPI's model scene actors
//! ([`benilla_ui::script::pfui_host::model_scene`]): the model file a creature or game object
//! display shows, and
//! the display a held unit shows, read at the call; and the feed of the scenes the VM published,
//! which `crate::portrait`'s scene booths draw.
//!
//! Follows ClassicAPI's `model/SceneActor.cpp`.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use benilla_ui::script::live::LiveAsk;
use benilla_ui::script::pfui_host::model_scene::{
    DisplayModelQuery, GameObjectModelQuery, SceneView, UnitDisplayQuery,
};
use benilla_ui::widget::FrameHandle;

use crate::script_calls::live::LiveFamily;

/// What the actors' setters read. Every member is optional, so a harness without them cannot
/// take the whole live-reads family down.
#[derive(SystemParam)]
pub(crate) struct SceneLive<'w, 's> {
    creatures: Option<Res<'w, crate::entities::Creatures>>,
    game_objects: Option<Res<'w, crate::entities::GameObjects>>,
    index: Option<Res<'w, crate::net::GuidIndex>>,
    nets: Query<'w, 's, &'static crate::net::NetEntity>,
}

impl LiveFamily for SceneLive<'_, '_> {
    fn answer(&mut self, ask: &mut LiveAsk<'_>) -> bool {
        ask.answer(|q: &DisplayModelQuery| {
            Some(
                self.creatures
                    .as_deref()
                    .and_then(|c| c.display_model_file(q.0)),
            )
        }) || ask.answer(|q: &GameObjectModelQuery| {
            Some(self.game_objects.as_deref().and_then(|g| g.model_path(q.0)))
        }) || ask.answer(|q: &UnitDisplayQuery| {
            let unit = self.index.as_deref().and_then(|i| i.0.get(&q.0).copied());
            Some(unit.and_then(|e| self.nets.get(e).ok()?.display_id))
        })
    }
}

/// Every shown scene the VM published this frame, and the VM.
#[derive(Resource, Default)]
pub(crate) struct SceneFeed {
    pub(crate) session: u64,
    pub(crate) rows: Vec<(FrameHandle, SceneView)>,
}

/// Lists the VM's shown scenes, after its paint pass.
pub(crate) fn feed_scenes(
    mut hosted_vm: crate::script_calls::HostedVm,
    mut feed: ResMut<SceneFeed>,
) {
    hosted_vm.run(|script| match script {
        Some(script) => {
            feed.session = script.session();
            feed.rows = script.model_scenes();
        }
        None => {
            feed.session = 0;
            feed.rows.clear();
        }
    })
}
