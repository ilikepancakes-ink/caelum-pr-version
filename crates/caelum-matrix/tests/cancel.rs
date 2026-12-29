// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Cancelling a sign-in while the server has yet to answer it, against a
//! stand-in for a homeserver that answers when told to.

// matrix-sdk's nested futures exceed the default limit.
#![recursion_limit = "256"]

mod common;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use caelum_core::{
    AccountId, BackendCommand, BackendEvent, LoginRequest, Protocol, SessionEnd, StartMode,
    Storage, StoredAccount, secret_keys,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};

use common::{Anemo, STEP, login};

const SIGNED_IN: &str =
    r#"{"user_id":"@ana:localhost","access_token":"token","device_id":"DEVICE"}"#;

struct Homeserver {
    url: String,
    /// The path of each sign-in, registration and sign-out that arrives.
    asked: mpsc::UnboundedReceiver<String>,
    /// How many sign-ins and registrations it answers.
    answers: Arc<Semaphore>,
    /// Whether registering takes another step.
    another_step: Arc<AtomicBool>,
}

impl Homeserver {
    async fn start() -> Self {
        let _ = env_logger::builder().is_test(true).try_init();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, asked) = mpsc::unbounded_channel();
        let answers = Arc::new(Semaphore::new(0));
        let another_step = Arc::new(AtomicBool::new(false));
        let (answer, step) = (answers.clone(), another_step.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, tx.clone(), answer.clone(), step.clone()));
            }
        });
        Self {
            url,
            asked,
            answers,
            another_step,
        }
    }

    async fn expect(&mut self, path: &str) {
        let asked = tokio::time::timeout(STEP, self.asked.recv()).await;
        assert_eq!(asked.expect(path).as_deref(), Some(path));
    }

    fn answer(&self) {
        self.answers.add_permits(1);
    }

    fn login(&self) -> LoginRequest {
        LoginRequest {
            password: "a password".into(),
            ..login(&self.url, "ana")
        }
    }
}

/// Answers the one request of a connection.
async fn serve(
    mut stream: TcpStream,
    asked: mpsc::UnboundedSender<String>,
    answers: Arc<Semaphore>,
    another_step: Arc<AtomicBool>,
) {
    let mut request = Vec::new();
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        if stream.read_buf(&mut request).await.unwrap_or(0) == 0 {
            return;
        }
    }
    let head = String::from_utf8_lossy(&request).into_owned();
    let mut words = head.split_whitespace();
    let method = words.next().unwrap_or_default();
    let path = words.next().unwrap_or_default();
    let path = path.split('?').next().unwrap_or_default();
    let name = path.rsplit('/').next().unwrap_or_default();
    let (status, body) = match name {
        "versions" => ("200 OK", r#"{"versions":["v1.1","v1.11"]}"#),
        "login" | "register" if method == "POST" => {
            let _ = asked.send(name.to_owned());
            answers.acquire().await.unwrap().forget();
            if name == "register" && another_step.load(Ordering::Relaxed) {
                (
                    "401 Unauthorized",
                    r#"{"flows":[{"stages":["m.login.dummy"]}],"params":{},"session":"s"}"#,
                )
            } else {
                ("200 OK", SIGNED_IN)
            }
        }
        "logout" => {
            let _ = asked.send(name.to_owned());
            ("200 OK", "{}")
        }
        // The session ends at once, and its device stays.
        "sync" => (
            "401 Unauthorized",
            r#"{"errcode":"M_UNKNOWN_TOKEN","error":"ended","soft_logout":true}"#,
        ),
        _ => (
            "404 Not Found",
            r#"{"errcode":"M_UNRECOGNIZED","error":"unknown"}"#,
        ),
    };
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(answer.as_bytes()).await;
}

fn sign_in(dir: &Path, request: LoginRequest) -> (AccountId, Anemo) {
    let id = AccountId::generate(Protocol::Matrix);
    let app = Anemo::start(dir, id.clone(), StartMode::Login(request), false);
    (id, app)
}

async fn finished(app: Anemo) {
    tokio::time::timeout(STEP, app.task).await.unwrap().unwrap();
}

fn assert_forgotten(dir: &Path, id: &AccountId) {
    let storage = Storage::new(dir, false).unwrap();
    assert!(storage.load_accounts().is_empty());
    for key in [
        secret_keys::MATRIX_SESSION,
        secret_keys::MATRIX_STORE_PASSPHRASE,
    ] {
        assert!(storage.secret(id, key).is_none(), "{key} is left");
    }
    assert!(!dir.join("accounts").join(&id.0).exists());
}

