// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Spaces: the groups of rooms the user joined, which the room list can
//! show one at a time, and the rooms a space lists, joined or not. Also
//! finding a room to join it: looking at it first, and through which servers.
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use anyhow::{Context as _, Result, anyhow};
use caelum_core::{BackendEvent, RoomEvent, rt::JoinHandle};
use caelum_core::{ConversationId, EventSink, JoinRule, RoomPreview, Space, SpaceChild};
use futures_util::{StreamExt as _, future::join_all};
use matrix_sdk::room_preview::RoomPreview as SdkPreview;
use matrix_sdk::ruma::api::client::config::get_room_account_data;
use matrix_sdk::ruma::api::client::room::create_room;
use matrix_sdk::ruma::api::client::space::get_hierarchy;
use matrix_sdk::ruma::api::error::ErrorKind;
use matrix_sdk::ruma::events::room::history_visibility::{
    HistoryVisibility, RoomHistoryVisibilityEventContent,
};
use matrix_sdk::ruma::events::room::power_levels::RoomPowerLevels;
use matrix_sdk::ruma::events::space_order::SpaceOrderEventContent;
use matrix_sdk::ruma::events::{InitialStateEvent, RoomAccountDataEventType, StateEventType};
use matrix_sdk::ruma::room::{JoinRuleSummary, RoomType};
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::ruma::{
    OwnedRoomId, OwnedServerName, RoomOrAliasId, SpaceChildOrder, UserId, uint,
};
use matrix_sdk::{Client, Room, RoomState};
use matrix_sdk_ui::spaces::room_list::SpaceRoomListPaginationState;
use matrix_sdk_ui::spaces::{SpaceFilter, SpaceRoom, SpaceService};
use tokio::sync::mpsc;

use crate::Session;
use crate::error::SdkResult as _;
use crate::joining::{Entering, forget_not_encrypted};
use crate::policies;
use crate::server::{News, Server};
use crate::space_order::{self, Entry};
use crate::topic;

/// The spaces to filter the room list by, and what the user may do in them.
pub async fn spaces(client: &Client, filters: impl Iterator<Item = &SpaceFilter>) -> Vec<Space> {
    let mut spaces = Vec::new();
    let own_server = client.user_id().map(|own| own.server_name().to_string());
    for filter in filters {
        let (levels, formatted_topic) = match client.get_room(&filter.space_room.room_id) {
            Some(room) => (
                Some(room.power_levels_or_default().await),
                topic::formatted(&room).await,
            ),
            None => (None, None),
        };
        let may = |can: &dyn Fn(&RoomPowerLevels, &UserId) -> bool| {
            levels
                .as_ref()
                .zip(client.user_id())
                .is_some_and(|(levels, own)| can(levels, own))
        };
        spaces.push(Space {
            id: ConversationId(filter.space_room.room_id.to_string()),
            name: filter.space_room.display_name.clone(),
            avatar: filter.space_room.avatar_url.as_ref().map(|u| u.to_string()),
            level: filter.level,
            rooms: filter
                .descendants
                .iter()
                .map(|id| ConversationId(id.to_string()))
                .collect(),
            can_edit: may(&|levels, own| {
                levels.user_can_send_state(own, StateEventType::SpaceChild)
            }),
            can_rename: may(&|levels, own| {
                levels.user_can_send_state(own, StateEventType::RoomName)
            }),
            can_invite: may(&|levels, own| levels.user_can_invite(own)),
            topic: filter
                .space_room
                .topic
                .clone()
                .filter(|t| !t.trim().is_empty()),
            formatted_topic,
            can_set_topic: may(&|levels, own| {
                levels.user_can_send_state(own, StateEventType::RoomTopic)
            }),
            can_set_avatar: may(&|levels, own| {
                levels.user_can_send_state(own, StateEventType::RoomAvatar)
            }),
            alias: client
                .get_room(&filter.space_room.room_id)
                .and_then(|room| room.canonical_alias())
                .map(|alias| alias.to_string()),
            via: own_server.iter().cloned().collect(),
        });
    }
    spaces
}

