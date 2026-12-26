//! `mail/`: twelve items on the mail the player writes, a mail for each, and the inbox functions.

use benilla_ui::script::{
    ContainerSlot, ContainerState, ItemTemplateView, MailCall, MailInboxRow, MailRowVerb,
    MailSendRequest, MailState, StationeryView, UiScript, UnitState,
};

const CLOTH: u32 = 2589;
/// `SMSG_SEND_MAIL_RESULT`'s actions.
const SENT: u32 = 0;
const MONEY_TAKEN: u32 = 1;

/// The item object in the backpack's `slot`.
fn guid(slot: u32) -> u64 {
    0x4000_0000_0000_0000 + u64::from(slot)
}

/// The backpack with an item in each of `slots`, the bound one in slot 16.
fn carry(script: &mut UiScript, slots: impl IntoIterator<Item = u32>) {
    let item = |slot| ContainerSlot {
        item_id: CLOTH,
        guid: guid(slot),
        count: slot,
        link: Some(format!("|cffffffff|Hitem:2589:0:0:0|h[Cloth {slot}]|h|r")),
        already_bound: slot == 16,
        ..Default::default()
    };
    script.set_container(
        0,
        Some(ContainerState {
            num_slots: 16,
            slots: slots.into_iter().map(|slot| (slot, item(slot))).collect(),
            ..Default::default()
        }),
    );
}

/// At a mailbox with a full backpack, a piece of paper and a purse, `Heard` keeping the mail
/// events and the red lines.
fn stage() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_money(10_000);
    // An inbox item is taken only while the player's own object is there.
    script.set_unit(
        "player",
        Some(UnitState {
            guid: 3,
            exists: true,
            ..Default::default()
        }),
    );
    script.set_mail(Some(MailState {
        open: true,
        ..Default::default()
    }));
    script.set_item_template(
        CLOTH,
        ItemTemplateView {
            name: "Linen Cloth".into(),
            quality: 1,
            ..Default::default()
        },
    );
    carry(&mut script, 1..=16);
    paper(&mut script);
    script
        .run(
            r#"
        Heard = {}
        local f = CreateFrame("Frame")
        for _, e in { "MAIL_SEND_INFO_UPDATE", "MAIL_FAILED", "MAIL_SUCCESS",
                "UI_ERROR_MESSAGE" } do
            f:RegisterEvent(e)
        end
        f:SetScript("OnEvent", function()
            table.insert(Heard, event == "UI_ERROR_MESSAGE" and arg1 or event)
        end)
        "#,
        )
        .unwrap();
    script
}

/// The default paper is chosen, as the stock window does after each reset.
fn paper(script: &mut UiScript) {
    script.set_mail_stationeries(vec![StationeryView {
        id: 41,
        name: "Default Stationery".into(),
        icon: "Interface\\Icons\\INV_Letter_15".into(),
        cost: Some(0),
        texture: "STATIONERYTEST".into(),
    }]);
    script.run("SelectStationery(1)").unwrap();
}

/// The items of the backpack's `slots` on the mail, each through the cursor.
fn attach(script: &mut UiScript, slots: std::ops::RangeInclusive<u32>) {
    for slot in slots {
        script
            .run(&format!(
                "PickupContainerItem(0, {slot}) ClickSendMailItemButton({slot})"
            ))
            .unwrap();
    }
}

fn heard(script: &UiScript) -> Vec<String> {
    script.eval("local h = Heard Heard = {} return h").unwrap()
}

fn sends(script: &mut UiScript) -> Vec<MailSendRequest> {
    script
        .take_mail_calls()
        .into_iter()
        .filter_map(|call| match call {
            MailCall::Send(request) => Some(request),
            _ => None,
        })
        .collect()
}

/// The one mail that went out: its item and its money.
fn sent(script: &mut UiScript) -> (u64, u32) {
    let requests = sends(script);
    let [request] = requests.as_slice() else {
        panic!("one mail, not {requests:?}");
    };
    assert_eq!((request.target.as_str(), request.cod), ("Alt", 0));
    assert_eq!(
        (request.subject.as_str(), request.body.as_str()),
        ("Stuff", "Here")
    );
    (request.item_guid, request.money)
}

