//! Opt-in spell queues that resume through the ordinary cast validator.
//!
//! Follows Nampower's `spellcast.cpp` (`Spell_C_CastSpellHook`), `castqueue.h` and `main.cpp`
//! (`InSpellQueueWindow`, `EffectiveCastEndMs`, `processQueues`). Its hook stands on the engine's
//! one cast function, so an item's use spell takes the queue as a spell does ([`item_press`]), and
//! a press that switches something off in its dispatcher never reaches it.
//! Deviation: a ground spell or item waiting in the queue shows its reticle only once it goes out
//! with the pointer on nothing; Nampower raises it for the wait. The cast lands where the pointer
//! is at that moment, as there, but one an addon aimed itself (at a unit's feet, or where the
//! cursor was) keeps its aim, because Nampower's click at the pointer replaces the ground the
//! macro named.

use benilla_pfui::nampower as api;
use benilla_ui::script::{
    pfui_host::{
        attributes::{ClickAction, Finish, QueuePolicy},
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
pub(crate) use retries::{accept, reject, sent_item};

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
    item: Option<ItemKey>,
    ready_after: Option<f64>,
    expires: f64,
    gcd_only: bool,
    lane: Lane,
    category: u32,
    ground: bool,
    retry: Option<(u8, u64)>,
}

/// The item a cast uses, as the cooldown store keys it.
#[derive(Clone, Copy)]
pub(crate) struct ItemKey {
    entry: u32,
    category: u32,
}

impl ItemKey {
    /// The item's own cooldown of `spell`; the GCD's leg reads as none.
    pub(crate) fn cooldown_ms(
        self,
        cooldowns: &crate::spell::Cooldowns,
        spell: u32,
        def: &benilla_formats::SpellDisplay,
    ) -> u32 {
        let now = Instant::now();
        let info = cooldowns.info_item(spell, self.entry, self.category, Some(def), now);
        if info.global {
            0
        } else {
            info.remaining_ms
        }
    }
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
    /// The item call being applied, whose target or point its cast keeps in the queue.
    item_call: Option<ScriptCall>,
    /// The item cast the running call made, for [`after`].
    item_attempt: Option<Attempt>,
    /// The POPPED event of the entry released this frame, signalled behind its cast's events
    /// ([`after`]): Nampower's `CastQueuedNormalSpell` triggers it once the cast hook returned.
    owed_pop: Option<(i64, u32)>,
}

/// A cast as the queue weighs it.
struct Press<'a> {
    /// The player, whose haste its cast time reads.
    me: Option<&'a crate::net::ObjectStore>,
    spell: u32,
    lane: Lane,
    ground: bool,
    on_self: bool,
    target: Option<u64>,
    item: bool,
}

enum Verdict {
    Send,
    /// Nothing is sent and no line is shown.
    Drop,
    Queue(Wait),
}

