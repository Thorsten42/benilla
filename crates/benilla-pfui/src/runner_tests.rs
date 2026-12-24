//! How the layer runs scripts and callbacks that are no frame's: an error reaches the script error
//! handler where it is raised (`Game::Lua::PushErrorHandler`), a texture's or font string's script
//! runs as a frame's does (`frame/ScriptArgs.cpp`), and each run is timed for its addon
//! (`profile/AddOnProfiler.cpp`).

use benilla_ui::script::pfui_host::session::{self, SessionStore};
use benilla_ui::script::{AddOnInfo, UiScript};

fn extended_with(store: Option<SessionStore>) -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    if let Some(store) = store {
        session::retain(script.lua(), store);
    }
    super::install(&script).unwrap();
    script.set_screen_size(1024.0, 768.0);
    script
}

fn extended() -> UiScript {
    extended_with(None)
}

/// A handler that keeps each message with the call stack it was raised on, and `Heard(tag)`, which
/// takes the one error since the last call and checks both.
const LISTEN: &str = r#"
  local heard = {}
  seterrorhandler(function(message)
    table.insert(heard, { message = message, stack = debugstack(1, 20, 20) })
  end)
  function RaiseHere(tag) error("boom " .. tag, 0) end
  function Heard(tag)
    local first = table.remove(heard, 1)
    assert(first, tag .. ": the handler heard nothing")
    assert(first.message == "boom " .. tag, tag .. ": heard " .. tostring(first.message))
    assert(string.find(first.stack, "RaiseHere", 1, true), tag .. ": raised on\n" .. first.stack)
    assert(table.getn(heard) == 0, tag .. ": heard more than one")
  end
"#;

