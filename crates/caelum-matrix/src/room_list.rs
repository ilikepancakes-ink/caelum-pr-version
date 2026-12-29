// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The rooms of the account as the room list shows them: what the SDK keeps
//! of each, and what is read for it from elsewhere.

use std::collections::{HashMap, HashSet};

use caelum_core::{Conversation, IdentityTrust, NotifyLevel};
use eyeball_im::Vector;
use matrix_sdk::encryption::identities::IdentityUpdates;
use matrix_sdk::ruma::{OwnedRoomId, OwnedUserId, UserId};
use matrix_sdk::{Client, Room, RoomState};
use matrix_sdk_ui::room_list_service::RoomListItem;

use crate::server::Server;
use crate::{convert, notify, people, policies, strangers, threads};

pub(crate) struct RoomList {
    /// As the SDK sorts and filters them.
    pub rooms: Vector<RoomListItem>,
    /// What each invitation says. Read again on each change, as an
    /// invitation's state may sync after the room is listed.
    invites: HashMap<OwnedRoomId, convert::InviteInfo>,
    /// The trust of direct chat peers; `None` for those without an
    /// identity. Read once, then kept current by the identity stream.
    peers: HashMap<OwnedUserId, Option<IdentityTrust>>,
    /// Each room's notification level, from the push rules; read again
    /// when they change, here or in another client.
    levels: HashMap<OwnedRoomId, NotifyLevel>,
    /// The replies in threads that the user has not read.
    pub unread: threads::Unread,
    /// Each room's latest message. The SDK works one out only for the
    /// rooms it is told to watch, and updates the room list when it does.
    previews: convert::Previews,
    watched: HashSet<OwnedRoomId>,
    /// The user's own groups of each room and the like, read for rooms not
    /// seen yet and when they change.
    kept: HashMap<OwnedRoomId, convert::Kept>,
    /// What direct chat peers say about themselves, asked now and then.
    people: HashMap<OwnedUserId, people::Person>,
    /// Those who were asked.
    pub asked_people: HashSet<OwnedUserId>,
}

impl RoomList {
    pub fn new(unread: threads::Unread) -> Self {
        Self {
            rooms: Vector::new(),
            invites: HashMap::new(),
            peers: HashMap::new(),
            levels: HashMap::new(),
            unread,
            previews: Default::default(),
            watched: HashSet::new(),
            kept: HashMap::new(),
            people: HashMap::new(),
            asked_people: HashSet::new(),
        }
    }

    /// Reads what there is of the rooms after they changed.
    pub async fn read(&mut self, server: &Server) {
        self.invites.clear();
        for room in self.rooms.iter() {
            if room.state() == RoomState::Invited {
                let info = convert::InviteInfo::of(room).await;
                self.invites.insert(room.room_id().to_owned(), info);
            }
            if let Some(user) = convert::direct_peer(room)
                && !self.peers.contains_key(&user)
            {
                let trust = peer_trust(&server.client, &user).await;
                self.peers.insert(user, trust);
            }
        }
        let unknown: Vec<OwnedRoomId> = self
            .rooms
            .iter()
            .map(|r| r.room_id().to_owned())
            .filter(|id| !self.levels.contains_key(id))
            .collect();
        self.levels
            .extend(notify::levels(&server.notify_settings, &unknown).await);
        if let Some(latest) = server.client.latest_events().await {
            for room in self.rooms.iter() {
                if self.watched.insert(room.room_id().to_owned())
                    && let Err(e) = latest.listen_to_room(room.room_id()).await
                {
                    log::warn!("latest event of {}: {e}", room.room_id());
                }
            }
        }
        let listed: Vec<Room> = self.rooms.iter().map(|room| (**room).clone()).collect();
        self.previews.refresh(&listed).await;
        for room in &listed {
            if !self.kept.contains_key(room.room_id()) {
                self.read_kept(room).await;
            }
        }
    }

    /// Reads what the account keeps of a room.
    pub async fn read_kept(&mut self, room: &Room) {
        self.kept
            .insert(room.room_id().to_owned(), convert::kept(room).await);
    }

