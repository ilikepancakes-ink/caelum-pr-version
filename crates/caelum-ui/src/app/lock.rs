// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The window while the app is locked: it shows the question for the
//! password and nothing else, and what was open waits beneath.

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, WeakFocusHandle, Window, div,
};

use super::CaelumApp;
use crate::lock_screen::LockScreen;
use crate::state::ChatState;
use crate::theme::Palette;
use crate::zoom::px;
use crate::{PlatformHooks, Protection};

pub(super) struct Locking {
    pub(super) screen: Entity<LockScreen>,
    /// The last frame showed the screen.
    shown: bool,
    /// What had focus when the app locked.
    before: Option<WeakFocusHandle>,
    /// What the platform was last asked to keep from others.
    protection: Protection,
}

impl Locking {
    pub(super) fn new(
        chat: &Entity<ChatState>,
        hooks: &PlatformHooks,
        window: &mut Window,
        cx: &mut Context<CaelumApp>,
    ) -> Self {
        let screen = cx.new(|cx| LockScreen::new(chat.clone(), hooks.clone(), window, cx));
        Self {
            screen,
            shown: false,
            before: None,
            // How a window starts.
            protection: Protection {
                screenshots: false,
                recents: false,
            },
        }
    }

    pub(super) fn take_focus(&self, window: &mut Window, cx: &mut App) {
        let screen = self.screen.clone();
        screen.update(cx, |screen, cx| screen.take_focus(window, cx));
    }
}

impl CaelumApp {
    /// The locked window, if the app is.
    pub(super) fn render_lock(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.chat.read(cx).is_locked() {
            if std::mem::take(&mut self.lock.shown) {
                let before = self.lock.before.take().and_then(|before| before.upgrade());
                // Once what it is in is drawn again.
                cx.on_next_frame(window, move |this, window, cx| {
                    if this.chat.read(cx).is_locked() {
                        return;
                    }
                    // That would bring up the keyboard on a phone.
                    let before = before.filter(|before| {
                        !crate::layout::touch_screen() && before.is_rendered(window)
                    });
                    window.focus(&before.unwrap_or_else(|| this.focus.clone()), cx);
                });
            }
            return None;
        }
        if !std::mem::replace(&mut self.lock.shown, true) {
            self.lock.before = window.focused(cx).map(|focused| focused.downgrade());
            let screen = self.lock.screen.clone();
            cx.defer_in(window, move |_, window, cx| {
                screen.update(cx, |screen, cx| screen.reset(window, cx));
            });
        }
        // What opens beneath, such as a shared link, must not get the keys.
        cx.defer_in(window, |this, window, cx| {
            if this.chat.read(cx).is_locked() {
                this.lock.take_focus(window, cx);
            }
        });
        self.offer_back(cx);
        let palette = Palette::get(cx);
        let insets = self.hooks.safe_area();
        Some(
            div()
                .id("caelum-locked")
                .size_full()
                .bg(palette.background)
                .text_color(palette.foreground)
                .font(crate::theme::ui_font(cx))
                .pt(px(insets.top))
                .pb(px(insets.bottom + self.hooks.keyboard_height()))
                .pl(px(insets.left))
                .pr(px(insets.right))
                .child(self.lock.screen.clone())
                .into_any_element(),
        )
    }

    /// Has the platform keep the window from others as the user chose.
    pub(super) fn protect(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(protect) = self.hooks.protect.clone() else {
            return;
        };
        let lock = self.chat.read(cx).app_lock();
        let wanted = Protection {
            screenshots: !lock.screenshots(),
            recents: lock.is_set() || !lock.screenshots(),
        };
        if std::mem::replace(&mut self.lock.protection, wanted) == wanted {
            return;
        }
        if let Err(e) = protect(wanted, window) {
            log::error!("keeping the window from others: {e}");
            self.chat.update(cx, |chat, cx| {
                chat.error = Some(format!("Could not change who can see the window: {e}"));
                cx.notify();
            });
        }
    }
}
