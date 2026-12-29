// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What people say about themselves: their availability, and the status
//! (MSC4426) and time zone (MSC4175) in their profile.
//!
//! A status is kept in the profile, where it stays until its owner changes
//! it, and goes with the availability too: servers do not pass on the one in
//! the profile yet, and older apps know no other.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context as _, Result, bail};
use caelum_core::{AccountEvent, OwnPresence, Presence};
use matrix_sdk::Client;
use matrix_sdk::ruma::presence::PresenceState;
use matrix_sdk::ruma::profile::{
    Call, CallProfileField, ProfileFieldName, ProfileFieldValue, Status, StatusProfileField,
    TimeZone, UserProfile,
};
use matrix_sdk::ruma::{OwnedUserId, UserId};
use tokio::sync::mpsc::UnboundedSender;
use web_time::{Duration, Instant};

use crate::Session;
use crate::error::SdkResult as _;
use crate::server::{News, Server};

/// The emoji of a status that has none: the profile's must have one. It does
/// not show here.
const NO_EMOJI: &str = "💬";

/// Shows for people who are in a call and have no status.
const IN_CALL: &str = "📞 In a call";

/// How long the text and the emoji of a status can be, in bytes.
const TEXT_LIMIT: usize = 256;
const EMOJI_LIMIT: usize = 32;

/// Someone may have been in a call for this long. After that, it rather is
/// that their app did not get to say it ended.
const LONGEST_CALL: Duration = Duration::from_secs(24 * 60 * 60);

/// How long what people say is gathered before it is handed on: each time,
/// the whole conversation list is sent again.
const GATHER: Duration = Duration::from_secs(1);

/// What a person says about themselves.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Person {
    /// `None` where the server does not share it.
    pub availability: Option<Availability>,
    pub profile: Profile,
}

/// How available a person is, with the message their app sent along.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Availability {
    pub presence: Presence,
    message: Option<String>,
}

/// What a profile has beside the name and the picture.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Profile {
    /// Starts with its emoji, if it has one.
    status: Option<String>,
    in_call: bool,
    /// As the IANA names it.
    pub time_zone: Option<String>,
}

/// Something learned about a person.
#[derive(Debug)]
pub(crate) enum Found {
    Availability(Option<Availability>),
    /// With when it was asked for.
    Profile(Profile, Instant),
}

pub(crate) type FoundPeople = Vec<(OwnedUserId, Found)>;

impl Person {
    /// What they are up to: what they say, before what their app does.
    pub(crate) fn status(&self) -> Option<&str> {
        let call = self.profile.in_call.then_some(IN_CALL);
        let status = self.profile.status.as_deref();
        status.or(call).or(self.message())
    }

    /// What they say they are up to.
    fn said(&self) -> Option<&str> {
        self.profile.status.as_deref().or(self.message())
    }

    fn message(&self) -> Option<&str> {
        self.availability.as_ref()?.message.as_deref()
    }

    /// Takes in what was found. Says whether that was news.
    pub(crate) fn learn(&mut self, found: Found) -> bool {
        match found {
            Found::Availability(now) => {
                std::mem::replace(&mut self.availability, now.clone()) != now
            }
            Found::Profile(now, _) => std::mem::replace(&mut self.profile, now.clone()) != now,
        }
    }
}

impl Profile {
    fn read(profile: &UserProfile) -> Self {
        let status = profile.get_static::<Status>().ok().flatten();
        let call = profile.get_static::<Call>().ok().flatten();
        let going_on = |call: CallProfileField| {
            call.call_joined_ts.is_none_or(|joined| {
                let joined = joined.to_system_time();
                joined.is_none_or(|t| t.elapsed().is_ok_and(|passed| passed < LONGEST_CALL))
            })
        };
        Self {
            status: status.as_ref().and_then(shown),
            in_call: call.is_some_and(going_on),
            time_zone: profile.get_static::<TimeZone>().ok().flatten(),
        }
    }
}

