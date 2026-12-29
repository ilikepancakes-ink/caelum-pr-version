// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What the app remembers about the conversation being shown.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use caelum_core::{AccountId, JoinRule, Member, ReplyPreview};
use gpui::{Bounds, Entity, Pixels, Subscription, Task};
use gpui_base::CalendarState;

use super::MenuKind;
use super::emoji::EmojiTarget;
use super::files::{Attached, SpoilerDraft};
use super::location::LocationDraft;
use super::message_actions::{Pointed, Pulled};
use super::poll::PollDraft;
use super::room_settings::RoomPage;
use super::rooms::Confirm;
use crate::drafts::DraftKey;

/// A panel between the conversation's header and its messages. One shows at
/// a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Panel {
    /// Its encryption, and the other person's identity.
    Security,
    /// Its notification settings.
    Notify,
    /// The calendar to go to a day from.
    Days,
}

/// What the panel beside a group chat shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SideTab {
    /// What it is, and what the user set about it.
    #[default]
    Info,
    /// Who is in it.
    Members,
}

/// A message to go to that is not among those loaded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Seeking {
    /// Its event ID or its own.
    pub id: String,
    /// When it was sent, where that is known: it does not show if messages
    /// from well before it do and it is not among them.
    pub sent_ms: Option<i64>,
    /// The reply it was gone to from: that may name it otherwise once it has
    /// loaded (XMPP).
    pub answered_by: Option<String>,
    /// How many pages of older messages were loaded in search of it.
    pub pages: usize,
}

/// What goes along with the text in the composer. It is not a part of
/// [`OpenConversation`], as it waits where the text does while another
/// conversation or thread is open.
#[derive(Default)]
pub(super) struct Along {
    /// The message it replies to, by its event ID or its own.
    pub replying_to: Option<(String, ReplyPreview)>,
    /// Files to send.
    pub attached: Vec<Attached>,
    /// They are sent hidden, for their readers to ask for.
    pub hides_attached: Option<SpoilerDraft>,
    /// They are sent as one message, if there are several.
    pub joins_attached: bool,
    /// Members picked to mention.
    pub mentions: Vec<Member>,
}

impl Along {
    fn is_empty(&self) -> bool {
        self.replying_to.is_none() && self.attached.is_empty() && self.mentions.is_empty()
    }

    /// What the list of conversations says of what waits in one of them
    /// without a text.
    pub fn waits(&self) -> Option<String> {
        match self.attached.len() {
            0 => None,
            1 => Some("1 file".to_owned()),
            n => Some(format!("{n} files")),
        }
    }
}

/// What waits in the conversations and threads that are not open.
#[derive(Default)]
pub(super) struct SetAside(HashMap<DraftKey, Along>);

impl SetAside {
    pub fn get(&self, key: &DraftKey) -> Option<&Along> {
        self.0.get(key)
    }

    /// Puts away what goes along in the conversation or thread `from`, and
    /// takes out what waits in `to`.
    pub fn swap(&mut self, now: Along, from: Option<DraftKey>, to: Option<&DraftKey>) -> Along {
        if let Some(from) = from.filter(|_| !now.is_empty()) {
            self.0.insert(from, now);
        }
        to.and_then(|to| self.0.remove(to)).unwrap_or_default()
    }

    /// Forgets what waits in accounts that are gone.
    pub fn keep(&mut self, there: impl Fn(&AccountId) -> bool) {
        self.0.retain(|(account, ..), _| there(account));
    }
}

/// The text in the composer.
#[derive(Default)]
pub(super) struct Writing {
    /// The conversation or thread it belongs to.
    pub target: Option<DraftKey>,
    /// What goes along with it.
    pub along: Along,
    /// What waits elsewhere.
    pub set_aside: SetAside,
    /// What it was before the edit began, to bring back after.
    pub before_edit: Option<String>,
}

/// What the menu of a message shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum MenuPage {
    /// What can be done with it.
    #[default]
    Choices,
    /// Whether to delete it.
    Deletion,
    /// Who reacted to it.
    Reactions,
}

/// What a name being typed in the composer is of.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum LookupKind {
    /// "@name", in a group chat.
    Member,
    /// ":name".
    Emoji,
}

/// A name being typed in the composer that may mean several things.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Lookup {
    pub kind: LookupKind,
    /// Where it is, in bytes, with its "@" or ":".
    pub range: Range<usize>,
    /// The name so far.
    pub query: String,
}

