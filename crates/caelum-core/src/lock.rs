// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The password that opens the app on this device, how many wrong ones erase
//! what it keeps, and whether pictures may be taken of its screen.
//!
//! The password keeps people from the interface. It encrypts nothing: the
//! accounts go on receiving messages while the app is locked, so what they
//! need stays readable to it. The file has nothing to find the password out
//! by but the slow way, through Argon2id.

use std::path::{Path, PathBuf};

use anyhow::Result;
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use serde::{Deserialize, Serialize};

use crate::fs;
use crate::passphrase::PassphraseSealer;
use crate::storage::SecretSealer as _;

const FILE: &str = "app-lock.json";

/// The fewest characters a password may have: a PIN's.
pub const SHORTEST_PASSWORD: usize = 4;
/// How many wrong passwords erase everything, unless the user says.
pub const USUAL_TRIES: u32 = 10;
pub const MOST_TRIES: u32 = 100;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// Nothing, sealed with the password, in base64.
    password: Option<String>,
    /// How many wrong passwords in a row erase everything.
    erase_after: Option<u32>,
    /// How many were tried since the right one.
    tried: u32,
    screenshots: bool,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            password: None,
            erase_after: None,
            tried: 0,
            screenshots: true,
        }
    }
}

/// See the module. It is saved whenever it changes.
pub struct AppLock {
    path: PathBuf,
    kept: Kept,
}

/// A password made ready to be kept, or the kept one to check others
/// against. Both take a while by design: do them off the UI's thread.
#[derive(Clone)]
pub struct LockPassword(String);

impl LockPassword {
    pub fn new(password: &str) -> Result<Self> {
        let sealed = PassphraseSealer::new(password)?.seal(b"")?;
        Ok(Self(BASE64_STANDARD.encode(sealed)))
    }

    pub fn is(&self, password: &str) -> bool {
        let opened = BASE64_STANDARD
            .decode(&self.0)
            .map_err(anyhow::Error::from)
            .and_then(|sealed| PassphraseSealer::of(&sealed, password));
        match opened {
            Ok(sealer) => sealer.is_some(),
            Err(e) => {
                log::error!("cannot check the app's password: {e:#}");
                false
            }
        }
    }
}

impl AppLock {
    /// The lock of the app whose data is under `root`.
    pub fn load(root: &Path) -> Self {
        let path = root.join(FILE);
        let kept = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                log::error!("ignoring unreadable {}: {e}", path.display());
                Kept::default()
            }),
            Err(_) => Kept::default(),
        };
        Self { path, kept }
    }

    /// Changes what is kept, unless it cannot be saved.
    fn change(&mut self, change: impl FnOnce(&mut Kept)) -> Result<()> {
        let mut kept = self.kept.clone();
        change(&mut kept);
        fs::write_atomic(&self.path, &serde_json::to_vec(&kept)?)?;
        self.kept = kept;
        Ok(())
    }

    /// The password, if there is one.
    pub fn password(&self) -> Option<LockPassword> {
        self.kept.password.clone().map(LockPassword)
    }

    pub fn is_set(&self) -> bool {
        self.kept.password.is_some()
    }

    /// Without a password, nothing is left to erase anything after either.
    pub fn set_password(&mut self, password: Option<LockPassword>) -> Result<()> {
        self.change(|kept| {
            if password.is_none() {
                kept.erase_after = None;
            }
            kept.password = password.map(|password| password.0);
            kept.tried = 0;
        })
    }

    pub fn erase_after(&self) -> Option<u32> {
        self.kept.erase_after
    }

    pub fn set_erase_after(&mut self, tries: Option<u32>) -> Result<()> {
        self.change(|kept| {
            kept.erase_after = tries.map(|tries| tries.clamp(1, MOST_TRIES));
            kept.tried = 0;
        })
    }

    pub fn screenshots(&self) -> bool {
        self.kept.screenshots
    }

    pub fn set_screenshots(&mut self, allowed: bool) -> Result<()> {
        self.change(|kept| kept.screenshots = allowed)
    }

    /// Counts a password about to be checked, so that ending the app
    /// meanwhile does not get anyone another one.
    pub fn count_try(&mut self) {
        let tried = self.kept.tried.saturating_add(1);
        if let Err(e) = self.change(|kept| kept.tried = tried) {
            log::error!("cannot save how many passwords were tried: {e:#}");
            self.kept.tried = tried;
        }
    }

    /// The right one was given.
    pub fn opened(&mut self) {
        if let Err(e) = self.change(|kept| kept.tried = 0) {
            log::error!("cannot save that the app was unlocked: {e:#}");
            self.kept.tried = 0;
        }
    }

    /// How many more wrong passwords it takes to erase everything, if they
    /// do.
    pub fn tries_left(&self) -> Option<u32> {
        let most = self.kept.erase_after.filter(|_| self.is_set())?;
        Some(most.saturating_sub(self.kept.tried))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_password_opens_it_and_it_is_not_in_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut lock = AppLock::load(dir.path());
        assert!(!lock.is_set() && lock.screenshots() && lock.tries_left().is_none());
        lock.set_password(Some(LockPassword::new("4711").unwrap()))
            .unwrap();
        lock.set_screenshots(false).unwrap();
        let file = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        assert!(!file.contains("4711"));

        let mut lock = AppLock::load(dir.path());
        assert!(lock.is_set() && !lock.screenshots());
        let password = lock.password().unwrap();
        assert!(password.is("4711") && !password.is("4712") && !password.is(""));

        // Turning it off leaves the other choice alone.
        lock.set_erase_after(Some(3)).unwrap();
        lock.set_password(None).unwrap();
        let lock = AppLock::load(dir.path());
        assert!(!lock.is_set() && !lock.screenshots() && lock.erase_after().is_none());
    }

    #[test]
    fn tries_count_across_restarts_until_the_right_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut lock = AppLock::load(dir.path());
        lock.set_password(Some(LockPassword::new("4711").unwrap()))
            .unwrap();
        lock.count_try();
        assert_eq!(lock.tries_left(), None);
        // Those from before the choice do not count.
        lock.set_erase_after(Some(3)).unwrap();
        assert_eq!(lock.tries_left(), Some(3));
        lock.count_try();
        lock.count_try();
        let mut lock = AppLock::load(dir.path());
        assert_eq!(lock.tries_left(), Some(1));
        lock.count_try();
        assert_eq!(lock.tries_left(), Some(0));
        lock.opened();
        assert_eq!(AppLock::load(dir.path()).tries_left(), Some(3));
        lock.set_erase_after(Some(0)).unwrap();
        assert_eq!(lock.erase_after(), Some(1));
    }
}
