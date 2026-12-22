//! Opt-in spell queues that resume through the ordinary cast validator.

use benilla_pfui::nampower as api;
use benilla_ui::script::{
    pfui_host::{
        attributes::{ClickAction, QueuePolicy},
        casts::Cast,
    },
    ScriptCall, ScriptValue as V, UiScript,
};
use bevy::platform::time::Instant;
use std::collections::VecDeque;

#[path = "script_queue.rs"]
mod scripts;

#[path = "spell_retry.rs"]
mod retries;
pub(crate) use retries::{accept, reject};

/// The spell modifier on a spell's duration.
const SPELLMOD_DURATION: u8 = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lane {
    Normal,
    NonGcd,
    OnSwing,
}

fn lane(spell: u32, def: &benilla_formats::SpellDisplay) -> Lane {
    if def.on_next_swing() {
        return Lane::OnSwing;
    }
    // Nampower's GCD lane is category 133. Turtle removes Power Overwhelming's GCD.
    if def.start_recovery_category == 133 && !(cfg!(feature = "pfui-turtle") && spell == 51714) {
        Lane::Normal
    } else {
        Lane::NonGcd
    }
}

impl Lane {
    fn pushed(self) -> i64 {
        match self {
            Self::OnSwing => 0,
            Self::Normal => 2,
            Self::NonGcd => 4,
        }
    }
    fn popped(self) -> i64 {
        self.pushed() + 1
    }
}

struct Queued {
    call: ScriptCall,
    spell: u32,
    selection: Option<u64>,
    ready_after: Option<f64>,
    expires: f64,
    lane: Lane,
    category: u32,
    ground: bool,
    retry: Option<(u8, u64)>,
}

#[derive(Default)]
struct State {
    queued: Option<Queued>,
    non_gcd: VecDeque<Queued>,
    non_gcd_after: f64,
    on_swing: Option<Queued>,
    on_swing_after: f64,
    sent: std::collections::HashMap<u32, retries::Sent>,
    /// The last spell pressed during a channel and when, in ms.
    pressed: Option<(u32, f64)>,
    /// When each spell's cast last succeeded, for the non-GCD retry rule.
    succeeded: std::collections::HashMap<u32, f64>,
    /// Each spell's newest send: when, at whom, and whether the server answered it with success.
    casts: std::collections::HashMap<u32, CastRecord>,
    buffer: Buffer,
    policy: QueuePolicy,
    generation: u64,
    ground_generation: u64,
}

/// A send as the spam protection and the packet timing read it (Nampower's `gCastHistory`).
struct CastRecord {
    at: f64,
    target: u64,
    cast_ms: f64,
    waiting: bool,
    succeeded: bool,
}

/// `DYNAMIC_BUFFER_INCREMENT`, in ms.
const BUFFER_STEP: f64 = 5.0;
/// `BUFFER_INCREASE_FREQUENCY` and `BUFFER_DECREASE_FREQUENCY`, in seconds.
const BUFFER_RAISE_EVERY: f64 = 5.0;
const BUFFER_LOWER_EVERY: f64 = 10.0;
/// A server delay from here on is no measure of the next one, in ms.
const DELAY_MAX: f64 = 200.0;
/// The spam protection's reach back, in seconds.
const SPAM_WINDOW: f64 = 0.5;

/// The time a queued cast waits past its lane's end: `NP_MinBufferTimeMs` and what recent
/// failures raised it by, or the server's own last delay (Nampower's `gBufferTimeMs` and
/// `GetServerDelayMs`).
#[derive(Default)]
struct Buffer {
    /// The minimum the raise stands on; a new minimum starts it over.
    min: f64,
    raised: f64,
    raised_at: Option<f64>,
    lowered_at: Option<f64>,
    /// The last answered cast's server delay, 0 for none.
    delay: f64,
    used_delay: bool,
    /// What the last send settled on.
    cast: Option<f64>,
}

impl Buffer {
    fn follow(&mut self, min: f64) {
        if self.min != min {
            self.min = min;
            self.raised = 0.0;
            self.cast = None;
        }
    }

    /// A cast went out: every other one waits by the measured delay where `optimize` allows it
    /// and there is one, and a quiet spell of ten seconds takes a step off the raise.
    fn sent(&mut self, now: f64, optimize: bool) {
        self.used_delay =
            optimize && !self.used_delay && self.delay > 0.0 && self.delay < DELAY_MAX;
        self.cast = Some(if self.used_delay {
            self.delay
        } else {
            self.min + self.raised
        });
        self.delay = 0.0;
        if self
            .lowered_at
            .is_none_or(|at| now - at > BUFFER_LOWER_EVERY)
        {
            self.raised = (self.raised - BUFFER_STEP).max(0.0);
            self.lowered_at = Some(now);
        }
    }