/// Twelve slots, each with its item's name, count and link, and thirty copper for each mail.
#[test]
fn twelve_items_go_on_a_mail() {
    let mut script = stage();
    script
        .run(
            r#"
        assert(GetSendMailPrice() == 30)
        assert(HasSendMailItem(1) == false and GetSendMailItem(1) == nil)
        assert(select('#', GetSendMailItemLink(1)) == 0)
        "#,
        )
        .unwrap();
    attach(&mut script, 1..=12);
    script
        .run(
            r#"
        for i = 1, 12 do
            assert(HasSendMailItem(i) == true, i)
            local name, _, count = GetSendMailItem(i)
            assert(name == "Cloth " .. i and count == i, i)
            local link, id = GetSendMailItemLink(i)
            assert(string.find(link, "%[Cloth " .. i .. "%]") and id == 2589, link)
        end
        assert(GetSendMailPrice() == 360, GetSendMailPrice())
        -- 1.12's own functions take no slot: the first one.
        local _, _, count = GetSendMailItem()
        assert(count == 1)
        assert(not CursorHasItem())
        -- No such slot.
        for _, i in { 0, 13, -1 } do
            assert(HasSendMailItem(i) == false, i)
            local name, texture, count, quality = GetSendMailItem(i)
            assert(name == nil and texture == nil and count == 0 and quality == 0, i)
        end
        local ok, err = pcall(HasSendMailItem)
        assert(not ok and string.find(err, "Usage: HasSendMailItem%(sendMailIndex%)"), err)
        "#,
        )
        .unwrap();
    assert!((1..=12).all(|slot| script.item_locked(guid(slot))));
    heard(&script);
    // An item for a thirteenth slot stays on the cursor.
    script
        .run("PickupContainerItem(0, 13) ClickSendMailItemButton(13)")
        .unwrap();
    assert_eq!(
        heard(&script),
        ["You cannot attach more than 12 items to mail."]
    );
    assert!(script.eval::<bool>("return CursorHasItem()").unwrap());
}

/// A click swaps the held item with the slot's, a click with `clear` empties the slot, and an item
/// has one slot.
#[test]
fn a_click_swaps_and_clears_a_slot() {
    let mut script = stage();
    attach(&mut script, 1..=2);
    heard(&script);
    script
        .run("PickupContainerItem(0, 5) ClickSendMailItemButton(2)")
        .unwrap();
    let count = "local _, _, count = GetSendMailItem(2) return count";
    assert_eq!(script.eval::<i64>(count).unwrap(), 5);
    assert_eq!(
        script.cursor_item().map(|item| item.guid),
        Some(guid(2)),
        "the slot's item is held"
    );
    assert_eq!(heard(&script), ["MAIL_SEND_INFO_UPDATE"]);
    // The held one goes on slot 7, and the first slot is emptied without the cursor.
    script
        .run("ClickSendMailItemButton(7) ClickSendMailItemButton(1, true)")
        .unwrap();
    assert!(!script.item_locked(guid(1)));
    assert!(!script.eval::<bool>("return CursorHasItem()").unwrap());
    let slots =
        "local s = '' for i = 1, 12 do if HasSendMailItem(i) then s = s .. i .. ' ' end end \
        return s";
    assert_eq!(script.eval::<String>(slots).unwrap(), "2 7 ");
    // A script unlocks an attached item and picks it up again: it leaves the slot it had.
    script.unlock_item(guid(2));
    script
        .run("PickupContainerItem(0, 2) ClickSendMailItemButton(3)")
        .unwrap();
    assert_eq!(script.eval::<String>(slots).unwrap(), "2 3 ");
}

