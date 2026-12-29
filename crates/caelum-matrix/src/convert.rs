// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Mapping from matrix-sdk types to the Anemo model.

use std::collections::HashMap;
use std::sync::Arc;

use caelum_core::markup::Rich;
use caelum_core::{
    Attachment, AttachmentKind, CallRecord, Conversation, ConversationKind, Doubt, IdentityTrust,
    Invite, Location, Message, MessageKind, MessageState, NewPoll, PeerIdentity, Poll, PollAnswer,
    PreviewedLink, Reaction, Reader, ReplyPreview, ShowPictures, ThreadSummary, WAVEFORM_MAX,
};
use matrix_sdk::encryption::identities::UserIdentity;
use matrix_sdk::media::{MediaFormat, MediaRequestParameters, MediaThumbnailSettings};
use matrix_sdk::ruma::events::location::AssetType;
use matrix_sdk::ruma::events::poll::start::PollKind;
use matrix_sdk::ruma::events::room::message::MessageType;
use matrix_sdk::ruma::events::room::{ImageInfo, MediaSource};
use matrix_sdk::ruma::events::sticker::StickerEventContent;
use matrix_sdk::ruma::media::Method;
use matrix_sdk::ruma::{
    MilliSecondsSinceUnixEpoch, OwnedDeviceId, OwnedEventId, OwnedMxcUri, OwnedRoomId, OwnedUserId,
    RoomId, UInt, UserId,
};
use matrix_sdk::{BaseRoom, Room, RoomState};
use matrix_sdk_ui::timeline::{
    EmbeddedEvent, EventSendState, EventTimelineItem, LatestEventValue, LiveLocationState,
    MembershipChange, MsgLikeContent, MsgLikeKind, Profile, RoomExt as _, TimelineDetails,
    TimelineEventShieldState, TimelineEventShieldStateCode, TimelineItem, TimelineItemContent,
};

use crate::spoiler;

/// What an invitation says, read once from the store.
#[derive(Clone, Debug, Default)]
pub struct InviteInfo {
    pub inviter: Option<String>,
    pub inviter_address: Option<String>,
    pub reason: Option<String>,
    /// The inviter marked it a direct chat.
    pub direct: bool,
}

impl InviteInfo {
    pub async fn of(room: &Room) -> Self {
        let direct = room.is_direct().await.unwrap_or(false);
        let invite = match room.invite_details().await {
            Ok(invite) => invite,
            Err(e) => {
                log::warn!("invitation to {}: {e}", room.room_id());
                return Self {
                    direct,
                    ..Default::default()
                };
            }
        };
        let address = invite.inviter_id.to_string();
        let name = invite.inviter.map(|member| member.name().to_owned());
        Self {
            inviter: Some(name.unwrap_or_else(|| address.clone())),
            inviter_address: Some(address),
            reason: (invite.invitee.event().reason()).and_then(caelum_core::given_reason),
            direct,
        }
    }
}

/// The other person of a direct chat with exactly one.
pub fn direct_peer(room: &Room) -> Option<OwnedUserId> {
    let targets = room.direct_targets();
    let mut users = targets.iter().filter_map(|t| t.as_user_id());
    match (users.next(), users.next()) {
        (Some(user), None) => Some(user.to_owned()),
        _ => None,
    }
}

/// How far the user trusts `identity`.
pub fn identity_trust(identity: &UserIdentity) -> IdentityTrust {
    if identity.is_verified() {
        IdentityTrust::Verified
    } else if identity.has_verification_violation() {
        IdentityTrust::Changed
    } else {
        IdentityTrust::Unverified
    }
}

/// A room as a conversation. `invite` says what its invitation says, for a
/// room the user is invited to; `peer` is the other person of a direct chat
/// with their trust, when they have an identity; `preview` is its latest
/// message, when it has one.
pub fn conversation(
    room: &Room,
    invite: Option<&InviteInfo>,
    peer: Option<(&UserId, IdentityTrust)>,
    preview: Option<&Preview>,
) -> Conversation {
    let name = room
        .cached_display_name()
        .map(|n| n.to_string())
        .or_else(|| room.name())
        .unwrap_or_else(|| room.room_id().to_string());
    let kind = if room.direct_targets_length() > 0 {
        ConversationKind::Direct
    } else {
        ConversationKind::Group
    };
    let mut c = Conversation::new(room.room_id().to_string(), name, kind);
    c.unread = room.num_unread_messages();
    c.mentions = room.num_unread_mentions();
    c.last_activity_ms = room.latest_event_timestamp().map(|ts| i64::from(ts.0));
    c.encrypted = room.encryption_state().is_encrypted();
    // A direct chat without a picture of its own shows the other person's.
    c.avatar = room.avatar_url().map(|url| url.to_string()).or_else(|| {
        let user = direct_peer(room)?;
        let info = room.clone_info();
        let hero = info.heroes().iter().find(|hero| hero.user_id == user)?;
        hero.avatar_url.as_ref().map(|url| url.to_string())
    });
    c.peer = peer.map(|(user, trust)| PeerIdentity {
        user_id: user.to_string(),
        trust,
    });
    if room.state() == RoomState::Invited {
        let invite = invite.cloned().unwrap_or_default();
        if invite.direct {
            c.kind = ConversationKind::Direct;
        }
        c.invite = Some(Invite {
            inviter: invite.inviter,
            inviter_address: invite.inviter_address,
            reason: invite.reason,
        });
    }
    c.last_message = preview.map(|p| p.line(c.kind));
    if room.state() == RoomState::Knocked {
        c.knocked = true;
        c.last_message = Some("You asked to join".to_owned());
    }
    c.favourite = room.is_favourite();
    c.low_priority = room.is_low_priority();
    c.marked_unread = room.is_marked_unread();
    c
}

/// What the user's account keeps about a room that [`conversation`] does
/// not read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    /// The user's own groups it is in: its `u.*` tags, by name.
    pub groups: Vec<String>,
    /// The server sends its notices there, as another tag says.
    pub server_notices: bool,
    /// Whether pictures show there by themselves.
    pub pictures: Option<ShowPictures>,
}

