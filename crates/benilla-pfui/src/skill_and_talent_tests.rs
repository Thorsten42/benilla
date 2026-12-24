//! The getters over the skill-line, mechanic and talent tables (`spell/SkillLine.cpp`,
//! `spell/Level.cpp`, `spell/Mechanic.cpp`, `talent/Info.cpp`, `talent/SpellSet.cpp`,
//! `talent/Tooltip.cpp`), read from tables whose rows do not lie by id.

use std::collections::BTreeMap;

use benilla_ui::script::{
    SkillEntry, SkillsState, SpellBookState, SpellSlotView, SpellTooltipView, UiScript, UnitGuids,
    UnitState,
};

use crate::spell::lines::Catalog;
use crate::spell::{Record, Spell};

/// Class bits: warrior 1, priest 5, mage 8; race bits: human 1, undead 5.
const WARRIOR: u32 = 1;
const PRIEST: u32 = 1 << 4;
const MAGE: u32 = 1 << 7;
const HUMAN: u32 = 1;
const UNDEAD: u32 = 1 << 4;

/// A table under construction: its rows and the string block, which starts with the empty string.
struct Dbc {
    columns: usize,
    rows: Vec<Vec<u32>>,
    text: Vec<u8>,
}

impl Dbc {
    fn new(columns: usize) -> Self {
        Self {
            columns,
            rows: Vec::new(),
            text: vec![0],
        }
    }

    /// A row of the given cells, 0 in every other column.
    fn row(mut self, cells: &[(usize, u32)], strings: &[(usize, &str)]) -> Self {
        let mut row = vec![0; self.columns];
        for &(at, value) in cells {
            row[at] = value;
        }
        for &(at, text) in strings {
            row[at] = self.text.len() as u32;
            self.text.extend(text.as_bytes());
            self.text.push(0);
        }
        self.rows.push(row);
        self
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = b"WDBC".to_vec();
        for word in [
            self.rows.len(),
            self.columns,
            self.columns * 4,
            self.text.len(),
        ] {
            out.extend((word as u32).to_le_bytes());
        }
        out.extend(self.rows.iter().flatten().flat_map(|w| w.to_le_bytes()));
        out.extend(&self.text);
        out
    }
}

/// `SkillLineAbility.dbc`: `(id, line, spell, race mask, class mask, excluded races, excluded
/// classes, superseded by)`, in the file's order.
fn abilities() -> Dbc {
    let mut table = Dbc::new(15);
    for [id, line, spell, race, class, not_race, not_class, next] in [
        // The mage's row for spell 500 lies ahead of the priest's in the file, behind it by id.
        [11, 237, 500, 0, MAGE, 0, 0, 0],
        [10, 613, 500, 0, PRIEST, 0, 0, 0],
        // A row with no line, then one that fits no mage.
        [12, 0, 501, 0, 0, 0, 0, 0],
        [13, 6, 501, 0, PRIEST, 0, 0, 0],
        // Mages are left out of the first row, humans of the second.
        [14, 8, 502, 0, 0, 0, MAGE, 0],
        [15, 613, 502, 0, 0, HUMAN, 0, 0],
        [16, 6, 502, 0, 0, 0, 0, 0],
        // By race, and a line `SkillLine.dbc` lacks.
        [17, 613, 503, UNDEAD, 0, 0, 0, 0],
        [18, 237, 503, HUMAN, 0, 0, 0, 0],
        [19, 999, 504, 0, 0, 0, 0, 0],
        // The level walk: a racial ahead by id of a class spell that lies ahead of it here.
        [31, 8, 601, 0, MAGE, 0, 0, 0],
        [30, 0, 600, HUMAN, 0, 0, 0, 0],
        [32, 8, 601, 0, MAGE, 0, 0, 0],
        [33, 8, 602, 0, u32::MAX, 0, 0, 0],
        [34, 8, 603, 0, 0, 0, 0, 0],
        [35, 8, 604, 0, MAGE, 0, 0, 0],
        [36, 8, 605, 0, MAGE, 0, 0, 0],
        [37, 8, 606, 0, MAGE, HUMAN, 0, 0],
        [38, 8, 607, UNDEAD, MAGE, 0, 0, 0],
        [39, 8, 608, 0, MAGE, 0, 0, 0],
        [40, 8, 609, 0, MAGE, 0, 0, 0],
        [41, 8, 610, 0, MAGE | PRIEST, 0, 0, 0],
        // The ranks a trainer teaches past a talent's own.
        [50, 8, 1101, 0, MAGE, 0, 0, 3001],
        [51, 8, 3001, 0, MAGE, 0, 0, 3002],
    ] {
        table = table.row(
            &[
                (0, id),
                (1, line),
                (2, spell),
                (3, race),
                (4, class),
                (5, not_race),
                (6, not_class),
                (8, next),
            ],
            &[],
        );
    }
    table
}

