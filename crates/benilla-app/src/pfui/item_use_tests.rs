use super::*;
use crate::items::Items;
use crate::pfui::test_support::{fixture as spell_fixture, run, with_unit_targets};
use benilla_protocol::messages::{ItemSpellEntry, ItemUseSpell, UseItemTarget};
use benilla_ui::script::{pfui_host::items, ContainerSlot, ContainerState};

const ITEM: u64 = 0x4000_0000_0000_0001;
const OTHER_ITEM: u64 = 0x4000_0000_0000_0002;
const ENTRY: u32 = 12345;

fn fixture(bind: bool) -> (App, crossbeam_channel::Receiver<ClientCommand>) {
    let (mut app, rx) = spell_fixture();
    with_unit_targets(&mut app);
    let world = app.world_mut();
    for guid in [ITEM, OTHER_ITEM] {
        crate::items::test_spawn_item(
            world,
            guid,
            benilla_protocol::ObjectFields::from_pairs(&[(3, ENTRY), (14, 1)]),
            false,
        );
    }
    let mut template = crate::items::test_template("Test item");
    template.bonding = if bind { 3 } else { 0 };
    template.use_spell = Some(ItemUseSpell {
        spell_id: 2050,
        cooldown_ms: -1,
        category: 0,
        category_cooldown_ms: -1,
    });
    template.spells = vec![ItemSpellEntry {
        index: 1,
        spell_id: 2050,
        trigger: 0,
        charges: 0,
        cooldown_ms: -1,
        category: 0,
        category_cooldown_ms: -1,
    }];
    world
        .resource_mut::<Items>()
        .insert_template(ENTRY, Some(template));
    set_slots(&mut app, ITEM, OTHER_ITEM);
    let mut script = app.world_mut().non_send_resource_mut::<UiScript>();
    script.set_container(
        0,
        Some(ContainerState {
            num_slots: 16,
            slots: [
                (
                    1,
                    ContainerSlot {
                        item_id: ENTRY,
                        count: 1,
                        guid: ITEM,
                        ..Default::default()
                    },
                ),
                (
                    2,
                    ContainerSlot {
                        item_id: ENTRY,
                        count: 1,
                        guid: OTHER_ITEM,
                        ..Default::default()
                    },
                ),
            ]
            .into(),
            ..Default::default()
        }),
    );
    items::set_instances(
        script.lua(),
        [
            (
                (0, 1),
                items::Instance {
                    guid: ITEM,
                    item_id: ENTRY,
                    name: Some("Test item".into()),
                    count: 1,
                    uses: 0,
                    bound: false,
                },
            ),
            (
                (0, 2),
                items::Instance {
                    guid: OTHER_ITEM,
                    item_id: ENTRY,
                    name: Some("Test item".into()),
                    count: 1,
                    uses: 0,
                    bound: false,
                },
            ),
        ],
    );
    (app, rx)
}

fn set_slots(app: &mut App, first: u64, second: u64) {
    let world = app.world_mut();
    let me = world.resource::<crate::net::GuidIndex>().0[&3];
    world
        .entity_mut(me)
        .insert(ObjectStore(benilla_protocol::ObjectFields::from_pairs(&[
            (2, 0x19),
            (22, 100),
            (28, 100),
            (16, 4),
            (532, first as u32),
            (533, (first >> 32) as u32),
            (534, second as u32),
            (535, (second >> 32) as u32),
        ])));
}

fn uses(rx: &crossbeam_channel::Receiver<ClientCommand>) -> Vec<(u8, u8, u8, UseItemTarget)> {
    rx.try_iter()
        .filter_map(|c| match c {
            ClientCommand::UseItem {
                bag_index,
                slot,
                spell_index,
                target,
            } => Some((bag_index, slot, spell_index, target)),
            ClientCommand::SellItem { .. }
            | ClientCommand::AutoBankItem { .. }
            | ClientCommand::AutoEquipItem { .. } => {
                panic!("direct API took a bag-click mode: {c:?}")
            }
            _ => None,
        })
        .collect()
}

