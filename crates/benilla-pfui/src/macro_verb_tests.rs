//! The engine half of ClassicAPI's macro slash commands: what each verb hands the host, and what
//! it makes of the host's word on the cast.

use benilla_ui::script::{
    pfui_host::{
        attributes::{ClickAction, Finish},
        items::{self, Instance},
        macro_verbs, placement, units,
    },
    CallHost, CallTail, ScriptCall, SpellBookState, SpellSlotView, UiScript, UnitGuids, UnitState,
};

fn fixture() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    crate::spell::Catalog(Default::default())
        .install(script.lua())
        .unwrap();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: 4,
        ..Default::default()
    });
    let slot = |spell_id, name: &str| SpellSlotView {
        spell_id,
        name: name.into(),
        rank: Some("Rank 1".into()),
        ..Default::default()
    };
    script.set_spellbook(SpellBookState {
        slots: vec![slot(133, "Fireball"), slot(2120, "Flamestrike")],
        ..Default::default()
    });
    let unit = |guid: u64, name: &str| {
        (
            guid,
            UnitState {
                guid,
                exists: true,
                has_object: true,
                name: Some(name.into()),
                ..Default::default()
            },
            0,
        )
    };
    units::set_unit_states(script.lua(), [unit(4, "Feralia"), unit(9, "Feral")]);
    items::set_instances(
        script.lua(),
        [(
            (0, 1),
            Instance {
                guid: 0x4000000000000001,
                item_id: 12345,
                name: Some("An Item of Testing".into()),
                count: 1,
                uses: 0,
                bound: false,
            },
        )],
    );
    script
}

#[test]
fn unit_tokens_are_told_from_names_and_a_name_finds_its_unit() {
    let script = fixture();
    script
        .run(
            r#"
        for _, token in ipairs({"player", "party1target", "focus", "mark3", "0x0000000000000009",
            "boss1", "boss5target", "totem4", "softenemy", "softinteract", "anyfriendtarget",
            "anyleftinteract", "nameplate2"}) do
          assert(IsUnitToken(token) == true, token)
        end
        for _, name in ipairs({"Feral", "Markus", "", "Boss", "boss6", "Totemic", "totem5", "Softy", "Anyone"}) do
          assert(IsUnitToken(name) == false, name)
        end
        assert(IsUnitToken(5) == false and IsUnitToken() == false)
        -- A whole name wins over the start of another; a unit no token names reads as its guid.
        assert(UnitTokenFromName("feral") == "0x0000000000000009", UnitTokenFromName("feral"))
        assert(UnitTokenFromName("Ferali") == "target")
        assert(UnitTokenFromName("Fer", true) == nil and UnitTokenFromName("Nobody") == nil)
        assert(not pcall(UnitTokenFromName, nil))
    "#,
        )
        .unwrap();
}

#[test]
fn the_macro_verbs_hand_the_host_their_casts_attacks_and_uses() {
    let mut script = fixture();
    script
        .run(
            r#"
        assert(C_Spell.CastAtUnit(133, "target") == true)
        assert(C_Spell.CastAtUnit(133, "player", false) == true)
        assert(C_Spell.CastAtUnit("Fireball", "party1") == false)
        assert(C_Spell.CastAtUnit(133, "nobody") == false)
        assert(C_Spell.CastAtUnit(9999, "target") == false, "a spell no book holds")
        assert(C_Spell.CastAtUnit({}, "target") == false and C_Spell.CastAtUnit(133) == false)
        assert(C_Spell.CastAtCursor(2120) == false)
        StartAttack("target")
        StartAttack("Feral")
        StopAttack()
        assert(C_Item.UseAtUnit("An Item of Testing", "target") == true)
        assert(C_Item.UseAtUnit(99999, "target") == false)
    "#,
        )
        .unwrap();
    let cast = |target, finish| {
        ScriptCall::PfuiClick(ClickAction::CastAt {
            spell_id: 133,
            target,
            finish,
        })
    };
    let at_cursor = |point| {
        ScriptCall::PfuiClick(ClickAction::GroundSpell {
            spell_id: 2120,
            point,
            quick: false,
        })
    };
    let calls = script.take_script_calls();
    assert_eq!(
        calls[..3],
        [
            cast(4, Finish::Place),
            cast(3, Finish::HoldGround),
            at_cursor(None),
        ]
    );
    assert!(matches!(
        calls[3..5],
        [
            ScriptCall::PfuiClick(ClickAction::StartAttack {
                target: Some(4),
                ..
            }),
            ScriptCall::PfuiClick(ClickAction::StartAttack { target: None, .. }),
        ]
    ));
    assert_eq!(
        calls[5..],
        [
            ScriptCall::PfuiClick(ClickAction::StopAttack),
            ScriptCall::PfuiClick(ClickAction::ItemAtUnit {
                guid: 0x4000000000000001,
                unit: 4,
                place_ground: true,
            }),
        ]
    );

    // With ground under the cursor, the `AtCursor` verbs place there; with no host nothing lands.
    macro_verbs::set_cursor_point(script.lua(), Some([1.0, 2.0, 3.0]), None);
    script
        .run("assert(not C_Spell.CastAtCursor('Flamestrike') and not C_Item.UseAtCursor(12345))")
        .unwrap();
    assert_eq!(
        script.take_script_calls(),
        [
            at_cursor(Some([1.0, 2.0, 3.0])),
            ScriptCall::PfuiClick(ClickAction::ItemAtPoint {
                guid: 0x4000000000000001,
                point: Some([1.0, 2.0, 3.0]),
            }),
        ]
    );
}