fn read(path: &str) -> Option<Vec<u8>> {
    let named = |columns, names: &[(u32, usize, &str)]| {
        names
            .iter()
            .fold(Dbc::new(columns), |t, &(id, at, name)| {
                t.row(&[(0, id)], &[(at, name)])
            })
            .bytes()
    };
    Some(match path {
        "DBFilesClient/SkillLineAbility.dbc" => abilities().bytes(),
        // German is the fourth locale column; a line without it shows the English name.
        "DBFilesClient/SkillLine.dbc" => Dbc::new(22)
            .row(&[(0, 237)], &[(3, "Arcane"), (6, "Arkan")])
            .row(&[(0, 6)], &[(3, "Frost")])
            .row(&[(0, 8)], &[(3, "Fire"), (6, "Feuer")])
            .row(&[(0, 613)], &[(3, "Discipline")])
            .bytes(),
        "DBFilesClient/SpellMechanic.dbc" => Dbc::new(10)
            .row(&[(0, 17)], &[(1, "polymorphed"), (4, "verwandelt")])
            .row(&[(0, 3)], &[])
            .bytes(),
        // The mage's trees as 1.12's file has them: the lowest id is the second.
        "DBFilesClient/TalentTab.dbc" => Dbc::new(15)
            .row(&[(0, 81), (12, MAGE)], &[])
            .row(&[(0, 161), (12, WARRIOR)], &[])
            .row(&[(0, 41), (12, MAGE)], &[])
            .row(&[(0, 7), (12, 0)], &[])
            .bytes(),
        "DBFilesClient/Talent.dbc" => Dbc::new(21)
            .row(&[(0, 30), (1, 81), (4, 1001), (5, 1002)], &[])
            .row(&[(0, 10), (1, 41), (4, 2001)], &[])
            .row(&[(0, 20), (1, 81), (4, 1101), (5, 1102), (6, 1103)], &[])
            .row(&[(0, 40), (1, 7), (4, 605)], &[])
            .bytes(),
        "DBFilesClient/ChrRaces.dbc" => named(29, &[(1, 15, "Human"), (5, 15, "Scourge")]),
        "DBFilesClient/ChrClasses.dbc" => named(
            17,
            &[(1, 14, "WARRIOR"), (5, 14, "PRIEST"), (8, 14, "MAGE")],
        ),
        _ => return None,
    })
}

fn spell(name: &str, level: u32, attributes: u32, mechanic: u32) -> Spell {
    Spell {
        name: name.into(),
        rank: String::new(),
        icon: None,
        created_item: 0,
        dispel: 0,
        attributes,
        reagents: Vec::new(),
        effects: vec![BTreeMap::new(); 3],
        cast_time: 0,
        min_range: 0.0,
        max_range: 0.0,
        cost: 0,
        power_type: 0,
        funnel: false,
        swing: None,
        school: 0,
        mechanic,
        prevention_type: 0,
        enchant_target: None,
        record: Record {
            base_level: level,
            ..Default::default()
        },
    }
}

/// The layer over the tables above, as a client in `locale` reads them.
fn stage_in(locale: &str) -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    super::tests::load_tooltip_template(&script);
    let spells = crate::spell::Catalog(BTreeMap::from([
        (118, spell("Polymorph", 8, 0, 17)),
        (133, spell("Fireball", 1, 0, 0)),
        (134, spell("Nameless", 1, 0, 3)),
        (135, spell("Rowless", 1, 0, 99)),
        (600, spell("Racial", 6, 0, 0)),
        (601, spell("Class spell", 6, 0, 0)),
        (602, spell("Junk mask", 6, 0, 0)),
        (603, spell("Recipe", 6, 0, 0)),
        (604, spell("Hidden", 6, 0x80, 0)),
        (605, spell("Talent", 6, 0, 0)),
        (606, spell("Not for humans", 6, 0, 0)),
        (607, spell("For undead", 6, 0, 0)),
        (608, spell("Later", 8, 0, 0)),
        // 609 has no record.
        (610, spell("Shared", 6, 0, 0)),
        (1001, spell("Mind Flay", 20, 0, 0)),
        (4001, spell("Mind Flay", 28, 0, 0)),
        (4002, spell("Mind Blast", 10, 0, 0)),
    ]));
    spells.install(script.lua()).unwrap();
    Catalog::read(&read, locale)
        .unwrap()
        .install(script.lua(), &spells)
        .unwrap();
    script
}

