// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The app on this device, whichever the account.

use caelum_core::{AccountCommand, BackendCommand};
use gpui::prelude::FluentBuilder as _;
use gpui::{Context, ParentElement as _, Styled as _, Window, div};

use super::{SettingsEvent, SettingsPanel};
use crate::app::choice_chip;
use crate::app_name;
use crate::i18n::t;
use crate::icons::{Icon, icon};
use crate::layout::{Edge as _, chip_row};
use crate::state::Account;
use crate::theme::{Palette, ThemeChoice, Type as _, space};
use crate::widgets::{ButtonKind, button, icon_button, text_field};
use crate::zoom::px;

/// The colors to tell accounts apart by, but for the first, which shows the
/// account's picture.
const ACCOUNT_COLORS: [(&str, Option<u32>); 6] = [
    ("Default", None),
    ("Teal", Some(0x117480)),
    ("Blue", Some(0x3963bb)),
    ("Violet", Some(0x8250b8)),
    ("Rose", Some(0xb33b66)),
    ("Orange", Some(0xac501a)),
];

/// How large one of those is to see.
const SWATCH: f32 = 28.;

impl SettingsPanel {
    /// Locks the accounts with the passphrase typed, or with `on` false
    /// stops locking them.
    pub(super) fn set_passphrase(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let storage = self.chat.read(cx).storage().clone();
        let locked = storage.has_passphrase();
        let [current, new, repeat] = [0, 1, 2].map(|n| self.lock[n].read(cx).value().to_string());
        let problem = if on && new.chars().count() < 8 {
            Some("Choose a passphrase of at least 8 characters.")
        } else if on && new != repeat {
            Some("The new passphrases do not match.")
        } else {
            None
        };
        self.lock_result = Some(match problem {
            Some(problem) => (problem.to_owned(), true),
            None => {
                let current = locked.then_some(current.as_str());
                match storage.set_passphrase(current, on.then_some(new.as_str())) {
                    Ok(true) => {
                        for input in &self.lock {
                            input.update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        if let Some(changed) = &self.hooks.passphrase_changed {
                            changed();
                        }
                        let text = if on {
                            format!(
                                "{} asks for the passphrase the next time it opens.",
                                app_name()
                            )
                        } else {
                            format!("{} opens without a passphrase.", app_name())
                        };
                        (text, false)
                    }
                    Ok(false) => ("That is not the current passphrase.".to_owned(), true),
                    Err(e) => (format!("The passphrase is not changed: {e:#}"), true),
                }
            }
        });
        cx.notify();
    }

    /// Types into the passphrase fields and submits them.
    #[cfg(test)]
    pub fn try_passphrase(
        &mut self,
        on: bool,
        fields: [&str; 3],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        for (input, text) in self.lock.iter().zip(fields) {
            input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        }
        self.set_passphrase(on, window, cx);
        let (text, wrong) = self.lock_result.clone().unwrap();
        if wrong { Err(text) } else { Ok(text) }
    }

    /// The passphrase that locks the accounts in the browser.
    pub(super) fn render_lock(
        &self,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let locked = self.chat.read(cx).storage().has_passphrase();
        let mut column = div().flex().flex_col().gap_3().child(
            div()
                .t_small()
                .text_color(palette.muted_foreground)
                .child(if locked {
                    format!(
                        "{} asks for your passphrase each time it opens here. If you forget it, \
                         you have to sign in to all your accounts again.",
                        app_name()
                    )
                } else {
                    format!(
                        "This browser keeps your passwords, sign-ins and encryption keys where \
                         others who use its profile can read them. With a passphrase they are \
                         encrypted, and {} asks for it each time it opens. It goes for all your \
                         accounts here.",
                        app_name()
                    )
                }),
        );
        let fields = [
            ("lock-current", "Current passphrase"),
            ("lock-new", "New passphrase"),
            ("lock-repeat", "New passphrase again"),
        ];
        for ((id, label), input) in fields.into_iter().zip(&self.lock).skip(!locked as usize) {
            column = column.child(text_field(id, label, input, palette, window, cx));
        }
        if let Some((text, wrong)) = &self.lock_result {
            let color = if *wrong {
                palette.destructive
            } else {
                palette.brand
            };
            column = column.child(div().t_small().text_color(color).child(text.clone()));
        }
        column.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(button(
                    "lock-set",
                    if locked {
                        "Change passphrase"
                    } else {
                        "Set passphrase"
                    },
                    ButtonKind::Secondary,
                    palette,
                    cx.listener(|this, _, window, cx| this.set_passphrase(true, window, cx)),
                ))
                .when(locked, |d| {
                    d.child(button(
                        "lock-off",
                        "Turn off",
                        ButtonKind::Outline,
                        palette,
                        cx.listener(|this, _, window, cx| this.set_passphrase(false, window, cx)),
                    ))
                }),
        )
    }

