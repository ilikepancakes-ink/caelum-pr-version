// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Encrypted messages that come while the user is signed out everywhere
//! (dehydrated devices, MSC3814). The server holds a device for them, which
//! is locked with a key in the secret storage. Others send it the keys of
//! their messages as they do to any device. The next device the user unlocks
//! with their recovery key opens it, takes the keys out and leaves a new one.
//!
//! There is one for the account, so whether there is follows the user's other
//! devices: removing it also empties its key's entry in the secret storage,
//! which tells those who sign in later that the user does not want it.

use anyhow::{Context as _, Result};
use caelum_core::{EncryptionEvent, EventSink, KeysWhileAway, rt};
use matrix_sdk::Client;
use matrix_sdk::encryption::VerificationState;
use matrix_sdk::encryption::dehydrated_devices::{DehydratedDeviceError, DehydratedDevices};
use matrix_sdk::encryption::secret_storage::{SecretStorageError, SecretStore};
use matrix_sdk::ruma::api::client::dehydrated_device::get_dehydrated_device;
use matrix_sdk::ruma::api::error::ErrorKind;
use matrix_sdk::ruma::events::GlobalAccountDataEventType;
use matrix_sdk::ruma::events::secret::request::SecretName;
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::ruma::{DeviceId, OwnedDeviceId};
use matrix_sdk_crypto::store::types::{DEHYDRATION_KEY_SECRET_NAME, DehydratedDeviceKey};
use tokio::sync::mpsc;
use web_time::{Duration, SystemTime, UNIX_EPOCH};

use crate::error::SdkResult as _;

/// The device's name in other apps, which may list it with the others.
const NAME: &str = "Takes messages while you are signed out";

/// How long one device is used: the server keeps everything sent to it, and
/// it can run out of keys for others to start with.
const USED_FOR: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// How often to see what became of it.
const LOOK_AGAIN: Duration = Duration::from_secs(24 * 60 * 60);
/// The same, when the server could not be asked.
const LOOK_SOON: Duration = Duration::from_secs(10 * 60);

/// How long to wait before each further try to take the keys out.
const TRY_AGAIN: [Duration; 4] = [
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(2 * 60),
    Duration::from_secs(10 * 60),
];

/// Where the store has the device last [`Seen`].
const SEEN: &[u8] = b"caelum-device-while-away";

/// What there is to do.
#[derive(Debug)]
pub(crate) enum Ask {
    /// This recovery key opens the secret storage: the user entered it, or
    /// got it as they set recovery up.
    Unlocked(String),
    /// They want the device, and entered this recovery key.
    TurnOn(String),
    TurnOff,
    /// See what other devices did.
    Look,
}

/// Does what is asked, one after the other, and replaces the device in time.
pub(crate) struct Keeper {
    asks: mpsc::UnboundedSender<Ask>,
    task: rt::JoinHandle<()>,
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Keeper {
    pub(crate) fn start(client: Client, events: EventSink) -> Self {
        let (asks, asked) = mpsc::unbounded_channel();
        let task = rt::spawn(keep(client, events, asked));
        Self { asks, task }
    }

    pub(crate) fn ask(&self, ask: Ask) {
        let _ = self.asks.send(ask);
    }

    /// To ask from elsewhere.
    pub(crate) fn asks(&self) -> mpsc::UnboundedSender<Ask> {
        self.asks.clone()
    }

    pub(crate) fn stop(&self) {
        self.task.abort();
    }
}

/// What the server has for the user.
#[derive(Debug, PartialEq)]
enum Held {
    /// It knows no such devices.
    Unsupported,
    Nothing,
    Device(OwnedDeviceId),
}

async fn held(client: &Client) -> Result<Held> {
    let request = get_dehydrated_device::msc3814::Request::new();
    match client.send(request).await {
        Ok(answer) => Ok(Held::Device(answer.device_id)),
        Err(e) => match e.client_api_error_kind() {
            Some(ErrorKind::Unrecognized) => Ok(Held::Unsupported),
            Some(ErrorKind::NotFound) => Ok(Held::Nothing),
            _ => Err(e).into_anyhow(),
        },
    }
}

/// The device the server had, and since when this one knows of it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Seen {
    device: OwnedDeviceId,
    since_ms: u64,
}

