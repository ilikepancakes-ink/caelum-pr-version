// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What people the user may not know can do: invite the user (MSC4380 and
//! MSC4155), and show them pictures they did not ask for (MSC4278). All of it
//! is in the account data, so it holds on the user's other devices too.

use std::collections::BTreeMap;

use anyhow::{Context as _, Result, bail};
use caelum_core::{AccountEvent, EventSink, InviteRules, MediaPreviews, ShowPictures};
use futures_util::StreamExt as _;
use matrix_sdk::Client;
use matrix_sdk::ruma::api::{FeatureFlag, MatrixVersion};
use matrix_sdk::ruma::events::GlobalAccountDataEvent;
use matrix_sdk::ruma::events::invite_permission_config::{
    InvitePermissionAction, InvitePermissionConfigEventContent,
};
use matrix_sdk::ruma::events::macros::EventContent;
use matrix_sdk::ruma::events::media_preview_config::{
    InviteAvatars, MediaPreviewConfigEventContent, MediaPreviews as Previews,
};
use matrix_sdk::ruma::{ServerName, UserId};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::error::SdkResult as _;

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
    /// list that has them, or their server, decides.
    fn refuses(&self, inviter: &UserId) -> bool {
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
        self.enabled
            && lists
                .into_iter()
                .find(|(list, what, _)| has(list, what))
                .is_some_and(|(_, _, refused)| refused)
    }

    /// Refuses invitations from a person or a server, or takes them again.
    fn set(&mut self, from: &str, refuse: bool) -> Result<()> {
        let user = from.starts_with('@');
        let valid = match user {
            true => <&UserId>::try_from(from).is_ok(),
            false => <&ServerName>::try_from(from).is_ok(),
        };
        // What another client put there can always be taken out.
        if refuse && !valid {
            bail!("enter a user ID like @someone:example.org, or a server like example.org");
        }
        let (blocked, others) = match user {
            true => (
                &mut self.blocked_users,
                [&mut self.ignored_users, &mut self.allowed_users],
            ),
            false => (
                &mut self.blocked_servers,
                [&mut self.ignored_servers, &mut self.allowed_servers],
            ),
        };
        blocked.retain(|entry| entry != from);
        for list in others {
            list.retain(|entry| entry != from);
        }
        if refuse {
            blocked.push(from.to_owned());
            // The lists would do nothing otherwise.
            self.enabled = true;
        }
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
}

/// Whether `text` fits a pattern in which `*` stands for any text and `?` for
/// any character.
fn matches(pattern: &str, text: &str) -> bool {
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
}

impl Allowed {
    /// Whether an invitation from this address stays out of sight.
    pub(crate) fn refuses(&self, inviter: Option<&str>) -> bool {
        inviter
            .and_then(|inviter| <&UserId>::try_from(inviter).ok())
            .is_some_and(|inviter| self.filters.refuses(inviter))
    }

    /// Whether the pictures of rooms the user is invited to show.
    pub(crate) fn pictures_of_invites(&self) -> bool {
        self.previews.of_invites
    }

    /// Whether pictures wait for the user in a room that anyone can join, if
    /// `public`, or in one of which that is not known yet.
    pub(crate) fn hides_pictures(&self, public: Option<bool>) -> bool {
        match self.previews.show {
            ShowPictures::Always => false,
            ShowPictures::InPrivateRooms => public != Some(false),
            ShowPictures::Never => true,
        }
    }

    fn rules(&self) -> InviteRules {
        InviteRules {
            refuse_all: self.can_refuse_all.then_some(self.nobody),
            refused: self.filters.refused(),
        }
    }
}

fn previews(content: &MediaPreviewConfigEventContent) -> MediaPreviews {
    MediaPreviews {
        show: match content.media_previews {
            Some(Previews::Off) => ShowPictures::Never,
            Some(Previews::Private) => ShowPictures::InPrivateRooms,
            _ => ShowPictures::Always,
        },
        of_invites: content.invite_avatars != Some(InviteAvatars::Off),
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
    events.send(AccountEvent::InviteRules(allowed.rules()));
    events.send(AccountEvent::MediaPreviews(allowed.previews));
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

/// Refuses the invitations of a person or a server, or of everyone, or takes
/// them again.
pub(crate) async fn refuse_invites(
    client: &Client,
    from: Option<&str>,
    refuse: bool,
) -> Result<()> {
    let account = client.account();
    let Some(from) = from else {
        let mut content = InvitePermissionConfigEventContent::new();
        content.default_action = refuse.then_some(InvitePermissionAction::Block);
        return account
            .set_invite_permission_config(content)
            .await
            .into_anyhow()
            .context("changing who can invite you");
    };
    // As the server has it: another device may have just changed it.
    let mut filters = account
        .fetch_account_data_static::<InviteFiltersEventContent>()
        .await
        .into_anyhow()
        .context("reading who can invite you")?
        .map(|raw| raw.deserialize())
        .transpose()?
        .unwrap_or_default();
    filters.set(from.trim(), refuse)?;
    account
        .set_account_data(filters)
        .await
        .into_anyhow()
        .context("changing who can invite you")?;
    Ok(())
}

/// Chooses which pictures show before the user asks for them.
pub(crate) async fn set_previews(client: &Client, chosen: MediaPreviews) -> Result<()> {
    let account = client.account();
    let show = match chosen.show {
        ShowPictures::Always => Previews::On,
        ShowPictures::InPrivateRooms => Previews::Private,
        ShowPictures::Never => Previews::Off,
    };
    let invites = match chosen.of_invites {
        true => InviteAvatars::On,
        false => InviteAvatars::Off,
    };
    // One after the other: each keeps what the other set.
    account
        .set_media_previews_display_policy(show)
        .await
        .into_anyhow()
        .context("changing which pictures show")?;
    account
        .set_invite_avatars_display_policy(invites)
        .await
        .into_anyhow()
        .context("changing which pictures show")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refuses(filters: &InviteFiltersEventContent, inviter: &str) -> bool {
        filters.refuses(<&UserId>::try_from(inviter).unwrap())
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
    fn refusing_keeps_what_other_clients_wrote() {
        let mut filters: InviteFiltersEventContent = serde_json::from_str(
            r#"{ "enabled": false, "allowed_users": ["@a:b.example"], "colour": "blue" }"#,
        )
        .unwrap();
        filters.set("@a:b.example", true).unwrap();
        filters.set("b.example", true).unwrap();
        filters.set("b.example", true).unwrap();
        assert_eq!(filters.refused(), ["@a:b.example", "b.example"]);
        filters.set("@a:b.example", false).unwrap();
        let written = serde_json::to_value(&filters).unwrap();
        assert_eq!(written["colour"], "blue");
        assert_eq!(written["enabled"], true);
        assert_eq!(written["blocked_users"], serde_json::json!([]));
        assert!(!refuses(&filters, "@a:c.example"));
        assert!(filters.set("not an address", true).is_err());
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
