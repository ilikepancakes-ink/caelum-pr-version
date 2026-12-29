// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The menu of a message: quick reactions, and what can be done with it.

use caelum_core::{MessageKind, MessageState, Protocol, ReportTarget, RoomCommand};
use gpui::{
    Bounds, Context, IntoElement, ParentElement as _, Pixels, Point, SharedString, Styled as _,
    Window, div,
};

use super::open::MenuPage;
use super::{CaelumApp, MenuKind, emoji};
use crate::icons::{Icon, icon};
use crate::motion::HoverFadeExt as _;
use crate::theme::{Palette, Type as _};
use crate::widgets::{Button, MenuItem, target_size};
use crate::zoom::px;

/// The reactions offered on a selected message.
pub(super) const QUICK_REACTIONS: [&str; 6] = ["👍", "❤️", "😂", "🎉", "😮", "😢"];

impl CaelumApp {
    pub(super) fn delete(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.chat
            .update(cx, |chat, _| chat.delete_message(id.clone()));
        if self.open.editing.as_ref() == Some(&id) {
            self.cancel_editing(window, cx);
        }
        self.close_message_menu(cx);
    }

    /// Opens a message's menu at `at`, as a right click or a held touch
    /// asks.
    pub(super) fn open_message_menu(
        &mut self,
        id: String,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.selected = Some(id);
        self.open.jumped = None;
        self.open.menu_page = MenuPage::Choices;
        self.open.emoji = None;
        self.open.menu = Some((MenuKind::Message, Bounds::new(at, Default::default())));
        cx.notify();
    }

    pub(super) fn close_message_menu(&mut self, cx: &mut Context<Self>) {
        if self
            .open
            .menu
            .is_some_and(|(kind, _)| kind == MenuKind::Message)
        {
            self.open.menu = None;
        }
        self.open.menu_page = MenuPage::Choices;
        cx.notify();
    }

    /// Whether `id`'s menu is open.
    pub(super) fn menu_open_for(&self, id: &str) -> bool {
        self.open
            .menu
            .is_some_and(|(kind, _)| kind == MenuKind::Message)
            && self.selected.as_deref() == Some(id)
    }

    /// Shows the custom emoji of a message, the pictures in its text and that
    /// of the page it links to.
    pub(super) fn show_pictures_of(
        &mut self,
        message: &caelum_core::Message,
        cx: &mut Context<Self>,
    ) {
        self.chat
            .update(cx, |chat, _| chat.show_pictures_of(message));
        self.messages.remeasure(|m| m.id == message.id);
        cx.notify();
    }

    pub(super) fn react(&mut self, id: String, key: String, cx: &mut Context<Self>) {
        self.chat
            .update(cx, |chat, _| chat.toggle_reaction(id.clone(), key));
        self.close_message_menu(cx);
    }

