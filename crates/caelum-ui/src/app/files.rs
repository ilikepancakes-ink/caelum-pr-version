// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Attaching, pasting, saving and opening files.

use std::path::PathBuf;

use caelum_core::{AttachmentKind, Member, Message};
use gpui::{Context, Entity, Subscription, Window};
use gpui_base::input::InputState;

use super::CaelumApp;
use super::setup::{new_field, on_enter};
use crate::images::FilePicture;
use crate::ime::Field;

/// The side of the picture of a file in the composer.
pub(super) const TILE: f32 = 64.;

/// A file in the composer.
pub(super) struct Attached {
    pub path: PathBuf,
    /// In bytes, if that is known.
    pub size: Option<u64>,
    /// What it looks like, if it is a picture.
    pub picture: Option<Entity<FilePicture>>,
}

impl Attached {
    pub fn new(path: PathBuf, cx: &mut Context<CaelumApp>) -> Self {
        let is_picture = AttachmentKind::of_path(&path) == AttachmentKind::Image;
        let picture = is_picture.then(|| FilePicture::read(path.clone(), TILE, cx));
        if let Some(picture) = &picture {
            cx.observe(picture, |_, _, cx| cx.notify()).detach();
        }
        Self {
            size: caelum_core::fs::len(&path).ok(),
            picture,
            path,
        }
    }

    pub fn name(&self) -> String {
        let name = self.path.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }
}

/// What hides the files in the composer from those who get them.
pub(super) struct SpoilerDraft {
    /// Why, which shows in place of the files.
    pub reason: Entity<InputState>,
    _enter: Subscription,
}

