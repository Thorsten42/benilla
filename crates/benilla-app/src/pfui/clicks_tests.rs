//! Casts at a unit and at the cursor through the real cast ladder: where a ground spell lands, what
//! becomes of a cursor the unit does not answer, and the presses that switch something off.

use super::*;
use crate::net::{ClientCommand, GuidIndex, ObjectStore, SelfPlayer};
use crate::pfui::test_support::{fixture, run, with_unit_targets, HEAL, OTHER};
use benilla_formats::{ShapeshiftForm, SpellDisplay};
use benilla_protocol::ObjectFields;
use benilla_ui::script::pfui_host::macro_verbs;
use bevy::prelude::*;

/// Where unit 4 stands, and the same spot in wire coordinates.
const FEET: Vec3 = Vec3::new(1.0, 5.0, -7.0);
const FEET_WIRE: [f32; 3] = [7.0, -1.0, 5.0];

/// The test book's spells over a world with unit 4 selected at [`FEET`].
fn world(
    heal: SpellDisplay,
    other: SpellDisplay,
) -> (App, crossbeam_channel::Receiver<ClientCommand>) {
    let (mut app, rx) = fixture();
    with_unit_targets(&mut app);
    let world = app.world_mut();
    let unit = world.resource::<GuidIndex>().0[&4];
    world
        .entity_mut(unit)
        .insert(Transform::from_translation(FEET));
    world.resource_mut::<crate::ui_action::Spells>().catalog =
        benilla_formats::SpellCatalog::from_displays(
            [(HEAL, heal), (OTHER, other)]
                .map(|(id, def)| {
                    let name = format!("Heal{id}");
                    (id, SpellDisplay { name, ..def })
                })
                .into(),
        );
    (app, rx)
}

/// A spell cast on the ground, and one that wants an item.
fn ground_and_item() -> (App, crossbeam_channel::Receiver<ClientCommand>) {
    let wants = |targets| SpellDisplay {
        targets,
        ..Default::default()
    };
    world(wants(0x40), wants(0x10))
}

#[derive(Debug, PartialEq)]
enum Sent {
    Ground(u32, [f32; 3]),
    Cast(u32),
    CancelAura(u32),
}

fn sent(rx: &crossbeam_channel::Receiver<ClientCommand>) -> Vec<Sent> {
    rx.try_iter()
        .filter_map(|command| match command {
            ClientCommand::CastSpellAtDest { spell_id, dest } => Some(Sent::Ground(spell_id, dest)),
            ClientCommand::CastSpell { spell_id, .. } => Some(Sent::Cast(spell_id)),
            ClientCommand::CancelAura { spell_id } => Some(Sent::CancelAura(spell_id)),
            _ => None,
        })
        .collect()
}

fn reticle(app: &App) -> bool {
    app.world()
        .resource::<crate::spell::SpellTargeting>()
        .active()
}

#[test]
fn a_ground_spell_at_a_unit_lands_at_its_feet() {
    for answer in [
        "C_Spell.CastAtUnit(2050, 'target') == true",
        "C_Spell.CastAtUnit('Heal2050', 'target', nil) == true",
        "CastSpellByID(2050, 'target') == true",
        "CastSpellNoToggle('Heal2050', 'target') == false",
    ] {
        let (mut app, rx) = ground_and_item();
        run(&mut app, &format!("assert({answer})"));
        assert_eq!(sent(&rx), [Sent::Ground(HEAL, FEET_WIRE)], "{answer}");
        assert!(!reticle(&app), "{answer}");
    }
}

/// An explicit false leaves the reticle for the player's click, and the next cast at the unit
/// takes its place.
#[test]
fn a_held_reticle_stays_until_the_next_cast_at_the_unit() {
    let (mut app, rx) = ground_and_item();
    run(
        &mut app,
        "assert(C_Spell.CastAtUnit(2050, 'target', false) == true)",
    );
    assert!(sent(&rx).is_empty());
    assert!(reticle(&app));
    run(
        &mut app,
        "assert(C_Spell.CastAtUnit(2050, 'target') == true)",
    );
    assert_eq!(sent(&rx), [Sent::Ground(HEAL, FEET_WIRE)]);
    assert!(!reticle(&app));
}

/// `FinishAtUnit`: a cursor that wants an item, or a unit other than the one named, is stopped.
#[test]
fn a_cursor_the_unit_does_not_answer_comes_down() {
    let (mut app, rx) = ground_and_item();
    run(
        &mut app,
        "assert(C_Spell.CastAtUnit(2052, 'target') == false)
         assert(select('#', CastSpellByID(2052, 'target')) == 0)
         assert(not SpellIsTargeting())
         CastSpellByID(2052)
         assert(SpellIsTargeting(), 'a cast naming no unit leaves its cursor')",
    );
    assert!(sent(&rx).is_empty());
    assert!(reticle(&app));
}