    /// The server refused a cast as sent too early: the buffer grows a step, at most `max` over
    /// the minimum and once in five seconds.
    fn refused(&mut self, now: f64, max: f64) {
        if self
            .raised_at
            .is_none_or(|at| now - at > BUFFER_RAISE_EVERY)
            && self.raised < max
        {
            self.raised += BUFFER_STEP;
            self.raised_at = Some(now);
        }
    }

    fn ms(&self) -> f64 {
        self.cast.unwrap_or(self.min + self.raised)
    }
}

fn initialize(script: &UiScript) {
    if script.lua().app_data_ref::<State>().is_none() {
        script.lua().set_app_data(State::default());
    }
}

fn event(script: &UiScript, code: i64, spell: u32) {
    api::fire(
        script.lua(),
        None,
        "SPELL_QUEUE_EVENT",
        vec![V::Int(code), V::Int(i64::from(spell))],
    );
}

fn clear_ground(script: &UiScript) {
    let old: Vec<_> = script
        .lua()
        .app_data_mut::<State>()
        .map(|mut state| {
            state.ground_generation = state.ground_generation.wrapping_add(1);
            state.sent.retain(|_, sent| !sent.queued.ground);
            let is_ground = |q: &Queued| q.ground;
            let mut old = Vec::new();
            if state.queued.as_ref().is_some_and(is_ground) {
                old.extend(state.queued.take());
            }
            let mut keep = VecDeque::new();
            for q in state.non_gcd.drain(..) {
                if is_ground(&q) {
                    old.push(q);
                } else {
                    keep.push_back(q);
                }
            }
            state.non_gcd = keep;
            old
        })
        .unwrap_or_default();
    for q in old {
        event(script, q.lane.popped(), q.spell);
    }
}

pub(super) fn register(app: &mut bevy::prelude::App) {
    use bevy::prelude::*;
    app.add_systems(
        Update,
        (track_pick, release)
            .chain()
            .in_set(crate::ui_script::UiFeed),
    );
}

/// The world point under the cursor as the frame's pick left it, where a quickcast ground spell
/// lands; kept on the VM, so a call applying inside the host reads it.
struct PickPoint(Option<bevy::prelude::Vec3>);

pub(super) fn track_pick(
    pick: Option<bevy::prelude::Res<crate::target::PickOcclusion>>,
    script: Option<bevy::prelude::NonSend<UiScript>>,
) {
    if let Some(script) = script {
        script
            .lua()
            .set_app_data(PickPoint(pick.and_then(|pick| pick.point)));
    }
}

/// The queue's release, each frame: the casts whose lane is ready go through the ordinary
/// validator as calls, applied through the host as the turn ends.
pub(super) fn release(
    mut vm: crate::script_calls::VmWith<crate::spell::ScriptCast<'static, 'static>>,
) {
    vm.turn(|script, cast| {
        let Some(script) = script else { return };
        let calls = resume(script, &cast);
        if !calls.is_empty() {
            crate::pfui::requeue(script, calls);
        }
    });
}

pub(crate) fn clear(script: &UiScript) {
    let old: Vec<_> = script
        .lua()
        .app_data_mut::<State>()
        .map(|mut state| {
            let mut old: Vec<_> = state.non_gcd.drain(..).collect();
            old.extend(state.queued.take());
            old.extend(state.on_swing.take());
            state.non_gcd_after = 0.0;
            state.on_swing_after = 0.0;
            state.sent.clear();
            state.policy = QueuePolicy::Automatic;
            state.generation = state.generation.wrapping_add(1);
            old
        })
        .unwrap_or_default();
    for old in old {
        event(script, old.lane.popped(), old.spell);
    }
}

pub(crate) fn reset(script: &UiScript) {
    clear(script);
    scripts::clear(script);
}

/// Resolve an action at press time. A later bar edit never changes the queued spell.
fn spell(script: &UiScript, call: &ScriptCall) -> Option<(u32, bool, Option<u64>)> {
    match call {
        ScriptCall::CastSpell {
            spell_id, on_self, ..
        } => Some((*spell_id, *on_self, None)),
        ScriptCall::PfuiClick(ClickAction::Spell { spell_id, target }) => {
            Some((*spell_id, false, *target))
        }
        ScriptCall::PfuiClick(ClickAction::GroundSpell { spell_id, .. }) => {
            Some((*spell_id, false, None))
        }
        ScriptCall::UseAction(press) => script
            .lua()
            .globals()
            .get::<benilla_pfui::LuaFunction>("GetActionInfo")
            .and_then(|f| f.call::<(Option<String>, Option<u32>)>(press.action))
            .ok()
            .and_then(|(kind, id)| {
                (kind.as_deref() == Some("spell")).then_some((id?, press.on_self, None))
            }),
        _ => None,
    }
}

