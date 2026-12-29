// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Message retention (MSC1763): how long rooms keep their messages, changing
//! that, and hiding the messages that have outlived it, which servers delete
//! in their own time.

use std::collections::HashSet;
use std::sync::Arc;

use anyhow::{Context as _, Result};
use caelum_core::{ConversationId, LifetimeLimits, Message, MessageLifetime};
use matrix_sdk::ruma::MilliSecondsSinceUnixEpoch;
use matrix_sdk::ruma::api::client::retention::RoomIdOrAllRooms;
use matrix_sdk::ruma::api::client::retention::get_retention_configuration::msc1763;
use matrix_sdk::ruma::api::client::state::send_state_event;
use matrix_sdk::ruma::api::error::IntoHttpError;
use matrix_sdk::ruma::api::path_builder::PathBuilder;
use matrix_sdk::ruma::api::{Metadata, OutgoingRequest};
use matrix_sdk::ruma::events::StateEventType;
use matrix_sdk::ruma::events::room::retention::RoomRetentionEventContent;
use matrix_sdk::ruma::exports::http;
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::{Client, Room};
use tokio::sync::{Notify, watch};
use web_time::Duration;

use crate::Session;
use crate::error::SdkResult as _;
use crate::server::Server;

/// How often expired messages are looked for.
const CHECK: Duration = Duration::from_secs(15 * 60);
/// How often a server without retention policies is asked again.
const CHECK_UNSUPPORTED: Duration = Duration::from_secs(6 * 60 * 60);

/// What is known about the server's retention policies.
#[derive(Clone, Default)]
pub(crate) struct Retention {
    /// The server's policies and limits; `None` until known, or where the
    /// server has none (it doesn't implement MSC1763).
    pub(crate) config: Option<Arc<msc1763::Response>>,
    /// The events, by ID, whose room keeps messages for less time than they
    /// have been around.
    pub(crate) expired: Arc<HashSet<String>>,
}

impl Retention {
    /// Leaves out the messages that have expired.
    pub(crate) fn keep_current(&self, messages: &mut Vec<Message>) {
        if !self.expired.is_empty() {
            messages.retain(|m| {
                m.event_id
                    .as_ref()
                    .is_none_or(|id| !self.expired.contains(id))
            });
        }
    }

    /// How long `room` keeps messages, where it limits that.
    pub(crate) fn lifetime(&self, room: &Room) -> Option<MessageLifetime> {
        match &self.config {
            // The server's policy for the room, within its limits.
            Some(config) => {
                let max = room
                    .effective_retention_with_server_config(config)?
                    .max_lifetime()?;
                Some(MessageLifetime {
                    max_ms: millis(max),
                    enforced: true,
                })
            }
            // The room asks for it, and its servers may or may not do so.
            None => Some(MessageLifetime {
                max_ms: millis(room.retention()?.max_lifetime()?),
                enforced: false,
            }),
        }
    }

    /// What `room` may be told to keep messages for, unless the server has
    /// decided for it.
    pub(crate) fn limits(&self, room: &Room) -> Option<LifetimeLimits> {
        let Some(config) = &self.config else {
            return Some(LifetimeLimits {
                unlimited: true,
                ..Default::default()
            });
        };
        let own = RoomIdOrAllRooms::RoomId(room.room_id().to_owned());
        (!config.policies.contains_key(&own)).then(|| limits(&config.limits))
    }
}

fn limits(limits: &msc1763::RetentionLimits) -> LifetimeLimits {
    let min_ms = limits.max_lifetime.and_then(|l| l.min()).map(millis);
    LifetimeLimits {
        min_ms,
        max_ms: limits.max_lifetime.and_then(|l| l.max()).map(millis),
        // A room that sets no limit gets the shortest, if there is one.
        unlimited: min_ms.is_none(),
        enforced: true,
    }
}

