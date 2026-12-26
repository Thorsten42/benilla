use benilla_ui::script::UiScript;
use std::collections::BTreeMap;

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    // A VM with no host keeps its calls, which the tests read back.
    script.keep_calls();
    super::install(&script).unwrap();
    crate::tests::load_tooltip_template(&script);
    script
}

fn spell(name: &str, rank: &str, aura: f64) -> crate::spell::Spell {
    let mut effects = vec![BTreeMap::new(); 3];
    effects[0].insert("effect", if aura == 0.0 { 2.0 } else { 6.0 });
    effects[0].insert("auraName", aura);
    crate::spell::Spell {
        name: name.into(),
        rank: rank.into(),
        icon: Some(format!("Interface\\Icons\\{name}")),
        created_item: 0,
        dispel: 0,
        attributes: 0,
        reagents: Vec::new(),
        effects,
        cast_time: 0,
        min_range: 0.0,
        max_range: 0.0,
        cost: 0,
        power_type: 0,
        funnel: false,
        swing: None,
        school: 0,
        mechanic: 0,
        prevention_type: 0,
        enchant_target: None,
        record: Default::default(),
    }
}

fn book(script: &mut UiScript) {
    use benilla_ui::script::{PetBookState, SpellBookState, SpellSlotView};
    let slot = |id, name: &str, rank: &str| SpellSlotView {
        spell_id: id,
        name: name.into(),
        rank: (!rank.is_empty()).then(|| rank.into()),
        texture: Some(format!("Interface\\Icons\\{name}")),
        ..Default::default()
    };
    script.set_spellbook(SpellBookState {
        slots: vec![
            slot(133, "Fireball", "Rank 1"),
            slot(2580, "Find Minerals", ""),
            slot(143, "Fireball", "Rank 2"),
            slot(2383, "Find Herbs", ""),
        ],
        ..Default::default()
    });
    script.set_pet_book(PetBookState {
        slots: vec![slot(2649, "Growl", "Rank 1")],
        ..Default::default()
    });
    crate::spell::Catalog(BTreeMap::from([
        (133, spell("Fireball", "Rank 1", 0.0)),
        (143, spell("Fireball", "Rank 2", 0.0)),
        (2580, spell("Find Minerals", "", 45.0)),
        (2383, spell("Find Herbs", "", 45.0)),
        (2649, spell("Growl", "Rank 1", 0.0)),
    ]))
    .install(script.lua())
    .unwrap();
}

/// ClassicAPI's `C_SpellBook.GetSpellBookItemInfo(slot, bank)`: the book's 1-based slot as a
/// table, the rank as `subName`, the icon's path, nil past the book (`spell/Info.cpp`).
#[test]
fn spellbook_item_info_reads_the_slot() {
    let mut script = extended();
    book(&mut script);
    script
        .run(
            r#"
        assert(C_SpellBook.GetSpellBookItemInfo(1, 0).skillLineIndex == nil, "no tabs yet")
        local info = C_SpellBook.GetSpellBookItemInfo(3, Enum.SpellBookSpellBank.Player)
        assert(info.spellID == 143 and info.actionID == 143 and info.name == "Fireball")
        assert(info.subName == "Rank 2" and info.iconID == "Interface\\Icons\\Fireball")
        assert(info.itemType == Enum.SpellBookItemType.Spell and info.isPassive == false)
        assert(C_SpellBook.GetSpellBookItemInfo(2, 0).subName == "")
        local growl = C_SpellBook.GetSpellBookItemInfo(1, Enum.SpellBookSpellBank.Pet)
        assert(growl.spellID == 2649 and growl.itemType == Enum.SpellBookItemType.PetAction)
        assert(C_SpellBook.GetSpellBookItemInfo(5, 0) == nil and C_SpellBook.GetSpellBookItemInfo(0, 0) == nil)
    "#,
        )
        .unwrap();
}

/// `skillLineIndex` is the player's tab that holds the slot, from 1; the pet's book has none.
#[test]
fn a_spellbook_item_names_its_tab() {
    use benilla_ui::script::{SpellBookState, SpellSlotView, SpellTabView};
    let mut script = extended();
    book(&mut script);
    let slot = |spell_id| SpellSlotView {
        spell_id,
        ..Default::default()
    };
    let tab = |name: &str, offset, num_spells| SpellTabView {
        name: name.into(),
        texture: None,
        offset,
        num_spells,
    };
    script.set_spellbook(SpellBookState {
        slots: vec![slot(2580), slot(133), slot(143), slot(2383)],
        tabs: vec![tab("General", 0, 1), tab("Fire", 1, 3)],
    });
    script
        .run(
            r#"
        local function tab(slot, bank) return C_SpellBook.GetSpellBookItemInfo(slot, bank).skillLineIndex end
        assert(tab(1, 0) == 1 and tab(2, 0) == 2 and tab(4, 0) == 2)
        assert(tab(1, 1) == nil, "a pet's book has no tabs")
    "#,
        )
        .unwrap();
}

/// ClassicAPI's totem extras (`totem/Tracker.cpp`, `spell/CastByID.cpp`): `GetTotemTimeLeft`
/// in whole seconds, `totem1`..`totem4` naming the bar's units, and `CastSpellByID` casting only
/// a spell one of the books holds.
#[test]
fn totem_time_left_tokens_and_cast_by_id() {
    use benilla_ui::script::pfui_host::totems::{self, Totem};
    let mut script = extended();
    book(&mut script);
    script.set_now(10.0);
    let searing = Totem {
        spell_id: 3599,
        guid: Some(0xF130_0000_0000_0077),
        name: Some("Searing Totem".into()),
        icon: None,
        start: 2.0,
        duration: 30.0,
    };
    totems::set(script.lua(), [Some(searing), None, None, None], [0; 4]);
    script
        .run(
            r#"
        assert(GetTotemTimeLeft(1) == 22 and GetTotemTimeLeft(2) == 0)
        assert(not pcall(GetTotemTimeLeft, 5) and not pcall(GetTotemTimeLeft))
        assert(UnitGUID('totem1') == '0xF130000000000077' and UnitGUID('totem2') == nil)
        -- An unknown unit string names nobody and raises nothing (unit/TokenExtensions.cpp).
        assert(UnitExists('totem5') == nil)
        assert(CastSpellByID(9999) == nil, 'not in a book')
        assert(CastSpellByID(143) == true and CastSpellByID(2649) == true)
        assert(not pcall(CastSpellByID))
    "#,
        )
        .unwrap();
}

/// ClassicAPI's `IsDressableItem` (`item/Dressable.cpp`): an item with an inventory type, or a recipe
/// with any of its five spells teaching one that creates such an item; an uncached item or
/// product is not, and
/// GetSpellEffectInfo keeps the columns it reads to itself.
#[test]
fn dressable_items_are_equippable_or_recipes_for_equippable_items() {
    use benilla_ui::script::ItemTemplateView;
    let mut script = extended();
    let item = |inventory_type| ItemTemplateView {
        name: "Probe".into(),
        inventory_type,
        ..Default::default()
    };
    script.set_item_template(25, item(13));
    script.set_item_template(2589, item(0));
    // The plans' first slot holds another spell; the learn spell sits in the second.
    script.set_item_template(
        2555,
        ItemTemplateView {
            spell_ids: vec![483, 7001],
            ..item(0)
        },
    );
    let mut learn = spell("Plans: Worn Shortsword", "", 0.0);
    learn.effects[0].insert("effect", 36.0);
    learn.effects[0].insert("triggerSpell", 7002.0);
    let mut make = spell("Worn Shortsword", "", 0.0);
    make.effects[0].insert("effect", 24.0);
    make.effects[0].insert("itemType", 25.0);
    crate::spell::Catalog(BTreeMap::from([(7001, learn), (7002, make)]))
        .install(script.lua())
        .unwrap();
    script
        .run(
            r#"
        assert(IsDressableItem(25) == 1 and IsDressableItem("item:25:0:0:0") == 1)
        assert(IsDressableItem(2589) == nil, "cloth goes in no slot")
        assert(IsDressableItem(2555) == 1, "the plans make a sword, through their second spell")
        assert(IsDressableItem(9999) == nil, "not cached")
        local fx = C_Spell.GetSpellEffectInfo(7002)[1]
        assert(fx.effect == 24 and fx.itemType == nil and fx.triggerSpell == nil)
    "#,
        )
        .unwrap();
}

#[test]
fn modifier_rollup_and_literal_trim_follow_the_documented_contract() {
    let mut script = extended();
    script
        .run(
            r#"
        assert(IsModifierKeyDown() == nil)
        assert(strtrim("  hello \t\n") == "hello" and strtrim("xxhelloxx", "x") == "hello")
        assert(strtrim("[a]", "[]") == "a" and strtrim("%a%", "%") == "a")
        assert(strtrim("   ") == "" and strtrim("") == "" and strtrim(12) == "12")
        assert(not pcall(strtrim, nil))
    "#,
        )
        .unwrap();
    script.set_modifiers(false, false, true);
    benilla_ui::script::pfui_host::modifier_keys::settle(script.lua(), 0b01_0000);
    script.run("assert(IsModifierKeyDown() == 1)").unwrap();
}

#[test]
fn item_id_companions_read_the_slot_the_stock_link_names() {
    use benilla_ui::script::{MerchantItem, MerchantState};
    let mut script = extended();
    script.set_merchant(Some(MerchantState {
        items: vec![
            MerchantItem {
                item_id: 4540,
                link: Some("|cffffffff|Hitem:4540:0:0:0|h[Tough Hunk of Bread]|h|r".into()),
                ..Default::default()
            },
            MerchantItem::default(),
        ],
        ..Default::default()
    }));
    script
        .run(
            r#"
        assert(GetMerchantItemID(1) == 4540)
        assert(GetMerchantItemID(2) == nil and GetMerchantItemID(9) == nil)
        assert(GetLootSlotItemID(1) == nil and GetLootRollItemID(1) == nil)
        assert(GetQuestItemID("reward", 1) == nil and GetQuestLogItemID("choice", 1) == nil)
        assert(GetTradeSkillItemID(1) == nil and GetTradeSkillReagentItemID(1, 1) == nil)
        assert(GetCraftReagentItemID(1, 1) == nil)
    "#,
        )
        .unwrap();
}

