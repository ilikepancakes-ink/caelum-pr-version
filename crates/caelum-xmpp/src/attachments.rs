// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The files of messages: showing, saving and forwarding them.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use caelum_core::media::PREVIEW_LIMIT;
use caelum_core::{AttachmentKind, ConversationId, MediaEvent, Message, MessageKind};
use tokio_xmpp::jid::BareJid;

use crate::sharing::Remote;
use crate::uploads::Outgoing;
use crate::{Internal, Session, media, typed};

/// Where an attachment's content is.
pub(crate) enum MediaSource {
    /// An own upload, still on disk.
    Local(PathBuf),
    Remote(Remote),
}

impl Session {
    /// Loads an attachment for the UI: an own upload from its file, others
    /// from their URL. Previews from people not in the roster wait for the
    /// user to ask, since loading one tells the file's host our address.
    pub(crate) fn fetch_media(
        &mut self,
        conversation: ConversationId,
        message_id: String,
        thumbnail: bool,
    ) -> Result<()> {
        let jid = BareJid::new(&conversation.0)?;
        let message = self.timelines.get(&jid, &message_id);
        let file = message.and_then(|m| m.file(&message_id)?.attachment);
        let picture = file.is_some_and(|file| file.kind == AttachmentKind::Image);
        // The small picture its message holds, if any, shows at once, and
        // alone where the file does not load by itself. An own picture is
        // at hand itself.
        let held = thumbnail
            .then(|| self.timelines.thumbnail(&jid, &message_id))
            .flatten()
            .filter(|_| !picture || !self.uploads.files.contains_key(&message_id));
        let shown = held.is_some();
        if let Some(data) = held {
            self.ctx.events.send(MediaEvent::Media {
                conversation: conversation.clone(),
                message_id: message_id.clone(),
                thumbnail,
                whole: false,
                result: Ok(data),
            });
            if !picture {
                return Ok(());
            }
        }
        if self.awaits_address(&conversation, &message_id) {
            self.waiting_media
                .push((conversation, message_id, thumbnail));
            return Ok(());
        }
        let source = self.media_source(&conversation, &message_id)?;
        if thumbnail && let MediaSource::Remote(_) = source {
            let trusted = self.rooms.contains_key(&jid)
                || self.roster.contains_key(&jid) && self.contacts.subscriptions.contains_key(&jid);
            if !trusted && shown {
                return Ok(());
            }
            if !trusted {
                self.ctx.events.send(MediaEvent::Media {
                    conversation,
                    message_id,
                    thumbnail,
                    whole: false,
                    result: Err(
                        "Not loaded automatically from someone outside your contacts".to_owned(),
                    ),
                });
                return Ok(());
            }
        }
        let http = self.http.clone();
        let events = self.ctx.events.clone();
        caelum_core::rt::spawn(async move {
            let result = match source {
                MediaSource::Local(path) => {
                    caelum_core::rt::spawn_blocking(move || caelum_core::fs::read(path))
                        .await
                        .map_err(Into::into)
                }
                MediaSource::Remote(remote) => {
                    media::download(&http, &remote, thumbnail.then_some(PREVIEW_LIMIT)).await
                }
            };
            // The small picture stays where the file is too large, or gone.
            if let Err(e) = &result
                && shown
            {
                log::info!("the picture behind a thumbnail: {e:#}");
                return;
            }
            events.send(MediaEvent::Media {
                conversation,
                message_id,
                thumbnail,
                whole: true,
                result: result.map(Arc::new).map_err(|e| format!("{e:#}")),
            });
        });
        Ok(())
    }

    /// Whether a message shares a file whose address the sender has yet to
    /// send.
    pub(crate) fn awaits_address(&self, conversation: &ConversationId, id: &str) -> bool {
        BareJid::new(&conversation.0).is_ok_and(|jid| {
            self.timelines
                .get(&jid, id)
                .is_some_and(|m| m.attachment.is_some())
                && self.timelines.media(&jid, id).is_none()
        }) && !self.uploads.files.contains_key(id)
    }

    /// Loads the attachments asked for whose address came since.
    pub(crate) fn fetch_waiting_media(&mut self) {
        let (waiting, there) = std::mem::take(&mut self.waiting_media)
            .into_iter()
            .partition(|(conversation, id, _)| self.awaits_address(conversation, id));
        self.waiting_media = waiting;
        for (conversation, id, thumbnail) in there {
            if let Err(e) = self.fetch_media(conversation, id, thumbnail) {
                log::info!("an attachment asked for: {e:#}");
            }
        }
    }

