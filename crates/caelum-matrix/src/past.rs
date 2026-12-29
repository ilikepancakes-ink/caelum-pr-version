// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Showing a room, or a thread in it, from a day on, in place of its newest
//! messages: the server says which event was the first then (MSC3030), and a
//! timeline of its own loads what is around it, and more as the user scrolls.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use anyhow::{Context as _, Result, anyhow, bail};
use caelum_core::rt::{JoinHandle, JoinSet};
use caelum_core::{ConversationId, TimelineEvent};
use futures_util::StreamExt as _;
use matrix_sdk::Room;
use matrix_sdk::deserialized_responses::TimelineEvent as SdkEvent;
use matrix_sdk::room::{IncludeRelations, RelationsOptions};
use matrix_sdk::ruma::api::Direction;
use matrix_sdk::ruma::api::client::room::get_event_by_timestamp::v1::Request;
use matrix_sdk::ruma::api::error::ErrorKind;
use matrix_sdk::ruma::events::relation::RelationType;
use matrix_sdk::ruma::{MilliSecondsSinceUnixEpoch, OwnedEventId, UInt, uint};
use matrix_sdk_common::serde_helpers::extract_thread_root;
use matrix_sdk_ui::timeline::{
    RoomExt as _, Timeline, TimelineEventFocusThreadMode, TimelineFocus,
};

use crate::error::SdkResult as _;
use crate::visit::OpenVisit;
use crate::{Session, convert, fetch_replies, load_page};

/// What the ids of the messages start with, for finding their timeline.
pub(crate) const PAST_IDS: &str = "past-";

/// How many events load at first, on both sides of the first one sought.
const AROUND: u16 = 40;

/// Said where a room or thread ends before the day.
const NOTHING_SINCE: &str = "There are no messages from that day on.";

/// The messages from a day on, as a room or thread shows them.
pub(crate) struct OpenPast {
    /// What the ids of these messages start with.
    ids: String,
    /// Once the server has said where they are.
    timeline: Arc<OnceLock<Arc<Timeline>>>,
    task: JoinHandle<()>,
    /// Loading older messages, and newer ones.
    pages: [JoinSet<()>; 2],
}

impl Drop for OpenPast {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Session {
    /// Shows a room's messages from `from_ms` on, or those of the thread that
    /// starts at `thread`, in place of what it showed before; answers
    /// `OpenPast`.
    pub(crate) fn open_past(
        &mut self,
        conversation: ConversationId,
        thread: Option<String>,
        from_ms: i64,
    ) -> Result<()> {
        let room = self.room(&conversation)?;
        let root = thread.as_deref().map(OwnedEventId::try_from).transpose()?;
        let events = self.ctx.events.clone();
        let mut sieve = self.sieve(&room);
        // In a room the user is not in, the SDK knows nobody's name.
        let names = self.visit_to(&conversation).map(OpenVisit::names);
        let visiting = names.is_some();
        let names = names.unwrap_or_default();
        let place = Arc::new(OnceLock::new());
        let found = place.clone();
        let ids = format!("{PAST_IDS}{}:", matrix_sdk::ruma::TransactionId::new());
        let prefix = ids.clone();
        let (id, of) = (conversation.clone(), thread.clone());
        let task = caelum_core::rt::spawn(async move {
            let timeline = match around(&room, root, from_ms, prefix).await {
                Ok(timeline) => Arc::new(timeline),
                Err(e) => {
                    events.send(TimelineEvent::PastFailed {
                        conversation: id,
                        thread: of,
                        from_ms,
                        reason: crate::error::plain(&e),
                    });
                    return;
                }
            };
            let _ = found.set(timeline.clone());
            let own = convert::Own::of(&room);
            let mut converted = convert::Converted::default();
            let mut readers = HashMap::new();
            let mut fetched = HashSet::new();
            let mut named = names.changes();
            let (mut items, mut stream) = timeline.subscribe().await;
            loop {
                crate::name_readers(&room, &items, &own.user, &mut readers).await;
                let shown: Vec<_> = items.iter().cloned().collect();
                let mut messages = convert::messages(&shown, &own, &readers, &mut converted);
                if visiting {
                    names.look_up(&room, &messages);
                    names.apply(&mut messages);
                }
                sieve.keep(&mut messages);
                if !events.send(TimelineEvent::PastReset {
                    conversation: id.clone(),
                    thread: of.clone(),
                    from_ms,
                    messages,
                }) {
                    break;
                }
                fetch_replies(&timeline, &items, &mut fetched);
                tokio::select! {
                    diffs = stream.next() => {
                        let Some(diffs) = diffs else { break };
                        for diff in diffs {
                            diff.apply(&mut items);
                        }
                    }
                    Ok(()) = named.changed() => {}
                    // Messages expired, or someone is banned.
                    Some(()) = sieve.changed() => {}
                }
            }
        });
        let past = OpenPast {
            ids,
            timeline: place,
            task,
            pages: Default::default(),
        };
        self.pasts.insert((conversation, thread), past);
        Ok(())
    }

