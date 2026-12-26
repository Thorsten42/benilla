//! The mail window as 3.3.5 has it: up to [`SLOTS`] items on the mail the player writes, each sent
//! in a mail of its own, and an inbox message emptied with one call.
//!
//! 1.12's functions work on one attachment, [`Model::mail_send_item`]. The slot they work on is
//! the focused one; each function here first moves the slot it names there. `CMSG_SEND_MAIL`
//! names one item, so a mail for each goes out, the next when the last one's result says yes and
//! its item has left the player: the server also says yes to a mail it keeps, so an item still
//! there is asked after with the next-mail-time query, which the server answers after the mail.
//! Every mail has the subject and the text; the last has the money. A mail that fails ends the
//! queue, and what was not sent stays on the draft.
//!
//! Follows ClassicAPI's `mail/Attachments.cpp`, `mail/Send.cpp`, `mail/Inbox.cpp` and
//! `mail/Result.cpp`.

use mlua::{Function, Lua, MultiValue, Table, Value};

use crate::script::binding_abi::{is_number, number_arg, optional_string, string_arg};
use crate::script::cursor::{self, CursorItem, CursorPayload};
use crate::script::mail::{holds, mailbox_now, row_now, submit};
use crate::script::pfui_host::client_errors::index_arg;
use crate::script::tick::verb;
use crate::script::{MailCall, MailRowVerb, MailSendRequest, Model, ScriptValue, UiScript};

/// 3.3.5's attachment slots.
const SLOTS: usize = 12;

/// What each mail costs to send, in copper.
const POSTAGE: u32 = 30;

/// `SMSG_SEND_MAIL_RESULT`'s actions: a mail sent, money taken.
const ACTION_SEND: u32 = 0;
const ACTION_MONEY_TAKEN: u32 = 1;

/// The draft's state 1.12 has no place for.
#[derive(Clone, Default)]
pub(crate) struct Draft {
    /// The attachments of the slots out of focus; the focused one's entry is empty, its item
    /// being [`Model::mail_send_item`].
    others: [Option<CursorItem>; SLOTS],
    /// The slot 1.12's functions work on, from 0.
    focus: usize,
    /// `SetSendMailShowing`: `UseContainerItem` attaches its item.
    showing: bool,
    /// The mails on their way out.
    queue: Option<Queue>,
    /// The mail whose item follows its money.
    looting: Option<u32>,
}

#[derive(Clone)]
struct Queue {
    stage: Stage,
    target: String,
    subject: String,
    body: String,
    stationery: u32,
    package: u32,
    /// For the last mail.
    money: u32,
    /// The slot of the mail that is out.
    slot: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    /// The mail is out, its result is not here.
    Result,
    /// The server said yes; the item should leave the player.
    Item,
    /// The item is still there, and the next-mail-time query is out.
    Query,
    /// Its answer is here.
    Answered,
}

fn attached(model: &Model, slot: usize) -> Option<&CursorItem> {
    if slot == model.mail_draft.focus {
        model.mail_send_item.as_ref()
    } else {
        model.mail_draft.others[slot].as_ref()
    }
}

fn attached_guid(model: &Model, slot: usize) -> u64 {
    attached(model, slot).map_or(0, |item| item.guid)
}

/// Take the item off `slot`; its lock is the caller's.
fn forget(model: &mut Model, slot: usize) -> Option<CursorItem> {
    if slot == model.mail_draft.focus {
        model.mail_send_item.take()
    } else {
        model.mail_draft.others[slot].take()
    }
}

/// 1.12's functions work on `slot` from here.
fn focus(model: &mut Model, slot: usize) {
    let draft = &mut model.mail_draft;
    if slot != draft.focus {
        draft.others[draft.focus] = model.mail_send_item.take();
        model.mail_send_item = draft.others[slot].take();
        draft.focus = slot;
    }
}

fn first(model: &Model) -> Option<usize> {
    (0..SLOTS).find(|&slot| attached(model, slot).is_some())
}

fn count(model: &Model) -> usize {
    (0..SLOTS)
        .filter(|&slot| attached(model, slot).is_some())
        .count()
}

