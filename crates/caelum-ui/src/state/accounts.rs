// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Signing accounts in and out, and what the user changes about one.

use caelum_core::{
    AccountCommand, AccountId, BackendCommand, BackendTask, LoginRequest, Protocol, SessionEnd,
    StartMode, account_channels,
};
use gpui::Context;

use super::{
    Account, ChatEvent, ChatState, Connection, LOST_FOR_LONG, ListFilter, Lost, prefs::Kept,
};

impl ChatState {
    /// Starts signing in a new account. Progress arrives as `ChatEvent`s.
    pub fn sign_in(&mut self, request: LoginRequest, cx: &mut Context<Self>) {
        let id = AccountId::generate(request.protocol);
        let protocol = request.protocol;
        let user = request.user.trim().to_owned();
        self.start(id, protocol, user, StartMode::Login(request));
        cx.notify();
    }

    pub fn sign_in_with_qr(&mut self, code: Vec<u8>, cx: &mut Context<Self>) {
        let protocol = caelum_core::app().protocol;
        let id = AccountId::generate(protocol);
        self.start(id, protocol, String::new(), StartMode::QrLogin(code));
        cx.notify();
    }

    /// Signs in to an account whose session the server ended: as the same
    /// device if it kept that, and else as a new one, which takes the
    /// account's place once it is signed in. One out of a backup has no
    /// device yet, and signs in as it is.
    pub fn sign_in_again(
        &mut self,
        id: &AccountId,
        mut request: LoginRequest,
        cx: &mut Context<Self>,
    ) {
        let Some(account) = self.account_mut(id) else {
            return;
        };
        match account.ended {
            Some(SessionEnd::DeviceKept | SessionEnd::NotSignedInYet) => {
                account.signing_in_again = true;
                account.send(BackendCommand::SignInAgain(request));
            }
            Some(SessionEnd::DeviceRemoved) => {
                let accounts = self.storage.load_accounts();
                if let Some(stored) = accounts.into_iter().find(|a| &a.id == id) {
                    request.server = stored.server;
                }
                self.sign_in(request, cx);
                if let Some(new) = self.accounts.last_mut() {
                    new.replaces = Some(id.clone());
                }
            }
            None => {}
        }
        cx.notify();
    }

    /// Puts `new` in the place of `old`, if both are of the same user.
    pub(super) fn replace_account(&mut self, old: &AccountId, new: &AccountId) {
        let user = |id| self.account(id).map(|a| a.user_id.as_str());
        if user(old) != user(new) {
            return;
        }
        self.drafts.move_account(old, new);
        let color = self.display.account_colors.remove(old);
        let hidden = self.display.hidden_notices.remove(old);
        if color.is_some() || hidden.is_some() {
            let colors = &mut self.display.account_colors;
            colors.extend(color.map(|color| (new.clone(), color)));
            let notices = &mut self.display.hidden_notices;
            notices.extend(hidden.map(|hidden| (new.clone(), hidden)));
            self.save_display();
        }
        // Its backend removes what it had here.
        if let Some(old) = self.account(old) {
            old.send(BackendCommand::Logout);
        }
    }

    /// Passes on the digits that the device which scanned the sign-in code
    /// shows.
    pub fn sign_in_digits(&mut self, digits: u8) {
        for account in self.accounts.iter().filter(|a| a.signing_in) {
            account.send(BackendCommand::SignInDigits(digits));
        }
    }

    /// Brings back the accounts of a backup, each as a new device, and starts
    /// them. Returns what to tell the user.
    pub fn restore_backup(
        &mut self,
        file: &[u8],
        passphrase: &str,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<String> {
        let first = self.storage.load_accounts().is_empty();
        let restored = caelum_core::backup::restore(&self.storage, file, passphrase)?;
        if first {
            let kept = Kept::load(&self.storage, cx);
            self.drafts = kept.drafts;
            self.emoji_prefs = kept.emoji_prefs;
            self.display = kept.display;
        }
        let mut said = Vec::new();
        let names = |accounts: Vec<&str>| accounts.join(", ");
        if !restored.accounts.is_empty() {
            let users = restored.accounts.iter().map(|a| a.user_id.as_str());
            said.push(format!("Restored {}.", names(users.collect())));
        }
        if !restored.skipped.is_empty() {
            let users = restored.skipped.iter().map(String::as_str);
            said.push(format!("Already signed in: {}.", names(users.collect())));
        }
        if said.is_empty() {
            said.push("There are no accounts in that backup.".into());
        }
        let opened = restored.accounts.first().map(|a| a.id.clone());
        for account in restored.accounts {
            self.start(
                account.id,
                account.protocol,
                account.user_id,
                StartMode::Restore,
            );
        }
        if let Some(id) = opened {
            self.close_conversation(cx);
            self.active_account = Some(id.clone());
            cx.emit(ChatEvent::LoginSucceeded(id));
        }
        cx.notify();
        Ok(said.join(" "))
    }

    /// Stops the sign-in in progress, if any.
    pub fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        let pending: Vec<AccountId> = self
            .accounts
            .iter()
            .filter(|a| a.signing_in)
            .map(|a| a.id.clone())
            .collect();
        for id in pending {
            if let Some(account) = self.account(&id) {
                // The server may have taken the sign-in already.
                account.send(BackendCommand::Logout);
            }
            self.remove_account(&id, cx);
        }
        for account in self.accounts.iter_mut().filter(|a| a.signing_in_again) {
            account.signing_in_again = false;
            account.send(BackendCommand::CancelSignIn);
        }
        cx.notify();
    }

