// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The pages that take the place of the open conversation: the rooms of a
//! space, a server's public rooms, a room or person the user followed a link to,
//! and a room's settings (XMPP).

use caelum_core::{BackendCommand, ConversationId, DirectoryNetwork, RoomCommand, SpaceChild};
use gpui::Context;

use super::{Account, ChatState};

/// The page being shown, if any. At most one is there.
#[derive(Default)]
pub struct Pages {
    /// The conversation it took the place of.
    pub(super) before: Option<ConversationId>,
    /// The rooms of a space the user browses, to join them.
    pub space_rooms: Option<SpaceRooms>,
    /// The public room directory, while the user browses it.
    pub directory: Option<Directory>,
    /// The room the user looks at before joining it.
    pub previewed: Option<PreviewedRoom>,
    /// The person, by their address, whom the user followed a link to.
    pub previewed_person: Option<String>,
    /// The settings of a room the user changes (XMPP).
    pub room_form: Option<RoomForm>,
}

/// The rooms of a space, as the user browses them.
pub struct SpaceRooms {
    pub space: ConversationId,
    pub rooms: Vec<SpaceChild>,
    pub loading: bool,
    pub more: bool,
    pub error: Option<String>,
    /// What about the space the user is changing.
    pub edit: Option<SpaceEdit>,
}

/// A change to a space the user is making.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceEdit {
    /// Listing more of the user's rooms in it.
    Rooms,
    /// The order of its rooms, and which it suggests.
    Order,
    Invite,
    /// Its name, topic and picture.
    Settings,
    /// Leaving it, once confirmed.
    Leave,
}

/// The settings a room's server offers, while the user changes them.
pub struct RoomForm {
    pub conversation: ConversationId,
    /// `None` until the server answered.
    pub form: Option<Result<caelum_core::SettingsForm, String>>,
    /// The changes are on their way.
    pub saving: bool,
    /// Why the last changes did not take.
    pub error: Option<String>,
}

/// A room the user looks at before joining it.
pub struct PreviewedRoom {
    /// The address it was asked for by, which joining goes by too.
    pub target: String,
    /// Servers to reach it through.
    pub via: Vec<String>,
    /// The user followed a link to it, which opens it without asking if they
    /// are in it already.
    pub linked: bool,
    /// The message in it that the link is to.
    pub message: Option<String>,
    /// `None` until the server answered.
    pub result: Option<Result<caelum_core::RoomPreview, String>>,
}

/// A server's public room directory, as the user browses it.
pub struct Directory {
    /// Whose directory: `None` for the account's own server.
    pub server: Option<String>,
    pub query: String,
    /// Which of its rooms, where it is bridged to other networks.
    pub network: DirectoryNetwork,
    pub rooms: Vec<SpaceChild>,
    pub loading: bool,
    pub more: bool,
    pub error: Option<String>,
}

impl ChatState {
    /// Whether rooms to join show, a space's or a server's, in the place of
    /// a conversation.
    pub fn page_open(&self) -> bool {
        self.pages.space_rooms.is_some() || self.pages.directory.is_some()
    }

    /// Closes the open conversation for a page to take its place, until the
    /// page closes.
    fn make_room_for_page(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = self.active_conversation.clone() {
            self.close_conversation(cx);
            self.pages.before = Some(open);
        }
    }

    /// Closes the page of rooms, and says which conversation it took the
    /// place of.
    pub fn close_page(&mut self, cx: &mut Context<Self>) -> Option<ConversationId> {
        self.pages.space_rooms = None;
        self.pages.directory = None;
        cx.notify();
        let account = self.active()?;
        let before = self.pages.before.as_ref()?;
        let still_there = account.conversations.get(before).is_some();
        self.pages.before.take().filter(|_| still_there)
    }

    /// Loads more of the rooms on the page.
    pub fn more_of_page(&mut self, cx: &mut Context<Self>) {
        match self.pages.space_rooms.is_some() {
            true => self.more_space_rooms(cx),
            false => self.more_directory(cx),
        }
    }

