// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What people the user may not know can do: invite the user (MSC4380 and
//! MSC4155), and show them pictures they did not ask for (MSC4278). All of it
//! is in the account data, so it holds on the user's other devices too.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::{Context as _, Result, bail};
use caelum_core::{
    AccountEvent, EventSink, InviteFilter, InviteRules, MediaPreviews, ShowPictures,
};
use futures_util::StreamExt as _;
use matrix_sdk::ruma::api::{FeatureFlag, MatrixVersion};
use matrix_sdk::ruma::events::GlobalAccountDataEvent;
use matrix_sdk::ruma::events::invite_permission_config::{
    InvitePermissionAction, InvitePermissionConfigEventContent,
};
use matrix_sdk::ruma::events::macros::EventContent;
use matrix_sdk::ruma::events::media_preview_config::{
    InviteAvatars, MediaPreviewConfigEventContent, MediaPreviews as Previews,
    UnstableMediaPreviewConfigEventContent,
};
use matrix_sdk::ruma::events::room::join_rules::JoinRule;
use matrix_sdk::ruma::{RoomId, ServerName, UserId};
use matrix_sdk::{Client, Room};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::error::SdkResult as _;
use crate::policies::{self, Followed};

/// How a server says that it refuses all invitations if asked, before the
/// version of the specification that has it.
const REFUSES_ALL: &str = "org.matrix.msc4380.stable";

/// Whose invitations the user takes (MSC4155). People and servers may be
/// patterns, with `*` and `?`.
#[derive(Clone, Debug, Deserialize, Serialize, EventContent, PartialEq)]
#[ruma_event(
    type = "org.matrix.msc4155.invite_permission_config",
    kind = GlobalAccountData
)]
pub(crate) struct InviteFiltersEventContent {
    #[serde(default = "enabled")]
    enabled: bool,
    #[serde(default)]
    allowed_users: Vec<String>,
    #[serde(default)]
    ignored_users: Vec<String>,
    #[serde(default)]
    blocked_users: Vec<String>,
    #[serde(default)]
    allowed_servers: Vec<String>,
    #[serde(default)]
    ignored_servers: Vec<String>,
    #[serde(default)]
    blocked_servers: Vec<String>,
    /// What other clients keep here besides.
    #[serde(flatten)]
    other: BTreeMap<String, serde_json::Value>,
}

fn enabled() -> bool {
    true
}

impl Default for InviteFiltersEventContent {
    fn default() -> Self {
        Self {
            enabled: true,
            allowed_users: Vec::new(),
            ignored_users: Vec::new(),
            blocked_users: Vec::new(),
            allowed_servers: Vec::new(),
            ignored_servers: Vec::new(),
            blocked_servers: Vec::new(),
            other: BTreeMap::new(),
        }
    }
}

impl InviteFiltersEventContent {
    /// Whether the user does not want invitations from `inviter`. The first
    /// list that has them, or their server, decides, if any does.
    fn refuses(&self, inviter: &UserId) -> Option<bool> {
        let user = inviter.as_str();
        let server = inviter.server_name().host();
        let has = |list: &[String], what: &str| list.iter().any(|pattern| matches(pattern, what));
        let lists = [
            (&self.allowed_users, user, false),
            (&self.ignored_users, user, true),
            (&self.blocked_users, user, true),
            (&self.allowed_servers, server, false),
            (&self.ignored_servers, server, true),
            (&self.blocked_servers, server, true),
        ];
        let mut lists = lists.into_iter().filter(|_| self.enabled);
        let (_, _, refused) = lists.find(|(list, what, _)| has(list, what))?;
        Some(refused)
    }

    /// Refuses invitations from a person or a server, always takes them, or
    /// leaves them to the other rules.
    fn set(&mut self, from: &str, filter: Option<InviteFilter>) -> Result<()> {
        let user = from.starts_with('@');
        let valid = match user {
            true => <&UserId>::try_from(from).is_ok(),
            false => <&ServerName>::try_from(from).is_ok(),
        };
        // What another client put there can always be taken out.
        if filter.is_some() && !valid {
            bail!("enter a user ID like @someone:example.org, or a server like example.org");
        }
        let (blocked, ignored, allowed) = match user {
            true => (
                &mut self.blocked_users,
                &mut self.ignored_users,
                &mut self.allowed_users,
            ),
            false => (
                &mut self.blocked_servers,
                &mut self.ignored_servers,
                &mut self.allowed_servers,
            ),
        };
        for list in [&mut *blocked, ignored, &mut *allowed] {
            list.retain(|entry| entry != from);
        }
        let list = match filter {
            Some(InviteFilter::Block) => blocked,
            Some(InviteFilter::Allow) => allowed,
            None => return Ok(()),
        };
        list.push(from.to_owned());
        // The lists would do nothing otherwise.
        self.enabled = true;
        Ok(())
    }