impl Server {
    /// Creates a space, inside another or not, and invites people to it. Members only see what it
    /// lists: posting to the space itself is for its owner, as other
    /// clients set it up.
    pub(crate) async fn create_space(
        &self,
        name: &str,
        private: bool,
        invite: &[String],
        space: Option<ConversationId>,
    ) -> Result<()> {
        let mut request = self.new_room(name, invite)?;
        let space = space.map(|space| self.room(&space)).transpose()?;
        let mut kind = create_room::v3::CreationContent::new();
        kind.room_type = Some(RoomType::Space);
        request.creation_content = Some(Raw::new(&kind)?);
        request.preset = Some(match private {
            true => create_room::v3::RoomPreset::PrivateChat,
            false => create_room::v3::RoomPreset::PublicChat,
        });
        request.power_level_content_override =
            Some(Raw::new(&serde_json::json!({ "events_default": 100 }))?.cast_unchecked());
        let history = match private {
            true => HistoryVisibility::Shared,
            false => HistoryVisibility::WorldReadable,
        };
        request.initial_state = vec![
            InitialStateEvent::with_empty_state_key(RoomHistoryVisibilityEventContent::new(
                history,
            ))
            .to_raw_any(),
        ];
        self.create_in(request, name, private, space).await
    }

    /// Lists a room in a space or takes it out, and lists the space's rooms
    /// again if the user browses them.
    pub(crate) async fn set_in_space(
        &self,
        space: ConversationId,
        room: ConversationId,
        listed: bool,
    ) -> Result<()> {
        let space_id = OwnedRoomId::try_from(space.0.as_str())?;
        let room_id = OwnedRoomId::try_from(room.0.as_str())?;
        match listed {
            true => self
                .spaces
                .add_child_to_space(room_id, space_id)
                .await
                .into_anyhow()
                .context("adding the room to the space")?,
            false => self
                .spaces
                .remove_child_from_space(room_id, space_id)
                .await
                .into_anyhow()
                .context("removing the room from the space")?,
        }
        self.tell(News::SpaceChanged(space));
        Ok(())
    }

    /// Puts a room of a space right after another, or first, and lists the
    /// space's rooms again if the user browses them, also when that fails.
    pub(crate) async fn move_in_space(
        &self,
        space: ConversationId,
        room: ConversationId,
        after: Option<ConversationId>,
    ) -> Result<()> {
        let result = self.place_in_space(&space, &room, after.as_ref()).await;
        self.tell(News::SpaceChanged(space));
        result.context("moving the room in the space")
    }

    async fn place_in_space(
        &self,
        space: &ConversationId,
        room: &ConversationId,
        after: Option<&ConversationId>,
    ) -> Result<()> {
        let children = self.children(space).await?;
        let entries = children.iter().map(Child::entry).collect();
        let orders = space_order::place(entries, &room.0, after.map(|a| a.0.as_str()))
            .ok_or_else(|| anyhow!("the space no longer lists it"))?;
        for (room, order) in orders {
            if let Some(child) = children.iter().find(|child| child.room == room) {
                let mut content = child.content.clone();
                content.insert("order".into(), order.into());
                self.set_child(space, &room, content).await?;
            }
        }
        Ok(())
    }

    /// Puts one of the user's top-level spaces right after another, or
    /// first. The UI already shows it there: where that did not work out it
    /// gets the order as it is.
    pub(crate) async fn move_space(
        &self,
        space: &ConversationId,
        after: Option<ConversationId>,
    ) -> Result<()> {
        let result = self.place_space(space, after.as_ref()).await;
        if !matches!(result, Ok(true)) {
            let filters = self.spaces.space_filters().await;
            let spaces = spaces(&self.client, filters.iter()).await;
            self.events.send(RoomEvent::Spaces(spaces));
        }
        result.map(drop).context("moving the space")
    }

    /// Whether that changed anything.
    async fn place_space(
        &self,
        space: &ConversationId,
        after: Option<&ConversationId>,
    ) -> Result<bool> {
        let tops = self.spaces.top_level_joined_spaces().await;
        let entries = join_all(tops.into_iter().map(|top| self.space_entry(top.room_id)))
            .await
            .into_iter()
            .collect::<Result<Vec<_>>>()?;
        let orders = space_order::place(entries, &space.0, after.map(|a| a.0.as_str()))
            .ok_or_else(|| anyhow!("it is no longer among your spaces"))?;
        let changes = !orders.is_empty();
        for (space, order) in orders {
            let content = SpaceOrderEventContent::new(SpaceChildOrder::parse(order.as_str())?);
            self.room(&ConversationId(space))?
                .set_account_data(content)
                .await
                .into_anyhow()?;
        }
        Ok(changes)
    }

