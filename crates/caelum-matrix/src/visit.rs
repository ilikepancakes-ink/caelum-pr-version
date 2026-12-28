// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Reading a room without being in it, where its history is open to anyone.
//!
//! Nothing syncs such a room. A timeline around its newest message loads what
//! came before like any other, and asks for newer messages now and then. The
//! SDK does not know its members either, so their names are asked for as they
//! are needed.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use caelum_core::rt::{JoinHandle, JoinSet};
use caelum_core::{
    Conversation, ConversationDetails, ConversationId, ConversationKind, Message, Reader,
    RoomEvent, RoomPreview, TimelineEvent, Visit,
};
use futures_util::StreamExt as _;
use matrix_sdk::room::MessagesOptions;
use matrix_sdk::ruma::api::client::filter::LazyLoadOptions;
use matrix_sdk::ruma::api::client::state::get_state_event_for_key;
use matrix_sdk::ruma::api::error::ErrorKind;
use matrix_sdk::ruma::events::room::member::RoomMemberEventContent;
use matrix_sdk::ruma::events::{AnyStateEvent, StateEventType};
use matrix_sdk::ruma::{OwnedEventId, OwnedUserId, RoomId, UserId};
use matrix_sdk::{Client, Room, RoomState};
use matrix_sdk_common::serde_helpers::extract_thread_root;
use matrix_sdk_ui::timeline::{
    RoomExt as _, Timeline, TimelineEventFocusThreadMode, TimelineFocus,
};
use tokio::sync::watch;

use crate::error::SdkResult as _;
use crate::{Session, convert, fetch_replies, request_history};

/// What the ids of the messages start with, for finding their timeline.
pub(crate) const VISIT_IDS: &str = "visit-";

/// How many events load at first.
const AT_FIRST: u16 = 40;

/// How often newer messages are asked for, while the app is in front.
const POLL: Duration = Duration::from_secs(10);

/// How many pages of newer messages one poll loads at most: a server may never
/// say that there are no more.
const POLL_PAGES: usize = 10;

/// How many pages back the newest message outside of threads is looked for.
const NEWEST_PAGES: usize = 5;

/// How many names are asked for at once.
const NAMES_AT_ONCE: usize = 6;

/// The room the user reads without being in it.
pub(crate) struct OpenVisit {
    pub conversation: ConversationId,
    room: Room,
    /// Once the server gave its newest messages.
    timeline: Arc<OnceLock<Arc<Timeline>>>,
    names: Names,
    task: JoinHandle<()>,
    /// Loading older messages.
    history: JoinSet<()>,
}

impl Drop for OpenVisit {
    fn drop(&mut self) {
        self.task.abort();
        let room = self.room.clone();
        // The SDK keeps whether the room is encrypted, for which there is no
        // more use unless the user joined it.
        caelum_core::rt::spawn(async move {
            if room.state() == RoomState::Left
                && let Err(e) = room
                    .client()
                    .state_store()
                    .remove_room(room.room_id())
                    .await
            {
                log::debug!("forgetting {}: {e}", room.room_id());
            }
        });
    }
}

impl Session {
    /// Shows a room the user is not in, once its messages can be read.
    pub(crate) fn visit(&mut self, preview: RoomPreview) -> Result<()> {
        let conversation = preview.room.id.clone();
        let id = <&RoomId>::try_from(conversation.0.as_str())?;
        let room = self.client.room_to_read(id);
        if !matches!(room.state(), RoomState::Left) {
            bail!("you are in that room, or invited to it");
        }
        let hides_pictures = self.allowed.borrow().hides_pictures(false, None);
        let events = self.ctx.events.clone();
        let sieve = self.sieve(&room);
        let in_front = self.in_front.subscribe();
        let names = Names::default();
        let place = Arc::new(OnceLock::new());
        let (found, known, there) = (place.clone(), names.clone(), room.clone());
        let id = conversation.clone();
        let task = caelum_core::rt::spawn(async move {
            let timeline = match newest(&there, &known).await {
                Ok(timeline) => Arc::new(timeline),
                Err(e) => {
                    events.error(crate::error::plain(&e));
                    return;
                }
            };
            let _ = found.set(timeline.clone());
            events.send(RoomEvent::Details(Box::new(ConversationDetails {
                conversation: id.clone(),
                topic: preview.room.topic.clone(),
                via: crate::links::named(there.room_id(), preview.room.alias.as_deref()),
                ..Default::default()
            })));
            events.send(RoomEvent::ConversationUpserted(described(
                preview,
                &there,
                hides_pictures,
            )));
            events.send(RoomEvent::ConversationReady(id.clone()));
            tokio::select! {
                () = show(id, timeline.clone(), known, sieve, events) => {}
                () = keep_up(timeline, in_front) => {}
            }
        });
        self.visit = Some(OpenVisit {
            conversation,
            room,
            timeline: place,
            names,
            task,
            history: JoinSet::new(),
        });
        Ok(())
    }

