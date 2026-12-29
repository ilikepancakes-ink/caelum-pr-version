// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What each event a backend reports does to the state.

use caelum_core::{
    AccountEvent, AccountId, AddressStep, BackendEvent, ConversationId, EncryptionEvent,
    KeysWhileAway, LinkPreviewResult, MediaEvent, ResetAuth, RoomEvent, Standing, TimelineEvent,
    VerificationStage,
};
use gpui::Context;

use super::{
    Account, Avatar, ChatEvent, ChatState, Connection, KeyFile, LinkPreview, Linking, Preview,
    RecoveryTask, ShownLink, ThreadList, WhileAway,
};

impl ChatState {
    pub(crate) fn apply(&mut self, id: AccountId, event: BackendEvent, cx: &mut Context<Self>) {
        let Some(account) = self.account_mut(&id) else {
            return;
        };
        let of = id.clone();
        match event {
            BackendEvent::Timeline(event) => self.apply_timeline(id, event, cx),
            BackendEvent::Room(event) => {
                let before = self.open_hides_pictures();
                self.apply_room(id, event, cx);
                self.follow_hidden_pictures(before);
            }
            BackendEvent::Media(event) => self.apply_media(id, event, cx),
            BackendEvent::Encryption(event) => self.apply_encryption(id, event),
            BackendEvent::Account(event) => self.apply_account(id, event, cx),
            BackendEvent::Call(event) => self.apply_call(id, event, cx),
            BackendEvent::Status(status) => {
                // An empty status means connected and up to date.
                if status.is_empty() && matches!(account.connection, Connection::Offline(_)) {
                    account.connection = Connection::Online;
                }
                account.status = status;
            }
            BackendEvent::LoggedIn { user_id } => {
                account.user_id = user_id;
                account.connection = Connection::Online;
                if account.signing_in {
                    account.signing_in = false;
                    self.close_conversation(cx);
                    self.active_account = Some(id.clone());
                    let replaces = self.account_mut(&id).and_then(|a| a.replaces.take());
                    if let Some(old) = replaces {
                        self.replace_account(&old, &id);
                    }
                    cx.emit(ChatEvent::LoginSucceeded(id));
                } else if account.ended.take().is_some() {
                    account.signing_in_again = false;
                    // The backend has started anew, with nothing open.
                    let open = self
                        .active_conversation
                        .clone()
                        .filter(|_| self.active_account.as_ref() == Some(&id));
                    if let Some(open) = open {
                        self.close_conversation(cx);
                        self.open_conversation(open, cx);
                    }
                    cx.emit(ChatEvent::LoginSucceeded(id));
                }
            }
            BackendEvent::SessionEnded(end) => {
                account.ended = Some(end);
                account.status = String::new();
                account.connection = Connection::Offline("signed out by the server".into());
            }
            BackendEvent::LoginFailed(reason) => {
                if account.signing_in {
                    self.remove_account(&id, cx);
                    cx.emit(ChatEvent::LoginFailed(reason));
                } else if account.ended.is_some() {
                    account.status = String::new();
                    // Unless the user gave up on it.
                    if std::mem::take(&mut account.signing_in_again) {
                        cx.emit(ChatEvent::LoginFailed(reason));
                    }
                } else {
                    account.connection = Connection::Offline(reason.clone());
                    self.error = Some(format!("{}: {reason}", account.user_id));
                }
            }
            BackendEvent::ContinueInBrowser(url) => {
                if account.is_signing_in() {
                    cx.emit(ChatEvent::ContinueInBrowser(url));
                }
            }
            BackendEvent::SignInCode(code) => {
                if account.is_signing_in() {
                    cx.emit(ChatEvent::SignInCode(code));
                }
            }
            BackendEvent::OpenLinkInEmail(address) => {
                if account.is_signing_in() {
                    cx.emit(ChatEvent::OpenLinkInEmail(address));
                }
            }
            BackendEvent::SignInQr(step) => {
                if account.signing_in {
                    cx.emit(ChatEvent::SignInQr(step));
                }
            }
            BackendEvent::Disconnected(reason) => account.connection = Connection::Offline(reason),
            BackendEvent::Error(message) => {
                // A failed verification start leaves its dialog waiting.
                if account.crypto.verification == Some(VerificationStage::Waiting) {
                    account.crypto.verification = None;
                }
                self.error = Some(message);
            }
            BackendEvent::LoggedOut => self.remove_account(&id, cx),
            BackendEvent::Notify(notification) => self.notify(id, notification, cx),
            BackendEvent::Done(text) => self.set_notice(text, cx),
        }
        self.follow_connection(&of, cx);
    }

