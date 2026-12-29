// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Sending messages, and acting on ones there are.

use std::time::Duration;

use anyhow::{Result, anyhow};
use caelum_core::{ConversationId, LocalFile, Member, MessageCommand};
use matrix_sdk::attachment::{AttachmentInfo, BaseAudioInfo};
use matrix_sdk::room::edit::EditedContent;
use matrix_sdk::ruma::events::Mentions;
use matrix_sdk::ruma::events::room::message::{
    MessageType, RoomMessageEventContent, RoomMessageEventContentWithoutRelation,
    TextMessageEventContent,
};
use matrix_sdk::ruma::{OwnedEventId, UInt};
use matrix_sdk_ui::timeline::{AttachmentConfig, EventTimelineItem, Timeline};

use crate::error::SdkResult as _;
use crate::{
    Session, find_event, gallery, held, mention, packs, poll, preview, send_event, send_with_extra,
    spoiler, uploads,
};

impl Session {
    pub(super) async fn message_command(&mut self, command: MessageCommand) -> Result<()> {
        match command {
            MessageCommand::ListRevisions {
                conversation,
                event_id,
            } => self.list_revisions(conversation, event_id)?,
            MessageCommand::SendText {
                conversation,
                body,
                reply_to,
                mentions,
                thread,
                preview,
            } => {
                let link = preview.map(|url| (conversation.clone(), url));
                let preview = link.and_then(|link| self.prepared_previews.remove(&link));
                self.send_text(conversation, body, preview, reply_to, mentions, thread)
                    .await?
            }
            MessageCommand::ToggleReaction {
                conversation,
                message_id,
                key,
            } => {
                let (timeline, event) = self.find_message(&conversation, &message_id).await?;
                // Taking one back waits for the server.
                self.beside(move |_| async move {
                    let reacted = timeline.toggle_reaction(&event.identifier(), &key).await;
                    reacted.into_anyhow().map(drop)
                });
            }
            MessageCommand::SendFile {
                conversation,
                path,
                caption,
                spoiler,
                reply_to,
                mentions,
                thread,
            } => {
                let text = (caption, mentions);
                let hidden = spoiler.map(|reason| spoiler::content(&reason));
                self.send_file(conversation, path, text, hidden, reply_to, thread)
                    .await?
            }
            MessageCommand::SendFiles {
                conversation,
                paths,
                caption,
                spoiler,
                reply_to,
                mentions,
                thread,
            } => {
                let timeline = self.send_timeline(&conversation, thread).await?;
                let files = paths.iter().map(|path| LocalFile::read(path));
                let files = files.collect::<Result<Vec<_>>>()?;
                let in_reply_to = match reply_to {
                    Some(id) => Some(replied_to(&timeline, &id).await?),
                    None => None,
                };
                let text = self.caption(&timeline, caption, &mentions).await;
                let joining = self.server.joining.clone();
                gallery::send(
                    timeline,
                    joining,
                    files,
                    text,
                    spoiler,
                    in_reply_to,
                    &self.ctx,
                );
            }
            MessageCommand::SendVoice {
                conversation,
                path,
                duration_ms,
                waveform,
                thread,
            } => {
                self.send_voice(conversation, path, duration_ms, waveform, thread)
                    .await?
            }
            MessageCommand::CreatePoll {
                conversation,
                poll,
                thread,
            } => {
                let timeline = self.send_timeline(&conversation, thread).await?;
                let content = poll::start(&poll)?;
                send_event(&timeline, content.into(), None).await?;
            }
            MessageCommand::EditPoll {
                conversation,
                message_id,
                poll,
            } => {
                let (timeline, event) = self.find_message(&conversation, &message_id).await?;
                match poll::change(&event, &poll)? {
                    poll::Change::Edit(content) => {
                        edit(&timeline, &event, *content, None).await?;
                    }
                    poll::Change::Send(content) => {
                        self.beside(move |_| async move {
                            let sent = timeline.room().send(*content).await;
                            sent.into_anyhow().map(drop)
                        });
                    }
                }
            }
            MessageCommand::StartLiveLocation {
                conversation,
                duration_ms,
            } => {
                let room = self.room(&conversation)?;
                self.live_locations.start(&room, duration_ms).await?;
            }
            MessageCommand::StopLiveLocation(conversation) => {
                self.live_locations.stop(&self.room(&conversation)?);
            }
            MessageCommand::SendLocation {
                conversation,
                location,
                own,
                thread,
            } => {
                use matrix_sdk::ruma::events::location::AssetType;
                use matrix_sdk::ruma::events::room::message::LocationMessageEventContent;
                let timeline = self.send_timeline(&conversation, thread).await?;
                let uri = location.uri();
                // Its body is what clients that show no locations have.
                let body = match &location.description {
                    Some(description) => format!("Location: {description} ({uri})"),
                    None => format!("Location: {uri}"),
                };
                let mut content =
                    LocationMessageEventContent::new(body, uri).with_asset_type(if own {
                        AssetType::Self_
                    } else {
                        AssetType::Pin
                    });
                if let Some(place) = &mut content.location {
                    place.description = location.description;
                }
                let content = RoomMessageEventContent::new(MessageType::Location(content));
                send_event(&timeline, content.into(), None).await?;
            }
            MessageCommand::VotePoll {
                conversation,
                message_id,
                answers,
            } => {
                let (timeline, event) = self.find_message(&conversation, &message_id).await?;
                let poll = event
                    .event_id()
                    .ok_or_else(|| anyhow!("that poll is still sending"))?
                    .to_owned();
                let content = poll::vote(&event, answers, poll);
                send_event(&timeline, content, None).await?;
            }
            MessageCommand::EndPoll {
                conversation,
                message_id,
            } => {
                let (timeline, event) = self.find_message(&conversation, &message_id).await?;
                let poll = event
                    .event_id()
                    .ok_or_else(|| anyhow!("that poll is still sending"))?
                    .to_owned();
                let content = poll::end(&event, poll);
                send_event(&timeline, content, None).await?;
            }
            MessageCommand::EditMessage {
                conversation,
                message_id,
                body,
            } => {
                let (timeline, event) = self.find_message(&conversation, &message_id).await?;
                let emoticons = Box::pin(packs::emoticons_for(
                    timeline.room(),
                    &self.server.spaces,
                    &body,
                ))
                .await;
                let previews = preview::kept(&event, &body);
                let mut message = mention::message_type(body);
                packs::add_emoticons(&mut message, &emoticons);
                let content = RoomMessageEventContentWithoutRelation::new(message);
                let content = EditedContent::RoomMessage(content);
                edit(&timeline, &event, content, previews).await?;
            }
            MessageCommand::ResendMessage {
                conversation,
                message_id,
            } => {
                let (timeline, event) = self.find_message(&conversation, &message_id).await?;
                let message = event
                    .local_echo_send_handle()
                    .ok_or_else(|| anyhow!("that message was sent"))?;
                message.unwedge().await.into_anyhow()?;
                // A lost connection stops the room's queue as a whole.
                timeline.room().send_queue().set_enabled(true);
            }
            MessageCommand::Forward {
                conversation,
                message_id,
                to,
            } => Box::pin(self.forward(conversation, message_id, to)).await?,
            MessageCommand::DeleteMessage {
                conversation,
                message_id,
                reason,
            } => {
                let (timeline, event) = self.find_message(&conversation, &message_id).await?;
                let uploads = self.uploads.clone();
                self.beside(move |_| async move {
                    timeline
                        .redact(&event.identifier(), reason.as_deref())
                        .await
                        .into_anyhow()?;
                    if let Some(file) = event
                        .content()
                        .as_message()
                        .and_then(|message| uploads::file_of(message.msgtype()))
                    {
                        uploads.cancel(file).await;
                    }
                    Ok(())
                });
            }
            MessageCommand::SendSticker {
                conversation,
                pack,
                shortcode,
                reply_to,
                thread,
            } => {
                let timeline = self.send_timeline(&conversation, thread).await?;
                let in_reply_to = match reply_to {
                    Some(id) => Some(replied_to(&timeline, &id).await?),
                    None => None,
                };
                packs::send_sticker(
                    &timeline,
                    &self.server.spaces,
                    &pack,
                    &shortcode,
                    in_reply_to,
                )
                .await?;
            }
        }
        Ok(())
    }