fn stage() -> UiScript {
    stage_in("enUS")
}

fn play(script: &mut UiScript, class: &str, race: &str, level: u32) {
    script.set_unit(
        "player",
        Some(UnitState {
            exists: true,
            has_object: true,
            class: Some(class.into()),
            class_file: Some(class.to_uppercase()),
            race: Some(race.into()),
            race_file: Some(race.into()),
            level,
            ..Default::default()
        }),
    );
}

/// `GetSpellSkillLine`: the player's own row wins over an earlier one, a row that leaves the
/// player out does not count, a spell without one answers its first line; the rows go by id.
#[test]
fn a_spells_skill_line_is_the_players() {
    let mut script = stage();
    let line = |script: &UiScript, spell: u32| {
        script
            .eval::<String>(&format!(
                "local name, id = C_SpellBook.GetSpellSkillLine({spell})
                 return tostring(name) .. ' ' .. tostring(id)"
            ))
            .unwrap()
    };
    assert_eq!(
        line(&script, 500),
        "Discipline 613",
        "no player: the lowest id"
    );
    play(&mut script, "Mage", "Human", 6);
    assert_eq!(line(&script, 500), "Arcane 237");
    assert_eq!(
        line(&script, 501),
        "Frost 6",
        "no row fits, the first with a line"
    );
    assert_eq!(
        line(&script, 502),
        "Frost 6",
        "past the two that leave us out"
    );
    assert_eq!(line(&script, 503), "Arcane 237", "our race's");
    assert_eq!(line(&script, 504), "nil nil", "a line with no row");
    assert_eq!(line(&script, 7777), "nil nil");
    play(&mut script, "Priest", "Scourge", 6);
    assert_eq!(line(&script, 500), "Discipline 613");
    assert_eq!(line(&script, 502), "Fire 8");
    assert_eq!(line(&script, 503), "Discipline 613");
    script
        .run(
            "assert(select('#', C_SpellBook.GetSpellSkillLine('x')) == 2)
             assert(C_SpellBook.GetSpellSkillLine(-1) == nil)
             assert(C_SpellBook.GetSkillLineName(8) == 'Fire' and C_SpellBook.GetSkillLineName('6') == 'Frost')
             assert(C_SpellBook.GetSkillLineName(5) == nil and C_SpellBook.GetSkillLineName({}) == nil)",
        )
        .unwrap();
    let names: String = stage_in("deDE")
        .eval("return C_SpellBook.GetSkillLineName(8) .. C_SpellBook.GetSkillLineName(6)")
        .unwrap();
    assert_eq!(names, "FeuerFrost", "the client's language, else English");
}

/// `GetSkillLineRank`: rank, maximum and the permanent bonus of a line the player has.
#[test]
fn a_skill_lines_rank_is_the_players() {
    let mut script = stage();
    script.set_skills(SkillsState {
        entries: vec![SkillEntry {
            skill_id: 8,
            name: "Fire".into(),
            value: 25,
            max: 30,
            mono: false,
            temp_bonus: 9,
            perm_bonus: 5,
            min_level: 0,
            cost_index: 0,
            category_id: 7,
            category_name: "Class Skills".into(),
            category_order: 1,
            description: String::new(),
            abandonable: false,
            step: 0,
            flags: 0,
            tier_id: 0,
        }],
    });
    script
        .run(
            "local rank, max, bonus = C_SpellBook.GetSkillLineRank(8)
             assert(rank == 25 and max == 30 and bonus == 5)
             assert(C_SpellBook.GetSkillLineRank(6) == nil and C_SpellBook.GetSkillLineRank(0) == nil)
             assert(C_SpellBook.GetSkillLineRank() == nil)",
        )
        .unwrap();
}