    /// Lists the rooms of `space`, joined or not.
    pub fn browse_space(&mut self, space: ConversationId, cx: &mut Context<Self>) {
        self.make_room_for_page(cx);
        self.pages.directory = None;
        if let Some(account) = self.active() {
            account.send(RoomCommand::ListSpaceRooms {
                space: space.clone(),
                more: false,
            });
        }
        self.pages.space_rooms = Some(SpaceRooms {
            space,
            rooms: Vec::new(),
            loading: true,
            more: false,
            error: None,
            edit: None,
        });
        cx.notify();
    }

    /// Loads more of the rooms of the space being browsed.
    fn more_space_rooms(&mut self, cx: &mut Context<Self>) {
        let Some(listing) = self.pages.space_rooms.as_mut() else {
            return;
        };
        listing.loading = true;
        let space = listing.space.clone();
        if let Some(account) = self.active() {
            account.send(RoomCommand::ListSpaceRooms { space, more: true });
        }
        cx.notify();
    }

    /// Opens or closes a way to change the space being browsed.
    pub fn toggle_space_edit(&mut self, edit: SpaceEdit, cx: &mut Context<Self>) {
        if let Some(listing) = self.pages.space_rooms.as_mut() {
            listing.edit = (listing.edit != Some(edit)).then_some(edit);
        }
        cx.notify();
    }

    /// Moves a room of the space being browsed one up or down.
    pub fn move_space_room(&mut self, room: &ConversationId, up: bool, cx: &mut Context<Self>) {
        let Some(listing) = self.pages.space_rooms.as_mut() else {
            return;
        };
        let Some(from) = listing.rooms.iter().position(|r| r.id == *room) else {
            return;
        };
        let to = match up {
            true => from.checked_sub(1),
            false => Some(from + 1).filter(|to| *to < listing.rooms.len()),
        };
        let Some(to) = to else { return };
        // Shown at once; the backend lists them again after.
        listing.rooms.swap(from, to);
        let command = RoomCommand::MoveInSpace {
            space: listing.space.clone(),
            room: room.clone(),
            after: to.checked_sub(1).map(|ix| listing.rooms[ix].id.clone()),
        };
        self.send_active(command);
        cx.notify();
    }

    /// Suggests a room of the space being browsed, or no longer.
    pub fn suggest_space_room(
        &mut self,
        room: &ConversationId,
        suggested: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(listing) = self.pages.space_rooms.as_mut() else {
            return;
        };
        if let Some(listed) = listing.rooms.iter_mut().find(|r| r.id == *room) {
            listed.suggested = suggested;
        }
        let command = RoomCommand::SetSuggested {
            space: listing.space.clone(),
            room: room.clone(),
            suggested,
        };
        self.send_active(command);
        cx.notify();
    }

    /// The user's own rooms and spaces that the space being browsed does
    /// not list, by name.
    pub fn rooms_outside_space(&self) -> Vec<(ConversationId, String)> {
        let (Some(account), Some(listing)) = (self.active(), &self.pages.space_rooms) else {
            return Vec::new();
        };
        let rooms = account
            .conversations
            .items()
            .iter()
            .filter(|c| c.kind == caelum_core::ConversationKind::Group && c.joined())
            .map(|c| (c.id.clone(), c.name.clone()));
        let spaces = account
            .spaces
            .iter()
            .map(|s| (s.id.clone(), s.name.clone()));
        let mut outside: Vec<_> = rooms
            .chain(spaces)
            .filter(|(id, _)| {
                *id != listing.space && !listing.rooms.iter().any(|room| room.id == *id)
            })
            .collect();
        outside.sort_by_key(|(id, name)| (name.to_lowercase(), id.clone()));
        outside.dedup_by(|a, b| a.0 == b.0);
        outside
    }

    /// Opens the public room directory of the account's server, or of
    /// `server`, searching for `query` among the rooms of `network`.
    pub fn browse_directory(
        &mut self,
        server: Option<String>,
        query: String,
        network: DirectoryNetwork,
        cx: &mut Context<Self>,
    ) {
        self.make_room_for_page(cx);
        self.pages.space_rooms = None;
        let server = server
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let query = query.trim().to_owned();
        // The networks are those that the account's own server is bridged to.
        let network = match server {
            Some(_) => DirectoryNetwork::Own,
            None => network,
        };
        self.send_active(RoomCommand::ListPublicRooms {
            server: server.clone(),
            query: query.clone(),
            network: network.clone(),
            more: false,
        });
        self.pages.directory = Some(Directory {
            server,
            query,
            network,
            rooms: Vec::new(),
            loading: true,
            more: false,
            error: None,
        });
        cx.notify();
    }

