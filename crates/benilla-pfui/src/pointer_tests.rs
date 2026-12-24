//! A press and the hover as lists (ClassicAPI's `frame/MouseInput.cpp`, `frame/MotionFocus.cpp`,
//! `frame/RegionInput.cpp`): frames and regions that pass clicks or motion on to what is under
//! them, each one's own release, drag and leave, and what takes one out of either list.

use benilla_ui::script::{PointerTarget, UiScript};

const LEFT: &str = "LeftButton";
const RIGHT: &str = "RightButton";

/// `object(kind, name, size, level)`: a frame with its corner at (100, 100) that takes the mouse
/// and writes what reaches it to `Log`; `region(owner, name)`: a texture over the whole of one.
fn stage() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_screen_size(1024.0, 768.0);
    script
        .run(
            r#"
        Log = {}
        local function hear(object, name, scripts)
          for _, script in ipairs(scripts) do
            local word = string.lower(string.sub(script, 3))
            object:SetScript(script, function(self, a, b)
              local line = name .. " " .. word
              if a ~= nil then line = line .. " " .. tostring(a) end
              if b ~= nil then line = line .. " " .. tostring(b) end
              table.insert(Log, line)
            end)
          end
        end
        function object(kind, name, size, level)
          local f = CreateFrame(kind, name)
          f:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
          f:SetWidth(size); f:SetHeight(size)
          f:SetFrameLevel(level)
          f:EnableMouse(true)
          hear(f, name, {"OnEnter", "OnLeave", "OnHide", "OnMouseDown", "OnMouseUp", "OnDragStart",
            "OnDragStop", "OnReceiveDrag"})
          if kind == "Button" then hear(f, name, {"OnClick"}) end
          return f
        end
        function region(owner, name)
          local t = owner:CreateTexture(name, "ARTWORK")
          t:SetAllPoints(owner)
          t:EnableMouse(true)
          hear(t, name, {"OnEnter", "OnLeave", "OnMouseDown", "OnMouseUp"})
          return t
        end
        function foci()
          local names = {}
          for i, object in ipairs(GetMouseFoci()) do names[i] = object:GetName() end
          return table.concat(names, " ")
        end
    "#,
        )
        .unwrap();
    script
}

fn log(script: &mut UiScript) -> String {
    assert!(script.errors().is_empty(), "{:?}", script.errors());
    script
        .eval::<String>("local s = table.concat(Log, ', ') Log = {} return s")
        .unwrap()
}

fn set(script: &mut UiScript, chunk: &str) {
    script.run(chunk).unwrap();
    script.resolve();
}

fn foci(script: &UiScript) -> String {
    script.eval::<String>("return foci()").unwrap()
}

/// The three frames stacked over one another at (100, 100), the smallest on top.
fn stacked(kind_of_mid: &str) -> UiScript {
    let mut script = stage();
    set(
        &mut script,
        &format!(
            r#"
        Low = object("Frame", "Low", 80, 10)
        Mid = object("{kind_of_mid}", "Mid", 60, 20)
        Top = object("Frame", "Top", 40, 30)
    "#
        ),
    );
    script
}

