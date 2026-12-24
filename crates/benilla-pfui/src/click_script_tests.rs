//! `frame/ClickEvents.cpp`, `frame/ScriptArgs.cpp` and `frame/ExtraScripts.cpp`: `PreClick` and
//! `PostClick` around a button's click, the value a handler with parameters gets after the
//! script's own, and which frame type takes which of the DLL's scripts.

use benilla_ui::script::UiScript;

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_screen_size(1024.0, 768.0);
    script
        .run(
            r#"
        Log = {}
        -- What a handler got: its name, then each value after the frame.
        function Note(name, self, ...)
          local line = name .. (self == this and "" or "!")
          for i = 1, select('#', ...) do line = line .. " " .. tostring((select(i, ...))) end
          table.insert(Log, line)
        end
        function Took()
          local log = table.concat(Log, ", ")
          Log = {}
          return log
        end
        -- A button at (100, 100), 100 by 100, with the three click scripts.
        function Bracketed(kind, name)
          local button = CreateFrame(kind or "Button", name)
          button:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
          button:SetWidth(100); button:SetHeight(100)
          for _, name in ipairs({ "PreClick", "OnClick", "PostClick" }) do
            local script = name
            button:SetScript(name, function(self, ...) Note(script, self, ...) end)
          end
          return button
        end
    "#,
        )
        .unwrap();
    script
}

fn took(script: &UiScript) -> String {
    assert!(script.errors().is_empty(), "{:?}", script.errors());
    script.eval("return Took()").unwrap()
}

fn click_at(script: &mut UiScript, x: f32, y: f32, button: &str) {
    script.mouse_move(x, y);
    script.mouse_button(x, y, button, true);
    script.mouse_button(x, y, button, false);
}