pub(crate) fn intercept(
    script: &UiScript,
    call: ScriptCall,
    cast: &crate::spell::ScriptCast,
) -> Option<ScriptCall> {
    if !api::installed(script.lua()) {
        return Some(call);
    }
    // Nampower's right click with nothing held drops a queued ground spell: the TurnOrAction
    // press arms the world click.
    if matches!(
        call,
        ScriptCall::WorldClick(benilla_ui::script::ClickCall::Arm(
            benilla_ui::script::ClickMode::Action
        ))
    ) && script.cursor_payload().is_none()
    {
        clear_ground(script);
        return Some(call);
    }
    let point = script
        .lua()
        .app_data_ref::<PickPoint>()
        .and_then(|pick| pick.0);
    let (call, policy) = match call {
        ScriptCall::PfuiClick(ClickAction::Cast { call, policy }) => (*call, policy),
        call => (call, QueuePolicy::Automatic),
    };
    let call = super::clicks::normalize_targets(call, cast)?;
    if !api::installed(script.lua()) {
        return Some(call);
    }
    if let ScriptCall::PfuiClick(ClickAction::QueueScript { body, priority }) = call {
        return scripts::intercept(script, cast, body, priority);
    }
    initialize(script);
    if let QueuePolicy::Release { generation, .. } = policy {
        if script
            .lua()
            .app_data_ref::<State>()
            .expect("queue")
            .generation
            != generation.0
        {
            return None;
        }
    }
    script.lua().app_data_mut::<State>().expect("queue").policy = policy;
    if let ScriptCall::PfuiClick(ClickAction::CancelQueue { ground_only }) = call {
        if ground_only {
            clear_ground(script);
        } else {
            clear(script);
        }
        return None;
    }
    if matches!(call, ScriptCall::SpellStopCasting) {
        clear(script);
        return Some(call);
    }
    if matches!(call, ScriptCall::SpellStopTargeting) {
        clear_ground(script);
        return Some(call);
    }
    let Some((id, on_self, target)) = spell(script, &call) else {
        return Some(call);
    };
    let Some(def) = cast.ladder.spells.as_ref().and_then(|s| s.catalog.get(id)) else {
        return Some(call);
    };
    // Attack exits TryCast before the ordinary caster. Trade activities also retain the stock
    // path, as documented by Nampower's FAQ.
    if !retryable(def) {
        return Some(call);
    }
    let lane = lane(id, def);
    let ground = crate::spell::cast_target::cast_target_mask(def) & 0x60 != 0;
    if let QueuePolicy::Release { generation, .. } = policy {
        if ground
            && script
                .lua()
                .app_data_ref::<State>()
                .expect("queue")
                .ground_generation
                != generation.1
        {
            return None;
        }
    }
    let point = point
        .filter(|point| point.is_finite())
        .map(benilla_assets::coords::bevy_to_wow);
    let quickcast = ground
        && target.is_none()
        && !matches!(call, ScriptCall::PfuiClick(ClickAction::GroundSpell { .. }))
        && (api::cvar(script.lua(), "NP_QuickcastTargetingSpells") != 0.0
            || (cast.ladder.ground.spell() == Some(id)
                && api::cvar(script.lua(), "NP_QuickcastOnDoubleCast") != 0.0));
    let call = if let Some(point) = point.filter(|_| quickcast) {
        ScriptCall::PfuiClick(ClickAction::GroundSpell {
            spell_id: id,
            point,
        })
    } else {
        call
    };
    let now = api::now(script.lua());
    if matches!(policy, QueuePolicy::Never | QueuePolicy::Release { .. }) {
        if policy == QueuePolicy::Never && lane != Lane::OnSwing {
            let channel = benilla_ui::script::pfui_host::casts::player_cast(script.lua())
                .filter(|c| c.channel && c.end_ms > now * 1000.0);
            if channel.is_some_and(|c| channel_holds(script, c.end_ms - now * 1000.0)) {
                return None;
            }
        }
        return (!spammed(script, cast, id, lane, on_self, target, now)).then_some(call);
    }
    if policy != QueuePolicy::Force
        && ((ground && api::cvar(script.lua(), "NP_QueueTargetingSpells") == 0.0)
            || (lane == Lane::OnSwing
                && (api::cvar(script.lua(), "NP_QueueOnSwingSpells") == 0.0
                    || script
                        .lua()
                        .app_data_ref::<State>()
                        .is_some_and(|state| now < state.on_swing_after))))
    {
        return Some(call);
    }
    let is_cast = cast.ladder.spells.as_ref().is_some_and(|s| {
        s.cast_times
            .get(def.casting_time_index)
            .is_some_and(|t| t.base_ms > 0)
    });
    if policy != QueuePolicy::Force
        && lane == Lane::Normal
        && !ground
        && api::cvar(
            script.lua(),
            if is_cast {
                "NP_QueueCastTimeSpells"
            } else {
                "NP_QueueInstantSpells"
            },
        ) == 0.0
    {
        return Some(call);
    }
    let active = benilla_ui::script::pfui_host::casts::player_cast(script.lua());
    let remaining = active
        .as_ref()
        .map_or(0.0, |c| c.end_ms - now * 1000.0)
        .max(0.0);
    let channel = active.as_ref().is_some_and(|c| c.channel);
    let ends_early = active
        .as_ref()
        .is_some_and(|c| channel_ends_early(script, id, c, now * 1000.0));
    if policy != QueuePolicy::Force
        && (channel || def.attributes_ex & 0x44 != 0)
        && api::cvar(script.lua(), "NP_QueueChannelingSpells") == 0.0
    {
        return Some(call);
    }
    let cooldown_info = cast.ladder.cooldowns.info(id, 0, Some(def), Instant::now());
    let cooldown = cooldown_info.remaining_ms;
    let window = api::cvar(
        script.lua(),
        if channel {
            "NP_ChannelQueueWindowMs"
        } else if ground {
            "NP_TargetingQueueWindowMs"
        } else {
            "NP_SpellQueueWindowMs"
        },
    );
    let buffered = script.lua().app_data_ref::<State>().is_some_and(|s| {
        (lane != Lane::OnSwing && now < s.non_gcd_after)
            || (lane == Lane::NonGcd && !s.non_gcd.is_empty())
            || (lane == Lane::OnSwing && cast.ladder.queued_melee.current().is_some())
    });
    let blocked =
        cast.ladder.pending.current().is_some() || remaining > 0.0 || cooldown > 0 || buffered;
    if !blocked {
        if spammed(script, cast, id, lane, on_self, target, now) {
            return None;
        }
        let old = script.lua().app_data_mut::<State>().and_then(|mut s| {
            if lane == Lane::Normal {
                s.queued.take()
            } else {
                None
            }
        });
        if let Some(old) = old {
            event(script, old.lane.popped(), old.spell);
        }
        return Some(call);
    }
    // Nampower's `EffectiveCastEndMs`: a press during a channel, too early to be queued, is
    // dropped and the channel runs on, unless the press may interrupt it.
    if policy != QueuePolicy::Force
        && channel
        && lane != Lane::OnSwing
        && !ends_early
        && remaining >= window
    {
        return (!channel_holds(script, remaining)
            && !spammed(script, cast, id, lane, on_self, target, now))
        .then_some(call);
    }
    let cooldown_window = if cooldown_info.duration_ms > def.start_recovery_ms {
        api::cvar(script.lua(), "NP_CooldownQueueWindowMs")
    } else {
        window
    };
    if policy != QueuePolicy::Force
        && ((lane != Lane::OnSwing && remaining > window && !ends_early)
            || f64::from(cooldown) > cooldown_window
            || (cooldown > 0
                && cooldown_info.duration_ms > def.start_recovery_ms
                && api::cvar(script.lua(), "NP_QueueSpellsOnCooldown") == 0.0))
    {
        return Some(call);
    }
    // A queued ground cast quickcasts even when ordinary quickcasting is disabled. Sky has no
    // location to retain, so it stays on the ordinary targeting path rather than inventing one.
    if ground && target.is_none() && point.is_none() {
        return Some(call);
    }
    let selection = if on_self || ground {
        None
    } else {
        cast.targeting.selection.guid
    };
    let call = if ground && target.is_none() {
        ScriptCall::PfuiClick(ClickAction::GroundSpell {
            spell_id: id,
            point: point.expect("ground hit checked"),
        })
    } else if let Some(target) = target {
        ScriptCall::PfuiClick(ClickAction::Spell {
            spell_id: id,
            target: Some(target),
        })
    } else {
        // The queue releases it itself, as Nampower's own code does, outside the verb's gate.
        ScriptCall::CastSpell {
            spell_id: id,
            on_self,
            may_cast: true,
        }
    };
    let replace_category = api::cvar(script.lua(), "NP_ReplaceMatchingNonGcdCategory") != 0.0;
    let queued = Queued {
        call,
        spell: id,
        selection,
        ready_after: None,
        expires: if policy == QueuePolicy::Force || lane == Lane::OnSwing {
            f64::INFINITY
        } else {
            now + remaining.max(f64::from(cooldown)).max(window) / 1000.0 + 3.0
        },
        lane,
        category: def.start_recovery_category,
        ground,
        retry: None,
    };
    // Nampower's pushes: a replaced entry fires no POPPED; a non-GCD spell already queued only
    // takes the new target and fires nothing (`findSpellId`); a matching category is replaced in
    // place; a full queue drops its oldest entry (`CastQueue::push`).
    {
        let mut state = script.lua().app_data_mut::<State>().expect("queue");
        if lane == Lane::Normal {
            state.queued = Some(queued);
        } else if lane == Lane::OnSwing {
            state.on_swing = Some(queued);
        } else if let Some(old) = state.non_gcd.iter_mut().find(|old| old.spell == id) {
            old.call = queued.call;
            old.selection = queued.selection;
            return None;
        } else if let Some(old) = state
            .non_gcd
            .iter_mut()
            .find(|old| replace_category && queued.category != 0 && old.category == queued.category)
        {
            *old = queued;
        } else {
            if state.non_gcd.len() == 6 {
                state.non_gcd.pop_front();
            }
            state.non_gcd.push_back(queued);
        }
    }
    event(script, lane.pushed(), id);
    None
}