    /// What happens in the messages of conversations and threads.
    fn apply_timeline(&mut self, id: AccountId, event: TimelineEvent, cx: &mut Context<Self>) {
        let active_conversation = self.active_conversation.clone();
        let is_active = self.active_account.as_ref() == Some(&id);
        let Some(account) = self.account_mut(&id) else {
            return;
        };
        match event {
            TimelineEvent::TimelineReset {
                conversation,
                messages,
            } => {
                account.request_pictures(&conversation, &messages);
                account
                    .timelines
                    .entry(conversation.clone())
                    .reset(messages);
                self.mark_new_messages_read(&id, &conversation);
                self.request_previews(&id, &conversation);
                cx.emit(ChatEvent::TimelineChanged(id, conversation));
            }
            TimelineEvent::MessagesUpserted {
                conversation,
                messages,
            } => {
                account.request_pictures(&conversation, &messages);
                account
                    .timelines
                    .entry(conversation.clone())
                    .upsert(messages);
                self.mark_new_messages_read(&id, &conversation);
                self.request_previews(&id, &conversation);
                cx.emit(ChatEvent::TimelineChanged(id, conversation));
            }
            TimelineEvent::ReadUpTo {
                conversation,
                thread,
                event_id,
            } => cx.emit(ChatEvent::ReadUpTo((id, conversation, thread), event_id)),
            TimelineEvent::Receipt {
                conversation,
                message_id,
                state,
            } => {
                let timeline = account.timelines.entry(conversation.clone());
                if timeline.apply_receipt(&message_id, state) {
                    if is_active && active_conversation.as_ref() == Some(&conversation) {
                        self.show_receipts_in_thread(&id, &conversation);
                    }
                    cx.emit(ChatEvent::TimelineChanged(id, conversation));
                }
            }
            TimelineEvent::Typing {
                conversation,
                users,
            } => account.timelines.entry(conversation).typing = users,
            TimelineEvent::ThreadList {
                conversation,
                entries,
                more,
                error,
            } => {
                if is_active
                    && active_conversation.as_ref() == Some(&conversation)
                    && self.thread_list.is_some()
                {
                    self.thread_list = Some(ThreadList {
                        entries,
                        loading: false,
                        more,
                        error,
                    });
                }
            }
            TimelineEvent::ThreadReset {
                conversation,
                root,
                messages,
            } => {
                let open = is_active && active_conversation.as_ref() == Some(&conversation);
                account.request_pictures(&conversation, &messages);
                if let Some(thread) = self.thread.as_mut().filter(|t| open && t.root == root) {
                    thread.timeline.reset(messages);
                    self.show_receipts_in_thread(&id, &conversation);
                    self.mark_new_messages_read(&id, &conversation);
                    self.request_previews(&id, &conversation);
                    cx.emit(ChatEvent::TimelineChanged(id, conversation));
                }
            }
            TimelineEvent::MessageFound {
                conversation,
                message,
                result,
            } => {
                if is_active {
                    cx.emit(ChatEvent::MessageFound(conversation, message, result));
                }
            }
            TimelineEvent::Revisions {
                conversation,
                message,
                result,
            } => {
                let Some(shown) = self.revisions.as_mut().filter(|shown| {
                    is_active
                        && shown.conversation == conversation
                        && shown.message.event_id.as_ref() == Some(&message)
                }) else {
                    return;
                };
                let own = shown.message.own;
                let texts = || {
                    let said = result.iter().flatten();
                    said.filter_map(|said| said.formatted.as_ref())
                };
                let keys: Vec<String> = texts()
                    .flat_map(|rich| rich.emoticon_keys().cloned())
                    .collect();
                let pictures: Vec<String> = texts()
                    .flat_map(|rich| rich.picture_keys().cloned())
                    .collect();
                shown.listed = Some(result);
                if let Some(account) = self.account_mut(&id)
                    && (own || !account.hides_pictures(&conversation))
                {
                    account.request_images(&keys);
                    account.request_text_pictures(&pictures);
                }
            }
            TimelineEvent::HistoryPageFinished {
                conversation,
                thread,
                error,
            } => {
                let timeline = match thread {
                    Some(root) => self
                        .thread
                        .as_mut()
                        .filter(|t| {
                            is_active
                                && active_conversation.as_ref() == Some(&conversation)
                                && t.root == root
                        })
                        .map(|t| &mut t.timeline),
                    None => Some(account.timelines.entry(conversation.clone())),
                };
                if let Some(timeline) = timeline {
                    timeline.loading_older = false;
                    if let Some(error) = error {
                        self.error = Some(error);
                    }
                    cx.emit(ChatEvent::TimelineChanged(id, conversation));
                }
            }
            TimelineEvent::ThreadExhausted { conversation, root } => {
                let open = is_active && active_conversation.as_ref() == Some(&conversation);
                if let Some(thread) = self.thread.as_mut().filter(|t| open && t.root == root) {
                    thread.timeline.at_start = true;
                    thread.timeline.loading_older = false;
                    cx.emit(ChatEvent::TimelineChanged(id, conversation));
                }
            }
            TimelineEvent::ThreadFollowed {
                conversation,
                root,
                followed,
            } => {
                let open = is_active && active_conversation.as_ref() == Some(&conversation);
                if let Some(thread) = self.thread.as_mut().filter(|t| open && t.root == root) {
                    thread.followed = Some(followed);
                }
            }
            TimelineEvent::PastReset {
                conversation,
                thread,
                from_ms,
                messages,
            } => {
                account.request_pictures(&conversation, &messages);
                self.past_reset((id, conversation, thread), from_ms, messages, cx);
            }
            TimelineEvent::PastFailed {
                conversation,
                thread,
                from_ms,
                reason,
            } => self.past_failed(&(id, conversation, thread), from_ms, reason, cx),
            TimelineEvent::PastPage {
                conversation,
                thread,
                older,
                end,
                error,
            } => self.past_page((id, conversation, thread), older, end, error, cx),
            TimelineEvent::LiveShares(shares) => account.rooms.live_shares = shares,
            TimelineEvent::UnreadThreads { conversation, any } => {
                match any {
                    true => account.rooms.unread_threads.insert(conversation),
                    false => account.rooms.unread_threads.remove(&conversation),
                };
            }
            TimelineEvent::HistoryExhausted(conversation) => {
                let timeline = account.timelines.entry(conversation.clone());
                timeline.at_start = true;
                timeline.loading_older = false;
                cx.emit(ChatEvent::TimelineChanged(id, conversation));
            }
            TimelineEvent::SearchResults {
                conversation,
                query,
                messages,
                note,
                done,
                error,
            } => {
                let open = is_active && active_conversation.as_ref() == Some(&conversation);
                if let Some(search) = self.search.as_mut().filter(|s| open && s.query == query) {
                    search.messages = messages;
                    search.note = note;
                    search.error = error;
                    search.loading = !done;
                }
            }
            TimelineEvent::SearchedFurther {
                conversation,
                query,
                messages,
                back_to_ms,
                whole,
                done,
                error,
            } => {
                let open = is_active && active_conversation.as_ref() == Some(&conversation);
                if let Some(search) = self
                    .search
                    .as_mut()
                    .filter(|s| open && s.further && s.query == query)
                {
                    for message in messages {
                        if search.messages.iter().all(|m| m.id != message.id) {
                            search.messages.push(message);
                        }
                    }
                    search
                        .messages
                        .sort_by_key(|m| std::cmp::Reverse(m.timestamp_ms));
                    search.back_to_ms = back_to_ms.or(search.back_to_ms);
                    search.whole |= whole;
                    search.further = !done;
                    search.error = error;
                }
            }
        }
    }