pub async fn kept(room: &Room) -> Kept {
    let pictures = crate::strangers::room_previews(room).await;
    use matrix_sdk::ruma::events::tag::TagName;
    match room.tags().await {
        Ok(Some(tags)) => {
            let mut names: Vec<String> = tags
                .keys()
                .filter_map(|tag| match tag {
                    TagName::User(name) => Some(name.as_ref().trim_start_matches("u.").to_owned()),
                    _ => None,
                })
                .filter(|name| !name.trim().is_empty())
                .collect();
            names.sort();
            Kept {
                groups: names,
                server_notices: tags.contains_key(&TagName::ServerNotice),
                pictures,
            }
        }
        none => {
            if let Err(e) = none {
                log::debug!("tags of {}: {e}", room.room_id());
            }
            Kept {
                pictures,
                ..Default::default()
            }
        }
    }
}

/// A room's latest message, as the room list shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    /// Who sent it, unless `text` already says.
    sender: Option<String>,
    text: String,
}

impl Preview {
    /// The line for a conversation of `kind`: group chats name the sender.
    pub fn line(&self, kind: ConversationKind) -> String {
        match (&self.sender, kind) {
            (Some(sender), ConversationKind::Group) => format!("{sender}: {}", self.text),
            _ => self.text.clone(),
        }
    }
}

/// Each room's latest message. The SDK works out which event that is, for
/// the rooms it is told to watch; a preview is made again only when that
/// event changes, as making one reads the sender's profile from the store.
#[derive(Default)]
pub struct Previews {
    rooms: HashMap<OwnedRoomId, (LatestKey, Option<Preview>)>,
}

/// Which event a preview was made from: a new message, an edit or a
/// deletion each change it.
type LatestKey = (Option<OwnedEventId>, Option<MilliSecondsSinceUnixEpoch>);

impl Previews {
    /// Brings the previews up to date with `rooms`, forgetting other rooms.
    pub async fn refresh(&mut self, rooms: &[Room]) {
        let mut rooms_now = HashMap::new();
        for room in rooms {
            let latest = BaseRoom::latest_event(room);
            let key = (latest.event_id(), latest.timestamp());
            let entry = match self.rooms.remove(room.room_id()) {
                Some(entry) if entry.0 == key => entry,
                _ => (key, preview(room, hidden(&latest)).await),
            };
            rooms_now.insert(room.room_id().to_owned(), entry);
        }
        self.rooms = rooms_now;
    }

    pub fn get(&self, room: &RoomId) -> Option<&Preview> {
        self.rooms.get(room)?.1.as_ref()
    }
}

/// Why the files of a room's latest message are hidden, where they are.
fn hidden(latest: &matrix_sdk::latest_events::LatestEventValue) -> Vec<Option<String>> {
    use matrix_sdk::latest_events::LatestEventValue as Latest;
    match latest {
        Latest::Remote(event) => spoiler::of_json(Some(event.raw()), None),
        Latest::LocalIsSending(local)
        | Latest::LocalHasBeenSent { value: local, .. }
        | Latest::LocalCannotBeSent(local) => {
            let content = local.content.raw().0.deserialize_as_unchecked();
            content.map(spoiler::of_content).unwrap_or_default()
        }
        Latest::None | Latest::RemoteInvite { .. } => Vec::new(),
    }
}

/// A room's latest message, as the SDK last worked it out, whose files are
/// `hidden`; `None` before it has, or when the room has nothing to show.
async fn preview(room: &Room, hidden: Vec<Option<String>>) -> Option<Preview> {
    match room.latest_event().await {
        LatestEventValue::Remote {
            sender,
            profile,
            content,
            ..
        }
        | LatestEventValue::Local {
            sender,
            profile,
            content,
            ..
        } => summary(sender_name(&sender, &profile), &content, hidden),
        // The room list says so itself.
        LatestEventValue::RemoteInvite { .. } | LatestEventValue::None => None,
    }
}

/// What `name`'s event says, in a line. Its files are `hidden`.
fn summary(
    name: String,
    event: &TimelineItemContent,
    hidden: Vec<Option<String>>,
) -> Option<Preview> {
    let by = |text: String| {
        Some(Preview {
            sender: Some(name.clone()),
            text,
        })
    };
    let about = |text: String| Some(Preview { sender: None, text });
    match event {
        TimelineItemContent::MsgLike(MsgLikeContent {
            kind: MsgLikeKind::Poll(poll),
            ..
        }) => by(format!("Poll: {}", poll.results().question)),
        TimelineItemContent::MsgLike(MsgLikeContent {
            kind: MsgLikeKind::Message(message),
            ..
        }) if let Some(place) = shared_place(message.msgtype()) => by(place.preview()),
        TimelineItemContent::CallInvite | TimelineItemContent::RtcNotification { .. } => {
            about(format!("{name} started a call"))
        }
        // The SDK picks the user's own joining, and others' knocks the user
        // can answer.
        TimelineItemContent::MembershipChange(change) => {
            let member = change
                .display_name()
                .unwrap_or_else(|| change.user_id().to_string());
            match change.change()? {
                MembershipChange::Joined
                | MembershipChange::InvitationAccepted
                | MembershipChange::KnockAccepted => about(format!("{member} joined")),
                MembershipChange::Invited => about(format!("{name} invited {member}")),
                MembershipChange::Knocked => about(format!("{member} asked to join")),
                _ => None,
            }
        }
        TimelineItemContent::MsgLike(MsgLikeContent {
            kind: MsgLikeKind::LiveLocation(_),
            ..
        }) => about(format!("{name} shared their location")),
        _ => {
            let (kind, body, _, attachment) = content(event)?;
            let body = open_text(body, formatted(event));
            match attachment {
                Some(a) if body.is_empty() => by(files_line(a, further_files(event).len(), hidden)),
                _ if kind == MessageKind::Emote => about(format!("{name} {body}")),
                _ => by(body),
            }
        }
    }
}

/// The messages a timeline's items were converted to, kept so that a change
/// to one item does not convert the others again, their HTML above all.
#[derive(Default)]
pub struct Converted(HashMap<usize, (Arc<TimelineItem>, Option<Message>)>);

impl Converted {
    /// Items never change, only get replaced, and one that is kept here
    /// shares its address with no other.
    fn key(item: &Arc<TimelineItem>) -> usize {
        Arc::as_ptr(item) as usize
    }

    /// Converts the items that are new, and forgets those that are gone.
    fn update(&mut self, items: &[Arc<TimelineItem>], own: &Own) {
        let mut before = std::mem::take(&mut self.0);
        self.0 = items
            .iter()
            .map(|item| {
                let key = Self::key(item);
                let kept = before
                    .remove(&key)
                    .unwrap_or_else(|| (item.clone(), message(item, own)));
                (key, kept)
            })
            .collect();
    }

