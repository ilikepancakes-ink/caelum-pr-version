// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The sign-in form for a new account.

use std::sync::Arc;

use crate::about::AboutPanel;
use crate::layout::reach;
use crate::zoom::px;
use caelum_core::{
    AccountId, LoginRequest, PasswordReset, Protocol, SessionEnd, SignInCode, SignInQr,
};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, Image, ImageFormat,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, img,
    prelude::FluentBuilder as _,
};
use gpui_base::input::{InputEvent, InputState};

use crate::icons::Icon;
use crate::motion::HoverFadeExt as _;
use crate::state::{ChatEvent, ChatState};
use crate::theme::{Palette, Type as _};
use crate::widgets::{
    ButtonKind, announced, button, icon_button_in, icon_label_button, radio_list, radio_row,
    selectable, target_size, text_field, text_field_with,
};
use crate::{PlatformHooks, app_name};

/// A browser can reach an XMPP server only over WebSocket or BOSH, never
/// a host and port, and finds them through the server's host-meta.
#[cfg(not(target_family = "wasm"))]
const XMPP_HOST_PLACEHOLDER: &str = "host[:port] or xmpps://, wss://, https:// URL";
#[cfg(target_family = "wasm")]
const XMPP_HOST_PLACEHOLDER: &str = "wss:// or https:// (BOSH) URL";
#[cfg(not(target_family = "wasm"))]
const XMPP_HOST_HINT: &str = "Only needed when your server's DNS doesn't name its host.";
#[cfg(target_family = "wasm")]
const XMPP_HOST_HINT: &str = "Only needed when your server doesn't publish its address.";
/// How high the links between the fields are.
const LINK: f32 = 28.;

/// Signing in on the server's own page: elsewhere in the browser, and in
/// the browser in a new tab, which it may block as a pop-up.
#[cfg(not(target_family = "wasm"))]
mod browser_sign_in {
    pub const BUTTON: &str = "Continue in the browser";
    pub const HINT: &str = "Use your browser for single sign-on.";
    pub const WAIT_TITLE: &str = "Continue in your browser";
    pub const WAIT_TEXT: &str = "Sign in on your homeserver's page, which opened in your browser.";
}
#[cfg(target_family = "wasm")]
mod browser_sign_in {
    pub const BUTTON: &str = "Sign in on the server's page";
    pub const HINT: &str = "Opens in a new tab, for single sign-on.";
    pub const WAIT_TITLE: &str = "Continue in the new tab";
    pub const WAIT_TEXT: &str = "Sign in on your homeserver's page, in the tab that opened. If \
                                 the browser blocked it, open it again.";
}

/// How the user signs in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    /// With the password typed into the form.
    Password,
    /// On the homeserver's page, in this device's browser.
    Browser,
    /// With a code entered on another device.
    Code,
    /// With a QR code shown here, which a signed-in device scans.
    Qr,
}

/// What the form is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    SignIn,
    /// Creating an account.
    Register,
    /// Setting a new password with the help of an email, and signing in with
    /// it.
    Reset,
}

/// An account here whose session the server ended.
struct Again {
    account: AccountId,
    user_id: String,
    end: SessionEnd,
}

impl Again {
    fn text(&self) -> &'static str {
        match self.end {
            SessionEnd::DeviceKept => {
                "Your server asks you to sign in again. Your messages and their keys are still \
                 on this device."
            }
            SessionEnd::DeviceRemoved => {
                "Your server removed this device, so signing in makes it a new one. To read \
                 earlier encrypted messages, it needs your recovery key or another device of \
                 yours. Messages that were still waiting to be sent are lost."
            }
        }
    }
}

pub struct LoginView {
    chat: Entity<ChatState>,
    about: Entity<AboutPanel>,
    protocol: Protocol,
    user: Entity<InputState>,
    server: Entity<InputState>,
    password: Entity<InputState>,
    /// A registration token, for servers that ask one to create accounts.
    token: Entity<InputState>,
    form: Form,
    /// The address the email for a new password or a new account goes to.
    email: Entity<InputState>,
    /// Whether a new password signs the account's other devices out.
    sign_out_others: bool,
    /// The form signs in to this account again.
    again: Option<Again>,
    pub pending: bool,
    /// Signing in with a QR code, scanned here or shown.
    qr_login: bool,
    /// Where that stands when it is shown here.
    qr_step: Option<SignInQr>,
    /// The digits the device that scanned it shows.
    digits: Entity<InputState>,
    /// The sign-in page open in the browser, while the backend waits for it.
    browser_url: Option<String>,
    /// The code to enter on another device, while the backend waits for it.
    code: Option<SignInCode>,
    /// The address that got an email with a link, while the backend waits for
    /// the user to open it.
    emailed: Option<String>,
    hooks: PlatformHooks,
    /// Importing a backup instead of signing in.
    backup_open: bool,
    backup_passphrase: Entity<InputState>,
    backup_result: Option<(String, bool)>,
    error: Option<String>,
    /// Whether the server field shows when it is not needed.
    show_server: bool,
    /// Whether the ways to sign in with another device show.
    show_ways: bool,
    /// Whether the password shows as typed rather than as dots.
    password_shown: bool,
    logo: Arc<Image>,
    /// Whether a "Cancel" button is shown (accounts already exist).
    pub can_cancel: bool,
    pub cancelled: bool,
    _subscriptions: Vec<Subscription>,
}

