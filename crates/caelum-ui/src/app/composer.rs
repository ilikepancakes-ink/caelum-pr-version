// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Writing messages: the composer's text and drafts, replies, edits, mentions
//! and emojis by their names.

use std::ops::Range;

use gpui::{
    AnyElement, EntityInputHandler as _, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
};

use super::{BELOW_TIMELINE, emoji};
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
    AttachmentKind, ConversationKind, Member, Message, MessageKind, MessageState, PackImage,
    PreviewSource, ReplyPreview,
};
use gpui::{Context, Window};
use gpui_base::input::{self, RopeExt as _};

use super::content::host_of;
use super::files::{Attached, TILE};
use super::open::{Lookup, LookupKind};
use super::{CaelumApp, MenuKind, TYPING_IDLE};
use crate::mention;
use crate::shortcode::{self, Found};

/// What a name being typed in the composer may mean.
#[derive(Clone)]
pub(super) enum Suggestion {
    Member(Member),
    /// An emoji, by the one of its names that fits.
    Emoji {
        name: String,
        emoji: &'static emojis::Emoji,
    },
    Custom(PackImage),
}

impl CaelumApp {
    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let body = self.composer.read(cx).value().trim().to_string();
        if body.is_empty()
            && (self.writing.along.attached.is_empty() || self.open.editing.is_some())
        {
            return;
        }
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
            let draft = self.writing.before_edit.take().unwrap_or_default();
            self.set_composer(draft, window, cx);
            self.open.lookup = None;
            cx.notify();
            return;
        }
        let link = self.draft_link(cx);
        let preview = self
            .open
            .preview
            .take()
            .filter(|url| Some(url) == link.as_ref());
        let mentions =
            mention::still_mentioned(&body, &std::mem::take(&mut self.writing.along.mentions));
        self.open.lookup = None;
        if self.writing.along.attached.is_empty() {
            let reply_to = self.writing.along.replying_to.take().map(|(id, _)| id);
            self.chat.update(cx, |chat, _| {
                chat.send_text(body, reply_to, mentions, preview)
            });
        } else {
            self.send_attached(body, mentions, cx);
        }
        self.composer
            .update(cx, |s, cx| s.set_value("", window, cx));
        if let Some(key) = self.writing.target.clone() {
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
        let end = text.len();
        self.composer.update(cx, |s, cx| {
            s.set_value(text, window, cx);
            s.set_selected_range(end..end, cx);
        });
    }

    /// The text the composer holds for its conversation: while an own
    /// message is edited, what it held before.
    pub(super) fn written(&self, cx: &gpui::App) -> String {
        match &self.writing.before_edit {
            Some(draft) => draft.clone(),
            None => self.composer.read(cx).value().to_string(),
        }
    }

    /// Keeps the composer's text as the draft of its conversation.
    pub(super) fn save_draft(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.writing.target.clone() {
            let written = self.written(cx);
            self.chat
                .update(cx, |chat, _| chat.set_draft(key, &written));
        }
    }

    /// Once another conversation or thread is open, keeps what was written
    /// in the one before and brings back what was written in this one.
    pub(super) fn follow_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.chat.read(cx).draft_key();
        if target == self.writing.target {
            return;
        }
        self.cancel_recording(cx);
        self.save_draft(cx);
        self.open.editing = None;
        self.open.preview = None;
        self.open.poll = None;
        self.open.location = None;
        self.writing.before_edit = None;
        self.open.lookup = None;
        let along = std::mem::take(&mut self.writing.along);
        let from = self.writing.target.take();
        self.writing.along = self.writing.set_aside.swap(along, from, target.as_ref());
        let chat = self.chat.read(cx);
        self.writing
            .set_aside
            .keep(|account| chat.account(account).is_some());
        let restored = target
            .as_ref()
            .and_then(|key| self.chat.read(cx).draft(key))
            .unwrap_or_default()
            .to_owned();
        self.writing.target = target;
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
                (true, _) => "Reply in the thread".to_owned(),
                (false, Some(name)) if !name.is_empty() => format!("Message {name}"),
                _ => "Message".to_owned(),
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
        if self.writing.before_edit.is_none() {
            self.writing.before_edit = Some(self.composer.read(cx).value().to_string());
        }
        self.open.editing = Some(message.id.clone());
        // An action keeps its command, so it stays one.
        let body = match message.kind {
            MessageKind::Emote => format!("/me {}", message.source()),
            _ => message.source(),
        };
        self.composer
            .update(cx, |s, cx| s.set_value(body, window, cx));
        self.close_message_menu(cx);
        self.composer.update(cx, |s, cx| s.focus(window, cx));
    }

    pub(super) fn cancel_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.editing.take().is_some() {
            let draft = self.writing.before_edit.take().unwrap_or_default();
            self.set_composer(draft, window, cx);
        }
        cx.notify();
    }

    /// Reports typing while the composer has text, until a pause, and looks
    /// up whom an "@name" (in group chats) or what a ":name" may mean. Once
    /// typed to its end, a ":name:" becomes its emoji.
    pub(super) fn composer_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let composer = self.composer.read(cx);
            (composer.value().to_string(), composer.cursor())
        };
        let before = self.open.lookup.take();
        if self.finish_shortcode(before.as_ref(), &text, cursor, window, cx) {
            // Which changed the text again, and so gets here again.
            return;
        }
        self.look_up(before, &text, cursor, window, cx);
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

    /// Follows the name being typed while an on-screen keyboard or an input
    /// method composes it, which the composer does not report as a change.
    pub(super) fn composer_composing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composer = self.composer.read(cx);
        if composer.is_composing() {
            let (text, cursor) = (composer.value().to_string(), composer.cursor());
            let before = self.open.lookup.take();
            self.look_up(before, &text, cursor, window, cx);
        }
    }

    /// Looks up what the name being typed at `cursor` in the composer's
    /// `text` may mean. `before` is what was looked up until then.
    fn look_up(
        &mut self,
        before: Option<Lookup>,
        text: &str,
        cursor: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self.lookup_at(text, cursor, cx);
        let at = found.as_ref().map(|found| found.range.start);
        if self.open.suggestions_dismissed.is_some() && self.open.suggestions_dismissed != at {
            self.open.suggestions_dismissed = None;
        }
        let found = found.filter(|_| self.open.suggestions_dismissed.is_none());
        if let Some(found) = &found {
            let same = |b: &Lookup| b.kind == found.kind && b.query == found.query;
            if !before.as_ref().is_some_and(same) {
                self.open.suggestion_chosen = 0;
                match found.kind {
                    LookupKind::Member => {
                        let query = found.query.clone();
                        self.chat.update(cx, |chat, _| chat.find_members(query));
                    }
                    LookupKind::Emoji => {
                        self.find_missing_emoji(window, cx);
                        // Once for each name.
                        if before
                            .as_ref()
                            .is_none_or(|b| b.range.start != found.range.start)
                        {
                            self.chat.update(cx, |chat, _| chat.list_image_packs());
                        }
                    }
                }
            }
        }
        self.open.lookup = found;
        if self.open.lookup != before {
            cx.notify();
        }
    }

    /// The name being typed at `cursor` in the composer's `text`.
    fn lookup_at(&self, text: &str, cursor: usize, cx: &gpui::App) -> Option<Lookup> {
        let chat = self.chat.read(cx);
        let group = chat
            .active()
            .zip(chat.active_conversation.as_ref())
            .and_then(|(account, id)| account.conversations.get(id))
            .is_some_and(|c| c.kind == ConversationKind::Group);
        let member = group.then(|| mention::query_at(text, cursor)).flatten();
        let (kind, (range, query)) = match member {
            Some(found) => (LookupKind::Member, found),
            None => (LookupKind::Emoji, shortcode::query_at(text, cursor)?),
        };
        Some(Lookup { kind, range, query })
    }

    /// Puts the emoji in place of a ":name:" whose last colon was just typed,
    /// `before` being what was looked up until then. One that came to be
    /// otherwise, as by undoing this, stays. So does that of a custom emoji,
    /// which is sent as its picture. Returns whether it did.
    fn finish_shortcode(
        &mut self,
        before: Option<&Lookup>,
        text: &str,
        cursor: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((range, name)) = shortcode::finished_at(text, cursor) else {
            return false;
        };
        let typed =
            before.is_some_and(|b| b.kind == LookupKind::Emoji && b.range.start == range.start);
        if !typed || shortcode::custom(&name, self.chat.read(cx).image_packs()).is_some() {
            return false;
        }
        let missing = self.picker.missing.as_ref();
        let Some(emoji) =
            shortcode::emoji(&name).filter(|emoji| missing.is_none_or(|m| m.draws(emoji)))
        else {
            return false;
        };
        self.write_emoji(emoji, range, "", window, cx);
        true
    }

    /// Puts `emoji`, in the skin tone chosen, and `after` in place of what is
    /// at `range` in the composer.
    fn write_emoji(
        &mut self,
        emoji: &'static emojis::Emoji,
        range: Range<usize>,
        after: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let emoji = self.in_chosen_tone(emoji, cx);
        self.chat.update(cx, |chat, _| chat.used_emoji(emoji));
        self.replace_typed(range, format!("{emoji}{after}"), window, cx);
    }

    /// Puts `text` in place of what was typed at `range` in the composer.
    fn replace_typed(
        &mut self,
        range: Range<usize>,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.update(cx, |composer, cx| {
            // On-screen keyboards compose the word being typed, and only that
            // would be replaced.
            composer.unmark_text(window, cx);
            // Not by selecting it first, as undoing this would then leave it
            // selected, for the next key to replace.
            let at = |offset| composer.text().offset_to_offset_utf16(offset);
            let range = at(range.start)..at(range.end);
            composer.replace_text_in_range(Some(range), &text, window, cx);
        });
    }

    /// What the name being typed may mean, the best first.
    fn suggestions(&self, cx: &gpui::App) -> Vec<Suggestion> {
        let Some(lookup) = &self.open.lookup else {
            return Vec::new();
        };
        let chat = self.chat.read(cx);
        match lookup.kind {
            LookupKind::Member => {
                let members = chat.member_matches(&lookup.query).iter();
                members.cloned().map(Suggestion::Member).collect()
            }
            LookupKind::Emoji => {
                let missing = self.picker.missing.as_ref();
                let draws = |emoji| missing.is_none_or(|m| m.draws(emoji));
                let recent = chat.recent_emoji();
                // An on-screen keyboard leaves less room.
                let most = if crate::layout::touch_screen() { 5 } else { 8 };
                shortcode::find(&lookup.query, chat.image_packs(), &recent, draws)
                    .into_iter()
                    .take(most)
                    .map(|(name, found)| match found {
                        Found::Emoji(emoji) => Suggestion::Emoji { name, emoji },
                        Found::Custom(image) => Suggestion::Custom(image.clone()),
                    })
                    .collect()
            }
        }
    }

    /// The one of them that Enter and Tab pick.
    pub(super) fn chosen_suggestion(&self, cx: &gpui::App) -> Option<Suggestion> {
        let suggestions = self.suggestions(cx);
        let last = suggestions.len().checked_sub(1)?;
        suggestions
            .into_iter()
            .nth(self.open.suggestion_chosen.min(last))
    }

    /// Chooses the suggestion below the chosen one, or above it. Returns
    /// whether any show.
    fn step_suggestion(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let count = self.suggestions(cx).len();
        if count == 0 {
            return false;
        }
        let at = self.open.suggestion_chosen.min(count - 1);
        let by = if down { 1 } else { count - 1 };
        self.open.suggestion_chosen = (at + by) % count;
        cx.notify();
        true
    }

    /// Closes the suggestions until another name is typed. Returns whether
    /// any showed.
    fn dismiss_suggestions(&mut self, cx: &mut Context<Self>) -> bool {
        if self.suggestions(cx).is_empty() {
            return false;
        }
        self.open.suggestions_dismissed = self.open.lookup.take().map(|found| found.range.start);
        cx.notify();
        true
    }

    /// Puts `suggestion` in place of the name being typed. A member is
    /// mentioned when the message is sent, and a custom emoji goes as its
    /// picture then.
    pub(super) fn pick_suggestion(
        &mut self,
        suggestion: Suggestion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Lookup { range, .. }) = self.open.lookup.take() else {
            return;
        };
        match suggestion {
            Suggestion::Member(member) => {
                self.replace_typed(range, format!("{} ", member.name), window, cx);
                if !self
                    .writing
                    .along
                    .mentions
                    .iter()
                    .any(|m| m.id == member.id)
                {
                    self.writing.along.mentions.push(member);
                }
            }
            Suggestion::Emoji { emoji, .. } => self.write_emoji(emoji, range, " ", window, cx),
            Suggestion::Custom(image) => {
                self.replace_typed(range, format!(":{}: ", image.shortcode), window, cx)
            }
        }
        self.composer.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Sends a sticker, which answers the message that the composer replies
    /// to. While a message is edited, that waits for the text.
    pub(super) fn send_sticker(&mut self, pack: String, shortcode: String, cx: &mut Context<Self>) {
        let reply_to = match self.open.editing {
            Some(_) => None,
            None => self.writing.along.replying_to.take().map(|(id, _)| id),
        };
        self.chat
            .update(cx, |chat, _| chat.send_sticker(pack, shortcode, reply_to));
        self.messages.jump_to_end();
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
        self.writing.along.replying_to = Some((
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
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    // The handles of selected text hang out below: nothing
                    // clips them, and the outline, which GPUI would paint
                    // over what is inside, is behind them.
                    .border_1()
                    // Before the box, for its shadow to fall behind that.
                    .children(self.render_suggestions(palette, cx))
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
                "Attach",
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
                    // With suggestions for a name showing, the arrows choose
                    // one, Tab picks it and Esc closes the list. Otherwise
                    // Up in an empty composer edits the last message the
                    // user sent.
                    .capture_action(cx.listener(move |this, _: &input::MoveUp, window, cx| {
                        let empty = this.composer.read(cx).value().is_empty();
                        if this.step_suggestion(false, cx) {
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
                        if this.step_suggestion(true, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &input::IndentInline, window, cx| {
                        if let Some(suggestion) = this.chosen_suggestion(cx) {
                            this.pick_suggestion(suggestion, window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &input::Escape, _, cx| {
                        if this.dismiss_suggestions(cx) {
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
                "Emoji",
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
            || (!self.writing.along.attached.is_empty() && self.open.editing.is_none());
        let voice = self.hooks.audio.is_some() && self.open.editing.is_none() && !written;
        if voice {
            icon_button_in(
                "record",
                Icon::Mic,
                20.,
                palette.muted_foreground,
                "Record a voice message",
                palette,
                cx.listener(|this, _, _, cx| this.start_recording(cx)),
            )
        } else if written {
            icon_button_in(
                "send",
                Icon::SendHorizontal,
                18.,
                palette.primary_foreground,
                "Send",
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
                "Write a message to send",
                palette,
                |_, _, _| {},
            )
            .cursor_default()
            .disabled(true)
        }
    }

    /// What the name being typed may mean, to pick from: over the messages
    /// above the composer's box, so that they stay where they are.
    fn render_suggestions(&self, palette: &Palette, cx: &Context<Self>) -> Option<gpui::Div> {
        let suggestions = self.suggestions(cx);
        if suggestions.is_empty() {
            return None;
        }
        let chosen = self.open.suggestion_chosen.min(suggestions.len() - 1);
        let rows = suggestions.into_iter().enumerate().map(|(ix, suggestion)| {
            self.render_suggestion(ix, suggestion, ix == chosen, palette, cx)
        });
        Some(
            div()
                .absolute()
                .bottom(gpui::relative(1.))
                // As wide as the box, border included.
                .left(gpui::px(-1.))
                .right(gpui::px(-1.))
                .mb_2()
                .occlude()
                .p_1()
                .rounded(px(10.))
                .border_1()
                .border_color(palette.border)
                .bg(palette.elevated)
                .shadow(palette.popover_shadow())
                .child(div().flex().flex_col().children(rows)),
        )
    }

    fn render_suggestion(
        &self,
        ix: usize,
        suggestion: Suggestion,
        chosen: bool,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let chat = self.chat.read(cx);
        // An emoji, as wide as a member's picture.
        let glyph = || {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(24.))
        };
        let (id, label, picture, name, detail) = match &suggestion {
            Suggestion::Member(member) => {
                // An XMPP occupant's address is just the room and nickname.
                let address = match member.is_everyone() {
                    true => Some("Everyone here".to_owned()),
                    false => (!member.id.ends_with(&format!("/{}", member.name)))
                        .then(|| member.id.clone()),
                };
                let face = crate::widgets::Face::Person(&member.id);
                (
                    "mention",
                    format!("Mention {}", member.name),
                    avatar(face, &member.name, 24., palette).into_any_element(),
                    member.name.clone(),
                    address,
                )
            }
            Suggestion::Emoji { name, emoji } => {
                let toned = self.in_chosen_tone(emoji, cx);
                (
                    "emoji-suggestion",
                    format!("Write {}", emoji.name()),
                    // layout: the emoji is a picture
                    glyph().text_lg().child(toned).into_any_element(),
                    format!(":{name}:"),
                    None,
                )
            }
            Suggestion::Custom(image) => {
                let picture = chat.active().and_then(|a| a.avatar_image(Some(&image.key)));
                let name = format!(":{}:", image.shortcode);
                (
                    "emoji-suggestion",
                    format!("Write {name}"),
                    glyph()
                        .children(picture.map(|picture| picture.contain(22., 22.)))
                        .into_any_element(),
                    name,
                    None,
                )
            }
        };
        // The chosen one stays so under the pointer.
        let (rest, hover) = match chosen {
            true => (palette.fill_selected_raised, palette.fill_selected_raised),
            false => (gpui::transparent_black(), palette.fill_hover),
        };
        Button::new((id, ix))
            .accessibility_label(label)
            .selected(chosen)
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
            .hover_fade(rest, hover)
            .child(picture)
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
                            .child(name),
                    )
                    .children(detail.map(|detail| {
                        div()
                            .truncate()
                            .t_meta()
                            .text_color(palette.muted_foreground)
                            .child(detail)
                    })),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.pick_suggestion(suggestion.clone(), window, cx)
            }))
            .into_any_element()
    }

    fn render_reply_strip(&self, palette: &Palette, cx: &Context<Self>) -> Option<gpui::Div> {
        // It waits, with the text, for the edit to end.
        let replying_to = self.writing.along.replying_to.as_ref();
        let replying_to = replying_to.filter(|_| self.open.editing.is_none());
        replying_to.map(|(_, preview)| {
            composer_strip(
                Icon::Reply,
                Some(format!("Replying to {}", preview.sender_name)),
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
                    "Cancel reply",
                    palette,
                    cx.listener(|this, _, _, cx| {
                        this.writing.along.replying_to = None;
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
            if ix < this.writing.along.attached.len() {
                this.writing.along.attached.remove(ix);
            }
            if this.writing.along.attached.is_empty() {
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
            "Remove file",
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
        if self.writing.along.attached.is_empty() || self.open.editing.is_some() {
            return None;
        }
        let files = self
            .writing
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
        let hides = self.writing.along.hides_attached.as_ref();
        let hidden = can.hides_files.then(|| {
            choice("hide-attached", "Send as spoiler", hides.is_some())
                .on_click(cx.listener(|this, _, window, cx| this.hide_attached(window, cx)))
        });
        let joined = (can.galleries && self.writing.along.attached.len() > 1).then(|| {
            let joins = self.writing.along.joins_attached;
            choice("join-attached", "Send as one message", joins).on_click(cx.listener(
                |this, _, _, cx| {
                    this.writing.along.joins_attached = !this.writing.along.joins_attached;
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
                    "Reason for the spoiler",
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
        if self.open.editing.is_some() || !self.writing.along.attached.is_empty() {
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
                format!("Add a preview of {host}"),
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
                ("Preview".to_owned(), title.clone().unwrap_or(host))
            }
            Some(LinkPreview::Loading) => {
                (format!("Loading the preview of {host}…"), String::new())
            }
            _ => (format!("{host} has no preview"), String::new()),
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
                "Remove preview",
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
                Some("Editing your message".to_owned()),
                None,
                icon_button_in(
                    "cancel-edit",
                    Icon::X,
                    16.,
                    palette.muted_foreground,
                    "Cancel editing",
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
