//! Cast timing comes from real spell packets; this module owns no stock casting state.
//!
//! Follows ClassicAPI's `spell/Cast.cpp` and `spell/CastEvents.cpp`.

use crate::net::NetHandlerApp;
use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::{
    pfui_host::casts::{self, Cast},
    UiScript,
};
use bevy::platform::time::Instant;
use bevy::prelude::*;
use std::collections::HashMap;
use std::time::Duration;

#[derive(Clone)]
struct Observed {
    info: Cast,
    start: Instant,
    end: Instant,
    /// A remote channel its caster's `UNIT_CHANNEL_SPELL` has shown (`RemoteCast::confirmed`):
    /// from then on the field leaving it ends the channel.
    confirmed: bool,
}

struct RemoteChannel {
    cast: Observed,
    awaiting_go: bool,
}

/// A cast that ended, when, and whether its end was reported as interrupted (`g_ended*`).
struct Ended {
    cast: Observed,
    at: Instant,
    interrupted: bool,
}

#[derive(Resource, Default)]
struct State {
    active: HashMap<u64, Observed>,
    /// Each caster's cast's unit target, as its start named it (`UnitSpellTargetName`).
    targets: HashMap<u64, u64>,
    remote_channels: HashMap<u64, RemoteChannel>,
    recent: HashMap<(u64, u32), Ended>,
    /// The player's channel's SUCCEEDED, held for its CHANNEL_START (`g_pendingChanSuccSpell`).
    deferred_success: Option<(u32, Instant)>,
    edges: Vec<(u64, &'static str, Observed)>,
}

/// `kEndWindowMs`: a server INTERRUPTED within this of an interrupt already reported is that one.
const END_WINDOW: Duration = Duration::from_secs(1);
/// `kChanSuccDeferMs`: a held channel SUCCEEDED no CHANNEL_START claims fires alone after this.
const CHANNEL_SUCCESS_DEFER: Duration = Duration::from_millis(500);
/// How long an ended cast lends its record to a late `SMSG_SPELL_GO`.
const RECENT: Duration = Duration::from_secs(2);

/// `SPELL_FAILED_INTERRUPTED` and `SPELL_FAILED_INTERRUPTED_COMBAT` (`IsInterruptResult`).
fn interrupt_result(reason: Option<u8>) -> bool {
    matches!(reason, Some(0x23 | 0x24))
}

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct CastFeed;

/// A cast's details as the getters and events show them, with a fresh castGUID.
fn cast_info(spell: u32, display: Option<&benilla_formats::SpellDisplay>, channel: bool) -> Cast {
    Cast {
        spell_id: spell,
        name: display.map(|s| s.name.clone()).unwrap_or_default(),
        rank: display.and_then(|s| s.rank.clone()).unwrap_or_default(),
        // Deviation: the DLL's `textureID` for a spell with the placeholder icon is the
        // icon of the item cast from, else of the item it makes (`PushCastIcon`), as
        // `GetSpellInfo`'s; this is the spell's own.
        icon: display.and_then(|s| s.icon.clone()),
        start_ms: 0.0,
        end_ms: 0.0,
        tradeskill: display
            .is_some_and(|s| s.attributes & benilla_formats::SPELL_ATTR_IS_TRADESKILL != 0),
        cast_guid: casts::new_cast_guid(spell),
        delay_ms: 0,
        channel,
        silenceable: display.is_some_and(super::interrupts::silenceable),
    }
}

impl State {
    fn record(
        &mut self,
        spell: u32,
        duration: u32,
        channel: bool,
        now: Instant,
        spells: Option<&crate::ui_action::Spells>,
    ) -> Observed {
        let display = spells.and_then(|spells| spells.catalog.get(spell));
        Observed {
            start: now,
            end: now + Duration::from_millis(u64::from(duration)),
            info: cast_info(spell, display, channel),
            confirmed: false,
        }
    }

