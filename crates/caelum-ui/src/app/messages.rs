// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The messages of the timeline being shown, and the list they scroll in.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use caelum_core::{Message, MessageKind};
use gpui::{FollowMode, ListOffset, ListState, px};
use web_time::Instant;

use crate::state::Place;

/// How often in a row to ask for older messages that fill the list, when none
/// came.
const TRIES_TO_FILL: u8 = 3;

/// What the list shows, kept beside its scroll position so that a change
/// only touches the rows it is about.
pub(super) struct MessageList {
    pub list: ListState,
    /// The conversation or thread they are of.
    place: Option<Place>,
    /// The messages the list currently shows, to compute splices. A run of
    /// changes to the room is one of them (see `changes`).
    pub shown: Vec<Message>,
    /// Changes in runs that the user opened.
    open_changes: HashSet<String>,
    /// The first message that was unread when the conversation opened,
    /// which a "New messages" line stands above: its event ID, or its own.
    unread_marker: Option<String>,
    /// That of the conversation, while a thread of it shows.
    outer_marker: Option<String>,
    /// Where to look for it, until it has loaded.
    unread_pending: Option<Unread>,
    /// How many messages were unread as the conversation opened, until the
    /// user went to the first of them or said they need not.
    unread_count: Option<u64>,
    /// That of the conversation, while a thread of it shows.
    outer_count: Option<u64>,
    /// Where the "New messages" line is, as drawing it finds out.
    pub unread_sight: Rc<UnreadSight>,
    /// The user scrolled up from the newest messages.
    pub away_from_end: bool,
    /// Messages from others that arrived while scrolled up.
    pub missed: usize,
    /// These are the messages from a day on: newer ones that load are no
    /// news, and the list does not go along to them.
    pub past: bool,
    /// Messages that arrived while the conversation was open, and when.
    pub arrived: HashMap<String, Instant>,
    /// How many messages there were when older ones were last asked for to
    /// fill the list, and how often they were with that many.
    filling: (usize, u8),
}

/// Whether the user has the "New messages" line in sight.
#[derive(Default)]
pub(super) struct UnreadSight {
    /// It was drawn in the part of the list that shows.
    pub seen: Cell<bool>,
    /// The list was drawn since the line has its place, so it would have
    /// been seen if it showed.
    pub looked: Cell<bool>,
}

/// What is known of how far the user had read a conversation as it opened.
struct Unread {
    /// How many messages were unread.
    count: u64,
    /// The last event the user read, on any device.
    read: Option<String>,
    /// The backend has yet to say what the user read, and to send the
    /// messages: those there are may be from before it closed.
    waits: bool,
    /// The first unread message is older than those loaded.
    above: bool,
}

impl Unread {
    /// The first unread message, once it is among `messages`.
    fn first<'a>(&self, messages: &'a [Message]) -> Option<&'a Message> {
        if self.waits {
            return None;
        }
        let read = self.read.as_deref();
        let read = read.and_then(|id| messages.iter().rposition(|m| is(m, id)));
        if let Some(read) = read {
            return first_unread(&messages[read + 1..], u64::MAX);
        }
        first_unread(messages, self.count).filter(|_| self.reaches(messages))
    }

    /// Whether `messages` go back to the first unread one. If none of them
    /// is it, the user read them all: they answered since, say.
    fn reaches(&self, messages: &[Message]) -> bool {
        let read = self.read.as_deref();
        let news = |m: &&Message| !m.own && m.kind != MessageKind::Change;
        messages
            .iter()
            .any(|m| m.own || read.is_some_and(|id| is(m, id)))
            || messages.iter().filter(news).count() as u64 >= self.count
    }
}

/// Whether `id` is the message's event ID or its own.
fn is(message: &Message, id: &str) -> bool {
    message.id == id || message.event_id.as_deref() == Some(id)
}

impl MessageList {
    pub fn new(list: ListState) -> Self {
        Self {
            list,
            place: None,
            shown: Vec::new(),
            open_changes: HashSet::new(),
            unread_marker: None,
            outer_marker: None,
            unread_pending: None,
            unread_count: None,
            outer_count: None,
            unread_sight: Default::default(),
            away_from_end: false,
            missed: 0,
            past: false,
            arrived: HashMap::new(),
            filling: (0, 0),
        }
    }

    /// Empties the list, for another timeline to fill.
    pub fn clear(&mut self) {
        self.shown.clear();
        self.open_changes.clear();
        self.unread_pending = None;
        self.filling = (0, 0);
        self.list.reset(0);
    }

