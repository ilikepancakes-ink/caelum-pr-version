// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! A conversation's details: what it is, how it notifies, how it is
//! encrypted, where the user files it and how to leave it; and in a tab of
//! their own, who is in it. A panel beside the timeline on wide windows, a
//! screen of its own on phones.

use std::rc::Rc;

use crate::i18n::t;
use crate::layout::{Edge as _, header, word_chip_row};
use crate::theme::space;
use crate::zoom::px;
use caelum_core::markup::Rich;
use caelum_core::{
    Conversation, ConversationCommand, ConversationDetails, ConversationKind, IdentityTrust,
    NotifyLevel, Protocol, ReportTarget, RoomSettings, ShowPictures,
};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};

use super::rooms::typed_reason;
use super::{CaelumApp, Detail, Panel, SIDE_WIDTH, SideTab, action_chip};
use crate::icons::{Icon, icon};
use crate::motion::HoverFadeExt as _;
use crate::rich::{Clicks, Pictures, RichColors};
use crate::theme::{Palette, Type as _};
use crate::widgets::{
    ButtonKind, Face, avatar_or_image, button, button_inset, icon_button, radio_list, radio_row,
    selectable,
};
use crate::words::words;

pub(super) mod people;

/// What a room or a space is about, with links that open.
pub(super) fn render_topic(
    topic: &Option<String>,
    formatted: &Option<Rich>,
    palette: &Palette,
    cx: &Context<CaelumApp>,
) -> Option<gpui::Stateful<gpui::Div>> {
    let plain = || topic.as_deref().map(Rich::plain);
    let topic = formatted.clone().or_else(plain)?;
    let colors = RichColors {
        text: palette.foreground,
        link: palette.brand,
        code: palette.muted,
        background: palette.sidebar,
    };
    let clicks = Clicks {
        link: CaelumApp::on_link(cx),
        reveal: None,
        fold: Rc::new(|_, _, _| {}),
        folded: Rc::default(),
    };
    let mono = gpui_base::Theme::global(cx).tokens.typography.mono.clone();
    let shown = crate::rich::render(&topic, colors, mono, false, clicks, &Pictures::new(), 0);
    let cell = div()
        .id("topic-text")
        .when(cfg!(not(target_os = "android")), |d| d.focusable())
        .min_w_0()
        .max_w_full()
        .text_color(palette.foreground)
        .child(shown);
    Some(cell)
}

/// The conversation whose details show, and how.
#[derive(Clone, Copy)]
pub(super) struct Info<'a> {
    pub conversation: &'a Conversation,
    pub details: Option<&'a ConversationDetails>,
    pub protocol: Protocol,
    pub palette: &'a Palette,
}

impl<'a> Info<'a> {
    fn group(&self) -> bool {
        self.conversation.kind == ConversationKind::Group
    }

    fn room(&self) -> Option<&'a RoomSettings> {
        self.details.and_then(|d| d.room.as_ref())
    }

    fn section(&self, title: SharedString) -> gpui::Div {
        crate::pages::section(title, self.palette)
    }

    /// The other person in a direct chat: on XMPP, the chat's own address.
    fn other_person(&self) -> Option<String> {
        match self.protocol {
            Protocol::Matrix => self.conversation.peer.as_ref().map(|p| p.user_id.clone()),
            Protocol::Xmpp => (!self.group()).then(|| self.conversation.id.0.clone()),
        }
    }

    fn reportable(&self) -> bool {
        match self.protocol {
            Protocol::Matrix => self.group() || self.conversation.peer.is_some(),
            Protocol::Xmpp => !self.group() && self.conversation.invite.is_none(),
        }
    }

    /// What a report from here is about, where the server takes one.
    fn report_target(&self) -> Option<ReportTarget> {
        if self.group() {
            let id = self.conversation.id.clone();
            let can = self.protocol.capabilities();
            can.room_reports.then_some(ReportTarget::Room(id))
        } else {
            self.other_person().map(ReportTarget::User)
        }
    }
}

/// How safe a conversation is, in a sentence.
#[derive(Debug, PartialEq)]
struct Protection {
    title: &'static str,
    glyph: Icon,
    tone: ProtectionTone,
    text: String,
}

