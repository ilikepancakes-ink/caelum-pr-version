// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The form itself: to sign in, to create an account and to set a new
//! password.

use caelum_core::Protocol;
use gpui::{
    AnyElement, Context, FontWeight, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div, img, prelude::FluentBuilder as _,
};

use super::{Form, LoginView, Way, XMPP_HOST_HINT, browser_sign_in, card, page, wide};
use crate::app_name;
use crate::icons::Icon;
use crate::layout::reach;
use crate::motion::{HoverFade, HoverFadeExt as _};
use crate::theme::{Palette, Type as _};
use crate::widgets::{
    ButtonKind, announced, button, icon_button_in, icon_label_button, radio_list, radio_row,
    selectable, target_size, text_field, text_field_with,
};
use crate::zoom::px;

/// How high the links between the fields are.
const LINK: f32 = 28.;

fn link(
    id: &'static str,
    label: impl Into<SharedString>,
    palette: &Palette,
) -> HoverFade<gpui_base::Button> {
    let label = label.into();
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
        .hover_fade(gpui::transparent_black(), palette.accent)
        .tap_height(LINK)
        .child(label)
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

fn divider(palette: &Palette) -> gpui::Div {
    let line = || div().flex_1().h(px(1.)).bg(palette.border);
    div()
        .flex()
        .items_center()
        .gap_3()
        .child(line())
        .child(
            div()
                .t_meta()
                .text_color(palette.muted_foreground)
                .child("or"),
        )
        .child(line())
}

/// A field with a hint close under it, if there is one.
fn hinted(field: AnyElement, hint: Option<&'static str>, palette: &Palette) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(field)
        .when_some(hint, |d, hint| {
            d.child(
                div()
                    .t_meta()
                    .text_color(palette.muted_foreground)
                    .child(hint),
            )
        })
}

impl LoginView {
    pub(super) fn render_form(
        &self,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let card = card(palette)
            .child(self.render_heading(palette, cx))
            .children(self.render_fields(palette, window, cx))
            .children(self.render_links(palette, cx))
            .when_some(self.error.clone(), |d, error| {
                d.child(
                    announced(selectable("login-error", crate::errors::told(&error)))
                        .p_3()
                        .rounded(px(8.))
                        .bg(palette.destructive.opacity(0.12))
                        .text_color(palette.destructive)
                        .t_small(),
                )
            })
            .child(self.render_buttons(palette, cx))
            .children(self.render_other_ways(palette, cx));
        let about = link("login-about", format!("About {}", app_name()), palette)
            .self_center()
            .on_click(
                cx.listener(|this, _, _, cx| this.about.update(cx, |panel, cx| panel.open(cx))),
            );
        let restore = self.again.is_none();
        let restore = restore.then(|| self.render_restore(palette, window, cx));
        let content = [card.into_any_element()]
            .into_iter()
            .chain(restore.into_iter().flatten())
            .chain([about.into_any_element()]);
        page("login-scroll", palette, content)
    }

    /// Restoring a backup instead of signing in: the link to it, and what it
    /// asks for once that is chosen.
    fn render_restore(
        &self,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let open = link("login-import-backup", "Restore a backup", palette)
            .self_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.backup_open = !this.backup_open;
                cx.notify();
            }));
        let form = self.backup_open.then(|| {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(div().t_small().text_color(palette.muted_foreground).child(
                    "Brings back your accounts and settings from a file saved in the \
                         settings of another device, or of this one before. This becomes a new \
                         device of yours.",
                ))
                .child(text_field(
                    "login-backup-passphrase",
                    "Passphrase of the backup",
                    &self.backup_passphrase,
                    palette,
                    window,
                    cx,
                ))
                .when_some(self.backup_result.clone(), |d, (text, wrong)| {
                    let color = match wrong {
                        true => palette.destructive,
                        false => palette.brand,
                    };
                    d.child(div().t_small().text_color(color).child(text))
                })
                .child(button(
                    "login-backup-pick",
                    "Choose backup file",
                    ButtonKind::Secondary,
                    palette,
                    cx.listener(|this, _, window, cx| this.import_backup(window, cx)),
                ))
        });
        let form = form.map(|form| form.into_any_element());
        [open.into_any_element()].into_iter().chain(form).collect()
    }

    /// Restores a backup the user picks.
    fn import_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let passphrase = self.backup_passphrase.read(cx).value().to_string();
        let restored =
            crate::settings::pick_backup(&self.hooks, self.chat.clone(), passphrase, window, cx);
        cx.spawn(async move |this, cx| {
            if let Some(result) = restored.await {
                let _ = this.update(cx, |this, cx| {
                    this.backup_result = Some(result);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Whether the name typed is that of a Matrix user without their server,
    /// which needs the homeserver. With a full ID, and on XMPP, the server is
    /// found from the address.
    fn is_bare_name(&self, cx: &gpui::App) -> bool {
        let user = self.user.read(cx).value();
        let user = user.trim();
        self.protocol.capabilities().bare_user_names && !user.is_empty() && !user.contains(':')
    }

    fn shows_server(&self, cx: &gpui::App) -> bool {
        let typed = !self.server.read(cx).value().trim().is_empty();
        self.again.is_none()
            && (self.form == Form::Reset || self.show_server || typed || self.is_bare_name(cx))
    }

    /// What the form is for, and the way to another one.
    fn render_heading(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        let (title, text) = match (self.form, &self.again, self.protocol) {
            (Form::Reset, ..) => (
                "Reset your password".to_owned(),
                "The server sends an email with a link to the address of your account. Once you \
                 open the link, your new password works.",
            ),
            (_, Some(again), _) => ("Sign in again".to_owned(), again.text()),
            (Form::Register, _, Protocol::Matrix) => (
                "Create a Matrix account".to_owned(),
                "Choose a user name and a password on a homeserver that lets people sign up.",
            ),
            (Form::Register, _, Protocol::Xmpp) => (
                "Create an XMPP account".to_owned(),
                "Choose an address and a password on a server that lets apps create accounts.",
            ),
            (Form::SignIn, _, protocol) => (
                format!("Sign in to {}", app_name()),
                match protocol {
                    Protocol::Matrix => "Use your Matrix account.",
                    Protocol::Xmpp => "Use your XMPP account.",
                },
            ),
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(img(self.logo.clone()).size(px(48.)).mb_3())
            .child(
                div()
                    .t_heading()
                    .text_color(palette.foreground)
                    .child(title),
            )
            .child(
                div()
                    .t_small()
                    .text_color(palette.muted_foreground)
                    .child(text),
            )
            .children(self.render_to_form(palette, cx))
    }

    /// To another form, first thing: who has no account need not read on.
    fn render_to_form(&self, palette: &Palette, cx: &Context<Self>) -> Option<gpui::Div> {
        if self.again.is_some() && self.form != Form::Reset {
            return None;
        }
        let (label, form) = match self.form {
            Form::SignIn => ("Create an account", Form::Register),
            Form::Register => ("I already have an account", Form::SignIn),
            Form::Reset => ("Back to signing in", Form::SignIn),
        };
        let new = (self.form == Form::SignIn).then(|| format!("New to {}?", self.protocol.label()));
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x_2()
                .t_small()
                .text_color(palette.muted_foreground)
                .children(new)
                .child(link("login-register", label, palette).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.form = form;
                        this.error = None;
                        cx.notify();
                    },
                ))),
        )
    }

    fn render_fields(
        &self,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let can = self.protocol.capabilities();
        let register = self.form == Form::Register;
        let resetting = self.form == Form::Reset;
        let mut fields = Vec::new();
        if let Some(again) = &self.again {
            fields.push(
                selectable("login-again", again.user_id.clone())
                    .t_small()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.foreground)
                    .into_any_element(),
            );
        }
        let field = |id, label, input| text_field(id, label, input, palette, window, cx);
        if resetting {
            let email = field("login-email", "Email address", &self.email);
            fields.push(email.into_any_element());
        } else if self.again.is_none() {
            let label = match self.protocol {
                Protocol::Matrix if register => "User name",
                Protocol::Matrix => "User ID, email address or phone number",
                Protocol::Xmpp => "Address (JID)",
            };
            fields.push(field("login-user", label, &self.user).into_any_element());
        }
        if self.shows_server(cx) {
            let (label, hint) = match self.protocol {
                Protocol::Matrix => (
                    "Homeserver",
                    (!self.is_bare_name(cx) && !resetting)
                        .then_some("Only needed when your ID doesn't find it."),
                ),
                Protocol::Xmpp => ("Connect to host", Some(XMPP_HOST_HINT)),
            };
            let server = field("login-server", label, &self.server);
            fields.push(hinted(server.into_any_element(), hint, palette).into_any_element());
        }
        fields.push(self.render_password(palette, window, cx));
        if register && can.registration_email {
            let email = field("login-email", "Email address", &self.email);
            let hint = "Only if your server asks, or to reset a forgotten password later.";
            fields.push(hinted(email.into_any_element(), Some(hint), palette).into_any_element());
        }
        if register && can.registration_tokens {
            let token = field("login-token", "Registration token", &self.token);
            fields.push(token.into_any_element());
        }
        if resetting && self.can_sign_out_others() {
            fields.push(self.render_other_devices(palette, cx).into_any_element());
        }
        fields
    }

    fn render_password(
        &self,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (glyph, meaning) = match self.password_shown {
            true => (Icon::EyeOff, "Hide the password"),
            false => (Icon::Eye, "Show the password"),
        };
        let eye = icon_button_in(
            "login-reveal",
            glyph,
            16.,
            palette.muted_foreground,
            meaning,
            palette,
            cx.listener(|this, _, window, cx| {
                this.password_shown = !this.password_shown;
                let masked = !this.password_shown;
                this.password
                    .update(cx, |input, cx| input.set_masked(masked, window, cx));
                cx.notify();
            }),
        );
        let label = match self.form {
            Form::Reset => "New password",
            Form::SignIn | Form::Register => "Password",
        };
        text_field_with(
            "login-password",
            label,
            &self.password,
            Some(eye.into_any_element()),
            false,
            palette,
            window,
            cx,
        )
        .into_any_element()
    }

    /// What a new password does to the account's other devices.
    fn render_other_devices(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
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

    /// What few need, between the fields and the buttons.
    fn render_links(&self, palette: &Palette, cx: &Context<Self>) -> Option<gpui::Div> {
        let can_forget = self.protocol.capabilities().password_reset && self.form == Form::SignIn;
        let can_show_server = !self.shows_server(cx) && self.again.is_none();
        if !can_forget && !can_show_server {
            return None;
        }
        let links = div()
            .flex()
            .flex_wrap()
            .justify_between()
            .gap_x_3()
            // Evenly between the field and the buttons.
            .my(px(-8.) - reach(LINK))
            .when(can_forget, |d| {
                d.child(
                    link("login-forgot", "Forgot your password?", palette).on_click(
                        cx.listener(|this, _, window, cx| this.forgot_password(window, cx)),
                    ),
                )
            })
            .when(can_show_server, |d| {
                let label = match self.protocol {
                    Protocol::Matrix => "Use another homeserver",
                    Protocol::Xmpp => "Connect to a specific host",
                };
                d.child(
                    link("login-show-server", label, palette)
                        // Its words end where the fields do.
                        // layout: the padding of a link, narrower than a chip's
                        .mr(px(-4.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.show_server = true;
                            this.server.update(cx, |s, cx| s.focus(window, cx));
                            cx.notify();
                        })),
                )
            });
        Some(links)
    }

    fn render_buttons(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        let label = match (self.form, self.pending) {
            (Form::SignIn, false) => "Sign in",
            (Form::SignIn, true) => "Signing in…",
            (Form::Register, false) => "Create account",
            (Form::Register, true) => "Creating…",
            (Form::Reset, false) => "Send the email",
            (Form::Reset, true) => "Sending…",
        };
        div()
            .flex()
            .gap_2()
            .when(self.can_cancel, |d| {
                d.child(wide(button(
                    "login-cancel",
                    "Cancel",
                    ButtonKind::Outline,
                    palette,
                    cx.listener(|this, _, _, cx| {
                        this.cancel_pending(cx);
                        this.cancelled = true;
                        cx.notify();
                    }),
                )))
            })
            .child(wide(
                button(
                    "login-submit",
                    label,
                    ButtonKind::Primary,
                    palette,
                    cx.listener(|this, _, window, cx| this.submit(window, cx)),
                )
                .disabled(self.pending),
            ))
    }

    /// The ways besides the password, if there are any.
    fn render_other_ways(&self, palette: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        if !self.protocol.capabilities().browser_sign_in || self.form == Form::Reset {
            return Vec::new();
        }
        let (label, hint) = match self.form {
            Form::Register => (
                "Create it on the server's page",
                "For servers that make accounts on their own site, or with single sign-on.",
            ),
            _ => (browser_sign_in::BUTTON, browser_sign_in::HINT),
        };
        let mut shown = vec![
            divider(palette).into_any_element(),
            way(
                "login-browser",
                Icon::Globe,
                label,
                self.pending,
                palette,
                cx.listener(|this, _, _, cx| this.sign_in(Way::Browser, cx)),
            ),
            // Close under the button it explains.
            div()
                .mt(px(-12.))
                .t_meta()
                .text_color(palette.muted_foreground)
                .child(hint)
                .into_any_element(),
        ];
        let ways = self.ways_with_another_device(palette, cx);
        // One takes no more room than the words that would hide it.
        if ways.len() > 1 && !self.show_ways {
            shown.push(
                link("login-more", "Other ways to sign in", palette)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_ways = true;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        } else {
            shown.extend(ways);
        }
        shown
    }

    /// Few come for these.
    fn ways_with_another_device(&self, palette: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut ways = Vec::new();
        if self.form == Form::Register {
            return ways;
        }
        // A web page is a browser already.
        if !cfg!(target_family = "wasm") {
            ways.push(way(
                "login-code",
                Icon::MonitorSmartphone,
                "Use a browser on another device",
                self.pending,
                palette,
                cx.listener(|this, _, _, cx| this.sign_in(Way::Code, cx)),
            ));
        }
        if self.again.is_some() {
            return ways;
        }
        ways.push(way(
            "login-show-qr",
            Icon::QrCode,
            "Show a QR code to scan",
            self.pending,
            palette,
            cx.listener(|this, _, window, cx| {
                this.digits
                    .update(cx, |input, cx| input.set_value("", window, cx));
                this.sign_in(Way::Qr, cx)
            }),
        ));
        if self.chat.read(cx).can_scan_qr() {
            ways.push(way(
                "login-qr",
                Icon::QrCode,
                "Scan a QR code",
                self.pending,
                palette,
                cx.listener(|this, _, _, cx| this.scan_login(cx)),
            ));
        }
        ways
    }
}
