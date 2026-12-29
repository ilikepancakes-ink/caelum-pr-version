// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What follows once the server ended a session: signing in again as the
//! same device, which goes on with its keys and messages (soft logout), or
//! signing out for good. An account out of a backup signs in here too, as a new
//! device.

use anyhow::{Context as _, Result, anyhow, bail};
use caelum_core::{BackendCommand, BackendContext, BackendEvent, LoginRequest, SessionEnd};
use matrix_sdk::Client;
use matrix_sdk::QueueWedgeError;
use matrix_sdk::ruma::api::error::UnknownTokenErrorData;
use matrix_sdk::send_queue::LocalEchoContent;

use crate::error::SdkResult as _;
use crate::{
    Cancelled, clear_stores, error, forget, keep_session, needs_sign_in, open, sign_in,
    store_passphrase, stored,
};

/// What is left of a session whose token the server no longer takes.
pub(crate) fn end(rejected: &UnknownTokenErrorData) -> SessionEnd {
    match rejected.soft_logout {
        true => SessionEnd::DeviceKept,
        false => SessionEnd::DeviceRemoved,
    }
}

/// Waits until the user signs in again, which gives the client to go on
/// with, or signs out or closes the app, which gives none.
pub(crate) async fn wait(ctx: &BackendContext) -> Option<Client> {
    loop {
        match ctx.next_command().await {
            Some(BackendCommand::SignInAgain(request)) => {
                let signed_in = match needs_sign_in(ctx) {
                    true => as_new(ctx, &request).await,
                    false => as_before(ctx, &request).await,
                };
                match signed_in {
                    Ok(client) => return Some(client),
                    Err(e) if e.is::<Cancelled>() => log::info!("signing in again: {e}"),
                    Err(e) => {
                        log::warn!("signing in again: {e:#}");
                        ctx.events
                            .send(BackendEvent::LoginFailed(error::explain(&e)));
                    }
                }
            }
            Some(BackendCommand::Logout) => {
                forget(ctx).await;
                return None;
            }
            Some(BackendCommand::Shutdown) | None => return None,
            Some(other) => caelum_core::unsupported(caelum_core::Protocol::Matrix, &other),
        }
    }
}

/// Signs in to an account out of a backup, as a new device with stores and
/// keys of its own.
async fn as_new(ctx: &BackendContext, request: &LoginRequest) -> Result<Client> {
    ctx.events.send(BackendEvent::Status("Signing in…".into()));
    let accounts = ctx.storage.load_accounts();
    let account = accounts.into_iter().find(|a| a.id == ctx.account);
    let account = account.ok_or_else(|| anyhow!("account not found"))?;
    clear_stores(ctx).await?;
    let passphrase = store_passphrase(&ctx.storage, ctx)?;
    let client = open(ctx, &account.server, &passphrase).await?;
    let request = LoginRequest {
        user: account.user_id.clone(),
        ..request.clone()
    };
    let signed_in = sign_in(&client, ctx, &request, None).await;
    // The drafts and settings here are of one user, and the server's page
    // lets the user choose another.
    if client.user_id().is_some_and(|id| *id != account.user_id) {
        if let Err(e) = client.logout().await {
            log::warn!("ending the session of someone else: {e}");
        }
        bail!(
            "You signed in as someone else. Sign in as {}.",
            account.user_id
        );
    }
    signed_in?;
    keep_session(ctx, &client)?;
    Ok(client)
}

/// Signs in as the device the account has here.
async fn as_before(ctx: &BackendContext, request: &LoginRequest) -> Result<Client> {
    ctx.events.send(BackendEvent::Status("Signing in…".into()));
    let (account, session) = stored(ctx)?;
    let user = session.user_id();
    let passphrase = store_passphrase(&ctx.storage, ctx)?;
    let client = open(ctx, &account.server, &passphrase).await?;
    let request = LoginRequest {
        user: user.to_string(),
        ..request.clone()
    };
    let signed_in = sign_in(&client, ctx, &request, Some(session.device_id())).await;
    // The server's page lets the user choose who to sign in as. The stores
    // here are of one user, so the SDK refuses anyone else.
    if client.user_id().is_some_and(|other| other != user) {
        if let Err(e) = client.logout().await {
            log::warn!("ending the session of someone else: {e}");
        }
        bail!("You signed in as someone else. Sign in as {user}.");
    }
    signed_in?;
    if client.device_id() != Some(session.device_id()) {
        bail!("The server signed this in as a new device.");
    }
    keep_session(ctx, &client)?;
    if let Err(e) = send_what_waited(&client).await {
        log::warn!("sending what waited for the sign-in: {e:#}");
    }
    Ok(client)
}

/// Lets go of the messages held back because the server no longer took the
/// session.
async fn send_what_waited(client: &Client) -> Result<()> {
    let rooms = client
        .state_store()
        .load_rooms_with_unsent_requests()
        .await
        .map_err(|e| anyhow!("{e}"))
        .context("finding them")?;
    for room in rooms.iter().filter_map(|id| client.get_room(id)) {
        let (waiting, _) = room.send_queue().subscribe().await.into_anyhow()?;
        for echo in waiting {
            if let LocalEchoContent::Event {
                send_handle,
                send_error: Some(QueueWedgeError::ExpiredAccessToken),
                ..
            } = echo.content
            {
                send_handle.unwedge().await.into_anyhow()?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_soft_logout_keeps_the_device() {
        let mut rejected = UnknownTokenErrorData::new();
        assert_eq!(end(&rejected), SessionEnd::DeviceRemoved);
        rejected.soft_logout = true;
        assert_eq!(end(&rejected), SessionEnd::DeviceKept);
    }
}
