//! Bounded retries of our own sends, driven only by transient server verdicts.
//!
//! Follows Nampower's `spellevents.cpp` (`Spell_C_SpellFailedHook`): a cast the server answers
//! `SPELL_FAILED_NOT_READY`, `ITEM_NOT_READY` or `SPELL_IN_PROGRESS` within 500 ms of its send
//! is sent again, at most three times. A spell or an item still cooling down is never retried
//! (with cooldown queueing on, a spell whose cooldown is inside its window waits in its lane
//! instead), and a non-GCD spell not when a cast of it succeeded within the last second.
//! Nampower's "GCD active, not retrying" branch reads `gcdEndMs` after `ResetCastFlags` zeroed it,
//! so it never holds a retry; none is built.

use super::*;
use crate::spell::cast_target::{resolve_cast_target, CastCandidates, CastWireTarget};

const MAX_RETRIES: u8 = 3;
/// A failure answers a send this recent or it is not retried (`castStartTimeMs > now - 500`).
const WINDOW_MS: u64 = 500;
/// A non-GCD spell that succeeded this recently is not retried: the failure came of spamming it.
const RECENT_SUCCESS: f64 = 1.0;
const MAX_SENT: usize = 16;
const ITEM_NOT_READY: u8 = 0x28;
const NOT_READY: u8 = 0x3c;
const SPELL_IN_PROGRESS: u8 = 0x61;

pub(super) struct Sent {
    pub(super) queued: Queued,
}

fn now_ms(script: &UiScript) -> u64 {
    (api::now(script.lua()) * 1000.0) as u64
}

/// Snapshot the bound wire target after the normal attack-pick continuation has finished.
fn bound_call(a: &Attempt, cast: &crate::spell::ScriptCast) -> Option<ScriptCall> {
    // An item's use names its item and its target already.
    if a.item.is_some()
        || matches!(
            a.call,
            ScriptCall::PfuiClick(ClickAction::GroundSpell { .. })
        )
    {
        return Some(a.call.clone());
    }
    let ctx = match &a.call {
        ScriptCall::PfuiClick(
            ClickAction::Spell { target, .. } | ClickAction::CastAt { target, .. },
        ) => cast.targeting.pfui_context(*target)?,
        _ => cast.targeting.context().self_bound(a.on_self),
    };
    let def = cast.ladder.spells.as_ref()?.catalog.get(a.spell)?;
    if crate::spell::cast_target::cast_target_mask(def) & 0x60 != 0 {
        let point = ctx.range.target_pos.filter(|p| p.is_finite())?;
        return Some(ScriptCall::PfuiClick(ClickAction::GroundSpell {
            spell_id: a.spell,
            point: Some(benilla_assets::coords::bevy_to_wow(point)),
            quick: false,
        }));
    }
    // As the attempt's own candidates (`crate::spell::cast_send`), the caster the active player.
    let candidates = CastCandidates {
        selection: ctx.selection_guid,
        selected: ctx.selected,
        selection_held: ctx.selection_held,
        caster: ctx.self_guid,
        auto_self: ctx.self_guid,
        auto_self_store: ctx.rel.self_store,
        main_hand_item: ctx.main_hand_item,
        long_range: {
            let row = cast
                .ladder
                .spells
                .as_ref()
                .and_then(|s| s.ranges.get(def.range_index));
            let targets = benilla_formats::RangeTargets {
                target: None,
                attack_target: None,
            };
            cast.ladder
                .spell_mods
                .min_max_range(def, row, ctx.range.caster, targets)
                .is_some_and(|(_, max)| max > crate::spell::cast_target::LONG_RANGE)
        },
    };
    match resolve_cast_target(Some(def), &candidates, ctx.auto_self_cast, &ctx.rel) {
        CastWireTarget::SelfImplicit => Some(ScriptCall::PfuiClick(ClickAction::TryCast {
            spell_id: a.spell,
            on_self: true,
        })),
        CastWireTarget::Unit(guid) => Some(ScriptCall::PfuiClick(ClickAction::Spell {
            spell_id: a.spell,
            target: guid,
        })),
        _ => None, // Item/GO/manual-cursor sends do not belong to this spell-only subset.
    }
}

pub(super) fn remember(script: &UiScript, a: &Attempt, cast: &crate::spell::ScriptCast) {
    let now = now_ms(script);
    if let Some(mut state) = script.lua().app_data_mut::<State>() {
        state.sent.remove(&a.spell);
        state
            .sent
            .retain(|_, sent| sent.queued.expires > now as f64 / 1000.0);
    }
    if api::cvar(script.lua(), "NP_RetryServerRejectedSpells") == 0.0 {
        return;
    }
    // Each send opens its own window; a retry carries the count left.
    let budget = match a.policy {
        QueuePolicy::Never => return,
        QueuePolicy::Release {
            retry: Some((left, _)),
            ..
        } => (left, now.saturating_add(WINDOW_MS)),
        _ => (MAX_RETRIES, now.saturating_add(WINDOW_MS)),
    };
    let Some(def) = cast
        .ladder
        .spells
        .as_ref()
        .and_then(|s| s.catalog.get(a.spell))
    else {
        return;
    };
    if !retryable(def) {
        return;
    }
    let Some(call) = bound_call(a, cast) else {
        return;
    };
    let mut state = script.lua().app_data_mut::<State>().expect("queue");
    if state.sent.len() >= MAX_SENT {
        return; // Never grow an unbounded history of unanswered packets.
    }
    state.sent.insert(
        a.spell,
        Sent {
            queued: Queued {
                call,
                spell: a.spell,
                item: a.item,
                ready_after: None,
                expires: budget.1 as f64 / 1000.0,
                gcd_only: a.item.is_some(),
                lane: lane(a.spell, def),
                category: def.start_recovery_category,
                ground: crate::spell::cast_target::cast_target_mask(def) & 0x60 != 0,
                retry: Some(budget),
            },
        },
    );
}

