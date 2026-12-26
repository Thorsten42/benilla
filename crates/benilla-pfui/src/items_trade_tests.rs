//! D3's item and trade families: one test per DLL file group (container slots, bag slot flags,
//! merchant, auction house, recipes, item types and predicates, tooltip setters).

use benilla_ui::script::{
    pfui_host::items::{self, Instance},
    ContainerSlot, ContainerState, InvSlotView, ItemCall, ScriptCall, UiScript, UnitGuids,
    EQUIPMENT_BAG,
};

fn instance(guid: u64, item_id: u32, count: u32) -> Instance {
    Instance {
        guid,
        item_id,
        name: Some("An Item of Testing".into()),
        count,
        uses: 0,
        bound: false,
    }
}

/// The backpack (16 slots) with 12345 x5 in slot 1, bag 1 (4 slots) with 12345 x1 in slot 1, and
/// a trinket worn in slot 13.
fn fixture() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        ..Default::default()
    });
    let slot = |item_id, count, guid| ContainerSlot {
        item_id,
        count,
        guid,
        ..Default::default()
    };
    script.set_container(
        0,
        Some(ContainerState {
            num_slots: 16,
            slots: [(1, slot(12345, 5, 0x4000000000000001))].into(),
            ..Default::default()
        }),
    );
    script.set_container(
        1,
        Some(ContainerState {
            num_slots: 4,
            slots: [(1, slot(12345, 1, 0x4000000000000002))].into(),
            ..Default::default()
        }),
    );
    let mut worn: benilla_ui::script::InventorySlots = Default::default();
    worn[13] = Some(InvSlotView {
        item_id: 56789,
        guid: 0x4000000000000003,
        name: Some("A Trinket".into()),
        ..Default::default()
    });
    script.set_inventory_slots(worn);
    items::set_instances(
        script.lua(),
        [
            ((0, 1), instance(0x4000000000000001, 12345, 5)),
            ((1, 1), instance(0x4000000000000002, 12345, 1)),
            ((EQUIPMENT_BAG, 13), instance(0x4000000000000003, 56789, 1)),
        ],
    );
    script
}

#[test]
fn container_slot_getters_read_occupancy_and_free_slots() {
    let script = fixture();
    script
        .run(
            r#"
            assert(C_Container.HasContainerItem(0, 1) == true)
            assert(C_Container.HasContainerItem(0, 2) == false)
            local free, family = C_Container.GetContainerNumFreeSlots(0)
            assert(free == 15 and family == 0, tostring(free))
            local slots = C_Container.GetContainerFreeSlots(0)
            assert(table.getn(slots) == 15 and slots[1] == 2)
            assert(select('#', C_Container.GetContainerNumFreeSlots(11)) == 1 and C_Container.GetContainerNumFreeSlots(11) == 0)
            assert(not pcall(C_Container.HasContainerItem, 'x', 1))
            "#,
        )
        .unwrap();
}

