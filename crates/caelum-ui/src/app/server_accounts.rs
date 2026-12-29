// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What an administrator of a server sees of the accounts on it, with the
//! details of the people they belong to, and does about them (Matrix).

use caelum_core::{AccountCommand, SeenFrom};
use gpui::{Context, ParentElement as _, SharedString, Styled as _, div};

use super::rooms::Confirm;
use super::{CaelumApp, action_chip};
use crate::icons::{Icon, icon};
use crate::layout::word_chip_row;
use crate::theme::{Palette, Type as _};
use crate::widgets::{ButtonKind, button};
use crate::zoom::px;

/// What the part about someone's account on the server is called.
pub(super) fn title(user: &str) -> SharedString {
    match user.split_once(':') {
        Some((_, server)) => format!("As administrator of {server}").into(),
        None => "As administrator".into(),
    }
}

impl CaelumApp {
    /// Someone's account on the user's server: whether it is suspended or
    /// locked, what changes that, and from where it was used. Nothing for
    /// those who are no administrators.
    pub(super) fn render_server_account(
        &self,
        user: &str,
        name: &str,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Option<gpui::Div> {
        let chat = self.chat.read(cx);
        let account = chat.active()?.people.server_accounts.get(user)?;
        let part = div().flex().flex_col().gap_2();
        let asked = self.open.confirm.as_ref().filter(
            |asked| matches!(asked, Confirm::Suspend(of) | Confirm::Lock(of) if of == user),
        );
        if let Some(asked) = asked {
            return Some(part.child(self.render_account_question(asked, name, palette, cx)));
        }
        let state = match (account.suspended, account.locked) {
            (_, Some(true)) => Some("This account is locked: nobody can use it."),
            (Some(true), _) => Some("This account is suspended: it can only read."),
            _ => None,
        };
        let mut chips = word_chip_row();
        if let Some(on) = account.suspended {
            chips = chips.child(self.account_switch(
                "account-suspend",
                Confirm::Suspend(user.to_owned()),
                on,
                ["Suspend", "Lift suspension"],
                [Icon::Pause, Icon::Play],
                palette,
                cx,
            ));
        }
        if let Some(on) = account.locked {
            chips = chips.child(self.account_switch(
                "account-lock",
                Confirm::Lock(user.to_owned()),
                on,
                ["Lock account", "Unlock account"],
                [Icon::Lock, Icon::LockOpen],
                palette,
                cx,
            ));
        }
        let shown = self.open.shows_seen;
        if account.seen.is_some() {
            chips = chips.child(
                action_chip(
                    "account-seen".into(),
                    if shown {
                        "Hide sessions"
                    } else {
                        "Show sessions"
                    },
                    Some(icon(Icon::MonitorSmartphone, 14., palette.foreground)),
                    palette,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open.shows_seen = !this.open.shows_seen;
                    cx.notify();
                })),
            );
        }
        Some(
            part.children(
                state.map(|state| div().t_small().text_color(palette.destructive).child(state)),
            )
            .child(chips)
            .children(
                account
                    .seen
                    .as_ref()
                    .filter(|_| shown)
                    .map(|seen| render_seen(seen, palette)),
            ),
        )
    }

    /// Suspends or locks the account of someone, which it asks about first,
    /// or takes that back when it is `on`.
    #[allow(clippy::too_many_arguments)]
    fn account_switch(
        &self,
        id: &'static str,
        asks: Confirm,
        on: bool,
        [label, undo]: [&'static str; 2],
        [glyph, undo_glyph]: [Icon; 2],
        palette: &Palette,
        cx: &Context<Self>,
    ) -> impl gpui::IntoElement + use<> {
        let color = match on {
            true => palette.foreground,
            false => palette.destructive,
        };
        action_chip(
            id.into(),
            if on { undo } else { label },
            Some(icon(if on { undo_glyph } else { glyph }, 14., color)),
            palette,
        )
        .text_color(color)
        .on_click(cx.listener(move |this, _, _, cx| {
            match on {
                true => this.change_account(&asks, false, cx),
                false => this.open.confirm = Some(asks.clone()),
            }
            cx.notify();
        }))
    }

    fn change_account(&self, what: &Confirm, on: bool, cx: &mut Context<Self>) {
        let command = match what.clone() {
            Confirm::Suspend(user) => AccountCommand::SetSuspended {
                user,
                suspended: on,
            },
            Confirm::Lock(user) => AccountCommand::SetLocked { user, locked: on },
            _ => return,
        };
        self.chat.update(cx, |chat, _| chat.send_active(command));
    }

    /// Asks before suspending or locking the account of someone.
    fn render_account_question(
        &self,
        asked: &Confirm,
        name: &str,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let (question, label) = match asked {
            Confirm::Lock(_) => (
                format!(
                    "Lock {name}’s account? No device of theirs can use it until you unlock it."
                ),
                "Lock",
            ),
            _ => (
                format!(
                    "Suspend {name}’s account? They can still read, but not write, join rooms or \
                     change their profile, until you lift it."
                ),
                "Suspend",
            ),
        };
        let asked = asked.clone();
        div()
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
                    .child(question),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button(
                            "account-cancel",
                            "Cancel",
                            ButtonKind::Outline,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.open.confirm = None;
                                cx.notify();
                            }),
                        )
                        .flex_1(),
                    )
                    .child(
                        button(
                            "account-confirm",
                            label,
                            ButtonKind::Danger,
                            palette,
                            cx.listener(move |this, _, _, cx| {
                                this.change_account(&asked, true, cx);
                                this.open.confirm = None;
                                cx.notify();
                            }),
                        )
                        .flex_1(),
                    ),
            )
    }
}

/// From where an account was used.
fn render_seen(seen: &[SeenFrom], palette: &Palette) -> gpui::Div {
    let muted = palette.muted_foreground;
    let list = div().flex().flex_col().gap_2();
    if seen.is_empty() {
        let none = "The server knows of none.";
        return list.child(div().t_small().text_color(muted).child(none));
    }
    list.children(seen.iter().map(|from| {
        let ip = from.ip.as_deref().unwrap_or("Unknown address");
        let when = from.last_seen_ms.map(crate::settings::last_seen);
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x_2()
                    .t_small()
                    .text_color(palette.foreground)
                    .child(ip.to_owned())
                    .children(when.map(|when| div().text_color(muted).child(when))),
            )
            .children(
                from.user_agent
                    .clone()
                    .map(|app| div().t_meta().text_color(muted).child(app)),
            )
    }))
}
