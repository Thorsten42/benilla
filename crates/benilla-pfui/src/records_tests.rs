//! FINAL.md C2a, the records: ClassicAPI's creature, game object and player caches
//! (`creature/Info.cpp`, `gameobject/Info.cpp`, `player/Info.cpp`), the GUID classifiers and the
//! player's display (`guid/PlayerInfo.cpp`, `player/Display.cpp`), and the item targets of the
//! spell waiting for one (`spell/TargetItem.cpp`).

use std::collections::BTreeMap;

use benilla_ui::script::live::LiveAsk;
use benilla_ui::script::pfui_host::data_loads::{
    self, CreatureRecord, CreatureRecordQuery, GameObjectRecord, GameObjectRecordQuery,
};
use benilla_ui::script::pfui_host::player_info::{PlayerDisplay, PlayerDisplayQuery};
use benilla_ui::script::pfui_host::target_item::{self, EnchantTarget};
use benilla_ui::script::{
    CallHost, CallTail, CastView, ContainerSlot, ContainerState, InvSlotView, ItemPick,
    ItemTemplateView, PlayerNameQuery, RecordAsk, ScriptCall, UiScript, UnitState, EQUIPMENT_BAG,
};

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script
}

/// The caches and the player as a world holds them.
#[derive(Default)]
struct World {
    display: Option<PlayerDisplay>,
    asks: Vec<RecordAsk>,
}

impl CallHost for World {
    fn apply(&mut self, _: &mut UiScript, call: ScriptCall) -> Option<CallTail> {
        if let ScriptCall::RecordAsk(ask) = call {
            self.asks.push(ask);
        }
        None
    }

    fn read_live(&mut self, ask: &mut LiveAsk<'_>) -> bool {
        ask.answer(|q: &CreatureRecordQuery| {
            Some((q.0 == 299).then(|| CreatureRecord {
                name: "Diseased Young Wolf".into(),
                sub_name: String::new(),
                creature_type: 1,
                family: 1,
                rank: 0,
                display_id: 447,
                type_flags: 0,
            }))
        }) || ask.answer(|q: &GameObjectRecordQuery| {
            Some((q.0 == 1731).then(|| GameObjectRecord {
                name: "Copper Vein".into(),
                type_id: 3,
                display_id: 310,
            }))
        }) || ask.answer(|q: &PlayerNameQuery| Some((q.0 == 0x10).then(|| "Bob".to_string())))
            || ask.answer(|_: &PlayerDisplayQuery| Some(self.display))
    }
}

const LISTEN: &str = r#"
got = {}
local f = CreateFrame('Frame')
for _, e in ipairs({'CREATURE_DATA_LOAD_RESULT', 'GAMEOBJECT_DATA_LOAD_RESULT',
    'PLAYER_DATA_LOAD_RESULT', 'UPDATE_SPELL_TARGET_ITEM_CONTEXT', 'ENCHANT_SPELL_SELECTED'}) do
  f:RegisterEvent(e)
end
f:SetScript('OnEvent', function()
  local line = event
  if arg1 then line = line .. ' ' .. tostring(arg1) .. ' ' .. tostring(arg2) end
  table.insert(got, line)
end)
function drain() local out = table.concat(got, ';') got = {} return out end
"#;

