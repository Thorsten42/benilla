//! The engine half the ClassicAPI DLL's own Lua addon (`!!!ClassicAPI`) builds on, and the
//! FrameXML it reads: each behaviour as that addon or pfUI uses it.

use benilla_ui::script::{ScriptValue, UiScript};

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

#[test]
fn a_regions_relative_key_finds_a_frame_nested_in_the_same_load() {
    let script = extended();
    load(
        &script,
        r#"<Ui>
          <Frame name="KeyedOuter">
            <Size x="100" y="20"/>
            <Frames>
              <Frame parentKey="Arrow">
                <Size x="16" y="16"/>
                <Anchors><Anchor point="RIGHT" x="-2"/></Anchors>
              </Frame>
            </Frames>
            <Layers>
              <Layer level="OVERLAY">
                <FontString name="KeyedText" parentKey="Text" inherits="GameFontWhite">
                  <Anchors>
                    <Anchor point="LEFT" x="2"/>
                    <Anchor point="RIGHT" relativeKey="$parent.Arrow" relativePoint="LEFT" x="-4"/>
                  </Anchors>
                </FontString>
              </Layer>
            </Layers>
          </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        local text = KeyedOuter.Text
        assert(text:GetNumPoints() == 2)
        for i = 1, 2 do
          local point, relative, relativePoint = text:GetPoint(i)
          if point == "RIGHT" then
            assert(relative == KeyedOuter.Arrow and relativePoint == "LEFT")
          else
            assert(point == "LEFT" and relative == KeyedOuter and relativePoint == "LEFT")
          end
        end
    "#,
        )
        .unwrap();
}

#[test]
fn an_anchored_unscaled_size_reads_in_the_units_of_its_edges_at_any_scale() {
    let script = extended();
    script
        .run(
            r#"
        local near = function(a, b) return math.abs(a - b) < 0.01 end
        local f = CreateFrame("Frame")
        f:SetScale(0.5)
        f:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 10, -10)
        f:SetPoint("BOTTOMRIGHT", UIParent, "TOPLEFT", 110, -60)
        assert(near(f:GetUnscaledWidth(), f:GetRight() - f:GetLeft()), f:GetUnscaledWidth())
        assert(near(f:GetUnscaledHeight(), f:GetTop() - f:GetBottom()), f:GetUnscaledHeight())
        local w, h = f:GetUnscaledSize()
        assert(near(w, f:GetUnscaledWidth()) and near(h, f:GetUnscaledHeight()))
        -- ClassicAPI 1.20: GetWidth/GetHeight keep 1.12's scaled read.
        assert(near(f:GetHeight(), (f:GetTop() - f:GetBottom()) * f:GetEffectiveScale()), f:GetHeight())
        assert(f:GetWidth(true) == 0 and f:GetHeight(true) == 0 and f:GetUnscaledHeight(true) == 0)
        local t = f:CreateTexture()
        t:SetAllPoints()
        assert(near(t:GetUnscaledHeight(), t:GetTop() - t:GetBottom()), t:GetUnscaledHeight())
        assert(t:GetHeight(true) == 0 and t:GetUnscaledHeight(true) == 0)
        f:SetHeight(40)
        assert(near(f:GetHeight(true), 40) and near(f:GetHeight(), 40) and near(f:GetUnscaledHeight(), 40))
    "#,
        )
        .unwrap();
}

#[test]
fn strsplit_splits_on_any_separator_character_and_caps_the_pieces() {
    let script = extended();
    script
        .run(
            r#"
        local a, b, c = strsplit(",", "a,b,c")
        assert(a == "a" and b == "b" and c == "c")
        local x, y = strsplit(",", "a,b,c,d", 2)
        assert(x == "a" and y == "b,c,d")
        local p, q, r = strsplit(" -", "a b-c")
        assert(p == "a" and q == "b" and r == "c")
        local e1, e2, e3 = strsplit(",", "a,,b")
        assert(e1 == "a" and e2 == "" and e3 == "b")
        assert(strsplit(",", "whole", 1) == "whole")
        local t = strsplittable(":", "hello:world:banana")
        assert(table.getn(t) == 3 and t[3] == "banana")
        assert(string.split == strsplit)
    "#,
        )
        .unwrap();
}

#[test]
fn securecall_reports_an_error_to_the_handler_and_goes_on() {
    let script = extended();
    script
        .run(
            r#"
        local reported = {}
        seterrorhandler(function(message) table.insert(reported, message) end)
        assert(securecall(math.max, 1, 9) == 9)
        assert(securecall(function() error("boom") end) == nil)
        assert(table.getn(reported) == 1)
        local seen = {}
        secureexecuterange({10, 20}, function(key, value, extra)
          if value == 10 then error("first fails") end
          seen[key] = value .. extra
        end, "x")
        assert(seen[2] == "20x" and table.getn(reported) == 2)
        assert(not pcall(securecallfunction, "notAFunction"))
    "#,
        )
        .unwrap();
}

#[test]
fn ui_colors_are_built_through_the_callers_create_color() {
    let script = extended();
    script
        .run(
            r#"
        local made = 0
        local create = CreateColor
        CreateColor = function(r, g, b, a) made = made + 1; return create(r, g, b, a) end
        local rows = C_UIColor.GetColors()
        assert(table.getn(rows) > 300 and made == table.getn(rows))
        local normal
        for _, row in ipairs(rows) do
          if row.baseTag == "NORMAL_FONT_COLOR" then normal = row.color end
        end
        assert(normal.r == 1 and math.abs(normal.g - 0.8235) < 0.001 and normal.b == 0)
        CreateColor = create
    "#,
        )
        .unwrap();
}

#[test]
fn the_color_code_reads_the_color_itself_after_the_addon_replaces_the_mixin() {
    let script = extended();
    // !!!ClassicAPI's ColorMixin asks the engine for its code: the two must not call each other.
    script
        .run(
            r#"
        ColorMixin = {}
        function ColorMixin:GenerateHexColor() return C_ColorUtil.GenerateTextColorCode(self) end
        local color = {r = 1, g = 0.2, b = 0, a = 1}
        assert(ColorMixin.GenerateHexColor(color) == "ffff3300")
    "#,
        )
        .unwrap();
}

#[test]
fn the_classicapi_table_keeps_the_engine_functions_an_addon_replaces() {
    let script = extended();
    script
        .run(
            r#"
        assert(ClassicAPI.strsplit == strsplit and ClassicAPI.C_CVar.GetCVarBool == C_CVar.GetCVarBool)
        local engine = IsModifiedClick
        IsModifiedClick = function() return "addon" end
        assert(ClassicAPI.IsModifiedClick == engine)
    "#,
        )
        .unwrap();
}

#[test]
fn an_unknown_cvar_reads_nil_and_a_known_one_reads_as_a_boolean() {
    let script = extended();
    script.register_cvars([("benillaFlag", "1"), ("benillaOff", "0")]);
    script
        .run(
            r#"
        assert(GetCVar("noSuchCVar") == nil)
        assert(C_CVar.GetCVarBool("noSuchCVar") == nil)
        assert(C_CVar.GetCVarBool("benillaFlag") == true and C_CVar.GetCVarBool("benillaOff") == false)
        assert(C_CVar.DoesCVarExist("benillaFlag") and not C_CVar.DoesCVarExist("noSuchCVar"))
    "#,
        )
        .unwrap();
}

#[test]
fn modified_clicks_have_the_documented_actions_and_defaults() {
    let script = extended();
    script
        .run(
            r#"
        assert(GetModifiedClick("SELFCAST") == "ALT" and GetModifiedClick("CHATLINK") == "SHIFT-BUTTON1")
        assert(GetNumModifiedClickActions() == 19 and GetModifiedClick("MOUSEOVERCAST") == "NONE")
        SetModifiedClick("SELFCAST", "ctrl")
        assert(GetModifiedClick("SELFCAST") == "CTRL")
        assert(not pcall(SetModifiedClick, "NOSUCHACTION", "ALT"))
        assert(IsModifiedClick("SELFCAST") == nil)
    "#,
        )
        .unwrap();
}

#[test]
fn class_names_fill_a_table_the_addon_rebuilds_the_global_with() {
    let script = extended();
    super::install_class_names(&script, [("WARRIOR", "Warrior"), ("MAGE", "Mage")]).unwrap();
    script
        .run(
            r#"
        LOCALIZED_CLASS_NAMES_MALE = {}
        FillLocalizedClassList(LOCALIZED_CLASS_NAMES_MALE, false)
        assert(LOCALIZED_CLASS_NAMES_MALE.MAGE == "Mage")
        local keep = {OTHER = 1}
        assert(FillLocalizedClassList(keep, true) == keep and keep.WARRIOR == "Warrior" and keep.OTHER == 1)
    "#,
        )
        .unwrap();
}

#[test]
fn parent_keys_mixins_and_key_values_reach_the_object_before_its_onload() {
    let script = extended();
    script
        .run("UIParent = CreateFrame('Frame', 'UIParent')")
        .unwrap();
    script
        .run(
            r#"
        TestMixin = {}
        function TestMixin:OnLoad()
          loaded = {self.Child ~= nil, self.Child.Art ~= nil, self.label, self.size, self.flag}
        end
    "#,
        )
        .unwrap();
    load(
        &script,
        r#"<Ui>
          <Frame name="TestBase" mixin="TestMixin" virtual="true">
            <KeyValues>
              <KeyValue key="label" value="text"/>
              <KeyValue key="size" value="12" type="number"/>
              <KeyValue key="flag" value="true" type="boolean"/>
            </KeyValues>
            <Frames>
              <Frame parentKey="Child">
                <Layers><Layer><Texture parentKey="Art"/></Layer></Layers>
              </Frame>
            </Frames>
            <Scripts><OnLoad method="OnLoad"/></Scripts>
          </Frame>
          <Frame name="TestFrame" inherits="TestBase" parent="UIParent"/>
        </Ui>"#,
    );
    script
        .run(
            r#"
        assert(loaded[1] and loaded[2] and loaded[3] == "text" and loaded[4] == 12 and loaded[5] == true)
        assert(TestFrame.Child:GetParent() == TestFrame)
    "#,
        )
        .unwrap();
}

#[test]
fn an_intrinsic_tag_runs_its_handlers_around_the_frames_own() {
    let script = extended();
    script
        .run("UIParent = CreateFrame('Frame', 'UIParent'); order = {}")
        .unwrap();
    script
        .run(
            r#"
        TestIntrinsicMixin = {}
        function TestIntrinsicMixin:OnLoad_Intrinsic() table.insert(order, "intrinsic load") end
        function TestIntrinsicMixin:OnShow_Intrinsic() table.insert(order, "intrinsic show") end
    "#,
        )
        .unwrap();
    load(
        &script,
        r#"<Ui>
          <Frame name="TestEventFrame" mixin="TestIntrinsicMixin" intrinsic="true">
            <Scripts>
              <OnLoad method="OnLoad_Intrinsic"/>
              <OnShow method="OnShow_Intrinsic" intrinsicOrder="postcall"/>
            </Scripts>
          </Frame>
          <TestEventFrame name="TestInstance" parent="UIParent" hidden="true">
            <Scripts>
              <OnLoad>table.insert(order, "own load")</OnLoad>
              <OnShow>table.insert(order, "own show")</OnShow>
            </Scripts>
          </TestEventFrame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        assert(TestInstance:GetObjectType() == "Frame" and _G.TestEventFrame == nil)
        TestInstance:Show()
        assert(table.concat(order, ",") == "intrinsic load,own load,own show,intrinsic show",
          table.concat(order, ","))
        local made = CreateFrame("TestEventFrame", nil, UIParent)
        assert(made.OnLoad_Intrinsic ~= nil)
    "#,
        )
        .unwrap();
}

#[test]
fn template_lists_apply_each_template_and_inherit_prepends_the_handler() {
    let script = extended();
    script
        .run("UIParent = CreateFrame('Frame', 'UIParent'); calls = {}")
        .unwrap();
    load(
        &script,
        r#"<Ui>
          <Frame name="TestA" virtual="true">
            <KeyValues><KeyValue key="a" value="1" type="number"/></KeyValues>
            <Scripts><OnShow>table.insert(calls, "A")</OnShow></Scripts>
          </Frame>
          <Frame name="TestB" virtual="true">
            <KeyValues><KeyValue key="b" value="2" type="number"/></KeyValues>
            <Scripts><OnShow inherit="prepend">table.insert(calls, "B")</OnShow></Scripts>
          </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        local f = CreateFrame("Frame", nil, UIParent, "TestA, TestB")
        assert(f.a == 1 and f.b == 2)
        calls = {}
        f:Hide(); f:Show()
        assert(table.concat(calls, ",") == "A,B", table.concat(calls, ","))
    "#,
        )
        .unwrap();
}

#[test]
fn a_relative_key_anchors_to_a_sibling_and_an_anchor_gives_its_own_offset() {
    let script = extended();
    script
        .run("UIParent = CreateFrame('Frame', 'UIParent')")
        .unwrap();
    load(
        &script,
        r#"<Ui>
          <Frame name="TestOuter" parent="UIParent">
            <Size x="100" y="100"/>
            <Anchors><Anchor point="CENTER"/></Anchors>
            <Frames>
              <Frame parentKey="First"><Size x="10"/></Frame>
              <Frame parentKey="Second">
                <Size x="10" y="10"/>
                <Anchors><Anchor point="TOP" relativeKey="$parent.First" relativePoint="BOTTOM" y="-5"/></Anchors>
              </Frame>
            </Frames>
          </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        local point, relative, relativePoint, x, y = TestOuter.Second:GetPoint(1)
        assert(relative == TestOuter.First and point == "TOP" and relativePoint == "BOTTOM")
        -- Offsets are kept in layout units.
        assert(x == 0 and math.abs(y + 5) < 0.001, tostring(x) .. "," .. tostring(y))
        assert(math.abs(TestOuter.First:GetWidth() - 10) < 0.001 and TestOuter.First:GetHeight() == 0,
          TestOuter.First:GetWidth() .. "x" .. TestOuter.First:GetHeight())
    "#,
        )
        .unwrap();
}

