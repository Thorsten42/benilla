//! Send the layer's bag moves: an addon's as it made them, a sort's round in one frame with its
//! relocated items locked through the engine's own lock (`0x495400`), which the slot watchers clear
//! as the server answers.

use crate::items::{Items, RandomProperties};
use crate::net::NetHandlerApp;
use crate::query_cache::Ask;
use crate::ui_items::ItemObjects;
use benilla_pfui::bags::{Executor, Slot};
use benilla_protocol::{ObjectFields, SessionEvent, SessionEventKind};
use benilla_ui::script::pfui_host::items::{self, Instance};
use benilla_ui::script::{UiScript, EQUIPMENT_BAG};
use bevy::prelude::*;

pub(super) fn register(app: &mut App) {
    app.net_handler(SessionEventKind::InventoryFailure, failure);
    app.net_handler(SessionEventKind::ItemPushResult, item_push);
    // The moves the Lua asked for, drained with the UI's other asks.
    app.add_systems(Update, drain.in_set(crate::ui_script::UiDrain));
}

fn failure(In(event): In<SessionEvent>, script: Option<NonSend<UiScript>>) {
    if let (
        SessionEvent::InventoryFailure {
            item_guid,
            item2_guid,
            ..
        },
        Some(script),
    ) = (event, script)
    {
        items::inventory_refused(script.lua(), [item_guid, item2_guid]);
    }
}

/// ClassicAPI's `C_NewItems` feed: every `SMSG_ITEM_PUSH_RESULT`, its place and item.
fn item_push(In(event): In<SessionEvent>, script: Option<NonSend<UiScript>>) {
    if let (SessionEvent::ItemPushResult(p), Some(script)) = (event, script) {
        items::new_items::push(
            script.lua(),
            p.player_guid,
            p.bag_slot,
            p.item_slot,
            p.item_entry,
        );
    }
}

/// The bags [`carried`] walks: the worn slots, the keyring, the vault, the backpack, the bags and
/// the bank's.
const BAGS: [i64; 14] = [EQUIPMENT_BAG, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10];

/// The object the player holds in `slot` (1-based) of `bag`, as the layer's item getters read it;
/// `None` for an empty slot or an object not streamed yet.
pub(crate) fn object_at(
    player: &ObjectFields,
    objects: &dyn ItemObjects,
    items: &Items,
    props: Option<&RandomProperties>,
    bag: i64,
    slot: u32,
) -> Option<Instance> {
    let slot0 = u8::try_from(slot.checked_sub(1)?).ok()?;
    if u32::from(slot0) >= slots(player, objects, bag) {
        return None;
    }
    let guid = crate::ui_items::slot_guid(player, bag, slot0, objects)?;
    let item = objects.object(guid)?;
    let item_id = item.object_entry().unwrap_or(0);
    let count = item.item_stack_count().unwrap_or(1);
    let charges = item.item_spell_charges(0).unwrap_or(0);
    let name = items.template(item_id, 0, Ask::Read).map(|record| {
        let suffix = item.item_random_properties_id() as i32;
        crate::items::item_display_name(&record.name, suffix, props)
    });
    Some(Instance {
        guid,
        item_id,
        count,
        name,
        bound: item.item_flags().is_some_and(|flags| flags & 0x1 != 0),
        uses: count.saturating_mul(if charges < 0 {
            charges.unsigned_abs()
        } else {
            1
        }),
    })
}

/// How many slots of `bag` the layer reads.
fn slots(player: &ObjectFields, objects: &dyn ItemObjects, bag: i64) -> u32 {
    match bag {
        EQUIPMENT_BAG => 19,
        -2 | 0 => 16,
        -1 => 24,
        1..=10 => {
            let guid = if bag <= 4 {
                player.player_inv_slot(19 + bag as u8 - 1)
            } else {
                player.player_bank_bag_slot(bag as u8 - 5)
            };
            guid.and_then(|guid| objects.object(guid))
                .and_then(|bag| bag.container_num_slots())
                .unwrap_or(0)
                .min(255)
        }
        _ => 0,
    }
}

/// Every object the player holds, by place ([`object_at`]).
pub(crate) fn carried(
    player: &ObjectFields,
    objects: &dyn ItemObjects,
    items: &Items,
    props: Option<&RandomProperties>,
) -> Vec<((i64, u32), Instance)> {
    let places = BAGS
        .into_iter()
        .flat_map(|bag| (1..=slots(player, objects, bag)).map(move |slot| (bag, slot)));
    places
        .filter_map(|(bag, slot)| {
            let item = object_at(player, objects, items, props, bag, slot)?;
            Some(((bag, slot), item))
        })
        .collect()
}

/// The host state the drain reads.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct BagDrive<'w, 's> {
    commands: Res<'w, crate::net::NetCommands>,
    self_q: Query<'w, 's, &'static crate::net::ObjectStore, With<crate::net::SelfPlayer>>,
    objects: crate::net::Objects<'w, 's>,
    templates: Res<'w, crate::items::Items>,
    time: Res<'w, Time>,
}

fn drain(
    mut vm: crate::script_calls::VmWith<BagDrive<'static, 'static>>,
    mut memo: Local<crate::ui_script::VmMemo<Executor>>,
) {
    vm.turn(|script, drive| {
        if let Some(script) = script {
            drain_into(script, &drive, &mut memo);
        }
    });
}

fn drain_into(
    script: &mut UiScript,
    drive: &BagDrive,
    memo: &mut crate::ui_script::VmMemo<Executor>,
) {
    let BagDrive {
        commands,
        self_q,
        objects,
        templates,
        time,
    } = drive;
    let worker = memo.get(script);
    let incoming = items::take_bag_moves(script.lua());
    let Ok(store) = self_q.single() else {
        worker.clear();
        items::set_bag_busy(script.lua(), false);
        return;
    };
    worker.enqueue(incoming);
    let locks = script.item_locks();
    let read = |bag, slot| {
        if !items::bag_position_available(script.lua(), bag, slot)
            || crate::ui_items::bag_num_slots(&store.0, bag, objects).is_none_or(|n| slot > n)
        {
            return None;
        }
        let guid = crate::ui_items::slot_guid(
            &store.0,
            bag,
            u8::try_from(slot.checked_sub(1)?).ok()?,
            objects,
        );
        let Some(guid) = guid else {
            return Some(Slot::default());
        };
        let fields = objects.object(guid)?;
        let id = fields.object_entry()?;
        let template = templates.template(id, guid, crate::query_cache::Ask::New(commands))?;
        Some(Slot {
            guid,
            id,
            count: fields.item_stack_count()?,
            max_stack: template.stackable.max(1),
            locked: locks.contains(&guid),
        })
    };
    let item = |guid| {
        let count = objects.object(guid)?.item_stack_count()?;
        Some((count, locks.contains(&guid)))
    };
    let (sends, release) = worker.next(time.elapsed_secs_f64(), read, item);
    let busy = worker.busy();
    for guid in release {
        script.unlock_item(guid);
    }
    for send in sends {
        // A move within the bags binds nothing, so it goes out as the stock sender sends a whole
        // stack or a split.
        crate::ui_items::pfui::send_container_move(commands, send.movement);
        for guid in send.lock {
            script.lock_item(guid);
        }
    }
    items::set_bag_busy(script.lua(), busy);
}
