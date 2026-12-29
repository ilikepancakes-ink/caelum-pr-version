// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Notifications from the account's push rules: the SDK evaluates them on
//! every synced event (decrypted where it can), so what notifies follows the
//! user's settings in any client. Each room's level is its push rule mode.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use anyhow::Context as _;
use caelum_core::{
    Alert, ConversationId, EventSink, Notification, NotificationQueue, NotifyAbout, NotifyDefaults,
    NotifyLevel, NotifyRule,
};
use matrix_sdk::deserialized_responses::RawAnySyncOrStrippedTimelineEvent;
use matrix_sdk::notification_settings::{
    IsEncrypted, IsOneToOne, NotificationSettings, RoomNotificationMode,
};
use matrix_sdk::ruma::api::client::push::{
    delete_pushrule, set_pushrule, set_pushrule_actions, set_pushrule_enabled,
};
use matrix_sdk::ruma::events::room::member::MembershipState;
use matrix_sdk::ruma::events::room::message::Relation;
use matrix_sdk::ruma::events::{
    AnyStrippedStateEvent, AnySyncMessageLikeEvent, AnySyncTimelineEvent,
};
use matrix_sdk::ruma::push::{
    Action, ConditionalPushRule, HighlightTweakValue, NewPushRule, NewSimplePushRule,
    PredefinedOverrideRuleId, PushCondition, RuleKind, Ruleset, SoundTweakValue, Tweak,
};
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::ruma::{OwnedEventId, OwnedRoomId, OwnedUserId, RoomId, UserId};
use matrix_sdk::{Client, Room, RoomState};
use tokio::sync::watch;

use crate::error::SdkResult as _;
use crate::strangers::Allowed;
use crate::{convert, media, missed};

/// Events older than this before the session started notify no one: they
/// were sent while the app was closed, and their rooms show them as unread.
const CATCH_UP_GRACE_MS: i64 = 60_000;

/// The level a room's push rule mode stands for; no mode of its own is the
/// default.
pub fn level(mode: Option<RoomNotificationMode>) -> NotifyLevel {
    match mode {
        None => NotifyLevel::Default,
        Some(RoomNotificationMode::AllMessages) => NotifyLevel::All,
        Some(RoomNotificationMode::MentionsAndKeywordsOnly) => NotifyLevel::Mentions,
        Some(RoomNotificationMode::Mute) => NotifyLevel::Off,
    }
}

/// The push rule mode for a level; `None` removes the room's own rules.
pub fn mode(level: NotifyLevel) -> Option<RoomNotificationMode> {
    match level {
        NotifyLevel::Default => None,
        NotifyLevel::All => Some(RoomNotificationMode::AllMessages),
        NotifyLevel::Mentions => Some(RoomNotificationMode::MentionsAndKeywordsOnly),
        NotifyLevel::Off => Some(RoomNotificationMode::Mute),
    }
}

/// The level of each room, from the push rules.
pub async fn levels(
    settings: &NotificationSettings,
    rooms: &[OwnedRoomId],
) -> HashMap<OwnedRoomId, NotifyLevel> {
    let mut levels = HashMap::new();
    for room in rooms {
        let mode = settings.get_user_defined_room_notification_mode(room).await;
        levels.insert(room.clone(), level(mode));
    }
    levels
}

/// Sets a room's level in the push rules.
pub async fn set_level(
    settings: &NotificationSettings,
    room: &RoomId,
    level: NotifyLevel,
) -> anyhow::Result<()> {
    match mode(level) {
        Some(mode) => settings.set_room_notification_mode(room, mode).await?,
        None => settings.delete_user_defined_room_rules(room).await?,
    }
    Ok(())
}