/// `GetCurrentLevelSpells`: the class spells and racials of a level, in the order of the rows'
/// ids, each once; a talent, a hidden spell, a junk class mask, a recipe and what the player's
/// class or race does not take left out.
#[test]
fn a_levels_spells_are_the_players_class_and_race() {
    let mut script = stage();
    let list = |script: &UiScript, level: &str| {
        script
            .eval::<String>(&format!(
                "return table.concat(C_SpellBook.GetCurrentLevelSpells({level}), ' ')"
            ))
            .unwrap()
    };
    assert_eq!(list(&script, "6"), "", "no player");
    play(&mut script, "Mage", "Human", 6);
    assert_eq!(list(&script, ""), "600 601 610");
    for ours in ["0", "-3", "'x'", "6.9"] {
        assert_eq!(list(&script, ours), "600 601 610", "{ours}");
    }
    assert_eq!(list(&script, "8"), "608");
    assert_eq!(list(&script, "7"), "");
    play(&mut script, "Mage", "Scourge", 6);
    assert_eq!(list(&script, ""), "601 606 607 610");
    play(&mut script, "Priest", "Human", 6);
    assert_eq!(list(&script, ""), "600 610");
}

/// `GetSpellMechanicByID`: the mechanic and its English name whatever the client's language; 0
/// and nil for none; no value for an unknown spell.
#[test]
fn a_spells_mechanic_answers_its_english_name() {
    for locale in ["enUS", "deDE"] {
        stage_in(locale)
            .run(
                "local id, name = C_Spell.GetSpellMechanicByID(118)
                 assert(id == 17 and name == 'polymorphed', name)
                 for _, spell in ipairs({ 133, 134, 135 }) do
                   assert(select('#', C_Spell.GetSpellMechanicByID(spell)) == 2)
                   assert(select(2, C_Spell.GetSpellMechanicByID(spell)) == nil)
                 end
                 assert(C_Spell.GetSpellMechanicByID(133) == 0)
                 assert(C_Spell.GetSpellMechanicByID(134) == 3 and C_Spell.GetSpellMechanicByID(135) == 99)
                 assert(select('#', C_Spell.GetSpellMechanicByID(7777)) == 0)",
            )
            .unwrap();
    }
}

/// `GetTalentIDByIndex` and `GetTalentSpellID` for a class: its trees and their talents in the
/// files' order, a tree of no class for every one, rank 1 by default, and no value past a tree, a
/// talent or its ranks.
#[test]
fn another_classs_talents_lie_in_the_files_order() {
    stage()
        .run(
            r##"
        local function is(got, want, what) assert(got == want, what .. ": " .. tostring(got)) end
        local function none(...) assert(select("#", ...) == 0, "a value where none belongs") end
        is(GetTalentIDByIndex(1, 1, 8), 30, "the first tree's first")
        is(GetTalentIDByIndex(1, 2, 8), 20, "behind a talent of another tree")
        is(GetTalentIDByIndex(2, 1, 8), 10, "the second tree")
        is(GetTalentIDByIndex(3, 1, 8), 40, "the tree of every class")
        is(GetTalentIDByIndex(2, 1, 1), 40, "the warrior's second")
        none(GetTalentIDByIndex(1, 1, 1))
        none(GetTalentIDByIndex(1, 3, 8))
        none(GetTalentIDByIndex(4, 1, 8))
        none(GetTalentIDByIndex(1, 1, 0))
        none(GetTalentIDByIndex(1, 1, 32))
        none(GetTalentIDByIndex(0, 1, 8))
        none(GetTalentIDByIndex(1, -1, 8))
        none(GetTalentIDByIndex(1/0, 1, 8))
        is(GetTalentSpellID(1, 2, nil, 8), 1101, "rank 1 by default")
        is(GetTalentSpellID("1", 2.9, 3, "8"), 1103, "rank 3")
        none(GetTalentSpellID(1, 2, 4, 8))
        none(GetTalentSpellID(1, 2, 0, 8))
        none(GetTalentSpellID(1, 2, 10, 8))
        none(GetTalentSpellID(1, 9, nil, 8))
        local function usage(want, f, ...)
          local ok, err = pcall(f, unpack(arg))
          assert(not ok and string.find(err, want, 1, true), tostring(err))
        end
        usage("Usage: GetTalentSpellID(tabIndex, talentIndex[, rank[, classID]])", GetTalentSpellID, 1)
        usage("Usage: GetTalentIDByIndex(tabIndex, talentIndex[, classID])", GetTalentIDByIndex, {}, 1)
        "##,
        )
        .unwrap();
}

