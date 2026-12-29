// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The settings: an account's, in pages by what they are about, and those of
//! the app on this device.

mod lock;

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use crate::app::choice_chip;
use crate::layout::{Edge as _, chip_row, form_row, row_gap};
use crate::theme::space;
use crate::zoom::px;
use caelum_core::{
    AccountCommand, AccountId, Alert, BackendCommand, Device, DeviceTrust, EncryptionCommand,
    InviteFilter, InviteRules, LinkedAddress, MediaPreviews, NotifyAbout, NotifyDefaults,
    NotifyLevel, OwnPresence, PolicyList, Presence, Protocol, ResetAuth, ServerSupport,
    ShowPictures, Standing, SupportRole,
};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, EventEmitter, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Window, div, prelude::FluentBuilder as _,
};
use gpui_base::input::{InputEvent, InputState};

use crate::icons::{Icon, icon};
use crate::motion::HoverFadeExt as _;
use crate::pages::{Entry, Group, Pages, section};
use crate::state::{Account, ChatState, KeyFile, Linking, WhileAway};
use crate::theme::{Palette, ThemeChoice, Type as _};
use crate::widgets::{ButtonKind, KeepInView, button, icon_button, selectable, tag, text_field};
use crate::{PlatformHooks, app_name};

/// What the user is about to do with a file of message keys.
#[derive(Clone, PartialEq)]
enum KeyTransfer {
    Export,
    /// Read the file at this path.
    Import(PathBuf),
}

/// What the settings are about, each on a page of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Profile,
    Notifications,
    Privacy,
    Sessions,
    Account,
    /// The app on this device, whichever the account.
    App,
    /// Who gets into it there.
    Lock,
}

/// What the settings lead to outside them.
pub enum SettingsEvent {
    /// The dialog about an account's encryption.
    Security(AccountId),
    /// What the app is.
    About,
    /// Someone, by their address.
    Person(String),
}

/// The colors to tell accounts apart by, but for the first, which shows the
/// account's picture.
const ACCOUNT_COLORS: [(&str, Option<u32>); 6] = [
    ("Default", None),
    ("Teal", Some(0x117480)),
    ("Blue", Some(0x3963bb)),
    ("Violet", Some(0x8250b8)),
    ("Rose", Some(0xb33b66)),
    ("Orange", Some(0xac501a)),
];
/// How large one of those is to see.
const SWATCH: f32 = 28.;

/// The choices of [`SettingsPanel::render_running`].
const RUN_ON: &str = "run-on";
const RUN_AT_LOGIN: &str = "run-at-login";

/// What the file of message keys is called, unless the user says otherwise.
fn key_file() -> String {
    format!("{}-keys.txt", caelum_core::app().slug)
}