/// What notifies in rooms without a level of their own, and the keywords.
pub async fn defaults(settings: &NotificationSettings, own: &UserId) -> NotifyDefaults {
    let mut levels = [None; 2];
    for (level, one_to_one) in levels.iter_mut().zip([IsOneToOne::Yes, IsOneToOne::No]) {
        let [plain, encrypted] = [IsEncrypted::No, IsEncrypted::Yes]
            .map(|encrypted| settings.get_default_room_notification_mode(encrypted, one_to_one));
        let (plain, encrypted) = (plain.await, encrypted.await);
        // The rules a room falls back to either notify or do not: a mention
        // has rules of its own.
        *level = (plain == encrypted).then_some(match plain {
            RoomNotificationMode::AllMessages => NotifyLevel::All,
            _ => NotifyLevel::Mentions,
        });
    }
    let mut keywords: Vec<String> = settings.enabled_keywords().await.into_iter().collect();
    keywords.sort_by_key(|k| k.to_lowercase());
    let ruleset = settings.ruleset().await;
    NotifyDefaults {
        direct: levels[0],
        groups: levels[1],
        keywords,
        all_off: settings
            .is_push_rule_enabled(RuleKind::Override, PredefinedOverrideRuleId::Master)
            .await
            .unwrap_or(false),
        alerts: alerts(&ruleset, own),
        people: people(&ruleset),
        others: others(&ruleset),
    }
}

/// The people whose messages have a rule of their own.
fn people(ruleset: &Ruleset) -> Vec<(String, NotifyLevel)> {
    let mut people: Vec<_> = ruleset
        .sender
        .iter()
        .filter(|rule| rule.enabled)
        .map(|rule| {
            let level = match rule.actions.iter().any(Action::should_notify) {
                true => NotifyLevel::All,
                false => NotifyLevel::Mentions,
            };
            (rule.rule_id.to_string(), level)
        })
        .collect();
    people.sort_by(|(a, _), (b, _)| a.cmp(b));
    people
}

/// The rules that are neither the server's nor made here. Those about a room
/// are its level.
fn others(ruleset: &Ruleset) -> Vec<NotifyRule> {
    let of_room = |rule: &ConditionalPushRule| {
        RoomId::parse(&rule.rule_id).is_ok()
            || rule
                .conditions
                .iter()
                .any(|c| matches!(c, PushCondition::EventMatch(c) if c.key == "room_id"))
    };
    let over = ruleset.override_.iter().map(|r| (RuleKind::Override, r));
    let under = ruleset.underride.iter().map(|r| (RuleKind::Underride, r));
    over.chain(under)
        .filter(|(_, rule)| !rule.default && !of_room(rule))
        .map(|(kind, rule)| NotifyRule {
            id: format!("{kind}/{}", rule.rule_id),
            name: rule.rule_id.clone(),
            meaning: meaning(rule),
            on: rule.enabled,
        })
        .collect()
}

/// What a rule does, in words.
fn meaning(rule: &ConditionalPushRule) -> String {
    let when: Vec<String> = rule
        .conditions
        .iter()
        .map(|condition| match condition {
            PushCondition::EventMatch(c) => format!("{} is “{}”", c.key, c.pattern),
            PushCondition::EventPropertyIs(c) => {
                let value = serde_json::to_string(&c.value).unwrap_or_default();
                format!("{} is {value}", c.key)
            }
            PushCondition::EventPropertyContains(c) => {
                let value = serde_json::to_string(&c.value).unwrap_or_default();
                format!("{} has {value} in it", c.key)
            }
            other => other.kind().to_owned(),
        })
        .collect();
    let does = match rule.actions.iter().any(Action::should_notify) {
        true => "Notifies you",
        false => "Does not notify you",
    };
    match when.is_empty() {
        true => format!("{does} of anything"),
        false => format!("{does} where {}", when.join(" and ")),
    }
}

