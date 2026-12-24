//! The layer's functions read a yes or no argument as the engine does (`0x6f1c10`, ClassicAPI's
//! `ToFlag`): no argument is the function's default, a nil that is given false, and 0, "0", "off"
//! and the like are false too, where Lua itself counts them true.

use benilla_ui::script::UiScript;

const NO: &str = "{ false, 0, 0.5, '0', 'off', 'no', 'Disabled' }";
const YES: &str = "{ true, 1, -2, '1', 'on', 'yes', 'Enabled' }";

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    let bindings = r#"<Bindings><Binding name="JUMP">x()</Binding></Bindings>"#;
    script.register_bindings(&benilla_ui::bindings_xml::parse(bindings).unwrap());
    script
}

/// `read(value)` runs the call under test with an argument; `none()` with none.
fn reads(setup: &str, default: bool) {
    let script = extended();
    script
        .run(&format!(
            "{setup}
             for _, value in ipairs({NO}) do
               assert(not read(value), 'yes for ' .. tostring(value))
             end
             for _, value in ipairs({YES}) do
               assert(read(value), 'no for ' .. tostring(value))
             end
             assert(not read(nil), 'yes for a nil')
             assert((none() and true or false) == {default}, 'the default')
             assert((read({{}}) and true or false) == {default}, 'a table is the default')
             assert((read('maybe') and true or false) == {default}, 'an unknown word is the default')"
        ))
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

#[test]
fn a_duration_text_binding_is_switched_by_a_flag() {
    reads(
        "local binding = C_DurationUtil.CreateDurationTextBinding()
         function read(value) binding:SetEnabled(value) return binding:IsEnabled() end
         function none() binding:SetEnabled() return binding:IsEnabled() end",
        false,
    );
}

#[test]
fn an_animation_groups_throttle_is_switched_by_a_flag() {
    reads(
        "local group = CreateFrame('Frame'):CreateAnimationGroup()
         local get = group.GetIgnoreFramerateThrottle
         function read(value) group:SetIgnoreFramerateThrottle(value) return get(group) end
         function none() group:SetIgnoreFramerateThrottle() return get(group) end",
        false,
    );
}

#[test]
fn a_binding_lookup_sees_the_overrides_by_a_flag() {
    reads(
        "SetOverrideBinding(CreateFrame('Frame'), false, '1', 'JUMP')
         function read(value) return GetBindingAction('1', value) == 'JUMP' end
         function none() return GetBindingAction('1') == 'JUMP' end
         assert(GetBindingAction(1, true) == 'JUMP', 'a key given as a number')",
        false,
    );
}

/// The higher list wins: an override given with a priority stays ahead of a later one without.
#[test]
fn an_overrides_priority_is_a_flag() {
    reads(
        "local first, second = CreateFrame('Frame'), CreateFrame('Frame')
         local function wins()
           SetOverrideBinding(second, false, 'T', 'CLICK Other:LeftButton')
           local command = GetBindingAction('T', true)
           ClearOverrideBindings(first); ClearOverrideBindings(second)
           return command == 'JUMP'
         end
         function read(value) SetOverrideBinding(first, value, 'T', 'JUMP') return wins() end
         function none() return false end",
        false,
    );
}

/// An XML attribute's text goes by the same words.
#[test]
fn an_atlas_takes_its_size_by_a_flag() {
    let script = extended();
    script
        .run("C_Texture.RegisterAtlas('gem', 'Interface/Gem', 20, 10)")
        .unwrap();
    for (attribute, expected) in [
        ("", false),
        ("useAtlasSize=\"true\"", true),
        ("useAtlasSize=\"1\"", true),
        ("useAtlasSize=\"on\"", true),
        ("useAtlasSize=\"false\"", false),
        ("useAtlasSize=\"off\"", false),
    ] {
        // The size an atlas gives shows in the texture's own; one without keeps the one it has.
        // A new frame takes no global that is set.
        script.run("Holder = nil").unwrap();
        let doc = benilla_ui::framexml::parse(&format!(
            r#"<Ui><Frame name="Holder"><Layers><Layer>
               <Texture parentKey="Icon" atlas="gem" {attribute}>
                 <Size><AbsDimension x="3" y="3"/></Size>
               </Texture>
               </Layer></Layers></Frame></Ui>"#
        ))
        .expect("parses");
        let report = benilla_ui::loader::load(&script, &doc, &|_| None);
        assert!(report.errors.is_empty(), "load: {:?}", report.errors);
        let width: f32 = script.eval("return Holder.Icon:GetWidth()").unwrap();
        let expected = if expected { 20.0 } else { 3.0 };
        assert!((width - expected).abs() < 0.01, "{attribute}: {width}");
    }
}
