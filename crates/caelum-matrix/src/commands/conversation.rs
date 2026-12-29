// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Opening, reading and filing conversations.

use std::collections::HashSet;

use anyhow::{Context as _, Result};
use caelum_core::{ConversationCommand, ConversationId, TimelineEvent};
use matrix_sdk::{Room, RoomState};

use crate::error::SdkResult as _;
use crate::joining::forget_not_encrypted;
use crate::server::News;
use crate::{
    Session, mark_notified_read, mention, notify, read_all, request_history, search, send_event,
    strangers,
};

/// The room and those it was upgraded from, as far as they are known here.
fn with_predecessors(room: &Room) -> impl Iterator<Item = Room> + use<> {
    let mut seen = HashSet::new();
    std::iter::successors(Some(room.clone()), |room| {
        let before = room.predecessor_room()?;
        room.client().get_room(&before.room_id)
    })
    // Nothing keeps rooms from naming each other.
    .take_while(move |room| seen.insert(room.room_id().to_owned()))
}

impl Session {
    pub(super) async fn conversation_command(
        &mut self,
        command: ConversationCommand,
    ) -> Result<()> {
        match command {
            // What there is of a room the user is not in is on its way since
            // they asked to read it, and nobody hears what they do there.
            ConversationCommand::OpenConversation(id)
            | ConversationCommand::MarkRead(id)
            | ConversationCommand::SetTyping {
                conversation: id, ..
            } if self.visit_to(&id).is_some() => {}
            ConversationCommand::LoadOlder(id) if self.visit_to(&id).is_some() => {
                self.load_older_in_visit(id)
            }
            // An invited room has no timeline until the user joins.
            ConversationCommand::OpenConversation(id) if self.is_invite(&id) => {
                self.open_invite(id)
            }
            ConversationCommand::LoadOlder(id) | ConversationCommand::MarkRead(id)
                if self.is_invite(&id) => {}
            ConversationCommand::SetTyping { conversation, .. }
                if self.is_invite(&conversation) => {}
            ConversationCommand::OpenConversation(id) => self.open(id).await?,
            ConversationCommand::CloseConversation(id) => {
                self.stop_searching();
                self.open_invites.remove(&id);
                self.thread_list = None;
                self.end_visit(&id);
                self.close(&id).await;
            }
            ConversationCommand::AnswerInvite {
                conversation,
                accept,
            } => self.answer_invite(conversation, accept)?,
            ConversationCommand::LeaveConversation {
                conversation,
                reason,
            } => self.leave_conversation(conversation, reason)?,
            ConversationCommand::Search {
                conversation,
                query,
            } => self.on_search(conversation, query).await?,
            ConversationCommand::SearchFurther {
                conversation,
                query,
                known,
            } => self.search_further(conversation, query, known)?,
            ConversationCommand::StopSearch(_) => self.stop_searching(),
            ConversationCommand::FindMessage {
                conversation,
                message,
            } => self.locate_message(conversation, message)?,
            ConversationCommand::OpenPast {
                conversation,
                thread,
                from_ms,
            } => self.open_past(conversation, thread, from_ms)?,
            ConversationCommand::LoadPast {
                conversation,
                thread,
                older,
            } => self.load_past(conversation, thread, older),
            ConversationCommand::ClosePast {
                conversation,
                thread,
            } => {
                self.pasts.remove(&(conversation, thread));
            }
            ConversationCommand::SetTyping {
                conversation,
                typing,
            } => {
                let room = self.room(&conversation)?;
                caelum_core::rt::spawn(async move {
                    if let Err(e) = room.typing_notice(typing).await {
                        log::debug!("typing notice: {e}");
                    }
                });
            }
            ConversationCommand::LoadOlder(id) => self.on_load_older(id).await?,
            ConversationCommand::MarkRead(id) => self.mark_read(id).await?,
            ConversationCommand::MarkNotificationRead {
                conversation,
                thread,
            } => {
                if self.is_invite(&conversation) {
                    return Ok(());
                }
                let timeline = self
                    .notified_timeline(&conversation, thread.as_deref())
                    .await?;
                let receipt = self.receipt_type();
                caelum_core::rt::spawn(async move {
                    if let Err(e) = mark_notified_read(&timeline, receipt).await {
                        log::warn!("mark as read from a notification: {e:#}");
                    }
                });
            }
            ConversationCommand::ReplyToNotification {
                conversation,
                thread,
                body,
            } => {
                self.reply_to_notification(conversation, thread, body)
                    .await?
            }
            ConversationCommand::SetNotify {
                conversation,
                level,
            } => {
                let room = self.room(&conversation)?;
                self.errand(move |server| async move {
                    notify::set_level(&server.notify_settings, room.room_id(), level).await
                });
            }
            ConversationCommand::SetMarkedUnread {
                conversation,
                unread,
            } => {
                let room = self.room(&conversation)?;
                self.errand(move |_| async move {
                    let marked = room.set_unread_flag(unread).await;
                    marked.into_anyhow().context("marking the room")
                });
            }
            ConversationCommand::SetShowPictures { conversation, show } => {
                let room = self.room(&conversation)?;
                self.errand(
                    move |_| async move { strangers::set_room_previews(&room, show).await },
                );
            }
            ConversationCommand::SetTag {
                conversation,
                tag,
                on,
            } => self
                .errand(move |server| async move { server.set_tag(&conversation, tag, on).await }),
        }
        Ok(())
    }

