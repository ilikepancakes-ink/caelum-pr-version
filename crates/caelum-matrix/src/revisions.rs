// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What an edited message said before (MSC2676). The timeline only keeps the
//! latest edit, so the server is asked for all of them.

use anyhow::{Context as _, Result};
use caelum_core::markup::Rich;
use caelum_core::{ConversationId, Revision, TimelineEvent as UiEvent};
use matrix_sdk::Room;
use matrix_sdk::deserialized_responses::TimelineEvent;
use matrix_sdk::room::{IncludeRelations, RelationsOptions};
use matrix_sdk::ruma::api::Direction;
use matrix_sdk::ruma::events::poll::start::PollContentBlock;
use matrix_sdk::ruma::events::poll::unstable_start::UnstablePollStartContentBlock;
use matrix_sdk::ruma::events::relation::RelationType;
use matrix_sdk::ruma::events::room::message::{MessageType, Relation};
use matrix_sdk::ruma::events::{
    AnySyncMessageLikeEvent, AnySyncTimelineEvent, SyncMessageLikeEvent,
};
use matrix_sdk::ruma::html::{HtmlSanitizerMode, RemoveReplyFallback};
use matrix_sdk::ruma::{OwnedEventId, uint};
use matrix_sdk_common::check_validity_of_replacement_events;

use crate::error::SdkResult as _;
use crate::{Session, convert, gallery, spoiler};

/// How many edits are listed, the latest ones: a bot may write a message in
/// hundreds of them.
const MOST: usize = 200;

impl Session {
    /// Answers `ListRevisions`.
    pub(crate) fn list_revisions(
        &self,
        conversation: ConversationId,
        message: String,
    ) -> Result<()> {
        let room = match self.visit_to(&conversation) {
            Some(visit) => visit.room(),
            None => self.room(&conversation)?,
        };
        let id = OwnedEventId::try_from(message.as_str())?;
        let events = self.ctx.events.clone();
        caelum_core::rt::spawn(async move {
            let result = Box::pin(revisions(&room, id)).await;
            events.send(UiEvent::Revisions {
                conversation,
                message,
                result: result.map_err(|e| format!("{e:#}")),
            });
        });
        Ok(())
    }
}

/// All that the message `id` said, oldest first.
async fn revisions(room: &Room, id: OwnedEventId) -> Result<Vec<Revision>> {
    let original = room
        .load_or_fetch_event(&id, None)
        .await
        .into_anyhow()
        .context("loading the message")?;
    let mut edits = Vec::new();
    let mut from = None;
    while edits.len() < MOST {
        let options = RelationsOptions {
            from,
            dir: Direction::Backward,
            limit: Some(uint!(100)),
            include_relations: IncludeRelations::RelationsOfType(RelationType::Replacement),
            recurse: false,
        };
        let page = room
            .relations(id.clone(), options)
            .await
            .into_anyhow()
            .context("loading its edits")?;
        let done = page.chunk.is_empty();
        edits.extend(page.chunk);
        from = page.next_batch_token;
        if done || from.is_none() {
            break;
        }
    }
    edits.truncate(MOST);
    Ok(listed(&original, edits))
}

/// What a message said at first and after each of the `edits` that count.
fn listed(original: &TimelineEvent, mut edits: Vec<TimelineEvent>) -> Vec<Revision> {
    edits.retain(|edit| changes(edit, original));
    // As the specification orders them, which is not as they arrived.
    edits.sort_by_key(|edit| (edit.timestamp(), edit.event_id().map(ToOwned::to_owned)));
    std::iter::once(revision(original, original))
        .chain(edits.iter().map(|edit| revision(edit, original)))
        .collect()
}

/// Whether `edit` is one that may change `original`.
fn changes(edit: &TimelineEvent, original: &TimelineEvent) -> bool {
    let encrypted =
        |event: &TimelineEvent| event.kind.is_utd() || event.encryption_info().is_some();
    if edit.kind.is_utd() || original.kind.is_utd() {
        // There is not more to tell of one that cannot be read.
        return edit.sender().is_some()
            && edit.sender() == original.sender()
            && (encrypted(edit) || !encrypted(original));
    }
    let info = |event: &TimelineEvent| event.encryption_info().cloned();
    check_validity_of_replacement_events(
        original.raw(),
        info(original).as_deref(),
        edit.raw(),
        info(edit).as_deref(),
    )
    .inspect_err(|e| log::debug!("an edit that does not count: {e}"))
    .is_ok()
}

