// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! A new password for someone who forgot theirs: the server sends an email to
//! the address linked to the account, and takes the new password once the
//! user opened the link in it.

use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use caelum_core::rt::time::{Instant, sleep};
use caelum_core::{BackendContext, BackendEvent, PasswordReset};
use matrix_sdk::ruma::api::client::account::{
    change_password, request_password_change_token_via_email,
};
use matrix_sdk::ruma::api::client::uiaa::{
    AuthData, EmailUserIdentifier, MatrixUserIdentifier, MsisdnUserIdentifier,
    ThirdpartyIdCredentials, UiaaInfo, UserIdentifier,
};
use matrix_sdk::ruma::api::error::ErrorKind;
use matrix_sdk::ruma::{ClientSecret, UInt};
use matrix_sdk::{Client, HttpError};

use crate::error::SdkResult as _;

/// The step of user-interactive authentication that an email completes.
const EMAIL: &str = "m.login.email.identity";

/// How often the server is asked whether the user opened the link.
const ASK_AGAIN: Duration = Duration::from_secs(4);
/// How long the link may take to be opened. Servers take it for an hour or
/// so.
const LINK_LASTS: Duration = Duration::from_secs(60 * 60);

/// Who signs in, by what they typed: a user name or ID, an email address, or
/// a phone number with its country's code.
pub(crate) fn identifier(typed: &str) -> UserIdentifier {
    let typed = typed.trim();
    if is_email(typed) {
        return UserIdentifier::Email(EmailUserIdentifier::new(typed.to_owned()));
    }
    let number = typed.strip_prefix('+').map(|rest| {
        let digits = rest.chars().filter(|c| !" -()./".contains(*c));
        digits.collect::<String>()
    });
    match number.filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
        Some(number) => UserIdentifier::Msisdn(MsisdnUserIdentifier::new(number)),
        None => UserIdentifier::Matrix(MatrixUserIdentifier::new(typed.to_owned())),
    }
}

/// Whether this is an email address rather than a user name or ID, which has
/// its `@` first.
fn is_email(typed: &str) -> bool {
    typed
        .split_once('@')
        .is_some_and(|(name, server)| !name.is_empty() && !server.is_empty())
}

/// Sets `password` as the new one of the account that the email address is
/// linked to.
pub(crate) async fn set_password(
    client: &Client,
    ctx: &BackendContext,
    reset: &PasswordReset,
    password: &str,
) -> Result<()> {
    let address = reset.email.trim();
    if !is_email(address) {
        bail!("Enter the email address that is linked to your account.");
    }
    if password.is_empty() {
        bail!("Choose a new password.");
    }
    let mut change = change_password::v3::Request::new(password.to_owned());
    change.logout_devices = reset.sign_out_others;
    // Asked first what it takes to change it, the server says whether an
    // email does, and turns a weak password down before the user has to look
    // for one.
    let mut session = match client.send(change.clone()).await {
        // It takes nothing, not even to say whose password it is.
        Ok(_) => bail!("The server did not say how to reset a password."),
        Err(e) => match e.as_uiaa_response() {
            Some(info) if takes_email(info) => info.session.clone(),
            _ => return Err(refused(e, client)),
        },
    };
    let secret = ClientSecret::new();
    let sent = client
        .send(request_password_change_token_via_email::v3::Request::new(
            secret.clone(),
            address.to_owned(),
            UInt::from(1u32),
        ))
        .await
        .map_err(|e| refused(e, client))?;
    ctx.events
        .send(BackendEvent::OpenLinkInEmail(address.to_owned()));
    let credentials = serde_json::json!({
        "threepid_creds": ThirdpartyIdCredentials::new(sent.sid, secret),
    });
    let serde_json::Value::Object(credentials) = credentials else {
        unreachable!("an object is made above");
    };
    let started = Instant::now();
    while started.elapsed() < LINK_LASTS {
        tokio::select! {
            () = sleep(ASK_AGAIN) => {}
            () = crate::cancelled(ctx) => bail!(crate::Cancelled),
        }
        let auth = AuthData::new(EMAIL, session.clone(), credentials.clone())?;
        change.auth = Some(auth);
        match client.send(change.clone()).await {
            Ok(_) => return Ok(()),
            Err(e) => match e.as_uiaa_response() {
                // The link is not open yet.
                Some(info) => session = info.session.clone().or(session),
                None if passes(&e) => log::info!("asking whether the link is open: {e}"),
                None => return Err(refused(e, client)),
            },
        }
    }
    bail!("The link in the email was not opened in time.")
}

/// Whether the server lets an email alone reset the password.
fn takes_email(info: &UiaaInfo) -> bool {
    info.flows
        .iter()
        .any(|flow| flow.stages.iter().all(|stage| stage.as_str() == EMAIL))
}

/// Whether it may go better in a moment: the network is away, as it is for
/// an app in the background on a phone while the user reads their mail, or
/// the server is busy.
fn passes(error: &HttpError) -> bool {
    match error.client_api_error_kind() {
        Some(kind) => matches!(kind, ErrorKind::LimitExceeded(_)),
        None => true,
    }
}

/// Why a password could not be reset, for the user.
fn refused(error: HttpError, client: &Client) -> anyhow::Error {
    let elsewhere = anyhow!(
        "{} does not reset passwords here. Its website or its administrators may help.",
        client.homeserver()
    );
    match error.client_api_error_kind() {
        Some(ErrorKind::ThreepidNotFound | ErrorKind::NotFound) => {
            anyhow!("No account on this server has that email address.")
        }
        Some(ErrorKind::WeakPassword) => {
            anyhow!("The server finds that password too weak. Choose a longer one.")
        }
        Some(ErrorKind::Forbidden | ErrorKind::Unrecognized) => elsewhere,
        None if error.as_uiaa_response().is_some() => elsewhere,
        _ => Err::<(), _>(error)
            .into_anyhow()
            .context("resetting the password")
            .unwrap_err(),
    }
}

#[cfg(test)]
mod tests {
    use matrix_sdk::ruma::api::client::uiaa::{AuthFlow, AuthType};

    use super::*;

    #[test]
    fn who_signs_in_is_told_from_what_they_typed() {
        let matrix = |id: &str| UserIdentifier::Matrix(MatrixUserIdentifier::new(id.into()));
        for id in ["ana", "@ana:example.org", "@ana", "ana@", "+1x", "+"] {
            assert_eq!(identifier(id), matrix(id), "{id}");
        }
        let email = EmailUserIdentifier::new("ana@example.org".into());
        assert_eq!(
            identifier(" ana@example.org "),
            UserIdentifier::Email(email)
        );
        let number = MsisdnUserIdentifier::new("49301234567".into());
        assert_eq!(
            identifier("+49 (30) 123-4567"),
            UserIdentifier::Msisdn(number)
        );
    }

    #[test]
    fn an_email_has_to_be_enough() {
        let info = |flows: &[&[&str]]| {
            let flow = |stages: &&[&str]| {
                AuthFlow::new(stages.iter().map(|s| AuthType::from(*s)).collect())
            };
            UiaaInfo::new(flows.iter().map(flow).collect())
        };
        assert!(takes_email(&info(&[&["m.login.password"], &[EMAIL]])));
        assert!(!takes_email(&info(&[&[EMAIL, "m.login.recaptcha"]])));
        assert!(!takes_email(&info(&[&["m.login.password"]])));
    }
}
