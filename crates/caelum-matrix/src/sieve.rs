// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What of a room's messages the user gets to see.

use caelum_core::Message;
use matrix_sdk::Room;
use matrix_sdk::ruma::UserId;
use tokio::sync::watch;

use crate::retention::Retention;
use crate::strangers::Allowed;

/// Whether a room is a chat with someone, in which nobody is left out: the
/// user chose to have it.
pub(crate) fn is_chat(room: &Room) -> bool {
    room.direct_targets_length() > 0
}

/// Leaves out the messages of a room that have expired, and those of people
/// whom a list the user follows bans.
#[derive(Clone)]
pub(crate) struct Sieve {
    retention: watch::Receiver<Retention>,
    allowed: watch::Receiver<Allowed>,
    chat: bool,
}

impl Sieve {
    pub(crate) fn new(
        room: &Room,
        retention: &watch::Receiver<Retention>,
        allowed: &watch::Receiver<Allowed>,
    ) -> Self {
        Self {
            retention: retention.clone(),
            allowed: allowed.clone(),
            chat: is_chat(room),
        }
    }

    pub(crate) fn keep(&self, messages: &mut Vec<Message>) {
        self.retention.borrow().keep_current(messages);
        messages.retain(|message| message.own || !self.shuns(&message.sender_id));
    }

    /// Whether what someone does here is left out.
    pub(crate) fn shuns(&self, user: &str) -> bool {
        !self.chat && <&UserId>::try_from(user).is_ok_and(|user| self.allowed.borrow().shuns(user))
    }

    /// Waits until others may be left out, or `None` once nothing changes any
    /// more.
    pub(crate) async fn changed(&mut self) -> Option<()> {
        tokio::select! {
            Ok(()) = self.retention.changed() => Some(()),
            Ok(()) = self.allowed.changed() => Some(()),
            else => None,
        }
    }
}
