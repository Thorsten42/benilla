use super::*;
use benilla_ui::script::{CallHost, CallTail, ScriptCall, UiScript, UnitGuids};

/// A DBC of `columns` with `rows`, its strings after them.
fn dbc(columns: usize, rows: &[Vec<u32>], text: &[u8]) -> Vec<u8> {
    let mut out = b"WDBC".to_vec();
    for word in [rows.len(), columns, columns * 4, text.len()] {
        out.extend((word as u32).to_le_bytes());
    }
    for row in rows {
        assert_eq!(row.len(), columns);
        out.extend(row.iter().flat_map(|w| w.to_le_bytes()));
    }
    out.extend(text);
    out
}

fn read(path: &str) -> Option<Vec<u8>> {
    match path {
        "DBFilesClient/Spell.dbc" => {
            let mut row = vec![0; 173];
            row[0] = 133;
            row[37] = 24.5f32.to_bits();
            row[42] = -1i32 as u32;
            row[58] = -1i32 as u32;
            row[61..64].copy_from_slice(&[2, 6, 0]);
            // German, the fourth locale column.
            row[123] = 1;
            row[132] = 6;
            row[161] = 5;
            row[162] = 1;
            Some(dbc(173, &[row], b"\0Ball\0Rang 1\0"))
        }
        "DBFilesClient/SpellIcon.dbc" => Some(dbc(
            2,
            &[vec![1, 1], vec![2, 7]],
            b"\0Icon\\A\0I\\INV_Misc_QuestionMark\0",
        )),
        "DBFilesClient/SpellRange.dbc" => {
            let mut row = vec![0; 22];
            row[..5].copy_from_slice(&[4, 8f32.to_bits(), 30f32.to_bits(), 2, 1]);
            Some(dbc(22, &[row], b"\0Medium\0"))
        }
        "DBFilesClient/ItemDisplayInfo.dbc" => {
            let mut row = vec![0; 23];
            row[0] = 7;
            row[5] = 1;
            Some(dbc(23, &[row], b"\0INV_Sword_01\0"))
        }
        _ => None,
    }
}

fn fixture() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    crate::install(&script).unwrap();
    set_files(script.lua(), read, "deDE");
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: 5,
        ..Default::default()
    });
    script
}

/// Item 17 is held, unit 5 in view, unit 6 a member out of view, unit 7 its pet.
struct Host {
    asked: Vec<bool>,
}

impl CallHost for Host {
    fn apply(&mut self, _: &mut UiScript, _: ScriptCall) -> Option<CallTail> {
        None
    }

    fn read_live(&mut self, ask: &mut live::LiveAsk<'_>) -> bool {
        let asked = &mut self.asked;
        ask.answer(|q: &query::Item| {
            asked.push(q.ask);
            (q.entry == 17).then(|| {
                let mut words = vec![0; ITEM_WORDS];
                words[14] = 60;
                words[36] = -4i32 as u32;
                words[51] = 2.5f32.to_bits();
                words[116] = 9;
                Record {
                    words,
                    strings: vec![("displayName", "Blade".into()), ("description", "".into())],
                }
            })
        }) || ask.answer(|q: &query::Unit| {
            let mut words = vec![0; UNIT_WORDS];
            Some(match q.0 {
                5 => {
                    words[16] = 3;
                    words[22] = 1337;
                    words[47 + 32] = 589;
                    words[113] = 0x0403_0201;
                    words[130] = 1.5f32.to_bits();
                    Some(query::UnitRecord::InView(Record {
                        words,
                        strings: Vec::new(),
                    }))
                }
                6 | 7 => {
                    words[..5].copy_from_slice(&[q.0 as u32, 0, 1, 0, 50]);
                    words[10] = -10i32 as u32;
                    let pet = q.0 == 7;
                    let record = Record {
                        words,
                        strings: if pet {
                            vec![("name", "Fang".into())]
                        } else {
                            Vec::new()
                        },
                    };
                    Some(if pet {
                        query::UnitRecord::MemberPet(record)
                    } else {
                        query::UnitRecord::Member(record)
                    })
                }
                _ => None,
            })
        }) || ask.answer(|q: &query::Modifier| match q.op {
            0 => Some((0, 110)),
            1 => Some((5, 90)),
            _ => None,
        }) || ask.answer(|q: &query::Duration| Some(if q.unmodified { 8000 } else { 10_000 }))
            || ask.answer(|_: &query::SpellPower| {
                Some(([1, 2, 30, 4, 5, 6, 7], [0, 0, -10, 0, 0, 0, 0]))
            })
    }
}