/// Whether item `guid` is on the draft and out of focus; the focused one is the base's own test.
pub(crate) fn holds_attached(model: &Model, guid: u64) -> bool {
    let held = |item: &Option<CursorItem>| item.as_ref().is_some_and(|i| i.guid == guid);
    model.mail_draft.others.iter().any(held)
}

/// The base's reset of the draft empties the slots out of focus and ends the queue; the items'
/// GUIDs, which the caller unlocks. A result the queue took does not come again, so its end lifts
/// the request lock.
pub(crate) fn reset(model: &mut Model) -> Vec<u64> {
    if let Some(queue) = model.mail_draft.queue.take() {
        if queue.stage != Stage::Result {
            model.mail_busy = false;
        }
    }
    let others = &mut model.mail_draft.others;
    others
        .iter_mut()
        .filter_map(|item| Some(item.take()?.guid))
        .collect()
}

fn model(lua: &Lua) -> mlua::AppDataRef<'_, Model> {
    lua.app_data_ref::<Model>().expect("model app_data")
}

fn model_mut(lua: &Lua) -> mlua::AppDataRefMut<'_, Model> {
    lua.app_data_mut::<Model>().expect("model app_data")
}

fn signal(lua: &Lua, event: &'static str) {
    verb(lua, |model| model.raise(event, Vec::new()));
}

/// A red line of the interface's own strings, `other` where it has none.
fn error_line(lua: &Lua, key: &str, other: &str) -> mlua::Result<()> {
    let text = match lua.globals().get::<Value>(key)? {
        Value::String(text) if !text.as_bytes().is_empty() => text.to_string_lossy(),
        _ => other.to_string(),
    };
    super::fire_pfui_event(lua, "UI_ERROR_MESSAGE", vec![ScriptValue::Str(text)]);
    Ok(())
}

fn no_free_slot(lua: &Lua) -> mlua::Result<()> {
    error_line(
        lua,
        "ERR_MAIL_INVALID_ATTACHMENT_SLOT",
        "You cannot attach more than 12 items to mail.",
    )
}

/// The slot argument, from 0: 1.12's one slot without a number, `None` for a number that names
/// no slot.
fn slot_arg(lua: &Lua, value: Value) -> Option<usize> {
    match is_number(lua, value) {
        Some(n) => (n >= 1.0 && n < SLOTS as f64 + 1.0).then(|| n as usize - 1),
        None => Some(0),
    }
}

fn truthy(value: &Value) -> bool {
    !matches!(value, Value::Nil | Value::Boolean(false))
}

fn busy(lua: &Lua) -> bool {
    model(lua).mail_draft.queue.is_some()
}

/// Swap the cursor's item with the one in `slot`, as 1.12's button does. An item unlocked by hand
/// can be picked up while it is attached; it then leaves the slot it had.
fn click(lua: &Lua, stock: &Function, slot: usize) -> mlua::Result<()> {
    focus(&mut model_mut(lua), slot);
    stock.call::<()>(())?;
    let moved = {
        let mut model = model_mut(lua);
        let guid = attached_guid(&model, slot);
        let mut moved = false;
        for other in (0..SLOTS).filter(|&other| guid != 0 && other != slot) {
            if attached_guid(&model, other) == guid {
                forget(&mut model, other);
                moved = true;
            }
        }
        moved
    };
    if moved {
        signal(lua, "MAIL_SEND_INFO_UPDATE");
    }
    Ok(())
}

/// Send the mail of the first attached item.
fn send_next(lua: &Lua) -> mlua::Result<()> {
    let request = {
        let mut model = model_mut(lua);
        let model = &mut *model;
        let Some(slot) = first(model) else {
            return Ok(());
        };
        let (item_guid, last) = (attached_guid(model, slot), count(model) == 1);
        let Some(queue) = model.mail_draft.queue.as_mut() else {
            return Ok(());
        };
        queue.slot = slot;
        queue.stage = Stage::Result;
        model.mail_send_pending = true;
        model.mail_busy = true;
        MailSendRequest {
            target: queue.target.clone(),
            subject: queue.subject.clone(),
            body: queue.body.clone(),
            stationery: queue.stationery,
            money: if last { queue.money } else { 0 },
            cod: 0,
            item_guid,
            package: queue.package,
        }
    };
    submit(lua, MailCall::Send(request))
}

