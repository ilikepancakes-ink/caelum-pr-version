// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Verifying devices and people, by emoji and by QR code.

use caelum_core::{
    AccountCommand, BackendEvent, ConversationCommand, ConversationId, DeviceTrust, Doubt,
    EncryptionCommand, EncryptionEvent, IdentityChange, IdentityTrust, MessageCommand,
    RecoveryStatus, RoomEvent, VerificationPeer, VerificationStage,
};
use futures_util::StreamExt as _;
use matrix_sdk::encryption::CrossSigningResetAuthType;
use matrix_sdk::encryption::verification::{
    QrVerificationData, QrVerificationState, SasState, SasVerification, VerificationRequest,
    VerificationRequestState,
};
use matrix_sdk::ruma::events::key::verification::VerificationMethod;
use matrix_sdk::ruma::events::room::message::RoomMessageEventContent;

use crate::common::{STEP, read_qr};
use crate::support::{
    Anemo, OtherDevice, PASSWORD, expect_listed, expect_timeline, homeserver, hs_name,
    read_by_client, register, sent, unique,
};

/// Plays the other device's side of an emoji verification and returns the
/// emojis it showed. With `starts` it starts the emoji exchange as soon as the
/// request is ready, whichever side sent it; without, it waits for Anemo
/// to start, like a client waiting for its user to pick a method.
async fn other_side(request: VerificationRequest, starts: bool) -> Vec<String> {
    // The request can report `Done` before the emoji loop sees it, so the
    // emojis are kept outside that loop.
    let emojis = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut changes = request.changes();
    let mut state = request.state();
    loop {
        log::debug!("other device request: {state:?}");
        match state {
            VerificationRequestState::Requested { .. } => request.accept().await.unwrap(),
            VerificationRequestState::Ready { .. } if starts => {
                request.start_sas().await.unwrap();
            }
            VerificationRequestState::Transitioned { verification, .. } => {
                let sas = verification.sas().expect("emoji verification");
                // A simultaneous start replaces the exchange; follow the new one.
                tokio::select! {
                    () = other_side_sas(sas, emojis.clone()) => return emojis.lock().unwrap().clone(),
                    next = changes.next() => {
                        state = next.expect("request changes");
                        continue;
                    }
                }
            }
            VerificationRequestState::Done if !emojis.lock().unwrap().is_empty() => {
                return emojis.lock().unwrap().clone();
            }
            VerificationRequestState::Done | VerificationRequestState::Cancelled(_) => {
                panic!("request ended early: {state:?}")
            }
            _ => {}
        }
        state = changes.next().await.expect("request changes");
    }
}

async fn other_side_sas(
    sas: SasVerification,
    emojis: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
) {
    let mut changes = sas.changes();
    let mut state = sas.state();
    loop {
        log::debug!("other device sas: {state:?}");
        match state {
            SasState::Started { .. } => sas.accept().await.unwrap(),
            SasState::KeysExchanged { .. } => {
                *emojis.lock().unwrap() = sas
                    .emoji()
                    .expect("emojis")
                    .iter()
                    .map(|e| e.symbol.to_owned())
                    .collect();
                sas.confirm().await.unwrap();
            }
            SasState::Done { .. } => return,
            SasState::Cancelled(info) => panic!("emoji verification cancelled: {info:?}"),
            _ => {}
        }
        state = changes.next().await.expect("sas changes");
    }
}

