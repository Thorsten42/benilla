//! A tooltip's lines past its template's, and the texture on a line (ClassicAPI's
//! `tooltip/LinePool.cpp`, `tooltip/AddTexture.cpp`).

use benilla_ui::script::{MeasureRequest, TextMeasure, UiScript};

use super::tests::load_tooltip_template;

/// Seven units a character, twelve a row.
struct Mono;

impl TextMeasure for Mono {
    fn measure(&mut self, req: &MeasureRequest) -> (f32, f32, f32) {
        let w = 7.0 * req.text.chars().count() as f32;
        (w, 12.0, w)
    }
}

fn extended() -> UiScript {
    let script = UiScript::new().unwrap();
    super::install(&script).unwrap();
    load_tooltip_template(&script);
    script
}

const LONG: &str = r#"
    UIParent = UIParent or CreateFrame("Frame", "UIParent")
    Long = CreateFrame("GameTooltip", "Long", UIParent, "TestTooltipTemplate")
    function fill(from, to)
        for i = from, to do Long:AddLine("line " .. i) end
    end
"#;

#[test]
fn a_tooltip_takes_more_lines_than_its_template_declares() {
    let script = extended();
    script.run(LONG).unwrap();
    script
        .run(
            r#"
        Long:SetOwner(UIParent, "ANCHOR_NONE")
        fill(1, 28)
        assert(LongTextLeft31 == nil, "two pairs are left")
        fill(29, 29)
        assert(LongTextLeft31 == nil, "one pair is left")
        fill(30, 30)
        assert(LongTextLeft31 and LongTextRight31, "the last pair of the template is taken")
        assert(LongTextLeft32 == nil and not LongTextLeft31:IsShown())
        fill(31, 40)
        assert(Long:NumLines() == 40, Long:NumLines())
        for i = 1, 40 do
            local line = getglobal("LongTextLeft" .. i)
            assert(line:GetText() == "line " .. i, i .. ": " .. tostring(line:GetText()))
            assert(line:IsShown(), i .. " is hidden")
        end
        assert(LongTextLeft41 and not LongTextLeft41:IsShown() and LongTextLeft42 == nil)
        Long:AddDoubleLine("left", "right")
        assert(LongTextLeft41:GetText() == "left" and LongTextRight41:GetText() == "right")
    "#,
        )
        .unwrap();

    // The next tooltip from the frame finds the pairs there, all of them empty again.
    script
        .run(
            r#"
        local kept = LongTextLeft40
        Long:ClearLines()
        for i = 1, 42 do assert(not getglobal("LongTextLeft" .. i):IsShown(), i) end
        fill(1, 40)
        assert(LongTextLeft40 == kept and LongTextLeft43 == nil)
        assert(Long:NumLines() == 40)
    "#,
        )
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

#[test]
fn a_new_pair_stands_as_the_template_places_its_own() {
    let script = extended();
    script.run(LONG).unwrap();
    script
        .run(
            r#"
        GrownFont = CreateFont("GrownFont")
        GrownFont:SetFont("Fonts\\FRIZQT__.TTF", 11)
        OtherFont = CreateFont("OtherFont")
        OtherFont:SetFont("Fonts\\FRIZQT__.TTF", 9)
        LongTextLeft30:SetFontObject(GrownFont)
        LongTextRight30:SetFontObject(OtherFont)
        Long:SetOwner(UIParent, "ANCHOR_NONE")
        fill(1, 31)
        local left, right = LongTextLeft31, LongTextRight31
        local point, over, at, x, y = left:GetPoint(1)
        assert(point == "TOPLEFT" and over == LongTextLeft30 and at == "BOTTOMLEFT", point)
        assert(x == 0 and math.abs(y + 2) < 0.001, x .. " " .. y)
        point, over, at = right:GetPoint(1)
        assert(point == "RIGHT" and over == left and at == "LEFT", point)
        assert(left:GetFontObject() == GrownFont, "the text over it")
        assert(right:GetFontObject() == OtherFont, "each side its own")
        assert(left:GetParent() == Long)
    "#,
        )
        .unwrap();
}

/// 4.3.4 grows neither for an empty line nor a tooltip made without a template, and 1.12.1 alone
/// drops what its template has no line for.
#[test]
fn nothing_grows_for_an_empty_line_or_without_a_template() {
    let script = extended();
    script.run(LONG).unwrap();
    script
        .run(
            r#"
        Long:SetOwner(UIParent, "ANCHOR_NONE")
        fill(1, 29)
        Long:AddLine("")
        assert(Long:NumLines() == 29 and LongTextLeft31 == nil)
        Bare = CreateFrame("GameTooltip", "Bare", UIParent)
        Bare:SetOwner(UIParent, "ANCHOR_NONE")
        Bare:AddLine("one")
        assert(Bare:NumLines() == 0 and BareTextLeft1 == nil)
    "#,
        )
        .unwrap();

    let stock = UiScript::new().unwrap();
    load_tooltip_template(&stock);
    stock.run(LONG).unwrap();
    stock
        .run(
            r#"
        Long:SetOwner(UIParent, "ANCHOR_NONE")
        fill(1, 40)
        assert(Long:NumLines() == 30 and LongTextLeft31 == nil, Long:NumLines())
    "#,
        )
        .unwrap();
}

#[test]
fn a_texture_counts_in_the_width_of_its_line() {
    let mut script = extended();
    script.set_text_measurer(Box::new(Mono));
    script.run(LONG).unwrap();
    script
        .run(
            r#"
        local font = CreateFont("WidthFont")
        font:SetFont("Fonts\\FRIZQT__.TTF", 12)
        for i = 1, 30 do
            getglobal("LongTextLeft" .. i):SetFontObject(font)
            getglobal("LongTextRight" .. i):SetFontObject(font)
        end
        for i = 1, 3 do
            local texture = Long:CreateTexture("LongTexture" .. i, "ARTWORK")
            texture:SetWidth(12) texture:SetHeight(12)
        end
        function width(lines, textured)
            Long:SetOwner(UIParent, "ANCHOR_NONE")
            for i, text in ipairs(lines) do
                Long:AddLine(text)
                if i == textured then assert(Long:AddTexture("Interface\\Icons\\Temp")) end
            end
            Long:Show()
            return Long:GetWidth()
        end
        local bare = width({"name", "the widest line"})
        local textured = width({"name", "the widest line"}, 2)
        assert(math.abs(textured - bare - 12) < 0.01, bare .. " -> " .. textured)
        -- A textured line that stays narrower than the widest changes nothing.
        local narrow = width({"name", "a", "the widest line"}, 2)
        assert(math.abs(narrow - bare) < 0.01, bare .. " -> " .. narrow)
        -- The clear takes the texture's width with it.
        local again = width({"name", "the widest line"})
        assert(math.abs(again - bare) < 0.01, bare .. " -> " .. again)
    "#,
        )
        .unwrap();
}
