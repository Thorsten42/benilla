//! ClassicAPI's `<Animations>` and the animation templates (`animation/Xml.cpp`): what each
//! attribute sets, `inherits`, the order of the scripts, and the templates the three Create
//! functions name.

use benilla_ui::script::UiScript;

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script
}

fn load(script: &UiScript, xml: &str) {
    let doc = benilla_ui::framexml::parse(xml).expect("parses");
    let report = benilla_ui::loader::load(script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "load: {:?}", report.errors);
}

fn warnings(script: &mut UiScript) -> Vec<String> {
    script.take_warnings()
}

#[test]
fn a_frames_groups_load_with_their_animations() {
    let mut script = extended();
    script.run("Order = {}").unwrap();
    load(
        &script,
        r#"<Ui>
        <Frame name="Meter">
          <Frames>
            <Frame name="$parentBar" parentKey="ScrollBar"/>
          </Frames>
          <Animations>
            <AnimationGroup parentKey="Emphasize" parentArray="Groups" setToFinalAlpha="true">
              <Alpha childKey="ScrollBar" duration="0.25" order="1" fromAlpha="0.3" toAlpha="1"/>
              <Scale parentKey="Grow" target="$parentBar" startDelay="-1" endDelay="0.5"
                     duration="1" order="2" fromScaleX="0.5" toScaleX="2" smoothing="in_out">
                <Origin point="topleft"><Offset x="3" y="4"/></Origin>
                <KeyValues><KeyValue key="Weight" value="7" type="number"/></KeyValues>
                <Scripts><OnLoad>tinsert(Order, "scale")</OnLoad></Scripts>
              </Scale>
              <Scripts>
                <OnLoad>tinsert(Order, "group"); Seen = self:GetDuration()</OnLoad>
              </Scripts>
            </AnimationGroup>
            <AnimationGroup name="$parentSpin" looping="REPEAT">
              <Rotation degrees="180" duration="2"/>
              <TextureCoordTranslation offsetU="0.5"/>
              <Unknown/>
            </AnimationGroup>
            <Alpha/>
          </Animations>
          <Scripts><OnLoad>tinsert(Order, "frame"); Loaded = this.Emphasize ~= nil</OnLoad></Scripts>
        </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        local group = Meter.Emphasize
        assert(Loaded, "the groups are there at the frame's OnLoad")
        assert(Meter.Groups[1] == group and getn(Meter.Groups) == 1)
        assert(table.concat(Order, ",") == "scale,group,frame", table.concat(Order, ","))
        assert(group:IsSetToFinalAlpha())
        -- 0.25 for the first order, 1 + 0.5 for the second, known when the group's OnLoad runs.
        assert(group:GetDuration() == 1.75 and Seen == 1.75, tostring(Seen))
        local fade, grow = group:GetAnimations()
        assert(fade:GetObjectType() == "Alpha" and fade:GetOrder() == 1)
        assert(fade:GetFromAlpha() == 76 / 255 and fade:GetToAlpha() == 1)
        assert(fade:GetTarget() == MeterBar, "childKey names the frame's child")
        assert(grow == group.Grow and grow.Weight == 7)
        assert(grow:GetTarget() == MeterBar, "target names a global")
        assert(grow:GetStartDelay() == 0 and grow:GetEndDelay() == 0.5)
        assert(grow:GetSmoothing() == "IN_OUT")
        local x, y = grow:GetScaleFrom()
        assert(x == 0.5 and y == 1)
        x, y = grow:GetScaleTo()
        assert(x == 2 and y == 1)
        local point, ox, oy = grow:GetOrigin()
        assert(point == "TOPLEFT" and ox == 3 and oy == 4)
        assert(MeterSpin:GetLooping() == "REPEAT")
        local turn, slide, other = MeterSpin:GetAnimations()
        assert(abs(turn:GetDegrees() - 180) < 0.001 and other == nil)
        assert(slide:GetObjectType() == "TextureCoordTranslation", slide:GetObjectType())
        assert(slide:GetOffset() == 0.5)
        assert(getn({ Meter:GetAnimationGroups() }) == 2)
        group:Play()
        assert(group:IsPlaying())
    "#,
        )
        .unwrap();
    assert_eq!(warnings(&mut script), Vec::<String>::new());
}

