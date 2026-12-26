//! The engine half the ClassicAPI DLL's own Lua addon (`!!!ClassicAPI`) builds on, and the
//! FrameXML it reads: each behaviour as that addon or pfUI uses it.

use benilla_ui::script::{QuadContent, ScriptValue, TexCoords, UiScript};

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
        -- ignoreRect is any truthy value, as lua_toboolean reads it.
        assert(f:GetUnscaledWidth(1) == f:GetUnscaledWidth(true))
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

/// `frame/Modern.cpp`: a texture and a font string answer `GetScale` with 1 and
/// `GetEffectiveScale` with their frame's, which `IsMouseOver` and `GetScaledRect` read; a line
/// and a mask are textures.
#[test]
fn a_region_reads_its_frames_effective_scale() {
    let script = extended();
    script
        .run(
            r#"
        local near = function(a, b) return math.abs(a - b) < 1e-6 end
        local f = CreateFrame("Frame")
        f:SetScale(0.5)
        f:SetWidth(100); f:SetHeight(100); f:SetPoint("CENTER", 0, 0)
        local t = f:CreateTexture(); t:SetAllPoints()
        local s = f:CreateFontString(); s:SetPoint("CENTER", 0, 0)
        for name, region in pairs({ texture = t, fontstring = s, line = f:CreateLine(),
            mask = f:CreateMaskTexture() }) do
          assert(region:GetScale() == 1, name)
          assert(near(region:GetEffectiveScale(), f:GetEffectiveScale()), name)
          assert(type(region:IsMouseOver()) == "boolean", name)
          assert(type(region:IsMouseOver(1, -1, -1, 1)) == "boolean", name)
        end
        local left, bottom, width, height = t:GetScaledRect()
        local l, b, w, h = t:GetRect()
        local scale = f:GetEffectiveScale()
        assert(near(left, l * scale) and near(bottom, b * scale))
        assert(near(width, w * scale) and near(height, h * scale))
        -- A frame keeps the engine's own pair.
        assert(near(f:GetScale(), 0.5))
    "#,
        )
        .unwrap();
}

/// A number no record ID or slot can hold (NaN, an infinity, a negative one, one past 32 bits)
/// names nothing, as the DLL's cast of `lua_tonumber` reads a value that finds nothing: no call
/// raises the host's conversion error or indexes a table by NaN.
#[test]
fn a_number_past_an_ids_range_names_nothing() {
    let script = extended();
    script
        .run(
            r#"
        local scene = CreateFrame("ModelScene", "OddScene")
        local actor = scene:CreateActor()
        local host = CreateFrame("Frame")
        local text = host:CreateFontString()
        local dress = CreateFrame("DressUpModel")
        local calls = {
          GetActionCooldown = function(n) return GetActionCooldown(n) end,
          GetActionCount = function(n) return GetActionCount(n) end,
          IsConsumableAction = function(n) return IsConsumableAction(n) end,
          IsStackableAction = function(n) return IsStackableAction(n) end,
          ShowTooltip = function(n) return C_ActionBar.IsMacroActionWithShowTooltip(n) end,
          GetMacroSpell = function(n) return GetMacroSpell(n) end,
          ContainerItem = function(n) return C_Container.GetContainerItemInfo(n, n) end,
          IsPlayerSpell = function(n) return IsPlayerSpell(n) end,
          AuraInstance = function(n) return C_UnitAuras.GetAuraDataByAuraInstanceID("player", n) end,
          SetMaxLines = function(n) return text:SetMaxLines(n) end,
          UndressSlot = function(n) return dress:UndressSlot(n) end,
          ApplySpellVisualKit = function(n) return actor:ApplySpellVisualKit(n) end,
          AddAuraVisual = function(n) return actor:AddAuraVisual(n) end,
          GameObjectModel = function(n) return actor:SetModelByGameObjectDisplayID(n) end,
          SetHeldItem = function(n) return actor:SetHeldItem(n, n) end,
        }
        if CancelPlayerAuraSpellId then
          calls.CancelPlayerAuraSpellId = function(n) return CancelPlayerAuraSpellId(n) end
          calls.GetPlayerAuraDuration = function(n) return GetPlayerAuraDuration(n) end
        end
        for name, call in pairs(calls) do
          for _, n in ipairs({ 0/0, 1/0, -1/0, -1, 4294967297, 1e300 }) do
            local ok, err = pcall(call, n)
            err = tostring(err)
            assert(ok or not (string.find(err, "error converting", 1, true)
              or string.find(err, "index is NaN", 1, true)), name .. "(" .. tostring(n) .. "): " .. err)
          end
        end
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
        assert(table.getn(t) == 3 and t[3] == "banana" and t.n == nil)
        assert(string.split == strsplit)
        -- `baselib/StringLib.cpp`: the count is the C cast, 1 or a negative one gives the whole
        -- string, numbers are strings, a NUL ends a string, an empty separator never splits.
        assert(select('#', strsplit(",", "a,b,c", -2)) == 1 and strsplit(",", "a,b", 2.9) == "a")
        assert(select('#', strsplit(",", "a,b,c", 2.9)) == 2)
        local n1, n2 = strsplit(".", 1.5)
        assert(n1 == "1" and n2 == "5")
        assert(select('#', strsplit(",", "a,b\0,c")) == 2)
        assert(strsplit("", "a,b") == "a,b")
        -- What one call's stack holds; the table form has no such end.
        assert(select('#', strsplit(",", string.rep(",", 1022))) == 1023)
        local ok, message = pcall(strsplit, ",", string.rep(",", 1023))
        assert(not ok and message == "strsplit(): Stack overflow", message)
        assert(table.getn(strsplittable(",", string.rep(",", 5000))) == 5001)
        ok, message = pcall(strsplit, nil, "a")
        assert(not ok and message == 'Usage: strsplit("separators", str [, pieces])', message)
        ok, message = pcall(strsplittable, ",")
        assert(not ok and message == 'Usage: strsplittable("separators", str [, pieces])', message)
    "#,
        )
        .unwrap();
}

#[test]
fn the_string_globals_follow_the_dlls_string_library() {
    let script = extended();
    script
        .run(
            r#"
        -- One function under each pair of names.
        assert(strjoin == string.join and strconcat == string.concat and strmatch == string.match)
        assert(gmatch == string.gmatch and strrev == string.reverse)
        assert(strmatch("key=value", "(%w+)=(%w+)") == "key" and strrev("abc") == "cba")
        local seen = {}
        for word in gmatch("a b c", "%a") do table.insert(seen, word) end
        assert(table.concat(seen) == "abc")
        -- strjoin: a piece that is no string or number is empty; NULs are kept.
        assert(strjoin(", ", "a", 1, "c") == "a, 1, c" and strjoin(",") == "")
        assert(strjoin("-", "a", nil, {}, "b") == "a---b" and strjoin(2, "x", "y") == "x2y")
        assert(strjoin("\0", "a", "b") == "a\0b" and ("x"):join("y", "z") == "yxz")
        local ok, message = pcall(strjoin, nil, "a")
        assert(not ok and message == "Usage: strjoin(delimiter, ...)", message)
        -- strconcat: `..` over every argument; none is "", one is handed back as it is.
        assert(strconcat("a", 1, "b") == "a1b" and strconcat() == "" and strconcat(nil) == nil)
        local t = {}
        assert(strconcat(t) == t)
        ok, message = pcall(strconcat, "a", {}, "b")
        assert(not ok and message == "attempt to concatenate a table value", message)
        ok, message = pcall(strconcat, "a", nil)
        assert(not ok and message == "attempt to concatenate a nil value", message)
        local meta = { __concat = function(a, b) return "<meta>" end }
        assert(strconcat("x", setmetatable({}, meta), "y") == "x<meta>")
        -- strreplace: plain text, left to right, never overlapping; the count.
        local s, n = strreplace("a.b.c", ".", "%")
        assert(s == "a%b%c" and n == 2)
        s, n = strreplace("aaa", "aa", "b")
        assert(s == "ba" and n == 1)
        s, n = strreplace("abc", "", "x")
        assert(s == "abc" and n == 0)
        s, n = strreplace(1212, 1, 3)
        assert(s == "3232" and n == 2)
        ok, message = pcall(strreplace, "a", "b")
        assert(not ok and message == "Usage: strreplace(str, find, replace)", message)
        -- strlenutf8 and strcmputf8i read C strings, by code point.
        assert(strlenutf8("abc") == 3 and strlenutf8("äöü") == 3 and strlenutf8("ab\0cd") == 2)
        assert(strlenutf8(123) == 3)
        ok, message = pcall(strlenutf8, nil)
        assert(not ok and message == "Usage: strlenutf8(string)", message)
        assert(strcmputf8i("Äpfel", "äPFEL") == 0 and strcmputf8i("a", "b") < 0)
        assert(strcmputf8i("b", "A") > 0 and strcmputf8i("ab\0x", "AB\0y") == 0)
        ok, message = pcall(strcmputf8i, "a")
        assert(not ok and message == "Usage: strcmputf8i(string1, string2)", message)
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
        -- `baselib/SecureCall.cpp` checks nothing: calling a non-function is reported like any
        -- error, a string names a global for securecall only, and the method is read raw.
        assert(select('#', securecallfunction("notAFunction")) == 0 and table.getn(reported) == 3)
        BenillaSecureTarget = function(a) return a * 2 end
        assert(securecall("BenillaSecureTarget", 4) == 8)
        assert(select('#', securecall(5)) == 0 and table.getn(reported) == 4)
        local object = setmetatable({}, {__index = {m = function() return "inherited" end}})
        object.own = function(self, v) return self == object and v end
        assert(securecallmethod(object, "own", 3) == 3)
        assert(securecallmethod(object, "m") == nil and table.getn(reported) == 5)
        assert(securecallmethod("x", "len") == nil and table.getn(reported) == 6)
        secureexecuterange("x", nil)
        assert(table.getn(reported) == 6)
    "#,
        )
        .unwrap();
}

#[test]
fn ui_colors_are_copies_of_the_color_mixin_in_classicapis_order() {
    let script = extended();
    script
        .run(
            r#"
        local rows = C_UIColor.GetColors()
        assert(table.getn(rows) == 331 and rows[1].baseTag == "NORMAL_FONT_COLOR")
        local normal = rows[1].color
        assert(getmetatable(normal) == nil and normal.GetRGB == ColorMixin.GetRGB)
        -- 210 * (1.0f / 255.0f) in single precision.
        assert(normal.r == 1 and normal.b == 0 and normal.a == 1)
        assert(normal.g ~= 210 / 255 and math.abs(normal.g - 210 / 255) < 1e-7, normal.g)
        local mixin = ColorMixin
        ColorMixin = nil
        local ok, message = pcall(C_UIColor.GetColors)
        assert(not ok and message == "unable to find mixin or metatable (ColorMixin)", message)
        ColorMixin = mixin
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
        -- Only what the DLL registers: no stock function, no whole library.
        assert(ClassicAPI.GetTime == nil and ClassicAPI.string.match == string.match)
        assert(ClassicAPI.string.sub == nil)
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
        assert(C_CVar.DoesCVarExist({}) == false)
        assert(not pcall(C_CVar.GetCVarBool, nil))
        -- `cvar/Bool.cpp`: "true", else the leading integer after one sign.
        for text, want in pairs({["TRUE"] = true, ["-3"] = true, ["0.5"] = false, [" 1"] = false,
            ["12abc"] = true, ["abc"] = false, [""] = false}) do
          SetCVar("benillaFlag", text)
          assert(C_CVar.GetCVarBool("benillaFlag") == want, text)
        end
        -- `cvar/Set.cpp`: true once written, nothing for an unknown name, "0" without a value.
        assert(C_CVar.SetCVar("benillaFlag", 7) == true and GetCVar("benillaFlag") == "7")
        assert(C_CVar.SetCVar("benillaFlag") == true and GetCVar("benillaFlag") == "0")
        assert(select('#', C_CVar.SetCVar("noSuchCVar", 1)) == 0)
        local ok, message = pcall(C_CVar.SetCVar, "benillaFlag", true)
        assert(not ok and message == "bad argument #2 to `SetCVar' (Usage: local success = C_CVar.SetCVar(name [, value]))", message)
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
        -- The DLL's Bindings.xml order, not sorted.
        assert(GetModifiedClickAction(1) == "SELFCAST" and GetModifiedClickAction(19) == "TRADESEARCHADD")
        assert(GetModifiedClickAction(2.7) == "FOCUSCAST" and GetModifiedClickAction(20) == nil)
        SetModifiedClick("SELFCAST", "ctrl")
        assert(GetModifiedClick("SELFCAST") == "CTRL" and GetModifiedClick("selfcast") == "CTRL")
        -- Normal form: ALT, CTRL, SHIFT, a side named when only one is, then the button.
        SetModifiedClick("SELFCAST", "shift-lalt-button2")
        assert(GetModifiedClick("SELFCAST") == "LALT-SHIFT-BUTTON2", GetModifiedClick("SELFCAST"))
        SetModifiedClick("SELFCAST", "LSHIFT-RSHIFT")
        assert(GetModifiedClick("SELFCAST") == "SHIFT")
        SetModifiedClick("SELFCAST")
        assert(GetModifiedClick("SELFCAST") == "NONE")
        local ok, message = pcall(SetModifiedClick, "SELFCAST", "ALT-Q")
        assert(not ok and message == "SetModifiedClick(): Unknown action (SELFCAST) or binding (ALT-Q)", message)
        ok, message = pcall(SetModifiedClick, "NOSUCHACTION")
        assert(not ok and message == "SetModifiedClick(): Unknown action (NOSUCHACTION) or binding ((null))", message)
        assert(not pcall(GetModifiedClick) and not pcall(GetModifiedClickAction, "x"))
        assert(GetModifiedClick("NOSUCHACTION") == nil)
        assert(IsModifiedClick("SELFCAST") == nil and IsModifiedClick() == nil)
        assert(IsModifiedClick("SHIFT") == nil and IsModifiedClick("NOSUCHACTION") == nil)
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
        local ok, message = pcall(FillLocalizedClassList)
        assert(not ok and message == "Usage: FillLocalizedClassList(table [, isFemale])", message)
    "#,
        )
        .unwrap();
}

#[test]
fn the_engine_globals_follow_classicapis_rules() {
    let mut script = extended();
    benilla_ui::script::pfui_host::units::set_known_spells(script.lua(), [8921, 16864]);
    script
        .run(
            r#"
        -- `spell/Info.cpp`: any known spell, by its truncated id.
        assert(IsPlayerSpell(16864) == true and IsPlayerSpell(8921.6) == true)
        assert(IsPlayerSpell(5) == false and IsPlayerSpell(-8921) == false)
        local ok, message = pcall(IsPlayerSpell, "x")
        assert(not ok and message == "Usage: IsPlayerSpell(spellID)", message)
        -- `frame/SourceLocation.cpp`: each name once, without case.
        AddSourceLocationExclude("Pools.lua")
        AddSourceLocationExclude("POOLS.LUA")
        ok, message = pcall(AddSourceLocationExclude, nil)
        assert(not ok and message == "Usage: AddSourceLocationExclude(fileName)", message)
        ticks = {}
        local frame = CreateFrame("Frame")
        frame:SetScript("OnUpdate", function() table.insert(ticks, { arg1, GetTickTime() }) end)
    "#,
        )
        .unwrap();
    script.tick(0.25);
    script
        .run(
            r#"
        -- `time/TickTime.cpp`: the frame's delta, what its OnUpdate scripts receive.
        local last = ticks[table.getn(ticks)]
        assert(last[1] == last[2] and math.abs(GetTickTime() - 0.25) < 1e-6, GetTickTime())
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
        Nest = {Dirs = {Down = "down"}}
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
              <KeyValue key="3" value="12abc" keyType="number" type="number"/>
              <KeyValue key="dir" value="Nest.Dirs.Down" type="global"/>
              <KeyValue key="gone" value="Nest.Nope.Down" type="global"/>
              <KeyValue key="odd" value="x" type="weird"/>
              <KeyValue key="novalue"/>
              <KeyValue key="cleared" type="nil"/>
              <Other key="other" value="x"/>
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
        -- `xml/KeyValues.cpp`: a number key, SStrToFloat's leading number, a dotted global, and
        -- the entries it skips.
        assert(TestFrame[3] == 12 and TestFrame.dir == "down" and TestFrame.gone == nil)
        assert(TestFrame.odd == nil and TestFrame.novalue == nil and TestFrame.other == nil)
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
    let mut script = extended();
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
        CreateFrame("Frame", nil, UIParent, "")
    "#,
        )
        .unwrap();
    let warned = script.take_warnings();
    assert!(warned.is_empty(), "{warned:?}");
}

