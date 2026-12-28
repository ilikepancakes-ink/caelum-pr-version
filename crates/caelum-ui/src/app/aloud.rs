// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What a screen reader says for a message.

use caelum_core::{Message, MessageKind, MessageState};
use gpui::App;

use super::CaelumApp;
use crate::times::format_time;

impl CaelumApp {
    /// Who sent a message and when, and what it says, in one go: so the
    /// messages can be heard one after another. What is hidden stays so.
    pub(super) fn aloud(&self, message: &Message, cx: &App) -> String {
        let mut said = format!(
            "{}, {}",
            message.sender_name,
            format_time(message.timestamp_ms)
        );
        match &message.reply_to {
            Some(reply) if !reply.sender_name.is_empty() => {
                said.push_str(&format!(", in reply to {}", reply.sender_name))
            }
            _ => {}
        }
        let mut parts = Vec::new();
        let files = message.attachment.iter().chain(&message.more_files);
        parts.extend(files.map(|file| file.summary()));
        if let Some(poll) = &message.poll {
            parts.push(format!("Poll: {}", poll.question));
        } else if let Some(place) = message.place() {
            parts.push(match &place.description {
                Some(about) => format!("Location: {about}"),
                None => "Location".into(),
            });
        } else if message.kind == MessageKind::Undecryptable {
            parts.push("Couldn’t decrypt this message".into());
        } else {
            let rich = self.message_rich(message, cx);
            parts.push(match self.open.revealed.contains(&message.id) {
                true => rich.words(),
                false => rich.with_hidden_spoilers().words(),
            });
        }
        match message.state {
            MessageState::Failed => parts.push("Not sent".into()),
            MessageState::Sending => parts.push("Sending".into()),
            _ => {}
        }
        parts.retain(|part| !part.is_empty());
        format!("{said}: {}", parts.join(". "))
    }
}
