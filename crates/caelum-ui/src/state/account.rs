// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! An account as the UI knows it.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use caelum_core::{
    AccountHandle, AccountId, BackendCommand, BackendTask, ConversationDetails, ConversationId,
    ConversationList, ConversationSecurity, EncryptionStatus, IdentityChange, ImagePack,
    InviteRules, LinkedAddress, MediaCommand, MediaPreviews, Member, Message, Network, OwnPresence,
    PolicyList, Protocol, Receipts, ResetAuth, ServerAccount, ServerSupport, SessionEnd, Space,
    Standing, Timelines, VerificationPeer, VerificationStage,
};
use gpui::Task;

use super::Device;
use crate::images::Picture;

#[derive(Clone, Debug, PartialEq)]
pub enum Connection {
    Connecting,
    Online,
    Offline(String),
}

/// How long an account is offline before its conversations say so: less is
/// often a phone that changes networks.
pub(super) const LOST_FOR_LONG: std::time::Duration = std::time::Duration::from_secs(3);

/// A connection that is lost.
pub(super) struct Lost {
    pub(super) for_long: bool,
    pub(super) _wait: Task<()>,
}

/// Progress of a recovery step started from the UI.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum RecoveryTask {
    Grant(caelum_core::LoginGrant),
    #[default]
    Idle,
    Unlocking,
    Enabling,
    Unlocked,
    /// Recovery was set up; the key is shown once.
    NewKey(String),
    Failed(String),
    /// Resetting a lost recovery key.
    Resetting,
    /// The reset needs the account password; `retry` after a wrong one.
    ResetPassword {
        retry: bool,
    },
    /// The reset waits for approval in the browser, at this URL.
    ResetApproval(String),
}

/// Whether encrypted messages that come while the user is signed out
/// everywhere can be read later (Matrix).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WhileAway {
    pub on: bool,
    /// It is being turned on or off.
    pub busy: bool,
    /// Why that did not work.
    pub failed: Option<String>,
}

/// What becomes of the file with message keys being written or read
/// (Matrix).
#[derive(Clone, Debug, PartialEq)]
pub enum KeyFile {
    Working,
    Exported(Result<PathBuf, String>),
    Imported(Result<usize, String>),
}

/// An address being linked to the account (Matrix).
#[derive(Clone, Debug, PartialEq)]
pub enum Linking {
    /// The user may enter one. `working` while the server is asked to send
    /// it a message.
    Enter {
        working: bool,
        error: Option<String>,
    },
    /// The user has to confirm the message sent to it, with the code in it
    /// if `code`.
    Confirm {
        address: LinkedAddress,
        code: bool,
        working: bool,
        error: Option<String>,
    },
}

impl Default for Linking {
    fn default() -> Self {
        Self::Enter {
            working: false,
            error: None,
        }
    }
}

impl Linking {
    pub fn is_working(&self) -> bool {
        let (Self::Enter { working, .. } | Self::Confirm { working, .. }) = self;
        *working
    }

    pub fn error(&self) -> Option<&str> {
        let (Self::Enter { error, .. } | Self::Confirm { error, .. }) = self;
        error.as_deref()
    }

    /// The server was asked, and has yet to answer.
    pub fn asked(&mut self) {
        let (Self::Enter { working, error } | Self::Confirm { working, error, .. }) = self;
        *working = true;
        *error = None;
    }

    pub fn failed(&mut self, reason: String) {
        let (Self::Enter { working, error } | Self::Confirm { working, error, .. }) = self;
        *working = false;
        *error = Some(reason);
    }
}

