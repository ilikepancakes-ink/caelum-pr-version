// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Signing up, in and out, and what belongs to the account.

use std::sync::Arc;
use std::time::Duration;

use caelum_core::{
    AccountCommand, AccountEvent, AccountId, BackendCommand, BackendEvent, ConversationCommand,
    EncryptionCommand, EncryptionEvent, GrantAction, LoginGrant, LoginRequest, MediaCommand,
    MediaEvent, MessageCommand, MessageState, PasswordReset, Protocol, ResetAuth, RoomCommand,
    RoomEvent, SessionEnd, Standing, StartMode, TimelineEvent,
};
use matrix_sdk::Client;

use crate::common::{self, STEP, grant_step, in_front_of, login, read_qr};
use crate::support::{
    Anemo, OtherDevice, PASSWORD, expect_details, expect_listed, expect_timeline, homeserver,
    hs_name, read_by_client, register, sent, unique,
};

/// The administrator of the test server.
struct Admin {
    url: String,
    token: String,
}

impl Admin {
    async fn sign_in(hs: &str) -> Self {
        let user = std::env::var("CAELUM_TEST_ADMIN")
            .expect("set CAELUM_TEST_ADMIN to an administrator with the tests' password");
        let client = Client::builder().homeserver_url(hs).build().await.unwrap();
        let login = client.matrix_auth().login_username(&user, PASSWORD);
        login.send().await.unwrap();
        Self {
            url: format!("{hs}/_synapse/admin"),
            token: client.access_token().unwrap(),
        }
    }

    /// Changes `user` through an endpoint of Synapse's admin API.
    async fn put(&self, endpoint: &str, user: &str, change: serde_json::Value) {
        let answer = matrix_sdk::reqwest::Client::new()
            .put(format!("{}/{endpoint}/{user}", self.url))
            .bearer_auth(&self.token)
            .body(change.to_string())
            .send()
            .await
            .unwrap();
        assert!(answer.status().is_success(), "{answer:?}");
    }
}

/// Takes the mail the homeserver sends (its `email` config names this
/// port), and returns the body of the first message to `to`.
async fn mail_to(listener: &tokio::net::TcpListener, to: &str) -> String {
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
    loop {
        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut lines = BufReader::new(read).lines();
        write.write_all(b"220 test\r\n").await.unwrap();
        let (mut ours, mut data, mut body) = (false, false, String::new());
        while let Ok(Some(line)) = lines.next_line().await {
            if data {
                if line != "." {
                    body.push_str(&line);
                    body.push('\n');
                    continue;
                }
                data = false;
            } else if line.starts_with("RCPT TO:") {
                ours = line.contains(to);
            } else if line == "DATA" {
                data = true;
                write.write_all(b"354 go on\r\n").await.unwrap();
                continue;
            }
            write.write_all(b"250 ok\r\n").await.unwrap();
            if line == "QUIT" {
                break;
            }
        }
        if ours {
            return body;
        }
    }
}

