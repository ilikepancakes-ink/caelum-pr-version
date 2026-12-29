// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! A message in the timeline: its text, attachments, reactions and receipts,
//! and its menu.

use std::rc::Rc;

use caelum_core::{
    Attachment, AttachmentKind, CallOutcome, CallRecord, ConversationKind, DeviceTrust, Doubt,
    Features, Message, MessageKind, MessageState, Reaction, Reader, ReplyPreview, ThreadSummary,
    format_size,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, div,
};

use super::messages::UnreadSight;
use super::{CaelumApp, action_chip, day, format_day, format_time, media, message_order};
use crate::icons::{Icon, icon};
use crate::layout::{attachment_card, card_tile, reach, row_gap};
use crate::motion::HoverFadeExt as _;
use crate::state::Preview;
use crate::theme::space;
use crate::theme::{Palette, Type as _};
use crate::widgets::{
    Button, ButtonKind, Face, MenuItem, announced, avatar_or_image, button, on_long_press,
    selectable_in_order, target_size, with_tooltip,
};
use crate::zoom::px;

/// Consecutive messages from one sender within this window share a header.
pub(super) const GROUP_WINDOW_MS: i64 = 5 * 60 * 1000;
/// Side of a custom emoji in a message of custom emoji alone.
pub(super) const EMOTICON_ALONE: f32 = 40.;
/// Side of a custom emoji on a reaction.
pub(super) const EMOTICON_REACTION: f32 = 18.;
/// The longest side of a sticker.
pub(super) const STICKER_MAX: f32 = 160.;
/// Largest size an image shows at in a bubble.
pub(super) const IMAGE_MAX: (f32, f32) = (260., 320.);
/// The side of a picture beside others of the same message, and what is
/// between them.
const TILE: f32 = 128.;
const TILE_GAP: f32 = 4.;

/// How many texts a file's caption can have in the order of a selection: a
/// message has room for 128 of these (see [`message_order`]).
const CAPTION_TEXTS: u64 = 1 << 9;

/// The widest that a message's text gets: the eye loses its place between
/// longer lines.
pub(super) const LINE: f32 = 760.;

/// How high a reaction under a message is.
const REACTION: f32 = 24.;

impl CaelumApp {
    /// Shows the hidden text of a message, until the conversation closes.
    pub(super) fn reveal(&mut self, id: &str, cx: &mut Context<Self>) {
        self.open.revealed.insert(id.to_owned());
        self.changed_height(id);
        cx.notify();
    }

    /// Folds a part of a message, or unfolds it.
    fn fold(&mut self, id: &str, summary: usize, cx: &mut Context<Self>) {
        let folded = self.open.folded.entry(id.to_owned()).or_default();
        let folded = Rc::make_mut(folded);
        if !folded.remove(&summary) {
            folded.insert(summary);
        }
        self.changed_height(id);
        cx.notify();
    }

    /// Measures a message again, by its id or that of one of its files.
    fn changed_height(&mut self, id: &str) {
        let (id, _) = caelum_core::file_of(id);
        if let Some(ix) = self.messages.shown.iter().position(|m| m.id == id) {
            self.messages.list.remeasure_items(ix..ix + 1);
        }
    }

    /// Shows a file its sender hides, until the conversation closes.
    fn uncover(&mut self, message: &Message, cx: &mut Context<Self>) {
        self.chat.update(cx, |chat, _| chat.uncover(message));
        self.changed_height(&message.id);
        cx.notify();
    }

    pub(super) fn toggle_decryption_help(&mut self, id: &str, cx: &mut Context<Self>) {
        let previous = self.open.decryption_help.take();
        if previous.as_deref() != Some(id) {
            self.open.decryption_help = Some(id.to_owned());
        }
        for key in previous.iter().chain(self.open.decryption_help.iter()) {
            if let Some(index) = self.messages.shown.iter().position(|m| &m.id == key) {
                self.messages.list.remeasure_items(index..index + 1);
            }
        }
        cx.notify();
    }

    pub(super) fn render_message(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let palette = Palette::get(cx);
        let Some(message) = self.messages.shown.get(ix) else {
            return div().into_any_element();
        };
        let previous = ix.checked_sub(1).and_then(|i| self.messages.shown.get(i));
        let marker = self.messages.starts_unread(message);
        let mut place = Place::of(message, previous, marker);
        // The first of a run of messages in a thread says so.
        let in_thread = message.in_thread.is_some()
            && self.chat.read(cx).thread.is_none()
            && previous.is_none_or(|p| p.in_thread != message.in_thread);
        place.first |= in_thread;
        let (gutter, gap) = self.message_columns();
        let row = div()
            .flex()
            .flex_col()
            .w_full()
            .pt(px(if place.first && !place.new_day && !marker {
                if self.compact { 8. } else { 16. }
            } else {
                0.
            }))
            .when(place.new_day, |d| d.child(day_line(message, &palette)))
            .when(marker, |d| {
                d.child(unread_line(self.messages.unread_sight.clone(), &palette))
            })
            .when_some(message.reply_to.clone(), |d, reply| {
                d.child(
                    div()
                        .flex()
                        // The quoted name starts where the text does, with the
                        // arrow (14px and its gap) before it.
                        .pl(px(16. + gutter + gap - 18.))
                        .pr_4()
                        .pb(px(2.))
                        .child(self.render_reply_line(message, reply, ix, &palette, cx)),
                )
            })
            .when_some(
                message.in_thread.clone().filter(|_| in_thread),
                |d, root| {
                    d.child(
                        div()
                            .flex()
                            // As the line of a reply.
                            .pl(px(16. + gutter + gap - 18.))
                            .pr_4()
                            .pb(px(2.))
                            .child(self.render_thread_line(message, root, &palette, cx)),
                    )
                },
            )
            .child(match message.kind {
                MessageKind::Change => self.render_change(ix, message, &palette, cx),
                _ => self
                    .render_message_row(ix, message, place.first, &palette, cx)
                    .into_any_element(),
            });
        let arriving = self.messages.arrived.get(&message.id).is_some_and(|at| {
            cx.background_executor()
                .now()
                .saturating_duration_since(*at)
                < crate::motion::ARRIVE
        });
        if arriving {
            // Rises into place; `top` moves it without changing the list's
            // measured height.
            use gpui::AnimationExt as _;
            row.relative()
                .with_animation(
                    gpui::ElementId::Name(format!("arrive-{}", message.id).into()),
                    gpui::Animation::new(crate::motion::ARRIVE)
                        .with_easing(crate::motion::ease_out),
                    |d, t| d.opacity(t).top(px(8. * (1. - t))),
                )
                .into_any_element()
        } else {
            row.into_any_element()
        }
    }