/// `CommitAtCursor`: the cast lands on the ground under the cursor; over none it is refused as not
/// possible here, and its reticle comes down.
#[test]
fn a_cast_at_the_cursor_lands_on_the_ground_there_or_fails() {
    for (point, expected) in [
        (
            Some([3.0, 2.0, 1.0]),
            vec![Sent::Ground(HEAL, [3.0, 2.0, 1.0])],
        ),
        (None, vec![]),
    ] {
        for answer in [
            "C_Spell.CastAtCursor(2050)",
            "CastSpellByID(2050, 'cursor')",
        ] {
            let (mut app, rx) = ground_and_item();
            macro_verbs::set_cursor_point(
                app.world().non_send_resource::<UiScript>().lua(),
                point,
                None,
            );
            let landed = point.is_some() || answer.starts_with("CastSpellByID");
            // Over no ground the reticle's end raises one (`0x6e490f`), the refusal's report the
            // other (`0x6e1a00`).
            let refused = if point.is_none() { 2 } else { 0 };
            run(
                &mut app,
                &format!(
                    "local refused, f = 0, CreateFrame('Frame')
                     f:RegisterEvent('SPELLCAST_FAILED')
                     f:SetScript('OnEvent', function() refused = refused + 1 end)
                     assert({answer} == {landed}, 'the answer')
                     assert(refused == {refused}, 'refusals: ' .. refused .. ' for {refused}')"
                ),
            );
            assert_eq!(sent(&rx), expected, "{answer}");
            assert!(!reticle(&app), "{answer}");
        }
    }
}

/// The player in form 5, which [`HEAL`] gives and `cancels` or not.
fn shifted(cancels: bool) -> (App, crossbeam_channel::Receiver<ClientCommand>) {
    let (mut app, rx) = world(
        SpellDisplay {
            shapeshift_form: Some(5),
            implicit_target_a1: 1,
            start_recovery_category: 133,
            start_recovery_ms: 1500,
            ..Default::default()
        },
        SpellDisplay {
            implicit_target_a1: 1,
            start_recovery_category: 133,
            start_recovery_ms: 1500,
            ..Default::default()
        },
    );
    let world = app.world_mut();
    let mut spells = world.resource_mut::<crate::ui_action::Spells>();
    spells.forms.insert(
        5,
        ShapeshiftForm {
            bonus_bar: 0,
            name: "Form".into(),
            flags: if cancels { 0 } else { 2 },
            creature_type: 0,
            attack_icon: None,
        },
    );
    let me = world
        .query_filtered::<Entity, With<SelfPlayer>>()
        .single(world)
        .unwrap();
    world
        .entity_mut(me)
        .insert(ObjectStore(ObjectFields::from_pairs(&[
            (2, 0x19),
            (22, 100),
            (28, 100),
            (16, 4),
            (138, 5 << 16),
        ])));
    (app, rx)
}

/// The dispatcher `0x4b3300` leaves the form of the spell pressed again, and does nothing in a
/// stance, whichever verb pressed it.
#[test]
fn a_press_of_the_players_own_form_never_casts() {
    for press in [
        "CastSpellByID(2050)",
        "CastSpellByName('Heal2050')",
        "C_Spell.CastAtUnit(2050, 'target')",
    ] {
        for (cancels, expected) in [(true, vec![Sent::CancelAura(HEAL)]), (false, vec![])] {
            let (mut app, rx) = shifted(cancels);
            run(&mut app, press);
            assert_eq!(sent(&rx), expected, "{press}");
        }
    }
    let (mut app, rx) = shifted(true);
    run(&mut app, "assert(CastSpellNoToggle('Heal2050') == true)");
    assert!(sent(&rx).is_empty(), "the toggle is on already");
}

/// The protected-action gate (`0x6e4bc1`) stands behind every verb: a script line with no key,
/// click or Enter behind it casts nothing, and the same line under one does.
#[test]
fn a_script_with_no_input_event_behind_it_casts_nothing() {
    for verb in [
        "C_Spell.CastAtUnit(2050, 'target')",
        "CastSpellByID(2050, 'target')",
        "CastSpellNoToggle('Heal2050', 'target')",
    ] {
        let line = format!("RunScript([[{verb}]])");
        let (mut app, rx) = ground_and_item();
        run(&mut app, &line);
        assert!(sent(&rx).is_empty(), "{verb}");
        assert!(!reticle(&app), "{verb}");
        crate::script_calls::with_hosted_vm(app.world_mut(), |script| {
            let key = benilla_ui::script::InputEvents {
                binding: true,
                ..benilla_ui::script::InputEvents::NONE
            };
            script
                .expect("a VM")
                .with_input_events(key, |script| script.run(&line).unwrap());
        });
        assert_eq!(sent(&rx), [Sent::Ground(HEAL, FEET_WIRE)], "{verb}");
    }
}

