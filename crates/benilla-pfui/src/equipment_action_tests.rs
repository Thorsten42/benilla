//! `equipmentset/Action.cpp`: a set placed, picked up and used on the action bar, what each does
//! with whatever else the cursor holds, and the events a slot raises.

use benilla_ui::script::pfui_host::items::{set_instances, Instance};
use benilla_ui::script::{
    ActionSlot, ContainerMove, ContainerSlot, ContainerState, ItemCall, ItemTemplateView,
    SpellBookState, SpellSlotView, UiScript, UnitState, EQUIPMENT_BAG,
};

/// Fireball (133) in slot 1 and in the book, ten silver in the purse, the sets `First` (1) and
/// `Second` (2), and a log of the cursor's, the bar's and the sets' events, each with what slot 5
/// and the cursor hold as it runs.
fn stage() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_realm_name("Realm");
    script.set_unit(
        "player",
        Some(UnitState {
            exists: true,
            name: Some("Test".into()),
            ..Default::default()
        }),
    );
    script.set_money(1000);
    script.set_spellbook(SpellBookState {
        slots: vec![SpellSlotView {
            spell_id: 133,
            name: "Fireball".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    for slot in [1, 5] {
        script.set_action(
            slot,
            Some(ActionSlot {
                action: 133,
                kind: 0,
                ..Default::default()
            }),
        );
    }
    script
        .run(
            r#"
        First = C_EquipmentSet.CreateEquipmentSet("First", "INV_Shirt_01")
        Second = C_EquipmentSet.CreateEquipmentSet("Second", "INV_Shirt_02")
        Log = {}
        local spy = CreateFrame("Frame")
        for _, event in ipairs({ "ACTIONBAR_SLOT_CHANGED", "ACTIONBAR_SHOWGRID",
          "ACTIONBAR_HIDEGRID", "CURSOR_UPDATE", "EQUIPMENT_SETS_CHANGED",
          "WEAR_EQUIPMENT_SET" }) do
          spy:RegisterEvent(event)
        end
        spy:SetScript("OnEvent", function()
          local kind, what = GetActionInfo(5)
          table.insert(Log, string.gsub(event, "^ACTIONBAR_", "") .. " " .. tostring(arg1)
            .. " slot=" .. tostring(what) .. " cursor=" .. tostring((GetCursorInfo())))
        end)
        function Took()
          local log = table.concat(Log, "; ")
          Log = {}
          return log
        end
        function Held() local kind, what = GetCursorInfo() return tostring(kind) .. " " .. tostring(what) end
        function Hold(set) C_EquipmentSet.PickupEquipmentSet(set) end
    "#,
        )
        .unwrap();
    script
}

fn text(script: &UiScript, code: &str) -> String {
    script.eval::<String>(code).unwrap()
}

/// `Pickup` is the macro setter's: the clear's CURSOR_UPDATE, then the grid and nothing after it.
/// `CursorClear_h` leaves the engine's own tail: the grid hides, then CURSOR_UPDATE.
#[test]
fn a_set_on_the_cursor_shows_the_grid_as_a_macro_does() {
    let script = stage();
    script.run("Took(); Hold(First)").unwrap();
    assert_eq!(
        text(&script, "return Took()"),
        "CURSOR_UPDATE nil slot=133 cursor=nil; SHOWGRID nil slot=133 cursor=equipmentset"
    );
    assert_eq!(text(&script, "return Held()"), "equipmentset First");
    script.run("ClearCursor()").unwrap();
    assert_eq!(
        text(&script, "return Took()"),
        "HIDEGRID nil slot=133 cursor=nil; CURSOR_UPDATE nil slot=133 cursor=nil"
    );
}

/// `C_Item.EquipItemByName(item, dstSlot)` swaps with the slot as named (`item/Swap.cpp`), whether
/// or not the item fits it; an unbound bind-on-equip item asks first, one whose record is on its
/// way waits, and what the cursor held is back in its bag before any of them.
#[test]
fn an_item_is_swapped_into_the_slot_named() {
    let mut script = stage();
    let item = |item_id: u32, guid: u64, name: &str| ContainerSlot {
        item_id,
        guid,
        count: 1,
        link: Some(format!("|cffffffff|Hitem:{item_id}:0:0:0|h[{name}]|h|r")),
        ..Default::default()
    };
    script.set_container(
        0,
        Some(ContainerState {
            num_slots: 16,
            slots: [
                (1, item(871, 0x11, "Flurry Axe")),
                (2, item(872, 0x12, "Rockslicer")),
                (3, item(873, 0x13, "Unknown Blade")),
            ]
            .into(),
            ..Default::default()
        }),
    );
    let held = |slot: u32, item_id: u32, guid: u64| {
        let instance = Instance {
            guid,
            item_id,
            count: 1,
            uses: 0,
            bound: false,
            name: None,
        };
        ((0, slot), instance)
    };
    set_instances(
        script.lua(),
        [held(1, 871, 0x11), held(2, 872, 0x12), held(3, 873, 0x13)],
    );
    for (id, bonding, item_set) in [(871, 0, 0), (872, 2, 41)] {
        script.set_item_template(
            id,
            ItemTemplateView {
                bonding,
                item_set,
                ..Default::default()
            },
        );
    }
    let to = |src_slot: u32, dst_slot: u32| ContainerMove {
        src_bag: 0,
        src_slot,
        dst_bag: EQUIPMENT_BAG,
        dst_slot,
        count: None,
    };
    let mut equip = |args: &str| -> (Vec<ItemCall>, bool) {
        script
            .run(&format!(
                "PickupContainerItem(0, 1) C_Item.EquipItemByName({args})"
            ))
            .unwrap();
        (script.take_item_calls(), script.cursor_item().is_some())
    };
    assert_eq!(
        equip("871, 17"),
        (vec![ItemCall::Move(to(1, 17))], false),
        "the off hand it does not fit too: the server answers"
    );
    assert_eq!(
        equip("'flurry axe', 16.9"),
        (vec![ItemCall::Move(to(1, 16))], false)
    );
    assert_eq!(
        equip("872, 16"),
        (vec![ItemCall::SwapAsk(to(2, 16))], false)
    );
    assert_eq!(
        equip("{ bagID = 0, slotIndex = 3 }, '16'"),
        (
            vec![ItemCall::SwapWait {
                mv: to(3, 16),
                entry: 873
            }],
            false
        )
    );
    assert_eq!(equip("871, 20"), (Vec::new(), false), "a slot that is none");
    assert_eq!(equip("999, 16"), (Vec::new(), false), "an item not carried");
    // The set an item belongs to (`item/Set.cpp`): nothing for one of no set, nor before its
    // record is here.
    script
        .run(
            r#"
        assert(C_Item.GetItemSetID({ bagID = 0, slotIndex = 2 }) == 41)
        assert(C_Item.GetItemSetIDByID(872) == 41 and C_Item.GetItemSetIDByID("item:872") == 41)
        assert(select('#', C_Item.GetItemSetIDByID(871)) == 0)
        assert(select('#', C_Item.GetItemSetIDByID(873)) == 0)
    "#,
        )
        .unwrap();
}

/// The clear a set's pickup starts with lets go of the item the cursor held, as every setter's but
/// the item's own does.
#[test]
fn a_set_taken_over_a_held_item_unlocks_the_item() {
    let mut script = stage();
    let item = ContainerSlot {
        item_id: 2589,
        count: 1,
        guid: 77,
        ..Default::default()
    };
    script.set_container(
        0,
        Some(ContainerState {
            num_slots: 16,
            slots: [(1, item)].into(),
            ..Default::default()
        }),
    );
    script
        .run(
            r#"
        function locked() return (select(3, GetContainerItemInfo(0, 1))) end
        PickupContainerItem(0, 1)
        assert(locked() and CursorHasItem())
        Hold(First)
        assert(not locked() and Held() == "equipmentset First")
    "#,
        )
        .unwrap();
}

/// `PlaceSet`: the cursor is cleared, what the slot held is picked up as itself (a spell, not a
/// bar action), the slot is emptied with its event, then the set stands in it with another. The
/// server is told the slot is empty.
#[test]
fn a_set_placed_over_a_spell_hands_the_spell_to_the_cursor() {
    let mut script = stage();
    script.run("Hold(First); Took()").unwrap();
    script
        .run("Answers = select('#', PlaceAction(5)) + select('#', PickupAction(120))")
        .unwrap();
    assert_eq!(
        text(&script, "return Took()"),
        [
            "HIDEGRID nil slot=133 cursor=nil",
            "CURSOR_UPDATE nil slot=133 cursor=nil",
            "CURSOR_UPDATE nil slot=133 cursor=nil",
            "SHOWGRID nil slot=133 cursor=spell",
            "SLOT_CHANGED 5 slot=nil cursor=spell",
            "SLOT_CHANGED 5 slot=First cursor=spell",
            // `PickupAction(120)` with a spell held places it, as the engine's does.
            "HIDEGRID nil slot=First cursor=nil",
            "CURSOR_UPDATE nil slot=First cursor=nil",
            "SLOT_CHANGED 120 slot=First cursor=nil",
        ]
        .join("; ")
    );
    assert_eq!(script.eval::<i64>("return Answers").unwrap(), 0);
    assert_eq!(
        text(
            &script,
            "local kind, id = GetActionInfo(120) return kind .. id"
        ),
        "spell133"
    );
    assert_eq!(script.take_action_sets(), [(5, 0), (120, 133)]);
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// `PlaceSet` over the same set, and with a set deleted while it was held: the cursor is cleared
/// and the slot stays as it is.
#[test]
fn a_set_placed_on_its_own_slot_only_leaves_the_cursor() {
    let script = stage();
    script
        .run("Hold(First); PlaceAction(6); Hold(First); Took(); PlaceAction(6)")
        .unwrap();
    assert_eq!(
        text(
            &script,
            "return Took() .. ' | ' .. Held() .. ' | ' .. GetActionText(6)"
        ),
        "HIDEGRID nil slot=133 cursor=nil; CURSOR_UPDATE nil slot=133 cursor=nil | nil nil | First"
    );
    script
        .run("Hold(Second); C_EquipmentSet.DeleteEquipmentSet(Second); PlaceAction(6)")
        .unwrap();
    assert_eq!(
        text(&script, "return Held() .. ' | ' .. GetActionText(6)"),
        "nil nil | First"
    );
}

/// `Place_h`: the engine writes a spell over a set with its one event, then the set goes to the
/// cursor. Two sets trade places the same way.
#[test]
fn whatever_takes_a_sets_slot_hands_the_set_to_the_cursor() {
    let script = stage();
    script
        .run("Hold(First); PlaceAction(6); PickupSpell(1, 'spell'); Took(); PlaceAction(6)")
        .unwrap();
    assert_eq!(
        text(&script, "return Took()"),
        [
            "HIDEGRID nil slot=133 cursor=nil",
            "CURSOR_UPDATE nil slot=133 cursor=nil",
            "SLOT_CHANGED 6 slot=133 cursor=nil",
            "CURSOR_UPDATE nil slot=133 cursor=nil",
            "SHOWGRID nil slot=133 cursor=equipmentset",
        ]
        .join("; ")
    );
    script
        .run("PlaceAction(7); Hold(Second); PlaceAction(7)")
        .unwrap();
    assert_eq!(
        text(&script, "return Held() .. ' | ' .. GetActionText(7)"),
        "equipmentset First | Second"
    );
}

/// `EngineWouldPlace`: coins on the cursor place nothing, so the set under the pointer is picked
/// up or used as if the cursor were empty.
#[test]
fn coins_on_the_cursor_keep_no_set_from_being_picked_up_or_used() {
    let script = stage();
    script
        .run("Hold(First); PlaceAction(5); ClearCursor(); PickupPlayerMoney(10); Took()")
        .unwrap();
    script.run("UseAction(5, 1)").unwrap();
    assert_eq!(
        text(&script, "return Took() .. ' | ' .. Held()"),
        "WEAR_EQUIPMENT_SET 1 slot=First cursor=money | money 10"
    );
    script.run("PickupAction(5)").unwrap();
    assert_eq!(
        text(&script, "return Held() .. ' | ' .. tostring(HasAction(5))"),
        "equipmentset First | nil"
    );
}

/// `UseAction_h`: the cursor counts only with the flag on, and the flag is the engine's loose
/// one: left out, nil, 0 and "0" are off.
#[test]
fn a_use_places_the_held_set_only_with_the_flag() {
    let script = stage();
    script
        .run(
            r#"
        Hold(First); PlaceAction(6); Hold(Second); Took()
        UseAction(6); UseAction(6, nil); UseAction(6, 0); UseAction(6, "0"); UseAction(6, false)
    "#,
        )
        .unwrap();
    assert_eq!(
        text(&script, "return Took()"),
        ["WEAR_EQUIPMENT_SET 1 slot=133 cursor=equipmentset"; 5].join("; ")
    );
    script.run("UseAction(6, 1)").unwrap();
    assert_eq!(
        text(&script, "return GetActionText(6) .. ' | ' .. Held()"),
        "Second | equipmentset First"
    );
    script.run("Took(); UseAction(8, true)").unwrap();
    assert_eq!(
        text(&script, "return GetActionText(8) .. ' | ' .. Held()"),
        "First | nil nil"
    );
}

/// The slot is a number or a string that reads as one, truncated; anything else is the engine's
/// usage error, and a slot past the bar's 120 does nothing.
#[test]
fn a_slot_argument_is_read_as_the_engine_reads_it() {
    let script = stage();
    script
        .run(
            r#"
        Hold(First); PlaceAction("6.9")
        assert(GetActionText(6) == "First" and GetActionText("6") == "First")
        assert(GetActionText(6.5) == "First" and HasAction(6.5) == 1)
        Hold(Second); PlaceAction(0); PlaceAction(121); PickupAction(-1)
        assert(Held() == "equipmentset Second")
        for _, verb in ipairs({ "PlaceAction", "PickupAction", "UseAction" }) do
          local ok, message = pcall(_G[verb], {})
          assert(not ok and string.find(message, "Usage: " .. verb .. "(slot", 1, true), message)
        end
        assert(Held() == "equipmentset Second")
        local ok, message = pcall(C_EquipmentSet.PickupEquipmentSet)
        assert(not ok and message == "Usage: C_EquipmentSet.PickupEquipmentSet(setID)", message)
        C_EquipmentSet.PickupEquipmentSet(0.5); C_EquipmentSet.PickupEquipmentSet(99)
        assert(Held() == "equipmentset Second")
        C_EquipmentSet.PickupEquipmentSet("1.5")
        assert(Held() == "equipmentset First")
    "#,
        )
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// `Repaint` and `ClearButtons`: the sets' own event first, then one for each slot of the set that
/// changed; ignoring a slot redraws none. A deleted set's slot still reads as filled in the first.
#[test]
fn a_changed_set_redraws_its_own_buttons_alone() {
    let script = stage();
    script
        .run(
            r#"
        Hold(First); PlaceAction(6); Hold(First); PlaceAction(9); Hold(Second); PlaceAction(7)
        Took()
        C_EquipmentSet.SaveEquipmentSet(First, "INV_Shirt_03")
    "#,
        )
        .unwrap();
    let changed = |slots: &[u32]| {
        let mut log = vec!["EQUIPMENT_SETS_CHANGED nil slot=133 cursor=nil".to_string()];
        log.extend(
            slots
                .iter()
                .map(|slot| format!("SLOT_CHANGED {slot} slot=133 cursor=nil")),
        );
        log.join("; ")
    };
    assert_eq!(text(&script, "return Took()"), changed(&[6, 9]));
    script
        .run("C_EquipmentSet.ModifyEquipmentSet(Second, 'Renamed')")
        .unwrap();
    assert_eq!(text(&script, "return Took()"), changed(&[7]));
    script
        .run("C_EquipmentSet.IgnoreSlotForSave(3); C_EquipmentSet.ClearIgnoredSlotsForSave()")
        .unwrap();
    assert_eq!(
        text(&script, "return Took()"),
        format!("{0}; {0}", changed(&[]))
    );
    script
        .run(
            r#"
        local watch = CreateFrame("Frame")
        watch:RegisterEvent("EQUIPMENT_SETS_CHANGED")
        watch:SetScript("OnEvent", function()
          Seen = tostring(HasAction(6)) .. tostring((GetActionInfo(6))) .. tostring(GetActionTexture(6))
        end)
        C_EquipmentSet.DeleteEquipmentSet(First)
        assert(Seen == "1nilnil", Seen)
        assert(not HasAction(6) and not HasAction(9) and HasAction(7))
    "#,
        )
        .unwrap();
    assert_eq!(text(&script, "return Took()"), changed(&[6, 9]));
}

/// `ShowEquipmentSet`: the tooltip of a set's slot asks to be drawn again while the pointer rests.
#[test]
fn a_sets_tooltip_asks_for_a_refresh() {
    let script = stage();
    super::tests::load_tooltip_template(&script);
    script
        .run(
            r#"
        Hold(First); PlaceAction(6)
        local tip = CreateFrame("GameTooltip", "SetActionTip", nil, "TestTooltipTemplate")
        tip:SetOwner(CreateFrame("Frame"), "ANCHOR_NONE")
        assert(tip:SetAction(6) == 1 and SetActionTipTextLeft1:GetText() == "First")
    "#,
        )
        .unwrap();
}
