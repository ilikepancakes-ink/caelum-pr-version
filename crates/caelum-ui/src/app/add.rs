// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The dialogs that join a room, add a contact and start a group chat or a
//! space.

use caelum_core::{AccountId, Protocol, Space};
use gpui::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};
use gpui_base::input::InputState;

use super::choice_chip;
use super::{CaelumApp, rooms};
use crate::dialog::dialog;
use crate::icons::{Icon, icon};
use crate::layout::chip_row;
use crate::theme::{Palette, Type as _};
use crate::widgets::{ButtonKind, announced, button, text_field};
use crate::words::words;
use crate::zoom::px;

/// What became of what the dialog asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Asked {
    #[default]
    Nothing,
    /// This account's server has yet to answer.
    Waiting(AccountId),
    /// Why it could not be had.
    Failed(String),
}

/// What the dialog adds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum AddBox {
    Room,
    Contact,
    /// A new group chat.
    Create,
    /// A new space.
    Space,
    /// A new space inside the one being browsed.
    Subspace,
}

impl AddBox {
    /// What it is called in menus, and at its top.
    pub fn title(self, protocol: Protocol) -> String {
        let room = words(protocol).room;
        match (self, protocol) {
            (Self::Contact, Protocol::Matrix) => "Start a chat".into(),
            (Self::Contact, Protocol::Xmpp) => "Add a contact".into(),
            (Self::Room, _) => format!("Join a {room}"),
            (Self::Create, _) => format!("New {room}"),
            (Self::Space, _) => "New space".into(),
            (Self::Subspace, _) => "New subspace".into(),
        }
    }

    /// What its button does, and says while that goes on.
    fn action(self, protocol: Protocol) -> (&'static str, &'static str) {
        match (self, protocol) {
            (Self::Room, Protocol::Matrix) => ("Look up", "Joining…"),
            (Self::Room, Protocol::Xmpp) => ("Join", "Joining…"),
            (Self::Contact, Protocol::Matrix) => ("Chat", "Starting…"),
            (Self::Contact, Protocol::Xmpp) => ("Add", "Adding…"),
            (Self::Create | Self::Space | Self::Subspace, _) => ("Create", "Creating…"),
        }
    }
}

/// Joining a room, adding a contact or creating either.
pub(super) struct Adding {
    /// The dialog that does it.
    pub dialog: Option<AddBox>,
    /// What became of what that asked for.
    pub asked: Asked,
    /// The new group chat or space is private: members only, and a group
    /// chat encrypted.
    pub private: bool,
    /// The new group chat goes in the space whose rooms the list shows.
    pub in_space: bool,
}

impl Default for Adding {
    fn default() -> Self {
        Self {
            dialog: None,
            asked: Asked::Nothing,
            private: true,
            in_space: true,
        }
    }
}

impl CaelumApp {
    pub(super) fn add_box_input(&self, kind: AddBox) -> &Entity<InputState> {
        match kind {
            AddBox::Room => &self.fields.join,
            AddBox::Contact => &self.fields.contact,
            AddBox::Create | AddBox::Space | AddBox::Subspace => &self.fields.create_name,
        }
    }

