// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The dialog that shows what an edited message said before.

use caelum_core::{Message, MessageKind, Revision};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
};

use super::{CaelumApp, format_day, format_time, message_order};
use crate::dialog::dialog;
use crate::theme::{Palette, Type as _};
use crate::widgets::{ButtonKind, button};
use crate::zoom::px;

/// One version of `message` as a message of its own, `ix` in the list.
fn version(message: &Message, ix: usize, said: &Revision) -> Message {
    let unread = "This version cannot be read on this device.";
    let mut version = Message::text(
        format!("{}-version-{ix}", message.id),
        message.sender_id.clone(),
        said.body.as_deref().unwrap_or(unread),
        said.timestamp_ms,
    );
    version.sender_name = message.sender_name.clone();
    version.own = message.own;
    version.formatted = said.formatted.clone();
    version.kind = match said.body {
        Some(_) => message.kind,
        None => MessageKind::Undecryptable,
    };
    version
}

impl CaelumApp {
    pub(super) fn render_revisions(
        &self,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let shown = self.chat.read(cx).open_revisions()?;
        let line = |text: String, color| div().t_small().text_color(color).child(text);
        let body = match &shown.listed {
            Some(Ok(said)) => {
                let last = said.len().saturating_sub(1);
                // The newest first, as it is what the message says now.
                let versions = said.iter().rev().enumerate().map(|(ix, said)| {
                    let message = version(&shown.message, ix, said);
                    let rich = self.message_rich(&message, cx);
                    // After the messages behind the dialog.
                    let order = message_order(self.messages.shown.len() + ix);
                    let when = format!(
                        "{}, {}",
                        format_day(said.timestamp_ms),
                        format_time(said.timestamp_ms)
                    );
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .when(ix > 0, |d| {
                            d.pt_3().border_t_1().border_color(palette.border)
                        })
                        .child(
                            div()
                                .t_meta()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(palette.muted_foreground)
                                .child(match ix == last {
                                    true => format!("Original · {when}"),
                                    false => when,
                                }),
                        )
                        .child(self.render_message_text(&message, &rich, order, palette, cx))
                });
                div().flex().flex_col().gap_3().children(versions)
            }
            Some(Err(error)) => div().child(line(
                format!("Couldn’t load the edits: {error}"),
                palette.destructive,
            )),
            None => div().child(line("Loading the edits…".into(), palette.muted_foreground)),
        };
        let overlay = div()
            .id("revisions-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center();
        let layer = self
            .hooks
            .pad_dialog(overlay, 16.)
            .bg(gpui::black().opacity(0.5))
            .occlude()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .w_full()
                    .max_w(px(520.))
                    .max_h_full()
                    .p_5()
                    .rounded(px(12.))
                    .bg(palette.surface)
                    .border_1()
                    .border_color(palette.border)
                    .shadow_lg()
                    .child(
                        div()
                            .flex_none()
                            .t_title()
                            .text_color(palette.foreground)
                            .child("Edit history"),
                    )
                    .child(
                        div()
                            .id("revisions")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(body),
                    )
                    .child(div().flex().flex_none().justify_end().child(button(
                        "revisions-close",
                        "Close",
                        ButtonKind::Ghost,
                        palette,
                        cx.listener(|this, _, _, cx| {
                            this.chat.update(cx, |chat, cx| chat.close_revisions(cx));
                        }),
                    ))),
            );
        Some(dialog("revisions-overlay", "Edit history", layer).into_any_element())
    }
}