/// Sets what of someone's messages notifies.
pub async fn set_person(
    client: &Client,
    settings: &NotificationSettings,
    user: OwnedUserId,
    level: NotifyLevel,
) -> anyhow::Result<()> {
    let ruleset = settings.ruleset().await;
    let now = ruleset.sender.iter().find(|rule| rule.rule_id == user);
    let kind = RuleKind::Sender;
    let actions = match level {
        NotifyLevel::Default => {
            if now.is_some() {
                let gone = delete_pushrule::v3::Request::new(kind, user.into());
                client.send(gone).await.into_anyhow()?;
            }
            return Ok(());
        }
        NotifyLevel::All => vec![
            Action::Notify,
            Action::SetTweak(Tweak::Sound(SoundTweakValue::Default)),
        ],
        _ => Vec::new(),
    };
    let rule = NewPushRule::Sender(NewSimplePushRule::new(user.clone(), actions));
    client
        .send(set_pushrule::v3::Request::new(rule))
        .await
        .into_anyhow()?;
    // Being set anew does not turn on what another client turned off.
    if now.is_some_and(|rule| !rule.enabled) {
        enable(client, kind, user.into(), true).await?;
    }
    Ok(())
}

/// Turns a rule on or off, by its kind and ID, or removes it.
pub async fn change_rule(client: &Client, id: &str, on: Option<bool>) -> anyhow::Result<()> {
    let (kind, id) = id.split_once('/').context("this is not a rule")?;
    let (kind, id) = (RuleKind::from(kind), id.to_owned());
    match on {
        Some(on) => enable(client, kind, id, on).await,
        None => {
            let gone = delete_pushrule::v3::Request::new(kind, id);
            client.send(gone).await.into_anyhow()?;
            Ok(())
        }
    }
}

async fn enable(client: &Client, kind: RuleKind, id: String, on: bool) -> anyhow::Result<()> {
    client
        .send(set_pushrule_enabled::v3::Request::new(kind, id, on))
        .await
        .into_anyhow()?;
    Ok(())
}

/// The push rules that notify about something, by kind and id. Some do so
/// for older clients, or for encrypted rooms.
fn rules(about: NotifyAbout, rules: &Ruleset) -> Vec<(RuleKind, String)> {
    use RuleKind::{Content, Override, Underride};
    let named: &[(RuleKind, &str)] = match about {
        NotifyAbout::Direct => &[
            (Underride, ".m.rule.room_one_to_one"),
            (Underride, ".m.rule.encrypted_room_one_to_one"),
        ],
        NotifyAbout::Groups => &[
            (Underride, ".m.rule.message"),
            (Underride, ".m.rule.encrypted"),
        ],
        NotifyAbout::Mention => &[
            (Override, ".m.rule.is_user_mention"),
            (Override, ".m.rule.contains_display_name"),
            (Content, ".m.rule.contains_user_name"),
        ],
        NotifyAbout::RoomMention => &[
            (Override, ".m.rule.is_room_mention"),
            (Override, ".m.rule.roomnotif"),
        ],
        NotifyAbout::Invite => &[(Override, ".m.rule.invite_for_me")],
        NotifyAbout::Call => &[(Underride, ".m.rule.call")],
        // It has them not notify.
        NotifyAbout::Bot => &[],
        NotifyAbout::Keyword => {
            let words = rules.content.iter().filter(|rule| !rule.default);
            return words.map(|rule| (Content, rule.rule_id.clone())).collect();
        }
    };
    named
        .iter()
        .map(|(kind, id)| (kind.clone(), (*id).to_owned()))
        .collect()
}

/// The actions of those of the rules about something that are in force and
/// notify.
fn notifying(about: NotifyAbout, ruleset: &Ruleset) -> Vec<(RuleKind, String, Vec<Action>)> {
    rules(about, ruleset)
        .into_iter()
        .filter_map(|(kind, id)| {
            let rule = ruleset.get(kind.clone(), &id)?;
            let actions = rule.actions().to_vec();
            let notifies = rule.enabled() && actions.iter().any(Action::should_notify);
            notifies.then_some((kind, id, actions))
        })
        .collect()
}

/// The rules about something that does not notify, with what they do once
/// they are turned on.
fn silent(
    about: NotifyAbout,
    ruleset: &Ruleset,
    own: &UserId,
) -> Vec<(RuleKind, String, Vec<Action>)> {
    let usual = Ruleset::server_default(own);
    rules(about, ruleset)
        .into_iter()
        .filter_map(|(kind, id)| {
            let mut actions = ruleset.get(kind.clone(), &id)?.actions().to_vec();
            // It may be on, and say to do nothing.
            if !actions.iter().any(Action::should_notify) {
                let usual = usual.get(kind.clone(), &id);
                actions = usual.map_or(vec![Action::Notify], |rule| rule.actions().to_vec());
            }
            Some((kind, id, actions))
        })
        .collect()
}

