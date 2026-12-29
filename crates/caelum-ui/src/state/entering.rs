// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Getting into conversations, and out of them.

use caelum_core::{
    AccountCommand, AccountId, ConversationCommand, ConversationId, InviteFilter, RoomCommand,
};
use gpui::Context;

use super::ChatState;

/// What the user asked to open that is not there yet.
#[derive(Default)]
pub(super) struct Opening {
    /// A conversation the backend reported ready, which opens once it is
    /// listed.
    pub when_listed: Option<(AccountId, ConversationId, Option<String>)>,
    /// The message to look for in it then.
    pub message: Option<String>,
    /// The message to look for in the room being joined.
    pub after_joining: Option<String>,
}

impl ChatState {
    pub fn join(&mut self, target: String) {
        self.join_at(target, Vec::new(), None, None);
    }

    /// Joins the open room, which the user only reads until then.
    pub fn join_visited(&mut self, reason: Option<String>) {
        if let Some(room) = self.active_conversation.clone().filter(|_| self.visits()) {
            self.join_at(room.0, Vec::new(), None, reason);
        }
    }

    pub(super) fn join_at(
        &mut self,
        target: String,
        via: Vec<String>,
        message: Option<String>,
        reason: Option<String>,
    ) {
        self.opening.after_joining = message;
        self.send_active(RoomCommand::Join {
            target,
            via,
            reason,
        });
    }

    /// Whether the open conversation is a room the user reads without being
    /// in it.
    pub fn visits(&self) -> bool {
        let open = self.active().zip(self.active_conversation.as_ref());
        open.and_then(|(account, id)| account.conversations.get(id))
            .is_some_and(|c| c.visit.is_some())
    }

    /// Looks for the message a link is to; [`ChatEvent::MessageFound`]
    /// answers.
    pub fn find_message(&self, conversation: ConversationId, message: String) {
        self.send_active(ConversationCommand::FindMessage {
            conversation,
            message,
        });
    }

    /// Adds a contact (XMPP) or starts a direct chat (Matrix) on the
    /// active account. The backend reports the conversation ready.
    pub fn add_contact(&mut self, address: String) {
        if let Some(account) = self.active() {
            account.send(AccountCommand::AddContact(address));
        }
    }

    /// Joins or declines the open conversation's invitation.
    pub fn answer_invite(&mut self, accept: bool) {
        let Some(conversation) = self.active_conversation.clone() else {
            return;
        };
        if let Some(account) = self.active() {
            account.send(ConversationCommand::AnswerInvite {
                conversation,
                accept,
            });
        }
    }

    /// Declines the open conversation's invitation, and takes no more from a
    /// person or a server.
    pub fn refuse_invites(&mut self, from: String) {
        self.answer_invite(false);
        if let Some(account) = self.active() {
            account.send(AccountCommand::FilterInvites {
                from,
                filter: Some(InviteFilter::Block),
            });
        }
    }

    /// Leaves the open group conversation, and tells the others the reason.
    pub fn leave_conversation(&mut self, reason: Option<String>) {
        let Some(conversation) = self.active_conversation.clone() else {
            return;
        };
        if let Some(account) = self.active() {
            account.send(ConversationCommand::LeaveConversation {
                conversation,
                reason,
            });
        }
    }

    /// Opens the conversation the backend reported ready, once it is listed
    /// and its account is the active one.
    pub(super) fn open_ready_conversation(&mut self, cx: &mut Context<Self>) {
        let Some((account_id, conversation, thread)) = self.opening.when_listed.clone() else {
            return;
        };
        let account = self.account(&account_id);
        // A space created or joined shows on the rail instead.
        if account.is_some_and(|a| a.spaces.iter().any(|s| s.id == conversation)) {
            self.opening.when_listed = None;
            if self.active_account.as_ref() == Some(&account_id) {
                self.browse_space(conversation.clone(), cx);
                self.select_space(Some(conversation), cx);
            }
            return;
        }
        let listed = account.is_some_and(|a| a.conversations.get(&conversation).is_some());
        if !listed {
            return;
        }
        self.opening.when_listed = None;
        let ready = conversation.clone();
        if self.active_account.as_ref() == Some(&account_id) {
            if self.active_conversation.as_ref() != Some(&conversation) {
                self.open_room(conversation, thread.is_none(), cx);
            }
            if let Some(root) = thread {
                self.open_thread(root, cx);
            } else {
                self.close_thread(cx);
            }
            // Joined through a link to a message.
            if let Some(message) = self.opening.message.take() {
                self.find_message(ready, message);
            }
        }
    }

    /// After the user joined some of the conversations they were `outside` of:
    /// their timelines start over, so history can load, and the open one
    /// loads it.
    pub(super) fn joined_from_outside(
        &mut self,
        account_id: &AccountId,
        outside: Vec<ConversationId>,
    ) {
        let active = (self.active_account.as_ref() == Some(account_id))
            .then(|| self.active_conversation.clone())
            .flatten();
        let Some(account) = self.account_mut(account_id) else {
            return;
        };
        for id in outside {
            if account.conversations.get(&id).is_none_or(|c| !c.joined()) {
                continue;
            }
            let timeline = account.timelines.entry(id.clone());
            timeline.at_start = false;
            if active.as_ref() == Some(&id) && account.protocol.capabilities().fresh_timelines {
                timeline.loading_older = true;
                account.send(ConversationCommand::LoadOlder(id));
            }
        }
    }

    /// Accepts or declines the open conversation's contact request (XMPP).
    pub fn answer_contact_request(&mut self, accept: bool) {
        let Some(conversation) = self.active_conversation.clone() else {
            return;
        };
        if let Some(account) = self.active() {
            account.send(AccountCommand::AnswerContactRequest {
                conversation,
                accept,
            });
        }
    }

    /// Creates a group chat on the active account; the backend reports it
    /// ready, and it opens.
    pub fn create_room(
        &mut self,
        name: String,
        private: bool,
        invite: Vec<String>,
        space: Option<ConversationId>,
    ) {
        self.send_active(RoomCommand::CreateRoom {
            name,
            private,
            invite,
            space,
        });
    }

    pub fn create_space(
        &mut self,
        name: String,
        private: bool,
        invite: Vec<String>,
        space: Option<ConversationId>,
    ) {
        self.send_active(RoomCommand::CreateSpace {
            name,
            private,
            invite,
            space,
        });
    }
}
