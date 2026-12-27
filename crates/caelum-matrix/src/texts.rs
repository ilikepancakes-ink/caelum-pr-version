// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The texts of a room's saved messages, to search them in the browser: the
//! index that the SDK has elsewhere needs threads and files.
//!
//! Reading the saved messages means decrypting every one of them, on the
//! only thread the page has. So they are read a chunk at a time, as the event
//! cache keeps them, the newest first, and their texts stay in memory for as
//! long as the same room is searched. After that, only chunks that changed
//! are read again. The texts are not saved: reading them back would take as
//! long as reading the messages, and they would outlive deleted ones.

use std::collections::HashMap;

use matrix_sdk::event_cache::RoomEventCacheGenericUpdate;
use matrix_sdk::ruma::OwnedRoomId;
use matrix_sdk_base::event_cache::store::{EventCacheStoreLock, EventCacheStoreLockGuard};
use matrix_sdk_common::cross_process_lock::MappedCrossProcessLockState::{Clean, Dirty};
use matrix_sdk_common::linked_chunk::{
    ChunkContent, ChunkIdentifier, ChunkMetadata, LinkedChunkId, RawChunk,
};
use tokio::sync::broadcast::{Receiver, error::TryRecvError};

use crate::error::SdkResult as _;
use crate::search::Text;

/// What is held of the room searched last.
pub(crate) struct Held {
    room: OwnedRoomId,
    store: EventCacheStoreLock,
    /// Tells which rooms the event cache has something new of.
    news: Receiver<RoomEventCacheGenericUpdate>,
    /// Something may have changed since the chunks were listed.
    stale: bool,
    /// The newest first, without those that stand for missing messages.
    chunks: Vec<Chunk>,
}

struct Chunk {
    id: ChunkIdentifier,
    /// The one with newer messages, by which the store finds this one.
    newer: Option<ChunkIdentifier>,
    events: usize,
    /// Nothing before it was read.
    read: Option<Read>,
}

struct Read {
    /// Every message could be decrypted. What could not may be later.
    whole: bool,
    /// The newest first.
    texts: Vec<Text>,
}

impl Held {
    pub(crate) fn new(
        room: OwnedRoomId,
        store: EventCacheStoreLock,
        news: Receiver<RoomEventCacheGenericUpdate>,
    ) -> Self {
        Self {
            room,
            store,
            news,
            stale: true,
            chunks: Vec::new(),
        }
    }

    pub(crate) fn is_of(&self, room: &OwnedRoomId) -> bool {
        self.room == *room
    }

    /// How many chunks there are.
    pub(crate) fn len(&self) -> usize {
        self.chunks.len()
    }

    /// Finds out which chunks there are now, keeping what was read of those
    /// that are the same.
    pub(crate) async fn refresh(&mut self) -> anyhow::Result<()> {
        loop {
            match self.news.try_recv() {
                Ok(update) => self.stale |= update.room_id == self.room,
                Err(TryRecvError::Empty) => break,
                // Some went by unseen.
                Err(TryRecvError::Lagged(_)) => self.stale = true,
                Err(TryRecvError::Closed) => {
                    self.stale = true;
                    break;
                }
            }
        }
        if !self.stale {
            return Ok(());
        }
        let store = self.lock().await?;
        let there = store.load_all_chunks_metadata(LinkedChunkId::Room(&self.room));
        let there = newest_first(there.await.into_anyhow()?);
        // A room whose messages were all dropped counts its chunks from the
        // start again.
        let highest = |ids: &mut dyn Iterator<Item = ChunkIdentifier>| ids.max();
        let again = highest(&mut there.iter().map(|c| c.id))
            < highest(&mut self.chunks.iter().map(|c| c.id));
        let mut before: HashMap<_, _> = std::mem::take(&mut self.chunks)
            .into_iter()
            .filter(|_| !again)
            .map(|chunk| (chunk.id, chunk))
            .collect();
        for mut chunk in there {
            // Messages come and go at the end, whose number alone does not
            // tell.
            let same = before.remove(&chunk.id).filter(|before| {
                before.events == chunk.events && before.newer.is_some() && chunk.newer.is_some()
            });
            chunk.read = same
                .and_then(|before| before.read)
                .filter(|read| read.whole);
            self.chunks.push(chunk);
        }
        self.stale = false;
        Ok(())
    }

