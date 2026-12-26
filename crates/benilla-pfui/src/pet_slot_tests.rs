//! `pet/ExtendedBar.cpp`: the pet's action slots 11 to 18, filled, dragged, pressed and kept.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use benilla_ui::script::pfui_host::{pet_slots, session, units};
use benilla_ui::script::{
    CursorPayload, PetActionView, PetBookState, PetCall, ScriptCall, SpellSlotView, UiScript,
    UnitGuids,
};

const PET: u64 = 0x77;
const FELHUNTER: u32 = 417;

const ATTACK: u32 = 0x0700_0002;
const FOLLOW: u32 = 0x0700_0001;
/// Two spells, each with autocast allowed, the first with it on.
const CLAW: u32 = 0xC100_0BC2;
const GROWL: u32 = 0x8100_0EC0;

fn token(packed: u32, name: &str) -> PetActionView {
    PetActionView {
        name: Some(format!("PET_ACTION_{name}")),
        texture: Some(format!("PET_{name}_TEXTURE")),
        is_token: true,
        packed,
        ..Default::default()
    }
}

fn listed(packed: u32, name: &str) -> SpellSlotView {
    SpellSlotView {
        spell_id: packed & 0xffff,
        name: name.into(),
        rank: Some("Rank 1".into()),
        texture: Some(format!("Interface\\Icons\\{name}")),
        autocast: Some((packed & 0x8000_0000 != 0, packed & 0x4000_0000 != 0)),
        packed,
        ..Default::default()
    }
}

fn spell(packed: u32, name: &str) -> PetActionView {
    let listed = listed(packed, name);
    PetActionView {
        name: Some(listed.name),
        subtext: listed.rank,
        texture: listed.texture,
        spell_id: Some(listed.spell_id),
        autocast_allowed: true,
        autocast_enabled: packed & 0x4000_0000 != 0,
        packed,
        ..Default::default()
    }
}

/// A warlock with a felhunter, whose bar is Attack, Follow, Claw and Growl.
fn stage() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_unit_guids(&UnitGuids {
        player: 1,
        pet: PET,
        held: [(1, 0), (PET, 0)].into(),
        ..Default::default()
    });
    units::set_creature_ids(script.lua(), [(PET, FELHUNTER)]);
    script.set_pet_book(PetBookState {
        token: Some("DEMON".into()),
        slots: vec![listed(CLAW, "Claw"), listed(GROWL, "Growl")],
    });
    usable(&mut script, true, true);
    script
        .run(
            r#"
        Updates = 0
        local f = CreateFrame("Frame")
        f:RegisterEvent("PET_BAR_UPDATE")
        f:SetScript("OnEvent", function() Updates = Updates + 1 end)
        function Slot(i) return (GetPetActionInfo(i)) or "-" end
        function Slots()
          local out = {}
          for i = 11, 18 do out[i - 10] = Slot(i) end
          return table.concat(out, " ")
        end
    "#,
        )
        .unwrap();
    script
}

fn usable(script: &mut UiScript, actions: bool, pickup: bool) {
    let mut slots = vec![
        token(ATTACK, "ATTACK"),
        token(FOLLOW, "FOLLOW"),
        spell(CLAW, "Claw"),
        spell(GROWL, "Growl"),
    ];
    slots.resize(10, PetActionView::default());
    script.set_pet_actions(true, actions, pickup, slots);
}

fn slots(script: &UiScript) -> String {
    script.eval("return Slots()").unwrap()
}

fn held(script: &UiScript) -> Option<u32> {
    match script.cursor_payload() {
        Some(CursorPayload::PetAction(held)) => Some(held.packed),
        Some(other) => panic!("not a pet action: {other:?}"),
        None => None,
    }
}

#[test]
fn an_action_dropped_on_a_slot_reads_presses_and_toggles_there() {
    let mut script = stage();
    script
        .run(
            r#"
        assert(select('#', GetPetActionInfo(12)) == 7 and GetPetActionInfo(12) == nil)
        assert(C_ActionBar.GetPetActionInfo(12) == nil)
        PickupPetAction(3)
        Updates = 0
        PickupPetAction(12)
        assert(Updates == 1)
        local name, rank, icon, isToken, isActive, allowed, enabled = GetPetActionInfo(12)
        assert(name == "Claw" and rank == "Rank 1" and icon == "Interface\\Icons\\Claw")
        assert(isToken == nil and isActive == nil and allowed == 1 and enabled == 1)
        assert(C_ActionBar.GetPetActionInfo(12) == "Claw")
        local start, duration, enable = GetPetActionCooldown(12)
        assert(start == 0 and duration == 0 and enable == 1)
        assert(GetPetActionCooldown(13) == 0)
        assert(IsPetAttackActive(12) == false)
    "#,
        )
        .unwrap();
    assert_eq!(held(&script), None);
    script.take_script_calls();
    script.take_sounds();

    // The press is the bar's own, by the word; the toggle is the book's, by the spell.
    script.run("CastPetAction(12)").unwrap();
    assert_eq!(script.take_pet_orders(), [CLAW]);
    assert_eq!(script.take_sounds().len(), 1);
    script.run("TogglePetAutocast(12)").unwrap();
    assert_eq!(
        script.take_script_calls(),
        [ScriptCall::Pet(PetCall::SpellAutocast(CLAW & 0xffff))]
    );
    script
        .run("local _, _, _, _, _, allowed, on = GetPetActionInfo(12) assert(allowed == 1 and not on)")
        .unwrap();

    // An empty slot sends nothing and makes no sound.
    script
        .run("CastPetAction(13) TogglePetAutocast(13)")
        .unwrap();
    assert!(script.take_script_calls().is_empty());
    assert!(script.take_sounds().is_empty());

    // Past the eighteenth the functions are 1.12's.
    let error = script.run("PickupPetAction(19)").unwrap_err().to_string();
    assert!(error.contains("Invalid slot in PickupPetAction"), "{error}");
}

