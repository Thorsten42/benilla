//! ClassicAPI's `UNIT_SPELLCAST_SENT` and its local `UNIT_SPELLCAST_FAILED` / `_QUIET` on the
//! cast's report lane (`spell/CastEvents.cpp`, `OnSend`, `SpellFailed_h`): the player's spell send
//! and the player's cast refused before it left, readied where the reports are, so each fires
//! inside the script call that made it, or at its place among the lanes.

use benilla_ui::script::UiScript;

use crate::ui_action::Spells;

/// The send's event: its spell's name and rank, its unit target, and the castGUID the pfUI host
/// mints and holds for the cast ([`benilla_ui::script::pfui_host::casts::sent`]), which keeps
/// `combo`, the player's combo points and their unit now, for the finisher's duration.
pub(super) fn ready(
    script: &UiScript,
    spells: Option<&Spells>,
    spell_id: u32,
    target: Option<u64>,
    combo: (u8, u64),
) -> super::Ready {
    let def = spells.and_then(|s| s.catalog.get(spell_id));
    let name = def.map(|d| d.name.clone()).unwrap_or_default();
    let rank = def.and_then(|d| d.rank.clone()).unwrap_or_default();
    super::Ready::Sent(
        target,
        benilla_ui::script::pfui_host::casts::sent(script.lua(), spell_id, name, rank, combo),
    )
}

/// A local refusal's events: `UNIT_SPELLCAST_FAILED` or `_QUIET` by its reason
/// ([`benilla_ui::script::pfui_host::casts::refused`]), then Nampower's `SPELL_FAILED_SELF` with
/// `failedByServer` 0 (`Spell_C_SpellFailedHook` runs for the client's own refusals too).
pub(super) fn refused(
    script: &UiScript,
    spells: Option<&Spells>,
    spell_id: u32,
    reason: u8,
) -> Vec<super::Ready> {
    let def = spells.and_then(|s| s.catalog.get(spell_id));
    let name = def.map(|d| d.name.clone()).unwrap_or_default();
    let rank = def.and_then(|d| d.rank.clone()).unwrap_or_default();
    let (event, args) = benilla_ui::script::pfui_host::casts::refused(spell_id, reason, name, rank);
    let mut out = vec![super::Ready::Event(event, args)];
    #[cfg(feature = "nampower")]
    if benilla_pfui::nampower::installed(script.lua()) {
        if let Some(args) = crate::pfui::nampower::failed_self(spell_id, reason, false) {
            benilla_pfui::nampower::spell_failed(script.lua(), spell_id);
            out.push(super::Ready::Event("SPELL_FAILED_SELF", args));
        }
    }
    #[cfg(not(feature = "nampower"))]
    let _ = script;
    out
}
