// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Custom emoji and stickers.

use std::path::PathBuf;

use caelum_core::{ImagePack, MediaCommand, MessageCommand, PackChange};

use super::ChatState;

impl ChatState {
    /// Gives the open conversation two sticker packs, all of `image`, as
    /// if the backend had sent them.
    #[cfg(any(test, feature = "demo"))]
    pub fn demo_stickers(&mut self, image: &[u8], cx: &mut gpui::Context<Self>) {
        let (Some(account), Some(conversation)) = (
            self.active_account.clone(),
            self.active_conversation.clone(),
        ) else {
            return;
        };
        let pack = |name: &str, count| ImagePack {
            id: name.to_owned(),
            name: name.to_owned(),
            avatar: None,
            own_avatar: false,
            usage: None,
            can_edit: true,
            everywhere: None,
            images: (0..count)
                .map(|n| caelum_core::PackImage {
                    shortcode: format!("{name} {n}"),
                    body: name.to_owned(),
                    key: format!("sticker-{n}"),
                    emoticon: false,
                    sticker: true,
                })
                .collect(),
        };
        let packs = vec![pack("My stickers", 5), pack("Hills", 7)];
        let event = caelum_core::BackendEvent::Media(caelum_core::MediaEvent::ImagePacks {
            conversation,
            packs,
            can_create: true,
        });
        self.apply(account.clone(), event, cx);
        for n in 0..7 {
            let event = caelum_core::BackendEvent::Media(caelum_core::MediaEvent::Avatar {
                key: format!("sticker-{n}"),
                result: Ok(std::sync::Arc::new(image.to_vec())),
            });
            self.apply(account.clone(), event, cx);
        }
    }

    /// Asks for the custom emoji and stickers the open conversation can
    /// use (Matrix).
    pub fn list_image_packs(&mut self) {
        if self.capabilities().image_packs {
            self.send_to_open(MediaCommand::ListImagePacks);
        }
    }

    /// Makes a pack of custom emoji or stickers from pictures: in the open
    /// room (Matrix) or for the account (XMPP).
    pub fn create_pack(&mut self, name: String, pictures: Vec<PathBuf>) {
        self.send_to_open(|conversation| MediaCommand::CreatePack {
            conversation,
            name,
            pictures,
        });
    }

    /// Changes a pack the open conversation can use.
    pub fn change_pack(&mut self, pack: String, change: PackChange) {
        self.send_to_open(|conversation| MediaCommand::ChangePack {
            conversation,
            pack,
            change,
        });
    }

    /// Whether the user can make packs in the open conversation.
    pub fn can_create_packs(&self) -> bool {
        self.active_conversation
            .as_ref()
            .zip(self.active())
            .is_some_and(|(conversation, account)| {
                account.protocol.capabilities().own_stickers
                    || account.packs.can_make.contains(conversation)
            })
    }

    /// The id the pack `id` has now: where ids are made of what is in the
    /// pack (XMPP), they change with it.
    pub fn current_pack<'a>(&'a self, id: &'a str) -> &'a str {
        let replaced = self.active().map(|account| &account.packs.replaced);
        let mut now = id;
        while let Some(next) = replaced.and_then(|replaced| replaced.get(now)) {
            now = next;
        }
        now
    }

    /// Adds the pack that a sticker of the open conversation is from to
    /// the account's (XMPP).
    pub fn add_sticker_pack(&mut self, message_id: String, pack: String) {
        let account = self.active_account.clone();
        if let Some(account) = account.and_then(|id| self.account_mut(&id)) {
            account.packs.adding = Some(pack);
        }
        self.send_to_open(|conversation| MediaCommand::AddStickerPack {
            conversation,
            message_id,
        });
    }

    /// The custom emoji and stickers the open conversation can use, once
    /// listed.
    pub fn image_packs(&self) -> &[ImagePack] {
        self.active_conversation
            .as_ref()
            .and_then(|conversation| self.active()?.packs.listed.get(conversation))
            .map_or(&[], Vec::as_slice)
    }

    /// Whether the stickers of the open conversation are known yet.
    pub fn image_packs_listed(&self) -> bool {
        self.active_conversation
            .as_ref()
            .zip(self.active())
            .is_some_and(|(conversation, account)| account.packs.listed.contains_key(conversation))
    }

    /// Sends a sticker from one of the open conversation's packs, in the
    /// open thread if there is one, or to answer a message.
    pub fn send_sticker(&mut self, pack: String, shortcode: String, reply_to: Option<String>) {
        let thread = self.thread_root();
        self.send_to_open(|conversation| MessageCommand::SendSticker {
            conversation,
            pack,
            shortcode,
            reply_to,
            thread,
        });
    }
}
