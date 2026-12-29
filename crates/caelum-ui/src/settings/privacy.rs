// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What others learn of the user, and whom to keep away from.

use caelum_core::{
    AccountCommand, BackendCommand, DeviceTrust, InviteFilter, InviteRules, MediaPreviews,
    PolicyList, Receipts, ShowPictures,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{Context, Entity, FontWeight, ParentElement as _, Styled as _, Window, div};
use gpui_base::input::InputState;

use super::{SettingsEvent, SettingsPanel};
use crate::icons::{Icon, icon};
use crate::layout::form_row;
use crate::state::Account;
use crate::theme::{Palette, Type as _};
use crate::widgets::{ButtonKind, button, selectable, text_field};
use crate::zoom::px;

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
    /// The field for a person or a server to filter the invitations of.
    fn filter_input(&self, filter: InviteFilter) -> &Entity<InputState> {
        match filter {
            InviteFilter::Block => &self.refused,
            InviteFilter::Allow => &self.allowed,
        }
    }

    /// Takes no invitations from the person or the server typed, or always.
    pub(super) fn filter_invites(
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
    pub(super) fn follow_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.policy_list.read(cx).value().trim().to_owned();
        if list.is_empty() {
            return;
        }
        self.send(AccountCommand::FollowPolicyList { list, follow: true }, cx);
        self.policy_list
            .update(cx, |input, cx| input.set_value("", window, cx));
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

    /// Whether the user's profile says when they are in a call.
    pub(super) fn render_shares_calls(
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
    pub(super) fn render_shares(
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

    pub(super) fn render_privacy(
        &self,
        account: &Account,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let private = account.privacy.private_receipts;
        let mut list = crate::widgets::radio_list();
        for (value, label, meaning) in [
            (
                false,
                "Send read receipts",
                "People see how far you read, with ticks on their messages",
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
        list
    }

    /// Whether others learn that the user read their messages, and that these
    /// arrived.
    pub(super) fn render_receipts(
        &self,
        receipts: Receipts,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> [gpui::Div; 2] {
        type Change = fn(&mut Receipts, bool);
        let read = [
            (
                true,
                "Send read receipts",
                "People see how far you read, and you see how far they did",
            ),
            (
                false,
                "Do not send read receipts",
                "You do not see either whether people read what you send. Your other devices \
                 still know what you read",
            ),
        ];
        let delivered = [
            (
                true,
                "Send delivery receipts",
                "People see when a message reaches this device, and you see when yours arrive",
            ),
            (
                false,
                "Do not send delivery receipts",
                "You do not see either when what you send arrives",
            ),
        ];
        let choices: [(_, _, _, Change); 2] = [
            ("read", receipts.read, read, |r, on| r.read = on),
            ("delivery", receipts.delivered, delivered, |r, on| {
                r.delivered = on
            }),
        ];
        choices.map(|(id, sends, choices, change)| {
            let list = crate::widgets::radio_list();
            choices
                .into_iter()
                .fold(list, |list, (value, label, meaning)| {
                    let on = sends == value;
                    let id = gpui::ElementId::Name(format!("{id}-receipts-{value}").into());
                    let row = crate::widgets::radio_row(id, label, meaning, on, palette);
                    list.child(row.on_click(cx.listener(move |this, _, _, cx| {
                        if !on {
                            let mut receipts = receipts;
                            change(&mut receipts, value);
                            this.send(AccountCommand::SetReceipts(receipts), cx);
                        }
                    })))
                })
        })
    }

    /// Which devices can read what the user sends in encrypted chats.
    pub(super) fn render_key_recipients(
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
            let on = account.crypto.verified_only == value;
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

    pub(super) fn render_ignored(
        &self,
        account: &Account,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let mut list = div().flex().flex_col().gap_1();
        let blocks = account.protocol.capabilities().blocks_on_server;
        if account.privacy.ignored.is_empty() {
            return list.child(div().t_small().text_color(palette.muted_foreground).child(
                if blocks {
                    "Nobody. Block someone from a chat's details or a group chat's members; \
                         your server then drops what they send."
                } else {
                    "Nobody. Ignore someone from a room's members."
                },
            ));
        }
        for user in &account.privacy.ignored {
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
    pub(super) fn render_invitations(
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
    pub(super) fn render_policy_lists(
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
    pub(super) fn render_pictures(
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

    /// What the dialog about encryption does, and the way there.
    pub(super) fn render_encryption(
        &self,
        account: &Account,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let verified = account
            .crypto
            .status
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
}