    /// Whether the messages are those of this conversation or thread.
    pub fn is_of(&self, place: &Place) -> bool {
        self.place.as_ref() == Some(place)
    }

    /// Forgets which conversation the messages were of, as it closed.
    pub fn leave(&mut self) {
        self.place = None;
    }

    /// Empties the list for a conversation or thread with this many unread
    /// messages. If `told`, the backend says by [`Self::read_up_to`] what was
    /// read. A conversation that the user comes back to from a thread keeps
    /// its "New messages" line.
    pub fn open(&mut self, place: Place, unread: u64, told: bool) {
        self.clear();
        self.away_from_end = false;
        self.missed = 0;
        let into_thread = place.2.is_some();
        let from = self.place.replace(place.clone());
        let from = from.filter(|from| (&from.0, &from.1) == (&place.0, &place.1));
        let count = self.unread_count.take();
        self.unread_sight.looked.set(false);
        match from {
            Some((.., Some(_))) if !into_thread => {
                self.unread_marker = self.outer_marker.take();
                self.unread_count = self.outer_count.take();
                return;
            }
            // From one thread to another.
            Some((.., Some(_))) => {}
            Some((.., None)) if into_thread => {
                self.outer_marker = self.unread_marker.take();
                self.outer_count = count.filter(|_| !self.unread_sight.seen.get());
            }
            // It never closed.
            Some((.., None)) => {
                self.unread_count = count;
                return;
            }
            None => {
                self.outer_marker = None;
                self.outer_count = None;
            }
        }
        self.unread_marker = None;
        self.unread_count = (unread > 0).then_some(unread);
        self.unread_sight.seen.set(false);
        self.unread_pending = Some(Unread {
            count: unread,
            read: None,
            waits: told,
            above: false,
        });
    }

    /// Whether the messages are those from a day on.
    pub fn set_past(&mut self, past: bool) {
        if self.past != past {
            self.past = past;
            self.list.set_follow_mode(match past {
                true => FollowMode::Normal,
                false => FollowMode::Tail,
            });
        }
    }

    /// The conversation or thread that just opened was read up to this event,
    /// on any of the user's devices. Its messages follow.
    pub fn read_up_to(&mut self, place: &Place, event_id: Option<String>) {
        let here = self.is_of(place);
        let pending = self.unread_pending.as_mut().filter(|_| here);
        if let Some(unread) = pending.filter(|unread| unread.waits) {
            unread.read = event_id;
            unread.waits = false;
        }
    }

    /// Whether the "New messages" line stands above this message.
    pub fn starts_unread(&self, message: &Message) -> bool {
        let marker = self.unread_marker.as_deref();
        marker.is_some_and(|marker| is(message, marker))
    }

    /// The row under the "New messages" line, once it has loaded.
    pub fn unread_row(&self) -> Option<usize> {
        let marker = self.unread_marker.as_deref()?;
        self.shown.iter().position(|m| is(m, marker))
    }

    /// Whether there is a first unread message, loaded or not.
    pub fn has_unread(&self) -> bool {
        self.unread_marker.is_some() || self.unread_pending.as_ref().is_some_and(|u| u.above)
    }

    /// Whether to look for the "New messages" line as the list is drawn: the
    /// messages are there, and the user has not had it in sight.
    pub fn looks_for_unread(&self) -> bool {
        self.unread_count.is_some()
            && self.has_unread()
            && !self.past
            && !self.shown.is_empty()
            && !self.unread_sight.seen.get()
    }

    /// How many messages were unread, while the first of them is out of
    /// sight above.
    pub fn unread_above(&self) -> Option<u64> {
        let looked = self.unread_sight.looked.get();
        self.unread_count
            .filter(|_| looked && self.looks_for_unread())
    }

    /// The user need not be taken to the unread messages any more.
    pub fn forget_unread(&mut self) {
        self.unread_count = None;
    }

