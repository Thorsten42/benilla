//! The debug tools' engine half: the script profiler (`profile/Cpu.cpp`, `ScriptTime.cpp`,
//! `FrameTime.cpp`), the owner tags, the event listener list, the addon load marks and private
//! tables, the source locations, the frame stack tooltip and the API documentation.

use benilla_ui::script::{AddOnInfo, UiScript};

/// A VM with the layer, `scriptProfile` saved as `profile` before it installs, as a login reads
/// it.
fn with_profile(profile: bool) -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    if profile {
        script.set_cvar_saved_base([("scriptProfile".to_string(), "1".to_string())]);
    }
    super::install(&script).unwrap();
    script
}

/// Two addons in a scratch AddOns folder: `Alpha` (its private table open to others, a file
/// that raises after it set up), `Beta` (closed), each load-on-demand.
fn with_addons(script: &mut UiScript, tag: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("benilla-profile-{tag}-{}", std::process::id()));
    for (name, body) in [
        (
            "Alpha",
            "local _, private = ...\n\
             private.value = 42\n\
             function AlphaWork()\n\
               local x = 0\n\
               for i = 1, 200000 do x = x + i end\n\
               return x\n\
             end\n\
             AlphaTable = {}\n\
             error('Alpha breaks while it loads')\n",
        ),
        (
            "Beta",
            "local _, private = ...\nprivate.value = 7\nfunction BetaWork() return 1 end\n",
        ),
    ] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(root.join(name).join("main.lua"), body).unwrap();
    }
    let addon = |name: &str, table_access: bool| AddOnInfo {
        name: name.into(),
        interface: 11200,
        enabled: true,
        load_on_demand: true,
        files: vec!["main.lua".into()],
        table_access,
        ..Default::default()
    };
    script.register_addons(
        vec![addon("Alpha", true), addon("Beta", false)],
        Some(root.clone()),
        None,
        None,
    );
    script.note_addon_info_reply(&[]);
    root
}

