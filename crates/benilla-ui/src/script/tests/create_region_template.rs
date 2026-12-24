//! `CreateTexture`'s and `CreateFontString`'s third argument, the runtime region template
//! (`0x773a20`, `0x773c30`, [`crate::loader::apply_region_template`]): a virtual element loads onto
//! the new region as an XML region's own element would.

use super::common::script;
use crate::script::UiScript;

const DOCUMENT: &str = r#"<Ui>
  <Font name="ProbeFont" virtual="true" font="Fonts\FRIZQT__.TTF" justifyH="RIGHT">
    <FontHeight><AbsValue val="14"/></FontHeight>
  </Font>
  <Font name="Twice" virtual="true" font="Fonts\FRIZQT__.TTF">
    <FontHeight><AbsValue val="11"/></FontHeight>
  </Font>
  <Texture name="BaseArt" virtual="true" file="Interface\Probe\Base" alphaMode="ADD">
    <Size><AbsDimension x="20" y="10"/></Size>
    <Color r="0.5" g="0.25" b="0"/>
  </Texture>
  <Texture name="Art" virtual="true" inherits="BaseArt">
    <Size><AbsDimension x="30" y="10"/></Size>
    <Anchors>
      <Anchor point="LEFT" relativeTo="$parentOther" relativePoint="RIGHT">
        <Offset><AbsDimension x="5" y="-6"/></Offset>
      </Anchor>
    </Anchors>
    <TexCoords left="0.25" right="0.75" top="0" bottom="1"/>
  </Texture>
  <Texture name="$parentPlain" virtual="true" file="Interface\Probe\Plain"/>
  <FontString name="Label" virtual="true" inherits="ProbeFont" text="Words" nonspacewrap="true">
    <Size><AbsDimension x="90" y="12"/></Size>
  </FontString>
  <FontString name="Twice" virtual="true" text="from the template"/>
  <Frame name="Host">
    <Size><AbsDimension x="100" y="50"/></Size>
    <Anchors><Anchor point="TOPLEFT"/></Anchors>
    <Layers><Layer level="ARTWORK">
      <Texture name="$parentOther" file="Interface\Probe\Other">
        <Size><AbsDimension x="8" y="8"/></Size>
      </Texture>
    </Layer></Layers>
  </Frame>
</Ui>"#;

fn loaded() -> UiScript {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    let doc = crate::framexml::parse(DOCUMENT).expect("valid FrameXML");
    let report = crate::loader::load(&s, &doc, &|_| None);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    s.run("function near(a, b) return math.abs(a - b) < 0.01 end")
        .unwrap();
    s
}

/// Runs `chunk`, then asserts that neither a script nor a load error was raised.
#[track_caller]
fn passes(s: &mut UiScript, chunk: &str) {
    s.run(chunk).unwrap();
    let errors = s.take_errors();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_template_loads_onto_a_texture_a_script_makes() {
    let mut s = loaded();
    passes(
        &mut s,
        r#"
        local t = Host:CreateTexture("HostArt", "OVERLAY", "Art")
        assert(HostArt == t and t:GetName() == "HostArt", "the caller's name, not the template's")
        assert(Art == nil, "a virtual element makes nothing")
        assert(t:GetTexture() == "Interface\\Probe\\Base", "what the template inherits: its file")
        assert(t:GetBlendMode() == "ADD", "its blend mode")
        assert(near(t:GetWidth(), 30) and near(t:GetHeight(), 10), "the template's own size")
        assert(t:GetNumPoints() == 1, "its one anchor, and no implicit one")
        local point, to, relative, x, y = t:GetPoint(1)
        assert(point == "LEFT" and to == HostOther and relative == "RIGHT", "`$parent` is the owner")
        assert(near(x, 5) and near(y, -6))
        local a, b, c, d, e = t:GetTexCoord()
        assert(a == 0.25 and e == 0.75, "its texture coordinates")
        assert(t:GetDrawLayer() == "OVERLAY", "the layer is the call's")
        "#,
    );
}

/// The implicit anchors come with a template alone (`0x773ba8`-`0x773bf4`, `0x773ddc`-`0x773e2a`).
#[test]
fn a_region_made_with_a_template_is_anchored_and_one_without_is_not() {
    let mut s = loaded();
    passes(
        &mut s,
        r#"
        local t = Host:CreateTexture(nil, "ARTWORK", "$parentPlain")
        assert(t:GetName() == nil, "a template's name is not the region's")
        assert(t:GetNumPoints() == 2, "a texture fills its frame")
        assert(t:GetPoint(1) == "TOPLEFT" and t:GetPoint(2) == "BOTTOMRIGHT")
        local label = Host:CreateFontString(nil, "ARTWORK", "Label")
        assert(label:GetNumPoints() == 1 and label:GetPoint(1) == "RIGHT", "a text by its justify")
        assert(label:GetText() == "Words" and near(label:GetWidth(), 90))
        assert(Host:CreateTexture():GetNumPoints() == 0)
        assert(Host:CreateFontString(nil, "ARTWORK", "ProbeFont"):GetNumPoints() == 0,
               "a font object is no template")
        "#,
    );
}

/// `0x783870` at `0x773d39` runs ahead of the template registry's `0x6ee6f0` at `0x773d47`.
#[test]
fn a_font_string_takes_a_font_object_before_a_template_of_that_name() {
    let mut s = loaded();
    passes(
        &mut s,
        r#"
        local label = Host:CreateFontString(nil, "ARTWORK", "Twice")
        local _, height = label:GetFont()
        assert(math.abs(height - 11) < 0.01, "the font object's height")
        assert(label:GetText() == nil, "the template of that name was not read")
        "#,
    );
}

/// The lookup comes before the region is made (`0x773b24` ahead of `0x773b5b`), so a name neither
/// registry holds leaves nothing behind. The empty string is such a name; no other type is one.
#[test]
fn a_template_that_does_not_exist_raises_and_makes_nothing() {
    let mut s = loaded();
    passes(
        &mut s,
        r#"
        local function count() return table.getn({ Host:GetRegions() }) end
        local before = count()
        for _, name in ipairs({ "NoSuchArt", "" }) do
            for _, verb in ipairs({ "CreateTexture", "CreateFontString" }) do
                local ok, why = pcall(Host[verb], Host, "NeverMade", "ARTWORK", name)
                local line = 'Host:' .. verb .. "(): Couldn't find inherited node \"" .. name .. '"'
                assert(not ok and string.find(why, line, 1, true), why)
            end
        end
        assert(NeverMade == nil and count() == before)
        local ok = pcall(Host.CreateTexture, Host, "WithAFont", "ARTWORK", "ProbeFont")
        assert(not ok and WithAFont == nil, "a font object is no texture's template")
        assert(Host:CreateTexture("Numbered", "ARTWORK", 5) == Numbered)
        assert(Host:CreateTexture("Tabled", "ARTWORK", {}) == Tabled)
        assert(count() == before + 2)
        "#,
    );
}