    /// Scrolls so that this row is the first in sight.
    pub fn show_from(&mut self, row: usize) {
        self.forget_unread();
        self.list.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        });
    }

    /// Whether the newest message is out of sight, below. Scrolling tells as
    /// much, but only where the user scrolls.
    pub fn ends_below(&self) -> bool {
        let last = self.shown.len().checked_sub(1);
        !self.list.is_following_tail()
            && last.is_some_and(|last| self.list.item_is_below_viewport(last) == Some(true))
    }

    /// Whether the messages leave room in the list, as it was last drawn:
    /// then there is nothing to scroll.
    pub fn leaves_room(&self) -> bool {
        self.list.max_offset_for_scrollbar().y <= px(0.)
    }

    /// Whether to ask for older messages to fill the list, with `loaded` of
    /// them there. Gives up once that brought none a few times.
    pub fn tries_to_fill(&mut self, loaded: usize) -> bool {
        if self.filling.0 != loaded {
            self.filling = (loaded, 0);
        }
        let tries = &mut self.filling.1;
        *tries = tries.saturating_add(1);
        *tries <= TRIES_TO_FILL
    }

    /// The shown message with this id.
    pub fn find(&self, id: &str) -> Option<&Message> {
        self.shown.iter().find(|m| m.id == id)
    }

    /// Brings the list in line with `messages` by splicing only the range
    /// that changed, so the scroll position survives history loads.
    pub fn sync(&mut self, messages: Vec<Message>, now: Instant) {
        let first = self
            .unread_pending
            .as_ref()
            .and_then(|u| u.first(&messages));
        let marker = first.map(|m| m.event_id.as_ref().unwrap_or(&m.id).clone());
        if let Some(unread) = &mut self.unread_pending {
            unread.above = !unread.waits && !unread.reaches(&messages);
        }
        let messages = super::changes::fold(messages, &self.open_changes);
        let (start, end_old, end_new) = changed_range(&self.shown, &messages);
        let added = !self.shown.is_empty() && start == self.shown.len() && end_old == start;
        let at_end = self.list.logical_scroll_top().item_ix >= self.shown.len();
        if self.past && added && at_end {
            // A list at its end stays there: what the user reads would jump
            // out of sight. This names the message at the top instead.
            self.list
                .scroll_by(-self.list.viewport_bounds().size.height);
        }
        if start != end_old || start != end_new {
            self.list.splice(start..end_old, end_new - start);
        }
        // Messages added at the end of the open conversation arrive with a
        // little motion; a first load or older history just appears.
        self.arrived
            .retain(|_, at| now.saturating_duration_since(*at) < crate::motion::ARRIVE);
        if added && !self.past {
            let added = &messages[start..end_new];
            self.arrived
                .extend(added.iter().map(|m| (m.id.clone(), now)));
            if self.away_from_end {
                let news = |m: &&Message| !m.own && m.kind != MessageKind::Change;
                self.missed += added.iter().filter(news).count();
            }
        }
        self.shown = messages;
        if let Some(marker) = marker {
            self.unread_pending = None;
            // The line takes room in a row that may be there already.
            self.remeasure(|m| is(m, &marker));
            self.unread_marker = Some(marker);
            self.unread_sight.looked.set(false);
        }
    }

    /// Shows the changes of a run one by one, or folds them again. Takes
    /// effect at the next [`Self::sync`].
    pub fn toggle_changes(&mut self, changes: Vec<String>) {
        if changes.iter().any(|id| self.open_changes.contains(id)) {
            for id in &changes {
                self.open_changes.remove(id);
            }
        } else {
            self.open_changes.extend(changes);
        }
    }

    /// Scrolls to the newest message and follows new ones again.
    pub fn jump_to_end(&mut self) {
        self.list.scroll_to_end();
        self.list.set_follow_mode(FollowMode::Tail);
        self.away_from_end = false;
        self.missed = 0;
    }

    /// Measures again the rows of the messages that `changed`, whose height
    /// may be another now. Returns whether there were any.
    pub fn remeasure(&mut self, changed: impl Fn(&Message) -> bool) -> bool {
        let mut any = false;
        for (ix, _) in self.shown.iter().enumerate().filter(|(_, m)| changed(m)) {
            self.list.splice(ix..ix + 1, 1);
            any = true;
        }
        any
    }
}

/// The first of the newest `unread` messages, among which changes to the
/// room do not count. Something the user sent is a sign that they saw what
/// came before it.
fn first_unread(messages: &[Message], unread: u64) -> Option<&Message> {
    messages
        .iter()
        .rev()
        .take_while(|m| !m.own)
        .filter(|m| m.kind != MessageKind::Change)
        .take(unread.try_into().unwrap_or(usize::MAX))
        .last()
}