/// Whether the running channel, `remaining` ms from its end, holds back a press that is not
/// queued: always while channels are queued, and with `NP_InterruptChannelsOutsideQueueWindow`
/// only inside the channel window.
fn channel_holds(script: &UiScript, remaining: f64) -> bool {
    let lua = script.lua();
    api::cvar(lua, "NP_QueueChannelingSpells") != 0.0
        && (api::cvar(lua, "NP_InterruptChannelsOutsideQueueWindow") == 0.0
            || remaining < api::cvar(lua, "NP_ChannelQueueWindowMs"))
}

/// `NP_SpamProtectionEnabled`: an instant, or a spell disabled while it is active, sent less than
/// half a second ago is not sent again while the server still owes its answer, nor at the guid it
/// just succeeded on.
fn spammed(
    script: &UiScript,
    cast: &crate::spell::ScriptCast,
    spell: u32,
    lane: Lane,
    on_self: bool,
    target: Option<u64>,
    now: f64,
) -> bool {
    /// `SPELL_ATTR_DISABLED_WHILE_ACTIVE`.
    const DISABLED_WHILE_ACTIVE: u32 = 0x0200_0000;
    let lua = script.lua();
    let Some(def) = cast
        .ladder
        .spells
        .as_ref()
        .and_then(|s| s.catalog.get(spell))
    else {
        return false;
    };
    if lane == Lane::OnSwing
        || (cast_ms(cast, spell) > 0.0 && def.attributes & DISABLED_WHILE_ACTIVE == 0)
        || api::cvar(lua, "NP_SpamProtectionEnabled") == 0.0
    {
        return false;
    }
    let guid = target.unwrap_or(if on_self { api::player(lua) } else { 0 });
    lua.app_data_ref::<State>().is_some_and(|state| {
        state.casts.get(&spell).is_some_and(|sent| {
            now - sent.at < SPAM_WINDOW && (sent.waiting || (sent.succeeded && sent.target == guid))
        })
    })
}