    /// Loads more of the messages from a day on; answers `LoadPast`.
    pub(crate) fn load_past(
        &mut self,
        conversation: ConversationId,
        thread: Option<String>,
        older: bool,
    ) {
        let place = (conversation, thread);
        let Some(past) = self.pasts.get_mut(&place) else {
            return;
        };
        // Until then the first ones are on their way.
        let Some(timeline) = past.timeline.get().cloned() else {
            return;
        };
        let events = self.ctx.events.clone();
        let jobs = &mut past.pages[usize::from(older)];
        while jobs.try_join_next().is_some() {}
        jobs.abort_all();
        jobs.spawn(async move {
            let result = load_page(&timeline, older).await;
            let (conversation, thread) = place;
            events.send(TimelineEvent::PastPage {
                conversation,
                thread,
                older,
                end: matches!(result, Ok(true)),
                error: result
                    .err()
                    .map(|e| format!("Loading history failed: {}", crate::error::plain(&e))),
            });
        });
    }

    /// The timeline of a room or thread from a day on that has this message,
    /// where that is open.
    pub(crate) fn past_timeline(
        &self,
        conversation: &ConversationId,
        message_id: &str,
    ) -> Result<Arc<Timeline>> {
        self.pasts
            .iter()
            .filter(|((id, _), _)| id == conversation)
            .find(|(_, past)| message_id.starts_with(&past.ids))
            .and_then(|(_, past)| past.timeline.get().cloned())
            .ok_or_else(|| anyhow!("those messages are no longer open"))
    }

