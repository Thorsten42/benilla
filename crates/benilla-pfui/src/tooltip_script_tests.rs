//! The tooltip scripts `OnTooltipSetItem`, `OnTooltipSetSpell`, `OnTooltipSetUnit` and
//! `OnTooltipSetGameObject` (ClassicAPI's `tooltip/SetEvents.cpp`), and the equipment sets named
//! under an item object (`equipmentset/Tooltip.cpp`).

use benilla_ui::script::live::LiveAsk;
use benilla_ui::script::pfui_host::items;
use benilla_ui::script::{
    CallHost, CallTail, ContainerSlot, ContainerState, InvSlotView, InventorySlots,
    ItemTemplateView, ObjectPlate, ObjectPlateQuery, ScriptCall, SpellTooltipView, UiScript,
    UnitGuids, UnitState, EQUIPMENT_BAG,
};
use std::collections::HashMap;

const SHIRT: u64 = 0x4000_0000_0000_0026;
const HAT: u64 = 0x4000_0000_0000_007B;
const WOLF: u64 = 0xF130_0000_4500_0105;
const HERB: u64 = 0xF110_0000_0B5A_0001;

/// A world whose one game object is the herb.
struct Herbs;

impl CallHost for Herbs {
    fn apply(&mut self, _: &mut UiScript, _: ScriptCall) -> Option<CallTail> {
        None
    }

    fn read_live(&mut self, ask: &mut LiveAsk<'_>) -> bool {
        ask.answer(|q: &ObjectPlateQuery| {
            Some((q.0 == HERB).then(|| ObjectPlate {
                name: "Peacebloom".into(),
                lines: Vec::new(),
            }))
        })
    }
}

/// A shirt in the first bag slot, a hat on the head, a wolf under the mouse, and a `GameTooltip`
/// and an `Other` tooltip whose scripts write into `Log`.
fn fixture() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    super::tests::load_tooltip_template(&script);
    script.set_realm_name("Realm");
    script.set_unit_guids(&UnitGuids {
        player: 1,
        target: WOLF,
        held: HashMap::from([(1, 0), (WOLF, 0)]),
        ..Default::default()
    });
    script.set_unit(
        "player",
        Some(UnitState {
            exists: true,
            name: Some("Test".into()),
            ..Default::default()
        }),
    );
    for (id, name, inventory_type) in [(38, "Shirt", 4), (123, "Lucky Hat", 1)] {
        script.set_item_template(
            id,
            ItemTemplateView {
                name: name.into(),
                class: 4,
                quality: 1,
                inventory_type,
                ..Default::default()
            },
        );
    }
    script.set_container(
        0,
        Some(ContainerState {
            num_slots: 2,
            slots: HashMap::from([(
                1,
                ContainerSlot {
                    item_id: 38,
                    guid: SHIRT,
                    link: Some("|cffffffff|Hitem:38:0:0:0|h[Shirt]|h|r".into()),
                    count: 1,
                    ..Default::default()
                },
            )]),
            ..Default::default()
        }),
    );
    let mut worn: InventorySlots = Default::default();
    worn[1] = Some(InvSlotView {
        item_id: 123,
        guid: HAT,
        name: Some("Lucky Hat".into()),
        quality: 1,
        ..Default::default()
    });
    script.set_inventory_slots(worn);
    script.set_spell_tooltip(
        133,
        SpellTooltipView {
            name: "Fireball".into(),
            ..Default::default()
        },
    );
    script
        .run(
            r#"
      CURRENTLY_EQUIPPED = "Currently Equipped"
      UIParent = CreateFrame("Frame", "UIParent")
      Log = {}
      for _, name in ipairs({ "GameTooltip", "Other" }) do
        local tip = CreateFrame("GameTooltip", name, UIParent, "TestTooltipTemplate")
        for _, kind in ipairs({ "Item", "Spell", "Unit", "GameObject" }) do
          tip:SetScript("OnTooltipSet" .. kind, function()
            local line = this:GetName() .. " " .. kind
            if kind == "Item" then line = line .. " " .. tostring(arg1) end
            table.insert(Log, line)
          end)
        end
      end
      function own(tip) tip:SetOwner(UIParent, "ANCHOR_NONE") end
      function log()
        local s = table.concat(Log, ", ")
        Log = {}
        return s
      end
      own(GameTooltip) own(Other)
    "#,
        )
        .unwrap();
    script
}

fn log(script: &UiScript) -> String {
    script.eval::<String>("return log()").unwrap()
}

