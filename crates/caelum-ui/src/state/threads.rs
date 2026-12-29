// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Threads: the one being read, and the list of them.

use caelum_core::{AccountId, ConversationId, ThreadCommand, Timeline};
use gpui::Context;

use super::past::Past;
use super::{ChatEvent, ChatState};

/// A thread shown in place of the open conversation's timeline.
pub struct OpenThread {
    /// The Matrix event ID of the thread root.
    pub root: String,
    pub timeline: Timeline,
    /// Its messages from a day on, if those show instead.
    pub past: Option<Past>,
    /// Whether its replies notify the user, where the server keeps that.
    pub followed: Option<bool>,
}

#[derive(Default)]
pub struct ThreadList {
    pub entries: Vec<caelum_core::ThreadEntry>,
    pub loading: bool,
    pub more: bool,
    pub error: Option<String>,
}

impl ChatState {
    pub fn list_threads(&mut self, more: bool, cx: &mut Context<Self>) {
        if more
            && self
                .thread_list
                .as_ref()
                .is_none_or(|list| list.loading || !list.more)
        {
            return;
        }
        self.send_to_open(|conversation| ThreadCommand::ListThreads { conversation, more });
        let list = self.thread_list.get_or_insert_default();
        list.loading = true;
        list.error = None;
        cx.notify();
    }

    /// Shows the thread the message `root` starts (or would start) in
    /// place of the conversation's timeline.
    pub fn open_thread(&mut self, root: String, cx: &mut Context<Self>) {
        self.thread_list = None;
        if self.thread.as_ref().is_some_and(|t| t.root == root) {
            return;
        }
        let (Some(account_id), Some(conversation)) = (
            self.active_account.clone(),
            self.active_conversation.clone(),
        ) else {
            return;
        };
        let Some(account) = self.account(&account_id) else {
            return;
        };
        account.send(ThreadCommand::OpenThread {
            conversation: conversation.clone(),
            root: root.clone(),
        });
        // A thread's timeline starts out with what was cached.
        account.send(ThreadCommand::LoadOlderInThread(conversation.clone()));
        let mut timeline = Timeline::default();
        timeline.loading_older = true;
        if self.window_active {
            self.dismiss_notification(&account_id, &conversation, Some(root.clone()), cx);
        }
        self.thread = Some(OpenThread {
            root,
            timeline,
            past: None,
            followed: None,
        });
        self.marked_read = None;
        self.files.previews.clear();
        self.files.asked_pictures.clear();
        self.files.uncovered.clear();
        self.files.downloads.clear();
        self.files.uploads.clear();
        cx.emit(ChatEvent::TimelineChanged(
            account_id.clone(),
            conversation.clone(),
        ));
        self.request_previews(&account_id, &conversation);
        cx.notify();
    }

    /// Has the open thread, in this conversation, show the receipts of its
    /// messages, which come for those of the conversation.
    pub(super) fn show_receipts_in_thread(
        &mut self,
        account: &AccountId,
        conversation: &ConversationId,
    ) {
        let known = self
            .accounts
            .iter()
            .find(|a| a.id == *account)
            .and_then(|a| a.timelines.get(conversation));
        if let Some((thread, known)) = self.thread.as_mut().zip(known) {
            thread.timeline.copy_receipts(known);
        }
    }

    /// Back from the open thread to its conversation.
    pub fn close_thread(&mut self, cx: &mut Context<Self>) {
        let list_open = self.thread_list.take().is_some();
        let thread_open = self.thread.take().is_some();
        if !list_open && !thread_open {
            return;
        }
        let (Some(account_id), Some(conversation)) = (
            self.active_account.clone(),
            self.active_conversation.clone(),
        ) else {
            return;
        };
        if list_open {
            self.send_to_open(ThreadCommand::CloseThreadList);
        }
        if thread_open {
            self.send_to_open(ThreadCommand::CloseThread);
            self.marked_read = None;
            self.files.previews.clear();
            self.files.asked_pictures.clear();
            self.files.uncovered.clear();
            self.files.downloads.clear();
            self.files.uploads.clear();
            cx.emit(ChatEvent::TimelineChanged(
                account_id.clone(),
                conversation.clone(),
            ));
            self.request_previews(&account_id, &conversation);
        }
        self.mark_new_messages_read(&account_id, &conversation);
        if self.window_active {
            self.dismiss_notification(&account_id, &conversation, None, cx);
        }
        cx.notify();
    }

    /// Has the open thread's replies notify the user, or no longer.
    pub fn follow_thread(&self, follow: bool) {
        if let Some(root) = self.thread_root() {
            self.send_to_open(|conversation| ThreadCommand::FollowThread {
                conversation,
                root,
                follow,
            });
        }
    }

    /// Whether the open conversation has threads with unseen replies.
    pub fn has_unread_threads(&self) -> bool {
        self.active_account
            .as_ref()
            .and_then(|id| self.account(id))
            .zip(self.active_conversation.as_ref())
            .is_some_and(|(account, id)| {
                account.rooms.unread_threads.contains(id)
                    || account
                        .conversations
                        .get(id)
                        .is_some_and(|c| !c.thread_unread.is_empty())
            })
    }

    /// The open thread's first message, to send in it.
    pub(crate) fn thread_root(&self) -> Option<String> {
        self.thread.as_ref().map(|t| t.root.clone())
    }
}