    /// The end events of a cast (`PollPlayer`, `PollRemote`): a channel's CHANNEL_STOP, a cut-short
    /// cast's INTERRUPTED then STOP, any other cast's STOP.
    fn push_end(&mut self, guid: u64, cast: Observed, interrupted: bool, now: Instant) {
        let interrupted = interrupted && !cast.info.channel;
        if cast.info.channel {
            self.edges
                .push((guid, "UNIT_SPELLCAST_CHANNEL_STOP", cast.clone()));
        } else {
            if interrupted {
                self.edges
                    .push((guid, "UNIT_SPELLCAST_INTERRUPTED", cast.clone()));
            }
            self.edges.push((guid, "UNIT_SPELLCAST_STOP", cast.clone()));
        }
        self.recent.insert(
            (guid, cast.info.spell_id),
            Ended {
                cast,
                at: now,
                interrupted,
            },
        );
    }

    /// Ends `guid`'s cast of `spell`, if that is its cast.
    fn stop(&mut self, guid: u64, spell: u32, interrupted: bool, now: Instant) -> Option<Observed> {
        if !self
            .active
            .get(&guid)
            .is_some_and(|s| s.info.spell_id == spell)
        {
            return None;
        }
        let cast = self.active.remove(&guid)?;
        self.push_end(guid, cast.clone(), interrupted, now);
        Some(cast)
    }