/// What a room says to have messages kept for `max_ms` at most, or without a
/// limit. For how long they are to stay at least is left as it is, unless
/// that is longer.
fn content(max_ms: Option<u64>, now: Option<&RoomRetentionEventContent>) -> serde_json::Value {
    let min_ms = now
        .and_then(RoomRetentionEventContent::min_lifetime)
        .map(millis)
        .filter(|min| max_ms.is_none_or(|max| *min <= max));
    let mut content = serde_json::Map::new();
    if let Some(max) = max_ms {
        content.insert("max_lifetime".into(), max.into());
    }
    if let Some(min) = min_ms {
        content.insert("min_lifetime".into(), min.into());
    }
    content.into()
}

/// The state event as Synapse knows it, which follows no other. A
/// [`StateEventType`] reads this name, but writes that of the proposal.
#[derive(Clone, Debug)]
struct Stable(send_state_event::v3::Request);

const STABLE: &str = "/state/m.room.retention/";
const UNSTABLE: &str = "/state/org.matrix.msc1763.retention/";

impl Metadata for Stable {
    const METHOD: http::Method = send_state_event::v3::Request::METHOD;
    const RATE_LIMITED: bool = send_state_event::v3::Request::RATE_LIMITED;
    type Authentication = <send_state_event::v3::Request as Metadata>::Authentication;
    type PathBuilder = <send_state_event::v3::Request as Metadata>::PathBuilder;
    const PATH_BUILDER: Self::PathBuilder = send_state_event::v3::Request::PATH_BUILDER;
}

impl OutgoingRequest for Stable {
    type Body = <send_state_event::v3::Request as OutgoingRequest>::Body;
    type EndpointError = <send_state_event::v3::Request as OutgoingRequest>::EndpointError;
    type IncomingResponse = <send_state_event::v3::Request as OutgoingRequest>::IncomingResponse;

    fn try_into_http_request_inner(
        self,
        base_url: &str,
        path_builder_input: <Self::PathBuilder as PathBuilder>::Input<'_>,
    ) -> Result<http::Request<Self::Body>, IntoHttpError> {
        let mut request = self
            .0
            .try_into_http_request_inner(base_url, path_builder_input)?;
        let url = request.uri().to_string().replace(UNSTABLE, STABLE);
        *request.uri_mut() = url.parse().map_err(http::Error::from)?;
        Ok(request)
    }
}

impl Server {
    /// Has servers delete a room's messages once they are `max_ms` old, or
    /// keep them for as long as they like.
    pub(crate) async fn set_message_lifetime(
        &self,
        conversation: &ConversationId,
        max_ms: Option<u64>,
    ) -> Result<()> {
        let room = self.room(conversation)?;
        let request = send_state_event::v3::Request::new_raw(
            room.room_id().to_owned(),
            StateEventType::RoomRetention,
            String::new(),
            Raw::new(&content(max_ms, room.retention().as_ref()))?.cast_unchecked(),
        );
        // By both names: Synapse follows the first, and other clients on
        // the same SDK read the second.
        let result = match self.client.send(Stable(request.clone())).await {
            Ok(_) => self.client.send(request).await,
            Err(e) => Err(e),
        };
        result
            .into_anyhow()
            .context("changing how long messages stay")?;
        Ok(())
    }
}

impl Session {
    /// Looks for expired messages where an open room now keeps them for
    /// another time than before.
    pub(crate) fn note_lifetime(&self, room: &Room, lifetime: Option<MessageLifetime>) {
        let Ok(mut lifetimes) = self.lifetimes.lock() else {
            return;
        };
        let before = match lifetime {
            Some(lifetime) => lifetimes.insert(room.room_id().to_owned(), lifetime),
            None => lifetimes.remove(room.room_id()),
        };
        if before != lifetime {
            self.retention_check.notify_one();
        }
    }
}