/// The queue ends, and with it the two locks its mail held.
fn end_queue(lua: &Lua) {
    let mut model = model_mut(lua);
    model.mail_draft.queue = None;
    model.mail_send_pending = false;
    model.mail_busy = false;
}

/// The mail that is out was sent: the next one, or the end of the last.
fn advance(lua: &Lua, slot: usize) -> mlua::Result<()> {
    let more = {
        let mut model = model_mut(lua);
        forget(&mut model, slot);
        first(&model).is_some()
    };
    if more {
        send_next(lua)?;
        // Last: a handler may close the mailbox.
        signal(lua, "MAIL_SEND_INFO_UPDATE");
        return Ok(());
    }
    model_mut(lua).mail_draft.queue = None;
    crate::script::calls::display_error(lua, "ERR_MAIL_SENT")?;
    crate::script::mail::clear_draft(lua);
    end_queue(lua);
    signal(lua, "MAIL_FAILED");
    signal(lua, "MAIL_SUCCESS");
    Ok(())
}

fn step(lua: &Lua) -> mlua::Result<bool> {
    let (slot, stage, kept) = {
        let model = model(lua);
        let Some(queue) = &model.mail_draft.queue else {
            return Ok(false);
        };
        if queue.stage == Stage::Result {
            return Ok(false);
        }
        let guid = attached_guid(&model, queue.slot);
        let kept = guid != 0 && super::items::carries(lua, &model, guid);
        (queue.slot, queue.stage, kept)
    };
    if !kept {
        advance(lua, slot)?;
        return Ok(false);
    }
    match stage {
        Stage::Item => {
            if let Some(queue) = &mut model_mut(lua).mail_draft.queue {
                queue.stage = Stage::Query;
            }
            Ok(true)
        }
        // The server said yes and kept the mail, with no reason: the line for an error the client
        // does not know.
        Stage::Answered => {
            model_mut(lua).mail_draft.queue = None;
            crate::script::calls::display_error(lua, "ERR_MAIL_DATABASE_ERROR")?;
            end_queue(lua);
            signal(lua, "MAIL_FAILED");
            Ok(false)
        }
        Stage::Query | Stage::Result => Ok(false),
    }
}

impl UiScript {
    /// The world tick's step of the queue: the next mail once the last one's item has left the
    /// player. Whether the host now sends the next-mail-time query.
    pub fn step_mail_queue(&mut self) -> bool {
        step(&self.lua).unwrap_or_else(|error| {
            super::report_error(&self.lua, error.to_string());
            false
        })
    }

    /// A send's result, before the base hears it: whether the queue takes it, as it does a yes to
    /// its own mail. A no ends the queue and goes on to the base.
    pub fn mail_queue_takes(&mut self, sent: bool) -> bool {
        let mut model = self.model_mut();
        let queue = &mut model.mail_draft.queue;
        match queue {
            Some(out) if out.stage == Stage::Result && sent => {
                out.stage = Stage::Item;
                true
            }
            Some(out) if out.stage == Stage::Result => {
                *queue = None;
                false
            }
            _ => false,
        }
    }

    /// The next-mail-time query's answer.
    pub fn mail_time_answered(&mut self) {
        if let Some(queue) = &mut self.model_mut().mail_draft.queue {
            if queue.stage == Stage::Query {
                queue.stage = Stage::Answered;
            }
        }
    }

    /// Any mail result, after the base's own handling: the item of a mail that gave its money, and
    /// `MAIL_SUCCESS` for a yes the queue did not take.
    pub fn mail_answered(&mut self, mail_id: u32, action: u32, ok: bool) {
        if action == ACTION_SEND && self.model_ref().mail_draft.queue.is_some() {
            return;
        }
        if let Err(error) = item_after_money(&self.lua, mail_id, action, ok) {
            super::report_error(&self.lua, error.to_string());
        }
        if ok {
            signal(&self.lua, "MAIL_SUCCESS");
        }
    }
}