/// `GetCreatureInfoByID` and `GetGameObjectInfoByID` peek the caches at the call; a request answers
/// a cached record inside its call and waits on the rest, whose answer reports once at the frame's
/// end (a creature or object once, a player once per call); an ID below 1, a non-number and a
/// GUID that is not a player's answer false and ask nothing.
#[test]
fn creature_object_and_player_loads_report_once_at_the_frame() {
    let mut script = extended();
    super::creature::Catalog::default()
        .install(script.lua())
        .unwrap();
    script.run(LISTEN).unwrap();
    let mut world = World::default();
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            local wolf = C_CreatureInfo.GetCreatureInfoByID(299)
            assert(wolf.creatureID == 299 and wolf.name == 'Diseased Young Wolf' and wolf.subName == '')
            assert(wolf.type == 1 and wolf.family == 1 and wolf.rank == 0 and wolf.displayID == 447)
            assert(C_CreatureInfo.GetCreatureInfoByID('299.7').creatureID == 299)
            assert(select('#', C_CreatureInfo.GetCreatureInfoByID(300)) == 0)
            assert(select('#', C_CreatureInfo.GetCreatureInfoByID(0)) == 0)
            assert(select('#', C_CreatureInfo.GetCreatureInfoByID('wolf')) == 0)
            local vein = C_GameObjectInfo.GetGameObjectInfoByID(1731)
            assert(vein.gameObjectID == 1731 and vein.name == 'Copper Vein')
            assert(vein.type == 3 and vein.displayID == 310)
            assert(C_GameObjectInfo.GetGameObjectInfoByID(1732) == nil)
            assert(C_CreatureInfo.RequestLoadCreatureByID(299) == true)
            assert(drain() == 'CREATURE_DATA_LOAD_RESULT 299 true', 'cached: inside the call')
            assert(C_CreatureInfo.RequestLoadCreatureByID(300) and C_CreatureInfo.RequestLoadCreatureByID(300))
            assert(C_CreatureInfo.RequestLoadCreatureByID(0) == false)
            assert(C_CreatureInfo.RequestLoadCreatureByID('wolf') == false)
            assert(C_GameObjectInfo.RequestLoadGameObjectByID(1732) == true)
            assert(C_GameObjectInfo.RequestLoadGameObjectByID(-1) == false)
            assert(C_PlayerInfo.IsPlayerDataCachedByGUID('0x0000000000000010'))
            assert(C_PlayerInfo.IsPlayerDataCachedByGUID('0x00000010'))
            assert(not C_PlayerInfo.IsPlayerDataCachedByGUID('0x0000000000000011'))
            assert(C_PlayerInfo.RequestLoadPlayerDataByGUID('0x0000000000000010'))
            assert(drain() == 'PLAYER_DATA_LOAD_RESULT 0x0000000000000010 true')
            assert(C_PlayerInfo.RequestLoadPlayerDataByGUID('0x0000000000000011'))
            assert(C_PlayerInfo.RequestLoadPlayerDataByGUID('0x0000000000000011'))
            assert(C_PlayerInfo.RequestLoadPlayerDataByGUID('0xF13000012B000005') == false)
            assert(C_PlayerInfo.RequestLoadPlayerDataByGUID('0x0000000100000011') == false)
            assert(C_PlayerInfo.RequestLoadPlayerDataByGUID(17) == false)
            assert(drain() == '', 'nothing before the answers')
            "#,
        )
        .unwrap();
        let lua = s.lua();
        data_loads::creature_answered(lua, 300, false);
        data_loads::creature_answered(lua, 301, true);
        data_loads::object_answered(lua, 1732, true);
        data_loads::player_answered(lua, 0x11, true);
        s.run("assert(drain() == '', 'reported at the frame')")
            .unwrap();
        data_loads::frame(lua);
        data_loads::creature_answered(lua, 300, true);
        data_loads::frame(lua);
    });
    let got: String = script.eval("return drain()").unwrap();
    assert_eq!(
        got,
        "CREATURE_DATA_LOAD_RESULT 300 false;GAMEOBJECT_DATA_LOAD_RESULT 1732 true;\
         PLAYER_DATA_LOAD_RESULT 0x0000000000000011 true;\
         PLAYER_DATA_LOAD_RESULT 0x0000000000000011 true"
    );
    assert_eq!(
        world.asks,
        [
            RecordAsk::ExtensionCreature(300),
            RecordAsk::ExtensionCreature(300),
            RecordAsk::ExtensionObject(1732),
            RecordAsk::ExtensionPlayer(0x11),
            RecordAsk::ExtensionPlayer(0x11),
        ]
    );
}

/// `GetClassInfo`, the family and the type lookups read their DBC rows by ID; the ID lists name
/// every row with a name, in ID order.
#[test]
fn the_class_family_and_type_lookups_read_their_rows() {
    let script = extended();
    super::creature::Catalog {
        class_ids: [
            (1, ("Krieger".to_string(), "WARRIOR".to_string())),
            (9, (String::new(), "WARLOCK".to_string())),
        ]
        .into(),
        families: [
            (
                1,
                (
                    "Wolf".to_string(),
                    "Interface\\Icons\\Ability_Hunter_Pet_Wolf".to_string(),
                ),
            ),
            (23, ("Imp".to_string(), String::new())),
        ]
        .into(),
        types: [(1, "Beast".to_string()), (7, "Humanoid".to_string())].into(),
        ..Default::default()
    }
    .install(script.lua())
    .unwrap();
    script
        .run(
            r#"
        local warrior = C_CreatureInfo.GetClassInfo(1)
        assert(warrior.className == 'Krieger' and warrior.classFile == 'WARRIOR' and warrior.classID == 1)
        assert(C_CreatureInfo.GetClassInfo('9').className == '')
        assert(C_CreatureInfo.GetClassInfo(2) == nil and C_CreatureInfo.GetClassInfo(0) == nil)
        assert(select('#', C_CreatureInfo.GetClassInfo()) == 0)
        local ids = C_CreatureInfo.GetCreatureFamilyIDs()
        assert(table.getn(ids) == 2 and ids[1] == 1 and ids[2] == 23)
        local wolf = C_CreatureInfo.GetCreatureFamilyInfo(1)
        assert(wolf.id == 1 and wolf.name == 'Wolf')
        assert(wolf.iconFile == 'Interface\\Icons\\Ability_Hunter_Pet_Wolf')
        assert(C_CreatureInfo.GetCreatureFamilyInfo(23).iconFile == '')
        assert(C_CreatureInfo.GetCreatureFamilyInfo(10) == nil)
        ids = C_CreatureInfo.GetCreatureTypeIDs()
        assert(table.getn(ids) == 2 and ids[2] == 7)
        local humanoid = C_CreatureInfo.GetCreatureTypeInfo(7)
        assert(humanoid.id == 7 and humanoid.name == 'Humanoid')
        assert(C_CreatureInfo.GetCreatureTypeInfo(2) == nil)
        "#,
        )
        .unwrap();
}