/// The confirm is a call, applied inside the verb.
fn confirm(app: &mut App) {
    run(app, "ConfirmBindOnUse()");
}

#[test]
fn item_uses_follow_ordered_target_changes_without_reselecting() {
    for (lua, target, selected) in [
        (
            "C_Item.UseItemByName(12345,'target');TargetUnit('player')",
            4,
            3,
        ),
        (
            "TargetUnit('player');C_Item.UseItemByName(12345,'target')",
            3,
            3,
        ),
        (
            "TargetUnit('player');C_Item.UseItemByName(12345,'targettarget')",
            4,
            3,
        ),
        ("C_Item.UseItemByName(12345,'player')", 3, 4),
    ] {
        let (mut app, rx) = fixture(false);
        run(&mut app, lua);
        assert_eq!(
            uses(&rx),
            vec![(255, 23, 1, UseItemTarget::Unit(target))],
            "{lua}"
        );
        assert_eq!(
            app.world().resource::<crate::target::Selection>().guid,
            Some(selected)
        );
    }
}

#[test]
fn direct_item_api_bypasses_vendor_bank_and_equip_modes() {
    for mode in [0, 1, 2] {
        let (mut app, rx) = fixture(false);
        match mode {
            0 => app
                .world_mut()
                .resource_mut::<crate::ui_merchant::MerchantOpen>()
                .open(50, vec![]),
            1 => app
                .world_mut()
                .resource_mut::<crate::ui_bank::BankOpen>()
                .open(51),
            _ => {
                let mut template = crate::items::test_template("Equippable item");
                template.inventory_type = 13;
                // No ON_USE: direct use must not auto-equip it.
                app.world_mut()
                    .resource_mut::<Items>()
                    .insert_template(ENTRY, Some(template));
            }
        }
        run(&mut app, "C_Item.UseItemByName(12345,'player')");
        assert_eq!(uses(&rx).len(), usize::from(mode < 2));
    }
}

#[test]
fn item_request_resolves_its_guid_at_the_new_slot() {
    let (mut app, rx) = fixture(false);
    // The item moved before the call: the call finds it where it is, as it applies.
    set_slots(&mut app, OTHER_ITEM, ITEM);
    run(&mut app, "C_Item.UseItemByName(12345,'player')");
    assert_eq!(uses(&rx), vec![(255, 24, 1, UseItemTarget::Unit(3))]);
}

#[test]
fn missing_target_item_or_pending_slot_refuses_before_a_bind_prompt() {
    for mode in [0, 1, 2] {
        let (mut app, rx) = fixture(true);
        // The target, the item or its slot gone before the call applies.
        match mode {
            0 => {
                app.world_mut()
                    .resource_mut::<crate::net::GuidIndex>()
                    .0
                    .remove(&4);
            }
            1 => set_slots(&mut app, 0, OTHER_ITEM),
            _ => app
                .world_mut()
                .non_send_resource_mut::<UiScript>()
                .lock_item(ITEM),
        }
        run(&mut app, "C_Item.UseItemByName(12345,'target')");
        assert!(uses(&rx).is_empty());
        assert!(app
            .world()
            .resource::<crate::ui_bind_confirm::PendingBindOnUse>()
            .0
            .is_none());
    }
}

#[test]
fn bind_confirmation_retains_target_and_finds_the_moved_instance_only_once() {
    let (mut app, rx) = fixture(true);
    run(
        &mut app,
        "C_Item.UseItemByName(12345,'target');TargetUnit('player')",
    );
    assert!(uses(&rx).is_empty());
    assert!(app
        .world()
        .resource::<crate::ui_bind_confirm::PendingBindOnUse>()
        .0
        .is_some());
    set_slots(&mut app, OTHER_ITEM, ITEM);
    confirm(&mut app);
    assert_eq!(uses(&rx), vec![(255, 24, 1, UseItemTarget::Unit(4))]);
    confirm(&mut app);
    assert!(uses(&rx).is_empty());
}