impl LoginView {
    pub fn new(
        chat: Entity<ChatState>,
        about: Entity<AboutPanel>,
        hooks: PlatformHooks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (user, server) = match caelum_core::app().protocol {
            Protocol::Matrix => ("@you:matrix.org", "matrix.org"),
            Protocol::Xmpp => ("you@example.org", XMPP_HOST_PLACEHOLDER),
        };
        let user = cx.new(|cx| InputState::new(window, cx).placeholder(user));
        let backup_passphrase = cx.new(|cx| InputState::new(window, cx).masked(true));
        let server = cx.new(|cx| InputState::new(window, cx).placeholder(server));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Password")
        });
        let token =
            cx.new(|cx| InputState::new(window, cx).placeholder("Only if your server asks"));

        let digits = cx.new(|cx| InputState::new(window, cx).placeholder("00"));
        let email = cx.new(|cx| InputState::new(window, cx).placeholder("you@example.org"));

        hooks.bind_input(&digits, crate::ime::Field::Secret, window, cx);
        hooks.bind_input(&user, crate::ime::Field::Address, window, cx);
        hooks.bind_input(&server, crate::ime::Field::Address, window, cx);
        hooks.bind_input(&email, crate::ime::Field::Address, window, cx);
        hooks.bind_input(&password, crate::ime::Field::Secret, window, cx);
        hooks.bind_input(&token, crate::ime::Field::Secret, window, cx);

        let mut subscriptions =
            vec![
                cx.subscribe(&chat, |this, _, event: &ChatEvent, cx| match event {
                    ChatEvent::LoginFailed(reason) => {
                        this.pending = false;
                        this.leave_steps();
                        this.error = Some(reason.clone());
                        cx.notify();
                    }
                    ChatEvent::LoginSucceeded(_) => {
                        this.pending = false;
                        this.leave_steps();
                        this.error = None;
                        cx.notify();
                    }
                    ChatEvent::ContinueInBrowser(url) => {
                        if this.pending {
                            this.hooks.open_url(url, cx);
                            this.browser_url = Some(url.clone());
                            cx.notify();
                        }
                    }
                    ChatEvent::SignInCode(code) => {
                        if this.pending {
                            this.code = Some(code.clone());
                            cx.notify();
                        }
                    }
                    ChatEvent::OpenLinkInEmail(address) => {
                        if this.pending {
                            this.emailed = Some(address.clone());
                            cx.notify();
                        }
                    }
                    ChatEvent::SignInQr(step) => {
                        if this.pending {
                            this.qr_step = Some(step.clone());
                            cx.notify();
                        }
                    }
                    ChatEvent::TimelineChanged(..)
                    | ChatEvent::ReadUpTo(..)
                    | ChatEvent::PreviewChanged(..)
                    | ChatEvent::TextPictureLoaded(_)
                    | ChatEvent::LinkPreviewChanged(..)
                    | ChatEvent::RoomLinked(..)
                    | ChatEvent::ConversationReady(..)
                    | ChatEvent::NotReady(..)
                    | ChatEvent::MessageFound(..)
                    | ChatEvent::Notify(..)
                    | ChatEvent::DismissNotification(..)
                    | ChatEvent::PushKey(..)
                    | ChatEvent::Arriving(..)
                    | ChatEvent::Saved(..)
                    | ChatEvent::SaveFailed(..)
                    | ChatEvent::PackFailed(..) => {}
                }),
            ];
        subscriptions.push(cx.observe(&chat, |this, _, cx| {
            if this.qr_login {
                cx.notify();
            }
        }));
        subscriptions.push(
            cx.subscribe(&digits, |this, _, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => this.send_digits(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
        );
        for input in [&user, &server, &password, &token, &email] {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::PressEnter { .. } => this.submit(window, cx),
                        // Whether the server is needed follows what is typed.
                        InputEvent::Change => cx.notify(),
                        _ => {}
                    }
                },
            ));
        }
        Self {
            chat,
            about,
            protocol: caelum_core::app().protocol,
            user,
            server,
            password,
            token,
            form: Form::SignIn,
            email,
            sign_out_others: false,
            again: None,
            pending: false,
            qr_login: false,
            qr_step: None,
            digits,
            browser_url: None,
            code: None,
            emailed: None,
            hooks,
            backup_open: false,
            backup_passphrase,
            backup_result: None,
            error: None,
            show_server: false,
            show_ways: false,
            password_shown: false,
            logo: Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                caelum_core::app().logo.to_vec(),
            )),
            can_cancel: false,
            cancelled: false,
            _subscriptions: subscriptions,
        }
    }

    /// Leaves the steps that follow the form: whatever the backend waited
    /// for, it no longer does.
    fn leave_steps(&mut self) {
        self.qr_login = false;
        self.qr_step = None;
        self.browser_url = None;
        self.code = None;
        self.emailed = None;
    }

    /// Clears the form for adding another account.
    pub fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for input in [
            &self.user,
            &self.password,
            &self.token,
            &self.digits,
            &self.email,
        ] {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.form = Form::SignIn;
        self.sign_out_others = false;
        self.again = None;
        self.error = None;
        self.pending = false;
        self.leave_steps();
        self.cancelled = false;
        self.password_shown = false;
        self.password
            .update(cx, |input, cx| input.set_masked(true, window, cx));
        cx.notify();
    }

    /// Clears the form for signing in again to an account whose session the
    /// server ended.
    pub fn ask_again(&mut self, account: &AccountId, window: &mut Window, cx: &mut Context<Self>) {
        self.reset(window, cx);
        self.can_cancel = true;
        self.again = self.chat.read(cx).account(account).and_then(|a| {
            Some(Again {
                account: a.id.clone(),
                user_id: a.user_id.clone(),
                end: a.ended?,
            })
        });
        self.password.update(cx, |s, cx| s.focus(window, cx));
    }

    /// Asks what it takes to set a new password. What was typed to sign in
    /// says who and where already, as far as it can.
    fn forgot_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form = Form::Reset;
        self.error = None;
        if self.again.is_none() {
            let user = self.user.read(cx).value().trim().to_owned();
            if let Some((_, server)) = user.strip_prefix('@').and_then(|id| id.split_once(':')) {
                if self.server.read(cx).value().trim().is_empty() {
                    let server = server.to_owned();
                    self.server
                        .update(cx, |s, cx| s.set_value(server, window, cx));
                }
            } else if user.contains('@') && !user.starts_with('@') {
                self.email.update(cx, |s, cx| s.set_value(user, window, cx));
            }
        }
        // It was the wrong one.
        self.password
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.email.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Whether a new password can sign the other devices out. That would
    /// remove this one with its keys too, when it goes on after signing in
    /// again.
    fn can_sign_out_others(&self) -> bool {
        self.again
            .as_ref()
            .is_none_or(|again| again.end == SessionEnd::DeviceRemoved)
    }

    /// Stops a sign-in in progress and returns to the form.
    pub fn cancel_pending(&mut self, cx: &mut Context<Self>) {
        if self.pending {
            self.chat.update(cx, |chat, cx| chat.cancel_sign_in(cx));
        }
        self.pending = false;
        self.leave_steps();
        cx.notify();
    }

    fn scan_login(&mut self, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let Some(scanner) = &self.hooks.qr_scanner else {
            return;
        };
        self.error = None;
        if let Err(error) = (scanner.open)() {
            self.error = Some(error);
            cx.notify();
            return;
        }
        self.pending = true;
        let scanned = scanner.scanned.clone();
        cx.spawn(async move |this, cx| {
            let code = scanned.recv().await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                if !this.pending {
                    return;
                }
                if let Some(code) = code {
                    this.qr_login = true;
                    this.chat
                        .update(cx, |chat, cx| chat.sign_in_with_qr(code, cx));
                } else {
                    this.pending = false;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Two digits, once they are typed.
    fn typed_digits(&self, cx: &gpui::App) -> Option<u8> {
        let typed = self.digits.read(cx).value();
        let typed = typed.trim();
        (typed.len() == 2 && typed.bytes().all(|b| b.is_ascii_digit()))
            .then(|| typed.parse().ok())
            .flatten()
    }

    fn send_digits(&mut self, cx: &mut Context<Self>) {
        if self.qr_step != Some(SignInQr::EnterDigits) {
            return;
        }
        if let Some(digits) = self.typed_digits(cx) {
            self.chat.update(cx, |chat, _| chat.sign_in_digits(digits));
        }
    }

    fn submit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.sign_in(Way::Password, cx);
    }

    /// What the form says.
    fn request(&self, way: Way, cx: &gpui::App) -> LoginRequest {
        let typed = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let capabilities = self.protocol.capabilities();
        let resetting = self.form == Form::Reset;
        let register = self.form == Form::Register;
        let email = typed(&self.email);
        let token = typed(&self.token);
        LoginRequest {
            protocol: self.protocol,
            user: match &self.again {
                Some(again) => again.user_id.clone(),
                None if resetting => email.clone(),
                None => typed(&self.user),
            },
            // Its own server is known.
            server: match &self.again {
                Some(_) => String::new(),
                None => typed(&self.server),
            },
            password: match way {
                Way::Password => self.password.read(cx).value().to_string(),
                _ => String::new(),
            },
            browser: way == Way::Browser,
            code: way == Way::Code,
            qr: way == Way::Qr,
            register,
            token: (register && capabilities.registration_tokens && !token.is_empty())
                .then_some(token),
            email: (register && capabilities.registration_email && !email.is_empty())
                .then(|| email.clone()),
            reset: resetting.then(|| PasswordReset {
                email,
                sign_out_others: self.sign_out_others && self.can_sign_out_others(),
            }),
        }
    }

    /// Signs in with the password, on the homeserver's web page, with a
    /// code entered on another device, or with a QR code scanned there.
    fn sign_in(&mut self, way: Way, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let request = self.request(way, cx);
        // Away from the form, the server's page asks who the user is.
        let browser = way != Way::Password;
        if browser && request.user.is_empty() && request.server.is_empty() {
            self.error = Some("Enter your full user ID, or your homeserver.".into());
            self.show_server = true;
            cx.notify();
            return;
        }
        let nobody =
            request.user.is_empty() || request.reset.as_ref().is_some_and(|r| r.email.is_empty());
        if !browser && (nobody || request.password.is_empty()) {
            let error = match (self.form, &self.again) {
                (Form::Reset, _) => "Enter your email address and a new password.",
                (Form::Register, _) => "Choose a user name and a password.",
                (Form::SignIn, None) => "Enter your user name and password.",
                (Form::SignIn, Some(_)) => "Enter your password.",
            };
            self.error = Some(error.into());
            cx.notify();
            return;
        }
        if request.reset.is_some() && self.again.is_none() && request.server.is_empty() {
            self.error = Some("Enter the homeserver your account is on.".into());
            cx.notify();
            return;
        }
        if request.register
            && self.protocol.capabilities().bare_user_names
            && !browser
            && request.server.is_empty()
            && !request.user.contains(':')
        {
            self.error = Some("Enter the homeserver to create the account on.".into());
            self.show_server = true;
            cx.notify();
            return;
        }
        self.pending = true;
        self.qr_login = way == Way::Qr;
        self.error = None;
        self.chat.update(cx, |chat, cx| match &self.again {
            Some(again) => chat.sign_in_again(&again.account, request, cx),
            None => chat.sign_in(request, cx),
        });
        cx.notify();
    }
}

impl Render for LoginView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::get(cx);
        if self.qr_login {
            let status = self
                .chat
                .read(cx)
                .accounts
                .iter()
                .find(|a| a.is_signing_in())
                .map(|a| a.status.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Connecting to the other device…".into());
            let (text, body, digits) = match self.qr_step.clone() {
                Some(SignInQr::Show { width, modules }) => (
                    format!(
                        "On the device where you’re signed in, choose to sign in a new device by \
                         scanning a code: in {}, under “Encryption and recovery” in the account’s \
                         menu.",
                        app_name()
                    ),
                    Some(crate::security::qr_code(width, modules)),
                    false,
                ),
                Some(SignInQr::EnterDigits) => (
                    "Enter the two digits the other device shows now. Cancel if you didn’t scan \
                     the code yourself."
                        .into(),
                    Some(
                        text_field(
                            "login-digits",
                            "Two-digit code",
                            &self.digits,
                            &palette,
                            window,
                            cx,
                        )
                        .into_any_element(),
                    ),
                    true,
                ),
                Some(SignInQr::Waiting) | None => (status, None, false),
            };
            return div()
                .id("login-qr-wait")
                .size_full()
                .overflow_y_scroll()
                .bg(palette.background)
                .child(
                    div()
                        .min_h_full()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_4()
                        .child(
                            div()
                                .w_full()
                                .max_w(px(400.))
                                .flex()
                                .flex_col()
                                .gap_4()
                                .p_6()
                                .rounded(px(16.))
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.surface)
                                .text_color(palette.foreground)
                                .child(div().t_heading().child("Sign in with a QR code"))
                                .child(div().t_small().child(text))
                                .children(body)
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            button(
                                                "qr-login-cancel",
                                                "Cancel",
                                                ButtonKind::Outline,
                                                &palette,
                                                cx.listener(|this, _, _, cx| {
                                                    this.cancel_pending(cx)
                                                }),
                                            )
                                            .h(target_size(40.))
                                            .flex_1(),
                                        )
                                        .when(digits, |d| {
                                            d.child(
                                                button(
                                                    "qr-login-digits",
                                                    "Continue",
                                                    ButtonKind::Primary,
                                                    &palette,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.send_digits(cx)
                                                    }),
                                                )
                                                .disabled(self.typed_digits(cx).is_none())
                                                .h(target_size(40.))
                                                .flex_1(),
                                            )
                                        }),
                                ),
                        ),
                )
                .into_any_element();
        }
        if let Some(url) = self.browser_url.clone() {
            return self.render_browser_wait(url, &palette, cx);
        }
        if let Some(code) = self.code.clone() {
            return self.render_code_wait(code, &palette, cx);
        }
        if let Some(address) = self.emailed.clone() {
            return self.render_email_wait(&address, &palette, cx);
        }
        let protocol = self.protocol;
        let user_text = self.user.read(cx).value().trim().to_owned();
        let server_text = self.server.read(cx).value().trim().to_owned();
        // A Matrix user name without its server needs the homeserver; with a
        // full ID, and on XMPP, the server is found from the address.
        let bare_name = protocol.capabilities().bare_user_names
            && !user_text.is_empty()
            && !user_text.contains(':');
        let again = self.again.is_some();
        let register = self.form == Form::Register;
        let resetting = self.form == Form::Reset;
        let show_server =
            !again && (bare_name || resetting || self.show_server || !server_text.is_empty());
        let (server_label, server_hint) = match protocol {
            Protocol::Matrix => (
                "Homeserver",
                (!bare_name && !resetting).then_some("Only needed when your ID doesn't find it."),
            ),
            Protocol::Xmpp => ("Connect to host", Some(XMPP_HOST_HINT)),
        };
        let user_label = match protocol {
            Protocol::Matrix if register => "User name",
            Protocol::Matrix => "User ID, email address or phone number",
            Protocol::Xmpp => "Address (JID)",
        };
        let masked = !self.password_shown;
        let eye = icon_button_in(
            "login-reveal",
            if masked { Icon::Eye } else { Icon::EyeOff },
            16.,
            palette.muted_foreground,
            if masked {
                "Show the password"
            } else {
                "Hide the password"
            },
            &palette,
            cx.listener(|this, _, window, cx| {
                this.password_shown = !this.password_shown;
                let masked = !this.password_shown;
                this.password
                    .update(cx, |input, cx| input.set_masked(masked, window, cx));
                cx.notify();
            }),
        )
        .into_any_element();
        let link = |id: &'static str, label: &str| {
            let label = SharedString::from(label.to_owned());
            let hover = palette.accent;
            crate::widgets::Button::new(id)
                .accessibility_label(label.clone())
                .self_start()
                // The words on the labels' edge, and the hover fill past it.
                // layout: the padding of a link, narrower than a chip's
                .ml(px(-4.))
                .px_1()
                .rounded(px(6.))
                .t_small()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.brand)
                .cursor_pointer()
                .hover_fade(gpui::transparent_black(), hover)
                .tap_height(LINK)
                .child(label)
        };
        let can_show_server = !show_server && !again;
        let can_forget = protocol.capabilities().password_reset && self.form == Form::SignIn;
        let other_ways = protocol.capabilities().browser_sign_in && !resetting;
        // Those that take another device, which few come for.
        let mut ways: Vec<AnyElement> = Vec::new();
        if other_ways && !register {
            let pending = self.pending;
            // A web page is a browser already.
            if !cfg!(target_family = "wasm") {
                ways.push(way(
                    "login-code",
                    Icon::MonitorSmartphone,
                    "Use a browser on another device",
                    pending,
                    &palette,
                    cx.listener(|this, _, _, cx| this.sign_in(Way::Code, cx)),
                ));
            }
            if !again {
                ways.push(way(
                    "login-show-qr",
                    Icon::QrCode,
                    "Show a QR code to scan",
                    pending,
                    &palette,
                    cx.listener(|this, _, window, cx| {
                        this.digits
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        this.sign_in(Way::Qr, cx)
                    }),
                ));
            }
            if !again && self.chat.read(cx).can_scan_qr() {
                ways.push(way(
                    "login-qr",
                    Icon::QrCode,
                    "Scan a QR code",
                    pending,
                    &palette,
                    cx.listener(|this, _, _, cx| this.scan_login(cx)),
                ));
            }
        }
        // One takes no more room than the words that would hide it.
        let folded = ways.len() > 1 && !self.show_ways;
        // To another form, first thing: who has no account need not read on.
        let to_form = (!again || resetting).then(|| {
            let (label, form) = match self.form {
                Form::SignIn => ("Create an account", Form::Register),
                Form::Register => ("I already have an account", Form::SignIn),
                Form::Reset => ("Back to signing in", Form::SignIn),
            };
            let new = (self.form == Form::SignIn).then(|| format!("New to {}?", protocol.label()));
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x_2()
                .t_small()
                .text_color(palette.muted_foreground)
                .children(new)
                .child(link("login-register", label).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.form = form;
                        this.error = None;
                        cx.notify();
                    },
                )))
        });
        let divider = |palette: &Palette| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(div().flex_1().h(px(1.)).bg(palette.border))
                .child(
                    div()
                        .t_meta()
                        .text_color(palette.muted_foreground)
                        .child("or"),
                )
                .child(div().flex_1().h(px(1.)).bg(palette.border))
        };

        div()
            .id("login-scroll")
            .size_full()
            .overflow_y_scroll()
            .bg(palette.background)
            .child(
                div()
                    .min_h_full()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .p_4()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(400.))
                            .flex()
                            .flex_col()
                            .gap_4()
                            .p_6()
                            .rounded(px(16.))
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.surface)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(img(self.logo.clone()).size(px(48.)).mb_3())
                                    .child(div().t_heading().text_color(palette.foreground).child(
                                        match (register, protocol) {
                                            _ if resetting => "Reset your password".to_owned(),
                                            _ if again => "Sign in again".to_owned(),
                                            (true, Protocol::Matrix) => {
                                                "Create a Matrix account".to_owned()
                                            }
                                            (true, Protocol::Xmpp) => {
                                                "Create an XMPP account".to_owned()
                                            }
                                            (false, _) => format!("Sign in to {}", app_name()),
                                        },
                                    ))
                                    .child(
                                        div().t_small().text_color(palette.muted_foreground).child(
                                            match (register, protocol) {
                                                _ if resetting => {
                                                    "The server sends an email with a link to the \
                                                     address of your account. Once you open the \
                                                     link, your new password works."
                                                }
                                                _ if let Some(again) = &self.again => again.text(),
                                                (true, Protocol::Matrix) => {
                                                    "Choose a user name and a password on a \
                                                     homeserver that lets people sign up."
                                                }
                                                (true, Protocol::Xmpp) => {
                                                    "Choose an address and a password on a \
                                                     server that lets apps create accounts."
                                                }
                                                (false, Protocol::Matrix) => {
                                                    "Use your Matrix account."
                                                }
                                                (false, Protocol::Xmpp) => "Use your XMPP account.",
                                            },
                                        ),
                                    )
                                    .children(to_form),
                            )
                            .when_some(self.again.as_ref(), |d, again| {
                                d.child(
                                    selectable("login-again", again.user_id.clone())
                                        .t_small()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(palette.foreground),
                                )
                            })
                            .when(!again && !resetting, |d| {
                                d.child(text_field(
                                    "login-user",
                                    user_label,
                                    &self.user,
                                    &palette,
                                    window,
                                    cx,
                                ))
                            })
                            .when(resetting, |d| {
                                d.child(text_field(
                                    "login-email",
                                    "Email address",
                                    &self.email,
                                    &palette,
                                    window,
                                    cx,
                                ))
                            })
                            .when(show_server, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(text_field(
                                            "login-server",
                                            server_label,
                                            &self.server,
                                            &palette,
                                            window,
                                            cx,
                                        ))
                                        .when_some(server_hint, |d, hint| {
                                            d.child(
                                                div()
                                                    .t_meta()
                                                    .text_color(palette.muted_foreground)
                                                    .child(hint),
                                            )
                                        }),
                                )
                            })
                            .child(text_field_with(
                                "login-password",
                                if resetting {
                                    "New password"
                                } else {
                                    "Password"
                                },
                                &self.password,
                                Some(eye),
                                false,
                                &palette,
                                window,
                                cx,
                            ))
                            .when(
                                register && protocol.capabilities().registration_email,
                                |d| {
                                    d.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(text_field(
                                                "login-email",
                                                "Email address",
                                                &self.email,
                                                &palette,
                                                window,
                                                cx,
                                            ))
                                            .child(
                                                div()
                                                    .t_meta()
                                                    .text_color(palette.muted_foreground)
                                                    .child(
                                                        "Only if your server asks, or to reset a \
                                                         forgotten password later.",
                                                    ),
                                            ),
                                    )
                                },
                            )
                            .when(
                                register && protocol.capabilities().registration_tokens,
                                |d| {
                                    d.child(text_field(
                                        "login-token",
                                        "Registration token",
                                        &self.token,
                                        &palette,
                                        window,
                                        cx,
                                    ))
                                },
                            )
                            .when(resetting && self.can_sign_out_others(), |d| {
                                d.child(self.render_other_devices(&palette, cx))
                            })
                            .when(can_forget || can_show_server, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .justify_between()
                                        .gap_x_3()
                                        // Evenly between the field and the
                                        // buttons.
                                        .my(px(-8.) - reach(LINK))
                                        .when(can_forget, |d| {
                                            d.child(
                                                link("login-forgot", "Forgot your password?")
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.forgot_password(window, cx)
                                                        },
                                                    )),
                                            )
                                        })
                                        .when(can_show_server, |d| {
                                            d.child(
                                                link(
                                                    "login-show-server",
                                                    match protocol {
                                                        Protocol::Matrix => {
                                                            "Use another homeserver"
                                                        }
                                                        Protocol::Xmpp => {
                                                            "Connect to a specific host"
                                                        }
                                                    },
                                                )
                                                // Its words end where the fields do.
                                                // layout: the padding of a link, narrower than a chip's
                                                .mr(px(-4.))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.show_server = true;
                                                    this.server
                                                        .update(cx, |s, cx| s.focus(window, cx));
                                                    cx.notify();
                                                })),
                                            )
                                        }),
                                )
                            })
                            .when_some(self.error.clone(), |d, error| {
                                d.child(
                                    announced(selectable(
                                        "login-error",
                                        crate::errors::told(&error),
                                    ))
                                    .p_3()
                                    .rounded(px(8.))
                                    .bg(palette.destructive.opacity(0.12))
                                    .text_color(palette.destructive)
                                    .t_small(),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .when(self.can_cancel, |d| {
                                        d.child(
                                            button(
                                                "login-cancel",
                                                "Cancel",
                                                ButtonKind::Outline,
                                                &palette,
                                                cx.listener(|this, _, _, cx| {
                                                    this.cancel_pending(cx);
                                                    this.cancelled = true;
                                                    cx.notify();
                                                }),
                                            )
                                            .h(target_size(40.))
                                            .flex_1(),
                                        )
                                    })
                                    .child(
                                        button(
                                            "login-submit",
                                            match (self.form, self.pending) {
                                                (Form::SignIn, false) => "Sign in",
                                                (Form::SignIn, true) => "Signing in…",
                                                (Form::Register, false) => "Create account",
                                                (Form::Register, true) => "Creating…",
                                                (Form::Reset, false) => "Send the email",
                                                (Form::Reset, true) => "Sending…",
                                            },
                                            ButtonKind::Primary,
                                            &palette,
                                            cx.listener(|this, _, window, cx| {
                                                this.submit(window, cx)
                                            }),
                                        )
                                        .disabled(self.pending)
                                        .h(target_size(40.))
                                        .flex_1(),
                                    ),
                            )
                            .when(other_ways, |d| {
                                d.child(divider(&palette))
                                    .child(way(
                                        "login-browser",
                                        Icon::Globe,
                                        if register {
                                            "Create it on the server's page"
                                        } else {
                                            browser_sign_in::BUTTON
                                        },
                                        self.pending,
                                        &palette,
                                        cx.listener(|this, _, _, cx| {
                                            this.sign_in(Way::Browser, cx)
                                        }),
                                    ))
                                    .child(
                                        // Close under the button it explains.
                                        div()
                                            .mt(px(-12.))
                                            .t_meta()
                                            .text_color(palette.muted_foreground)
                                            .child(if register {
                                                "For servers that make accounts on their own \
                                                 site, or with single sign-on."
                                            } else {
                                                browser_sign_in::HINT
                                            }),
                                    )
                                    .when(folded, |d| {
                                        d.child(
                                            link("login-more", "Other ways to sign in").on_click(
                                                cx.listener(|this, _, _, cx| {
                                                    this.show_ways = true;
                                                    cx.notify();
                                                }),
                                            ),
                                        )
                                    })
                                    .when(!folded, |d| d.children(ways))
                            }),
                    )
                    .when(self.again.is_none(), |d| {
                        d.child(
                            link("login-import-backup", "Import a backup")
                                .self_center()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.backup_open = !this.backup_open;
                                    cx.notify();
                                })),
                        )
                        .when(self.backup_open, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_3()
                                    .child(
                                        div().t_small().text_color(palette.muted_foreground).child(
                                            format!(
                                                "A {} backup, opened with its passphrase, \
                                                 or a Conversations or Cheogram backup \
                                                 (.ceb) opened with that account's \
                                                 password. Restart {} afterwards so \
                                                 the accounts sign in.",
                                                app_name(),
                                                app_name()
                                            ),
                                        ),
                                    )
                                    .child(text_field(
                                        "login-backup-passphrase",
                                        "Backup passphrase, or the account password for a .ceb",
                                        &self.backup_passphrase,
                                        &palette,
                                        window,
                                        cx,
                                    ))
                                    .when_some(self.backup_result.clone(), |d, (text, wrong)| {
                                        d.child(
                                            div()
                                                .t_small()
                                                .text_color(if wrong {
                                                    palette.destructive
                                                } else {
                                                    palette.brand
                                                })
                                                .child(text),
                                        )
                                    })
                                    .child(button(
                                        "login-backup-pick",
                                        "Choose backup file",
                                        ButtonKind::Secondary,
                                        &palette,
                                        cx.listener(|this, _, window, cx| {
                                            this.import_backup(window, cx)
                                        }),
                                    )),
                            )
                        })
                    })
                    .child(
                        link("login-about", &format!("About {}", app_name()))
                            .self_center()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.about.update(cx, |panel, cx| panel.open(cx))
                            })),
                    ),
            )
            .into_any_element()
    }
}