/// `UnitClassBase` answers a unit's class token and its ID from the class rows, nil for both with
/// no class, and raises its usage with no unit.
#[test]
fn a_units_base_class_is_its_token_and_its_id() {
    let mut script = extended();
    super::creature::Catalog {
        class_ids: [
            (1, ("Krieger".to_string(), "WARRIOR".to_string())),
            (11, ("Druide".to_string(), "DRUID".to_string())),
        ]
        .into(),
        ..Default::default()
    }
    .install(script.lua())
    .unwrap();
    let unit = |class: Option<(&str, &str)>| UnitState {
        exists: true,
        has_object: true,
        class: class.map(|(name, _)| name.into()),
        class_file: class.map(|(_, file)| file.into()),
        ..Default::default()
    };
    script.set_unit("target", Some(unit(Some(("Druide", "DRUID")))));
    script.set_unit("pet", Some(unit(None)));
    script
        .run(
            r#"
        local token, id = UnitClassBase('target')
        assert(token == 'DRUID' and id == 11, tostring(token) .. tostring(id))
        assert(select('#', UnitClassBase('pet')) == 2 and UnitClassBase('pet') == nil)
        assert(select('#', UnitClassBase('party1')) == 2)
        for _, bad in ipairs({ false, {}, print }) do
            local ok, err = pcall(UnitClassBase, bad)
            assert(not ok and string.find(err, 'Usage: UnitClassBase("unit")', 1, true), err)
        end
        assert(not pcall(UnitClassBase))
        "#,
        )
        .unwrap();
}

/// The GUID classifiers read a GUID string's prefix, false for anything else; the display getters
/// read the player at the call, 0 and false with none; a display with no dressed record is the
/// player's own race, a dressed one is when its race is the player's.
#[test]
fn guids_classify_by_prefix_and_the_display_reads_the_player() {
    let mut script = extended();
    super::creature::Catalog {
        display_races: [(55, 4), (60, 1)].into(),
        ..Default::default()
    }
    .install(script.lua())
    .unwrap();
    script
        .run(
            r#"
        assert(C_PlayerInfo.GUIDIsPlayer('0x0000000000000010'))
        assert(C_PlayerInfo.GUIDIsPlayer('0x00000010'))
        assert(not C_PlayerInfo.GUIDIsPlayer('0x0000000000000000'))
        assert(C_PlayerInfo.GUIDIsCreature('0xF13000012B000005'))
        assert(not C_PlayerInfo.GUIDIsCreature('0xF14000012B000005'))
        assert(C_PlayerInfo.GUIDIsPet('0xf14000012b000005'))
        assert(C_PlayerInfo.GUIDIsGameObject('0xF110000ABC000001'))
        assert(not C_PlayerInfo.GUIDIsGameObject('0xF11000ABC000001'))
        assert(not C_PlayerInfo.GUIDIsPlayer(16) and not C_PlayerInfo.GUIDIsPlayer())
        assert(C_PlayerInfo.GetDisplayID() == 0 and C_PlayerInfo.GetNativeDisplayID() == 0)
        assert(C_PlayerInfo.IsDisplayRaceNative() == false)
        "#,
        )
        .unwrap();
    let mut world = World {
        display: Some(PlayerDisplay {
            display_id: 892,
            native_display_id: 55,
            race: 4,
        }),
        ..Default::default()
    };
    script.hosted(&mut world, |s| {
        s.run(
            r#"assert(C_PlayerInfo.GetDisplayID() == 892 and C_PlayerInfo.GetNativeDisplayID() == 55)
            assert(C_PlayerInfo.IsDisplayRaceNative() == true, 'a form')"#,
        )
        .unwrap()
    });
    for (display, native) in [(55, true), (60, false)] {
        let mut world = World {
            display: Some(PlayerDisplay {
                display_id: display,
                native_display_id: 55,
                race: 4,
            }),
            ..Default::default()
        };
        script.hosted(&mut world, |s| {
            let got: bool = s.eval("return C_PlayerInfo.IsDisplayRaceNative()").unwrap();
            assert_eq!(got, native, "display {display}");
        });
    }
}

