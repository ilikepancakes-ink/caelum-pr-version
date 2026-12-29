// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What the tests share: accounts, the user's other device, and waiting for
//! what they show.

use std::time::Duration;

use caelum_core::{
    AccountId, BackendCommand, BackendEvent, ConversationId, DeviceTrust, EncryptionEvent,
    LoginRequest, Message, MessageState, Notification, Protocol, RecoveryStatus, RoomEvent,
    StartMode, TimelineEvent, VerificationStage,
};
use matrix_sdk::Client;
use matrix_sdk::config::SyncSettings;
use matrix_sdk::encryption::EncryptionSettings;
use matrix_sdk::encryption::verification::VerificationRequest;
use matrix_sdk::room::MessagesOptions;
use matrix_sdk::ruma::api::client::account::register;
use matrix_sdk::ruma::api::client::uiaa::{AuthData, Dummy};
use matrix_sdk::ruma::events::key::verification::request::ToDeviceKeyVerificationRequestEvent;
use matrix_sdk::ruma::events::{AnySyncMessageLikeEvent, AnySyncTimelineEvent};
use tokio::sync::mpsc;

use crate::common::{self, STEP, login};

pub const PASSWORD: &str = "anemo-test-password";

pub fn homeserver() -> String {
    let _ = env_logger::builder().is_test(true).try_init();
    std::env::var("CAELUM_TEST_HOMESERVER")
        .expect("set CAELUM_TEST_HOMESERVER to a homeserver with open registration")
}

pub fn unique(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{prefix}{nanos:x}")
}

pub async fn register(hs: &str, user: &str) {
    let client = Client::builder().homeserver_url(hs).build().await.unwrap();
    let mut request = register::v3::Request::new();
    request.username = Some(user.into());
    request.password = Some(PASSWORD.into());
    request.auth = Some(AuthData::Dummy(Dummy::new()));
    request.inhibit_login = true;
    client.matrix_auth().register(request).await.unwrap();
}

/// The user's other client: signed in, syncing, and forwarding the
/// verification requests it receives.
pub struct OtherDevice {
    pub client: Client,
    pub requests: mpsc::UnboundedReceiver<VerificationRequest>,
}

impl OtherDevice {
    pub async fn sign_in(hs: &str, user: &str) -> Self {
        let client = Client::builder()
            .homeserver_url(hs)
            .with_encryption_settings(EncryptionSettings {
                auto_enable_cross_signing: true,
                ..Default::default()
            })
            .build()
            .await
            .unwrap();
        client
            .matrix_auth()
            .login_username(user, PASSWORD)
            .initial_device_display_name("Other device")
            .await
            .unwrap();
        client
            .encryption()
            .wait_for_e2ee_initialization_tasks()
            .await;
        let (tx, requests) = mpsc::unbounded_channel();
        client.add_event_handler(
            move |event: ToDeviceKeyVerificationRequestEvent, client: Client| {
                let tx = tx.clone();
                async move {
                    if let Some(request) = client
                        .encryption()
                        .get_verification_request(&event.sender, &event.content.transaction_id)
                        .await
                    {
                        let _ = tx.send(request);
                    }
                }
            },
        );
        let syncing = client.clone();
        tokio::spawn(async move {
            let _ = syncing.sync(SyncSettings::default()).await;
        });
        Self { client, requests }
    }
}

/// A backend running one account in a temporary data dir.
pub struct Anemo {
    pub backend: common::Anemo,
    pub dir: tempfile::TempDir,
}

impl std::ops::Deref for Anemo {
    type Target = common::Anemo;

    fn deref(&self) -> &common::Anemo {
        &self.backend
    }
}

impl Anemo {
    pub fn sign_in(hs: &str, user: &str) -> Self {
        Self::sign_in_as(login(hs, user), false)
    }

    /// Signs in on a device with a camera, which can scan QR codes.
    pub fn sign_in_with_camera(hs: &str, user: &str) -> Self {
        Self::sign_in_as(login(hs, user), true)
    }

    /// Creates `user`'s account on `hs` from Anemo's sign-in form.
    pub fn register_new(hs: &str, user: &str) -> Self {
        let register = true;
        Self::sign_in_as(
            LoginRequest {
                register,
                ..login(hs, user)
            },
            false,
        )
    }

    pub fn sign_in_as(request: LoginRequest, can_scan_qr: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mode = StartMode::Login(LoginRequest {
            password: PASSWORD.into(),
            ..request
        });
        let account = AccountId::generate(Protocol::Matrix);
        let backend = common::Anemo::start(dir.path(), account, mode, can_scan_qr);
        Self { backend, dir }
    }

