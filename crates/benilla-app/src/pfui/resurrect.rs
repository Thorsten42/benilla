//! Feed `UnitHasIncomingResurrection` ([`benilla_pfui::resurrect`]) from the casts the session
//! shows, as ClassicAPI's `unit/IncomingResurrection.cpp` keeps them: a spell with a resurrection
//! effect cast at a unit or a released player's corpse begins at its start and ends at its go or
//! its failure (the same spell), one cast per caster; each begin and end signals the unit (the
//! corpse's owner), and a cast whose caster left view ends.
//! Deviation: a cast also ends half a second past its cast time. ClassicAPI ends an interrupted
//! one at the caster's `ClearCastingSpell` (Turtle sends observers no failure packet), which this
//! client does not see.

use crate::net::NetHandlerApp;
use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::UiScript;
use bevy::prelude::*;

/// `SPELL_EFFECT_RESURRECT` and `SPELL_EFFECT_RESURRECT_NEW`.
const RESURRECT: [u32; 2] = [18, 113];
/// A cast whose go or failure never came counts this long past its cast time.
const GRACE: f64 = 0.5;

/// One caster's resurrection: the unit it signals (a corpse's owner, else the target), the spell,
/// and when it lapses.
#[derive(Clone, Copy)]
struct Cast {
    caster: u64,
    target: u64,
    unit: u64,
    spell: u32,
    lapses: f64,
}

#[derive(Resource, Default)]
struct Events(Vec<SessionEvent>);

pub(super) fn register(app: &mut App) {
    app.init_resource::<Events>();
    app.net_handler(SessionEventKind::SpellStart, receive);
    app.net_handler(SessionEventKind::SpellGo, receive);
    app.net_handler(SessionEventKind::SpellFailedOther, receive);
    app.net_handler(SessionEventKind::Disconnected, receive);
    app.net_handler(SessionEventKind::LoggedOut, receive);
    app.add_systems(
        Update,
        feed.in_set(crate::ui_script::UiFeed)
            .after(crate::ui_unit::UnitFeed)
            .run_if(crate::ui_script::ingame_ui_up),
    );
}

fn receive(In(event): In<SessionEvent>, mut events: ResMut<Events>) {
    match event {
        SessionEvent::SpellStart { .. }
        | SessionEvent::SpellGo { .. }
        | SessionEvent::SpellFailedOther { .. }
        | SessionEvent::Disconnected { .. }
        | SessionEvent::LoggedOut => events.0.push(event),
        _ => (),
    }
}

fn feed(
    script: Option<NonSend<UiScript>>,
    mut events: ResMut<Events>,
    time: Res<Time>,
    objects: crate::net::Objects,
    spells: Option<Res<crate::ui_action::Spells>>,
    mut casts: Local<crate::ui_script::VmMemo<Vec<Cast>>>,
) {
    let Some(script) = script else {
        events.0.clear();
        return;
    };
    let casts = casts.get(&script);
    let lua = script.lua();
    let now = time.elapsed_secs_f64();
    let mut signals: Vec<u64> = Vec::new();
    // `End(caster, spellID)`: the caster's cast of the spell (any for 0) ends and signals.
    let end = |casts: &mut Vec<Cast>, signals: &mut Vec<u64>, caster: u64, spell: u32| {
        if let Some(i) = casts
            .iter()
            .position(|c| c.caster == caster && (spell == 0 || c.spell == spell))
        {
            signals.push(casts.remove(i).unit);
        }
    };
    for event in events.0.drain(..) {
        match event {
            SessionEvent::SpellStart {
                caster,
                spell_id,
                cast_time_ms,
                target: Some(target),
                ..
            } if caster != 0 && target != 0 => {
                let resurrects = spells
                    .as_ref()
                    .and_then(|s| s.catalog.get(spell_id))
                    .is_some_and(|d| d.effects.iter().any(|e| RESURRECT.contains(e)));
                if !resurrects {
                    continue;
                }
                let lapses = now + f64::from(cast_time_ms) / 1000.0 + GRACE;
                // `Begin`: the same cast again changes nothing; a caster's new one replaces its
                // last.
                if let Some(same) = casts
                    .iter_mut()
                    .find(|c| c.caster == caster && c.target == target && c.spell == spell_id)
                {
                    same.lapses = lapses;
                    continue;
                }
                end(casts, &mut signals, caster, 0);
                let unit = objects
                    .object(target)
                    .and_then(|f| f.corpse_owner())
                    .filter(|owner| *owner != 0)
                    .unwrap_or(target);
                casts.push(Cast {
                    caster,
                    target,
                    unit,
                    spell: spell_id,
                    lapses,
                });
                signals.push(unit);
            }
            SessionEvent::SpellGo {
                caster, spell_id, ..
            }
            | SessionEvent::SpellFailedOther { caster, spell_id } => {
                if spell_id != 0 {
                    end(casts, &mut signals, caster, spell_id);
                }
            }
            SessionEvent::Disconnected { .. } | SessionEvent::LoggedOut => {
                casts.clear();
                benilla_pfui::resurrect::clear(lua);
            }
            _ => {}
        }
    }
    // The world tick's sweep: a caster no longer in view, or (the deviation) a lapsed cast.
    casts.retain(|c| {
        let keep = c.lapses > now && objects.object(c.caster).is_some();
        if !keep {
            signals.push(c.unit);
        }
        keep
    });
    benilla_pfui::resurrect::set(lua, casts.iter().map(|c| c.unit));
    for unit in signals {
        benilla_pfui::resurrect::changed(lua, unit);
    }
}
