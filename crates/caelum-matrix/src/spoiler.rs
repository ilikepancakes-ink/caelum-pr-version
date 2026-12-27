// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Files their sender hides until someone asks to see them (MSC4193). ruma
//! has no fields for that, so they are read from the event's JSON.

use matrix_sdk::ruma::events::AnySyncTimelineEvent;
use matrix_sdk::ruma::events::room::message::MessageType;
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

/// The kinds of files in a gallery (MSC4274) that show, as
/// [`gallery::files`](crate::gallery::files) has them.
const SHOWN: [&str; 4] = ["m.image", "m.video", "m.audio", "m.file"];

/// Why each file that a message's content has is hidden, if it is.
fn of_files(content: &Map<String, Value>) -> Vec<Option<String>> {
    let whole = of(content);
    let Some(items) = content.get("itemtypes").and_then(Value::as_array) else {
        return vec![whole];
    };
    let shown = items.iter().filter_map(Value::as_object).filter(|item| {
        let kind = item.get("itemtype").and_then(Value::as_str);
        kind.is_some_and(|kind| SHOWN.contains(&kind))
    });
    shown
        .map(|item| of(item).or_else(|| whole.clone()))
        .collect()
}

/// Why each file of a message is hidden, if it is.
pub fn of_event(event: &EventTimelineItem) -> Vec<Option<String>> {
    of_json(event.original_json(), event.latest_edit_json())
}

/// Why each file of a message is hidden, by its event and the latest edit of
/// that. An edit may have lost it, as when its sender's app does not know of
/// it, so what the message said at first counts too.
pub fn of_json(
    event: Option<&Raw<AnySyncTimelineEvent>>,
    edit: Option<&Raw<AnySyncTimelineEvent>>,
) -> Vec<Option<String>> {
    let files = |raw: &Raw<AnySyncTimelineEvent>| {
        let content = raw.get_field("content").ok()??;
        Some(of_content(content))
    };
    let first = event.and_then(files).unwrap_or_default();
    let Some(edited) = edit.and_then(files) else {
        return first;
    };
    let mut before = first.into_iter();
    let now = edited.into_iter();
    now.map(|now| now.or(before.next().flatten())).collect()
}

/// Why each file of a message with this content is hidden, or of the message
/// that it changes another to.
pub fn of_content(mut content: Map<String, Value>) -> Vec<Option<String>> {
    match content.remove("m.new_content") {
        Some(Value::Object(new)) => of_files(&new),
        _ => of_files(&content),
    }
}

/// What a copy of a message says besides what ruma writes, for the files
/// that are hidden in it, with `reasons` as [`of_event`] has them, to stay so.
pub fn copied(message: &MessageType, reasons: Vec<Option<String>>) -> Option<Map<String, Value>> {
    let mut reasons = reasons.into_iter();
    let MessageType::Gallery(gallery) = message else {
        return Some(content(&reasons.next()??));
    };
    let items = gallery.itemtypes.iter().map(|item| {
        let shown = SHOWN.contains(&item.itemtype());
        let reason = shown.then(|| reasons.next()).flatten().flatten();
        reason.map_or(Value::Null, |reason| Value::Object(content(&reason)))
    });
    let items: Vec<Value> = items.collect();
    let hidden = items.iter().any(|item| !item.is_null());
    hidden.then(|| Map::from_iter([("itemtypes".to_owned(), items.into())]))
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

    #[test]
    fn an_edit_does_not_uncover_a_file() {
        let event = |content: Value| -> Raw<AnySyncTimelineEvent> {
            Raw::new(&json!({ "type": "m.room.message", "content": content }))
                .unwrap()
                .cast_unchecked()
        };
        let hidden = event(json!({ "body": "a.png", HIDDEN: true, REASON: "the end" }));
        let edit = |new: Value| event(json!({ "body": "* a.png", "m.new_content": new }));
        let lost = edit(json!({ "body": "a.png" }));
        let kept = edit(json!({ "body": "a.png", HIDDEN: true }));
        let gives = |reason: &str| vec![Some(reason.to_owned())];
        assert_eq!(of_json(Some(&hidden), None), gives("the end"));
        assert_eq!(of_json(Some(&hidden), Some(&lost)), gives("the end"));
        assert_eq!(of_json(Some(&hidden), Some(&kept)), gives(""));
        // Where only the edit is at hand, as for the list of chats.
        assert_eq!(of_json(Some(&kept), None), gives(""));
        assert_eq!(of_json(None, None), []);
    }

    #[test]
    fn a_gallery_hides_each_of_its_files_or_all() {
        let gallery = |spoiler: Value| {
            let mut content = json!({
                "msgtype": "dm.filament.gallery",
                "body": "",
                "itemtypes": [
                    { "itemtype": "m.image", "body": "a.png", "url": "mxc://example.org/a" },
                    { "itemtype": "org.example.model", "body": "b.obj" },
                    {
                        "itemtype": "m.file",
                        "body": "c.txt",
                        "url": "mxc://example.org/c",
                        STABLE: { "reason": "the end" },
                    },
                ],
            });
            content["m.spoiler"] = spoiler;
            content
        };
        let of_files = |content: &Value| of_files(content.as_object().unwrap());
        let one = gallery(Value::Null);
        assert_eq!(of_files(&one), [None, Some("the end".to_owned())]);
        let all = of_files(&gallery(json!({})));
        assert_eq!(all, [Some(String::new()), Some("the end".to_owned())]);

        let message: MessageType = serde_json::from_value(one.clone()).unwrap();
        assert_eq!(crate::gallery::files(&message).len(), 2);
        let extra = Value::Object(copied(&message, of_files(&one)).unwrap());
        assert_eq!(
            extra,
            json!({ "itemtypes": [null, null, content("the end")] })
        );
        assert_eq!(copied(&message, vec![None, None]), None);
    }
}