    /// Joins a room the user was invited to, or declines the invitation.
    fn answer_invite(&mut self, id: ConversationId, accept: bool) -> Result<()> {
        let room = self.room(&id)?;
        if !accept {
            self.open_invites.remove(&id);
        }
        let entering = accept.then(|| self.server.joining.start(vec![room.room_id().to_owned()]));
        self.errand(move |server| async move {
            if !accept {
                let left = room.leave().await.into_anyhow();
                return left.context("declining the invitation");
            }
            room.join().await.into_anyhow().context("joining")?;
            forget_not_encrypted(&room).await;
            drop(entering);
            server.tell(News::Joined(id));
            Ok(())
        });
        Ok(())
    }

    fn leave_conversation(&self, id: ConversationId, reason: Option<String>) -> Result<()> {
        let room = self.room(&id)?;
        // The rooms it was upgraded from are left with it.
        let joined = with_predecessors(&room)
            .filter(|room| room.state() == RoomState::Joined)
            .collect::<Vec<_>>();
        self.errand(move |server| async move {
            // A rejected leave must keep the current subscriptions alive.
            room.leave_with_reason(reason)
                .await
                .into_anyhow()
                .context("leaving the room")?;
            server.tell(News::Left(id));
            // Nothing here shows rooms the user left, so neither the server nor
            // this device needs to keep them. The user is out either way.
            for room in joined {
                if room.state() == RoomState::Left
                    && let Err(e) = room.forget().await
                {
                    log::warn!("forgetting {}: {e}", room.room_id());
                }
            }
            Ok(())
        });
        Ok(())
    }

    async fn on_search(&mut self, conversation: ConversationId, query: String) -> Result<()> {
        self.stop_searching();
        let room = self.room(&conversation)?;
        let own = self.client.user_id().context("no user id")?.to_owned();
        let events = self.ctx.events.clone();
        let sieve = self.sieve(&room);
        let note = self.history.borrow().note(room.room_id());
        let note = note.unwrap_or_else(|| self.index_reach.borrow().note().to_owned());
        let texts = self.texts.clone();
        self.searching = Some(caelum_core::rt::spawn(async move {
            let send = |mut messages: Vec<caelum_core::Message>, done, error| {
                sieve.keep(&mut messages);
                events.send(TimelineEvent::SearchResults {
                    conversation: conversation.clone(),
                    query: query.clone(),
                    messages,
                    note: Some(note.clone()),
                    done,
                    error,
                });
            };
            let found = search::search(&room, &query, &own, &texts, |messages| {
                send(messages, false, None)
            });
            match found.await {
                Ok(messages) => send(messages, true, None),
                Err(e) => send(Vec::new(), true, Some(crate::error::plain(&e))),
            }
        }));
        Ok(())
    }