#[test]
fn an_atlas_points_a_texture_at_its_rectangle() {
    let script = extended();
    script
        .run(
            r#"
        C_Texture.RegisterAtlas("test-gem", "Interface\\Test\\sheet", 32, 16, 0, 0.25, 0.5, 1)
        local info = C_Texture.GetAtlasInfo("TEST-GEM")
        assert(info.filename == "Interface\\Test\\sheet" and info.width == 32 and info.rightTexCoord == 0.25)
        assert(C_Texture.GetAtlasExists("test-gem") and not C_Texture.GetAtlasExists("nope"))
        local t = CreateFrame("Frame"):CreateTexture()
        t:SetAtlas("test-gem", true)
        assert(t:GetAtlas() == "test-gem" and t:GetWidth() == 32 and t:GetHeight() == 16)
        t:SetAtlas("unknown")
        assert(t:GetAtlas() == "test-gem")
        t:SetTexture("Interface\\Other")
        assert(t:GetAtlas() == nil)
    "#,
        )
        .unwrap();
}

#[test]
fn a_cooldown_frame_is_the_indicator_model_with_the_modern_methods() {
    let script = extended();
    script
        .run("UIParent = CreateFrame('Frame', 'UIParent')")
        .unwrap();
    load(
        &script,
        r#"<Ui><Model name="CooldownFrameTemplate" setAllPoints="true" hidden="true" virtual="true"/></Ui>"#,
    );
    script
        .run(
            r#"
        local cd = CreateFrame("Cooldown", nil, UIParent, "CooldownFrameTemplate")
        assert(cd:IsObjectType("Model") and cd:IsObjectType("Cooldown"))
        assert(not cd:IsObjectType("Button"))
        cd:SetReverse(true); cd:SetDrawBling(false)
        assert(cd:GetReverse() and not cd:GetDrawBling() and cd:GetDrawSwipe())
        cd:SetCooldown(100, 10)
        assert(cd:IsShown() and select(2, cd:GetCooldownTimes()) == 10000)
        cd:Clear()
        assert(not cd:IsShown() and cd:GetCooldownTimes() == 0)
    "#,
        )
        .unwrap();
}

#[test]
fn a_cooldown_counts_down_in_retails_units_while_the_cvar_is_on() {
    let script = extended();
    script
        .run("UIParent = CreateFrame('Frame', 'UIParent')")
        .unwrap();
    load(
        &script,
        r#"<Ui><Model name="CooldownFrameTemplate" setAllPoints="true" hidden="true" virtual="true"/></Ui>"#,
    );
    script
        .run(
            r#"
        local cd = CreateFrame("Cooldown", nil, UIParent, "CooldownFrameTemplate")
        local function step() this = cd; cd:GetScript("OnUpdateModel")() end
        local function text() return cd.benillaCountdownText or "" end
        GetTime = function() return 102 end
        assert(GetCVar("countdownForCooldowns") == "0")
        cd:SetCooldown(100, 10)
        step()
        assert(text() == "" and cd.benillaCountdown == nil, text())
        SetCVar("countdownForCooldowns", "1")
        step()
        assert(text() == "8" and cd:GetCountdownFontString():GetText() == "8", text())
        cd:SetCooldown(100, 225)
        step()
        assert(text() == "4m", text())
        cd:SetCountdownAbbrevThreshold(300)
        step()
        assert(text() == "3:43", text())
        cd:SetCooldown(98.76, 7)
        cd:SetCountdownMillisecondsThreshold(5)
        step()
        assert(text() == "3.8", text())
        cd:SetHideCountdownNumbers(true)
        step()
        assert(text() == "", text())
        cd:SetHideCountdownNumbers(false)
        cd:SetCooldown(101, 1.5)
        step()
        assert(text() == "", "below the minimum: " .. text())
    "#,
        )
        .unwrap();
}

/// The indicator model is 36 units at model scale 1, so its flash is scaled to the frame's larger
/// side and fills a pfUI button of any size, as a ClassicAPI client's does.
#[test]
fn a_cooldowns_sweep_is_scaled_to_its_frame() {
    let script = extended();
    script
        .run("UIParent = CreateFrame('Frame', 'UIParent')")
        .unwrap();
    load(
        &script,
        r#"<Ui><Model name="CooldownFrameTemplate" setAllPoints="true" hidden="true" virtual="true"/></Ui>"#,
    );
    script
        .run(
            r#"
        local cd = CreateFrame("Cooldown", nil, UIParent, "CooldownFrameTemplate")
        local scale
        cd.SetModelScale = function(self, s) scale = s end
        cd.SetSequenceTime = function() end
        local function step() this = cd; cd:GetScript("OnUpdateModel")() end
        GetTime = function() return 102 end
        cd:SetWidth(54); cd:SetHeight(72)
        cd:SetCooldown(100, 10)
        step()
        assert(scale and math.abs(scale - 2) < 1e-4, tostring(scale))
        scale = nil
        step()
        assert(scale == nil, "an unchanged size sets nothing")
        cd:SetWidth(36); cd:SetHeight(36)
        step()
        assert(scale and math.abs(scale - 1) < 1e-4, tostring(scale))
    "#,
        )
        .unwrap();
}

/// The swipe covers what is left, clockwise from twelve, or with Reverse what has passed, as a
/// ClassicAPI client's does; the model is held clear meanwhile, and a pause holds it all.
#[test]
fn a_cooldowns_flags_steer_its_sweep() {
    let script = extended();
    script
        .run("UIParent = CreateFrame('Frame', 'UIParent')")
        .unwrap();
    load(
        &script,
        r#"<Ui><Model name="CooldownFrameTemplate" setAllPoints="true" hidden="true" virtual="true"/></Ui>"#,
    );
    script
        .run(
            r#"
        local cd = CreateFrame("Cooldown", nil, UIParent, "CooldownFrameTemplate")
        local at
        cd.SetSequenceTime = function(self, sequence, ms) at = ms end
        local function step() this = cd; cd:GetScript("OnUpdateModel")() end
        local function shown()
          local s = ""
          for q = 1, 4 do
            local t = cd.benillaSwipe and cd.benillaSwipe[q]
            s = s .. ((t and t:IsShown()) and "1" or "0")
          end
          return s
        end
        local function full(q)
          local ulx = cd.benillaSwipe[q]:GetTexCoord()
          return ulx == .5
        end
        GetTime = function() return 102 end
        cd:SetCooldown(100, 10)
        step()
        assert(at == 999, "the model is held clear: " .. tostring(at))
        -- 20 % gone: the first quarter partly, the other three whole.
        assert(shown() == "1111", shown())
        assert(not full(1) and full(2) and full(3) and full(4))
        cd:SetReverse(true)
        step()
        -- Reverse: only the 20 % that has passed, inside the first quarter.
        assert(shown() == "1000", shown())
        assert(not full(1))
        -- Its corner on the hand's dark side reads deep in the veil, the centre on the edge.
        local ulx, _, llx = cd.benillaSwipe[1]:GetTexCoord()
        assert(ulx > 1 and math.abs(llx) < 1e-6, ulx .. " " .. llx)
        cd:SetPaused(true); at = nil
        step()
        assert(at == nil)
        cd:SetPaused(false)
        cd:SetDrawSwipe(false)
        step()
        assert(shown() == "0000" and cd:GetAlpha() == 1, shown())
        cd:SetDrawBling(false)
        cd:SetCooldown(80, 10)
        step()
        assert(not cd:IsShown())
    "#,
        )
        .unwrap();
}

#[test]
fn an_alpha_animation_fades_its_parent_and_reports_the_finish() {
    let mut script = extended();
    script
        .run(
            r#"
        frame = CreateFrame("Frame")
        frame:SetAlpha(1)
        group = frame:CreateAnimationGroup()
        local fade = group:CreateAnimation("Alpha")
        fade:SetChange(-1)
        fade:SetDuration(1)
        finished = 0
        group:SetScript("OnFinished", function() finished = finished + 1 end)
        group:Play()
        assert(group:IsPlaying())
    "#,
        )
        .unwrap();
    script.tick(0.5);
    script
        .run("assert(math.abs(frame:GetAlpha() - 0.5) < 0.01, frame:GetAlpha())")
        .unwrap();
    script.tick(0.6);
    // The target's own alpha comes back at the end, as it does without SetToFinalAlpha.
    script
        .run("assert(finished == 1 and not group:IsPlaying() and frame:GetAlpha() == 1)")
        .unwrap();
}

#[test]
fn no_classicapi_file_is_skipped() {
    assert!(!super::skipped_file(
        "!!!classicapi",
        "Util/TradeSkillLink.lua"
    ));
    assert!(!super::skipped_file(
        "!!!ClassicAPI",
        "Util\\SlashCommandsRegistry.lua"
    ));
    assert!(!super::skipped_file("!!!ClassicAPI", "Util\\Pools.lua"));
    assert!(!super::skipped_file(
        "pfUI",
        "Util\\SlashCommandsRegistry.lua"
    ));
}

#[test]
fn the_version_is_the_classicapi_addons_once_it_has_loaded() {
    let mut script = extended();
    script.run("assert(CLASSIC_API_VERSION == 11510)").unwrap();
    script.fire_event(
        "ADDON_LOADED",
        vec![benilla_ui::script::ScriptValue::Str("SomeAddon".into())],
    );
    script.run("assert(CLASSIC_API_VERSION == 11510)").unwrap();
    script.fire_event(
        "ADDON_LOADED",
        vec![benilla_ui::script::ScriptValue::Str("!!!ClassicAPI".into())],
    );
    script
        .run(
            "assert(CLASSIC_API_VERSION == 12403 and BenillaClassicAPICompatibility.apiVersion == '1.24.3'
               and BenillaClassicAPICompatibility.fullClassicAPI == false)",
        )
        .unwrap();
}

#[test]
fn scale_and_path_animations_move_their_target_and_give_it_back() {
    let mut script = extended();
    script
        .run(
            r#"
        parent = CreateFrame("Frame")
        frame = CreateFrame("Frame", nil, parent)
        frame:SetWidth(10); frame:SetHeight(20)
        frame:SetPoint("CENTER", parent, "CENTER", 0, 0)
        group = frame:CreateAnimationGroup()
        local zoom = group:CreateAnimation("Scale")
        zoom:SetScale(2, 2); zoom:SetDuration(1)
        local path = group:CreateAnimation("Path")
        local p1 = path:CreateControlPoint(); p1:SetOffset(10, 0)
        local p2 = path:CreateControlPoint(); p2:SetOffset(10, 10)
        path:SetDuration(1)
        group:Play()
    "#,
        )
        .unwrap();
    script.tick(0.5);
    script
        .run(
            r#"
        assert(math.abs(frame:GetWidth() - 15) < 0.01 and math.abs(frame:GetHeight() - 30) < 0.01,
          frame:GetWidth() .. "x" .. frame:GetHeight())
        local _, _, _, x, y = frame:GetPoint(1)
        assert(math.abs(x - 10) < 0.01 and math.abs(y) < 0.01, x .. "," .. y)
    "#,
        )
        .unwrap();
    script.tick(0.6);
    script
        .run(
            r#"
        assert(not group:IsPlaying())
        assert(math.abs(frame:GetWidth() - 10) < 0.01 and math.abs(frame:GetHeight() - 20) < 0.01)
        local _, _, _, x, y = frame:GetPoint(1)
        assert(math.abs(x) < 0.01 and math.abs(y) < 0.01)
    "#,
        )
        .unwrap();
}

#[test]
fn swing_ranges_answer_and_raise_for_the_enabled_types() {
    let script = extended();
    script
        .run(
            r#"
        changes = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("PLAYER_SWING_RANGE_UPDATE")
        f:SetScript("OnEvent", function() table.insert(changes, arg1 .. ":" .. tostring(arg2) .. ":" .. tostring(arg3)) end)
        C_SwingTimer.EnableRangeCheck(Enum.PlayerSwingType.MainHand, true)
        assert(C_SwingTimer.IsTargetWithinSwingRange(0) == nil)
    "#,
        )
        .unwrap();
    super::swing_range::set(script.lua(), [Some(false), None, Some(true)]);
    super::swing_range::set(script.lua(), [Some(true), None, Some(false)]);
    script
        .run(
            r#"
        assert(C_SwingTimer.IsTargetWithinSwingRange(0) == true)
        assert(C_SwingTimer.IsTargetWithinSwingRange(1) == nil)
        assert(C_SwingTimer.IsTargetWithinSwingRange(2) == false)
        -- Only the enabled main hand raises: unknown to out of range, then in range.
        assert(table.concat(changes, ",") == "0:nil:1,0:1:1", table.concat(changes, ","))
    "#,
        )
        .unwrap();
}

#[test]
fn paper_doll_slots_and_inventory_types_answer_by_number() {
    let script = extended();
    script
        .run(
            r#"
        GetInventorySlotInfo = function(name) if name == "RangedSlot" then return 18, "ranged.blp" end end
        local id, tex, relic, name = C_PaperDollInfo.GetInventorySlotInfoForInvSlot(18)
        assert(id == 18 and tex == "ranged.blp" and relic == true and name == "RangedSlot")
        assert(C_PaperDollInfo.GetInventorySlotInfoForInvSlot(40) == nil)
        assert(not pcall(C_PaperDollInfo.GetInventorySlotInfoForInvSlot, "x"))
        assert(type(C_Item.GetItemInventoryType) == "function")
    "#,
        )
        .unwrap();
}

