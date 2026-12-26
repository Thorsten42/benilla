//! v1.27.0's slot reads under `C_ActionBar`, the spell functions that came with them, the macro runner
//! by name, what the cursor holds, and the pet's bar and stable.

use std::cell::Cell;
use std::collections::HashMap;

use benilla_ui::script::pfui_host::{
    auras::{self, Aura},
    items::CarriedCountQuery,
    spell_effective::{SlotRangeQuery, SpellInRangeQuery},
    units, PetSpellUsableQuery, SpellUsableQuery,
};
use benilla_ui::script::{
    live::LiveAsk, ActionSlot, ActionState, AuraState, CallHost, CallTail, CastView, ContainerSlot,
    ContainerState, CooldownQuery, CooldownSource, CooldownSourceQuery, InvSlotView,
    ItemTemplateView, PetActionView, PetBookState, ScriptCall, SpellBookState, SpellSlotView,
    StablePetSlot, StableState, UiScript, UnitGuids, UnitState,
};

use crate::spell::{Catalog, Record, Spell};

const SPELL: u8 = 0x00;
const ITEM: u8 = 0x80;

/// A spell at an enemy, a spell at a friend, a wand's shot, a spell that uses feathers, an aspect, a
/// mount, a passive one, and the pet's own.
const FIREBALL: u32 = 133;
const RENEW: u32 = 139;
const SHOOT: u32 = 5019;
const SLOW_FALL: u32 = 130;
const CHEETAH: u32 = 5118;
const HORSE: u32 = 458;
const SPIRIT: u32 = 13910;
const BITE: u32 = 17253;
const FEATHER: u32 = 17056;
const ARROW: u32 = 2512;

/// The world a call sees: Fireball on a global cooldown from second 2, Fireball in range of unit 5
/// alone, `feathers` feathers carried, and the pet unable to bite.
#[derive(Default)]
struct Host {
    feathers: Cell<u32>,
}

impl CallHost for Host {
    fn apply(&mut self, _: &mut UiScript, _: ScriptCall) -> Option<CallTail> {
        None
    }

    fn read_live(&mut self, ask: &mut LiveAsk<'_>) -> bool {
        ask.answer(|q: &CooldownQuery| {
            Some(match q {
                CooldownQuery::Spell(FIREBALL) => Some((2000, 1500, true)),
                CooldownQuery::Item(ARROW) => Some((1000, 60_000, true)),
                _ => None,
            })
        }) || ask.answer(|q: &CooldownSourceQuery| {
            Some(match q {
                CooldownSourceQuery(FIREBALL, false) => CooldownSource {
                    category: 133,
                    global: true,
                    remaining_ms: 1250,
                },
                _ => CooldownSource::default(),
            })
        }) || ask.answer(|q: &SlotRangeQuery| Some((q.guid == 5).then_some(q.spell == FIREBALL)))
            || ask.answer(|q: &SpellInRangeQuery| Some((q.guid == 5).then_some(q.spell == BITE)))
            || ask.answer(|q: &SpellUsableQuery| Some((q.0 == FIREBALL, false)))
            || ask.answer(|_: &PetSpellUsableQuery| Some((false, true)))
            || ask.answer(|q: &CarriedCountQuery| {
                Some(if q.item == FEATHER {
                    self.feathers.get()
                } else {
                    0
                })
            })
    }
}

fn spell(name: &str, target: u32, record: Record) -> Spell {
    Spell {
        name: name.into(),
        max_range: 30.0,
        record: Record {
            targets_a: [target, 0, 0],
            ..record
        },
        ..Default::default()
    }
}

