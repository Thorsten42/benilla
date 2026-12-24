//! ClassicAPI 1.20's duration objects, text bindings, numeric formatter and timer bars, against
//! the examples of its API reference.

use benilla_ui::script::{QuadContent, UiScript};

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script
}

/// The fill's right edge (`u1`) of the one textured quad: the bar's shown fraction.
fn fill(script: &UiScript) -> f32 {
    script
        .extract()
        .iter()
        .find_map(|q| match &q.content {
            QuadContent::Texture {
                path: Some(_),
                tex_coords,
                ..
            } => tex_coords.map(|tc| tc.edges()[1]),
            _ => None,
        })
        .expect("the bar quad")
}

#[test]
fn numeric_formatter_follows_the_reference_examples() {
    let script = extended();
    script
        .run(
            r#"
      local Up, Down = Enum.NumericRuleFormatRounding.Up, Enum.NumericRuleFormatRounding.Down
      local f = C_StringUtil.CreateNumericRuleFormatter()
      f:SetBreakpoints({
        { threshold = 0, step = 0.1, rounding = Up, format = "%.1f" },
        { threshold = 5, step = 1, rounding = Up, format = "%d" },
        { threshold = 60, format = "%dm", components = { { div = 60, step = 1, rounding = Up } } },
      })
      assert(f:FormatNumber(3.24) == "3.3", f:FormatNumber(3.24))
      assert(f:FormatNumber(42.5) == "43")
      assert(f:FormatNumber(125) == "3m")
      assert(f:FormatNumber(-1) == "-1")
      -- Nearest rounds halfway up; the breakpoint is chosen before the rounding.
      local n = C_StringUtil.CreateNumericRuleFormatter()
      n:AddBreakpoint({ threshold = -100, step = 1, format = "%d" })
      assert(n:FormatNumber(2.5) == "3" and n:FormatNumber(-2.5) == "-2")
      local c = C_StringUtil.CreateNumericRuleFormatter()
      c:AddBreakpoint({ threshold = 0, format = "%d:%02d",
        components = { { div = 60, step = 1, rounding = Down }, { mod = 60, step = 1, rounding = Up } } })
      assert(c:FormatNumber(116) == "1:56" and c:FormatNumber(119.5) == "1:60")
      local m = C_StringUtil.CreateNumericRuleFormatter()
      m:AddBreakpoint({ threshold = 0, format = "%d", components = { { mod = 60 } } })
      assert(m:FormatNumber(65) == "5")
      -- Equal thresholds: the first added applies; the list reads largest first.
      local t = C_StringUtil.CreateNumericRuleFormatter()
      t:AddBreakpoint({ threshold = 0, format = "a" })
      t:AddBreakpoint({ threshold = 0, format = "b" })
      t:AddBreakpoint({ threshold = 10, format = "c", min = 1 })
      assert(t:FormatNumber(1) == "a")
      local list = t:GetBreakpoints()
      assert(list[1].threshold == 10 and list[1].min == 1 and list[1].step == 0 and list[1].rounding == 0)
      assert(list[2].format == "a" and list[2].min == nil and type(list[2].components) == "table")
      -- A wrong table leaves the breakpoints as they were; a copy is independent.
      assert(not pcall(t.SetBreakpoints, t, { { threshold = 0 } }))
      assert(t:FormatNumber(1) == "a")
      local copy = t:Copy(); copy:ClearBreakpoints()
      assert(copy:FormatNumber(9.99) == "9.99" and t:FormatNumber(1) == "a")
      local ok, err = pcall(function() local x = C_StringUtil.CreateNumericRuleFormatter()
        x:AddBreakpoint({ threshold = 0, format = "%d %d" }); return x:FormatNumber(1) end)
      assert(not ok and string.find(err, "NumericFormatter:FormatNumber():", 1, true), tostring(err))
      -- The formatter's own reader of a format (`rule_format.rs`), not `string.format`.
      local function one(format, n)
        local x = C_StringUtil.CreateNumericRuleFormatter()
        x:AddBreakpoint({ threshold = 0, format = format }); return x:FormatNumber(n)
      end
      assert(one("%.1t", 1.25) == "1.2" and one("%F", 1.5) == "1.500000" and one("%s", 1e15) == "1e+15")
      ok, err = pcall(one, "%q", 1)
      assert(not ok and err == "NumericFormatter:FormatNumber(): invalid option in `format'", tostring(err))
      -- Fields are writable, methods are not.
      f.extra = 1
      assert(not pcall(function() f.FormatNumber = 1 end) and string.find(tostring(f), "^NumericRuleFormatter: "))
      -- pfUI's abbreviation formatter (api.lua).
      local a = C_StringUtil.CreateNumericRuleFormatter()
      a:SetBreakpoints({
        { threshold = 0, format = "%d", components = { { step = 1, rounding = Down } } },
        { threshold = 1000, format = "%gk", components = { { div = 1000, step = 0.1, rounding = Down } } },
      })
      assert(a:FormatNumber(999.9) == "999" and a:FormatNumber(1270) == "1.2k" and a:FormatNumber(1700) == "1.7k")
      -- Every whole tenth stays itself, and what lies under one goes down.
      for tenths = 10, 9999 do
        local want = string.format("%gk", tenths / 10)
        assert(a:FormatNumber(tenths * 100) == want, a:FormatNumber(tenths * 100) .. ", not " .. want)
        assert(a:FormatNumber(tenths * 100 + 99) == want, a:FormatNumber(tenths * 100 + 99) .. ", not " .. want)
      end
    "#,
        )
        .unwrap();
}