/// Every setter's build ends in the script of what it drew, an item's with the GUID of its object:
/// a bag or worn item has one, a link none. An empty slot draws nothing and runs nothing.
#[test]
fn a_setters_build_runs_the_script_of_what_it_drew() {
    let mut script = fixture();
    script.set_unit("target", Some(wolf()));
    for (call, ran) in [
        (
            "GameTooltip:SetBagItem(0, 1)",
            format!("GameTooltip Item 0x{SHIRT:016X}"),
        ),
        ("GameTooltip:SetBagItem(0, 2)", String::new()),
        (
            "Other:SetInventoryItem('player', 1)",
            format!("Other Item 0x{HAT:016X}"),
        ),
        (
            "GameTooltip:SetHyperlink('item:38:0:0:0')",
            "GameTooltip Item nil".into(),
        ),
        ("Other:SetSpellByID(133)", "Other Spell".into()),
        ("GameTooltip:SetUnit('target')", "GameTooltip Unit".into()),
    ] {
        // `SetHyperlink` closes the tooltip that already shows the link's item.
        script.run("own(GameTooltip) own(Other)").unwrap();
        script.run(call).unwrap();
        assert_eq!(log(&script), ran, "{call}");
    }
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

fn wolf() -> UnitState {
    UnitState {
        guid: WOLF,
        name: Some("Wolf".into()),
        exists: true,
        has_object: true,
        health: 20,
        max_health: 20,
        ..Default::default()
    }
}

/// The world's hover and the refresh of the unit or object shown go through the same builders.
#[test]
fn the_worlds_hover_and_a_refresh_run_the_unit_and_object_scripts() {
    let mut script = fixture();
    script.set_unit("mouseover", Some(wolf()));
    script.publish_world_mouseover(Some(WOLF));
    assert!(script.world_tooltip_unit("mouseover"));
    assert_eq!(log(&script), "GameTooltip Unit", "the hover");
    assert!(script.tooltip_unit_refresh(WOLF));
    assert_eq!(log(&script), "GameTooltip Unit", "the refresh");
    assert!(!script.tooltip_unit_refresh(HERB));
    assert_eq!(log(&script), "", "another unit's refresh");

    script.hosted(&mut Herbs, |script| {
        assert!(script.world_tooltip_object(HERB, true));
        assert_eq!(log(script), "GameTooltip GameObject", "the hover");
        assert!(script.tooltip_object_refresh());
        assert_eq!(log(script), "GameTooltip GameObject", "the refresh");
    });
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// A build a tooltip script makes runs no script, on any tooltip, and an error in one does not
/// keep the next build's from running.
#[test]
fn a_build_inside_a_tooltip_script_runs_none() {
    let script = fixture();
    script
        .run(
            r#"
      GameTooltip:SetScript("OnTooltipSetSpell", function()
        table.insert(Log, "nested")
        Other:SetBagItem(0, 1)
        GameTooltip:AddLine("More")
        error("a script's own")
      end)
      GameTooltip:SetSpellByID(133)
      Other:SetSpellByID(133)
    "#,
        )
        .unwrap();
    assert_eq!(log(&script), "nested, Other Spell");
    assert_eq!(script.errors().len(), 1, "{:?}", script.errors());
}

/// The worn item a comparison draws is not the item the player points at.
#[test]
fn a_comparisons_worn_item_runs_no_item_script() {
    let script = fixture();
    script
        .run("assert(Other:SetHyperlinkCompareItem('item:123') == 1)")
        .unwrap();
    assert_eq!(log(&script), "");
    script.run("GameTooltip:SetBagItem(0, 1)").unwrap();
    assert_eq!(log(&script), format!("GameTooltip Item 0x{SHIRT:016X}"));
}

/// The sets that saved the very item object, under its lines and before its script runs; a link to
/// the same item names none, and the CVar hides the line.
#[test]
fn an_item_object_names_its_equipment_sets_before_its_script() {
    let script = fixture();
    items::set_instances(
        script.lua(),
        [(
            (EQUIPMENT_BAG, 1),
            items::Instance {
                guid: HAT,
                item_id: 123,
                count: 1,
                uses: 1,
                bound: false,
                name: Some("Lucky Hat".into()),
            },
        )],
    );
    script
        .run(
            r#"
      EQUIPMENT_SETS = "Equipment Sets: %s"
      assert(C_EquipmentSet.CreateEquipmentSet("Hat Set"))
      function last(tip)
        return getglobal(tip:GetName() .. "TextLeft" .. tip:NumLines()):GetText() or ""
      end
      Other:SetScript("OnTooltipSetItem", function() table.insert(Log, last(this)) end)
      function plain(text) return (string.gsub(string.gsub(text, "|c%x%x%x%x%x%x%x%x", ""), "|r", "")) end
      Other:SetInventoryItem("player", 1)
      local seen = plain(log())
      assert(seen == "Equipment Sets: Hat Set", seen)
      own(Other)
      Other:SetHyperlink("item:123:0:0:0")
      seen = plain(log())
      assert(seen ~= "" and not string.find(seen, "Hat Set"), seen)
      SetCVar("dontShowEquipmentSetsOnItems", "1")
      own(Other)
      Other:SetInventoryItem("player", 1)
      seen = plain(log())
      assert(seen ~= "" and not string.find(seen, "Hat Set"), seen)
    "#,
        )
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}