    pub fn more_directory(&mut self, cx: &mut Context<Self>) {
        let Some(directory) = self.pages.directory.as_mut() else {
            return;
        };
        directory.loading = true;
        let command = BackendCommand::Room(RoomCommand::ListPublicRooms {
            server: directory.server.clone(),
            query: directory.query.clone(),
            network: directory.network.clone(),
            more: true,
        });
        self.send_active(command);
        cx.notify();
    }

    /// Joins a room, or shows it first where its server can tell about it.
    pub fn look_at(&mut self, target: String, cx: &mut Context<Self>) {
        let previews = self
            .active()
            .is_some_and(|a| a.protocol.capabilities().room_previews);
        if !previews {
            self.join(target);
            return;
        }
        self.preview_room(target, Vec::new(), false, None, cx);
    }

    /// Opens the room a link is to, at the message if it is to one. Shows
    /// the room first if the user is not in it.
    pub fn follow_room_link(
        &mut self,
        room: String,
        via: Vec<String>,
        message: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.preview_room(room, via, true, message, cx);
    }

    fn preview_room(
        &mut self,
        target: String,
        via: Vec<String>,
        linked: bool,
        message: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.send_active(RoomCommand::PreviewRoom {
            target: target.clone(),
            via: via.clone(),
        });
        self.pages.previewed_person = None;
        self.pages.previewed = Some(PreviewedRoom {
            target,
            via,
            linked,
            message,
            result: None,
        });
        cx.notify();
    }

    /// Shows who a link is to.
    pub fn preview_person(&mut self, id: String, cx: &mut Context<Self>) {
        self.pages.previewed = None;
        self.pages.previewed_person = Some(id);
        cx.notify();
    }

    /// Asks for the settings the open room's server offers.
    pub fn open_room_form(&mut self, cx: &mut Context<Self>) {
        let Some(conversation) = self.active_conversation.clone() else {
            return;
        };
        self.send_active(RoomCommand::FetchSettingsForm(conversation.clone()));
        self.pages.room_form = Some(RoomForm {
            conversation,
            form: None,
            saving: false,
            error: None,
        });
        cx.notify();
    }

    pub fn close_room_form(&mut self, cx: &mut Context<Self>) {
        self.pages.room_form = None;
        cx.notify();
    }

    pub fn close_preview(&mut self, cx: &mut Context<Self>) {
        self.pages.previewed = None;
        self.pages.previewed_person = None;
        cx.notify();
    }

    /// Joins the room shown in the dialog, and goes to the message in it
    /// that the user followed a link to. `reason` is for its members, should
    /// they decide on it.
    pub fn join_previewed(&mut self, reason: Option<String>, cx: &mut Context<Self>) {
        if let Some(room) = self.pages.previewed.take() {
            self.join_at(room.target, room.via, room.message, reason);
            cx.notify();
        }
    }

    /// Whether the user can read the room shown in the dialog without joining
    /// it.
    pub fn can_visit(&self, preview: &caelum_core::RoomPreview) -> bool {
        let known = |a: &Account| a.conversations.get(&preview.room.id).is_some();
        preview.world_readable && !preview.room.space && self.active().is_some_and(|a| !known(a))
    }

    /// Shows the messages of the room shown in the dialog, which the user does
    /// not join.
    pub fn visit_previewed(&mut self, cx: &mut Context<Self>) {
        let Some(room) = self.pages.previewed.take() else {
            return;
        };
        if let Some(Ok(preview)) = room.result {
            // One room at a time is read so.
            if self.visits() {
                self.close_conversation(cx);
            }
            self.opening.after_joining = room.message;
            self.send_active(RoomCommand::Visit(Box::new(preview)));
        }
        cx.notify();
    }
}