fn millis(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// Keeps what is known about retention current: asks the server for its
/// policies, then which stored messages have expired, now, every quarter
/// of an hour, and when `check` is notified, as when a room opens. Ends
/// once nothing listens any more.
pub(crate) fn follow(client: Client, check: Arc<Notify>) -> watch::Receiver<Retention> {
    let (tx, rx) = watch::channel(Retention::default());
    caelum_core::rt::spawn(async move {
        loop {
            // A server without policies is asked again only now and then.
            let mut supported = true;
            let wait = match client.retention_configuration().await {
                Ok(Some(config)) => {
                    let config = Arc::new(config);
                    let expired = match client
                        .find_expired_events(MilliSecondsSinceUnixEpoch::now())
                        .await
                    {
                        Ok(ids) => Some(ids.into_iter().map(|id| id.to_string()).collect()),
                        Err(e) => {
                            log::info!("expired messages: {e}");
                            None
                        }
                    };
                    tx.send_modify(|known| {
                        known.config = Some(config);
                        if let Some(expired) = expired {
                            known.expired = Arc::new(expired);
                        }
                    });
                    CHECK
                }
                Ok(None) => {
                    log::debug!("the server has no message retention policies");
                    supported = false;
                    CHECK_UNSUPPORTED
                }
                Err(e) => {
                    log::info!("message retention policies: {e}");
                    CHECK
                }
            };
            if tx.is_closed() {
                return;
            }
            tokio::select! {
                () = caelum_core::rt::time::sleep(wait) => {}
                () = check.notified(), if supported => {}
                () = tx.closed() => return,
            }
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn days(n: u64) -> std::time::Duration {
        std::time::Duration::from_secs(n * 24 * 3_600)
    }

    #[test]
    fn the_servers_limits_bound_what_a_room_may_ask() {
        let free = limits(&Default::default());
        assert!(free.unlimited && free.enforced);
        assert_eq!((free.min_ms, free.max_ms), (None, None));
        let bounds = |bounds: Option<msc1763::LifetimeLimits>| {
            limits(&msc1763::RetentionLimits::new(None, bounds))
        };
        // Without a limit of its own, a room gets the shortest there is.
        let both = bounds(msc1763::LifetimeLimits::from_range(days(1)..=days(9)));
        assert!(!both.unlimited);
        assert_eq!(both.min_ms, Some(millis(days(1))));
        assert_eq!(both.max_ms, Some(millis(days(9))));
        let longest = bounds(msc1763::LifetimeLimits::new().at_most(days(9)));
        assert!(longest.unlimited);
    }

    #[test]
    fn a_new_lifetime_keeps_the_shortest_time_where_it_can() {
        let day = millis(days(1));
        assert_eq!(content(None, None), serde_json::json!({}));
        let now = RoomRetentionEventContent::new().at_least(days(1)).unwrap();
        assert_eq!(
            content(Some(7 * day), Some(&now)),
            serde_json::json!({ "max_lifetime": 7 * day, "min_lifetime": day })
        );
        assert_eq!(
            content(Some(day / 2), Some(&now)),
            serde_json::json!({ "max_lifetime": day / 2 })
        );
        assert_eq!(
            content(None, Some(&now)),
            serde_json::json!({ "min_lifetime": day })
        );
    }

    #[test]
    fn synapse_gets_the_name_it_knows() {
        use matrix_sdk::ruma::api::SupportedVersions;
        let request = send_state_event::v3::Request::new_raw(
            matrix_sdk::ruma::owned_room_id!("!a:example.org"),
            StateEventType::RoomRetention,
            String::new(),
            Raw::new(&serde_json::json!({})).unwrap().cast_unchecked(),
        );
        let versions = SupportedVersions::from_parts(&["v1.11".to_owned()], &Default::default());
        let request = Stable(request)
            .try_into_http_request_inner("https://example.org", std::borrow::Cow::Owned(versions))
            .unwrap();
        assert_eq!(
            request.uri().path(),
            "/_matrix/client/v3/rooms/!a:example.org/state/m.room.retention/"
        );
    }

    #[test]
    fn expired_messages_are_left_out() {
        let message = |id: &str, event_id: Option<&str>| {
            let mut m = Message::text(id, "@ann:example.org", "hi", 0);
            m.event_id = event_id.map(str::to_owned);
            m
        };
        let retention = Retention {
            config: None,
            expired: Arc::new(HashSet::from(["$old".to_owned()])),
        };
        let mut messages = vec![
            message("1", Some("$old")),
            message("2", Some("$new")),
            // Still sending: no event ID yet.
            message("3", None),
        ];
        retention.keep_current(&mut messages);
        let ids: Vec<&str> = messages.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["2", "3"]);
    }
}