#[test]
fn item_id_companions_answer_while_the_template_is_in_flight() {
    use benilla_ui::script::{
        LootRollEntry, LootRollsState, LootRow, LootState, MerchantItem, MerchantState,
        QuestItemView, QuestState, TradeSlotItem, TradeState,
    };
    let mut script = extended();
    // Every row below carries its item ID and no link: the template has not landed.
    script.set_merchant(Some(MerchantState {
        items: vec![MerchantItem {
            item_id: 4540,
            ..Default::default()
        }],
        ..Default::default()
    }));
    script.set_loot(Some(LootState {
        rows: vec![
            Some(LootRow {
                is_coin: true,
                money: 120,
                ..Default::default()
            }),
            Some(LootRow {
                item_id: 2589,
                quantity: 2,
                ..Default::default()
            }),
            None,
        ],
        has_money: true,
        ..Default::default()
    }));
    script.set_loot_rolls(LootRollsState {
        rolls: vec![LootRollEntry {
            roll_id: 7,
            item_id: 6948,
            ..Default::default()
        }],
    });
    script.set_quest(Some(QuestState {
        rewards: vec![QuestItemView {
            item_id: 2024,
            count: 1,
            ..Default::default()
        }],
        ..Default::default()
    }));
    let mut trade = TradeState::default();
    trade.player.slots[0] = Some(TradeSlotItem {
        item_id: 159,
        count: 5,
        ..Default::default()
    });
    trade.target.slots[6] = Some(TradeSlotItem {
        item_id: 2901,
        count: 1,
        ..Default::default()
    });
    script.set_trade(Some(trade));
    script
        .run(
            r#"
        assert(GetMerchantItemLink(1) == nil and GetMerchantItemID(1) == 4540)
        assert(select('#', GetMerchantItemID(2)) == 0)
        assert(GetLootSlotLink(2) == nil and GetLootSlotItemID(2) == 2589)
        assert(GetLootSlotItemID(1) == nil and GetLootSlotItemID(3) == nil, "coin, taken")
        assert(GetLootRollItemID(7) == 6948 and GetLootRollItemID(8) == nil)
        assert(GetQuestItemID("reward", 1) == 2024 and GetQuestItemID("REWARD", 1) == 2024)
        assert(GetQuestItemID("choice", 1) == nil and GetQuestItemID("reward", 2) == nil)
        assert(GetTradePlayerItemID(1) == 159 and GetTradePlayerItemID(2) == nil)
        assert(GetTradeTargetItemID(7) == 2901 and GetTradeTargetItemID(8) == nil)
    "#,
        )
        .unwrap();
}

#[test]
fn spellbook_slot_lookup_prefers_the_player_book_and_rejects_unknown_ids() {
    let mut script = extended();
    book(&mut script);
    script
        .run(
            r#"
        local slot, kind = FindSpellBookSlotByID(143)
        assert(slot == 3 and kind == "spell")
        slot, kind = FindSpellBookSlotByID(2649)
        assert(slot == 1 and kind == "pet")
        assert(select('#', FindSpellBookSlotByID(999)) == 0 and FindSpellBookSlotByID(0) == nil)
        assert(FindSpellBookSlotByID("143") == 3 and FindSpellBookSlotByID(143.7) == 3)
        assert(not pcall(FindSpellBookSlotByID, nil))
        assert(IsSpellKnown(143) and not IsSpellKnown(143, true) and IsSpellKnown(2649, 1))
        assert(not pcall(IsSpellKnown, "x"))
    "#,
        )
        .unwrap();
}

