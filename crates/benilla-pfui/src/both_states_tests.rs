//! What ClassicAPI registers in both Lua states: the seconds formatter, the temporary CVars, and
//! the layer's glue install.

use benilla_ui::script::{CvarWrite, SeededCvar, UiScript};

fn extended() -> UiScript {
    let script = UiScript::new().unwrap();
    super::install(&script).unwrap();
    script
}

fn seeded(script: &UiScript, name: &str, value: &str) {
    script.seed_cvars([SeededCvar {
        name: name.to_string(),
        value: value.to_string(),
        default: "1".to_string(),
        latched: false,
        check: None,
        reset: None,
        session: false,
    }]);
}

/// The unit strings the formatter reads, as a client's GlobalStrings would hold them.
const UNIT_STRINGS: &str = r#"
  D_SECONDS, D_MINUTES, D_HOURS, D_DAYS = "%d Seconds", "%d Minutes", "%d Hours", "%d Days"
  SECOND_ONELETTER_ABBR, MINUTE_ONELETTER_ABBR = "%ds", "%dm"
  HOUR_ONELETTER_ABBR, DAY_ONELETTER_ABBR = "%dh", "%dd"
  TIME_UNIT_DELIMITER, LESS_THAN_OPERAND, COOLDOWN_DURATION_TEN_SEC = " ", "< %s", "%.1f"
"#;

#[test]
fn clamp_round_and_contains_take_numbers_and_tables_alone() {
    let script = extended();
    script
        .run(
            r#"
      assert(math.clamp(5, 1, 3) == 3 and math.clamp(-5, 1, 3) == 1 and math.clamp(2, 1, 3) == 2)
      assert(math.clamp(2, 3, 1) == 1 and math.clamp(0 / 0, 1, 3) == 1)
      local ok, err = pcall(math.clamp, "2", 1, 3)
      assert(not ok and err == "bad argument #1 to '?' (Usage: local clampedValue = math.clamp(value, minimum, maximum))", err)

      assert(math.round(2.5) == 3 and math.round(-2.5) == -3 and math.round(2.4) == 2)
      assert(math.round(1.25, 1) == 1.3 and math.round(1234, -2) == 1200)
      assert(math.round(1234, "-2.9") == 1200 and math.round(5, -7) == 0)
      assert(1 / math.round(-0.2) == math.huge, "never -0")
      ok, err = pcall(math.round, 1, 1e10)
      assert(not ok and string.find(err, "bad argument #2 to '?' (outside of expected range", 1, true), err)

      local same = setmetatable({}, {__eq = function() return true end})
      assert(table.contains({ a = 7 }, 7) == true and table.contains({ 7 }, "7") == false)
      assert(table.contains({ setmetatable({}, getmetatable(same)) }, same) == true)
      assert(table.contains({}) == false)
      ok, err = pcall(table.contains, nil, 1)
      assert(not ok and string.find(err, "Usage: local containsValue", 1, true), err)
      assert(pcall(table.create, 1) and not pcall(table.create, "x"))
    "#,
        )
        .unwrap();
}