    pub(super) fn start(
        &mut self,
        id: AccountId,
        protocol: Protocol,
        user_id: String,
        mode: StartMode,
    ) {
        let signing_in = !matches!(mode, StartMode::Restore);
        let (handle, mut ctx) =
            account_channels(id.clone(), mode, self.events.clone(), self.storage.clone());
        ctx.can_scan_qr = self.device.can_scan_qr.clone();
        ctx.follow_location = self.device.follow_location.clone();
        ctx.read_still = self.device.read_still.clone();
        let task = self.runtime.spawn(caelum_core::run_account(ctx));
        if !self.window_active {
            handle.send(BackendCommand::SetInForeground(false));
        }
        let mut account = Account::new(id, protocol, user_id, handle);
        account.signing_in = signing_in;
        account.task = Some(task);
        self.accounts.push(account);
    }

    /// Notes when an account's connection is lost and back.
    pub(super) fn follow_connection(&mut self, id: &AccountId, cx: &mut Context<Self>) {
        let Some(account) = self.account_mut(id) else {
            return;
        };
        let lost = matches!(account.connection, Connection::Offline(_)) && account.ended.is_none();
        if lost == account.lost.is_some() {
            return;
        }
        let id = id.clone();
        account.lost = lost.then(|| Lost {
            for_long: false,
            _wait: cx.spawn(async move |this, cx| {
                cx.background_executor().timer(LOST_FOR_LONG).await;
                let _ = this.update(cx, |chat, cx| {
                    let lost = chat.account_mut(&id).and_then(|a| a.lost.as_mut());
                    if let Some(lost) = lost {
                        lost.for_long = true;
                        cx.notify();
                    }
                });
            }),
        });
    }

    /// The active account has been offline for a while.
    #[cfg(any(test, feature = "demo"))]
    pub fn demo_offline(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_account.clone() else {
            return;
        };
        let why = "the server cannot be reached".to_owned();
        self.apply(id.clone(), caelum_core::BackendEvent::Disconnected(why), cx);
        if let Some(lost) = self.account_mut(&id).and_then(|a| a.lost.as_mut()) {
            lost.for_long = true;
        }
        cx.notify();
    }

    pub fn select_account(&mut self, id: AccountId, cx: &mut Context<Self>) {
        if self.active_account.as_ref() != Some(&id) {
            self.close_conversation(cx);
            self.active_account = Some(id);
            self.space = None;
            self.pages.space_rooms = None;
            self.pages.previewed = None;
            self.pages.previewed_person = None;
            self.pages.room_form = None;
            self.pages.directory = None;
            self.pages.before = None;
            self.list_filter = ListFilter::All;
            cx.notify();
        }
    }

    /// Lists the sessions of an account, afresh.
    pub fn list_devices(&mut self, account: &AccountId, cx: &mut Context<Self>) {
        if let Some(account) = self.account_mut(account) {
            account.login.devices = None;
            account.login.sign_out_needs = None;
            account.send(AccountCommand::ListDevices);
        }
        cx.notify();
    }

    /// Lists the addresses linked to an account, afresh.
    pub fn list_addresses(&mut self, account: &AccountId) {
        if let Some(account) = self.account_mut(account)
            && account.protocol.capabilities().linked_addresses
            // Else the server's page has them.
            && !matches!(account.login.page, Some(Some(_)))
        {
            account.send(AccountCommand::ListAddresses);
        }
    }

    /// Asks an account's server whom to turn to about it.
    pub fn find_support(&mut self, account: &AccountId) {
        if let Some(account) = self.account(account)
            && account.protocol.capabilities().support_contacts
        {
            account.send(AccountCommand::FindSupport);
        }
    }