/// How a queued cast waits in its lane.
#[derive(Clone, Copy)]
struct Wait {
    /// The time it is given up at.
    expires: f64,
    /// It goes out once the cast and the GCD are over, its own cooldown or its item's left to the
    /// cast to refuse with its line.
    gcd_only: bool,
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
    let (owed, old): (Option<(i64, u32)>, Vec<_>) = script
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
            (state.owed_pop.take(), old)
        })
        .unwrap_or_default();
    if let Some((code, spell)) = owed {
        event(script, code, spell);
    }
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
        }
        | ScriptCall::PfuiClick(ClickAction::TryCast { spell_id, on_self }) => {
            Some((*spell_id, *on_self, None))
        }
        ScriptCall::PfuiClick(
            ClickAction::Spell { spell_id, target }
            | ClickAction::CastAt {
                spell_id, target, ..
            },
        ) => Some((*spell_id, false, Some(*target))),
        ScriptCall::PfuiClick(ClickAction::GroundSpell { spell_id, .. }) => {
            Some((*spell_id, false, None))
        }
        ScriptCall::UseAction(press) => {
            let (kind, id): (Option<String>, Option<u32>) =
                benilla_ui::script::pfui_host::own_globals::call(
                    script.lua(),
                    "GetActionInfo",
                    press.action,
                )
                .ok()?;
            (kind.as_deref() == Some("spell")).then_some((id?, press.on_self, None))
        }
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
    {
        let mut state = script.lua().app_data_mut::<State>().expect("queue");
        state.policy = policy;
        state.item_call = matches!(
            call,
            ScriptCall::PfuiClick(
                ClickAction::Item { .. }
                    | ClickAction::ItemAtPoint { .. }
                    | ClickAction::ItemAtUnit { .. }
            )
        )
        .then(|| call.clone());
    }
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
    let ladder = &cast.ladder;
    let Some(def) = ladder.spells.as_ref().and_then(|s| s.catalog.get(id)) else {
        return Some(call);
    };
    // Attack exits TryCast before the ordinary caster. Trade activities also retain the stock
    // path, as documented by Nampower's FAQ.
    if !retryable(def) {
        return Some(call);
    }
    let me = cast.targeting.self_store.iter().next();
    if !matches!(policy, QueuePolicy::Release { .. }) {
        // Nampower's hooks on the dispatchers (`CGSpellBook_CastSpell`, `UseAction`).
        match reticle_press(script, ladder, id, def) {
            Reticle::Other => {}
            Reticle::Blocks => return None,
            Reticle::Click(point) => {
                return point.map(|point| {
                    ScriptCall::PfuiClick(ClickAction::GroundSpell {
                        spell_id: id,
                        point: Some(point),
                        quick: true,
                    })
                })
            }
        }
        // The dispatchers' own forks stand ahead of the cast function the queue hooks.
        let bar = matches!(call, ScriptCall::UseAction(_));
        if super::clicks::switches_off(ladder, me, id, bar) {
            return Some(call);
        }
    }
    let press = Press {
        me,
        spell: id,
        lane: lane(id, def),
        ground: ground(def),
        on_self,
        target,
        item: false,
    };
    if press.ground && ground_canceled(script, policy) {
        return None;
    }
    match weigh(script, ladder, def, &press) {
        Verdict::Drop => None,
        Verdict::Send => {
            // A cast an addon aimed itself keeps its aim.
            let aimed = matches!(
                call,
                ScriptCall::PfuiClick(
                    ClickAction::GroundSpell { .. }
                        | ClickAction::Spell { .. }
                        | ClickAction::CastAt {
                            finish: Finish::Place,
                            ..
                        }
                )
            );
            Some(match quickcast(script, def).filter(|_| !aimed) {
                Some(point) => ScriptCall::PfuiClick(ClickAction::GroundSpell {
                    spell_id: id,
                    point: Some(point),
                    quick: true,
                }),
                None => call,
            })
        }
        Verdict::Queue(wait) => {
            let call = match call {
                // A cast at a unit or at ground the cursor was on keeps its target.
                ScriptCall::PfuiClick(
                    ClickAction::Spell { .. }
                    | ClickAction::CastAt { .. }
                    | ClickAction::GroundSpell { point: Some(_), .. },
                ) => call,
                // A press that names nobody goes at the selection it finds as it is released, as
                // Nampower keeps its guid 0, and past the dispatchers' forks, as it calls the cast
                // function itself.
                _ => ScriptCall::PfuiClick(ClickAction::TryCast {
                    spell_id: id,
                    on_self,
                }),
            };
            push(script, def, &press, call, None, wait);
            None
        }
    }
}

/// What a press finds while a ground reticle is up (`NP_QuickcastOnDoubleCast`).
enum Reticle {
    /// Nothing that concerns it.
    Other,
    /// Nothing happens: a cast or a channel runs, which the press would interrupt.
    Blocks,
    /// The second press of the reticle's own spell: a click at the pointer, or over nothing no
    /// step at all.
    Click(Option<[f32; 3]>),
}

/// A book or bar press of `spell` with a ground reticle up, or one a queued cast shows there. A
/// guardian's reticle always waits for its own click, and its second press takes it down.
fn reticle_press(
    script: &UiScript,
    ladder: &crate::spell::CastLadder,
    spell: u32,
    def: &benilla_formats::SpellDisplay,
) -> Reticle {
    let lua = script.lua();
    let queued = || {
        lua.app_data_ref::<State>().is_some_and(|state| {
            let ground = |q: &Queued| q.ground;
            state.queued.as_ref().is_some_and(ground) || state.non_gcd.iter().any(ground)
        })
    };
    let own = ladder.ground.spell() == Some(spell);
    if api::cvar(lua, "NP_QuickcastOnDoubleCast") == 0.0
        || !(ladder.ground.wants(crate::spell::TargetingWants::Location) || queued())
    {
        return Reticle::Other;
    }
    let now = api::now(lua);
    if channel_left(script, now) > 0.0 || cast_left(script, ladder, now) > 0.0 {
        Reticle::Blocks
    } else if own && !guardian(def) {
        Reticle::Click(pointer(script))
    } else {
        Reticle::Other
    }
}

