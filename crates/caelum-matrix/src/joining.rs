// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Writing in rooms that the user is just joining.
//!
//! What the SDK knows of a room at first is from the invitation, and may have
//! changed since. That goes for whether the room is encrypted as well, so a
//! message sent too early would go in the clear. Whatever sends one waits in
//! [`Joining::until_joined`] first.

use std::sync::Arc;
use std::time::Duration;

use caelum_core::rt::time::timeout;
use matrix_sdk::ruma::{OwnedRoomId, RoomOrAliasId};
use matrix_sdk::{Client, Room, RoomState};
use matrix_sdk_base::RoomInfoNotableUpdateReasons;
use tokio::sync::watch;

/// How long a message waits for its room to be joined again.
const JOINED_AGAIN: Duration = Duration::from_secs(5);

/// The rooms that are being joined.
#[derive(Clone, Default)]
pub(crate) struct Joining(Arc<watch::Sender<Vec<OwnedRoomId>>>);

/// Rooms being joined, for as long as it lives. It goes along with what joins
/// them, until [`forget_not_encrypted`] was called.
pub(crate) struct Entering {
    joining: Joining,
    rooms: Vec<OwnedRoomId>,
}

impl Joining {
    /// To call when the user asks for it, not once it is their turn: what
    /// they send after that waits.
    pub fn start(&self, rooms: Vec<OwnedRoomId>) -> Entering {
        self.0
            .send_modify(|joining| joining.extend(rooms.iter().cloned()));
        Entering {
            joining: self.clone(),
            rooms,
        }
    }

    /// As [`Self::start`], for the room `target`. Which one an alias stands
    /// for is not known yet: it may be any that the user is invited to.
    pub fn start_at(&self, client: &Client, target: &str) -> Entering {
        self.start(match <&RoomOrAliasId>::try_from(target) {
            Ok(target) if target.is_room_id() => {
                OwnedRoomId::try_from(target.as_str()).into_iter().collect()
            }
            Ok(_) => client
                .invited_rooms()
                .iter()
                .map(|room| room.room_id().to_owned())
                .collect(),
            Err(_) => Vec::new(),
        })
    }

    /// Waits until the room the user writes in is joined, if it is about to
    /// be, and a little while if it still counts as one they are invited to.
    /// A sync answered before they accepted the invitation may arrive after,
    /// and the SDK takes its word until the next one. Until then it sends
    /// nothing there.
    pub async fn until_joined(&self, room: &Room) {
        self.settled(room.room_id()).await;
        let mut info = room.subscribe_info();
        let joined =
            async { while room.state() == RoomState::Invited && info.next().await.is_some() {} };
        if timeout(JOINED_AGAIN, joined).await.is_err() {
            log::warn!("writing in a room that the user is still invited to");
        }
    }

    /// Waits while a room is being joined.
    async fn settled(&self, room: &matrix_sdk::ruma::RoomId) {
        let mut joining = self.0.subscribe();
        // The sender lives as long as this does.
        let _ = joining
            .wait_for(|rooms| rooms.iter().all(|joining| joining != room))
            .await;
    }
}

impl Drop for Entering {
    fn drop(&mut self) {
        self.joining.0.send_modify(|joining| {
            for room in &self.rooms {
                // Once, as the user may have asked for it twice.
                if let Some(at) = joining.iter().position(|joining| joining == room) {
                    joining.swap_remove(at);
                }
            }
        });
    }
}

/// To call on a room just joined. That it is not encrypted is from the
/// invitation, and may have changed since: until the next sync, the SDK would
/// send messages in the clear. Now it asks the server first.
pub(crate) async fn forget_not_encrypted(room: &Room) {
    let forget = room.update_and_save_room_info(|mut info| {
        // Asked here, where no sync can come in between: one that says that
        // the room is encrypted does so only once.
        if !info.encryption_state().is_encrypted() {
            info.mark_encryption_state_missing();
        }
        (info, RoomInfoNotableUpdateReasons::empty())
    });
    if let Err(e) = forget.await {
        log::warn!("whether a room is encrypted: {e}");
    }
}

#[cfg(test)]
mod tests {
    use matrix_sdk::ruma::room_id;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn only_messages_to_a_room_being_joined_wait() {
        let joining = Joining::default();
        let (room, other) = (room_id!("!a:x"), room_id!("!b:x"));
        let waits = async |room| {
            timeout(Duration::from_secs(60), joining.settled(room))
                .await
                .is_err()
        };
        assert!(!waits(room).await);

        let first = joining.start(vec![room.to_owned()]);
        let again = joining.start(vec![room.to_owned()]);
        assert!(waits(room).await);
        assert!(!waits(other).await);
        drop(first);
        assert!(waits(room).await);

        // It ends while a message waits.
        let ends = async {
            caelum_core::rt::time::sleep(Duration::from_secs(1)).await;
            drop(again);
        };
        let (waited, ()) = tokio::join!(waits(room), ends);
        assert!(!waited);
    }
}
