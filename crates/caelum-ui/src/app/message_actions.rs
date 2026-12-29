// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The quickest ways to act on a message: buttons beside the one under the
//! pointer, and pulling one aside with a finger to answer it. Its menu has
//! the rest.

use std::time::Duration;

use caelum_core::{Message, MessageKind, MessageState};
use gpui::{
    AnimationExt as _, AnyElement, App, Bounds, Context, Element, ElementId, GlobalElementId,
    InspectorElementId, InteractiveElement as _, IntoElement, LayoutId, ParentElement as _, Pixels,
    ScrollDelta, ScrollEvent, ScrollSource, StatefulInteractiveElement as _, Styled as _, Task,
    TouchPhase, Window, div,
};

use super::CaelumApp;
use super::emoji::EmojiTarget;
use crate::i18n::t;
use crate::icons::{Icon, icon};
use crate::theme::{Palette, space};
use crate::widgets::{icon_button_in, target_size};
use crate::zoom::px;

/// How far a message is pulled aside to answer it.
const ANSWERS: f32 = 56.;
/// How much of the way a message goes along with the finger from there on.
const BEYOND: f32 = 0.2;
/// A message going back to its place.
const RETURN: Duration = Duration::from_millis(180);

/// The message whose buttons show.
#[derive(Default)]
pub(super) struct Pointed {
    /// The one under the pointer.
    row: Option<String>,
    /// The one whose buttons are: they reach over the message above it.
    buttons: Option<String>,
}

impl Pointed {
    fn message(&self) -> Option<&str> {
        self.buttons.as_deref().or(self.row.as_deref())
    }
}

/// A message pulled aside by a finger.
pub(super) struct Pulled {
    id: String,
    /// How far the finger went.
    by: Pixels,
    /// The finger let go, and the message goes back; this ends it.
    returning: Option<Task<()>>,
}

impl Pulled {
    /// How far aside the message is.
    fn shift(&self) -> Pixels {
        let answers = px(ANSWERS);
        let by = self.by.max(px(0.));
        by.min(answers) + (by - answers).max(px(0.)) * BEYOND
    }
}

/// What a button of a message does.
type Act = Box<dyn Fn(&mut CaelumApp, &gpui::ClickEvent, &mut Window, &mut Context<CaelumApp>)>;

impl CaelumApp {
    /// Whether messages can be answered here. While those from a day on show,
    /// there is nowhere to write.
    pub(super) fn answers(&self, cx: &gpui::App) -> bool {
        self.chat.read(cx).features().replies && !self.messages.past
    }

    /// The thread that a message is in or can start, and what to call going
    /// there.
    pub(super) fn thread_from(
        &self,
        message: &Message,
        cx: &gpui::App,
    ) -> Option<(String, &'static str)> {
        let chat = self.chat.read(cx);
        let sent = matches!(
            message.state,
            MessageState::Sent | MessageState::Delivered | MessageState::Read
        );
        // Those not in the room start none.
        let visits = chat.visits();
        let has_one = message.in_thread.is_some() || message.thread.is_some();
        let offered = chat.features().threads
            && sent
            && chat.thread.is_none()
            && message.kind != MessageKind::Redacted
            && (!visits || has_one);
        let label = match visits || message.in_thread.is_some() {
            true => "Open thread",
            false => t("menu-reply-thread"),
        };
        offered.then(|| (super::message::thread_root(message), label))
    }

    /// Opens a thread to write in it.
    pub(super) fn answer_in_thread(
        &mut self,
        root: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_thread(root, window, cx);
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
    }

    /// Whether the buttons of a message show.
    pub(super) fn points_at(&self, id: &str) -> bool {
        self.open.pointed.message() == Some(id)
    }

    /// The pointer moved over a message, or left it.
    pub(super) fn point_at(
        &mut self,
        id: &str,
        over: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // A finger leaves GPUI's pointer where it last was.
        let over = over && !crate::layout::touch_screen() && !window.last_input_was_touch();
        point(&mut self.open.pointed.row, id, over, cx);
    }

    /// Hides the buttons as the messages move from under the pointer.
    pub(super) fn point_at_none(&mut self, cx: &mut Context<Self>) {
        if self.open.pointed.message().is_some() {
            self.open.pointed = Pointed::default();
            cx.notify();
        }
    }

