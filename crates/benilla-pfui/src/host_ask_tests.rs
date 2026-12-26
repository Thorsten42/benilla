//! The getters that ask the client at the call: raid marks (`unit/RaidTarget.cpp`), what can be
//! done with a unit (`unit/Interaction.cpp`), held keys (`input/KeyState.cpp`) and the cursor
//! (`gamepad/Cursor.cpp`); and the two input functions the client carries out on its next step
//! (`camera/Center.cpp`, `input/InterfaceStyle.cpp`).

use benilla_ui::script::live::LiveAsk;
use benilla_ui::script::pfui_host::interaction::{Interaction, InteractionQuery};
use benilla_ui::script::pfui_host::key_state::KeyHeldQuery;
use benilla_ui::script::pfui_host::units::{self, RaidMarkQuery, RawUnit};
use benilla_ui::script::pfui_host::{camera_center, interface_style, modifier_keys};
use benilla_ui::script::{
    CallHost, CallTail, FreelookQuery, ScriptCall, SessionRequest, UiScript, UnitGuids, UnitState,
};

/// What the client answers, and what it was asked to do.
#[derive(Default)]
struct Client {
    /// Who wears each raid mark, 0 for nobody.
    marks: [u64; 8],
    can: Vec<(u64, Interaction)>,
    keys: Vec<&'static str>,
    mouse_look: bool,
    calls: Vec<ScriptCall>,
}

impl CallHost for Client {
    fn apply(&mut self, _: &mut UiScript, call: ScriptCall) -> Option<CallTail> {
        self.calls.push(call);
        None
    }

    fn read_live(&mut self, ask: &mut LiveAsk<'_>) -> bool {
        ask.answer(|q: &RaidMarkQuery| Some(self.marks[usize::from(q.0) - 1]))
            || ask.answer(|q: &InteractionQuery| Some(self.can.contains(&(q.guid, q.is))))
            || ask.answer(|q: &KeyHeldQuery| Some(self.keys.contains(&q.0.as_str())))
            || ask.answer(|_: &FreelookQuery| Some(self.mouse_look))
    }
}

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    super::install(&script).unwrap();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: 5,
        ..Default::default()
    });
    script
}

fn eval(script: &mut UiScript, client: &mut Client, code: &str) -> String {
    script.hosted(client, |s| s.eval::<String>(code)).unwrap()
}

/// From a mark up or down, round with the third argument; with the fourth a dead enemy's mark is
/// free as well.
#[test]
fn the_next_free_raid_mark_is_looked_for_from_a_mark() {
    let mut script = extended();
    let unit = |guid, reaction| UnitState {
        guid,
        exists: true,
        has_object: true,
        reaction,
        ..Default::default()
    };
    // 5 is a dead enemy, 6 a dead friend, 7 a living enemy; 8 is out of view.
    script.set_unit("target", Some(unit(5, 2)));
    script.set_unit("party1", Some(unit(6, 5)));
    script.set_unit("party2", Some(unit(7, 2)));
    let raw = |health| RawUnit {
        health: Some(health),
        ..Default::default()
    };
    units::set_raw_units(script.lua(), [(5, raw(0)), (6, raw(0)), (7, raw(40))]);
    let mut client = Client {
        marks: [5, 6, 0, 7, 0, 0, 0, 8],
        ..Default::default()
    };
    let mut next = |arguments: &str| {
        let code = format!("return tostring(GetNextAvailableRaidTargetMarkerIndex({arguments}))");
        eval(&mut script, &mut client, &code)
    };
    assert_eq!(next("1"), "3");
    assert_eq!(next("4"), "5");
    assert_eq!(next("8"), "0", "the last one is worn");
    assert_eq!(next("8, false, true"), "3", "round");
    assert_eq!(next("4, true"), "3", "down");
    assert_eq!(next("2, true"), "0");
    assert_eq!(next("2, true, true"), "7");
    assert_eq!(next("1, false, false, true"), "1", "a dead enemy's");
    assert_eq!(next("2, false, false, true"), "3", "not a dead friend's");
    assert_eq!(next("4, false, false, true"), "5", "nor a living enemy's");
    assert_eq!(next("8, false, false, true"), "0", "nor one out of view's");
    assert_eq!(next("0"), "0");
    let error = script
        .run("GetNextAvailableRaidTargetMarkerIndex()")
        .unwrap_err()
        .to_string();
    assert!(error.contains("bad argument #1 to '?'"), "{error}");
}

/// Each function asks one thing of the unit; a token that names nobody is false, and the last two
/// need one.
#[test]
fn the_interaction_functions_answer_true_or_false() {
    let mut script = extended();
    let mut client = Client {
        can: vec![
            (5, Interaction::Candidate),
            (5, Interaction::InRange),
            (9, Interaction::GameObject),
            (9, Interaction::Loot),
        ],
        ..Default::default()
    };
    let ask = r#"
        local out = ""
        for _, f in { UnitIsInteractable, UnitIsGameObject, UnitHasLootInteraction,
                UnitIsInInteractRange } do
            out = out .. tostring(f(Token)) .. " "
        end
        return out
    "#;
    for (token, answers) in [
        ("target", "true false false true "),
        ("0x0000000000000009", "false true true false "),
        ("mouseover", "false false false false "),
        ("nobody", "false false false false "),
    ] {
        script.run(&format!("Token = '{token}'")).unwrap();
        assert_eq!(eval(&mut script, &mut client, ask), answers, "{token}");
    }
    script
        .hosted(&mut client, |s| {
            s.run(
                r#"
            assert(UnitIsInteractable() == false and UnitIsGameObject() == false)
            for name, f in { UnitHasLootInteraction = UnitHasLootInteraction,
                    UnitIsInInteractRange = UnitIsInInteractRange } do
                local ok, err = pcall(f)
                assert(not ok and string.find(err, "local result = " .. name .. "(unit)", 1, true),
                    err)
            end
            "#,
            )
        })
        .unwrap();
    // With no client to ask nothing can be done.
    script
        .run("assert(UnitIsInteractable('target') == false)")
        .unwrap();
}