/// The player's cast time of `spell`, in ms.
fn cast_ms(cast: &crate::spell::ScriptCast, spell: u32) -> f64 {
    cast.ladder
        .spells
        .as_ref()
        .and_then(|s| {
            let def = s.catalog.get(spell)?;
            s.cast_times.get(def.casting_time_index)
        })
        .map_or(0.0, |t| f64::from(t.base_ms.max(0)))
}

/// Keep a send for [`spammed`] and settle the time the next queued cast waits.
fn record(script: &UiScript, a: &Attempt, cast: &crate::spell::ScriptCast) {
    let lua = script.lua();
    let now = api::now(lua);
    let min = api::cvar(lua, "NP_MinBufferTimeMs");
    let optimize = api::cvar(lua, "NP_OptimizeBufferUsingPacketTimings") != 0.0;
    let cast_ms = cast_ms(cast, a.spell);
    if let Some(mut state) = lua.app_data_mut::<State>() {
        state
            .casts
            .retain(|_, sent| sent.waiting || now - sent.at < 10.0);
        state.casts.insert(
            a.spell,
            CastRecord {
                at: now,
                target: a.target,
                cast_ms,
                waiting: true,
                succeeded: false,
            },
        );
        state.buffer.follow(min);
        state.buffer.sent(now, optimize);
    }
}