/// A way to sign in besides the password.
fn way(
    id: &'static str,
    glyph: Icon,
    label: &'static str,
    pending: bool,
    palette: &Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    icon_label_button(id, glyph, label, ButtonKind::Outline, palette, on_click)
        .h(target_size(40.))
        .disabled(pending)
        .into_any_element()
}

impl LoginView {
    /// Reads a backup file the user picks into storage.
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

    /// What a new password does to the account's other devices.
    fn render_other_devices(&self, palette: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let choices = [
            (
                false,
                "Keep my other devices signed in",
                "If you only forgot the password.",
            ),
            (
                true,
                "Sign out all other devices",
                "If someone else may know the old one. Earlier encrypted messages can then only \
                 be read with your recovery key.",
            ),
        ];
        let mut list = radio_list();
        for (value, label, meaning) in choices {
            let on = self.sign_out_others == value;
            let id = SharedString::from(format!("login-sign-out-others-{value}"));
            list = list.child(
                radio_row(id, label, meaning, on, palette).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.sign_out_others = value;
                        cx.notify();
                    },
                )),
            );
        }
        list
    }

    /// While the user looks for the email of the server, and opens the link
    /// in it.
    fn render_email_wait(
        &self,
        address: &str,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let app = app_name();
        let (text, no_email) = if self.form == Form::Register {
            (
                format!(
                    "Your server sent an email to {address}. Open the link in it, on any device. \
                     {app} then creates your account."
                ),
                "No email? Look among your spam, or check the address.",
            )
        } else {
            (
                format!(
                    "If your account has the address {address}, your server sent an email there. \
                     Open the link in it and confirm, on any device. {app} then signs you in with \
                     your new password."
                ),
                "No email? Look among your spam, or try another address of yours.",
            )
        };
        div()
            .id("login-email-wait")
            .size_full()
            .overflow_y_scroll()
            .bg(palette.background)
            .child(
                div()
                    .min_h_full()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(400.))
                            .flex()
                            .flex_col()
                            .gap_4()
                            .p_6()
                            .rounded(px(16.))
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.surface)
                            .text_color(palette.foreground)
                            .child(div().t_heading().child("Check your email"))
                            .child(div().t_small().child(text))
                            .child(
                                div()
                                    .t_small()
                                    .text_color(palette.muted_foreground)
                                    .child(no_email),
                            )
                            .child(
                                div().flex().child(
                                    button(
                                        "login-email-cancel",
                                        "Cancel",
                                        ButtonKind::Outline,
                                        palette,
                                        cx.listener(|this, _, _, cx| this.cancel_pending(cx)),
                                    )
                                    .h(target_size(40.))
                                    .flex_1(),
                                ),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// While the user signs in on the homeserver's page in the browser.
    fn render_browser_wait(
        &self,
        url: String,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open_url = url.clone();
        div()
            .id("login-browser-wait")
            .size_full()
            .overflow_y_scroll()
            .bg(palette.background)
            .child(
                div()
                    .min_h_full()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(400.))
                            .flex()
                            .flex_col()
                            .gap_4()
                            .p_6()
                            .rounded(px(16.))
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.surface)
                            .child(
                                div()
                                    .t_heading()
                                    .text_color(palette.foreground)
                                    .child(browser_sign_in::WAIT_TITLE),
                            )
                            .child(
                                div()
                                    .t_small()
                                    .text_color(palette.foreground)
                                    .child(browser_sign_in::WAIT_TEXT),
                            )
                            .child(
                                selectable("login-url", url)
                                    .t_meta()
                                    .text_color(palette.muted_foreground)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap(),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        button(
                                            "login-browser-cancel",
                                            "Cancel",
                                            ButtonKind::Outline,
                                            palette,
                                            cx.listener(|this, _, _, cx| this.cancel_pending(cx)),
                                        )
                                        .h(target_size(40.))
                                        .flex_1(),
                                    )
                                    .child(
                                        button(
                                            "login-browser-open",
                                            "Open the page again",
                                            ButtonKind::Primary,
                                            palette,
                                            cx.listener(move |this, _, _, cx| {
                                                this.hooks.open_url(&open_url, cx)
                                            }),
                                        )
                                        .h(target_size(40.))
                                        .flex_1(),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// While the user approves this device on another one: the page to
    /// open there, the code to enter, and a QR code that leads to both.
    fn render_code_wait(
        &self,
        code: SignInCode,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open_url = code.url.clone();
        let mono = gpui_base::Theme::global(cx).tokens.typography.mono.clone();
        div()
            .id("login-code-wait")
            .size_full()
            .overflow_y_scroll()
            .bg(palette.background)
            .child(
                div()
                    .min_h_full()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(400.))
                            .flex()
                            .flex_col()
                            .gap_4()
                            .p_6()
                            .rounded(px(16.))
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.surface)
                            .text_color(palette.foreground)
                            .child(div().t_heading().child("Sign in on another device"))
                            .child(div().t_small().child(format!(
                                "On a phone or computer, open this page, sign in there and \
                                     enter the code. {} carries on once you approve it.",
                                app_name()
                            )))
                            .child(
                                selectable("login-code-url", code.url)
                                    .t_small()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(palette.brand),
                            )
                            .child(
                                selectable("login-code", code.code)
                                    .py_3()
                                    .rounded(px(8.))
                                    .bg(palette.muted)
                                    .flex()
                                    .justify_center()
                                    .font_family(mono)
                                    .t_code()
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .when_some(code.qr, |d, (width, modules)| {
                                d.child(
                                    div()
                                        .t_small()
                                        .text_color(palette.muted_foreground)
                                        .child("Or scan this with the other device’s camera."),
                                )
                                .child(crate::security::qr_code(width, modules))
                            })
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        button(
                                            "login-code-cancel",
                                            "Cancel",
                                            ButtonKind::Outline,
                                            palette,
                                            cx.listener(|this, _, _, cx| this.cancel_pending(cx)),
                                        )
                                        .h(target_size(40.))
                                        .flex_1(),
                                    )
                                    .child(
                                        button(
                                            "login-code-open",
                                            "Open it here",
                                            ButtonKind::Outline,
                                            palette,
                                            cx.listener(move |this, _, _, cx| {
                                                this.hooks.open_url(&open_url, cx)
                                            }),
                                        )
                                        .h(target_size(40.))
                                        .flex_1(),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use caelum_core::{BackendCommand, BackendEvent, Storage};
    use gpui::{TestAppContext, VisualTestContext};

    use super::*;

    /// The form alone in a window.
    fn form(
        cx: &mut TestAppContext,
    ) -> (
        VisualTestContext,
        Entity<LoginView>,
        Entity<ChatState>,
        tempfile::TempDir,
    ) {
        cx.update(gpui_base::init);
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path(), false).unwrap();
        let chat = cx.new(|cx| ChatState::new(storage, cx));
        let mut view = None;
        let window = cx.add_window(|window, cx| {
            let about = cx.new(|_| AboutPanel::new(Default::default()));
            let login =
                cx.new(|cx| LoginView::new(chat.clone(), about, Default::default(), window, cx));
            view = Some(login.clone());
            gpui_base::Root::new(login, window, cx)
        });
        let cx = VisualTestContext::from_window(window.into(), cx);
        (cx, view.unwrap(), chat, dir)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }

    fn press(button: &'static str, cx: &mut VisualTestContext) {
        let at = cx.debug_bounds(button).expect(button).center();
        cx.simulate_click(at, gpui::Modifiers::default());
        draw(cx);
    }

    fn type_into(
        view: &Entity<LoginView>,
        field: fn(&LoginView) -> &Entity<InputState>,
        text: &str,
        cx: &mut VisualTestContext,
    ) {
        view.update_in(cx, |view, window, cx| {
            field(view).update(cx, |input, cx| input.set_value(text.to_owned(), window, cx))
        });
        draw(cx);
    }

    fn error(view: &Entity<LoginView>, cx: &VisualTestContext) -> Option<String> {
        view.read_with(cx, |view, _| view.error.clone())
    }

    #[gpui::test]
    fn the_ways_with_another_device_show_when_asked_for(cx: &mut TestAppContext) {
        let (mut cx, _view, _chat, _dir) = form(cx);
        draw(&mut cx);
        // An account is made from the top of the form.
        let register = cx.debug_bounds("login-register").unwrap();
        assert!(register.top() < cx.debug_bounds("login-submit").unwrap().top());
        assert!(cx.debug_bounds("login-browser").is_some());
        assert!(cx.debug_bounds("login-code").is_none());
        press("login-more", &mut cx);
        assert!(cx.debug_bounds("login-more").is_none());
        assert!(cx.debug_bounds("login-code").is_some());
        assert!(cx.debug_bounds("login-show-qr").is_some());
    }

    #[gpui::test]
    fn a_forgotten_password_is_reset_with_an_email(cx: &mut TestAppContext) {
        let (mut cx, view, chat, _dir) = form(cx);
        draw(&mut cx);
        type_into(&view, |v| &v.user, "@ana:example.org", &mut cx);
        type_into(&view, |v| &v.password, "not it", &mut cx);
        press("login-forgot", &mut cx);
        // Where the account is was typed already, and the password is new.
        view.read_with(&cx, |view, cx| {
            assert_eq!(view.server.read(cx).value(), "example.org");
            assert_eq!(view.password.read(cx).value(), "");
        });
        assert!(cx.debug_bounds("login-browser").is_none());
        press("login-submit", &mut cx);
        let missing = "Enter your email address and a new password.";
        assert_eq!(error(&view, &cx).as_deref(), Some(missing));
        type_into(&view, |v| &v.email, "ana@mail.example", &mut cx);
        type_into(&view, |v| &v.password, "a new one", &mut cx);
        press("login-submit", &mut cx);
        assert_eq!(error(&view, &cx), None);
        let account = chat.read_with(&cx, |chat, _| {
            assert_eq!(chat.accounts[0].user_id, "ana@mail.example");
            chat.accounts[0].id.clone()
        });

        let sent = BackendEvent::OpenLinkInEmail("ana@mail.example".into());
        chat.update(&mut cx, |chat, cx| {
            chat.apply_test_event(account.clone(), sent, cx)
        });
        draw(&mut cx);
        // The form is back, as it was filled in, once the user gives up.
        press("login-email-cancel", &mut cx);
        assert!(!view.read_with(&cx, |view, _| view.pending));
        assert!(cx.debug_bounds("login-submit").is_some());
        press("login-register", &mut cx);
        assert!(cx.debug_bounds("login-browser").is_some());
    }

    #[gpui::test]
    fn an_account_is_created_with_an_email_address(cx: &mut TestAppContext) {
        let (mut cx, view, chat, _dir) = form(cx);
        draw(&mut cx);
        let email = |view: &Entity<LoginView>, cx: &VisualTestContext| {
            view.read_with(cx, |view, cx| view.request(Way::Password, cx).email)
        };
        press("login-register", &mut cx);
        type_into(&view, |v| &v.user, "ana", &mut cx);
        type_into(&view, |v| &v.server, "example.org", &mut cx);
        type_into(&view, |v| &v.password, "a good one", &mut cx);
        // Servers that need none do not get one.
        assert_eq!(email(&view, &cx), None);
        type_into(&view, |v| &v.email, " ana@mail.example ", &mut cx);
        assert_eq!(email(&view, &cx).as_deref(), Some("ana@mail.example"));
        press("login-submit", &mut cx);
        assert_eq!(error(&view, &cx), None);
        let account = chat.read_with(&cx, |chat, _| chat.accounts[0].id.clone());
        let sent = BackendEvent::OpenLinkInEmail("ana@mail.example".into());
        chat.update(&mut cx, |chat, cx| chat.apply_test_event(account, sent, cx));
        draw(&mut cx);
        // The address is there to be corrected.
        press("login-email-cancel", &mut cx);
        assert_eq!(email(&view, &cx).as_deref(), Some("ana@mail.example"));
        // It is of no use for signing in.
        press("login-register", &mut cx);
        assert_eq!(email(&view, &cx), None);
    }

    #[gpui::test]
    fn a_reset_needs_the_homeserver(cx: &mut TestAppContext) {
        let (mut cx, view, chat, _dir) = form(cx);
        draw(&mut cx);
        type_into(&view, |v| &v.user, "ana@mail.example", &mut cx);
        press("login-forgot", &mut cx);
        type_into(&view, |v| &v.password, "a new one", &mut cx);
        press("login-submit", &mut cx);
        let missing = "Enter the homeserver your account is on.";
        assert_eq!(error(&view, &cx).as_deref(), Some(missing));
        assert!(chat.read_with(&cx, |chat, _| chat.accounts.is_empty()));
        view.read_with(&cx, |view, cx| {
            assert_eq!(view.email.read(cx).value(), "ana@mail.example")
        });
    }

    #[gpui::test]
    fn an_ended_session_goes_on_with_a_new_password(cx: &mut TestAppContext) {
        let (mut cx, view, chat, _dir) = form(cx);
        for (end, signs_out) in [
            (SessionEnd::DeviceKept, false),
            (SessionEnd::DeviceRemoved, true),
        ] {
            let (account, rx) = chat.update(&mut cx, |chat, cx| {
                let user = "@ana:example.org";
                let ended = vec![BackendEvent::SessionEnded(end)];
                chat.add_offline_account(Protocol::Matrix, user, ended, cx)
            });
            view.update_in(&mut cx, |view, window, cx| {
                view.ask_again(&account, window, cx)
            });
            draw(&mut cx);
            press("login-forgot", &mut cx);
            // It would take the keys of the device that goes on.
            let choice = cx.debug_bounds("login-sign-out-others-true");
            assert_eq!(choice.is_some(), signs_out);
            type_into(&view, |v| &v.email, "ana@mail.example", &mut cx);
            type_into(&view, |v| &v.password, "a new one", &mut cx);
            if signs_out {
                continue;
            }
            press("login-submit", &mut cx);
            let sent =
                std::iter::from_fn(|| rx.try_recv().ok()).find_map(|command| match command {
                    BackendCommand::SignInAgain(request) => Some(request),
                    _ => None,
                });
            let sent = sent.expect("a request");
            assert_eq!(sent.user, "@ana:example.org");
            assert_eq!(sent.password, "a new one");
            let reset = sent.reset.expect("a new password");
            assert_eq!(reset.email, "ana@mail.example");
            assert!(!reset.sign_out_others);
        }
    }
}
