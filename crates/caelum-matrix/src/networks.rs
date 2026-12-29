// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The networks that the homeserver is bridged to, such as IRC networks: it
//! lists the rooms of each apart, and a bridge knows the address here of a
//! room there, also of one that nobody here has been in yet.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use caelum_core::{ConversationId, Network, RoomEvent, SpaceChild};
use matrix_sdk::config::RequestConfig;
use matrix_sdk::ruma::OwnedRoomAliasId;
use matrix_sdk::ruma::api::client::thirdparty::{get_location_for_protocol, get_protocols};
use matrix_sdk::ruma::api::error::{DeserializationError, IntoHttpError};
use matrix_sdk::ruma::api::path_builder::PathBuilder;
use matrix_sdk::ruma::api::{IncomingResponse, Metadata, OutgoingRequest};
use matrix_sdk::ruma::exports::http;
use matrix_sdk::{Client, RoomState};
use serde::Deserialize;
use serde_json::Value;

use crate::server::Server;

/// How long a bridge may take to answer.
const ANSWER: Duration = Duration::from_secs(15);

/// The networks as last asked for.
pub(crate) type Known = Arc<Mutex<Vec<Bridged>>>;

/// A network, and how to look a room up on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Bridged {
    /// The kind of network, as the homeserver calls it: `irc`.
    protocol: String,
    network: Network,
    /// What tells it apart from others of its kind.
    preset: BTreeMap<String, String>,
    /// The one thing left to say to name a room there: its `channel`.
    field: Option<String>,
}

/// [`get_protocols`], for bridges that leave out some of what they have to
/// say of themselves: the picture is missing with many.
#[derive(Clone, Debug)]
struct Ask(get_protocols::v3::Request);

/// What the homeserver said of each kind of network.
#[derive(Debug)]
struct Answer(BTreeMap<String, Value>);

impl Metadata for Ask {
    const METHOD: http::Method = get_protocols::v3::Request::METHOD;
    const RATE_LIMITED: bool = get_protocols::v3::Request::RATE_LIMITED;
    type Authentication = <get_protocols::v3::Request as Metadata>::Authentication;
    type PathBuilder = <get_protocols::v3::Request as Metadata>::PathBuilder;
    const PATH_BUILDER: Self::PathBuilder = get_protocols::v3::Request::PATH_BUILDER;
}

impl OutgoingRequest for Ask {
    type Body = <get_protocols::v3::Request as OutgoingRequest>::Body;
    type EndpointError = <get_protocols::v3::Request as OutgoingRequest>::EndpointError;
    type IncomingResponse = Answer;

    fn try_into_http_request_inner(
        self,
        base_url: &str,
        path_builder_input: <Self::PathBuilder as PathBuilder>::Input<'_>,
    ) -> Result<http::Request<Self::Body>, IntoHttpError> {
        self.0
            .try_into_http_request_inner(base_url, path_builder_input)
    }
}

impl IncomingResponse for Answer {
    type EndpointError = <get_protocols::v3::Request as OutgoingRequest>::EndpointError;

    fn try_from_http_response_inner(
        response: http::Response<&[u8]>,
    ) -> Result<Self, DeserializationError> {
        Ok(Self(serde_json::from_slice(response.body())?))
    }
}

/// The networks among what the homeserver said, by name.
fn read(kinds: BTreeMap<String, Value>) -> Vec<Bridged> {
    #[derive(Deserialize)]
    struct Kind {
        #[serde(default)]
        location_fields: Vec<String>,
        #[serde(default)]
        field_types: BTreeMap<String, Value>,
        #[serde(default)]
        instances: Vec<Value>,
    }
    #[derive(Deserialize)]
    struct Instance {
        #[serde(default)]
        desc: String,
        #[serde(default)]
        fields: BTreeMap<String, String>,
        instance_id: String,
    }
    let mut networks = Vec::new();
    for (protocol, kind) in kinds {
        let Ok(kind) = serde_json::from_value::<Kind>(kind) else {
            log::info!("a bridge does not say what its networks are");
            continue;
        };
        for instance in kind.instances {
            // Without its ID, the homeserver cannot be asked about it.
            let Ok(instance) = serde_json::from_value::<Instance>(instance) else {
                continue;
            };
            let left = kind.location_fields.iter();
            let mut left = left.filter(|field| !instance.fields.contains_key(*field));
            let field = match (left.next(), left.next()) {
                (Some(field), None) => Some(field.clone()),
                _ => None,
            };
            let example = field
                .as_ref()
                .and_then(|field| kind.field_types.get(field)?["placeholder"].as_str())
                .filter(|example| !example.trim().is_empty())
                .map(str::to_owned);
            let name = match instance.desc.trim() {
                "" => protocol.clone(),
                name => name.to_owned(),
            };
            networks.push(Bridged {
                protocol: protocol.clone(),
                network: Network {
                    id: instance.instance_id,
                    name,
                    example,
                },
                preset: instance.fields,
                field,
            });
        }
    }
    networks.sort_by_key(|bridged| bridged.network.name.to_lowercase());
    networks
}

