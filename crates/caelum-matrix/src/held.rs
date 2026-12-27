// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Messages that were sent before the link preview they bring was there. Such
//! a message is in its room's send queue at once, where it shows and keeps its
//! place, and the queue waits a little for the preview. Closed meanwhile, the
//! app sends it the next time without.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result};
use futures_util::FutureExt as _;
use futures_util::future::Shared;
use matrix_sdk::Room;
use matrix_sdk::ruma::OwnedRoomId;
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::send_queue::LocalEchoContent;
use serde_json::{Map, Value};
use tokio::sync::oneshot;

use crate::error::SdkResult as _;
use crate::preview;

/// How long a message waits for its preview.
const PATIENCE: Duration = Duration::from_secs(5);

/// What a link shows, for a message to bring along: `None` where it shows
/// nothing.
#[derive(Clone)]
pub struct Preparing(Shared<oneshot::Receiver<Option<Value>>>);

impl Preparing {
    /// One that is told what the link shows once that is known.
    pub fn new() -> (oneshot::Sender<Option<Value>>, Self) {
        let (tx, rx) = oneshot::channel();
        (tx, Self(rx.shared()))
    }

    /// What it shows, or `Err` with this again if that is not known yet.
    pub fn ready(self) -> Result<Option<Value>, Self> {
        match self.0.clone().now_or_never() {
            Some(entry) => Ok(entry.ok().flatten()),
            None => Err(self),
        }
    }
}

/// The rooms whose send queues wait, and for how many messages each.
#[derive(Clone, Default)]
pub struct Holds(Arc<Mutex<HashMap<OwnedRoomId, usize>>>);

impl Holds {
    /// Keeps the room's messages from going out until this is dropped.
    pub fn hold(&self, room: Room) -> Hold {
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *held.entry(room.room_id().to_owned()).or_default() += 1;
        room.send_queue().set_enabled(false);
        Hold {
            holds: self.clone(),
            room,
        }
    }
}

/// See [`Holds::hold`].
pub struct Hold {
    holds: Holds,
    room: Room,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut held = self.holds.0.lock().unwrap_or_else(|e| e.into_inner());
        let room = self.room.room_id();
        let left = held.get(room).map_or(0, |held| held.saturating_sub(1));
        if left > 0 {
            held.insert(room.to_owned(), left);
            return;
        }
        held.remove(room);
        self.room.send_queue().set_enabled(true);
    }
}

impl Hold {
    /// Gives the latest message with the text `body` on its way out what its
    /// link shows, once that is known, and lets the room's messages go.
    pub async fn bring(self, body: &str, preparing: Preparing) {
        let queued = self.queued(body).await;
        caelum_core::rt::spawn(async move {
            // To the end of this.
            let _held = self;
            let brought = async {
                let (content, handle) = queued?;
                let waiting = caelum_core::rt::time::timeout(PATIENCE, preparing.0);
                let Ok(entry) = waiting.await else {
                    log::info!("a message goes without its link preview, which took too long");
                    return Ok(());
                };
                let Some(entry) = entry.ok().flatten() else {
                    return Ok(());
                };
                let (content, kind) = content.into_raw();
                let mut content: Map<String, Value> = content.deserialize_as_unchecked()?;
                content.extend(preview::content(vec![entry]));
                let content = Raw::new(&content)?.cast_unchecked();
                handle.edit_raw(content, kind).await.into_anyhow()?;
                anyhow::Ok(())
            };
            if let Err(e) = brought.await {
                log::warn!("a message goes without its link preview: {e:#}");
            }
        });
    }

    async fn queued(
        &self,
        body: &str,
    ) -> Result<(
        matrix_sdk::store::SerializableEventContent,
        matrix_sdk::send_queue::SendHandle,
    )> {
        let (echoes, _) = self.room.send_queue().subscribe().await.into_anyhow()?;
        let found = echoes.into_iter().rev().find_map(|echo| {
            let LocalEchoContent::Event {
                serialized_event,
                send_handle,
                ..
            } = echo.content
            else {
                return None;
            };
            let said = serialized_event.raw().0.get_field::<String>("body");
            (said.ok()?.as_deref() == Some(body)).then_some((serialized_event, send_handle))
        });
        found.context("it is not in the queue")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_is_ready_once_it_is_known() {
        let (tx, preparing) = Preparing::new();
        let Err(preparing) = preparing.ready() else {
            panic!("nobody said what the link shows");
        };
        tx.send(Some("beans".into())).unwrap();
        assert_eq!(preparing.ready().ok(), Some(Some("beans".into())));
        // Asking failed.
        let (tx, preparing) = Preparing::new();
        drop(tx);
        assert_eq!(preparing.ready().ok(), Some(None));
    }
}