    /// Fills the whole form in, the password too.
    pub fn sign_in_with(request: LoginRequest) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let account = AccountId::generate(Protocol::Matrix);
        let mode = StartMode::Login(request);
        let backend = common::Anemo::start(dir.path(), account, mode, false);
        Self { backend, dir }
    }

    pub async fn expect_trust(&self, device: DeviceTrust, recovery: RecoveryStatus) {
        self.expect(&format!("{device:?} / {recovery:?}"), |e| match e {
            BackendEvent::Encryption(EncryptionEvent::Encryption(s))
                if s.device == device && s.recovery == recovery =>
            {
                Some(())
            }
            _ => None,
        })
        .await
    }

    pub async fn stage(
        &self,
        what: &str,
        want: impl Fn(&VerificationStage) -> bool,
    ) -> VerificationStage {
        self.expect(what, |e| match e {
            BackendEvent::Encryption(EncryptionEvent::Verification(stage)) if want(stage) => {
                Some(stage.clone())
            }
            BackendEvent::Encryption(EncryptionEvent::Verification(
                VerificationStage::Cancelled(reason),
            )) => {
                panic!("{what}: verification cancelled: {reason}")
            }
            _ => None,
        })
        .await
    }

    pub async fn stop(self) {
        self.backend.stop().await;
    }

    /// Stops the backend but keeps its data, to start it again with
    /// [`Anemo::restore`].
    pub async fn stop_keeping_data(self) -> (tempfile::TempDir, AccountId) {
        let account = self.handle.account.clone();
        self.backend.stop().await;
        (self.dir, account)
    }

    /// Starts an account stopped with [`Anemo::stop_keeping_data`] again,
    /// as the app does after a restart.
    pub fn restore(dir: tempfile::TempDir, account: AccountId) -> Self {
        let backend = common::Anemo::start(dir.path(), account, StartMode::Restore, false);
        Self { backend, dir }
    }
}

/// Waits for a timeline of `room` whose messages `want` accepts.
pub async fn expect_timeline<T>(
    anemo: &Anemo,
    what: &str,
    room: &ConversationId,
    want: impl Fn(&[Message]) -> Option<T>,
) -> T {
    anemo
        .expect(what, |e| match e {
            BackendEvent::Timeline(TimelineEvent::TimelineReset {
                conversation,
                messages,
            }) if conversation == room => want(messages),
            _ => None,
        })
        .await
}

/// Waits for the open thread's timeline, as `expect_timeline` does.
pub async fn expect_thread<T>(
    anemo: &Anemo,
    what: &str,
    room: &ConversationId,
    want: impl Fn(&[Message]) -> Option<T>,
) -> T {
    anemo
        .expect(what, |e| match e {
            BackendEvent::Timeline(TimelineEvent::ThreadReset {
                conversation,
                messages,
                ..
            }) if conversation == room => want(messages),
            _ => None,
        })
        .await
}