/// State that belongs to the conversation being shown, and is forgotten as a
/// whole when another one opens. What a field is for does not matter there,
/// so nothing has to be reset by hand: anything about one conversation
/// belongs in here.
#[derive(Default)]
pub(super) struct OpenConversation {
    pub panel: Option<Panel>,
    /// The side panel was asked for, beside the conversation or instead of
    /// it on a phone; and which of its tabs shows then.
    pub show_details: bool,
    /// Draws the time of the person it is with again, while that shows.
    pub clock: Option<gpui::Task<()>>,
    pub tab: SideTab,
    /// The room's settings are open, and at which page.
    pub show_settings: bool,
    pub settings_page: Option<RoomPage>,
    /// The open menu, and the button it belongs to; for a message's, the
    /// point it was asked for at. The attach button's is where it is without
    /// the on-screen keyboard.
    pub menu: Option<(MenuKind, Bounds<Pixels>)>,
    /// What the emoji picker, if showing, picks for.
    pub emoji: Option<EmojiTarget>,

    /// The link in the composer's text whose preview is to go along.
    pub preview: Option<String>,
    /// The poll being written, in place of the composer.
    pub poll: Option<PollDraft>,
    /// The place being picked to share, there too.
    pub location: Option<LocationDraft>,
    /// The own message whose text the composer is editing.
    pub editing: Option<String>,
    /// The "@name" or ":name" being typed in the composer.
    pub lookup: Option<Lookup>,
    /// Which of those it may mean is chosen.
    pub suggestion_chosen: usize,
    /// Where the "@" or ":" is whose suggestions the user closed.
    pub suggestions_dismissed: Option<usize>,
    /// The Send button was pressed while the composer was typed in, which
    /// goes on after.
    pub sending_from_field: bool,
    /// Ends "typing" after a pause in keystrokes.
    pub typing_idle: Option<Task<()>>,

    /// The message gone to from the pinned messages or a search, marked
    /// until clicked.
    pub jumped: Option<String>,
    /// The message gone to that has not loaded yet: older messages load
    /// until it has.
    pub seeking: Option<Seeking>,
    /// The same of the first message that was unread.
    pub seeks_unread: bool,
    /// The calendar the user picks a day from.
    pub calendar: Option<(Entity<CalendarState>, Subscription)>,
    /// When the messages from a day on start, until they have loaded.
    pub show_from: Option<i64>,
    /// The messages whose hidden text the user asked to see.
    pub revealed: HashSet<String>,
    /// The summaries clicked an odd number of times, by message: what is
    /// under them shows, or no longer does if it did from the start.
    pub folded: HashMap<String, Rc<HashSet<usize>>>,
    /// The undecryptable message whose explanation shows.
    pub decryption_help: Option<String>,
    /// From where the person shown was seen is listed, to an administrator
    /// of their server.
    pub shows_seen: bool,
    /// Searches again once older messages have loaded.
    pub search_reload: bool,

    /// The message whose buttons show, by where the pointer is.
    pub pointed: Pointed,
    /// The message a finger pulls aside to answer.
    pub pulled: Option<Pulled>,

    pub menu_page: MenuPage,
    /// Asking whether to leave the group chat.
    pub confirm_leave: bool,
    /// Asking whose invitations to take no more of, besides the open one.
    pub refusing: bool,
    /// The reason that came with the invitation shows.
    pub shows_reason: bool,
    /// Asking whether to remove the chat's contact.
    pub confirm_remove: bool,
    /// The encryption panel asks to confirm turning encryption off.
    pub confirm_encryption_off: bool,

    /// The encryption panel lists every device.
    pub show_devices: bool,
    /// The pinned messages list in full.
    pub all_pinned: bool,
    /// The member whose actions show under their name.
    pub member: Option<String>,
    /// The rule chosen for who may join, while the space it goes by still
    /// has to be.
    pub restricting: Option<JoinRule>,
    /// What about the room or a member asks to be confirmed.
    pub confirm: Option<Confirm>,
}

impl OpenConversation {
    pub fn shows(&self, panel: Panel) -> bool {
        self.panel == Some(panel)
    }

    pub fn toggle_panel(&mut self, panel: Panel) {
        self.panel = (!self.shows(panel)).then_some(panel);
    }

    /// Closes the topmost thing the details show over themselves, if any.
    pub fn close_in_details(&mut self) -> bool {
        if self.confirm_remove {
            self.confirm_remove = false;
        } else if self.confirm.is_some() {
            self.confirm = None;
        } else if self.member.is_some() {
            self.member = None;
        } else {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_panel_shows_at_a_time() {
        let mut open = OpenConversation::default();
        open.toggle_panel(Panel::Notify);
        open.toggle_panel(Panel::Security);
        assert!(open.shows(Panel::Security) && !open.shows(Panel::Notify));
        open.toggle_panel(Panel::Security);
        assert_eq!(open.panel, None);
    }

    #[test]
    fn details_close_from_the_top() {
        let mut open = OpenConversation {
            member: Some("@ana:example.org".into()),
            confirm: Some(Confirm::Encrypt),
            ..Default::default()
        };
        assert!(open.close_in_details());
        assert!(open.confirm.is_none() && open.member.is_some());
        assert!(open.close_in_details());
        assert!(open.member.is_none());
        assert!(!open.close_in_details());
    }
}