fn emoji_symbols(stage: &VerificationStage) -> Vec<String> {
    match stage {
        VerificationStage::Compare { emojis, .. } => {
            emojis.iter().map(|e| e.symbol.clone()).collect()
        }
        _ => unreachable!(),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn this_device_asks_another_to_verify_it() {
    outgoing_verification(false).await;
}

/// Both devices start the emoji exchange at once; the protocol picks one.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn this_device_asks_and_both_start() {
    outgoing_verification(true).await;
}

async fn outgoing_verification(other_starts: bool) {
    let hs = homeserver();
    let user = unique("outgoing");
    register(&hs, &user).await;
    let mut other = OtherDevice::sign_in(&hs, &user).await;

    let anemo = Anemo::sign_in(&hs, &user);
    anemo
        .expect_trust(DeviceTrust::Unverified, RecoveryStatus::Disabled)
        .await;
    anemo.handle.send(EncryptionCommand::StartVerification);
    anemo
        .stage("waiting", |s| *s == VerificationStage::Waiting)
        .await;

    let request = tokio::time::timeout(STEP, other.requests.recv())
        .await
        .expect("no request reached the other device")
        .unwrap();
    let other_side = tokio::spawn(other_side(request, other_starts));

    let compare = anemo
        .stage("emojis", |s| matches!(s, VerificationStage::Compare { .. }))
        .await;
    anemo
        .handle
        .send(EncryptionCommand::ConfirmVerification(true));
    anemo.stage("done", |s| *s == VerificationStage::Done).await;
    let theirs = tokio::time::timeout(STEP, other_side)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(emoji_symbols(&compare), theirs);
    assert_eq!(theirs.len(), 7);
    anemo
        .expect_trust(DeviceTrust::Verified, RecoveryStatus::Disabled)
        .await;
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn another_device_asks_to_verify_this_one() {
    incoming_verification(true).await;
}

/// The requesting device waits after the request is accepted, so Anemo
/// starts the emoji exchange itself.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn another_device_asks_but_leaves_the_start_to_this_one() {
    incoming_verification(false).await;
}

async fn incoming_verification(other_starts: bool) {
    let hs = homeserver();
    let user = unique("incoming");
    register(&hs, &user).await;
    let other = OtherDevice::sign_in(&hs, &user).await;

    let anemo = Anemo::sign_in(&hs, &user);
    anemo
        .expect_trust(DeviceTrust::Unverified, RecoveryStatus::Disabled)
        .await;

    let own = other.client.user_id().unwrap().to_owned();
    let identity = other
        .client
        .encryption()
        .get_user_identity(&own)
        .await
        .unwrap()
        .expect("own identity");
    let request = identity.request_verification().await.unwrap();
    let other_side = tokio::spawn(other_side(request, other_starts));

    let incoming = anemo
        .stage("incoming request", |s| {
            matches!(s, VerificationStage::Incoming { .. })
        })
        .await;
    assert_eq!(
        incoming,
        VerificationStage::Incoming {
            device: "Other device".into()
        }
    );
    anemo.handle.send(EncryptionCommand::AcceptVerification);
    let compare = anemo
        .stage("emojis", |s| matches!(s, VerificationStage::Compare { .. }))
        .await;
    anemo
        .handle
        .send(EncryptionCommand::ConfirmVerification(true));
    anemo.stage("done", |s| *s == VerificationStage::Done).await;
    let theirs = tokio::time::timeout(STEP, other_side)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(emoji_symbols(&compare), theirs);
    anemo
        .expect_trust(DeviceTrust::Verified, RecoveryStatus::Disabled)
        .await;
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn mismatched_emojis_cancel_the_verification() {
    let hs = homeserver();
    let user = unique("mismatch");
    register(&hs, &user).await;
    let mut other = OtherDevice::sign_in(&hs, &user).await;

    let anemo = Anemo::sign_in(&hs, &user);
    anemo
        .expect_trust(DeviceTrust::Unverified, RecoveryStatus::Disabled)
        .await;
    anemo.handle.send(EncryptionCommand::StartVerification);
    let request = tokio::time::timeout(STEP, other.requests.recv())
        .await
        .expect("no request reached the other device")
        .unwrap();
    // The other side panics when the flow is cancelled; that is expected.
    let _other_side = tokio::spawn(other_side(request, false));

    anemo
        .stage("emojis", |s| matches!(s, VerificationStage::Compare { .. }))
        .await;
    anemo
        .handle
        .send(EncryptionCommand::ConfirmVerification(false));
    let reason = anemo
        .expect("cancellation", |e| match e {
            BackendEvent::Encryption(EncryptionEvent::Verification(
                VerificationStage::Cancelled(reason),
            )) => Some(reason.clone()),
            BackendEvent::Encryption(EncryptionEvent::Verification(VerificationStage::Done)) => {
                panic!("mismatched emojis verified the device")
            }
            _ => None,
        })
        .await;
    assert!(reason.contains("did not match"), "{reason}");
    anemo.stop().await;
}

/// Waits for a room list in which `room`'s other person has `trust`.
async fn expect_peer(
    anemo: &Anemo,
    what: &str,
    room: &ConversationId,
    user: &str,
    trust: IdentityTrust,
) {
    expect_listed(
        anemo,
        what,
        room,
        Some(&|c| {
            c.peer
                .as_ref()
                .is_some_and(|p| p.user_id == user && p.trust == trust)
        }),
    )
    .await
}

async fn expect_with(anemo: &Anemo, name: &str) {
    anemo
        .expect("who the verification is with", |e| match e {
            BackendEvent::Encryption(EncryptionEvent::VerificationWith(
                VerificationPeer::User(n),
            )) if n.contains(name) => Some(()),
            _ => None,
        })
        .await
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn people_verify_each_other_and_see_identity_changes() {
    let hs = homeserver();
    let alice = unique("alice");
    let bob = unique("bob");
    register(&hs, &alice).await;
    register(&hs, &bob).await;
    let alice_anemo = Anemo::sign_in(&hs, &alice);
    let bob_anemo = Anemo::sign_in(&hs, &bob);
    // Signing in sets up cross-signing, which verifies each first device.
    for anemo in [&alice_anemo, &bob_anemo] {
        anemo
            .expect("a verified device", |e| match e {
                BackendEvent::Encryption(EncryptionEvent::Encryption(s))
                    if s.device == DeviceTrust::Verified =>
                {
                    Some(())
                }
                _ => None,
            })
            .await;
    }
    let bob_id = format!("@{bob}:{}", hs_name(&hs).await);

    // A direct chat, joined by both, with a message so keys are exchanged.
    alice_anemo
        .handle
        .send(AccountCommand::AddContact(bob_id.clone()));
    let room = alice_anemo
        .expect("the chat", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) => Some(id.clone()),
            _ => None,
        })
        .await;
    expect_listed(
        &bob_anemo,
        "the invitation",
        &room,
        Some(&|c| c.invite.is_some()),
    )
    .await;
    bob_anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: room.clone(),
        accept: true,
    });
    alice_anemo.handle.send(MessageCommand::SendText {
        conversation: room.clone(),
        body: "shall we verify?".into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    });
    expect_peer(
        &alice_anemo,
        "Bob unverified",
        &room,
        &bob_id,
        IdentityTrust::Unverified,
    )
    .await;

    // Alice asks; Bob accepts; both compare and confirm.
    alice_anemo
        .handle
        .send(EncryptionCommand::VerifyUser(bob_id.clone()));
    expect_with(&alice_anemo, &bob).await;
    expect_with(&bob_anemo, &alice).await;
    bob_anemo
        .stage("Alice's request", |s| {
            matches!(s, VerificationStage::Incoming { .. })
        })
        .await;
    bob_anemo.handle.send(EncryptionCommand::AcceptVerification);
    let compare = |s: &VerificationStage| matches!(s, VerificationStage::Compare { .. });
    let alice_sees = alice_anemo.stage("emojis for Alice", compare).await;
    let bob_sees = bob_anemo.stage("emojis for Bob", compare).await;
    assert_eq!(emoji_symbols(&alice_sees), emoji_symbols(&bob_sees));
    alice_anemo
        .handle
        .send(EncryptionCommand::ConfirmVerification(true));
    bob_anemo
        .handle
        .send(EncryptionCommand::ConfirmVerification(true));
    let done = |s: &VerificationStage| *s == VerificationStage::Done;
    alice_anemo.stage("verified for Alice", done).await;
    bob_anemo.stage("verified for Bob", done).await;
    expect_peer(
        &alice_anemo,
        "Bob verified",
        &room,
        &bob_id,
        IdentityTrust::Verified,
    )
    .await;

    // Bob resets his identity on another device: Alice is told it changed.
    let other = OtherDevice::sign_in(&hs, &bob).await;
    let reset = other
        .client
        .encryption()
        .recovery()
        .reset_identity()
        .await
        .unwrap()
        .expect("a reset to authorize");
    let CrossSigningResetAuthType::Uiaa(uiaa) = reset.auth_type() else {
        panic!("expected password authorization");
    };
    let auth = uiaa.as_password_auth_data(
        other.client.user_id().unwrap().to_owned().into(),
        PASSWORD.into(),
    );
    reset.reset(auth).await.unwrap();
    expect_peer(
        &alice_anemo,
        "Bob changed",
        &room,
        &bob_id,
        IdentityTrust::Changed,
    )
    .await;

    // Alice withdraws the verification and keeps chatting unverified.
    alice_anemo
        .handle
        .send(EncryptionCommand::WithdrawVerification(bob_id.clone()));
    expect_peer(
        &alice_anemo,
        "Bob unverified again",
        &room,
        &bob_id,
        IdentityTrust::Unverified,
    )
    .await;

    alice_anemo.stop().await;
    bob_anemo.stop().await;
}

