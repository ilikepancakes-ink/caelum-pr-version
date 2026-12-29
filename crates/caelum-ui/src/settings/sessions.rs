// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Where the user is signed in, and what happens while they are nowhere.

use caelum_core::{AccountCommand, BackendCommand, Device, EncryptionCommand, ResetAuth};
use gpui::IntoElement as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, Context, FontWeight, ParentElement as _, Styled as _, Window, div};

use super::{SettingsPanel, answers, field_with_button};
use crate::i18n::t;
use crate::icons::{Icon, icon};
use crate::state::{Account, WhileAway};
use crate::theme::{Palette, Type as _};
use crate::widgets::{ButtonKind, button, selectable, tag, text_field};
use crate::zoom::px;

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

impl SettingsPanel {
    pub(super) fn save_device_name(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn sign_out_with_password(&mut self, cx: &mut Context<Self>) {
        let password = self.password.read(cx).value().to_string();
        if let (Some(device), false) = (self.signing_out.clone(), password.is_empty()) {
            self.sign_out(device, Some(password), cx);
        }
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
    pub(super) fn keep_messages(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn render_sessions(
        &self,
        account: &Account,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let muted = palette.muted_foreground;
        let mut list = div().flex().flex_col().gap_2();
        match &account.login.devices {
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
    pub(super) fn render_while_away(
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

    pub(super) fn render_sign_out_everywhere(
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
                        match account
                            .crypto
                            .while_away
                            .as_ref()
                            .is_some_and(|away| away.on)
                        {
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
                                            t("page-device"),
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
            let needs = account.login.sign_out_needs.clone();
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
}
