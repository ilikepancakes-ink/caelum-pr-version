// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Says in the user's profile while they are in a call (MSC4426).
//!
//! A profile keeps what is in it, so what this device put there is noted
//! down: if the app closes during a call without getting to take it out, it
//! does at the next start.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use caelum_core::now_ms;
use caelum_core::rt::{self, JoinHandle};
use matrix_sdk::Client;
use matrix_sdk::ruma::profile::{Call, CallProfileField, ProfileFieldName, ProfileFieldValue};
use matrix_sdk::ruma::{SecondsSinceUnixEpoch, UInt};
use tokio::sync::watch;
use web_time::Duration;

use crate::error::SdkResult as _;
use crate::people;

/// How long a call lasts before the profile says so, in milliseconds: people
/// need not hear of one that ends right away.
const SETTLED: i64 = 3_000;

/// How long to wait after the server could not be told, which doubles each
/// time.
const AGAIN: Duration = Duration::from_secs(15);
const LONGEST_WAIT: Duration = Duration::from_secs(10 * 60);

/// How long signing out and closing the app wait for it.
const FAREWELL: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Say {
    Calls,
    /// The user does not want others to know.
    Nothing,
    /// The session ends.
    Goodbye,
}

impl Say {
    fn new(calls: bool) -> Self {
        match calls {
            true => Say::Calls,
            false => Say::Nothing,
        }
    }
}

pub(crate) struct InCall {
    say: watch::Sender<Say>,
    task: JoinHandle<()>,
}

impl InCall {
    /// `joined` is since when the user is in a call, in milliseconds.
    pub(crate) fn start(
        client: Client,
        dir: &Path,
        joined: watch::Receiver<Option<i64>>,
        shares: bool,
    ) -> Self {
        let (say, said) = watch::channel(Say::new(shares));
        let task = rt::spawn(follow(client, dir.join("matrix-in-call"), joined, said));
        Self { say, task }
    }

    /// Lets others know of calls from now on, or no longer.
    pub(crate) fn share(&self, shares: bool) {
        self.say.send_replace(Say::new(shares));
    }

    /// Takes out what is there, before the session ends.
    pub(crate) async fn finish(&mut self) {
        self.say.send_replace(Say::Goodbye);
        if rt::time::timeout(FAREWELL, &mut self.task).await.is_err() {
            log::warn!("your profile may still say that you are in a call");
            self.task.abort();
        }
    }
}

async fn follow(
    client: Client,
    file: PathBuf,
    mut joined: watch::Receiver<Option<i64>>,
    mut say: watch::Receiver<Say>,
) {
    // What this device put in the profile, and whether that surely worked.
    let mut there = noted(&file);
    let mut sure = true;
    let mut wait = AGAIN;
    loop {
        let now = *say.borrow_and_update();
        let call = *joined.borrow_and_update();
        let wanted = call.filter(|_| now == Say::Calls);
        let mut look_again = None;
        let left = wanted.map_or(0, |since| since + SETTLED - now_ms());
        if wanted != there || !sure {
            if left > 0 {
                look_again = Some(Duration::from_millis(left.min(SETTLED) as u64));
            } else {
                let done = match wanted {
                    Some(since) => {
                        (there, sure) = (wanted, false);
                        put(&client, &file, since).await
                    }
                    None => take_out(&client, &file, there).await,
                };
                match done {
                    Ok(()) => (there, sure, wait) = (wanted, true, AGAIN),
                    Err(e) => {
                        log::info!("saying whether you are in a call: {e:#}");
                        look_again = Some(wait);
                        wait = (wait * 2).min(LONGEST_WAIT);
                    }
                }
            }
        }
        if now == Say::Goodbye {
            return;
        }
        tokio::select! {
            Ok(()) = joined.changed() => {}
            changed = say.changed() => if changed.is_err() {
                return;
            },
            () = async {
                match look_again {
                    Some(wait) => rt::time::sleep(wait).await,
                    None => std::future::pending().await,
                }
            } => {}
        }
    }
}

/// Since when the user was in the call that this device put in the profile,
/// if it is still there.
fn noted(file: &Path) -> Option<i64> {
    let since = caelum_core::fs::read_to_string(file).ok()?;
    since.trim().parse().ok()
}

/// As the profile has it.
fn seconds(since: i64) -> Option<SecondsSinceUnixEpoch> {
    UInt::try_from(since / 1000).ok().map(SecondsSinceUnixEpoch)
}

async fn put(client: &Client, file: &Path, since: i64) -> Result<()> {
    if !people::can_set(client, ProfileFieldName::Call).await? {
        return Ok(());
    }
    // First, as the app may close at any time.
    caelum_core::fs::write_atomic(file, since.to_string().as_bytes()).context("noting it down")?;
    let mut call = CallProfileField::new();
    call.call_joined_ts = seconds(since);
    client
        .account()
        .set_profile_field(ProfileFieldValue::Call(call))
        .await
        .into_anyhow()
}

/// Takes the call out of the profile, unless it is another one: the user may
/// be in that on another device.
async fn take_out(client: &Client, file: &Path, there: Option<i64>) -> Result<()> {
    if !caelum_core::fs::exists(file) {
        return Ok(());
    }
    let account = client.account();
    let profile = account.fetch_user_profile().await.into_anyhow()?.data;
    let shown = profile.get_static::<Call>().ok().flatten();
    if shown.is_some_and(|call| call.call_joined_ts == there.and_then(seconds)) {
        account
            .delete_profile_field(ProfileFieldName::Call)
            .await
            .into_anyhow()?;
    }
    caelum_core::fs::remove_file(file).context("forgetting it")
}
