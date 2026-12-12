//! Send the layer's bag moves: an addon's as it made them, a sort's round in one frame with its
//! relocated items locked through the engine's own lock (`0x495400`), which the slot watchers clear
//! as the server answers.

use crate::net::NetHandlerApp;
use benilla_pfui::bags::{Executor, Slot};
use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::{pfui_host::items, UiScript};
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
