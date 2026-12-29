// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What a background run (see `wake.rs`) makes of what its accounts say: what
//! to show, when to start an account again and when to stop. Nothing here
//! needs Android, so its tests run anywhere.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use caelum_core::{
    AccountEvent, AccountId, BackendCommand, BackendEvent, CallCommand, CallEnd, CallEvent, CallId,
    Conversation, ConversationCommand, ConversationId, IncomingCall, Notification, RoomEvent,
    TimelineEvent, notification_tag,
};
use caelum_ui::NotificationAction;

/// How long accounts run after the latest push: time to restore the session,
/// catch up and fetch what the push named, waiting for its key if need be.
pub const LINGER: Duration = Duration::from_secs(30);
/// How long they run at least once a call rings, to hear that it is over.
const RINGS: Duration = Duration::from_secs(100);
/// When staying connected, how long after a Matrix account failed to start,
/// as without a network, it starts again: the first time, and at most.
const RETRY: (Duration, Duration) = (Duration::from_secs(15), Duration::from_secs(5 * 60));
/// How long one that stays connected sleeps with nothing to wait for.
const LONG: Duration = Duration::from_secs(24 * 60 * 60);

/// When a background run stops, which pushes put off: never, to stay
/// connected, if there is none.
#[derive(Clone)]
pub struct Deadline(Option<Arc<Mutex<Instant>>>);

impl Deadline {
    pub fn never() -> Self {
        Self(None)
    }

    pub fn at(when: Instant) -> Self {
        Self(Some(Arc::new(Mutex::new(when))))
    }

    /// Runs until `when` at least.
    pub fn at_least(&self, when: Instant) {
        self.change(|until| until.max(when));
    }

    /// Runs until `when` at most.
    fn at_most(&self, when: Instant) {
        self.change(|until| until.min(when));
    }

    fn change(&self, to: impl FnOnce(Instant) -> Instant) {
        if let Some(until) = &self.0 {
            let mut until = until.lock().unwrap_or_else(|e| e.into_inner());
            *until = to(*until);
        }
    }

    fn left(&self, now: Instant) -> Duration {
        self.0.as_ref().map_or(LONG, |until| {
            let until = until.lock().unwrap_or_else(|e| e.into_inner());
            until.saturating_duration_since(now)
        })
    }

    pub fn is_over(&self, now: Instant) -> bool {
        self.left(now).is_zero()
    }
}

/// Something for Android to do.
#[derive(Debug, PartialEq)]
pub enum Act {
    /// Show a notification under this tag.
    Show(String, Box<Notification>),
    /// Take away the one under this tag.
    Dismiss(String),
    /// Ring, or no longer.
    Ring(bool),
    /// Keep the key that signs an account's pushes for its next
    /// registration.
    PushKey(AccountId, Option<String>),
}

/// What a background run does next.
#[derive(Debug, PartialEq)]
pub enum Next {
    /// Stop: no push came for a while.
    Idle,
    /// Start an account again that failed to.
    Restart(AccountId),
    /// Hear what the accounts say, for so long.
    Hear(Duration),
}

/// What a background run knows of its accounts.
pub struct Watch {
    deadline: Deadline,
    /// The accounts that run for long though nothing woke them.
    lasting: HashSet<AccountId>,
    /// Accounts to start again, and how long they waited.
    due: HashMap<AccountId, Instant>,
    waits: HashMap<AccountId, Duration>,
    /// Those that share where the user is, unless all stay connected.
    sharing: HashSet<AccountId>,
    rooms: HashMap<AccountId, HashMap<ConversationId, Conversation>>,
}

impl Watch {
    /// Without a deadline, the `lasting` accounts stay connected; with one,
    /// they share where the user is.
    pub fn new(deadline: Deadline, lasting: HashSet<AccountId>) -> Self {
        Self {
            sharing: match deadline.0 {
                Some(_) => lasting.clone(),
                None => HashSet::new(),
            },
            deadline,
            lasting,
            due: HashMap::new(),
            waits: HashMap::new(),
            rooms: HashMap::new(),
        }
    }