fn item_after_money(lua: &Lua, mail_id: u32, action: u32, ok: bool) -> mlua::Result<()> {
    {
        let mut model = model_mut(lua);
        if model.mail_draft.looting != Some(mail_id) {
            return Ok(());
        }
        model.mail_draft.looting = None;
        let mailbox = mailbox_now(lua, &model);
        if action != ACTION_MONEY_TAKEN || !ok || !mailbox.open {
            return Ok(());
        }
        let mut rows = (1..=mailbox.count).filter_map(|index| row_now(lua, &model, index));
        let row = rows.find(|row| row.mail_id == mail_id);
        if row.is_none_or(|row| row.item_id == 0) {
            return Ok(());
        }
        model.mail_busy = true;
    }
    submit(
        lua,
        MailCall::Row {
            verb: MailRowVerb::TakeItem,
            mail_id,
            template_id: 0,
        },
    )
}

/// `SendMail` with more than one item, past 1.12's own refusals in their order.
fn send_all(lua: &Lua, target: Value, subject: &Value, body: &Value) -> mlua::Result<()> {
    let target = string_arg(lua, target, "Usage: SendMail(target, subject, body)")?;
    let text = |value: &Value| optional_string(lua, value).unwrap_or_default();
    let (subject, body) = (text(subject), text(body));
    let gone = {
        let model = model(lua);
        if model.mail_busy
            || !mailbox_now(lua, &model).open
            || model.mail_send_pending
            || target.is_empty()
            || subject.is_empty()
            || model.mail_stationery == 0
        {
            return Ok(());
        }
        (0..SLOTS)
            .find(|&slot| attached(&model, slot).is_some_and(|item| !holds(lua, &model, item)))
    };
    if let Some(slot) = gone {
        crate::script::calls::display_error(lua, "ERR_ITEM_NOT_FOUND")?;
        forget(&mut model_mut(lua), slot);
        signal(lua, "MAIL_SEND_INFO_UPDATE");
        return Ok(());
    }
    // Each refusal ends with the event the mail window enables its Send button on.
    let (cod, money, cost, purse) = {
        let model = model(lua);
        let money = model.mail_send_money;
        let cost = u64::from(money) + u64::from(POSTAGE) * count(&model) as u64;
        let purse = crate::script::stat_read::purse(lua, &model);
        (model.mail_send_cod, money, cost, purse)
    };
    if cod != 0 {
        error_line(
            lua,
            "ERR_MAIL_TOO_MANY_ATTACHMENTS",
            "A mail included too many attachments.",
        )?;
        signal(lua, "MAIL_FAILED");
        return Ok(());
    }
    if cost > purse {
        crate::script::calls::display_error(lua, "ERR_NOT_ENOUGH_MONEY")?;
        signal(lua, "MAIL_FAILED");
        return Ok(());
    }
    {
        let mut model = model_mut(lua);
        let (stationery, package) = (model.mail_stationery, model.mail_package);
        model.mail_draft.queue = Some(Queue {
            stage: Stage::Result,
            target,
            subject,
            body,
            stationery,
            package,
            money,
            slot: 0,
        });
    }
    send_next(lua)
}

/// `UseContainerItem` while the mail window shows: whether the click was the mail's.
fn attach_from_bag(
    lua: &Lua,
    (bag, slot): (i32, i32),
    pickup: &Function,
    button: &Function,
) -> mlua::Result<bool> {
    let (guid, free) = {
        let model = model(lua);
        let held = u32::try_from(slot)
            .ok()
            .and_then(|slot| crate::script::held::bag_slot(lua, &model, i64::from(bag), slot));
        // 1.12's own function only clears the cursor for an empty slot and a locked item.
        let guid = held.map_or(0, |held| held.guid);
        if guid == 0 || cursor::item_locked(&model, guid) {
            return Ok(false);
        }
        (
            guid,
            (0..SLOTS).find(|&slot| attached(&model, slot).is_none()),
        )
    };
    if busy(lua) {
        return Ok(true);
    }
    let Some(free) = free else {
        no_free_slot(lua)?;
        return Ok(true);
    };
    // Through the cursor, so the button's own refusals (bound, conjured, a bag with contents)
    // check the item and show their line.
    verb(lua, cursor::clear_cursor);
    pickup.call::<()>((bag, slot))?;
    click(lua, button, free)?;
    if attached_guid(&model(lua), free) != guid {
        verb(lua, |model| {
            cursor::clear_cursor(model);
            if cursor::item_locked(model, guid) {
                cursor::unlock_item(model, guid);
            }
        });
    }
    Ok(true)
}

