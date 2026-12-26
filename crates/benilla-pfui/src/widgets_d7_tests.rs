//! FINAL.md D7's widget surface, each family as ClassicAPI's file answers it: font string metrics
//! and fonts, templates, cooldown edges, frame and region flags, script arguments, edit boxes,
//! message frames, sliders, tooltips, and the XML attributes that set them.

use benilla_ui::script::{EditAction, EditUnit, MeasureRequest, TextMeasure, UiScript};

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    crate::tests::load_tooltip_template(&script);
    script
}

fn load(script: &UiScript, xml: &str) {
    let doc = benilla_ui::framexml::parse(xml).expect("parses");
    let report = benilla_ui::loader::load(script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "load: {:?}", report.errors);
}

/// Ten units a byte; a row breaks at a space once it would pass the wrap width.
struct Mono;

fn rows(text: &str, wrap: Option<f32>) -> Vec<String> {
    let Some(wrap) = wrap else {
        return text.split('\n').map(str::to_string).collect();
    };
    let mut out: Vec<String> = Vec::new();
    for word in text.split(' ') {
        match out.last_mut() {
            Some(row) if (row.len() + 1 + word.len()) as f32 * 10.0 <= wrap => {
                row.push(' ');
                row.push_str(word);
            }
            _ => out.push(word.to_string()),
        }
    }
    out
}

impl TextMeasure for Mono {
    fn measure(&mut self, req: &MeasureRequest) -> (f32, f32, f32) {
        let row = req.text_height.or(req.height).unwrap_or(12.0);
        let natural = req.text.len() as f32 * 10.0;
        let rows = rows(&req.text, req.wrap_width);
        let widest = rows
            .iter()
            .map(|r| r.len() as f32 * 10.0)
            .fold(0.0, f32::max);
        (widest, row * rows.len() as f32, natural)
    }

    fn wrapped_rows(&mut self, req: &MeasureRequest) -> Option<(usize, f32)> {
        let mut rows = rows(&req.text, req.wrap_width);
        if req.max_lines > 0 {
            rows.truncate(req.max_lines as usize);
        }
        let widest = rows
            .iter()
            .map(|r| r.trim_end().len() as f32 * 10.0)
            .fold(0.0, f32::max);
        Some((rows.len(), widest))
    }
}

#[test]
fn a_font_strings_lines_line_height_field_size_and_gradient_answer_as_the_dll() {
    let mut script = extended();
    script.set_text_measurer(Box::new(Mono));
    load(
        &script,
        r#"<Ui>
          <Frame name="MetricsFrame">
            <Size x="200" y="100"/>
            <Layers><Layer level="ARTWORK">
              <FontString name="MetricsSized" bytes="64">
                <Size x="100" y="0"/>
              </FontString>
            </Layer></Layers>
          </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        local fs = MetricsSized
        fs:SetFont("Fonts\\FRIZQT__.TTF", 12)
        assert(fs:GetNumLines() == 0)
        assert(fs:GetFieldSize() == 63)
        fs:SetText("aaaa bbbb cccc")
        -- "aaaa bbbb" fits 100, "cccc" wraps.
        assert(fs:GetNumLines() == 2, fs:GetNumLines())
        assert(math.abs(fs:GetWrappedWidth() - 90) < 0.01, fs:GetWrappedWidth())
        fs:SetMaxLines(1)
        assert(fs:GetNumLines() == 1)
        assert(math.abs(fs:GetLineHeight() - 12) < 0.01, fs:GetLineHeight())

        local free = MetricsFrame:CreateFontString()
        assert(free:GetFieldSize() == math.huge)

        assert(select('#', fs:GetAlphaGradient()) == 2)
        local start, length = fs:GetAlphaGradient()
        assert(start == -1 and length == 0)
        fs:SetAlphaGradient(3, 70000)
        start, length = fs:GetAlphaGradient()
        assert(start == 3 and length == 70000 - 65536, length)
        fs:ClearAlphaGradient()
        start, length = fs:GetAlphaGradient()
        assert(start == -1 and length == 0)
    "#,
        )
        .unwrap();
}

