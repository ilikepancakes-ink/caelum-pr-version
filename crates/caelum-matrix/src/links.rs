// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Links to people, rooms and messages on Matrix: `matrix:` URIs (MSC2312)
//! and `https://matrix.to` links.
//!
//! ruma parses both too, but it refuses a link with a parameter it does not
//! know, and panics at some that anybody could put in a message.

use anyhow::Result;
use caelum_core::{ChatLink, ConversationId, FoundMessage, TimelineEvent};
use matrix_sdk::ruma::{EventId, OwnedEventId, RoomOrAliasId, ServerName, UserId};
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