/// While the window shows, a bag click attaches its item; a refused one stays free.
#[test]
fn a_bag_click_attaches_while_the_mail_shows() {
    let mut script = stage();
    script
        .run("SetSendMailShowing(true) UseContainerItem(0, 4) UseContainerItem(0, 9)")
        .unwrap();
    script
        .run(
            r#"
        local _, _, first = GetSendMailItem(1)
        local _, _, second = GetSendMailItem(2)
        assert(first == 4 and second == 9)
        assert(not CursorHasItem())
        "#,
        )
        .unwrap();
    // Bound: the button's own line, nothing attached and nothing locked.
    script.take_ui_errors();
    script.run("UseContainerItem(0, 16)").unwrap();
    assert_eq!(script.take_ui_errors(), ["ERR_MAIL_BOUND_ITEM"]);
    assert!(!script.item_locked(guid(16)));
    assert!(!script.eval::<bool>("return HasSendMailItem(3)").unwrap());
    // Twelve are on: the next click says so.
    script
        .run("for i = 1, 12 do if i ~= 4 and i ~= 9 then UseContainerItem(0, i) end end")
        .unwrap();
    heard(&script);
    script.run("UseContainerItem(0, 13)").unwrap();
    assert_eq!(
        heard(&script),
        ["You cannot attach more than 12 items to mail."]
    );
    script
        .run(
            r#"
        local ok, err = pcall(SetSendMailShowing, 1)
        assert(not ok and string.find(err, "Usage: SetSendMailShowing%(bool%)"), err)
        "#,
        )
        .unwrap();
}

/// A mail for each item, the next once the last one's item is gone; the last has the money, and
/// then the draft is reset.
#[test]
fn a_mail_goes_out_for_each_item() {
    let mut script = stage();
    attach(&mut script, 1..=3);
    script
        .run("SetSendMailMoney(500) SendMail('Alt', 'Stuff', 'Here')")
        .unwrap();
    assert_eq!(sent(&mut script), (guid(1), 0));
    heard(&script);
    // One at a time, and no change to the draft meanwhile.
    script
        .run("SendMail('Alt', 'Stuff', 'Here') ClickSendMailItemButton(2, true)")
        .unwrap();
    assert!(sends(&mut script).is_empty());
    assert!(!script.step_mail_queue(), "no result yet");

    // A yes with the item gone sends the second mail.
    assert!(script.mail_queue_takes(true));
    script.mail_answered(0, SENT, true);
    assert!(
        heard(&script).is_empty(),
        "the queue's own mail says nothing"
    );
    carry(&mut script, 2..=16);
    assert!(!script.step_mail_queue());
    assert_eq!(sent(&mut script), (guid(2), 0));
    assert_eq!(heard(&script), ["MAIL_SEND_INFO_UPDATE"]);

    // A yes whose item is still there is asked after once, and the item leaves meanwhile.
    assert!(script.mail_queue_takes(true));
    assert!(
        script.step_mail_queue(),
        "the next-mail-time query goes out"
    );
    assert!(!script.step_mail_queue(), "once");
    carry(&mut script, 3..=16);
    script.mail_time_answered();
    assert!(!script.step_mail_queue());
    assert_eq!(sent(&mut script), (guid(3), 500));

    script.take_ui_errors();
    heard(&script);
    assert!(script.mail_queue_takes(true));
    carry(&mut script, 4..=16);
    assert!(!script.step_mail_queue());
    assert_eq!(script.take_ui_errors(), ["ERR_MAIL_SENT"]);
    assert_eq!(heard(&script), ["MAIL_FAILED", "MAIL_SUCCESS"]);
    assert!(sends(&mut script).is_empty());
    assert_eq!(
        script
            .eval::<(bool, i64)>("return HasSendMailItem(1), GetSendMailPrice()")
            .unwrap(),
        (false, 30),
        "an empty draft"
    );
    assert!(!script
        .eval::<bool>("return C_Mail.IsCommandPending()")
        .unwrap());
}

