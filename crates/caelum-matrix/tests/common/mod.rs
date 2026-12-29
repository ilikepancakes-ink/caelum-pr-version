// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! A Matrix backend the live tests drive as the app would.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_channel::Receiver;
use caelum_core::{
    AccountHandle, AccountId, BackendCommand, BackendEvent, EncryptionEvent, LoginGrant,
    LoginRequest, Protocol, RoomEvent, StartMode, Storage, account_channels,
};

/// How long one step of a test may take.
pub const STEP: Duration = Duration::from_secs(60);

/// A Matrix backend running one account.
pub struct Anemo {
    pub events: Receiver<(AccountId, BackendEvent)>,
    pub handle: AccountHandle,
    pub task: tokio::task::JoinHandle<()>,
    /// Events that the next [`Self::expect`] sees before any others.
    pub again: Mutex<VecDeque<BackendEvent>>,
}

/// A sign-in with nothing filled in but the user and the server.
pub fn login(server: &str, user: &str) -> LoginRequest {
    LoginRequest {
        protocol: Protocol::Matrix,
        user: user.into(),
        server: server.into(),
        password: String::new(),
        browser: false,
        code: false,
        qr: false,
        register: false,
        token: None,
        email: None,
        reset: None,
    }
}

impl Anemo {
    /// Starts an account whose data is in `dir`.
    pub fn start(dir: &Path, account: AccountId, mode: StartMode, can_scan_qr: bool) -> Self {
        Self::start_with(dir, account, mode, |ctx| {
            ctx.can_scan_qr = Arc::new(can_scan_qr.into())
        })
    }

    /// The same, on a device that `set_up` says more of.
    pub fn start_with(
        dir: &Path,
        account: AccountId,
        mode: StartMode,
        set_up: impl FnOnce(&mut caelum_core::BackendContext),
    ) -> Self {
        let storage = Storage::new(dir, false).unwrap();
        let (tx, events) = async_channel::unbounded();
        let (handle, mut ctx) = account_channels(account, mode, tx, storage);
        set_up(&mut ctx);
        let task = tokio::spawn(caelum_matrix::run(ctx));
        Self {
            events,
            handle,
            task,
            again: Mutex::default(),
        }
    }

    /// Waits for the first event `want` accepts and returns its value.
    /// Sign-in failures and errors fail the test unless `want` accepts them.
    pub async fn expect<T>(
        &self,
        what: &str,
        mut want: impl FnMut(&BackendEvent) -> Option<T>,
    ) -> T {
        let mut seen = Vec::new();
        let found = tokio::time::timeout(STEP, async {
            loop {
                let again = self.again.lock().unwrap().pop_front();
                let event = match again {
                    Some(event) => event,
                    None => self.events.recv().await.expect("backend ended").1,
                };
                // An expected error is wanted before it counts as a failure.
                if let Some(value) = want(&event) {
                    return value;
                }
                if let BackendEvent::LoginFailed(reason)
                | BackendEvent::Error(reason)
                | BackendEvent::Room(RoomEvent::NotReady(reason)) = &event
                {
                    panic!("{what}: backend reported {reason:?}");
                }
                seen.push(format!("{event:?}").chars().take(600).collect::<String>());
            }
        })
        .await;
        match found {
            Ok(value) => value,
            Err(_) => panic!("timed out waiting for {what}; saw {seen:#?}"),
        }
    }

    #[allow(dead_code)] // Not every test program stops it this way.
    pub async fn stop(self) {
        self.handle.send(BackendCommand::Shutdown);
        tokio::time::timeout(STEP, self.task)
            .await
            .expect("backend did not stop")
            .unwrap();
    }
}

/// Waits for the stage of signing in another device that `want` accepts. A
/// failure fails the test unless it does.
#[allow(dead_code)] // Not every test program signs in others.
pub async fn grant_step<T>(
    anemo: &Anemo,
    what: &str,
    mut want: impl FnMut(&LoginGrant) -> Option<T>,
) -> T {
    let step = |e: &BackendEvent| match e {
        BackendEvent::Encryption(EncryptionEvent::LoginGrant(stage)) => {
            let found = want(stage);
            if let (None, LoginGrant::Failed(reason)) = (&found, stage) {
                panic!("{what}: {reason}");
            }
            found
        }
        _ => None,
    };
    anemo.expect(what, step).await
}

