//! The `Cooldown` frame type (`frame/Cooldown.cpp`) as a script, an XML file and the screen see it.

use benilla_ui::loader::LoadReport;
use benilla_ui::script::{BlendMode, QuadContent, ShapePiece, UiScript};

fn load(script: &UiScript, xml: &str) -> LoadReport {
    let doc = benilla_ui::framexml::parse(xml).expect("parses");
    let report = benilla_ui::loader::load(script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "load: {:?}", report.errors);
    report
}

/// A VM 100 s into its session with the stock indicator's template and `Holder`, a 40 by 40 frame
/// at (100, 200).
fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    super::install(&script).unwrap();
    script.set_screen_size(1024.0, 768.0);
    load(
        &script,
        r#"<Ui>
          <Model name="CooldownFrameTemplate" setAllPoints="true" hidden="true" virtual="true">
            <Scripts>
              <OnUpdateModel>Stock = "update"</OnUpdateModel>
              <OnAnimFinished>Stock = "finished"</OnAnimFinished>
            </Scripts>
          </Model>
          <Frame name="Holder">
            <Size><AbsDimension x="40" y="40"/></Size>
            <Anchors><Anchor point="BOTTOMLEFT"><Offset><AbsDimension x="100" y="200"/></Offset></Anchor></Anchors>
          </Frame>
        </Ui>"#,
    );
    script.tick(100.0);
    script
}

/// [`extended`] with `cd`, a cooldown over `Holder`.
fn with_cooldown() -> UiScript {
    let script = extended();
    script
        .run("cd = CreateFrame('Cooldown', 'Cd', Holder, 'CooldownFrameTemplate')")
        .unwrap();
    script
}

fn text(script: &UiScript) -> String {
    script
        .eval("return cd:GetCountdownFontString():GetText() or ''")
        .unwrap()
}

/// What a cooldown draws: each texture's file, colour, blend and shapes, in drawing order.
type Drawn = (Option<String>, [f32; 4], BlendMode, Vec<ShapePiece>);

fn drawn(script: &mut UiScript) -> Vec<Drawn> {
    script.resolve();
    script
        .extract()
        .into_iter()
        .filter_map(|q| match q.content {
            QuadContent::Texture {
                path,
                color,
                blend,
                shape: Some(shape),
                ..
            } => Some((path, color?, blend, shape)),
            _ => None,
        })
        .collect()
}

/// Corner `i` of `piece` without the last bits of its sum.
fn corner(piece: &ShapePiece, i: usize) -> [f32; 2] {
    piece.corners[i].map(|v| (v * 100.0).round() / 100.0)
}

fn files(drawn: &[Drawn]) -> Vec<&str> {
    drawn
        .iter()
        .map(|(file, ..)| file.as_deref().unwrap_or("none"))
        .collect()
}

const STAR: &str = "interface\\cooldown\\star4.blp";
const EDGE: &str = "interface\\cooldown\\edge.blp";