    /// Where the user has a top-level space, as the server has it now: a
    /// change made a moment ago may not have synced yet.
    async fn space_entry(&self, space: OwnedRoomId) -> Result<Entry> {
        let own = self.client.user_id().context("not signed in")?.to_owned();
        let kind = RoomAccountDataEventType::SpaceOrder;
        let request = get_room_account_data::v3::Request::new(own, space.clone(), kind);
        let order = match self.client.send(request).await {
            Ok(response) => response
                .account_data
                .deserialize_as_unchecked::<SpaceOrderEventContent>()
                .ok()
                .map(|content| content.order.to_string()),
            Err(e) if e.client_api_error_kind() == Some(&ErrorKind::NotFound) => None,
            Err(e) => return Err(e).into_anyhow(),
        };
        Ok(Entry {
            room: space.to_string(),
            order,
            // Those without an order go by their ID.
            since: 0,
        })
    }

    /// Suggests a room of a space to its members or no longer does, and
    /// lists the space's rooms again as [`Self::move_in_space`] does.
    pub(crate) async fn set_suggested(
        &self,
        space: ConversationId,
        room: ConversationId,
        suggested: bool,
    ) -> Result<()> {
        let result = async {
            let mut child = self
                .children(&space)
                .await?
                .into_iter()
                .find(|child| child.room == room.0)
                .ok_or_else(|| anyhow!("the space no longer lists it"))?;
            child.content.insert("suggested".into(), suggested.into());
            self.set_child(&space, &room.0, child.content).await
        }
        .await;
        self.tell(News::SpaceChanged(space));
        result.context("suggesting the room")
    }

    /// How a space lists its rooms, as the server has it now: a change
    /// made a moment ago may not have synced yet.
    async fn children(&self, space: &ConversationId) -> Result<Vec<Child>> {
        let space_id = OwnedRoomId::try_from(space.0.as_str())?;
        let mut request = get_hierarchy::v1::Request::new(space_id.clone());
        request.limit = Some(uint!(1));
        request.max_depth = Some(uint!(1));
        let response = self.client.send(request).await.into_anyhow()?;
        let space = response
            .rooms
            .into_iter()
            .find(|room| room.summary.room_id == space_id)
            .ok_or_else(|| anyhow!("the server does not know the space"))?;
        Ok(space
            .children_state
            .iter()
            .filter_map(|event| event.deserialize_as_unchecked::<Child>().ok())
            .collect())
    }

    async fn set_child(
        &self,
        space: &ConversationId,
        room: &str,
        content: serde_json::Map<String, serde_json::Value>,
    ) -> Result<()> {
        self.room(space)?
            .send_state_event_raw("m.space.child", room, serde_json::Value::Object(content))
            .await
            .into_anyhow()?;
        Ok(())
    }

    /// Joins a room through the servers `via`, or asks to be let in.
    pub(crate) async fn join(
        &self,
        target: String,
        via: Vec<OwnedServerName>,
        reason: Option<String>,
        entering: Entering,
    ) -> Result<()> {
        let target = <&RoomOrAliasId>::try_from(target.trim())
            .map_err(|_| anyhow!("not a room ID or alias: {target}"))?;
        let room = match self.client.join_room_by_id_or_alias(target, &via).await {
            Ok(room) => {
                forget_not_encrypted(&room).await;
                drop(entering);
                self.tell(News::Joined(conversation_of(&room)));
                return Ok(());
            }
            // A room that takes requests to join refuses the join
            // itself: ask to join instead. A room that takes no
            // requests refuses that too, and the join's error says
            // why.
            Err(e) if e.client_api_error_kind() == Some(&ErrorKind::Forbidden) => {
                match self.client.knock(target.to_owned(), reason, via).await {
                    Ok(room) => {
                        self.events.send(BackendEvent::Done(
                            "Asked to join. You can read and write there once a \
                             member lets you in."
                                .to_owned(),
                        ));
                        room
                    }
                    Err(knock) => {
                        log::debug!("knocking on {target}: {knock}");
                        return Err(e).into_anyhow();
                    }
                }
            }
            Err(e) => return Err(e).into_anyhow(),
        };
        forget_not_encrypted(&room).await;
        self.tell(News::Knocked(conversation_of(&room)));
        Ok(())
    }
}