#[test]
fn fonts_list_by_name_and_describe_themselves() {
    let script = extended();
    script
        .run(
            r#"
        local f = CreateFont("D7TestFont")
        f:SetFont("Fonts\\ARIALN.TTF", 13.7, "OUTLINE")
        f:SetTextColor(1, 0.5, 0)
        local names = GetFonts()
        local found = false
        for _, name in ipairs(names) do found = found or name == "D7TestFont" end
        assert(found)

        local info = GetFontInfo("D7TestFont")
        assert(info.height == 13, info.height)
        assert(info.outline == "OUTLINE")
        assert(info.color.r == 1 and info.color.b == 0 and info.color.a == 1)
        assert(math.abs(info.color.g - 128 / 255) < 1e-6 or math.abs(info.color.g - 127 / 255) < 1e-6)
        assert(info.shadow == nil)
        f:SetShadowOffset(1, -1)
        info = GetFontInfo(f)
        assert(info.shadow.x == 1 and info.shadow.y == -1 and info.shadow.color.a == 0)

        assert(GetFontInfo("NoSuchFontAnywhere") == nil)
        assert(not pcall(GetFontInfo, 12))
        assert(not pcall(GetFontInfo, CreateFrame("Frame")))
    "#,
        )
        .unwrap();
}

#[test]
fn templates_are_listed_and_found_without_case() {
    let script = extended();
    load(
        &script,
        r#"<Ui><Button name="D7ButtonTemplate" virtual="true"/></Ui>"#,
    );
    script
        .run(
            r#"
        local found
        for _, t in ipairs(C_XMLUtil.GetTemplates()) do
          if t.name == "D7ButtonTemplate" then found = t.type end
        end
        assert(found == "Button", found)
        assert(C_XMLUtil.DoesTemplateExist("d7buttontemplate") == true)
        assert(C_XMLUtil.DoesTemplateExist("NoSuchTemplate") == false)
        assert(not pcall(C_XMLUtil.DoesTemplateExist))
    "#,
        )
        .unwrap();
}

#[test]
fn a_frame_using_its_parents_level_stays_on_it() {
    let script = extended();
    load(
        &script,
        r#"<Ui>
          <Frame name="LevelParent">
            <Frames><Frame name="LevelChild" useParentLevel="true"/></Frames>
          </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        assert(LevelChild:IsUsingParentLevel() == true)
        assert(LevelChild:GetFrameLevel() == LevelParent:GetFrameLevel())
        -- A script level change moves no children; the child's own lands on its parent's.
        LevelParent:SetFrameLevel(5)
        LevelChild:SetFrameLevel(9)
        assert(LevelChild:GetFrameLevel() == 5, LevelChild:GetFrameLevel())
        LevelChild:SetUsingParentLevel(false)
        LevelChild:SetFrameLevel(9)
        assert(LevelChild:GetFrameLevel() == 9)
        assert(LevelChild:IsUsingParentLevel() == false)
    "#,
        )
        .unwrap();
}

#[test]
fn frame_flags_protection_dragging_and_links_answer() {
    let script = extended();
    script
        .run(
            r#"
        local f = CreateFrame("Frame")
        local t = f:CreateTexture()
        assert(f:IsDragging() == false and t:IsDragging() == false)
        assert(select('#', t:IsProtected()) == 2 and t:IsProtected() == nil)
        assert(t:CanChangeProtectedState() == 1 and f:CanChangeAttribute() == 1)
        f:AllowAttributeChanges()

        local smf = CreateFrame("ScrollingMessageFrame")
        assert(smf:GetHyperlinksEnabled() == true)
        smf:SetHyperlinksEnabled(false)
        assert(smf:GetHyperlinksEnabled() == false)
        smf:SetHyperlinksEnabled()
        assert(smf:GetHyperlinksEnabled() == true)

        assert(LE_SCRIPT_BINDING_TYPE_INTRINSIC_PRECALL == 0)
        assert(LE_SCRIPT_BINDING_TYPE_EXTRINSIC == 1)
        assert(LE_SCRIPT_BINDING_TYPE_INTRINSIC_POSTCALL == 2)
    "#,
        )
        .unwrap();
}

#[test]
fn modern_script_args_switch_the_handlers_arguments() {
    let script = extended();
    script
        .run(
            r#"
        assert(GetModernScriptArgs() == true)
        local f = CreateFrame("Frame")
        local got
        f:SetScript("OnShow", function(self) got = self end)
        f:Hide(); f:Show()
        assert(got == f)
        assert(SetModernScriptArgs(false) == false)
        assert(GetModernScriptArgs() == false)
        got = 1
        f:Hide(); f:Show()
        assert(got == nil)
        SetModernScriptArgs(true)
    "#,
        )
        .unwrap();
}