#[test]
fn duration_objects_read_their_span_with_both_modifiers() {
    let mut script = extended();
    script.tick(10.0);
    script
        .run(
            r#"
      local d = C_DurationUtil.CreateDuration()
      assert(d:IsZero() and d:HasStarted() and d:HasExpired() and not d:IsActive())
      assert(d:GetElapsedPercent() == 1 and d:GetRemainingPercent() == 0 and d:GetModRate() == 1)
      local now = GetTime()
      d:SetTimeFromStart(now - 1, 4, 2)
      assert(math.abs(d:GetRemainingDuration() - 3) < 1e-6 and d:IsActive())
      local Base = Enum.DurationTimeModifier.BaseTime
      assert(math.abs(d:GetTotalDuration(Base) - 2) < 1e-6 and math.abs(d:GetRemainingDuration(Base) - 1) < 1e-6)
      d:SetTimeSpan(now + 5, now + 2)
      assert(d:IsZero() and d:GetStartTime() == now + 5 and not d:HasStarted())
      d:SetTimeFromEnd(now + 2, 4)
      assert(d:GetStartTime() == now - 2 and d:GetEndTime() == now + 2)
      local copy = d:Copy(); copy:Reset()
      assert(not d:IsZero() and copy:IsZero())
      copy:Assign(d)
      assert(copy:GetEndTime() == d:GetEndTime() and d:GetClock() == nil and not d:HasSecretValues())
      local ok, err = pcall(d.SetTimeFromStart, d, "x", 1)
      assert(not ok and err == "bad argument #2 to '?' (Usage: self:SetTimeFromStart(startTime, duration [, modRate]))", err)
      ok, err = pcall(d.SetTimeFromStart, d, 1, 1, 1/0)
      assert(not ok and string.find(err, "(must be a finite number - Usage:", 1, true), err)
      assert(not pcall(d.GetTotalDuration, d, 7))
      local f = C_StringUtil.CreateNumericRuleFormatter()
      f:AddBreakpoint({ threshold = 0, format = "%.1f" })
      assert(d:FormatRemainingDuration(f) == "2.0" and d:FormatTotalDuration(f) == "4.0")
      assert(d:FormatElapsedDuration(f, Base) == "2.0" and not pcall(d.FormatElapsedDuration, d, {}))
      -- The rate is stored as given; base time keeps the end of a span from an end, and a rate of
      -- 0 reads as 1. A span by start and end has no rate.
      d:SetTimeFromEnd(now + 2, 4, 0)
      assert(d:GetModRate() == 0 and d:GetTotalDuration(Base) == 4, "rate 0")
      d:SetTimeFromEnd(now + 2, 4, 2)
      assert(d:GetEndTime(Base) == now + 2 and d:GetStartTime(Base) == now,
        string.format("%.17g %.17g %.17g", now, d:GetEndTime(Base), d:GetStartTime(Base)))
      d:SetTimeSpan(now, now + 1)
      assert(d:GetModRate() == 1, "span rate")
      -- Times are whole milliseconds; a negative duration wraps past 2^32.
      d:SetTimeFromStart(5.0019, 1)
      assert(math.abs(d:GetStartTime() - 5.001) < 1e-9, "ms")
      d:SetTimeFromStart(now, -1)
      assert(not d:IsZero() and math.abs(d:GetTotalDuration() - 4294966.296) < 1e-6, "wrap")
      -- Two values on one span compare equal; a copy does not.
      assert(d ~= d:Copy() and string.find(tostring(d), "^LuaDurationObject: "))
    "#,
        )
        .unwrap();
}

