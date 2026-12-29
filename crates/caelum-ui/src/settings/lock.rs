// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Who gets into the app on this device: its password, what too many wrong
//! ones do, and whether pictures may be taken of its screen.

use caelum_core::LockPassword;
use caelum_core::lock::{MOST_TRIES, SHORTEST_PASSWORD, USUAL_TRIES};
use gpui::{
    AppContext as _, Context, Entity, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};
use gpui_base::input::{InputEvent, InputState};

use super::{SettingsPanel, field_with_button};
use crate::theme::{Palette, Type as _};
use crate::widgets::{ButtonKind, button, radio_list, switch_row, text_field};
use crate::{PlatformHooks, app_name};

/// The browser has a passphrase instead, which also encrypts.
pub(super) const OFFERED: bool = !cfg!(target_family = "wasm");

pub(super) struct LockForm {
    /// The password there is, a new one, and that again.
    fields: [Entity<InputState>; 3],
    /// How many wrong ones erase everything, as typed.
    tries: Entity<InputState>,
    /// A password is being checked or made ready.
    busy: bool,
    /// What came of changing it, and whether that went wrong.
    result: Option<(String, bool)>,
    tries_result: Option<(String, bool)>,
}

impl LockForm {
    pub(super) fn new(
        hooks: &PlatformHooks,
        window: &mut Window,
        cx: &mut Context<SettingsPanel>,
    ) -> Self {
        let fields: [_; 3] = std::array::from_fn(|_| {
            let input = cx.new(|cx| InputState::new(window, cx).masked(true));
            hooks.bind_input(&input, crate::ime::Field::Secret, window, cx);
            input
        });
        let tries = cx.new(|cx| InputState::new(window, cx));
        hooks.bind_input(&tries, crate::ime::Field::Address, window, cx);
        cx.subscribe_in(
            &fields[2],
            window,
            |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.set_app_password(true, window, cx);
                }
            },
        )
        .detach();
        cx.subscribe(&tries, |this, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.save_tries(cx);
            }
        })
        .detach();
        Self {
            fields,
            tries,
            busy: false,
            result: None,
            tries_result: None,
        }
    }
}

fn told(result: &Option<(String, bool)>, palette: &Palette) -> Option<gpui::Div> {
    let (text, wrong) = result.as_ref()?;
    let color = match wrong {
        true => palette.destructive,
        false => palette.brand,
    };
    Some(div().t_small().text_color(color).child(text.clone()))
}

fn explained(text: impl Into<gpui::SharedString>, palette: &Palette) -> gpui::Div {
    div()
        .t_small()
        .text_color(palette.muted_foreground)
        .child(text.into())
}

impl SettingsPanel {
    /// Forgets what was typed before.
    pub(super) fn reset_app_lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for input in &self.app_lock.fields {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.app_lock.result = None;
        self.app_lock.tries_result = None;
        self.show_tries(window, cx);
    }

    fn show_tries(&self, window: &mut Window, cx: &mut Context<Self>) {
        let tries = self.chat.read(cx).app_lock().erase_after();
        let text = tries.unwrap_or(USUAL_TRIES).to_string();
        self.app_lock
            .tries
            .update(cx, |input, cx| input.set_value(text, window, cx));
    }

