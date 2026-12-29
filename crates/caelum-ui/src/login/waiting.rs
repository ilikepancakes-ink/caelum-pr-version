// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What shows in place of the form while the user signs in elsewhere: on
//! another device, in the browser or through an email.

use caelum_core::{SignInCode, SignInQr};
use gpui::{
    AnyElement, Context, FontWeight, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div,
};

use super::{Form, LoginView, browser_sign_in, card, page, wide};
use crate::app_name;
use crate::theme::{Palette, Type as _};
use crate::widgets::{ButtonKind, button, selectable, text_field};
use crate::zoom::px;

/// What the user is to do, on a card with a button to cancel.
struct Waiting {
    id: &'static str,
    title: &'static str,
    text: SharedString,
    /// What that takes, such as a code to enter.
    body: Vec<AnyElement>,
    /// The id of the button to cancel.
    cancel: &'static str,
    /// The button beside it.
    button: Option<AnyElement>,
}

impl Waiting {
    fn render(self, palette: &Palette, cx: &Context<LoginView>) -> AnyElement {
        let cancel = button(
            self.cancel,
            "Cancel",
            ButtonKind::Outline,
            palette,
            cx.listener(|this, _, _, cx| this.cancel_pending(cx)),
        );
        let card = card(palette)
            .text_color(palette.foreground)
            .child(div().t_heading().child(self.title))
            .child(div().t_small().child(self.text))
            .children(self.body)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(wide(cancel))
                    .children(self.button),
            );
        page(self.id, palette, [card.into_any_element()])
    }
}

/// A remark below what the user is to do.
fn remark(text: &'static str, palette: &Palette) -> AnyElement {
    div()
        .t_small()
        .text_color(palette.muted_foreground)
        .child(text)
        .into_any_element()
}

impl LoginView {
    /// What to show instead of the form, if the user signs in elsewhere.
    pub(super) fn render_waiting(
        &self,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let waiting = if self.qr_login {
            self.wait_for_qr(palette, window, cx)
        } else if let Some(url) = &self.browser_url {
            self.wait_for_browser(url.clone(), palette, cx)
        } else if let Some(code) = &self.code {
            self.wait_for_code(code.clone(), palette, cx)
        } else {
            self.wait_for_email(self.emailed.as_ref()?, palette)
        };
        Some(waiting.render(palette, cx))
    }

    /// While a QR code is scanned, here or by the other device.
    fn wait_for_qr(&self, palette: &Palette, window: &Window, cx: &Context<Self>) -> Waiting {
        let mut waiting = Waiting {
            id: "login-qr-wait",
            title: "Sign in with a QR code",
            text: SharedString::default(),
            body: Vec::new(),
            cancel: "qr-login-cancel",
            button: None,
        };
        match &self.qr_step {
            Some(SignInQr::Show { width, modules }) => {
                waiting.text = format!(
                    "On the device where you’re signed in, choose to sign in a new device by \
                     scanning a code: in {}, under “Encryption and recovery” in the account’s \
                     menu.",
                    app_name()
                )
                .into();
                waiting.body = vec![crate::security::qr_code(*width, modules.clone())];
            }
            Some(SignInQr::EnterDigits) => {
                waiting.text = "Enter the two digits the other device shows now. Cancel if you \
                                didn’t scan the code yourself."
                    .into();
                let label = "Two-digit code";
                let digits = text_field("login-digits", label, &self.digits, palette, window, cx);
                waiting.body = vec![digits.into_any_element()];
                let send = button(
                    "qr-login-digits",
                    "Continue",
                    ButtonKind::Primary,
                    palette,
                    cx.listener(|this, _, _, cx| this.send_digits(cx)),
                )
                .disabled(self.typed_digits(cx).is_none());
                waiting.button = Some(wide(send));
            }
            Some(SignInQr::Waiting) | None => {
                let mut accounts = self.chat.read(cx).accounts.iter();
                let status = accounts
                    .find(|a| a.is_signing_in())
                    .map(|a| a.status.clone())
                    .filter(|s| !s.is_empty());
                waiting.text = status
                    .unwrap_or_else(|| "Connecting to the other device…".into())
                    .into();
            }
        }
        waiting
    }

    /// While the user looks for the email of the server, and opens the link
    /// in it.
    fn wait_for_email(&self, address: &str, palette: &Palette) -> Waiting {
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
        Waiting {
            id: "login-email-wait",
            title: "Check your email",
            text: text.into(),
            body: vec![remark(no_email, palette)],
            cancel: "login-email-cancel",
            button: None,
        }
    }

    /// While the user signs in on the homeserver's page in the browser.
    fn wait_for_browser(&self, url: String, palette: &Palette, cx: &Context<Self>) -> Waiting {
        let shown = selectable("login-url", url.clone())
            .t_meta()
            .text_color(palette.muted_foreground)
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap();
        let again = button(
            "login-browser-open",
            "Open the page again",
            ButtonKind::Primary,
            palette,
            cx.listener(move |this, _, _, cx| this.hooks.open_url(&url, cx)),
        );
        Waiting {
            id: "login-browser-wait",
            title: browser_sign_in::WAIT_TITLE,
            text: browser_sign_in::WAIT_TEXT.into(),
            body: vec![shown.into_any_element()],
            cancel: "login-browser-cancel",
            button: Some(wide(again)),
        }
    }

    /// While the user approves this device on another one: the page to
    /// open there, the code to enter, and a QR code that leads to both.
    fn wait_for_code(&self, code: SignInCode, palette: &Palette, cx: &Context<Self>) -> Waiting {
        let mono = gpui_base::Theme::global(cx).tokens.typography.mono.clone();
        let url = code.url.clone();
        let here = button(
            "login-code-open",
            "Open it here",
            ButtonKind::Outline,
            palette,
            cx.listener(move |this, _, _, cx| this.hooks.open_url(&url, cx)),
        );
        let mut body = vec![
            selectable("login-code-url", code.url)
                .t_small()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.brand)
                .into_any_element(),
            selectable("login-code", code.code)
                .py_3()
                .rounded(px(8.))
                .bg(palette.muted)
                .flex()
                .justify_center()
                .font_family(mono)
                .t_code()
                .font_weight(FontWeight::SEMIBOLD)
                .into_any_element(),
        ];
        if let Some((width, modules)) = code.qr {
            let scan = "Or scan this with the other device’s camera.";
            body.push(remark(scan, palette));
            body.push(crate::security::qr_code(width, modules));
        }
        Waiting {
            id: "login-code-wait",
            title: "Sign in on another device",
            text: format!(
                "On a phone or computer, open this page, sign in there and enter the code. {} \
                 carries on once you approve it.",
                app_name()
            )
            .into(),
            body,
            cancel: "login-code-cancel",
            button: Some(wide(here)),
        }
    }
}
