use super::{State, *};
use benilla_ui::script::SpellSlotView;
use bevy::prelude::*;

#[path = "spell_queue_special_tests.rs"]
mod special;

pub(crate) use crate::pfui::test_support::*;

fn with_non_gcd(app: &mut App) {
    let mut spells = crate::ui_action::Spells::empty_for_tests();
    spells.catalog = benilla_formats::SpellCatalog::from_displays(
        [HEAL, OTHER, 5001, 5002, 5003]
            .map(|id| {
                (
                    id,
                    benilla_formats::SpellDisplay {
                        name: if id < 5000 {
                            format!("Heal{id}")
                        } else {
                            format!("Spell{id}")
                        },
                        start_recovery_category: if id < 5000 {
                            133
                        } else if id == 5001 {
                            0
                        } else {
                            7
                        },
                        implicit_target_a1: 1,
                        ..Default::default()
                    },
                )
            })
            .into(),
    );
    app.insert_resource(spells);
    let mut script = app.world_mut().non_send_resource_mut::<UiScript>();
    let mut book = script.spellbook();
    book.slots
        .extend([5001, 5002, 5003].map(|id| SpellSlotView {
            spell_id: id,
            name: format!("Spell{id}"),
            ..Default::default()
        }));
    script.set_spellbook(book);
}

#[test]
fn explicit_target_tokens_follow_macro_call_order_and_live_target_hops() {
    for (lua, expected) in [
        (
            "CastSpellByNameNoQueue('Heal2050','target');TargetUnit('player')",
            vec![Some(4)],
        ),
        (
            "TargetUnit('player');CastSpellByNameNoQueue('Heal2050','target')",
            vec![Some(ME)],
        ),
        (
            "ClearTarget();CastSpellByNameNoQueue('Heal2050','target')",
            vec![],
        ),
        (
            "ClearTarget();TargetUnit('player');CastSpell('Heal2050','spell','target')",
            vec![Some(ME)],
        ),
        (
            "TargetUnit('player');CastSpellNoQueue(1,0,'TARGETTARGET')",
            vec![Some(4)],
        ),
    ] {
        let (mut app, rx) = fixture();
        with_unit_targets(&mut app);
        run(&mut app, lua);
        assert_eq!(targets(&rx), expected, "{lua}");
    }
}

#[test]
fn queued_explicit_target_is_bound_after_selection_and_keeps_that_guid() {
    let (mut app, rx) = fixture();
    with_unit_targets(&mut app);
    casting(&app, Some(300.0));
    run(
        &mut app,
        "TargetUnit('player');CastSpellByName('Heal2050','target');ClearTarget()",
    );
    assert!(targets(&rx).is_empty());
    casting(&app, None);
    run(&mut app, "");
    assert_eq!(targets(&rx), vec![Some(ME)]);
    assert_eq!(
        app.world().resource::<crate::target::Selection>().guid,
        None
    );
}

#[test]
fn queued_scripts_run_at_their_documented_priority_against_real_cast_commands() {
    for priority in 1..=3 {
        let (mut app, rx) = fixture();
        with_non_gcd(&mut app);
        casting(&app, Some(300.0));
        run(
            &mut app,
            &format!(
                r#"
          order={{}};listener:RegisterEvent('SPELL_CAST_EVENT')
          listener:HookScript('OnEvent',function()
            if event=='SPELL_CAST_EVENT' and arg1==1 then table.insert(order,arg2) end
          end)
          QueueScript('table.insert(order,"script")',{priority})
          QueueSpellByName('Heal2050');QueueSpellByName('Spell5001')
        "#
            ),
        );
        assert!(cast_packets(&rx).is_empty());
        casting(&app, None);
        for _ in 0..5 {
            app.insert_resource(crate::spell::PendingCast::default());
            app.world_mut()
                .non_send_resource_mut::<UiScript>()
                .tick(0.11);
            run(&mut app, "");
        }
        assert_eq!(cast_packets(&rx), vec![5001, HEAL]);
        let expected = match priority {
            1 => "assert(order[1]=='script' and order[2]==5001 and order[3]==2050)",
            2 => "assert(order[1]==5001 and order[2]=='script' and order[3]==2050)",
            _ => "assert(order[1]==5001 and order[2]==2050 and order[3]=='script')",
        };
        app.world()
            .non_send_resource::<UiScript>()
            .run(expected)
            .unwrap();
    }
}

