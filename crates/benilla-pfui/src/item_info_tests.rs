//! `Item::Location::IDForArg` (`item/Location.cpp`): what an `ItemInfo` argument may be.

use std::collections::HashMap;

use benilla_ui::script::live::LiveAsk;
use benilla_ui::script::pfui_host::items::{set_instances, Instance};
use benilla_ui::script::pfui_host::spell_state::{SpellReach, SpellReachQuery};
use benilla_ui::script::pfui_host::ItemUsableQuery;
use benilla_ui::script::{
    CallHost, CallTail, CooldownQuery, ItemTemplateView, RandomPropertyView, ScriptCall, UiScript,
};

/// A client whose wand (item 10) is usable, 8 s into its 30 s, its use spell 77 a ranged one.
struct Client;

impl CallHost for Client {
    fn apply(&mut self, _: &mut UiScript, _: ScriptCall) -> Option<CallTail> {
        None
    }
    fn read_live(&mut self, ask: &mut LiveAsk<'_>) -> bool {
        ask.answer(|q: &SpellReachQuery| {
            Some((q.0 == 77).then_some(SpellReach {
                has_range: true,
                radius: None,
            }))
        }) || ask.answer(|q: &CooldownQuery| {
            Some((*q == CooldownQuery::Item(10)).then_some((0, 30_000, true)))
        }) || ask.answer(|q: &ItemUsableQuery| Some((q.0 == 10 && q.1 == 1, false)))
    }
}

/// A Wand of the Owl in the backpack, a banked elixir, and both records cached.
fn carrying() -> UiScript {
    let mut script = UiScript::new().unwrap();
    super::install(&script).unwrap();
    let item = |guid: u64, item_id: u32, count: u32, name: &str| Instance {
        guid,
        item_id,
        count,
        uses: 0,
        bound: false,
        name: Some(name.into()),
    };
    set_instances(
        script.lua(),
        [
            (
                (0, 1),
                item(0x4000_0000_0000_0042, 10, 1, "Wand of the Owl"),
            ),
            ((-1, 1), item(0x4000_0000_0000_0043, 11, 3, "Elixir")),
        ],
    );
    script.set_item_template(
        10,
        ItemTemplateView {
            name: "Wand".into(),
            icon: Some("Interface\\Icons\\Wand".into()),
            inventory_type: 26,
            max_count: 1,
            stackable: 1,
            use_spell: Some(77),
            bag_family: 7,
            ..Default::default()
        },
    );
    script.set_item_template(
        11,
        ItemTemplateView {
            name: "Elixir".into(),
            stackable: 20,
            ..Default::default()
        },
    );
    script.set_random_properties(HashMap::from([(
        7,
        RandomPropertyView {
            suffix: "of the Owl".into(),
            ..Default::default()
        },
    )]));
    script
}

/// An ID, its text, an `item:` string, a link, the held object's GUID and the carried item's full
/// name in any case all name the wand.
#[test]
fn an_item_info_is_an_id_a_link_a_guid_or_a_carried_name() {
    let mut script = carrying();
    script.hosted(&mut Client, |s| {
        s.run(
            r#"
        ITEM_SUFFIX_TEMPLATE = "%s %s"
        link = "|cff1eff00|Hitem:10:0:7:0|h[Wand of the Owl]|h|r"
        for _, item in ipairs({ 10, "10", "item:10", link, "0x4000000000000042", "WAND of the owl" }) do
          local at = tostring(item)
          assert(C_Item.GetItemIDForItemInfo(item) == 10, at)
          assert(C_Item.GetItemInfoInstant(item) == 10, at)
          assert(C_Item.GetItemIconByID(item) == "Interface\\Icons\\Wand", at)
          assert(GetItemIcon(item) == "Interface\\Icons\\Wand", at)
          assert(C_Item.GetItemFamily(item) == 64, at)
          assert(C_Item.GetItemCount(item) == 1, at)
          local category, most = C_Item.GetItemUniqueness(item)
          assert(category == 0 and most == 1, at)
          local unique, name, count, id = C_Item.GetItemUniquenessByID(item)
          assert(unique == true and name == nil and count == 1 and id == nil, at)
          assert(C_Item.IsEquippableItem(item) == true and IsEquippableItem(item) == 1, at)
          assert(ItemHasRange(item) == 1 and C_Item.ItemHasRange(item) == true, at)
          assert(IsUsableItem(item) == 1 and C_Item.IsUsableItem(item) == true, at)
          local start, duration, enable = GetItemCooldown(item)
          assert(start == 0 and duration == 30 and enable == 1, at)
        end
    "#,
        )
        .unwrap();
    });
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// A name or a GUID finds a banked item too, but a count without the bank flag looks for the name
/// in the bags alone; `C_Container.GetItemCooldown` takes an ID and nothing else; and
/// `C_Item.GetItemInfo` gives a named item without its suffix.
#[test]
fn the_bank_is_searched_and_the_id_readers_stay_id_readers() {
    let mut script = carrying();
    script.hosted(&mut Client, |s| {
        s.run(
            r#"
        ITEM_SUFFIX_TEMPLATE = "%s %s"
        assert(C_Item.GetItemIDForItemInfo("elixir") == 11)
        assert(C_Item.GetItemIDForItemInfo("0x4000000000000043") == 11)
        assert(C_Item.GetItemCount("Elixir") == 0 and C_Item.GetItemCount("Elixir", true) == 3)
        assert(C_Item.GetItemCount("0x4000000000000043") == 0)
        assert(C_Item.GetItemCount("0x4000000000000043", true) == 3)
        for _, item in ipairs({ "Wand of the Owl", "0x4000000000000042" }) do
          local start, duration, enable = C_Container.GetItemCooldown(item)
          assert(start == 0 and duration == 0 and enable == 0)
        end
        assert(C_Item.GetItemInfo("wand of the owl") == "Wand", "a name gives the base item")
        assert(C_Item.GetItemInfo("item:10:0:7:0") == "Wand of the Owl", "a link its suffix")
        assert(select('#', C_Item.GetItemInfo("0x4000000000000042")) == 0)
    "#,
        )
        .unwrap();
    });
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// The base name of a suffixed item, a GUID of nothing held, `item:` with no number, IDs below 1
/// and other values name no item, and nothing raises for them.
#[test]
fn what_names_no_item_answers_nothing() {
    let mut script = carrying();
    script.hosted(&mut Client, |s| {
        s.run(
            r#"
        for _, item in ipairs({ "Wand", "0x4000000000000099", "item:", "", 0, -3, true, {} }) do
          local at = tostring(item)
          assert(select('#', C_Item.GetItemIDForItemInfo(item)) == 0, at)
          assert(select('#', C_Item.GetItemInfoInstant(item)) == 0, at)
          assert(select('#', C_Item.GetItemUniqueness(item)) == 0, at)
          assert(select('#', C_Item.GetItemUniquenessByID(item)) == 0, at)
          assert(GetItemIcon(item) == nil and C_Item.GetItemIconByID(item) == nil, at)
          assert(IsUsableItem(item) == nil and ItemHasRange(item) == nil, at)
          assert(IsEquippableItem(item) == nil and C_Item.GetItemCount(item) == 0, at)
          local start, duration, enable = GetItemCooldown(item)
          assert(start == 0 and duration == 0 and enable == 0, at)
        end
        -- A location is an argument of its own kind.
        assert(select('#', C_Item.GetItemUniqueness({ bagID = 0, slotIndex = 1 })) == 0)
        assert(GetItemIcon() == nil)
    "#,
        )
        .unwrap();
    });
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}