#[test]
fn a_click_runs_its_three_scripts_in_order() {
    let script = extended();
    script
        .run(
            r#"
        Box = Bracketed()
        Box:Click("RightButton")
        Scripted = Took()
        Box:Click("Fnord")
        Unknown = Took()
        Box:SetScript("OnClick", nil)
        Box:Click()
        NoOnClick = Took()
        Box:SetScript("PreClick", nil)
        Box:Click()
        PostOnly = Took()
    "#,
        )
        .unwrap();
    for (name, expected) in [
        (
            "Scripted",
            "PreClick RightButton false, OnClick RightButton false, PostClick RightButton false",
        ),
        (
            "Unknown",
            "PreClick UNKNOWN false, OnClick UNKNOWN false, PostClick UNKNOWN false",
        ),
        (
            "NoOnClick",
            "PreClick LeftButton false, PostClick LeftButton false",
        ),
        ("PostOnly", "PostClick LeftButton false"),
    ] {
        let got: String = script.eval(&format!("return {name}")).unwrap();
        assert_eq!(got, expected, "{name}");
    }
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// A scripted click of a disabled button runs the two around the engine's click, which runs
/// nothing; the engine reads the state again after `PreClick`.
#[test]
fn a_disabled_button_runs_the_scripts_around_its_click() {
    let script = extended();
    script
        .run(
            r#"
        Box = Bracketed()
        Box:Disable()
        Box:Click()
        Disabled = Took()
        Box:SetScript("PreClick", function(self) self:Enable() end)
        Box:Click()
        EnabledByPreClick = Took()
        Box:SetScript("PreClick", function(self) self:Disable() end)
        Box:Click()
        DisabledByPreClick = Took()
    "#,
        )
        .unwrap();
    let read = |name: &str| -> String { script.eval(&format!("return {name}")).unwrap() };
    assert_eq!(
        read("Disabled"),
        "PreClick LeftButton false, PostClick LeftButton false"
    );
    assert_eq!(
        read("EnabledByPreClick"),
        "OnClick LeftButton false, PostClick LeftButton false"
    );
    assert_eq!(read("DisabledByPreClick"), "PostClick LeftButton false");
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// A click of the same button from inside its own scripts runs the engine's click alone; another
/// button's runs all three, and the outer click's button name comes back after it.
#[test]
fn a_click_inside_a_click() {
    let script = extended();
    script
        .run(
            r#"
        Outer, Inner = Bracketed(), Bracketed()
        Outer:SetScript("PreClick", function(self, button)
          Note("PreClick", self, GetMouseButtonClicked())
          self:Click("RightButton")
          Note("PreClick", self, GetMouseButtonClicked())
        end)
        Outer:Click("LeftButton")
        Same = Took()
        Outer:SetScript("PreClick", function(self, button)
          Inner:Click("MiddleButton", true)
          Note("PreClick", self, GetMouseButtonClicked())
        end)
        Outer:Click("LeftButton")
        Other = Took()
        Outside = tostring(GetMouseButtonClicked())
    "#,
        )
        .unwrap();
    let read = |name: &str| -> String { script.eval(&format!("return {name}")).unwrap() };
    assert_eq!(
        read("Same"),
        "PreClick LeftButton, OnClick RightButton false, PreClick LeftButton, \
         OnClick LeftButton false, PostClick LeftButton false"
    );
    assert_eq!(
        read("Other"),
        "PreClick MiddleButton true, OnClick MiddleButton true, PostClick MiddleButton true, \
         PreClick LeftButton, OnClick LeftButton false, PostClick LeftButton false"
    );
    assert_eq!(read("Outside"), "nil");
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// A CheckButton turns over before its scripts run.
#[test]
fn a_check_buttons_pre_click_reads_the_new_state() {
    let script = extended();
    script
        .run(
            r#"
        Box = Bracketed("CheckButton")
        for _, name in ipairs({ "PreClick", "OnClick", "PostClick" }) do
          local script = name
          Box:SetScript(name, function(self) Note(script, self, self:GetChecked()) end)
        end
        Box:Click(); Box:Click()
    "#,
        )
        .unwrap();
    assert_eq!(
        took(&script),
        "PreClick 1, OnClick 1, PostClick 1, PreClick nil, OnClick nil, PostClick nil"
    );
}

/// `down` is true for the click of a press, false for a release's, and `Click`'s second argument
/// for a scripted one, read as the engine reads a flag.
#[test]
fn a_click_says_whether_the_button_went_down() {
    let mut script = extended();
    script
        .run(r#"Box = Bracketed(); Box:RegisterForClicks("AnyDown", "AnyUp")"#)
        .unwrap();
    script.resolve();
    script.mouse_move(150.0, 150.0);
    script.mouse_button(150.0, 150.0, "LeftButton", true);
    assert_eq!(
        took(&script),
        "PreClick LeftButton true, OnClick LeftButton true, PostClick LeftButton true"
    );
    script.mouse_button(150.0, 150.0, "LeftButton", false);
    assert_eq!(
        took(&script),
        "PreClick LeftButton false, OnClick LeftButton false, PostClick LeftButton false"
    );
    for (argument, down) in [
        ("", "false"),
        (", true", "true"),
        (", 1", "true"),
        (", 'yes'", "true"),
        (", 0", "false"),
        (", 'off'", "false"),
        (", nil", "false"),
        (", {}", "false"),
    ] {
        script
            .run(&format!(
                "Box:SetScript('PreClick', nil); Box:SetScript('PostClick', nil)
                 Box:Click('LeftButton'{argument})"
            ))
            .unwrap();
        assert_eq!(
            took(&script),
            format!("OnClick LeftButton {down}"),
            "{argument}"
        );
    }
}

/// A double click runs neither script; the click before it ran both.
#[test]
fn a_double_click_runs_its_own_script_alone() {
    let mut script = extended();
    script
        .run(
            r#"
        Box = Bracketed()
        Box:SetScript("OnDoubleClick", function(self, ...)
          Note("OnDoubleClick", self, ...)
          Note("clicked", self, GetMouseButtonClicked())
        end)
    "#,
        )
        .unwrap();
    script.resolve();
    click_at(&mut script, 150.0, 150.0, "LeftButton");
    click_at(&mut script, 150.0, 150.0, "LeftButton");
    assert_eq!(
        took(&script),
        "PreClick LeftButton false, OnClick LeftButton false, PostClick LeftButton false, \
         OnDoubleClick LeftButton, clicked LeftButton"
    );
}

/// `OnMouseUp` says whether the cursor was still over the frame.
#[test]
fn a_release_says_whether_it_was_inside() {
    let mut script = extended();
    script
        .run(
            r#"
        local frame = CreateFrame("Frame")
        frame:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        frame:SetWidth(100); frame:SetHeight(100)
        frame:EnableMouse(true)
        frame:SetScript("OnMouseDown", function(self, ...) Note("down", self, ...) end)
        frame:SetScript("OnMouseUp", function(self, ...) Note("up", self, ...) end)
    "#,
        )
        .unwrap();
    script.resolve();
    click_at(&mut script, 150.0, 150.0, "LeftButton");
    script.mouse_button(150.0, 150.0, "RightButton", true);
    script.mouse_move(400.0, 400.0);
    script.mouse_button(400.0, 400.0, "RightButton", false);
    assert_eq!(
        took(&script),
        "down LeftButton, up LeftButton true, down RightButton, up RightButton false"
    );
}

/// The value after the script's own goes to a handler that takes arguments, as the next `argN`
/// too. A handler written for 1.12 keeps its globals, a hook's wrapper is asked for what it calls,
/// and `SetModernScriptArgs(false)` turns it off for all.
#[test]
fn the_value_after_a_scripts_own_goes_to_a_handler_with_parameters() {
    let script = extended();
    script
        .run(
            r#"
        Box = CreateFrame("Button")
        arg2 = "before"
        local function old() Note("old", this, arg1, tostring(arg2)) end
        Box:SetScript("OnClick", old)
        Box:Click("LeftButton", true)
        OldHandler = Took()
        Box:SetScript("OnClick", function(self, button, down)
          Note("new", self, button, down, arg1, arg2)
        end)
        Box:Click("LeftButton", true)
        NewHandler = Took()
        Box:SetScript("OnClick", old)
        Box:HookScript("OnClick", old)
        Box:Click("LeftButton", true)
        OldHook = Took()
        Box:SetScript("OnClick", old)
        Box:HookScript("OnClick", function(self, button, down) Note("hook", self, button, down) end)
        Box:Click("LeftButton", true)
        NewHook = Took()
        SetModernScriptArgs(false)
        Box:SetScript("OnClick", function(self, button, down)
          Note("off", this, tostring(self), tostring(down), arg1, tostring(arg2))
        end)
        Box:Click("LeftButton", true)
        Off = Took()
        SetModernScriptArgs(true)
        After = tostring(arg2)
    "#,
        )
        .unwrap();
    let read = |name: &str| -> String { script.eval(&format!("return {name}")).unwrap() };
    assert_eq!(read("OldHandler"), "old LeftButton before");
    assert_eq!(read("NewHandler"), "new LeftButton true LeftButton true");
    assert_eq!(
        read("OldHook"),
        "old LeftButton before, old LeftButton before"
    );
    assert_eq!(
        read("NewHook"),
        "old LeftButton true, hook LeftButton true",
        "one run, one set of globals"
    );
    assert_eq!(read("Off"), "off nil nil LeftButton before");
    assert_eq!(read("After"), "before");
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// Every script the DLL gives a frame, on the types that have it and on no other.
#[test]
fn each_frame_type_has_the_dlls_scripts() {
    let script = extended();
    let types = [
        ("Frame", ""),
        ("Button", "PreClick PostClick"),
        ("CheckButton", "PreClick PostClick"),
        ("EditBox", "OnArrowPressed OnCharComposition"),
        ("Model", "OnModelLoaded OnAnimStarted"),
        ("PlayerModel", "OnModelLoaded OnAnimStarted"),
        ("DressUpModel", "OnModelLoaded OnAnimStarted OnDressModel"),
        ("Slider", "OnMinMaxChanged"),
        ("StatusBar", "OnMinMaxChanged"),
        (
            "GameTooltip",
            "OnTooltipSetItem OnTooltipSetSpell OnTooltipSetUnit OnTooltipSetGameObject \
             OnTooltipSetEquipmentSet OnTooltipSetFrameStack",
        ),
        ("Cooldown", "OnCooldownDone"),
        ("ModelScene", "OnActorEnter OnActorLeave"),
    ];
    let mut every: Vec<&str> = types.iter().flat_map(|(_, s)| s.split(' ')).collect();
    every.retain(|name| !name.is_empty());
    every.sort_unstable();
    every.dedup();
    let common = ["OnEnable", "OnDisable", "OnAttributeChanged"];
    for (kind, own) in types {
        for name in every.iter().copied().chain(common) {
            let has = common.contains(&name) || own.split(' ').any(|s| s == name);
            // Our Cooldown still stands on a Model.
            if kind == "Cooldown" && !has {
                continue;
            }
            let got: bool = script
                .eval(&format!(
                    "Kinds = Kinds or {{}}
                     Kinds.{kind} = Kinds.{kind} or CreateFrame('{kind}')
                     return Kinds.{kind}:HasScript('{name}')"
                ))
                .unwrap();
            assert_eq!(got, has, "{kind} {name}");
            if !has {
                continue;
            }
            // Taken, read back in any case, cleared.
            script
                .run(&format!(
                    "local frame, handler = Kinds.{kind}, function() end
                     frame:SetScript('{name}', handler)
                     assert(frame:GetScript(string.upper('{name}')) == handler, '{kind} {name}')
                     frame:SetScript('{name}', nil)
                     assert(frame:GetScript('{name}') == nil, '{kind} {name} cleared')"
                ))
                .unwrap();
        }
    }
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// A button runs `OnEnable` and `OnDisable` for a call that changes its state, an edit box and a
/// slider for every call.
#[test]
fn enable_and_disable_run_their_scripts() {
    let script = extended();
    for (kind, expected) in [
        ("Button", "off, on, off, on"),
        ("CheckButton", "off, on, off, on"),
        ("EditBox", "on, off, off, on, on, off, on"),
        ("Slider", "on, off, off, on, on, off, on"),
    ] {
        script
            .run(&format!(
                "local frame = CreateFrame('{kind}')
                 frame:SetScript('OnEnable', function(self) Note('on', self) end)
                 frame:SetScript('OnDisable', function(self) Note('off', self) end)
                 frame:Enable(); frame:Disable(); frame:Disable(); frame:Enable(); frame:Enable()
                 frame:SetEnabled(false); frame:SetEnabled(true)"
            ))
            .unwrap();
        assert_eq!(took(&script), expected, "{kind}");
    }
}

/// A broken handler of the DLL's scripts is reported once, and what ran it goes on.
#[test]
fn a_broken_handler_stops_nothing() {
    let mut script = extended();
    script
        .run(
            r#"
        Box = CreateFrame("Button")
        Box:SetScript("OnDisable", function() error("no disable") end)
        Box:SetScript("OnAttributeChanged", function() error("no attribute") end)
        Box:SetScript("PreClick", function() error("no click") end)
        Box:SetScript("OnClick", function() Clicked = true end)
        Box:Disable()
        Box:SetAttribute("unit", "player")
        Box:SetScript("OnDisable", nil)
        Box:Enable()
        Box:Click()
        Done = true
    "#,
        )
        .unwrap();
    assert!(script
        .eval::<bool>("return Done and Clicked and Box:GetAttribute('unit') == 'player'")
        .unwrap());
    let errors = script.take_errors();
    assert_eq!(errors.len(), 3, "{errors:?}");
    for (error, text) in errors
        .iter()
        .zip(["no disable", "no attribute", "no click"])
    {
        assert!(error.contains(text), "{error}");
    }
}

/// XML takes them where it takes the engine's own.
#[test]
fn an_xml_button_takes_the_dlls_scripts() {
    let script = extended();
    let doc = benilla_ui::framexml::parse(
        r#"<Ui>
        <Button name="XmlButton">
          <Scripts>
            <PreClick>Note("PreClick", self, button, down)</PreClick>
            <OnClick>Note("OnClick", this, arg1)</OnClick>
            <PostClick>Note("PostClick", self, button, down)</PostClick>
            <OnEnable>Note("OnEnable", self)</OnEnable>
            <OnDisable>Note("OnDisable", self)</OnDisable>
          </Scripts>
        </Button>
        </Ui>"#,
    )
    .expect("parses");
    let report = benilla_ui::loader::load(&script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "load: {:?}", report.errors);
    script
        .run("XmlButton:Click('LeftButton', true); XmlButton:Disable(); XmlButton:Enable()")
        .unwrap();
    assert_eq!(
        took(&script),
        "PreClick LeftButton true, OnClick LeftButton, PostClick LeftButton true, OnDisable, \
         OnEnable"
    );
}