pub struct Account {
    pub id: AccountId,
    pub protocol: Protocol,
    /// MXID or JID; what the user typed until the server confirms it.
    pub user_id: String,
    pub connection: Connection,
    /// Set while the connection is lost.
    pub(super) lost: Option<Lost>,
    /// Short sync status line, empty when idle.
    pub status: String,
    /// `true` from login start until the first `LoggedIn`.
    pub signing_in: bool,
    /// The server ended the session: what is left of it.
    pub ended: Option<SessionEnd>,
    /// What the server lets the account do.
    pub standing: Standing,
    /// The user is signing in again as the device the account has here.
    pub(super) signing_in_again: bool,
    /// The account whose place this one takes once it is signed in, as the
    /// server removed that one's device.
    pub(super) replaces: Option<AccountId>,
    pub conversations: ConversationList,
    pub timelines: Timelines,
    /// The spaces the user joined (Matrix).
    pub spaces: Vec<Space>,
    /// What is known of conversations beyond the list and the messages.
    pub rooms: Rooms,
    pub people: People,
    /// Pictures of conversations and people, and those among text.
    pub pictures: Pictures,
    pub packs: Packs,
    pub profile: Profile,
    pub crypto: Crypto,
    pub privacy: Privacy,
    pub login: Login,
    /// Whom to turn to about the account's server, where it says so.
    pub support: Option<ServerSupport>,
    /// The networks that the server is bridged to, once its rooms were
    /// listed.
    pub networks: Vec<Network>,
    /// The emoji the user picked lately on any of their devices, the last one
    /// first (Matrix).
    pub recent_emoji: Vec<String>,
    /// The whole history of its rooms loads in the background to be
    /// searched (Matrix).
    pub loads_history: bool,
    /// What notifies where a conversation does not say, once known, for
    /// accounts that can change it (Matrix).
    pub notify_defaults: Option<caelum_core::NotifyDefaults>,
    pub(super) handle: AccountHandle,
    /// The backend task; `None` for demo accounts, or once shutdown took it.
    pub(super) task: Option<BackendTask>,
}

/// What is known of an account's conversations, most of it while they are
/// open.
#[derive(Default)]
pub struct Rooms {
    /// Topic and rights of open conversations.
    pub details: HashMap<ConversationId, ConversationDetails>,
    /// End-to-end encryption of open conversations, where the protocol
    /// reports it per conversation (XMPP OMEMO).
    pub security: HashMap<ConversationId, ConversationSecurity>,
    /// People in open conversations whose identity changed (Matrix).
    pub identity_changes: HashMap<ConversationId, Vec<IdentityChange>>,
    /// Everyone in open group conversations, once listed for their
    /// details.
    pub members: HashMap<ConversationId, Vec<Member>>,
    /// The last members found to mention: in which conversation, for what
    /// the user typed, and who.
    pub member_matches: Option<(ConversationId, String, Vec<Member>)>,
    /// The pinned messages of open rooms (Matrix).
    pub pinned: HashMap<ConversationId, Vec<Message>>,
    /// What the server has to say for now, by the room it is pinned in
    /// (Matrix).
    pub server_notices: HashMap<ConversationId, Vec<Message>>,
    /// Conversations with unseen replies in threads that their unread count
    /// leaves out (XMPP).
    pub unread_threads: HashSet<ConversationId>,
    /// Where the user shares their live location (Matrix).
    pub live_shares: Vec<caelum_core::LiveShare>,
}

/// What was looked up about people (Matrix).
#[derive(Default)]
pub struct People {
    /// The last people found in the user directory: for what, who, and any
    /// error.
    pub found: Option<(String, Vec<Member>, Option<String>)>,
    /// The rooms the user shares with people, by their user ID, once
    /// listed; `None` where the server can't tell.
    pub mutual_rooms: HashMap<String, Option<Vec<ConversationId>>>,
    /// What the user, as an administrator of the server, knows of the
    /// accounts on it, by their user ID, once looked up.
    pub server_accounts: HashMap<String, ServerAccount>,
}

/// Pictures by their keys.
#[derive(Default)]
pub struct Pictures {
    pub known: HashMap<String, Avatar>,
    /// Asked for by [`Account::shown_avatar`], still on their way.
    pub(super) asked: RefCell<HashSet<String>>,
}