#[test]
fn an_edit_box_keeps_its_highlight_history_and_letter_count() {
    let script = extended();
    load(
        &script,
        r#"<Ui><EditBox name="D7Edit" countInvisibleLetters="true" autoFocus="false"/></Ui>"#,
    );
    script
        .run(
            r#"
        local e = D7Edit
        assert(e:IsCountInvisibleLetters() == true)
        e:SetCountInvisibleLetters(false)
        assert(e:IsCountInvisibleLetters() == false)
        local r, g, b = e:GetHighlightColor()
        e:SetHighlightColor(1, 0, 0.5)
        r, g, b = e:GetHighlightColor()
        assert(r == 1, r) assert(g == 0, g)
        assert(r == 1 and g == 0 and math.abs(b - 127 / 255) < 1e-6, b)
        assert(not pcall(e.SetHighlightColor, e, 1))
        e:AddHistoryLine("one")
        e:ClearHistory()
        assert(e:IsInIMECompositionMode() == nil)

        e:SetCountInvisibleLetters(true)
        e:SetMaxLetters(8)
        e:SetText("|cffff0000ab|r")
        -- "|cffff0000" alone is ten letters counted; the text is cut to the cap.
        assert(string.len(e:GetText()) <= 8, e:GetText())
    "#,
        )
        .unwrap();
}

