// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The messages of the open conversation or thread from a day on, in place of
//! its newest.

use caelum_core::{ConversationCommand, Message, Timeline};
use gpui::Context;

use super::{ChatEvent, ChatState, Place};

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
    /// The messages from a day on that show, in place of the newest: those of
    /// the open thread, or else of the conversation.
    pub fn shown_past(&self) -> Option<&Past> {
        match &self.thread {
            Some(thread) => thread.past.as_ref(),
            None => self.past.as_ref(),
        }
    }

    pub(super) fn shown_past_mut(&mut self) -> &mut Option<Past> {
        match &mut self.thread {
            Some(thread) => &mut thread.past,
            None => &mut self.past,
        }
    }

    /// Whether messages from a day on show, and so not the newest.
    pub fn shows_past(&self) -> bool {
        self.shown_past().is_some()
    }

    /// Shows the open conversation or thread from `from_ms` on.
    pub fn open_past(&mut self, from_ms: i64, cx: &mut Context<Self>) {
        let thread = self.thread_root();
        self.send_to_open(|conversation| ConversationCommand::OpenPast {
            conversation,
            thread,
            from_ms,
        });
        let mut timeline = Timeline::default();
        // The first of them are on their way.
        timeline.loading_older = true;
        *self.shown_past_mut() = Some(Past {
            from_ms,
            timeline,
            at_end: false,
            loading_newer: false,
        });
        self.changed_timeline(cx);
    }

    /// Back to the newest messages.
    pub fn close_past(&mut self, cx: &mut Context<Self>) {
        if self.shown_past_mut().take().is_none() {
            return;
        }
        let thread = self.thread_root();
        self.send_to_open(|conversation| ConversationCommand::ClosePast {
            conversation,
            thread,
        });
        self.changed_timeline(cx);
        if let (Some(account), Some(conversation)) = (
            self.active_account.clone(),
            self.active_conversation.clone(),
        ) {
            self.mark_new_messages_read(&account, &conversation);
            if self.window_active {
                self.dismiss_notification(&account, &conversation, self.thread_root(), cx);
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
        self.files.previews.clear();
        self.files.asked_pictures.clear();
        self.files.downloads.clear();
        self.request_previews(&account, &conversation);
        cx.emit(ChatEvent::TimelineChanged(account, conversation));
        cx.notify();
    }

    /// Loads what came after the messages that show from a day on.
    pub fn load_newer(&mut self, cx: &mut Context<Self>) {
        let Some(past) = self.shown_past_mut() else {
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
        let thread = self.thread_root();
        self.send_to_open(|conversation| ConversationCommand::LoadPast {
            conversation,
            thread,
            older,
        });
    }

    /// The messages from a day on of this conversation, or of a thread in it,
    /// if it is open.
    fn past_of(&mut self, place: &Place) -> Option<&mut Past> {
        let (account, conversation, thread) = place;
        if !self.is_open(account, conversation) {
            return None;
        }
        match (thread, &mut self.thread) {
            (None, _) => self.past.as_mut(),
            (Some(root), Some(open)) if open.root == *root => open.past.as_mut(),
            (Some(_), _) => None,
        }
    }

    /// As [`Self::past_of`], if they are from this time on.
    fn past_from(&mut self, place: &Place, from_ms: i64) -> Option<&mut Past> {
        self.past_of(place).filter(|past| past.from_ms == from_ms)
    }

    pub(super) fn past_reset(
        &mut self,
        place: Place,
        from_ms: i64,
        messages: Vec<Message>,
        cx: &mut Context<Self>,
    ) {
        let Some(past) = self.past_from(&place, from_ms) else {
            return;
        };
        let first = past.timeline.is_empty();
        if first {
            past.timeline.loading_older = false;
        }
        past.timeline.reset(messages);
        let shown = self.thread_root() == place.2;
        if first && shown {
            self.load_first_of_past(cx);
        }
        let (account, conversation, _) = place;
        self.request_previews(&account, &conversation);
        cx.emit(ChatEvent::TimelineChanged(account, conversation));
    }

    /// Loads on while there is nothing to show: what is there on that day may
    /// be changes that do not show.
    fn load_first_of_past(&mut self, cx: &mut Context<Self>) {
        let past = self.shown_past();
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
        place: &Place,
        from_ms: i64,
        reason: String,
        cx: &mut Context<Self>,
    ) {
        if self.past_from(place, from_ms).is_none() {
            return;
        }
        if self.thread_root() == place.2 {
            self.close_past(cx);
            self.set_notice(reason, cx);
        } else {
            // A thread opened over it meanwhile.
            self.past = None;
        }
    }

    pub(super) fn past_page(
        &mut self,
        place: Place,
        older: bool,
        end: bool,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let shown = self.thread_root() == place.2;
        let Some(past) = self.past_of(&place) else {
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
            None if shown => self.load_first_of_past(cx),
            None => {}
        }
        let (account, conversation, _) = place;
        cx.emit(ChatEvent::TimelineChanged(account, conversation));
    }
}