pub struct SettingsPanel {
    chat: Entity<ChatState>,
    hooks: PlatformHooks,
    /// The account whose settings show.
    open: Option<AccountId>,
    /// The page the user went to.
    page: Option<Page>,
    /// Keeps the field being typed in above the on-screen keyboard.
    keep: KeepInView,
    name: Entity<InputState>,
    status: Entity<InputState>,
    /// The new name of the session being renamed.
    device_name: Entity<InputState>,
    password: Entity<InputState>,
    /// The session being renamed.
    renaming: Option<String>,
    /// The session the user asked to sign out, to confirm.
    signing_out: Option<String>,
    /// The availability the user picked, before saving it.
    presence: Option<Presence>,
    /// The account page last opened to sign a session out, so it opens once.
    approval_opened: Option<String>,
    current_password: Entity<InputState>,
    new_password: Entity<InputState>,
    repeat_password: Entity<InputState>,
    /// The password that confirms closing the account.
    delete_password: Entity<InputState>,
    /// The user asked to close the account: confirm with the password.
    deleting: bool,
    /// Asked whether to sign out everywhere.
    ending_all: bool,
    /// What is wrong with the new password as typed.
    password_problem: Option<&'static str>,
    /// The passphrase that locks the accounts in the browser: the one
    /// there is, a new one, and that again.
    lock: [Entity<InputState>; 3],
    /// What came of changing it, and whether that went wrong.
    lock_result: Option<(String, bool)>,
    app_lock: lock::LockForm,
    /// The file of message keys being saved or read, whose passphrase it
    /// asks for, and what is wrong with that.
    keys: Option<KeyTransfer>,
    key_passphrase: Entity<InputState>,
    key_repeat: Entity<InputState>,
    key_problem: Option<&'static str>,
    /// Asked to keep messages readable that come while the user is signed
    /// out, which takes the recovery key.
    keeping_messages: bool,
    recovery_key: Entity<InputState>,
    /// A word to be notified of.
    keyword: Entity<InputState>,
    /// A person or a server to take no invitations from.
    refused: Entity<InputState>,
    /// One whose invitations always show.
    allowed: Entity<InputState>,
    /// The address of a list to follow.
    policy_list: Entity<InputState>,
    /// An email address or phone number to link to the account, the code
    /// sent to it, and the password that confirms it.
    address: Entity<InputState>,
    address_code: Entity<InputState>,
    address_password: Entity<InputState>,
    /// The linked address the user asked to remove, to confirm.
    removing_address: Option<LinkedAddress>,
    /// The user's own KLIPY API key, as typed.
    klipy_key: Entity<InputState>,
    /// What came of saving or testing it, and whether that went wrong.
    klipy_result: Option<(String, bool)>,
    /// The passphrase a backup is sealed or opened with, as typed.
    backup_passphrase: Entity<InputState>,
    /// What came of exporting or importing a backup.
    backup_result: Option<(String, bool)>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl EventEmitter<SettingsEvent> for SettingsPanel {}

/// How many a list bans, as "12 people, 3 servers".
fn banned_by(list: &PolicyList) -> String {
    let counts = [
        (list.people, "person", "people"),
        (list.servers, "server", "servers"),
        (list.rooms, "room", "rooms"),
    ];
    let counts = counts.into_iter().filter(|(count, ..)| *count > 0);
    let counts: Vec<_> = counts
        .map(|(count, one, more)| format!("{count} {}", if count == 1 { one } else { more }))
        .collect();
    match counts.is_empty() {
        true => "Bans nobody so far".to_owned(),
        false => counts.join(", "),
    }
}

impl SettingsPanel {
    pub fn new(
        chat: Entity<ChatState>,
        hooks: PlatformHooks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Your name"));
        let status =
            cx.new(|cx| InputState::new(window, cx).placeholder("In a meeting, on holiday…"));
        let device_name = cx.new(|cx| InputState::new(window, cx));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let current_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let new_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let repeat_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let delete_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let key_passphrase = cx.new(|cx| InputState::new(window, cx).masked(true));
        let backup_passphrase = cx.new(|cx| InputState::new(window, cx).masked(true));
        let key_repeat = cx.new(|cx| InputState::new(window, cx).masked(true));
        let recovery_key = cx.new(|cx| {
            InputState::new(window, cx).placeholder("EsTx xxxx xxxx … or your passphrase")
        });
        let keyword = cx.new(|cx| InputState::new(window, cx).placeholder("A word or a name"));
        let refused = cx.new(|cx| InputState::new(window, cx).placeholder("@someone:example.org"));
        let allowed = cx.new(|cx| InputState::new(window, cx).placeholder("@friend:example.org"));
        let policy_list = cx.new(|cx| InputState::new(window, cx).placeholder("#list:example.org"));
        let address =
            cx.new(|cx| InputState::new(window, cx).placeholder("you@example.org or +44 …"));
        let address_code = cx.new(|cx| InputState::new(window, cx));
        let klipy_key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Your KLIPY API key")
        });
        let address_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        for input in [&address, &address_code, &refused, &allowed, &policy_list] {
            hooks.bind_input(input, crate::ime::Field::Address, window, cx);
        }
        for input in [&name, &status, &device_name, &keyword] {
            hooks.bind_input(input, crate::ime::Field::Prose, window, cx);
        }
        for input in [
            &password,
            &current_password,
            &new_password,
            &repeat_password,
            &delete_password,
            &key_passphrase,
            &key_repeat,
            &recovery_key,
            &address_password,
            &klipy_key,
        ] {
            hooks.bind_input(input, crate::ime::Field::Secret, window, cx);
        }
        let lock = std::array::from_fn(|_| {
            let input = cx.new(|cx| InputState::new(window, cx).masked(true));
            hooks.bind_input(&input, crate::ime::Field::Secret, window, cx);
            input
        });
        let app_lock = lock::LockForm::new(&hooks, window, cx);
        let transfer = |this: &mut Self, event: &InputEvent, cx: &mut Context<Self>| {
            if let InputEvent::PressEnter { .. } = event {
                this.transfer_keys(cx);
            }
        };
        let subscriptions = vec![
            cx.subscribe(&key_passphrase, move |this, _, event, cx| {
                if matches!(this.keys, Some(KeyTransfer::Import(_))) {
                    transfer(this, event, cx);
                }
            }),
            cx.subscribe(&key_repeat, move |this, _, event, cx| {
                transfer(this, event, cx)
            }),
            cx.subscribe(&recovery_key, |this, _, event: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.keep_messages(cx);
                }
            }),
            cx.subscribe_in(
                &lock[2],
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.set_passphrase(true, window, cx);
                    }
                },
            ),
            cx.subscribe(&name, |this, _, event: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.save_name(cx);
                }
            }),
            cx.subscribe(&status, |this, _, event: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.save_presence(cx);
                }
            }),
            cx.subscribe(&device_name, |this, _, event: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.save_device_name(cx);
                }
            }),
            cx.subscribe_in(
                &keyword,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.add_keyword(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &refused,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.filter_invites(InviteFilter::Block, window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &allowed,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.filter_invites(InviteFilter::Allow, window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &policy_list,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.follow_list(window, cx);
                    }
                },
            ),
            cx.subscribe(&address, |this, _, event: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.add_address(cx);
                }
            }),
            cx.subscribe(&address_password, |this, _, event: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.confirm_address(cx);
                }
            }),
            cx.subscribe(&password, |this, _, event: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.sign_out_with_password(cx);
                }
            }),
            cx.subscribe(&repeat_password, |this, _, event: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.change_password(cx);
                }
            }),
            cx.subscribe(&delete_password, |this, _, event: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.delete_account(cx);
                }
            }),
            cx.subscribe_in(
                &klipy_key,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.save_klipy_key(window, cx);
                    }
                },
            ),
            cx.observe(&chat, |this, chat, cx| {
                this.publish_keys(cx);
                // Signing out on the server's page opens it once.
                let url = this
                    .open
                    .as_ref()
                    .and_then(|id| chat.read(cx).account(id))
                    .and_then(|a| match &a.sign_out_needs {
                        Some(ResetAuth::Approve(url)) => Some(url.clone()),
                        _ => None,
                    });
                if let Some(url) = url
                    && this.approval_opened.as_ref() != Some(&url)
                {
                    this.hooks.open_url(&url, cx);
                    this.approval_opened = Some(url);
                }
                // Pages the backend asks to open, such as where the server
                // closes the account.
                if let Some(id) = this.open.clone()
                    && let Some(url) = chat.update(cx, |chat, _| chat.take_open_page(&id))
                {
                    this.hooks.open_url(&url, cx);
                }
                cx.notify();
            }),
        ];
        Self {
            chat,
            hooks,
            open: None,
            page: None,
            keep: Default::default(),
            name,
            status,
            device_name,
            password,
            renaming: None,
            signing_out: None,
            presence: None,
            approval_opened: None,
            current_password,
            new_password,
            repeat_password,
            delete_password,
            deleting: false,
            ending_all: false,
            password_problem: None,
            lock,
            lock_result: None,
            app_lock,
            keys: None,
            key_passphrase,
            key_repeat,
            key_problem: None,
            keeping_messages: false,
            recovery_key,
            keyword,
            refused,
            allowed,
            policy_list,
            address,
            address_code,
            address_password,
            removing_address: None,
            klipy_key,
            klipy_result: None,
            backup_passphrase,
            backup_result: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Shows the settings of `account`, filled in with what it has now.
    pub fn open(&mut self, account: &AccountId, window: &mut Window, cx: &mut Context<Self>) {
        let (name, status) = {
            let chat = self.chat.read(cx);
            let Some(account) = chat.account(account) else {
                return;
            };
            (
                account.display_name.clone().unwrap_or_default(),
                account
                    .presence
                    .as_ref()
                    .and_then(|p| p.status.clone())
                    .unwrap_or_default(),
            )
        };
        self.open = Some(account.clone());
        self.show(None, cx);
        self.renaming = None;
        self.signing_out = None;
        self.presence = None;
        self.approval_opened = None;
        self.deleting = false;
        self.ending_all = false;
        self.password_problem = None;
        self.lock_result = None;
        self.reset_app_lock(window, cx);
        self.keys = None;
        self.removing_address = None;
        let fields = [
            &self.current_password,
            &self.new_password,
            &self.repeat_password,
            &self.delete_password,
            &self.keyword,
            &self.refused,
            &self.allowed,
            &self.policy_list,
            &self.address,
            &self.address_code,
            &self.address_password,
            &self.recovery_key,
        ];
        for input in fields.into_iter().chain(&self.lock) {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        let id = account.clone();
        self.chat
            .update(cx, |chat, _| chat.clear_account_results(&id));
        self.name
            .update(cx, |input, cx| input.set_value(name, window, cx));
        self.status
            .update(cx, |input, cx| input.set_value(status, window, cx));
        self.password
            .update(cx, |input, cx| input.set_value("", window, cx));
        let id = account.clone();
        self.chat.update(cx, |chat, cx| {
            chat.list_addresses(&id);
            chat.find_support(&id);
            chat.list_devices(&id, cx)
        });
        cx.notify();
    }

    /// Opens where it says whom to turn to about the account's server.
    pub fn open_support(
        &mut self,
        account: &AccountId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open(account, window, cx);
        self.show(Some(Page::Account), cx);
    }

    /// Shows the page called `label` at once.
    #[cfg(any(test, feature = "demo"))]
    pub fn demo_page(&mut self, label: &str, cx: &mut Context<Self>) {
        let chat = self.chat.read(cx);
        let account = self.open.as_ref().and_then(|id| chat.account(id));
        let groups = account.map(|account| self.pages(account, chat));
        let mut entries = groups.into_iter().flatten().flat_map(|g| g.entries);
        let page = entries.find(|entry| entry.label == label);
        let page = page.unwrap_or_else(|| panic!("no page {label}")).page;
        self.show(Some(page), cx);
    }

    /// One step back: out of a rename, sign-out or closing the account, on a
    /// phone from a page to the list of them, else closed.
    pub fn back(&mut self, narrow: bool, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.deleting)
            || std::mem::take(&mut self.ending_all)
            || self.keys.take().is_some()
            || std::mem::take(&mut self.keeping_messages)
            || self.removing_address.take().is_some()
        {
        } else if self.renaming.take().is_some() || self.signing_out.take().is_some() {
            if let Some(id) = &self.open {
                let id = id.clone();
                self.chat
                    .update(cx, |chat, cx| chat.cancel_sign_out(&id, cx));
            }
        } else if narrow && self.page.is_some() {
            self.show(None, cx);
        } else {
            self.open = None;
        }
        cx.notify();
    }

    /// Goes away, whatever it shows.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.open = None;
        cx.notify();
    }

    fn send(&self, command: impl Into<BackendCommand>, cx: &mut Context<Self>) {
        if let Some(account) = self
            .open
            .as_ref()
            .and_then(|id| self.chat.read(cx).account(id))
        {
            account.send(command);
        }
    }

    fn save_name(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        self.send(
            BackendCommand::Account(AccountCommand::SetDisplayName(name)),
            cx,
        );
    }

    fn add_keyword(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let keyword = self.keyword.read(cx).value().trim().to_owned();
        if keyword.is_empty() {
            return;
        }
        self.send(AccountCommand::SetKeyword { keyword, on: true }, cx);
        self.keyword
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// The field for a person or a server to filter the invitations of.
    fn filter_input(&self, filter: InviteFilter) -> &Entity<InputState> {
        match filter {
            InviteFilter::Block => &self.refused,
            InviteFilter::Allow => &self.allowed,
        }
    }

    /// Takes no invitations from the person or the server typed, or always.
    fn filter_invites(
        &mut self,
        filter: InviteFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.filter_input(filter).clone();
        let from = input.read(cx).value().trim().to_owned();
        if from.is_empty() {
            return;
        }
        let filter = Some(filter);
        self.send(AccountCommand::FilterInvites { from, filter }, cx);
        input.update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// Follows the list in the room typed.
    fn follow_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.policy_list.read(cx).value().trim().to_owned();
        if list.is_empty() {
            return;
        }
        self.send(AccountCommand::FollowPolicyList { list, follow: true }, cx);
        self.policy_list
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// Has the server send a message to the address typed.
    fn add_address(&mut self, cx: &mut Context<Self>) {
        let typed = self.address.read(cx).value().to_string();
        let Some(id) = self.open.clone().filter(|_| !typed.trim().is_empty()) else {
            return;
        };
        self.chat.update(cx, |chat, cx| {
            match LinkedAddress::parse(&typed) {
                Some(address) => chat.link_address(&id, AccountCommand::AddAddress(address)),
                None => chat.linking_failed(
                    &id,
                    "Enter an email address, or a phone number that starts with + and the \
                         country's code.",
                ),
            }
            cx.notify();
        });
    }

    /// Links the address, with the code and the password typed.
    fn confirm_address(&mut self, cx: &mut Context<Self>) {
        let code = self.address_code.read(cx).value().trim().to_owned();
        let password = self.address_password.read(cx).value().to_string();
        let Some(id) = self.open.clone().filter(|_| !password.is_empty()) else {
            return;
        };
        let command = AccountCommand::ConfirmAddress {
            code: (!code.is_empty()).then_some(code),
            password,
        };
        self.chat.update(cx, |chat, cx| {
            chat.link_address(&id, command);
            cx.notify();
        });
    }

    #[cfg(test)]
    pub fn try_address(&mut self, address: &str, window: &mut Window, cx: &mut Context<Self>) {
        let address = address.to_owned();
        self.address
            .update(cx, |input, cx| input.set_value(address, window, cx));
        self.add_address(cx);
    }

    #[cfg(test)]
    pub fn try_filter(
        &mut self,
        filter: InviteFilter,
        from: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = from.to_owned();
        self.filter_input(filter)
            .update(cx, |input, cx| input.set_value(from, window, cx));
        self.filter_invites(filter, window, cx);
    }

    #[cfg(test)]
    pub fn try_list(&mut self, list: &str, window: &mut Window, cx: &mut Context<Self>) {
        let list = list.to_owned();
        self.policy_list
            .update(cx, |input, cx| input.set_value(list, window, cx));
        self.follow_list(window, cx);
    }

    #[cfg(test)]
    pub fn try_keyword(&mut self, keyword: &str, window: &mut Window, cx: &mut Context<Self>) {
        let keyword = keyword.to_owned();
        self.keyword
            .update(cx, |input, cx| input.set_value(keyword, window, cx));
        self.add_keyword(window, cx);
    }

    fn save_presence(&mut self, cx: &mut Context<Self>) {
        let current = self
            .open
            .as_ref()
            .and_then(|id| self.chat.read(cx).account(id))
            .and_then(|a| a.presence.as_ref().map(|p| p.presence));
        let presence = self.presence.or(current).unwrap_or(Presence::Online);
        let status = self.status.read(cx).value().trim().to_owned();
        self.send(
            AccountCommand::SetPresence(OwnPresence {
                presence,
                status: (!status.is_empty()).then_some(status),
            }),
            cx,
        );
        self.presence = None;
    }

    fn save_device_name(&mut self, cx: &mut Context<Self>) {
        let Some(device) = self.renaming.take() else {
            return;
        };
        let name = self.device_name.read(cx).value().trim().to_owned();
        if !name.is_empty() {
            self.send(
                BackendCommand::Account(AccountCommand::RenameDevice { device, name }),
                cx,
            );
        }
        cx.notify();
    }

    fn sign_out(&mut self, device: String, password: Option<String>, cx: &mut Context<Self>) {
        self.send(
            AccountCommand::SignOutDevices {
                devices: vec![device],
                password,
            },
            cx,
        );
    }

    fn sign_out_with_password(&mut self, cx: &mut Context<Self>) {
        let password = self.password.read(cx).value().to_string();
        if let (Some(device), false) = (self.signing_out.clone(), password.is_empty()) {
            self.sign_out(device, Some(password), cx);
        }
    }

    fn change_password(&mut self, cx: &mut Context<Self>) {
        let current = self.current_password.read(cx).value().to_string();
        let new = self.new_password.read(cx).value().to_string();
        let repeat = self.repeat_password.read(cx).value().to_string();
        self.password_problem = if current.is_empty() {
            Some("Enter your current password.")
        } else if new.chars().count() < 8 {
            Some("Choose a new password of at least 8 characters.")
        } else if new != repeat {
            Some("The new passwords do not match.")
        } else if new == current {
            Some("The new password is the one you have.")
        } else {
            None
        };
        if self.password_problem.is_none() {
            if let Some(id) = self.open.clone() {
                self.chat
                    .update(cx, |chat, _| chat.clear_account_results(&id));
            }
            self.send(
                BackendCommand::Account(AccountCommand::ChangePassword { current, new }),
                cx,
            );
        }
        cx.notify();
    }

    /// Locks the accounts with the passphrase typed, or with `on` false
    /// stops locking them.
    fn set_passphrase(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let storage = self.chat.read(cx).storage().clone();
        let locked = storage.has_passphrase();
        let [current, new, repeat] = [0, 1, 2].map(|n| self.lock[n].read(cx).value().to_string());
        let problem = if on && new.chars().count() < 8 {
            Some("Choose a passphrase of at least 8 characters.")
        } else if on && new != repeat {
            Some("The new passphrases do not match.")
        } else {
            None
        };
        self.lock_result = Some(match problem {
            Some(problem) => (problem.to_owned(), true),
            None => {
                let current = locked.then_some(current.as_str());
                match storage.set_passphrase(current, on.then_some(new.as_str())) {
                    Ok(true) => {
                        for input in &self.lock {
                            input.update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        if let Some(changed) = &self.hooks.passphrase_changed {
                            changed();
                        }
                        let text = if on {
                            format!(
                                "{} asks for the passphrase the next time it opens.",
                                app_name()
                            )
                        } else {
                            format!("{} opens without a passphrase.", app_name())
                        };
                        (text, false)
                    }
                    Ok(false) => ("That is not the current passphrase.".to_owned(), true),
                    Err(e) => (format!("The passphrase is not changed: {e:#}"), true),
                }
            }
        });
        cx.notify();
    }

    /// Types a passphrase for a file of message keys, twice, and saves it.
    #[cfg(test)]
    pub fn try_export(
        &mut self,
        first: &str,
        again: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_key_passphrase(KeyTransfer::Export, window, cx);
        for (input, text) in [(&self.key_passphrase, first), (&self.key_repeat, again)] {
            input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        }
        self.transfer_keys(cx);
    }

    /// Types into the passphrase fields and submits them.
    #[cfg(test)]
    pub fn try_passphrase(
        &mut self,
        on: bool,
        fields: [&str; 3],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        for (input, text) in self.lock.iter().zip(fields) {
            input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        }
        self.set_passphrase(on, window, cx);
        let (text, wrong) = self.lock_result.clone().unwrap();
        if wrong { Err(text) } else { Ok(text) }
    }

    /// Asks for the passphrase of a file of message keys to save or read.
    fn ask_key_passphrase(
        &mut self,
        transfer: KeyTransfer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.keys = Some(transfer);
        self.key_problem = None;
        if let Some(id) = self.open.clone() {
            self.chat
                .update(cx, |chat, _| chat.clear_account_results(&id));
        }
        for input in [&self.key_repeat, &self.key_passphrase] {
            input.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// Asks for the recovery key, to keep messages readable that come while
    /// the user is signed out.
    fn ask_recovery_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keeping_messages = true;
        self.recovery_key.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Does so with the recovery key typed.
    fn keep_messages(&mut self, cx: &mut Context<Self>) {
        let recovery_key = self.recovery_key.read(cx).value().trim().to_owned();
        if !recovery_key.is_empty() {
            self.set_while_away(EncryptionCommand::TakeKeysWhileAway { recovery_key }, cx);
        }
    }

    fn set_while_away(&mut self, command: EncryptionCommand, cx: &mut Context<Self>) {
        if let Some(id) = &self.open {
            self.chat.update(cx, |chat, cx| {
                chat.set_while_away(id, command);
                cx.notify();
            });
        }
    }

    /// Types a recovery key to keep messages readable, and submits it.
    #[cfg(test)]
    pub fn try_keeping_messages(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_recovery_key(window, cx);
        self.recovery_key
            .update(cx, |input, cx| input.set_value(key.to_owned(), window, cx));
        self.keep_messages(cx);
    }

    /// Lets the user pick the file of message keys to read.
    fn pick_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.open.clone();
        let picked = crate::pick_file(&self.hooks, "Import", cx);
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await;
            let _ = this.update_in(cx, |this, window, cx| match picked {
                Ok(Some(path)) if this.open == account => {
                    this.ask_key_passphrase(KeyTransfer::Import(path), window, cx)
                }
                Ok(_) => {}
                Err(e) => this.chat.update(cx, |chat, cx| {
                    chat.error = Some(format!("Could not open the file: {e:#}"));
                    cx.notify();
                }),
            });
        })
        .detach();
    }

    /// Saves or reads the message keys with the passphrase typed.
    fn transfer_keys(&mut self, cx: &mut Context<Self>) {
        let (Some(account), Some(transfer)) = (self.open.clone(), self.keys.clone()) else {
            return;
        };
        let passphrase = self.key_passphrase.read(cx).value().to_string();
        let export = transfer == KeyTransfer::Export;
        self.key_problem = if passphrase.is_empty() {
            Some("Enter the file's passphrase.")
        } else if export && passphrase.chars().count() < 8 {
            Some("Choose a passphrase of at least 8 characters.")
        } else if export && passphrase != *self.key_repeat.read(cx).value() {
            Some("The passphrases do not match.")
        } else {
            None
        };
        cx.notify();
        if self.key_problem.is_some() {
            return;
        }
        let path = match transfer {
            KeyTransfer::Import(path) => path,
            // Goes to the downloads once it is written.
            KeyTransfer::Export if self.hooks.save_download.is_some() => {
                match self.chat.read(cx).staging_path() {
                    Ok(path) => path,
                    Err(e) => {
                        self.chat.update(cx, |chat, cx| {
                            chat.error = Some(format!("Could not save the file: {e}"));
                            cx.notify();
                        });
                        return;
                    }
                }
            }
            KeyTransfer::Export => {
                let picked =
                    cx.prompt_for_new_path(&crate::downloads_directory(), Some(&key_file()));
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(path))) = picked.await {
                        let _ = this.update(cx, |this, cx| {
                            this.keys = None;
                            this.chat.update(cx, |chat, cx| {
                                chat.transfer_keys(&account, true, path, passphrase);
                                cx.notify();
                            });
                        });
                    }
                })
                .detach();
                return;
            }
        };
        self.keys = None;
        self.chat.update(cx, |chat, cx| {
            chat.transfer_keys(&account, export, path, passphrase);
            cx.notify();
        });
    }

    /// Moves a file of message keys just written to the user's downloads,
    /// where the platform keeps those apart.
    fn publish_keys(&mut self, cx: &mut Context<Self>) {
        let Some(publish) = self.hooks.save_download.clone() else {
            return;
        };
        let written = self.chat.update(cx, |chat, _| {
            chat.accounts.iter_mut().find_map(|account| {
                match account
                    .key_file
                    .take_if(|f| matches!(f, KeyFile::Exported(Ok(_))))
                {
                    Some(KeyFile::Exported(Ok(path))) => Some(path),
                    _ => None,
                }
            })
        });
        let Some(path) = written else { return };
        let published = cx.background_executor().spawn(async move {
            let result = publish(&path, &key_file());
            let _ = caelum_core::fs::remove_file(&path);
            result
        });
        cx.spawn(async move |this, cx| {
            let result = published.await;
            let _ = this.update(cx, |this, cx| {
                this.chat.update(cx, |chat, cx| match result {
                    Ok(place) => chat.set_notice(format!("Saved {} to {place}", key_file()), cx),
                    Err(e) => {
                        chat.error = Some(format!("Could not save the file: {e}"));
                        cx.notify();
                    }
                })
            });
        })
        .detach();
    }

    fn delete_account(&mut self, cx: &mut Context<Self>) {
        let password = self.delete_password.read(cx).value().to_string();
        if password.is_empty() {
            return;
        }
        if let Some(id) = self.open.clone() {
            self.chat
                .update(cx, |chat, _| chat.clear_account_results(&id));
        }
        self.send(
            BackendCommand::Account(AccountCommand::DeleteAccount { password }),
            cx,
        );
        cx.notify();
    }

    /// Lets the user pick a picture for the account.
    fn pick_picture(&mut self, cx: &mut Context<Self>) {
        let picked = crate::pick_file(&self.hooks, "Use as picture", cx);
        cx.spawn(async move |this, cx| {
            let path = match picked.await {
                Ok(Some(path)) => path,
                Ok(None) => return,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        this.chat.update(cx, |chat, cx| {
                            chat.error = Some(format!("Could not open the picture: {e:#}"));
                            cx.notify();
                        })
                    });
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.send(
                    BackendCommand::Account(AccountCommand::SetOwnAvatar(Some(path))),
                    cx,
                )
            });
        })
        .detach();
    }

    fn render_picture(
        &self,
        account: &Account,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let image = account.avatar_image(account.avatar.as_deref());
        let has = account.avatar.is_some();
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(crate::widgets::avatar_or_image(
                image,
                crate::widgets::Face::Person(&account.user_id),
                account.name(),
                56.,
                palette,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(button(
                        "settings-picture",
                        if has {
                            "Change picture"
                        } else {
                            "Add a picture"
                        },
                        ButtonKind::Secondary,
                        palette,
                        cx.listener(|this, _, _, cx| this.pick_picture(cx)),
                    ))
                    .when(has, |d| {
                        d.child(button(
                            "settings-picture-remove",
                            "Remove",
                            ButtonKind::Outline,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.send(
                                    BackendCommand::Account(AccountCommand::SetOwnAvatar(None)),
                                    cx,
                                )
                            }),
                        ))
                    }),
            )
    }

    fn render_password(
        &self,
        account: &Account,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let muted = palette.muted_foreground;
        let mut column = div().flex().flex_col().gap_3();
        match &account.account_page {
            None => return column.child(div().t_small().text_color(muted).child("Loading…")),
            Some(Some(url)) => {
                let url = url.clone();
                return column
                    .child(div().t_small().text_color(muted).child(
                        "Your server manages your password on its own page, where you \
                         change it.",
                    ))
                    .child(div().flex().child(button(
                        "settings-password-page",
                        "Open your server's page",
                        ButtonKind::Secondary,
                        palette,
                        cx.listener(move |this, _, _, cx| this.hooks.open_url(&url, cx)),
                    )));
            }
            Some(None) => {}
        }
        let others = match account.protocol {
            Protocol::Matrix => "Your other sessions will be signed out.",
            _ => "Your other devices will need the new password to connect again.",
        };
        column = column.child(div().t_small().text_color(muted).child(others));
        for (id, label, input) in [
            (
                "settings-password-current",
                "Current password",
                &self.current_password,
            ),
            ("settings-password-new", "New password", &self.new_password),
            (
                "settings-password-repeat",
                "New password again",
                &self.repeat_password,
            ),
        ] {
            column = column.child(text_field(id, label, input, palette, window, cx));
        }
        let outcome = match (&self.password_problem, &account.password_changed) {
            (Some(problem), _) => Some((problem.to_string(), palette.destructive)),
            (None, Some(Err(e))) => Some((e.clone(), palette.destructive)),
            (None, Some(Ok(()))) => Some(("Your password is changed.".to_owned(), palette.brand)),
            (None, None) => None,
        };
        if let Some((text, color)) = outcome {
            column = column.child(div().t_small().text_color(color).child(text));
        }
        column.child(div().flex().child(button(
            "settings-password-change",
            "Change password",
            ButtonKind::Secondary,
            palette,
            cx.listener(|this, _, _, cx| this.change_password(cx)),
        )))
    }

    /// The email addresses and phone numbers linked to the account.
    fn render_addresses(
        &self,
        account: &Account,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let muted = palette.muted_foreground;
        let small = |text: SharedString, color| div().t_small().text_color(color).child(text);
        let mut column = div().flex().flex_col().gap_3();
        match &account.account_page {
            None => return column.child(small("Loading…".into(), muted)),
            Some(Some(url)) => {
                let url = url.clone();
                return column
                    .child(small("Your server's page has these.".into(), muted))
                    .child(div().flex().child(button(
                        "settings-addresses-page",
                        "Open your server's page",
                        ButtonKind::Secondary,
                        palette,
                        cx.listener(move |this, _, _, cx| this.hooks.open_url(&url, cx)),
                    )));
            }
            Some(None) => {}
        }
        column = column.child(small(
            "Your server can use these to let you reset a forgotten password.".into(),
            muted,
        ));
        match &account.addresses {
            None => column = column.child(small("Loading…".into(), muted)),
            Some(Err(e)) => {
                let text = format!("Couldn’t list your addresses: {e}");
                column = column.child(small(text.into(), palette.destructive));
            }
            Some(Ok(addresses)) => {
                for address in addresses {
                    column = column.child(self.render_address(address, palette, cx));
                }
            }
        }
        let linking = &account.linking;
        let working = linking.is_working();
        match linking {
            Linking::Enter { .. } => {
                column = column.child(field_with_button(
                    "settings-address",
                    "Add an email address or phone number",
                    &self.address,
                    if working { "Adding…" } else { "Add" },
                    palette,
                    window,
                    cx,
                    |this, cx| this.add_address(cx),
                ));
            }
            Linking::Confirm { address, code, .. } => {
                let shown = address.shown();
                let explain = if *code {
                    format!("Your server sent a code to {shown}. Enter it with your password.")
                } else {
                    format!(
                        "Your server sent a message to {shown}. Open the link in it, then \
                         enter your password here."
                    )
                };
                column = column.child(small(explain.into(), palette.foreground));
                if *code {
                    column = column.child(text_field(
                        "settings-address-code",
                        "Code",
                        &self.address_code,
                        palette,
                        window,
                        cx,
                    ));
                }
                column = column
                    .child(text_field(
                        "settings-address-password",
                        "Password",
                        &self.address_password,
                        palette,
                        window,
                        cx,
                    ))
                    .child(answers(vec![
                        button(
                            "settings-address-cancel",
                            "Cancel",
                            ButtonKind::Outline,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.send(AccountCommand::CancelAddress, cx)
                            }),
                        )
                        .into_any_element(),
                        button(
                            "settings-address-confirm",
                            if working { "Adding…" } else { "Add address" },
                            ButtonKind::Primary,
                            palette,
                            cx.listener(|this, _, _, cx| this.confirm_address(cx)),
                        )
                        .into_any_element(),
                    ]));
            }
        }
        match linking.error() {
            Some(e) => column.child(small(e.to_owned().into(), palette.destructive)),
            None => column,
        }
    }

    fn render_address(
        &self,
        address: &LinkedAddress,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let shown = address.shown();
        let remove = address.clone();
        if self.removing_address.as_ref() == Some(address) {
            return div()
                .flex()
                .flex_col()
                .gap_3()
                .p_3()
                .rounded(px(10.))
                .bg(palette.destructive.opacity(0.1))
                .child(
                    div()
                        .t_small()
                        .text_color(palette.foreground)
                        .child(format!(
                            "Remove {shown}? You can no longer reset your password with it."
                        )),
                )
                .child(answers(vec![
                    button(
                        "settings-address-keep",
                        "Cancel",
                        ButtonKind::Outline,
                        palette,
                        cx.listener(|this, _, _, cx| this.back(false, cx)),
                    )
                    .into_any_element(),
                    button(
                        "settings-address-remove",
                        "Remove",
                        ButtonKind::Danger,
                        palette,
                        cx.listener(move |this, _, _, cx| {
                            this.removing_address = None;
                            this.send(AccountCommand::RemoveAddress(remove.clone()), cx);
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                ]));
        }
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                selectable(
                    gpui::ElementId::Name(format!("address-{shown}").into()),
                    shown.clone(),
                )
                .flex_1()
                .min_w_0()
                .truncate()
                .t_small()
                .text_color(palette.foreground),
            )
            .child(button(
                gpui::ElementId::Name(format!("remove-address-{shown}").into()),
                "Remove",
                ButtonKind::Outline,
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.removing_address = Some(remove.clone());
                    cx.notify();
                }),
            ))
    }

    /// Whom to turn to about the server.
    fn render_support(
        &self,
        support: &ServerSupport,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        // One way to reach someone, no wider than the page.
        const WAY: f32 = 28.;
        let way = |id: String, glyph: Icon, text: &str| {
            let selector = id.clone();
            crate::widgets::Button::new(gpui::ElementId::Name(id.into()))
                .debug_selector(move || selector)
                .accessibility_label(text.to_owned())
                .flex()
                .items_center()
                .justify_start()
                .gap_2()
                .max_w_full()
                .px(px(space::CHIP_PADDING))
                .rounded(px(6.))
                .cursor_pointer()
                .text_color(palette.brand)
                .hover_fade(gpui::transparent_black(), palette.accent)
                .tap_height(WAY)
                .child(icon(glyph, 14., palette.brand))
                .child(div().min_w_0().truncate().t_small().child(text.to_owned()))
        };
        let contacts = support.contacts.iter().enumerate().map(|(ix, contact)| {
            let role = match contact.role {
                SupportRole::Admin => "Administrator",
                SupportRole::Security => "Security",
                SupportRole::Moderator => "Moderator",
                SupportRole::DataProtection => "Data protection",
                SupportRole::Other => "Contact",
            };
            let address = contact.address.clone().map(|address| {
                let id = format!("support-address-{ix}");
                way(id, Icon::MessageCircle, &address).on_click(
                    cx.listener(move |_, _, _, cx| cx.emit(SettingsEvent::Person(address.clone()))),
                )
            });
            let email = contact.email.clone().map(|email| {
                let id = format!("support-email-{ix}");
                way(id, Icon::Mail, &email).on_click(cx.listener(move |this, _, _, cx| {
                    this.hooks.open_url(&format!("mailto:{email}"), cx)
                }))
            });
            div()
                .flex()
                .flex_col()
                .items_start()
                .child(
                    div()
                        .t_meta()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.muted_foreground)
                        .child(role),
                )
                .child(
                    div()
                        .chip_words_at_start()
                        .max_w_full()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(row_gap(WAY, 0.))
                        .children(address)
                        .children(email),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .t_small()
                    .text_color(palette.muted_foreground)
                    .child(format!("Whom {} says to turn to.", support.server)),
            )
            .children(contacts)
            .children(support.page.clone().map(|page| {
                div().flex().child(button(
                    "support-page",
                    "Open the support page",
                    ButtonKind::Secondary,
                    palette,
                    cx.listener(move |this, _, _, cx| this.hooks.open_url(&page, cx)),
                ))
            }))
    }

    fn render_close_account(
        &self,
        account: &Account,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let muted = palette.muted_foreground;
        let column = div().flex().flex_col().gap_3();
        let server_page = account.account_page.clone().flatten();
        if !self.deleting {
            let explain = if server_page.is_some() {
                "Close the account on your server's page. Nobody can sign in to it again."
            } else {
                "Close the account on its server for good. Nobody can sign in to it again, and \
                 you are signed out here."
            };
            return column
                .child(div().t_small().text_color(muted).child(explain))
                .child(div().flex().child(button(
                    "settings-delete",
                    "Delete account…",
                    ButtonKind::Danger,
                    palette,
                    cx.listener(move |this, _, window, cx| {
                        if server_page.is_some() {
                            // The backend opens the page for it.
                            this.send(
                                AccountCommand::DeleteAccount {
                                    password: String::new(),
                                },
                                cx,
                            );
                        } else {
                            this.deleting = true;
                            this.delete_password.update(cx, |input, cx| {
                                input.set_value("", window, cx);
                                input.focus(window, cx);
                            });
                        }
                        cx.notify();
                    }),
                )));
        }
        let mut column = column
            .p_3()
            .rounded(px(10.))
            .bg(palette.destructive.opacity(0.1))
            .child(
                div()
                    .t_small()
                    .text_color(palette.foreground)
                    .child(format!(
                        "Delete {} for good? Your messages and contacts on the server go with it, \
                 and the address may never work again. Enter your password to confirm.",
                        account.user_id
                    )),
            )
            .child(text_field(
                "settings-delete-password",
                "Password",
                &self.delete_password,
                palette,
                window,
                cx,
            ));
        if let Some(reason) = &account.delete_failed {
            column = column.child(
                div()
                    .t_small()
                    .text_color(palette.destructive)
                    .child(reason.clone()),
            );
        }
        column.child(answers(vec![
            button(
                "settings-delete-cancel",
                "Cancel",
                ButtonKind::Outline,
                palette,
                cx.listener(|this, _, _, cx| {
                    this.deleting = false;
                    cx.notify();
                }),
            )
            .into_any_element(),
            button(
                "settings-delete-confirm",
                "Delete for good",
                ButtonKind::Danger,
                palette,
                cx.listener(|this, _, _, cx| this.delete_account(cx)),
            )
            .into_any_element(),
        ]))
    }

    fn render_profile(
        &self,
        account: &Account,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let current = account.presence.as_ref().map(|p| p.presence);
        let chosen = self.presence.or(current);
        let can = account.protocol.capabilities();
        let presences =
            chip_row().children(presence_choices(account.protocol).map(|(presence, label)| {
                let on = chosen == Some(presence);
                presence_chip("settings", presence, label, on, palette).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.presence = Some(presence);
                        this.save_presence(cx);
                        cx.notify();
                    },
                ))
            }));
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.render_picture(account, palette, cx))
            .when(can.display_name, |d| {
                d.child(field_with_button(
                    "settings-name",
                    "Name others see",
                    &self.name,
                    "Save",
                    palette,
                    window,
                    cx,
                    |this, cx| this.save_name(cx),
                ))
            })
            .child(
                div()
                    // Close under the field it explains.
                    .when(can.display_name, |d| d.mt(px(-8.)))
                    .t_meta()
                    .text_color(palette.muted_foreground)
                    .child(format!("Your address is {}.", account.user_id)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    // Labelled as the fields around it are.
                    .child(
                        div()
                            .t_meta()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.muted_foreground)
                            .child("Availability"),
                    )
                    .child(presences),
            )
            .child(field_with_button(
                "settings-status",
                "Status message",
                &self.status,
                "Set",
                palette,
                window,
                cx,
                |this, cx| this.save_presence(cx),
            ))
            .child(
                div()
                    .mt(px(-8.))
                    .t_meta()
                    .text_color(palette.muted_foreground)
                    .child(match account.protocol {
                        Protocol::Matrix => {
                            "Anyone can see your status, which can start with an emoji. Not every \
                             server keeps the availability you set."
                        }
                        Protocol::Xmpp => "Your contacts and the group chats you are in see it.",
                    }),
            )
            .when_some(account.time_zone.as_ref(), |d, zone| {
                d.child(self.render_time_zone(zone.as_deref(), palette, cx))
            })
            .when_some(account.shares_calls, |d, shares| {
                d.child(self.render_shares_calls(shares, palette, cx))
            })
    }

    /// Whether the user's profile says in which time zone they are.
    fn render_time_zone(
        &self,
        shown: Option<&str>,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let seen = match shown {
            Some(zone) => format!("Anyone can see that you are in {zone}"),
            None => "Anyone can see your time zone, which says roughly where you are".to_owned(),
        };
        let choices = [
            (false, "Hide my time zone", "Nobody sees it".to_owned()),
            (true, "Show my time zone", seen),
        ];
        let shares = shown.is_some();
        let command = AccountCommand::ShareTimeZone;
        self.render_shares(
            "Time zone",
            "time-zone",
            choices,
            shares,
            command,
            palette,
            cx,
        )
    }

    /// Whether the user's profile says when they are in a call.
    fn render_shares_calls(
        &self,
        shares: bool,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let seen = "Anyone can see that you are in a call, and since when, but not with whom";
        let choices = [
            (true, "Show when I am in a call", seen.to_owned()),
            (
                false,
                "Hide my calls",
                "Only the people in the chat see it".to_owned(),
            ),
        ];
        let command = AccountCommand::ShareCalls;
        self.render_shares("Calls", "calls", choices, shares, command, palette, cx)
    }

    /// A choice of whether the profile says something, by what each answer
    /// means.
    #[allow(clippy::too_many_arguments)]
    fn render_shares(
        &self,
        title: &'static str,
        id: &'static str,
        choices: [(bool, &'static str, String); 2],
        shares: bool,
        command: fn(bool) -> AccountCommand,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let list = choices.into_iter().fold(
            crate::widgets::radio_list(),
            |list, (share, label, meaning)| {
                let on = shares == share;
                let id = gpui::ElementId::Name(format!("{id}-{share}").into());
                let row = crate::widgets::radio_row(id, label, meaning, on, palette);
                list.child(row.on_click(cx.listener(move |this, _, _, cx| {
                    if !on {
                        this.send(command(share), cx);
                    }
                })))
            },
        );
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .t_meta()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.muted_foreground)
                    .child(title),
            )
            .child(list)
    }

    /// Whether read and delivered receipts go out, and on Matrix
    /// whether the read ones are private.
    fn render_privacy(
        &self,
        account: &Account,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let matrix = account.protocol == Protocol::Matrix;
        let (read, delivered) = (account.read_receipts, account.delivered_receipts);
        let mut column = div().flex().flex_col().gap_3();
        // Read receipts, on or off.
        let mut list = crate::widgets::radio_list();
        for (value, label, meaning) in [
            (
                true,
                "Send read receipts",
                "People see how far you read, with ticks on their messages",
            ),
            (
                false,
                "Do not send read receipts",
                "Others do not see what you read; your own devices still do",
            ),
        ] {
            let on = read == value;
            list = list.child(
                crate::widgets::radio_row(
                    gpui::ElementId::Name(format!("read-receipts-{value}").into()),
                    label,
                    meaning,
                    on,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !on {
                        this.send(
                            BackendCommand::Account(AccountCommand::SetReceipts {
                                read: value,
                                delivered,
                            }),
                            cx,
                        );
                    }
                })),
            );
        }
        column = column.child(list);
        // On Matrix the read receipts can also be kept private.
        if matrix && read {
            let private = account.private_receipts;
            let mut list = crate::widgets::radio_list();
            for (value, label, meaning) in [
                (
                    false,
                    "Show them to everyone",
                    "People in the chat see how far you read",
                ),
                (
                    true,
                    "Keep read receipts private",
                    "Your other devices still know what you read; others do not",
                ),
            ] {
                let on = private == value;
                list = list.child(
                    crate::widgets::radio_row(
                        gpui::ElementId::Name(format!("receipts-{value}").into()),
                        label,
                        meaning,
                        on,
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !on {
                            this.send(
                                BackendCommand::Account(AccountCommand::SetPrivateReceipts(value)),
                                cx,
                            );
                        }
                    })),
                );
            }
            column = column.child(list);
        }
        // Delivered receipts are XMPP's; Matrix has none to send.
        if matrix {
            column = column.child(
                div()
                    .t_small()
                    .text_color(palette.muted_foreground)
                    .child("Matrix has no delivered receipts, only read ones."),
            );
        } else {
            let mut list = crate::widgets::radio_list();
            for (value, label, meaning) in [
                (
                    true,
                    "Send delivered receipts",
                    "People see when their messages reach this device",
                ),
                (
                    false,
                    "Do not send delivered receipts",
                    "People are not told when their messages arrive",
                ),
            ] {
                let on = delivered == value;
                list = list.child(
                    crate::widgets::radio_row(
                        gpui::ElementId::Name(format!("delivered-receipts-{value}").into()),
                        label,
                        meaning,
                        on,
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !on {
                            this.send(
                                BackendCommand::Account(AccountCommand::SetReceipts {
                                    read,
                                    delivered: value,
                                }),
                                cx,
                            );
                        }
                    })),
                );
            }
            column = column.child(list);
        }
        column
    }

    /// Which devices can read what the user sends in encrypted chats.
    fn render_key_recipients(
        &self,
        account: &Account,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let mut list = crate::widgets::radio_list();
        for (value, label, meaning) in [
            (
                false,
                "All devices of the people in a chat",
                "Also the ones their owners have not verified",
            ),
            (
                true,
                "Only devices their owners verified",
                "Keeps out devices someone else may have added to an account. People who have not \
                 set up verification cannot read what you send, or hear you in calls",
            ),
        ] {
            let on = account.verified_only == value;
            list = list.child(
                crate::widgets::radio_row(
                    gpui::ElementId::Name(format!("verified-only-{value}").into()),
                    label,
                    meaning,
                    on,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !on {
                        this.send(
                            BackendCommand::Account(AccountCommand::SetVerifiedOnly(value)),
                            cx,
                        );
                    }
                })),
            );
        }
        list
    }

    /// How far back messages can be searched on this device.
    fn render_search_depth(
        &self,
        account: &Account,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let mut list = crate::widgets::radio_list();
        for (value, label, meaning) in [
            (
                false,
                "The last three months",
                "Older messages are loaded when you ask for them in a search",
            ),
            (
                true,
                "Everything",
                "Loads all older messages of your chats in the background. This can take days, \
                 and uses data and space on this device",
            ),
        ] {
            let on = account.loads_history == value;
            list = list.child(
                crate::widgets::radio_row(
                    gpui::ElementId::Name(format!("history-{value}").into()),
                    label,
                    meaning,
                    on,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !on {
                        this.send(
                            BackendCommand::Account(AccountCommand::SetLoadsHistory(value)),
                            cx,
                        );
                    }
                })),
            );
        }
        list
    }

    /// What notifies where a chat has no setting of its own, and the words
    /// that always do.
    fn render_notifications(
        &self,
        defaults: &NotifyDefaults,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let label = |text: &'static str| {
            div()
                .t_small()
                .text_color(palette.muted_foreground)
                .child(text)
        };
        let mut section = div().flex().flex_col().gap_4();
        let mut all = crate::widgets::radio_list();
        for (off, name, meaning) in [
            (false, "Notify me", "As set below and in each chat"),
            (
                true,
                "Notify me of nothing",
                "In any of the account's apps, not even of mentions",
            ),
        ] {
            let on = defaults.all_off == off;
            all = all.child(
                crate::widgets::radio_row(
                    gpui::ElementId::Name(format!("notify-off-{off}").into()),
                    name,
                    meaning,
                    on,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !on {
                        this.send(AccountCommand::SetAllNotificationsOff(off), cx);
                    }
                })),
            );
        }
        section = section.child(all);
        if defaults.all_off {
            return section;
        }
        for (direct, title, chosen) in [
            (true, "Chats with one person", defaults.direct),
            (false, "Rooms", defaults.groups),
        ] {
            let mut list = crate::widgets::radio_list();
            for (level, name, meaning) in [
                (NotifyLevel::All, "All messages", "Every new message"),
                (
                    NotifyLevel::Mentions,
                    "Mentions only",
                    "Messages that mention you or one of your keywords",
                ),
            ] {
                let on = chosen == Some(level);
                list = list.child(
                    crate::widgets::radio_row(
                        gpui::ElementId::Name(format!("notify-{direct}-{name}").into()),
                        name,
                        meaning,
                        on,
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !on {
                            this.send(AccountCommand::SetNotifyDefault { direct, level }, cx);
                        }
                    })),
                );
            }
            section = section.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(label(title))
                    .child(list),
            );
        }
        let alerts = defaults
            .alerts
            .iter()
            .map(|(about, alert)| self.render_alert(*about, *alert, palette, cx));
        if !defaults.alerts.is_empty() {
            section = section.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(row_gap(space::CHIP, 4.))
                    .child(label("How they notify"))
                    .children(alerts),
            );
        }
        let keywords = defaults.keywords.iter().map(|keyword| {
            let word = keyword.clone();
            crate::widgets::Button::new(gpui::ElementId::Name(format!("keyword-{keyword}").into()))
                .accessibility_label(format!("Remove the keyword {keyword}"))
                .flex()
                .items_center()
                .gap_1()
                .max_w_full()
                .pl_3()
                .pr_2()
                .rounded_full()
                .cursor_pointer()
                .hover_fade(palette.muted, palette.fill_hover)
                .tap_height(space::CHIP)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .t_small()
                        .text_color(palette.foreground)
                        .child(keyword.clone()),
                )
                .child(icon(Icon::X, 14., palette.muted_foreground))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let keyword = word.clone();
                    this.send(AccountCommand::SetKeyword { keyword, on: false }, cx);
                }))
        });
        section
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(text_field(
                        "keyword",
                        "Keywords that notify you",
                        &self.keyword,
                        palette,
                        window,
                        cx,
                    )))
                    .child(
                        button(
                            "keyword-submit",
                            "Add",
                            ButtonKind::Secondary,
                            palette,
                            cx.listener(|this, _, window, cx| this.add_keyword(window, cx)),
                        )
                        .min_w(px(crate::widgets::FIELD_ACTION_WIDTH)),
                    ),
            )
            .when(!defaults.keywords.is_empty(), |d| {
                d.child(chip_row().children(keywords))
            })
    }

    /// Whether one kind of notification makes a sound, and counts as a
    /// mention.
    fn render_alert(
        &self,
        about: NotifyAbout,
        alert: Alert,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let name = match about {
            NotifyAbout::Direct => "Chats with one person",
            NotifyAbout::Groups => "Rooms",
            NotifyAbout::Mention => "Mentions of you",
            NotifyAbout::RoomMention => "Mentions of everyone",
            NotifyAbout::Keyword => "Your keywords",
            NotifyAbout::Invite => "Invitations",
            NotifyAbout::Call => "Calls",
        };
        let choice = |label: &'static str, on: bool, changed: Alert| {
            crate::app::choice_chip(format!("alert-{about:?}-{label}"), label, None, on, palette)
                .accessibility_label(format!(
                    "{name}: {label}, {}",
                    if on { "on" } else { "off" }
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let alert = changed;
                    this.send(AccountCommand::SetAlert { about, alert }, cx);
                }))
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .t_body()
                    .text_color(palette.foreground)
                    .child(name),
            )
            .child(choice(
                "Sound",
                alert.sound,
                Alert {
                    sound: !alert.sound,
                    ..alert
                },
            ))
            .child(choice(
                "Highlight",
                alert.highlight,
                Alert {
                    highlight: !alert.highlight,
                    ..alert
                },
            ))
    }

    /// Staying connected while the app is closed, for every account on the
    /// device.
    /// Saving the keys of encrypted messages to a file, and reading one.
    fn render_keys(
        &self,
        account: &Account,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let muted = palette.muted_foreground;
        let mut column = div().flex().flex_col().gap_3();
        let text = match &self.keys {
            None => {
                "A file with the keys of your encrypted messages lets another device or app \
                 read them, also without recovery."
            }
            Some(KeyTransfer::Export) => {
                "Choose a passphrase to protect the file. Whoever has both can read your \
                 encrypted messages up to now."
            }
            Some(KeyTransfer::Import(_)) => "Enter the passphrase the file was saved with.",
        };
        column = column.child(div().t_small().text_color(muted).child(text));
        let working = account.key_file == Some(KeyFile::Working);
        let Some(transfer) = &self.keys else {
            let outcome = match &account.key_file {
                Some(KeyFile::Working) => Some(("One moment…".to_owned(), muted)),
                Some(KeyFile::Exported(Ok(path))) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    Some((format!("Your keys are in {name}."), palette.brand))
                }
                Some(KeyFile::Imported(Ok(0))) => Some((
                    "You had all the keys of that file.".to_owned(),
                    palette.brand,
                )),
                Some(KeyFile::Imported(Ok(1))) => {
                    Some(("Read 1 new key.".to_owned(), palette.brand))
                }
                Some(KeyFile::Imported(Ok(new))) => {
                    Some((format!("Read {new} new keys."), palette.brand))
                }
                Some(KeyFile::Exported(Err(e)) | KeyFile::Imported(Err(e))) => {
                    Some((e.clone(), palette.destructive))
                }
                None => None,
            };
            if let Some((text, color)) = outcome {
                column = column.child(div().t_small().text_color(color).child(text));
            }
            return column.when(!working, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(button(
                            "keys-export",
                            "Export keys",
                            ButtonKind::Secondary,
                            palette,
                            cx.listener(|this, _, window, cx| {
                                this.ask_key_passphrase(KeyTransfer::Export, window, cx)
                            }),
                        ))
                        .child(button(
                            "keys-import",
                            "Import keys",
                            ButtonKind::Secondary,
                            palette,
                            cx.listener(|this, _, window, cx| this.pick_keys(window, cx)),
                        )),
                )
            });
        };
        let export = *transfer == KeyTransfer::Export;
        column = column.child(text_field(
            "keys-passphrase",
            "Passphrase",
            &self.key_passphrase,
            palette,
            window,
            cx,
        ));
        if export {
            column = column.child(text_field(
                "keys-repeat",
                "Passphrase again",
                &self.key_repeat,
                palette,
                window,
                cx,
            ));
        }
        if let Some(problem) = self.key_problem {
            column = column.child(
                div()
                    .t_small()
                    .text_color(palette.destructive)
                    .child(problem),
            );
        }
        column.child(answers(vec![
            button(
                "keys-cancel",
                "Cancel",
                ButtonKind::Outline,
                palette,
                cx.listener(|this, _, _, cx| {
                    this.keys = None;
                    cx.notify();
                }),
            )
            .into_any_element(),
            button(
                "keys-go",
                if export { "Save file" } else { "Import" },
                ButtonKind::Primary,
                palette,
                cx.listener(|this, _, _, cx| this.transfer_keys(cx)),
            )
            .into_any_element(),
        ]))
    }

    /// The passphrase that locks the accounts in the browser.
    fn render_lock(&self, palette: &Palette, window: &Window, cx: &Context<Self>) -> gpui::Div {
        let locked = self.chat.read(cx).storage().has_passphrase();
        let mut column = div().flex().flex_col().gap_3().child(
            div()
                .t_small()
                .text_color(palette.muted_foreground)
                .child(if locked {
                    format!(
                        "{} asks for your passphrase each time it opens here. If you forget it, \
                         you have to sign in to all your accounts again.",
                        app_name()
                    )
                } else {
                    format!(
                        "This browser keeps your passwords, sign-ins and encryption keys where \
                         others who use its profile can read them. With a passphrase they are \
                         encrypted, and {} asks for it each time it opens. It goes for all your \
                         accounts here.",
                        app_name()
                    )
                }),
        );
        let fields = [
            ("lock-current", "Current passphrase"),
            ("lock-new", "New passphrase"),
            ("lock-repeat", "New passphrase again"),
        ];
        for ((id, label), input) in fields.into_iter().zip(&self.lock).skip(!locked as usize) {
            column = column.child(text_field(id, label, input, palette, window, cx));
        }
        if let Some((text, wrong)) = &self.lock_result {
            let color = if *wrong {
                palette.destructive
            } else {
                palette.brand
            };
            column = column.child(div().t_small().text_color(color).child(text.clone()));
        }
        column.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(button(
                    "lock-set",
                    if locked {
                        "Change passphrase"
                    } else {
                        "Set passphrase"
                    },
                    ButtonKind::Secondary,
                    palette,
                    cx.listener(|this, _, window, cx| this.set_passphrase(true, window, cx)),
                ))
                .when(locked, |d| {
                    d.child(button(
                        "lock-off",
                        "Turn off",
                        ButtonKind::Outline,
                        palette,
                        cx.listener(|this, _, window, cx| this.set_passphrase(false, window, cx)),
                    ))
                }),
        )
    }

    /// What Caelum does without its window, on the desktop.
    fn render_running(
        &self,
        state: crate::RunningState,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let app = app_name();
        let choices = |id: &'static str,
                       title: &'static str,
                       now: bool,
                       rows: [(bool, SharedString, SharedString); 2]| {
            let mut list = crate::widgets::radio_list();
            for (value, label, meaning) in rows {
                let on = now == value;
                list = list.child(
                    crate::widgets::radio_row(
                        gpui::ElementId::Name(format!("{id}-{value}").into()),
                        label,
                        meaning,
                        on,
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !on {
                            this.set_running(id, value, cx);
                        }
                    })),
                );
            }
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .t_small()
                        .text_color(palette.muted_foreground)
                        .child(title),
                )
                .child(list)
        };
        let keeps = if state.icon {
            "Messages keep arriving; its icon opens the window again, and quits".into()
        } else {
            format!("Messages keep arriving; starting {app} again opens its window").into()
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(choices(
                RUN_ON,
                "When you close the window",
                state.after_close,
                [
                    (true, "Keep running".into(), keeps),
                    (
                        false,
                        "Quit".into(),
                        "Messages arrive only while the window is open".into(),
                    ),
                ],
            ))
            .child(choices(
                RUN_AT_LOGIN,
                "When you sign in to this computer",
                state.at_login,
                [
                    (
                        true,
                        format!("Start {app}").into(),
                        if state.after_close {
                            "It starts without its window".into()
                        } else {
                            "It opens its window".into()
                        },
                    ),
                    (
                        false,
                        "Do nothing".into(),
                        format!("You start {app} yourself").into(),
                    ),
                ],
            ))
            .child(
                div()
                    .t_meta()
                    .text_color(palette.muted_foreground)
                    .child("Goes for all your accounts on this computer."),
            )
    }

    fn set_running(&mut self, which: &str, on: bool, cx: &mut Context<Self>) {
        let Some(running) = &self.hooks.running else {
            return;
        };
        let set = match which {
            RUN_ON => (running.set_after_close)(on),
            _ => (running.set_at_login)(on),
        };
        crate::set_runs_on((running.state)().after_close, cx);
        if let Err(e) = set {
            self.chat.update(cx, |chat, cx| {
                chat.error = Some(format!("Could not change that: {e}"));
                cx.notify();
            });
        }
        cx.notify();
    }

    fn render_background(
        &self,
        state: crate::BackgroundState,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let app = app_name();
        let mut list = crate::widgets::radio_list();
        for (value, label, meaning) in [
            (
                true,
                "Stay connected",
                format!("Messages arrive while {app} is closed; uses more battery"),
            ),
            (false, "Do not stay connected", closed_meaning(&state, app)),
        ] {
            let on = state.stay_connected == value;
            list = list.child(
                crate::widgets::radio_row(
                    gpui::ElementId::Name(format!("background-{value}").into()),
                    label,
                    meaning,
                    on,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !on {
                        this.hooks.clone().stay_connected(value, &this.chat, cx);
                    }
                })),
            );
        }
        let note = if state.push {
            "Goes for all your accounts on this device.".to_owned()
        } else {
            format!(
                "Goes for all your accounts on this device. To save battery, install a UnifiedPush \
                 app such as ntfy instead: it wakes {app} when a message arrives."
            )
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(list)
            .child(
                div()
                    .t_meta()
                    .text_color(palette.muted_foreground)
                    .child(note),
            )
            .when(state.stay_connected && !state.unrestricted, |d| {
                d.child(div().t_small().text_color(palette.foreground).child(format!(
                    "Android limits what {app} does in the background, which can delay messages \
                     or stop them."
                )))
                .child(div().flex().child(button(
                    "background-unrestricted",
                    "Lift the limits",
                    ButtonKind::Secondary,
                    palette,
                    cx.listener(|this, _, _, _| {
                        if let Some(background) = &this.hooks.background {
                            (background.ask_unrestricted)();
                        }
                    }),
                )))
            })
    }

    fn render_sessions(
        &self,
        account: &Account,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let muted = palette.muted_foreground;
        let mut list = div().flex().flex_col().gap_2();
        match &account.devices {
            None => {
                list = list.child(div().t_small().text_color(muted).child("Loading…"));
            }
            Some(Err(error)) => {
                list = list.child(
                    div()
                        .t_small()
                        .text_color(palette.destructive)
                        .child(format!("Couldn’t list your sessions: {error}")),
                );
            }
            Some(Ok(devices)) => {
                for device in devices {
                    list = list.child(self.render_device(device, account, palette, window, cx));
                }
            }
        }
        list
    }

    /// Whether messages that come while the user is signed out everywhere can
    /// be read later.
    fn render_while_away(
        &self,
        state: &WhileAway,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        // Turned on by now.
        let asking = self.keeping_messages && !state.on;
        let choices = [
            (
                true,
                "Keep new messages readable",
                "Your server holds their keys for you, and only your recovery key opens them",
            ),
            (
                false,
                "Leave new messages locked",
                "You won’t be able to read encrypted messages sent in that time",
            ),
        ];
        let mut list = crate::widgets::radio_list();
        for (keep, label, meaning) in choices {
            let on = (state.on || asking) == keep;
            let id = gpui::ElementId::Name(format!("while-away-{keep}").into());
            let row = crate::widgets::radio_row(id, label, meaning, on, palette);
            list = list.child(row.on_click(cx.listener(move |this, _, window, cx| {
                if on {
                    return;
                }
                this.keeping_messages = false;
                if keep {
                    this.ask_recovery_key(window, cx);
                } else if !asking {
                    this.set_while_away(EncryptionCommand::StopKeysWhileAway, cx);
                }
                cx.notify();
            })));
        }
        let mut column = div().flex().flex_col().gap_3().child(list);
        if asking && !state.busy {
            column = column.child(field_with_button(
                "while-away-key",
                "Recovery key",
                &self.recovery_key,
                "Turn on",
                palette,
                window,
                cx,
                |this, cx| this.keep_messages(cx),
            ));
        }
        let note = match &state.failed {
            _ if state.busy => Some(("One moment…", palette.muted_foreground)),
            Some(reason) => Some((reason.as_str(), palette.destructive)),
            None => None,
        };
        column.when_some(note, |d, (text, color)| {
            d.child(div().t_small().text_color(color).child(text.to_owned()))
        })
    }

    fn render_sign_out_everywhere(
        &self,
        account: &Account,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let column = div().flex().flex_col().gap_3();
        if !self.ending_all {
            return column
                .child(
                    div()
                        .t_small()
                        .text_color(palette.muted_foreground)
                        .child("End all sessions at once, the one on this device too."),
                )
                .child(div().flex().child(button(
                    "settings-sign-out-everywhere",
                    "Sign out everywhere…",
                    ButtonKind::Danger,
                    palette,
                    cx.listener(|this, _, _, cx| {
                        this.ending_all = true;
                        cx.notify();
                    }),
                )));
        }
        column
            .p_3()
            .rounded(px(10.))
            .bg(palette.destructive.opacity(0.1))
            .child(
                div()
                    .t_small()
                    .text_color(palette.foreground)
                    .child(format!(
                        "Sign {} out on all devices, this one too? To read earlier encrypted \
                         messages after signing in again, you need your recovery key or a file \
                         with your exported keys.{}",
                        account.user_id,
                        // The server drops all that signing in made.
                        match account.while_away.as_ref().is_some_and(|away| away.on) {
                            true =>
                                " Encrypted messages sent until then won’t be readable. To keep \
                                 those, sign out of your sessions one by one.",
                            false => "",
                        }
                    )),
            )
            .child(answers(vec![
                button(
                    "settings-sign-out-everywhere-cancel",
                    "Cancel",
                    ButtonKind::Outline,
                    palette,
                    cx.listener(|this, _, _, cx| this.back(false, cx)),
                )
                .into_any_element(),
                button(
                    "settings-sign-out-everywhere-confirm",
                    "Sign out everywhere",
                    ButtonKind::Danger,
                    palette,
                    cx.listener(|this, _, _, cx| {
                        this.ending_all = false;
                        this.send(AccountCommand::SignOutEverywhere, cx);
                        cx.notify();
                    }),
                )
                .into_any_element(),
            ]))
    }

    fn render_device(
        &self,
        device: &Device,
        account: &Account,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let muted = palette.muted_foreground;
        let name = device.name.clone().unwrap_or_else(|| device.id.clone());
        // A session without a name goes by its ID, which then is not
        // repeated under it.
        let mut detail: Vec<String> = device.name.iter().map(|_| device.id.clone()).collect();
        if let Some(ms) = device.last_seen_ms {
            detail.push(format!("active {}", last_seen(ms)));
        }
        if let Some(ip) = &device.last_seen_ip {
            detail.push(ip.clone());
        }
        let (badge_icon, badge_color, badge) = match device.verified {
            Some(true) => (Icon::ShieldCheck, palette.brand, "Verified"),
            Some(false) => (Icon::ShieldAlert, palette.destructive, "Not verified"),
            None => (Icon::Shield, muted, "Unknown"),
        };
        let id = device.id.clone();
        let renaming = self.renaming.as_ref() == Some(&device.id);
        let signing_out = self.signing_out.as_ref() == Some(&device.id);
        let mut row = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(px(10.))
            .border_1()
            .border_color(palette.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(icon(Icon::MonitorSmartphone, 18., palette.foreground))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .truncate()
                                            .t_small()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(palette.foreground)
                                            .child(name.clone()),
                                    )
                                    .when(device.current, |d| {
                                        d.child(tag(
                                            "This device",
                                            palette.brand_wash,
                                            palette.brand,
                                        ))
                                    }),
                            )
                            .child(
                                selectable(
                                    gpui::ElementId::Name(format!("device-{}", device.id).into()),
                                    detail.join(" · "),
                                )
                                .truncate()
                                .t_meta()
                                .text_color(muted),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_1()
                            .child(icon(badge_icon, 14., badge_color))
                            .child(div().t_meta().text_color(badge_color).child(badge)),
                    ),
            );
        if renaming {
            row = row.child(field_with_button(
                "device-name",
                "Session name",
                &self.device_name,
                "Rename",
                palette,
                window,
                cx,
                |this, cx| this.save_device_name(cx),
            ));
        } else if signing_out {
            let needs = account.sign_out_needs.clone();
            let mut confirm = div()
                .flex()
                .flex_col()
                .gap_3()
                .p_3()
                .rounded(px(10.))
                .bg(palette.destructive.opacity(0.1));
            match needs {
                Some(ResetAuth::Password { retry }) => {
                    confirm = confirm
                        .child(
                            div()
                                .t_small()
                                .text_color(palette.foreground)
                                .child(if retry {
                                    "That password is not right. Try again."
                                } else {
                                    "Enter your password to sign the session out."
                                }),
                        )
                        .child(text_field(
                            "device-password",
                            "Password",
                            &self.password,
                            palette,
                            window,
                            cx,
                        ))
                        .child(answers(vec![
                            button(
                                "device-signout-cancel",
                                "Cancel",
                                ButtonKind::Outline,
                                palette,
                                cx.listener(|this, _, _, cx| this.back(false, cx)),
                            )
                            .into_any_element(),
                            button(
                                "device-signout-password",
                                "Sign out",
                                ButtonKind::Danger,
                                palette,
                                cx.listener(|this, _, _, cx| this.sign_out_with_password(cx)),
                            )
                            .into_any_element(),
                        ]));
                }
                Some(ResetAuth::Approve(url)) => {
                    confirm = confirm
                        .child(div().t_small().text_color(palette.foreground).child(
                            "Your server signs sessions out on its account page, which opened \
                             in your browser. Refresh the list once you are done.",
                        ))
                        .child(answers(vec![
                            button(
                                "device-signout-open",
                                "Open again",
                                ButtonKind::Outline,
                                palette,
                                cx.listener(move |this, _, _, cx| this.hooks.open_url(&url, cx)),
                            )
                            .into_any_element(),
                            button(
                                "device-signout-refresh",
                                "Refresh",
                                ButtonKind::Primary,
                                palette,
                                cx.listener(|this, _, _, cx| {
                                    this.signing_out = None;
                                    if let Some(id) = this.open.clone() {
                                        this.chat.update(cx, |chat, cx| chat.list_devices(&id, cx));
                                    }
                                }),
                            )
                            .into_any_element(),
                        ]));
                }
                None => {
                    let id = id.clone();
                    confirm = confirm
                        .child(div().t_small().text_color(palette.foreground).child(format!(
                            "Sign out {name}? It stops getting messages and must sign in again."
                        )))
                        .child(answers(vec![
                            button(
                                "device-signout-cancel",
                                "Cancel",
                                ButtonKind::Outline,
                                palette,
                                cx.listener(|this, _, _, cx| this.back(false, cx)),
                            )
                            .into_any_element(),
                            button(
                                "device-signout-confirm",
                                "Sign out",
                                ButtonKind::Danger,
                                palette,
                                cx.listener(move |this, _, _, cx| {
                                    this.sign_out(id.clone(), None, cx)
                                }),
                            )
                            .into_any_element(),
                        ]));
                }
            }
            row = row.child(confirm);
        } else {
            let rename_id = id.clone();
            let rename_name = name.clone();
            row = row.child(
                div()
                    .flex()
                    .gap_2()
                    .child(button(
                        gpui::ElementId::Name(format!("device-rename-{id}").into()),
                        "Rename",
                        ButtonKind::Outline,
                        palette,
                        cx.listener(move |this, _, window, cx| {
                            this.renaming = Some(rename_id.clone());
                            this.signing_out = None;
                            let name = rename_name.clone();
                            this.device_name.update(cx, |input, cx| {
                                input.set_value(name, window, cx);
                                input.focus(window, cx);
                            });
                            cx.notify();
                        }),
                    ))
                    .when(!device.current, |d| {
                        let id = id.clone();
                        d.child(
                            button(
                                gpui::ElementId::Name(format!("device-signout-{id}").into()),
                                "Sign out",
                                ButtonKind::Outline,
                                palette,
                                cx.listener(move |this, _, window, cx| {
                                    this.signing_out = Some(id.clone());
                                    this.renaming = None;
                                    this.password.update(cx, |input, cx| {
                                        input.set_value("", window, cx);
                                    });
                                    if let Some(account) = this.open.clone() {
                                        this.chat.update(cx, |chat, cx| {
                                            chat.cancel_sign_out(&account, cx)
                                        });
                                    }
                                    cx.notify();
                                }),
                            )
                            .text_color(palette.destructive),
                        )
                    }),
            );
        }
        row.into_any_element()
    }

    fn render_ignored(
        &self,
        account: &Account,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let mut list = div().flex().flex_col().gap_1();
        let blocks = account.protocol.capabilities().blocks_on_server;
        if account.ignored.is_empty() {
            return list.child(div().t_small().text_color(palette.muted_foreground).child(
                if blocks {
                    "Nobody. Block someone from a chat's details or a group chat's members; \
                         your server then drops what they send."
                } else {
                    "Nobody. Ignore someone from a room's members."
                },
            ));
        }
        for user in &account.ignored {
            let id = user.clone();
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .py_1()
                    .child(crate::widgets::avatar(
                        crate::widgets::Face::Person(user),
                        user,
                        28.,
                        palette,
                    ))
                    .child(
                        selectable(
                            gpui::ElementId::Name(format!("ignored-{user}").into()),
                            user.clone(),
                        )
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .t_small()
                        .text_color(palette.foreground),
                    )
                    .child(button(
                        gpui::ElementId::Name(format!("unignore-{user}").into()),
                        if blocks { "Unblock" } else { "Stop ignoring" },
                        ButtonKind::Outline,
                        palette,
                        cx.listener(move |this, _, _, cx| {
                            this.send(
                                AccountCommand::SetIgnored {
                                    user: id.clone(),
                                    ignored: false,
                                },
                                cx,
                            )
                        }),
                    )),
            );
        }
        list
    }

    /// Whose invitations the user takes.
    fn render_invitations(
        &self,
        rules: &InviteRules,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let mut section = div().flex().flex_col().gap_3();
        if let Some(refuses) = rules.refuse_all {
            let mut list = crate::widgets::radio_list();
            for (value, label, meaning) in [
                (
                    false,
                    "People can invite you",
                    "Except the ones you block below",
                ),
                (
                    true,
                    "Nobody can invite you",
                    "Your server turns all invitations down",
                ),
            ] {
                let on = refuses == value;
                let id = gpui::ElementId::Name(format!("refuse-all-{value}").into());
                list = list.child(
                    crate::widgets::radio_row(id, label, meaning, on, palette).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if !on {
                                this.send(AccountCommand::RefuseAllInvites(value), cx);
                            }
                        }),
                    ),
                );
            }
            section = section.child(list);
        }
        section
            .child(self.render_invite_filter(
                InviteFilter::Block,
                &rules.refused,
                palette,
                window,
                cx,
            ))
            .child(self.render_invite_filter(
                InviteFilter::Allow,
                &rules.allowed,
                palette,
                window,
                cx,
            ))
    }

    /// The people and servers whose invitations are blocked, or always
    /// taken, and a field to add to them.
    fn render_invite_filter(
        &self,
        filter: InviteFilter,
        entries: &[String],
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let (id, label, action, undo) = match filter {
            InviteFilter::Block => (
                "refused",
                "Block invitations from a person or a server",
                "Block",
                "Unblock",
            ),
            InviteFilter::Allow => (
                "allowed",
                "Make an exception for a person or a server",
                "Allow",
                "Remove",
            ),
        };
        let rows = entries.iter().map(|from| {
            let entry = from.clone();
            div()
                .flex()
                .items_center()
                .gap_3()
                .py_1()
                .child(
                    selectable(
                        gpui::ElementId::Name(format!("{id}-{from}").into()),
                        from.clone(),
                    )
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .t_small()
                    .text_color(palette.foreground),
                )
                .child(button(
                    gpui::ElementId::Name(format!("{id}-remove-{from}").into()),
                    undo,
                    ButtonKind::Outline,
                    palette,
                    cx.listener(move |this, _, _, cx| {
                        let command = AccountCommand::FilterInvites {
                            from: entry.clone(),
                            filter: None,
                        };
                        this.send(command, cx);
                    }),
                ))
        });
        let rows: Vec<_> = rows.collect();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(text_field(
                        id,
                        label,
                        self.filter_input(filter),
                        palette,
                        window,
                        cx,
                    )))
                    .child(
                        button(
                            gpui::ElementId::Name(format!("{id}-submit").into()),
                            action,
                            ButtonKind::Secondary,
                            palette,
                            cx.listener(move |this, _, window, cx| {
                                this.filter_invites(filter, window, cx)
                            }),
                        )
                        .min_w(px(crate::widgets::FIELD_ACTION_WIDTH)),
                    ),
            )
            .when(filter == InviteFilter::Allow, |d| {
                d.child(div().t_meta().text_color(palette.muted_foreground).child(
                    "Their invitations show although their server is blocked, or a list \
                             you follow bans them.",
                ))
            })
            .when(!rows.is_empty(), |d| {
                d.child(div().flex().flex_col().gap_1().children(rows))
            })
    }

    /// The lists of people, servers and rooms the user keeps away from.
    fn render_policy_lists(
        &self,
        lists: &[PolicyList],
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let followed = lists.iter().map(|list| {
            let id = list.id.0.clone();
            div()
                .flex()
                .items_center()
                .gap_3()
                .py_1()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .t_small()
                                .text_color(palette.foreground)
                                .child(list.name.clone()),
                        )
                        .child(
                            div()
                                .t_meta()
                                .text_color(palette.muted_foreground)
                                .child(banned_by(list)),
                        ),
                )
                .child(button(
                    gpui::ElementId::Name(format!("unfollow-{id}").into()),
                    "Stop following",
                    ButtonKind::Outline,
                    palette,
                    cx.listener(move |this, _, _, cx| {
                        let command = AccountCommand::FollowPolicyList {
                            list: id.clone(),
                            follow: false,
                        };
                        this.send(command, cx);
                    }),
                ))
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().t_small().text_color(palette.muted_foreground).child(
                "Some communities keep lists of spammers and abusers. What those on a list you \
                 follow write in rooms does not show, and they cannot invite you. Chats you have \
                 with one of them stay as they are. A list is a room, which you join to follow it.",
            ))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(text_field(
                        "policy-list",
                        "Address of a list",
                        &self.policy_list,
                        palette,
                        window,
                        cx,
                    )))
                    .child(
                        button(
                            "policy-list-submit",
                            "Follow",
                            ButtonKind::Secondary,
                            palette,
                            cx.listener(|this, _, window, cx| this.follow_list(window, cx)),
                        )
                        .min_w(px(crate::widgets::FIELD_ACTION_WIDTH)),
                    ),
            )
            .when(!lists.is_empty(), |d| {
                d.child(div().flex().flex_col().gap_1().children(followed))
            })
    }

    /// Which pictures show before the user asks for them.
    fn render_pictures(
        &self,
        chosen: MediaPreviews,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let mut list = crate::widgets::radio_list();
        for (show, label, meaning) in [
            (
                ShowPictures::Always,
                "Show them in all rooms",
                "Pictures load as you read",
            ),
            (
                ShowPictures::InPrivateRooms,
                "Hide them in public rooms",
                "In rooms anyone can join, a picture shows once you ask for it, and people show by \
                 their initials",
            ),
            (
                ShowPictures::Never,
                "Hide them everywhere",
                "Each picture shows once you ask for it, and people in group chats show by their \
                 initials",
            ),
        ] {
            let on = chosen.show == show;
            let id = gpui::ElementId::Name(format!("show-pictures-{show:?}").into());
            list = list.child(
                crate::widgets::radio_row(id, label, meaning, on, palette).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if !on {
                            let chosen = MediaPreviews { show, ..chosen };
                            this.send(AccountCommand::SetMediaPreviews(chosen), cx);
                        }
                    },
                )),
            );
        }
        div().flex().flex_col().gap_3().child(list).child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .t_small()
                        .text_color(palette.muted_foreground)
                        .child("Pictures of the people and rooms you are invited by"),
                )
                .child(self.render_choice(
                    "invite-pictures",
                    &[(true, "Show"), (false, "Hide")],
                    chosen.of_invites,
                    palette,
                    cx,
                    move |this, of_invites, cx| {
                        let chosen = MediaPreviews {
                            of_invites,
                            ..chosen
                        };
                        this.send(AccountCommand::SetMediaPreviews(chosen), cx);
                    },
                )),
        )
    }

    /// Goes to a page, or on a phone back to the list of them.
    fn show(&mut self, page: Option<Page>, cx: &mut Context<Self>) {
        self.page = page;
        self.ending_all = false;
        self.keeping_messages = false;
        self.keep = Default::default();
        cx.notify();
    }

    /// The pages there is something on: the account's, then those that are
    /// about the app on this device.
    fn pages(&self, account: &Account, chat: &ChatState) -> Vec<Group<Page>> {
        let entry = |page, label, glyph| Entry { page, label, glyph };
        let matrix = account.protocol == Protocol::Matrix;
        let notifies = account.notify_defaults.is_some()
            || chat.background.is_some()
            || self.hooks.running.is_some();
        let mut entries = vec![entry(Page::Profile, "Profile", Icon::UserRound)];
        if notifies {
            entries.push(entry(Page::Notifications, "Notifications", Icon::Bell));
        }
        entries.push(entry(
            Page::Privacy,
            "Privacy and security",
            Icon::ShieldCheck,
        ));
        if matrix {
            entries.push(entry(Page::Sessions, "Sessions", Icon::MonitorSmartphone));
        }
        entries.push(entry(Page::Account, "Account", Icon::KeyRound));
        let mut device = vec![entry(Page::App, "This app", Icon::SlidersHorizontal)];
        if lock::OFFERED {
            device.push(entry(Page::Lock, "App lock", Icon::LockKeyhole));
        }
        vec![
            Group {
                label: Some(account.user_id.clone().into()),
                entries,
            },
            Group {
                label: Some("This device".into()),
                entries: device,
            },
        ]
    }

    /// What is on a page, part by part.
    fn sections(
        &self,
        page: Page,
        account: &Account,
        narrow: bool,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<(&'static str, gpui::Div)> {
        let chat = self.chat.read(cx);
        let matrix = account.protocol == Protocol::Matrix;
        let mut sections = Vec::new();
        match page {
            Page::Profile => sections.push((
                "How others see you",
                self.render_profile(account, palette, window, cx),
            )),
            Page::Notifications => {
                if let Some(defaults) = &account.notify_defaults {
                    let content = self.render_notifications(defaults, palette, window, cx);
                    sections.push(("What notifies you", content));
                }
                let closed = "While the app is closed";
                if let Some(running) = &self.hooks.running {
                    let state = (running.state)();
                    sections.push((closed, self.render_running(state, palette, cx)));
                }
                if let Some(state) = chat.background.clone() {
                    sections.push((closed, self.render_background(state, palette, cx)));
                }
            }
            Page::Privacy => {
                if account.encryption.is_some() {
                    sections.push((
                        "Encryption and recovery",
                        self.render_encryption(account, palette, cx),
                    ));
                    // A device that is not verified could send nothing.
                    let verified = account
                        .encryption
                        .is_some_and(|e| e.device == DeviceTrust::Verified);
                    if account.protocol.capabilities().device_exclusion
                        && (verified || account.verified_only)
                    {
                        let recipients = self.render_key_recipients(account, palette, cx);
                        sections.push(("Who can read encrypted messages", recipients));
                    }
                    if account.protocol.capabilities().key_files {
                        let keys = self.render_keys(account, palette, window, cx);
                        sections.push(("Message keys", keys));
                    }
                }
                sections.push(("Receipts", self.render_privacy(account, palette, cx)));
                if let Some(rules) = &account.invite_rules {
                    let content = self.render_invitations(rules, palette, window, cx);
                    sections.push(("Invitations", content));
                }
                if let Some(chosen) = account.media_previews {
                    let content = self.render_pictures(chosen, palette, cx);
                    sections.push(("Pictures and videos", content));
                }
                sections.push((
                    if matrix {
                        "Ignored people"
                    } else {
                        "Blocked people"
                    },
                    self.render_ignored(account, palette, cx),
                ));
                if let Some(lists) = &account.policy_lists {
                    let content = self.render_policy_lists(lists, palette, window, cx);
                    sections.push(("Lists of people to keep away from", content));
                }
            }
            Page::Sessions => {
                sections.push((
                    "Where you are signed in",
                    self.render_sessions(account, palette, window, cx),
                ));
                if let Some(state) = &account.while_away {
                    let content = self.render_while_away(state, palette, window, cx);
                    sections.push(("While you are signed out everywhere", content));
                }
                // The server's own page ends the sessions made on it.
                if account.account_page.clone().flatten().is_none() {
                    let content = self.render_sign_out_everywhere(account, palette, cx);
                    sections.push(("Sign out everywhere", content));
                }
            }
            Page::Account => {
                if matrix {
                    let content = self.render_addresses(account, palette, window, cx);
                    sections.push(("Email and phone", content));
                }
                sections.push((
                    "Password",
                    self.render_password(account, palette, window, cx),
                ));
                if let Some(support) = &account.support {
                    let content = self.render_support(support, palette, cx);
                    // What someone comes for whose account does not work.
                    let place = match account.standing {
                        Standing::Good => sections.len(),
                        Standing::Suspended | Standing::Locked => 0,
                    };
                    sections.insert(place, ("Help from your server", content));
                }
                sections.push((
                    "Delete account",
                    self.render_close_account(account, palette, window, cx),
                ));
            }
            Page::App => {
                sections.push(("Theme", self.render_theme(palette, cx)));
                sections.push(("Size", self.render_size(palette, cx)));
                // Phones have no room for the roomy ones.
                if !narrow {
                    sections.push(("Messages", self.render_density(palette, cx)));
                }
                sections.push(("Conversation list", self.render_list_style(palette, cx)));
                sections.push(("Clock", self.render_clock(palette, cx)));
                sections.push((
                    "Account avatar on this device",
                    self.render_color(account, palette, cx),
                ));
                if matrix {
                    let content = self.render_search_depth(account, palette, cx);
                    sections.push(("Message search", content));
                }
                if self.hooks.passphrase_changed.is_some() {
                    sections.push(("Passphrase", self.render_lock(palette, window, cx)));
                }
                sections.push((
                    self.chat.read(cx).t(crate::i18n::Str::Language),
                    self.render_language(palette, cx),
                ));
                sections.push((
                    self.chat.read(cx).t(crate::i18n::Str::Backup),
                    self.render_backup(palette, window, cx),
                ));
                sections.push(("GIF search", self.render_gif_search(palette, window, cx)));
                sections.push(("About", self.render_about(palette, cx)));
            }
            Page::Lock => {
                sections.push((
                    "App password",
                    self.render_app_password(palette, window, cx),
                ));
                sections.push((
                    "Too many wrong passwords",
                    self.render_erasing(palette, window, cx),
                ));
                sections.push(("Screenshots", self.render_screenshots(palette, cx)));
            }
        }
        sections
    }

    /// A choice of one among a few that need no explanation.
    fn render_choice<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        choices: &[(T, &'static str)],
        chosen: T,
        palette: &Palette,
        cx: &Context<Self>,
        choose: impl Fn(&mut Self, T, &mut Context<Self>) + Copy + 'static,
    ) -> gpui::Div {
        chip_row().children(choices.iter().map(|&(value, label)| {
            let on = value == chosen;
            let mark = on.then(|| icon(Icon::Check, 14., palette.primary_foreground));
            choice_chip(format!("{id}-{label}"), label, mark, on, palette).on_click(cx.listener(
                move |this, _, _, cx| {
                    choose(this, value, cx);
                    cx.notify();
                },
            ))
        }))
    }

    fn render_theme(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        self.render_choice(
            "settings-theme",
            &[
                (ThemeChoice::System, "Like the system"),
                (ThemeChoice::Light, "Light"),
                (ThemeChoice::Dark, "Dark"),
            ],
            self.chat.read(cx).theme(),
            palette,
            cx,
            |this, choice, cx| this.chat.update(cx, |chat, cx| chat.set_theme(choice, cx)),
        )
    }

    fn render_density(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        self.render_choice(
            "settings-density",
            &[(false, "Roomy"), (true, "Compact")],
            self.chat.read(cx).compact(),
            palette,
            cx,
            |this, compact, cx| {
                this.chat.update(cx, |chat, cx| {
                    if chat.compact() != compact {
                        chat.toggle_compact(cx);
                    }
                })
            },
        )
    }

    /// What the list says of each conversation.
    fn render_list_style(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        self.render_choice(
            "settings-list",
            &[(false, "Names"), (true, "Pictures and last messages")],
            self.chat.read(cx).detailed_list(),
            palette,
            cx,
            |this, on, cx| {
                this.chat
                    .update(cx, |chat, cx| chat.set_detailed_list(on, cx))
            },
        )
    }

    /// The language the app speaks, and translations aim for.
    fn render_language(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        let chosen = self.chat.read(cx).language();
        let mut row = div().flex().flex_wrap().gap_2();
        for language in crate::i18n::Language::ALL {
            let label = format!("{} · {}", language.native_name(), language.name());
            let on = language == chosen;
            let mark = on.then(|| icon(Icon::Check, 14., palette.primary_foreground));
            row = row.child(
                choice_chip(
                    format!("language-{}", language.code()),
                    label,
                    mark,
                    on,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.chat
                        .update(cx, |chat, cx| chat.set_language(language, cx));
                    cx.notify();
                })),
            );
        }
        div().flex().flex_col().gap_3().child(row).child(
            div().t_small().text_color(palette.muted_foreground).child(
                "Menus and settings follow this where they are translated; \
                     anything not yet translated stays in English. Message \
                     translation also aims for this language.",
            ),
        )
    }

    /// A backup of the accounts, keys and configuration on this
    /// device, sealed with a passphrase; and importing one, here or
    /// from Conversations or Cheogram.
    fn render_backup(&self, palette: &Palette, window: &Window, cx: &Context<Self>) -> gpui::Div {
        let mut column = div().flex().flex_col().gap_3().child(
            div()
                .t_small()
                .text_color(palette.muted_foreground)
                .child(format!(
                    "Export saves your accounts, keys and settings on this device \
                     into one file sealed with a passphrase of at least 8 \
                     characters. Import reads that file, or a Conversations or \
                     Cheogram backup (.ceb) opened with that account's password. \
                     Restart {} after importing so the accounts sign in.",
                    app_name()
                )),
        );
        column = column.child(text_field(
            "backup-passphrase",
            "Backup passphrase, or the account password for a .ceb",
            &self.backup_passphrase,
            palette,
            window,
            cx,
        ));
        if let Some((text, wrong)) = &self.backup_result {
            let color = if *wrong {
                palette.destructive
            } else {
                palette.brand
            };
            column = column.child(div().t_small().text_color(color).child(text.clone()));
        }
        column.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(button(
                    "backup-export",
                    "Export backup",
                    ButtonKind::Secondary,
                    palette,
                    cx.listener(|this, _, _, cx| this.export_backup(cx)),
                ))
                .child(button(
                    "backup-import",
                    "Import backup",
                    ButtonKind::Outline,
                    palette,
                    cx.listener(|this, _, window, cx| this.import_backup(window, cx)),
                )),
        )
    }

    fn export_backup(&mut self, cx: &mut Context<Self>) {
        let passphrase = self.backup_passphrase.read(cx).value().to_string();
        let storage = self.chat.read(cx).storage().clone();
        let file = match caelum_core::backup::export(&storage, &passphrase) {
            Ok(file) => file,
            Err(e) => {
                self.backup_result = Some((format!("{e:#}"), true));
                cx.notify();
                return;
            }
        };
        let name = caelum_core::backup::suggested_name();
        if let Some(publish) = self.hooks.save_download.clone() {
            let staging = match self.chat.read(cx).staging_path() {
                Ok(path) => path,
                Err(e) => {
                    self.backup_result = Some((format!("Could not save the file: {e}"), true));
                    cx.notify();
                    return;
                }
            };
            let written = caelum_core::fs::write(&staging, &file);
            if let Err(e) = written {
                self.backup_result = Some((format!("Could not save the file: {e}"), true));
                cx.notify();
                return;
            }
            let published = cx.background_executor().spawn(async move {
                let result = publish(&staging, &name);
                let _ = caelum_core::fs::remove_file(&staging);
                result
            });
            cx.spawn(async move |this, cx| {
                let result = published.await;
                let _ = this.update(cx, |this, cx| {
                    this.backup_result = Some(match result {
                        Ok(place) => (format!("Backup saved to {place}."), false),
                        Err(e) => (format!("Could not save the file: {e}"), true),
                    });
                    cx.notify();
                });
            })
            .detach();
        } else {
            let picked = cx.prompt_for_new_path(&crate::downloads_directory(), Some(&name));
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(path))) = picked.await {
                    let result = caelum_core::fs::write(&path, &file);
                    let _ = this.update(cx, |this, cx| {
                        this.backup_result = Some(match result {
                            Ok(()) => (format!("Backup saved to {}.", path.display()), false),
                            Err(e) => (format!("Could not save the file: {e}"), true),
                        });
                        cx.notify();
                    });
                }
            })
            .detach();
        }
        cx.notify();
    }

    fn import_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let passphrase = self.backup_passphrase.read(cx).value().to_string();
        if passphrase.is_empty() {
            self.backup_result = Some((
                "Type the backup passphrase first, or the account password for a .ceb.".into(),
                true,
            ));
            cx.notify();
            return;
        }
        let picked = crate::pick_file(&self.hooks, "Import backup", cx);
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await;
            let _ = this.update_in(cx, |this, _window, cx| match picked {
                Ok(Some(path)) => {
                    let storage = this.chat.read(cx).storage().clone();
                    let result = caelum_core::fs::read(&path)
                        .map_err(anyhow::Error::from)
                        .and_then(|file| {
                            caelum_core::backup::import_any(&storage, &file, &passphrase)
                        });
                    this.backup_result = Some(match result {
                        Ok(summary) => (
                            format!(
                                "Imported {}. Restart {} so the accounts sign in. {}",
                                summary.accounts.join(", "),
                                app_name(),
                                summary.notes.join(" ")
                            ),
                            false,
                        ),
                        Err(e) => (format!("{e:#}"), true),
                    });
                    cx.notify();
                }
                Ok(None) => {}
                Err(e) => {
                    this.backup_result = Some((format!("Could not open the file: {e:#}"), true));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// GIF search with the user's own KLIPY key: Caelum ships no key
    /// of its own, so each user makes a KLIPY account and adds theirs.
    fn render_gif_search(
        &self,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let saved = self.chat.read(cx).klipy_key().is_some();
        let mut column = div().flex().flex_col().gap_3().child(
            div()
                .t_small()
                .text_color(palette.muted_foreground)
                .child(format!(
                    "Searching GIFs goes through KLIPY with your own API key; {} has \
                     none of its own. Make a free account at partner.klipy.com, open \
                     API Keys, add a platform and copy the key it makes. A new key \
                     starts in testing mode, 100 searches an hour. The key stays on \
                     this device, and searches go to KLIPY with it.",
                    app_name()
                )),
        );
        if saved {
            column = column.child(
                div()
                    .t_small()
                    .text_color(palette.brand)
                    .child("A key is saved on this device. Type a new one to replace it."),
            );
        }
        column = column.child(text_field(
            "klipy-key",
            "KLIPY API key",
            &self.klipy_key,
            palette,
            window,
            cx,
        ));
        if let Some((text, wrong)) = &self.klipy_result {
            let color = if *wrong {
                palette.destructive
            } else {
                palette.brand
            };
            column = column.child(div().t_small().text_color(color).child(text.clone()));
        }
        column.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(button(
                    "klipy-sign-up",
                    "Make a KLIPY account",
                    ButtonKind::Secondary,
                    palette,
                    cx.listener(|this, _, _, cx| {
                        this.hooks.open_url(caelum_core::gifs::SIGN_UP, cx)
                    }),
                ))
                .child(button(
                    "klipy-save",
                    "Save key",
                    ButtonKind::Secondary,
                    palette,
                    cx.listener(|this, _, window, cx| this.save_klipy_key(window, cx)),
                ))
                .when(saved, |d| {
                    d.child(button(
                        "klipy-test",
                        "Test key",
                        ButtonKind::Outline,
                        palette,
                        cx.listener(|this, _, _, cx| this.test_klipy_key(cx)),
                    ))
                    .child(button(
                        "klipy-remove",
                        "Remove key",
                        ButtonKind::Outline,
                        palette,
                        cx.listener(|this, _, _, cx| {
                            this.chat
                                .update(cx, |chat, cx| chat.set_klipy_key(None, cx));
                            this.klipy_result = Some(("Key removed.".into(), false));
                            cx.notify();
                        }),
                    ))
                }),
        )
    }

    fn save_klipy_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.klipy_key.read(cx).value().trim().to_owned();
        if key.is_empty() {
            self.klipy_result = Some(("Type the key KLIPY made for you first.".into(), true));
            cx.notify();
            return;
        }
        self.chat
            .update(cx, |chat, cx| chat.set_klipy_key(Some(key), cx));
        self.klipy_key
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.klipy_result = Some(("Key saved. GIF search is on.".into(), false));
        cx.notify();
    }

    /// Asks KLIPY for its categories with the saved key, to say
    /// whether the key works.
    fn test_klipy_key(&mut self, cx: &mut Context<Self>) {
        let Some(base) = self.chat.read(cx).klipy_key().map(caelum_core::gifs::base) else {
            return;
        };
        self.klipy_result = Some(("Asking KLIPY…".into(), false));
        let (tx, rx) = async_channel::bounded(1);
        self.chat.read(cx).spawn_net(async move {
            let _ = tx.send(caelum_core::gifs::categories(&base).await).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(answer) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.klipy_result = Some(match answer {
                        Ok(categories) => (
                            format!(
                                "The key works: KLIPY offered {} categories.",
                                categories.len()
                            ),
                            false,
                        ),
                        Err(e) => (format!("KLIPY did not accept it: {e:#}"), true),
                    });
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn render_clock(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        self.render_choice(
            "settings-clock",
            &[(false, "24 hours"), (true, "12 hours")],
            self.chat.read(cx).twelve_hours(),
            palette,
            cx,
            |this, on, cx| {
                this.chat
                    .update(cx, |chat, cx| chat.set_twelve_hours(on, cx))
            },
        )
    }

    /// How large everything is, with the steps the zoom shortcuts take.
    fn render_size(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        let step = |id: &'static str, glyph: Icon, label: &'static str, step: i32| {
            icon_button(
                id,
                glyph,
                label,
                palette,
                cx.listener(move |this, _, _, cx| crate::zoom::change(step, &this.chat, cx)),
            )
            .colors(palette.muted, palette.fill_selected)
        };
        let factor = crate::zoom::factor();
        chip_row()
            .items_center()
            .child(step("settings-smaller", Icon::Minus, "Smaller", -1))
            .child(
                div()
                    .w(px(48.))
                    .text_center()
                    .t_small()
                    .text_color(palette.foreground)
                    .child(format!("{:.0}%", factor * 100.)),
            )
            .child(step("settings-larger", Icon::Plus, "Larger", 1))
            .when(factor != 1., |d| {
                d.child(button(
                    "settings-size-reset",
                    "Reset",
                    ButtonKind::Ghost,
                    palette,
                    cx.listener(|this, _, _, cx| crate::zoom::change(0, &this.chat, cx)),
                ))
            })
    }

    /// The color that tells the account from the user's others here, in
    /// place of its picture.
    fn render_color(&self, account: &Account, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        let chosen = self.chat.read(cx).account_color(&account.id);
        let swatches = ACCOUNT_COLORS.map(|(name, fill)| {
            let selected = chosen == fill;
            let id = account.id.clone();
            let bg = fill
                .map(|rgb| gpui::rgb(rgb).into())
                .unwrap_or(palette.muted);
            let label = match fill {
                Some(_) => name.to_owned(),
                None => "Your picture".to_owned(),
            };
            let swatch =
                crate::widgets::Button::new(gpui::ElementId::Name(format!("avatar-{name}").into()))
                    .accessibility_label(format!("{label} as the account's avatar"))
                    .selected(selected)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .size(px(space::TOUCH))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.chat
                            .update(cx, |chat, cx| chat.set_account_color(id.clone(), fill, cx));
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(SWATCH))
                            .bg(bg)
                            .rounded_full()
                            .when(selected || fill.is_none(), |d| {
                                d.child(icon(
                                    if selected { Icon::Check } else { Icon::X },
                                    16.,
                                    crate::theme::contrasting_ink(bg),
                                ))
                            }),
                    );
            crate::widgets::with_tooltip(swatch, label)
        });
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .t_small()
                    .text_color(palette.muted_foreground)
                    .child("Tells your accounts apart. Only you see it."),
            )
            .child(
                // Each swatch is smaller than what a finger reaches.
                div()
                    .flex()
                    .flex_wrap()
                    .icon_flush(px(space::TOUCH), SWATCH)
                    .children(swatches),
            )
    }

    /// What the dialog about encryption does, and the way there.
    fn render_encryption(
        &self,
        account: &Account,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let verified = account
            .encryption
            .is_some_and(|e| e.device == DeviceTrust::Verified);
        let (glyph, color, text) = if verified {
            (Icon::ShieldCheck, palette.brand, "This device is verified.")
        } else {
            (
                Icon::Shield,
                palette.muted_foreground,
                "This device is not verified yet.",
            )
        };
        let id = account.id.clone();
        form_row()
            .child(icon(glyph, 18., color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .t_small()
                    .text_color(palette.foreground)
                    .child(text),
            )
            .child(button(
                "settings-encryption",
                if verified { "Manage" } else { "Verify" },
                ButtonKind::Outline,
                palette,
                cx.listener(move |_, _, _, cx| cx.emit(SettingsEvent::Security(id.clone()))),
            ))
    }

    fn render_about(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        div().flex().child(button(
            "settings-about",
            format!("About {}", app_name()),
            ButtonKind::Outline,
            palette,
            cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::About)),
        ))
    }
}

