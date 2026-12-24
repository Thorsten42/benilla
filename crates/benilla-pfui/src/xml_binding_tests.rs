//! ClassicAPI's script bindings, the frame types an XML defines, `inherits` lists and
//! `CreateFrame`'s id (`frame/ScriptBindings.cpp`, `xml/Intrinsics.cpp`, `xml/Inherits.cpp`,
//! `frame/CreateFrame.cpp`), and a scene actor's template (`model/SceneActor.cpp`).

use benilla_ui::script::UiScript;

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script
        .run(
            r#"
        UIParent = CreateFrame("Frame", "UIParent")
        UIParent:SetAllPoints()
        order = {}
        function ran()
          local all = table.concat(order, ",")
          order = {}
          return all
        end
        function note(what) return function() table.insert(order, what) end end
        BindMixin = { Pre = note("pre"), Post = note("post") }
        -- Hidden and shown again, which is every OnShow.
        function shown(f)
          f:Hide()
          order = {}
          f:Show()
          return ran()
        end
    "#,
        )
        .unwrap();
    script
}

fn load(script: &UiScript, xml: &str) -> Vec<String> {
    let doc = benilla_ui::framexml::parse(xml).expect("parses");
    let report = benilla_ui::loader::load(script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "load: {:?}", report.errors);
    report.warnings
}

/// `BindType`: a precall and a postcall `OnShow`, a postcall `OnHide`.
fn with_type() -> UiScript {
    let script = extended();
    let warned = load(
        &script,
        r#"<Ui>
          <Frame name="BindType" mixin="BindMixin" intrinsic="true">
            <Scripts>
              <OnShow method="Pre"/>
              <OnShow method="Post" intrinsicOrder="PostCall"/>
              <OnHide method="Post" intrinsicOrder="postcall"/>
              <OnEnter>table.insert(order, "type enter")</OnEnter>
            </Scripts>
          </Frame>
        </Ui>"#,
    );
    assert!(warned.is_empty(), "{warned:?}");
    script
}

/// What a frame is given is its own binding: its type's handlers run around it and stay, whatever
/// `SetScript` is given.
#[test]
fn a_frame_types_handlers_run_around_the_frames_own() {
    let script = with_type();
    script
        .run(
            r#"
        local f = CreateFrame("BindType", nil, UIParent)
        assert(shown(f) == "pre,post")
        f:Hide()
        assert(ran() == "post")
        assert(f:GetScript("OnShow") == nil and f:GetScript("OnHide") == nil)
        assert(f:GetScript("OnShow", 0) == BindMixin.Pre and f:GetScript("OnShow", 2) == BindMixin.Post)
        assert(f:GetScript("OnShow", "2") == BindMixin.Post and f:GetScript("OnShow", 256) == BindMixin.Pre)
        assert(f:GetScript("OnHide", 0) == nil and f:GetScript("OnHide", 2) == BindMixin.Post)
        assert(f:GetScript("OnShow", 3) == nil and f:GetScript("OnShow", -1) == nil)
        assert(f:GetScript("OnShow", 1e12) == nil)
        local own = note("own")
        f:SetScript("OnShow", own)
        assert(f:GetScript("OnShow") == own and f:GetScript("OnShow", 1) == own)
        assert(f:GetScript("onshow", 0) == BindMixin.Pre)
        assert(shown(f) == "pre,own,post")
        f:SetScript("OnShow", nil)
        assert(shown(f) == "pre,post" and f:GetScript("OnShow") == nil)
        -- A plain frame has its own handler alone.
        local plain = CreateFrame("Frame", nil, UIParent)
        plain:SetScript("OnShow", own)
        assert(plain:GetScript("OnShow", 1) == own and plain:GetScript("OnShow", 0) == nil)
    "#,
        )
        .unwrap();
}