#[derive(Debug, PartialEq)]
enum ProtectionTone {
    Good,
    Neutral,
    Bad,
}

/// How messages in `conversation` are protected: by the other person's
/// identity where there is one, else by OMEMO being on or off, where it is
/// used.
fn protection(conversation: &Conversation, omemo: Option<bool>) -> Option<Protection> {
    let name = &conversation.name;
    let (title, glyph, tone, text) = match (conversation.peer.as_ref(), omemo) {
        (Some(peer), _) => {
            let (glyph, tone, text) = match peer.trust {
                IdentityTrust::Verified => (
                    Icon::ShieldCheck,
                    ProtectionTone::Good,
                    format!("You verified {name}."),
                ),
                IdentityTrust::Unverified => (
                    Icon::Shield,
                    ProtectionTone::Neutral,
                    format!("{name} is not verified yet."),
                ),
                IdentityTrust::Changed => (
                    Icon::ShieldAlert,
                    ProtectionTone::Bad,
                    format!("{name}'s identity changed since you verified them."),
                ),
            };
            ("Verification", glyph, tone, text)
        }
        (None, Some(true)) => (
            "Encryption",
            Icon::Lock,
            ProtectionTone::Good,
            "Messages are end-to-end encrypted with OMEMO.".to_owned(),
        ),
        (None, Some(false)) => (
            "Encryption",
            Icon::LockOpen,
            ProtectionTone::Bad,
            "Messages are not end-to-end encrypted.".to_owned(),
        ),
        (None, None) if conversation.encrypted => (
            "Encryption",
            Icon::Lock,
            ProtectionTone::Good,
            "Messages are end-to-end encrypted.".to_owned(),
        ),
        (None, None) => return None,
    };
    Some(Protection {
        title,
        glyph,
        tone,
        text,
    })
}

