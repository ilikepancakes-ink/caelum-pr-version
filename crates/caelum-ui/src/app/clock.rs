// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What time it is for the person a chat is with, where they say which time
//! zone they are in.

use gpui::Context;
use web_time::Duration;

use super::{CaelumApp, SideTab};

const MINUTE_MS: i64 = 60_000;

/// The time in `zone`, beside that of someone `own_offset` seconds east of
/// UTC. `None` where there is no such zone, which others may write there.
fn time_there(zone: &str, now_ms: i64, own_offset: i32) -> Option<String> {
    let zone = jiff::tz::TimeZone::get(zone).ok()?;
    if zone.is_unknown() {
        return None;
    }
    let now = jiff::Timestamp::from_millisecond(now_ms).ok()?;
    let there = now.to_zoned_datetime(zone);
    let minutes = (there.offset().seconds() - own_offset) / 60;
    let apart = match (minutes.abs() / 60, minutes.abs() % 60) {
        (0, 0) => return Some("Their time is the same as yours".to_owned()),
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    };
    let way = if minutes > 0 { "ahead of" } else { "behind" };
    let (hour, minute) = (there.hour(), there.minute());
    Some(format!(
        "Their time is {hour:02}:{minute:02}, {apart} {way} yours"
    ))
}

/// The time now for someone in `zone`, in words.
pub(super) fn time_in(zone: Option<&str>) -> Option<String> {
    let now = chrono::Local::now();
    let own_offset = now.offset().local_minus_utc();
    time_there(zone?, now.timestamp_millis(), own_offset)
}

impl CaelumApp {
    /// Draws the contact's time again each minute while it shows.
    pub(super) fn keep_time(&mut self, cx: &mut Context<Self>) {
        let chat = self.chat.read(cx);
        let shows = self.open.show_details
            && self.open.tab == SideTab::Info
            && chat
                .active()
                .zip(chat.active_conversation.as_ref())
                .and_then(|(account, id)| account.conversations.get(id))
                .is_some_and(|c| c.time_zone.is_some());
        if !shows {
            self.open.clock = None;
        } else if self.open.clock.is_none() {
            self.open.clock = Some(cx.spawn(async move |this, cx| {
                loop {
                    let now = chrono::Utc::now().timestamp_millis();
                    let left = (MINUTE_MS - now.rem_euclid(MINUTE_MS)).unsigned_abs();
                    let left = Duration::from_millis(left);
                    cx.background_executor().timer(left).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_there_says_how_far_apart_it_is() {
        // 2027-01-15 08:00 UTC, in winter.
        let now = 1_800_000_000_000;
        let at = |zone: &str, own: i32| time_there(zone, now, own);
        assert_eq!(
            at("Europe/Paris", 0).unwrap(),
            "Their time is 09:00, 1 h ahead of yours"
        );
        assert_eq!(
            at("America/New_York", 3600).unwrap(),
            "Their time is 03:00, 6 h behind yours"
        );
        assert_eq!(
            at("Asia/Kolkata", 0).unwrap(),
            "Their time is 13:30, 5 h 30 min ahead of yours"
        );
        assert_eq!(
            at("Europe/Berlin", 3600).unwrap(),
            "Their time is the same as yours"
        );
        for no_zone in ["", "Mars/Olympus", "../../etc/passwd", "Etc/Unknown"] {
            assert_eq!(at(no_zone, 0), None, "{no_zone}");
        }
    }
}
