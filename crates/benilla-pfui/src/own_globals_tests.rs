//! The layer's own view of the globals (`pfui_host::own_globals`): what an addon puts in a
//! function's place reaches the layer only where the DLL looks the function up by name.

use benilla_ui::script::pfui_host::own_globals;
use benilla_ui::script::UiScript;

fn frozen() -> UiScript {
    let script = UiScript::new().unwrap();
    super::install(&script).unwrap();
    own_globals::freeze(script.lua()).unwrap();
    script
}

/// A stock name that answers through the layer's function: with the DLL that is a wrapper like any
/// other, as its C++ never comes back through the name.
#[test]
fn a_wrapper_around_the_layers_own_function_does_not_call_itself() {
    let mut script = frozen();
    script
        .run(
            r#"function GetNumFriends() calls = (calls or 0) + 1; return C_FriendList.GetNumFriends() end
               function tostring() error("not the layer's") end
               function type() error("not the layer's") end"#,
        )
        .unwrap();
    assert_eq!(
        script
            .eval::<(i64, i64)>("return GetNumFriends(), calls")
            .unwrap(),
        (0, 1)
    );
    // `IsFriend` checks its argument's type and walks the list.
    assert!(!script
        .eval::<bool>("return C_FriendList.IsFriend('Somebody')")
        .unwrap());
    assert!(script.take_errors().is_empty());
}

/// Rust's side of the layer reads the same view.
#[test]
fn the_layers_natives_keep_the_stock_getters_too() {
    let mut script = frozen();
    script.run("function UnitMana() return -7 end").unwrap();
    let mana: benilla_ui::mlua::Function = own_globals::get(script.lua(), "UnitMana").unwrap();
    assert_eq!(mana.call::<i64>("player").unwrap(), 0);
    assert_eq!(script.eval::<i64>("return UnitMana()").unwrap(), -7);
}

/// What the layer does not hold as a function stays live: FrameXML's tables and functions, and the
/// layer's own variables written at a call.
#[test]
fn everything_but_the_frozen_functions_is_read_at_the_call() {
    let mut script = frozen();
    script
        .run(
            r#"RAID_CLASS_COLORS = { MAGE = { r = 1 } }
               shown = C_ClassColor.GetClassColor("MAGE")"#,
        )
        .unwrap();
    assert!(script
        .eval::<bool>("return shown == RAID_CLASS_COLORS.MAGE")
        .unwrap());
    // A layer function's environment reads as a C function's: the globals.
    assert!(script
        .eval::<bool>("return getfenv(C_FriendList.GetNumFriends) == getfenv(0)")
        .unwrap());
}

/// `frame/Attributes.cpp` calls the stock verbs by name, so a hook on `TargetUnit` hears a click.
#[test]
fn a_click_attribute_goes_through_the_global_verb() {
    let mut script = frozen();
    script
        .run(
            r#"function TargetUnit(unit) hit = unit end
               button = CreateFrame("Button", nil, UIParent)
               button:SetAttribute("type", "target")
               button:SetAttribute("unit", "player")
               button:Click("LeftButton")"#,
        )
        .unwrap();
    assert_eq!(script.eval::<String>("return hit").unwrap(), "player");
}

/// A function called through the globals is whatever an addon put in its place: the layer's Rust
/// code calls it through [`own_globals`], or keeps the function it finds as it installs. A field of
/// a `C_*` table is read as the DLL's own Lua reads it.
#[test]
fn the_layers_rust_code_calls_no_function_through_the_globals() {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut stack = vec![
        crates.join("benilla-pfui/src"),
        crates.join("benilla-ui/src/script/pfui_host"),
        crates.join("benilla-app/src/pfui"),
    ];
    let mut found = Vec::new();
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if !name.ends_with(".rs") || name.contains("test") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let code = text.split("\n#[cfg(test)]\nmod ").next().unwrap();
            let code: String = code.split_whitespace().collect();
            for ask in [
                "globals().get::<",
                "globals.get::<",
                "=g.get::<",
                "(g.get::<",
            ] {
                for (at, _) in code.match_indices(ask) {
                    let rest = &code[at + ask.len()..];
                    let Some((kind, rest)) = rest.split_once(">(") else {
                        continue;
                    };
                    let Some((asked, rest)) = rest.split_once(')') else {
                        continue;
                    };
                    let called = ["?.call", ".ok()?.call", ".and_then(|"]
                        .iter()
                        .any(|c| rest.starts_with(c));
                    if kind.ends_with("Function") && called {
                        found.push(format!("{name}: {asked}"));
                    }
                }
            }
        }
    }
    assert!(found.is_empty(), "called through the globals: {found:?}");
}
