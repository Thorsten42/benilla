//! `input/Modifier.cpp`, `bindings/ModifiedClick.cpp` and the key actions of `bindings/Command.cpp`:
//! the modifier keys by side, the actions bound to them in every binding set, and what a key's own
//! modifiers are while its action runs.

use benilla_ui::script::pfui_host::attributes::{ClickAction, Finish};
use benilla_ui::script::pfui_host::binding_commands::keyed;
use benilla_ui::script::pfui_host::modified_clicks::file_lines;
use benilla_ui::script::pfui_host::modifier_keys;
use benilla_ui::script::{ScriptCall, SpellBookState, SpellSlotView, UiScript, UnitGuids};
use benilla_ui::status::LogWrite;

const LSHIFT: usize = 0;
const RSHIFT: usize = 1;
const RALT: usize = 5;

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script
}

/// A modifier key's record as the host hands it on: the engine's state, then the side.
fn key(script: &mut UiScript, side: usize, down: bool, (shift, ctrl, alt): (bool, bool, bool)) {
    script.set_modifiers(shift, ctrl, alt);
    modifier_keys::record(script.lua(), side, down);
}

fn text(script: &UiScript, code: &str) -> String {
    script.eval::<String>(code).unwrap()
}

/// `MODIFIER_STATE_CHANGED` goes out with the record, and its handler finds the engine's own keys and
/// the sides as the event says; a side is never held while the engine's key is not.
#[test]
fn a_side_is_told_with_its_record_and_held_with_the_engines_key() {
    let mut script = extended();
    script
        .run(
            r#"
        Seen = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("MODIFIER_STATE_CHANGED")
        f:SetScript("OnEvent", function()
          table.insert(Seen, arg1 .. "=" .. arg2 .. ":" .. tostring(IsShiftKeyDown())
            .. "," .. tostring(IsLeftShiftKeyDown()) .. "," .. tostring(IsRightShiftKeyDown()))
        end)
        function Took() local all = table.concat(Seen, " ") Seen = {} return all end
    "#,
        )
        .unwrap();
    let took = |script: &UiScript| text(script, "return Took()");
    key(&mut script, LSHIFT, true, (true, false, false));
    assert_eq!(took(&script), "LSHIFT=1:1,1,nil");
    key(&mut script, LSHIFT, true, (true, false, false));
    assert_eq!(took(&script), "", "a repeat changes nothing");
    key(&mut script, RSHIFT, true, (true, false, false));
    assert_eq!(took(&script), "RSHIFT=1:1,1,1");
    key(&mut script, LSHIFT, false, (true, false, false));
    assert_eq!(took(&script), "LSHIFT=0:1,nil,1");
    // The window lost the focus: the engine let every key go and no record says so.
    script.set_modifiers(false, false, false);
    script
        .run("assert(not IsRightShiftKeyDown() and not IsModifierKeyDown())")
        .unwrap();
    modifier_keys::settle(script.lua(), 0);
    assert_eq!(took(&script), "RSHIFT=0:nil,nil,nil");
}

