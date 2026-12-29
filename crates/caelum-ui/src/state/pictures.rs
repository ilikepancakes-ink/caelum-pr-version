// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The files of messages and what links show: loading them, saving them, and
//! leaving out what the user has to ask for.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use caelum_core::{
    AccountId, AttachmentKind, ConversationId, MediaCommand, Message, MessageKind, MessageState,
    PreviewSource, PreviewedLink,
};

use super::ChatState;
use crate::images::Picture;

/// The files of the open conversation's messages, by message id.
#[derive(Default)]
pub(super) struct Files {
    /// Image previews.
    pub previews: HashMap<String, Preview>,
    /// The messages whose custom emoji, and the picture of the page they link
    /// to, the user asked for where such wait.
    pub asked_pictures: HashSet<String>,
    /// Those that their senders hide and the user asked for.
    pub uncovered: HashSet<String>,
    /// How far they have downloaded: bytes received, and the size where
    /// known.
    pub downloads: HashMap<String, (u64, Option<u64>)>,
    /// How far they have uploaded: how much is sent, and of how much.
    pub uploads: HashMap<String, (u64, u64)>,
    /// Those being saved, by the path they go to.
    pub saving: HashMap<PathBuf, String>,
}

/// The image of a message, as shown in its bubble.
#[derive(Clone)]
pub enum Preview {
    Loading,
    Ready {
        image: Picture,
        /// Width and height in pixels.
        size: (u32, u32),
        /// The picture is the attachment's whole file, not a thumbnail.
        whole: bool,
    },
    Failed(String),
    /// The user has not asked for it, and wants to be asked.
    Hidden,
}

impl Preview {
    /// Read just the header here. Pixels are decoded when the picture is visible.
    pub fn decode(bytes: Arc<Vec<u8>>) -> Preview {
        use imagesize::ImageType;
        let Ok(kind) = imagesize::image_type(&bytes) else {
            return Preview::Failed("This image format cannot be shown".into());
        };
        let Some(size) = imagesize::blob_size(&bytes)
            .ok()
            .and_then(|s| Some((u32::try_from(s.width).ok()?, u32::try_from(s.height).ok()?)))
            .filter(|&(w, h)| w > 0 && h > 0)
        else {
            return Preview::Failed("The image is damaged".to_owned());
        };
        let image = match kind {
            ImageType::Jpeg
            | ImageType::Bmp
            | ImageType::Tiff
            | ImageType::Gif
            | ImageType::Webp
            | ImageType::Png
            | ImageType::Heif(imagesize::Compression::Av1) => Picture::new(kind, bytes),
            _ => return Preview::Failed("This image format cannot be shown".into()),
        };
        Preview::Ready {
            image,
            size,
            whole: false,
        }
    }
}

/// What a link in a message shows under it.
#[derive(Clone)]
pub enum LinkPreview {
    Loading,
    Ready {
        url: String,
        title: Option<String>,
        description: Option<String>,
        site: Option<String>,
        image: Option<Picture>,
    },
    /// Loading it would tell someone about the user; the user may ask.
    AskFirst,
    /// Nothing to show.
    None,
}

/// A link that shows a preview, and where that is from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ShownLink {
    pub url: String,
    pub source: PreviewSource,
}

/// Before the key of someone's or a room's picture in the id that stands for
/// a message's where the picture shows large. No message's id has it.
const PORTRAIT: char = '\u{1e}';

/// The id of the picture known by `key`, as [`portrait_of`] reads it.
pub(crate) fn portrait_id(key: &str) -> String {
    format!("{PORTRAIT}{key}")
}

/// The key of the picture that `id` stands for, unless it is a message's.
pub(crate) fn portrait_of(id: &str) -> Option<&str> {
    id.strip_prefix(PORTRAIT)
}