/// Reads a QR code from its modules, as a camera would from the screen.
#[allow(dead_code)] // Not every test program scans codes.
pub fn read_qr(width: usize, modules: &[bool]) -> Vec<u8> {
    const SCALE: usize = 4;
    const QUIET: usize = 4;
    let side = (width + 2 * QUIET) * SCALE;
    let mut image = rqrr::PreparedImage::prepare_from_bitmap(side, side, |x, y| {
        let (x, y) = (x / SCALE, y / SCALE);
        (QUIET..width + QUIET).contains(&x)
            && (QUIET..width + QUIET).contains(&y)
            && modules[(y - QUIET) * width + (x - QUIET)]
    });
    let grids = image.detect_grids();
    assert_eq!(grids.len(), 1, "one QR code");
    let mut bytes = Vec::new();
    grids[0].decode_to(&mut bytes).expect("a readable QR code");
    bytes
}

/// An address that forwards every request to the homeserver but those
/// `answers` takes, by method and path, with a status and JSON. Discovery is
/// answered here too, so clients keep to this address.
#[allow(dead_code)] // Not every test program needs one.
pub async fn in_front_of(
    hs: &str,
    answers: impl Fn(&str, &str) -> Option<(u16, &'static str)> + Send + Sync + 'static,
) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let hs = hs.trim_end_matches('/').to_owned();
    let http = reqwest::Client::new();
    let answers = Arc::new(answers);
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(forward(stream, hs.clone(), http.clone(), answers.clone()));
        }
    });
    base
}

/// Serves one connection of [`in_front_of`].
#[allow(dead_code)]
async fn forward(
    stream: tokio::net::TcpStream,
    hs: String,
    http: reqwest::Client,
    answers: Arc<impl Fn(&str, &str) -> Option<(u16, &'static str)>>,
) {
    use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _};
    let mut stream = tokio::io::BufReader::new(stream);
    loop {
        let mut request = String::new();
        if stream.read_line(&mut request).await.unwrap_or(0) == 0 {
            return;
        }
        let mut parts = request.split_whitespace();
        let (Some(method), Some(path)) = (parts.next(), parts.next()) else {
            return;
        };
        let (method, path) = (method.to_owned(), path.to_owned());
        let mut headers = reqwest::header::HeaderMap::new();
        let mut length = 0;
        loop {
            let mut line = String::new();
            if stream.read_line(&mut line).await.unwrap_or(0) == 0 {
                return;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                let value = value.trim();
                if name.eq_ignore_ascii_case("content-length") {
                    length = value.parse().unwrap();
                    if length == 0 {
                        // Not sent with an empty body otherwise.
                        headers.insert(reqwest::header::CONTENT_LENGTH, 0.into());
                    }
                } else if !name.eq_ignore_ascii_case("host")
                    && !name.eq_ignore_ascii_case("connection")
                    && let (Ok(name), Ok(value)) = (
                        reqwest::header::HeaderName::from_bytes(name.as_bytes()),
                        reqwest::header::HeaderValue::from_str(value),
                    )
                {
                    headers.append(name, value);
                }
            }
        }
        let mut body = vec![0; length];
        if stream.read_exact(&mut body).await.is_err() {
            return;
        }
        // What the channel of a QR code goes by (MSC4108).
        let mut passed_on = String::new();
        let (status, kind, answer) = if let Some((status, answer)) = answers(&method, &path) {
            (status, "application/json".to_owned(), answer.into())
        } else if path.starts_with("/.well-known/") {
            (404, "application/json".to_owned(), b"{}".to_vec())
        } else {
            let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
            let Ok(response) = http
                .request(method, format!("{hs}{path}"))
                .headers(headers)
                .body(body)
                .send()
                .await
            else {
                return;
            };
            let status = response.status().as_u16();
            let kind = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("application/octet-stream")
                .to_owned();
            for name in ["etag", "expires", "last-modified"] {
                if let Some(value) = response.headers().get(name) {
                    let value = value.to_str().unwrap();
                    passed_on.push_str(&format!("{name}: {value}\r\n"));
                }
            }
            let Ok(answer) = response.bytes().await else {
                return;
            };
            (status, kind, answer.to_vec())
        };
        let head = format!(
            "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\n{passed_on}content-length: {}\r\n\r\n",
            answer.len()
        );
        let writer = stream.get_mut();
        if writer.write_all(head.as_bytes()).await.is_err()
            || writer.write_all(&answer).await.is_err()
        {
            return;
        }
    }
}