/// Someone the user never verified resets their identity: the open chat
/// reports it until the user acknowledges it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn identity_resets_of_unverified_people_are_reported() {
    let hs = homeserver();
    let alice = unique("alice");
    let bob = unique("bob");
    register(&hs, &alice).await;
    register(&hs, &bob).await;
    let alice_anemo = Anemo::sign_in(&hs, &alice);
    let bob_anemo = Anemo::sign_in(&hs, &bob);
    let bob_id = format!("@{bob}:{}", hs_name(&hs).await);

    alice_anemo
        .handle
        .send(AccountCommand::AddContact(bob_id.clone()));
    let room = alice_anemo
        .expect("the chat", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) => Some(id.clone()),
            _ => None,
        })
        .await;
    expect_listed(
        &bob_anemo,
        "the invitation",
        &room,
        Some(&|c| c.invite.is_some()),
    )
    .await;
    bob_anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: room.clone(),
        accept: true,
    });
    alice_anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    alice_anemo.handle.send(MessageCommand::SendText {
        conversation: room.clone(),
        body: "hello".into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    });
    expect_peer(
        &alice_anemo,
        "Bob known",
        &room,
        &bob_id,
        IdentityTrust::Unverified,
    )
    .await;

    // Bob resets his identity on another device.
    let other = OtherDevice::sign_in(&hs, &bob).await;
    let reset = other
        .client
        .encryption()
        .recovery()
        .reset_identity()
        .await
        .unwrap()
        .expect("a reset to authorize");
    let CrossSigningResetAuthType::Uiaa(uiaa) = reset.auth_type() else {
        panic!("expected password authorization");
    };
    let auth = uiaa.as_password_auth_data(
        other.client.user_id().unwrap().to_owned().into(),
        PASSWORD.into(),
    );
    reset.reset(auth).await.unwrap();
    let changes =
        expect_identity_changes(&alice_anemo, "Bob's reset", &room, |c| !c.is_empty()).await;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].user_id, bob_id);
    assert!(!changes[0].verified_before);

    // Alice acknowledges it, and the warning goes.
    alice_anemo
        .handle
        .send(EncryptionCommand::AcceptIdentity(bob_id.clone()));
    expect_identity_changes(&alice_anemo, "the warning gone", &room, |c| c.is_empty()).await;

    alice_anemo.stop().await;
    bob_anemo.stop().await;
}

