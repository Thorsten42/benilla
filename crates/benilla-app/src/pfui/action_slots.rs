//! The layer's action slots 121 to 360: their words, and the character's file that keeps them, as
//! no packet carries them. The bar's verbs, its state walk and its recounts take them beside the
//! wire's 120 ([`ActionSlots::at`], [`ActionSlots::words`]); what a learned, unlearned or
//! superseded spell does to them is the bar's own legs' ([`SpellSlots`]).
//!
//! Follows ClassicAPI's `action/Extended.cpp`, `action/ExtendedState.cpp`,
//! `action/ExtendedDrag.cpp`, `action/ExtendedUse.cpp` and `action/ExtendedUpkeep.cpp`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use benilla_protocol::messages::{ActionButton, ACTION_KIND_ITEM};
use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::{macro_slot_id, UiScript};
use bevy::prelude::*;

use crate::field_watch::NoticeLane;
use crate::net::NetHandlerApp;
use crate::ui_action::{ActionSlots, SpellSlots};

/// The first slot past the wire's 120, as a Lua action id.
const FIRST_SLOT: u32 = 121;
/// The last one; 181 to 360 are the newer clients' gamepad storage.
pub(crate) const LAST_SLOT: u32 = 360;

/// The slots' words, and the character's file they are kept in.
#[derive(Default)]
pub(crate) struct ExtraSlots {
    /// By Lua action id. [`ActionButton::slot`] is the wire's index, which these have none of, and
    /// stays 0.
    words: BTreeMap<u32, ActionButton>,
    /// The character's file; `None` before a game entry and where nothing is saved (a capture).
    path: Option<PathBuf>,
}

impl ExtraSlots {
    /// Whether the 1-based `action` is one of these slots.
    pub(crate) fn owns(action: u32) -> bool {
        (FIRST_SLOT..=LAST_SLOT).contains(&action)
    }

    /// The word at the 1-based `action`.
    pub(crate) fn get(&self, action: u32) -> Option<&ActionButton> {
        self.words.get(&action)
    }

    /// The filled slots by their 1-based ids, in order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (u32, &ActionButton)> {
        self.words.iter().map(|(&action, word)| (action, word))
    }

    /// `Extended::Set`: the word of the 1-based `action` stored, 0 clearing it, and the
    /// character's file written.
    pub(crate) fn set(&mut self, action: u32, packed: u32) {
        match word(packed) {
            Some(word) => self.words.insert(action, word),
            None => self.words.remove(&action),
        };
        let Some(path) = &self.path else {
            return;
        };
        if let Err(e) = crate::local_state::write_atomic(path, &to_text(&self.words)) {
            warn!("action slots: cannot write {}: {e}", path.display());
        }
    }

    /// `Load` over `Forget`: the last character's words gone, and this one's read from `path`.
    fn load(&mut self, path: Option<PathBuf>) {
        self.words = path
            .as_ref()
            .and_then(|path| match std::fs::read_to_string(path) {
                Ok(text) => Some(from_text(&text)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => {
                    warn!("action slots: cannot read {}: {e}", path.display());
                    None
                }
            })
            .unwrap_or_default();
        self.path = path;
    }
}

/// `StorableWord`: a packed word that is a spell's, a macro's or an item's; an empty word and
/// any other tag are none. An equipment set's placement is the layer's Lua side's.
fn word(packed: u32) -> Option<ActionButton> {
    let (kind, action) = ((packed >> 24) as u8, packed & 0x00ff_ffff);
    let known =
        matches!(packed & 0xf000_0000, 0 | 0x8000_0000) || macro_slot_id(kind, action).is_some();
    (packed != 0 && known).then_some(ActionButton {
        slot: 0,
        action,
        kind,
    })
}

/// The file's text, ClassicAPI's `ClassicAPI_ActionSlots.txt` line for line.
fn to_text(words: &BTreeMap<u32, ActionButton>) -> String {
    let mut out = String::from("# ClassicAPI action slots 121-360: <slot> <action word>\n");
    for (action, word) in words {
        let packed = (u32::from(word.kind) << 24) | word.action;
        out.push_str(&format!("{action} 0x{packed:08X}\n"));
    }
    out
}

/// The words of a file's text: one `<slot> <word>` a line, a line that starts with `#`, names a
/// slot outside 121 to 360 or holds no word of ours left out.
fn from_text(text: &str) -> BTreeMap<u32, ActionButton> {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let action = parts.next()?.parse().ok()?;
            let number = parts.next()?;
            let packed = match number.strip_prefix("0x").or(number.strip_prefix("0X")) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            ExtraSlots::owns(action).then_some((action, word(packed)?))
        })
        .collect()
}

/// `RepaintItem`'s slots: those that hold `entry`, in order, as the VM's copy of the bar has them.
pub(crate) fn holding(script: &UiScript, entry: u32) -> Vec<u32> {
    (FIRST_SLOT..=LAST_SLOT)
        .filter(|&action| {
            script
                .action_slot(action)
                .is_some_and(|slot| slot.kind == ACTION_KIND_ITEM && slot.action == entry)
        })
        .collect()
}

pub(super) fn register(app: &mut App) {
    app.net_handler(SessionEventKind::Connected, on_game_entry);
    app.net_handler(SessionEventKind::SpellLearned, on_spell_learned);
}

/// The game entry, which knows the character: its words read from its file.
fn on_game_entry(
    In(ev): In<SessionEvent>,
    mut slots: ResMut<ActionSlots>,
    roster: Option<Res<crate::glue_session::roster::Roster>>,
) {
    if let SessionEvent::Connected { .. } = ev {
        let path = roster
            .as_deref()
            .and_then(crate::ui_macro::identity)
            .and_then(|(realm, name)| crate::local_state::action_slots_path(&realm, &name));
        slots.extra.load(path);
    }
}

/// `Learn_h`: after the engine's own learn, each of these slots that stands for the spell is
/// announced.
fn on_spell_learned(In(ev): In<SessionEvent>, mut bar: SpellSlots, mut lane: ResMut<NoticeLane>) {
    if let SessionEvent::SpellLearned { spell_id } = ev {
        bar.refresh_extra(spell_id, &mut lane);
    }
}

#[cfg(test)]
#[path = "action_slots_tests.rs"]
mod tests;