/// Where the server's mail goes, once no other test takes it.
async fn mail_server() -> tokio::net::TcpListener {
    // The tests that take mail run one after the other.
    for _ in 0..240 {
        if let Ok(listener) = tokio::net::TcpListener::bind("127.0.0.1:8025").await {
            return listener;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    panic!("port 8025 is taken")
}

/// The link in a mail of Synapse's, whose parts are in Base64.
fn link_in(mail: &str) -> String {
    use base64::Engine as _;
    mail.split("\n\n")
        .filter_map(|part| {
            let packed: String = part.split_whitespace().collect();
            let bytes = base64::engine::general_purpose::STANDARD.decode(packed);
            String::from_utf8(bytes.ok()?).ok()
        })
        .find_map(|text| {
            let from = ["/_matrix/client/", "/_synapse/client/"]
                .iter()
                .find_map(|path| text.find(path))?;
            let link = text[from..].split(['"', ' ', '\n']).next()?;
            Some(link.replace("&amp;", "&"))
        })
        .unwrap_or_else(|| panic!("no link in {mail}"))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER, which sends mail to 127.0.0.1:8025"]
async fn an_email_address_is_linked_and_removed() {
    use caelum_core::{AddressKind, AddressStep, LinkedAddress};
    let hs = homeserver();
    let alice = unique("alice");
    register(&hs, &alice).await;
    let anemo = Anemo::sign_in(&hs, &alice);
    let mail = mail_server().await;
    let address = LinkedAddress {
        kind: AddressKind::Email,
        address: format!("{alice}@example.org"),
    };
    let step = async |what: &str| {
        anemo
            .expect(what, |e| match e {
                BackendEvent::Account(AccountEvent::AddressStep(step)) => Some(step.clone()),
                _ => None,
            })
            .await
    };
    let listed = async |what: &str| {
        anemo
            .expect(what, |e| match e {
                BackendEvent::Account(AccountEvent::Addresses(list)) => Some(list.clone()),
                _ => None,
            })
            .await
            .unwrap()
    };
    let confirm = |password: &str| {
        anemo.handle.send(AccountCommand::ConfirmAddress {
            code: None,
            password: password.into(),
        })
    };
    anemo.handle.send(AccountCommand::ListAddresses);
    assert_eq!(listed("no addresses").await, []);
    anemo
        .handle
        .send(AccountCommand::AddAddress(address.clone()));
    let body = tokio::time::timeout(STEP, mail_to(&mail, &address.address))
        .await
        .expect("the mail");
    assert_eq!(
        step("the mail is sent").await,
        AddressStep::Confirm {
            address: address.clone(),
            code: false,
        }
    );
    confirm(PASSWORD);
    let AddressStep::Failed(reason) = step("not confirmed yet").await else {
        panic!("linked without the mail's link")
    };
    assert!(reason.contains("Open the link"), "{reason}");
    let http = matrix_sdk::reqwest::Client::new();
    let opened = http.get(format!("{hs}{}", link_in(&body))).send().await;
    assert!(opened.unwrap().status().is_success());
    confirm("not the password");
    let AddressStep::Failed(reason) = step("the wrong password").await else {
        panic!("linked with a wrong password")
    };
    assert!(reason.contains("not your current password"), "{reason}");
    confirm(PASSWORD);
    assert_eq!(step("linked").await, AddressStep::Done);
    assert_eq!(listed("the address").await, std::slice::from_ref(&address));
    anemo.handle.send(AccountCommand::RemoveAddress(address));
    assert_eq!(listed("no address any more").await, []);
    anemo.stop().await;
}

/// Someone who forgot their password sets a new one with the link in an
/// email, and is signed in with it by their email address.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER, which sends mail to 127.0.0.1:8025, and CAELUM_TEST_ADMIN"]
async fn a_forgotten_password_is_reset_by_email() {
    let hs = homeserver();
    let alice = unique("alice");
    register(&hs, &alice).await;
    let admin = Admin::sign_in(&hs).await;
    let address = format!("{alice}@example.org");
    let linked = serde_json::json!({
        "threepids": [{"medium": "email", "address": address}],
    });
    admin
        .put("v2/users", &format!("@{alice}:localhost"), linked)
        .await;
    let other = OtherDevice::sign_in(&hs, &alice).await;
    let still_in = async || other.client.whoami().await.is_ok();
    let reset = |password: &str, email: &str, sign_out_others| LoginRequest {
        password: password.into(),
        reset: Some(PasswordReset {
            email: email.into(),
            sign_out_others,
        }),
        ..login(&hs, email)
    };
    let ended = async |anemo: &Anemo| {
        anemo
            .expect("signed in or not", |e| match e {
                BackendEvent::LoggedIn { user_id } => Some(Ok(user_id.clone())),
                BackendEvent::LoginFailed(reason) => Some(Err(reason.clone())),
                _ => None,
            })
            .await
    };

    let mail = mail_server().await;
    let http = matrix_sdk::reqwest::Client::new();
    for (password, sign_out_others) in [("a new password", false), ("a newer password", true)] {
        let anemo = Anemo::sign_in_with(reset(password, &address, sign_out_others));
        let body = tokio::time::timeout(STEP, mail_to(&mail, &address))
            .await
            .expect("the mail");
        let told = anemo.expect("told to open the link", |e| match e {
            BackendEvent::OpenLinkInEmail(to) => Some(to.clone()),
            _ => None,
        });
        assert_eq!(told.await, address);
        // The page behind the link asks whether they meant it.
        let link = link_in(&body);
        let (page, asked) = link.split_once('?').unwrap();
        let confirmed = http
            .post(format!("{hs}{page}"))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(asked.to_owned())
            .send()
            .await
            .unwrap();
        assert!(confirmed.status().is_success(), "{confirmed:?}");
        assert_eq!(ended(&anemo).await.unwrap(), format!("@{alice}:localhost"));
        assert_eq!(still_in().await, !sign_out_others);
        anemo.stop().await;
    }
    let old = Anemo::sign_in(&hs, &address);
    ended(&old).await.unwrap_err();
}

/// A new account with an email address waits for the link in the server's
/// email, and has the address.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER, which sends mail to 127.0.0.1:8025"]
async fn an_account_is_created_with_an_email_address() {
    let hs = homeserver();
    let create = |user: &str, email: &str| LoginRequest {
        password: PASSWORD.into(),
        register: true,
        email: Some(email.into()),
        ..login(&hs, user)
    };
    let alice = unique("alice");
    let address = format!("{alice}@example.org");
    let refused = Anemo::sign_in_with(create(&alice, "alice"))
        .expect("refused", |e| match e {
            BackendEvent::LoginFailed(reason) => Some(reason.clone()),
            _ => None,
        })
        .await;
    assert!(refused.contains("not an email address"), "{refused}");

    let mail = mail_server().await;
    let anemo = Anemo::sign_in_with(create(&alice, &address));
    let body = tokio::time::timeout(STEP, mail_to(&mail, &address))
        .await
        .expect("the mail");
    let told = anemo.expect("told to open the link", |e| match e {
        BackendEvent::OpenLinkInEmail(to) => Some(to.clone()),
        _ => None,
    });
    assert_eq!(told.await, address);
    // The server is asked once before the link is open.
    tokio::time::sleep(Duration::from_secs(5)).await;
    let http = matrix_sdk::reqwest::Client::new();
    let opened = http.get(format!("{hs}{}", link_in(&body))).send().await;
    assert!(opened.unwrap().status().is_success());
    let user = anemo
        .expect("signed in", |e| match e {
            BackendEvent::LoggedIn { user_id } => Some(user_id.clone()),
            BackendEvent::LoginFailed(reason) => panic!("{reason}"),
            _ => None,
        })
        .await;
    assert_eq!(user, format!("@{alice}:localhost"));
    anemo.handle.send(AccountCommand::ListAddresses);
    let linked = anemo
        .expect("the address", |e| match e {
            BackendEvent::Account(AccountEvent::Addresses(list)) => Some(list.clone()),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(linked.len(), 1);
    assert_eq!(linked[0].address, address);
    anemo.stop().await;
}

/// All sessions end at once, the one that asked for it too.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn signing_out_everywhere_ends_all_sessions() {
    let hs = homeserver();
    let alice = unique("alice");
    register(&hs, &alice).await;
    let other = OtherDevice::sign_in(&hs, &alice).await;
    let anemo = Anemo::sign_in(&hs, &alice);
    anemo.handle.send(AccountCommand::SignOutEverywhere);
    anemo
        .expect("signed out", |e| {
            matches!(e, BackendEvent::LoggedOut).then_some(())
        })
        .await;
    assert!(other.client.whoami().await.is_err());
}

/// A suspended account reads on and a locked one waits. Both are told so,
/// and that it is over.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER and CAELUM_TEST_ADMIN"]
async fn an_account_hears_that_it_was_suspended_or_locked() {
    let hs = homeserver();
    let alice = unique("alice");
    register(&hs, &alice).await;
    let admin = Admin::sign_in(&hs).await;
    let id = format!("@{alice}:localhost");
    let anemo = Anemo::sign_in(&hs, &alice);
    let standing = async |what: &str| {
        anemo
            .expect(what, |e| match e {
                BackendEvent::Account(AccountEvent::Standing(standing)) => Some(*standing),
                _ => None,
            })
            .await
    };
    anemo.handle.send(RoomCommand::CreateRoom {
        name: "Notes".into(),
        private: true,
        invite: Vec::new(),
        space: None,
    });
    let room = anemo
        .expect("the room", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) => Some(id.clone()),
            _ => None,
        })
        .await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    let say = |body: &str| {
        anemo.handle.send(MessageCommand::SendText {
            conversation: room.clone(),
            body: body.into(),
            reply_to: None,
            mentions: Vec::new(),
            thread: None,
            preview: None,
        })
    };
    say("before");
    sent(&anemo, &room, "before").await;

    let suspend = async |suspend: bool| {
        let body = serde_json::json!({ "suspend": suspend });
        admin.put("v1/suspend", &id, body).await
    };
    suspend(true).await;
    say("not now");
    // The two come from different tasks, in either order.
    let (mut suspended, mut unsent) = (false, None);
    let (failed, why) = anemo
        .expect("the suspension and why it was not sent", |e| {
            match e {
                BackendEvent::Account(AccountEvent::Standing(standing)) => {
                    assert_eq!(*standing, Standing::Suspended);
                    suspended = true;
                }
                BackendEvent::Timeline(TimelineEvent::TimelineReset {
                    conversation,
                    messages,
                }) if *conversation == room => {
                    if let Some(message) = messages
                        .iter()
                        .find(|m| m.body == "not now" && m.state == MessageState::Failed)
                    {
                        unsent = Some((message.id.clone(), message.failure.clone()));
                    }
                }
                _ => {}
            }
            unsent.clone().filter(|_| suspended)
        })
        .await;
    let why = why.expect("a reason");
    assert!(why.contains("suspended"), "{why}");
    suspend(false).await;
    anemo.handle.send(MessageCommand::ResendMessage {
        conversation: room.clone(),
        message_id: failed,
    });
    assert_eq!(standing("no longer suspended").await, Standing::Good);

    let lock = async |locked: bool| {
        let body = serde_json::json!({ "locked": locked });
        admin.put("v2/users", &id, body).await
    };
    lock(true).await;
    assert_eq!(standing("locked").await, Standing::Locked);
    let stopped = Anemo::sign_in(&hs, &alice);
    let refused = stopped
        .expect("no second sign-in", |e| match e {
            BackendEvent::LoginFailed(reason) => Some(reason.clone()),
            _ => None,
        })
        .await;
    assert!(refused.contains("locked"), "{refused}");
    lock(false).await;
    // It asks about once a minute.
    let mut over = None;
    for _ in 0..3 {
        let waited = tokio::time::timeout(Duration::from_secs(40), standing("unlocked"));
        if let Ok(standing) = waited.await {
            over = Some(standing);
            break;
        }
    }
    assert_eq!(over, Some(Standing::Good));
    say("back");
    sent(&anemo, &room, "back").await;
    anemo.stop().await;
}

/// Where there is no OAuth 2.0, a code with a token of the server's signs in
/// another device, for the password: once, and only until it expires.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn a_code_with_a_token_signs_in_another_device() {
    let hs = homeserver();
    let alice = unique("alice");
    register(&hs, &alice).await;
    let old = Anemo::sign_in(&hs, &alice);
    let mut user_id = String::new();
    old.expect("the offer to sign in others", |e| match e {
        BackendEvent::LoggedIn { user_id: id } => {
            user_id = id.clone();
            None
        }
        BackendEvent::Encryption(EncryptionEvent::CanGrantLogin(ways)) => {
            assert!(ways.token && !ways.show && !ways.scan, "{ways:?}");
            Some(())
        }
        _ => None,
    })
    .await;
    let grant = |action| old.handle.send(EncryptionCommand::GrantLogin(action));
    grant(GrantAction::Start);
    for (retry, password) in [(false, "not the password"), (true, PASSWORD)] {
        grant_step(&old, "the password asked for", |stage| {
            (*stage == LoginGrant::Password { retry }).then_some(())
        })
        .await;
        grant(GrantAction::Password(password.into()));
    }
    let code = grant_step(&old, "the code", |stage| match stage {
        LoginGrant::ShowToken { width, modules } => Some(read_qr(*width, modules)),
        _ => None,
    })
    .await;

    let scan = |code: &[u8]| {
        let dir = tempfile::tempdir().unwrap();
        let account = AccountId::generate(Protocol::Matrix);
        let mode = StartMode::QrLogin(code.to_vec());
        let backend = common::Anemo::start(dir.path(), account, mode, true);
        Anemo { backend, dir }
    };
    let new = scan(&code);
    let signed_in = new
        .expect("the new device signed in", |e| match e {
            BackendEvent::LoggedIn { user_id } => Some(user_id.clone()),
            _ => None,
        })
        .await;
    assert_eq!(signed_in, user_id);
    grant_step(&old, "word of the new device", |stage| {
        (*stage == LoginGrant::SignedIn).then_some(())
    })
    .await;

    // The code is used up.
    let reason = scan(&code)
        .expect("the used code refused", |e| match e {
            BackendEvent::LoginFailed(reason) => Some(reason.clone()),
            _ => None,
        })
        .await;
    assert!(reason.contains("used before"), "{reason}");
    new.stop().await;
    old.stop().await;

    // Nobody scanned this one in time.
    let hs = in_front_of(&hs, |_, path| {
        path.ends_with("/login/get_token")
            .then_some((200, r#"{"login_token":"token","expires_in_ms":500}"#))
    })
    .await;
    let old = Anemo::sign_in(&hs, &alice);
    old.expect("the offer to sign in others", |e| {
        matches!(
            e,
            BackendEvent::Encryption(EncryptionEvent::CanGrantLogin(_))
        )
        .then_some(())
    })
    .await;
    old.handle
        .send(EncryptionCommand::GrantLogin(GrantAction::Start));
    let mut shown = false;
    let reason = grant_step(&old, "the code expired", |stage| {
        shown |= matches!(stage, LoginGrant::ShowToken { .. });
        match stage {
            LoginGrant::Failed(reason) => Some(reason.clone()),
            _ => None,
        }
    })
    .await;
    assert!(shown && reason.contains("expired"), "{reason}");
    old.stop().await;
}

/// An administrator of the server sees from where someone uses their account
/// on it, and suspends and locks it where the server can do that through the
/// client API (MSC4323). Synapse can't, so what is in front of it does.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER and CAELUM_TEST_ADMIN"]
async fn an_administrator_looks_after_the_accounts_of_the_server() {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    let hs = homeserver();
    let admin = std::env::var("CAELUM_TEST_ADMIN").expect("set CAELUM_TEST_ADMIN");
    let bob = unique("bob");
    register(&hs, &bob).await;
    let other = OtherDevice::sign_in(&hs, &bob).await;
    let bob_id = other.client.user_id().unwrap().to_string();
    let look_up = |anemo: &Anemo, user: &str| {
        let user = user.to_owned();
        anemo.handle.send(AccountCommand::LookUpServerAccount(user));
    };
    let told = async |anemo: &Anemo, what: &str| {
        anemo
            .expect(what, |e| match e {
                BackendEvent::Account(AccountEvent::ServerAccount { user, account }) => {
                    assert_eq!(*user, bob_id);
                    Some(account.clone())
                }
                _ => None,
            })
            .await
    };

    // Nothing comes about people elsewhere or the administrator. Synapse
    // writes down addresses only every few seconds.
    let anemo = Anemo::sign_in(&hs, &admin);
    look_up(&anemo, "@someone:example.org");
    look_up(&anemo, &bob_id.replace(&bob, &admin));
    let seen = async {
        loop {
            look_up(&anemo, &bob_id);
            let account = told(&anemo, "Bob's account").await;
            assert_eq!((account.suspended, account.locked), (None, None));
            let seen = account.seen.expect("from where Bob was seen");
            if !seen.is_empty() {
                return seen;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    };
    let seen = tokio::time::timeout(STEP, seen).await.expect("an address");
    assert!(seen[0].ip.is_some() && seen[0].last_seen_ms.is_some());
    anemo.stop().await;

    // Everybody else is told nothing.
    let anemo = Anemo::sign_in(&hs, &bob);
    look_up(&anemo, &bob_id.replace(&bob, &admin));
    look_up(&anemo, &bob_id.replace(&bob, &admin));
    tokio::time::sleep(Duration::from_secs(3)).await;
    anemo.handle.send(AccountCommand::ListDevices);
    anemo
        .expect("Bob's sessions, and nothing before", |e| match e {
            BackendEvent::Account(AccountEvent::ServerAccount { user, account }) => {
                panic!("Bob was told of {user}: {account:?}")
            }
            BackendEvent::Account(AccountEvent::Devices(_)) => Some(()),
            _ => None,
        })
        .await;
    anemo.stop().await;

    let set: [Arc<AtomicBool>; 2] = Default::default();
    let state = set.clone();
    let hs = in_front_of(&hs, move |method, path| {
        let answer = |of: &AtomicBool, on, off| {
            // Each change is to what it was not.
            let is = match method {
                "PUT" => !of.fetch_xor(true, Relaxed),
                _ => of.load(Relaxed),
            };
            Some((200, if is { on } else { off }))
        };
        if path.ends_with("/capabilities") {
            let may = r#"{"capabilities":{"m.account_moderation":{"suspend":true,"lock":true}}}"#;
            Some((200, may))
        } else if path.contains("/admin/suspend/") {
            answer(&state[0], r#"{"suspended":true}"#, r#"{"suspended":false}"#)
        } else if path.contains("/admin/lock/") {
            answer(&state[1], r#"{"locked":true}"#, r#"{"locked":false}"#)
        } else {
            None
        }
    })
    .await;
    let anemo = Anemo::sign_in(&hs, &admin);
    look_up(&anemo, &bob_id);
    let account = told(&anemo, "Bob's account").await;
    assert_eq!(
        (account.suspended, account.locked),
        (Some(false), Some(false))
    );
    let suspend = |suspended| AccountCommand::SetSuspended {
        user: bob_id.clone(),
        suspended,
    };
    let lock = |locked| AccountCommand::SetLocked {
        user: bob_id.clone(),
        locked,
    };
    for (command, suspended, locked) in [
        (suspend(true), true, false),
        (lock(true), true, true),
        (suspend(false), false, true),
        (lock(false), false, false),
    ] {
        let what = format!("{command:?}");
        anemo.handle.send(command);
        let account = told(&anemo, &what).await;
        assert_eq!(
            (account.suspended, account.locked),
            (Some(suspended), Some(locked)),
            "{what}"
        );
        assert_eq!(set[0].load(Relaxed), suspended);
        assert_eq!(set[1].load(Relaxed), locked);
    }
    anemo.stop().await;
}

/// Whom to turn to about the server is asked where the homeserver is, as the
/// server's name leads nowhere here.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn a_server_says_whom_to_turn_to() {
    use caelum_core::{AccountCommand, SupportRole};
    let hs = in_front_of(&homeserver(), |_, path| {
        (path == "/.well-known/matrix/support").then_some((
            200,
            r#"{
                "contacts": [{
                    "matrix_id": "@admin:example.org",
                    "email_address": "admin@example.org",
                    "role": "m.role.admin"
                }],
                "support_page": "https://example.org/help"
            }"#,
        ))
    })
    .await;
    let alice = unique("alice");
    register(&homeserver(), &alice).await;
    let anemo = Anemo::sign_in(&hs, &alice);
    anemo.handle.send(AccountCommand::FindSupport);
    let support = anemo
        .expect("the contacts", |e| match e {
            BackendEvent::Account(AccountEvent::Support(support)) => Some(support.clone()),
            _ => None,
        })
        .await;
    assert_eq!(support.page.as_deref(), Some("https://example.org/help"));
    let [admin] = &support.contacts[..] else {
        panic!("{support:?}")
    };
    assert_eq!(admin.role, SupportRole::Admin);
    assert_eq!(admin.address.as_deref(), Some("@admin:example.org"));
    assert_eq!(admin.email.as_deref(), Some("admin@example.org"));
    anemo.stop().await;
}

/// A server may only ask to sign in again, which goes on as the same device,
/// or sign the device out, which leaves only to sign out here.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn signing_in_again_keeps_the_device_and_its_keys() {
    use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
    let hs = homeserver();
    let alice = unique("alice");
    let bob = unique("bob");
    register(&hs, &alice).await;
    register(&hs, &bob).await;
    let friend = OtherDevice::sign_in(&hs, &bob).await;
    // 1 while the server wants another sign-in, 2 once it removed the device.
    let ended = std::sync::Arc::new(AtomicU8::new(0));
    let now = ended.clone();
    let front = in_front_of(&hs, move |_, path| {
        let soft = r#"{"errcode":"M_UNKNOWN_TOKEN","error":"Expired","soft_logout":true}"#;
        let hard = r#"{"errcode":"M_UNKNOWN_TOKEN","error":"Signed out","soft_logout":false}"#;
        match now.load(Relaxed) {
            1 if !path.contains("/login") => Some((401, soft)),
            2 => Some((401, hard)),
            _ => None,
        }
    })
    .await;
    let anemo = Anemo::sign_in(&front, &alice);
    let bob_id = friend.client.user_id().unwrap().to_string();
    anemo.handle.send(AccountCommand::AddContact(bob_id));
    let room = anemo
        .expect("the chat", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) => Some(id.clone()),
            _ => None,
        })
        .await;
    let room_id = matrix_sdk::ruma::OwnedRoomId::try_from(room.0.as_str()).unwrap();
    friend.client.join_room_by_id(&room_id).await.unwrap();
    let open = || {
        anemo
            .handle
            .send(ConversationCommand::OpenConversation(room.clone()))
    };
    let say = |body: &str| {
        anemo.handle.send(MessageCommand::SendText {
            conversation: room.clone(),
            body: body.into(),
            reply_to: None,
            mentions: Vec::new(),
            thread: None,
            preview: None,
        })
    };
    let session_ends = async |end: SessionEnd| {
        anemo
            .expect("the session's end", |e| match e {
                BackendEvent::SessionEnded(how) => Some(*how),
                _ => None,
            })
            .await
            == end
    };
    open();
    say("before");
    let before = sent(&anemo, &room, "before").await;
    assert!(read_by_client(&friend.client, &room, &before).await);
    let alice_id = matrix_sdk::ruma::OwnedUserId::try_from(format!(
        "@{alice}:{}",
        friend.client.user_id().unwrap().server_name()
    ))
    .unwrap();
    let devices = async || {
        let encryption = friend.client.encryption();
        encryption.request_user_identity(&alice_id).await.unwrap();
        let devices = encryption.get_user_devices(&alice_id).await.unwrap();
        let mut keys: Vec<_> = devices
            .devices()
            .map(|d| (d.device_id().to_owned(), d.curve25519_key()))
            .collect();
        keys.sort_by(|a, b| a.0.cmp(&b.0));
        keys
    };
    let device = devices().await;
    assert_eq!(device.len(), 1);

    ended.store(1, Relaxed);
    say("meanwhile");
    assert!(session_ends(SessionEnd::DeviceKept).await);
    let again = |password: &str| {
        let request = LoginRequest {
            password: password.into(),
            ..login(&front, &alice)
        };
        anemo.handle.send(BackendCommand::SignInAgain(request));
    };
    again("not the password");
    anemo
        .expect("a wrong password refused", |e| match e {
            BackendEvent::LoginFailed(_) => Some(()),
            _ => None,
        })
        .await;
    ended.store(0, Relaxed);
    again(PASSWORD);
    anemo
        .expect("signed in again", |e| match e {
            BackendEvent::LoggedIn { user_id } => (*user_id == alice_id).then_some(()),
            _ => None,
        })
        .await;
    open();
    // What the server refused goes out, from the same device.
    let meanwhile = sent(&anemo, &room, "meanwhile").await;
    assert!(read_by_client(&friend.client, &room, &meanwhile).await);
    expect_timeline(&anemo, "the earlier message", &room, |messages| {
        messages.iter().find(|m| m.body == "before").map(|_| ())
    })
    .await;
    assert_eq!(devices().await, device);

    ended.store(2, Relaxed);
    say("never");
    assert!(session_ends(SessionEnd::DeviceRemoved).await);
    anemo.handle.send(BackendCommand::Logout);
    anemo
        .expect("signed out", |e| {
            matches!(e, BackendEvent::LoggedOut).then_some(())
        })
        .await;
    let storage = caelum_core::Storage::new(anemo.dir.path(), false).unwrap();
    assert!(storage.load_accounts().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn registering_creates_the_account_and_signs_in() {
    let hs = homeserver();
    let user = unique("newcomer");
    let anemo = Anemo::register_new(&hs, &user);
    let id = anemo
        .expect("signed in", |e| match e {
            BackendEvent::LoggedIn { user_id } => Some(user_id.clone()),
            _ => None,
        })
        .await;
    assert!(id.starts_with(&format!("@{user}:")), "{id}");
    anemo.stop().await;

    // The name is someone's now.
    let again = Anemo::register_new(&hs, &user);
    let reason = again
        .expect("the refusal", |e| match e {
            BackendEvent::LoginFailed(reason) => Some(reason.clone()),
            _ => None,
        })
        .await;
    assert!(reason.contains("taken"), "{reason}");
    // The account signs in like any other.
    Anemo::sign_in(&hs, &user)
        .expect("signed in with the password", |e| match e {
            BackendEvent::LoggedIn { .. } => Some(()),
            _ => None,
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn account_settings_sessions_presence_and_ignoring() {
    use caelum_core::{OwnPresence, Presence};
    let hs = homeserver();
    let alice = unique("alice");
    let bob = unique("bob");
    for user in [&alice, &bob] {
        register(&hs, user).await;
    }
    let server = hs_name(&hs).await;
    let bob_id = format!("@{bob}:{server}");
    let other = OtherDevice::sign_in(&hs, &alice).await.client;
    let other_device = other.device_id().unwrap().to_string();
    let anemo = Anemo::sign_in(&hs, &alice);
    anemo
        .expect("signed in", |e| match e {
            BackendEvent::LoggedIn { .. } => Some(()),
            _ => None,
        })
        .await;

    // Sessions: listed, renamed, signed out with the password.
    anemo.handle.send(AccountCommand::ListDevices);
    anemo
        .expect("both sessions", |e| match e {
            BackendEvent::Account(AccountEvent::Devices(Ok(devices))) => {
                assert_eq!(devices.len(), 2, "{devices:?}");
                assert!(devices[0].current, "this one comes first");
                assert!(devices.iter().any(|d| d.id == other_device && !d.current));
                Some(())
            }
            BackendEvent::Account(AccountEvent::Devices(Err(e))) => panic!("{e}"),
            _ => None,
        })
        .await;
    anemo.handle.send(AccountCommand::RenameDevice {
        device: other_device.clone(),
        name: "Old phone".into(),
    });
    anemo
        .expect("renamed", |e| match e {
            BackendEvent::Account(AccountEvent::Devices(Ok(devices))) => devices
                .iter()
                .any(|d| d.id == other_device && d.name.as_deref() == Some("Old phone"))
                .then_some(()),
            _ => None,
        })
        .await;
    let sign_out = |password: Option<&str>| {
        BackendCommand::Account(AccountCommand::SignOutDevices {
            devices: vec![other_device.clone()],
            password: password.map(str::to_owned),
        })
    };
    anemo.handle.send(sign_out(None));
    anemo
        .expect("the password asked", |e| match e {
            BackendEvent::Account(AccountEvent::SignOutNeeds(ResetAuth::Password {
                retry: false,
            })) => Some(()),
            _ => None,
        })
        .await;
    anemo.handle.send(sign_out(Some("not the password")));
    anemo
        .expect("the password asked again", |e| match e {
            BackendEvent::Account(AccountEvent::SignOutNeeds(ResetAuth::Password {
                retry: true,
            })) => Some(()),
            _ => None,
        })
        .await;
    anemo.handle.send(sign_out(Some(PASSWORD)));
    anemo
        .expect("signed out", |e| match e {
            BackendEvent::Account(AccountEvent::Devices(Ok(devices))) => {
                (devices.len() == 1 && devices[0].current).then_some(())
            }
            _ => None,
        })
        .await;

    // Profile and availability.
    anemo
        .handle
        .send(AccountCommand::SetDisplayName("Alice Tester".into()));
    anemo
        .expect("the new name", |e| match e {
            BackendEvent::Account(AccountEvent::OwnName(Some(name))) if name == "Alice Tester" => {
                Some(())
            }
            _ => None,
        })
        .await;
    anemo.handle.send(AccountCommand::SetPrivateReceipts(true));
    anemo
        .expect("private receipts", |e| match e {
            BackendEvent::Account(AccountEvent::PrivateReceipts(true)) => Some(()),
            _ => None,
        })
        .await;

    // Bob sets a status; Alice sees it, and how available he is, in their
    // direct chat. Synapse keeps a user's presence only while one of their
    // clients uses classic /sync, which sliding sync is not: Bob's other
    // client, syncing that way, keeps him online, and the most available
    // of a person's devices is what others see.
    let bob_anemo = Anemo::sign_in(&hs, &bob);
    let _bob_other = OtherDevice::sign_in(&hs, &bob).await;
    let away = OwnPresence {
        presence: Presence::Away,
        status: Some("At lunch".into()),
    };
    bob_anemo
        .handle
        .send(AccountCommand::SetPresence(away.clone()));
    bob_anemo
        .expect("away", |e| match e {
            BackendEvent::Account(AccountEvent::OwnPresence(p)) if *p == away => Some(()),
            _ => None,
        })
        .await;
    anemo
        .handle
        .send(AccountCommand::AddContact(bob_id.clone()));
    let chat = anemo.ready("the direct chat").await;
    // Synapse shows someone's presence to those who share a room with
    // them, which an invitation is not.
    expect_listed(
        &bob_anemo,
        "Alice's invitation",
        &chat,
        Some(&|c| c.invite.is_some()),
    )
    .await;
    bob_anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: chat.clone(),
        accept: true,
    });
    bob_anemo.ready("the chat with Alice").await;
    // Opening the chat asks again.
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(chat.clone()));
    expect_listed(
        &anemo,
        "Bob's status",
        &chat,
        Some(&|c| c.presence == Some(Presence::Online) && c.status.as_deref() == Some("At lunch")),
    )
    .await;

    // Ignoring.
    anemo.handle.send(AccountCommand::SetIgnored {
        user: bob_id.clone(),
        ignored: true,
    });
    anemo
        .expect("Bob ignored", |e| match e {
            BackendEvent::Account(AccountEvent::IgnoredUsers(users))
                if *users == [bob_id.clone()] =>
            {
                Some(())
            }
            _ => None,
        })
        .await;
    anemo.handle.send(AccountCommand::SetIgnored {
        user: bob_id.clone(),
        ignored: false,
    });
    anemo
        .expect("Bob no longer ignored", |e| match e {
            BackendEvent::Account(AccountEvent::IgnoredUsers(users)) if users.is_empty() => {
                Some(())
            }
            _ => None,
        })
        .await;
    anemo.stop().await;
    bob_anemo.stop().await;
}

/// Waits until the user's own status is `wanted`.
async fn expect_own_status(anemo: &Anemo, wanted: Option<&str>) {
    anemo
        .expect("the own status", |e| match e {
            BackendEvent::Account(AccountEvent::OwnPresence(own)) => {
                (own.status.as_deref() == wanted).then_some(())
            }
            _ => None,
        })
        .await;
}

/// A status and a time zone in the profile show to others, without anyone
/// being online, until their owner changes them, on any device.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn status_and_time_zone_stay_in_the_profile() {
    use caelum_core::{OwnPresence, Presence};
    use matrix_sdk::ruma::profile::{ProfileFieldName, ProfileFieldValue, Status, TimeZone};
    let hs = homeserver();
    let alice = unique("alice");
    let bob = unique("bob");
    for user in [&alice, &bob] {
        register(&hs, user).await;
    }
    let bob_id = format!("@{bob}:{}", hs_name(&hs).await);
    let bob_anemo = Anemo::sign_in(&hs, &bob);
    // Its place in the profile is offered once known.
    bob_anemo
        .expect("no time zone yet", |e| match e {
            BackendEvent::Account(AccountEvent::TimeZone(zone)) => {
                assert_eq!(*zone, None);
                Some(())
            }
            _ => None,
        })
        .await;
    bob_anemo
        .handle
        .send(AccountCommand::SetPresence(OwnPresence {
            presence: Presence::Offline,
            status: Some("🌴On holiday".into()),
        }));
    expect_own_status(&bob_anemo, Some("🌴 On holiday")).await;
    bob_anemo.handle.send(AccountCommand::ShareTimeZone(true));
    let zone = bob_anemo
        .expect("the time zone", |e| match e {
            BackendEvent::Account(AccountEvent::TimeZone(zone)) => zone.clone(),
            _ => None,
        })
        .await;

    // Kept as other apps read it.
    let bob_other = OtherDevice::sign_in(&hs, &bob).await.client;
    let bob_user = bob_other.user_id().unwrap().to_owned();
    let profile = bob_other.account().fetch_user_profile().await.unwrap().data;
    let status = profile.get_static::<Status>().unwrap().unwrap();
    assert_eq!(
        (status.emoji.as_str(), status.text.as_str()),
        ("🌴", "On holiday")
    );
    assert_eq!(
        profile.get_static::<TimeZone>().unwrap(),
        Some(zone.clone())
    );

    // Alice sees them in their chat, as long as Bob leaves them.
    let anemo = Anemo::sign_in(&hs, &alice);
    anemo.handle.send(AccountCommand::AddContact(bob_id));
    let chat = anemo.ready("the direct chat").await;
    let shows = |status: Option<&'static str>, zone: Option<String>| {
        move |c: &caelum_core::Conversation| c.status.as_deref() == status && c.time_zone == zone
    };
    let holiday = shows(Some("🌴 On holiday"), Some(zone.clone()));
    expect_listed(&anemo, "Bob's status", &chat, Some(&holiday)).await;
    let invited = |c: &caelum_core::Conversation| c.invite.is_some();
    expect_listed(&bob_anemo, "the invitation", &chat, Some(&invited)).await;
    bob_anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: chat.clone(),
        accept: true,
    });
    bob_anemo.ready("the chat with Alice").await;

    // Changed in another app, on both sides at once.
    let account = bob_other.account();
    account
        .set_status("🏃".into(), "At the dentist".into())
        .await
        .unwrap();
    expect_own_status(&bob_anemo, Some("🏃 At the dentist")).await;
    let dentist = shows(Some("🏃 At the dentist"), Some(zone));
    expect_listed(&anemo, "Bob's new status", &chat, Some(&dentist)).await;
    // Someone in Anemo picks an availability: the status stays.
    bob_anemo
        .handle
        .send(AccountCommand::SetPresence(OwnPresence {
            presence: Presence::Away,
            status: Some("🏃 At the dentist".into()),
        }));
    expect_own_status(&bob_anemo, Some("🏃 At the dentist")).await;

    // A time zone that is none is passed on, for the UI to ignore.
    let nowhere = ProfileFieldValue::TimeZone("Mars/Olympus".into());
    let _ = account.set_profile_field(nowhere).await;
    account
        .delete_profile_field(ProfileFieldName::TimeZone)
        .await
        .unwrap();
    bob_anemo
        .handle
        .send(AccountCommand::SetPresence(OwnPresence {
            presence: Presence::Online,
            status: None,
        }));
    expect_own_status(&bob_anemo, None).await;
    let nothing = shows(None, None);
    expect_listed(&anemo, "nothing more", &chat, Some(&nothing)).await;
    let profile = account.fetch_user_profile_of(&bob_user).await.unwrap().data;
    assert_eq!(profile.get_static::<Status>().unwrap(), None);
    anemo.stop().await;
    bob_anemo.stop().await;
}