    /// The message replied to, which a click goes to unless it is gone.
    fn render_reply_line(
        &self,
        message: &Message,
        reply: ReplyPreview,
        ix: usize,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        /// How far the pointer moves over the quote when its text is being
        /// selected rather than clicked.
        const SELECTS: f32 = 4.;
        let goes = reply.id.is_some();
        let whose = match reply.sender_name.as_str() {
            "" => "the message this answers".to_owned(),
            name => format!("the message by {name} that this answers"),
        };
        let line = reply_line(reply, message_order(ix), palette);
        if !goes {
            return line.into_any_element();
        }
        let message = message.clone();
        let id = format!("reply-to-{}", message.id);
        Button::new(gpui::ElementId::Name(id.into()))
            .accessibility_label(format!("Go to {whose}"))
            .min_w_0()
            .justify_start()
            .rounded(px(4.))
            .cursor_pointer()
            .hover_fade(palette.background, palette.fill_selected)
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                let selects = matches!(event, gpui::ClickEvent::Mouse(click)
                    if (click.up.position.x - click.down.position.x).abs() > px(SELECTS));
                if !selects {
                    this.go_to_answered(&message, cx);
                }
            }))
            .child(line)
            .into_any_element()
    }

    /// The widths of the column with the sender's picture, and of the space
    /// after it.
    pub(super) fn message_columns(&self) -> (f32, f32) {
        (if self.compact { 28. } else { 40. }, 12.)
    }

    /// The part of a message that lights up under the pointer: its lead, its
    /// content and its receipts.
    fn render_message_row(
        &self,
        ix: usize,
        message: &Message,
        first: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let features = self.message_features(cx);
        let actionable = features.any()
            && matches!(
                message.kind,
                MessageKind::Text | MessageKind::Notice | MessageKind::Emote
            );
        let jumped = self.open.jumped.as_ref() == Some(&message.id);
        let selected = (actionable && self.menu_open_for(&message.id)) || jumped;
        // The pointer may be on its buttons, over the message above.
        let pointed = actionable && self.points_at(&message.id);
        let group = SharedString::from(format!("msg-row-{}", message.id));
        let (_, gap) = self.message_columns();
        // At the row's end: who read up to here, or that it arrived.
        let receipts = self.render_receipts(ix, message, selected, &group, palette, cx);
        let hover = row_fill(message, false, palette).blend(palette.fill_hover);
        let message_id = message.id.clone();
        let row = div()
            .id(gpui::ElementId::Name(format!("msg-{}", message.id).into()))
            .role(gpui::Role::ListItem)
            .aria_label(self.aloud(message, cx))
            // One that just came is said without going to it.
            .when(
                !message.own && self.messages.arrived.contains_key(&message.id),
                announced,
            )
            .group(group.clone())
            .flex()
            .items_start()
            .gap(px(gap))
            .px_4()
            .py(px(2.))
            .bg(match pointed && !selected {
                true => hover,
                false => row_fill(message, selected, palette),
            })
            .when(!selected, |d| d.hover(move |s| s.bg(hover)))
            .relative()
            .when(message.mentions_user, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(3.))
                        .bg(palette.brand),
                )
                .debug_selector(|| format!("mentions-user-{message_id}"))
            })
            .when(jumped, |d| {
                d.on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.open.jumped = None;
                        cx.notify();
                    }),
                )
            })
            .child(self.render_message_lead(message, first, selected, group, palette, cx))
            .child(self.render_message_content(ix, message, first, palette, cx))
            .children(receipts.map(|r| div().flex_none().self_end().child(r)))
            .when(actionable && !selected && pointed, |d| {
                d.child(self.render_message_buttons(message, palette, cx))
            })
            .when(actionable, |d| {
                let id = message_id.clone();
                let app = cx.entity().downgrade();
                let [over, left] = [message_id.clone(), message_id.clone()];
                let pulled = message.clone();
                let d = d
                    .on_mouse_move(cx.listener(move |this, _, window, cx| {
                        this.point_at(&over, true, window, cx)
                    }))
                    .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                        if !over {
                            this.point_at(&left, false, window, cx);
                        }
                    }))
                    .on_scroll(cx.listener(move |this, event, window, cx| {
                        this.pull_message(&pulled, event, window, cx)
                    }));
                d.on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                        this.open_message_menu(id.clone(), event.position, cx);
                        cx.stop_propagation();
                    }),
                )
                .child(on_long_press(move |at, _, cx| {
                    app.update(cx, |this, cx| {
                        this.open_message_menu(message_id.clone(), at, cx)
                    })
                    .ok();
                }))
            });
        self.render_pulled(message, row, palette)
    }

    fn message_features(&self, cx: &gpui::App) -> Features {
        self.chat.read(cx).features()
    }

    /// Whether the user verified this device, or never has to.
    fn device_verified(&self, cx: &gpui::App) -> bool {
        self.chat
            .read(cx)
            .active()
            .and_then(|a| a.encryption)
            .is_none_or(|e| e.device == DeviceTrust::Verified)
    }

    /// A picture by the first message, the time on hover by the rest.
    fn render_message_lead(
        &self,
        message: &Message,
        first: bool,
        selected: bool,
        group: SharedString,
        palette: &Palette,
        cx: &gpui::App,
    ) -> AnyElement {
        let (gutter, _) = self.message_columns();
        if first {
            div()
                .flex_none()
                .w(px(gutter))
                .debug_selector(|| format!("msg-picture-{}", message.id))
                .child(avatar_or_image(
                    self.chat.read(cx).sender_picture(message),
                    Face::Person(&message.sender_id),
                    &message.sender_name,
                    gutter,
                    palette,
                ))
                .into_any_element()
        } else {
            let faint = palette.faint;
            div()
                .flex_none()
                .w(px(gutter))
                .h(px(20.))
                .flex()
                // On the text's baseline.
                .items_end()
                .justify_end()
                .t_meta()
                .line_height(px(18.))
                .text_color(gpui::transparent_black())
                .group_hover(group, move |s| s.text_color(faint))
                .when(selected, |d| d.text_color(faint))
                .child(format_time(message.timestamp_ms))
                .into_any_element()
        }
    }

    /// The message itself, under its sender's name if it is the `first` of
    /// theirs.
    fn render_message_content(
        &self,
        ix: usize,
        message: &Message,
        first: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let fg = palette.foreground;
        let order = message_order(ix);
        let features = self.message_features(cx);
        let in_thread = self.chat.read(cx).thread.is_some();
        let undecryptable = message.kind == MessageKind::Undecryptable;
        let reactions = self.render_reactions(message, features.reactions, palette, cx);
        let thread = message
            .thread
            .as_ref()
            .filter(|_| features.threads && !in_thread)
            .map(|summary| {
                self.render_thread_summary(message, thread_root(message), summary, palette, cx)
            });
        let poll = message
            .poll
            .as_ref()
            .map(|poll| self.render_poll(message, poll, fg, palette, cx));
        let place = message
            .place()
            .map(|place| self.render_place(message, &place, palette, cx));
        let call = match message.kind {
            MessageKind::Call(call) => Some(render_past_call(message, call, palette)),
            _ => None,
        };
        let link = self.render_link_preview(message, palette, cx);
        let (attachments, order) = self.render_attachments(message, order, fg, palette, cx);
        let rich = self.message_rich(message, cx);
        // An emote shows its sender's name before its text.
        let has_text = !message.body.is_empty() || message.kind == MessageKind::Emote;
        let show_body = poll.is_none()
            && place.is_none()
            && !undecryptable
            && call.is_none()
            && (has_text || message.attachment.is_none());
        let tail = self.render_message_tail(message, palette, cx);
        // Short text puts the edit mark right after its words;
        // anything taller puts them below.
        let inline_tail = show_body
            && message.attachment.is_none()
            && link.is_none()
            && matches!(rich.blocks.as_slice(), [b] if b.kind == caelum_core::markup::BlockKind::Paragraph && b.figure().is_none());
        let text = self.render_message_text(message, &rich, order, palette, cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .debug_selector(|| format!("msg-content-{}", message.id))
            .text_color(fg)
            .when(first, |d| {
                d.child(sender_line(message, message_order(ix), palette))
            })
            .children(attachments)
            .children(poll)
            .children(place)
            .children(call)
            .when(undecryptable, |d| {
                d.child(self.render_unreadable(message, palette, cx))
            })
            .map(|d| {
                if inline_tail {
                    d.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_end()
                            .gap_x_2()
                            .child(text)
                            .children(tail),
                    )
                } else {
                    d.when(show_body, |d| d.child(text))
                        .children(link)
                        .children(tail)
                }
            })
            .children(self.render_translation(message, palette, cx))
            .children(reactions)
            .children(thread)
    }

    /// A translation asked for, under the message it came from, as
    /// "(translated from Croatian - Dismiss)"; waiting shows that it
    /// is translating. Dismissing takes it away.
    fn render_translation(
        &self,
        message: &Message,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let asked = self.translations.get(&message.id)?;
        let muted = palette.muted_foreground;
        let mut column = div()
            .flex()
            .flex_col()
            .gap_1()
            .mt(px(2.))
            .debug_selector(|| format!("msg-translation-{}", message.id));
        match asked {
            None => {
                column = column.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_color(muted)
                        .child(icon(Icon::Globe, 14., muted).flex_none())
                        .child(
                            div()
                                .t_body()
                                .italic()
                                .child(self.chat.read(cx).t(crate::i18n::Str::Translating)),
                        ),
                );
            }
            Some((text, source)) => {
                let id = message.id.clone();
                column = column
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap_2()
                            .text_color(muted)
                            .child(icon(Icon::Globe, 14., muted).flex_none())
                            .child(div().min_w_0().t_body().italic().child(text.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .pl(px(22.))
                            .t_small()
                            .italic()
                            .text_color(muted)
                            .child(format!("(translated from {source} - "))
                            .child(
                                Button::new(gpui::ElementId::Name(
                                    format!("dismiss-translation-{id}").into(),
                                ))
                                .accessibility_label("Dismiss translation")
                                .cursor_pointer()
                                .text_color(palette.brand)
                                .child("Dismiss")
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.translations.remove(&id);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(")"),
                    );
            }
        }
        Some(column)
    }

    pub(super) fn render_message_text(
        &self,
        message: &Message,
        rich: &caelum_core::markup::Rich,
        order: u64,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let italic = matches!(
            message.kind,
            MessageKind::Undecryptable | MessageKind::Redacted | MessageKind::Unsupported
        );
        // Without `min_w_0` a flex item is at least as wide as its longest
        // line, so the text never wraps and runs out of the row.
        let colors = crate::rich::RichColors {
            text: if italic
                || message.state == MessageState::Sending
                || message.kind == MessageKind::Notice
            {
                palette.muted_foreground
            } else {
                palette.foreground
            },
            link: palette.brand,
            code: palette.muted,
            background: palette.background,
        };
        // The loaded pictures of custom emoji and others in the text; their
        // names stand for those that wait for the user.
        let pictures: crate::rich::Pictures = {
            let chat = self.chat.read(cx);
            let shows = chat.shows_pictures_of(message);
            rich.emoticon_keys()
                .chain(rich.picture_keys())
                .filter(|_| shows)
                .filter_map(|key| {
                    let picture = chat.active()?.avatar_image(Some(key))?;
                    Some((key.clone(), picture))
                })
                .collect()
        };
        // Custom emoji on their own show as their pictures, large.
        let emoticons = rich.only_emoticons().map(|found| {
            found
                .into_iter()
                .map(|(key, text)| (pictures.get(key).cloned(), text.to_owned()))
                .collect::<Vec<_>>()
        });
        let reveal = (!self.open.revealed.contains(&message.id)).then(|| {
            let id = message.id.clone();
            let app = cx.entity().downgrade();
            std::rc::Rc::new(move |_: &mut Window, cx: &mut gpui::App| {
                let _ = app.update(cx, |this, cx| this.reveal(&id, cx));
            }) as crate::rich::RevealHandler
        });
        let fold: crate::rich::FoldHandler = {
            let id = message.id.clone();
            let app = cx.entity().downgrade();
            Rc::new(move |summary, _, cx| {
                let _ = app.update(cx, |this, cx| this.fold(&id, summary, cx));
            })
        };
        let folded = self.open.folded.get(&message.id).cloned();
        // Focus lets Copy reach the selection even when the composer has
        // its own (see `selectable`).
        div()
            .id(gpui::ElementId::Name(format!("text-{}", message.id).into()))
            .debug_selector(|| format!("msg-text-{}", message.id))
            .when(cfg!(not(target_os = "android")), |d| d.focusable())
            .min_w_0()
            .max_w(px(LINE))
            .t_body()
            .text_color(colors.text)
            .map(|d| match emoticons {
                Some(emoticons) => d.child(
                    div().flex().flex_wrap().items_center().gap_1().children(
                        emoticons.into_iter().map(|(picture, text)| match picture {
                            Some(picture) => picture
                                .contain(EMOTICON_ALONE, EMOTICON_ALONE)
                                .into_any_element(),
                            None => div().child(text).into_any_element(),
                        }),
                    ),
                ),
                None => d.child(crate::rich::render(
                    rich,
                    colors,
                    gpui_base::Theme::global(cx).tokens.typography.mono.clone(),
                    italic,
                    crate::rich::Clicks {
                        link: Self::on_link(cx),
                        reveal,
                        fold,
                        folded: folded.unwrap_or_default(),
                    },
                    &pictures,
                    order + 2,
                )),
            })
    }

    /// A message that could not be read says why, and what may help.
    fn render_unreadable(
        &self,
        message: &Message,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let own_verified = self.device_verified(cx);
        let account_id = self.chat.read(cx).active().map(|a| a.id.clone());
        let expanded = self.open.decryption_help.as_ref() == Some(&message.id);
        let id = message.id.clone();
        let status = div()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .text_color(palette.muted_foreground)
            .child(icon(Icon::LockKeyhole, 14., palette.muted_foreground).flex_none())
            .child(
                div()
                    .min_w_0()
                    .t_body()
                    .italic()
                    .child("Couldn’t decrypt this message."),
            );

        let status = if own_verified {
            let past = (target_size(28.) - px(20.)) / 2.;
            let label = if expanded {
                "Hide decryption help"
            } else {
                "Show decryption help"
            };
            let toggle = Button::new(gpui::ElementId::Name(format!("decrypt-help-{id}").into()))
                .accessibility_label(format!("Couldn’t decrypt this message. {label}"))
                .flex()
                .items_center()
                .gap_2()
                .max_w_full()
                // The text wraps beside the receipts on a phone. It is where
                // any message's is, and what reacts reaches past it.
                .py(past)
                .my(-past)
                .cursor_pointer()
                .rounded(px(6.))
                .child(status)
                .child(
                    icon(
                        if expanded {
                            Icon::ChevronUp
                        } else {
                            Icon::ChevronDown
                        },
                        16.,
                        palette.muted_foreground,
                    )
                    .flex_none(),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_decryption_help(&id, cx);
                    cx.stop_propagation();
                }));
            with_tooltip(toggle, label).into_any_element()
        } else {
            status.into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .max_w(px(420.))
            .child(status)
            .when(expanded && own_verified, |d| {
                d.child(div().t_small().text_color(palette.muted_foreground).child(
                    "The key may still arrive. If the message stays locked, ask the sender to send it again."
                ))
            })
            .when_some(
                account_id.clone().filter(|_| !own_verified),
                |d, account| {
                    d.child(
                        button(
                            gpui::ElementId::Name(format!("utd-{}", message.id).into()),
                            "Verify this device",
                            ButtonKind::Outline,
                            palette,
                            cx.listener(move |this, _, window, cx| {
                                this.security
                                    .update(cx, |panel, cx| panel.open(&account, window, cx));
                                cx.stop_propagation();
                            }),
                        )
                        .h(target_size(32.)),
                    )
                },
            )
    }

    /// What follows the text: that it is not encrypted, or may be from
    /// someone else, that it was edited, or failed and can be sent again.
    fn render_message_tail(
        &self,
        message: &Message,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Option<gpui::Div> {
        let chat = self.chat.read(cx);
        let encrypted_room = chat
            .active()
            .zip(chat.active_conversation.as_ref())
            .and_then(|(account, id)| account.conversations.get(id))
            .is_some_and(|c| c.encrypted);
        let in_clear = encrypted_room && stands_out_in_clear(message);
        let failed = message.state == MessageState::Failed;
        if !message.edited && !failed && !in_clear && message.doubt.is_none() {
            return None;
        }
        let again = (failed && message.own && chat.features().resends).then(|| {
            let id = message.id.clone();
            Button::new(gpui::ElementId::Name(format!("send-again-{id}").into()))
                .accessibility_label("Not sent. Try again")
                .px_1()
                .rounded(px(4.))
                .cursor_pointer()
                .hover_fade(gpui::transparent_black(), palette.fill_hover)
                .tap_height(20.)
                // On the baseline of the words before it.
                .items_end()
                .pb(crate::layout::reach(20.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.brand)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.chat
                        .update(cx, |chat, _| chat.resend_message(id.clone()));
                    cx.stop_propagation();
                }))
                .child("Try again")
        });
        Some(
            div()
                .flex()
                .flex_none()
                // On the text's baseline, as the time is on the name's.
                .items_end()
                .gap_1()
                .h(px(20.))
                .t_meta()
                .line_height(px(18.))
                .text_color(palette.faint)
                .when(in_clear, |d| {
                    d.child(
                        div()
                            .id(gpui::ElementId::Name(
                                format!("clear-{}", message.id).into(),
                            ))
                            .flex()
                            .items_center()
                            .h(px(20.))
                            .child(icon(Icon::LockOpen, 12., palette.faint))
                            .map(|d| with_tooltip(d, "Not encrypted")),
                    )
                })
                .children(message.doubt.map(|doubt| {
                    div()
                        .id(gpui::ElementId::Name(
                            format!("doubt-{}", message.id).into(),
                        ))
                        .flex()
                        .items_center()
                        .h(px(20.))
                        .child(icon(Icon::ShieldAlert, 13., palette.warning))
                        .map(|d| with_tooltip(d, doubt_text(doubt, message.own)))
                }))
                .when(message.edited, |d| match chat.has_history(message) {
                    true => d.child(edited_mark(message, palette, cx)),
                    false => d.child("(edited)"),
                })
                .when(failed, |d| {
                    let reason = message.failure.clone();
                    d.child(
                        div()
                            .id(gpui::ElementId::Name(
                                format!("failed-{}", message.id).into(),
                            ))
                            .text_color(palette.destructive)
                            .child("Not sent")
                            .when_some(reason, with_tooltip),
                    )
                })
                .children(again),
        )
    }

    /// Who read up to the shown message `ix`, as the protocol says; in an
    /// XMPP direct chat, the contact by the last own message they saw.
    pub(super) fn readers_of(&self, ix: usize, message: &Message, cx: &gpui::App) -> Vec<Reader> {
        if !message.read_by.is_empty() {
            return message.read_by.clone();
        }
        if !message.own || message.state != MessageState::Read {
            return Vec::new();
        }
        let chat = self.chat.read(cx);
        let Some(account) = chat
            .active()
            .filter(|a| !a.protocol.capabilities().names_readers)
        else {
            return Vec::new();
        };
        let Some(peer) = chat
            .active_conversation
            .as_ref()
            .and_then(|id| account.conversations.get(id))
            .filter(|c| c.kind == ConversationKind::Direct)
        else {
            return Vec::new();
        };
        let later = self.messages.shown.get(ix + 1..).unwrap_or_default();
        if later.iter().any(|m| m.own && m.state == MessageState::Read) {
            return Vec::new();
        }
        vec![Reader {
            id: peer.id.0.clone(),
            name: peer.name.clone(),
            avatar: peer.avatar.clone(),
        }]
    }

    /// At the end of a message's row: the pictures of who read up to it,
    /// overlapping, the first three and how many more; or, for an own XMPP
    /// message that arrived but is not read yet, a check.
    pub(super) fn render_receipts(
        &self,
        ix: usize,
        message: &Message,
        selected: bool,
        group: &SharedString,
        palette: &Palette,
        cx: &gpui::App,
    ) -> Option<AnyElement> {
        /// Side of a reader's picture, inside its ring.
        const SIDE: f32 = 16.;
        /// The ring that parts overlapping pictures.
        const RING: f32 = 2.;
        /// How far each picture tucks under the one before.
        const OVERLAP: f32 = 6.;
        /// Pictures shown before "+n".
        const SHOWN: usize = 3;
        let slot = || {
            div()
                .flex_none()
                .self_end()
                .flex()
                .items_center()
                .justify_end()
                .h(px(20.))
                .pl_2()
        };
        let readers = self.readers_of(ix, message, cx);
        if readers.is_empty() {
            return (message.own && message.state == MessageState::Delivered).then(|| {
                slot()
                    .id(gpui::ElementId::Name(
                        format!("delivered-{}", message.id).into(),
                    ))
                    .child(icon(Icon::Check, 14., palette.faint))
                    .map(|d| with_tooltip(d, "Delivered"))
                    .into_any_element()
            });
        }
        // The ring takes the row's color, which changes under the pointer.
        let ring = row_fill(message, selected, palette);
        let hover = row_fill(message, false, palette).blend(palette.fill_hover);
        let ringed = |child: AnyElement, first: bool| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .min_w(px(SIDE + 2. * RING))
                .h(px(SIDE + 2. * RING))
                .rounded_full()
                .border(px(RING))
                .border_color(ring)
                .when(!selected, |d| {
                    d.group_hover(group.clone(), move |s| s.border_color(hover))
                })
                // layout: the pictures cover part of each other
                .when(!first, |d| d.ml(px(-OVERLAP)))
                .child(child)
        };
        let chat = self.chat.read(cx);
        let more = readers.len().saturating_sub(SHOWN);
        let names: Vec<_> = readers.iter().map(|r| r.name.clone()).collect();
        let names = in_short(&names, SHOWN);
        let pictures = readers.iter().take(SHOWN).enumerate().map(|(i, reader)| {
            let image = chat.person_picture(&reader.id, reader.avatar.as_deref());
            ringed(
                avatar_or_image(image, Face::Person(&reader.id), &reader.name, SIDE, palette),
                i == 0,
            )
            .into_any_element()
        });
        let count = (more > 0).then(|| {
            ringed(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_w(px(SIDE))
                    .h(px(SIDE))
                    .px(px(2.))
                    .rounded_full()
                    .bg(palette.muted)
                    // layout: the count fits a circle as large as a small picture
                    .text_size(px(9.))
                    .line_height(px(SIDE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.muted_foreground)
                    .child(format!("+{more}"))
                    .into_any_element(),
                false,
            )
        });
        Some(
            slot()
                .id(gpui::ElementId::Name(format!("read-{}", message.id).into()))
                .children(pictures)
                .children(count)
                .map(|d| with_tooltip(d, format!("Read by {names}")))
                .into_any_element(),
        )
    }

    /// A message's text with its formatting: as the protocol sent it, or
    /// as XMPP marks it up in the text (XEP-0393). Messages that only say
    /// why there is no text are shown as they are.
    pub(super) fn message_rich(
        &self,
        message: &Message,
        cx: &gpui::App,
    ) -> caelum_core::markup::Rich {
        use caelum_core::markup::{Block, BlockKind, Rich};
        let styled = self.chat.read(cx).capabilities().styled_bodies;
        let mut rich = match message.kind {
            MessageKind::Text | MessageKind::Notice | MessageKind::Emote => {
                match &message.formatted {
                    Some(formatted) => formatted.clone(),
                    None if styled => Rich::styled(&message.body),
                    None => Rich::plain(&message.body),
                }
            }
            _ => Rich {
                blocks: vec![Block::new(BlockKind::Paragraph, message.body.clone())],
            },
        };
        if message.kind == MessageKind::Emote {
            let prefix = format!("* {} ", message.sender_name);
            match rich.blocks.first_mut() {
                Some(first) if first.kind == BlockKind::Paragraph && first.figure().is_none() => {
                    first.text.insert_str(0, &prefix);
                    for span in &mut first.spans {
                        span.range = span.range.start + prefix.len()..span.range.end + prefix.len();
                    }
                }
                _ => rich
                    .blocks
                    .insert(0, Block::new(BlockKind::Paragraph, prefix.trim_end())),
            }
        }
        rich
    }

    /// Under a message that starts a thread: how many replies, and the
    /// latest; tapping it opens the thread.
    pub(super) fn render_thread_summary(
        &self,
        message: &Message,
        root: String,
        summary: &ThreadSummary,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let replies = match summary.replies {
            1 => "1 reply".to_owned(),
            n => format!("{n} replies"),
        };
        div()
            .flex()
            .w_full()
            .pt_1()
            .child(
                Button::new(gpui::ElementId::Name(
                    format!("thread-{}", message.id).into(),
                ))
                .accessibility_label(format!("Open the thread, {replies}"))
                .flex()
                .items_center()
                .gap_2()
                .max_w(px(420.))
                .min_w_0()
                .px_2()
                .h(target_size(32.))
                .rounded(px(8.))
                .border_1()
                .border_color(palette.border)
                .cursor_pointer()
                .hover_fade(palette.field, palette.fill_selected)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_thread(root.clone(), window, cx);
                }))
                .child(icon(Icon::MessagesSquare, 14., palette.brand))
                .child(
                    div()
                        .flex_none()
                        .t_small()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.brand)
                        .child(replies),
                )
                .when_some(summary.latest.clone(), |d, (sender, line)| {
                    d.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .t_small()
                            .text_color(palette.muted_foreground)
                            .child(format!("{sender}: {line}")),
                    )
                }),
            )
            .into_any_element()
    }

    /// Above a message that is in a thread: opens it.
    fn render_thread_line(
        &self,
        message: &Message,
        root: String,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = format!("in-thread-{}", message.id);
        Button::new(gpui::ElementId::Name(id.into()))
            .accessibility_label("Open the thread this message is in")
            .flex()
            .items_center()
            .gap_1()
            .t_small()
            .text_color(palette.muted_foreground)
            .cursor_pointer()
            .hover_fade(palette.background, palette.fill_selected)
            .rounded(px(4.))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_thread(root.clone(), window, cx);
            }))
            .child(icon(Icon::MessagesSquare, 14., palette.faint))
            .child("In a thread")
            .into_any_element()
    }

    /// The files of a message with their own captions, pictures that follow
    /// each other side by side; and where the text after them is among those a
    /// selection takes in (see [`message_order`]), given where they start.
    fn render_attachments(
        &self,
        message: &Message,
        order: u64,
        fg: Hsla,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> (Vec<gpui::Div>, u64) {
        // They keep their own width rather than the row's.
        let row = || div().flex().w_full().max_w(px(480.));
        if message.more_files.is_empty() {
            let file = message.attachment.as_ref();
            let file = file.map(|a| self.render_attachment(message, a, None, fg, palette, cx));
            let rows = file.into_iter().map(|file| row().child(file)).collect();
            return (rows, order);
        }
        let further: Vec<Message> = message.further_files().collect();
        let files: Vec<(&Message, &Attachment)> = std::iter::once(message)
            .chain(&further)
            .filter_map(|file| Some((file, file.attachment.as_ref()?)))
            .collect();
        let pictured = |(file, a): &(&Message, &Attachment)| {
            !a.sticker && shows_as_picture(a, self.chat.read(cx).preview(&file.id))
        };
        let runs: Vec<(bool, &[(&Message, &Attachment)])> = files
            .chunk_by(|a, b| pictured(a) && pictured(b))
            .map(|run| (run.len() > 1, run))
            .collect();
        let mut rows = Vec::new();
        let mut order = order;
        for (tiled, run) in runs {
            if tiled {
                let shown = run.iter().map(|(file, a)| {
                    let picture =
                        self.render_attachment(file, a, Some((TILE, TILE)), fg, palette, cx);
                    let caption = a
                        .caption
                        .as_ref()
                        .filter(|_| !self.chat.read(cx).covers(file));
                    div()
                        .relative()
                        .child(picture)
                        .children(caption.map(|caption| tile_caption(caption, a.kind)))
                });
                let shown: Vec<gpui::Div> = shown.collect();
                // Two in a row, or three where there is room.
                let columns = if matches!(run.len(), 2 | 4) { 2. } else { 3. };
                let grid = row().my_1().flex_wrap().gap(px(TILE_GAP));
                rows.push(grid.max_w(px(columns * (TILE + TILE_GAP))).children(shown));
                continue;
            }
            for (file, a) in run {
                rows.push(row().child(self.render_attachment(file, a, None, fg, palette, cx)));
                let Some(caption) = &a.caption else {
                    continue;
                };
                let text = self.render_message_text(file, caption, order, palette, cx);
                rows.push(div().w_full().min_w_0().pb_1().child(text));
                order += CAPTION_TEXTS;
            }
        }
        (rows, order)
    }

    /// An attachment inside a bubble: the image itself, or a file line. Of
    /// several pictures side by side, each fills a `tile`.
    pub(super) fn render_attachment(
        &self,
        message: &Message,
        attachment: &Attachment,
        tile: Option<(f32, f32)>,
        fg: Hsla,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.chat.read(cx).covers(message) {
            return render_covered(message, attachment, tile, palette, cx);
        }
        if attachment.kind == AttachmentKind::Audio {
            return self.render_audio(message, attachment, fg, cx);
        }
        let preview = self.chat.read(cx).preview(&message.id).cloned();
        let video = attachment.kind == AttachmentKind::Video;
        if shows_as_picture(attachment, preview.as_ref()) {
            let (w, h) = image_box(match &preview {
                Some(Preview::Ready { size, whole, .. }) => {
                    Some(full_size(*size, *whole, attachment.dimensions))
                }
                _ => attachment.dimensions,
            });
            let (w, h) = if attachment.sticker {
                let scale = (STICKER_MAX / w).min(STICKER_MAX / h).min(1.);
                (w * scale, h * scale)
            } else {
                (w, h)
            };
            let (w, h) = tile.unwrap_or((w, h));
            // As large as what is in it takes.
            let at_least = |least: (f32, f32)| match tile {
                Some(tile) => tile,
                None => (w.max(least.0), h.max(least.1)),
            };
            let frame = picture_frame(w, h, palette).when(tile.is_some(), |d| d.my_0());
            return match preview {
                Some(Preview::Ready { image, .. }) => opens(frame, message, cx)
                    .child(
                        image
                            .cover_after(attachment.blurhash.clone(), w, h)
                            .id("attachment")
                            .with_fallback(|| {
                                div().child("Cannot display image").into_any_element()
                            })
                            .rounded(px(8.)),
                    )
                    .when(video, |d| d.children(play_overlay(attachment.duration_ms)))
                    .into_any_element(),
                // It plays without its picture as well, whether that is on
                // its way, is not to show or was never sent.
                _ if video => {
                    let frame = frame
                        .debug_selector(|| "blurred-video".to_owned())
                        .children(blurred(attachment, w, h));
                    let sending = message.state == MessageState::Sending;
                    let progress = match self.chat.read(cx).download(&message.id) {
                        _ if sending => Some("Uploading…".to_owned()),
                        Some((received, total)) => {
                            Some(format!("Downloading… {}", media::progress(received, total)))
                        }
                        None => None,
                    };
                    let frame = match progress.filter(|_| has_room_for_words(w, h)) {
                        Some(progress) => frame.child(over_picture(
                            div()
                                .t_meta()
                                .text_color(palette.muted_foreground)
                                .child(progress),
                            palette,
                        )),
                        None => frame.children(play_overlay(attachment.duration_ms)),
                    };
                    match sending {
                        true => frame.into_any_element(),
                        false => opens(frame, message, cx).into_any_element(),
                    }
                }
                Some(Preview::Failed(reason)) => {
                    let id = message.id.clone();
                    let (w, h) = at_least((160., 66. + space::CHIP));
                    frame
                        .w(px(w))
                        .h(px(h))
                        .p_2()
                        .child(icon(Icon::Image, 22., palette.muted_foreground))
                        .child(
                            div()
                                .t_meta()
                                .text_center()
                                .line_clamp(2)
                                .text_color(palette.muted_foreground)
                                .child(reason),
                        )
                        .child(
                            action_chip(
                                format!("load-{}", message.id),
                                "Load image",
                                None,
                                palette,
                            )
                            .colors(palette.background, palette.fill_selected)
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.chat.update(cx, |chat, _| chat.load_media(id.clone()));
                                    cx.stop_propagation();
                                },
                            )),
                        )
                        .into_any_element()
                }
                Some(Preview::Hidden) => {
                    let id = message.id.clone();
                    let (w, h) = at_least((160., 48. + space::CHIP));
                    let blurred = blurred(attachment, w, h);
                    frame
                        .w(px(w))
                        .h(px(h))
                        .p_2()
                        .when(blurred.is_none(), |d| {
                            d.child(icon(Icon::Image, 22., palette.muted_foreground))
                        })
                        .children(blurred)
                        .child(
                            action_chip(
                                format!("show-{}", message.id),
                                if attachment.sticker {
                                    "Show sticker"
                                } else {
                                    "Show picture"
                                },
                                None,
                                palette,
                            )
                            .colors(palette.background, palette.fill_selected)
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.chat
                                        .update(cx, |chat, _| chat.show_picture(id.clone()));
                                    cx.stop_propagation();
                                },
                            )),
                        )
                        .into_any_element()
                }
                Some(Preview::Loading) | None => {
                    let blurred = blurred(attachment, w, h);
                    let progress = match self.chat.read(cx).download(&message.id) {
                        _ if message.state == MessageState::Sending => {
                            Some(self.chat.read(cx).uploading(&message.id))
                        }
                        Some((received, total)) => Some(format!(
                            "Loading image… {}",
                            media::progress(received, total)
                        )),
                        // The blurred picture says as much.
                        None => blurred.is_none().then(|| "Loading image…".to_owned()),
                    };
                    let over = blurred.is_some();
                    frame
                        .when(!over, |d| {
                            d.child(icon(Icon::Image, 22., palette.muted_foreground))
                        })
                        .children(blurred)
                        .children(
                            progress
                                .filter(|_| has_room_for_words(w, h))
                                .map(|progress| {
                                    div()
                                        .t_meta()
                                        .text_color(palette.muted_foreground)
                                        .when(over, |d| over_picture(d, palette))
                                        .child(progress)
                                }),
                        )
                        .into_any_element()
                }
            };
        }
        let download = self.chat.read(cx).download(&message.id);
        let detail = match (attachment.size, message.state) {
            (_, MessageState::Sending) => self.chat.read(cx).uploading(&message.id),
            _ if let Some((received, total)) = download => {
                format!("Downloading… {}", media::progress(received, total))
            }
            (size, _) => {
                let duration = attachment.duration_ms.filter(|_| video);
                let parts: Vec<_> = duration
                    .map(caelum_core::format_duration)
                    .into_iter()
                    .chain(size.map(format_size))
                    .collect();
                if parts.is_empty() {
                    attachment.kind.label().to_owned()
                } else {
                    parts.join(" · ")
                }
            }
        };
        let plays = video && self.hooks.video.is_some();
        // Videos play, here or in another app; other files only save.
        let openable =
            message.state != MessageState::Sending && media::openable_mime(attachment).is_some();
        let tap = message.clone();
        attachment_card(div(), palette)
            .id(gpui::ElementId::Name(format!("open-{}", message.id).into()))
            .items_center()
            .min_w(px(220.))
            .when(openable, |d| {
                d.cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_attachment(&tap, window, cx);
                        cx.stop_propagation();
                    }))
            })
            .child(card_tile(
                icon(
                    match attachment.kind {
                        AttachmentKind::Image => Icon::Image,
                        AttachmentKind::Video if plays => Icon::Play,
                        AttachmentKind::Video => Icon::Video,
                        AttachmentKind::Audio => Icon::Music,
                        AttachmentKind::File => Icon::File,
                    },
                    18.,
                    palette.muted_foreground,
                ),
                palette,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .t_name()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if openable { palette.brand } else { fg })
                            .truncate()
                            .child(attachment.name.clone()),
                    )
                    .child(
                        div()
                            .t_meta()
                            .text_color(palette.muted_foreground)
                            .child(detail),
                    ),
            )
            .into_any_element()
    }

    /// The reaction chips under a message. Tapping one toggles the user's
    /// own reaction when the protocol supports reacting.
    pub(super) fn render_reactions(
        &self,
        message: &Message,
        can_react: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if message.reactions.is_empty() {
            return None;
        }
        let mut row = div()
            .flex()
            .flex_wrap()
            .gap_x_1()
            .gap_y(row_gap(REACTION, 4.))
            .pt_1()
            .w_full();
        let shown: Vec<_> = message
            .reactions
            .iter()
            .map(|reaction| {
                let (shown, label) = self.reaction_face(message, reaction, cx);
                let names = self.names_of_reacted(reaction, cx);
                let who = format!("{} reacted with {label}", in_short(&names, NAMED));
                (shown, label, who)
            })
            .collect();
        for (reaction, (shown, label, who)) in message.reactions.iter().zip(shown) {
            let id = message.id.clone();
            let key = reaction.key.clone();
            let chip = Button::new(gpui::ElementId::Name(
                format!("reaction-{}-{}", message.id, reaction.key).into(),
            ))
            .accessibility_label(format!("{label} {}. {who}", reaction.count()))
            .flex()
            .items_center()
            .gap_1()
            .px(px(6.))
            .rounded(px(8.))
            .border_1()
            .border_color(if reaction.own {
                palette.brand
            } else {
                gpui::transparent_black()
            })
            .hover_fade(
                if reaction.own {
                    palette.accent_subtle
                } else {
                    palette.muted
                },
                match (can_react, reaction.own) {
                    (true, false) => palette.fill_selected,
                    (_, true) => palette.accent_subtle,
                    (false, false) => palette.muted,
                },
            )
            .tap_height(REACTION)
            .t_small()
            .font_weight(FontWeight::MEDIUM)
            .text_color(if reaction.own {
                palette.brand
            } else {
                palette.muted_foreground
            })
            .when(can_react, |d| {
                d.cursor_pointer().on_click(
                    cx.listener(move |this, _, _, cx| this.react(id.clone(), key.clone(), cx)),
                )
            })
            .child(shown)
            .child(reaction.count().to_string());
            row = row.child(with_tooltip(chip, who));
        }
        Some(row.into_any_element())
    }

    /// A reaction as it shows, and what it is called: a custom emoji by its
    /// picture, where the user wants to see it, and its name.
    fn reaction_face(
        &self,
        message: &Message,
        reaction: &Reaction,
        cx: &gpui::App,
    ) -> (AnyElement, String) {
        if !reaction.is_picture() {
            let key = reaction.key.clone();
            return (key.clone().into_any_element(), key);
        }
        let chat = self.chat.read(cx);
        // What it is called, from the packs of the conversation.
        let name = chat
            .image_packs()
            .iter()
            .flat_map(|pack| &pack.images)
            .find(|image| image.key == reaction.key)
            .map_or_else(
                || "Custom emoji".to_owned(),
                |image| format!(":{}:", image.shortcode),
            );
        let shows = reaction.own || !chat.hides_emoji_of(message);
        let picture = chat
            .active()
            .filter(|_| shows)
            .and_then(|account| account.avatar_image(Some(&reaction.key)));
        let shown = match picture {
            Some(picture) => picture
                .contain(EMOTICON_REACTION, EMOTICON_REACTION)
                .into_any_element(),
            None => name.clone().into_any_element(),
        };
        (shown, name)
    }

    /// Who sent a reaction, the user first. The other one in a direct chat
    /// goes by the chat's name.
    pub(super) fn names_of_reacted(&self, reaction: &Reaction, cx: &gpui::App) -> Vec<String> {
        let chat = self.chat.read(cx);
        let peer = chat
            .active_conversation
            .as_ref()
            .and_then(|id| chat.active()?.conversations.get(id))
            .filter(|c| c.kind == ConversationKind::Direct);
        let others = reaction.others.iter().map(|person| match peer {
            Some(peer) if peer.id.0 == person.id => peer.name.clone(),
            _ => person.name.clone(),
        });
        let you = reaction.own.then(|| "You".to_owned());
        you.into_iter().chain(others).collect()
    }

    /// A row for everyone who reacted to a message, for its menu.
    pub(super) fn who_reacted(
        &self,
        message: &Message,
        palette: &Palette,
        cx: &gpui::App,
    ) -> Vec<MenuItem> {
        let mut rows = Vec::new();
        for reaction in &message.reactions {
            for name in self.names_of_reacted(reaction, cx) {
                let (shown, _) = self.reaction_face(message, reaction, cx);
                let row = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_3()
                    .px_2()
                    .h(px(32.))
                    .t_name()
                    .text_color(palette.foreground)
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(div().flex_none().max_w(px(120.)).truncate().child(shown));
                rows.push(MenuItem::Element(row.into_any_element()));
            }
        }
        rows
    }
}