/// A read-only edit box (`editbox/ReadOnly.cpp`): the keyboard edits nothing, a cut copies and
/// leaves the text, and moving, selecting, copying, scripts and `SetText` work.
#[test]
fn a_read_only_edit_box_takes_no_edit_from_the_keyboard() {
    let mut script = extended();
    load(
        &script,
        r#"<Ui>
          <EditBox name="Fixed" readOnly="true" autoFocus="false" historyLines="4"/>
          <EditBox name="Lines" multiLine="true" autoFocus="false"/>
        </Ui>"#,
    );
    script
        .run(
            r#"
        assert(Fixed:IsReadOnly() == true and Lines:IsReadOnly() == false)
        Lines:SetReadOnly(0)
        assert(Lines:IsReadOnly() == true, "0 counts as true")
        Lines:SetReadOnly()
        assert(Lines:IsReadOnly() == false)
        Lines:SetReadOnly(true)
        Fixed:AddHistoryLine("sent")
        Fixed:SetText("words here")
        Lines:SetText("one")
        Entered = 0
        Fixed:SetScript("OnEnterPressed", function() Entered = Entered + 1 end)
        Fixed:SetFocus()
    "#,
        )
        .unwrap();
    script.char_input("x");
    script.paste("pasted");
    let delete = |unit, back| EditAction::Delete { unit, back };
    for action in [
        delete(EditUnit::Char, true),
        delete(EditUnit::Word, true),
        delete(EditUnit::Edge, true),
        EditAction::DeleteToEdge { back: true },
        EditAction::History { older: true },
        EditAction::Move {
            unit: EditUnit::Row,
            back: true,
            extend: false,
        },
        EditAction::SelectAll,
    ] {
        script.editbox_action(action);
    }
    assert_eq!(script.editbox_cut().as_deref(), Some("words here"));
    assert_eq!(script.editbox_copy().as_deref(), Some("words here"));
    script.key_input("ENTER");
    script
        .run(
            r#"
        assert(Fixed:GetText() == "words here", Fixed:GetText())
        assert(Entered == 1)
        Fixed:Insert("new")
        assert(Fixed:GetText() == "new", "a script edits it: " .. Fixed:GetText())
        Lines:SetFocus()
    "#,
        )
        .unwrap();
    script.key_input("ENTER");
    script
        .run(
            r#"
        assert(Lines:GetText() == "one", Lines:GetText())
        Lines:SetReadOnly(false)
    "#,
        )
        .unwrap();
    script.key_input("ENTER");
    script.run(r#"assert(Lines:GetText() == "one\n")"#).unwrap();
}

/// A line equal to the newest is not kept twice, though the next Up starts at the newest again
/// (`editbox/History.cpp`): only the newest line is compared, letter case included. The stock
/// client keeps every line.
#[test]
fn an_edit_box_keeps_a_repeated_newest_line_once() {
    const UP: EditAction = EditAction::Move {
        unit: EditUnit::Row,
        back: true,
        extend: false,
    };
    let recalled = |mut script: UiScript| {
        script
            .run(
                r#"
            local e = CreateFrame("EditBox", "Sent")
            e:SetHistoryLines(32)
            for _, line in ipairs({ "one", "two", "one", "one", "ONE" }) do e:AddHistoryLine(line) end
            e:SetFocus()
        "#,
            )
            .unwrap();
        let mut walked = Vec::new();
        for _ in 0..5 {
            script.editbox_action(UP);
            walked.push(script.eval::<String>("return Sent:GetText()").unwrap());
        }
        // A repeated line leaves the browse as any add does.
        script.run("Sent:AddHistoryLine('ONE')").unwrap();
        script.editbox_action(UP);
        walked.push(script.eval::<String>("return Sent:GetText()").unwrap());
        walked.join(" ")
    };
    assert_eq!(recalled(extended()), "ONE one two one one ONE");
    assert_eq!(
        recalled(UiScript::new().unwrap()),
        "ONE one one two one ONE"
    );
}

/// `OnMinMaxChanged(min, max)` (`frame/MinMaxChanged.cpp`): a new range is stored, the script runs
/// with the old value still held, and then the value is applied again, which a bar reports every
/// time and a slider where it moves. The range that is set already runs no script.
#[test]
fn a_new_range_runs_its_script_before_the_value_is_applied_again() {
    let script = extended();
    script
        .run(
            r#"
        Log = {}
        function watch(f)
          f:SetScript("OnMinMaxChanged", function(self, min, max)
            assert(self == this and min == arg1 and max == arg2)
            table.insert(Log, string.format("range %g %g at %g", min, max, self:GetValue()))
          end)
          f:SetScript("OnValueChanged", function() table.insert(Log, string.format("value %g", arg1)) end)
          return f
        end
        function log()
          local s = table.concat(Log, ", ")
          Log = {}
          return s
        end
    "#,
        )
        .unwrap();
    let steps = |kind: &str, steps: &[(&str, &str)]| {
        script
            .run(&format!("F = watch(CreateFrame('{kind}'))"))
            .unwrap();
        assert!(script
            .eval::<bool>("return F:HasScript('onminmaxchanged') == 1")
            .unwrap());
        for (call, ran) in steps {
            script.run(&format!("F:{call}")).unwrap();
            assert_eq!(
                script.eval::<String>("return log()").unwrap(),
                *ran,
                "{kind}: {call}"
            );
        }
    };
    steps(
        "StatusBar",
        &[
            ("SetMinMaxValues(0, 10)", "range 0 10 at 0"),
            ("SetValue(8)", "value 8"),
            ("SetMinMaxValues(0, 10)", "value 8"),
            ("SetMinMaxValues(0, 5)", "range 0 5 at 8, value 5"),
            ("SetMinMaxValues(0, 20)", "range 0 20 at 5, value 5"),
            // A minimum above the maximum is the maximum, here and in the test.
            ("SetMinMaxValues(9, 3)", "range 3 3 at 5, value 3"),
            ("SetMinMaxValues(7, 3)", "value 3"),
        ],
    );
    steps(
        "Slider",
        &[
            ("SetMinMaxValues(0, 10)", "range 0 10 at 0"),
            ("SetValue(8)", "value 8"),
            ("SetMinMaxValues(0, 10)", ""),
            ("SetMinMaxValues(0, 10.0000001)", ""),
            ("SetMinMaxValues(0, 20)", "range 0 20 at 8"),
            ("SetValueStep(5)", "value 10"),
            ("SetMinMaxValues(0, 5)", "range 0 5 at 10, value 5"),
        ],
    );
    // A value the script sets is applied once, and an XML range runs the level's script.
    load(
        &script,
        r#"<Ui><StatusBar name="Ranged" minValue="0" maxValue="7" defaultValue="3"><Scripts>
          <OnMinMaxChanged>table.insert(Log, "xml " .. arg1 .. " " .. arg2)</OnMinMaxChanged>
          <OnValueChanged>table.insert(Log, "value " .. arg1)</OnValueChanged>
        </Scripts></StatusBar></Ui>"#,
    );
    script
        .run(
            r#"
        local s = log()
        assert(s == "xml 0 7, value 3", s)
        local bar = watch(CreateFrame("StatusBar"))
        bar:SetScript("OnMinMaxChanged", function(self, min, max) self:SetValue(max) end)
        bar:SetMinMaxValues(0, 4)
        s = log()
        assert(s == "value 4" and bar:GetValue() == 4, s)
    "#,
        )
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// The bars the engine writes run it too: the tooltip's health bar, on its first unit and where
/// the maximum moves.
#[test]
fn the_tooltips_health_bar_reports_a_new_maximum() {
    use benilla_ui::script::{UnitGuids, UnitState};
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 1,
        target: 5,
        held: [(1, 0), (5, 0)].into_iter().collect(),
        ..Default::default()
    });
    let unit = |health, max_health| UnitState {
        guid: 5,
        name: Some("Wolf".into()),
        exists: true,
        has_object: true,
        health,
        max_health,
        ..Default::default()
    };
    script
        .run(
            r#"
        UIParent = CreateFrame("Frame", "UIParent")
        local tip = CreateFrame("GameTooltip", "HealthTip", UIParent, "TestTooltipTemplate")
        local bar = CreateFrame("StatusBar", "HealthTipStatusBar", tip)
        Log = {}
        bar:SetScript("OnMinMaxChanged", function() table.insert(Log, "max " .. arg2) end)
        bar:SetScript("OnValueChanged", function() table.insert(Log, "value " .. arg1) end)
        function show()
          tip:SetOwner(UIParent, "ANCHOR_NONE")
          tip:SetUnit("target")
          local s = table.concat(Log, ", ")
          Log = {}
          return s
        end
    "#,
        )
        .unwrap();
    for (health, max, ran) in [
        (20, 50, "max 50, value 20"),
        (20, 50, "value 20"),
        (30, 60, "max 60, value 20, value 30"),
    ] {
        script.set_unit("target", Some(unit(health, max)));
        assert_eq!(script.eval::<String>("return show()").unwrap(), ran);
    }
}