/// `HookScript` wraps the binding it names, and an intrinsic one only where the type has it.
#[test]
fn a_hook_lands_on_the_binding_it_names() {
    let script = with_type();
    script
        .run(
            r#"
        local f = CreateFrame("BindType", nil, UIParent)
        assert(f:HookScript("OnShow", note("hook"), 0) == true)
        assert(shown(f) == "pre,hook,post")
        assert(f:HookScript("OnShow", note("own")) == true)
        assert(f:HookScript("OnShow", note("late"), 2) == true)
        assert(shown(f) == "pre,hook,own,post,late")
        assert(f:HookScript("OnHide", note("no"), 0) == false)
        assert(f:HookScript("OnShow", note("no"), 7) == false)
        f:Hide()
        assert(ran() == "post")
        -- Another frame of the type has the type's handlers as they were.
        assert(shown(CreateFrame("BindType", nil, UIParent)) == "pre,post")
        local plain = CreateFrame("Frame", nil, UIParent)
        assert(plain:HookScript("OnShow", note("no"), 0) == false and plain:GetScript("OnShow") == nil)
    "#,
        )
        .unwrap();
}

/// Each binding runs under the error handler, so a raise in one costs the others nothing.
#[test]
fn an_error_in_one_binding_leaves_the_next() {
    let mut script = extended();
    load(
        &script,
        r#"<Ui>
          <Frame name="RaiseType" intrinsic="true">
            <Scripts>
              <OnShow>error("first")</OnShow>
              <OnShow intrinsicOrder="postcall">table.insert(order, "post")</OnShow>
            </Scripts>
          </Frame>
        </Ui>"#,
    );
    script.take_errors();
    script
        .run(
            r#"
        local f = CreateFrame("RaiseType", nil, UIParent)
        f:SetScript("OnShow", function() table.insert(order, "own"); error("second") end)
        assert(shown(f) == "own,post")
    "#,
        )
        .unwrap();
    let errors = script.take_errors();
    assert_eq!(errors.iter().filter(|e| e.contains("first")).count(), 2);
    assert_eq!(errors.iter().filter(|e| e.contains("second")).count(), 1);
}

/// A type's handlers get the script's arguments, and an `<OnEnter>` of it arms the mouse.
#[test]
fn a_types_handlers_take_arguments_and_arm_the_mouse() {
    let mut script = with_type();
    script
        .run(
            r#"
        ArgMixin = {}
        function ArgMixin:OnUpdate(elapsed) updated = { self, elapsed } end
        function ArgMixin:OnEnter(motion) entered = { self, motion } end
    "#,
        )
        .unwrap();
    load(
        &script,
        r#"<Ui>
          <Frame name="ArgType" mixin="ArgMixin" intrinsic="true">
            <Scripts><OnUpdate method="OnUpdate"/></Scripts>
          </Frame>
          <Frame name="MotionType" mixin="ArgMixin" intrinsic="true">
            <Scripts><OnEnter method="OnEnter"/></Scripts>
          </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        argFrame = CreateFrame("ArgType", nil, UIParent)
        enterFrame = CreateFrame("BindType", nil, UIParent)
        enterFrame:SetWidth(50); enterFrame:SetHeight(50)
        enterFrame:SetPoint("BOTTOMLEFT", UIParent, "BOTTOMLEFT", 100, 100)
        enterFrame:SetScript("OnEnter", note("own enter"))
        assert(enterFrame:IsMouseEnabled() and not argFrame:IsMouseEnabled())
        ran()
    "#,
        )
        .unwrap();
    script.resolve();
    script.mouse_move(120.0, 120.0);
    script.tick(0.25);
    script
        .run(
            r#"
        assert(updated[1] == argFrame and updated[2] == 0.25)
        assert(ran() == "type enter,own enter")
        -- The value a script has beside 1.12's own reaches a type's handler too.
        motionFrame = CreateFrame("MotionType", nil, UIParent)
        motionFrame:SetWidth(50); motionFrame:SetHeight(50)
        motionFrame:SetPoint("BOTTOMLEFT", UIParent, "BOTTOMLEFT", 200, 100)
    "#,
        )
        .unwrap();
    script.resolve();
    script.mouse_move(220.0, 120.0);
    script
        .run("assert(entered[1] == motionFrame and entered[2] == true, tostring(entered[2]))")
        .unwrap();
}