#[test]
fn the_profiler_splits_own_and_inclusive_time_and_charges_the_defining_addon() {
    let mut script = with_profile(true);
    let root = with_addons(&mut script, "charge");
    script
        .run(
            r#"
        seterrorhandler(function() end)
        LoadAddOn('Alpha'); LoadAddOn('Beta')
        -- Not a tail call: a tail call ends the caller's record where it jumps.
        local function Outer() local x = AlphaWork() return x end
        for _ = 1, 3 do Outer() end
        BetaWork()
        local own, calls = GetFunctionCPUUsage(AlphaWork, false)
        local total = GetFunctionCPUUsage(AlphaWork)
        assert(calls == 3 and own > 0 and total >= own, own .. ' ' .. total)
        local outerOwn, outerCalls = GetFunctionCPUUsage(Outer, false)
        local outerTotal = GetFunctionCPUUsage(Outer, true)
        assert(outerCalls == 3, outerCalls)
        -- The caller's own time leaves the callee out; its inclusive time holds it.
        assert(outerTotal >= total and outerOwn < total, outerOwn .. ' ' .. outerTotal)
        -- The argument is read as the engine reads a flag: a nil that is given is false.
        for _, no in ipairs({ false, 0, '0', 'off' }) do
          assert(GetFunctionCPUUsage(Outer, no) == outerOwn, tostring(no))
        end
        assert(GetFunctionCPUUsage(Outer, nil) == outerOwn)
        assert(GetFunctionCPUUsage(Outer) == outerTotal and GetFunctionCPUUsage(Outer, 1) == outerTotal)
        UpdateAddOnCPUUsage()
        local alpha = GetAddOnCPUUsage('Alpha')
        assert(alpha >= own, alpha .. ' ' .. own)
        assert(GetAddOnCPUUsage('alpha') == alpha and GetAddOnCPUUsage(1) == alpha)
        assert(GetAddOnCPUUsage('Beta') < alpha and GetAddOnCPUUsage('Nope') == 0)
        local ok, err = pcall(GetAddOnCPUUsage, 9)
        assert(not ok and err == 'AddOn index must be in the range of 1 to 2', err)
        ok, err = pcall(GetAddOnCPUUsage, {})
        assert(not ok and err == 'Usage: GetAddOnCPUUsage(index or "name")', err)
        ok, err = pcall(GetFunctionCPUUsage, 'AlphaWork')
        assert(not ok and err == 'Usage: GetFunctionCPUUsage(function[, includeSubroutines])', err)
        -- The owner tags: the addon's function and table, a macro's, the client's.
        assert(_classicapi_GcTagOf(AlphaWork) == 'Alpha' and _classicapi_GcTagOf(AlphaTable) == 'Alpha')
        assert(_classicapi_GcTagOf(GetTime) == nil and _classicapi_GcTagOf(5) == nil)
        RunScript('MacroWork = function() end MacroTag = _classicapi_GcTagOf(MacroWork)')
        assert(MacroTag == '0x0083DE24', tostring(MacroTag))
        -- A reset clears the records and the sums.
        ResetCPUUsage()
        assert(select(2, GetFunctionCPUUsage(AlphaWork)) == 0 and GetAddOnCPUUsage('Alpha') == 0)
        assert(GetScriptCPUUsage() == 0 and GetEventCPUUsage() == 0)
    "#,
        )
        .unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn a_profile_changes_no_script_result_and_off_it_counts_nothing() {
    const WORK: &str = r#"
        local function fib(n) if n < 2 then return n end return fib(n - 1) + fib(n - 2) end
        local function tail(n, acc) if n == 0 then return acc end return tail(n - 1, acc + n) end
        local ok, err = pcall(function() local t = nil; return t.x end)
        local parts = {}
        for word in string.gfind('a b c', '%a') do table.insert(parts, word) end
        Result = fib(15) .. ':' .. tail(500, 0) .. ':' .. tostring(ok) .. ':' .. table.concat(parts)
        Probe = fib
    "#;
    let off = with_profile(false);
    let on = with_profile(true);
    off.run(WORK).unwrap();
    on.run(WORK).unwrap();
    let result = |s: &UiScript| s.eval::<String>("return Result").unwrap();
    assert_eq!(result(&off), result(&on));
    assert_eq!(result(&on), "610:125250:false:abc");
    // Off, nothing counts and no time is read; turning the CVar on waits for the next VM.
    off.run(
        r#"
        SetCVar('scriptProfile', '1')
        assert(GetCVar('scriptProfile') == '1')
        Probe(10)
        local ms, calls = GetFunctionCPUUsage(Probe)
        assert(ms == 0 and calls == 0)
        UpdateAddOnCPUUsage()
        assert(GetScriptCPUUsage() == 0)
        local f = CreateFrame('Frame')
        assert(GetFrameCPUUsage(f) == 0)
    "#,
    )
    .unwrap();
    on.run("local ms, calls = GetFunctionCPUUsage(Probe); assert(calls == 1973 and ms > 0, calls)")
        .unwrap();
}

#[test]
fn handler_runs_charge_the_script_and_event_totals_and_their_frames() {
    let mut script = with_profile(true);
    script
        .run(
            r#"
        Parent = CreateFrame('Frame')
        Child = CreateFrame('Frame', nil, Parent)
        -- A slot reads its function's record, so each slot gets its own function.
        Parent:RegisterEvent('PLAYER_LOGIN')
        Parent:SetScript('OnEvent', function() local x = 0 for i = 1, 100000 do x = x + i end end)
        Child:RegisterEvent('PLAYER_LOGIN')
        Child:SetScript('OnEvent', function() local x = 0 for i = 1, 100000 do x = x + i end end)
        -- Never run: no time, no call.
        Child:SetScript('OnShow', function() end)
    "#,
        )
        .unwrap();
    script.run("ResetCPUUsage()").unwrap();
    script.fire_event("PLAYER_LOGIN", vec![]);
    script
        .run(
            r#"
        local script = GetScriptCPUUsage()
        local events, signals = GetEventCPUUsage('ignored')
        assert(signals == 1, signals)
        assert(events > 0 and script >= events, script .. ' ' .. events)
        local own, ownCalls = GetFrameCPUUsage(Parent, false)
        local all, allCalls = GetFrameCPUUsage(Parent)
        assert(ownCalls == 1 and allCalls == 2 and all > own, ownCalls .. ' ' .. allCalls)
        local child, childCalls = GetFrameCPUUsage(Child)
        assert(childCalls == 1 and child > 0)
        local ok, err = pcall(GetFrameCPUUsage)
        assert(not ok and string.find(err, 'Usage: GetFrameCPUUsage(frame[, includeChildren])', 1, true), err)
        ok, err = pcall(GetFrameCPUUsage, {})
        assert(not ok and string.find(err, "Couldn't find 'this' in frame object", 1, true), err)
        ok, err = pcall(GetFrameCPUUsage, Parent:CreateTexture())
        assert(not ok and string.find(err, 'Wrong object type, expected frame', 1, true), err)
    "#,
        )
        .unwrap();
}

#[test]
fn the_registered_frames_come_back_in_walk_order() {
    let script = with_profile(false);
    script
        .run(
            r#"
        -- The layer's own frames may listen already: these two come after them.
        local before = select('#', GetFramesRegisteredForEvent('PLAYER_LOGIN'))
        local unloading = select('#', GetFramesRegisteredForEvent('ADDONS_UNLOADING'))
        local a, b = CreateFrame('Frame', 'RegA'), CreateFrame('Frame', 'RegB')
        b:RegisterEvent('PLAYER_LOGIN'); a:RegisterEvent('player_login')
        a:RegisterEvent('ADDONS_UNLOADING')
        local listed = { GetFramesRegisteredForEvent('PLAYER_LOGIN') }
        assert(table.getn(listed) == before + 2)
        assert(listed[before + 1] == b and listed[before + 2] == a)
        -- Registering again keeps the place.
        b:RegisterEvent('PLAYER_LOGIN')
        listed = { GetFramesRegisteredForEvent('PLAYER_LOGIN') }
        assert(table.getn(listed) == before + 2 and listed[before + 1] == b)
        -- `RegisterEvent` takes any case; the lookup only the table's own spelling.
        assert(select('#', GetFramesRegisteredForEvent('Player_Login')) == 0)
        assert(select('#', GetFramesRegisteredForEvent('NO_SUCH_EVENT')) == 0)
        assert(select('#', GetFramesRegisteredForEvent({})) == 0)
        listed = { GetFramesRegisteredForEvent('ADDONS_UNLOADING') }
        assert(table.getn(listed) == unloading + 1 and listed[unloading + 1] == a)
        b:UnregisterEvent('PLAYER_LOGIN')
        listed = { GetFramesRegisteredForEvent('PLAYER_LOGIN') }
        assert(table.getn(listed) == before + 1 and listed[before + 1] == a)
    "#,
        )
        .unwrap();
}

#[test]
fn a_load_error_marks_its_addon_and_an_open_private_table_is_shared() {
    let mut script = with_profile(false);
    let root = with_addons(&mut script, "marks");
    script
        .run(
            r#"
        seterrorhandler(function() end)
        assert(not C_AddOns.DoesAddOnHaveLoadError('Alpha'))
        LoadAddOn('Alpha'); LoadAddOn('Beta')
        assert(C_AddOns.DoesAddOnHaveLoadError('Alpha') and C_AddOns.DoesAddOnHaveLoadError(1))
        -- The name compares case and all.
        assert(not C_AddOns.DoesAddOnHaveLoadError('alpha'))
        assert(not C_AddOns.DoesAddOnHaveLoadError('Beta') and not C_AddOns.DoesAddOnHaveLoadError('Nope'))
        local ok, err = pcall(C_AddOns.DoesAddOnHaveLoadError, {})
        assert(not ok and string.find(err, 'Usage: local hadError = C_AddOns.DoesAddOnHaveLoadError(name)', 1, true), err)
        -- An error after the load marks nothing.
        pcall(error, 'later')
        assert(not C_AddOns.DoesAddOnHaveLoadError('Beta'))
        assert(C_AddOns.GetAddOnLocalTable('Alpha').value == 42)
        assert(C_AddOns.GetAddOnLocalTable('alpha').value == 42)
        assert(select('#', C_AddOns.GetAddOnLocalTable('Beta')) == 0)
        assert(select('#', C_AddOns.GetAddOnLocalTable('Nope')) == 0)
    "#,
        )
        .unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn the_unloading_signal_reaches_its_listeners_with_the_closing_flag() {
    let mut script = with_profile(false);
    script
        .run(
            r#"
        Heard = {}
        local f = CreateFrame('Frame')
        f:RegisterEvent('ADDONS_UNLOADING')
        f:SetScript('OnEvent', function() table.insert(Heard, event .. ':' .. tostring(arg1)) end)
    "#,
        )
        .unwrap();
    benilla_ui::script::pfui_host::addon_load::fire_unloading(&mut script, true);
    benilla_ui::script::pfui_host::addon_load::fire_unloading(&mut script, false);
    script
        .run("assert(table.concat(Heard, ',') == 'ADDONS_UNLOADING:true,ADDONS_UNLOADING:false', table.concat(Heard, ','))")
        .unwrap();
}

#[test]
fn source_locations_name_the_creating_line_or_the_element() {
    let script = with_profile(false);
    let doc = benilla_ui::framexml::parse(
        "<Ui>\n\
         <Texture name=\"LocTemplate\" virtual=\"true\"/>\n\
         <Frame name=\"LocFrame\">\n\
           <Layers><Layer>\n\
             <Texture name=\"LocFrameTex\"/>\n\
           </Layer></Layers>\n\
           <Frames><Frame name=\"LocChild\"/></Frames>\n\
         </Frame>\n\
         </Ui>",
    )
    .unwrap();
    let report =
        benilla_ui::loader::load_in(&script, &doc, "Interface/AddOns/Alpha/Alpha.xml", &|_| None);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    script
        .run_chunk_named(
            b"\n\
              LocMade = CreateFrame('Frame', nil, LocFrame)\n\
              LocTex = LocMade:CreateTexture()\n\
              LocFromTemplate = LocMade:CreateTexture(nil, nil, 'LocTemplate')\n\
              LocString = LocMade:CreateFontString()\n",
            "@Interface\\AddOns\\Alpha\\Alpha.lua",
        )
        .unwrap();
    script
        .run(
            r#"
        local function is(object, expected)
          local at = object:GetSourceLocation()
          assert(at == expected, tostring(at) .. ' ~= ' .. tostring(expected))
        end
        is(LocFrame, 'Interface\\AddOns\\Alpha\\Alpha.xml:3')
        is(LocFrameTex, 'Interface\\AddOns\\Alpha\\Alpha.xml:5')
        is(LocChild, 'Interface\\AddOns\\Alpha\\Alpha.xml:7')
        is(LocMade, 'Interface\\AddOns\\Alpha\\Alpha.lua:2')
        is(LocTex, 'Interface\\AddOns\\Alpha\\Alpha.lua:3')
        is(LocFromTemplate, 'Interface\\AddOns\\Alpha\\Alpha.xml:2')
        is(LocString, 'Interface\\AddOns\\Alpha\\Alpha.lua:5')
        -- A frame made from a string chunk names it; an excluded file is stepped over.
        local made = CreateFrame('Frame')
        assert(string.find(made:GetSourceLocation(), '^%[string'), made:GetSourceLocation())
        AddSourceLocationExclude('alpha.lua')
    "#,
        )
        .unwrap();
    script
        .run_chunk_named(
            b"function LocFactory() return CreateFrame('Frame') end\n",
            "@Interface\\AddOns\\Alpha\\Alpha.lua",
        )
        .unwrap();
    script
        .run_chunk_named(
            b"\nLocFactored = LocFactory()\n",
            "@Interface\\AddOns\\Beta\\Beta.lua",
        )
        .unwrap();
    script
        .run(
            r#"
        local at = LocFactored:GetSourceLocation()
        assert(at == 'Interface\\AddOns\\Beta\\Beta.lua:2', at)
    "#,
        )
        .unwrap();
}

#[test]
fn the_frame_stack_lists_the_frames_under_the_cursor_and_highlights_one() {
    let mut script = with_profile(false);
    crate::tests::load_tooltip_template(&script);
    script
        .run(
            r#"
        UIParent = UIParent or CreateFrame('Frame', 'UIParent')
        StackBig = CreateFrame('Frame', 'StackBig')
        StackBig:SetFrameStrata('HIGH')
        StackBig:SetPoint('BOTTOMLEFT', 0, 0)
        StackBig:SetWidth(200); StackBig:SetHeight(200)
        StackSmall = CreateFrame('Button', 'StackSmall', StackBig)
        StackSmall:SetPoint('BOTTOMLEFT', StackBig, 'BOTTOMLEFT', 10, 10)
        StackSmall:SetWidth(50); StackSmall:SetHeight(50)
        StackTex = StackSmall:CreateTexture('StackTex')
        StackTex:SetAllPoints(StackSmall)
        Seen = {}
        StackTip = CreateFrame('GameTooltip', 'StackTip', UIParent, 'TestTooltipTemplate')
        StackTip:SetScript('OnTooltipSetFrameStack', function() table.insert(Seen, arg1 or false) end)
    "#,
        )
        .unwrap();
    script.mouse_move(20.0, 20.0);
    script
        .run(
            r#"
        StackTip:SetOwner(UIParent, 'ANCHOR_NONE')
        local first = StackTip:SetFrameStack(false, true)
        local lines = {}
        for i = 1, StackTip:NumLines() do
          table.insert(lines, getglobal('StackTipTextLeft' .. i):GetText() or '')
        end
        local text = table.concat(lines, '|')
        assert(string.find(text, 'HIGH', 1, true), text .. ' ' .. table.concat({GetCursorPosition()}, ',') .. ' ' .. tostring(StackSmall:GetLeft()) .. ',' .. tostring(StackSmall:GetBottom()))
        assert(string.find(text, '--><1> StackSmall', 1, true) and string.find(text, '<1>    StackTex', 1, true), text)
        assert(string.find(text, '   <0> StackBig', 1, true) and string.find(text, 'SOURCE', 1, true), text)
        assert(string.find(text, '-->', 1, true) and string.find(text, 'ANCHORS', 1, true), text)
        assert(first ~= nil and Seen[1] == first)
        -- The highlight moves and wraps; it stays where it is between calls.
        local second = StackTip:SetFrameStack(false, true, 1)
        assert(second ~= first)
        assert(StackTip:SetFrameStack(false, true) == second)
        assert(StackTip:SetFrameStack(false, true, -1) == first)
    "#,
        )
        .unwrap();
}

#[test]
fn the_api_documentation_lists_the_layers_systems() {
    let script = with_profile(false);
    script
        .run(
            r#"
        local systems = C_APIDocumentation.GetSystems()
        local found = {}
        for i, name in ipairs(systems) do
          found[name] = true
          if i > 1 then assert(string.lower(systems[i - 1]) <= string.lower(name)) end
        end
        assert(found.AddOns and found.SimpleFrameAPI and found.ProfileGlobals and found.APIDocumentation)
        local addons = C_APIDocumentation.GetSystem('addons')
        assert(addons.Name == 'AddOns' and addons.Namespace == 'C_AddOns' and addons.Type == 'System')
        local listed = {}
        for _, f in ipairs(addons.Functions) do listed[f.Name] = f.Type end
        assert(listed.DoesAddOnHaveLoadError == 'Function' and listed.GetAddOnLocalTable == 'Function')
        local profile = C_APIDocumentation.GetSystem('ProfileGlobals')
        listed = {}
        for _, f in ipairs(profile.Functions) do listed[f.Name] = true end
        assert(listed.GetFunctionCPUUsage and listed.GetFrameCPUUsage)
        local tooltip = C_APIDocumentation.GetSystem('GameTooltipAPI')
        assert(tooltip.Type == 'ScriptObject')
        assert(select('#', C_APIDocumentation.GetSystem('NoSuchSystem')) == 0)
        local ok, err = pcall(C_APIDocumentation.GetSystem)
        assert(not ok and err == 'Usage: C_APIDocumentation.GetSystem(name)', err)
    "#,
        )
        .unwrap();
}

#[test]
fn a_font_string_keeps_its_word_wrap_flag() {
    let script = with_profile(false);
    script
        .run(
            r#"
        local fs = CreateFrame('Frame'):CreateFontString()
        assert(fs:CanWordWrap() == 1)
        fs:SetWordWrap(false); assert(fs:CanWordWrap() == nil)
        fs:SetWordWrap(); assert(fs:CanWordWrap() == 1)
        fs:SetWordWrap(0); assert(fs:CanWordWrap() == nil)
        fs:SetWordWrap(1); assert(fs:CanWordWrap() == 1)
        fs:SetWordWrap(nil); assert(fs:CanWordWrap() == nil)
    "#,
        )
        .unwrap();
}

#[test]
fn signals_count_with_profiling_off_and_only_where_a_frame_listens() {
    let mut script = with_profile(false);
    script
        .run(
            r#"
        local f = CreateFrame('Frame')
        f:RegisterEvent('PLAYER_LOGIN')
        f:SetScript('OnEvent', function() end)
        ResetCPUUsage()
    "#,
        )
        .unwrap();
    script.fire_event("PLAYER_LOGIN", vec![]);
    script.fire_event("PLAYER_LOGIN", vec![]);
    script
        .run(
            r#"
        local ms, signals = GetEventCPUUsage()
        assert(ms == 0 and signals == 2, ms .. ' ' .. signals)
        assert(GetScriptCPUUsage() == 0)
        ResetCPUUsage()
        assert(select(2, GetEventCPUUsage()) == 0)
    "#,
        )
        .unwrap();
}