#[test]
fn a_press_goes_on_past_a_frame_that_propagates_clicks() {
    let mut script = stacked("Frame");
    set(&mut script, "Top:SetPropagateMouseClicks(true)");
    script.mouse_move(120.0, 120.0);
    assert_eq!(
        log(&mut script),
        "Top enter true",
        "clicks alone: the hover does not go on"
    );
    assert_eq!(
        script.mouse_button_to(120.0, 120.0, LEFT, true),
        PointerTarget::Ui
    );
    assert_eq!(
        log(&mut script),
        "Top mousedown LeftButton, Mid mousedown LeftButton",
        "each gets the press, the top one first, and Mid keeps it"
    );
    // Another button goes where the held one went.
    script.mouse_move(400.0, 400.0);
    script.mouse_button(400.0, 400.0, RIGHT, true);
    assert_eq!(
        log(&mut script),
        "Top leave true, Top mousedown RightButton, Mid mousedown RightButton"
    );
    script.mouse_button(400.0, 400.0, LEFT, false);
    script.mouse_button(400.0, 400.0, RIGHT, false);
    assert_eq!(
        log(&mut script),
        "Top mouseup LeftButton false, Mid mouseup LeftButton false, \
         Top mouseup RightButton false, Mid mouseup RightButton false",
        "with `upInside`, off all three"
    );
    // Off again, the top frame keeps the press.
    set(&mut script, "Top:SetPropagateMouseClicks(false)");
    script.mouse_move(120.0, 120.0);
    script.mouse_button(120.0, 120.0, LEFT, true);
    script.mouse_button(120.0, 120.0, LEFT, false);
    assert_eq!(
        log(&mut script),
        "Top enter true, Top mousedown LeftButton, Top mouseup LeftButton true"
    );
}

#[test]
fn a_button_a_press_went_on_to_is_pushed_and_clicks() {
    let mut script = stacked("Button");
    set(&mut script, "Top:SetPropagateMouseClicks(true)");
    script.mouse_move(120.0, 120.0);
    script.mouse_button(120.0, 120.0, LEFT, true);
    let state = |script: &UiScript| {
        script
            .eval::<String>("return Mid:GetButtonState()")
            .unwrap()
    };
    assert_eq!(state(&script), "PUSHED");
    script.mouse_button(120.0, 120.0, LEFT, false);
    assert_eq!(state(&script), "NORMAL");
    assert_eq!(
        log(&mut script),
        "Top enter true, Top mousedown LeftButton, Mid mousedown LeftButton, \
         Top mouseup LeftButton true, Mid mouseup LeftButton true, Mid click LeftButton false"
    );
    // Released off the button, it comes back up without a click.
    script.mouse_button(120.0, 120.0, LEFT, true);
    script.mouse_move(400.0, 400.0);
    script.mouse_button(400.0, 400.0, LEFT, false);
    assert_eq!(state(&script), "NORMAL");
    assert!(!log(&mut script).contains("click"));
}

#[test]
fn an_edit_box_a_press_went_on_to_takes_the_focus() {
    let mut script = stage();
    set(
        &mut script,
        r#"
        Box = CreateFrame("EditBox", "Box")
        Box:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        Box:SetWidth(80); Box:SetHeight(80); Box:SetFrameLevel(5)
        Box:SetAutoFocus(false)
        Box:SetScript("OnEditFocusGained", function() table.insert(Log, "Box focus") end)
        Top = object("Frame", "Top", 40, 30)
        Top:SetPropagateMouseClicks(true)
    "#,
    );
    script.mouse_move(120.0, 120.0);
    script.mouse_button(120.0, 120.0, LEFT, true);
    script.mouse_button(120.0, 120.0, LEFT, false);
    assert_eq!(
        log(&mut script),
        "Top enter true, Top mousedown LeftButton, Box focus, Top mouseup LeftButton true"
    );
}

