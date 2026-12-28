// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Policy servers (MSC4284): a server that a room has check what people send
//! before the others get it. The homeservers ask it; Anemo only says which
//! one it is.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use caelum_core::ConversationId;
use matrix_sdk::ruma::events::room::policy::RoomPolicyEventContent;
use matrix_sdk::ruma::events::{StateEventType, SyncStateEvent};
use matrix_sdk::ruma::{OwnedServerName, ServerName};
use matrix_sdk::{Client, Room, RoomMemberships};
use serde::Deserialize;

use crate::Session;
use crate::error::SdkResult as _;

/// The key every policy server has.
const ED25519: &str = "ed25519";

/// What a policy server says of itself.
#[derive(Debug, Deserialize)]
struct About {
    /// By their algorithm. They go into the room as they are.
    public_keys: BTreeMap<String, String>,
}

impl About {
    fn read(answer: &[u8]) -> Result<Self> {
        let about: Self = serde_json::from_slice(answer)?;
        match about.public_keys.get(ED25519) {
            Some(key) if !key.trim().is_empty() => Ok(about),
            _ => bail!("the key is missing"),
        }
    }
}

/// The policy server of a room.
pub(crate) async fn of(room: &Room) -> Option<String> {
    let event = room.get_state_event_static::<RoomPolicyEventContent>();
    let event = event.await.ok()??.deserialize().ok()?;
    match event.as_sync()? {
        SyncStateEvent::Original(event) => Some(event.content.via.to_string()),
        SyncStateEvent::Redacted(_) => None,
    }
}

impl Session {
    /// Has a server check what people send in a room, or none. The server is
    /// asked first, which can take a while, so nothing waits for that.
    pub(crate) fn set_policy_server(
        &self,
        conversation: &ConversationId,
        server: Option<String>,
    ) -> Result<()> {
        let room = self.room(conversation)?;
        let events = self.ctx.events.clone();
        caelum_core::rt::spawn(async move {
            if let Err(e) = set(&room, server).await {
                events.error(crate::error::plain(&e));
            }
        });
        Ok(())
    }
}

async fn set(room: &Room, server: Option<String>) -> Result<()> {
    let content = match server {
        Some(server) => {
            let server = server.trim();
            let via = ServerName::parse(server)
                .map_err(|_| anyhow!("{server:?} is not the name of a server"))?;
            let about = ask(&room.client(), &via).await?;
            // Without anyone there it would check nothing.
            let members = room.members(RoomMemberships::JOIN).await.into_anyhow()?;
            if !members.iter().any(|m| m.user_id().server_name() == via) {
                bail!("Nobody from {via} is in the room. Invite its account first.");
            }
            serde_json::json!({ "via": via, "public_keys": about.public_keys })
        }
        None => serde_json::json!({}),
    };
    let kind = StateEventType::RoomPolicy.to_string();
    room.send_state_event_raw(&kind, "", content)
        .await
        .into_anyhow()
        .context("changing the policy server")?;
    Ok(())
}

/// Asks a server for the keys it signs with what may be sent.
async fn ask(client: &Client, server: &OwnedServerName) -> Result<About> {
    let url = format!("https://{}/.well-known/matrix/policy_server", server.host());
    let response = client
        .http_client()
        .raw()
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .with_context(|| format!("asking {server} whether it is a policy server"))?;
    if !response.status().is_success() {
        bail!("{server} does not say that it is a policy server.");
    }
    let answer = response.bytes().await?;
    About::read(&answer).with_context(|| format!("reading what {server} says of its keys"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_policy_server_has_a_key() {
        let key = "6yhHGKhCiXTSEN2ksjV7kX_N6rBQZ3Xb-M7LlC6NS-s";
        let answer = format!(r#"{{ "public_keys": {{ "ed25519": "{key}", "new": "abc" }} }}"#);
        let about = About::read(answer.as_bytes()).unwrap();
        // As they are, in whichever alphabet, and others too.
        assert_eq!(about.public_keys[ED25519], key);
        assert_eq!(about.public_keys["new"], "abc");
        for answer in [
            r#"{ "public_keys": { "new": "abc" } }"#,
            r#"{ "public_keys": { "ed25519": "" } }"#,
            "{}",
            "<html>",
        ] {
            assert!(About::read(answer.as_bytes()).is_err(), "{answer}");
        }
    }
}