#[test]
fn a_message_frame_inserts_removes_and_reports_refreshes() {
    let mut script = extended();
    script
        .run(
            r#"
        D7Msg = CreateFrame("ScrollingMessageFrame")
        D7Msg:SetWidth(200); D7Msg:SetHeight(100); D7Msg:SetPoint("CENTER", 0, 0)
        D7Msg:SetFont("Fonts\\FRIZQT__.TTF", 12)
        assert(SCROLLING_MESSAGE_FRAME_INSERT_MODE_TOP == 1)
        assert(SCROLLING_MESSAGE_FRAME_INSERT_MODE_BOTTOM == 2)
        assert(D7Msg:GetInsertMode() == SCROLLING_MESSAGE_FRAME_INSERT_MODE_BOTTOM)
        assert(not pcall(D7Msg.SetInsertMode, D7Msg, 7))
        D7Msg:SetInsertMode(SCROLLING_MESSAGE_FRAME_INSERT_MODE_TOP)
        assert(D7Msg:GetInsertMode() == SCROLLING_MESSAGE_FRAME_INSERT_MODE_TOP)
        D7Msg:AddMessage("keep one")
        D7Msg:AddMessage("drop two")
        D7Msg:AddMessage("keep three")
        D7Msg:RemoveMessagesByPredicate(function(text) return string.find(text, "drop") end)
        assert(D7Msg:GetNumMessages() == 2, D7Msg:GetNumMessages())
        D7Refreshed = 0
        D7Msg:AddOnDisplayRefreshedCallback(function() D7Refreshed = D7Refreshed + 1 end)
        assert(not pcall(D7Msg.AddOnDisplayRefreshedCallback, D7Msg, 1))
        D7Msg:AddMessage("four")
    "#,
        )
        .unwrap();
    script.tick(0.1);
    script.run("assert(D7Refreshed >= 1, D7Refreshed)").unwrap();
}