fn conversation_of(room: &Room) -> ConversationId {
    ConversationId(room.room_id().to_string())
}

impl Session {
    /// Lists the rooms of a space from the start.
    pub(crate) async fn list_space(&mut self, space: ConversationId) -> Result<()> {
        self.start_listing(space, 1).await
    }

    /// Lists the rooms of the space again, as far as the user got, if it
    /// is the one they browse.
    pub(crate) async fn list_again(&mut self, space: ConversationId) -> Result<()> {
        let pages = match &self.space_listing {
            Some(listing) if listing.space == space => listing.loaded.load(Relaxed),
            _ => return Ok(()),
        };
        self.start_listing(space, pages.max(1)).await
    }

    async fn start_listing(&mut self, space: ConversationId, pages: usize) -> Result<()> {
        self.space_listing = None;
        self.space_listing =
            Some(Listing::start(&self.server.spaces, space, pages, self.ctx.events.clone()).await?);
        Ok(())
    }

    /// The servers to reach a room through: those `given` with it, and those
    /// of the space or directory the user found it in.
    pub(crate) fn via(&self, room: &str, given: &[String]) -> Vec<OwnedServerName> {
        let mut via: Vec<OwnedServerName> = given
            .iter()
            .filter_map(|server| server.as_str().try_into().ok())
            .collect();
        via.extend(
            self.space_listing
                .iter()
                .flat_map(|listing| listing.via(room)),
        );
        via.extend(self.server.directory_via(room));
        via
    }

    /// Answers `PreviewRoom`.
    pub(crate) fn preview_room(&self, target: String, via: &[String]) {
        let client = self.client.clone();
        let events = self.ctx.events.clone();
        let via = self.via(target.trim(), via);
        let allowed = self.allowed.clone();
        caelum_core::rt::spawn(async move {
            let result = match <&RoomOrAliasId>::try_from(target.trim()) {
                Ok(room) => client
                    .get_room_preview(room, via)
                    .await
                    .map(|found| {
                        let mut preview = preview(found);
                        let id = Some(preview.room.id.0.as_str());
                        let names = [id, preview.room.alias.as_deref(), Some(target.trim())];
                        preview.warning = allowed
                            .borrow()
                            .lists()
                            .warning(names.into_iter().flatten());
                        preview
                    })
                    .map_err(|e| crate::error::plain(&e)),
                Err(_) => Err("That is not a room ID or alias.".to_owned()),
            };
            events.send(RoomEvent::RoomPreview { target, result });
        });
    }

    /// Follows a policy list, or no longer. Its rules can take a while to
    /// load, so nothing waits for them.
    pub(crate) fn follow_policy_list(&self, list: String, follow: bool) {
        let (client, events) = (self.client.clone(), self.ctx.events.clone());
        let via = self.via(list.trim(), &[]);
        caelum_core::rt::spawn(async move {
            if let Err(e) = policies::set_followed(&client, &list, &via, follow).await {
                events.error(crate::error::plain(&e));
            }
        });
    }
}

/// A room as its space lists it (`m.space.child`).
#[derive(serde::Deserialize)]
struct Child {
    #[serde(rename = "state_key")]
    room: String,
    /// Kept whole, as other clients may add to it.
    content: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    origin_server_ts: u64,
}

impl Child {
    fn entry(&self) -> Entry {
        Entry {
            room: self.room.clone(),
            order: self
                .content
                .get("order")
                .and_then(|order| order.as_str())
                .filter(|order| space_order::valid(order))
                .map(str::to_owned),
            since: self.origin_server_ts,
        }
    }
}

/// A room as the user sees it before joining.
fn preview(room: SdkPreview) -> RoomPreview {
    let id = room.room_id.to_string();
    let alias = room.canonical_alias.map(|a| a.to_string());
    RoomPreview {
        room: SpaceChild {
            name: room
                .name
                .filter(|name| !name.trim().is_empty())
                .or_else(|| alias.clone())
                .unwrap_or_else(|| id.clone()),
            id: ConversationId(id),
            topic: room.topic.filter(|t| !t.trim().is_empty()),
            avatar: room.avatar_url.map(|url| url.to_string()),
            members: room.num_joined_members,
            joined: room.state == Some(RoomState::Joined),
            space: room.room_type == Some(RoomType::Space),
            suggested: false,
            alias,
        },
        join_rule: room.join_rule.map(|rule| match rule {
            JoinRuleSummary::Public => JoinRule::Public,
            JoinRuleSummary::Knock => JoinRule::Knock,
            JoinRuleSummary::Restricted(_) => JoinRule::Restricted,
            JoinRuleSummary::KnockRestricted(_) => JoinRule::KnockRestricted,
            JoinRuleSummary::Invite | JoinRuleSummary::Private => JoinRule::Invite,
            _ => JoinRule::Other,
        }),
        world_readable: room.is_world_readable == Some(true),
        warning: None,
    }
}