#[test]
fn frames_and_regions_are_one_list() {
    let mut script = stacked("Frame");
    set(
        &mut script,
        r#"
        Tex = region(Mid, "Tex")
        Top:SetPropagateMouseClicks(true); Top:SetPropagateMouseMotion(true)
        Tex:SetPropagateMouseClicks(true); Tex:SetPropagateMouseMotion(true)
    "#,
    );
    script.mouse_move(120.0, 120.0);
    assert_eq!(
        log(&mut script),
        "Top enter true, Tex enter true, Mid enter true"
    );
    assert_eq!(foci(&script), "Top Tex Mid");
    script.mouse_button(120.0, 120.0, LEFT, true);
    script.mouse_button(120.0, 120.0, LEFT, false);
    assert_eq!(
        log(&mut script),
        "Top mousedown LeftButton, Tex mousedown LeftButton, Mid mousedown LeftButton, \
         Top mouseup LeftButton true, Tex mouseup LeftButton true, Mid mouseup LeftButton true"
    );
    // Off the top frame alone, the others stay hovered and hear nothing.
    script.mouse_move(150.0, 150.0);
    assert_eq!(log(&mut script), "Top leave true");
    assert_eq!(foci(&script), "Tex Mid");
    // A region that passes nothing on is the end of both.
    set(
        &mut script,
        "Tex:SetPropagateMouseClicks(false); Tex:SetPropagateMouseMotion(false)",
    );
    script.mouse_move(120.0, 120.0);
    assert_eq!(foci(&script), "Top Tex");
    assert_eq!(log(&mut script), "Mid leave true, Top enter true");
    script.mouse_button(120.0, 120.0, LEFT, true);
    script.mouse_button(120.0, 120.0, LEFT, false);
    assert_eq!(
        log(&mut script),
        "Top mousedown LeftButton, Tex mousedown LeftButton, Top mouseup LeftButton true, \
         Tex mouseup LeftButton true"
    );
}