/// How many names stand for those who reacted.
const NAMED: usize = 10;

/// Names in a sentence: the first `most`, and how many more there are.
fn in_short(names: &[String], most: usize) -> String {
    if names.len() > most {
        let more = names.len() - most;
        return format!("{} and {more} more", names[..most].join(", "));
    }
    match names {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        names => names.concat(),
    }
}

/// The size to show a preview of `size` at: the picture's own, which
/// `dimensions` tells where the preview is a smaller copy. That keeps the
/// copy's shape, as its sender may have turned it.
pub(super) fn full_size(
    size: (u32, u32),
    whole: bool,
    dimensions: Option<(u32, u32)>,
) -> (u32, u32) {
    let Some((w, h)) = dimensions.filter(|_| !whole) else {
        return size;
    };
    let scale = w.max(h) as f32 / size.0.max(size.1).max(1) as f32;
    if scale <= 1. {
        return size;
    }
    (
        (size.0 as f32 * scale).round() as u32,
        (size.1 as f32 * scale).round() as u32,
    )
}

/// The size an image shows at: its own, scaled down to fit, or a default
/// box while its size is unknown.
pub(super) fn image_box(size: Option<(u32, u32)>) -> (f32, f32) {
    let Some((w, h)) = size.filter(|&(w, h)| w > 0 && h > 0) else {
        return (240., 180.);
    };
    let (w, h) = (w as f32, h as f32);
    let scale = (IMAGE_MAX.0 / w).min(IMAGE_MAX.1 / h).min(1.);
    ((w * scale).max(48.), (h * scale).max(48.))
}

