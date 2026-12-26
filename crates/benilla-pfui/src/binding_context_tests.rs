//! `bindings/Context.cpp`: commands of a binding context, their keys beside the ordinary ones, and
//! what a press runs while a context is on.

use benilla_ui::script::UiScript;

/// PLACE and ROTATE belong to a context, GHOST too though no loader registers a debug row, and
/// ORDINARY names one there is not.
const XML: &str = r#"<Bindings>
    <Binding name="ORDINARY" bindingContext="NoSuchContext">x()</Binding>
    <Binding name="PLACE" bindingContext="HousingEditor">x()</Binding>
    <Binding name="ROTATE" bindingContext="housingeditorexpertdecormode">x()</Binding>
    <Binding name="GHOST" bindingContext="HousingEditorLayoutMode" debug="true">x()</Binding>
</Bindings>"#;

fn script() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.declare_modified_clicks(XML, "Interface/AddOns/House/Bindings.xml");
    let bindings = benilla_ui::bindings_xml::parse(XML).unwrap();
    script.register_addon_bindings("House", &bindings);
    script.set_default_bindings(vec![("F".into(), "ORDINARY".into())]);
    script.load_binding_set(0);
    script
        .run(
            r#"
        On, Off = C_KeyBindings.ActivateBindingContext, C_KeyBindings.DeactivateBindingContext
        Context = Enum.BindingContext
        function Runs(key) return GetBindingByKey(key) or "-" end
        Updates = 0
        local f = CreateFrame("Frame")
        f:RegisterEvent("UPDATE_BINDINGS")
        f:SetScript("OnEvent", function() Updates = Updates + 1 end)
    "#,
        )
        .unwrap();
    script
}

fn text(script: &UiScript, code: &str) -> String {
    script.eval::<String>(code).unwrap()
}

/// The keys the dispatch holds, as "KEY=COMMAND" in name order.
fn dispatched(script: &UiScript) -> String {
    let mut keys: Vec<String> = script
        .binding_keys()
        .into_iter()
        .map(|(key, command)| format!("{key}={command}"))
        .collect();
    keys.sort();
    keys.join(" ")
}