#[tokio::test]
async fn a_cancelled_sign_in_is_signed_out_again() {
    for register in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut server = Homeserver::start().await;
        let request = LoginRequest {
            register,
            ..server.login()
        };
        let (id, app) = sign_in(dir.path(), request);
        let path = if register { "register" } else { "login" };
        server.expect(path).await;
        app.handle.send(BackendCommand::Logout);
        // The server takes the sign-in all the same.
        server.answer();
        server.expect("logout").await;
        finished(app).await;
        assert_forgotten(dir.path(), &id);
    }
}

#[tokio::test]
async fn a_cancelled_registration_goes_no_further() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Homeserver::start().await;
    server.another_step.store(true, Ordering::Relaxed);
    let request = LoginRequest {
        register: true,
        ..server.login()
    };
    let (id, app) = sign_in(dir.path(), request);
    server.expect("register").await;
    app.handle.send(BackendCommand::Logout);
    server.answer();
    finished(app).await;
    assert!(server.asked.try_recv().is_err(), "it went on");
    assert_forgotten(dir.path(), &id);
}

#[tokio::test]
async fn signing_in_again_can_be_cancelled_and_signed_out_of() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Homeserver::start().await;
    let (id, app) = sign_in(dir.path(), server.login());
    server.expect("login").await;
    server.answer();
    app.expect("the end of the session", |e| {
        matches!(e, BackendEvent::SessionEnded(SessionEnd::DeviceKept)).then_some(())
    })
    .await;

    // The account waits as before, and its device is not signed out.
    for _ in 0..2 {
        app.handle.send(BackendCommand::SignInAgain(server.login()));
        server.expect("login").await;
        app.handle.send(BackendCommand::CancelSignIn);
    }
    app.handle.send(BackendCommand::SignInAgain(server.login()));
    server.expect("login").await;
    let storage = Storage::new(dir.path(), false).unwrap();
    assert_eq!(storage.load_accounts().len(), 1);

    app.handle.send(BackendCommand::Logout);
    finished(app).await;
    assert!(server.asked.try_recv().is_err());
    assert_forgotten(dir.path(), &id);
}

/// An account of `user` as a backup leaves it, started as the app would.
fn restored(dir: &Path, server: &Homeserver, user: &str) -> (AccountId, Anemo) {
    let id = AccountId::generate(Protocol::Matrix);
    let storage = Storage::new(dir, false).unwrap();
    let account = StoredAccount {
        id: id.clone(),
        protocol: Protocol::Matrix,
        user_id: user.into(),
        server: server.url.clone(),
        needs_sign_in: true,
    };
    storage.save_account(account).unwrap();
    let app = Anemo::start(dir, id.clone(), StartMode::Restore, false);
    (id, app)
}

#[tokio::test]
async fn an_account_out_of_a_backup_signs_in_as_a_new_device() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Homeserver::start().await;
    let (id, app) = restored(dir.path(), &server, "@ana:localhost");
    let ended = |end| {
        move |e: &BackendEvent| {
            matches!(e, BackendEvent::SessionEnded(e) if *e == end).then_some(())
        }
    };
    app.expect("the wait", ended(SessionEnd::NotSignedInYet))
        .await;
    // A sign-in that is cancelled leaves it waiting.
    app.handle.send(BackendCommand::SignInAgain(server.login()));
    server.expect("login").await;
    app.handle.send(BackendCommand::CancelSignIn);
    server.answer();
    server.expect("logout").await;
    let storage = Storage::new(dir.path(), false).unwrap();
    assert!(storage.load_accounts()[0].needs_sign_in);

    app.handle.send(BackendCommand::SignInAgain(server.login()));
    server.expect("login").await;
    server.answer();
    // It is in use: the server ends this session at the first sync.
    app.expect("the end of the session", ended(SessionEnd::DeviceKept))
        .await;
    let accounts = storage.load_accounts();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].id, id);
    assert!(!accounts[0].needs_sign_in);
    assert!(storage.secret(&id, secret_keys::MATRIX_SESSION).is_some());
    app.stop().await;
}

#[tokio::test]
async fn an_account_out_of_a_backup_stays_its_users() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Homeserver::start().await;
    let (id, app) = restored(dir.path(), &server, "@bo:localhost");
    app.handle.send(BackendCommand::SignInAgain(server.login()));
    server.expect("login").await;
    // It signs in Ana, whoever asks.
    server.answer();
    let reason = app.expect("a refusal", |e| match e {
        BackendEvent::LoginFailed(reason) => Some(reason.clone()),
        _ => None,
    });
    assert!(reason.await.contains("Sign in as @bo:localhost"));
    server.expect("logout").await;
    let storage = Storage::new(dir.path(), false).unwrap();
    assert!(storage.load_accounts()[0].needs_sign_in);
    assert!(storage.secret(&id, secret_keys::MATRIX_SESSION).is_none());
    app.stop().await;
}
