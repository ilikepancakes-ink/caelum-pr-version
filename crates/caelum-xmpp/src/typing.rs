// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Who is typing (chat states, XEP-0085).

use std::collections::HashMap;
use std::time::Duration;

use anyhow::Result;
use caelum_core::{ConversationId, TimelineEvent};
use tokio_xmpp::jid::{BareJid, Jid};
use tokio_xmpp::parsers::chatstates::ChatState;
use tokio_xmpp::parsers::message::Message as XmppMessage;
use web_time::Instant;

use crate::{Session, hint};

/// Who is typing.
#[derive(Default)]
pub(crate) struct TypingSession {
    /// The others in each conversation, and since when.
    pub theirs: HashMap<BareJid, Vec<(String, Instant)>>,
    /// The chat state last sent to each conversation.
    pub sent: HashMap<BareJid, ChatState>,
}

/// A "composing" chat state older than this is treated as stale: senders
/// switch to "paused" after 30 s (XEP-0085 §5.2), unless they went away.
pub(crate) const TYPING_EXPIRY: Duration = Duration::from_secs(40);

impl Session {
    /// Records whether `name` is typing in `conversation`, and tells the UI
    /// if that changed.
    pub(crate) fn set_typing(&mut self, conversation: &BareJid, name: String, typing: bool) {
        let list = self.typing.theirs.entry(conversation.clone()).or_default();
        let was = list.iter().any(|(n, _)| *n == name);
        list.retain(|(n, _)| *n != name);
        if typing {
            list.push((name, Instant::now()));
        }
        if was != typing {
            self.send_typing(conversation);
        }
    }

    pub(crate) fn send_typing(&self, conversation: &BareJid) {
        let users = self
            .typing
            .theirs
            .get(conversation)
            .map(|list| list.iter().map(|(name, _)| name.clone()).collect())
            .unwrap_or_default();
        self.ctx.events.send(TimelineEvent::Typing {
            conversation: ConversationId(conversation.to_string()),
            users,
        });
    }

    /// Forgets "composing" states the sender never ended.
    pub(crate) fn expire_typing(&mut self) {
        let mut changed = Vec::new();
        for (jid, list) in &mut self.typing.theirs {
            let before = list.len();
            list.retain(|(_, since)| since.elapsed() < TYPING_EXPIRY);
            if list.len() != before {
                changed.push(jid.clone());
            }
        }
        for jid in changed {
            self.send_typing(&jid);
        }
    }

    /// Sends "composing" or "paused" (XEP-0085) when it changes. Contacts
    /// that cannot see our presence and rooms not joined get nothing, and
    /// "paused" only follows "composing".
    pub(crate) async fn set_own_typing(&mut self, to: BareJid, typing: bool) -> Result<()> {
        if !self.online {
            return Ok(());
        }
        let group = match self.rooms.get(&to) {
            Some(room) if room.joined => true,
            Some(_) => return Ok(()),
            None if self.shares_presence(&to) => false,
            None => return Ok(()),
        };
        let previous = self.typing.sent.get(&to).cloned();
        let state = if typing {
            ChatState::Composing
        } else if previous == Some(ChatState::Composing) {
            ChatState::Paused
        } else {
            return Ok(());
        };
        if previous.as_ref() == Some(&state) {
            return Ok(());
        }
        self.typing.sent.insert(to.clone(), state.clone());
        let stanza = if group {
            XmppMessage::groupchat(Some(Jid::from(to)))
        } else {
            XmppMessage::chat(Some(self.address(&to)))
        };
        let stanza = stanza.with_payloads(vec![state.into(), hint("no-store")]);
        self.send(stanza.into()).await
    }
}
