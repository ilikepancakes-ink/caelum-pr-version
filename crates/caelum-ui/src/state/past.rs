// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The open conversation's messages from a day on, in place of its newest.

use caelum_core::{AccountId, ConversationCommand, ConversationId, Message, Timeline};
use gpui::Context;

use super::{ChatEvent, ChatState};

/// The messages that show from a day on.
pub struct Past {
    /// When the day starts.
    pub from_ms: i64,
    pub timeline: Timeline,
    /// They go up to the newest there were when they loaded.
    pub at_end: bool,
    loading_newer: bool,
}

impl ChatState {
    /// Whether messages from a day on show, and so not the newest.
    pub fn shows_past(&self) -> bool {
        self.past.is_some() && self.thread.is_none()
    }

    /// Shows the open conversation from `from_ms` on.
    pub fn open_past(&mut self, from_ms: i64, cx: &mut Context<Self>) {
        self.send_to_open(|conversation| ConversationCommand::OpenPast {
            conversation,
            from_ms,
        });
        let mut timeline = Timeline::default();
        // The first of them are on their way.
        timeline.loading_older = true;
        self.past = Some(Past {
            from_ms,
            timeline,
            at_end: false,
            loading_newer: false,
        });
        self.changed_timeline(cx);
    }

    /// Back to the newest messages.
    pub fn close_past(&mut self, cx: &mut Context<Self>) {
        if self.past.take().is_none() {
            return;
        }
        self.send_to_open(ConversationCommand::ClosePast);
        self.changed_timeline(cx);
        if let (Some(account), Some(conversation)) = (
            self.active_account.clone(),
            self.active_conversation.clone(),
        ) {
            self.mark_new_messages_read(&account, &conversation);
            if self.window_active {
                self.dismiss_notification(&account, &conversation, None, cx);
            }
        }
    }

    /// Another timeline of the open conversation shows.
    fn changed_timeline(&mut self, cx: &mut Context<Self>) {
        let (Some(account), Some(conversation)) = (
            self.active_account.clone(),
            self.active_conversation.clone(),
        ) else {
            return;
        };
        self.marked_read = None;
        self.previews.clear();
        self.asked_pictures.clear();
        self.downloads.clear();
        self.request_previews(&account, &conversation);
        cx.emit(ChatEvent::TimelineChanged(account, conversation));
        cx.notify();
    }

    /// Loads what came after the messages that show from a day on.
    pub fn load_newer(&mut self, cx: &mut Context<Self>) {
        let Some(past) = self.past.as_mut().filter(|_| self.thread.is_none()) else {
            return;
        };
        // Until the first of them are there, those are on their way.
        if past.at_end || past.loading_newer || past.timeline.loading_older {
            return;
        }
        past.loading_newer = true;
        self.load_past(false);
        cx.notify();
    }

    pub(super) fn load_past(&self, older: bool) {
        self.send_to_open(|conversation| ConversationCommand::LoadPast {
            conversation,
            older,
        });
    }

    /// The messages from a day on, if those of this conversation show.
    fn past_of(&mut self, account: &AccountId, conversation: &ConversationId) -> Option<&mut Past> {
        let open = self.is_open(account, conversation);
        self.past.as_mut().filter(|_| open)
    }

    /// As [`Self::past_of`], if they are from this time on.
    fn past_from(
        &mut self,
        account: &AccountId,
        conversation: &ConversationId,
        from_ms: i64,
    ) -> Option<&mut Past> {
        self.past_of(account, conversation)
            .filter(|past| past.from_ms == from_ms)
    }

    pub(super) fn past_reset(
        &mut self,
        account: AccountId,
        conversation: ConversationId,
        from_ms: i64,
        messages: Vec<Message>,
        cx: &mut Context<Self>,
    ) {
        let Some(past) = self.past_from(&account, &conversation, from_ms) else {
            return;
        };
        let first = past.timeline.is_empty();
        if first {
            past.timeline.loading_older = false;
        }
        past.timeline.reset(messages);
        if first {
            self.load_first_of_past(cx);
        }
        self.request_previews(&account, &conversation);
        cx.emit(ChatEvent::TimelineChanged(account, conversation));
    }

    /// Loads on while there is nothing to show: what is there on that day may
    /// be changes that do not show.
    fn load_first_of_past(&mut self, cx: &mut Context<Self>) {
        let past = self.past.as_ref();
        let Some(past) = past.filter(|past| past.timeline.is_empty()) else {
            return;
        };
        match past.at_end {
            false => self.load_newer(cx),
            true => self.load_older(cx),
        }
    }

    /// There is nothing to show from that day on.
    pub(super) fn past_failed(
        &mut self,
        account: &AccountId,
        conversation: &ConversationId,
        from_ms: i64,
        reason: String,
        cx: &mut Context<Self>,
    ) {
        if self.past_from(account, conversation, from_ms).is_some() {
            self.close_past(cx);
            self.set_notice(reason, cx);
        }
    }

    pub(super) fn past_page(
        &mut self,
        account: AccountId,
        conversation: ConversationId,
        older: bool,
        end: bool,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(past) = self.past_of(&account, &conversation) else {
            return;
        };
        if older {
            past.timeline.loading_older = false;
            past.timeline.at_start |= end;
        } else {
            past.loading_newer = false;
            past.at_end |= end;
        }
        match error {
            Some(_) => self.error = error,
            None => self.load_first_of_past(cx),
        }
        cx.emit(ChatEvent::TimelineChanged(account, conversation));
    }
}