#[test]
fn the_seconds_formatter_writes_units_largest_first() {
    let script = extended();
    script.run(UNIT_STRINGS).unwrap();
    script
        .run(
            r#"
      local f = C_StringUtil.CreateSecondsFormatter()
      assert(f:Format(93) == "1 Minutes 33 Seconds", f:Format(93))
      assert(f:FormatNumber(93) == f:Format(93))
      -- Rounded up once, then at most two units.
      assert(f:Format(3600.2) == "1 Hours 1 Seconds", f:Format(3600.2))
      assert(f:Format(0) == "0 Seconds" and f:FormatZero() == "0 Seconds")
      -- Below the milliseconds threshold (0): the value as COOLDOWN_DURATION_TEN_SEC.
      assert(f:Format(-1) == "-1.0", f:Format(-1))
      local one = Enum.SecondsFormatterAbbreviation.OneLetter
      assert(f:Format(3661, one) == "1h 1m", f:Format(3661, one))
      f:SetDefaultAbbreviation(one)
      assert(f:Format(61) == "1m 1s" and f:GetDefaultAbbreviation() == one)
      f:Reset()
      assert(f:GetDefaultAbbreviation() == 0 and f:GetMaxInterval() == 3 and f:GetDesiredUnitCount() == 2)

      -- The last placed unit rounded up, and a full count promoted to the next unit.
      local r = C_StringUtil.CreateSecondsFormatter()
      r:SetDesiredUnitCount(1)
      r:SetCanRoundUpLastUnit(true)
      assert(r:Format(90) == "2 Minutes", r:Format(90))
      assert(r:Format(3599) == "60 Minutes", r:Format(3599))
      r:SetCanRoundUpIntervals(true)
      assert(r:Format(3599) == "1 Hours", r:Format(3599))

      -- Approximation: below it, LESS_THAN_OPERAND around one unit from Minutes up.
      local a = C_StringUtil.CreateSecondsFormatter()
      a:SetApproximationSeconds(60)
      assert(a:Format(30) == "< 1 Minutes", a:Format(30))
      assert(a:CanApproximate(30) and not a:CanApproximate(0) and not a:CanApproximate(60))

      -- Lowered and stripped.
      local l = C_StringUtil.CreateSecondsFormatter()
      l:SetConvertToLower(true)
      l:SetStripIntervalWhitespace(Enum.SecondsFormatterIntervalWhitespace.StripIgnoreLocale)
      assert(l:Format(60) == "1minutes", l:Format(60))

      -- A curve setting: the value getter reads nil, the curve getter the curve.
      local c = C_CurveUtil.CreateCurve()
      c:AddPoint(0, 1)
      c:AddPoint(1000, 1)
      local k = C_StringUtil.CreateSecondsFormatter()
      k:SetDesiredUnitCountCurve(c)
      assert(k:GetDesiredUnitCount() == nil and k:GetDesiredUnitCountCurve() == c)
      assert(k:EvaluateDesiredUnitCount(5) == 1 and k:Format(93) == "1 Minutes")
      k:SetDesiredUnitCount(2)
      assert(k:GetDesiredUnitCountCurve() == nil and k:Format(93) == "1 Minutes 33 Seconds")
      assert(string.find(tostring(k), "^SecondsFormatter: "))
    "#,
        )
        .unwrap();
}

#[test]
fn the_seconds_formatter_refuses_as_the_dll_reads_its_arguments() {
    let script = extended();
    let error = |code: &str| -> String {
        script
            .eval::<String>(&format!(
                "local f = C_StringUtil.CreateSecondsFormatter()
                 local ok, e = pcall(function() {code} end)
                 assert(not ok)
                 return e"
            ))
            .unwrap()
    };
    assert_eq!(
        error("f:SetMaxInterval(4)"),
        "bad argument #2 to '?' (Usage: self:SetMaxInterval(interval))"
    );
    assert_eq!(
        error("f:SetDesiredUnitCount(300)"),
        "bad argument #2 to '?' (outside of expected range 0 to 255 - Usage: \
         self:SetDesiredUnitCount(count))"
    );
    assert_eq!(
        error("f:Format(1/0)"),
        "bad argument #2 to '?' (must be a finite number - Usage: local formattedSeconds = \
         self:Format(seconds [, abbreviation]))"
    );
    assert_eq!(
        error("f.Format({}, 1)"),
        "bad argument #1 to '?' (Usage: local formattedSeconds = self:Format(seconds [, \
         abbreviation]))"
    );
    assert_eq!(
        error("f:SetMinIntervalCurve(C_CurveUtil.CreateColorCurve())"),
        "bad argument #2 to '?' (Usage: self:SetMinIntervalCurve(curve))"
    );
    assert_eq!(
        error("f:SetConvertToLower()"),
        "bad argument #2 to '?' (Usage: self:SetConvertToLower(convert))"
    );
}

#[test]
fn a_duration_formats_through_any_formatter() {
    let script = extended();
    script.run(UNIT_STRINGS).unwrap();
    script
        .run(
            r#"
      local d = C_DurationUtil.CreateDuration()
      d:SetTimeFromStart(GetTime(), 93)
      local s = C_StringUtil.CreateSecondsFormatter()
      assert(d:FormatTotalDuration(s) == "1 Minutes 33 Seconds", d:FormatTotalDuration(s))
      FIRST_NUMBER_CAP_NO_SPACE = "K"
      local a = C_StringUtil.CreateAbbreviatedNumberFormatter()
      local d2 = C_DurationUtil.CreateDuration()
      d2:SetTimeFromStart(GetTime(), 1500)
      assert(d2:FormatTotalDuration(a) == "1.5K", d2:FormatTotalDuration(a))
    "#,
        )
        .unwrap();
}

