//! The extension's tokens (a guid string, `nameplateN`, `markN`) read the unit with the host lent,
//! as a plate's update reads it in play.

use crate::pfui::test_support::{self, ME};
use benilla_ui::script::{
    pfui_host::{self, units},
    UiScript, UnitGuids, UnitState,
};
use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;

const MOB: u64 = 0x64;

#[test]
fn a_guid_token_reads_its_unit_with_the_host_lent() {
    let (mut app, _rx) = test_support::fixture();
    let world = app.world_mut();
    let mob = world
        .spawn((
            crate::net::Guid(MOB),
            crate::net::ObjectStore(benilla_protocol::ObjectFields::from_pairs(&[
                (2, 0x9),
                (22, 50),
                (28, 120),
                (34, 9),
            ])),
        ))
        .id();
    world
        .resource_mut::<crate::net::GuidIndex>()
        .0
        .insert(MOB, mob);
    let state = UnitState {
        guid: MOB,
        exists: true,
        has_object: true,
        level: 9,
        health: 50,
        max_health: 120,
        ..Default::default()
    };
    units::set_unit_states(
        world.non_send_resource::<UiScript>().lua(),
        [(MOB, state, ME)],
    );
    // Neither selected nor interacted with: the token takes the alias path, not `target`/`npc`.
    test_support::run(
        &mut app,
        r#"
        local t = '0x0000000000000064'
        assert(UnitExists(t) == 1, 'exists')
        assert(UnitLevel(t) == 9, 'level ' .. tostring(UnitLevel(t)))
        assert(UnitHealthMax(t) == 120, 'max ' .. tostring(UnitHealthMax(t)))
        assert(UnitIsUnit(t, t) == 1, 'same')
        assert(UnitIsUnit(t, 'mouseover') == nil, 'mouseover is not the mob')
    "#,
    );
}

const MEMBER: u64 = 0x9;
const PET: u64 = 0xf140_0000_0000_0005;

/// A party of us and one member 30 yards away with a pet, the group in the app alone: the VM's
/// token table is empty, as it is in play until the seat.
fn party() -> App {
    let (mut app, _rx) = test_support::fixture();
    let world = app.world_mut();
    world.insert_resource(benilla_world::world_map::CurrentMap(0));
    let mut player = crate::player::Player::default();
    player.pos = Vec3::ZERO;
    world.insert_resource(player);
    let me = world.resource::<crate::net::GuidIndex>().0[&ME];
    world.entity_mut(me).insert(crate::net::ObjectStore(
        benilla_protocol::ObjectFields::from_pairs(&[(2, 0x19), (22, 100), (28, 100)]),
    ));
    for (guid, x, pairs) in [
        (
            MEMBER,
            30.0,
            vec![
                (2, 0x19),
                (8, PET as u32),
                (9, (PET >> 32) as u32),
                (22, 80),
                (28, 80),
            ],
        ),
        (PET, 31.0, vec![(2, 0x9), (22, 40), (28, 40)]),
    ] {
        let at = Transform::from_translation(benilla_assets::coords::wow_to_bevy([x, 0.0, 0.0]));
        let entity = world
            .spawn((
                crate::net::Guid(guid),
                crate::net::ObjectStore(benilla_protocol::ObjectFields::from_pairs(&pairs)),
                at,
                GlobalTransform::from(at),
            ))
            .id();
        world
            .resource_mut::<crate::net::GuidIndex>()
            .0
            .insert(guid, entity);
    }
    world
        .resource_mut::<crate::ui_party::GroupState>()
        .apply_list(
            0,
            0,
            vec![benilla_protocol::messages::GroupMemberEntry {
                name: "Alice".into(),
                guid: MEMBER,
                status: 1,
                flags: 0,
            }],
            ME,
            None,
            Some(ME),
        );
    let mut script = world.non_send_resource_mut::<UiScript>();
    script.set_unit_guids(&UnitGuids::default());
    let state = |guid, is_player| UnitState {
        guid,
        exists: true,
        has_object: true,
        is_player,
        health: 80,
        max_health: 80,
        ..Default::default()
    };
    units::set_unit_states(
        script.lua(),
        [
            (ME, state(ME, true), MEMBER),
            (MEMBER, state(MEMBER, true), 0),
            (PET, state(PET, false), 0),
        ],
    );
    app
}

/// A unit event goes out for every token naming its unit as it is raised, in the 3.80.2 client's
/// order, the group's off the app's roster and `mouseover` never: raised by a feed that holds the
/// VM with no host lent, it waits for one.
#[test]
fn a_unit_event_names_the_units_tokens_off_the_world() {
    let mut app = party();
    let world = app.world_mut();
    let member = world.resource::<crate::net::GuidIndex>().0[&MEMBER];
    *world.resource_mut::<crate::target::Selection>() = crate::target::Selection {
        guid: Some(MEMBER),
        target: Some(member),
        ..Default::default()
    };
    test_support::run(
        &mut app,
        r#"
        SEEN = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("INCOMING_RESURRECT_CHANGED")
        f:SetScript("OnEvent", function() table.insert(SEEN, arg1) end)
        FocusUnit("party1")
    "#,
    );
    {
        let script = app.world().non_send_resource::<UiScript>();
        pfui_host::hold_unhosted_raises(script.lua());
        for unit in [MEMBER, PET, ME] {
            pfui_host::fire_unit_event(script.lua(), "INCOMING_RESURRECT_CHANGED", unit, vec![]);
        }
        script
            .run("assert(SEEN[1] == nil, 'raised with no host')")
            .unwrap();
    }
    crate::script_calls::with_hosted_vm(app.world_mut(), |script| {
        let script = script.expect("a VM");
        pfui_host::raise_held(script.lua());
        script
            .run(
                r#"
            local got = table.concat(SEEN, " ")
            assert(got == "party1 target focus partypet1 player", got)
        "#,
            )
            .unwrap();
    });
}

/// The seat puts the app's group in the VM's token table, which the layer's group rule reads:
/// range to a member is measured, and a focused member stays while out of view.
#[test]
fn the_layers_group_rule_follows_the_apps_roster() {
    let mut app = party();
    app.world_mut().run_system_once(super::seat_tokens).unwrap();
    test_support::run(
        &mut app,
        r#"
        local inRange, checked = UnitInRange("party1")
        assert(checked, "a member is checked")
        assert(inRange, "30 yards is in range")
        local d, ok = UnitDistanceSquared("party1")
        assert(ok and d == 900, tostring(d))
        d, ok = UnitDistanceSquared("partypet1")
        assert(ok and d == 961, tostring(d))
        FocusUnit("party1")
    "#,
    );
    let script = app.world().non_send_resource::<UiScript>();
    units::set_unit_states(script.lua(), []);
    script
        .run("assert(UnitGUID('focus') == '0x0000000000000009', tostring(UnitGUID('focus')))")
        .unwrap();
}