impl CaelumApp {
    /// The notification levels as a list to pick one from, each saying
    /// what it means, with a dot by the one chosen: a setting, not four
    /// buttons to press.
    pub(super) fn notify_choices(
        &self,
        conversation: &Conversation,
        protocol: Protocol,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let group = conversation.kind == ConversationKind::Group;
        let default = match protocol {
            Protocol::Matrix => "Follows your account's notification settings",
            Protocol::Xmpp if group => {
                "Every message in private group chats, mentions in public ones"
            }
            Protocol::Xmpp => "Every new message",
        };
        let mentions = match protocol {
            Protocol::Matrix => "Messages that mention you or one of your keywords",
            Protocol::Xmpp => "Messages that mention your nickname",
        };
        let mut choices = radio_list();
        for (level, label, meaning) in [
            (NotifyLevel::Default, "Default", default),
            (NotifyLevel::All, "All messages", "Every new message"),
            (NotifyLevel::Mentions, "Mentions only", mentions),
            (NotifyLevel::Off, "Off", "Nothing here notifies you"),
        ] {
            let chosen = conversation.notify == level;
            let row = radio_row(
                gpui::ElementId::Name(format!("notify-{label}").into()),
                label,
                meaning,
                chosen,
                palette,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.chat.update(cx, |chat, _| chat.set_notify(level));
                cx.notify();
            }));
            choices = choices.child(row);
        }
        choices
    }

    /// Whether pictures show by themselves in the conversation, as
    /// [`Self::notify_choices`].
    fn picture_choices(
        &self,
        conversation: &Conversation,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let hidden = match conversation.kind {
            ConversationKind::Group => {
                "A picture shows once you ask for it, and people show by their initials"
            }
            ConversationKind::Direct => "A picture shows once you ask for it",
        };
        let choices = [
            (None, "Default", "Follows your account’s privacy settings"),
            (
                Some(ShowPictures::Always),
                "Show",
                "Pictures load as you read",
            ),
            (Some(ShowPictures::Never), "Hide", hidden),
        ];
        choices
            .into_iter()
            .fold(radio_list(), |list, (show, label, meaning)| {
                let chosen = conversation.pictures == show;
                let id = gpui::ElementId::Name(format!("pictures-{label}").into());
                let row = radio_row(id, label, meaning, chosen, palette);
                list.child(row.on_click(cx.listener(move |this, _, _, cx| {
                    this.command(cx, |conversation| ConversationCommand::SetShowPictures {
                        conversation,
                        show,
                    });
                })))
            })
    }

    /// The details of a conversation.
    pub(super) fn render_info(
        &self,
        info: &Info,
        narrow: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = info.palette;
        let conversation = info.conversation;
        let room = info.room();
        let can = info.protocol.capabilities();
        let notifications = info
            .section("Notifications".into())
            .child(self.notify_choices(conversation, info.protocol, palette, cx));
        let chosen = self
            .chat
            .read(cx)
            .active()
            .and_then(|a| a.privacy.media_previews);
        let pictures = (chosen.is_some() && conversation.joined()).then(|| {
            info.section("Pictures".into())
                .child(self.picture_choices(conversation, palette, cx))
        });
        // Contacts are in the roster's groups; rooms are not in it.
        let grouped = can.groups_rooms || info.details.is_some_and(|d| d.can_remove);
        let organize = (grouped && conversation.joined()).then(|| {
            let title = if can.organize { "Organize" } else { "Groups" };
            info.section(title.into()).child(self.render_organize(
                can.organize,
                conversation,
                palette,
                window,
                cx,
            ))
        });
        let pinned = room
            .and_then(|r| self.render_pinned(r, palette, cx))
            .map(|list| info.section("Pinned messages".into()).child(list));
        // Above the on-screen keyboard, with the field being typed in kept
        // in view.
        let keyboard = self.hooks.keyboard_height();
        div()
            .flex()
            .flex_col()
            .h_full()
            .pb(px(keyboard))
            .when(narrow, |d| d.w_full())
            .when(!narrow, |d| {
                d.w(px(SIDE_WIDTH))
                    .flex_none()
                    .border_l_1()
                    .border_color(palette.border)
            })
            .bg(palette.sidebar)
            .child(self.render_side_header(SideTab::Info, info.group(), narrow, palette, cx))
            .child(
                div()
                    .id("info-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.keeps.info.handle)
                    .child(self.keeps.info.start())
                    .child(self.render_info_identity(info, cx))
                    .child(self.render_quick_actions(info, cx))
                    .children(self.render_info_encryption(info, cx))
                    .children(self.render_common_rooms(info, cx))
                    .children(organize)
                    .child(notifications)
                    .children(pictures)
                    .children(pinned)
                    .children(self.render_own_name(info, window, cx))
                    .children(self.render_info_account(info, cx))
                    .children(self.render_danger(info, window, cx))
                    .child(div().h(px(24.)))
                    .child(self.keeps.info.apply(keyboard)),
            )
            .into_any_element()
    }

    /// The top of the side panel: its tabs, for a group chat, and what
    /// closes it.
    pub(super) fn render_side_header(
        &self,
        shown: SideTab,
        group: bool,
        narrow: bool,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let tab = |id: &'static str, tab: SideTab, label: &'static str, count: Option<usize>| {
            let on = tab == shown;
            let color = match on {
                true => palette.foreground,
                false => palette.muted_foreground,
            };
            crate::widgets::Button::new(id)
                .accessibility_label(label)
                .role(gpui::Role::Tab)
                .selected(on)
                .relative()
                .flex()
                .items_center()
                .gap_2()
                .h_full()
                .px_2()
                .t_name()
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .cursor_pointer()
                .hover(|s| s.text_color(palette.foreground))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !on {
                        this.open_side(tab, window, cx);
                    }
                }))
                .child(label)
                .children(count.map(|count| {
                    div()
                        .t_meta()
                        .text_color(palette.muted_foreground)
                        .child(count.to_string())
                }))
                // Under its words, on the header's own line.
                .when(on, |d| {
                    d.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left(px(8.))
                            .right(px(8.))
                            .h(px(2.))
                            .rounded_t(px(2.))
                            .bg(palette.brand),
                    )
                })
        };
        let members = self.chat.read(cx).open_members().map(people::joined);
        header()
            .border_color(palette.border)
            .pr(button_inset())
            .pl(match (narrow, group) {
                (true, _) => button_inset(),
                // The first tab's words are at the edge of what is below.
                (false, true) => px(space::GUTTER - 8.),
                (false, false) => px(space::GUTTER),
            })
            .when(narrow, |d| {
                d.child(icon_button(
                    "info-back",
                    Icon::ArrowLeft,
                    "Back to the conversation",
                    palette,
                    cx.listener(|this, _, window, cx| this.close_side(window, cx)),
                ))
            })
            .child(match group {
                true => div()
                    .flex()
                    .flex_1()
                    .h_full()
                    .gap_1()
                    .child(tab("side-info", SideTab::Info, t("side-info"), None))
                    .child(tab(
                        "side-members",
                        SideTab::Members,
                        t("side-members"),
                        members,
                    )),
                false => div()
                    .flex_1()
                    .when(narrow, |d| d.px_2())
                    .t_name()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.foreground)
                    .child("Contact info"),
            })
            .when(!narrow, |d| {
                d.child(icon_button(
                    "info-close",
                    Icon::X,
                    "Close",
                    palette,
                    cx.listener(|this, _, window, cx| this.close_side(window, cx)),
                ))
            })
    }

    /// Who or what this is.
    fn render_info_identity(&self, info: &Info, cx: &Context<Self>) -> gpui::Div {
        let conversation = info.conversation;
        let palette = info.palette;
        let muted = palette.muted_foreground;
        let chat = self.chat.read(cx);
        let account = chat.active();
        let image = account.and_then(|a| a.avatar_image(conversation.avatar.as_deref()));
        let shown = image.is_some();
        let picture = avatar_or_image(
            image,
            Face::of(conversation),
            &conversation.name,
            80.,
            palette,
        );
        // A Matrix room's own ID ("!abc:server") means nothing to people;
        // a person's or an XMPP room's address does.
        let address = conversation
            .peer
            .as_ref()
            .map(|p| p.user_id.clone())
            .or_else(|| (!conversation.id.0.starts_with('!')).then(|| conversation.id.0.clone()));
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .px_4()
            .pt_6()
            .pb_4()
            .child(match (&conversation.avatar, shown) {
                (Some(key), true) => {
                    let (key, name) = (key.clone(), conversation.name.clone());
                    crate::widgets::Button::new("info-picture")
                        .accessibility_label("Show the picture large")
                        .rounded_full()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.view_portrait(&key, &name, window, cx)
                        }))
                        .child(picture)
                        .into_any_element()
                }
                _ => picture,
            })
            .child(
                selectable("info-name", conversation.name.clone())
                    .t_title()
                    .text_center()
                    .text_color(palette.foreground),
            )
            .when_some(address, |d, address| {
                d.child(
                    selectable("info-address", address)
                        .t_meta()
                        .text_center()
                        .text_color(muted),
                )
            })
            .when_some(conversation.status.clone(), |d, status| {
                d.child(
                    selectable("info-status", status)
                        .t_small()
                        .text_center()
                        .text_color(palette.foreground),
                )
            })
            .children(
                super::clock::time_in(conversation.time_zone.as_deref())
                    .map(|time| div().t_meta().text_center().text_color(muted).child(time)),
            )
            .when_some(info.details, |d, details| {
                let (topic, formatted) = (&details.topic, &details.formatted_topic);
                d.children(render_topic(topic, formatted, palette, cx).map(|d| d.pt_1().t_small()))
            })
    }

    /// What can be done from here at once.
    fn render_quick_actions(&self, info: &Info, cx: &Context<Self>) -> gpui::Div {
        let protocol = info.protocol;
        let palette = info.palette;
        div()
            .flex()
            .justify_center()
            .gap_2()
            .px_4()
            .pb_4()
            .child(quick_action(
                "info-search",
                Icon::Search,
                "Search",
                palette,
                cx.listener(|this, _, window, cx| {
                    this.open.show_details = false;
                    this.open_search(window, cx);
                }),
            ))
            .when(protocol.features().threads, |d| {
                d.child(quick_action(
                    "info-threads",
                    Icon::MessagesSquare,
                    "Threads",
                    palette,
                    cx.listener(|this, _, window, cx| {
                        this.open.show_details = false;
                        this.leave_timeline(window, cx);
                        this.open = Default::default();
                        this.chat
                            .update(cx, |chat, cx| chat.list_threads(false, cx));
                    }),
                ))
            })
            .when_some(self.chat.read(cx).link_to_open(), |d, link| {
                d.child(quick_action(
                    "info-link",
                    Icon::Link,
                    "Copy link",
                    palette,
                    cx.listener(move |this, _, _, cx| this.copy_link(&link, cx)),
                ))
            })
            // What only those who look after the room come for.
            .when(self.room_settings_label(cx).is_some(), |d| {
                d.child(quick_action(
                    "info-settings",
                    Icon::Settings,
                    "Settings",
                    palette,
                    cx.listener(|this, _, window, cx| this.open_room_settings(window, cx)),
                ))
            })
    }

    /// How messages are protected, with the full panel a tap away.
    fn render_info_encryption(&self, info: &Info, cx: &Context<Self>) -> Option<gpui::Div> {
        let palette = info.palette;
        let omemo = self.chat.read(cx).open_security().map(|s| s.enabled);
        let manage = info.conversation.peer.is_some() || omemo.is_some();
        let Protection {
            title,
            glyph,
            tone,
            text,
        } = protection(info.conversation, omemo)?;
        let color = match tone {
            ProtectionTone::Good => palette.brand,
            ProtectionTone::Neutral => palette.muted_foreground,
            ProtectionTone::Bad => palette.destructive,
        };
        Some(
            info.section(title.into()).child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(icon(glyph, 18., color))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .t_small()
                            .text_color(palette.foreground)
                            .child(text),
                    )
                    .when(manage, |d| {
                        d.child(button(
                            "info-security",
                            "Manage",
                            ButtonKind::Outline,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.open.show_details = false;
                                this.open.panel = Some(Panel::Security);
                                cx.notify();
                            }),
                        ))
                    }),
            ),
        )
    }

    /// The rooms shared with the person in a direct chat, where the
    /// server tells.
    fn render_common_rooms(&self, info: &Info, cx: &Context<Self>) -> Option<gpui::Div> {
        let conversation = info.conversation;
        let palette = info.palette;
        let muted = palette.muted_foreground;
        let can = info.protocol.capabilities();
        let chat = self.chat.read(cx);
        let account = chat.active();
        conversation
            .peer
            .as_ref()
            .filter(|_| can.mutual_rooms)
            .and_then(|peer| chat.mutual_rooms(&peer.user_id))
            .map(|rooms| {
                let mut list = div().flex().flex_col().gap_1();
                if rooms.is_empty() {
                    list = list.child(
                        div()
                            .t_small()
                            .text_color(muted)
                            .child("No other rooms in common."),
                    );
                }
                for (ix, room) in rooms.into_iter().enumerate() {
                    let id = room.id.clone();
                    list = list.child(
                        div().flex().fill_past_edges().child(
                            crate::widgets::Button::new(("info-common", ix))
                                .accessibility_label(format!("Open {}", room.name))
                                .flex()
                                .items_center()
                                .justify_start()
                                .gap_2()
                                .w_full()
                                .py_1()
                                .px_2()
                                .rounded(px(8.))
                                .cursor_pointer()
                                .hover_fade(gpui::transparent_black(), palette.accent)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open.show_details = false;
                                    this.open_conversation(id.clone(), cx);
                                    cx.notify();
                                }))
                                .child(avatar_or_image(
                                    account.and_then(|a| a.avatar_image(room.avatar.as_deref())),
                                    Face::Room(&room.id.0),
                                    &room.name,
                                    32.,
                                    palette,
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .t_name()
                                        .text_color(palette.foreground)
                                        .child(room.name.clone()),
                                ),
                        ),
                    );
                }
                info.section("Rooms in common".into()).child(list)
            })
    }

    /// What an administrator of the person's server does about their account
    /// on it.
    fn render_info_account(&self, info: &Info, cx: &Context<Self>) -> Option<gpui::Div> {
        let user = info.other_person()?;
        let account =
            self.render_server_account(&user, &info.conversation.name, info.palette, cx)?;
        let title = super::server_accounts::title(&user);
        Some(info.section(title).child(account))
    }

    /// The name the user goes by in an XMPP group chat, or gives a contact.
    fn render_own_name(
        &self,
        info: &Info,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<gpui::Div> {
        let details = info.details?;
        let (title, label, input, action, detail, id) = if info.group() {
            details.nickname.as_ref()?;
            (
                "You here",
                "Your nickname",
                &self.fields.nick,
                "Change",
                Detail::Nickname,
                "nickname",
            )
        } else {
            details.can_rename.then_some(())?;
            (
                "In your contacts",
                "Name",
                &self.fields.rename,
                "Rename",
                Detail::Name,
                "rename",
            )
        };
        let field = super::rooms::field_row(
            id,
            label,
            input,
            action,
            info.palette,
            window,
            cx,
            move |this, window, cx| this.submit_detail(detail, window, cx),
        );
        Some(info.section(title.into()).child(field))
    }

    /// Leaving, or dropping the contact, which ask first; and telling the
    /// server's administrators about the room or the person, or not hearing
    /// from the person any more.
    fn render_danger(&self, info: &Info, window: &Window, cx: &Context<Self>) -> Option<gpui::Div> {
        let leaves = self.can_leave(info.conversation, cx);
        let can_leave = leaves || info.details.is_some_and(|d| d.can_remove);
        if !can_leave && !info.reportable() {
            return None;
        }
        let confirming = if leaves {
            self.open.confirm_leave
        } else {
            self.open.confirm_remove
        };
        let zone = div()
            .flex()
            .flex_col()
            .gap_3()
            .px_4()
            .py_4()
            .border_t_1()
            .border_color(info.palette.border);
        Some(if confirming {
            zone.child(self.render_leave_question(info, window, cx))
        } else {
            zone.children(self.render_report_actions(info, cx))
                .when(can_leave, |zone| zone.child(self.render_leave(info, cx)))
        })
    }

    /// Asks before leaving, or dropping the contact.
    fn render_leave_question(&self, info: &Info, window: &Window, cx: &Context<Self>) -> gpui::Div {
        let conversation = info.conversation;
        let palette = info.palette;
        let leaves = self.can_leave(conversation, cx);
        let question = if leaves {
            self.leave_question(conversation, cx)
        } else {
            format!(
                "Remove {} from your contacts? You will stop seeing each other's status. \
                 The chat history stays.",
                conversation.name
            )
        };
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
            .children(leaves.then(|| self.render_leave_reason(palette, window, cx)))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button(
                            "info-danger-cancel",
                            "Cancel",
                            ButtonKind::Outline,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.open.confirm_leave = false;
                                this.open.confirm_remove = false;
                                cx.notify();
                            }),
                        )
                        .flex_1(),
                    )
                    .child(
                        button(
                            "info-danger-confirm",
                            if leaves { "Leave" } else { "Remove" },
                            ButtonKind::Danger,
                            palette,
                            cx.listener(move |this, _, _, cx| {
                                this.open.confirm_leave = false;
                                this.open.confirm_remove = false;
                                this.open.show_details = false;
                                let reason = typed_reason(&this.rooms.leave_reason, cx);
                                this.chat.update(cx, |chat, _| {
                                    if leaves {
                                        chat.leave_conversation(reason)
                                    } else {
                                        chat.remove_contact()
                                    }
                                });
                                cx.notify();
                            }),
                        )
                        .flex_1(),
                    ),
            )
    }

    fn render_report_actions(&self, info: &Info, cx: &Context<Self>) -> Option<gpui::Div> {
        let conversation = info.conversation;
        let palette = info.palette;
        let group = info.group();
        let can = info.protocol.capabilities();
        let peer = info.other_person();
        let target = info.report_target()?;
        let ignored = self
            .chat
            .read(cx)
            .active()
            .map(|a| a.privacy.ignored.clone())
            .unwrap_or_default();
        let name = conversation.name.clone();
        let mut chips = word_chip_row().child(
            action_chip(
                "info-report".into(),
                match group {
                    true => format!("Report {}", words(info.protocol).room),
                    false => "Report".to_owned(),
                },
                Some(icon(Icon::Flag, 14., palette.destructive)),
                palette,
            )
            .text_color(palette.destructive)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.start_report(target.clone(), name.clone(), window, cx)
            })),
        );
        if let Some(peer) = peer.filter(|_| !group) {
            let is_ignored = ignored.contains(&peer);
            chips = chips.child(
                action_chip(
                    "info-ignore".into(),
                    super::rooms::ignore_label(can.blocks_on_server, is_ignored),
                    Some(icon(
                        if is_ignored { Icon::Eye } else { Icon::EyeOff },
                        14.,
                        palette.destructive,
                    )),
                    palette,
                )
                .text_color(palette.destructive)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let user = peer.clone();
                    this.chat.update(cx, |chat, _| {
                        chat.send_active(caelum_core::AccountCommand::SetIgnored {
                            user,
                            ignored: !is_ignored,
                        })
                    });
                })),
            );
        }
        Some(chips)
    }

    fn render_leave(&self, info: &Info, cx: &Context<Self>) -> gpui::Div {
        let palette = info.palette;
        let leaves = self.can_leave(info.conversation, cx);
        word_chip_row().child(
            action_chip(
                "info-danger".into(),
                match (leaves, info.group()) {
                    (true, true) => format!("Leave this {}", words(info.protocol).room),
                    (true, false) => "Leave this chat".to_owned(),
                    (false, _) => "Remove contact".to_owned(),
                },
                Some(icon(
                    if leaves {
                        Icon::DoorOpen
                    } else {
                        Icon::UserMinus
                    },
                    14.,
                    palette.destructive,
                )),
                palette,
            )
            .text_color(palette.destructive)
            .on_click(cx.listener(move |this, _, _, cx| {
                if leaves {
                    this.open.confirm_leave = true;
                } else {
                    this.open.confirm_remove = true;
                }
                cx.notify();
            })),
        )
    }

    fn own_id(&self, cx: &gpui::App) -> String {
        let account = self.chat.read(cx).active();
        account.map(|a| a.user_id.clone()).unwrap_or_default()
    }
}

