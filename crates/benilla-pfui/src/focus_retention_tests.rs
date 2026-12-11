use benilla_ui::script::{pfui_host::units, UiScript, UnitGuids, UnitState};

fn vm(memory: &units::FocusMemory) -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    units::retain_focus(script.lua(), memory.clone());
    crate::install(&script).unwrap();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        ..Default::default()
    });
    script.set_unit("player", Some(player()));
    script
}

fn player() -> UnitState {
    UnitState {
        guid: 3,
        exists: true,
        name: Some("Tester".into()),
        health: 42,
        ..Default::default()
    }
}

#[test]
fn focus_survives_vm_replacement_and_announces_restore_after_a_live_snapshot() {
    let memory = units::FocusMemory::default();
    let first = vm(&memory);
    first
        .run("FocusUnit('player');assert(UnitGUID('focus')==UnitGUID('player'))")
        .unwrap();
    drop(first);
    let second = vm(&memory);
    second.run("focusChanges=0;f=CreateFrame('Frame');f:RegisterEvent('PLAYER_FOCUS_CHANGED');f:SetScript('OnEvent',function() focusChanges=focusChanges+1;if UnitGUID('focus') then assert(UnitName('focus')=='Tester' and UnitHealth('focus')==42) end end)").unwrap();
    units::set_unit_states(second.lua(), []);
    units::announce_restored_focus(second.lua());
    second
        .run("assert(focusChanges==0 and UnitGUID('focus')=='0x0000000000000003')")
        .unwrap();
    units::set_unit_states(second.lua(), [(3, player(), 0)]);
    units::set_unit_states(second.lua(), [(3, player(), 0)]);
    second.run("assert(focusChanges==0)").unwrap();
    units::announce_restored_focus(second.lua());
    units::announce_restored_focus(second.lua());
    second
        .run("assert(focusChanges==1 and UnitExists('focus'))")
        .unwrap();
    second.run("ClearFocus()").unwrap();
    let third = vm(&memory);
    third.run("assert(UnitGUID('focus')==nil)").unwrap();
}

#[test]
fn session_reset_and_independent_sessions_do_not_inherit_focus() {
    let memory = units::FocusMemory::default();
    let first = vm(&memory);
    first.run("FocusUnit('player')").unwrap();
    vm(&units::FocusMemory::default())
        .run("assert(UnitGUID('focus')==nil)")
        .unwrap();
    memory.clear();
    units::clear_focus(first.lua());
    first.run("assert(UnitGUID('focus')==nil)").unwrap();
    vm(&memory).run("assert(UnitGUID('focus')==nil)").unwrap();
    UiScript::new()
        .unwrap()
        .run("assert(FocusUnit==nil)")
        .unwrap();
}

fn creature(guid: u64, dead: bool, flags: u32, player_reaction: u8) -> UnitState {
    UnitState {
        guid,
        exists: true,
        has_object: true,
        dead,
        flags,
        player_reaction,
        health: if dead { 0 } else { 10 },
        ..Default::default()
    }
}

/// `unit/Focus.cpp`'s watch: the focus drops when its unit leaves view (a group member or pet
/// stays), when it dies while not friendly, or when it turns unselectable; a unit already dead
/// when focused stays.
#[test]
fn the_focus_drops_by_classicapis_rules() {
    let memory = units::FocusMemory::default();
    let mut script = vm(&memory);
    script.set_unit_guids(&UnitGuids {
        player: 3,
        party: [7, 0, 0, 0],
        ..Default::default()
    });
    script
        .run("changes=0;f=CreateFrame('Frame');f:RegisterEvent('PLAYER_FOCUS_CHANGED');f:SetScript('OnEvent',function() changes=changes+1 end)")
        .unwrap();
    let focus = |script: &UiScript, guid: &str| {
        script.run(&format!("FocusUnit('{guid}')")).unwrap();
    };
    let focused =
        |script: &UiScript| -> Option<String> { script.eval("return UnitGUID('focus')").unwrap() };
    // A hostile creature dies: dropped.
    units::set_unit_states(script.lua(), [(5, creature(5, false, 0, 2), 0)]);
    focus(&script, "0x0000000000000005");
    units::set_unit_states(script.lua(), [(5, creature(5, false, 0, 2), 0)]);
    assert!(focused(&script).is_some());
    units::set_unit_states(script.lua(), [(5, creature(5, true, 0, 2), 0)]);
    assert_eq!(focused(&script), None);
    // A friendly one dies: kept; then it turns unselectable: dropped.
    units::set_unit_states(script.lua(), [(6, creature(6, false, 0, 5), 0)]);
    focus(&script, "0x0000000000000006");
    units::set_unit_states(script.lua(), [(6, creature(6, false, 0, 5), 0)]);
    units::set_unit_states(script.lua(), [(6, creature(6, true, 0, 5), 0)]);
    assert!(focused(&script).is_some());
    units::set_unit_states(script.lua(), [(6, creature(6, true, 0x0200_0000, 5), 0)]);
    assert_eq!(focused(&script), None);
    // Focused while already dead: kept.
    units::set_unit_states(script.lua(), [(8, creature(8, true, 0, 2), 0)]);
    focus(&script, "0x0000000000000008");
    units::set_unit_states(script.lua(), [(8, creature(8, true, 0, 2), 0)]);
    assert!(focused(&script).is_some());
    // Out of view: a stranger drops, a party member stays.
    units::set_unit_states(script.lua(), []);
    assert_eq!(focused(&script), None);
    units::set_unit_states(script.lua(), [(7, creature(7, false, 0, 5), 0)]);
    focus(&script, "0x0000000000000007");
    units::set_unit_states(script.lua(), []);
    assert!(focused(&script).is_some());
    let changes: i64 = script.eval("return changes").unwrap();
    assert_eq!(changes, 7, "four focuses, three drops");
}
