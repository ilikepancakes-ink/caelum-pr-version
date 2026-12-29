// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Days and times as people read them.

use std::cell::Cell;

use crate::i18n::t;
use chrono::{DateTime, Datelike as _, Local, TimeZone as _, Timelike as _};

thread_local! {
    /// The user reads times as 9:51 PM, not as 21:51. Everything is drawn on
    /// one thread.
    static TWELVE_HOURS: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn set_twelve_hours(on: bool) {
    TWELVE_HOURS.set(on);
}

/// The local time at `ms` milliseconds since the Unix epoch.
pub(crate) fn local(ms: i64) -> Option<DateTime<Local>> {
    Local.timestamp_millis_opt(ms).single()
}

/// The year and the day in it.
pub(crate) fn day_of(ms: i64) -> Option<(i32, u32)> {
    local(ms).map(|t| (t.year(), t.ordinal()))
}

/// A time of day, on the clock the user chose.
pub(crate) fn clock(hour: u32, minute: u32) -> String {
    if !TWELVE_HOURS.get() {
        return format!("{hour:02}:{minute:02}");
    }
    let half = if hour < 12 { "AM" } else { "PM" };
    format!("{}:{minute:02} {half}", (hour + 11) % 12 + 1)
}

/// The time of day.
pub(crate) fn format_time(ms: i64) -> String {
    local(ms)
        .map(|t| clock(t.hour(), t.minute()))
        .unwrap_or_default()
}

/// In the way `pattern` says, with the names of the user's language.
fn written(at: DateTime<Local>, pattern: &str) -> String {
    let names = crate::i18n::language().calendar();
    at.format_localized(pattern, names).to_string()
}

/// The day, in full.
pub(crate) fn format_day(ms: i64) -> String {
    local(ms)
        .map(|t| day_from(t, Local::now()))
        .unwrap_or_default()
}

/// When something was, as short as says it: its time today, or its day.
pub(crate) fn format_brief(ms: i64) -> String {
    local(ms)
        .map(|t| brief_from(t, Local::now()))
        .unwrap_or_default()
}

/// How many midnights lie between two times.
fn days_ago(t: DateTime<Local>, now: DateTime<Local>) -> i64 {
    (now.date_naive() - t.date_naive()).num_days()
}

fn day_from(at: DateTime<Local>, now: DateTime<Local>) -> String {
    match days_ago(at, now) {
        0 => t("today").into(),
        1 => t("yesterday").into(),
        _ if at.year() == now.year() => written(at, t("date-long")),
        _ => written(at, t("date-long-year")),
    }
}

fn brief_from(at: DateTime<Local>, now: DateTime<Local>) -> String {
    match days_ago(at, now) {
        0 => clock(at.hour(), at.minute()),
        1 => t("yesterday").into(),
        2..7 => written(at, "%a"),
        _ if at.year() == now.year() => written(at, t("date-short")),
        _ => written(at, t("date-short-year")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(month: u32, day: u32, hour: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2027, month, day, hour, 5, 0)
            .unwrap()
    }

    #[test]
    fn the_clock_goes_to_twelve_or_twenty_four() {
        assert_eq!(clock(0, 5), "00:05");
        assert_eq!(clock(21, 51), "21:51");
        set_twelve_hours(true);
        for (hour, says) in [
            (0, "12:05 AM"),
            (9, "9:05 AM"),
            (12, "12:05 PM"),
            (21, "9:05 PM"),
        ] {
            assert_eq!(clock(hour, 5), says);
        }
        set_twelve_hours(false);
    }

    #[test]
    fn days_are_named_from_today() {
        let now = at(3, 12, 9);
        // Late last night is yesterday, however few hours ago.
        assert_eq!(day_from(at(3, 11, 23), now), "Yesterday");
        assert_eq!(day_from(at(3, 12, 1), now), "Today");
        assert_eq!(day_from(at(3, 10, 9), now), "Wednesday, March 10");
        let last_year = now - chrono::Duration::days(100);
        assert_eq!(day_from(last_year, now), "December 2, 2026");

        assert_eq!(brief_from(at(3, 12, 1), now), "01:05");
        assert_eq!(brief_from(at(3, 11, 23), now), "Yesterday");
        assert_eq!(brief_from(at(3, 6, 9), now), "Sat");
        assert_eq!(brief_from(at(3, 5, 9), now), "Mar 5");
        assert_eq!(brief_from(last_year, now), "Dec 2026");
        // A sender's clock may be ahead.
        assert_eq!(brief_from(at(3, 14, 9), now), "Mar 14");
    }
}