    /// Changes to the conversation list, and to what is known about conversations.
    fn apply_room(&mut self, id: AccountId, event: RoomEvent, cx: &mut Context<Self>) {
        let active_conversation = self.active_conversation.clone();
        let is_active = self.active_account.as_ref() == Some(&id);
        let Some(account) = self.account_mut(&id) else {
            return;
        };
        match event {
            RoomEvent::ConversationsReset(list) => {
                account.connection = Connection::Online;
                let outside = outside(account);
                let read = read_since(account, &list);
                account.request_avatars(list.iter().filter_map(|c| c.avatar.as_ref()));
                // The room the user reads without being in it is not one of
                // those the server lists.
                let visited = account.conversations.items().iter();
                let visited = visited.filter(|c| c.visit.is_some()).cloned();
                let mut visited: Vec<_> = visited.collect();
                visited.retain(|c| !list.iter().any(|listed| listed.id == c.id));
                account.conversations.reset(list);
                for visited in visited {
                    account.conversations.upsert(visited);
                }
                for (conversation, thread) in read {
                    self.dismiss_notification(&id, &conversation, thread, cx);
                }
                self.joined_from_outside(&id, outside);
                self.open_ready_conversation(cx);
            }
            RoomEvent::ConversationReady(conversation) => {
                self.opening.when_listed = Some((id.clone(), conversation, None));
                self.opening.message = self.opening.after_joining.take();
                self.open_ready_conversation(cx);
                cx.emit(ChatEvent::ConversationReady(id));
            }
            RoomEvent::NotReady(why) => cx.emit(ChatEvent::NotReady(id, why)),
            RoomEvent::ConversationUpserted(mut conversation) => {
                if is_active && active_conversation.as_ref() == Some(&conversation.id) {
                    conversation.unread = conversation.thread_unread.values().sum();
                }
                let outside = outside(account);
                let read = read_since(account, std::slice::from_ref(&conversation));
                account.request_avatars(conversation.avatar.as_ref());
                account.conversations.upsert(conversation);
                for (conversation, thread) in read {
                    self.dismiss_notification(&id, &conversation, thread, cx);
                }
                self.joined_from_outside(&id, outside);
                self.open_ready_conversation(cx);
            }
            RoomEvent::ConversationRemoved(conversation) => {
                account.conversations.remove(&conversation);
                if is_active && active_conversation.as_ref() == Some(&conversation) {
                    self.active_conversation = None;
                }
            }
            RoomEvent::Details(details) => {
                account
                    .rooms
                    .details
                    .insert(details.conversation.clone(), *details);
            }
            RoomEvent::MemberMatches {
                conversation,
                query,
                members,
            } => account.rooms.member_matches = Some((conversation, query, members)),
            RoomEvent::Members {
                conversation,
                members,
            } => {
                // Their pictures are asked for as they show.
                account.rooms.members.insert(conversation, members);
            }
            RoomEvent::Spaces(spaces) => {
                account.request_avatars(spaces.iter().filter_map(|s| s.avatar.as_ref()));
                account.spaces = spaces;
                if is_active
                    && let Some(space) = &self.space
                    && !self
                        .active()
                        .is_some_and(|a| a.spaces.iter().any(|s| &s.id == space))
                {
                    self.space = None;
                }
                self.open_ready_conversation(cx);
            }
            RoomEvent::SettingsForm {
                conversation,
                result,
            } => {
                if let Some(form) = self
                    .pages
                    .room_form
                    .as_mut()
                    .filter(|f| is_active && f.conversation == conversation && f.form.is_none())
                {
                    form.form = Some(result);
                }
            }
            RoomEvent::SettingsSaved {
                conversation,
                result,
            } => {
                let open = self
                    .pages
                    .room_form
                    .as_mut()
                    .filter(|f| is_active && f.conversation == conversation);
                match (open, result) {
                    (Some(form), Err(error)) => {
                        form.saving = false;
                        form.error = Some(error);
                    }
                    (Some(_), Ok(())) => self.pages.room_form = None,
                    // Closed meanwhile: only trouble is worth telling.
                    (None, Err(error)) => {
                        self.set_notice(format!("The settings were not saved: {error}"), cx)
                    }
                    (None, Ok(())) => {}
                }
            }
            RoomEvent::RoomPreview { target, result } => {
                let joined = result.as_ref().ok().and_then(|preview| {
                    account.request_avatars(preview.room.avatar.as_ref());
                    account.is_in(preview).then(|| preview.room.id.clone())
                });
                if let Some(previewed) = self
                    .pages
                    .previewed
                    .as_mut()
                    .filter(|p| is_active && p.target == target)
                {
                    previewed.result = Some(result);
                    if let Some(room) = joined.filter(|_| previewed.linked) {
                        let message = previewed.message.take();
                        self.pages.previewed = None;
                        cx.emit(ChatEvent::RoomLinked(room, message));
                    }
                }
            }
            RoomEvent::SpaceRooms {
                space,
                rooms,
                more,
                error,
            } => {
                account.request_avatars(rooms.iter().filter_map(|r| r.avatar.as_ref()));
                if let Some(listing) = self
                    .pages
                    .space_rooms
                    .as_mut()
                    .filter(|l| is_active && l.space == space)
                {
                    listing.rooms = rooms;
                    listing.more = more;
                    listing.error = error;
                    listing.loading = false;
                }
            }
            RoomEvent::Pinned {
                conversation,
                messages,
            } => {
                account.rooms.pinned.insert(conversation, messages);
            }
            RoomEvent::ServerNotices {
                conversation,
                messages,
            } => {
                account.rooms.server_notices.insert(conversation, messages);
            }
            RoomEvent::PublicRooms {
                server,
                query,
                network,
                rooms,
                more,
                error,
            } => {
                account.request_avatars(rooms.iter().filter_map(|r| r.avatar.as_ref()));
                if let Some(directory) = self.pages.directory.as_mut().filter(|d| {
                    is_active && d.server == server && d.query == query && d.network == network
                }) {
                    directory.rooms = rooms;
                    directory.more = more;
                    directory.error = error;
                    directory.loading = false;
                }
            }
            RoomEvent::Networks(networks) => account.networks = networks,
        }
    }