    /// Ends whatever `guid` casts, for a new cast that supersedes it.
    fn supersede(&mut self, guid: u64, interrupted: bool, now: Instant) {
        if let Some(old) = self.active.remove(&guid) {
            self.push_end(guid, old, interrupted, now);
        }
    }
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<State>();
    app.net_handler(SessionEventKind::SpellStart, receive);
    app.net_handler(SessionEventKind::SpellGo, receive);
    app.net_handler(SessionEventKind::SpellFailedOther, receive);
    app.net_handler(SessionEventKind::CastResult, receive);
    app.net_handler(SessionEventKind::SpellDelayed, receive);
    app.net_handler(SessionEventKind::ChannelStart, receive);
    app.net_handler(SessionEventKind::ChannelUpdate, receive);
    app.net_handler(SessionEventKind::Disconnected, receive);
    app.net_handler(SessionEventKind::LoggedOut, receive);
    app.add_systems(
        Update,
        feed.in_set(super::InputSnapshots)
            .in_set(CastFeed)
            .run_if(crate::ui_script::ingame_ui_up),
    );
}

fn receive(
    In(event): In<SessionEvent>,
    mut state: ResMut<State>,
    me: Res<crate::net::SelfGuid>,
    spells: Option<Res<crate::ui_action::Spells>>,
    objects: crate::net::Objects,
) {
    let now = Instant::now();
    let def_of = |spell: u32| {
        spells
            .as_deref()
            .and_then(|spells| spells.catalog.get(spell))
    };
    match event {
        SessionEvent::SpellStart {
            caster,
            spell_id,
            cast_time_ms,
            target,
            ..
        } if caster != 0 => {
            state.remote_channels.remove(&caster);
            match target.filter(|target| *target != 0) {
                Some(target) => state.targets.insert(caster, target),
                None => state.targets.remove(&caster),
            };
            let mine = me.0 == Some(caster);
            let def = def_of(spell_id);
            let channeled = def.is_some_and(|d| d.tooltip_channeled());
            if cast_time_ms > 0 {
                // Deviation: the DLL stamps the player's cast as the client starts it, with the
                // client's own cast time (`CastStartSet_h`), and snaps its end to this packet's;
                // this stamps it from the packet, a round trip later.
                // Deviation: a remote unit's new cast replaces its old one with no event in the
                // DLL (`AllocRemoteEvt`); this ends the old one with its STOP.
                state.supersede(caster, false, now);
                state.recent.remove(&(caster, spell_id));
                let regular = state.record(spell_id, cast_time_ms, false, now, spells.as_deref());
                if !mine && channeled {
                    // Deviation: the DLL shows another unit's cast-then-channel spell's channel
                    // only through its `UNIT_CHANNEL_SPELL`, with no times and no CHANNEL_START;
                    // this times it from the cast's end, confirmed by that field.
                    let duration = spells.as_deref().zip(def).map_or(0, |(spells, def)| {
                        duration(spells, def, objects.object(caster), None)
                    });
                    if duration > 0 {
                        let mut cast =
                            state.record(spell_id, duration as u32, true, now, spells.as_deref());
                        cast.info.cast_guid.clone_from(&regular.info.cast_guid);
                        cast.start += Duration::from_millis(u64::from(cast_time_ms));
                        cast.end += Duration::from_millis(u64::from(cast_time_ms));
                        state.remote_channels.insert(
                            caster,
                            RemoteChannel {
                                cast,
                                awaiting_go: true,
                            },
                        );
                    }
                }
                state.active.insert(caster, regular.clone());
                state.edges.push((caster, "UNIT_SPELLCAST_START", regular));
            } else if channeled && !mine {
                // Another unit's instant channel starts here (`HandleSpellStart`): observers
                // receive no MSG_CHANNEL_START. A spell with no channel bar shows none
                // (`HidesChannelBar`).
                if def.is_some_and(|d| d.no_channel_bar()) {
                    return;
                }
                // Deviation: the DLL times it by the spell's duration at the player's own
                // level (`GetSpellDuration` with the player as caster); this takes the caster's.
                let duration = spells.as_deref().zip(def).map_or(0, |(spells, def)| {
                    duration(spells, def, objects.object(caster), None)
                });
                if duration > 0 {
                    state.supersede(caster, false, now);
                    state.recent.remove(&(caster, spell_id));
                    let cast =
                        state.record(spell_id, duration as u32, true, now, spells.as_deref());
                    state.active.insert(caster, cast.clone());
                    state
                        .edges
                        .push((caster, "UNIT_SPELLCAST_CHANNEL_START", cast));
                }
            }
        }
        SessionEvent::SpellGo {
            caster, spell_id, ..
        } => {
            let mine = me.0 == Some(caster);
            let current = state
                .active
                .get(&caster)
                .filter(|s| s.info.spell_id == spell_id)
                .cloned();
            if mine && def_of(spell_id).is_some_and(|d| d.tooltip_channeled()) {
                // The player's channel: its SUCCEEDED follows its CHANNEL_START
                // (`OnPlayerSucceeded`). A cast-then-channel spell's cast ends here.
                // Deviation: the DLL leaves that cast's end unexplained and so reports it
                // INTERRUPTED (`PollPlayer`); this ends it with its STOP.
                match current {
                    Some(cast) if cast.info.channel => {
                        state.edges.push((caster, "UNIT_SPELLCAST_SUCCEEDED", cast));
                    }
                    Some(_) => {
                        state.stop(caster, spell_id, false, now);
                        state.deferred_success = Some((spell_id, now));
                    }
                    None => state.deferred_success = Some((spell_id, now)),
                }
                return;
            }
            if let Some(cast) = current.as_ref().filter(|s| s.info.channel) {
                // Another unit's instant channel took effect; it runs on (`PollRemote`).
                state
                    .edges
                    .push((caster, "UNIT_SPELLCAST_SUCCEEDED", cast.clone()));
                return;
            }
            if let Some(pending) = state
                .remote_channels
                .get_mut(&caster)
                .filter(|pending| pending.cast.info.spell_id == spell_id)
            {
                if pending.awaiting_go {
                    let span = pending.cast.end.duration_since(pending.cast.start);
                    pending.cast.start = now;
                    pending.cast.end = now + span;
                    pending.awaiting_go = false;
                }
            }
            let recent = state
                .recent
                .remove(&(caster, spell_id))
                .filter(|ended| !ended.interrupted && now.duration_since(ended.at) < RECENT)
                .map(|ended| ended.cast);
            let pending = state
                .remote_channels
                .get(&caster)
                .filter(|pending| pending.cast.info.spell_id == spell_id)
                .map(|pending| pending.cast.clone());
            let was_regular = current.is_some();
            let record = current
                .or(recent)
                .or(pending)
                .unwrap_or_else(|| state.record(spell_id, 0, false, now, spells.as_deref()));
            if was_regular {
                state.active.remove(&caster);
            }
            state
                .edges
                .push((caster, "UNIT_SPELLCAST_SUCCEEDED", record.clone()));
            if was_regular {
                state.edges.push((caster, "UNIT_SPELLCAST_STOP", record));
            }
        }
        SessionEvent::SpellFailedOther { caster, spell_id } => {
            // `HandleCastAborted`: the cast is cut short.
            if state
                .remote_channels
                .get(&caster)
                .is_some_and(|pending| pending.cast.info.spell_id == spell_id)
            {
                state.remote_channels.remove(&caster);
            }
            state.stop(caster, spell_id, true, now);
        }
        SessionEvent::CastResult {
            spell_id,
            success: false,
            reason,
            ..
        } => {
            let Some(guid) = me.0 else {
                return;
            };
            // `SpellFailed_h`.
            if reason.is_some_and(casts::quiet_failure) {
                // A quiet failure takes a local GUID and leaves the cast running.
                let mut record = state.record(spell_id, 0, false, now, spells.as_deref());
                record.info.cast_guid = casts::new_local_cast_guid(spell_id);
                state
                    .edges
                    .push((guid, "UNIT_SPELLCAST_FAILED_QUIET", record));
                return;
            }
            let interrupt = interrupt_result(reason);
            let kind = if interrupt {
                "UNIT_SPELLCAST_INTERRUPTED"
            } else {
                "UNIT_SPELLCAST_FAILED"
            };
            if state
                .active
                .get(&guid)
                .is_some_and(|s| s.info.spell_id == spell_id && !s.info.channel)
            {
                // The cast in progress failed: why, then its STOP.
                let cast = state.active.remove(&guid).expect("checked");
                state.edges.push((guid, kind, cast.clone()));
                state.push_end(guid, cast, false, now);
                return;
            }
            if interrupt {
                // The server's reply to a cast the client already ended: dropped when that end
                // was reported as an interrupt, else reported on it.
                let recent = state
                    .recent
                    .get(&(guid, spell_id))
                    .filter(|ended| now.duration_since(ended.at) < END_WINDOW);
                if recent.is_some_and(|ended| ended.interrupted) {
                    return;
                }
                let record = recent
                    .map(|ended| ended.cast.clone())
                    .unwrap_or_else(|| state.record(spell_id, 0, false, now, spells.as_deref()));
                state.edges.push((guid, kind, record));
                return;
            }
            let record = state.record(spell_id, 0, false, now, spells.as_deref());
            state.edges.push((guid, kind, record));
        }
        SessionEvent::SpellDelayed { caster, delay_ms } => {
            if let Some(record) = state.active.get_mut(&caster).filter(|s| !s.info.channel) {
                record.end += Duration::from_millis(u64::from(delay_ms));
                record.info.delay_ms = record.info.delay_ms.saturating_add(delay_ms);
                let record = record.clone();
                state.edges.push((caster, "UNIT_SPELLCAST_DELAYED", record));
            }
        }
        SessionEvent::ChannelStart {
            spell_id,
            duration_ms,
        } => {
            let Some(guid) = me.0.filter(|_| duration_ms > 0) else {
                return;
            };
            // `StampChannel`: a channel supersedes any cast; a re-channel ends the old one
            // (`PollPlayer`'s `reChannel`).
            state.supersede(guid, true, now);
            if def_of(spell_id).is_some_and(|d| d.no_channel_bar()) {
                return;
            }
            let record = state.record(spell_id, duration_ms, true, now, spells.as_deref());
            state.active.insert(guid, record.clone());
            state
                .edges
                .push((guid, "UNIT_SPELLCAST_CHANNEL_START", record.clone()));
            if state
                .deferred_success
                .is_some_and(|(spell, _)| spell == spell_id)
            {
                state.deferred_success = None;
                state.edges.push((guid, "UNIT_SPELLCAST_SUCCEEDED", record));
            }
        }
        SessionEvent::ChannelUpdate { remaining_ms } => {
            if let Some(guid) = me.0 {
                if let Some(record) = state.active.get_mut(&guid).filter(|s| s.info.channel) {
                    if remaining_ms == 0 {
                        let spell = record.info.spell_id;
                        state.stop(guid, spell, false, now);
                    } else {
                        record.end = now + Duration::from_millis(u64::from(remaining_ms));
                        let record = record.clone();
                        state
                            .edges
                            .push((guid, "UNIT_SPELLCAST_CHANNEL_UPDATE", record));
                    }
                }
            }
        }
        SessionEvent::Disconnected { .. } | SessionEvent::LoggedOut => {
            state.active.clear();
            state.remote_channels.clear();
            state.edges.clear();
            state.recent.clear();
            state.deferred_success = None;
        }
        _ => {}
    }
}

fn project(record: &Observed, clock: &crate::ui_script::UiClock) -> Cast {
    let offset = |time: Instant| {
        let seconds = if time >= clock.anchor {
            time.duration_since(clock.anchor).as_secs_f64()
        } else {
            -clock.anchor.duration_since(time).as_secs_f64()
        };
        // ClassicAPI's millisecond timestamps share GetTime's epoch, not this frame's anchor.
        (clock.ui_now + seconds) * 1000.0
    };
    Cast {
        start_ms: offset(record.start),
        end_ms: offset(record.end),
        ..record.info.clone()
    }
}

fn feed(
    script: Option<NonSend<UiScript>>,
    mut state: ResMut<State>,
    clock: Res<crate::ui_script::UiClock>,
    me: Res<crate::net::SelfGuid>,
    channel: Res<crate::spell::ActiveChannel>,
    spells: Option<Res<crate::ui_action::Spells>>,
    casting: Query<(&crate::net::Guid, &crate::creature_anim::Casting)>,
    objects: crate::net::Objects,
) {
    let Some(script) = script else {
        state.edges.clear();
        return;
    };
    let now = Instant::now();
    state
        .recent
        .retain(|_, ended| now.duration_since(ended.at) < RECENT);
    // A held channel SUCCEEDED no CHANNEL_START claimed fires alone (`PollPlayer`'s loss guard).
    if let Some((spell, at)) = state.deferred_success {
        if now.duration_since(at) >= CHANNEL_SUCCESS_DEFER {
            state.deferred_success = None;
            if let Some(guid) = me.0 {
                let record = state.record(spell, 0, false, now, spells.as_deref());
                state.edges.push((guid, "UNIT_SPELLCAST_SUCCEEDED", record));
            }
        }
    }
    let live: HashMap<_, _> = casting
        .iter()
        .map(|(guid, cast)| (guid.0, cast.spell_id))
        .collect();
    let remote_spell = |guid| objects.object(guid).map(|store| store.unit_channel_spell());
    let mut stopped = Vec::new();
    state.active.retain(|guid, record| {
        let mine = me.0 == Some(*guid);
        let alive = if mine {
            // The player's cast runs until the engine clears it (`VAR_CURRENT_CAST_SPELL`); the
            // getters hide it past its end.
            if record.info.channel {
                channel.current(now) == Some(record.info.spell_id)
            } else {
                live.get(guid) == Some(&record.info.spell_id)
            }
        } else if now >= record.end {
            false
        } else if record.info.channel {
            // `PollRemoteChannels`: until the field shows the channel, the start stands; once
            // it has, the field leaving it ends the channel.
            if remote_spell(*guid) == Some(record.info.spell_id) {
                record.confirmed = true;
            }
            !record.confirmed || remote_spell(*guid) == Some(record.info.spell_id)
        } else {
            live.get(guid) == Some(&record.info.spell_id)
        };
        if !alive {
            // A cast cleared before its end with no SPELL_GO and no failure was cut short (a
            // cancel, a kick: `ClearCastingSpell`); one at its end ran out (`PollRemote`).
            let interrupted = mine || now < record.end;
            stopped.push((*guid, record.clone(), interrupted));
        }
        alive
    });
    for (guid, record, interrupted) in stopped {
        state.push_end(guid, record, interrupted, now);
    }
    let mut started = Vec::new();
    state.remote_channels.retain(|guid, pending| {
        if now >= pending.cast.end {
            return false;
        }
        if !pending.awaiting_go && remote_spell(*guid) == Some(pending.cast.info.spell_id) {
            started.push((*guid, pending.cast.clone()));
            return false;
        }
        true
    });
    for (guid, mut record) in started {
        state.supersede(guid, false, now);
        record.confirmed = true;
        state.active.insert(guid, record.clone());
        state
            .edges
            .push((guid, "UNIT_SPELLCAST_CHANNEL_START", record));
    }
    casts::set_casts(
        script.lua(),
        state
            .active
            .iter()
            .map(|(guid, record)| (*guid, project(record, &clock))),
    );
    let State {
        active, targets, ..
    } = &mut *state;
    targets.retain(|caster, _| active.contains_key(caster));
    casts::set_cast_targets(script.lua(), targets.iter().map(|(c, t)| (*c, *t)));
    for (guid, kind, record) in state.edges.drain(..) {
        casts::event(script.lua(), guid, kind, &project(&record, &clock));
    }
}

/// ClassicAPI's field-only channel (`FindUnitChannel`), asked inside `UnitChannelInfo`: the
/// spell another unit's `UNIT_CHANNEL_SPELL` shows, for a channel not seen to begin.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct FieldChannelLive<'w, 's> {
    spells: Option<Res<'w, crate::ui_action::Spells>>,
    objects: crate::net::Objects<'w, 's>,
}