    /// Everyone the lists refuse, by name.
    fn refused(&self) -> Vec<String> {
        if !self.enabled {
            return Vec::new();
        }
        let lists = [
            &self.blocked_users,
            &self.ignored_users,
            &self.blocked_servers,
            &self.ignored_servers,
        ];
        lists.into_iter().flatten().cloned().collect()
    }

    /// Everyone the lists make an exception for, by name.
    fn allowed(&self) -> Vec<String> {
        if !self.enabled {
            return Vec::new();
        }
        let lists = [&self.allowed_users, &self.allowed_servers];
        lists.into_iter().flatten().cloned().collect()
    }
}

/// Whether `text` fits a pattern in which `*` stands for any text and `?` for
/// any character.
pub(crate) fn matches(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    // The last `*`, and where the text it stands for ends for now.
    let mut star = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(c) if *c == '?' || *c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => {
                let Some((at, end)) = &mut star else {
                    return false;
                };
                *end += 1;
                (p, t) = (*at + 1, *end);
            }
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// What the user lets others do, as last heard from the server.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Allowed {
    filters: InviteFiltersEventContent,
    /// The server refuses all invitations.
    nobody: bool,
    /// The server can do that.
    can_refuse_all: bool,
    previews: MediaPreviews,
    /// The lists of people, servers and rooms to keep away from.
    lists: Arc<Followed>,
}

impl Allowed {
    /// Whether an invitation to `room` from this address stays out of sight.
    pub(crate) fn refuses(&self, room: &RoomId, inviter: Option<&str>) -> bool {
        let inviter = inviter.and_then(|inviter| <&UserId>::try_from(inviter).ok());
        self.lists.bans_room(room.as_str())
            || inviter.is_some_and(|inviter| {
                // Whom the user takes invitations from by name comes first.
                let chosen = self.filters.refuses(inviter);
                chosen.unwrap_or_else(|| self.lists.bans(inviter))
            })
    }

    /// Whether what someone does in rooms stays out of sight.
    pub(crate) fn shuns(&self, user: &UserId) -> bool {
        self.lists.bans(user)
    }

    pub(crate) fn lists(&self) -> &Arc<Followed> {
        &self.lists
    }

    /// Whether the pictures of rooms the user is invited to show.
    pub(crate) fn pictures_of_invites(&self) -> bool {
        self.previews.of_invites
    }

    /// Whether pictures wait for the user in a room for which they chose
    /// `here`, if anything.
    pub(crate) fn hides_pictures(&self, private: bool, here: Option<ShowPictures>) -> bool {
        match here.unwrap_or(self.previews.show) {
            ShowPictures::Always => false,
            ShowPictures::InPrivateRooms => !private,
            ShowPictures::Never => true,
        }
    }

    fn rules(&self) -> InviteRules {
        InviteRules {
            refuse_all: self.can_refuse_all.then_some(self.nobody),
            refused: self.filters.refused(),
            allowed: self.filters.allowed(),
        }
    }
}

/// Whether a room counts as private for its pictures: none that the user
/// cannot tell anyone may join.
pub(crate) fn is_private(room: &Room) -> bool {
    matches!(
        room.join_rule(),
        Some(
            JoinRule::Invite
                | JoinRule::Knock
                | JoinRule::Restricted(_)
                | JoinRule::KnockRestricted(_)
        )
    )
}

/// What a client chose. One not known here is taken for the strictest, as
/// the specification asks.
fn shows(chosen: &Previews) -> ShowPictures {
    match chosen {
        Previews::On => ShowPictures::Always,
        Previews::Private => ShowPictures::InPrivateRooms,
        _ => ShowPictures::Never,
    }
}

fn previews(content: &MediaPreviewConfigEventContent) -> MediaPreviews {
    MediaPreviews {
        show: content
            .media_previews
            .as_ref()
            .map(shows)
            .unwrap_or_default(),
        of_invites: matches!(content.invite_avatars, None | Some(InviteAvatars::On)),
    }
}