/// The server's answer to our newest send of `spell`: a success is timed for the next buffer,
/// what it took past the latency and the cast time (`Spell_C_CastResult`'s hook, whose 15 ms are
/// Nampower's own margin).
fn answered(script: &UiScript, spell: u32, success: bool) {
    let lua = script.lua();
    let now = api::now(lua);
    let latency = f64::from(benilla_ui::script::pfui_host::latency_ms(lua));
    let Some(mut state) = lua.app_data_mut::<State>() else {
        return;
    };
    let State { casts, buffer, .. } = &mut *state;
    buffer.delay = 0.0;
    let Some(sent) = casts.get_mut(&spell).filter(|sent| sent.waiting) else {
        return;
    };
    sent.waiting = false;
    sent.succeeded = success;
    if success && latency > 0.0 {
        let delay = (now - sent.at) * 1000.0 - latency - sent.cast_ms;
        buffer.delay = if delay > 0.0 { delay + 15.0 } else { 1.0 };
    }
}

/// Whether a press during the running channel is queued however long it still runs: the channel
/// was told to end at its next tick, by `ChannelStopCastingNextTick` or by the same spell pressed
/// twice within 350 ms, 500 ms or more into it (`NP_DoubleCastToEndChannelEarly`).
fn channel_ends_early(script: &UiScript, spell: u32, channel: &Cast, now_ms: f64) -> bool {
    let lua = script.lua();
    if !channel.channel {
        return false;
    }
    let twice = lua
        .app_data_mut::<State>()
        .and_then(|mut state| state.pressed.replace((spell, now_ms)))
        .is_some_and(|(last, at)| last == spell && now_ms - at < 350.0);
    if twice
        && now_ms - channel.start_ms > 500.0
        && api::cvar(lua, "NP_DoubleCastToEndChannelEarly") != 0.0
    {
        benilla_pfui::nampower_player::stop_channel(lua);
    }
    benilla_pfui::nampower_player::channel_stopped(lua, channel.start_ms)
}

/// Whether the running channel is over for the queue (`checkForStopChanneling`): the latency share
/// of `NP_ChannelLatencyReductionPercentage` before its end, or, for one told to end early, before
/// its next tick. With no latency known the tick is taken the buffer time ahead.
fn channel_over(
    script: &UiScript,
    channel: &Cast,
    cast: &crate::spell::ScriptCast,
    now_ms: f64,
) -> bool {
    let lua = script.lua();
    if !channel.channel || api::cvar(lua, "NP_QueueChannelingSpells") == 0.0 {
        return false;
    }
    let share = api::cvar(lua, "NP_ChannelLatencyReductionPercentage");
    let latency = f64::from(benilla_ui::script::pfui_host::latency_ms(lua));
    let ahead = (latency * share / 100.0).floor();
    if channel.end_ms - now_ms <= ahead {
        return true;
    }
    let since = now_ms - channel.start_ms;
    if since >= 60_000.0 || !benilla_pfui::nampower_player::channel_stopped(lua, channel.start_ms) {
        return false;
    }
    let buffer = lua
        .app_data_ref::<State>()
        .map_or(0.0, |state| state.buffer.min + state.buffer.raised);
    let tick = channel_tick(channel, cast);
    // The tick that ran within the buffer time is still the next one.
    let next = ((since - buffer) / tick).ceil().max(0.0) * tick;
    let ahead = if ahead > 0.0 { ahead } else { buffer };
    next - since <= ahead
}

/// The time between the channel's ticks: its first periodic effect's, shortened as haste
/// shortened the channel; the whole channel for one without ticks.
fn channel_tick(channel: &Cast, cast: &crate::spell::ScriptCast) -> f64 {
    let length = (channel.end_ms - channel.start_ms).max(1.0);
    let tick = || {
        let spells = cast.ladder.spells.as_ref()?;
        let def = spells.catalog.get(channel.spell_id)?;
        let base = spells
            .durations
            .get(def.duration_index)
            .map_or(0, |d| d.base_ms);
        // A talent that lengthens the channel adds ticks and leaves their time.
        let full = f64::from(cast.ladder.spell_mods.apply(def, SPELLMOD_DURATION, base));
        let amplitude = def
            .effect_amplitude
            .into_iter()
            .map(f64::from)
            .find(|tick| *tick > 0.0 && *tick <= length)?;
        let shortened = if full > 0.0 { length / full } else { 1.0 };
        Some(amplitude * shortened).filter(|tick| *tick >= 1.0 && *tick <= length)
    };
    tick().unwrap_or(length)
}