    /// Asks the server to link an address, or goes on with that.
    pub fn link_address(&mut self, account: &AccountId, command: AccountCommand) {
        if let Some(account) = self.account_mut(account) {
            account.login.linking.asked();
            account.send(command);
        }
    }

    /// Why an address cannot be linked, before asking the server.
    pub fn linking_failed(&mut self, account: &AccountId, reason: &str) {
        if let Some(account) = self.account_mut(account) {
            account.login.linking.failed(reason.to_owned());
        }
    }

    /// The page the backend asked to open for the account, once.
    pub fn take_open_page(&mut self, account: &AccountId) -> Option<String> {
        self.account_mut(account)?.login.open_page.take()
    }

    /// Forgets how the last password change and account deletion went.
    pub fn clear_account_results(&mut self, account: &AccountId) {
        if let Some(account) = self.account_mut(account) {
            account.login.password_changed = None;
            account.login.delete_failed = None;
            account.crypto.key_file = None;
        }
    }

    /// Forgets that signing sessions out waits for the password or the
    /// browser.
    pub fn cancel_sign_out(&mut self, account: &AccountId, cx: &mut Context<Self>) {
        if let Some(account) = self.account_mut(account) {
            account.login.sign_out_needs = None;
        }
        cx.notify();
    }

    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        if let Some(account) = self.active() {
            account.send(BackendCommand::Logout);
        }
        cx.notify();
    }

    pub(super) fn remove_account(&mut self, id: &AccountId, cx: &mut Context<Self>) {
        self.forget_calls(id, cx);
        self.notified.retain(|(account, conversation, thread)| {
            if account == id {
                cx.emit(ChatEvent::DismissNotification(
                    account.clone(),
                    conversation.clone(),
                    thread.clone(),
                ));
            }
            account != id
        });
        self.accounts.retain(|a| &a.id != id);
        self.drafts.remove_account(id);
        let color = self.display.account_colors.remove(id);
        let hidden = self.display.hidden_notices.remove(id);
        if color.is_some() || hidden.is_some() {
            self.save_display();
        }
        self.link_previews
            .retain(|(account, _, _), _| account != id);
        if self.active_account.as_ref() == Some(id) {
            let next = self.signed_in().next().map(|a| a.id.clone());
            self.active_account = next;
            self.active_conversation = None;
            self.pages.space_rooms = None;
            self.pages.directory = None;
            self.pages.before = None;
        }
    }

    /// Stops all backends but keeps their sessions, for app exit. The future
    /// resolves once every backend has finished stopping.
    pub fn shutdown(&mut self) -> impl Future<Output = ()> + use<> {
        let tasks: Vec<BackendTask> = self
            .accounts
            .iter_mut()
            .filter_map(|account| {
                account.send(BackendCommand::Shutdown);
                account.task.take()
            })
            .collect();
        // The tasks stop concurrently; this only waits for the slowest.
        async move {
            for task in tasks {
                task.finished().await;
            }
        }
    }

    /// Adds an account with no backend and feeds it canned events.
    /// Feeds one canned event to the first account of `protocol`.
    #[cfg(any(test, feature = "demo"))]
    pub fn demo_event(
        &mut self,
        protocol: Protocol,
        event: caelum_core::BackendEvent,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self
            .accounts
            .iter()
            .find(|a| a.protocol == protocol)
            .map(|a| a.id.clone())
        {
            self.apply(id, event, cx);
            cx.notify();
        }
    }

    #[cfg(any(test, feature = "demo"))]
    pub fn add_demo_account(
        &mut self,
        protocol: Protocol,
        user_id: &str,
        events: Vec<caelum_core::BackendEvent>,
        cx: &mut Context<Self>,
    ) -> AccountId {
        self.add_offline_account(protocol, user_id, events, cx).0
    }

    /// An account with no backend running: `events` stand in for its
    /// backend, and the commands for it collect in the returned channel.
    #[cfg(any(test, feature = "demo"))]
    pub(crate) fn add_offline_account(
        &mut self,
        protocol: Protocol,
        user_id: &str,
        events: Vec<caelum_core::BackendEvent>,
        cx: &mut Context<Self>,
    ) -> (AccountId, async_channel::Receiver<BackendCommand>) {
        let id = AccountId::generate(protocol);
        let (handle, ctx) = account_channels(
            id.clone(),
            StartMode::Restore,
            self.events.clone(),
            self.storage.clone(),
        );
        let user_id = user_id.to_owned();
        let account = Account::new(id.clone(), protocol, user_id, handle);
        self.accounts.push(account);
        for event in events {
            self.apply(id.clone(), event, cx);
        }
        if self.active_account.is_none() {
            self.active_account = Some(id.clone());
        }
        cx.notify();
        (id, ctx.commands)
    }
}
