// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Waking for a push while the app does not run. Android starts the process
//! for the push, `im.caelum.app.ConnectionService` hands it here, and the
//! pushed account starts without the UI, notifies what the push was about
//! and stops again a little later. A new push endpoint starts the account
//! the same way, to tell its server, and so does a notification's Mark as
//! read, Reply or Decline. A call rings here too; to take it, the app starts,
//! behind the lock screen if the device is locked.
//! An account's stores take one user at a
//! time, so when the activity opens meanwhile, the background run stops
//! before the UI starts its accounts.
//!
//! Where the user chose to stay connected while the app is closed, a
//! background run starts every account and goes on until the UI starts.
//! Otherwise it starts those that share the user's live location, where the
//! user lets Caelum do that while closed, and goes on for as long as they do.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use caelum_core::{
    AccountHandle, AccountId, BackendCommand, BackendEvent, BackendTask, CallCommand, Protocol,
    PushEndpoint, Runtime, StartMode, Storage, account_channels, now_ms,
};
use caelum_ui::NotificationAction;

use crate::watch::{self, Act, Deadline, LINGER, Next, Ringing, Watch};

/// How long stopping waits for the accounts to finish.
const STOPPING: Duration = Duration::from_secs(10);

/// The app's folder, for what is asked before anything runs.
static FILES: OnceLock<PathBuf> = OnceLock::new();

pub fn keep_files_in(dir: &Path) {
    let _ = FILES.set(dir.to_owned());
}

fn storage(files_dir: &Path) -> anyhow::Result<Storage> {
    Storage::sealed(
        files_dir.join(caelum_core::app().slug),
        Arc::new(crate::keystore::KeystoreSealer),
    )
}

/// The accounts that share where the user is, and until when at most, in
/// milliseconds.
fn sharing(storage: &Storage) -> Vec<(AccountId, i64)> {
    let accounts = storage.load_accounts().into_iter();
    accounts
        .filter_map(|account| {
            let until = caelum_core::live_share_until(storage, &account.id)?;
            Some((account.id, until))
        })
        .collect()
}

/// Whether any account shares where the user is.
pub fn shares() -> bool {
    let storage = FILES.get().map(|dir| storage(dir));
    storage.is_some_and(|storage| storage.is_ok_and(|storage| !sharing(&storage).is_empty()))
}

struct State {
    /// The UI runs, and has the accounts.
    ui: bool,
    /// Accounts running for pushes.
    background: Option<Background>,
    /// The thread that hands their events on and stops them when no push
    /// came for a while.
    thread: Option<JoinHandle<()>>,
}

