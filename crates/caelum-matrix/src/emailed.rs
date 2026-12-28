// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The step of user-interactive authentication that an email completes
//! (`m.login.email.identity`): the server sends a link to an address, and
//! takes the step once the user opened it, on whatever device.

use std::time::Duration;

use anyhow::{Result, bail};
use caelum_core::rt::time::{Instant, sleep};
use caelum_core::{BackendContext, BackendEvent};
use matrix_sdk::HttpError;
use matrix_sdk::ruma::api::client::uiaa::{AuthData, ThirdpartyIdCredentials};
use matrix_sdk::ruma::api::error::ErrorKind;
use matrix_sdk::ruma::{OwnedClientSecret, OwnedSessionId};

/// The step's name.
pub(crate) const EMAIL: &str = "m.login.email.identity";

/// How often the server is asked whether the user opened the link.
const ASK_AGAIN: Duration = Duration::from_secs(4);
/// How long the link may take to be opened. Servers take it for an hour or
/// so.
const LINK_LASTS: Duration = Duration::from_secs(60 * 60);

/// Whether this is an email address rather than a user name or ID, which has
/// its `@` first.
pub(crate) fn is_email(typed: &str) -> bool {
    typed
        .split_once('@')
        .is_some_and(|(name, server)| !name.is_empty() && !server.is_empty())
}

/// An email the server sent, whose link is not known to be open yet.
pub(crate) struct Emailed {
    credentials: serde_json::Map<String, serde_json::Value>,
    sent: Instant,
}

impl Emailed {
    /// Tells the user to open the link that the server sent to `address`.
    pub(crate) fn new(
        ctx: &BackendContext,
        address: &str,
        session: OwnedSessionId,
        secret: OwnedClientSecret,
    ) -> Self {
        ctx.events
            .send(BackendEvent::OpenLinkInEmail(address.to_owned()));
        let credentials = serde_json::json!({
            "threepid_creds": ThirdpartyIdCredentials::new(session, secret),
        });
        let serde_json::Value::Object(credentials) = credentials else {
            unreachable!("an object is made above");
        };
        Self {
            credentials,
            sent: Instant::now(),
        }
    }

    /// Gives the user a moment to open the link. Fails once it no longer
    /// works, or the user gave up.
    pub(crate) async fn wait(&self, ctx: &BackendContext) -> Result<()> {
        if self.sent.elapsed() >= LINK_LASTS {
            bail!("The link in the email was not opened in time.");
        }
        tokio::select! {
            () = sleep(ASK_AGAIN) => Ok(()),
            () = crate::cancelled(ctx) => bail!(crate::Cancelled),
        }
    }

    /// What says to the server that the link should be open.
    pub(crate) fn auth(&self, session: Option<String>) -> Result<AuthData> {
        Ok(AuthData::new(EMAIL, session, self.credentials.clone())?)
    }
}

/// Whether it may go better in a moment: the network is away, as it is for
/// an app in the background on a phone while the user reads their mail, or
/// the server is busy.
pub(crate) fn passes(error: &HttpError) -> bool {
    match error.client_api_error_kind() {
        Some(kind) => matches!(kind, ErrorKind::LimitExceeded(_)),
        None => true,
    }
}