/// The calls the queue releases this frame: a queued script, or the first lane whose spell is
/// ready. The cancels reach the queue as their calls apply ([`intercept`]).
fn resume(script: &mut UiScript, cast: &crate::spell::ScriptCast) -> Vec<ScriptCall> {
    if !api::installed(script.lua()) {
        return Vec::new();
    }
    initialize(script);
    if let Some(call) = scripts::resume(script, cast) {
        return vec![call];
    }
    let now = api::now(script.lua());
    let min = api::cvar(script.lua(), "NP_MinBufferTimeMs");
    let buffer = {
        let mut state = script.lua().app_data_mut::<State>().expect("queue");
        state.buffer.follow(min);
        state.buffer.ms() / 1000.0
    };
    let casting = benilla_ui::script::pfui_host::casts::player_cast(script.lua())
        .is_some_and(|c| !channel_over(script, &c, cast, now * 1000.0));
    let queued = (|| {
        let mut state = script.lua().app_data_mut::<State>().expect("queue");
        let buffered = now < state.non_gcd_after;
        // Nampower's order (`processQueues`): the non-GCD queue first, and a lane whose spell is
        // not released this frame passes the turn on. A non-GCD spell waiting out its cooldown
        // cannot hold up a normal spell, a normal spell on cooldown cannot hold up a strike, and
        // a strike awaiting its swing holds up nothing.
        for chosen in [Lane::NonGcd, Lane::Normal, Lane::OnSwing] {
            let Some(q) = (if chosen == Lane::NonGcd {
                state.non_gcd.front_mut()
            } else if chosen == Lane::Normal {
                state.queued.as_mut()
            } else {
                state.on_swing.as_mut()
            }) else {
                continue;
            };
            let def = cast
                .ladder
                .spells
                .as_ref()
                .and_then(|s| s.catalog.get(q.spell));
            let ready = (chosen != Lane::OnSwing || cast.ladder.queued_melee.current().is_none())
                && !cast.ladder.pending.current().is_some()
                && cast
                    .ladder
                    .cooldowns
                    .info(q.spell, 0, def, Instant::now())
                    .remaining_ms
                    == 0
                && !casting;
            if !ready {
                q.ready_after = None;
            }
            if ready && q.ready_after.is_none() {
                q.ready_after = Some(now + buffer);
            }
            if now >= q.expires
                || ((chosen == Lane::OnSwing || !buffered)
                    && q.ready_after.is_some_and(|at| now >= at))
            {
                return if chosen == Lane::NonGcd {
                    state.non_gcd.pop_front()
                } else if chosen == Lane::Normal {
                    state.queued.take()
                } else {
                    state.on_swing.take()
                };
            }
        }
        None
    })();
    let Some(queued) = queued else {
        return Vec::new();
    };
    let generation = script
        .lua()
        .app_data_ref::<State>()
        .map(|state| (state.generation, state.ground_generation))
        .expect("queue");
    event(script, queued.lane.popped(), queued.spell);
    if now >= queued.expires
        || (queued.retry.is_some()
            && api::cvar(script.lua(), "NP_RetryServerRejectedSpells") == 0.0)
    {
        return Vec::new();
    }
    // Release once through the validator; only an observed transient server rejection may retry.
    let call = ScriptCall::PfuiClick(ClickAction::Cast {
        call: Box::new(queued.call.clone()),
        policy: QueuePolicy::Release {
            retry: queued.retry,
            generation,
        },
    });
    if matches!(
        queued.call,
        ScriptCall::PfuiClick(ClickAction::Spell {
            target: Some(_),
            ..
        }) | ScriptCall::PfuiClick(ClickAction::GroundSpell { .. })
            | ScriptCall::CastSpell { on_self: true, .. }
    ) {
        return vec![call];
    }
    if queued
        .selection
        .is_some_and(|guid| cast.targeting.pfui_context(guid).is_none())
    {
        return Vec::new();
    }
    // Pressed with nothing selected, a cast whose target word is empty reads no selection, and
    // with nothing selected now there is none to put back: either is released as it is. Clearing
    // the target around it would end the attack on a target taken since the press.
    let reads_no_target = cast
        .ladder
        .spells
        .as_ref()
        .and_then(|s| s.catalog.get(queued.spell))
        .is_some_and(|def| crate::spell::cast_target::cast_target_mask(def) == 0);
    if queued.selection.is_none() && (reads_no_target || cast.targeting.selection.guid.is_none()) {
        return vec![call];
    }
    vec![ScriptCall::PfuiClick(ClickAction::RestoreSelectionCast {
        call: Box::new(call),
        selection: queued.selection,
    })]
}