    pub fn next(&mut self, now: Instant) -> Next {
        let left = self.deadline.left(now);
        if left.is_zero() {
            return Next::Idle;
        }
        let first = self.due.iter().min_by_key(|(_, at)| **at);
        let Some((id, at)) = first.map(|(id, at)| (id.clone(), *at)) else {
            return Next::Hear(left);
        };
        if at <= now {
            self.due.remove(&id);
            return Next::Restart(id);
        }
        Next::Hear(left.min(at - now))
    }

    /// An account said something about a call, which is for [`Ringing`] too.
    pub fn hear_call(&self, event: &CallEvent, now: Instant) {
        if let CallEvent::Incoming(_) = event {
            self.deadline.at_least(now + RINGS);
        }
    }

    /// An account said something about anything else.
    pub fn hear(&mut self, account: AccountId, event: BackendEvent, now: Instant) -> Vec<Act> {
        match event {
            BackendEvent::Notify(notification) => {
                return vec![show(&account, notification)];
            }
            BackendEvent::LoginFailed(e) => {
                log::warn!("in the background: {e}");
                if self.lasting.contains(&account) {
                    let last = self.waits.get(&account);
                    let wait = last.map_or(RETRY.0, |last| (*last * 2).min(RETRY.1));
                    self.waits.insert(account.clone(), wait);
                    self.due.insert(account, now + wait);
                }
            }
            // Until the user signs in again, in the app.
            BackendEvent::SessionEnded(_) => {
                log::warn!("in the background: the server ended the session");
            }
            BackendEvent::LoggedIn { .. } => {
                self.waits.remove(&account);
            }
            BackendEvent::Error(e) => log::warn!("in the background: {e}"),
            BackendEvent::Timeline(TimelineEvent::LiveShares(shares)) => {
                if !shares.is_empty() {
                    self.sharing.insert(account);
                } else if self.sharing.remove(&account) && self.sharing.is_empty() {
                    // Sooner than they were to, perhaps on another device. A
                    // call may still ring.
                    self.deadline.at_most(now + RINGS);
                }
            }
            BackendEvent::Account(AccountEvent::PushKey(key)) => {
                return vec![Act::PushKey(account, key)];
            }
            // Chats read elsewhere since: the sync brings the new unread
            // count, which Matrix servers push, too.
            BackendEvent::Room(RoomEvent::ConversationsReset(list)) => {
                let read = list.into_iter().flat_map(|room| self.read(&account, room));
                return read.collect();
            }
            BackendEvent::Room(RoomEvent::ConversationUpserted(room)) => {
                return self.read(&account, room);
            }
            _ => {}
        }
        Vec::new()
    }

    /// Takes away the notifications of what was read in `room` since the
    /// background run last heard of it. Only changes count: the first state
    /// of a room may be the one stored when Caelum last ran.
    fn read(&mut self, account: &AccountId, room: Conversation) -> Vec<Act> {
        let known = self.rooms.entry(account.clone()).or_default();
        let read = known
            .get(&room.id)
            .map(|old| caelum_core::read_between(old, &room))
            .unwrap_or_default();
        let read = read
            .iter()
            .map(|thread| Act::Dismiss(notification_tag(account, &room.id, thread.as_deref())))
            .collect();
        known.insert(room.id.clone(), room);
        read
    }
}

fn show(account: &AccountId, notification: Notification) -> Act {
    let thread = notification.thread.as_deref();
    let tag = notification_tag(account, &notification.conversation, thread);
    Act::Show(tag, Box::new(notification))
}

/// The calls that ring in the background run.
pub struct Ringing(Vec<(AccountId, IncomingCall)>);

impl Ringing {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Tells of someone who calls, or that they no longer do.
    pub fn hear(&mut self, account: AccountId, event: CallEvent) -> Vec<Act> {
        match event {
            CallEvent::Incoming(call) => {
                let told = show(&account, call.notification(None));
                self.0.push((account, call));
                vec![Act::Ring(true), told]
            }
            CallEvent::Ended { call, reason } => {
                let Some((account, call, mut acts)) = self.stop(&call) else {
                    return Vec::new();
                };
                if reason == CallEnd::Missed {
                    acts.push(show(&account, call.missed(None)));
                }
                acts
            }
            // The rest is for those in a call.
            _ => Vec::new(),
        }
    }

