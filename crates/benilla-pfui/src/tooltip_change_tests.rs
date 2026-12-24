//! What a comparison tooltip says changes when the compared item replaces the worn one
//! (ClassicAPI's `tooltip/CompareItem.cpp`).

use benilla_ui::script::live::LiveAsk;
use benilla_ui::script::pfui_host::spell_state::ItemStatsQuery;
use benilla_ui::script::{
    CallHost, CallTail, ContainerSlot, ContainerState, InvSlotView, InventorySlots,
    ItemTemplateView, ScriptCall, UiScript,
};
use std::collections::HashMap;

/// `(stat, change)` in the accumulator's order, and the damage per second.
type Change = (Vec<(&'static str, i64)>, f64);

/// A world that answers every pair of items with one change (`None`: a record is not cached) and
/// keeps what it was asked.
struct Stats {
    change: Option<Change>,
    asked: Vec<ItemStatsQuery>,
}

impl Stats {
    fn new(change: Option<Change>) -> Self {
        Self {
            change,
            asked: Vec::new(),
        }
    }
}

impl CallHost for Stats {
    fn apply(&mut self, _: &mut UiScript, _: ScriptCall) -> Option<CallTail> {
        None
    }

    fn read_live(&mut self, ask: &mut LiveAsk<'_>) -> bool {
        ask.answer(|q: &ItemStatsQuery| {
            self.asked.push(*q);
            Some(self.change.clone())
        })
    }
}

/// Ring 1, suffix 7, in the first bag slot and ring 2, suffix 5, on the finger; a `GameTooltip`
/// and a `Shopping` tooltip whose lines from the blank one on `changes()` answers, each with its
/// colour.
fn fixture() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    super::tests::load_tooltip_template(&script);
    for (id, name) in [(1, "Offered Ring"), (2, "Worn Ring"), (3, "Third Ring")] {
        script.set_item_template(
            id,
            ItemTemplateView {
                name: name.into(),
                class: 4,
                inventory_type: 11,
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
                    item_id: 1,
                    guid: 0x4000_0000_0000_0001,
                    link: Some("|cffffffff|Hitem:1:0:7:0|h[Offered Ring]|h|r".into()),
                    count: 1,
                    ..Default::default()
                },
            )]),
            ..Default::default()
        }),
    );
    let mut worn: InventorySlots = Default::default();
    worn[11] = Some(InvSlotView {
        item_id: 2,
        guid: 0x4000_0000_0000_0002,
        name: Some("Worn Ring".into()),
        link: Some("|cffffffff|Hitem:2:0:5:0|h[Worn Ring]|h|r".into()),
        quality: 1,
        ..Default::default()
    });
    script.set_inventory_slots(worn);
    script
        .run(
            r#"
      CURRENTLY_EQUIPPED = "Currently Equipped"
      UIParent = CreateFrame("Frame", "UIParent")
      for _, name in ipairs({ "GameTooltip", "Shopping" }) do
        local tip = CreateFrame("GameTooltip", name, UIParent, "TestTooltipTemplate")
        tip:SetOwner(UIParent, "ANCHOR_NONE")
      end
      function changes()
        local out, on = {}, false
        for i = 1, Shopping:NumLines() do
          local line = getglobal("ShoppingTextLeft" .. i)
          on = on or line:GetText() == " "
          if on then
            local r, g, b = line:GetTextColor()
            table.insert(out, string.format("%s %02x%02x%02x", line:GetText(),
              math.floor(r * 255 + .5), math.floor(g * 255 + .5), math.floor(b * 255 + .5)))
          end
        end
        return table.concat(out, "\n")
      end
    "#,
        )
        .unwrap();
    script
}

/// Runs `lua` with `stats` as the world; the lines of the change section after it.
fn changes(script: &mut UiScript, stats: &mut Stats, lua: &str) -> String {
    script.hosted(stats, |s| s.run(lua).unwrap());
    script.eval::<String>("return changes()").unwrap()
}