/// Whether pictures wait for the user in a room, as the store has it: for
/// where nothing follows what the user allows.
pub(crate) async fn hides_pictures_in(room: &Room) -> bool {
    let kept = room
        .client()
        .account()
        .get_media_preview_config_event_content()
        .await;
    let allowed = Allowed {
        previews: kept
            .ok()
            .flatten()
            .as_ref()
            .map(previews)
            .unwrap_or_default(),
        ..Default::default()
    };
    allowed.hides_pictures(is_private(room), room_previews(room).await)
}

/// Whether pictures show in a room, where the user chose that for it.
pub(crate) async fn room_previews(room: &Room) -> Option<ShowPictures> {
    let kept = room
        .account_data_static::<MediaPreviewConfigEventContent>()
        .await;
    match kept {
        Ok(kept) => {
            let content = kept?.deserialize().ok()?.content;
            content.media_previews.as_ref().map(shows)
        }
        Err(e) => {
            log::debug!("which pictures show in {}: {e}", room.room_id());
            None
        }
    }
}

/// Chooses whether pictures show in a room, or lets the choice for all
/// rooms count there again.
pub(crate) async fn set_room_previews(room: &Room, show: Option<ShowPictures>) -> Result<()> {
    let content = MediaPreviewConfigEventContent::new().media_previews(show.map(policy));
    room.set_account_data(content)
        .await
        .into_anyhow()
        .context("changing which pictures show here")?;
    Ok(())
}

fn policy(show: ShowPictures) -> Previews {
    match show {
        ShowPictures::Always => Previews::On,
        ShowPictures::InPrivateRooms => Previews::Private,
        ShowPictures::Never => Previews::Off,
    }
}

/// Follows what the user allows, and tells the UI now and when it changes.
pub(crate) async fn follow(client: &Client, events: EventSink) -> watch::Receiver<Allowed> {
    let account = client.account();
    let filters = client.observe_events::<GlobalAccountDataEvent<InviteFiltersEventContent>, ()>();
    let mut allowed = Allowed::default();
    let known = account.account_data::<InviteFiltersEventContent>().await;
    if let Some(known) = known.ok().flatten().and_then(|raw| raw.deserialize().ok()) {
        allowed.filters = known;
    }
    let everyone = match account.observe_invite_permission_config().await {
        Ok((known, changes)) => {
            allowed.nobody = known.is_some_and(|content| refuses_all(&content));
            Some(changes)
        }
        Err(e) => {
            log::warn!("who may invite the user: {e}");
            None
        }
    };
    let pictures = match account.observe_media_preview_config().await {
        Ok((known, changes)) => {
            allowed.previews = known.as_ref().map(previews).unwrap_or_default();
            Some(changes)
        }
        Err(e) => {
            log::warn!("which pictures to show: {e}");
            None
        }
    };
    let mut lists = policies::follow(client).await;
    allowed.lists = lists.borrow_and_update().clone();
    events.send(AccountEvent::InviteRules(allowed.rules()));
    events.send(AccountEvent::MediaPreviews(allowed.previews));
    events.send(AccountEvent::PolicyLists(allowed.lists.describe()));
    let (tx, rx) = watch::channel(allowed);
    let client = client.clone();
    caelum_core::rt::spawn(async move {
        let mut filter_changes = filters.subscribe();
        let mut everyone = std::pin::pin!(futures_util::stream::iter(everyone).flatten());
        let mut pictures = std::pin::pin!(futures_util::stream::iter(pictures).flatten());
        // May wait for the network.
        let mut support = std::pin::pin!(can_refuse_all(&client));
        let mut asked = false;
        loop {
            tokio::select! {
                () = tx.closed() => break,
                can = &mut support, if !asked => {
                    asked = true;
                    tx.send_modify(|allowed| allowed.can_refuse_all = can);
                }
                Some((event, ())) = filter_changes.next() => {
                    tx.send_modify(|allowed| allowed.filters = event.content);
                }
                Some(content) = everyone.next() => {
                    tx.send_modify(|allowed| allowed.nobody = refuses_all(&content));
                }
                Some(content) = pictures.next() => {
                    tx.send_modify(|allowed| allowed.previews = previews(&content));
                }
                Ok(()) = lists.changed() => {
                    let followed = lists.borrow_and_update().clone();
                    events.send(AccountEvent::PolicyLists(followed.describe()));
                    tx.send_modify(|allowed| allowed.lists = followed);
                }
            }
            let allowed = tx.borrow();
            events.send(AccountEvent::InviteRules(allowed.rules()));
            events.send(AccountEvent::MediaPreviews(allowed.previews));
        }
    });
    rx
}