    fn get(&self, item: &Arc<TimelineItem>) -> Option<&Message> {
        self.0.get(&Self::key(item))?.1.as_ref()
    }
}

/// Who the user is, and on which device.
#[derive(Clone)]
pub struct Own {
    pub user: OwnedUserId,
    pub device: Option<OwnedDeviceId>,
}

impl Own {
    pub fn of(room: &Room) -> Self {
        Self {
            user: room.own_user_id().to_owned(),
            device: room.client().device_id().map(ToOwned::to_owned),
        }
    }
}

/// Converts a timeline to messages. An own message counts as read once
/// another member's read receipt points at it or at a later event.
///
/// Each other member's receipt shows at the message it points at, or at
/// the last one before it (nobody has to read what changed in the room),
/// except on the reader's own message, where it goes without saying.
/// `members` names the readers and who reacted; others are named as the
/// timeline knows them.
pub fn messages(
    items: &[Arc<TimelineItem>],
    own: &Own,
    members: &HashMap<OwnedUserId, Reader>,
    converted: &mut Converted,
) -> Vec<Message> {
    converted.update(items, own);
    let mut messages: Vec<Message> = Vec::new();
    let mut read_up_to = None;
    // The last message that is not a change to the room.
    let mut last_written = None;
    // Readers by the profiles the timeline has for senders.
    let mut senders: HashMap<&UserId, Reader> = HashMap::new();
    for item in items {
        let Some(event) = item.as_event() else {
            continue;
        };
        if let TimelineDetails::Ready(profile) = event.sender_profile() {
            senders.entry(event.sender()).or_insert_with(|| Reader {
                id: event.sender().to_string(),
                name: sender_name(event.sender(), event.sender_profile()),
                avatar: profile.avatar_url.as_ref().map(ToString::to_string),
            });
        }
    }
    let named = |user: &UserId| {
        let known = members.get(user).or_else(|| senders.get(user));
        known.cloned().unwrap_or_else(|| nobody(user))
    };
    for item in items {
        let Some(event) = item.as_event() else {
            continue;
        };
        if let Some(message) = converted.get(item) {
            if message.kind != MessageKind::Change {
                last_written = Some(messages.len());
            }
            let mut message = message.clone();
            for reaction in &mut message.reactions {
                for person in &mut reaction.others {
                    if let Ok(user) = <&UserId>::try_from(&*person.id) {
                        *person = named(user);
                    }
                }
            }
            messages.push(message);
        }
        let Some(last_ix) = last_written else {
            continue;
        };
        let last = &mut messages[last_ix];
        let mut receipts: Vec<_> = event
            .read_receipts()
            .iter()
            .filter(|(user, _)| **user != own.user)
            .collect();
        if receipts.is_empty() {
            continue;
        }
        read_up_to = Some(last_ix);
        // The latest reader first.
        receipts.sort_by_key(|(_, receipt)| std::cmp::Reverse(receipt.ts));
        for (user, _) in receipts {
            if user.as_str() == last.sender_id {
                continue;
            }
            last.read_by.push(named(user));
        }
    }
    if let Some(last) = read_up_to {
        for message in &mut messages[..=last] {
            if message.own && message.state == MessageState::Sent {
                message.state = MessageState::Read;
            }
        }
    }
    messages
}

/// Someone whose name is not known, by their address.
pub fn nobody(user: &UserId) -> Reader {
    Reader {
        id: user.to_string(),
        name: user.to_string(),
        avatar: None,
    }
}

/// The other members with a read receipt or a reaction in the timeline that
/// `members` does not name yet.
pub fn unnamed_readers(
    items: &[Arc<TimelineItem>],
    own: &UserId,
    members: &HashMap<OwnedUserId, Reader>,
) -> Vec<OwnedUserId> {
    let mut found: Vec<OwnedUserId> = Vec::new();
    for event in items.iter().filter_map(|item| item.as_event()) {
        let reactions = event.reactions();
        let reacted = reactions.iter().flat_map(|(_, senders)| senders.keys());
        for user in event.read_receipts().keys().chain(reacted) {
            if user != own && !members.contains_key(user) && !found.contains(user) {
                found.push(user.clone());
            }
        }
    }
    found
}

/// Converts a timeline item to a message, or `None` for items Anemo does
/// not show (date dividers, read markers, changes not worth a word).
pub fn message(item: &TimelineItem, own: &Own) -> Option<Message> {
    let event = item.as_event()?;
    let (change, body) = crate::changes::change(event, own).unzip();
    let (kind, body, edited, mut attachment) = match (call(event), body) {
        (Some(call), _) => (
            MessageKind::Call(call),
            call.text(event.is_own()),
            false,
            None,
        ),
        (None, Some(body)) => (MessageKind::Change, body, false, None),
        (None, None) => content(event.content())?,
    };
    let mut state = send_state(event);
    let mut more_files = further_files(event.content());
    if let Some(attachment) = &mut attachment {
        let files = std::iter::once(&mut *attachment).chain(&mut more_files);
        for (file, spoiler) in files.zip(spoiler::of_event(event)) {
            file.spoiler = spoiler;
        }
        // Only the server's copy says whether it is hidden, and it shows
        // once it is sent.
        if event.is_local_echo() && state == MessageState::Sent {
            state = MessageState::Sending;
        }
    }
    let poll = event
        .content()
        .as_msglike()
        .and_then(|msg_like| match &msg_like.kind {
            MsgLikeKind::Poll(state) => Some(poll(state, &own.user)),
            _ => None,
        });
    let previewed = match kind {
        MessageKind::Text | MessageKind::Notice => crate::preview::shown(event, &body),
        _ => PreviewedLink::First,
    };
    let location = event
        .content()
        .as_msglike()
        .and_then(|msg_like| match &msg_like.kind {
            MsgLikeKind::Message(message) => shared_place(message.msgtype()),
            MsgLikeKind::LiveLocation(state) => live_place(state),
            _ => None,
        });
    let body = location.as_ref().map_or(body, Location::uri);
    let body = match event.redaction_reason().map(str::trim) {
        Some(reason) if kind == MessageKind::Redacted && !reason.is_empty() => {
            format!("{body}: {reason}")
        }
        _ => body,
    };
    Some(Message {
        id: item.unique_id().0.clone(),
        event_id: event.event_id().map(ToString::to_string),
        sender_id: event.sender().to_string(),
        sender_name: sender_name(event.sender(), event.sender_profile()),
        body,
        timestamp_ms: i64::from(event.timestamp().0),
        own: event.is_own(),
        state,
        kind,
        encrypted: event.encryption_info().is_some() || kind == MessageKind::Undecryptable,
        doubt: doubt(event, own),
        failure: failure(event),
        change,
        edited,
        mentions_user: event.is_highlighted() && !event.is_own(),
        reactions: event
            .reactions()
            .iter()
            .map(|(key, senders)| Reaction {
                key: key.clone(),
                own: senders.contains_key(&own.user),
                // `messages` puts their names.
                others: senders
                    .keys()
                    .filter(|sender| **sender != own.user)
                    .map(|sender| nobody(sender))
                    .collect(),
            })
            .collect(),
        reply_to: reply_preview(event),
        attachment,
        more_files,
        thread: thread_summary(event),
        in_thread: None,
        sender_avatar: match event.sender_profile() {
            TimelineDetails::Ready(profile) => profile.avatar_url.as_ref().map(|u| u.to_string()),
            _ => None,
        },
        poll,
        location,
        formatted: formatted(event.content()),
        previewed,
        read_by: Vec::new(),
    })
}

