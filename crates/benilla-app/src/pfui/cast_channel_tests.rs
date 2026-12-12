//! Real registered packet handlers followed by the addon-visible channel query/event stream.

use super::*;
use benilla_ui::script::{pfui_host::units, UnitGuids, UnitState};
use bevy::ecs::system::RunSystemOnce;

const REMOTE: u64 = 99;
const CHANNEL: u32 = 740;
const REPLACEMENT: u32 = 741;

fn fixture(data: &std::path::Path) -> (App, Entity) {
    let (mut app, _) = crate::pfui::test_support::fixture();
    let mut chain = benilla_formats::open_chain(data).unwrap();
    let mut spells = app.world_mut().resource_mut::<crate::ui_action::Spells>();
    spells.durations = benilla_formats::load_spell_durations(&mut chain).unwrap();
    spells.catalog = benilla_formats::SpellCatalog::from_displays(
        [CHANNEL, REPLACEMENT]
            .map(|id| {
                (
                    id,
                    benilla_formats::SpellDisplay {
                        name: format!("Channel{id}"),
                        attributes_ex: 4,
                        duration_index: 1,
                        ..Default::default()
                    },
                )
            })
            .into(),
    );
    let entity = app
        .world_mut()
        .spawn((crate::net::Guid(REMOTE), store(0)))
        .id();
    app.world_mut()
        .resource_mut::<crate::net::GuidIndex>()
        .0
        .insert(REMOTE, entity);
    let mut script = app.world_mut().non_send_resource_mut::<UiScript>();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: REMOTE,
        ..Default::default()
    });
    let unit = UnitState {
        guid: REMOTE,
        exists: true,
        has_object: true,
        ..Default::default()
    };
    script.set_unit("target", Some(unit.clone()));
    units::set_unit_states(script.lua(), [(REMOTE, unit, 0)]);
    script.set_screen_size(1024., 768.);
    let ui_now = script.now();
    script
        .run("WorldFrame=CreateFrame('WorldFrame','WorldFrame'); WorldFrame:SetAllPoints()")
        .unwrap();
    script.sync_nameplates(
        benilla_ui::script::PlateGeometry {
            width: 128.,
            height: 32.,
            bar_off_x: 4.,
            bar_off_y: 4.,
            bar_width: 103.,
            bar_height: 9.,
            level_off_x: 12.,
            level_off_y: 9.,
            skull_size: 13.,
            raid_size: 26.,
            name_height: 13.,
            level_height: 11.,
            shadow_offset: 1.,
        },
        &[benilla_ui::script::PlateState {
            key: REMOTE,
            top_centre: (500., 400.),
            health: 40.,
            max_health: 50.,
            bar_colour: [1., 0., 0.],
            name: "Remote".into(),
            level: Some(20),
            skull: false,
            level_colour: [1., 1., 0.],
            raid_icon: None,
            alpha: 255,
            lit: false,
            hovered: false,
        }],
    );
    script
        .run(
            r#"
        FocusUnit('target')
        channelEvents={}
        plateStarts=0; plateStops=0
        for _, e in ipairs({'UNIT_SPELLCAST_START','UNIT_SPELLCAST_STOP',
            'UNIT_SPELLCAST_SUCCEEDED','UNIT_SPELLCAST_INTERRUPTED',
            'UNIT_SPELLCAST_CHANNEL_START','UNIT_SPELLCAST_CHANNEL_STOP'}) do
            listener:RegisterEvent(e)
        end
        listener:HookScript('OnEvent', function()
            if arg1=='nameplate1' and event=='UNIT_SPELLCAST_CHANNEL_START' then
                plateStarts=plateStarts+1
                assert(C_Spell.UnitChannelInfo(arg1))
            elseif arg1=='nameplate1' and event=='UNIT_SPELLCAST_CHANNEL_STOP' then
                plateStops=plateStops+1
                assert(select(8, C_Spell.UnitChannelInfo(arg1)) ~= arg3)
            end
            if arg1=='target' or arg1=='focus' then
                table.insert(channelEvents,{event,arg1,arg2,arg3,C_Spell.UnitChannelInfo(arg1)})
            end
        end)
    "#,
        )
        .unwrap();
    app.insert_resource(crate::ui_script::UiClock {
        anchor: bevy::platform::time::Instant::now(),
        ui_now,
    });
    (app, entity)
}