/// The link a message shows a preview of: the one its sender chose or the
/// first in its text, unless it has an attachment or hides some of the text.
pub fn message_link(message: &Message) -> Option<ShownLink> {
    if message.attachment.is_some()
        || message.formatted.as_ref().is_some_and(|r| r.has_spoilers())
        || message.poll.is_some()
        || message.place().is_some()
        || !matches!(message.kind, MessageKind::Text | MessageKind::Notice)
    {
        return None;
    }
    let (url, sent) = match &message.previewed {
        PreviewedLink::First => (page_link(&message.body)?, false),
        PreviewedLink::None => return None,
        PreviewedLink::This { url, sent } => (page_link(url)?, *sent),
    };
    Some(ShownLink {
        url: url.to_owned(),
        source: match sent {
            true => PreviewSource::Message(message.id.clone()),
            false => PreviewSource::Page,
        },
    })
}

/// The first link to a page in `text`. One into a chat opens here, and has
/// no page to show.
pub fn page_link(text: &str) -> Option<&str> {
    caelum_core::links::first_link(text).filter(|link| caelum_core::chat_link(link).is_none())
}

impl ChatState {
    /// Shows `image` for every image preview waiting in the open
    /// conversation, as if the backend had sent it.
    #[cfg(any(test, feature = "demo"))]
    pub fn demo_previews(&mut self, image: &[u8], cx: &mut gpui::Context<Self>) {
        let (Some(account), Some(conversation)) = (
            self.active_account.clone(),
            self.active_conversation.clone(),
        ) else {
            return;
        };
        for (id, preview) in &mut self.files.previews {
            // The sample is all there is of the demo's pictures.
            *preview = match Preview::decode(Arc::new(image.to_vec())) {
                Preview::Ready { image, size, .. } => Preview::Ready {
                    image,
                    size,
                    whole: true,
                },
                other => other,
            };
            cx.emit(super::ChatEvent::PreviewChanged(
                account.clone(),
                conversation.clone(),
                id.clone(),
            ));
        }
    }

    /// The image preview of a message in the open conversation.
    pub fn preview(&self, message_id: &str) -> Option<&Preview> {
        self.files.previews.get(message_id)
    }

    /// How far the attachment of a message in the open conversation has
    /// downloaded, while it does: bytes received, and the size where
    /// known.
    pub fn download(&self, message_id: &str) -> Option<(u64, Option<u64>)> {
        self.files.downloads.get(message_id).copied()
    }

    /// What to say of a file of the open conversation that is being sent:
    /// how far it has come, where that is known.
    pub fn uploading(&self, message_id: &str) -> String {
        match self.files.uploads.get(message_id) {
            Some((sent, total)) => format!("Uploading… {}%", sent * 100 / total),
            None => "Uploading…".to_owned(),
        }
    }

    /// Downloads a message's attachment to `path`. With `early`, its start
    /// is used before the rest is here, where possible.
    pub fn save_media(&mut self, message_id: String, path: PathBuf, early: bool) {
        self.files.saving.insert(path.clone(), message_id.clone());
        if let Some(key) = portrait_of(&message_id) {
            let key = key.to_owned();
            self.send_active(MediaCommand::SaveAvatar { key, path });
            return;
        }
        self.send_to_open(|conversation| MediaCommand::SaveMedia {
            conversation,
            message_id,
            path,
            early,
        });
    }

    /// A save finished or failed: its download no longer shows.
    pub(super) fn save_ended(&mut self, path: &std::path::Path) {
        if let Some(message_id) = self.files.saving.remove(path) {
            self.files.downloads.remove(&message_id);
        }
    }

    /// Loads a message's image at full size, for previews that were not
    /// loaded automatically or failed.
    pub fn load_media(&mut self, message_id: String) {
        self.files
            .previews
            .insert(message_id.clone(), Preview::Loading);
        self.send_to_open(|conversation| MediaCommand::FetchMedia {
            conversation,
            message_id,
            thumbnail: false,
        });
    }

