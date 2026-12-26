//! What a spell packet does to the layer's extra action slots ([`crate::pfui::action_slots`]),
//! each after the bar's own pass over its 120. None of it reaches the server.
//!
//! Follows ClassicAPI's `action/ExtendedUpkeep.cpp`.

use std::collections::HashMap;

use benilla_protocol::messages::{ActionButton, ACTION_KIND_SPELL};
use benilla_ui::script::{macro_slot_id, MacroBinding};

use super::{SpellSlots, Spells};
use crate::field_watch::{FieldNotice, NoticeLane};

impl SpellSlots<'_, '_> {
    /// The extra slots that stand for `spell`, in order.
    fn extra_for(
        &self,
        spell: u32,
        records: &Option<HashMap<u32, MacroBinding>>,
    ) -> Vec<(u32, ActionButton)> {
        self.slots
            .extra
            .iter()
            .filter(|(_, word)| spell != 0 && self.slot_spell(word, records) == Some(spell))
            .map(|(action, &word)| (action, word))
            .collect()
    }

    /// `RefreshSpell`: each extra slot that stands for `spell` announced with its word kept, a
    /// learn's and an unlearn's end.
    pub(crate) fn refresh_extra(&mut self, spell: u32, lane: &mut NoticeLane) {
        for (action, _) in self.extra_for(spell, &self.macro_records()) {
            lane.write(FieldNotice::ActionSlotChanged { action });
        }
    }

    /// `Replace`: an extra slot's word of the spell `old` becomes `new`, stored once and
    /// announced; a macro's record gets `new` as its cached spell with no signal; an item's word
    /// stays. Whether a record changed.
    pub(super) fn replace_extra(
        &mut self,
        old: u32,
        new: u32,
        spells: Option<&Spells>,
        records: &mut Option<HashMap<u32, MacroBinding>>,
        lane: &mut NoticeLane,
    ) -> bool {
        let mut rebound = false;
        for (action, word) in self.extra_for(old, records) {
            if word.kind & 0xf0 == ACTION_KIND_SPELL {
                let word = ActionButton {
                    action: new,
                    kind: ACTION_KIND_SPELL,
                    ..word
                };
                self.slots.extra.set(action, new);
                let shown = self.spell_slot(word, spells);
                if let Some(script) = self.script.as_deref_mut() {
                    script.set_action(action, Some(shown));
                }
                lane.write(FieldNotice::ActionSlotChanged { action });
            } else if let Some(record) =
                macro_slot_id(word.kind, word.action).and_then(|id| records.as_mut()?.get_mut(&id))
            {
                record.spell = new as i32;
                rebound = true;
            }
        }
        rebound
    }
}