fn store(spell: u32) -> crate::net::ObjectStore {
    crate::net::ObjectStore(benilla_protocol::ObjectFields::from_pairs(&[
        (144, spell),
        (34, 20),
    ]))
}

fn run(app: &App, lua: &str) {
    app.world()
        .non_send_resource::<UiScript>()
        .run(lua)
        .unwrap();
}

/// `lua` with the field-channel family lent, so `UnitChannelInfo`'s live read answers.
fn hosted(app: &mut App, lua: &str) {
    use bevy::ecs::system::SystemState;
    struct Reader<'a, 'w, 's>(&'a mut super::FieldChannelLive<'w, 's>);
    impl benilla_ui::script::LiveReader for Reader<'_, '_, '_> {
        fn read_live(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
            use crate::script_calls::live::LiveFamily;
            self.0.answer(ask)
        }
    }
    let world = app.world_mut();
    let mut state = SystemState::<super::FieldChannelLive>::new(world);
    let mut script = world.remove_non_send_resource::<UiScript>().expect("a VM");
    {
        let mut family = state.get_mut(world);
        script.reading(&mut Reader(&mut family), |script| script.run(lua).unwrap());
    }
    world.insert_non_send_resource(script);
}

fn feed(app: &mut App) {
    app.world_mut().run_system_once(super::feed).unwrap();
}

fn packet(app: &mut App, event: SessionEvent) {
    crate::net::handlers::dispatch(app.world_mut(), vec![event]);
    feed(app);
}

/// `SMSG_SPELL_START` from the remote caster, with the engine's mid-cast mark a nonzero cast
/// time sets (`Casting`, inserted by the spell's own handler in play).
fn start(app: &mut App, spell: u32, cast_time_ms: u32) {
    crate::net::handlers::dispatch(
        app.world_mut(),
        vec![SessionEvent::SpellStart {
            caster: REMOTE,
            spell_id: spell,
            cast_time_ms,
            target: Some(3),
            cast_flags: 0,
            ammo_display_id: None,
        }],
    );
    if cast_time_ms > 0 {
        if let Some(entity) = app
            .world()
            .resource::<crate::net::GuidIndex>()
            .0
            .get(&REMOTE)
            .copied()
        {
            app.world_mut()
                .entity_mut(entity)
                .insert(crate::creature_anim::Casting {
                    spell_id: spell,
                    until: None,
                });
        }
    }
    feed(app);
}

/// `SMSG_SPELL_GO`, which also clears the caster's mid-cast mark.
fn go(app: &mut App, spell: u32) {
    if let Some(entity) = app
        .world()
        .resource::<crate::net::GuidIndex>()
        .0
        .get(&REMOTE)
        .copied()
    {
        if let Ok(mut e) = app.world_mut().get_entity_mut(entity) {
            e.remove::<crate::creature_anim::Casting>();
        }
    }
    packet(
        app,
        SessionEvent::SpellGo {
            caster: REMOTE,
            spell_id: spell,
            cast_flags: 0,
            hits: vec![3],
            misses: vec![],
            target: Some(3),
            go_target: Some(3),
            target_mask: 0,
            source: None,
            dest: None,
            ammo_display_id: None,
            item_caster: None,
            unit_caster: REMOTE,
        },
    );
}

