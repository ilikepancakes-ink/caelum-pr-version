// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Writing messages: the composer's text and drafts, replies, edits,
//! mentions and emoji shortcodes.

use gpui::{
    AnyElement, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div,
};

use super::{BELOW_TIMELINE, emoji};
use crate::i18n::{t, tr};
use crate::icons::{Icon, icon};
use crate::motion::{HoverFade, HoverFadeExt as _};
use crate::state::{LinkPreview, ShownLink, page_link};
use crate::theme::space;
use crate::theme::{Palette, Type as _};
use crate::widgets::{
    Anchor, Button, avatar, bare_text_field, composer_field, icon_button_in, room_for_handles,
    selectable_in_order, target_size, with_tooltip,
};
use crate::zoom::px;

use caelum_core::markup::marked_spoilers;
use caelum_core::{
    AttachmentKind, ConversationKind, Member, Message, MessageKind, MessageState, PreviewSource,
    ReplyPreview,
};
use gpui::{Context, Window};
use gpui_base::input;

use super::content::host_of;
use super::files::{Attached, TILE};
use super::{CaelumApp, MenuKind, TYPING_IDLE};
use crate::{mention, shortcode};

/// What a ":name" being typed may mean, as the composer offers it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ShortcodeChoice {
    /// An emoji of Unicode's, by the shortcode that found it.
    Emoji {
        emoji: &'static str,
        code: String,
        name: String,
    },
    /// A custom emoji of a pack, written as its ":shortcode:".
    Custom {
        pack_name: String,
        shortcode: String,
        key: String,
    },
    /// A sticker of a pack, sent on its own.
    Sticker {
        pack: String,
        pack_name: String,
        shortcode: String,
        key: String,
    },
}

