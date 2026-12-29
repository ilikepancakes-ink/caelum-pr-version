// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What shows in place of everything else while the app is locked: the
//! question for its password.

use std::sync::Arc;

use gpui::{
    AppContext as _, Context, Entity, Focusable as _, Image, ImageFormat, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, img, prelude::FluentBuilder as _,
};
use gpui_base::input::{InputEvent, InputState};

use crate::state::ChatState;
use crate::theme::{Palette, Type as _};
use crate::widgets::{ButtonKind, announced, button, selectable, target_size, text_field_with};
use crate::zoom::px;
use crate::{PlatformHooks, app_name};

pub struct LockScreen {
    chat: Entity<ChatState>,
    hooks: PlatformHooks,
    password: Entity<InputState>,
    checking: bool,
    /// The last password was not the right one.
    wrong: bool,
    logo: Arc<Image>,
    _subscriptions: Vec<Subscription>,
}

impl LockScreen {
    pub fn new(
        chat: Entity<ChatState>,
        hooks: PlatformHooks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        hooks.bind_input(&password, crate::ime::Field::Secret, window, cx);
        let subscriptions = vec![
            cx.subscribe_in(
                &password,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.submit(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
            cx.observe(&chat, |_, _, cx| cx.notify()),
        ];
        Self {
            chat,
            hooks,
            password,
            checking: false,
            wrong: false,
            logo: Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                caelum_core::app().logo.to_vec(),
            )),
            _subscriptions: subscriptions,
        }
    }

    /// Has the keys go to the password, and to nothing hidden beneath.
    pub fn take_focus(&self, window: &mut Window, cx: &mut gpui::App) {
        if !self.password.read(cx).focus_handle(cx).is_focused(window) {
            self.password
                .update(cx, |input, cx| input.focus(window, cx));
        }
    }

    /// The app locked: what was typed before is gone.
    pub fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wrong = false;
        self.password
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let given = self.password.read(cx).value().to_string();
        if given.is_empty() || self.checking {
            return;
        }
        let Some(tried) = self.chat.update(cx, |chat, _| chat.try_password()) else {
            return;
        };
        self.checking = true;
        cx.notify();
        let password = tried.password.clone();
        let checked = cx
            .background_executor()
            .spawn(async move { password.is(&given) });
        cx.spawn_in(window, async move |this, cx| {
            let right = checked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.checking = false;
                this.reset(window, cx);
                if right {
                    return this.chat.update(cx, |chat, cx| chat.unlock(&tried, cx));
                }
                this.wrong = true;
                if this.chat.read(cx).app_lock().tries_left() == Some(0) {
                    this.erase(cx);
                }
            });
        })
        .detach();
    }

    /// Erases everything, and ends the app.
    fn erase(&mut self, cx: &mut Context<Self>) {
        let erased = self.chat.update(cx, |chat, cx| chat.erase_everything(cx));
        let ends = self.hooks.erased.clone();
        // Of the app, so that it goes on should the window close.
        let app: &mut gpui::App = cx;
        app.spawn(async move |cx| {
            erased.await;
            cx.update(|cx| match ends {
                Some(ends) => ends(cx),
                None => cx.quit(),
            });
        })
        .detach();
    }

    /// Types a password and gives it.
    #[cfg(test)]
    pub fn give(&mut self, password: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.password.update(cx, |input, cx| {
            input.set_value(password.to_owned(), window, cx)
        });
        self.submit(window, cx);
    }

    /// What is wrong, and what more of it leads to.
    fn problem(&self, cx: &gpui::App) -> Option<String> {
        let left = self.chat.read(cx).app_lock().tries_left();
        let wrong = "That is not the password.";
        match (self.wrong, left) {
            (false, _) => None,
            (true, None) => Some(wrong.to_owned()),
            (true, Some(1)) => Some(format!(
                "{wrong} One more wrong one erases your accounts and messages from this device."
            )),
            (true, Some(left)) => Some(format!(
                "{wrong} After {left} more wrong ones, your accounts and messages are erased \
                 from this device."
            )),
        }
    }

    /// A call goes on while the app is locked, and someone may call.
    fn render_call(&self, palette: &Palette, cx: &Context<Self>) -> Option<gpui::Div> {
        let calls = &self.chat.read(cx).calls;
        let (text, action) = if calls.current.is_some() {
            ("You are in a call.", Some("Hang up"))
        } else if !calls.ringing.is_empty() {
            ("Someone is calling. Unlock to answer.", None)
        } else {
            return None;
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .t_small()
                        .text_color(palette.foreground)
                        .child(text),
                )
                .children(action.map(|label| {
                    button(
                        "lock-hang-up",
                        label,
                        ButtonKind::Danger,
                        palette,
                        cx.listener(|this, _, _, cx| {
                            this.chat.update(cx, |chat, cx| chat.hang_up(cx))
                        }),
                    )
                })),
        )
    }
}

impl Render for LockScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::get(cx);
        let erasing = self.chat.read(cx).is_erasing();
        let (title, text) = if erasing {
            (
                "Erasing…".to_owned(),
                "Too many wrong passwords: your accounts and messages are being erased from \
                 this device.",
            )
        } else {
            (
                format!("{} is locked", app_name()),
                "Enter your app password to go on.",
            )
        };
        let problem = self.problem(cx).filter(|_| !erasing);
        let empty = self.password.read(cx).value().is_empty();
        let mut card = div()
            .w_full()
            .max_w(px(400.))
            .flex()
            .flex_col()
            .gap_4()
            .p_6()
            .rounded(px(16.))
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .child(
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
                    ),
            );
        if !erasing {
            card = card
                .child(text_field_with(
                    "app-password",
                    "App password",
                    &self.password,
                    None,
                    problem.is_some(),
                    &palette,
                    window,
                    cx,
                ))
                .when_some(problem, |d, problem| {
                    d.child(announced(
                        selectable("lock-problem", problem)
                            .t_small()
                            .text_color(palette.destructive),
                    ))
                })
                .child(
                    button(
                        "unlock",
                        if self.checking {
                            "Checking…"
                        } else {
                            "Unlock"
                        },
                        ButtonKind::Primary,
                        &palette,
                        cx.listener(|this, _, window, cx| this.submit(window, cx)),
                    )
                    .h(target_size(40.))
                    .disabled(self.checking || empty),
                )
                .children(self.render_call(&palette, cx));
        }
        div()
            .id("lock-screen")
            .size_full()
            .overflow_y_scroll()
            .bg(palette.background)
            .child(
                div()
                    .min_h_full()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .child(card),
            )
    }
}