    /// The texts of the chunk at `ix`, the newest first. `None` if it is no
    /// longer where it was, as older messages came in next to it: then the
    /// chunks have to be listed again.
    pub(crate) async fn texts(&mut self, ix: usize) -> anyhow::Result<Option<&[Text]>> {
        if self.chunks[ix].read.is_none() {
            let Some(read) = self.read(&self.chunks[ix]).await? else {
                self.stale = true;
                return Ok(None);
            };
            self.chunks[ix].read = Some(read);
        }
        let read = self.chunks[ix].read.as_ref();
        Ok(read.map(|read| read.texts.as_slice()))
    }

    async fn read(&self, chunk: &Chunk) -> anyhow::Result<Option<Read>> {
        let store = self.lock().await?;
        let room = LinkedChunkId::Room(&self.room);
        let found = match chunk.newer {
            Some(newer) => store.load_previous_chunk(room, newer).await.into_anyhow()?,
            None => store.load_last_chunk(room).await.into_anyhow()?.0,
        };
        // The store finds a chunk only by the one after it.
        let Some(RawChunk {
            content: ChunkContent::Items(events),
            ..
        }) = found.filter(|found| found.identifier == chunk.id)
        else {
            return Ok(None);
        };
        Ok(Some(Read {
            whole: events.iter().all(|event| !event.kind.is_utd()),
            texts: events.iter().rev().filter_map(Text::of).collect(),
        }))
    }

    /// Held only as long as something is read, as syncing waits for it.
    async fn lock(&self) -> anyhow::Result<EventCacheStoreLockGuard> {
        let (Clean(store) | Dirty(store)) = self.store.lock().await.into_anyhow()?;
        Ok(store)
    }
}

/// The chunks with messages, in order.
fn newest_first(chunks: Vec<ChunkMetadata>) -> Vec<Chunk> {
    let mut next = chunks.iter().find(|c| c.next.is_none());
    let by_id: HashMap<_, _> = chunks.iter().map(|c| (c.identifier, c)).collect();
    let mut ordered = Vec::with_capacity(chunks.len());
    while let Some(chunk) = next.filter(|_| ordered.len() < chunks.len()) {
        ordered.push(Chunk {
            id: chunk.identifier,
            newer: chunk.next,
            events: chunk.num_items,
            read: None,
        });
        next = chunk.previous.and_then(|id| by_id.get(&id).copied());
    }
    ordered.retain(|chunk| chunk.events > 0);
    ordered
}

#[cfg(test)]
mod tests {
    use super::*;
    use matrix_sdk::deserialized_responses::TimelineEvent;
    use matrix_sdk::ruma::serde::Raw;
    use matrix_sdk_base::event_cache::store::MemoryStore;
    use matrix_sdk_common::cross_process_lock::CrossProcessLockConfig;
    use matrix_sdk_common::linked_chunk::{Position, Update};
    use serde_json::json;
    use tokio::sync::broadcast;

    fn said(text: &str) -> TimelineEvent {
        let event = json!({
            "type": "m.room.message",
            "event_id": format!("${text}"),
            "sender": "@ann:example.org",
            "origin_server_ts": 5,
            "content": { "msgtype": "m.text", "body": text },
        });
        TimelineEvent::from_plaintext(Raw::new(&event).unwrap().cast_unchecked())
    }

    /// A room whose messages the test changes, and what is held of it.
    struct Room {
        held: Held,
        tell: broadcast::Sender<RoomEventCacheGenericUpdate>,
    }

    impl Room {
        fn new() -> Self {
            let store = MemoryStore::default();
            let store = EventCacheStoreLock::new(store, CrossProcessLockConfig::SingleProcess);
            let (tell, news) = broadcast::channel(8);
            let room = OwnedRoomId::try_from("!room:example.org").unwrap();
            let held = Held::new(room.clone(), store, news);
            assert!(held.is_of(&room));
            Self { held, tell }
        }