#[test]
fn a_template_loads_its_groups_first_and_regions_have_them_too() {
    let mut script = extended();
    script
        .run("Pulse = { Hide = function(self) self.hides = (self.hides or 0) + 1 end }")
        .unwrap();
    load(
        &script,
        r#"<Ui>
        <AnimationGroup name="PulseTemplate" mixin="Pulse" looping="BOUNCE" virtual="true">
          <Scripts><OnLoad method="Hide"/><OnPlay function="NoSuchFunction"/></Scripts>
          <Alpha parentKey="Fade" fromAlpha="1" toAlpha="0" duration="1"/>
        </AnimationGroup>
        <Texture name="GlowTemplate" virtual="true">
          <Animations><AnimationGroup parentKey="First"/></Animations>
        </Texture>
        <Frame name="BoxTemplate" virtual="true">
          <Animations><AnimationGroup parentKey="Base"/></Animations>
        </Frame>
        <Frame name="Box" inherits="BoxTemplate">
          <Layers><Layer>
            <Texture name="BoxGlow" inherits="GlowTemplate">
              <Animations>
                <AnimationGroup parentKey="Second" inherits="PulseTemplate" looping="NONE"/>
              </Animations>
            </Texture>
            <FontString name="BoxText">
              <Animations><AnimationGroup parentKey="Only" inherits="Missing"/></Animations>
            </FontString>
          </Layer></Layers>
          <Animations><AnimationGroup parentKey="Own"/></Animations>
        </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        local first, second = Box:GetAnimationGroups()
        assert(first == Box.Base and second == Box.Own)
        first, second = BoxGlow:GetAnimationGroups()
        assert(first == BoxGlow.First and second == BoxGlow.Second)
        assert(second.hides == 1, "the template's OnLoad ran once, off its mixin")
        assert(second:GetLooping() == "NONE", "the node's own value over its template's")
        assert(second:GetScript("OnPlay") == nil)
        assert(second.Fade:GetTarget() == BoxGlow and second:GetDuration() == 1)
        assert(BoxText.Only:GetObjectType() == "AnimationGroup")
        -- CreateFrame's templates load the same way.
        local made = CreateFrame("Frame", nil, UIParent, "BoxTemplate")
        assert(made.Base and made.Base ~= Box.Base)
    "#,
        )
        .unwrap();
    assert_eq!(
        warnings(&mut script),
        ["Couldn't find inherited node: Missing"]
    );
}

