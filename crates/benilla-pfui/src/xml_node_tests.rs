//! What a ClassicAPI client reads on one XML node beyond 1.12's attributes, node by node, for a frame
//! an XML builds, one `CreateFrame` makes of a template, and every texture and font string.

use benilla_ui::script::{QuadContent, UiScript};

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script
        .run("UIParent = CreateFrame('Frame', 'UIParent'); UIParent:SetAllPoints()")
        .unwrap();
    script
}

fn load(script: &UiScript, xml: &str) -> Vec<String> {
    let doc = benilla_ui::framexml::parse(xml).expect("parses");
    let report = benilla_ui::loader::load(script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "load: {:?}", report.errors);
    report.warnings
}

/// A script's frame gets what its template's node says, as an XML's frame does: the template's
/// `parentKey` binds on the parent the call gave.
#[test]
fn a_frame_made_of_a_template_takes_the_templates_further_attributes() {
    let script = extended();
    load(
        &script,
        r#"<Ui>
          <Button name="NodeTemplate" virtual="true" parentKey="Keyed" parentArray="Rows"
              useParentLevel="true" clipChildren="true" propagateKeyboardInput="true"
              dontSavePosition="true" motionScriptsWhileDisabled="true" scale="0.5"
              registerForDrag="LeftButton, RightButton" registerForClicks="AnyUp"
              passThroughButtons="RightButton Button4">
            <Attributes><Attribute name="Unit" value="party1"/></Attributes>
          </Button>
        </Ui>"#,
    );
    script
        .run(
            r#"
        local holder = CreateFrame("Frame", nil, UIParent)
        holder:SetFrameLevel(7)
        local f = CreateFrame("Button", nil, holder, "NodeTemplate")
        assert(holder.Keyed == f and table.getn(holder.Rows) == 1 and holder.Rows[1] == f)
        assert(f:IsUsingParentLevel() and f:GetFrameLevel() == 7)
        assert(f:DoesClipChildren() and f:GetPropagateKeyboardInput())
        assert(f:GetDontSavePosition() == 1 and f:GetMotionScriptsWhileDisabled())
        assert(f:GetScale() == 0.5 and f:GetAttribute("unit") == "party1")
        local g = CreateFrame("Button", nil, holder, "NodeTemplate")
        assert(holder.Keyed == g and holder.Rows[2] == g)
    "#,
        )
        .unwrap();
}

/// Each node's keys bind, a template's too; the array is read and counted raw; a parent whose table
/// refuses the key costs the frame nothing else.
#[test]
fn every_nodes_parent_key_and_array_bind() {
    let script = extended();
    script
        .run(
            r#"
        KeyParent = CreateFrame("Frame", "KeyParent", UIParent)
        KeyParent.List = "no table"
    "#,
        )
        .unwrap();
    load(
        &script,
        r#"<Ui>
          <Frame name="KeyTemplate" virtual="true" parentKey="FromTemplate" parentArray="List"/>
          <Frame name="KeyChild" parent="KeyParent" inherits="KeyTemplate" parentKey="Own" parentArray="List"/>
        </Ui>"#,
    );
    script
        .run(
            r#"
        assert(KeyParent.FromTemplate == KeyChild and KeyParent.Own == KeyChild)
        assert(table.getn(KeyParent.List) == 2 and KeyParent.List[1] == KeyChild)
        assert(KeyParent.List[2] == KeyChild)
        KeyParent.List[2] = nil
        CreateFrame("Frame", nil, KeyParent, "KeyTemplate")
        assert(KeyParent.List[2] == KeyParent.FromTemplate)
        -- No parent, nothing to bind on.
        CreateFrame("Frame", nil, nil, "KeyTemplate")
    "#,
        )
        .unwrap();
}

