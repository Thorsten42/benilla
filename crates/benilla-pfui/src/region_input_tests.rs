//! Scripts and mouse input on textures and font strings (ClassicAPI's `frame/RegionScripts.cpp`,
//! `frame/RegionInput.cpp`): the script slots, the flags, and the hover, press, wheel and
//! visibility the engine runs them from.

use benilla_ui::script::UiScript;

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_screen_size(1024.0, 768.0);
    script
}

fn load(script: &UiScript, xml: &str) {
    let doc = benilla_ui::framexml::parse(xml).expect("parses");
    let report = benilla_ui::loader::load(script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "load: {:?}", report.errors);
}

/// A frame at (100, 100)-(200, 200) taking the mouse, with a texture over its left half.
fn setup(script: &mut UiScript) {
    script
        .run(
            r#"
        Under = CreateFrame("Frame", "Under")
        Under:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        Under:SetWidth(100); Under:SetHeight(100)
        Under:EnableMouse(true)
        Log = {}
        Under:SetScript("OnEnter", function() table.insert(Log, "frame enter") end)
        Under:SetScript("OnLeave", function() table.insert(Log, "frame leave") end)
        Under:SetScript("OnMouseDown", function() table.insert(Log, "frame down") end)
        Tex = Under:CreateTexture(nil, "ARTWORK")
        Tex:SetPoint("BOTTOMLEFT", Under, "BOTTOMLEFT", 0, 0)
        Tex:SetWidth(50); Tex:SetHeight(100)
        Tex:SetScript("OnEnter", function(self, motion) table.insert(Log, "enter " .. tostring(motion)) end)
        Tex:SetScript("OnLeave", function(self, motion) table.insert(Log, "leave " .. tostring(motion)) end)
        Tex:SetScript("OnMouseDown", function(self, button) table.insert(Log, "down " .. button) end)
        Tex:SetScript("OnMouseUp", function(self, button, inside)
          table.insert(Log, "up " .. button .. " " .. tostring(inside))
        end)
        Tex:SetScript("OnHide", function() table.insert(Log, "hide") end)
        Tex:SetScript("OnShow", function() table.insert(Log, "show") end)
    "#,
        )
        .unwrap();
    script.resolve();
}

fn log(script: &UiScript) -> String {
    script
        .eval::<String>("local s = table.concat(Log, ',') Log = {} return s")
        .unwrap()
}

#[test]
fn a_regions_script_slots_answer_as_a_frames() {
    let script = extended();
    script
        .run(
            r#"
        local f = CreateFrame("Frame")
        local t = f:CreateTexture()
        local s = f:CreateFontString()
        for _, r in ipairs({t, s}) do
          assert(r:HasScript("OnEnter") == 1 and r:HasScript("onmousewheel") == 1)
          assert(r:HasScript("OnClick") == nil)
          assert(r:GetScript("OnLoad") == nil)
          local ok, err = pcall(r.GetScript, r, "OnClick")
          assert(not ok and string.find(err, 'doesn\'t have a "OnClick" script'), err)
          assert(not pcall(r.SetScript, r, "OnEnter", 5))
          local calls = {}
          r:SetScript("OnEnter", function() table.insert(calls, 1) end)
          assert(r:HookScript("OnEnter", function() table.insert(calls, 2) end) == true)
          r:GetScript("OnEnter")(r)
          assert(table.getn(calls) == 2 and calls[1] == 1 and calls[2] == 2)
          assert(r:GetScript("OnEnter", 0) == nil)
          assert(r:HookScript("OnEnter", function() end, 2) == false)
          r:SetScript("OnEnter", nil)
          assert(r:GetScript("OnEnter") == nil)
          assert(r:IsMouseEnabled() == false)
        end
    "#,
        )
        .unwrap();
}

