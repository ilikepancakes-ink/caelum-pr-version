// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The account itself: its addresses, its password, help with it and closing it.

use caelum_core::{
    AccountCommand, BackendCommand, LinkedAddress, Protocol, ServerSupport, SupportRole,
};
use gpui::IntoElement as _;
use gpui::{
    Context, FontWeight, InteractiveElement as _, ParentElement as _, SharedString, Styled as _,
    Window, div,
};

use super::{SettingsEvent, SettingsPanel, answers, field_with_button};
use crate::icons::{Icon, icon};
use crate::layout::{Edge as _, row_gap};
use crate::motion::HoverFadeExt as _;
use crate::state::{Account, Linking};
use crate::theme::{Palette, Type as _, space};
use crate::widgets::{ButtonKind, button, selectable, text_field};
use crate::zoom::px;

impl SettingsPanel {
    /// Has the server send a message to the address typed.
    pub(super) fn add_address(&mut self, cx: &mut Context<Self>) {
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
    pub(super) fn confirm_address(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn change_password(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn delete_account(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn render_password(
        &self,
        account: &Account,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let muted = palette.muted_foreground;
        let mut column = div().flex().flex_col().gap_3();
        match &account.login.page {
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
        let outcome = match (&self.password_problem, &account.login.password_changed) {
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
    pub(super) fn render_addresses(
        &self,
        account: &Account,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let muted = palette.muted_foreground;
        let small = |text: SharedString, color| div().t_small().text_color(color).child(text);
        let mut column = div().flex().flex_col().gap_3();
        match &account.login.page {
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
        match &account.login.addresses {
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
        let linking = &account.login.linking;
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
    pub(super) fn render_support(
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

    pub(super) fn render_close_account(
        &self,
        account: &Account,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let muted = palette.muted_foreground;
        let column = div().flex().flex_col().gap_3();
        let server_page = account.login.page.clone().flatten();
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
        if let Some(reason) = &account.login.delete_failed {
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
}