/// The rule that has messages from bots not notify.
const NO_BOTS: PredefinedOverrideRuleId = PredefinedOverrideRuleId::SuppressNotices;

/// How each kind of message notifies, where all rules about it agree on it:
/// a sound that only some of them make does not show as one.
fn alerts(ruleset: &Ruleset, own: &UserId) -> Vec<(NotifyAbout, Alert)> {
    NotifyAbout::ALL
        .into_iter()
        .filter_map(|about| {
            if about == NotifyAbout::Bot {
                let quiet = ruleset.get(RuleKind::Override, &NO_BOTS)?.enabled();
                let alert = Alert {
                    on: !quiet,
                    sound: false,
                    highlight: false,
                };
                return Some((about, alert));
            }
            let mut rules = notifying(about, ruleset);
            let on = !rules.is_empty();
            if !on && about.can_turn_off() {
                rules = silent(about, ruleset, own);
            }
            let all = |has: fn(&Action) -> bool| rules.iter().all(|(_, _, a)| a.iter().any(has));
            (!rules.is_empty()).then(|| {
                let alert = Alert {
                    on,
                    sound: all(|a| a.sound().is_some()),
                    highlight: all(Action::is_highlight),
                };
                (about, alert)
            })
        })
        .collect()
}

/// The actions of a rule, with its sound and highlight as in `alert`.
fn with_alert(actions: &[Action], alert: Alert) -> Vec<Action> {
    // A call may ring.
    let sound = actions.iter().find_map(|a| a.sound().cloned());
    let mut changed: Vec<Action> = actions
        .iter()
        .filter(|a| !matches!(a, Action::SetTweak(Tweak::Sound(_) | Tweak::Highlight(_))))
        .cloned()
        .collect();
    if alert.sound {
        let sound = sound.unwrap_or(SoundTweakValue::Default);
        changed.push(Action::SetTweak(Tweak::Sound(sound)));
    }
    if alert.highlight {
        let highlight = HighlightTweakValue::Yes;
        changed.push(Action::SetTweak(Tweak::Highlight(highlight)));
    }
    changed
}

/// Sets how something notifies, in the push rules about it.
pub async fn set_alert(
    client: &Client,
    settings: &NotificationSettings,
    about: NotifyAbout,
    alert: Alert,
) -> anyhow::Result<()> {
    let ruleset = settings.ruleset().await;
    if about == NotifyAbout::Bot {
        return enable(client, RuleKind::Override, NO_BOTS.to_string(), !alert.on).await;
    }
    let mut rules = notifying(about, &ruleset);
    if about.can_turn_off() && !alert.on {
        for (kind, id, _) in rules {
            enable(client, kind, id, false).await?;
        }
        return Ok(());
    }
    if about.can_turn_off() && rules.is_empty() {
        let own = client.user_id().context("not signed in")?;
        rules = silent(about, &ruleset, own);
        for (kind, id, _) in &rules {
            enable(client, kind.clone(), id.clone(), true).await?;
        }
    }
    for (kind, id, actions) in rules {
        let changed = with_alert(&actions, alert);
        client
            .send(set_pushrule_actions::v3::Request::new(kind, id, changed))
            .await
            .into_anyhow()?;
    }
    Ok(())
}

/// What the push rules say of an event that notifies.
#[derive(Clone, Copy)]
pub struct Told {
    pub mention: bool,
    pub sound: bool,
}

impl Told {
    pub fn by(actions: &[Action]) -> Self {
        Self {
            mention: actions.iter().any(Action::is_highlight),
            // Without the rules at hand, better heard than missed.
            sound: actions.is_empty() || actions.iter().any(|a| a.sound().is_some()),
        }
    }
}