/// `<Attributes>`: a value by its type, stored with no `OnAttributeChanged`, once the node's scripts
/// are in, so a `type1` wraps the node's own `OnClick`.
#[test]
fn an_attribute_element_stores_its_value_by_type() {
    let script = extended();
    script.run("clicks, changed = {}, 0").unwrap();
    let warned = load(
        &script,
        r#"<Ui>
          <Button name="AttrButton" parent="UIParent">
            <Attributes>
              <Attribute name="text" value="words"/>
              <Attribute name="Count" type="number" value="3.5x"/>
              <Attribute name="on" type="Boolean" value="true"/>
              <Attribute name="off" type="boolean" value="false"/>
              <Attribute name="gone" type="nil"/>
              <Attribute name="odd" type="other" value="kept"/>
              <Attribute value="nameless"/>
              <Attribute name="empty"/>
              <Other/>
            </Attributes>
            <Attributes><Attribute name="type1" value="note"/></Attributes>
            <Scripts>
              <OnClick>table.insert(clicks, "own")</OnClick>
              <OnAttributeChanged>changed = changed + 1</OnAttributeChanged>
            </Scripts>
          </Button>
        </Ui>"#,
    );
    assert!(warned.is_empty(), "{warned:?}");
    script
        .run(
            r#"
        assert(changed == 0)
        assert(AttrButton:GetAttribute("text") == "words" and AttrButton:GetAttribute("count") == 3.5)
        assert(AttrButton:GetAttribute("on") == true and AttrButton:GetAttribute("off") == false)
        assert(AttrButton:GetAttribute("gone") == nil and AttrButton:GetAttribute("odd") == "kept")
        assert(AttrButton:GetAttribute("empty") == nil)
        AttrButton.note = function() table.insert(clicks, "note") end
        AttrButton:Click("LeftButton")
        assert(table.concat(clicks, ",") == "note", table.concat(clicks, ","))
        AttrButton:Click("RightButton")
        assert(table.concat(clicks, ",") == "note,own", table.concat(clicks, ","))
    "#,
        )
        .unwrap();
    let mut script = script;
    let warned = script.take_warnings();
    for line in [
        "Frame AttrButton: unnamed attribute element",
        "Frame AttrButton: attribute element named empty missing value",
        "Frame AttrButton: Unknown attributes element Other",
    ] {
        assert!(
            warned.iter().any(|w| w.contains(line)),
            "{line}: {warned:?}"
        );
    }
}

/// `scale` on a frame: 0 is taken, a negative one is not, and a Model's is its model's.
#[test]
fn a_nodes_scale_is_the_frames_but_on_a_model() {
    let script = extended();
    load(
        &script,
        r#"<Ui>
          <Frame name="ScaleTemplate" virtual="true" scale="2"/>
          <Frame name="ScaleZero" scale="0"/>
          <Frame name="ScaleLess" inherits="ScaleTemplate" scale="-1"/>
          <Frame name="ScaleEmpty" inherits="ScaleTemplate" scale=""/>
          <Model name="ScaleModel" scale="3"/>
        </Ui>"#,
    );
    script
        .run(
            r#"
        assert(ScaleZero:GetScale() == 0, ScaleZero:GetScale())
        assert(ScaleLess:GetScale() == 2 and ScaleEmpty:GetScale() == 2)
        assert(ScaleModel:GetScale() ~= 3 and ScaleModel:GetModelScale() == 3)
    "#,
        )
        .unwrap();
}

/// `enableMouseClicks` and `enableMouseMotion` add their half, and `propagateMouseInputMask` keeps a
/// half from propagating whatever the setter says.
#[test]
fn the_mouse_attributes_add_a_half_and_the_mask_holds_one_back() {
    let script = extended();
    load(
        &script,
        r#"<Ui>
          <Frame name="MouseHalf" virtual="true" enableMouseMotion="true"/>
          <Frame name="MouseMotion" inherits="MouseHalf" enableMouseClicks="false"/>
          <Frame name="MouseKept" inherits="MouseHalf" enableMouseMotion="false"/>
          <Frame name="MouseBoth" inherits="MouseHalf" enableMouseClicks="true"/>
          <Frame name="MouseOut" enableMouse="true" propagateMouseInput="both"/>
          <Frame name="MouseMasked" enableMouse="true" propagateMouseInput="Both" propagateMouseInputMask="clicks"/>
          <Frame name="MouseMaskedMotion" enableMouse="true" propagateMouseInputMask="Motion"/>
        </Ui>"#,
    );
    script
        .run(
            r#"
        assert(MouseMotion:IsMouseMotionEnabled() and not MouseMotion:IsMouseClickEnabled())
        assert(MouseKept:IsMouseMotionEnabled(), "a false turns nothing off")
        assert(MouseBoth:IsMouseEnabled() and MouseBoth:IsMouseClickEnabled())
        assert(MouseOut:CanPropagateMouseClicks() and MouseOut:CanPropagateMouseMotion())
        assert(MouseMasked:CanPropagateMouseClicks() == false and MouseMasked:CanPropagateMouseMotion())
        MouseMasked:SetPropagateMouseClicks(true)
        assert(MouseMasked:CanPropagateMouseClicks() == false)
        MouseMaskedMotion:SetPropagateMouseMotion(true)
        MouseMaskedMotion:SetPropagateMouseClicks(true)
        assert(MouseMaskedMotion:CanPropagateMouseMotion() == false)
        assert(MouseMaskedMotion:CanPropagateMouseClicks() == true)
    "#,
        )
        .unwrap();
}