/// An item's use at its cast, past the use's own gates: whether the queue took it, held for its
/// lane or dropped. One that goes out is noted for [`after`].
pub(crate) fn item_press(
    script: &UiScript,
    spell: u32,
    it: &crate::ui_items::ItemUse,
    ctx: &crate::spell::cast_target::CastContext,
    ladder: &crate::spell::CastLadder,
) -> bool {
    let lua = script.lua();
    // A key goes at its object at once.
    let (Some(guid), None) = (it.guid, it.on_object) else {
        return false;
    };
    if !api::installed(lua) {
        return false;
    }
    let Some(def) = ladder.spells.as_ref().and_then(|s| s.catalog.get(spell)) else {
        return false;
    };
    initialize(script);
    let (policy, named) = {
        let mut state = lua.app_data_mut::<State>().expect("queue");
        (state.policy, state.item_call.take())
    };
    let target = ctx.selection_guid;
    let plain = ScriptCall::PfuiClick(ClickAction::Item { guid, target: None });
    let call = named.unwrap_or_else(|| plain.clone());
    let placed = matches!(
        call,
        ScriptCall::PfuiClick(
            ClickAction::ItemAtPoint { .. }
                | ClickAction::ItemAtUnit {
                    place_ground: true,
                    ..
                }
        )
    );
    let item = ItemKey {
        entry: it.entry,
        category: ladder
            .items
            .template(it.entry, guid, crate::query_cache::Ask::Read)
            .and_then(|t| t.use_spell)
            .map_or(0, |u| u.category),
    };
    let press = Press {
        me: ctx.rel.self_store,
        spell,
        lane: lane(spell, def),
        ground: ground(def),
        on_self: false,
        target,
        item: true,
    };
    if press.ground && ground_canceled(script, policy) {
        return true;
    }
    let verdict = if retryable(def) {
        weigh(script, ladder, def, &press)
    } else {
        Verdict::Send
    };
    match verdict {
        Verdict::Drop => true,
        Verdict::Queue(wait) => {
            let call = match call {
                // With no ground under the cursor it lands where the pointer is by then.
                ScriptCall::PfuiClick(ClickAction::ItemAtPoint { point: None, .. }) => plain,
                call => call,
            };
            push(script, def, &press, call, Some(item), wait);
            true
        }
        Verdict::Send => {
            if let Some(point) = quickcast(script, def).filter(|_| !placed) {
                super::clicks::owe_item_click(script, ladder, guid, point);
            }
            let attempt = Attempt {
                target: target.unwrap_or(0),
                item: Some(item),
                ..Attempt::new(script, ladder, spell, call)
            };
            lua.app_data_mut::<State>().expect("queue").item_attempt = Some(attempt);
            false
        }
    }
}

/// Whether the queue releases the item use being applied: its gates ran at the press, and
/// Nampower casts it from the engine's cast function on.
pub(crate) fn releasing(script: &UiScript) -> bool {
    script
        .lua()
        .app_data_ref::<State>()
        .is_some_and(|state| matches!(state.policy, QueuePolicy::Release { .. }))
}

fn ground(def: &benilla_formats::SpellDisplay) -> bool {
    crate::spell::cast_target::cast_target_mask(def) & 0x60 != 0
}

/// Whether `policy` releases a ground cast that was canceled since it was popped.
fn ground_canceled(script: &UiScript, policy: QueuePolicy) -> bool {
    matches!(policy, QueuePolicy::Release { generation, .. }
        if script
            .lua()
            .app_data_ref::<State>()
            .is_some_and(|state| state.ground_generation != generation.1))
}

/// The point a ground cast going out lands at with no click (`Spell_C_TargetSpell`'s hook): the
/// pointer's, for `NP_QuickcastTargetingSpells`, and for any the queue releases. A summoned
/// guardian always waits for its click.
fn quickcast(script: &UiScript, def: &benilla_formats::SpellDisplay) -> Option<[f32; 3]> {
    let on = |name| api::cvar(script.lua(), name) != 0.0;
    let wanted = ground(def)
        && !guardian(def)
        && (on("NP_QuickcastTargetingSpells")
            || (releasing(script) && on("NP_QueueTargetingSpells")));
    pointer(script).filter(|_| wanted)
}