pub(crate) struct Attempt {
    spell: u32,
    target: u64,
    kind: i64,
    failures: usize,
    pending: Option<u32>,
    strike: Option<u32>,
    call: ScriptCall,
    on_self: bool,
    policy: QueuePolicy,
}

pub(crate) fn before(
    script: &UiScript,
    call: &ScriptCall,
    cast: &crate::spell::ScriptCast,
) -> Option<Attempt> {
    if !api::installed(script.lua()) {
        return None;
    }
    let (spell, on_self, target) = spell(script, call)?;
    let def = cast
        .ladder
        .spells
        .as_ref()
        .and_then(|s| s.catalog.get(spell));
    let kind = def.map_or(0, |d| {
        if d.on_next_swing() {
            2
        } else if crate::spell::cast_target::cast_target_mask(d) & 0x60 != 0 {
            if lane(spell, d) == Lane::NonGcd {
                5
            } else {
                4
            }
        } else if d.attributes_ex & 0x44 != 0 {
            3
        } else if lane(spell, d) == Lane::NonGcd {
            1
        } else {
            0
        }
    });
    Some(Attempt {
        spell,
        target: target.unwrap_or_else(|| {
            if on_self {
                api::player(script.lua())
            } else {
                cast.targeting.selection.guid.unwrap_or(0)
            }
        }),
        kind,
        failures: cast.ladder.reports.pfui_refusals(spell).0,
        pending: cast.ladder.pending.current(),
        strike: cast.ladder.queued_melee.current(),
        call: call.clone(),
        on_self,
        policy: script
            .lua()
            .app_data_ref::<State>()
            .map_or(QueuePolicy::Automatic, |state| state.policy),
    })
}

pub(crate) fn after(script: &UiScript, attempt: Option<Attempt>, cast: &crate::spell::ScriptCast) {
    let Some(a) = attempt else { return };
    let (refusals, reason) = cast.ladder.reports.pfui_refusals(a.spell);
    if let Some(reason) = reason.filter(|_| refusals > a.failures) {
        api::fire(
            script.lua(),
            None,
            "SPELL_FAILED_SELF",
            vec![
                V::Int(i64::from(a.spell)),
                V::Int(i64::from(reason)),
                V::Int(0),
            ],
        );
        api::fire(
            script.lua(),
            None,
            "SPELL_CAST_EVENT",
            vec![
                V::Int(0),
                V::Int(i64::from(a.spell)),
                V::Int(a.kind),
                V::Str(format!("0x{:016X}", a.target)),
                V::Int(0),
            ],
        );
        return;
    }
    if (cast.ladder.pending.current() == Some(a.spell) && a.pending != Some(a.spell))
        || (a.kind == 2
            && cast.ladder.queued_melee.current() == Some(a.spell)
            && a.strike != Some(a.spell))
    {
        record(script, &a, cast);
        retries::remember(script, &a, cast);
        if a.kind == 1 || a.kind == 5 {
            let after =
                api::now(script.lua()) + api::cvar(script.lua(), "NP_NonGcdBufferTimeMs") / 1000.0;
            if let Some(mut state) = script.lua().app_data_mut::<State>() {
                state.non_gcd_after = after;
            }
        }
        if a.kind == 2 {
            let after = api::now(script.lua())
                + api::cvar(script.lua(), "NP_OnSwingBufferCooldownMs") / 1000.0;
            if let Some(mut state) = script.lua().app_data_mut::<State>() {
                state.on_swing_after = after;
            }
        }
        api::fire(
            script.lua(),
            None,
            "SPELL_CAST_EVENT",
            vec![
                V::Int(1),
                V::Int(i64::from(a.spell)),
                V::Int(a.kind),
                V::Str(format!("0x{:016X}", a.target)),
                V::Int(0),
            ],
        );
    }
}

fn retryable(def: &benilla_formats::SpellDisplay) -> bool {
    !def.ranged_attack()
        && !def.effects.contains(&78)
        && def.attributes & 0x20 == 0
        && !def
            .effects
            .iter()
            .any(|effect| matches!(effect, 24 | 33 | 47 | 53 | 54 | 59))
}

#[cfg(test)]
#[path = "spell_queue_tests.rs"]
pub(crate) mod tests;
