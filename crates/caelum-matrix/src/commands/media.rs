// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Loading attachments, pictures and what links point at.

use std::sync::Arc;

use anyhow::{Result, anyhow};
use caelum_core::{
    ConversationId, Download, LinkPreviewResult, MediaCommand, MediaEvent, PreviewSource, Protocol,
};

use crate::error::SdkResult as _;
use crate::{Session, convert, held, media, packs, preview};

impl Session {
    pub(super) async fn media_command(&mut self, command: MediaCommand) -> Result<()> {
        match command {
            MediaCommand::FetchMedia {
                conversation,
                message_id,
                thumbnail,
            } => {
                self.fetch_media(conversation, message_id, thumbnail)
                    .await?
            }
            MediaCommand::FetchAvatar(key) => self.fetch_picture(key, convert::avatar_request),
            MediaCommand::SaveAvatar { key, path } => self.save_avatar(&key, path),
            MediaCommand::FetchImage(key) => self.fetch_picture(key, convert::image_request),
            MediaCommand::FetchPicture(key) => self.fetch_picture(key, convert::text_picture),
            MediaCommand::FetchLinkPreview {
                conversation,
                url,
                source,
                asked,
            } => {
                self.fetch_link_preview(conversation, url, source, asked)
                    .await?
            }
            MediaCommand::SaveMedia {
                conversation,
                message_id,
                path,
                early,
            } => {
                self.save_media(conversation, message_id, path, early)
                    .await?
            }
            MediaCommand::ListImagePacks(conversation) => {
                let room = self.room(&conversation)?;
                self.beside(move |server| async move {
                    let packs = packs::list(&room, &server.spaces).await?;
                    server.events.send(MediaEvent::ImagePacks {
                        conversation,
                        packs,
                        can_create: packs::can_edit(&room).await,
                    });
                    Ok(())
                });
            }
            MediaCommand::CreatePack {
                conversation,
                name,
                pictures,
            } => self.edit_packs(conversation, packs::Edit::Create { name, pictures })?,
            MediaCommand::ChangePack {
                conversation,
                pack,
                change,
            } => self.edit_packs(conversation, packs::Edit::Change { pack, change })?,
            command @ MediaCommand::AddStickerPack { .. } => {
                caelum_core::unsupported(Protocol::Matrix, &command)
            }
        }
        Ok(())
    }

    /// Changes the packs a conversation can use, one change after the other
    /// but beside whatever else the user does, and lists them again.
    fn edit_packs(&self, conversation: ConversationId, edit: packs::Edit) -> Result<()> {
        let room = self.room(&conversation)?;
        let (spaces, edits) = (self.server.spaces.clone(), self.pack_edits.clone());
        let events = self.ctx.events.clone();
        edits.add((room, conversation, edit));
        caelum_core::rt::spawn(async move {
            let Some(((room, conversation, edit), _one)) = edits.next().await else {
                return;
            };
            if let Err(e) = packs::edit(&room, &spaces, edit).await {
                events.send(MediaEvent::PackFailed(crate::error::plain(&e)));
            }
            match packs::list(&room, &spaces).await {
                Ok(packs) => {
                    events.send(MediaEvent::ImagePacks {
                        conversation,
                        packs,
                        can_create: packs::can_edit(&room).await,
                    });
                }
                Err(e) => log::warn!("listing the packs again: {e:#}"),
            }
        });
        Ok(())
    }

    async fn fetch_media(
        &mut self,
        conversation: ConversationId,
        message_id: String,
        thumbnail: bool,
    ) -> Result<()> {
        let request = self
            .media_request(&conversation, &message_id, thumbnail)
            .await;
        let whole = request.as_ref().is_ok_and(|(_, whole)| *whole);
        let client = self.client.clone();
        let events = self.ctx.events.clone();
        // Thumbnails are small; a whole picture may take a while.
        let download = (!thumbnail)
            .then(|| Download::new(events.clone(), conversation.clone(), message_id.clone()));
        caelum_core::rt::spawn(async move {
            let result = match request {
                Ok((request, _)) => media::content(&client, &request, download)
                    .await
                    .map(Arc::new)
                    .map_err(|e| crate::error::plain(&e)),
                Err(e) => Err(crate::error::plain(&e)),
            };
            events.send(MediaEvent::Media {
                conversation,
                message_id,
                thumbnail,
                whole,
                result,
            });
        });
        Ok(())
    }

