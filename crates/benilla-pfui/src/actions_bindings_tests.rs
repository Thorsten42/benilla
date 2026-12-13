//! D4's action, macro and binding families: one test per DLL file group (the bar predicates and
//! the spell finder, the pet bar and the stable, the macro body and runner, the typed and override
//! bindings with their direct actions).

use benilla_ui::script::pfui_host::attributes::ClickAction;
use benilla_ui::script::{
    ActionSlot, PetActionView, ScriptCall, ShapeshiftFormView, SpellBookState, SpellSlotView,
    StableState, UiScript, UnitGuids,
};

const SPELL: u8 = 0x00;
const ITEM: u8 = 0x80;

fn fixture() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        ..Default::default()
    });
    script.set_spellbook(SpellBookState {
        slots: vec![
            SpellSlotView {
                spell_id: 133,
                name: "Fireball".into(),
                rank: Some("Rank 1".into()),
                ..Default::default()
            },
            SpellSlotView {
                spell_id: 768,
                name: "Cat Form".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    script
}

fn slot(kind: u8, action: u32) -> ActionSlot {
    ActionSlot {
        kind,
        action,
        ..Default::default()
    }
}

#[test]
fn the_bar_predicates_and_the_spell_finder_read_the_slots_and_the_special_bars() {
    let mut s = fixture();
    s.set_action(5, Some(slot(SPELL, 133)));
    s.set_action(70, Some(slot(SPELL, 133)));
    s.set_action(6, Some(slot(ITEM, 6948)));
    s.set_shapeshift_forms(vec![ShapeshiftFormView {
        spell_id: 768,
        name: "Cat Form".into(),
        ..Default::default()
    }]);
    s.run(
        r#"
      assert(IsItemAction(6) == 1 and IsItemAction(5) == nil and IsItemAction(121) == nil)
      assert(not pcall(IsItemAction, 'x'))
      assert(HasBonusActionBar() == nil)
      local slots = C_ActionBar.FindSpellActionButtons(133)
      assert(table.getn(slots) == 2 and slots[1] == 5 and slots[2] == 70)
      assert(C_ActionBar.FindSpellActionButtons('Fireball')[1] == 5)
      assert(C_ActionBar.FindSpellActionButtons(133, Enum.ActionBarSet.Gamepad) == nil)
      assert(C_ActionBar.FindSpellActionButtons(9999) == nil)
      assert(C_ActionBar.HasSpellActionButtons(133) == true)
      assert(C_ActionBar.HasSpellActionButtons(768) == false)
      assert(C_ActionBar.IsOnBarOrSpecialBar(768) == true)
      assert(C_ActionBar.IsOnBarOrSpecialBar(768, Enum.ActionBarSet.None) == true)
      assert(C_ActionBar.IsOnBarOrSpecialBar(9999) == false)
    "#,
    )
    .unwrap();
    s.set_bonus_bar_offset(1);
    s.run("assert(HasBonusActionBar() == 1)").unwrap();
}

#[test]
fn the_pet_attack_slot_and_the_stable_answer_while_they_exist() {
    let mut s = fixture();
    s.run("assert(IsPetAttackAction(1) == false and IsAtStableMaster() == false)")
        .unwrap();
    let attack = PetActionView {
        name: Some("PET_ACTION_ATTACK".into()),
        is_token: true,
        packed: (7 << 24) | 2,
        ..Default::default()
    };
    let bite = PetActionView {
        name: Some("Bite".into()),
        packed: (1 << 24) | 17253,
        spell_id: Some(17253),
        ..Default::default()
    };
    s.set_pet_actions(true, true, true, vec![attack, bite]);
    s.run(
        r#"
      assert(IsPetAttackAction(1) == true and IsPetAttackAction(2) == false)
      assert(IsPetAttackAction(11) == false)
      assert(not pcall(IsPetAttackAction))
      assert(C_ActionBar.IsOnBarOrSpecialBar(17253) == true)
    "#,
    )
    .unwrap();
    s.set_stable(Some(StableState::default()));
    s.run("assert(IsAtStableMaster() == true)").unwrap();
    s.set_stable(None);
    s.run("assert(IsAtStableMaster() == false)").unwrap();
}

#[test]
fn the_macro_body_and_runner_follow_the_dll() {
    let s = fixture();
    s.run(
        r##"
      CreateMacro("Alpha", 1, "#showtooltip\n/say one\n/stopmacro\n/say two", 1)
      assert(GetMacroBody(1) == "#showtooltip\n/say one\n/stopmacro\n/say two")
      assert(GetMacroBody("alpha") == GetMacroBody(1) and GetMacroBody("1") == GetMacroBody(1))
      assert(select('#', GetMacroBody(2)) == 0 and select('#', GetMacroBody({})) == 0)
      local lines = {}
      local f = CreateFrame("Frame")
      f:RegisterEvent("EXECUTE_CHAT_LINE")
      f:SetScript("OnEvent", function()
        table.insert(lines, arg1)
        if arg1 == "/stopmacro" then StopMacro() end
        RUNNING = GetRunningMacroButton()
      end)
      RunMacroText("#hidden\n/say a\n  /say b")
      assert(table.getn(lines) == 2 and lines[1] == "/say a" and lines[2] == "/say b")
      lines = {}
      RunMacroText("/stopmacro\n/say never")
      assert(table.getn(lines) == 1)
      assert(not pcall(RunMacroText))
    "##,
    )
    .unwrap();
}

#[test]
fn typed_bindings_write_their_commands_and_keys_run_the_direct_actions() {
    let mut s = fixture();
    s.run(
        r#"
      assert(SetBindingSpell("F", "Fireball") == 1)
      assert(GetBindingAction("F") == "SPELL Fireball")
      SetBindingItem("G", "Hearthstone")
      assert(GetBindingAction("G") == "ITEM Hearthstone")
      SetBindingMacro("H", "Alpha")
      assert(GetBindingAction("H") == "MACRO Alpha")
      SetBindingClick("J", "TestButton")
      assert(GetBindingAction("J") == "CLICK TestButton:LeftButton")
      SetBindingClick("K", "TestButton", "RightButton")
      assert(GetBindingAction("K") == "CLICK TestButton:RightButton")
      assert(not pcall(SetBindingSpell, "F"))
      local owner = CreateFrame("Frame")
      SetOverrideBindingSpell(owner, false, "SHIFT-Q", "Fireball")
      assert(GetBindingAction("SHIFT-Q", true) == "SPELL Fireball")
      assert(GetBindingByKey("ALT-SHIFT-Q") == "SPELL Fireball")
      SetOverrideBindingClick(owner, true, "SHIFT-Q", "TestButton")
      assert(GetBindingByKey("SHIFT-Q") == "CLICK TestButton:LeftButton")
      assert(not pcall(SetOverrideBindingMacro, {}, false, "Q", "x"))
      ClearOverrideBindings(owner)
      assert(GetBindingByKey("SHIFT-Q") == nil)
      local b = CreateFrame("Button", "TestButton")
      b:RegisterForClicks("LeftButtonUp")
      CLICKS = {}
      b:SetScript("OnMouseDown", function() table.insert(CLICKS, "down " .. arg1) end)
      b:SetScript("OnClick", function() table.insert(CLICKS, "click " .. arg1) end)
    "#,
    )
    .unwrap();
    assert!(s.binding_command_runs("SPELL Fireball"));
    assert!(!s.binding_command_runs("NOSUCHCOMMAND"));
    // The press is handled and casts nothing: SPELL runs on the release.
    assert!(s.execute_binding("SPELL Fireball", true).unwrap());
    assert!(s.take_script_calls().is_empty());
    assert!(s.execute_binding("SPELL Fireball", false).unwrap());
    assert_eq!(
        s.take_script_calls(),
        vec![ScriptCall::PfuiClick(ClickAction::CastAt {
            spell_id: 133,
            target: None,
            place_ground: false,
            no_toggle: false,
        })]
    );
    assert!(s
        .execute_binding("CLICK TestButton:LeftButton", true)
        .unwrap());
    assert!(s
        .execute_binding("CLICK TestButton:LeftButton", false)
        .unwrap());
    s.run(
        r#"
      assert(table.getn(CLICKS) == 2, table.getn(CLICKS))
      assert(CLICKS[1] == "down LeftButton" and CLICKS[2] == "click LeftButton")
    "#,
    )
    .unwrap();
    assert!(!s
        .execute_binding("CLICK NoSuchFrame:LeftButton", true)
        .unwrap());
    assert!(s.errors().is_empty(), "{:?}", s.errors());
}