fn refuses_all(content: &InvitePermissionConfigEventContent) -> bool {
    content.default_action == Some(InvitePermissionAction::Block)
}

async fn can_refuse_all(client: &Client) -> bool {
    match client.supported_versions().await {
        Ok(supported) => {
            supported.versions.contains(&MatrixVersion::V1_18)
                || supported.features.contains(&FeatureFlag::from(REFUSES_ALL))
        }
        Err(e) => {
            log::warn!("whether the server refuses invitations: {e}");
            false
        }
    }
}

/// Has the server refuse the invitations of everyone, or no longer.
pub(crate) async fn refuse_all_invites(client: &Client, refuse: bool) -> Result<()> {
    let mut content = InvitePermissionConfigEventContent::new();
    content.default_action = refuse.then_some(InvitePermissionAction::Block);
    client
        .account()
        .set_invite_permission_config(content)
        .await
        .into_anyhow()
        .context("changing who can invite you")
}

/// Refuses the invitations of a person or a server, always takes them, or
/// treats them as all others.
pub(crate) async fn filter_invites(
    client: &Client,
    from: &str,
    filter: Option<InviteFilter>,
) -> Result<()> {
    let account = client.account();
    // As the server has it: another device may have just changed it.
    let mut filters = account
        .fetch_account_data_static::<InviteFiltersEventContent>()
        .await
        .into_anyhow()
        .context("reading who can invite you")?
        .map(|raw| raw.deserialize())
        .transpose()?
        .unwrap_or_default();
    filters.set(from.trim(), filter)?;
    account
        .set_account_data(filters)
        .await
        .into_anyhow()
        .context("changing who can invite you")?;
    Ok(())
}