/// The call an event starts. How it went is for [`crate::calls::Records`]
/// to say.
fn call(event: &EventTimelineItem) -> Option<CallRecord> {
    match event.content() {
        TimelineItemContent::CallInvite | TimelineItemContent::RtcNotification { .. } => {
            crate::calls::started(event.original_json()?)
        }
        _ => None,
    }
}

/// The place a message shares, if it says one that Anemo can read.
fn shared_place(msgtype: &MessageType) -> Option<Location> {
    let MessageType::Location(content) = msgtype else {
        return None;
    };
    let mut place = Location::from_uri(content.geo_uri())?;
    place.description = content
        .location
        .as_ref()
        .and_then(|location| location.description.clone())
        .filter(|description| !description.trim().is_empty());
    Some(place)
}

/// Where someone who shares their location was last.
fn live_place(state: &LiveLocationState) -> Option<Location> {
    let latest = state.latest_location()?;
    let mut place = Location::from_uri(latest.geo_uri())?;
    place.description = latest
        .description()
        .or(state.description())
        .map(str::to_owned);
    let timeout = i64::try_from(state.timeout().as_millis()).unwrap_or(i64::MAX);
    place.live_until = Some(match state.is_live() {
        true => i64::from(state.ts().0).saturating_add(timeout),
        false => 0,
    });
    Some(place)
}

/// A message's formatting, when it was sent as HTML.
fn formatted(content: &TimelineItemContent) -> Option<Rich> {
    let TimelineItemContent::MsgLike(msg_like) = content else {
        return None;
    };
    let MsgLikeKind::Message(message) = &msg_like.kind else {
        return None;
    };
    rich(message.msgtype())
}

/// The formatting of a message's text, or of its file's caption.
pub fn rich(msgtype: &MessageType) -> Option<Rich> {
    use matrix_sdk::ruma::events::room::message::MessageFormat;
    if let MessageType::ServerNotice(notice) = msgtype {
        return server_notice(notice);
    }
    let formatted = match msgtype {
        MessageType::Text(text) => text.formatted.as_ref(),
        MessageType::Notice(notice) => notice.formatted.as_ref(),
        MessageType::Emote(emote) => emote.formatted.as_ref(),
        MessageType::Image(image) => image.formatted_caption(),
        MessageType::Video(video) => video.formatted_caption(),
        MessageType::Audio(audio) => audio.formatted_caption(),
        MessageType::File(file) => file.formatted_caption(),
        MessageType::Gallery(gallery) => gallery.formatted.as_ref(),
        _ => None,
    }?;
    (formatted.format == MessageFormat::Html)
        .then(|| crate::html::rich(&formatted.body))
        .flatten()
}

/// A notice from a server with whom to write to about it, if it says.
/// Anybody can send one, so it shows the address itself.
fn server_notice(
    notice: &matrix_sdk::ruma::events::room::message::ServerNoticeMessageEventContent,
) -> Option<Rich> {
    use caelum_core::markup::{Block, BlockKind, Span, Style};
    let contact = notice.admin_contact.as_ref()?;
    if !crate::html::is_web_link(contact) {
        return None;
    }
    let address = contact.strip_prefix("mailto:").unwrap_or(contact);
    let mut text = Block::new(BlockKind::Paragraph, notice.body.clone());
    text.find_links();
    let mut whom = Block::new(BlockKind::Paragraph, format!("Contact: {address}"));
    whom.spans.push(Span {
        range: whom.text.len() - address.len()..whom.text.len(),
        style: Style::Link(contact.clone()),
    });
    Some(Rich {
        blocks: vec![text, whom],
    })
}

/// `body` for places that cannot reveal its hidden parts, by the message's
/// formatting.
pub fn open_text(body: String, rich: Option<Rich>) -> String {
    match rich {
        Some(rich) if rich.has_spoilers() => rich.masked_text(),
        _ => body,
    }
}

/// A poll as it stands, with the user's own votes.
fn poll(state: &matrix_sdk_ui::timeline::PollState, own: &UserId) -> Poll {
    let results = state.results();
    let voters: std::collections::HashSet<&OwnedUserId> =
        results.votes.values().flatten().collect();
    Poll {
        answers: results
            .answers
            .iter()
            .map(|answer| {
                let votes = results.votes.get(&answer.id);
                PollAnswer {
                    id: answer.id.clone(),
                    text: answer.text.clone(),
                    votes: votes.map_or(0, Vec::len),
                    own: votes.is_some_and(|v| v.iter().any(|u| u == own)),
                }
            })
            .collect(),
        question: results.question,
        max_selections: u32::try_from(results.max_selections).unwrap_or(1).max(1),
        disclosed: matches!(results.kind, PollKind::Disclosed),
        ended: results.end_time.is_some(),
        voters: voters.len(),
    }
}

/// One line for a message quoted in another: its text, or what it sends.
fn quoted(event: &EmbeddedEvent) -> String {
    content(&event.content)
        .map(|(_, body, _, attachment)| match attachment {
            Some(a) if body.is_empty() => {
                let json = event.original_json.as_ref();
                let hidden = spoiler::of_json(json, event.latest_edit_json.as_ref());
                files_line(a, further_files(&event.content).len(), hidden)
            }
            _ => open_text(body, formatted(&event.content)),
        })
        .unwrap_or_else(|| "Message".to_owned())
}

