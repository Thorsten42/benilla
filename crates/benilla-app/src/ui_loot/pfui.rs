//! The layer's auto-loot for a window a cast opens: the player's own Pick Pocket, Skinning and
//! Disenchant are put on the loot lane as they go off, ahead of the response they bring, and
//! decide the auto-loot byte there (`benilla_ui::script`'s `pfui_host::auto_loot`).
//!
//! Follows ClassicAPI's `loot/AutoLoot.cpp` (`OnSpellGo`).

use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::pfui_host::auto_loot::CastLoot;
use bevy::prelude::*;

use super::{LootState, Step};
use crate::net::{NetHandlerApp, SelfGuid};

pub(crate) fn register(app: &mut App) {
    app.net_handler(SessionEventKind::SpellGo, receive);
}

fn receive(
    In(event): In<SessionEvent>,
    me: Res<SelfGuid>,
    spells: Option<Res<crate::ui_action::Spells>>,
    mut loot: ResMut<LootState>,
) {
    let SessionEvent::SpellGo {
        caster, spell_id, ..
    } = event
    else {
        return;
    };
    if caster == 0 || Some(caster) != me.0 {
        return;
    }
    let cast = spells
        .as_ref()
        .and_then(|s| s.catalog.get(spell_id))
        .and_then(|spell| CastLoot::of(&spell.effects));
    if let Some(cast) = cast {
        loot.queue(Step::CastLoot(cast));
    }
}
