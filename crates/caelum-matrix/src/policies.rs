// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Moderation policy lists (MSC2313, MSC3784): rooms whose state says which
//! people, servers and rooms to keep away from. The user follows such a list
//! by being in its room and having it in their account data. Those it bans
//! cannot invite them, their messages do not show and nothing they do
//! notifies; a room it bans is not offered without a warning.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use caelum_core::{ConversationId, PolicyList};
use futures_util::StreamExt as _;
use matrix_sdk::ruma::api::client::state::get_state_events;
use matrix_sdk::ruma::events::GlobalAccountDataEvent;
use matrix_sdk::ruma::events::macros::EventContent;
use matrix_sdk::ruma::room::RoomType;
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::ruma::{OwnedRoomId, OwnedServerName, RoomId, RoomOrAliasId, UserId};
use matrix_sdk::sync::{JoinedRoomUpdate, RoomUpdates};
use matrix_sdk::{Client, Room, RoomState};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;

use crate::error::SdkResult as _;
use crate::sieve::is_chat;
use crate::strangers::matches;

/// Where the rules are kept on the device, for when the app starts.
const STORED: &[u8] = b"caelum-policy-lists";

/// How long rules count without asking the server for all of them again:
/// changes come with the sync.
const FRESH: Duration = Duration::from_secs(24 * 60 * 60);

/// When to ask again for rules that did not load.
const AGAIN: Duration = Duration::from_secs(5 * 60);

/// What the rooms of lists were made as before the specification had a type
/// for them.
const FORMER_TYPE: &str = "support.feline.policy.lists.msc.v1";

/// The rules' event types: the specification's, and those of older lists,
/// which count unless a rule of the first type has the same state key.
const TYPES: [&str; 3] = ["m.policy.rule.", "m.room.rule.", "org.matrix.mjolnir.rule."];

/// The lists the user follows, in their account data.
#[derive(Clone, Debug, Default, Deserialize, Serialize, EventContent)]
#[ruma_event(type = "im.caelum.anemo.policy_lists", kind = GlobalAccountData)]
pub(crate) struct PolicyListsEventContent {
    #[serde(default)]
    lists: Vec<OwnedRoomId>,
    /// What later versions keep here besides.
    #[serde(flatten)]
    other: BTreeMap<String, serde_json::Value>,
}

/// Whether a room is made to be a list.
pub(crate) fn is_list(kind: Option<&RoomType>) -> bool {
    kind.is_some_and(|kind| *kind == RoomType::Policy || kind.as_str() == FORMER_TYPE)
}