fn reply_preview(event: &EventTimelineItem) -> Option<ReplyPreview> {
    let details = event.content().in_reply_to()?;
    let id = Some(details.event_id.to_string());
    Some(match &details.event {
        TimelineDetails::Ready(original) => ReplyPreview {
            id,
            sent_ms: Some(i64::from(original.timestamp.0)),
            sender_name: sender_name(&original.sender, &original.sender_profile),
            body: quoted(original),
        },
        TimelineDetails::Error(_) => ReplyPreview {
            id: None,
            sent_ms: None,
            sender_name: String::new(),
            body: "The original message is not available".to_owned(),
        },
        TimelineDetails::Unavailable | TimelineDetails::Pending => ReplyPreview {
            id,
            sent_ms: None,
            sender_name: String::new(),
            body: "Loading…".to_owned(),
        },
    })
}

/// The thread a message starts, unless every reply in it was deleted.
fn thread_summary(event: &EventTimelineItem) -> Option<ThreadSummary> {
    let summary = event.content().thread_summary()?;
    if summary.num_replies == 0 {
        return None;
    }
    let latest = match &summary.latest_event {
        TimelineDetails::Ready(latest) => Some((
            sender_name(&latest.sender, &latest.sender_profile),
            quoted(latest),
        )),
        _ => None,
    };
    Some(ThreadSummary {
        replies: summary.num_replies,
        latest,
    })
}

/// Replies whose original message is not loaded, by the reply's event id,
/// for `Timeline::fetch_details_for_event`.
pub fn missing_replies(items: &[Arc<TimelineItem>]) -> Vec<OwnedEventId> {
    items
        .iter()
        .filter_map(|item| item.as_event())
        .filter(|event| {
            event
                .content()
                .in_reply_to()
                .is_some_and(|details| matches!(details.event, TimelineDetails::Unavailable))
        })
        .filter_map(|event| event.event_id().map(ToOwned::to_owned))
        .collect()
}

pub(crate) fn sender_name(sender: &UserId, profile: &TimelineDetails<Profile>) -> String {
    match profile {
        TimelineDetails::Ready(profile) => profile
            .display_name
            .clone()
            .unwrap_or_else(|| sender.to_string()),
        _ => sender.to_string(),
    }
}

/// Why an encrypted message may not be from its sender (MSC4153).
///
/// Nothing about a key that came from the key backup, which cannot prove
/// whose it was: that goes for all of the history of a new device. Nothing
/// about what this device sent either, verified or not.
fn doubt(event: &EventTimelineItem, own: &Own) -> Option<Doubt> {
    let device = event.encryption_info()?.sender_device.as_ref();
    let from_here = event.is_own() && device.is_some() && device == own.device.as_ref();
    if from_here || event.content().is_redacted() {
        return None;
    }
    match event.get_shield(false) {
        TimelineEventShieldState::Red { code } => doubt_of(code),
        TimelineEventShieldState::Grey { .. } | TimelineEventShieldState::None => None,
    }
}

fn doubt_of(code: TimelineEventShieldStateCode) -> Option<Doubt> {
    use TimelineEventShieldStateCode as Code;
    match code {
        Code::UnsignedDevice => Some(Doubt::UnverifiedDevice),
        Code::UnknownDevice => Some(Doubt::UnknownDevice),
        Code::VerificationViolation => Some(Doubt::NewIdentity),
        Code::MismatchedSender => Some(Doubt::OtherSender),
        // The message says itself that it is not encrypted, and people the
        // user never verified are not worth a word at each message.
        Code::SentInClear | Code::AuthenticityNotGuaranteed | Code::UnverifiedIdentity => None,
    }
}

/// Why a message was not sent, where there is something to say or do about
/// it.
fn failure(event: &EventTimelineItem) -> Option<String> {
    match event.send_state()? {
        EventSendState::SendingFailed { error, .. } => crate::error::unsent(error),
        EventSendState::NotSentYet { .. } | EventSendState::Sent { .. } => None,
    }
}

fn send_state(event: &EventTimelineItem) -> MessageState {
    match event.send_state() {
        None | Some(EventSendState::Sent { .. }) => MessageState::Sent,
        Some(EventSendState::NotSentYet { .. }) => MessageState::Sending,
        Some(EventSendState::SendingFailed { .. }) => MessageState::Failed,
    }
}

type Content = (MessageKind, String, bool, Option<Attachment>);

/// What a copy of something in a room sends.
pub enum Copied {
    /// A message: its latest text, or its file, which keeps pointing at the
    /// same media (and, in encrypted rooms, carries the key to it).
    Message(MessageType),
    /// A sticker, likewise.
    Sticker(Box<StickerEventContent>),
    /// A poll that asks the same, without its votes.
    Poll(NewPoll),
}

pub fn forwardable(content: &TimelineItemContent) -> Option<Copied> {
    let TimelineItemContent::MsgLike(msg_like) = content else {
        return None;
    };
    let message = match &msg_like.kind {
        MsgLikeKind::Message(message) => match message.msgtype() {
            MessageType::VerificationRequest(_) => return None,
            // The user is no server.
            MessageType::ServerNotice(notice) => MessageType::text_plain(&notice.body),
            // It says where its sender was, not where the user is.
            MessageType::Location(place) => {
                MessageType::Location(place.clone().with_asset_type(AssetType::Pin))
            }
            other => other.clone(),
        },
        MsgLikeKind::Sticker(sticker) => {
            let sticker = sticker.content().clone();
            // Without what it answered.
            let copy = StickerEventContent::with_source(sticker.body, sticker.info, sticker.source);
            return Some(Copied::Sticker(copy.into()));
        }
        MsgLikeKind::Poll(state) => {
            let asked = state.results();
            return Some(Copied::Poll(NewPoll {
                question: asked.question,
                answers: asked.answers.into_iter().map(|a| a.text).collect(),
                max_selections: u32::try_from(asked.max_selections).unwrap_or(u32::MAX),
                disclosed: matches!(asked.kind, PollKind::Disclosed),
            }));
        }
        _ => return None,
    };
    Some(Copied::Message(message))
}

