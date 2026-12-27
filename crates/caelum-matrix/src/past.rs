// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Showing a room from a day on, in place of its newest messages: the server
//! says which event was the first then (MSC3030), and a timeline of its own
//! loads what is around it, and more as the user scrolls.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use anyhow::{Context as _, Result, anyhow, bail};
use caelum_core::rt::{JoinHandle, JoinSet};
use caelum_core::{ConversationId, TimelineEvent};
use futures_util::StreamExt as _;
use matrix_sdk::Room;
use matrix_sdk::ruma::api::client::room::get_event_by_timestamp::v1::Request;
use matrix_sdk::ruma::api::error::ErrorKind;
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

/// The messages from a day on, as a room shows them.
pub(crate) struct OpenPast {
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
    /// Shows a room's messages from `from_ms` on, in place of what it showed
    /// before; answers `OpenPast`.
    pub(crate) fn open_past(&mut self, conversation: ConversationId, from_ms: i64) -> Result<()> {
        let room = self.room(&conversation)?;
        let events = self.ctx.events.clone();
        let mut retention = self.retention.clone();
        // In a room the user is not in, the SDK knows nobody's name.
        let names = self.visit_to(&conversation).map(OpenVisit::names);
        let visiting = names.is_some();
        let names = names.unwrap_or_default();
        let place = Arc::new(OnceLock::new());
        let found = place.clone();
        let id = conversation.clone();
        let task = caelum_core::rt::spawn(async move {
            let timeline = match around(&room, from_ms).await {
                Ok(timeline) => Arc::new(timeline),
                Err(e) => {
                    events.send(TimelineEvent::PastFailed {
                        conversation: id,
                        from_ms,
                        reason: format!("{e:#}"),
                    });
                    return;
                }
            };
            let _ = found.set(timeline.clone());
            let own = convert::Own::of(&room);
            let mut converted = convert::Converted::default();
            let mut fetched = HashSet::new();
            let mut named = names.changes();
            let (mut items, mut stream) = timeline.subscribe().await;
            loop {
                let shown: Vec<_> = items.iter().cloned().collect();
                let mut messages = convert::messages(&shown, &own, &HashMap::new(), &mut converted);
                if visiting {
                    names.look_up(&room, &messages);
                    names.apply(&mut messages);
                }
                retention.borrow_and_update().keep_current(&mut messages);
                let conversation = id.clone();
                if !events.send(TimelineEvent::PastReset {
                    conversation,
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
                    // Messages expired.
                    Ok(()) = retention.changed() => {}
                }
            }
        });
        let past = OpenPast {
            timeline: place,
            task,
            pages: Default::default(),
        };
        self.pasts.insert(conversation, past);
        Ok(())
    }

    /// Loads more of the messages from a day on; answers `LoadPast`.
    pub(crate) fn load_past(&mut self, conversation: ConversationId, older: bool) {
        let Some(past) = self.pasts.get_mut(&conversation) else {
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
            events.send(TimelineEvent::PastPage {
                conversation,
                older,
                end: matches!(result, Ok(true)),
                error: result
                    .err()
                    .map(|e| format!("Loading history failed: {e:#}")),
            });
        });
    }

    /// The timeline of a room from a day on, where that is open.
    pub(crate) fn past_timeline(&self, conversation: &ConversationId) -> Result<Arc<Timeline>> {
        self.pasts
            .get(conversation)
            .and_then(|past| past.timeline.get().cloned())
            .ok_or_else(|| anyhow!("those messages are no longer open"))
    }
}

/// The timeline around a room's first message from `from_ms` on.
async fn around(room: &Room, from_ms: i64) -> Result<Timeline> {
    let target = first_since(room, from_ms).await?;
    let timeline = room
        .timeline_builder()
        .with_focus(TimelineFocus::Event {
            target,
            num_context_events: AROUND,
            thread_mode: TimelineEventFocusThreadMode::Automatic {
                hide_threaded_events: true,
            },
        })
        .with_internal_id_prefix(format!(
            "{PAST_IDS}{}:",
            matrix_sdk::ruma::TransactionId::new()
        ));
    crate::build(timeline)
        .await
        .context("loading the messages of that day")
}

/// The first event from `from_ms` on that a room's timeline has, or one near
/// it: replies in threads are not among its messages.
async fn first_since(room: &Room, from_ms: i64) -> Result<OwnedEventId> {
    let since = UInt::try_from(from_ms.max(0)).unwrap_or(UInt::MAX);
    let request = Request::since(room.room_id().to_owned(), MilliSecondsSinceUnixEpoch(since));
    let found = match room.client().send(request).await {
        Ok(found) => found.event_id,
        Err(e) if e.client_api_error_kind() == Some(&ErrorKind::NotFound) => {
            bail!("There are no messages from that day on.")
        }
        Err(e) if e.client_api_error_kind() == Some(&ErrorKind::Unrecognized) => {
            bail!("Your server cannot look up messages by their day.")
        }
        Err(e) => return Err(e).into_anyhow().context("looking up that day"),
    };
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