        async fn change(
            &self,
            updates: Vec<Update<TimelineEvent, matrix_sdk_base::event_cache::Gap>>,
        ) {
            let store = self.held.lock().await.unwrap();
            let id = LinkedChunkId::Room(&self.held.room);
            store
                .handle_linked_chunk_updates(id, updates)
                .await
                .unwrap();
        }

        fn tell(&self, room: &str) {
            let room_id = OwnedRoomId::try_from(room).unwrap();
            let update = RoomEventCacheGenericUpdate { room_id };
            self.tell.send(update).unwrap();
        }

        /// All texts, and how many chunks had to be read for them.
        async fn texts(&mut self) -> (Vec<String>, usize) {
            self.held.refresh().await.unwrap();
            let unread = self.held.chunks.iter().filter(|c| c.read.is_none());
            let unread = unread.count();
            let mut all = Vec::new();
            for ix in 0..self.held.len() {
                let texts = self.held.texts(ix).await.unwrap().unwrap();
                all.extend(texts.iter().map(|t| t.text.clone()));
            }
            (all, unread)
        }
    }

    fn chunk(
        previous: Option<u64>,
        new: u64,
        next: Option<u64>,
        texts: &[&str],
    ) -> Vec<Update<TimelineEvent, matrix_sdk_base::event_cache::Gap>> {
        let id = ChunkIdentifier::new;
        vec![
            Update::NewItemsChunk {
                previous: previous.map(id),
                new: id(new),
                next: next.map(id),
            },
            Update::PushItems {
                at: Position::new(id(new), 0),
                items: texts.iter().map(|text| said(text)).collect(),
            },
        ]
    }

    #[tokio::test]
    async fn only_chunks_that_changed_are_read_again() {
        let mut room = Room::new();
        let here = "!room:example.org";
        room.change(chunk(None, 0, None, &["one", "two"])).await;
        room.change(chunk(Some(0), 1, None, &["three"])).await;
        let texts = |texts: &[&str], read| (texts.iter().map(|t| t.to_string()).collect(), read);
        assert_eq!(room.texts().await, texts(&["three", "two", "one"], 2));
        assert_eq!(room.texts().await, texts(&["three", "two", "one"], 0));

        // Older messages, and a new one. Nothing says so at first, and then
        // only of another room.
        room.change(chunk(None, 2, Some(0), &["zero"])).await;
        let at = Position::new(ChunkIdentifier::new(1), 1);
        let items = vec![said("four")];
        room.change(vec![Update::PushItems { at, items }]).await;
        room.tell("!other:example.org");
        assert_eq!(room.texts().await.1, 0);
        room.tell(here);
        let all = ["four", "three", "two", "one", "zero"];
        assert_eq!(room.texts().await, texts(&all, 2));

        // One goes from an older chunk.
        let at = Position::new(ChunkIdentifier::new(0), 0);
        room.change(vec![Update::RemoveItem { at }]).await;
        room.tell(here);
        let all = ["four", "three", "two", "zero"];
        assert_eq!(room.texts().await, texts(&all, 2));

        // All go, and the chunks are counted from the start again.
        room.change(vec![Update::Clear]).await;
        room.change(chunk(None, 0, None, &["new"])).await;
        room.change(chunk(Some(0), 1, None, &["newer", "newest"]))
            .await;
        room.tell(here);
        assert_eq!(room.texts().await, texts(&["newest", "newer", "new"], 2));
    }

    #[tokio::test]
    async fn a_chunk_that_moved_is_not_taken_for_another() {
        let mut room = Room::new();
        room.change(chunk(None, 0, None, &["one"])).await;
        room.change(chunk(Some(0), 1, None, &["three"])).await;
        room.held.refresh().await.unwrap();
        // Messages come in between before the older ones were read.
        room.change(chunk(Some(0), 2, Some(1), &["two"])).await;
        assert!(room.held.texts(0).await.unwrap().is_some());
        assert!(room.held.texts(1).await.unwrap().is_none());
        // The next listing finds all of them, without being told.
        let all = ["three", "two", "one"].map(str::to_owned).to_vec();
        assert_eq!(room.texts().await.0, all);
    }
}
