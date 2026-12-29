// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The password that opens the app on this device. The app locks when its
//! window closes or loses focus, and starts locked; the accounts go on
//! meanwhile, as they do in a window nobody looks at.

use std::time::Duration;

use caelum_core::lock::AppLock;
use caelum_core::{LockPassword, Storage};
use gpui::{Context, Task};

use super::ChatState;

/// How long the accounts get to stop before their files are erased.
const STOPS_WITHIN: Duration = Duration::from_secs(3);

pub(super) struct Lock {
    kept: AppLock,
    locked: bool,
    /// Whether the window has focus, locked or not.
    focused: bool,
    /// How often it lost it.
    left: u64,
    erasing: bool,
}

/// A password being checked: the one to check it against, and when that
/// began.
pub struct Try {
    pub password: LockPassword,
    left: u64,
}

impl Lock {
    pub(super) fn load(storage: &Storage) -> Self {
        let kept = AppLock::load(storage.root());
        Self {
            locked: kept.is_set(),
            kept,
            focused: true,
            left: 0,
            erasing: false,
        }
    }
}

impl ChatState {
    /// What the user chose about the lock.
    pub fn app_lock(&self) -> &AppLock {
        &self.lock.kept
    }

    /// Changes that; an error is for the user.
    pub fn change_app_lock(
        &mut self,
        change: impl FnOnce(&mut AppLock) -> anyhow::Result<()>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        cx.notify();
        change(&mut self.lock.kept).map_err(|e| format!("Could not save that: {e:#}"))
    }

    /// Nothing but the question for the password may show.
    pub fn is_locked(&self) -> bool {
        self.lock.locked
    }

    /// The window gained or lost focus, or closed. While the app is locked,
    /// nobody sees its messages, focus or not.
    pub fn set_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        self.lock.focused = active;
        if !active {
            self.lock.left += 1;
            if self.lock.kept.is_set() && !self.lock.locked {
                self.lock.locked = true;
                cx.notify();
            }
        }
        self.set_looked_at(active && !self.lock.locked, cx);
    }

    /// Counts a password the user gave, to be checked.
    pub fn try_password(&mut self) -> Option<Try> {
        let password = self.lock.kept.password().filter(|_| !self.lock.erasing)?;
        self.lock.kept.count_try();
        Some(Try {
            password,
            left: self.lock.left,
        })
    }

    /// The password was right. The app stays locked if the user left it
    /// while that was checked.
    pub fn unlock(&mut self, tried: &Try, cx: &mut Context<Self>) {
        self.lock.kept.opened();
        if tried.left == self.lock.left {
            self.lock.locked = false;
            self.set_looked_at(self.lock.focused, cx);
        }
        cx.notify();
    }

    pub fn is_erasing(&self) -> bool {
        self.lock.erasing
    }

    /// Erases all accounts, messages and settings from this device. The task
    /// ends once that is done, or the next start has to go on with it.
    pub fn erase_everything(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.lock.erasing = true;
        self.lock.locked = true;
        let ringing = self.calls.ringing.iter();
        for id in ringing.map(|r| r.call.call.clone()).collect::<Vec<_>>() {
            self.decline_call(&id, cx);
        }
        self.hang_up(cx);
        let stopped = self.shutdown();
        // Nothing of theirs is written from now on.
        self.accounts.clear();
        self.active_account = None;
        self.active_conversation = None;
        cx.notify();
        let storage = self.storage.clone();
        let executor = cx.background_executor().clone();
        let (done, stops) = async_channel::bounded::<()>(1);
        executor
            .spawn(async move {
                stopped.await;
                done.close();
            })
            .detach();
        cx.background_executor().spawn(async move {
            storage.start_erasing();
            let waited = stops.clone();
            executor
                .spawn({
                    let executor = executor.clone();
                    async move {
                        executor.timer(STOPS_WITHIN).await;
                        waited.close();
                    }
                })
                .detach();
            // Fails once either closed it.
            stops.recv().await.ok();
            if let Err(e) = storage.erase() {
                log::error!("the next start erases the rest: {e:#}");
            }
        })
    }
}