/// `GetMacroSpell` answers the macro's cached spell (`macro/Spell.cpp`, the record's `+0x564`):
/// the engine's derivation of its first cast, or what the display pass wrote for a show line;
/// nothing for no cast, an unknown spell, an empty slot or a slot out of range.
#[test]
fn macro_spell_reads_the_cached_spell_of_the_slot() {
    use benilla_ui::script::{MacroBinding, MacroState, MacroView};
    let mut script = extended();
    book(&mut script);
    // The table is kept sorted by name, as 1.12.1's is: the names keep the bodies in this order.
    let view = |n: u8, body: &str| MacroView {
        name: format!("m{n}"),
        body: body.into(),
        id: u32::from(n),
        ..Default::default()
    };
    script.set_macros(MacroState::from_scopes(
        vec![
            view(1, "/cast Fireball(Rank 1)"),
            view(2, "/say hi\n/cast Fireball"),
            view(3, "#showtooltip Find Herbs\n/cast Fireball"),
            view(4, "/script CastSpellByName(\"Fireball\")"),
            view(5, "/say nothing"),
            view(6, "/cast Unknown Spell"),
        ],
        Vec::new(),
    ));
    // The derivation reads FrameXML's `/cast` aliases.
    script
        .run(r#"SLASH_CAST1 = "/cast" SLASH_CAST2 = "/spell""#)
        .unwrap();
    script.derive_macro_bindings(|_, _| true);
    // The display pass writes the show line's spell into the cache.
    let mut bindings = script.macro_bindings();
    bindings.insert(
        3,
        MacroBinding {
            spell: 2383,
            pet_book: false,
        },
    );
    script.set_macro_bindings(bindings);
    script
        .run(
            r#"
        local function same(slot, name, rank, id)
          local n, r, i = GetMacroSpell(slot)
          assert(n == name and r == rank and i == id, slot .. ": " .. tostring(n) .. tostring(r) .. tostring(i))
        end
        same(1, "Fireball", "Rank 1", 133)
        same(2, "Fireball", "Rank 2", 143)
        same(3, "Find Herbs", "", 2383)
        same(4, "Fireball", "Rank 2", 143)
        for slot = 5, 10 do assert(GetMacroSpell(slot) == nil, slot) end
        same(1.9, "Fireball", "Rank 1", 133)
        same("1", "Fireball", "Rank 1", 133)
        assert(select('#', GetMacroSpell(0)) == 0 and select('#', GetMacroSpell(37)) == 0)
        local ok, err = pcall(GetMacroSpell, "x")
        assert(not ok and err == "Usage: GetMacroSpell(macroSlot)", err)
    "#,
        )
        .unwrap();
}

/// A spell placed on a slot that holds a macro bound to it replaces the macro (`action/Place.cpp`,
/// 4.3.4's `IsSpell(slot)` gate); placed on a slot that holds the spell itself it is a duplicate:
/// the hand empties and nothing is written.
#[test]
fn a_spell_placed_on_a_macro_bound_to_it_replaces_the_macro() {
    use benilla_ui::script::{MacroBinding, MacroState, MacroView};
    let mut script = extended();
    book(&mut script);
    script.set_macros(MacroState::from_scopes(
        vec![MacroView {
            name: "m1".into(),
            body: "/cast Fireball(Rank 1)".into(),
            id: 1,
            ..Default::default()
        }],
        Vec::new(),
    ));
    let mut bindings = script.macro_bindings();
    bindings.insert(
        1,
        MacroBinding {
            spell: 133,
            pet_book: false,
        },
    );
    script.set_macro_bindings(bindings);
    script
        .run(
            r#"
        PickupMacro(1) PlaceAction(5)
        assert(GetActionInfo(5) == "macro" and GetCursorInfo() == nil)
        PickupSpell(1, "spell") PlaceAction(5)
        assert(GetActionInfo(5) == "spell", tostring(GetActionInfo(5)))
        assert(GetCursorInfo() == "macro", tostring(GetCursorInfo()))
        ClearCursor()
        PickupSpell(1, "spell") PlaceAction(5)
        assert(GetActionInfo(5) == "spell" and GetCursorInfo() == nil, "the same spell is a duplicate")
    "#,
        )
        .unwrap();
}

#[test]
fn tracking_lists_book_spells_with_a_tracking_aura_and_casts_the_chosen_slot() {
    use benilla_ui::script::ScriptCall;
    let mut script = extended();
    book(&mut script);
    script
        .run(
            r#"
        assert(GetNumTrackingTypes() == 2)
        local name, texture, active, category, id = GetTrackingInfo(1)
        assert(name == "Find Minerals" and texture == "Interface\\Icons\\Find Minerals")
        assert(active == nil and category == "spell" and id == 2580)
        name, _, _, _, id = GetTrackingInfo(2)
        assert(name == "Find Herbs" and id == 2383)
        assert(GetTrackingInfo(3) == nil and GetTrackingInfo(0) == nil)
        assert(GetTrackingInfo(2.9) == "Find Herbs")
        local ok, err = pcall(GetTrackingInfo, "x")
        assert(not ok and err == "Usage: GetTrackingInfo(index)", err)
        SetTracking(9)
    "#,
        )
        .unwrap();
    assert!(script.take_script_calls().is_empty());
    // The tracker in effect reads 1 and shows its active icon.
    script.set_tracking(Some(benilla_ui::script::TrackingState {
        spell_id: 2580,
        icon: Some("Interface\\Icons\\Find Minerals".into()),
        active_icon: Some("Interface\\Icons\\Tracking".into()),
        cancelable: true,
        ..Default::default()
    }));
    script
        .run(
            r#"
        local _, texture, active = GetTrackingInfo(1)
        assert(active == 1 and texture == "Interface\\Icons\\Tracking", tostring(texture))
        assert(select(3, GetTrackingInfo(2)) == nil)
        SetTracking()
    "#,
        )
        .unwrap();
    assert_eq!(script.take_cancel_aura_requests(), vec![2580]);
    script.run("SetTracking(2)").unwrap();
    assert!(matches!(
        script.take_script_calls().as_slice(),
        [ScriptCall::CastSpell {
            spell_id: 2383,
            on_self: false,
            may_cast: true
        }]
    ));
}

#[test]
fn faction_lookup_by_id_reads_any_record_as_classicapi_does() {
    use benilla_ui::script::{FactionEntry, ReputationState};
    let entry = |faction_id, rep_list_id, visible, is_header| FactionEntry {
        faction_id,
        rep_list_id,
        parent_id: 0,
        name: format!("Faction {faction_id}"),
        description: "About".into(),
        standing: 4200,
        standing_id: 5,
        bar_min: 3000,
        bar_max: 9000,
        visible,
        is_header,
        at_war: false,
        can_toggle_at_war: true,
        inactive: false,
    };
    let mut script = extended();
    script.set_reputation(ReputationState {
        entries: vec![
            entry(69, 1, true, false),
            entry(574, 2, false, false),
            entry(469, 3, true, true),
        ],
        watched: Some(1),
    });
    script
        .run(
            r##"
        local name, text, rank, low, high, value, war, toggle, header, collapsed, watched = GetFactionInfoByID(69)
        assert(name == "Faction 69" and text == "About" and rank == 5 and low == 3000 and high == 9000)
        assert(value == 4200 and war == nil and toggle == 1 and header == nil and collapsed == nil and watched == 1)
        -- Unmet: the record's own standing, as ReadFactionData reads it.
        name, _, rank, low, high, value, war, toggle, header, collapsed, watched = GetFactionInfoByID("574.9")
        assert(name == "Faction 574" and rank == 5 and low == 3000 and high == 9000 and value == 4200)
        assert(war == nil and toggle == 1 and header == nil and watched == nil)
        -- A header answers all eleven, with its header flag.
        name, _, _, _, _, _, _, _, header, collapsed = GetFactionInfoByID(469)
        assert(name == "Faction 469" and header == 1 and collapsed == nil)
        assert(GetFactionInfoByID(1) == nil)
        assert(select("#", GetFactionInfoByID(1)) == 0)
        local ok, err = pcall(GetFactionInfoByID, nil)
        assert(not ok and string.find(err, "Usage: GetFactionInfoByID(factionID)", 1, true))
    "##,
        )
        .unwrap();
}

#[test]
fn guid_name_lookups_use_visible_units_then_real_name_replies() {
    use benilla_ui::script::{pfui_host::units, UnitState};
    let script = extended();
    units::set_unit_states(
        script.lua(),
        [(
            5,
            UnitState {
                guid: 5,
                exists: true,
                has_object: true,
                name: Some("Seen".into()),
                ..Default::default()
            },
            0,
        )],
    );
    crate::player_cache::observe_name(script.lua(), 0x777, "Heard", Some("Mage"), 0, 1).unwrap();
    script
        .run(
            r#"
        local name, realm = UnitNameFromGUID("0x0000000000000005")
        assert(name == "Seen" and realm == "")
        name, realm = UnitNameFromGUID("0x00000777")
        assert(name == "Heard" and realm == "")
        local _, class, _, _, sex, cached = GetPlayerInfoByGUID("0x0000000000000777")
        assert(class == "MAGE" and sex == 3 and cached == "Heard")
        assert(UnitNameFromGUID("0x0000000000000999") == nil and GetPlayerInfoByGUID("0x0000000000000999") == nil)
        assert(UnitNameFromGUID("junk") == nil and not pcall(GetPlayerInfoByGUID, nil))
        assert(not pcall(UnitNameFromGUID))
        -- The session's names answer by name whether or not the persistent cache is on.
        assert(not C_PlayerCache.IsEnabled())
        assert(select(8, C_PlayerCache.GetPlayerInfoByName("heard")) == "0x0000000000000777")
    "#,
        )
        .unwrap();
}

#[test]
fn packed_locations_unpack_to_the_slots_the_snapshot_publishes() {
    let script = extended();
    script
        .run(
            r#"
        assert(ITEM_INVENTORY_LOCATION_PLAYER == 1048576)
        local worn = EquipmentManager_GetLocationData(1048583) -- 0x100007
        assert(worn.isPlayer and not worn.isBags and not worn.isBank and worn.slot == 7 and worn.bag == nil)
        local bag = EquipmentManager_GetLocationData(3146245)
        assert(bag.isPlayer and bag.isBags and not bag.isBank and bag.bag == 2 and bag.slot == 5)
        local bank = EquipmentManager_GetLocationData(4194307)
        assert(bank.isBank and not bank.isBags and not bank.isPlayer and bank.slot == 3)
        local bankbag = EquipmentManager_GetLocationData(6291713)
        assert(bankbag.isBank and bankbag.isBags and bankbag.bag == 5 and bankbag.slot == 1)
        local none = EquipmentManager_GetLocationData(-1)
        assert(not none.isPlayer and not none.isBank and not none.isBags)
    "#,
        )
        .unwrap();
}

#[test]
fn stock_font_colours_gain_colour_methods_before_an_addon_loads() {
    let script = extended();
    script
        .run("NORMAL_FONT_COLOR = { r = 1, g = .82, b = 0 }; OTHER_TABLE = { r = 1 }")
        .unwrap();
    drop(benilla_ui::script::pfui_host::addon_scope(script.lua(), "pfUI").unwrap());
    script
        .run(
            r#"
        local r, g, b, a = NORMAL_FONT_COLOR:GetRGBA()
        assert(r == 1 and g == .82 and b == 0 and a == 1)
        assert(WHITE_FONT_COLOR:GetRGB() == 1 and OTHER_TABLE.GetRGB == nil)
        assert(INTERFACE_VERSION == 11200 and EQUIPMENT_MANAGER == "Equipment Manager")
    "#,
        )
        .unwrap();
}

#[test]
fn slot_candidates_filter_carried_items_by_inventory_type_and_hand() {
    use benilla_ui::script::{
        pfui_host::items::{self, Instance},
        ContainerSlot, ContainerState, ItemTemplateView,
    };
    let mut script = extended();
    // 13 one-hand, 17 two-hand, 22 off-hand only, 14 shield, 11 ring; 99 is not cached.
    let kinds = [(1, 13), (2, 17), (3, 22), (4, 14), (5, 11)];
    for (id, inventory_type) in kinds {
        script.set_item_template(
            id,
            ItemTemplateView {
                inventory_type,
                ..Default::default()
            },
        );
    }
    let ids = [1, 2, 3, 4, 5, 99];
    script.set_container(
        1,
        Some(ContainerState {
            num_slots: 8,
            slots: ids
                .iter()
                .enumerate()
                .map(|(index, id)| {
                    (
                        index as u32 + 1,
                        ContainerSlot {
                            item_id: *id,
                            count: 1,
                            link: Some(format!("|Hitem:{id}:0:0:0|h[Item]|h")),
                            ..Default::default()
                        },
                    )
                })
                .collect(),
            ..Default::default()
        }),
    );
    items::set_instances(
        script.lua(),
        ids.iter().enumerate().map(|(index, id)| {
            (
                (1, index as u32 + 1),
                Instance {
                    guid: 100 + u64::from(*id),
                    item_id: *id,
                    count: 1,
                    uses: 1,
                    bound: false,
                    name: None,
                },
            )
        }),
    );
    script
        .run(
            r#"
        local function ids(slot)
          local found, count = {}, 0
          local result = {}
          assert(GetInventoryItemsForSlot(slot, result) == result)
          for location, link in pairs(result) do
            local data = EquipmentManager_GetLocationData(location)
            assert(data.isBags and data.bag == 1 and GetContainerItemLink(1, data.slot) == link)
            found[tonumber(link:match("item:(%d+)"))] = true
            count = count + 1
          end
          return found, count
        end
        local main, mainCount = ids(16)
        assert(mainCount == 2 and main[1] and main[2])
        local off, offCount = ids(17)
        assert(offCount == 3 and off[1] and off[3] and off[4])
        local ring, ringCount = ids(12)
        assert(ringCount == 1 and ring[5])
        assert(select(2, ids(1)) == 0 and select(2, ids(0)) == 0 and select(2, ids(20)) == 0)
        assert(not pcall(GetInventoryItemsForSlot, 16))
    "#,
        )
        .unwrap();
}

#[test]
fn repair_cost_and_mail_links_read_the_stock_feeds() {
    use benilla_ui::script::{ContainerSlot, ContainerState, MailInboxRow, MailState, RepairCosts};
    let mut script = extended();
    script.set_repair_costs(RepairCosts {
        equipped: [(5, 1234)].into(),
        ..Default::default()
    });
    script.set_mail(Some(MailState {
        inbox: vec![
            MailInboxRow {
                item_id: 2589,
                item_name: Some("Linen Cloth".into()),
                item_quality: Some(1),
                ..Default::default()
            },
            MailInboxRow::default(),
            MailInboxRow {
                item_id: 4306,
                ..Default::default()
            },
        ],
        open: true,
    }));
    let link = "|cffffffff|Hitem:2589:0:0:0|h[Linen Cloth]|h|r";
    script.set_container(
        0,
        Some(ContainerState {
            num_slots: 16,
            slots: [(
                1,
                ContainerSlot {
                    item_id: 2589,
                    count: 3,
                    link: Some(link.into()),
                    ..Default::default()
                },
            )]
            .into(),
            ..Default::default()
        }),
    );
    script
        .run(
            r#"
        assert(GetInventoryItemRepairCost(5) == 1234 and GetInventoryItemRepairCost(6) == 0)
        assert(GetInventoryItemRepairCost(0) == 0 and GetInventoryItemRepairCost(20) == 0)
        local link, id = GetInboxItemLink(1)
        assert(link == "|cffffffff|Hitem:2589:0:0:0|h[Linen Cloth]|h|r" and id == 2589)
        assert(GetInboxItemLink(1, 1) == link and GetInboxItemLink(1, 2) == nil)
        assert(GetInboxItemLink(2) == nil and GetInboxItemLink(9) == nil and GetInboxItemLink(0) == nil)
        assert(GetInboxItemLink(3) == nil, "a name still in flight builds no link")
        assert(GetInboxItemID(1) == 2589 and GetInboxItemID(2) == nil and GetInboxItemID(3) == 4306)
        assert(GetSendMailItemLink() == nil)
        PickupContainerItem(0, 1)
        ClickSendMailItemButton()
        link, id = GetSendMailItemLink()
        assert(link == GetContainerItemLink(0, 1) and id == 2589, tostring(link))
        assert(GetSendMailItemLink(2) == nil and select('#', GetSendMailItemLink(2)) == 0)
        assert(GetSendMailItemLink('x') == link and GetInboxItemLink(1, 'x') ~= nil)
        assert(select('#', GetInboxItemLink(2)) == 0 and select('#', GetInboxItemLink(1, 2)) == 0)
        assert(not pcall(GetInboxItemLink) and not pcall(GetActionInfo, 'x'))
        assert(not pcall(GetInventoryItemID, 'player') and not pcall(GetInventoryItemID, {}, 1))
        assert(GetInventoryItemID('player', 0) == nil)
        assert(not pcall(GetInventoryItemDurability) and not pcall(GetInventoryItemRepairCost, 'x'))
        assert(CreateSimpleTextureMarkup("Interface\\Icons\\X", 24) == "|TInterface\\Icons\\X:24:24|t")
    "#,
        )
        .unwrap();
}

#[test]
fn auction_and_trade_item_ids_read_their_slots() {
    use benilla_ui::script::{ContainerSlot, ContainerState};
    let mut script = extended();
    script.set_container(
        0,
        Some(ContainerState {
            num_slots: 16,
            slots: [(
                1,
                ContainerSlot {
                    item_id: 2598,
                    count: 1,
                    link: Some("|cffffffff|Hitem:2598:0:0:0|h[Formula]|h|r".into()),
                    ..Default::default()
                },
            )]
            .into(),
            ..Default::default()
        }),
    );
    script
        .run(
            r#"
        assert(GetAuctionSellItemID() == nil)
        assert(GetAuctionItemID("list", 1) == nil)
        assert(GetTradePlayerItemID(1) == nil and GetTradeTargetItemID(1) == nil)
        PickupContainerItem(0, 1)
        ClickAuctionSellItemButton()
        assert(GetAuctionSellItemID() == 2598, tostring(GetAuctionSellItemID()))
    "#,
        )
        .unwrap();
}

#[test]
fn unit_speed_reads_the_fed_mover_and_zeroes_an_unseen_unit() {
    use benilla_ui::script::{pfui_host::player_stats, UnitGuids};
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: 5,
        ..Default::default()
    });
    player_stats::set_speeds(script.lua(), [(3, [7.0, 7.0, 4.722_222])]);
    script
        .run(
            r#"
        local current, run, flight, swim = GetUnitSpeed("player")
        assert(current == 7 and run == 7 and flight == 0 and math.abs(swim - 4.7222) < .001)
        current, run, flight, swim = GetUnitSpeed("target")
        assert(current == 0 and run == 0 and flight == 0 and swim == 0)
        assert(GetUnitSpeed("nonsense") == 0)
        local ok, err = pcall(GetUnitSpeed, nil)
        assert(not ok and err == 'Usage: GetUnitSpeed("unit")')
    "#,
        )
        .unwrap();
    player_stats::set_speeds(script.lua(), [(3, [0.0, 14.0, 4.722_222])]);
    script
        .run("local current, run = GetUnitSpeed('player') assert(current == 0 and run == 14)")
        .unwrap();
}