/// A mail the server refuses, or says yes to and keeps, ends the sending; what is left stays on
/// the draft.
#[test]
fn a_mail_that_fails_ends_the_sending() {
    let mut script = stage();
    attach(&mut script, 1..=3);
    script.run("SendMail('Alt', 'Stuff', 'Here')").unwrap();
    assert!(script.mail_queue_takes(true));
    carry(&mut script, 2..=16);
    script.step_mail_queue();
    sends(&mut script);
    assert!(!script.mail_queue_takes(false), "a no is 1.12's to handle");
    assert!(!script.step_mail_queue());
    assert!(sends(&mut script).is_empty());
    let left = "return HasSendMailItem(1), HasSendMailItem(2), HasSendMailItem(3)";
    assert_eq!(
        script.eval::<(bool, bool, bool)>(left).unwrap(),
        (false, true, true)
    );

    // 1.12's handling of the no lifts its two locks.
    script.mail_request_resolved();
    script.mail_send_resolved();
    script.run("SendMail('Alt', 'Stuff', 'Here')").unwrap();
    assert_eq!(sent(&mut script), (guid(2), 0));
    assert!(script.mail_queue_takes(true));
    assert!(script.step_mail_queue());
    script.mail_time_answered();
    heard(&script);
    script.take_ui_errors();
    assert!(!script.step_mail_queue());
    assert_eq!(script.take_ui_errors(), ["ERR_MAIL_DATABASE_ERROR"]);
    assert_eq!(heard(&script), ["MAIL_FAILED"]);
    assert!(script.eval::<bool>("return HasSendMailItem(2)").unwrap());
    assert!(!script
        .eval::<bool>("return C_Mail.IsCommandPending()")
        .unwrap());
}

/// `SendMail`'s refusals with more than one item: money asked for it, a purse too light for each
/// mail's postage, and an item that is gone.
#[test]
fn a_mail_of_several_items_is_refused_before_it_goes() {
    let mut script = stage();
    attach(&mut script, 1..=3);
    heard(&script);
    script
        .run("SetSendMailCOD(50) SendMail('Alt', 'Stuff', 'Here')")
        .unwrap();
    assert_eq!(
        heard(&script),
        ["A mail included too many attachments.", "MAIL_FAILED"]
    );
    script.run("SetSendMailCOD(0)").unwrap();
    script.set_money(89);
    script.take_ui_errors();
    script.run("SendMail('Alt', 'Stuff', 'Here')").unwrap();
    assert_eq!(script.take_ui_errors(), ["ERR_NOT_ENOUGH_MONEY"]);
    assert_eq!(heard(&script), ["MAIL_FAILED"]);
    script.set_money(90);
    carry(&mut script, [1, 3]);
    script.run("SendMail('Alt', 'Stuff', 'Here')").unwrap();
    assert_eq!(script.take_ui_errors(), ["ERR_ITEM_NOT_FOUND"]);
    assert_eq!(heard(&script), ["MAIL_SEND_INFO_UPDATE"]);
    assert!(sends(&mut script).is_empty());
    // The other two go.
    script.run("SendMail('Alt', 'Stuff', 'Here')").unwrap();
    assert_eq!(sent(&mut script), (guid(1), 0));
}

/// One item is 1.12's own mail, from whichever slot has it, with its price asked for.
#[test]
fn a_single_item_is_the_stock_mail() {
    let mut script = stage();
    script
        .run("PickupContainerItem(0, 6) ClickSendMailItemButton(9) SetSendMailCOD(75)")
        .unwrap();
    script.run("SendMail('Alt', 'Stuff', 'Here')").unwrap();
    let requests = sends(&mut script);
    assert_eq!(requests.len(), 1);
    assert_eq!((requests[0].item_guid, requests[0].cod), (guid(6), 75));
    assert!(!script.mail_queue_takes(true), "the base hears its result");
    // The mailbox closes: every slot is free.
    script
        .run("PickupContainerItem(0, 7) ClickSendMailItemButton(2)")
        .unwrap();
    script.reset_compose_tab_silently();
    assert!(!script.item_locked(guid(6)) && !script.item_locked(guid(7)));
    assert!(!script
        .eval::<bool>("return HasSendMailItem(2) or HasSendMailItem(9)")
        .unwrap());
}

fn letter(mail_id: u32, money: u32, item_id: u32) -> MailInboxRow {
    MailInboxRow {
        mail_id,
        subject: "Stuff".into(),
        days_left: 29.0,
        money,
        item_id,
        item_count: u32::from(item_id != 0),
        ..Default::default()
    }
}

fn inbox(script: &mut UiScript, rows: Vec<MailInboxRow>) {
    script.set_mail(Some(MailState {
        inbox: rows,
        open: true,
    }));
}