impl Render for SettingsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::get(cx);
        let open = self.open.clone();
        let exists = open
            .as_ref()
            .is_some_and(|id| self.chat.read(cx).account(id).is_some());
        let Some(shown) = crate::motion::presence(
            "settings-dialog",
            exists,
            Duration::from_millis(200),
            window,
            cx,
        ) else {
            return div().into_any_element();
        };
        let chat = self.chat.read(cx);
        let Some(account) = open.as_ref().and_then(|id| chat.account(id)) else {
            // The account went away, or the panel closed: nothing to show
            // while it fades.
            if open.is_some() {
                self.open = None;
            }
            return div().into_any_element();
        };
        let narrow = crate::zoom::viewport_width(window) < crate::app::WIDE_LAYOUT;
        let this = cx.entity();
        let pick = this.clone();
        let pages = Pages {
            id: "settings",
            title: "Settings".into(),
            groups: self.pages(account, chat),
            chosen: self.page,
            narrow,
            pick: Rc::new(move |page, _, cx| {
                pick.update(cx, |this, cx| this.show(page, cx));
            }),
            close: Rc::new(move |_, cx| {
                this.update(cx, |this, cx| {
                    this.open = None;
                    cx.notify();
                })
            }),
        };
        pages.render(&self.hooks, &self.keep, shown, &palette, |page| {
            self.sections(page, account, narrow, &palette, window, cx)
                .into_iter()
                .map(|(title, content)| section(title, &palette).child(content))
                .collect()
        })
    }
}