    /// Sets the password typed, or turns it off. Both need the one there is.
    fn set_app_password(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.app_lock.busy {
            return;
        }
        let [current, new, repeat] =
            [0, 1, 2].map(|n| self.app_lock.fields[n].read(cx).value().to_string());
        let problem = if on && new.chars().count() < SHORTEST_PASSWORD {
            Some(format!(
                "Choose a password of at least {SHORTEST_PASSWORD} characters."
            ))
        } else if on && new != repeat {
            Some("The new passwords do not match.".to_owned())
        } else {
            None
        };
        if let Some(problem) = problem {
            self.app_lock.result = Some((problem, true));
            return cx.notify();
        }
        self.app_lock.busy = true;
        self.app_lock.result = None;
        cx.notify();
        let kept = self.chat.read(cx).app_lock().password();
        // `None` if the current one is wrong.
        let made = cx.background_executor().spawn(async move {
            if kept.is_some_and(|kept| !kept.is(&current)) {
                return Ok(None);
            }
            on.then(|| LockPassword::new(&new)).transpose().map(Some)
        });
        cx.spawn_in(window, async move |this, cx| {
            let made = made.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.app_lock.busy = false;
                let set = match made {
                    Ok(Some(password)) => this.chat.update(cx, |chat, cx| {
                        chat.change_app_lock(|lock| lock.set_password(password), cx)
                    }),
                    Ok(None) => Err("That is not the current password.".to_owned()),
                    Err(e) => Err(format!("The password is not changed: {e:#}")),
                };
                let result = match set {
                    Ok(()) => {
                        this.reset_app_lock(window, cx);
                        let text = match on {
                            true => format!("{} asks for this password from now on.", app_name()),
                            false => format!("{} opens without a password.", app_name()),
                        };
                        (text, false)
                    }
                    Err(e) => (e, true),
                };
                this.app_lock.result = Some(result);
                cx.notify();
            });
        })
        .detach();
    }

    /// Turns erasing on, after as many wrong passwords as the field says, or
    /// off.
    fn set_erasing(&mut self, on: bool, cx: &mut Context<Self>) {
        let typed = self.app_lock.tries.read(cx).value().trim().parse::<u32>();
        let tries = match (on, typed) {
            (false, _) => None,
            (true, Ok(tries)) if (1..=MOST_TRIES).contains(&tries) => Some(tries),
            (true, _) => {
                self.app_lock.tries_result =
                    Some((format!("Choose a number from 1 to {MOST_TRIES}."), true));
                return cx.notify();
            }
        };
        let set = self.chat.update(cx, |chat, cx| {
            chat.change_app_lock(|lock| lock.set_erase_after(tries), cx)
        });
        self.app_lock.tries_result = match (set, tries) {
            (Err(e), _) => Some((e, true)),
            (Ok(()), Some(1)) => Some((
                "The first wrong password erases everything.".to_owned(),
                false,
            )),
            (Ok(()), Some(tries)) => Some((
                format!("{tries} wrong passwords in a row erase everything."),
                false,
            )),
            (Ok(()), None) => None,
        };
        cx.notify();
    }

    fn save_tries(&mut self, cx: &mut Context<Self>) {
        self.set_erasing(true, cx);
    }

    pub(super) fn render_app_password(
        &self,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let set = self.chat.read(cx).app_lock().is_set();
        let app = app_name();
        let text = if set {
            format!(
                "{app} asks for your password when it opens, and whenever you come back to it \
                 from something else. If you forget it, the only way back in is to erase the \
                 app's data and sign in again."
            )
        } else {
            format!(
                "With a password, {app} locks when you close it or go to something else, and \
                 asks for it when you come back. It goes for all your accounts here. Messages \
                 keep arriving, and notifications still show them."
            )
        };
        let mut column = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(explained(text, palette));
        let fields = [
            ("app-lock-current", "Current password"),
            ("app-lock-new", "New password"),
            ("app-lock-repeat", "New password again"),
        ];
        let fields = fields.into_iter().zip(&self.app_lock.fields);
        for ((id, label), input) in fields.skip(!set as usize) {
            column = column.child(text_field(id, label, input, palette, window, cx));
        }
        column.children(told(&self.app_lock.result, palette)).child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    button(
                        "app-lock-set",
                        if set {
                            "Change password"
                        } else {
                            "Set password"
                        },
                        ButtonKind::Secondary,
                        palette,
                        cx.listener(|this, _, window, cx| this.set_app_password(true, window, cx)),
                    )
                    .disabled(self.app_lock.busy),
                )
                .when(set, |d| {
                    d.child(
                        button(
                            "app-lock-off",
                            "Turn off",
                            ButtonKind::Outline,
                            palette,
                            cx.listener(|this, _, window, cx| {
                                this.set_app_password(false, window, cx)
                            }),
                        )
                        .disabled(self.app_lock.busy),
                    )
                }),
        )
    }

    /// What too many wrong passwords do.
    pub(super) fn render_erasing(
        &self,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let lock = self.chat.read(cx).app_lock();
        if !lock.is_set() {
            return explained(
                "Once there is an app password, too many wrong ones can erase the app's data.",
                palette,
            );
        }
        let on = lock.erase_after().is_some();
        let row = switch_row(
            "app-lock-erase",
            "Erase the app's data",
            "All accounts, messages, keys and settings on this device. Encrypted messages are \
             lost for good unless another device or a backup has their keys.",
            on,
            palette,
        );
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                radio_list().child(row.on_click(cx.listener(move |this, _, _, cx| {
                    this.set_erasing(!on, cx);
                }))),
            )
            .when(on, |d| {
                d.child(field_with_button(
                    "app-lock-tries",
                    "After this many wrong passwords",
                    &self.app_lock.tries,
                    "Save",
                    palette,
                    window,
                    cx,
                    Self::save_tries,
                ))
            })
            .children(told(&self.app_lock.tries_result, palette))
    }

    pub(super) fn render_screenshots(&self, palette: &Palette, cx: &Context<Self>) -> gpui::Div {
        if self.hooks.protect.is_none() {
            return explained(
                format!(
                    "This system gives {} no way to keep others from taking pictures of its \
                     window.",
                    app_name()
                ),
                palette,
            );
        }
        let on = self.chat.read(cx).app_lock().screenshots();
        let meaning = match cfg!(target_os = "macos") {
            true => {
                "When off, screenshots and recordings leave the window out, but those of newer \
                 versions of macOS may still show it"
            }
            false => "When off, the app is blank or missing in screenshots and recordings",
        };
        let row = switch_row(
            "app-lock-screenshots",
            "Allow screenshots",
            meaning,
            on,
            palette,
        );
        radio_list().child(row.on_click(cx.listener(move |this, _, _, cx| {
            let set = this.chat.update(cx, |chat, cx| {
                chat.change_app_lock(|lock| lock.set_screenshots(!on), cx)
            });
            if let Err(e) = set {
                this.chat.update(cx, |chat, cx| {
                    chat.error = Some(e);
                    cx.notify();
                });
            }
            cx.notify();
        })))
    }

    /// Types into the password fields and submits them.
    #[cfg(test)]
    pub fn try_app_password(
        &mut self,
        on: bool,
        fields: [&str; 3],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (input, text) in self.app_lock.fields.iter().zip(fields) {
            input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        }
        self.set_app_password(on, window, cx);
    }

    /// Types how many wrong passwords erase everything, and saves that.
    #[cfg(test)]
    pub fn try_erasing(&mut self, tries: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.app_lock.tries.update(cx, |input, cx| {
            input.set_value(tries.to_owned(), window, cx)
        });
        self.save_tries(cx);
    }

    /// What came of the last change to the password: an error if it went
    /// wrong.
    #[cfg(test)]
    pub fn app_password_result(&self) -> Option<Result<(), String>> {
        let (text, wrong) = self.app_lock.result.clone()?;
        Some(if wrong { Err(text) } else { Ok(()) })
    }
}