/// A key by its name, the sided modifiers and the mouse; nothing for a name that is none.
#[test]
fn is_key_down_reads_keys_modifiers_and_buttons() {
    let mut script = extended();
    let mut client = Client {
        keys: vec!["Q", "F5", "NUMPAD7"],
        ..Default::default()
    };
    script.set_modifiers(true, false, false);
    modifier_keys::record(script.lua(), 1, true);
    script
        .hosted(&mut client, |s| {
            s.run(
                r#"
            assert(IsKeyDown("Q") == true and IsKeyDown("W") == false and IsKeyDown("q") == false)
            assert(IsKeyDown("F5") == true and IsKeyDown("numpad7") == true)
            assert(IsKeyDown("RSHIFT") == true and IsKeyDown("LSHIFT") == false)
            assert(IsKeyDown("PAD1") == false and IsKeyDown("LMETA") == false)
            assert(IsKeyDown("LeftButton") == false)
            for _, name in { "SHIFT", "", "no such key", "Button9" } do
                assert(select('#', IsKeyDown(name)) == 0, name)
            end
            local ok, err = pcall(IsKeyDown)
            assert(not ok and string.find(err, "Usage: IsKeyDown(", 1, true), err)
            assert(IsBindingForGamePad("CTRL-PAD1") == true)
            assert(IsBindingForGamePad("NUMPAD1") == false)
            "#,
            )
        })
        .unwrap();
}

/// Mouse-look hides the cursor; the centred cursor stands in the middle, at its CVar's height.
#[test]
fn the_cursor_functions_read_the_mouse_look_and_the_height() {
    let mut script = extended();
    script.set_screen_size(1000.0, 500.0);
    script.resolve();
    let mut client = Client::default();
    let shown = "return tostring(IsCursorVisible())";
    assert_eq!(eval(&mut script, &mut client, shown), "true");
    client.mouse_look = true;
    assert_eq!(eval(&mut script, &mut client, shown), "false");
    // In `GetCursorPosition`'s units: the same point under the mouse reads the same.
    let mut at = |height: f32| -> [f32; 4] {
        script
            .run(&format!("SetCVar('CursorCenteredYPos', '{height}')"))
            .unwrap();
        script.mouse_move(500.0, 500.0 * height.clamp(0.0, 1.0));
        let (x, y, mx, my) = script
            .eval(
                "local x, y = GetCursorCenterPosition() local mx, my = GetCursorPosition() \
                 return x, y, mx, my",
            )
            .unwrap();
        [x, y, mx, my]
    };
    for height in [0.6, 0.25, 1.0, 7.0] {
        let [x, y, mx, my] = at(height);
        assert!(
            (x - mx).abs() < 0.01 && (y - my).abs() < 0.01,
            "{height}: {x} {y} against {mx} {my}"
        );
    }
}

/// `CenterCamera` is taken once by the camera's next step.
#[test]
fn centre_camera_asks_the_camera_once() {
    let script = extended();
    assert!(!camera_center::take(script.lua()));
    script.run("CenterCamera() CenterCamera()").unwrap();
    assert!(camera_center::take(script.lua()));
    assert!(!camera_center::take(script.lua()));
}

/// The interface's style is the one it was built with; a write that changes the CVar has the
/// interface built again, once.
#[test]
fn a_change_of_the_interface_style_reloads_the_interface() {
    let mut script = extended();
    let mut client = Client::default();
    let mut step = |script: &mut UiScript, code: &str| -> usize {
        client.calls.clear();
        script
            .hosted(&mut client, |s| {
                s.run(code)?;
                interface_style::step(s.lua());
                Ok::<_, benilla_ui::mlua::Error>(())
            })
            .unwrap();
        let reloads = client
            .calls
            .iter()
            .filter(|call| matches!(call, ScriptCall::Session(SessionRequest::ReloadUi)));
        reloads.count()
    };
    let style = "assert(C_InputInterfaceStyle.GetCurrentStyle() == 0)";
    // What the client seats from its file before the first frame is the state's own.
    assert_eq!(step(&mut script, style), 0);
    let set = |value: &str| format!("SetCVar('InputDeviceInterfaceStyle', '{value}') {style}");
    assert_eq!(step(&mut script, &set("0")), 0, "no change");
    assert_eq!(step(&mut script, &set("2")), 0, "refused");
    assert_eq!(
        script.cvar("InputDeviceInterfaceStyle").as_deref(),
        Some("0")
    );
    assert_eq!(step(&mut script, &set("1")), 1);
    assert_eq!(step(&mut script, style), 0, "once");
}