/// The player (3) with a pet (4) and an enemy target (5), six spells of its own and the pet's.
fn fixture() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        pet: 4,
        target: 5,
        ..Default::default()
    });
    units::set_unit_states(
        script.lua(),
        [3, 4, 5].map(|guid| {
            let state = UnitState {
                guid,
                exists: true,
                has_object: true,
                ..Default::default()
            };
            (guid, state, 0)
        }),
    );
    // The pet stands in view.
    units::set_raw_units(script.lua(), [(4, units::RawUnit::default())]);
    let mut shoot = spell(
        "Shoot",
        0,
        Record {
            attributes_ex2: 0x20,
            ..Default::default()
        },
    );
    shoot.attributes = 0x2;
    let mut slow_fall = spell("Slow Fall", 0, Record::default());
    slow_fall.reagents = vec![(FEATHER, 1)];
    let mut horse = spell("Brown Horse", 1, Record::default());
    horse.effects = vec![std::collections::BTreeMap::from([
        ("effect", 6.0),
        ("auraName", 78.0),
    ])];
    let cheetah = spell(
        "Aspect of the Cheetah",
        1,
        Record {
            active_icon: true,
            ..Default::default()
        },
    );
    let mut spirit = spell("Master of Spirit", 1, Record::default());
    spirit.attributes = 0x40;
    Catalog(
        [
            (FIREBALL, spell("Fireball", 6, Record::default())),
            (RENEW, spell("Renew", 21, Record::default())),
            (SHOOT, shoot),
            (SLOW_FALL, slow_fall),
            (CHEETAH, cheetah),
            (HORSE, horse),
            (SPIRIT, spirit),
            (BITE, spell("Bite", 6, Record::default())),
        ]
        .into(),
    )
    .install(script.lua())
    .unwrap();
    let slot = |(spell_id, name): (u32, &str)| SpellSlotView {
        spell_id,
        name: name.into(),
        passive: spell_id == SPIRIT,
        ..Default::default()
    };
    let book = [
        (FIREBALL, "Fireball"),
        (RENEW, "Renew"),
        (SHOOT, "Shoot"),
        (SLOW_FALL, "Slow Fall"),
        (CHEETAH, "Aspect of the Cheetah"),
        (SPIRIT, "Master of Spirit"),
    ];
    units::set_known_spells(script.lua(), book.map(|(id, _)| id));
    script.set_spellbook(SpellBookState {
        slots: book.map(slot).into(),
        ..Default::default()
    });
    script.set_pet_book(PetBookState {
        slots: vec![SpellSlotView {
            packed: 0x0100_0000 | BITE,
            ..slot((BITE, "Bite"))
        }],
        ..Default::default()
    });
    script
}

/// Puts an action in a slot with the state the bar would read of it.
fn place(script: &mut UiScript, slot: u32, kind: u8, action: u32) {
    script.set_action(
        slot,
        Some(ActionSlot {
            kind,
            action,
            texture: Some(format!("Interface\\Icons\\Icon{action}")),
            ..Default::default()
        }),
    );
    script.set_action_state(
        slot,
        Some(ActionState {
            usable: kind == SPELL,
            not_enough_mana: kind == ITEM,
            has_range: action == FIREBALL,
            in_range: (action == FIREBALL).then_some(false),
            spell: (kind == SPELL).then_some(action),
            item: (kind == ITEM).then_some(action),
            equipped: action == ARROW,
            ..Default::default()
        }),
    );
}