#[test]
fn the_addons_scroll_and_dropdown_atlases_are_built_in() {
    let script = extended();
    script
        .run(
            r#"
        for _, name in ipairs({"UI-ClassicScrollBar-EndCap-Top", "UI-ClassicScrollBar-Center",
            "UI-ClassicScrollBar-EndCap-Bottom", "_UI-ScrollBar-Center",
            "UI-ScrollBar-ClassicScrollUpButton-Highlight", "common-dropdown-c-button-open",
            "common-dropdown-c-bg"}) do
          assert(C_Texture.GetAtlasExists(name), name)
        end
        local top = C_Texture.GetAtlasInfo("UI-ClassicScrollBar-EndCap-Top")
        assert(top.filename == "Interface\\PaperDollInfoFrame\\UI-Character-ScrollBar" and top.width == 31)
        assert(C_Texture.GetAtlasInfo("UI-ClassicScrollBar-Center").tilesVertically)
    "#,
        )
        .unwrap();
}

fn combat_event(
    subevent: &'static str,
    source: u64,
    flags: u32,
    amount: i64,
) -> super::combat_log::Event {
    use benilla_ui::script::ScriptValue;
    super::combat_log::Event {
        subevent,
        source: Some(super::combat_log::Unit {
            guid: source,
            name: Some("Me".into()),
            flags,
            raid_flags: 0,
        }),
        dest: None,
        spell: Some((133, Some("Fireball".into()))),
        values: vec![
            ScriptValue::Int(133),
            ScriptValue::Str("Fireball".into()),
            ScriptValue::Int(4),
            ScriptValue::Int(amount),
        ],
        dest_health: None,
    }
}

#[test]
fn the_combat_log_raises_its_events_with_the_values_and_filters_the_second() {
    let script = extended();
    script
        .run(
            r#"
        seen = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("COMBAT_LOG_EVENT_UNFILTERED")
        f:RegisterEvent("COMBAT_LOG_EVENT")
        f:SetScript("OnEvent", function()
          local ts, sub, hide, sguid, sname, sflags, sraid, dguid, dname, dflags, draid, id, name, school, amount =
            CombatLogGetCurrentEventInfo()
          table.insert(seen, event .. ":" .. sub .. ":" .. tostring(sname) .. ":" .. tostring(dname) .. ":" ..
            tostring(dflags == COMBATLOG_OBJECT_NONE) .. ":" .. name .. ":" .. amount .. ":" .. tostring(arg2 == sub))
        end)
        CombatLogAddFilter("SPELL_DAMAGE", COMBATLOG_FILTER_MINE)
        assert(not pcall(CombatLogAddFilter, nil, COMBATLOG_OBJECT_AFFILIATION_MINE))
    "#,
        )
        .unwrap();
    let mine = 0x1 | 0x10 | 0x100 | 0x400;
    let theirs = 0x8 | 0x40 | 0x200 | 0x800;
    super::combat_log::record(script.lua(), combat_event("SPELL_DAMAGE", 1, mine, 100));
    super::combat_log::record(script.lua(), combat_event("SPELL_DAMAGE", 2, theirs, 50));
    script
        .run(
            r#"
        assert(table.getn(seen) == 3, table.concat(seen, " | "))
        assert(seen[1] == "COMBAT_LOG_EVENT_UNFILTERED:SPELL_DAMAGE:Me:nil:true:Fireball:100:true", seen[1])
        assert(seen[2] == "COMBAT_LOG_EVENT:SPELL_DAMAGE:Me:nil:true:Fireball:100:true", seen[2])
        assert(string.find(seen[3], "^COMBAT_LOG_EVENT_UNFILTERED:.*:50:"))
        assert(CombatLogGetCurrentEventInfo() == nil)
        -- The kept entries: the filter counts one, both without it.
        assert(CombatLogGetNumEntries() == 1 and CombatLogGetNumEntries(true) == 2)
        assert(CombatLogSetCurrentEntry(1) == 1)
        local _, sub, _, _, _, _, _, _, _, _, _, _, _, _, amount = CombatLogGetCurrentEntry()
        assert(sub == "SPELL_DAMAGE" and amount == 100)
        assert(CombatLogSetCurrentEntry(0, true) == 1)
        assert(select(15, CombatLogGetCurrentEntry()) == 50)
        assert(CombatLogAdvanceEntry(-1, true) == 1 and select(15, CombatLogGetCurrentEntry()) == 100)
        assert(CombatLog_Object_IsA(COMBATLOG_FILTER_ME, COMBATLOG_FILTER_MINE) == 1)
        assert(CombatLog_Object_IsA(COMBATLOG_OBJECT_NONE, COMBATLOG_FILTER_MINE) == nil)
        CombatLogClearEntries()
        assert(CombatLogGetNumEntries(true) == 0)
    "#,
        )
        .unwrap();
}

#[test]
fn an_incoming_resurrection_raises_once_per_token_and_only_on_a_change() {
    let script = extended();
    script
        .run(
            r#"
        seen = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("INCOMING_RESURRECT_CHANGED")
        f:SetScript("OnEvent", function() table.insert(seen, arg1) end)
        assert(UnitHasIncomingResurrection("nosuchunit") == false)
    "#,
        )
        .unwrap();
    let lua = script.lua();
    super::resurrect::set(lua, 7, true, &["target", "party1"]);
    super::resurrect::set(lua, 7, true, &["target", "party1"]);
    super::resurrect::set(lua, 7, false, &["target"]);
    script
        .run(
            r#"assert(table.concat(seen, ",") == "target,party1,target", table.concat(seen, ","))"#,
        )
        .unwrap();
}

#[test]
fn a_school_lockout_reads_as_a_school_interrupt() {
    let script = extended();
    super::school_lockout(script.lua(), 4, 4.0);
    script
        .run(
            r#"
        local mask, remaining = C_LossOfControl.GetSchoolLockout()
        assert(mask == 4 and remaining > 3.9, tostring(mask) .. " " .. tostring(remaining))
        assert(C_LossOfControl.GetSchoolLockout(2) == 0)
        assert(C_LossOfControl.GetSchoolLockout(4) == 4)
    "#,
        )
        .unwrap();
}

#[test]
fn an_addons_memory_is_what_the_heap_grew_while_it_loaded() {
    let script = extended();
    {
        let _scope = benilla_ui::script::pfui_host::addon_scope(script.lua(), "Big").unwrap();
        script
            .run("BigData = {} for i = 1, 20000 do BigData[i] = 'entry ' .. i end")
            .unwrap();
    }
    script
        .run(
            r#"
        UpdateAddOnMemoryUsage()
        assert(GetAddOnMemoryUsage("Big") > 100, GetAddOnMemoryUsage("Big"))
        assert(GetAddOnMemoryUsage("NeverLoaded") == 0)
    "#,
        )
        .unwrap();
}