    /// Pictures, files and link previews that came in.
    fn apply_media(&mut self, id: AccountId, event: MediaEvent, cx: &mut Context<Self>) {
        let active_conversation = self.active_conversation.clone();
        let is_active = self.active_account.as_ref() == Some(&id);
        let Some(account) = self.account_mut(&id) else {
            return;
        };
        match event {
            MediaEvent::Media {
                conversation,
                message_id,
                whole,
                result,
                ..
            } => {
                let open = is_active && active_conversation.as_ref() == Some(&conversation);
                if open {
                    self.files.downloads.remove(&message_id);
                }
                if open && self.files.previews.contains_key(&message_id) {
                    let preview = match result.map(Preview::decode) {
                        Ok(Preview::Ready { image, size, .. }) => {
                            Preview::Ready { image, size, whole }
                        }
                        Ok(preview) => preview,
                        Err(reason) => Preview::Failed(reason),
                    };
                    self.files.previews.insert(message_id.clone(), preview);
                    cx.emit(ChatEvent::PreviewChanged(id, conversation, message_id));
                }
            }
            MediaEvent::DownloadProgress {
                conversation,
                message_id,
                received,
                total,
            } => {
                if is_active && active_conversation.as_ref() == Some(&conversation) {
                    self.files.downloads.insert(message_id, (received, total));
                }
            }
            MediaEvent::UploadProgress {
                conversation,
                message_id,
                sent,
                total,
            } => {
                if is_active && active_conversation.as_ref() == Some(&conversation) {
                    if sent < total {
                        self.files.uploads.insert(message_id, (sent, total));
                    } else {
                        // Now the server has to take it.
                        self.files.uploads.remove(&message_id);
                    }
                }
            }
            MediaEvent::Arriving { path, file } => cx.emit(ChatEvent::Arriving(path, file)),
            MediaEvent::Saved(path) => {
                self.save_ended(&path);
                cx.emit(ChatEvent::Saved(path));
            }
            MediaEvent::SaveFailed { path, error } => {
                self.save_ended(&path);
                self.error = Some(error);
                cx.emit(ChatEvent::SaveFailed(path));
            }
            MediaEvent::Avatar { key, result } => {
                let avatar = match result.map(Preview::decode) {
                    Ok(Preview::Ready { image, .. }) => Avatar::Ready(image),
                    _ => Avatar::Failed,
                };
                account.pictures.asked.borrow_mut().remove(&key);
                account.pictures.known.insert(key.clone(), avatar);
                // A text without its picture is as tall as its words.
                cx.emit(ChatEvent::TextPictureLoaded(key));
            }
            MediaEvent::LinkPreview {
                conversation,
                url,
                source,
                result,
            } => {
                let preview = match result {
                    LinkPreviewResult::Ready(page) => LinkPreview::Ready {
                        url: page.url,
                        title: page.title,
                        description: page.description,
                        site: page.site,
                        image: page.image.and_then(|bytes| match Preview::decode(bytes) {
                            Preview::Ready { image, .. } => Some(image),
                            _ => None,
                        }),
                    },
                    LinkPreviewResult::AskFirst => LinkPreview::AskFirst,
                    LinkPreviewResult::Nothing => LinkPreview::None,
                    LinkPreviewResult::Failed(reason) => {
                        log::debug!("link preview of {url}: {reason}");
                        LinkPreview::None
                    }
                };
                let link = ShownLink { url, source };
                self.link_previews
                    .insert((id.clone(), conversation.clone(), link.clone()), preview);
                cx.emit(ChatEvent::LinkPreviewChanged(id, conversation, link));
            }
            MediaEvent::ImagePacks {
                conversation,
                packs,
                can_create,
            } => {
                if can_create {
                    account.packs.can_make.insert(conversation.clone());
                } else {
                    account.packs.can_make.remove(&conversation);
                }
                account.request_images(packs.iter().flat_map(|pack| {
                    pack.avatar
                        .iter()
                        .chain(pack.images.iter().map(|image| &image.key))
                }));
                let adding = account.packs.adding.as_ref();
                let added = packs
                    .iter()
                    .find(|pack| Some(&pack.id) == adding)
                    .map(|pack| pack.name.clone());
                account.packs.listed.insert(conversation, packs);
                if let Some(name) = added {
                    account.packs.adding = None;
                    self.set_notice(format!("Added “{name}” to your stickers."), cx);
                }
            }
            MediaEvent::PackReplaced { from, to } => {
                // Changed back, it has an id it had before.
                account.packs.replaced.remove(&to);
                account.packs.replaced.insert(from, to);
            }
            MediaEvent::PackFailed(reason) => {
                self.error = Some(format!("Could not change the pack: {reason}"));
            }
        }
    }