/// The range that differs between two message lists: returns
/// `(start, old_end, new_end)` where `old[start..old_end]` was replaced by
/// `new[start..new_end]`.
fn changed_range(old: &[Message], new: &[Message]) -> (usize, usize, usize) {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let max_suffix = old.len().min(new.len()) - prefix;
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();
    (prefix, old.len() - suffix, new.len() - suffix)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str) -> Message {
        Message::text(id, "s", id, 0)
    }

    #[test]
    fn unread_starts_after_the_users_own() {
        let mut own = m("own");
        own.own = true;
        let messages = [m("a"), own, m("b"), m("c")];
        let first = |unread| first_unread(&messages, unread).map(|m| m.id.as_str());
        assert_eq!(first(1), Some("c"));
        assert_eq!(first(2), Some("b"));
        assert_eq!(first(9), Some("b"));
        assert!(first_unread(&messages[..2], 1).is_none());
    }

    #[test]
    fn unread_starts_after_what_was_read_on_any_device() {
        let sent = |id: &str| {
            let mut message = m(id);
            message.event_id = Some(format!("${id}"));
            message
        };
        let messages = [sent("a"), sent("b"), sent("c"), sent("d")];
        let first = |count, read: Option<&str>, messages: &[Message]| {
            let read = read.map(str::to_owned);
            let unread = Unread {
                count,
                read,
                waits: false,
                above: false,
            };
            unread.first(messages).map(|m| m.id.clone())
        };
        // What was read decides, whatever the count.
        assert_eq!(first(1, Some("$b"), &messages).as_deref(), Some("c"));
        assert_eq!(first(0, Some("$b"), &messages).as_deref(), Some("c"));
        assert_eq!(first(3, Some("$d"), &messages), None);
        // It may not have loaded, nor all that is unread.
        assert_eq!(first(2, Some("$x"), &messages).as_deref(), Some("c"));
        assert_eq!(first(9, Some("$x"), &messages), None);
        assert_eq!(first(0, None, &messages), None);
        // Something of the user's own shows that they were there.
        let mut own = sent("own");
        own.own = true;
        let answered = [sent("a"), own, sent("b")];
        assert_eq!(first(9, None, &answered).as_deref(), Some("b"));
    }

    #[test]
    fn the_unread_line_waits_for_the_messages_as_they_are_now() {
        let list = ListState::new(0, gpui::ListAlignment::Bottom, gpui::px(100.));
        let mut messages = MessageList::new(list);
        let sent = |n: usize, id: &str| {
            let mut message = m(&format!("{n}:{id}"));
            message.event_id = Some(format!("${id}"));
            message
        };
        let place = |thread: Option<&str>| -> Place {
            let account = caelum_core::AccountId("a".into());
            let conversation = caelum_core::ConversationId("!a:example.org".into());
            (account, conversation, thread.map(str::to_owned))
        };
        messages.open(place(None), 1, true);
        // Left from when the conversation was open before.
        messages.sync(vec![sent(1, "a"), sent(1, "b")], Instant::now());
        assert!(messages.unread_marker.is_none());
        messages.read_up_to(&place(Some("$a")), Some("$a".into()));
        assert!(messages.unread_pending.as_ref().unwrap().waits);
        messages.read_up_to(&place(None), Some("$b".into()));
        let news = vec![sent(2, "a"), sent(2, "b"), sent(2, "c")];
        messages.sync(news.clone(), Instant::now());
        assert!(messages.starts_unread(&news[2]));
        assert!(!messages.starts_unread(&news[1]));
        // Where it stands does not change while the conversation is open.
        messages.read_up_to(&place(None), Some("$c".into()));
        messages.sync(news.clone(), Instant::now());
        assert!(messages.starts_unread(&news[2]));

        // A thread has a line of its own, and the room keeps its.
        messages.open(place(Some("$a")), 1, true);
        messages.read_up_to(&place(Some("$a")), Some("$r1".into()));
        let replies = vec![sent(3, "a"), sent(3, "r1"), sent(3, "r2")];
        messages.sync(replies.clone(), Instant::now());
        assert!(messages.starts_unread(&replies[2]));
        messages.open(place(Some("$b")), 0, true);
        assert!(messages.unread_marker.is_none());
        messages.open(place(None), 0, true);
        messages.sync(news.clone(), Instant::now());
        assert!(messages.starts_unread(&news[2]));
        assert!(!messages.starts_unread(&news[1]));
    }

    #[test]
    fn changed_range_finds_prepend_append_and_edit() {
        let old = vec![m("a"), m("b")];
        assert_eq!(changed_range(&old, &[m("x"), m("a"), m("b")]), (0, 0, 1));
        assert_eq!(changed_range(&old, &[m("a"), m("b"), m("c")]), (2, 2, 3));
        let mut edited = m("b");
        edited.body = "changed".into();
        assert_eq!(changed_range(&old, &[m("a"), edited]), (1, 2, 2));
        assert_eq!(changed_range(&old, &old), (2, 2, 2));
        assert_eq!(changed_range(&[], &[m("a")]), (0, 0, 1));
        assert_eq!(changed_range(&[m("a"), m("a")], &[m("a")]), (1, 2, 1));
    }
}
