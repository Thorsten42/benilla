//! The packets behind ClassicAPI's mail of more than one item and its one-call inbox take
//! ([`benilla_ui::script`]'s `pfui_host::mail`): a mail result and the next-mail-time answer reach
//! the interface at their places on the mail lane, after 1.12's own handling of them.
//!
//! Follows ClassicAPI's `mail/Result.cpp` and `mail/Send.cpp`.

use benilla_protocol::messages::mail_error;
use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::UiScript;
use bevy::prelude::*;

use super::{MailEvent, MailLane};
use crate::net::NetHandlerApp;

/// What arrived.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Heard {
    Result { mail_id: u32, action: u32, ok: bool },
    NextMailTime,
}

/// After [`super::UiMailPlugin`], so 1.12's own items stand first on the lane.
pub(crate) fn register(app: &mut App) {
    app.net_handler(SessionEventKind::SendMailResult, receive)
        .net_handler(SessionEventKind::NextMailTime, receive);
}

fn receive(In(event): In<SessionEvent>, mut lane: ResMut<MailLane>) {
    let heard = match event {
        SessionEvent::SendMailResult {
            mail_id,
            action,
            error,
            ..
        } => Heard::Result {
            mail_id,
            action,
            ok: error == mail_error::OK,
        },
        SessionEvent::NextMailTime { .. } => Heard::NextMailTime,
        _ => return,
    };
    lane.push(MailEvent::Layer(heard));
}

pub(super) fn hear(script: &mut UiScript, heard: Heard) {
    match heard {
        Heard::Result {
            mail_id,
            action,
            ok,
        } => script.mail_answered(mail_id, action, ok),
        Heard::NextMailTime => script.mail_time_answered(),
    }
}