    /// Encryption, verification and recovery.
    fn apply_encryption(&mut self, id: AccountId, event: EncryptionEvent) {
        let Some(account) = self.account_mut(&id) else {
            return;
        };
        match event {
            EncryptionEvent::CanGrantLogin(ways) => account.crypto.grant_ways = ways,
            EncryptionEvent::LoginGrant(stage) => {
                if matches!(account.crypto.recovery, RecoveryTask::Grant(_)) {
                    account.crypto.recovery = RecoveryTask::Grant(stage);
                }
            }
            EncryptionEvent::Encryption(status) => account.crypto.status = Some(status),
            EncryptionEvent::Security(security) => {
                account
                    .rooms
                    .security
                    .insert(security.conversation.clone(), security);
            }
            EncryptionEvent::KeysWhileAway(state) => {
                let before = account.crypto.while_away.take().unwrap_or_default();
                account.crypto.while_away = Some(WhileAway {
                    on: match &state {
                        KeysWhileAway::On => true,
                        KeysWhileAway::Off => false,
                        KeysWhileAway::Failed(_) => before.on,
                    },
                    busy: false,
                    failed: match state {
                        KeysWhileAway::Failed(reason) => Some(reason),
                        _ => None,
                    },
                });
            }
            EncryptionEvent::VerificationWith(peer) => account.crypto.verification_with = peer,
            EncryptionEvent::Verification(stage) => {
                // The end of a flow the user already closed needs no dialog.
                if !(stage.is_finished() && account.crypto.verification.is_none()) {
                    account.crypto.verification = Some(stage);
                }
            }
            EncryptionEvent::RecoveryKey(key) => {
                account.crypto.recovery = RecoveryTask::NewKey(key)
            }
            EncryptionEvent::RecoveryUnlocked => account.crypto.recovery = RecoveryTask::Unlocked,
            EncryptionEvent::RecoveryFailed(reason) => {
                account.crypto.recovery = RecoveryTask::Failed(reason)
            }
            EncryptionEvent::KeysExported(result) => {
                account.crypto.key_file = Some(KeyFile::Exported(result));
            }
            EncryptionEvent::KeysImported(result) => {
                account.crypto.key_file = Some(KeyFile::Imported(result));
            }
            EncryptionEvent::ResetNeeds(ResetAuth::Password { retry }) => {
                account.crypto.recovery = RecoveryTask::ResetPassword { retry }
            }
            EncryptionEvent::ResetNeeds(ResetAuth::Approve(url)) => {
                account.crypto.recovery = RecoveryTask::ResetApproval(url)
            }
            EncryptionEvent::IdentityChanges {
                conversation,
                changes,
            } => {
                if changes.is_empty() {
                    account.rooms.identity_changes.remove(&conversation);
                } else {
                    account.rooms.identity_changes.insert(conversation, changes);
                }
            }
        }
    }