/// Nampower's `CastQueuedNormalSpell`: the released cast goes through the hook, with its
/// `SPELL_CAST_EVENT`, and the queue's POPPED event follows it.
#[test]
fn a_released_cast_signals_before_its_queue_entry_pops() {
    let (mut app, rx) = fixture();
    casting(&app, Some(300.0));
    run(
        &mut app,
        r#"
      order={};listener:RegisterEvent('SPELL_CAST_EVENT');listener:RegisterEvent('SPELL_QUEUE_EVENT')
      listener:HookScript('OnEvent',function()
        if event=='SPELL_CAST_EVENT' then table.insert(order,'cast'..arg1) end
        if event=='SPELL_QUEUE_EVENT' then table.insert(order,'queue'..arg1) end
      end)
      QueueSpellByName('Heal2050')
    "#,
    );
    assert!(cast_packets(&rx).is_empty());
    casting(&app, None);
    for _ in 0..5 {
        app.insert_resource(crate::spell::PendingCast::default());
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .tick(0.11);
        run(&mut app, "");
    }
    assert_eq!(cast_packets(&rx), vec![HEAL]);
    // NORMAL_QUEUED is 2, NORMAL_QUEUE_POPPED 3.
    app.world()
        .non_send_resource::<UiScript>()
        .run("assert(table.concat(order,',')=='queue2,cast1,queue3', table.concat(order,','))")
        .unwrap();
}

