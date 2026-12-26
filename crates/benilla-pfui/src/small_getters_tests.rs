//! The small getters no other test names: the average item level (`item/AverageLevel.cpp`), the
//! reactive check and the cast counts (`spell/Reactive.cpp`, `spell/CastCount.cpp`), the book's
//! tabs (`spell/Tabs.cpp`), an aura by its spell (`aura/Api.cpp`), the standings
//! (`faction/Info.cpp`), the recent sound files (`sound/Mute.cpp`), the power divisor
//! (`unit/Power.cpp`), the lockdown answer (`unit/Combat.cpp`), the chat line by a language's id
//! (`chat/Send.cpp`) and the forbidden aspects (`security/Restrictions.cpp`).

use std::collections::BTreeMap;

use benilla_ui::script::live::LiveAsk;
use benilla_ui::script::pfui_host::items::{set_instances, Instance};
use benilla_ui::script::pfui_host::spell_state::{CarriedItemsQuery, ReactiveQuery};
use benilla_ui::script::pfui_host::{self, session};
use benilla_ui::script::{
    CallHost, CallTail, FactionEntry, ItemTemplateView, ReputationState, ScriptCall,
    SpellBookState, SpellSlotView, SpellTabName, SpellTabView, UiScript, UnitGuids, UnitState,
};

use crate::spell::Spell;

/// A client that carries `carried` and whose Riposte alone is ready, for unit 9's points.
#[derive(Default)]
struct Bags {
    carried: Vec<(u8, u32, Option<Vec<u32>>)>,
}

impl CallHost for Bags {
    fn apply(&mut self, _: &mut UiScript, _: ScriptCall) -> Option<CallTail> {
        None
    }
    fn read_live(&mut self, ask: &mut LiveAsk<'_>) -> bool {
        ask.answer(|_: &CarriedItemsQuery| Some(self.carried.clone()))
            || ask.answer(|q: &ReactiveQuery| Some((q.0 == 14251, (q.0 == 14251).then_some(9))))
    }
}

fn stage() -> UiScript {
    let script = UiScript::new().unwrap();
    super::install(&script).unwrap();
    script
}