/// ClassicAPI's remote instant channel (`HandleSpellStart`, `PollRemoteChannels`): it starts at
/// its `SMSG_SPELL_START`, stands while the caster's field has not shown it yet, and ends when the
/// field, once it showed it, leaves it; every event carries one castGUID with the spell in field 6.
#[test]
fn remote_channel_starts_at_its_packet_and_ends_when_its_confirmed_field_leaves() {
    let data = benilla_formats::wow_data_or_skip!();
    let (mut app, entity) = fixture(&data);
    start(&mut app, CHANNEL, 0);
    feed(&mut app);
    run(
        &app,
        r#"
        assert(table.getn(channelEvents)==2 and plateStarts==1)
        assert(channelEvents[1][1]=='UNIT_SPELLCAST_CHANNEL_START')
        assert(C_Spell.UnitChannelInfo('target')=='Channel740')
        observedID=channelEvents[1][3]
        assert(string.find(observedID, '^Cast%-3%-0%-0%-0%-740%-'), observedID)
    "#,
    );
    go(&mut app, CHANNEL);
    run(
        &app,
        r#"
        assert(table.getn(channelEvents)==4)
        assert(channelEvents[3][1]=='UNIT_SPELLCAST_SUCCEEDED' and channelEvents[3][3]==observedID)
        assert(C_Spell.UnitChannelInfo('target')=='Channel740')
    "#,
    );
    app.world_mut().entity_mut(entity).insert(store(CHANNEL));
    feed(&mut app);
    run(
        &app,
        r#"
        assert(C_Spell.UnitCastingInfo('target')==nil)
        assert(C_Spell.UnitChannelInfo('target')=='Channel740')
        assert(C_Spell.UnitChannelInfo('focus')=='Channel740')
        assert(C_Spell.UnitChannelInfo('nameplate1')=='Channel740' and plateStarts==1)
        assert(C_Spell.UnitChannelInfo('0x0000000000000063')=='Channel740')
        assert(table.getn(channelEvents)==4)
        startMS=select(4,C_Spell.UnitChannelInfo('target'))
        endMS=select(5,C_Spell.UnitChannelInfo('target'))
        assert(endMS>startMS)
    "#,
    );
    // An unrelated instant START carries no evidence that the running channel ended.
    start(&mut app, 999, 0);
    run(
        &app,
        "assert(C_Spell.UnitChannelInfo('target')=='Channel740' and table.getn(channelEvents)==4)",
    );
    app.world_mut().entity_mut(entity).insert(store(0));
    feed(&mut app);
    run(
        &app,
        r#"
        assert(C_Spell.UnitChannelInfo('target')==nil and table.getn(channelEvents)==6)
        assert(plateStops==1)
        for i=5,6 do
            assert(channelEvents[i][1]=='UNIT_SPELLCAST_CHANNEL_STOP')
            assert(channelEvents[i][3]==observedID and channelEvents[i][5]==nil)
        end
        for _,row in ipairs(channelEvents) do assert(row[1]~='UNIT_SPELLCAST_INTERRUPTED') end
    "#,
    );
    let err = app
        .world()
        .non_send_resource::<UiScript>()
        .run("C_Spell.UnitChannelInfo({})")
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("Usage: C_Spell.UnitChannelInfo(\"unit\")"),
        "{err}"
    );
}

/// A remote cast cleared before its end with no SPELL_GO was cut short (`ClearCastingSpell`):
/// INTERRUPTED, then STOP.
#[test]
fn a_remote_cast_cleared_early_is_interrupted_then_stopped() {
    let data = benilla_formats::wow_data_or_skip!();
    let (mut app, entity) = fixture(&data);
    run(
        &app,
        "for _,e in ipairs({'UNIT_SPELLCAST_START','UNIT_SPELLCAST_INTERRUPTED','UNIT_SPELLCAST_STOP'}) do listener:RegisterEvent(e) end",
    );
    start(&mut app, REPLACEMENT, 3000);
    app.world_mut()
        .entity_mut(entity)
        .remove::<crate::creature_anim::Casting>();
    feed(&mut app);
    run(
        &app,
        r#"
        local got = {}
        for _,row in ipairs(channelEvents) do
            if row[2]=='target' then table.insert(got,row[1]) end
        end
        got = table.concat(got,' ')
        assert(got=='UNIT_SPELLCAST_START UNIT_SPELLCAST_INTERRUPTED UNIT_SPELLCAST_STOP', got)
    "#,
    );
}

