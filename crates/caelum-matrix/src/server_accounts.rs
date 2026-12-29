// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What administrators of a homeserver do about the accounts on it: seeing
//! where one is used from (`/admin/whois`), and suspending or locking it
//! ([MSC4323]).
//!
//! The server says with its capabilities whether the user may suspend and
//! lock accounts, but whether they may look one up only shows when they do.
//! So that is asked once, about the first person whose details they open.
//!
//! [MSC4323]: https://github.com/matrix-org/matrix-spec-proposals/pull/4323

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context as _, Result};
use caelum_core::{AccountEvent, SeenFrom, ServerAccount};
use matrix_sdk::Client;
use matrix_sdk::ruma::api::client::admin::{
    get_user_info, is_user_locked, is_user_suspended, lock_user, suspend_user,
};
use matrix_sdk::ruma::api::error::ErrorKind;
use matrix_sdk::ruma::{OwnedUserId, UserId};

use crate::error::SdkResult as _;
use crate::manage::user_id;
use crate::server::Server;

impl Server {
    /// Answers `LookUpServerAccount`, where the user administers the server
    /// that the account is on.
    pub(crate) fn look_up_account(&self, user: String) -> Result<()> {
        let id = user_id(&user)?;
        if !self
            .client
            .user_id()
            .is_some_and(|own| administers(own, &id))
            || self.no_admin.load(Ordering::Relaxed)
        {
            return Ok(());
        }
        let client = self.client.clone();
        let events = self.events.clone();
        let no_admin = self.no_admin.clone();
        caelum_core::rt::spawn(async move {
            if let Some(account) = look_up(&client, id, &no_admin).await {
                events.send(AccountEvent::ServerAccount { user, account });
            }
        });
        Ok(())
    }

    pub(crate) async fn suspend_account(&self, user: String, suspended: bool) -> Result<()> {
        let request = suspend_user::v1::Request::new(user_id(&user)?, suspended);
        let doing = match suspended {
            true => "suspending the account",
            false => "lifting the suspension",
        };
        let done = self.client.send(request).await;
        done.into_anyhow().context(doing)?;
        self.look_up_account(user)
    }

    pub(crate) async fn lock_account(&self, user: String, locked: bool) -> Result<()> {
        let request = lock_user::v1::Request::new(user_id(&user)?, locked);
        let doing = match locked {
            true => "locking the account",
            false => "unlocking the account",
        };
        let done = self.client.send(request).await;
        done.into_anyhow().context(doing)?;
        self.look_up_account(user)
    }
}

/// Whether `own` could be the administrator of `other`'s server. Servers let
/// nobody suspend or lock themselves, and the user's own sessions are in the
/// settings.
fn administers(own: &UserId, other: &UserId) -> bool {
    own != other && own.server_name() == other.server_name()
}

async fn look_up(
    client: &Client,
    user: OwnedUserId,
    no_admin: &AtomicBool,
) -> Option<ServerAccount> {
    let may = client.homeserver_capabilities().account_moderation().await;
    let may = may.unwrap_or_else(|e| {
        log::info!("whether the user may suspend accounts: {e}");
        Default::default()
    });
    let mut account = ServerAccount::default();
    match client
        .send(get_user_info::v3::Request::new(user.clone()))
        .await
    {
        Ok(info) => account.seen = Some(seen(info.devices)),
        Err(e) => {
            if e.client_api_error_kind() == Some(&ErrorKind::Forbidden) && !may.suspend && !may.lock
            {
                no_admin.store(true, Ordering::Relaxed);
                return None;
            }
            log::info!("looking up {user}: {e}");
        }
    }
    if may.suspend {
        let asked = is_user_suspended::v1::Request::new(user.clone());
        match client.send(asked).await {
            Ok(answer) => account.suspended = Some(answer.suspended),
            Err(e) => log::info!("whether {user} is suspended: {e}"),
        }
    }
    if may.lock {
        let asked = is_user_locked::v1::Request::new(user.clone());
        match client.send(asked).await {
            Ok(answer) => account.locked = Some(answer.locked),
            Err(e) => log::info!("whether {user} is locked: {e}"),
        }
    }
    (account != ServerAccount::default()).then_some(account)
}

/// From where the account was used, each address and app once.
fn seen(devices: BTreeMap<String, get_user_info::v3::DeviceInfo>) -> Vec<SeenFrom> {
    let mut all: Vec<SeenFrom> = devices
        .into_values()
        .flat_map(|device| device.sessions)
        .flat_map(|session| session.connections)
        .map(|connection| SeenFrom {
            ip: connection.ip,
            user_agent: connection.user_agent,
            last_seen_ms: connection.last_seen.map(|ts| i64::from(ts.0)),
        })
        .collect();
    all.sort_by_key(|seen| std::cmp::Reverse(seen.last_seen_ms));
    let mut found = HashSet::new();
    all.retain(|seen| found.insert((seen.ip.clone(), seen.user_agent.clone())));
    all
}

#[cfg(test)]
mod tests {
    use matrix_sdk::ruma::user_id;
    use serde_json::json;

    use super::*;

    #[test]
    fn only_others_on_the_same_server_are_looked_up() {
        let own = user_id!("@me:example.org");
        assert!(administers(own, user_id!("@ann:example.org")));
        assert!(!administers(own, own));
        assert!(!administers(own, user_id!("@ann:example.com")));
    }

    #[test]
    fn each_address_and_app_shows_once_the_latest_first() {
        let at =
            |ip: &str, app: &str, at: u32| json!({"ip": ip, "last_seen": at, "user_agent": app});
        let devices = json!({
                "A": {"sessions": [{"connections": [
                    at("192.0.2.1", "Web", 1), at("192.0.2.2", "Web", 4),
                ]}]},
                "B": {"sessions": [{"connections": [
                    at("192.0.2.1", "Web", 3), at("192.0.2.1", "Phone", 2), {},
                ]}]},
                "C": {},
        });
        let found: Vec<_> = seen(serde_json::from_value(devices).unwrap())
            .into_iter()
            .map(|s| (s.ip, s.user_agent, s.last_seen_ms))
            .collect();
        let of = |ip: &str, app: &str, at| (Some(ip.to_owned()), Some(app.to_owned()), Some(at));
        assert_eq!(
            found,
            [
                of("192.0.2.2", "Web", 4),
                of("192.0.2.1", "Web", 3),
                of("192.0.2.1", "Phone", 2),
                (None, None, None),
            ]
        );
    }
}