/// A button's `<NormalFont style="X"/>` wears the font X, an `inherits` ahead of it.
#[test]
fn a_buttons_font_element_takes_a_style() {
    let script = extended();
    script
        .run(
            r#"
        for name, size in pairs({ StyleA = 11, StyleB = 12, StyleC = 13 }) do
          CreateFont(name):SetFont("Fonts\\FRIZQT__.TTF", size)
        end
    "#,
        )
        .unwrap();
    load(
        &script,
        r#"<Ui>
          <Button name="StyleTemplate" virtual="true">
            <NormalFont style="StyleA"/>
            <HighlightFont style="StyleB"/>
            <DisabledFont style="StyleC"/>
          </Button>
          <Button name="StyleButton" inherits="StyleTemplate"/>
          <Button name="StyleGone"><NormalFont style="NoSuchFont"/></Button>
          <Button name="StyleInherits"><NormalFont style="StyleA" inherits="StyleB"/></Button>
        </Ui>"#,
    );
    script
        .run(
            r#"
        assert(StyleButton:GetNormalFontObject() == StyleA)
        assert(StyleButton:GetHighlightFontObject() == StyleB)
        assert(StyleButton:GetDisabledFontObject() == StyleC)
        assert(StyleGone:GetNormalFontObject() == nil)
        assert(StyleInherits:GetNormalFontObject() ~= StyleA)
    "#,
        )
        .unwrap();
}

/// A region's handler that does not compile takes the place of its template's, as a frame's does.
#[test]
fn a_regions_broken_handler_replaces_its_templates() {
    let script = extended();
    let doc = benilla_ui::framexml::parse(
        r#"<Ui>
          <Texture name="HeardArt" virtual="true">
            <Scripts><OnShow>heard = (heard or 0) + 1</OnShow></Scripts>
          </Texture>
          <Frame name="BrokenArt" parent="UIParent"><Layers><Layer>
            <Texture parentKey="Kept" inherits="HeardArt"/>
            <Texture parentKey="Lost" inherits="HeardArt">
              <Scripts><OnShow>this is not Lua</OnShow></Scripts>
            </Texture>
          </Layer></Layers></Frame>
        </Ui>"#,
    )
    .unwrap();
    benilla_ui::loader::load(&script, &doc, &|_| None);
    script
        .run(
            r#"
        heard = 0
        BrokenArt.Kept:Hide() BrokenArt.Kept:Show()
        assert(heard == 1 and BrokenArt.Kept:GetScript("OnShow"))
        BrokenArt.Lost:Hide() BrokenArt.Lost:Show()
        assert(heard == 1 and BrokenArt.Lost:GetScript("OnShow") == nil)
        BrokenArt.Lost:HookScript("OnShow", function() hooked = (hooked or 0) + 1 end)
        BrokenArt.Lost:Hide() BrokenArt.Lost:Show()
        assert(hooked == 1 and BrokenArt.Lost:GetScript("OnShow"))
    "#,
        )
        .unwrap();
}