#[test]
fn cast_prelude_transitions_to_a_channel_and_late_failures_cannot_end_a_replacement() {
    let data = benilla_formats::wow_data_or_skip!();
    let (mut app, entity) = fixture(&data);
    start(&mut app, CHANNEL, 500);
    run(
        &app,
        "assert(C_Spell.UnitCastingInfo('target')=='Channel740'); observedID=channelEvents[1][3]",
    );
    app.world_mut().entity_mut(entity).insert(store(CHANNEL));
    feed(&mut app);
    // `FindUnitChannel`: beside a regular cast, the field alone answers, with no times.
    hosted(
        &mut app,
        "assert(C_Spell.UnitChannelInfo('target')=='Channel740' and select(4,C_Spell.UnitChannelInfo('target'))==nil)",
    );
    go(&mut app, CHANNEL);
    // The cast phase ends with SUCCEEDED and STOP; the channel shows only through the field, with
    // no times and no CHANNEL_START (`HandleSpellStart`, `FindUnitChannel`).
    run(
        &app,
        r#"
        assert(C_Spell.UnitCastingInfo('target')==nil and C_Spell.UnitChannelInfo('target')==nil)
        local got = {}
        for i, row in ipairs(channelEvents) do
            assert(row[3]==observedID)
            if row[2]=='target' then table.insert(got, row[1]) end
        end
        got = table.concat(got, ' ')
        assert(got=='UNIT_SPELLCAST_START UNIT_SPELLCAST_SUCCEEDED UNIT_SPELLCAST_STOP', got)
    "#,
    );
    hosted(
        &mut app,
        "assert(C_Spell.UnitChannelInfo('target')=='Channel740' and select(4,C_Spell.UnitChannelInfo('target'))==nil)",
    );
    start(&mut app, REPLACEMENT, 0);
    app.world_mut()
        .entity_mut(entity)
        .insert(store(REPLACEMENT));
    feed(&mut app);
    packet(
        &mut app,
        SessionEvent::SpellFailedOther {
            caster: REMOTE,
            spell_id: CHANNEL,
        },
    );
    run(
        &app,
        "assert(C_Spell.UnitChannelInfo('target')=='Channel741', tostring(C_Spell.UnitChannelInfo('target')))",
    );
    app.world_mut().despawn(entity);
    feed(&mut app);
    run(
        &app,
        r#"
        assert(C_Spell.UnitChannelInfo('target')==nil)
        for _,row in ipairs(channelEvents) do assert(row[1]~='UNIT_SPELLCAST_INTERRUPTED') end
    "#,
    );
}

#[test]
fn unseen_channels_have_no_invented_timing_and_pending_observations_end_with_the_session() {
    let data = benilla_formats::wow_data_or_skip!();
    let (mut app, entity) = fixture(&data);
    app.world_mut().entity_mut(entity).insert(store(CHANNEL));
    feed(&mut app);
    go(&mut app, CHANNEL);
    run(&app, "assert(C_Spell.UnitChannelInfo('target')==nil)");
    // With the host lent, the field's channel shows, with nil times (`FindUnitChannel`).
    hosted(
        &mut app,
        r#"
        local name, _, _, startMS, endMS = C_Spell.UnitChannelInfo('target')
        assert(name=='Channel740' and startMS==nil and endMS==nil, tostring(name)..tostring(startMS))
        assert(UnitChannelDuration('target')==nil)
    "#,
    );
    app.world_mut().entity_mut(entity).insert(store(0));
    start(&mut app, CHANNEL, 0);
    packet(
        &mut app,
        SessionEvent::SpellFailedOther {
            caster: REMOTE,
            spell_id: CHANNEL,
        },
    );
    app.world_mut().entity_mut(entity).insert(store(CHANNEL));
    feed(&mut app);
    run(&app, "assert(C_Spell.UnitChannelInfo('target')==nil)");
    for event in [
        SessionEvent::LoggedOut,
        SessionEvent::Disconnected {
            reason: "test disconnect".into(),
            end: benilla_protocol::SessionEnd::Lost,
        },
    ] {
        let (mut app, _) = fixture(&data);
        start(&mut app, CHANNEL, 0);
        packet(&mut app, event);
        let replacement = app
            .world_mut()
            .spawn((crate::net::Guid(REMOTE), store(CHANNEL)));
        let replacement = replacement.id();
        app.world_mut()
            .resource_mut::<crate::net::GuidIndex>()
            .0
            .insert(REMOTE, replacement);
        feed(&mut app);
        run(&app, "assert(C_Spell.UnitChannelInfo('target')==nil)");
        assert!(app.world().resource::<State>().active.is_empty());
    }
}

