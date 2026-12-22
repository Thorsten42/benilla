use super::*;
use crate::nampower_records::{Record, ITEM_WORDS};
use benilla_ui::script::{CallHost, CallTail, ScriptCall, UiScript, UnitGuids};

fn item(guid: u64, entry: u32) -> Option<HeldItem> {
    Some(HeldItem {
        guid,
        entry,
        stack: 5,
        charges: [0, -3, 2, 0, 0],
        ..Default::default()
    })
}

/// Trinket 20 worn in slot 14, 200 of ammo 30 in two bags, a one-slot bag 1.
struct Host {
    worn: Vec<Option<HeldItem>>,
    bags: Vec<(i64, Vec<Option<HeldItem>>)>,
    used: Vec<(u64, Option<u64>)>,
}

impl Host {
    fn new() -> Self {
        let mut worn = vec![None; 19];
        worn[13] = item(100, 20);
        let mut pack = vec![None; 16];
        pack[2] = item(101, 30);
        Host {
            worn,
            bags: vec![(0, pack), (1, vec![item(102, 30)])],
            used: Vec::new(),
        }
    }
}

impl CallHost for Host {
    fn apply(&mut self, _: &mut UiScript, call: ScriptCall) -> Option<CallTail> {
        use benilla_ui::script::pfui_host::attributes::ClickAction;
        if let ScriptCall::PfuiClick(ClickAction::Item { guid, target }) = call {
            self.used.push((guid, target));
        }
        None
    }

    fn read_live(&mut self, ask: &mut live::LiveAsk<'_>) -> bool {
        ask.answer(|_: &query::Worn| Some(self.worn.clone()))
            || ask.answer(|q: &query::Container| {
                Some(
                    self.bags
                        .iter()
                        .find(|(bag, _)| *bag == q.0)
                        .map(|(_, items)| Bag {
                            items: items.clone(),
                        }),
                )
            })
            || ask.answer(|_: &query::Ammo| Some(30))
            || ask.answer(|q: &records::Item| {
                let mut words = vec![0; ITEM_WORDS];
                let name = match q.entry {
                    20 => {
                        words[11] = TRINKET;
                        words[14] = 44;
                        words[71] = 900;
                        words[72] = 901;
                        words[87] = 60_000;
                        "Rune"
                    }
                    30 => "Arrow",
                    _ => return None,
                };
                Some(Record {
                    words,
                    strings: vec![("displayName", name.into())],
                })
            })
            || ask.answer(|q: &query::Cooldown| {
                (q.spell != 0).then(|| CooldownLegs {
                    own: (q.spell == 901).then_some(Leg {
                        start: 5000,
                        duration: 90_000,
                        remaining: 40_000,
                    }),
                    base: [7000, 0, 1500],
                    gcd_category_id: 133,
                    ..Default::default()
                })
            })
    }
}

fn hosted(steps: &[&str]) -> Host {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    crate::install(&script).unwrap();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        ..Default::default()
    });
    let mut host = Host::new();
    for step in steps {
        if *step == "empty" {
            host.worn[13] = None;
        } else if *step == "refill" {
            host.worn[13] = item(100, 20);
        } else {
            script.hosted(&mut host, |script| script.run(step).unwrap());
        }
    }
    host
}

#[test]
fn a_worn_slot_refilled_with_the_same_item_shows_it_again() {
    hosted(&[
        "local t = GetEquippedItems(); assert(t[14].itemId == 20 and t[14].spellChargesRemaining == 3 and not t[1])",
        "empty",
        "assert(not GetEquippedItems('player')[14] and not GetEquippedItem('player', 14))",
        "refill",
        "assert(GetEquippedItems()[14].itemId == 20 and GetEquippedItem('player', 14).stackCount == 5)",
    ]);
}

#[test]
fn bags_answer_by_nampowers_indices_and_errors() {
    hosted(&[r#"
      assert(GetBagItem(0, 3).itemId == 30 and not GetBagItem(0, 1) and not GetBagItem(2, 1))
      local all = GetBagItems()
      assert(all[0][3].itemId == 30 and all[1][1].itemId == 30 and not all[-1])
      assert(GetBagItems(1) == all[1])
      local function fails(text, ...)
        local ok, e = pcall(GetBagItem, unpack(arg))
        assert(not ok and string.find(e, text, 1, true), tostring(e))
      end
      fails('Slot must be between 1 and 16', 0, 17)
      fails('Slot exceeds bag size', 1, 2)
      fails('Bank is not open', -1, 1)
      fails('For bag -1, slot must be', -1, 25)
      fails('Invalid bag index', 11, 1)
      assert(table.getn({pcall(GetBagItems, -1)}) == 1)
    "#]);
}

#[test]
fn searches_find_worn_items_first_and_ammo_is_summed() {
    hosted(&[r#"
      local bag, slot = FindPlayerItemSlot('rune'); assert(bag == nil and slot == 14)
      bag, slot = FindPlayerItemSlot(30); assert(bag == 0 and slot == 3)
      bag, slot = FindPlayerItemSlot('Nothing'); assert(bag == nil and slot == nil)
      local id, count = GetAmmo(); assert(id == 30 and count == 10)
      local t = GetTrinkets()
      assert(table.getn(t) == 1 and t[1].trinketName == 'Rune' and t[1].itemLevel == 44)
      assert(t[1].slotIndex == 14 and t[1].bagIndex == nil and GetTrinkets(1) ~= t)
    "#]);
}

#[test]
fn uses_go_to_the_named_unit_else_the_player() {
    let host = hosted(&[r#"
      assert(UseTrinket(2) == 1 and UseTrinket(13) == -1 and UseItemIdOrName(999) == 0)
      assert(UseItemIdOrName('arrow', '0x9') == 1)
      assert(not pcall(UseItemIdOrName, 30, 'nobody'))
    "#]);
    assert_eq!(host.used, [(100, Some(3)), (101, Some(9))]);
}

/// The running block wins; the item's own length replaces the spell's.
#[test]
fn a_trinkets_cooldown_is_its_longest_block() {
    hosted(&[r#"
      local c = GetTrinketCooldown(14)
      assert(c.isOnCooldown == 1 and c.cooldownRemainingMs == 40000 and c.itemId == 20)
      assert(c.itemActiveSpellId == 901 and c.individualDurationMs == 60000)
      assert(c.individualStartS == 5 and c.isOnGcdCategoryCooldown == 0)
      c = GetSpellIdCooldown(133)
      assert(c.isOnCooldown == 0 and c.individualDurationMs == 7000 and c.gcdCategoryId == 133)
      assert(c.itemId == 0 and c.itemHasActiveSpell == 0)
      assert(not pcall(GetItemIdCooldown, 'Rune'))
    "#]);
}