fn install_draft(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    let button: Function = g.get("ClickSendMailItemButton")?;
    let stock = button.clone();
    g.set(
        "ClickSendMailItemButton",
        lua.create_function(move |lua, (index, clear): (Value, Value)| {
            if busy(lua) {
                return Ok(());
            }
            let slot = slot_arg(lua, index);
            if truthy(&clear) {
                let off = slot.and_then(|slot| forget(&mut model_mut(lua), slot));
                if let Some(item) = off {
                    verb(lua, |model| {
                        cursor::unlock_item(model, item.guid);
                        model.raise("MAIL_SEND_INFO_UPDATE", Vec::new());
                    });
                }
                return Ok(());
            }
            match slot {
                Some(slot) => click(lua, &stock, slot),
                None if matches!(model(lua).cursor, Some(CursorPayload::Item(_))) => {
                    no_free_slot(lua)
                }
                None => Ok(()),
            }
        })?,
    )?;
    let stock: Function = g.get("GetSendMailItem")?;
    g.set(
        "GetSendMailItem",
        lua.create_function(move |lua, index: Value| {
            let Some(slot) = slot_arg(lua, index) else {
                let none = [Value::Nil, Value::Nil, Value::Integer(0), Value::Integer(0)];
                return Ok(MultiValue::from_iter(none));
            };
            focus(&mut model_mut(lua), slot);
            stock.call::<MultiValue>(())
        })?,
    )?;
    g.set(
        "HasSendMailItem",
        lua.create_function(|lua, index: Value| {
            const USAGE: &str = "Usage: HasSendMailItem(sendMailIndex)";
            number_arg(lua, index.clone(), USAGE)?;
            let slot = slot_arg(lua, index);
            Ok(slot.is_some_and(|slot| attached(&model(lua), slot).is_some()))
        })?,
    )?;
    // The attached item is still the carried one, so its link has its enchant and its suffix.
    g.set(
        "GetSendMailItemLink",
        lua.create_function(|lua, index: Value| {
            let slot = slot_arg(lua, index);
            let model = model(lua);
            let item = slot.and_then(|slot| attached(&model, slot));
            let Some((link, id)) = item.and_then(|item| Some((item.link.as_ref()?, item.item_id)))
            else {
                return Ok(MultiValue::new());
            };
            Ok(MultiValue::from_iter([
                Value::String(lua.create_string(link)?),
                Value::Integer(i64::from(id)),
            ]))
        })?,
    )?;
    let stock: Function = g.get("GetSendMailPrice")?;
    g.set(
        "GetSendMailPrice",
        lua.create_function(move |lua, ()| {
            // 1.12 counts the postage of one mail.
            let price: f64 = stock.call(())?;
            let more = count(&model(lua)).saturating_sub(1);
            Ok(price + f64::from(POSTAGE) * more as f64)
        })?,
    )?;
    // 1.12 keeps the amount only while its slot holds an item.
    let stock: Function = g.get("SetSendMailCOD")?;
    g.set(
        "SetSendMailCOD",
        lua.create_function(move |lua, amount: Value| {
            let slot = first(&model(lua));
            if let Some(slot) = slot {
                focus(&mut model_mut(lua), slot);
            }
            stock.call::<()>(amount)
        })?,
    )?;
    g.set(
        "SetSendMailShowing",
        lua.create_function(|lua, showing: Value| {
            let Value::Boolean(showing) = showing else {
                return Err(mlua::Error::runtime("Usage: SetSendMailShowing(bool)"));
            };
            model_mut(lua).mail_draft.showing = showing;
            Ok(())
        })?,
    )?;
    let stock: Function = g.get("SendMail")?;
    g.set(
        "SendMail",
        lua.create_function(move |lua, (target, subject, body): (Value, Value, Value)| {
            if busy(lua) {
                return Ok(());
            }
            let (items, slot) = {
                let model = model(lua);
                (count(&model), first(&model))
            };
            if items > 1 {
                return send_all(lua, target, &subject, &body);
            }
            if let Some(slot) = slot {
                focus(&mut model_mut(lua), slot);
            }
            stock.call::<()>((target, subject, body))
        })?,
    )?;
    let stock: Function = g.get("UseContainerItem")?;
    let pickup: Function = g.get("PickupContainerItem")?;
    g.set(
        "UseContainerItem",
        lua.create_function(move |lua, args: MultiValue| {
            let place = {
                let model = model(lua);
                let number = |at: usize| {
                    let value = args.get(at).cloned().unwrap_or(Value::Nil);
                    is_number(lua, value).map(crate::script::binding_abi::ftol)
                };
                (model.mail_draft.showing && mailbox_now(lua, &model).open)
                    .then(|| Some((number(0)?, number(1)?)))
                    .flatten()
            };
            if let Some(place) = place {
                if attach_from_bag(lua, place, &pickup, &button)? {
                    return Ok(MultiValue::new());
                }
            }
            stock.call::<MultiValue>(args)
        })?,
    )?;
    let tooltip: Table = lua.named_registry_value(crate::script::tooltip::REG_TOOLTIP_METHODS)?;
    let stock: Function = tooltip.get("SetSendMailItem")?;
    tooltip.set(
        "SetSendMailItem",
        lua.create_function(move |lua, (this, index): (Table, Value)| {
            let Some(slot) = slot_arg(lua, index) else {
                return Ok(Value::Nil);
            };
            focus(&mut model_mut(lua), slot);
            stock.call::<Value>(this)
        })?,
    )
}

