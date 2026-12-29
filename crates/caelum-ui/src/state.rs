// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Application state: accounts, their conversations and timelines, fed by
//! backend events.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use async_channel::Sender;
use caelum_core::{
    AccountCommand, AccountId, BackendCommand, BackendEvent, Capabilities, ChatLink, Conversation,
    ConversationCommand, ConversationDetails, ConversationId, Device, Features, Member, Message,
    MessageCommand, MessageKind, Notification, Revision, RoomCommand, Runtime, SignInCode,
    SignInQr, StartMode, Storage, ThreadCommand, Timeline, saved,
};
use gpui::{Context, EventEmitter, Task};

mod account;
mod accounts;
pub mod calls;
mod device;
mod encryption;
mod entering;
mod events;
mod notifications;
mod packs;
mod pages;
pub mod past;
mod pictures;
mod prefs;
mod search;
mod sending;
#[cfg(test)]
mod tests;
mod threads;

pub use account::*;
pub use pages::*;
pub use pictures::*;
pub use search::Search;
pub use threads::{OpenThread, ThreadList};

/// Which conversations the list shows, beyond a space.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ListFilter {
    #[default]
    All,
    /// Those with unread messages, or marked unread.
    Unread,
    /// One of the user's own groups.
    Tag(String),
    LowPriority,
}

/// How long a notice shows.
const NOTICE_SHOWN: std::time::Duration = std::time::Duration::from_secs(5);

/// Changes views react to beyond a plain re-render.
pub enum ChatEvent {
    /// The timeline of this conversation changed.
    TimelineChanged(AccountId, ConversationId),
    /// How far the user had read this conversation as it opened.
    ReadUpTo(Place, Option<String>),
    /// The preview of a message's image loaded or failed.
    PreviewChanged(AccountId, ConversationId, String),
    /// A picture among the text of messages, by its key, loaded.
    TextPictureLoaded(String),
    /// What a link in the conversation shows changed.
    LinkPreviewChanged(AccountId, ConversationId, ShownLink),
    LoginSucceeded(AccountId),
    LoginFailed(String),
    /// Sign-in continues on this web page.
    ContinueInBrowser(String),
    /// Sign-in continues on another device, with this code.
    SignInCode(SignInCode),
    /// The server sent an email to this address, and signing in goes on once
    /// the user opened the link in it.
    OpenLinkInEmail(String),
    /// Signing in with a QR code shown here moved on.
    SignInQr(SignInQr),
    /// Show a system notification for this conversation, replacing the one
    /// it has.
    Notify(AccountId, Notification),
    /// Remove the conversation's system notification: it was read.
    DismissNotification(AccountId, ConversationId, Option<String>),
    /// The account's pushes are signed with this key (VAPID), or none.
    PushKey(AccountId, Option<String>),
    /// The file asked for early at this path is on its way.
    Arriving(PathBuf, Arc<caelum_core::Arriving>),
    /// The user is in the room they followed a link to; the link may be to
    /// a message in it.
    RoomLinked(ConversationId, Option<String>),
    /// A conversation the user asked for is there, and opens.
    ConversationReady(AccountId),
    /// Why the user cannot have the conversation they asked for.
    NotReady(AccountId, String),
    /// The message in the conversation that was looked for.
    MessageFound(
        ConversationId,
        String,
        Result<caelum_core::FoundMessage, String>,
    ),
    /// A file the user asked to save is at this path.
    Saved(PathBuf),
    /// The file the user asked to save at this path could not be saved.
    SaveFailed(PathBuf),
}

/// What an edited message of a conversation said before.
pub struct Revisions {
    conversation: ConversationId,
    pub message: Message,
    /// Oldest first, or why they cannot show; `None` until the backend
    /// answers.
    pub listed: Option<Result<Vec<Revision>, String>>,
}

/// What has messages of its own to show: a conversation of an account, or the
/// thread in it that a message starts.
pub type Place = (AccountId, ConversationId, Option<String>);