/// `SPELL_EFFECT_SUMMON_GUARDIAN` as the first effect.
fn guardian(def: &benilla_formats::SpellDisplay) -> bool {
    def.effects[0] == 42
}

/// The ground under the pointer, in wire coordinates.
fn pointer(script: &UiScript) -> Option<[f32; 3]> {
    let point = script
        .lua()
        .app_data_ref::<PickPoint>()
        .and_then(|pick| pick.0);
    point
        .filter(|point| point.is_finite())
        .map(benilla_assets::coords::bevy_to_wow)
}

/// What becomes of a press (`Spell_C_CastSpellHook`): sent, held for its lane inside the window,
/// or, with a cast or the GCD still running, dropped with no error line.
fn weigh(
    script: &UiScript,
    ladder: &crate::spell::CastLadder,
    def: &benilla_formats::SpellDisplay,
    press: &Press,
) -> Verdict {
    let lua = script.lua();
    let now = api::now(lua);
    let lane = press.lane;
    let spam = || spammed(script, ladder, def, press, now);
    let send = || {
        if held_back(script, ladder, lane, now) || spam() {
            Verdict::Drop
        } else {
            Verdict::Send
        }
    };
    let policy = lua.app_data_ref::<State>().expect("queue").policy;
    match policy {
        QueuePolicy::Release { .. } if spam() => return Verdict::Drop,
        QueuePolicy::Release { .. } => return Verdict::Send,
        QueuePolicy::Never => return send(),
        QueuePolicy::Automatic | QueuePolicy::Force => {}
    }
    // `QueueSpellByName` lifts the window of the cast bar and the GCD, and no option.
    let force = policy == QueuePolicy::Force;
    if !queues(script, ladder, def, press, now) {
        return send();
    }
    let active = benilla_ui::script::pfui_host::casts::player_cast(lua);
    let ends_early = active
        .as_ref()
        .is_some_and(|c| channel_ends_early(script, press.spell, c, now * 1000.0));
    let channel = active.is_some_and(|c| c.channel && c.end_ms > now * 1000.0);
    if channel && api::cvar(lua, "NP_QueueChannelingSpells") == 0.0 {
        return send();
    }
    let left = cast_left(script, ladder, now).max(channel_left(script, now));
    let gcd = if lane == Lane::Normal {
        ladder.cooldowns.pfui_gcd_remaining_ms(133)
    } else {
        0.0
    };
    // An item's own cooldown is the cast's to refuse; Nampower asks the GCD alone.
    let (cooldown, own) = if press.item {
        (gcd, false)
    } else {
        let info = ladder
            .cooldowns
            .info(press.spell, 0, Some(def), Instant::now());
        (
            f64::from(info.remaining_ms),
            info.remaining_ms > 0 && info.duration_ms > def.start_recovery_ms,
        )
    };
    let window = api::cvar(
        lua,
        if channel {
            "NP_ChannelQueueWindowMs"
        } else if press.ground {
            "NP_TargetingQueueWindowMs"
        } else {
            "NP_SpellQueueWindowMs"
        },
    );
    let buffered = lua.app_data_ref::<State>().is_some_and(|s| {
        (lane != Lane::OnSwing && now < s.non_gcd_after)
            || (lane == Lane::NonGcd && !s.non_gcd.is_empty())
            || (lane == Lane::OnSwing && ladder.queued_melee.current().is_some())
    });
    let blocked = ladder.pending.current().is_some() || left > 0.0 || cooldown > 0.0 || buffered;
    if !blocked {
        if spam() {
            return Verdict::Drop;
        }
        let old = lua.app_data_mut::<State>().and_then(|mut s| {
            if lane == Lane::Normal {
                s.queued.take()
            } else {
                None
            }
        });
        if let Some(old) = old {
            event(script, old.lane.popped(), old.spell);
        }
        return Verdict::Send;
    }
    // A cast running is measured alone, else what the GCD leaves. The channel window is not lifted.
    let wait = if own { gcd } else { cooldown };
    let outside = if left > 0.0 && lane != Lane::OnSwing {
        left >= window && !ends_early && (channel || !force)
    } else {
        wait > 0.0 && wait >= window && !force
    };
    // A spell on its own cooldown waits for it by the cooldown queue's settings alone, else for
    // the cast and the GCD, to be refused after them.
    let refused = own
        && (cooldown > api::cvar(lua, "NP_CooldownQueueWindowMs")
            || api::cvar(lua, "NP_QueueSpellsOnCooldown") == 0.0);
    if outside || (refused && (lane == Lane::OnSwing || left.max(gcd) == 0.0)) {
        return send();
    }
    let longest = if refused { gcd } else { cooldown };
    Verdict::Queue(Wait {
        expires: if force || lane == Lane::OnSwing {
            f64::INFINITY
        } else {
            now + left.max(longest).max(window) / 1000.0 + 3.0
        },
        gcd_only: press.item || refused,
    })
}