    async fn send_text(
        &mut self,
        conversation: ConversationId,
        body: String,
        preview: Option<held::Preparing>,
        reply_to: Option<String>,
        mentions: Vec<Member>,
        thread: Option<String>,
    ) -> Result<()> {
        let timeline = self.send_timeline(&conversation, thread).await?;
        let (preview, preparing) = match preview.map(held::Preparing::ready) {
            Some(Ok(entry)) => (entry, None),
            Some(Err(preparing)) => (None, Some(preparing)),
            None => (None, None),
        };
        let extra = preview.map(|entry| preview::content(vec![entry]));
        let emoticons = Box::pin(packs::emoticons_for(
            timeline.room(),
            &self.server.spaces,
            &body,
        ))
        .await;
        let mut content = mention::text_message(body, &mentions);
        packs::add_emoticons(&mut content.msgtype, &emoticons);
        let in_reply_to = match reply_to {
            Some(id) => Some(replied_to(&timeline, &id).await?),
            None => None,
        };
        let Some(preparing) = preparing else {
            return send_with_extra(&timeline, content, in_reply_to, extra).await;
        };
        let body = content.msgtype.body().to_owned();
        let hold = self.holds.hold(timeline.room().clone());
        send_with_extra(&timeline, content, in_reply_to, None).await?;
        hold.bring(&body, preparing).await;
        Ok(())
    }

