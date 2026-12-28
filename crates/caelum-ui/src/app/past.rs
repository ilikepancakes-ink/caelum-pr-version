// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Going to a day in the open conversation or thread: the calendar to pick it from, and
//! the messages from then on, in place of the newest.

use chrono::{Local, TimeZone as _};
use gpui::{
    AnyElement, AppContext as _, Context, FontWeight, InteractiveElement as _, IntoElement,
    ListOffset, ParentElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
};
use gpui_base::{Calendar, CalendarEvent, CalendarItemKind, CalendarState, Date, Matcher};
use jiff::civil::Weekday;

use super::open::Panel;
use super::{CaelumApp, local};
use crate::icons::{Icon, icon};
use crate::layout::Edge as _;
use crate::theme::{Palette, Type as _};
use crate::widgets::{ButtonKind, Tone, button, icon_button_in, notice};
use crate::zoom::px;

/// How wide and high a day is in the calendar.
const DAY: f32 = 40.;

/// What a calendar calls its months and the days of its weeks.
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];

/// When a day starts here. Where the clocks go forward at midnight, that is
/// an hour later.
fn start_of_day(year: i32, month: u32, day: u32) -> Option<i64> {
    (0..=1).find_map(|hour| {
        let start = Local.with_ymd_and_hms(year, month, day, hour, 0, 0);
        start.earliest().map(|start| start.timestamp_millis())
    })
}

impl CaelumApp {
    /// Whether the open conversation or thread can show its messages from a
    /// day on.
    pub(super) fn finds_days(&self, cx: &gpui::App) -> bool {
        let chat = self.chat.read(cx);
        let conversation = chat
            .active()
            .zip(chat.active_conversation.as_ref())
            .and_then(|(account, id)| account.conversations.get(id));
        chat.capabilities().finds_dates && conversation.is_some_and(|c| c.joined())
    }

    pub(super) fn close_days(&mut self) {
        self.open.panel = None;
        self.open.calendar = None;
    }

    /// Shows the calendar to pick a day from.
    pub(super) fn pick_day(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let calendar = cx.new(|cx| {
            let calendar = CalendarState::new(window, cx);
            let today = calendar.today();
            // Nobody wrote anything on the days to come.
            calendar.disabled_matcher(Matcher::interval(None, Some(today)))
        });
        let focus = calendar.read(cx).focus_handle.clone();
        focus.focus(window, cx);
        let picked = cx.subscribe_in(
            &calendar,
            window,
            |this, _, event: &CalendarEvent, window, cx| {
                let CalendarEvent::Selected(Date::Single(Some(day))) = event else {
                    return;
                };
                let (year, month) = (i32::from(day.year()), day.month() as u32);
                if let Some(start) = start_of_day(year, month, day.day() as u32) {
                    this.go_to_day(start, window, cx);
                }
            },
        );
        self.open.calendar = Some((calendar, picked));
        self.open.panel = Some(Panel::Days);
        cx.notify();
    }

    /// Shows the open conversation or thread from this time on.
    pub(super) fn go_to_day(&mut self, from_ms: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.close_days();
        let chat = self.chat.read(cx);
        let timeline = chat.active_timeline().filter(|_| !chat.shows_past());
        // Among the messages loaded already.
        let near = timeline.is_some_and(|t| {
            let oldest = t.messages().iter().map(|m| m.timestamp_ms).min();
            t.at_start || oldest.is_some_and(|oldest| oldest < from_ms)
        });
        let newest = self.messages.shown.iter().map(|m| m.timestamp_ms).max();
        if near && newest.is_none_or(|newest| newest < from_ms) {
            self.chat.update(cx, |chat, cx| {
                chat.set_notice("There are no messages from that day on.".to_owned(), cx)
            });
        } else if near {
            self.show_from(from_ms);
        } else {
            self.leave_timeline(window, cx);
            self.chat.update(cx, |chat, cx| chat.open_past(from_ms, cx));
            self.open.show_from = Some(from_ms);
            self.sync_timeline(cx);
        }
        cx.notify();
    }