/// Whether the settings let a press of `def` wait at all.
fn queues(
    script: &UiScript,
    ladder: &crate::spell::CastLadder,
    def: &benilla_formats::SpellDisplay,
    press: &Press,
    now: f64,
) -> bool {
    let lua = script.lua();
    let on = |name| api::cvar(lua, name) != 0.0;
    if press.lane == Lane::OnSwing {
        return on("NP_QueueOnSwingSpells")
            && lua
                .app_data_ref::<State>()
                .is_none_or(|state| now >= state.on_swing_after);
    }
    let channels = def.attributes_ex & CHANNELED != 0;
    if (channels && !on("NP_QueueChannelingSpells"))
        || (press.ground && !on("NP_QueueTargetingSpells"))
    {
        return false;
    }
    if cast_ms(press.me, ladder, def) > 0.0 {
        on("NP_QueueCastTimeSpells")
    } else {
        (channels && !press.ground) || on("NP_QueueInstantSpells")
    }
}

/// Whether what still runs holds back a press that is not queued: the cast, a channel no press may
/// interrupt, the time after a spell off the GCD, or the GCD.
fn held_back(script: &UiScript, ladder: &crate::spell::CastLadder, lane: Lane, now: f64) -> bool {
    let channel = channel_left(script, now);
    lane != Lane::OnSwing
        && ((channel > 0.0 && channel_holds(script, channel))
            || cast_left(script, ladder, now) > 0.0
            || script
                .lua()
                .app_data_ref::<State>()
                .is_some_and(|state| now < state.non_gcd_after)
            || (lane == Lane::Normal && ladder.cooldowns.pfui_gcd_remaining_ms(133) > 0.0))
}

/// What the player's channel has left, in ms.
fn channel_left(script: &UiScript, now: f64) -> f64 {
    benilla_ui::script::pfui_host::casts::player_cast(script.lua())
        .filter(|c| c.channel)
        .map_or(0.0, |c| (c.end_ms - now * 1000.0).max(0.0))
}

/// What the player's cast has left, in ms: the cast bar's time, or, for one the server has not
/// started, its cast time from the send, where Nampower takes it.
fn cast_left(script: &UiScript, ladder: &crate::spell::CastLadder, now: f64) -> f64 {
    let lua = script.lua();
    let bar = benilla_ui::script::pfui_host::casts::player_cast(lua)
        .filter(|c| !c.channel)
        .map_or(0.0, |c| c.end_ms - now * 1000.0);
    let sent = ladder.pending.current().and_then(|spell| {
        let state = lua.app_data_ref::<State>()?;
        let sent = state.casts.get(&spell).filter(|sent| sent.waiting)?;
        Some(sent.cast_ms - (now - sent.at) * 1000.0)
    });
    bar.max(sent.unwrap_or(0.0)).max(0.0)
}

