// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What notifies the user, and how messages arrive while the app is closed.

use caelum_core::{AccountCommand, Alert, NotifyAbout, NotifyDefaults, NotifyLevel, NotifyRule};
use gpui::prelude::FluentBuilder as _;
use gpui::{Context, ParentElement as _, SharedString, Styled as _, Window, div};

use super::{SettingsPanel, row_of_choices};
use crate::app_name;
use crate::i18n::t;
use crate::icons::{Icon, icon};
use crate::layout::{chip_row, row_gap};
use crate::motion::HoverFadeExt as _;
use crate::theme::{Palette, Type as _, space};
use crate::widgets::{ButtonKind, button, icon_button, text_field};
use crate::zoom::px;

/// What of someone's messages can notify, apart from the rest.
pub(crate) const PERSON_LEVELS: [(NotifyLevel, &str); 2] = [
    (NotifyLevel::All, "All messages"),
    (NotifyLevel::Mentions, "Mentions only"),
];

/// The choices of [`SettingsPanel::render_running`].
const RUN_ON: &str = "run-on";

const RUN_AT_LOGIN: &str = "run-at-login";

/// How messages arrive while the app is closed, unless it stays connected.
fn closed_meaning(state: &crate::BackgroundState, app: &str) -> String {
    match &state.push_app {
        Some(name) if state.push => format!("{name} wakes {app} for new messages"),
        _ if state.push => format!("Your push service wakes {app} for new messages"),
        _ => format!("Messages arrive only while {app} is open or in your recent apps"),
    }
}

impl SettingsPanel {
    pub(super) fn add_keyword(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let keyword = self.keyword.read(cx).value().trim().to_owned();
        if keyword.is_empty() {
            return;
        }
        self.send(AccountCommand::SetKeyword { keyword, on: true }, cx);
        self.keyword
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// Has every message of the person typed notify the user.
    pub(super) fn add_person(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let user = self.person.read(cx).value().trim().to_owned();
        if user.is_empty() {
            return;
        }
        let level = NotifyLevel::All;
        self.send(AccountCommand::SetPersonLevel { user, level }, cx);
        self.person
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    #[cfg(test)]
    pub fn try_person(&mut self, user: &str, window: &mut Window, cx: &mut Context<Self>) {
        let user = user.to_owned();
        self.person
            .update(cx, |input, cx| input.set_value(user, window, cx));
        self.add_person(window, cx);
    }

    #[cfg(test)]
    pub fn try_keyword(&mut self, keyword: &str, window: &mut Window, cx: &mut Context<Self>) {
        let keyword = keyword.to_owned();
        self.keyword
            .update(cx, |input, cx| input.set_value(keyword, window, cx));
        self.add_keyword(window, cx);
    }

    /// What notifies where a chat has no setting of its own, and the words
    /// that always do.
    pub(super) fn render_notifications(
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
            .child(self.render_people(&defaults.people, palette, window, cx))
            .when(!defaults.others.is_empty(), |d| {
                let rules = defaults.others.iter();
                let rules = rules.map(|rule| self.render_rule(rule, palette, cx));
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(label("Rules of other apps"))
                        .children(rules),
                )
            })
    }

    /// The people whose messages notify otherwise than the rest, and a field
    /// to add to them.
    fn render_people(
        &self,
        people: &[(String, NotifyLevel)],
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let rows = people.iter().map(|(user, level)| {
            let choices = PERSON_LEVELS.map(|(value, name)| {
                let (on, user) = (value == *level, user.clone());
                crate::app::choice_chip(format!("person-{user}-{value:?}"), name, None, on, palette)
                    .accessibility_label(format!("{user}: {name}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let (user, level) = (user.clone(), value);
                        this.send(AccountCommand::SetPersonLevel { user, level }, cx);
                    }))
            });
            let gone = user.clone();
            let choices = div()
                .flex()
                .items_center()
                .gap_2()
                .children(choices)
                .child(icon_button(
                    gpui::ElementId::Name(format!("person-remove-{user}").into()),
                    Icon::X,
                    "Notify me of theirs as of all others",
                    palette,
                    cx.listener(move |this, _, _, cx| {
                        let (user, level) = (gone.clone(), NotifyLevel::Default);
                        this.send(AccountCommand::SetPersonLevel { user, level }, cx);
                    }),
                ));
            row_of_choices(user.clone(), choices, palette)
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(text_field(
                        "person",
                        "People with a setting of their own",
                        &self.person,
                        palette,
                        window,
                        cx,
                    )))
                    .child(
                        button(
                            "person-submit",
                            "Add",
                            ButtonKind::Secondary,
                            palette,
                            cx.listener(|this, _, window, cx| this.add_person(window, cx)),
                        )
                        .min_w(px(crate::widgets::FIELD_ACTION_WIDTH)),
                    ),
            )
            .children(rows)
    }

    /// A rule that another app made: what it does, and whether it is on.
    fn render_rule(&self, rule: &NotifyRule, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        let (id, gone, on) = (rule.id.clone(), rule.id.clone(), rule.on);
        let name = &rule.name;
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .t_body()
                            .text_color(palette.foreground)
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .t_small()
                            .text_color(palette.muted_foreground)
                            .child(rule.meaning.clone()),
                    ),
            )
            .child(
                crate::app::choice_chip(format!("rule-{id}"), "On", None, on, palette)
                    .accessibility_label(format!("{name}, {}", if on { "on" } else { "off" }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let (id, on) = (id.clone(), Some(!on));
                        this.send(AccountCommand::ChangeRule { id, on }, cx);
                    })),
            )
            .child(icon_button(
                gpui::ElementId::Name(format!("rule-remove-{gone}").into()),
                Icon::X,
                "Remove the rule",
                palette,
                cx.listener(move |this, _, _, cx| {
                    let (id, on) = (gone.clone(), None);
                    this.send(AccountCommand::ChangeRule { id, on }, cx);
                }),
            ))
    }

    /// Whether one kind of message notifies, makes a sound, and counts as a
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
            NotifyAbout::Invite => t("part-invitations"),
            NotifyAbout::Call => "Calls",
            NotifyAbout::Bot => "Messages from bots",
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
        let on = Alert {
            on: !alert.on,
            ..alert
        };
        let sound = Alert {
            sound: !alert.sound,
            ..alert
        };
        let highlight = Alert {
            highlight: !alert.highlight,
            ..alert
        };
        let choices = div()
            .flex()
            .gap_2()
            .when(about.can_turn_off(), |d| {
                d.child(choice("Notify", alert.on, on))
            })
            .when(alert.on && about != NotifyAbout::Bot, |d| {
                d.child(choice("Sound", alert.sound, sound)).child(choice(
                    "Highlight",
                    alert.highlight,
                    highlight,
                ))
            });
        row_of_choices(name, choices, palette)
    }

    /// What Caelum does without its window, on the desktop.
    pub(super) fn render_running(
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

    pub(super) fn render_background(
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