#[test]
fn a_cooldown_is_a_frame_of_its_own_type_under_the_stock_templates_name() {
    let script = with_cooldown();
    script
        .run(
            r#"
        assert(cd:GetObjectType() == "Cooldown" and cd:GetFrameType() == "Cooldown")
        assert(cd:IsObjectType("Cooldown") and cd:IsObjectType("cooldown") and cd:IsObjectType("Frame"))
        assert(not cd:IsObjectType("Model") and not cd:IsObjectType("Button"))
        -- The stock template gives it its place and hides it; the model's scripts stay out.
        assert(not cd:IsShown() and cd:GetNumPoints() == 2)
        local _, relative = cd:GetPoint(1)
        assert(relative == Holder and math.abs(cd:GetWidth() - 40) < 0.01, cd:GetWidth())
        assert(not cd:HasScript("OnUpdateModel") and cd:HasScript("OnCooldownDone"))
        -- Without the template it is shown and nowhere.
        local bare = CreateFrame("cooldown", nil, Holder)
        assert(bare:IsShown() and bare:GetNumPoints() == 0 and bare:GetObjectType() == "Cooldown")
        -- Its methods are its own type's, over a frame's.
        assert(bare.SetCooldown == cd.SetCooldown and bare.SetPoint == Holder.SetPoint)
        assert(Holder.SetCooldown == nil and CreateFrame("Model").SetCooldown == nil)
        assert(getmetatable(cd).__index.SetCooldown == cd.SetCooldown)
        for _, bad in ipairs({ Holder, CreateFrame("Model") }) do
          assert(not pcall(cd.SetCooldown, bad, 1, 1) and not pcall(cd.IsPaused, bad))
        end
        -- The numbers are its first region.
        local numbers = cd:GetRegions()
        assert(numbers == cd:GetCountdownFontString() and cd:GetNumRegions() == 1)
        local file, size, flags = numbers:GetFont()
        assert(file == "Fonts\\FRIZQT__.TTF" and math.abs(size - 16) < 0.01 and flags == "OUTLINE")
        local point, on, at, x, y = numbers:GetPoint(1)
        assert(point == "CENTER" and on == cd and at == "CENTER" and x == 0 and math.abs(y + 1) < 0.01)
    "#,
        )
        .unwrap();
    // The template of another type is taken without a warning, by script and by XML.
    let report = load(
        &script,
        r#"<Ui><Frame name="Outer"><Frames>
          <Cooldown name="$parentCd" inherits="CooldownFrameTemplate"/>
        </Frames></Frame></Ui>"#,
    );
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    script
        .run("assert(OuterCd:GetObjectType() == 'Cooldown' and not OuterCd:IsShown() and Stock == nil)")
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

#[test]
fn a_sweep_runs_ends_once_flashes_and_hides_the_frame() {
    let mut script = with_cooldown();
    script
        .run(
            r#"
        Done = 0
        cd:SetScript("OnCooldownDone", function(self)
          Done = Done + 1
          Seen = { self == cd and this == cd, self:IsShown(), self:GetCooldownTimes() }
        end)
        cd:SetCooldown(GetTime(), 10)
        assert(cd:IsShown())
        local start, duration = cd:GetCooldownTimes()
        assert(start == 100000 and duration == 10000 and cd:GetCooldownDuration() == 10000)
    "#,
        )
        .unwrap();
    script.tick(9.5);
    script.run("assert(Done == 0 and cd:IsShown())").unwrap();
    script.tick(0.75);
    // The script finds the flash under way: a second from the update that ended the sweep.
    script
        .run(
            r#"
        assert(Done == 1 and Seen[1] and Seen[2] and Seen[3] == 110250 and Seen[4] == 1000)
        assert(cd:IsShown())
    "#,
        )
        .unwrap();
    script.tick(1.0);
    script
        .run("assert(Done == 1 and not cd:IsShown())")
        .unwrap();
    script
        .run(
            r#"
        -- Shown again with nothing to time it hides at its next update, and ends nothing.
        cd:Show()
        New = CreateFrame("Cooldown", nil, Holder)
        New:SetScript("OnCooldownDone", function() Done = Done + 1 end)
    "#,
        )
        .unwrap();
    script.tick(0.1);
    script
        .run("assert(Done == 1 and not cd:IsShown() and not New:IsShown())")
        .unwrap();
    script
        .run(
            r#"
        -- Without the bling the frame hides as it ends.
        cd:SetDrawBling(false)
        cd:SetCooldown(GetTime(), 1)
    "#,
        )
        .unwrap();
    script.tick(1.5);
    script
        .run(
            r#"
        assert(Done == 2 and not cd:IsShown() and Seen[2] == nil)
        -- A Clear and a duration of 0 run no script; the latter flashes.
        cd:SetDrawBling(true)
        cd:SetCooldown(GetTime(), 10)
        cd:Clear()
        assert(not cd:IsShown() and cd:GetCooldownTimes() == 0 and cd:GetCooldownDuration() == 0)
        cd:SetCooldown(GetTime(), 10)
        cd:SetCooldown(0, 0)
        assert(cd:IsShown() and cd:GetCooldownDuration() == 1000)
        -- A start of 0 starts nothing.
        cd:SetCooldown(0, 5)
        assert(cd:GetCooldownDuration() == 1000)
    "#,
        )
        .unwrap();
    script.tick(1.0);
    script
        .run("assert(Done == 2 and not cd:IsShown())")
        .unwrap();
    // A handler may start the next cooldown on the frame.
    script
        .run(
            r#"
        cd:SetScript("OnCooldownDone", function(self) self:SetCooldown(GetTime(), 5) end)
        cd:SetCooldown(GetTime(), 1)
    "#,
        )
        .unwrap();
    script.tick(1.0);
    script
        .run("assert(cd:IsShown() and cd:GetCooldownDuration() == 5000)")
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

#[test]
fn the_other_ways_to_start_and_hold_a_sweep() {
    let mut script = with_cooldown();
    script
        .run(
            r#"
        cd:SetCooldownDuration(8, 0.5)
        local start, duration = cd:GetCooldownTimes()
        assert(start == 100000 and duration == 8000 and cd:GetCooldownDisplayDuration() == 16000)
        cd:SetCooldownFromExpirationTime(120, 30)
        start, duration = cd:GetCooldownTimes()
        assert(start == 90000 and duration == 30000 and cd:GetCooldownDisplayDuration() == 30000)
        assert(cd:IsPaused() == false)
        cd:Pause()
        assert(cd:IsPaused() == true)
    "#,
        )
        .unwrap();
    script.tick(50.0);
    assert_eq!(text(&script), "20", "held");
    script
        .run(
            r#"
        cd:Resume()
        assert(cd:GetCooldownTimes() == 140000 and cd:IsPaused() == false)
        cd:SetPaused()
        assert(cd:IsPaused() == true)
        cd:SetPaused(false)
    "#,
        )
        .unwrap();
    script.tick(5.0);
    assert_eq!(text(&script), "15");
    script
        .run(
            r#"
        for _, call in ipairs({
          function() cd:SetCooldown("x", 1) end, function() cd:SetCooldownDuration() end,
          function() cd:SetCooldownFromExpirationTime(1) end,
        }) do
          local ok, err = pcall(call)
          assert(not ok and string.find(err, "Usage: Cd:SetCooldown"), err)
        end
    "#,
        )
        .unwrap();
}

#[test]
fn the_numbers_count_down_by_the_frames_clock_and_thresholds() {
    let mut script = with_cooldown();
    script
        .run(
            r#"
        assert(GetCVar("countdownForCooldowns") == "0", "no CVar gates them")
        assert(cd:GetCountdownAbbrevThreshold() == 120 and cd:GetCountdownMillisecondsThreshold() == 0)
        assert(cd:GetMinimumCountdownDuration() == 2000 and cd:GetHideCountdownNumbers() == false)
        cd:SetCooldown(98, 10)
    "#,
        )
        .unwrap();
    assert_eq!(text(&script), "", "from the first update on");
    script.tick(0.0);
    assert_eq!(text(&script), "8");
    for (set, want) in [
        // The numbers' clock: at a modRate of 0.5 eight seconds left count as sixteen.
        ("cd:SetCooldown(98, 10, 0.5)", "16"),
        ("cd:SetCooldown(98, 225)", "4m"),
        ("cd:SetCountdownAbbrevThreshold(300)", "3:43"),
        ("cd:SetCooldown(96.76, 7)", "4"),
        ("cd:SetCountdownMillisecondsThreshold(5)", "3.8"),
        ("cd:SetHideCountdownNumbers(true)", ""),
        ("cd:SetHideCountdownNumbers(false)", "3.8"),
        ("cd:SetMinimumCountdownDuration(7000)", ""),
        ("cd:SetMinimumCountdownDuration(6999.9)", "3.8"),
    ] {
        script.run(set).unwrap();
        script.tick(0.0);
        assert_eq!(text(&script), want, "{set}");
    }
    // The text is written when it changes, so one set by hand stands until then.
    script
        .run("cd:GetCountdownFontString():SetText('mine')")
        .unwrap();
    script.tick(0.0);
    assert_eq!(text(&script), "mine");
    script.tick(0.2);
    assert_eq!(text(&script), "3.6");
    // The flash has none.
    script.tick(4.0);
    assert_eq!(text(&script), "");
    script.run("assert(cd:IsShown())").unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

#[test]
fn a_formatter_writes_the_numbers_and_its_changes_show() {
    let mut script = with_cooldown();
    script
        .run(
            r#"
        rule = C_StringUtil.CreateNumericRuleFormatter()
        rule:SetBreakpoints({ { threshold = 0, step = 0.5, format = "%.1f!" } })
        assert(cd:GetCountdownFormatter() == nil)
        cd:SetCountdownFormatter(rule)
        cd:SetCooldown(98, 10)
    "#,
        )
        .unwrap();
    script.tick(0.0);
    assert_eq!(text(&script), "8.0!");
    script
        .run("rule:SetBreakpoints({ { threshold = 0, step = 1, format = 'n%d' } })")
        .unwrap();
    script.tick(0.0);
    assert_eq!(text(&script), "n8", "the frame shares it");
    script
        .run(
            r#"
        -- Each call answers a new object of the base class for the one formatter.
        local one, two = cd:GetCountdownFormatter(), cd:GetCountdownFormatter()
        assert(not rawequal(one, two) and one == two)
        assert(one:FormatNumber(3) == "n3" and one.SetBreakpoints == nil)
        -- It can be handed on.
        local other = CreateFrame("Cooldown", nil, Holder)
        other:SetCountdownFormatter(one)
        assert(other:GetCountdownFormatter() == one)
        for _, bad in ipairs({ 1, "x", {} }) do
          local ok, err = pcall(cd.SetCountdownFormatter, cd, bad)
          assert(not ok and string.find(err, "Usage: Cd:SetCountdownFormatter%(%[formatter%]%)"), err)
        end
        assert(cd:GetCountdownFormatter() == one, "a refused one changes nothing")
        cd:SetCountdownFormatter(nil)
        assert(cd:GetCountdownFormatter() == nil)
    "#,
        )
        .unwrap();
    script.tick(0.0);
    assert_eq!(text(&script), "8");
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

#[test]
fn the_flags_colours_scales_and_rotation_are_kept() {
    let script = with_cooldown();
    script
        .run(
            r#"
        for name, default in pairs({
          Reverse = false, DrawEdge = false, DrawSwipe = true, DrawBling = true, HideCountdownNumbers = false,
        }) do
          local set, get = cd["Set" .. name], cd["Get" .. name]
          assert(get(cd) == default, name)
          set(cd, not default); assert(get(cd) == not default, name)
          -- The engine's yes and no; nothing at all is yes.
          set(cd, "0"); assert(get(cd) == false, name)
          set(cd); assert(get(cd) == true, name)
          set(cd, nil); assert(get(cd) == false, name)
        end
        assert(cd:GetRotation() == 0)
        cd:SetRotation(1.5)
        assert(cd:GetRotation() == 1.5 and not pcall(cd.SetRotation, cd, "x"))
        -- Until one is set the edge is as large as the frame at an effective scale of 1.
        assert(math.abs(cd:GetEdgeScale() - 1 / cd:GetEffectiveScale()) < 1e-6)
        cd:SetEdgeScale(2); assert(math.abs(cd:GetEdgeScale() - 2) < 1e-6)
        cd:SetEdgeScale(0); assert(math.abs(cd:GetEdgeScale() - 0.001) < 1e-9)
        cd:SetUseCircularEdge(true); assert(cd:GetEdgeScale() == 1)
        cd:SetUseCircularEdge(); assert(math.abs(cd:GetEdgeScale() - 1.41421356) < 1e-6)
        for _, name in ipairs({ "SetSwipeColor", "SetEdgeColor" }) do
          local ok, err = pcall(cd[name], cd, 1, 1)
          assert(not ok and string.find(err, "Usage: Cd:" .. name .. "%(r, g, b%[, a%]%)"), err)
        end
        for _, name in ipairs({ "SetSwipeTexture", "SetEdgeTexture", "SetBlingTexture" }) do
          local ok, err = pcall(cd[name], cd)
          assert(not ok and string.find(err, "Usage: Cd:" .. name .. "%(texture%[, r, g, b, a%]%)"), err)
        end
    "#,
        )
        .unwrap();
}

#[test]
fn the_sweep_is_drawn_over_the_frame_with_its_textures() {
    let mut script = with_cooldown();
    script
        .run("cd:SetCooldown(98, 8) cd:SetHideCountdownNumbers(true)")
        .unwrap();
    script.tick(0.0);
    // A quarter has passed, so the swipe covers the frame from three o'clock on around.
    let swipe = drawn(&mut script);
    assert_eq!(files(&swipe), [STAR]);
    let (_, color, blend, pieces) = &swipe[0];
    assert_eq!(*blend, BlendMode::Blend);
    assert!((color[3] - 160.0 / 255.0).abs() < 1e-3 && color[..3] == [0.0; 3]);
    assert_eq!(pieces.len(), 2);
    assert_eq!(corner(&pieces[0], 0), [120.0, 220.0], "the middle");
    assert_eq!(corner(&pieces[0], 1), [140.0, 220.0], "three o'clock");
    assert_eq!(corner(&pieces[1], 3), [120.0, 240.0], "twelve");
    // A reverse one covers what has passed.
    script
        .run("cd:SetReverse(true) cd:SetDrawEdge(true) cd:SetSwipeColor(1, 0, 0)")
        .unwrap();
    let both = drawn(&mut script);
    assert_eq!(files(&both), [STAR, EDGE]);
    assert_eq!(both[0].1, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(both[0].3.len(), 1);
    assert_eq!(corner(&both[0].3[0], 1), [120.0, 240.0], "from twelve");
    assert_eq!(corner(&both[0].3[0], 3), [140.0, 220.0], "to three o'clock");
    // The edge is the whole frame, its picture turned.
    assert_eq!(both[1].3.len(), 1);
    assert_eq!(corner(&both[1].3[0], 0), [100.0, 240.0]);
    // Another file, and a plain colour with no file. A layer switched off takes its texture along.
    script
        .run(
            r#"
        cd:SetSwipeTexture("Interface\\Test\\Swipe")
        cd:SetEdgeTexture("", 0, 1, 0, 0.5)
    "#,
        )
        .unwrap();
    let other = drawn(&mut script);
    assert_eq!(files(&other), ["Interface\\Test\\Swipe", "none"]);
    assert_eq!(other[0].1, [1.0, 0.0, 0.0, 1.0], "the colour stays");
    assert!((other[1].1[3] - 0.5).abs() < 0.01 && other[1].1[1] == 1.0);
    script.run("cd:DisableDrawLayer('OVERLAY')").unwrap();
    assert_eq!(drawn(&mut script).len(), 1);
    script.run("cd:SetDrawSwipe(false)").unwrap();
    assert!(drawn(&mut script).is_empty());
}

#[test]
fn the_flash_adds_a_turning_star_and_a_hidden_frame_draws_nothing() {
    let mut script = with_cooldown();
    script.run("cd:SetCooldown(98, 8)").unwrap();
    script.tick(6.0);
    // The brightest of the flash, a third in; the swipe is gone.
    script.tick(0.3335);
    let flash = drawn(&mut script);
    assert_eq!(files(&flash), [STAR]);
    let (_, color, blend, pieces) = &flash[0];
    assert_eq!(*blend, BlendMode::Add);
    assert!(color[3] > 0.98 && color[2] == 1.0, "{color:?}");
    assert_eq!(pieces.len(), 1);
    assert!(pieces[0].uv[0] != [0.0, 0.0], "turned");
    // The frame's own transparency reaches it.
    script.run("cd:SetAlpha(0.5)").unwrap();
    let half = drawn(&mut script)[0].1[3];
    assert!((half - color[3] / 2.0).abs() < 0.02, "{half}");
    script.tick(1.0);
    assert!(drawn(&mut script).is_empty());
    // Shown before any cooldown it has no texture yet.
    script
        .run("local new = CreateFrame('Cooldown', nil, Holder) new:SetAllPoints() new:SetReverse(true)")
        .unwrap();
    assert!(drawn(&mut script).is_empty());
}

#[test]
fn an_xml_cooldown_takes_its_flags_and_textures() {
    let mut script = extended();
    let report = load(
        &script,
        r#"<Ui>
          <Cooldown name="BaseCooldown" virtual="true" reverse="true" minimumCountdownDuration="500">
            <SwipeTexture file="Interface\Test\Base"><Color r="0" g="0" b="1" a="0.5"/></SwipeTexture>
          </Cooldown>
          <Cooldown name="Cd" parent="Holder" inherits="BaseCooldown" drawEdge="true" drawBling="false"
              hideCountdownNumbers="true" rotation="90" setAllPoints="true">
            <SwipeTexture><Color r="1" g="0" b="0"/></SwipeTexture>
            <EdgeTexture file="Interface\Test\Edge"/>
            <Scripts><OnCooldownDone>Finished = self:GetName()</OnCooldownDone></Scripts>
          </Cooldown>
          <Cooldown name="Plain" inherits="BaseCooldown" reverse="false" drawSwipe="0"/>
        </Ui>"#,
    );
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    script
        .run(
            r#"
        assert(Cd:GetReverse() and Cd:GetDrawEdge() and Cd:GetDrawSwipe() and not Cd:GetDrawBling())
        assert(Cd:GetHideCountdownNumbers() and Cd:GetMinimumCountdownDuration() == 500)
        assert(math.abs(Cd:GetRotation() - math.pi / 2) < 1e-6)
        assert(not Plain:GetReverse() and not Plain:GetDrawSwipe() and not Plain:GetHideCountdownNumbers())
        Cd:SetCooldown(99, 2)
    "#,
        )
        .unwrap();
    script.tick(0.0);
    let all = drawn(&mut script);
    // The nearer level's element replaces the file, here with none, and the colour.
    assert_eq!(files(&all), ["none", "Interface\\Test\\Edge"]);
    assert_eq!(all[0].1, [1.0, 0.0, 0.0, 1.0]);
    // Half has passed and the start is at three o'clock: the swipe runs to nine.
    assert_eq!(corner(&all[0].3[0], 1), [140.0, 220.0]);
    assert_eq!(corner(all[0].3.last().unwrap(), 3), [100.0, 220.0]);
    script.tick(1.0);
    script
        .run("assert(Finished == 'Cd' and not Cd:IsShown())")
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}