/// Queue `call` in its lane and report it. Nampower's pushes: a replaced entry fires no POPPED; a
/// non-GCD spell already queued only takes the new target and fires nothing (`findSpellId`); a
/// matching category is replaced in place; a full queue drops its oldest entry
/// (`CastQueue::push`).
fn push(
    script: &UiScript,
    def: &benilla_formats::SpellDisplay,
    press: &Press,
    call: ScriptCall,
    item: Option<ItemKey>,
    wait: Wait,
) {
    let replace_category = api::cvar(script.lua(), "NP_ReplaceMatchingNonGcdCategory") != 0.0;
    let queued = Queued {
        call,
        spell: press.spell,
        item,
        ready_after: None,
        expires: wait.expires,
        gcd_only: wait.gcd_only,
        lane: press.lane,
        category: def.start_recovery_category,
        ground: press.ground,
        retry: None,
    };
    {
        let mut state = script.lua().app_data_mut::<State>().expect("queue");
        if press.lane == Lane::Normal {
            state.queued = Some(queued);
        } else if press.lane == Lane::OnSwing {
            state.on_swing = Some(queued);
        } else if let Some(old) = state
            .non_gcd
            .iter_mut()
            .find(|old| old.spell == press.spell)
        {
            old.call = queued.call;
            return;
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
    event(script, press.lane.pushed(), press.spell);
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
    ladder: &crate::spell::CastLadder,
    def: &benilla_formats::SpellDisplay,
    press: &Press,
    now: f64,
) -> bool {
    /// `SPELL_ATTR_DISABLED_WHILE_ACTIVE`.
    const DISABLED_WHILE_ACTIVE: u32 = 0x0200_0000;
    let lua = script.lua();
    if press.lane == Lane::OnSwing
        || (def.attributes & DISABLED_WHILE_ACTIVE == 0 && cast_ms(press.me, ladder, def) > 0.0)
        || api::cvar(lua, "NP_SpamProtectionEnabled") == 0.0
    {
        return false;
    }
    let guid = press
        .target
        .unwrap_or(if press.on_self { api::player(lua) } else { 0 });
    lua.app_data_ref::<State>().is_some_and(|state| {
        state.casts.get(&press.spell).is_some_and(|sent| {
            now - sent.at < SPAM_WINDOW && (sent.waiting || (sent.succeeded && sent.target == guid))
        })
    })
}

/// The player's cast time of `def`, in ms, talents and haste applied (`GetCastTime 0x6e3340`).
fn cast_ms(
    me: Option<&crate::net::ObjectStore>,
    ladder: &crate::spell::CastLadder,
    def: &benilla_formats::SpellDisplay,
) -> f64 {
    let Some(spells) = ladder.spells.as_deref() else {
        return 0.0;
    };
    let level = crate::spell::SpellLevel::Player {
        me,
        skills: crate::spell::PlayerSkills {
            lines: ladder.skill_lines.as_deref().map(|s| &s.catalog),
            spells: Some(&spells.catalog),
            items: Some(&ladder.items),
        },
    };
    f64::from(spells.cast_time_ms(def, me.map(|store| &store.0), level, &ladder.spell_mods))
}

/// Keep a send for [`spammed`] and settle the time the next queued cast waits.
fn record(script: &UiScript, a: &Attempt, cast: &crate::spell::ScriptCast) {
    let lua = script.lua();
    let now = api::now(lua);
    let min = api::cvar(lua, "NP_MinBufferTimeMs");
    let optimize = api::cvar(lua, "NP_OptimizeBufferUsingPacketTimings") != 0.0;
    let cast_ms = cast
        .ladder
        .spells
        .as_ref()
        .and_then(|s| s.catalog.get(a.spell))
        .map_or(0.0, |def| {
            cast_ms(cast.targeting.self_store.iter().next(), &cast.ladder, def)
        });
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
    // A release whose call never reached [`after`] still reports its entry gone.
    pop_owed(script);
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
            let cooldowns = &cast.ladder.cooldowns;
            let cooled = if q.gcd_only {
                chosen != Lane::Normal || cooldowns.pfui_gcd_remaining_ms(133) == 0.0
            } else {
                cooldowns.info(q.spell, 0, def, Instant::now()).remaining_ms == 0
            };
            let ready = (chosen != Lane::OnSwing || cast.ladder.queued_melee.current().is_none())
                && cast.ladder.pending.current().is_none()
                && cooled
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
    if now >= queued.expires
        || (queued.retry.is_some()
            && api::cvar(script.lua(), "NP_RetryServerRejectedSpells") == 0.0)
    {
        event(script, queued.lane.popped(), queued.spell);
        return Vec::new();
    }
    // Nampower's `CastQueuedNormalSpell` and `CastQueuedNonGcdSpell`: the cast goes through the
    // hook first, with its `SPELL_CAST_EVENT`, and the POPPED event follows it.
    if let Some(mut state) = script.lua().app_data_mut::<State>() {
        state.owed_pop = Some((queued.lane.popped(), queued.spell));
    }
    // Release once through the validator; only an observed transient server rejection may retry.
    vec![ScriptCall::PfuiClick(ClickAction::Cast {
        call: Box::new(queued.call),
        policy: QueuePolicy::Release {
            retry: queued.retry,
            generation,
        },
    })]
}

pub(crate) struct Attempt {
    spell: u32,
    target: u64,
    kind: i64,
    failures: usize,
    pending: Option<u32>,
    item_sends: u32,
    strike: Option<u32>,
    call: ScriptCall,
    on_self: bool,
    item: Option<ItemKey>,
    policy: QueuePolicy,
}

impl Attempt {
    fn new(
        script: &UiScript,
        ladder: &crate::spell::CastLadder,
        spell: u32,
        call: ScriptCall,
    ) -> Self {
        let def = ladder.spells.as_ref().and_then(|s| s.catalog.get(spell));
        // Nampower's `CastType`.
        let kind = def.map_or(0, |d| {
            let off_gcd = lane(spell, d) == Lane::NonGcd;
            if d.on_next_swing() {
                2
            } else if ground(d) {
                4 + i64::from(off_gcd)
            } else if d.attributes_ex & CHANNELED != 0 {
                3
            } else {
                i64::from(off_gcd)
            }
        });
        Self {
            spell,
            target: 0,
            kind,
            failures: ladder.reports.pfui_refusals(spell),
            pending: ladder.pending.current(),
            item_sends: ladder.pending.item_sends(),
            strike: ladder.queued_melee.current(),
            call,
            on_self: false,
            item: None,
            policy: script
                .lua()
                .app_data_ref::<State>()
                .map_or(QueuePolicy::Automatic, |state| state.policy),
        }
    }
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
    Some(Attempt {
        target: target.unwrap_or_else(|| {
            if on_self {
                api::player(script.lua())
            } else {
                cast.targeting.selection.guid.unwrap_or(0)
            }
        }),
        on_self,
        ..Attempt::new(script, &cast.ladder, spell, call.clone())
    })
}

/// The POPPED event a release left owed, signalled now.
fn pop_owed(script: &UiScript) {
    let owed = script
        .lua()
        .app_data_mut::<State>()
        .and_then(|mut state| state.owed_pop.take());
    if let Some((code, spell)) = owed {
        event(script, code, spell);
    }
}

/// What the attempt came to, as the events to signal behind the call's own: a refused one's
/// `SPELL_CAST_EVENT` (one that went out is recorded and signalled here), then the POPPED event
/// of the queue entry the call released.
pub(crate) fn after(
    script: &UiScript,
    attempt: Option<Attempt>,
    cast: &crate::spell::ScriptCast,
) -> Vec<crate::ui_cast::Ready> {
    // Taken before anything is signalled: a handler's own cast is another call.
    let owed = script
        .lua()
        .app_data_mut::<State>()
        .and_then(|mut state| state.owed_pop.take());
    let mut out: Vec<_> = attempted(script, attempt, cast).into_iter().collect();
    if let Some((code, spell)) = owed {
        out.push(crate::ui_cast::Ready::Event(
            "SPELL_QUEUE_EVENT",
            vec![V::Int(code), V::Int(i64::from(spell))],
        ));
    }
    out
}

/// [`after`]'s attempt: one that went out is recorded and signalled here, a refused one's
/// `SPELL_CAST_EVENT` is handed back, to be signalled behind the refusal's own events.
fn attempted(
    script: &UiScript,
    attempt: Option<Attempt>,
    cast: &crate::spell::ScriptCast,
) -> Option<crate::ui_cast::Ready> {
    let item = script
        .lua()
        .app_data_mut::<State>()
        .and_then(|mut state| state.item_attempt.take());
    let a = attempt.or(item)?;
    let item = V::Int(i64::from(a.item.map_or(0, |item| item.entry)));
    let outcome = |sent: i64| {
        vec![
            V::Int(sent),
            V::Int(i64::from(a.spell)),
            V::Int(a.kind),
            V::Str(format!("0x{:016X}", a.target)),
            item.clone(),
        ]
    };
    if cast.ladder.reports.pfui_refusals(a.spell) > a.failures {
        return Some(crate::ui_cast::Ready::Event("SPELL_CAST_EVENT", outcome(0)));
    }
    // A potion never enters the slot.
    if (cast.ladder.pending.current() == Some(a.spell) && a.pending != Some(a.spell))
        || (a.item.is_some() && cast.ladder.pending.item_sends() != a.item_sends)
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
        api::fire(script.lua(), None, "SPELL_CAST_EVENT", outcome(1));
    }
    None
}

/// `AttributesEx`: a channeled spell.
const CHANNELED: u32 = 0x44;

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