/// Has nothing notify the user, or what the other rules say again.
pub async fn set_all_off(settings: &NotificationSettings, off: bool) -> anyhow::Result<()> {
    settings
        .set_push_rule_enabled(RuleKind::Override, PredefinedOverrideRuleId::Master, off)
        .await?;
    Ok(())
}

/// Sets what notifies in rooms without a level of their own, encrypted or
/// not: the push rules tell those apart, which means nothing to people.
pub async fn set_default(
    settings: &NotificationSettings,
    direct: bool,
    level: NotifyLevel,
) -> anyhow::Result<()> {
    let one_to_one = if direct {
        IsOneToOne::Yes
    } else {
        IsOneToOne::No
    };
    let mode = match level {
        NotifyLevel::All => RoomNotificationMode::AllMessages,
        _ => RoomNotificationMode::MentionsAndKeywordsOnly,
    };
    for encrypted in [IsEncrypted::No, IsEncrypted::Yes] {
        let set = settings
            .set_default_room_notification_mode(encrypted, one_to_one, mode)
            .await;
        // After the rule for messages the SDK sets one for polls, which not
        // every server has.
        let now = settings.get_default_room_notification_mode(encrypted, one_to_one);
        match set {
            Err(e) if now.await == mode => log::debug!("setting a push rule: {e}"),
            set => set?,
        }
    }
    Ok(())
}

/// Has a word notify the user, or no longer.
pub async fn set_keyword(
    settings: &NotificationSettings,
    keyword: &str,
    on: bool,
) -> anyhow::Result<()> {
    if on {
        settings.add_keyword(keyword.to_owned()).await?;
    } else {
        settings.remove_keyword(keyword).await?;
    }
    Ok(())
}

/// How many pictures of notifications download at once.
const PICTURE_FETCHES: usize = 4;

/// Sends the account's notifications, each with its picture.
#[derive(Clone)]
pub struct Notifier {
    queue: NotificationQueue,
    fetches: Arc<tokio::sync::Semaphore>,
}

impl Notifier {
    pub fn start(events: EventSink) -> Self {
        Self {
            queue: NotificationQueue::start(events),
            fetches: Arc::new(tokio::sync::Semaphore::new(PICTURE_FETCHES)),
        }
    }

    /// Sends a notification once its picture is there, without holding up
    /// the caller. (The notifier keeps no client, as the client's own
    /// handlers keep the notifier.)
    pub fn send(&self, client: &Client, notification: Notification) {
        let request = notification
            .avatar
            .as_deref()
            .and_then(convert::avatar_request);
        let picture = request.map(|request| {
            let (mut tx, picture) = tokio::sync::oneshot::channel();
            let (client, fetches) = (client.clone(), self.fetches.clone());
            caelum_core::rt::spawn(async move {
                let fetch = async {
                    let _permit = fetches.acquire().await;
                    media::content(&client, &request, None).await
                };
                tokio::select! {
                    content = fetch => match content {
                        Ok(bytes) => {
                            let _ = tx.send(bytes);
                        }
                        Err(e) => log::debug!("a notification's picture: {e}"),
                    },
                    // The notification went without it.
                    _ = tx.closed() => {}
                }
            });
            picture
        });
        self.queue.send(notification, picture);
    }
}

/// Whether the server knows which threads the user follows. The SDK decides
/// what notifies from the sync without that, so then replies in threads are
/// left to [`thread_replies`].
pub async fn follows_threads(client: &Client) -> bool {
    client.enabled_thread_subscriptions().await.unwrap_or(false)
}

/// What the user should be told about new replies in threads of a room: the
/// push rules tell threads the user follows from others.
pub async fn thread_replies(
    room: &Room,
    replies: &[Raw<AnySyncTimelineEvent>],
    own: &UserId,
    started_ms: i64,
    allowed: &watch::Receiver<Allowed>,
) -> Vec<(OwnedEventId, Notification)> {
    let mut described = Vec::new();
    for raw in replies {
        let actions = match room.event_push_actions(raw).await {
            Ok(actions) => actions.unwrap_or_default(),
            Err(e) => {
                log::warn!("push rules for a reply in a thread: {e}");
                continue;
            }
        };
        if !actions.iter().any(|a| a.should_notify()) {
            continue;
        }
        let told = Told::by(&actions);
        let since = started_ms - CATCH_UP_GRACE_MS;
        if let Some(id) = raw.get_field("event_id").ok().flatten()
            && let Some(notification) = describe_event(raw, told, room, own, since, allowed).await
        {
            described.push((id, notification));
        }
    }
    described
}