/// Acceptance can race a scheduled retry. Remove only retries, preserving newer user requests.
pub(crate) fn accept(script: &UiScript, spell: u32) {
    let now = api::now(script.lua());
    answered(script, spell, true);
    let old = {
        let Some(mut state) = script.lua().app_data_mut::<State>() else {
            return;
        };
        state.sent.remove(&spell);
        // Nampower's `findNewestSuccessfulSpellId` times the success from its send; the answer
        // is later by the round trip.
        state.succeeded.insert(spell, now);
        let retry = |q: &Queued| q.spell == spell && q.retry.is_some();
        let mut old = Vec::new();
        if state.queued.as_ref().is_some_and(retry) {
            old.extend(state.queued.take().map(|q| (q.lane, q.spell)));
        }
        if state.on_swing.as_ref().is_some_and(retry) {
            old.extend(state.on_swing.take().map(|q| (q.lane, q.spell)));
        }
        state.non_gcd.retain(|q| {
            if retry(q) {
                old.push((q.lane, q.spell));
                false
            } else {
                true
            }
        });
        old
    };
    for (lane, spell) in old {
        event(script, lane.popped(), spell);
    }
}

/// The item our unanswered send of `spell` used.
pub(crate) fn sent_item(script: &UiScript, spell: u32) -> Option<ItemKey> {
    let state = script.lua().app_data_ref::<State>()?;
    state.sent.get(&spell)?.queued.item
}

/// The server refused our cast of `spell` with `reason`; `cooldown_ms` is the spell's own
/// cooldown left, or its item's ([`sent_item`]), the GCD aside.
/// Deviation: Nampower's `GetRemainingCooldownForSpell` means to leave the GCD out but compares
/// the millisecond duration with 1.5, so the GCD counts there and a GCD spell refused "not ready"
/// is never retried; the GCD is left out here.
pub(crate) fn reject(script: &UiScript, spell: u32, reason: u8, cooldown_ms: u32) {
    let lua = script.lua();
    answered(script, spell, false);
    let Some(mut q) = lua
        .app_data_mut::<State>()
        .and_then(|mut state| state.sent.remove(&spell))
        .map(|sent| sent.queued)
    else {
        return;
    };
    if !matches!(reason, ITEM_NOT_READY | NOT_READY | SPELL_IN_PROGRESS)
        || (reason == ITEM_NOT_READY && q.item.is_some() && cooldown_ms > 0)
    {
        return;
    }
    let now = api::now(lua);
    if reason == NOT_READY && cooldown_ms > 0 {
        // Still cooling down: queued for the cooldown's end inside the window, else dropped.
        if api::cvar(lua, "NP_QueueSpellsOnCooldown") == 0.0
            || f64::from(cooldown_ms) >= api::cvar(lua, "NP_CooldownQueueWindowMs")
        {
            return;
        }
        q.retry = None;
    } else {
        if api::cvar(lua, "NP_RetryServerRejectedSpells") == 0.0 {
            return;
        }
        let Some((left, deadline)) = q.retry else {
            return;
        };
        if left == 0 || (now * 1000.0) as u64 >= deadline {
            return;
        }
        q.retry = Some((left - 1, deadline));
        let max = api::cvar(lua, "NP_MaxBufferIncreaseMs");
        if let Some(mut state) = lua.app_data_mut::<State>() {
            state.buffer.refused(now, max);
        }
        let blocked = match q.lane {
            Lane::NonGcd => lua.app_data_ref::<State>().is_some_and(|state| {
                state
                    .succeeded
                    .get(&spell)
                    .is_some_and(|at| now - at < RECENT_SUCCESS)
            }),
            Lane::Normal => false,
            // Deviation: an on-swing strike's retry waits in its own lane and ignores the GCD;
            // Nampower files it as a normal cast, which would put a swing spell through the GCD
            // queue and replace the normal spell queued there.
            Lane::OnSwing => false,
        };
        if blocked {
            return;
        }
    }
    q.ready_after = None;
    q.expires = now + f64::from(cooldown_ms) / 1000.0 + 3.0;
    let lane = q.lane;
    {
        let mut state = lua.app_data_mut::<State>().expect("queue");
        // Deviation: a later player request wins; Nampower's retry overwrites the normal queue
        // (`gLastNormalCastParams = *castParams`), dropping a spell queued since the send.
        match lane {
            Lane::Normal if state.queued.is_none() => state.queued = Some(q),
            Lane::OnSwing if state.on_swing.is_none() => state.on_swing = Some(q),
            Lane::NonGcd
                if state.non_gcd.len() < 6
                    && !state.non_gcd.iter().any(|old| old.spell == spell) =>
            {
                state.non_gcd.push_back(q)
            }
            _ => return,
        }
    }
    event(script, lane.pushed(), spell);
}