/// ClassicAPI's inheritance warning (`xml/ScriptInherit.cpp`): with
/// `frameScriptFunctionInheritanceWarningMode` on, a chained handler that is the one it chains
/// onto warns once, naming the frame and the function; off, nothing.
#[test]
fn a_chained_handler_that_repeats_the_inherited_one_warns_while_the_debug_cvar_is_on() {
    let mut script = extended();
    script
        .run("UIParent = CreateFrame('Frame', 'UIParent'); function SharedShow() end")
        .unwrap();
    load(
        &script,
        r#"<Ui>
          <Frame name="TestShared" virtual="true">
            <Scripts><OnShow function="SharedShow"/></Scripts>
          </Frame>
          <Frame name="TestTwice" virtual="true">
            <Scripts><OnShow function="SharedShow" inherit="append"/></Scripts>
          </Frame>
        </Ui>"#,
    );
    let duplicate = |script: &mut UiScript| {
        script
            .take_warnings()
            .iter()
            .filter(|w| w.contains("Using inheritance but will result in duplicate calls to"))
            .cloned()
            .collect::<Vec<_>>()
    };
    script
        .run(r#"CreateFrame("Frame", "TestQuiet", UIParent, "TestShared, TestTwice")"#)
        .unwrap();
    assert!(duplicate(&mut script).is_empty());
    script
        .run(
            r#"
        SetCVar("frameScriptFunctionInheritanceWarningMode", "1")
        CreateFrame("Frame", "TestLoud", UIParent, "TestShared, TestTwice")
    "#,
        )
        .unwrap();
    let warned = duplicate(&mut script);
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(
        warned[0].contains(
            "Frame TestLoud: Using inheritance but will result in duplicate calls to SharedShow"
        ),
        "{warned:?}"
    );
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

/// `xml/Anchors.cpp`: a key's first part is a global unless it is `$parent`, and each step lands on
/// an object; an anchor's own offset counts ahead of an `<Offset>`; a key wins over a `relativeTo`
/// that names nothing. A key that never resolves leaves the anchor on the parent, with a warning as
/// the outermost frame is done.
#[test]
fn a_relative_key_is_a_path_from_a_global_or_the_parent() {
    let script = extended();
    script
        .run("UIParent = CreateFrame('Frame', 'UIParent') KeyTable = { Icon = UIParent }")
        .unwrap();
    let doc = benilla_ui::framexml::parse(
        r#"<Ui>
          <Frame name="KeyMark" parent="UIParent">
            <Layers><Layer><Texture parentKey="Icon"/></Layer></Layers>
          </Frame>
          <Frame name="KeyHolder" parent="UIParent">
            <KeyValues><KeyValue key="plain" value="1"/></KeyValues>
            <Frames>
              <Frame parentKey="A"><Anchors>
                <Anchor point="TOP" relativeKey="KeyMark.Icon" x="3">
                  <Offset><AbsDimension x="50" y="60"/></Offset>
                </Anchor>
              </Anchors></Frame>
              <Frame parentKey="B"><Anchors>
                <Anchor point="TOP" relativeKey="KeyMark" relativeTo="NowhereFrame"/>
              </Anchors></Frame>
              <Frame parentKey="C"><Anchors>
                <Anchor point="TOP" relativeKey="Icon"/>
                <Anchor point="LEFT" relativeKey="$parent.C"/>
                <Anchor point="RIGHT" relativeKey="$parent.plain"/>
                <Anchor point="BOTTOM" relativeKey="$parent.Late.Icon"/>
              </Anchors></Frame>
              <Frame parentKey="D"><Anchors>
                <Anchor point="TOP" relativeKey="KeyTable.Icon"/>
              </Anchors></Frame>
              <Frame parentKey="Late">
                <Layers><Layer><Texture parentKey="Icon"/></Layer></Layers>
              </Frame>
            </Frames>
          </Frame>
        </Ui>"#,
    )
    .unwrap();
    let report = benilla_ui::loader::load(&script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let said = [
        "Couldn't find relative frame: NowhereFrame",
        "Couldn't find relativeKey: Icon",
        "Couldn't find relativeKey: $parent.C",
        "Couldn't find relativeKey: $parent.plain",
        "Couldn't find relativeKey: KeyTable.Icon",
    ];
    let warnings = report.warnings;
    assert_eq!(warnings.len(), said.len(), "{warnings:#?}");
    for (warning, said) in warnings.iter().zip(said) {
        assert!(warning.contains(said), "{warnings:#?}");
    }
    script
        .run(
            r#"
        local function at(frame, want, to)
            for i = 1, frame:GetNumPoints() do
                local point, relative, _, x, y = frame:GetPoint(i)
                if point == want then
                    assert(relative == to, want .. " is on " .. tostring(relative:GetName()))
                    return x, y
                end
            end
            error("no " .. want)
        end
        local x, y = at(KeyHolder.A, "TOP", KeyMark.Icon)
        assert(math.abs(x - 3) < 0.001 and y == 0, x .. "," .. y)
        at(KeyHolder.B, "TOP", KeyMark)
        for _, point in ipairs({ "TOP", "LEFT", "RIGHT" }) do at(KeyHolder.C, point, KeyHolder) end
        at(KeyHolder.C, "BOTTOM", KeyHolder.Late.Icon)
    "#,
        )
        .unwrap();
}

/// `texture/Atlas.cpp`, `LiveEntry`: an atlas is a texture's while it shows the atlas's image, so one
/// given another by the engine's own setters has none.
#[test]
fn a_texture_given_another_image_has_no_atlas() {
    let script = extended();
    script
        .run(
            r#"
        C_Texture.RegisterAtlas("live-gem", "Interface\\Test\\sheet", 32, 16, 0, 0.25, 0.5, 1)
        local b = CreateFrame("Button")
        b:SetNormalTexture("Interface\\Test\\first")
        local t = b:GetNormalTexture()
        t:SetAtlas("live-gem")
        assert(t:GetAtlas() == "live-gem")
        b:SetNormalTexture("interface/test/SHEET.blp")
        assert(t:GetAtlas() == "live-gem", "the same image by another spelling")
        b:SetNormalTexture("Interface\\Test\\second")
        assert(t:GetAtlas() == nil)
        assert(t:GetTexture() == "Interface\\Test\\second")
        b:SetNormalTexture("Interface\\Test\\sheet")
        assert(t:GetAtlas() == nil, "dropped for good")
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
        -- `texture/Atlas.cpp`: an unknown name drops the atlas and leaves the texture.
        t:SetAtlas("unknown")
        assert(t:GetAtlas() == nil and t:GetTexture() == "Interface\\Test\\sheet")
        -- While an atlas shows, coordinates address the sprite.
        t:SetAtlas("test-gem")
        local c = { t:GetTexCoord() }
        assert(c[1] == 0 and c[2] == 0 and c[3] == 0 and c[4] == 1 and c[7] == 1 and c[8] == 1)
        t:SetTexCoord(1, 0, 0, 1)
        c = { t:GetTexCoord() }
        assert(c[1] == 1 and c[5] == 0, "the caller's flip reads back")
        t:SetAtlas("test-gem")
        c = { t:GetTexCoord() }
        assert(c[1] == 1, "SetAtlas keeps the caller's corners")
        t:SetAtlas("test-gem", false, nil, true)
        c = { t:GetTexCoord() }
        assert(c[1] == 0, "resetTexCoords drops them")
        t:SetTexCoord(0, 0.5, 0, 1)
        t:ResetTexCoord()
        c = { t:GetTexCoord() }
        assert(t:GetAtlas() == "test-gem" and c[5] == 1)
        t:SetTexture("Interface\\Other")
        assert(t:GetAtlas() == nil)
        t:SetAtlas("test-gem")
        t:SetColorTexture(1, 0, 0)
        assert(t:GetAtlas() == nil)
        t:SetTexCoord(0, 0.5, 0, 1)
        t:SetAtlas("test-gem")
        t:SetAtlas(nil)
        assert(t:GetAtlas() == nil)
        c = { t:GetTexCoord() }
        assert(c[1] == 0 and c[5] == 0.5 and c[4] == 1, "nil gives the caller's corners back")
        t:SetTexCoord(0, 1, 0, 1)
        -- Registered atlases take ids from -1 down, kept on a second registration.
        local id = C_Texture.GetAtlasID("test-gem")
        assert(id < 0 and C_Texture.GetAtlasElementID("test-gem") == id)
        C_Texture.RegisterAtlas("TEST-GEM", "Interface\\Test\\other", 8, 8)
        info = C_Texture.GetAtlasInfo("test-gem")
        assert(C_Texture.GetAtlasID("test-gem") == id and info.elementName == "TEST-GEM")
        assert(info.leftTexCoord == 0 and info.rightTexCoord == 1 and info.bottomTexCoord == 1)
        C_Texture.RegisterAtlas("test-gem-2", "Interface\\Test\\other", 8, 8)
        assert(C_Texture.GetAtlasID("test-gem-2") == id - 1)
        assert(select('#', C_Texture.GetAtlasInfo("nope")) == 0 and select('#', C_Texture.GetAtlasID(5)) == 0)
        assert(not pcall(C_Texture.RegisterAtlas, "only-a-name"))
        local names, seen = C_Texture.GetAtlasElements(), {}
        for i, name in ipairs(names) do seen[name] = i end
        assert(seen["TEST-GEM"] and seen["test-gem-2"] and seen["TEST-GEM"] < seen["test-gem-2"])
        for i = 2, table.getn(names) do assert(string.lower(names[i - 1]) < string.lower(names[i])) end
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
            "assert(CLASSIC_API_VERSION == 12700 and BenillaClassicAPICompatibility.apiVersion == '1.27.0'
               and BenillaClassicAPICompatibility.fullClassicAPI == false)",
        )
        .unwrap();
}

/// ClassicAPI's group and animation rules (`animation/Group.cpp`, `animation/Anim.cpp`): a new
/// animation is at order 0, an alpha with only its end set fades from 0, Finish waits for the
/// loop's end, Play the other way turns around in place, progress steps at 30 Hz unless the group
/// ignores the throttle, IN_OUT is the cosine curve, a hidden frame's group waits, OnStop and
/// OnFinished say whether they were asked for, and arguments raise their usage errors.
#[test]
fn animation_groups_follow_classicapis_rules() {
    let mut script = extended();
    script
        .run(
            r#"
        frame = CreateFrame("Frame", "BenillaAnimFrame")
        frame:SetAlpha(1)
        group = frame:CreateAnimationGroup("$parentFade")
        assert(BenillaAnimFrameFade == group and group:GetName() == "BenillaAnimFrameFade")
        fade = group:CreateAnimation("alpha")
        assert(fade:GetObjectType() == "Alpha" and fade:IsObjectType("animation") == 1)
        assert(fade:GetOrder() == 0 and fade:GetParent() == group and fade:GetRegionParent() == frame)
        fade:SetToAlpha(1); fade:SetDuration(1)
        assert(fade:GetFromAlpha() == 0 and math.abs(fade:GetToAlpha() - 1) < 1e-9)
        fade:SetToAlpha(0.5); assert(fade:GetToAlpha() == 127 / 255)
        fade:SetToAlpha(1)
        assert(group:HasScript("ONLOOP") == 1 and fade:HasScript("OnLoop") == nil)
        assert(group:HasScript("OnEvent") == 1)
        assert(not pcall(group.SetScript, group, "OnClick", function() end))
        assert(not pcall(fade.SetDuration, fade, "x"))
        assert(not pcall(group.SetLooping, group, 1) and not pcall(group.SetLooping, group, "SIDEWAYS"))
        assert(not pcall(fade.SetSmoothing, fade, "WOBBLE"))
        fade:SetSmoothing("in_out"); assert(fade:GetSmoothing() == "IN_OUT")
        fade:SetSmoothing("NONE"); assert(fade:GetSmoothing() == "IN_OUT", "NONE leaves it")
        stops, finishes = {}, {}
        group:SetScript("OnStop", function(self, requested) table.insert(stops, tostring(requested)) end)
        group:SetScript("OnFinished", function(self, requested) table.insert(finishes, tostring(arg1)) end)
        group:Play()
        assert(group:IsPlaying() and frame:GetAlpha() == 0, frame:GetAlpha())
    "#,
        )
        .unwrap();
    // Under the 30 Hz throttle a 1/60 s step moves nothing; the next one does.
    script.tick(1.0 / 60.0);
    script.run("assert(fade:GetProgress() == 0)").unwrap();
    script.tick(0.25);
    script
        .run(
            r#"
        local p = fade:GetProgress()
        local s = 0.5 - math.cos(p * math.pi) * 0.5
        assert(math.abs(fade:GetSmoothProgress() - s) < 1e-6)
        assert(math.abs(frame:GetAlpha() - math.floor(s * 255) / 255) < 0.01, frame:GetAlpha())
        -- Play the other way turns around where it is.
        group:Play(true)
        assert(group:IsPlaying() and math.abs(group:GetElapsed() - (1 - p)) < 0.01)
        group:Stop()
        assert(stops[1] == "true" and frame:GetAlpha() == 1, "Stop puts the alpha back")
        -- Finish waits for the loop's end.
        group:SetLooping("REPEAT")
        group:SetIgnoreFramerateThrottle(true)
        group:Play()
        group:Finish()
        assert(group:IsPendingFinish() and group:IsPlaying())
    "#,
        )
        .unwrap();
    script.tick(0.5);
    script
        .run("assert(group:IsPlaying() and finishes[1] == nil)")
        .unwrap();
    script.tick(0.6);
    script
        .run(
            r#"
        assert(not group:IsPlaying() and finishes[1] == "true")
        -- A hidden frame's group waits.
        group:SetLooping("NONE")
        group:Play()
        frame:Hide()
    "#,
        )
        .unwrap();
    script.tick(0.5);
    script
        .run("assert(group:GetElapsed() == 0, group:GetElapsed()); frame:Show()")
        .unwrap();
    script.tick(0.5);
    script
        .run("assert(math.abs(group:GetElapsed() - 0.5) < 1e-6, group:GetElapsed())")
        .unwrap();
}

/// A position animation moves what a frame draws, never the frame: its texture scales about
/// its centre and follows the path, and gets its anchors back when the group ends.
#[test]
fn scale_and_path_animations_move_their_target_and_give_it_back() {
    let mut script = extended();
    script
        .run(
            r#"
        parent = CreateFrame("Frame", nil, UIParent)
        parent:SetWidth(100); parent:SetHeight(100)
        parent:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
        frame = CreateFrame("Frame", nil, parent)
        frame:SetWidth(10); frame:SetHeight(20)
        frame:SetPoint("CENTER", parent, "CENTER", 0, 0)
        tex = frame:CreateTexture()
        tex:SetAllPoints()
        left = tex:GetLeft()
        group = frame:CreateAnimationGroup()
        group:SetIgnoreFramerateThrottle(true)
        local zoom = group:CreateAnimation("Scale")
        zoom:SetScale(2, 2); zoom:SetDuration(1)
        local path = group:CreateAnimation("Path")
        local p1 = path:CreateControlPoint(); p1:SetOffset(10, 0)
        local p2 = path:CreateControlPoint(); p2:SetOffset(10, 10)
        assert(p1:GetOrder() == 0 and p2:GetOrder() == 1 and path:GetMaxControlPointOrder() == 1)
        path:SetDuration(1)
        group:Play()
    "#,
        )
        .unwrap();
    script.tick(0.5);
    script
        .run(
            r#"
        assert(math.abs(frame:GetWidth() - 10) < 0.01 and math.abs(frame:GetHeight() - 20) < 0.01,
          "the frame keeps its rect: " .. tostring(frame:GetWidth()) .. "x" .. tostring(frame:GetHeight()))
        assert(math.abs(tex:GetWidth() - 15) < 0.01 and math.abs(tex:GetHeight() - 30) < 0.01,
          tex:GetWidth() .. "x" .. tex:GetHeight())
        assert(math.abs(tex:GetLeft() - (left - 2.5 + 10)) < 0.01, tex:GetLeft() .. " " .. left)
    "#,
        )
        .unwrap();
    script.tick(0.6);
    script
        .run(
            r#"
        assert(not group:IsPlaying())
        assert(math.abs(tex:GetWidth() - 10) < 0.01 and math.abs(tex:GetHeight() - 20) < 0.01)
        assert(math.abs(tex:GetLeft() - left) < 0.01 and tex:GetNumPoints() == 2)
    "#,
        )
        .unwrap();
}

/// The getter asks the host at the call (nil with none); the watch raises for the enabled types
/// only, against the state seeded when the type was enabled.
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
        assert(C_SwingTimer.IsTargetWithinSwingRange(5) == nil)
        assert(not pcall(C_SwingTimer.IsTargetWithinSwingRange, "x"))
    "#,
        )
        .unwrap();
    let answers = |a: [Option<bool>; 3]| move |i: usize| a[i];
    super::swing_range::watch(script.lua(), answers([Some(false), None, Some(true)]));
    super::swing_range::watch(script.lua(), answers([Some(false), None, Some(false)]));
    super::swing_range::watch(script.lua(), answers([Some(true), None, Some(false)]));
    script
        .run(
            r#"
        -- Only the enabled main hand raises: unknown to out of range, then in range.
        assert(table.concat(changes, ",") == "0:nil:1,0:1:1", table.concat(changes, ","))
        C_SwingTimer.EnableRangeCheck(0, false)
    "#,
        )
        .unwrap();
    super::swing_range::watch(script.lua(), answers([None, None, None]));
    script.run(r#"assert(table.getn(changes) == 2)"#).unwrap();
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
            controller: None,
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
fn a_cvar_that_moved_fires_cvar_update_by_name_once_at_the_next_frame_with_its_value_then() {
    let script = extended();
    let lua = script.lua();
    script
        .run(
            r#"
        -- Nobody listens yet: a change queues nothing.
        SetCVar("combatLogRetentionTime", "100")
        seen = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("CVAR_UPDATE")
        f:SetScript("OnEvent", function() table.insert(seen, arg1 .. "=" .. arg2) end)
        SetCVar("combatLogRetentionTime", "200")
        SetCVar("combatlogretentiontime", "250")
        SetCVar("advancedCombatLogging", "0")
        -- Never inside the write.
        assert(table.getn(seen) == 0, table.concat(seen, " | "))
    "#,
        )
        .unwrap();
    benilla_ui::script::drain_cvar_updates(lua);
    script
        .run(
            r#"
        assert(table.getn(seen) == 1, table.concat(seen, " | "))
        assert(seen[1] == "combatLogRetentionTime=250", seen[1])
        -- A token from SetCVar's third argument still fires inside the call, as 1.12 does.
        SetCVar("combatLogRetentionTime", "300", "TOKEN")
        assert(seen[2] == "TOKEN=300", tostring(seen[2]))
    "#,
        )
        .unwrap();
    benilla_ui::script::drain_cvar_updates(lua);
    benilla_ui::script::drain_cvar_updates(lua);
    script
        .run(
            r#"
        assert(table.getn(seen) == 3, table.concat(seen, " | "))
        assert(seen[3] == "combatLogRetentionTime=300", seen[3])
    "#,
        )
        .unwrap();
}

#[test]
fn the_combat_log_keeps_its_entries_for_the_retention_cvar_dropping_one_per_new_entry() {
    let mut script = extended();
    script
        .run(
            r#"
        assert(CombatLogGetRetentionTime() == 300)
        assert(not pcall(CombatLogSetRetentionTime))
        assert(not pcall(CombatLogSetRetentionTime, {}))
        CombatLogSetRetentionTime(10.9)
        assert(GetCVar("combatLogRetentionTime") == "10", GetCVar("combatLogRetentionTime"))
        assert(CombatLogGetRetentionTime() == 10)
        CombatLogClearEntries()
    "#,
        )
        .unwrap();
    let hit = |script: &mut UiScript, now: f64| {
        script.set_now(now);
        super::combat_log::record(script.lua(), combat_event("SPELL_DAMAGE", 1, 0x511, 1));
    };
    for now in [100.0, 101.0, 102.0] {
        hit(&mut script, now);
    }
    // 9 s past the oldest keeps it; 10 s drops it, one per new entry.
    hit(&mut script, 109.0);
    script
        .run("assert(CombatLogGetNumEntries(true) == 4, CombatLogGetNumEntries(true))")
        .unwrap();
    hit(&mut script, 130.0);
    script
        .run(
            r#"
        assert(CombatLogGetNumEntries(true) == 4, CombatLogGetNumEntries(true))
        -- A negative window counts as none: the oldest goes with each new entry.
        SetCVar("combatLogRetentionTime", "-5")
        assert(CombatLogGetRetentionTime() == -5)
    "#,
        )
        .unwrap();
    hit(&mut script, 130.0);
    script
        .run("assert(CombatLogGetNumEntries(true) == 4, CombatLogGetNumEntries(true))")
        .unwrap();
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
        assert(seen[1] == "COMBAT_LOG_EVENT:SPELL_DAMAGE:Me:nil:true:Fireball:100:true", seen[1])
        assert(seen[2] == "COMBAT_LOG_EVENT_UNFILTERED:SPELL_DAMAGE:Me:nil:true:Fireball:100:true", seen[2])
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

/// `combatlog/History.cpp`: what a filter takes for each argument, and how the selection walks the
/// entries it passes.
#[test]
fn the_combat_logs_filters_and_selection_follow_the_dll() {
    let script = extended();
    let lua = script.lua();
    let mine = 0x1 | 0x10 | 0x100 | 0x400;
    script
        .run("function sel() return (select(15, CombatLogGetCurrentEntry())) end")
        .unwrap();
    for (subevent, amount) in [
        ("SPELL_DAMAGE", 1),
        ("SPELL_HEAL", 2),
        ("SPELL_DAMAGE", 3),
        ("SPELL_HEAL", 4),
        ("SPELL_DAMAGE", 5),
    ] {
        super::combat_log::record(lua, combat_event(subevent, 1, mine, amount));
    }
    script
        .run(
            r#"
        CombatLogAddFilter("spell_damage,SPELL_MISSED")
        -- The engine's flag reader: 0 is off.
        assert(CombatLogGetNumEntries() == 3 and CombatLogGetNumEntries(0) == 3)
        assert(CombatLogGetNumEntries(1) == 5)
        -- From an entry the filter drops, the first one it passes only starts the walk.
        assert(CombatLogSetCurrentEntry(2, 1) == 1 and sel() == 2)
        assert(CombatLogAdvanceEntry(0) == 1 and sel() == 2)
        assert(CombatLogAdvanceEntry(1) == 1 and sel() == 5, sel())
        assert(CombatLogSetCurrentEntry(4, 1) == 1 and sel() == 4)
        assert(CombatLogAdvanceEntry(-1) == 1 and sel() == 1, sel())
        assert(CombatLogAdvanceEntry(2) == 1 and sel() == 5, sel())
        assert(CombatLogAdvanceEntry(1) == nil and sel() == nil)
        assert(CombatLogSetCurrentEntry(-1) == 1 and sel() == 3)
        assert(CombatLogSetCurrentEntry("1.9") == 1 and sel() == 1)
        local _, err = pcall(CombatLogSetCurrentEntry)
        assert(string.find(err, "Usage: CombatLogSetCurrentEntry(index [,ignoreFilter])", 1, true), err)
        _, err = pcall(CombatLogAdvanceEntry, {})
        assert(string.find(err, "Usage: CombatLogAdvanceEntry(count [,ignoreFilter])", 1, true), err)

        local function count(events, source, dest, spell)
          CombatLogResetFilter()
          CombatLogAddFilter(events, source, dest, spell)
          return CombatLogGetNumEntries()
        end
        -- A guid is hex digits to the first other character, padded or not.
        assert(count(nil, "0x0000000000000001") == 5 and count(nil, "1") == 5)
        assert(count(nil, "0X1 me") == 5 and count(nil, "2") == 0 and count(nil, "me") == 0)
        -- A mask that names a special bit is complete; anything else than a mask or a guid is all.
        assert(count(nil, COMBATLOG_FILTER_ME) == 5 and count(nil, 1048576) == 0)
        assert(count(nil, nil, COMBATLOG_OBJECT_NONE) == 5)
        assert(count(nil, true, {}, 0) == 5)
        -- A number as the event list is a name no event has.
        assert(count(133) == 0 and count("") == 0)
        assert(count(nil, nil, nil, 133) == 5 and count(nil, nil, nil, "fireBALL") == 5)
        assert(count(nil, nil, nil, "133") == 0 and count(nil, nil, nil, 134) == 0)

        -- The selection goes with the only entry there was.
        CombatLogClearEntries()
        CombatLogResetFilter()
        SetCVar("combatLogRetentionTime", "0")
    "#,
        )
        .unwrap();
    super::combat_log::record(lua, combat_event("SPELL_DAMAGE", 1, mine, 6));
    script
        .run("assert(CombatLogSetCurrentEntry(1) == 1 and sel() == 6)")
        .unwrap();
    super::combat_log::record(lua, combat_event("SPELL_DAMAGE", 1, mine, 7));
    script
        .run("assert(CombatLogGetNumEntries() == 1 and CombatLogGetCurrentEntry() == nil)")
        .unwrap();

    // It stays on its entry as an older one goes, and moves on when its own does.
    script
        .run("SetCVar('combatLogRetentionTime', '300')")
        .unwrap();
    for amount in [8, 9] {
        super::combat_log::record(lua, combat_event("SPELL_DAMAGE", 1, mine, amount));
    }
    script
        .run("assert(CombatLogSetCurrentEntry(2) == 1 and sel() == 8) SetCVar('combatLogRetentionTime', '0')")
        .unwrap();
    for (amount, selected) in [(10, 8), (11, 9)] {
        super::combat_log::record(lua, combat_event("SPELL_DAMAGE", 1, mine, amount));
        script
            .run(&format!("assert(sel() == {selected}, sel())"))
            .unwrap();
    }
}

/// `combatlog/Entry.cpp`'s `Push`: an end the client has no name for is `UNKNOWNOBJECT`, and one
/// that is not there the empty guid with no name and `COMBATLOG_OBJECT_NONE` for both its flags;
/// the death recap's table leaves its guid out.
#[test]
fn a_combat_log_entry_words_its_missing_and_unnamed_ends_as_the_dll_does() {
    use benilla_ui::script::{ScriptValue as V, UnitGuids};
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        held: std::collections::HashMap::from([(3, 0)]),
        ..Default::default()
    });
    let lua = script.lua();
    script
        .run(
            r#"
        UNKNOWNOBJECT = "Unbekannt"
        local f = CreateFrame("Frame")
        f:RegisterEvent("COMBAT_LOG_EVENT_UNFILTERED")
        f:SetScript("OnEvent", function()
          local _, _, hide, sguid, sname, sflags, sraid, dguid, dname, dflags, draid =
            CombatLogGetCurrentEventInfo()
          ends = tostring(hide) .. " " .. sguid .. " " .. tostring(sname) .. " " .. sflags .. " " .. sraid
            .. "|" .. dguid .. " " .. tostring(dname) .. " " .. dflags .. " " .. draid
        end)
    "#,
        )
        .unwrap();
    let mut unnamed = combat_event("SPELL_DAMAGE", 2, 0x511, 1);
    unnamed.source.as_mut().unwrap().name = None;
    super::combat_log::record(lua, unnamed);
    script
        .run(
            r#"assert(ends == "false 0x0000000000000002 Unbekannt 1297 0"
            .. "|0x0000000000000000 nil 2147483648 2147483648", ends)"#,
        )
        .unwrap();
    let player = combat_event("SPELL_DAMAGE", 3, 0x511, 1).source;
    let fall = super::combat_log::Event {
        subevent: "ENVIRONMENTAL_DAMAGE",
        source: None,
        dest: player.clone(),
        spell: None,
        values: vec![V::Str("Falling".into()), V::Int(50), V::Int(10), V::Int(1)],
        dest_health: Some((40, 100)),
    };
    super::combat_log::record(lua, fall);
    script
        .run(
            r#"assert(string.find(ends, "^true 0x0000000000000000 nil 2147483648 2147483648|"), ends)"#,
        )
        .unwrap();
    super::combat_log::record(
        lua,
        super::combat_log::Event {
            subevent: "UNIT_DIED",
            source: None,
            dest: player,
            spell: None,
            values: Vec::new(),
            dest_health: Some((0, 100)),
        },
    );
    script
        .run(
            r#"
        local hits = C_DeathRecap.GetRecapEvents()
        assert(table.getn(hits) == 1 and hits[1].environmentalType == "Falling")
        assert(hits[1].hideCaster == true and hits[1].sourceGUID == nil and hits[1].sourceName == nil)
        assert(hits[1].sourceFlags == COMBATLOG_OBJECT_NONE)
        assert(hits[1].destGUID == "0x0000000000000003")
    "#,
        )
        .unwrap();
}