/// The rooms whose invitation the user knows of. The sync can bring one twice,
/// even after they accepted it.
#[derive(Clone)]
pub struct KnownInvites(Arc<Mutex<HashSet<OwnedRoomId>>>);

impl KnownInvites {
    /// Starts with those there are, which notified in an earlier session.
    pub fn of(client: &Client) -> Self {
        let invited = client.invited_rooms();
        let known = invited.iter().map(|room| room.room_id().to_owned());
        Self(Arc::new(Mutex::new(known.collect())))
    }

    /// Records the invitation to a room, and says whether it is new.
    fn first_time(&self, room: &RoomId) -> bool {
        let mut known = self.0.lock().unwrap_or_else(|e| e.into_inner());
        known.insert(room.to_owned())
    }

    /// Forgets rooms the user is no longer in or invited to: another
    /// invitation there is a new one.
    pub fn forget_left(&self, client: &Client) {
        let mut known = self.0.lock().unwrap_or_else(|e| e.into_inner());
        known.retain(|room| {
            let state = client.get_room(room).map(|room| room.state());
            matches!(state, Some(RoomState::Invited | RoomState::Joined))
        });
    }
}

/// What the user should be told about an event the push rules say notifies.
/// `None` for the user's own events, edits, events from before the session
/// started, invitations they know of or that are not `allowed`, and kinds of
/// event with nothing worth saying.
pub async fn describe(
    notification: &matrix_sdk::sync::Notification,
    room: &Room,
    own: &UserId,
    started_ms: i64,
    known_invites: &KnownInvites,
    allowed: &watch::Receiver<Allowed>,
) -> Option<Notification> {
    let told = Told::by(&notification.actions);
    let id = ConversationId(room.room_id().to_string());
    match &notification.event {
        RawAnySyncOrStrippedTimelineEvent::Sync(raw) => {
            describe_event(
                raw,
                told,
                room,
                own,
                started_ms - CATCH_UP_GRACE_MS,
                allowed,
            )
            .await
        }
        RawAnySyncOrStrippedTimelineEvent::Stripped(raw) => {
            let AnyStrippedStateEvent::RoomMember(member) = raw.deserialize().ok()? else {
                return None;
            };
            if member.content.membership != MembershipState::Invite
                || member.state_key != own
                || room.state() != RoomState::Invited
                || allowed
                    .borrow()
                    .refuses(room.room_id(), Some(member.sender.as_str()))
                || !known_invites.first_time(room.room_id())
            {
                return None;
            }
            let (inviter, avatar) = member_profile(room, &member.sender).await;
            let avatar = avatar.filter(|_| allowed.borrow().pictures_of_invites());
            let title = room_name(room).unwrap_or_else(|| inviter.clone());
            let text = format!("{inviter} invited you");
            let mut notification = Notification::new(id, title, None, &text, told.mention)
                .with_avatar(avatar)
                .open_only();
            notification.sound = told.sound;
            Some(notification)
        }
    }
}