/// Chooses which pictures show before the user asks for them.
pub(crate) async fn set_previews(client: &Client, chosen: MediaPreviews) -> Result<()> {
    let changing = "changing which pictures show";
    let account = client.account();
    // As the server has it, with what other clients keep there.
    let kept = account.fetch_media_preview_config_event_content().await;
    let mut content = kept.into_anyhow().context(changing)?.unwrap_or_default();
    content.media_previews = Some(policy(chosen.show));
    content.invite_avatars = Some(match chosen.of_invites {
        true => InviteAvatars::On,
        false => InviteAvatars::Off,
    });
    // Other clients write it under its unstable name still, and read the
    // stable one first.
    let stable = account
        .fetch_account_data_static::<MediaPreviewConfigEventContent>()
        .await
        .into_anyhow()
        .context(changing)?
        .is_some();
    account
        .set_account_data(UnstableMediaPreviewConfigEventContent::from(
            content.clone(),
        ))
        .await
        .into_anyhow()
        .context(changing)?;
    if stable {
        account
            .set_account_data(content)
            .await
            .into_anyhow()
            .context(changing)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refuses(filters: &InviteFiltersEventContent, inviter: &str) -> bool {
        filters.refuses(<&UserId>::try_from(inviter).unwrap()) == Some(true)
    }

    #[test]
    fn the_first_list_with_the_inviter_decides() {
        let filters: InviteFiltersEventContent = serde_json::from_str(
            r#"{
                "allowed_users": ["@friend:spam.example"],
                "blocked_users": ["@pest:*"],
                "ignored_servers": ["*.spam.example", "spam.example"],
                "blocked_servers": ["b?d.example"]
            }"#,
        )
        .unwrap();
        for (inviter, refused) in [
            ("@friend:spam.example", false),
            ("@someone:spam.example", true),
            ("@someone:mail.spam.example", true),
            ("@someone:notspam.example", false),
            ("@pest:good.example", true),
            ("@someone:bad.example:8448", true),
            ("@someone:good.example", false),
        ] {
            assert_eq!(refuses(&filters, inviter), refused, "{inviter}");
        }
        let off = InviteFiltersEventContent {
            enabled: false,
            ..filters
        };
        assert!(!refuses(&off, "@pest:good.example"));
        assert!(off.refused().is_empty());
    }

    #[test]
    fn whom_the_user_names_comes_before_the_lists() {
        let banned = [
            ("server", "spam.example"),
            ("user", "@pest:good.example"),
            ("room", "!den:good.example"),
        ];
        let filters = r#"{ "allowed_users": ["@friend:spam.example"] }"#;
        let allowed = Allowed {
            filters: serde_json::from_str(filters).unwrap(),
            lists: Arc::new(policies::tests::banning(&banned)),
            ..Default::default()
        };
        for (room, inviter, refused) in [
            ("!a:good.example", "@friend:spam.example", false),
            ("!a:good.example", "@someone:spam.example", true),
            ("!a:good.example", "@pest:good.example", true),
            ("!a:good.example", "@someone:good.example", false),
            ("!den:good.example", "@friend:spam.example", true),
        ] {
            let room = <&RoomId>::try_from(room).unwrap();
            let refuses = allowed.refuses(room, Some(inviter));
            assert_eq!(refuses, refused, "{inviter} to {room}");
        }
    }

    #[test]
    fn refusing_keeps_what_other_clients_wrote() {
        let mut filters: InviteFiltersEventContent = serde_json::from_str(
            r#"{ "enabled": false, "allowed_users": ["@a:b.example"], "colour": "blue" }"#,
        )
        .unwrap();
        let block = Some(InviteFilter::Block);
        filters.set("@a:b.example", block).unwrap();
        filters.set("b.example", block).unwrap();
        filters.set("b.example", block).unwrap();
        assert_eq!(filters.refused(), ["@a:b.example", "b.example"]);
        assert!(filters.allowed().is_empty());
        filters.set("@a:b.example", None).unwrap();
        let written = serde_json::to_value(&filters).unwrap();
        assert_eq!(written["colour"], "blue");
        assert_eq!(written["enabled"], true);
        assert_eq!(written["blocked_users"], serde_json::json!([]));
        assert!(!refuses(&filters, "@a:c.example"));
        assert!(filters.set("not an address", block).is_err());
    }

    #[test]
    fn an_exception_is_made_for_someone_on_a_blocked_server() {
        let mut filters = InviteFiltersEventContent::default();
        filters.set("b.example", Some(InviteFilter::Block)).unwrap();
        for wanted in ["@a:b.example", "@a:b.example", "c.example"] {
            filters.set(wanted, Some(InviteFilter::Allow)).unwrap();
        }
        assert_eq!(filters.allowed(), ["@a:b.example", "c.example"]);
        let named = |from: &str| filters.refuses(<&UserId>::try_from(from).unwrap());
        assert_eq!(named("@a:b.example"), Some(false));
        assert_eq!(named("@d:b.example"), Some(true));
        assert_eq!(named("@a:c.example"), Some(false));
        assert_eq!(named("@a:e.example"), None);
        // Who is blocked is no longer an exception.
        filters
            .set("@a:b.example", Some(InviteFilter::Block))
            .unwrap();
        assert_eq!(filters.allowed(), ["c.example"]);
        filters.set("c.example", None).unwrap();
        assert!(filters.allowed().is_empty());
    }

    #[test]
    fn a_rooms_own_choice_of_pictures_comes_first() {
        let chosen = |config: serde_json::Value| {
            let previews = previews(&serde_json::from_value(config).unwrap());
            Allowed {
                previews,
                ..Default::default()
            }
        };
        let hides = |allowed: &Allowed, here| {
            [true, false].map(|private| allowed.hides_pictures(private, here))
        };
        let unset = chosen(serde_json::json!({}));
        assert_eq!(hides(&unset, None), [false, false]);
        assert_eq!(hides(&unset, Some(ShowPictures::Never)), [true, true]);
        let private = chosen(serde_json::json!({ "media_previews": "private" }));
        assert_eq!(hides(&private, None), [false, true]);
        assert_eq!(hides(&private, Some(ShowPictures::Always)), [false, false]);
        assert!(private.pictures_of_invites());
        // What only later clients know hides them.
        let later = chosen(serde_json::json!({
            "media_previews": "friends", "invite_avatars": "friends",
        }));
        assert_eq!(hides(&later, None), [true, true]);
        assert!(!later.pictures_of_invites());
    }

    #[test]
    fn patterns_match_as_shells_do() {
        for (pattern, text, fits) in [
            ("*", "", true),
            ("a*c", "abbc", true),
            ("a*c", "abcd", false),
            ("a?c", "abc", true),
            ("a?c", "ac", false),
            ("*a*b", "xaxabab", true),
            ("abc", "abc", true),
            ("ab", "abc", false),
        ] {
            assert_eq!(matches(pattern, text), fits, "{pattern} {text}");
        }
    }
}