#[test]
fn changed_items_units_locks_or_vm_invalidate_the_owned_confirmation() {
    for mode in [0, 1, 2, 3, 4] {
        let (mut app, rx) = fixture(true);
        run(
            &mut app,
            "C_Item.UseItemByName(12345,'target');TargetUnit('player')",
        );
        match mode {
            0 => {
                app.world_mut()
                    .resource_mut::<crate::net::GuidIndex>()
                    .0
                    .remove(&4);
            }
            1 => set_slots(&mut app, 0, OTHER_ITEM),
            2 => app
                .world_mut()
                .non_send_resource_mut::<UiScript>()
                .lock_item(ITEM),
            3 => {
                let mut template = crate::items::test_template("Transformed item");
                template.start_quest = 42;
                app.world_mut()
                    .resource_mut::<Items>()
                    .insert_template(ENTRY, Some(template));
            }
            _ => {
                let script = UiScript::new().unwrap();
                benilla_pfui::install(&script).unwrap();
                app.world_mut().insert_non_send_resource(script);
            }
        }
        confirm(&mut app);
        assert!(uses(&rx).is_empty(), "mode {mode}");
        assert!(app
            .world()
            .resource::<crate::ui_bind_confirm::PendingBindOnUse>()
            .0
            .is_none());
    }
}

#[test]
fn an_ordinary_deferred_use_replaces_the_extension_target_even_for_the_same_item() {
    let (mut app, rx) = fixture(true);
    run(
        &mut app,
        "C_Item.UseItemByName(12345,'target');TargetUnit('player');UseContainerItem(0,1)",
    );
    confirm(&mut app);
    assert_eq!(uses(&rx), vec![(255, 23, 1, UseItemTarget::Unit(3))]);
}

#[test]
fn an_implicit_target_is_also_retained_across_bind_confirmation() {
    let (mut app, rx) = fixture(true);
    run(&mut app, "C_Item.UseItemByName(12345);TargetUnit('player')");
    confirm(&mut app);
    assert_eq!(uses(&rx), vec![(255, 23, 1, UseItemTarget::Unit(4))]);
}

/// A chain naming nobody is no target: the item is still used, and its friendly spell arms the
/// target cursor as the stock bag click does with nothing selected.
#[test]
fn a_target_chain_naming_nobody_still_uses_the_item() {
    let (mut app, rx) = fixture(false);
    run(
        &mut app,
        "ClearTarget();C_Item.UseItemByName(12345,'target')",
    );
    assert!(uses(&rx).is_empty());
    assert!(app
        .world()
        .resource::<crate::spell::SpellTargeting>()
        .active());
    assert_eq!(
        app.world().resource::<crate::target::Selection>().guid,
        None
    );
}

/// Where [`ground_item`]'s unit 4 stands, in wire coordinates.
const FEET: UseItemTarget = UseItemTarget::Dest([7.0, -1.0, 5.0]);

/// [`fixture`]'s item with a spell cast on the ground, and unit 4 selected at [`FEET`].
fn ground_item() -> (App, crossbeam_channel::Receiver<ClientCommand>) {
    let (mut app, rx) = fixture(false);
    let world = app.world_mut();
    let unit = world.resource::<crate::net::GuidIndex>().0[&4];
    world
        .entity_mut(unit)
        .insert(Transform::from_xyz(1.0, 5.0, -7.0));
    let spell = benilla_formats::SpellDisplay {
        name: "Bomb".into(),
        targets: 0x40,
        ..Default::default()
    };
    world.resource_mut::<crate::ui_action::Spells>().catalog =
        benilla_formats::SpellCatalog::from_displays([(2050, spell)].into());
    (app, rx)
}

fn reticle(app: &App) -> bool {
    app.world()
        .resource::<crate::spell::SpellTargeting>()
        .active()
}