/// `TransformMessages` (`scrollingmessageframe/MessageInfo.cpp`): each selected message becomes what
/// the transform returns, as `AddMessage` takes it; one of the functions that touches the messages
/// ends the walk, and so it does `RemoveMessagesByPredicate`'s, which then removes nothing.
#[test]
fn a_message_frame_rewrites_the_messages_a_predicate_selects() {
    let script = extended();
    script
        .run(
            r#"
        local f = CreateFrame("ScrollingMessageFrame", "Chat")
        f:SetWidth(200); f:SetHeight(100); f:SetPoint("CENTER", 0, 0)
        f:SetFont("Fonts\\FRIZQT__.TTF", 12)
        f:SetTextColor(0, 0, 1)
        f:SetMaxLines(4)
        f:AddMessage("one", 1, 0, 0, 7, "a")
        f:AddMessage("two", 0, 1, 0, 8)
        f:AddMessage("three", 0, 1, 0, 7)
        local seen = {}
        f:TransformMessages(function(text, r, g, b, id)
          table.insert(seen, text)
          return id == 7
        end, function(text, r, g, b, id, extra)
          return text .. "!", 0, 0.5, 1, 9, extra, "new"
        end)
        assert(table.concat(seen, " ") == "one two three", table.concat(seen, " "))
        local text, r, g, b, id, extra, new = f:GetMessageInfo(1)
        assert(text == "one!" and r == 0 and b == 1 and id == 9 and extra == "a" and new == "new")
        assert(f:GetMessageInfo(2) == "two" and select(5, f:GetMessageInfo(2)) == 8)
        f:UpdateColorByID(9, 1, 1, 1)
        _, r, g = f:GetMessageInfo(3)
        assert(r == 1 and g == 1, "found by its new id")

        -- No text is an empty line, no colour the frame font's, no extras none.
        f:TransformMessages(function(text) return text == "two" end, function() end)
        text, r, g, b = f:GetMessageInfo(2)
        assert(text == nil and r == 0 and g == 0 and b == 1)
        assert(select('#', f:GetMessageInfo(2)) == 4 and f:GetNumMessages() == 3)

        -- A raise leaves the message; a function that changes the messages ends the walk.
        f:TransformMessages(function() return true end, function() error("boom") end)
        assert(f:GetMessageInfo(1) == "one!")
        local calls = 0
        f:TransformMessages(function() calls = calls + 1; f:AddMessage("more"); return true end,
          function() return "never" end)
        assert(calls == 1 and f:GetMessageInfo(1) == "one!" and f:GetNumMessages() == 4)
        calls = 0
        f:RemoveMessagesByPredicate(function()
          calls = calls + 1
          if calls == 2 then f:SetMaxLines(4) end
          return true
        end)
        assert(calls == 2 and f:GetNumMessages() == 0)

        local ok, err = pcall(f.TransformMessages, f, function() end)
        assert(not ok and string.find(err, "Usage: Chat:TransformMessages(predicate, transformFunction)", 1, true), err)
        -- A back-filled message has the id AddMessage would give it.
        f:AddMessage("newest")
        f:BackFillMessage("oldest", 0, 0, 0, 5)
        f:UpdateColorByID(5, 1, 0, 0)
        _, r = f:GetMessageInfo(1)
        assert(r == 1)
    "#,
        )
        .unwrap();
    let errors = script.errors();
    assert!(
        !errors.is_empty() && errors.iter().all(|e| e.contains("boom")),
        "{errors:?}"
    );
}