    /// Stops ringing for a call that the user answered.
    pub fn answered(&mut self, call: &CallId) -> Vec<Act> {
        self.stop(call).map(|(.., acts)| acts).unwrap_or_default()
    }

    /// Stops ringing for all of them.
    pub fn stop_all(&mut self) -> Vec<Act> {
        let calls: Vec<CallId> = self.0.iter().map(|(_, c)| c.call.clone()).collect();
        calls.iter().flat_map(|call| self.answered(call)).collect()
    }

    fn stop(&mut self, id: &CallId) -> Option<(AccountId, IncomingCall, Vec<Act>)> {
        let at = self.0.iter().position(|(_, call)| call.call == *id)?;
        let (account, call) = self.0.remove(at);
        let thread = caelum_core::call_thread(id);
        let tag = notification_tag(&account, &call.conversation, Some(&thread));
        let acts = vec![Act::Dismiss(tag), Act::Ring(!self.0.is_empty())];
        Some((account, call, acts))
    }
}

/// What the account whose notification is under `tag` has to do for the
/// button that the user pressed on it. The app itself opens for the others.
pub fn command(tag: &str, action: &NotificationAction) -> Option<(AccountId, BackendCommand)> {
    let Some((account, conversation, thread)) = caelum_core::parse_notification_tag(tag) else {
        log::warn!("answered a notification with an unknown tag");
        return None;
    };
    let command = match action {
        NotificationAction::MarkRead => {
            BackendCommand::Conversation(ConversationCommand::MarkNotificationRead {
                conversation,
                thread,
            })
        }
        NotificationAction::Reply(body) if !body.trim().is_empty() => {
            BackendCommand::Conversation(ConversationCommand::ReplyToNotification {
                conversation,
                thread,
                body: body.trim().to_owned(),
            })
        }
        NotificationAction::Decline => {
            let call = caelum_core::called(thread.as_deref()?)?;
            BackendCommand::Call(CallCommand::Decline(call))
        }
        _ => return None,
    };
    Some((account, command))
}

#[cfg(test)]
mod tests {
    use caelum_core::{ConversationKind, LiveShare};

    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn id(id: &str) -> AccountId {
        AccountId(id.into())
    }

    fn all(ids: &[&str]) -> HashSet<AccountId> {
        ids.iter().map(|of| id(of)).collect()
    }

    fn failed() -> BackendEvent {
        BackendEvent::LoginFailed("no network".into())
    }

    fn call(of: &str) -> IncomingCall {
        IncomingCall {
            call: CallId(of.into()),
            conversation: ConversationId("!garden:example.org".into()),
            from: "Alice".into(),
            video: false,
            group: false,
            replaces: None,
        }
    }

    #[test]
    fn it_stops_some_time_after_the_last_push() {
        let now = Instant::now();
        let deadline = Deadline::at(now + LINGER);
        let mut watch = Watch::new(deadline.clone(), HashSet::new());
        assert_eq!(watch.next(now), Next::Hear(LINGER));
        // Another push, 20 seconds on.
        let later = now + 20 * SECOND;
        deadline.at_least(later + LINGER);
        assert_eq!(watch.next(now + LINGER), Next::Hear(20 * SECOND));
        assert_eq!(watch.next(later + LINGER), Next::Idle);
        assert!(deadline.is_over(later + LINGER));
    }

    #[test]
    fn a_call_keeps_it_going() {
        let now = Instant::now();
        let mut watch = Watch::new(Deadline::at(now + LINGER), HashSet::new());
        watch.hear_call(&CallEvent::Ringing(CallId("1".into())), now);
        assert_eq!(watch.next(now), Next::Hear(LINGER));
        watch.hear_call(&CallEvent::Incoming(call("1")), now);
        assert_eq!(watch.next(now), Next::Hear(RINGS));
    }