/// Whether the user shows as there: what can be picked, and its name.
///
/// XMPP has busy but no invisibility: unavailable presence would stop the
/// server delivering messages. Matrix has it the other way round.
pub fn presence_choices(protocol: Protocol) -> impl Iterator<Item = (Presence, &'static str)> {
    let can = protocol.capabilities();
    [
        Some((Presence::Online, "Online")),
        Some((Presence::Away, "Away")),
        can.invisible.then_some((Presence::Offline, "Invisible")),
        can.busy.then_some((Presence::Busy, "Busy")),
    ]
    .into_iter()
    .flatten()
}

/// A chip to pick a presence with, its color before its name. `place` tells
/// those of one row from those of another.
pub fn presence_chip(
    place: &'static str,
    presence: Presence,
    label: &'static str,
    on: bool,
    palette: &Palette,
) -> crate::motion::HoverFade<gpui_base::Button> {
    let rest = match on {
        true => palette.brand_wash,
        false => gpui::transparent_black(),
    };
    crate::widgets::Button::new(gpui::ElementId::Name(
        format!("{place}-presence-{label}").into(),
    ))
    .accessibility_label(label)
    .role(gpui::Role::RadioButton)
    .selected(on)
    .hover_fade(rest, if on { rest } else { palette.fill_hover })
    .flex()
    .items_center()
    .gap_2()
    .px(px(space::CHIP_PADDING))
    .tap_height(space::CHIP)
    .rounded(px(6.))
    .border_1()
    .border_color(if on { palette.brand } else { palette.border })
    .t_small()
    .text_color(palette.foreground)
    .cursor_pointer()
    .child(
        div()
            .size(px(8.))
            .rounded_full()
            .bg(palette.presence(presence)),
    )
    .child(label)
}