    /// Reads all rooms' notification levels again.
    pub async fn read_levels(&mut self, server: &Server) {
        let listed: Vec<OwnedRoomId> = self.rooms.iter().map(|r| r.room_id().to_owned()).collect();
        self.levels = notify::levels(&server.notify_settings, &listed).await;
    }

    /// Takes in how far people are trusted now. Says whether that changes
    /// the list.
    pub fn learn_trust(&mut self, updates: &IdentityUpdates) -> bool {
        let mut listed = false;
        for (user, identity) in updates.new.iter().chain(&updates.changed) {
            if let Some(trust) = self.peers.get_mut(user) {
                *trust = Some(convert::identity_trust(identity));
                listed = true;
            }
        }
        listed
    }

    /// Takes in what someone says about themselves. Says whether that was
    /// news.
    pub fn learn(&mut self, user: OwnedUserId, found: people::Found) -> bool {
        self.people.entry(user).or_default().learn(found)
    }

    /// The direct chat peers that nobody asked yet, who count as asked now.
    pub fn new_peers(&mut self) -> Vec<OwnedUserId> {
        self.rooms
            .iter()
            .filter_map(|room| convert::direct_peer(room))
            .filter(|user| self.asked_people.insert(user.clone()))
            .collect()
    }

    /// The rooms that the server writes to the user in.
    pub fn server_notice_rooms(&self) -> Vec<Room> {
        self.rooms
            .iter()
            .filter(|room| {
                room.state() == RoomState::Joined
                    && self
                        .kept
                        .get(room.room_id())
                        .is_some_and(|kept| kept.server_notices)
            })
            .map(|room| (**room).clone())
            .collect()
    }

    /// The rooms as conversations.
    pub fn conversations(&self, allowed: &strangers::Allowed) -> Vec<Conversation> {
        self.rooms
            .iter()
            .filter(|room| {
                let invite = self.invites.get(room.room_id());
                room.state() != RoomState::Invited
                    || !allowed.refuses(
                        room.room_id(),
                        invite.and_then(|invite| invite.inviter_address.as_deref()),
                    )
            })
            .map(|room| self.conversation(room, allowed))
            .collect()
    }

    fn conversation(&self, room: &RoomListItem, allowed: &strangers::Allowed) -> Conversation {
        let direct = convert::direct_peer(room);
        let peer = direct
            .as_ref()
            .and_then(|user| Some((user.clone(), (*self.peers.get(user)?)?)));
        let mut conversation = convert::conversation(
            room,
            self.invites.get(room.room_id()),
            peer.as_ref().map(|(user, trust)| (user.as_ref(), *trust)),
            self.previews.get(room.room_id()),
        );
        if conversation.invite.is_some() && !allowed.pictures_of_invites() {
            conversation.avatar = None;
        }
        conversation.policy_list = policies::is_list(room.room_type().as_ref());
        self.unread.include(room.room_id(), &mut conversation);
        conversation.notify = self.levels.get(room.room_id()).copied().unwrap_or_default();
        if let Some(kept) = self.kept.get(room.room_id()) {
            conversation.tags = kept.groups.clone();
            conversation.from_server = kept.server_notices;
            conversation.pictures = kept.pictures;
        }
        conversation.hides_pictures =
            allowed.hides_pictures(strangers::is_private(room), conversation.pictures);
        if let Some(person) = direct.and_then(|user| self.people.get(&user)) {
            conversation.presence = person.availability.as_ref().map(|a| a.presence);
            conversation.status = person.status().map(ToOwned::to_owned);
            conversation.time_zone = person.profile.time_zone.clone();
        }
        conversation
    }
}

/// How far a direct chat peer is trusted, or `None` without an identity.
async fn peer_trust(client: &Client, user: &UserId) -> Option<IdentityTrust> {
    match client.encryption().get_user_identity(user).await {
        Ok(identity) => identity.as_ref().map(convert::identity_trust),
        Err(e) => {
            log::warn!("identity of {user}: {e}");
            None
        }
    }
}