/// `IsActive` and `IsModifiedClick`: one of the action's keys, and its button while a click runs; a
/// text of modifier names asks for those keys.
#[test]
fn a_modified_click_asks_for_its_keys_and_its_button() {
    let mut script = extended();
    script
        .run(
            r#"
        SetModifiedClick("CHATLINK", "LSHIFT-BUTTON2")
        SetModifiedClick("DRESSUP", "BUTTON1")
        SetModifiedClick("SPLITSTACK", "NONE")
        function Ask(...)
          local out = {}
          for i = 1, arg.n do table.insert(out, tostring(IsModifiedClick(arg[i]))) end
          return table.concat(out, " ")
        end
        Button = CreateFrame("Button", "AskButton")
        Button:RegisterForClicks("LeftButtonUp", "RightButtonUp")
        Button:SetScript("OnClick", function() Asked = arg1 .. " " .. Ask("CHATLINK", "DRESSUP") end)
        function Clicked(button) Button:Click(button) return Asked end
    "#,
        )
        .unwrap();
    assert_eq!(
        text(
            &script,
            r#"return Ask("CHATLINK", "DRESSUP", "SPLITSTACK", "nosuchaction", nil)"#
        ),
        "nil 1 nil nil 1",
        "a button alone is active with no click running"
    );
    key(&mut script, LSHIFT, true, (true, false, false));
    assert_eq!(
        text(
            &script,
            r#"return Ask("chatlink", "SPLITSTACK", "SHIFT", "LSHIFT", "RSHIFT", "shift-ctrl", nil)"#
        ),
        "1 nil 1 1 nil nil 1"
    );
    assert_eq!(
        text(&script, "return Clicked('LeftButton')"),
        "LeftButton nil 1"
    );
    assert_eq!(
        text(&script, "return Clicked('RightButton')"),
        "RightButton 1 nil"
    );
    key(&mut script, LSHIFT, false, (false, false, false));
    key(&mut script, RSHIFT, true, (true, false, false));
    assert_eq!(
        text(&script, r#"return Ask("CHATLINK", "SHIFT")"#),
        "nil 1",
        "the left Shift alone"
    );
}

/// The four sets: a file's lines fill a stored one, `LoadBindings` and `SaveBindings` copy the
/// actions with the keys, and a line for an action nothing declares waits for it.
#[test]
fn the_binding_sets_hold_the_modified_clicks() {
    let mut script = extended();
    let file = "bind JUMP F\r\nmodifiedclick CTRL SELFCAST\r\n \tMODIFIEDCLICK NONE CHATLINK\r\n\
                modifiedclick ALT-Q DRESSUP\r\nmodifiedclick SHIFT-BUTTON3 My Action\r\n";
    script.seed_binding_set(1, Some(vec![("F".into(), "JUMP".into())]));
    script.seed_modified_clicks(1, &file_lines(file));
    let live = |script: &UiScript| {
        text(
            script,
            r#"return GetModifiedClick("SELFCAST") .. " " .. GetModifiedClick("CHATLINK") .. " " .. GetModifiedClick("DRESSUP")"#,
        )
    };
    let defaults = "ALT SHIFT-BUTTON1 CTRL-BUTTON1";
    assert_eq!(live(&script), defaults, "a stored set is not the live one");
    script.run("LoadBindings(1)").unwrap();
    assert_eq!(live(&script), "CTRL NONE CTRL-BUTTON1");
    script.run("LoadBindings(0)").unwrap();
    assert_eq!(live(&script), defaults);
    script.run("LoadBindings(2)").unwrap();
    assert_eq!(
        live(&script),
        "CTRL NONE CTRL-BUTTON1",
        "with no character set, the account's"
    );
    script
        .run(r#"SetModifiedClick("SELFCAST", "RALT"); SaveBindings(2)"#)
        .unwrap();
    let line = |binding: &str, action: &str| (binding.to_string(), action.to_string());
    let rest = [line("NONE", "CHATLINK"), line("SHIFT-BUTTON3", "My Action")];
    assert_eq!(
        script.modified_click_lines(2),
        [vec![line("RALT", "SELFCAST")], rest.to_vec()].concat()
    );
    assert_eq!(
        script.modified_click_lines(1),
        [vec![line("CTRL", "SELFCAST")], rest.to_vec()].concat()
    );
    // The action's addon loads late: its stored binding stands, in every set.
    script.declare_modified_clicks(
        r#"<Bindings><ModifiedClick action="My Action" default="ALT"/></Bindings>"#,
        "Interface/AddOns/My/Bindings.xml",
    );
    assert_eq!(
        text(&script, r#"return GetModifiedClick("my action")"#),
        "SHIFT-BUTTON3"
    );
    script.run("LoadBindings(0)").unwrap();
    assert_eq!(
        text(&script, r#"return GetModifiedClick("my action")"#),
        "ALT"
    );
    script.run("SaveBindings(1)").unwrap();
    assert!(
        script.modified_click_lines(1).is_empty(),
        "an action at its default has no line"
    );
    assert_eq!(
        script.modified_click_lines(2).len(),
        3,
        "the character's file is the host's to delete"
    );
}

/// A `Bindings.xml`'s `<ModifiedClick>` nodes: the root's own children, in any case, with the
/// loader's two warnings in the load's record.
#[test]
fn a_bindings_file_declares_modified_clicks() {
    let mut script = extended();
    script.declare_modified_clicks(
        r#"<Bindings>
        <ModifiedClick action="FirstAction" default="ALT-BUTTON1"/>
        <modifiedclick ACTION="SecondAction" DEFAULT="nonsense"/>
        <ModifiedClick default="ALT"/>
        <ModifiedClick action="selfcast" default="CTRL"/>
        <Binding name="X">Go()<ModifiedClick action="Nested" default="ALT"/></Binding>
        </Bindings>"#,
        "Interface/AddOns/My/Bindings.xml",
    );
    script
        .run(
            r#"
        assert(GetNumModifiedClickActions() == 21, GetNumModifiedClickActions())
        assert(GetModifiedClickAction(20) == "FirstAction" and GetModifiedClickAction(21) == "SecondAction")
        assert(GetModifiedClick("FirstAction") == "ALT-BUTTON1" and GetModifiedClick("SecondAction") == "NONE")
        assert(GetModifiedClick("SELFCAST") == "ALT", "the first definition keeps the name")
    "#,
        )
        .unwrap();
    script.finish_ui_load_log();
    let lines = script
        .take_load_log_writes()
        .into_iter()
        .map(|write| match write {
            LogWrite::Rewrite(lines) | LogWrite::Append(lines) => lines,
        })
        .collect::<Vec<_>>()
        .concat();
    assert_eq!(
        lines,
        [
            r"Found modified click with no action in Interface\AddOns\My\Bindings.xml",
            r"Modified click selfcast is defined more than once in Interface\AddOns\My\Bindings.xml",
        ]
    );
}

/// `KeyStateOverride`: a key bound to a direct action runs it without the key's own modifiers, for
/// every reader, and gives them back; another one held beside them stays. A command of the table
/// carries nothing.
#[test]
fn a_direct_action_hides_its_keys_own_modifiers() {
    let mut script = extended();
    script
        .run(
            r#"
        Seen = {}
        local b = CreateFrame("Button", "KeyButton")
        b:RegisterForClicks("LeftButtonUp")
        local function note(what)
          return function()
            table.insert(Seen, what .. ":" .. tostring(IsShiftKeyDown()) .. "," .. tostring(IsLeftShiftKeyDown())
              .. "," .. tostring(IsAltKeyDown()) .. "," .. tostring(IsModifiedClick("SPLITSTACK")))
          end
        end
        b:SetScript("OnMouseDown", note("down"))
        b:SetScript("OnClick", note("click"))
    "#,
        )
        .unwrap();
    key(&mut script, LSHIFT, true, (true, false, false));
    key(&mut script, RALT, true, (true, false, true));
    let command = keyed("CLICK KeyButton:LeftButton".into(), "SHIFT-");
    assert!(script.execute_binding(&command, true).unwrap());
    script
        .run("assert(IsShiftKeyDown() == 1 and IsLeftShiftKeyDown() == 1)")
        .unwrap();
    assert!(script.execute_binding(&command, false).unwrap());
    assert_eq!(
        text(&script, r#"return table.concat(Seen, " ")"#),
        "down:nil,nil,1,nil click:nil,nil,1,nil"
    );
    // The same action on a bare key sees them all.
    script.run("Seen = {}").unwrap();
    let bare = keyed("CLICK KeyButton:LeftButton".into(), "");
    assert!(script.execute_binding(&bare, true).unwrap());
    assert_eq!(
        text(&script, r#"return table.concat(Seen, " ")"#),
        "down:1,1,1,1"
    );
    assert_eq!(keyed("TOGGLESHEATH".into(), "SHIFT-"), "TOGGLESHEATH");
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// `ModifiedTarget`: a spell on a key is cast at the player while SELFCAST's key is held, unless
/// that key is the binding's own.
#[test]
fn a_spell_on_a_key_goes_to_the_player_with_the_self_cast_key() {
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        ..Default::default()
    });
    script.set_spellbook(SpellBookState {
        slots: vec![SpellSlotView {
            spell_id: 2050,
            name: "Lesser Heal".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    let plain = ScriptCall::CastSpell {
        spell_id: 2050,
        on_self: false,
        may_cast: true,
    };
    let cast = |script: &mut UiScript, modifiers: &str| {
        let command = keyed("SPELL Lesser Heal".into(), modifiers);
        assert!(script.execute_binding(&command, false).unwrap());
        script.take_script_calls()
    };
    assert_eq!(cast(&mut script, ""), vec![plain.clone()]);
    key(&mut script, RALT, true, (false, false, true));
    assert_eq!(
        cast(&mut script, ""),
        vec![ScriptCall::PfuiClick(ClickAction::CastAt {
            spell_id: 2050,
            target: 3,
            finish: Finish::Keep,
        })]
    );
    assert_eq!(cast(&mut script, "ALT-"), vec![plain]);
}