/// A host that settles the targeting cursor of every call as told.
struct Settles {
    landed: Option<bool>,
    calls: Vec<ScriptCall>,
}

impl CallHost for Settles {
    fn apply(&mut self, script: &mut UiScript, call: ScriptCall) -> Option<CallTail> {
        placement::settled(script.lua(), self.landed);
        self.calls.push(call);
        None
    }
}

/// The verbs' answers (`spell/Placement.cpp`, `item/Use.cpp`): at a unit a cast is true but for a
/// cursor the unit did not take, at the cursor it is true only once it landed.
#[test]
fn a_verb_answers_whether_its_cast_landed() {
    let mut script = fixture();
    macro_verbs::set_cursor_point(script.lua(), Some([1.0, 2.0, 3.0]), None);
    for (landed, at_unit, at_cursor) in [
        (None, "true", "false"),
        (Some(true), "true", "true"),
        (Some(false), "false", "false"),
    ] {
        let mut host = Settles {
            landed,
            calls: Vec::new(),
        };
        let answers: String = script.hosted(&mut host, |s| {
            s.eval(
                r#"local function said(...)
                    return arg.n == 0 and 'nothing' or tostring(arg[1])
                end
                return table.concat({
                    said(C_Spell.CastAtUnit(133, "target")),
                    said(C_Item.UseAtUnit(12345, "target")),
                    said(C_Spell.CastAtCursor(2120)),
                    said(C_Item.UseAtCursor(12345)),
                    said(CastSpellByID(133, "target")),
                    said(CastSpellByID(2120, "cursor")),
                }, " ")"#,
            )
            .unwrap()
        });
        let by_id = if landed == Some(false) {
            "nothing"
        } else {
            "true"
        };
        assert_eq!(
            answers,
            format!("{at_unit} {at_unit} {at_cursor} {at_cursor} {by_id} true"),
            "{landed:?}"
        );
        assert_eq!(host.calls.len(), 6);
    }
}

/// A host whose first call's cursor does not land, and whose reports, signalled as that call
/// returns, set off another cast that does.
struct Listened(bool);

impl CallHost for Listened {
    fn apply(&mut self, script: &mut UiScript, _: ScriptCall) -> Option<CallTail> {
        let inner = std::mem::replace(&mut self.0, true);
        placement::settled(script.lua(), Some(inner));
        if inner {
            return None;
        }
        Some(Box::new(|script| {
            script
                .run("Inner = C_Spell.CastAtUnit(133, 'target')")
                .unwrap();
        }))
    }
}

/// A listener's cast inside a verb's call settles its own cursor: each verb answers for its own.
#[test]
fn a_listeners_cast_never_answers_for_the_verb_around_it() {
    let mut script = fixture();
    script.hosted(&mut Listened(false), |s| {
        s.run("assert(C_Spell.CastAtUnit(133, 'target') == false and Inner == true)")
            .unwrap();
    });
}

#[test]
fn an_items_use_spell_and_a_click_frame_resolve() {
    let mut script = fixture();
    // Item::Spell answers only from the cached record (`PeekRecord`).
    script.set_item_template(
        12345,
        benilla_ui::script::ItemTemplateView {
            name: "An Item of Testing".into(),
            ..Default::default()
        },
    );
    items::set_use_spell(script.lua(), 12345, 8690);
    script
        .run(
            r#"
        -- A spell with no name answers nothing (Spell.cpp's SpellNameForID).
        assert(C_Item.GetItemSpell(12345) == nil)
        GetSpellInfo = function(id) if id == 8690 then return "Hearthstone" end end
        assert(select(2, C_Item.GetItemSpell(12345)) == 8690)
        -- A carried item's name, any case (a deviation: CLASSICAPI-FINDINGS.md 5).
        assert(select(2, C_Item.GetItemSpell("an item of testing")) == 8690)
        assert(C_Item.GetItemSpell("an item not carried") == nil)
        assert(select(2, C_Item.GetItemSpell("item:12345")) == 8690)
        assert(C_Item.GetItemSpell(54321) == nil and GetItemSpell == C_Item.GetItemSpell)
        assert(C_Item.IsEquippableItem(54321) == false)
        local button = CreateFrame("Button", "ClickMe")
        assert(GetClickFrame("ClickMe") == button)
        ClickAlias = button
        assert(GetClickFrame("ClickAlias") == nil and GetClickFrame("Nothing") == nil)
    "#,
        )
        .unwrap();
}