    /// The user's account, its sessions and the people it knows.
    fn apply_account(&mut self, id: AccountId, event: AccountEvent, cx: &mut Context<Self>) {
        let Some(account) = self.account_mut(&id) else {
            return;
        };
        match event {
            AccountEvent::OwnAvatar(key) => {
                account.request_avatars(key.as_ref());
                account.profile.avatar = key;
            }
            AccountEvent::OwnName(name) => {
                account.profile.name = name.filter(|n| !n.trim().is_empty());
            }
            AccountEvent::PushKey(key) => cx.emit(ChatEvent::PushKey(id, key)),
            AccountEvent::UserMatches {
                query,
                users,
                error,
            } => {
                account.request_avatars(users.iter().filter_map(|u| u.avatar.as_ref()));
                account.people.found = Some((query, users, error));
            }
            AccountEvent::Devices(devices) => {
                account.login.devices = Some(devices);
                account.login.sign_out_needs = None;
            }
            AccountEvent::SignOutNeeds(auth) => account.login.sign_out_needs = Some(auth),
            AccountEvent::IgnoredUsers(users) => account.privacy.ignored = users,
            AccountEvent::MutualRooms { user, rooms } => {
                account.people.mutual_rooms.insert(user, rooms);
            }
            AccountEvent::ServerAccount {
                user,
                account: found,
            } => {
                account.people.server_accounts.insert(user, found);
            }
            AccountEvent::OwnPresence(presence) => account.profile.presence = Some(presence),
            AccountEvent::TimeZone(zone) => account.profile.time_zone = Some(zone),
            AccountEvent::SharesCalls(shares) => account.profile.shares_calls = Some(shares),
            AccountEvent::RecentEmoji(emoji) => account.recent_emoji = emoji,
            AccountEvent::NotifyDefaults(defaults) => account.notify_defaults = Some(defaults),
            AccountEvent::Addresses(addresses) => account.login.addresses = Some(addresses),
            AccountEvent::AddressStep(step) => match step {
                AddressStep::Confirm { address, code } => {
                    account.login.linking = Linking::Confirm {
                        address,
                        code,
                        working: false,
                        error: None,
                    };
                }
                AddressStep::Failed(reason) => account.login.linking.failed(reason),
                AddressStep::Done => account.login.linking = Linking::default(),
            },
            AccountEvent::PrivateReceipts(private) => account.privacy.private_receipts = private,
            AccountEvent::Receipts(receipts) => account.privacy.receipts = Some(receipts),
            AccountEvent::LoadsHistory(on) => account.loads_history = on,
            AccountEvent::VerifiedOnly(on) => account.crypto.verified_only = on,
            AccountEvent::Standing(standing) => {
                account.standing = standing;
                // Its administrators are who can change that.
                if standing != Standing::Good {
                    self.find_support(&id);
                }
            }
            AccountEvent::Support(support) => account.support = Some(support),
            AccountEvent::InviteRules(rules) => account.privacy.invite_rules = Some(rules),
            AccountEvent::PolicyLists(lists) => account.privacy.policy_lists = Some(lists),
            AccountEvent::MediaPreviews(chosen) => account.privacy.media_previews = Some(chosen),
            AccountEvent::AccountPage(page) => account.login.page = Some(page),
            AccountEvent::OpenPage(url) => account.login.open_page = Some(url),
            AccountEvent::PasswordChanged(result) => account.login.password_changed = Some(result),
            AccountEvent::DeleteFailed(reason) => account.login.delete_failed = Some(reason),
        }
    }
}

/// Reading one thread elsewhere can leave the rest of its room unread.
fn read_since(
    account: &Account,
    updated: &[caelum_core::Conversation],
) -> Vec<(ConversationId, Option<String>)> {
    let mut read = Vec::new();
    for c in updated {
        let Some(old) = account.conversations.get(&c.id) else {
            continue;
        };
        for thread in caelum_core::read_between(old, c) {
            read.push((c.id.clone(), thread));
        }
    }
    read
}

/// The conversations the user is not in: invited, waiting to be let in, or
/// only reading.
fn outside(account: &Account) -> Vec<ConversationId> {
    account
        .conversations
        .items()
        .iter()
        .filter(|c| !c.joined())
        .map(|c| c.id.clone())
        .collect()
}