/// What a message said by `event`: `original`, or an edit of it.
fn revision(event: &TimelineEvent, original: &TimelineEvent) -> Revision {
    let (body, formatted) = said(event, original).unzip();
    Revision {
        timestamp_ms: event.timestamp().map_or(0, |at| i64::from(at.0)),
        body,
        formatted: formatted.flatten(),
    }
}

/// The text of a message by its event or an edit of it, or what stands for a
/// file or a poll.
fn said(event: &TimelineEvent, original: &TimelineEvent) -> Option<(String, Option<Rich>)> {
    let AnySyncTimelineEvent::MessageLike(content) = event.raw().deserialize().ok()? else {
        return None;
    };
    match content {
        AnySyncMessageLikeEvent::RoomMessage(SyncMessageLikeEvent::Original(message)) => {
            let content = message.content;
            let (mut msgtype, replies) = match content.relates_to {
                Some(Relation::Replacement(edit)) => (edit.new_content.msgtype, false),
                Some(Relation::Reply(_) | Relation::Thread(_)) => (content.msgtype, true),
                _ => (content.msgtype, false),
            };
            if replies {
                // Older clients repeat there what the message replies to.
                msgtype.sanitize(HtmlSanitizerMode::Compat, RemoveReplyFallback::Yes);
            }
            Some(message_text(&msgtype, event, original))
        }
        AnySyncMessageLikeEvent::UnstablePollStart(SyncMessageLikeEvent::Original(poll)) => {
            Some((unstable_poll(poll.content.poll_start()), None))
        }
        AnySyncMessageLikeEvent::PollStart(SyncMessageLikeEvent::Original(poll)) => Some((
            stable_poll(match &poll.content.relates_to {
                Some(Relation::Replacement(edit)) => &edit.new_content.poll,
                _ => &poll.content.poll,
            }),
            None,
        )),
        _ => None,
    }
}

fn message_text(
    msgtype: &MessageType,
    event: &TimelineEvent,
    original: &TimelineEvent,
) -> (String, Option<Rich>) {
    match convert::message_type(msgtype) {
        (_, caption, Some(file)) if caption.trim().is_empty() => {
            let more = gallery::files(msgtype).len().saturating_sub(1);
            let hidden = spoiler::of_json(Some(original.raw()), Some(event.raw()));
            (convert::files_line(file, more, hidden), None)
        }
        (_, text, _) => (text, convert::rich(msgtype)),
    }
}

fn unstable_poll(poll: &UnstablePollStartContentBlock) -> String {
    let answers = poll.answers.iter().map(|answer| answer.text.as_str());
    poll_text(&poll.question.text, answers)
}

fn stable_poll(poll: &PollContentBlock) -> String {
    let answers = poll.answers.iter();
    poll_text(
        poll.question.text.find_plain().unwrap_or_default(),
        answers.map(|answer| answer.text.find_plain().unwrap_or_default()),
    )
}