fn install_inbox(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    let take_item: Function = g.get("TakeInboxItem")?;
    let take_money: Function = g.get("TakeInboxMoney")?;
    // The item waits for the money's result: 1.12 deletes an emptied mail by which of the two
    // came last, so asked for together a letter would stay or go by the server's order.
    g.set(
        "AutoLootMailItem",
        lua.create_function(move |lua, index: Value| {
            let at = number_arg(lua, index.clone(), "Usage: AutoLootMailItem(index)")?;
            let row = {
                let model = model(lua);
                if model.mail_busy || !mailbox_now(lua, &model).open {
                    return Ok(());
                }
                usize::try_from(at)
                    .ok()
                    .and_then(|at| row_now(lua, &model, at))
            };
            let Some(row) = row else {
                return Ok(());
            };
            if row.money == 0 {
                return take_item.call::<()>(index);
            }
            take_money.call::<()>(index)?;
            model_mut(lua).mail_draft.looting = (row.item_id != 0).then_some(row.mail_id);
            Ok(())
        })?,
    )?;
    g.set(
        "HasInboxItem",
        lua.create_function(|lua, (index, attachment): (Value, Value)| {
            const USAGE: &str = "Usage: HasInboxItem(messageIndex, attachIndex)";
            let at = number_arg(lua, index, USAGE)?;
            let model = model(lua);
            // A mail has one attachment.
            let one =
                is_number(lua, attachment).is_none_or(|n| crate::script::binding_abi::ftol(n) == 1);
            let row = usize::try_from(at)
                .ok()
                .and_then(|at| row_now(lua, &model, at));
            Ok(one && row.is_some_and(|row| row.item_id != 0))
        })?,
    )?;
    let api = super::data_loads::namespace(lua, "C_Mail")?;
    api.set(
        "HasInboxMoney",
        lua.create_function(|lua, index: Value| {
            const USAGE: &str =
                "Usage: local inboxItemHasMoneyAttached = C_Mail.HasInboxMoney(inboxIndex)";
            let at = index_arg(lua, index, 1, USAGE)?;
            let model = model(lua);
            let row = (at as usize)
                .checked_add(1)
                .and_then(|at| row_now(lua, &model, at));
            Ok(row.is_some_and(|row| row.money != 0))
        })?,
    )?;
    api.set(
        "IsCommandPending",
        lua.create_function(|lua, ()| Ok(model(lua).mail_busy))?,
    )?;
    // CheckInbox's own tests: no request out, an open mailbox, and a minute since the last list.
    api.set(
        "CanCheckInbox",
        lua.create_function(|lua, ()| {
            let model = model(lua);
            let wait = model
                .mail_list_stamp
                .map_or(0.0, |until| (until - model.now).max(0.0));
            let allowed = wait == 0.0 && !model.mail_busy && mailbox_now(lua, &model).open;
            // Whole seconds, counted up.
            let seconds = if wait > 0.0 { wait.floor() + 1.0 } else { 0.0 };
            Ok((allowed, seconds))
        })?,
    )
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    install_draft(lua)?;
    install_inbox(lua)
}