/// pfUI's own comparison passes the tooltip the item is shown on.
#[test]
fn a_comparison_ends_with_what_the_shown_item_would_change() {
    let mut script = fixture();
    let mut stats = Stats::new(Some((
        vec![
            ("ITEM_MOD_AGILITY_SHORT", 3),
            ("ITEM_MOD_STAMINA_SHORT", -2),
            ("ITEM_MOD_CRIT_MELEE_RATING", -1),
        ],
        1.25,
    )));
    let shown = changes(
        &mut script,
        &mut stats,
        r#"GameTooltip:SetBagItem(0, 1)
        assert(Shopping:SetHyperlinkCompareItem("item:1:0:7:0", 1, true, GameTooltip) == 1)
        assert(ShoppingTextLeft1:GetText() == "Currently Equipped")
        assert(ShoppingTextLeft2:GetText() == "Worn Ring")"#,
    );
    assert_eq!(
        stats.asked,
        [ItemStatsQuery((1, 7), Some((2, 5)))],
        "the shown item's own suffix, and the worn one's"
    );
    assert_eq!(
        shown,
        "  ffd200\n\
         If you replace this item, the following stat changes will occur: ffd200\n\
         +1.2 Damage Per Second 00ff00\n\
         +3 Agility 00ff00\n\
         -2 Stamina ff2020\n\
         -1% Melee Crit ff2020"
    );
}

/// The client's own words, a rating's compact name before its description, and its own form of a
/// percentage.
#[test]
fn the_lines_take_the_clients_own_words() {
    let mut script = fixture();
    let mut stats = Stats::new(Some((
        vec![
            ("ITEM_MOD_STRENGTH_SHORT", 4),
            ("ITEM_MOD_CRIT_MELEE_RATING", 1),
            ("ITEM_MOD_DODGE_RATING", 2),
        ],
        0.0,
    )));
    let shown = changes(
        &mut script,
        &mut stats,
        r#"ITEM_DELTA_DESCRIPTION = "Beim Ersetzen:"
        ITEM_MOD_STRENGTH_SHORT = "Stärke"
        ITEM_MOD_CRIT_MELEE_RATING = "Erhöht den Wert um %d."
        ITEM_MOD_CRIT_MELEE_RATING_SHORT = "Kritischer Treffer"
        ITEM_MOD_DODGE_RATING = "Weicht zu %s aus"
        PERCENTAGE_STRING = "%d %%"
        GameTooltip:SetBagItem(0, 1)
        Shopping:SetHyperlinkCompareItem("item:1", 1, nil, GameTooltip)"#,
    );
    assert_eq!(
        shown,
        "  ffd200\n\
         Beim Ersetzen: ffd200\n\
         +4 Stärke 00ff00\n\
         +1 % Kritischer Treffer 00ff00\n\
         +2 % Dodge 00ff00"
    );
}

/// A tooltip that shows a link's item keeps its entry alone: the suffix is the compared link's,
/// when that names the same item.
#[test]
fn a_linked_item_takes_the_suffix_of_the_link_that_names_it() {
    let mut script = fixture();
    let mut stats = Stats::new(Some((Vec::new(), 0.0)));
    changes(
        &mut script,
        &mut stats,
        r#"GameTooltip:SetHyperlink("item:1:0:9:0")
        Shopping:SetHyperlinkCompareItem("item:1:0:9:0", 1, nil, GameTooltip)
        Shopping:SetHyperlinkCompareItem("item:3:0:9:0", 1, nil, GameTooltip)"#,
    );
    assert_eq!(
        stats.asked,
        [
            ItemStatsQuery((1, 9), Some((2, 5))),
            ItemStatsQuery((1, 0), Some((2, 5))),
        ]
    );
}

#[test]
fn nothing_is_added_with_no_item_to_compare_or_no_change() {
    let mut script = fixture();
    let mut stats = Stats::new(Some((vec![("ITEM_MOD_AGILITY_SHORT", 3)], 0.0)));
    for last in ["nil", "UIParent", "1", "{}", "GameTooltip"] {
        let shown = changes(
            &mut script,
            &mut stats,
            &format!("assert(Shopping:SetHyperlinkCompareItem('item:1', 1, nil, {last}) == 1)"),
        );
        assert_eq!(shown, "", "{last}: no tooltip, or one that shows no item");
    }
    assert!(stats.asked.is_empty(), "{:?}", stats.asked);
    // The same stats, and a record the client does not hold.
    for change in [Some((Vec::new(), 0.00005)), None] {
        let mut stats = Stats::new(change);
        let shown = changes(
            &mut script,
            &mut stats,
            r#"GameTooltip:SetBagItem(0, 1)
            assert(Shopping:SetHyperlinkCompareItem("item:1", 1, nil, GameTooltip) == 1)"#,
        );
        assert_eq!((stats.asked.len(), shown.as_str()), (1, ""));
    }
}