    /// Goes on with a search through history this device may not hold.
    fn search_further(
        &mut self,
        conversation: ConversationId,
        query: String,
        known: Vec<String>,
    ) -> Result<()> {
        self.stop_searching();
        let room = self.room(&conversation)?;
        let own = self.client.user_id().context("no user id")?.to_owned();
        let events = self.ctx.events.clone();
        let sieve = self.sieve(&room);
        self.searching = Some(caelum_core::rt::spawn(async move {
            let mut last = search::Progress::default();
            let send = |progress: search::Progress, done, error| {
                let mut messages = progress.messages;
                sieve.keep(&mut messages);
                events.send(TimelineEvent::SearchedFurther {
                    conversation: conversation.clone(),
                    query: query.clone(),
                    messages,
                    back_to_ms: progress.back_to_ms,
                    whole: progress.whole,
                    done,
                    error,
                });
            };
            let known = known.into_iter().collect();
            let searched = search::further(&room, &query, known, &own, |progress| {
                last = search::Progress {
                    messages: Vec::new(),
                    ..progress
                };
                send(progress, false, None);
            })
            .await;
            send(last, true, searched.err().map(|e| crate::error::plain(&e)));
        }));
        Ok(())
    }

    pub(crate) fn stop_searching(&mut self) {
        if let Some(searching) = self.searching.take() {
            searching.abort();
        }
    }

    async fn on_load_older(&mut self, id: ConversationId) -> Result<()> {
        if let Err(error) = self.open(id.clone()).await {
            self.ctx.events.send(TimelineEvent::HistoryPageFinished {
                conversation: id,
                thread: None,
                error: Some(format!(
                    "Opening history failed: {}",
                    crate::error::plain(&error)
                )),
            });
        } else if let Some(open) = self.timelines.get_mut(&id) {
            request_history(
                &mut open.history,
                open.timeline.clone(),
                self.ctx.events.clone(),
                id,
                None,
            );
        }
        Ok(())
    }

    async fn mark_read(&mut self, id: ConversationId) -> Result<()> {
        // A thread replaces the main timeline in the UI.
        let timeline = match self.threads.get(&id) {
            Some(open) => open.timeline.clone(),
            None => self.timeline(&id).await?,
        };
        let receipt = self.receipt_type();
        caelum_core::rt::spawn(async move {
            if let Err(e) = read_all(&timeline, receipt).await {
                log::warn!("mark as read: {e:#}");
            }
        });
        // With nothing new to send a receipt for, the mark the user put on
        // the room still goes. They may have put it there just now.
        if let Ok(room) = self.room(&id) {
            self.errand(move |_| async move {
                if room.is_marked_unread()
                    && let Err(e) = room.set_unread_flag(false).await
                {
                    log::warn!("clearing the unread mark: {e}");
                }
                Ok(())
            });
        }
        Ok(())
    }

    async fn reply_to_notification(
        &mut self,
        conversation: ConversationId,
        thread: Option<String>,
        body: String,
    ) -> Result<()> {
        if self.is_invite(&conversation) {
            return Ok(());
        }
        let timeline = self
            .notified_timeline(&conversation, thread.as_deref())
            .await?;
        let events = self.ctx.events.clone();
        let receipt = self.receipt_type();
        caelum_core::rt::spawn(async move {
            // Read first, so the receipt goes on what was answered
            // rather than waiting for the reply's echo.
            if let Err(e) = mark_notified_read(&timeline, receipt).await {
                log::warn!("mark as read from a notification: {e:#}");
            }
            let content = mention::text_message(body, &[]).with_relation(None);
            if let Err(e) = send_event(&timeline, content.into(), None).await {
                events.error(format!(
                    "Could not send your reply: {}",
                    crate::error::plain(&e)
                ));
            }
        });
        Ok(())
    }
}