/// Waits until the emoji picked lately are `wanted`.
async fn expect_recent_emoji(anemo: &Anemo, wanted: &[&str]) {
    anemo
        .expect("the recent emoji", |e| match e {
            BackendEvent::Account(AccountEvent::RecentEmoji(emoji)) => {
                (*emoji == *wanted).then_some(())
            }
            _ => None,
        })
        .await;
}

/// An emoji picked on one device shows on the other, and the list another
/// app kept before the specification had one is where it starts.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn recent_emoji_are_shared_between_devices() {
    use matrix_sdk::ruma::events::recent_emoji::RecentEmojiEventContent;
    use matrix_sdk::ruma::serde::Raw;
    let hs = homeserver();
    let alice = unique("alice");
    register(&hs, &alice).await;
    let other = OtherDevice::sign_in(&hs, &alice).await.client;
    let element = serde_json::json!({ "recent_emoji": [["🎉", 3], ["🐢", 1]] });
    other
        .account()
        .set_account_data_raw(
            "io.element.recent_emoji".into(),
            Raw::new(&element).unwrap().cast_unchecked(),
        )
        .await
        .unwrap();

    let first = Anemo::sign_in(&hs, &alice);
    first
        .expect("signed in", |e| match e {
            BackendEvent::LoggedIn { .. } => Some(()),
            _ => None,
        })
        .await;
    // Both are counted, though the second comes while the first is sent.
    first.handle.send(AccountCommand::UsedEmoji("🐢".into()));
    first.handle.send(AccountCommand::UsedEmoji("👍".into()));
    expect_recent_emoji(&first, &["👍", "🐢", "🎉"]).await;

    let second = Anemo::sign_in(&hs, &alice);
    expect_recent_emoji(&second, &["👍", "🐢", "🎉"]).await;
    second.handle.send(AccountCommand::UsedEmoji("🎉".into()));
    expect_recent_emoji(&first, &["🎉", "👍", "🐢"]).await;
    let kept = other
        .account()
        .fetch_account_data_static::<RecentEmojiEventContent>()
        .await
        .unwrap()
        .unwrap()
        .deserialize()
        .unwrap();
    let totals: Vec<u64> = kept.recent_emoji.iter().map(|e| e.total.into()).collect();
    assert_eq!(totals, [4, 1, 2]);
    first.stop().await;
    second.stop().await;
}