impl Seen {
    /// Whether it is time for another. A clock that went back does not put it
    /// off for good.
    fn is_due(&self, now_ms: u64) -> bool {
        now_ms.abs_diff(self.since_ms) >= USED_FOR.as_millis() as u64
    }
}

fn now_ms() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.unwrap_or_default().as_millis() as u64
}

async fn seen(client: &Client) -> Option<Seen> {
    let kept = client.state_store().get_custom_value(SEEN).await;
    serde_json::from_slice(&kept.ok()??).ok()
}

/// The device the server holds, if this one knows of any: not one the user
/// signed in with.
pub(crate) async fn device(client: &Client) -> Option<OwnedDeviceId> {
    seen(client).await.map(|seen| seen.device)
}

/// Remembers which device the server has. Says since when.
async fn see(client: &Client, device: &DeviceId) -> Result<Seen> {
    if let Some(seen) = seen(client).await.filter(|seen| seen.device == device) {
        return Ok(seen);
    }
    let seen = Seen {
        device: device.to_owned(),
        since_ms: now_ms(),
    };
    let store = client.state_store();
    let bytes = serde_json::to_vec(&seen)?;
    let kept = store.set_custom_value_no_read(SEEN, bytes).await;
    kept.into_anyhow()?;
    Ok(seen)
}

fn key_name() -> SecretName {
    SecretName::from(DEHYDRATION_KEY_SECRET_NAME)
}

/// Whether the user removed the device for good, here or elsewhere: the entry
/// of its key is there, and has none.
async fn is_unwanted(client: &Client) -> Result<bool> {
    let kind = GlobalAccountDataEventType::from(key_name());
    let entry = client.account().fetch_account_data(kind).await;
    let entry = entry.into_anyhow()?;
    let entry = entry.and_then(|entry| entry.deserialize_as_unchecked::<serde_json::Value>().ok());
    Ok(entry.is_some_and(|entry| {
        let keys = entry.get("encrypted").and_then(|keys| keys.as_object());
        keys.is_none_or(|keys| keys.is_empty())
    }))
}

async fn keep(client: Client, events: EventSink, mut asked: mpsc::UnboundedReceiver<Ask>) {
    // Whether this device is verified is known from then on.
    client
        .encryption()
        .wait_for_e2ee_initialization_tasks()
        .await;
    let mut ask = Ask::Look;
    loop {
        let done = match held(&client).await {
            Ok(Held::Unsupported) => return,
            Ok(held) => Box::pin(follow(&client, &events, held, &ask)).await,
            Err(e) => Err(e),
        };
        let mut again = LOOK_AGAIN;
        let mut next = Ask::Look;
        if let Err(e) = done {
            log::warn!("the device for messages while away: {e:#}");
            again = LOOK_SOON;
            match ask {
                Ask::TurnOn(_) | Ask::TurnOff => {
                    let failed = KeysWhileAway::Failed(explain(&e));
                    events.send(EncryptionEvent::KeysWhileAway(failed));
                }
                // The user does not wait for it, so it is tried again, unless
                // the key was replaced since.
                Ask::Unlocked(_) if !e.is::<WrongKey>() => next = ask,
                Ask::Unlocked(_) | Ask::Look => {}
            }
        }
        ask = tokio::select! {
            asked = asked.recv() => match asked {
                Some(asked) => asked,
                None => return,
            },
            () = rt::time::sleep(again) => next,
        };
    }
}

/// Does what is asked, where the server has `held`, and tells the UI.
async fn follow(client: &Client, events: &EventSink, held: Held, ask: &Ask) -> Result<()> {
    let on = match ask {
        Ask::Look => held != Held::Nothing,
        Ask::Unlocked(_) if is_unwanted(client).await? => false,
        Ask::Unlocked(key) => {
            leave(client, key, &TRY_AGAIN).await?;
            true
        }
        Ask::TurnOn(key) => {
            leave(client, key, &[]).await?;
            true
        }
        Ask::TurnOff => {
            remove(client).await?;
            false
        }
    };
    events.send(EncryptionEvent::KeysWhileAway(match on {
        true => KeysWhileAway::On,
        false => KeysWhileAway::Off,
    }));
    if let (Ask::Look, Held::Device(device)) = (ask, held) {
        renew(client, &device).await?;
    }
    Ok(())
}

/// The recovery key does not open the secret storage.
#[derive(Debug)]
struct WrongKey;

impl std::error::Error for WrongKey {}

