// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What a group conversation is called, the same everywhere in an app: a
//! room on Matrix, a group chat on XMPP.

use caelum_core::{Presence, Protocol};

use crate::i18n::t;

/// The words for group conversations on a network.
#[derive(Clone, Copy, Debug)]
pub struct Words {
    pub room: &'static str,
    pub rooms: &'static str,
    /// The same, starting a label.
    pub capital: &'static str,
}

pub fn words(protocol: Protocol) -> Words {
    match protocol {
        Protocol::Matrix => Words {
            room: "room",
            rooms: "rooms",
            capital: "Room",
        },
        Protocol::Xmpp => Words {
            room: "group chat",
            rooms: "group chats",
            capital: "Group chat",
        },
    }
}

/// Whether someone is there.
pub fn presence(presence: Presence) -> &'static str {
    match presence {
        Presence::Online => t("presence-online"),
        Presence::Away => t("presence-away"),
        Presence::Busy => t("presence-busy"),
        Presence::Offline => t("presence-offline"),
    }
}
