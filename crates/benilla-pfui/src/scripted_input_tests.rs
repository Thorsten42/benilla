//! Mouse input a script makes (ClassicAPI's `frame/ScriptedInput.cpp`), the highlight lock of every
//! frame (`frame/HighlightLock.cpp`) and the two events that name what a press goes to
//! (`frame/MouseInput.cpp`).

use benilla_ui::script::{ExtractedQuad, QuadContent, UiScript};

/// A button and a plain frame side by side at (100, 100) and (300, 100), each 100 by 40, every
/// mouse script of both told to `Log`.
fn setup() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_screen_size(1024.0, 768.0);
    script
        .run(
            r#"
        Log = {}
        function tell(name) return function(self, ...)
            local line = name
            for i = 1, arg.n do line = line .. " " .. tostring(arg[i]) end
            table.insert(Log, line)
        end end
        function log() local s = table.concat(Log, ",") Log = {} return s end
        function place(f, x)
            f:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", x, 100)
            f:SetWidth(100) f:SetHeight(40)
            f:EnableMouse(true)
            for _, name in ipairs({ "OnEnter", "OnLeave", "OnMouseDown", "OnMouseUp" }) do
                f:SetScript(name, tell(name))
            end
        end
        Press = CreateFrame("Button", "Press")
        place(Press, 100)
        Press:SetScript("OnClick", tell("OnClick"))
        Plain = CreateFrame("Frame", "Plain")
        place(Plain, 300)
    "#,
        )
        .unwrap();
    script.resolve();
    script
}

fn log(script: &UiScript) -> String {
    script.eval::<String>("return log()").unwrap()
}

/// How many textures draw.
fn drawn(script: &UiScript) -> usize {
    let texture = |q: &ExtractedQuad| matches!(q.content, QuadContent::Texture { .. });
    script.extract().iter().filter(|q| texture(q)).count()
}

#[test]
fn a_script_enters_leaves_and_clicks_a_button() {
    let mut script = setup();
    script
        .run(
            r#"
        Press:FocusEnter()
        assert(log() == "OnEnter true")
        Press:FocusExit(false)
        assert(log() == "OnLeave false")
        Press:FocusEnter(nil) Press:FocusExit(0)
        assert(log() == "OnEnter true,OnLeave true", "any value but false")
        assert(table.getn(GetMouseFoci()) == 0, "the hover stays as it is")

        Press:MouseDown()
        assert(Press:GetButtonState() == "PUSHED" and log() == "OnMouseDown LeftButton")
        Press:MouseUp()
        assert(Press:GetButtonState() == "NORMAL")
        local all = log()
        assert(all == "OnMouseUp LeftButton true,OnClick LeftButton false", all)

        -- A button that is not registered for clicks of the right one runs its scripts alone.
        Press:MouseDown("rightbutton") Press:MouseUp("Button2")
        all = log()
        assert(all == "OnMouseDown RightButton,OnMouseUp RightButton true", all)
        Press:RegisterForClicks("RightButtonDown")
        Press:MouseDown("RightButton")
        all = log()
        assert(all == "OnMouseDown RightButton,OnClick RightButton true", all)
        Press:MouseUp("RightButton") log()
        Press:MouseDown("Thumb") Press:MouseUp(7)
        all = log()
        assert(all == "OnMouseDown UNKNOWN,OnMouseUp UNKNOWN true", all)

        -- A disabled one takes no enter and no click.
        Press:Disable()
        Press:FocusEnter()
        assert(log() == "")
    "#,
        )
        .unwrap();
    // A press under way keeps its frame.
    script.run("Press:Enable() log()").unwrap();
    script.mouse_move(350.0, 120.0);
    script.mouse_button(350.0, 120.0, "LeftButton", true);
    script
        .run("log() Press:MouseDown() Press:MouseUp()")
        .unwrap();
    log(&script);
    script.mouse_button(350.0, 120.0, "LeftButton", false);
    assert_eq!(log(&script), "OnMouseUp LeftButton true");
}

#[test]
fn a_region_runs_its_own_scripts() {
    let script = setup();
    script
        .run(
            r#"
        local t, s = Plain:CreateTexture(), Plain:CreateFontString()
        for _, r in ipairs({ t, s }) do
            r:FocusEnter() r:FocusExit() r:MouseDown() r:MouseUp()
            assert(log() == "", "no script, and nothing of its frame's")
            for _, name in ipairs({ "OnEnter", "OnLeave", "OnMouseDown", "OnMouseUp" }) do
                r:SetScript(name, tell(name))
            end
            r:FocusEnter(false) r:FocusExit() r:MouseDown("MiddleButton") r:MouseUp("x")
            local all = log()
            assert(all == "OnEnter false,OnLeave true,OnMouseDown MiddleButton,OnMouseUp UNKNOWN true", all)
        end
        local ok, err = pcall(t.MouseDown, t, {})
        assert(not ok and string.find(err, "bad argument #2 to '?' (Usage: self:MouseDown([button]))", 1, true), err)
    "#,
        )
        .unwrap();
}