impl crate::script_calls::live::LiveFamily for FieldChannelLive<'_, '_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|q: &casts::FieldChannelQuery| {
            let spell = self
                .objects
                .object(q.0)
                .map(|store| store.unit_channel_spell())
                .filter(|spell| *spell != 0)?;
            let def = self.spells.as_deref()?.catalog.get(spell)?;
            (!def.no_channel_bar()).then(|| cast_info(spell, Some(def), true))
        })
    }
}

/// A spell's duration as the caster's level scales it (`SpellDuration.dbc`), with the caster's
/// talent modifiers when known: what an observer's channel bar and Nampower's queue time.
pub(super) fn duration(
    spells: &crate::ui_action::Spells,
    def: &benilla_formats::SpellDisplay,
    caster: Option<&benilla_protocol::ObjectFields>,
    mods: Option<&crate::spell::SpellModifiers>,
) -> i32 {
    let Some(row) = spells.durations.get(def.duration_index) else {
        return 0;
    };
    // Remote players expose their level, but never their talent modifiers.
    let level = def.skill_level(
        caster
            .and_then(|s| s.unit_level())
            .unwrap_or(0)
            .saturating_mul(5),
    );
    let span = row
        .base_ms
        .wrapping_add(
            (level as i32)
                .wrapping_sub(def.base_level as i32)
                .wrapping_mul(row.per_level_ms),
        )
        .min(row.max_ms);
    mods.map_or(span, |m| m.apply(def, 1, span))
}