pub struct ChatState {
    runtime: Runtime,
    storage: Storage,
    events: Sender<(AccountId, BackendEvent)>,
    pub accounts: Vec<Account>,
    pub active_account: Option<AccountId>,
    pub active_conversation: Option<ConversationId>,
    /// The thread of the open conversation being read, if any.
    pub thread: Option<OpenThread>,
    /// The messages of the open conversation from a day on, if they show in
    /// place of its newest.
    pub past: Option<past::Past>,
    pub thread_list: Option<ThreadList>,
    pub error: Option<String>,
    /// Something done that the user may want to know, such as a saved file.
    pub notice: Option<String>,
    /// The newest message the open conversation was marked read up to.
    marked_read: Option<String>,
    /// Whether the window has focus (on Android: the app is in front).
    /// Messages count as read only while it does.
    window_active: bool,
    opening: entering::Opening,
    files: pictures::Files,
    /// Conversations with a system notification showing.
    notified: HashSet<(AccountId, ConversationId, Option<String>)>,
    device: device::Device,
    /// Text written and not sent, by conversation and thread.
    drafts: crate::drafts::Drafts,
    /// The space whose rooms the conversation list shows, if one.
    pub space: Option<ConversationId>,
    pub pages: Pages,
    /// What an edited message said before, while the user looks at that.
    revisions: Option<Revisions>,
    /// The search of the open conversation, while it shows.
    pub search: Option<Search>,
    /// Which conversations the list shows.
    pub list_filter: ListFilter,
    /// How messages arrive while the app is closed, where the platform
    /// gives a choice (see [`crate::PlatformHooks::background`]).
    pub background: Option<crate::BackgroundState>,
    /// What links show, by account, conversation and link.
    link_previews: HashMap<(AccountId, ConversationId, ShownLink), LinkPreview>,
    /// Recent emojis and the skin tone, kept on this device.
    emoji_prefs: prefs::EmojiPrefs,
    display: prefs::DisplayPrefs,
    pub calls: calls::Calls,
    _pump: Task<()>,
}

impl EventEmitter<ChatEvent> for ChatState {}

impl ChatState {
    pub fn new(storage: Storage, cx: &mut Context<Self>) -> Self {
        Self::on_device(storage, false, None, None, cx)
    }