#[test]
fn a_regions_input_flags_are_kept() {
    let script = extended();
    script
        .run(
            r#"
        local t = CreateFrame("Frame"):CreateTexture()
        t:EnableMouse(true)
        assert(t:IsMouseEnabled() == true and t:IsMouseMotionEnabled() and t:IsMouseClickEnabled())
        t:SetMouseClickEnabled(false)
        assert(t:IsMouseEnabled() == false and t:IsMouseMotionEnabled() == true)
        t:EnableMouseWheel()
        assert(t:IsMouseWheelEnabled() == false)
        t:EnableMouseWheel(1)
        assert(t:IsMouseWheelEnabled() == true)
        assert(not pcall(t.SetPropagateMouseMotion, t))
        t:SetPropagateMouseMotion("yes")
        assert(t:CanPropagateMouseMotion() == true and t:CanPropagateMouseClicks() == false)
        assert(not pcall(t.SetPassThroughButtons, t, 1))
        t:SetPassThroughButtons("RightButton", "Button4")
        assert(t:IsMouseMotionFocus() == false)
    "#,
        )
        .unwrap();
}

#[test]
fn a_motion_region_takes_the_hover_from_the_frame_under_it() {
    let mut script = extended();
    setup(&mut script);
    script.run("Tex:EnableMouseMotion(true)").unwrap();
    script.mouse_move(170.0, 150.0);
    assert_eq!(log(&script), "frame enter");
    script.mouse_move(120.0, 150.0);
    assert_eq!(
        log(&script),
        "frame leave,enter true",
        "leaves run before enters"
    );
    assert!(script
        .eval::<bool>("return Tex:IsMouseMotionFocus()")
        .unwrap());
    script.mouse_move(170.0, 150.0);
    assert_eq!(log(&script), "leave true,frame enter");
    // A region that propagates motion shares the hover with the frame.
    script.run("Tex:SetPropagateMouseMotion(true)").unwrap();
    script.mouse_move(120.0, 150.0);
    assert_eq!(log(&script), "enter true");
    // Hidden, its OnHide runs, then it leaves with motion false.
    script.run("Tex:Hide()").unwrap();
    assert_eq!(log(&script), "hide,leave false");
    script.run("Tex:Show()").unwrap();
    assert_eq!(log(&script), "show");
    script.run("Under:Hide()").unwrap();
    assert!(log(&script).contains("hide"));
}

#[test]
fn a_click_region_takes_the_press_and_its_release() {
    let mut script = extended();
    setup(&mut script);
    script.run("Tex:SetMouseClickEnabled(true)").unwrap();
    script.mouse_move(120.0, 150.0);
    log(&script);
    script.mouse_button(120.0, 150.0, "LeftButton", true);
    assert_eq!(log(&script), "down LeftButton");
    script.mouse_move(180.0, 150.0);
    script.mouse_button(180.0, 150.0, "LeftButton", false);
    assert!(log(&script).ends_with("up LeftButton false"));
    // A button it lets through goes to the frame.
    script
        .run("Tex:SetPassThroughButtons('RightButton')")
        .unwrap();
    script.mouse_move(120.0, 150.0);
    log(&script);
    script.mouse_button(120.0, 150.0, "RightButton", true);
    assert_eq!(log(&script), "frame down");
    script.mouse_button(120.0, 150.0, "RightButton", false);
}

#[test]
fn a_wheel_region_takes_the_notch() {
    let mut script = extended();
    setup(&mut script);
    script
        .run(
            r#"
        Tex:EnableMouseWheel(true)
        Tex:SetScript("OnMouseWheel", function(self, delta) table.insert(Log, "wheel " .. delta) end)
    "#,
        )
        .unwrap();
    script.mouse_move(120.0, 150.0);
    log(&script);
    assert_eq!(
        script.mouse_wheel(120.0, 150.0, -2.0),
        benilla_ui::script::WheelWalk::Frame
    );
    assert_eq!(log(&script), "wheel -1");
}

