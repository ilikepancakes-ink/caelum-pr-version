// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Links to people, rooms and messages on Matrix: `matrix:` URIs (MSC2312)
//! and `https://matrix.to` links.
//!
//! ruma parses both too, but it refuses a link with a parameter it does not
//! know, and panics at some that anybody could put in a message.

use std::collections::BTreeMap;

use anyhow::Result;
use caelum_core::{ChatLink, ConversationId, FoundMessage, TimelineEvent};
use matrix_sdk::Room;
use matrix_sdk::deserialized_responses::SyncOrStrippedState;
use matrix_sdk::ruma::events::room::power_levels::UserPowerLevel;
use matrix_sdk::ruma::events::room::server_acl::RoomServerAclEventContent;
use matrix_sdk::ruma::{
    EventId, OwnedEventId, OwnedServerName, OwnedUserId, RoomAliasId, RoomId, RoomOrAliasId,
    ServerName, UserId, int,
};
use matrix_sdk_common::serde_helpers::extract_thread_root;

use crate::Session;

/// What `url` links to, if that is something on Matrix.
pub(crate) fn chat_link(url: &str) -> Option<ChatLink> {
    let (ids, query) = match without_prefix(url, "matrix:") {
        Some(uri) => {
            let uri = uri.split('#').next()?;
            let (path, query) = uri.split_once('?').unwrap_or((uri, ""));
            (ids_by_type(path)?, query)
        }
        None => {
            // What it links to is all in the fragment, whose own `#` before
            // an alias often is not encoded.
            let link = ["https://matrix.to/#/", "http://matrix.to/#/"]
                .iter()
                .find_map(|base| without_prefix(url, base))?;
            let (path, query) = link.split_once('?').unwrap_or((link, ""));
            let ids = path.split('/').filter(|id| !id.is_empty()).map(decoded);
            (ids.collect::<Option<_>>()?, query)
        }
    };
    let via = query
        .split('&')
        .filter_map(|parameter| parameter.strip_prefix("via="))
        .filter_map(decoded)
        .filter(|server| <&ServerName>::try_from(server.as_str()).is_ok())
        .collect();
    let room = |id: &str| <&RoomOrAliasId>::try_from(id).is_ok();
    match ids.as_slice() {
        [user] if <&UserId>::try_from(user.as_str()).is_ok() => {
            Some(ChatLink::Person(user.clone()))
        }
        [id] if room(id) => Some(ChatLink::Room {
            room: id.clone(),
            via,
            message: None,
        }),
        [id, message]
            if room(id)
                && message.starts_with('$')
                && <&EventId>::try_from(message.as_str()).is_ok() =>
        {
            Some(ChatLink::Room {
                room: id.clone(),
                via,
                message: Some(message.clone()),
            })
        }
        _ => None,
    }
}

/// The `https://matrix.to` link to a person, room or message: those open in
/// the browser too, where the system knows no app for `matrix:` ones.
pub(crate) fn link_to(to: &ChatLink) -> Option<String> {
    let uri = match to {
        ChatLink::Person(id) => <&UserId>::try_from(id.as_str()).ok()?.matrix_to_uri(),
        ChatLink::Room { room, via, message } => {
            let via = via
                .iter()
                .filter_map(|server| OwnedServerName::try_from(server.as_str()).ok());
            match (message, <&RoomId>::try_from(room.as_str())) {
                (Some(message), Ok(room)) => {
                    let message = OwnedEventId::try_from(message.as_str()).ok()?;
                    room.matrix_to_event_uri_via(message, via)
                }
                (None, Ok(room)) => room.matrix_to_uri_via(via),
                (None, Err(_)) => <&RoomAliasId>::try_from(room.as_str())
                    .ok()?
                    .matrix_to_uri(),
                // An alias may move to a room without the message.
                (Some(_), Err(_)) => return None,
            }
        }
    };
    Some(uri.to_string())
}

/// How many servers a link to a room names.
const NAMED_SERVERS: usize = 3;

/// The servers to name in links to a room the user is in, from the members
/// known so far. The SDK's `Room::route` does the same, but puts together all
/// there is to know about each member first.
pub(crate) async fn servers(room: &Room) -> Vec<String> {
    let members = room.joined_user_ids().await.unwrap_or_default();
    let levels = room.power_levels_or_default().await;
    let acl = room
        .get_state_event_static::<RoomServerAclEventContent>()
        .await
        .ok()
        .flatten()
        .and_then(|event| match event.deserialize().ok()? {
            SyncOrStrippedState::Sync(event) => Some(event.as_original()?.content.clone()),
            SyncOrStrippedState::Stripped(event) => Some(event.content),
        });
    route(
        &members,
        room.own_user_id().server_name(),
        |user| levels.for_user(user),
        |server| acl.as_ref().is_none_or(|acl| acl.is_allowed(server)),
    )
}

