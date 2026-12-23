//! Feed `UnitHasIncomingResurrection` ([`benilla_pfui::resurrect`]) from the casts the session
//! shows, as ClassicAPI's `unit/IncomingResurrection.cpp` keeps them: a spell with a resurrection
//! effect cast at a unit or a released player's corpse begins at its start and ends at its go or
//! its failure (the same spell), or when the caster's precast that held it ends (`0x60d040`,
//! ClassicAPI's `ClearCastingSpell`: Turtle sends observers no failure packet on an interrupt),
//! one cast per caster; each begin and end signals the unit (the corpse's owner), and a cast
//! whose caster left view ends.
//! Deviation: a cast whose caster's precast never held its spell also ends half a second past
//! its cast time, where ClassicAPI's lasts until its go or failure.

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
    /// The caster's precast was seen holding the spell, so its end ends the cast.
    held: bool,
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
    index: Option<Res<crate::net::GuidIndex>>,
    precasts: Query<&crate::creature_anim::Precast>,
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
                    held: false,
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
    // The precast end, then the world tick's sweep: a caster no longer in view, or (the
    // deviation) a lapsed cast.
    let precast = |guid: u64| {
        let entity = *index.as_deref()?.0.get(&guid)?;
        precasts.get(entity).ok().map(|p| p.spell_id)
    };
    casts.retain_mut(|c| {
        let holds = precast(c.caster) == Some(c.spell);
        let cleared = c.held && !holds;
        c.held |= holds;
        let keep = !cleared && (c.held || c.lapses > now) && objects.object(c.caster).is_some();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::creature_anim::Precast;

    const CASTER: u64 = 0x50;
    const DEAD: u64 = 0x60;
    const RESURRECTION: u32 = 2006;

    /// A resurrection ends when its caster's precast that held it ends (`0x60d040`), with no go
    /// or failure packet, as an interrupt on Turtle; until then it stays past its cast time.
    #[test]
    fn a_resurrection_ends_at_its_casters_precast_end() {
        let (mut app, _commands) = crate::pfui::test_support::fixture();
        app.init_resource::<Events>();
        let mut spells = crate::ui_action::Spells::empty_for_tests();
        spells.catalog = benilla_formats::SpellCatalog::from_displays(
            [(
                RESURRECTION,
                benilla_formats::SpellDisplay {
                    effects: [113, 0, 0],
                    ..Default::default()
                },
            )]
            .into(),
        );
        app.insert_resource(spells);
        let world = app.world_mut();
        for guid in [CASTER, DEAD] {
            let entity = world
                .spawn((
                    crate::net::Guid(guid),
                    crate::net::ObjectStore(benilla_protocol::ObjectFields::from_pairs(&[(
                        2, 0x9,
                    )])),
                ))
                .id();
            world
                .resource_mut::<crate::net::GuidIndex>()
                .0
                .insert(guid, entity);
        }
        world
            .non_send_resource_mut::<UiScript>()
            .set_unit_guids(&benilla_ui::script::UnitGuids {
                player: crate::pfui::test_support::ME,
                target: DEAD,
                ..Default::default()
            });
        let feed = world.register_system(feed);
        let incoming = |app: &mut App| {
            app.world_mut().run_system(feed).unwrap();
            app.world()
                .non_send_resource::<UiScript>()
                .eval::<bool>("return UnitHasIncomingResurrection('target')")
                .unwrap()
        };
        app.world_mut()
            .resource_mut::<Events>()
            .0
            .push(SessionEvent::SpellStart {
                caster: CASTER,
                spell_id: RESURRECTION,
                cast_flags: 0,
                cast_time_ms: 0,
                target: Some(DEAD),
                ammo_display_id: None,
            });
        let caster = app.world().resource::<crate::net::GuidIndex>().0[&CASTER];
        app.world_mut().entity_mut(caster).insert(Precast {
            spell_id: RESURRECTION,
            busy: true,
        });
        assert!(incoming(&mut app));
        // Past its cast time (0 ms plus the grace), held by the precast.
        std::thread::sleep(std::time::Duration::from_millis(1));
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs(1));
        assert!(
            incoming(&mut app),
            "the precast holds it past its cast time"
        );
        app.world_mut().entity_mut(caster).remove::<Precast>();
        assert!(!incoming(&mut app), "the precast's end ends it");
    }
}
