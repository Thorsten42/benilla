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

/// A click frame's `spell` action on a unit places its ground spell there too.
#[test]
fn a_click_frames_ground_spell_lands_at_its_unit() {
    let (mut app, rx) = ground_and_item();
    run(
        &mut app,
        "local b = CreateFrame('Button')
         b:SetAttribute('type', 'spell') b:SetAttribute('spell', 'Heal2050')
         b:SetAttribute('unit', 'target') b:Click('LeftButton')",
    );
    assert_eq!(sent(&rx), [Sent::Ground(HEAL, FEET_WIRE)]);
    assert!(!reticle(&app));
}

/// So does Nampower's cast by name at a unit that is not named by the target token.
#[test]
fn a_ground_spell_by_name_at_a_unit_lands_at_its_feet() {
    let (mut app, rx) = ground_and_item();
    run(
        &mut app,
        "CastSpellByName('Heal2050', '0x0000000000000004')",
    );
    assert_eq!(sent(&rx), [Sent::Ground(HEAL, FEET_WIRE)]);
    assert!(!reticle(&app));
}

/// The dispatcher's second press of the spell whose cursor is up takes it down (`0x4b347d`).
#[test]
fn a_second_press_of_a_held_reticles_spell_takes_it_down() {
    for press in [
        "assert(C_Spell.CastAtUnit(2050, 'target', false) == true)",
        "CastSpellByID(2050)",
    ] {
        let (mut app, rx) = ground_and_item();
        run(&mut app, "C_Spell.CastAtUnit(2050, 'target', false)");
        assert!(reticle(&app));
        run(&mut app, press);
        assert!(!reticle(&app), "{press}");
        assert!(sent(&rx).is_empty(), "{press}");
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
        for press in [
            "CastSpellByID(2050)",
            "C_Spell.CastAtUnit(2050, 'target')",
            "C_Spell.CastAtCursor(2050)",
        ] {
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
            macro_verbs::set_cursor_point(
                app.world().non_send_resource::<UiScript>().lua(),
                Some([3.0, 2.0, 1.0]),
                None,
            );
            casting(&app, Some(300.0));
            run(&mut app, press);
            assert!(sent(&rx).is_empty(), "{press}");
            let world = app.world_mut();
            world.resource_mut::<crate::ui_action::Spells>().forms = form;
            world.entity_mut(me).insert(on);
            casting(&app, None);
            run(&mut app, "");
            assert_eq!(sent(&rx), [Sent::Cast(HEAL)], "{press}");
        }
    }

    /// The other presses that switch something off pass a running cast and the queue too: the
    /// spell's own aura and its targeting cursor, and on the bar its running auto-repeat.
    #[test]
    fn a_press_that_switches_something_off_is_never_queued() {
        let queued = |app: &mut App| run(app, "assert(#rows == 0, #rows)");

        let toggle = SpellDisplay {
            active_icon_id: 1,
            implicit_target_a1: 1,
            ..Default::default()
        };
        let (mut app, rx) = world(toggle, SpellDisplay::default());
        let world = app.world_mut();
        let me = world.resource::<GuidIndex>().0[&crate::pfui::test_support::ME];
        // `UNIT_FIELD_AURA` and its flags: the spell's own, cancelable.
        world
            .entity_mut(me)
            .insert(ObjectStore(ObjectFields::from_pairs(&[
                (2, 0x19),
                (22, 100),
                (28, 100),
                (16, 4),
                (47, HEAL),
                (95, 0xb),
            ])));
        casting(&app, Some(300.0));
        run(&mut app, "CastSpellByID(2050)");
        assert_eq!(sent(&rx), [Sent::CancelAura(HEAL)]);
        queued(&mut app);

        let (mut app, rx) = ground_and_item();
        run(&mut app, "C_Spell.CastAtUnit(2050, 'target', false)");
        casting(&app, Some(300.0));
        run(&mut app, "CastSpellByID(2050)");
        assert!(sent(&rx).is_empty());
        assert!(!reticle(&app));
        queued(&mut app);

        let (mut app, _rx) = world_with_a_bar();
        casting(&app, Some(300.0));
        run(&mut app, "UseAction(1)");
        let repeating = |app: &App| app.world().resource::<crate::spell::AutoRepeatActive>().0;
        assert_eq!(repeating(&app), None);
        queued(&mut app);
        // From the book it is a cast like any other.
        let (mut app, _rx) = world_with_a_bar();
        casting(&app, Some(300.0));
        run(&mut app, "CastSpellByID(2050)");
        assert_eq!(repeating(&app), Some(HEAL));
        run(&mut app, "assert(#rows == 1, #rows)");
    }

    /// [`HEAL`] repeating, on the bar's first button.
    fn world_with_a_bar() -> (App, crossbeam_channel::Receiver<ClientCommand>) {
        let shot = SpellDisplay {
            implicit_target_a1: 1,
            start_recovery_category: 133,
            start_recovery_ms: 1500,
            ..Default::default()
        };
        let (mut app, rx) = world(shot, SpellDisplay::default());
        let world = app.world_mut();
        world.insert_resource(crate::spell::AutoRepeatActive(Some(HEAL)));
        world
            .resource_mut::<crate::ui_action::ActionSlots>()
            .buttons
            .insert(
                0,
                benilla_protocol::messages::ActionButton {
                    slot: 0,
                    action: HEAL,
                    kind: 0,
                },
            );
        world.non_send_resource_mut::<UiScript>().set_action(
            1,
            Some(benilla_ui::script::ActionSlot {
                kind: 0,
                action: HEAL,
                ..Default::default()
            }),
        );
        (app, rx)
    }

    /// `NP_QuickcastTargetingSpells` lands a ground spell where the pointer is, and
    /// `NP_QuickcastOnDoubleCast` on its second press; a summoned guardian waits for its click
    /// under both, its second press taking the cursor down.
    #[test]
    fn a_quickcast_lands_at_the_pointer_and_a_guardian_waits_for_its_click() {
        // The world hit under the pointer, and the same spot in wire coordinates.
        let pointer = Vec3::new(2.0, 1.0, -3.0);
        let there = [3.0, -2.0, 1.0];
        for (effect, lands) in [(0, true), (42, false)] {
            for (setting, presses) in [
                ("NP_QuickcastTargetingSpells", 1),
                ("NP_QuickcastOnDoubleCast", 2),
            ] {
                let spell = SpellDisplay {
                    targets: 0x40,
                    effects: [effect, 0, 0],
                    ..Default::default()
                };
                let (mut app, rx) = world(spell, SpellDisplay::default());
                app.insert_resource(crate::target::PickOcclusion {
                    point: Some(pointer),
                    ..Default::default()
                });
                run(&mut app, &format!("SetCVar('{setting}', 1)"));
                for _ in 0..presses {
                    run(&mut app, "CastSpellByID(2050)");
                }
                let expected = if lands {
                    vec![Sent::Ground(HEAL, there)]
                } else {
                    vec![]
                };
                assert_eq!(sent(&rx), expected, "{setting} {effect}");
                assert_eq!(reticle(&app), !lands && presses == 1, "{setting} {effect}");
            }
        }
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