    async fn fetch_link_preview(
        &mut self,
        conversation: ConversationId,
        url: String,
        source: PreviewSource,
        asked: bool,
    ) -> Result<()> {
        let client = self.client.clone();
        let events = self.ctx.events.clone();
        if let PreviewSource::Message(id) = &source {
            // One that is gone shows nothing any more.
            let event = self.find_message(&conversation, id).await.ok();
            let page = event.and_then(|(_, event)| preview::sent(&event, &url));
            caelum_core::rt::spawn(async move {
                let result = match page {
                    Some(page) => preview::show(&client, &url, &page).await,
                    None => LinkPreviewResult::Nothing,
                };
                events.send(MediaEvent::LinkPreview {
                    conversation,
                    url,
                    source,
                    result,
                });
            });
            return Ok(());
        }
        // The homeserver fetches the page: in an encrypted room it
        // would learn a link it cannot otherwise read.
        let encrypted = self
            .room(&conversation)
            .is_ok_and(|room| room.encryption_state().is_encrypted());
        if encrypted && !asked {
            self.ctx.events.send(MediaEvent::LinkPreview {
                conversation,
                url,
                source,
                result: LinkPreviewResult::AskFirst,
            });
            return Ok(());
        }
        let prepared = (source == PreviewSource::Draft).then(|| {
            let (tx, preparing) = held::Preparing::new();
            let link = (conversation.clone(), url.clone());
            self.prepared_previews.insert(link, preparing);
            tx
        });
        caelum_core::rt::spawn(async move {
            let result = match prepared {
                Some(prepared) => {
                    let (result, entry) = preview::prepare(&client, &url).await;
                    let _ = prepared.send(entry);
                    result
                }
                None => preview::fetch(&client, &url).await,
            };
            events.send(MediaEvent::LinkPreview {
                conversation,
                url,
                source,
                result,
            });
        });
        Ok(())
    }

    /// Downloads a room's or a person's picture as it was uploaded.
    fn save_avatar(&self, key: &str, path: std::path::PathBuf) {
        let request = convert::whole_picture(key);
        let client = self.client.clone();
        let events = self.ctx.events.clone();
        caelum_core::rt::spawn(async move {
            let saved = async {
                let request = request.ok_or_else(|| anyhow!("not a Matrix media address"))?;
                let bytes = media::content(&client, &request, None).await;
                let bytes = bytes.into_anyhow()?;
                caelum_core::media::save_attachment(&path, move |file| {
                    std::io::Write::write_all(file, &bytes)
                })
                .await
            };
            events.send(match saved.await {
                Ok(()) => MediaEvent::Saved(path),
                Err(e) => MediaEvent::SaveFailed {
                    path,
                    error: format!("Could not load the picture: {}", crate::error::plain(&e)),
                },
            });
        });
    }

    async fn save_media(
        &mut self,
        conversation: ConversationId,
        message_id: String,
        path: std::path::PathBuf,
        early: bool,
    ) -> Result<()> {
        let request = self
            .media_request(&conversation, &message_id, false)
            .await
            .map(|(request, _)| request);
        let client = self.client.clone();
        let events = self.ctx.events.clone();
        let mut download = Download::new(events.clone(), conversation, message_id);
        caelum_core::rt::spawn(async move {
            let saved = async {
                let request = request?;
                let arrived = if early {
                    media::arriving(&client, &request, &mut download, &path).await?
                } else {
                    None
                };
                let bytes = match arrived {
                    Some(bytes) => bytes,
                    None => Arc::new(
                        media::content(&client, &request, Some(download))
                            .await
                            .into_anyhow()?,
                    ),
                };
                caelum_core::media::save_attachment(&path, move |file| {
                    std::io::Write::write_all(file, &bytes)
                })
                .await?;
                anyhow::Ok(())
            };
            match saved.await {
                Ok(()) => events.send(MediaEvent::Saved(path)),
                Err(e) => events.send(MediaEvent::SaveFailed {
                    path,
                    error: format!("Could not save the file: {}", crate::error::plain(&e)),
                }),
            }
        });
        Ok(())
    }
}