async fn password_works(hs: &str, user: &str, password: &str) -> bool {
    let client = Client::builder().homeserver_url(hs).build().await.unwrap();
    client
        .matrix_auth()
        .login_username(user, password)
        .await
        .is_ok()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn pictures_password_and_closing_the_account() {
    let hs = homeserver();
    let alice = unique("alice");
    register(&hs, &alice).await;
    let anemo = Anemo::sign_in(&hs, &alice);
    // A server without OAuth has no account page: Anemo asks itself.
    anemo
        .expect("no account page", |e| match e {
            BackendEvent::Account(AccountEvent::AccountPage(None)) => Some(()),
            BackendEvent::Account(AccountEvent::AccountPage(Some(url))) => {
                panic!("an account page: {url}")
            }
            _ => None,
        })
        .await;
    let png = anemo.dir.path().join("picture.png");
    image::RgbImage::new(700, 600).save(&png).unwrap();

    // The account's picture.
    anemo
        .handle
        .send(AccountCommand::SetOwnAvatar(Some(png.clone())));
    let key = anemo
        .expect("the picture", |e| match e {
            BackendEvent::Account(AccountEvent::OwnAvatar(Some(url)))
                if url.starts_with("mxc://") =>
            {
                Some(url.clone())
            }
            _ => None,
        })
        .await;
    // To look at it large, the file itself rather than a thumbnail.
    let path = anemo.dir.path().join("whole.png");
    anemo.handle.send(MediaCommand::SaveAvatar {
        key,
        path: path.clone(),
    });
    anemo
        .expect("the whole picture", |e| match e {
            BackendEvent::Media(MediaEvent::Saved(saved)) if *saved == path => Some(()),
            BackendEvent::Media(MediaEvent::SaveFailed { error, .. }) => panic!("{error}"),
            _ => None,
        })
        .await;
    let whole = image::open(&path).unwrap();
    assert_eq!((whole.width(), whole.height()), (512, 512));
    anemo.handle.send(AccountCommand::SetOwnAvatar(None));
    anemo
        .expect("no picture", |e| match e {
            BackendEvent::Account(AccountEvent::OwnAvatar(None)) => Some(()),
            _ => None,
        })
        .await;

    // A room's picture, set by its creator.
    anemo.handle.send(RoomCommand::CreateRoom {
        name: "Picture club".into(),
        private: true,
        invite: vec![],
        space: None,
    });
    let room = anemo.ready("the room").await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    expect_details(&anemo, "the right to change it", &room, |d| {
        d.can_set_avatar
    })
    .await;
    anemo.handle.send(RoomCommand::SetRoomAvatar {
        conversation: room.clone(),
        path: Some(png.clone()),
    });
    expect_listed(
        &anemo,
        "the room's picture",
        &room,
        Some(&|c| c.avatar.is_some()),
    )
    .await;
    anemo.handle.send(RoomCommand::SetRoomAvatar {
        conversation: room.clone(),
        path: None,
    });
    expect_listed(
        &anemo,
        "the picture removed",
        &room,
        Some(&|c| c.avatar.is_none()),
    )
    .await;

    // The password, confirmed with the current one.
    let new = "a-new-test-password";
    anemo.handle.send(AccountCommand::ChangePassword {
        current: "not the password".into(),
        new: new.into(),
    });
    let reason = anemo
        .expect("the wrong password refused", |e| match e {
            BackendEvent::Account(AccountEvent::PasswordChanged(Err(reason))) => {
                Some(reason.clone())
            }
            BackendEvent::Account(AccountEvent::PasswordChanged(Ok(()))) => {
                panic!("changed with a wrong password")
            }
            _ => None,
        })
        .await;
    assert!(reason.to_lowercase().contains("password"), "{reason}");
    anemo.handle.send(AccountCommand::ChangePassword {
        current: PASSWORD.into(),
        new: new.into(),
    });
    anemo
        .expect("the password changed", |e| match e {
            BackendEvent::Account(AccountEvent::PasswordChanged(Ok(()))) => Some(()),
            BackendEvent::Account(AccountEvent::PasswordChanged(Err(e))) => panic!("{e}"),
            _ => None,
        })
        .await;
    assert!(password_works(&hs, &alice, new).await);
    assert!(!password_works(&hs, &alice, PASSWORD).await);

    // Closing the account, confirmed with the password.
    anemo.handle.send(AccountCommand::DeleteAccount {
        password: PASSWORD.into(),
    });
    anemo
        .expect("the old password refused", |e| match e {
            BackendEvent::Account(AccountEvent::DeleteFailed(_)) => Some(()),
            _ => None,
        })
        .await;
    anemo.handle.send(AccountCommand::DeleteAccount {
        password: new.into(),
    });
    tokio::time::timeout(STEP, anemo.backend.task)
        .await
        .expect("the session did not end")
        .unwrap();
    assert!(!password_works(&hs, &alice, new).await);
}