/// The custom emoji and stickers.
#[derive(Default)]
pub struct Packs {
    /// Those each conversation can use, once listed.
    pub listed: HashMap<ConversationId, Vec<ImagePack>>,
    /// The conversations in which the user can make packs.
    pub can_make: HashSet<ConversationId>,
    /// The ids that packs changed since had before, and what they are now.
    pub replaced: HashMap<String, String>,
    /// The id of the sticker pack being added (XMPP).
    pub adding: Option<String>,
}

/// What the user says about themselves.
#[derive(Default)]
pub struct Profile {
    /// The account's own picture, by its key.
    pub avatar: Option<String>,
    /// The name the account shows to others, when it has one.
    pub name: Option<String>,
    /// The availability the user set, once known (Matrix).
    pub presence: Option<OwnPresence>,
    /// The time zone the user's profile shows, if any, where the server has a
    /// place for one (Matrix).
    pub time_zone: Option<Option<String>>,
    /// Whether the user's profile says when they are in a call here, where the
    /// server has a place for that (Matrix).
    pub shares_calls: Option<bool>,
}

/// The account's own encryption (Matrix). OMEMO's is per conversation, in
/// [`Rooms::security`].
#[derive(Default)]
pub struct Crypto {
    /// `None` until the backend reports it.
    pub status: Option<EncryptionStatus>,
    /// The device verification being shown, if any.
    pub verification: Option<VerificationStage>,
    /// Who the verification is with.
    pub verification_with: VerificationPeer,
    pub recovery: RecoveryTask,
    pub key_file: Option<KeyFile>,
    /// Where the server can see to it.
    pub while_away: Option<WhileAway>,
    /// Devices their owners have not verified are left out of encrypted
    /// conversations.
    pub verified_only: bool,
    /// How this device can sign in another one with a QR code.
    pub grant_ways: caelum_core::GrantWays,
}

/// Whom and what the user keeps away, and what they keep to themselves.
#[derive(Default)]
pub struct Privacy {
    /// The people whose messages the user does not see.
    pub ignored: Vec<String>,
    /// Read receipts go only to the user's own devices (Matrix).
    pub private_receipts: bool,
    /// Which receipts others get, for accounts that can hold them back
    /// (XMPP).
    pub receipts: Option<Receipts>,
    /// Whose invitations the user takes, for accounts that can refuse them.
    pub invite_rules: Option<InviteRules>,
    /// The lists the user follows of people, servers and rooms to keep away
    /// from; `None` where there are none to follow.
    pub policy_lists: Option<Vec<PolicyList>>,
    /// Which pictures show before the user asks for them, for accounts that
    /// can choose.
    pub media_previews: Option<MediaPreviews>,
}

/// The ways into the account, and what the user is changing about them.
#[derive(Default)]
pub struct Login {
    /// The account's sessions, once listed, or why they could not be.
    pub devices: Option<Result<Vec<Device>, String>>,
    /// Signing other sessions out waits for this.
    pub sign_out_needs: Option<ResetAuth>,
    /// The email addresses and phone numbers linked to the account, once
    /// listed (Matrix).
    pub addresses: Option<Result<Vec<LinkedAddress>, String>>,
    /// The address being linked.
    pub linking: Linking,
    /// How the password and the account are managed, once known:
    /// `Some(url)` on the server's page, `None` in Caelum.
    pub page: Option<Option<String>>,
    /// A page of the server to open for the user, once.
    pub open_page: Option<String>,
    /// How the last password change went.
    pub password_changed: Option<Result<(), String>>,
    /// Why the account could not be closed.
    pub delete_failed: Option<String>,
}

/// What there is to say about an account's list of conversations while it is
/// empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listing {
    /// The server has yet to send it.
    Loading,
    /// The server cannot be reached to ask for it.
    Offline,
    /// It is as the server has it.
    Known,
}