/// `SetCreature` shows the display of the cached record, or the one it is given; an uncached
/// creature changes nothing, and the creature ID is required.
#[test]
fn set_creature_shows_the_cached_creatures_display() {
    let mut script = extended();
    script.set_screen_size(800.0, 600.0);
    script
        .run(r#"wolf = CreateFrame("PlayerModel", "Wolf") wolf:SetWidth(100) wolf:SetHeight(100)"#)
        .unwrap();
    script.resolve();
    let mut world = World::default();
    script.hosted(&mut world, |s| {
        s.run("wolf:SetCreature(300) wolf:SetCreature(299)")
            .unwrap()
    });
    let pane = script.model_pane("Wolf").unwrap().character.unwrap();
    assert_eq!(pane.display, 447);
    script.hosted(&mut world, |s| {
        s.run("wolf:SetCreature(299, 11429)").unwrap();
        s.run("assert(not pcall(wolf.SetCreature, wolf))").unwrap();
    });
    let pane = script.model_pane("Wolf").unwrap().character.unwrap();
    assert_eq!(pane.display, 11429);
}

fn link(id: u32, name: &str) -> String {
    format!("|cffffffff|Hitem:{id}:0:0:0|h[{name}]|h|r")
}

fn slot(item_id: u32, name: &str, durability: Option<(u32, u32)>, flags: u32) -> ContainerSlot {
    ContainerSlot {
        item_id,
        count: 1,
        guid: 0x4000_0000_0000_0000 | u64::from(item_id),
        link: Some(link(item_id, name)),
        durability,
        flags,
        ..Default::default()
    }
}

/// A spell waiting for an item: `SpellTargetItem` hands the first carried match to the bag
/// click's pick (a broken worn copy passed over), the enchant context reads the spell's item
/// requirements, and the frame's poll raises the context change and the enchant selection.
#[test]
fn a_spell_waiting_for_an_item_takes_the_first_carried_match() {
    let mut script = extended();
    script.run("C_Spell = {}").unwrap();
    target_item::install(
        script.lua(),
        BTreeMap::from([(
            25,
            EnchantTarget {
                class: 2,
                subclass_mask: 1 << 7,
                inventory_type_mask: 0,
                item_level: 20,
            },
        )]),
    )
    .unwrap();
    for (id, name, class, subclass, flags, item_level) in [
        (2000, "Sword of the Owl", 2, 7, 0, 20),
        (3000, "Axe of Testing", 2, 0, 0, 20),
        (4000, "Guild Charter", 2, 7, 0x2000, 20),
        (5000, "Worn Shortsword", 2, 7, 0, 19),
    ] {
        script.set_item_template(
            id,
            ItemTemplateView {
                name: name.into(),
                class,
                subclass,
                inventory_type: 13,
                flags,
                item_level,
                ..Default::default()
            },
        );
    }
    script.set_container(
        0,
        Some(ContainerState {
            num_slots: 16,
            slots: [
                (1, slot(3000, "Axe of Testing", None, 0)),
                (2, slot(2000, "Sword of the Owl", Some((40, 50)), 0)),
                (3, slot(4000, "Guild Charter", None, 0)),
                (4, slot(5000, "Worn Shortsword", None, 0)),
            ]
            .into(),
            ..Default::default()
        }),
    );
    let mut worn: benilla_ui::script::InventorySlots = Default::default();
    worn[16] = Some(InvSlotView {
        item_id: 2000,
        guid: 0x4000_0000_0000_0099,
        link: Some(link(2000, "Sword of the Owl")),
        durability: Some((0, 50)),
        ..Default::default()
    });
    script.set_inventory_slots(worn);
    script.run(LISTEN).unwrap();
    script
        .run(
            r#"
        assert(SpellCanTargetItem() == false and C_Spell.GetTargetSpellID() == 0)
        assert(C_Spell.TargetSpellIsEnchanting() == false)
        SpellTargetItem(2000)
        assert(C_Item.DoesItemMatchTargetEnchantingSpell({bagID = 0, slotIndex = 2}) == false)
        local ok, err = pcall(C_Item.DoesItemMatchTargetEnchantingSpell, 5)
        assert(not ok and string.find(err, 'DoesItemMatchTargetEnchantingSpell(itemLocation)', 1, true))
        "#,
        )
        .unwrap();
    target_item::frame(script.lua());
    assert!(
        !script
            .take_script_calls()
            .iter()
            .any(|call| matches!(call, ScriptCall::PickItem(_))),
        "no spell waits"
    );
    script.set_item_pick_armed(true);
    script.set_cast_view(CastView {
        targeting: Some(25),
        ..Default::default()
    });
    script
        .run(
            r#"
        assert(SpellCanTargetItem() == true and C_Spell.GetTargetSpellID() == 25)
        assert(C_Spell.TargetSpellIsEnchanting() == true)
        local match = C_Item.DoesItemMatchTargetEnchantingSpell
        assert(match({bagID = 0, slotIndex = 2}) == true, 'a sword')
        assert(match({bagID = 0, slotIndex = 1}) == false, 'an axe')
        assert(match({bagID = 0, slotIndex = 3}) == false, 'a charter')
        assert(match({bagID = 0, slotIndex = 4}) == false, 'a sword a level too low')
        assert(match({bagID = 0, slotIndex = 5}) == false, 'an empty slot')
        assert(match({equipmentSlotIndex = 16}) == true, 'worn, broken or not')
        SpellTargetItem(2000)
        SpellTargetItem('sword of the OWL')
        SpellTargetItem('item:3000')
        SpellTargetItem('Nothing')
        SpellTargetItem(0)
        assert(not pcall(SpellTargetItem, {}))
        "#,
        )
        .unwrap();
    let picks: Vec<(i64, u32)> = script
        .take_script_calls()
        .into_iter()
        .filter_map(|call| match call {
            ScriptCall::PickItem(ItemPick { bag, slot, .. }) => Some((bag, slot)),
            _ => None,
        })
        .collect();
    assert_eq!(picks, [(0, 2), (0, 2), (0, 1)]);
    target_item::frame(script.lua());
    target_item::frame(script.lua());
    script.set_cast_view(CastView::default());
    target_item::frame(script.lua());
    assert_eq!(
        script.eval::<String>("return drain()").unwrap(),
        "UPDATE_SPELL_TARGET_ITEM_CONTEXT;ENCHANT_SPELL_SELECTED",
        "a word up with no spell read is no change"
    );
    script.set_item_pick_armed(false);
    target_item::frame(script.lua());
    assert_eq!(
        script.eval::<String>("return drain()").unwrap(),
        "UPDATE_SPELL_TARGET_ITEM_CONTEXT"
    );
    // A worn sword that is not broken is the first match.
    let mut worn: benilla_ui::script::InventorySlots = Default::default();
    worn[16] = Some(InvSlotView {
        item_id: 2000,
        guid: 0x4000_0000_0000_0099,
        link: Some(link(2000, "Sword of the Owl")),
        durability: Some((50, 50)),
        ..Default::default()
    });
    script.set_inventory_slots(worn);
    script.set_item_pick_armed(true);
    script.run("SpellTargetItem('Sword of the Owl')").unwrap();
    assert!(script.take_script_calls().into_iter().any(|call| matches!(
        call,
        ScriptCall::PickItem(ItemPick {
            bag: EQUIPMENT_BAG,
            slot: 16,
            ..
        })
    )));
}

/// The class, family, type and display tables against the install's DBCs; skipped without an
/// install. It needs the audit feature's data reader.
#[cfg(feature = "audit")]
#[test]
fn the_installs_creature_tables_read_their_known_rows() {
    let Some(data) = benilla_formats::wow_data() else {
        return;
    };
    let Ok(chain) = benilla_formats::open_chain(&data) else {
        return;
    };
    let catalog = super::creature::Catalog::read(&|path| chain.read(path).ok(), "enUS")
        .expect("the creature tables");
    assert_eq!(
        catalog.class_ids.get(&1).map(|(_, file)| file.as_str()),
        Some("WARRIOR")
    );
    assert_eq!(
        catalog.families.get(&1).map(|(name, _)| name.as_str()),
        Some("Wolf")
    );
    assert!(catalog
        .families
        .get(&1)
        .is_some_and(|(_, icon)| !icon.is_empty()));
    assert_eq!(catalog.types.get(&7).map(String::as_str), Some("Humanoid"));
    // A dressed humanoid display names its race; a beast's display has no dressed record.
    assert!(!catalog.display_races.is_empty());
    assert!(!catalog.display_races.contains_key(&447), "a wolf");
}