/// What the user should be told about a room event that notifies, as `told`
/// by the push rules: `None` for their own events, edits, events sent
/// before `since_ms` or by people who are not `allowed`, and kinds of event
/// with nothing worth saying.
pub async fn describe_event(
    raw: &Raw<AnySyncTimelineEvent>,
    told: Told,
    room: &Room,
    own: &UserId,
    since_ms: i64,
    allowed: &watch::Receiver<Allowed>,
) -> Option<Notification> {
    let event = raw.deserialize().ok()?;
    if event.sender() == own || i64::from(event.origin_server_ts().0) < since_ms {
        return None;
    }
    let direct = room.direct_targets_length() > 0;
    if !direct && allowed.borrow().shuns(event.sender()) {
        return None;
    }
    // One that still rings does so by itself (see `calls`).
    let rings = crate::calls::rings_here(room, raw).await;
    let missed = crate::calls::rang(raw).filter(|_| rings);
    if missed.is_some() && !missed::unanswered(room, &event, own).await {
        return None;
    }
    let text = match missed {
        Some(call) => call.text(false),
        None => event_text(&event, raw, rings)?,
    };
    let (sender, mut avatar) = member_profile(room, event.sender()).await;
    if !direct && crate::strangers::hides_pictures_in(room).await {
        avatar = room.avatar_url().map(|url| url.to_string());
    }
    let title = room_name(room).unwrap_or_else(|| sender.clone());
    let mut notification = Notification::new(
        ConversationId(room.room_id().to_string()),
        title,
        (!direct).then_some(sender),
        &text,
        told.mention,
    )
    .with_avatar(avatar);
    if missed.is_some() {
        notification = notification.open_only();
    }
    notification.sound = told.sound;
    notification.thread =
        matrix_sdk_common::serde_helpers::extract_thread_root(raw).map(|id| id.to_string());
    Some(notification)
}

/// What a notifying event says, or `None` to stay quiet about it. Calls ring
/// by themselves (see `calls`), where the event has them do so.
fn event_text(
    event: &AnySyncTimelineEvent,
    raw: &Raw<AnySyncTimelineEvent>,
    rings: bool,
) -> Option<String> {
    let AnySyncTimelineEvent::MessageLike(event) = event else {
        return None;
    };
    Some(match event {
        AnySyncMessageLikeEvent::RoomMessage(message) => {
            let message = message.as_original()?;
            // An edit already notified as the message it changes.
            if matches!(message.content.relates_to, Some(Relation::Replacement(_))) {
                return None;
            }
            let msgtype = &message.content.msgtype;
            let (_, body, attachment) = convert::message_type(msgtype);
            let body = convert::open_text(body, convert::rich(msgtype));
            match attachment {
                Some(attachment) if body.is_empty() => {
                    let more = crate::gallery::files(msgtype).len() - 1;
                    let hidden = crate::spoiler::of_json(Some(raw), None);
                    convert::files_line(attachment, more, hidden)
                }
                _ => body,
            }
        }
        AnySyncMessageLikeEvent::RoomEncrypted(_) => "Encrypted message".to_owned(),
        AnySyncMessageLikeEvent::Sticker(_) => "Sticker".to_owned(),
        AnySyncMessageLikeEvent::PollStart(_) | AnySyncMessageLikeEvent::UnstablePollStart(_) => {
            "Poll".to_owned()
        }
        AnySyncMessageLikeEvent::RtcNotification(call) => {
            call.as_original().filter(|_| !rings)?;
            "Started a call".to_owned()
        }
        _ => return None,
    })
}

/// A member's name and picture: the room's where they have none.
async fn member_profile(room: &Room, user: &UserId) -> (String, Option<String>) {
    let (name, avatar) = match room.get_member_no_sync(user).await {
        Ok(Some(member)) => (
            member.name().to_owned(),
            member.avatar_url().map(ToString::to_string),
        ),
        _ => (user.localpart().to_owned(), None),
    };
    let avatar = avatar.or_else(|| room.avatar_url().map(|url| url.to_string()));
    (name, avatar)
}