#[test]
fn a_scripted_press_takes_a_slider_and_a_text_box() {
    let mut script = setup();
    script
        .run(
            r#"
        Bar = CreateFrame("Slider", "Bar")
        Bar:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 500, 100)
        Bar:SetWidth(110) Bar:SetHeight(20)
        Bar:SetOrientation("HORIZONTAL")
        Bar:SetThumbTexture("Interface\\Thumb")
        Bar:GetThumbTexture():SetWidth(10) Bar:GetThumbTexture():SetHeight(20)
        Bar:SetMinMaxValues(0, 100) Bar:SetValue(0)
        Box = CreateFrame("EditBox", "Box")
        Box:SetAutoFocus(false)
        Box:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 700, 100)
        Box:SetWidth(100) Box:SetHeight(20)
    "#,
        )
        .unwrap();
    script.resolve();
    script
        .run(
            r#"
        Bar:MouseDown()
        assert(math.abs(Bar:GetValue() - 50) < 1 and Bar:IsDraggingThumb(), Bar:GetValue())
        Plain:MouseUp()
        assert(Bar:IsDraggingThumb(), "another frame's release leaves it")
        Bar:MouseUp()
        assert(not Bar:IsDraggingThumb())
        Box:MouseDown()
        assert(Box:HasFocus())
        Box:MouseUp()
    "#,
        )
        .unwrap();
}

#[test]
fn a_locked_highlight_stays_through_the_hover() {
    let mut script = setup();
    script
        .run(
            r#"
        for _, f in ipairs({ Plain, Press }) do
            local t = f:CreateTexture(nil, "HIGHLIGHT")
            t:SetTexture(1, 1, 1) t:SetAllPoints()
        end
    "#,
        )
        .unwrap();
    script.resolve();
    assert_eq!(drawn(&script), 0);
    for frame in ["Plain", "Press"] {
        script
            .run(&format!(
                "f = {frame}
                assert(f:IsHighlightLocked() == false)
                f:LockHighlight()
                assert(f:IsHighlightLocked() == true)"
            ))
            .unwrap();
        assert_eq!(drawn(&script), 1, "{frame}");
        script
            .run("f:FocusEnter() f:FocusExit() f:SetHighlightLocked(true)")
            .unwrap();
        assert_eq!(drawn(&script), 1, "{frame} left while locked");
        script.run("f:FocusEnter() f:UnlockHighlight()").unwrap();
        assert_eq!(drawn(&script), 0, "{frame}: only the real hover keeps it");
        script
            .run("f:SetHighlightLocked(1) f:SetHighlightLocked(false)")
            .unwrap();
        assert_eq!(drawn(&script), 0, "{frame}");
    }
    script.mouse_move(350.0, 120.0);
    assert_eq!(drawn(&script), 1, "the hover's own");
    script
        .run("Plain:LockHighlight() Plain:UnlockHighlight()")
        .unwrap();
    assert_eq!(drawn(&script), 1, "the cursor is over it");
    script
        .run(
            r#"
        local ok, err = pcall(Plain.SetHighlightLocked, Plain)
        assert(not ok and string.find(err, "Usage: self:SetHighlightLocked(locked)", 1, true), err)
        Plain:LockHighlight() Plain:SetToDefaults()
        assert(Plain:IsHighlightLocked() == false)
    "#,
        )
        .unwrap();
}

#[test]
fn a_press_and_a_release_name_what_they_go_to_before_its_script() {
    let mut script = setup();
    script
        .run(
            r#"
        WorldFrame = CreateFrame("WorldFrame", "WorldFrame") WorldFrame:SetAllPoints()
        WorldFrame:EnableMouse(true)
        Tex = Plain:CreateTexture(nil, "ARTWORK")
        Tex:SetPoint("BOTTOMLEFT", Plain, "BOTTOMLEFT", 0, 0)
        Tex:SetWidth(50) Tex:SetHeight(40)
        Tex:EnableMouse(true)
        Tex:SetScript("OnMouseDown", tell("tex down")) Tex:SetScript("OnMouseUp", tell("tex up"))
        local f = CreateFrame("Frame")
        f:RegisterEvent("GLOBAL_REGION_MOUSE_DOWN") f:RegisterEvent("GLOBAL_REGION_MOUSE_UP")
        f:SetScript("OnEvent", function(self, event, region, button)
            local name = region == nil and "nil" or region == Tex and "Tex" or region:GetName()
            table.insert(Log, (event == "GLOBAL_REGION_MOUSE_DOWN" and "v " or "^ ") .. name .. " " .. button)
        end)
    "#,
        )
        .unwrap();
    script.resolve();
    let mut click = |x: f32, button: &str| {
        script.mouse_move(x, 120.0);
        script.run("Log = {}").unwrap();
        script.mouse_button(x, 120.0, button, true);
        script.mouse_button(x, 120.0, button, false);
        log(&script)
    };
    assert_eq!(
        click(380.0, "RightButton"),
        "v Plain RightButton,OnMouseDown RightButton,^ Plain RightButton,OnMouseUp RightButton true"
    );
    assert_eq!(
        click(320.0, "LeftButton"),
        "v Tex LeftButton,tex down LeftButton,^ Tex LeftButton,tex up LeftButton true"
    );
    assert_eq!(
        click(900.0, "LeftButton"),
        "v nil LeftButton,^ nil LeftButton",
        "the world"
    );
}