    /// Translates a message's text on the device, into the language
    /// the user chose, and shows it under the message; a problem is
    /// shown as an error. The text goes nowhere else.
    pub(super) fn translate_message(&mut self, id: String, text: String, cx: &mut Context<Self>) {
        let Some(translate) = self.hooks.translate.clone() else {
            return;
        };
        let target = self.chat.read(cx).language().code().to_owned();
        self.translations.insert(id.clone(), None);
        cx.notify();
        let done = translate(text, target);
        cx.spawn(async move |this, cx| {
            let answer = done.recv().await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(Ok(translated)) => {
                    this.translations.insert(id, Some(translated));
                    cx.notify();
                }
                Ok(Err(problem)) => {
                    this.translations.remove(&id);
                    this.chat.update(cx, |chat, cx| {
                        chat.error = Some(problem);
                        cx.notify();
                    });
                }
                Err(_) => {
                    this.translations.remove(&id);
                    this.chat.update(cx, |chat, cx| {
                        chat.error = Some("This message could not be translated.".into());
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    /// The menu of the message [`Self::selected`]: quick reactions, then
    /// what can be done with it; or, once Delete was chosen, whether to.
    pub(super) fn message_menu(&self, cx: &Context<Self>) -> Vec<MenuItem> {
        let palette = Palette::get(cx);
        let mut items = Vec::new();
        let Some(message) = self
            .selected
            .as_ref()
            .and_then(|id| self.messages.find(id))
            .cloned()
        else {
            return items;
        };
        let features = self.chat.read(cx).features();
        // In a room the user only reads, there is nobody to tell anything.
        let visits = self.chat.read(cx).visits();
        let entity = cx.entity();
        // Leaves the menu open, as for asking before deleting.
        let stay = |act: fn(&mut Self, &mut Context<Self>)| {
            let entity = entity.clone();
            move |_: &mut Window, cx: &mut gpui::App| {
                entity.update(cx, |this, cx| {
                    act(this, cx);
                    cx.notify();
                })
            }
        };
        if self.open.menu_page == MenuPage::Deletion {
            items.push(MenuItem::Element(
                div()
                    .px_2()
                    .py_1()
                    .t_small()
                    .text_color(palette.muted_foreground)
                    .child("Delete this message for everyone?")
                    .into_any_element(),
            ));
            let id = message.id.clone();
            items.push(MenuItem::danger(
                format!("confirm-delete-{}", message.id),
                Icon::Trash2,
                "Delete",
                self.menu_action(cx, move |this, window, cx| {
                    this.delete(id.clone(), window, cx)
                }),
            ));
            items.push(MenuItem::action(
                format!("cancel-delete-{}", message.id),
                Icon::X,
                "Cancel",
                stay(|this, _| this.open.menu_page = MenuPage::Choices),
            ));
            return items;
        }
        if self.open.menu_page == MenuPage::Reactions && !message.reactions.is_empty() {
            items.push(MenuItem::action(
                format!("reactions-back-{}", message.id),
                Icon::ChevronLeft,
                "Back",
                stay(|this, _| this.open.menu_page = MenuPage::Choices),
            ));
            items.push(MenuItem::Separator);
            items.extend(self.who_reacted(&message, &palette, cx));
            return items;
        }
        // What the icons and words beside its text say in a tooltip, which a
        // phone does not have.
        let failed = message.state == MessageState::Failed;
        let about = message
            .doubt
            .map(|doubt| super::message::doubt_text(doubt, message.own).to_owned())
            .into_iter()
            .chain(message.failure.clone().filter(|_| failed));
        for text in about {
            items.push(MenuItem::Element(
                div()
                    .max_w(px(280.))
                    .px_2()
                    .py_1()
                    .t_small()
                    .text_color(palette.muted_foreground)
                    .child(text)
                    .into_any_element(),
            ));
        }
        if failed && message.own && features.resends {
            let id = message.id.clone();
            items.push(MenuItem::action(
                format!("resend-{}", message.id),
                Icon::RotateCw,
                "Try again",
                self.menu_action(cx, move |this, _, cx| {
                    this.chat
                        .update(cx, |chat, _| chat.resend_message(id.clone()))
                }),
            ));
        }
        if features.reactions {
            let hover = palette.accent;
            let reaction = |id: SharedString, label: SharedString| {
                Button::new(gpui::ElementId::Name(id))
                    .accessibility_label(label)
                    .flex()
                    // Narrower than a touch target's height where the menu
                    // has no room for all of them.
                    .min_w_0()
                    .items_center()
                    .justify_center()
                    .size(target_size(32.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover_fade(gpui::transparent_black(), hover)
            };
            let mut row = div().flex().items_center().justify_between().gap(px(2.));
            for key in QUICK_REACTIONS {
                let (id, entity) = (message.id.clone(), entity.clone());
                row = row.child(
                    reaction(
                        format!("react-{}-{key}", message.id).into(),
                        format!("React {key}").into(),
                    )
                    // layout: the emoji is a picture
                    .text_xl()
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |this, cx| this.react(id.clone(), key.to_owned(), cx))
                    })
                    .child(key),
                );
            }
            let (id, entity) = (message.id.clone(), entity.clone());
            row = row.child(
                reaction(
                    format!("react-more-{}", message.id).into(),
                    "More reactions".into(),
                )
                .on_click(move |_, window, cx| {
                    entity.update(cx, |this, cx| {
                        this.close_message_menu(cx);
                        this.toggle_emoji(emoji::EmojiTarget::Reaction(id.clone()), window, cx)
                    })
                })
                .child(icon(
                    Icon::FaceSlightlySmilingPlus,
                    18.,
                    palette.foreground,
                )),
            );
            items.push(MenuItem::Element(row.into_any_element()));
            items.push(MenuItem::Separator);
        }
        if self.answers(cx) {
            let message = message.clone();
            items.push(MenuItem::action(
                format!("reply-{}", message.id),
                Icon::Reply,
                "Reply",
                self.menu_action(cx, move |this, window, cx| {
                    this.reply_to(&message, window, cx)
                }),
            ));
        }
        if let Some((root, label)) = self.thread_from(&message, cx) {
            items.push(MenuItem::action(
                format!("reply-in-thread-{}", message.id),
                Icon::MessagesSquare,
                label,
                self.menu_action(cx, move |this, window, cx| {
                    this.answer_in_thread(root.clone(), window, cx)
                }),
            ));
        }
        if !message.reactions.is_empty() {
            items.push(MenuItem::action(
                format!("who-reacted-{}", message.id),
                Icon::Users,
                "Who reacted",
                stay(|this, _| this.open.menu_page = MenuPage::Reactions),
            ));
        }
        let editable = matches!(message.kind, MessageKind::Text | MessageKind::Emote)
            && message.attachment.is_none()
            && message.poll.is_none()
            && message.place().is_none()
            && message.state != MessageState::Sending;
        if message.own && features.edits && editable && !self.messages.past {
            let message = message.clone();
            items.push(MenuItem::action(
                format!("edit-{}", message.id),
                Icon::Pencil,
                self.chat.read(cx).t(crate::i18n::Str::Edit),
                self.menu_action(cx, move |this, window, cx| {
                    this.start_editing(&message, window, cx)
                }),
            ));
        }
        // The text as it reads, where the platform cannot select it.
        if !message.body.trim().is_empty()
            && message.poll.is_none()
            && matches!(
                message.kind,
                MessageKind::Text | MessageKind::Notice | MessageKind::Emote
            )
        {
            let text = match message.kind {
                MessageKind::Emote => format!("* {} {}", message.sender_name, message.body),
                _ => message.body.clone(),
            };
            items.push(MenuItem::action(
                format!("copy-{}", message.id),
                Icon::Copy,
                self.chat.read(cx).t(crate::i18n::Str::CopyText),
                self.menu_action(cx, move |_, _, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()))
                }),
            ));
        }
        // Translating it on the device, where the platform can.
        if self.hooks.translate.is_some()
            && !message.body.trim().is_empty()
            && message.poll.is_none()
            && matches!(
                message.kind,
                MessageKind::Text | MessageKind::Notice | MessageKind::Emote
            )
        {
            let text = message.body.clone();
            let message_id = message.id.clone();
            items.push(MenuItem::action(
                format!("translate-{}", message.id),
                Icon::Globe,
                self.chat.read(cx).t(crate::i18n::Str::Translate),
                self.menu_action(cx, move |this, _, cx| {
                    this.translate_message(message_id.clone(), text.clone(), cx)
                }),
            ));
        }
        let sent = matches!(
            message.state,
            MessageState::Sent | MessageState::Delivered | MessageState::Read
        );
        let link = self.chat.read(cx).link_to_message(&message);
        if let Some(link) = link.filter(|_| sent && message.kind != MessageKind::Redacted) {
            items.push(MenuItem::action(
                format!("copy-link-{}", message.id),
                Icon::Link,
                "Copy link",
                self.menu_action(cx, move |this, _, cx| this.copy_link(&link, cx)),
            ));
        }
        if self.chat.read(cx).has_history(&message) {
            let message = message.clone();
            items.push(MenuItem::action(
                format!("history-{}", message.id),
                Icon::ClockArrowLeft,
                "Edit history",
                self.menu_action(cx, move |this, _, cx| {
                    this.chat
                        .update(cx, |chat, cx| chat.show_revisions(message.clone(), cx))
                }),
            ));
        }
        if self.chat.read(cx).hides_emoji_of(&message) {
            let pictures = message
                .formatted_texts()
                .any(|rich| rich.picture_keys().next().is_some());
            let message = message.clone();
            items.push(MenuItem::action(
                format!("show-emoji-{}", message.id),
                Icon::Image,
                if pictures {
                    "Show pictures"
                } else {
                    "Show custom emoji"
                },
                self.menu_action(cx, move |this, _, cx| this.show_pictures_of(&message, cx)),
            ));
        }
        // A copy of a sent message, text, file or poll, to another
        // conversation.
        let forwardable = matches!(
            message.kind,
            MessageKind::Text | MessageKind::Notice | MessageKind::Emote
        ) && message
            .place()
            .is_none_or(|place| place.live_until.is_none())
            && (self.chat.read(cx).capabilities().forwards_stickers
                || !message.attachment.as_ref().is_some_and(|a| a.sticker))
            && (message.attachment.is_some() || !message.body.trim().is_empty())
            && !matches!(message.state, MessageState::Sending | MessageState::Failed);
        if forwardable {
            let id = message.id.clone();
            items.push(MenuItem::action(
                format!("forward-{}", message.id),
                Icon::Forward,
                "Forward",
                self.menu_action(cx, move |this, window, cx| {
                    this.start_forward(id.clone(), window, cx)
                }),
            ));
        }
        // The pack of a contact's sticker, unless it is known to be there.
        let pack = message
            .attachment
            .as_ref()
            .and_then(|a| a.sticker_pack.clone());
        if let Some(pack) = pack.filter(|pack| {
            let chat = self.chat.read(cx);
            !message.own
                && chat.capabilities().own_stickers
                && !chat.image_packs().iter().any(|known| known.id == *pack)
        }) {
            let id = message.id.clone();
            items.push(MenuItem::action(
                format!("add-pack-{}", message.id),
                Icon::Sticker,
                "Add sticker pack",
                self.menu_action(cx, move |this, _, cx| {
                    this.chat.update(cx, |chat, _| {
                        chat.add_sticker_pack(id.clone(), pack.clone())
                    })
                }),
            ));
        }
        // Android has no dialog to ask where; it saves to the downloads.
        let can_save = self.hooks.save_download.is_some() || !cfg!(target_os = "android");
        if message.attachment.is_some() && can_save && message.state != MessageState::Sending {
            let files = std::iter::once(message.clone()).chain(message.further_files());
            for (file, n) in files.zip(1..) {
                let label = match &file.attachment {
                    // Its name may give away what it shows.
                    Some(_)
                        if !message.more_files.is_empty() && self.chat.read(cx).covers(&file) =>
                    {
                        format!("Save file {n}")
                    }
                    Some(attachment) if !message.more_files.is_empty() => {
                        format!("Save {}", attachment.name)
                    }
                    _ => "Save".to_owned(),
                };
                items.push(MenuItem::action(
                    format!("save-{}", file.id),
                    Icon::Download,
                    label,
                    self.menu_action(cx, move |this, _, cx| this.save(&file, cx)),
                ));
            }
        }
        // A GIF someone linked can be saved to send again from the
        // GIF tab, as one picked there can.
        if let Some(link) = message
            .body
            .split_whitespace()
            .find_map(caelum_core::gifs::gif_link)
            .map(str::to_owned)
        {
            let saved = self.chat.read(cx).gif_saved(&link);
            items.push(MenuItem::action(
                format!("save-gif-{}", message.id),
                Icon::Star,
                if saved {
                    "Remove from saved GIFs"
                } else {
                    "Save GIF"
                },
                self.menu_action(cx, move |this, _, cx| {
                    this.toggle_saved_gif(
                        caelum_core::gifs::Gif {
                            slug: String::new(),
                            title: "GIF from link".into(),
                            preview_url: link.clone(),
                            url: link.clone(),
                            width: 0,
                            height: 0,
                        },
                        cx,
                    )
                }),
            ));
        }
        // Pinning, for those the room lets, reporting others' messages
        // (Matrix), and deleting them for moderators.
        let (can_pin, pinned, room_id, protocol, moderates) = {
            let chat = self.chat.read(cx);
            let details = chat
                .active_conversation
                .as_ref()
                .and_then(|id| chat.active().and_then(|a| a.details.get(id)));
            let room = details.and_then(|d| d.room.as_ref());
            (
                room.is_some_and(|r| r.can_pin),
                room.is_some_and(|r| {
                    message
                        .event_id
                        .as_ref()
                        .is_some_and(|id| r.pinned.contains(id))
                }),
                chat.active_conversation.clone(),
                chat.active().map(|a| a.protocol),
                room.is_some_and(|r| r.can_delete_others()),
            )
        };
        if let Some(event_id) = message.event_id.clone().filter(|_| can_pin && sent) {
            items.push(MenuItem::action(
                format!("pin-{}", message.id),
                if pinned { Icon::PinOff } else { Icon::Pin },
                if pinned { "Unpin" } else { "Pin" },
                self.menu_action(cx, move |this, _, cx| {
                    let event_id = event_id.clone();
                    this.chat.update(cx, |chat, _| {
                        chat.send_open(|conversation| RoomCommand::SetPinned {
                            conversation,
                            event_id,
                            pinned: !pinned,
                        })
                    });
                }),
            ));
        }
        // A Matrix message by its event ID; an XMPP one by the id the
        // backend knows it by, as XMPP reports block its sender too.
        let report_id = match protocol {
            Some(Protocol::Matrix) => message.event_id.clone(),
            Some(Protocol::Xmpp) => Some(message.id.clone()),
            None => None,
        };
        let deletable = (message.own || moderates)
            && features.deletes
            && message.state != MessageState::Sending
            && message.kind != MessageKind::Redacted;
        let report = report_id
            .zip(room_id)
            .filter(|_| !visits && !message.own && message.state != MessageState::Sending);
        if (report.is_some() || deletable)
            && items
                .last()
                .is_some_and(|i| !matches!(i, MenuItem::Separator))
        {
            items.push(MenuItem::Separator);
        }
        if let Some((event_id, conversation)) = report {
            let sender = message.sender_name.clone();
            items.push(MenuItem::action(
                format!("report-{}", message.id),
                Icon::Flag,
                "Report",
                self.menu_action(cx, move |this, window, cx| {
                    this.start_report(
                        ReportTarget::Message {
                            conversation: conversation.clone(),
                            event_id: event_id.clone(),
                        },
                        sender.clone(),
                        window,
                        cx,
                    )
                }),
            ));
        }
        // Moderators delete others' messages too, which they can give a
        // reason for.
        if deletable && !message.own {
            let message = message.clone();
            items.push(MenuItem::danger(
                format!("delete-{}", message.id),
                Icon::Trash2,
                "Delete…",
                self.menu_action(cx, move |this, window, cx| {
                    this.start_deleting(&message, window, cx)
                }),
            ));
        } else if deletable {
            items.push(MenuItem::danger(
                format!("delete-{}", message.id),
                Icon::Trash2,
                "Delete…",
                stay(|this, _| this.open.menu_page = MenuPage::Deletion),
            ));
        }
        if items
            .last()
            .is_some_and(|i| matches!(i, MenuItem::Separator))
        {
            items.pop();
        }
        items
    }
}
