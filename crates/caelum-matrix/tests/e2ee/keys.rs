// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Recovery, and the keys of messages from while no device was there.

use caelum_core::{
    AccountCommand, AccountEvent, BackendEvent, ConversationCommand, ConversationId, DeviceTrust,
    EncryptionCommand, EncryptionEvent, KeysWhileAway, MessageCommand, MessageKind, MessageState,
    RecoveryStatus, ResetAuth, RoomCommand, TimelineEvent,
};
use matrix_sdk::ruma::api::client::dehydrated_device::get_dehydrated_device;
use matrix_sdk::ruma::api::client::room::create_room;
use matrix_sdk::ruma::events::room::message::RoomMessageEventContent;
use matrix_sdk_crypto::store::types::DehydratedDeviceKey;

use crate::support::{
    Anemo, OtherDevice, PASSWORD, expect_listed, expect_recovery_key, expect_timeline, homeserver,
    register, sign_out, unique,
};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn recovery_key_verifies_a_new_device() {
    let hs = homeserver();
    let user = unique("recover");
    register(&hs, &user).await;
    let other = OtherDevice::sign_in(&hs, &user).await;
    let key = other.client.encryption().recovery().enable().await.unwrap();

    let anemo = Anemo::sign_in(&hs, &user);
    anemo
        .expect_trust(DeviceTrust::Unverified, RecoveryStatus::Incomplete)
        .await;

    anemo
        .handle
        .send(EncryptionCommand::Recover("not the key".into()));
    let failure = anemo
        .expect("wrong key rejected", |e| match e {
            BackendEvent::Encryption(EncryptionEvent::RecoveryFailed(reason)) => {
                Some(reason.clone())
            }
            BackendEvent::Encryption(EncryptionEvent::RecoveryUnlocked) => {
                panic!("a wrong key unlocked recovery")
            }
            _ => None,
        })
        .await;
    assert!(failure.contains("not correct"), "{failure}");

    anemo.handle.send(EncryptionCommand::Recover(key));
    anemo
        .expect("recovery unlocked", |e| {
            matches!(
                e,
                BackendEvent::Encryption(EncryptionEvent::RecoveryUnlocked)
            )
            .then_some(())
        })
        .await;
    anemo
        .expect_trust(DeviceTrust::Verified, RecoveryStatus::Enabled)
        .await;
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn recovery_set_up_here_unlocks_a_second_device() {
    let hs = homeserver();
    let user = unique("setup");
    register(&hs, &user).await;

    // The first sign-in creates the cross-signing identity, so this device
    // starts verified, with recovery not yet set up.
    let first = Anemo::sign_in(&hs, &user);
    first
        .expect_trust(DeviceTrust::Verified, RecoveryStatus::Disabled)
        .await;
    first
        .handle
        .send(EncryptionCommand::EnableRecovery { passphrase: None });
    let key = first
        .expect("new recovery key", |e| match e {
            BackendEvent::Encryption(EncryptionEvent::RecoveryKey(key)) => Some(key.clone()),
            BackendEvent::Encryption(EncryptionEvent::RecoveryFailed(reason)) => {
                panic!("enabling recovery: {reason}")
            }
            _ => None,
        })
        .await;
    first
        .expect_trust(DeviceTrust::Verified, RecoveryStatus::Enabled)
        .await;
    first.stop().await;

    let second = Anemo::sign_in(&hs, &user);
    second
        .expect_trust(DeviceTrust::Unverified, RecoveryStatus::Incomplete)
        .await;
    second.handle.send(EncryptionCommand::Recover(key));
    second
        .expect_trust(DeviceTrust::Verified, RecoveryStatus::Enabled)
        .await;
    second.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn a_lost_recovery_key_is_reset_on_a_new_device() {
    let hs = homeserver();
    let user = unique("lostkey");
    register(&hs, &user).await;
    let other = OtherDevice::sign_in(&hs, &user).await;
    let old_key = other.client.encryption().recovery().enable().await.unwrap();

    let anemo = Anemo::sign_in(&hs, &user);
    anemo
        .expect_trust(DeviceTrust::Unverified, RecoveryStatus::Incomplete)
        .await;
    anemo.handle.send(EncryptionCommand::ResetRecovery {
        password: None,
        passphrase: None,
    });
    assert_eq!(
        reset_needs(&anemo, "the password asked for").await,
        ResetAuth::Password { retry: false }
    );
    anemo.handle.send(EncryptionCommand::ResetRecovery {
        password: Some("not the password".into()),
        passphrase: None,
    });
    assert_eq!(
        reset_needs(&anemo, "a wrong password refused").await,
        ResetAuth::Password { retry: true }
    );
    anemo.handle.send(EncryptionCommand::ResetRecovery {
        password: Some(PASSWORD.into()),
        passphrase: None,
    });
    let new_key = expect_recovery_key(&anemo).await;
    anemo
        .expect_trust(DeviceTrust::Verified, RecoveryStatus::Enabled)
        .await;
    anemo.stop().await;

    expect_keys_on_a_new_device(&hs, &user, &old_key, &new_key).await;
}

/// A verified device makes a new recovery key without resetting anything
/// else.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn a_verified_device_makes_a_new_recovery_key() {
    let hs = homeserver();
    let user = unique("newkey");
    register(&hs, &user).await;
    let first = Anemo::sign_in(&hs, &user);
    first
        .expect_trust(DeviceTrust::Verified, RecoveryStatus::Disabled)
        .await;
    // The passphrases chosen unlock what the keys do.
    let (old, new) = ("an old sentence of words", "a new sentence of words");
    first.handle.send(EncryptionCommand::EnableRecovery {
        passphrase: Some(old.into()),
    });
    let old_key = expect_recovery_key(&first).await;
    first.handle.send(EncryptionCommand::ResetRecovery {
        password: None,
        passphrase: Some(new.into()),
    });
    let new_key = first
        .expect("a new key", |e| match e {
            BackendEvent::Encryption(EncryptionEvent::RecoveryKey(key)) => Some(key.clone()),
            BackendEvent::Encryption(EncryptionEvent::ResetNeeds(auth)) => {
                panic!("a verified device was asked for {auth:?}")
            }
            BackendEvent::Encryption(EncryptionEvent::RecoveryFailed(reason)) => {
                panic!("resetting the key: {reason}")
            }
            _ => None,
        })
        .await;
    assert_ne!(old_key, new_key);
    first.stop().await;

    expect_keys_on_a_new_device(&hs, &user, &old_key, &new_key).await;
    expect_keys_on_a_new_device(&hs, &user, old, new).await;
}

async fn reset_needs(anemo: &Anemo, what: &str) -> ResetAuth {
    anemo
        .expect(what, |e| match e {
            BackendEvent::Encryption(EncryptionEvent::ResetNeeds(auth)) => Some(auth.clone()),
            BackendEvent::Encryption(EncryptionEvent::RecoveryFailed(reason)) => {
                panic!("{what}: {reason}")
            }
            _ => None,
        })
        .await
}

/// On a new device, `old_key` no longer unlocks recovery and `new_key`
/// does.
async fn expect_keys_on_a_new_device(hs: &str, user: &str, old_key: &str, new_key: &str) {
    let next = Anemo::sign_in(hs, user);
    next.expect_trust(DeviceTrust::Unverified, RecoveryStatus::Incomplete)
        .await;
    next.handle.send(EncryptionCommand::Recover(old_key.into()));
    next.expect("the old key refused", |e| match e {
        BackendEvent::Encryption(EncryptionEvent::RecoveryFailed(_)) => Some(()),
        BackendEvent::Encryption(EncryptionEvent::RecoveryUnlocked) => {
            panic!("the old key still works")
        }
        _ => None,
    })
    .await;
    next.handle.send(EncryptionCommand::Recover(new_key.into()));
    next.expect_trust(DeviceTrust::Verified, RecoveryStatus::Enabled)
        .await;
    next.stop().await;
}

/// Waits until messages that come while the user is signed out everywhere can
/// be read later, or no longer.
async fn expect_while_away(anemo: &Anemo, wanted: KeysWhileAway) {
    anemo
        .expect(&format!("while away: {wanted:?}"), |e| match e {
            BackendEvent::Encryption(EncryptionEvent::KeysWhileAway(state)) => {
                if let (KeysWhileAway::Failed(reason), KeysWhileAway::On | KeysWhileAway::Off) =
                    (state, &wanted)
                {
                    panic!("while away: {reason}");
                }
                (*state == wanted).then_some(())
            }
            _ => None,
        })
        .await;
}

/// A dehydrated device takes the keys of what comes while the user is signed
/// out everywhere, and the recovery key opens it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn messages_from_while_signed_out_are_read_later() {
    let hs = homeserver();
    let (alice, bob) = (unique("alice"), unique("bob"));
    register(&hs, &alice).await;
    register(&hs, &bob).await;
    let bob = OtherDevice::sign_in(&hs, &bob).await;
    let name = bob.client.user_id().unwrap().server_name().to_owned();
    let alice_id = matrix_sdk::ruma::UserId::parse(format!("@{alice}:{name}")).unwrap();

    let first = Anemo::sign_in(&hs, &alice);
    expect_while_away(&first, KeysWhileAway::Off).await;
    first
        .handle
        .send(EncryptionCommand::EnableRecovery { passphrase: None });
    let key = expect_recovery_key(&first).await;
    expect_while_away(&first, KeysWhileAway::On).await;

    let mut create = create_room::v3::Request::new();
    create.invite = vec![alice_id.clone()];
    let there = bob.client.create_room(create).await.unwrap();
    there.enable_encryption().await.unwrap();
    let room = ConversationId(there.room_id().to_string());
    expect_listed(&first, "invited", &room, Some(&|c| c.invite.is_some())).await;
    first.handle.send(ConversationCommand::AnswerInvite {
        conversation: room.clone(),
        accept: true,
    });
    expect_listed(&first, "joined", &room, Some(&|c| c.invite.is_none())).await;

    // It is no session of the user.
    let sessions = async |anemo: &Anemo| {
        anemo.handle.send(AccountCommand::ListDevices);
        anemo
            .expect("the sessions", |e| match e {
                BackendEvent::Account(AccountEvent::Devices(devices)) => devices.clone().ok(),
                _ => None,
            })
            .await
    };
    let listed = sessions(&first).await;
    assert!(listed.len() == 1 && listed[0].current, "{listed:?}");
    sign_out(first).await;

    // Signed out everywhere: the server lists what is left.
    let left = async || {
        let devices = bob.client.encryption();
        let devices = devices.request_user_identity(&alice_id).await.map(|_| ());
        devices.unwrap();
        let devices = bob.client.encryption().get_user_devices(&alice_id).await;
        let devices = devices.unwrap();
        devices
            .devices()
            .map(|d| (d.is_dehydrated(), d.is_cross_signed_by_owner()))
            .collect::<Vec<_>>()
    };
    assert_eq!(left().await, [(true, true)]);
    there
        .send(RoomMessageEventContent::text_plain("are you there?"))
        .await
        .unwrap();

    let second = Anemo::sign_in(&hs, &alice);
    expect_while_away(&second, KeysWhileAway::On).await;
    expect_listed(&second, "the room there", &room, Some(&|_| true)).await;
    second
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    expect_timeline(&second, "a message without its key", &room, |messages| {
        messages
            .iter()
            .any(|m| m.kind == MessageKind::Undecryptable)
            .then_some(())
    })
    .await;
    second.handle.send(EncryptionCommand::Recover(key.clone()));
    // The open room shows it by itself, and another device is left there.
    let (mut read, mut left_another) = (false, false);
    second
        .expect("the message readable", |e| {
            match e {
                BackendEvent::Timeline(
                    TimelineEvent::TimelineReset { messages, .. }
                    | TimelineEvent::MessagesUpserted { messages, .. },
                ) => read |= messages.iter().any(|m| m.body == "are you there?"),
                BackendEvent::Encryption(EncryptionEvent::KeysWhileAway(KeysWhileAway::On)) => {
                    left_another = true;
                }
                _ => {}
            }
            (read && left_another).then_some(())
        })
        .await;
    let listed = sessions(&second).await;
    assert!(listed.len() == 1 && listed[0].current, "{listed:?}");

    // Turned off, it stays so for those who sign in later.
    second.handle.send(EncryptionCommand::StopKeysWhileAway);
    expect_while_away(&second, KeysWhileAway::Off).await;
    sign_out(second).await;
    assert_eq!(left().await, []);
    let third = Anemo::sign_in(&hs, &alice);
    expect_while_away(&third, KeysWhileAway::Off).await;
    let turn_on = |key: &str| EncryptionCommand::TakeKeysWhileAway {
        recovery_key: key.into(),
    };
    third.handle.send(turn_on(&key));
    let failed = |reason: &str| KeysWhileAway::Failed(reason.into());
    let unverified = "Couldn’t change this: verify this session first";
    expect_while_away(&third, failed(unverified)).await;
    third.handle.send(EncryptionCommand::Recover(key.clone()));
    third
        .expect_trust(DeviceTrust::Verified, RecoveryStatus::Enabled)
        .await;
    expect_while_away(&third, KeysWhileAway::Off).await;

    // Until the user turns it on again.
    third.handle.send(turn_on("not the key"));
    let wrong = "That recovery key or passphrase is not correct.";
    expect_while_away(&third, failed(wrong)).await;
    third.handle.send(turn_on(&key));
    expect_while_away(&third, KeysWhileAway::On).await;

    // Signing out everywhere ends it too, which the settings warn of.
    third.handle.send(AccountCommand::SignOutEverywhere);
    third
        .expect("signed out", |e| {
            matches!(e, BackendEvent::LoggedOut).then_some(())
        })
        .await;
    assert_eq!(left().await, []);
}