/// A ground-target use goes out as the item's own, at the unit's feet or on the ground under the
/// cursor, whichever verb or frame action made it.
#[test]
fn a_ground_item_lands_at_the_units_feet_or_under_the_cursor() {
    const PRESS: &str = "press=function(unit) local b=CreateFrame('Button');\
        b:SetAttribute('type','item');b:SetAttribute('item','Test item');\
        b:SetAttribute('unit',unit);b:Click('LeftButton') end";
    let under = [3.0, 2.0, 1.0];
    for (lua, dest) in [
        ("assert(C_Item.UseAtUnit(12345,'target')==true)", FEET),
        ("C_Item.UseItemByName(12345,'target')", FEET),
        ("press('target')", FEET),
        (
            "assert(C_Item.UseAtCursor(12345)==true)",
            UseItemTarget::Dest(under),
        ),
        (
            "C_Item.UseItemByName(12345,'cursor')",
            UseItemTarget::Dest(under),
        ),
        ("press('cursor')", UseItemTarget::Dest(under)),
    ] {
        let (mut app, rx) = ground_item();
        benilla_ui::script::pfui_host::macro_verbs::set_cursor_point(
            app.world().non_send_resource::<UiScript>().lua(),
            Some(under),
            None,
        );
        run(&mut app, PRESS);
        run(&mut app, lua);
        assert_eq!(uses(&rx), [(255, 23, 1, dest)], "{lua}");
        assert!(!reticle(&app), "{lua}");
    }
}

/// An explicit false leaves the item's reticle for the player's click.
#[test]
fn a_held_ground_item_waits_for_the_players_click() {
    let (mut app, rx) = ground_item();
    run(
        &mut app,
        "assert(C_Item.UseAtUnit(12345,'target',false)==true)",
    );
    assert!(uses(&rx).is_empty());
    assert!(reticle(&app));
}

/// The use primitive `0x5d8d00` answers for its own cast alone: an item that asks to bind first
/// and one that opens its pages were not used at the unit.
#[test]
fn a_use_that_casts_nothing_answers_false() {
    let (mut app, rx) = fixture(false);
    run(&mut app, "assert(C_Item.UseAtUnit(12345,'target')==true)");
    assert_eq!(uses(&rx), [(255, 23, 1, UseItemTarget::Unit(4))]);

    let (mut app, rx) = fixture(true);
    run(&mut app, "assert(C_Item.UseAtUnit(12345,'target')==false)");
    assert!(uses(&rx).is_empty());

    let (mut app, rx) = fixture(false);
    let mut book = crate::items::test_template("Test item");
    book.page_text = 7;
    app.world_mut()
        .resource_mut::<Items>()
        .insert_template(ENTRY, Some(book));
    run(&mut app, "assert(C_Item.UseAtUnit(12345,'target')==false)");
    assert!(uses(&rx).is_empty());
}

#[cfg(feature = "nampower")]
mod queue {
    use super::*;
    use crate::pfui::test_support::casting;

    const WATCH: &str = "seen={};watch=CreateFrame('Frame');\
        watch:RegisterEvent('SPELL_CAST_EVENT');\
        watch:SetScript('OnEvent',function() table.insert(seen,{arg1,arg2,arg5}) end)";

    fn check(app: &App, lua: &str) {
        let script = app.world().non_send_resource::<UiScript>();
        script.run(lua).unwrap();
    }

    /// Nampower's hook stands on the cast function an item's use calls too.
    #[test]
    fn an_item_use_waits_out_the_cast_and_keeps_its_target() {
        for (left, sent) in [(300.0, true), (3000.0, false)] {
            let (mut app, rx) = fixture(false);
            run(&mut app, WATCH);
            casting(&app, Some(left));
            run(
                &mut app,
                "C_Item.UseItemByName(12345,'player');TargetUnit('0x0000000000000004')",
            );
            assert!(uses(&rx).is_empty(), "{left}");
            check(
                &app,
                &format!("assert(#rows=={} and #seen==0)", u8::from(sent)),
            );
            casting(&app, None);
            run(&mut app, "");
            let expected = if sent {
                vec![(255, 23, 1, UseItemTarget::Unit(3))]
            } else {
                vec![]
            };
            assert_eq!(uses(&rx), expected, "{left}");
            if sent {
                check(
                    &app,
                    "assert(rows[1][1]==2 and rows[2][1]==3 and rows[2][2]==2050);\
                     assert(#seen==1 and seen[1][1]==1 and seen[1][2]==2050 and seen[1][3]==12345)",
                );
            }
        }
    }