#[test]
fn a_region_that_takes_the_press_holds_it_for_every_button() {
    let mut script = stacked("Frame");
    set(&mut script, r#"Tex = region(Top, "Tex")"#);
    script.mouse_move(120.0, 120.0);
    assert_eq!(
        script.mouse_button_to(120.0, 120.0, LEFT, true),
        PointerTarget::Ui
    );
    script.mouse_move(170.0, 170.0);
    log(&mut script);
    script.mouse_button(170.0, 170.0, RIGHT, true);
    script.mouse_button(170.0, 170.0, RIGHT, false);
    script.mouse_button(170.0, 170.0, LEFT, false);
    assert_eq!(
        log(&mut script),
        "Tex mousedown RightButton, Tex mouseup RightButton false, Tex mouseup LeftButton false",
        "and none for Low, which has the cursor"
    );
    script.mouse_button(170.0, 170.0, LEFT, true);
    script.mouse_button(170.0, 170.0, LEFT, false);
    assert_eq!(
        log(&mut script),
        "Low mousedown LeftButton, Low mouseup LeftButton true",
        "with every button up the press is over"
    );
    // Hidden while it holds the press, it gets no release and the press ends with the button.
    script.mouse_move(120.0, 120.0);
    script.mouse_button(120.0, 120.0, LEFT, true);
    set(&mut script, "Tex:Hide()");
    log(&mut script);
    script.mouse_button(120.0, 120.0, LEFT, false);
    script.mouse_button(120.0, 120.0, LEFT, true);
    script.mouse_button(120.0, 120.0, LEFT, false);
    assert_eq!(
        log(&mut script),
        "Top mousedown LeftButton, Top mouseup LeftButton true"
    );
}

#[test]
fn what_leaves_the_press_gets_no_release() {
    let mut script = stacked("Frame");
    set(
        &mut script,
        r#"
        Top:SetPropagateMouseClicks(true)
        Mid:SetPropagateMouseClicks(true)
        Top:HookScript("OnMouseDown", function() Top:SetMouseClickEnabled(false) end)
    "#,
    );
    script.mouse_move(120.0, 120.0);
    script.mouse_button(120.0, 120.0, LEFT, true);
    assert_eq!(
        log(&mut script),
        "Top enter true, Top mousedown LeftButton, Mid mousedown LeftButton, \
         Low mousedown LeftButton"
    );
    script.run("Mid:Hide()").unwrap();
    assert_eq!(log(&mut script), "Mid hide");
    script.mouse_button(120.0, 120.0, LEFT, false);
    assert_eq!(
        log(&mut script),
        "Low mouseup LeftButton true",
        "its clicks are off, Mid is hidden, and Low still gets its own"
    );
    assert_eq!(foci(&script), "Top", "its motion stays on");
}

/// Ours: the DLL drops the further frames' release with the first frame's, which leaves the
/// button pushed.
#[test]
fn the_first_frame_hiding_takes_no_release_from_the_others() {
    let mut script = stacked("Button");
    set(
        &mut script,
        r#"
        Top:SetPropagateMouseClicks(true)
        Top:HookScript("OnMouseDown", function() Top:Hide() end)
    "#,
    );
    script.mouse_move(120.0, 120.0);
    script.mouse_button(120.0, 120.0, LEFT, true);
    assert_eq!(
        script.mouse_button_to(120.0, 120.0, LEFT, false),
        PointerTarget::Ui
    );
    assert_eq!(
        log(&mut script),
        "Top enter true, Top mousedown LeftButton, Top leave false, Top hide, \
         Mid mousedown LeftButton, Mid mouseup LeftButton true, Mid click LeftButton false"
    );
    assert_eq!(
        script
            .eval::<String>("return Mid:GetButtonState()")
            .unwrap(),
        "NORMAL"
    );
}

#[test]
fn each_frame_of_a_press_drags_on_its_own() {
    let mut script = stacked("Frame");
    set(
        &mut script,
        r#"
        Top:SetPropagateMouseClicks(true)
        Mid:SetPropagateMouseClicks(true)
        Mid:RegisterForDrag("LeftButton")
        Low:RegisterForDrag("LeftButton")
    "#,
    );
    script.mouse_move(120.0, 120.0);
    script.mouse_button(120.0, 120.0, LEFT, true);
    log(&mut script);
    script.mouse_move(122.0, 120.0);
    assert_eq!(log(&mut script), "", "short of the start distance");
    script.mouse_move(170.0, 120.0);
    assert_eq!(
        log(&mut script),
        "Mid dragstart LeftButton, Low dragstart LeftButton, Top leave true, Low enter true"
    );
    script.mouse_move(175.0, 120.0);
    assert_eq!(log(&mut script), "", "each starts once");
    script.mouse_button(175.0, 120.0, LEFT, false);
    assert_eq!(
        log(&mut script),
        "Top mouseup LeftButton false, Mid dragstop, Low receivedrag, Low dragstop, Low receivedrag",
        "the frame without a drag is released, the others drop on the hovered frame"
    );
}

#[test]
fn the_world_frame_behind_a_propagating_frame_runs_its_binding() {
    let mut script = stage();
    set(
        &mut script,
        r#"
        WorldFrame = CreateFrame("WorldFrame", "WorldFrame")
        WorldFrame:SetAllPoints()
        WorldFrame:SetScript("OnMouseDown", function() table.insert(Log, "World mousedown") end)
        WorldFrame:SetScript("OnMouseUp", function() table.insert(Log, "World mouseup") end)
        Top = object("Frame", "Top", 40, 30)
    "#,
    );
    script.mouse_move(120.0, 120.0);
    let press = |script: &mut UiScript| {
        (
            script.mouse_button_to(120.0, 120.0, LEFT, true),
            script.mouse_button_to(120.0, 120.0, LEFT, false),
        )
    };
    assert_eq!(press(&mut script), (PointerTarget::Ui, PointerTarget::Ui));
    set(&mut script, "Top:SetPropagateMouseClicks(true)");
    log(&mut script);
    assert_eq!(
        press(&mut script),
        (PointerTarget::World, PointerTarget::World)
    );
    assert_eq!(
        log(&mut script),
        "Top mousedown LeftButton, World mousedown, Top mouseup LeftButton true, World mouseup"
    );
}

#[test]
fn motion_turned_off_leaves_the_hover_at_once() {
    let mut script = stacked("Frame");
    set(&mut script, "Top:SetPropagateMouseMotion(true)");
    script.mouse_move(120.0, 120.0);
    assert_eq!(log(&mut script), "Top enter true, Mid enter true");
    script.run("Top:SetMouseMotionEnabled(false)").unwrap();
    assert_eq!(log(&mut script), "Top leave false");
    assert_eq!(foci(&script), "Mid", "the next listed frame is the first");
    assert_eq!(
        script
            .eval::<String>("return GetMouseFocus():GetName()")
            .unwrap(),
        "Mid"
    );
    script.tick(0.1);
    assert_eq!(log(&mut script), "", "and is not entered again");
    // On again, the update finds it under the still cursor.
    script.run("Top:EnableMouseMotion(true)").unwrap();
    assert_eq!(log(&mut script), "");
    script.tick(0.1);
    assert_eq!(log(&mut script), "Top enter false");
    assert_eq!(foci(&script), "Top Mid");
}

/// The propagation is a flag alone: the hover changes at the next pass.
#[test]
fn a_motion_propagation_waits_for_the_next_move() {
    let mut script = stacked("Frame");
    script.mouse_move(120.0, 120.0);
    set(&mut script, "Top:SetPropagateMouseMotion(true)");
    script.tick(0.1);
    assert_eq!(log(&mut script), "Top enter true");
    script.mouse_move(121.0, 120.0);
    assert_eq!(log(&mut script), "Mid enter true");
}

#[test]
fn a_listed_frame_leaves_as_it_hides_wherever_it_is() {
    let mut script = stacked("Frame");
    set(
        &mut script,
        "Top:SetPropagateMouseMotion(true) Mid:SetPropagateMouseMotion(true)",
    );
    script.mouse_move(120.0, 120.0);
    assert_eq!(foci(&script), "Top Mid Low");
    log(&mut script);
    script.run("Mid:Hide()").unwrap();
    assert_eq!(log(&mut script), "Mid leave false, Mid hide");
    assert_eq!(foci(&script), "Top Low");
    script.run("Top:Hide()").unwrap();
    assert_eq!(log(&mut script), "Top leave false, Top hide");
    assert_eq!(foci(&script), "Low");
    script.tick(0.1);
    assert_eq!(log(&mut script), "");
    // One hidden by another's notify is out of the change that is running.
    set(
        &mut script,
        r#"
        Top:Show(); Mid:Show()
        Top:SetScript("OnEnter", function() Mid:Hide() end)
    "#,
    );
    script.mouse_move(121.0, 120.0);
    assert_eq!(log(&mut script), "Mid leave false, Mid hide");
    assert_eq!(foci(&script), "Top Low");
}

#[test]
fn freelook_makes_the_world_frame_the_whole_hover() {
    let mut script = stacked("Frame");
    set(
        &mut script,
        r#"
        WorldFrame = CreateFrame("WorldFrame", "WorldFrame")
        WorldFrame:SetAllPoints()
        Top:SetPropagateMouseMotion(true)
    "#,
    );
    script.mouse_move(120.0, 120.0);
    log(&mut script);
    script.focus_world_frame();
    assert_eq!(log(&mut script), "Top leave false, Mid leave false");
    assert_eq!(foci(&script), "WorldFrame");
}

/// A region that has the cursor alone still has it: the world under it is not hovered.
#[test]
fn a_region_alone_over_the_world_has_the_cursor() {
    let mut script = stage();
    set(
        &mut script,
        r#"
        WorldFrame = CreateFrame("WorldFrame", "WorldFrame")
        WorldFrame:SetAllPoints()
        Owner = object("Frame", "Owner", 40, 30)
        Owner:EnableMouse(false)
        Tex = region(Owner, "Tex")
    "#,
    );
    let hovered = script.mouse_move(120.0, 120.0);
    assert_eq!(log(&mut script), "Tex enter true");
    assert!(
        hovered.is_some_and(|id| !script.is_world_frame(id)),
        "{hovered:?}"
    );
    assert!(script
        .eval::<bool>("return GetMouseFocus() == nil")
        .unwrap());
    let off = script.mouse_move(400.0, 400.0);
    assert!(off.is_some_and(|id| script.is_world_frame(id)));
}

#[test]
fn a_press_the_window_loses_leaves_no_button_pushed() {
    let mut script = stacked("Button");
    set(
        &mut script,
        r#"
        Top:SetPropagateMouseClicks(true)
        Mid:SetPropagateMouseClicks(true)
        Low:RegisterForDrag("LeftButton")
    "#,
    );
    script.mouse_move(120.0, 120.0);
    script.mouse_button(120.0, 120.0, LEFT, true);
    script.mouse_move(170.0, 120.0);
    log(&mut script);
    script.pointer_left_hover();
    script.pointer_left_window();
    assert_eq!(log(&mut script), "Low leave false, Low dragstop");
    assert_eq!(
        script
            .eval::<String>("return Mid:GetButtonState()")
            .unwrap(),
        "NORMAL"
    );
    script.mouse_button(170.0, 120.0, LEFT, false);
    assert_eq!(log(&mut script), "", "its release reaches nothing");
    assert_eq!(foci(&script), "");
}

/// While a frame moves with the cursor no hover pass runs, and a press goes by what the last one
/// found: a frame with motion that came over it since is not hit, one with clicks alone is.
#[test]
fn a_press_while_a_frame_moves_goes_by_the_last_hover() {
    let mut script = stacked("Frame");
    set(
        &mut script,
        r#"
        Top:Hide(); Mid:Hide()
        Low:SetMovable(true)
        Top:SetPropagateMouseClicks(true)
    "#,
    );
    script.mouse_move(170.0, 170.0);
    set(&mut script, "Low:StartMoving() Top:Show()");
    script.mouse_move(120.0, 120.0);
    log(&mut script);
    script.mouse_button(120.0, 120.0, LEFT, true);
    script.mouse_button(120.0, 120.0, LEFT, false);
    assert_eq!(
        log(&mut script),
        "Low mousedown LeftButton, Low mouseup LeftButton true"
    );
    set(&mut script, "Top:SetMouseMotionEnabled(false)");
    script.mouse_button(120.0, 120.0, LEFT, true);
    script.mouse_button(120.0, 120.0, LEFT, false);
    assert_eq!(
        log(&mut script),
        "Top mousedown LeftButton, Low mousedown LeftButton, Top mouseup LeftButton true, \
         Low mouseup LeftButton true"
    );
}

/// AceGUI builds each ScrollFrame under UIParent and then moves it into its window: the scroll
/// child keeps its clip, which 1.12 drops with that move.
#[test]
fn a_moved_scroll_frame_still_clips_its_child() {
    let mut script = stage();
    set(
        &mut script,
        r#"
        Win = CreateFrame("Frame", "Win")
        Win:SetAllPoints()
        Holder = CreateFrame("Frame", "Holder")
        Holder:SetAllPoints()
        Scroll = CreateFrame("ScrollFrame", "Scroll", Holder)
        Scroll:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        Scroll:SetWidth(40); Scroll:SetHeight(40)
        Child = CreateFrame("Frame", "Child", Scroll)
        Child:SetWidth(40); Child:SetHeight(200)
        Scroll:SetScrollChild(Child)
        Under = CreateFrame("Button", "Under", Child)
        Under:SetPoint("TOPLEFT", Child, "TOPLEFT", 0, -60)
        Under:SetWidth(40); Under:SetHeight(20)
        Under:EnableMouse(true)
        Holder:SetParent(Win)
    "#,
    );
    // 60..80, below the window's 100..140.
    script.mouse_move(120.0, 70.0);
    assert_eq!(foci(&script), "", "out of the window, so out of reach");
    set(&mut script, "Scroll:SetVerticalScroll(60)");
    script.mouse_move(120.0, 130.0);
    assert_eq!(foci(&script), "Under");
    // Given a parent of its own the child takes that one's state.
    set(
        &mut script,
        "Scroll:SetVerticalScroll(0) Child:SetParent(Win)",
    );
    script.mouse_move(120.0, 70.0);
    assert_eq!(foci(&script), "Under");
}