/// A client that was started again replaces the dehydrated device with the
/// key it kept (a Caelum patch of the SDK).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn a_dehydrated_device_is_replaced_without_the_recovery_key() {
    let hs = homeserver();
    let user = unique("dehydrated");
    register(&hs, &user).await;
    let device = OtherDevice::sign_in(&hs, &user).await;
    let devices = device.client.encryption().dehydrated_devices();
    let held = async || {
        let request = get_dehydrated_device::msc3814::Request::new();
        let answer = device.client.send(request).await;
        answer.ok().map(|answer| answer.device_id)
    };
    assert!(!devices.renew(None).await.unwrap(), "no key to do it with");
    assert_eq!(held().await, None);

    let key = DehydratedDeviceKey::new();
    let first = devices.create(None, &key).await.unwrap();
    assert!(!devices.renew(None).await.unwrap(), "the key is not kept");
    devices.cache_key(&key).await.unwrap();
    assert!(devices.renew(None).await.unwrap());
    let second = held().await.expect("another device");
    assert_ne!(first, second);

    // Another client replaced it, and has another key.
    let other = DehydratedDeviceKey::new();
    let third = devices.create(None, &other).await.unwrap();
    assert!(!devices.renew(None).await.unwrap(), "not ours to replace");
    assert_eq!(held().await, Some(third));

    // Another client removed it.
    devices.delete().await.unwrap();
    devices.cache_key(&key).await.unwrap();
    assert!(!devices.renew(None).await.unwrap(), "it stays removed");
    assert_eq!(held().await, None);
}