/// Says that a message was edited, and shows what it said before when clicked.
fn edited_mark(
    message: &Message,
    palette: &Palette,
    cx: &Context<CaelumApp>,
) -> impl IntoElement + use<> {
    let id = gpui::ElementId::Name(format!("edited-{}", message.id).into());
    let message = message.clone();
    let mark = Button::new(id)
        .accessibility_label("Edited. Show the edit history")
        .py(reach(20.))
        .my(-reach(20.))
        .rounded(px(4.))
        .cursor_pointer()
        .text_color(palette.faint)
        .hover(|d| d.underline())
        .on_click(cx.listener(move |this, _, _, cx| {
            this.chat
                .update(cx, |chat, cx| chat.show_revisions(message.clone(), cx));
            cx.stop_propagation();
        }))
        .child("(edited)");
    with_tooltip(mark, "Edit history")
}

/// Whether a file shows as a picture rather than as a file: a picture, and a
/// video whose picture is there, or that says what its colours are.
fn shows_as_picture(attachment: &Attachment, preview: Option<&Preview>) -> bool {
    match attachment.kind {
        AttachmentKind::Image => true,
        AttachmentKind::Video => {
            matches!(preview, Some(Preview::Ready { .. }))
                || blurred(attachment, IMAGE_MAX.0, IMAGE_MAX.1).is_some()
        }
        AttachmentKind::Audio | AttachmentKind::File => false,
    }
}