#[test]
fn a_registered_atlas_reaches_the_text_escapes() {
    let script = extended();
    let (_, before) =
        benilla_ui::script::pfui_host::inline_texture::atlases_since(script.lua(), 0).unwrap();
    assert!(before.contains_key("ui-classicscrollbar-center"));
    script
        .run(r#"C_Texture.RegisterAtlas("Test-Gem", "Interface\\Test\\sheet", 32, 16, 0, 0.25, 0.5, 1)"#)
        .unwrap();
    let (_, atlases) =
        benilla_ui::script::pfui_host::inline_texture::atlases_since(script.lua(), 0).unwrap();
    let gem = &atlases["test-gem"];
    assert_eq!(gem.file, "Interface\\Test\\sheet");
    assert_eq!((gem.width, gem.coords), (32.0, [0.0, 0.25, 0.5, 1.0]));
}

#[test]
fn a_units_selection_type_follows_classicapis_ladder() {
    let script = extended();
    // The unit functions stand in for each case; the ladder is what is tested.
    script
        .run(
            r#"
        local unit
        UnitExists = function() return unit ~= nil end
        UnitIsVisible = function() return unit ~= nil end
        UnitPlayerControlled = function() return unit.controlled end
        UnitIsDead = function() return unit.dead end
        UnitReaction = function() return unit.reaction end
        UnitCanAttack = function(a, b)
          if a == "player" then return unit.weAttack end
          return unit.theyAttack
        end
        UnitIsPVP = function() return unit.pvp end
        UnitIsUnit = function() return false end
        UnitInParty = function() return unit.party end
        UnitInRaid = function() return nil end
        local function check(case, expected, extended)
          unit = case
          local got = UnitSelectionType("target", extended)
          assert(got == expected, tostring(got) .. " for " .. tostring(expected))
        end
        check(nil, 4) check(nil, 5, true)
        check({reaction = 1}, 0) check({reaction = 3}, 1) check({reaction = 4}, 2) check({reaction = 6}, 3)
        check({reaction = 6, dead = 1}, 9, true)
        check({controlled = 1, weAttack = 1, theyAttack = 1}, 0)
        check({controlled = 1, theyAttack = 1}, 4)
        check({controlled = 1, weAttack = 1}, 2)
        check({controlled = 1, pvp = 1}, 3) check({controlled = 1}, 4) check({controlled = 1}, 5, true)
        check({controlled = 1, party = 1, pvp = 1}, 7, true)
        UnitName = function() return "Pal" end
        GetNumFriends = function() return 1 end
        GetFriendInfo = function() return "Pal" end
        check({controlled = 1}, 8, true) check({controlled = 1}, 4)
        unit = {controlled = 1}
        local r, g, b, a = UnitSelectionColor("target", true)
        assert(math.abs(r - 83 / 255) < 1e-6 and g == 200 / 255 and b == 1 and a == 1)
        unit = {reaction = 1}
        r, g, b, a = UnitSelectionColor("target")
        assert(r == 1 and g == 0 and b == 0 and a == 1)
        assert(not pcall(UnitSelectionColor))
    "#,
        )
        .unwrap();
}

#[test]
fn the_reputation_headers_expand_and_collapse_at_once() {
    let script = extended();
    script
        .run(
            r#"
        local headers = {[1] = true, [3] = true}
        local collapsed = {[1] = true}
        GetNumFactions = function() return 4 end
        GetFactionInfo = function(i) return "F", "", 0, 0, 0, 0, nil, nil, headers[i], collapsed[i] end
        ExpandFactionHeader = function(i) collapsed[i] = nil end
        CollapseFactionHeader = function(i) collapsed[i] = true end
        ExpandAllFactionHeaders()
        assert(not collapsed[1] and not collapsed[3])
        CollapseAllFactionHeaders()
        assert(collapsed[1] and collapsed[3] and not collapsed[2])
        local name, kind, difficulty = GetInstanceInfo()
        assert(kind == "none" and difficulty == 1)
        GetSpellInfo = function(spell)
          if spell == 133 then return "Fireball", "Rank 1", nil, 0, false, 0, 1500, 0, 35, 133 end
        end
        local link, id = GetSpellLink(133)
        assert(link == "|cff71d5ff|Hspell:133:0|h[Fireball]|h|r" and id == 133, link)
        assert(GetSpellLink(0) == nil)
        local group = CreateFrame("Frame"):CreateAnimationGroup()
        group:SetIgnoreFramerateThrottle(true)
        assert(group:IsIgnoringFramerateThrottle())
    "#,
        )
        .unwrap();
}

#[test]
fn a_casts_unit_target_is_named_while_the_cast_runs() {
    use benilla_ui::script::pfui_host::{casts, units};
    use benilla_ui::script::{UnitGuids, UnitState};
    let mut script = extended();
    crate::spell::Catalog(Default::default())
        .install(script.lua())
        .unwrap();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: 7,
        ..Default::default()
    });
    let healer = UnitState {
        guid: 9,
        exists: true,
        has_object: true,
        name: Some("Healbot".into()),
        ..Default::default()
    };
    units::set_unit_states(script.lua(), [(9, healer, 0)]);
    let cast = casts::Cast {
        spell_id: 2054,
        name: "Heal".into(),
        rank: String::new(),
        icon: None,
        start_ms: 0.0,
        end_ms: 3000.0,
        tradeskill: false,
        cast_guid: "Cast-7-1".into(),
        delay_ms: 0,
        channel: false,
        silenceable: false,
    };
    casts::set_casts(script.lua(), [(7, cast)]);
    casts::set_cast_targets(script.lua(), [(7, 9)]);
    script
        .run(r#"assert(UnitSpellTargetName("target") == "Healbot") assert(UnitSpellTargetName("player") == nil)"#)
        .unwrap();
    casts::set_casts(script.lua(), []);
    script
        .run(r#"assert(UnitSpellTargetName("target") == nil)"#)
        .unwrap();
}

/// ClassicAPI 1.20's name completion over this session's whispers: the most recent first, the
/// text before the cursor starting the name and the text after it later in the name.
#[test]
fn autocomplete_matches_whispered_names_most_recent_first() {
    let mut script = extended();
    for (event, who) in [
        ("CHAT_MSG_WHISPER", "Johnson"),
        ("CHAT_MSG_WHISPER_INFORM", "Jonas"),
        ("CHAT_MSG_WHISPER", "Mira"),
    ] {
        script.fire_event(
            event,
            vec![ScriptValue::Str("hi".into()), ScriptValue::Str(who.into())],
        );
    }
    script.tick(0.0);
    script
        .run(
            r#"
      local r = C_AutoComplete.GetAutoCompleteResults("jo", 0, 0, false, 0, 0)
      assert(table.getn(r) == 2 and r[1].name == "Jonas" and r[2].name == "Johnson", table.getn(r))
      assert(r[1].priority == Enum.AutoCompletePriority.Interacted and r[1].bnetID == 0)
      local mid = C_AutoComplete.GetAutoCompleteResults("Jhn", 0, 1, false, 0, 0)
      assert(table.getn(mid) == 1 and mid[1].name == "Johnson")
      assert(table.getn(C_AutoComplete.GetAutoCompleteResults("mira", 0, 0, false, 0, 0)) == 0)
      assert(table.getn(C_AutoComplete.GetAutoCompleteResults("mira", 0, 0, true, 0, 0)) == 1)
      local online = C_AutoComplete.GetAutoCompleteResults("", 1, 0, true, Enum.AutoCompleteEntryFlag.Online, 0)
      assert(table.getn(online) == 1 and online[1].name == "Mira")
      assert(table.getn(C_AutoComplete.GetAutoCompleteResults("", 0, 0, true, Enum.AutoCompleteEntryFlag.InGuild, 0)) == 0)
      assert(C_AutoComplete.IsRecognizedName("JOHNSON") and not C_AutoComplete.IsRecognizedName("Nobody"))
      assert(C_AutoComplete.GetAutoCompletePresenceID("Mira") == nil)
    "#,
        )
        .unwrap();
}

/// ClassicAPI 1.20's base-library additions: the stack heights an error handler reads, and the
/// reference's examples for the rest.
#[test]
fn baselib_additions_follow_the_reference() {
    let mut script = extended();
    script.set_screen_size(1024.0, 768.0);
    script
        .run(
            r#"
      local function depth() return GetCallstackHeight() end
      local outer = GetCallstackHeight()
      assert(depth() == outer + 1, depth() .. " " .. outer)
      local function where() local text = debugstack(1, 1, 0); return text end
      assert(string.find(where(), "in function `where'", 1, true), where())
      assert(string.find(debugstack(), "in main chunk", 1, true))
      handler = function(message)
        seen = message
        local height = GetErrorCallstackHeight()
        stackFromError = debugstack(GetCallstackHeight() - height + 1, 1, 0)
        -- The error level of an `error` call is that native, which has no locals; its caller's
        -- are one further out.
        atError = debuglocals(GetCallstackHeight() - height + 1)
        locals = debuglocals(GetCallstackHeight() - height + 2)
        skipped = debuglocals(GetCallstackHeight() - height + 2, true)
      end
      seterrorhandler(handler)
      assert(geterrorhandler() == handler)
      local f = CreateFrame("Frame")
      f:RegisterEvent("PLAYER_ALIVE")
      f:SetScript("OnEvent", function()
        local function failing() local hp, who, row = 42, "Kel", { size = 3 } local cb = function() end error("boom") end
        failing()
      end)
    "#,
        )
        .unwrap();
    script.fire_event("PLAYER_ALIVE", vec![]);
    let stack = script.eval::<String>("return stackFromError").unwrap();
    assert!(
        script
            .eval::<String>("return seen")
            .unwrap()
            .contains("boom"),
        "the addon's handler heard the error"
    );
    assert!(
        stack.starts_with("[C]: in function `error'"),
        "the error height names the failing code: {stack}"
    );
    script
        .run(
            r#"
      assert(atError == "", atError)
      assert(string.find(locals, 'hp = 42\nwho = "Kel"\nrow = <table> {\n size = 3\n}', 1, true), locals)
      assert(string.find(locals, 'cb = <function> defined [string "(chunk)"]:', 1, true), locals)
      assert(not string.find(skipped, "cb =", 1, true) and string.find(skipped, "hp = 42", 1, true), skipped)
      assert(debuglocals() == nil and GetErrorCallstackHeight() == nil)
      local proxy = newproxy(true)
      assert(type(proxy) == "userdata" and type(getmetatable(proxy)) == "table")
      getmetatable(proxy).__index = function(_, k) return k .. "!" end
      local twin = newproxy(proxy)
      assert(getmetatable(twin) == getmetatable(proxy) and twin.x == "x!")
      assert(getmetatable(newproxy()) == nil and getmetatable(newproxy(false)) == nil)
      assert(not pcall(newproxy, {}) and not pcall(newproxy, newproxy()))
      SetErrorCallstackHeight(4); assert(GetErrorCallstackHeight() == 4); SetErrorCallstackHeight(nil)
      local a, b, c, d, e = scrub(1, "a", true, {}, print)
      assert(a == 1 and b == "a" and c == true and d == nil and e == nil)
      assert(difftime(10, 4) == 6 and difftime(5) == 5)
      local t = { "a", "b", "c", "d", "e" }
      local x, y, z = table.removemulti(t, 2, 3)
      assert(x == "b" and y == "c" and z == "d" and table.getn(t) == 2 and t[2] == "e")
      assert(table.removemulti({}) == nil and not pcall(table.removemulti, { 1 }, 2, 3))
      local p, q, r = string.byte("ABC", 1, -1)
      assert(p == 65 and q == 66 and r == 67 and string.byte("ABC") == 65)
      local m, n2 = strbyte("ABC", -2, -1)
      assert(m == 66 and n2 == 67 and string.byte("ABC", 4) == nil)
      assert(string.gsub("$name the $class", "%$(%w+)", { name = "Bob", class = "Druid" }) == "Bob the Druid")
      assert(gsub("$name and $unknown", "%$(%w+)", { name = "Bob" }) == "Bob and $unknown")
      assert(string.gsub("aXb", "X", { X = "-" }) == "a-b")
      assert(not pcall(string.gsub, "a", "a", { a = {} }))
    "#,
        )
        .unwrap();
}

/// ClassicAPI 1.20's derived events: an enabled slot's range fires on enable and on change, a
/// usable change carries its list of slots, and a reactive spell glows each rank in the book.
#[test]
fn derived_events_fire_on_change_with_their_payloads() {
    let mut script = extended();
    script
        .run(
            r#"
      UnitGUID = function(u) if u == "player" then return "0x1" end end
      ranges, usables, glows = {}, {}, {}
      rangeAnswer = 1
      IsActionInRange = function(slot) return rangeAnswer end
      HasAction = function(slot) return slot == 5 end
      usableAnswer = 1
      IsUsableAction = function(slot) return usableAnswer, nil end
      GetSpellName = function(i) if i <= 2 then return "Overpower" end end
      GetSpellInfo = function(i, book)
        if book == "spell" then return "Overpower", nil, nil, nil, nil, nil, nil, nil, nil, 7383 + i end
      end
      C_Spell = C_Spell or {}
      C_Spell.IsSpellUsable = function() return spellUsable end
      local f = CreateFrame("Frame")
      for _, e in ipairs({ "ACTION_RANGE_CHECK_UPDATE", "ACTION_USABLE_CHANGED",
          "SPELL_ACTIVATION_OVERLAY_GLOW_SHOW", "SPELL_ACTIVATION_OVERLAY_GLOW_HIDE" }) do f:RegisterEvent(e) end
      f:SetScript("OnEvent", function()
        if event == "ACTION_RANGE_CHECK_UPDATE" then table.insert(ranges, { arg1, arg2, arg3 })
        elseif event == "ACTION_USABLE_CHANGED" then table.insert(usables, arg1)
        else table.insert(glows, { event, arg1, IsSpellOverlayed(arg1) }) end
      end)
      C_ActionBar.EnableActionRangeCheck(5, true)
    "#,
        )
        .unwrap();
    script.tick(0.01);
    script.tick(0.01);
    script.run("rangeAnswer = 0").unwrap();
    script.tick(0.01);
    script.run("rangeAnswer = nil").unwrap();
    script.tick(0.01);
    script.fire_event("PLAYER_ENTERING_WORLD", vec![]);
    script.run("usableAnswer = nil").unwrap();
    script.fire_event("ACTIONBAR_UPDATE_USABLE", vec![]);
    script.fire_event(
        "COMBAT_TEXT_UPDATE",
        vec![
            ScriptValue::Str("SPELL_ACTIVE".into()),
            ScriptValue::Str("Overpower".into()),
        ],
    );
    script.run("spellUsable = false").unwrap();
    script.fire_event("SPELL_UPDATE_USABLE", vec![]);
    script
        .run(
            r#"
      assert(table.getn(ranges) == 3, table.getn(ranges))
      assert(ranges[1][1] == 5 and ranges[1][2] == true and ranges[1][3] == true, "on enable")
      assert(ranges[2][2] == false and ranges[2][3] == true, "out of range")
      assert(ranges[3][3] == false, "no range check")
      assert(table.getn(usables) == 1 and usables[1][1].slot == 5 and usables[1][1].usable == false)
      assert(table.getn(glows) == 4, table.getn(glows))
      assert(glows[1][1] == "SPELL_ACTIVATION_OVERLAY_GLOW_SHOW" and glows[1][2] == 7384 and glows[1][3])
      assert(glows[2][2] == 7385 and glows[4][1] == "SPELL_ACTIVATION_OVERLAY_GLOW_HIDE" and not glows[4][3])
      assert(not IsSpellOverlayed(7384) and C_SpellActivationOverlay.IsSpellOverlayed == IsSpellOverlayed)
    "#,
        )
        .unwrap();
}

/// ClassicAPI's notInterruptible: a known interrupt stops a silenceable
/// cast until the caster wears an immunity that blocks it, a hostile immunity blocks only with the
/// both-polarities attribute, a cast nothing can stop reads uninterruptible, and the target's
/// changes during a cast fire UNIT_SPELLCAST_(NOT_)INTERRUPTIBLE.
#[test]
fn not_interruptible_follows_known_interrupts_and_the_casters_immunities() {
    use benilla_ui::script::pfui_host::{
        auras::{self, Aura},
        casts,
        interrupts::{self, Immunity, Stopper},
        units,
    };
    use benilla_ui::script::{AuraState, UnitGuids, UnitState};
    let mut script = extended();
    crate::spell::Catalog(Default::default())
        .install(script.lua())
        .unwrap();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: 7,
        ..Default::default()
    });
    let caster = UnitState {
        guid: 7,
        exists: true,
        has_object: true,
        name: Some("Caster".into()),
        ..Default::default()
    };
    units::set_unit_states(script.lua(), [(7, caster, 0)]);
    let cast = |silenceable| casts::Cast {
        spell_id: 2054,
        name: "Heal".into(),
        rank: String::new(),
        icon: None,
        start_ms: 0.0,
        end_ms: 3000.0,
        tradeskill: false,
        cast_guid: "Cast-7-1".into(),
        delay_ms: 0,
        channel: false,
        silenceable,
    };
    let immune = |aura, misc, helpful, both_polarities| Aura {
        slot: 0,
        crowd_control: false,
        source_guid: None,
        self_only: false,
        applies_aura: true,
        immunities: vec![Immunity {
            aura,
            misc,
            both_polarities,
        }],
        state: AuraState {
            spell_id: 642,
            name: Some("Shield".into()),
            helpful,
            ..Default::default()
        },
    };
    let read = |script: &mut UiScript| {
        script
            .eval::<Option<bool>>(r#"return (select(8, C_Spell.UnitCastingInfo("target")))"#)
            .unwrap()
    };
    script
        .run(
            r#"
      flips = {}
      local f = CreateFrame("Frame")
      f:RegisterEvent("UNIT_SPELLCAST_INTERRUPTIBLE")
      f:RegisterEvent("UNIT_SPELLCAST_NOT_INTERRUPTIBLE")
      f:SetScript("OnEvent", function() table.insert(flips, event .. ":" .. arg1) end)
    "#,
        )
        .unwrap();
    casts::set_casts(script.lua(), [(7, cast(true))]);
    // Without a known interrupt or silence the value is always false.
    assert_eq!(read(&mut script), Some(false));
    let kick = Stopper {
        silence: false,
        school_mask: 1,
        effect: 68,
        effect_mechanic: 26,
        ..Default::default()
    };
    interrupts::set_stoppers(script.lua(), vec![kick.clone()]);
    assert_eq!(read(&mut script), Some(false));
    script.tick(0.01);
    // A helpful physical immunity blocks a physical interrupt.
    auras::set_auras(script.lua(), 7, Some(vec![immune(39, 1, true, false)]));
    assert_eq!(read(&mut script), Some(true));
    script.tick(0.01);
    // A hostile one does not, unless it blocks both polarities (Banish).
    auras::set_auras(script.lua(), 7, Some(vec![immune(39, 127, false, false)]));
    assert_eq!(read(&mut script), Some(false));
    script.tick(0.01);
    auras::set_auras(script.lua(), 7, Some(vec![immune(39, 127, false, true)]));
    assert_eq!(read(&mut script), Some(true));
    // An arcane silence passes a physical immunity.
    let silence = Stopper {
        silence: true,
        school_mask: 64,
        effect: 6,
        effect_aura: 27,
        ..kick
    };
    interrupts::set_stoppers(script.lua(), vec![kick, silence]);
    auras::set_auras(script.lua(), 7, Some(vec![immune(39, 1, true, false)]));
    assert_eq!(read(&mut script), Some(false));
    // A cast whose PreventionType is not silence cannot be stopped.
    casts::set_casts(script.lua(), [(7, cast(false))]);
    assert_eq!(read(&mut script), Some(true));
    let flips = script
        .eval::<String>("return table.concat(flips, ',')")
        .unwrap();
    assert_eq!(
        flips,
        "UNIT_SPELLCAST_NOT_INTERRUPTIBLE:target,UNIT_SPELLCAST_INTERRUPTIBLE:target"
    );
}

/// ClassicAPI's tiling: a tiled axis repeats the image at its own size, so its coordinates are
/// the texture's size over the image's, following the size; the file loads repeating; turning
/// the axis off gives back 0 and 1.
#[test]
fn a_tiled_texture_repeats_its_image_at_its_own_size() {
    let mut script = extended();
    script.set_texture_size_probe(Box::new(|_| Some((32, 16))));
    script
        .run(
            r#"
      local f = CreateFrame("Frame")
      f:SetWidth(100) f:SetHeight(20)
      f:SetPoint("TOPLEFT", UIParent or WorldFrame, "TOPLEFT", 0, 0)
      t = f:CreateTexture(nil, "OVERLAY")
      t:SetTexture("Interface\\AddOns\\pfUI\\img\\stripes")
      t:SetAllPoints(f)
      t:SetHorizTile(true)
      assert(t:GetHorizTile() and not t:GetVertTile())
      frame = f
    "#,
        )
        .unwrap();
    script.tick(0.01);
    let coords = |script: &mut UiScript| {
        script
            .eval::<String>(
                r#"local a = { t:GetTexCoord() } return string.format("%.4g %.4g %.4g %.4g", a[1], a[5], a[2], a[4])"#,
            )
            .unwrap()
    };
    assert_eq!(coords(&mut script), "0 3.125 0 1");
    script
        .run("frame:SetWidth(64) t:SetVertTile(true)")
        .unwrap();
    script.tick(0.01);
    assert_eq!(coords(&mut script), "0 2 0 1.25");
    script.run("t:SetHorizTile(false)").unwrap();
    assert_eq!(coords(&mut script), "0 1 0 1.25");
}