    /// Forgets the messages from a day on of a conversation and its threads.
    pub(crate) fn close_pasts(&mut self, conversation: &ConversationId) {
        self.pasts.retain(|(id, _), _| id != conversation);
    }
}

/// The timeline around the first message from `from_ms` on, of a room or of
/// the thread that starts at `root`. The ids of its messages start with `ids`.
async fn around(
    room: &Room,
    root: Option<OwnedEventId>,
    from_ms: i64,
    ids: String,
) -> Result<Timeline> {
    let found = event_since(room, from_ms).await?;
    let (target, thread_mode) = match root {
        Some(root) => (
            reply_since(room, root, &found, from_ms).await?,
            TimelineEventFocusThreadMode::ForceThread,
        ),
        None => (
            message_near(room, found).await?,
            TimelineEventFocusThreadMode::Automatic {
                hide_threaded_events: true,
            },
        ),
    };
    let in_thread = matches!(thread_mode, TimelineEventFocusThreadMode::ForceThread);
    let timeline = room
        .timeline_builder()
        .with_focus(TimelineFocus::Event {
            target,
            num_context_events: AROUND,
            thread_mode,
        })
        .with_internal_id_prefix(ids);
    let timeline = crate::build(timeline)
        .await
        .context("loading the messages of that day")?;
    if in_thread {
        // What is around a reply in the room may hold no other of its thread,
        // and what does not fill the window cannot be scrolled to load more.
        for older in [false, true] {
            load_page(&timeline, older)
                .await
                .context("loading the messages of that day")?;
        }
    }
    Ok(timeline)
}

/// The first event from `from_ms` on that a room has, of whatever kind.
async fn event_since(room: &Room, from_ms: i64) -> Result<OwnedEventId> {
    let since = UInt::try_from(from_ms.max(0)).unwrap_or(UInt::MAX);
    let request = Request::since(room.room_id().to_owned(), MilliSecondsSinceUnixEpoch(since));
    match room.client().send(request).await {
        Ok(found) => Ok(found.event_id),
        Err(e) if e.client_api_error_kind() == Some(&ErrorKind::NotFound) => {
            bail!(NOTHING_SINCE)
        }
        Err(e) if e.client_api_error_kind() == Some(&ErrorKind::Unrecognized) => {
            bail!("Your server cannot look up messages by their day.")
        }
        Err(e) => Err(e).into_anyhow().context("looking up that day"),
    }
}

/// `found`, or an event near it that a room's timeline has: replies in
/// threads are not among its messages.
async fn message_near(room: &Room, found: OwnedEventId) -> Result<OwnedEventId> {
    let around = room
        .event_with_context(&found, true, uint!(50), None)
        .await
        .into_anyhow()
        .context("looking up that day")?;
    let candidates = around
        .event
        .iter()
        .chain(&around.events_after)
        .chain(&around.events_before);
    let near = candidates
        .filter(|event| extract_thread_root(event.raw()).is_none())
        .find_map(|event| event.event_id().map(ToOwned::to_owned));
    Ok(near.unwrap_or(found))
}

/// The first reply from `from_ms` on in the thread that starts at `root`.
/// `found` is the first event of its room then.
async fn reply_since(
    room: &Room,
    root: OwnedEventId,
    found: &OwnedEventId,
    from_ms: i64,
) -> Result<OwnedEventId> {
    let around = room
        .event_with_context(found, true, uint!(2), None)
        .await
        .into_anyhow()
        .context("looking up that day")?;
    let options = RelationsOptions {
        // From before that event, which may be a reply itself.
        from: around.prev_batch_token,
        dir: Direction::Forward,
        limit: Some(uint!(10)),
        include_relations: IncludeRelations::RelationsOfType(RelationType::Thread),
        recurse: false,
    };
    let replies = room
        .relations(root, options)
        .await
        .into_anyhow()
        .context("looking up that day in the thread")?;
    first_since(&replies.chunk, &around.events_before, from_ms)
        .ok_or_else(|| anyhow!(NOTHING_SINCE))
}

/// The first of `replies` that was sent from `from_ms` on. If the clocks of
/// their servers say there is none, it is the last of them, but none of the
/// events `before` that time.
fn first_since(replies: &[SdkEvent], before: &[SdkEvent], from_ms: i64) -> Option<OwnedEventId> {
    let since = |event: &&SdkEvent| {
        let sent = event.raw().get_field::<i64>("origin_server_ts");
        sent.ok().flatten().is_some_and(|sent| sent >= from_ms)
    };
    let is_before = |event: &SdkEvent| before.iter().any(|b| b.event_id() == event.event_id());
    let last = || replies.iter().rev().find(|event| !is_before(event));
    let first = replies.iter().find(since).or_else(last)?;
    first.event_id().map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use matrix_sdk::ruma::serde::Raw;

    use super::*;

    fn sent(id: &str, at: i64) -> SdkEvent {
        let event = serde_json::json!({
            "type": "m.room.message",
            "event_id": id,
            "sender": "@ann:example.org",
            "origin_server_ts": at,
            "content": { "msgtype": "m.text", "body": id },
        });
        SdkEvent::from_plaintext(Raw::from_json_string(event.to_string()).unwrap())
    }

    #[test]
    fn a_day_in_a_thread_starts_at_its_first_reply_since() {
        let (old, new, newer) = (sent("$old", 10), sent("$new", 20), sent("$newer", 30));
        let first = |replies: &[&SdkEvent], before: &[&SdkEvent], from_ms| {
            let owned = |events: &[&SdkEvent]| events.iter().copied().cloned().collect::<Vec<_>>();
            first_since(&owned(replies), &owned(before), from_ms).map(|id| id.to_string())
        };
        let all = [&old, &new, &newer];
        assert_eq!(first(&all, &[&old], 15).as_deref(), Some("$new"));
        // The last reply is from before that day.
        assert_eq!(first(&[&old], &[&old], 15), None);
        assert_eq!(first(&[], &[&old], 15), None);
        // Another server's clock is behind.
        assert_eq!(first(&all, &[&old], 40).as_deref(), Some("$newer"));
    }
}