/// The same two for the player's own tree, counted from 1: the learned rank's spell, rank 1's
/// for a talent not learned.
#[test]
fn the_players_own_talents_count_from_one() {
    let mut script = stage();
    script.set_talents(super::classicapi_tests::preview_talents(4));
    script
        .run(
            r##"
        local function is(got, want, what) assert(got == want, what .. ": " .. tostring(got)) end
        local function none(...) assert(select("#", ...) == 0, "a value where none belongs") end
        is(GetTalentIDByIndex(1, 1), 100, "tab 1 talent 1")
        is(GetTalentIDByIndex(1, 3), 102, "tab 1 talent 3")
        is(GetTalentIDByIndex(2, 1), 200, "tab 2 talent 1")
        none(GetTalentIDByIndex(1, 4))
        none(GetTalentIDByIndex(3, 1))
        none(GetTalentIDByIndex(0, 1))
        is(GetTalentSpellID(1, 1), 13, "the third rank learned")
        is(GetTalentSpellID(1, 1, 5), 15, "a rank asked for")
        is(GetTalentSpellID(2, 1), 41, "none learned")
        none(GetTalentSpellID(1, 1, 6))
        none(GetTalentSpellID(1, 1, 10))
        "##,
        )
        .unwrap();
}

/// `SetTalentByID`: a talent of ours is the talent tooltip at its own place in the trees, one of
/// another class its first rank's spell with the rank beside the name, as a spell link's; what an
/// addon put on the tooltip in `SetTalent`'s and `SetSpellByID`'s place does not run.
#[test]
fn a_talents_tooltip_finds_it_by_id() {
    let mut script = stage();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        held: [(3, 0)].into_iter().collect(),
        ..Default::default()
    });
    script.set_talents(super::classicapi_tests::preview_talents(4));
    script.set_spell_tooltip(
        1001,
        SpellTooltipView {
            name: "Mind Flay".into(),
            rank: Some("Rank 1".into()),
            ..Default::default()
        },
    );
    script
        .run(
            r##"
        TOOLTIP_TALENT_RANK = 'Rank %d/%d'
        local owner = CreateFrame('Frame')
        local tip = CreateFrame('GameTooltip', 'TalentTip', owner, 'TestTooltipTemplate')
        tip.SetTalent = function() error('an addon SetTalent') end
        tip.SetSpellByID = function() error('an addon SetSpellByID') end
        tip.ClearLines = function() error('an addon ClearLines') end
        local function shown(method, arg)
          tip:SetOwner(owner, 'ANCHOR_NONE')
          assert(select('#', tip[method](tip, arg)) == 0)
          local right = TalentTipTextRight1
          return (TalentTipTextLeft1:GetText() or '') .. '|' .. (right:IsShown() and right:GetText() or '')
        end
        local function is(got, want) assert(got == want, got) end
        is(shown('SetTalentByID', 100), 'Rank 3/5|')
        is(shown('SetTalentByID', '200'), 'Rank 0/3|')
        is(shown('SetTalentByID', 30), 'Mind Flay|Rank 1')
        is(shown('SetHyperlink', '|cff71d5ff|Hspell:1001|h[Mind Flay]|h|r'), 'Mind Flay|Rank 1')
        for _, id in ipairs({ 31, 0, -5, 1/0 }) do tip:SetTalentByID(id) end
        assert(tip:SetHyperlink('spell:0') == nil and tip:NumLines() == 0)
        for _, bad in ipairs({ 'x', {} }) do
          local ok, err = pcall(tip.SetTalentByID, tip, bad)
          assert(not ok and string.find(err, 'Usage: GameTooltip:SetTalentByID(talentID)', 1, true))
        end
        "##,
        )
        .unwrap();
}

/// `IsClassTalentSpellBookItem`: a talent's own ranks, the ranks that supersede them, and a spell
/// of the same name; never a pet's.
#[test]
fn a_book_spell_of_a_talents_line_is_a_talent() {
    let mut script = stage();
    let slot = |spell_id: u32| SpellSlotView {
        spell_id,
        ..Default::default()
    };
    script.set_spellbook(SpellBookState {
        tabs: Vec::new(),
        slots: [1103, 3002, 4001, 4002].map(slot).into(),
    });
    let talents: String = script
        .eval(
            r##"
        local out = {}
        for i = 1, 5 do out[i] = tostring(C_SpellBook.IsClassTalentSpellBookItem(i, 0)) end
        assert(C_SpellBook.IsClassTalentSpellBookItem(1) == true)
        assert(C_SpellBook.IsClassTalentSpellBookItem(1, 1) == false, 'the pet bank')
        assert(C_SpellBook.IsClassTalentSpellBookItem('x') == false)
        return table.concat(out, ' ')
        "##,
        )
        .unwrap();
    assert_eq!(talents, "true true true false false");
}