/// ClassicAPI's status bars: the bar texture lays out as the filled part, so a region anchored
/// to `GetStatusBarTexture()` moves with the fill's edge, and an empty bar's texture spans 0 at
/// the start edge; a vertical bar fills from the bottom.
#[test]
fn a_region_anchored_to_the_bar_texture_follows_the_fill() {
    let mut script = extended();
    script
        .run(
            r#"
      bar = CreateFrame("StatusBar")
      bar:SetWidth(200) bar:SetHeight(20)
      bar:SetPoint("BOTTOMLEFT", UIParent or WorldFrame, "BOTTOMLEFT", 100, 50)
      bar:SetStatusBarTexture("Interface\\TargetingFrame\\UI-StatusBar")
      bar:SetMinMaxValues(0, 100)
      bar:SetValue(25)
      over = bar:CreateTexture(nil, "OVERLAY")
      over:SetAllPoints(bar:GetStatusBarTexture())
    "#,
        )
        .unwrap();
    let span = |script: &mut UiScript| {
        script.tick(0.01);
        script
            .eval::<String>(
                r#"return string.format("%.4g %.4g %.4g %.4g", over:GetLeft(), over:GetRight(), over:GetBottom(), over:GetTop())"#,
            )
            .unwrap()
    };
    assert_eq!(span(&mut script), "100 150 50 70");
    script.run("bar:SetValue(100)").unwrap();
    assert_eq!(span(&mut script), "100 300 50 70");
    script.run("bar:SetValue(0)").unwrap();
    assert_eq!(span(&mut script), "100 100 50 70");
    script
        .run(r#"bar:SetOrientation("VERTICAL") bar:SetValue(50)"#)
        .unwrap();
    assert_eq!(span(&mut script), "100 300 50 60");
}

/// ClassicAPI's bag sort, round by round against a server that swaps (merging stacks of one
/// item, as `Player::SwapItem` does): partial stacks combine first, then Hearthstone, weapons,
/// consumables, everything else, and junk from the last slot; a locked item stays put; a call
/// while a sort runs is ignored; the settings read and write their CVars.
#[test]
fn sort_bags_combines_stacks_orders_items_and_leaves_locked_ones() {
    use benilla_ui::script::pfui_host::items;
    use benilla_ui::script::{ContainerSlot, ContainerState, ItemTemplateView};
    let mut script = extended();
    let template = |name: &str, quality, class, inventory_type, stackable| ItemTemplateView {
        name: name.into(),
        quality,
        class,
        inventory_type,
        stackable,
        ..Default::default()
    };
    script.set_item_template(6948, template("Hearthstone", 1, 15, 0, 1));
    script.set_item_template(30, template("Sword", 2, 2, 13, 1));
    script.set_item_template(40, template("Bread", 1, 0, 0, 20));
    script.set_item_template(50, template("Broken Tooth", 0, 15, 0, 1));
    script.set_item_template(60, template("Stone", 1, 15, 0, 1));
    let slot = |guid: u64, item_id, count| ContainerSlot {
        guid: 0x4000_0000_0000_0000 | guid,
        item_id,
        count,
        ..Default::default()
    };
    let mut bag = ContainerState {
        num_slots: 8,
        ..Default::default()
    };
    // Junk first, bread split in two, a sword, the Hearthstone, a locked stone in slot 8.
    for (s, item) in [
        (1, slot(1, 50, 1)),
        (2, slot(2, 40, 5)),
        (4, slot(3, 30, 1)),
        (5, slot(4, 40, 7)),
        (6, slot(5, 6948, 1)),
        (8, slot(6, 60, 1)),
    ] {
        bag.slots.insert(s, item);
    }
    script.set_container(0, Some(bag.clone()));
    script.lock_item(0x4000_0000_0000_0006);
    script
        .run(
            r#"
      assert(C_Container.GetSortBagsRightToLeft() == false)
      C_Container.SetBackpackAutosortDisabled(false)
      C_Container.SortBags()
      C_Container.SortBags()
    "#,
        )
        .unwrap();
    let mut rounds = 0;
    loop {
        script.tick(0.05);
        let moves = items::take_bag_moves(script.lua());
        items::set_bag_busy(script.lua(), false);
        if moves.is_empty() {
            break;
        }
        rounds += 1;
        assert!(rounds < 20, "the sort settles");
        for mv in moves {
            assert_eq!((mv.src_bag, mv.dst_bag, mv.count), (0, 0, None));
            let src = bag.slots.remove(&mv.src_slot).expect("a source");
            match bag.slots.remove(&mv.dst_slot) {
                Some(mut dst) if dst.item_id == src.item_id && dst.item_id == 40 => {
                    dst.count += src.count;
                    bag.slots.insert(mv.dst_slot, dst);
                }
                Some(dst) => {
                    bag.slots.insert(mv.src_slot, dst);
                    bag.slots.insert(mv.dst_slot, src);
                }
                None => {
                    bag.slots.insert(mv.dst_slot, src);
                }
            }
        }
        script.set_container(0, Some(bag.clone()));
    }
    let layout: Vec<(u32, u32)> = (1..=8)
        .map(|s| bag.slots.get(&s).map_or((0, 0), |i| (i.item_id, i.count)))
        .collect();
    assert_eq!(
        layout,
        [
            (6948, 1),
            (30, 1),
            (40, 12),
            (0, 0),
            (0, 0),
            (0, 0),
            (50, 1),
            (60, 1)
        ],
        "Hearthstone, sword, the combined bread, junk at the last free slot, the locked stone kept"
    );
    script
        .run(
            r#"
      C_Container.SetSortBagsRightToLeft(true)
      assert(C_Container.GetSortBagsRightToLeft() and GetCVar("sortBagsRightToLeft") == "1")
      C_Container.SetBankAutosortDisabled(true)
      assert(C_Container.GetBankAutosortDisabled() and not C_Container.GetBackpackAutosortDisabled())
      C_Container.SortBankBags() -- the bank is closed: nothing
    "#,
        )
        .unwrap();
    script.tick(0.05);
    assert!(items::take_bag_moves(script.lua()).is_empty());
}

/// pfUI raises a target's engine plate by level and re-parents its overlay through nil to move
/// it; under ClassicAPI the overlay's subtree follows, so the health bar, set to level 4 under a
/// level-2 overlay, stays above the overlay's own glow. A plain 1.12 VM keeps the children's
/// levels, as the reference's SetParent does.
#[test]
fn set_parent_moves_the_subtree_under_classicapi() {
    let chunk = r#"
        local engine = CreateFrame("Button", nil, UIParent)
        local overlay = CreateFrame("Button", nil, engine)
        local health = CreateFrame("StatusBar", nil, overlay)
        health:SetFrameLevel(4)
        engine:SetFrameLevel(engine:GetFrameLevel() + 20)
        overlay:SetParent(nil)
        overlay:SetParent(engine)
        return engine:GetFrameLevel(), overlay:GetFrameLevel(), health:GetFrameLevel()
    "#;
    let script = extended();
    script
        .run("UIParent = CreateFrame('Frame', 'UIParent')")
        .unwrap();
    let (engine, overlay, health) = script.eval::<(i64, i64, i64)>(chunk).unwrap();
    assert_eq!(overlay, engine + 1);
    assert!(
        health > overlay,
        "the bar stays above the overlay: {health} <= {overlay}"
    );
    assert_eq!(health - overlay, 2, "the subtree keeps its layering");

    let plain = UiScript::new().unwrap();
    plain
        .run("UIParent = CreateFrame('Frame', 'UIParent')")
        .unwrap();
    let (_, overlay, health) = plain.eval::<(i64, i64, i64)>(chunk).unwrap();
    assert_eq!(health, 4, "1.12 keeps the child's level");
    assert!(health < overlay);
}

/// ClassicAPI's built-in atlas table (`texture/AtlasData.h`): a transposed row sets the eight-corner
/// coordinates with the sprite's top edge on the rect's left edge, a sliced row reports its
/// margins in `sliceData`, and the ids come back by name.
#[test]
fn built_in_atlases_transpose_and_report_their_slices() {
    let script = extended();
    script
        .run(
            r#"
        local tex = CreateFrame("Frame"):CreateTexture()
        tex:SetAtlas("UI-ScrollBar-EndCap-Left")
        local ulx, uly, llx, lly, urx, ury, lrx, lry = tex:GetTexCoord()
        assert(ulx == 0 and uly == 0 and llx == 0.484375 and lly == 0, "LL is the rect's top right")
        assert(urx == 0 and ury == 0.109375 and lrx == 0.484375 and lry == 0.109375)
        local info = C_Texture.GetAtlasInfo("ui-damagemeters-header-bar")
        assert(info.sliceData.marginLeft == 80 and info.sliceData.marginBottom == 22)
        assert(info.sliceData.sliceMode == 0 and info.atlasID == nil, "ids stay private")
        assert(C_Texture.GetAtlasID("ui-damagemeters-header-bar") == 3658)
        assert(C_Texture.GetAtlasElementID("ui-damagemeters-header-bar") == 32444)
        assert(C_Texture.GetAtlasInfo("UI-ScrollBar-EndCap-Left").sliceData == nil)
    "#,
        )
        .unwrap();
}

/// ClassicAPI binds `method=` once at load and skips a name that is no function
/// (`xml/ParentKey.cpp`): its WowStyle2IconButtonTemplate binds an OnShow its mixin lacks, and
/// showing such a button runs nothing and raises nothing; a method that exists still runs.
#[test]
fn a_script_method_the_frame_lacks_is_skipped() {
    let script = extended();
    script
        .run("ProbeSkipMixin = { OnHide = function(self) self.hid = true end }")
        .unwrap();
    let doc = benilla_ui::framexml::parse(
        r#"<Ui><Button name="ProbeSkipButton" mixin="ProbeSkipMixin" hidden="true">
            <Scripts><OnShow method="OnShow"/><OnHide method="OnHide"/></Scripts>
        </Button></Ui>"#,
    )
    .expect("parses");
    let report = benilla_ui::loader::load(&script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    script
        .run("ProbeSkipButton:Show(); ProbeSkipButton:Hide(); assert(ProbeSkipButton.hid)")
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// ClassicAPI's `UNIT_SPELLCAST_SENT` (`spell/CastEvents.cpp`, `OnSend`): the send mints the
/// castGUID and the target's token; the player's next cast of that spell takes it at its first
/// event, and its later events show it. Another spell's or another caster's
/// cast keeps its own GUID, and a send replaces an unclaimed one.
#[test]
fn a_send_mints_the_cast_guid_its_cast_then_shows() {
    use benilla_ui::script::{pfui_host::casts, UnitGuids};
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: 7,
        ..Default::default()
    });
    let cast = |spell_id, own: &str| casts::Cast {
        spell_id,
        name: "Fireball".into(),
        rank: "Rank 1".into(),
        icon: None,
        start_ms: 0.0,
        end_ms: 3000.0,
        tradeskill: false,
        cast_guid: own.into(),
        delay_ms: 0,
        channel: false,
        silenceable: false,
    };
    let args = casts::sent(
        script.lua(),
        133,
        Some(7),
        "Fireball".into(),
        "Rank 1".into(),
    );
    let ScriptValue::Str(minted) = args[2].clone() else {
        panic!("castGUID: {args:?}")
    };
    assert!(matches!(&args[0], ScriptValue::Str(u) if u == "player"));
    assert!(matches!(&args[1], ScriptValue::Str(t) if t == "target"));
    assert!(matches!(args[3], ScriptValue::Int(133)));
    script
        .run(
            r#"SEEN = {}
            local f = CreateFrame("Frame")
            f:RegisterEvent("UNIT_SPELLCAST_START")
            f:RegisterEvent("UNIT_SPELLCAST_STOP")
            f:SetScript("OnEvent", function() table.insert(SEEN, arg1 .. ":" .. arg2) end)"#,
        )
        .unwrap();
    casts::event(
        script.lua(),
        7,
        "UNIT_SPELLCAST_START",
        &cast(133, "Cast-7-1"),
    );
    casts::event(
        script.lua(),
        3,
        "UNIT_SPELLCAST_START",
        &cast(116, "Cast-3-1"),
    );
    casts::event(
        script.lua(),
        3,
        "UNIT_SPELLCAST_START",
        &cast(133, "Cast-3-2"),
    );
    casts::set_casts(script.lua(), [(3, cast(133, "Cast-3-2"))]);
    casts::event(
        script.lua(),
        3,
        "UNIT_SPELLCAST_STOP",
        &cast(133, "Cast-3-2"),
    );
    casts::event(
        script.lua(),
        3,
        "UNIT_SPELLCAST_START",
        &cast(133, "Cast-3-3"),
    );
    script
        .run(&format!(
            r#"local got = table.concat(SEEN, " ")
            assert(got == "target:Cast-7-1 player:Cast-3-1 player:{minted} player:{minted} player:Cast-3-3", got)"#
        ))
        .unwrap();
    let first = casts::sent(script.lua(), 133, None, String::new(), String::new());
    let second = casts::sent(script.lua(), 133, None, String::new(), String::new());
    assert!(matches!(&first[1], ScriptValue::Str(t) if t.is_empty()));
    assert_ne!(format!("{:?}", first[2]), format!("{:?}", second[2]));
}

/// ClassicAPI's local cast failures (`spell/CastEvents.cpp`, `SpellFailed_h`): CHARMED,
/// DONT_REPORT and SPELL_IN_PROGRESS are `UNIT_SPELLCAST_FAILED_QUIET`, any other reason
/// `UNIT_SPELLCAST_FAILED`, each with a castGUID of its own.
#[test]
fn a_local_refusal_is_failed_or_quiet_by_its_reason() {
    use benilla_ui::script::pfui_host::casts;
    let script = extended();
    for reason in [0x14, 0x17, 0x61] {
        assert!(casts::quiet_failure(reason));
    }
    assert!(!casts::quiet_failure(0x0c));
    let (quiet, args) = casts::refused(script.lua(), 133, 0x61, "Fireball".into(), "Rank 1".into());
    assert_eq!(quiet, "UNIT_SPELLCAST_FAILED_QUIET");
    assert!(matches!(&args[0], ScriptValue::Str(u) if u == "player"));
    assert!(matches!(&args[1], ScriptValue::Str(g) if g.starts_with("Cast-")));
    assert!(matches!(args[2], ScriptValue::Int(133)));
    let (failed, again) = casts::refused(script.lua(), 133, 0x0c, String::new(), String::new());
    assert_eq!(failed, "UNIT_SPELLCAST_FAILED");
    assert_ne!(format!("{:?}", args[1]), format!("{:?}", again[1]));
}

/// ClassicAPI's `InteractUnit` and `C_PlayerInteractionManager.InteractUnit`
/// (`unit/Interact.cpp`): a token's unit, or the nearest unit a name starts with, takes the world
/// right-click (`InteractWithObjectByClick`); "anyinteract" is the target while soft interact picks
/// nothing; "anyleftinteract" does nothing; a loose soft or any token fires
/// `PLAYER_SOFT_TARGET_INTERACTION`.
#[test]
fn interact_unit_clicks_the_unit_it_names() {
    use benilla_ui::script::nameplate::{PlateAction, PlateClick};
    use benilla_ui::script::{pfui_host::units, ScriptCall, UnitGuids, UnitReach, UnitState};
    use std::collections::HashMap;
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: 7,
        held: HashMap::from([(3, 0), (7, 0)]),
        ..Default::default()
    });
    let unit = |guid, name: &str| UnitState {
        guid,
        exists: true,
        has_object: true,
        name: Some(name.into()),
        ..Default::default()
    };
    units::set_unit_states(
        script.lua(),
        [
            (7, unit(7, "Bob"), 0),
            (9, unit(9, "Innkeeper Firebrew"), 0),
            (11, unit(11, "Innkeeper Allison"), 0),
        ],
    );
    script.set_unit_reach(HashMap::from([
        (
            9,
            UnitReach {
                dist_sq: 400.0,
                inspectable: false,
            },
        ),
        (
            11,
            UnitReach {
                dist_sq: 25.0,
                inspectable: false,
            },
        ),
    ]));
    let clicked = |script: &mut UiScript| -> Vec<u64> {
        script
            .take_script_calls()
            .into_iter()
            .filter_map(|call| match call {
                ScriptCall::PlateClick(PlateClick {
                    guid,
                    action: PlateAction::Interact,
                    scripted: true,
                    ..
                }) => Some(guid),
                _ => None,
            })
            .collect()
    };
    script
        .run(
            r#"SOFT = 0
        local f = CreateFrame("Frame")
        f:RegisterEvent("PLAYER_SOFT_TARGET_INTERACTION")
        f:SetScript("OnEvent", function() SOFT = SOFT + 1 end)
        assert(InteractUnit("target") == 1)
        assert(InteractUnit("party1") == nil)
        assert(InteractUnit("innkeeper") == 1)
        assert(InteractUnit("Innkeeper Firebrew", true) == 1)
        assert(InteractUnit("Innkeeper", true) == nil)
        assert(not pcall(InteractUnit))"#,
        )
        .unwrap();
    assert_eq!(clicked(&mut script), vec![7, 11, 9]);
    script
        .run(
            r#"assert(C_PlayerInteractionManager.InteractUnit("anyinteract") == true and SOFT == 1)
        assert(C_PlayerInteractionManager.InteractUnit("target", false, false) == true and SOFT == 1)
        assert(C_PlayerInteractionManager.InteractUnit("anyinteract", false, false) == true and SOFT == 1)
        assert(C_PlayerInteractionManager.InteractUnit("anyleftinteract") == false)
        assert(C_PlayerInteractionManager.InteractUnit("softinteract") == false)"#,
        )
        .unwrap();
    assert_eq!(clicked(&mut script), vec![7, 7, 7]);
}