#[test]
fn queued_script_replacement_window_and_session_reset_are_per_vm() {
    let (mut app, _) = fixture();
    casting(&app, Some(5000.0));
    run(&mut app, "count=0;QueueScript('count=count+1')");
    app.world()
        .non_send_resource::<UiScript>()
        .run("assert(count==1)")
        .unwrap();
    casting(&app, Some(300.0));
    run(
        &mut app,
        "QueueScript('count=count+2');QueueScript('count=count+4',2)",
    );
    casting(&app, None);
    run(&mut app, "");
    app.world()
        .non_send_resource::<UiScript>()
        .run("assert(count==5)")
        .unwrap();
    run(&mut app, r#"QueueScript("QueueScript('count=count+8')")"#);
    app.world()
        .non_send_resource::<UiScript>()
        .run("assert(count==13)")
        .unwrap();
    casting(&app, Some(300.0));
    run(&mut app, "QueueScript('count=count+16')");
    reset(app.world().non_send_resource::<UiScript>());
    casting(&app, None);
    run(&mut app, "");
    app.world()
        .non_send_resource::<UiScript>()
        .run("assert(count==13)")
        .unwrap();
    casting(&app, Some(300.0));
    run(&mut app, "QueueScript('count=999')");
    let new_vm = UiScript::new().unwrap();
    benilla_pfui::install(&new_vm).unwrap();
    new_vm.run("count=100").unwrap();
    app.world_mut().insert_non_send_resource(new_vm);
    casting(&app, None);
    run(&mut app, "");
    app.world()
        .non_send_resource::<UiScript>()
        .run("assert(count==100)")
        .unwrap();
}

#[test]
fn queued_scripts_wait_for_the_real_gcd_without_a_cast_bar() {
    let (mut app, _) = fixture();
    let def = benilla_formats::SpellDisplay {
        start_recovery_category: 133,
        start_recovery_ms: 1500,
        ..Default::default()
    };
    app.world_mut()
        .resource_mut::<crate::spell::Cooldowns>()
        .start_gcd(
            HEAL,
            &def,
            Instant::now(),
            &crate::spell::SpellModifiers::default(),
        );
    run(
        &mut app,
        "count=0;SetCVar('NP_SpellQueueWindowMs',2000);QueueScript('count=1')",
    );
    run(&mut app, "assert(count==0)");
    app.insert_resource(crate::spell::Cooldowns::default());
    run(&mut app, "");
    app.world()
        .non_send_resource::<UiScript>()
        .run("assert(count==1)")
        .unwrap();
}

/// Nampower's `InSpellQueueWindow` reads the cast left before the GCD: a cast 100 ms from its end
/// under a GCD 1.5 s long is inside a 500 ms window, and a fractional priority is truncated.
#[test]
fn a_queued_script_reads_the_cast_left_before_the_gcd() {
    let (mut app, _) = fixture();
    let def = benilla_formats::SpellDisplay {
        start_recovery_category: 133,
        start_recovery_ms: 1500,
        ..Default::default()
    };
    app.world_mut()
        .resource_mut::<crate::spell::Cooldowns>()
        .start_gcd(
            HEAL,
            &def,
            Instant::now(),
            &crate::spell::SpellModifiers::default(),
        );
    casting(&app, Some(100.0));
    run(
        &mut app,
        "count=0;SetCVar('NP_SpellQueueWindowMs',500);QueueScript('count=1',2.7)",
    );
    run(&mut app, "assert(count==0)");
    casting(&app, None);
    app.insert_resource(crate::spell::Cooldowns::default());
    run(&mut app, "");
    app.world()
        .non_send_resource::<UiScript>()
        .run("assert(count==1)")
        .unwrap();
}

#[test]
fn non_gcd_queue_has_priority_and_spaces_sends_without_replacing_the_normal_queue() {
    let (mut app, rx) = fixture();
    with_non_gcd(&mut app);
    casting(&app, Some(3000.0));
    run(&mut app, "QueueSpellByName('Heal2050');QueueSpellByName('Spell5001');QueueSpellByName('Spell5002');QueueSpellByName('Spell5001')");
    let script = app.world().non_send_resource::<UiScript>();
    assert_eq!(
        script.lua().app_data_ref::<State>().unwrap().non_gcd.len(),
        2
    );
    // The second Spell5001 only retargets its entry: no event.
    script
        .run("assert(#rows==3 and rows[1][1]==2 and rows[2][1]==4 and rows[3][1]==4)")
        .unwrap();
    casting(&app, None);
    run(&mut app, "");
    assert_eq!(cast_packets(&rx), vec![5001]);
    app.insert_resource(crate::spell::PendingCast::default());
    app.world_mut()
        .non_send_resource_mut::<UiScript>()
        .tick(0.05);
    run(&mut app, "");
    assert!(
        cast_packets(&rx).is_empty(),
        "non-GCD casts retain their 100 ms buffer after an ACK"
    );
    app.world_mut()
        .non_send_resource_mut::<UiScript>()
        .tick(0.06);
    run(&mut app, "");
    assert_eq!(cast_packets(&rx), vec![5002]);
    app.insert_resource(crate::spell::PendingCast::default());
    app.world_mut()
        .non_send_resource_mut::<UiScript>()
        .tick(0.11);
    run(&mut app, "");
    assert_eq!(
        cast_packets(&rx),
        vec![HEAL],
        "the normal entry survives both non-GCD releases"
    );
}

/// Nampower's `processQueues` passes a non-GCD spell still on its cooldown and serves the normal
/// queue.
#[test]
fn a_non_gcd_spell_waiting_out_its_cooldown_does_not_hold_up_the_normal_queue() {
    let (mut app, rx) = fixture();
    with_non_gcd(&mut app);
    let on_cooldown = benilla_formats::SpellDisplay {
        recovery_ms: 30_000,
        ..Default::default()
    };
    app.world_mut()
        .resource_mut::<crate::spell::Cooldowns>()
        .start_spell(5001, &on_cooldown, 0, Instant::now(), None);
    casting(&app, Some(300.0));
    run(
        &mut app,
        "SetCVar('NP_QueueSpellsOnCooldown',1);SetCVar('NP_CooldownQueueWindowMs',40000);\
         QueueSpellByName('Spell5001');QueueSpellByName('Heal2050')",
    );
    assert!(cast_packets(&rx).is_empty());
    casting(&app, None);
    run(&mut app, "");
    assert_eq!(cast_packets(&rx), vec![HEAL]);
    let script = app.world().non_send_resource::<UiScript>();
    assert_eq!(
        script.lua().app_data_ref::<State>().unwrap().non_gcd.len(),
        1,
        "the non-GCD spell still waits"
    );
}

/// A spell on its own cooldown pressed in a cast's window waits for the cast alone, and the cast
/// then refuses it with its line.
#[test]
fn a_spell_on_cooldown_is_refused_once_the_cast_is_over() {
    let (mut app, rx) = fixture();
    let on_cooldown = benilla_formats::SpellDisplay {
        recovery_ms: 30_000,
        ..Default::default()
    };
    app.world_mut()
        .resource_mut::<crate::spell::Cooldowns>()
        .start_spell(HEAL, &on_cooldown, 0, Instant::now(), None);
    casting(&app, Some(300.0));
    run(
        &mut app,
        "refused=0;listener:RegisterEvent('SPELL_FAILED_SELF');\
         listener:HookScript('OnEvent',function()\
            if event=='SPELL_FAILED_SELF' then refused=refused+1 end end);\
         CastSpellByName('Heal2050')",
    );
    let refused = |app: &App, n: u32| {
        app.world()
            .non_send_resource::<UiScript>()
            .run(&format!("assert(refused=={n},refused)"))
            .unwrap();
    };
    refused(&app, 0);
    casting(&app, None);
    // Past `NP_MinBufferTimeMs`, which counts from the first frame it could go out.
    for _ in 0..3 {
        app.world_mut()
            .non_send_resource_mut::<UiScript>()
            .tick(0.1);
        run(&mut app, "");
    }
    refused(&app, 1);
    assert!(cast_packets(&rx).is_empty());
}

/// A queued cast pressed with nothing selected, whose target word is empty, leaves a target
/// taken since the press alone: no clear and re-select around its release.
#[test]
fn a_queued_cast_that_reads_no_target_leaves_a_later_selection_alone() {
    use crate::net::ClientCommand;
    let (mut app, rx) = fixture();
    with_unit_targets(&mut app);
    app.world_mut()
        .resource_mut::<crate::ui_action::Spells>()
        .catalog = benilla_formats::SpellCatalog::from_displays(
        [(
            HEAL,
            benilla_formats::SpellDisplay {
                name: format!("Heal{HEAL}"),
                start_recovery_category: 133,
                start_recovery_ms: 1500,
                ..Default::default()
            },
        )]
        .into(),
    );
    run(&mut app, "ClearTarget()");
    casting(&app, Some(300.0));
    run(&mut app, "CastSpellByName('Heal2050')");
    run(&mut app, "TargetUnit('0x0000000000000004')");
    let _ = rx.try_iter().count();
    casting(&app, None);
    run(&mut app, "");
    run(&mut app, "");
    let sent: Vec<_> = rx.try_iter().collect();
    assert!(
        sent.iter()
            .any(|c| matches!(c, ClientCommand::CastSpell { spell_id: HEAL, .. })),
        "the cast is released: {sent:?}"
    );
    assert!(
        !sent
            .iter()
            .any(|c| matches!(c, ClientCommand::SetSelection { .. })),
        "and the selection is not touched: {sent:?}"
    );
    assert_eq!(
        app.world().resource::<crate::target::Selection>().guid,
        Some(4)
    );
}

#[test]
fn non_gcd_category_replacement_is_opt_in_and_cancellation_clears_both_lanes() {
    let (mut app, rx) = fixture();
    with_non_gcd(&mut app);
    casting(&app, Some(3000.0));
    run(
        &mut app,
        "QueueSpellByName('Spell5002');QueueSpellByName('Spell5003');QueueSpellByName('Heal2050')",
    );
    assert_eq!(
        app.world()
            .non_send_resource::<UiScript>()
            .lua()
            .app_data_ref::<State>()
            .unwrap()
            .non_gcd
            .len(),
        2
    );
    clear(app.world().non_send_resource::<UiScript>());
    run(&mut app, "SetCVar('NP_ReplaceMatchingNonGcdCategory',1);QueueSpellByName('Spell5002');QueueSpellByName('Spell5003');QueueSpellByName('Heal2050')");
    let script = app.world().non_send_resource::<UiScript>();
    let state = script.lua().app_data_ref::<State>().unwrap();
    assert_eq!(state.non_gcd.len(), 1);
    assert_eq!(state.non_gcd[0].spell, 5003);
    drop(state);
    casting(&app, None);
    // A cast in flight, which `SpellStopCasting` reads through the host and stops.
    app.world_mut()
        .resource_mut::<crate::spell::PendingCast>()
        .push(OTHER, None, Instant::now());
    run(&mut app, "SpellStopCasting()");
    assert_eq!(cast_packets(&rx), Vec::<u32>::new());
    let script = app.world().non_send_resource::<UiScript>();
    let state = script.lua().app_data_ref::<State>().unwrap();
    assert!(state.non_gcd.is_empty() && state.queued.is_none());
}

#[test]
fn forced_queue_waits_outside_window_and_a_noqueue_attempt_does_not_replace_it() {
    let (mut app, rx) = fixture();
    casting(&app, Some(10000.0));
    app.world_mut()
        .resource_mut::<crate::spell::PendingCast>()
        .push(OTHER, None, Instant::now());
    run(
        &mut app,
        "QueueSpellByName('Heal2050');CastSpellByNameNoQueue('Heal2052',1)",
    );
    assert!(
        cast_packets(&rx).is_empty(),
        "no-queue cast is still validated against the active cast"
    );
    let script = app.world().non_send_resource::<UiScript>();
    script
        .run("assert(#rows==1 and rows[1][1]==2 and rows[1][2]==2050)")
        .unwrap();
    assert_eq!(
        script
            .lua()
            .app_data_ref::<State>()
            .unwrap()
            .queued
            .as_ref()
            .unwrap()
            .spell,
        HEAL
    );
    // A forced request survives a long cast, even if its server start arrived after the press.
    app.world_mut()
        .non_send_resource_mut::<UiScript>()
        .tick(8.0);
    run(&mut app, "");
    assert!(cast_packets(&rx).is_empty());
    casting(&app, None);
    app.insert_resource(crate::spell::PendingCast::default());
    run(&mut app, "");
    assert_eq!(cast_packets(&rx), vec![HEAL]);
    app.world()
        .non_send_resource::<UiScript>()
        .run("assert(#rows==2 and rows[2][1]==3)")
        .unwrap();
    run(&mut app, "");
    assert!(
        cast_packets(&rx).is_empty(),
        "a popped request is sent only once"
    );
}

#[test]
fn two_forced_calls_in_one_macro_send_one_and_queue_one() {
    let (mut app, rx) = fixture();
    run(
        &mut app,
        "QueueSpellByName('Heal2050');QueueSpellByName('Heal2050')",
    );
    assert_eq!(cast_packets(&rx), vec![HEAL]);
    app.world()
        .non_send_resource::<UiScript>()
        .run("assert(#rows==1 and rows[1][1]==2)")
        .unwrap();
    run(&mut app, "QueueSpellByName('Heal2052')");
    app.world()
        .non_send_resource::<UiScript>()
        .run("assert(#rows==2 and rows[2][1]==2 and rows[2][2]==2052)")
        .unwrap();
}

#[test]
fn a_queued_self_cast_survives_an_unrelated_selection_leaving_the_stream() {
    let (mut app, rx) = fixture();
    app.world_mut()
        .resource_mut::<crate::target::Selection>()
        .guid = Some(0xdead);
    casting(&app, Some(300.0));
    run(&mut app, "CastSpellByName('Heal2050',1)");
    assert!(cast_packets(&rx).is_empty());
    casting(&app, None);
    run(&mut app, "");
    assert_eq!(cast_packets(&rx), vec![HEAL]);
    assert_eq!(
        app.world().resource::<crate::target::Selection>().guid,
        Some(0xdead)
    );
}

#[test]
fn cancellation_precedes_release_and_the_queue_is_per_vm() {
    let (mut app, rx) = fixture();
    casting(&app, Some(3000.0));
    run(&mut app, "QueueSpellByName('Heal2050')");
    assert_eq!(
        cast_packets(&rx),
        Vec::<u32>::new(),
        "the cast is queued before cancellation"
    );
    casting(&app, None);
    // A cast in flight, which `SpellStopCasting` reads through the host and stops.
    app.world_mut()
        .resource_mut::<crate::spell::PendingCast>()
        .push(OTHER, None, Instant::now());
    run(&mut app, "assert(SpellStopCasting()==1)");
    assert_eq!(
        cast_packets(&rx),
        Vec::<u32>::new(),
        "cancellation wins over release"
    );
    app.world()
        .non_send_resource::<UiScript>()
        .run("assert(#rows==2 and rows[2][1]==3)")
        .unwrap();
    casting(&app, Some(3000.0));
    run(&mut app, "QueueSpellByName('Heal2050')");
    let new_vm = UiScript::new().unwrap();
    benilla_pfui::install(&new_vm).unwrap();
    app.world_mut().insert_non_send_resource(new_vm);
    run(&mut app, "");
    assert!(cast_packets(&rx).is_empty());
}

/// A five-second channel ticking each second, begun at 0, with the clock at `now` ms.
fn channeling(now: f64) -> (App, crossbeam_channel::Receiver<crate::net::ClientCommand>) {
    let (mut app, rx) = fixture();
    with_non_gcd(&mut app);
    app.world_mut()
        .resource_mut::<crate::ui_action::Spells>()
        .catalog = benilla_formats::SpellCatalog::from_displays(
        [(HEAL, 0), (OTHER, 1000)]
            .map(|(id, tick)| {
                let spell = benilla_formats::SpellDisplay {
                    name: format!("Heal{id}"),
                    start_recovery_category: 133,
                    implicit_target_a1: 1,
                    effect_amplitude: [tick, 0, 0],
                    ..Default::default()
                };
                (id, spell)
            })
            .into(),
    );
    casting(&app, Some(5000.0));
    {
        let lua = app.world().non_send_resource::<UiScript>().lua().clone();
        let mut cast = benilla_ui::script::pfui_host::casts::player_cast(&lua).unwrap();
        cast.channel = true;
        benilla_ui::script::pfui_host::casts::set_casts(&lua, [(ME, cast)]);
    }
    advance(&mut app, now);
    (app, rx)
}

fn advance(app: &mut App, ms: f64) {
    app.world_mut()
        .non_send_resource_mut::<UiScript>()
        .tick((ms / 1000.0) as f32);
    run(app, "");
    run(app, "");
}

#[test]
fn a_channel_told_to_stop_takes_a_press_and_ends_at_its_next_tick() {
    let (mut app, rx) = channeling(1300.0);
    run(
        &mut app,
        "SetCVar('NP_MinBufferTimeMs',55);ChannelStopCastingNextTick();CastSpellByName('Heal2050')",
    );
    advance(&mut app, 100.0);
    advance(&mut app, 100.0);
    assert!(cast_packets(&rx).is_empty(), "the next tick is 500 ms away");
    advance(&mut app, 470.0);
    advance(&mut app, 80.0);
    assert_eq!(
        cast_packets(&rx),
        [HEAL],
        "released into the channel at the tick"
    );
}

#[test]
fn a_running_channel_far_from_its_end_drops_a_press_unless_it_may_interrupt() {
    for (setting, sent) in [(0, vec![]), (1, vec![HEAL])] {
        let (mut app, rx) = channeling(1300.0);
        run(
            &mut app,
            &format!(
                "SetCVar('NP_InterruptChannelsOutsideQueueWindow',{setting});\
                 CastSpellByName('Heal2050')"
            ),
        );
        assert_eq!(cast_packets(&rx), sent, "setting {setting}");
        advance(&mut app, 100.0);
        assert!(cast_packets(&rx).is_empty(), "nothing waits");
    }
}

#[test]
fn the_same_spell_pressed_twice_ends_a_channel_early_when_asked_to() {
    for (setting, sent) in [(0, vec![]), (1, vec![HEAL])] {
        let (mut app, rx) = channeling(1300.0);
        run(
            &mut app,
            &format!(
                "SetCVar('NP_MinBufferTimeMs',55);\
                 SetCVar('NP_DoubleCastToEndChannelEarly',{setting});CastSpellByName('Heal2050')"
            ),
        );
        advance(&mut app, 100.0);
        run(&mut app, "CastSpellByName('Heal2050')");
        assert!(cast_packets(&rx).is_empty(), "setting {setting}");
        for ms in [100.0, 470.0, 80.0, 80.0] {
            advance(&mut app, ms);
        }
        assert_eq!(cast_packets(&rx), sent, "setting {setting}");
    }
}

#[test]
fn an_instant_the_server_still_owes_an_answer_is_not_sent_again() {
    for (setting, sent) in [(1, vec![HEAL]), (0, vec![HEAL, HEAL])] {
        let (mut app, rx) = fixture();
        run(
            &mut app,
            &format!("SetCVar('NP_SpamProtectionEnabled',{setting})"),
        );
        for _ in 0..2 {
            run(&mut app, "CastSpellByNameNoQueue('Heal2050')");
            app.insert_resource(crate::spell::PendingCast::default());
            app.insert_resource(crate::spell::Cooldowns::default());
        }
        assert_eq!(cast_packets(&rx), sent, "setting {setting}");
        advance(&mut app, 600.0);
        run(&mut app, "CastSpellByNameNoQueue('Heal2050')");
        assert_eq!(cast_packets(&rx), [HEAL], "half a second on it goes again");
    }
}

/// A press the GCD or a cast still holds, and no queue takes, sends nothing and says nothing: no
/// refusal for the red line, no `SPELL_CAST_EVENT`.
#[test]
fn a_press_held_by_the_gcd_or_a_cast_is_dropped_in_silence() {
    for (settings, press) in [
        ("", "CastSpellByName('Heal2050')"),
        ("", "CastSpellByNameNoQueue('Heal2050')"),
        (
            "SetCVar('NP_SpellQueueWindowMs',5000);SetCVar('NP_QueueInstantSpells',0)",
            "CastSpellByName('Heal2050')",
        ),
    ] {
        for bar in [false, true] {
            let (mut app, rx) = fixture();
            run(
                &mut app,
                &format!("SetCVar('NP_SpamProtectionEnabled',0);{settings}"),
            );
            if bar {
                casting(&app, Some(3000.0));
            } else {
                run(&mut app, "CastSpellByName('Heal2052')");
                assert_eq!(cast_packets(&rx), [OTHER], "the GCD runs");
                app.insert_resource(crate::spell::PendingCast::default());
            }
            run(
                &mut app,
                &format!(
                    "listener:RegisterEvent('SPELL_CAST_EVENT');\
                     listener:RegisterEvent('SPELL_FAILED_SELF');{press};{press}"
                ),
            );
            assert!(cast_packets(&rx).is_empty(), "{settings} {press} {bar}");
            let refusals = app
                .world()
                .resource::<crate::ui_cast::CastReports>()
                .pfui_refusals(HEAL);
            assert_eq!(refusals, 0, "{settings} {press} {bar}");
            app.world()
                .non_send_resource::<UiScript>()
                .run("assert(#rows==0)")
                .unwrap();
        }
    }
}

/// A cast sent and not started yet is timed from its send, so a second press right after a long
/// cast's first is outside the window.
#[test]
fn a_sent_cast_holds_the_window_by_its_own_cast_time() {
    for (cast_ms, queued) in [(3000.0, false), (300.0, true)] {
        let (mut app, rx) = fixture();
        run(&mut app, "CastSpellByName('Heal2052')");
        assert_eq!(cast_packets(&rx), [OTHER]);
        app.insert_resource(crate::spell::Cooldowns::default());
        let script = app.world().non_send_resource::<UiScript>();
        script
            .lua()
            .app_data_mut::<State>()
            .unwrap()
            .casts
            .get_mut(&OTHER)
            .unwrap()
            .cast_ms = cast_ms;
        run(&mut app, "CastSpellByName('Heal2050')");
        assert!(cast_packets(&rx).is_empty());
        let script = app.world().non_send_resource::<UiScript>();
        let waits = script
            .lua()
            .app_data_ref::<State>()
            .unwrap()
            .queued
            .is_some();
        assert_eq!(waits, queued, "{cast_ms}");
    }
}

#[test]
fn the_buffer_grows_on_refusals_and_keeps_to_its_most() {
    let mut buffer = Buffer::default();
    buffer.follow(55.0);
    assert_eq!(buffer.ms(), 55.0);
    buffer.refused(100.0, 30.0);
    assert!(buffer.ms() > 55.0);
    for n in 1..40 {
        buffer.refused(100.0 + f64::from(n) * 6.0, 30.0);
    }
    assert_eq!(buffer.ms(), 85.0);
}