#[test]
fn hyperlink_compare_draws_the_worn_counterpart_and_reanchoring_keeps_the_text() {
    use benilla_ui::script::{InvSlotView, InventorySlots, ItemTemplateView};
    let mut script = extended();
    // 11 is a ring: two candidate slots. 99 is equippable with nothing worn; 50 is not cached.
    for (id, name, inventory_type) in [
        (1, "Offered Ring", 11),
        (2, "Worn Ring", 11),
        (3, "Other Ring", 11),
        (99, "Helm", 1),
        (20, "Offered Sword", 13),
        (21, "Offered Shield", 14),
        (22, "Worn Staff", 17),
        (23, "Worn Dagger", 13),
    ] {
        script.set_item_template(
            id,
            ItemTemplateView {
                name: name.into(),
                class: 4,
                inventory_type,
                ..Default::default()
            },
        );
    }
    let mut slots: InventorySlots = Default::default();
    for (slot, id, name) in [
        (11, 2, "Worn Ring"),
        (12, 3, "Other Ring"),
        (16, 22, "Worn Staff"),
    ] {
        slots[slot] = Some(InvSlotView {
            item_id: id,
            name: Some(name.into()),
            quality: 1,
            ..Default::default()
        });
    }
    script.set_inventory_slots(slots);
    script
        .run(
            r#"
        CURRENTLY_EQUIPPED = "Currently Equipped"
        UIParent = CreateFrame("Frame", "UIParent")
        local owner = CreateFrame("Frame", "CompareOwner", UIParent)
        local tip = CreateFrame("GameTooltip", "CompareTip", UIParent, "TestTooltipTemplate")
        local function lines()
          return CompareTipTextLeft1:GetText(), CompareTipTextLeft2:GetText()
        end
        tip:SetOwner(owner, "ANCHOR_RIGHT")
        assert(tip:SetHyperlinkCompareItem("|cffffffff|Hitem:1:0:0:0|h[Offered Ring]|h|r", 1, true) == 1)
        local header, name = lines()
        assert(header == "Currently Equipped" and name == "Worn Ring", tostring(header) .. tostring(name))
        tip:SetAnchorType("ANCHOR_RIGHT", 30, 4)
        local point, relative, relativePoint, x, y = tip:GetPoint(1)
        -- Offsets are kept in layout units, as the reference keeps them: equal to a float's step.
        local function near(a, b) return math.abs(a - b) < .001 end
        assert(point == "BOTTOMLEFT" and relative == owner and relativePoint == "TOPRIGHT" and near(x, 30) and near(y, 4))
        assert(select(2, lines()) == "Worn Ring" and tip:GetAnchorType() == "ANCHOR_RIGHT")
        -- The cursor mode clears the points (the per-frame step places it); an unknown name is
        -- ANCHOR_LEFT; the type must be a string.
        tip:SetAnchorType("anchor_cursor", 9, 9)
        assert(tip:GetAnchorType() == "ANCHOR_CURSOR" and tip:GetNumPoints() == 0)
        tip:SetAnchorType("ANCHOR_SIDEWAYS")
        point, relative, relativePoint, x, y = tip:GetPoint(1)
        assert(tip:GetAnchorType() == "ANCHOR_LEFT" and point == "BOTTOMRIGHT" and relativePoint == "TOPLEFT" and near(x, 0))
        local ok, err = pcall(tip.SetAnchorType, tip, nil)
        assert(not ok and string.find(err, "Usage: GameTooltip:SetAnchorType( anchorType [,Xoffset] [,Yoffset] )", 1, true), err)
        tip:SetOwner(owner, "ANCHOR_RIGHT")
        assert(tip:SetHyperlinkCompareItem(1, 2) == 1 and select(2, lines()) == "Other Ring")
        tip:SetOwner(owner, "ANCHOR_RIGHT")
        assert(tip:SetHyperlinkCompareItem("item:1", 3) == nil and tip:SetHyperlinkCompareItem("item:1", 0) == nil)
        assert(tip:SetHyperlinkCompareItem("item:99") == nil, "nothing is worn in that slot")
        assert(tip:SetHyperlinkCompareItem("item:50") == nil and tip:SetHyperlinkCompareItem("junk") == nil)
        local ok, err = pcall(tip.SetHyperlinkCompareItem, tip, nil)
        assert(not ok and string.find(err, "Usage: GameTooltip:SetHyperlinkCompareItem", 1, true), err)
        -- A one-hander with the main hand alone filled compares against it at offset 1 only; a
        -- shield falls back to the worn two-hander. No class filter: a staff answers a shield.
        assert(tip:SetHyperlinkCompareItem("item:20") == 1 and select(2, lines()) == "Worn Staff")
        assert(tip:SetHyperlinkCompareItem("item:20", 2) == nil)
        assert(tip:SetHyperlinkCompareItem("item:21") == 1 and select(2, lines()) == "Worn Staff")
        local unowned = CreateFrame("GameTooltip", "UnownedTip", UIParent, "TestTooltipTemplate")
        unowned:SetAnchorType("ANCHOR_RIGHT", 1, 1)
        assert(unowned:GetNumPoints() == 0)
        assert(unowned:GetOwner() == nil)
        assert(tip:GetOwner() == owner)
        tip:Show()
        tip:Hide()
        assert(tip:GetOwner() == nil, "a hide drops the owner")
    "#,
        )
        .unwrap();
}

#[test]
fn a_widgets_index_answers_a_call_as_the_references_function_does() {
    let script = extended();
    script
        .run(
            r#"
        UIParent = CreateFrame("Frame", "UIParent")
        local function check(object, method)
          local found = getmetatable(object).__index(object, method)
          assert(found ~= nil and found == object[method], method)
          assert(getmetatable(object).__index(object, "NoSuchMethod") == nil)
        end
        local plain = CreateFrame("Frame", nil, UIParent)
        check(plain, "Show")
        local button = CreateFrame("Button", nil, UIParent)
        check(button, "Enable")
        check(button, "Show")
        check(CreateFrame("CheckButton", nil, UIParent), "Show")
        check(plain:CreateTexture(), "SetTexCoord")
        check(plain:CreateFontString(), "SetText")
    "#,
        )
        .unwrap();
}

#[test]
fn a_pool_reset_returns_a_frame_to_defaults() {
    let script = extended();
    script
        .run(
            r#"
        UIParent = CreateFrame("Frame", "UIParent")
        local f = CreateFrame("Button", "PooledButton", UIParent)
        f:SetScript("OnUpdate", function() end)
        f:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 5, 7)
        f:SetWidth(20); f:SetHeight(30); f:SetAlpha(.5); f:SetScale(2)
        f:EnableMouse(true); f:Disable(); f:LockHighlight(); f:SetButtonState("PUSHED", 1)
        f:SetPropagateMouseMotion(true)

        f:ClearPointsOffset()
        local _, _, _, x, y = f:GetPoint(1)
        assert(f:GetNumPoints() == 1 and x == 0 and y == 0)

        f:SetToDefaults()
        assert(f:GetNumPoints() == 0 and f:GetWidth() == 0 and f:GetHeight() == 0)
        assert(f:GetAlpha() == 1 and f:GetScale() == 1)
        assert(not f:IsMouseEnabled() and f:IsEnabled() and f:GetButtonState() == "NORMAL")
        assert(f:GetScript("OnUpdate") == nil)

        local t = f:CreateTexture(nil, "ARTWORK")
        t:SetPoint("CENTER", f); t:SetWidth(4); t:SetAlpha(.25)
        t:SetToDefaults()
        assert(t:GetNumPoints() == 0 and t:GetAlpha() == 1)
        local fs = f:CreateFontString(nil, "ARTWORK")
        fs:SetPoint("CENTER", f)
        fs:SetMaxLines(1)
        assert(fs:GetMaxLines() == 1)
        fs:SetToDefaults()
        assert(fs:GetNumPoints() == 0 and fs:GetMaxLines() == 0)

        local pool = { Release = function(self, a, b) return self, a, b end }
        local this, a, b = securecallmethod(pool, "Release", 1, nil)
        assert(this == pool and a == 1 and b == nil)
    "#,
        )
        .unwrap();
}

#[test]
fn coin_strings_follow_classicapis_coin_text() {
    let script = extended();
    let coins: (String, String, String, String) = script
        .eval(
            r#"return GetCoinTextureString(123456), GetCoinTextureString(0),
                GetCoinTextureString(500, 24.7), GetCoinTextureString(-3.2)"#,
        )
        .unwrap();
    let sheet = "Interface\\MoneyFrame\\UI-MoneyIcons";
    assert_eq!(
        coins.0,
        format!(
            "12|T{sheet}:14:14:2:0:4:1:0:1:0:1|t 34|T{sheet}:14:14:2:0:4:1:1:2:0:1|t \
             56|T{sheet}:14:14:2:0:4:1:2:3:0:1|t"
        )
    );
    assert_eq!(coins.1, format!("0|T{sheet}:14:14:2:0:4:1:2:3:0:1|t"));
    assert_eq!(coins.2, format!("5|T{sheet}:24:24:2:0:4:1:1:2:0:1|t"));
    assert_eq!(coins.3, coins.1);
    script
        .run(
            r#"
        assert(GetCoinText(123456) == "12 Gold, 34 Silver, 56 Copper")
        assert(GetCoinText(10005.9, "/") == "1 Gold/5 Copper")
        assert(GetCoinText(0) == "" and GetCoinText(-5) == "")
        assert(C_CurrencyInfo.GetCoinText == GetCoinText)
        assert(C_CurrencyInfo.GetCoinTextureString == GetCoinTextureString)
        GOLD_AMOUNT = "%d g"
        assert(GetCoinText(20000) == "2 g")
        GOLD_AMOUNT = nil
        for _, f in ipairs({ GetCoinText, GetCoinTextureString }) do
          local ok, err = pcall(f, "x")
          assert(not ok and string.find(err, "^Usage: GetCoin"), err)
        end
    "#,
        )
        .unwrap();
}