static STATE: Mutex<State> = Mutex::new(State {
    ui: false,
    background: None,
    thread: None,
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The calls that ring in the background run.
static RINGING: Mutex<Ringing> = Mutex::new(Ringing::new());

/// Changes which calls ring, and does what that asks for before anything
/// changes them again.
fn ringing(change: impl FnOnce(&mut Ringing) -> Vec<Act>) {
    let mut ringing = RINGING.lock().unwrap_or_else(|e| e.into_inner());
    act(change(&mut ringing));
}

fn act(acts: Vec<Act>) {
    for act in acts {
        match act {
            Act::Show(tag, notification) => {
                crate::android::show_notification(&tag, &notification);
            }
            Act::Dismiss(tag) => crate::android::dismiss_notification(&tag),
            Act::Ring(on) => crate::calls::ring(on),
            Act::PushKey(account, key) => {
                crate::android::set_push_key(&account.0, key.as_deref());
            }
        }
    }
}

struct Background {
    storage: Storage,
    runtime: Runtime,
    events: async_channel::Sender<(AccountId, BackendEvent)>,
    accounts: HashMap<AccountId, (AccountHandle, BackendTask)>,
    /// When to stop, unless a push comes before.
    deadline: Deadline,
    /// The user lets Caelum see where the device is while it is closed.
    follows: bool,
    /// The accounts that run for long though nothing woke them.
    lasting: HashSet<AccountId>,
    stop: async_channel::Sender<()>,
}

impl Background {
    /// The handle of a stored account, started if it is not running yet.
    fn account(&mut self, id: &str) -> Option<&AccountHandle> {
        let id = AccountId(id.to_owned());
        if !self.accounts.contains_key(&id) {
            let Some(stored) = self
                .storage
                .load_accounts()
                .into_iter()
                .find(|a| a.id == id)
            else {
                log::warn!("woken for an unknown account");
                return None;
            };
            let (handle, mut ctx) = account_channels(
                stored.id,
                StartMode::Restore,
                self.events.clone(),
                self.storage.clone(),
            );
            // Without leave the account would take the shares for refused, and
            // end them, rather than go on once the app opens.
            ctx.follow_location = self.follows.then(crate::location::follower);
            let task = self.runtime.spawn(caelum_core::run_account(ctx));
            if self.lasting.contains(&id) {
                // Nobody looks: what is not urgent may wait.
                handle.send(BackendCommand::SetInForeground(false));
                // As for a push: messages that waited on the server
                // notify, however old.
                handle.send(BackendCommand::Pushed(Vec::new()));
            }
            self.accounts.insert(id.clone(), (handle, task));
        }
        self.accounts.get(&id).map(|(handle, _)| handle)
    }

    /// Starts an account again whose task ended. XMPP accounts end only when
    /// the server refuses the password, and otherwise connect again
    /// themselves.
    fn restart(&mut self, id: &AccountId) {
        if caelum_core::app().protocol == Protocol::Matrix {
            self.accounts.remove(id);
            self.account(&id.0);
        }
    }

    /// Stops the accounts, keeping their sessions, and waits for them.
    fn shut_down(self) {
        let _ = self.stop.try_send(());
        let mut tasks = Vec::new();
        for (handle, task) in self.accounts.into_values() {
            handle.send(BackendCommand::Shutdown);
            tasks.push(task);
        }
        self.runtime.block_on(async {
            // All stop at once; waiting for each in turn waits for the last.
            let finished = async {
                for task in tasks {
                    task.finished().await;
                }
            };
            if tokio::time::timeout(STOPPING, finished).await.is_err() {
                log::warn!("accounts did not stop in time");
            }
        });
        self.runtime.shutdown(Duration::from_secs(2));
        log::info!("background run stopped");
    }
}

/// A push for the account `instance` arrived with `content`; when the app
/// is open, it is connected and hears of the event itself. Runs on a
/// thread of its own: it may wait for an earlier run to finish stopping.
pub fn push(files_dir: PathBuf, instance: String, content: Vec<u8>) {
    run_for(files_dir, &instance, BackendCommand::Pushed(content));
}

/// The distributor gave the account `instance` a new endpoint, or took it
/// away, while the UI does not run: the account tells its server, as
/// pushes to an old endpoint stop arriving once it expires. Runs on a
/// thread of its own, as [`push`] does.
pub fn endpoint(files_dir: PathBuf, instance: String, endpoint: Option<PushEndpoint>) {
    // The UI asks for the endpoint itself when it starts.
    run_for(files_dir, &instance, BackendCommand::SetPush(endpoint));
}

/// The user pressed Mark as read, Reply, Decline or Hang up on the
/// notification under `tag`.
/// When the UI runs, it has the accounts and takes the answer; otherwise
/// the account starts in the background for it. Runs on a thread of its
/// own, as [`push`] does.
pub fn answer(files_dir: PathBuf, tag: String, action: NotificationAction) {
    let Some((account, command)) = watch::command(&tag, &action) else {
        return;
    };
    if let BackendCommand::Call(CallCommand::Decline(call)) = &command {
        ringing(|ringing| ringing.answered(call));
    }
    if !run_for(files_dir, &account.0, command) {
        crate::android::notification_answered(tag, action);
    }
}

/// Runs every account in the background until the UI starts, where the user
/// chose to stay connected, or those that share where the user is. Runs on a thread of its own, as [`push`] does.
pub fn stay(files_dir: PathBuf) {
    in_background(files_dir, |_| {});
}

/// Hands `command` to the account `instance`, started in the background
/// unless the UI runs: then it returns `false`, and the UI has the accounts.
fn run_for(files_dir: PathBuf, instance: &str, command: BackendCommand) -> bool {
    in_background(files_dir, |background| {
        if let Some(account) = background.account(instance) {
            account.send(command);
        }
    })
}

/// Calls `f` with the background run, started if there is none, unless the
/// UI runs: then it returns `false`.
fn in_background(files_dir: PathBuf, f: impl FnOnce(&mut Background)) -> bool {
    let mut state = state();
    loop {
        if state.ui {
            log::info!("the app runs, with the accounts");
            return false;
        }
        if state.background.is_some() {
            break;
        }
        // An earlier run may still be stopping; it must finish first.
        if let Some(thread) = state.thread.take() {
            drop(state);
            let _ = thread.join();
            state = self::state();
            continue;
        }
        match start(files_dir.clone()) {
            Ok((background, thread)) => {
                state.background = Some(background);
                state.thread = Some(thread);
            }
            Err(e) => {
                log::error!("cannot run in the background: {e:#}");
                crate::android::keep_alive(false);
                return true;
            }
        }
    }
    let Some(background) = state.background.as_mut() else {
        return true;
    };
    background.deadline.at_least(Instant::now() + LINGER);
    f(background);
    true
}

fn start(files_dir: PathBuf) -> anyhow::Result<(Background, JoinHandle<()>)> {
    let chosen = crate::android::background_state();
    let stay = chosen.stay_connected;
    log::info!(
        "waking the accounts in the background{}",
        if stay { ", to stay connected" } else { "" }
    );
    let storage = storage(&files_dir)?;
    if stay && storage.load_accounts().is_empty() {
        anyhow::bail!("no account to connect");
    }
    let runtime = Runtime::new()?;
    let (events, received) = async_channel::unbounded();
    let (stop, stopped) = async_channel::bounded(1);
    let shared = match chosen.follows {
        true => sharing(&storage),
        false => Vec::new(),
    };
    let left = |(_, until): &(_, i64)| u64::try_from(until - now_ms()).unwrap_or_default();
    let left = Duration::from_millis(shared.iter().map(left).max().unwrap_or_default());
    let deadline = match stay {
        true => Deadline::never(),
        false => Deadline::at(Instant::now() + left + LINGER),
    };
    let handle = runtime.handle();
    let accounts = storage.load_accounts().into_iter().map(|a| a.id);
    let lasting: HashSet<AccountId> = match stay {
        true => accounts.collect(),
        false => shared.into_iter().map(|(account, _)| account).collect(),
    };
    let watch = Watch::new(deadline.clone(), lasting.clone());
    let thread_deadline = deadline.clone();
    let thread = std::thread::Builder::new()
        .name("caelum-wake".into())
        .spawn(move || run(handle, received, stopped, thread_deadline, watch))?;
    let mut background = Background {
        storage,
        runtime,
        events,
        accounts: HashMap::new(),
        deadline,
        follows: chosen.follows,
        lasting: lasting.clone(),
        stop,
    };
    for account in lasting {
        background.account(&account.0);
    }
    Ok((background, thread))
}

/// Does what `watch` makes of what the accounts say until the `deadline`, then
/// stops them, unless the UI took them over first.
fn run(
    runtime: tokio::runtime::Handle,
    events: async_channel::Receiver<(AccountId, BackendEvent)>,
    stop: async_channel::Receiver<()>,
    deadline: Deadline,
    mut watch: Watch,
) {
    let background = loop {
        let wait = match watch.next(Instant::now()) {
            Next::Hear(wait) => wait,
            Next::Restart(id) => {
                if let Some(background) = &mut state().background {
                    background.restart(&id);
                }
                continue;
            }
            Next::Idle => {
                // Pushes extend the time under this lock: one may just have
                // come.
                let mut state = state();
                if deadline.is_over(Instant::now()) {
                    break state.background.take();
                }
                continue;
            }
        };
        let heard = runtime.block_on(async {
            tokio::select! {
                _ = stop.recv() => None,
                _ = tokio::time::sleep(wait) => Some(None),
                event = events.recv() => event.ok().map(Some),
            }
        });
        match heard {
            // The UI took the accounts over.
            None => return,
            Some(None) => {}
            Some(Some((account, BackendEvent::Call(event)))) => {
                watch.hear_call(&event, Instant::now());
                ringing(|ringing| ringing.hear(account, event));
            }
            Some(Some((account, event))) => act(watch.hear(account, event, Instant::now())),
        }
    };
    if let Some(background) = background {
        background.shut_down();
        ringing(Ringing::stop_all);
        // Nothing runs now, unless the UI or another push started meanwhile.
        let state = state();
        if !state.ui && state.background.is_none() {
            crate::android::keep_alive(false);
        }
    }
}

/// The UI is starting: stops a background run, and keeps pushes from
/// starting another, before the UI starts the accounts.
pub fn ui_started() {
    let (background, thread) = {
        let mut state = state();
        state.ui = true;
        (state.background.take(), state.thread.take())
    };
    if let Some(background) = &background {
        let _ = background.stop.try_send(());
    }
    if let Some(thread) = thread {
        let _ = thread.join();
    }
    if let Some(background) = background {
        background.shut_down();
    }
    // The accounts tell the UI of the calls that still ring.
    ringing(Ringing::stop_all);
}