fn content(content: &TimelineItemContent) -> Option<Content> {
    let TimelineItemContent::MsgLike(msg_like) = content else {
        return None;
    };
    Some(match &msg_like.kind {
        MsgLikeKind::Message(message) => {
            let (kind, body, attachment) = message_type(message.msgtype());
            (kind, body, message.is_edited(), attachment)
        }
        MsgLikeKind::Redacted => (
            MessageKind::Redacted,
            "Message deleted".to_owned(),
            false,
            None,
        ),
        MsgLikeKind::UnableToDecrypt(_) => (
            MessageKind::Undecryptable,
            "Unable to decrypt this message yet".to_owned(),
            false,
            None,
        ),
        MsgLikeKind::Sticker(sticker) => {
            let content = sticker.content();
            let info = &content.info;
            let dimensions = info
                .width
                .zip(info.height)
                .and_then(|(w, h)| Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?)));
            (
                MessageKind::Text,
                String::new(),
                false,
                Some(Attachment {
                    kind: AttachmentKind::Image,
                    name: if content.body.trim().is_empty() {
                        "Sticker".to_owned()
                    } else {
                        content.body.clone()
                    },
                    mime: info.mimetype.clone(),
                    size: info.size.map(u64::from),
                    dimensions,
                    sticker: true,
                    blurhash: info.blurhash.clone(),
                    ..Default::default()
                }),
            )
        }
        MsgLikeKind::Poll(state) => (
            MessageKind::Text,
            state.results().question,
            state.is_edit(),
            None,
        ),
        // Until there is a first place, which goes in its stead.
        MsgLikeKind::LiveLocation(_) => {
            (MessageKind::Text, "Live location".to_owned(), false, None)
        }
        _ => (
            MessageKind::Unsupported,
            "Unsupported message".to_owned(),
            false,
            None,
        ),
    })
}

/// The line for a message without text: its first file, how many `more` there
/// are, and why each is hidden, if it is.
pub fn files_line(mut first: Attachment, more: usize, hidden: Vec<Option<String>>) -> String {
    first.spoiler = hidden.into_iter().next().flatten();
    first.summary_with(more)
}

/// The files of a gallery after the first, which counts as the message's.
fn further_files(content: &TimelineItemContent) -> Vec<Attachment> {
    let Some(message) = content.as_message() else {
        return Vec::new();
    };
    if !matches!(message.msgtype(), MessageType::Gallery(_)) {
        return Vec::new();
    }
    let files = crate::gallery::files(message.msgtype());
    files.iter().skip(1).filter_map(gallery_file).collect()
}

/// One of the files of a gallery, with its own caption.
fn gallery_file(file: &MessageType) -> Option<Attachment> {
    let (_, caption, attachment) = message_type(file);
    Some(Attachment {
        caption: (!caption.trim().is_empty())
            .then(|| rich(file).unwrap_or_else(|| Rich::plain(&caption))),
        ..attachment?
    })
}

/// The kind and text of a message, and its attachment. A media message's
/// text is its caption: empty when the body is only the file name.
pub fn message_type(msgtype: &MessageType) -> (MessageKind, String, Option<Attachment>) {
    let media = |kind, filename: &str, caption: Option<&str>, mime, size, dimensions| {
        (
            MessageKind::Text,
            caption.unwrap_or_default().to_owned(),
            Some(Attachment {
                kind,
                name: filename.to_owned(),
                mime,
                size,
                dimensions,
                ..Default::default()
            }),
        )
    };
    let ms = |d: std::time::Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
    let uint = |n: Option<UInt>| n.map(u64::from);
    let pixels =
        |w: Option<UInt>, h: Option<UInt>| Some((u32::try_from(w?).ok()?, u32::try_from(h?).ok()?));
    match msgtype {
        MessageType::Text(t) => (MessageKind::Text, t.body.clone(), None),
        MessageType::Notice(n) => (MessageKind::Notice, n.body.clone(), None),
        MessageType::Emote(e) => (MessageKind::Emote, e.body.clone(), None),
        // Not muted as what bots say is: servers send few, and those matter.
        MessageType::ServerNotice(n) => (MessageKind::Text, n.body.clone(), None),
        MessageType::Image(i) => {
            let info = i.info.as_deref();
            let mut image = media(
                AttachmentKind::Image,
                i.filename(),
                i.caption(),
                info.and_then(|i| i.mimetype.clone()),
                uint(info.and_then(|i| i.size)),
                info.and_then(|i| pixels(i.width, i.height)),
            );
            if let Some(attachment) = &mut image.2 {
                attachment.blurhash = info.and_then(|i| i.blurhash.clone());
            }
            image
        }
        MessageType::Video(v) => {
            let info = v.info.as_deref();
            let mut video = media(
                AttachmentKind::Video,
                v.filename(),
                v.caption(),
                info.and_then(|i| i.mimetype.clone()),
                uint(info.and_then(|i| i.size)),
                info.and_then(|i| pixels(i.width, i.height)),
            );
            if let Some(attachment) = &mut video.2 {
                attachment.duration_ms = info.and_then(|i| i.duration).map(ms);
                attachment.blurhash = info.and_then(|i| i.blurhash.clone());
            }
            video
        }
        MessageType::Audio(a) => {
            let info = a.info.as_deref();
            let mut audio = media(
                AttachmentKind::Audio,
                a.filename(),
                a.caption(),
                info.and_then(|i| i.mimetype.clone()),
                uint(info.and_then(|i| i.size)),
                None,
            );
            if let Some(attachment) = &mut audio.2 {
                // Element puts the duration and waveform of voice messages
                // in MSC1767's audio block, others in the info.
                attachment.duration_ms = a
                    .audio
                    .as_ref()
                    .map(|details| details.duration)
                    .or(info.and_then(|i| i.duration))
                    .map(ms);
                attachment.waveform = a
                    .audio
                    .as_ref()
                    .map(|details| {
                        details
                            .waveform
                            .iter()
                            .map(|v| u16::try_from(v.get()).unwrap_or(u16::MAX).min(WAVEFORM_MAX))
                            .collect()
                    })
                    .unwrap_or_default();
                attachment.voice = a.voice.is_some();
            }
            audio
        }
        MessageType::File(f) => {
            let info = f.info.as_deref();
            media(
                AttachmentKind::File,
                f.filename(),
                f.caption(),
                info.and_then(|i| i.mimetype.clone()),
                uint(info.and_then(|i| i.size)),
                None,
            )
        }
        MessageType::Location(l) => (
            MessageKind::Text,
            match shared_place(msgtype) {
                Some(place) => place.preview(),
                None => format!("Location: {}", l.body),
            },
            None,
        ),
        // Its caption, and the first of the files; see [`crate::gallery::files`] for the rest.
        MessageType::Gallery(gallery) => match crate::gallery::files(msgtype).first() {
            Some(first) => (MessageKind::Text, gallery.body.clone(), gallery_file(first)),
            None => (
                MessageKind::Unsupported,
                "Unsupported message".to_owned(),
                None,
            ),
        },
        // Its body is a fallback saying the client cannot verify in chats.
        MessageType::VerificationRequest(_) => (
            MessageKind::Notice,
            "Asked to verify each other.".to_owned(),
            None,
        ),
        other => (MessageKind::Unsupported, other.body().to_owned(), None),
    }
}