/// A frame is of the type its own tag names, else of the first a template's tag does; the DLL's own
/// types come by the frame's tag alone.
#[test]
fn a_templates_tag_makes_a_frame_of_its_type() {
    let mut script = with_type();
    load(
        &script,
        r#"<Ui>
          <Frame name="OtherType" intrinsic="true">
            <Scripts><OnShow>table.insert(order, "other")</OnShow></Scripts>
          </Frame>
          <BindType name="TypedTemplate" virtual="true"/>
          <OtherType name="OtherTemplate" virtual="true"/>
          <Frame name="OverTemplate" virtual="true" inherits="TypedTemplate"/>
          <Cooldown name="ClockTemplate" virtual="true"/>
        </Ui>"#,
    );
    script
        .run(
            r#"
        assert(shown(CreateFrame("Frame", nil, UIParent, "OverTemplate")) == "pre,post")
        assert(shown(CreateFrame("Frame", nil, UIParent)) == "")
        assert(CreateFrame("Frame", nil, UIParent, "ClockTemplate"):GetObjectType() == "Frame")
        assert(CreateFrame("Cooldown", nil, UIParent, "ClockTemplate"):GetObjectType() == "Cooldown")
    "#,
        )
        .unwrap();
    script.take_warnings();
    script
        .run(r#"both = shown(CreateFrame("BindType", nil, UIParent, "OtherTemplate"))"#)
        .unwrap();
    assert_eq!(script.eval::<String>("return both").unwrap(), "pre,post");
    let warned = script.take_warnings();
    assert!(
        warned
            .iter()
            .any(|w| w.contains("Multiply inherited intrinsic node: OtherType")),
        "{warned:?}"
    );
}

/// What cannot define a type is logged; a second definition of a name is not one.
#[test]
fn a_definition_that_defines_nothing_says_so() {
    let script = with_type();
    let warned = load(
        &script,
        r#"<Ui>
          <Frame name="TakenName" virtual="true"/>
          <Frame intrinsic="true"/>
          <Frame name="HeirType" inherits="TakenName" intrinsic="true"/>
          <Frame name="TakenName" intrinsic="true"/>
          <Button name="BindType" intrinsic="true"/>
          <Frame name="ScrollFrame" intrinsic="true"/>
        </Ui>"#,
    );
    assert_eq!(
        warned,
        [
            "Unnamed intrinsic node",
            "Intrinsic node HeirType cannot inherit from other nodes",
            "Intrinsic object named TakenName already exists as an virtual",
        ]
    );
    script
        .run(
            r#"
        for _, name in ipairs({ "HeirType", "TakenName" }) do
          local made, message = pcall(CreateFrame, name)
          assert(not made and string.find(message, "Unknown frame type '" .. name .. "'", 1, true), message)
        end
        assert(CreateFrame("BindType"):GetObjectType() == "Frame")
        assert(CreateFrame("ScrollFrame"):GetObjectType() == "ScrollFrame")
        assert(_G.HeirType == nil)
    "#,
        )
        .unwrap();
}

/// `inherits` names templates between spaces and commas; a template two of them share loads for
/// each, the first `parent=` up them all counts, and a missing name costs its own part alone.
#[test]
fn an_inherits_list_loads_each_name_in_turn() {
    let script = extended();
    let warned = load(
        &script,
        r#"<Ui>
          <Frame name="ListHolder"/>
          <Frame name="ListBase" virtual="true" parentArray="Rows" alpha="0.9"/>
          <Frame name="ListA" virtual="true" inherits="ListBase"/>
          <Frame name="ListB" virtual="true" inherits="ListBase" parent="ListHolder" alpha="0.5"/>
          <Frame name="ListFrame" inherits=" ListA,NoSuchTemplate ,, ListB"/>
        </Ui>"#,
    );
    assert_eq!(warned, ["Couldn't find inherited node: NoSuchTemplate"]);
    script
        .run(
            r#"
        assert(ListFrame:GetParent() == ListHolder and ListFrame:GetAlpha() < 0.6)
        assert(table.getn(ListHolder.Rows) == 2 and ListHolder.Rows[2] == ListFrame)
        local f = CreateFrame("Frame", nil, nil, "ListA ListB")
        assert(f:GetParent() == ListHolder and table.getn(ListHolder.Rows) == 4)
        assert(CreateFrame("Frame", nil, UIParent, "ListA,ListB"):GetParent() == UIParent)
        local made, message = pcall(CreateFrame, "Frame", "ListUnmade", UIParent, "ListA NoSuchOne")
        assert(not made and string.find(message, "Couldn't find inherited node \"NoSuchOne\"", 1, true), message)
        assert(ListUnmade == nil)
    "#,
        )
        .unwrap();
}

/// The fifth argument is the frame's id before anything of the load runs; a template's `id` is not the
/// frame's (`0x769770` reads the frame's own node).
#[test]
fn create_frames_id_is_there_for_the_on_load() {
    let script = with_type();
    load(
        &script,
        r#"<Ui>
          <Frame name="IdTemplate" virtual="true" id="3">
            <Scripts><OnLoad>loadedID = self:GetID()</OnLoad></Scripts>
          </Frame>
        </Ui>"#,
    );
    script
        .run(
            r#"
        local f = CreateFrame("Frame", nil, UIParent, "IdTemplate", 7)
        assert(loadedID == 7 and f:GetID() == 7, loadedID)
        assert(CreateFrame("Frame", nil, UIParent, "IdTemplate"):GetID() == 0)
        assert(CreateFrame("Button", nil, UIParent, nil, "12"):GetID() == 12)
        assert(CreateFrame("BindType", nil, nil, nil, 4):GetID() == 4)
        assert(CreateFrame("Frame", nil, UIParent, nil, {}):GetID() == 0)
        for _, args in ipairs({ {}, { true }, { "Frame", nil, "UIParent" }, { "Frame", nil, 5 } }) do
          local made, message = pcall(CreateFrame, args[1], args[2], args[3])
          assert(not made and string.find(message,
            'Usage: CreateFrame("frameType" [, "name"] [, parent] [, "template"] [, id])', 1, true), message)
        end
        assert(select('#', C_XMLUtil.GetTemplateInfo("NoSuchTemplate")) == 0)
        assert(C_XMLUtil.GetTemplateInfo("idtemplate").type == "Frame")
    "#,
        )
        .unwrap();
}

/// An actor's template: the chain's mixins and key values, then the named node's keys, model,
/// numbers and scripts, in that order. Its scripts are the actor's own kind: no `inherit=`, and one
/// it lacks or a method that is none passes without a word.
#[test]
fn an_actors_template_loads_its_own_nodes_scripts_last() {
    let mut script = extended();
    script
        .run(
            r#"
        ActorMixin = { HasScript = function() error("the mixin's") end }
        function ActorMixin:Loaded() table.insert(order, "load " .. self.size .. " " .. tostring(self:GetScale())) end
        ActorMixin.SetScript = ActorMixin.HasScript
    "#,
        )
        .unwrap();
    load(
        &script,
        r#"<Ui>
          <Actor name="ActorBase" virtual="true" mixin="ActorMixin" scale="9">
            <KeyValues><KeyValue key="size" value="4" type="number"/></KeyValues>
            <Scripts><OnUpdate>table.insert(order, "base")</OnUpdate></Scripts>
          </Actor>
          <Actor name="ActorTemplate" virtual="true" inherits="ActorBase" parentKey="Hero" parentArray="Cast"
              file="Creature\Horse\Horse.mdx" scale="2.5x" alpha="0.5" desaturation="7">
            <Scripts>
              <OnModelLoading>table.insert(order, "loading")</OnModelLoading>
              <OnLoad method="Loaded"/>
              <OnUpdate inherit="prepend">table.insert(order, "update")</OnUpdate>
              <OnModelCleared method="NoSuchMethod"/>
              <OnClick>table.insert(order, "click")</OnClick>
            </Scripts>
            <Scripts><OnMoveFinished>table.insert(order, "second")</OnMoveFinished></Scripts>
          </Actor>
        </Ui>"#,
    );
    script.take_errors();
    script.take_warnings();
    script
        .run(
            r#"
        local scene = CreateFrame("ModelScene", nil, UIParent)
        scene.Cast = { "first" }
        local actor = scene:CreateActor("Name", "ActorTemplate")
        assert(ran() == "load 4 2.5")
        assert(scene.Hero == actor and scene.Cast[2] == actor)
        assert(actor:GetAlpha() == 0.5 and actor:GetDesaturation() == 1)
        local own = getmetatable(actor).__index
        assert(own.GetScript(actor, "OnUpdate") and not own.GetScript(actor, "OnModelCleared"))
        assert(own.GetScript(actor, "OnMoveFinished") == nil)
    "#,
        )
        .unwrap();
    assert!(script.take_errors().is_empty());
    assert!(script.take_warnings().is_empty());
}
