// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Files their sender hides until someone asks to see them (MSC4193). ruma
//! has no fields for that, so they are read from the event's JSON.

use matrix_sdk::ruma::events::AnySyncTimelineEvent;
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk_ui::timeline::EventTimelineItem;
use serde_json::{Map, Value};

const HIDDEN: &str = "page.codeberg.everypizza.msc4193.spoiler";
const REASON: &str = "page.codeberg.everypizza.msc4193.spoiler.reason";
const STABLE: &str = "m.spoiler";

/// What a hidden file's content says besides what ruma writes.
pub fn content(reason: &str) -> Map<String, Value> {
    let mut content = Map::from_iter([(HIDDEN.to_owned(), true.into())]);
    if !reason.is_empty() {
        content.insert(REASON.to_owned(), reason.into());
    }
    content
}

/// Why a file is hidden, by its content: empty where that gives no reason,
/// `None` if it is not hidden. The proposal has an object with the reason,
/// other apps a flag and the reason beside it.
pub fn of(content: &Map<String, Value>) -> Option<String> {
    let text = |value: Option<&Value>| {
        let text = value.and_then(Value::as_str).unwrap_or_default();
        text.trim().to_owned()
    };
    let beside = text(content.get(REASON));
    let reason = match content.get(STABLE).or_else(|| content.get(HIDDEN)) {
        Some(Value::Object(spoiler)) => text(spoiler.get("reason")),
        Some(Value::Bool(true)) => String::new(),
        None if !beside.is_empty() => String::new(),
        _ => return None,
    };
    Some(if reason.is_empty() { beside } else { reason })
}

/// Why the file of a message is hidden. An edit may have lost that, as when
/// its sender's app does not know of it, so what the message said at first
/// counts too.
pub fn of_event(event: &EventTimelineItem) -> Option<String> {
    let said = |raw: &Raw<AnySyncTimelineEvent>, edit: bool| {
        let mut content: Map<String, Value> = raw.get_field("content").ok()??;
        if edit {
            let Value::Object(new) = content.remove("m.new_content")? else {
                return None;
            };
            content = new;
        }
        of(&content)
    };
    event
        .latest_edit_json()
        .and_then(|raw| said(raw, true))
        .or_else(|| said(event.original_json()?, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_hidden_file_is_told_from_one_that_is_not() {
        let of = |content: Value| of(content.as_object().unwrap());
        let gives = |reason: &str| Some(reason.to_owned());
        assert_eq!(of(json!({ "body": "cat.png" })), None);
        assert_eq!(of(json!({ HIDDEN: false, REASON: "the end" })), None);
        assert_eq!(of(json!({ HIDDEN: null })), None);
        assert_eq!(of(json!({ HIDDEN: true })), gives(""));
        assert_eq!(
            of(json!({ HIDDEN: true, REASON: " the end " })),
            gives("the end")
        );
        assert_eq!(of(json!({ REASON: "the end" })), gives("the end"));
        assert_eq!(
            of(json!({ HIDDEN: { "reason": "the end" } })),
            gives("the end")
        );
        assert_eq!(
            of(json!({ STABLE: { "reason": "the end" } })),
            gives("the end")
        );
        assert_eq!(of(json!({ STABLE: {} })), gives(""));
    }

    #[test]
    fn what_is_written_is_read_again() {
        for reason in ["", "the end"] {
            assert_eq!(of(&content(reason)).as_deref(), Some(reason));
        }
    }
}