/// The room that `name` is on a network, where its bridge knows one. Asking
/// does not make the bridge go there, which joining does.
pub(crate) async fn look_up(client: &Client, known: &Known, id: &str, name: &str) -> Vec<Found> {
    let bridged = {
        let known = known.lock().unwrap_or_else(|e| e.into_inner());
        known
            .iter()
            .find(|bridged| bridged.network.id == id)
            .cloned()
    };
    let Some((bridged, field)) = bridged.and_then(|bridged| {
        let field = bridged.field.clone()?;
        Some((bridged, field))
    }) else {
        return Vec::new();
    };
    let mut request = get_location_for_protocol::v3::Request::new(bridged.protocol);
    request.fields = bridged.preset;
    request.fields.insert(field.clone(), name.to_owned());
    let quick = RequestConfig::new().disable_retry().timeout(ANSWER);
    match client.send(request).with_request_config(quick).await {
        Ok(response) => response
            .locations
            .into_iter()
            .map(|mut place| Found {
                name: place.fields.remove(&field).unwrap_or_else(|| name.into()),
                alias: place.alias,
            })
            .collect(),
        Err(e) => {
            log::info!("a room was not looked up on a bridged network: {e}");
            Vec::new()
        }
    }
}

/// A room on a bridged network.
pub(crate) struct Found {
    alias: OwnedRoomAliasId,
    /// What it is called there.
    name: String,
}

impl Found {
    /// The room for a list, with what is known of it where the user is in it.
    pub fn row(&self, client: &Client) -> SpaceChild {
        let alias = self.alias.to_string();
        let joined = client.joined_rooms().into_iter().find(|room| {
            room.canonical_alias().as_ref() == Some(&self.alias)
                || room.alt_aliases().contains(&self.alias)
        });
        match joined.filter(|room| room.state() == RoomState::Joined) {
            Some(room) => SpaceChild {
                id: ConversationId(room.room_id().to_string()),
                name: room.name().unwrap_or_else(|| self.name.clone()),
                topic: room.topic(),
                avatar: room.avatar_url().map(|url| url.to_string()),
                members: room.active_members_count(),
                joined: true,
                alias: Some(alias),
                ..Default::default()
            },
            None => SpaceChild {
                id: ConversationId(alias.clone()),
                name: self.name.clone(),
                alias: Some(alias),
                ..Default::default()
            },
        }
    }
}

/// Leaves a room that was looked up out of a list that has it as well: the
/// list knows more of it.
pub(crate) fn without_doubles(rooms: &mut Vec<SpaceChild>) {
    let listed: Vec<_> = rooms
        .iter()
        .filter(|room| !room.id.0.starts_with('#'))
        .filter_map(|room| room.alias.clone())
        .collect();
    let mut seen = std::collections::HashSet::new();
    rooms.retain(|room| {
        let known = room.id.0.starts_with('#') && listed.contains(&room.id.0);
        !known && seen.insert(room.id.clone())
    });
}

impl Server {
    /// Asks the homeserver which networks it is bridged to, for the page
    /// that lists its rooms.
    pub(crate) fn ask_networks(&self) {
        let client = self.client.clone();
        let events = self.events.clone();
        let known = self.networks.clone();
        caelum_core::rt::spawn(async move {
            let quick = RequestConfig::new().disable_retry().timeout(ANSWER);
            let ask = Ask(get_protocols::v3::Request::new());
            let networks = match client.send(ask).with_request_config(quick).await {
                Ok(Answer(kinds)) => read(kinds),
                // Not every homeserver has bridges, or knows of them.
                Err(e) => {
                    log::info!("the homeserver does not say what it is bridged to: {e}");
                    return;
                }
            };
            let shown = networks.iter().map(|b| b.network.clone()).collect();
            *known.lock().unwrap_or_else(|e| e.into_inner()) = networks;
            events.send(RoomEvent::Networks(shown));
        });
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn networks_are_read_from_what_bridges_say() {
        let kinds = json!({
            // As the IRC bridge answers: without a picture.
            "irc": {
                "user_fields": ["domain", "nick"],
                "location_fields": ["domain", "channel"],
                "field_types": {
                    "domain": { "regexp": ".*", "placeholder": "irc.example.com" },
                    "channel": { "regexp": "[#&].*", "placeholder": "#channel" },
                },
                "instances": [
                    {
                        "network_id": "oftc", "instance_id": "irc|oftc",
                        "desc": "OFTC", "fields": { "domain": "irc.oftc.net" },
                    },
                    {
                        "network_id": "libera", "instance_id": "irc|libera",
                        "desc": "Libera Chat", "fields": { "domain": "irc.libera.chat" },
                    },
                    // The homeserver could not be asked for its rooms.
                    { "network_id": "lost", "desc": "Lost", "fields": {} },
                ],
            },
            // More than one thing is left to say, so that a search is not
            // enough to name a room.
            "gitter": {
                "location_fields": ["group", "room"],
                "instances": [{ "instance_id": "gitter|all" }],
            },
            "odd": "nothing of use",
        });
        let networks = read(serde_json::from_value(kinds).unwrap());
        let shown: Vec<_> = networks
            .iter()
            .map(|b| {
                let Network { id, name, example } = &b.network;
                (id.as_str(), name.as_str(), example.as_deref())
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("gitter|all", "gitter", None),
                ("irc|libera", "Libera Chat", Some("#channel")),
                ("irc|oftc", "OFTC", Some("#channel")),
            ]
        );
        assert_eq!(networks[1].field.as_deref(), Some("channel"));
        assert_eq!(networks[1].preset["domain"], "irc.libera.chat");
        assert_eq!(networks[0].field, None);
    }

    #[test]
    fn a_room_looked_up_is_listed_once() {
        let room = |id: &str, members| SpaceChild {
            id: ConversationId(id.into()),
            alias: Some("#irc_#rust:x".into()),
            members,
            ..Default::default()
        };
        let mut rooms = vec![room("#irc_#rust:x", 0)];
        without_doubles(&mut rooms);
        assert_eq!(rooms.len(), 1);
        rooms.push(room("!r:x", 5));
        rooms.push(room("!r:x", 5));
        without_doubles(&mut rooms);
        assert_eq!(rooms, [room("!r:x", 5)]);
    }
}