#[test]
fn a_key_holds_a_command_for_each_context() {
    let script = script();
    script
        .run(r#"assert(SetBinding("F", "ROTATE") == 1); assert(SetBinding("F", "PLACE") == 1)"#)
        .unwrap();
    assert_eq!(
        text(
            &script,
            r#"return GetBindingAction("F") .. " " .. GetBindingAction("F", nil, Context.HousingEditor)
              .. " " .. GetBindingAction("F", nil, Context.HousingEditorExpertDecorMode)
              .. " [" .. GetBindingAction("F", nil, Context.HousingEditorCleanupMode) .. "]""#
        ),
        "ORDINARY PLACE ROTATE []"
    );
    assert_eq!(
        text(
            &script,
            r#"return GetBindingKey("ORDINARY") .. GetBindingKey("place") .. GetBindingKey("ROTATE")"#
        ),
        "FFF"
    );
    assert_eq!(
        text(
            &script,
            r#"local of = C_KeyBindings.GetBindingContextForAction
               return of("rotate") .. of("PLACE") .. of("ORDINARY") .. of("NOBODY") .. of(7)"#
        ),
        "31000"
    );
}

/// A press asks the contexts that are on, the more particular first, and the key's own binding
/// last; the overrides come before them all, and a command nothing declares ends the search.
#[test]
fn a_press_runs_the_active_contexts_command() {
    let script = script();
    script
        .run(r#"SetBinding("F", "ROTATE") SetBinding("F", "PLACE") SetBinding("G", "PLACE")"#)
        .unwrap();
    let runs = |script: &UiScript| text(script, r#"return Runs("F") .. " " .. Runs("SHIFT-G")"#);
    assert_eq!(runs(&script), "ORDINARY -");
    assert_eq!(dispatched(&script), "F=ORDINARY");
    let generation = script.keybinds_generation();
    script.run("On(Context.HousingEditor)").unwrap();
    assert_ne!(script.keybinds_generation(), generation, "dispatch is told");
    assert_eq!(runs(&script), "PLACE PLACE");
    assert_eq!(dispatched(&script), "F=PLACE G=PLACE");
    script
        .run("On(Context.HousingEditorExpertDecorMode)")
        .unwrap();
    assert_eq!(runs(&script), "ROTATE PLACE");
    script
        .run(r#"SetOverrideBinding(UIParent or CreateFrame("Frame"), nil, "F", "ORDINARY")"#)
        .unwrap();
    assert_eq!(runs(&script), "ORDINARY PLACE");
    script
        .run(
            r#"SetBinding("G", "GHOST")
               On(Context.HousingEditorLayoutMode)
               Off(Context.HousingEditorExpertDecorMode)"#,
        )
        .unwrap();
    assert_eq!(runs(&script), "ORDINARY -", "GHOST is no command");
    assert_eq!(dispatched(&script), "F=ORDINARY");
    assert_eq!(
        text(
            &script,
            r#"local on = {}
               for context = 0, 9 do
                 if C_KeyBindings.IsBindingContextActive(context) then table.insert(on, context) end
               end
               return table.concat(on, " ")"#
        ),
        "0 1 6"
    );
    assert_eq!(
        text(&script, "return tostring(Updates)"),
        "4",
        "the binds alone"
    );
}

/// `SetBinding`'s third argument must be the command's own context, and names the one an unbind
/// clears; a number no context has is not there.
#[test]
fn a_bind_can_name_its_context() {
    let script = script();
    script
        .run(
            r#"
        assert(SetBinding("F", "ROTATE", Context.HousingEditor) == nil)
        assert(SetBinding("F", "ORDINARY", 3) == nil)
        assert(GetBindingKey("ROTATE") == nil)
        assert(SetBinding("F", "ROTATE", "3.9") == 1)
        assert(SetBinding("G", "ORDINARY", 42) == 1)
        assert(Updates == 2)
        assert(SetBinding("F", nil, 1) == 1)
        assert(GetBindingAction("F", nil, 3) == "ROTATE")
        assert(SetBinding("F", "NONE", 3) == 1)
        assert(Updates == 4)
        assert(GetBindingAction("F", nil, 3) == "")
        assert(GetBindingAction("F") == "ORDINARY")
        assert(SetBinding("NOKEY", nil, 3) == nil)
        assert(SetBinding("F", nil, 0) == 1)
        assert(GetBindingAction("F") == "")
    "#,
        )
        .unwrap();
    for (call, usage) in [
        ("On()", "C_KeyBindings.ActivateBindingContext(newContext)"),
        ("Off(10)", "C_KeyBindings.DeactivateBindingContext(context)"),
        (
            "C_KeyBindings.IsBindingContextActive(-1)",
            "local isActive = C_KeyBindings.IsBindingContextActive(context)",
        ),
        (
            "C_KeyBindings.GetBindingContextForAction({})",
            "local context = C_KeyBindings.GetBindingContextForAction(action)",
        ),
    ] {
        let error = script.run(call).unwrap_err().to_string();
        assert!(
            error.contains(&format!("bad argument #1 to '?' (Usage: {usage})")),
            "{call}: {error}"
        );
    }
}

/// The sets carry the contexts' keys with the others: a load replaces them, a save stores them, and
/// a set's file line goes where its command belongs.
#[test]
fn the_binding_sets_hold_the_contexts_keys() {
    let mut script = script();
    let mut lines = vec![
        ("ORDINARY".to_string(), vec!["G".to_string()]),
        ("PLACE".to_string(), vec!["G".to_string(), "H".to_string()]),
    ];
    let own = script.take_context_bindings(&mut lines);
    assert_eq!(lines.len(), 1, "the ordinary line is left");
    script.seed_binding_set(1, Some(vec![("G".into(), "ORDINARY".into())]));
    script.seed_context_bindings(1, &own);
    let keys = r#"return table.concat({ GetBindingKey("ORDINARY") }, ",") .. " "
                    .. table.concat({ GetBindingKey("PLACE") }, ",")"#;
    assert_eq!(text(&script, keys), "F ");
    script.run("LoadBindings(1)").unwrap();
    assert_eq!(text(&script, keys), "G G,H");
    script
        .run(r#"SetBinding("J", "PLACE") SetBinding("G", nil, 1) SaveBindings(2)"#)
        .unwrap();
    script.run("LoadBindings(0)").unwrap();
    assert_eq!(text(&script, keys), "F ");
    script.run("LoadBindings(2)").unwrap();
    assert_eq!(text(&script, keys), "G H,J");
    let stored = |set| script.stored_binding_snapshot(set).unwrap();
    let place = |keys: &[&str]| {
        let keys = keys.iter().map(|k| k.to_string()).collect::<Vec<_>>();
        ("PLACE".to_string(), keys)
    };
    assert!(stored(1).contains(&place(&["G", "H"])));
    assert!(stored(2).contains(&place(&["H", "J"])));
}