    /// The visit to a room, if the user reads it without being in it.
    pub(crate) fn visit_to(&self, conversation: &ConversationId) -> Option<&OpenVisit> {
        self.visit
            .as_ref()
            .filter(|visit| visit.conversation == *conversation)
    }

    /// Ends the visit to a room, if there is one.
    pub(crate) fn end_visit(&mut self, conversation: &ConversationId) {
        if self.visit_to(conversation).is_some() {
            self.visit = None;
        }
    }

    /// Shows the live messages of the room the user visited, once they are in
    /// it. One they were invited to, or asked to join, waits for that.
    pub(crate) async fn settle_visit(&mut self) -> Result<()> {
        let left = |visit: &mut OpenVisit| visit.room.state() != RoomState::Left;
        let Some(visit) = self.visit.take_if(left) else {
            return Ok(());
        };
        let conversation = visit.conversation.clone();
        if visit.room.state() == RoomState::Joined {
            self.open(conversation).await
        } else {
            self.open_invite(conversation);
            Ok(())
        }
    }

    /// Loads older messages of the room the user visits.
    pub(crate) fn load_older_in_visit(&mut self, conversation: ConversationId) {
        let Some(visit) = self.visit.as_mut() else {
            return;
        };
        // Until then the first ones are on their way.
        let Some(timeline) = visit.timeline.get().cloned() else {
            return;
        };
        request_history(
            &mut visit.history,
            timeline,
            self.ctx.events.clone(),
            conversation,
            None,
        );
    }
}

impl OpenVisit {
    pub(crate) fn room(&self) -> Room {
        self.room.clone()
    }

    pub(crate) fn timeline(&self) -> Result<Arc<Timeline>> {
        self.timeline
            .get()
            .cloned()
            .ok_or_else(|| anyhow!("its messages have not loaded yet"))
    }

    pub(crate) fn names(&self) -> Names {
        self.names.clone()
    }
}

/// A room as the conversation the user reads.
fn described(preview: RoomPreview, room: &Room, hides_pictures: bool) -> Conversation {
    let listed = preview.room;
    let mut conversation = Conversation::new(listed.id.0, listed.name, ConversationKind::Group);
    conversation.avatar = listed.avatar;
    conversation.encrypted = room.encryption_state().is_encrypted();
    conversation.hides_pictures = hides_pictures;
    conversation.visit = Some(Visit {
        join_rule: preview.join_rule,
    });
    conversation
}