    #[test]
    fn a_free_item_use_goes_at_once_and_names_its_item() {
        let (mut app, rx) = fixture(false);
        run(&mut app, WATCH);
        run(&mut app, "C_Item.UseItemByName(12345,'target')");
        assert_eq!(uses(&rx), vec![(255, 23, 1, UseItemTarget::Unit(4))]);
        check(&app, "assert(#rows==0 and #seen==1 and seen[1][3]==12345)");
    }

    #[test]
    fn a_use_naming_no_unit_names_its_item_too() {
        for press in ["C_Item.UseItemByName(12345)", "UseContainerItem(0,1)"] {
            let (mut app, rx) = fixture(false);
            run(&mut app, WATCH);
            run(&mut app, press);
            assert_eq!(uses(&rx).len(), 1, "{press}");
            check(
                &app,
                &format!("assert(#seen==1 and seen[1][3]==12345, [[{press}]]..#seen)"),
            );
        }
    }

    /// A held use has cast nothing yet, so the verb answers false; the release places it at the
    /// unit all the same.
    #[test]
    fn a_queued_ground_item_still_lands_at_the_units_feet() {
        let (mut app, rx) = ground_item();
        pointer(&mut app);
        casting(&app, Some(300.0));
        run(&mut app, "assert(C_Item.UseAtUnit(12345,'target')==false)");
        assert!(uses(&rx).is_empty());
        assert!(!reticle(&app));
        casting(&app, None);
        run(&mut app, "");
        assert_eq!(uses(&rx), [(255, 23, 1, FEET)]);
        assert!(!reticle(&app));
    }

    /// Where the pointer is on the ground, in wire coordinates.
    const POINTER: UseItemTarget = UseItemTarget::Dest([3.0, -2.0, 1.0]);

    fn pointer(app: &mut App) {
        app.insert_resource(crate::target::PickOcclusion {
            point: Some(Vec3::new(2.0, 1.0, -3.0)),
            ..Default::default()
        });
    }

    /// A use at the cursor waits with the ground it was over; pressed over none, it lands where
    /// the pointer is as the queue lets it go.
    #[test]
    fn a_queued_item_at_the_cursor_keeps_its_ground_or_takes_the_pointers() {
        let under = [9.0, 8.0, 7.0];
        for (point, dest) in [(Some(under), UseItemTarget::Dest(under)), (None, POINTER)] {
            let (mut app, rx) = ground_item();
            benilla_ui::script::pfui_host::macro_verbs::set_cursor_point(
                app.world().non_send_resource::<UiScript>().lua(),
                point,
                None,
            );
            casting(&app, Some(300.0));
            run(&mut app, "C_Item.UseAtCursor(12345)");
            assert!(uses(&rx).is_empty());
            pointer(&mut app);
            casting(&app, None);
            run(&mut app, "");
            assert_eq!(uses(&rx), [(255, 23, 1, dest)], "{point:?}");
            assert!(!reticle(&app));
        }
    }

    /// The bind question is asked at the press; the queue's release does not ask again.
    #[test]
    fn a_confirmed_bind_waits_in_the_queue_and_is_not_asked_twice() {
        let (mut app, rx) = fixture(true);
        casting(&app, Some(300.0));
        run(&mut app, "C_Item.UseItemByName(12345,'player')");
        assert!(uses(&rx).is_empty());
        check(&app, "assert(#rows==0)");
        confirm(&mut app);
        assert!(uses(&rx).is_empty());
        check(&app, "assert(#rows==1 and rows[1][1]==2)");
        casting(&app, None);
        run(&mut app, "");
        assert_eq!(uses(&rx).len(), 1);
    }
}
