use super::*;
use crate::nampower_records::set_files;
use benilla_ui::script::{
    CallHost, CallTail, CastView, CastViewNow, PartyRequest, ScriptCall, UiScript, UnitGuids,
};

/// `Spell.dbc` rows by ID: attributes, attributesEx, first implicit target, first aura.
const SPELLS: [(u32, u32, u32, u32, u32); 5] = [
    (116, 0, 0, 6, 0),
    (587, 0, 0, 7, 0),
    (700, 0x80, 0, 1, 0),
    (701, 0, 0x1000_0000, 1, 0),
    (702, 0, 0, 1, 45),
];

fn spell_file() -> Vec<u8> {
    let mut rows = Vec::new();
    for (id, attributes, ex, target, aura) in SPELLS {
        let mut row = [0u32; 173];
        row[0] = id;
        row[ATTRIBUTES] = attributes;
        row[ATTRIBUTES_EX] = ex;
        row[IMPLICIT_TARGET_A] = target;
        row[APPLY_AURA] = aura;
        rows.extend(row.iter().flat_map(|word| word.to_le_bytes()));
    }
    let mut file = b"WDBC".to_vec();
    for word in [SPELLS.len() as u32, 173, 173 * 4, 1] {
        file.extend(word.to_le_bytes());
    }
    file.extend(rows);
    file.push(0);
    file
}

fn vm() -> UiScript {
    let mut vm = UiScript::new().unwrap();
    vm.keep_calls();
    crate::install(&vm).unwrap();
    set_files(
        vm.lua(),
        |name| name.ends_with("Spell.dbc").then(spell_file),
        "enUS",
    );
    vm.set_unit_guids(&UnitGuids {
        player: 1,
        target: 2,
        ..Default::default()
    });
    vm
}

#[derive(Default)]
struct Host {
    checked: Vec<(u32, u64)>,
    marks: Vec<(u64, u8)>,
    cast: CastView,
}

impl CallHost for Host {
    fn apply(&mut self, _: &mut UiScript, call: ScriptCall) -> Option<CallTail> {
        if let ScriptCall::Party(PartyRequest::MarkLocally { guid, index }) = call {
            self.marks.push((guid, index));
        }
        None
    }

    fn read_live(&mut self, ask: &mut live::LiveAsk<'_>) -> bool {
        ask.answer(|_: &query::RaidBoard| Some([0, 0, 2, 0, 0, 0, 0, 1]))
            || ask.answer(|_: &query::StrikePending| Some(true))
            || ask.answer(|_: &CastViewNow| Some(self.cast))
            || ask.answer(|q: &query::RangeCheck| {
                self.checked.push((q.spell, q.target));
                Some(q.target == 2)
            })
    }
}

#[test]
fn a_range_check_measures_unit_spells_alone() {
    let (mut vm, mut host) = (vm(), Host::default());
    vm.hosted(&mut host, |vm| {
        vm.run(
            r#"
            assert(IsSpellInRange(116) == 1)
            assert(IsSpellInRange(116, 'player') == 0)
            assert(IsSpellInRange(587) == -1)
            local ok, err = pcall(IsSpellInRange, 0)
            assert(not ok and string.find(err, 'Unable to parse spell id'))
            ok, err = pcall(IsSpellInRange, 'No Such Spell')
            assert(not ok and string.find(err, "isn't in your spell book"))
            ok, err = pcall(IsSpellUsable, 999)
            assert(not ok and string.find(err, 'Spell not found'))
            "#,
        )
        .unwrap();
    });
    assert_eq!(host.checked, [(116, 2), (116, 1)]);
}