/// Longest side of the thumbnails Anemo asks the server for.
const THUMBNAIL_SIZE: u32 = 800;
/// Side of the avatars Anemo asks the server for: twice the largest it
/// shows, for sharp ones on dense screens.
const AVATAR_SIZE: u32 = 96;
/// Largest side of the custom emoji and stickers Anemo asks the server for.
const PACK_IMAGE_SIZE: u32 = 256;

/// A sender thumbnail or a server resize can flatten an animation. Use the
/// original for likely animations within the usual automatic preview size.
fn prefer_original(name: &str, info: Option<&ImageInfo>) -> bool {
    if info
        .and_then(|i| i.size)
        .is_some_and(|n| u64::from(n) > caelum_core::media::PREVIEW_LIMIT)
    {
        return false;
    }
    if let Some(animated) = info.and_then(|i| i.is_animated) {
        return animated;
    }
    let animated = |mime: &str| {
        matches!(
            mime.split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "image/gif"
                | "image/webp"
                | "image/png"
                | "image/apng"
                | "image/avif"
                | "image/avif-sequence"
        )
    };
    info.and_then(|i| i.mimetype.as_deref())
        .is_some_and(animated)
        || caelum_core::media::guess_mime(name)
            .as_deref()
            .is_some_and(animated)
}

pub(super) fn thumbnail_format(method: Method, size: u32) -> MediaFormat {
    let mut settings = MediaThumbnailSettings::with_method(method, size.into(), size.into());
    settings.animated = true;
    MediaFormat::Thumbnail(settings)
}

/// How to download a picture by its `mxc://` URI: a small square thumbnail.
pub fn avatar_request(key: &str) -> Option<MediaRequestParameters> {
    let uri: OwnedMxcUri = key.into();
    uri.is_valid().then(|| MediaRequestParameters {
        source: MediaSource::Plain(uri),
        format: thumbnail_format(Method::Crop, AVATAR_SIZE),
    })
}

/// How to download a picture by its `mxc://` URI as it was uploaded.
pub fn whole_picture(key: &str) -> Option<MediaRequestParameters> {
    let uri: OwnedMxcUri = key.into();
    uri.is_valid().then(|| MediaRequestParameters {
        source: MediaSource::Plain(uri),
        format: MediaFormat::File,
    })
}

/// How to download a custom emoji or sticker by its `mxc://` URI: a
/// thumbnail scaled to fit, uncropped.
pub fn image_request(key: &str) -> Option<MediaRequestParameters> {
    scaled(key, PACK_IMAGE_SIZE)
}

/// How to download a picture among a message's text.
pub fn text_picture(key: &str) -> Option<MediaRequestParameters> {
    scaled(key, THUMBNAIL_SIZE)
}

fn scaled(key: &str, side: u32) -> Option<MediaRequestParameters> {
    let uri: OwnedMxcUri = key.into();
    uri.is_valid().then(|| MediaRequestParameters {
        source: MediaSource::Plain(uri),
        format: thumbnail_format(Method::Scale, side),
    })
}

/// How to download a sticker, or a thumbnail of it.
/// How to download a sticker, or a thumbnail of it, and whether that is
/// the whole file.
pub fn sticker_request(
    sticker: &matrix_sdk_ui::timeline::Sticker,
    thumbnail: bool,
) -> (MediaRequestParameters, bool) {
    let content = sticker.content();
    let source = MediaSource::from(content.source.clone());
    let format = match (&source, thumbnail) {
        (MediaSource::Plain(_), true) if !prefer_original(&content.body, Some(&content.info)) => {
            thumbnail_format(Method::Scale, THUMBNAIL_SIZE)
        }
        _ => MediaFormat::File,
    };
    let whole = matches!(format, MediaFormat::File);
    (MediaRequestParameters { source, format }, whole)
}

/// How to download a media message's file, or a thumbnail of an image,
/// and whether that is the whole file. Encrypted images have no server
/// thumbnails, so without one from the sender the whole file is fetched.
pub fn media_request(
    msgtype: &MessageType,
    thumbnail: bool,
) -> Option<(MediaRequestParameters, bool)> {
    let (source, sender_thumbnail, image) = match msgtype {
        MessageType::Image(i) => (
            &i.source,
            i.info.as_ref().and_then(|i| i.thumbnail_source.clone()),
            true,
        ),
        MessageType::Video(v) => (
            &v.source,
            v.info.as_ref().and_then(|i| i.thumbnail_source.clone()),
            false,
        ),
        MessageType::Audio(a) => (&a.source, None, false),
        MessageType::File(f) => (
            &f.source,
            f.info.as_ref().and_then(|i| i.thumbnail_source.clone()),
            false,
        ),
        _ => return None,
    };
    let file = |source: MediaSource| MediaRequestParameters {
        source,
        format: MediaFormat::File,
    };
    if !thumbnail
        || matches!(msgtype, MessageType::Image(i) if prefer_original(i.filename(), i.info.as_deref()))
    {
        return Some((file(source.clone()), true));
    }
    if let Some(sender_thumbnail) = sender_thumbnail {
        return Some((file(sender_thumbnail), false));
    }
    if !image {
        return None;
    }
    Some(match source {
        MediaSource::Plain(_) => (
            MediaRequestParameters {
                source: source.clone(),
                format: thumbnail_format(Method::Scale, THUMBNAIL_SIZE),
            },
            false,
        ),
        MediaSource::Encrypted(_) => (file(source.clone()), true),
    })
}