/// ClassicAPI's `C_Loot` calls (`loot/`): a walk queues once and reads in progress until the host
/// ends it, mounted refuses it, the results read as ClassicAPI's tables, `LootUnit` is the
/// right-click on the corpse, and a bad GUID is the usage error.
#[test]
fn c_loot_queues_walks_and_reads_the_hosts_results() {
    use benilla_ui::script::nameplate::{PlateAction, PlateClick};
    use benilla_ui::script::pfui_host::area_loot::{self, LootRequest, ScannedCorpse};
    use benilla_ui::script::ScriptCall;
    let mut script = extended();
    area_loot::set_nearby(script.lua(), vec![0xF130_0000_0000_0007]);
    script
        .run(
            r#"local near = C_Loot.GetNearbyLootableUnits()
        assert(near[1].guid == "0xF130000000000007" and near[2] == nil)
        assert(C_Loot.IsScanInProgress() == false)
        assert(C_Loot.LootAllCorpses(3) == true and C_Loot.IsScanInProgress() == true)
        assert(C_Loot.ScanNearbyLoot() == false and C_Loot.LootAllCorpses() == false)
        assert(C_Loot.LootUnitItem("0xF130000000000007", 2589) == true)
        assert(not pcall(C_Loot.LootUnit, "nope") and not pcall(C_Loot.LootUnitItem, "0x1"))"#,
        )
        .unwrap();
    assert_eq!(
        area_loot::take_requests(script.lua()),
        vec![
            LootRequest::LootAll { max: Some(3) },
            LootRequest::UnitItem {
                guid: 0xF130_0000_0000_0007,
                item_id: 2589
            },
        ]
    );
    area_loot::set_results(
        script.lua(),
        vec![ScannedCorpse {
            guid: 7,
            coin: 120,
            items: vec![(
                2589,
                4,
                Some("|cffffffff|Hitem:2589:0:0:0|h[Linen Cloth]|h|r".into()),
            )],
        }],
    );
    area_loot::set_in_progress(script.lua(), false);
    script
        .run(
            r#"local r = C_Loot.GetLastScanResults()
        assert(r[1].guid == "0x0000000000000007" and r[1].coin == 120)
        assert(r[1].items[1].itemID == 2589 and r[1].items[1].count == 4)
        assert(string.find(r[1].items[1].link, "Linen Cloth", 1, true))
        assert(C_Loot.IsScanInProgress() == false)
        C_Loot.LootUnit("0xF130000000000007")"#,
        )
        .unwrap();
    assert!(script.take_script_calls().iter().any(|call| matches!(
        call,
        ScriptCall::PlateClick(PlateClick {
            guid: 0xF130_0000_0000_0007,
            action: PlateAction::Interact,
            ..
        })
    )));
}

/// ClassicAPI's soft-target tokens and events (`target/SoftUnit.cpp`, `SoftInteract.cpp`): the
/// host's picks behind `softenemy`, `softfriend`, `softinteract` and the `any…` forms, a `target`
/// chain after them; each change fires its event, the interact one with the old and new GUID;
/// with no feed an `any…` token is the target.
#[test]
fn soft_target_tokens_and_events_follow_the_hosts_picks() {
    use benilla_ui::script::pfui_host::{soft_targets, units};
    use benilla_ui::script::{UnitGuids, UnitState};
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: 7,
        held: std::collections::HashMap::from([(3, 0), (7, 0)]),
        ..Default::default()
    });
    let unit = |guid| UnitState {
        guid,
        exists: true,
        has_object: true,
        ..Default::default()
    };
    units::set_unit_states(script.lua(), [(9, unit(9), 0), (11, unit(11), 0)]);
    script
        .run(
            r#"SEEN = {}
        local f = CreateFrame("Frame")
        for _, e in ipairs({"PLAYER_SOFT_ENEMY_CHANGED", "PLAYER_SOFT_FRIEND_CHANGED", "PLAYER_SOFT_INTERACT_CHANGED"}) do f:RegisterEvent(e) end
        f:SetScript("OnEvent", function() table.insert(SEEN, event .. "(" .. tostring(arg1) .. "," .. tostring(arg2) .. ")") end)
        assert(UnitGUID("anyenemy") == UnitGUID("target") and UnitGUID("softenemy") == nil)"#,
        )
        .unwrap();
    soft_targets::set(
        script.lua(),
        soft_targets::SoftPicks {
            enemy: Some(9),
            interact: Some(11),
            any_enemy: Some(7),
            any_friend: Some(7),
            any_interact: Some(11),
            ..Default::default()
        },
    );
    script
        .run(
            r#"assert(UnitGUID("softenemy") == "0x0000000000000009", tostring(UnitGUID("softenemy")))
        assert(UnitGUID("softinteract") == "0x000000000000000B" and UnitGUID("softfriend") == nil)
        assert(UnitGUID("anyenemy") == "0x0000000000000007" and UnitGUID("anyinteract") == "0x000000000000000B")
        assert(UnitExists("softenemy"))
        local got = table.concat(SEEN, " ")
        assert(got == "PLAYER_SOFT_ENEMY_CHANGED(nil,nil) PLAYER_SOFT_INTERACT_CHANGED(,0x000000000000000B)", got)
        SEEN = {}"#,
        )
        .unwrap();
    // Switched off: the picks go, each soft unit that was set fires, `any…` is the target again.
    soft_targets::clear(script.lua());
    soft_targets::clear(script.lua());
    script
        .run(
            r#"assert(UnitGUID("softenemy") == nil and UnitGUID("softinteract") == nil)
        assert(UnitGUID("anyinteract") == UnitGUID("target") and UnitGUID("anyenemy") == UnitGUID("target"))
        local got = table.concat(SEEN, " ")
        assert(got == "PLAYER_SOFT_ENEMY_CHANGED(nil,nil) PLAYER_SOFT_INTERACT_CHANGED(0x000000000000000B,)", got)"#,
        )
        .unwrap();
}

#[test]
fn unit_in_line_of_sight_reads_the_hosts_trace() {
    use benilla_ui::script::pfui_host::line_of_sight;
    use benilla_ui::script::UnitGuids;
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: 7,
        held: std::collections::HashMap::from([(3, 0), (7, 0)]),
        ..Default::default()
    });
    assert!(
        line_of_sight::wanted(script.lua()).is_empty(),
        "nothing asked, nothing to trace"
    );
    line_of_sight::set(
        script.lua(),
        std::collections::HashMap::from([(7, false), (9, true)]),
    );
    script
        .run(
            r#"assert(UnitInLineOfSight("player") == true)
        assert(UnitInLineOfSight("target") == false)
        assert(UnitInLineOfSight("0x0000000000000009") == true)
        assert(UnitInLineOfSight("0x000000000000000A") == nil, "not traced yet")
        assert(UnitInLineOfSight("0xF110022B16000362") == nil, "a GameObject")
        assert(UnitInLineOfSight("focus") == nil)
        assert(not pcall(UnitInLineOfSight))"#,
        )
        .unwrap();
    let mut wanted = line_of_sight::wanted(script.lua());
    wanted.sort_unstable();
    assert_eq!(
        wanted,
        [7, 9, 10],
        "the units asked about, not the player or a GameObject"
    );
    line_of_sight::set(script.lua(), std::collections::HashMap::from([(7, true)]));
    script
        .run(r#"assert(UnitInLineOfSight("target") == true)"#)
        .unwrap();
}