/// Whether a picture's box fits a few words. A small one has room for an icon
/// alone.
fn has_room_for_words(w: f32, h: f32) -> bool {
    w >= 140. && h >= 56.
}

/// The box of a picture or video that opens it when tapped.
fn opens(
    frame: gpui::Div,
    message: &Message,
    cx: &Context<CaelumApp>,
) -> gpui::Stateful<gpui::Div> {
    let id = gpui::ElementId::Name(format!("open-{}", message.id).into());
    let message = message.clone();
    frame
        .id(id)
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_attachment(&message, window, cx);
            cx.stop_propagation();
        }))
}

/// The box a picture shows in, or what stands for it.
fn picture_frame(w: f32, h: f32, palette: &Palette) -> gpui::Div {
    div()
        .my_1()
        .w(px(w))
        .h(px(h))
        .rounded(px(8.))
        .overflow_hidden()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_1()
        .relative()
        .bg(palette.muted)
}

/// The colours of a picture, behind what a box of this size shows until it is
/// there.
fn blurred(attachment: &Attachment, w: f32, h: f32) -> Option<gpui::Img> {
    let picture = crate::images::blurred(attachment.blurhash.as_deref()?, w, h)?;
    Some(picture.absolute().top_0().left_0().rounded(px(8.)))
}