fn spell(name: &str, reagents: Vec<(u32, u32)>, effect: u32) -> Spell {
    Spell {
        name: name.into(),
        rank: String::new(),
        icon: None,
        created_item: 0,
        dispel: 0,
        attributes: 0,
        reagents,
        effects: vec![BTreeMap::from([("effect", effect.into())]); 3],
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

/// Item `id` as the server describes it, seated in the interface's copy.
fn item(script: &mut UiScript, id: u32, inventory_type: u32, item_level: u32) {
    script.set_item_template(
        id,
        ItemTemplateView {
            name: format!("Item {id}"),
            inventory_type,
            item_level,
            ..Default::default()
        },
    );
}

/// A helmet, two rings, a two-hander and a bag with a better helmet and a thing nobody wears; the
/// interface counts its `PLAYER_AVG_ITEM_LEVEL_UPDATE`s.
fn dressed(store: &session::SessionStore) -> (UiScript, Bags) {
    let mut script = UiScript::new().unwrap();
    session::retain(script.lua(), store.clone());
    super::install(&script).unwrap();
    crate::spell::Catalog(BTreeMap::new())
        .install(script.lua())
        .unwrap();
    for (id, inventory_type, item_level) in [
        (1, 1, 20),
        (2, 11, 10),
        (3, 11, 12),
        (4, 17, 40),
        (5, 18, 5),
        (6, 1, 30),
        (8, 0, 90),
    ] {
        item(&mut script, id, inventory_type, item_level);
    }
    script
        .run(
            r#"
        updates = 0
        local f = CreateFrame("Frame")
        f:RegisterEvent("PLAYER_AVG_ITEM_LEVEL_UPDATE")
        f:SetScript("OnEvent", function(_, _, ...) assert(select('#', ...) == 0) updates = updates + 1 end)
        function levels() return table.concat({ GetAverageItemLevel() }, " ") end
    "#,
        )
        .unwrap();
    let bags = Bags {
        carried: vec![
            (0, 1, None),
            (10, 2, None),
            (11, 3, None),
            (15, 4, None),
            (19, 5, Some(vec![6, 8])),
        ],
    };
    (script, bags)
}

/// The three averages a call answers.
fn levels(script: &mut UiScript, bags: &mut Bags) -> String {
    script.hosted(bags, |s| s.eval("return levels()").unwrap())
}

/// The updates a frame brought.
fn updates(script: &mut UiScript, bags: &mut Bags) -> i64 {
    script.hosted(bags, |s| {
        s.run("updates = 0").unwrap();
        s.tick(0.1);
        s.eval("return updates").unwrap()
    })
}

/// `GetAverageItemLevel`: the best item per place over everything carried and over the worn slots,
/// both rings, a two-hander over 16 places, and the first again as the PvP average. A call computes
/// it anew, and `PLAYER_AVG_ITEM_LEVEL_UPDATE` comes once, at the end of the frame it changed in.
#[test]
fn the_average_item_level_takes_the_best_of_each_place() {
    let (mut script, mut bags) = dressed(&session::SessionStore::default());
    // (30 + 12 + 10 + 40) / 16 with the helmet in the bag, (20 + 12 + 10 + 40) / 16 as worn.
    assert_eq!(levels(&mut script, &mut bags), "5.75 5.125 5.75");
    assert_eq!(updates(&mut script, &mut bags), 1);
    assert_eq!(updates(&mut script, &mut bags), 0, "once");
    // A main-hand sword and a shield beat the two-hander: (30 + 12 + 10 + 50 + 50) / 17.
    item(&mut script, 9, 21, 50);
    item(&mut script, 10, 14, 50);
    bags.carried.extend([(20, 9, None), (21, 10, None)]);
    assert_eq!(updates(&mut script, &mut bags), 0, "nothing told of them");
    script.fire_event("SKILL_LINES_CHANGED", Vec::new());
    assert_eq!(updates(&mut script, &mut bags), 1);
    let total: f64 = script.hosted(&mut bags, |s| {
        s.eval("return (GetAverageItemLevel())").unwrap()
    });
    assert!((total - 152.0 / 17.0).abs() < 1e-5, "{total}");
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// While a record is on its way the last whole answer stands and nothing is asked twice; its
/// landing computes again, a refusal does not.
#[test]
fn the_average_item_level_waits_for_every_record() {
    let (mut script, mut bags) = dressed(&session::SessionStore::default());
    assert_eq!(updates(&mut script, &mut bags), 0, "no input changed yet");
    assert_eq!(levels(&mut script, &mut bags), "5.75 5.125 5.75");
    assert_eq!(updates(&mut script, &mut bags), 1);
    bags.carried.push((1, 7, None));
    assert_eq!(levels(&mut script, &mut bags), "5.75 5.125 5.75");
    assert_eq!(updates(&mut script, &mut bags), 0);
    item(&mut script, 7, 2, 16);
    assert_eq!(updates(&mut script, &mut bags), 1);
    assert_eq!(levels(&mut script, &mut bags), "6.75 6.125 6.75");
    // An item the server does not know: the answer stays, frame after frame.
    bags.carried.push((2, 11, None));
    assert_eq!(levels(&mut script, &mut bags), "6.75 6.125 6.75");
    pfui_host::item_result(script.lua(), 11, false);
    assert_eq!(updates(&mut script, &mut bags), 0);
    assert_eq!(levels(&mut script, &mut bags), "6.75 6.125 6.75");
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// The answer outlives the interface, as the later clients' player field does: a `/reload` with the
/// same things carried tells of no change.
#[test]
fn a_reload_changes_no_average_item_level() {
    let store = session::SessionStore::default();
    let (mut script, mut bags) = dressed(&store);
    script.fire_event("PLAYER_ENTERING_WORLD", Vec::new());
    assert_eq!(updates(&mut script, &mut bags), 1);
    drop(script);
    let (mut script, mut bags) = dressed(&store);
    script.fire_event("PLAYER_ENTERING_WORLD", Vec::new());
    assert_eq!(updates(&mut script, &mut bags), 0);
    assert_eq!(levels(&mut script, &mut bags), "5.75 5.125 5.75");
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// `IsSpellReactiveReady` answers the verdict and the GUID of whoever holds the points; the book's
/// cast count is the spell's at that slot; `ContainsAnyDisenchantSpell` reads the effects of what
/// the player knows.
#[test]
fn the_spell_checks_read_the_spell_they_name() {
    let mut script = stage();
    crate::spell::Catalog(BTreeMap::from([
        (14251, spell("Riposte", Vec::new(), 2)),
        (6603, spell("Attack", Vec::new(), 78)),
        (20484, spell("Rebirth", vec![(10, 2)], 18)),
        (13262, spell("Disenchant", Vec::new(), 99)),
    ]))
    .install(script.lua())
    .unwrap();
    set_instances(
        script.lua(),
        [(
            (0, 1),
            Instance {
                guid: 1,
                item_id: 10,
                count: 5,
                uses: 0,
                bound: false,
                name: Some("Maple Seed".into()),
            },
        )],
    );
    let slot = |id: u32| SpellSlotView {
        spell_id: id,
        ..Default::default()
    };
    script.set_spellbook(SpellBookState {
        tabs: vec![
            SpellTabView {
                name: SpellTabName::General,
                texture: Some("Interface\\Icons\\General".into()),
                offset: 0,
                num_spells: 1,
            },
            SpellTabView {
                name: SpellTabName::Line("Restoration".into()),
                texture: Some("Interface\\Icons\\Leaf".into()),
                offset: 1,
                num_spells: 1,
            },
            SpellTabView {
                name: SpellTabName::Missing,
                texture: None,
                offset: 2,
                num_spells: 0,
            },
        ],
        slots: vec![slot(6603), slot(20484)],
    });
    script.hosted(&mut Bags::default(), |s| {
        s.run(
            r#"
        GENERAL = "Allgemein"
        local ready, holder = C_Spell.IsSpellReactiveReady(14251)
        assert(ready == true and holder == "0x0000000000000009", tostring(holder))
        ready, holder = C_Spell.IsSpellReactiveReady(6603)
        assert(ready == false and holder == nil)
        assert(C_Spell.IsSpellReactiveReady("no such spell") == false)

        local book = C_SpellBook
        assert(C_Spell.GetSpellCastCount(20484) == 2)
        assert(book.GetSpellBookItemCastCount(2, "spell") == 2)
        assert(book.GetSpellBookItemCastCount(1, "spell") == 0)
        assert(book.GetSpellBookItemCastCount(9, "spell") == 0)

        assert(book.GetNumSpellBookSkillLines() == 3)
        local line = book.GetSpellBookSkillLineInfo(1)
        assert(line.name == "Allgemein" and line.iconID == "Interface\\Icons\\General")
        assert(line.itemIndexOffset == 0 and line.numSpellBookItems == 1)
        assert(line.isGuild == false and line.shouldHide == false)
        line = book.GetSpellBookSkillLineInfo("2")
        assert(line.name == "Restoration" and line.itemIndexOffset == 1)
        assert(book.GetSpellBookSkillLineInfo(3).name == nil)
        assert(book.GetSpellBookSkillLineInfo(4) == nil and book.GetSpellBookSkillLineInfo(0) == nil)
        assert(book.ContainsAnyDisenchantSpell() == false)
    "#,
        )
        .unwrap();
    });
    benilla_ui::script::pfui_host::units::set_known_spells(script.lua(), [13262]);
    assert!(script
        .eval::<bool>("return C_SpellBook.ContainsAnyDisenchantSpell()")
        .unwrap());
    script
        .run(
            r#"C_Spell.UnitCastingInfo = function(unit) return unit, 7 end
            local unit, seven = C_Spell.CastingInfo()
            assert(unit == "player" and seven == 7)"#,
        )
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// `GetPlayerAuraBySpellID`: the player's aura of that spell, buff or debuff, into the table given
/// if there is one, which a miss leaves alone.
#[test]
fn an_aura_is_found_by_its_spell() {
    use benilla_ui::script::pfui_host::auras::Aura;
    let mut script = stage();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        ..Default::default()
    });
    let aura = |slot, spell_id, helpful| Aura {
        slot,
        crowd_control: false,
        source_guid: None,
        self_only: false,
        applies_aura: false,
        immunities: Vec::new(),
        state: benilla_ui::script::AuraState {
            spell_id,
            name: Some(format!("Aura {spell_id}")),
            helpful,
            ..Default::default()
        },
    };
    super::aura_tests::feed_sourced(
        script.lua(),
        3,
        vec![aura(0, 1126, true), aura(33, 589, false)],
    );
    script
        .run(
            r#"
        local get = C_UnitAuras.GetPlayerAuraBySpellID
        assert(get(1126).name == "Aura 1126" and get("589").name == "Aura 589")
        assert(get(589.9).spellId == 589 and get(17) == nil and get(0) == nil and get() == nil)
        local mine = { kept = 1 }
        assert(get(17, mine) == nil and mine.spellId == nil)
        assert(get(589, mine) == mine and mine.spellId == 589 and mine.kept == 1)
        assert(C_UnitAuras.GetUnitAuraBySpellID("player", 1126).isHelpful == true)
        assert(C_UnitAuras.GetUnitAuraBySpellID("target", 1126) == nil)
    "#,
        )
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// `GetFactionStandings`: every faction with a slot, met or not; a row with no slot or no id is
/// left out.
#[test]
fn the_standings_list_every_faction_with_a_slot() {
    let mut script = stage();
    let row = |faction_id: u32, rep_list_id: u32, standing: i32, visible: bool| FactionEntry {
        faction_id,
        rep_list_id,
        parent_id: 0,
        name: format!("Faction {faction_id}"),
        description: String::new(),
        standing,
        standing_id: 4,
        bar_min: 0,
        bar_max: 3000,
        visible,
        is_header: false,
        at_war: false,
        can_toggle_at_war: false,
        inactive: false,
    };
    script.set_reputation(ReputationState {
        entries: vec![
            row(69, 2, 3100, true),
            row(87, 9, -6500, false),
            row(911, 64, 12, true),
            row(0, 5, 13, true),
        ],
        watched: None,
    });
    script
        .run(
            r#"
        local list, n = C_Reputation.GetFactionStandings(), 0
        for _ in pairs(list) do n = n + 1 end
        assert(n == 2 and list[69] == 3100 and list[87] == -6500, n)
    "#,
        )
        .unwrap();
}

/// `GetRecentSoundFiles`: what the client opened, the newest first, each once, with whether it was
/// muted. The list is the process's, so other tests' files may stand between these.
#[test]
fn the_recent_sound_files_come_newest_first() {
    use benilla_ui::script::pfui_host::sounds::refuse;
    let script = stage();
    script
        .run(r#"assert(MuteSoundFile("Sound/Small/MUTED.wav") == true and MuteSoundFile("") == false)"#)
        .unwrap();
    assert!(!refuse("Sound\\Small\\First.wav"));
    assert!(refuse("Sound\\Small\\Muted.wav"));
    assert!(!refuse("sound\\small\\first.wav"), "opened again");
    script
        .run(
            r#"
        local mine = {}
        for _, row in ipairs(C_Sound.GetRecentSoundFiles()) do
          if strfind(strlower(row.file), "sound\\small\\", 1, true) then table.insert(mine, row) end
        end
        assert(table.getn(mine) == 2, table.getn(mine))
        assert(mine[1].file == "Sound\\Small\\First.wav" and mine[1].muted == false, mine[1].file)
        assert(mine[2].file == "Sound\\Small\\Muted.wav" and mine[2].muted == true)
        assert(mine[1].time >= mine[2].time and type(mine[1].time) == "number")
        assert(UnmuteSoundFile("sound\\small\\muted.wav") == true)
    "#,
        )
        .unwrap();
    assert!(!refuse("Sound\\Small\\Muted.wav"));
}

/// `UnitPowerDisplayMod`: rage is kept in tenths and happiness in thousandths, anything else reads
/// 1; `InCombatLockdown` is always false, as 1.12 locks no frame.
#[test]
fn the_power_divisor_and_the_lockdown() {
    stage()
        .run(
            r#"
        assert(UnitPowerDisplayMod(1) == 10 and UnitPowerDisplayMod("27") == 1000)
        assert(UnitPowerDisplayMod(0) == 1 and UnitPowerDisplayMod(4) == 1 and UnitPowerDisplayMod() == 1)
        assert(UnitPowerDisplayMod(-2) == 1 and UnitPowerDisplayMod({}) == 1)
        assert(InCombatLockdown() == false)
    "#,
        )
        .unwrap();
}

/// `chat/Send.cpp`: the language by its id, the race's own for nil, and nothing sent for an id with
/// no row; a name still goes as 1.12 takes it.
#[test]
fn a_chat_line_names_its_language_by_id() {
    let mut s = stage();
    s.keep_calls();
    s.set_unit(
        "player",
        Some(UnitState {
            exists: true,
            ..Default::default()
        }),
    );
    s.set_language_table(vec![(1, "Orcish".into()), (7, "Common".into())]);
    s.run(
        r#"
        local send = C_ChatInfo.SendChatMessage
        send('a', 'SAY', 7)
        send('b')
        send('c', 'WHISPER', 1.9, 'Bob')
        send('d', 'SAY', 3)
        send('e', 'SAY', -1)
        send('f', 'YELL', 'common')
        local ok, message = pcall(send, 'g', 'SAY', 'Klingon')
        assert(not ok and string.find(message, 'Unknown language', 1, true), message)
        "#,
    )
    .unwrap();
    let sent: Vec<_> = s
        .take_chat_sends()
        .into_iter()
        .map(|c| (c.text, c.language, c.target))
        .collect();
    assert_eq!(
        sent,
        [
            ("a".to_string(), Some(7), None),
            ("b".to_string(), None, None),
            ("c".to_string(), Some(1), Some("Bob".to_string())),
            ("f".to_string(), Some(7), None),
        ]
    );
}

/// `security/Restrictions.cpp`: every region takes the aspects and keeps none.
#[test]
fn forbidden_aspects_are_taken_and_forgotten() {
    let s = stage();
    s.run(
        r#"
        local f = CreateFrame('Button')
        for _, region in ipairs({ f, f:CreateTexture(), f:CreateFontString() }) do
          assert(region:AddForbiddenAspects(Enum.ForbiddenAspect.ChangeParent) == nil)
          region:AddForbiddenAspects('4')
          local ok, message = pcall(region.AddForbiddenAspects, region)
          assert(not ok and string.find(message, 'number expected, got no value', 1, true), message)
        end
        "#,
    )
    .unwrap();
}