#[cfg(feature = "nampower")]
mod queue {
    use super::*;
    use crate::pfui::test_support::casting;

    /// Nampower's queue stands on the cast function every verb's press reaches.
    #[test]
    fn every_verb_waits_out_the_running_cast() {
        for (press, expected) in [
            (
                "C_Spell.CastAtUnit(2050, 'target')",
                Sent::Ground(HEAL, FEET_WIRE),
            ),
            (
                "CastSpellByID(2050, 'target')",
                Sent::Ground(HEAL, FEET_WIRE),
            ),
            (
                "CastSpellNoToggle('Heal2050', 'target')",
                Sent::Ground(HEAL, FEET_WIRE),
            ),
        ] {
            let (mut app, rx) = ground_and_item();
            casting(&app, Some(300.0));
            run(&mut app, press);
            assert!(sent(&rx).is_empty(), "{press}");
            assert!(!reticle(&app), "{press}");
            app.world()
                .non_send_resource::<UiScript>()
                .run("assert(#rows == 1, #rows)")
                .unwrap();
            casting(&app, None);
            run(&mut app, "");
            assert_eq!(sent(&rx), [expected], "{press}");
        }
    }

    /// A press that switches the form off is no cast: neither a running cast nor the queue holds
    /// it, and what the queue releases goes to the cast function past the form's fork.
    #[test]
    fn a_form_goes_off_at_once_and_a_released_cast_never_takes_it_off() {
        let (mut app, rx) = shifted(true);
        casting(&app, Some(300.0));
        run(&mut app, "CastSpellByID(2050)");
        assert_eq!(sent(&rx), [Sent::CancelAura(HEAL)]);
        run(&mut app, "assert(#rows == 0)");

        // Pressed before the form was on, released in it.
        let (mut app, rx) = shifted(true);
        let world = app.world_mut();
        let form = std::mem::take(&mut world.resource_mut::<crate::ui_action::Spells>().forms);
        let me = world.resource::<GuidIndex>().0[&crate::pfui::test_support::ME];
        let on = world.entity_mut(me).take::<ObjectStore>().unwrap();
        world
            .entity_mut(me)
            .insert(ObjectStore(ObjectFields::from_pairs(&[
                (2, 0x19),
                (22, 100),
                (28, 100),
                (16, 4),
            ])));
        casting(&app, Some(300.0));
        run(&mut app, "CastSpellByID(2050)");
        assert!(sent(&rx).is_empty());
        let world = app.world_mut();
        world.resource_mut::<crate::ui_action::Spells>().forms = form;
        world.entity_mut(me).insert(on);
        casting(&app, None);
        run(&mut app, "");
        assert_eq!(sent(&rx), [Sent::Cast(HEAL)]);
    }

    /// `NP_QuickcastOnDoubleCast` with a ground spell waiting and a cast running: another press does
    /// nothing, so the waiting spell keeps its place.
    #[test]
    fn a_waiting_ground_spell_is_not_replaced_while_a_cast_runs() {
        for (setting, first) in [(1, HEAL), (0, OTHER)] {
            // Both on the global cooldown: a later press takes the one waiting's place.
            let (mut app, rx) = world(
                SpellDisplay {
                    targets: 0x40,
                    start_recovery_category: 133,
                    start_recovery_ms: 1500,
                    ..Default::default()
                },
                SpellDisplay {
                    implicit_target_a1: 1,
                    start_recovery_category: 133,
                    start_recovery_ms: 1500,
                    ..Default::default()
                },
            );
            run(
                &mut app,
                &format!("SetCVar('NP_QuickcastOnDoubleCast',{setting})"),
            );
            casting(&app, Some(300.0));
            run(
                &mut app,
                "C_Spell.CastAtUnit(2050, 'target');CastSpellByName('Heal2052')",
            );
            assert!(sent(&rx).is_empty());
            casting(&app, None);
            run(&mut app, "");
            let expected = if first == HEAL {
                Sent::Ground(HEAL, FEET_WIRE)
            } else {
                Sent::Cast(OTHER)
            };
            assert_eq!(sent(&rx).first(), Some(&expected), "{setting}");
        }
    }
}