async fn expect_identity_changes(
    anemo: &Anemo,
    what: &str,
    room: &ConversationId,
    want: impl Fn(&[IdentityChange]) -> bool,
) -> Vec<IdentityChange> {
    anemo
        .expect(what, |e| match e {
            BackendEvent::Encryption(EncryptionEvent::IdentityChanges {
                conversation,
                changes,
            }) if conversation == room && want(changes) => Some(changes.clone()),
            _ => None,
        })
        .await
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn devices_nobody_verified_are_told_apart_and_left_out() {
    let hs = homeserver();
    let alice = unique("alice");
    let bob = unique("bob");
    register(&hs, &alice).await;
    register(&hs, &bob).await;
    let anemo = Anemo::sign_in(&hs, &alice);
    anemo
        .expect("a verified device", |e| match e {
            BackendEvent::Encryption(EncryptionEvent::Encryption(s))
                if s.device == DeviceTrust::Verified =>
            {
                Some(())
            }
            _ => None,
        })
        .await;
    // Bob's first device sets up his identity, which the second lacks.
    let known = OtherDevice::sign_in(&hs, &bob).await;
    let unknown = OtherDevice::sign_in(&hs, &bob).await;
    let bob_id = known.client.user_id().unwrap().to_string();
    anemo.handle.send(AccountCommand::AddContact(bob_id));
    let room = anemo
        .expect("the chat", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) => Some(id.clone()),
            _ => None,
        })
        .await;
    let room_id = matrix_sdk::ruma::OwnedRoomId::try_from(room.0.as_str()).unwrap();
    known.client.join_room_by_id(&room_id).await.unwrap();
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    let say = |body: &str| MessageCommand::SendText {
        conversation: room.clone(),
        body: body.into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    };

    // Both read what goes to all devices, and both can write.
    anemo.handle.send(say("to all"));
    let to_all = sent(&anemo, &room, "to all").await;
    for (device, body, doubt) in [
        (&known, "from the first", None),
        (&unknown, "from the second", Some(Doubt::UnverifiedDevice)),
    ] {
        assert!(
            read_by_client(&device.client, &room, &to_all).await,
            "{body}"
        );
        let there = device.client.get_room(&room_id).unwrap();
        there
            .send(RoomMessageEventContent::text_plain(body))
            .await
            .unwrap();
        let found = expect_timeline(&anemo, body, &room, |messages| {
            messages.iter().find(|m| m.body == body).cloned()
        })
        .await;
        assert_eq!(found.doubt, doubt, "{body}");
    }

    // Left out at once, and let in again.
    anemo.handle.send(AccountCommand::SetVerifiedOnly(true));
    anemo.handle.send(say("to verified devices"));
    let to_verified = sent(&anemo, &room, "to verified devices").await;
    assert!(read_by_client(&known.client, &room, &to_verified).await);
    assert!(!read_by_client(&unknown.client, &room, &to_verified).await);
    anemo.handle.send(AccountCommand::SetVerifiedOnly(false));
    anemo.handle.send(say("to all again"));
    let again = sent(&anemo, &room, "to all again").await;
    assert!(read_by_client(&unknown.client, &room, &again).await);
    anemo.stop().await;
}