fn hosted(lua: &str) -> Vec<bool> {
    let mut script = fixture();
    let mut host = Host { asked: Vec::new() };
    script.hosted(&mut host, |script| script.run(lua).unwrap());
    host.asked
}

#[test]
fn spell_records_answer_every_field_in_the_clients_language() {
    fixture()
        .run(
            r#"
      local r = GetSpellRec(133)
      assert(r.id == 133 and r.speed == 24.5 and r.name == 'Ball' and r.rank == 'Rang 1')
      assert(r.description == '' and r.equippedItemClass == -1)
      assert(r.spellFamilyFlags == 4294967301)
      assert(getn(r.reagent) == 8 and r.reagent[1] == -1 and r.effect[2] == 6)
      -- The same tables each time, a copy its own.
      assert(GetSpellRec(133) == r and GetSpellRec(133).effect == r.effect)
      assert(GetSpellRec(133, 1) ~= r and GetSpellRec(133, 1).effect ~= r.effect)
      assert(GetSpellRec(133, 0) == r and GetSpellRec(99) == nil and GetSpellRec(-1) == nil)
      assert(GetSpellRecField(133, 'speed') == 24.5 and GetSpellRecField('133', 'name') == 'Ball')
      local e = GetSpellRecField(133, 'effect')
      assert(e[1] == 2 and e ~= r.effect and e == GetSpellRecField(133, 'effect'))
      assert(e ~= GetSpellRecField(133, 'effect', 1) and GetSpellRecField(99, 'nope') == nil)
      local ok, why = pcall(GetSpellRecField, 133, 'nope')
      assert(not ok and string.find(why, 'Unknown field name'))
      ok, why = pcall(GetSpellRec, 'x')
      assert(not ok and string.find(why, 'Usage: GetSpellRec%(spellId, %[copy%]%)'))
      local name, rank = GetSpellNameAndRankForId(133)
      assert(name == 'Ball' and rank == 'Rang 1')
      ok, why = pcall(GetSpellNameAndRankForId, 99)
      assert(not ok and string.find(why, 'Spell not found'))
      assert(GetSpellIconTexture(1) == 'Icon\\A' and GetSpellIconTexture(2) == nil)
      assert(GetSpellIconTexture(3) == nil)
      assert(GetItemIconTexture(7) == 'Interface\\Icons\\INV_Sword_01')
      local min, max, flags, range = GetSpellRangeData(4)
      assert(min == 8 and max == 30 and flags == 2 and range == 'Medium')
      assert(GetSpellRangeData(5) == nil and GetSpellRangeData(-1) == nil)
    "#,
        )
        .unwrap();
}

#[test]
fn a_spells_name_finds_its_slot_book_and_id() {
    use benilla_ui::script::{SpellBookState, SpellSlotView};
    let mut script = fixture();
    let spell = |id: u32, name: &str| SpellSlotView {
        spell_id: id,
        name: name.into(),
        ..Default::default()
    };
    script.set_spellbook(SpellBookState {
        slots: vec![spell(133, "Ball"), spell(116, "Bolt")],
        ..Default::default()
    });
    script
        .run(
            r#"
      local slot, book, id = GetSpellSlotTypeIdForName('Ball')
      assert(slot == 1 and book == 'spell' and id == 133)
      slot, book, id = GetSpellSlotTypeIdForName('Bolt')
      assert(slot == 2 and book == 'spell' and id == 116)
      slot, book, id = GetSpellSlotTypeIdForName('None')
      assert(slot == 0 and book == 'unknown' and id == 0)
      assert(GetSpellIdForName('Bolt') == 116 and GetSpellIdForName('None') == 0)
      assert(not pcall(GetSpellIdForName))
    "#,
        )
        .unwrap();
}

