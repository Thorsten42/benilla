//! ClassicAPI's key-binding commands (`bindings/Bindings.xml`, spliced by `bindings/Inject.cpp`):
//! Set Focus, Target Focus, Interact With Mouseover, Interact With Target and AoE Loot at the tail
//! of the stock file's TARGETING section, Jump or Ascend and Sit, Stand or Descend at MOVEMENT's,
//! so the Key Bindings window lists them there and they take their indices from the same counter as
//! the stock commands. The stock file itself is untouched; the commands join its parsed list before
//! it registers ([`splice`]). Their labels are `BINDING_NAME_*` strings, which ClassicAPI's own
//! addon defines.

use benilla_ui::bindings_xml::{parse, Binding};

/// The sections the commands extend and the commands, each body a Lua chunk as a stock binding's.
const COMMANDS: [(&str, &str); 2] = [("TARGETING", TARGETING), ("MOVEMENT", MOVEMENT)];

const TARGETING: &str = r#"<Bindings>
<Binding name="FOCUSTARGET">FocusUnit("target")</Binding>
<Binding name="TARGETFOCUS">TargetUnit("focus")</Binding>
<Binding name="INTERACTMOUSEOVER">if not C_PlayerInteractionManager.InteractUnit("mouseover", false, false) then C_PlayerInteractionManager.InteractUnit("anyinteract") end</Binding>
<Binding name="INTERACTTARGET">C_PlayerInteractionManager.InteractUnit("anyinteract")</Binding>
<Binding name="AOELOOT">C_Loot.LootAllCorpses()</Binding>
</Bindings>"#;

/// The bodies later clients give JUMP and SITORSTAND, which stay 1.12's.
const MOVEMENT: &str = r#"<Bindings>
<Binding name="JUMPORASCEND" runOnUp="true">if keystate == "down" then JumpOrAscendStart() else AscendStop() end</Binding>
<Binding name="SITSTANDORDESCEND" runOnUp="true">if keystate == "down" then SitStandOrDescendStart() else DescendStop() end</Binding>
</Bindings>"#;

/// `core` with the commands at the tails of their sections: before the next section's first
/// binding, or at the end when theirs is the last; a section the file lacks gets none. A file that
/// names a command already gets it a second time, as the DLL splices it; the loader keeps the
/// first definition of a name (`0x4b70f1`).
pub fn splice(mut core: Vec<Binding>) -> Vec<Binding> {
    for (section, commands) in COMMANDS {
        let commands = parse(commands).expect("the layer's own commands parse");
        let Some(start) = core
            .iter()
            .position(|b| b.header.as_deref() == Some(section))
        else {
            continue;
        };
        let at = core[start + 1..]
            .iter()
            .position(|b| b.header.is_some())
            .map_or(core.len(), |offset| start + 1 + offset);
        core.splice(at..at, commands);
    }
    core
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(bindings: &[Binding]) -> Vec<&str> {
        bindings.iter().map(|b| b.name.as_str()).collect()
    }

    /// The commands land after their section's last binding and before the next section; with
    /// theirs last, at the end; with no such section, nowhere.
    #[test]
    fn the_commands_join_their_sections() {
        let core = parse(
            r#"<Bindings>
            <Binding name="MOVEFORWARD" header="MOVEMENT">x()</Binding>
            <Binding name="TARGETNEARESTENEMY" header="TARGETING">x()</Binding>
            <Binding name="TARGETSELF">x()</Binding>
            <Binding name="ACTIONBUTTON1" header="ACTIONBAR">x()</Binding>
            </Bindings>"#,
        )
        .unwrap();
        assert_eq!(
            names(&splice(core)),
            [
                "MOVEFORWARD",
                "JUMPORASCEND",
                "SITSTANDORDESCEND",
                "TARGETNEARESTENEMY",
                "TARGETSELF",
                "FOCUSTARGET",
                "TARGETFOCUS",
                "INTERACTMOUSEOVER",
                "INTERACTTARGET",
                "AOELOOT",
                "ACTIONBUTTON1",
            ]
        );
        let last = parse(
            r#"<Bindings><Binding name="TARGETSELF" header="TARGETING">x()</Binding></Bindings>"#,
        )
        .unwrap();
        assert_eq!(names(&splice(last)).last(), Some(&"AOELOOT"));
        let none = parse(r#"<Bindings><Binding name="JUMP">x()</Binding></Bindings>"#).unwrap();
        assert_eq!(names(&splice(none)), ["JUMP"]);
        let spliced = splice(
            parse(r#"<Bindings><Binding name="TARGETSELF" header="TARGETING">x()</Binding></Bindings>"#)
                .unwrap(),
        );
        assert_eq!(
            splice(spliced.clone()).len(),
            spliced.len() + 5,
            "a file that names the commands gets them again"
        );
        // The loader keeps each name's first definition, so the window lists the commands once.
        let rows = |bindings: &[Binding]| {
            let script = benilla_ui::script::UiScript::new().unwrap();
            script.register_bindings(bindings);
            script.eval::<i64>("return GetNumBindings()").unwrap()
        };
        assert_eq!(rows(&splice(spliced.clone())), rows(&spliced));
    }
}
