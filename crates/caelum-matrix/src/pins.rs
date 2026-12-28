// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Pinned messages: those of an open room, and the notices that the user's
//! server keeps pinned in the room it writes to them in. Those hold until it
//! unpins them, say that the server is full, so they show outside of that
//! room too (the specification's server notices).

use std::collections::HashMap;
use std::sync::Arc;

use caelum_core::rt::JoinHandle;
use caelum_core::{ConversationId, EventSink, Message, RoomEvent};
use eyeball_im::Vector;
use futures_util::StreamExt as _;
use matrix_sdk::Room;
use matrix_sdk::ruma::OwnedRoomId;
use matrix_sdk::ruma::events::room::message::MessageType;
use matrix_sdk_ui::timeline::{RoomExt as _, TimelineFocus, TimelineItem};

use crate::convert;

/// Distinguishes the items of the pinned messages' timelines.
const IDS: &str = "pinned-";

/// Streams a room's pinned messages to the UI, in the order pinned.
pub fn follow_open(room: Room, events: EventSink) -> JoinHandle<()> {
    let conversation = ConversationId(room.room_id().to_string());
    follow(
        room,
        |_| true,
        move |messages| {
            events.send(RoomEvent::Pinned {
                conversation: conversation.clone(),
                messages,
            })
        },
    )
}

/// The rooms the server writes to the user in, and what streams the notices
/// pinned there. It is one room, unless other clients say more are.
#[derive(Default)]
pub struct ServerNotices(HashMap<OwnedRoomId, JoinHandle<()>>);

impl ServerNotices {
    pub fn rooms(&self) -> impl Iterator<Item = &OwnedRoomId> {
        self.0.keys()
    }

    /// Follows `rooms` and no others. Says whether that changed which.
    pub fn follow(&mut self, rooms: Vec<Room>, events: &EventSink) -> bool {
        let before = self.0.len();
        self.0.retain(|id, task| {
            let stays = rooms.iter().any(|room| room.room_id() == *id);
            if !stays {
                task.abort();
                events.send(RoomEvent::ServerNotices {
                    conversation: ConversationId(id.to_string()),
                    messages: Vec::new(),
                });
            }
            stays
        });
        let mut changed = self.0.len() != before;
        for room in rooms {
            self.0.entry(room.room_id().to_owned()).or_insert_with(|| {
                changed = true;
                let events = events.clone();
                let conversation = ConversationId(room.room_id().to_string());
                follow(room, is_server_notice, move |messages| {
                    events.send(RoomEvent::ServerNotices {
                        conversation: conversation.clone(),
                        messages,
                    })
                })
            });
        }
        changed
    }
}

impl Drop for ServerNotices {
    fn drop(&mut self) {
        for task in self.0.values() {
            task.abort();
        }
    }
}

/// Other messages pinned in the server's room are pinned like in any room.
fn is_server_notice(item: &TimelineItem) -> bool {
    item.as_event()
        .and_then(|event| event.content().as_message())
        .is_some_and(|message| matches!(message.msgtype(), MessageType::ServerNotice(_)))
}

/// Streams those of a room's pinned messages that are `wanted`, until `send`
/// says that nobody listens.
fn follow(
    room: Room,
    wanted: fn(&TimelineItem) -> bool,
    send: impl Fn(Vec<Message>) -> bool + Send + 'static,
) -> JoinHandle<()> {
    caelum_core::rt::spawn(async move {
        let own = convert::Own::of(&room);
        let timeline = room
            .timeline_builder()
            .with_focus(TimelineFocus::PinnedEvents)
            .with_internal_id_prefix(format!("{IDS}{}:", matrix_sdk::ruma::TransactionId::new()));
        let timeline = match crate::build(timeline).await {
            Ok(timeline) => timeline,
            Err(e) => {
                log::debug!("pinned messages of {}: {e:#}", room.room_id());
                return;
            }
        };
        let (items, mut stream) = timeline.subscribe().await;
        let mut items: Vector<Arc<TimelineItem>> = items;
        let mut converted = convert::Converted::default();
        let mut send = move |items: &Vector<Arc<TimelineItem>>| {
            let items: Vec<Arc<TimelineItem>> =
                items.iter().filter(|item| wanted(item)).cloned().collect();
            send(convert::messages(
                &items,
                &own,
                &HashMap::new(),
                &mut converted,
            ))
        };
        send(&items);
        while let Some(diffs) = stream.next().await {
            for diff in diffs {
                diff.apply(&mut items);
            }
            if !send(&items) {
                break;
            }
        }
    })
}
