//! A font string's heights and its fade (ClassicAPI's `fontstring/FontHeight.cpp`,
//! `fontstring/Metrics.cpp`, `fontstring/AlphaGradient.cpp`).

use benilla_ui::script::{MeasureRequest, TextMeasure, UiScript};

/// A font engine whose pixels are 0.75 units high, 10 units a letter.
struct Pixels;

impl TextMeasure for Pixels {
    fn measure(&mut self, req: &MeasureRequest) -> (f32, f32, f32) {
        let height = req.text_height.or(req.height).unwrap_or(12.0);
        let width = 10.0 * req.text.chars().count() as f32;
        (width, (height / 0.75).floor() * 0.75, width)
    }
}

fn extended() -> UiScript {
    let script = UiScript::new().unwrap();
    super::install(&script).unwrap();
    script
        .run(
            r#"
        function near(got, want, what)
            assert(math.abs(got - want) < 0.001, (what or "") .. ": " .. tostring(got))
        end
        function fails(message, f, ...)
            local ok, err = pcall(f, unpack(arg))
            assert(not ok, "no error")
            assert(err == message, tostring(err))
        end
        Text = CreateFrame("Frame"):CreateFontString("Text")
        Text:SetFont("Fonts\\FRIZQT__.TTF", 13, "OUTLINE")
    "#,
        )
        .unwrap();
    script
}

/// The height as drawn unless `calculated` is false, whatever text the string holds, and the set
/// one once `SetTextHeight` scales the string.
#[test]
fn a_font_strings_height_is_the_drawn_one() {
    let mut script = extended();
    script
        .run(r#"near(Text:GetFontHeight(), 13, "no engine to ask")"#)
        .unwrap();
    script.set_text_measurer(Box::new(Pixels));
    script
        .run(
            r#"
        near(Text:GetFontHeight(), 12.75, "drawn at 17 pixels")
        near(Text:GetFontHeight(nil), 12.75, "nil")
        near(Text:GetFontHeight(true), 12.75, "true")
        near(Text:GetFontHeight(false), 13, "false")
        near(Text:GetLineHeight(), 12.75, "a line")
        Text:SetText("one|ntwo")
        near(Text:GetLineHeight(), 12.75, "a line of two")
        assert(select(2, Text:GetFont()) == Text:GetFontHeight(false))
        Text:SetTextHeight(13.25)
        near(Text:GetFontHeight(), 13.25, "scaled")
        near(Text:GetLineHeight(), 13.25, "a scaled line")
        local font = CreateFont("HeightFont")
        font:SetFont("Fonts\\FRIZQT__.TTF", 11)
        near(font:GetFontHeight(), 11, "a font object")
    "#,
        )
        .unwrap();
}

/// The file and the flags stay, and a height of 0 or less changes nothing.
#[test]
fn set_font_height_changes_the_height_alone() {
    let script = extended();
    script
        .run(
            r#"
        Text:SetFontHeight(18)
        local file, height, flags = Text:GetFont()
        assert(file == "Fonts\\FRIZQT__.TTF" and flags == "OUTLINE", tostring(file) .. tostring(flags))
        near(height, 18)
        Text:SetFontHeight(0)
        Text:SetFontHeight(-3)
        file, height = Text:GetFont()
        assert(file == "Fonts\\FRIZQT__.TTF", "the font is still there")
        near(height, 18)
        fails("Usage: Text:SetFontHeight(height)", Text.SetFontHeight, Text)
        local bare = CreateFrame("Frame"):CreateFontString()
        fails("<unnamed>:SetFontHeight(): Font not set", bare.SetFontHeight, bare, 12)
    "#,
        )
        .unwrap();
}

#[test]
fn set_alpha_gradient_answers_a_boolean_and_checks_its_numbers() {
    let script = extended();
    script
        .run(
            r#"
        Text:SetText("Hello")
        assert(Text:SetAlphaGradient(4, 2) == true)
        assert(Text:SetAlphaGradient("5.9", 1) == false, "past the last letter, truncated")
        local start, length = Text:GetAlphaGradient()
        assert(start == 5 and length == 1)
        local usage = "Usage: local isWithinText = self:SetAlphaGradient(start, length)"
        local range = "outside of expected range -2147483648 to 2147483647 - " .. usage
        fails(usage, Text.SetAlphaGradient, Text)
        fails(usage, Text.SetAlphaGradient, Text, 1)
        fails(range, Text.SetAlphaGradient, Text, "x", 1)
        fails(range, Text.SetAlphaGradient, Text, 1, 1e10)
        fails(range, Text.SetAlphaGradient, Text, 0 / 0, 1)
        fails("Text:SetAlphaGradient(): length must be greater than 0", Text.SetAlphaGradient, Text, 1, 0.5)
        local bare = CreateFrame("Frame"):CreateFontString()
        fails("SetAlphaGradient(): length must be greater than 0", bare.SetAlphaGradient, bare, 1, 0)
        start, length = Text:GetAlphaGradient()
        assert(start == 5 and length == 1, "a refused call stores nothing")
        Text:ClearAlphaGradient()
        start, length = Text:GetAlphaGradient()
        assert(start == -1 and length == 0)
        local tex = CreateFrame("Frame"):CreateTexture()
        assert(select('#', tex:GetTextureSliceMode()) == 0, "nothing without a slice")
        tex:SetTextureSliceMode(1)
        assert(tex:GetTextureSliceMode() == 1)
    "#,
        )
        .unwrap();
}