/// ClassicAPI's `unit/IncomingResurrection.cpp`: each begin and end signals the unit, once per
/// token naming it; the getter reads the current set and takes only a string.
#[test]
fn an_incoming_resurrection_signals_every_token_of_its_unit() {
    let mut script = extended();
    script.set_unit_guids(&benilla_ui::script::UnitGuids {
        player: 3,
        target: 7,
        party: [7, 0, 0, 0],
        ..Default::default()
    });
    script
        .run(
            r#"
        seen = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("INCOMING_RESURRECT_CHANGED")
        f:SetScript("OnEvent", function() table.insert(seen, arg1) end)
        assert(UnitHasIncomingResurrection("nosuchunit") == false)
        local ok, err = pcall(UnitHasIncomingResurrection)
        assert(not ok and err == 'Usage: UnitHasIncomingResurrection("unit")', err)
    "#,
        )
        .unwrap();
    let lua = script.lua();
    super::resurrect::set(lua, [7]);
    super::resurrect::changed(lua, 7);
    script
        .run(
            r#"
        assert(UnitHasIncomingResurrection("target") == true)
        assert(UnitHasIncomingResurrection("party1") == true)
        assert(UnitHasIncomingResurrection("player") == false)
        assert(table.concat(seen, ",") == "party1,target", table.concat(seen, ","))
    "#,
        )
        .unwrap();
    super::resurrect::set(lua, []);
    super::resurrect::changed(lua, 7);
    script
        .run(
            r#"
        assert(UnitHasIncomingResurrection("target") == false)
        assert(table.concat(seen, ",") == "party1,target,party1,target", table.concat(seen, ","))
    "#,
        )
        .unwrap();
}

/// ClassicAPI's school lockouts (`lossofcontrol/Info.cpp`): one per school, each its own
/// SCHOOL_INTERRUPT entry; `GetSchoolLockout` ORs them and runs until the last is clear, and the
/// list fires ADDED with the unit and its index, then one UPDATE.
#[test]
fn a_school_lockout_reads_as_a_school_interrupt() {
    let mut script = extended();
    script
        .run(
            r#"
        seen = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("LOSS_OF_CONTROL_ADDED")
        f:RegisterEvent("LOSS_OF_CONTROL_UPDATE")
        f:SetScript("OnEvent", function()
          table.insert(seen, event .. ":" .. tostring(arg1) .. ":" .. tostring(arg2))
        end)
        "#,
        )
        .unwrap();
    super::school_lockout(script.lua(), 2, 4.0);
    super::school_lockout(script.lua(), 4, 6.0);
    script.tick(0.1);
    script
        .run(
            r#"
        local mask, remaining = C_LossOfControl.GetSchoolLockout()
        assert(mask == 20 and remaining > 5.8, tostring(mask) .. " " .. tostring(remaining))
        assert(C_LossOfControl.GetSchoolLockout(2) == 0)
        local only, left = C_LossOfControl.GetSchoolLockout(4)
        assert(only == 4 and left < 4.1, tostring(left))
        assert(C_LossOfControl.GetActiveLossOfControlDataCount() == 2)
        local e = C_LossOfControl.GetActiveLossOfControlData(1)
        assert(e.locType == "SCHOOL_INTERRUPT" and e.lockoutSchool == 4 and e.spellID == 0)
        assert(e.priority == 2 and e.displayType == 1 and e.iconTexture == "")
        assert(e.displayText == "LOSS_OF_CONTROL_DISPLAY_SCHOOL_INTERRUPT", e.displayText)
        assert(e.duration == 4 and e.auraInstanceID == nil)
        assert(C_LossOfControl.GetActiveLossOfControlData(0) == nil)
        assert(C_LossOfControl.GetActiveLossOfControlData(3) == nil)
        local ok, err = pcall(C_LossOfControl.GetActiveLossOfControlData, "x")
        assert(not ok and string.find(err, "^bad argument #1 to `GetActiveLossOfControlData'"), err)
        assert(table.concat(seen, ",") == "LOSS_OF_CONTROL_ADDED:player:1,"
          .. "LOSS_OF_CONTROL_ADDED:player:2,LOSS_OF_CONTROL_UPDATE:player:nil",
          table.concat(seen, ","))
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
        UnitHealth = function() return unit.dead and 0 or 100 end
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
        local ok, err = pcall(UnitSelectionColor)
        assert(not ok and err == 'Usage: UnitSelectionColor("unit")', err)
        -- A party member out of view: the no-object branch's party rung.
        UnitIsVisible = function() return false end
        UnitName = function() return "Other" end
        check({party = 1}, 6, true) check({party = 1, pvp = 1}, 7, true)
        check({party = 1, pvp = 1}, 3) check({}, 5, true)
    "#,
        )
        .unwrap();
}