#[test]
fn bag_slot_flags_round_trip_through_their_cvars() {
    let script = fixture();
    script
        .run(
            r#"
            -- The older numbering, 1 to 5 and no bits, unlike Enum.BagSlotFlags.
            assert(LE_BAG_FILTER_FLAG_IGNORE_CLEANUP == 1 and LE_BAG_FILTER_FLAG_EQUIPMENT == 2)
            assert(LE_BAG_FILTER_FLAG_CONSUMABLES == 3 and LE_BAG_FILTER_FLAG_TRADE_GOODS == 4)
            assert(LE_BAG_FILTER_FLAG_JUNK == 5 and NUM_LE_BAG_FILTER_FLAGS == 5)
            assert(Enum.BagSlotFlags.ClassJunk == 16 and Enum.BagSlotFlags.ExpansionLegacy == 512)
            local told = {}
            local f = CreateFrame("Frame")
            f:RegisterEvent("BAG_SLOT_FLAGS_UPDATED")
            f:RegisterEvent("BANK_BAG_SLOT_FLAGS_UPDATED")
            f:SetScript("OnEvent", function() table.insert(told, event .. arg1) end)
            C_Container.SetBagSlotFlag(5, Enum.BagSlotFlags.ClassJunk, true)
            C_Container.SetBagSlotFlag(5, Enum.BagSlotFlags.ClassJunk, true)
            C_Container.SetBagSlotFlag(11, Enum.BagSlotFlags.ClassJunk, true)
            assert(table.concat(told, " ") == "BANK_BAG_SLOT_FLAGS_UPDATED5", table.concat(told, " "))
            assert(C_Container.IsBagSlotFlagEnabledOnOtherBankBags(5, LE_BAG_FILTER_FLAG_JUNK) == true)
            assert(C_Container.IsBagSlotFlagEnabledOnOtherBankBags(1, LE_BAG_FILTER_FLAG_JUNK) == false)
            C_Container.SetBagSlotFlag(2, Enum.BagSlotFlags.ClassJunk, true)
            assert(told[2] == "BAG_SLOT_FLAGS_UPDATED2", told[2])
            C_Container.SetBagSlotFlag(2, Enum.BagSlotFlags.ClassJunk, false)
            assert(C_Container.GetBagSlotFlag(1, LE_BAG_FILTER_FLAG_JUNK) == false)
            C_Container.SetBagSlotFlag(1, LE_BAG_FILTER_FLAG_JUNK, true)
            assert(C_Container.GetBagSlotFlag(1, LE_BAG_FILTER_FLAG_JUNK) == true)
            assert(C_Container.GetBagSlotFlag(2, LE_BAG_FILTER_FLAG_JUNK) == false)
            C_Container.SetBagSlotFlag(1, LE_BAG_FILTER_FLAG_JUNK, false)
            assert(C_Container.GetBagSlotFlag(1, LE_BAG_FILTER_FLAG_JUNK) == false)
            assert(not pcall(C_Container.GetBagSlotFlag, 1))
            "#,
        )
        .unwrap();
}

#[test]
fn merchant_getters_answer_nothing_without_a_vendor() {
    let script = fixture();
    script
        .run(
            r#"
            assert(C_MerchantFrame.IsSellAllJunkEnabled() == true)
            assert(C_MerchantFrame.IsMerchantItemRefundable(1) == false)
            assert(C_MerchantFrame.GetItemInfo(1) == nil)
            assert(GetBuybackItemLink(1) == nil)
            local ok, err = pcall(GetBuybackItemLink, 'x')
            assert(not ok and string.find(err, 'Usage: GetBuybackItemLink%(slot%)'))
            ok, err = pcall(C_MerchantFrame.GetItemInfo)
            assert(not ok and string.find(err, 'Usage: C_MerchantFrame.GetItemInfo'))
            "#,
        )
        .unwrap();
}

/// A vendor's row: the icon, the price and the stock come with the list, the name and the quest mark
/// with the item's record, which the call asks for while the list has no name; the item counts as
/// usable until its record says otherwise.
#[test]
fn a_vendors_row_fills_in_with_its_record() {
    use benilla_ui::script::{
        ItemCallback, ItemTemplateView, MerchantItem, MerchantState, RecordAsk,
    };
    const LETTER: u32 = 4321;
    let mut script = fixture();
    let vendor = |name: Option<&str>| MerchantState {
        items: vec![MerchantItem {
            name: name.map(str::to_string),
            texture: Some("Interface\\Icons\\INV_Letter_01".into()),
            price: 25,
            quantity: 1,
            num_available: 3,
            item_id: LETTER,
            ..Default::default()
        }],
        ..Default::default()
    };
    let asked = |script: &mut UiScript| {
        script
            .take_script_calls()
            .into_iter()
            .filter(|call| {
                matches!(
                    call,
                    ScriptCall::RecordAsk(RecordAsk::Item {
                        entry: LETTER,
                        callback: ItemCallback::Merchant,
                        ..
                    })
                )
            })
            .count()
    };
    script.set_merchant(Some(vendor(None)));
    script
        .run(
            r#"
            local info = C_MerchantFrame.GetItemInfo(1)
            assert(info.itemID == 4321 and info.price == 25 and info.numAvailable == 3)
            assert(info.name == nil and info.texture == "Interface\\Icons\\INV_Letter_01")
            assert(info.isUsable == true and info.isQuestStartItem == false)
            assert(C_MerchantFrame.GetItemInfo(2) == nil)
            "#,
        )
        .unwrap();
    assert_eq!(asked(&mut script), 1);
    // A letter that begins a quest, for someone of a higher level than this player.
    script.set_player_req_state(benilla_ui::script::PlayerReqState {
        level: 15,
        ..Default::default()
    });
    script.set_item_template(
        LETTER,
        ItemTemplateView {
            name: "Strange Letter".into(),
            start_quest: 77,
            required_level: 60,
            ..Default::default()
        },
    );
    script.set_merchant(Some(vendor(Some("Strange Letter"))));
    script
        .run(
            r#"
            local info = C_MerchantFrame.GetItemInfo(1)
            assert(info.name == "Strange Letter" and info.isQuestStartItem == true)
            assert(info.isUsable == false)
            "#,
        )
        .unwrap();
    assert_eq!(asked(&mut script), 0);
}