impl Account {
    /// An account that has yet to connect.
    pub(super) fn new(
        id: AccountId,
        protocol: Protocol,
        user_id: String,
        handle: AccountHandle,
    ) -> Self {
        Self {
            id,
            protocol,
            user_id,
            connection: Connection::Connecting,
            lost: None,
            status: String::new(),
            signing_in: false,
            ended: None,
            standing: Standing::Good,
            signing_in_again: false,
            replaces: None,
            conversations: Default::default(),
            timelines: Default::default(),
            spaces: Vec::new(),
            rooms: Default::default(),
            people: Default::default(),
            pictures: Default::default(),
            packs: Default::default(),
            profile: Default::default(),
            crypto: Default::default(),
            privacy: Default::default(),
            login: Default::default(),
            support: None,
            networks: Vec::new(),
            recent_emoji: Vec::new(),
            loads_history: false,
            notify_defaults: None,
            handle,
            task: None,
        }
    }

    /// What the user goes by: their name, else their address.
    pub fn name(&self) -> &str {
        self.profile.name.as_deref().unwrap_or(&self.user_id)
    }

    /// How the account is connected, in a few words.
    pub fn connection_line(&self) -> String {
        match &self.connection {
            Connection::Connecting if self.status.is_empty() => "Connecting…".to_owned(),
            Connection::Online if self.status.is_empty() => {
                crate::i18n::t("presence-online").to_owned()
            }
            Connection::Connecting | Connection::Online => self.status.clone(),
            Connection::Offline(reason) if reason.is_empty() => "Offline".to_owned(),
            Connection::Offline(reason) => format!("Offline: {reason}"),
        }
    }

    /// Why the account is offline, once it has been for longer than it often
    /// takes to connect again, and unless the user has to sign in.
    pub fn offline_for_long(&self) -> Option<&str> {
        match &self.connection {
            Connection::Offline(why) if self.lost.as_ref().is_some_and(|l| l.for_long) => Some(why),
            _ => None,
        }
    }

    /// Whether the list of conversations is all there is.
    pub fn listing(&self) -> Listing {
        match &self.connection {
            Connection::Offline(_) => Listing::Offline,
            Connection::Connecting => Listing::Loading,
            // Signed in, with the first sync still to come.
            Connection::Online if !self.status.is_empty() => Listing::Loading,
            Connection::Online => Listing::Known,
        }
    }

    /// The server the account is on: what follows the `:` of an MXID or
    /// the `@` of a JID.
    pub fn server(&self) -> &str {
        match self.protocol {
            Protocol::Matrix => self.user_id.split_once(':').map_or("", |(_, s)| s),
            Protocol::Xmpp => {
                let bare = self.user_id.split('/').next().unwrap_or_default();
                bare.split_once('@').map_or(bare, |(_, s)| s)
            }
        }
    }

    pub fn send(&self, command: impl Into<BackendCommand>) {
        self.handle.send(command);
    }

    /// Whether the sign-in form waits for this account.
    pub fn is_signing_in(&self) -> bool {
        self.signing_in || self.signing_in_again
    }

    /// Whether the user is in the room of a preview: they may have joined
    /// since.
    pub fn is_in(&self, preview: &caelum_core::RoomPreview) -> bool {
        let room = &preview.room;
        room.joined
            || self
                .conversations
                .get(&room.id)
                .is_some_and(|c| c.invite.is_none() && c.visit.is_none())
    }

    /// The picture known by `key`, once loaded.
    pub fn avatar_image(&self, key: Option<&str>) -> Option<Picture> {
        match self.pictures.known.get(key?)? {
            Avatar::Ready(image) => Some(image.clone()),
            Avatar::Loading | Avatar::Failed => None,
        }
    }

    /// The picture known by `key`, as [`Self::avatar_image`], asked for the
    /// first time it is to show: for long lists of people, of whom few are
    /// ever in sight.
    pub fn shown_avatar(&self, key: Option<&str>) -> Option<Picture> {
        let key = key?;
        if !self.pictures.known.contains_key(key) && !self.pictures.asked.borrow().contains(key) {
            self.pictures.asked.borrow_mut().insert(key.to_owned());
            self.handle.send(MediaCommand::FetchAvatar(key.to_owned()));
        }
        self.avatar_image(Some(key))
    }