/// A region's node by node: the element's own `file` over its template's `atlas`, both keys, mixins
/// and key values, an angle's leading number, and an alpha cut to a byte.
#[test]
fn a_regions_attributes_load_node_by_node() {
    let mut script = extended();
    script
        .run(
            r#"
        NodeMixin = { mixed = true, SetText = function() wrong = true end }
        CreateFont("NodeFont"):SetFont("Fonts\\FRIZQT__.TTF", 12)
    "#,
        )
        .unwrap();
    load(
        &script,
        r#"<Ui>
          <Texture name="NodeAtlas" virtual="true" atlas="checkmark-minimal" parentKey="T1"/>
          <FontString name="NodeString" virtual="true" mixin="NodeMixin" degrees="90" wordwrap="false">
            <KeyValues><KeyValue key="size" value="4" type="number"/></KeyValues>
          </FontString>
          <Frame name="NodeFrame" parent="UIParent">
            <Size><AbsDimension x="64" y="64"/></Size>
            <Anchors><Anchor point="CENTER"/></Anchors>
            <Layers><Layer level="ARTWORK">
              <Texture file="Own" inherits="NodeAtlas" parentKey="T2" rotation="45deg" alpha="0.5"/>
              <Texture parentKey="Tinted" atlas="checkmark-minimal"><Color r="1" g="0" b="0" a="0.25"/></Texture>
              <Texture parentKey="TintedAlpha" alpha="0.5" atlas="checkmark-minimal"><Color r="0" g="1" b="0" a="0.25"/></Texture>
              <Texture parentKey="Untinted" atlas="no-such-atlas"><Color r="0" g="1" b="0"/></Texture>
              <Texture parentKey="Dial"><RadialProgressBar barFillPercent="0.25" startOffset="2" feather="" reverse="true"/></Texture>
              <FontString inherits="NodeString" font="NodeFont" text="words" parentKey="S1" radians="1.5"/>
              <FontString inherits="NodeString" parentKey="S2" alpha="nan"/>
            </Layer></Layers>
          </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        local function near(a, b) return math.abs(a - b) < 0.005 end
        assert(NodeFrame.T1 == NodeFrame.T2 and NodeFrame.T1 ~= nil)
        assert(NodeFrame.T1:GetTexture() == "Own" and NodeFrame.T1:GetAtlas() == nil)
        assert(near(NodeFrame.T1:GetRotation(), math.pi / 4))
        assert(near(NodeFrame.T1:GetAlpha(), 127 / 255))
        local dial = NodeFrame.Dial
        assert(dial:GetRadialProgressBarPercent() == 0.25 and dial:GetRadialProgressBarStartOffset() == 1)
        assert(dial:GetRadialProgressBarFeather() == 0 and dial:GetRadialProgressBarReverse() == true)
        local r, g, b, a = NodeFrame.Tinted:GetVertexColor()
        assert(near(r, 1) and near(g, 0) and near(b, 0) and near(a, 0.25), a)
        r, g, b, a = NodeFrame.TintedAlpha:GetVertexColor()
        assert(near(r, 0) and near(g, 1) and near(b, 0) and near(a, 0.5), a)
        r, g, b = NodeFrame.Untinted:GetVertexColor()
        assert(near(r, 1) and near(g, 1) and near(b, 1))
        local s = NodeFrame.S1
        assert(s.mixed and s.size == 4 and s:GetText() == "words" and not wrong)
        assert(near(s:GetRotation(), 1.5) and s:CanWordWrap() == nil)
        assert(near(NodeFrame.S2:GetRotation(), math.pi / 2) and NodeFrame.S2:GetAlpha() == 0)
    "#,
        )
        .unwrap();
    script.tick(0.01);
    assert!(script.extract().iter().any(|quad| matches!(
        &quad.content,
        QuadContent::Texture { path: Some(path), .. } if path == "Own"
    )));
}

/// A node names the wrap of one axis and leaves the other as the node before it set it.
#[test]
fn a_node_leaves_the_wrap_it_does_not_name() {
    let mut script = extended();
    load(
        &script,
        r#"<Ui>
          <Texture name="WrapAcross" virtual="true" hWrapMode="REPEAT"/>
          <Frame name="WrapFrame" parent="UIParent">
            <Size><AbsDimension x="64" y="64"/></Size>
            <Anchors><Anchor point="CENTER"/></Anchors>
            <Layers><Layer level="ARTWORK">
              <Texture file="Down" setAllPoints="true" inherits="WrapAcross" vWrapMode="CLAMP"/>
              <Texture file="None" setAllPoints="true" inherits="WrapAcross" hWrapMode="CLAMP"/>
            </Layer></Layers>
          </Frame>
        </Ui>"#,
    );
    script.tick(0.01);
    let wraps = |file: &str| {
        script
            .extract()
            .into_iter()
            .find_map(|quad| match quad.content {
                QuadContent::Texture {
                    path: Some(path),
                    wrap,
                    ..
                } if path == file => Some(wrap),
                _ => None,
            })
    };
    assert_eq!(wraps("Down"), Some(true));
    assert_eq!(wraps("None"), Some(false));
}

/// A button's label is a font string as any other: keys, mixin and `OnLoad`.
#[test]
fn a_buttons_label_takes_a_font_strings_attributes() {
    let script = extended();
    script
        .run("LabelMixin = { Hello = function(self) labelled = self end }; CreateFont('LabelFont'):SetFont('Fonts\\\\FRIZQT__.TTF', 12)")
        .unwrap();
    load(
        &script,
        r#"<Ui>
          <Button name="LabelButton" text="Press">
            <ButtonText parentKey="Label" mixin="LabelMixin" inherits="LabelFont" wordwrap="false">
              <Scripts><OnLoad method="Hello"/></Scripts>
            </ButtonText>
            <NormalTexture parentKey="Up" file="Up" mask="Round"/>
          </Button>
        </Ui>"#,
    );
    script
        .run(
            r#"
        assert(LabelButton.Label == LabelButton:GetFontString() and labelled == LabelButton.Label)
        assert(LabelButton.Label:GetText() == "Press" and LabelButton.Label:CanWordWrap() == nil)
        assert(LabelButton.Up == LabelButton:GetNormalTexture())
    "#,
        )
        .unwrap();
}