#[test]
fn a_regions_xml_scripts_load_and_turn_its_input_on() {
    let script = extended();
    load(
        &script,
        r#"<Ui>
          <Texture name="ScriptedTemplate" virtual="true">
            <Scripts><OnShow>self.fromTemplate = true</OnShow></Scripts>
          </Texture>
          <Frame name="XmlRegionOwner">
            <Layers><Layer level="ARTWORK">
              <Texture name="XmlRegion" inherits="ScriptedTemplate">
                <Scripts>
                  <OnLoad>self.loaded = (self.loaded or 0) + 1</OnLoad>
                  <OnEnter>self.entered = true</OnEnter>
                  <OnMouseWheel autoEnableInput="false">self.wheeled = true</OnMouseWheel>
                </Scripts>
              </Texture>
            </Layer></Layers>
          </Frame>
          <Frame name="XmlMouseFrame" enableMouseMotion="true" propagateMouseInput="Both"
                 passThroughButtons="RightButton, MiddleButton"/>
        </Ui>"#,
    );
    script
        .run(
            r#"
        assert(XmlRegion.loaded == 1, XmlRegion.loaded)
        assert(XmlRegion:IsMouseMotionEnabled() and XmlRegion:IsMouseClickEnabled())
        assert(XmlRegion:IsMouseWheelEnabled() == false)
        assert(type(XmlRegion:GetScript("OnShow")) == "function")
        assert(XmlMouseFrame:IsMouseMotionEnabled() == true)
        assert(XmlMouseFrame:IsMouseClickEnabled() == false)
        assert(XmlMouseFrame:CanPropagateMouseMotion() and XmlMouseFrame:CanPropagateMouseClicks())
    "#,
        )
        .unwrap();
}

/// ClassicAPI's `SetClipsChildren` (`frame/ClipChildren.cpp`): a child half outside a clipping
/// frame takes the hover only inside it, and its quads carry the frame's rect as their clip.
#[test]
fn a_clipping_frame_clips_its_childrens_draw_and_mouse() {
    let mut script = extended();
    script
        .run(
            r#"
        Clip = CreateFrame("Frame", "Clip")
        Clip:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        Clip:SetWidth(100); Clip:SetHeight(100)
        Kid = CreateFrame("Button", "Kid", Clip)
        Kid:SetPoint("BOTTOMLEFT", Clip, "BOTTOMLEFT", 50, 50)
        Kid:SetWidth(100); Kid:SetHeight(100)
        KidTex = Kid:CreateTexture(nil, "ARTWORK")
        KidTex:SetAllPoints(Kid)
        KidTex:SetTexture(1, 1, 1)
        Log = {}
        Kid:SetScript("OnEnter", function() table.insert(Log, "enter") end)
        Kid:SetScript("OnLeave", function() table.insert(Log, "leave") end)
    "#,
        )
        .unwrap();
    script.resolve();
    script.mouse_move(220.0, 170.0);
    assert_eq!(
        log(&script),
        "enter",
        "unclipped, the overhang takes the hover"
    );
    script.run("Clip:SetClipsChildren(true)").unwrap();
    script.resolve();
    script.mouse_move(225.0, 175.0);
    assert_eq!(log(&script), "leave");
    script.mouse_move(170.0, 170.0);
    assert_eq!(log(&script), "enter");
    script.mouse_move(200.0, 170.0);
    assert_eq!(log(&script), "", "the clip's edge is inside");
    let tex = script
        .extract()
        .into_iter()
        .find(|q| {
            matches!(q.content, benilla_ui::script::QuadContent::Texture { .. })
                && q.rect.is_some_and(|r| (r.left - 150.0).abs() < 0.01)
        })
        .expect("the child's texture draws");
    let clip = tex.clip.expect("clipped");
    for (got, want) in [
        (clip.left, 100.0),
        (clip.bottom, 100.0),
        (clip.right, 200.0),
        (clip.top, 200.0),
    ] {
        assert!((got - want).abs() < 0.01, "clip {clip:?}");
    }
    script.run("Clip:SetClipsChildren(false)").unwrap();
    script.resolve();
    script.mouse_move(225.0, 175.0);
    assert_eq!(log(&script), "", "still on the child, now unclipped");
}