/// The requests about the inbox, as their verb and mail.
fn asked(script: &mut UiScript) -> Vec<(MailRowVerb, u32)> {
    let calls = script.take_mail_calls().into_iter();
    calls
        .filter_map(|call| match call {
            MailCall::Row { verb, mail_id, .. } => Some((verb, mail_id)),
            _ => None,
        })
        .collect()
}

/// `AutoLootMailItem` takes the money, and the item once the server has said yes to it.
#[test]
fn a_mail_is_emptied_with_one_call() {
    let mut script = stage();
    inbox(
        &mut script,
        vec![
            letter(21, 300, CLOTH),
            letter(22, 0, CLOTH),
            letter(23, 5, 0),
        ],
    );
    script
        .run("AutoLootMailItem(1) AutoLootMailItem(2)")
        .unwrap();
    assert_eq!(
        asked(&mut script),
        [(MailRowVerb::TakeMoney, 21)],
        "one request at a time"
    );
    script.mail_request_resolved();
    inbox(
        &mut script,
        vec![letter(21, 0, CLOTH), letter(22, 0, CLOTH), letter(23, 5, 0)],
    );
    heard(&script);
    script.mail_answered(21, MONEY_TAKEN, true);
    assert_eq!(asked(&mut script), [(MailRowVerb::TakeItem, 21)]);
    assert_eq!(heard(&script), ["MAIL_SUCCESS"]);
    script.mail_request_resolved();
    // An item alone, then money alone, whose answer takes nothing more.
    script.run("AutoLootMailItem(2)").unwrap();
    assert_eq!(asked(&mut script), [(MailRowVerb::TakeItem, 22)]);
    script.mail_request_resolved();
    script.run("AutoLootMailItem(3)").unwrap();
    assert_eq!(asked(&mut script), [(MailRowVerb::TakeMoney, 23)]);
    script.mail_request_resolved();
    script.mail_answered(23, MONEY_TAKEN, true);
    assert!(asked(&mut script).is_empty());
    // A no leaves the item.
    inbox(&mut script, vec![letter(24, 300, CLOTH)]);
    script.run("AutoLootMailItem(1)").unwrap();
    asked(&mut script);
    script.mail_request_resolved();
    heard(&script);
    script.mail_answered(24, MONEY_TAKEN, false);
    assert!(asked(&mut script).is_empty() && heard(&script).is_empty());
}

#[test]
fn the_inbox_functions_read_a_mails_contents_and_the_request() {
    let mut script = stage();
    inbox(&mut script, vec![letter(21, 300, CLOTH), letter(22, 0, 0)]);
    script
        .run(
            r#"
        assert(HasInboxItem(1) == true and HasInboxItem(1, 1) == true)
        assert(HasInboxItem(1, 2) == false and HasInboxItem(2) == false)
        assert(HasInboxItem(3) == false)
        assert(C_Mail.HasInboxMoney(1) == true and C_Mail.HasInboxMoney(2) == false)
        assert(C_Mail.HasInboxMoney(9) == false)
        assert(C_Mail.IsCommandPending() == false)
        local allowed, seconds = C_Mail.CanCheckInbox()
        assert(allowed == true and seconds == 0)
        CheckInbox()
        assert(C_Mail.IsCommandPending() == true)
        "#,
        )
        .unwrap();
    script.mail_request_resolved();
    script.tick(10.5);
    script
        .run(
            r#"
        -- A minute between two lists.
        local allowed, seconds = C_Mail.CanCheckInbox()
        assert(allowed == false and seconds == 50, seconds)
        "#,
        )
        .unwrap();
    script.tick(50.0);
    script
        .run(
            r#"
        local allowed, seconds = C_Mail.CanCheckInbox()
        assert(allowed == true and seconds == 0, seconds)
        for _, bad in {
            { AutoLootMailItem, "Usage: AutoLootMailItem%(index%)" },
            { HasInboxItem, "Usage: HasInboxItem%(messageIndex, attachIndex%)" },
            { C_Mail.HasInboxMoney, "C_Mail.HasInboxMoney%(inboxIndex%)" },
        } do
            local ok, err = pcall(bad[1])
            assert(not ok and string.find(err, bad[2]), err)
        end
        "#,
        )
        .unwrap();
}