#[test]
fn a_timers_and_a_callbacks_error_reaches_the_handler_on_its_own_stack() {
    let mut script = extended();
    script.run(LISTEN).unwrap();
    script
        .run(
            r#"
        C_Timer.After(0, function() RaiseHere("after") end)
        local n = 0
        Ticker = C_Timer.NewTicker(0, function(self)
          n = n + 1
          if n == 1 then return end
          self:Cancel()
          RaiseHere("ticker")
        end)
    "#,
        )
        .unwrap();
    script.tick(0.01);
    script.run(r#"Heard("after")"#).unwrap();
    script.tick(0.01);
    script.run(r#"Heard("ticker")"#).unwrap();

    script
        .run(
            r#"
        Calls = {}
        RegisterEventCallback("ENCOUNTER_STATE_CHANGED", function() RaiseHere("event") end)
        RegisterEventCallback("ENCOUNTER_STATE_CHANGED", function(owner, ...)
          table.insert(Calls, select('#', ...))
        end)
    "#,
        )
        .unwrap();
    script.fire_event("ENCOUNTER_STATE_CHANGED", vec![]);
    script
        .run(
            r#"
        Heard("event")
        -- The callback after the failed one still ran.
        assert(table.getn(Calls) == 1)
        local c = C_FunctionContainers.CreateCallback(function(a, b)
          assert(a == nil and b == 2)
          RaiseHere("container")
        end)
        assert(select('#', c:Invoke(nil, 2)) == 0)
        Heard("container")
    "#,
        )
        .unwrap();
    // Every one of them is in the host's log too.
    let logged = script.errors().join("\n");
    for tag in ["after", "ticker", "event", "container"] {
        assert!(logged.contains(&format!("boom {tag}")), "{tag}: {logged}");
    }
}

#[test]
fn a_protected_calls_error_reaches_the_handler_on_its_own_stack() {
    let script = extended();
    script.run(LISTEN).unwrap();
    script
        .run(
            r#"
        assert(select('#', securecall(function() RaiseHere("call") end)) == 0)
        Heard("call")
        assert(select('#', securecallfunction(function() RaiseHere("function") end)) == 0)
        Heard("function")
        local object = { m = function(self, tag) RaiseHere(tag) end }
        assert(select('#', securecallmethod(object, "m", "method")) == 0)
        Heard("method")
        local seen = {}
        secureexecuterange({ 10, 20, 30 }, function(key, value, extra)
          if value == 20 then RaiseHere("range") end
          table.insert(seen, key .. "=" .. value .. extra)
        end, "!")
        Heard("range")
        assert(table.concat(seen, " ") == "1=10! 3=30!", table.concat(seen, " "))
        -- A hook's error is its own: the hooked function answers.
        function Hooked(a) return a, nil end
        hooksecurefunc("Hooked", function() RaiseHere("hook") end)
        local a, b = Hooked(7)
        assert(a == 7 and select('#', Hooked(7)) == 2)
        -- Twice called, twice heard.
        local ok, err = pcall(Heard, "hook")
        assert(not ok and string.find(err, "more than one", 1, true), err)
        Heard("hook")
        -- The results keep their count, nils and all; a string names a global for securecall alone.
        assert(select('#', securecallfunction(function() return nil, nil end)) == 2)
        assert(securecall("math.max", 1) == nil)
    "#,
        )
        .unwrap();
}

#[test]
fn an_animations_and_a_regions_error_reaches_the_handler_on_its_own_stack() {
    let mut script = extended();
    script.run(LISTEN).unwrap();
    script
        .run(
            r#"
        F = CreateFrame("Frame")
        F:SetPoint("CENTER", nil, "CENTER", 0, 0); F:SetWidth(10); F:SetHeight(10)
        local group = F:CreateAnimationGroup()
        group:SetScript("OnPlay", function() RaiseHere("play") end)
        group:CreateAnimation("Alpha"):SetDuration(1)
        group:Play()
        Heard("play")
        group:SetScript("OnStop", function() Stopped = true end)
        group:HookScript("OnStop", function(self) assert(this == self) RaiseHere("stop") end)
        group:Stop()
        Heard("stop")
        assert(Stopped)
        T = F:CreateTexture()
        T:SetScript("OnHide", function() RaiseHere("hide") end)
        T:Hide()
    "#,
        )
        .unwrap();
    script.tick(0.01);
    script.run(r#"Heard("hide")"#).unwrap();
}

#[test]
fn a_regions_script_has_this_and_its_values_as_globals() {
    let mut script = extended();
    let doc = benilla_ui::framexml::parse(
        r#"<Ui><Frame name="Holder" enableMouse="true">
             <Size><AbsDimension x="100" y="100"/></Size>
             <Anchors><Anchor point="BOTTOMLEFT" relativePoint="BOTTOMLEFT">
               <Offset><AbsDimension x="100" y="100"/></Offset></Anchor></Anchors>
             <Layers><Layer level="ARTWORK">
               <Texture name="HolderIcon" setAllPoints="true">
                 <Scripts>
                   <OnLoad>this.loaded = self == this</OnLoad>
                   <OnEnter>table.insert(Log, this:GetName() .. " enter " .. tostring(arg1))</OnEnter>
                   <OnMouseDown>table.insert(Log, "down " .. arg1)</OnMouseDown>
                   <OnMouseUp>table.insert(Log, "up " .. arg1 .. tostring(arg2))</OnMouseUp>
                   <OnMouseWheel>table.insert(Log, "wheel " .. arg1)</OnMouseWheel>
                 </Scripts>
               </Texture>
             </Layer></Layers>
           </Frame></Ui>"#,
    )
    .unwrap();
    script
        .run("Log = {} this = 'outer' arg1 = 'a1' arg2 = 'a2'")
        .unwrap();
    let report = benilla_ui::loader::load(&script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    script.resolve();
    script.mouse_move(150.0, 150.0);
    script.mouse_button(150.0, 150.0, "LeftButton", true);
    script.mouse_button(150.0, 150.0, "LeftButton", false);
    script.mouse_wheel(150.0, 150.0, -1.0);
    script
        .run(
            r#"
        assert(HolderIcon.loaded == true)
        local said = table.concat(Log, ",")
        assert(said == "HolderIcon enter true,down LeftButton,up LeftButtontrue,wheel -1", said)
        -- Put back after each run.
        assert(this == "outer" and arg1 == "a1" and arg2 == "a2")
        -- Exactly the values the script has, and none while the modern arguments are off.
        local counts = {}
        HolderIcon:SetScript("OnHide", function(...) table.insert(counts, select('#', ...)) end)
        Holder:Hide(); Holder:Show()
        SetModernScriptArgs(false)
        Holder:Hide(); Holder:Show()
        SetModernScriptArgs(true)
        Count = table.concat(counts, ",")
    "#,
        )
        .unwrap();
    assert_eq!(script.eval::<String>("return Count").unwrap(), "1,0");
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// The soft-target tooltip fades and hides through `GameTooltip`'s Lua methods, which an addon may
/// wrap, and colours the name with FrameXML's function: an error in one is heard once and the pass
/// goes on.
#[test]
fn a_soft_tooltips_failing_hook_is_heard_once() {
    use benilla_ui::script::pfui_host::units;
    use benilla_ui::script::{UnitGuids, UnitState};
    let mut script = extended();
    super::tests::load_tooltip_template(&script);
    script
        .run(
            r#"
        local root = CreateFrame("Frame", "UIParent")
        root:SetWidth(1024) root:SetHeight(768) root:SetPoint("CENTER", nil, "CENTER", 0, 0)
        CreateFrame("GameTooltip", "GameTooltip", UIParent, "TestTooltipTemplate")
        GameTooltip:SetScript("OnTooltipSetDefaultAnchor", function()
          this:SetOwner(UIParent, "ANCHOR_NONE")
          this:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
        end)
        Called = ""
        local function failing(tag)
          return function(a) Called = Called .. tag .. " " error("boom " .. tag, 0) end
        end
        GameTooltip_UnitColor = failing("colour")
        GameTooltip.FadeOut, GameTooltip.Hide = failing("fade"), failing("hide")
        SetCVar("SoftTargetTooltipLocked", "1")
        SetCVar("SoftTargetTooltipDurationMs", "100")
    "#,
        )
        .unwrap();
    let bob = UnitState {
        guid: 7,
        exists: true,
        has_object: true,
        name: Some("Bob".into()),
        ..Default::default()
    };
    units::set_unit_states(script.lua(), [(7, bob.clone(), 0)]);
    script.set_unit("target", Some(bob));
    let target = |guid: u64| UnitGuids {
        player: 3,
        target: guid,
        held: std::collections::HashMap::from([(3, 0), (guid, 0)]),
        ..Default::default()
    };
    script.set_unit_guids(&target(7));
    let called = |script: &mut UiScript, seconds: f32| {
        script.tick(seconds);
        script
            .eval::<String>("local c = Called Called = '' return c")
            .unwrap()
    };
    assert_eq!(called(&mut script, 0.01), "colour ");
    assert!(script
        .eval::<bool>("return GameTooltip:IsShown() == 1")
        .unwrap());
    assert_eq!(called(&mut script, 0.05), "");
    assert_eq!(called(&mut script, 0.1), "fade ");
    assert_eq!(called(&mut script, 0.1), "");
    script.set_unit_guids(&target(0));
    assert_eq!(called(&mut script, 0.01), "hide ");
    assert_eq!(called(&mut script, 0.01), "");
    let errors = script.errors().join("\n");
    for tag in ["colour", "fade", "hide"] {
        let heard = errors.matches(&format!("boom {tag}")).count();
        assert_eq!(heard, 1, "{tag}: {errors}");
    }
}

/// Two addons in a scratch AddOns folder, each making a frame and what else the DLL gives an owner
/// while it loads; `AlphaWork` is work long enough to measure.
fn with_addons(script: &mut UiScript, tag: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("benilla-times-{tag}-{}", std::process::id()));
    for (name, body) in [
        (
            "Alpha",
            r#"
            function AlphaWork() local x = 0 for i = 1, 2000 do x = x + i end return x end
            AlphaFrame = CreateFrame("Frame")
            AlphaTexture = AlphaFrame:CreateTexture()
            AlphaGroup = AlphaFrame:CreateAnimationGroup()
            AlphaGroup:CreateAnimation("Alpha"):SetDuration(5)
            AlphaCallback = C_FunctionContainers.CreateCallback(function() AlphaWork() end)
            AlphaTicker = C_Timer.NewTicker(1, function() AlphaWork() end)
            -- Nothing is timed while an addon loads.
            AlphaFrame:SetScript("OnHide", function() AlphaWork() end)
            AlphaFrame:Hide(); AlphaFrame:Show()
            AlphaFrame:SetScript("OnHide", nil)
            "#,
        ),
        ("Beta", "BetaFrame = CreateFrame('Frame')"),
        ("Gamma", "GammaLoaded = true"),
    ] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(root.join(name).join("main.lua"), body).unwrap();
    }
    let addon = |name: &str| AddOnInfo {
        name: name.into(),
        interface: 11200,
        enabled: true,
        load_on_demand: true,
        files: vec!["main.lua".into()],
        ..Default::default()
    };
    script.register_addons(
        vec![addon("Alpha"), addon("Beta"), addon("Gamma")],
        Some(root.clone()),
        None,
        None,
    );
    script.note_addon_info_reply(&[]);
    root
}

/// Run `chunk`, end the frame, and answer whose scripts took time in it.
fn took(script: &mut UiScript, chunk: &str) -> String {
    script.run(chunk).unwrap();
    script.tick(0.01);
    script
        .eval::<String>(
            r#"
        local last, who = Enum.AddOnProfilerMetric.LastTime, ""
        for _, name in ipairs({ "Alpha", "Beta" }) do
          if C_AddOnProfiler.GetAddOnMetric(name, last) > 0 then who = who .. name end
        end
        assert((C_AddOnProfiler.GetOverallMetric(last) > 0) == (who ~= ""), who)
        return who
    "#,
        )
        .unwrap()
}

#[test]
fn the_addon_profiler_times_what_an_addon_made() {
    let store = SessionStore::default();
    let mut script = extended_with(Some(store.clone()));
    let root = with_addons(&mut script, "owners");
    assert_eq!(
        took(
            &mut script,
            "LoadAddOn('Alpha') LoadAddOn('Beta') LoadAddOn('Gamma')"
        ),
        "",
        "nothing is timed while an addon loads"
    );
    assert!(script
        .eval::<bool>("return GammaLoaded and AlphaTicker ~= nil")
        .unwrap());
    // A frame's script, and one of a frame made while that ran.
    assert_eq!(
        took(
            &mut script,
            r#"AlphaFrame:SetScript("OnUpdate", function()
                 AlphaWork()
                 AlphaChild = AlphaChild or CreateFrame("Frame")
               end)"#
        ),
        "Alpha"
    );
    assert_eq!(
        took(&mut script, r#"AlphaFrame:SetScript("OnUpdate", nil)"#),
        ""
    );
    assert_eq!(
        took(
            &mut script,
            r#"AlphaChild:SetScript("OnHide", function() AlphaWork() end) AlphaChild:Hide()"#
        ),
        "Alpha"
    );
    // A texture's script is its frame's.
    assert_eq!(
        took(
            &mut script,
            r#"AlphaTexture:SetScript("OnHide", function() AlphaWork() end) AlphaTexture:Hide()"#
        ),
        "Alpha"
    );
    assert_eq!(
        took(
            &mut script,
            r#"AlphaGroup:SetScript("OnPlay", function() AlphaWork() end) AlphaGroup:Play()"#
        ),
        "Alpha"
    );
    assert_eq!(took(&mut script, "AlphaGroup:Stop()"), "");
    // A container's call from the engine counts, one from Lua does not.
    assert_eq!(took(&mut script, "AlphaCallback:Invoke()"), "");
    script
        .run("RegisterEventCallback('ENCOUNTER_STATE_CHANGED', AlphaCallback)")
        .unwrap();
    script.fire_event("ENCOUNTER_STATE_CHANGED", vec![]);
    assert_eq!(took(&mut script, ""), "Alpha");
    // What nobody's addon made is nobody's time.
    assert_eq!(
        took(
            &mut script,
            r#"local f = CreateFrame("Frame")
               f:SetScript("OnHide", function() AlphaWork() end) f:Hide()
               C_Timer.After(0, function() AlphaWork() end)"#
        ),
        ""
    );
    // Only the outermost run counts: Alpha's script inside Beta's is Beta's time.
    assert_eq!(
        took(
            &mut script,
            r#"BetaFrame:SetScript("OnHide", function()
                 AlphaFrame:SetScript("OnHide", function() AlphaWork() end)
                 AlphaFrame:Hide()
               end)
               BetaFrame:Hide()"#
        ),
        "Beta"
    );
    // The ticker Alpha started while it loaded, due a second in.
    script.tick(1.0);
    assert_eq!(took(&mut script, "AlphaTicker:Cancel()"), "");
    script
        .run(
            r#"
        local M, P = Enum.AddOnProfilerMetric, C_AddOnProfiler
        assert(P.IsEnabled() == true and P.GetTicksPerSecond() == 1000000000)
        -- The ring still holds the ticker's frame.
        assert(P.GetAddOnMetric("Alpha", M.RecentAverageTime) > 0)
        assert(P.GetAddOnMetric("Alpha", M.PeakTime) >= P.GetAddOnMetric("Alpha", M.SessionAverageTime))
        -- Names compare exactly, and one without a record reads 0.
        assert(P.GetAddOnMetric("alpha", M.PeakTime) == 0 and P.GetAddOnMetric("Nope", 0) == 0)
        assert(P.GetAddOnMetric("Alpha\0x", M.PeakTime) == P.GetAddOnMetric("Alpha", M.PeakTime))
        -- The application takes the whole frame: ten milliseconds, and once a second.
        assert(math.abs(P.GetApplicationMetric(M.LastTime) - 10) < 0.01, P.GetApplicationMetric(M.LastTime))
        assert(math.abs(P.GetApplicationMetric(M.PeakTime) - 1000) < 0.01)
        assert(P.GetApplicationMetric(M.CountTimeOver1000Ms) == 1)
        assert(P.GetApplicationMetric(M.EncounterAverageTime) == 0)
        -- A record per addon that made something, the largest first; Gamma made nothing.
        local top = P.GetTopKAddOnsForMetric(M.SessionAverageTime, -1)
        assert(table.getn(top) == 2, table.getn(top))
        assert(top[1].addOnName == "Alpha" and top[2].addOnName == "Beta")
        assert(top[1].metricValue == P.GetAddOnMetric("Alpha", "0"))
        assert(table.getn(P.GetTopKAddOnsForMetric(0, 1.9)) == 1)
        assert(table.getn(P.GetTopKAddOnsForMetric(0, 0)) == 0)
        local function refused(want, f, ...)
          local ok, err = pcall(f, ...)
          assert(not ok and err == want, err)
        end
        refused("bad argument #1 to '?' (Usage: local result = C_AddOnProfiler.GetAddOnMetric(name, metric))",
          P.GetAddOnMetric, nil, 0)
        refused("bad argument #2 to '?' (Usage: local result = C_AddOnProfiler.GetAddOnMetric(name, metric))",
          P.GetAddOnMetric, "Alpha", 12)
        refused("bad argument #1 to '?' (Usage: local result = C_AddOnProfiler.GetApplicationMetric(metric))",
          P.GetApplicationMetric, -1)
        refused("bad argument #1 to '?' (Usage: local result = C_AddOnProfiler.GetOverallMetric(metric))",
          P.GetOverallMetric, "x")
        refused("bad argument #2 to '?' (Usage: local results = C_AddOnProfiler.GetTopKAddOnsForMetric(metric, k))",
          P.GetTopKAddOnsForMetric, 0)
        refused("bad argument #2 to '?' (outside of expected range -2147483648 to 2147483647 - "
          .. "Usage: local results = C_AddOnProfiler.GetTopKAddOnsForMetric(metric, k))",
          P.GetTopKAddOnsForMetric, 0, 3e9)
    "#,
        )
        .unwrap();
    // The records outlive the interface: a reload goes on counting.
    drop(script);
    let mut script = extended_with(Some(store));
    script
        .run(
            r#"
        local M, P = Enum.AddOnProfilerMetric, C_AddOnProfiler
        assert(P.GetAddOnMetric("Alpha", M.SessionAverageTime) > 0)
        assert(P.GetApplicationMetric(M.CountTimeOver1000Ms) == 1)
    "#,
        )
        .unwrap();
    script.tick(0.01);
    std::fs::remove_dir_all(root).ok();
}