    #[test]
    fn without_a_deadline_it_never_stops() {
        let now = Instant::now();
        let deadline = Deadline::never();
        deadline.at_least(now);
        deadline.at_most(now);
        let mut watch = Watch::new(deadline, all(&["a"]));
        let much_later = now + 30 * LONG;
        assert_eq!(watch.next(much_later), Next::Hear(LONG));
    }

    #[test]
    fn accounts_that_last_start_again_later_each_time() {
        let mut now = Instant::now();
        let mut watch = Watch::new(Deadline::never(), all(&["a"]));
        for wait in [15, 30, 60, 120, 240, 300, 300] {
            watch.hear(id("a"), failed(), now);
            assert_eq!(watch.next(now), Next::Hear(wait * SECOND));
            now += wait * SECOND;
            assert_eq!(watch.next(now), Next::Restart(id("a")));
            // Once.
            assert_eq!(watch.next(now), Next::Hear(LONG));
        }
        let user_id = "@a:example.org".into();
        watch.hear(id("a"), BackendEvent::LoggedIn { user_id }, now);
        watch.hear(id("a"), failed(), now);
        assert_eq!(watch.next(now), Next::Hear(RETRY.0));
    }

    #[test]
    fn the_account_that_waited_longest_is_first() {
        let now = Instant::now();
        let mut watch = Watch::new(Deadline::never(), all(&["a", "b"]));
        watch.hear(id("a"), failed(), now);
        watch.hear(id("b"), failed(), now + SECOND);
        let later = now + 60 * SECOND;
        assert_eq!(watch.next(later), Next::Restart(id("a")));
        assert_eq!(watch.next(later), Next::Restart(id("b")));
    }

    #[test]
    fn an_account_woken_by_a_push_does_not_start_again() {
        let now = Instant::now();
        let mut watch = Watch::new(Deadline::at(now + LINGER), HashSet::new());
        watch.hear(id("a"), failed(), now);
        assert_eq!(watch.next(now), Next::Hear(LINGER));
    }

    #[test]
    fn it_stops_soon_after_the_last_live_location_ended() {
        let now = Instant::now();
        let hour = 3600 * SECOND;
        let mut watch = Watch::new(Deadline::at(now + hour), all(&["a", "b"]));
        let shares = |shares| BackendEvent::Timeline(TimelineEvent::LiveShares(shares));
        let one = LiveShare {
            conversation: ConversationId("!garden:example.org".into()),
            until_ms: None,
        };
        watch.hear(id("a"), shares(vec![one]), now);
        watch.hear(id("a"), shares(vec![]), now);
        assert_eq!(watch.next(now), Next::Hear(hour), "b goes on");
        watch.hear(id("b"), shares(vec![]), now);
        assert_eq!(watch.next(now), Next::Hear(RINGS));
        // Saying so again does not put off the end, nor bring it closer.
        watch.hear(id("b"), shares(vec![]), now + 50 * SECOND);
        assert_eq!(watch.next(now), Next::Hear(RINGS));
    }

    #[test]
    fn what_is_read_elsewhere_loses_its_notification() {
        let now = Instant::now();
        let mut watch = Watch::new(Deadline::never(), HashSet::new());
        let room = |unread, threads: &[&str]| Conversation {
            unread,
            thread_unread: threads.iter().map(|root| (root.to_string(), 1)).collect(),
            ..Conversation::new("!garden", "Garden", ConversationKind::Group)
        };
        let list = |room| BackendEvent::Room(RoomEvent::ConversationsReset(vec![room]));
        let changed = |room| BackendEvent::Room(RoomEvent::ConversationUpserted(room));
        // What was stored may be old.
        assert_eq!(watch.hear(id("a"), list(room(0, &[])), now), []);
        assert_eq!(watch.hear(id("a"), changed(room(3, &["$root"])), now), []);
        // Another account in the same room.
        assert_eq!(watch.hear(id("b"), changed(room(0, &[])), now), []);
        assert_eq!(
            watch.hear(id("a"), changed(room(2, &[])), now),
            [Act::Dismiss("a\n!garden\n$root".into())]
        );
        assert_eq!(
            watch.hear(id("a"), list(room(0, &[])), now),
            [Act::Dismiss("a\n!garden".into())]
        );
    }