/// The servers that will know a room for longest, as the specification picks
/// them: that of the member with most power, who is the least likely to
/// leave, then those with most members. The user's own fills up, as not all
/// members may be known.
fn route(
    members: &[OwnedUserId],
    own: &ServerName,
    power: impl Fn(&UserId) -> UserPowerLevel,
    allowed: impl Fn(&ServerName) -> bool,
) -> Vec<String> {
    let lasts = |server: &ServerName| !server.is_ip_literal() && allowed(server);
    let mut most: Option<(UserPowerLevel, &ServerName)> = None;
    let mut counts: BTreeMap<&ServerName, usize> = BTreeMap::new();
    for member in members {
        let server = member.server_name();
        if !lasts(server) {
            continue;
        }
        *counts.entry(server).or_default() += 1;
        let power = power(member);
        if power >= int!(50) && most.is_none_or(|(known, _)| power > known) {
            most = Some((power, server));
        }
    }
    let mut largest: Vec<(&ServerName, usize)> = counts.into_iter().collect();
    largest.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let mut servers: Vec<&ServerName> = Vec::new();
    let known = largest.into_iter().map(|(server, _)| server);
    for server in most.map(|(_, server)| server).into_iter().chain(known) {
        if !servers.contains(&server) {
            servers.push(server);
        }
    }
    servers.truncate(NAMED_SERVERS);
    if servers.len() < NAMED_SERVERS && !servers.contains(&own) {
        servers.push(own);
    }
    servers.into_iter().map(ToString::to_string).collect()
}

/// The servers that the names of a room the user is not in tell of.
pub(crate) fn named(room: &RoomId, alias: Option<&str>) -> Vec<String> {
    let alias = alias.and_then(|alias| <&RoomAliasId>::try_from(alias).ok());
    let mut servers: Vec<String> = alias
        .map(|alias| alias.server_name())
        .into_iter()
        .chain(room.server_name())
        .map(ToString::to_string)
        .collect();
    servers.dedup();
    servers
}

impl Session {
    /// Answers `FindMessage`.
    pub(crate) fn locate_message(
        &self,
        conversation: ConversationId,
        message: String,
    ) -> Result<()> {
        let room = self.room(&conversation)?;
        let id = OwnedEventId::try_from(message.as_str())?;
        let events = self.ctx.events.clone();
        caelum_core::rt::spawn(async move {
            let result = match room.load_or_fetch_event(&id, None).await {
                Ok(event) => Ok(FoundMessage {
                    thread: extract_thread_root(event.raw()).map(|root| root.to_string()),
                    timestamp_ms: event
                        .raw()
                        .get_field("origin_server_ts")
                        .ok()
                        .flatten()
                        .unwrap_or_default(),
                }),
                Err(e) => {
                    log::debug!("looking for {id}: {e}");
                    Err(
                        "The server does not show you that message. It may be gone, \
                         or from before you joined."
                            .to_owned(),
                    )
                }
            };
            events.send(TimelineEvent::MessageFound {
                conversation,
                message,
                result,
            });
        });
        Ok(())
    }
}

/// The ids in the path of a `matrix:` URI, `r/room:example.org/e/event`,
/// with the signs that tell what they are.
fn ids_by_type(path: &str) -> Option<Vec<String>> {
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    if parts.len() % 2 != 0 {
        return None;
    }
    parts
        .chunks(2)
        .map(|pair| {
            let sign = match pair[0] {
                "u" | "user" => '@',
                "r" | "room" => '#',
                "roomid" => '!',
                "e" | "event" => '$',
                _ => return None,
            };
            Some(format!("{sign}{}", decoded(pair[1])?))
        })
        .collect()
}

/// `text` without `prefix`, which may be in capitals.
fn without_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let start = text.get(..prefix.len())?;
    start
        .eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// `text` with its percent-encoded bytes decoded, if that is text.