/// The answers under a question, sharing its width.
fn answers(buttons: Vec<AnyElement>) -> gpui::Div {
    div().flex().flex_wrap().gap_2().children(
        buttons
            .into_iter()
            // Wide enough for the longest; under each other where two such
            // do not fit.
            .map(|button| {
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(128.))
                    .child(button)
            }),
    )
}

#[allow(clippy::too_many_arguments)]
fn field_with_button(
    id: &'static str,
    label: &'static str,
    input: &Entity<InputState>,
    action: &'static str,
    palette: &Palette,
    window: &Window,
    cx: &Context<SettingsPanel>,
    submit: impl Fn(&mut SettingsPanel, &mut Context<SettingsPanel>) + 'static,
) -> gpui::Div {
    div()
        .flex()
        .items_end()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(text_field(id, label, input, palette, window, cx)),
        )
        .child(
            button(
                format!("{id}-submit"),
                action,
                ButtonKind::Secondary,
                palette,
                cx.listener(move |this, _, _, cx| {
                    submit(this, cx);
                    cx.notify();
                }),
            )
            .min_w(px(crate::widgets::FIELD_ACTION_WIDTH)),
        )
}

/// "today 14:05", "yesterday", "on Mar 3" for when a session was last
/// active.
pub(crate) fn last_seen(ms: i64) -> String {
    use chrono::{Datelike as _, Local};
    let Some(t) = crate::times::local(ms) else {
        return String::new();
    };
    let now = Local::now();
    match (now.date_naive() - t.date_naive()).num_days() {
        ..=0 => format!("today {}", crate::times::format_time(ms)),
        1 => "yesterday".to_owned(),
        2..=6 => format!("on {}", t.format("%A")),
        _ if t.year() == now.year() => format!("on {}", t.format("%b %-d")),
        _ => format!("on {}", t.format("%b %-d, %Y")),
    }
}

/// How messages arrive while the app is closed, unless it stays connected.
fn closed_meaning(state: &crate::BackgroundState, app: &str) -> String {
    match &state.push_app {
        Some(name) if state.push => format!("{name} wakes {app} for new messages"),
        _ if state.push => format!("Your push service wakes {app} for new messages"),
        _ => format!("Messages arrive only while {app} is open or in your recent apps"),
    }
}

#[cfg(test)]
mod tests {
    use super::closed_meaning;

    #[test]
    fn the_push_app_is_named() {
        let mut state = crate::BackgroundState::default();
        assert!(closed_meaning(&state, "Vireo").starts_with("Messages arrive only"));
        state.push = true;
        assert!(closed_meaning(&state, "Vireo").starts_with("Your push service wakes"));
        state.push_app = Some("Cheogram".into());
        assert_eq!(
            closed_meaning(&state, "Vireo"),
            "Cheogram wakes Vireo for new messages"
        );
    }
}
