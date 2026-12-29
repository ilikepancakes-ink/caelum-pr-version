// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Following links: to people, rooms and messages here, to anything else in
//! the browser.

use std::rc::Rc;

use caelum_core::{ChatLink, ConversationId, FoundMessage, app, chat_link, link_to};
use gpui::{ClipboardItem, Context, Window};

use super::CaelumApp;
use super::open::Seeking;
use crate::state::Connection;

/// Whether `url` is of the scheme that the system opens this app for.
fn of_own_scheme(url: &str) -> bool {
    app().scheme.is_some_and(|scheme| {
        url.split_once(':')
            .is_some_and(|(start, _)| start.eq_ignore_ascii_case(scheme))
    })
}

impl CaelumApp {
    /// Follows a link in a message.
    /// What opens the links in a text.
    pub(super) fn on_link(cx: &Context<Self>) -> crate::rich::LinkHandler {
        let app = cx.entity().downgrade();
        Rc::new(move |url: &str, window: &mut Window, cx: &mut gpui::App| {
            let url = url.to_owned();
            let _ = app.update(cx, |this, cx| this.open_link(&url, window, cx));
        })
    }

    pub(super) fn open_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        match chat_link(url) {
            Some(link) => self.open_chat_link(link, window, cx),
            // The system would open this app again.
            None if of_own_scheme(url) => self.link_leads_nowhere(cx),
            None => self.hooks.open_url(url, cx),
        }
    }

    /// Copies the link that leads others to a person, room or message.
    pub(super) fn copy_link(&mut self, to: &ChatLink, cx: &mut Context<Self>) {
        let Some(link) = link_to(to) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(link));
        self.chat
            .update(cx, |chat, cx| chat.set_notice("Link copied".into(), cx));
    }

    fn link_leads_nowhere(&mut self, cx: &mut Context<Self>) {
        let text = format!("{} cannot tell where that link leads.", app().name);
        self.chat.update(cx, |chat, cx| chat.set_notice(text, cx));
    }

    /// Follows a link that the system opened the app with.
    pub(super) fn opened_with(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        window.activate_window();
        match chat_link(url) {
            Some(link) => {
                self.from_outside.link = Some(link);
                self.follow_waiting_link(window, cx);
            }
            None => self.link_leads_nowhere(cx),
        }
    }

    /// Follows the link the app was opened with once an account can.
    pub(super) fn follow_waiting_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ready = self
            .chat
            .read(cx)
            .active()
            .is_some_and(|a| a.connection == Connection::Online);
        if ready && let Some(link) = self.from_outside.link.take() {
            self.adding_account = false;
            self.settings.update(cx, |settings, cx| settings.close(cx));
            self.open_chat_link(link, window, cx);
        }
    }

    pub(super) fn open_chat_link(
        &mut self,
        link: ChatLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match link {
            ChatLink::Person(id) => self.chat.update(cx, |chat, cx| chat.preview_person(id, cx)),
            ChatLink::Room { room, via, message } => {
                let id = ConversationId(room.clone());
                let known = self.chat.read(cx).active().is_some_and(|account| {
                    let conversation = account.conversations.get(&id);
                    conversation.is_some_and(|c| c.invite.is_none() && c.visit.is_none())
                        || account.spaces.iter().any(|s| s.id == id)
                });
                match known {
                    true => self.open_linked(id, message, window, cx),
                    // By its alias, the user may be in it all the same.
                    false => self
                        .chat
                        .update(cx, |chat, cx| chat.follow_room_link(room, via, message, cx)),
                }
            }
        }
    }

    /// Opens the room the user is in that a link is to, at the message if it
    /// is to one.
    pub(super) fn open_linked(
        &mut self,
        room: ConversationId,
        message: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match message {
            // Its thread may be the one that is open.
            Some(message) => {
                let open = self.chat.read(cx).active_conversation.as_ref() == Some(&room);
                if !open {
                    self.open_known(room.clone(), window, cx);
                }
                self.chat.read(cx).find_message(room, message);
            }
            None => self.open_known(room, window, cx),
        }
    }

    /// Goes to a message that a link is to, now that it is known where it
    /// is.
    pub(super) fn message_found(
        &mut self,
        conversation: &ConversationId,
        message: &str,
        result: &Result<FoundMessage, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat = self.chat.read(cx);
        if chat.active_conversation.as_ref() != Some(conversation) {
            // The user went on to another.
            return;
        }
        let found = match result {
            Ok(found) => found,
            Err(why) => {
                let why = why.clone();
                self.chat.update(cx, |chat, cx| chat.set_notice(why, cx));
                return;
            }
        };
        let open = chat.thread.as_ref().map(|thread| &thread.root);
        match (&found.thread, open) {
            (Some(root), open) if open != Some(root) => self.open_thread(root.clone(), window, cx),
            (None, Some(_)) => self.close_thread(window, cx),
            _ => {}
        }
        self.go_to_message(
            Seeking {
                id: message.to_owned(),
                sent_ms: Some(found.timestamp_ms).filter(|sent| *sent > 0),
                ..Default::default()
            },
            cx,
        );
    }
}