    /// Asks for the previews of the open conversation's images that have
    /// none yet, and of its videos where they come with one.
    pub(super) fn request_previews(&mut self, account: &AccountId, conversation: &ConversationId) {
        if self.active_account.as_ref() != Some(account)
            || self.active_conversation.as_ref() != Some(conversation)
        {
            return;
        }
        let Some(account) = self.account(account) else {
            return;
        };
        let Some(timeline) = self.active_timeline() else {
            return;
        };
        let hides = account.hides_pictures(conversation);
        let videos = account.protocol.capabilities().video_thumbnails;
        let wanted = |m: &Message| {
            m.attachment.as_ref().is_some_and(|a| match a.kind {
                AttachmentKind::Image => true,
                AttachmentKind::Video => videos || a.has_thumbnail,
                _ => false,
            }) && matches!(
                m.state,
                MessageState::Sent | MessageState::Delivered | MessageState::Read
            ) && !self.files.previews.contains_key(&m.id)
                && !self.covers(m)
        };
        let mut ids: Vec<String> = Vec::new();
        let mut hidden: Vec<String> = Vec::new();
        for message in timeline.messages() {
            let ids = match hides && !message.own {
                true => &mut hidden,
                false => &mut ids,
            };
            if wanted(message) {
                ids.push(message.id.clone());
            }
            ids.extend(message.further_files().filter(&wanted).map(|file| file.id));
        }
        let wanted = ids;
        for message_id in &wanted {
            account.send(MediaCommand::FetchMedia {
                conversation: conversation.clone(),
                message_id: message_id.clone(),
                thumbnail: true,
            });
        }
        for message_id in wanted {
            self.files.previews.insert(message_id, Preview::Loading);
        }
        let hidden = hidden.into_iter().map(|id| (id, Preview::Hidden));
        self.files.previews.extend(hidden);
        self.request_link_previews();
    }

    /// The open conversation, and whether it hides pictures until the user
    /// asks for them.
    pub(super) fn open_hides_pictures(&self) -> Option<(AccountId, ConversationId, bool)> {
        let account = self.active()?;
        let id = self.active_conversation.as_ref()?;
        let hides = account.conversations.get(id)?.hides_pictures;
        Some((account.id.clone(), id.clone(), hides))
    }

    /// Shows or hides the pictures of the open conversation, if whether it
    /// hides them is not what it was `before`.
    pub(super) fn follow_hidden_pictures(
        &mut self,
        before: Option<(AccountId, ConversationId, bool)>,
    ) {
        let now = self.open_hides_pictures();
        if let Some((account, conversation, hides)) = now
            && before.is_some_and(|(a, c, hid)| a == account && c == conversation && hid != hides)
        {
            self.files.previews.clear();
            self.files.asked_pictures.clear();
            let messages = self.active_timeline().map(|t| t.messages().to_vec());
            if let Some(own) = self.account_mut(&account) {
                own.request_pictures(&conversation, &messages.unwrap_or_default());
            }
            self.request_previews(&account, &conversation);
        }
    }

    /// The picture of someone in the open conversation, by its key.
    pub fn person_picture(&self, person: &str, key: Option<&str>) -> Option<Picture> {
        self.active()?
            .picture_in(self.active_conversation.as_ref()?, person, key)
    }

    /// The picture of who sent a message of the open conversation.
    pub fn sender_picture(&self, message: &Message) -> Option<Picture> {
        self.person_picture(&message.sender_id, message.sender_avatar.as_deref())
    }

    /// Whether the custom emoji and others in a message's text show as their
    /// pictures, or as their names until the user asks for them. So does the
    /// picture of the page it links to, or an offer to show that.
    pub fn shows_pictures_of(&self, message: &Message) -> bool {
        // One of its files goes with the message.
        let (id, _) = caelum_core::file_of(&message.id);
        message.own
            || self.files.asked_pictures.contains(id)
            || self
                .open_hides_pictures()
                .is_none_or(|(_, _, hides)| !hides)
    }