/// ClassicAPI's motion focus list (`frame/MotionFocus.cpp`): a frame that propagates motion takes
/// the frame under it into the hover; a frame that stays in the list gets no second enter; a frame
/// with motion off is passed over by the hover but keeps its clicks.
#[test]
fn motion_propagates_to_the_frame_below_and_motion_off_passes_the_hover() {
    let mut script = extended();
    script
        .run(
            r#"
        Log = {}
        local function frame(name, parent, x, y, w)
          local f = CreateFrame("Frame", name, parent)
          f:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", x, y)
          f:SetWidth(w); f:SetHeight(w)
          f:EnableMouse(true)
          f:SetScript("OnEnter", function() table.insert(Log, name .. " enter") end)
          f:SetScript("OnLeave", function() table.insert(Log, name .. " leave") end)
          f:SetScript("OnMouseDown", function() table.insert(Log, name .. " down") end)
          return f
        end
        Below = frame("Below", nil, 100, 100, 200)
        Above = frame("Above", Below, 150, 150, 50)
        Above:SetFrameLevel(Below:GetFrameLevel() + 2)
        Above:SetPropagateMouseMotion(true)
    "#,
        )
        .unwrap();
    script.resolve();
    script.mouse_move(170.0, 170.0);
    assert_eq!(log(&script), "Above enter,Below enter");
    assert_eq!(
        script
            .eval::<String>(
                "local f = GetMouseFoci() return #f .. ' ' .. f[1]:GetName() .. ' ' .. f[2]:GetName() .. ' ' .. tostring(Below:IsMouseMotionFocus())"
            )
            .unwrap(),
        "2 Above Below true"
    );
    script.mouse_move(120.0, 120.0);
    assert_eq!(log(&script), "Above leave", "Below stays in the list");
    script.mouse_move(170.0, 170.0);
    assert_eq!(log(&script), "Above enter");
    script.mouse_move(400.0, 400.0);
    assert_eq!(log(&script), "Above leave,Below leave");
    script
        .run("Above:SetPropagateMouseMotion(false) Above:SetMouseMotionEnabled(false)")
        .unwrap();
    script.mouse_move(170.0, 170.0);
    assert_eq!(
        log(&script),
        "Below enter",
        "motion off: the hover passes Above"
    );
    script.mouse_button(170.0, 170.0, "LeftButton", true);
    assert_eq!(log(&script), "Above down", "its clicks stay on");
}

/// `SetPropagateKeyboardInput`: the top frame's key script runs and the walk goes on to the frame
/// below, which then owns the key and gets its up; off again, the top frame takes the key alone.
#[test]
fn a_frame_that_propagates_keys_passes_them_to_the_frame_below() {
    let mut script = extended();
    script
        .run(
            r#"
        Log = {}
        local function frame(name, level)
          local f = CreateFrame("Frame", name, UIParent)
          f:SetFrameLevel(level)
          f:EnableKeyboard(true)
          f:SetScript("OnKeyDown", function() table.insert(Log, name .. " down " .. arg1) end)
          f:SetScript("OnKeyUp", function() table.insert(Log, name .. " up " .. arg1) end)
          return f
        end
        Low = frame("Low", 2)
        High = frame("High", 8)
        High:SetPropagateKeyboardInput(true)
    "#,
        )
        .unwrap();
    script.resolve();
    assert_eq!(format!("{:?}", script.key_down("A")), "Frame");
    assert_eq!(log(&script), "High down A,Low down A");
    script.key_up("A");
    assert_eq!(
        log(&script),
        "Low up A",
        "the frame that took the key owns it"
    );
    assert_eq!(
        script
            .eval::<String>("return tostring(High:GetPropagateKeyboardInput())")
            .unwrap(),
        "true"
    );
    script.run("Low:Hide()").unwrap();
    script.resolve();
    assert_eq!(
        format!("{:?}", script.key_down("B")),
        "Declined",
        "with nothing below, the key reaches the bindings"
    );
    assert_eq!(log(&script), "High down B");
    script.run("High:SetPropagateKeyboardInput()").unwrap();
    assert_eq!(format!("{:?}", script.key_down("C")), "Frame");
    assert_eq!(log(&script), "High down C");
}