/// A round button with its name under it, for the panel's quick actions.
fn quick_action(
    id: &'static str,
    glyph: Icon,
    label: &'static str,
    palette: &Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    crate::widgets::Button::new(id)
        .accessibility_label(label)
        .flex()
        .flex_col()
        .items_center()
        .gap_1()
        .flex_1()
        .max_w(px(84.))
        .py_2()
        .rounded(px(10.))
        .cursor_pointer()
        .hover_fade(palette.muted, palette.brand_wash)
        .on_click(on_click)
        .child(icon(glyph, 18., palette.foreground))
        .child(div().t_meta().text_color(palette.foreground).child(label))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protection_follows_identity_then_omemo_then_the_room() {
        let mut chat = Conversation::new("ana@example.org", "Ana", ConversationKind::Direct);
        assert_eq!(protection(&chat, None), None);
        let tone = |chat: &Conversation, omemo| protection(chat, omemo).unwrap().tone;
        assert_eq!(tone(&chat, Some(true)), ProtectionTone::Good);
        assert_eq!(tone(&chat, Some(false)), ProtectionTone::Bad);
        chat.encrypted = true;
        assert_eq!(tone(&chat, None), ProtectionTone::Good);
        chat.peer = Some(caelum_core::PeerIdentity {
            user_id: "@ana:example.org".into(),
            trust: IdentityTrust::Changed,
        });
        let changed = protection(&chat, Some(true)).unwrap();
        assert_eq!(changed.title, "Verification");
        assert_eq!(changed.tone, ProtectionTone::Bad);
    }

    #[gpui::test]
    fn rooms_are_reported_only_where_the_server_takes_it(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_base::init);
        let palette = cx.update(|cx| Palette::get(cx));
        let room = Conversation::new("room@muc.example.org", "Garden", ConversationKind::Group);
        let info = |protocol| Info {
            conversation: &room,
            details: None,
            protocol,
            palette: &palette,
        };
        assert!(info(Protocol::Matrix).report_target().is_some());
        assert!(info(Protocol::Xmpp).report_target().is_none());
    }
}