/// A region's `OnLoad` runs as its nodes are in, ahead of the anchors one without any is given, so an
/// anchor it sets is the only one.
#[test]
fn a_regions_on_load_may_anchor_it() {
    let script = extended();
    script.run("loads = {}").unwrap();
    load(
        &script,
        r#"<Ui>
          <Texture name="LoadTemplate" virtual="true">
            <Scripts><OnLoad>table.insert(loads, "template")</OnLoad></Scripts>
          </Texture>
          <Frame name="LoadFrame" parent="UIParent">
            <Layers><Layer>
              <Texture name="LoadTexture" inherits="LoadTemplate">
                <Scripts>
                  <OnLoad>
                    table.insert(loads, self:GetNumPoints())
                    self:SetPoint("LEFT", LoadFrame)
                  </OnLoad>
                </Scripts>
              </Texture>
              <Texture name="LoadPlain" inherits="LoadTemplate"/>
            </Layer></Layers>
          </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        assert(loads[1] == 0 and loads[2] == "template" and table.getn(loads) == 2)
        assert(LoadTexture:GetNumPoints() == 1 and LoadPlain:GetNumPoints() == 2)
    "#,
        )
        .unwrap();
}

/// A script's region loads its template as an XML's does: `CreateTexture` and `CreateFontString`
/// run the template through the region's own load.
#[test]
fn a_region_made_of_a_template_takes_the_templates_further_attributes() {
    let script = extended();
    script
        .run("MadeMixin = { mixed = true }; loads = {}")
        .unwrap();
    load(
        &script,
        r#"<Ui>
          <Texture name="MadeArt" virtual="true" atlas="checkmark-minimal" mixin="MadeMixin"
              parentKey="Mark" parentArray="Marks" rotation="90deg">
            <KeyValues><KeyValue key="rank" value="3" type="number"/></KeyValues>
            <Scripts>
              <OnLoad>table.insert(loads, self.rank .. " " .. self:GetNumPoints())</OnLoad>
            </Scripts>
          </Texture>
          <FontString name="MadeLabel" virtual="true" mixin="MadeMixin" text="words"
              wordwrap="false" parentKey="Label"/>
        </Ui>"#,
    );
    script
        .run(
            r#"
        local f = CreateFrame("Frame", nil, UIParent)
        local t = f:CreateTexture("MadeMark", "ARTWORK", "MadeArt")
        assert(f.Mark == t and f.Marks[1] == t and t.mixed and t.rank == 3)
        assert(t:GetAtlas() == "checkmark-minimal" and t:GetNumPoints() == 2)
        assert(math.abs(t:GetRotation() - math.pi / 2) < 0.001)
        assert(table.getn(loads) == 1 and loads[1] == "3 0", loads[1])
        local s = f:CreateFontString(nil, "ARTWORK", "MadeLabel")
        assert(f.Label == s and s.mixed and s:GetText() == "words" and s:CanWordWrap() == nil)
    "#,
        )
        .unwrap();
}

/// The loader calls the engine's own methods, past a mixin's of the same name.
#[test]
fn a_mixins_methods_are_not_the_loaders() {
    let script = extended();
    script
        .run(
            r#"
        ShadowMixin = {}
        for _, name in ipairs({ "SetText", "SetScript", "GetScript", "HasScript", "SetWidth", "Hide",
            "SetAttributeNoHandler", "SetScale", "RegisterForClicks" }) do
          ShadowMixin[name] = function() shadowed = name end
        end
    "#,
        )
        .unwrap();
    load(
        &script,
        r#"<Ui>
          <Button name="ShadowButton" mixin="ShadowMixin" text="Buy" hidden="true" scale="2" registerForClicks="AnyDown">
            <Size><AbsDimension x="30" y="10"/></Size>
            <Attributes><Attribute name="a" value="b"/></Attributes>
            <Scripts><OnShow>shown = true</OnShow></Scripts>
          </Button>
        </Ui>"#,
    );
    script
        .run(
            r#"
        assert(shadowed == nil, shadowed)
        assert(ShadowButton:GetText() == "Buy" and not ShadowButton:IsShown())
        assert(ShadowButton:GetScale() == 2 and ShadowButton:GetAttribute("a") == "b")
        ShadowButton:Show()
        assert(shown)
    "#,
        )
        .unwrap();
}