fn decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        rest = after;
        let digit = |at: usize| (*after.get(at)? as char).to_digit(16);
        match (first, digit(0), digit(1)) {
            (b'%', Some(high), Some(low)) => {
                bytes.push((high * 16 + low) as u8);
                rest = &after[2..];
            }
            _ => bytes.push(*first),
        }
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: &str) -> Option<ChatLink> {
        Some(ChatLink::Person(id.into()))
    }

    fn room(id: &str, via: &[&str], message: Option<&str>) -> Option<ChatLink> {
        Some(ChatLink::Room {
            room: id.into(),
            via: via.iter().map(|s| s.to_string()).collect(),
            message: message.map(Into::into),
        })
    }

    #[test]
    fn matrix_uris_name_people_rooms_and_messages() {
        assert_eq!(
            chat_link("matrix:u/ann:example.org"),
            person("@ann:example.org")
        );
        assert_eq!(
            chat_link("MATRIX:user/ann:example.org?action=chat"),
            person("@ann:example.org")
        );
        assert_eq!(
            chat_link("matrix:r/caf%C3%A9:example.org"),
            room("#café:example.org", &[], None)
        );
        assert_eq!(
            chat_link("matrix:roomid/abc:example.org/e/ev?via=a.example&action=join&via=b.example"),
            room("!abc:example.org", &["a.example", "b.example"], Some("$ev"))
        );
        // Newer rooms have no server in their id.
        assert_eq!(
            chat_link("matrix:roomid/31hneApxJ_1o-63DmFrpeqnkFfWppnzWso1JvH3ogLM?via=a.example"),
            room(
                "!31hneApxJ_1o-63DmFrpeqnkFfWppnzWso1JvH3ogLM",
                &["a.example"],
                None
            )
        );
    }

    #[test]
    fn matrix_to_links_are_read_encoded_or_not() {
        for link in [
            "https://matrix.to/#/@ann:example.org",
            "https://matrix.to/#/%40ann%3Aexample.org",
            "http://matrix.to/#/@ann:example.org/",
        ] {
            assert_eq!(chat_link(link), person("@ann:example.org"), "{link}");
        }
        for link in [
            "https://matrix.to/#/#room:example.org?utm=x&via=a.example",
            "https://matrix.to/#/%23room%3Aexample.org?via=a.example",
        ] {
            assert_eq!(
                chat_link(link),
                room("#room:example.org", &["a.example"], None),
                "{link}"
            );
        }
        assert_eq!(
            chat_link("https://matrix.to/#/!abc:example.org/$ev:example.org?via=a.example"),
            room("!abc:example.org", &["a.example"], Some("$ev:example.org"))
        );
    }

    #[test]
    fn links_made_here_lead_back() {
        let via = ["a.example".to_owned(), "b.example:8448".to_owned()];
        let id = ConversationId("!abc:example.org".into());
        let newer = ConversationId("!31hneApxJ_1o-63DmFrpeqnkFfWppnzWso1JvH3ogLM".into());
        for link in [
            ChatLink::Person("@ann:example.org".into()),
            ChatLink::Person("@a/b+c=d:example.org".into()),
            ChatLink::to_room(&id, Some("#café/50%:example.org"), &via),
            ChatLink::to_room(&id, None, &via),
            ChatLink::to_message(&newer, "$ev_-1", &via),
            ChatLink::to_message(&id, "$old/+x:example.org", &[]),
        ] {
            let url = link_to(&link).unwrap();
            assert!(url.starts_with("https://matrix.to/#/"), "{url}");
            assert_eq!(chat_link(&url), Some(link), "{url}");
        }
        assert_eq!(link_to(&ChatLink::Person("ann".into())), None);
        let by_alias = ConversationId("#cats:example.org".into());
        assert_eq!(
            link_to(&ChatLink::to_message(&by_alias, "$ev", &[])),
            None,
            "it may move to another room"
        );
    }

    #[test]
    fn a_link_names_the_servers_that_will_know_the_room_for_longest() {
        let users = |ids: &[&str]| -> Vec<OwnedUserId> {
            ids.iter().map(|id| UserId::parse(id).unwrap()).collect()
        };
        let own = <&ServerName>::try_from("home.example").unwrap();
        let level = |user: &UserId| match user.localpart() {
            "admin" => UserPowerLevel::Int(int!(100)),
            "mod" => UserPowerLevel::Int(int!(50)),
            _ => UserPowerLevel::Int(int!(0)),
        };
        let any = |_: &ServerName| true;
        let members = users(&[
            "@a:big.example",
            "@b:big.example",
            "@c:big.example",
            "@d:mid.example",
            "@e:mid.example",
            "@mod:mid.example",
            "@admin:tiny.example",
            "@f:small.example",
            "@g:1.2.3.4",
        ]);
        assert_eq!(
            route(&members, own, level, any),
            ["tiny.example", "big.example", "mid.example"]
        );
        let not_big = |server: &ServerName| server != "big.example";
        assert_eq!(
            route(&members, own, level, not_big),
            ["tiny.example", "mid.example", "small.example"]
        );
        // Those not known yet leave room for the user's own.
        let few = users(&["@a:big.example"]);
        assert_eq!(
            route(&few, own, level, any),
            ["big.example", "home.example"]
        );
        assert_eq!(route(&[], own, level, any), ["home.example"]);
    }

    #[test]
    fn a_room_s_names_tell_a_server() {
        let old = <&RoomId>::try_from("!abc:example.org").unwrap();
        let newer = <&RoomId>::try_from("!31hneApxJ_1o-63DmFrpeqnkFfWppnzWso1JvH3ogLM").unwrap();
        assert_eq!(named(old, None), ["example.org"]);
        assert_eq!(named(old, Some("#cats:example.org")), ["example.org"]);
        assert_eq!(named(newer, Some("#cats:a.example")), ["a.example"]);
        assert!(named(newer, None).is_empty());
    }

    #[test]
    fn other_links_are_not_to_matrix() {
        for link in [
            "https://example.org/#/@ann:example.org",
            "https://matrix.to/",
            "https://matrix.to/#/",
            "https://matrix.to/#///x",
            "https://matrix.to/#/$ev",
            "https://matrix.to/#/ann",
            "https://matrix.to/#/@ann:example.org/$ev",
            "https://matrix.to/#/%",
            "https://matrix.to/#/%FF%FE",
            "matrix:",
            "matrix:u",
            "matrix:u/",
            "matrix:ann:example.org",
            "matrix:e/ev",
            "matrix:x/ann:example.org",
            "matrix:u/ann:example.org/e/ev",
            "matrixes",
            "é",
        ] {
            assert_eq!(chat_link(link), None, "{link}");
        }
    }
}