    /// Puts the first message from this time on at the top.
    fn show_from(&mut self, from_ms: i64) {
        let mut messages = self.messages.shown.iter();
        let first = messages.position(|m| m.timestamp_ms >= from_ms);
        let item_ix = first.unwrap_or(self.messages.shown.len().saturating_sub(1));
        self.messages.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(0.),
        });
    }

    /// Goes to where the messages from a day on start, once they are there.
    pub(super) fn show_past_start(&mut self) {
        if !self.messages.shown.is_empty()
            && let Some(from_ms) = self.open.show_from.take()
        {
            self.show_from(from_ms);
        }
    }

    /// Back to the newest messages from those of a day on.
    pub(super) fn close_past(&mut self, cx: &mut Context<Self>) {
        // Nothing can be edited from there.
        self.drop_timeline(cx);
        self.chat.update(cx, |chat, cx| chat.close_past(cx));
        self.sync_timeline(cx);
        self.messages.jump_to_end();
    }

    /// Whether a message sent then is not among those from a day on that
    /// show, nor before them.
    pub(super) fn is_after_past(&self, sent_ms: Option<i64>, cx: &gpui::App) -> bool {
        let chat = self.chat.read(cx);
        let Some(past) = chat.shown_past() else {
            return false;
        };
        let oldest = past.timeline.messages().iter().map(|m| m.timestamp_ms);
        let oldest = oldest.min().unwrap_or(past.from_ms);
        sent_ms.is_none_or(|sent| sent >= oldest)
    }

    /// The calendar, in a strip under the conversation's header.
    pub(super) fn render_days(&self, palette: &Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let (calendar, _) = self.open.calendar.as_ref()?;
        let colors = *palette;
        let days = Calendar::new("days", calendar)
            .first_day_of_week(Weekday::Monday)
            .label(|kind, value| {
                let index = usize::try_from(value).unwrap_or_default();
                match kind {
                    CalendarItemKind::Weekday => WEEKDAYS[index % 7].into(),
                    CalendarItemKind::Month | CalendarItemKind::MonthToggle => {
                        MONTHS[index.saturating_sub(1) % 12].into()
                    }
                    _ => value.to_string().into(),
                }
            })
            .item(move |item, state, _, _| {
                let kind = state.kind();
                let square = matches!(
                    kind,
                    CalendarItemKind::Previous
                        | CalendarItemKind::Next
                        | CalendarItemKind::Weekday
                        | CalendarItemKind::Day
                );
                let ink = match (state.is_active(), state.is_muted() || state.is_disabled()) {
                    (true, _) => colors.primary_foreground,
                    (false, true) => colors.muted_foreground,
                    (false, false) => colors.foreground,
                };
                let hover = colors.fill_hover;
                let item = match kind {
                    CalendarItemKind::Previous => {
                        item.clear_children()
                            .child(icon(Icon::ChevronLeft, 16., ink))
                    }
                    CalendarItemKind::Next => {
                        item.clear_children()
                            .child(icon(Icon::ChevronRight, 16., ink))
                    }
                    _ => item,
                };
                item.flex()
                    .items_center()
                    .justify_center()
                    .h(px(DAY))
                    .map(|d| match square {
                        true => d.w(px(DAY)),
                        false => d.px_3(),
                    })
                    .rounded(px(8.))
                    .t_small()
                    .text_color(ink)
                    .when(kind == CalendarItemKind::Weekday, |d| {
                        d.font_weight(FontWeight::MEDIUM)
                    })
                    .when(state.is_today() && !state.is_active(), |d| {
                        d.border_1().border_color(colors.brand)
                    })
                    .when(state.is_active(), |d| d.bg(colors.primary))
                    .when(!state.is_disabled() && !state.is_active(), |d| {
                        d.cursor_pointer().hover(move |s| s.bg(hover))
                    })
                    .into_any_element()
            })
            .w(px(7. * DAY));
        Some(
            div()
                .id("days-panel")
                .debug_selector(|| "days-panel".into())
                .flex()
                .flex_col()
                .flex_none()
                .gap_1()
                .px_4()
                .py_2()
                .border_b_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .child(
                    div()
                        .flex()
                        .items_center()
                        // The close button under the header's last one.
                        .icon_at_end()
                        .child(
                            div()
                                .flex_1()
                                .t_small()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(palette.foreground)
                                .child("Go to a day"),
                        )
                        .child(icon_button_in(
                            "days-close",
                            Icon::X,
                            16.,
                            palette.muted_foreground,
                            "Close",
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.close_days();
                                cx.notify();
                            }),
                        )),
                )
                .child(div().flex().justify_center().pb_2().child(days))
                .into_any_element(),
        )
    }

    /// In place of the composer while messages from a day on show.
    pub(super) fn render_past_bar(
        &self,
        from_ms: i64,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let day = local(from_ms).map(|t| t.format("%B %-d, %Y").to_string());
        let text = format!("Messages from {} on", day.unwrap_or_default());
        let newest = button(
            "past-close",
            "Back to the newest",
            ButtonKind::Secondary,
            palette,
            cx.listener(|this, _, _, cx| this.close_past(cx)),
        );
        notice(
            Tone::Info,
            Icon::CalendarDays,
            text,
            vec![newest.into_any_element()],
            palette,
        )
        // At the pane's foot, its line is on the messages' side.
        .border_b_0()
        .border_t_1()
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Timelike as _;

    #[test]
    fn a_day_starts_at_midnight_here() {
        let start = start_of_day(2024, 3, 9).unwrap();
        let start = local(start).unwrap();
        assert_eq!(start.format("%Y-%m-%d").to_string(), "2024-03-09");
        assert!(start.hour() <= 1);
        assert_eq!(start.minute(), 0);
        assert!(start_of_day(2024, 2, 30).is_none());
    }
}
