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

/// `unit/TokenNames.cpp` and the name parse of `unit/TokenExtensions.cpp`: the name of the
/// player or a group member is a unit token, compared whole and without case; a stock token
/// comes first; any other string names nobody without a raise.
#[test]
fn a_group_members_name_is_a_unit_token() {
    let memory = units::FocusMemory::default();
    let mut script = vm(&memory);
    script.set_unit_guids(&UnitGuids {
        player: 3,
        party: [7, 0, 0, 0],
        held: std::collections::HashMap::from([(3, 0), (7, 0)]),
        ..Default::default()
    });
    script.set_unit(
        "party1",
        Some(UnitState {
            guid: 7,
            exists: true,
            has_object: true,
            name: Some("Feral".into()),
            health: 10,
            ..Default::default()
        }),
    );
    script
        .run(
            r#"
        assert(UnitGUID("Feral") == "0x0000000000000007", tostring(UnitGUID("Feral")))
        assert(UnitGUID("feral") == "0x0000000000000007")
        assert(UnitGUID("Tester") == "0x0000000000000003")
        assert(UnitName("FERAL") == "Feral", tostring(UnitName("FERAL")))
        assert(UnitExists("Feral"))
        assert(IsUnitToken("Feral") and IsUnitToken("party1"))
        -- A part of a name is no name, and neither is a name with a digit.
        assert(UnitGUID("Fer") == nil and UnitGUID("Feral1") == nil)
        assert(not IsUnitToken("Fer"))
        -- A string of neither grammar names nobody.
        assert(UnitExists("Nobody") == nil)
        assert(UnitName("Nobody") == nil)
        assert(pcall(UnitHealth, "Nobody"))
        -- A hop that leads nowhere is nobody too.
        assert(UnitGUID("Feral-target") == nil)
        assert(UnitGUID("Feral-pet") == nil)
    "#,
        )
        .unwrap();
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

/// `unit/TokenExtensions.cpp` extends the engine's resolver, so every stock binding that reads a
/// unit token takes the layer's: none raises `Unknown unit name`, an alias reads the focused
/// unit, `SetPortraitTexture` binds its face, and the verbs the host runs after the call are
/// handed the unit itself.
#[test]
fn the_stock_bindings_take_the_layer_tokens() {
    use benilla_ui::script::{QuadContent, ScriptCall, SelectionRequest};
    let memory = units::FocusMemory::default();
    let mut script = vm(&memory);
    script.set_unit_guids(&UnitGuids {
        player: 3,
        held: std::collections::HashMap::from([(3, 0), (5, 0), (6, 0)]),
        ..Default::default()
    });
    units::set_unit_states(
        script.lua(),
        [
            (5, creature(5, false, 0, 4), 6),
            (6, creature(6, false, 0, 2), 0),
        ],
    );
    crate::tests::load_tooltip_template(&script);
    script.set_screen_size(1024.0, 768.0);
    script
        .run(
            r#"
        FocusUnit('0x0000000000000005')
        assert(UnitGUID('focus')=='0x0000000000000005')
        if not UIParent then CreateFrame('Frame','UIParent') end
        local tip=CreateFrame('GameTooltip','TokenTip',UIParent,'TestTooltipTemplate')
        tip:SetOwner(UIParent,'ANCHOR_NONE')
        local model=CreateFrame('PlayerModel',nil,UIParent)
        local globals={'UnitXP','UnitXPMax','UnitStat','UnitArmor','UnitDefense','UnitDamage',
          'UnitAttackSpeed','UnitAttackPower','UnitAttackBothHands','UnitRangedAttack',
          'UnitRangedDamage','UnitRangedAttackPower','UnitResistance','UnitCharacterPoints',
          'UnitCreatureFamily','UnitIsTrivial','UnitOnTaxi','UnitPlayerOrPetInParty',
          'UnitPlayerOrPetInRaid','CheckInteractDistance','CanInspect','NotifyInspect',
          'GetInventoryItemTexture','GetInventoryItemLink','GetInventoryItemCount',
          'GetInventoryItemQuality','GetInventoryItemBroken','GetInventoryItemCooldown',
          'GetPlayerMapPosition','SpellCanTargetUnit','InitiateTrade','InviteToParty',
          'UninviteFromParty','PromoteToPartyLeader','StartDuelUnit','SetRaidTarget','AssistUnit',
          'SpellTargetUnit','FollowUnit','DropItemOnUnit'}
        local tokens={'focus','focustarget','boss1','totem1','nameplate1','mark1','softenemy',
          '0x0000000000000006'}
        local function clean(what, ok, err)
          assert(ok or not string.find(tostring(err),'Unknown unit name'), what..': '..tostring(err))
        end
        for _,name in ipairs(globals) do
          local f=getfenv(0)[name]
          assert(type(f)=='function', name)
          for _,token in ipairs(tokens) do
            clean(name..'('..token..')', pcall(f, token, 1))
          end
          -- A string of neither grammar names nobody: the DLL asks 1.12's resolver under
          -- protection and turns its `Unknown unit name` into "no unit".
          local ok,err=pcall(f,'bogus',1)
          assert(ok or not string.find(tostring(err),'Unknown unit name'), name..': '..tostring(err))
        end
        for _,token in ipairs(tokens) do
          clean('SetUnit', pcall(model.SetUnit, model, token))
          clean('SetUnitBuff', pcall(tip.SetUnitBuff, tip, token, 1))
          clean('SetUnitDebuff', pcall(tip.SetUnitDebuff, tip, token, 1))
          clean('SetInventoryItem', pcall(tip.SetInventoryItem, tip, token, 1))
        end
        model:SetUnit('bogus')
        -- No alias is left behind.
        assert(UnitGUID('mouseover')==nil and UnitGUID('npc')==nil)
        local F=CreateFrame('Frame','PortraitHost')
        F:SetWidth(200) F:SetHeight(64) F:SetPoint('TOPLEFT',0,0)
        A=F:CreateTexture(nil,'ARTWORK') A:SetWidth(10) A:SetHeight(10) A:SetPoint('TOPLEFT',0,0)
        B=F:CreateTexture(nil,'ARTWORK') B:SetWidth(10) B:SetHeight(10) B:SetPoint('TOPLEFT',20,0)
        C=F:CreateTexture(nil,'ARTWORK') C:SetWidth(10) C:SetHeight(10) C:SetPoint('TOPLEFT',40,0)
        SetPortraitTexture(A,'focus')
        SetPortraitTexture(B,'boss1')
        FocusUnit('player') SetPortraitTexture(C,'focus') FocusUnit('0x0000000000000005')
        assert(not pcall(SetPortraitTexture,A,'bogus'))
        SetPortraitTexture(A,'focus')
    "#,
        )
        .unwrap();
    script.tick(0.05);
    let mut portraits: Vec<(f32, String)> = script
        .extract()
        .into_iter()
        .filter_map(|q| match q.content {
            QuadContent::Texture {
                portrait_unit: Some(u),
                circular: true,
                ..
            } => Some((q.rect?.left, u)),
            _ => None,
        })
        .collect();
    portraits.sort_by(|a, b| a.0.total_cmp(&b.0));
    let portraits: Vec<&str> = portraits.iter().map(|(_, u)| u.as_str()).collect();
    assert_eq!(portraits, ["GUID:0000000000000005", "player"]);
    // `AssistUnit` selected the focus unit's target, once per token that names a unit with one.
    let selected: Vec<u64> = script
        .take_script_calls()
        .into_iter()
        .filter_map(|call| match call {
            ScriptCall::Select {
                request: SelectionRequest::PfuiGuid(guid),
                ..
            } => Some(guid),
            _ => None,
        })
        .collect();
    assert_eq!(selected, [6], "AssistUnit('focus')");
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}