    /// How far back messages can be searched on this device.
    pub(super) fn render_search_depth(
        &self,
        account: &Account,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let mut list = crate::widgets::radio_list();
        for (value, label, meaning) in [
            (
                false,
                "The last three months",
                "Older messages are loaded when you ask for them in a search",
            ),
            (
                true,
                "Everything",
                "Loads all older messages of your chats in the background. This can take days, \
                 and uses data and space on this device",
            ),
        ] {
            let on = account.loads_history == value;
            list = list.child(
                crate::widgets::radio_row(
                    gpui::ElementId::Name(format!("history-{value}").into()),
                    label,
                    meaning,
                    on,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !on {
                        this.send(
                            BackendCommand::Account(AccountCommand::SetLoadsHistory(value)),
                            cx,
                        );
                    }
                })),
            );
        }
        list
    }

    pub(super) fn render_theme(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        self.render_choice(
            "settings-theme",
            &[
                (ThemeChoice::System, t("theme-system")),
                (ThemeChoice::Light, t("theme-light")),
                (ThemeChoice::Dark, t("theme-dark")),
            ],
            self.chat.read(cx).theme(),
            palette,
            cx,
            |this, choice, cx| this.chat.update(cx, |chat, cx| chat.set_theme(choice, cx)),
        )
    }

    pub(super) fn render_density(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        self.render_choice(
            "settings-density",
            &[(false, t("messages-roomy")), (true, t("messages-compact"))],
            self.chat.read(cx).compact(),
            palette,
            cx,
            |this, compact, cx| {
                this.chat.update(cx, |chat, cx| {
                    if chat.compact() != compact {
                        chat.toggle_compact(cx);
                    }
                })
            },
        )
    }

    /// What the list says of each conversation.
    pub(super) fn render_list_style(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        self.render_choice(
            "settings-list",
            &[(false, t("list-names")), (true, t("list-pictures"))],
            self.chat.read(cx).detailed_list(),
            palette,
            cx,
            |this, on, cx| {
                this.chat
                    .update(cx, |chat, cx| chat.set_detailed_list(on, cx))
            },
        )
    }

    /// The language the app speaks, and translations aim for.
    pub(super) fn render_language(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        let chosen = self.chat.read(cx).language();
        let mut row = div().flex().flex_wrap().gap_2();
        for &language in crate::i18n::Language::ALL {
            let label = match language {
                crate::i18n::Language::En => language.name().to_owned(),
                _ => format!("{} · {}", language.native_name(), language.name()),
            };
            let on = language == chosen;
            let mark = on.then(|| icon(Icon::Check, 14., palette.primary_foreground));
            row = row.child(
                choice_chip(
                    format!("language-{}", language.code()),
                    label,
                    mark,
                    on,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.chat
                        .update(cx, |chat, cx| chat.set_language(language, cx));
                    cx.notify();
                })),
            );
        }
        div().flex().flex_col().gap_3().child(row).child(
            div()
                .t_small()
                .text_color(palette.muted_foreground)
                .child(t("language-about")),
        )
    }

    pub(super) fn render_clock(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        self.render_choice(
            "settings-clock",
            &[(false, t("clock-24")), (true, t("clock-12"))],
            self.chat.read(cx).twelve_hours(),
            palette,
            cx,
            |this, on, cx| {
                this.chat
                    .update(cx, |chat, cx| chat.set_twelve_hours(on, cx))
            },
        )
    }

    /// How large everything is, with the steps the zoom shortcuts take.
    pub(super) fn render_size(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        let step = |id: &'static str, glyph: Icon, label: &'static str, step: i32| {
            icon_button(
                id,
                glyph,
                label,
                palette,
                cx.listener(move |this, _, _, cx| crate::zoom::change(step, &this.chat, cx)),
            )
            .colors(palette.muted, palette.fill_selected)
        };
        let factor = crate::zoom::factor();
        chip_row()
            .items_center()
            .child(step("settings-smaller", Icon::Minus, t("size-smaller"), -1))
            .child(
                div()
                    .w(px(48.))
                    .text_center()
                    .t_small()
                    .text_color(palette.foreground)
                    .child(format!("{:.0}%", factor * 100.)),
            )
            .child(step("settings-larger", Icon::Plus, t("size-larger"), 1))
            .when(factor != 1., |d| {
                d.child(button(
                    "settings-size-reset",
                    t("size-reset"),
                    ButtonKind::Ghost,
                    palette,
                    cx.listener(|this, _, _, cx| crate::zoom::change(0, &this.chat, cx)),
                ))
            })
    }

    /// The color that tells the account from the user's others here, in
    /// place of its picture.
    pub(super) fn render_color(
        &self,
        account: &Account,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let chosen = self.chat.read(cx).account_color(&account.id);
        let swatches = ACCOUNT_COLORS.map(|(name, fill)| {
            let selected = chosen == fill;
            let id = account.id.clone();
            let bg = fill
                .map(|rgb| gpui::rgb(rgb).into())
                .unwrap_or(palette.muted);
            let label = match fill {
                Some(_) => name.to_owned(),
                None => "Your picture".to_owned(),
            };
            let swatch =
                crate::widgets::Button::new(gpui::ElementId::Name(format!("avatar-{name}").into()))
                    .accessibility_label(format!("{label} as the account's avatar"))
                    .selected(selected)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .size(px(space::TOUCH))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.chat
                            .update(cx, |chat, cx| chat.set_account_color(id.clone(), fill, cx));
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(SWATCH))
                            .bg(bg)
                            .rounded_full()
                            .when(selected || fill.is_none(), |d| {
                                d.child(icon(
                                    if selected { Icon::Check } else { Icon::X },
                                    16.,
                                    crate::theme::contrasting_ink(bg),
                                ))
                            }),
                    );
            crate::widgets::with_tooltip(swatch, label)
        });
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .t_small()
                    .text_color(palette.muted_foreground)
                    .child("Tells your accounts apart. Only you see it."),
            )
            .child(
                // Each swatch is smaller than what a finger reaches.
                div()
                    .flex()
                    .flex_wrap()
                    .icon_flush(px(space::TOUCH), SWATCH)
                    .children(swatches),
            )
    }

    pub(super) fn render_about(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        div().flex().child(button(
            "settings-about",
            format!("About {}", app_name()),
            ButtonKind::Outline,
            palette,
            cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::About)),
        ))
    }
}