    #[test]
    fn notifications_and_push_keys_are_handed_on() {
        let now = Instant::now();
        let mut watch = Watch::new(Deadline::never(), HashSet::new());
        let garden = ConversationId("!garden".into());
        let mut told = Notification::new(garden, "Garden", None, "Hello", false);
        told.thread = Some("$root".into());
        assert_eq!(
            watch.hear(id("a"), BackendEvent::Notify(told.clone()), now),
            [Act::Show("a\n!garden\n$root".into(), Box::new(told))]
        );
        let key = BackendEvent::Account(AccountEvent::PushKey(Some("key".into())));
        assert_eq!(
            watch.hear(id("a"), key, now),
            [Act::PushKey(id("a"), Some("key".into()))]
        );
    }

    #[test]
    fn it_rings_until_the_last_call_ended() {
        let mut ringing = Ringing::new();
        let tag = |call| format!("a\n!garden:example.org\ncall/{call}");
        for of in ["1", "2"] {
            let acts = ringing.hear(id("a"), CallEvent::Incoming(call(of)));
            let [Act::Ring(true), Act::Show(under, told)] = acts.as_slice() else {
                panic!("{acts:?}");
            };
            assert_eq!(*under, tag(of));
            assert!(told.call);
        }
        // The user declined, and the account says so too.
        let declined = CallId("1".into());
        assert_eq!(
            ringing.answered(&declined),
            [Act::Dismiss(tag("1")), Act::Ring(true)]
        );
        assert_eq!(ringing.answered(&declined), []);
        let ended = |call: &str, reason| CallEvent::Ended {
            call: CallId(call.into()),
            reason,
        };
        assert_eq!(ringing.hear(id("a"), ended("1", CallEnd::Missed)), []);
        // Nobody took the other.
        let acts = ringing.hear(id("a"), ended("2", CallEnd::Missed));
        let [dismissed, quiet, Act::Show(under, told)] = acts.as_slice() else {
            panic!("{acts:?}");
        };
        assert_eq!(*dismissed, Act::Dismiss(tag("2")));
        assert_eq!(*quiet, Act::Ring(false));
        assert_eq!(under, "a\n!garden:example.org");
        assert!(!told.call);
    }

    #[test]
    fn the_app_takes_all_calls_over() {
        let mut ringing = Ringing::new();
        assert_eq!(ringing.stop_all(), []);
        ringing.hear(id("a"), CallEvent::Incoming(call("1")));
        ringing.hear(id("b"), CallEvent::Incoming(call("2")));
        let acts = ringing.stop_all();
        assert_eq!(acts.len(), 4);
        assert_eq!(acts.last(), Some(&Act::Ring(false)));
        assert_eq!(ringing.stop_all(), []);
    }

    #[test]
    fn the_buttons_of_a_notification_become_commands() {
        use ConversationCommand::{MarkNotificationRead, ReplyToNotification};
        use NotificationAction::{Answer, Decline, MarkRead, Open, Reply};

        let does = |tag: &str, action| command(tag, &action);
        let Some((account, BackendCommand::Conversation(MarkNotificationRead { thread, .. }))) =
            does("a\n!garden\n$root", MarkRead)
        else {
            panic!("it is not marked as read");
        };
        assert_eq!((account, thread), (id("a"), Some("$root".into())));
        let Some((_, BackendCommand::Conversation(ReplyToNotification { thread, body, .. }))) =
            does("a\n!garden", Reply(" See you\n".into()))
        else {
            panic!("it is not answered");
        };
        assert_eq!((thread, body.as_str()), (None, "See you"));
        assert!(does("a\n!garden", Reply("  ".into())).is_none());
        let declined = does("a\n!garden\ncall/1", Decline);
        assert!(matches!(
            declined,
            Some((_, BackendCommand::Call(CallCommand::Decline(call)))) if call.0 == "1"
        ));
        assert!(does("a\n!garden\n$root", Decline).is_none(), "no call");
        // The app opens for these.
        assert!(does("a\n!garden", Open).is_none());
        assert!(does("a\n!garden\ncall/1", Answer).is_none());
        assert!(does("a", MarkRead).is_none(), "no tag of ours");
    }
}
