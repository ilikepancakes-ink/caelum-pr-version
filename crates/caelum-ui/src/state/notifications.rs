// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! System notifications, and what the user does from them.

use caelum_core::{
    AccountId, BackendCommand, ConversationCommand, ConversationId, Notification, NotifyLevel,
    PushEndpoint,
};
use gpui::Context;

use super::{ChatEvent, ChatState};

impl ChatState {
    /// Has the account's server push to `endpoint`, or stop with `None`.
    pub fn set_push(&self, account: &AccountId, endpoint: Option<PushEndpoint>) {
        if let Some(account) = self.account(account) {
            account.handle.send(BackendCommand::SetPush(endpoint));
        }
    }

    /// The user activated a notification: open its conversation.
    pub fn notification_opened(
        &mut self,
        account: AccountId,
        conversation: ConversationId,
        thread: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.account(&account).is_none() {
            return;
        }
        if self.active_account.as_ref() != Some(&account) {
            self.select_account(account.clone(), cx);
        }
        // That of a call names no thread.
        let thread = thread.filter(|t| caelum_core::called(t).is_none());
        self.opening.when_listed = Some((account, conversation, thread));
        self.opening.message = None;
        self.open_ready_conversation(cx);
    }

    /// The user pressed Mark as read on a notification: mark what it was
    /// about read, leaving the open conversation as it is.
    pub fn notification_mark_read(
        &mut self,
        account: AccountId,
        conversation: ConversationId,
        thread: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(handle) = self.account(&account) else {
            return;
        };
        handle.send(ConversationCommand::MarkNotificationRead {
            conversation: conversation.clone(),
            thread: thread.clone(),
        });
        self.dismiss_notification(&account, &conversation, thread, cx);
    }

    /// The user answered a notification from the notification itself.
    pub fn notification_reply(
        &mut self,
        account: AccountId,
        conversation: ConversationId,
        thread: Option<String>,
        body: String,
        cx: &mut Context<Self>,
    ) {
        let body = body.trim();
        if body.is_empty() {
            return;
        }
        let Some(handle) = self.account(&account) else {
            return;
        };
        handle.send(ConversationCommand::ReplyToNotification {
            conversation: conversation.clone(),
            thread: thread.clone(),
            body: body.to_owned(),
        });
        self.dismiss_notification(&account, &conversation, thread, cx);
    }

    /// Chooses what in the open conversation notifies the user.
    pub fn set_notify(&mut self, level: NotifyLevel) {
        self.send_to_open(|conversation| ConversationCommand::SetNotify {
            conversation,
            level,
        });
    }

    /// Shows a notification, unless its conversation is in front.
    pub(super) fn notify(
        &mut self,
        account: AccountId,
        notification: Notification,
        cx: &mut Context<Self>,
    ) {
        let in_front = self.window_active
            && self.active_account.as_ref() == Some(&account)
            && self.active_conversation.as_ref() == Some(&notification.conversation)
            && self.thread_list.is_none()
            && !self.shows_past()
            && self.thread_root() == notification.thread;
        if !in_front {
            self.show_notification(account, notification, cx);
        }
    }

    pub(super) fn show_notification(
        &mut self,
        account: AccountId,
        notification: Notification,
        cx: &mut Context<Self>,
    ) {
        self.notified.insert((
            account.clone(),
            notification.conversation.clone(),
            notification.thread.clone(),
        ));
        cx.emit(ChatEvent::Notify(account, notification));
    }

    pub(super) fn dismiss_notification(
        &mut self,
        account: &AccountId,
        conversation: &ConversationId,
        thread: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self
            .notified
            .remove(&(account.clone(), conversation.clone(), thread.clone()))
            // Android may still show an alert posted by the background
            // service before this UI session started.
            || cfg!(target_os = "android")
        {
            cx.emit(ChatEvent::DismissNotification(
                account.clone(),
                conversation.clone(),
                thread,
            ));
        }
    }

    pub fn take_notified(&mut self) -> Vec<(AccountId, ConversationId, Option<String>)> {
        self.notified.drain().collect()
    }
}