    /// An example address on the active account's network.
    pub(super) fn address_hint(&self, cx: &gpui::App) -> &'static str {
        match self.chat.read(cx).active().map(|a| a.protocol) {
            Some(Protocol::Matrix) => "@friend:example.org",
            _ => "friend@example.org",
        }
    }

    pub(super) fn open_add_box(
        &mut self,
        kind: AddBox,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add.dialog = Some(kind);
        self.add.asked = Asked::Nothing;
        self.open.menu = None;
        let hint = self.address_hint(cx);
        let join = match self.chat.read(cx).active().map(|a| a.protocol) {
            Some(Protocol::Matrix) => "#room:example.org",
            _ => "room@conference.example.org",
        };
        let (field, hint) = match kind {
            AddBox::Contact => (&self.fields.contact, hint),
            AddBox::Room => (&self.fields.join, join),
            AddBox::Create | AddBox::Space | AddBox::Subspace => {
                self.add.in_space = true;
                (&self.fields.create_invite, hint)
            }
        };
        field.update(cx, |s, cx| s.set_placeholder(hint, window, cx));
        self.add_box_input(kind)
            .update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Closes the dialog and keeps what was typed in it.
    pub(super) fn close_add_box(&mut self, cx: &mut Context<Self>) {
        self.add.dialog = None;
        self.add.asked = Asked::Nothing;
        cx.notify();
    }

    /// Closes the dialog once it did what it is for.
    pub(super) fn finish_add_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self.add.dialog else {
            return;
        };
        let mut inputs = vec![self.add_box_input(kind).clone()];
        if matches!(kind, AddBox::Create | AddBox::Space | AddBox::Subspace) {
            inputs.push(self.fields.create_invite.clone());
        }
        for input in inputs {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.close_add_box(cx);
    }

    /// Keeps the dialog, if it is open, until the server has answered.
    pub(super) fn wait_for_conversation(&mut self, cx: &mut Context<Self>) {
        let account = self.chat.read(cx).active_account.clone();
        if let Some(account) = account.filter(|_| self.add.dialog.is_some()) {
            self.add.asked = Asked::Waiting(account);
            cx.notify();
        }
    }

    /// Says why a conversation cannot be had, in the dialog that asked for
    /// it if that is still there.
    pub(super) fn not_ready(&mut self, account: &AccountId, why: &str, cx: &mut Context<Self>) {
        if self.add.asked == Asked::Waiting(account.clone()) {
            self.add.asked = Asked::Failed(crate::errors::told(why));
        } else {
            self.chat
                .update(cx, |chat, _| chat.error = Some(why.to_owned()));
        }
        cx.notify();
    }

    /// Closes what is shown of a room or a person, back to the dialog that
    /// looked them up if one did.
    pub(super) fn leave_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat.update(cx, |chat, cx| chat.close_preview(cx));
        if let Some(kind) = self.add.dialog {
            self.add_box_input(kind)
                .update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    /// Joins the room or adds the contact the dialog names.
    pub(super) fn submit_add_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self.add.dialog else {
            return;
        };
        if matches!(kind, AddBox::Create | AddBox::Space | AddBox::Subspace) {
            return self.submit_create(window, cx);
        }
        if matches!(self.add.asked, Asked::Waiting(_)) {
            return;
        }
        self.add.asked = Asked::Nothing;
        let target = self.add_box_input(kind).read(cx).value();
        let target = target.trim().to_string();
        if target.is_empty() {
            return;
        }
        let link = caelum_core::chat_link(&target);
        let linked = link.is_some();
        match (link, kind) {
            // An address copied as a link.
            (Some(link), _) => self.open_chat_link(link, window, cx),
            (None, AddBox::Room) => self.chat.update(cx, |chat, cx| chat.look_at(target, cx)),
            (None, _) => self.chat.update(cx, |chat, _| chat.add_contact(target)),
        }
        let chat = self.chat.read(cx);
        // What was found shows in place of the dialog, and leads back to it.
        if chat.pages.previewed.is_some() || chat.pages.previewed_person.is_some() {
            cx.notify();
        } else if linked {
            self.finish_add_box(window, cx);
        } else {
            self.wait_for_conversation(cx);
        }
    }

    /// The space that what the dialog creates can go in, if the user may
    /// change it: for a group chat the one whose rooms the list shows, for
    /// a subspace the one being browsed.
    fn creating_in<'a>(&self, kind: AddBox, cx: &'a gpui::App) -> Option<&'a Space> {
        let chat = self.chat.read(cx);
        let chosen = match kind {
            AddBox::Create => chat.space.as_ref()?,
            AddBox::Subspace => &chat.pages.space_rooms.as_ref()?.space,
            AddBox::Room | AddBox::Contact | AddBox::Space => return None,
        };
        let space = chat.active()?.spaces.iter().find(|s| &s.id == chosen)?;
        space.can_edit.then_some(space)
    }

    /// Creates the group chat or space the dialog describes.
    pub(super) fn submit_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self
            .add
            .dialog
            .filter(|_| !matches!(self.add.asked, Asked::Waiting(_)))
        else {
            return;
        };
        let name = self.fields.create_name.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.fields
                .create_name
                .update(cx, |s, cx| s.focus(window, cx));
            return;
        }
        let invite: Vec<String> = self
            .fields
            .create_invite
            .read(cx)
            .value()
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|a| !a.is_empty())
            .map(str::to_owned)
            .collect();
        let private = self.add.private;
        let space = self
            .creating_in(kind, cx)
            .filter(|_| self.add.in_space || kind == AddBox::Subspace)
            .map(|space| space.id.clone());
        if kind == AddBox::Subspace && space.is_none() {
            // Not one at the top instead.
            self.add.asked = Asked::Failed("You can no longer add to the space it is for.".into());
            cx.notify();
            return;
        }
        self.chat.update(cx, |chat, _| match kind {
            AddBox::Space | AddBox::Subspace => chat.create_space(name, private, invite, space),
            _ => chat.create_room(name, private, invite, space),
        });
        self.wait_for_conversation(cx);
    }

    /// The dialog that adds something, if it is open.
    pub(super) fn render_add_box(
        &self,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let kind = self.add.dialog?;
        let chat = self.chat.read(cx);
        let protocol = chat.active()?.protocol;
        if chat.pages.previewed.is_some() || chat.pages.previewed_person.is_some() {
            return None;
        }
        let form = match kind {
            AddBox::Room => self.render_join_form(protocol, palette, window, cx),
            AddBox::Contact => self.render_contact_form(protocol, palette, window, cx),
            AddBox::Create | AddBox::Space | AddBox::Subspace => {
                self.render_create_form(kind, protocol, palette, window, cx)
            }
        };
        let waiting = matches!(self.add.asked, Asked::Waiting(_));
        let (action, going_on) = kind.action(protocol);
        let failed = match &self.add.asked {
            Asked::Failed(why) => Some(why.clone()),
            _ => None,
        };
        let close = cx.listener(|this, _: &gpui::ClickEvent, _, cx| this.close_add_box(cx));
        let buttons = div()
            .flex()
            .flex_none()
            .justify_end()
            .gap_2()
            .child(button(
                "add-box-close",
                "Cancel",
                ButtonKind::Ghost,
                palette,
                close,
            ))
            .child(
                button(
                    "add-box-submit",
                    if waiting { going_on } else { action },
                    ButtonKind::Primary,
                    palette,
                    cx.listener(|this, _, window, cx| this.submit_add_box(window, cx)),
                )
                .disabled(waiting),
            );
        let overlay = div()
            .id("add-box-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center();
        let card = div()
            .id("add-box")
            .flex()
            .flex_col()
            .gap_4()
            .w_full()
            .max_w(px(440.))
            .max_h_full()
            .p_5()
            .rounded(px(12.))
            .bg(palette.surface)
            .border_1()
            .border_color(palette.border)
            .shadow_lg()
            // Clicks inside the card stay in it.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex_none()
                    .t_title()
                    .text_color(palette.foreground)
                    .child(kind.title(protocol)),
            )
            .child(
                form.id("add-box-form")
                    .flex()
                    .flex_col()
                    .gap_3()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll(),
            )
            .children(failed.map(|why| {
                announced(div().id("add-box-failed"))
                    .role(gpui::Role::Label)
                    .aria_value(why.clone())
                    .debug_selector(|| "add-box-failed".into())
                    .flex_none()
                    .t_small()
                    .text_color(palette.destructive)
                    .child(why)
            }))
            .child(buttons);
        let layer = self
            .hooks
            .pad_dialog(overlay, 16.)
            .bg(gpui::black().opacity(0.5))
            .occlude()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close_add_box(cx)),
            )
            .child(card);
        Some(dialog("add-box-overlay", kind.title(protocol), layer).into_any_element())
    }

    /// The address of a room to join, or the way to those the server lists.
    fn render_join_form(
        &self,
        protocol: Protocol,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let label = match protocol {
            Protocol::Matrix => "Room ID or alias",
            Protocol::Xmpp => "Address",
        };
        let browse = super::action_chip(
            "add-box-browse".into(),
            format!("Browse public {}", words(protocol).rooms),
            Some(icon(Icon::Globe, 14., palette.foreground)),
            palette,
        )
        .colors(palette.muted, palette.fill_selected)
        .on_click(cx.listener(|this, _, window, cx| this.open_directory(window, cx)));
        div()
            .child(text_field(
                "add-box-field",
                label,
                &self.fields.join,
                palette,
                window,
                cx,
            ))
            .child(div().flex().child(browse))
    }

    /// The address of a person, with those the server knows by what is
    /// typed.
    fn render_contact_form(
        &self,
        protocol: Protocol,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let label = match protocol {
            Protocol::Matrix => "User ID, or a name to look for",
            Protocol::Xmpp => "Contact's address",
        };
        let matches = protocol.capabilities().user_directory.then(|| {
            self.render_user_matches(
                &self.fields.contact,
                "contact-match",
                palette,
                cx,
                |this, member, window, cx| {
                    this.fields.contact.update(cx, |input, cx| {
                        input.set_value(member.id.clone(), window, cx)
                    });
                    this.submit_add_box(window, cx);
                },
            )
        });
        div()
            .child(text_field(
                "add-box-field",
                label,
                &self.fields.contact,
                palette,
                window,
                cx,
            ))
            .children(matches.flatten())
    }

    /// What a new group chat or space is: its name, who may join, and whom to
    /// invite.
    fn render_create_form(
        &self,
        kind: AddBox,
        protocol: Protocol,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let mut choices = chip_row();
        for (private, label) in [(true, "Private"), (false, "Public")] {
            let on = self.add.private == private;
            let chip = choice_chip(format!("create-{label}"), label, None, on, palette);
            choices = choices.child(chip.on_click(cx.listener(move |this, _, _, cx| {
                this.add.private = private;
                cx.notify();
            })));
        }
        let parent = self.creating_in(kind, cx);
        // A subspace has to be in its space: nothing to choose.
        let space = parent.filter(|_| kind == AddBox::Create);
        let in_space = space.filter(|_| self.add.in_space);
        let explanation = match (self.add.private, protocol) {
            _ if kind == AddBox::Subspace => match self.add.private {
                true => "Members of the space it is in and people you invite can join.",
                false => "Anyone with its address can join.",
            },
            _ if kind == AddBox::Space => match self.add.private {
                true => "A space groups rooms. Only people you invite can join this one.",
                false => "A space groups rooms. Anyone with this one's address can join it.",
            },
            (true, Protocol::Matrix) if in_space.is_some() => {
                "Members of the space and people you invite can join, and messages are \
                 end-to-end encrypted."
            }
            (true, Protocol::Matrix) => {
                "Only people you invite can join, and messages are \
                                         end-to-end encrypted."
            }
            (true, Protocol::Xmpp) => {
                "Only members can join, and everyone sees each other's \
                                       address, so messages can be encrypted with OMEMO."
            }
            (false, Protocol::Matrix) => "Anyone with the room's address can join.",
            (false, Protocol::Xmpp) => "Anyone can find it on your server and join.",
        };
        div()
            .child(text_field(
                "create-name",
                "Name",
                &self.fields.create_name,
                palette,
                window,
                cx,
            ))
            .child(choices)
            .children(parent.filter(|_| kind == AddBox::Subspace).map(|parent| {
                div()
                    .t_small()
                    .text_color(palette.foreground)
                    .child(format!("In {}", parent.name))
            }))
            .children(space.map(|space| {
                let label = format!("In {}", space.name);
                let on = self.add.in_space;
                let mark = on.then(|| icon(Icon::Check, 14., palette.primary_foreground));
                let chip = choice_chip("create-in-space".into(), label, mark, on, palette);
                div()
                    .flex()
                    .child(chip.on_click(cx.listener(move |this, _, _, cx| {
                        this.add.in_space = !on;
                        cx.notify();
                    })))
            }))
            .child(
                div()
                    .t_meta()
                    .text_color(palette.muted_foreground)
                    .child(explanation),
            )
            .child(text_field(
                "create-invite",
                "Invite (optional; separate with commas)",
                &self.fields.create_invite,
                palette,
                window,
                cx,
            ))
            .children(
                protocol
                    .capabilities()
                    .user_directory
                    .then(|| {
                        self.render_user_matches(
                            &self.fields.create_invite,
                            "create-invite-match",
                            palette,
                            cx,
                            |this, member, window, cx| {
                                let input = this.fields.create_invite.clone();
                                rooms::complete_address(&input, &member.id, window, cx);
                            },
                        )
                    })
                    .flatten(),
            )
    }
}
