//! FINAL.md D7's widget surface, each family as ClassicAPI's file answers it: font string metrics
//! and fonts, templates, cooldown edges, frame and region flags, script arguments, edit boxes,
//! message frames, sliders, tooltips, and the XML attributes that set them.

use benilla_ui::script::{MeasureRequest, TextMeasure, UiScript};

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
fn a_cooldowns_rotation_and_edge_scale_are_kept() {
    let script = extended();
    script
        .run(
            r#"
        local cd = CreateFrame("Model")
        for k, v in pairs(BenillaCooldownMixin) do cd[k] = v end
        assert(cd:GetRotation() == 0)
        cd:SetRotation(1.5)
        assert(cd:GetRotation() == 1.5)
        assert(not pcall(cd.SetRotation, cd, "x"))
        assert(math.abs(cd:GetEdgeScale() - 1 / cd:GetEffectiveScale()) < 1e-6)
        cd:SetEdgeScale(2)
        assert(math.abs(cd:GetEdgeScale() - 2) < 1e-6)
        cd:SetEdgeScale(0)
        assert(math.abs(cd:GetEdgeScale() - 0.001) < 1e-9)
        cd:SetUseCircularEdge(true)
        assert(cd:GetEdgeScale() == 1)
        cd:SetUseCircularEdge()
        assert(math.abs(cd:GetEdgeScale() - 1.41421356) < 1e-6)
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