fn child(room: &SpaceRoom) -> SpaceChild {
    SpaceChild {
        id: ConversationId(room.room_id.to_string()),
        name: room.display_name.clone(),
        topic: room.topic.clone().filter(|t| !t.trim().is_empty()),
        avatar: room.avatar_url.as_ref().map(|u| u.to_string()),
        members: room.num_joined_members,
        joined: room.state == Some(RoomState::Joined),
        space: room.room_type == Some(RoomType::Space),
        suggested: room.suggested,
        alias: room.canonical_alias.as_ref().map(|a| a.to_string()),
    }
}

/// The servers that know each room a space lists.
type Via = Arc<std::sync::Mutex<std::collections::HashMap<OwnedRoomId, Vec<OwnedServerName>>>>;

/// The rooms of one space, as the user browses them.
pub struct Listing {
    pub space: ConversationId,
    /// The servers that know each room listed, to join it through.
    via: Via,
    pages: mpsc::Sender<()>,
    /// How many pages the user has.
    loaded: Arc<AtomicUsize>,
    task: JoinHandle<()>,
}

impl Drop for Listing {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Listing {
    /// Lists the first `pages` pages.
    pub async fn start(
        service: &SpaceService,
        space: ConversationId,
        pages: usize,
        events: EventSink,
    ) -> anyhow::Result<Self> {
        let room_id = OwnedRoomId::try_from(space.0.as_str())?;
        let list = service.space_room_list(room_id.clone()).await;
        let (requested, mut requests) = mpsc::channel(1);
        let loaded = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&loaded);
        let via: Via = Arc::default();
        let known = Arc::clone(&via);
        let id = space.clone();
        let task = caelum_core::rt::spawn(async move {
            let (_, mut updates) = list.subscribe_to_room_updates().await;
            loop {
                let error = tokio::select! {
                    Some(()) = requests.recv() => {
                        // The first request is for all the pages.
                        let pages = match count.load(Relaxed) {
                            0 => pages,
                            _ => 1,
                        };
                        let mut error = None;
                        for _ in 0..pages {
                            match list.paginate().await {
                                Ok(()) => count.fetch_add(1, Relaxed),
                                Err(e) => {
                                    error = Some(crate::error::plain(&e));
                                    break;
                                }
                            };
                        }
                        error
                    }
                    Some(_) = updates.next() => None,
                    else => break,
                };
                let more = !matches!(
                    list.pagination_state(),
                    SpaceRoomListPaginationState::Idle { end_reached: true }
                );
                // The space lists itself first.
                let rooms: Vec<SpaceRoom> = list
                    .rooms()
                    .await
                    .into_iter()
                    .filter(|room| room.room_id != room_id)
                    .collect();
                if let Ok(mut via) = known.lock() {
                    via.extend(
                        rooms
                            .iter()
                            .map(|room| (room.room_id.clone(), room.via.clone())),
                    );
                }
                if !events.send(RoomEvent::SpaceRooms {
                    space: id.clone(),
                    rooms: rooms.iter().map(child).collect(),
                    more,
                    error,
                }) {
                    break;
                }
            }
        });
        let listing = Self {
            space,
            via,
            pages: requested,
            loaded,
            task,
        };
        listing.more();
        Ok(listing)
    }

    pub fn more(&self) {
        let _ = self.pages.try_send(());
    }

    /// The servers to join `room` through, as the space listed it.
    pub fn via(&self, room: &str) -> Vec<OwnedServerName> {
        let Ok(room) = OwnedRoomId::try_from(room) else {
            return Vec::new();
        };
        self.via
            .lock()
            .ok()
            .and_then(|via| via.get(&room).cloned())
            .unwrap_or_default()
    }
}