    /// The buttons of the message under the pointer, over its upper edge.
    pub(super) fn render_message_buttons(
        &self,
        message: &Message,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        /// The side of a button.
        const SIDE: f32 = 28.;
        let button = |name: &str, shown: Icon, label: &'static str| {
            let id = format!("{name}-{}", message.id);
            move |act: Act| {
                icon_button_in(
                    gpui::ElementId::Name(id.into()),
                    shown,
                    16.,
                    palette.muted_foreground,
                    label,
                    palette,
                    cx.listener(move |this, event, window, cx| {
                        // They go without the pointer leaving them.
                        this.point_at_none(cx);
                        act(this, event, window, cx);
                        cx.stop_propagation();
                    }),
                )
                .size(target_size(SIDE))
                .rounded(px(6.))
            }
        };
        let features = self.chat.read(cx).features();
        let id = message.id.clone();
        let react = features.reactions.then(|| {
            let id = id.clone();
            button("bar-react", Icon::FaceSlightlySmilingPlus, "React")(Box::new(
                move |this, _, window, cx| {
                    this.toggle_emoji(EmojiTarget::Reaction(id.clone()), window, cx)
                },
            ))
        });
        let reply = self.answers(cx).then(|| {
            let message = message.clone();
            button("bar-reply", Icon::Reply, "Reply")(Box::new(move |this, _, window, cx| {
                this.reply_to(&message, window, cx)
            }))
        });
        let thread = self.thread_from(message, cx).map(|(root, label)| {
            button("bar-thread", Icon::MessagesSquare, label)(Box::new(
                move |this, _, window, cx| this.answer_in_thread(root.clone(), window, cx),
            ))
        });
        let more = {
            let id = id.clone();
            button("bar-more", Icon::EllipsisVertical, "More")(Box::new(
                move |this, event, _, cx| this.open_message_menu(id.clone(), event.position(), cx),
            ))
        };
        let bar = div()
            .id(gpui::ElementId::Name(format!("bar-{id}").into()))
            // Not a part of the message above, which it reaches over.
            .occlude()
            .absolute()
            .top(px(4. - SIDE))
            .right(px(space::GUTTER))
            .flex()
            .p(px(1.))
            .rounded(px(8.))
            .bg(palette.elevated)
            .border_1()
            .border_color(palette.border)
            .shadow(palette.popover_shadow())
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                point(&mut this.open.pointed.buttons, &id, *over, cx)
            }))
            .children(react)
            .children(reply)
            .children(thread)
            .child(more);
        InSight(bar.into_any_element())
    }

    /// Pulls a message aside along with a finger. Letting go of it far enough
    /// from its place answers it.
    pub(super) fn pull_message(
        &mut self,
        message: &Message,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ScrollDelta::Pixels(delta) = event.delta else {
            return;
        };
        if event.source != ScrollSource::Touch {
            return;
        }
        if event.touch_phase == TouchPhase::Started {
            // A finger that starts sideways scrolls nothing until it lifts.
            let pulls = delta.x > px(0.) && delta.y == px(0.) && self.answers(cx);
            self.open.pulled = pulls.then(|| Pulled {
                id: message.id.clone(),
                by: delta.x,
                returning: None,
            });
            if pulls {
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        // What the finger's speed adds once it is gone moves nothing.
        let pulled = self.open.pulled.as_mut();
        let Some(pulled) = pulled.filter(|p| p.id == message.id && p.returning.is_none()) else {
            return;
        };
        pulled.by += delta.x;
        cx.stop_propagation();
        cx.notify();
        if event.touch_phase == TouchPhase::Moved {
            return;
        }
        let far = event.touch_phase == TouchPhase::Ended && pulled.by >= px(ANSWERS);
        pulled.returning = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RETURN).await;
            this.update(cx, |this, cx| {
                this.open.pulled = None;
                cx.notify();
            })
            .ok();
        }));
        if far {
            self.reply_to(message, window, cx);
        }
    }

    /// `row` as far aside as a finger pulled it, with a sign beside it of
    /// what letting go does.
    pub(super) fn render_pulled(
        &self,
        message: &Message,
        row: gpui::Stateful<gpui::Div>,
        palette: &Palette,
    ) -> AnyElement {
        /// The sign's side, and how far it is from the message.
        const SIGN: f32 = 32.;
        const APART: f32 = 8.;
        let pulled = self.open.pulled.as_ref();
        let Some(pulled) = pulled.filter(|p| p.id == message.id) else {
            return row.into_any_element();
        };
        let far = pulled.by >= px(ANSWERS);
        let shift = pulled.shift();
        let (fill, color) = match far {
            true => (palette.primary, palette.primary_foreground),
            false => (palette.muted, palette.muted_foreground),
        };
        let sign = div()
            .absolute()
            // Out of sight until the message makes room for it.
            .left(px(-SIGN - APART))
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .child(
                div()
                    .size(px(SIGN))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(fill)
                    .opacity((shift / px(ANSWERS)).min(1.))
                    .child(icon(Icon::Reply, 16., color)),
            )
            .debug_selector(|| "pulled-to-answer".to_owned());
        let row = row.child(sign);
        if pulled.returning.is_none() {
            return row.left(shift).into_any_element();
        }
        row.with_animation(
            "return-to-place",
            gpui::Animation::new(RETURN).with_easing(crate::motion::ease_out),
            move |d, t| d.left(shift * (1. - t)),
        )
        .into_any_element()
    }
}

/// Notes that the pointer is over what belongs to the message `id`, or left
/// it.
fn point(at: &mut Option<String>, id: &str, over: bool, cx: &mut Context<CaelumApp>) {
    let was = at.as_deref() == Some(id);
    if over != was {
        *at = over.then(|| id.to_owned());
        cx.notify();
    }
}

/// Lower than its place where that is cut off above, as for the message at
/// the top of the timeline.
struct InSight(AnyElement);

impl Element for InSight {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let top = window.content_mask().bounds.top() + px(4.);
        let down = gpui::point(px(0.), (top - bounds.top()).max(px(0.)));
        window.with_element_offset(down, |window| self.0.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_follows_the_finger_until_letting_go_answers() {
        let shift = |by: f32| {
            f32::from(
                Pulled {
                    id: String::new(),
                    by: px(by),
                    returning: None,
                }
                .shift(),
            )
        };
        assert_eq!(shift(-20.), 0.);
        assert_eq!(shift(30.), 30.);
        assert_eq!(shift(ANSWERS), ANSWERS);
        assert!((shift(ANSWERS + 100.) - ANSWERS - 100. * BEYOND).abs() < 0.01);
    }
}