#[test]
fn auction_house_additions_refuse_with_no_auctioneer() {
    let script = fixture();
    script
        .run(
            r#"
            assert(select('#', CanCancelAuction(1)) == 0)
            assert(not pcall(CanCancelAuction, 'x'))
            local ok, err = pcall(C_AuctionHouse.PostItem, 1, 1, 1, 1, 1)
            assert(not ok and string.find(err, 'Usage: C_AuctionHouse.PostItem'))
            local loc = { bagID = 0, slotIndex = 1 }
            local posted, why = C_AuctionHouse.PostItem(loc, 4, 1, 1, 100)
            assert(posted == false and string.find(why, 'invalid duration'))
            posted, why = C_AuctionHouse.PostItem(loc, 1, 0, 1, 100)
            assert(posted == false and string.find(why, 'quantity'))
            posted, why = C_AuctionHouse.PostItem(loc, 1, 1, 1, 0)
            assert(posted == false and string.find(why, 'bid'))
            posted, why = C_AuctionHouse.PostItem(loc, 480, 1, 1, 100)
            assert(posted == false and why == 'auction house is not open', why)
            posted, why = C_AuctionHouse.PostItem({ bagID = 0 }, 1, 1, 1, 100)
            assert(posted == false and string.find(why, 'itemLocation'))
            "#,
        )
        .unwrap();
}

#[test]
fn recipe_getters_answer_nothing_with_no_window() {
    let script = fixture();
    script
        .run(
            r#"
            assert(select('#', GetTradeSkillRecipeLink(1)) == 0)
            assert(GetTradeSkillDescription(1) == nil)
            assert(GetTrainerServiceItemLink(1) == nil)
            assert(not pcall(GetTradeSkillRecipeLink))
            assert(not pcall(GetTradeSkillDescription, {}))
            assert(not pcall(GetTrainerServiceItemLink, 'x'))
            "#,
        )
        .unwrap();
}

#[test]
fn item_predicates_and_pickup_read_the_held_items() {
    let script = fixture();
    script
        .run(
            r#"
            assert(IsDualWielding() == false)
            assert(not IsCurrentItem(12345))
            C_Item.PickupItem(56789)
            "#,
        )
        .unwrap();
    script
        .run(
            r#"
            local id = GetCursorInfo and select(2, GetCursorInfo())
            assert(CursorHasItem())
            "#,
        )
        .unwrap();
}

#[test]
fn auto_store_sends_the_server_placed_store() {
    let mut script = fixture();
    script.run("C_Container.AutoStoreItem(1, 1)").unwrap();
    let calls = script.take_script_calls();
    assert!(
        calls
            .iter()
            .any(|c| matches!(c, ScriptCall::Item(ItemCall::AutoStore(_)))),
        "{calls:?}"
    );
}

#[test]
fn tooltip_setters_show_nothing_for_an_item_not_held() {
    let script = fixture();
    crate::tests::load_tooltip_template(&script);
    script
        .run(
            r#"
            local tip = CreateFrame('GameTooltip', 'D3Tip', UIParent, 'TestTooltipTemplate')
            assert(select('#', tip:SetInventoryItemByID(11111)) == 0)
            assert(select('#', tip:SetItemByGUID('0x4000000000000099')) == 0)
            assert(not pcall(tip.SetItemByGUID, tip, 5))
            assert(not pcall(tip.SetInventoryItemByID, tip, 'x'))
            "#,
        )
        .unwrap();
}