#[test]
fn the_create_functions_load_a_template() {
    let mut script = extended();
    load(
        &script,
        r#"<Ui>
        <AnimationGroup name="GroupTemplate" virtual="true">
          <Translation name="$parentMove" offsetX="10" duration="2" order="3"/>
          <Scripts><OnLoad>self.loaded = true</OnLoad></Scripts>
        </AnimationGroup>
        <Alpha name="FadeTemplate" fromAlpha="2" duration="0.5" order="4" virtual="true">
          <Scripts><OnLoad>self.order = self:GetOrder()</OnLoad></Scripts>
        </Alpha>
        <Path name="PathTemplate" curve="smooth" virtual="true">
          <ControlPoints>
            <ControlPoint parentKey="A" offsetX="1" offsetY="2"/>
            <ControlPoint inherits="PointTemplate"/>
          </ControlPoints>
        </Path>
        <ControlPoint name="PointTemplate" offsetX="5" virtual="true"/>
        </Ui>"#,
    );
    script
        .run(
            r#"
        local frame = CreateFrame("Frame", "Host")
        local ok, err = pcall(frame.CreateAnimationGroup, frame, nil, "Nope")
        assert(not ok and strfind(err, "Host:CreateAnimationGroup%(%): Couldn't find inherited node \"Nope\""), err)
        assert(frame:GetAnimationGroups() == nil, "a missing template makes nothing")
        local group = frame:CreateAnimationGroup("Moves", "GroupTemplate")
        assert(group.loaded and group:GetDuration() == 2)
        assert(MovesMove:GetOffset() == 10 and MovesMove:GetOrder() == 3)

        local fade = group:CreateAnimation("Alpha", nil, "FadeTemplate")
        assert(fade.order == 4 and fade:GetFromAlpha() == 1)
        assert(group:GetDuration() == 2.5, "it joined its order's list: " .. group:GetDuration())
        ok, err = pcall(group.CreateAnimation, group, "Alpha", nil, "Nope")
        assert(not ok and strfind(err, "Moves:CreateAnimation%(%): Couldn't find inherited node"), err)

        local path = group:CreateAnimation("Path", nil, "PathTemplate")
        assert(path:GetCurveType() == "SMOOTH")
        local a, b = path:GetControlPoints()
        assert(a == path.A and a:GetOrder() == 0 and b:GetOrder() == 1)
        local x, y = a:GetOffset()
        assert(x == 1 and y == 2)
        -- The element gives no offset of its own, which is 0, over its template's.
        assert(b:GetOffset() == 0)
        local point = path:CreateControlPoint(nil, "PointTemplate")
        assert(point:GetOffset() == 5 and point:GetOrder() == 2)
        ok, err = pcall(path.CreateControlPoint, path, nil, "Nope")
        assert(not ok and strfind(err, "Couldn't find inherited node"), err)
    "#,
        )
        .unwrap();
    // A script's load has no status to report to.
    assert_eq!(warnings(&mut script), Vec::<String>::new());
}

#[test]
fn a_value_out_of_range_is_reported_and_brought_in() {
    let mut script = extended();
    load(
        &script,
        r#"<Ui>
        <AnimationGroup name="Loop" inherits="Loop" virtual="true"/>
        <Frame name="Odd">
          <Animations>
            <AnimationGroup name="OddGroup" looping="FOREVER">
              <Alpha name="OddAlpha" toAlpha="1.5" order="120" smoothing="SOFT"/>
              <Scale name="OddScale" scaleX="0"/>
              <FlipBook name="OddBook" flipBookRows="0" flipBookColumns="0x4"/>
              <Path name="OddPath" curve="ROUND"><ControlPoints><Point/></ControlPoints></Path>
            </AnimationGroup>
            <AnimationGroup inherits="Loop"/>
          </Animations>
        </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        assert(OddAlpha:GetToAlpha() == 1 and OddAlpha:GetOrder() == 99)
        local x, y = OddScale:GetScale()
        assert(x == 0.001 and y == 1)
        assert(OddBook:GetFlipBookRows() == 0 and OddBook:GetFlipBookColumns() == 4)
        assert(OddGroup:GetLooping() == "NONE" and OddPath:GetCurveType() == "NONE")
    "#,
        )
        .unwrap();
    assert_eq!(
        warnings(&mut script),
        [
            "AnimationGroup OddGroup: Invalid looping value: FOREVER",
            "OddAlpha: Invalid smoothing value: SOFT",
            "OddAlpha: Invalid order value: 120. Order must be between 1 and 100.",
            "OddAlpha: Invalid toAlpha value: 1.500000. Value must be between 0 and 1, inclusive.",
            "OddScale: Invalid scaleX value: 0. Value must be at least 0.001.",
            "OddBook: Invalid flipBookRows value: 0. Value must be greater than 0.",
            "Path OddPath: Invalid curve value: ROUND",
            "Path OddPath: Error loading Origin element",
        ]
    );
}
