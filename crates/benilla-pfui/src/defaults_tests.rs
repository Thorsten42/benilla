//! `region:SetToDefaults()` (`frame/Defaults.cpp`).

use benilla_ui::script::UiScript;

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script
        .run("UIParent = CreateFrame('Frame', 'UIParent')")
        .unwrap();
    script
}

fn load(script: &UiScript, xml: &str) {
    let doc = benilla_ui::framexml::parse(xml).expect("parses");
    let report = benilla_ui::loader::load(script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "load: {:?}", report.errors);
}

#[test]
fn a_reset_empties_every_script_and_attribute() {
    let script = extended();
    script
        .run(
            r#"
        ran = 0
        local f = CreateFrame("Button", nil, UIParent)
        for _, name in ipairs({ "OnShow", "OnHide", "OnUpdate", "OnEnter", "OnEvent", "PreClick",
            "OnAttributeChanged", "OnEnable", "OnSizeChanged" }) do
          f:SetScript(name, function() ran = ran + 1 end)
        end
        f:SetAttribute("unit", "player")
        ran = 0
        f:Hide()
        assert(ran == 1)
        ran = 0
        f:SetToDefaults()
        assert(ran == 0 and f:IsShown())
        for _, name in ipairs({ "OnShow", "OnHide", "OnUpdate", "OnEnter", "OnEvent", "PreClick",
            "OnAttributeChanged", "OnEnable", "OnSizeChanged" }) do
          assert(f:GetScript(name) == nil, name)
        end
        assert(f:GetAttribute("unit") == nil)
        f:Hide(); f:SetWidth(5); f:SetAttribute("unit", "target")
        assert(ran == 0)
        -- A script set again runs.
        f:SetScript("OnShow", function() ran = ran + 1 end)
        f:Show()
        assert(ran == 1)
    "#,
        )
        .unwrap();
    script
        .run("resetUpdates = 0; tickFrame = CreateFrame('Frame'); tickFrame:SetScript('OnUpdate', function() resetUpdates = resetUpdates + 1 end)")
        .unwrap();
    let mut script = script;
    script.tick(0.1);
    assert_eq!(script.eval::<i64>("return resetUpdates").unwrap(), 1);
    script.run("tickFrame:SetToDefaults()").unwrap();
    script.tick(0.1);
    assert_eq!(script.eval::<i64>("return resetUpdates").unwrap(), 1);
}

/// A frame of a type an XML defines loses the type's handlers too, for good.
#[test]
fn a_reset_drops_an_intrinsic_types_handlers() {
    let script = extended();
    script.run("order = {}").unwrap();
    load(
        &script,
        r#"<Ui>
          <Frame name="ResetType" intrinsic="true">
            <Scripts><OnShow>table.insert(order, "type")</OnShow></Scripts>
          </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        local f = CreateFrame("ResetType", nil, UIParent)
        f:SetScript("OnShow", function() table.insert(order, "own") end)
        order = {}
        f:Hide(); f:Show()
        assert(table.concat(order, ",") == "type,own", table.concat(order, ","))
        f:SetToDefaults()
        assert(f:GetScript("OnShow") == nil and f:GetScript("OnShow", 0) == nil)
        order = {}
        f:SetScript("OnShow", function() table.insert(order, "new") end)
        f:Hide(); f:Show()
        assert(table.concat(order, ",") == "new", table.concat(order, ","))
    "#,
        )
        .unwrap();
}

/// A string has no text and no font, whatever it had, and the next font object lands whole; a
/// button's label stays, empty.
#[test]
fn a_reset_string_has_no_font_and_takes_the_next_one_whole() {
    let script = extended();
    script
        .run(
            r#"
        local font = CreateFont("ResetFont")
        font:SetFont("Fonts\\FRIZQT__.TTF", 14, "OUTLINE")
        font:SetTextColor(0, 1, 0, 1)
        font:SetJustifyH("RIGHT")
        font:SetSpacing(3)
        local f = CreateFrame("Frame", nil, UIParent)
        local fs = f:CreateFontString(nil, "OVERLAY")
        fs:SetFontObject(ResetFont)
        fs:SetText("some text")
        fs:SetTextColor(1, 0, 0, 1)
        fs:SetJustifyH("LEFT")
        fs:SetToDefaults()
        assert(fs:GetText() == nil and fs:GetFont() == nil and fs:GetFontObject() == nil)
        assert(fs:GetJustifyH() == "CENTER" and fs:GetDrawLayer() == "BACKGROUND")
        local function near(a, b) return math.abs(a - b) < 0.001 end
        local r, g, b = fs:GetTextColor()
        assert(near(r, 1) and near(g, 1) and near(b, 1))
        fs:SetFontObject(ResetFont)
        r, g, b = fs:GetTextColor()
        assert(near(r, 0) and near(g, 1) and near(b, 0))
        assert(fs:GetJustifyH() == "RIGHT", fs:GetJustifyH())
        assert(near(fs:GetSpacing(), 3), fs:GetSpacing())
        local _, height, flags = fs:GetFont()
        assert(math.abs(height - 14) < 0.01 and flags == "OUTLINE")

        local button = CreateFrame("Button", nil, UIParent)
        button:SetNormalFontObject(ResetFont)
        button:SetText("label")
        local label = button:GetFontString()
        button:SetToDefaults()
        assert(button:GetFontString() == label and label:GetText() == nil)
        assert(button:GetNormalFontObject() == nil)
    "#,
        )
        .unwrap();
}

/// Each value goes through the type's own method, so a field on the object is never called.
#[test]
fn a_reset_never_calls_a_field_of_the_object() {
    let script = extended();
    script
        .run(
            r#"
        local called = false
        local f = CreateFrame("Frame", nil, UIParent)
        f.SetAlpha = function() called = true end
        f.Show = f.SetAlpha
        f:SetScript("OnHide", nil)
        f:Hide()
        f:SetToDefaults()
        assert(not called and f:IsShown())
        -- A title region has nothing of its own to reset.
        local title = f:CreateTitleRegion()
        title:SetPoint("TOP", f)
        title:SetToDefaults()
        assert(title:GetNumPoints() == 1)
    "#,
        )
        .unwrap();
}
