//! Script arguments and frame behaviour of later clients that the DLL adds to 1.12's own scripts:
//! `OnTextChanged`'s `userInput` (`editbox/TextChanged.cpp`), `OnEnter` / `OnLeave`'s `motion`
//! (`frame/EnterLeaveMotion.cpp`), `OnSizeChanged`'s units (`frame/SizeChanged.cpp`),
//! `PLAYER_ENTERING_WORLD`'s two flags (`event/EnteringWorld.cpp`), `SetParent`'s show
//! (`frame/ParentVisibility.cpp`) and the CVar getters' answer for an unknown name
//! (`cvar/Unknown.cpp`).

use benilla_ui::script::UiScript;

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_screen_size(1024.0, 768.0);
    script
}

/// An insert or a delete is the user's; `SetText`'s insert is not, and its clear leaves the bit.
#[test]
fn on_text_changed_says_whether_the_user_changed_the_text() {
    let mut script = extended();
    script
        .run(
            r#"
        Seen = {}
        local box = CreateFrame("EditBox", "InputBox")
        box:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        box:SetWidth(100); box:SetHeight(20)
        box:SetScript("OnTextChanged", function(self, userInput)
          table.insert(Seen, tostring(userInput) .. (self == this and "" or "!"))
        end)
    "#,
        )
        .unwrap();
    // The new box's first flush, then an insert, a `SetText`, and an insert that an empty
    // `SetText` follows in the same frame.
    script.tick(0.01);
    script.run(r#"InputBox:Insert("ab")"#).unwrap();
    script.tick(0.01);
    script.run(r#"InputBox:SetText("abc")"#).unwrap();
    script.tick(0.01);
    script
        .run(r#"InputBox:Insert("d") InputBox:SetText("")"#)
        .unwrap();
    script.tick(0.01);
    assert!(script.errors().is_empty(), "{:?}", script.errors());
    let seen: String = script.eval("return table.concat(Seen, ',')").unwrap();
    assert_eq!(seen, "false,true,false,true");
}

/// A mouse move's enter and leave say `true`; a frame hidden under a still cursor leaves with
/// `false`, and so does the walk's re-run that enters the frame behind it.
#[test]
fn on_enter_and_on_leave_say_whether_the_mouse_moved() {
    let mut script = extended();
    script
        .run(
            r#"
        Seen = {}
        local function watch(name, level)
          local f = CreateFrame("Frame", name)
          f:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
          f:SetWidth(100); f:SetHeight(100)
          f:SetFrameLevel(level)
          f:EnableMouse(true)
          f:SetScript("OnEnter", function(self, motion)
            table.insert(Seen, name .. " enter " .. tostring(motion))
          end)
          f:SetScript("OnLeave", function(self, motion)
            table.insert(Seen, name .. " leave " .. tostring(motion))
          end)
        end
        watch("Back", 1)
        watch("Front", 5)
    "#,
        )
        .unwrap();
    script.resolve();
    script.mouse_move(150.0, 150.0);
    script.mouse_move(500.0, 500.0);
    script.mouse_move(150.0, 150.0);
    script.run("Front:Hide()").unwrap();
    script.tick(0.01);
    assert!(script.errors().is_empty(), "{:?}", script.errors());
    let seen: String = script.eval("return table.concat(Seen, ',')").unwrap();
    assert_eq!(
        seen,
        "Front enter true,Front leave true,Front enter true,Front leave false,Back enter false"
    );
}

/// The handler reads the size `GetWidth` and `GetHeight` answer, not the screen rect's layout
/// units.
#[test]
fn on_size_changed_reads_the_frames_own_units() {
    let mut script = extended();
    script
        .run(
            r#"
        local f = CreateFrame("Frame", "Sized")
        f:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        f:SetScale(2)
        f:SetScript("OnSizeChanged", function(self, w, h) W, H, A1, A2 = w, h, arg1, arg2 end)
        f:SetWidth(20); f:SetHeight(10)
    "#,
        )
        .unwrap();
    script.tick(0.01);
    assert!(script.errors().is_empty(), "{:?}", script.errors());
    let close: bool = script
        .eval("return math.abs(W - 20) < 0.01 and math.abs(H - 10) < 0.01 and A1 == W and A2 == H")
        .unwrap();
    assert!(close, "{:?}", script.eval::<String>("return W .. ' ' .. H"));
}

/// A login's first entry says initial, a `/reload`'s says reloading, a later one neither.
#[test]
fn player_entering_world_says_a_login_from_a_reload_from_a_worldport() {
    const WATCH: &str = r#"
        Seen = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("PLAYER_ENTERING_WORLD")
        f:SetScript("OnEvent", function(self, event, initial, reloading)
          table.insert(Seen, tostring(initial) .. "/" .. tostring(reloading))
        end)
    "#;
    let mut login = extended();
    login.run(WATCH).unwrap();
    login.fire_world_enter();
    login.fire_world_enter();
    let seen: String = login.eval("return table.concat(Seen, ',')").unwrap();
    assert_eq!(seen, "1/nil,nil/nil");

    let mut reload = extended();
    reload.built_by_reload();
    reload.run(WATCH).unwrap();
    reload.fire_world_enter();
    reload.fire_world_enter();
    let seen: String = reload.eval("return table.concat(Seen, ',')").unwrap();
    assert_eq!(seen, "nil/1,nil/nil");
}

/// A shown frame that was invisible under a hidden parent comes visible under a visible one.
#[test]
fn set_parent_shows_a_shown_frame_under_a_visible_parent() {
    let script = extended();
    script
        .run(
            r#"
        local closed = CreateFrame("Frame") closed:Hide()
        local child = CreateFrame("Frame", nil, closed)
        local shows = 0
        child:SetScript("OnShow", function() shows = shows + 1 end)
        assert(child:IsShown() and not child:IsVisible())
        local open = CreateFrame("Frame")
        child:SetParent(open)
        assert(child:IsVisible() and shows == 1)
        -- A hidden frame stays hidden, and a visible one is shown once as before.
        local off = CreateFrame("Frame", nil, closed) off:Hide()
        off:SetParent(open)
        assert(not off:IsVisible())
        child:SetParent(nil)
        assert(child:IsVisible() and shows == 2)
    "#,
        )
        .unwrap();
}

/// Both getters answer nothing for a name no CVar has, where 1.12 raises; their usage errors stay.
#[test]
fn the_cvar_getters_answer_nothing_for_an_unknown_name() {
    let script = extended();
    script
        .run(
            r#"
        assert(select('#', GetCVar("noSuchCVar")) == 0)
        assert(select('#', GetCVarDefault("noSuchCVar")) == 0)
        assert(select('#', C_CVar.GetCVarDefault("noSuchCVar")) == 0)
        assert(select('#', GetCVarDefault(12345)) == 0)
        assert(type(GetCVarDefault("autoStand")) == "string")
        assert(not pcall(GetCVarDefault))
        assert(not pcall(GetCVarDefault, {}))
    "#,
        )
        .unwrap();
}

/// ClassicAPI's `text/Grammar.cpp`: `SetText` runs 4.3.4's `|4singular:plural;` rule, and a
/// message frame's shown line with it.
#[test]
fn set_text_picks_the_plural_form_of_a_count() {
    let script = extended();
    script
        .run(
            r#"
        local host = CreateFrame("Frame")
        local fs = host:CreateFontString(nil, "ARTWORK")
        fs:SetFont("Fonts\\FRIZQT__.TTF", 12)
        fs:SetText("1 |4day:days;")
        assert(fs:GetText() == "1 day", fs:GetText())
        fs:SetText("12 |4day:days; left")
        assert(fs:GetText() == "12 days left", fs:GetText())
    "#,
        )
        .unwrap();
}

/// ClassicAPI's `luaenv/Fenv.cpp`: 5.1's `setfenv` answers the function it changed and has no
/// protection check, and `getfenv` answers the environment's metatable's `__environment`.
#[test]
fn the_environment_functions_are_lua_51s() {
    let script = extended();
    script
        .run(
            r#"
        local env = setmetatable({}, { __index = getfenv(0) })
        local f = setfenv(function() return marker end, env)
        assert(type(f) == "function")
        env.marker = 7
        assert(f() == 7)
        assert(getfenv(f) == env)
        -- A raw `__fenv` field is 5.0's stand-in, which 5.1 does not read.
        env.__fenv = "hidden"
        assert(getfenv(f) == env)
        assert(setfenv(f, env) == f)
        getmetatable(env).__environment = "shown"
        assert(getfenv(f) == "shown")
        -- The stand-in hides the environment; it does not lock it.
        local other = {}
        assert(setfenv(f, other) == f)
        assert(getfenv(f) == other)
    "#,
        )
        .unwrap();
}

/// ClassicAPI's `baselib/StringFormat.cpp`: `string.format` takes a two-digit argument number,
/// which the later clients' combat log strings use ("(%10$s %8$s Gained)").
#[test]
fn string_format_takes_a_two_digit_argument_number() {
    let script = extended();
    script
        .run(
            r#"
        local s = string.format("%10$s %2$s", "a", "b", "c", "d", "e", "f", "g", "h", "i", "j")
        assert(s == "j b", s)
        -- After `%10$s` the next plain spec takes argument 11.
        local t = format("%10$d-%d", 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11)
        assert(t == "10-11", t)
    "#,
        )
        .unwrap();
}

/// ClassicAPI's `chat/ChatTokens.cpp`: `%f` in a sent line is the focus's name, or
/// `FOCUS_TOKEN_NOT_FOUND` with none; a line with no code of the layer's is left to the stock pass.
#[test]
fn a_sent_lines_focus_code_names_the_focus_or_its_stand_in() {
    let script = extended();
    script
        .run(r#"FOCUS_TOKEN_NOT_FOUND = "<no focus>""#)
        .unwrap();
    let rewrite = |text: &str| {
        benilla_ui::script::pfui_host::chat_tokens::rewrite(script.lua(), text, 0, |_| None)
    };
    assert_eq!(
        rewrite("kill %f now").as_deref(),
        Some("kill <no focus> now")
    );
    assert_eq!(rewrite("50% %F%").as_deref(), Some("50% <no focus>%"));
    assert_eq!(rewrite("100% sure, %t"), None);
}

/// ClassicAPI's `classes/ColorWatch.cpp`: a write to a colour global, or into the table
/// `RAID_CLASS_COLORS` or `ITEM_QUALITY_COLORS` holds now, calls the addon's repair from inside the
/// assignment; a `rawset`, another global and a table a global no longer holds call nothing.
#[test]
fn a_write_to_a_colour_global_runs_the_addons_repair_inside_the_assignment() {
    let script = extended();
    script
        .run(
            r#"
        local seen = {}
        function CAPI_RepairColorGlobal(name) table.insert(seen, name) end
        NORMAL_FONT_COLOR = { r = 1, g = 1, b = 1 }
        RAID_CLASS_COLORS = { MAGE = { r = 0, g = 0, b = 1 } }
        local first = RAID_CLASS_COLORS
        RAID_CLASS_COLORS.MAGE = { r = 1, g = 0, b = 0 }
        RAID_CLASS_COLORS["ROGUE"] = { r = 1, g = 1, b = 0 }
        rawset(RAID_CLASS_COLORS, "DRUID", {})
        ITEM_QUALITY_COLORS = {}
        ITEM_QUALITY_COLORS[4] = {}
        SomeOtherGlobal = 1
        RAID_CLASS_COLORS = {}
        first.MAGE = nil
        local want = "NORMAL_FONT_COLOR,RAID_CLASS_COLORS,RAID_CLASS_COLORS,RAID_CLASS_COLORS,"
          .. "ITEM_QUALITY_COLORS,ITEM_QUALITY_COLORS,RAID_CLASS_COLORS"
        assert(table.concat(seen, ",") == want, table.concat(seen, ","))

        function CAPI_RepairColorGlobal(name)
          if name == "HIGHLIGHT_FONT_COLOR" then HIGHLIGHT_FONT_COLOR.fixed = true end
        end
        HIGHLIGHT_FONT_COLOR = {}
        assert(HIGHLIGHT_FONT_COLOR.fixed, "the repair ran before the next statement")
    "#,
        )
        .unwrap();
}

/// ClassicAPI's `macro/ByName.cpp`: the four macro functions take a name, and an unknown name
/// is as harmless as an index out of range.
#[test]
fn the_macro_functions_take_a_name() {
    let script = extended();
    script
        .run(
            r#"
        local index = CreateMacro("Named", 1, "/dance", nil, nil)
        assert(GetMacroInfo("Named") == "Named")
        assert(GetMacroInfo("named") == "Named", "the name matches without case")
        assert(GetMacroInfo("NoSuch") == nil)
        DeleteMacro("NoSuch")
        PickupMacro("NoSuch")
        EditMacro("Named", "Renamed", 1, "/sit", nil, nil)
        assert(GetMacroInfo(index) == "Renamed")
        DeleteMacro("Renamed")
        assert(GetMacroIndexByName("Renamed") == 0)
        assert(not pcall(GetMacroInfo, {}))
    "#,
        )
        .unwrap();
}

/// ClassicAPI's `tooltip/Hyperlink.cpp`: `SetHyperlink` reduces a full link to its payload, and
/// a `spell:` or `quest:` link is no "Unknown link type".
#[test]
fn set_hyperlink_takes_the_link_forms_of_later_clients() {
    let script = extended();
    super::tests::load_tooltip_template(&script);
    script
        .run(
            r#"
        UIParent = CreateFrame("Frame", "UIParent")
        local tip = CreateFrame("GameTooltip", "HyperlinkProbeTooltip", UIParent, "TestTooltipTemplate")
        tip:SetOwner(UIParent, "ANCHOR_NONE")
        -- An uncached quest leaves the tooltip empty and raises nothing.
        tip:SetHyperlink("quest:783")
        assert(tip:NumLines() == 0)
        tip:SetHyperlink("|cffffff00|Hquest:783:1|h[A Threat Within]|h|r")
        tip:SetHyperlink("QUEST:0")
        -- A spell id of 0 clears; a link type the client has no data for is still refused.
        tip:SetHyperlink("spell:0")
        assert(tip:NumLines() == 0)
        local ok, err = pcall(tip.SetHyperlink, tip, "|Hachievement:1|h[x]|h")
        assert(not ok and string.find(err, "Unknown link type", 1, true), err)
        local ok2, err2 = pcall(tip.SetHyperlink, tip, "talent:1")
        assert(not ok2 and string.find(err2, "Unknown link type", 1, true), err2)
    "#,
        )
        .unwrap();
}
