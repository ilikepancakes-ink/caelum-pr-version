// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Sending files: they go to an HTTP File Upload service (XEP-0363) of the
//! server first, and then a message says where they are.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use anyhow::{Result, anyhow};
use caelum_core::{
    Attachment, AttachmentKind, ConversationId, LocalFile, Member, Message, MessageState,
    format_size, now_ms,
};
use tokio_xmpp::jid::{BareJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::parsers::chatstates::ChatState;
use tokio_xmpp::parsers::disco::{DiscoInfoQuery, DiscoInfoResult};
use tokio_xmpp::parsers::displayed_markers::Markable;
use tokio_xmpp::parsers::hashes::Algo;
use tokio_xmpp::parsers::http_upload::{SlotRequest, SlotResult};
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::oob::Oob;
use tokio_xmpp::parsers::{ns, receipts};

use crate::parse::{Action, Parsed};
use crate::sharing::{Remote, Share};
use crate::{Asked, Draft, Internal, Recording, Session, media, people, push, sharing};

/// Files on their way to the server.
#[derive(Default)]
pub(crate) struct UploadSession {
    pub service: Option<UploadService>,
    /// disco#info queries looking for one.
    pub probes: HashSet<String>,
    /// The server has not yet said what services it offers.
    pub awaiting_items: bool,
    /// Files to send once the service is known.
    pub waiting: Vec<(BareJid, Outgoing)>,
    /// Uploads waiting for a slot, by IQ id.
    pub slots: HashMap<String, PendingUpload>,
    /// The local file of each own upload, by message id, so it shows
    /// without downloading it again.
    pub files: HashMap<String, PathBuf>,
}

/// The content type of encrypted uploads.
pub(crate) const ENCRYPTED_MIME: &str = "application/octet-stream";

/// IQ id of the server's disco#items query for an upload service.
pub(crate) const UPLOAD_ITEMS: &str = "upload-items";

/// An HTTP File Upload (XEP-0363) service.
#[derive(Clone)]
pub(crate) struct UploadService {
    pub jid: Jid,
    /// Largest file it accepts, if it says.
    pub max_size: Option<u64>,
}

/// A file waiting for its upload slot.
pub(crate) struct PendingUpload {
    pub conversation: BareJid,
    /// The id of its local echo, which the sent message keeps.
    pub id: String,
    pub file: LocalFile,
    pub duration_ms: Option<u64>,
    /// Encrypt the file and share it in an OMEMO message (XEP-0454,
    /// XEP-0448).
    pub encrypt: bool,
    /// The message it goes in.
    pub draft: Box<Draft>,
}

/// A file to send, and what goes with it.
#[derive(Clone)]
pub(crate) struct Outgoing {
    pub path: PathBuf,
    pub caption: String,
    pub reply_to: Option<String>,
    /// The thread to send it in, by a message in it, or that starts it.
    pub thread: Option<String>,
    pub mentions: Vec<Member>,
    pub voice: Option<Recording>,
    /// The message that failed, if this tries again.
    pub again: Option<String>,
}

impl Outgoing {
    /// A file with nothing but this caption, which may be empty.
    pub(crate) fn new(path: PathBuf, caption: String) -> Self {
        Self {
            path,
            caption,
            reply_to: None,
            thread: None,
            mentions: Vec::new(),
            voice: None,
            again: None,
        }
    }
}

impl Session {
    /// The server's services are still being looked for.
    pub(crate) fn discovering(&self) -> bool {
        self.uploads.awaiting_items || !self.uploads.probes.is_empty()
    }

    pub(crate) async fn probe_upload(&mut self, jid: Jid) -> Result<()> {
        let id = self.next_id("upload-info");
        self.uploads.probes.insert(id.clone());
        self.send(
            Iq::from_get(id, DiscoInfoQuery { node: None })
                .with_to(jid)
                .into(),
        )
        .await
    }

    pub(crate) fn found_service(&mut self, jid: Jid, info: DiscoInfoResult) {
        let rooms = info
            .identities
            .iter()
            .any(|i| i.category == "conference" && i.type_ == "text");
        if rooms && self.muc.service.is_none() && jid.node().is_none() {
            log::info!("group chat service: {jid}");
            self.muc.service = Some(jid.to_bare());
        }
        if people::is_directory(&info) && self.people.directory.is_none() {
            log::info!("people directory: {jid}");
            self.people.directory = Some(jid.clone());
        }
        if info.features.contains(push::NS_PUSH) && jid.node().is_none() {
            log::info!("push app server: {jid}");
            self.push.local_service = Some(jid.to_bare());
            self.push.local_key = push::signing_key(&info);
        }
        if self.uploads.service.is_some() || !info.features.contains(ns::HTTP_UPLOAD) {
            return;
        }
        let max_size = info
            .extensions
            .iter()
            .filter(|form| form.form_type() == Some(ns::HTTP_UPLOAD))
            .flat_map(|form| &form.fields)
            .find(|field| field.var.as_deref() == Some("max-file-size"))
            .and_then(|field| field.values.first())
            .and_then(|value| value.parse().ok());
        log::info!("HTTP upload service: {jid}");
        self.uploads.service = Some(UploadService { jid, max_size });
    }

    /// Uploads a file once the service granted a slot.
    pub(crate) fn on_slot(&mut self, upload: PendingUpload, payload: Option<Element>) {
        let Some(slot) = payload.and_then(|p| SlotResult::try_from(p).ok()) else {
            self.upload_failed(
                &upload.conversation,
                &upload.id,
                &format!("The server gave no upload address for {}", upload.file.name),
            );
            return;
        };
        let http = self.http.clone();
        let done = self.internal_tx.clone();
        let stills = self.ctx.read_still.clone();
        let events = self.ctx.events.clone();
        caelum_core::rt::spawn(async move {
            let headers: Vec<(&'static str, String)> = slot
                .put
                .headers
                .iter()
                .map(|h| (h.name.as_str(), h.value.clone()))
                .collect();
            let result = async {
                let path = upload.file.path.clone();
                let encrypt = upload.encrypt;
                let kind = upload.file.kind;
                let still = match &stills {
                    Some(stills) if kind == AttachmentKind::Video => {
                        caelum_core::media::still(stills, &path, sharing::LARGEST_THUMBNAIL).await
                    }
                    _ => None,
                };
                let (dimensions, duration_ms) = match &still {
                    Some(still) => (Some(still.size), still.duration_ms),
                    None => (upload.file.dimensions, upload.duration_ms),
                };
                let sealed = caelum_core::rt::spawn_blocking(move || {
                    let body = caelum_core::fs::read(path)?;
                    let thumbnail = match &still {
                        Some(still) => sharing::video_thumbnail(still),
                        None if kind == AttachmentKind::Image => sharing::thumbnail(&body),
                        None => None,
                    };
                    let size = body.len() as u64;
                    let hash = sharing::hash(&body, &Algo::Sha_256);
                    std::io::Result::Ok(if encrypt {
                        let (sealed, key) = caelum_omemo::payload::seal_file(&body);
                        (sealed, size, hash, Some(key), thumbnail)
                    } else {
                        (body, size, hash, None, thumbnail)
                    })
                });
                let (body, size, hash, key, thumbnail) = sealed.await?;
                let mime = match key {
                    Some(_) => ENCRYPTED_MIME,
                    None => &upload.file.mime,
                };
                let watch = media::Upload {
                    events,
                    conversation: ConversationId(upload.conversation.to_string()),
                    message_id: upload.id.clone(),
                };
                media::upload(&http, &slot.put.url, &headers, body, mime, Some(watch)).await?;
                anyhow::Ok(Share {
                    name: upload.file.name.clone(),
                    mime: upload.file.mime.clone(),
                    size,
                    hash,
                    dimensions,
                    duration_ms,
                    url: slot.get.url,
                    key,
                    thumbnail,
                })
            }
            .await;
            let _ = done.send(match result {
                Ok(share) => Internal::Uploaded {
                    conversation: upload.conversation,
                    id: upload.id,
                    share: Box::new(share),
                    draft: upload.draft,
                },
                Err(e) => Internal::UploadFailed {
                    conversation: upload.conversation,
                    id: upload.id,
                    error: format!("Could not upload {}: {e:#}", upload.file.name),
                },
            });
        });
    }

    /// Sends the message of an uploaded file. One with a caption is
    /// followed by the link, for clients that do not know the file from its
    /// description.
    pub(crate) async fn send_uploaded(
        &mut self,
        to: BareJid,
        id: String,
        share: Share,
        draft: Box<Draft>,
    ) -> Result<()> {
        let encrypted = share.key.is_some();
        let link = match &share.key {
            Some(key) => match media::encrypted_link(&share.url, &key.fragment()) {
                Ok(link) => link,
                Err(e) => {
                    self.upload_failed(&to, &id, &format!("{e:#}"));
                    return Ok(());
                }
            },
            None => share.url.clone(),
        };
        self.timelines
            .set_media(&to, &id, Remote::link(link.clone()));
        let group = self.rooms.contains_key(&to);
        let Draft {
            mut stanza,
            body: caption,
        } = *draft;
        if let Some(file) = share.as_read(!caption.is_empty()) {
            self.timelines.describe(&to, &id, file);
        }
        stanza.payloads.push(ChatState::Active.into());
        if !group && self.receipts.delivered {
            stanza.payloads.push(receipts::Request.into());
        }
        if self.wants_markers(&to) {
            stanza.payloads.push(Markable.into());
        }
        // An out-of-band link would tell the server where the file is.
        let oob = (!encrypted).then(|| {
            Element::from(Oob {
                url: link.clone(),
                desc: None,
            })
        });
        let (body, then) = if caption.is_empty() {
            stanza.payloads.extend(oob);
            stanza.payloads.extend(share.elements());
            (link, None)
        } else {
            stanza.payloads.push(share.captioned());
            let (link_id, mut second) = self.stanza_to(&to);
            second.thread = stanza.thread.clone();
            second.payloads.extend(oob);
            second.payloads.extend(share.link(&id));
            if !group {
                // In a room it comes back, with the id that counts there.
                self.timelines.link_sent(&to, &id, &link_id, now_ms());
            }
            (caption, Some((link_id, second, link)))
        };
        self.dispatch(to, id, stanza, body, encrypted, then).await
    }

    pub(crate) fn upload_failed(&mut self, conversation: &BareJid, id: &str, error: &str) {
        self.show_failed(conversation, id, Some(error.to_owned()));
        self.ctx.events.error(error);
    }

    /// Shows the file as an own message and asks for an upload slot. A
    /// voice message comes with how long it lasts and its waveform, which
    /// only the own message shows.
    pub(crate) async fn send_file(&mut self, to: BareJid, outgoing: Outgoing) -> Result<()> {
        self.require_sendable(&to)?;
        if self.uploads.service.is_none() && self.discovering() {
            self.uploads.waiting.push((to, outgoing));
            return Ok(());
        }
        let asked = Asked::File(outgoing.clone());
        let Outgoing {
            path,
            caption,
            reply_to,
            thread,
            mentions,
            voice,
            again,
        } = outgoing;
        let file = LocalFile::read(&path)?;
        let service = self
            .uploads
            .service
            .clone()
            .ok_or_else(|| anyhow!("your server does not offer file upload (XEP-0363)"))?;
        let encrypt = self.encryption_enabled(&to);
        // AES-GCM adds its 16-byte tag.
        let upload_size = if encrypt { file.size + 16 } else { file.size };
        if let Some(max) = service.max_size
            && upload_size > max
        {
            anyhow::bail!(
                "{} is {}; your server accepts files up to {}",
                file.name,
                format_size(file.size),
                format_size(max)
            );
        }
        let group = self.rooms.contains_key(&to);
        let id = again.clone().unwrap_or_else(|| self.next_id("msg"));
        let (draft, shown, reply) = self.compose(&to, &id, caption, reply_to, thread, &mentions)?;
        self.asked.insert(id.clone(), asked);
        let own_sender = self.own_sender(&to);
        let mut echo = Message::text(id.clone(), own_sender, shown.body, now_ms());
        echo.kind = shown.kind;
        echo.formatted = shown.formatted;
        echo.own = true;
        echo.state = MessageState::Sending;
        echo.encrypted = encrypt;
        let voice_message = voice.is_some();
        let (duration_ms, waveform) = voice.unzip();
        echo.attachment = Some(Attachment {
            kind: file.kind,
            name: file.name.clone(),
            mime: Some(file.mime.clone()),
            size: Some(file.size),
            dimensions: file.dimensions,
            duration_ms,
            waveform: waveform.unwrap_or_default(),
            voice: voice_message,
            ..Default::default()
        });
        if let Some(room) = self.rooms.get(&to) {
            echo.sender_name = room.nick.clone();
        }
        if again.is_some() {
            self.timelines.renew(&to, &echo);
        }
        self.touch_conversation(&to, group, &echo, false, false);
        self.apply(Parsed {
            stanza_id: Some(id.clone()),
            reply,
            thread: draft.stanza.thread.as_ref().map(|t| t.id.clone()),
            ..Parsed::own(to.clone(), group, echo, Action::New)
        });
        self.uploads.files.insert(id.clone(), path);
        let iq_id = self.next_id("slot");
        // An encrypted upload gets a random name that keeps only the
        // extension, which receivers go by to show it (as Conversations does).
        let request = if encrypt {
            let mut random = [0u8; 12];
            getrandom::fill(&mut random).map_err(|e| anyhow!("no random source: {e}"))?;
            let stem: String = random.iter().map(|b| format!("{b:02x}")).collect();
            let extension = std::path::Path::new(&file.name)
                .extension()
                .and_then(|e| e.to_str())
                .filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric()) && e.len() <= 8)
                .map(str::to_ascii_lowercase)
                .unwrap_or_else(|| "bin".to_owned());
            SlotRequest {
                filename: format!("{stem}.{extension}"),
                size: upload_size,
                content_type: Some(ENCRYPTED_MIME.to_owned()),
            }
        } else {
            SlotRequest {
                filename: file.name.clone(),
                size: file.size,
                content_type: Some(file.mime.clone()),
            }
        };
        self.uploads.slots.insert(
            iq_id.clone(),
            PendingUpload {
                conversation: to,
                id,
                file,
                duration_ms,
                encrypt,
                draft: Box::new(draft),
            },
        );
        let request = Iq::from_get(iq_id.clone(), request).with_to(service.jid);
        if let Err(e) = self.send(request.into()).await
            && let Some(upload) = self.uploads.slots.remove(&iq_id)
        {
            let error = format!("Could not upload {}: {e:#}", upload.file.name);
            self.upload_failed(&upload.conversation, &upload.id, &error);
        }
        Ok(())
    }
}