/// `gxResolution` answers the window's real pixels once the host has fed them, and the stock
/// string before; every other CVar is untouched.
#[test]
fn the_resolution_query_answers_the_windows_real_pixels() {
    let script = extended();
    // The host registers the reference's CVars; an unregistered name raises, as 1.12.1's does.
    script.register_cvars([("gxResolution", "1024x768"), ("uiScale", "1.0")]);
    let stock: Option<String> = script.eval(r#"return GetCVar("gxResolution")"#).unwrap();
    crate::display::set_window_pixels(script.lua(), 2880, 1800).unwrap();
    let (fed, cased, other): (String, String, Option<String>) = script
        .eval(r#"return GetCVar("gxResolution"), GetCVar("GXRESOLUTION"), GetCVar("uiScale")"#)
        .unwrap();
    assert_eq!(fed, "2880x1800");
    assert_eq!(cased, "2880x1800");
    assert_eq!(
        other,
        script
            .eval::<Option<String>>(r#"return GetCVar("uiScale")"#)
            .unwrap()
    );
    crate::display::set_window_pixels(script.lua(), 0, 0).unwrap();
    assert_eq!(
        script
            .eval::<Option<String>>(r#"return GetCVar("gxResolution")"#)
            .unwrap(),
        stock
    );
}

/// A token that names a unit by guid always has a name, `UNKNOWNOBJECT` when nothing is held for
/// it; only a token that names nobody answers nil. pfUI's tooltip resolves a token from a guid
/// and passes the name straight to `gsub`.
#[test]
fn a_named_but_unheld_unit_reads_as_unknown_and_nobody_as_nil() {
    use benilla_ui::script::UnitGuids;

    let mut script = extended();
    script.run(r#"UNKNOWNOBJECT = "Unknown""#).unwrap();
    script.set_unit_guids(&UnitGuids {
        player: 1,
        party: [5, 0, 0, 0],
        ..Default::default()
    });
    let (held_by_guid_only, nobody): (Option<String>, Option<String>) = script
        .eval(r#"return (UnitName("party1")), (UnitName("party2"))"#)
        .unwrap();
    assert_eq!(held_by_guid_only.as_deref(), Some("Unknown"));
    assert_eq!(nobody, None);
    // The way pfUI uses it must not raise.
    script
        .run(r#"local name = UnitName(UnitTokenFromGUID("0x0000000000000005")); string.gsub(name, name, "", 1)"#)
        .unwrap();
}

/// ClassicAPI's `C_Spell.DoesSpellExist(spellID)` (`spell/Exists.cpp`): a number, or a numeric
/// string as `lua_isnumber` takes it, naming a record; any other value is false, never an error.
#[test]
fn does_spell_exist_takes_a_number_naming_a_record() {
    let mut script = extended();
    book(&mut script);
    script
        .run(
            r#"
        assert(C_Spell.DoesSpellExist(133) == true and C_Spell.DoesSpellExist("143") == true)
        assert(C_Spell.DoesSpellExist(999999) == false and C_Spell.DoesSpellExist(0) == false)
        assert(C_Spell.DoesSpellExist("Fireball") == false and C_Spell.DoesSpellExist(nil) == false)
        "#,
        )
        .unwrap();
}

/// ClassicAPI's number text (`localization/Numbers.cpp`), with the docs' own examples: the
/// separators and labels are the globals' at the call, and `breakUpLargeNumbers` "0" drops the
/// digit groups.
#[test]
fn number_text_follows_classicapi() {
    let script = extended();
    script
        .run(
            r#"
        LARGE_NUMBER_SEPERATOR, DECIMAL_SEPERATOR = ",", "."
        FIRST_NUMBER_CAP_NO_SPACE, SECOND_NUMBER_CAP_NO_SPACE = "K", "M"
        FIRST_NUMBER_CAP, SECOND_NUMBER = " K", "million"
        local function eq(got, want) assert(got == want, tostring(got) .. " ~= " .. want) end
        eq(BreakUpLargeNumbers(1234567), "1,234,567")
        eq(BreakUpLargeNumbers(1234567.891), "1,234,567")
        eq(BreakUpLargeNumbers(123.456), "123.5")
        eq(BreakUpLargeNumbers(5), "5")
        eq(BreakUpLargeNumbers(-1234567), "-1,234,567")
        eq(BreakUpLargeNumbers(12345678, true), "12.3 million")
        eq(BreakUpLargeNumbers(123456, true), "123,456")
        eq(AbbreviateNumbers(999.9), "999.9")
        eq(AbbreviateNumbers(1234), "1.2K")
        eq(AbbreviateNumbers(12345), "12K")
        eq(AbbreviateNumbers(1999999), "1.9M")
        eq(AbbreviateNumbers(-12345), "-12345")
        eq(AbbreviateNumbers(1234, { breakpointData = { { breakpoint = 100, abbreviation = "h",
            significandDivisor = 10, fractionDivisor = 10, abbreviationIsGlobal = false } } }), "12.3h")
        eq(AbbreviateLargeNumbers(123456), "123 K")
        eq(AbbreviateLargeNumbers(9999), "9,999")
        eq(C_StringUtil.GetDefaultAbbreviationBreakpoints()[8].breakpoint, 1000)
        eq(Constants.MoneyFormattingConstants.GOLD_REWARD_THRESHOLD_TO_HIDE_COPPER, 10)
        assert(not pcall(BreakUpLargeNumbers, "x"))
        SetCVar("breakUpLargeNumbers", "0")
        eq(BreakUpLargeNumbers(1234567), "1234567")
        "#,
        )
        .unwrap();
}

/// ClassicAPI's color-space conversions (`color/Util.cpp`), the CVar bitfield
/// (`cvar/Bitfield.cpp`), `C_Glue.IsOnGlueScreen` in the world, and the widget methods its
/// settings call: `editBox:HasText`, `slider:Set/GetObeyStepOnDrag`.
#[test]
fn color_bitfield_glue_and_widget_helpers_follow_classicapi() {
    let script = extended();
    script
        .run(
            r#"
        local function near(a, b) return math.abs(a - b) < 1e-9 end
        local h, s, v = C_ColorUtil.ConvertRGBToHSV(0, 1, 0)
        assert(h == 120 and s == 1 and v == 1)
        h, s, v = C_ColorUtil.ConvertRGBToHSV(0.5, 0.5, 0.5)
        assert(h == -1 and s == 0 and v == 0.5)
        local r, g, b = C_ColorUtil.ConvertHSVToRGB(240, 1, 1)
        assert(r == 0 and g == 0 and b == 1)
        local hl, sl, l = C_ColorUtil.ConvertHSVToHSL(120, 1, 1)
        assert(hl == 120 and sl == 1 and l == 0.5)
        local hv, sv, vv = C_ColorUtil.ConvertHSLToHSV(120, 1, 0.5)
        assert(hv == 120 and sv == 1 and vv == 1)
        r, g, b = C_ColorUtil.ConvertHSLToRGB(0, 1, 0.5)
        assert(near(r, 1) and near(g, 0) and near(b, 0))
        assert(not pcall(C_ColorUtil.ConvertRGBToHSV, 1, "x", 0))

        RegisterCVar("myAddonFlags", "\002")
        assert(C_CVar.SetCVarBitfield("myAddonFlags", 1, true) == true)
        assert(C_CVar.SetCVarBitfield("myAddonFlags", 5, true) == true)
        assert(GetCVar("myAddonFlags") == "\002Q")
        assert(C_CVar.GetCVarBitfield("myAddonFlags", 5) == true)
        assert(C_CVar.GetCVarBitfield("myAddonFlags", 2) == false)
        assert(C_CVar.SetCVarBitfield("myAddonFlags", 1, false) == true and GetCVar("myAddonFlags") == "\002P")
        assert(C_CVar.GetCVarBitfield("noSuchCVar", 1) == nil)
        assert(C_CVar.GetCVarBitfield("myAddonFlags", 1525) == nil)
        assert(C_CVar.GetCVarBitfield("myAddonFlags", 1524) == false)
        assert(C_CVar.SetCVarBitfield("noSuchCVar", 1, true) == false)

        assert(C_Glue.IsOnGlueScreen() == false)
        local box = CreateFrame("EditBox")
        assert(box:HasText() == false)
        box:SetText("x")
        assert(box:HasText() == true)
        -- The caret is a byte offset; the UTF-8 getter counts characters.
        box:SetText("Zo\195\171x")
        box:SetCursorPosition(4)
        assert(box:GetCursorPosition() == 4 and box:GetUTF8CursorPosition() == 3)
        box:SetCursorPosition(3)
        assert(box:GetCursorPosition() == 2 and box:GetUTF8CursorPosition() == 2, "a character's start")
        box:SetCursorPosition(99)
        assert(box:GetCursorPosition() == 5 and box:GetUTF8CursorPosition() == 4)
        box:SetCursorPosition("1")
        assert(box:GetCursorPosition() == 1)
        assert(not pcall(box.SetCursorPosition, box))
        box:HighlightText(0, 2)
        local caret = box:GetCursorPosition()
        box:ClearHighlightText()
        assert(box:GetCursorPosition() == caret, "the caret stays")
        local slider = CreateFrame("Slider", "TestSlider")
        assert(slider:GetObeyStepOnDrag() == true)
        slider:SetObeyStepOnDrag(false)
        assert(slider:GetObeyStepOnDrag() == false)
        local ok, err = pcall(slider.SetObeyStepOnDrag, slider)
        assert(not ok and string.find(err, "Usage: TestSlider:SetObeyStepOnDrag(obeyStepOnDrag)", 1, true), err)
        "#,
        )
        .unwrap();
}

/// `IsFalling([unit])` and `IsSwimming([unit])` (`unit/State.cpp`): the flags of the unit named, the
/// player's with none, `false` for one out of view or a token that names nobody, and the usage for
/// a value that is no token.
#[test]
fn the_movement_getters_take_a_unit() {
    use benilla_ui::script::live::LiveAsk;
    use benilla_ui::script::pfui_host::units::{MoveFlagsQuery, MOVEFLAG_SWIMMING};
    use benilla_ui::script::{CallHost, CallTail, ScriptCall, UnitGuids};
    /// The player (3) falls, the target (5) swims.
    struct Moving;
    impl CallHost for Moving {
        fn apply(&mut self, _: &mut UiScript, _: ScriptCall) -> Option<CallTail> {
            None
        }
        fn read_live(&mut self, ask: &mut LiveAsk<'_>) -> bool {
            ask.answer(|q: &MoveFlagsQuery| {
                Some(match q.0 {
                    3 => Some(0x2000),
                    5 => Some(MOVEFLAG_SWIMMING),
                    _ => None,
                })
            })
        }
    }
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: 5,
        held: [(3, 0), (5, 0)].into(),
        ..Default::default()
    });
    script
        .hosted(&mut Moving, |s| {
            s.run(
                r#"
        assert(IsFalling() == true and IsSwimming() == false)
        assert(IsFalling("player") == true and IsSwimming("player") == false)
        assert(IsFalling("target") == false and IsSwimming("target") == true)
        assert(IsSwimming("mouseover") == false and IsSwimming("nobody") == false)
        assert(IsSwimming(5) == false)
        local ok, err = pcall(IsSwimming, {})
        assert(not ok and string.find(err,
          "bad argument #1 to '?' (Usage: local result = IsSwimming([unit]))", 1, true), err)
        "#,
            )
        })
        .unwrap();
}

/// ClassicAPI's `IsSwimming()` (`unit/State.cpp`: the player's `MOVEFLAG_SWIMMING`) and
/// `GetSheathState()` (`unit/Sheath.cpp`: the sheath state plus one, 1 before the world).
#[test]
fn swimming_and_sheath_read_the_player() {
    use benilla_ui::script::{pfui_host::units, UnitGuids};
    let mut script = extended();
    script
        .run("assert(IsSwimming() == false and GetSheathState() == 1)")
        .unwrap();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        ..Default::default()
    });
    units::set_player_move_flags(script.lua(), 0x0020_0001);
    let raw = |sheath| units::RawUnit {
        health: Some(10),
        form: 0,
        mount_display: 0,
        sheath,
        stealthed: false,
        stand_state: 0,
        channel_spell: 0,
        channel_object: 0,
        auras: vec![],
        applications: vec![],
    };
    units::set_raw_units(script.lua(), [(3, raw(2))]);
    script
        .run("assert(IsSwimming() == true and GetSheathState() == 3)")
        .unwrap();
    units::set_player_move_flags(script.lua(), 0x1);
    units::set_raw_units(script.lua(), [(3, raw(7))]);
    script
        .run("assert(IsSwimming() == false and GetSheathState() == 1)")
        .unwrap();
}

/// ClassicAPI's `GetShapeshiftForm` (`unit/ShapeshiftForm.cpp`) over the stance bar and the form
/// byte, and `IsEquippedItemType` (`item/Equipment.cpp`) over the worn items: a key or a location
/// name compares inventory types, else the class name or either subclass name; a broken item
/// does not count.
#[test]
fn shapeshift_form_and_equipped_item_type_follow_classicapi() {
    use benilla_ui::script::{
        pfui_host::units, InvSlotView, InventorySlots, ItemTemplateView, ShapeshiftFormView,
        UnitGuids,
    };
    let mut script = extended();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        held: std::collections::HashMap::from([(3, 0)]),
        ..Default::default()
    });
    let form = |active| ShapeshiftFormView {
        spell_id: 1,
        texture: None,
        name: "Stance".into(),
        active,
        castable: true,
        cooldown: None,
    };
    let raw = |form| units::RawUnit {
        health: Some(10),
        form,
        mount_display: 0,
        sheath: 0,
        stealthed: false,
        stand_state: 0,
        channel_spell: 0,
        channel_object: 0,
        auras: vec![],
        applications: vec![],
    };
    script.set_shapeshift_forms(vec![form(false), form(true), form(false)]);
    units::set_raw_units(script.lua(), [(3, raw(0))]);
    script
        .run(
            "assert(GetShapeshiftForm() == 2 and GetShapeshiftForm(true) == 0)
             assert(GetShapeshiftForm(1) == 0 and GetShapeshiftForm('yes') == 0)
             assert(GetShapeshiftForm(nil) == 2 and GetShapeshiftForm(0) == 2)
             assert(GetShapeshiftForm('0') == 2 and GetShapeshiftForm('off') == 2)",
        )
        .unwrap();
    script.set_shapeshift_forms(vec![form(false), form(false)]);
    units::set_raw_units(script.lua(), [(3, raw(5))]);
    script
        .run("assert(GetShapeshiftForm() == 3 and GetShapeshiftForm(true) == 3)")
        .unwrap();

    script.set_item_template(
        2129,
        ItemTemplateView {
            name: "Large Round Shield".into(),
            quality: 1,
            inventory_type: 14,
            item_type: Some("Armor".into()),
            item_sub_type: Some("Shields".into()),
            sub_class_display: Some("Shield".into()),
            ..Default::default()
        },
    );
    let mut worn: InventorySlots = Default::default();
    worn[17] = Some(InvSlotView {
        item_id: 2129,
        name: Some("Large Round Shield".into()),
        link: Some("|cffffffff|Hitem:2129:0:0:0|h[Large Round Shield]|h|r".into()),
        quality: 1,
        durability: Some((10, 40)),
        ..Default::default()
    });
    script.set_inventory_slots(worn.clone());
    script
        .run(
            r#"INVTYPE_SHIELD = "Off Hand"
        assert(IsEquippedItemType("INVTYPE_SHIELD") == 1 and IsEquippedItemType("off hand") == 1)
        assert(IsEquippedItemType("Shields") == 1 and IsEquippedItemType("armor") == 1)
        assert(IsEquippedItemType("shield") == 1, "the short display name counts too")
        assert(IsEquippedItemType("INVTYPE_HEAD") == nil and IsEquippedItemType("Plate") == nil)
        assert(not pcall(IsEquippedItemType, "") and not pcall(IsEquippedItemType))"#,
        )
        .unwrap();
    worn[17].as_mut().unwrap().durability = Some((0, 40));
    script.set_inventory_slots(worn);
    script
        .run(r#"assert(IsEquippedItemType("Shields") == nil, "a broken item does not count")"#)
        .unwrap();
}

/// ClassicAPI's `GetCurrentKeyBoardFocus()`: the focused edit box, nil when none holds the focus.
#[test]
fn keyboard_focus_is_the_focused_edit_box() {
    let script = extended();
    script
        .run(
            r#"
        assert(GetCurrentKeyBoardFocus() == nil)
        local box = CreateFrame("EditBox", "FocusTestBox")
        box:SetFocus()
        assert(GetCurrentKeyBoardFocus() == box)
        box:ClearFocus()
        assert(GetCurrentKeyBoardFocus() == nil)
        "#,
        )
        .unwrap();
}

/// An action slot stands for its macro's shown spell (`FUN_ACTION_SLOT_TO_SPELL`, which every
/// action reader goes through), so a locked school runs on the macro's button too.
#[test]
fn a_macro_slot_stands_for_its_spell() {
    use benilla_ui::script::{ActionSlot, MacroState, MacroView};
    let mut script = extended();
    book(&mut script);
    script.set_macros(MacroState::from_scopes(
        vec![MacroView {
            name: "burn".into(),
            body: "/cast Fireball(Rank 1)".into(),
            id: 1,
            ..Default::default()
        }],
        Vec::new(),
    ));
    script.run(r#"SLASH_CAST1 = "/cast""#).unwrap();
    script.derive_macro_bindings(|_, _| true);
    script.set_action(
        5,
        Some(ActionSlot {
            kind: 0x40,
            action: 1,
            ..Default::default()
        }),
    );
    script.tick(1.0);
    super::school_lockout(script.lua(), 0, 4.0);
    script.tick(0.5);
    script
        .run(
            r#"
        assert(C_ActionBar.GetSpell(5) == 133, tostring(C_ActionBar.GetSpell(5)))
        local info = C_ActionBar.GetActionLossOfControlCooldownInfo(5)
        assert(info.isActive and info.startTime == 1 and info.duration == 4, tostring(info.duration))
        assert(C_ActionBar.GetActionLossOfControlCooldownDuration(5):GetTotalDuration() == 4)
        -- An empty slot has a table of zeros, a slot past the bars nothing at all.
        assert(C_ActionBar.GetActionLossOfControlCooldownInfo("6").isActive == false)
        assert(C_ActionBar.GetActionLossOfControlCooldownInfo(360).isActive == false)
        assert(select('#', C_ActionBar.GetActionLossOfControlCooldownInfo(361)) == 0)
        assert(select('#', C_ActionBar.GetActionLossOfControlCooldownDuration(0)) == 0)
        local ok, err = pcall(C_ActionBar.GetActionLossOfControlCooldownInfo)
        assert(not ok and string.find(err, "`GetActionLossOfControlCooldownInfo'", 1, true), err)
    "#,
        )
        .unwrap();
}

/// ClassicAPI's `C_ActionBar.GetSpell(actionID)` (`action/Info.cpp`): a spell slot's own spell, an
/// item slot's on-use spell, 0 for an empty slot or one outside 1-120.
#[test]
fn action_bar_get_spell_reads_the_slot() {
    use benilla_ui::script::{pfui_host::items, ActionSlot};
    let mut script = extended();
    book(&mut script);
    script.set_action(
        1,
        Some(ActionSlot {
            kind: 0x00,
            action: 133,
            ..Default::default()
        }),
    );
    script.set_action(
        2,
        Some(ActionSlot {
            kind: 0x80,
            action: 6948,
            ..Default::default()
        }),
    );
    items::set_use_spell(script.lua(), 6948, 8690);
    script
        .run(
            r#"
        assert(C_ActionBar.GetSpell(1) == 133)
        -- An item slot answers only once the item's record is cached.
        assert(C_ActionBar.GetSpell(2) == 0)
        "#,
        )
        .unwrap();
    script.set_item_template(
        6948,
        benilla_ui::script::ItemTemplateView {
            name: "Hearthstone".into(),
            ..Default::default()
        },
    );
    script
        .run(
            r#"
        assert(C_ActionBar.GetSpell(2) == 8690)
        assert(C_ActionBar.GetSpell(3) == 0 and C_ActionBar.GetSpell(0) == 0)
        assert(C_ActionBar.GetSpell(121) == 0 and not pcall(C_ActionBar.GetSpell, "x"))
        assert(C_ActionBar.GetSpell("1.9") == 133)
        "#,
        )
        .unwrap();
}

/// ClassicAPI's event callbacks (`event/Callback.cpp`) and function containers
/// (`event/FunctionContainer.cpp`): after the frames' OnEvent, the global callbacks, then the
/// frames', then for MINIMAP_PING the sender's unit; owner first, no event name; a change made
/// while firing applies after it; containers match by identity; UnregisterEvent drops a frame's.
#[test]
fn event_callbacks_follow_classicapi() {
    use benilla_ui::script::ScriptValue;
    let mut script = extended();
    script
        .run(
            r#"
        SEEN = {}
        local function log(s) table.insert(SEEN, s) end
        local listener = CreateFrame("Frame", "PingFrame")
        listener:RegisterEvent("MINIMAP_PING")
        listener:SetScript("OnEvent", function() log("frame:" .. event) end)
        local plain = function(owner, unit, x) log("plain:" .. tostring(owner) .. ":" .. tostring(unit) .. ":" .. tostring(x)) end
        RegisterEventCallback("MINIMAP_PING", plain)
        RegisterEventCallback("MINIMAP_PING", plain)
        CB = C_FunctionContainers.CreateCallback(function() log("container") end)
        RegisterEventCallback("minimap_ping", CB)
        RegisterEventCallback("MINIMAP_PING", CB)
        listener:RegisterEventCallback("MINIMAP_PING", function(owner) log("own:" .. owner:GetName()) end)
        RegisterUnitEventCallback("MINIMAP_PING", function() log("party1") end, "PARTY1")
        RegisterUnitEventCallback("MINIMAP_PING", function() log("party2") end, "party2")
        RegisterEventCallback("MINIMAP_PING", function()
            log("adder")
            RegisterEventCallback("MINIMAP_PING", function() log("late") end)
        end)
        local function fails(f, ...) local ok, err = pcall(f, unpack(arg)) return not ok and err end
        assert(string.find(fails(RegisterEventCallback, "PLAYER_LOGIN", plain), 'RegisterEventCallback Attempt to register unknown event "PLAYER_LOGIN"', 1, true))
        assert(string.find(fails(RegisterEventCallback, "MINIMAP_PING", 5), "invalid callback", 1, true))
        assert(string.find(fails(RegisterUnitEventCallback, "MINIMAP_PING", plain, "nobody"), "unknown event", 1, true))
        assert(string.find(fails(UnregisterUnitEventCallback, "COMBAT_LOG_EVENT", plain, "player"), 'Attempt to unregister unknown event', 1, true))
        assert(string.find(fails(C_FunctionContainers.CreateCallback, 5), "Usage: C_FunctionContainers.CreateCallback(func)", 1, true))
        assert(C_EventUtils.IsCallbackEvent("combat_log_event") and not C_EventUtils.IsCallbackEvent("PLAYER_LOGIN"))
        "#,
        )
        .unwrap();
    let ping = |script: &mut UiScript| {
        script.fire_event(
            "MINIMAP_PING",
            vec![
                ScriptValue::Str("party1".into()),
                ScriptValue::Number(0.5),
                ScriptValue::Number(0.25),
            ],
        )
    };
    ping(&mut script);
    script
        .run(
            r#"local got = table.concat(SEEN, " ") SEEN = {}
        assert(got == "frame:MINIMAP_PING plain:nil:party1:0.5 plain:nil:party1:0.5 container adder own:PingFrame party1", got)"#,
        )
        .unwrap();
    script
        .run(
            r#"UnregisterEventCallback("MINIMAP_PING", CB)
        CB2 = CB
        PingFrame:UnregisterEvent("MINIMAP_PING")"#,
        )
        .unwrap();
    ping(&mut script);
    script
        .run(
            r#"local got = table.concat(SEEN, " ") SEEN = {}
        assert(got == "plain:nil:party1:0.5 plain:nil:party1:0.5 adder late party1", got)
        local errors = {}
        local old = geterrorhandler()
        seterrorhandler(function(e) table.insert(errors, e) end)
        local c = C_FunctionContainers.CreateCallback(function(owner, ...) assert(arg.n == 0) error("boom") end)
        RegisterEventCallback("COMBAT_LOG_EVENT_UNFILTERED", c)
        CB_C = c"#,
        )
        .unwrap();
    script.fire_event(
        "COMBAT_LOG_EVENT_UNFILTERED",
        vec![ScriptValue::Str("SPELL_DAMAGE".into())],
    );
    script
        .run(
            r#"assert(CB_C:IsCancelled() == false)
        CB_C:Cancel()
        assert(CB_C:IsCancelled() == true)"#,
        )
        .unwrap();
}

/// ClassicAPI's `GetCursorDelta()`: the cursor's move since the last frame, the same for every
/// OnUpdate of a frame, 0, 0 when it did not move.
#[test]
fn cursor_delta_is_the_move_since_the_last_frame() {
    let mut script = extended();
    script
        .run(
            r#"SEEN = {}
        local f = CreateFrame("Frame")
        f:SetScript("OnUpdate", function()
            local dx, dy = GetCursorDelta()
            local x = GetCursorPosition()
            table.insert(SEEN, string.format("%g,%g@%g", dx, dy, x))
        end)
        local g = CreateFrame("Frame")
        g:SetScript("OnUpdate", function()
            local dx, dy = GetCursorDelta()
            table.insert(SEEN, string.format("%g,%g", dx, dy))
        end)"#,
        )
        .unwrap();
    script.mouse_move(100.0, 100.0);
    script.tick(0.016);
    script.run("SEEN = {}").unwrap();
    script.mouse_move(130.0, 90.0);
    script.tick(0.016);
    script.tick(0.016);
    script
        .run(
            r#"local x1 = string.match(SEEN[1], "@(.+)$")
        assert(SEEN[1] ~= "0,0@" .. x1 and SEEN[2] == string.match(SEEN[1], "^(.-)@"), table.concat(SEEN, " | "))
        assert(SEEN[3] == "0,0@" .. x1 and SEEN[4] == "0,0", table.concat(SEEN, " | "))"#,
        )
        .unwrap();
}

/// ClassicAPI's `GetMouseButtonClicked()`: the button of the mouse handler running now, read in a
/// helper it calls too; "UNKNOWN" for another name, nil outside one. `GetRunningMacroButton()` is
/// nil for a macro no button started.
#[test]
fn mouse_button_clicked_names_the_running_handlers_button() {
    let script = extended();
    script
        .run(
            r#"
        SEEN = {}
        local function helper() table.insert(SEEN, tostring(GetMouseButtonClicked())) end
        local b = CreateFrame("Button", "ClickTestButton")
        b:SetScript("OnClick", helper)
        assert(GetMouseButtonClicked() == nil)
        b:Click()
        b:Click("rightbutton")
        b:Click("Foo")
        assert(GetMouseButtonClicked() == nil)
        local got = table.concat(SEEN, " ")
        assert(got == "LeftButton RightButton UNKNOWN", got)
        assert(GetRunningMacroButton() == nil)
        "#,
        )
        .unwrap();
}

/// ClassicAPI's text-to-speech surface with no speech engine (`voicechat/Tts.cpp`): no voices,
/// speech that plays nothing, and its three CVars at their defaults.
#[test]
fn text_to_speech_answers_as_without_an_engine() {
    let script = extended();
    script
        .run(
            r#"
        assert(next(C_VoiceChat.GetTtsVoices()) == nil and next(C_VoiceChat.GetRemoteTtsVoices()) == nil)
        C_VoiceChat.SpeakText(0, "hello")
        C_VoiceChat.StopSpeakingText()
        assert(not pcall(C_VoiceChat.SpeakText, "x"))
        assert(GetCVar("ttsVoice") == "0" and GetCVar("ttsSpeed") == "0" and GetCVar("ttsVolume") == "100")
        "#,
        )
        .unwrap();
}

/// ClassicAPI's `C_TTSSettings` over its CVars with no voices (`voicechat/Tts.cpp`), and
/// `C_Macro.GetMacroIcon` on an empty slot, out of range and with no number (`macro/IconPath.cpp`).
#[test]
fn tts_settings_and_macro_icon_follow_classicapi() {
    let script = extended();
    script
        .run(
            r#"
        C_TTSSettings.SetSpeechRate(-3) C_TTSSettings.SetSpeechVolume(40) C_TTSSettings.SetVoiceOption(2)
        assert(C_TTSSettings.GetSpeechRate() == -3 and C_TTSSettings.GetSpeechVolume() == 40)
        -- No installed voices: the voice clamps to 0 (Tts.cpp's ClampRange over VoiceCount).
        assert(C_TTSSettings.GetSpeechVoiceID() == 0 and C_TTSSettings.GetVoiceOptionName() == "")
        C_TTSSettings.SetSpeechRate(20) C_TTSSettings.SetSpeechVolume(-5)
        assert(C_TTSSettings.GetSpeechRate() == 10 and C_TTSSettings.GetSpeechVolume() == 0)
        C_TTSSettings.SetSpeechRate(-3)
        C_TTSSettings.SetSpeechRate("x")
        assert(C_TTSSettings.GetSpeechRate() == -3)
        C_TTSSettings.SetDefaultSettings()
        assert(C_TTSSettings.GetSpeechRate() == 0 and C_TTSSettings.GetSpeechVolume() == 100)
        assert(C_TTSSettings.GetSpeechVoiceID() == 0)
        -- The change callbacks clamp a plain SetCVar too, by atoi: text past the range becomes
        -- the bound, text inside it (non-numeric text reads 0) is stored as it is.
        SetCVar("ttsSpeed", "25") assert(GetCVar("ttsSpeed") == "10")
        SetCVar("ttsVolume", " -7abc") assert(GetCVar("ttsVolume") == "0")
        SetCVar("ttsSpeed", "4.9") assert(GetCVar("ttsSpeed") == "4.9")
        SetCVar("ttsVoice", "3") assert(GetCVar("ttsVoice") == "0")
        assert(C_Macro.GetMacroIcon(1) == nil and C_Macro.GetMacroIcon(37) == nil)
        assert(not pcall(C_Macro.GetMacroIcon, "x"))
        "#,
        )
        .unwrap();
}

/// ClassicAPI's camera validators (`camera/Settings.cpp`): a value outside the range is refused
/// and the old one stays; the bounds themselves are taken.
#[test]
fn the_camera_settings_refuse_values_out_of_range() {
    let script = extended();
    script
        .run(
            r#"
        SetCVar("test_cameraHeadMovementDeadZone", "99")
        assert(GetCVar("test_cameraHeadMovementDeadZone") == "0.015000")
        SetCVar("test_cameraHeadMovementDeadZone", "50") assert(GetCVar("test_cameraHeadMovementDeadZone") == "50")
        SetCVar("test_cameraDynamicPitchBaseFovPad", "1.5")
        assert(GetCVar("test_cameraDynamicPitchBaseFovPad") == "0.400000")
        SetCVar("test_cameraHeadMovementMovingDampRate", "0")
        assert(GetCVar("test_cameraHeadMovementMovingDampRate") == "10.000000")
        SetCVar("test_cameraHeadMovementStrength", "7") assert(GetCVar("test_cameraHeadMovementStrength") == "7")
        "#,
        )
        .unwrap();
}

/// ClassicAPI's `SetBagPortraitTexture` names (`container/Portrait.cpp`): the engine's
/// `SetBagPortaitTexture`.
#[test]
fn bag_portrait_names_are_the_engines_function() {
    let script = extended();
    script
        .run("assert(SetBagPortraitTexture == SetBagPortaitTexture and C_Container.SetBagPortraitTexture == SetBagPortaitTexture and type(SetBagPortaitTexture) == 'function')")
        .unwrap();
}

/// ClassicAPI's `SetChatColorNameByClass` (`chat/ColorNameByClass.cpp`): a registry entry's flag,
/// matched without regard to case, with `UPDATE_CHAT_COLOR_NAME_BY_CLASS`; an unknown name changes
/// nothing; the load seats the file's flags and announces every entry.
#[test]
fn chat_name_class_colour_flags_follow_classicapi() {
    use benilla_ui::script::pfui_host::chat_name_colors;
    let script = extended();
    script
        .run(
            r#"SEEN = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("UPDATE_CHAT_COLOR_NAME_BY_CLASS")
        f:SetScript("OnEvent", function() table.insert(SEEN, arg1 .. "=" .. tostring(arg2)) end)
        SetChatColorNameByClass("guild", true)
        SetChatColorNameByClass("CHANNEL1", 1)
        SetChatColorNameByClass("NOT_A_TYPE", true)
        assert(not pcall(SetChatColorNameByClass))
        local got = table.concat(SEEN, " ")
        assert(got == "guild=true CHANNEL1=true", got)"#,
        )
        .unwrap();
    assert!(chat_name_colors::flag(script.lua(), "GUILD"));
    assert!(chat_name_colors::flag(script.lua(), "channel1"));
    assert!(!chat_name_colors::flag(script.lua(), "SAY"));
    chat_name_colors::load(
        script.lua(),
        [("SAY".to_string(), true), ("BOGUS".to_string(), true)],
    );
    assert!(chat_name_colors::flag(script.lua(), "SAY"));
    assert!(!chat_name_colors::flag(script.lua(), "GUILD"));
    script.run("SEEN = {}").unwrap();
    chat_name_colors::announce(script.lua());
    script
        .run(r#"assert(SEEN[1] == "SAY=true" and table.getn(SEEN) == 104, table.getn(SEEN) .. " " .. tostring(SEEN[1]))"#)
        .unwrap();
}

/// ClassicAPI's `C_Spell.GetSpellDescription` without a host answers nil (the host expands the
/// text); `GetSpellDescriptionForItemLocation` raises its usage error for a location that is no
/// table or string.
#[test]
fn spell_description_needs_the_host_and_a_location() {
    let mut script = extended();
    book(&mut script);
    script
        .run(
            r#"assert(C_Spell.GetSpellDescription(133) == nil)
        assert(C_Spell.GetSpellDescriptionForItemLocation(133, {bagID = 0, slotIndex = 1}) == nil)
        local ok, err = pcall(C_Spell.GetSpellDescriptionForItemLocation, 133, 5)
        assert(not ok and string.find(err, "GetSpellDescriptionForItemLocation(spellIdentifier, itemLocation)", 1, true))"#,
        )
        .unwrap();
}

/// ClassicAPI's sided modifier keys (`input/Modifier.cpp`): each side 1 or nil, and
/// `MODIFIER_STATE_CHANGED(key, 1|0)` for each side that changed, in LSHIFT..RALT order; the
/// modified clicks read the sided names and know MOUSEOVERCAST.
#[test]
fn modifier_sides_and_their_event_follow_classicapi() {
    use benilla_ui::script::pfui_host::modifier_keys;
    let mut script = extended();
    let settle = |script: &mut UiScript, sides: u8| {
        script.set_modifiers(sides & 3 != 0, sides & 12 != 0, sides & 48 != 0);
        modifier_keys::settle(script.lua(), sides);
    };
    script
        .run(
            r#"SEEN = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("MODIFIER_STATE_CHANGED")
        f:SetScript("OnEvent", function() table.insert(SEEN, arg1 .. "=" .. arg2) end)
        assert(IsLeftShiftKeyDown() == nil and IsRightAltKeyDown() == nil)
        assert(GetModifiedClick("MOUSEOVERCAST") == "NONE")"#,
        )
        .unwrap();
    settle(&mut script, 0b10_0001);
    script
        .run(
            r#"assert(IsLeftShiftKeyDown() == 1 and IsRightAltKeyDown() == 1 and IsRightShiftKeyDown() == nil)
        assert(IsLeftControlKeyDown() == nil and IsRightControlKeyDown() == nil and IsLeftAltKeyDown() == nil)"#,
        )
        .unwrap();
    settle(&mut script, 0b10_0001);
    settle(&mut script, 0b00_0100);
    script
        .run(
            r#"local got = table.concat(SEEN, " ")
        assert(got == "LSHIFT=1 RALT=1 LSHIFT=0 LCTRL=1 RALT=0", got)
        assert(IsLeftControlKeyDown() == 1)"#,
        )
        .unwrap();
}

/// ClassicAPI's override bindings (`bindings/Api.cpp`): owner-scoped, newest priority binding
/// first, then the newest normal one, in front of the saved binding for the dispatch, never saved;
/// a winner with an unknown command unbinds its key; `GetBindingAction(key, true)` and
/// `GetBindingByKey` see them.
#[test]
fn override_bindings_stand_in_front_of_the_saved_ones() {
    let script = extended();
    script.register_bindings(
        &benilla_ui::bindings_xml::parse(
            r#"<Bindings><Binding name="ACTIONBUTTON1">x()</Binding><Binding name="JUMP">x()</Binding></Bindings>"#,
        )
        .unwrap(),
    );
    let key_of = |script: &UiScript, key: &str| {
        script
            .binding_keys()
            .into_iter()
            .find(|(k, _)| k == key)
            .map(|(_, c)| c)
    };
    script
        .run(
            r#"SetBinding("1", "ACTIONBUTTON1")
        A = CreateFrame("Frame", "OverrideA")
        B = CreateFrame("Frame", "OverrideB")
        SetOverrideBinding(A, false, "shift-1", "ACTIONBUTTON1")"#,
        )
        .unwrap();
    let generation = script.keybinds_generation();
    assert_eq!(key_of(&script, "SHIFT-1").as_deref(), Some("ACTIONBUTTON1"));
    assert_eq!(key_of(&script, "1").as_deref(), Some("ACTIONBUTTON1"));
    script
        .run(r#"SetOverrideBinding(B, true, "SHIFT-1", "JUMP") SetOverrideBinding(A, false, "1", "JUMP")"#)
        .unwrap();
    assert!(script.keybinds_generation() > generation);
    assert_eq!(key_of(&script, "SHIFT-1").as_deref(), Some("JUMP"));
    assert_eq!(key_of(&script, "1").as_deref(), Some("JUMP"));
    script
        .run(
            r#"assert(GetBindingAction("1") == "ACTIONBUTTON1" and GetBindingAction("1", true) == "JUMP")
        assert(GetBindingByKey("SHIFT-1") == "JUMP" and GetBindingByKey("CTRL-9") == nil)
        ClearOverrideBindings(B)"#,
        )
        .unwrap();
    assert_eq!(
        key_of(&script, "SHIFT-1").as_deref(),
        Some("ACTIONBUTTON1"),
        "an owner's binding is per key: A's SHIFT-1 stays under B's cleared one"
    );
    assert_eq!(key_of(&script, "1").as_deref(), Some("JUMP"));
    script
        .run(r#"SetOverrideBinding(A, false, "1") SetOverrideBinding(B, false, "2", "NOSUCHCOMMAND")"#)
        .unwrap();
    assert_eq!(key_of(&script, "1").as_deref(), Some("ACTIONBUTTON1"));
    assert_eq!(key_of(&script, "2"), None);
    // A press tries 4.3.4's reduced keys; a command the table lacks is passed over.
    script
        .run(
            r#"assert(GetBindingByKey("ALT-SHIFT-1") == "ACTIONBUTTON1" and GetBindingByKey("CTRL-1") == "ACTIONBUTTON1")
        assert(select('#', GetBindingByKey("2")) == 0 and not pcall(GetBindingByKey, nil))"#,
        )
        .unwrap();
    script
        .run(
            r#"assert(not pcall(SetOverrideBinding, nil, false, "1", "JUMP"))
        assert(not pcall(SetOverrideBinding, A, false, nil))
        assert(not pcall(ClearOverrideBindings, {}))"#,
        )
        .unwrap();
}

/// ClassicAPI's `CastSpellNoToggle` (`spell/CastNoToggle.cpp`): a running auto-repeat answers
/// without a cast (true for its own spell, by ID or by name up to a rank, false for another's), a
/// number casts by its name at the highest rank, a non-name argument raises, and a cast returns
/// whether a toggle is on after it.
#[test]
fn cast_spell_no_toggle_follows_the_dlls_checks() {
    use benilla_ui::script::{CastView, ScriptCall};
    let mut script = extended();
    book(&mut script);
    script
        .run(
            r#"
        assert(CastSpellNoToggle(133) == false)
        assert(CastSpellNoToggle(0) == false and CastSpellNoToggle("") == false)
        assert(CastSpellNoToggle("Nothing Known") == false)
        assert(not pcall(CastSpellNoToggle, {}))
    "#,
        )
        .unwrap();
    assert_eq!(
        script.take_script_calls(),
        vec![ScriptCall::CastSpell {
            spell_id: 143,
            on_self: false,
            may_cast: true,
        }]
    );
    script.set_cast_view(CastView {
        auto_repeat: Some(143),
        ..Default::default()
    });
    script
        .run(
            r#"
        assert(CastSpellNoToggle(143) == true and CastSpellNoToggle(133) == false)
        assert(CastSpellNoToggle("! fireball (Rank 2)") == true)
        assert(CastSpellNoToggle("Find Herbs") == false)
    "#,
        )
        .unwrap();
    assert!(script.take_script_calls().is_empty());
}

/// ClassicAPI's record getters (`spell/School.cpp`, `spell/BaseCooldown.cpp`, `spell/Level.cpp`,
/// `spell/Info.cpp`): the school as index and name, the base cooldown with its usage, the three
/// levels, the passive flag through a book slot, and the harmful test of an enemy target.
#[test]
fn spell_record_getters_read_school_cooldown_levels_and_targets() {
    let script = extended();
    let mut fire = spell("Fireball", "Rank 1", 0.0);
    fire.school = 2;
    fire.record.recovery = 8000;
    fire.record.spell_level = 1;
    fire.record.base_level = 1;
    fire.record.max_level = 6;
    fire.record.targets_a = [6, 0, 0];
    let mut aura = spell("Frost Armor", "Rank 1", 22.0);
    aura.attributes = 0x40;
    crate::spell::Catalog(BTreeMap::from([(133, fire), (168, aura)]))
        .install(script.lua())
        .unwrap();
    script
        .run(
            r#"
        local index, name = GetSpellSchool(133)
        assert(index == 3 and name == "Fire", tostring(index) .. tostring(name))
        assert(GetSpellBaseCooldown(133) == 8000 and GetSpellBaseCooldown(168) == nil)
        assert(not pcall(GetSpellBaseCooldown))
        local spellLevel, baseLevel, maxLevel = C_Spell.GetSpellLevelInfo(133)
        assert(spellLevel == 1 and baseLevel == 1 and maxLevel == 6)
        assert(IsPassiveSpell(168) == true and IsPassiveSpell(133) == false)
        assert(IsHarmfulSpell(133) == true and C_Spell.IsSpellHarmful(168) == false)
    "#,
        )
        .unwrap();
}

/// ClassicAPI's lockout getters (`lossofcontrol/SpellCooldown.cpp`): with nothing blocking, a
/// known spell's lockout reads 0, 0 and an inactive info table filled into a passed buffer; an
/// unknown spell has no info, and the legacy form names nothing for a stray argument.
#[test]
fn spell_lockouts_read_nothing_blocking_as_zero() {
    let script = extended();
    crate::spell::Catalog(BTreeMap::from([(133, spell("Fireball", "Rank 1", 0.0))]))
        .install(script.lua())
        .unwrap();
    script
        .run(
            r#"
        local start, duration = C_Spell.GetSpellLossOfControlCooldown(133)
        assert(start == 0 and duration == 0)
        local buf = {}
        local info = C_Spell.GetSpellLossOfControlCooldownInfo(133, buf)
        assert(info == buf and info.isActive == false and info.modRate == 1)
        assert(info.shouldReplaceNormalCooldown == false)
        assert(C_Spell.GetSpellLossOfControlCooldownInfo(99999) == nil)
        assert(GetSpellLossOfControlCooldown(133) == 0)
        assert(GetSpellLossOfControlCooldown({}) == nil)
        assert(C_LossOfControl.GetActiveLossOfControlDataCountByUnit("target") == 0)
        assert(not pcall(C_LossOfControl.GetActiveLossOfControlDataCountByUnit, {}))
    "#,
        )
        .unwrap();
}

/// An `OnUpdate` handler runs as every other script on a layer state: `self` and the elapsed time
/// as its arguments, so a mixin method set as the handler finds its frame, and `this`/`arg1` set
/// around the call and put back after it.
#[test]
fn on_update_hands_its_handler_self_and_the_elapsed_time() {
    let mut script = extended();
    script
        .run(
            r#"SEEN = {}
        this, arg1 = "outer", "outer1"
        local f = CreateFrame("Frame", "UpdateSelfTest")
        f.label = "mixin"
        function f:Tick(elapsed)
            table.insert(SEEN, self.label .. " " .. tostring(elapsed == arg1) .. " "
                .. tostring(this == self) .. " " .. type(elapsed))
        end
        f:SetScript("OnUpdate", f.Tick)"#,
        )
        .unwrap();
    script.tick(0.016);
    script
        .run(
            r#"assert(SEEN[1] == "mixin true true number", tostring(SEEN[1]))
        assert(this == "outer" and arg1 == "outer1", tostring(this) .. " " .. tostring(arg1))"#,
        )
        .unwrap();
}

/// ClassicAPI's `ANCHOR_TOP` and `ANCHOR_BOTTOM` (`tooltip/Layout.cpp`): the tooltip above or below
/// its owner, which 1.12 reads as an unknown name, so ANCHOR_LEFT.
#[test]
fn a_tooltip_anchors_above_and_below_its_owner() {
    let mut script = extended();
    script.set_screen_size(800.0, 600.0);
    script
        .run(
            r#"
        Owner = CreateFrame("Frame", "Owner")
        Owner:SetWidth(40) Owner:SetHeight(20) Owner:SetPoint("CENTER", 0, 0)
        Tip = CreateFrame("GameTooltip", "Tip", nil, "TestTooltipTemplate")
        local function near(a, b) return math.abs(a - b) < .001 end
        Tip:SetOwner(Owner, "ANCHOR_TOP", 3, 5)
        local point, relative, relativePoint, x, y = Tip:GetPoint(1)
        assert(Tip:GetAnchorType() == "ANCHOR_TOP" and Tip:GetNumPoints() == 1)
        assert(Tip:IsOwned(Owner) and Tip:GetOwner() == Owner and not Tip:IsShown())
        assert(point == "BOTTOM" and relative == Owner and relativePoint == "TOP")
        assert(near(x, 3) and near(y, 5), x .. " " .. y)
        Tip:AddLine("above") Tip:Show()"#,
        )
        .unwrap();
    script.resolve();
    script
        .run(
            r#"
        assert(Tip:GetAnchorType() == "ANCHOR_TOP" and Tip:GetPoint(1) == "BOTTOM", "kept once shown")
        assert(math.abs(Tip:GetBottom() - Owner:GetTop() - 5) < .01, "above its owner")
        Tip:SetOwner(Owner, "anchor_bottom")
        local point, _, relativePoint = Tip:GetPoint(1)
        assert(Tip:GetAnchorType() == "ANCHOR_BOTTOM" and point == "TOP" and relativePoint == "BOTTOM")
        Tip:SetAnchorType("ANCHOR_TOP", 0, 2)
        assert(Tip:GetAnchorType() == "ANCHOR_TOP" and Tip:GetPoint(1) == "BOTTOM")
        assert(not pcall(Tip.SetOwner, Tip, nil, "ANCHOR_TOP"), "an owner is needed")"#,
        )
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
    let stock = UiScript::new().unwrap();
    stock
        .run(
            r#"local owner, tip = CreateFrame("Frame"), CreateFrame("GameTooltip")
        tip:SetOwner(owner, "ANCHOR_TOP")
        assert(tip:GetAnchorType() == "ANCHOR_LEFT")"#,
        )
        .unwrap();
}
