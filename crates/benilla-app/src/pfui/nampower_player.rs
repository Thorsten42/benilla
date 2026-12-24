//! The host's half of Nampower's functions over the player's state
//! ([`benilla_pfui::nampower_player`]): the raid marks, the range pre-check and the pending strike.
//!
//! Follows Nampower's `spell_scripts.cpp` and `unit_scripts.cpp`.

use benilla_pfui::nampower_player::query::{RaidBoard, RangeCheck, StrikePending};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

#[derive(SystemParam)]
pub(crate) struct NampowerPlayerLive<'w, 's> {
    group: Option<Res<'w, crate::ui_party::GroupState>>,
    strike: Option<Res<'w, crate::spell::QueuedMeleeSpell>>,
    range: super::spells::SpellRangeLive<'w, 's>,
}

impl crate::script_calls::live::LiveFamily for NampowerPlayerLive<'_, '_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|_: &RaidBoard| Some(self.group.as_deref()?.raid_targets))
            || ask.answer(|_: &StrikePending| Some(self.strike.as_deref()?.current().is_some()))
            || ask.answer(|q: &RangeCheck| self.range.precheck(q.spell, q.target))
    }
}
