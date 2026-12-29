// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Several files in one message (MSC4274).

use std::sync::Arc;

use caelum_core::{AttachmentKind, BackendContext, LocalFile, StillReader};
use matrix_sdk::attachment::{AttachmentInfo, BaseFileInfo, BaseImageInfo, BaseVideoInfo};
use matrix_sdk::ruma::events::Mentions;
use matrix_sdk::ruma::events::room::message::{
    GalleryItemType, MessageType, TextMessageEventContent,
};
use matrix_sdk::ruma::{OwnedEventId, UInt};
use matrix_sdk_ui::timeline::{AttachmentSource, GalleryConfig, GalleryItemInfo, Timeline};

use crate::joining::Joining;
use crate::{looks, spoiler};

/// How many files one message holds at most. An event is 64 KiB at most, and
/// an encrypted picture with its thumbnail takes about 1.5 KiB of that, or 2
/// once the message is encrypted.
const MOST: usize = 30;

/// The files of a message, each as the message it would be on its own: one,
/// or those of a gallery that are of a known kind.
pub fn files(msgtype: &MessageType) -> Vec<MessageType> {
    let MessageType::Gallery(gallery) = msgtype else {
        return vec![msgtype.clone()];
    };
    let known = gallery.itemtypes.iter().filter_map(|item| match item {
        GalleryItemType::Image(image) => Some(MessageType::Image(image.clone())),
        GalleryItemType::Video(video) => Some(MessageType::Video(video.clone())),
        GalleryItemType::Audio(audio) => Some(MessageType::Audio(audio.clone())),
        GalleryItemType::File(file) => Some(MessageType::File(file.clone())),
        _ => None,
    });
    known.collect()
}

/// One of the [`files`] of a message.
pub fn file(msgtype: &MessageType, which: usize) -> Option<MessageType> {
    files(msgtype).into_iter().nth(which)
}

/// What a message says of a file before that is read whole.
pub fn info(file: &LocalFile) -> AttachmentInfo {
    let size = UInt::try_from(file.size).ok();
    match file.kind {
        AttachmentKind::Image => AttachmentInfo::Image(BaseImageInfo {
            width: file.dimensions.map(|(w, _)| w.into()),
            height: file.dimensions.map(|(_, h)| h.into()),
            size,
            ..Default::default()
        }),
        AttachmentKind::Video => AttachmentInfo::Video(BaseVideoInfo {
            size,
            ..Default::default()
        }),
        _ => AttachmentInfo::File(BaseFileInfo { size }),
    }
}

/// Uploads files and sends them as one message, through the send queue. More
/// than fit in one take several, of which the last has the text and is the
/// reply.
pub fn send(
    timeline: Arc<Timeline>,
    joining: Joining,
    files: Vec<LocalFile>,
    (caption, mentions): (Option<TextMessageEventContent>, Option<Mentions>),
    spoiler: Option<String>,
    in_reply_to: Option<OwnedEventId>,
    ctx: &BackendContext,
) {
    let (events, stills) = (ctx.events.clone(), ctx.read_still.clone());
    // Reading can take a while.
    caelum_core::rt::spawn(async move {
        let mut messages = files.chunks(MOST).peekable();
        while let Some(files) = messages.next() {
            let mut gallery = GalleryConfig::new();
            for file in files {
                match item(file, spoiler.as_deref(), stills.as_ref()).await {
                    Ok(item) => gallery = gallery.add_item(item),
                    Err(e) => {
                        events.error(format!(
                            "Could not send {}: {}",
                            file.name,
                            crate::error::plain(&e)
                        ));
                    }
                }
            }
            if messages.peek().is_none() {
                gallery = gallery
                    .caption(caption.clone())
                    .mentions(mentions.clone())
                    .in_reply_to(in_reply_to.clone());
            }
            if gallery.is_empty() {
                continue;
            }
            // Again, as reading the files took a while.
            joining.until_joined(timeline.room()).await;
            if let Err(e) = timeline.send_gallery(gallery).await {
                events.error(format!(
                    "Could not send the files: {}",
                    crate::error::plain(&e)
                ));
                return;
            }
        }
    });
}

async fn item(
    file: &LocalFile,
    spoiler: Option<&str>,
    stills: Option<&StillReader>,
) -> std::io::Result<GalleryItemInfo> {
    let path = file.path.clone();
    let bytes = caelum_core::rt::spawn_blocking(move || caelum_core::fs::read(path)).await?;
    let mut attachment_info = info(file);
    let thumbnail = looks(&mut attachment_info, &file.path, &bytes, stills).await;
    Ok(GalleryItemInfo {
        source: AttachmentSource::Data {
            bytes,
            filename: file.name.clone(),
        },
        content_type: file.mime.parse().unwrap_or(mime::APPLICATION_OCTET_STREAM),
        attachment_info,
        caption: None,
        thumbnail,
        extra_content: spoiler.map(spoiler::content),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gallery_gives_the_files_it_can_show() {
        let gallery: MessageType = serde_json::from_value(serde_json::json!({
            "msgtype": "dm.filament.gallery",
            "body": "the garden",
            "format": "org.matrix.custom.html",
            "formatted_body": "the <b>garden</b>",
            "itemtypes": [
                {
                    "itemtype": "m.image",
                    "body": "a red one",
                    "filename": "rose.png",
                    "url": "mxc://example.org/rose",
                    "info": { "w": 30, "h": 20 },
                },
                { "itemtype": "org.example.model", "body": "bee.obj" },
                {
                    "itemtype": "m.file",
                    "body": "for next year",
                    "filename": "plan.pdf",
                    "format": "org.matrix.custom.html",
                    "formatted_body": "for <b>next</b> year",
                    "url": "mxc://example.org/plan",
                },
                { "itemtype": "m.file", "body": "soil.pdf", "url": "mxc://example.org/soil" },
            ],
        }))
        .unwrap();
        let (_, body, first) = crate::convert::message_type(&gallery);
        assert_eq!(body, "the garden");
        let first = first.unwrap();
        assert_eq!(first.dimensions, Some((30, 20)));
        // Its files have captions of their own.
        assert_eq!(first.name, "rose.png");
        assert_eq!(first.caption.unwrap().masked_text(), "a red one");
        assert!(crate::convert::rich(&gallery).is_some());
        assert_eq!(files(&gallery).len(), 3);
        let plan = file(&gallery, 1).unwrap();
        let (_, body, plan) = crate::convert::message_type(&plan);
        let plan = plan.unwrap();
        assert_eq!((&*body, &*plan.name), ("for next year", "plan.pdf"));
        assert_eq!(plan.kind, AttachmentKind::File);
        assert!(file(&gallery, 3).is_none());
        // Any other message is the only one it has.
        let text = MessageType::text_plain("hello");
        assert_eq!(files(&text).len(), 1);
    }
}