#[test]
fn a_temp_cvar_saves_the_value_before_it_until_removed() {
    let mut script = extended();
    seeded(&script, "showToolsUI", "1");
    script.take_cvar_writes();
    script.run("C_CVar.SetTempCVar('showToolsUI', 0)").unwrap();
    assert_eq!(script.cvar("showToolsUI").as_deref(), Some("0"));
    let writes = script.take_cvar_writes();
    assert!(writes.contains(&CvarWrite::Temp {
        name: "showToolsUI".into(),
        temp: "0".into(),
        saved: "1".into(),
    }));
    // A second temp set keeps the first saved value.
    script.run("C_CVar.SetTempCVar('showToolsUI', 2)").unwrap();
    assert!(script.take_cvar_writes().contains(&CvarWrite::Temp {
        name: "showToolsUI".into(),
        temp: "2".into(),
        saved: "1".into(),
    }));
    script.run("C_CVar.RemoveTempCVar('showToolsUI')").unwrap();
    assert_eq!(script.cvar("showToolsUI").as_deref(), Some("1"));
    let writes = script.take_cvar_writes();
    assert!(writes.contains(&CvarWrite::EndTemp {
        name: "showToolsUI".into()
    }));

    // A plain write in between is the player's: remove keeps it.
    script
        .run("C_CVar.SetTempCVar('showToolsUI', 0); SetCVar('showToolsUI', 3); C_CVar.RemoveTempCVar('showToolsUI')")
        .unwrap();
    assert_eq!(script.cvar("showToolsUI").as_deref(), Some("3"));

    // SetCVar's checks and text.
    let e = script
        .eval::<String>("local ok, e = pcall(C_CVar.SetTempCVar, 'noSuchCVar', 1); return e")
        .unwrap();
    assert!(e.contains("Couldn't find CVar named 'noSuchCVar'"), "{e}");
    let e = script
        .eval::<String>("local ok, e = pcall(C_CVar.RemoveTempCVar); return e")
        .unwrap();
    assert!(e.contains("Usage: C_CVar.RemoveTempCVar(\"cvar\")"), "{e}");
}