/// The keys of messages go to a file, and from there to a device that has
/// no other way to them.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a test homeserver; see the module docs"]
async fn message_keys_go_to_another_device_in_a_file() {
    let hs = homeserver();
    let user = unique("keys");
    register(&hs, &user).await;
    let first = Anemo::sign_in(&hs, &user);
    first.handle.send(RoomCommand::CreateRoom {
        name: "Notes".into(),
        private: true,
        invite: Vec::new(),
        space: None,
    });
    let room = first.ready("the room").await;
    first
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    first.handle.send(MessageCommand::SendText {
        conversation: room.clone(),
        body: "buy bread".into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    });
    expect_timeline(&first, "the message sent", &room, |messages| {
        messages
            .iter()
            .any(|m| m.body == "buy bread" && m.state == MessageState::Sent)
            .then_some(())
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keys.txt");
    first.handle.send(EncryptionCommand::ExportKeys {
        path: path.clone(),
        passphrase: "over the hills".into(),
    });
    let exported = first
        .expect("the keys saved", |e| match e {
            BackendEvent::Encryption(EncryptionEvent::KeysExported(result)) => Some(result.clone()),
            _ => None,
        })
        .await;
    assert_eq!(exported, Ok(path.clone()));
    let file = std::fs::read_to_string(&path).unwrap();
    assert!(file.starts_with("-----BEGIN MEGOLM SESSION DATA-----"));
    first.stop().await;

    let second = Anemo::sign_in(&hs, &user);
    expect_listed(&second, "the room there", &room, Some(&|_| true)).await;
    second
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    expect_timeline(&second, "a message without its key", &room, |messages| {
        messages
            .iter()
            .any(|m| m.kind == MessageKind::Undecryptable)
            .then_some(())
    })
    .await;
    let imported = async |path: &std::path::Path, passphrase: &str| {
        second.handle.send(EncryptionCommand::ImportKeys {
            path: path.to_owned(),
            passphrase: passphrase.into(),
        });
        second
            .expect("the file read", |e| match e {
                BackendEvent::Encryption(EncryptionEvent::KeysImported(result)) => {
                    Some(result.clone())
                }
                _ => None,
            })
            .await
    };
    let refused = imported(&path, "far away").await.unwrap_err();
    assert!(refused.contains("passphrase"), "{refused}");
    let other = dir.path().join("other.txt");
    std::fs::write(&other, "a shopping list").unwrap();
    let refused = imported(&other, "far away").await.unwrap_err();
    assert!(refused.contains("no message keys"), "{refused}");
    assert_eq!(imported(&path, "over the hills").await, Ok(1));
    // The open room shows it by itself.
    second
        .expect("the message readable", |e| match e {
            BackendEvent::Timeline(
                TimelineEvent::TimelineReset { messages, .. }
                | TimelineEvent::MessagesUpserted { messages, .. },
            ) => messages.iter().any(|m| m.body == "buy bread").then_some(()),
            _ => None,
        })
        .await;
    assert_eq!(imported(&path, "over the hills").await, Ok(0));
    second.stop().await;
}
