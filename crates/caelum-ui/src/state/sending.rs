// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What the user sends to the open conversation, and changes about it after.

use std::path::PathBuf;

use caelum_core::{ConversationCommand, Member, MessageCommand};

use super::ChatState;

impl ChatState {
    /// Sends a text, with the preview of the link `preview` in it.
    pub fn send_text(
        &mut self,
        body: String,
        reply_to: Option<String>,
        mentions: Vec<Member>,
        preview: Option<String>,
    ) {
        let thread = self.thread_root();
        self.send_to_open(|conversation| MessageCommand::SendText {
            conversation,
            body,
            reply_to,
            mentions,
            thread,
            preview,
        });
    }

    /// Sends a file. As a `spoiler` it is hidden until its reader asks for it,
    /// for the reason that has, which may be empty, as may the caption;
    /// `mentions` are those in that.
    pub fn send_file(
        &mut self,
        path: PathBuf,
        caption: String,
        spoiler: Option<String>,
        reply_to: Option<String>,
        mentions: Vec<Member>,
    ) {
        let thread = self.thread_root();
        self.send_to_open(|conversation| MessageCommand::SendFile {
            conversation,
            path,
            caption,
            spoiler,
            reply_to,
            mentions,
            thread,
        });
    }

    /// Sends files as one message. The rest is as for [`Self::send_file`].
    pub fn send_files(
        &mut self,
        paths: Vec<PathBuf>,
        caption: String,
        spoiler: Option<String>,
        reply_to: Option<String>,
        mentions: Vec<Member>,
    ) {
        let thread = self.thread_root();
        self.send_to_open(|conversation| MessageCommand::SendFiles {
            conversation,
            paths,
            caption,
            spoiler,
            reply_to,
            mentions,
            thread,
        });
    }

    /// Sends a voice message to where it was recorded.
    pub fn send_voice(
        &mut self,
        to: crate::drafts::DraftKey,
        path: PathBuf,
        duration_ms: u64,
        waveform: Vec<u16>,
    ) {
        let (account, conversation, thread) = to;
        if let Some(account) = self.account(&account) {
            account.send(MessageCommand::SendVoice {
                conversation,
                path,
                duration_ms,
                waveform,
                thread,
            });
        }
    }

    pub fn create_poll(&mut self, poll: caelum_core::NewPoll) {
        let thread = self.thread_root();
        self.send_to_open(|conversation| MessageCommand::CreatePoll {
            conversation,
            poll,
            thread,
        });
    }

    /// Changes a poll the user started.
    pub fn edit_poll(&mut self, message_id: String, poll: caelum_core::NewPoll) {
        self.send_to_open(|conversation| MessageCommand::EditPoll {
            conversation,
            message_id,
            poll,
        });
    }

    /// Votes in a poll of the open conversation, replacing the user's vote.
    pub fn vote(&mut self, message_id: String, answers: Vec<String>) {
        self.send_to_open(|conversation| MessageCommand::VotePoll {
            conversation,
            message_id,
            answers,
        });
    }

    /// Ends a poll the user started.
    pub fn end_poll(&mut self, message_id: String) {
        self.send_to_open(|conversation| MessageCommand::EndPoll {
            conversation,
            message_id,
        });
    }

    /// Shares a place, the user's `own` if they are there.
    pub fn send_location(&mut self, location: caelum_core::Location, own: bool) {
        let thread = self.thread_root();
        self.send_to_open(|conversation| MessageCommand::SendLocation {
            conversation,
            location,
            own,
            thread,
        });
    }

    /// Shares where the user goes with the open conversation, for so long.
    pub fn start_live_location(&mut self, duration_ms: u64) {
        self.send_to_open(|conversation| MessageCommand::StartLiveLocation {
            conversation,
            duration_ms,
        });
    }

    pub fn stop_live_location(&mut self) {
        self.send_to_open(MessageCommand::StopLiveLocation);
    }

    /// The user's live location in the open conversation, while they share
    /// it.
    pub fn open_live_share(&self) -> Option<&caelum_core::LiveShare> {
        let id = self.active_conversation.as_ref()?;
        let shares = &self.active()?.rooms.live_shares;
        shares.iter().find(|share| share.conversation == *id)
    }

    pub fn toggle_reaction(&mut self, message_id: String, key: String) {
        self.send_to_open(|conversation| MessageCommand::ToggleReaction {
            conversation,
            message_id,
            key,
        });
    }

    /// Tries again to send a message that failed.
    pub fn resend_message(&mut self, message_id: String) {
        self.send_to_open(|conversation| MessageCommand::ResendMessage {
            conversation,
            message_id,
        });
    }

    pub fn edit_message(&mut self, message_id: String, body: String) {
        self.send_to_open(|conversation| MessageCommand::EditMessage {
            conversation,
            message_id,
            body,
        });
    }

    pub fn delete_message(&mut self, message_id: String) {
        self.send_to_open(|conversation| MessageCommand::DeleteMessage {
            conversation,
            message_id,
            reason: None,
        });
    }

    /// Tells the open conversation whether the user is typing. Backends
    /// drop repeats.
    pub fn set_typing(&mut self, typing: bool) {
        self.send_to_open(|conversation| ConversationCommand::SetTyping {
            conversation,
            typing,
        });
    }
}