fn run(script: &mut UiScript, code: &str) {
    script.run(code).unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// `BarReads.cpp`'s argument: a number slot, a numeric string too, cut toward zero; no number is the
/// usage; a slot outside 1 to 360 answers nothing, and false for the two dispositions.
#[test]
fn a_slot_read_answers_one_to_360_alone() {
    let mut s = fixture();
    place(&mut s, 1, SPELL, FIREBALL);
    place(&mut s, 360, SPELL, RENEW);
    run(
        &mut s,
        r#"
      local reads = { 'HasAction', 'GetActionTexture', 'GetActionCooldown',
        'GetActionCooldownDuration', 'GetActionCharges', 'IsUsableAction', 'HasRangeRequirements',
        'GetActionText', 'GetActionUseCount', 'GetActionDisplayCount', 'IsCurrentAction',
        'IsAutoRepeatAction', 'IsAttackAction', 'IsEquippedAction', 'IsConsumableAction',
        'IsItemAction', 'IsActionInRange', 'IsStackableAction' }
      for _, name in ipairs(reads) do
        local read = C_ActionBar[name]
        assert(type(read) == 'function', name)
        for _, slot in ipairs({ 0, -1, 0.5, 361, 1e9 }) do
          assert(select('#', read(slot)) == 0, name .. ' ' .. slot)
        end
        local ok, message = pcall(read, 'x')
        assert(not ok and string.find(message, 'Usage: ', 1, true)
          and string.find(message, 'C_ActionBar.' .. name .. '(actionID', 1, true), message)
        assert(not pcall(read))
      end
      for _, name in ipairs({ 'IsHelpfulAction', 'IsHarmfulAction' }) do
        assert(C_ActionBar[name](0, true) == false and C_ActionBar[name](361, true) == false)
        local ok, message = pcall(C_ActionBar[name])
        assert(not ok and string.find(message, name .. '(actionID, useNeutral)', 1, true), message)
      end
      assert(C_ActionBar.HasAction(1) == true and C_ActionBar.HasAction('1.9') == true)
      assert(C_ActionBar.HasAction(360) == true and C_ActionBar.HasAction(2) == false)
      assert(C_ActionBar.GetActionTexture(360) == 'Interface\\Icons\\Icon139')
      assert(C_ActionBar.GetActionTexture(2) == nil)
      local charges = C_ActionBar.GetActionCharges(2)
      assert(charges.maxCharges == 0 and charges.chargeModRate == 1 and charges.isActive == false)
    "#,
    );
}

/// The state reads answer with booleans, a slot past the bar's 120 like any other.
#[test]
fn the_state_reads_answer_with_booleans() {
    let mut s = fixture();
    place(&mut s, 1, SPELL, FIREBALL);
    place(&mut s, 200, SPELL, SHOOT);
    place(&mut s, 3, ITEM, ARROW);
    s.set_cast_view(CastView {
        slot: Some(FIREBALL),
        auto_repeat: Some(SHOOT),
        ..Default::default()
    });
    run(
        &mut s,
        r#"
      local bar = C_ActionBar
      local usable, noMana = bar.IsUsableAction(1); assert(usable == true and noMana == false)
      usable, noMana = bar.IsUsableAction(3); assert(usable == false and noMana == true)
      usable, noMana = bar.IsUsableAction(4); assert(usable == false and noMana == false)
      assert(bar.IsCurrentAction(1) == true and bar.IsCurrentAction(200) == false)
      assert(bar.IsAutoRepeatAction(200) == true and bar.IsAutoRepeatAction(1) == false)
      assert(bar.IsEquippedAction(3) == true and bar.IsEquippedAction(1) == false)
      assert(bar.IsAttackAction(1) == false)
      assert(bar.IsItemAction(3) == true and bar.IsItemAction(1) == false)
      assert(bar.IsItemAction(4) == false)
      assert(bar.HasRangeRequirements(1) == true and bar.HasRangeRequirements(200) == false)
      -- The bar's own answer for the target: out of range, or none.
      assert(bar.IsActionInRange(1) == false and bar.IsActionInRange(200) == nil)
      assert(bar.GetSpell(200) == 5019)
      -- The globals answer the slots past the bar's too.
      assert(HasAction(200) == 1 and IsAutoRepeatAction(200) == 1)
      local kind, id = GetActionInfo(200); assert(kind == 'spell' and id == 5019)
    "#,
    );
}

/// `ExtendedApi.cpp`'s cooldown: where a spell's comes from; an item's has no category and no global
/// flag; and the duration object leaves the global cooldown out where asked to.
#[test]
fn a_slots_cooldown_is_a_spell_cooldown_info() {
    let mut s = fixture();
    place(&mut s, 1, SPELL, FIREBALL);
    place(&mut s, 2, SPELL, RENEW);
    place(&mut s, 3, ITEM, ARROW);
    s.tick(2.5);
    s.hosted(&mut Host::default(), |s| {
        run(
            s,
            r#"
      local info = C_ActionBar.GetActionCooldown(1)
      assert(info.startTime == 2 and info.duration == 1.5 and info.isEnabled and info.isActive)
      assert(info.isOnGCD == true and info.activeCategory == 133 and info.modRate == 1)
      assert(info.timeUntilEndOfStartRecovery == 1.25)
      info = C_ActionBar.GetActionCooldown(2)
      assert(info.startTime == 0 and info.duration == 0 and info.isActive == false)
      assert(info.isOnGCD == false and info.activeCategory == nil)
      info = C_ActionBar.GetActionCooldown(3)
      assert(info.startTime == 1 and info.duration == 60 and info.isActive and info.isOnGCD == nil)
      assert(C_ActionBar.GetActionCooldownDuration(1):GetTotalDuration() == 1.5)
      assert(C_ActionBar.GetActionCooldownDuration(1, true):GetTotalDuration() == 0)
      assert(C_ActionBar.GetActionCooldownDuration(3, true):GetTotalDuration() == 60)
      assert(C_ActionBar.GetActionCooldownDuration(2):GetTotalDuration() == 0)
    "#,
        );
    });
}

/// `Range.cpp`: a given unit is measured in the target's place, a token that names no one is none
/// given, and a pet's spell has no answer against a unit.
#[test]
fn a_given_unit_takes_the_targets_place_in_the_range_test() {
    let mut s = fixture();
    place(&mut s, 1, SPELL, FIREBALL);
    place(&mut s, 121, SPELL, RENEW);
    s.hosted(&mut Host::default(), |s| {
        run(
            s,
            r#"
      local inRange = C_ActionBar.IsActionInRange
      assert(inRange(1) == false, 'the bar\'s own answer')
      assert(inRange(1, 'target') == true and inRange(121, 'target') == false)
      assert(inRange(1, 'player') == nil)
      assert(inRange(1, 'party4') == false and inRange(1, {}) == false)
    "#,
        );
    });
}

/// The use count is the casts the reagents allow, an item's what is carried; the display count shows
/// one for a consumable or a stack alone, and "*" or the given text past the limit.
#[test]
fn counts_come_from_the_reagents_or_the_item() {
    let mut s = fixture();
    place(&mut s, 1, SPELL, SLOW_FALL);
    place(&mut s, 2, SPELL, FIREBALL);
    place(&mut s, 3, ITEM, ARROW);
    place(&mut s, 4, ITEM, 6948);
    s.set_action(
        3,
        Some(ActionSlot {
            kind: ITEM,
            action: ARROW,
            count: 200,
            consumable: true,
            ..Default::default()
        }),
    );
    let mut host = Host::default();
    host.feathers.set(12);
    s.hosted(&mut host, |s| {
        run(
            s,
            r#"
      local bar = C_ActionBar
      assert(bar.GetActionUseCount(1) == 12 and bar.GetActionUseCount(2) == 0)
      assert(bar.GetActionUseCount(3) == 200 and bar.GetActionUseCount(5) == 0)
      assert(bar.IsConsumableAction(1) == true and bar.IsConsumableAction(2) == false)
      assert(bar.IsConsumableAction(3) == true and bar.IsConsumableAction(4) == false)
      assert(bar.GetActionDisplayCount(1) == '12' and bar.GetActionDisplayCount(2) == '')
      assert(bar.GetActionDisplayCount(3) == '200' and bar.GetActionDisplayCount(4) == '')
      assert(bar.GetActionDisplayCount(3, 199) == '*')
      assert(bar.GetActionDisplayCount(3, 199, '~') == '~')
      assert(bar.GetActionDisplayCount(3, 200, '~') == '200')
      local ok, message = pcall(bar.GetActionDisplayCount, 3, 'x')
      assert(not ok and string.find(message, 'bad argument #2', 1, true), message)
      assert(not pcall(bar.GetActionDisplayCount, 3, 1, {}))
      -- The spell forms.
      assert(C_Spell.IsConsumableSpell(130) == true and C_Spell.IsConsumableSpell(133) == false)
      assert(C_Spell.IsConsumableSpell(9999) == false)
      assert(C_Spell.GetSpellDisplayCount('Slow Fall') == '12')
      assert(C_Spell.GetSpellDisplayCount(130, 5) == '*')
      assert(C_Spell.GetSpellDisplayCount(133) == '')
    "#,
        );
        assert!(s.errors().is_empty(), "{:?}", s.errors());
    });
}

/// `Classified`: harmful before helpful by the spell's targets, an unclassified one as asked; a macro
/// counts for its attack or ranged repeat alone.
#[test]
fn a_disposition_reads_the_slots_spell() {
    let mut s = fixture();
    place(&mut s, 1, SPELL, FIREBALL);
    place(&mut s, 2, SPELL, RENEW);
    place(&mut s, 3, SPELL, SHOOT);
    place(&mut s, 4, ITEM, 6948);
    run(
        &mut s,
        r#"
      local helpful, harmful = C_ActionBar.IsHelpfulAction, C_ActionBar.IsHarmfulAction
      assert(harmful(1) == true and helpful(1) == false and helpful(1, true) == false)
      assert(harmful(2) == false and harmful(2, true) == false and helpful(2) == true)
      assert(harmful(3) == false and harmful(3, true) == true and helpful(3, true) == true)
      assert(helpful(4) == false and helpful(4, true) == true)
      assert(helpful(5, true) == false and harmful(5, true) == false)
    "#,
    );
}

/// A slot's macro: its name as the text, its 1-based index from `GetActionInfo` although the slot's
/// word holds an id, and its spell behind the reads.
#[test]
fn a_macros_slot_answers_its_index_and_its_name() {
    let mut s = fixture();
    run(
        &mut s,
        r##"
      CreateMacro("Zeta", 1, "/say z", 1, nil)
      CreateMacro("Alpha", 1, "/say a", 1, nil)
      OWN = CreateMacro("Own", 1, "/say o", 1, 1)
      for i = 1, 18 do if GetMacroInfo(i) == "Zeta" then ZETA = i end end
      assert(OWN and OWN > 18 and ZETA)
      PickupMacro(ZETA); PlaceAction(7)
      PickupMacro(OWN); PlaceAction(130)
      ClearCursor()
    "##,
    );
    run(
        &mut s,
        r#"
      local kind, id = GetActionInfo(7)
      assert(kind == 'macro' and id == ZETA, tostring(kind) .. ' ' .. tostring(id))
      kind, id = GetActionInfo(130)
      assert(kind == 'macro' and id == OWN, tostring(kind) .. ' ' .. tostring(id))
      assert(C_ActionBar.GetActionText(7) == 'Zeta' and C_ActionBar.GetActionText(130) == 'Own')
      assert(GetMacroInfo((select(2, GetActionInfo(130)))) == 'Own')
      assert(select('#', C_ActionBar.GetActionText(1)) == 0)
      assert(C_ActionBar.IsHarmfulAction(7, true) == false)
      -- A macro that goes takes its button's answer along.
      DeleteMacro(ZETA)
      assert(select('#', GetActionInfo(7)) == 0)
    "#,
    );
}

/// `RunMacro.cpp`: a saved macro by index or name with its button; nothing where none is.
#[test]
fn run_macro_takes_an_index_or_a_name() {
    let mut s = fixture();
    run(
        &mut s,
        r##"
      CreateMacro("Alpha", 1, "/say one\n/say two", 1)
      LINES = {}
      local f = CreateFrame("Frame")
      f:RegisterEvent("EXECUTE_CHAT_LINE")
      f:SetScript("OnEvent", function()
        table.insert(LINES, arg1 .. ':' .. tostring(GetRunningMacroButton()))
      end)
      RunMacro(1)
      assert(table.concat(LINES, ' ') == '/say one:nil /say two:nil',
        table.concat(LINES, ' '))
      LINES = {}
      RunMacro('alpha', 'RightButton'); RunMacro('1', 5)
      assert(table.concat(LINES, ' ') == '/say one:RightButton /say two:RightButton '
        .. '/say one:5 /say two:5', table.concat(LINES, ' '))
      LINES = {}
      RunMacro(2); RunMacro('Beta'); RunMacro(-1); RunMacro({}); RunMacro()
      assert(table.getn(LINES) == 0)
    "##,
    );
}

/// `Active.cpp`: a toggle or a mount alone, on the player or the unit named, in a slot that can be
/// cancelled.
#[test]
fn an_active_spell_is_a_toggle_or_a_mount_worn() {
    let mut s = fixture();
    let aura = |slot, spell_id, cancelable| Aura {
        slot,
        crowd_control: false,
        source_guid: None,
        self_only: false,
        applies_aura: false,
        immunities: Vec::new(),
        state: AuraState {
            spell_id,
            helpful: true,
            cancelable,
            ..Default::default()
        },
    };
    let worn = vec![aura(0, CHEETAH, true), aura(1, RENEW, true)];
    auras::set_auras(s.lua(), 3, Some(worn));
    auras::set_auras(s.lua(), 5, Some(vec![aura(0, HORSE, false)]));
    run(
        &mut s,
        r#"
      local active = C_Spell.IsActiveSpell
      assert(active(5118) == true and active('Aspect of the Cheetah') == true)
      assert(active(5118, 'player') == true and active(5118, 'target') == false)
      assert(active(139) == false, 'no toggle')
      assert(active(458) == false and active(458, 'target') == false, 'not cancelable')
      assert(active(5118, 'party4') == false and active(5118, 7) == false)
      assert(active(9999) == false)
      local ok, message = pcall(active, 5118, {})
      assert(not ok and string.find(message, 'bad argument #2', 1, true), message)
    "#,
    );
    auras::set_auras(s.lua(), 5, Some(vec![aura(0, HORSE, true)]));
    run(
        &mut s,
        "assert(C_Spell.IsActiveSpell(458, 'target') == true)",
    );
}

/// The auto-repeat pair, the known spells of either book, and the pickups from the books.
#[test]
fn the_spell_forms_read_the_books_and_the_repeat() {
    let mut s = fixture();
    run(
        &mut s,
        r#"
      assert(C_Spell.IsAutoRepeatSpell(5019) == false)
      assert(C_Spell.CancelAutoRepeatSpell() == true)
      local known = C_SpellBook.IsSpellKnown
      assert(known(133) == true and known(17253) == false and known(9999) == false)
      assert(known(17253, 1) == true and known(133, 1) == false)
      assert(known(0) == false and known(-1) == false)
      local ok, message = pcall(known, 'x')
      assert(not ok and string.find(message, 'C_SpellBook.IsSpellKnown(spellID', 1, true), message)
    "#,
    );
    assert!(s.take_script_calls().is_empty(), "no repeat, no stop");
    s.set_cast_view(CastView {
        auto_repeat: Some(SHOOT),
        ..Default::default()
    });
    run(
        &mut s,
        r#"
      assert(C_Spell.IsAutoRepeatSpell(5019) == true and C_Spell.IsAutoRepeatSpell('Shoot') == true)
      assert(C_Spell.IsAutoRepeatSpell(133) == false and C_Spell.IsAutoRepeatSpell(9999) == false)
      assert(C_Spell.CancelAutoRepeatSpell() == true)
    "#,
    );
    assert_eq!(s.take_script_calls(), vec![ScriptCall::SpellStopCasting]);
    run(
        &mut s,
        r#"
      local function held() local kind, slot, book, id = GetCursorInfo() return kind, id, book end
      C_Spell.PickupSpell(139)
      local kind, id, book = held(); assert(kind == 'spell' and id == 139 and book == 'spell')
      ClearCursor()
      -- A passive spell, the pet's, one no book holds and no spell leave the cursor alone.
      C_Spell.PickupSpell(139)
      for _, spell in ipairs({ 13910, 17253, 458, 9999 }) do C_Spell.PickupSpell(spell) end
      kind, id = held(); assert(id == 139)
      ClearCursor()
      C_SpellBook.PickupSpellBookItem(1)
      kind, id, book = held(); assert(id == 133 and book == 'spell')
      ClearCursor()
      C_SpellBook.PickupSpellBookItem('2.9', 0)
      kind, id = held(); assert(id == 139)
      ClearCursor()
      -- The pet's goes as a pet action, which the cursor names by its kind alone.
      C_SpellBook.PickupSpellBookItem(1, 1)
      kind, id = held(); assert(kind == 'petaction' and id == nil)
      ClearCursor()
      for _, slot in ipairs({ 6, 40, 0, -1 }) do C_SpellBook.PickupSpellBookItem(slot) end
      C_SpellBook.PickupSpellBookItem(nil); C_SpellBook.PickupSpellBookItem('x')
      assert(GetCursorInfo() == nil)
    "#,
    );
}

/// `cursor/Item.cpp`: where the item on the cursor comes from; and `GetCursorInfo` names a worn item
/// by its own link.
#[test]
fn the_cursors_item_has_its_place_and_its_own_link() {
    let mut s = fixture();
    s.set_container(
        0,
        Some(ContainerState {
            num_slots: 16,
            slots: HashMap::from([(
                4,
                ContainerSlot {
                    item_id: 6948,
                    guid: 0x42,
                    link: Some("|cffffffff|Hitem:6948:0:0:0|h[Hearthstone]|h|r".into()),
                    count: 1,
                    ..Default::default()
                },
            )]),
            ..Default::default()
        }),
    );
    let mut worn: benilla_ui::script::InventorySlots = Default::default();
    worn[1] = Some(InvSlotView {
        item_id: 10,
        guid: 0x51,
        name: Some("Cap".into()),
        link: Some("|cffffffff|Hitem:10:2523:0:0|h[Cap]|h|r".into()),
        quality: 1,
        ..Default::default()
    });
    s.set_inventory_slots(worn);
    s.set_item_template(
        10,
        ItemTemplateView {
            name: "Cap".into(),
            quality: 1,
            ..Default::default()
        },
    );
    place(&mut s, 9, ITEM, 6948);
    run(
        &mut s,
        r#"
      local item = C_Cursor.GetCursorItem
      assert(select('#', item()) == 0)
      PickupContainerItem(0, 4)
      local at = item()
      assert(at.bagID == 0 and at.slotIndex == 4 and at.equipmentSlotIndex == nil)
      ClearCursor()
      PickupInventoryItem(1)
      at = item()
      assert(at.equipmentSlotIndex == 1 and at.bagID == nil)
      local kind, id, link = GetCursorInfo()
      assert(kind == 'item' and id == 10 and link == GetInventoryItemLink('player', 1), link)
      assert(string.find(link, 'item:10:2523', 1, true), link)
      ClearCursor()
      -- A bar's item is held by its id alone.
      PickupAction(9)
      kind, id = GetCursorInfo()
      assert(kind == 'item' and id == 6948 and select('#', item()) == 0)
      ClearCursor()
      PickupSpell(1, 'spell')
      assert(select('#', item()) == 0)
      ClearCursor()
    "#,
    );
}

fn pet_slot(name: &str, packed: u32) -> PetActionView {
    PetActionView {
        name: Some(name.into()),
        texture: Some(format!("{name}_TEXTURE")),
        packed,
        ..Default::default()
    }
}

/// `pet/ActionBar.cpp`: the usable test off the pet's state and the spell's own, and the nine values
/// of a slot; 1.12's global keeps its seven.
#[test]
fn the_pet_bars_slots_answer_the_newer_reads() {
    let mut s = fixture();
    run(
        &mut s,
        r#"
      assert(GetPetActionSlotUsable(1) == true, 'no pet')
      assert(select('#', C_ActionBar.GetPetActionInfo(1)) == 0)
    "#,
    );
    let attack = PetActionView {
        is_token: true,
        active: true,
        ..pet_slot("PET_ACTION_ATTACK", (7 << 24) | 2)
    };
    let follow = PetActionView {
        is_token: true,
        active: true,
        ..pet_slot("PET_ACTION_FOLLOW", (7 << 24) | 1)
    };
    let bite = PetActionView {
        spell_id: Some(BITE),
        autocast_allowed: true,
        autocast_enabled: true,
        active: true,
        ..pet_slot("Bite", (0xc1 << 24) | BITE)
    };
    let empty = PetActionView::default();
    s.set_pet_actions(true, true, true, vec![attack, follow, bite, empty]);
    s.hosted(&mut Host::default(), |s| {
        run(
            s,
            r#"
      local usable = GetPetActionSlotUsable
      assert(usable(1) == true and usable(4) == true and usable(12) == true)
      assert(usable(3) == false, 'the spell\'s own answer')
      assert(usable(0) == true and usable(19) == true)
      local ok, message = pcall(usable, 'x')
      assert(not ok and string.find(message, 'GetPetActionSlotsUsable(index)', 1, true), message)
      local info = C_ActionBar.GetPetActionInfo
      local name, texture, token, active, allowed, enabled, spell, checks, near = info(1)
      assert(name == 'PET_ACTION_ATTACK' and texture == 'PET_ACTION_ATTACK_TEXTURE' and token == 1)
      assert(active == false, 'lit by the pet\'s attack alone')
      assert(allowed == false and enabled == false and spell == nil)
      assert(checks == false and near == false)
      name, texture, token, active = info(2)
      assert(name == 'PET_ACTION_FOLLOW' and active == true)
      name, texture, token, active, allowed, enabled, spell, checks, near = info(3)
      assert(name == 'Bite' and texture == 'Bite_TEXTURE' and token == nil and active == false)
      assert(allowed == true and enabled == true and spell == 17253)
      assert(checks == true and near == true)
      for _, slot in ipairs({ 0, 4, 11, 19 }) do assert(select('#', info(slot)) == 0, slot) end
      ok, message = pcall(info)
      assert(not ok and string.find(message, 'C_ActionBar.GetPetActionInfo(index)', 1, true), message)
    "#,
        );
    });
    s.set_pet_actions(true, false, true, vec![pet_slot("Bite", (1 << 24) | BITE)]);
    run(
        &mut s,
        "assert(GetPetActionSlotUsable(1) == false and GetPetActionSlotUsable(2) == false)",
    );
}

/// `pet/Stable.cpp`: the five values of 1.12's getter under retail's names, with a default for what
/// 1.12 keeps no data for; nothing for an empty slot.
#[test]
fn a_stabled_pet_is_a_table() {
    let mut s = fixture();
    s.set_stable(Some(StableState {
        num_stable_slots: 1,
        slots: [
            None,
            Some(StablePetSlot {
                pet_number: 7,
                entry: 1922,
                icon: Some("Interface\\Icons\\Ability_Hunter_Pet_Wolf".into()),
                name: "Rex".into(),
                level: 14,
                family: Some("Wolf".into()),
                loyalty: Some("Unruly".into()),
                diet: Vec::new(),
                display_id: None,
            }),
            None,
            None,
            None,
        ],
        ..Default::default()
    }));
    run(
        &mut s,
        r#"
      local pet = C_StableInfo.GetStablePetInfo(1)
      assert(pet.name == 'Rex' and pet.level == 14 and pet.familyName == 'Wolf')
      assert(pet.loyaltyName == 'Unruly' and string.find(pet.icon, 'Pet_Wolf', 1, true))
      assert(pet.slotID == 1 and pet.isExotic == false and pet.uiModelSceneID == 718)
      assert(pet.specialization == '' and table.getn(pet.petAbilities) == 0 and pet.creatureID == 0)
      assert(select('#', C_StableInfo.GetStablePetInfo(2)) == 0)
      assert(not pcall(C_StableInfo.GetStablePetInfo, 'x'))
      assert((GetStablePetInfo(1)) == pet.icon)
    "#,
    );
}