/// What a rule is about.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
enum Entity {
    User,
    Server,
    Room,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct Rule {
    entity: String,
    reason: String,
}

/// The rules of a list, by what they are about, which of [`TYPES`] they have
/// and their state key. One taken back leaves `None`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "Vec<Entry>", into = "Vec<Entry>")]
struct Rules(BTreeMap<Key, Option<Rule>>);

type Key = (Entity, usize, String);
type Entry = (Key, Option<Rule>);

impl From<Vec<Entry>> for Rules {
    fn from(entries: Vec<Entry>) -> Self {
        Self(entries.into_iter().collect())
    }
}

impl From<Rules> for Vec<Entry> {
    fn from(rules: Rules) -> Self {
        rules.0.into_iter().collect()
    }
}

/// As much of a state event as rules need.
#[derive(Deserialize)]
struct StateEvent {
    r#type: String,
    state_key: String,
    #[serde(default)]
    content: serde_json::Value,
}

impl Rules {
    /// Takes in a state event, if it is a rule, and says whether it was news.
    fn learn(&mut self, event: &str) -> bool {
        let Ok(event) = serde_json::from_str::<StateEvent>(event) else {
            return false;
        };
        let Some((of, about)) = TYPES
            .iter()
            .enumerate()
            .find_map(|(of, start)| Some((of, event.r#type.strip_prefix(start)?)))
        else {
            return false;
        };
        let entity = match about {
            "user" => Entity::User,
            "server" => Entity::Server,
            "room" => Entity::Room,
            _ => return false,
        };
        let text = |field: &str| event.content[field].as_str().map(str::trim);
        let bans = matches!(
            text("recommendation"),
            Some("m.ban" | "org.matrix.mjolnir.ban")
        );
        let rule = text("entity").filter(|entity| bans && !entity.is_empty());
        let rule = rule.map(|entity| Rule {
            entity: entity.to_owned(),
            reason: text("reason").unwrap_or_default().to_owned(),
        });
        let key = (entity, of, event.state_key);
        let known = self.0.get(&key).cloned().flatten();
        let news = known != rule;
        self.0.insert(key, rule);
        news
    }

    /// The rules that count.
    fn current(&self) -> impl Iterator<Item = (Entity, &Rule)> {
        self.0.iter().filter_map(|((entity, of, key), rule)| {
            let replaced = *of > 0 && self.0.contains_key(&(*entity, 0, key.clone()));
            Some((*entity, rule.as_ref().filter(|_| !replaced)?))
        })
    }
}

/// A list as it is kept on the device.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Kept {
    rules: Rules,
    /// When the server last gave all of them.
    all_ms: i64,
    /// The newest event of the room by then, or since: if a sync that left
    /// some out has it, it left out nothing new.
    newest: Option<String>,
}

/// The rules about one kind of entity, made to look them up in.
#[derive(Debug, Default)]
struct Index {
    exact: HashMap<String, String>,
    patterns: Vec<Rule>,
}

impl Index {
    fn add(&mut self, rule: &Rule) {
        if rule.entity.contains(['*', '?']) {
            self.patterns.push(rule.clone());
        } else {
            self.exact.insert(rule.entity.clone(), rule.reason.clone());
        }
    }

    /// The reason for which `entity` is banned, empty if none was given.
    fn find(&self, entity: &str) -> Option<&str> {
        self.exact.get(entity).map(String::as_str).or_else(|| {
            let mut patterns = self.patterns.iter();
            let rule = patterns.find(|rule| matches(&rule.entity, entity))?;
            Some(&rule.reason)
        })
    }

    fn len(&self) -> usize {
        self.exact.len() + self.patterns.len()
    }
}

#[derive(Debug, Default)]
struct List {
    id: ConversationId,
    name: String,
    people: Index,
    servers: Index,
    rooms: Index,
}

impl List {
    fn new(id: &str, name: String, rules: &Rules) -> Self {
        let mut list = Self {
            id: ConversationId(id.to_owned()),
            name,
            ..Default::default()
        };
        for (entity, rule) in rules.current() {
            match entity {
                Entity::User => &mut list.people,
                Entity::Server => &mut list.servers,
                Entity::Room => &mut list.rooms,
            }
            .add(rule);
        }
        list
    }
}

/// What the lists the user follows say.
#[derive(Debug, Default)]
pub(crate) struct Followed {
    lists: Vec<List>,
    /// Whether someone is banned, once looked up: a list can have thousands
    /// of rules, and the same people write again and again.
    people: Mutex<HashMap<String, bool>>,
}

impl PartialEq for Followed {
    /// Whether they were made from the same rules at the same time.
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Followed {
    pub(crate) fn is_empty(&self) -> bool {
        self.lists.is_empty()
    }

    /// Whether a list bans someone, or their server.
    pub(crate) fn bans(&self, user: &UserId) -> bool {
        if self.lists.is_empty() {
            return false;
        }
        let look_up = || {
            let server = user.server_name().host();
            let mut lists = self.lists.iter();
            lists.any(|list| {
                list.people.find(user.as_str()).is_some() || list.servers.find(server).is_some()
            })
        };
        let Ok(mut known) = self.people.lock() else {
            return look_up();
        };
        if let Some(banned) = known.get(user.as_str()) {
            return *banned;
        }
        let banned = look_up();
        known.insert(user.to_string(), banned);
        banned
    }

    /// Whether a list bans a room.
    pub(crate) fn bans_room(&self, room: &str) -> bool {
        self.lists
            .iter()
            .any(|list| list.rooms.find(room).is_some())
    }

    /// What to tell the user of a room, by any of its names, that a list
    /// bans.
    pub(crate) fn warning<'a>(&self, names: impl IntoIterator<Item = &'a str>) -> Option<String> {
        names.into_iter().find_map(|name| {
            self.lists.iter().find_map(|list| {
                Some(match list.rooms.find(name)? {
                    "" => format!("“{}”, a list you follow, bans this room", list.name),
                    reason => format!(
                        "“{}”, a list you follow, bans this room: {reason}",
                        list.name
                    ),
                })
            })
        })
    }

    pub(crate) fn describe(&self) -> Vec<PolicyList> {
        let lists = self.lists.iter();
        lists
            .map(|list| PolicyList {
                id: list.id.clone(),
                name: list.name.clone(),
                people: list.people.len(),
                servers: list.servers.len(),
                rooms: list.rooms.len(),
            })
            .collect()
    }
}

/// Follows the lists, and what they say.
pub(crate) struct Follower {
    client: Client,
    /// The lists in the account data.
    chosen: Vec<OwnedRoomId>,
    kept: BTreeMap<OwnedRoomId, Kept>,
    /// Those of which not all rules are known, and when to ask for them.
    due: BTreeMap<OwnedRoomId, i64>,
}

impl Follower {
    async fn load(client: Client) -> Self {
        let account = client.account();
        let chosen = account.account_data::<PolicyListsEventContent>().await;
        let chosen = chosen.ok().flatten();
        let chosen = chosen.and_then(|raw| raw.deserialize().ok());
        let stored = client.state_store().get_custom_value(STORED).await;
        let kept = match stored {
            Ok(stored) => stored.and_then(|bytes| serde_json::from_slice(&bytes).ok()),
            Err(e) => {
                log::warn!("reading the rules of policy lists: {e}");
                None
            }
        };
        let mut follower = Self {
            client,
            chosen: chosen.map(|chosen| chosen.lists).unwrap_or_default(),
            kept: kept.unwrap_or_default(),
            due: BTreeMap::new(),
        };
        follower.look_through();
        follower
    }

    /// The list's room, if the user is in it.
    fn room(&self, id: &RoomId) -> Option<Room> {
        let room = self.client.get_room(id)?;
        (room.state() == RoomState::Joined).then_some(room)
    }

    /// Forgets the lists no longer followed, and notes of which to ask for
    /// the rules.
    fn look_through(&mut self) {
        let followed = self.chosen.iter().filter(|id| self.room(id).is_some());
        let followed: Vec<OwnedRoomId> = followed.cloned().collect();
        self.kept.retain(|id, _| followed.contains(id));
        self.due.retain(|id, _| followed.contains(id));
        let now = caelum_core::now_ms();
        for id in followed {
            let known = self.kept.get(&id).map(|kept| kept.all_ms);
            let at = known.map_or(now, |all| all + FRESH.as_millis() as i64);
            self.due.entry(id).or_insert(at);
        }
    }

    async fn followed(&self) -> Followed {
        let mut followed = Followed::default();
        // In the order they were chosen in.
        for id in &self.chosen {
            let (Some(kept), Some(room)) = (self.kept.get(id), self.room(id)) else {
                continue;
            };
            let name = match room.display_name().await {
                Ok(name) => name.to_string(),
                Err(_) => id.to_string(),
            };
            followed
                .lists
                .push(List::new(id.as_str(), name, &kept.rules));
        }
        followed
    }

    async fn save(&self) {
        let saved = match serde_json::to_vec(&self.kept) {
            Ok(bytes) => {
                let store = self.client.state_store();
                store.set_custom_value_no_read(STORED, bytes).await
            }
            Err(e) => return log::warn!("keeping the rules of policy lists: {e}"),
        };
        if let Err(e) = saved {
            log::warn!("keeping the rules of policy lists: {e}");
        }
    }

    /// Asks for all rules of the lists that are due. Whether there was news.
    async fn ask(&mut self) -> bool {
        let now = caelum_core::now_ms();
        let due: Vec<_> = self.due.iter().filter(|(_, at)| **at <= now).collect();
        let due: Vec<OwnedRoomId> = due.into_iter().map(|(id, _)| id.clone()).collect();
        let mut news = false;
        for id in due {
            let wait = match all_rules(&self.client, &id).await {
                Ok(kept) => {
                    let before = self.kept.insert(id.clone(), kept);
                    news |= before.map(|b| b.rules) != self.kept.get(&id).map(|k| k.rules.clone());
                    FRESH
                }
                Err(e) => {
                    log::warn!("the rules of {id}: {e:#}");
                    AGAIN
                }
            };
            self.due.insert(id, now + wait.as_millis() as i64);
        }
        news
    }

    /// Takes in what came to the lists with the sync. Whether there was news.
    fn synced(&mut self, updates: &RoomUpdates) -> bool {
        let mut news = false;
        for id in &self.chosen {
            // Joined or left, perhaps with another device.
            news |= match self.due.contains_key(id) {
                true => updates.left.contains_key(id),
                false => updates.joined.contains_key(id),
            };
            let (Some(update), Some(kept)) = (updates.joined.get(id), self.kept.get_mut(id)) else {
                continue;
            };
            let (changed, whole) = kept.take_in(update);
            news |= changed;
            if !whole {
                self.due.insert(id.clone(), caelum_core::now_ms());
            }
        }
        if news {
            self.look_through();
        }
        news
    }

    fn next(&self) -> Duration {
        let next = self.due.values().min();
        let wait = next.map(|at| (at - caelum_core::now_ms()).max(0) as u64);
        // Nothing is due: any time will do.
        wait.map_or(FRESH, Duration::from_millis)
    }
}

impl Kept {
    /// Takes in what a sync brought: whether a rule changed, and whether it
    /// brought everything since the last one.
    fn take_in(&mut self, update: &JoinedRoomUpdate) -> (bool, bool) {
        let events = &update.timeline.events;
        let ids: Vec<_> = events.iter().filter_map(|event| event.event_id()).collect();
        let known = self.newest.as_deref();
        let whole = !update.timeline.limited || ids.iter().any(|id| Some(id.as_str()) == known);
        if let Some(newest) = ids.last() {
            self.newest = Some(newest.to_string());
        }
        let mut changed = false;
        for event in events {
            changed |= self.rules.learn(event.raw().json().get());
        }
        (changed, whole)
    }
}

/// All rules of a list, as the server has them.
async fn all_rules(client: &Client, id: &RoomId) -> Result<Kept> {
    #[derive(Deserialize)]
    struct Sent {
        event_id: String,
        origin_server_ts: i64,
    }
    let state = client
        .send(get_state_events::v3::Request::new(id.to_owned()))
        .await
        .into_anyhow()
        .context("loading its rules")?
        .room_state;
    let mut kept = Kept {
        all_ms: caelum_core::now_ms(),
        ..Default::default()
    };
    let mut newest = i64::MIN;
    for event in &state {
        let event = event.json().get();
        kept.rules.learn(event);
        if let Ok(sent) = serde_json::from_str::<Sent>(event)
            && sent.origin_server_ts >= newest
        {
            newest = sent.origin_server_ts;
            kept.newest = Some(sent.event_id);
        }
    }
    Ok(kept)
}

/// Follows the lists of the user, starting with what is known on the device,
/// for as long as something listens.
pub(crate) async fn follow(client: &Client) -> watch::Receiver<Arc<Followed>> {
    let chosen = client.observe_events::<GlobalAccountDataEvent<PolicyListsEventContent>, ()>();
    let mut updates = client.subscribe_to_all_room_updates();
    let mut follower = Follower::load(client.clone()).await;
    let (tx, rx) = watch::channel(Arc::new(follower.followed().await));
    caelum_core::rt::spawn(async move {
        // Ends once what it comes from is dropped.
        let mut changes = chosen.subscribe();
        loop {
            let wait = follower.next();
            let news = tokio::select! {
                () = tx.closed() => break,
                Some((event, ())) = changes.next() => {
                    follower.chosen = event.content.lists;
                    follower.look_through();
                    true
                }
                update = updates.recv() => match update {
                    Ok(updates) => follower.synced(&updates),
                    Err(RecvError::Lagged(_)) => {
                        let now = caelum_core::now_ms();
                        follower.due.values_mut().for_each(|at| *at = now);
                        false
                    }
                    Err(RecvError::Closed) => break,
                },
                () = caelum_core::rt::time::sleep(wait) => false,
            };
            if follower.ask().await || news {
                follower.save().await;
                tx.send_replace(Arc::new(follower.followed().await));
            }
        }
    });
    rx
}

/// Has what does not show, by these lists, neither count as unread nor be what
/// the conversation list says of a room. Where they said something else
/// before, rooms are looked through again.
pub(crate) fn hide(client: &Client, lists: &Arc<Followed>, again: bool) {
    let hidden = lists.clone();
    client.set_hidden_senders(Some(Arc::new(move |room, user| {
        !is_chat(room) && hidden.bans(user)
    })));
    if !again {
        return;
    }
    let client = client.clone();
    caelum_core::rt::spawn(async move {
        let Some(cache) = client.event_cache() else {
            return;
        };
        for room in client.joined_rooms() {
            if let Err(e) = cache.hidden_senders_changed(room.room_id()).await {
                log::warn!("counting again what is unread in {}: {e}", room.room_id());
            }
        }
    });
}

/// Follows a list by the address of its room, which the user joins, or no
/// longer follows it, which leaves them in the room.
pub(crate) async fn set_followed(
    client: &Client,
    list: &str,
    via: &[OwnedServerName],
    follow: bool,
) -> Result<()> {
    let address = <&RoomOrAliasId>::try_from(list.trim())
        .map_err(|_| anyhow::anyhow!("not a room ID or alias: {list}"))?;
    let id = match <&RoomId>::try_from(address.as_str()) {
        Ok(id) if !follow => id.to_owned(),
        _ => join_list(client, address, via).await?,
    };
    let account = client.account();
    // As the server has it: another device may have just changed it.
    let mut content = account
        .fetch_account_data_static::<PolicyListsEventContent>()
        .await
        .into_anyhow()
        .context("reading which lists you follow")?
        .map(|raw| raw.deserialize())
        .transpose()?
        .unwrap_or_default();
    content.lists.retain(|known| *known != id);
    if follow {
        content.lists.push(id);
    }
    account
        .set_account_data(content)
        .await
        .into_anyhow()
        .context("changing which lists you follow")?;
    Ok(())
}

/// Joins the room of a list, unless there is no list in it.
async fn join_list(
    client: &Client,
    address: &RoomOrAliasId,
    via: &[OwnedServerName],
) -> Result<OwnedRoomId> {
    let mut joined = client.joined_rooms().into_iter();
    let known = joined.find(|room| {
        room.room_id().as_str() == address.as_str()
            || room
                .canonical_alias()
                .is_some_and(|a| a.as_str() == address.as_str())
    });
    let there = known.is_some();
    let room = match known {
        Some(room) => room,
        None => client
            .join_room_by_id_or_alias(address, via)
            .await
            .into_anyhow()
            .context("joining the list's room")?,
    };
    let id = room.room_id().to_owned();
    let kept = all_rules(client, &id).await;
    // One made to be a list may have no rules yet.
    let empty = |kept: &Kept| kept.rules.current().next().is_none();
    if kept.as_ref().is_ok_and(empty) && !is_list(made_as(client, &id).await.as_ref()) {
        if !there {
            let left = room.leave().await;
            left.into_anyhow().context("leaving that room again")?;
        }
        bail!("There is no list in that room: it bans no people, servers or rooms.");
    }
    kept.map(|_| id)
}

/// What a room was made as. Right after joining it, the sync may not have
/// said yet.
async fn made_as(client: &Client, id: &RoomId) -> Option<RoomType> {
    use matrix_sdk::ruma::api::client::state::get_state_event_for_key::v3::Request;
    use matrix_sdk::ruma::events::StateEventType;
    #[derive(Deserialize)]
    struct Create {
        r#type: Option<RoomType>,
    }
    let request = Request::new(id.to_owned(), StateEventType::RoomCreate, String::new());
    let answer = client.send(request).await.ok()?;
    let content: Raw<_> = answer.into_content();
    content.deserialize_as_unchecked::<Create>().ok()?.r#type
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use matrix_sdk::ruma::user_id;
    use serde_json::json;

    fn event(kind: &str, key: &str, content: serde_json::Value) -> String {
        json!({
            "type": kind,
            "state_key": key,
            "content": content,
            "event_id": "$1",
            "origin_server_ts": 1,
            "sender": "@mod:example.org",
        })
        .to_string()
    }

    fn ban(entity: &str, reason: &str) -> serde_json::Value {
        json!({ "entity": entity, "recommendation": "m.ban", "reason": reason })
    }

    fn followed(rules: &Rules) -> Followed {
        Followed {
            lists: vec![List::new("!spam:example.org", "Spam".into(), rules)],
            ..Default::default()
        }
    }

    /// A list with a rule for each of these: what they are, and their name.
    pub(crate) fn banning(entities: &[(&str, &str)]) -> Followed {
        let mut rules = Rules::default();
        for (kind, entity) in entities {
            let kind = format!("m.policy.rule.{kind}");
            rules.learn(&event(&kind, entity, ban(entity, "")));
        }
        followed(&rules)
    }

    #[test]
    fn rules_ban_people_servers_and_rooms() {
        let mut rules = Rules::default();
        for (kind, key, content) in [
            ("m.policy.rule.user", "a", ban("@pest:good.example", "spam")),
            ("m.policy.rule.user", "b", ban("@spam*:*", "")),
            ("m.policy.rule.server", "a", ban("*.bad.example", "")),
            ("m.policy.rule.room", "a", ban("!r:good.example", "abuse")),
        ] {
            assert!(rules.learn(&event(kind, key, content.clone())));
            assert!(!rules.learn(&event(kind, key, content)), "known already");
        }
        // Not a rule, or none this knows how to follow.
        assert!(!rules.learn(&event("m.room.topic", "", json!({ "topic": "x" }))));
        let other = json!({ "entity": "*", "recommendation": "m.praise", "reason": "" });
        assert!(!rules.learn(&event("m.policy.rule.user", "c", other)));

        let followed = followed(&rules);
        for (user, banned) in [
            (user_id!("@pest:good.example"), true),
            (user_id!("@friend:good.example"), false),
            (user_id!("@spam12:good.example"), true),
            (user_id!("@friend:mail.bad.example:8448"), true),
        ] {
            assert_eq!(followed.bans(user), banned, "{user}");
            assert_eq!(followed.bans(user), banned, "{user}, again");
        }
        assert!(followed.bans_room("!r:good.example"));
        assert!(!followed.bans_room("!s:good.example"));
        assert_eq!(
            followed.warning(["#r:good.example", "!r:good.example"]),
            Some("“Spam”, a list you follow, bans this room: abuse".into())
        );
        assert_eq!(followed.warning(["!s:good.example"]), None);
        let described = &followed.describe()[0];
        assert_eq!(
            (described.people, described.servers, described.rooms),
            (2, 1, 1)
        );
    }

    #[test]
    fn a_rule_can_be_taken_back() {
        let pest = user_id!("@pest:good.example");
        let mut rules = Rules::default();
        rules.learn(&event("m.policy.rule.user", "a", ban(pest.as_str(), "")));
        assert!(followed(&rules).bans(pest));
        assert!(rules.learn(&event("m.policy.rule.user", "a", json!({}))));
        assert!(!followed(&rules).bans(pest));

        // The rules of old lists count, until a new one takes their place.
        let old = json!({ "entity": pest, "recommendation": "org.matrix.mjolnir.ban" });
        rules.learn(&event("org.matrix.mjolnir.rule.user", "b", old.clone()));
        assert!(followed(&rules).bans(pest));
        rules.learn(&event("m.policy.rule.user", "b", json!({})));
        assert!(!followed(&rules).bans(pest));

        // They are kept as they are.
        let kept = serde_json::to_vec(&rules).unwrap();
        assert_eq!(serde_json::from_slice::<Rules>(&kept).unwrap(), rules);
    }
}