/// The other device scans the QR code Anemo shows.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn another_device_scans_the_qr_code() {
    qr_verification(true).await;
}

/// Anemo shows a QR code, but the user compares emojis instead.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn emojis_instead_of_the_qr_code() {
    qr_verification(false).await;
}

async fn qr_verification(scan: bool) {
    let hs = homeserver();
    let user = unique("qr");
    register(&hs, &user).await;
    let mut other = OtherDevice::sign_in(&hs, &user).await;

    let anemo = Anemo::sign_in(&hs, &user);
    anemo
        .expect_trust(DeviceTrust::Unverified, RecoveryStatus::Disabled)
        .await;
    anemo.handle.send(EncryptionCommand::StartVerification);
    let request = tokio::time::timeout(STEP, other.requests.recv())
        .await
        .expect("no request reached the other device")
        .unwrap();
    // The other device has a camera: it can scan, and show emojis.
    request
        .accept_with_methods(vec![
            VerificationMethod::SasV1,
            VerificationMethod::QrCodeScanV1,
            VerificationMethod::ReciprocateV1,
        ])
        .await
        .unwrap();
    let shown = anemo
        .stage("the QR code", |s| {
            matches!(s, VerificationStage::ShowQr { .. })
        })
        .await;
    let VerificationStage::ShowQr { width, modules, .. } = shown else {
        unreachable!()
    };

    if scan {
        let data = QrVerificationData::from_bytes(read_qr(width, &modules)).unwrap();
        let qr = request
            .scan_qr_code(data)
            .await
            .unwrap()
            .expect("a QR verification");
        anemo
            .stage("the scan", |s| *s == VerificationStage::QrScanned)
            .await;
        anemo
            .handle
            .send(EncryptionCommand::ConfirmVerification(true));
        anemo
            .stage("the confirmation", |s| *s == VerificationStage::QrConfirmed)
            .await;
        anemo.stage("done", |s| *s == VerificationStage::Done).await;
        let mut changes = qr.changes();
        while !matches!(qr.state(), QrVerificationState::Done { .. }) {
            let state = tokio::time::timeout(STEP, changes.next())
                .await
                .expect("the other device finishing")
                .expect("QR changes");
            assert!(
                !matches!(state, QrVerificationState::Cancelled(_)),
                "{state:?}"
            );
        }
    } else {
        let other_side = tokio::spawn(other_side(request, false));
        anemo.handle.send(EncryptionCommand::VerifyWithEmojis);
        let compare = anemo
            .stage("emojis", |s| matches!(s, VerificationStage::Compare { .. }))
            .await;
        anemo
            .handle
            .send(EncryptionCommand::ConfirmVerification(true));
        anemo.stage("done", |s| *s == VerificationStage::Done).await;
        let theirs = tokio::time::timeout(STEP, other_side)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(emoji_symbols(&compare), theirs);
    }
    anemo
        .expect_trust(DeviceTrust::Verified, RecoveryStatus::Disabled)
        .await;
    anemo.stop().await;
}

