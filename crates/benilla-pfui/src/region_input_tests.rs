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
    assert_eq!(log(&script), "enter true,frame leave");
    assert!(script
        .eval::<bool>("return Tex:IsMouseMotionFocus()")
        .unwrap());
    script.mouse_move(170.0, 150.0);
    assert_eq!(log(&script), "leave true,frame enter");
    // A region that propagates motion shares the hover with the frame.
    script.run("Tex:SetPropagateMouseMotion(true)").unwrap();
    script.mouse_move(120.0, 150.0);
    assert_eq!(log(&script), "enter true");
    // Hidden, it leaves with motion false, then its OnHide runs.
    script.run("Tex:Hide()").unwrap();
    assert_eq!(log(&script), "leave false,hide");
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