/// A poll's question and the answers there are, a line each.
fn poll_text<'a>(question: &str, answers: impl Iterator<Item = &'a str>) -> String {
    let answers = answers.map(|answer| format!("\n• {answer}"));
    std::iter::once(question.to_owned())
        .chain(answers)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use matrix_sdk::ruma::serde::Raw;
    use serde_json::{Value, json};

    fn event(id: &str, sender: &str, at: i64, kind: &str, content: Value) -> TimelineEvent {
        let event = json!({
            "type": kind,
            "event_id": id,
            "sender": sender,
            "origin_server_ts": at,
            "content": content,
        });
        TimelineEvent::from_plaintext(Raw::new(&event).unwrap().cast_unchecked())
    }

    fn edit(id: &str, sender: &str, at: i64, new: Value) -> TimelineEvent {
        let mut content = json!({
            "m.new_content": new,
            "m.relates_to": { "rel_type": "m.replace", "event_id": "$first" },
        });
        for (key, value) in new.as_object().unwrap() {
            content[key] = value.clone();
        }
        event(id, sender, at, "m.room.message", content)
    }

    fn text(body: &str) -> Value {
        json!({ "msgtype": "m.text", "body": body })
    }

    /// When each version was written, and what it said.
    fn told(original: &TimelineEvent, edits: Vec<TimelineEvent>) -> Vec<(i64, String)> {
        let listed = listed(original, edits).into_iter();
        listed
            .map(|said| (said.timestamp_ms, said.body.unwrap()))
            .collect()
    }

    #[test]
    fn versions_are_listed_in_the_order_they_were_written() {
        let ann = "@ann:example.org";
        let first = event("$first", ann, 1, "m.room.message", text("helo"));
        let edits = vec![
            edit("$c", ann, 30, text("hello all")),
            edit("$b", ann, 20, text("hello")),
            // Nobody else can change what Ann said.
            edit("$x", "@bo:example.org", 25, text("bye")),
            // Without anything new, it changes nothing.
            event("$y", ann, 26, "m.room.message", text("what?")),
        ];
        assert_eq!(
            told(&first, edits),
            [
                (1, "helo".to_owned()),
                (20, "hello".to_owned()),
                (30, "hello all".to_owned())
            ]
        );
    }

    #[test]
    fn a_version_has_its_formatting_but_not_the_message_it_replies_to() {
        let ann = "@ann:example.org";
        let first = event(
            "$first",
            ann,
            1,
            "m.room.message",
            json!({
                "msgtype": "m.text",
                "body": "> <@bo:example.org> really?\n\nyes",
                "format": "org.matrix.custom.html",
                "formatted_body":
                    "<mx-reply><blockquote>really?</blockquote></mx-reply><b>yes</b>",
                "m.relates_to": { "m.in_reply_to": { "event_id": "$other" } },
            }),
        );
        let listed = listed(&first, Vec::new());
        assert_eq!(listed[0].body.as_deref(), Some("yes"));
        let formatted = listed[0].formatted.as_ref().unwrap();
        assert_eq!(formatted.blocks[0].text, "yes");
        assert_eq!(formatted.blocks[0].spans.len(), 1);
    }

    #[test]
    fn a_file_without_a_caption_says_what_it_is() {
        let ann = "@ann:example.org";
        let photo = |body: &str| {
            json!({
                "msgtype": "m.image",
                "body": body,
                "filename": "cat.png",
                "url": "mxc://example.org/cat",
            })
        };
        let first = event("$first", ann, 1, "m.room.message", photo("cat.png"));
        let edits = vec![edit("$b", ann, 2, photo("My cat"))];
        let told = told(&first, edits);
        assert!(told[0].1.contains("cat.png"), "{told:?}");
        assert_eq!(told[1].1, "My cat");
    }

    #[test]
    fn a_poll_s_versions_have_its_answers() {
        let ann = "@ann:example.org";
        let poll = |question: &str| {
            json!({
                "question": { "org.matrix.msc1767.text": question },
                "answers": [
                    { "id": "1", "org.matrix.msc1767.text": "Yes" },
                    { "id": "2", "org.matrix.msc1767.text": "No" },
                ],
            })
        };
        let kind = "org.matrix.msc3381.poll.start";
        let first = event("$first", ann, 1, kind, json!({ kind: poll("Lunch") }));
        let change = json!({
            "m.new_content": { kind: poll("Lunch?") },
            "m.relates_to": { "rel_type": "m.replace", "event_id": "$first" },
        });
        let change = event("$b", ann, 2, kind, change);
        let expected = ["Lunch\n• Yes\n• No", "Lunch?\n• Yes\n• No"];
        let told = told(&first, vec![change]);
        assert_eq!(
            told.iter().map(|(_, text)| text).collect::<Vec<_>>(),
            expected
        );
    }

    #[test]
    fn a_version_that_cannot_be_decrypted_is_listed_without_its_text() {
        use matrix_sdk::deserialized_responses::{UnableToDecryptInfo, UnableToDecryptReason};
        let locked = |id: &str, sender: &str, at: i64| {
            let content = json!({
                "algorithm": "m.megolm.v1.aes-sha2",
                "ciphertext": "x",
                "session_id": "y",
            });
            let event = event(id, sender, at, "m.room.encrypted", content);
            TimelineEvent::from_utd(
                event.raw().clone(),
                UnableToDecryptInfo {
                    session_id: None,
                    reason: UnableToDecryptReason::Unknown,
                },
            )
        };
        let ann = "@ann:example.org";
        let first = locked("$first", ann, 1);
        let edits = vec![
            locked("$b", ann, 2),
            locked("$x", "@bo:example.org", 3),
            // The server could have made this one up.
            edit("$y", ann, 4, text("bye")),
        ];
        let listed = listed(&first, edits);
        let told: Vec<_> = listed.iter().map(|r| (r.timestamp_ms, &r.body)).collect();
        assert_eq!(told, [(1, &None), (2, &None)]);
    }
}