/// `SetMotionScriptsWhileDisabled`: a disabled button runs its bare `OnEnter`/`OnLeave` on hover,
/// and the notify on the disabled side of `Disable()`/`Enable()` while hovered; without it, none.
#[test]
fn a_disabled_button_runs_its_motion_scripts_when_asked() {
    let mut script = extended();
    script
        .run(
            r#"
        Log = {}
        B = CreateFrame("Button", "B", UIParent)
        B:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        B:SetWidth(50); B:SetHeight(50)
        B:SetScript("OnEnter", function() table.insert(Log, "enter") end)
        B:SetScript("OnLeave", function() table.insert(Log, "leave") end)
        B:Disable()
    "#,
        )
        .unwrap();
    script.resolve();
    script.mouse_move(120.0, 120.0);
    script.mouse_move(400.0, 400.0);
    assert_eq!(log(&script), "", "a disabled button runs neither script");
    script.run("B:SetMotionScriptsWhileDisabled(true)").unwrap();
    script.mouse_move(120.0, 120.0);
    assert_eq!(log(&script), "enter");
    script.run("B:Enable()").unwrap();
    assert_eq!(
        log(&script),
        "leave,enter",
        "the leave runs disabled, the enter enabled"
    );
    script.run("B:Disable()").unwrap();
    assert_eq!(
        log(&script),
        "leave,enter",
        "the leave runs enabled, the enter disabled"
    );
    script.mouse_move(400.0, 400.0);
    assert_eq!(log(&script), "leave");
    assert_eq!(
        script
            .eval::<String>(
                "local a = B:GetMotionScriptsWhileDisabled() B:SetMotionScriptsWhileDisabled() return tostring(a) .. ' ' .. tostring(B:GetMotionScriptsWhileDisabled())"
            )
            .unwrap(),
        "true false"
    );
}

/// `RegisterForMouse`: a press of a button not registered skips the button's slot, a release not
/// registered skips its release, `OnMouseUp` needs the press registered too, and a bad name raises.
#[test]
fn register_for_mouse_gates_the_buttons_press_and_release() {
    let mut script = extended();
    script
        .run(
            r#"
        Log = {}
        B = CreateFrame("Button", "B", UIParent)
        B:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        B:SetWidth(50); B:SetHeight(50)
        B:RegisterForClicks("LeftButtonUp", "LeftButtonDown", "RightButtonUp", "RightButtonDown",
          "MiddleButtonUp", "MiddleButtonDown")
        B:SetScript("OnMouseDown", function() table.insert(Log, "down " .. arg1) end)
        B:SetScript("OnMouseUp", function() table.insert(Log, "up " .. arg1) end)
        B:SetScript("OnClick", function() table.insert(Log, "click " .. arg1) end)
        B:RegisterForMouse("LeftButtonDown", "leftbuttonup", "RightButtonUp")
    "#,
        )
        .unwrap();
    script.resolve();
    script.mouse_move(120.0, 120.0);
    script.mouse_button(120.0, 120.0, "LeftButton", true);
    script.mouse_button(120.0, 120.0, "LeftButton", false);
    assert_eq!(
        log(&script),
        "down LeftButton,click LeftButton,up LeftButton,click LeftButton"
    );
    script.mouse_button(120.0, 120.0, "RightButton", true);
    script.mouse_button(120.0, 120.0, "RightButton", false);
    assert_eq!(
        log(&script),
        "",
        "no press slot, so nothing pushed the button for the release's click, and no OnMouseUp \
         without the press registered"
    );
    script.run("B:RegisterForMouse()").unwrap();
    script.mouse_button(120.0, 120.0, "LeftButton", true);
    script.mouse_button(120.0, 120.0, "LeftButton", false);
    assert_eq!(log(&script), "", "nothing registered");
    script
        .run("B:RegisterForMouse('AnyDown', 'AnyUp')")
        .unwrap();
    script.mouse_button(120.0, 120.0, "MiddleButton", true);
    script.mouse_button(120.0, 120.0, "MiddleButton", false);
    assert_eq!(
        log(&script),
        "down MiddleButton,click MiddleButton,up MiddleButton,click MiddleButton"
    );
    assert_eq!(
        script
            .eval::<String>(
                "local ok, e = pcall(B.RegisterForMouse, B, 'LeftButton') return tostring(ok) .. ' ' .. e"
            )
            .unwrap(),
        "false Usage: self:RegisterForMouse([button1, ...])"
    );
}