/// `Drop`: the bar's rule over the eight alone.
#[test]
fn a_drag_swaps_moves_a_command_and_hands_back_what_has_no_place() {
    let mut script = stage();
    // A command is copied; one already there moves to the first slot free of an action.
    script
        .run("PickupPetAction(1) PickupPetAction(11) PickupPetAction(2) PickupPetAction(11)")
        .unwrap();
    assert_eq!(
        slots(&script),
        "PET_ACTION_FOLLOW PET_ACTION_ATTACK - - - - - -"
    );
    assert_eq!(held(&script), None);
    // Within the eight the same action has one slot: a drag swaps.
    script
        .run("PickupPetAction(12) PickupPetAction(11)")
        .unwrap();
    assert_eq!(
        slots(&script),
        "PET_ACTION_ATTACK PET_ACTION_FOLLOW - - - - - -"
    );
    // A spell gives way to the next and goes to the cursor, with its autocast bits.
    script
        .run("PickupPetAction(4) PickupPetAction(18) PickupPetAction(3) PickupPetAction(18)")
        .unwrap();
    assert_eq!(
        slots(&script),
        "PET_ACTION_ATTACK PET_ACTION_FOLLOW - - - - - Claw"
    );
    assert_eq!(held(&script), Some(GROWL));
    // Picking a spell up empties its slot.
    script.run("ClearCursor() PickupPetAction(18)").unwrap();
    assert_eq!(
        slots(&script),
        "PET_ACTION_ATTACK PET_ACTION_FOLLOW - - - - - -"
    );
    assert_eq!(held(&script), Some(CLAW));

    // With the bar unusable a drop is lost and a pickup leaves the slot as it is.
    script.run("PickupPetAction(18)").unwrap();
    usable(&mut script, false, true);
    script.run("PickupPetAction(18)").unwrap();
    assert_eq!(held(&script), Some(CLAW));
    script.run("PickupPetAction(13)").unwrap();
    assert_eq!(held(&script), None);
    assert_eq!(
        slots(&script),
        "PET_ACTION_ATTACK PET_ACTION_FOLLOW - - - - - Claw"
    );
    // A possessed pet's are not touched at all.
    usable(&mut script, true, false);
    script.run("PickupPetAction(18)").unwrap();
    assert_eq!(held(&script), None);
}

#[test]
fn each_pet_keeps_its_own_slots_in_the_characters_file() {
    static WRITTEN: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());
    fn write(path: &Path, text: &str) {
        let mut written = WRITTEN.lock().unwrap();
        written.push((path.to_path_buf(), text.to_string()));
    }
    let store = session::SessionStore::default();
    let script = stage();
    session::retain(script.lua(), store.clone());
    let file = Some((PathBuf::from("slots.txt"), write as pet_slots::Write));
    pet_slots::open(
        &store,
        file,
        Some("417 13 0x01000EC0\n1860 11 0x07000002\n"),
    );
    assert_eq!(slots(&script), "- - Growl - - - - -");
    script
        .run("PickupPetAction(3) PickupPetAction(11)")
        .unwrap();
    assert_eq!(
        *WRITTEN.lock().unwrap(),
        [(
            PathBuf::from("slots.txt"),
            "# ClassicAPI pet action slots 11-18: <pet creature entry> <slot> <action word>\n\
             417 11 0x01000BC2\n\
             417 13 0x01000EC0\n\
             1860 11 0x07000002\n"
                .to_string()
        )]
    );
    units::set_creature_ids(script.lua(), [(PET, 1860)]);
    assert_eq!(slots(&script), "PET_ACTION_ATTACK - - - - - - -");
    // With no pet in view there are none, and after the logout none are left.
    units::set_creature_ids(script.lua(), []);
    assert_eq!(slots(&script), "- - - - - - - -");
    units::set_creature_ids(script.lua(), [(PET, FELHUNTER)]);
    assert_eq!(slots(&script), "Claw - Growl - - - - -");
    pet_slots::close(&store);
    assert_eq!(slots(&script), "- - - - - - - -");
}