/// The start of a picture's caption along its lower edge, where it is one of
/// several side by side; the viewer shows all of it. A video says there how
/// long it lasts, so its caption is at the top.
fn tile_caption(caption: &caelum_core::markup::Rich, kind: AttachmentKind) -> gpui::Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .map(|d| match kind {
            AttachmentKind::Video => d.top_0().rounded_t(px(8.)),
            _ => d.bottom_0().rounded_b(px(8.)),
        })
        .px(px(6.))
        .py(px(2.))
        .bg(gpui::black().opacity(0.6))
        .t_meta()
        .text_color(gpui::white())
        .line_clamp(2)
        .debug_selector(|| "tile-caption".to_owned())
        .child(caption.masked_text())
}

/// Words that stay readable over a picture.
fn over_picture(words: gpui::Div, palette: &Palette) -> gpui::Div {
    words
        .px_2()
        .py_0p5()
        .rounded(px(8.))
        .bg(palette.background.opacity(0.85))
}

/// What stands for a file its sender hides: why, and a button that shows it.
fn render_covered(
    message: &Message,
    attachment: &Attachment,
    tile: Option<(f32, f32)>,
    palette: &Palette,
    cx: &Context<CaelumApp>,
) -> AnyElement {
    let (w, h) = match attachment.kind {
        AttachmentKind::Image | AttachmentKind::Video => image_box(attachment.dimensions),
        AttachmentKind::Audio | AttachmentKind::File => (220., 0.),
    };
    // At least what is in it takes.
    let (w, h) = tile.unwrap_or((w.max(180.), h.max(66. + space::CHIP)));
    let show = match attachment.kind {
        _ if attachment.sticker => "Show sticker",
        AttachmentKind::Image => "Show picture",
        AttachmentKind::Video => "Show video",
        AttachmentKind::Audio => "Show audio",
        AttachmentKind::File => "Show file",
    };
    let reason = attachment.spoiler.as_deref().unwrap_or_default();
    let why = match reason.is_empty() {
        true => "Spoiler".to_owned(),
        false => format!("Spoiler: {reason}"),
    };
    let message = message.clone();
    picture_frame(w, h, palette)
        .when(tile.is_some(), |d| d.my_0())
        .p_2()
        .children(blurred(attachment, w, h))
        .child(over_picture(
            div()
                .max_w_full()
                .t_meta()
                .text_center()
                .line_clamp(2)
                .text_color(palette.muted_foreground)
                .child(why),
            palette,
        ))
        .child(
            action_chip(format!("uncover-{}", message.id), show, None, palette)
                .colors(palette.background, palette.fill_selected)
                .debug_selector(|| "uncover".to_owned())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.uncover(&message, cx);
                    cx.stop_propagation();
                })),
        )
        .into_any_element()
}

