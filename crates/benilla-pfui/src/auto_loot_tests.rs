//! `loot/AutoLoot.cpp`: what a loot auto-loots by. The setting or a script's value in its place,
//! turned around by the bound modifier, and a cast that opens the window itself.

use benilla_ui::script::pfui_host::auto_loot::CastLoot;
use benilla_ui::script::pfui_host::modifier_keys;
use benilla_ui::script::UiScript;

const LSHIFT: usize = 0;
const LCTRL: usize = 2;

/// `Spell.dbc` effects: Pick Pocket, Skinning, Disenchant, Remove Insignia, and none of them.
const PICK_POCKET: u32 = 71;
const SKINNING: u32 = 95;
const DISENCHANT: u32 = 99;
const REMOVE_INSIGNIA: u32 = 116;
const SCHOOL_DAMAGE: u32 = 2;

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script
}

fn hold(script: &mut UiScript, side: usize, down: bool) {
    let held = |key: usize| down && side / 2 == key;
    script.set_modifiers(held(0), held(1), held(2));
    modifier_keys::record(script.lua(), side, down);
}

/// What a loot made now auto-loots with `autoLootDefault` off and on.
fn auto_loots(script: &mut UiScript) -> (Option<bool>, Option<bool>) {
    (script.auto_loots(false), script.auto_loots(true))
}

/// The bound modifier turns the setting around, 1.12's Shift until it is bound anew.
#[test]
fn the_bound_modifier_turns_the_setting_around() {
    let mut script = extended();
    const AS_SET: (Option<bool>, Option<bool>) = (Some(false), Some(true));
    const TURNED: (Option<bool>, Option<bool>) = (Some(true), Some(false));
    assert_eq!(auto_loots(&mut script), AS_SET);
    hold(&mut script, LSHIFT, true);
    assert_eq!(auto_loots(&mut script), TURNED);
    script
        .run(r#"SetModifiedClick("AUTOLOOTTOGGLE", "CTRL")"#)
        .unwrap();
    assert_eq!(auto_loots(&mut script), AS_SET, "Shift does nothing now");
    hold(&mut script, LSHIFT, false);
    hold(&mut script, LCTRL, true);
    assert_eq!(auto_loots(&mut script), TURNED);
    assert_eq!(script.shows_auto_loot(false), Some(true), "the cursor");
    // Without the layer 1.12's own rule stands.
    let mut stock = UiScript::new().unwrap();
    assert_eq!(auto_loots(&mut stock), (None, None));
    assert_eq!(stock.cast_auto_loots(CastLoot::PickPocket, true), None);
}

/// `SetUseAutoLootToggle`'s value stands in the setting's place from then on.
#[test]
fn a_scripts_value_stands_for_the_setting() {
    let mut script = extended();
    script.run("C_AutoLoot.SetUseAutoLootToggle(true)").unwrap();
    assert_eq!(auto_loots(&mut script), (Some(true), Some(true)));
    hold(&mut script, LSHIFT, true);
    assert_eq!(auto_loots(&mut script), (Some(false), Some(false)));
    hold(&mut script, LSHIFT, false);
    script
        .run("C_AutoLoot.SetUseAutoLootToggle(false)")
        .unwrap();
    assert_eq!(auto_loots(&mut script), (Some(false), Some(false)));
    script
        .run(
            r#"
        local ok, err = pcall(C_AutoLoot.SetUseAutoLootToggle)
        assert(not ok and string.find(err,
            "Usage: C_AutoLoot.SetUseAutoLootToggle%(useAutoLootToggle%)"), err)
        "#,
        )
        .unwrap();
}

/// A window a cast opens has no click to read: the setting decides at the cast, the modifier turns
/// a Disenchant alone off, and a skin whose right-click has decided keeps that.
#[test]
fn a_cast_decides_for_the_window_it_opens() {
    assert_eq!(CastLoot::of(&[SCHOOL_DAMAGE, 0, 0]), None);
    assert_eq!(CastLoot::of(&[0, PICK_POCKET]), Some(CastLoot::PickPocket));
    assert_eq!(CastLoot::of(&[DISENCHANT]), Some(CastLoot::Disenchant));
    for effect in [SKINNING, REMOVE_INSIGNIA] {
        assert_eq!(CastLoot::of(&[effect]), Some(CastLoot::Skinning));
    }

    let mut script = extended();
    for cast in [
        CastLoot::Skinning,
        CastLoot::PickPocket,
        CastLoot::Disenchant,
    ] {
        for setting in [true, false] {
            assert_eq!(script.cast_auto_loots(cast, setting), Some(setting));
        }
    }
    hold(&mut script, LSHIFT, true);
    assert_eq!(
        script.cast_auto_loots(CastLoot::PickPocket, true),
        Some(true)
    );
    assert_eq!(
        script.cast_auto_loots(CastLoot::Disenchant, true),
        Some(false)
    );
    assert_eq!(
        script.cast_auto_loots(CastLoot::Disenchant, false),
        Some(false),
        "off, never on"
    );
    hold(&mut script, LSHIFT, false);

    // The right-click's own decision holds for one cast.
    script.skin_decided();
    assert_eq!(script.cast_auto_loots(CastLoot::Skinning, true), None);
    assert_eq!(script.cast_auto_loots(CastLoot::Skinning, true), Some(true));
    // Another interaction in between ends it.
    script.skin_decided();
    script.auto_loots(false);
    assert_eq!(script.cast_auto_loots(CastLoot::Skinning, true), Some(true));
}