#[test]
fn the_encounter_engages_bosses_from_the_combat_log_and_ends_on_a_wipe_or_a_kill() {
    use benilla_ui::script::pfui_host::units::{self, encounter};
    use benilla_ui::script::{UnitGuids, UnitState};
    const BOSS: u64 = 0xF130_0000_0000_0000 | (12_345 << 24) | 1;
    const ADD: u64 = 0xF130_0000_0000_0000 | (777 << 24) | 2;
    const TRASH: u64 = 0xF130_0000_0000_0000 | (555 << 24) | 3;
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        held: std::collections::HashMap::from([(3, 0), (BOSS, 0), (ADD, 0), (TRASH, 0)]),
        ..Default::default()
    });
    let unit = |guid, rank, flags, dead| UnitState {
        guid,
        exists: true,
        has_object: true,
        rank,
        flags,
        dead,
        health: if dead { 0 } else { 100 },
        reaction: 2,
        ..Default::default()
    };
    let feed = |script: &UiScript, fighting: bool, boss_dead: bool, add_dead: bool| {
        units::set_unit_states(
            script.lua(),
            [
                (3, unit(3, 0, if fighting { 0x80000 } else { 0 }, false), 0),
                (BOSS, unit(BOSS, 3, 0, boss_dead), 0),
                (ADD, unit(ADD, 1, 0, add_dead), 0),
                (TRASH, unit(TRASH, 1, 0, false), 0),
            ],
        )
    };
    let entry = |subevent, source: u64, source_flags, dest: u64, dest_flags| {
        let end = |guid, flags| super::combat_log::Unit {
            guid,
            name: Some("x".into()),
            flags,
            raid_flags: 0,
        };
        super::combat_log::Event {
            subevent,
            source: Some(end(source, source_flags)),
            dest: Some(end(dest, dest_flags)),
            spell: None,
            values: vec![],
            dest_health: None,
        }
    };
    let mine = 0x1 | 0x10 | 0x100 | 0x400;
    let hostile = 0x8 | 0x40 | 0x200 | 0x800;
    feed(&script, true, false, false);
    script
        .run(
            r#"ENGAGES = 0
        local f = CreateFrame("Frame")
        f:RegisterEvent("INSTANCE_ENCOUNTER_ENGAGE_UNIT")
        f:SetScript("OnEvent", function() ENGAGES = ENGAGES + 1 end)
        C_InstanceEncounter.AddBossCreatureID(777)"#,
        )
        .unwrap();
    let log = |e| super::combat_log::record(script.lua(), e);
    log(entry("SWING_DAMAGE", 3, mine, TRASH, hostile));
    script
        .run(r#"assert(ENGAGES == 0 and not UnitExists("boss1"), "trash is no boss")"#)
        .unwrap();
    log(entry("SWING_DAMAGE", 3, mine, BOSS, hostile));
    log(entry("SPELL_AURA_REMOVED", ADD, hostile, 3, mine));
    log(entry("SWING_DAMAGE", ADD, hostile, 3, mine));
    log(entry("SWING_DAMAGE", 3, mine, BOSS, hostile));
    script
        .run(
            r#"assert(ENGAGES == 2, ENGAGES)
        assert(UnitGUID("boss1") == "0xF130003039000001", tostring(UnitGUID("boss1")))
        assert(UnitGUID("boss2") == "0xF130000309000002", tostring(UnitGUID("boss2")))
        assert(UnitGUID("boss3") == nil)"#,
        )
        .unwrap();
    encounter::frame(script.lua());
    script.run(r#"assert(UnitExists("boss1"))"#).unwrap();
    // The group stops fighting with the boss alive: a wipe, both bosses leave.
    feed(&script, false, false, false);
    encounter::frame(script.lua());
    script
        .run(r#"assert(ENGAGES == 4 and UnitGUID("boss1") == nil, ENGAGES)"#)
        .unwrap();
    // A second pull, ended by the bosses' deaths.
    feed(&script, true, false, false);
    log(entry("SWING_DAMAGE", 3, mine, BOSS, hostile));
    log(entry("SWING_DAMAGE", 3, mine, ADD, hostile));
    feed(&script, true, true, false);
    log(entry("UNIT_DIED", 0, 0, BOSS, hostile));
    script
        .run(r#"assert(ENGAGES == 6 and UnitExists("boss1"), ENGAGES)"#)
        .unwrap();
    feed(&script, true, true, true);
    log(entry("UNIT_DIED", 0, 0, ADD, hostile));
    script
        .run(r#"assert(ENGAGES == 8 and UnitGUID("boss1") == nil, ENGAGES)"#)
        .unwrap();
    // A loading screen ends a third pull.
    feed(&script, true, false, false);
    log(entry("SWING_DAMAGE", 3, mine, BOSS, hostile));
    script.fire_event("PLAYER_ENTERING_WORLD", vec![]);
    script
        .run(r#"assert(ENGAGES == 10 and UnitGUID("boss1") == nil, ENGAGES)"#)
        .unwrap();
}

#[test]
fn a_death_recap_keeps_the_hits_back_to_the_last_death_the_killing_blow_first() {
    use benilla_ui::script::{ScriptValue as V, UnitGuids};
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        held: std::collections::HashMap::from([(3, 0)]),
        ..Default::default()
    });
    let end = |guid, flags| super::combat_log::Unit {
        guid,
        name: Some(if guid == 3 { "Me" } else { "Ogre" }.into()),
        flags,
        raid_flags: 0,
    };
    let mob = 0xF130_0000_0100_0009;
    let hit = |subevent, spell: bool, amount: i64, overkill: i64, health| {
        let mut values = if spell {
            vec![V::Int(133), V::Str("Fireball".into()), V::Int(4)]
        } else {
            vec![]
        };
        values.extend([
            V::Int(amount),
            V::Int(overkill),
            V::Int(1),
            V::Nil,
            V::Nil,
            V::Nil,
        ]);
        values.extend([V::Int(1), V::Nil, V::Nil, V::Nil]);
        super::combat_log::Event {
            subevent,
            source: Some(end(mob, 0x8 | 0x40 | 0x200 | 0x800)),
            dest: Some(end(3, 0x1 | 0x10 | 0x100 | 0x400)),
            spell: spell.then(|| (133, Some("Fireball".into()))),
            values,
            dest_health: Some(health),
        }
    };
    let died = |guid| super::combat_log::Event {
        subevent: "UNIT_DIED",
        source: None,
        dest: Some(end(guid, 0x1 | 0x10 | 0x100 | 0x400)),
        spell: None,
        values: vec![],
        dest_health: Some(0),
    };
    script
        .run(
            r#"DEATHS = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("COMBAT_LOG_EVENT_UNFILTERED")
        f:SetScript("OnEvent", function()
          local info = {CombatLogGetCurrentEventInfo()}
          if info[2] == "UNIT_DIED" then table.insert(DEATHS, info[12] .. "/" .. info[13]) end
        end)
        assert(not C_DeathRecap.HasRecapEvents() and C_DeathRecap.GetRecapEvents() == nil)
        assert(C_DeathRecap.GetRecapLink() == (DEATH_RECAP_TEXT or ""))"#,
        )
        .unwrap();
    let log = |e| super::combat_log::record(script.lua(), e);
    log(hit("SWING_DAMAGE", false, 40, 0, 900));
    log(died(3));
    log(hit("SWING_DAMAGE", false, 50, 0, 500));
    log(hit("SPELL_DAMAGE", true, 200, 0, 450));
    log(hit("SWING_DAMAGE", false, 0, 0, 250));
    log(hit("SWING_DAMAGE", false, 300, 50, 250));
    log(died(mob));
    log(died(3));
    script
        .run(
            r#"assert(table.concat(DEATHS, " ") == "1/0 -1/0 2/0", table.concat(DEATHS, " "))
        assert(C_DeathRecap.HasRecapEvents() and C_DeathRecap.HasRecapEvents(2))
        assert(table.getn(C_DeathRecap.GetRecapEvents(1)) == 1, "the first death keeps its one hit")
        local events = C_DeathRecap.GetRecapEvents()
        assert(table.getn(events) == 3, table.getn(events))
        local kill, spell, first = events[1], events[2], events[3]
        assert(kill.event == "SWING_DAMAGE" and kill.amount == 300 and kill.overkill == 50 and kill.currentHP == 250)
        assert(kill.critical == true and kill.glancing == false and kill.sourceName == "Ogre")
        assert(spell.spellId == 133 and spell.spellName == "Fireball" and spell.amount == 200 and spell.currentHP == 450)
        assert(first.amount == 50 and first.currentHP == 500)
        assert(C_DeathRecap.GetRecapEvents(7) == nil)
        assert(type(C_DeathRecap.GetRecapMaxHealth()) == "number" and C_DeathRecap.GetRecapMaxHealth(7) == 0)
        DEATH_RECAP_LINK = "|Hdeath:%i|h[You died.]|h"
        assert(C_DeathRecap.GetRecapLink() == "|Hdeath:2|h[You died.]|h", C_DeathRecap.GetRecapLink())
        local ok, why = C_DamageMeter.IsDamageMeterAvailable()
        assert(ok == false and type(why) == "string" and why ~= "")"#,
        )
        .unwrap();
}

#[test]
fn undress_slot_hands_a_valid_inventory_slot_to_the_dressing_room() {
    use benilla_ui::script::DressUpIntent;
    let mut script = extended();
    script.set_screen_size(800.0, 600.0);
    script
        .run(
            r#"local dm = CreateFrame("DressUpModel", "DM", UIParent)
        dm:UndressSlot(16); dm:UndressSlot(0); dm:UndressSlot("5"); dm:UndressSlot(20)
        assert(not pcall(dm.UndressSlot, dm))
        assert(CreateFrame("PlayerModel").UndressSlot == nil, "a DressUpModel's alone")"#,
        )
        .unwrap();
    assert_eq!(
        script.take_dressup_intents(),
        [
            DressUpIntent::UndressSlot(16),
            DressUpIntent::UndressSlot(5)
        ]
    );
}

#[test]
fn set_display_info_shows_a_creature_display_until_set_unit() {
    let mut script = extended();
    script.set_screen_size(800.0, 600.0);
    script
        .run(r#"cupid = CreateFrame("PlayerModel", "Cupid") cupid:SetWidth(100) cupid:SetHeight(100)"#)
        .unwrap();
    script.resolve();
    script.run("cupid:SetDisplayInfo(15990)").unwrap();
    let pane = script.model_pane("Cupid").unwrap().character.unwrap();
    assert_eq!((pane.guid, pane.display), (0, 15990));
    script.run("cupid:SetDisplayInfo(0)").unwrap();
    let pane = script.model_pane("Cupid").unwrap().character.unwrap();
    assert_eq!(pane.display, 15990, "display 0 changes nothing");
    script
        .run(
            r#"assert(not pcall(cupid.SetDisplayInfo, cupid))
        assert(CreateFrame("Model").SetDisplayInfo == nil, "a PlayerModel's alone")"#,
        )
        .unwrap();
}

/// ClassicAPI's `SetKeepModelOnHide(true)` (`model/KeepOnHide.cpp`): a hide and show keep the
/// copy and the camera `SetCamera` gave it, with no new build (pfUI's portraits call `SetCamera(0)`
/// only after `SetUnit`, so a rebuild showed the whole body); `SetUnit` on the hidden pane and
/// turning keep off while hidden drop the kept copy, as a pane without keep does.
#[test]
fn a_pane_that_keeps_its_model_keeps_copy_and_camera_through_a_hide() {
    use benilla_ui::script::UnitGuids;
    use benilla_ui::widget::CopyCamera;
    let mut script = extended();
    script.set_screen_size(800.0, 600.0);
    script.set_unit_guids(&UnitGuids {
        player: 1,
        held: [(1, 0)].into_iter().collect(),
        ..Default::default()
    });
    script
        .run(
            r#"m = CreateFrame("PlayerModel", "Portrait", UIParent)
        assert(m:GetKeepModelOnHide() == false, "off by default")
        m:SetKeepModelOnHide(true)
        assert(m:GetKeepModelOnHide() == true)
        assert(CreateFrame("Model").SetKeepModelOnHide == nil, "a PlayerModel's alone")
        m:SetUnit("player")"#,
        )
        .unwrap();
    let h = script.frame_handle("Portrait").unwrap();
    let pane = |s: &UiScript| s.character_pane(h).unwrap();
    script.character_copy_built(h, pane(&script).builds);
    script.run("m:SetCamera(0)").unwrap();
    let built = pane(&script);
    assert_eq!(built.view_camera(), CopyCamera::Raw(0));

    script.run("m:Hide() m:Show()").unwrap();
    let kept = pane(&script);
    assert_eq!(kept.builds, built.builds, "the show builds nothing");
    assert_eq!(kept.copy, built.copy, "the hide kept the copy");
    assert_eq!(kept.view_camera(), CopyCamera::Raw(0), "and its camera");

    script.run("m:Hide() m:SetUnit('player')").unwrap();
    assert_eq!(
        pane(&script).copy,
        None,
        "a new subject while hidden drops it"
    );
    script.run("m:Show()").unwrap();
    assert!(pane(&script).pending(), "the show builds the new one");
    script.character_copy_built(h, pane(&script).builds);

    script.run("m:Hide() m:SetKeepModelOnHide(false)").unwrap();
    assert_eq!(pane(&script).copy, None, "keep off while hidden drops it");
    script.run("m:Show() m:SetCamera(0)").unwrap();
    script.character_copy_built(h, pane(&script).builds);
    script.run("m:Hide() m:Show()").unwrap();
    let plain = pane(&script);
    assert!(plain.pending(), "without keep the show builds again");
    assert_eq!(
        plain.view_camera(),
        CopyCamera::Pane,
        "with the pane's own camera"
    );
}

#[test]
fn unit_position_reads_the_hosts_position_in_stored_order() {
    use benilla_ui::script::live::LiveAsk;
    use benilla_ui::script::pfui_host::unit_position::{
        PlayerFacingQuery, PlayerIndoorsQuery, UnitCombatReachQuery, UnitPositionQuery,
    };
    use benilla_ui::script::{CallHost, CallTail, ScriptCall, UnitGuids};
    struct World;
    impl CallHost for World {
        fn apply(&mut self, _: &mut UiScript, _: ScriptCall) -> Option<CallTail> {
            None
        }
        fn read_live(&mut self, ask: &mut LiveAsk<'_>) -> bool {
            ask.answer(|q: &UnitPositionQuery| {
                Some((q.0 == 3).then_some(([-4910.0, -973.0, 501.5], 0)))
            }) || ask.answer(|q: &UnitCombatReachQuery| Some((q.0 == 3).then_some(1.5)))
                || ask.answer(|_: &PlayerFacingQuery| Some(Some(-std::f32::consts::FRAC_PI_2)))
                || ask.answer(|_: &PlayerIndoorsQuery| Some(Some(true)))
        }
    }
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        held: std::collections::HashMap::from([(3, 0)]),
        ..Default::default()
    });
    script
        .run("assert(UnitPosition('player') == nil and GetPlayerFacing() == nil, 'no host')")
        .unwrap();
    script.hosted(&mut World, |s| {
        s.run(
            r#"local x, y, z, map = UnitPosition("player")
            assert(x == -4910 and y == -973 and z == 501.5 and map == 0, tostring(x))
            assert(C_PlayerInfo.UnitPosition("player") == x and ClassicAPI.UnitPosition)
            assert(select('#', UnitPosition('target')) == 4 and UnitPosition("target") == nil)
            assert(not pcall(UnitPosition))
            assert(UnitCombatReach("player") == 1.5)
            assert(select('#', UnitCombatReach('target')) == 0)
            assert(not pcall(UnitCombatReach))
            assert(math.abs(GetPlayerFacing() - 3 * math.pi / 2) < 1e-6, GetPlayerFacing())
            assert(IsIndoors() == 1 and IsOutdoors() == nil)"#,
        )
        .unwrap()
    });
}

/// `COMPATIBILITY.md` lists every written deviation of the layer: each file that carries a
/// `Deviation:` comment is named there (regenerate it with the plan's `tools/deviations.py`).
#[test]
fn compatibility_notes_name_every_deviation() {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let notes = std::fs::read_to_string(crates.join("benilla-pfui/COMPATIBILITY.md")).unwrap();
    let mut missing = Vec::new();
    let mut stack = vec![
        crates.join("benilla-pfui/src"),
        crates.join("benilla-ui/src/script/pfui_host"),
        crates.join("benilla-app/src/pfui"),
    ];
    let mut files = vec![
        crates.join("benilla-ui/src/script/pfui_host.rs"),
        crates.join("benilla-app/src/pfui.rs"),
    ];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("rs" | "lua")
            ) {
                files.push(path);
            }
        }
    }
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.contains("test") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let deviates = text.lines().any(|line| {
            let line = line.trim_start();
            [
                "// Deviation",
                "//! Deviation",
                "/// Deviation",
                "-- Deviation",
            ]
            .iter()
            .any(|p| line.starts_with(p))
        });
        let rel = path
            .strip_prefix(&crates)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if deviates && !notes.contains(&format!("`crates/{rel}`")) {
            missing.push(rel);
        }
    }
    assert!(
        missing.is_empty(),
        "deviations missing from COMPATIBILITY.md (run benilla-pfui-plan/tools/deviations.py): {missing:?}"
    );
}