    /// Asks for the pictures not asked for yet.
    pub(super) fn request_avatars<'a>(&mut self, keys: impl IntoIterator<Item = &'a String>) {
        for key in keys {
            if !self.pictures.known.contains_key(key) && !self.pictures.asked.borrow().contains(key)
            {
                self.pictures.known.insert(key.clone(), Avatar::Loading);
                self.handle.send(MediaCommand::FetchAvatar(key.clone()));
            }
        }
    }

    /// Asks for the custom emoji and stickers not asked for yet, whole
    /// rather than cropped.
    pub(super) fn request_images<'a>(&mut self, keys: impl IntoIterator<Item = &'a String>) {
        for key in keys {
            if !self.pictures.known.contains_key(key) {
                self.pictures.known.insert(key.clone(), Avatar::Loading);
                self.handle.send(MediaCommand::FetchImage(key.clone()));
            }
        }
    }

    /// Asks for the pictures among text that were not asked for yet.
    pub(super) fn request_text_pictures<'a>(&mut self, keys: impl IntoIterator<Item = &'a String>) {
        for key in keys {
            if !self.pictures.known.contains_key(key) {
                self.pictures.known.insert(key.clone(), Avatar::Loading);
                self.handle.send(MediaCommand::FetchPicture(key.clone()));
            }
        }
    }

    /// Asks for the pictures `messages` show: their senders' and readers',
    /// and the custom emoji and others in their text and reactions. Where
    /// pictures wait for the user, only for the user's own.
    pub(super) fn request_pictures(&mut self, conversation: &ConversationId, messages: &[Message]) {
        let (pictures, people) = (
            !self.hides_pictures(conversation),
            !self.hides_people(conversation),
        );
        self.request_avatars(messages.iter().flat_map(|m| {
            let readers = m.read_by.iter().filter_map(|r| r.avatar.as_ref());
            let sender = m.sender_avatar.iter().filter(move |_| people || m.own);
            sender.chain(readers.filter(move |_| people))
        }));
        self.request_images(messages.iter().flat_map(|m| {
            let text = m.formatted_texts().flat_map(|rich| rich.emoticon_keys());
            text.filter(move |_| pictures || m.own).chain(
                m.custom_reactions()
                    .filter(move |r| pictures || r.own)
                    .map(|r| &r.key),
            )
        }));
        self.request_text_pictures(messages.iter().flat_map(|m| {
            let text = m.formatted_texts().flat_map(|rich| rich.picture_keys());
            text.filter(move |_| pictures || m.own)
        }));
    }

    /// Whether pictures wait for the user in a conversation.
    pub fn hides_pictures(&self, conversation: &ConversationId) -> bool {
        self.conversations
            .get(conversation)
            .is_some_and(|c| c.hides_pictures)
    }

    /// Whether initials stand for the people in a conversation, who are
    /// strangers where pictures wait. In a direct chat it is someone the
    /// user picked.
    pub fn hides_people(&self, conversation: &ConversationId) -> bool {
        self.conversations
            .get(conversation)
            .is_some_and(|c| c.hides_pictures && c.kind == caelum_core::ConversationKind::Group)
    }

    /// The picture of someone in a conversation by its `key`, as
    /// [`Self::avatar_image`], where people's pictures show.
    pub fn picture_in(
        &self,
        conversation: &ConversationId,
        person: &str,
        key: Option<&str>,
    ) -> Option<Picture> {
        let shows = person == self.user_id || !self.hides_people(conversation);
        self.avatar_image(key.filter(|_| shows))
    }
}

/// A picture of a conversation or a person.
#[derive(Clone)]
pub enum Avatar {
    Loading,
    Ready(Picture),
    /// Initials show instead.
    Failed,
}
