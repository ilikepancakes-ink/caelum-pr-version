// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Sending on what the user shared from another app: they pick a
//! conversation, and it goes into the composer there, for them to send.

use caelum_core::app;
use gpui::{Context, Window};

use super::CaelumApp;
use super::overlays::Purpose;
use crate::Shared;

impl CaelumApp {
    /// Takes what the user shared from another app.
    pub(super) fn shared_with(
        &mut self,
        shared: Shared,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.activate_window();
        if shared.unread > 0 {
            let error = match shared.unread {
                1 if shared.files.is_empty() => "The file could not be read.".to_owned(),
                1 => "One of the files could not be read.".to_owned(),
                n => format!("{n} files could not be read."),
            };
            self.chat.update(cx, |chat, cx| {
                chat.error = Some(error);
                cx.notify();
            });
        }
        if shared.files.is_empty() && shared.text.trim().is_empty() {
            return;
        }
        if self.chat.read(cx).signed_in().next().is_none() {
            let text = format!("Sign in to {} to share that.", app().name);
            self.chat.update(cx, |chat, cx| chat.set_notice(text, cx));
        }
        self.from_outside.shared = Some(shared);
        self.offer_waiting_share(window, cx);
    }

    /// Asks which conversation gets what was shared, once an account is
    /// there.
    pub(super) fn offer_waiting_share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat.read(cx).signed_in().next().is_none() {
            return;
        }
        let Some(shared) = self.from_outside.shared.take() else {
            return;
        };
        // What covers the conversation goes, as that shows next.
        self.adding_account = false;
        self.settings.update(cx, |settings, cx| settings.close(cx));
        self.close_viewer(cx);
        self.call.update(cx, |call, cx| call.set_full(false, cx));
        self.pick_conversation(Purpose::Share(shared), window, cx);
        // The keyboard would hide the conversations to choose from.
        if crate::layout::touch_screen() {
            window.focus(&self.focus, cx);
        }
    }

    /// Puts what was shared into the composer of the conversation that just
    /// opened, after what is there.
    pub(super) fn take_shared(
        &mut self,
        shared: Shared,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The draft of this conversation is the one to add to.
        self.follow_composer(window, cx);
        self.cancel_editing(window, cx);
        self.open.poll = None;
        self.open.location = None;
        self.attach_paths(&shared.files, cx);
        let shared = shared.text.trim();
        if !shared.is_empty() {
            let mut text = self.composer.read(cx).value().trim_end().to_owned();
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(shared);
            self.set_composer(text, window, cx);
            self.save_draft(cx);
        }
        cx.notify();
    }
}