pub fn thread_entry(
    item: &matrix_sdk_ui::timeline::thread_list_service::ThreadListItem,
) -> caelum_core::ThreadEntry {
    use matrix_sdk_ui::timeline::thread_list_service::ThreadListItemEvent;
    let describe = |event: &ThreadListItemEvent| {
        let body = event
            .content
            .as_ref()
            .and_then(|event| Some((content(event)?, further_files(event).len())))
            .map(|((_, body, _, attachment), more)| match attachment {
                Some(a) if body.is_empty() => {
                    let hidden = spoiler::of_json(Some(&event.original_json), None);
                    files_line(a, more, hidden)
                }
                _ => body,
            })
            .unwrap_or_else(|| "Message".to_owned());
        (sender_name(&event.sender, &event.sender_profile), body)
    };
    let (sender, body) = describe(&item.root_event);
    caelum_core::ThreadEntry {
        root: item.root_event.event_id.to_string(),
        sender,
        body,
        summary: ThreadSummary {
            replies: item.num_replies,
            latest: item.latest_event.as_ref().map(describe),
        },
        // The conversation counts them.
        unread: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use matrix_sdk::ruma::events::room::message::{
        EmoteMessageEventContent, NoticeMessageEventContent, TextMessageEventContent,
    };

    #[test]
    fn only_what_may_be_forged_is_doubted() {
        use TimelineEventShieldStateCode as Code;
        for (code, doubt) in [
            (Code::UnsignedDevice, Some(Doubt::UnverifiedDevice)),
            (Code::UnknownDevice, Some(Doubt::UnknownDevice)),
            (Code::VerificationViolation, Some(Doubt::NewIdentity)),
            (Code::MismatchedSender, Some(Doubt::OtherSender)),
            // Everything from before a device existed, by the key backup.
            (Code::AuthenticityNotGuaranteed, None),
            (Code::UnverifiedIdentity, None),
            (Code::SentInClear, None),
        ] {
            assert_eq!(doubt_of(code), doubt, "{code:?}");
        }
    }

    #[test]
    fn explicit_animation_flag_takes_precedence_over_the_file_name() {
        let mut info = ImageInfo::new();
        info.is_animated = Some(true);
        assert!(prefer_original("sticker", Some(&info)));
        info.is_animated = Some(false);
        assert!(!prefer_original("still.png", Some(&info)));
    }

    #[test]
    fn previews_preserve_animation_without_replacing_other_thumbnails() {
        for (name, mime, size, original) in [
            ("picture", "image/gif", 100, true),
            ("picture", "image/webp", 100, true),
            ("picture", "image/png", 100, true),
            ("picture", "image/apng", 100, true),
            ("picture", "image/avif", 100, true),
            ("picture.avif", "application/octet-stream", 100, true),
            ("picture.gif", "image/gif", 20_000_000, false),
            ("picture.jpg", "image/jpeg", 100, false),
        ] {
            let msg: MessageType = serde_json::from_value(serde_json::json!({
                "msgtype":"m.image", "body":name, "url":"mxc://example.org/full",
                "info":{"mimetype":mime, "size":size, "thumbnail_url":"mxc://example.org/thumb"}
            }))
            .unwrap();
            let (request, whole) = media_request(&msg, true).unwrap();
            assert_eq!(whole, original);
            assert!(matches!(request.format, MediaFormat::File));
            assert_eq!(
                match request.source {
                    MediaSource::Plain(uri) => uri.to_string(),
                    _ => panic!("expected plain media"),
                },
                if original {
                    "mxc://example.org/full"
                } else {
                    "mxc://example.org/thumb"
                }
            );
        }
        assert!(
            matches!(avatar_request("mxc://example.org/avatar").unwrap().format, MediaFormat::Thumbnail(settings) if settings.animated)
        );
    }

    #[test]
    fn group_previews_name_the_sender() {
        let said = summary("Ann".into(), &TimelineItemContent::CallInvite, Vec::new()).unwrap();
        assert_eq!(said.line(ConversationKind::Group), "Ann started a call");
        let said = Preview {
            sender: Some("Ann".into()),
            text: "hello".into(),
        };
        assert_eq!(said.line(ConversationKind::Group), "Ann: hello");
        assert_eq!(said.line(ConversationKind::Direct), "hello");
    }

    #[test]
    fn a_picture_brings_its_colors() {
        let hash = "LEHV6nWB2yk8pyo0adR*.7kCMdnj";
        for kind in ["m.image", "m.video"] {
            let content: MessageType = serde_json::from_value(serde_json::json!({
                "msgtype": kind,
                "body": "a file",
                "url": "mxc://example.org/a",
                "info": { "xyz.amorgan.blurhash": hash },
            }))
            .unwrap();
            let attachment = message_type(&content).2.unwrap();
            assert_eq!(attachment.blurhash.as_deref(), Some(hash), "{kind}");
        }
    }

    #[test]
    fn a_server_notice_shows_with_whom_to_contact() {
        let notice = |contact: Option<&str>| -> MessageType {
            serde_json::from_value(serde_json::json!({
                "msgtype": "m.server_notice",
                "body": "Too many users.",
                "server_notice_type": "m.server_notice.usage_limit_reached",
                "admin_contact": contact,
            }))
            .unwrap()
        };
        let (kind, body, file) = message_type(&notice(None));
        assert_eq!((kind, &*body), (MessageKind::Text, "Too many users."));
        assert!(file.is_none());
        assert_eq!(rich(&notice(None)), None);
        assert_eq!(rich(&notice(Some("javascript:alert(1)"))), None);
        let shown = rich(&notice(Some("mailto:admin@example.org"))).unwrap();
        let whom = &shown.blocks[1];
        assert_eq!(whom.text, "Contact: admin@example.org");
        assert_eq!(&whom.text[whom.spans[0].range.clone()], "admin@example.org");
    }

    #[test]
    fn text_types_map_to_kinds() {
        let (kind, body, _) =
            message_type(&MessageType::Text(TextMessageEventContent::plain("hello")));
        assert_eq!((kind, body.as_str()), (MessageKind::Text, "hello"));
        let (kind, _, _) = message_type(&MessageType::Notice(NoticeMessageEventContent::plain(
            "bot",
        )));
        assert_eq!(kind, MessageKind::Notice);
        let (kind, body, _) = message_type(&MessageType::Emote(EmoteMessageEventContent::plain(
            "waves",
        )));
        assert_eq!((kind, body.as_str()), (MessageKind::Emote, "waves"));
    }
}