/// The latest event of the friend's view of `room` that `find` accepts.
pub async fn friend_sees<T>(
    room: &matrix_sdk::Room,
    what: &str,
    mut find: impl FnMut(AnySyncMessageLikeEvent) -> Option<T>,
) -> T {
    tokio::time::timeout(STEP, async {
        loop {
            let chunk = room
                .messages(MessagesOptions::backward())
                .await
                .unwrap()
                .chunk;
            let found = chunk
                .iter()
                .find_map(|event| match event.raw().deserialize() {
                    Ok(AnySyncTimelineEvent::MessageLike(event)) => find(event),
                    _ => None,
                });
            if let Some(found) = found {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the friend never saw {what}"))
}

pub const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// Waits for a room list in which `room` is listed and `want` accepts it, or
/// for one without it when `want` is `None`.
pub async fn expect_listed(
    anemo: &Anemo,
    what: &str,
    room: &ConversationId,
    want: Option<&dyn Fn(&caelum_core::Conversation) -> bool>,
) {
    anemo
        .expect(what, |e| {
            let BackendEvent::Room(RoomEvent::ConversationsReset(list)) = e else {
                return None;
            };
            let found = list.iter().find(|c| c.id == *room);
            match (found, want) {
                (Some(c), Some(want)) if want(c) => Some(()),
                (None, None) => Some(()),
                _ => None,
            }
        })
        .await
}

pub async fn expect_notification(
    anemo: &Anemo,
    what: &str,
    room: &ConversationId,
    unwanted: Option<&str>,
) -> Notification {
    anemo
        .expect(what, |e| match e {
            BackendEvent::Notify(n) if Some(n.text.as_str()) == unwanted => {
                panic!("{what}: notified of {n:?}")
            }
            BackendEvent::Notify(n) if n.conversation == *room => Some(n.clone()),
            _ => None,
        })
        .await
}

/// The server name of the homeserver at `hs`.
pub async fn hs_name(hs: &str) -> String {
    let client = Client::builder().homeserver_url(hs).build().await.unwrap();
    let probe = unique("probe");
    register(hs, &probe).await;
    client
        .matrix_auth()
        .login_username(&probe, PASSWORD)
        .await
        .unwrap();
    client.user_id().unwrap().server_name().to_string()
}

/// Waits for details of `room` that `want` accepts.
pub async fn expect_details(
    anemo: &Anemo,
    what: &str,
    room: &ConversationId,
    want: impl Fn(&caelum_core::ConversationDetails) -> bool,
) {
    anemo
        .expect(what, |e| match e {
            BackendEvent::Room(RoomEvent::Details(d)) if d.conversation == *room && want(d) => {
                Some(())
            }
            _ => None,
        })
        .await
}

/// Whether a plain client can read an encrypted message, once its key had
/// time to arrive.
pub async fn read_by_client(client: &Client, room: &ConversationId, event: &str) -> bool {
    let room = matrix_sdk::ruma::OwnedRoomId::try_from(room.0.as_str()).unwrap();
    let event = matrix_sdk::ruma::OwnedEventId::try_from(event).unwrap();
    let room = client.get_room(&room).expect("the room");
    let read = async || {
        let event = room.event(&event, None).await.unwrap();
        event.encryption_info().is_some()
    };
    // Its key comes apart from it.
    for _ in 0..10 {
        if read().await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    false
}

/// Waits until an own message is sent, and returns its event ID.
pub async fn sent(anemo: &Anemo, room: &ConversationId, body: &str) -> String {
    expect_timeline(anemo, "the message sent", room, |messages| {
        messages
            .iter()
            .find(|m| m.body == body && m.state != MessageState::Sending)
            .and_then(|m| m.event_id.clone())
    })
    .await
}

pub async fn expect_recovery_key(anemo: &Anemo) -> String {
    anemo
        .expect("a recovery key", |e| match e {
            BackendEvent::Encryption(EncryptionEvent::RecoveryKey(key)) => Some(key.clone()),
            BackendEvent::Encryption(EncryptionEvent::RecoveryFailed(reason)) => {
                panic!("recovery: {reason}")
            }
            _ => None,
        })
        .await
}

pub async fn sign_out(anemo: Anemo) {
    anemo.handle.send(BackendCommand::Logout);
    anemo
        .expect("signed out", |e| {
            matches!(e, BackendEvent::LoggedOut).then_some(())
        })
        .await;
}

impl Anemo {
    /// Waits for the room that the user asked for. The lists may have it
    /// before that, so the last ones are seen again after.
    pub async fn ready(&self, what: &str) -> ConversationId {
        let (mut rooms, mut spaces) = (None, None);
        let id = self
            .expect(what, |e| {
                match e {
                    BackendEvent::Room(RoomEvent::ConversationReady(id)) => {
                        return Some(id.clone());
                    }
                    BackendEvent::Room(RoomEvent::ConversationsReset(_)) => rooms = Some(e.clone()),
                    BackendEvent::Room(RoomEvent::Spaces(_)) => spaces = Some(e.clone()),
                    _ => {}
                }
                None
            })
            .await;
        *self.again.lock().unwrap() = rooms.into_iter().chain(spaces).collect();
        id
    }

    pub async fn members(
        &self,
        what: &str,
        room: &ConversationId,
        want: impl Fn(&[caelum_core::Member]) -> bool,
    ) {
        self.expect(what, |e| match e {
            BackendEvent::Room(RoomEvent::Members {
                conversation,
                members,
            }) if conversation == room && want(members) => Some(()),
            _ => None,
        })
        .await
    }

    pub async fn done(&self, what: &str) {
        self.expect(what, |e| match e {
            BackendEvent::Done(_) => Some(()),
            _ => None,
        })
        .await
    }
}

pub fn room_settings(
    want: impl Fn(&caelum_core::RoomSettings) -> bool,
) -> impl Fn(&caelum_core::ConversationDetails) -> bool {
    move |d| d.room.as_ref().is_some_and(&want)
}

/// A 1×1 PNG.
pub const PIXEL_PNG: [u8; 70] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 218, 99, 100, 248, 207, 80, 15, 0, 3,
    134, 1, 128, 90, 52, 125, 107, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];