/// `GetCurrentCastingInfo`: the slot's, the cursor's and the repeating spell, then whether the
/// player casts, channels, has a strike waiting and attacks.
#[test]
fn the_casting_info_names_the_three_spells_and_the_four_states() {
    use benilla_ui::script::pfui_host::casts::{self, set_casts, Cast};
    let (mut vm, mut host) = (vm(), Host::default());
    vm.run("C_Spell = {}").unwrap();
    casts::install(vm.lua()).unwrap();
    let mut info = |host: &mut Host, channel: Option<bool>| -> String {
        let cast = channel.map(|channel| {
            let cast = Cast {
                spell_id: 116,
                name: "Frostbolt".into(),
                rank: String::new(),
                icon: None,
                cast_item: 0,
                created_item: 0,
                start_ms: 0.0,
                end_ms: 3000.0,
                tradeskill: false,
                cast_guid: String::new(),
                delay_ms: 0,
                channel,
                silenceable: true,
            };
            (1, cast)
        });
        set_casts(vm.lua(), cast);
        vm.hosted(host, |vm| {
            vm.eval("return table.concat({GetCurrentCastingInfo()}, ' ')")
                .unwrap()
        })
    };
    assert_eq!(info(&mut host, None), "0 0 0 0 0 1 0");
    host.cast = CastView {
        slot: Some(116),
        targeting: Some(587),
        auto_repeat: Some(75),
        attacking: true,
        ..Default::default()
    };
    assert_eq!(info(&mut host, Some(false)), "116 587 75 1 0 1 1");
    assert_eq!(info(&mut host, Some(true)), "116 587 75 0 1 1 1");
}

#[test]
fn raid_marks_come_by_mark_with_free_ones_left_out() {
    let (mut vm, mut host) = (vm(), Host::default());
    vm.hosted(&mut host, |vm| {
        vm.run(
            r#"
            local marks = GetRaidTargets()
            assert(marks[3] == '0x0000000000000002', marks[3])
            assert(marks[8] and marks[1] == nil and marks[4] == nil)
            local ok, err = pcall(SetLocalRaidTargetIndex, 'target')
            assert(not ok and string.find(err, 'Usage'))
            -- ClassicAPI's resolver answers no unit for an unknown string, so Nampower's
            -- lookup gets 0 and the function answers nothing.
            assert(SetLocalRaidTargetIndex('nobody', 3) == nil)
            assert(SetLocalRaidTargetIndex('0x99', 3) == nil)
            "#,
        )
        .unwrap();
    });
    assert!(host.marks.is_empty(), "a unit not in view takes no mark");
}

#[test]
fn hidden_auras_are_the_flagged_and_the_tracking_ones() {
    let vm = vm();
    vm.run(
        r#"
        for _, id in {0, 700, 701, 702} do assert(IsAuraHidden(id) == 1, id) end
        assert(IsAuraHidden(116) == nil and IsAuraHidden(4000) == nil)
        assert(not pcall(IsAuraHidden))
        assert(CancelPlayerAuraSlot(3) == 0 and CancelPlayerAuraSlot(40) == 0)
        "#,
    )
    .unwrap();
}

#[test]
fn a_set_mouseover_names_the_unit_until_cleared() {
    let vm = vm();
    vm.run(
        r#"
        assert(SetMouseoverUnit('target') == 1)
        assert(SetMouseoverUnit() == nil)
        assert(SetMouseoverUnit('player') == 1)
        "#,
    )
    .unwrap();
    assert_eq!(frame_mouseover::held(vm.lua()), Some(1));
    frame_mouseover::world_pick(vm.lua(), [None; 3]);
    assert_eq!(
        frame_mouseover::held(vm.lua()),
        Some(1),
        "an empty pick publishes nothing"
    );
    frame_mouseover::world_pick(vm.lua(), [Some(9), None, None]);
    assert_eq!(frame_mouseover::held(vm.lua()), None);
}

#[test]
fn learning_a_talent_checks_its_place_first() {
    let vm = vm();
    vm.run(
        r#"
        local function fails(want, ...)
          local ok, err = pcall(LearnTalentRank, unpack(arg))
          assert(not ok and string.find(err, want), err)
        end
        fails('Usage')
        fails('talentPage must be in range 1%-3', 4, 1, 1)
        fails('talentIndex must be in range 1%-32', 1, 33, 1)
        fails('rank must be in range 1%-5', 1, 1, 6)
        fails('not present', 1, 1, 1)
        assert(PlayerIsMoving() == nil and PlayerIsRooted() == nil and PlayerIsSwimming() == nil)
        CombatLogFlush() ChannelStopCastingNextTick()
        local quests = GetQuestLogQuestIds()
        assert(quests == GetQuestLogQuestIds() and quests ~= GetQuestLogQuestIds(1))
        assert(GetQuestDialogQuestId() == nil)
        "#,
    )
    .unwrap();
}