    pub(crate) fn save_media(
        &self,
        conversation: ConversationId,
        message_id: String,
        path: PathBuf,
        early: bool,
    ) {
        let source = self.media_source(&conversation, &message_id);
        let http = self.http.clone();
        let events = self.ctx.events.clone();
        let watch = media::Watch {
            download: caelum_core::Download::new(events.clone(), conversation, message_id),
            early: early.then(|| path.clone()),
        };
        caelum_core::rt::spawn(async move {
            let saved = async {
                match source? {
                    MediaSource::Local(from) => {
                        caelum_core::media::save_attachment(&path, move |file| {
                            let mut source = caelum_core::fs::open(from)?;
                            std::io::copy(&mut source, file)?;
                            Ok(())
                        })
                        .await?;
                    }
                    MediaSource::Remote(remote) => {
                        let bytes = media::download_watched(&http, &remote, watch).await?;
                        caelum_core::media::save_attachment(&path, move |file| {
                            std::io::Write::write_all(file, &bytes)
                        })
                        .await?;
                    }
                }
                anyhow::Ok(())
            };
            match saved.await {
                Ok(()) => events.send(MediaEvent::Saved(path)),
                Err(e) => events.send(MediaEvent::SaveFailed {
                    path,
                    error: format!("Could not save the file: {e:#}"),
                }),
            }
        });
    }

    /// Sends a copy of a message to another conversation: its text again,
    /// or its file uploaded again. A file is downloaded first (and
    /// decrypted, if it came encrypted), so the copy is encrypted for the
    /// conversation it goes to, and an encrypted file's key never goes out
    /// where the original was not encrypted.
    pub(crate) async fn forward(
        &mut self,
        from: ConversationId,
        message_id: String,
        to: BareJid,
    ) -> Result<()> {
        let jid = BareJid::new(&from.0)?;
        let further: Vec<Message> = self
            .timelines
            .get(&jid, &message_id)
            .map(|m| m.further_files().collect())
            .unwrap_or_default();
        self.forward_one(from.clone(), message_id, to.clone())
            .await?;
        for file in further {
            self.forward_one(from.clone(), file.id, to.clone()).await?;
        }
        Ok(())
    }

    /// Forwards a message with its first file, or a further file of one.
    pub(crate) async fn forward_one(
        &mut self,
        from: ConversationId,
        message_id: String,
        to: BareJid,
    ) -> Result<()> {
        let jid = BareJid::new(&from.0)?;
        let message = self
            .timelines
            .get(&jid, &message_id)
            .and_then(|m| m.file(&message_id))
            .ok_or_else(|| anyhow!("that message is no longer loaded"))?;
        if matches!(
            message.kind,
            MessageKind::Redacted
                | MessageKind::Undecryptable
                | MessageKind::Unsupported
                | MessageKind::Call(_)
        ) {
            anyhow::bail!("that message cannot be forwarded");
        }
        let body = typed(&message);
        let Some(attachment) = message.attachment else {
            return self.send_text(to, body, None, None, &[]).await;
        };
        let remote = match self.media_source(&from, &message_id)? {
            MediaSource::Local(path) => {
                return self.send_file(to, Outgoing::new(path, body)).await;
            }
            MediaSource::Remote(remote) => remote,
        };
        // Kept with the account, as the copy's own upload is shown from it.
        let name = std::path::Path::new(&attachment.name)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or("file")
            .to_owned();
        let dir = self
            .ctx
            .storage
            .account_dir(&self.ctx.account)?
            .join("forwarded")
            .join(self.next_id("fwd"));
        let http = self.http.clone();
        let internal = self.internal_tx.clone();
        let events = self.ctx.events.clone();
        caelum_core::rt::spawn(async move {
            let downloaded = async {
                let bytes = media::download(&http, &remote, None).await?;
                let path = dir.join(&name);
                caelum_core::fs::create_dir_all(&dir)?;
                caelum_core::fs::write(&path, bytes)?;
                anyhow::Ok(path)
            };
            match downloaded.await {
                Ok(path) => {
                    let _ = internal.send(Internal::Forward {
                        to,
                        path,
                        caption: body,
                    });
                }
                Err(e) => {
                    events.error(format!("Could not forward {name}: {e:#}"));
                }
            }
        });
        Ok(())
    }

    pub(crate) fn media_source(
        &self,
        conversation: &ConversationId,
        message_id: &str,
    ) -> Result<MediaSource> {
        if let Some(path) = self.uploads.files.get(message_id) {
            return Ok(MediaSource::Local(path.clone()));
        }
        let jid = BareJid::new(&conversation.0)?;
        self.timelines
            .media(&jid, message_id)
            .map(MediaSource::Remote)
            .ok_or_else(|| anyhow!("that message has no attachment"))
    }
}