impl CaelumApp {
    /// Lets the user pick files to send to the open conversation.
    pub(super) fn attach(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.chat.read(cx).draft_key() else {
            return;
        };
        let picked = crate::pick_files(&self.hooks, "Attach", cx);
        cx.spawn(async move |this, cx| {
            let paths = match picked.await {
                Ok(paths) if paths.is_empty() => return,
                Ok(paths) => paths,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        this.chat.update(cx, |chat, cx| {
                            chat.error = Some(format!("Could not open the file: {e:#}"));
                            cx.notify();
                        });
                    });
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                if this.chat.read(cx).draft_key().as_ref() != Some(&target) {
                    this.chat.update(cx, |chat, cx| {
                        let files = if paths.len() > 1 { "Files" } else { "File" };
                        chat.set_notice(format!("Chat changed. {files} not attached."), cx)
                    });
                    return;
                }
                this.attach_paths(&paths, cx);
            });
        })
        .detach();
    }

    /// Hides the files in the composer from those who get them, until they ask
    /// to see them, or stops that.
    pub(super) fn hide_attached(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.writing.along.hides_attached = match self.writing.along.hides_attached {
            Some(_) => None,
            None => {
                let reason = new_field("Reason (optional)", Field::Prose, &self.hooks, window, cx);
                // The text comes next.
                let write = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    this.composer.update(cx, |s, cx| s.focus(window, cx));
                };
                let _enter = on_enter(&reason, write, window, cx);
                Some(SpoilerDraft { reason, _enter })
            }
        };
        cx.notify();
    }

    /// Takes the files out of the composer again.
    pub(super) fn detach(&mut self) {
        self.writing.along.attached.clear();
        self.writing.along.hides_attached = None;
        self.writing.along.joins_attached = false;
    }

    /// Puts files picked, dropped on the conversation or pasted into the
    /// composer over its text, to go when that is sent.
    pub(super) fn attach_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if self.chat.read(cx).draft_key().is_none() || self.open.editing.is_some() {
            return;
        }
        for path in paths.iter().filter(|p| caelum_core::fs::is_file(p)) {
            if !self
                .writing
                .along
                .attached
                .iter()
                .any(|file| &file.path == path)
            {
                self.writing
                    .along
                    .attached
                    .push(Attached::new(path.clone(), cx));
            }
        }
        cx.notify();
    }

    /// Sends the attached files, the last one with `text` as its caption, or
    /// all as one message with that.
    pub(super) fn send_attached(
        &mut self,
        text: String,
        mentions: Vec<Member>,
        cx: &mut Context<Self>,
    ) {
        let attached = std::mem::take(&mut self.writing.along.attached);
        let mut files: Vec<_> = attached.into_iter().map(|file| file.path).collect();
        let hidden = self.writing.along.hides_attached.take();
        let spoiler = hidden.map(|draft| draft.reason.read(cx).value().trim().to_owned());
        let joined = std::mem::take(&mut self.writing.along.joins_attached) && files.len() > 1;
        let reply_to = self.writing.along.replying_to.take().map(|(id, _)| id);
        if joined {
            self.chat.update(cx, |chat, _| {
                chat.send_files(files, text, spoiler, reply_to, mentions)
            });
            return;
        }
        let Some(last) = files.pop() else { return };
        self.chat.update(cx, |chat, _| {
            for path in files {
                chat.send_file(path, String::new(), spoiler.clone(), None, Vec::new());
            }
            chat.send_file(last, text, spoiler, reply_to, mentions);
        });
    }

    /// Attaches what Paste would put in the composer when it is a file or a
    /// picture rather than text. Returns whether it did.
    pub(super) fn paste_attachment(&mut self, cx: &mut Context<Self>) -> bool {
        if self.open.editing.is_some() {
            return false;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        let mut paths = Vec::new();
        for entry in item.entries() {
            match entry {
                gpui::ClipboardEntry::ExternalPaths(external) => {
                    paths.extend(external.paths().iter().cloned());
                }
                gpui::ClipboardEntry::Image(image) => {
                    let dir = self.chat.read(cx).media_dir().join("pasted");
                    let name = format!(
                        "pasted-{}.{}",
                        chrono::Local::now().format("%Y%m%d-%H%M%S"),
                        image.format.extension()
                    );
                    let path = dir.join(name);
                    let written = caelum_core::fs::create_dir_all(&dir)
                        .and_then(|()| caelum_core::fs::write(&path, &image.bytes));
                    match written {
                        Ok(()) => paths.push(path),
                        Err(e) => self.chat.update(cx, |chat, cx| {
                            chat.error = Some(format!("Could not paste the picture: {e}"));
                            cx.notify();
                        }),
                    }
                }
                gpui::ClipboardEntry::String(_) => {}
            }
        }
        if paths.is_empty() {
            return false;
        }
        self.attach_paths(&paths, cx);
        true
    }

    /// Asks where to save a message's attachment, then saves it there. On
    /// Android, where nothing asks, it goes to the downloads.
    pub(super) fn save(&mut self, message: &Message, cx: &mut Context<Self>) {
        let Some(attachment) = &message.attachment else {
            return;
        };
        if self.hooks.save_download.is_some() {
            let id = message.id.clone();
            let name = attachment.name.clone();
            self.chat.update(cx, |chat, cx| match chat.staging_path() {
                Ok(path) => {
                    self.platform.downloads.insert(path.clone(), name);
                    chat.save_media(id, path, false);
                }
                Err(e) => {
                    chat.error = Some(format!("Could not save the file: {e}"));
                    cx.notify();
                }
            });
            return;
        }
        let directory = crate::downloads_directory();
        let Some(target) = self.chat.read(cx).draft_key() else {
            return;
        };
        let event_id = message.event_id.clone();
        let picked = cx.prompt_for_new_path(&directory, Some(&attachment.name));
        let id = message.id.clone();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = picked.await {
                let _ = this.update(cx, |this, cx| {
                    this.chat.update(cx, |chat, cx| {
                        if chat.draft_key().as_ref() == Some(&target)
                            && event_id.as_ref().is_none_or(|event| {
                                chat.active_timeline().is_some_and(|t| {
                                    t.messages()
                                        .iter()
                                        .any(|m| m.id == id && m.event_id.as_ref() == Some(event))
                                })
                            })
                        {
                            chat.save_media(id, path, false);
                        } else {
                            chat.set_notice("Chat changed. File not saved.".into(), cx);
                        }
                    });
                });
            }
        })
        .detach();
    }

    /// A file is saved: tells the user, once on Android it is in the
    /// downloads.
    pub(super) fn saved(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.media_saved(&path, cx) {
            return;
        }
        let (Some(name), Some(publish)) = (
            self.platform.downloads.remove(&path),
            self.hooks.save_download.clone(),
        ) else {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.chat
                .update(cx, |chat, cx| chat.set_notice(format!("Saved {name}"), cx));
            return;
        };
        let published = cx.background_executor().spawn(async move {
            let result = publish(&path, &name);
            let _ = caelum_core::fs::remove_file(&path);
            result.map(|place| format!("Saved {name} to {place}"))
        });
        cx.spawn(async move |this, cx| {
            let result = published.await;
            let _ = this.update(cx, |this, cx| {
                this.chat.update(cx, |chat, cx| match result {
                    Ok(notice) => chat.set_notice(notice, cx),
                    Err(e) => {
                        chat.error = Some(format!("Could not save the file: {e}"));
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }

    /// Shows a picture or video over the window, or opens a video in
    /// another app where Caelum has no player.
    pub(super) fn open_attachment(
        &mut self,
        message: &Message,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picture = message
            .attachment
            .as_ref()
            .is_some_and(|a| a.kind == AttachmentKind::Image);
        if picture || self.hooks.video.is_some() {
            self.view_media(message, window, cx);
        } else {
            self.open_media(message, cx);
        }
    }
}