/// A slider's value as the later clients set it (`slider/Value.cpp`): it rounds onto the step before
/// it is clamped, so the maximum is reachable, and a value a rounding hair from the held one runs
/// nothing. `OnValueChanged(self, value, userInput)` tells the player's own moves, a drag or a
/// `SetValue(value, true)`, which always run it; a press that pages is not one.
#[test]
fn a_sliders_handler_learns_whether_the_player_moved_it() {
    let made = |mut script: UiScript| {
        script.set_screen_size(1024.0, 768.0);
        script
            .run(
                r#"
            S = CreateFrame("Slider", "Moved")
            S:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
            S:SetWidth(16) S:SetHeight(100)
            S:SetThumbTexture("Interface\\Buttons\\UI-ScrollBar-Knob")
            local thumb = S:GetThumbTexture()
            thumb:SetWidth(16) thumb:SetHeight(16)
            Log = {}
            S:SetScript("OnValueChanged", function(self, value, userInput)
              table.insert(Log, string.format("%.4g %s", arg1, tostring(userInput)))
            end)
            function log()
              local s = table.concat(Log, ", ")
              Log = {}
              return s
            end
        "#,
            )
            .unwrap();
        script.resolve();
        script
    };
    let mut script = made(extended());
    for (step, expected) in [
        ("SetMinMaxValues(0, 7)", ""),
        ("SetValueStep(2)", ""),
        ("SetValue(7)", "7 false"),
        ("SetValue(7)", ""),
        ("SetValue(7, true)", "7 true"),
        ("SetValue(6.9, false)", "6 false"),
        ("SetValueStep(0)", ""),
        ("SetMinMaxValues(0, 1)", "1 false"),
        ("SetValue(0.25)", "0.25 false"),
        ("SetValue(0.2500001)", ""),
        ("SetMinMaxValues(0, 100)", ""),
        ("SetValue(0)", "0 false"),
    ] {
        script.run(&format!("S:{step}")).unwrap();
        let log = script.eval::<String>("return log()").unwrap();
        assert_eq!(log, expected, "{step}");
    }
    // The thumb's centre is (108, 192); halfway down the track is value 50.
    script.mouse_button(108.0, 192.0, "LeftButton", true);
    script.mouse_move(108.0, 150.0);
    script.mouse_button(108.0, 150.0, "LeftButton", false);
    assert_eq!(script.eval::<String>("return log()").unwrap(), "50 true");
    script
        .run("S:SetValue(0) S:SetValueStep(10) S:SetStepsPerPage(2) log()")
        .unwrap();
    script.resolve();
    script.mouse_button(108.0, 120.0, "LeftButton", true);
    assert!(!script.eval::<bool>("return S:IsDraggingThumb()").unwrap());
    script.mouse_button(108.0, 120.0, "LeftButton", false);
    assert_eq!(script.eval::<String>("return log()").unwrap(), "20 false");
    assert!(script.errors().is_empty(), "{:?}", script.errors());

    // 1.12 clamps first and rounds after, past an uneven maximum, and tests for the same value.
    let script = made(UiScript::new().unwrap());
    script
        .run(
            r#"
        S:SetMinMaxValues(0, 7) S:SetValueStep(2) S:SetValue(7)
        assert(S:GetValue() == 8, S:GetValue())
        S:SetValueStep(0) S:SetMinMaxValues(0, 1)
        log()
        S:SetValue(0.25) S:SetValue(0.2500001)
        assert(log() == "0.25 nil, 0.25 nil")
    "#,
        )
        .unwrap();
}

#[test]
fn a_slider_keeps_its_page_steps_from_lua_and_xml() {
    let script = extended();
    load(
        &script,
        r#"<Ui><Slider name="D7Slider" stepsPerPage="3" obeyStepOnDrag="false"/></Ui>"#,
    );
    script
        .run(
            r#"
        local s = D7Slider
        assert(s:GetStepsPerPage() == 3, s:GetStepsPerPage())
        assert(s:GetObeyStepOnDrag() == false)
        s:SetStepsPerPage(300)
        assert(s:GetStepsPerPage() == 44, s:GetStepsPerPage())
        assert(not pcall(s.SetStepsPerPage, s, "x"))
        assert(s:IsDraggingThumb() == false)
    "#,
        )
        .unwrap();
}

#[test]
fn a_tooltip_reports_its_layout_and_takes_textures() {
    let script = extended();
    script
        .run(
            r#"
        local tip = CreateFrame("GameTooltip", "D7Tip", nil, "TestTooltipTemplate")
        tip:SetOwner(WorldFrame or UIParent or CreateFrame("Frame"), "ANCHOR_NONE")
        tip:AddLine("line")
        tip:AddTexture("Interface\\Icons\\INV_Misc_QuestionMark")
        local minimum, none = tip:GetMinimumWidth()
        assert(type(minimum) == "number" and none == nil)
        assert(type(tip:GetPadding()) == "number")
        assert(tip:IsEquippedItem() == false)
        assert(not pcall(tip.IsEquippedItem))
    "#,
        )
        .unwrap();
}