/// Anemo scans the code of a device that cannot scan, such as Element on
/// a computer.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn anemo_scans_the_other_devices_code() {
    anemo_scans(false).await;
}

/// Both devices can scan; Anemo scans the other's code rather than
/// showing its own.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn anemo_scans_instead_of_showing() {
    anemo_scans(true).await;
}

/// A code whose keys differ from the ones Anemo knows ends the
/// verification: someone may be showing their own code.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn a_code_with_other_keys_cancels() {
    let hs = homeserver();
    let user = unique("scanbad");
    register(&hs, &user).await;
    let mut other = OtherDevice::sign_in(&hs, &user).await;
    let anemo = Anemo::sign_in_with_camera(&hs, &user);
    anemo
        .expect_trust(DeviceTrust::Unverified, RecoveryStatus::Disabled)
        .await;
    anemo.handle.send(EncryptionCommand::StartVerification);
    let request = tokio::time::timeout(STEP, other.requests.recv())
        .await
        .expect("no request reached the other device")
        .unwrap();
    request
        .accept_with_methods(vec![
            VerificationMethod::QrCodeShowV1,
            VerificationMethod::ReciprocateV1,
        ])
        .await
        .unwrap();
    anemo
        .stage("scanning", |s| *s == VerificationStage::ScanQr)
        .await;
    let theirs = request.generate_qr_code().await.unwrap().unwrap();
    let mut code = theirs.to_bytes().unwrap();
    // Two Ed25519 keys follow the flow ID: swapped, both are real keys but
    // not the ones Anemo expects.
    let keys = 10 + usize::from(u16::from_be_bytes([code[8], code[9]]));
    let (first, rest) = code[keys..].split_at_mut(32);
    first.swap_with_slice(&mut rest[..32]);
    anemo.handle.send(EncryptionCommand::ScannedQr(code));
    let cancelled = anemo
        .expect("the verification cancelled", |e| match e {
            BackendEvent::Encryption(EncryptionEvent::Verification(
                VerificationStage::Cancelled(reason),
            )) => Some(reason.clone()),
            _ => None,
        })
        .await;
    assert!(cancelled.contains("does not match"), "{cancelled}");
    let mut changes = request.changes();
    while !request.is_cancelled() {
        tokio::time::timeout(STEP, changes.next())
            .await
            .expect("the other device seeing the cancellation");
    }
    anemo.stop().await;
}