    /// Whether a message of the open conversation has custom emoji or
    /// pictures in its text that wait for the user.
    pub fn hides_emoji_of(&self, message: &Message) -> bool {
        let hides = self
            .open_hides_pictures()
            .is_some_and(|(_, _, hides)| hides)
            && !self.files.asked_pictures.contains(&message.id);
        let mut text = message
            .formatted_texts()
            .flat_map(|r| r.emoticon_keys().chain(r.picture_keys()));
        hides
            && (!message.own && text.next().is_some()
                || message.custom_reactions().any(|reaction| !reaction.own))
    }

    /// Shows the custom emoji of a message, the pictures in its text and that
    /// of the page it links to, which waited for that.
    pub fn show_pictures_of(&mut self, message: &Message) {
        self.files.asked_pictures.insert(message.id.clone());
        let Some(account) = self
            .active_account
            .clone()
            .and_then(|id| self.account_mut(&id))
        else {
            return;
        };
        let text = message.formatted_texts().flat_map(|r| r.emoticon_keys());
        let reactions = message.custom_reactions().map(|reaction| &reaction.key);
        account.request_images(text.chain(reactions));
        account.request_text_pictures(message.formatted_texts().flat_map(|r| r.picture_keys()));
    }

    /// Whether the file of a message of the open conversation is hidden by
    /// its sender, and the user did not ask for it.
    pub fn covers(&self, message: &Message) -> bool {
        let file = message.attachment.as_ref();
        file.is_some_and(|a| a.spoiler.is_some()) && !self.files.uncovered.contains(&message.id)
    }

    /// Shows a file its sender hid.
    pub fn uncover(&mut self, message: &Message) {
        self.files.uncovered.insert(message.id.clone());
        let Some(kind) = message.attachment.as_ref().map(|a| a.kind) else {
            return;
        };
        if matches!(kind, AttachmentKind::Image | AttachmentKind::Video) {
            self.show_picture(message.id.clone());
        }
    }

    /// Shows a picture that was hidden.
    pub fn show_picture(&mut self, message_id: String) {
        self.files
            .previews
            .insert(message_id.clone(), Preview::Loading);
        self.send_to_open(|conversation| MediaCommand::FetchMedia {
            conversation,
            message_id,
            thumbnail: true,
        });
    }

    /// What `link`, in a message of the open conversation, shows.
    pub fn link_preview(&self, link: ShownLink) -> Option<&LinkPreview> {
        let key = (
            self.active_account.clone()?,
            self.active_conversation.clone()?,
            link,
        );
        self.link_previews.get(&key)
    }

    /// Loads what `link` shows, which the user asked for.
    pub fn show_link_preview(&mut self, link: ShownLink) {
        let (Some(account), Some(conversation)) = (
            self.active_account.clone(),
            self.active_conversation.clone(),
        ) else {
            return;
        };
        self.link_previews.insert(
            (account, conversation.clone(), link.clone()),
            LinkPreview::Loading,
        );
        self.send_to_open(|conversation| MediaCommand::FetchLinkPreview {
            conversation,
            url: link.url,
            source: link.source,
            asked: true,
        });
    }

    /// Asks what the links of the open conversation's messages show.
    fn request_link_previews(&mut self) {
        let (Some(account_id), Some(conversation)) = (
            self.active_account.clone(),
            self.active_conversation.clone(),
        ) else {
            return;
        };
        let Some(timeline) = self.active_timeline() else {
            return;
        };
        let links: Vec<ShownLink> = timeline
            .messages()
            .iter()
            .filter_map(message_link)
            .filter(|link| {
                !self.link_previews.contains_key(&(
                    account_id.clone(),
                    conversation.clone(),
                    link.clone(),
                ))
            })
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let Some(account) = self.account(&account_id) else {
            return;
        };
        for link in &links {
            account.send(MediaCommand::FetchLinkPreview {
                conversation: conversation.clone(),
                url: link.url.clone(),
                source: link.source.clone(),
                asked: false,
            });
        }
        for link in links {
            self.link_previews.insert(
                (account_id.clone(), conversation.clone(), link),
                LinkPreview::Loading,
            );
        }
    }
}