/// `RegisterForClicks("AnyUp")` and `"AnyDown"` stand for all five buttons (`frame/ClickMask.cpp`),
/// where 1.12's method knows neither name and leaves the button without a click; the XML
/// attribute `registerForClicks` takes the same names.
#[test]
fn a_button_takes_the_clicks_of_every_mouse_button_by_one_name() {
    const BUTTONS: [&str; 5] = [
        "LeftButton",
        "RightButton",
        "MiddleButton",
        "Button4",
        "Button5",
    ];
    let click = |script: &mut UiScript| {
        script.mouse_move(120.0, 120.0);
        for button in BUTTONS {
            script.mouse_button(120.0, 120.0, button, true);
            script.run("table.insert(Log, '|')").unwrap();
            script.mouse_button(120.0, 120.0, button, false);
        }
        log(script)
    };
    let mut script = extended();
    script
        .run(
            r#"
        Log = {}
        B = CreateFrame("Button", "B", UIParent)
        B:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        B:SetWidth(50); B:SetHeight(50)
        B:SetScript("OnClick", function() table.insert(Log, arg1) end)
        B:RegisterForClicks("AnyUp")
    "#,
        )
        .unwrap();
    script.resolve();
    let released = "|,LeftButton,|,RightButton,|,MiddleButton,|,Button4,|,Button5";
    assert_eq!(click(&mut script), released);
    script.run("B:RegisterForClicks('anydown')").unwrap();
    let pressed = "LeftButton,|,RightButton,|,MiddleButton,|,Button4,|,Button5,|";
    assert_eq!(click(&mut script), pressed);
    // Beside a plain name, and with an argument after it that ends the list.
    script
        .run("B:RegisterForClicks('LeftButtonDown', 'AnyUp', nil)")
        .unwrap();
    assert_eq!(click(&mut script), format!("LeftButton,{released}"));
    script.run("B:RegisterForClicks()").unwrap();
    assert_eq!(click(&mut script), "|,|,|,|,|", "no name, no click");
    script.run("B:Hide()").unwrap();

    for (names, clicks) in [
        ("AnyUp", released.to_string()),
        (
            "LeftButtonDown, RightButtonUp Whatever",
            "LeftButton,|,|,RightButton,|,|,|".to_string(),
        ),
        ("Whatever", "|,|,|,|,|".to_string()),
    ] {
        let mut script = extended();
        script.run("Log = {}").unwrap();
        load(
            &script,
            &format!(
                r#"<Ui><Button name="FromXml" registerForClicks="{names}">
                <Size><AbsDimension x="50" y="50"/></Size>
                <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="100" y="100"/></Offset></Anchor></Anchors>
                <Scripts><OnClick>table.insert(Log, arg1)</OnClick></Scripts>
                </Button></Ui>"#
            ),
        );
        script.resolve();
        assert_eq!(click(&mut script), clicks, "registerForClicks={names}");
        assert!(script.errors().is_empty(), "{:?}", script.errors());
    }
}

