// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! How others see the user: their name, picture, availability and status.

use caelum_core::{AccountCommand, BackendCommand, OwnPresence, Presence, Protocol};
use gpui::prelude::FluentBuilder as _;
use gpui::{Context, FontWeight, ParentElement as _, Styled as _, Window, div};

use super::{SettingsPanel, field_with_button};
use crate::i18n::t;
use crate::layout::chip_row;
use crate::motion::HoverFadeExt as _;
use crate::state::Account;
use crate::theme::{Palette, Type as _, space};
use crate::widgets::{ButtonKind, button};
use crate::zoom::px;

/// Whether the user shows as there: what can be picked, and its name.
///
/// XMPP has busy but no invisibility: unavailable presence would stop the
/// server delivering messages. Matrix has it the other way round.
pub fn presence_choices(protocol: Protocol) -> impl Iterator<Item = (Presence, &'static str)> {
    let can = protocol.capabilities();
    [
        Some((Presence::Online, t("presence-online"))),
        Some((Presence::Away, t("presence-away"))),
        can.invisible.then_some((Presence::Offline, "Invisible")),
        can.busy.then_some((Presence::Busy, t("presence-busy"))),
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

impl SettingsPanel {
    pub(super) fn save_name(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        self.send(
            BackendCommand::Account(AccountCommand::SetDisplayName(name)),
            cx,
        );
    }

    pub(super) fn save_presence(&mut self, cx: &mut Context<Self>) {
        let current = self
            .open
            .as_ref()
            .and_then(|id| self.chat.read(cx).account(id))
            .and_then(|a| a.profile.presence.as_ref().map(|p| p.presence));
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
        let image = account.avatar_image(account.profile.avatar.as_deref());
        let has = account.profile.avatar.is_some();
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

    pub(super) fn render_profile(
        &self,
        account: &Account,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let current = account.profile.presence.as_ref().map(|p| p.presence);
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
            .when_some(account.profile.time_zone.as_ref(), |d, zone| {
                d.child(self.render_time_zone(zone.as_deref(), palette, cx))
            })
            .when_some(account.profile.shares_calls, |d, shares| {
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
}