/// A status as one line: its emoji, if it is one, and its text.
fn shown(status: &StatusProfileField) -> Option<String> {
    let text: String = status.text.chars().take(TEXT_LIMIT).collect();
    let text = one_line(&text);
    let emoji = status.emoji.trim();
    let emoji = Some(emoji).filter(|e| *e != NO_EMOJI && emojis::get(e).is_some());
    let parts: Vec<&str> = emoji
        .into_iter()
        .chain((!text.is_empty()).then_some(text.as_str()))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn one_line(text: &str) -> String {
    let words = text.split(|c: char| c.is_whitespace() || c.is_control());
    words
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A status as the user typed it, for their profile: an emoji at the start
/// becomes its emoji.
fn typed(status: &str) -> Result<StatusProfileField> {
    let status = one_line(status);
    let ends = status.char_indices().map(|(at, c)| at + c.len_utf8());
    let emoji = ends
        .take_while(|end| *end <= EMOJI_LIMIT)
        .filter(|end| emojis::get(&status[..*end]).is_some())
        .last()
        .unwrap_or(0);
    let (emoji, text) = status.split_at(emoji);
    if text.len() > TEXT_LIMIT {
        bail!("your status is too long");
    }
    let emoji = if emoji.is_empty() { NO_EMOJI } else { emoji };
    Ok(StatusProfileField::new(
        text.trim().to_owned(),
        emoji.to_owned(),
    ))
}

/// Matrix's presence states as the UI shows them. Matrix has no "busy":
/// that is away with a status message.
fn presence(state: &PresenceState) -> Presence {
    match state {
        PresenceState::Online => Presence::Online,
        PresenceState::Unavailable => Presence::Away,
        _ => Presence::Offline,
    }
}

fn presence_state(presence: Presence) -> PresenceState {
    match presence {
        Presence::Online => PresenceState::Online,
        Presence::Away | Presence::Busy => PresenceState::Unavailable,
        Presence::Offline => PresenceState::Offline,
    }
}

async fn fetch_availability(client: &Client, user: &UserId) -> Option<Availability> {
    match client.fetch_presence(user).await {
        Ok(response) => Some(Availability {
            presence: presence(&response.presence),
            message: response.status_msg.filter(|s| !s.trim().is_empty()),
        }),
        Err(e) => {
            log::debug!("presence of {user}: {e}");
            None
        }
    }
}

/// Whether the user can set `field` in their profile.
pub(crate) async fn can_set(client: &Client, field: ProfileFieldName) -> Result<bool> {
    let fields = client.homeserver_capabilities();
    let fields = fields.extended_profile_fields().await.into_anyhow()?;
    Ok(fields.can_set_field(&field))
}

/// Whose profiles to ask for: none where the server has nothing more in them
/// than names and pictures.
async fn with_profiles(client: &Client, users: &[OwnedUserId], again: bool) -> Vec<OwnedUserId> {
    let fields = client.homeserver_capabilities();
    let fields = fields.extended_profile_fields().await;
    if !fields.is_ok_and(|fields| fields.enabled) {
        return Vec::new();
    }
    if !again {
        return users.to_vec();
    }
    let synced = client.is_global_profile_sync_enabled().await;
    let synced = synced.unwrap_or_default();
    let own = client.user_id().map(|own| own.server_name().to_owned());
    let mut asked = Vec::new();
    for user in users {
        // The server asks others for theirs each time, which is too much for
        // what seldom changes.
        if Some(user.server_name()) != own.as_deref() {
            continue;
        }
        // The sync brings those of the people who share a room with the user.
        let known = client.state_store().get_global_profile(user).await;
        if !synced || !matches!(known, Ok(Some(_))) {
            asked.push(user.clone());
        }
    }
    asked
}

/// Asks what `users` say about themselves, a few at a time, and hands it to
/// the session, together where it comes at about the same time. The user's
/// own availability is not asked for `again`: the server's idea of it only
/// follows what their devices do.
pub(crate) fn ask(
    client: Client,
    users: Vec<OwnedUserId>,
    again: bool,
    found: UnboundedSender<FoundPeople>,
) {
    caelum_core::rt::spawn(async move {
        use futures_util::StreamExt as _;
        let profiles = with_profiles(&client, &users, again).await;
        let own = client.user_id().map(ToOwned::to_owned);
        let availability = users
            .into_iter()
            .filter(|user| !again || Some(user) != own.as_ref())
            .map(|user| (user, false));
        let profiles = profiles.into_iter().map(|user| (user, true));
        let mut answers = futures_util::stream::iter(availability.chain(profiles))
            .map(|(user, profile)| {
                let client = client.clone();
                async move {
                    let asked = Instant::now();
                    if !profile {
                        let now = fetch_availability(&client, &user).await;
                        return Some((user, Found::Availability(now)));
                    }
                    match client.account().fetch_user_profile_of(&user).await {
                        Ok(answer) => {
                            let profile = Profile::read(&answer.data);
                            Some((user, Found::Profile(profile, asked)))
                        }
                        Err(e) => {
                            log::debug!("profile of {user}: {e}");
                            None
                        }
                    }
                }
            })
            .buffer_unordered(4);
        let mut gathered = Vec::new();
        let mut handed = Instant::now();
        while let Some(answer) = answers.next().await {
            gathered.extend(answer);
            if handed.elapsed() >= GATHER {
                if found.send(std::mem::take(&mut gathered)).is_err() {
                    return;
                }
                handed = Instant::now();
            }
        }
        if !gathered.is_empty() {
            let _ = found.send(gathered);
        }
    });
}

/// The profiles of `users` as the sync brought them (MSC4262).
pub(crate) async fn synced(
    client: &Client,
    users: impl Iterator<Item = OwnedUserId>,
) -> FoundPeople {
    let mut found = Vec::new();
    for user in users {
        let profile = client.state_store().get_global_profile(&user).await;
        if let Ok(Some(profile)) = profile {
            let profile = Profile::read(&profile);
            found.push((user, Found::Profile(profile, Instant::now())));
        }
    }
    found
}

/// What the user says about themselves, which both the session and what it
/// asks of the server take in.
#[derive(Clone, Default)]
pub(crate) struct Own(Arc<Mutex<OwnState>>);

#[derive(Default)]
struct OwnState {
    person: Person,
    /// When they last changed their profile here.
    changed: Option<Instant>,
}

impl Own {
    fn lock(&self) -> MutexGuard<'_, OwnState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The user changed their profile.
    fn change(&self, change: impl FnOnce(&mut Profile)) {
        let mut own = self.lock();
        own.changed = Some(Instant::now());
        change(&mut own.person.profile);
    }

    /// Takes in what the server has for the user. Says whether that was news,
    /// or `None` if it is out of date.
    fn learn(&self, found: Found) -> Option<bool> {
        let mut own = self.lock();
        if let Found::Profile(_, asked) = &found
            // Asked before the user changed it: that is not what it says now.
            && own.changed.is_some_and(|changed| changed > *asked)
        {
            return None;
        }
        Some(own.person.learn(found))
    }

    fn time_zone(&self) -> Option<String> {
        self.lock().person.profile.time_zone.clone()
    }
}

impl Session {
    /// Asks again what `users` say about themselves.
    pub(crate) fn ask_again(&self, users: &HashSet<OwnedUserId>) {
        let own = self.client.user_id().map(ToOwned::to_owned);
        let users = users.iter().cloned().chain(own).collect();
        ask(
            self.client.clone(),
            users,
            true,
            self.found_people.0.clone(),
        );
    }

    /// Takes in what the server has for the user, and tells the UI.
    pub(crate) fn learn_own(&mut self, found: Found) {
        let profile = matches!(found, Found::Profile(..));
        let Some(news) = self.server.own.learn(found) else {
            return;
        };
        if news {
            self.server.tell_own_presence();
        }
        if profile {
            self.follow_time_zone();
            let shares = !self.settings.hides_calls;
            self.errand(|server| async move {
                server.tell_time_zone().await;
                server.tell_shares_calls(shares).await;
                Ok(())
            });
        }
    }

    /// Lets the user's profile say when they are in a call, or no longer.
    pub(crate) fn share_calls(&mut self, share: bool) -> Result<()> {
        self.settings.hides_calls = !share;
        self.save_settings()?;
        self.in_call.share(share);
        self.errand(move |server| async move {
            server.tell_shares_calls(share).await;
            Ok(())
        });
        Ok(())
    }

    /// Remembers which time zone this device put in the user's profile.
    pub(crate) fn shared_time_zone(&mut self, zone: Option<String>) -> Result<()> {
        self.settings.time_zone = zone;
        self.save_settings()
    }

    /// Changes the time zone in the profile once the device that put it there
    /// is in another. Another device's stays: they may be in two places.
    fn follow_time_zone(&mut self) {
        let Some(shared) = &self.settings.time_zone else {
            return;
        };
        if self.server.own.time_zone().is_none() {
            // The user took it out on another device.
            if let Err(e) = self.shared_time_zone(None) {
                log::warn!("time zone: {e:#}");
            }
            return;
        }
        if iana_time_zone::get_timezone().is_ok_and(|zone| zone != *shared) {
            self.errand(|server| async move {
                if let Err(e) = server.share_time_zone(true).await {
                    log::info!("time zone: {e:#}");
                }
                Ok(())
            });
        }
    }
}

impl Server {
    /// [`can_set`], as far as is known.
    async fn can_set(&self, field: ProfileFieldName) -> bool {
        can_set(&self.client, field).await.unwrap_or(false)
    }

    fn tell_own_presence(&self) {
        let own = self.own.lock();
        let presence = own.person.availability.as_ref().map(|a| a.presence);
        self.events.send(AccountEvent::OwnPresence(OwnPresence {
            // Where the server does not say, the user is here.
            presence: presence.unwrap_or(Presence::Online),
            status: own.person.said().map(ToOwned::to_owned),
        }));
    }

    async fn tell_time_zone(&self) {
        if self.can_set(ProfileFieldName::TimeZone).await {
            self.events
                .send(AccountEvent::TimeZone(self.own.time_zone()));
        }
    }

    async fn tell_shares_calls(&self, shares: bool) {
        if self.can_set(ProfileFieldName::Call).await {
            self.events.send(AccountEvent::SharesCalls(shares));
        }
    }

    pub(crate) async fn set_presence(&self, wanted: OwnPresence) -> Result<()> {
        let mut status = wanted.status.filter(|s| !s.trim().is_empty());
        let changes = status != self.own.lock().person.profile.status;
        if changes && self.can_set(ProfileFieldName::Status).await {
            let account = self.client.account();
            let field = status.as_deref().map(typed).transpose()?;
            status = field.as_ref().and_then(shown);
            let set = match field {
                Some(field) => {
                    let field = ProfileFieldValue::Status(field);
                    account.set_profile_field(field).await
                }
                None => account.clear_status().await,
            };
            set.into_anyhow().context("setting your status")?;
            self.own.change(|profile| profile.status = status.clone());
        }
        self.client
            .set_presence(presence_state(wanted.presence), status.clone(), true)
            .await
            .into_anyhow()
            .context("setting your availability")?;
        self.own.lock().person.availability = Some(Availability {
            presence: wanted.presence,
            message: status,
        });
        self.tell_own_presence();
        Ok(())
    }

    /// Puts the time zone of this device in the user's profile, or takes the
    /// one there out.
    pub(crate) async fn share_time_zone(&self, share: bool) -> Result<()> {
        let account = self.client.account();
        let zone = match share {
            true => Some(iana_time_zone::get_timezone().context("finding your time zone")?),
            false => None,
        };
        let set = match zone.clone() {
            Some(zone) => {
                let field = ProfileFieldValue::TimeZone(zone);
                account.set_profile_field(field).await
            }
            None => {
                account
                    .delete_profile_field(ProfileFieldName::TimeZone)
                    .await
            }
        };
        set.into_anyhow().context("changing your time zone")?;
        self.own.change(|profile| profile.time_zone = zone.clone());
        self.tell(News::SharedTimeZone(zone));
        self.tell_time_zone().await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use matrix_sdk::ruma::MilliSecondsSinceUnixEpoch;
    use serde_json::json;

    fn profile(json: serde_json::Value) -> Profile {
        Profile::read(&serde_json::from_value(json).unwrap())
    }

    #[test]
    fn an_emoji_at_the_start_is_the_emoji_of_a_status() {
        for (status, emoji, text) in [
            ("🌴 On holiday", "🌴", "On holiday"),
            ("🧑‍💻Busy  with\nwork", "🧑‍💻", "Busy with work"),
            ("❤️ gardens", "❤️", "gardens"),
            ("🌴", "🌴", ""),
            ("2 weeks off 🌴", NO_EMOJI, "2 weeks off 🌴"),
        ] {
            let typed = typed(status).unwrap();
            assert_eq!((typed.emoji.as_str(), typed.text.as_str()), (emoji, text));
        }
        assert_eq!(
            shown(&typed("🌴On holiday").unwrap()).unwrap(),
            "🌴 On holiday"
        );
        assert_eq!(shown(&typed("At lunch").unwrap()).unwrap(), "At lunch");
        assert!(typed(&"long ".repeat(60)).is_err());
    }

    #[test]
    fn a_status_shows_in_one_line_with_a_real_emoji() {
        let status = |emoji: &str, text: &str| {
            profile(json!({ "org.matrix.msc4426.status": { "emoji": emoji, "text": text } })).status
        };
        assert_eq!(status("🌴", "On\n\nholiday").unwrap(), "🌴 On holiday");
        assert_eq!(status("Admin", "Away").unwrap(), "Away");
        assert_eq!(status("🌴", " ").unwrap(), "🌴");
        assert_eq!(status(NO_EMOJI, ""), None);
        assert_eq!(
            profile(json!({ "org.matrix.msc4426.status": "Away" })).status,
            None
        );
    }

    #[test]
    fn a_call_shows_while_it_may_last_and_nothing_else_is_said() {
        let now = u64::from(MilliSecondsSinceUnixEpoch::now().get()) / 1000;
        let call = |joined: u64| json!({ "call_joined_ts": joined });
        let status = json!({ "emoji": "🌴", "text": "Away" });
        let said = |profile_json| {
            let mut person = Person::default();
            person.learn(Found::Profile(profile(profile_json), Instant::now()));
            // It is no status, which the user could change.
            assert_eq!(person.said(), person.profile.status.as_deref());
            person.status().map(ToOwned::to_owned)
        };
        let in_call = Some("📞 In a call".to_owned());
        assert_eq!(
            said(json!({ "org.matrix.msc4426.call": call(now - 60) })),
            in_call
        );
        assert_eq!(said(json!({ "org.matrix.msc4426.call": {} })), in_call);
        assert_eq!(
            said(json!({ "org.matrix.msc4426.call": call(now - 100_000) })),
            None
        );
        assert_eq!(
            said(json!({
                "org.matrix.msc4426.call": call(now - 60),
                "org.matrix.msc4426.status": status,
            }))
            .unwrap(),
            "🌴 Away"
        );
    }

    #[test]
    fn the_status_in_the_profile_comes_first() {
        let mut person = Person::default();
        assert!(person.learn(Found::Availability(Some(Availability {
            presence: Presence::Online,
            message: Some("At lunch".into()),
        }))));
        assert_eq!(person.status().unwrap(), "At lunch");
        let new = profile(json!({
            "org.matrix.msc4426.status": { "emoji": "🌴", "text": "Away" },
            "m.tz": "Europe/Paris",
        }));
        assert!(person.learn(Found::Profile(new.clone(), Instant::now())));
        assert!(!person.learn(Found::Profile(new, Instant::now())));
        assert_eq!(person.status().unwrap(), "🌴 Away");
        assert_eq!(person.profile.time_zone.as_deref(), Some("Europe/Paris"));
        person.learn(Found::Availability(None));
        assert_eq!(person.status().unwrap(), "🌴 Away");
    }
}