impl std::fmt::Display for WrongKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("That recovery key or passphrase is not correct.")
    }
}

/// What to tell the user about a failure to turn it on or off.
fn explain(error: &anyhow::Error) -> String {
    match error.is::<WrongKey>() {
        true => error.to_string(),
        false => format!("Couldn’t change this: {}", crate::error::plain(&error)),
    }
}

/// Takes the keys out of the device the server has, if any, and leaves a new
/// one. Its key is the one in the secret storage, which `recovery_key` opens
/// and which gets one if it has none. `waits` are those before each further
/// try to take the keys out.
async fn leave(client: &Client, recovery_key: &str, waits: &[Duration]) -> Result<()> {
    // Others trust the device as one that the user verified.
    let signing = client.encryption().cross_signing_status().await;
    anyhow::ensure!(
        signing.is_some_and(|keys| keys.has_self_signing),
        "verify this session first"
    );
    let storage = client.encryption().secret_storage();
    let storage = match storage.open_secret_store(recovery_key.trim()).await {
        Err(SecretStorageError::SecretStorageKey(_)) => return Err(WrongKey.into()),
        opened => opened.into_anyhow()?,
    };
    let devices = client.encryption().dehydrated_devices();
    let key = match kept_key(&storage).await? {
        Some(key) => {
            take_keys_out(&devices, &key, waits).await?;
            // To replace the device later, when the storage is locked.
            devices.cache_key(&key).await.into_anyhow()?;
            key
        }
        None => devices.reset_key(&storage).await.into_anyhow()?,
    };
    let device = devices.create(Some(NAME), &key).await.into_anyhow()?;
    see(client, &device).await?;
    Ok(())
}

/// The key in the secret storage, if it is one.
async fn kept_key(storage: &SecretStore) -> Result<Option<DehydratedDeviceKey>> {
    let kept = storage.get_secret(key_name()).await.into_anyhow()?;
    Ok(kept.and_then(|key| DehydratedDeviceKey::from_base64(key).ok()))
}

/// Takes the keys of messages out of the device the server has. Nothing may
/// replace it before that, as they would be lost.
async fn take_keys_out(
    devices: &DehydratedDevices,
    key: &DehydratedDeviceKey,
    waits: &[Duration],
) -> Result<()> {
    let mut waits = waits.iter();
    loop {
        match devices.rehydrate(key).await {
            Ok(_) => return Ok(()),
            Err(DehydratedDeviceError::Crypto(e)) => {
                log::warn!("a device for messages while away does not open: {e}");
                return Ok(());
            }
            Err(e) => {
                let Some(wait) = waits.next() else {
                    return Err(e)
                        .into_anyhow()
                        .context("taking the keys of messages out");
                };
                log::info!("taking the keys of messages out: {e}");
                rt::time::sleep(*wait).await;
            }
        }
    }
}

/// Replaces the device once it was used for long enough. Of several devices of
/// the user, the first to look then does.
async fn renew(client: &Client, device: &DeviceId) -> Result<()> {
    let verified = client.encryption().verification_state().get() == VerificationState::Verified;
    if !see(client, device).await?.is_due(now_ms()) || !verified {
        return Ok(());
    }
    let devices = client.encryption().dehydrated_devices();
    if devices.renew(Some(NAME)).await.into_anyhow()?
        && let Held::Device(device) = held(client).await?
    {
        see(client, &device).await?;
    }
    Ok(())
}

/// Removes the device, and says to the user's other devices that they do not
/// want one.
async fn remove(client: &Client) -> Result<()> {
    let kind = GlobalAccountDataEventType::from(key_name());
    let nothing = Raw::new(&serde_json::json!({ "encrypted": {} }))?.cast_unchecked();
    let account = client.account();
    account
        .set_account_data_raw(kind, nothing)
        .await
        .into_anyhow()?;
    let devices = client.encryption().dehydrated_devices();
    devices.delete().await.into_anyhow()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_is_replaced_after_a_week() {
        let day = 24 * 60 * 60 * 1000;
        let seen = Seen {
            device: "DEVICE".into(),
            since_ms: 100 * day,
        };
        assert!(!seen.is_due(100 * day));
        assert!(!seen.is_due(106 * day));
        assert!(seen.is_due(107 * day));
        // Seen while the clock was wrong.
        assert!(!seen.is_due(99 * day));
        assert!(seen.is_due(day));
    }
}