/// A timer bar fills by itself, reads 0 and 0, 0, keeps its duration object, fires no
/// OnValueChanged, and stays full after its end; SetMinMaxValues removes the timer.
#[test]
fn timer_bars_fill_from_their_duration_and_report_no_value() {
    let mut script = extended();
    script.set_screen_size(1024.0, 768.0);
    script.tick(10.0);
    script
        .run(
            r#"
      changed = 0
      bar = CreateFrame("StatusBar")
      bar:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 0, 0)
      bar:SetWidth(200); bar:SetHeight(20)
      bar:SetStatusBarTexture("Interface\\TargetingFrame\\UI-StatusBar")
      bar:SetMinMaxValues(0, 100); bar:SetValue(10)
      bar:SetScript("OnValueChanged", function() changed = changed + 1 end)
      span = C_DurationUtil.CreateDuration()
      span:SetTimeFromStart(GetTime(), 4)
      bar:SetTimerDuration(span, Enum.StatusBarInterpolation.Immediate, Enum.StatusBarTimerDirection.ElapsedTime)
      local a, b = bar:GetMinMaxValues()
      assert(bar:GetValue() == 0 and a == 0 and b == 0)
      local d = bar:GetTimerDuration()
      assert(d == span and not rawequal(d, span) and d:GetEndTime() == span:GetEndTime())
      assert(not pcall(bar.SetTimerDuration, bar, {}) and not pcall(bar.SetTimerDuration, bar, span, 5))
    "#,
        )
        .unwrap();
    script.tick(1.0);
    assert!((fill(&script) - 0.25).abs() < 1e-3, "{}", fill(&script));
    script.tick(1.0);
    assert!((fill(&script) - 0.5).abs() < 1e-3);
    // The bar keeps the object, not a copy: a span changed later shows on the next frame.
    script
        .run("span:SetTimeFromStart(GetTime(), 8, 1)")
        .unwrap();
    script.tick(2.0);
    assert!((fill(&script) - 0.25).abs() < 1e-3);
    script.tick(20.0);
    assert!((fill(&script) - 1.0).abs() < 1e-6, "full after its end");
    script
        .run(
            r#"
      assert(changed == 0, "the timer runs no OnValueChanged")
      assert(bar:GetTimerDuration())
      bar:SetValue(50)
      assert(bar:GetTimerDuration() and bar:GetValue() == 0, "SetValue changes nothing on a timer bar")
      -- Bad arguments leave the timer; a good range ends it before its script, which runs for
      -- the range the bar had too.
      assert(not pcall(bar.SetMinMaxValues, bar, 5) and bar:GetTimerDuration())
      ranges = 0
      bar:SetScript("OnMinMaxChanged", function(self, min, max)
        assert(min == 0 and max == 100 and self:GetTimerDuration() == nil)
        ranges = ranges + 1
      end)
      bar:SetMinMaxValues(0, 100)
      assert(ranges == 1 and changed == 0)
      bar:SetScript("OnMinMaxChanged", nil)
      bar:SetTimerDuration(span)
      bar:SetMinMaxValues(5, 100)
      assert(bar:GetTimerDuration() == nil and bar:GetValue() == 5, "the timer ends at the new minimum")
      assert(changed == 0, "the end writes the value raw, with no OnValueChanged")
      -- A value the script sets is the bar's, its own OnValueChanged the only one.
      bar:SetTimerDuration(span)
      bar:SetScript("OnMinMaxChanged", function(self) self:SetValue(40) end)
      bar:SetMinMaxValues(0, 100)
      assert(bar:GetValue() == 40 and changed == 1, changed)
      bar:SetScript("OnMinMaxChanged", nil)
      bar:SetMinMaxValues(0, 100)
      bar:SetValue(50)
    "#,
        )
        .unwrap();
    script.tick(0.0);
    assert!((fill(&script) - 0.5).abs() < 1e-6, "the value's fill again");
    // RemainingTime empties.
    script
        .run(
            r#"
      local d = C_DurationUtil.CreateDuration(); d:SetTimeFromStart(GetTime(), 2)
      bar:SetTimerDuration(d, nil, Enum.StatusBarTimerDirection.RemainingTime)
    "#,
        )
        .unwrap();
    script.tick(0.5);
    assert!((fill(&script) - 0.75).abs() < 1e-3);
}