/// The player's own cast (`SpellFailed_h`, `PollPlayer`, `OnPlayerSucceeded`): a failure of the
/// cast in flight reports why (INTERRUPTED for 0x23, FAILED for another reason), then its STOP; a
/// quiet failure takes a local castGUID and ends nothing; a channel's SUCCEEDED follows its
/// CHANNEL_START on the same castGUID.
#[test]
fn the_players_failures_and_channel_success_follow_the_dlls_order() {
    let data = benilla_formats::wow_data_or_skip!();
    let (mut app, _) = fixture(&data);
    const ME: u64 = 3;
    app.insert_resource(crate::net::SelfGuid(Some(ME)));
    let me = app.world_mut().spawn((crate::net::Guid(ME), store(0))).id();
    app.world_mut()
        .resource_mut::<crate::net::GuidIndex>()
        .0
        .insert(ME, me);
    run(
        &app,
        r#"
        mine={}
        local f=CreateFrame('Frame')
        for _,e in ipairs({'UNIT_SPELLCAST_START','UNIT_SPELLCAST_STOP','UNIT_SPELLCAST_SUCCEEDED',
            'UNIT_SPELLCAST_INTERRUPTED','UNIT_SPELLCAST_FAILED','UNIT_SPELLCAST_FAILED_QUIET',
            'UNIT_SPELLCAST_CHANNEL_START','UNIT_SPELLCAST_CHANNEL_STOP'}) do f:RegisterEvent(e) end
        f:SetScript('OnEvent', function()
            if arg1=='player' then table.insert(mine,{event,arg2}) end
        end)
        function seen()
            local t={}
            for _,row in ipairs(mine) do table.insert(t,row[1]) end
            mine={}
            return table.concat(t,' ')
        end
    "#,
    );
    let cast = |app: &mut App, reason: u8| {
        crate::net::handlers::dispatch(
            app.world_mut(),
            vec![SessionEvent::SpellStart {
                caster: ME,
                spell_id: REPLACEMENT,
                cast_time_ms: 2000,
                target: None,
                cast_flags: 0,
                ammo_display_id: None,
            }],
        );
        app.world_mut()
            .entity_mut(me)
            .insert(crate::creature_anim::Casting {
                spell_id: REPLACEMENT,
                until: None,
            });
        feed(app);
        packet(
            app,
            SessionEvent::CastResult {
                spell_id: REPLACEMENT,
                success: false,
                reason: Some(reason),
                arg: None,
            },
        );
        app.world_mut()
            .entity_mut(me)
            .remove::<crate::creature_anim::Casting>();
        feed(app);
    };
    cast(&mut app, 0x23);
    run(
        &app,
        "local s=seen(); assert(s=='UNIT_SPELLCAST_START UNIT_SPELLCAST_INTERRUPTED UNIT_SPELLCAST_STOP', s)",
    );
    cast(&mut app, 0x0c);
    run(
        &app,
        "local s=seen(); assert(s=='UNIT_SPELLCAST_START UNIT_SPELLCAST_FAILED UNIT_SPELLCAST_STOP', s)",
    );
    packet(
        &mut app,
        SessionEvent::CastResult {
            spell_id: REPLACEMENT,
            success: false,
            reason: Some(0x61),
            arg: None,
        },
    );
    run(
        &app,
        r#"local guid=mine[1] and mine[1][2]
        local s=seen(); assert(s=='UNIT_SPELLCAST_FAILED_QUIET', s)
        assert(string.find(guid,'^Cast%-2%-0%-0%-0%-741%-'), guid)"#,
    );
    packet(
        &mut app,
        SessionEvent::SpellGo {
            caster: ME,
            spell_id: CHANNEL,
            cast_flags: 0,
            hits: vec![],
            misses: vec![],
            target: None,
            go_target: None,
            target_mask: 0,
            source: None,
            dest: None,
            ammo_display_id: None,
            item_caster: None,
            unit_caster: ME,
        },
    );
    run(&app, "local s=seen(); assert(s=='', s)");
    app.world_mut()
        .resource_mut::<crate::spell::ActiveChannel>()
        .start(CHANNEL, 5000, Instant::now());
    packet(
        &mut app,
        SessionEvent::ChannelStart {
            spell_id: CHANNEL,
            duration_ms: 5000,
        },
    );
    run(
        &app,
        r#"assert(mine[1][2]==mine[2][2])
        local s=seen(); assert(s=='UNIT_SPELLCAST_CHANNEL_START UNIT_SPELLCAST_SUCCEEDED', s)"#,
    );
}
