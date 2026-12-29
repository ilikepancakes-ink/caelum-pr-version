// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! XMPP backend for Vireo, built on tokio-xmpp and xmpp-parsers.
//!
//! One account is one [`run`] task holding one client connection. The
//! client handles STARTTLS, SASL, resource binding, reconnection and Stream
//! Management (XEP-0198); this module implements the IM layer: roster and
//! presence, one-to-one chat, Message Carbons, MAM history, MUC, chat
//! states, delivery receipts and displayed markers, corrections,
//! retractions, reactions and replies.

mod account;
mod archive;
mod attachments;
mod avatar;
mod blocking;
mod bosh;
mod calls;
mod catch_up;
mod commands;
mod connection;
mod connector;
mod contact_notify;
mod contacts;
mod directory;
mod error;
mod framing;
mod hibernate;
mod hostmeta;
mod index;
mod legacy_bookmarks;
mod manage;
mod mds;
mod media;
mod mention;
mod messages;
mod moderation;
mod muc;
mod nick;
mod notify;
mod notify_sync;
mod omemo;
mod own_vcard;
mod parse;
mod people;
mod pep;
mod pm;
mod presence;
mod preview;
mod push;
mod readers;
mod search;
mod serial;
mod sharing;
mod spoiler;
mod stickers;
mod stream;
mod threads;
mod timeline;
mod typing;
mod unknown_encryption;
mod uploads;
mod voice;
mod websocket;
mod xml;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use caelum_core::{
    BackendCommand, BackendContext, BackendEvent, Conversation, ConversationId, Member, Message,
    MessageKind, MessageState, NotificationQueue, NotifyLevel, Presence as Availability, StartMode,
    now_ms, secret_keys,
};
use caelum_core::{RoomEvent, TimelineEvent};
use futures_util::StreamExt as _;
use tokio::sync::mpsc;
use tokio_xmpp::Stanza;
use tokio_xmpp::jid::{BareJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::minidom::rxml::xml_ncname;
use tokio_xmpp::parsers::chatstates::ChatState;
use tokio_xmpp::parsers::disco::{DiscoInfoQuery, DiscoInfoResult, DiscoItemsResult, Identity};
use tokio_xmpp::parsers::displayed_markers::{Displayed, Markable};
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::message::{Id as MessageId, Lang, Message as XmppMessage, MessageType};
use tokio_xmpp::parsers::message_correct::Replace;
use tokio_xmpp::parsers::ns;
use tokio_xmpp::parsers::presence::Show;
use tokio_xmpp::parsers::reactions::{Reaction as XmppReaction, Reactions};
use tokio_xmpp::parsers::receipts;
use tokio_xmpp::parsers::roster::Roster;
use tokio_xmpp::parsers::stanza_error::{DefinedCondition, ErrorType, StanzaError};
use tokio_xmpp::parsers::stanza_id::OriginId;
use tokio_xmpp::parsers::stream_error::ReceivedStreamError;

use crate::catch_up::CatchUp;
use crate::connection::Connection;
use crate::error::reason;
use crate::muc::{MucSession, Room};
use crate::omemo::{Incoming, OmemoSession, QueuedSend};
use crate::parse::{
    Action, Envelope, NS_FALLBACK, NS_REPLY, NS_RETRACT, ParseContext, Parsed, ReplyRef, Unwrapped,
};
use crate::sharing::Share;
use crate::spoiler::{Text, Written};
use crate::stream::{connect, connection_lost, sasl2};
use crate::timeline::Timelines;
use crate::uploads::{Outgoing, UPLOAD_ITEMS};

/// Names Vireo in entity capabilities (XEP-0115), which every contact
/// sees.
const CAPS_NODE: &str = "https://caelum.im/vireo";
/// How long a send may wait for the transport before it counts as failed.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
/// Message Processing Hints (XEP-0334).
const NS_HINTS: &str = "urn:xmpp:hints";
/// Message Reactions (XEP-0444).
const NS_REACTIONS: &str = "urn:xmpp:reactions:0";
/// Last Message Correction (XEP-0308).
const NS_CORRECT: &str = "urn:xmpp:message-correct:0";
/// The body a retraction carries for clients without XEP-0424.
const RETRACT_FALLBACK: &str =
    "This person attempted to retract a previous message, but it's unsupported by your client.";

/// What runs the app's accounts.
pub const BACKEND: caelum_core::Backend = caelum_core::Backend {
    run: |ctx| Box::pin(run(ctx)),
    live_share_until: |_, _| None,
    chat_link: |_| None,
    link_to: |_| None,
    settings_files: &[
        "xmpp-notifications.json",
        "xmpp-presence.json",
        "xmpp-receipts.json",
        "xmpp-sticker-order.json",
        "xmpp-threads-followed.json",
    ],
};

/// Runs one XMPP account until it logs out, shuts down or the UI goes away.
pub async fn run(ctx: BackendContext) {
    let events = ctx.events.clone();
    if let StartMode::Login(request) = &ctx.mode
        && request.register
    {
        events.send(BackendEvent::Status("Creating the account…".into()));
        let created = async {
            let own =
                BareJid::new(request.user.trim()).context("enter a JID like you@example.org")?;
            account::register(&own, request.server.trim(), &request.password).await
        };
        if let Err(e) = created.await {
            events.send(BackendEvent::LoginFailed(format!("{e:#}")));
            return;
        }
    }
    match Session::start(ctx) {
        Ok(session) => session.run().await,
        Err(e) => {
            events.send(BackendEvent::LoginFailed(format!("{e:#}")));
        }
    }
}

/// A text to send, as the user wrote it.
#[derive(Clone)]
struct Wrote {
    body: String,
    reply_to: Option<String>,
    /// As for [`Outgoing`].
    thread: Option<String>,
    mentions: Vec<Member>,
}

/// What an own message was sent from, for another try.
enum Asked {
    Text(Wrote),
    File(Outgoing),
}

/// The text of a message as its sender typed it.
fn typed(message: &Message) -> String {
    match message.kind {
        MessageKind::Emote => format!("/me {}", message.body),
        _ => message.body.clone(),
    }
}

/// A text of the user's as a stanza that lacks its body, as that may have
/// to be encrypted.
struct Draft {
    stanza: XmppMessage,
    /// The body; empty for a file without a caption.
    body: String,
}

/// How long a voice message is, in milliseconds, and its waveform.
type Recording = (u64, Vec<u16>);

/// Results of work the session spawned.
enum Internal {
    Uploaded {
        conversation: BareJid,
        id: String,
        share: Box<Share>,
        draft: Box<Draft>,
    },
    UploadFailed {
        conversation: BareJid,
        id: String,
        error: String,
    },
    /// A file to forward was downloaded to `path`: send it.
    Forward {
        to: BareJid,
        path: PathBuf,
        caption: String,
    },
    /// A picture for the user's own sticker pack was uploaded.
    StickerUploaded(Result<Box<Share>>),
}

struct Session {
    ctx: BackendContext,
    client: Connection,
    own: BareJid,
    server: String,
    password: String,
    ever_online: bool,
    /// There is a stream now: what is sent need not wait for one.
    online: bool,
    attempts: stream::Attempts,
    roster: BTreeMap<BareJid, Conversation>,
    /// Which message supplies the preview, independent of its timestamp.
    latest: HashMap<BareJid, String>,
    answers: notify::Answers,
    rooms: HashMap<BareJid, Room>,
    open: HashSet<BareJid>,
    /// The messages asked for from the archive (XEP-0313).
    archive: archive::ArchiveSession,
    /// Sent messages not yet confirmed, for error reporting.
    pending: HashMap<String, BareJid>,
    /// What the messages sent in this run were sent from, by message id.
    asked: HashMap<String, Asked>,
    /// Messages known here, for corrections, reactions and replies.
    timelines: Timelines,
    /// What is kept of them on this device.
    messages: messages::MessageStore,
    /// Conversations read while offline, for others to be told.
    read_offline: HashSet<BareJid>,
    http: reqwest::Client,
    /// Files on their way to the server (XEP-0363).
    uploads: uploads::UploadSession,
    /// Attachments the UI asked for whose address the sender has yet to
    /// send: the message, and whether as a thumbnail.
    waiting_media: Vec<(ConversationId, String, bool)>,
    internal_tx: mpsc::UnboundedSender<Internal>,
    internal: mpsc::UnboundedReceiver<Internal>,
    /// What the user and their contacts let each other see.
    contacts: contacts::ContactSession,
    /// What people call themselves.
    nicks: nick::NickSession,
    people: people::PeopleSession,
    /// The availability and status message the user chose.
    own_presence: caelum_core::OwnPresence,
    /// The app is in the background, so the server may hold back presence
    /// and chat states (XEP-0352).
    in_background: bool,
    /// Who is typing.
    typing: typing::TypingSession,
    /// The id of the latest markable message per conversation that has not
    /// been marked displayed yet.
    unmarked: HashMap<BareJid, String>,
    /// Which receipts the user lets others have.
    receipts: caelum_core::Receipts,
    /// OMEMO state and the fetches and messages waiting on it.
    e2e: OmemoSession,
    /// Room lookups, invitations and bookmarks.
    muc: MucSession,
    /// Notification levels the user chose, by conversation.
    notify_levels: HashMap<BareJid, NotifyLevel>,
    /// Push through a push app server (XEP-0357).
    push: push::PushSession,
    /// When this session started, in milliseconds since the Unix epoch.
    started_ms: i64,
    counter: u64,
    /// The session an earlier run left to the server, until the stream
    /// resumes it or a new one replaces it.
    saved_session: Option<hibernate::SavedSession>,
    /// Pictures of contacts, rooms and the user.
    avatars: avatar::AvatarSession,
    notifications: NotificationQueue,
    mds: mds::MdsSession,
    contact_notify: contact_notify::ContactNotifySession,
    catch_up: CatchUp,
    moderation: moderation::ModerationSession,
    threads: threads::ThreadSession,
    /// Searches of the archive.
    search: search::SearchSession,
    stickers: stickers::StickerSession,
    /// The people the user blocked (XEP-0191).
    blocking: blocking::BlockSession,
    /// Changes to the account and its picture.
    account: account::AccountSession,
    /// The public rooms the user is browsing.
    directory: directory::DirectorySession,
    calls: calls::CallSession,
}

impl Session {
    fn start(ctx: BackendContext) -> Result<Self> {
        let (user, server, password) = match &ctx.mode {
            StartMode::Login(request) => (
                request.user.trim().to_owned(),
                request.server.trim().to_owned(),
                request.password.clone(),
            ),
            StartMode::QrLogin(_) => anyhow::bail!("QR sign-in is only available for Matrix"),
            StartMode::Restore => {
                let account = ctx
                    .storage
                    .load_accounts()
                    .into_iter()
                    .find(|a| a.id == ctx.account)
                    .ok_or_else(|| anyhow!("account not found"))?;
                let password = ctx
                    .storage
                    .secret(&ctx.account, secret_keys::XMPP_PASSWORD)
                    .ok_or_else(|| anyhow!("no stored password; sign in again"))?;
                (account.user_id, account.server, password)
            }
        };
        let own = BareJid::new(&user).context("enter a JID like you@example.org")?;
        if own.node().is_none() {
            anyhow::bail!("enter a JID like you@example.org");
        }
        let saved_session = match ctx.mode {
            StartMode::Restore => hibernate::take_saved(&ctx.storage, &ctx.account),
            StartMode::Login(_) | StartMode::QrLogin(_) => None,
        };
        let resource = hibernate::resource(&ctx.account);
        let saved_stream = saved_session.as_ref().map(|s| s.stream.clone());
        let catch_up = CatchUp::load(&ctx.storage, &ctx.account);
        let calls = calls::CallSession::load(&ctx.storage, &ctx.account);
        let (client, attempts) = connect(
            &own,
            &resource,
            &server,
            &password,
            sasl2(&ctx, &catch_up),
            saved_stream,
        )?;
        let (internal_tx, internal) = mpsc::unbounded_channel();
        ctx.events.send(BackendEvent::Status("Connecting…".into()));
        let notifications = NotificationQueue::start(ctx.events.clone());
        Ok(Self {
            ctx,
            client,
            own,
            server,
            password,
            ever_online: false,
            online: false,
            attempts: stream::Attempts::new(attempts),
            roster: BTreeMap::new(),
            latest: HashMap::new(),
            answers: Default::default(),
            rooms: HashMap::new(),
            open: HashSet::new(),
            archive: Default::default(),
            pending: HashMap::new(),
            asked: HashMap::new(),
            timelines: Timelines::default(),
            messages: Default::default(),
            read_offline: HashSet::new(),
            http: media::client(),
            uploads: Default::default(),
            waiting_media: Vec::new(),
            internal_tx,
            internal,
            contacts: Default::default(),
            nicks: Default::default(),
            people: people::PeopleSession::default(),
            own_presence: caelum_core::OwnPresence {
                presence: Availability::Online,
                status: None,
            },
            in_background: false,
            typing: Default::default(),
            unmarked: HashMap::new(),
            receipts: Default::default(),
            e2e: OmemoSession::default(),
            muc: MucSession::default(),
            notify_levels: HashMap::new(),
            push: push::PushSession::default(),
            started_ms: now_ms(),
            counter: 0,
            saved_session,
            avatars: avatar::AvatarSession::default(),
            notifications,
            mds: mds::MdsSession::default(),
            contact_notify: Default::default(),
            catch_up,
            moderation: moderation::ModerationSession::default(),
            directory: directory::DirectorySession::default(),
            threads: threads::ThreadSession::new(),
            search: search::SearchSession::default(),
            stickers: stickers::StickerSession::default(),
            blocking: blocking::BlockSession::default(),
            account: account::AccountSession::default(),
            calls,
        })
    }

    async fn run(mut self) {
        self.load_notify_levels();
        self.load_unsaved_levels();
        self.load_own_presence();
        self.load_receipts();
        self.load_answers();
        self.load_rooms();
        self.load_avatars();
        self.load_vcard_photo();
        self.load_nicknames();
        self.load_pack_order();
        self.load_follows();
        if matches!(self.ctx.mode, StartMode::Restore) {
            self.open_omemo_early();
            self.load_chats();
        }
        let mut tick = caelum_core::rt::time::interval(Duration::from_secs(5));
        let mut look = caelum_core::rt::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    self.expire_typing();
                    if let Err(e) = self.pump_queue().await {
                        log::warn!("xmpp: {e:#}");
                    }
                    if let Err(e) = self.calls_on_time().await {
                        log::warn!("xmpp: {e:#}");
                    }
                    self.save_omemo_history();
                    self.save_messages();
                    self.save_seen();
                }
                _ = look.tick(), if self.calls.are_any() => self.follow_network(),
                event = self.client.next() => {
                    let Some(event) = event else { break };
                    match self.handle_event(event).await {
                        Ok(true) => {}
                        Ok(false) => return,
                        Err(e) => log::warn!("xmpp: {e:#}"),
                    }
                    // The server closed the account: nothing is left to sign in to.
                    if self.account.removed {
                        self.logout().await;
                        return;
                    }
                }
                Some(internal) = self.internal.recv() => {
                    if let Err(e) = self.on_internal(internal).await {
                        self.ctx.events.error(format!("{e:#}"));
                    }
                }
                Some(attempt) = self.attempts.arriving.recv() => {
                    if !self.on_attempt(attempt) {
                        return;
                    }
                }
                command = self.ctx.commands.recv() => {
                    let Ok(command) = command else { break };
                    match command {
                        BackendCommand::Logout => {
                            self.finish_calls().await;
                            self.logout().await;
                            return;
                        }
                        BackendCommand::Shutdown => break,
                        other => {
                            let asks = other.asks_for_conversation();
                            if let Err(e) = self.handle(other).await {
                                let why = format!("{e:#}");
                                match asks {
                                    true => self.ctx.events.send(RoomEvent::NotReady(why)),
                                    false => self.ctx.events.error(why),
                                };
                            }
                        }
                    }
                }
            }
        }
        self.finish_calls().await;
        self.save_omemo_history();
        self.save_messages();
        self.save_seen();
        if self.should_hibernate() {
            // Pushes wake the app for what arrives; the next run resumes.
            self.save_session();
            self.client.hibernate().await;
        } else {
            self.forget_session();
            self.client.send_end().await;
        }
    }

    async fn on_message(&mut self, message: XmppMessage) -> Result<()> {
        if message.type_ == MessageType::Error {
            if !self.on_call_message_error(&message).await? {
                self.on_message_error(&message);
            }
            return Ok(());
        }
        if self.on_avatar_event(&message)
            || self.on_nickname_event(&message)
            || self.on_mds_event(&message)
            || self.on_contact_notify_event(&message)
            || self.on_bookmarks_event(&message).await?
            || self.on_pep_event(&message).await?
        {
            return Ok(());
        }
        if self.on_invitation(&message).await? {
            // Or catching up brings it back after it was answered.
            self.catch_up.came(&message, &self.own);
            return Ok(());
        }
        if self.on_ask_to_write(&message) || self.on_room_notice(&message).await? {
            return Ok(());
        }
        let unwrapped = parse::unwrap(message, &self.own);
        if let Envelope::Archive {
            query_id: Some(query_id),
            ..
        } = &unwrapped.envelope
            && self.search.is_search(query_id)
        {
            self.on_search_result(unwrapped);
            return Ok(());
        }
        if let Envelope::Archive {
            query_id: Some(query_id),
            result_id,
            archive,
        } = &unwrapped.envelope
            && self.catch_up.is_query(query_id)
        {
            if *archive == self.own {
                self.catch_up.found(result_id.clone(), unwrapped);
            }
            return Ok(());
        }
        if !matches!(unwrapped.envelope, Envelope::Archive { .. }) {
            self.catch_up.came(&unwrapped.message, &self.own);
        }
        self.on_unwrapped(unwrapped, None).await
    }

    /// Handles a message freed of its wrapper. `missed` for one that came
    /// while there was no session (see `catch_up`), and whether it is still
    /// unread.
    async fn on_unwrapped(&mut self, mut unwrapped: Unwrapped, missed: Option<bool>) -> Result<()> {
        let mut archive_query = None;
        if let Envelope::Archive {
            query_id, archive, ..
        } = &unwrapped.envelope
            && missed.is_none()
        {
            // Only accept results for queries we made, from the archive we asked.
            let Some(query) = query_id.as_ref().and_then(|q| self.archive.queries.get(q)) else {
                return Ok(());
            };
            if &query.archive != archive {
                return Ok(());
            }
            archive_query = Some(query.conversation.clone());
        }
        if calls::is_about_call(&unwrapped.message.payloads) {
            if archive_query.is_none() {
                self.on_call_message(&unwrapped).await?;
            }
            self.keep_call(unwrapped, archive_query.as_ref(), missed);
            return Ok(());
        }
        let live =
            missed.unwrap_or(unwrapped.envelope != Envelope::CarbonSent && archive_query.is_none());
        let archived = archive_query.is_some() || missed.is_some();
        let sender = self.real_sender(&unwrapped.message, archived);
        let incoming = self
            .decrypt_incoming(&mut unwrapped.message, sender.as_ref())
            .await;
        if incoming == Incoming::KeysOnly {
            return Ok(());
        }
        // OMEMO 2 puts the body inside the envelope. Evaluate markable
        // messages after decryption, once the actual body is available.
        match unwrapped.envelope {
            Envelope::Live => self.on_signals(&unwrapped.message, true).await?,
            Envelope::CarbonReceived => self.on_signals(&unwrapped.message, false).await?,
            Envelope::Archive { .. } if missed.is_some() => {
                self.on_signals(&unwrapped.message, live).await?
            }
            Envelope::CarbonSent | Envelope::Archive { .. } => {}
        }
        if archive_query.as_ref().is_none_or(|asked| {
            unwrapped.message.from.as_ref().map(Jid::to_bare).as_ref() == Some(asked)
        }) {
            self.on_room_marker(&unwrapped);
        }
        let parsed = {
            let rooms = &self.rooms;
            let roster = &self.roster;
            let room_nick = |jid: &BareJid| rooms.get(jid).map(|r| r.nick.clone());
            let contact_name = |jid: &BareJid| roster.get(jid).map(|c| c.name.clone());
            let cx = ParseContext {
                own: &self.own,
                room_nick: &room_nick,
                contact_name: &contact_name,
            };
            parse::parse(unwrapped, &cx)
        };
        let Some(mut parsed) = parsed else {
            return Ok(());
        };
        match incoming {
            Incoming::Decrypted => parsed.message.encrypted = true,
            Incoming::Failed => {
                parsed.message.encrypted = true;
                parsed.message.kind = caelum_core::MessageKind::Undecryptable;
            }
            Incoming::Plain | Incoming::KeysOnly => {}
        }
        if let Some(expected) = &archive_query
            && *expected != parsed.conversation
        {
            return Ok(());
        }
        self.load_messages(&parsed.conversation);
        if archive_query.is_some()
            && let Some(history) = self.archive.history.get_mut(&parsed.conversation)
        {
            let at = parsed.message.timestamp_ms;
            history.reached = Some(history.reached.map_or(at, |reached| reached.min(at)));
        }
        // Anyone may write an occupant id: only rooms that set it replace
        // what the sender wrote (XEP-0421 §4).
        if !self
            .rooms
            .get(&parsed.conversation)
            .is_some_and(|r| r.occupant_ids)
        {
            parsed.occupant_id = None;
        }
        // The user's own from before a nickname change too, but not those of
        // someone who had their nickname earlier.
        if let Some(id) = &parsed.occupant_id
            && let Some(own) = self
                .rooms
                .get(&parsed.conversation)
                .and_then(|r| r.own_occupant_id.as_ref())
        {
            parsed.message.own = id == own;
        }
        if parsed.message.sender_avatar.is_none() {
            parsed.message.sender_avatar = sender.as_ref().and_then(|j| self.avatar_of(j));
        }
        self.pending.remove(&parsed.message.id);
        self.asked.remove(&parsed.message.id);
        parsed.message.mentions_user =
            parsed.action == Action::New && !parsed.message.own && self.mentions_user(&parsed);
        if archive_query.is_none() && parsed.action == Action::New {
            let seen = self
                .timelines
                .get(&parsed.conversation, &parsed.message.id)
                .is_some();
            if !seen {
                let mention = live && parsed.message.mentions_user;
                let newer = missed
                    .and_then(|_| self.roster.get_mut(&parsed.conversation))
                    .filter(|c| c.last_activity_ms > Some(parsed.message.timestamp_ms));
                if let Some(contact) = newer {
                    // Something came since, which the preview keeps to.
                    if live && !parsed.message.own && !self.open.contains(&parsed.conversation) {
                        contact.unread += 1;
                        self.ctx
                            .events
                            .send(RoomEvent::ConversationUpserted(contact.clone()));
                    }
                } else {
                    self.touch_conversation(
                        &parsed.conversation,
                        parsed.group,
                        &parsed.message,
                        live,
                        mention,
                    );
                }
                if live {
                    self.count_in_thread(&parsed);
                    self.notify_message(
                        &parsed.conversation,
                        parsed.group,
                        &parsed.message,
                        parsed.thread.as_deref(),
                        mention,
                    )
                    .await?;
                }
            }
        }
        let conversation = parsed.conversation.clone();
        self.apply(parsed);
        self.tell_unread_threads(&conversation);
        Ok(())
    }

    /// Whether a group chat message mentions the user: by saying so, by
    /// answering a message of theirs, or, when it does not say whom it
    /// mentions, by having their nickname in its text.
    fn mentions_user(&self, parsed: &Parsed) -> bool {
        let Some(room) = self
            .rooms
            .get(&parsed.conversation)
            .filter(|_| parsed.group)
        else {
            return false;
        };
        let answers = parsed.reply.as_ref().is_some_and(|reply| {
            self.timelines
                .get(&parsed.conversation, &reply.id)
                .is_some_and(|m| m.own)
        });
        if answers {
            return true;
        }
        if parsed.mentions.is_empty() {
            return caelum_core::mentions(&parsed.message.body, &room.nick);
        }
        mention::Mentioned {
            own: &self.own,
            room: &parsed.conversation,
            nick: &room.nick,
            occupant_id: room
                .own_occupant_id
                .as_deref()
                .filter(|_| room.occupant_ids),
            by_all: room.may_call_everyone(room.power_of(&parsed.message.sender_name)),
            active: !self.in_background,
        }
        .is_among(&parsed.mentions)
    }

    /// Records a message or an action on one, and shows what changed.
    fn apply(&mut self, mut parsed: Parsed) {
        if parsed.message.sender_avatar.is_none() {
            parsed.message.sender_avatar = self.sender_avatar(&parsed);
        }
        let conversation = parsed.conversation.clone();
        let group = parsed.group;
        self.load_messages(&conversation);
        self.index_change(&parsed);
        let messages = self.timelines.apply(parsed);
        self.index_messages(&conversation, &messages);
        self.fetch_waiting_media();
        for message in &messages {
            let deleted = message.kind == caelum_core::MessageKind::Redacted;
            if deleted && message.own {
                self.uploads.files.remove(&message.id);
            }
            let call = matches!(message.kind, caelum_core::MessageKind::Call(_));
            if (deleted || message.edited || call)
                && self.latest.get(&conversation) == Some(&message.id)
            {
                self.touch_conversation(&conversation, group, message, false, false);
            }
        }
        self.show_messages(&conversation, messages);
    }

    /// The picture of who sent a message: ours, a contact's, or a room
    /// occupant's when the room tells us their real address.
    fn sender_avatar(&self, parsed: &Parsed) -> Option<String> {
        if parsed.message.own {
            return self.avatar_of(&self.own);
        }
        let sender = if parsed.group {
            let nick = parsed.message.sender_id.rsplit_once('/')?.1;
            self.occupant_jid(&parsed.conversation, nick)?
        } else {
            BareJid::new(&parsed.message.sender_id).ok()?
        };
        self.avatar_of(&sender)
    }

    /// Our sender id in a conversation: our occupant JID in a room, our
    /// bare JID elsewhere.
    fn own_sender(&self, conversation: &BareJid) -> String {
        match self.rooms.get(conversation) {
            Some(room) => format!("{conversation}/{}", room.nick),
            None => self.own.to_string(),
        }
    }

    /// Applies one of our own actions locally, as the server will not echo
    /// it outside rooms.
    fn apply_own(&mut self, conversation: &BareJid, action: Action, text: Option<Text>) {
        let own_sender = self.own_sender(conversation);
        let mut message = Message::text(self.next_id("local"), own_sender, "", now_ms());
        message.own = true;
        if let Some(text) = text {
            // A correction keeps the command of an action, for the message
            // it changes to tell.
            message.body = match text.kind {
                MessageKind::Emote => format!("/me {}", text.body),
                _ => text.body,
            };
            message.formatted = text.formatted;
        }
        let room = self.rooms.get(conversation);
        self.apply(Parsed {
            occupant_id: room
                .filter(|room| room.occupant_ids)
                .and_then(|room| room.own_occupant_id.clone()),
            ..Parsed::own(conversation.clone(), room.is_some(), message, action)
        });
    }

    /// A message of ours that an edit or deletion may change.
    fn own_message(&self, conversation: &BareJid, id: &str) -> Result<Message> {
        let message = self
            .timelines
            .get(conversation, id)
            .ok_or_else(|| anyhow!("that message is no longer loaded"))?;
        // Own messages from before a nickname change are still the user's.
        if !message.own {
            anyhow::bail!("only your own messages can be changed");
        }
        Ok(message.clone())
    }

    /// The id other clients know a message by, for reactions, replies and
    /// retractions.
    fn reference(&self, conversation: &BareJid, id: &str) -> Result<String> {
        let group = self.rooms.contains_key(conversation);
        self.timelines
            .reference(conversation, id, group)
            .ok_or_else(|| {
                if group {
                    anyhow!("the room has not confirmed that message yet; try again in a moment")
                } else {
                    anyhow!("that message is no longer loaded")
                }
            })
    }

    /// Where a one-to-one conversation's messages go: the contact, or the
    /// room's occupant of a private chat.
    fn address(&self, conversation: &BareJid) -> Jid {
        match pm::occupant(conversation) {
            Some(occupant) => Jid::from(occupant),
            None => Jid::from(conversation.clone()),
        }
    }

    /// A message stanza to a conversation with a fresh id and origin-id.
    fn stanza_to(&mut self, to: &BareJid) -> (String, XmppMessage) {
        let id = self.next_id("msg");
        let stanza = self.stanza_with_id(to, &id);
        (id, stanza)
    }

    /// A message stanza to a conversation with `id` as id and origin-id.
    fn stanza_with_id(&self, to: &BareJid, id: &str) -> XmppMessage {
        let mut stanza = if self.rooms.contains_key(to) {
            XmppMessage::groupchat(Some(Jid::from(to.clone())))
        } else {
            XmppMessage::chat(Some(self.address(to)))
        };
        if pm::occupant(to).is_some() {
            stanza.payloads.push(pm::marker());
        }
        stanza.id = Some(MessageId(id.to_owned()));
        stanza.payloads.push(OriginId { id: id.to_owned() }.into());
        stanza
    }

    async fn toggle_reaction(&mut self, to: BareJid, id: String, key: String) -> Result<()> {
        let target = self.reference(&to, &id)?;
        let mut keys = self.timelines.own_reactions(&to, &id);
        match keys.iter().position(|k| *k == key) {
            Some(i) => {
                keys.remove(i);
            }
            None => keys.push(key),
        }
        let (_, mut stanza) = self.stanza_to(&to);
        stanza.payloads.push(
            Reactions {
                id: target.clone(),
                reactions: keys
                    .iter()
                    .map(|k| XmppReaction { emoji: k.clone() })
                    .collect(),
            }
            .into(),
        );
        stanza.payloads.push(hint("store"));
        self.send(stanza.into()).await?;
        self.apply_own(&to, Action::Reactions { target, keys }, None);
        Ok(())
    }

    async fn edit_message(&mut self, to: BareJid, id: String, body: String) -> Result<()> {
        self.require_sendable(&to)?;
        let original = self.own_message(&to, &id)?;
        if original.kind == caelum_core::MessageKind::Redacted {
            anyhow::bail!("that message was deleted");
        }
        let target = self
            .timelines
            .correction_reference(&to, &id)
            .ok_or_else(|| anyhow!("that message is no longer loaded"))?;
        let (id, mut stanza) = self.stanza_to(&to);
        stanza.payloads.push(
            Replace {
                id: MessageId(target.clone()),
            }
            .into(),
        );
        let Written {
            wire,
            spoiler,
            shown,
        } = Written::new(body);
        stanza.payloads.extend(spoiler);
        if self.encryption_enabled(&to) {
            self.apply_own(&to, Action::Correction { target }, Some(shown));
            return self
                .queue_encrypted(QueuedSend {
                    to,
                    id,
                    stanza,
                    body: wire,
                    deadline: Self::key_deadline(),
                    then: None,
                })
                .await;
        }
        stanza.bodies.insert(Lang(String::new()), wire);
        self.send(stanza.into()).await?;
        self.apply_own(&to, Action::Correction { target }, Some(shown));
        Ok(())
    }

    async fn delete_message(
        &mut self,
        to: BareJid,
        id: String,
        reason: Option<String>,
    ) -> Result<()> {
        let theirs = self.timelines.get(&to, &id).is_some_and(|m| !m.own);
        if theirs && self.rooms.contains_key(&to) {
            return self.moderate_message(to, &id, reason).await;
        }
        self.own_message(&to, &id)?;
        let target = self.reference(&to, &id)?;
        let group = self.rooms.contains_key(&to);
        self.send_retraction(&to, &target).await?;
        for link in self.timelines.link_references(&to, &id, group) {
            self.send_retraction(&to, &link).await?;
        }
        self.apply_own(&to, Action::Retraction { target }, None);
        Ok(())
    }

    async fn send_retraction(&mut self, to: &BareJid, target: &str) -> Result<()> {
        let (_, mut stanza) = self.stanza_to(to);
        stanza
            .bodies
            .insert(Lang(String::new()), RETRACT_FALLBACK.to_owned());
        stanza.payloads.push(
            Element::builder("retract", NS_RETRACT)
                .attr(xml_ncname!("id").into(), target)
                .build(),
        );
        stanza.payloads.push(
            Element::builder("fallback", NS_FALLBACK)
                .attr(xml_ncname!("for").into(), NS_RETRACT)
                .build(),
        );
        stanza.payloads.push(hint("store"));
        self.send(stanza.into()).await
    }

    /// Handles chat states, receipts and markers of a received message.
    /// `direct` is false for a carbon of a message another of our clients
    /// received: that client answers the receipt request.
    async fn on_signals(&mut self, message: &XmppMessage, direct: bool) -> Result<()> {
        let signals = parse::signals(message);
        let Some(from) = message.from.clone() else {
            return Ok(());
        };
        // A private message's signals belong to its own conversation.
        let private = from
            .try_as_full()
            .ok()
            .filter(|o| {
                message.type_ != MessageType::Groupchat && self.rooms.contains_key(&o.to_bare())
            })
            .and_then(pm::key);
        let peer = private.clone().unwrap_or_else(|| from.to_bare());
        let has_body = !message.bodies.is_empty();
        let typing = match signals.chat_state {
            Some(state) => Some(state == ChatState::Composing),
            // A message ends composing even without a chat state.
            None => has_body.then_some(false),
        };
        match message.type_ {
            MessageType::Groupchat => {
                let Some(room) = self.rooms.get(&peer) else {
                    return Ok(());
                };
                let Some(nick) = from.resource().map(|r| r.to_string()) else {
                    return Ok(());
                };
                if nick != room.nick
                    && let Some(typing) = typing
                {
                    self.set_typing(&peer, nick.clone(), typing);
                }
                if signals.markable && has_body && nick != self.rooms[&peer].nick {
                    self.expect_marker(message, &peer);
                }
            }
            MessageType::Chat | MessageType::Normal => {
                if peer == self.own || self.rooms.contains_key(&peer) {
                    return Ok(());
                }
                if let Some(typing) = typing {
                    let name = match &private {
                        Some(_) => from.resource().map(|r| r.to_string()).unwrap_or_default(),
                        None => self.contact_name(&peer),
                    };
                    self.set_typing(&peer, name, typing);
                }
                let conversation = ConversationId(peer.to_string());
                if signals.received.is_some() || signals.displayed.is_some() {
                    self.load_messages(&peer);
                }
                if let Some(id) = signals.received {
                    self.timelines.receipt(&peer, &id, MessageState::Delivered);
                    self.ctx.events.send(TimelineEvent::Receipt {
                        conversation: conversation.clone(),
                        message_id: id,
                        state: MessageState::Delivered,
                    });
                }
                if let Some(id) = signals.displayed {
                    self.timelines.receipt(&peer, &id, MessageState::Read);
                    self.ctx.events.send(TimelineEvent::Receipt {
                        conversation,
                        message_id: id,
                        state: MessageState::Read,
                    });
                }
                let Some(id) = message.id.as_ref().filter(|_| has_body) else {
                    return Ok(());
                };
                if signals.markable {
                    self.unmarked.insert(peer.clone(), id.0.clone());
                }
                if direct
                    && signals.wants_receipt
                    && self.receipts.delivered
                    && self.shares_presence(&peer)
                {
                    let receipt = XmppMessage::chat(Some(from))
                        .with_payload(receipts::Received { id: id.0.clone() });
                    self.send(receipt.into()).await?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn on_message_error(&mut self, message: &XmppMessage) {
        let Some(id) = message.id.as_ref().map(|i| i.0.clone()) else {
            return;
        };
        if let Some(conversation) = self.pending.remove(&id) {
            let error = message.payloads.iter().find(|p| p.name() == "error");
            let error = error.and_then(|e| StanzaError::try_from(e.clone()).ok());
            let reason = error.map(|e| reason(&e));
            self.show_failed(&conversation, &id, reason);
        }
    }

    /// Updates the conversation preview, creating it for unknown senders.
    /// `mention` says whether a live message mentions the user.
    fn touch_conversation(
        &mut self,
        jid: &BareJid,
        group: bool,
        message: &Message,
        live: bool,
        mention: bool,
    ) {
        self.latest.insert(jid.clone(), message.id.clone());
        let open = self.open.contains(jid);
        let action = message.kind == caelum_core::MessageKind::Emote;
        let conversation = if group {
            let preview = match action {
                true => format!("{} {}", message.sender_name, message.open_text()),
                false => format!("{}: {}", message.sender_name, message.preview()),
            };
            if let Some(room) = self.rooms.get_mut(jid) {
                room.preview = Some((preview, message.timestamp_ms));
                if live && !message.own && !open {
                    room.unread = room.unread.saturating_add(1);
                    if mention {
                        room.mentions = room.mentions.saturating_add(1);
                    }
                }
            }
            self.room_conversation(jid)
        } else {
            let encrypted = self.encryption_enabled(jid);
            let fresh = self.direct_conversation(jid, &self.name_of(jid));
            let entry = self.roster.entry(jid.clone()).or_insert(fresh);
            entry.encrypted = encrypted;
            entry.last_message = Some(match action {
                true => format!("{} {}", message.sender_name, message.open_text()),
                false => message.preview(),
            });
            if live && !message.own && !open {
                entry.unread += 1;
            }
            entry.last_activity_ms = Some(message.timestamp_ms);
            entry.clone()
        };
        let mut conversation = conversation;
        conversation.last_activity_ms = Some(message.timestamp_ms);
        self.ctx
            .events
            .send(RoomEvent::ConversationUpserted(conversation));
    }

    async fn on_iq(&mut self, iq: Iq) -> Result<()> {
        match iq {
            Iq::Result {
                id, payload, from, ..
            } => {
                if let Some(kind) = self.e2e.iqs.remove(&id) {
                    self.on_omemo_iq(kind, Ok(payload)).await?;
                } else if let Some(kind) = self.avatars.iqs.remove(&id) {
                    self.on_avatar_iq(kind, Ok(payload));
                } else if let Some(kind) = self.mds.iqs.remove(&id) {
                    self.on_mds_iq(kind, Ok(payload));
                } else if let Some(kind) = self.contact_notify.iqs.remove(&id) {
                    self.on_contact_notify_iq(kind, Ok(payload)).await?;
                    self.catch_up().await?;
                } else if self.catch_up.is_query(&id) {
                    self.on_missed(Ok(payload)).await?;
                } else if let Some(kind) = self.moderation.iqs.remove(&id) {
                    self.on_moderation_iq(kind, Ok(payload)).await?;
                } else if let Some(kind) = self.directory.iqs.remove(&id) {
                    self.on_directory_iq(kind, Ok(payload)).await?;
                } else if let Some(kind) = self.people.iqs.remove(&id) {
                    self.on_people_iq(kind, Ok(payload)).await?;
                } else if let Some(kind) = self.search.iqs.remove(&id) {
                    self.on_search_iq(kind, Ok(payload)).await?;
                } else if let Some(kind) = self.stickers.iqs.remove(&id) {
                    let result = self.on_sticker_iq(kind, Ok(payload)).await;
                    self.show_failure(result);
                } else if let Some(file) = self.stickers.slots.remove(&id) {
                    self.on_sticker_slot(file, Ok(payload));
                } else if let Some(kind) = self.muc.iqs.remove(&id) {
                    self.on_muc_iq(kind, Ok(payload)).await?;
                    self.flush_answers().await;
                } else if let Some(kind) = self.push.iqs.remove(&id) {
                    self.on_push_iq(kind, Ok(payload)).await?;
                } else if let Some(kind) = self.blocking.iqs.remove(&id) {
                    self.on_block_iq(kind, Ok(payload));
                } else if let Some(kind) = self.account.iqs.remove(&id) {
                    self.on_account_iq(kind, Ok(payload)).await?;
                } else if let Some(kind) = self.calls.iqs.remove(&id) {
                    self.on_call_iq(kind, Ok(payload)).await?;
                } else if id == "roster" {
                    if let Some(payload) = payload {
                        self.set_roster(Roster::try_from(payload)?, true);
                    }
                    self.answers.roster_ready = true;
                    self.flush_answers().await;
                    self.hear_waiting_calls().await?;
                } else if id == UPLOAD_ITEMS {
                    self.uploads.awaiting_items = false;
                    if let Some(items) = payload.and_then(|p| DiscoItemsResult::try_from(p).ok()) {
                        for item in items.items {
                            self.probe_upload(item.jid).await?;
                        }
                    }
                } else if self.uploads.probes.remove(&id) {
                    if let (Some(info), Some(from)) = (
                        payload.and_then(|p| DiscoInfoResult::try_from(p).ok()),
                        from,
                    ) {
                        self.found_service(from, info);
                    }
                } else if let Some(upload) = self.uploads.slots.remove(&id) {
                    self.on_slot(upload, payload);
                } else if let Some(query_id) = self.archive.iqs.remove(&id) {
                    self.on_mam_fin(&query_id, payload, from).await?;
                }
            }
            Iq::Error { id, error, .. } => {
                self.uploads.probes.remove(&id);
                if id == UPLOAD_ITEMS {
                    self.uploads.awaiting_items = false;
                }
                if let Some(kind) = self.e2e.iqs.remove(&id) {
                    self.on_omemo_iq(kind, Err(error)).await?;
                } else if let Some(kind) = self.avatars.iqs.remove(&id) {
                    self.on_avatar_iq(kind, Err(error));
                } else if let Some(kind) = self.mds.iqs.remove(&id) {
                    self.on_mds_iq(kind, Err(error));
                } else if let Some(kind) = self.contact_notify.iqs.remove(&id) {
                    self.on_contact_notify_iq(kind, Err(error)).await?;
                    self.catch_up().await?;
                } else if self.catch_up.is_query(&id) {
                    self.on_missed(Err(error)).await?;
                } else if let Some(kind) = self.moderation.iqs.remove(&id) {
                    self.on_moderation_iq(kind, Err(error)).await?;
                } else if let Some(kind) = self.directory.iqs.remove(&id) {
                    self.on_directory_iq(kind, Err(error)).await?;
                } else if let Some(kind) = self.people.iqs.remove(&id) {
                    self.on_people_iq(kind, Err(error)).await?;
                } else if let Some(kind) = self.search.iqs.remove(&id) {
                    self.on_search_iq(kind, Err(error)).await?;
                } else if let Some(kind) = self.stickers.iqs.remove(&id) {
                    let result = self.on_sticker_iq(kind, Err(error)).await;
                    self.show_failure(result);
                } else if let Some(file) = self.stickers.slots.remove(&id) {
                    self.on_sticker_slot(file, Err(error));
                } else if let Some(kind) = self.muc.iqs.remove(&id) {
                    self.on_muc_iq(kind, Err(error)).await?;
                } else if id == "roster" {
                    // An unavailable roster grants no permission to send
                    // displayed markers. Replies still have a destination.
                    self.contacts.subscriptions.clear();
                    self.answers.roster_ready = true;
                    self.flush_answers().await;
                    self.hear_waiting_calls().await?;
                } else if let Some(kind) = self.calls.iqs.remove(&id) {
                    self.on_call_iq(kind, Err(error)).await?;
                } else if let Some(kind) = self.push.iqs.remove(&id) {
                    self.on_push_iq(kind, Err(error)).await?;
                } else if let Some(kind) = self.blocking.iqs.remove(&id) {
                    self.on_block_iq(kind, Err(error));
                } else if let Some(kind) = self.account.iqs.remove(&id) {
                    self.on_account_iq(kind, Err(error)).await?;
                } else if let Some(upload) = self.uploads.slots.remove(&id) {
                    let reason = reason(&error);
                    self.upload_failed(
                        &upload.conversation,
                        &upload.id,
                        &format!("The server refused to store {}: {reason}", upload.file.name),
                    );
                } else if let Some(query_id) = self.archive.iqs.remove(&id) {
                    // No archive (or no access): treat as the start of history.
                    if let Some(query) = self.archive.queries.remove(&query_id) {
                        log::info!("MAM query for {} failed: {error:?}", query.conversation);
                        let history = self
                            .archive
                            .history
                            .entry(query.conversation.clone())
                            .or_default();
                        history.complete = true;
                        history.in_flight = false;
                        self.archive_answered(&query.conversation).await?;
                    }
                } else if id == "carbons" {
                    log::info!("server refused carbons: {error:?}");
                }
            }
            Iq::Set {
                from, id, payload, ..
            } => {
                let from_server = from.as_ref().is_none_or(|f| f.to_bare() == self.own);
                if from_server && payload.is("query", ns::ROSTER) {
                    // Roster push (RFC 6121 §2.1.6).
                    self.set_roster(Roster::try_from(payload)?, false);
                    self.send(result_to(from, id)).await?;
                    self.ask_new_names().await?;
                } else if from_server && self.on_block_push(&payload) {
                    // Blocks made by any client of the account (XEP-0191 §3.3).
                    self.send(result_to(from, id)).await?;
                } else if payload.is("jingle", calls::NS_JINGLE)
                    && let Some(from) = from
                {
                    self.on_jingle(from, id, payload).await?;
                } else {
                    self.send(error_reply(from, id)).await?;
                }
            }
            Iq::Get {
                from, id, payload, ..
            } => {
                if payload.is("query", ns::DISCO_INFO) {
                    let query = DiscoInfoQuery::try_from(payload)?;
                    let mut reply = Iq::from_result(id, Some(disco_info(query.node)));
                    if let Some(to) = from {
                        reply = reply.with_to(to);
                    }
                    self.send(reply.into()).await?;
                } else if payload.is("ping", ns::PING) {
                    self.send(result_to(from, id)).await?;
                } else {
                    self.send(error_reply(from, id)).await?;
                }
            }
        }
        if !self.discovering() {
            self.create_waiting_rooms().await?;
            self.push_services_found().await;
            for (to, file) in std::mem::take(&mut self.uploads.waiting) {
                if let Err(e) = self.send_file(to, file).await {
                    self.ctx.events.error(format!("{e:#}"));
                }
            }
            self.next_pack_edit().await;
        }
        Ok(())
    }

    async fn on_internal(&mut self, internal: Internal) -> Result<()> {
        match internal {
            Internal::Forward { to, path, caption } => {
                self.send_file(to, Outgoing::new(path, caption)).await?
            }
            Internal::StickerUploaded(result) => self.on_sticker_uploaded(result).await,
            Internal::Uploaded {
                conversation,
                id,
                share,
                draft,
            } => self.send_uploaded(conversation, id, *share, draft).await?,
            Internal::UploadFailed {
                conversation,
                id,
                error,
            } => self.upload_failed(&conversation, &id, &error),
        }
        Ok(())
    }

    /// Sends a message that shows here already, with its body, encrypted or
    /// not, and tells what becomes of it. `then` goes right after it, if it
    /// goes: an id, a stanza and its body.
    async fn dispatch(
        &mut self,
        to: BareJid,
        id: String,
        mut stanza: XmppMessage,
        body: String,
        encrypted: bool,
        then: Option<(String, XmppMessage, String)>,
    ) -> Result<()> {
        if encrypted {
            let deadline = Self::key_deadline();
            let then = then.map(|(id, stanza, body)| {
                Box::new(QueuedSend {
                    to: to.clone(),
                    id,
                    stanza,
                    body,
                    deadline,
                    then: None,
                })
            });
            return self
                .queue_encrypted(QueuedSend {
                    to,
                    id,
                    stanza,
                    body,
                    deadline,
                    then,
                })
                .await;
        }
        stanza.bodies.insert(Lang(String::new()), body);
        if self.send(stanza.into()).await.is_err() {
            self.show_state(&to, &id, MessageState::Failed);
            return Ok(());
        }
        self.pending.insert(id.clone(), to.clone());
        // Group messages stay "sending" until the room reflects them.
        if !self.rooms.contains_key(&to) {
            self.show_state(&to, &id, MessageState::Sent);
        }
        if let Some((_, mut second, link)) = then {
            second.bodies.insert(Lang(String::new()), link);
            self.send(second.into()).await?;
        }
        Ok(())
    }

    /// Tells the user what went wrong with something they asked for.
    fn show_failure(&self, result: Result<()>) {
        if let Err(e) = result {
            self.ctx.events.error(format!("{e:#}"));
        }
    }

    /// An own message did not go out, and why, where that is known.
    fn show_failed(&mut self, conversation: &BareJid, id: &str, reason: Option<String>) {
        self.timelines.set_failure(conversation, id, reason);
        self.show_state(conversation, id, MessageState::Failed);
    }

    /// Tries again to send an own message that failed. It goes as it was
    /// written, encrypted if the chat is now, and after what came since.
    async fn send_again(&mut self, to: BareJid, id: String) -> Result<()> {
        self.load_messages(&to);
        let message = self.timelines.get(&to, &id);
        let failed = message.filter(|m| m.own && m.state == MessageState::Failed);
        let Some(message) = failed else {
            return Ok(());
        };
        let asked = match self.asked.remove(&id) {
            Some(asked) => asked,
            // It is from an earlier run, which did not keep whom it mentions.
            None => {
                let of_file = message.attachment.is_some();
                let text = Wrote {
                    body: typed(message),
                    reply_to: self.timelines.answered(&to, &id),
                    thread: self
                        .timelines
                        .thread_of(&to, &id)
                        .is_some()
                        .then(|| id.clone()),
                    mentions: Vec::new(),
                };
                anyhow::ensure!(
                    !of_file,
                    "The file is no longer at hand. Delete the message and attach it again."
                );
                Asked::Text(text)
            }
        };
        let result = match &asked {
            Asked::Text(text) => self.say(&to, id.clone(), text.clone(), true).await,
            Asked::File(file) => {
                let file = Outgoing {
                    again: Some(id.clone()),
                    ..file.clone()
                };
                self.send_file(to, file).await
            }
        };
        // For the next try.
        self.asked.entry(id).or_insert(asked);
        result
    }

    fn show_state(&mut self, conversation: &BareJid, id: &str, state: MessageState) {
        if let Some(message) = self.timelines.set_state(conversation, id, state) {
            self.index_messages(conversation, std::slice::from_ref(&message));
            self.show_messages(conversation, vec![message]);
        }
    }

    fn publish_conversations(&self) {
        let mut list: Vec<Conversation> = self.roster.values().cloned().collect();
        list.extend(self.room_conversations());
        self.ctx.events.send(RoomEvent::ConversationsReset(list));
    }

    /// Marks the conversation read, here and, through a displayed marker,
    /// for the contact's clients.
    async fn mark_read(&mut self, jid: BareJid) -> Result<()> {
        if let Some(room) = self.rooms.get_mut(&jid) {
            room.unread = 0;
            room.mentions = 0;
            self.update_room(&jid);
        }
        if let Some(c) = self.roster.get_mut(&jid) {
            c.unread = 0;
            self.ctx
                .events
                .send(RoomEvent::ConversationUpserted(c.clone()));
        }
        if !self.online {
            self.read_offline.insert(jid);
            return Ok(());
        }
        if self.rooms.contains_key(&jid) {
            self.mark_room_read(&jid).await?;
        } else if self.receipts.read
            && let Some(id) = self.unmarked.get(&jid).cloned()
            && self.shares_presence(&jid)
        {
            // To the bare JID, so every client of the contact sees it.
            let marker = XmppMessage::chat(Some(Jid::from(jid.clone())))
                .with_payloads(vec![Displayed { id: MessageId(id) }.into(), hint("store")]);
            self.send(marker.into()).await?;
        }
        // Those of an open conversation stay marked while the user is there.
        if !self.open.contains(&jid) {
            self.threads_read(&jid);
        }
        self.unmarked.remove(&jid);
        self.forget_answer(&jid);
        self.publish_displayed(&jid).await
    }

    /// The stanza of a text the user wrote, or for an empty one of a file
    /// without a caption; the text as it shows here; and what it answers.
    fn compose(
        &self,
        to: &BareJid,
        id: &str,
        text: String,
        reply_to: Option<String>,
        thread: Option<String>,
        mentions: &[Member],
    ) -> Result<(Draft, Text, Option<ReplyRef>)> {
        let mut stanza = self.stanza_with_id(to, id);
        let Written {
            wire,
            spoiler,
            shown,
        } = Written::new(text);
        let mut body = wire;
        let in_thread = thread.map(|root| self.in_thread(to, &root)).transpose()?;
        let answers = in_thread.as_ref().and_then(|t| t.answers.clone());
        stanza.thread = in_thread.map(|t| t.thread);
        // A place has to be its address only, and what it answers in a new
        // thread is right above it.
        let quotes = !body.is_empty() && caelum_core::Location::from_uri(&body).is_none();
        // The length of the quote in front, in characters.
        let mut quote_length = 0;
        // A reply names its original and quotes it for clients without
        // XEP-0461, marking the quote as fallback (XEP-0428).
        let reply = match reply_to.or(answers) {
            Some(original) => {
                let (element, reply) = self.reply_to(to, &original)?;
                stanza.payloads.push(element);
                // The body of a file alone has to be its link only.
                if quotes {
                    let mut quote = quote_fallback(reply.quote.as_deref().unwrap_or_default());
                    xml::clean(&mut quote);
                    quote_length = quote.chars().count();
                    body.insert_str(0, &quote);
                    stanza.payloads.push(
                        Element::builder("fallback", NS_FALLBACK)
                            .attr(xml_ncname!("for").into(), NS_REPLY)
                            .append(
                                Element::builder("body", NS_FALLBACK)
                                    .attr(xml_ncname!("start").into(), "0")
                                    .attr(xml_ncname!("end").into(), quote_length.to_string())
                                    .build(),
                            )
                            .build(),
                    );
                }
                Some(reply)
            }
            None => None,
        };
        stanza.payloads.extend(spoiler);
        if let Some(room) = self.rooms.get(to) {
            stanza
                .payloads
                .extend(mention::elements(&body, quote_length, mentions, &room.ids));
        }
        Ok((Draft { stanza, body }, shown, reply))
    }

    async fn send_text(
        &mut self,
        to: BareJid,
        body: String,
        reply_to: Option<String>,
        thread: Option<String>,
        mentions: &[Member],
    ) -> Result<()> {
        let text = Wrote {
            body,
            reply_to,
            thread,
            mentions: mentions.to_vec(),
        };
        let id = self.next_id("msg");
        self.say(&to, id, text, false).await
    }

    /// Sends a text as the message `id`, which shows already if it is sent
    /// `again`.
    async fn say(&mut self, to: &BareJid, id: String, text: Wrote, again: bool) -> Result<()> {
        self.require_sendable(to)?;
        let to = to.clone();
        let group = self.rooms.contains_key(&to);
        let asked = Asked::Text(text.clone());
        let Wrote {
            body,
            reply_to,
            thread,
            mentions,
        } = text;
        let (draft, shown, reply) = self.compose(&to, &id, body, reply_to, thread, &mentions)?;
        let Draft {
            mut stanza,
            body: wire_body,
        } = draft;
        anyhow::ensure!(
            !wire_body.is_empty(),
            "That message has no text that can be sent."
        );
        let encrypted = self.encryption_enabled(&to);
        stanza.payloads.push(ChatState::Active.into());
        self.typing.sent.insert(to.clone(), ChatState::Active);
        if !group && self.receipts.delivered {
            stanza.payloads.push(receipts::Request.into());
        }
        if self.wants_markers(&to) {
            stanza.payloads.push(Markable.into());
        }

        let own_sender = self.own_sender(&to);
        let mut echo = Message::text(id.clone(), own_sender.as_str(), shown.body, now_ms());
        echo.kind = shown.kind;
        echo.formatted = shown.formatted;
        echo.own = true;
        echo.state = MessageState::Sending;
        echo.encrypted = encrypted;
        if group {
            echo.sender_name = self.rooms[&to].nick.clone();
        }
        self.asked.insert(id.clone(), asked);
        if again {
            self.timelines.renew(&to, &echo);
        }
        self.touch_conversation(&to, group, &echo, false, false);
        self.apply(Parsed {
            stanza_id: Some(id.clone()),
            reply,
            thread: stanza.thread.as_ref().map(|t| t.id.clone()),
            ..Parsed::own(to.clone(), group, echo, Action::New)
        });
        self.dispatch(to, id, stanza, wire_body, encrypted, None)
            .await
    }

    async fn logout(self) {
        // A closed account's stream is gone already, and a clean close
        // would wait for reconnections that cannot sign in.
        if !self.account.removed {
            self.client.send_end().await;
        }
        if let Err(e) = self.ctx.storage.remove_account(&self.ctx.account) {
            log::error!("removing account data: {e:#}");
        }
        self.ctx.events.send(BackendEvent::LoggedOut);
    }

    async fn send(&mut self, stanza: Stanza) -> Result<()> {
        // The user is not to wait for this to learn of a lost connection.
        let removing = self.account.removing();
        let dropped = |error: Option<&ReceivedStreamError>| {
            if removing {
                return;
            }
            self.attempts.drops_told += 1;
            self.online = false;
            if let Some(event) = connection_lost(error, self.ever_online) {
                self.ctx.events.send(event);
            }
        };
        caelum_core::rt::time::timeout(SEND_TIMEOUT, self.client.send_stanza(stanza, dropped))
            .await
            .map_err(|_| anyhow!("timed out sending to server"))??;
        Ok(())
    }

    fn next_id(&mut self, prefix: &str) -> String {
        self.counter += 1;
        // Another device may send at the same moment, and of two messages
        // with the same id one is taken for a copy.
        let mut random = [0u8; 8];
        let _ = getrandom::fill(&mut random);
        format!(
            "vireo-{prefix}-{:x}-{}-{:016x}",
            now_ms(),
            self.counter,
            u64::from_le_bytes(random)
        )
    }
}

/// Sets what XMPP connections trust. The browser makes its own connections, and checks them itself.
#[cfg(target_family = "wasm")]
fn set_tls_config() {}

/// Sets what XMPP connections trust, as reqwest does for HTTP: the
/// certificate authorities the platform gives, where it gives them
/// (Android), or else the platform's verifier. Once per process.
#[cfg(not(target_family = "wasm"))]
fn set_tls_config() {
    static SET: std::sync::Once = std::sync::Once::new();
    SET.call_once(|| {
        let config = match caelum_core::tls::client_config() {
            Some(config) => config,
            #[cfg(not(target_os = "android"))]
            None => {
                use rustls_platform_verifier::ConfigVerifierExt as _;
                use tokio_xmpp::rustls::ClientConfig;
                match ClientConfig::with_platform_verifier() {
                    Ok(config) => config,
                    Err(e) => {
                        log::error!("no platform certificate verifier: {e}");
                        return;
                    }
                }
            }
            // Its verifier needs Java set up that Vireo leaves out.
            #[cfg(target_os = "android")]
            None => {
                log::error!("no trusted certificates were given");
                return;
            }
        };
        tokio_xmpp::connect::tls_common::set_client_config(std::sync::Arc::new(config));
    });
}

/// A contact resource's availability from its presence `<show/>`.
fn availability(show: Option<&Show>) -> Availability {
    match show {
        None | Some(Show::Chat) => Availability::Online,
        Some(Show::Dnd) => Availability::Busy,
        Some(Show::Away | Show::Xa) => Availability::Away,
    }
}

/// The quote in front of a reply's body for clients without XEP-0461:
/// each line of the original prefixed with `> `.
fn quote_fallback(original: &str) -> String {
    let mut quote: String = original.lines().map(|line| format!("> {line}\n")).collect();
    if quote.is_empty() {
        quote.push_str(">\n");
    }
    quote
}

/// An IQ get with any payload, to the account's server unless `to`.
fn iq_get(id: String, to: Option<Jid>, payload: Element) -> Iq {
    Iq::Get {
        from: None,
        to,
        id,
        payload,
    }
}

/// An IQ set with any payload, to the account's server unless `to`.
fn iq_set(id: String, to: Option<Jid>, payload: Element) -> Iq {
    Iq::Set {
        from: None,
        to,
        id,
        payload,
    }
}

/// A Message Processing Hint (XEP-0334) such as `store` or `no-store`.
fn hint(name: &str) -> Element {
    Element::builder(name, NS_HINTS).build()
}

fn result_to(to: Option<Jid>, id: String) -> Stanza {
    let mut iq = Iq::from_result(id, None::<DiscoInfoResult>);
    if let Some(to) = to {
        iq = iq.with_to(to);
    }
    iq.into()
}

/// RFC 6120 §8.2.3: unsupported IQ requests get `service-unavailable`.
fn error_reply(to: Option<Jid>, id: String) -> Stanza {
    let error = StanzaError::new(
        ErrorType::Cancel,
        DefinedCondition::ServiceUnavailable,
        "en",
        "Not supported by this client",
    );
    let mut iq = Iq::from_error(id, error);
    if let Some(to) = to {
        iq = iq.with_to(to);
    }
    iq.into()
}

/// The kind of client this is, among those of XEP-0030's registry.
const CLIENT_TYPE: &str = if cfg!(target_os = "android") {
    "phone"
} else {
    "pc"
};

/// Service Discovery (XEP-0030) info about this client.
fn disco_info(node: Option<String>) -> DiscoInfoResult {
    DiscoInfoResult {
        node,
        identities: vec![Identity::new("client", CLIENT_TYPE, "en", "Vireo")],
        features: [
            ns::DISCO_INFO,
            ns::PING,
            ns::MUC,
            ns::CARBONS,
            ns::MAM,
            ns::SID,
            ns::CHATSTATES,
            ns::RECEIPTS,
            ns::DISPLAYED_MARKERS,
            ns::OOB,
            NS_CORRECT,
            NS_RETRACT,
            NS_REACTIONS,
            NS_REPLY,
            sharing::NS_SHARING,
            sharing::NS_ENCRYPTED,
            stickers::NS_STICKERS,
            spoiler::NS_SPOILER,
            mention::NS_MENTIONS,
            mention::NS_MENTIONS_CHANNEL,
            mention::NS_REFERENCE,
            omemo::DEVICE_LIST_NOTIFY,
            omemo::DEVICE_LIST_NOTIFY_2,
            muc::BOOKMARKS_NOTIFY,
            avatar::METADATA_NOTIFY,
            mds::NOTIFY,
            contact_notify::NOTIFY,
            nick::NOTIFY,
        ]
        .into_iter()
        .chain(calls::FEATURES)
        .map(String::from)
        .collect(),
        extensions: vec![],
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use caelum_core::{
        AccountId, Attachment, ConversationCommand, LoginRequest, MediaEvent, Protocol, StartMode,
        Storage, StoredAccount, account_channels,
    };

    use super::*;
    use crate::uploads::UploadService;

    /// tokio-xmpp retries failed connections forever; a first sign-in must
    /// fail promptly instead.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn login_fails_when_the_server_is_unreachable() {
        // A port that was just free: connecting is refused.
        let port = {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            listener.local_addr().unwrap().port()
        };
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path().to_owned(), false).unwrap();
        let (tx, rx) = async_channel::unbounded();
        let mode = StartMode::Login(LoginRequest {
            protocol: Protocol::Xmpp,
            user: "alice@example.org".into(),
            server: format!("127.0.0.1:{port}"),
            password: "secret".into(),
            browser: false,
            code: false,
            qr: false,
            register: false,
            token: None,
            email: None,
            reset: None,
        });
        let (_handle, ctx) =
            account_channels(AccountId::generate(Protocol::Xmpp), mode, tx, storage);
        let task = tokio::spawn(run(ctx));

        let failure = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                match rx.recv().await.unwrap().1 {
                    BackendEvent::LoginFailed(reason) => break reason,
                    BackendEvent::LoggedIn { .. } => panic!("logged in"),
                    _ => {}
                }
            }
        })
        .await
        .expect("no LoginFailed within 10s");
        assert!(failure.contains("cannot reach"), "{failure}");
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("session did not end")
            .unwrap();
    }

    pub(crate) fn test_session() -> (
        tempfile::TempDir,
        Session,
        async_channel::Receiver<(AccountId, BackendEvent)>,
    ) {
        // The storage holds XMPP accounts only for Vireo.
        caelum_core::start_app(&caelum_core::VIREO, BACKEND);
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path(), false).unwrap();
        let (tx, rx) = async_channel::unbounded();
        let account = AccountId::generate(Protocol::Xmpp);
        storage
            .save_account(StoredAccount {
                id: account.clone(),
                protocol: Protocol::Xmpp,
                user_id: "alice@example.org".into(),
                server: "127.0.0.1:1".into(),
                needs_sign_in: false,
            })
            .unwrap();
        storage
            .set_secret(&account, secret_keys::XMPP_PASSWORD, "dummy")
            .unwrap();
        let (_handle, ctx) = account_channels(account, StartMode::Restore, tx, storage);
        omemo::open(&ctx)
            .unwrap()
            .set_encryption("bo@example.org", true)
            .unwrap();
        (dir, Session::start(ctx).unwrap(), rx)
    }

    #[tokio::test]
    async fn saving_upload_over_source_preserves_contents() {
        let (dir, mut s, rx) = test_session();
        let p = dir.path().join("photo.jpg");
        std::fs::write(&p, b"original").unwrap();
        s.uploads.files.insert("m1".into(), p.clone());
        s.save_media(
            ConversationId("bo@example.org".into()),
            "m1".into(),
            p.clone(),
            false,
        );
        loop {
            match tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .unwrap()
                .unwrap()
                .1
            {
                BackendEvent::Media(MediaEvent::Saved(_)) => break,
                BackendEvent::Media(MediaEvent::SaveFailed { error, .. }) => panic!("{error}"),
                _ => {}
            }
        }
        assert_eq!(std::fs::read(&p).unwrap(), b"original");
    }

    #[tokio::test]
    async fn closed_room_counts_unread_messages() {
        let (_dir, mut s, rx) = test_session();
        let jid = BareJid::new("room@conference.example.org").unwrap();
        let mut room = Room::new("alice".into());
        room.joined = true;
        s.rooms.insert(jid.clone(), room);
        s.touch_conversation(
            &jid,
            true,
            &Message::text("m1", "room@conference.example.org/bo", "Hi", 1),
            true,
            false,
        );
        let mut unread = None;
        while let Ok((_, event)) = rx.try_recv() {
            if let BackendEvent::Room(RoomEvent::ConversationUpserted(c)) = event {
                assert!(c.last_message.is_some());
                unread = Some(c.unread);
            }
        }
        assert_eq!(unread, Some(1));
        s.mark_read(jid.clone()).await.unwrap();
        assert_eq!(s.room_conversation(&jid).unread, 0);
    }

    #[tokio::test]
    async fn notification_reply_waits_for_encryption() {
        let (_dir, mut s, rx) = test_session();
        s.load_notify_levels();
        s.load_rooms();
        s.load_avatars();
        let peer = BareJid::new("bo@example.org").unwrap();
        let cmd = BackendCommand::Conversation(ConversationCommand::ReplyToNotification {
            conversation: ConversationId(peer.to_string()),
            thread: None,
            body: "Hi".into(),
        });
        tokio::time::timeout(Duration::from_secs(1), s.handle(cmd))
            .await
            .unwrap()
            .unwrap();
        let mut states = vec![];
        while let Ok((_, event)) = rx.try_recv() {
            if let BackendEvent::Timeline(TimelineEvent::MessagesUpserted { messages, .. }) = event
            {
                for m in messages {
                    if m.body == "Hi" {
                        states.push(m.encrypted);
                    }
                }
            }
        }
        s.open_omemo();
        assert!(s.encryption_enabled(&peer));
        assert!(
            !states.contains(&false),
            "cold XMPP session queued unencrypted reply before restored OMEMO settings, states {states:?}"
        );
    }

    #[tokio::test]
    async fn missing_encryption_state_blocks_sending() {
        let (_dir, mut session, rx) = test_session();
        let peer = BareJid::new("bo@example.org").unwrap();
        let incoming = Message::text("m", peer.as_str(), "Hello", now_ms());
        session
            .notify_message(&peer, false, &incoming, None, false)
            .await
            .unwrap();
        session.answers.roster_ready = true;
        let error = session
            .answer_notification(peer, Some("reply".into()))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("OMEMO"));
        assert!(
            !std::iter::from_fn(|| rx.try_recv().ok()).any(|(_, event)| matches!(
                event,
                BackendEvent::Timeline(TimelineEvent::MessagesUpserted { .. })
            ))
        );
    }

    #[tokio::test]
    async fn deleting_latest_message_updates_preview() {
        let (_dir, mut s, _rx) = test_session();
        let to = BareJid::new("bo@example.org").unwrap();
        let mut m = Message::text("msg-1", s.own_sender(&to), "old text", 1);
        m.own = true;
        s.touch_conversation(&to, false, &m, false, false);
        s.apply(Parsed {
            stanza_id: Some("msg-1".into()),
            ..Parsed::own(to.clone(), false, m, Action::New)
        });
        s.apply_own(
            &to,
            Action::Retraction {
                target: "msg-1".into(),
            },
            None,
        );
        assert_eq!(
            s.timelines.get(&to, "msg-1").unwrap().kind,
            caelum_core::MessageKind::Redacted
        );
        assert_ne!(
            s.roster[&to].last_message.as_deref(),
            Some("old text"),
            "sidebar still contains deleted message"
        );
    }

    /// The error a server answers the message `id` with.
    fn bounced(id: &str) -> XmppMessage {
        let error = StanzaError::new(
            tokio_xmpp::parsers::stanza_error::ErrorType::Wait,
            tokio_xmpp::parsers::stanza_error::DefinedCondition::ResourceConstraint,
            "en",
            "Too many messages",
        );
        let mut message = XmppMessage::error(None).with_payload(error);
        message.id = Some(MessageId(id.to_owned()));
        message
    }

    /// Without a connection, whatever is sent fails.
    #[tokio::test]
    async fn a_message_that_failed_goes_out_again() {
        let (_dir, mut s, rx) = test_session();
        s.open_omemo();
        tokio::time::pause();
        let to = BareJid::new("carol@example.org").unwrap();
        let first = Message::text("first", to.as_str(), "Tea?", 1);
        s.apply(Parsed::own(to.clone(), false, first, Action::New));
        let answers = Some("first".to_owned());
        s.send_text(to.clone(), "/me nods".into(), answers, None, &[])
            .await
            .unwrap();
        let id = s.asked.keys().next().unwrap().clone();
        let own = |s: &Session| s.timelines.get(&to, &id).unwrap().clone();
        let sent = own(&s);
        assert_eq!(sent.state, MessageState::Failed);
        // As a server refuses one that did go out.
        s.pending.insert(id.clone(), to.clone());
        s.on_message_error(&bounced(&id));
        assert_eq!(own(&s).failure.as_deref(), Some("Too many messages"));

        // Meanwhile another came, which it goes after.
        std::thread::sleep(Duration::from_millis(2));
        while rx.try_recv().is_ok() {}
        s.send_again(to.clone(), id.clone()).await.unwrap();
        let again = own(&s);
        assert_eq!((again.state, &again.failure), (MessageState::Failed, &None));
        assert!(again.timestamp_ms > sent.timestamp_ms);
        assert_eq!((again.kind, &again.body), (MessageKind::Emote, &sent.body));
        let shown = std::iter::from_fn(|| rx.try_recv().ok()).find_map(|(_, event)| match event {
            BackendEvent::Timeline(TimelineEvent::MessagesUpserted { messages, .. }) => {
                messages.into_iter().find(|m| m.id == id)
            }
            _ => None,
        });
        let shown = shown.unwrap();
        assert_eq!(shown.state, MessageState::Sending);
        assert_eq!(shown.reply_to.unwrap().id.as_deref(), Some("first"));

        // One that is on its way is not sent twice.
        s.show_state(&to, &id, MessageState::Sending);
        s.send_again(to.clone(), id.clone()).await.unwrap();
        assert_eq!(own(&s).timestamp_ms, again.timestamp_ms);
        // Losing the connection fails it.
        s.pending.insert(id.clone(), to.clone());
        s.forget_stream_state();
        assert_eq!(own(&s).state, MessageState::Failed);
        assert!(own(&s).failure.is_some());

        // The next run knows the text, but not a file.
        s.asked.clear();
        assert_eq!(s.timelines.answered(&to, &id).as_deref(), Some("first"));
        std::thread::sleep(Duration::from_millis(2));
        s.send_again(to.clone(), id.clone()).await.unwrap();
        assert!(own(&s).timestamp_ms > again.timestamp_ms);
        assert_eq!(own(&s).kind, MessageKind::Emote);
        let mut photo = Message::text("photo", s.own_sender(&to), "", 1);
        photo.own = true;
        photo.state = MessageState::Failed;
        photo.attachment = Some(Attachment::default());
        s.apply(Parsed::own(to.clone(), false, photo, Action::New));
        let error = s.send_again(to, "photo".into()).await.unwrap_err();
        assert!(error.to_string().contains("attach it again"), "{error}");
    }

    #[tokio::test]
    async fn a_file_that_failed_is_uploaded_again() {
        let (dir, mut s, rx) = test_session();
        s.open_omemo();
        tokio::time::pause();
        s.uploads.awaiting_items = false;
        s.uploads.service = Some(UploadService {
            jid: Jid::new("upload.example.org").unwrap(),
            max_size: None,
        });
        let to = BareJid::new("carol@example.org").unwrap();
        let path = dir.path().join("notes.txt");
        std::fs::write(&path, b"notes").unwrap();
        s.send_file(to.clone(), Outgoing::new(path, "Read this".into()))
            .await
            .unwrap();
        let id = s.asked.keys().next().unwrap().clone();
        assert!(s.uploads.slots.is_empty());
        let failed = s.timelines.get(&to, &id).unwrap().clone();
        assert_eq!(failed.state, MessageState::Failed);
        assert!(failed.failure.unwrap().contains("notes.txt"));

        while rx.try_recv().is_ok() {}
        s.send_again(to.clone(), id.clone()).await.unwrap();
        let states: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|(_, event)| match event {
                BackendEvent::Timeline(TimelineEvent::MessagesUpserted { messages, .. }) => {
                    Some(messages)
                }
                _ => None,
            })
            .flatten()
            .map(|m| (m.id, m.body, m.state))
            .collect();
        let state = |state| (id.clone(), "Read this".to_owned(), state);
        assert_eq!(
            states,
            [state(MessageState::Sending), state(MessageState::Failed)]
        );
    }
}