/// A timer of zero length draws an empty bar, and with the StandardNoRangeFill style a full one at
/// once, whatever the bar eased from; its values still read as a timer bar's.
#[test]
fn a_zero_timer_fills_a_bar_of_the_no_range_style() {
    let mut script = extended();
    script.set_screen_size(1024.0, 768.0);
    script.tick(10.0);
    script
        .run(
            r#"
      bar = CreateFrame("StatusBar")
      bar:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 0)
      bar:SetWidth(200); bar:SetHeight(20)
      bar:SetStatusBarTexture("Interface\\TargetingFrame\\UI-StatusBar")
      bar:SetMinMaxValues(0, 100); bar:SetValue(50)
      span = C_DurationUtil.CreateDuration()
      span:SetTimeFromStart(GetTime(), 0)
      assert(span:IsZero())
      bar:SetTimerDuration(span)
      function Width()
        return bar:GetStatusBarTexture():GetRight() - bar:GetStatusBarTexture():GetLeft()
      end
    "#,
        )
        .unwrap();
    let width = |script: &mut UiScript| {
        script.tick(0.1);
        script.eval::<f64>("return Width()").unwrap().round()
    };
    assert_eq!(width(&mut script), 0.0);
    script
        .run("bar:SetFillStyle(Enum.StatusBarFillStyle.StandardNoRangeFill)")
        .unwrap();
    assert_eq!(width(&mut script), 200.0);
    script
        .run("local a, b = bar:GetMinMaxValues() assert(bar:GetValue() == 0 and a == 0 and b == 0)")
        .unwrap();
    // The span gets a length: the bar fills as any timer's.
    script.run("span:SetTimeFromStart(GetTime(), 4)").unwrap();
    script.tick(0.9);
    assert_eq!(width(&mut script), 50.0);
    // Eased onto a zero timer it is full at once.
    script
        .run(
            r#"
      span:SetTimeFromStart(GetTime(), 0)
      bar:SetTimerDuration(span, Enum.StatusBarInterpolation.ExponentialEaseOut)
    "#,
        )
        .unwrap();
    assert_eq!(width(&mut script), 200.0);
    // Its timer gone, the bar draws its value again.
    script
        .run("bar:SetMinMaxValues(0, 100) bar:SetValue(25)")
        .unwrap();
    assert_eq!(width(&mut script), 50.0);
}

#[test]
fn eased_values_report_the_target_and_land_on_it() {
    let mut script = extended();
    script.set_screen_size(1024.0, 768.0);
    script
        .run(
            r#"
      changed = {}
      bar = CreateFrame("StatusBar")
      bar:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 0, 0)
      bar:SetWidth(200); bar:SetHeight(20)
      bar:SetStatusBarTexture("Interface\\TargetingFrame\\UI-StatusBar")
      bar:SetMinMaxValues(0, 100); bar:SetValue(0)
      bar:SetScript("OnValueChanged", function() table.insert(changed, arg1) end)
      bar:SetValue(100, Enum.StatusBarInterpolation.ExponentialEaseOut)
      assert(bar:GetValue() == 100 and bar:IsInterpolating() and table.getn(changed) == 1)
    "#,
        )
        .unwrap();
    script.tick(0.0);
    script.tick(0.05);
    let mid = fill(&script);
    assert!(mid > 0.5 && mid < 0.7, "1 - exp(-0.9): {mid}");
    script
        .run("local v = bar:GetInterpolatedValue(); assert(v > 50 and v < 70, v)")
        .unwrap();
    for _ in 0..30 {
        script.tick(0.05);
    }
    assert!((fill(&script) - 1.0).abs() < 1e-6);
    script
        .run("assert(not bar:IsInterpolating() and bar:GetInterpolatedValue() == 100)")
        .unwrap();
    // An Immediate value stops the ease.
    script
        .run(
            r#"
      bar:SetValue(0, Enum.StatusBarInterpolation.ExponentialEaseOut)
      bar:SetValue(30)
      assert(not bar:IsInterpolating())
    "#,
        )
        .unwrap();
    script.tick(0.0);
    assert!((fill(&script) - 0.3).abs() < 1e-6);
}