impl CaelumApp {
    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let body = self.composer.read(cx).value().trim().to_string();
        if body.is_empty() && (self.along.attached.is_empty() || self.open.editing.is_some()) {
            return;
        }
        // A ":sob:" pasted in, or finished where it was not turned into
        // its emoji as it was typed, goes as the emoji. A custom emoji
        // keeps its shortcode, for the backend to send as its picture.
        let body = shortcode::expand(&body, &self.custom_emoji_names(cx));
        self.open.shortcode_at = None;
        if let Some(id) = self.open.editing.take() {
            let unchanged = self
                .messages
                .shown
                .iter()
                .any(|m| m.id == id && m.source() == body);
            if !unchanged {
                self.chat.update(cx, |chat, _| chat.edit_message(id, body));
            }
            self.chat.update(cx, |chat, _| chat.set_typing(false));
            let draft = self.editing_draft.take().unwrap_or_default();
            self.set_composer(draft, window, cx);
            self.open.mention_at = None;
            cx.notify();
            return;
        }
        let link = self.draft_link(cx);
        let preview = self
            .open
            .preview
            .take()
            .filter(|url| Some(url) == link.as_ref());
        let mentions = mention::still_mentioned(&body, &std::mem::take(&mut self.along.mentions));
        self.open.mention_at = None;
        if self.along.attached.is_empty() {
            let reply_to = self.along.replying_to.take().map(|(id, _)| id);
            self.chat.update(cx, |chat, _| {
                chat.send_text(body, reply_to, mentions, preview)
            });
        } else {
            self.send_attached(body, mentions, cx);
        }
        self.composer
            .update(cx, |s, cx| s.set_value("", window, cx));
        if let Some(key) = self.composer_target.clone() {
            self.chat.update(cx, |chat, _| chat.set_draft(key, ""));
        }
        self.messages.jump_to_end();
    }

    /// Whether the composer has focus and, where there is an on-screen
    /// keyboard, that is open too. Focus alone would open it again.
    fn typing_in_composer(&self, window: &Window, cx: &gpui::App) -> bool {
        let keyboard = self.hooks.keyboard_height.is_none() || self.hooks.keyboard_height() > 0.;
        keyboard && self.composer.read(cx).focus_handle(cx).is_focused(window)
    }

    /// Puts `text` in the composer, with the cursor after it.
    pub(super) fn set_composer(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_for_packs(&text, cx);
        let end = text.len();
        self.composer.update(cx, |s, cx| {
            s.set_value(text, window, cx);
            s.set_selected_range(end..end, cx);
        });
    }

    /// The text the composer holds for its conversation: while an own
    /// message is edited, what it held before.
    pub(super) fn written(&self, cx: &gpui::App) -> String {
        match &self.editing_draft {
            Some(draft) => draft.clone(),
            None => self.composer.read(cx).value().to_string(),
        }
    }

    /// Keeps the composer's text as the draft of its conversation.
    pub(super) fn save_draft(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.composer_target.clone() {
            let written = self.written(cx);
            self.chat
                .update(cx, |chat, _| chat.set_draft(key, &written));
        }
    }

    /// Once another conversation or thread is open, keeps what was written
    /// in the one before and brings back what was written in this one.
    pub(super) fn follow_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.chat.read(cx).draft_key();
        if target == self.composer_target {
            return;
        }
        self.cancel_recording(cx);
        self.save_draft(cx);
        self.open.editing = None;
        self.open.preview = None;
        self.open.poll = None;
        self.open.location = None;
        self.editing_draft = None;
        self.open.mention_at = None;
        self.open.shortcode_at = None;
        self.open.asked_packs = false;
        let along = std::mem::take(&mut self.along);
        let from = self.composer_target.take();
        self.along = self.set_aside.swap(along, from, target.as_ref());
        let chat = self.chat.read(cx);
        self.set_aside
            .keep(|account| chat.account(account).is_some());
        let restored = target
            .as_ref()
            .and_then(|key| self.chat.read(cx).draft(key))
            .unwrap_or_default()
            .to_owned();
        self.composer_target = target;
        self.set_composer(restored, window, cx);
        // The empty composer says where the message goes.
        let hint = {
            let chat = self.chat.read(cx);
            let name = chat
                .active()
                .zip(chat.active_conversation.as_ref())
                .and_then(|(account, id)| account.conversations.get(id))
                .map(|c| c.name.clone());
            match (chat.thread.is_some(), name) {
                (true, _) => t("write-thread").to_owned(),
                (false, Some(name)) if !name.is_empty() => tr!("write-message-to", name = name),
                _ => t("write-message").to_owned(),
            }
        };
        self.composer
            .update(cx, |s, cx| s.set_placeholder(hint, window, cx));
        // Here, as a notification opens a conversation without a click in
        // the list, and so does joining a room.
        self.load_members(cx);
        self.fill_details(window, cx);
        cx.notify();
    }

    /// Puts an own message's text in the composer to correct it.
    pub(super) fn start_editing(
        &mut self,
        message: &Message,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open.poll = None;
        self.open.location = None;
        if self.editing_draft.is_none() {
            self.editing_draft = Some(self.composer.read(cx).value().to_string());
        }
        self.open.editing = Some(message.id.clone());
        // An action keeps its command, so it stays one.
        let body = match message.kind {
            MessageKind::Emote => format!("/me {}", message.source()),
            _ => message.source(),
        };
        // Setting the text does not count as typing it.
        self.ask_for_packs(&body, cx);
        self.composer
            .update(cx, |s, cx| s.set_value(body, window, cx));
        self.close_message_menu(cx);
        self.composer.update(cx, |s, cx| s.focus(window, cx));
    }

    pub(super) fn cancel_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.editing.take().is_some() {
            let draft = self.editing_draft.take().unwrap_or_default();
            self.set_composer(draft, window, cx);
        }
        cx.notify();
    }

    /// Reports typing while the composer has text, until a pause, in
    /// group chats looks up the members an "@name" may mean, and offers
    /// the emoji and stickers a ":name" may mean.
    pub(super) fn composer_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let composer = self.composer.read(cx);
            (composer.value().to_string(), composer.cursor())
        };
        let chat = self.chat.read(cx);
        let group = chat
            .active()
            .zip(chat.active_conversation.as_ref())
            .and_then(|(account, id)| account.conversations.get(id))
            .is_some_and(|c| c.kind == ConversationKind::Group);
        let found = if group {
            mention::query_at(&text, cursor)
        } else {
            None
        };
        let at = found.as_ref().map(|(range, _)| range.start);
        if self.open.mention_dismissed.is_some() && self.open.mention_dismissed != at {
            self.open.mention_dismissed = None;
        }
        let found = found.filter(|_| self.open.mention_dismissed.is_none());
        if let Some((_, query)) = &found
            && self.open.mention_at.as_ref().map(|(_, q)| q) != Some(query)
        {
            let query = query.clone();
            self.open.mention_chosen = 0;
            self.chat.update(cx, |chat, _| chat.find_members(query));
        }
        self.open.mention_at = found;
        self.follow_shortcode(&text, cursor, window, cx);
        cx.notify();
        let typing = !text.trim().is_empty();
        self.chat.update(cx, |chat, _| chat.set_typing(typing));
        self.open.typing_idle = typing.then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TYPING_IDLE).await;
                let _ = this.update(cx, |this, cx| {
                    this.chat.update(cx, |chat, _| chat.set_typing(false));
                });
            })
        });
    }

    /// The members found for the "@name" being typed.
    pub(super) fn mention_choices(&self, cx: &gpui::App) -> Vec<Member> {
        self.open
            .mention_at
            .as_ref()
            .map(|(_, query)| self.chat.read(cx).member_matches(query).to_vec())
            .unwrap_or_default()
    }

    /// The one of them that Enter and Tab pick.
    pub(super) fn chosen_mention(&self, cx: &gpui::App) -> Option<Member> {
        let choices = self.mention_choices(cx);
        let last = choices.len().checked_sub(1)?;
        choices.into_iter().nth(self.open.mention_chosen.min(last))
    }

    /// Chooses the member below the chosen one, or above it. Returns whether
    /// any show.
    fn step_mention(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let count = self.mention_choices(cx).len();
        if count == 0 {
            return false;
        }
        let at = self.open.mention_chosen.min(count - 1);
        let by = if down { 1 } else { count - 1 };
        self.open.mention_chosen = (at + by) % count;
        cx.notify();
        true
    }

    /// Closes the list of members until another "@name" is typed. Returns
    /// whether it was open.
    fn dismiss_mentions(&mut self, cx: &mut Context<Self>) -> bool {
        if self.mention_choices(cx).is_empty() {
            return false;
        }
        self.open.mention_dismissed = self.open.mention_at.take().map(|(range, _)| range.start);
        cx.notify();
        true
    }

    /// Puts `member`'s name in place of the "@name" being typed, to
    /// mention them when the message is sent.
    pub(super) fn pick_mention(
        &mut self,
        member: Member,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((range, _)) = self.open.mention_at.take() else {
            return;
        };
        let name = format!("{} ", member.name);
        self.composer.update(cx, |composer, cx| {
            composer.set_selected_range(range, cx);
            composer.replace(name, window, cx);
            composer.focus(window, cx);
        });
        if !self.along.mentions.iter().any(|m| m.id == member.id) {
            self.along.mentions.push(member);
        }
        cx.notify();
    }

    /// The names of the custom emoji the open conversation can use.
    fn custom_emoji_names(&self, cx: &gpui::App) -> Vec<String> {
        self.chat
            .read(cx)
            .image_packs()
            .iter()
            .flat_map(|pack| &pack.images)
            .filter(|image| image.emoticon)
            .map(|image| image.shortcode.clone())
            .collect()
    }

    /// Asks for the conversation's packs, once, when `text` has a ":name:" or
    /// one being typed: whether that is a custom emoji of theirs has to be
    /// known as it is sent.
    fn ask_for_packs(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.open.asked_packs || self.chat.read(cx).image_packs_listed() {
            return;
        }
        let named = !caelum_core::shortcode::finished(text, |_, _| Some(())).is_empty();
        if named || shortcode::query_at(text, text.len()).is_some() {
            self.open.asked_packs = true;
            self.chat.update(cx, |chat, _| chat.list_image_packs());
        }
    }

    /// Follows the ":name" being typed: offers what it may mean, and
    /// turns a finished ":name:" for an emoji of Unicode's into it.
    fn follow_shortcode(
        &mut self,
        text: &str,
        cursor: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_for_packs(text, cx);
        let found = shortcode::query_at(text, cursor);
        let at = found.as_ref().map(|(range, _)| range.start);
        if self.open.shortcode_dismissed.is_some() && self.open.shortcode_dismissed != at {
            self.open.shortcode_dismissed = None;
        }
        let found = found.filter(|_| self.open.shortcode_dismissed.is_none());
        if found.is_some() {
            if self.picker.missing.is_none() {
                let draws = self.hooks.draws_emoji.as_deref();
                self.picker.missing = Some(crate::emoji_fonts::Missing::find(draws, window, cx));
            }
            if self.open.shortcode_at.as_ref().map(|(_, q)| q) != found.as_ref().map(|(_, q)| q) {
                self.open.shortcode_chosen = 0;
            }
        }
        self.open.shortcode_at = found;
        // The closing ":" of a ":name:" turns it into its emoji, unless a
        // custom emoji has that name. While the packs are still loading
        // that is not known yet, so it stays as typed and sending decides.
        // After this change has settled, as writing in the composer from
        // its own change would come back here.
        let packs_known = self.chat.read(cx).image_packs_listed()
            || !self.chat.read(cx).capabilities().image_packs;
        if packs_known
            && let Some((range, name)) = shortcode::finished_at(text, cursor)
            && let Some(emoji) = shortcode::unicode(&name)
            && !shortcode::is_custom(&name, &self.custom_emoji_names(cx))
        {
            let this = cx.entity();
            window.defer(cx, move |window, cx| {
                this.update(cx, |this, cx| {
                    this.turn_shortcode_into(range, &name, emoji, window, cx)
                });
            });
        }
    }

    /// Puts `emoji` where ":name:" stands in the composer, if it still
    /// does.
    fn turn_shortcode_into(
        &mut self,
        range: std::ops::Range<usize>,
        name: &str,
        emoji: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.composer.read(cx).value().to_string();
        if text.get(range.clone()) != Some(format!(":{name}:").as_str()) {
            return;
        }
        let cursor = self.composer.read(cx).cursor();
        self.composer.update(cx, |composer, cx| {
            composer.set_selected_range(range.clone(), cx);
            composer.replace(emoji, window, cx);
            if cursor > range.end {
                let at = cursor - (range.end - range.start) + emoji.len();
                composer.set_selected_range(at..at, cx);
            }
            composer.focus(window, cx);
        });
        cx.notify();
    }

    /// The emoji and stickers the ":name" being typed may mean, each as
    /// Discord lists them: emoji first, stickers after.
    pub(super) fn shortcode_choices(
        &self,
        cx: &gpui::App,
    ) -> (Vec<ShortcodeChoice>, Vec<ShortcodeChoice>) {
        let Some((_, query)) = &self.open.shortcode_at else {
            return (Vec::new(), Vec::new());
        };
        let query = query.to_lowercase();
        // How well a name fits: exact, then as it starts, then within it,
        // then in what the picture shows.
        let score = |code: &str, body: &str| -> Option<usize> {
            let code = code.to_lowercase();
            let body = body.to_lowercase();
            if code == query {
                Some(0)
            } else if code.starts_with(&query) {
                Some(1)
            } else if code.contains(&query)
                || code
                    .split(['_', '-', ' '])
                    .any(|word| word.starts_with(&query))
            {
                Some(2)
            } else if body.contains(&query) {
                Some(3)
            } else {
                None
            }
        };
        let chat = self.chat.read(cx);
        let mut emoji: Vec<(usize, usize, ShortcodeChoice)> = Vec::new();
        let mut stickers: Vec<(usize, usize, ShortcodeChoice)> = Vec::new();
        for pack in chat.image_packs() {
            for image in &pack.images {
                let Some(at) = score(&image.shortcode, &image.body) else {
                    continue;
                };
                if image.emoticon {
                    emoji.push((
                        at,
                        0,
                        ShortcodeChoice::Custom {
                            pack_name: pack.name.clone(),
                            shortcode: image.shortcode.clone(),
                            key: image.key.clone(),
                        },
                    ));
                }
                if image.sticker {
                    stickers.push((
                        at,
                        0,
                        ShortcodeChoice::Sticker {
                            pack: pack.id.clone(),
                            pack_name: pack.name.clone(),
                            shortcode: image.shortcode.clone(),
                            key: image.key.clone(),
                        },
                    ));
                }
            }
        }
        let drawn = crate::emoji_fonts::Missing::default();
        let missing = self.picker.missing.as_ref().unwrap_or(&drawn);
        for found in emojis::iter().filter(|e| missing.draws(e)) {
            let code = found
                .shortcodes()
                .filter_map(|code| score(code, found.name()).map(|at| (at, code)))
                .min();
            if let Some((at, code)) = code {
                emoji.push((
                    at,
                    1,
                    ShortcodeChoice::Emoji {
                        emoji: emoji::toned(found, chat.skin_tone(), missing),
                        code: code.to_owned(),
                        name: found.name().to_owned(),
                    },
                ));
            }
        }
        let take = |mut found: Vec<(usize, usize, ShortcodeChoice)>, most: usize| {
            found.sort_by_key(|(at, kind, _)| (*at, *kind));
            found.truncate(most);
            found.into_iter().map(|(_, _, choice)| choice).collect()
        };
        (take(emoji, 6), take(stickers, 4))
    }

    /// The one of them that Enter and Tab pick.
    pub(super) fn chosen_shortcode(&self, cx: &gpui::App) -> Option<ShortcodeChoice> {
        let (emoji, stickers) = self.shortcode_choices(cx);
        let choices: Vec<_> = emoji.into_iter().chain(stickers).collect();
        let last = choices.len().checked_sub(1)?;
        choices
            .into_iter()
            .nth(self.open.shortcode_chosen.min(last))
    }

    /// Chooses the emoji or sticker below the chosen one, or above it.
    /// Returns whether any show.
    fn step_shortcode(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let (emoji, stickers) = self.shortcode_choices(cx);
        let count = emoji.len() + stickers.len();
        if count == 0 {
            return false;
        }
        let at = self.open.shortcode_chosen.min(count - 1);
        let by = if down { 1 } else { count - 1 };
        self.open.shortcode_chosen = (at + by) % count;
        cx.notify();
        true
    }

    /// Closes the list of emoji until another ":name" is typed. Returns
    /// whether it was open.
    fn dismiss_shortcodes(&mut self, cx: &mut Context<Self>) -> bool {
        let (emoji, stickers) = self.shortcode_choices(cx);
        if emoji.is_empty() && stickers.is_empty() {
            return false;
        }
        self.open.shortcode_dismissed = self.open.shortcode_at.take().map(|(range, _)| range.start);
        cx.notify();
        true
    }

    /// Puts the chosen emoji in place of the ":name" being typed, or
    /// sends the chosen sticker.
    pub(super) fn pick_shortcode(
        &mut self,
        choice: ShortcodeChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((range, _)) = self.open.shortcode_at.take() else {
            return;
        };
        let at_end = range.end == self.composer.read(cx).value().len();
        let written = match &choice {
            ShortcodeChoice::Emoji { emoji, .. } => Some((*emoji).to_owned()),
            ShortcodeChoice::Custom { shortcode, .. } => Some(format!(":{shortcode}:")),
            ShortcodeChoice::Sticker { .. } => None,
        };
        self.composer.update(cx, |composer, cx| {
            composer.set_selected_range(range, cx);
            // A sticker goes on its own; what was typed around it stays.
            let text = match &written {
                Some(text) if at_end => format!("{text} "),
                Some(text) => text.clone(),
                None => String::new(),
            };
            composer.replace(text, window, cx);
            composer.focus(window, cx);
        });
        if let ShortcodeChoice::Sticker {
            pack, shortcode, ..
        } = choice
        {
            self.chat
                .update(cx, |chat, _| chat.send_sticker(pack, shortcode));
        }
        cx.notify();
    }

    pub(super) fn reply_to(
        &mut self,
        message: &Message,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open.editing.is_some() {
            self.cancel_editing(window, cx);
        }
        // The other names a message only until its conversation closes.
        let id = message.event_id.as_ref().unwrap_or(&message.id);
        self.along.replying_to = Some((
            id.clone(),
            ReplyPreview {
                id: Some(id.clone()),
                sent_ms: Some(message.timestamp_ms),
                sender_name: message.sender_name.clone(),
                body: message.preview(),
            },
        ));
        self.close_message_menu(cx);
        self.composer.update(cx, |s, cx| s.focus(window, cx));
    }

    /// The last message the user sent that can still be edited, for Up in
    /// an empty composer.
    pub(super) fn last_editable(&self, cx: &gpui::App) -> Option<Message> {
        let edits = self
            .chat
            .read(cx)
            .active()
            .is_some_and(|a| a.protocol.features().edits);
        if !edits {
            return None;
        }
        self.messages
            .shown
            .iter()
            .rev()
            .find(|m| {
                m.own
                    && matches!(m.kind, MessageKind::Text | MessageKind::Emote)
                    && m.attachment.is_none()
                    && m.poll.is_none()
                    && m.place().is_none()
                    && m.state != MessageState::Sending
            })
            .cloned()
    }

    /// The box messages are written in, with what is being replied to or
    /// edited above the text.
    pub(super) fn render_composer(
        &self,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let keyboard = self.hooks.keyboard_height();
        let focused = self.composer.read(cx).focus_handle(cx).is_focused(window);
        if let Some(poll) = &self.open.poll {
            return div()
                .flex_none()
                .px_4()
                .pt_1()
                .pb(px(16. + keyboard))
                .child(self.render_poll_editor(poll, palette, window, cx));
        }
        if let Some(draft) = &self.open.location {
            return div()
                .flex_none()
                .px_4()
                .pt_1()
                .pb(px(16. + keyboard))
                .child(self.render_location_editor(draft, palette, window, cx));
        }
        let input_row = if self.media.recording() {
            self.render_recording(palette, cx)
        } else {
            self.render_input_row(palette, window, cx)
        };
        let handles = room_for_handles(&self.composer, keyboard, window, cx);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .flex_none()
            .px_4()
            .pt_1()
            .pb(px(16. + handles + keyboard))
            .children(self.render_mentions(palette, cx))
            .children(self.render_shortcodes(palette, cx))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    // The handles of selected text hang out below: nothing
                    // clips them, and the outline, which GPUI would paint
                    // over what is inside, is behind them.
                    .border_1()
                    .child(
                        div()
                            .absolute()
                            .inset(gpui::px(-1.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(if focused {
                                palette.border_strong
                            } else {
                                palette.border
                            })
                            .bg(palette.field),
                    )
                    .children(self.render_reply_strip(palette, cx))
                    .children(self.render_edit_strip(palette, cx))
                    .children(self.render_attached(palette, window, cx))
                    .children(self.render_draft_link(palette, cx))
                    .child(input_row),
            )
    }

    fn render_input_row(
        &self,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editable_last = self.last_editable(cx);
        let anchor = Anchor::default();
        div()
            .flex()
            .items_end()
            .gap_1()
            .px_1()
            .py(px(4.))
            // A press beside the text is meant for it. The field and the
            // buttons take their own.
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if !window.default_prevented() {
                        this.composer.update(cx, |s, cx| s.focus(window, cx));
                        window.prevent_default();
                    }
                }),
            )
            .child(div().relative().child(anchor.mark()).child(icon_button_in(
                "attach",
                Icon::CirclePlus,
                20.,
                palette.muted_foreground,
                t("write-attach"),
                palette,
                cx.listener(move |this, _, _, cx| {
                    // Where the button is once the keyboard is gone, which
                    // this press closes: the menu follows it there.
                    let mut at = anchor.bounds();
                    at.origin.y += px(this.hooks.keyboard_height());
                    this.toggle_menu(MenuKind::Attach, at, cx)
                }),
            )))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    // As tall as the buttons beside it, so one line
                    // of text centers on their icons.
                    .min_h(target_size(32.))
                    .items_center()
                    // A file or picture on the clipboard is attached
                    // rather than pasted as text.
                    .capture_action(cx.listener(|this, _: &input::Paste, _, cx| {
                        if this.paste_attachment(cx) {
                            cx.stop_propagation();
                        }
                    }))
                    // With members to mention or emoji showing, the arrows
                    // choose one, Tab picks it and Esc closes the list.
                    // Otherwise Up in an empty composer edits the last
                    // message the user sent.
                    .capture_action(cx.listener(move |this, _: &input::MoveUp, window, cx| {
                        let empty = this.composer.read(cx).value().is_empty();
                        if this.step_shortcode(false, cx) || this.step_mention(false, cx) {
                            cx.stop_propagation();
                        } else if empty
                            && this.open.editing.is_none()
                            && let Some(message) = editable_last.clone()
                        {
                            this.start_editing(&message, window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &input::MoveDown, _, cx| {
                        if this.step_shortcode(true, cx) || this.step_mention(true, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &input::IndentInline, window, cx| {
                        if let Some(choice) = this.chosen_shortcode(cx) {
                            this.pick_shortcode(choice, window, cx);
                            cx.stop_propagation();
                        } else if let Some(member) = this.chosen_mention(cx) {
                            this.pick_mention(member, window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &input::Escape, _, cx| {
                        if this.dismiss_shortcodes(cx) || this.dismiss_mentions(cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .child(composer_field(&self.composer, palette, window, cx)),
            )
            .child(icon_button_in(
                "composer-emoji",
                Icon::FaceSlightlySmiling,
                20.,
                palette.muted_foreground,
                t("write-emoji"),
                palette,
                cx.listener(|this, _, window, cx| {
                    this.toggle_emoji(emoji::EmojiTarget::Composer, window, cx)
                }),
            ))
            // The press gives the button focus, which would close the
            // on-screen keyboard.
            .child(
                div()
                    .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                        this.open.sending_from_field = this.typing_in_composer(window, cx);
                    }))
                    .child(self.render_send(palette, cx)),
            )
            .into_any_element()
    }

    /// The button at the end of the composer. With nothing typed, it records
    /// a voice message instead.
    fn render_send(&self, palette: &Palette, cx: &Context<Self>) -> HoverFade<gpui_base::Button> {
        let written = !self.composer.read(cx).value().trim().is_empty()
            || (!self.along.attached.is_empty() && self.open.editing.is_none());
        let voice = self.hooks.audio.is_some() && self.open.editing.is_none() && !written;
        if voice {
            icon_button_in(
                "record",
                Icon::Mic,
                20.,
                palette.muted_foreground,
                t("write-record"),
                palette,
                cx.listener(|this, _, _, cx| this.start_recording(cx)),
            )
        } else if written {
            icon_button_in(
                "send",
                Icon::SendHorizontal,
                18.,
                palette.primary_foreground,
                t("write-send"),
                palette,
                cx.listener(|this, _, window, cx| {
                    this.send(window, cx);
                    if std::mem::take(&mut this.open.sending_from_field) {
                        this.composer.update(cx, |s, cx| s.focus(window, cx));
                    }
                }),
            )
            .colors(palette.primary, palette.primary_hover)
            .press(palette.primary_pressed)
        } else {
            // Nothing to send yet: the button rests.
            icon_button_in(
                "send",
                Icon::SendHorizontal,
                18.,
                palette.disabled,
                t("write-nothing"),
                palette,
                |_, _, _| {},
            )
            .cursor_default()
            .disabled(true)
        }
    }

    /// The members that fit the "@name" being typed.
    fn render_mentions(&self, palette: &Palette, cx: &Context<Self>) -> Option<gpui::Div> {
        let choices = self.mention_choices(cx);
        if choices.is_empty() {
            return None;
        }
        let chosen = self.open.mention_chosen.min(choices.len() - 1);
        let list = div()
            .flex()
            .flex_col()
            .children(choices.into_iter().enumerate().map(|(ix, member)| {
                // An XMPP occupant's address is just the room and nickname.
                let address = match member.is_everyone() {
                    true => Some(t("write-everyone").to_owned()),
                    false => (!member.id.ends_with(&format!("/{}", member.name)))
                        .then(|| member.id.clone()),
                };
                let rest = match ix == chosen {
                    true => palette.fill_selected,
                    false => gpui::transparent_black(),
                };
                Button::new(("mention", ix))
                    .accessibility_label(tr!("write-mention", name = member.name.as_str()))
                    .selected(ix == chosen)
                    .flex()
                    .items_center()
                    .justify_start()
                    .gap_2()
                    .w_full()
                    .px_2()
                    .py(px(6.))
                    .min_h(target_size(space::FIELD))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover_fade(rest, palette.fill_hover)
                    .child(avatar(
                        crate::widgets::Face::Person(&member.id),
                        &member.name,
                        24.,
                        palette,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .t_name()
                                    .text_color(palette.foreground)
                                    .child(member.name.clone()),
                            )
                            .children(address.map(|address| {
                                div()
                                    .truncate()
                                    .t_meta()
                                    .text_color(palette.muted_foreground)
                                    .child(address)
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_mention(member.clone(), window, cx)
                    }))
            }));
        Some(
            div()
                .p_1()
                .rounded(px(10.))
                .border_1()
                .border_color(palette.border)
                .bg(palette.elevated)
                .shadow(palette.popover_shadow())
                .child(list),
        )
    }

    /// The emoji and stickers that fit the ":name" being typed, as
    /// Discord lists them over the composer.
    fn render_shortcodes(&self, palette: &Palette, cx: &Context<Self>) -> Option<gpui::Div> {
        let (_, query) = self.open.shortcode_at.as_ref()?;
        let (emoji, stickers) = self.shortcode_choices(cx);
        if emoji.is_empty() && stickers.is_empty() {
            return None;
        }
        let chosen = self
            .open
            .shortcode_chosen
            .min(emoji.len() + stickers.len() - 1);
        let account = self.chat.read(cx).active();
        let heading = |text: String| {
            div()
                .px_2()
                .pt_1()
                .t_meta()
                .text_color(palette.muted_foreground)
                .child(text)
        };
        let row = |ix: usize, choice: ShortcodeChoice| {
            let (shown, code, beside) = match &choice {
                ShortcodeChoice::Emoji { emoji, code, name } => (
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(28.))
                        // layout: the emoji is a picture
                        .text_xl()
                        .child(*emoji)
                        .into_any_element(),
                    format!(":{code}:"),
                    name.clone(),
                ),
                ShortcodeChoice::Custom {
                    pack_name,
                    shortcode,
                    key,
                }
                | ShortcodeChoice::Sticker {
                    pack_name,
                    shortcode,
                    key,
                    ..
                } => {
                    let side = if matches!(choice, ShortcodeChoice::Sticker { .. }) {
                        36.
                    } else {
                        28.
                    };
                    let shown = match account.and_then(|a| a.avatar_image(Some(key))) {
                        Some(picture) => div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(36.))
                            .child(picture.contain(side, side))
                            .into_any_element(),
                        None => div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(36.))
                            .child(icon(Icon::Sticker, 18., palette.muted_foreground))
                            .into_any_element(),
                    };
                    (shown, format!(":{shortcode}:"), pack_name.clone())
                }
            };
            let rest = match ix == chosen {
                true => palette.fill_selected,
                false => gpui::transparent_black(),
            };
            Button::new(("shortcode", ix))
                .debug_selector(move || format!("shortcode-{ix}"))
                .accessibility_label(code.clone())
                .selected(ix == chosen)
                .flex()
                .items_center()
                .justify_start()
                .gap_2()
                .w_full()
                .px_2()
                .py(px(4.))
                .min_h(target_size(space::FIELD))
                .rounded(px(6.))
                .cursor_pointer()
                .hover_fade(rest, palette.fill_hover)
                .child(shown)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .t_name()
                        .text_color(palette.foreground)
                        .child(code),
                )
                .child(
                    div()
                        .flex_none()
                        .max_w(px(160.))
                        .truncate()
                        .t_meta()
                        .text_color(palette.muted_foreground)
                        .child(beside),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.pick_shortcode(choice.clone(), window, cx)
                }))
        };
        let emoji_count = emoji.len();
        let mut list = div().flex().flex_col();
        if !emoji.is_empty() {
            list = list.child(heading(format!("Emoji matching :{query}")));
            list = list.children(
                emoji
                    .into_iter()
                    .enumerate()
                    .map(|(ix, choice)| row(ix, choice)),
            );
        }
        if !stickers.is_empty() {
            list = list.child(heading(format!("Stickers matching {query}")));
            list = list.children(
                stickers
                    .into_iter()
                    .enumerate()
                    .map(|(ix, choice)| row(emoji_count + ix, choice)),
            );
        }
        Some(
            div()
                .p_1()
                .rounded(px(10.))
                .border_1()
                .border_color(palette.border)
                .bg(palette.elevated)
                .shadow(palette.popover_shadow())
                .child(list),
        )
    }

    fn render_reply_strip(&self, palette: &Palette, cx: &Context<Self>) -> Option<gpui::Div> {
        // It waits, with the text, for the edit to end.
        let replying_to = self.along.replying_to.as_ref();
        let replying_to = replying_to.filter(|_| self.open.editing.is_none());
        replying_to.map(|(_, preview)| {
            composer_strip(
                Icon::Reply,
                Some(tr!("write-replying", name = preview.sender_name.as_str())),
                Some(
                    selectable_in_order("reply-preview", preview.body.clone(), BELOW_TIMELINE)
                        .min_w_0()
                        .truncate()
                        .text_color(palette.faint)
                        .into_any_element(),
                ),
                icon_button_in(
                    "cancel-reply",
                    Icon::X,
                    16.,
                    palette.muted_foreground,
                    t("write-cancel-reply"),
                    palette,
                    cx.listener(|this, _, _, cx| {
                        this.along.replying_to = None;
                        cx.notify();
                    }),
                ),
                palette,
            )
        })
    }

    /// A file that goes with the message: a picture as such, any other with
    /// its name and size.
    fn render_attached_file(
        &self,
        ix: usize,
        file: &Attached,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let name = file.name();
        let picture = file.picture.as_ref().and_then(|p| p.read(cx).cover(TILE));
        let remove = cx.listener(move |this, _, _, cx| {
            if ix < this.along.attached.len() {
                this.along.attached.remove(ix);
            }
            if this.along.attached.is_empty() {
                this.detach();
            }
            cx.notify();
        });
        let remove = with_tooltip(
            Button::new(("detach", ix))
                .debug_selector(move || format!("detach-{ix}"))
                .accessibility_label(format!("Remove {name}"))
                .flex()
                .flex_none()
                // layout: only the circle in its corner shows.
                .size(target_size(28.))
                .p_1()
                .items_start()
                .justify_end()
                .cursor_pointer()
                .on_click(remove)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(20.))
                        .rounded_full()
                        .bg(palette.background)
                        .border_1()
                        .border_color(palette.border)
                        .child(icon(Icon::X, 12., palette.foreground)),
                ),
            t("write-remove-file"),
        );
        let tile = div()
            .id(("attached-file", ix))
            .relative()
            .flex()
            .items_center()
            .h(px(TILE))
            .rounded(px(8.))
            .overflow_hidden()
            .bg(palette.muted);
        let tile = match picture {
            Some(picture) => with_tooltip(
                tile.w(px(TILE)).child(picture.rounded(px(8.))),
                name.clone(),
            ),
            None => {
                let kind = AttachmentKind::of_path(&file.path);
                let glyph = match kind {
                    AttachmentKind::Image => Icon::Image,
                    AttachmentKind::Video => Icon::Video,
                    AttachmentKind::Audio => Icon::Music,
                    AttachmentKind::File => Icon::File,
                };
                let size = file.size.map(caelum_core::format_size);
                tile.max_w(px(240.))
                    .gap_2()
                    .pl_3()
                    // The button to remove it is there.
                    .pr(px(32.))
                    .child(icon(glyph, 18., palette.muted_foreground))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .t_small()
                                    .text_color(palette.foreground)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .t_meta()
                                    .text_color(palette.muted_foreground)
                                    .child(size.unwrap_or_else(|| kind.label().to_owned())),
                            ),
                    )
            }
        };
        tile.child(div().absolute().top_0().right_0().child(remove))
    }

    /// The files that go with the message, each with a way to leave it out.
    fn render_attached(
        &self,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<gpui::Div> {
        if self.along.attached.is_empty() || self.open.editing.is_some() {
            return None;
        }
        let files = self
            .along
            .attached
            .iter()
            .enumerate()
            .map(|(ix, file)| self.render_attached_file(ix, file, palette, cx));
        let files = div()
            .id("attached")
            .flex()
            .flex_wrap()
            .flex_none()
            .gap_2()
            .p_2()
            .max_h(px(168.))
            .overflow_y_scroll()
            .border_b_1()
            .border_color(palette.border)
            .children(files);
        let account = self.chat.read(cx).active();
        let can = account.map_or(caelum_core::Capabilities::NONE, |account| {
            account.protocol.capabilities()
        });
        let choice = |id: &'static str, label, on| {
            super::choice_chip(id.into(), label, None, on, palette).debug_selector(|| id.to_owned())
        };
        let hides = self.along.hides_attached.as_ref();
        let hidden = can.hides_files.then(|| {
            choice("hide-attached", t("write-spoiler"), hides.is_some())
                .on_click(cx.listener(|this, _, window, cx| this.hide_attached(window, cx)))
        });
        let joined = (can.galleries && self.along.attached.len() > 1).then(|| {
            let joins = self.along.joins_attached;
            choice("join-attached", t("write-together"), joins).on_click(cx.listener(
                |this, _, _, cx| {
                    this.along.joins_attached = !this.along.joins_attached;
                    cx.notify();
                },
            ))
        });
        let reason = hides.map(|draft| {
            div()
                .debug_selector(|| "spoiler-reason".to_owned())
                .flex_1()
                .min_w(px(160.))
                .child(bare_text_field(
                    "spoiler-reason",
                    t("write-spoiler-reason"),
                    &draft.reason,
                    None,
                    false,
                    palette,
                    window,
                    cx,
                ))
        });
        let how = (hidden.is_some() || joined.is_some()).then(|| {
            crate::layout::chip_row()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(palette.border)
                .items_center()
                .children(joined)
                .children(hidden)
                .children(reason)
        });
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .child(files)
                .children(how),
        )
    }

    /// The link in the composer's text that can bring its preview along.
    /// Those who get an encrypted message would each have to ask their
    /// server for it, which then learns the link.
    fn draft_link(&self, cx: &gpui::App) -> Option<String> {
        if self.open.editing.is_some() || !self.along.attached.is_empty() {
            return None;
        }
        let chat = self.chat.read(cx);
        let account = chat.active()?;
        let id = chat.active_conversation.as_ref()?;
        let encrypted = account.conversations.get(id)?.encrypted;
        if !encrypted || !account.protocol.capabilities().sends_previews {
            return None;
        }
        let text = self.composer.read(cx).value();
        // Actions and hidden text show none (see `message_link`).
        let shows = !text.starts_with("/me ") && marked_spoilers(&text).is_empty();
        let link = page_link(&text).filter(|_| shows)?;
        Some(link.to_owned())
    }

    /// Offers to send that preview, which the user's own server learns the
    /// link for, or says what goes along.
    fn render_draft_link(&self, palette: &Palette, cx: &Context<Self>) -> Option<gpui::Div> {
        let url = self.draft_link(cx)?;
        let host = host_of(&url).to_owned();
        let link = ShownLink {
            url,
            source: PreviewSource::Draft,
        };
        if self.open.preview.as_ref() != Some(&link.url) {
            let offer = super::action_chip(
                "preview-link".into(),
                tr!("preview-add", site = host.as_str()),
                Some(icon(Icon::Link, 12., palette.foreground)),
                palette,
            );
            let offer = offer
                .debug_selector(|| "preview-link".to_owned())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open.preview = Some(link.url.clone());
                    this.chat
                        .update(cx, |chat, _| chat.show_link_preview(link.clone()));
                    cx.notify();
                }));
            return Some(
                crate::layout::chip_row()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(palette.border)
                    .child(offer),
            );
        }
        let (label, title) = match self.chat.read(cx).link_preview(link) {
            Some(LinkPreview::Ready { title, .. }) => {
                (t("preview").to_owned(), title.clone().unwrap_or(host))
            }
            Some(LinkPreview::Loading) => (tr!("preview-loading", site = host), String::new()),
            _ => (tr!("preview-none", site = host), String::new()),
        };
        Some(composer_strip(
            Icon::Link,
            Some(label),
            Some(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(palette.foreground)
                    .child(title)
                    .into_any_element(),
            ),
            icon_button_in(
                "drop-preview",
                Icon::X,
                16.,
                palette.muted_foreground,
                t("preview-remove"),
                palette,
                cx.listener(|this, _, _, cx| {
                    this.open.preview = None;
                    cx.notify();
                }),
            ),
            palette,
        ))
    }

    fn render_edit_strip(&self, palette: &Palette, cx: &Context<Self>) -> Option<gpui::Div> {
        self.open.editing.as_ref().map(|_| {
            composer_strip(
                Icon::Pencil,
                Some(t("write-editing").to_owned()),
                None,
                icon_button_in(
                    "cancel-edit",
                    Icon::X,
                    16.,
                    palette.muted_foreground,
                    t("write-cancel-edit"),
                    palette,
                    cx.listener(|this, _, window, cx| this.cancel_editing(window, cx)),
                ),
                palette,
            )
        })
    }
}

/// A line over the composer's text, about what the message being written is.
fn composer_strip(
    glyph: Icon,
    label: Option<String>,
    detail: Option<AnyElement>,
    close: HoverFade<gpui_base::Button>,
    palette: &Palette,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        // The composer's columns: its first button, the text and
        // its last button.
        .gap_1()
        .px_1()
        .h(target_size(36.))
        .border_b_1()
        .border_color(palette.border)
        .child(
            div()
                .flex()
                .flex_none()
                .justify_center()
                .w(target_size(32.))
                .child(icon(glyph, 14., palette.muted_foreground)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_1()
                .min_w_0()
                .t_small()
                .children(label.map(|label| {
                    div()
                        .flex_none()
                        .text_color(palette.muted_foreground)
                        .child(label)
                }))
                .children(detail),
        )
        .child(close)
}