async fn anemo_scans(other_scans: bool) {
    let hs = homeserver();
    let user = unique("scan");
    register(&hs, &user).await;
    let mut other = OtherDevice::sign_in(&hs, &user).await;

    let anemo = Anemo::sign_in_with_camera(&hs, &user);
    anemo
        .expect_trust(DeviceTrust::Unverified, RecoveryStatus::Disabled)
        .await;
    anemo.handle.send(EncryptionCommand::StartVerification);
    let request = tokio::time::timeout(STEP, other.requests.recv())
        .await
        .expect("no request reached the other device")
        .unwrap();
    let mut methods = vec![
        VerificationMethod::SasV1,
        VerificationMethod::QrCodeShowV1,
        VerificationMethod::ReciprocateV1,
    ];
    if other_scans {
        methods.push(VerificationMethod::QrCodeScanV1);
    }
    request.accept_with_methods(methods).await.unwrap();
    if other_scans {
        anemo
            .stage("Anemo's code, and scanning", |s| {
                matches!(s, VerificationStage::ShowQr { scan: true, .. })
            })
            .await;
    } else {
        anemo
            .stage("scanning", |s| *s == VerificationStage::ScanQr)
            .await;
    }
    let theirs = request
        .generate_qr_code()
        .await
        .unwrap()
        .expect("the other device shows a code");

    // Something else in front of the camera changes nothing, nor does a
    // code from another verification.
    let mut stale = theirs.to_bytes().unwrap();
    stale[10] ^= 1;
    for (code, refusal) in [
        (b"https://example.org".to_vec(), "not a verification code"),
        (stale, "from another verification"),
    ] {
        anemo.handle.send(EncryptionCommand::ScannedQr(code));
        let reason = anemo
            .expect("the wrong code refused", |e| match e {
                BackendEvent::Error(reason) => Some(reason.clone()),
                _ => None,
            })
            .await;
        assert!(reason.contains(refusal), "{reason}");
    }

    anemo
        .handle
        .send(EncryptionCommand::ScannedQr(theirs.to_bytes().unwrap()));
    anemo
        .stage("the scan", |s| *s == VerificationStage::ScannedTheirs)
        .await;
    // The other device sees the scan, and its user confirms it.
    let mut changes = theirs.changes();
    while !matches!(theirs.state(), QrVerificationState::Scanned) {
        let state = tokio::time::timeout(STEP, changes.next())
            .await
            .expect("the other device seeing the scan")
            .expect("QR changes");
        assert!(
            !matches!(state, QrVerificationState::Cancelled(_)),
            "{state:?}"
        );
    }
    theirs.confirm().await.unwrap();
    anemo.stage("done", |s| *s == VerificationStage::Done).await;
    anemo
        .expect_trust(DeviceTrust::Verified, RecoveryStatus::Disabled)
        .await;
    anemo.stop().await;
}