/// The castbar's binding (pfUI `castbar.lua`): "{} / {}" of the elapsed and total seconds,
/// written on enable and at the head of each frame while the text changes, so the frame's
/// OnUpdate reads this frame's text; zero and expired texts.
#[test]
fn text_bindings_write_their_duration_text_each_frame() {
    let mut script = extended();
    script.tick(10.0);
    script
        .run(
            r#"
      local holder = CreateFrame("Frame")
      holder:SetScript("OnUpdate", function() seen = text:GetText() end)
      text = holder:CreateFontString(nil, "OVERLAY")
      text:SetFont("Fonts\\FRIZQT__.TTF", 12)
      local f = C_StringUtil.CreateNumericRuleFormatter()
      f:AddBreakpoint({ threshold = 0, step = .1, format = "%.1f" })
      span = C_DurationUtil.CreateDuration()
      span:SetTimeFromStart(GetTime(), 2.5)
      binding = C_DurationUtil.CreateDurationTextBinding()
      binding:SetFontString(text)
      binding:SetDuration(span)
      binding:SetTextFormat("{} / {}", {
        { property = Enum.DurationTextBindingProperty.ElapsedDuration, formatter = f },
        { property = Enum.DurationTextBindingProperty.TotalDuration, formatter = f },
      })
      assert(not binding:IsEnabled() and binding:CanUpdateFontString())
      binding:Enable()
      assert(text:GetText() == "0.0 / 2.5", text:GetText())
      binding = nil
    "#,
        )
        .unwrap();
    script.tick(1.0);
    script
        .run(
            r#"
      assert(text:GetText() == "1.0 / 2.5", text:GetText())
      assert(seen == "1.0 / 2.5", "written before the OnUpdate walk: " .. tostring(seen))
      local b = C_DurationUtil.CreateDurationTextBinding()
      local f = C_StringUtil.CreateNumericRuleFormatter()
      f:AddBreakpoint({ threshold = 0, format = "%d" })
      b:SetFormatter(f)
      assert(b:GetFormattedText() == "" and not b:CanFormatText(), "no duration: the zero text or nothing")
      b:SetZeroDurationText("none"); b:SetExpiredText("done")
      assert(b:GetFormattedText() == "none")
      local ok, err = pcall(b.SetTextFormat, b, "{} {}", { { property = 0, formatter = f } })
      assert(not ok and err == "DurationTextBinding:SetTextFormat(): expected 2 format components for 1 placeholders", err)
      local d = C_DurationUtil.CreateDuration(); d:SetTimeFromStart(GetTime() - 5, 1)
      b:SetDuration(d)
      assert(b:GetFormattedText() == "done")
      local copy = b:Copy()
      assert(not copy:IsEnabled() and copy:GetExpiredText() == "done")
      b:SetToDefaults()
      assert(b:GetFormattedText() == "" and not b:CanFormatText())
      -- A new modifier writes at once; between two updates a write by hand takes the change.
      local line = CreateFrame("Frame"):CreateFontString(nil, "OVERLAY")
      line:SetFont("Fonts\\FRIZQT__.TTF", 12)
      local slow, run = C_DurationUtil.CreateDurationTextBinding(), C_DurationUtil.CreateDuration()
      run:SetTimeFromStart(GetTime(), 8, 2)
      slow:SetFontString(line) slow:SetDuration(run) slow:SetUpdateInterval(60)
      slow:SetTextFormat("{}",
        { { property = Enum.DurationTextBindingProperty.TotalDuration, formatter = f } })
      slow:Enable()
      assert(line:GetText() == "8", line:GetText())
      slow:SetTimeModifier(Enum.DurationTimeModifier.BaseTime)
      assert(line:GetText() == "4", line:GetText())
      assert(slow:GetTimeModifier() == Enum.DurationTimeModifier.BaseTime)
      run:SetTimeFromStart(GetTime(), 20, 2)
      assert(line:GetText() == "4")
      slow:UpdateFontString()
      assert(line:GetText() == "10", line:GetText())
      assert(not pcall(slow.SetTimeModifier, slow) and not pcall(slow.SetTimeModifier, slow, 9))
    "#,
        )
        .unwrap();
}

#[test]
fn unit_cast_durations_carry_the_cast_times_in_seconds() {
    let script = extended();
    script
        .run(
            r#"
      C_Spell = C_Spell or {}
      C_Spell.UnitCastingInfo = function(unit) if unit == "player" then return "Cast", nil, nil, 1000, 3500 end end
      C_Spell.UnitChannelInfo = function() end
      local d = UnitCastingDuration("player")
      assert(d:GetStartTime() == 1 and d:GetEndTime() == 3.5)
      assert(UnitCastingDuration("target") == nil and UnitChannelDuration("player") == nil)
      assert(UnitCastingDuration("player") ~= d)
    "#,
        )
        .unwrap();
}
