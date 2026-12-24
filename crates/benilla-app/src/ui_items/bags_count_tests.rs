//! ClassicAPI's `C_Item.GetItemCount` over the player's own fields, as its `item/Count.cpp` counts
//! by the client's inventory walk (`0x622420`): what is worn, each worn bag and its contents, the
//! backpack and the keyring, with the bank only when asked for; a broken item is not counted.

use benilla_protocol::ObjectFields;
use benilla_ui::script::{ItemTemplateView, UiScript};
use bevy::prelude::*;

use crate::items::{test_spawn_item, test_template, Items};
use crate::spell::Cooldowns;

const BAG: u32 = 4500;
const POTION: u32 = 858;
const WAND: u32 = 5240;

/// A stack of `entry`, or one item with `charges` left; `durability` as (now, at most).
fn item(entry: u32, stack: u32, charges: i32, durability: (u32, u32)) -> ObjectFields {
    ObjectFields::from_pairs(&[
        (2, 0x3),
        (3, entry),
        (14, stack),
        (16, charges as u32),
        (46, durability.0),
        (47, durability.1),
    ])
}

/// The player wears a bag that holds two potions and carries three potions in the backpack, five in
/// the bank, a broken wand and a whole one, and a wand with six charges in the bank.
fn app() -> App {
    let mut app = App::new();
    app.init_resource::<Items>()
        .init_resource::<Cooldowns>()
        .init_resource::<crate::net::GuidIndex>()
        .init_resource::<crate::ui_chat::ChatLog>()
        .init_resource::<crate::sound::MessageSounds>()
        .init_resource::<crate::names::NameCache>()
        .init_resource::<crate::ui_petition::PetitionRecords>()
        .insert_resource(crate::ui_script::HostClock(crate::ui_script::UiClock {
            anchor: std::time::Instant::now(),
            ui_now: 1000.0,
        }));
    for (entry, name) in [
        (BAG, "Traveler's Backpack"),
        (POTION, "Potion"),
        (WAND, "Wand"),
    ] {
        app.world_mut()
            .resource_mut::<Items>()
            .insert_template(entry, Some(test_template(name)));
    }
    let guid = |n: u64| u64::from(benilla_protocol::guid::HIGH_ITEM) << 48 | n;
    let bag = guid(1);
    let world = app.world_mut();
    let first = guid(2);
    test_spawn_item(
        world,
        bag,
        ObjectFields::from_pairs(&[
            (2, 0x7),
            (3, BAG),
            (14, 1),
            (48, 16),
            (50, first as u32),
            (51, (first >> 32) as u32),
        ]),
        true,
    );
    test_spawn_item(world, first, item(POTION, 2, 0, (0, 0)), false);
    test_spawn_item(world, guid(3), item(POTION, 3, 0, (0, 0)), false);
    test_spawn_item(world, guid(4), item(WAND, 1, -40, (0, 50)), false);
    test_spawn_item(world, guid(5), item(WAND, 1, -7, (50, 50)), false);
    test_spawn_item(world, guid(6), item(POTION, 5, 0, (0, 0)), false);
    test_spawn_item(world, guid(7), item(WAND, 1, -6, (50, 50)), false);
    let mut fields = vec![(2, 0x19)];
    // The first bag's slot, the backpack's first three and the bank's first two.
    for (at, holds) in [
        (524, bag),
        (532, guid(3)),
        (534, guid(4)),
        (536, guid(5)),
        (564, guid(6)),
        (566, guid(7)),
    ] {
        fields.push((at, holds as u32));
        fields.push((at + 1, (holds >> 32) as u32));
    }
    world.spawn((
        crate::net::SelfPlayer,
        crate::net::ObjectStore(ObjectFields::from_pairs(&fields)),
    ));
    let mut script = UiScript::new().unwrap();
    script.set_now(1000.0);
    script.register_cvars(crate::cvars::registered_pairs());
    benilla_pfui::install(&script).unwrap();
    for (id, name, stackable, charges) in [
        (BAG, "Traveler's Backpack", 1, 0),
        (POTION, "Potion", 5, 0),
        (WAND, "Wand", 1, -40),
    ] {
        script.set_item_template(
            id,
            ItemTemplateView {
                name: name.into(),
                stackable,
                use_spell_charges: charges,
                ..Default::default()
            },
        );
    }
    app.insert_non_send_resource(script);
    app
}

fn count(app: &mut App, args: &str) -> i64 {
    let chunk = format!("return C_Item.GetItemCount({args})");
    crate::ui_items::bags::eval_with_bags(app.world_mut(), &chunk)
}

#[test]
fn the_count_walks_what_the_player_wears_and_carries() {
    let mut app = app();
    assert_eq!(count(&mut app, "858"), 5, "a worn bag's and the backpack's");
    assert_eq!(count(&mut app, "858, true"), 10, "the bank on request");
    assert_eq!(count(&mut app, "'potion', 1"), 10, "by name, any case");
    assert_eq!(count(&mut app, "'item:858'"), 5);
    assert_eq!(count(&mut app, "4500"), 1, "a worn bag is an item too");
    assert_eq!(count(&mut app, "5240"), 1, "the broken wand is not counted");
    assert_eq!(count(&mut app, "5240, true"), 2);
    assert_eq!(count(&mut app, "999"), 0);
}

/// The charges are those the player carries, whatever `includeBank` says.
#[test]
fn the_uses_count_the_carried_charges_and_never_the_banks() {
    let mut app = app();
    assert_eq!(count(&mut app, "5240, false, true"), 7);
    assert_eq!(count(&mut app, "5240, true, true"), 7);
    assert_eq!(
        count(&mut app, "858, false, true"),
        5,
        "a stack has no uses"
    );
}