/// Over a video's picture in the timeline: that it plays, and for how long.
pub(super) fn play_overlay(duration_ms: Option<u64>) -> impl Iterator<Item = gpui::Div> {
    let shade = gpui::black().opacity(0.55);
    let play = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(44.))
                .rounded_full()
                .bg(shade)
                .child(icon(Icon::Play, 20., gpui::white())),
        );
    let duration = duration_ms.map(|ms| {
        div()
            .absolute()
            .left(px(6.))
            .bottom(px(6.))
            .px(px(6.))
            .rounded(px(6.))
            .bg(shade)
            .t_meta()
            .text_color(gpui::white())
            .child(caelum_core::format_duration(ms))
    });
    [play].into_iter().chain(duration)
}

/// Where a message stands among those around it.
#[derive(Debug, PartialEq)]
struct Place {
    /// It is the first of its day, whose date goes above it.
    new_day: bool,
    /// It starts a group with its sender's picture and name.
    first: bool,
}

impl Place {
    /// `marker` says that the "New messages" line stands above it.
    fn of(message: &Message, previous: Option<&Message>, marker: bool) -> Self {
        let change = message.kind == MessageKind::Change;
        let continued = previous.is_some_and(|p| {
            let changed = p.kind == MessageKind::Change;
            changed == change
                && (change || p.sender_id == message.sender_id)
                && message.timestamp_ms - p.timestamp_ms < GROUP_WINDOW_MS
        });
        let new_day = previous.is_none_or(|p| day(p.timestamp_ms) != day(message.timestamp_ms));
        Self {
            new_day,
            first: !continued || new_day || marker || message.reply_to.is_some(),
        }
    }
}