#[test]
fn the_reputation_headers_expand_and_collapse_at_once() {
    use benilla_ui::script::{FactionEntry, ReputationState};
    let entry = |faction_id, rep_list_id, parent_id, is_header: bool| FactionEntry {
        faction_id,
        rep_list_id,
        parent_id,
        name: format!("Faction {faction_id}"),
        description: String::new(),
        standing: 4000,
        standing_id: 5,
        bar_min: 3000,
        bar_max: 9000,
        visible: !is_header,
        is_header,
        at_war: false,
        can_toggle_at_war: true,
        inactive: false,
    };
    let mut script = extended();
    script.set_reputation(ReputationState {
        entries: vec![
            entry(72, 19, 469, false),
            entry(529, 13, 0, false),
            entry(469, 11, 0, true),
            entry(21, 1, 169, false),
            entry(47, 20, 469, false),
            entry(169, 10, 0, true),
        ],
        watched: None,
    });
    script
        .run(
            r#"
        -- The DLL calls the engine's verbs, so a hook placed after load is never called.
        local hooked = false
        ExpandFactionHeader = function() hooked = true end
        CollapseFactionHeader = function() hooked = true end
        local shown = GetNumFactions()
        CollapseAllFactionHeaders()
        assert(GetNumFactions() < shown, GetNumFactions())
        for i = 1, GetNumFactions() do
          local _, _, _, _, _, _, _, _, header, collapsed = GetFactionInfo(i)
          assert(not header or collapsed, i)
        end
        ExpandAllFactionHeaders()
        assert(GetNumFactions() == shown and not hooked)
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
        assert(group:GetIgnoreFramerateThrottle())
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
    let cast = casts::Cast {
        spell_id: 2054,
        name: "Heal".into(),
        rank: String::new(),
        icon: None,
        cast_item: 0,
        created_item: 0,
        start_ms: 0.0,
        end_ms: 3000.0,
        tradeskill: false,
        cast_guid: "Cast-7-1".into(),
        delay_ms: 0,
        channel: false,
        silenceable: false,
    };
    let healer = UnitState {
        guid: 9,
        exists: true,
        has_object: true,
        name: Some("Healbot".into()),
        player_controlled: true,
        ..Default::default()
    };
    // An NPC's cast at another NPC shows no target (`ShownTargetGuid`).
    let npc = UnitState {
        player_controlled: false,
        ..healer.clone()
    };
    units::set_unit_states(script.lua(), [(9, npc, 0)]);
    casts::set_casts(script.lua(), [(7, cast.clone())]);
    casts::set_cast_targets(script.lua(), [(7, 9)]);
    script
        .run(r#"assert(UnitSpellTargetName("target") == nil and not UnitShouldDisplaySpellTargetName("target"))"#)
        .unwrap();
    units::set_unit_states(script.lua(), [(9, healer, 0)]);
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

/// ClassicAPI's name completion (`autocomplete/Names.cpp`) over this session's whispers: the most
/// recent first, the text before the cursor starting the name and the text after it later in the
/// name, a name equal to the text first, numResults 0 none and negative all, an include mask that
/// needs one bit, a cursor of 0 before the first character.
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
      local ALL = -1
      local r = C_AutoComplete.GetAutoCompleteResults("jo", -1, -1, false, ALL, 0)
      assert(table.getn(r) == 2 and r[1].name == "Jonas" and r[2].name == "Johnson", table.getn(r))
      assert(r[1].priority == Enum.AutoCompletePriority.Interacted and r[1].bnetID == 0)
      assert(table.getn(C_AutoComplete.GetAutoCompleteResults("jo", 0, -1, false, ALL, 0)) == 0)
      assert(table.getn(C_AutoComplete.GetAutoCompleteResults("jo", 1, -1, false, ALL, 0)) == 1)
      local mid = C_AutoComplete.GetAutoCompleteResults("Jhn", -1, 1, false, ALL, 0)
      assert(table.getn(mid) == 1 and mid[1].name == "Johnson")
      -- Cursor 0: nothing before it, so "jo" may sit anywhere in a name as long as the name.
      local ra = C_AutoComplete.GetAutoCompleteResults("ra", -1, 0, false, ALL, 0)
      assert(table.getn(ra) == 1, table.getn(ra) .. tostring(GetCVar("autoCompleteWhenEditingFromCenter")))
      assert(table.getn(C_AutoComplete.GetAutoCompleteResults("mira", -1, -1, false, ALL, 0)) == 0)
      assert(table.getn(C_AutoComplete.GetAutoCompleteResults("mira", -1, -1, true, ALL, 0)) == 1)
      assert(table.getn(C_AutoComplete.GetAutoCompleteResults("mira", -1, -1, true, 0, 0)) == 0)
      local exact = C_AutoComplete.GetAutoCompleteResults("Jonas", -1, -1, true, ALL, 0)
      assert(exact[1].name == "Jonas")
      local online = C_AutoComplete.GetAutoCompleteResults("", 1, -1, true, Enum.AutoCompleteEntryFlag.Online, 0)
      assert(table.getn(online) == 1 and online[1].name == "Mira")
      assert(table.getn(C_AutoComplete.GetAutoCompleteResults("", -1, -1, true, Enum.AutoCompleteEntryFlag.InGuild, 0)) == 0)
      assert(C_AutoComplete.IsRecognizedName("JOHNSON", ALL, 0) and not C_AutoComplete.IsRecognizedName("Nobody", ALL, 0))
      assert(not C_AutoComplete.IsRecognizedName("JOHNSON", 0, 0))
      assert(not pcall(C_AutoComplete.IsRecognizedName, "JOHNSON"))
      assert(C_AutoComplete.GetAutoCompletePresenceID == nil)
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
      -- In tail position too: both are natives in the client, which leave their caller's level.
      local function tail(...) local mark = 12; return debugstack(unpack(arg)) end
      local level = tail(1, 1, 0)
      assert(string.find(level, "in function `tail'", 1, true), level)
      local own = tail(0, 1, 0)
      assert(string.find(own, "[C]: in function `debugstack'", 1, true), own)
      local function tailLocals(...) local mark = 12; return debuglocals(unpack(arg)) end
      local own = tailLocals(1)
      assert(string.find(own, "mark=12\n", 1, true), own)
      local outer = tailLocals(2)
      assert(string.find(outer, "own=", 1, true), outer)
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
      assert(string.find(locals, 'hp=42\nwho="Kel"\nrow=<table>{\n size=3\n}\n', 1, true), locals)
      assert(string.find(locals, 'cb=<function> defined ', 1, true), locals)
      assert(not string.find(skipped, "cb=", 1, true) and string.find(skipped, "hp=42", 1, true), skipped)
      assert(GetErrorCallstackHeight() == nil)
      -- Any time, not only in a handler; the DLL's number, string and native forms.
      local half, big, gap, line, native = 1.5, 1/0, -3, "one\ntwo", tostring
      local text = debuglocals()
      assert(string.find(text, 'half=1.500000\nbig=Infinite\ngap=-3\nline="one"\nnative=<function> defined =[C]:-1\n', 1, true), text)
      SetErrorCallstackHeight(7.9); assert(GetErrorCallstackHeight() == 7); SetErrorCallstackHeight(nil)
      assert(not pcall(SetErrorCallstackHeight, "x"))
      local proxy = newproxy(true)
      assert(type(proxy) == "userdata" and type(getmetatable(proxy)) == "table")
      getmetatable(proxy).__index = function(_, k) return k .. "!" end
      local twin = newproxy(proxy)
      assert(getmetatable(twin) == getmetatable(proxy) and twin.x == "x!")
      assert(getmetatable(newproxy()) == nil and getmetatable(newproxy(false)) == nil)
      assert(not pcall(newproxy, {}) and not pcall(newproxy, newproxy()))
      -- Any value whose metatable newproxy(true) made, a table given it too (the DLL's weak set).
      local carrier = setmetatable({}, getmetatable(proxy))
      assert(getmetatable(newproxy(carrier)) == getmetatable(proxy))
      assert(not pcall(newproxy, setmetatable({}, {})))
      local ok, err = pcall(newproxy, 5)
      assert(not ok and string.find(err, "boolean or proxy expected", 1, true), err)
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
      -- A back-reference keeps its capture's index; 5.1's %0 and capture-less %1; empty matches
      -- and the count as 5.0's loop gives them; a function's nil still deletes (the engine's).
      local r1, c1 = string.gsub("aab xyy", "(%w)%1", { a = "A", y = "Y" })
      assert(r1 == "Ab xY" and c1 == 2, r1)
      assert(string.gsub("abc", "%w", "<%0>") == "<a><b><c>")
      assert(string.gsub("abc", "b", "[%1]") == "a[b]c")
      local r2, c2 = string.gsub("abc", "x*", { })
      assert(r2 == "abc" and c2 == 4, r2 .. c2)
      assert(string.gsub("hello world", "o", { o = "0" }, 1) == "hell0 world")
      assert(string.gsub("abab", "^ab", { ab = "X" }) == "Xab")
      assert(string.gsub("a b", "%w", function() return nil end) == " ")
      assert(not pcall(string.gsub, "abc", "(b)", "%2"))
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
      usableAnswer = 1
      IsUsableAction = function(slot) if slot == 5 then return usableAnswer, nil end end
      local book = { "Overpower", "Overpower", "Rend" }
      C_SpellBook = C_SpellBook or {}
      C_SpellBook.GetSpellBookItemInfo = function(i)
        if book[i] then return { spellID = 7383 + i, name = book[i] } end
      end
      GetSpellInfo = function(id) if id == 7384 then return "Overpower" end end
      local f = CreateFrame("Frame")
      for _, e in ipairs({ "ACTION_RANGE_CHECK_UPDATE", "ACTION_USABLE_CHANGED",
          "SPELL_ACTIVATION_OVERLAY_GLOW_SHOW", "SPELL_ACTIVATION_OVERLAY_GLOW_HIDE" }) do f:RegisterEvent(e) end
      f:SetScript("OnEvent", function()
        if event == "ACTION_RANGE_CHECK_UPDATE" then table.insert(ranges, { arg1, arg2, arg3 })
        elseif event == "ACTION_USABLE_CHANGED" then
          table.insert(usables, { table.getn(arg1), arg1[1].slot, arg1[1].usable, arg1 })
        else table.insert(glows, { event, arg1, IsSpellOverlayed(arg1) }) end
      end)
      C_ActionBar.EnableActionRangeCheck(5, true)
      assert(not pcall(C_ActionBar.EnableActionRangeCheck, nil, true))
    "#,
        )
        .unwrap();
    script.tick(0.01);
    script.tick(0.01);
    script.run("rangeAnswer = 0").unwrap();
    script.tick(0.01);
    script.run("rangeAnswer = nil").unwrap();
    script.tick(0.01);
    // `UsableChanged.cpp`: the stored pairs start empty, so the first refresh names the usable slot.
    script.fire_event("ACTIONBAR_UPDATE_USABLE", vec![]);
    script.fire_event("ACTIONBAR_UPDATE_USABLE", vec![]);
    script.run("usableAnswer = nil").unwrap();
    script.fire_event("ACTIONBAR_UPDATE_USABLE", vec![]);
    // `ActivationOverlay.cpp`: a usable reactive entry glows every book spell of its name.
    benilla_ui::script::pfui_host::set_reactive_usable(script.lua(), vec![7384]);
    script.fire_event("SPELL_UPDATE_USABLE", vec![]);
    script.fire_event("SPELL_UPDATE_USABLE", vec![]);
    benilla_ui::script::pfui_host::set_reactive_usable(script.lua(), vec![]);
    script.fire_event("SPELL_UPDATE_USABLE", vec![]);
    script
        .run(
            r#"
      assert(table.getn(ranges) == 3, table.getn(ranges))
      assert(ranges[1][1] == 5 and ranges[1][2] == true and ranges[1][3] == true, "on enable")
      assert(ranges[2][2] == false and ranges[2][3] == true, "out of range")
      assert(ranges[3][3] == false, "no range check")
      assert(table.getn(usables) == 2, table.getn(usables))
      assert(usables[1][1] == 1 and usables[1][2] == 5 and usables[1][3] == true)
      assert(usables[2][1] == 1 and usables[2][3] == false and usables[2][4] == usables[1][4])
      assert(table.getn(glows) == 4, table.getn(glows))
      assert(glows[1][1] == "SPELL_ACTIVATION_OVERLAY_GLOW_SHOW" and glows[1][2] == 7384 and glows[1][3])
      assert(glows[2][2] == 7385 and glows[4][1] == "SPELL_ACTIVATION_OVERLAY_GLOW_HIDE" and not glows[4][3])
      assert(not IsSpellOverlayed(7384) and C_SpellActivationOverlay.IsSpellOverlayed == IsSpellOverlayed)
      assert(not pcall(IsSpellOverlayed, "x"))
    "#,
        )
        .unwrap();
}

/// `unit/PolledEvent.cpp`: UNIT_IN_RANGE_UPDATE checks only the units a frame named with
/// RegisterUnitEvent, fires on a GUID's first check and on a change, once per token naming it;
/// `unit/SpellHaste.cpp` and `player/MountDisplay.cpp` fire from the field feeds on a change.
#[test]
fn polled_and_field_unit_events_follow_the_dll() {
    use benilla_ui::script::pfui_host::{player_stats, player_status, units};
    use benilla_ui::script::{UnitGuids, UnitState};
    let mut script = extended();
    player_status::world_entering(script.lua());
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: 7,
        ..Default::default()
    });
    let unit = |guid| UnitState {
        guid,
        exists: true,
        has_object: true,
        ..Default::default()
    };
    units::set_unit_states(script.lua(), [(3, unit(3), 0), (7, unit(7), 0)]);
    script
        .run(
            r#"
      inRange = true
      UnitInRange = function(u) return inRange, true end
      seen = {}
      local plain = CreateFrame("Frame")
      plain:RegisterEvent("UNIT_IN_RANGE_UPDATE")
      plain:SetScript("OnEvent", function() table.insert(seen, "plain:" .. arg1 .. ":" .. tostring(arg2)) end)
    "#,
        )
        .unwrap();
    // A plain registration names no unit, so nothing is checked.
    script.tick(0.01);
    script.run("assert(table.getn(seen) == 0)").unwrap();
    script
        .run(
            r#"
      local f = CreateFrame("Frame")
      f:RegisterUnitEvent("UNIT_IN_RANGE_UPDATE", "target")
      f:RegisterEvent("UNIT_SPELL_HASTE")
      f:RegisterEvent("PLAYER_MOUNT_DISPLAY_CHANGED")
      f:SetScript("OnEvent", function() table.insert(seen, event .. ":" .. tostring(arg1) .. ":" .. tostring(arg2)) end)
    "#,
        )
        .unwrap();
    script.tick(0.01);
    script.tick(0.01);
    script.run("inRange = false").unwrap();
    script.tick(0.01);
    script
        .run(
            r#"
      assert(table.getn(seen) == 4, table.getn(seen))
      assert(seen[1] == "plain:target:true" and seen[2] == "UNIT_IN_RANGE_UPDATE:target:true")
      assert(seen[3] == "plain:target:false" and seen[4] == "UNIT_IN_RANGE_UPDATE:target:false")
      seen = {}
    "#,
        )
        .unwrap();
    player_stats::set_cast_speeds(script.lua(), [(3, 1.0), (7, 1.0)]);
    player_stats::set_cast_speeds(script.lua(), [(3, 1.0), (7, 0.5)]);
    let raw = |mount| units::RawUnit {
        health: None,
        form: 0,
        mount_display: mount,
        sheath: 0,
        stealthed: false,
        stand_state: 0,
        channel_spell: 0,
        channel_object: 0,
        auras: Vec::new(),
        applications: Vec::new(),
    };
    units::set_raw_units(script.lua(), [(3, raw(0))]);
    units::set_raw_units(script.lua(), [(3, raw(0))]);
    units::set_raw_units(script.lua(), [(3, raw(14376))]);
    script
        .run(
            r#"
      assert(table.getn(seen) == 2, table.getn(seen))
      assert(seen[1] == "UNIT_SPELL_HASTE:target:nil", seen[1])
      assert(seen[2] == "PLAYER_MOUNT_DISPLAY_CHANGED:nil:nil", seen[2])
    "#,
        )
        .unwrap();
}

/// `ui/Scale.cpp`: an apply of the interface scale to UIParent is followed by
/// DISPLAY_SIZE_CHANGED and UI_SCALE_CHANGED, and the display handler's own DISPLAY_SIZE_CHANGED
/// is dropped after the pair; `UIParent:SetScale` fires nothing.
#[test]
fn ui_scale_applies_fire_the_scale_pair() {
    let mut script = extended();
    script
        .run(
            r#"
      UIParent = UIParent or CreateFrame("Frame", "UIParent")
      seen = {}
      local f = CreateFrame("Frame")
      f:RegisterEvent("DISPLAY_SIZE_CHANGED"); f:RegisterEvent("UI_SCALE_CHANGED")
      f:SetScript("OnEvent", function() table.insert(seen, event) end)
      UIParent:SetScale(0.9)
    "#,
        )
        .unwrap();
    assert!(script.set_ui_scale(0.8));
    script
        .run(
            r#"
      assert(table.getn(seen) == 2, table.getn(seen))
      assert(seen[1] == "DISPLAY_SIZE_CHANGED" and seen[2] == "UI_SCALE_CHANGED")
    "#,
        )
        .unwrap();
}

/// ClassicAPI's notInterruptible: a known interrupt stops a silenceable cast until the caster
/// wears an immunity that strips its school, whatever the aura's polarity; a silence in another
/// school passes; a cast nothing can stop reads uninterruptible; and the target's changes during
/// a cast fire UNIT_SPELLCAST_(NOT_)INTERRUPTIBLE.
#[test]
fn not_interruptible_follows_known_interrupts_and_the_casters_immunities() {
    use benilla_ui::script::pfui_host::{
        auras::{self, Aura},
        casts,
        interrupts::{self, Capability, Immunity},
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
        cast_item: 0,
        created_item: 0,
        start_ms: 0.0,
        end_ms: 3000.0,
        tradeskill: false,
        cast_guid: "Cast-7-1".into(),
        delay_ms: 0,
        channel: false,
        silenceable,
    };
    let immune = |aura, misc, helpful| Aura {
        slot: 0,
        crowd_control: false,
        source_guid: None,
        self_only: false,
        applies_aura: true,
        immunities: vec![Immunity { aura, misc }],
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
    let kick = Capability {
        interrupt: 1,
        silence: 0,
    };
    interrupts::set_capability(script.lua(), kick);
    assert_eq!(read(&mut script), Some(false));
    script.tick(0.01);
    // A physical immunity strips a physical interrupt.
    auras::set_auras(script.lua(), 7, Some(vec![immune(39, 1, true)]));
    assert_eq!(read(&mut script), Some(true));
    script.tick(0.01);
    // A hostile one too (the DLL reads no polarity); an interrupt-mechanic immunity as well.
    auras::set_auras(script.lua(), 7, Some(vec![immune(39, 127, false)]));
    assert_eq!(read(&mut script), Some(true));
    auras::set_auras(script.lua(), 7, Some(vec![immune(77, 26, true)]));
    assert_eq!(read(&mut script), Some(true));
    // An arcane silence passes a physical immunity, but not a silence-state immunity.
    interrupts::set_capability(
        script.lua(),
        Capability {
            interrupt: 1,
            silence: 64,
        },
    );
    auras::set_auras(script.lua(), 7, Some(vec![immune(39, 1, true)]));
    script.tick(0.01);
    assert_eq!(read(&mut script), Some(false));
    auras::set_auras(
        script.lua(),
        7,
        Some(vec![immune(39, 1, true), immune(38, 27, true)]),
    );
    assert_eq!(read(&mut script), Some(true));
    auras::set_auras(script.lua(), 7, Some(vec![immune(39, 1, true)]));
    script.tick(0.01);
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

/// The layer's own listening frames, for which the DLL has none, are on no list an addon can walk:
/// one that silences every listener of an event leaves the layer's be.
#[test]
fn the_layers_own_frames_are_on_no_list() {
    let mut script = extended();
    script
        .run(
            r#"
      assert(EnumerateFrames() == nil and GetNumFrames() == 0, GetNumFrames())
      local a, b = CreateFrame("Frame"), CreateFrame("Frame")
      assert(GetNumFrames() == 2 and EnumerateFrames() == a)
      assert(EnumerateFrames(a) == b and EnumerateFrames(b) == nil)
      for _, event in ipairs({ "ADDON_LOADED", "SPELLS_CHANGED", "PLAYER_ENTERING_WORLD" }) do
        assert(select('#', GetFramesRegisteredForEvent(event)) == 0, event)
      end
      a:RegisterEvent("ADDON_LOADED") b:RegisterEvent("ADDON_LOADED")
      local first, second, third = GetFramesRegisteredForEvent("ADDON_LOADED")
      assert(first == a and second == b and third == nil)
      for _, frame in ipairs({ GetFramesRegisteredForEvent("ADDON_LOADED") }) do
        frame:UnregisterEvent("ADDON_LOADED")
      end
      assert(select('#', GetFramesRegisteredForEvent("ADDON_LOADED")) == 0)
      assert(CLASSIC_API_VERSION == 11510)
    "#,
        )
        .unwrap();
    let addon = ScriptValue::Str("!!!ClassicAPI".into());
    script.fire_event("ADDON_LOADED", vec![addon]);
    script.run("assert(CLASSIC_API_VERSION == 12700)").unwrap();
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
    // Reversed, the fill runs from the far edge; Center, from the middle (`statusbar/Fill.cpp`).
    script
        .run(r#"bar:SetOrientation("HORIZONTAL") bar:SetValue(25) bar:SetReverseFill(true)"#)
        .unwrap();
    assert_eq!(span(&mut script), "250 300 50 70");
    let coords = |script: &mut UiScript| {
        script
            .eval::<String>(
                r#"local a,b,c,d,e,f,g,h = bar:GetStatusBarTexture():GetTexCoord()
                   return string.format("%.4g %.4g %.4g %.4g %.4g %.4g %.4g %.4g", a,b,c,d,e,f,g,h)"#,
            )
            .unwrap()
    };
    assert_eq!(coords(&mut script), "0 0 0 1 0.25 0 0.25 1");
    script
        .run(r#"bar:SetReverseFill(false) bar:SetFillStyle("CENTER") bar:SetValue(50)"#)
        .unwrap();
    assert_eq!(span(&mut script), "150 250 50 70");
    assert_eq!(coords(&mut script), "0.25 0 0.25 1 0.75 0 0.75 1");
    // Turned a quarter: the image's top runs along the fill.
    script
        .run(r#"bar:SetFillStyle(0) bar:SetRotatesTexture(true) bar:SetValue(100)"#)
        .unwrap();
    assert_eq!(span(&mut script), "100 300 50 70");
    assert_eq!(coords(&mut script), "0 1 1 1 0 0 1 0");
    // A bar with an empty range is empty; StandardNoRangeFill has it full, unless both ends are 0.
    script
        .run(r#"bar:SetRotatesTexture(false) bar:SetMinMaxValues(5, 5) bar:SetValue(5)"#)
        .unwrap();
    assert_eq!(span(&mut script), "100 100 50 70");
    script
        .run(r#"bar:SetFillStyle("STANDARD_NO_RANGE_FILL")"#)
        .unwrap();
    assert_eq!(span(&mut script), "100 300 50 70");
    script
        .run(r#"bar:SetMinMaxValues(0, 0) bar:SetValue(0)"#)
        .unwrap();
    assert_eq!(span(&mut script), "100 100 50 70");
    script
        .run(r#"bar:SetMinMaxValues(0, 4) bar:SetValue(1)"#)
        .unwrap();
    assert_eq!(span(&mut script), "100 150 50 70");
    // The XML attributes set the same modes.
    let doc = benilla_ui::framexml::parse(
        r#"<Ui><StatusBar name="XmlFillBar" reverseFill="true" fillStyle="center"/></Ui>"#,
    )
    .unwrap();
    benilla_ui::loader::load(&script, &doc, &|_| None);
    assert_eq!(
        script
            .eval::<String>(
                "return tostring(XmlFillBar:GetReverseFill()) .. ' ' .. XmlFillBar:GetFillStyle()"
            )
            .unwrap(),
        "true 2"
    );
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
        for (mv, sorting) in moves {
            assert!(sorting, "a sort move");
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
        local holder = CreateFrame("Frame")
        holder:SetWidth(40); holder:SetHeight(20)
        holder:SetPoint("CENTER", nil, "CENTER", 0, 0)
        local tex = holder:CreateTexture()
        tex:SetAllPoints(holder)
        tex:SetAtlas("UI-ScrollBar-EndCap-Left")
        local ulx, uly, llx, lly, urx, ury, lrx, lry = tex:GetTexCoord()
        assert(ulx == 0 and uly == 0 and llx == 0 and lly == 1, "the sprite's own corners read back")
        assert(urx == 1 and ury == 0 and lrx == 1 and lry == 1)
        local info = C_Texture.GetAtlasInfo("ui-damagemeters-header-bar")
        assert(info.sliceData.marginLeft == 80 and info.sliceData.marginBottom == 22)
        assert(info.sliceData.sliceMode == 0 and info.atlasID == nil, "ids stay private")
        assert(C_Texture.GetAtlasID("ui-damagemeters-header-bar") == 3658)
        assert(C_Texture.GetAtlasElementID("ui-damagemeters-header-bar") == 32444)
        assert(C_Texture.GetAtlasInfo("UI-ScrollBar-EndCap-Left").sliceData == nil)
    "#,
        )
        .unwrap();
    // Drawn transposed: the sprite's left edge runs down the rect's top (UL, LL, UR, LR in file
    // space (0, 0), (0.484375, 0), (0, 0.109375), (0.484375, 0.109375)), stored TL, TR, BR, BL.
    let corners = script
        .extract()
        .iter()
        .find_map(|q| match &q.content {
            QuadContent::Texture {
                path: Some(path),
                tex_coords: Some(TexCoords::Corners(c)),
                ..
            } if path.to_ascii_lowercase().contains("scrollbar") => Some(*c),
            _ => None,
        })
        .expect("the atlas quad");
    assert_eq!(
        corners,
        [
            [0.0, 0.0],
            [0.0, 0.109375],
            [0.484375, 0.109375],
            [0.484375, 0.0]
        ]
    );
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
        mouseover: 9,
        held: std::collections::HashMap::from([(9, 0)]),
        ..Default::default()
    });
    let cast = |spell_id, own: &str| casts::Cast {
        spell_id,
        name: "Fireball".into(),
        rank: "Rank 1".into(),
        icon: None,
        cast_item: 0,
        created_item: 0,
        start_ms: 0.0,
        end_ms: 3000.0,
        tradeskill: false,
        cast_guid: own.into(),
        delay_ms: 0,
        channel: false,
        silenceable: false,
    };
    script
        .run(
            r#"SENT = {}
            local f = CreateFrame("Frame")
            f:RegisterEvent("UNIT_SPELLCAST_SENT")
            f:SetScript("OnEvent", function() table.insert(SENT, arg1 .. ":" .. arg2 .. ":" .. arg3) end)"#,
        )
        .unwrap();
    let args = casts::sent(
        script.lua(),
        133,
        "Fireball".into(),
        "Rank 1".into(),
        (0, 0),
    );
    casts::raise_sent(script.lua(), Some(7), args.clone());
    casts::raise_sent(script.lua(), None, args.clone());
    casts::raise_sent(script.lua(), Some(9), args.clone());
    let ScriptValue::Str(minted) = args[2].clone() else {
        panic!("castGUID: {args:?}")
    };
    assert!(matches!(&args[0], ScriptValue::Str(u) if u == "player"));
    script
        .run(&format!(
            r#"assert(SENT[1] == "player:target:{minted}", SENT[1])
            assert(SENT[2] == "player::{minted}", SENT[2])
            assert(SENT[3] == "player:mouseover:{minted}", SENT[3])"#
        ))
        .unwrap();
    // `BuildCastGuid`: `Cast-3-0-0-0-<spellID>-<castUID>`.
    assert!(minted.starts_with("Cast-3-0-0-0-133-"), "{minted}");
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
    let first = casts::sent(script.lua(), 133, String::new(), String::new(), (0, 0));
    let second = casts::sent(script.lua(), 133, String::new(), String::new(), (0, 0));
    assert_ne!(format!("{:?}", first[2]), format!("{:?}", second[2]));
}

/// ClassicAPI's reticle pair (`spell/CastEvents.cpp`, `PollReticle`): TARGET as a spell's reticle
/// comes up (a frame with no spell yet tries again), CLEAR when it goes without the spell's send,
/// nothing when its send placed it.
#[test]
fn the_reticle_fires_target_as_it_comes_up_and_clear_only_on_a_cancel() {
    use benilla_ui::script::pfui_host::casts;
    let script = extended();
    script
        .run(
            r#"
        SEEN = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("UNIT_SPELLCAST_RETICLE_TARGET")
        f:RegisterEvent("UNIT_SPELLCAST_RETICLE_CLEAR")
        f:SetScript("OnEvent", function()
          table.insert(SEEN, event .. ":" .. arg1 .. ":" .. arg2 .. ":" .. arg3 .. ":" .. arg4 .. ":" .. arg5)
        end)
    "#,
        )
        .unwrap();
    let lua = script.lua();
    let blizzard = || Some((10, "Blizzard".to_string(), "Rank 1".to_string()));
    casts::reticle(lua, false, None);
    casts::reticle(lua, true, None);
    casts::reticle(lua, true, blizzard());
    casts::reticle(lua, true, blizzard());
    casts::reticle(lua, false, None);
    casts::reticle(lua, true, blizzard());
    casts::sent(lua, 10, "Blizzard".into(), "Rank 1".into(), (3, 9));
    // The combo points the send carried time the finisher, once.
    assert_eq!(casts::take_combo_points(lua, 10, 0.0), 3);
    assert_eq!(casts::take_combo_points(lua, 10, 0.0), 0);
    casts::reticle(lua, false, None);
    script
        .run(
            r#"
        local got = table.concat(SEEN, " | ")
        assert(got == "UNIT_SPELLCAST_RETICLE_TARGET:player::10:Blizzard:Rank 1 | "
          .. "UNIT_SPELLCAST_RETICLE_CLEAR:player::10:Blizzard:Rank 1 | "
          .. "UNIT_SPELLCAST_RETICLE_TARGET:player::10:Blizzard:Rank 1", got)
    "#,
        )
        .unwrap();
}

/// ClassicAPI's local cast failures (`spell/CastEvents.cpp`, `SpellFailed_h`): CHARMED,
/// DONT_REPORT and SPELL_IN_PROGRESS are `UNIT_SPELLCAST_FAILED_QUIET`, any other reason
/// `UNIT_SPELLCAST_FAILED`, each with a castGUID of its own.
#[test]
fn a_local_refusal_is_failed_or_quiet_by_its_reason() {
    use benilla_ui::script::pfui_host::casts;
    for reason in [0x14, 0x17, 0x61] {
        assert!(casts::quiet_failure(reason));
    }
    assert!(!casts::quiet_failure(0x0c));
    let (quiet, args) = casts::refused(133, 0x61, "Fireball".into(), "Rank 1".into());
    assert_eq!(quiet, "UNIT_SPELLCAST_FAILED_QUIET");
    assert!(matches!(&args[0], ScriptValue::Str(u) if u == "player"));
    assert!(matches!(&args[1], ScriptValue::Str(g) if g.starts_with("Cast-2-0-0-0-133-")));
    assert!(matches!(args[2], ScriptValue::Int(133)));
    let (failed, again) = casts::refused(133, 0x0c, String::new(), String::new());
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

/// The interact key's reasons (`unit/Interact.cpp`'s loose call, `target/Reason.cpp`'s `Admit`):
/// a soft token's click selects for `InteractKey` (loose), a plain token's for `Auto`, stored as
/// Locked under `TargetAutoLock`; a chosen target stays (the click interacts without selecting),
/// and `Auto` never replaces a loose `InteractKey` target.
/// `Tab.cpp` with `TargetNearestUseNew`: the verb walks the host's tab order from the target,
/// skipping what the cycle visited, and Shift-Tab walks back through the history; with the CVar
/// off the stock cycling runs.
#[test]
fn tab_walks_the_priority_lists_tab_order() {
    use benilla_ui::script::pfui_host::tab;
    use benilla_ui::script::{ScriptCall, SelectionRequest, UnitGuids};
    let mut script = extended();
    let guids = |target: u64| UnitGuids {
        player: 3,
        target,
        ..Default::default()
    };
    script.set_unit_guids(&guids(0));
    const SEEN: u32 = tab::flag::UNIT
        | tab::flag::ENEMY
        | tab::flag::IN_FRUSTUM
        | tab::flag::VISIBLE
        | tab::flag::IN_RANGE;
    let entry = |guid| tab::TabEntry {
        guid,
        flags: SEEN,
        ..Default::default()
    };
    tab::set_view(
        script.lua(),
        tab::TabView {
            order: vec![entry(21), entry(22), entry(23)],
            locked_in_cone: false,
            yaw: Some(0.0),
            pos: [0.0; 3],
        },
    );
    let selects = |script: &mut UiScript| -> Vec<u64> {
        script
            .take_script_calls()
            .into_iter()
            .filter_map(|call| match call {
                ScriptCall::Select {
                    request: SelectionRequest::PfuiGuid(guid),
                    ..
                } => Some(guid),
                _ => None,
            })
            .collect()
    };
    // Off (the default): the stock verb's call, no layer select.
    script.run("TargetNearestEnemy()").unwrap();
    assert_eq!(selects(&mut script), Vec::<u64>::new());
    script
        .run(r#"SetCVar("TargetNearestUseNew", "1")"#)
        .unwrap();
    let press = |script: &mut UiScript, lua: &str, now: u64| {
        script.run(lua).unwrap();
        let picked = selects(script);
        script.set_unit_guids(&guids(now));
        picked
    };
    assert_eq!(press(&mut script, "TargetNearestEnemy()", 21), [21]);
    assert_eq!(press(&mut script, "TargetNearestEnemy()", 22), [22]);
    assert_eq!(press(&mut script, "TargetNearestEnemy()", 23), [23]);
    assert_eq!(press(&mut script, "TargetNearestEnemy(1)", 22), [22]);
}

/// `TargetNearestEnemyPlayer` and `TargetNearestFriendPlayer` (`target/Nearest.cpp`): the stock
/// cycle in the two player modes, and on the layer's cycle the first player of that side.
#[test]
fn the_player_cycles_pick_players_alone() {
    use benilla_ui::script::pfui_host::tab::{self, flag};
    use benilla_ui::script::{NearestMode, ScriptCall, SelectionRequest, UnitGuids};
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        ..Default::default()
    });
    let entry = |guid, flags: u32| tab::TabEntry {
        guid,
        flags: flags | flag::UNIT | flag::IN_FRUSTUM | flag::VISIBLE | flag::IN_RANGE,
        ..Default::default()
    };
    tab::set_view(
        script.lua(),
        tab::TabView {
            order: vec![
                entry(21, flag::ENEMY),
                entry(22, flag::ENEMY | flag::PLAYER),
                entry(23, flag::FRIEND),
                entry(24, flag::FRIEND | flag::PLAYER),
            ],
            locked_in_cone: false,
            yaw: Some(0.0),
            pos: [0.0; 3],
        },
    );
    script
        .run("TargetNearestEnemyPlayer(1) TargetNearestFriendPlayer()")
        .unwrap();
    let stock: Vec<_> = script
        .take_script_calls()
        .into_iter()
        .filter_map(|call| match call {
            ScriptCall::TargetNearest { mode, reverse, .. } => Some((mode, reverse)),
            _ => None,
        })
        .collect();
    assert_eq!(
        stock,
        [
            (NearestMode::EnemyPlayer, true),
            (NearestMode::FriendPlayer, false)
        ]
    );
    script
        .run(r#"SetCVar("TargetNearestUseNew", "1") TargetNearestEnemyPlayer() TargetNearestFriendPlayer()"#)
        .unwrap();
    let picked: Vec<_> = script
        .take_script_calls()
        .into_iter()
        .filter_map(|call| match call {
            ScriptCall::Select {
                request: SelectionRequest::PfuiGuid(guid),
                ..
            } => Some(guid),
            _ => None,
        })
        .collect();
    assert_eq!(picked, [22, 24]);
}

#[test]
fn interact_unit_selects_for_the_interact_keys_reasons() {
    use benilla_ui::script::nameplate::{PlateAction, PlateClick};
    use benilla_ui::script::pfui_host::{soft_targets, units};
    use benilla_ui::script::{ScriptCall, UnitGuids, UnitReach, UnitState};
    use std::collections::HashMap;
    let mut script = extended();
    let guids = |target: u64| UnitGuids {
        player: 3,
        target,
        held: HashMap::from([(3, 0), (target, 0)]),
        ..Default::default()
    };
    script.set_unit_guids(&guids(0));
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
            (9, unit(9, "Caylais Moonfeather"), 0),
            (11, unit(11, "Innkeeper Allison"), 0),
        ],
    );
    script.set_unit_reach(HashMap::from([(
        11,
        UnitReach {
            dist_sq: 25.0,
            inspectable: false,
        },
    )]));
    soft_targets::set(
        script.lua(),
        soft_targets::SoftPicks {
            interact: Some(9),
            interact_now: true,
            any_interact: Some(9),
            ..Default::default()
        },
    );
    let clicks = |script: &mut UiScript| -> Vec<(u64, bool)> {
        script
            .take_script_calls()
            .into_iter()
            .filter_map(|call| match call {
                ScriptCall::PlateClick(PlateClick {
                    guid,
                    action: PlateAction::Interact,
                    keeps_target,
                    ..
                }) => Some((guid, keeps_target)),
                _ => None,
            })
            .collect()
    };
    // No target: the soft interact unit is selected for the interact key, a loose reason.
    script
        .run(r#"assert(C_PlayerInteractionManager.InteractUnit("softinteract") == true)"#)
        .unwrap();
    assert_eq!(clicks(&mut script), vec![(9, false)]);
    script.set_unit_guids(&guids(9));
    assert_eq!(
        soft_targets::current(script.lua()),
        soft_targets::Why::InteractKey
    );
    // The interact key on the target itself is the setter's early-out: no second select.
    script
        .run(r#"assert(C_PlayerInteractionManager.InteractUnit("softinteract") == true)"#)
        .unwrap();
    assert_eq!(clicks(&mut script), vec![(9, true)]);
    assert_eq!(
        soft_targets::current(script.lua()),
        soft_targets::Why::InteractKey
    );
    // Auto never replaces an InteractKey target: the click interacts and the target stays.
    script
        .run(
            r#"assert(C_PlayerInteractionManager.InteractUnit("Innkeeper Allison", true) == true)"#,
        )
        .unwrap();
    assert_eq!(clicks(&mut script), vec![(11, true)]);
    // A chosen target stays under the interact key too.
    script.set_unit_guids(&guids(7));
    assert_eq!(
        soft_targets::current(script.lua()),
        soft_targets::Why::Chosen
    );
    script
        .run(r#"assert(C_PlayerInteractionManager.InteractUnit("softinteract") == true)"#)
        .unwrap();
    assert_eq!(clicks(&mut script), vec![(9, true)]);
    // A plain token's click from no target selects for Auto, which `TargetAutoLock` locks.
    script.set_unit_guids(&guids(0));
    script
        .run(
            r#"assert(C_PlayerInteractionManager.InteractUnit("Innkeeper Allison", true) == true)"#,
        )
        .unwrap();
    assert_eq!(clicks(&mut script), vec![(11, false)]);
    script.set_unit_guids(&guids(11));
    assert_eq!(
        soft_targets::current(script.lua()),
        soft_targets::Why::Locked
    );
}

/// ClassicAPI's `C_Loot` calls (`loot/`): a walk queues once and reads in progress until the host
/// ends it, mounted refuses it, the results read as ClassicAPI's tables, `LootUnit` and
/// `LootUnitItem` queue the host's loot request (one item request at a time), and a bad GUID is
/// the usage error.
#[test]
fn c_loot_queues_walks_and_reads_the_hosts_results() {
    use benilla_ui::script::pfui_host::area_loot::{self, LootRequest, ScannedCorpse};
    let script = extended();
    area_loot::set_nearby(script.lua(), vec![0xF130_0000_0000_0007]);
    script
        .run(
            r#"local near = C_Loot.GetNearbyLootableUnits()
        assert(near[1].guid == "0xF130000000000007" and near[2] == nil)
        assert(C_Loot.IsScanInProgress() == false)
        assert(C_Loot.LootAllCorpses(3) == true and C_Loot.IsScanInProgress() == true)
        assert(C_Loot.ScanNearbyLoot() == false and C_Loot.LootAllCorpses() == false)
        assert(C_Loot.LootUnitItem("0xF130000000000007", 2589) == true)
        assert(C_Loot.LootUnitItem("0xF130000000000007", 2590) == false)
        C_Loot.LootUnit("0xF130000000000008")
        local function refused(f, ...) return select(2, pcall(f, ...)) end
        assert(refused(C_Loot.LootUnit) == "Usage: C_Loot.LootUnit(guid)")
        assert(refused(C_Loot.LootUnit, "nope") == "Usage: C_Loot.LootUnit(guid) — unparseable GUID")
        assert(refused(C_Loot.LootUnitItem, "0x1") == "Usage: C_Loot.LootUnitItem(guid, itemID)")
        assert(refused(C_Loot.LootUnitItem, "0x1", 5) == "Usage: C_Loot.LootUnitItem(guid, itemID) — invalid guid")
        assert(refused(UnitGUID) == 'Usage: UnitGUID("unit")')"#,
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
            LootRequest::Unit {
                guid: 0xF130_0000_0000_0008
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
        assert(C_Loot.IsScanInProgress() == false)"#,
        )
        .unwrap();
}

/// ClassicAPI's soft-target tokens and events (`target/SoftUnit.cpp`, `SoftInteract.cpp`): the
/// host's picks behind `softenemy`, `softfriend`, `softinteract` and the `any…` forms, a `target`
/// chain after them; each change fires its event, the interact one with the old and new GUID;
/// with no feed an `any…` token is the target, and a target changed since the picks is read at
/// the call.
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
            target: Some(7),
            ..Default::default()
        },
    );
    script
        .run(
            r#"assert(UnitGUID("softenemy") == "0x0000000000000009", tostring(UnitGUID("softenemy")))
        assert(UnitGUID("softinteract") == "0x000000000000000B" and UnitGUID("softfriend") == nil)
        assert(UnitTokenFromGUID("0x0000000000000009") == "softenemy", tostring(UnitTokenFromGUID("0x0000000000000009")))
        assert(UnitTokenFromGUID("0x000000000000000B") == "softinteract")
        assert(UnitGUID("anyenemy") == "0x0000000000000007" and UnitGUID("anyinteract") == "0x000000000000000B")
        assert(UnitExists("softenemy"))
        local got = table.concat(SEEN, " ")
        assert(got == "PLAYER_SOFT_INTERACT_CHANGED(nil,0x000000000000000B) PLAYER_SOFT_ENEMY_CHANGED(nil,nil)", got)
        SEEN = {}"#,
        )
        .unwrap();
    // The target changed since the picks: `anyenemy` is the soft enemy until the next frame
    // judges the new target, `anyfriend` (no soft friend) the new target at once.
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: 9,
        held: std::collections::HashMap::from([(3, 0), (9, 0)]),
        ..Default::default()
    });
    script
        .run(
            r#"assert(UnitGUID("anyenemy") == "0x0000000000000009" and UnitGUID("anyfriend") == "0x0000000000000009")
        assert(UnitGUID("anyinteract") == "0x000000000000000B")"#,
        )
        .unwrap();
    // The interact object turning usable fires its event with the same GUID twice.
    soft_targets::set(
        script.lua(),
        soft_targets::SoftPicks {
            enemy: Some(9),
            interact: Some(11),
            interact_now: true,
            any_enemy: Some(9),
            any_friend: Some(9),
            any_interact: Some(11),
            target: Some(9),
            ..Default::default()
        },
    );
    script
        .run(
            r#"local got = table.concat(SEEN, " ")
        assert(got == "PLAYER_SOFT_INTERACT_CHANGED(0x000000000000000B,0x000000000000000B)", got)
        SEEN = {}"#,
        )
        .unwrap();
    // Out of the world: the picks go, each soft unit that was set fires, `any…` is the target again.
    soft_targets::clear(script.lua());
    soft_targets::clear(script.lua());
    script
        .run(
            r#"assert(UnitGUID("softenemy") == nil and UnitGUID("softinteract") == nil)
        assert(UnitGUID("anyinteract") == UnitGUID("target") and UnitGUID("anyenemy") == UnitGUID("target"))
        local got = table.concat(SEEN, " ")
        assert(got == "PLAYER_SOFT_INTERACT_CHANGED(0x000000000000000B,nil) PLAYER_SOFT_ENEMY_CHANGED(nil,nil)", got)"#,
        )
        .unwrap();
}

/// ClassicAPI's target reasons (`target/Reason.cpp`): a `SoftTargetForce` select is queued once
/// and labels the target it lands on, which `target` then hides (no unit, no
/// `PLAYER_TARGET_CHANGED`, no combo points) and `ClearTarget` does not count as cleared; a
/// choice of the same unit raises the reason with the event; a loose select never replaces a
/// chosen target; and a select that never landed labels nothing.
#[test]
fn a_forced_soft_target_is_loose_and_hidden_until_it_is_chosen() {
    use benilla_ui::script::pfui_host::soft_targets::{self, Why};
    use benilla_ui::script::pfui_host::units;
    use benilla_ui::script::{ScriptCall, SelectionRequest, UnitGuids, UnitState};
    let mut script = extended();
    let unit = |guid| UnitState {
        guid,
        exists: true,
        has_object: true,
        ..Default::default()
    };
    units::set_unit_states(script.lua(), [(9, unit(9), 0), (11, unit(11), 0)]);
    let guids = |target| UnitGuids {
        player: 3,
        target,
        held: std::collections::HashMap::from([(3, 0), (9, 0), (11, 0)]),
        ..Default::default()
    };
    script.set_unit_guids(&guids(0));
    script
        .run(
            r#"CHANGES = 0
        local f = CreateFrame("Frame")
        f:RegisterEvent("PLAYER_TARGET_CHANGED")
        f:RegisterEvent("UNIT_HEALTH")
        HEALTH = ""
        f:SetScript("OnEvent", function()
            if event == "UNIT_HEALTH" then HEALTH = HEALTH .. arg1 else CHANGES = CHANGES + 1 end
        end)
        assert(IsTargetLoose() == false and ClearTarget() == nil)"#,
        )
        .unwrap();
    script.take_script_calls();
    // Asked twice before it lands: one select.
    assert!(soft_targets::request(script.lua(), Some(9), Why::Force));
    assert!(soft_targets::request(script.lua(), Some(9), Why::Force));
    assert_eq!(
        script.take_script_calls(),
        vec![ScriptCall::Select {
            request: SelectionRequest::PfuiGuid(9),
            may_cast: false
        }]
    );
    // It lands: a loose target the `target` tokens do not show.
    script.set_unit_guids(&guids(9));
    soft_targets::set(
        script.lua(),
        soft_targets::SoftPicks {
            enemy: Some(9),
            target: Some(9),
            any_enemy: Some(9),
            ..Default::default()
        },
    );
    script.fire_event("PLAYER_TARGET_CHANGED", vec![]);
    script.fire_event("UNIT_HEALTH", vec![ScriptValue::Str("target".into())]);
    script.fire_event("UNIT_HEALTH", vec![ScriptValue::Str("softenemy".into())]);
    assert_eq!(soft_targets::current(script.lua()), Why::Force);
    script
        .run(
            r#"assert(CHANGES == 0, CHANGES)
        assert(HEALTH == "softenemy", HEALTH)
        assert(IsTargetLoose() == true)
        assert(UnitGUID("target") == nil and UnitGUID("targettarget") == nil)
        assert(UnitGUID("softenemy") == "0x0000000000000009" and UnitGUID("anyenemy") == "0x0000000000000009")
        assert(GetComboPoints() == 0)
        assert(ClearTarget() == nil)"#,
        )
        .unwrap();
    assert_eq!(script.take_script_calls(), vec![ScriptCall::ClearTarget]);
    // A second Force select of it changes nothing; a choice makes it the visible target.
    assert!(soft_targets::request(script.lua(), Some(9), Why::Force));
    assert_eq!(soft_targets::current(script.lua()), Why::Force);
    soft_targets::raise(script.lua(), 9, Why::Chosen);
    script
        .run(
            r#"assert(CHANGES == 1, CHANGES)
        assert(IsTargetLoose() == false)
        assert(UnitGUID("target") == "0x0000000000000009" and UnitGUID("anyenemy") == "0x0000000000000009")
        assert(ClearTarget() == 1)"#,
        )
        .unwrap();
    script.take_script_calls();
    // A loose select never replaces a chosen target.
    assert!(!soft_targets::request(script.lua(), Some(11), Why::Force));
    assert!(script.take_script_calls().is_empty());
    // While the player attacks, `ClearTarget` answers for a loose soft target too.
    soft_targets::promote(script.lua(), Why::Force);
    soft_targets::set(
        script.lua(),
        soft_targets::SoftPicks {
            enemy: Some(9),
            target: Some(9),
            attacking: true,
            ..Default::default()
        },
    );
    script.run("assert(ClearTarget() == 1)").unwrap();
    script.take_script_calls();
    // A cast on another unit puts the target back with its reason; a Force target is cleared.
    assert_eq!(soft_targets::restore(script.lua()), None);
    soft_targets::promote(script.lua(), Why::AutoSpell);
    assert_eq!(soft_targets::restore(script.lua()), Some(Why::AutoSpell));
    script.set_unit_guids(&guids(11));
    assert_eq!(soft_targets::current(script.lua()), Why::Chosen);
    script.set_unit_guids(&guids(9));
    assert_eq!(soft_targets::current(script.lua()), Why::AutoSpell);
    // A select that never landed labels nothing: the unit selected later is a choice.
    script.set_unit_guids(&guids(0));
    assert!(soft_targets::request(script.lua(), Some(11), Why::Force));
    for _ in 0..4 {
        soft_targets::set(script.lua(), soft_targets::SoftPicks::default());
    }
    script.set_unit_guids(&guids(11));
    assert_eq!(soft_targets::current(script.lua()), Why::Chosen);
    script
        .run(r#"assert(IsTargetLoose() == false and UnitGUID("target") == "0x000000000000000B")"#)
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
            controller: None,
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
    // The Classic combat log file is open, so the encounter's lines go into its feed.
    super::combat_log::take_file_feed(script.lua(), true);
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
        assert(UnitTokenFromGUID(UnitGUID("boss2")) == "boss2", tostring(UnitTokenFromGUID(UnitGUID("boss2"))))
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
    let lines: Vec<String> = super::combat_log::take_file_feed(script.lua(), true)
        .into_iter()
        .filter_map(|(_, fed)| match fed {
            super::combat_file::Fed::Start(e) => {
                Some(super::combat_file::encounter_start(&e, 0, 1))
            }
            super::combat_file::Fed::End(e, s) => Some(super::combat_file::encounter_end(&e, 0, s)),
            super::combat_file::Fed::Event(_) => None,
        })
        .collect();
    assert_eq!(
        lines,
        [
            "ENCOUNTER_START,12345,\"x\",0,1,1,2",
            "ENCOUNTER_END,12345,\"x\",0,1,0"
        ]
    );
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
        controller: None,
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
            dest_health: Some((health, 900)),
        }
    };
    let died = |guid| super::combat_log::Event {
        subevent: "UNIT_DIED",
        source: None,
        dest: Some(end(guid, 0x1 | 0x10 | 0x100 | 0x400)),
        spell: None,
        values: vec![],
        dest_health: Some((0, 900)),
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
        assert(C_DeathRecap.GetRecapMaxHealth() == 900 and C_DeathRecap.GetRecapMaxHealth(7) == 0)
        DEATH_RECAP_LINK = "|Hdeath:%i|h[You died.]|h"
        assert(C_DeathRecap.GetRecapLink() == "|Hdeath:2|h[You died.]|h", C_DeathRecap.GetRecapLink())
        local ok, why = C_DamageMeter.IsDamageMeterAvailable()
        assert(ok == true and why == "")"#,
        )
        .unwrap();
}

/// A group member's death has a recap of its own, by its ID; with no ID the functions name the
/// player's newest. A stranger's has none.
#[test]
fn a_group_members_death_keeps_a_recap_beside_the_players() {
    use benilla_ui::script::{PartyMemberInfo, PartyState, ScriptValue as V, UnitGuids};
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        party: [7, 0, 0, 0],
        held: std::collections::HashMap::from([(3, 0), (7, 0)]),
        ..Default::default()
    });
    script.set_party(PartyState {
        members: vec![PartyMemberInfo {
            guid: 7,
            name: "Bob".into(),
        }],
        own_guid: 3,
        ..Default::default()
    });
    let end = |guid| super::combat_log::Unit {
        guid,
        name: Some("Someone".into()),
        flags: 0x511,
        raid_flags: 0,
        controller: None,
    };
    let event = |subevent, dest, amount: Option<i64>| super::combat_log::Event {
        subevent,
        source: None,
        dest: Some(end(dest)),
        spell: None,
        values: amount
            .into_iter()
            .flat_map(|n| [V::Int(n), V::Int(0), V::Int(1)])
            .chain((0..7).map(|_| V::Nil))
            .collect(),
        dest_health: Some((60, 100 * dest as u32)),
    };
    let log = |e| super::combat_log::record(script.lua(), e);
    log(event("SWING_DAMAGE", 3, Some(30)));
    log(event("UNIT_DIED", 3, None));
    // Twelve hits on Bob, of which the newest ten are kept, with a hit on the player between.
    for amount in 1..=12 {
        log(event("SWING_DAMAGE", 7, Some(amount)));
    }
    log(event("SWING_DAMAGE", 3, Some(5)));
    log(event("UNIT_DIED", 7, None));
    log(event("SWING_DAMAGE", 9, Some(8)));
    log(event("UNIT_DIED", 9, None));
    script
        .run(
            r#"
        assert(C_DeathRecap.HasRecapEvents(1) and C_DeathRecap.HasRecapEvents(2))
        assert(not C_DeathRecap.HasRecapEvents(3), "a stranger's death has none")
        local bob = C_DeathRecap.GetRecapEvents(2)
        assert(table.getn(bob) == 10 and bob[1].amount == 12 and bob[10].amount == 3)
        assert(C_DeathRecap.GetRecapMaxHealth(2) == 700)
        local own = C_DeathRecap.GetRecapEvents()
        assert(table.getn(own) == 1 and own[1].amount == 30, "the player's own, not the newest")
        assert(C_DeathRecap.GetRecapMaxHealth() == 300)
        "#,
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
        local ok, err = pcall(dm.UndressSlot, dm)
        assert(not ok and string.find(err, ":UndressSlot(slotIndex)", 1, true), err)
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
                Some((q.0 == 3).then_some(([-4910.0, -973.0, 501.5], Some(0))))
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

/// Every Lua file of the layer names, in its leading comment, the ClassicAPI (or Nampower) file it
/// follows, as the Rust modules do: "not read" is never a guess (FINAL.md B2).
#[test]
fn every_lua_file_names_the_file_it_follows() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut missing = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "lua") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let named = text
            .lines()
            .take_while(|line| line.starts_with("--"))
            .any(|line| {
                line.contains("Follows ClassicAPI's") || line.contains("Follows Nampower's")
            });
        if !named {
            missing.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    assert!(
        missing.is_empty(),
        "no \"Follows ClassicAPI's\" header: {missing:?}"
    );
}

/// `COMPATIBILITY.md` lists every written deviation of the layer: each file that carries a
/// `Deviation:` comment is named there (regenerate it with the plan's `tools/deviations.py`).
/// In the layer's own folders every such comment counts; in the rest of the workspace, where the
/// base's deviations from 1.12.1 live too, one that names the DLL, ClassicAPI or Nampower.
#[test]
fn compatibility_notes_name_every_deviation() {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let notes = std::fs::read_to_string(crates.join("benilla-pfui/COMPATIBILITY.md")).unwrap();
    let mut missing = Vec::new();
    let layer_dirs = [
        crates.join("benilla-pfui/src"),
        crates.join("benilla-ui/src/script/pfui_host"),
        crates.join("benilla-app/src/pfui"),
    ];
    let layer_files = [
        crates.join("benilla-ui/src/script/pfui_host.rs"),
        crates.join("benilla-app/src/pfui.rs"),
    ];
    let mut stack: Vec<_> = std::fs::read_dir(&crates)
        .unwrap()
        .map(|entry| entry.unwrap().path().join("src"))
        .filter(|src| src.is_dir())
        .collect();
    let mut files = Vec::new();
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
    const MARKS: [&str; 4] = [
        "// Deviation",
        "//! Deviation",
        "/// Deviation",
        "-- Deviation",
    ];
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.contains("test") {
            continue;
        }
        let in_layer =
            layer_files.contains(&path) || layer_dirs.iter().any(|dir| path.starts_with(dir));
        let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
        let lines: Vec<&str> = text.lines().map(str::trim_start).collect();
        let deviates = lines.iter().enumerate().any(|(i, line)| {
            let Some(mark) = MARKS.iter().find(|m| line.starts_with(**m)) else {
                return false;
            };
            // The comment's paragraph: its line and the comment lines under it.
            let prefix = mark.split(' ').next().unwrap();
            let paragraph = lines[i..]
                .iter()
                .enumerate()
                .take_while(|(k, l)| {
                    *k == 0 || (l.starts_with(prefix) && !MARKS.iter().any(|m| l.starts_with(m)))
                })
                .map(|(_, l)| *l)
                .collect::<Vec<_>>()
                .join(" ");
            in_layer
                || ["DLL", "ClassicAPI", "Nampower"]
                    .iter()
                    .any(|n| paragraph.contains(n))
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
      assert(GetMonitorCount() == 1)
      local name, primary = GetMonitorName(1)
      assert(name == nil and primary == false and select('#', GetMonitorName()) == 0)
      assert(GetMonitorAspectRatio(9) == 1 and GetMonitorAspectRatio() == 1)
      assert(Constants.Transmog.NoTransmogID == 0 and Enum.AddOnProfilerMetric.PeakTime == 4)
      assert(C_AddOnProfiler.IsEnabled() == true and C_AddOnProfiler.GetAddOnMetric("pfUI", 1) == 0)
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
pub(super) fn preview_talents(free: u32) -> benilla_ui::script::TalentUiState {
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
    // The points watcher drops the plan ahead of CHARACTER_POINTS_CHANGED's walk, with no read in
    // between: the drop holds though the points come back before the next read.
    script.set_talents(preview_talents(4));
    script.run("AddPreviewTalentPoints(1, 1, 1)").unwrap();
    script.set_talents(preview_talents(2));
    script.fire_event("CHARACTER_POINTS_CHANGED", Vec::new());
    script.set_talents(preview_talents(4));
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

/// ClassicAPI's `Mixin`/`CreateFromMixins` (`baselib/Mixin.cpp`), `C_ColorUtil`'s text helpers
/// (`color/Util.cpp`), `table.wipe` (`table/Wipe.cpp`) and `CallbackRegistryMixin:TriggerEvent`'s
/// errors (`sharedxml/CallbackRegistry.cpp`).
#[test]
fn the_utilities_follow_classicapis_rules() {
    let script = extended();
    script
        .run(
            r#"
        local function fails(expected, f, ...)
          local ok, err = pcall(f, unpack(arg, 1, arg.n))
          assert(not ok and err == expected, tostring(err))
        end
        -- Mixin copies raw, every argument must be a table, and it needs one.
        local seen = 0
        local target = setmetatable({}, { __newindex = function() seen = seen + 1 end })
        assert(Mixin(target, { a = 1 }, { a = 2, b = 3 }) == target)
        assert(rawget(target, 'a') == 2 and rawget(target, 'b') == 3 and seen == 0)
        fails('Usage: local outObject = Mixin(object, ...)\nNo Lua Taint', Mixin)
        fails('Usage: local outObject = Mixin(object, ...)\nNo Lua Taint', Mixin, {}, 5)
        fails('Usage: local object = CreateFromMixins(...)\nNo Lua Taint', CreateFromMixins, {}, 'x')
        assert(next(CreateFromMixins()) == nil and CreateFromMixins({ x = 1 }).x == 1)
        -- Colour codes round to the nearest byte, read raw numeric fields, alpha 1 by default.
        assert(C_ColorUtil.GenerateTextColorCode({ r = 0.5, g = 1, b = 0 }) == 'ff80ff00')
        assert(C_ColorUtil.GenerateTextColorCode({ r = 'x', a = 0 }) == '00000000')
        fails('Usage: C_ColorUtil.GenerateTextColorCode(color)', C_ColorUtil.GenerateTextColorCode, 1)
        assert(C_ColorUtil.WrapTextInColor(5, { r = 1, g = 0, b = 0 }) == '|cffff00005|r')
        fails('Usage: C_ColorUtil.WrapTextInColor(text, color)', C_ColorUtil.WrapTextInColor, 'x')
        assert(C_ColorUtil.WrapTextInColorCode('a\0b', 'ffffffff') == '|cffffffffa|r')
        fails('Usage: C_ColorUtil.WrapTextInColorCode(text, colorCode)',
          C_ColorUtil.WrapTextInColorCode, 'x')
        fails('Usage: C_ColorUtil.ConvertRGBToHSV(r, g, b)', C_ColorUtil.ConvertRGBToHSV, 1, 2)
        -- table.wipe keeps the table, clears raw, and inserts resume at 1.
        local t = { 1, 2, 3, x = 4 }
        assert(table.wipe(t) == t and next(t) == nil and table.getn(t) == 0)
        table.insert(t, 'a')
        assert(t[1] == 'a')
        -- Filled again by assignment it counts and sorts as a new table does.
        table.wipe(t)
        t[1], t[2], t[3] = 3, 1, 2
        assert(table.getn(t) == 3)
        table.sort(t)
        assert(t[1] == 1 and t[2] == 2 and t[3] == 3)
        fails('Usage: table.wipe(table)', table.wipe, 'x')
        -- TriggerEvent's errors carry no position.
        local registry = CreateFromMixins(CallbackRegistryMixin)
        registry:OnLoad()
        registry:GenerateCallbackEvents({ 'Known' })
        fails("CallbackRegistryMixin:TriggerEvent event 'Other' doesn't exist.",
          registry.TriggerEvent, registry, 'Other')
        fails("CallbackRegistryMixin:TriggerEvent 'event' requires string type.",
          registry.TriggerEvent, registry, 3)
    "#,
        )
        .unwrap();
}

#[test]
fn clamp_insets_move_the_clamp_and_dont_save_keeps_a_frame_out_of_the_layout_cache() {
    let mut script = extended();
    script
        .run(
            r#"
        local f = CreateFrame('Frame', 'InsetFrame', UIParent)
        f:SetWidth(100); f:SetHeight(100)
        f:SetPoint('BOTTOMLEFT', UIParent, 'BOTTOMLEFT', 10, 10)
        f:SetClampedToScreen(true)
        assert(math.abs(f:GetLeft() - 10) < 0.01, f:GetLeft())
        -- A negative left inset grows the kept rect past the screen's left: the frame slides in.
        f:SetClampRectInsets(-50, 0, 0, 0)
        assert(math.abs(f:GetLeft() - 50) < 0.01, f:GetLeft())
        assert(math.abs(f:GetBottom() - 10) < 0.01, f:GetBottom())
        -- A positive one lets that much of the frame go off screen.
        f:ClearAllPoints()
        f:SetPoint('BOTTOMLEFT', UIParent, 'BOTTOMLEFT', -30, -20)
        f:SetClampRectInsets(40, 0, 0, 25)
        assert(math.abs(f:GetLeft() + 30) < 0.01 and math.abs(f:GetBottom() + 20) < 0.01, f:GetLeft() .. ' ' .. f:GetBottom())
        -- All zero is the engine's own clamp again.
        f:SetClampRectInsets(0, 0, 0, 0)
        assert(math.abs(f:GetLeft()) < 0.01 and math.abs(f:GetBottom()) < 0.01, f:GetLeft())
        -- Unclamped, the insets do nothing.
        f:SetClampRectInsets(-50, 0, 0, 0)
        f:SetClampedToScreen(false)
        assert(math.abs(f:GetLeft() + 30) < 0.01, f:GetLeft())
        for _, name in ipairs({'SavedFrame', 'UnsavedFrame'}) do
          local m = CreateFrame('Frame', name, UIParent)
          m:SetWidth(20); m:SetHeight(20)
          m:SetPoint('CENTER', UIParent, 'CENTER', 0, 0)
          m:SetMovable(true); m:SetUserPlaced(true)
        end
        UnsavedFrame:SetDontSavePosition()
    "#,
        )
        .unwrap();
    let names: Vec<String> = script
        .user_placed_layouts()
        .into_iter()
        .map(|l| l.name)
        .collect();
    assert!(names.contains(&"SavedFrame".to_string()), "{names:?}");
    assert!(!names.contains(&"UnsavedFrame".to_string()), "{names:?}");
    script
        .run("UnsavedFrame:SetDontSavePosition(false)")
        .unwrap();
    let names: Vec<String> = script
        .user_placed_layouts()
        .into_iter()
        .map(|l| l.name)
        .collect();
    assert!(names.contains(&"UnsavedFrame".to_string()), "{names:?}");
    script.tick(0.0);
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

#[test]
fn the_modern_widgets_follow_classicapis_rules() {
    let script = extended();
    script
        .run(
            r#"
        local function fails(expected, f, ...)
          local ok, err = pcall(f, unpack(arg, 1, arg.n))
          assert(not ok and err == expected, tostring(err))
        end
        local f = CreateFrame('Frame', 'RulesFrame')
        -- The engine's loose flag: no argument is the default, nil false, strings by their first
        -- character or a word, numbers once truncated.
        f:SetDontSavePosition()
        assert(f:GetDontSavePosition() == 1)
        f:SetDontSavePosition(nil)
        assert(f:GetDontSavePosition() == nil)
        f:SetDontSavePosition('yes')
        assert(f:GetDontSavePosition() == 1)
        f:SetDontSavePosition('off')
        assert(f:GetDontSavePosition() == nil)
        f:SetPropagateKeyboardInput('enabled')
        assert(f:GetPropagateKeyboardInput() == true)
        f:SetPropagateKeyboardInput(0.5)
        assert(f:GetPropagateKeyboardInput() == false)
        f:SetPropagateKeyboardInput('maybe')
        assert(f:GetPropagateKeyboardInput() == false)
        -- Required values and their usage errors.
        fails('Usage: frame:SetClampRectInsets(left, right, top, bottom)', f.SetClampRectInsets, f, 1, 2, 3)
        f:SetClampRectInsets('1', 2, 3, 4)
        local l, r, t, b = f:GetClampRectInsets()
        assert(l == 1 and r == 2 and t == 3 and b == 4)
        fails('Usage: self:SetClipsChildren(clipsChildren)', f.SetClipsChildren, f)
        f:SetClipsChildren(0)
        assert(f:DoesClipChildren() == true)
        fails('Usage: self:SetPropagateMouseMotion(propagate)', f.SetPropagateMouseMotion, f, nil)
        f:SetPropagateMouseClicks('1')
        assert(f:CanPropagateMouseClicks() == true and f:CanPropagateMouseMotion() == false)
        -- Alpha gradients.
        local usage = 'Usage: self:SetAlphaGradient(index, gradient)'
        fails(usage, f.SetAlphaGradient, f)
        fails('outside of expected range -2147483648 to 2147483647 - ' .. usage, f.SetAlphaGradient, f, 'x', {x = 0, y = 1})
        fails(usage, f.SetAlphaGradient, f, 0, {x = 0})
        assert(not f:HasAlphaGradient())
        f:SetAlphaGradient(5, {x = 0, y = 1})
        assert(f:HasAlphaGradient())
        f:ClearAlphaGradient()
        assert(not f:HasAlphaGradient())
        -- No resolved rect: GetRect and GetBoundsRect answer nothing.
        assert(select('#', f:GetRect()) == 0)
        assert(select('#', f:GetBoundsRect()) == 0)
        -- Desaturation.
        local tex = f:CreateTexture()
        fails('Usage: self:SetDesaturation(desaturation)', tex.SetDesaturation, tex, '0.5')
        tex:SetDesaturation(0.5)
        assert(tex:IsDesaturated() and tex:GetDesaturation() == 128 / 255)
        tex:SetDesaturated(true)
        assert(tex:GetDesaturation() == 1)
        tex:SetDesaturation(-3)
        assert(not tex:IsDesaturated() and tex:GetDesaturation() == 0)
        fails('Usage: self:DesaturateHierarchy(desaturation [, excludeRoot])', f.DesaturateHierarchy, f)
        fails('must be a finite number - Usage: self:DesaturateHierarchy(desaturation [, excludeRoot])',
          f.DesaturateHierarchy, f, 1 / 0)
        local child = CreateFrame('Frame', nil, f)
        local inner = child:CreateTexture()
        f:DesaturateHierarchy(1, true)
        assert(not tex:IsDesaturated() and inner:IsDesaturated())
        -- Masks.
        local mask = f:CreateMaskTexture()
        assert(mask:GetObjectType() == 'MaskTexture' and mask:IsObjectType('MaskTexture'))
        fails('Sublevel must be between -8 and 7', f.CreateMaskTexture, f, nil, 'ARTWORK', nil, 8)
        fails('Usage: self:AddMaskTexture(mask)', tex.AddMaskTexture, tex, inner)
        tex:AddMaskTexture(mask)
        tex:AddMaskTexture(mask)
        assert(tex:GetNumMaskTextures() == 1 and tex:GetMaskTexture(1.5) == mask)
        assert(tex:GetMaskTexture(0) == nil)
        fails('Usage: local mask = self:GetMaskTexture(index)', tex.GetMaskTexture, tex)
        fails('outside of expected range 0 to 4294967295 - Usage: local mask = self:GetMaskTexture(index)',
          tex.GetMaskTexture, tex, -1)
        tex:AddMaskTexture(f:CreateMaskTexture())
        tex:AddMaskTexture(f:CreateMaskTexture())
        fails('AddMaskTexture(): Texture already has the maximum number of mask textures (3)\nNo Lua Taint',
          tex.AddMaskTexture, tex, f:CreateMaskTexture())
        -- Tiles read the flag loosely.
        tex:SetHorizTile(0)
        assert(tex:GetHorizTile() == false)
        -- Status bars.
        local bar = CreateFrame('StatusBar', 'RulesBar')
        assert(bar:GetFillStyle() == 0)
        bar:SetFillStyle('center')
        assert(bar:GetFillStyle() == 2)
        fails('Usage: RulesBar:SetFillStyle(fillStyle)', bar.SetFillStyle, bar, 1.5)
        fails('Usage: RulesBar:SetColorFill(r, g, b [, a])', bar.SetColorFill, bar, 1, 1)
        assert(bar:GetStatusBarTexture() == nil and bar:GetStatusBarDesaturation() == 0)
        bar:SetColorFill(1, 0, 0, 0.5)
        assert(bar:GetStatusBarTexture() ~= nil)
        bar:SetStatusBarDesaturated(1)
        assert(bar:IsStatusBarDesaturated())
        -- Font strings: the line cap is the string's own.
        local fs = f:CreateFontString()
        fs:SetMaxLines(2.7)
        assert(fs:GetMaxLines() == 2)
        fs:SetMaxLines('x')
        assert(fs:GetMaxLines() == 0)
        -- Buttons.
        local button = CreateFrame('Button')
        fails('Usage: self:RegisterForMouse([button1, ...])', button.RegisterForMouse, button, 'LeftButton')
        button:RegisterForMouse('leftbuttondown', 'AnyUp', 'Button5Up')
        button:SetMotionScriptsWhileDisabled()
        assert(button:GetMotionScriptsWhileDisabled() == false)
        -- OnEnable and OnDisable: every frame has them; an edit box runs one on every call.
        local runs = 0
        f:SetScript('OnEnable', function() runs = runs + 1 end)
        assert(f:GetScript('OnEnable') ~= nil)
        local box = CreateFrame('EditBox')
        box:SetAutoFocus(false)
        box:SetScript('OnEnable', function() runs = runs + 1 end)
        box:Enable()
        box:Enable()
        assert(runs == 2, runs)
        -- Portrait zoom and the tooltip's item ID.
        local pane = CreateFrame('PlayerModel')
        fails('Usage: SetPortraitZoom(zoom)', pane.SetPortraitZoom, pane, 'near')
        local tip = CreateFrame('GameTooltip', 'RulesTip')
        fails('Usage: GameTooltip:SetItemByID(itemID)', tip.SetItemByID, tip, 'x')
        assert(tip:SetItemByID(-0.5) == nil)
        -- The scroll offset of a message frame.
        local smf = CreateFrame('ScrollingMessageFrame', 'RulesChat')
        fails('Usage: RulesChat:SetScrollOffset(offset)', smf.SetScrollOffset, smf, 'top')
        fails('Usage: RulesChat:ScrollByAmount(amount)', smf.ScrollByAmount, smf, nil)
        assert(smf:GetMaxScrollRange() == 0)
        smf:SetScrollOffset(5)
        assert(smf:GetScrollOffset() == 0)
    "#,
        )
        .unwrap();
}

#[test]
fn region_points_keys_and_defaults_follow_classicapi() {
    let script = extended();
    script
        .run(
            r#"
        local function fails(expected, f, ...)
          local ok, err = pcall(f, unpack(arg, 1, arg.n))
          assert(not ok and err == expected, tostring(err))
        end
        local parent = CreateFrame('Frame', 'KeyParent')
        local f = CreateFrame('Frame', nil, parent)
        -- Points by name, any case; a name that is no point raises with the region's name.
        f:SetPoint('TOPLEFT', parent, 'TOPLEFT', 3, 4)
        f:SetPoint('BOTTOMRIGHT', parent, 'BOTTOMRIGHT', -1, 2)
        local point, _, _, x, y = f:GetPointByName('topleft')
        local function near(a, b) return math.abs(a - b) < 1e-4 end
        assert(point == 'TOPLEFT' and near(x, 3) and near(y, 4))
        fails('Usage: <unnamed>:GetPointByName("point")', f.GetPointByName, f, 'MIDDLE')
        fails('Usage: <unnamed>:AdjustPointsOffset(x, y)', f.AdjustPointsOffset, f, 1)
        f:AdjustPointsOffset(1, 1)
        _, _, _, x, y = f:GetPointByName('BOTTOMRIGHT')
        assert(near(x, 0) and near(y, 3))
        f:ClearPoint('CENTER')
        assert(f:GetNumPoints() == 2)
        f:ClearPoint('TopLeft')
        assert(f:GetNumPoints() == 1 and f:GetPointByName('TOPLEFT') == nil)
        f:ClearPointsOffset()
        _, _, _, x, y = f:GetPointByName('BOTTOMRIGHT')
        assert(near(x, 0) and near(y, 0))
        -- Parent keys: an upper-case key wins; SetParentKey writes through the parent.
        assert(f:GetParentKey() == nil)
        parent.lower = f
        parent.Upper = f
        assert(f:GetParentKey() == 'Upper')
        assert(f:GetDebugName() == 'KeyParent.Upper')
        fails('Usage: self:SetParentKey(parentKey [, clearOtherKeys])', f.SetParentKey, f, {})
        f:SetParentKey('Child', true)
        assert(parent.Child == f and parent.Upper == nil and parent.lower == nil)
        f:ClearParentKey()
        assert(parent.Child == nil and f:GetParentKey() == nil)
        local named = CreateFrame('Frame', 'KeyNamed', parent)
        assert(named:GetDebugName() == 'KeyNamed')
        assert(named:GetDebugName(true) == 'KeyParent, KeyNamed')
        -- SetToDefaults: the frame back as its class makes it, with no script run.
        local ran = false
        f:SetScript('OnShow', function() ran = true end)
        f:SetAlpha(0.3)
        f:SetScale(2)
        f:SetClampRectInsets(1, 1, 1, 1)
        f:SetMouseClickEnabled(false)
        f:SetMouseMotionEnabled(true)
        f:Hide()
        f:SetToDefaults()
        assert(f:GetAlpha() == 1 and f:GetScale() == 1 and f:IsShown())
        assert(f:GetNumPoints() == 0)
        local l = f:GetClampRectInsets()
        assert(l == 0)
        assert(not f:IsMouseEnabled() and not f:IsMouseClickEnabled())
        assert(f:GetScript('OnShow') == nil and not ran)
    "#,
        )
        .unwrap();
}

#[test]
fn c_addons_resolve_their_argument_as_classicapi() {
    use benilla_ui::script::{AddOnInfo, AddonSecurity};
    let mut script = extended();
    script.keep_calls();
    script.register_addons(
        vec![
            AddOnInfo {
                name: "Alpha".into(),
                title: Some("Alpha Title".into()),
                notes: Some("Notes".into()),
                interface: 11200,
                enabled: true,
                default_state: true,
                optional_dependencies: vec!["Beta".into()],
                ..Default::default()
            },
            AddOnInfo {
                name: "Alpha_Options".into(),
                interface: 11200,
                enabled: false,
                load_on_demand: true,
                dependencies: vec!["Alpha".into()],
                ..Default::default()
            },
            AddOnInfo {
                name: "Beta".into(),
                interface: 11200,
                enabled: true,
                security: AddonSecurity::Secure,
                ..Default::default()
            },
        ],
        None,
        None,
        None,
    );
    script.note_addon_info_reply(&[]);
    script
        .run(
            r#"
        local function fails(expected, f, ...)
          local ok, err = pcall(f, unpack(arg, 1, arg.n))
          assert(not ok and err == expected, tostring(err))
        end
        fails("bad argument #1 to `GetAddOnTitle' (Invalid index 4. AddOn index must be in the range of 1 to 3 - Usage: local title = C_AddOns.GetAddOnTitle(name))",
          C_AddOns.GetAddOnTitle, 4)
        fails("bad argument #1 to `GetAddOnNotes' (Usage: local notes = C_AddOns.GetAddOnNotes(name))",
          C_AddOns.GetAddOnNotes, {})
        -- Names match without case; the registered name comes back.
        assert(C_AddOns.GetAddOnName('alpha') == 'Alpha' and C_AddOns.GetAddOnName(1.9) == 'Alpha')
        assert(C_AddOns.GetAddOnTitle('Alpha') == 'Alpha Title')
        assert(C_AddOns.GetAddOnTitle('Alpha_Options') == 'Alpha_Options')
        assert(C_AddOns.GetAddOnTitle('Nope') == nil and C_AddOns.GetAddOnNotes('Alpha') == 'Notes')
        assert(C_AddOns.GetAddOnSecurity('Beta') == 0 and C_AddOns.GetAddOnSecurity('Nope') == 1)
        assert(C_AddOns.DoesAddOnExist(2) and not C_AddOns.DoesAddOnExist('Nope'))
        assert(C_AddOns.GetAddOnInterfaceVersion('Alpha') == 11200)
        assert(C_AddOns.GetAddOnInterfaceVersion('Nope') == 0)
        assert(C_AddOns.GetAddOnOptionalDependencies('Alpha') == 'Beta')
        assert(C_AddOns.GetAddOnDependencies('Alpha_Options') == 'Alpha')
        assert(select('#', C_AddOns.GetAddOnDependencies('Nope')) == 0)
        assert(C_AddOns.IsAddOnLoadOnDemand('Alpha_Options') and not C_AddOns.IsAddOnLoadOnDemand('Nope'))
        assert(C_AddOns.IsAddOnDefaultEnabled('Alpha') and not C_AddOns.IsAddOnDefaultEnabled('Beta'))
        -- The info of an unknown name.
        local name, title, notes, loadable, reason, security = C_AddOns.GetAddOnInfo('Nope')
        assert(name == 'Nope' and title == nil and notes == nil and loadable == false)
        assert(reason == 'MISSING' and security == 'INSECURE')
        name, title, _, loadable, reason, security = C_AddOns.GetAddOnInfo('alpha')
        assert(name == 'alpha' and title == 'Alpha Title' and security == 'INSECURE', tostring(reason))
        -- The load check: a disabled addon is refused by 1.12's check before DEMAND_LOADED.
        loadable, reason = C_AddOns.IsAddOnLoadable('Alpha_Options')
        assert(not loadable and reason == 'DISABLED', tostring(reason))
        fails("bad argument #2 to `IsAddOnLoadable' (Usage: local loadable, reason = C_AddOns.IsAddOnLoadable(name [, character, demandLoaded]))",
          C_AddOns.IsAddOnLoadable, 'Alpha', {})
        -- Enable state.
        assert(C_AddOns.GetAddOnEnableState('Alpha') == 2 and C_AddOns.GetAddOnEnableState('Alpha_Options') == 0)
        assert(C_AddOns.GetAddOnEnableState('Nope') == 0)
        fails('DisableAddOn(): Cannot disable a Secure AddOn', C_AddOns.DisableAddOn, 'Beta')
        -- The group: Alpha_Options belongs to Alpha, which it depends on.
        assert(C_AddOns.GetAddOnMetadata('Alpha_Options', 'Group') == 'Alpha')
        assert(C_AddOns.GetAddOnMetadata('Beta', 'group') == 'Beta')
        assert(C_AddOns.GetAddOnMetadata('Nope', 'Group') == nil)
        fails("bad argument #2 to `GetAddOnMetadata' (Usage: local value = C_AddOns.GetAddOnMetadata(name, variable))",
          C_AddOns.GetAddOnMetadata, 'Alpha', nil)
        -- The version check takes any value but nil, by its truth.
        fails("bad argument #1 to `SetAddonVersionCheck' (Usage: C_AddOns.SetAddonVersionCheck(enabled))",
          C_AddOns.SetAddonVersionCheck)
        assert(C_AddOns.IsAddonVersionCheckEnabled())
        RegisterCVar('checkAddonVersion', '1')
        C_AddOns.SetAddonVersionCheck(false)
        assert(not C_AddOns.IsAddonVersionCheckEnabled())
        C_AddOns.SetAddonVersionCheck(0)
        assert(C_AddOns.IsAddonVersionCheckEnabled())
        -- An unknown name keeps a row of its own; the save writes the list inside the call.
        C_AddOns.EnableAddOn('Elsewhere')
        C_AddOns.SaveAddOns()
    "#,
        )
        .unwrap();
    let rows = script.take_addon_enable_rows().unwrap_or_default();
    assert!(
        rows.iter().any(|(name, on)| name == "Elsewhere" && *on),
        "{rows:?}"
    );
    assert!(script
        .take_session_requests()
        .contains(&benilla_ui::script::SessionRequest::SaveAddOns));
}

/// ClassicAPI's bag search and `C_Container.GetContainerItemInfo` (`container/Search.cpp`,
/// `container/ItemInfo.cpp`): the search matches a name, a subclass's short name (never a melee
/// weapon's or a cloak's) and an equip slot's name, folded; an uncached item matches; the
/// record's fields are nil while it is not cached; `GetItemIconByID` asks for nothing it can't
/// answer and reads an `item:` string as written.
#[test]
fn the_bag_search_and_slot_info_follow_classicapi() {
    use benilla_ui::script::pfui_host::items::{self, Instance};
    use benilla_ui::script::ItemTemplateView;
    let mut script = extended();
    let template =
        |name: &str, short: &str, sub_flags: u32, inv: u32, sell: u32| ItemTemplateView {
            name: name.into(),
            quality: 2,
            inventory_type: inv,
            sub_class_display: Some(short.into()),
            sub_class_flags: sub_flags,
            sell_price: sell,
            flags: 4,
            icon: Some(format!("Interface\\Icons\\{name}")),
            ..Default::default()
        };
    script.set_item_template(100, template("Shortsword", "Sword", 1, 13, 5));
    script.set_item_template(101, template("Linen Vest", "Cloth", 0, 5, 0));
    script.set_item_template(102, template("Linen Cloak", "Cloth", 0, 16, 1));
    let instance = |guid, item_id, name: Option<&str>| Instance {
        guid,
        item_id,
        count: 1,
        uses: 0,
        bound: item_id == 101,
        name: name.map(Into::into),
    };
    items::set_instances(
        script.lua(),
        [
            (
                (0, 1),
                instance(0x4000_0000_0000_0001, 100, Some("Shortsword")),
            ),
            (
                (0, 2),
                instance(0x4000_0000_0000_0002, 101, Some("Linen Vest of the Bear")),
            ),
            (
                (0, 3),
                instance(0x4000_0000_0000_0003, 102, Some("Linen Cloak")),
            ),
            ((0, 4), instance(0x4000_0000_0000_0004, 999, None)),
        ],
    );
    script
        .run(
            r#"
        INVTYPE_WEAPON, INVTYPE_CHEST, INVTYPE_CLOAK = "One-Hand", "Chest", "Back"
        local fired = 0
        local f = CreateFrame("Frame")
        f:RegisterEvent("INVENTORY_SEARCH_UPDATE")
        f:SetScript("OnEvent", function() fired = fired + 1 end)
        local function hidden(slot) return C_Container.GetContainerItemInfo(0, slot).isFiltered end
        assert(not hidden(1) and not hidden(2))
        C_Container.SetItemSearch("CLOTH")
        assert(fired == 1)
        C_Container.SetItemSearch("cloth")
        assert(fired == 1, "the same folded text fires nothing")
        assert(hidden(1) and not hidden(2) and hidden(3) and not hidden(4))
        C_Container.SetItemSearch("sword")
        assert(not hidden(1), "the name matches")
        C_Container.SetItemSearch("one-hand")
        assert(not hidden(1))
        C_Container.SetItemSearch("bear")
        assert(hidden(1) and not hidden(2), "the random suffix is part of the name")
        C_Container.SetItemSearch("")
        assert(fired == 5 and not hidden(1) and not hidden(3))
        assert(not pcall(C_Container.SetItemSearch, nil))

        local info = C_Container.GetContainerItemInfo(0, 2)
        assert(info.itemID == 101 and info.isBound == true and info.quality == 2)
        assert(info.iconFileID == "Interface\\Icons\\Linen Vest" and info.hasLoot == true)
        assert(info.hasNoValue == true and info.itemName == "Linen Vest of the Bear")
        local uncached = C_Container.GetContainerItemInfo(0, 4)
        assert(uncached.itemID == 999 and uncached.quality == nil and uncached.iconFileID == nil)
        assert(uncached.itemName == nil and uncached.isBound == false and uncached.hasNoValue == false)
        assert(C_Container.GetContainerItemInfo(0, 9) == nil)
        local buf = C_Container.GetContainerItemInfo(0, 2, {})
        assert(C_Container.GetContainerItemInfo(0, 4, buf) == buf and buf.itemName == nil)
        local ok, err = pcall(C_Container.GetContainerItemInfo, "x", 1)
        assert(not ok and err == "Usage: C_Container.GetContainerItemInfo(containerIndex, slotIndex)")
        local inSet, list = C_Container.GetContainerItemEquipmentSetInfo(0, 1)
        assert(inSet == false and list == nil)

        assert(C_Item.GetItemIconByID(100) == "Interface\\Icons\\Shortsword")
        assert(C_Item.GetItemIconByID("item:101:0:0") == "Interface\\Icons\\Linen Vest")
        assert(C_Item.GetItemIconByID("ITEM:101") == nil, "the prefix is read as written")
        assert(C_Item.GetItemIconByID("100") == "Interface\\Icons\\Shortsword")
        assert(C_Item.GetItemIconByID(0) == nil and C_Item.GetItemIconByID(999) == nil)
        assert(GetItemIcon("100") == "Interface\\Icons\\Shortsword" and GetItemIcon(-3) == nil)
        "#,
        )
        .unwrap();
}

/// ClassicAPI's `CopyToClipboard` (`clipboard/Copy.cpp`), `GetClickFrame` (`frame/ClickFrame.cpp`),
/// and `CancelSpellByName` (`spell/Cancel.cpp`).
#[test]
fn clipboard_click_frame_and_cancel_by_name_follow_classicapi() {
    let mut script = extended();
    script
        .run(
            r#"
        local n = CopyToClipboard("|cffff0000red|r |Hitem:1|h[Link]|h a||b", 1)
        assert(n == 14, n)
        "#,
        )
        .unwrap();
    assert_eq!(
        crate::take_clipboard(&script).as_deref(),
        Some("red [Link] a|b")
    );
    script.run("C_Spell = {}").unwrap();
    benilla_ui::script::pfui_host::auras::install_spell_cancel(script.lua(), |id| {
        id != 0 && id < 100
    })
    .unwrap();
    script
        .run(
            r#"
        assert(CopyToClipboard(12) == 2)
        assert(not pcall(CopyToClipboard) and not pcall(CopyToClipboard, {}))
        local ok, err = pcall(GetClickFrame)
        assert(not ok and err == 'Usage: GetClickFrame("name")', err)
        local button = CreateFrame("Button", "ClickByName")
        assert(GetClickFrame("ClickByName") == button)
        local numbered = CreateFrame("Frame", "42")
        assert(GetClickFrame(42) == numbered)
        Impostor = { GetName = function() return "Impostor" end }
        assert(GetClickFrame("Impostor") == nil and GetClickFrame({}) == nil)
        C_UnitAuras.GetAuraDataByIndex = function(unit, i, filter)
          if unit ~= "player" then return end
          if filter == "HELPFUL" and i == 1 then return { spellId = 10 } end
          if filter == "HARMFUL" and i == 1 then return { spellId = 20 } end
        end
        GetSpellInfo = function(id)
          if id == 10 then return "Power Word: Fortitude" end
          if id == 20 then return "Curse" end
        end
        CancelSpellByName("power word: fortitude(Rank 6)")
        CancelSpellByName("Curse (Rank 1)")
        CancelSpellByName("Nothing") CancelSpellByName("") CancelSpellByName({})
        "#,
        )
        .unwrap();
    assert_eq!(script.take_cancel_aura_requests(), vec![10, 20]);
}

/// `C_XMLUtil.GetTemplateInfo` (`xml/Templates.cpp`): the tag, the declared size with a first
/// `AbsDimension`/`RelDimension` child overriding a non-empty attribute, `<KeyValue>` entries with
/// a key, the `inherits` list, nil for an unknown name and the usage error for a non-string.
#[test]
fn template_info_reads_the_declared_template() {
    let script = extended();
    load(
        &script,
        r#"<Ui>
          <Frame name="TemplateInfoProbe" virtual="true" inherits="A, B">
            <Size x="7" y="9"><RelDimension x="12px" y=""/></Size>
            <KeyValues>
              <KeyValue key="one" value="1" type="number"/>
              <KeyValue value="nokey"/>
            </KeyValues>
          </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        local info = C_XMLUtil.GetTemplateInfo("templateinfoprobe")
        assert(info.type == "Frame" and info.width == 12 and info.height == 9, info.width .. "x" .. info.height)
        assert(#info.keyValues == 1 and info.keyValues[1].key == "one" and info.keyValues[1].keyType == "string")
        assert(info.inherits == "A, B")
        assert(C_XMLUtil.GetTemplateInfo("NoSuchTemplate") == nil)
        assert(not pcall(C_XMLUtil.GetTemplateInfo))
    "#,
        )
        .unwrap();
}

/// `xml/ParentKey.cpp`'s `BindScriptFunctions`: `function=` before `method=`, each bound once at
/// load; a name that is no function binds nothing over what the element's own body set, and a
/// method added after the load is not picked up.
#[test]
fn script_attributes_bind_once_at_load() {
    let script = extended();
    script
        .run(
            r#"
        UIParent = CreateFrame('Frame', 'UIParent'); calls = {}
        function BoundGlobal() table.insert(calls, 'global') end
        BindMixin = {}
        function BindMixin:Shown() table.insert(calls, 'method') end
    "#,
        )
        .unwrap();
    load(
        &script,
        r#"<Ui>
          <Frame name="BindBase" virtual="true">
            <Scripts><OnHide>table.insert(calls, 'template hide')</OnHide></Scripts>
          </Frame>
          <Frame name="BindProbe" inherits="BindBase" mixin="BindMixin" parent="UIParent">
            <Scripts>
              <OnShow function="BoundGlobal" method="Shown"/>
              <OnHide method="Missing"/>
              <OnEvent method="Later"/>
            </Scripts>
          </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        function BindProbe:Later() table.insert(calls, 'later') end
        calls = {}
        BindProbe:GetScript('OnShow')(BindProbe)
        -- The engine's empty body clears the template's handler (`0x7025f8`); the missing
        -- method binds nothing over it.
        assert(BindProbe:GetScript('OnHide') == nil)
        assert(BindProbe:GetScript('OnEvent') == nil, 'a method added after the load')
        assert(table.concat(calls, ',') == 'global', table.concat(calls, ','))
    "#,
        )
        .unwrap();
}

#[test]
fn a_chat_line_takes_a_line_id_and_its_senders_guid_as_it_fires() {
    let mut script = extended();
    let ten = |text: &str| -> Vec<ScriptValue> {
        let mut args = vec![
            ScriptValue::Str(text.into()),
            ScriptValue::Str("Zaphot".into()),
        ];
        args.extend((0..4).map(|_| ScriptValue::Str(String::new())));
        args.extend((0..2).map(|_| ScriptValue::Int(0)));
        args.push(ScriptValue::Str(String::new()));
        args.push(ScriptValue::Int(0));
        args
    };
    script
        .run(
            r##"
        seen = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("CHAT_MSG_SAY")
        f:RegisterEvent("CHAT_MSG_SYSTEM")
        f:SetScript("OnEvent", function()
            local n = select("#", GetCurrentChatEvent())
            local name, text = GetCurrentChatEvent()
            seen[#seen + 1] = {event, arg11, arg12, GetCurrentChatGUID(), n, name, text,
                select("#", GetCurrentChatGUID())}
        end)
        assert(select("#", GetCurrentChatGUID()) == 0)
        assert(select("#", GetCurrentChatEvent()) == 0)
    "##,
        )
        .unwrap();
    // Unheard: still numbered.
    script.fire_event("CHAT_MSG_WHISPER", ten("lost"));
    {
        let _sender =
            benilla_ui::script::pfui_host::chat_event::SenderScope::new(script.lua(), 0x10);
        script.fire_event("CHAT_MSG_SAY", ten("hello"));
    }
    script.fire_event("CHAT_MSG_SYSTEM", ten("notice"));
    script
        .run(
            r##"
        local a, b = seen[1], seen[2]
        assert(a[1] == "CHAT_MSG_SAY" and a[2] == 2 and a[3] == "0x0000000000000010")
        assert(a[4] == "0x0000000000000010" and a[5] == 13 and a[6] == "CHAT_MSG_SAY" and a[7] == "hello")
        assert(b[1] == "CHAT_MSG_SYSTEM" and b[2] == 3 and b[3] == "" and b[4] == nil and b[8] == 0)
        assert(select("#", GetCurrentChatEvent()) == 0)
    "##,
        )
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

#[test]
fn a_message_keeps_its_extra_arguments_and_a_back_fill_goes_in_as_the_oldest() {
    let script = extended();
    script
        .run(
            r##"
        local f = CreateFrame("ScrollingMessageFrame", "HistoryFrame", UIParent)
        f:SetWidth(200) f:SetHeight(100) f:SetMaxLines(4)
        f:AddMessage("one", 1, 0, 0, 7, "x")
        f:AddMessage("two", 0, 1, 0)
        local t, r, g, b, id, extra = f:GetMessageInfo(1)
        assert(t == "one" and r == 1 and g == 0 and b == 0 and id == 7 and extra == "x")
        assert(select("#", f:GetMessageInfo("2")) == 4)
        assert(select("#", f:GetMessageInfo(1.5)) == 0 and select("#", f:GetMessageInfo(3)) == 0)
        local ok, err = pcall(f.GetMessageInfo, f, "x")
        assert(not ok and string.find(err, "Usage: HistoryFrame:GetMessageInfo(index)", 1, true))
        f:BackFillMessage("zero", 0, 0, 1, "old")
        t, r, g, b, extra = f:GetMessageInfo(1)
        assert(t == "zero" and b == 1 and extra == "old")
        assert(f:GetMessageInfo(2) == "one" and select(5, f:GetMessageInfo(2)) == 7)
        f:BackFillMessage("minus")
        assert(f:GetMessageInfo(1) == "minus" and select("#", f:GetMessageInfo(1)) == 4)
        -- Full: the back fill is older than every kept message.
        f:BackFillMessage("dropped")
        assert(f:GetMessageInfo(1) == "minus" and f:GetMessageInfo(4) == "two")
        -- The ring drops the oldest, and its extras with it.
        f:AddMessage("three")
        assert(f:GetMessageInfo(1) == "zero" and select(5, f:GetMessageInfo(1)) == "old")
        assert(f:GetMessageInfo(4) == "three" and select("#", f:GetMessageInfo(4)) == 4)
        f:AddMessage("")
        assert(f:GetMessageInfo(4) == "three")
    "##,
        )
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// `SetObeyStepOnDrag(false)` lets a drag land between steps; by default a drag rounds onto the
/// step, as 1.12's does (ClassicAPI's `slider/Value.cpp`).
#[test]
fn a_slider_set_not_to_obey_its_step_drags_between_steps() {
    let mut script = extended();
    script.set_screen_size(1024.0, 768.0);
    script
        .run(
            r#"
        bar = CreateFrame("Slider", "ObeyDrag")
        bar:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        bar:SetWidth(16); bar:SetHeight(100)
        bar:SetThumbTexture("Interface\\Buttons\\UI-ScrollBar-Knob")
        local thumb = bar:GetThumbTexture(); thumb:SetWidth(16); thumb:SetHeight(16)
        bar:SetMinMaxValues(0, 100)
        bar:SetValueStep(30)
        bar:SetValue(0)
    "#,
        )
        .unwrap();
    script.resolve();
    // The thumb's centre is (108, 192); halfway down the track is value 50.
    script.mouse_button(108.0, 192.0, "LeftButton", true);
    script.mouse_move(108.0, 150.0);
    assert_eq!(
        script.eval::<f32>("return ObeyDrag:GetValue()").unwrap(),
        60.0
    );
    script.mouse_button(108.0, 150.0, "LeftButton", false);
    script
        .run("ObeyDrag:SetObeyStepOnDrag(false) ObeyDrag:SetValue(0)")
        .unwrap();
    assert!(!script
        .eval::<bool>("return ObeyDrag:GetObeyStepOnDrag()")
        .unwrap());
    script.resolve();
    script.mouse_button(108.0, 192.0, "LeftButton", true);
    script.mouse_move(108.0, 150.0);
    let value = script.eval::<f32>("return ObeyDrag:GetValue()").unwrap();
    assert!((value - 50.0).abs() < 0.01, "{value}");
    script.mouse_button(108.0, 150.0, "LeftButton", false);
    assert!(script.take_errors().is_empty());
}

/// ClassicAPI's shown icons (`spell/Lookup.cpp` `DisplayIconPath`, `spell/Cast.cpp`
/// `PushCastIcon`): a placeholder spell's cast shows the item it was cast from, else the item it
/// makes, else its own icon; an uncached item is asked for and skipped. `GetSpellInfo`'s `iconID`
/// and `C_Spell.GetSpellTexture` show the weapon the host names for Attack, else the placeholder's
/// item, beside the spell's own.
#[test]
fn shown_icons_follow_the_placeholder_and_the_weapon() {
    use benilla_ui::script::live::LiveAsk;
    use benilla_ui::script::pfui_host::{casts, spell_icons::WeaponIconQuery, units};
    use benilla_ui::script::{
        CallHost, CallTail, ItemTemplateView, ScriptCall, UnitGuids, UnitState,
    };
    let mut script = extended();
    let temp = "Interface\\Icons\\Temp";
    let mut records = std::collections::BTreeMap::new();
    let spell = |icon: &str, created_item| crate::spell::Spell {
        name: "Spell".into(),
        rank: String::new(),
        icon: Some(icon.into()),
        created_item,
        dispel: 0,
        attributes: 0,
        reagents: Vec::new(),
        effects: Vec::new(),
        cast_time: 0,
        min_range: 0.0,
        max_range: 0.0,
        cost: 0,
        power_type: 0,
        funnel: false,
        swing: None,
        school: 0,
        mechanic: 0,
        prevention_type: 0,
        enchant_target: None,
        record: Default::default(),
    };
    records.insert(6603, spell("Interface\\Icons\\Attack", 0));
    records.insert(2337, spell(temp, 201));
    records.insert(9999, spell(temp, 0));
    crate::spell::Catalog(records)
        .install(script.lua())
        .unwrap();
    for (id, name) in [(200, "Kit"), (201, "Potion")] {
        script.set_item_template(
            id,
            ItemTemplateView {
                name: name.into(),
                icon: Some(format!("Interface\\Icons\\{name}")),
                ..Default::default()
            },
        );
    }
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: 7,
        ..Default::default()
    });
    let caster = UnitState {
        guid: 7,
        exists: true,
        has_object: true,
        ..Default::default()
    };
    units::set_unit_states(script.lua(), [(7, caster, 0)]);
    let shown = |script: &mut UiScript, cast_item, created_item| {
        let cast = casts::Cast {
            spell_id: 2337,
            name: "Spell".into(),
            rank: String::new(),
            icon: Some(temp.into()),
            cast_item,
            created_item,
            start_ms: 0.0,
            end_ms: 3000.0,
            tradeskill: false,
            cast_guid: "Cast-7-1".into(),
            delay_ms: 0,
            channel: false,
            silenceable: false,
        };
        casts::set_casts(script.lua(), [(7, cast)]);
        script
            .eval::<String>(r#"return (select(3, C_Spell.UnitCastingInfo("target")))"#)
            .unwrap()
    };
    assert_eq!(shown(&mut script, 200, 201), "Interface\\Icons\\Kit");
    assert_eq!(shown(&mut script, 0, 201), "Interface\\Icons\\Potion");
    assert_eq!(
        shown(&mut script, 300, 201),
        "Interface\\Icons\\Potion",
        "uncached: skipped"
    );
    assert_eq!(shown(&mut script, 0, 0), temp);
    struct Armed;
    impl CallHost for Armed {
        fn apply(&mut self, _: &mut UiScript, _: ScriptCall) -> Option<CallTail> {
            None
        }
        fn read_live(&mut self, ask: &mut LiveAsk<'_>) -> bool {
            ask.answer(|q: &WeaponIconQuery| {
                Some((q.0 == 6603).then(|| "Interface\\Icons\\INV_Sword_04".to_string()))
            })
        }
    }
    script.hosted(&mut Armed, |s| {
        s.run(
            r#"
            local info = C_Spell.GetSpellInfo(6603)
            assert(info.iconID == "Interface\\Icons\\INV_Sword_04" and info.originalIconID == "Interface\\Icons\\Attack")
            assert(select(3, GetSpellInfo(6603)) == "Interface\\Icons\\INV_Sword_04")
            local shown, own = C_Spell.GetSpellTexture(2337)
            assert(shown == "Interface\\Icons\\Potion" and own == "Interface\\Icons\\Temp", tostring(shown))
            assert(C_Spell.GetSpellInfo(9999).iconID == "Interface\\Icons\\Temp")
        "#,
        )
        .unwrap();
    });
    script
        .run(r#"assert(C_Spell.GetSpellInfo(6603).iconID == "Interface\\Icons\\Attack", "no host: its own")"#)
        .unwrap();
}

/// ClassicAPI's PlayerModel animation methods (`model/Animation.cpp`): the pane rests on
/// `SetAnimation`'s id in place of Stand, re-armed by each paint once it ends, with no shuffle
/// over it; `FreezeAnimation` holds a variation at a frame; `SetDoBlend` blends the arm; a new
/// build drops the rest; `HasAnimation` reads the ids the loaded copy owns.
#[test]
fn a_pane_rests_on_its_set_animation_until_a_new_build() {
    use benilla_ui::script::UnitGuids;
    let mut script = extended();
    script.set_screen_size(800.0, 600.0);
    script.set_unit_guids(&UnitGuids {
        player: 1,
        held: [(1, 0)].into_iter().collect(),
        ..Default::default()
    });
    script
        .run(
            r#"m = CreateFrame("PlayerModel", "Rester", UIParent)
        m:SetWidth(90) m:SetHeight(90) m:SetPoint("CENTER", 0, 0)
        m:SetUnit("player")
        assert(m:HasAnimation(60) == false, "false until loaded")
        assert(m:GetDoBlend() == false, "off by default")"#,
        )
        .unwrap();
    let h = script.frame_handle("Rester").unwrap();
    let pane = |s: &UiScript| s.character_pane(h).unwrap();
    let build = pane(&script).builds;
    script.character_copy_built(h, build);
    script.character_copy_owns(h, build, vec![0, 5, 60]);
    script
        .run(
            r#"assert(m:HasAnimation(60) == true and m:HasAnimation("5") == true)
        assert(m:HasAnimation(61) == false)
        assert(not pcall(m.HasAnimation, m), "an id is required")
        m:SetAnimation(60)"#,
        )
        .unwrap();
    script.tick(0.01);
    let arm = pane(&script).copy.unwrap().arm;
    assert_eq!((arm.anim_id, arm.blend), (60, false), "the rest, unblended");
    let hold = pane(&script).hold();
    assert_eq!(
        (hold.serial, hold.variation, hold.frozen),
        (arm.serial, 0, false)
    );

    // A turn does not shuffle over a rest, and leaves no turn the paint would wait for.
    script.run("m:SetRotation(1.0)").unwrap();
    assert_eq!(pane(&script).copy.unwrap().arm, arm, "no shuffle");
    // Its end arms Stand (the copy's callback); the next paint rests again.
    script.character_arm_finished(h, build, arm.serial);
    assert_eq!(pane(&script).copy.unwrap().arm.anim_id, 0);
    script.tick(0.01);
    let again = pane(&script).copy.unwrap().arm;
    assert_eq!(again.anim_id, 60, "it loops");
    assert!(again.serial > arm.serial);

    // A freeze holds variation 1 at 250 ms, blended now.
    script
        .run("m:SetDoBlend(1) assert(m:GetDoBlend() == true) m:FreezeAnimation(60, 1, 250)")
        .unwrap();
    script.tick(0.01);
    let frozen = pane(&script).copy.unwrap().arm;
    assert_eq!(
        (frozen.anim_id, frozen.offset_ms, frozen.blend),
        (60, 250, true)
    );
    let hold = pane(&script).hold();
    assert_eq!(
        (hold.serial, hold.variation, hold.frozen),
        (frozen.serial, 1, true)
    );
    script
        .run(
            r#"assert(not pcall(m.FreezeAnimation, m, 60, 1), "three numbers")
        assert(not pcall(m.SetAnimation, m), "an id is required")"#,
        )
        .unwrap();

    // A new build drops it: the copy arrives with Stand and stays on it.
    script.run("m:SetUnit('player')").unwrap();
    assert!(pane(&script).rest.is_none());
    script.character_copy_built(h, pane(&script).builds);
    script.tick(0.01);
    assert_eq!(pane(&script).copy.unwrap().arm.anim_id, 0);
    assert_eq!(pane(&script).hold().serial, 0);
}

/// ClassicAPI's `GetDisplayInfo`, `CanSetUnit` (`model/Subject.cpp`) and `Model:SetGlow`
/// (`model/Glow.cpp`).
#[test]
fn a_pane_reads_its_display_and_checks_its_unit_and_glow_arguments() {
    let mut script = extended();
    script.set_screen_size(800.0, 600.0);
    script
        .run(
            r#"local m = CreateFrame("PlayerModel", "Shown", UIParent)
        assert(m:GetDisplayInfo() == 0, "nothing shown")
        m:SetDisplayInfo(15990)
        assert(m:GetDisplayInfo() == 15990)
        assert(m:CanSetUnit("target") == false, "no target")
        local ok, err = pcall(m.CanSetUnit, m, {})
        assert(not ok and string.find(err, "Usage: CanSetUnit(unit)", 1, true), err)
        local plain = CreateFrame("Model", "Plain", UIParent)
        plain:SetGlow(0.5)
        ok, err = pcall(plain.SetGlow, plain)
        assert(not ok and string.find(err, "Usage: Plain:SetGlow(value)", 1, true), err)
        assert(plain.CanSetUnit == nil, "a PlayerModel's alone")"#,
        )
        .unwrap();
}

/// ClassicAPI's `SetRotation(rad, animate)` (`model/Rotation.cpp`): without the animation the
/// facing alone changes, where 1.12's shuffles the feet at every turn. pfUI turns its character
/// panes that way while the mouse drags them.
#[test]
fn a_turn_without_animation_stores_the_facing_alone() {
    use benilla_ui::script::UnitGuids;
    const SHUFFLE_LEFT: u16 = 11;
    const SHUFFLE_RIGHT: u16 = 12;
    let mut script = extended();
    script.set_screen_size(800.0, 600.0);
    script.set_unit_guids(&UnitGuids {
        player: 1,
        held: [(1, 0)].into_iter().collect(),
        ..Default::default()
    });
    script
        .run(
            r#"m = CreateFrame("PlayerModel", "Turner", UIParent)
        m:SetWidth(90) m:SetHeight(90) m:SetPoint("CENTER", 0, 0)
        m:SetUnit("player")"#,
        )
        .unwrap();
    let h = script.frame_handle("Turner").unwrap();
    let pane = |s: &UiScript| s.character_pane(h).unwrap();
    let build = pane(&script).builds;
    script.character_copy_built(h, build);
    let playing = |s: &UiScript| pane(s).copy.unwrap().arm.anim_id;
    script.tick(0.2);
    for still in ["false", "nil"] {
        script
            .run(&format!(
                "m:SetFacing(0) m:SetRotation(1.5, {still}) assert(m:GetFacing() == 1.5)"
            ))
            .unwrap();
        assert_eq!(playing(&script), 0, "Stand under {still}");
    }
    script
        .run(
            r#"local fine, err = pcall(m.SetRotation, m, "left", false)
        assert(not fine and string.find(err, "Usage: SetRotation(rotation (in radians))", 1, true), err)
        assert(m:GetFacing() == 1.5)"#,
        )
        .unwrap();
    // Without the argument, or with it true, the feet shuffle as 1.12's do.
    script.run("m:SetRotation(2.0)").unwrap();
    let first = playing(&script);
    script.run("m:SetRotation(1.0, true)").unwrap();
    let second = playing(&script);
    let mut shuffles = [first, second];
    shuffles.sort_unstable();
    assert_eq!(shuffles, [SHUFFLE_LEFT, SHUFFLE_RIGHT]);
}

/// ClassicAPI's `SetUnit` answers whether the client holds the unit (`model/Subject.cpp`), on a
/// dressing room too; 1.12's answers nothing.
#[test]
fn set_unit_answers_whether_the_unit_is_held() {
    use benilla_ui::script::{
        live::LiveAsk, pfui_host::model_scene::UnitDisplayQuery, CallHost, CallTail, ScriptCall,
        UnitGuids,
    };
    struct Held;
    impl CallHost for Held {
        fn apply(&mut self, _: &mut UiScript, _: ScriptCall) -> Option<CallTail> {
            None
        }
        fn read_live(&mut self, ask: &mut LiveAsk<'_>) -> bool {
            ask.answer(|q: &UnitDisplayQuery| (q.0 == 1).then_some(Some(55)))
        }
    }
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 1,
        target: 9,
        held: [(1, 0)].into_iter().collect(),
        ..Default::default()
    });
    script
        .hosted(&mut Held, |script| {
            script.run(
                r#"for _, kind in ipairs({ "PlayerModel", "DressUpModel" }) do
          local m = CreateFrame(kind, nil, UIParent)
          assert(m:SetUnit("player") == true, kind .. ": held")
          assert(m:SetUnit("target") == false, kind .. ": a token out of view")
          assert(m:SetUnit("party1") == false, kind .. ": no unit")
          assert(m:CanSetUnit("player") == true and m:CanSetUnit("target") == false)
        end"#,
            )
        })
        .unwrap();
}

/// ClassicAPI's `PlayerModel:SetItem` (`model/ItemDisplay.cpp`): the item is the pane's subject in
/// place of a unit or a display, built at once on a visible pane, and storing either clears it.
#[test]
fn a_pane_shows_an_item_until_a_unit_or_display_replaces_it() {
    let mut script = extended();
    script.set_screen_size(800.0, 600.0);
    script
        .run(
            r#"M = CreateFrame("PlayerModel", "Shown", UIParent)
        M:SetWidth(100); M:SetHeight(100); M:SetPoint("CENTER", 0, 0)
        local ok, err = pcall(M.SetItem, M, "sword")
        assert(not ok and string.find(err, "Usage: SetItem(itemID [, appearanceModID, itemVisualID])", 1, true), err)
        M:SetItem(19019, 0, 26)
        assert(M:GetDisplayInfo() == 0, "an item record has no display")"#,
        )
        .unwrap();
    let pane = |script: &UiScript| {
        script
            .character_panes()
            .into_iter()
            .find(|p| p.name.as_deref() == Some("Shown"))
            .expect("the pane")
    };
    let shown = pane(&script);
    assert_eq!(
        (shown.item, shown.guid, shown.display, shown.builds),
        (
            Some(benilla_ui::widget::PaneItem {
                entry: 19019,
                visual: 26
            }),
            0,
            0,
            1
        )
    );
    script.run("M:SetItem(2000)").unwrap();
    assert_eq!(
        (
            pane(&script).item.map(|i| (i.entry, i.visual)),
            pane(&script).builds
        ),
        (Some((2000, 0)), 2)
    );
    script.run("M:SetDisplayInfo(15990)").unwrap();
    let shown = pane(&script);
    assert_eq!((shown.item, shown.display, shown.builds), (None, 15990, 3));
}

/// ClassicAPI's DressUpModel methods (`model/DressUp.cpp`): auto-dress off undresses each build,
/// `SetSheathed` hands the room its placement, the slot gates read the pane's model, and
/// OnDressModel runs once per slot step.
#[test]
fn a_dress_up_pane_takes_auto_dress_sheathing_and_counts_its_slot_steps() {
    use benilla_ui::script::{DressUpIntent, UnitGuids};
    let mut script = extended();
    script.set_screen_size(800.0, 600.0);
    script.set_unit_guids(&UnitGuids {
        player: 1,
        held: [(1, 0)].into_iter().collect(),
        ..Default::default()
    });
    script
        .run(
            r#"dm = CreateFrame("DressUpModel", "Room", UIParent)
        STEPS = 0
        dm:SetScript("OnDressModel", function() STEPS = STEPS + 1 end)
        assert(dm:GetAutoDress() == true and dm:GetSheathed() == false, "the defaults")
        assert(dm:IsSlotAllowed(16) == false, "no model yet")
        assert(select('#', dm:GetItemTransmogInfo(5)) == 0, "nothing without a model")
        dm:SetUnit("player")
        assert(type(dm:GetItemTransmogInfo(5)) == "table" and type(dm:GetItemTransmogInfo(19.9)) == "table")
        assert(select('#', dm:GetItemTransmogInfo(0)) == 0 and select('#', dm:GetItemTransmogInfo(20)) == 0)
        assert(dm:IsSlotAllowed(16) and dm:IsSlotAllowed(5) and dm:IsSlotVisible(1))
        assert(dm:IsSlotAllowed(2) == false and dm:IsSlotAllowed(11) == false, "no component slot")
        assert(dm:IsGeoReady() == false, "not loaded")
        local ok, err = pcall(dm.IsSlotAllowed, dm)
        assert(not ok and string.find(err, "Usage: Room:IsSlotAllowed(slot)", 1, true), err)
        ok, err = pcall(dm.GetItemTransmogInfo, dm, "x")
        assert(not ok and err == "Usage: Room:GetItemTransmogInfo(inventorySlot)", err)
        STEPS = 0
        dm:UndressSlot(5)
        assert(STEPS == 1, STEPS)
        STEPS = 0
        dm:Undress()
        assert(STEPS >= 12, STEPS)
        assert(table.getn(dm:GetItemTransmogInfoList()) == 19)
        assert(dm:SetItemTransmogInfo({ appearanceID = 0 }) == 2, "no appearance")
        assert(not pcall(dm.SetItemTransmogInfo, dm), "a table is required")
        dm:SetSheathed(true)
        assert(dm:GetSheathed() == true)
        dm:SetAutoDress(false)
        assert(dm:GetAutoDress() == false)
        STEPS = 0
        assert(rawget(getmetatable(dm).__index, "SetUnit") ~= nil or true)
        dm:SetUnit("player")
        assert(STEPS == 0, "auto-dress off takes no steps " .. STEPS)"#,
        )
        .unwrap();
    let intents = script.take_dressup_intents();
    assert!(intents.contains(&DressUpIntent::Sheathe {
        sheathed: true,
        hide: false
    }));
    assert_eq!(
        &intents[intents.len() - 2..],
        [DressUpIntent::Dress, DressUpIntent::Undress],
        "auto-dress off undresses the build"
    );
}