    /// With `can_scan_qr`, the platform scans QR codes, so verifications
    /// offer to scan the other side's code. With `follow_location`, the
    /// user can share where they go, and with `read_still`, the videos they
    /// send show before they play.
    pub fn on_device(
        storage: Storage,
        can_scan_qr: bool,
        follow_location: Option<caelum_core::LocationFollower>,
        read_still: Option<caelum_core::StillReader>,
        cx: &mut Context<Self>,
    ) -> Self {
        let runtime = Runtime::new().expect("cannot start network runtime");
        let (tx, rx) = async_channel::unbounded::<(AccountId, BackendEvent)>();
        let pump = cx.spawn(async move |this, cx| {
            while let Ok(first) = rx.recv().await {
                // Apply everything already queued in one update, so a burst of
                // events costs one render.
                let mut batch = vec![first];
                while let Ok(next) = rx.try_recv() {
                    batch.push(next);
                }
                let alive = this.update(cx, |state, cx| {
                    for (account, event) in batch {
                        state.apply(account, event, cx);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let drafts = crate::drafts::Drafts::load(storage.root().join("drafts.json"));
        let emoji_prefs = saved::load(&storage.root().join(prefs::EMOJI)).unwrap_or_default();
        let display: prefs::DisplayPrefs =
            saved::load(&storage.root().join(prefs::DISPLAY)).unwrap_or_default();
        if let Some(factor) = display.zoom {
            crate::zoom::set_factor(factor);
        }
        crate::times::set_twelve_hours(display.twelve_hours);
        crate::i18n::set_language(crate::i18n::Language::from_code(&display.language));
        if display.theme != Default::default() {
            crate::theme::choose(display.theme, cx);
        }
        let mut state = Self {
            display,
            runtime,
            storage,
            events: tx,
            accounts: Vec::new(),
            active_account: None,
            active_conversation: None,
            thread: None,
            past: None,
            thread_list: None,
            error: None,
            notice: None,
            marked_read: None,
            window_active: true,
            notified: HashSet::new(),
            device: device::Device::new(can_scan_qr, follow_location, read_still),
            opening: Default::default(),
            files: Default::default(),
            pages: Pages::default(),
            drafts,
            space: None,
            revisions: None,
            search: None,
            list_filter: ListFilter::All,
            background: None,
            link_previews: HashMap::new(),
            emoji_prefs,
            calls: Default::default(),
            _pump: pump,
        };
        for stored in state.storage.load_accounts() {
            state.start(
                stored.id,
                stored.protocol,
                stored.user_id,
                StartMode::Restore,
            );
        }
        state.active_account = state.accounts.first().map(|a| a.id.clone());
        // Files left from saves the app did not finish.
        let _ = caelum_core::fs::remove_dir_all(state.staging_dir());
        state
    }

    /// The text written and not sent in a conversation or thread.
    pub fn draft(&self, key: &crate::drafts::DraftKey) -> Option<&str> {
        self.drafts.get(key)
    }

    /// Keeps the text written in a conversation or thread, or forgets it
    /// when empty.
    pub fn set_draft(&mut self, key: crate::drafts::DraftKey, text: &str) {
        // A logout can notify the composer after the drafts have been removed.
        if self.account(&key.0).is_some() {
            self.drafts.set(key, text);
        }
    }

    /// Where the composer writes now: the open conversation, or its open
    /// thread.
    pub fn draft_key(&self) -> Option<crate::drafts::DraftKey> {
        Some((
            self.active_account.clone()?,
            self.active_conversation.clone()?,
            self.thread_root(),
        ))
    }

    fn staging_dir(&self) -> PathBuf {
        self.storage.root().join("saving")
    }

    /// Where attachments are kept once downloaded to play or open.
    pub fn media_dir(&self) -> PathBuf {
        self.storage.root().join("media")
    }

    /// Where voice messages are recorded before they are sent.
    pub fn recordings_dir(&self) -> PathBuf {
        self.storage.root().join("recordings")
    }

    /// A new file to record a voice message into, with this extension.
    pub fn recording_path(&self, extension: &str) -> std::io::Result<PathBuf> {
        let dir = self.recordings_dir();
        caelum_core::fs::create_dir_all(&dir)?;
        // No spaces: XMPP servers put the name in the upload's URL.
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        Ok(dir.join(format!("voice-message-{stamp}.{extension}")))
    }

    /// A new path to save a file at before the platform moves it to the
    /// user's downloads.
    pub fn staging_path(&self) -> std::io::Result<PathBuf> {
        let dir = self.staging_dir();
        caelum_core::fs::create_dir_all(&dir)?;
        let stamp = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        Ok(dir.join(stamp.to_string()))
    }

    /// Shows `text` for a few seconds.
    pub fn set_notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice = Some(text.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_SHOWN).await;
            let _ = this.update(cx, |chat, cx| {
                if chat.notice.as_ref() == Some(&text) {
                    chat.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        cx.notify();
    }

    pub fn account(&self, id: &AccountId) -> Option<&Account> {
        self.accounts.iter().find(|a| &a.id == id)
    }

    fn account_mut(&mut self, id: &AccountId) -> Option<&mut Account> {
        self.accounts.iter_mut().find(|a| &a.id == id)
    }

    /// Whether this conversation is the one being shown.
    pub fn is_open(&self, account: &AccountId, conversation: &ConversationId) -> bool {
        self.active_account.as_ref() == Some(account)
            && self.active_conversation.as_ref() == Some(conversation)
    }

    pub fn active(&self) -> Option<&Account> {
        self.active_account.as_ref().and_then(|id| self.account(id))
    }

    fn active_mut(&mut self) -> Option<&mut Account> {
        let id = self.active_account.clone()?;
        self.account_mut(&id)
    }

    /// What the active account can do, or nothing without one.
    pub fn capabilities(&self) -> Capabilities {
        self.active()
            .map_or(Capabilities::NONE, |a| a.protocol.capabilities())
    }

    /// Accounts that finished signing in, for the account switcher.
    pub fn signed_in(&self) -> impl Iterator<Item = &Account> {
        self.accounts.iter().filter(|a| !a.signing_in)
    }

    /// The open conversation's timeline, or its open thread's.
    pub fn active_timeline(&self) -> Option<&Timeline> {
        let account = self.active()?;
        let conversation = self.active_conversation.as_ref()?;
        match (self.shown_past(), &self.thread) {
            (Some(past), _) => Some(&past.timeline),
            (None, Some(thread)) => Some(&thread.timeline),
            (None, None) => account.timelines.get(conversation),
        }
    }

    /// What is open.
    pub fn place(&self) -> Option<Place> {
        Some((
            self.active_account.clone()?,
            self.active_conversation.clone()?,
            self.thread_root(),
        ))
    }

    /// How many messages the user has not seen there.
    pub fn unread_in(&self, (account, conversation, thread): &Place) -> u64 {
        let conversation = self
            .account(account)
            .and_then(|a| a.conversations.get(conversation));
        conversation.map_or(0, |c| match thread {
            Some(root) => c.thread_unread.get(root).copied().unwrap_or(0),
            None => c.unread.saturating_sub(c.thread_unread.values().sum()),
        })
    }

    /// The conversations the list shows: all of the active account's, or
    /// those of the chosen space.
    pub fn listed(&self) -> impl Iterator<Item = &Conversation> {
        let account = self.active();
        let space = self
            .space
            .as_ref()
            .and_then(|id| account?.spaces.iter().find(|s| &s.id == id));
        let filter = self.list_filter.clone();
        let shown = move |c: &&Conversation| {
            space.is_none_or(|s| s.rooms.contains(&c.id))
                && match &filter {
                    ListFilter::All => true,
                    ListFilter::Unread => c.looks_unread() || c.invite.is_some(),
                    ListFilter::Tag(tag) => c.tags.contains(tag),
                    ListFilter::LowPriority => c.low_priority,
                }
        };
        let items = account.map_or(&[][..], |a| a.conversations.items());
        // Invitations and contact requests wait for an answer at the top,
        // then favourites; low priority ones come last.
        let rank = |c: &Conversation| {
            if c.invite.is_some() || c.contact_request {
                0
            } else if c.favourite {
                1
            } else if c.low_priority {
                3
            } else {
                2
            }
        };
        let mut listed: Vec<&Conversation> = items.iter().filter(shown).collect();
        // Stable: each rank keeps the list's own order.
        listed.sort_by_key(|c| rank(c));
        listed.into_iter()
    }

    /// Shows only the conversations `filter` picks.
    pub fn set_list_filter(&mut self, filter: ListFilter, cx: &mut Context<Self>) {
        self.list_filter = filter;
        cx.notify();
    }

    /// The user's own groups, from all the active account's conversations.
    pub fn tags(&self) -> Vec<String> {
        let mut tags: Vec<String> = self
            .active()
            .map(|a| {
                a.conversations
                    .items()
                    .iter()
                    .flat_map(|c| c.tags.iter().cloned())
                    .collect()
            })
            .unwrap_or_default();
        tags.sort();
        tags.dedup();
        tags
    }

    /// Shows only the conversations of `space`, or all with `None`.
    pub fn select_space(&mut self, space: Option<ConversationId>, cx: &mut Context<Self>) {
        self.space = space;
        cx.notify();
    }

    /// Whether a top-level space has one above it and one below it to move
    /// past.
    pub fn space_can_move(&self, space: &ConversationId) -> (bool, bool) {
        let tops: Vec<&ConversationId> = self
            .active()
            .into_iter()
            .flat_map(|account| &account.spaces)
            .filter(|s| s.level == 0)
            .map(|s| &s.id)
            .collect();
        match tops.iter().position(|id| *id == space) {
            Some(ix) => (ix > 0, ix + 1 < tops.len()),
            None => (false, false),
        }
    }

    /// Moves a top-level space one up or down on the rail.
    pub fn move_space(&mut self, space: &ConversationId, up: bool, cx: &mut Context<Self>) {
        let Some(account) = self.active_mut() else {
            return;
        };
        let spaces = &mut account.spaces;
        let tops: Vec<usize> = (0..spaces.len())
            .filter(|ix| spaces[*ix].level == 0)
            .collect();
        let Some(from) = tops.iter().position(|ix| spaces[*ix].id == *space) else {
            return;
        };
        let to = match up {
            true => from.checked_sub(1),
            false => Some(from + 1).filter(|to| *to < tops.len()),
        };
        let Some(to) = to else { return };
        // Shown at once; the backend lists them again after.
        spaces.swap(tops[from], tops[to]);
        let command = RoomCommand::MoveSpace {
            space: space.clone(),
            after: to.checked_sub(1).map(|ix| spaces[tops[ix]].id.clone()),
        };
        account.send(command);
        cx.notify();
    }

    pub fn open_conversation(&mut self, conversation: ConversationId, cx: &mut Context<Self>) {
        self.open_room(conversation, true, cx);
    }

    fn open_room(&mut self, conversation: ConversationId, show_main: bool, cx: &mut Context<Self>) {
        if self.active_conversation.as_ref() == Some(&conversation) {
            self.close_thread(cx);
            self.close_past(cx);
            return;
        }
        self.close_conversation(cx);
        let window_active = self.window_active && show_main;
        let Some(account_id) = self.active_account.clone() else {
            return;
        };
        let Some(account) = self.account_mut(&account_id) else {
            return;
        };
        account.send(ConversationCommand::OpenConversation(conversation.clone()));
        if window_active {
            account.send(ConversationCommand::MarkRead(conversation.clone()));
        }
        let shown = window_active.then(|| (account_id.clone(), conversation.clone()));
        let timeline = account.timelines.entry(conversation.clone());
        if account.protocol.capabilities().fresh_timelines {
            // Closing a Matrix room destroys its SDK timeline. Its replacement
            // starts with a fresh window, even after we reached the start.
            timeline.at_start = false;
            // The live timeline starts with only what sync delivered; fetch a
            // page of history so the view is not nearly empty.
            timeline.loading_older = true;
            account.send(ConversationCommand::LoadOlder(conversation.clone()));
        }
        if window_active && let Some(mut c) = account.conversations.get(&conversation).cloned() {
            c.unread = c.thread_unread.values().sum();
            // Reading it answers the mark the user put on it.
            if c.marked_unread {
                c.marked_unread = false;
                account.send(ConversationCommand::SetMarkedUnread {
                    conversation: conversation.clone(),
                    unread: false,
                });
            }
            account.conversations.upsert(c);
        }
        // Unless the window has focus, the conversation is marked read
        // once it does.
        self.marked_read = account
            .timelines
            .get(&conversation)
            .and_then(|t| {
                let mut newest = t.messages().iter().rev();
                newest.find(|m| m.kind != MessageKind::Change)
            })
            .filter(|_| window_active)
            .map(|m| m.id.clone());
        self.active_conversation = Some(conversation.clone());
        self.request_previews(&account_id, &conversation);
        if let Some((account, conversation)) = shown {
            self.dismiss_notification(&account, &conversation, None, cx);
        }
        cx.emit(ChatEvent::TimelineChanged(account_id, conversation));
        cx.notify();
    }

    /// Marks a conversation of the active account read without opening it.
    pub fn mark_conversation_read(&mut self, id: &ConversationId, cx: &mut Context<Self>) {
        let Some(account) = self.active() else {
            return;
        };
        let marked = account
            .conversations
            .get(id)
            .is_some_and(|c| c.marked_unread);
        if marked {
            account.send(ConversationCommand::SetMarkedUnread {
                conversation: id.clone(),
                unread: false,
            });
        }
        self.notification_mark_read(account.id.clone(), id.clone(), None, cx);
    }

    pub fn close_conversation(&mut self, cx: &mut Context<Self>) {
        self.set_typing(false);
        // The backend closes these with their conversation.
        self.thread = None;
        self.past = None;
        self.thread_list = None;
        self.revisions = None;
        if let (Some(conversation), Some(account)) =
            (self.active_conversation.take(), self.active_mut())
        {
            account.send(ConversationCommand::CloseConversation(conversation.clone()));
            // One the user is not in is there only while they read it.
            let known = account.conversations.get(&conversation);
            if known.is_some_and(|c| c.visit.is_some()) {
                account.conversations.remove(&conversation);
                account.timelines.remove(&conversation);
                account.rooms.details.remove(&conversation);
            }
        }
        self.pages.before = None;
        self.marked_read = None;
        self.files.previews.clear();
        self.files.asked_pictures.clear();
        self.files.uncovered.clear();
        self.files.downloads.clear();
        self.files.uploads.clear();
        self.search = None;
        cx.notify();
    }

    /// Sends a command about the open conversation to its account.
    fn send_to_open<C: Into<BackendCommand>>(&self, command: impl FnOnce(ConversationId) -> C) {
        if let (Some(account), Some(conversation)) = (self.active(), &self.active_conversation) {
            account.send(command(conversation.clone()));
        }
    }

    /// Looks up members of the open group conversation to mention.
    pub fn find_members(&mut self, query: String) {
        self.send_to_open(|conversation| RoomCommand::FindMembers {
            conversation,
            query,
        });
    }

    /// The members found in the open conversation for `query`, once the
    /// backend has answered.
    pub fn member_matches(&self, query: &str) -> &[Member] {
        self.active()
            .and_then(|account| account.rooms.member_matches.as_ref())
            .filter(|(conversation, found_for, _)| {
                Some(conversation) == self.active_conversation.as_ref() && found_for == query
            })
            .map_or(&[], |(_, _, members)| members.as_slice())
    }

    /// Asks for everyone in the open conversation, for its details.
    pub fn list_members(&mut self) {
        self.send_to_open(RoomCommand::ListMembers);
    }

    /// Everyone in the open conversation, once listed.
    pub fn open_members(&self) -> Option<&[Member]> {
        let conversation = self.active_conversation.as_ref()?;
        self.active()?
            .rooms
            .members
            .get(conversation)
            .map(Vec::as_slice)
    }

    /// Where the accounts and their secrets are kept.
    pub fn storage(&self) -> &Storage {
        &self.storage
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    /// The open conversation's encryption, if its protocol reports it.
    pub fn open_details(&self) -> Option<&ConversationDetails> {
        self.active()?
            .rooms
            .details
            .get(self.active_conversation.as_ref()?)
    }

    /// The open conversation's name.
    pub fn open_name(&self) -> Option<String> {
        let open = self.active_conversation.as_ref()?;
        let conversation = self.active()?.conversations.get(open)?;
        Some(conversation.name.clone())
    }

    /// What a link to the open conversation leads to, where there are such
    /// links: a room, or the person of a direct chat.
    pub fn link_to_open(&self) -> Option<ChatLink> {
        let account = self.active()?;
        let id = self.active_conversation.as_ref()?;
        let conversation = account.conversations.get(id)?;
        if !self.capabilities().makes_links {
            return None;
        }
        if conversation.kind == caelum_core::ConversationKind::Direct {
            let peer = conversation.peer.as_ref()?;
            return Some(ChatLink::Person(peer.user_id.clone()));
        }
        let details = self.open_details();
        let alias = details.and_then(|d| d.room.as_ref()?.main_alias.as_deref());
        let via = details.map_or(&[][..], |d| &d.via);
        Some(ChatLink::to_room(id, alias, via))
    }

    /// What a link to a message of the open conversation leads to, where
    /// there are such links and the server has it.
    pub fn link_to_message(&self, message: &Message) -> Option<ChatLink> {
        let id = self.active_conversation.as_ref()?;
        let event = message.event_id.as_deref()?;
        let via = self.open_details().map_or(&[][..], |d| &d.via);
        self.capabilities()
            .makes_links
            .then(|| ChatLink::to_message(id, event, via))
    }

    /// Whether the user can see what a message of the open conversation said
    /// before.
    pub fn has_history(&self, message: &Message) -> bool {
        self.capabilities().edit_history
            && message.edited
            && message.event_id.is_some()
            && message.kind != MessageKind::Redacted
    }

    /// Shows what a message of the open conversation said before, once the
    /// backend has it.
    pub fn show_revisions(&mut self, message: Message, cx: &mut Context<Self>) {
        let (Some(conversation), Some(event_id)) =
            (self.active_conversation.clone(), message.event_id.clone())
        else {
            return;
        };
        self.send_active(MessageCommand::ListRevisions {
            conversation: conversation.clone(),
            event_id,
        });
        self.revisions = Some(Revisions {
            conversation,
            message,
            listed: None,
        });
        cx.notify();
    }

    /// What the dialog about a message's edits shows, if it is open.
    pub fn open_revisions(&self) -> Option<&Revisions> {
        let open = self.active_conversation.as_ref();
        let shown = self.revisions.as_ref();
        shown.filter(|shown| open == Some(&shown.conversation))
    }

    pub fn close_revisions(&mut self, cx: &mut Context<Self>) {
        self.revisions = None;
        cx.notify();
    }

    pub fn invite(&mut self, address: String, reason: Option<String>) {
        self.send_to_open(|conversation| RoomCommand::Invite {
            conversation,
            address,
            reason,
        });
    }

    pub fn rename(&mut self, name: String) {
        self.send_to_open(|conversation| RoomCommand::Rename { conversation, name });
    }

    pub fn set_nickname(&mut self, nickname: String) {
        self.send_to_open(|conversation| RoomCommand::SetNickname {
            conversation,
            nickname,
        });
    }

    pub fn set_topic(&mut self, topic: String) {
        self.send_to_open(|conversation| RoomCommand::SetTopic {
            conversation,
            topic,
        });
    }

    pub fn remove_contact(&mut self) {
        self.send_to_open(AccountCommand::RemoveContact);
    }

    /// The open room's pinned messages, as far as they loaded.
    pub fn open_pinned(&self) -> &[Message] {
        self.active()
            .zip(self.active_conversation.as_ref())
            .and_then(|(account, id)| account.rooms.pinned.get(id))
            .map_or(&[], Vec::as_slice)
    }

    /// The latest notice of an account's server that the user did not hide,
    /// and the room it is in.
    pub fn server_notice<'a>(
        &self,
        account: &'a Account,
    ) -> Option<(&'a ConversationId, &'a Message)> {
        let hidden = self.display.hidden_notices.get(&account.id);
        let shows = |id: &String| hidden.is_none_or(|hidden| !hidden.contains(id));
        account
            .rooms
            .server_notices
            .iter()
            .flat_map(|(room, messages)| messages.iter().map(move |message| (room, message)))
            .filter(|(_, message)| message.event_id.as_ref().is_some_and(shows))
            .max_by_key(|(_, message)| message.timestamp_ms)
    }

    /// Hides a notice of the active account's server from the list, for good:
    /// it can hold for weeks, and the user has read it.
    pub fn hide_server_notice(&mut self, id: String, cx: &mut Context<Self>) {
        // More than a server has pinned at a time.
        const KEPT: usize = 32;
        let Some(account) = self.active_account.clone() else {
            return;
        };
        let hidden = self.display.hidden_notices.entry(account).or_default();
        hidden.retain(|other| *other != id);
        hidden.insert(0, id);
        hidden.truncate(KEPT);
        self.save_display();
        cx.notify();
    }

    /// Sends a command to the active account.
    pub fn send_active(&self, command: impl Into<BackendCommand>) {
        if let Some(account) = self.active() {
            account.send(command);
        }
    }

    /// Sends a command about the open conversation to its account.
    pub fn send_open<C: Into<BackendCommand>>(&self, command: impl FnOnce(ConversationId) -> C) {
        self.send_to_open(command);
    }

    /// Asks which rooms the user shares with a person (Matrix user ID),
    /// to show with the direct chat's details.
    pub fn list_mutual_rooms(&mut self, user: String) {
        if let Some(account) = self.active()
            && account.protocol.capabilities().mutual_rooms
        {
            account.send(AccountCommand::ListMutualRooms(user));
        }
    }

    /// Asks what the user may know of someone's account as an administrator
    /// of its server, to show with their details.
    pub fn look_up_server_account(&mut self, user: String) {
        if self.capabilities().server_accounts {
            self.send_active(AccountCommand::LookUpServerAccount(user));
        }
    }

    /// The rooms the user shares with a person, once listed, besides the
    /// open conversation; `None` until then, or where the server can't
    /// tell.
    pub fn mutual_rooms(&self, user: &str) -> Option<Vec<&Conversation>> {
        let account = self.active()?;
        let rooms = account.people.mutual_rooms.get(user)?.as_ref()?;
        Some(
            rooms
                .iter()
                .filter(|id| Some(*id) != self.active_conversation.as_ref())
                .filter_map(|id| account.conversations.get(id))
                .collect(),
        )
    }

    pub fn search_users(&mut self, query: String) {
        let query = query.trim().to_owned();
        let Some(account) = self.active_account.clone() else {
            return;
        };
        let Some(account) = self.account_mut(&account) else {
            return;
        };
        if !account.protocol.capabilities().user_directory {
            return;
        }
        if query.chars().count() < 2 {
            account.people.found = None;
            return;
        }
        if account
            .people
            .found
            .as_ref()
            .is_some_and(|(asked, _, _)| asked == &query)
        {
            return;
        }
        account.send(AccountCommand::SearchUsers(query));
    }

    /// The people the user directory found for `query`.
    pub fn user_matches(&self, query: &str) -> &[Member] {
        match self.active().and_then(|a| a.people.found.as_ref()) {
            Some((asked, users, _)) if asked == query.trim() => users,
            _ => &[],
        }
    }

    /// Marks the open conversation read when a message from someone else
    /// arrived since it was last marked.
    /// The window gained or lost focus. Regaining it marks what arrived in
    /// the open conversation meanwhile as read.
    pub fn set_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.window_active == active {
            return;
        }
        self.window_active = active;
        for account in &self.accounts {
            account.send(BackendCommand::SetInForeground(active));
        }
        if let (Some(account), Some(conversation)) = (
            self.active_account.clone(),
            self.active_conversation.clone(),
        ) {
            self.mark_new_messages_read(&account, &conversation);
            if active && self.thread_list.is_none() && !self.shows_past() {
                self.dismiss_notification(&account, &conversation, self.thread_root(), cx);
            }
        }
    }

    fn mark_new_messages_read(&mut self, account: &AccountId, conversation: &ConversationId) {
        if !self.window_active
            || self.shows_past()
            || self.thread_list.is_some()
            || self.active_account.as_ref() != Some(account)
            || self.active_conversation.as_ref() != Some(conversation)
        {
            return;
        }
        let Some(account) = self.account(account) else {
            return;
        };
        // Changes to the room are nothing to read.
        let written = |t: &'_ Timeline| {
            let mut newest = t.messages().iter().rev();
            newest.find(|m| m.kind != MessageKind::Change).cloned()
        };
        let Some(last) = self.active_timeline().and_then(written) else {
            return;
        };
        if last.own || self.marked_read.as_ref() == Some(&last.id) {
            return;
        }
        let id = last.id.clone();
        account.send(ConversationCommand::MarkRead(conversation.clone()));
        self.marked_read = Some(id);
    }

    pub fn load_older(&mut self, cx: &mut Context<Self>) {
        let Some(conversation) = self.active_conversation.clone() else {
            return;
        };
        let Some(account_id) = self.active_account.clone() else {
            return;
        };
        if let Some(past) = self.shown_past_mut() {
            if !past.timeline.at_start && !past.timeline.loading_older {
                past.timeline.loading_older = true;
                self.load_past(true);
                cx.notify();
            }
            return;
        }
        if let Some(thread) = &mut self.thread {
            if thread.timeline.at_start || thread.timeline.loading_older {
                return;
            }
            thread.timeline.loading_older = true;
            if let Some(account) = self.account(&account_id) {
                account.send(ThreadCommand::LoadOlderInThread(conversation));
            }
            cx.notify();
            return;
        }
        let Some(account) = self.account_mut(&account_id) else {
            return;
        };
        let timeline = account.timelines.entry(conversation.clone());
        if timeline.at_start || timeline.loading_older {
            return;
        }
        timeline.loading_older = true;
        account.send(ConversationCommand::LoadOlder(conversation));
        cx.notify();
    }

    /// What can be done with the messages of the open conversation.
    pub fn features(&self) -> Features {
        let all = self
            .active()
            .map_or(Features::NONE, |a| a.protocol.features());
        match self.visits() {
            // Only those in a room write there; anyone reads its threads.
            true => Features {
                threads: all.threads,
                ..Features::NONE
            },
            false => all,
        }
    }

    /// Whether the user follows the policy list in a room, where it is there
    /// to be one.
    pub fn follows_list(&self, room: &ConversationId) -> Option<bool> {
        let account = self.active()?;
        account.conversations.get(room).filter(|c| c.policy_list)?;
        let mut lists = account.privacy.policy_lists.as_ref()?.iter();
        Some(lists.any(|list| list.id == *room))
    }

    pub fn dismiss_error(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        cx.notify();
    }
}

#[cfg(test)]
impl ChatState {
    pub(crate) fn apply_test_event(
        &mut self,
        id: AccountId,
        event: BackendEvent,
        cx: &mut Context<Self>,
    ) {
        self.apply(id, event, cx);
        cx.notify();
    }
}