#[test]
fn the_glue_state_gets_what_classicapi_registers_there() {
    let glue = UiScript::new_glue().unwrap();
    super::install_glue(&glue).unwrap();
    seeded(&glue, "accountName", "Tester");
    glue.run(UNIT_STRINGS).unwrap();
    glue.run(
        r##"
      assert(GetCVar("accountName") == "Tester")
      SetCVar("accountName", "Other")
      assert(GetCVar("accountName") == "Other" and GetCVarDefault("accountName") == "1")
      RegisterCVar("gluePfuiTest", "5")
      assert(GetCVar("gluePfuiTest") == "5")
      -- 5.1's grammar and library.
      local t = { 1, 2, 3 }
      assert(#t == 3 and 7 % 3 == 1 and select("#", 1, 2) == 2)
      assert(string.match("ab12", "%d+") == "12")
      -- The secure calls and hooks.
      local seen
      function GlueHookTarget(x) return x * 2 end
      hooksecurefunc("GlueHookTarget", function(x) seen = x end)
      assert(GlueHookTarget(4) == 8 and seen == 4)
      assert(not pcall(hooksecurefunc, "pairs", function() end))
      assert(securecall(function(a) return a + 1 end, 1) == 2)
      -- Both states' chunks.
      assert(table.count({ a = 1, b = 2 }) == 2)
      assert(C_StringUtil.CreateSecondsFormatter():Format(93) == "1 Minutes 33 Seconds")
      assert(C_StringUtil.CreateAbbreviatedNumberFormatter():FormatNumber(1) == "1")
      assert(type(C_CurveUtil.CreateCurve) == "function")
      assert(type(GetTickTime()) == "number" and select("#", GetCursorDelta()) == 2)
      assert(type(RunScript) == "function" and type(newproxy) == "function")
      assert(type(C_CVar.SetTempCVar) == "function")
      assert(C_Glue.IsOnGlueScreen() == true)
      assert(type(C_Glue.IsFirstLoadThisSession()) == "boolean")
      -- Nothing of the game state's own.
      assert(AbbreviateNumbers == nil and C_DurationUtil == nil and C_Timer == nil)
      -- Coroutines, and a coroutine's own levels in debugstack.
      local co = coroutine.create(function(a) local b = coroutine.yield(a + 1) return b * 2 end)
      local ok, v = coroutine.resume(co, 1)
      assert(ok and v == 2 and coroutine.status(co) == "suspended")
      assert(string.find(debugstack(co), "in function `yield'", 1, true))
      -- The running one's innermost level is `debugstack` itself, and 1 its caller.
      local own, caller
      function Inside() own = debugstack(coroutine.running(), 0, 1, 0); caller = debugstack(coroutine.running(), 1, 1, 0) end
      coroutine.wrap(function() Inside() end)()
      assert(string.find(own, "[C]: in function `debugstack'", 1, true), own)
      assert(string.find(caller, "in function `Inside'", 1, true), caller)
      assert(select(2, coroutine.resume(co, 5)) == 10 and coroutine.status(co) == "dead")
      assert(debugstack(co) == "")
    "##,
    )
    .unwrap();
    // The stock GlueXML loads through the addon scope, which must not take the glue state for a
    // game state with the whole layer.
    assert!(benilla_ui::script::pfui_host::addon_scope(glue.lua(), "GlueXML").is_ok());
}

/// `table.freeze`: every store into a frozen table goes to its `__newindex` or raises, through
/// each way in (a field, a key, a global environment, `rawset`, `table.insert`), and its
/// metatable stays.
#[test]
fn a_frozen_table_refuses_every_store() {
    let script = extended();
    script
        .run(
            r##"
      local t = table.freeze({ a = 1, 2 })
      assert(table.isfrozen(t) and not table.isfrozen({}))
      local function refused(f, what)
        local ok, e = pcall(f)
        assert(not ok and string.find(e, "attempted to " .. what .. " a frozen table", 1, true), e)
      end
      refused(function() t.a = 5 end, "perform indexed assignment on")
      refused(function() t.b = 5 end, "perform indexed assignment on")
      local k = "a"
      refused(function() t[k] = 5 end, "perform indexed assignment on")
      refused(function() t[1] = 5 end, "perform indexed assignment on")
      refused(function() rawset(t, "a", 5) end, "perform indexed assignment on")
      refused(function() table.insert(t, 5) end, "perform indexed assignment on")
      refused(function() setmetatable(t, {}) end, "replace metatable of")
      local env = table.freeze({})
      local setGlobal = function() Global = 1 end
      setfenv(setGlobal, env)
      refused(setGlobal, "perform indexed assignment on")
      assert(t.a == 1 and t[1] == 2 and t.b == nil and Global == nil)
      -- A metatable's `__newindex` takes every store, a key the table holds too.
      local seen = {}
      local m = table.freeze(setmetatable({ x = 1 }, { __newindex = function(_, k, v) seen[k] = v end }))
      m.x, m.y = 2, 3
      assert(m.x == 1 and rawget(m, "y") == nil and seen.x == 2 and seen.y == 3)
      -- A table's `__newindex` table takes it; frozen too, the chain goes on to the error.
      local sink = {}
      local chained = table.freeze(setmetatable({}, { __newindex = sink }))
      chained.z = 4
      assert(sink.z == 4)
      table.freeze(sink)
      refused(function() chained.w = 1 end, "perform indexed assignment on")
    "##,
        )
        .unwrap();
}

/// `script/Import.cpp`: what an addon's file returns is a module under its path, in any case; a
/// name that starts with a dot is one from the folder of the file that calls. A nil, and a file
/// that is no addon's, leave none.
#[test]
fn import_answers_what_an_addons_file_returned() {
    let script = extended();
    let file = |path: &str, text: &str| {
        script
            .run_chunk_named(text.as_bytes(), &format!("@Interface\\{path}"))
            .unwrap_or_else(|e| panic!("{path}: {e}"));
    };
    file("AddOns\\Mod\\Lib\\Shared.lua", "return { word = 'shared' }");
    file("AddOns\\Mod\\Flag.lua", "return false, 'and no more'");
    file("AddOns\\Mod\\Silent.lua", "Loaded = true");
    file("FrameXML\\Stock.lua", "return { word = 'stock' }");
    file(
        "AddOns\\Mod\\Lib\\User.lua",
        r#"
        assert(import("Mod.Lib.Shared").word == "shared")
        assert(import("mod.LIB.shared") == import(".Shared"), "one module, by either name")
        assert(import("Mod.Flag") == false, "any value but nil")
        function Later() return import(".Shared") end
        function fails(name)
            local ok, message = pcall(function() return import(name) end)
            assert(not ok, tostring(name) .. " is no module")
            return message
        end
        local function says(message, want)
            assert(string.find(message, want, 1, true), message)
        end
        says(fails("Mod.Silent"), "import: no module 'Mod.Silent'")
        says(fails("FrameXML.Stock"), "import: no module 'FrameXML.Stock'")
        says(fails(".Flag"), "import: no module '.Flag'")
        says(fails({}), "bad argument #1 to `import' (string expected, got table)")
    "#,
    );
    script
        .run(
            r#"
        assert(Later().word == "shared", "the folder is the function's own file's")
        local ok, message = pcall(function() return import(".Shared") end)
        assert(not ok and string.find(message,
            "import: '.Shared' is relative, but the caller is not an addon file", 1, true), message)
    "#,
        )
        .unwrap();
}