#[test]
fn font_heights_and_indented_wrap_answer_on_strings_and_fonts() {
    let script = extended();
    load(
        &script,
        r#"<Ui>
          <Frame name="D7Indent">
            <Layers><Layer level="ARTWORK">
              <FontString name="D7IndentText" indented="true" wordwrap="false"/>
            </Layer></Layers>
          </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        local fs = D7IndentText
        assert(fs:GetIndentedWordWrap() == 1)
        assert(fs:CanWordWrap() == nil)
        fs:SetIndentedWordWrap(false)
        assert(fs:GetIndentedWordWrap() == nil)
        assert(fs:GetFont() == nil, tostring(fs:GetFont()))
        local ok, err = pcall(fs.SetFontHeight, fs, 12)
        assert(not ok and string.find(err, "Font not set"), err)
        fs:SetFont("Fonts\\FRIZQT__.TTF", 10)
        fs:SetFontHeight(14)
        assert(math.abs(fs:GetFontHeight() - 14) < 0.01, fs:GetFontHeight())
        assert(not pcall(fs.SetFontHeight, fs, "x"))
        local font = CreateFont("D7HeightFont")
        font:SetFont("Fonts\\FRIZQT__.TTF", 11)
        assert(math.abs(font:GetFontHeight() - 11) < 0.01, font:GetFontHeight())
    "#,
        )
        .unwrap();
}

/// `SetWordWrap(false)` cuts the text to its first line, as the measure and the line count read
/// it, and `IsTruncated` answers for a cut by no-wrap or the line cap.
#[test]
fn a_string_that_does_not_wrap_keeps_its_first_line_and_reads_truncated() {
    let mut script = extended();
    script.set_text_measurer(Box::new(Mono));
    load(
        &script,
        r#"<Ui>
          <Frame name="WrapFrame">
            <Size x="200" y="100"/>
            <Layers><Layer level="ARTWORK">
              <FontString name="WrapText">
                <Size x="100" y="0"/>
              </FontString>
              <FontString name="WrapOffText" wordwrap="false">
                <Size x="100" y="0"/>
              </FontString>
            </Layer></Layers>
          </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        local fs = WrapText
        fs:SetFont("Fonts\\FRIZQT__.TTF", 12)
        fs:SetText("aaaa bbbb cccc")
        assert(fs:GetNumLines() == 2 and not fs:IsTruncated())
        fs:SetWordWrap(false)
        assert(fs:CanWordWrap() == nil)
        assert(fs:GetNumLines() == 1, fs:GetNumLines())
        assert(fs:IsTruncated())
        fs:SetText("aa")
        assert(fs:GetNumLines() == 1 and not fs:IsTruncated())
        fs:SetText("aaaa bbbb cccc")
        fs:SetWordWrap(true)
        assert(fs:GetNumLines() == 2 and not fs:IsTruncated())
        fs:SetMaxLines(1)
        assert(fs:IsTruncated(), "the line cap cuts a row")

        local off = WrapOffText
        assert(off:CanWordWrap() == nil)
        off:SetFont("Fonts\\FRIZQT__.TTF", 12)
        off:SetText("aaaa bbbb cccc")
        assert(off:GetNumLines() == 1 and off:IsTruncated())
    "#,
        )
        .unwrap();
}

/// `model/PortraitClip.cpp`: the clip is any true value's, on every kind of model frame, and stays
/// through a new model.
#[test]
fn a_model_pane_is_cut_to_the_ellipse_in_its_rect() {
    use benilla_ui::script::QuadContent;
    let mut script = extended();
    script.set_screen_size(800.0, 600.0);
    script
        .run(
            r#"
        pane = CreateFrame("PlayerModel", "Round", UIParent)
        pane:SetWidth(64); pane:SetHeight(64); pane:SetPoint("CENTER", 0, 0)
    "#,
        )
        .unwrap();
    let round = |script: &mut UiScript, code: &str| {
        script.run(code).unwrap();
        script.resolve();
        let drawn = script
            .extract()
            .into_iter()
            .find_map(|quad| match &quad.content {
                QuadContent::ModelPane { name, round, .. } if name.as_deref() == Some("Round") => {
                    Some(*round)
                }
                _ => None,
            });
        drawn.expect("the pane is on the paint list")
    };
    assert!(!round(&mut script, ""), "off by default");
    assert!(round(
        &mut script,
        "assert(pane:SetPortraitClip(1) == true)"
    ));
    assert!(round(
        &mut script,
        r#"pane:SetModel("Creature\\Boar\\Boar.mdx")"#
    ));
    assert!(!round(
        &mut script,
        "assert(pane:SetPortraitClip() == false)"
    ));
    script
        .run("assert(CreateFrame('Model'):SetPortraitClip(true) == true)")
        .unwrap();
}