#[cfg(all(test, feature = "nampower"))]
#[path = "cast_channel_tests.rs"]
mod channel_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observed_times_share_the_ui_epoch_and_late_failures_preserve_replacement_casts() {
        let anchor = Instant::now();
        let clock = crate::ui_script::UiClock {
            anchor,
            ui_now: 120.0,
        };
        let mut state = State::default();
        let first = state.record(10, 2000, false, anchor + Duration::from_secs(1), None);
        state.active.insert(3, first);
        let replacement = state.record(11, 3000, false, anchor + Duration::from_secs(2), None);
        state.active.insert(3, replacement.clone());
        assert!(state.stop(3, 10, true, anchor).is_none());
        let shown = project(state.active.get(&3).unwrap(), &clock);
        assert_eq!((shown.start_ms, shown.end_ms), (122000.0, 125000.0));
        assert_eq!(shown.cast_guid, replacement.info.cast_guid);
        let next_clock = crate::ui_script::UiClock {
            anchor: anchor + Duration::from_secs(3),
            ui_now: 123.0,
        };
        let shown = project(&replacement, &next_clock);
        assert_eq!((shown.start_ms, shown.end_ms), (122000.0, 125000.0));
        assert!(shown.start_ms <= next_clock.ui_now * 1000.0);
        assert!(shown.end_ms > next_clock.ui_now * 1000.0);
        state.stop(3, 11, false, anchor);
        assert!(state.active.is_empty() && state.edges.len() == 1);
    }
}