/// `frame/RegionScripts.cpp`: while its frame loads a region's show and hide run nothing. The
/// frame's nested frames load after that (`0x76a2ff`, `0x76a060`), so what they do is heard.
#[test]
fn a_loading_frames_regions_hear_no_show_or_hide() {
    let mut script = extended();
    setup(&mut script);
    let doc = benilla_ui::framexml::parse(
        r#"<Ui>
          <Frame name="Slow" parent="Under">
            <Layers><Layer><Texture parentKey="Art"><Scripts>
              <OnLoad>self:Hide() self:Show() Loaded = true</OnLoad>
              <OnShow>table.insert(Log, "art show")</OnShow>
              <OnHide>table.insert(Log, "art hide")</OnHide>
            </Scripts></Texture></Layer></Layers>
            <Frames><Frame><Scripts><OnLoad>
              Quiet = Loaded and table.getn(Log) == 0
              local art = this:GetParent().Art
              art:Hide() art:Show()
            </OnLoad></Scripts></Frame></Frames>
          </Frame>
        </Ui>"#,
    )
    .unwrap();
    let report = benilla_ui::loader::load(&script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    script.run("assert(Quiet)").unwrap();
    assert_eq!(log(&script), "art hide,art show");
}

/// `frame/RegionVisibility.cpp`: a region that changes its owner is told once, at the end, and only
/// when it draws where it did not or the other way round.
#[test]
fn a_region_moved_between_owners_hears_whether_it_still_draws() {
    let mut script = extended();
    setup(&mut script);
    script
        .run(
            r#"
        Shown = CreateFrame("Frame"); Hidden = CreateFrame("Frame"); Hidden:Hide()
        Tex:SetParent(Shown)
    "#,
        )
        .unwrap();
    assert_eq!(log(&script), "");
    script.run("Tex:SetParent(Hidden)").unwrap();
    assert_eq!(log(&script), "hide");
    script
        .run("Tex:Hide(); Tex:Show(); Tex:SetParent(Shown)")
        .unwrap();
    assert_eq!(log(&script), "show");
    script.run("Tex:SetParent(nil)").unwrap();
    assert_eq!(log(&script), "hide");
    script
        .run("Tex:Hide(); Tex:SetParent(Shown); Tex:Show(); Tex:Show()")
        .unwrap();
    assert_eq!(log(&script), "show");
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// The engine's own switches are told too: a button's state textures as the press and the release
/// turn them, after the button's own scripts (`0x7792b1`, `0x7793de`).
#[test]
fn a_buttons_state_textures_hear_the_press() {
    let mut script = extended();
    script
        .run(
            r#"
        Log = {}
        Press = CreateFrame("Button", "Press")
        Press:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        Press:SetWidth(100); Press:SetHeight(100)
        Press:SetNormalTexture("Interface\\Icons\\A")
        Press:SetPushedTexture("Interface\\Icons\\B")
        for name, texture in pairs({ normal = Press:GetNormalTexture(), pushed = Press:GetPushedTexture() }) do
          local who = name
          texture:SetScript("OnShow", function() table.insert(Log, who .. " show") end)
          texture:SetScript("OnHide", function() table.insert(Log, who .. " hide") end)
        end
        Press:SetScript("OnMouseDown", function() table.insert(Log, "down") end)
        Press:SetScript("OnMouseUp", function() table.insert(Log, "up") end)
        Press:SetScript("OnClick", function() table.insert(Log, "click") end)
    "#,
        )
        .unwrap();
    script.resolve();
    script.mouse_move(150.0, 150.0);
    script.mouse_button(150.0, 150.0, "LeftButton", true);
    script.tick(0.1);
    assert_eq!(log(&script), "down,normal hide,pushed show");
    script.mouse_button(150.0, 150.0, "LeftButton", false);
    script.tick(0.1);
    assert_eq!(log(&script), "up,click,pushed hide,normal show");
    script.run("Press:Hide()").unwrap();
    assert_eq!(log(&script), "normal hide");
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}