    /// Sends a file with its caption, which may be empty, and the members
    /// that mentions.
    async fn send_file(
        &mut self,
        conversation: ConversationId,
        path: std::path::PathBuf,
        (caption, mentions): (String, Vec<Member>),
        extra_content: Option<serde_json::Map<String, serde_json::Value>>,
        reply_to: Option<String>,
        thread: Option<String>,
    ) -> Result<()> {
        let timeline = self.send_timeline(&conversation, thread).await?;
        let file = LocalFile::read(&path)?;
        let in_reply_to = match reply_to {
            Some(id) => Some(replied_to(&timeline, &id).await?),
            None => None,
        };
        let (caption, mentions) = self.caption(&timeline, caption, &mentions).await;
        let mime: mime::Mime = file.mime.parse().unwrap_or(mime::APPLICATION_OCTET_STREAM);
        let config = AttachmentConfig {
            info: Some(gallery::info(&file)),
            caption,
            mentions,
            in_reply_to,
            extra_content,
            ..Default::default()
        };
        self.send_attachment(timeline, path, mime, config, file.name);
        Ok(())
    }

    /// The text that goes with files, and whom it mentions.
    async fn caption(
        &self,
        timeline: &Timeline,
        text: String,
        mentions: &[Member],
    ) -> (Option<TextMessageEventContent>, Option<Mentions>) {
        if text.is_empty() {
            return (None, None);
        }
        let room = timeline.room();
        let emoticons = Box::pin(packs::emoticons_for(room, &self.server.spaces, &text)).await;
        let (text, mentions) = mention::caption(text, mentions);
        let mut message = MessageType::Text(text);
        packs::add_emoticons(&mut message, &emoticons);
        match message {
            MessageType::Text(text) => (Some(text), Some(mentions)),
            _ => (None, None),
        }
    }

    async fn send_voice(
        &mut self,
        conversation: ConversationId,
        path: std::path::PathBuf,
        duration_ms: u64,
        waveform: Vec<u16>,
        thread: Option<String>,
    ) -> Result<()> {
        let timeline = self.send_timeline(&conversation, thread).await?;
        let file = LocalFile::read(&path)?;
        let mime: mime::Mime = file.mime.parse().unwrap_or(mime::APPLICATION_OCTET_STREAM);
        let config = AttachmentConfig {
            info: Some(AttachmentInfo::Voice(BaseAudioInfo {
                duration: Some(Duration::from_millis(duration_ms)),
                size: UInt::try_from(file.size).ok(),
                waveform: Some(
                    waveform
                        .iter()
                        .map(|v| f32::from(*v) / f32::from(caelum_core::WAVEFORM_MAX))
                        .collect(),
                ),
            })),
            ..Default::default()
        };
        self.send_attachment(timeline, path, mime, config, file.name);
        Ok(())
    }
}

/// The event of the message `id` that something sent replies to.
async fn replied_to(timeline: &Timeline, id: &str) -> Result<OwnedEventId> {
    // Chosen before the conversation was last opened, it may not be loaded.
    if let Ok(id) = OwnedEventId::try_from(id) {
        return Ok(id);
    }
    find_event(timeline, id)
        .await?
        .event_id()
        .map(ToOwned::to_owned)
        .ok_or_else(|| anyhow!("that message is still sending; reply once it is sent"))
}

/// Edits a message, with the link previews that stay on it. On the heap for
/// the reason [`send_event`] gives.
async fn edit(
    timeline: &Timeline,
    event: &EventTimelineItem,
    content: EditedContent,
    previews: Option<serde_json::Map<String, serde_json::Value>>,
) -> Result<()> {
    match (previews, event.event_id()) {
        // As `Timeline::edit` does it, with these.
        (Some(previews), Some(id)) => {
            let edit = Box::pin(timeline.room().make_edit_event(id, content));
            let edit = edit.await.into_anyhow()?;
            let extra = [("m.new_content".to_owned(), previews.into())];
            send_event(timeline, edit, Some(extra.into_iter().collect())).await
        }
        _ => {
            let id = event.identifier();
            Box::pin(timeline.edit(&id, content)).await.into_anyhow()
        }
    }
}