/// Streams the messages to the UI.
async fn show(
    conversation: ConversationId,
    timeline: Arc<Timeline>,
    names: Names,
    mut sieve: crate::sieve::Sieve,
    events: caelum_core::EventSink,
) {
    let own = convert::Own::of(timeline.room());
    let mut converted = convert::Converted::default();
    let mut fetched = HashSet::new();
    let mut named = names.changes();
    let (mut items, mut stream) = timeline.subscribe().await;
    loop {
        let shown: Vec<_> = items.iter().cloned().collect();
        let mut messages = convert::messages(&shown, &own, &HashMap::new(), &mut converted);
        names.look_up(timeline.room(), &messages);
        names.apply(&mut messages);
        sieve.keep(&mut messages);
        events.send(TimelineEvent::TimelineReset {
            conversation: conversation.clone(),
            messages,
        });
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
}

/// Loads what is sent while the user reads.
async fn keep_up(timeline: Arc<Timeline>, mut in_front: watch::Receiver<bool>) {
    loop {
        if in_front.wait_for(|front| *front).await.is_err() {
            return;
        }
        for _ in 0..POLL_PAGES {
            match timeline.paginate_forwards(AT_FIRST).await {
                Ok(false) => {}
                Ok(true) => break,
                Err(e) => {
                    log::debug!("newer messages: {e}");
                    break;
                }
            }
        }
        caelum_core::rt::time::sleep(POLL).await;
    }
}

/// A timeline around a room's newest message.
async fn newest(room: &Room, names: &Names) -> Result<Timeline> {
    let target = newest_event(room, names).await?;
    let timeline = room
        .timeline_builder()
        .with_focus(TimelineFocus::Event {
            target,
            num_context_events: AT_FIRST,
            thread_mode: TimelineEventFocusThreadMode::Automatic {
                hide_threaded_events: true,
            },
        })
        .with_internal_id_prefix(format!(
            "{VISIT_IDS}{}:",
            matrix_sdk::ruma::TransactionId::new()
        ));
    crate::build(timeline)
        .await
        .context("loading the room's messages")
}

/// A room's newest event that is not in a thread, or where the newest thread
/// starts if all of them are.
async fn newest_event(room: &Room, names: &Names) -> Result<OwnedEventId> {
    let mut from = None;
    let mut thread = None;
    for _ in 0..NEWEST_PAGES {
        let mut options = MessagesOptions::backward();
        options.from = from.take();
        options.limit = AT_FIRST.into();
        options.filter.lazy_load_options = LazyLoadOptions::Enabled {
            include_redundant_members: false,
        };
        let page = match room.messages(options).await {
            Ok(page) => page,
            Err(e)
                if matches!(
                    e.client_api_error_kind(),
                    Some(ErrorKind::Forbidden | ErrorKind::NotFound)
                ) =>
            {
                log::debug!("reading {}: {e}", room.room_id());
                bail!(
                    "Your server cannot show this room to someone who is not in it. It may \
                     have nobody there yet: join the room to read it."
                )
            }
            Err(e) => return Err(e).into_anyhow().context("loading the room's messages"),
        };
        names.learn(&page.state);
        for event in &page.chunk {
            let Some(id) = event.event_id() else {
                continue;
            };
            match extract_thread_root(event.raw()) {
                None => return Ok(id.to_owned()),
                Some(root) => _ = thread.get_or_insert(root),
            }
        }
        from = page.end;
        if from.is_none() {
            break;
        }
    }
    thread.ok_or_else(|| anyhow!("There is nothing in this room to read."))
}

/// What the members of a room the user is not in are called there, as far as
/// its messages have shown them.
#[derive(Clone)]
pub(crate) struct Names {
    known: Arc<watch::Sender<HashMap<OwnedUserId, Reader>>>,
    /// Those asked for, whether or not the server said.
    asked: Arc<Mutex<HashSet<OwnedUserId>>>,
}

impl Default for Names {
    fn default() -> Self {
        Self {
            known: Arc::new(watch::Sender::new(HashMap::new())),
            asked: Arc::default(),
        }
    }
}

impl Names {
    pub(crate) fn changes(&self) -> watch::Receiver<HashMap<OwnedUserId, Reader>> {
        self.known.subscribe()
    }

    /// Takes the names from a room's state.
    fn learn(&self, state: &[matrix_sdk::ruma::serde::Raw<AnyStateEvent>]) {
        #[derive(serde::Deserialize)]
        struct Member {
            r#type: StateEventType,
            state_key: OwnedUserId,
            content: RoomMemberEventContent,
        }
        let members: Vec<_> = state
            .iter()
            .filter_map(|event| event.deserialize_as_unchecked::<Member>().ok())
            .filter(|member| member.r#type == StateEventType::RoomMember)
            .map(|member| (member.state_key, member.content))
            .collect();
        if let Ok(mut asked) = self.asked.lock() {
            asked.extend(members.iter().map(|(user, _)| user.clone()));
        }
        self.add(members);
    }

    fn add(&self, members: Vec<(OwnedUserId, RoomMemberEventContent)>) {
        if members.is_empty() {
            return;
        }
        self.known.send_modify(|known| {
            known.extend(members.into_iter().map(|(user, member)| {
                let named = Reader {
                    id: user.to_string(),
                    name: member
                        .displayname
                        .filter(|name| !name.trim().is_empty())
                        .unwrap_or_else(|| user.to_string()),
                    avatar: member.avatar_url.map(|url| url.to_string()),
                };
                (user, named)
            }));
        });
    }

    /// Asks for the names that `messages` need, once each. They show as
    /// [`Self::changes`] says.
    pub(crate) fn look_up(&self, room: &Room, messages: &[Message]) {
        let Ok(mut asked) = self.asked.lock() else {
            return;
        };
        let wanted: Vec<OwnedUserId> = messages
            .iter()
            .flat_map(nameless)
            .filter_map(|user| OwnedUserId::try_from(user).ok())
            .filter(|user| asked.insert(user.clone()))
            .collect();
        if wanted.is_empty() {
            return;
        }
        let (names, room) = (self.clone(), room.clone());
        caelum_core::rt::spawn(async move {
            let (client, id) = (room.client(), room.room_id().to_owned());
            let mut found = futures_util::stream::iter(wanted)
                .map(|user| {
                    let (client, id) = (client.clone(), id.clone());
                    async move { Some((user.clone(), member(&client, &id, &user).await?)) }
                })
                .buffer_unordered(NAMES_AT_ONCE)
                .ready_chunks(NAMES_AT_ONCE);
            while let Some(members) = found.next().await {
                names.add(members.into_iter().flatten().collect());
            }
        });
    }

    /// Puts the names in place of the addresses that stand for them.
    pub(crate) fn apply(&self, messages: &mut [Message]) {
        let known = self.known.borrow();
        if known.is_empty() {
            return;
        }
        let find = |user: &str| known.get(<&UserId>::try_from(user).ok()?);
        let name = |shown: &mut String| {
            if let Some(member) = find(shown) {
                *shown = member.name.clone();
            }
        };
        for message in messages {
            if let Some(sender) = find(&message.sender_id) {
                if message.sender_name == message.sender_id {
                    message.sender_name = sender.name.clone();
                }
                message.sender_avatar = message.sender_avatar.take().or(sender.avatar.clone());
            }
            if let Some(reply) = &mut message.reply_to {
                name(&mut reply.sender_name);
            }
            if let Some((sender, _)) = message.thread.as_mut().and_then(|t| t.latest.as_mut()) {
                name(sender);
            }
            let reacted = message.reactions.iter_mut().flat_map(|r| &mut r.others);
            for person in reacted.filter(|person| person.name == person.id) {
                if let Some(known) = find(&person.id) {
                    *person = known.clone();
                }
            }
            // The words for a change to the room name who made it, first, and
            // whom it is about.
            let Some(change) = &mut message.change else {
                continue;
            };
            if let Some(sender) = find(&message.sender_id)
                && let Some(did) = message.body.strip_prefix(&message.sender_id)
            {
                message.body = format!("{}{did}", sender.name);
            }
            if let Some(member) = &mut change.member
                && member.name == member.id
                && let Some(known) = find(&member.id)
            {
                message.body = message.body.replacen(&member.id, &known.name, 1);
                member.name = known.name.clone();
            }
        }
    }
}

/// The addresses that stand for names in a message.
fn nameless(message: &Message) -> impl Iterator<Item = &str> {
    let reply = message.reply_to.as_ref().map(|r| r.sender_name.as_str());
    let latest = message.thread.as_ref().and_then(|t| t.latest.as_ref());
    let about = message.change.as_ref().and_then(|c| c.member.as_ref());
    let reacted = message.reactions.iter().flat_map(|r| &r.others);
    [
        Some(message.sender_name.as_str()),
        reply,
        latest.map(|(sender, _)| sender.as_str()),
        about.map(|member| member.name.as_str()),
    ]
    .into_iter()
    .flatten()
    .chain(reacted.map(|person| person.name.as_str()))
    .filter(|name| name.starts_with('@') && name.contains(':'))
}

/// Who someone is in a room, as its server says.
async fn member(client: &Client, room: &RoomId, user: &UserId) -> Option<RoomMemberEventContent> {
    let request = get_state_event_for_key::v3::Request::new(
        room.to_owned(),
        StateEventType::RoomMember,
        user.to_string(),
    );
    let answer = match client.send(request).await {
        Ok(answer) => answer,
        Err(e) => {
            log::debug!("the name of a member: {e}");
            return None;
        }
    };
    answer
        .into_content()
        .deserialize_as_unchecked::<RoomMemberEventContent>()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelum_core::{
        ChangeKind, ChangedMember, Reaction, ReplyPreview, RoomChange, ThreadSummary,
    };
    use matrix_sdk::ruma::events::room::member::MembershipState;
    use matrix_sdk::ruma::{mxc_uri, user_id};

    #[test]
    fn addresses_give_way_to_names() {
        let names = Names::default();
        let mut alice = RoomMemberEventContent::new(MembershipState::Join);
        alice.displayname = Some("Alice".into());
        alice.avatar_url = Some(mxc_uri!("mxc://example.org/alice").to_owned());
        let mut bob = RoomMemberEventContent::new(MembershipState::Leave);
        bob.displayname = Some(" ".into());
        names.add(vec![
            (user_id!("@alice:example.org").to_owned(), alice),
            (user_id!("@bob:example.org").to_owned(), bob),
        ]);
        let message = |sender: &str| Message {
            reply_to: Some(ReplyPreview {
                sender_name: "@alice:example.org".into(),
                body: "Hello".into(),
                ..Default::default()
            }),
            thread: Some(ThreadSummary {
                replies: 1,
                latest: Some(("@carol:example.org".into(), "Hi".into())),
            }),
            reactions: vec![Reaction {
                key: "👍".into(),
                own: false,
                others: vec![
                    crate::convert::nobody(user_id!("@alice:example.org")),
                    crate::convert::nobody(user_id!("@dan:example.org")),
                ],
            }],
            ..Message::text("1", sender, "@alice:example.org", 0)
        };
        let mut messages = [
            message("@alice:example.org"),
            message("@bob:example.org"),
            message("@carol:example.org"),
        ];
        names.apply(&mut messages);
        assert_eq!(messages[0].sender_name, "Alice");
        assert_eq!(
            messages[0].sender_avatar.as_deref(),
            Some("mxc://example.org/alice")
        );
        // Without a name, and unknown.
        assert_eq!(messages[1].sender_name, "@bob:example.org");
        assert_eq!(messages[2].sender_name, "@carol:example.org");
        for message in &messages {
            assert_eq!(message.reply_to.as_ref().unwrap().sender_name, "Alice");
            // What someone wrote stays as it is.
            assert_eq!(message.body, "@alice:example.org");
            let reacted = message.reactions[0].others.iter();
            let reacted: Vec<_> = reacted.map(|person| person.name.as_str()).collect();
            assert_eq!(reacted, ["Alice", "@dan:example.org"]);
        }
        let unknown: Vec<_> = nameless(&messages[0]).collect();
        assert_eq!(unknown, ["@carol:example.org", "@dan:example.org"]);

        let mut change = Message::text(
            "2",
            "@alice:example.org",
            "@alice:example.org invited @bob:example.org",
            0,
        );
        change.change = Some(RoomChange {
            what: ChangeKind::Invited,
            member: Some(ChangedMember {
                id: "@alice:example.org".into(),
                name: "@alice:example.org".into(),
                own: false,
            }),
        });
        let mut by_bob = change.clone();
        by_bob.sender_id = "@bob:example.org".into();
        by_bob.body = "@bob:example.org invited @alice:example.org".into();
        let mut changes = [change, by_bob];
        names.apply(&mut changes);
        assert_eq!(changes[0].body, "Alice invited @bob:example.org");
        assert_eq!(changes[1].body, "@bob:example.org invited Alice");
    }
}
