// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Signing in another device with a token from the homeserver ([MSC3882]),
//! for accounts that do not use OAuth 2.0 and so have no [`crate::qr_login`].
//!
//! The new device scans a QR code with the token. The two have no channel to
//! each other: whoever gets the token can sign in, once and until it expires,
//! and gets no keys. So the user confirms with their password first, there is
//! only a picture and nothing to copy or to send to someone who asks for it,
//! and the new device is to be verified like one that signed in by itself.
//!
//! No specification says what such a code looks like, so this one is Anemo's
//! own: `im.caelum.anemo:sign-in?server=…&token=…`. Nothing opens it but the
//! scanner of the sign-in form: a link must not sign anyone in.
//!
//! [MSC3882]: https://github.com/matrix-org/matrix-spec-proposals/pull/3882

use std::collections::BTreeSet;
use std::path::Path;
use std::pin::pin;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use caelum_core::{EncryptionEvent, EventSink, GrantAction, GrantWays, LoginGrant, rt};
use futures_util::StreamExt as _;
use matrix_sdk::Client;
use matrix_sdk::reqwest::Url;
use matrix_sdk::ruma::api::client::session::get_login_token;
use matrix_sdk::ruma::api::error::ErrorKind;
use tokio::sync::mpsc;

use crate::error::SdkResult as _;
use crate::qr_login::{is_secure, modules};
use crate::{DEVICE_NAME, build_client};

/// What the code starts with.
const CODE: &str = "im.caelum.anemo:sign-in";

/// What signs a new device in, from a code.
#[derive(Debug, PartialEq)]
pub struct Ticket {
    server: Url,
    token: String,
}

impl Ticket {
    fn code(&self) -> Result<String> {
        let mut code = Url::parse(CODE)?;
        code.query_pairs_mut()
            .append_pair("server", self.server.as_str())
            .append_pair("token", &self.token);
        Ok(code.into())
    }

    /// Reads a scanned code; `None` when it is of another kind.
    pub fn read(code: &[u8]) -> Option<Result<Self>> {
        let code = std::str::from_utf8(code).ok()?;
        let query = code.strip_prefix(CODE)?;
        if !query.starts_with('?') {
            return None;
        }
        let code = Url::parse(code).ok()?;
        let field = |name| {
            let mut fields = code.query_pairs();
            fields.find_map(|(key, value)| (key == name).then(|| value.into_owned()))
        };
        let server = field("server").and_then(|server| Url::parse(&server).ok());
        let token = field("token").filter(|token| !token.is_empty());
        let (Some(server), Some(token)) = (server.filter(is_secure), token) else {
            return Some(Err(anyhow!(
                "This sign-in code has an invalid or insecure server address."
            )));
        };
        Some(Ok(Self { server, token }))
    }
}

/// Offers to sign in another device where the homeserver gives out tokens
/// for that, and nobody on the way to it could read them.
pub(crate) async fn check_support(client: &Client, events: &EventSink) {
    if !is_secure(&client.homeserver()) {
        return;
    }
    match client.homeserver_capabilities().can_get_login_token().await {
        Ok(true) => {
            events.send(EncryptionEvent::CanGrantLogin(GrantWays {
                token: true,
                ..Default::default()
            }));
        }
        Ok(false) => {}
        Err(e) => log::info!("whether the server gives out sign-in tokens: {e}"),
    }
}

/// Shows a code that signs in another device, until one did.
pub(crate) async fn grant(
    client: &Client,
    events: &EventSink,
    responses: &mut mpsc::Receiver<GrantAction>,
) -> Result<()> {
    let own = client.user_id().context("not signed in")?;
    let devices = client.encryption().devices_stream().await;
    let mut devices = pin!(devices.into_anyhow()?);
    let (token, lasts) = token(client, events, responses).await?;
    // Those are news to this device too, when it has just signed in itself.
    let before = client.devices().await.into_anyhow()?.devices;
    let before: BTreeSet<_> = before.into_iter().map(|d| d.device_id).collect();
    let ticket = Ticket {
        server: client.homeserver(),
        token,
    };
    let (width, modules) = modules(ticket.code()?.as_bytes())?;
    events.send(EncryptionEvent::LoginGrant(LoginGrant::ShowToken {
        width,
        modules,
    }));
    let mut expired = pin!(rt::time::sleep(lasts));
    loop {
        tokio::select! {
            () = &mut expired => bail!("The code expired. Start again with a new code."),
            update = devices.next() => {
                let update = update.context("the session ended")?;
                let new = update.new.get(own);
                if new.is_some_and(|new| new.keys().any(|id| !before.contains(id))) {
                    return Ok(());
                }
            }
        }
    }
}