/// Why an encrypted message may not be from whom it says, to the user.
pub(super) fn doubt_text(doubt: Doubt, own: bool) -> &'static str {
    match (doubt, own) {
        (Doubt::UnverifiedDevice, false) => {
            "Sent from a device its owner has not verified, so it may be someone else’s"
        }
        (Doubt::UnverifiedDevice, true) => "Sent from a session of yours that is not verified",
        (Doubt::UnknownDevice, _) => "Sent from a device that is not known, or was removed",
        (Doubt::NewIdentity, _) => {
            "The identity of its sender changed since you verified them, so it may be someone else"
        }
        (Doubt::OtherSender, _) => "Encrypted by a device that is not its sender’s",
    }
}

/// Whether a message in an encrypted conversation is to be marked as sent in
/// the clear: only what stands out is.
fn stands_out_in_clear(message: &Message) -> bool {
    !message.encrypted
        && !matches!(message.state, MessageState::Sending | MessageState::Failed)
        && !matches!(
            message.kind,
            MessageKind::Redacted
                | MessageKind::Undecryptable
                | MessageKind::Call(_)
                | MessageKind::Change
        )
}

/// A call that someone made, and how it went.
fn render_past_call(message: &Message, call: CallRecord, palette: &Palette) -> gpui::Div {
    let missed = call.outcome == CallOutcome::Unanswered && !message.own;
    let color = match missed {
        true => palette.destructive,
        false => palette.muted_foreground,
    };
    let sign = match (call.outcome, call.video, message.own) {
        (CallOutcome::Declined, ..) => Icon::PhoneOff,
        (CallOutcome::Unanswered, _, false) => Icon::PhoneMissed,
        (_, true, _) => Icon::Video,
        (_, false, true) => Icon::PhoneOutgoing,
        (_, false, false) => Icon::PhoneIncoming,
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .t_body()
        .child(icon(sign, 16., color))
        .child(
            div()
                .min_w_0()
                .text_color(palette.muted_foreground)
                .child(message.body.clone()),
        )
}

/// What opens the thread that a message is in, or starts: itself, unless it
/// says which.
pub(super) fn thread_root(message: &Message) -> String {
    let root = message.in_thread.as_ref().or(message.event_id.as_ref());
    root.unwrap_or(&message.id).clone()
}

/// The sender's name and the time.
fn sender_line(message: &Message, order: u64, palette: &Palette) -> gpui::Div {
    div()
        .flex()
        // Taffy gets no baselines from gpui's text, so the boxes line
        // up at the bottom, and the time's line is as tall as puts
        // its baseline on the name's.
        .items_end()
        .gap_2()
        .min_w_0()
        .child(
            selectable_in_order(
                gpui::ElementId::Name(format!("sender-{}", message.id).into()),
                message.sender_name.clone(),
                order + 1,
            )
            .min_w_0()
            .truncate()
            .t_name()
            .line_height(px(20.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.foreground),
        )
        .child(
            div()
                .flex_none()
                .t_meta()
                .line_height(px(18.))
                .text_color(palette.faint)
                .child(format_time(message.timestamp_ms)),
        )
}

/// What is behind a message's row, away from the pointer: more where it asks
/// for the user's attention.
fn row_fill(message: &Message, selected: bool, palette: &Palette) -> Hsla {
    palette.background.blend(if selected {
        palette.fill_selected
    } else if message.state == MessageState::Failed {
        palette.danger_subtle
    } else if message.mentions_user {
        palette.accent_subtle
    } else {
        gpui::transparent_black()
    })
}

/// The message replied to, on a line above the sender's name.
fn reply_line(reply: ReplyPreview, order: u64, palette: &Palette) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .min_w_0()
        .t_small()
        .child(icon(Icon::CornerUpRight, 14., palette.faint))
        .when(!reply.sender_name.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.muted_foreground)
                    .child(reply.sender_name),
            )
        })
        .child(
            selectable_in_order("quote", reply.body.replace('\n', " "), order)
                .min_w_0()
                .truncate()
                .text_color(palette.faint),
        )
}

/// The date, above the first message of a day.
fn day_line(message: &Message, palette: &Palette) -> gpui::Div {
    let line = || div().flex_1().h(px(1.)).bg(palette.border);
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_4()
        .pt_4()
        .pb_2()
        .child(line())
        .child(
            div()
                .id(gpui::ElementId::Name(format!("day-{}", message.id).into()))
                .role(gpui::Role::Label)
                .aria_value(format_day(message.timestamp_ms))
                .flex_none()
                .t_meta()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.muted_foreground)
                .child(format_day(message.timestamp_ms)),
        )
        .child(line())
}

/// "New messages", above the first that was unread. It notes when it is in
/// sight.
fn unread_line(sight: Rc<UnreadSight>, palette: &Palette) -> gpui::Div {
    let look = gpui::canvas(
        move |bounds, window, _| {
            // The list draws rows beyond its edges too, and cuts them off.
            if window.content_mask().bounds.intersects(&bounds) {
                sight.seen.set(true);
            }
        },
        |_, _, _, _| {},
    );
    div()
        .relative()
        .child(look.absolute().inset_0())
        .flex()
        .items_center()
        .gap_2()
        .pl_4()
        .pr_4()
        .py_2()
        .child(div().flex_1().h(px(1.)).bg(palette.brand))
        .child(
            div()
                .id("unread-line")
                .role(gpui::Role::Label)
                .aria_value("New messages")
                .flex_none()
                .t_meta()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.brand)
                .child("New messages"),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 60 * 60 * 1000;

    fn from(sender: &str, at: i64) -> Message {
        Message::text(format!("{sender}-{at}"), sender, "hi", at)
    }

    #[test]
    fn messages_in_a_row_share_a_header() {
        // Noon, so that no time zone puts a day between them.
        let noon = 12 * HOUR;
        let ana = from("ana", noon);
        let soon = from("ana", noon + 1000);
        let first = |message: &Message, marker| Place::of(message, Some(&ana), marker).first;
        assert!(!first(&soon, false));
        assert!(first(&soon, true), "the New messages line parts them");
        assert!(first(&from("bo", noon + 1000), false));
        assert!(first(&from("ana", noon + GROUP_WINDOW_MS), false));
    }

    #[test]
    fn a_few_names_stand_for_many() {
        let names = ["You", "Ana", "Kofi", "Lee"].map(String::from);
        assert_eq!(in_short(&names[..1], 3), "You");
        assert_eq!(in_short(&names[..2], 3), "You and Ana");
        assert_eq!(in_short(&names[..3], 3), "You, Ana and Kofi");
        assert_eq!(in_short(&names, 3), "You, Ana, Kofi and 1 more");
    }

    #[test]
    fn a_new_day_starts_a_group() {
        let ana = from("ana", 0);
        let place = Place::of(&from("ana", 48 * HOUR), Some(&ana), false);
        assert!(place.new_day && place.first);
        assert!(Place::of(&ana, None, false).new_day);
    }

    #[test]
    fn only_what_could_have_been_encrypted_is_marked() {
        let mut message = from("ana", 0);
        assert!(stands_out_in_clear(&message));
        message.kind = MessageKind::Redacted;
        assert!(!stands_out_in_clear(&message));
        message.kind = MessageKind::Text;
        message.encrypted = true;
        assert!(!stands_out_in_clear(&message));
        message.encrypted = false;
        // It went nowhere.
        message.state = MessageState::Failed;
        assert!(!stands_out_in_clear(&message));
        message.state = MessageState::Sent;
        message.kind = MessageKind::Call(CallRecord {
            video: false,
            outcome: CallOutcome::Declined,
        });
        assert!(!stands_out_in_clear(&message));
    }
}