fn room_name(room: &Room) -> Option<String> {
    room.cached_display_name()
        .map(|n| n.to_string())
        .or_else(|| room.name())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_about_the_same_change_together() {
        let user = <&UserId>::try_from("@me:example.org").unwrap();
        let mut ruleset = Ruleset::server_default(user);
        let of = |ruleset: &Ruleset, about| {
            let alerts = alerts(ruleset, user);
            alerts
                .into_iter()
                .find(|(a, _)| *a == about)
                .map(|(_, a)| a)
        };
        let alert = |sound, highlight| Alert {
            on: true,
            sound,
            highlight,
        };
        assert_eq!(of(&ruleset, NotifyAbout::Groups), Some(alert(false, false)));
        assert_eq!(of(&ruleset, NotifyAbout::Mention), Some(alert(true, true)));
        assert_eq!(of(&ruleset, NotifyAbout::Keyword), None);
        let quiet = alert(false, true);
        for about in [NotifyAbout::Mention, NotifyAbout::Call] {
            for (kind, id, actions) in notifying(about, &ruleset) {
                ruleset
                    .set_actions(kind, &id, with_alert(&actions, quiet))
                    .unwrap();
            }
            assert_eq!(of(&ruleset, about), Some(quiet));
        }
        // What does not notify has no say in how.
        ruleset
            .set_actions(RuleKind::Underride, ".m.rule.message", Vec::new())
            .unwrap();
        ruleset
            .set_actions(RuleKind::Underride, ".m.rule.encrypted", Vec::new())
            .unwrap();
        assert_eq!(of(&ruleset, NotifyAbout::Groups), None);
        // What was turned off says what it does once it is on again, also
        // where another client had it do nothing.
        let off = Alert { on: false, ..quiet };
        for (kind, id, _) in notifying(NotifyAbout::Mention, &ruleset) {
            ruleset.set_enabled(kind, &id, false).unwrap();
        }
        assert_eq!(of(&ruleset, NotifyAbout::Mention), Some(off));
        ruleset
            .set_actions(RuleKind::Override, ".m.rule.invite_for_me", Vec::new())
            .unwrap();
        let invited = silent(NotifyAbout::Invite, &ruleset, user);
        assert!(invited[0].2.iter().any(Action::should_notify));
        assert!(!of(&ruleset, NotifyAbout::Invite).unwrap().on);
        // Bots do not notify before the user has them do so.
        assert!(!of(&ruleset, NotifyAbout::Bot).unwrap().on);
        ruleset
            .set_enabled(RuleKind::Override, &NO_BOTS, false)
            .unwrap();
        assert!(of(&ruleset, NotifyAbout::Bot).unwrap().on);
        assert!(Told::by(&[]).sound);
        assert!(!Told::by(&[Action::Notify]).sound);
    }

    #[test]
    fn rules_of_people_and_of_other_apps_are_told_apart() {
        let user = <&UserId>::try_from("@me:example.org").unwrap();
        let mut ruleset = Ruleset::server_default(user);
        assert_eq!((people(&ruleset), others(&ruleset)), (vec![], vec![]));
        let rules = serde_json::json!({
            "sender": [
                { "rule_id": "@bot:x", "default": false, "enabled": true, "actions": [] },
                { "rule_id": "@ana:x", "default": false, "enabled": true, "actions": ["notify"] },
                { "rule_id": "@off:x", "default": false, "enabled": false, "actions": [] },
            ],
            "override": [
                // How a room is muted.
                { "rule_id": "!r:x", "default": false, "enabled": true, "actions": [],
                  "conditions": [{ "kind": "event_match", "key": "room_id", "pattern": "!r:x" }] },
                { "rule_id": "no stickers", "default": false, "enabled": false, "actions": [],
                  "conditions": [{ "kind": "event_match", "key": "type", "pattern": "m.sticker" }] },
            ],
        });
        let more: Ruleset = serde_json::from_value(rules).unwrap();
        ruleset.sender = more.sender;
        ruleset.override_.extend(more.override_);
        assert_eq!(
            people(&ruleset),
            [
                ("@ana:x".to_owned(), NotifyLevel::All),
                ("@bot:x".to_owned(), NotifyLevel::Mentions),
            ]
        );
        assert_eq!(
            others(&ruleset),
            [NotifyRule {
                id: "override/no stickers".into(),
                name: "no stickers".into(),
                meaning: "Does not notify you where type is “m.sticker”".into(),
                on: false,
            }]
        );
    }

    #[test]
    fn levels_and_modes_map_both_ways() {
        for level in [
            NotifyLevel::Default,
            NotifyLevel::All,
            NotifyLevel::Mentions,
            NotifyLevel::Off,
        ] {
            assert_eq!(super::level(mode(level)), level);
        }
    }
}