/// Has the server give out a token, which it wants the user's password for,
/// and says how long it works.
async fn token(
    client: &Client,
    events: &EventSink,
    responses: &mut mpsc::Receiver<GrantAction>,
) -> Result<(String, Duration)> {
    let mut request = get_login_token::v1::Request::new();
    loop {
        let retry = request.auth.is_some();
        let error = match client.send(request).await {
            Ok(response) => return Ok((response.login_token, response.expires_in)),
            Err(e) => e,
        };
        let Some(wanted) = error.as_uiaa_response() else {
            log::warn!("asking for a sign-in token: {error}");
            bail!("Your server gave out no code to sign in with. Try again later.");
        };
        // The password alone has to do.
        let password = |stages: &[_]| matches!(stages, [stage] if is_password(stage));
        if !wanted.flows.iter().any(|flow| password(&flow.stages)) {
            bail!(
                "Your server wants you to confirm this in a way Anemo cannot offer. \
                 Sign in on the other device itself."
            );
        }
        events.send(EncryptionEvent::LoginGrant(LoginGrant::Password { retry }));
        let Some(GrantAction::Password(password)) = responses.recv().await else {
            bail!("Sign-in cancelled.")
        };
        request = get_login_token::v1::Request::new();
        request.auth = Some(crate::account::password_auth(
            client,
            &password,
            wanted.session.clone(),
        ));
    }
}

fn is_password(stage: &matrix_sdk::ruma::api::client::uiaa::AuthType) -> bool {
    stage.as_str() == "m.login.password"
}

/// Signs in with a code another device shows.
pub(crate) async fn sign_in(ticket: Ticket, dir: &Path, passphrase: &str) -> Result<Client> {
    let client = build_client(ticket.server.as_str(), dir, passphrase).await?;
    let login = client
        .matrix_auth()
        .login_token(&ticket.token)
        .initial_device_display_name(DEVICE_NAME)
        .request_refresh_token();
    match login.await {
        Ok(_) => Ok(client),
        Err(e) if e.client_api_error_kind() == Some(&ErrorKind::Forbidden) => {
            bail!("This code expired or was used before. Start again with a fresh code.")
        }
        Err(e) => Err(e).into_anyhow().context("signing in with the code"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticket(server: &str, token: &str) -> Ticket {
        Ticket {
            server: Url::parse(server).unwrap(),
            token: token.to_owned(),
        }
    }

    #[test]
    fn a_code_takes_the_server_and_the_token_along() {
        for server in [
            "https://matrix.example.org/",
            "https://example.org:8448/matrix/",
            "http://localhost:8008/",
        ] {
            let ticket = ticket(server, "syl_a+b/c=&d#ü");
            let code = ticket.code().unwrap();
            assert!(code.starts_with("im.caelum.anemo:sign-in?server=http"));
            assert_eq!(Ticket::read(code.as_bytes()).unwrap().unwrap(), ticket);
        }
    }

    #[test]
    fn a_token_only_goes_where_nobody_listens() {
        let insecure = ticket("http://example.org/", "token").code().unwrap();
        assert!(Ticket::read(insecure.as_bytes()).unwrap().is_err());
        for broken in [
            "?server=https://example.org",
            "?server=https://example.org&token=",
            "?server=example.org&token=token",
            "?token=token",
            "?",
        ] {
            let code = format!("{CODE}{broken}");
            assert!(Ticket::read(code.as_bytes()).unwrap().is_err(), "{code}");
        }
    }

    #[test]
    fn other_codes_are_left_to_others() {
        for other in [
            &b"MATRIX\x02\x03"[..],
            b"https://example.org/?server=https://example.org&token=token",
            b"im.caelum.anemo:sign-in-elsewhere?server=https://example.org&token=token",
            b"im.caelum.anemo:sign-in",
            b"\xff",
        ] {
            assert!(Ticket::read(other).is_none(), "{other:?}");
        }
    }
}