#[test]
fn the_players_numbers_are_read_at_the_call() {
    hosted(
        r#"
      local flat, percent, any = GetSpellModifiers(133, 0)
      assert(flat == 0 and percent == 10 and any == 1)
      flat, percent, any = GetSpellModifiers(133, 1)
      assert(flat == 5 and percent == -10 and any == 1)
      flat, percent, any = GetSpellModifiers(133, 28)
      assert(flat == 0 and percent == 0 and any == 0)
      local _, why = pcall(GetSpellModifiers, 133, 29)
      assert(string.find(why, 'Must be between 0 and 28'))
      _, why = pcall(GetSpellModifiers, 99, 0)
      assert(string.find(why, 'Invalid spell id'))
      _, why = pcall(GetSpellModifiers, 133)
      assert(string.find(why, 'Usage: GetSpellModifiers'))
      assert(GetSpellDuration(133) == 10000 and GetSpellDuration(133, 1) == 8000)
      assert(GetSpellDuration(133, 0) == 10000 and GetSpellDuration(99) == nil)
      local net, pos, neg = {GetSpellPower()}, {GetSpellPower('Positive')}, {GetSpellPower('negative')}
      assert(getn(net) == 7 and net[3] == 20 and pos[3] == 30 and neg[3] == -10)
    "#,
    );
}

#[test]
fn an_item_asks_the_server_but_for_its_level() {
    let asked = hosted(
        r#"
      assert(GetItemLevel(17) == 60)
      local _, why = pcall(GetItemLevel, 18)
      assert(string.find(why, 'Item not found in DBCache'))
      local s = GetItemStats(17)
      assert(s.itemLevel == 60 and s.displayName == 'Blade' and s.description == '')
      assert(s.bonusAmount[1] == -4 and s.maxDamage[1] == 2.5 and getn(s.resistances) == 7)
      assert(s.bagFamily == 9 and s.duration == 0)
      assert(GetItemStats(17) == s and GetItemStats(17, 1) ~= s)
      assert(GetItemStats(18) == nil and GetItemStatsField(18, 'class') == nil)
      assert(GetItemStatsField(17, 'displayName') == 'Blade')
      _, why = pcall(GetItemStatsField, 17, 'nope')
      assert(string.find(why, 'Unknown field name'))
    "#,
    );
    assert_eq!(asked[..3], [false, false, true]);
}

#[test]
fn a_unit_out_of_view_answers_its_group_record() {
    hosted(
        r#"
      assert(GetUnitGUID('target') == '0x0000000000000005' and GetUnitGUID('party1') == nil)
      local u = GetUnitData('target')
      assert(u.health == 1337 and u.target == '0x0000000000000003' and u.combatReach == 1.5)
      assert(u.charm == '0x0000000000000000' and u.aura[33] == 589 and getn(u.aura) == 48)
      assert(u.auraApplications[1] == 1 and u.auraApplications[4] == 4)
      assert(GetUnitData('target') == u and GetUnitData('0x6') == nil)
      assert(GetUnitField('target', 'health') == 1337)
      local a = GetUnitField('target', 'aura')
      assert(a[33] == 589 and a == GetUnitField('target', 'aura') and a ~= u.aura)
      assert(a ~= GetUnitField('target', 'aura', 1))
      local _, why = pcall(GetUnitField, 'target', 'nope')
      assert(string.find(why, 'Unknown field name'))
      _, why = pcall(GetUnitField, 'target')
      assert(string.find(why, 'Usage: GetUnitField'))
      -- A member's own fields; one it lacks is nil, not an error.
      assert(GetUnitField('0x6', 'status') == 1 and GetUnitField('0x6', 'health') == 50)
      assert(GetUnitField('0x6', 'posX') == -10 and GetUnitField('0x6', 'combatReach') == nil)
      assert(getn(GetUnitField('0x6', 'aura')) == 48)
      assert(GetUnitField('0x7', 'name') == 'Fang' and GetUnitField('0x7', 'health') == 50)
      assert(GetUnitField('0x8', 'health') == nil)
    "#,
    );
}