#[test]
fn the_callback_registry_and_proxy_mixins_follow_classicapis_c_functions() {
    let script = extended();
    script
        .run(
            r#"
      local r = CreateFromMixins(CallbackRegistryMixin)
      r:OnLoad()
      r:GenerateCallbackEvents({ "Changed" })
      local got, owner = {}, {}
      r:RegisterCallback("Changed", function(o, x, y) table.insert(got, (o == owner) and (x .. tostring(y))) end, owner)
      r:RegisterCallback("Changed", function(o, extra, x) table.insert(got, o .. extra .. x) end, "k", "e")
      r:TriggerEvent("Changed", "x", nil)
      table.sort(got)
      assert(table.getn(got) == 2 and got[1] == "kex" and got[2] == "xnil", got[1])
      assert(r:GetCallbacksByEvent(2, "Changed")[owner] and r:GetCallbacksByEvent(1, "Changed").k)
      assert(not pcall(r.TriggerEvent, r, "Unknown"))
      assert(not pcall(r.TriggerEvent, r, 5))
      -- One registered from inside a dispatch waits for the next one.
      local late = 0
      r:RegisterCallback("Changed", function() r:RegisterCallback("Changed", function() late = late + 1 end, "late") end, "adder")
      r:TriggerEvent("Changed", "x")
      assert(late == 0)
      r:UnregisterCallback("Changed", "adder")
      r:TriggerEvent("Changed", "x")
      assert(late == 1)
      r:UnregisterAllCallbacks(owner)
      assert(r:GetCallbacksByEvent(2, "Changed")[owner] == nil)

      local collection = { ToPrivate = function(self, proxy) return proxy.object end }
      local private = { Get = function(self, a, b) return self.v, a, b end, Hidden = function() end }
      local mixin = ProxyUtil.CreateProxyMixin(collection, private, { "Get" })
      local v, a, b = mixin.Get({ object = { v = 7 } }, 1, nil)
      assert(v == 7 and a == 1 and b == nil and mixin.Hidden == nil)
      assert(not pcall(ProxyUtil.CreateProxyMixin, collection, private, nil))
    "#,
        )
        .unwrap();
}

#[test]
fn buttons_take_atlases_for_their_state_textures() {
    let script = extended();
    script
        .run(
            r#"
      local b = CreateFrame("Button")
      b:SetNormalAtlas("128-RedButton-Left")
      assert(b:GetNormalTexture():GetAtlas() == "128-RedButton-Left")
      b:SetHighlightTexture("_128-RedButton-Center")
      assert(b:GetHighlightTexture():GetAtlas() == "_128-RedButton-Center")
      b:SetPushedAtlas("no-such-atlas")
      assert(b:GetPushedTexture() == nil)
      assert(not pcall(b.SetDisabledAtlas, b))
    "#,
        )
        .unwrap();
}

#[test]
fn mapvalues_and_the_monitor_queries_answer_as_classicapis() {
    let script = extended();
    script
        .run(
            r#"
      local a, b, c = mapvalues(tostring, 1, nil, true)
      assert(a == "1" and b == "nil" and c == "true")
      assert(select('#', mapvalues(function(v) return v * 2, 0 end, 1, 2)) == 2)
      assert(select('#', mapvalues(tostring)) == 0)
      assert(not pcall(mapvalues, 1, 2))
      assert(GetMonitorCount() == 2)
      local name, primary = GetMonitorName(1)
      assert(name == nil and primary == true and select('#', GetMonitorName()) == 0)
      assert(GetMonitorAspectRatio(9) == 1)
      assert(Constants.Transmog.NoTransmogID == 0 and Enum.AddOnProfilerMetric.PeakTime == 4)
      assert(C_AddOnProfiler.IsEnabled() == false and C_AddOnProfiler.GetAddOnMetric("pfUI", 1) == 0)
    "#,
        )
        .unwrap();
}

#[test]
fn an_edit_box_runs_on_arrow_pressed_for_the_arrows_it_takes() {
    let mut script = extended();
    script
        .run(
            r#"
        Keys = {}
        local box = CreateFrame("EditBox", "ArrowBox", UIParent)
        box:SetWidth(100) box:SetHeight(20) box:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
        assert(box:HasScript("OnArrowPressed") == 1)
        assert(not CreateFrame("Frame"):HasScript("OnArrowPressed"))
        box:HookScript("OnArrowPressed", function(self, key)
          table.insert(Keys, key .. (self == this and arg1 == key and "" or "!"))
        end)
        box:SetFocus()
        local area = CreateFrame("EditBox", "ArrowArea", UIParent)
        area:SetMultiLine(true)
        area:SetScript("OnArrowPressed", function(self, key) table.insert(Keys, "area " .. key) end)
    "#,
        )
        .unwrap();
    // LEFT and RIGHT always; UP and DOWN in a single-line box with Alt up.
    script.editbox_arrow_pressed("LEFT", false);
    script.editbox_arrow_pressed("UP", false);
    script.editbox_arrow_pressed("DOWN", true);
    script.editbox_arrow_pressed("RIGHT", true);
    script.run("ArrowArea:SetFocus()").unwrap();
    script.editbox_arrow_pressed("UP", false);
    script.editbox_arrow_pressed("RIGHT", false);
    let keys: String = script.eval("return table.concat(Keys, ',')").unwrap();
    assert_eq!(keys, "LEFT,UP,RIGHT,area RIGHT");
}

/// One tab of three talents and a second of one, 3 points spent and 4 free: a rank-3 tier-1
/// talent (5 ranks), a tier-2 talent that needs it at rank 5, and a tier-1 one of 2 ranks.
fn preview_talents(free: u32) -> benilla_ui::script::TalentUiState {
    use benilla_ui::script::{TalentPrereqView, TalentTabView, TalentUiState, TalentView};
    let talent = |id: u32, tier: u32, column: u32, rank: u32, ranks: &[u32]| TalentView {
        talent_id: id,
        name: format!("Talent {id}"),
        tier,
        column,
        rank,
        max_rank: ranks.len() as u32,
        meets_prereq: true,
        ranks: ranks.to_vec(),
        display_spell: ranks[rank.max(1) as usize - 1],
        ..Default::default()
    };
    let mut needs_a = talent(101, 2, 1, 0, &[21, 22, 23]);
    needs_a.prereqs.push(TalentPrereqView {
        tier: 1,
        column: 1,
        learnable: false,
        rank: 5,
    });
    let tab = |name: &str, spent: u32| TalentTabView {
        name: name.into(),
        points_spent: spent,
        ..Default::default()
    };
    TalentUiState {
        tabs: vec![tab("Fire", 3), tab("Frost", 0)],
        talents: vec![
            vec![
                talent(100, 1, 1, 3, &[11, 12, 13, 14, 15]),
                needs_a,
                talent(102, 1, 2, 0, &[31, 32]),
            ],
            vec![talent(200, 1, 1, 0, &[41, 42, 43])],
        ],
        points: (free, 0),
    }
}

/// ClassicAPI's talent preview (`talent/Preview.cpp`): 3.3.5's rules on the planned state,
/// `PREVIEW_TALENT_POINTS_CHANGED` for each change of the planned total, the learned and planned
/// ranks through `C_SpecializationInfo`, one `CMSG_LEARN_TALENT` per planned talent in tier order,
/// and the plan dropped when the free points change or another character is played.
#[test]
fn talent_previews_plan_by_the_talent_rules_and_learn_in_tier_order() {
    use benilla_ui::script::{TalentCall, UnitGuids};
    let mut script = extended();
    let seat = |script: &mut UiScript, player: u64| {
        script.set_unit_guids(&UnitGuids {
            player,
            held: [(player, 0)].into_iter().collect(),
            ..Default::default()
        });
    };
    seat(&mut script, 3);
    script.set_talents(preview_talents(4));
    script
        .run(
            r#"
        got = {}
        local f = CreateFrame('Frame')
        f:RegisterEvent('PREVIEW_TALENT_POINTS_CHANGED')
        f:SetScript('OnEvent', function()
          table.insert(got, arg1 .. ',' .. arg2 .. ',' .. arg3 .. ',' .. arg4)
        end)
        AddPreviewTalentPoints(1, 2, 1)
        assert(GetGroupPreviewTalentPointsSpent() == 0, 'tier 2 needs 5 points and its prerequisite')
        AddPreviewTalentPoints(1, 1, 2)
        AddPreviewTalentPoints(1, 2, 1)
        assert(GetPreviewTalentPointsSpent(1) == 3)
        AddPreviewTalentPoints(1, 1, -1)
        assert(GetPreviewTalentPointsSpent(1) == 3, 'a planned talent needs it at rank 5')
        AddPreviewTalentPoints(1, 3, 1)
        AddPreviewTalentPoints(2, 1, 1)
        assert(GetGroupPreviewTalentPointsSpent() == 4 and GetPreviewTalentPointsSpent(2) == 0,
          'no free point left')
        assert(GetGroupPreviewTalentPointsSpent(true) == 0 and GetPreviewTalentPointsSpent(1, nil, 2) == 0,
          'only the player group 1 has a plan')

        local a = C_SpecializationInfo.GetTalentInfo({ specializationIndex = 1, talentIndex = 1 })
        assert(a.talentID == 100 and a.rank == 3 and a.previewRank == 5 and a.maxRank == 5)
        local b = C_SpecializationInfo.GetTalentInfo({ specializationIndex = 1, tier = 2, column = 1 })
        assert(b.talentID == 101 and b.rank == 0 and b.previewRank == 1)
        assert(C_SpecializationInfo.GetTalentInfo({ specializationIndex = 1, talentIndex = 1, isPet = true }) == nil)
        local t, c, learned, planned = C_SpecializationInfo.GetTalentPrereqs(1, 2)
        assert(t == 1 and c == 1 and learned == nil and planned == 1)
        local ok, err = pcall(AddPreviewTalentPoints)
        assert(not ok and string.find(err, 'Usage: AddPreviewTalentPoints', 1, true))
        LearnPreviewTalents()
        "#,
        )
        .unwrap();
    let got: String = script.eval("return table.concat(got, ';')").unwrap();
    assert_eq!(got, "1,1,1,2;2,1,1,1;3,1,1,1");
    assert_eq!(
        script.take_talent_calls(),
        [
            TalentCall::Learn {
                talent_id: 100,
                rank: 4
            },
            TalentCall::Learn {
                talent_id: 102,
                rank: 0
            },
            TalentCall::Learn {
                talent_id: 101,
                rank: 0
            },
        ],
        "tier 1 first, the prerequisite before the talent that needs it"
    );

    // The free points move: the plan is gone.
    script.set_talents(preview_talents(2));
    assert_eq!(
        script
            .eval::<i64>("return GetGroupPreviewTalentPointsSpent()")
            .unwrap(),
        0
    );
    // A plan belongs to its character.
    script
        .run("AddPreviewTalentPoints(1, 3, 1) ResetGroupPreviewTalentPoints(nil, 1) AddPreviewTalentPoints(1, 3, 1)")
        .unwrap();
    assert_eq!(
        script
            .eval::<i64>("return GetPreviewTalentPointsSpent(1)")
            .unwrap(),
        1
    );
    seat(&mut script, 4);
    assert_eq!(
        script
            .eval::<i64>("return GetPreviewTalentPointsSpent(1)")
            .unwrap(),
        0
    );
    assert!(script.take_errors().is_empty());
}

/// `GameTooltip:SetTalent`'s sixth argument builds the tooltip of the planned rank; without it the
/// learned rank shows, as in 1.12.
#[test]
fn a_preview_talent_tooltip_shows_the_planned_rank() {
    use benilla_ui::script::UnitGuids;
    let mut script = extended();
    crate::tests::load_tooltip_template(&script);
    script.set_unit_guids(&UnitGuids {
        player: 3,
        held: [(3, 0)].into_iter().collect(),
        ..Default::default()
    });
    script.set_talents(preview_talents(4));
    let rank = script
        .eval::<(String, String)>(
            r#"
        TOOLTIP_TALENT_RANK = 'Rank %d/%d'
        local owner = CreateFrame('Frame')
        local tt = CreateFrame('GameTooltip', 'PreviewTip', owner, 'TestTooltipTemplate')
        tt:SetOwner(owner, 'ANCHOR_NONE')
        AddPreviewTalentPoints(1, 1, 1)
        tt:SetTalent(1, 1)
        local learned = PreviewTipTextLeft1:GetText()
        tt:SetTalent(1, 1, nil, nil, nil, true)
        return learned, PreviewTipTextLeft1:GetText()
        "#,
        )
        .unwrap();
    assert_eq!(rank, ("Rank 3/5".to_string(), "Rank 4/5".to_string()));
}
